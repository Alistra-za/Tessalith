//! The one export writer (Note LY, spec §3.1). Every write observes its destination, judges it against the caller's
//! claim, then publishes a new file no-clobber or replaces an owned one after a re-check right before the swap.
//! Threat model FS-T1: a file changed while Tessalith is not writing it is never overwritten or deleted.
use crate::policy::SourceStamp;
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

/// Lower-case hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The key of a hash record for an exported file: its absolute path, `/`-separated and lower-cased (the formula of
/// the GUI's `history::record_key`).
pub fn path_key(path: &Path) -> String {
    std::path::absolute(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .replace('\\', "/")
        .to_lowercase()
}

/// What was at a destination when it was looked at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Observation {
    Absent,
    Present { sha256: String },
    Unreadable(String),
}

/// Read and hash `path` once. A missing file (or folder on its way) is `Absent`; any other error is `Unreadable`.
pub fn observe(path: &Path) -> Observation {
    match File::open(path).and_then(hash_reader) {
        Ok(sha256) => Observation::Present { sha256 },
        Err(e) if e.kind() == io::ErrorKind::NotFound => Observation::Absent,
        Err(e) => Observation::Unreadable(e.to_string()),
    }
}

fn hash_reader(mut r: impl Read) -> io::Result<String> {
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        match r.read(&mut buf) {
            Ok(0) => return Ok(hex::encode(hasher.finalize())),
            Ok(n) => hasher.update(&buf[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// A shape test on an existing file's bytes ([`Claim::accept`]).
pub type Accept = dyn Fn(&[u8]) -> bool + Sync;

/// What makes an existing file Tessalith's. `Claim::default()` means nothing existing is ours.
#[derive(Default)]
pub struct Claim<'a> {
    /// The hash Tessalith recorded writing at this path.
    pub recorded_sha256: Option<&'a str>,
    /// A record from before hashes: its size and mtime right after the write (P1).
    pub legacy_stamp: Option<SourceStamp>,
    /// The hash the user approved overwriting. When set it alone decides.
    pub approved_sha256: Option<&'a str>,
    /// A shape test on the file's bytes (FO12's cube marker).
    pub accept: Option<&'a Accept>,
    /// Any observed file is ours. Never applies to a destination observed absent.
    pub any: bool,
}

/// Why a file was not written.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub enum NotWrittenReason {
    Unrecorded,
    Changed,
    Unreadable(String),
    AppearedDuringExport,
    ChangedDuringExport,
    ChangedSinceApproved,
}

impl fmt::Display for NotWrittenReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotWrittenReason::Unrecorded => {
                f.write_str("exists, and Tessalith has no record of writing it")
            }
            NotWrittenReason::Changed => f.write_str("changed since Tessalith wrote it"),
            NotWrittenReason::Unreadable(e) => write!(f, "could not be read ({e})"),
            NotWrittenReason::AppearedDuringExport => f.write_str("appeared during the export"),
            NotWrittenReason::ChangedDuringExport => f.write_str("changed during the export"),
            NotWrittenReason::ChangedSinceApproved => {
                f.write_str("changed since you chose to overwrite it")
            }
        }
    }
}

/// A file Tessalith would have written but did not. `disk_sha256` is the hash seen there, when it could be read.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct NotWritten {
    pub path: PathBuf,
    pub reason: NotWrittenReason,
    pub disk_sha256: Option<String>,
}

impl fmt::Display for NotWritten {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.reason)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Written {
    Created,
    Replaced,
    // Equal bytes were already there; nothing was written.
    Adopted,
}

/// The result of [`publish`]. `sha256` is the hash of the buffer, never a re-read of the destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Done {
        kind: Written,
        sha256: String,
        stamp: Option<SourceStamp>,
    },
    NotWritten(NotWritten),
}

/// Publish `bytes` at `path` (spec C4). `first` is the observation the caller made before encoding, or `None` to
/// observe now. A destination observed absent is published no-clobber under every claim. An existing one is replaced
/// only when `claim` makes it ours and it is unchanged at a re-check right before the swap. Equal bytes are adopted
/// without a write. A folder at `path` is an error; any other I/O error names `path` as given.
pub fn publish(
    path: &Path,
    bytes: &[u8],
    claim: &Claim,
    first: Option<Observation>,
) -> io::Result<Outcome> {
    if std::fs::metadata(path).is_ok_and(|m| m.is_dir()) {
        return Err(io::Error::new(
            io::ErrorKind::IsADirectory,
            format!("{} is a folder", path.display()),
        ));
    }
    publish_checked(path, bytes, claim, first)
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))
}

