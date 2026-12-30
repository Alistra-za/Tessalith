//! Publishing a pack: the provisional record, each target swapped in through this run's folder in `_sdc\displaced\`,
//! stale files removed, then the final record (Note IK5). A process stop at any point leaves every file at a target or
//! stale path matching an accepted entry of the record on disk, or moved aside into `displaced\`, which the next run
//! reports.
//!
//! shortcut: file contents are flushed (`sync_all`) before each `persist`, but directory entries are not flushed, so a
//! power loss (not a process crash) can lose the last rename or record write; upgrade if a user reports a damaged
//! record after a power cut.
//!
// shortcut: outside Windows the delete goes by name after the check (accepted limit 1, narrowed),
// upgrade if a user reports a lost edit. On Windows, Pack hashes and deletes through one exclusive handle
// and keeps the copy if another program holds it open.
//!
// shortcut: another program's changes inside _sdc while pack.lock is held are out of scope (accepted limit 5),
// upgrade if a user reports another tool writing there. The full rule covers what is there at the start
// and every path outside _sdc.
use super::record::{hash_read, FileEntry, Record, Tuple, Writer};
use super::{Hooks, Op, PackError, Step};
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use tempfile::TempPath;

/// Every temp file Pack makes is `_sdc\tmp\.sdc-pack-<run id>.<random>.tmp` (see `staged_run_id`).
pub(super) const TEMP_PREFIX: &str = ".sdc-pack-";

/// The length of the random part of a staged name, set on tempfile's builder (its letters and digits).
const RAND_LEN: usize = 6;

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
/// (holding `marker_text(id)`) that tells a later run the staging named `.sdc-pack-<id>.*.tmp` is a killed run's.
/// Dropping it removes the folder when it is empty, and the marker when the folder is gone and `tmp\` lists completely
/// with none of its staging left; it is declared before any staged file, so it drops after them.
pub(super) struct Run {
    pub dir: PathBuf,
    pub prefix: String,
    id: String,
    marker: PathBuf,
    tmp: PathBuf,
}

/// What Pack writes into a run marker; a `run-*` file holding anything else is not Pack's.
pub(super) fn marker_text(id: &str) -> String {
    format!("Tessalith Pack run {id}\n")
}

