//! Skyrim SE BSA (version 105, LZ4 frame). Reads the folder/file records and the name table on open;
//! entry bytes on demand. Layout: header 36 B, folder records 24 B (v105), per-folder bzstring name + 16 B file
//! records, NUL-separated file names, data (optional embedded bstring full path; compressed = u32 size + LZ4 frame).
use crate::bsa_write::{MAX_FILES, TOGGLE};
use crate::VfsError;
use nif::path::canon_mesh;
use nif::text::lossy;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};

pub(crate) const INCLUDE_DIR_NAMES: u32 = 0x1;
pub(crate) const INCLUDE_FILE_NAMES: u32 = 0x2;
pub(crate) const COMPRESSED_DEFAULT: u32 = 0x4;
pub(crate) const EMBED_NAMES: u32 = 0x100;
pub(crate) const MAX_ENTRY: usize = 512 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct BsaEntry {
    pub norm: String,
    pub offset: u32,
    pub size: u32,
    pub compressed: bool,
}

pub struct Bsa {
    pub path: PathBuf,
    // Opened once (audit 2026-10-15 item 18); positional reads need no lock and no shared cursor.
    file: std::fs::File,
    len: u64,
    pub version: u32,
    pub flags: u32,
    pub entries: Vec<BsaEntry>,
}

/// Positional read: independent of the handle cursor, so `&Bsa` is shareable across threads.
#[cfg(windows)]
fn read_exact_at(f: &std::fs::File, mut buf: &mut [u8], mut off: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        match f.seek_read(buf, off)? {
            0 => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            n => {
                buf = &mut buf[n..];
                off += n as u64;
            }
        }
    }
    Ok(())
}
#[cfg(unix)]
fn read_exact_at(f: &std::fs::File, buf: &mut [u8], off: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(f, buf, off)
}

/// A parse read: a file that ends early is damaged, any other failure is an I/O error.
fn fill(f: &mut impl Read, b: &mut [u8]) -> Result<(), VfsError> {
    f.read_exact(b).map_err(|e| match e.kind() {
        std::io::ErrorKind::UnexpectedEof => {
            VfsError::Corrupt("file ends inside its header or tables".into())
        }
        _ => e.into(),
    })
}
fn rd<const N: usize>(f: &mut impl Read) -> Result<[u8; N], VfsError> {
    let mut b = [0u8; N];
    fill(f, &mut b)?;
    Ok(b)
}
fn u32le(f: &mut impl Read) -> Result<u32, VfsError> {
    Ok(u32::from_le_bytes(rd::<4>(f)?))
}

/// What `Bsa::open` parses but does not keep.
pub(crate) struct Raw {
    pub file_flags: u16,
    /// Stored folder names, trailing NUL stripped, folder record order.
    pub folders: Vec<Vec<u8>>,
    /// Per entry, the index of its folder in `folders`.
    pub folder_of: Vec<u32>,
    /// Stored file names, record order.
    pub names: Vec<Vec<u8>>,
}

/// `Bsa::open` plus what it drops: the file flags and the stored name bytes (Note IL1).
pub(crate) fn open_with_raw(path: &Path) -> Result<(Bsa, Raw), VfsError> {
    let mut raw = Raw {
        file_flags: 0,
        folders: Vec::new(),
        folder_of: Vec::new(),
        names: Vec::new(),
    };
    let bsa = Bsa::parse(path, Some(&mut raw))?;
    Ok((bsa, raw))
}

impl Bsa {
    pub fn open(path: &Path) -> Result<Bsa, VfsError> {
        Self::parse(path, None)
    }

    /// The file's length when it was opened.
    pub(crate) fn file_len(&self) -> u64 {
        self.len
    }

    /// A positional read through the handle `open` kept.
    /// The handle `open` kept: it names the archive however it was reached (a link, a relative path).
    pub(crate) fn file(&self) -> &std::fs::File {
        &self.file
    }

    pub(crate) fn read_at(&self, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
        read_exact_at(&self.file, buf, offset)
    }

