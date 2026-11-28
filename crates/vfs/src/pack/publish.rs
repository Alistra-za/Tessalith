//! Publishing a pack: the provisional record, each target swapped in through this run's folder in `_sdc\displaced\`,
//! stale files removed, then the final record (Note IK5). A process stop at any point leaves every file at a target or
//! stale path matching an accepted entry of the record on disk, or moved aside into `displaced\`, which the next run
//! reports.
//!
//! shortcut: file contents are flushed (`sync_all`) before each `persist`, but directory entries are not flushed, so a
//! power loss (not a process crash) can lose the last rename or record write; upgrade if a user reports a damaged
//! record after a power cut.
//!
//! shortcut: an edit written through a handle another program opened before Pack ran, and kept writable, is caught
//! only up to Pack's own exclusive open of the moved-aside file (a handle still open then makes Pack keep the copy).
//! Every Tessalith export that checks a recorded hash has the same limit; upgrade if a user reports a lost edit.
use super::record::{hash_read, FileEntry, Record, Tuple};
use super::{Hooks, PackError, Step};
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use tempfile::TempPath;

/// Every temp file Pack makes is `_sdc\tmp\.sdc-pack-<run id>-*.tmp`.
pub(super) const TEMP_PREFIX: &str = ".sdc-pack-";

pub(super) struct Dirs {
    pub dest: PathBuf,
    pub sdc: PathBuf,
    pub tmp: PathBuf,
    pub displaced: PathBuf,
}

impl Dirs {
    pub fn new(dest: PathBuf) -> Dirs {
        let sdc = dest.join(super::SDC);
        Dirs {
            tmp: sdc.join("tmp"),
            displaced: sdc.join("displaced"),
            sdc,
            dest,
        }
    }
}

/// This run's own places: `_sdc\displaced\<id>\` (created here, so nothing is in it) and the marker `_sdc\run-<id>`
/// that tells a later run the staging named `.sdc-pack-<id>-*.tmp` is a killed run's. Dropping it removes the marker
/// and the folder when it is empty; it is declared before any staged file, so it drops after them.
pub(super) struct Run {
    pub dir: PathBuf,
    pub prefix: String,
    marker: PathBuf,
}

impl Run {
    /// Claims a fresh run id, starting from `first` (tests) or the clock.
    pub fn start(dirs: &Dirs, first: Option<&str>) -> io::Result<Run> {
        let base = first.map_or_else(
            || {
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos());
                format!("{:x}-{:x}", std::process::id(), nanos)
            },
            str::to_owned,
        );
        for n in 0u32.. {
            let id = if n == 0 {
                base.clone()
            } else {
                format!("{base}-{n}")
            };
            let dir = dirs.displaced.join(&id);
            // `create_dir` fails when the folder exists, so a moved-aside file never lands on an earlier one.
            match std::fs::create_dir(&dir) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
            let marker = dirs.sdc.join(format!("run-{id}"));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&marker)
            {
                Ok(_) => {
                    return Ok(Run {
                        dir,
                        prefix: format!("{TEMP_PREFIX}{id}-"),
                        marker,
                    })
                }
                Err(e) => {
                    let _ = std::fs::remove_dir(&dir);
                    if e.kind() != io::ErrorKind::AlreadyExists {
                        return Err(e);
                    }
                }
            }
        }
        Err(io::Error::other("no free run id"))
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.marker);
        let _ = std::fs::remove_dir(&self.dir);
    }
}

/// A file this run writes: its staged copy, its new tuple, and the recorded tuple its file on disk matched at the final
/// check (`None` when there was no file).
pub(super) struct Target {
    pub name: String,
    pub temp: TempPath,
    pub new: Tuple,
    pub matched: Option<Tuple>,
}

/// A recorded file this run does not write: the tuple its file matched at the final check, or every recorded tuple when
/// it was already gone.
pub(super) struct Stale {
    pub name: String,
    pub keep: Vec<Tuple>,
}