/// Whether `id` has the form Pack makes: hex process id, `-`, hex clock, and an optional `-<n>` retry number.
pub(super) fn is_run_id(id: &str) -> bool {
    let hex = |s: &str| !s.is_empty() && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let mut parts = id.split('-');
    let (Some(pid), Some(clock)) = (parts.next(), parts.next()) else {
        return false;
    };
    let retry = parts.next();
    hex(pid)
        && hex(clock)
        && retry.is_none_or(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        && parts.next().is_none()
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
            let made = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&marker)
                .and_then(|mut f| {
                    f.write_all(marker_text(&id).as_bytes())?;
                    f.sync_all()
                });
            match made {
                Ok(()) => {
                    return Ok(Run {
                        dir,
                        prefix: format!("{TEMP_PREFIX}{id}."),
                        id,
                        marker,
                        tmp: dirs.tmp.clone(),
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
        // A copy kept aside (a stop) keeps the folder, and the folder keeps the marker: a later run still knows its
        // files for Pack's.
        let dir_gone = match std::fs::remove_dir(&self.dir) {
            Ok(()) => true,
            Err(e) => e.kind() == io::ErrorKind::NotFound,
        };
        // A staged file whose delete failed (another program held it), or a listing that fails part way, keeps the
        // marker, so a later run removes what is left.
        let left = std::fs::read_dir(&self.tmp).map_or(true, |rd| {
            staging_left(rd.map(|e| e.map(|e| e.file_name())), &self.id)
        });
        if dir_gone && !left {
            let _ = std::fs::remove_file(&self.marker);
        }
    }
}

/// Whether the names in `tmp\` show staging of run `id`, or could not all be read (an entry lost to an error may be
/// one, so the marker stays).
fn staging_left(
    entries: impl IntoIterator<Item = io::Result<std::ffi::OsString>>,
    id: &str,
) -> bool {
    entries.into_iter().any(|e| {
        e.map_or(true, |n| {
            n.to_str()
                .and_then(staged_run_id)
                .is_some_and(|run| run == id)
        })
    })
}

/// The run id in a staged file name, when the whole name is one Pack makes: `.sdc-pack-<id>.<random>.tmp`, the id in
/// Pack's form and the random part `RAND_LEN` ASCII letters and digits (tempfile's alphabet), nothing else. The id
/// form has no `.`, so the first `.` after the prefix ends the id: `1-abc` never claims `1-abc-1`'s staging, and an
/// author's `.sdc-pack-1-abc.x7Yq2z.backup.tmp` is not staging.
pub(super) fn staged_run_id(name: &str) -> Option<&str> {
    let (id, random) = name
        .strip_prefix(TEMP_PREFIX)?
        .strip_suffix(".tmp")?
        .split_once('.')?;
    let random_ok = random.len() == RAND_LEN && random.bytes().all(|b| b.is_ascii_alphanumeric());
    (is_run_id(id) && random_ok).then_some(id)
}

/// A file this run writes: its staged copy, its new tuple, and the recorded tuple its file on disk matched at the final
/// check (`None` when there was no file).
pub(super) struct Target {
    pub name: String,
    pub temp: TempPath,
    pub new: Tuple,
    pub matched: Option<Tuple>,
    /// The file at `matched` is not recorded as this recipe's.
    pub shared: bool,
    /// Who wrote that file, when `shared` and the record says.
    pub was: Option<Writer>,
}

/// A recorded file this run does not write: the tuple its file matched at the final check, or every recorded tuple when
/// it was already gone (`present` false: nothing at its path then, so nothing is moved from there now).
pub(super) struct Stale {
    pub name: String,
    pub keep: Vec<Tuple>,
    pub present: bool,
}

/// The record as step 3 found it: its path and the bytes that were validated (`None`: there was no record).
pub(super) struct RecordFile {
    pub path: PathBuf,
    pub found: Option<Vec<u8>>,
    /// The recipe publishing, and the entries it keeps in the record without writing them.
    pub by: Writer,
    pub carried: Vec<FileEntry>,
    /// Every entry, listed or released, of the record this run found.
    pub had: Vec<FileEntry>,
}

/// `had`'s entries that `files` does not list as they were: the next record releases them, not forgets them.
pub(super) fn unlisted(had: &[FileEntry], files: &[FileEntry]) -> Vec<FileEntry> {
    let mut out: Vec<FileEntry> = Vec::new();
    for h in had {
        if !files.contains(h) && !out.contains(h) {
            out.push(h.clone());
        }
    }
    out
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

    let mut written: Vec<(String, Op)> = Vec::new();
    let mut removed = Vec::new();
    let prov = super::create_provisional(name, &targets, &stale, record);
    let provisional = prov.to_bytes();
    write_record(
        dirs,
        run,
        &record.path,
        &provisional,
        record.found.as_deref(),
        &written,
    )?;
    hooks.at(Step::A, &dirs.sdc);
    let w = Withdraw {
        dirs,
        run,
        record: &record.path,
        prov: &prov,
        provisional: &provisional,
    };

    let finals: Vec<FileEntry> = targets
        .iter()
        .map(|t| FileEntry {
            file: t.name.clone(),
            writer: Some(record.by),
            before: None,
            accepted: vec![t.new.clone()],
            pending_removal: false,
        })
        .chain(record.carried.iter().cloned())
        .collect();
    let wrote: Vec<String> = targets.iter().map(|t| t.name.clone()).collect();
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
                            Ok(Check::Mismatch | Check::InUse | Check::NotAFile) => {
                                return Err(undo(&aside, path, &t.name, &written, None, &w))
                            }
                            Err(e) => {
                                return Err(undo(&aside, path, &t.name, &written, Some(e), &w))
                            }
                        }
                    }
                    // Something is at the move's destination: nothing was moved.
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        return Err(stopped(path, None, None, &written))
                    }
                    Err(e) => return Err(failed(&path, None, &written, e)),
                }
            }
        };
        if held.is_none() {
            hooks.at(Step::AfterDisplaceTarget(n), &dirs.sdc);
        }
        if let Err(e) = t.temp.persist_noclobber(&to) {
            let collided = e.error.kind() == io::ErrorKind::AlreadyExists;
            let cause = (!collided).then_some(e.error);
            let (kept_at, back) = match held {
                None => (None, None),
                Some(h) => {
                    let aside = h.path.clone();
                    drop(h);
                    let back = restore(&aside, &path);
                    (Some(aside), Some(back))
                }
            };
            if collided || back.as_ref().is_some_and(is_taken) {
                w.entry(&t.name, &written)?;
            }
            return Err(match cause {
                None => stopped(path, kept_at, back.as_ref(), &written),
                Some(source) => failed(&path, kept_at, &written, with_back(source, back.as_ref())),
            });
        }
        hooks.at(Step::AfterInstallTarget(n), &dirs.sdc);
        let op = if held.is_some() {
            Op::Replaced
        } else {
            Op::Installed
        };
        written.push((t.name, op));
        if let Some(h) = held {
            let aside = h.path.clone();
            // The new file is at the path, so an undo keeps the old copy aside and says where.
            h.delete()
                .map_err(|e| failed(&path, Some(aside), &written, e))?;
        }
        hooks.at(Step::AfterTarget(n), &dirs.sdc);
    }

    for (n, s) in stale.iter().enumerate() {
        hooks.at(Step::BeforeStale(n), &dirs.sdc);
        let path = dirs.dest.join(&s.name);
        let aside = run.dir.join(&s.name);
        // Absent at the final check: whatever is there now is not Pack's and is never moved.
        let moved = s.present
            && match displace(&path, &aside) {
                Ok(moved) => moved,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    return Err(stopped(path, None, None, &written))
                }
                Err(e) => return Err(failed(&path, None, &written, e)),
            };
        hooks.at(Step::AfterDisplaceStale(n), &dirs.sdc);
        // Gone already (an interrupted run removed it): dropped from the record, not listed as removed.
        if moved {
            match check_held(&aside, &s.keep) {
                Ok(Check::Match(h)) => h
                    .delete()
                    .map_err(|e| undo(&aside, path.clone(), &s.name, &written, Some(e), &w))?,
                Ok(Check::Mismatch | Check::InUse | Check::NotAFile) => {
                    return Err(undo(&aside, path, &s.name, &written, None, &w))
                }
                Err(e) => return Err(undo(&aside, path, &s.name, &written, Some(e), &w)),
            }
            removed.push(s.name.clone());
            written.push((s.name.clone(), Op::Removed));
        }
        hooks.at(Step::AfterStale(n), &dirs.sdc);
    }

    let mut last = Record::new(name, finals);
    last.released = unlisted(&record.had, &last.files);
    // Now a claim ends: the run replaced the file, or it is gone.
    last.released.retain(|f| {
        !wrote.iter().any(|w| w.eq_ignore_ascii_case(&f.file))
            && !super::is_gone(&dirs.dest.join(&f.file))
    });
    let last = last.to_bytes();
    write_record(dirs, run, &record.path, &last, Some(&provisional), &written)?;
    hooks.at(Step::D, &dirs.sdc);
    Ok(removed)
}

