//! The pack record `<dest>\_sdc\pack-<name>.json`: which files Pack or Create wrote, by hash (Note IK5, IL6).
use crate::archive::Seen;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// One accepted version of a file: its SHA-256 (64 lowercase hex digits) and size.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Tuple {
    pub sha256: String,
    pub size: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct FileEntry {
    pub file: String,
    pub accepted: Vec<Tuple>,
    pub pending_removal: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct Record {
    pub version: u64,
    pub name: String,
    pub files: Vec<FileEntry>,
}

impl Record {
    pub fn new(name: &str, files: Vec<FileEntry>) -> Record {
        Record {
            version: 1,
            name: name.to_owned(),
            files,
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = serde_json::to_vec_pretty(self).expect("a record always serialises");
        b.push(b'\n');
        b
    }

    /// The entry for `file`, compared ASCII case-insensitively.
    pub fn get(&self, file: &str) -> Option<&FileEntry> {
        self.files
            .iter()
            .find(|f| f.file.eq_ignore_ascii_case(file))
    }
}

/// Parses and checks a record for the pack named `name` (Note IK5); the error says what is wrong.
pub(crate) fn validate(bytes: &[u8], name: &str) -> Result<Record, String> {
    let r: Record = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if r.version != 1 {
        return Err(format!("version {} (this Pack writes 1)", r.version));
    }
    if !r.name.eq_ignore_ascii_case(name) {
        return Err(format!("it is the record of {:?}", r.name));
    }
    for (i, f) in r.files.iter().enumerate() {
        if !owned(&r.name, &f.file) {
            return Err(format!("{:?} is not a name Pack writes", f.file));
        }
        if r.files[..i]
            .iter()
            .any(|g| g.file.eq_ignore_ascii_case(&f.file))
        {
            return Err(format!("{:?} is listed twice", f.file));
        }
        if !(1..=2).contains(&f.accepted.len()) {
            return Err(format!(
                "{:?} has {} accepted versions",
                f.file,
                f.accepted.len()
            ));
        }
        if f.accepted.len() == 2 && f.accepted[0] == f.accepted[1] {
            return Err(format!("{:?} lists one version twice", f.file));
        }
        if let Some(t) = f.accepted.iter().find(|t| !is_sha256(&t.sha256)) {
            return Err(format!("{:?} is not a SHA-256 in lowercase hex", t.sha256));
        }
    }
    Ok(r)
}

/// Claims from validated peers, including the information needed to keep stale outputs on uncertainty.
pub(super) struct OtherClaims {
    pub by_output: HashMap<String, Vec<String>>,
    pub unreadable: Vec<String>,
    pub complete: bool,
}

impl OtherClaims {
    pub fn records(&self, name: &str) -> &[String] {
        self.by_output
            .get(&name.to_ascii_lowercase())
            .map_or(&[], Vec::as_slice)
    }

    pub fn protect(&self, name: &str) -> bool {
        !self.complete || !self.records(name).is_empty()
    }
}

pub(super) fn other_claims(
    entries: io::Result<impl Iterator<Item = io::Result<PathBuf>>>,
    own: Option<FileId>,
) -> OtherClaims {
    let mut claims = OtherClaims {
        by_output: HashMap::new(),
        unreadable: Vec::new(),
        complete: true,
    };
    let Ok(entries) = entries else {
        claims.complete = false;
        return claims;
    };
    for entry in entries {
        let Ok(path) = entry else {
            claims.complete = false;
            continue;
        };
        let Some(file) = path.file_name() else {
            continue;
        };
        let file = file.to_string_lossy();
        let folded = file.to_ascii_lowercase();
        let Some(name) = folded
            .strip_prefix("pack-")
            .and_then(|n| n.strip_suffix(".json"))
        else {
            continue;
        };
        let mut bytes = Vec::new();
        let record = match open_entry(&path) {
            Ok(Opened::Nothing) => continue,
            Ok(Opened::File(mut f, _)) => {
                // A case variant can be either the same file or a separate record on Windows.
                if own.is_some_and(|own| file_id(&f).ok() == Some(own)) {
                    continue;
                }
                f.read_to_end(&mut bytes)
                    .ok()
                    .and_then(|_| validate(&bytes, name).ok())
            }
            _ => None,
        };
        if let Some(record) = record {
            for f in record.files {
                claims
                    .by_output
                    .entry(f.file.to_ascii_lowercase())
                    .or_default()
                    .push(file.to_string());
            }
        } else {
            claims.complete = false;
            claims.unreadable.push(file.into_owned());
        }
    }
    claims.unreadable.sort();
    for records in claims.by_output.values_mut() {
        records.sort();
    }
    claims
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether `file` is a name Pack could write for the pack `name`: a slot archive or plugin for any k, compared ASCII
/// case-insensitively (Note IK2).
pub(crate) fn owned(name: &str, file: &str) -> bool {
    let f = file.as_bytes();
    let n = name.as_bytes();
    if f.len() < n.len() || !f[..n.len()].eq_ignore_ascii_case(n) {
        return false;
    }
    let rest = &file[n.len()..];
    let lower = rest.to_ascii_lowercase();
    let k = [" - textures.bsa", ".bsa", ".esp"]
        .iter()
        .find_map(|s| lower.strip_suffix(s));
    match k {
        Some("") => true,
        Some(k) => k.bytes().all(|b| b.is_ascii_digit()) && !k.starts_with('0'),
        None => false,
    }
}

/// The streamed SHA-256 and size of the file at `path`; `None` when there is no file there.
pub(crate) fn hash_file(path: &Path) -> io::Result<Option<Tuple>> {
    let f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    hash_read(&f).map(Some)
}

/// What is at a path, looked at without following a link.
pub(crate) enum Opened {
    Nothing,
    /// A regular file, opened for reading, with the metadata of that handle.
    File(std::fs::File, std::fs::Metadata),
    LinkOrFolder,
}

/// Opens the entry at `path` itself for reading (a link is opened, not its target) and takes its kind from that
/// handle. Errors other than "not found" are returned, never read as nothing there.
pub(crate) fn open_entry(path: &Path) -> io::Result<Opened> {
    open_regular_entry(path, false)
}

/// Opens an input file. Windows may reopen a non-name-surrogate reparse point to read its data.
pub(crate) fn open_input(path: &Path) -> io::Result<Opened> {
    open_regular_entry(path, true)
}

fn open_regular_entry(path: &Path, _input: bool) -> io::Result<Opened> {
    #[cfg(not(windows))]
    match std::fs::symlink_metadata(path) {
        Ok(m) if super::is_link(&m) || !m.is_file() => return Ok(Opened::LinkOrFolder),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Opened::Nothing),
        Err(e) => return Err(e),
    }
    let f = match open_no_follow(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Opened::Nothing),
        Err(e) => return Err(e),
    };
    let m = f.metadata()?;
    if super::is_link(&m) || !m.is_file() {
        #[cfg(windows)]
        if _input && !m.is_dir() && !input_reparse_is_link(&attribute_tag(&f)?) {
            let read = std::fs::File::open(path)?;
            let meta = read.metadata()?;
            if meta.is_file() && file_id(&f)? == file_id(&read)? {
                return Ok(Opened::File(read, meta));
            }
        }
        return Ok(Opened::LinkOrFolder);
    }
    Ok(Opened::File(f, m))
}

#[cfg(windows)]
fn attribute_tag(
    file: &std::fs::File,
) -> io::Result<windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_TAG_INFO> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileAttributeTagInfo, GetFileInformationByHandleEx, FILE_ATTRIBUTE_TAG_INFO,
    };
    let mut tag = FILE_ATTRIBUTE_TAG_INFO::default();
    // SAFETY: the handle stays open and tag is writable storage of the size FileAttributeTagInfo requires.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileAttributeTagInfo,
            std::ptr::from_mut(&mut tag).cast(),
            std::mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(tag)
}

