//! Publishing a pack: the provisional record, each target swapped in through `_sdc\displaced\`, stale files removed,
//! then the final record (Note IK5). A process stop at any point leaves every file at a target or stale path matching
//! an accepted entry of the record on disk, or moved aside into `displaced\`, which the next run reports.
//!
//! shortcut: file contents are flushed (`sync_all`) before each `persist`, but directory entries are not flushed, so a
//! power loss (not a process crash) can lose the last rename or record write; upgrade if a user reports a damaged
//! record after a power cut.
//!
//! shortcut: an edit written through a handle another program opened before Pack ran (with delete sharing) can land
//! after Pack hashed the moved-aside file and before Pack deletes it, and is then lost. Every Tessalith export that
//! checks a recorded hash has the same limit; upgrade to holding the displaced file open without write sharing from
//! the hash to the delete if a user reports a lost edit.
use super::record::{hash_file, FileEntry, Record, Tuple};
use super::{io_at, Hooks, PackError, Step};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use tempfile::TempPath;

/// Every temp file Pack makes is `_sdc\tmp\.sdc-pack-*.tmp`.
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
    name: &str,
    targets: Vec<Target>,
    stale: Vec<Stale>,
    record: &RecordFile,
    hooks: &mut Hooks,
) -> Result<Vec<String>, PackError> {
    let mut written: Vec<String> = Vec::new();
    let mut removed = Vec::new();
    let accepted: Vec<Vec<Tuple>> = targets
        .iter()
        .map(|t| {
            let mut v: Vec<Tuple> = t.matched.iter().cloned().collect();
            if !v.contains(&t.new) {
                v.push(t.new.clone());
            }
            v
        })
        .collect();
    let provisional = Record::new(
        name,
        targets
            .iter()
            .zip(&accepted)
            .map(|(t, a)| FileEntry {
                file: t.name.clone(),
                accepted: a.clone(),
                pending_removal: false,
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
    for (n, (t, ok)) in targets.into_iter().zip(&accepted).enumerate() {
        hooks.at(Step::BeforeTarget(n), &dirs.sdc);
        let path = dirs.dest.join(&t.name);
        let aside = displace(dirs, &path, &t.name)?;
        hooks.at(Step::AfterDisplaceTarget(n), &dirs.sdc);
        if let Some(d) = &aside {
            if !matches(d, ok)? {
                let kept_at = restore(d, &path);
                return Err(stopped(path, kept_at, &written));
            }
        }
        let to = file_form(&path).map_err(io_at(&path))?;
        if let Err(e) = t.temp.persist_noclobber(&to) {
            // A file appeared at T after the displacement: it is never touched.
            let kept_at = aside.as_deref().and_then(|d| restore(d, &path));
            return Err(if e.error.kind() == io::ErrorKind::AlreadyExists {
                stopped(path, kept_at, &written)
            } else {
                PackError::Io {
                    path,
                    source: e.error,
                }
            });
        }
        hooks.at(Step::AfterInstallTarget(n), &dirs.sdc);
        if let Some(d) = &aside {
            std::fs::remove_file(d).map_err(io_at(d))?;
        }
        written.push(t.name);
        hooks.at(Step::AfterTarget(n), &dirs.sdc);
    }

    for (n, s) in stale.iter().enumerate() {
        hooks.at(Step::BeforeStale(n), &dirs.sdc);
        let path = dirs.dest.join(&s.name);
        let aside = displace(dirs, &path, &s.name)?;
        hooks.at(Step::AfterDisplaceStale(n), &dirs.sdc);
        // Gone already (an interrupted run removed it): dropped from the record, not listed as removed.
        if let Some(d) = &aside {
            if !matches(d, &s.keep)? {
                let kept_at = restore(d, &path);
                return Err(stopped(path, kept_at, &written));
            }
            std::fs::remove_file(d).map_err(io_at(d))?;
            removed.push(s.name.clone());
            written.push(s.name.clone());
        }
        hooks.at(Step::AfterStale(n), &dirs.sdc);
    }

    let last = Record::new(name, finals).to_bytes();
    write_record(dirs, &record.path, &last, Some(&provisional), &written)?;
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

/// Whether the file at `p` matches one of `ok` (streamed hash and size).
fn matches(p: &Path, ok: &[Tuple]) -> Result<bool, PackError> {
    Ok(hash_file(p)
        .map_err(io_at(p))?
        .is_some_and(|t| ok.contains(&t)))
}

/// Moves whatever file is at `path` right now to a fresh name in `displaced\`; `None` when there is none. The file
/// moved is the file Pack then checks, so an edit that lands before the move is seen.
fn displace(dirs: &Dirs, path: &Path, name: &str) -> Result<Option<PathBuf>, PackError> {
    let mut n = 1u32;
    let aside = loop {
        let p = dirs.displaced.join(format!("{n}-{name}"));
        if !p.exists() {
            break p;
        }
        n += 1;
    };
    match std::fs::rename(path, &aside) {
        Ok(()) => Ok(Some(aside)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(PackError::Io {
            path: path.to_path_buf(),
            source: e,
        }),
    }
}

/// Puts a moved-aside file back at `path` without replacing anything there: a hard link fails when `path` exists, and
/// keeps the file's attributes, which `tempfile`'s persist would reset (and a dropped `TempPath` would delete the file).
/// Returns where the file stays when it could not go back.
fn restore(aside: &Path, path: &Path) -> Option<PathBuf> {
    match std::fs::hard_link(aside, path) {
        Ok(()) => {
            // The file is back at `path`; a second name left in `displaced\` is reported by the next run.
            let _ = std::fs::remove_file(aside);
            None
        }
        Err(_) => Some(aside.to_path_buf()),
    }
}

/// A new temp file in `tmp` (Pack's staging folder).
pub(super) fn new_temp(tmp: &Path) -> io::Result<tempfile::NamedTempFile> {
    let dir = temp_dir_form(tmp)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix(TEMP_PREFIX).suffix(".tmp");
    #[cfg(unix)]
    builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
    builder.tempfile_in(dir)
}

/// Writes the record: the first one (none at step 3) is created without replacing a record that appeared since; an
/// existing one must still hold `expect`, the bytes this run validated or last wrote, and is then replaced.
fn write_record(
    dirs: &Dirs,
    path: &Path,
    bytes: &[u8],
    expect: Option<&[u8]>,
    written: &[String],
) -> Result<(), PackError> {
    let mut temp = new_temp(&dirs.tmp).map_err(io_at(&dirs.tmp))?;
    temp.write_all(bytes).map_err(io_at(temp.path()))?;
    temp.as_file().sync_all().map_err(io_at(temp.path()))?;
    let to = file_form(path).map_err(io_at(path))?;
    let result = match expect {
        None => temp.persist_noclobber(&to).map(|_| ()),
        Some(want) => {
            match std::fs::read(path) {
                Ok(b) if b == want => {}
                Err(e) if e.kind() != io::ErrorKind::NotFound => {
                    return Err(PackError::Io {
                        path: path.to_path_buf(),
                        source: e,
                    })
                }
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
        Err(e) => Err(PackError::Io {
            path: path.to_path_buf(),
            source: e.error,
        }),
    }
}

// Note LV1: tempfile's Windows persist hands both paths to the Win32 calls as they are, so a path that reaches
// MAX_PATH needs the long form that std::fs adds for its own calls. Each path is decided on its own length: the staged
// file in `_sdc\tmp\` is longer than the archive it becomes. Displacement and restore go through std::fs.
const DIR_LIMIT: usize = 248;
const FILE_LIMIT: usize = 260;
/// A separator, the prefix, tempfile's 6 random characters and `.tmp`.
const TEMP_NAME: usize = 1 + TEMP_PREFIX.len() + 6 + ".tmp".len();

/// The larger of the raw and the absolute path, in bytes of the OS string (never fewer than the UTF-16 units Win32
/// counts, so a non-ASCII name converts a little early, never late).
fn os_len(p: &Path) -> io::Result<usize> {
    Ok(p.as_os_str()
        .len()
        .max(std::path::absolute(p)?.as_os_str().len()))
}

/// The form of the staging folder to create a temp file in: long when the folder or the temp files in it reach the
/// Win32 limits.
fn temp_dir_form(dir: &Path) -> io::Result<PathBuf> {
    let n = os_len(dir)?;
    if n >= DIR_LIMIT || n + TEMP_NAME >= FILE_LIMIT {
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