/// `back` is how putting the moved-aside file back went; `None` when nothing was moved.
fn stopped(
    path: PathBuf,
    kept_at: Option<PathBuf>,
    back: Option<&io::Result<()>>,
    written: &[(String, Op)],
) -> PackError {
    PackError::PublishStopped {
        path,
        kept_at,
        restored: matches!(back, Some(Ok(()))),
        not_back: back.and_then(|b| b.as_ref().err()).map(why_not_back),
        written: written.to_vec(),
    }
}

fn failed(
    path: &Path,
    kept_at: Option<PathBuf>,
    written: &[(String, Op)],
    source: io::Error,
) -> PackError {
    PackError::PublishFailed {
        path: path.to_path_buf(),
        kept_at,
        written: written.to_vec(),
        source,
    }
}

fn why_not_back(e: &io::Error) -> String {
    if e.kind() == io::ErrorKind::AlreadyExists {
        "the name is already taken".into()
    } else {
        e.to_string()
    }
}

/// `cause` with why the moved-aside file did not go back, which `PublishFailed` has no place for.
fn with_back(cause: io::Error, back: Option<&io::Result<()>>) -> io::Error {
    match back {
        Some(Err(e)) => io::Error::new(
            cause.kind(),
            format!(
                "{cause}; the old file was not put back: {}",
                why_not_back(e)
            ),
        ),
        _ => cause,
    }
}

