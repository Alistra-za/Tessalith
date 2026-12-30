//! The pack record `<dest>\_sdc\pack-<name>.json`: which files Pack or Create wrote, by hash (Note IK5, IL6).
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// One accepted version of a file: its SHA-256 (64 lowercase hex digits) and size.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Tuple {
    pub sha256: String,
    pub size: u64,
}

/// Which recipe wrote a file (Note OX).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Writer {
    Pack,
    Create,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct FileEntry {
    pub file: String,
    /// `None`: a version 1 record, or an interrupted run that was replacing the other recipe's file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writer: Option<Writer>,
    /// While a publish is replacing the other recipe's file: who wrote `accepted[0]`, the file being replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Writer>,
    pub accepted: Vec<Tuple>,
    pub pending_removal: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct Record {
    pub version: u64,
    pub name: String,
    pub files: Vec<FileEntry>,
    /// The archive names Create has published, or was about to publish, under this base: ASCII-lowercased, sorted and
    /// never pruned. To the other base names such a file may be Create's (Note OX5).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub created: Vec<String>,
}

impl Record {
    pub fn new(name: &str, files: Vec<FileEntry>, mut created: Vec<String>) -> Record {
        created.iter_mut().for_each(|c| c.make_ascii_lowercase());
        created.sort();
        created.dedup();
        Record {
            version: 2,
            name: name.to_owned(),
            files,
            created,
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
    if !(1..=2).contains(&r.version) {
        return Err(format!("version {} (this Pack writes 2)", r.version));
    }
    if !r.name.eq_ignore_ascii_case(name) {
        return Err(format!("it is the record of {:?}", r.name));
    }
    for (i, c) in r.created.iter().enumerate() {
        if !(owned(&r.name, c) && c.ends_with(".bsa") && *c == c.to_ascii_lowercase()) {
            return Err(format!("{c:?} is not an archive name Create writes"));
        }
        if r.created[..i].contains(c) {
            return Err(format!("{c:?} is listed twice"));
        }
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
    /// Each live peer output that is not a link or folder, by folded name: what its record's spelling resolved to at
    /// the scan, and the record naming it.
    identities: Vec<(String, Identity, String)>,
    dest: PathBuf,
    lookup: Lookup,
    pub unreadable: Vec<String>,
    pub complete: bool,
    /// The folded archive names a readable peer says may be Create's, whatever bytes they hold.
    created: HashSet<String>,
    /// Every entry of the readable peers, and whether `_sdc` could be listed in full.
    entries: Vec<FileEntry>,
    listed: bool,
}

/// How a path's identity is looked up: on the file system, or in tests (`fault-inject`) as another path's.
#[derive(Clone, Default)]
pub(super) struct Lookup {
    /// A lookup at the first path answers as one at the second (`None`: the lookup fails).
    #[cfg(feature = "fault-inject")]
    pub identity_as: Vec<(PathBuf, Option<PathBuf>)>,
}

impl Lookup {
    pub fn identity(&self, path: &Path) -> Identity {
        #[cfg(feature = "fault-inject")]
        if let Some((_, target)) = self.identity_as.iter().find(|(at, _)| at == path) {
            return target.as_deref().map_or(Identity::Unknown, identity);
        }
        identity(path)
    }
}

/// Why a stale output stays live (Note IQ10).
pub(super) enum Kept {
    /// The records (`pack-*.json` names) that list it, by its folded name or by another name of the same file.
    Listed(Vec<String>),
    /// A peer record could not be read, or a name could not be compared.
    Unchecked,
}

impl Kept {
    pub fn reason(&self) -> String {
        match self {
            Kept::Listed(records) => format!("also listed by {}", records.join(", ")),
            Kept::Unchecked => "its ownership could not be checked".into(),
        }
    }
}

impl OtherClaims {
    pub fn records(&self, name: &str) -> &[String] {
        self.by_output
            .get(&name.to_ascii_lowercase())
            .map_or(&[], Vec::as_slice)
    }

    /// Whether a peer that could name `name` could not be read, so `peer_writer` only supposes it is Create's.
    pub fn unchecked(&self, name: &str) -> bool {
        self.unread(name) && !self.created.contains(&name.to_ascii_lowercase())
    }

    fn unread(&self, name: &str) -> bool {
        !self.listed
            || self.unreadable.iter().any(|r| {
                let base = r.to_ascii_lowercase();
                base.strip_prefix("pack-")
                    .and_then(|b| b.strip_suffix(".json"))
                    .is_some_and(|base| owned(base, name))
            })
    }

    /// Who else than `Pack` may have written the archive `name`, as the peers tell it: `Create` when one names it as
    /// Create's, or could but cannot be read; else no writer when one records the bytes on disk without one. `disk` is
    /// asked only when a peer lists the name (Note OX).
    pub fn peer_writer(
        &self,
        name: &str,
        disk: impl FnOnce() -> Option<Tuple>,
    ) -> Option<Option<Writer>> {
        if self.unread(name) || self.created.contains(&name.to_ascii_lowercase()) {
            return Some(Some(Writer::Create));
        }
        let mut listed = self
            .entries
            .iter()
            .filter(|f| f.file.eq_ignore_ascii_case(name))
            .peekable();
        listed.peek()?;
        let Some(disk) = disk() else {
            return Some(Some(Writer::Create));
        };
        listed
            .any(|f| {
                f.accepted.contains(&disk)
                    && f.writer.is_none()
                    && (f.before.is_none() || f.accepted.first() != Some(&disk))
            })
            .then_some(None)
    }

    /// `protect_at` for `name` at the destination path of that spelling.
    pub fn protect(&self, name: &str) -> Option<Kept> {
        self.protect_at(name, &[self.dest.join(name)])
    }

    /// Whether this base's stale `name` stays live: a peer lists it, the scan was incomplete, or one of the entries
    /// found under it (`paths`, the entries a question, hold, move or removal would act on) is the same file as a
    /// peer's output under another spelling, or could not be compared with one.
    pub fn protect_at(&self, name: &str, paths: &[PathBuf]) -> Option<Kept> {
        let mut matched = self.records(name).to_vec();
        let key = name.to_ascii_lowercase();
        let mut others = self
            .identities
            .iter()
            .filter(|(k, ..)| *k != key)
            .peekable();
        let mut ours = Vec::with_capacity(paths.len());
        let mut unchecked = false;
        let looked: &[PathBuf] = if others.peek().is_some() { paths } else { &[] };
        for path in looked {
            match self.lookup.identity(path) {
                Identity::File(id) => ours.push(id),
                Identity::Unknown => unchecked = true,
                // Nothing there to remove, or an entry no peer's regular file can be.
                Identity::Missing | Identity::NotAFile => {}
            }
        }
        for (_, theirs, record) in others.filter(|_| !ours.is_empty()) {
            match theirs {
                Identity::File(id) if ours.contains(id) => matched.push(record.clone()),
                Identity::Unknown => unchecked = true,
                _ => {}
            }
        }
        if !matched.is_empty() {
            matched.sort();
            matched.dedup();
            Some(Kept::Listed(matched))
        } else if unchecked || !self.complete {
            Some(Kept::Unchecked)
        } else {
            None
        }
    }
}

/// The validated peer records beside this base's own in `<dest>\_sdc` (`entries`); each peer output is looked up once
/// in `dest` under its record's spelling.
pub(super) fn other_claims(
    entries: io::Result<impl Iterator<Item = io::Result<PathBuf>>>,
    own: Option<FileId>,
    dest: &Path,
    lookup: Lookup,
) -> OtherClaims {
    let mut claims = OtherClaims {
        by_output: HashMap::new(),
        identities: Vec::new(),
        dest: dest.to_path_buf(),
        lookup,
        unreadable: Vec::new(),
        complete: true,
        created: HashSet::new(),
        entries: Vec::new(),
        listed: true,
    };
    let Ok(entries) = entries else {
        claims.complete = false;
        claims.listed = false;
        return claims;
    };
    for entry in entries {
        let Ok(path) = entry else {
            claims.complete = false;
            claims.listed = false;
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
            let only_created = record.created.iter().filter(|c| record.get(c).is_none());
            for name in record.files.iter().map(|f| &f.file).chain(only_created) {
                let key = name.to_ascii_lowercase();
                // A missing output or a link or folder cannot be another name of a stale regular file.
                let id = claims.lookup.identity(&dest.join(name));
                if matches!(id, Identity::File(_) | Identity::Unknown) {
                    claims.identities.push((key.clone(), id, file.to_string()));
                }
                claims
                    .by_output
                    .entry(key)
                    .or_default()
                    .push(file.to_string());
            }
            for f in record.files {
                if [f.writer, f.before].contains(&Some(Writer::Create)) {
                    claims.created.insert(f.file.to_ascii_lowercase());
                }
                claims.entries.push(f);
            }
            claims.created.extend(record.created);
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

/// Windows calls an AF_UNIX socket a file, but no open follows it. `m` is the entry's own metadata.
#[cfg(windows)]
pub(crate) fn is_socket(path: &Path, m: &std::fs::Metadata) -> bool {
    const IO_REPARSE_TAG_AF_UNIX: u32 = 0x8000_0023;
    super::is_link(m)
        && open_no_follow(path)
            .and_then(|f| attribute_tag(&f))
            .is_ok_and(|t| t.ReparseTag == IO_REPARSE_TAG_AF_UNIX)
}

#[cfg(not(windows))]
pub(crate) fn is_socket(_: &Path, _: &std::fs::Metadata) -> bool {
    false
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

/// What a name resolves to, looked at without following a link. Two names of one regular file (a Windows short name,
/// a hard link) give one `File` id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Identity {
    Missing,
    NotAFile,
    File(FileId),
    /// The entry is there but could not be identified.
    Unknown,
}

pub(super) fn identity(path: &Path) -> Identity {
    match open_entry(path) {
        Ok(Opened::Nothing) => Identity::Missing,
        Ok(Opened::LinkOrFolder) => Identity::NotAFile,
        Ok(Opened::File(f, _)) => file_id(&f).map_or(Identity::Unknown, Identity::File),
        Err(_) => Identity::Unknown,
    }
}

/// What is at one of Create's output names (Note IL6), from one handle: its kind, and for a regular file its hash,
/// read through that same handle.
pub(crate) enum Look {
    Nothing,
    File(Tuple),
    LinkOrFolder,
}

/// `hash_file` without following a link: the kind and hash come from one handle opened on the entry.
pub(crate) fn look_and_hash(path: &Path) -> io::Result<Look> {
    Ok(match open_entry(path)? {
        Opened::Nothing => Look::Nothing,
        Opened::LinkOrFolder => Look::LinkOrFolder,
        Opened::File(f, _) => Look::File(hash_read(&f)?),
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

    /// The three answers of `recorded_files`: none, the names, and why Pack will refuse.
    #[test]
    fn recorded_files_tells_no_record_from_one_pack_refuses() {
        use crate::pack::{recorded_files, PackError};
        let d = tempfile::tempdir().unwrap();
        assert!(matches!(recorded_files(d.path(), "X"), Ok(None)));
        let sdc = d.path().join("_sdc");
        std::fs::create_dir(&sdc).unwrap();
        let entry = FileEntry {
            file: "X - Textures.bsa".into(),
            writer: None,
            before: None,
            accepted: vec![Tuple {
                sha256: "a".repeat(64),
                size: 1,
            }],
            pending_removal: false,
        };
        let path = sdc.join("pack-x.json");
        std::fs::write(&path, Record::new("X", vec![entry], Vec::new()).to_bytes()).unwrap();
        let names = recorded_files(d.path(), "X").unwrap().unwrap();
        assert_eq!(names[0].file, "X - Textures.bsa");
        assert_eq!(names.len(), 1);
        let refused = || match recorded_files(d.path(), "X") {
            Err(e @ (PackError::BadRecord(..) | PackError::Io { .. })) => e.to_string(),
            other => panic!("{other:?}"),
        };
        std::fs::write(&path, Record::new("X1", vec![], Vec::new()).to_bytes()).unwrap();
        assert!(refused().contains("it is the record of"));
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(refused().contains("it is a folder"));
    }

    /// L203: a peer that lists another name of the same file is named beside the one that lists this name, and is
    /// named when the peer scan is incomplete.
    #[test]
    #[cfg(windows)]
    fn every_peer_that_owns_a_file_is_named() {
        let d = tempfile::tempdir().unwrap();
        let (ours, alias) = (d.path().join("X.bsa"), d.path().join("Y.bsa"));
        std::fs::write(&ours, b"x").unwrap();
        std::fs::hard_link(&ours, &alias).unwrap();
        let lookup = Lookup {
            #[cfg(feature = "fault-inject")]
            identity_as: Vec::new(),
        };
        let mut claims = OtherClaims {
            by_output: HashMap::new(),
            identities: vec![(
                "y.bsa".into(),
                lookup.identity(&alias),
                "pack-y.json".into(),
            )],
            dest: d.path().to_path_buf(),
            lookup,
            unreadable: Vec::new(),
            complete: false,
            created: Default::default(),
            entries: Vec::new(),
            listed: true,
        };
        let named = |c: &OtherClaims| c.protect("X.bsa").map(|k| k.reason());
        assert_eq!(
            named(&claims).as_deref(),
            Some("also listed by pack-y.json")
        );
        claims.complete = true;
        claims
            .by_output
            .insert("x.bsa".into(), vec!["pack-z.json".into()]);
        assert_eq!(
            named(&claims).as_deref(),
            Some("also listed by pack-y.json, pack-z.json")
        );
    }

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
