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

/// The folded key of an exported file's path, for lookups and blocking claims: its absolute path, folded by
/// [`fold_key`]. It may join names a disk keeps apart, so a granting record checks the exact path too (FS-C31).
pub fn path_key(path: &Path) -> String {
    fold_key(
        &std::path::absolute(path)
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy(),
    )
}

/// FS-C28 (amended): a conservative fold of a path's text: `\` becomes `/`, and each character becomes its uppercase
/// when that is one character, else stays as it is (no full Unicode lowercasing, no expansion). So `σ` and `ς` share
/// a key and `İ` stays apart from `i` + U+0307. It is not a disk's fold: it may join two names a folder keeps apart
/// (this machine's NTFS keeps `σ` and `ς` apart), so it finds and blocks, and never grants alone (FS-C31). Also
/// re-folds a key saved by an older formula.
pub fn fold_key(s: &str) -> String {
    // shortcut: Rust's case tables are not NTFS's $UpCase table byte for byte; upgrade if a real collision is found.
    s.chars()
        .map(|c| {
            let mut up = c.to_uppercase();
            match (c, up.next(), up.next()) {
                ('\\', ..) => '/',
                (_, Some(u), None) => u,
                _ => c,
            }
        })
        .collect()
}

/// What was at a destination when it was looked at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Observation {
    Absent,
    Present { sha256: String },
    Unreadable(String),
}

/// How many names the open file has (hard links).
pub(crate) fn link_count(file: &File) -> io::Result<u64> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: `file` is an open handle for the whole call, and `info` is a live struct of the type asked for.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &raw mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(u64::from(info.nNumberOfLinks))
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(file.metadata()?.nlink())
    }
}

/// Read and hash `path` once. A missing file (or folder on its way) is `Absent`; any other error is `Unreadable`.
pub fn observe(path: &Path) -> Observation {
    reading(path);
    let hashed = File::open(path).and_then(|file| {
        count_hash(path);
        hash_reader(file)
    });
    match hashed {
        Ok(sha256) => Observation::Present { sha256 },
        Err(e) if e.kind() == io::ErrorKind::NotFound => Observation::Absent,
        Err(e) => Observation::Unreadable(e.to_string()),
    }
}

pub(crate) fn hash_reader(mut r: impl Read) -> io::Result<String> {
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
pub type Accept<'a> = dyn Fn(&[u8]) -> bool + Sync + 'a;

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
    pub accept: Option<&'a Accept<'a>>,
    /// Any observed file is ours. Never applies to a destination observed absent.
    pub any: bool,
    /// FS-C10: the destination's state was unknown when the caller looked (its metadata could not be read), so it is
    /// published no-clobber only. Nothing found there is ours, equal bytes included, whatever else the claim says.
    pub no_clobber: bool,
}

/// Why a file was not written.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum NotWrittenReason {
    Unrecorded,
    Changed,
    // FS-C2: a record with neither a hash nor a size and mtime cannot show the file is Tessalith's.
    Unproven,
    Unreadable(String),
    AppearedDuringExport,
    ChangedDuringExport,
    ChangedSinceApproved,
    // FS-C6: the path is a link (a symbolic link or junction), the user's setup; it is never replaced.
    Link,
    // Task 13: a file Tessalith must merge into (`_sdc/generated.json`) holds bytes that are not JSON.
    Unparsable,
}

impl fmt::Display for NotWrittenReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotWrittenReason::Unrecorded => {
                f.write_str("exists, and Tessalith has no record of writing it")
            }
            NotWrittenReason::Changed => f.write_str("changed since Tessalith wrote it"),
            NotWrittenReason::Unproven => {
                f.write_str("Tessalith has no record of this file's contents")
            }
            NotWrittenReason::Unreadable(e) => write!(f, "could not be read ({e})"),
            NotWrittenReason::AppearedDuringExport => f.write_str("appeared during the export"),
            NotWrittenReason::ChangedDuringExport => f.write_str("changed during the export"),
            NotWrittenReason::ChangedSinceApproved => {
                f.write_str("changed since you chose to overwrite it")
            }
            NotWrittenReason::Link => f.write_str(
                "is a link (a symbolic link or junction), which Tessalith never replaces",
            ),
            NotWrittenReason::Unparsable => f.write_str("could not be read as JSON"),
        }
    }
}

/// A file Tessalith would have written but did not. `disk_sha256` is the hash seen there, when it could be read.
/// `staged_left` is Tessalith's own temporary file for it, left in place because the drive gives only the 64-bit
/// fallback file id, which never authorizes a delete (review r2 item 2); the text names it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NotWritten {
    pub path: PathBuf,
    pub reason: NotWrittenReason,
    pub disk_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub staged_left: Option<PathBuf>,
}

impl fmt::Display for NotWritten {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.reason)?;
        match &self.staged_left {
            Some(staged) => write!(f, "; {}", left_text(staged)),
            None => Ok(()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Written {
    Created,
    Replaced,
    // Equal bytes were already there; nothing was written.
    Adopted,
}

/// The result of [`publish`]. `sha256` is the hash of the buffer, never a re-read of the destination. `stamp` is the
/// published file's own, read through a handle on it; an adopted file's is read through the handle its bytes were
/// proved equal through, and left out when another program holds the file open for writing (FS-C7).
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
/// observe now. A destination observed absent is published no-clobber under every claim but an approval, which names
/// a file that was there and so refuses it as `ChangedSinceApproved` (FS-C82); every destination under
/// `claim.no_clobber` is published no-clobber too, which keeps any file found there (FS-C10). An existing one is replaced only when `claim`
/// makes it ours and it is unchanged, and not a link (FS-C6), at a re-check right before the swap, which holds it
/// against writers until just before the move; a legacy stamp that vouched for it must still match there. Equal bytes
/// are adopted without a write, except under `no_clobber`; when a supplied observation saw equal bytes and the file is
/// gone when they are proved again, it is published no-clobber, except under an approval, which refuses it as changed
/// and never creates a file in its place (FS-C76). A link at `path` itself (a symbolic link or junction, dangling or
/// not) is refused as `Link` before anything else (FS-C99). A folder at `path` is an error; any other I/O error names
/// `path` as given. A staged file that was not moved is deleted only while its full file id is the one written
/// (`remove_staged`); without one (no id, or the 64-bit fallback) it is left in place, and the refusal or error names
/// it.
pub fn publish(
    path: &Path,
    bytes: &[u8],
    claim: &Claim,
    first: Option<Observation>,
) -> io::Result<Outcome> {
    // FS-C99: the entry at `path` itself, asked without following it, so a link there (dangling or not) is refused as
    // the user's link before any look at what it names; never taken as absent, never reported as appeared.
    match stat_link(path) {
        Ok(m) if m.file_type().is_symlink() => {
            return Ok(refused(path, NotWrittenReason::Link, None));
        }
        Ok(m) if m.is_dir() => {
            return Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                format!("{} is a folder", path.display()),
            ));
        }
        _ => {}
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
    // Without a supplied observation the destination is observed by `prove`, so equal bytes are hashed once (review
    // r2 minor); `proved` is its handle, released before staging.
    let (seen, mut proved) = match first {
        Some(first) => (first, None),
        None => {
            let (seen, proof) = prove(path);
            (seen, Some(proof))
        }
    };
    // The hash the destination had when it was judged ours, and the legacy stamp when that alone vouched for it;
    // `None` for a new file.
    let replacing = match seen {
        Observation::Unreadable(e) => {
            return Ok(refused(path, NotWrittenReason::Unreadable(e), None));
        }
        // FS-C82: an approval names a file that was shown; gone by the first look, nothing is created in its place.
        Observation::Absent if claim.approved_sha256.is_some() => {
            return Ok(refused(path, NotWrittenReason::ChangedSinceApproved, None));
        }
        Observation::Absent => None,
        // FS-C10: an unknown destination is never adopted or replaced, so nothing there is judged.
        Observation::Present { sha256: disk } if claim.no_clobber => {
            return Ok(refused(path, NotWrittenReason::Unrecorded, Some(disk)));
        }
        Observation::Present { sha256: disk } if disk == sha256 => {
            // BV3: equal bytes are adopted without a write. A supplied observation may be stale after encoding, so
            // they are proved equal again; the proof's handle denies writes, and the stamp is read through it.
            let (now, proof) = match proved.take() {
                Some(proof) => (Observation::Present { sha256: disk }, proof),
                None => prove(path),
            };
            match now {
                Observation::Present { sha256: now } if now == sha256 => {
                    run_hook(Kind::BeforeAdoptStamp, path);
                    return Ok(Outcome::Done {
                        kind: Written::Adopted,
                        sha256,
                        stamp: proof.as_ref().and_then(stamp_of),
                    });
                }
                // FS-C76: an approval was to replace the file seen, never to create one in its place; gone is a
                // change, as the replacing path's re-check finds it.
                Observation::Absent if claim.approved_sha256.is_some() => {
                    return Ok(refused(path, NotWrittenReason::ChangedDuringExport, None));
                }
                Observation::Absent => None,
                // A lock taken since the first look is a read failure, not a change (review T3).
                Observation::Unreadable(e) => {
                    return Ok(refused(path, NotWrittenReason::Unreadable(e), None));
                }
                Observation::Present { sha256: now } => {
                    return Ok(refused(
                        path,
                        NotWrittenReason::ChangedDuringExport,
                        Some(now),
                    ));
                }
            }
        }
        Observation::Present { sha256: disk } => match judge(path, &disk, claim) {
            Err(reason) => return Ok(refused(path, reason, Some(disk))),
            Ok(stamp) => Some((disk, stamp)),
        },
    };
    drop(proved);

    let (mut temp, _) = stage(path).map_err(cause_only)?;
    // Review r2 C: tempfile's delete by name is off from here, as another file may be at the staged name by then. The
    // staged file is removed only by `Staged`, and only while its id is the one read here from the writing handle.
    temp.disable_cleanup(true);
    let id = match file_id(temp.as_file()) {
        Ok(id) => id,
        Err(e) => return Err(left_at(e, temp.path())),
    };
    let mut staged = Staged {
        path: temp.path().to_path_buf(),
        id,
        _hold: None,
        settled: false,
    };
    let written = write_and_move(path, temp, bytes, sha256, replacing, &mut staged);
    match (written, staged.clean()) {
        (Ok(Outcome::NotWritten(nw)), Some(left)) => Ok(Outcome::NotWritten(NotWritten {
            staged_left: Some(left),
            ..nw
        })),
        (Err(e), Some(left)) => Err(left_at(e, &left)),
        (written, _) => written,
    }
}

/// The rest of `publish` once the staged file `temp` has its id in `staged`: write it, hold it, re-check and move.
/// `replacing` is the judged destination's hash and the legacy stamp that alone vouched for it, if one did. It leaves
/// every cleanup to the caller's `staged`, so its handles close before the staged file is removed.
fn write_and_move(
    path: &Path,
    mut temp: tempfile::NamedTempFile,
    bytes: &[u8],
    sha256: String,
    replacing: Option<(String, Option<SourceStamp>)>,
    staged: &mut Staged,
) -> io::Result<Outcome> {
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    run_hook(Kind::BeforeHold, path);
    // Taken while the writing handle is still open, so the staged file's id cannot be reused until `Staged` drops
    // (review I1). tempfile closes its own handle at `into_temp_path`, and that handle must close before the stamp
    // handle opens, so this second one stands in for it.
    let hold = open_entry(&staged.path)?;
    if file_id(&hold)? != staged.id {
        return Err(staged_replaced());
    }
    staged._hold = Some(hold);
    // `TempPath::keep` sets the staged file's attributes to NORMAL now, before the re-check, so nothing but the move
    // runs after it (review r3 C1).
    temp.into_temp_path().keep().map_err(|e| e.error)?;
    // Only a handle on the staged file itself gives the stamp.
    let held = open_stamp(&staged.path)
        .ok()
        .filter(|h| file_id(h).is_ok_and(|now| now == staged.id));
    let swap = match replacing {
        Some(judged) => Some((judged, Swap::new(&staged.path, path)?)),
        None => None,
    };
    run_hook(Kind::BeforeSwap, path);
    let kind = match swap {
        Some(((disk, stamp), swap)) => {
            let held = match recheck(path, &disk, stamp) {
                Ok(held) => held,
                Err((reason, now)) => return Ok(refused(path, reason, now)),
            };
            staged.check()?;
            drop(held);
            swap.replace()?;
            Written::Replaced
        }
        None => {
            staged.check()?;
            if !move_noclobber(&staged.path, path)? {
                let disk = present(observe(path));
                return Ok(refused(path, NotWrittenReason::AppearedDuringExport, disk));
            }
            Written::Created
        }
    };
    staged.settled = true;
    run_hook(Kind::AfterPublish, path);
    Ok(Outcome::Done {
        kind,
        sha256,
        stamp: held.as_ref().and_then(stamp_of),
    })
}

/// A handle that a stamp is read through: it shares reads and the move but no writes. On the staged file, read after
/// the move, the stamp is the published file's own, never that of a file put at the destination after the move, nor
/// of a write to ours before the stamp is read (Task 2 review I2); it is opened after the writing handle closes, so
/// the stamp is final. When it cannot be opened, the stamp is left out rather than read by path (the next run then
/// hashes the file once).
#[cfg(windows)]
fn open_stamp(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ};
    File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .open(path)
}