fn publish_checked(
    path: &Path,
    bytes: &[u8],
    claim: &Claim,
    first: Option<Observation>,
) -> io::Result<Outcome> {
    let sha256 = sha256_hex(bytes);
    let supplied = first.is_some();
    // The hash the destination had when it was judged ours; `None` for a new file.
    let replacing = match first.unwrap_or_else(|| observe(path)) {
        Observation::Unreadable(e) => {
            return Ok(refused(path, NotWrittenReason::Unreadable(e), None));
        }
        Observation::Absent => None,
        Observation::Present { sha256: disk } if disk == sha256 => {
            // BV3: equal bytes are adopted without a write. A supplied observation may be stale after encoding.
            let now = if supplied {
                observe(path)
            } else {
                Observation::Present { sha256: disk }
            };
            match now {
                Observation::Present { sha256: now } if now == sha256 => {
                    return Ok(Outcome::Done {
                        kind: Written::Adopted,
                        sha256,
                        stamp: SourceStamp::of(path),
                    });
                }
                Observation::Absent => None,
                now => {
                    let disk = present(now);
                    return Ok(refused(path, NotWrittenReason::ChangedDuringExport, disk));
                }
            }
        }
        Observation::Present { sha256: disk } => match judge(path, &disk, claim) {
            Some(reason) => return Ok(refused(path, reason, Some(disk))),
            None => Some(disk),
        },
    };

    let (mut temp, _) = stage(path)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    // `TempPath::keep` sets the staged file's attributes to NORMAL now, before the re-check, so nothing but the move
    // runs after it (review r3 C1). From here `Staged` removes the staged file unless the move is made.
    let mut staged = Staged {
        path: temp.into_temp_path().keep().map_err(|e| e.error)?,
        moved: false,
    };
    let swap = match replacing {
        Some(_) => Some(Swap::new(&staged.path, path)?),
        None => None,
    };
    run_hook(Kind::BeforeSwap, path);
    match &replacing {
        Some(disk) => match observe(path) {
            Observation::Present { sha256: now } if now == *disk => {}
            now => {
                let disk = present(now);
                return Ok(refused(path, NotWrittenReason::ChangedDuringExport, disk));
            }
        },
        None if !absent(path) => {
            let disk = present(observe(path));
            return Ok(refused(path, NotWrittenReason::AppearedDuringExport, disk));
        }
        None => {}
    }
    let kind = match swap {
        Some(swap) => {
            swap.replace()?;
            Written::Replaced
        }
        None => {
            if !move_noclobber(&staged.path, path)? {
                let disk = present(observe(path));
                return Ok(refused(path, NotWrittenReason::AppearedDuringExport, disk));
            }
            Written::Created
        }
    };
    staged.moved = true;
    run_hook(Kind::AfterPublish, path);
    Ok(Outcome::Done {
        kind,
        sha256,
        stamp: SourceStamp::of(path),
    })
}

/// Why an existing file whose bytes hash to `disk` is not ours under `claim`, or `None` when it is.
fn judge(path: &Path, disk: &str, claim: &Claim) -> Option<NotWrittenReason> {
    // An approval alone decides: a record, a stamp or a shape cannot rescue a file approved under another hash.
    if let Some(approved) = claim.approved_sha256 {
        return (approved != disk).then_some(NotWrittenReason::ChangedSinceApproved);
    }
    // P1: a legacy record counts while the file's size and mtime still match it.
    let stamp_matches = || {
        claim
            .legacy_stamp
            .is_some_and(|s| SourceStamp::of(path) == Some(s))
    };
    // The shape test needs the bytes, and they count only when they are the bytes observed.
    let accepted = || {
        claim.accept.is_some_and(|accept| {
            std::fs::read(path).is_ok_and(|b| sha256_hex(&b) == disk && accept(&b))
        })
    };
    if claim.any || claim.recorded_sha256 == Some(disk) || stamp_matches() || accepted() {
        None
    } else if claim.recorded_sha256.is_some() || claim.legacy_stamp.is_some() {
        Some(NotWrittenReason::Changed)
    } else {
        Some(NotWrittenReason::Unrecorded)
    }
}

fn refused(path: &Path, reason: NotWrittenReason, disk_sha256: Option<String>) -> Outcome {
    Outcome::NotWritten(NotWritten {
        path: path.to_path_buf(),
        reason,
        disk_sha256,
    })
}

fn present(o: Observation) -> Option<String> {
    match o {
        Observation::Present { sha256 } => Some(sha256),
        Observation::Absent | Observation::Unreadable(_) => None,
    }
}