/// The one way out after `path` (the file `name`) was moved aside to `aside`: puts it back when nothing is at `path`,
/// and names the moved-aside name, which is always kept. When another file took `path` meanwhile, the record first
/// drops `name`'s entry. `cause` is an I/O error (else the file changed, is in use, or is a link).
fn undo(
    aside: &Path,
    path: PathBuf,
    name: &str,
    written: &[(String, Op)],
    cause: Option<io::Error>,
    w: &Withdraw,
) -> PackError {
    let back = restore(aside, &path);
    if is_taken(&back) {
        if let Err(e) = w.entry(name, written) {
            return e;
        }
    }
    let kept_at = Some(aside.to_path_buf());
    match cause {
        None => stopped(path, kept_at, Some(&back), written),
        Some(source) => failed(&path, kept_at, written, with_back(source, Some(&back))),
    }
}

/// Whether a restore failed because another file is at the path.
fn is_taken(back: &io::Result<()>) -> bool {
    back.as_ref()
        .is_err_and(|e| e.kind() == io::ErrorKind::AlreadyExists)
}

/// What withdrawing a path's ownership needs: the provisional record this run wrote, and where.
struct Withdraw<'a> {
    dirs: &'a Dirs,
    run: &'a Run,
    record: &'a Path,
    prov: &'a Record,
    provisional: &'a [u8],
}

impl Withdraw<'_> {
    /// Another file took `name`'s path (an install or a restore met it): the record drops the path's whole entry (the
    /// tuple Pack moved away and this run's), so a later run never takes that file, even a copy of the old one, for
    /// Pack's. A failed write is returned instead of the stop.
    fn entry(&self, name: &str, written: &[(String, Op)]) -> Result<(), PackError> {
        let mut r = self.prov.clone();
        r.files.retain(|f| f.file != name);
        write_record(
            self.dirs,
            self.run,
            self.record,
            &r.to_bytes(),
            Some(self.provisional),
            written,
        )
    }
}

/// Moves whatever entry is at `path` right now to `aside` in this run's fresh folder, never replacing a file there
/// (`AlreadyExists`); `false` when there is none. The entry moved is the entry Pack then checks, so an edit that lands
/// before the move is seen.
pub(super) fn displace(path: &Path, aside: &Path) -> io::Result<bool> {
    match move_no_replace(path, aside) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// `MoveFileExW` without `MOVEFILE_REPLACE_EXISTING` (std's rename replaces): fails when `to` exists. Same volume.
#[cfg(windows)]
fn move_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let wide = |p: &Path| -> io::Result<Vec<u16>> {
        Ok(file_form(p)?
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect())
    };
    let (from, to) = (wide(from)?, wide(to)?);
    // SAFETY: both are NUL-terminated UTF-16 strings that live for the whole call; flags 0 asks for a same-volume move
    // that fails when the destination exists.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// shortcut: elsewhere a check then a rename (the move can replace a file created in between); upgrade to
/// `renameat2(RENAME_NOREPLACE)` if Pack is used outside Windows.
#[cfg(not(windows))]
fn move_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    if std::fs::symlink_metadata(to).is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    std::fs::rename(from, to)
}

/// Puts a moved-aside file back at `path` without replacing anything there: a hard link fails when `path` exists, and
/// keeps the file's attributes, which `tempfile`'s persist would reset (and a dropped `TempPath` would delete the
/// file). The moved-aside name is never removed afterwards (a reopen by name could meet another file), so the error
/// names it either way. The link's result is returned as it is: `AlreadyExists` when another file took `path`, other
/// errors for other reasons (access, another program holding the file, a file system without hard links).
pub(super) fn restore(aside: &Path, path: &Path) -> io::Result<()> {
    std::fs::hard_link(aside, path)
}