#[cfg(not(windows))]
fn open_stamp(path: &Path) -> io::Result<File> {
    // shortcut: non-Windows has no share modes, so a write to the published file before its stamp is read is stamped;
    // Windows is the supported target.
    File::open(path)
}

/// `path` hashed through an [`open_stamp`] handle, returned with it, so a stamp read through it is that of the bytes
/// hashed. Absent and unreadable as in [`observe`], which shares writes. A file another program holds open for writing
/// (an idle editor, review r2 I) keeps that handle out with a sharing violation; it is then hashed as [`observe`] does,
/// with no handle, so a stamp is left out (FS-C7).
fn prove(path: &Path) -> (Observation, Option<File>) {
    match open_stamp(path) {
        Ok(file) => {
            count_hash(path);
            match hash_reader(&file) {
                Ok(sha256) => (Observation::Present { sha256 }, Some(file)),
                Err(e) => (Observation::Unreadable(e.to_string()), None),
            }
        }
        Err(e) if sharing_violation(&e) => (observe(path), None),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (Observation::Absent, None),
        Err(e) => (Observation::Unreadable(e.to_string()), None),
    }
}

/// Whether an open failed because another handle's share mode denies the access asked for.
#[cfg(windows)]
pub(crate) fn sharing_violation(e: &io::Error) -> bool {
    use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;
    e.raw_os_error().and_then(|c| u32::try_from(c).ok()) == Some(ERROR_SHARING_VIOLATION)
}

#[cfg(not(windows))]
pub(crate) fn sharing_violation(_: &io::Error) -> bool {
    // Non-Windows has no share modes.
    false
}

/// `e` naming the staged file `publish` left in place at `staged` (review r2 item 2).
fn left_at(e: io::Error, staged: &Path) -> io::Error {
    io::Error::new(e.kind(), format!("{e}; {}", left_text(staged)))
}

/// What a caller prints for a staged file left in place: it is never deleted by name, and without a full file id
/// (or any id) Tessalith cannot show it is still its own.
fn left_text(staged: &Path) -> String {
    format!(
        "its temporary file {} was left there, as this drive cannot show it is still Tessalith's",
        staged.display()
    )
}

/// The stamp of the file `held` is open on; `None` without a usable timestamp.
fn stamp_of(held: &File) -> Option<SourceStamp> {
    SourceStamp::of_metadata(&held.metadata().ok()?)
}

/// `e` naming `path` as given, for the no-clobber writers whose callers print only the error's text (review I4).
fn at_destination(path: &Path, e: io::Error) -> io::Error {
    let e = cause_only(e);
    io::Error::new(e.kind(), format!("{}: {e}", path.display()))
}

/// Why an existing file whose bytes hash to `disk` is not ours under `claim`, or `Ok` when it is. `Ok(Some(stamp))`
/// when the legacy stamp alone vouched for it: the final re-check then asks it of the file it holds (review T3).
pub fn judge(
    path: &Path,
    disk: &str,
    claim: &Claim,
) -> Result<Option<SourceStamp>, NotWrittenReason> {
    // An approval alone decides: a record, a stamp or a shape cannot rescue a file approved under another hash.
    if let Some(approved) = claim.approved_sha256 {
        return if approved == disk {
            Ok(None)
        } else {
            Err(NotWrittenReason::ChangedSinceApproved)
        };
    }
    // P1: a legacy record counts while the file's size and mtime still match it.
    let stamp_matches = || {
        claim
            .legacy_stamp
            .is_some_and(|s| stat(path).ok().and_then(|m| SourceStamp::of_metadata(&m)) == Some(s))
    };
    // The shape test needs the bytes, and they count only when they are the bytes observed.
    let accepted = || {
        claim.accept.is_some_and(|accept| {
            std::fs::read(path).is_ok_and(|b| sha256_hex(&b) == disk && accept(&b))
        })
    };
    if claim.any || claim.recorded_sha256 == Some(disk) {
        Ok(None)
    } else if stamp_matches() {
        Ok(claim.legacy_stamp)
    } else if accepted() {
        Ok(None)
    } else if claim.recorded_sha256.is_some() || claim.legacy_stamp.is_some() {
        Err(NotWrittenReason::Changed)
    } else {
        Err(NotWrittenReason::Unrecorded)
    }
}

fn refused(path: &Path, reason: NotWrittenReason, disk_sha256: Option<String>) -> Outcome {
    Outcome::NotWritten(NotWritten {
        path: path.to_path_buf(),
        reason,
        disk_sha256,
        staged_left: None,
    })
}

fn present(o: Observation) -> Option<String> {
    match o {
        Observation::Present { sha256 } => Some(sha256),
        Observation::Absent | Observation::Unreadable(_) => None,
    }
}

/// `std::fs::metadata`, counted for the C5 budget test. Every path stat in this file goes through it or [`stat_link`]
/// (`no_path_stat_bypasses_the_counted_wrappers`).
fn stat(path: &Path) -> io::Result<std::fs::Metadata> {
    count_stat();
    std::fs::metadata(path)
}

/// `std::fs::symlink_metadata`, counted like [`stat`]: the name itself, a link there not followed. `publish`'s one
/// metadata query of its destination (FS-C99: a link, then a folder); with the caller's check before encoding and the
/// no-clobber move, it is a new file's whole budget (spec C5).
fn stat_link(path: &Path) -> io::Result<std::fs::Metadata> {
    count_stat();
    std::fs::symlink_metadata(path)
}

/// Whether metadata of an entry itself describes a link or any other Windows reparse point.
pub fn is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.is_symlink()
    }
}

/// The final re-check of a destination judged ours with hash `disk`, and with `stamp` when a legacy stamp alone
/// vouched for it (P1). It holds the entry at `path` itself, never a file a link there names, through a handle that
/// denies writes and deletes; refuses a link (FS-C6); compares the hash, and the stamp of that same held file, while
/// holding it (review T3: a stamp read by path could be another file's); and returns it for the caller to release
/// right before the move (review C2). `Err` carries the reason and the hash seen there when it changed (`None` when
/// it could not be read, or for a link). A file gone since is changed; any other failure to open or read it, such as
/// a lock another program took meanwhile, is `Unreadable` (review T3).
fn recheck(
    path: &Path,
    disk: &str,
    stamp: Option<SourceStamp>,
) -> Result<File, (NotWrittenReason, Option<String>)> {
    let changed = |now| (NotWrittenReason::ChangedDuringExport, now);
    let unreadable = |e: io::Error| (NotWrittenReason::Unreadable(e.to_string()), None);
    let held = open_held(path).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => changed(None),
        _ => unreadable(e),
    })?;
    match is_link(&held, path) {
        Ok(false) => {}
        Ok(true) => return Err((NotWrittenReason::Link, None)),
        Err(e) => return Err(unreadable(e)),
    }
    count_hash(path);
    let now = hash_reader(&held);
    run_hook(Kind::DuringRecheck, path);
    match now {
        Ok(now) if now != disk => Err(changed(Some(now))),
        Ok(now) if stamp.is_some() && stamp_of(&held) != stamp => Err(changed(Some(now))),
        Ok(_) => Ok(held),
        Err(e) => Err(unreadable(e)),
    }
}

/// Note RE: the first `size` bytes of the file at `path` below `root`, read once, while it is that long and they hash
/// to `sha256`. `None` for anything else: a missing or unreadable file, other bytes, a folder, and a path that leaves
/// `root` or meets a link below it. A file of another length is not read: it can be far larger than what the job
/// reserved. Nothing is locked: a file written meanwhile only fails the hash.
pub(crate) fn read_recorded(root: &Path, path: &Path, size: u64, sha256: &str) -> Option<Vec<u8>> {
    let below = path.strip_prefix(root).ok()?;
    let mut at = root.to_path_buf();
    for part in below.components() {
        let std::path::Component::Normal(part) = part else {
            return None;
        };
        at.push(part);
        if link_at(&at).ok()? {
            return None;
        }
    }
    // Asked again of the handle that is read: the entry can become a link after the walk.
    let file = open_unfollowed(path).ok()?;
    let meta = file.metadata().ok()?;
    if is_link(&file, path).ok()? || !meta.is_file() || meta.len() != size {
        return None;
    }
    run_hook(Kind::DonorRead, path);
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(usize::try_from(size).ok()?).ok()?;
    file.take(size).read_to_end(&mut bytes).ok()?;
    (sha256_hex(&bytes) == sha256).then_some(bytes)
}

/// The entry at `path` itself for reading, shared with everyone; a link there is not followed.
#[cfg(windows)]
fn open_unfollowed(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
    File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

#[cfg(not(windows))]
fn open_unfollowed(path: &Path) -> io::Result<File> {
    // shortcut: non-Windows follows a link made since the walk; Windows is the supported target.
    File::open(path)
}

/// The entry at `path` itself (a link there is not followed; a junction opens too) for reading, shared with readers
/// only.
#[cfg(windows)]
fn open_held(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
    };
    File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
}

#[cfg(not(windows))]
fn open_held(path: &Path) -> io::Result<File> {
    // shortcut: non-Windows has no share modes, so a write during the re-check's hash is replaced, and it asks the
    // name whether it is a link after opening it; Windows is the supported target.
    File::open(path)
}

/// Tempfile's staging error without the path it appends (`<cause> at path "<path>"`), which can be the `\\?\` form;
/// `publish` names the destination instead (review I4).
fn cause_only(e: io::Error) -> io::Error {
    let text = e.to_string();
    match text.split_once(" at path \"") {
        Some((cause, _)) => io::Error::new(e.kind(), cause.to_owned()),
        None => e,
    }
}

/// Counts this file's path stats on this thread, for the C5 budget test.
#[cfg(test)]
fn count_stat() {
    tests::PATH_STATS.with(|n| n.set(n.get() + 1));
}

#[cfg(not(test))]
#[inline(always)]
fn count_stat() {}

fn count_hash(path: &Path) {
    #[cfg(test)]
    tests::HASHES.with(|n| n.set(n.get() + 1));
    run_hook(Kind::DestinationHash, path);
}

/// How many files this thread has hashed here (unit tests: FS-C14 checks the run's calling thread hashes none).
#[cfg(test)]
pub(crate) fn hashes_on_this_thread() -> usize {
    tests::HASHES.with(std::cell::Cell::get)
}

/// The staged file of a `publish`, known by its file id: the move and the cleanup act only on that file, so another
/// file put at its name meanwhile is never published or deleted (review I1). `_hold` keeps the file open from its
/// writing until `Staged` drops, after the move, so no other file can take its id meanwhile; it has no data access
/// and shares everything, so it blocks no reader, writer, move or delete. `settled` once moved or cleaned up.
struct Staged {
    path: PathBuf,
    id: FileId,
    _hold: Option<File>,
    settled: bool,
}

impl Staged {
    /// `Err` unless the staged name still holds the file Tessalith wrote there. Both moves run right after it.
    fn check(&self) -> io::Result<()> {
        // shortcut: FS-T1 rule 2 - a swap of the staged file between this check and the move is published, as the
        // move takes a path; upgrade to a rename through the staged handle (FileRenameInfo) if that is ever seen.
        match entry_id(&self.path) {
            Ok(now) if now == self.id => Ok(()),
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Err(staged_replaced()),
        }
    }
}

fn staged_replaced() -> io::Error {
    io::Error::other(
        "its temporary file was moved or replaced by another program; nothing was written",
    )
}

impl Staged {
    /// Remove the staged file unless it was moved, only through [`remove_staged`]. A 64-bit fallback id never
    /// authorizes a delete (review r2 item 2): two of them can match without the volume promising unique ids, so the
    /// file is left in place and `Some` names it for the caller to report.
    fn clean(&mut self) -> Option<PathBuf> {
        if std::mem::replace(&mut self.settled, true) {
            return None;
        }
        if !self.id.full {
            return Some(self.path.clone());
        }
        remove_staged(&self.path, self.id);
        None
    }
}

impl Drop for Staged {
    // `publish` cleans up itself, to report a file left in place; this covers an unwind.
    fn drop(&mut self) {
        let _ = self.clean();
    }
}

/// Delete the staged file through a handle on it, only while it is the file Tessalith wrote (its full id is `id`;
/// [`Staged::clean`] never calls this with a fallback id). The handle is the identity, so it shares everything: a
/// scanner holding the file open does not keep it from going.
#[cfg(windows)]
fn remove_staged(path: &Path, id: FileId) {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    let file = File::options()
        .access_mode(DELETE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path);
    if let Ok(file) = file {
        if file_id(&file).is_ok_and(|now| now == id) {
            let _ = delete_through(file, path, path);
        }
    }
}