/// A metadata check only: a new output's budget has no hash of its destination (spec C5).
fn absent(path: &Path) -> bool {
    matches!(std::fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

/// The staged file of a `publish`, removed on drop unless the move was made.
struct Staged {
    path: PathBuf,
    moved: bool,
}

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.moved {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// The replacing move of a `publish`, its paths prepared before the re-check so that only the move runs after it.
#[cfg(windows)]
struct Swap(Vec<u16>, Vec<u16>);

#[cfg(windows)]
impl Swap {
    fn new(from: &Path, to: &Path) -> io::Result<Swap> {
        Ok(Swap(wide(&long_form(from)?), wide(&long_form(to)?)))
    }

    fn replace(self) -> io::Result<()> {
        use windows_sys::Win32::Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        };
        // shortcut: FS-T1 R1 - a write between the re-check and this rename is replaced; Windows has no replace-if-unchanged.
        // SAFETY: both arguments are NUL-terminated UTF-16 paths that live across the call.
        let ok = unsafe {
            MoveFileExW(
                self.0.as_ptr(),
                self.1.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(not(windows))]
struct Swap(PathBuf, PathBuf);

#[cfg(not(windows))]
impl Swap {
    fn new(from: &Path, to: &Path) -> io::Result<Swap> {
        Ok(Swap(from.to_path_buf(), to.to_path_buf()))
    }

    fn replace(self) -> io::Result<()> {
        // shortcut: non-Windows replaces with a plain rename after the same re-check; Windows is the supported target.
        std::fs::rename(&self.0, &self.1)
    }
}

/// `p` as a NUL-terminated UTF-16 string for a Win32 call.
#[cfg(windows)]
fn wide(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    p.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// The folder `path` is in (`.` for a bare name).
fn folder_of(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

/// A `.sdc-*.tmp` staged in `path`'s folder (created when missing), and the path to publish it at.
fn stage(path: &Path) -> io::Result<(tempfile::NamedTempFile, PathBuf)> {
    let dir = folder_of(path);
    std::fs::create_dir_all(dir)?;
    // Note LV1: tempfile's Windows persist hands both paths to the Win32 calls as they are, so a path that reaches
    // MAX_PATH needs the long form that std::fs adds for its own calls. Below that the paths stay as given, so an
    // error names the path the user knows.
    let (dir, path) = if needs_long_form(dir, path)? {
        (long_form(dir)?, long_form(path)?)
    } else {
        (dir.to_path_buf(), path.to_path_buf())
    };
    let mut builder = tempfile::Builder::new();
    builder.prefix(".sdc-").suffix(".tmp");
    #[cfg(unix)]
    builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
    Ok((builder.tempfile_in(&dir)?, path))
}

/// Publish a complete new file without replacing a destination that appeared meanwhile.
/// Only a collision at the final move is a skip. Staging and other move errors fail the job.
pub fn publish_new(path: &Path, bytes: &[u8]) -> io::Result<bool> {
    let (mut temp, target) = stage(path)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    run_hook(Kind::BeforeSwap, path);
    match temp.persist_noclobber(&target) {
        Ok(_) => {
            run_hook(Kind::AfterPublish, path);
            Ok(true)
        }
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e.error),
    }
}

/// Stream `input` into a staged temp while hashing it, then publish it no-clobber. Returns the hash of the bytes
/// streamed, or `None` when `path` exists by then. A failed read leaves nothing at `path` and no temp.
pub fn publish_stream(path: &Path, mut input: impl Read) -> io::Result<Option<String>> {
    let (mut temp, target) = stage(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = match input.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        hasher.update(&buf[..n]);
        temp.write_all(&buf[..n])?;
    }
    temp.as_file().sync_all()?;
    run_hook(Kind::BeforeSwap, path);
    match temp.persist_noclobber(&target) {
        Ok(_) => {
            run_hook(Kind::AfterPublish, path);
            Ok(Some(hex::encode(hasher.finalize())))
        }
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => Ok(None),
        Err(e) => Err(e.error),
    }
}

/// One same-folder move that never replaces (FS-T1 rule 2: no link-then-unlink, no copy fallback). `Ok(false)` when
/// `to` exists; any other failure is an error, and `from` is untouched. Not tempfile's `persist_noclobber`, which sets
/// the source's attributes before the move and again after a refusal, altering a file that may not be ours.
pub fn rename_noclobber(from: &Path, to: &Path) -> io::Result<bool> {
    run_hook(Kind::BeforeSwap, to);
    let moved = move_noclobber(from, to)?;
    if moved {
        run_hook(Kind::AfterPublish, to);
    }
    Ok(moved)
}

/// `rename_noclobber` without its hooks, for the moves inside `publish` and `remove_if`.
#[cfg(windows)]
fn move_noclobber(from: &Path, to: &Path) -> io::Result<bool> {
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS};
    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};
    let (long_from, long_to) = (long_form(from)?, long_form(to)?);
    one_folder(from, to, &long_from, &long_to)?;
    let (from_w, to_w) = (wide(&long_from), wide(&long_to));
    // SAFETY: both arguments are NUL-terminated UTF-16 paths that live across the call.
    if unsafe { MoveFileExW(from_w.as_ptr(), to_w.as_ptr(), MOVEFILE_WRITE_THROUGH) } != 0 {
        return Ok(true);
    }
    let e = io::Error::last_os_error();
    match e.raw_os_error().and_then(|c| u32::try_from(c).ok()) {
        Some(ERROR_ALREADY_EXISTS | ERROR_FILE_EXISTS) => Ok(false),
        _ => Err(e),
    }
}

#[cfg(not(windows))]
fn move_noclobber(from: &Path, to: &Path) -> io::Result<bool> {
    one_folder(
        from,
        to,
        &std::path::absolute(from)?,
        &std::path::absolute(to)?,
    )?;
    // shortcut: non-Windows has no no-replace move here; Windows is the supported target.
    if std::fs::symlink_metadata(to).is_ok() {
        return Ok(false);
    }
    std::fs::rename(from, to).map(|()| true)
}

/// `Err(InvalidInput)` unless the absolute forms of `from` and `to` share a folder (ASCII case folded, as Windows
/// compares names).
fn one_folder(from: &Path, to: &Path, abs_from: &Path, abs_to: &Path) -> io::Result<()> {
    let same = match (abs_from.parent(), abs_to.parent()) {
        (Some(a), Some(b)) => a
            .as_os_str()
            .as_encoded_bytes()
            .eq_ignore_ascii_case(b.as_os_str().as_encoded_bytes()),
        _ => false,
    };
    if same {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        format!(
            "{} and {} are not in one folder",
            from.display(),
            to.display()
        ),
    ))
}

/// What [`remove_if`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Removed {
    Removed,
    Absent,
    // The bytes were not the expected ones; the file is back at its name.
    Different,
    // The bytes were not the expected ones and the name was taken meanwhile; the file is kept here.
    KeptAs(PathBuf),
    // The file could not be read (or deleted) after the move aside; it is kept at `kept_at`.
    Unreadable { kept_at: PathBuf, error: String },
}

impl Removed {
    /// The path a caller must name: where a file that was not removed now is, when that is not simply its name.
    pub fn retained(&self) -> Option<&Path> {
        match self {
            Removed::KeptAs(p) | Removed::Unreadable { kept_at: p, .. } => Some(p),
            Removed::Removed | Removed::Absent | Removed::Different => None,
        }
    }
}

/// Delete `path` only if its bytes hash to `sha256` (spec C4). The file is first moved aside to a fresh
/// `.sdc-del-<n>.tmp` in its folder, then hashed and deleted through one handle, so the bytes deleted are the bytes
/// hashed and nothing is deleted by name. A file that does not match goes back to its name, or to the first free
/// `<name>.kept-<n>` when that name was taken meanwhile.
pub fn remove_if(path: &Path, sha256: &str) -> io::Result<Removed> {
    let named = |e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", path.display()));
    let dir = folder_of(path);
    let mut aside = None;
    for n in 0..1000 {
        let candidate = dir.join(format!(".sdc-del-{n}.tmp"));
        match move_noclobber(path, &candidate) {
            Ok(true) => {
                aside = Some(candidate);
                break;
            }
            Ok(false) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Removed::Absent),
            Err(e) => return Err(named(e)),
        }
    }
    let Some(aside) = aside else {
        let e = io::Error::new(
            io::ErrorKind::AlreadyExists,
            "no free name to move it aside",
        );
        return Err(named(e));
    };
    run_hook(Kind::AfterAside, path);
    let checked = open_aside(&aside).and_then(|file| {
        let disk = hash_reader(&file)?;
        Ok((file, disk))
    });
    let error = match checked {
        Ok((file, disk)) if disk == sha256 => match delete_through(file, &aside) {
            Ok(()) => return Ok(Removed::Removed),
            Err(e) => e,
        },
        Ok((file, _)) => {
            drop(file);
            return match put_back(&aside, path) {
                Ok(None) => Ok(Removed::Different),
                Ok(Some(kept)) => Ok(Removed::KeptAs(kept)),
                Err(e) => Err(named(io::Error::new(
                    e.kind(),
                    format!("kept at {}: {e}", aside.display()),
                ))),
            };
        }
        Err(e) => e,
    };
    let kept_at = match put_back(&aside, path) {
        Ok(None) => path.to_path_buf(),
        Ok(Some(kept)) => kept,
        Err(_) => aside,
    };
    Ok(Removed::Unreadable {
        kept_at,
        error: error.to_string(),
    })
}

/// Move the aside file back to `path`, or to the first free `<name>.kept-<n>` beside it. `None` when it is home.
fn put_back(aside: &Path, path: &Path) -> io::Result<Option<PathBuf>> {
    if move_noclobber(aside, path)? {
        return Ok(None);
    }
    let name = path.file_name().unwrap_or_default();
    for n in 1..1000 {
        let mut kept = name.to_os_string();
        kept.push(format!(".kept-{n}"));
        let kept = path.with_file_name(kept);
        if move_noclobber(aside, &kept)? {
            return Ok(Some(kept));
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free .kept name",
    ))
}

/// The aside file, opened with no sharing and DELETE access so it can be deleted through this handle.
#[cfg(windows)]
fn open_aside(aside: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Foundation::GENERIC_READ;
    use windows_sys::Win32::Storage::FileSystem::DELETE;
    File::options()
        .access_mode(GENERIC_READ | DELETE)
        .share_mode(0)
        .open(aside)
}

#[cfg(not(windows))]
fn open_aside(aside: &Path) -> io::Result<File> {
    File::open(aside)
}

/// Mark the hashed handle's file for deletion; it goes when the handle closes.
#[cfg(windows)]
fn delete_through(file: File, _aside: &Path) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
    };
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: `file` is an open handle with DELETE access for the whole call, and `info` is a live
    // `FILE_DISPOSITION_INFO` of the size passed.
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&raw const info).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    drop(file);
    Ok(())
}