/// A moved-aside file Pack has checked, open so that no other program can open, rename or delete it until it is
/// deleted through this handle or dropped.
pub(super) struct Held {
    file: File,
    path: PathBuf,
}

pub(super) enum Check {
    Match(Held),
    /// It holds other bytes.
    Mismatch,
    /// Another program has it open.
    InUse,
    /// A link or a folder, never followed: kept without hashing.
    NotAFile,
}

/// Opens the entry at `path` itself, not what a link points to, exclusively (Windows: no sharing, delete access),
/// keeps a link or folder as found, and hashes a file through that handle.
pub(super) fn check_held(path: &Path, ok: &[Tuple]) -> io::Result<Check> {
    // Elsewhere the open follows links, so the entry is looked at first.
    #[cfg(not(windows))]
    if !std::fs::symlink_metadata(path)?.file_type().is_file() {
        return Ok(Check::NotAFile);
    }
    let file = match open_exclusive(path) {
        Ok(f) => f,
        Err(e) if is_sharing_violation(&e) => return Ok(Check::InUse),
        Err(e) => return Err(e),
    };
    if !is_plain_file(&file.metadata()?) {
        return Ok(Check::NotAFile);
    }
    let tuple = hash_read(&file)?;
    Ok(if ok.contains(&tuple) {
        Check::Match(Held {
            file,
            path: path.to_path_buf(),
        })
    } else {
        Check::Mismatch
    })
}

/// A regular file, not a reparse point (symlink, junction) and not a folder; read through the handle, so it describes
/// the entry opened.
#[cfg(windows)]
fn is_plain_file(m: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    };
    m.file_attributes() & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY) == 0
}

#[cfg(not(windows))]
fn is_plain_file(m: &std::fs::Metadata) -> bool {
    m.file_type().is_file()
}

/// The entry itself (`FILE_FLAG_OPEN_REPARSE_POINT`: a link is opened, not its target; `FILE_FLAG_BACKUP_SEMANTICS`
/// lets a folder or junction open so it can be told apart and kept).
#[cfg(windows)]
fn open_exclusive(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
    };
    std::fs::OpenOptions::new()
        .access_mode(FILE_GENERIC_READ | DELETE)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
}

#[cfg(windows)]
fn is_sharing_violation(e: &io::Error) -> bool {
    e.raw_os_error() == Some(windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION as i32)
}

