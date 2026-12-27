//! Skyrim SE BSA (version 105) writer. A `Layout` sets the archive flags (folder and file names always; compressed by
//! default and embedded names as chosen) and the file flags; each file is an LZ4 frame behind its original length or
//! stored as it is, and one stored the other way from the default gets bit 30 of its size field. Pack writes
//! `Layout::TEXTURES` (0x107, file flags 0x2, every file LZ4). `Tally` collects the names and sizes and knows the
//! archive's exact length before any byte is written; `write_archive` then lays the file out with folders and files
//! in name-hash order, which is how the game looks them up. Hashes: `bsa_hash`.
use crate::bsa::{
    COMPRESSED_DEFAULT, EMBED_NAMES, INCLUDE_DIR_NAMES, INCLUDE_FILE_NAMES, MAX_ENTRY,
};
use crate::bsa_hash::{file_hash, folder_hash};
use std::collections::BTreeMap;
use std::io::{self, Write};

pub const HEADER_LEN: u64 = 36;
/// The reader refuses more files (`bsa.rs`); pack rolls over to the next archive at this count.
pub const MAX_FILES: usize = 4_000_000;

/// Bit 31 of a file offset marks a secondary archive when ba2 reads it, so every offset stays below 2^31.
const MAX_ARCHIVE_LEN: u64 = 2_147_483_647;
const FOLDER_RECORD: u64 = 24;
const FILE_RECORD: u64 = 16;
/// A file record's size field keeps bit 30 for the compression toggle (`TOGGLE`), so a file's data stays below it.
const MAX_ENTRY_SIZE: u64 = 1 << 30;

/// How an archive stores its files: the default for each file (an LZ4 frame or the file itself), whether each file's
/// data starts with its full path, and the header's file flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub compressed_default: bool,
    pub embed_names: bool,
    pub file_flags: u16,
}

impl Layout {
    /// Pack's layout: archive flags 0x107, file flags 0x2.
    pub const TEXTURES: Layout = Layout {
        compressed_default: true,
        embed_names: true,
        file_flags: 0x2,
    };

    /// 0x3, plus 0x4 when `compressed_default`, plus 0x100 when `embed_names`.
    pub fn archive_flags(&self) -> u32 {
        let mut flags = INCLUDE_DIR_NAMES | INCLUDE_FILE_NAMES;
        if self.compressed_default {
            flags |= COMPRESSED_DEFAULT;
        }
        if self.embed_names {
            flags |= EMBED_NAMES;
        }
        flags
    }
}

/// A file's body as the write callback produces it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Body {
    /// The callback writes `frame_len` bytes: one LZ4 frame that decodes to `orig_len` bytes.
    Lz4 { frame_len: u32, orig_len: u32 },
    /// The callback writes `len` bytes: the file itself.
    Stored { len: u32 },
}

/// One file: its stored name and its body.
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub body: Body,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum NameError {
    #[error("not ASCII")]
    NotAscii,
    #[error("not in a folder")]
    NoFolder,
    #[error("path longer than 255 bytes")]
    TooLong,
    /// A byte below 0x20 or 0x7F; a NUL would split the file-name table.
    #[error("contains a control character")]
    ControlChar,
    /// Names the file already in the archive; for two different folder names with one hash, names that folder.
    #[error("same name hash as {0}")]
    Collision(String),
    /// Names the file that has the stored name.
    #[error("same stored name as {0}")]
    Duplicate(String),
}

/// `(folder, file)` of a stored name, split at its last `\`.
fn split(name: &str) -> Option<(&str, &str)> {
    let i = name.rfind('\\')?;
    let (folder, file) = (&name[..i], &name[i + 1..]);
    (!folder.is_empty() && !file.is_empty()).then_some((folder, file))
}