#[cfg(not(windows))]
fn remove_staged(path: &Path, id: FileId) {
    // shortcut: non-Windows checks the id, then deletes by name; Windows deletes through the checked handle and is the
    // supported target.
    if entry_id(path).is_ok_and(|now| now == id) {
        let _ = std::fs::remove_file(path);
    }
}

/// A file's identity: the volume serial and the full 128-bit file id on Windows (`FILE_ID_INFO`, unique on ReFS too,
/// review I1/I2), device and inode elsewhere. `full` is false for the 64-bit fallback form of [`file_id`], so the two
/// forms never compare equal. Two fallback ids can compare equal without the volume promising unique 64-bit ids, so
/// one never authorizes a delete or the same-folder check (review r2 item 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileId {
    volume: u64,
    file: u128,
    full: bool,
}

#[cfg(windows)]
impl From<&windows_sys::Win32::Storage::FileSystem::FILE_ID_INFO> for FileId {
    fn from(info: &windows_sys::Win32::Storage::FileSystem::FILE_ID_INFO) -> FileId {
        FileId {
            volume: info.VolumeSerialNumber,
            file: u128::from_le_bytes(info.FileId.Identifier),
            full: true,
        }
    }
}

/// The identity of the open `file`. Where the volume cannot give `FILE_ID_INFO`, the 32-bit serial and 64-bit index of
/// `BY_HANDLE_FILE_INFORMATION` stand in; a mix of the two forms refuses rather than matches.
#[cfg(windows)]
fn file_id(file: &File) -> io::Result<FileId> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileIdInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
        BY_HANDLE_FILE_INFORMATION, FILE_ID_INFO,
    };
    let only_fallback = id_seam()?;
    let mut info = FILE_ID_INFO::default();
    // SAFETY: `file` is an open handle for the whole call, and `info` is a live `FILE_ID_INFO` of the size passed.
    let ok = !only_fallback
        && unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileIdInfo,
                (&raw mut info).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        } != 0;
    if ok {
        return Ok(FileId::from(&info));
    }
    // shortcut: a volume without `FILE_ID_INFO` (some network shares and older file systems) gives the 64-bit index,
    // which still decides a publish but never a delete or the same-folder check, so there a refused or failed publish
    // leaves its staged file behind and names it. Upgrade if such a volume is seen to need the cleanup.
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `file` is an open handle for the whole call, and `info` is a live `BY_HANDLE_FILE_INFORMATION`.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &raw mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(FileId {
        volume: u64::from(info.dwVolumeSerialNumber),
        file: (u128::from(info.nFileIndexHigh) << 32) | u128::from(info.nFileIndexLow),
        full: false,
    })
}

#[cfg(not(windows))]
fn file_id(file: &File) -> io::Result<FileId> {
    use std::os::unix::fs::MetadataExt;
    let only_fallback = id_seam()?;
    let m = file.metadata()?;
    Ok(FileId {
        volume: m.dev(),
        file: u128::from(m.ino()),
        full: !only_fallback,
    })
}

/// The test seam for [`file_id`] on this thread: `Err` when a test makes ids fail, `true` when it forces the 64-bit
/// fallback form.
#[cfg(feature = "test-hooks")]
fn id_seam() -> io::Result<bool> {
    match test_support::IDS.with(std::cell::Cell::get) {
        test_support::Ids::Real => Ok(false),
        test_support::Ids::Fallback => Ok(true),
        test_support::Ids::Fail => Err(io::Error::other("test: no file id")),
    }
}

#[cfg(not(feature = "test-hooks"))]
#[inline(always)]
fn id_seam() -> io::Result<bool> {
    Ok(false)
}

/// `path` itself, file or folder, with no data access and every share mode; a link there is not followed.
#[cfg(windows)]
fn open_entry(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    File::options()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
}

#[cfg(not(windows))]
fn open_entry(path: &Path) -> io::Result<File> {
    File::open(path)
}

/// FS-C45: whether the entry at `path` itself is a link (a symbolic link or junction), asked as [`publish`]'s re-check
/// asks it, without following it, so a caller previewing a publish knows the link is kept whatever its target holds.
/// A missing entry is an `Err` of kind `NotFound`.
#[cfg(windows)]
pub fn link_at(path: &Path) -> io::Result<bool> {
    is_link(&open_entry(path)?, path)
}

/// [`link_at`] off Windows (FS-C52): `open_entry` follows a symlink there (a dangling one reads as missing), so the
/// entry itself is asked.
#[cfg(not(windows))]
pub fn link_at(path: &Path) -> io::Result<bool> {
    Ok(stat_link(path)?.file_type().is_symlink())
}

/// FS-C34: the identity of a directory entry's own file, for a caller that must tell the file it wrote from a file put
/// at that path since or a link to it. Two names of one file (a hard link, a case alias) are equal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryId(FileId);

impl EntryId {
    /// A fallback id can compare equal for different files and cannot authorize deletion.
    pub fn is_full(self) -> bool {
        self.0.full
    }
}

/// FS-C34: the [`EntryId`] of `path` itself, file or folder; a link there is not followed.
pub fn entry_identity(path: &Path) -> io::Result<EntryId> {
    entry_id(path).map(EntryId)
}

/// The identity of `path` itself, file or folder; a link there is not followed.
#[cfg(windows)]
fn entry_id(path: &Path) -> io::Result<FileId> {
    file_id(&open_entry(path)?)
}

#[cfg(not(windows))]
fn entry_id(path: &Path) -> io::Result<FileId> {
    use std::os::unix::fs::MetadataExt;
    let m = stat_link(path)?;
    Ok(FileId {
        volume: m.dev(),
        file: u128::from(m.ino()),
        full: !id_seam()?,
    })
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
        // shortcut: FS-T1 R1 - the re-check holds the destination until just before this call, so a write in the
        // instant between that release and this rename is replaced; Windows has no replace-if-unchanged.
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

/// What [`publish_new`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewFile {
    /// Published, with the stamp of the file published, read through a handle on it (`None` without that handle or a
    /// usable timestamp).
    Created(Option<SourceStamp>),
    /// A file was at the destination by the move; nothing was written.
    Exists,
}

/// Publish a complete new file without replacing a destination that appeared meanwhile.
/// Only a collision at the final move is a skip. Staging and other move errors fail the job; a staging error names
/// `path` as given, and so does the error for a temp file another program replaced before its stamp handle opened.
pub fn publish_new(path: &Path, bytes: &[u8]) -> io::Result<NewFile> {
    let (mut temp, target) = stage(path).map_err(|e| at_destination(path, e))?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    let id = file_id(temp.as_file())?;
    // Taken while the writing handle is still open, as in `publish`: the written file's id stays in use until the
    // move, so the reopened handle's id below can only match that file (review r2 I2).
    let _hold = open_entry(temp.path())?;
    // The writing handle closes here, before `held` opens.
    let mut temp = temp.into_temp_path();
    run_hook(Kind::BeforeReopen, path);
    let held = match reopened(&temp, id) {
        Ok(held) => held,
        Err(e) => {
            // The temp name may hold another file now: it is neither published nor deleted.
            temp.disable_cleanup(true);
            return Err(at_destination(path, e));
        }
    };
    run_hook(Kind::BeforeSwap, path);
    // shortcut: FS-T1 R6 - a temp file swapped between the check above and this move is published, as the move takes
    // a path; upgrade to a rename through the checked handle (FileRenameInfo) if that is ever seen, as in `publish`.
    match temp.persist_noclobber(&target) {
        Ok(()) => {
            run_hook(Kind::AfterPublish, path);
            Ok(NewFile::Created(held.as_ref().and_then(stamp_of)))
        }
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => Ok(NewFile::Exists),
        Err(e) => Err(e.error),
    }
}

/// The stamp handle on the temp file `temp`, reopened by name after its writing handle (whose file id is `id`) closed.
/// `Err` when another file is at that name now, or its id cannot be read (review r2 I2). Without the handle the stamp
/// is left out (FS-C7), but the name's own id must still be `id`.
fn reopened(temp: &Path, id: FileId) -> io::Result<Option<File>> {
    match open_stamp(temp) {
        Ok(held) if file_id(&held)? == id => Ok(Some(held)),
        Ok(_) => Err(staged_replaced()),
        Err(_) if entry_id(temp)? == id => Ok(None),
        Err(_) => Err(staged_replaced()),
    }
}

/// Stream `input` into a staged temp while hashing it, then publish it no-clobber. Returns the hash of the bytes
/// streamed, or `None` when `path` exists by then. A failed read leaves nothing at `path` and no temp; a staging error
/// names `path` as given.
pub fn publish_stream(path: &Path, mut input: impl Read) -> io::Result<Option<String>> {
    let (mut temp, target) = stage(path).map_err(|e| at_destination(path, e))?;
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
    // shortcut: FS-T1 R6 - unlike `publish_new`, the staged file's identity is not checked before this move, so a file
    // another program swaps in at the temp name while it streams is published, and the hash returned is the stream's;
    // nothing at `path` is replaced (no-clobber). Upgrade to `publish_new`'s id re-check if that is ever seen.
    match temp.persist_noclobber(&target) {
        Ok(_) => {
            run_hook(Kind::AfterPublish, path);
            Ok(Some(hex::encode(hasher.finalize())))
        }
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => Ok(None),
        Err(e) => Err(e.error),
    }
}

/// Replace `path` with `bytes` while its stamp is still `stamp`: the bytes are staged in its folder and flushed first,
/// so only the stamp check and the move are left (spec §3.7 R1). `Ok(false)` when the stamp changed; nothing is
/// written then, and the staged file is removed, as on any error. For Tessalith's own records (the manifest's
/// compaction), whose ownership is the stamp read with them rather than one of `publish`'s claims.
pub(crate) fn replace_if_unchanged(
    path: &Path,
    bytes: &[u8],
    stamp: SourceStamp,
) -> io::Result<bool> {
    let (mut temp, target) = stage(path).map_err(|e| at_destination(path, e))?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    // `keep` sets the staged file's attributes and closes its handle, and `Swap::new` readies the paths, both before
    // the check, so only the move runs after it (tempfile's `persist` would set attributes after the check).
    let staged = temp.into_temp_path().keep().map_err(|e| e.error)?;
    let swap = Swap::new(&staged, &target);
    let moved = swap.and_then(|swap| {
        run_hook(Kind::BeforeSwap, path);
        // shortcut: FS-T1 R1 - a non-Tessalith write after this check is replaced.
        let dir_is_plain =
            stat_link(folder_of(path)).is_ok_and(|m| m.is_dir() && !is_reparse_point(&m));
        let current = || {
            stat_link(path)
                .ok()
                .filter(|m| m.is_file() && !is_reparse_point(m))
                .and_then(|m| SourceStamp::of_metadata(&m))
        };
        if !dir_is_plain || current() != Some(stamp) {
            return Ok(false);
        }
        swap.replace().map(|()| true)
    });
    if !matches!(moved, Ok(true)) {
        // Best effort: the staged file is Tessalith's own (FS-C12), and a failure to remove it is not worth another error.
        let _ = std::fs::remove_file(&staged);
    }
    moved
}

/// One same-folder move that never replaces (FS-T1 rule 2: no link-then-unlink, no copy fallback). `Ok(false)` when
/// `to` exists; any other failure is an error, and `from` is untouched. Not tempfile's `persist_noclobber`, which sets
/// the source's attributes before the move and again after a refusal, altering a file that may not be ours.
pub fn rename_noclobber(from: &Path, to: &Path) -> io::Result<bool> {
    let moved = move_noclobber_as(from, to, true)?;
    if moved {
        run_hook(Kind::AfterPublish, to);
    }
    Ok(moved)
}

/// Whether `a` and `b` name one file (spec C14): file identity, the volume serial and file index, never the paths, so
/// two distinct files whose names differ only in case on a case-sensitive folder are two, and two hard links are one.
/// An error when either cannot be opened (a missing file included).
pub fn same_file(a: &Path, b: &Path) -> io::Result<bool> {
    same_file::is_same_file(a, b)
}

/// `rename_noclobber` without its hooks, for the moves inside `publish` and `remove_if`.
fn move_noclobber(from: &Path, to: &Path) -> io::Result<bool> {
    move_noclobber_as(from, to, false)
}

/// The no-clobber move; `hooked` runs the `BeforeSwap` hook keyed by `to` directly before the move call.
#[cfg(windows)]
fn move_noclobber_as(from: &Path, to: &Path, hooked: bool) -> io::Result<bool> {
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS};
    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};
    let (long_from, long_to) = (long_form(from)?, long_form(to)?);
    one_folder(from, to, &long_from, &long_to)?;
    let (from_w, to_w) = (wide(&long_from), wide(&long_to));
    if hooked {
        run_hook(Kind::BeforeSwap, to);
    }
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
fn move_noclobber_as(from: &Path, to: &Path, hooked: bool) -> io::Result<bool> {
    one_folder(
        from,
        to,
        &std::path::absolute(from)?,
        &std::path::absolute(to)?,
    )?;
    // shortcut: non-Windows has no no-replace move here, so a file that appears after this check is replaced;
    // Windows is the supported target.
    if stat_link(to).is_ok() {
        return Ok(false);
    }
    if hooked {
        run_hook(Kind::BeforeSwap, to);
    }
    std::fs::rename(from, to).map(|()| true)
}