/// The record as step 3 found it: its path and the bytes that were validated (`None`: there was no record).
pub(super) struct RecordFile {
    pub path: PathBuf,
    pub found: Option<Vec<u8>>,
}

/// Publishes `targets` and removes `stale`; returns the stale files removed.
pub(super) fn publish(
    dirs: &Dirs,
    run: &Run,
    name: &str,
    targets: Vec<Target>,
    stale: Vec<Stale>,
    record: &RecordFile,
    hooks: &mut Hooks,
) -> Result<Vec<String>, PackError> {
    // Each file is moved aside under its own name into the run folder: the names must differ under ASCII case folding.
    let mut folded: Vec<String> = targets
        .iter()
        .map(|t| &t.name)
        .chain(stale.iter().map(|s| &s.name))
        .map(|n| n.to_ascii_lowercase())
        .collect();
    folded.sort();
    if folded.windows(2).any(|w| w[0] == w[1]) {
        return Err(PackError::Io {
            path: run.dir.clone(),
            source: io::Error::new(
                io::ErrorKind::InvalidInput,
                "two files of one pack differ only in case",
            ),
        });
    }

    let mut written: Vec<String> = Vec::new();
    let mut removed = Vec::new();
    let provisional = Record::new(
        name,
        targets
            .iter()
            .map(|t| {
                let mut accepted: Vec<Tuple> = t.matched.iter().cloned().collect();
                if !accepted.contains(&t.new) {
                    accepted.push(t.new.clone());
                }
                FileEntry {
                    file: t.name.clone(),
                    accepted,
                    pending_removal: false,
                }
            })
            .chain(stale.iter().map(|s| FileEntry {
                file: s.name.clone(),
                accepted: s.keep.clone(),
                pending_removal: true,
            }))
            .collect(),
    )
    .to_bytes();
    write_record(
        dirs,
        run,
        &record.path,
        &provisional,
        record.found.as_deref(),
        &written,
    )?;
    hooks.at(Step::A, &dirs.sdc);

    let finals: Vec<FileEntry> = targets
        .iter()
        .map(|t| FileEntry {
            file: t.name.clone(),
            accepted: vec![t.new.clone()],
            pending_removal: false,
        })
        .collect();
    for (n, t) in targets.into_iter().enumerate() {
        hooks.at(Step::BeforeTarget(n), &dirs.sdc);
        let path = dirs.dest.join(&t.name);
        let to = file_form(&path).map_err(|e| failed(&path, None, &written, e))?;
        // Only the tuple the final check matched on disk lets Pack move a file away; a slot that was empty then is
        // filled without replacing whatever appeared since.
        let held = match &t.matched {
            None => None,
            Some(m) => {
                let aside = run.dir.join(&t.name);
                match displace(&path, &aside) {
                    Ok(false) => None,
                    Ok(true) => {
                        hooks.at(Step::AfterDisplaceTarget(n), &dirs.sdc);
                        match check_held(&aside, std::slice::from_ref(m)) {
                            Ok(Check::Match(h)) => Some(h),
                            Ok(Check::Mismatch(found)) => {
                                return Err(undo(&aside, path, Some(&found), &written, None))
                            }
                            Ok(Check::InUse) => {
                                return Err(undo(&aside, path, None, &written, None))
                            }
                            Err(e) => return Err(undo(&aside, path, None, &written, Some(e))),
                        }
                    }
                    Err(e) => return Err(failed(&path, None, &written, e)),
                }
            }
        };
        if held.is_none() {
            hooks.at(Step::AfterDisplaceTarget(n), &dirs.sdc);
        }
        if let Err(e) = t.temp.persist_noclobber(&to) {
            let cause = (e.error.kind() != io::ErrorKind::AlreadyExists).then_some(e.error);
            return Err(match held {
                Some(h) => {
                    let (aside, found) = (h.path.clone(), h.tuple.clone());
                    drop(h);
                    undo(&aside, path, Some(&found), &written, cause)
                }
                None => match cause {
                    None => stopped(path, None, &written),
                    Some(source) => failed(&path, None, &written, source),
                },
            });
        }
        hooks.at(Step::AfterInstallTarget(n), &dirs.sdc);
        written.push(t.name);
        if let Some(h) = held {
            let aside = h.path.clone();
            // The new file is at the path, so an undo keeps the old copy aside and says where.
            h.delete()
                .map_err(|e| undo(&aside, path, None, &written, Some(e)))?;
        }
        hooks.at(Step::AfterTarget(n), &dirs.sdc);
    }

    for (n, s) in stale.iter().enumerate() {
        hooks.at(Step::BeforeStale(n), &dirs.sdc);
        let path = dirs.dest.join(&s.name);
        let aside = run.dir.join(&s.name);
        let moved = displace(&path, &aside).map_err(|e| failed(&path, None, &written, e))?;
        hooks.at(Step::AfterDisplaceStale(n), &dirs.sdc);
        // Gone already (an interrupted run removed it): dropped from the record, not listed as removed.
        if moved {
            match check_held(&aside, &s.keep) {
                Ok(Check::Match(h)) => h
                    .delete()
                    .map_err(|e| undo(&aside, path.clone(), None, &written, Some(e)))?,
                Ok(Check::Mismatch(found)) => {
                    return Err(undo(&aside, path, Some(&found), &written, None))
                }
                Ok(Check::InUse) => return Err(undo(&aside, path, None, &written, None)),
                Err(e) => return Err(undo(&aside, path, None, &written, Some(e))),
            }
            removed.push(s.name.clone());
            written.push(s.name.clone());
        }
        hooks.at(Step::AfterStale(n), &dirs.sdc);
    }

    let last = Record::new(name, finals).to_bytes();
    write_record(dirs, run, &record.path, &last, Some(&provisional), &written)?;
    hooks.at(Step::D, &dirs.sdc);
    Ok(removed)
}

