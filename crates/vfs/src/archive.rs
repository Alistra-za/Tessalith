//! An SSE BSA opened for listing and extraction: stored names, flags and per-file sizes (Note IL1). The names and
//! file flags come from `bsa::open_with_raw`, so `Bsa::open` (every mod scan) keeps its cost.
use crate::bsa::{open_with_raw, Bsa, BsaEntry, EMBED_NAMES};
use crate::VfsError;
use nif::text::lossy;
use sha2::{Digest, Sha256};
use std::path::Path;

mod extract;
mod rules;
pub use crate::pack::Progress;
pub use crate::pack::{
    create, survey, CreateError, CreateOptions, CreateReport, Fate, ForeignFile, ForeignWhy,
    OldFile, OldState, Survey,
};
pub use extract::*;
pub use rules::*;

pub struct Archive {
    bsa: Bsa,
    folders: Vec<String>,
    items: Vec<Item>,
    file_flags: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// Index into `Archive::folders`.
    pub folder: u32,
    /// The stored file name, Windows-1252 decoded, case as stored.
    pub name: String,
    /// The archive default XOR bit 30 of this file's size field.
    pub compressed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sizes {
    /// The payload as it sits in the archive: no embedded name, no LZ4 length prefix.
    pub stored: u64,
    pub decoded: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    pub version: u32,
    pub archive_flags: u32,
    pub file_flags: u16,
    pub folders: usize,
    pub files: usize,
    pub len: u64,
}

/// The embedded name (length byte and up to 255 bytes) and the 4-byte decoded length.
const MAX_PREFIX: usize = 1 + 255 + 4;

impl Archive {
    /// Refuses exactly what `Bsa::open` refuses, with the same errors.
    pub fn open(path: &Path) -> Result<Archive, VfsError> {
        let (bsa, raw) = open_with_raw(path)?;
        let folders = raw.folders.iter().map(|f| lossy(f)).collect();
        let items = bsa
            .entries
            .iter()
            .zip(raw.folder_of.iter().zip(&raw.names))
            .map(|(e, (&folder, name))| Item {
                folder,
                name: lossy(name),
                compressed: e.compressed,
            })
            .collect();
        Ok(Archive {
            bsa,
            folders,
            items,
            file_flags: raw.file_flags,
        })
    }

    pub fn path(&self) -> &Path {
        &self.bsa.path
    }

    pub fn facts(&self) -> Facts {
        Facts {
            version: self.bsa.version,
            archive_flags: self.bsa.flags,
            file_flags: self.file_flags,
            folders: self.folders.len(),
            files: self.items.len(),
            len: self.bsa.file_len(),
        }
    }

    /// Stored folder names, decoded, case and `\` as stored; one per folder record.
    pub fn folders(&self) -> &[String] {
        &self.folders
    }

    /// Record order: index i is entry i of the inner `Bsa`.
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// `<folder>\<name>` as stored. Panics when `i` is past the end, as a slice index does.
    pub fn stored_name(&self, i: usize) -> String {
        let it = &self.items[i];
        format!("{}\\{}", self.folders[it.folder as usize], it.name)
    }

    /// Stored and decoded size from at most one read of `MAX_PREFIX` bytes through the kept handle; a stored file in
    /// an archive without embedded names needs none. Decodes nothing.
    pub fn sizes(&self, i: usize) -> Result<Sizes, VfsError> {
        let e = self.entry(i)?;
        let size = e.size as usize;
        if e.offset as u64 + size as u64 > self.bsa.file_len() {
            return Err(VfsError::Corrupt(format!(
                "{}: data past end of file",
                e.norm
            )));
        }
        let embed = self.bsa.flags & EMBED_NAMES != 0;
        let want = match (embed, e.compressed) {
            (false, false) => {
                return Ok(Sizes {
                    stored: size as u64,
                    decoded: size as u64,
                });
            }
            (true, false) => 1,
            (false, true) => 4,
            (true, true) => MAX_PREFIX,
        };
        let mut buf = [0u8; MAX_PREFIX];
        let head = &mut buf[..want.min(size)];
        self.bsa.read_at(head, e.offset as u64)?;
        let short = || VfsError::Corrupt(format!("{}: size field shorter than its prefix", e.norm));
        let name = if embed {
            1 + *head.first().ok_or_else(short)? as usize
        } else {
            0
        };
        if !e.compressed {
            return match size.checked_sub(name) {
                Some(n) => Ok(Sizes {
                    stored: n as u64,
                    decoded: n as u64,
                }),
                None => Err(short()),
            };
        }
        let orig = head.get(name..name + 4).ok_or_else(short)?;
        Ok(Sizes {
            stored: (size - name - 4) as u64,
            decoded: u32::from_le_bytes(orig.try_into().unwrap()) as u64,
        })
    }

    /// The decoded bytes, as `Bsa::read`.
    pub fn read(&self, i: usize) -> Result<Vec<u8>, VfsError> {
        self.bsa.read(self.entry(i)?)
    }