    /// The one parse behind `open` and `open_with_raw`; with `raw` as `None` it keeps nothing more than `Bsa`.
    fn parse(path: &Path, mut raw: Option<&mut Raw>) -> Result<Bsa, VfsError> {
        let file = std::fs::File::open(path)?;
        let file_total = file.metadata()?.len();
        let mut f = std::io::BufReader::new(file);
        let magic = rd::<4>(&mut f).map_err(|e| match e {
            VfsError::Corrupt(_) => VfsError::NotBsa,
            e => e,
        })?;
        if &magic != b"BSA\0" {
            return Err(VfsError::NotBsa);
        }
        let version = u32le(&mut f)?;
        if version != 105 {
            return Err(VfsError::UnsupportedBsaVersion(version));
        }
        let folder_off = u32le(&mut f)?;
        let flags = u32le(&mut f)?;
        let nfolders = u32le(&mut f)? as usize;
        let nfiles = u32le(&mut f)? as usize;
        let _folder_len = u32le(&mut f)?;
        let file_len = u32le(&mut f)? as usize;
        let file_flags = rd::<4>(&mut f)?; // file flags + padding
        if let Some(r) = raw.as_deref_mut() {
            r.file_flags = u16::from_le_bytes([file_flags[0], file_flags[1]]);
        }
        if folder_off != 36
            || flags & (INCLUDE_DIR_NAMES | INCLUDE_FILE_NAMES)
                != (INCLUDE_DIR_NAMES | INCLUDE_FILE_NAMES)
        {
            return Err(VfsError::Corrupt(
                "archive without directory or file names".into(),
            ));
        }
        if nfiles > MAX_FILES || nfolders > nfiles.max(1) * 2 {
            return Err(VfsError::Corrupt("implausible counts".into()));
        }
        let mut counts = Vec::with_capacity(nfolders.min(65536));
        for _ in 0..nfolders {
            let r = rd::<24>(&mut f)?;
            counts.push(u32::from_le_bytes(r[8..12].try_into().unwrap()) as usize);
        }
        if counts.iter().sum::<usize>() != nfiles {
            return Err(VfsError::Corrupt("file count mismatch".into()));
        }
        let mut recs = Vec::with_capacity(nfiles.min(65536));
        let mut folders: Vec<String> = Vec::with_capacity(nfolders.min(65536));
        for &count in &counts {
            let l = rd::<1>(&mut f)?[0] as usize;
            let mut name = vec![0u8; l];
            fill(&mut f, &mut name)?;
            // Raw name kept once per folder; entries hold an index (audit item 21). Names are joined and canonicalised
            // together so trimming matches the old per-entry join exactly.
            let stored = name.strip_suffix(&[0]).unwrap_or(&name);
            folders.push(lossy(stored));
            let folder = (folders.len() - 1) as u32;
            if let Some(r) = raw.as_deref_mut() {
                r.folders.push(stored.to_vec());
                r.folder_of.resize(r.folder_of.len() + count, folder);
            }
            for _ in 0..count {
                let r = rd::<16>(&mut f)?;
                let size = u32::from_le_bytes(r[8..12].try_into().unwrap());
                let offset = u32::from_le_bytes(r[12..16].try_into().unwrap());
                let compressed = (flags & COMPRESSED_DEFAULT != 0) ^ (size & TOGGLE as u32 != 0);
                recs.push((folder, size & (TOGGLE as u32 - 1), offset, compressed));
            }
        }
        let pos = f.stream_position()?;
        if pos.saturating_add(file_len as u64) > file_total {
            return Err(VfsError::Corrupt("name table past end of file".into()));
        }
        // A file name is at most 255 bytes and its NUL; a longer table is damage, and costs memory to read and split.
        if file_len > nfiles.saturating_mul(256) {
            return Err(VfsError::Corrupt(
                "name table longer than its files need".into(),
            ));
        }
        let mut names = vec![0u8; file_len];
        fill(&mut f, &mut names)?;
        let names: Vec<&[u8]> = names
            .strip_suffix(&[0])
            .unwrap_or(&names)
            .split(|&c| c == 0)
            .take(nfiles)
            .collect();
        if names.len() < nfiles {
            return Err(VfsError::Corrupt("fewer file names than records".into()));
        }
        if let Some(r) = raw {
            r.names = names[..nfiles].iter().map(|n| n.to_vec()).collect();
        }
        let entries = recs
            .into_iter()
            .enumerate()
            .map(|(i, (folder, size, offset, compressed))| BsaEntry {
                norm: canon_mesh(&format!(
                    "{}\\{}",
                    folders[folder as usize],
                    lossy(names[i])
                )),
                offset,
                size,
                compressed,
            })
            .collect();
        let file = f.into_inner();
        Ok(Bsa {
            path: path.to_path_buf(),
            file,
            len: file_total,
            version,
            flags,
            entries,
        })
    }

    pub fn read(&self, e: &BsaEntry) -> Result<Vec<u8>, VfsError> {
        self.read_inner(e, None)
    }

    /// `read`, refusing (`Corrupt`, before any decoding) an entry whose decoded length is no longer `decoded`, the
    /// length it was sized at: an archive rewritten in place since then (Note IL2).
    pub(crate) fn read_sized(&self, e: &BsaEntry, decoded: u64) -> Result<Vec<u8>, VfsError> {
        self.read_inner(e, Some(decoded))
    }

    fn read_inner(&self, e: &BsaEntry, sized: Option<u64>) -> Result<Vec<u8>, VfsError> {
        let changed = |now: usize| match sized {
            Some(want) if now as u64 != want => Err(VfsError::Corrupt(format!(
                "{}: {now} bytes now, {want} when it was sized",
                e.norm
            ))),
            _ => Ok(()),
        };
        if e.offset as u64 + e.size as u64 > self.len {
            return Err(VfsError::Corrupt(format!(
                "{}: data past end of file",
                e.norm
            )));
        }
        let mut data = vec![0u8; e.size as usize];
        read_exact_at(&self.file, &mut data, e.offset as u64)?;
        let mut p = 0usize;
        if self.flags & EMBED_NAMES != 0 {
            p += 1 + *data
                .first()
                .ok_or_else(|| VfsError::Corrupt("empty entry".into()))?
                as usize;
        }
        if !e.compressed {
            if p > data.len() {
                return Err(VfsError::Corrupt("entry too short".into()));
            }
            changed(data.len() - p)?;
            data.drain(..p); // in place: no second copy of the payload
            return Ok(data);
        }
        let orig = data
            .get(p..p + 4)
            .ok_or_else(|| VfsError::Corrupt("entry too short".into()))?;
        let orig = u32::from_le_bytes(orig.try_into().unwrap()) as usize;
        changed(orig)?;
        if orig > MAX_ENTRY {
            return Err(VfsError::Corrupt(format!(
                "{}: implausible size {orig}",
                e.norm
            )));
        }
        // Grown by the decoder (`lz4f`): a capacity of `orig` would commit up to MAX_ENTRY per reader on the word of
        // the entry header, before one byte is decoded (audit 2026-10-14 finding 1).
        lz4f::decompress_frame(&data[p + 4..], orig).map_err(|x| match x {
            lz4f::Error::TooLong(n) | lz4f::Error::TooShort { got: n, .. } => {
                VfsError::Corrupt(format!("{}: {n} bytes, header says {orig}", e.norm))
            }
            lz4f::Error::Corrupt(s) => VfsError::Corrupt(s),
            other => VfsError::Corrupt(other.to_string()),
        })
    }
}