fn stopped(path: PathBuf, kept_at: Option<PathBuf>, written: &[String]) -> PackError {
    PackError::PublishStopped {
        path,
        kept_at,
        written: written.to_vec(),
    }
}

fn failed(
    path: &Path,
    kept_at: Option<PathBuf>,
    written: &[String],
    source: io::Error,
) -> PackError {
    PackError::PublishFailed {
        path: path.to_path_buf(),
        kept_at,
        written: written.to_vec(),
        source,
    }
}

/// The one way out after `path` was moved aside to `aside`: puts it back when nothing is at `path`, and names where a
/// copy stays. `found` is the tuple Pack read from the copy, if it could; `cause` an I/O error (else the file changed
/// or is in use).
fn undo(
    aside: &Path,
    path: PathBuf,
    found: Option<&Tuple>,
    written: &[String],
    cause: Option<io::Error>,
) -> PackError {
    let kept_at = restore(aside, &path, found);
    match cause {
        None => stopped(path, kept_at, written),
        Some(source) => failed(&path, kept_at, written, source),
    }
}

/// Moves whatever file is at `path` right now to `aside` in this run's fresh folder; `false` when there is none. The
/// file moved is the file Pack then checks, so an edit that lands before the move is seen.
fn displace(path: &Path, aside: &Path) -> io::Result<bool> {
    match std::fs::rename(path, aside) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Puts a moved-aside file back at `path` without replacing anything there: a hard link fails when `path` exists, and
/// keeps the file's attributes, which `tempfile`'s persist would reset (and a dropped `TempPath` would delete the
/// file). The second name in `displaced\` goes only when it still holds `found`, deleted through an exclusive handle.
/// Returns where a copy stays in `displaced\` (`None`: the file is only at `path`).
fn restore(aside: &Path, path: &Path, found: Option<&Tuple>) -> Option<PathBuf> {
    let kept = Some(aside.to_path_buf());
    if std::fs::hard_link(aside, path).is_err() {
        return kept;
    }
    let Some(found) = found else {
        return kept;
    };
    match check_held(aside, std::slice::from_ref(found)) {
        Ok(Check::Match(h)) => match h.delete() {
            Ok(()) => None,
            Err(_) => kept,
        },
        _ => kept,
    }
}

/// A moved-aside file Pack has checked, open so that no other program can open, rename or delete it until it is
/// deleted through this handle or dropped.
struct Held {
    file: File,
    path: PathBuf,
    tuple: Tuple,
}

enum Check {
    Match(Held),
    /// It holds other bytes (the tuple read).
    Mismatch(Tuple),
    /// Another program has it open.
    InUse,
}

/// Opens `path` exclusively (Windows: no sharing, with delete access) and hashes it through that handle.
fn check_held(path: &Path, ok: &[Tuple]) -> io::Result<Check> {
    let file = match open_exclusive(path) {
        Ok(f) => f,
        Err(e) if is_sharing_violation(&e) => return Ok(Check::InUse),
        Err(e) => return Err(e),
    };
    let tuple = hash_read(&file)?;
    Ok(if ok.contains(&tuple) {
        Check::Match(Held {
            file,
            path: path.to_path_buf(),
            tuple,
        })
    } else {
        Check::Mismatch(tuple)
    })
}

#[cfg(windows)]
fn open_exclusive(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{DELETE, FILE_GENERIC_READ};
    std::fs::OpenOptions::new()
        .access_mode(FILE_GENERIC_READ | DELETE)
        .share_mode(0)
        .open(path)
}

#[cfg(windows)]
fn is_sharing_violation(e: &io::Error) -> bool {
    e.raw_os_error() == Some(windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION as i32)
}

impl Held {
    /// Deletes the checked file through its own handle, so the file deleted is the one hashed.
    #[cfg(windows)]
    fn delete(self) -> io::Result<()> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
        };
        let info = FILE_DISPOSITION_INFO { DeleteFile: true };
        // SAFETY: the handle is open for the whole call (owned by `self.file`, opened with DELETE access); `info` is a
        // valid FILE_DISPOSITION_INFO that outlives the call, and the size passed is its size.
        let ok = unsafe {
            SetFileInformationByHandle(
                self.file.as_raw_handle(),
                FileDispositionInfo,
                std::ptr::from_ref(&info).cast(),
                std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        // Closing the handle removes the file.
        drop(self.file);
        Ok(())
    }

    /// shortcut: elsewhere the file is deleted by name after the check; upgrade if Pack is used outside Windows.
    #[cfg(not(windows))]
    fn delete(self) -> io::Result<()> {
        drop(self.file);
        std::fs::remove_file(&self.path)
    }
}

#[cfg(not(windows))]
fn open_exclusive(path: &Path) -> io::Result<File> {
    File::open(path)
}

#[cfg(not(windows))]
fn is_sharing_violation(_: &io::Error) -> bool {
    false
}

/// A new temp file in `tmp` (Pack's staging folder), named with this run's prefix.
pub(super) fn new_temp(tmp: &Path, prefix: &str) -> io::Result<tempfile::NamedTempFile> {
    let dir = temp_dir_form(tmp, prefix)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix(prefix).suffix(".tmp");
    #[cfg(unix)]
    builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
    builder.tempfile_in(dir)
}

/// Writes the record: the first one (none at step 3) is created without replacing a record that appeared since; an
/// existing one must still hold `expect`, the bytes this run validated or last wrote, and is then replaced.
///
/// shortcut: between that re-read and the replacing `persist` another program could write the record, and its write
/// would be lost. The record lives in Pack's `_sdc` folder and is written under `pack.lock`, so only a program that
/// ignores both can hit the window; upgrade to a handle-held check if a user reports a lost record.
fn write_record(
    dirs: &Dirs,
    run: &Run,
    path: &Path,
    bytes: &[u8],
    expect: Option<&[u8]>,
    written: &[String],
) -> Result<(), PackError> {
    let fail = |e| failed(path, None, written, e);
    let mut temp = new_temp(&dirs.tmp, &run.prefix).map_err(fail)?;
    temp.write_all(bytes).map_err(fail)?;
    temp.as_file().sync_all().map_err(fail)?;
    let to = file_form(path).map_err(fail)?;
    let result = match expect {
        None => temp.persist_noclobber(&to).map(|_| ()),
        Some(want) => {
            match std::fs::read(path) {
                Ok(b) if b == want => {}
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(fail(e)),
                _ => return Err(stopped(path.to_path_buf(), None, written)),
            }
            temp.persist(&to).map(|_| ())
        }
    };
    match result {
        Ok(()) => Ok(()),
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
            Err(stopped(path.to_path_buf(), None, written))
        }
        Err(e) => Err(fail(e.error)),
    }
}