/// A stored name must be ASCII, sit in a folder, and fit the one-byte lengths of the folder name and the embedded
/// full path (at most 255 bytes).
pub fn check_name(name: &str) -> Result<(), NameError> {
    if !name.is_ascii() {
        return Err(NameError::NotAscii);
    }
    // A NUL would split the file-name table; the other control bytes are never in a game path.
    if name.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(NameError::ControlChar);
    }
    if split(name).is_none() {
        return Err(NameError::NoFolder);
    }
    if name.len() > 255 {
        return Err(NameError::TooLong);
    }
    Ok(())
}

/// Entries grouped as the archive stores them. Folders and files sit in maps keyed by hash, so record order is hash
/// order whatever order entries arrive in.
pub struct Tally {
    layout: Layout,
    /// folder hash -> (folder name, file hash -> index into `entries`)
    folders: BTreeMap<u64, (String, BTreeMap<u64, usize>)>,
    entries: Vec<Entry>,
    /// Sum of folder name length + 1 (the header's folder-names field).
    folder_names: u64,
    /// Sum of file name length + 1 (the header's file-names field).
    file_names: u64,
    /// Sum of each file's data length (`data_len`).
    data: u64,
}

impl Default for Tally {
    /// `Tally::new(Layout::TEXTURES)`.
    fn default() -> Tally {
        Tally::new(Layout::TEXTURES)
    }
}