impl Held {
    /// Deletes the checked file through its own handle, so the file deleted is the one hashed.
    #[cfg(windows)]
    pub(super) fn delete(self) -> io::Result<()> {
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
    pub(super) fn delete(self) -> io::Result<()> {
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

/// A new temp file in `tmp` (Pack's staging folder, or an extract target's folder), named with this run's prefix.
pub(crate) fn new_temp(tmp: &Path, prefix: &str) -> io::Result<tempfile::NamedTempFile> {
    let dir = temp_dir_form(tmp, prefix)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix(prefix).suffix(".tmp").rand_bytes(RAND_LEN);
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
pub(super) fn write_record(
    dirs: &Dirs,
    run: &Run,
    path: &Path,
    bytes: &[u8],
    expect: Option<&[u8]>,
    written: &[(String, Op)],
) -> Result<(), PackError> {
    let fail = |e| failed(path, None, written, e);
    let mut temp = new_temp(&dirs.tmp, &run.prefix).map_err(fail)?;
    temp.write_all(bytes).map_err(fail)?;
    temp.as_file().sync_all().map_err(fail)?;
    let to = file_form(path).map_err(fail)?;
    let result = match expect {
        None => temp.persist_noclobber(&to).map(|_| ()),
        Some(want) => {
            // The entry itself must still be a file: a link is never read through or replaced.
            match std::fs::symlink_metadata(path) {
                Ok(m) if super::is_link(&m) => {
                    return Err(stopped(path.to_path_buf(), None, None, written))
                }
                _ => {}
            }
            match std::fs::read(path) {
                Ok(b) if b == want => {}
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(fail(e)),
                _ => return Err(stopped(path.to_path_buf(), None, None, written)),
            }
            temp.persist(&to).map(|_| ())
        }
    };
    match result {
        Ok(()) => Ok(()),
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
            Err(stopped(path.to_path_buf(), None, None, written))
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
/// separator, `prefix`, the `RAND_LEN` random characters and `.tmp`) reach the Win32 limits.
fn temp_dir_form(dir: &Path, prefix: &str) -> io::Result<PathBuf> {
    let n = os_len(dir)?;
    let temp_name = 1 + prefix.len() + RAND_LEN + ".tmp".len();
    if n >= DIR_LIMIT || n + temp_name >= FILE_LIMIT {
        long_form(dir)
    } else {
        Ok(dir.to_path_buf())
    }
}

/// The form of a final path for a persist: long at MAX_PATH (260, counting the NUL) or more.
pub(crate) fn file_form(path: &Path) -> io::Result<PathBuf> {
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

pub(super) enum Hold {
    File {
        held: Held,
        seen: crate::archive::Seen,
    },
    InUse,
    NotAFile,
    Missing,
}

/// Opens the entry itself, unread. The observation describes the open file.
pub(super) fn hold(path: &Path) -> io::Result<Hold> {
    #[cfg(not(windows))]
    match std::fs::symlink_metadata(path) {
        Ok(m) if !m.is_file() => return Ok(Hold::NotAFile),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Hold::Missing),
        Err(e) => return Err(e),
    }
    let file = match open_exclusive(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Hold::Missing),
        Err(e) if is_sharing_violation(&e) => return Ok(Hold::InUse),
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    if !is_plain_file(&meta) {
        return Ok(Hold::NotAFile);
    }
    let seen = crate::archive::Seen {
        len: meta.len(),
        modified: meta.modified().ok(),
    };
    Ok(Hold::File {
        held: Held {
            file,
            path: path.to_path_buf(),
        },
        seen,
    })
}

impl Held {
    /// A failed move returns the same handle at its original path.
    #[cfg(windows)]
    pub(super) fn move_to(mut self, to: &Path) -> Result<Held, (Held, io::Error)> {
        use std::mem::{offset_of, size_of};
        use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
        use windows_sys::Win32::Storage::FileSystem::{
            FileRenameInfo, SetFileInformationByHandle, FILE_RENAME_INFO,
        };

        let path = match file_form(to) {
            Ok(path) => path,
            Err(e) => return Err((self, e)),
        };
        let name: Vec<u16> = path.as_os_str().encode_wide().collect();
        let name_bytes = name.len() * size_of::<u16>();
        let header_bytes = offset_of!(FILE_RENAME_INFO, FileName);
        let bytes =
            (header_bytes + name_bytes + size_of::<u16>()).max(size_of::<FILE_RENAME_INFO>());
        let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let info = storage.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        // SAFETY: storage has pointer alignment and room for the header and UTF-16 tail.
        // Zero initialization leaves ReplaceIfExists false and RootDirectory null for the absolute path.
        let ok = unsafe {
            (*info).FileNameLength = name_bytes as u32;
            std::ptr::copy_nonoverlapping(
                name.as_ptr(),
                info.cast::<u8>().add(header_bytes).cast::<u16>(),
                name.len(),
            );
            SetFileInformationByHandle(
                self.file.as_raw_handle(),
                FileRenameInfo,
                info.cast(),
                bytes as u32,
            )
        };
        if ok == 0 {
            return Err((self, io::Error::last_os_error()));
        }
        self.path = to.to_path_buf();
        Ok(self)
    }

    /// shortcut: outside Windows the move and delete use a pathname without handle exclusion.
    /// Upgrade to a platform-specific no-replace move and an identity check when supported there.
    #[cfg(not(windows))]
    pub(super) fn move_to(mut self, to: &Path) -> Result<Held, (Held, io::Error)> {
        match move_no_replace(&self.path, to) {
            Ok(()) => {
                self.path = to.to_path_buf();
                Ok(self)
            }
            Err(e) => Err((self, e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listing_that_breaks_off_keeps_the_marker() {
        let names = |v: Vec<io::Result<&str>>| {
            v.into_iter()
                .map(|r| r.map(std::ffi::OsString::from))
                .collect::<Vec<_>>()
        };
        // An entry that could not be read may be this run's staging.
        assert!(
            staging_left(
                names(vec![Ok("notes.txt"), Err(io::Error::other("lost"))]),
                "1-abc"
            ),
            "an entry that could not be read keeps the marker"
        );
        // Only the whole run id counts.
        assert!(!staging_left(
            names(vec![Ok(".sdc-pack-1-abc-1.x7Yq2z.tmp")]),
            "1-abc"
        ));
        assert!(staging_left(
            names(vec![Ok(".sdc-pack-1-abc.x7Yq2z.tmp")]),
            "1-abc"
        ));
        assert!(!staging_left(names(vec![Ok("notes.txt")]), "1-abc"));
    }

    #[test]
    fn only_names_pack_makes_are_staging() {
        assert_eq!(staged_run_id(".sdc-pack-1-abc.x7Yq2z.tmp"), Some("1-abc"));
        assert_eq!(
            staged_run_id(".sdc-pack-1-abc-2.ABC019.tmp"),
            Some("1-abc-2")
        );
        for n in [
            ".sdc-pack-1-abc.x7Yq2z.backup.tmp",
            ".sdc-pack-1-abc.x7Yq2.tmp",
            ".sdc-pack-1-abc.x7Yq2z9.tmp",
            ".sdc-pack-1-abc.x7Yq2-.tmp",
            ".sdc-pack-1-abc.x7Yq2\u{e9}.tmp",
            ".sdc-pack-1-abc..tmp",
            ".sdc-pack-1-abc.x7Yq2z.TMP",
            ".sdc-pack-1-ABC.x7Yq2z.tmp",
        ] {
            assert_eq!(staged_run_id(n), None, "{n}");
        }
    }

    #[test]
    #[cfg(windows)]
    fn a_link_entry_is_kept_unread() {
        // A junction (no privilege needed, unlike a file symlink) is a reparse entry: kept, never hashed or deleted.
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("inside.txt"), b"keep").unwrap();
        let link = dir.path().join("link");
        let made = std::process::Command::new("cmd")
            .arg("/c")
            .arg("mklink")
            .arg("/J")
            .arg(&link)
            .arg(&target)
            .output()
            .is_ok_and(|o| o.status.success());
        if !made {
            eprintln!("skipped: this system refused to make a junction");
            return;
        }
        assert!(matches!(check_held(&link, &[]), Ok(Check::NotAFile)));
        assert!(link.exists());
        assert_eq!(std::fs::read(target.join("inside.txt")).unwrap(), b"keep");
        // A plain file is read.
        let file = dir.path().join("f.bin");
        std::fs::write(&file, b"x").unwrap();
        assert!(matches!(check_held(&file, &[]), Ok(Check::Mismatch)));
    }

    /// Q184: a network path takes `\\?\UNC\`, and a verbatim one stays as it is.
    #[test]
    #[cfg(windows)]
    fn the_long_form_of_a_network_path() {
        for (from, long) in [
            (r"\\server\share\x", r"\\?\UNC\server\share\x"),
            (r"\\?\UNC\server\share\x", r"\\?\UNC\server\share\x"),
            (r"C:\x", r"\\?\C:\x"),
        ] {
            assert_eq!(
                long_form(Path::new(from)).unwrap().as_os_str(),
                long,
                "{from}"
            );
        }
    }

    #[test]
    fn a_failed_put_back_is_added_to_the_cause() {
        let told = |back: Option<io::Result<()>>| {
            let cause = io::Error::new(io::ErrorKind::NotFound, "cause");
            let e = with_back(cause, back.as_ref());
            assert_eq!(e.kind(), io::ErrorKind::NotFound);
            e.to_string()
        };
        assert_eq!(told(None), "cause");
        assert_eq!(told(Some(Ok(()))), "cause");
        assert_eq!(
            told(Some(Err(io::Error::other("held")))),
            "cause; the old file was not put back: held"
        );
        assert_eq!(
            told(Some(Err(io::ErrorKind::AlreadyExists.into()))),
            "cause; the old file was not put back: the name is already taken"
        );
    }
}