// Note LV1: tempfile's Windows persist hands both paths to the Win32 calls as they are, so a path that reaches
// MAX_PATH needs the long form that std::fs adds for its own calls. Each path is decided on its own length: the staged
// file in `_sdc\tmp\` is longer than the archive it becomes. Displacement and restore go through std::fs.
const DIR_LIMIT: usize = 248;
const FILE_LIMIT: usize = 260;

/// The larger of the raw and the absolute path, in bytes of the OS string (never fewer than the UTF-16 units Win32
/// counts, so a non-ASCII name converts a little early, never late).
fn os_len(p: &Path) -> io::Result<usize> {
    Ok(p.as_os_str()
        .len()
        .max(std::path::absolute(p)?.as_os_str().len()))
}

/// The form of the staging folder to create a temp file in: long when the folder or the temp files in it (a
/// separator, `prefix`, tempfile's 6 random characters and `.tmp`) reach the Win32 limits.
fn temp_dir_form(dir: &Path, prefix: &str) -> io::Result<PathBuf> {
    let n = os_len(dir)?;
    let temp_name = 1 + prefix.len() + 6 + ".tmp".len();
    if n >= DIR_LIMIT || n + temp_name >= FILE_LIMIT {
        long_form(dir)
    } else {
        Ok(dir.to_path_buf())
    }
}