#[cfg(windows)]
fn input_reparse_is_link(
    info: &windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_TAG_INFO,
) -> bool {
    // IsReparseTagNameSurrogate: the entry names another file or directory.
    info.ReparseTag & 0x2000_0000 != 0
}

#[cfg(windows)]
pub(super) type FileId = (u32, u32, u32);

#[cfg(not(windows))]
pub(super) type FileId = (u64, u64);

#[cfg(not(windows))]
pub(super) fn file_id(file: &std::fs::File) -> io::Result<FileId> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata()?;
    Ok((metadata.dev(), metadata.ino()))
}

#[cfg(windows)]
pub(super) fn file_id(file: &std::fs::File) -> io::Result<FileId> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle stays open and info is writable for the call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

/// What is at one of Create's output names (Note IL6), from one handle: its kind, and for a regular file what it is
/// and its hash, read through that same handle.
pub(crate) enum Look {
    Nothing,
    File(Seen, Tuple),
    LinkOrFolder,
}

/// `hash_file` without following a link: the kind, `Seen` and hash all come from one handle opened on the entry.
pub(crate) fn look_and_hash(path: &Path) -> io::Result<Look> {
    Ok(match open_entry(path)? {
        Opened::Nothing => Look::Nothing,
        Opened::LinkOrFolder => Look::LinkOrFolder,
        Opened::File(f, m) => {
            let seen = Seen {
                len: m.len(),
                modified: m.modified().ok(),
            };
            Look::File(seen, hash_read(&f)?)
        }
    })
}

