//! The pack record `<dest>\_sdc\pack-<name>.json`: which files Pack wrote, by hash (Note IK5).
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io;
use std::path::Path;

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