/// The form of a final path for a persist: long at MAX_PATH (260, counting the NUL) or more.
fn file_form(path: &Path) -> io::Result<PathBuf> {
    if os_len(path)? >= FILE_LIMIT {
        long_form(path)
    } else {
        Ok(path.to_path_buf())
    }
}

/// `p` as an absolute verbatim (`\\?\`) path, the form Win32 file calls accept past MAX_PATH without a long-path
/// manifest (Note LV1); a UNC path takes `\\?\UNC\`, and a verbatim or device path stays as it is.
#[cfg(windows)]
fn long_form(p: &Path) -> io::Result<PathBuf> {
    use std::path::{Component, Prefix};
    let abs = std::path::absolute(p)?;
    let mut parts = abs.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return Ok(abs);
    };
    let mut out = match prefix.kind() {
        Prefix::Disk(_) => std::ffi::OsString::from(r"\\?\"),
        Prefix::UNC(server, share) => {
            let mut s = std::ffi::OsString::from(r"\\?\UNC\");
            s.push(server);
            s.push(r"\");
            s.push(share);
            s.push(parts.as_path());
            return Ok(s.into());
        }
        _ => return Ok(abs),
    };
    out.push(&abs);
    Ok(out.into())
}

/// Elsewhere paths have no MAX_PATH form to add.
#[cfg(not(windows))]
fn long_form(p: &Path) -> io::Result<PathBuf> {
    Ok(p.to_path_buf())
}