#[cfg(not(windows))]
fn delete_through(file: File, aside: &Path) -> io::Result<()> {
    drop(file);
    // shortcut: non-Windows deletes the aside name it just hashed; Windows deletes through the hashed handle and is
    // the supported target.
    std::fs::remove_file(aside)
}

/// Whether the output `path` in `dir` needs the long form: Win32 MAX_PATH (260, counting the NUL) for the file calls
/// tempfile makes, 248 for folders (std's own legacy limit), checked for the folder, the output, and the longest temp
/// file tempfile makes in the folder (`.sdc-` + 6 random characters + `.tmp`, and a separator). Each length is the
/// larger of the raw path and the absolute path, in bytes of the OS string, which is never fewer than the UTF-16 units
/// Win32 counts, so a non-ASCII name converts a little early, never late, and a raw path with `..` that is longer than
/// its normalised form still converts (Note LV1).
pub(crate) fn needs_long_form(dir: &Path, path: &Path) -> io::Result<bool> {
    const DIR_LIMIT: usize = 248;
    const FILE_LIMIT: usize = 260;
    const TEMP_NAME: usize = 1 + ".sdc-".len() + 6 + ".tmp".len();
    let dir = dir
        .as_os_str()
        .len()
        .max(std::path::absolute(dir)?.as_os_str().len());
    let file = path
        .as_os_str()
        .len()
        .max(std::path::absolute(path)?.as_os_str().len());
    Ok(dir >= DIR_LIMIT || dir + TEMP_NAME >= FILE_LIMIT || file >= FILE_LIMIT)
}

/// `p` as an absolute verbatim (`\\?\`) path, the form Win32 file calls accept past MAX_PATH without a long-path
/// manifest (Note LV1). `std::path::absolute` first applies the normalisation a verbatim path skips (separators, `.`
/// and `..`), as std does before adding the prefix for its own calls; a UNC path takes `\\?\UNC\`, and a path that is
/// already verbatim stays as it is. A device path (`\\.\`) also stays as it is and is still capped at MAX_PATH: Win32
/// normalises it again, so an output root given in that form does not work past 260 characters.
#[cfg(windows)]
pub(crate) fn long_form(p: &Path) -> io::Result<PathBuf> {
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
pub(crate) fn long_form(p: &Path) -> io::Result<PathBuf> {
    Ok(p.to_path_buf())
}

/// Which seam a test hook fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    BeforeSwap,
    AfterPublish,
    AfterAside,
}

#[cfg(feature = "test-hooks")]
type HookFn = std::sync::Arc<dyn Fn() + Send + Sync>;

#[cfg(feature = "test-hooks")]
static HOOKS: std::sync::Mutex<std::collections::BTreeMap<(Kind, PathBuf), HookFn>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

