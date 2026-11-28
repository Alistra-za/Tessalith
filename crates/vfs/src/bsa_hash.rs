//! TES4 (Oblivion to Skyrim SE) name hashes, as the archive's lookup records store them. Algorithm and vectors from
//! the `ba2` crate 3.0.1 (`tes4/hashing.rs`, 0BSD). Inputs are stored names: ASCII-lowercase, `\`-separated.

/// ASCII-only fold: `/` becomes `\`, `A-Z` become `a-z`, every other byte (also >= 0x80) stays.
fn map_byte(b: u8) -> u8 {
    match b {
        b'/' => b'\\',
        b'A'..=b'Z' => b + 32,
        _ => b,
    }
}

/// Folds `path`, trims leading and trailing `\`, and replaces an empty or 260+ byte path by `.`.
fn normalize_path(path: &[u8]) -> Vec<u8> {
    let mut p: Vec<u8> = path.iter().map(|&b| map_byte(b)).collect();
    while p.last() == Some(&b'\\') {
        p.pop();
    }
    let lead = p.iter().take_while(|&&b| b == b'\\').count();
    p.drain(..lead);
    if p.is_empty() || p.len() >= 260 {
        p = vec![b'.'];
    }
    p
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc: u32 = 0;
    for &b in bytes {
        crc = u32::from(b).wrapping_add(crc.wrapping_mul(0x1003F));
    }
    crc
}

/// The first four bytes, zero-padded, as a little-endian u32.
fn make_four(cc: &[u8]) -> u32 {
    let mut b = [0u8; 4];
    for (d, s) in b.iter_mut().zip(cc) {
        *d = *s;
    }
    u32::from_le_bytes(b)
}

#[derive(Clone, Copy, Default)]
struct Parts {
    last: u8,
    last2: u8,
    length: u8,
    first: u8,
    crc: u32,
}

impl Parts {
    fn numeric(self) -> u64 {
        u64::from(self.last)
            | (u64::from(self.last2) << 8)
            | (u64::from(self.length) << 16)
            | (u64::from(self.first) << 24)
            | (u64::from(self.crc) << 32)
    }
}

fn dir_parts(path: &[u8]) -> Parts {
    let path = normalize_path(path);
    let len = path.len();
    let mut h = Parts::default();
    if len >= 3 {
        h.last2 = path[len - 2];
    }
    if len >= 1 {
        h.last = path[len - 1];
        h.first = path[0];
    }
    // The truncation is how Bethesda's tool does it.
    h.length = len as u8;
    if h.length > 3 {
        h.crc = crc32(&path[1..len - 2]);
    }
    h
}

/// Hash of a folder name such as `textures\armor\iron`.
pub fn folder_hash(folder: &[u8]) -> u64 {
    dir_parts(folder).numeric()
}

/// Hash of a file name without its folder, such as `cuirass_d.dds`.
pub fn file_hash(file_name: &[u8]) -> u64 {
    let lut = [
        make_four(b""),
        make_four(b".nif"),
        make_four(b".kf"),
        make_four(b".dds"),
        make_four(b".wav"),
        make_four(b".adp"),
    ];
    let path = normalize_path(file_name);
    let name = match path.iter().rposition(|&b| b == b'\\') {
        Some(i) => &path[i + 1..],
        None => &path[..],
    };
    let (stem, ext) = match name.iter().rposition(|&b| b == b'.') {
        Some(i) => (&name[..i], &name[i..]),
        None => (name, &b""[..]),
    };
    if stem.is_empty() || stem.len() >= 260 || ext.len() >= 16 {
        return 0;
    }
    let mut h = dir_parts(stem);
    h.crc = h.crc.wrapping_add(crc32(ext));
    if let Some(i) = lut.iter().position(|&x| x == make_four(ext)) {
        let i = i as u8;
        h.first = u32::from(h.first).wrapping_add(32 * u32::from(i & 0xFC)) as u8;
        h.last = u32::from(h.last).wrapping_add(u32::from(i & 0xFE) << 6) as u8;
        h.last2 = u32::from(h.last2).wrapping_add(u32::from(i.wrapping_shl(7))) as u8;
    }
    h.numeric()
}