    /// Lower-case hex SHA-256 of the decoded bytes.
    pub fn sha256(&self, i: usize) -> Result<String, VfsError> {
        Ok(hex::encode(Sha256::digest(self.read(i)?)))
    }

    fn entry(&self, i: usize) -> Result<&BsaEntry, VfsError> {
        self.bsa.entries.get(i).ok_or_else(|| {
            VfsError::Corrupt(format!(
                "no entry {i}: the archive has {}",
                self.bsa.entries.len()
            ))
        })
    }
}

const ARCHIVE_FLAGS: [(u32, &str); 4] = [
    (0x1, "folder names"),
    (0x2, "file names"),
    (0x4, "compressed"),
    (0x100, "embedded names"),
];
const FILE_FLAGS: [(u32, &str); 9] = [
    (0x1, "meshes"),
    (0x2, "textures"),
    (0x4, "menus"),
    (0x8, "sounds"),
    (0x10, "voices"),
    (0x20, "shaders"),
    (0x40, "trees"),
    (0x80, "fonts"),
    (0x100, "misc"),
];

/// Each set bit, lowest first: its name, or its own hex value (`0x20`) when it has none.
fn names(flags: u32, known: &[(u32, &str)]) -> Vec<String> {
    (0..32)
        .map(|b| 1u32 << b)
        .filter(|bit| flags & bit != 0)
        .map(|bit| match known.iter().find(|(k, _)| *k == bit) {
            Some((_, name)) => (*name).to_string(),
            None => format!("{bit:#X}"),
        })
        .collect()
}

/// `0x7 (folder names, file names, compressed)`; `0x0` alone when no bit is set. Hex digits upper case.
fn text(flags: u32, names: Vec<String>) -> String {
    if names.is_empty() {
        format!("{flags:#X}")
    } else {
        format!("{flags:#X} ({})", names.join(", "))
    }
}

/// What each set archive flag says, lowest bit first (owner, 2026-12-01). 0x1 "folder names", 0x2 "file names",
/// 0x4 "compressed", 0x100 "embedded names"; any other set bit is its own hex value ("0x20"). Empty for 0.
pub fn archive_flag_names(flags: u32) -> Vec<String> {
    names(flags, &ARCHIVE_FLAGS)
}

/// What each set file flag says, lowest bit first: 0x1 "meshes", 0x2 "textures", 0x4 "menus", 0x8 "sounds",
/// 0x10 "voices", 0x20 "shaders", 0x40 "trees", 0x80 "fonts", 0x100 "misc"; any other set bit is its own hex value.
pub fn file_flag_names(flags: u16) -> Vec<String> {
    names(flags as u32, &FILE_FLAGS)
}

/// The one wording the GUI and the CLI print for archive flags: `0x7 (folder names, file names, compressed)`, or
/// `0x0` alone.
pub fn archive_flags_text(flags: u32) -> String {
    text(flags, archive_flag_names(flags))
}

/// The one wording the GUI and the CLI print for file flags: `0x18 (sounds, voices)`, or `0x0` alone.
pub fn file_flags_text(flags: u16) -> String {
    text(flags as u32, file_flag_names(flags))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_flag_names_lowest_bit_first() {
        assert_eq!(archive_flag_names(0), Vec::<String>::new());
        // 0x187: the unknown 0x80 sits below the known 0x100, so the order is by bit, not known names first.
        assert_eq!(
            archive_flag_names(0x187),
            [
                "folder names",
                "file names",
                "compressed",
                "0x80",
                "embedded names"
            ]
        );
        assert_eq!(archive_flag_names(0x8000_0010), ["0x10", "0x80000000"]);
    }

    #[test]
    fn file_flag_names_lowest_bit_first() {
        assert_eq!(file_flag_names(0), Vec::<String>::new());
        assert_eq!(
            file_flag_names(0x1FF),
            [
                "meshes", "textures", "menus", "sounds", "voices", "shaders", "trees", "fonts",
                "misc"
            ]
        );
        assert_eq!(file_flag_names(0x8202), ["textures", "0x200", "0x8000"]);
    }

    #[test]
    fn archive_flags_text_is_value_then_names() {
        assert_eq!(archive_flags_text(0), "0x0");
        assert_eq!(
            archive_flags_text(0x7),
            "0x7 (folder names, file names, compressed)"
        );
        // hex digits upper case, as the census and the plan write 0x1FF
        assert_eq!(
            archive_flags_text(0x1AB),
            "0x1AB (folder names, file names, 0x8, 0x20, 0x80, embedded names)"
        );
    }

    #[test]
    fn file_flags_text_is_value_then_names() {
        assert_eq!(file_flags_text(0), "0x0");
        assert_eq!(file_flags_text(0x18), "0x18 (sounds, voices)");
        assert_eq!(file_flags_text(0x40A), "0x40A (textures, sounds, 0x400)");
    }
}