/// Read access to the entry itself: `FILE_FLAG_OPEN_REPARSE_POINT` opens a link, not its target, and
/// `FILE_FLAG_BACKUP_SEMANTICS` lets a folder or junction open so it can be told apart.
#[cfg(windows)]
pub(crate) fn open_no_follow(p: &Path) -> io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(p)
}

/// shortcut: elsewhere the entry is looked at first and then opened by name, which follows a link swapped in
/// between; upgrade to `O_NOFOLLOW` if extract or Create is used outside Windows.
#[cfg(not(windows))]
pub(crate) fn open_no_follow(p: &Path) -> io::Result<std::fs::File> {
    std::fs::File::open(p)
}

/// The streamed SHA-256 and size of what `r` reads.
pub(crate) fn hash_read(r: impl io::Read) -> io::Result<Tuple> {
    let mut h = Sha256::new();
    let size = io::copy(&mut io::BufReader::with_capacity(1 << 20, r), &mut h)?;
    Ok(Tuple {
        sha256: hex::encode(h.finalize()),
        size,
    })
}

pub(crate) fn tuple_of(bytes: &[u8]) -> Tuple {
    Tuple {
        sha256: hex::encode(Sha256::digest(bytes)),
        size: bytes.len() as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn only_name_surrogate_reparse_tags_are_input_links() {
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO,
        };
        for (tag, is_link) in [
            (0xA000_000C, true),  // Symlink
            (0xA000_0003, true),  // Mount point
            (0x9000_601A, false), // Cloud
            (0x8000_0013, false), // Dedup
        ] {
            let info = FILE_ATTRIBUTE_TAG_INFO {
                FileAttributes: FILE_ATTRIBUTE_REPARSE_POINT,
                ReparseTag: tag,
            };
            assert_eq!(input_reparse_is_link(&info), is_link, "tag {tag:#010x}");
        }
    }

    #[test]
    fn owned_names() {
        for f in [
            "X - Textures.bsa",
            "x - textures.BSA",
            "X.bsa",
            "X.esp",
            "X1 - Textures.bsa",
            "X12.bsa",
            "X3.esp",
        ] {
            assert!(owned("X", f), "{f}");
        }
        for f in [
            "X0.bsa",
            "X01.esp",
            "X.esm",
            "Y.bsa",
            "X1 - Meshes.bsa",
            "X-1.bsa",
            r"..\other.txt",
            "X .bsa",
            "",
        ] {
            assert!(!owned("X", f), "{f}");
        }
    }
}