#[cfg(feature = "test-hooks")]
fn hooks() -> std::sync::MutexGuard<'static, std::collections::BTreeMap<(Kind, PathBuf), HookFn>> {
    HOOKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A registered test hook; dropping it removes the hook.
#[cfg(feature = "test-hooks")]
#[must_use = "the hook is removed when this guard drops"]
pub struct Hook((Kind, PathBuf));

#[cfg(feature = "test-hooks")]
impl Drop for Hook {
    fn drop(&mut self) {
        hooks().remove(&self.0);
    }
}

#[cfg(feature = "test-hooks")]
fn add_hook(kind: Kind, path: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    let key = (kind, path.to_path_buf());
    hooks().insert(key.clone(), std::sync::Arc::new(f));
    Hook(key)
}

/// Run `f` after staging and before the second observation (`publish`) or the no-clobber move (`publish_new`,
/// `publish_stream`; `rename_noclobber` keyed by its `to`), keyed by the destination path as given.
#[cfg(feature = "test-hooks")]
pub fn on_before_swap(path: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    add_hook(Kind::BeforeSwap, path, f)
}

/// Run `f` right after the publishing move, keyed by the destination path as given.
#[cfg(feature = "test-hooks")]
pub fn on_after_publish(path: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    add_hook(Kind::AfterPublish, path, f)
}

/// Run `f` in `remove_if` after the move aside and before the hash, keyed by the path being removed.
#[cfg(feature = "test-hooks")]
pub fn on_after_aside(path: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    add_hook(Kind::AfterAside, path, f)
}

/// The hook for `kind` at `path`, run outside the registry's lock (a hook does I/O and may register others).
#[cfg(feature = "test-hooks")]
fn run_hook(kind: Kind, path: &Path) {
    let f = hooks().get(&(kind, path.to_path_buf())).cloned();
    if let Some(f) = f {
        f();
    }
}