impl Tally {
    pub fn new(layout: Layout) -> Tally {
        Tally {
            layout,
            folders: BTreeMap::new(),
            entries: Vec::new(),
            folder_names: 0,
            file_names: 0,
            data: 0,
        }
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    /// Sets the header's file flags. They do not change the archive's length, so a slot sets them when it closes.
    pub fn set_file_flags(&mut self, flags: u16) {
        self.layout.file_flags = flags;
    }

    /// The archive length if `e` were added. Checks the name, then refuses a duplicate or a hash collision.
    pub fn len_with(&self, e: &Entry) -> Result<u64, NameError> {
        check_name(&e.name)?;
        let (folder, file) = split(&e.name).ok_or(NameError::NoFolder)?;
        let mut new_folder = true;
        if let Some((known, files)) = self.folders.get(&folder_hash(folder.as_bytes())) {
            if known != folder {
                return Err(NameError::Collision(known.clone()));
            }
            new_folder = false;
            if let Some(&i) = files.get(&file_hash(file.as_bytes())) {
                let other = &self.entries[i].name;
                return Err(if *other == e.name {
                    NameError::Duplicate(other.clone())
                } else {
                    NameError::Collision(other.clone())
                });
            }
        }
        let mut add = FILE_RECORD + file.len() as u64 + 1 + data_len(self.layout, e);
        if new_folder {
            add += FOLDER_RECORD + folder.len() as u64 + 2;
        }
        Ok(self.len() + add)
    }

    pub fn add(&mut self, e: Entry) -> Result<(), NameError> {
        self.len_with(&e)?;
        let (folder, file) = split(&e.name).ok_or(NameError::NoFolder)?;
        let (fh, lh, index) = (
            folder_hash(folder.as_bytes()),
            file_hash(file.as_bytes()),
            self.entries.len(),
        );
        // The folder name is copied only when its folder is new.
        match self.folders.get_mut(&fh) {
            Some((_, files)) => {
                files.insert(lh, index);
            }
            None => {
                self.folders
                    .insert(fh, (folder.to_owned(), BTreeMap::from([(lh, index)])));
                self.folder_names += folder.len() as u64 + 1;
            }
        }
        self.file_names += file.len() as u64 + 1;
        self.data += data_len(self.layout, &e);
        self.entries.push(e);
        Ok(())
    }

    /// Total archive length in bytes.
    pub fn len(&self) -> u64 {
        let f = self.folders.len() as u64;
        // each folder block also holds its name's length byte
        HEADER_LEN
            + FOLDER_RECORD * f
            + self.folder_names
            + f
            + FILE_RECORD * self.entries.len() as u64
            + self.file_names
            + self.data
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn file_count(&self) -> usize {
        self.entries.len()
    }

    /// The entries in the order they were added; `write_archive` passes indices into this slice to its body callback.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }
}

/// Bytes one file adds to the data section: the embedded name (length byte + path) when the layout embeds names, then
/// for an LZ4 body its original length (4 bytes) and the frame, for a stored body the file.
fn data_len(layout: Layout, e: &Entry) -> u64 {
    let name = if layout.embed_names {
        1 + e.name.len() as u64
    } else {
        0
    };
    name + match e.body {
        Body::Lz4 { frame_len, .. } => 4 + u64::from(frame_len),
        Body::Stored { len } => u64::from(len),
    }
}

/// Bit 30 of a size field: this file is stored the other way from the archive's default.
pub(crate) const TOGGLE: u64 = 1 << 30;

/// The size field of `e`'s record: its data length, with `TOGGLE` when its body differs from the layout's default.
fn size_field(layout: Layout, e: &Entry) -> u64 {
    let lz4 = matches!(e.body, Body::Lz4 { .. });
    data_len(layout, e)
        | if lz4 != layout.compressed_default {
            TOGGLE
        } else {
            0
        }
}

/// The decoded length `e` declares.
fn decoded_len(e: &Entry) -> u32 {
    match e.body {
        Body::Lz4 { orig_len, .. } => orig_len,
        Body::Stored { len } => len,
    }
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg.to_owned())
}

/// Header (flags from the tally's layout), folder records, folder blocks, file names, then per entry in record order:
/// the embedded name (bstring) when the layout embeds names, the u32 original length for an LZ4 body, and the bytes
/// `body(i, out)` writes (`i` indexes `tally.entries()`; it must write exactly `frame_len` bytes of LZ4 frame, or
/// `len` bytes of the stored file). Refused before any byte is written: a stored file in a layout that embeds names,
/// and anything past the reader's limits. Returns the bytes written, which equals `tally.len()`.
pub fn write_archive<W: Write>(
    out: &mut W,
    tally: &Tally,
    body: impl FnMut(usize, &mut W) -> io::Result<()>,
) -> io::Result<u64> {
    write_archive_limited(out, tally, MAX_FILES, body)
}

/// `write_archive` with the file-count limit as a parameter, so a test can reach the refusal with a few entries.
fn write_archive_limited<W: Write>(
    out: &mut W,
    tally: &Tally,
    max_files: usize,
    mut body: impl FnMut(usize, &mut W) -> io::Result<()>,
) -> io::Result<u64> {
    let total = tally.len();
    if total > MAX_ARCHIVE_LEN {
        return Err(bad(
            "archive longer than 2147483647 bytes (bit 31 of an offset means a secondary archive)",
        ));
    }
    if tally.entries.len() > max_files {
        return Err(bad(&format!(
            "more than {max_files} files (the reader refuses them)"
        )));
    }
    if tally
        .entries
        .iter()
        .any(|e| decoded_len(e) as usize > MAX_ENTRY)
    {
        return Err(bad(
            "decoded length over 512 MiB (the writer's decoded-length limit for one file)",
        ));
    }
    let layout = tally.layout;
    // No installed archive has one, and NifSkope and BodySlide both misread it (spec D5).
    if layout.embed_names
        && tally
            .entries
            .iter()
            .any(|e| matches!(e.body, Body::Stored { .. }))
    {
        return Err(bad("an embedded name in front of a stored file"));
    }
    if tally
        .entries
        .iter()
        .any(|e| data_len(layout, e) >= MAX_ENTRY_SIZE)
    {
        return Err(bad("file of 1 GiB or more"));
    }
    let nf = tally.folders.len() as u64;
    let nfiles = tally.entries.len() as u64;
    let le32 = |v: u64| (v as u32).to_le_bytes();

    out.write_all(b"BSA\0")?;
    out.write_all(&105u32.to_le_bytes())?;
    out.write_all(&le32(HEADER_LEN))?;
    out.write_all(&layout.archive_flags().to_le_bytes())?;
    out.write_all(&le32(nf))?;
    out.write_all(&le32(nfiles))?;
    out.write_all(&le32(tally.folder_names))?;
    out.write_all(&le32(tally.file_names))?;
    out.write_all(&layout.file_flags.to_le_bytes())?;
    out.write_all(&0u16.to_le_bytes())?;

    // A folder record's offset is its block's position plus the total file-name length (Bethesda's quirk).
    let mut block = HEADER_LEN + FOLDER_RECORD * nf;
    for (hash, (name, files)) in &tally.folders {
        out.write_all(&hash.to_le_bytes())?;
        out.write_all(&le32(files.len() as u64))?;
        out.write_all(&0u32.to_le_bytes())?;
        out.write_all(&(block + tally.file_names).to_le_bytes())?;
        block += name.len() as u64 + 2 + FILE_RECORD * files.len() as u64;
    }

    let mut data_off = block + tally.file_names;
    for (name, files) in tally.folders.values() {
        out.write_all(&[(name.len() + 1) as u8])?;
        out.write_all(name.as_bytes())?;
        out.write_all(&[0])?;
        for (hash, &i) in files {
            let e = &tally.entries[i];
            out.write_all(&hash.to_le_bytes())?;
            out.write_all(&le32(size_field(layout, e)))?;
            out.write_all(&le32(data_off))?;
            data_off += data_len(layout, e);
        }
    }

    for (_, files) in tally.folders.values() {
        for &i in files.values() {
            let (_, file) =
                split(&tally.entries[i].name).ok_or_else(|| bad("name without folder"))?;
            out.write_all(file.as_bytes())?;
            out.write_all(&[0])?;
        }
    }

    for (_, files) in tally.folders.values() {
        for &i in files.values() {
            let e = &tally.entries[i];
            if layout.embed_names {
                out.write_all(&[e.name.len() as u8])?;
                out.write_all(e.name.as_bytes())?;
            }
            if let Body::Lz4 { orig_len, .. } = e.body {
                out.write_all(&orig_len.to_le_bytes())?;
            }
            body(i, out)?;
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tally_of(n: usize) -> Tally {
        let mut t = Tally::default();
        for i in 0..n {
            t.add(Entry {
                name: format!("textures\\many\\file{i}.dds"),
                body: Body::Lz4 {
                    frame_len: 1,
                    orig_len: 1,
                },
            })
            .unwrap();
        }
        assert_eq!(t.file_count(), n);
        t
    }

    /// Writes with the injected limit; returns (result, bytes written, callback calls).
    fn run(t: &Tally, max_files: usize) -> (io::Result<u64>, usize, usize) {
        let mut out = Vec::new();
        let mut calls = 0;
        let r = write_archive_limited(&mut out, t, max_files, |_, w: &mut Vec<u8>| {
            calls += 1;
            w.write_all(&[0])
        });
        (r, out.len(), calls)
    }

    #[test]
    fn the_file_count_limit_is_inclusive() {
        let t = tally_of(5);
        let (r, len, calls) = run(&t, 5);
        assert_eq!(r.unwrap(), t.len(), "5 files at a limit of 5");
        assert_eq!((len as u64, calls), (t.len(), 5));
    }

    #[test]
    fn one_file_over_the_limit_is_refused_before_any_byte() {
        let t = tally_of(6);
        let (r, len, calls) = run(&t, 5);
        let e = r.expect_err("6 files at a limit of 5");
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        assert!(e.to_string().contains("more than 5 files"), "{e}");
        assert_eq!((len, calls), (0, 0), "nothing written, no frame asked for");
    }

    #[test]
    fn a_small_write_through_the_public_entry_succeeds() {
        // `write_archive` writes a two-file tally and reports its length; the limit itself is tested above.
        let t = tally_of(2);
        let mut out = Vec::new();
        let n = write_archive(&mut out, &t, |_, w: &mut Vec<u8>| w.write_all(&[0])).unwrap();
        assert_eq!(n, out.len() as u64);
        assert_eq!(MAX_FILES, 4_000_000);
    }
}