/// `Err(InvalidInput)` unless the absolute forms of `from` and `to` share a folder. Folder spellings that differ only
/// in ASCII case count as one folder only when they open as the same folder by full id: a case-sensitive folder can
/// hold `A` and `a` side by side (review I2). With the 64-bit fallback id only the same spelling is one folder
/// (review r2 item 2).
fn one_folder(from: &Path, to: &Path, abs_from: &Path, abs_to: &Path) -> io::Result<()> {
    let same = match (abs_from.parent(), abs_to.parent()) {
        (Some(a), Some(b)) => {
            let (x, y) = (
                a.as_os_str().as_encoded_bytes(),
                b.as_os_str().as_encoded_bytes(),
            );
            x == y
                || (x.eq_ignore_ascii_case(y) && {
                    let id = entry_id(a)?;
                    id.full && id == entry_id(b)?
                })
        }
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
    // The file was not the expected one (other bytes, or a link); it is back at its name.
    Different,
    // The file was not the expected one and the name was taken meanwhile; it is kept here.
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
/// `<name>.kept-<n>` when that name was taken meanwhile. So does a link (a symbolic link or junction): neither it nor
/// the file it names is deleted.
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
    // A link is held as itself, never the file it names, and is not hashed: it goes back like other bytes (review C1).
    let checked = open_aside(&aside).and_then(|file| {
        let disk = if is_link(&file, &aside)? {
            None
        } else {
            count_hash(&aside);
            Some(hash_reader(&file)?)
        };
        Ok((file, disk))
    });
    let error = match checked {
        Ok((file, Some(disk))) if disk == sha256 => match delete_through(file, &aside, path) {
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

/// The aside file itself (a link there is not followed, and a junction opens too, so its tag is read), opened with no
/// sharing and DELETE access so it can be deleted through this handle.
#[cfg(windows)]
fn open_aside(aside: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Foundation::GENERIC_READ;
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    File::options()
        .access_mode(GENERIC_READ | DELETE)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(aside)
}

#[cfg(not(windows))]
fn open_aside(aside: &Path) -> io::Result<File> {
    File::open(aside)
}

/// Whether the open `file` (opened at `path` without following a link) is a link: a name-surrogate reparse point (a
/// symbolic link, junction or mount point), which names another file. Other reparse points, such as cloud-synced or
/// deduplicated files, hold their own bytes (FS-C4).
#[cfg(windows)]
fn is_link(file: &File, _path: &Path) -> io::Result<bool> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileAttributeTagInfo, GetFileInformationByHandleEx, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_ATTRIBUTE_TAG_INFO,
    };
    // `IsReparseTagNameSurrogate` (winnt.h): bit 29 of the tag.
    const NAME_SURROGATE: u32 = 0x2000_0000;
    let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
    // SAFETY: `file` is an open handle for the whole call, and `info` is a live `FILE_ATTRIBUTE_TAG_INFO` of the size
    // passed.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileAttributeTagInfo,
            (&raw mut info).cast(),
            size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        && info.ReparseTag & NAME_SURROGATE != 0)
}

#[cfg(not(windows))]
fn is_link(_file: &File, path: &Path) -> io::Result<bool> {
    // shortcut: non-Windows asks the name after opening it; Windows asks the open handle and is the supported target.
    Ok(stat_link(path)?.is_symlink())
}

/// Mark the hashed handle's file for deletion; it goes when the handle closes. The `Released` hook, keyed by `hook`,
/// runs right after the handle is released, where a delete by name would follow (review I3).
#[cfg(windows)]
fn delete_through(file: File, _aside: &Path, hook: &Path) -> io::Result<()> {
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
    run_hook(Kind::Released, hook);
    Ok(())
}

#[cfg(not(windows))]
fn delete_through(file: File, aside: &Path, hook: &Path) -> io::Result<()> {
    drop(file);
    run_hook(Kind::Released, hook);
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

/// A cross-process lock: a lock file opened with share mode 0 and held for as long as the value lives, as `modscan`'s
/// `ScanLock` does (spec C13). The manifest takes `_sdc/manifest.lock` with it; the GUI's sidecar takes its own.
///
/// Stale-lock rule (FS-T1 rule 3): exclusion is the live handle, not the file. A crashed holder's handle is closed by
/// the OS, and the next [`FileLock::take`] reopens the leftover file. The file is never deleted and has no age
/// threshold.
pub struct FileLock {
    #[cfg(windows)]
    _file: File,
}

impl FileLock {
    /// Creates `path`'s folder, then opens `path` exclusively, retrying every 50 ms while another handle holds it;
    /// `None` once `wait` has run out (`Duration::ZERO` tries once).
    #[cfg(windows)]
    pub fn take(path: &Path, wait: std::time::Duration) -> io::Result<Option<FileLock>> {
        use std::os::windows::fs::OpenOptionsExt;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let end = std::time::Instant::now() + wait;
        loop {
            match File::options()
                .write(true)
                .create(true)
                .truncate(false)
                .share_mode(0)
                .open(path)
            {
                Ok(file) => return Ok(Some(FileLock { _file: file })),
                Err(e) if sharing_violation(&e) => {
                    if std::time::Instant::now() >= end {
                        return Ok(None);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// shortcut: no lock off Windows, where Tessalith does not ship; upgrade to std `File::try_lock` if it ever does.
    #[cfg(not(windows))]
    pub fn take(_path: &Path, _wait: std::time::Duration) -> io::Result<Option<FileLock>> {
        Ok(Some(FileLock {}))
    }
}

/// File identity and lock tests. The lock tests need a real second process (Tasks 6 and 13):
/// an in-process pair is already serialised by the process's own mutexes and proves nothing.
#[cfg(feature = "test-hooks")]
pub mod test_support {
    use super::FileLock;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::path::Path;
    use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

    const VAR: &str = "SDC_LOCK_CHILD";

    thread_local! {
        pub(super) static IDS: std::cell::Cell<Ids> = const { std::cell::Cell::new(Ids::Real) };
    }

    /// What `file_id` gives on this thread (`id_seam`).
    #[derive(Clone, Copy)]
    pub enum Ids {
        Real,
        // The 64-bit form of a volume without `FILE_ID_INFO`.
        Fallback,
        Fail,
    }

    /// `f` with `file_id` giving `ids` on this thread.
    pub fn with_ids<T>(ids: Ids, f: impl FnOnce() -> T) -> T {
        let previous = IDS.replace(ids);
        let out = f();
        IDS.set(previous);
        out
    }

    /// The child's half, run by a test binary's `lock_child` test: with `SDC_LOCK_CHILD=<lock path>` it takes that
    /// lock, prints `locked` and holds it until `release` (or the end of stdin); without the variable it does nothing.
    pub fn run_lock_child() {
        let Some(lock) = std::env::var_os(VAR) else {
            eprintln!("skipped: lock child only");
            return;
        };
        let held = FileLock::take(Path::new(&lock), std::time::Duration::from_secs(5))
            .expect("open the lock file")
            .expect("the lock is free");
        let mut out = std::io::stdout().lock();
        // On its own line: libtest has printed its header before the test runs.
        writeln!(out, "\nlocked").unwrap();
        out.flush().unwrap();
        drop(out);
        let mut line = String::new();
        while std::io::stdin().lock().read_line(&mut line).unwrap_or(0) > 0 {
            if line.trim() == "release" {
                break;
            }
            line.clear();
        }
        drop(held);
    }

    /// A child process holding a lock, started by [`LockChild::spawn`]. Dropping it kills the child, so a failed
    /// assertion never leaves a holder behind.
    pub struct LockChild {
        child: Child,
        stdin: Option<ChildStdin>,
        stdout: BufReader<ChildStdout>,
    }

    impl LockChild {
        /// Re-runs the current test binary on its test `test_name` (a `lock_child` test) with `SDC_LOCK_CHILD=lock`,
        /// set on this command only, and returns once the child printed `locked`.
        pub fn spawn(test_name: &str, lock: &Path) -> LockChild {
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", test_name, "--nocapture"])
                .env(VAR, lock)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap();
            let stdin = child.stdin.take();
            let stdout = BufReader::new(child.stdout.take().unwrap());
            let mut this = LockChild {
                child,
                stdin,
                stdout,
            };
            let mut seen = String::new();
            loop {
                let mut line = String::new();
                if this.stdout.read_line(&mut line).unwrap() == 0 {
                    panic!(
                        "the lock child exited before it took {}: {seen}",
                        lock.display()
                    );
                }
                if line.trim() == "locked" {
                    return this;
                }
                seen.push_str(&line);
            }
        }

        /// Tells the child to release the lock and waits for it to exit.
        pub fn release(mut self) {
            if let Some(mut stdin) = self.stdin.take() {
                writeln!(stdin, "release").unwrap();
            }
            let mut rest = String::new();
            let _ = self.stdout.read_to_string(&mut rest);
            let status = self.child.wait().unwrap();
            assert!(status.success(), "the lock child failed: {rest}");
        }

        /// Kills the child (TerminateProcess, so no error reporting can stall it) and waits for it to exit.
        pub fn crash(mut self) {
            self.child.kill().unwrap();
            self.child.wait().unwrap();
        }
    }

    impl Drop for LockChild {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Which seam a test hook fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    BeforeSwap,
    AfterPublish,
    AfterAside,
    DuringRecheck,
    Released,
    BeforeAdoptStamp,
    BeforeReopen,
    BeforeHold,
    BeforeCopyRead,
    BeforeCopies,
    WalkEntry,
    WalkFolder,
    DonorRead,
    Hash,
    DestinationHash,
    Read,
    BeforeRecipe,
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

/// Run `f` after staging and before the second observation (`publish`), the no-clobber move (`publish_new`,
/// `publish_stream`) or the stamp check (`replace_if_unchanged`), keyed by the destination path as given.
/// `rename_noclobber` runs it keyed by its `to`, directly before its one move call, after every check it makes.
#[cfg(feature = "test-hooks")]
pub fn on_before_swap(path: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    add_hook(Kind::BeforeSwap, path, f)
}

/// Run `f` right after the publishing move, keyed by the destination path as given. In `publish` and `publish_new` it
/// runs before the stamp is read, and on Windows the published file can then be renamed over but not written.
#[cfg(feature = "test-hooks")]
pub fn on_after_publish(path: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    add_hook(Kind::AfterPublish, path, f)
}

/// Run `f` in `remove_if` after the move aside and before the hash, keyed by the path being removed.
#[cfg(feature = "test-hooks")]
pub fn on_after_aside(path: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    add_hook(Kind::AfterAside, path, f)
}

/// Run `f` in `publish`'s final re-check of a destination it replaces, after the hash and before the compare, while
/// the re-check still holds the destination open; keyed by the destination path as given.
#[cfg(feature = "test-hooks")]
pub fn on_recheck(path: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    add_hook(Kind::DuringRecheck, path, f)
}

/// Run `f` in `remove_if`, after the moved-aside file's hash matched, right after the handle it was hashed through is
/// released: on Windows the file was deleted through that handle, so nothing is left at the aside name; the
/// non-Windows shortcut deletes the aside name next. Keyed by the path being removed.
#[cfg(feature = "test-hooks")]
pub fn on_release(path: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    add_hook(Kind::Released, path, f)
}

/// Run `f` in `publish` when it adopts equal bytes, after they were proved equal and before the stamp is read; keyed by
/// the destination path as given.
#[cfg(feature = "test-hooks")]
pub fn on_adopt(path: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    add_hook(Kind::BeforeAdoptStamp, path, f)
}

/// Run `f` in `publish_new` after the writing handle on the temp file closes and before the stamp handle reopens it by
/// name; keyed by the destination path as given.
#[cfg(feature = "test-hooks")]
pub fn on_before_reopen(path: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    add_hook(Kind::BeforeReopen, path, f)
}

/// Run `f` in `publish` after the staged file is written and before its name is opened again for the hold that keeps
/// its id in use; keyed by the destination path as given.
#[cfg(feature = "test-hooks")]
pub fn on_before_hold(path: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    add_hook(Kind::BeforeHold, path, f)
}

/// Run `f` in an Also copy after its destination's first look and before its PBR twin is read; keyed by the copy's
/// destination path as given.
#[cfg(feature = "test-hooks")]
pub fn on_before_copy_read(path: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    add_hook(Kind::BeforeCopyRead, path, f)
}

/// The `on_before_copy_read` seam, which `also`'s copies run.
pub(crate) fn before_copy_read(path: &Path) {
    run_hook(Kind::BeforeCopyRead, path);
}

/// Run `f` in `read_recorded` right before the old file is read, keyed by its path.
#[cfg(feature = "test-hooks")]
pub fn on_donor_read(path: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    add_hook(Kind::DonorRead, path, f)
}

/// Run `f` at each destination hash by publication, including an observation before a copy.
#[cfg(feature = "test-hooks")]
pub fn on_destination_hash(path: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    add_hook(Kind::DestinationHash, path, f)
}

/// Run `f` each time `manifest::sha256_file` hashes the file at `path`.
#[cfg(feature = "test-hooks")]
pub fn on_hash(path: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    add_hook(Kind::Hash, path, f)
}

/// The `on_hash` seam.
pub(crate) fn hashing(path: &Path) {
    run_hook(Kind::Hash, path);
}

/// Run `f` each time `observe` reads the output at `path`, an Also copy reads its PBR file there, or the manifest there is
/// read.
#[cfg(feature = "test-hooks")]
pub fn on_read(path: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    add_hook(Kind::Read, path, f)
}

/// The `on_read` seam.
pub(crate) fn reading(path: &Path) {
    run_hook(Kind::Read, path);
}

/// Run `f` in an Also export once its copies are chosen and before the first is made; keyed by the Vanilla output root.
#[cfg(feature = "test-hooks")]
pub fn on_before_copies(root: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    add_hook(Kind::BeforeCopies, root, f)
}

/// The `on_before_copies` seam.
pub(crate) fn before_copies(root: &Path) {
    run_hook(Kind::BeforeCopies, root);
}

/// Run `f` in an Also export's walk of its folders when it reaches the entry at `path`, before it looks at it.
#[cfg(feature = "test-hooks")]
pub fn on_walk_entry(path: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    add_hook(Kind::WalkEntry, path, f)
}

/// Run `f` in an Also export's walk of its folders right before it opens the folder `path`.
#[cfg(feature = "test-hooks")]
pub fn on_walk_folder(path: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    add_hook(Kind::WalkFolder, path, f)
}

/// The `on_walk_folder` seam.
pub(crate) fn walk_folder(path: &Path) {
    run_hook(Kind::WalkFolder, path);
}

/// The `on_walk_entry` seam.
pub(crate) fn walk_entry(path: &Path) {
    run_hook(Kind::WalkEntry, path);
}

/// Run `f` when packing is about to plan the recipe whose first source is `path`.
#[cfg(feature = "test-hooks")]
pub fn on_before_recipe(path: &Path, f: impl Fn() + Send + Sync + 'static) -> Hook {
    add_hook(Kind::BeforeRecipe, path, f)
}

/// The `on_before_recipe` seam.
pub(crate) fn before_recipe(path: &Path) {
    run_hook(Kind::BeforeRecipe, path);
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
    use super::test_support::{with_ids, Ids, IDS};
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    thread_local! {
        pub(super) static PATH_STATS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        pub(super) static HASHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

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

    /// The hash is the buffer's, and (Task 2 review I2) the stamp is the published file's own, read through its handle:
    /// a file put over the destination right after the move is not stamped as ours, for a new or a replaced file.
    #[test]
    fn the_recorded_hash_is_the_buffer_even_if_the_file_changes_after_publication() {
        let d = tempfile::tempdir().unwrap();
        for (name, old) in [("new.bin", None), ("replaced.bin", Some(&b"old ours"[..]))] {
            let p = d.path().join(name);
            let claim = match old {
                Some(old) => {
                    fs::write(&p, old).unwrap();
                    Claim {
                        any: true,
                        ..Claim::default()
                    }
                }
                None => Claim::default(),
            };
            let q = p.clone();
            let _h = on_after_publish(&p, move || {
                let other = q.with_extension("later");
                fs::write(&other, b"later!").unwrap();
                fs::rename(&other, &q).unwrap();
            });
            match publish(&p, b"ours", &claim, None).unwrap() {
                Outcome::Done {
                    kind,
                    sha256,
                    stamp,
                } => {
                    let want = if old.is_some() {
                        Written::Replaced
                    } else {
                        Written::Created
                    };
                    assert_eq!(kind, want, "{name}");
                    assert_eq!(sha256, sha(b"ours"), "{name}");
                    assert_eq!(
                        stamp.map(|s| s.size),
                        Some(4),
                        "{name}: the published file's"
                    );
                }
                other => panic!("{name}: {other:?}"),
            }
            assert_eq!(fs::read(&p).unwrap(), b"later!", "{name}");
        }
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
                staged_left: None,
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
        // The caller's own observation of the folder gives the same error, and so does a folder made after the
        // caller observed the destination absent.
        let e = publish(&p, b"ours", &any, Some(observe(&p))).expect_err("a folder is an error");
        assert_eq!(e.to_string(), format!("{} is a folder", p.display()));
        let absent = Some(Observation::Absent);
        let e = publish(&p, b"ours", &any, absent).expect_err("a folder is an error");
        assert_eq!(e.to_string(), format!("{} is a folder", p.display()));
        assert!(p.is_dir());
        assert!(temps(d.path()).is_empty());
    }

    // Windows only: the non-Windows shortcuts also stat the staged name and the destination by name.
    #[cfg(windows)]
    #[test]
    fn a_new_file_makes_one_metadata_query_of_its_destination() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        PATH_STATS.with(|n| n.set(0));
        let first = Some(Observation::Absent);
        let (kind, _) = done(publish(&p, b"ours", &Claim::default(), first).unwrap());
        assert_eq!(kind, Written::Created);
        // C5: the caller's check before encoding, this one (the folder check) and the no-clobber move are a new
        // file's whole budget. Every path stat this file makes is counted, so this is the only one.
        assert_eq!(PATH_STATS.with(std::cell::Cell::get), 1);
        assert_eq!(fs::read(&p).unwrap(), b"ours");
    }

    /// Review I1/I2: ReFS ids are 128 bits, so two files whose ids differ only in the high 64 bits are two files.
    #[cfg(windows)]
    #[test]
    fn file_ids_compare_all_128_bits() {
        use windows_sys::Win32::Storage::FileSystem::{FILE_ID_128, FILE_ID_INFO};
        let info = |high: u8| {
            let mut id = [7u8; 16];
            id[15] = high;
            FILE_ID_INFO {
                VolumeSerialNumber: 0x1234_5678_9abc_def0,
                FileId: FILE_ID_128 { Identifier: id },
            }
        };
        assert_eq!(FileId::from(&info(1)), FileId::from(&info(1)));
        assert_ne!(FileId::from(&info(1)), FileId::from(&info(2)));
    }

    /// The local temp folder is NTFS (or ReFS), which gives `FILE_ID_INFO`: the full form is the one in use, through a
    /// data handle and through `entry_id`'s no-access one alike.
    #[cfg(windows)]
    #[test]
    fn a_local_file_has_its_full_id() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        fs::write(&p, b"x").unwrap();
        let id = file_id(&File::open(&p).unwrap()).unwrap();
        assert!(id.full, "{id:?}");
        assert_eq!(entry_id(&p).unwrap(), id);
    }

    /// The budget test above counts only the stats made through `stat` and `stat_link`, so every path stat in this
    /// file goes through them: a direct one, such as the old absence check by `symlink_metadata`, fails here.
    #[test]
    fn no_path_stat_bypasses_the_counted_wrappers() {
        let src = include_str!("publish.rs");
        let code = &src[..src.find("mod tests {").expect("the tests module")];
        let allowed = [
            ("fs::metadata(", 1),
            ("fs::symlink_metadata(", 1),
            ("SourceStamp::of(", 0),
            (".exists()", 0),
            (".try_exists(", 0),
        ];
        for (needle, n) in allowed {
            assert_eq!(code.matches(needle).count(), n, "{needle}");
        }
    }

    #[test]
    fn a_borrowing_shape_test_makes_a_file_ours() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        // Caller-local data the predicate borrows for the length of the export.
        let marker = b"CUBE".to_vec();
        let cube = |b: &[u8]| b.starts_with(&marker);
        let claim = Claim {
            accept: Some(&cube),
            ..Claim::default()
        };
        fs::write(&p, b"CUBE old").unwrap();
        let (kind, _) = done(publish(&p, b"new", &claim, None).unwrap());
        assert_eq!(kind, Written::Replaced);
        assert_eq!(fs::read(&p).unwrap(), b"new");
        // `new` has no marker, so the test reads the file on disk, not the buffer.
        let nw = refused(publish(&p, b"newer", &claim, None).unwrap());
        assert_eq!(nw.reason, NotWrittenReason::Unrecorded);
        assert_eq!(fs::read(&p).unwrap(), b"new");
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

    /// FS-C82: an approval names a file that was there; absent at the first look, supplied or not, nothing is created.
    /// Under a record only, or with no claim, the same absent path is created.
    #[test]
    fn an_approved_absent_file_is_not_created() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        let seen = sha(b"theirs");
        let approved = Claim {
            approved_sha256: Some(&seen),
            ..Claim::default()
        };
        for first in [None, Some(Observation::Absent)] {
            let nw = refused(publish(&p, b"ours", &approved, first.clone()).unwrap());
            assert_eq!(
                (nw.reason, nw.disk_sha256),
                (NotWrittenReason::ChangedSinceApproved, None),
                "{first:?}"
            );
            assert!(!p.exists());
        }
        let recorded = claim_recorded(&seen);
        assert_eq!(
            done(publish(&p, b"ours", &recorded, None).unwrap()).0,
            Written::Created
        );
        fs::remove_file(&p).unwrap();
        let absent = Some(Observation::Absent);
        assert_eq!(
            done(publish(&p, b"ours", &Claim::default(), absent).unwrap()).0,
            Written::Created
        );
        assert!(temps(d.path()).is_empty());
    }

    /// FS-C76: an approval to replace a file never creates one in its place. Equal bytes approved from a supplied
    /// observation, with the file gone since, are refused and the path stays absent; under a record the same gone file
    /// is still published as new (spec C4's adoption rule).
    #[test]
    fn an_approved_file_that_disappeared_is_never_recreated() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        fs::write(&p, b"ours").unwrap();
        let first = observe(&p);
        fs::remove_file(&p).unwrap();
        let seen = sha(b"ours");
        let approved = Claim {
            approved_sha256: Some(&seen),
            ..Claim::default()
        };
        let nw = refused(publish(&p, b"ours", &approved, Some(first.clone())).unwrap());
        assert_eq!(
            (nw.reason, nw.disk_sha256),
            (NotWrittenReason::ChangedDuringExport, None)
        );
        assert!(!p.exists());
        assert!(temps(d.path()).is_empty());
        let (kind, _) = done(publish(&p, b"ours", &claim_recorded(&seen), Some(first)).unwrap());
        assert_eq!(kind, Written::Created);
    }

    /// Task 2 review, left over: an adopted file's stamp is read through the handle that proved its bytes equal, so a
    /// file renamed over the destination right after is not stamped as ours, with or without a supplied observation.
    #[test]
    fn an_adopted_file_is_stamped_through_the_handle_that_proved_it() {
        let d = tempfile::tempdir().unwrap();
        for supplied in [false, true] {
            let p = d.path().join(format!("a{supplied}.bin"));
            fs::write(&p, b"ours").unwrap();
            let q = p.clone();
            let _h = on_adopt(&p, move || {
                let other = q.with_extension("later");
                fs::write(&other, b"later!").unwrap();
                fs::rename(&other, &q).unwrap();
            });
            let first = supplied.then(|| observe(&p));
            match publish(&p, b"ours", &Claim::default(), first).unwrap() {
                Outcome::Done {
                    kind: Written::Adopted,
                    stamp,
                    ..
                } => assert_eq!(stamp.map(|s| s.size), Some(4), "supplied: {supplied}"),
                other => panic!("supplied: {supplied}: {other:?}"),
            }
            assert_eq!(fs::read(&p).unwrap(), b"later!");
        }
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
    fn the_final_check_holds_the_destination_against_writers() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        let late = d.path().join("late.bin");
        fs::write(&p, b"old ours").unwrap();
        let old = sha(b"old ours");
        let tried = Arc::new(Mutex::new(Vec::new()));
        let (t, q, l) = (tried.clone(), p.clone(), late.clone());
        // A writer that renames its file over the destination, then one that writes it in place, both while the
        // re-check has hashed the destination and not yet compared.
        let _h = on_recheck(&p, move || {
            fs::write(&l, b"late").unwrap();
            let renamed = fs::rename(&l, &q).is_ok();
            let written = fs::write(&q, b"late").is_ok();
            t.lock().unwrap().extend([renamed, written]);
        });
        let r = publish(&p, b"new ours", &claim_recorded(&old), None).unwrap();
        // Neither got in, so the replace overwrote nothing of theirs.
        assert_eq!(*tried.lock().unwrap(), [false, false]);
        assert_eq!(done(r).0, Written::Replaced);
        assert_eq!(fs::read(&p).unwrap(), b"new ours");
        assert!(temps(d.path()).is_empty());
    }

    /// The staged file in `dir`, moved to `ours.moved`, with other bytes put under its name; returns that name.
    fn substitute_staged(dir: &Path) -> PathBuf {
        let staged = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(".sdc-")
            })
            .expect("a staged file");
        fs::rename(&staged, dir.join("ours.moved")).unwrap();
        fs::write(&staged, b"substitute").unwrap();
        staged
    }

    #[test]
    fn a_substituted_staged_file_is_never_published_or_deleted() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        let old = sha(b"old ours");
        let seen = Arc::new(Mutex::new(None));
        let swap = |edit: bool| {
            let (s, dir, q) = (seen.clone(), d.path().to_path_buf(), p.clone());
            on_before_swap(&p, move || {
                *s.lock().unwrap() = Some(substitute_staged(&dir));
                if edit {
                    fs::write(&q, b"edited").unwrap();
                }
            })
        };
        // Each case leaves the substitute where it was put and `ours.moved` beside it; both are cleared after.
        let keeps_substitute = || {
            let staged = seen.lock().unwrap().take().expect("the hook ran");
            assert_eq!(fs::read(&staged).unwrap(), b"substitute");
            fs::remove_file(staged).unwrap();
            fs::remove_file(d.path().join("ours.moved")).unwrap();
        };
        let replaced_text = format!(
            "{}: its temporary file was moved or replaced by another program; nothing was written",
            p.display()
        );

        // A refusal never deletes the substitute.
        fs::write(&p, b"old ours").unwrap();
        let h = swap(true);
        let nw = refused(publish(&p, b"new ours", &claim_recorded(&old), None).unwrap());
        drop(h);
        assert_eq!(nw.reason, NotWrittenReason::ChangedDuringExport);
        keeps_substitute();

        // A replace never publishes it under the buffer's hash.
        fs::write(&p, b"old ours").unwrap();
        let h = swap(false);
        let e = publish(&p, b"new ours", &claim_recorded(&old), None).expect_err("refused");
        drop(h);
        assert_eq!(e.to_string(), replaced_text);
        assert_eq!(fs::read(&p).unwrap(), b"old ours");
        keeps_substitute();

        // Nor does a new file.
        fs::remove_file(&p).unwrap();
        let h = swap(false);
        let e = publish(&p, b"new ours", &Claim::default(), None).expect_err("refused");
        drop(h);
        assert_eq!(e.to_string(), replaced_text);
        assert!(!p.exists());
        keeps_substitute();
        assert!(temps(d.path()).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn a_staged_file_a_reader_holds_is_still_removed_after_a_refusal() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        };
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        fs::write(&p, b"old ours").unwrap();
        let old = sha(b"old ours");
        let reader = Arc::new(Mutex::new(None));
        let (r, dir, q) = (reader.clone(), d.path().to_path_buf(), p.clone());
        // A scanner opens the staged file, sharing everything, and the destination changes, so it is refused.
        let _h = on_before_swap(&p, move || {
            let staged = temps(&dir).pop().expect("a staged file");
            let all = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
            let f = File::options()
                .read(true)
                .share_mode(all)
                .open(dir.join(staged));
            *r.lock().unwrap() = Some(f.unwrap());
            fs::write(&q, b"edited").unwrap();
        });
        let nw = refused(publish(&p, b"new ours", &claim_recorded(&old), None).unwrap());
        assert_eq!(nw.reason, NotWrittenReason::ChangedDuringExport);
        drop(reader.lock().unwrap().take().expect("the hook ran"));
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

    /// Task 3 review Important: a lock another program takes after the first observation is a read failure, not a
    /// change, both where equal bytes are proved again and at a replace's final re-check.
    #[cfg(windows)]
    #[test]
    fn a_lock_taken_after_the_first_look_is_listed_unreadable() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        fs::write(&p, b"ours").unwrap();
        let lock = |q: &Path| File::options().read(true).share_mode(0).open(q).unwrap();
        let seen = Some(observe(&p));
        let held = lock(&p);
        let nw = refused(publish(&p, b"ours", &Claim::default(), seen).unwrap());
        drop(held);
        assert!(
            matches!(nw.reason, NotWrittenReason::Unreadable(_)),
            "equal bytes: {nw:?}"
        );
        let held = Arc::new(Mutex::new(None));
        let (h, q) = (held.clone(), p.clone());
        let _hook = on_before_swap(&p, move || *h.lock().unwrap() = Some(lock(&q)));
        let ours = sha(b"ours");
        let nw =
            refused(publish(&p, b"new ours", &claim_recorded(&ours), Some(observe(&p))).unwrap());
        drop(held.lock().unwrap().take().expect("the hook ran"));
        assert!(
            matches!(nw.reason, NotWrittenReason::Unreadable(_)),
            "a replace: {nw:?}"
        );
        assert_eq!(nw.disk_sha256, None);
        assert_eq!(fs::read(&p).unwrap(), b"ours");
        assert!(temps(d.path()).is_empty());
    }

    /// Task 3 review Critical: a stamp-only record (P1) vouches by the size and mtime of the file the final re-check
    /// holds, beside its hash. The first observation read a foreign file, the original was back for `judge`, and the
    /// foreign file returned before the re-check: its hash is the one observed, its stamp is not the record's.
    #[test]
    fn a_legacy_stamp_is_checked_on_the_file_the_recheck_holds() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        fs::write(&p, b"old ours").unwrap();
        let legacy = Claim {
            legacy_stamp: SourceStamp::of(&p),
            ..Claim::default()
        };
        let foreign = sha(b"a foreign file");
        let first = Some(Observation::Present {
            sha256: foreign.clone(),
        });
        let q = p.clone();
        let _h = on_before_swap(&p, move || fs::write(&q, b"a foreign file").unwrap());
        let nw = refused(publish(&p, b"new ours", &legacy, first).unwrap());
        assert_eq!(
            (nw.reason, nw.disk_sha256),
            (NotWrittenReason::ChangedDuringExport, Some(foreign))
        );
        assert_eq!(fs::read(&p).unwrap(), b"a foreign file");
        assert!(temps(d.path()).is_empty());
    }

    /// FS-C10: a destination whose state was unknown is published no-clobber only, even with `any`: equal bytes found
    /// there are not adopted, so the file is kept and listed; an absent one is created.
    #[test]
    fn an_unknown_destination_never_adopts_or_replaces() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        fs::write(&p, b"ours").unwrap();
        let unknown = Claim {
            no_clobber: true,
            any: true,
            ..Claim::default()
        };
        let ours: &[u8] = b"ours";
        for (bytes, first) in [(ours, None), (ours, Some(observe(&p))), (&b"new"[..], None)] {
            let nw = refused(publish(&p, bytes, &unknown, first).unwrap());
            assert_eq!(
                (nw.reason, nw.disk_sha256),
                (NotWrittenReason::Unrecorded, Some(sha(b"ours")))
            );
        }
        assert_eq!(fs::read(&p).unwrap(), b"ours");
        fs::remove_file(&p).unwrap();
        let (kind, _) = done(publish(&p, b"ours", &unknown, None).unwrap());
        assert_eq!(kind, Written::Created);
        assert!(temps(d.path()).is_empty());
    }

    /// FS-C7 on the replacing path: when another program holds the staged file open for writing, the stamp handle
    /// cannot open it, but the name still holds the file written, so the replace goes ahead without a stamp. The same
    /// replace without the holder has one.
    #[cfg(windows)]
    #[test]
    fn a_replacement_whose_staged_file_is_held_open_is_published_without_a_stamp() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        let old = sha(b"old ours");
        let open = Arc::new(Mutex::new(vec![]));
        for hold in [false, true] {
            fs::write(&p, b"old ours").unwrap();
            let hook = hold.then(|| {
                let (dir, kept) = (d.path().to_path_buf(), open.clone());
                on_before_hold(&p, move || {
                    let staged = the_one_temp(&dir);
                    let f = File::options().write(true).open(staged).unwrap();
                    kept.lock().unwrap().push(f);
                })
            });
            let r = publish(&p, b"new ours", &claim_recorded(&old), None).unwrap();
            drop(hook);
            assert_eq!(
                open.lock().unwrap().len(),
                usize::from(hold),
                "the hook held it"
            );
            open.lock().unwrap().clear();
            match r {
                Outcome::Done {
                    kind: Written::Replaced,
                    stamp,
                    ..
                } => assert_eq!(stamp.is_some(), !hold, "hold: {hold}"),
                other => panic!("hold: {hold}: {other:?}"),
            }
            assert_eq!(fs::read(&p).unwrap(), b"new ours");
        }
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

    #[cfg(windows)]
    #[test]
    fn a_denied_staging_past_max_path_names_the_destination_and_the_cause() {
        let d = tempfile::tempdir().unwrap();
        // Everyone is denied adding files here and in every folder made under it later, so staging is refused.
        let deny = std::process::Command::new("icacls")
            .arg(d.path())
            .args(["/deny", "*S-1-1-0:(CI)(WD)"])
            .output();
        if !deny.as_ref().is_ok_and(|o| o.status.success()) {
            eprintln!("skipped: icacls could not deny adding files ({deny:?})");
            return;
        }
        let dir = past_max_path(d.path());
        let p = dir.join("a.bin");
        let e = publish(&p, b"ours", &Claim::default(), None).expect_err("staging is denied");
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
        let cause = io::Error::from_raw_os_error(5);
        assert_eq!(e.to_string(), format!("{}: {cause}", p.display()));
        assert!(fs::read_dir(&dir).unwrap().next().is_none());
    }

    /// Review I4 (Task 1), for the two no-clobber writers: the pipeline prints only the error's text, so a denied
    /// staging names the destination as given (never tempfile's `\\?\` temp path) and keeps the cause.
    #[cfg(windows)]
    #[test]
    fn publish_new_and_publish_stream_name_the_destination_when_staging_is_denied() {
        let d = tempfile::tempdir().unwrap();
        let deny = std::process::Command::new("icacls")
            .arg(d.path())
            .args(["/deny", "*S-1-1-0:(CI)(WD)"])
            .output();
        if !deny.as_ref().is_ok_and(|o| o.status.success()) {
            eprintln!("skipped: icacls could not deny adding files ({deny:?})");
            return;
        }
        let dir = past_max_path(d.path());
        let p = dir.join("a.bin");
        let cause = io::Error::from_raw_os_error(5);
        let want = format!("{}: {cause}", p.display());
        let e = publish_new(&p, b"ours").expect_err("staging is denied");
        assert_eq!(
            (e.kind(), e.to_string()),
            (io::ErrorKind::PermissionDenied, want.clone())
        );
        let e = publish_stream(&p, &b"ours"[..]).expect_err("staging is denied");
        assert_eq!(
            (e.kind(), e.to_string()),
            (io::ErrorKind::PermissionDenied, want)
        );
        assert!(fs::read_dir(&dir).unwrap().next().is_none());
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

    /// The `.sdc-del-` file `remove_if` moved aside in `dir`, if it is still there.
    fn aside_in(dir: &Path) -> Option<PathBuf> {
        fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(".sdc-del-")
            })
    }

    // Windows only: non-Windows deletes the aside by name (its shortcut), so the swap there gets in.
    #[cfg(windows)]
    #[test]
    fn remove_if_never_deletes_a_file_swapped_in_at_the_aside_name() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        fs::write(&p, b"x").unwrap();
        let swapped = Arc::new(Mutex::new(None));
        let (s, dir) = (swapped.clone(), d.path().to_path_buf());
        // After the hash matched, where the hashed handle is released (review I3): move the hashed file away and put
        // another at the aside name. Deleted through that handle, the hashed file is already gone, so there is no
        // aside to move; a delete by name after the release would delete the other file.
        let _h = on_release(&p, move || {
            let Some(aside) = aside_in(&dir) else {
                eprintln!("skipped: no aside file in the folder to swap");
                return;
            };
            if fs::rename(&aside, dir.join("hashed.bin")).is_ok() {
                fs::write(&aside, b"other").unwrap();
                *s.lock().unwrap() = Some(aside);
            }
        });
        let r = remove_if(&p, &sha(b"x")).unwrap();
        if let Some(aside) = swapped.lock().unwrap().take() {
            panic!(
                "the hashed file was not held: {r:?}, and the file put at the aside name holds {:?}",
                fs::read(aside).ok()
            );
        }
        assert_eq!(r, Removed::Removed);
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn remove_if_never_deletes_through_a_link() {
        let d = tempfile::tempdir().unwrap();
        let (target, link) = (d.path().join("theirs.bin"), d.path().join("a.bin"));
        fs::write(&target, b"x").unwrap();
        if let Err(e) = std::os::windows::fs::symlink_file(&target, &link) {
            eprintln!("skipped: this account cannot create a symbolic link ({e})");
            return;
        }
        // Following the link would hash the target's bytes, which match.
        assert_eq!(remove_if(&link, &sha(b"x")).unwrap(), Removed::Different);
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read_link(&link).unwrap(), target);
        assert_eq!(fs::read(&target).unwrap(), b"x");
        assert!(temps(d.path()).is_empty());
    }

    // A junction needs no privilege, so this runs where the symbolic-link test above cannot.
    #[cfg(windows)]
    #[test]
    fn a_junction_is_a_link_and_a_folder_or_file_is_not() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        };
        let d = tempfile::tempdir().unwrap();
        let (target, junction, file) = (
            d.path().join("target"),
            d.path().join("j"),
            d.path().join("f.bin"),
        );
        fs::create_dir(&target).unwrap();
        fs::write(&file, b"x").unwrap();
        if let Err(e) = make_junction(&junction, &target) {
            eprintln!("skipped: mklink could not make a junction ({e})");
            return;
        }
        let open = |p: &Path| {
            File::options()
                .access_mode(0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
                .open(p)
                .unwrap()
        };
        assert!(is_link(&open(&junction), &junction).unwrap());
        assert!(!is_link(&open(&target), &target).unwrap());
        assert!(!is_link(&open(&file), &file).unwrap());
    }

    // FS-C45: `link_at` asks the entry itself: a junction is a link, the folder it names and a file are not, and a
    // missing entry is `NotFound`.
    #[cfg(windows)]
    #[test]
    fn link_at_asks_the_entry_itself() {
        let d = tempfile::tempdir().unwrap();
        let (target, junction, file) = (
            d.path().join("target"),
            d.path().join("j"),
            d.path().join("f.bin"),
        );
        fs::create_dir(&target).unwrap();
        fs::write(&file, b"x").unwrap();
        if let Err(e) = make_junction(&junction, &target) {
            eprintln!("skipped: mklink could not make a junction ({e})");
            return;
        }
        assert!(link_at(&junction).unwrap());
        assert!(!link_at(&target).unwrap());
        assert!(!link_at(&file).unwrap());
        let missing = link_at(&d.path().join("none.bin")).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
    }

    // FS-C52: off Windows a symlink, dangling included, is a link without being followed.
    #[cfg(unix)]
    #[test]
    fn link_at_sees_a_dangling_unix_symlink() {
        let d = tempfile::tempdir().unwrap();
        let (link, file) = (d.path().join("l"), d.path().join("f.bin"));
        std::os::unix::fs::symlink(d.path().join("nowhere"), &link).unwrap();
        fs::write(&file, b"x").unwrap();
        assert!(link_at(&link).unwrap());
        assert!(!link_at(&file).unwrap());
        assert_eq!(
            link_at(&d.path().join("none.bin")).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    /// A junction at `link` to the folder `target`; needs no privilege.
    #[cfg(windows)]
    fn make_junction(link: &Path, target: &Path) -> Result<(), String> {
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output();
        match made {
            Ok(o) if o.status.success() => Ok(()),
            other => Err(format!("{other:?}")),
        }
    }

    // Review C2 (FS-C6): the re-check holds the link itself, never the file it names, and refuses it.
    #[cfg(windows)]
    #[test]
    fn a_destination_that_becomes_a_junction_is_never_replaced() {
        let d = tempfile::tempdir().unwrap();
        let (p, target) = (d.path().join("a.bin"), d.path().join("target"));
        fs::create_dir(&target).unwrap();
        fs::write(target.join("theirs.bin"), b"theirs").unwrap();
        fs::write(&p, b"old ours").unwrap();
        let old = sha(b"old ours");
        let made = Arc::new(Mutex::new(None));
        let (m, q, t) = (made.clone(), p.clone(), target.clone());
        // After the judgement and before the final re-check, the user puts a junction at the output path.
        let _h = on_before_swap(&p, move || {
            fs::remove_file(&q).unwrap();
            *m.lock().unwrap() = Some(make_junction(&q, &t));
        });
        let r = publish(&p, b"new ours", &claim_recorded(&old), None).unwrap();
        if let Some(Err(e)) = made.lock().unwrap().take() {
            eprintln!("skipped: mklink could not make a junction ({e})");
            return;
        }
        let nw = refused(r);
        assert_eq!((nw.reason, nw.disk_sha256), (NotWrittenReason::Link, None));
        assert!(fs::symlink_metadata(&p).unwrap().is_symlink());
        assert_eq!(fs::read(p.join("theirs.bin")).unwrap(), b"theirs");
        assert!(temps(d.path()).is_empty());
    }

    /// FS-C99: a dangling junction at the destination is the user's link. It is refused as `Link` whatever the claim
    /// or the caller's observation, never taken as absent and never reported as `AppearedDuringExport`. A junction
    /// needs no privilege, so this never skips (FS-C87).
    #[cfg(windows)]
    #[test]
    fn a_dangling_junction_at_the_destination_is_a_link() {
        let d = tempfile::tempdir().unwrap();
        let (p, target) = (d.path().join("a.bin"), d.path().join("target"));
        fs::create_dir(&target).unwrap();
        make_junction(&p, &target).expect("mklink /J");
        fs::remove_dir(&target).unwrap();
        let any = Claim {
            any: true,
            ..Claim::default()
        };
        let none = Claim::default();
        for (claim, first) in [
            (&none, None),
            (&none, Some(Observation::Absent)),
            (&any, None),
        ] {
            let nw = refused(publish(&p, b"ours", claim, first).unwrap());
            assert_eq!((nw.reason, nw.disk_sha256), (NotWrittenReason::Link, None));
        }
        assert!(fs::symlink_metadata(&p).unwrap().is_symlink());
        assert!(temps(d.path()).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn a_symlink_destination_is_never_replaced() {
        let d = tempfile::tempdir().unwrap();
        let (target, link) = (d.path().join("theirs.bin"), d.path().join("a.bin"));
        fs::write(&target, b"old ours").unwrap();
        if let Err(e) = std::os::windows::fs::symlink_file(&target, &link) {
            eprintln!("skipped: this account cannot create a symbolic link ({e})");
            return;
        }
        // Following the link, the bytes match the record.
        let old = sha(b"old ours");
        let nw = refused(publish(&link, b"new ours", &claim_recorded(&old), None).unwrap());
        assert_eq!((nw.reason, nw.disk_sha256), (NotWrittenReason::Link, None));
        assert_eq!(fs::read_link(&link).unwrap(), target);
        assert_eq!(fs::read(&target).unwrap(), b"old ours");
        assert!(temps(d.path()).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn remove_if_puts_a_junction_back() {
        let d = tempfile::tempdir().unwrap();
        let (target, junction) = (d.path().join("target"), d.path().join("a.bin"));
        fs::create_dir(&target).unwrap();
        fs::write(target.join("theirs.bin"), b"x").unwrap();
        if let Err(e) = make_junction(&junction, &target) {
            eprintln!("skipped: mklink could not make a junction ({e})");
            return;
        }
        // An empty read would hash to this.
        assert_eq!(remove_if(&junction, &sha(b"")).unwrap(), Removed::Different);
        assert!(fs::symlink_metadata(&junction).unwrap().is_symlink());
        assert_eq!(fs::read(junction.join("theirs.bin")).unwrap(), b"x");
        // A plain empty folder now opens too (BACKUP_SEMANTICS); it cannot be read as bytes, so it stays.
        let folder = d.path().join("b.bin");
        fs::create_dir(&folder).unwrap();
        let r = remove_if(&folder, &sha(b"")).unwrap();
        assert!(!matches!(r, Removed::Removed), "{r:?}");
        assert!(folder.is_dir());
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
    fn rename_noclobber_refuses_sibling_folders_that_differ_only_in_case() {
        let d = tempfile::tempdir().unwrap();
        let cs = d.path().join("cs");
        fs::create_dir(&cs).unwrap();
        let _ = std::process::Command::new("fsutil")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&cs)
            .arg("enable")
            .output();
        // fsutil can refuse with exit code zero, so the two folders prove the fixture.
        let (upper, lower) = (cs.join("A"), cs.join("a"));
        fs::create_dir(&upper).unwrap();
        if let Err(e) = fs::create_dir(&lower) {
            eprintln!("skipped: this machine cannot make a case-sensitive folder ({e})");
            return;
        }
        let (from, to) = (upper.join("from.bin"), lower.join("to.bin"));
        fs::write(&from, b"from").unwrap();
        let e = rename_noclobber(&from, &to).expect_err("two folders are refused");
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(fs::read(&from).unwrap(), b"from");
        assert!(!to.exists());
    }

    #[test]
    fn rename_noclobber_accepts_one_folder_spelled_in_two_cases() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join("Sub")).unwrap();
        if !d.path().join("SUB").exists() {
            eprintln!("skipped: the temp folder is case-sensitive");
            return;
        }
        let (from, to) = (d.path().join("Sub/from.bin"), d.path().join("SUB/to.bin"));
        fs::write(&from, b"from").unwrap();
        assert!(rename_noclobber(&from, &to).unwrap());
        assert_eq!(fs::read(d.path().join("Sub/to.bin")).unwrap(), b"from");
        assert!(!from.exists());
    }

    /// FS-C28 (amended): the key folds case one character at a time to its single-character uppercase, a conservative
    /// fold that may join more names than a disk does. Catches Unicode lowercasing, which keeps `σ` and `ς` apart and
    /// joins `İ` with `i` + U+0307 (two names on NTFS), and a key that keeps `\` as spelled.
    #[test]
    fn the_path_key_folds_case_conservatively() {
        let key = |s: &str| path_key(Path::new(s));
        assert_eq!(key("/out/\u{3c3}.png"), key("/out/\u{3c2}.png"));
        assert_eq!(key("/out/\u{3c3}.png"), key("/OUT/\u{3a3}.PNG"));
        assert_ne!(key("/out/\u{130}.png"), key("/out/i\u{307}.png"));
        assert_eq!(key("/out/\u{c9}.png"), key("/out/\u{e9}.png"));
        assert_eq!(key("/out/a\\b.png"), key("/out/A/B.png"));
        assert_ne!(key("/out/a.png"), key("/out/b.png"));
        // A character whose uppercase is several characters stays as it is.
        assert_ne!(key("/out/\u{df}.png"), key("/out/ss.png"));
        assert_eq!(fold_key("c:/x/a.json"), fold_key("C:/X/A.JSON"));
    }

    /// Spec C14: identity, never names or bytes: a hard link is the same file, an equal copy is not.
    #[test]
    fn a_hard_link_is_the_same_file() {
        let d = tempfile::tempdir().unwrap();
        let (a, b, c) = (
            d.path().join("a.json"),
            d.path().join("b.json"),
            d.path().join("c.json"),
        );
        fs::write(&a, b"{}").unwrap();
        fs::hard_link(&a, &b).unwrap();
        fs::write(&c, b"{}").unwrap();
        assert!(same_file(&a, &b).unwrap(), "a hard link");
        assert!(!same_file(&a, &c).unwrap(), "a copy with equal bytes");
    }

    /// Spec C14 (review r2 C6): on a case-sensitive folder `A.json` and `a.json` are two files.
    #[cfg(windows)]
    #[test]
    fn two_distinct_files_differing_in_case_are_not_one() {
        let d = tempfile::tempdir().unwrap();
        let cs = d.path().join("cs");
        fs::create_dir(&cs).unwrap();
        let _ = std::process::Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&cs)
            .arg("enable")
            .output();
        let (upper, lower) = (cs.join("A.json"), cs.join("a.json"));
        fs::write(&upper, b"upper").unwrap();
        // fsutil can refuse with exit code zero, so an exclusive create proves the folder holds two files.
        if let Err(e) = File::create_new(&lower).and_then(|mut f| f.write_all(b"lower")) {
            eprintln!("skipped: case-sensitive folders unavailable ({e})");
            return;
        }
        assert!(!same_file(&upper, &lower).unwrap());
        assert_eq!(fs::read(&upper).unwrap(), b"upper");
        assert_eq!(fs::read(&lower).unwrap(), b"lower");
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

    // Windows only: the hook runs directly before the one move call, after every check `rename_noclobber` makes, so a
    // check-then-rename sees no target and replaces `late`. Non-Windows is such a check-then-rename (its shortcut).
    #[cfg(windows)]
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
        assert_eq!(publish_new(&p, b"ours").unwrap(), NewFile::Exists);
        assert_eq!(fs::read(&p).unwrap(), b"late");
        assert!(temps(d.path()).is_empty());

        let fresh = d.path().join("fresh.bin");
        let seen = Arc::new(AtomicUsize::new(0));
        let (s, q) = (seen.clone(), fresh.clone());
        let _h = on_after_publish(&fresh, move || {
            s.store(fs::read(&q).unwrap().len(), Ordering::SeqCst)
        });
        assert_eq!(
            publish_new(&fresh, b"ours").unwrap(),
            NewFile::Created(SourceStamp::of(&fresh))
        );
        assert_eq!(seen.load(Ordering::SeqCst), 4);
    }

    const REPLACED: &str =
        "its temporary file was moved or replaced by another program; nothing was written";

    /// Between the write and the stamp handle's open, another program moves the temp file in `dir` away (to
    /// `ours.moved`) and puts its own file at that name. With `keep_open`, it keeps the substitute open for writing
    /// until the test ends, so the stamp handle, which denies writes, cannot open it.
    fn substitute_the_temp(
        dir: &Path,
        dest: &Path,
        keep_open: bool,
    ) -> (Hook, Arc<Mutex<Vec<File>>>) {
        let (substitute, open) = substitution(dir, keep_open);
        (on_before_reopen(dest, substitute), open)
    }

    /// The substitution [`substitute_the_temp`] makes, for any hook.
    fn substitution(
        dir: &Path,
        keep_open: bool,
    ) -> (impl Fn() + Send + Sync + 'static, Arc<Mutex<Vec<File>>>) {
        let (d, open) = (dir.to_path_buf(), Arc::new(Mutex::new(vec![])));
        let kept = open.clone();
        let substitute = move || {
            let names = temps(&d);
            let [name] = &names[..] else {
                panic!("one temp file: {names:?}")
            };
            fs::rename(d.join(name), d.join("ours.moved")).unwrap();
            fs::write(d.join(name), b"substitute").unwrap();
            if keep_open {
                let f = File::options().write(true).open(d.join(name)).unwrap();
                kept.lock().unwrap().push(f);
            }
        };
        (substitute, open)
    }

    /// The substitute is still at the temp name, neither published nor deleted, and Tessalith's file is where the
    /// other program moved it.
    fn assert_the_substitute_stays(dir: &Path) {
        let names = temps(dir);
        let [name] = &names[..] else {
            panic!("one temp file: {names:?}")
        };
        assert_eq!(fs::read(dir.join(name)).unwrap(), b"substitute");
        assert_eq!(fs::read(dir.join("ours.moved")).unwrap(), b"ours");
    }

    /// Task 2 review r2 I2: a file put at `publish_new`'s temp name before the stamp handle reopens it is refused, so
    /// it is never published with the record of Tessalith's bytes; also when the stamp handle cannot open it and the
    /// name's own id decides.
    #[test]
    fn publish_new_refuses_a_temp_replaced_before_the_reopen() {
        for keep_open in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let p = d.path().join("new.bin");
            let (h, open) = substitute_the_temp(d.path(), &p, keep_open);
            let e = publish_new(&p, b"ours").expect_err("the substitute is refused");
            drop((h, open));
            assert_eq!(e.to_string(), format!("{}: {REPLACED}", p.display()));
            assert!(fs::symlink_metadata(&p).is_err(), "nothing was published");
            assert_the_substitute_stays(d.path());
        }
    }

    /// FS-C7 with review r2 I2: when another program holds Tessalith's own temp file open for writing, the stamp handle
    /// cannot open it, but the name still holds the file written, so `publish_new` publishes it without a stamp.
    #[cfg(windows)]
    #[test]
    fn a_temp_held_open_by_another_program_is_published_without_a_stamp() {
        let d = tempfile::tempdir().unwrap();
        let new = d.path().join("new.bin");
        let open = Arc::new(Mutex::new(vec![]));
        let hold_the_temp = |dest: &Path| {
            let (dir, kept) = (folder_of(dest).to_path_buf(), open.clone());
            on_before_reopen(dest, move || {
                let names = temps(&dir);
                let [name] = &names[..] else {
                    panic!("one temp file: {names:?}")
                };
                let f = File::options().write(true).open(dir.join(name)).unwrap();
                kept.lock().unwrap().push(f);
            })
        };
        let hook = hold_the_temp(&new);
        let created = publish_new(&new, b"ours").map_err(|e| e.to_string());
        drop(hook);
        assert_eq!(open.lock().unwrap().len(), 1, "the hook held the temp file");
        open.lock().unwrap().clear();
        assert_eq!(created, Ok(NewFile::Created(None)));
        assert_eq!(fs::read(&new).unwrap(), b"ours");
        assert!(temps(d.path()).is_empty());
    }

    /// Review r2 Critical: another program moves the staged file away and puts its own at that name, and the lookup of
    /// that name then fails. Nothing is deleted by name on the way out, so the other file stays, and Tessalith's is
    /// where it was moved.
    #[test]
    fn a_substitute_at_the_staged_name_survives_a_failed_lookup() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("new.bin");
        let (substitute, _open) = substitution(d.path(), false);
        let _h = on_before_hold(&p, move || {
            substitute();
            IDS.with(|i| i.set(Ids::Fail));
        });
        let r = with_ids(Ids::Real, || publish(&p, b"ours", &Claim::default(), None));
        let e = r.expect_err("the lookup failed");
        assert!(e.to_string().contains("test: no file id"), "{e}");
        assert!(fs::symlink_metadata(&p).is_err(), "nothing was published");
        assert_the_substitute_stays(d.path());
    }

    /// Without the staged file's id there is no delete that is safe, so it is left in place and the error names it.
    #[test]
    fn a_staged_file_whose_id_cannot_be_read_is_left_and_named() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("new.bin");
        let r = with_ids(Ids::Fail, || publish(&p, b"ours", &Claim::default(), None));
        let text = r.expect_err("no id").to_string();
        let staged = the_one_temp(d.path());
        assert!(text.contains(&staged.display().to_string()), "{text}");
        assert!(fs::symlink_metadata(&p).is_err(), "nothing was published");
    }

    /// The one staged file left in `dir`.
    #[track_caller]
    fn the_one_temp(dir: &Path) -> PathBuf {
        let names = temps(dir);
        let [name] = &names[..] else {
            panic!("one temp file: {names:?}")
        };
        dir.join(name)
    }

    /// Review r2 item 2: a 64-bit fallback id never authorizes a delete, so with fallback ids a refused publish leaves
    /// its staged file in place and names it.
    #[cfg(windows)]
    #[test]
    fn with_fallback_ids_a_refused_publish_leaves_its_staged_file_and_names_it() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        fs::write(&p, b"old ours").unwrap();
        let old = sha(b"old ours");
        let q = p.clone();
        let _h = on_before_swap(&p, move || fs::write(&q, b"edited").unwrap());
        let r = with_ids(Ids::Fallback, || {
            publish(&p, b"new ours", &claim_recorded(&old), None)
        });
        let nw = refused(r.unwrap());
        assert_eq!(nw.reason, NotWrittenReason::ChangedDuringExport);
        let staged = the_one_temp(d.path());
        assert_eq!(fs::read(&staged).unwrap(), b"new ours");
        let text = nw.to_string();
        assert!(text.contains(&staged.display().to_string()), "{text}");
        assert_eq!(fs::read(&p).unwrap(), b"edited");
    }

    /// The same for a publication that fails: the error names the staged file left in place.
    #[cfg(windows)]
    #[test]
    fn with_fallback_ids_a_failed_replace_leaves_its_staged_file_and_names_it() {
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
        let r = with_ids(Ids::Fallback, || {
            publish(&p, b"new ours", &claim_recorded(&old), None)
        });
        set_readonly(false);
        let text = r
            .expect_err("a read-only destination is not replaced")
            .to_string();
        let staged = the_one_temp(d.path());
        assert_eq!(fs::read(&staged).unwrap(), b"new ours");
        assert!(text.contains(&staged.display().to_string()), "{text}");
        assert!(text.starts_with(&p.display().to_string()), "{text}");
        assert_eq!(fs::read(&p).unwrap(), b"old ours");
    }

    /// Review r2 item 2: with fallback ids, two folder spellings are one folder only when they are the same spelling.
    #[cfg(windows)]
    #[test]
    fn with_fallback_ids_one_folder_needs_the_same_spelling() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join("Sub")).unwrap();
        if !d.path().join("SUB").exists() {
            eprintln!("skipped: the temp folder is case-sensitive");
            return;
        }
        let from = d.path().join("Sub/from.bin");
        fs::write(&from, b"from").unwrap();
        let other_case = d.path().join("SUB/to.bin");
        let r = with_ids(Ids::Fallback, || rename_noclobber(&from, &other_case));
        let e = r.expect_err("another spelling is refused");
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(fs::read(&from).unwrap(), b"from");
        let same = d.path().join("Sub/to.bin");
        assert!(with_ids(Ids::Fallback, || rename_noclobber(&from, &same)).unwrap());
        assert_eq!(fs::read(&same).unwrap(), b"from");
    }

    /// Review r2 Important: a program holds the output open for writing, sharing reads, and leaves its bytes as they
    /// are. The write-denying proof cannot open it, so a shared read proves the bytes, and the file is adopted without
    /// a stamp (FS-C7). Bytes it changed are still refused, with the hash seen.
    #[cfg(windows)]
    #[test]
    fn an_idle_writer_with_unchanged_bytes_is_adopted_without_a_stamp() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        fs::write(&p, b"ours").unwrap();
        // std shares reads, writes and deletes.
        let mut writer = File::options().write(true).open(&p).unwrap();
        for supplied in [false, true] {
            let first = supplied.then(|| observe(&p));
            match publish(&p, b"ours", &Claim::default(), first).unwrap() {
                Outcome::Done {
                    kind: Written::Adopted,
                    stamp,
                    ..
                } => assert_eq!(stamp, None, "supplied: {supplied}"),
                other => panic!("supplied: {supplied}: {other:?}"),
            }
        }
        writer.write_all(b"EDIT").unwrap();
        let stale = Some(Observation::Present {
            sha256: sha(b"ours"),
        });
        let nw = refused(publish(&p, b"ours", &Claim::default(), stale).unwrap());
        assert_eq!(
            (nw.reason, nw.disk_sha256),
            (NotWrittenReason::ChangedDuringExport, Some(sha(b"EDIT")))
        );
        drop(writer);
        assert_eq!(fs::read(&p).unwrap(), b"EDIT");
        assert!(temps(d.path()).is_empty());
    }

    /// Review r2 Minor: adopting equal bytes reads and hashes the destination once, with or without a supplied
    /// observation.
    #[test]
    fn adopting_hashes_the_destination_once() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        fs::write(&p, b"ours").unwrap();
        for supplied in [false, true] {
            let first = supplied.then(|| Observation::Present {
                sha256: sha(b"ours"),
            });
            HASHES.with(|n| n.set(0));
            let (kind, _) = done(publish(&p, b"ours", &Claim::default(), first).unwrap());
            assert_eq!(kind, Written::Adopted);
            assert_eq!(HASHES.with(std::cell::Cell::get), 1, "supplied: {supplied}");
        }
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

    /// A reader that gives 8 KiB, then fails; it records whether `dest` existed when it failed.
    struct FailsAfter8K {
        given: usize,
        dest: PathBuf,
        dest_at_failure: Option<bool>,
    }

    impl Read for FailsAfter8K {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.given >= 8 * 1024 {
                self.dest_at_failure = Some(self.dest.exists());
                return Err(io::Error::other("source went away"));
            }
            let n = buf.len().min(8 * 1024 - self.given);
            buf[..n].fill(7);
            self.given += n;
            Ok(n)
        }
    }

    #[test]
    fn publish_stream_hashes_what_it_streamed_and_never_shows_a_partial() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        let mut failing = FailsAfter8K {
            given: 0,
            dest: p.clone(),
            dest_at_failure: None,
        };
        assert!(publish_stream(&p, &mut failing).is_err());
        // Nothing was at the destination while the 8 KiB were streamed, not only after the error.
        assert_eq!(failing.dest_at_failure, Some(false));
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

    #[test]
    fn publish_stream_never_replaces_an_existing_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        fs::write(&p, b"theirs").unwrap();
        assert_eq!(publish_stream(&p, streamed().as_slice()).unwrap(), None);
        assert_eq!(fs::read(&p).unwrap(), b"theirs");

        let late = d.path().join("late.bin");
        let q = late.clone();
        let _h = on_before_swap(&late, move || fs::write(&q, b"late").unwrap());
        assert_eq!(publish_stream(&late, streamed().as_slice()).unwrap(), None);
        assert_eq!(fs::read(&late).unwrap(), b"late");
        assert!(temps(d.path()).is_empty());
    }

    /// The second process of the lock tests (`test_support::LockChild`); a plain run only says so.
    #[test]
    fn lock_child() {
        test_support::run_lock_child()
    }

    #[cfg(windows)]
    const LOCK_CHILD: &str = "publish::tests::lock_child";

    #[cfg(windows)]
    #[test]
    fn a_file_lock_excludes_another_process() {
        use std::time::Duration;
        let d = tempfile::tempdir().unwrap();
        let lock = d.path().join("x.lock");
        let child = test_support::LockChild::spawn(LOCK_CHILD, &lock);
        assert!(FileLock::take(&lock, Duration::ZERO).unwrap().is_none());
        child.release();
        assert!(FileLock::take(&lock, Duration::ZERO).unwrap().is_some());
    }

    #[cfg(windows)]
    #[test]
    fn a_crashed_holder_leaves_a_takeable_lock() {
        use std::time::Duration;
        let d = tempfile::tempdir().unwrap();
        let lock = d.path().join("x.lock");
        test_support::LockChild::spawn(LOCK_CHILD, &lock).crash();
        assert!(FileLock::take(&lock, Duration::ZERO).unwrap().is_some());
        assert!(lock.is_file(), "the lock file is never deleted");
    }

    #[cfg(windows)]
    #[test]
    fn take_creates_the_folder() {
        let d = tempfile::tempdir().unwrap();
        let lock = d.path().join("_sdc").join("x.lock");
        assert!(FileLock::take(&lock, std::time::Duration::ZERO)
            .unwrap()
            .is_some());
        assert!(lock.is_file());
    }
}