#[cfg(not(feature = "test-hooks"))]
#[inline(always)]
fn run_hook(_: Kind, _: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    fn sha(b: &[u8]) -> String {
        sha256_hex(b)
    }

    /// The names of Tessalith's staged and aside files left in `dir`.
    fn temps(dir: &Path) -> Vec<std::ffi::OsString> {
        fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .filter(|n| n.to_string_lossy().starts_with(".sdc-"))
            .collect()
    }

    #[track_caller]
    fn done(o: Outcome) -> (Written, String) {
        match o {
            Outcome::Done { kind, sha256, .. } => (kind, sha256),
            other => panic!("expected Done, got {other:?}"),
        }
    }

    #[track_caller]
    fn refused(o: Outcome) -> NotWritten {
        match o {
            Outcome::NotWritten(nw) => nw,
            other => panic!("expected NotWritten, got {other:?}"),
        }
    }

    fn claim_recorded(sha256: &str) -> Claim<'_> {
        Claim {
            recorded_sha256: Some(sha256),
            ..Claim::default()
        }
    }

    /// A folder under `root` deep enough that a file in it has a full path over MAX_PATH (260 characters).
    fn past_max_path(root: &Path) -> PathBuf {
        let mut dir = std::path::absolute(root).unwrap();
        while dir.as_os_str().len() < 265 {
            dir.push("x".repeat(60));
        }
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_new_file_is_written_and_recorded_by_its_buffer() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        match publish(&p, b"ours", &Claim::default(), None).unwrap() {
            Outcome::Done {
                kind: Written::Created,
                sha256,
                stamp,
            } => {
                // SHA-256 of `ours`, computed by hand with .NET's SHA256.
                assert_eq!(
                    sha256,
                    "ae0bec9e9d33c56354bd612c8a6010840324fc5b9786ce0a18b696b304b09397"
                );
                assert_eq!(stamp, SourceStamp::of(&p));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(fs::read(&p).unwrap(), b"ours");
        assert!(temps(d.path()).is_empty());
    }

    #[test]
    fn the_recorded_hash_is_the_buffer_even_if_the_file_changes_after_publication() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        let q = p.clone();
        let _h = on_after_publish(&p, move || fs::write(&q, b"later").unwrap());
        let (kind, sha256) = done(publish(&p, b"ours", &Claim::default(), None).unwrap());
        assert_eq!(kind, Written::Created);
        assert_eq!(sha256, sha(b"ours"));
        assert_eq!(fs::read(&p).unwrap(), b"later");
    }

    #[test]
    fn an_existing_unrecorded_file_is_not_written() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        fs::write(&p, b"theirs").unwrap();
        let nw = refused(publish(&p, b"ours", &Claim::default(), None).unwrap());
        assert_eq!(
            nw,
            NotWritten {
                path: p.clone(),
                reason: NotWrittenReason::Unrecorded,
                disk_sha256: Some(sha(b"theirs")),
            }
        );
        // Pin of the Display Task 5 prints.
        assert_eq!(
            nw.to_string(),
            format!(
                "{}: exists, and Tessalith has no record of writing it",
                p.display()
            )
        );
        assert_eq!(fs::read(&p).unwrap(), b"theirs");
        assert!(temps(d.path()).is_empty());
    }

    #[test]
    fn unrecorded_and_appeared_are_told_apart() {
        let d = tempfile::tempdir().unwrap();
        let late = d.path().join("late.bin");
        let q = late.clone();
        let _h = on_before_swap(&late, move || fs::write(&q, b"late").unwrap());
        let nw = refused(publish(&late, b"ours", &Claim::default(), None).unwrap());
        assert_eq!(nw.reason, NotWrittenReason::AppearedDuringExport);
        assert_eq!(nw.disk_sha256, Some(sha(b"late")));
        assert_eq!(fs::read(&late).unwrap(), b"late");

        let there = d.path().join("there.bin");
        fs::write(&there, b"theirs").unwrap();
        let nw = refused(publish(&there, b"ours", &Claim::default(), None).unwrap());
        assert_eq!(nw.reason, NotWrittenReason::Unrecorded);
        assert!(temps(d.path()).is_empty());
    }

    #[test]
    fn an_observed_absent_destination_stays_no_clobber_under_any() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        let q = p.clone();
        let _h = on_before_swap(&p, move || fs::write(&q, b"late").unwrap());
        let any = Claim {
            any: true,
            ..Claim::default()
        };
        let nw = refused(publish(&p, b"ours", &any, None).unwrap());
        assert_eq!(nw.reason, NotWrittenReason::AppearedDuringExport);
        assert_eq!(fs::read(&p).unwrap(), b"late");
        assert!(temps(d.path()).is_empty());
    }

    #[test]
    fn a_recorded_file_whose_bytes_changed_is_not_written() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        let old = sha(b"old ours");
        fs::write(&p, b"edited").unwrap();
        let nw = refused(publish(&p, b"new ours", &claim_recorded(&old), None).unwrap());
        assert_eq!(nw.reason, NotWrittenReason::Changed);
        assert_eq!(nw.disk_sha256, Some(sha(b"edited")));
        assert_eq!(fs::read(&p).unwrap(), b"edited");

        fs::write(&p, b"old ours").unwrap();
        let (kind, sha256) = done(publish(&p, b"new ours", &claim_recorded(&old), None).unwrap());
        assert_eq!(kind, Written::Replaced);
        assert_eq!(sha256, sha(b"new ours"));
        assert_eq!(fs::read(&p).unwrap(), b"new ours");
        assert!(temps(d.path()).is_empty());
    }

    #[test]
    fn an_approval_works_beside_a_record_that_does_not_match() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        let (old, edited) = (sha(b"old"), sha(b"edited"));
        let claim = Claim {
            recorded_sha256: Some(&old),
            approved_sha256: Some(&edited),
            ..Claim::default()
        };
        fs::write(&p, b"edited").unwrap();
        assert_eq!(
            done(publish(&p, b"new", &claim, None).unwrap()).0,
            Written::Replaced
        );
        assert_eq!(fs::read(&p).unwrap(), b"new");

        fs::write(&p, b"other").unwrap();
        let nw = refused(publish(&p, b"new", &claim, None).unwrap());
        assert_eq!(nw.reason, NotWrittenReason::ChangedSinceApproved);
        assert_eq!(fs::read(&p).unwrap(), b"other");
    }

    #[test]
    fn an_approval_overrides_a_matching_record_and_shape() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        let (x, seen) = (sha(b"x"), sha(b"seen"));
        let accept_all = |_: &[u8]| true;
        let claim = Claim {
            recorded_sha256: Some(&x),
            accept: Some(&accept_all),
            approved_sha256: Some(&seen),
            ..Claim::default()
        };
        fs::write(&p, b"x").unwrap();
        let nw = refused(publish(&p, b"new", &claim, None).unwrap());
        assert_eq!(nw.reason, NotWrittenReason::ChangedSinceApproved);
        assert_eq!(nw.disk_sha256, Some(x.clone()));
        assert_eq!(fs::read(&p).unwrap(), b"x");
    }

    #[test]
    fn a_folder_at_the_destination_is_an_error() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        fs::create_dir(&p).unwrap();
        let any = Claim {
            any: true,
            ..Claim::default()
        };
        let e = publish(&p, b"ours", &any, None).expect_err("a folder is an error");
        assert_eq!(e.to_string(), format!("{} is a folder", p.display()));
        assert!(p.is_dir());
        assert!(temps(d.path()).is_empty());
    }

    #[test]
    fn a_supplied_observation_is_rechecked_before_adopting() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        let first = || Observation::Present {
            sha256: sha(b"ours"),
        };
        fs::write(&p, b"edited").unwrap();
        let nw = refused(publish(&p, b"ours", &Claim::default(), Some(first())).unwrap());
        assert_eq!(nw.reason, NotWrittenReason::ChangedDuringExport);
        assert_eq!(nw.disk_sha256, Some(sha(b"edited")));
        assert_eq!(fs::read(&p).unwrap(), b"edited");

        fs::remove_file(&p).unwrap();
        let (kind, _) = done(publish(&p, b"ours", &Claim::default(), Some(first())).unwrap());
        assert_eq!(kind, Written::Created);
        assert_eq!(fs::read(&p).unwrap(), b"ours");
        assert!(temps(d.path()).is_empty());
    }

    #[test]
    fn a_legacy_record_counts_by_its_stamp() {
        // P1: current rule, decided. A hashless record whose size and mtime still match counts as ours.
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        fs::write(&p, b"old").unwrap();
        let stamp = SourceStamp::of(&p);
        let legacy = Claim {
            legacy_stamp: stamp,
            ..Claim::default()
        };
        assert_eq!(
            done(publish(&p, b"new", &legacy, None).unwrap()).0,
            Written::Replaced
        );
        assert_eq!(fs::read(&p).unwrap(), b"new");

        fs::write(&p, b"a longer edit").unwrap();
        let nw = refused(publish(&p, b"new", &legacy, None).unwrap());
        assert_eq!(nw.reason, NotWrittenReason::Changed);
        assert_eq!(fs::read(&p).unwrap(), b"a longer edit");
    }

    #[test]
    fn equal_bytes_are_adopted_without_a_write() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        fs::write(&p, b"ours").unwrap();
        let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        File::options()
            .write(true)
            .open(&p)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let (kind, sha256) = done(publish(&p, b"ours", &Claim::default(), None).unwrap());
        assert_eq!(kind, Written::Adopted);
        assert_eq!(sha256, sha(b"ours"));
        assert_eq!(fs::metadata(&p).unwrap().modified().unwrap(), old);
        // Equal bytes are adopted even under an approval of another hash: nothing would change.
        let seen = sha(b"seen");
        let approved = Claim {
            approved_sha256: Some(&seen),
            ..Claim::default()
        };
        assert_eq!(
            done(publish(&p, b"ours", &approved, None).unwrap()).0,
            Written::Adopted
        );
        assert_eq!(fs::metadata(&p).unwrap().modified().unwrap(), old);
        assert!(temps(d.path()).is_empty());
    }

    #[test]
    fn a_file_replaced_before_the_swap_is_not_written() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        fs::write(&p, b"old ours").unwrap();
        let old = sha(b"old ours");
        let q = p.clone();
        let _h = on_before_swap(&p, move || fs::write(&q, b"late").unwrap());
        let nw = refused(publish(&p, b"new ours", &claim_recorded(&old), None).unwrap());
        assert_eq!(nw.reason, NotWrittenReason::ChangedDuringExport);
        assert_eq!(nw.disk_sha256, Some(sha(b"late")));
        assert_eq!(fs::read(&p).unwrap(), b"late");
        assert!(temps(d.path()).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn a_locked_destination_is_listed_unreadable() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        fs::write(&p, b"theirs").unwrap();
        let lock = File::options().read(true).share_mode(0).open(&p).unwrap();
        let any = Claim {
            any: true,
            ..Claim::default()
        };
        let nw = refused(publish(&p, b"ours", &any, None).unwrap());
        assert!(
            matches!(nw.reason, NotWrittenReason::Unreadable(_)),
            "{nw:?}"
        );
        assert_eq!(nw.disk_sha256, None);
        drop(lock);
        assert_eq!(fs::read(&p).unwrap(), b"theirs");
        assert!(temps(d.path()).is_empty());
    }

    #[test]
    fn publish_works_past_max_path() {
        let d = tempfile::tempdir().unwrap();
        let dir = past_max_path(d.path());
        let p = dir.join("a.bin");
        assert!(p.as_os_str().len() >= 270, "{}", p.display());
        let (kind, first) = done(publish(&p, b"first", &Claim::default(), None).unwrap());
        assert_eq!(kind, Written::Created);
        let (kind, _) = done(publish(&p, b"second", &claim_recorded(&first), None).unwrap());
        assert_eq!(kind, Written::Replaced);
        assert_eq!(fs::read(&p).unwrap(), b"second");
        assert!(temps(&dir).is_empty());
    }

    #[test]
    fn a_failed_publication_names_the_destination() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        fs::write(&p, b"old ours").unwrap();
        let set_readonly = |on: bool| {
            let mut perm = fs::metadata(&p).unwrap().permissions();
            perm.set_readonly(on);
            fs::set_permissions(&p, perm).unwrap();
        };
        set_readonly(true);
        let old = sha(b"old ours");
        let r = publish(&p, b"new ours", &claim_recorded(&old), None);
        set_readonly(false);
        let e = r.expect_err("a read-only destination is not replaced");
        let text = e.to_string();
        assert!(text.contains(&p.display().to_string()), "{text}");
        assert!(!text.contains(r"\\?\"), "{text}");
        assert_eq!(fs::read(&p).unwrap(), b"old ours");
        assert!(temps(d.path()).is_empty());
    }

    #[test]
    fn remove_if_removes_only_matching_bytes() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        fs::write(&p, b"a").unwrap();
        assert_eq!(remove_if(&p, &sha(b"a")).unwrap(), Removed::Removed);
        assert!(!p.exists());

        fs::write(&p, b"b").unwrap();
        assert_eq!(remove_if(&p, &sha(b"a")).unwrap(), Removed::Different);
        assert_eq!(fs::read(&p).unwrap(), b"b");

        let missing = d.path().join("missing.bin");
        assert_eq!(remove_if(&missing, &sha(b"a")).unwrap(), Removed::Absent);
        assert!(temps(d.path()).is_empty());
    }

    #[test]
    fn remove_if_never_deletes_a_file_swapped_in_after_the_move() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        let q = p.clone();
        let _h = on_after_aside(&p, move || fs::write(&q, b"new").unwrap());
        fs::write(&p, b"x").unwrap();
        assert_eq!(remove_if(&p, &sha(b"x")).unwrap(), Removed::Removed);
        assert_eq!(fs::read(&p).unwrap(), b"new");

        fs::write(&p, b"y").unwrap();
        let r = remove_if(&p, &sha(b"x")).unwrap();
        let Removed::KeptAs(kept) = &r else {
            panic!("{r:?}")
        };
        assert_eq!(r.retained(), Some(kept.as_path()));
        assert_eq!(fs::read(kept).unwrap(), b"y");
        assert_eq!(fs::read(&p).unwrap(), b"new");
        assert!(temps(d.path()).is_empty());
    }

    #[test]
    fn rename_noclobber_refuses_an_existing_target() {
        let d = tempfile::tempdir().unwrap();
        let (from, to) = (d.path().join("from.bin"), d.path().join("to.bin"));
        fs::write(&from, b"from").unwrap();
        fs::write(&to, b"to").unwrap();
        assert!(!rename_noclobber(&from, &to).unwrap());
        assert_eq!(fs::read(&from).unwrap(), b"from");
        assert_eq!(fs::read(&to).unwrap(), b"to");
    }

    #[cfg(windows)]
    #[test]
    fn a_refused_rename_leaves_the_source_attributes() {
        use std::os::windows::ffi::OsStrExt;
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::{
            SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL,
            FILE_ATTRIBUTE_READONLY,
        };
        let set = |p: &Path, attrs: u32| {
            let w: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
            // SAFETY: `w` is a NUL-terminated UTF-16 path that lives across the call.
            assert_ne!(unsafe { SetFileAttributesW(w.as_ptr(), attrs) }, 0);
        };
        let d = tempfile::tempdir().unwrap();
        let (from, to) = (d.path().join("from.bin"), d.path().join("to.bin"));
        fs::write(&from, b"from").unwrap();
        fs::write(&to, b"to").unwrap();
        set(&from, FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_HIDDEN);
        let r = rename_noclobber(&from, &to);
        let attrs = fs::metadata(&from).unwrap().file_attributes();
        set(&from, FILE_ATTRIBUTE_NORMAL);
        assert!(!r.unwrap());
        let both = FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_HIDDEN;
        assert_eq!(attrs & both, both, "attributes {attrs:#x}");
        assert_eq!(fs::read(&from).unwrap(), b"from");
        assert_eq!(fs::read(&to).unwrap(), b"to");
    }

    #[test]
    fn rename_noclobber_refuses_another_folder() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join("a")).unwrap();
        fs::create_dir(d.path().join("b")).unwrap();
        let (from, to) = (d.path().join("a/from.bin"), d.path().join("b/to.bin"));
        fs::write(&from, b"from").unwrap();
        let e = rename_noclobber(&from, &to).expect_err("another folder is refused");
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(fs::read(&from).unwrap(), b"from");
        assert!(!to.exists());
    }

    #[cfg(windows)]
    #[test]
    fn remove_if_keeps_a_file_it_cannot_read() {
        use std::os::windows::fs::OpenOptionsExt;
        static PARKED: std::sync::Mutex<Option<File>> = std::sync::Mutex::new(None);
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        fs::write(&p, b"x").unwrap();
        let dir = d.path().to_path_buf();
        let _h = on_after_aside(&p, move || {
            let aside = fs::read_dir(&dir)
                .unwrap()
                .map(|e| e.unwrap().path())
                .find(|p| {
                    p.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with(".sdc-del-")
                })
                .expect("the file was moved aside");
            let f = File::options()
                .read(true)
                .share_mode(0)
                .open(aside)
                .unwrap();
            *PARKED.lock().unwrap() = Some(f);
        });
        let r = remove_if(&p, &sha(b"x")).unwrap();
        drop(PARKED.lock().unwrap().take());
        let Removed::Unreadable { kept_at, .. } = &r else {
            panic!("{r:?}")
        };
        assert_eq!(r.retained(), Some(kept_at.as_path()));
        assert_eq!(fs::read(kept_at).unwrap(), b"x");
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
    }

    #[test]
    fn rename_noclobber_refuses_a_target_that_appears_first() {
        let d = tempfile::tempdir().unwrap();
        let (from, to) = (d.path().join("from.bin"), d.path().join("to.bin"));
        fs::write(&from, b"from").unwrap();
        let q = to.clone();
        let _h = on_before_swap(&to, move || fs::write(&q, b"late").unwrap());
        assert!(!rename_noclobber(&from, &to).unwrap());
        assert_eq!(fs::read(&to).unwrap(), b"late");
        assert_eq!(fs::read(&from).unwrap(), b"from");
    }

    #[test]
    fn publish_new_runs_its_hooks_and_never_replaces() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        let q = p.clone();
        let _h = on_before_swap(&p, move || fs::write(&q, b"late").unwrap());
        assert!(!publish_new(&p, b"ours").unwrap());
        assert_eq!(fs::read(&p).unwrap(), b"late");
        assert!(temps(d.path()).is_empty());

        let fresh = d.path().join("fresh.bin");
        let seen = Arc::new(AtomicUsize::new(0));
        let (s, q) = (seen.clone(), fresh.clone());
        let _h = on_after_publish(&fresh, move || {
            s.store(fs::read(&q).unwrap().len(), Ordering::SeqCst)
        });
        assert!(publish_new(&fresh, b"ours").unwrap());
        assert_eq!(seen.load(Ordering::SeqCst), 4);
    }

    /// 20 KiB of bytes that differ along the file.
    fn streamed() -> Vec<u8> {
        (0..20 * 1024).map(|i| (i % 251) as u8).collect()
    }

    #[test]
    fn publish_stream_runs_on_after_publish() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        let seen = Arc::new(AtomicUsize::new(0));
        let (s, q) = (seen.clone(), p.clone());
        let _h = on_after_publish(&p, move || {
            s.store(fs::read(&q).unwrap().len(), Ordering::SeqCst)
        });
        let bytes = streamed();
        assert!(publish_stream(&p, bytes.as_slice()).unwrap().is_some());
        assert_eq!(seen.load(Ordering::SeqCst), bytes.len());
    }

    /// A reader that gives 8 KiB, then fails.
    struct FailsAfter8K(usize);

    impl Read for FailsAfter8K {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.0 >= 8 * 1024 {
                return Err(io::Error::other("source went away"));
            }
            let n = buf.len().min(8 * 1024 - self.0);
            buf[..n].fill(7);
            self.0 += n;
            Ok(n)
        }
    }

    #[test]
    fn publish_stream_hashes_what_it_streamed_and_never_shows_a_partial() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        assert!(publish_stream(&p, FailsAfter8K(0)).is_err());
        assert!(!p.exists());
        assert!(temps(d.path()).is_empty());

        let bytes = streamed();
        assert_eq!(
            publish_stream(&p, bytes.as_slice()).unwrap(),
            Some(sha(&bytes))
        );
        assert_eq!(fs::read(&p).unwrap(), bytes);
        assert!(temps(d.path()).is_empty());
    }
}
