//! The exact BC6H UF16 block model: parse (`unpack`), write (`pack`) and decode, integer only, bit for bit with
//! `bcdec_rs::bc6h_half` (texcore's decoder).
//!
//! Modes `0..14` are D3D modes 1..14. Every mode but D3D 10 and 11 is transformed: its non-base endpoints (region 0
//! B, region 1 A and B) are stored as `d`-bit signed deltas from region 0's A, and the decoder adds them modulo
//! `2^epb` (`transform_inverse`). A `Model` holds the endpoint codes after that transform is undone.

use crate::Rgb;

pub struct ModeInfo {
    pub regions: u8,
    /// Endpoint precision in bits (bcdec's `ACTUAL_BITS_COUNT[0]`).
    pub epb: u8,
    /// Stored bits of the non-base endpoints per channel (equal to `epb` on the untransformed modes).
    pub delta: [u8; 3],
    pub transformed: bool,
}

const fn mi(regions: u8, epb: u8, delta: [u8; 3], transformed: bool) -> ModeInfo {
    ModeInfo {
        regions,
        epb,
        delta,
        transformed,
    }
}

pub const MODES: [ModeInfo; 14] = [
    mi(2, 10, [5, 5, 5], true),
    mi(2, 7, [6, 6, 6], true),
    mi(2, 11, [5, 4, 4], true),
    mi(2, 11, [4, 5, 4], true),
    mi(2, 11, [4, 4, 5], true),
    mi(2, 9, [5, 5, 5], true),
    mi(2, 8, [6, 5, 5], true),
    mi(2, 8, [5, 6, 5], true),
    mi(2, 8, [5, 5, 6], true),
    mi(2, 6, [6, 6, 6], false),
    mi(1, 10, [10, 10, 10], false),
    mi(1, 11, [9, 9, 9], true),
    mi(1, 12, [8, 8, 8], true),
    mi(1, 16, [4, 4, 4], true),
];

/// One parsed block. `ep[region][A|B][channel]`: endpoint codes at `MODES[mode].epb` bits, after the delta transform
/// is undone (wrapped). One-region modes keep `part` 0 and `ep[1]` all zero; `pack` refuses anything else.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Model {
    /// Zero-based index into `MODES` (D3D mode number minus one).
    pub mode: u8,
    pub part: u8,
    pub ep: [[[u16; 3]; 2]; 2],
    pub idx: [u8; 16],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BlockError {
    /// Mode field 0b10011, 0b10111, 0b11011 or 0b11111.
    ReservedMode,
    /// A transformed mode's non-base endpoint is not within its delta's range of region 0's A (mod `2^epb`).
    DeltaRange,
    /// An anchor texel's index has its top bit set (the format does not store that bit).
    AnchorMsb,
    /// A field outside its range: mode, partition, a code above `2^epb - 1`, an index above its width, or a
    /// one-region model with a non-zero `part` or region 1 endpoint.
    Field,
}

/// Encoded mode fields in zero-based model order: two bits for D3D 1 and 2, five for the rest (kernel.ispc `get_mode_prefix`).
const MODE_FIELD: [u32; 14] = [0, 1, 2, 6, 10, 14, 18, 22, 26, 30, 3, 7, 11, 15];

/// kernel.ispc `get_pattern` (bc6h_quality.rs at 5c1bf218): 2 bits per texel, region = (pattern >> 2t) & 3.
const PATTERNS: [u32; 32] = [
    0x50505050, 0x40404040, 0x54545454, 0x54505040, 0x50404000, 0x55545450, 0x55545040, 0x54504000,
    0x50400000, 0x55555450, 0x55544000, 0x54400000, 0x55555440, 0x55550000, 0x55555500, 0x55000000,
    0x55150100, 0x00004054, 0x15010000, 0x00405054, 0x00004050, 0x15050100, 0x05010000, 0x40505054,
    0x00404050, 0x05010100, 0x14141414, 0x05141450, 0x01155440, 0x00555500, 0x15014054, 0x05414150,
];

/// kernel.ispc `get_skips`: the high nibble is the partition's second anchor texel.
const SKIPS: [u8; 32] = [
    0xf0, 0xf0, 0xf0, 0xf0, 0xf0, 0xf0, 0xf0, 0xf0, 0xf0, 0xf0, 0xf0, 0xf0, 0xf0, 0xf0, 0xf0, 0xf0,
    0xf0, 0x20, 0x80, 0x20, 0x20, 0x80, 0x80, 0xf0, 0x20, 0x80, 0x20, 0x20, 0x80, 0x80, 0x20, 0x20,
];

const W3: [u32; 8] = [0, 9, 18, 27, 37, 46, 55, 64];
const W4: [u32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

/// A run of stored bits: endpoint `e` (0 = w = region 0 A, 1 = x = region 0 B, 2 = y = region 1 A, 3 = z = region
/// 1 B), channel `c`, field bits `lo .. lo + n`. The stream holds them low bit first, or high bit first when `rev`
/// (D3D 13 and 14 store the base's top bits reversed: bcdec's `read_bits_r`).
#[derive(Clone, Copy)]
struct Seg {
    e: u8,
    c: u8,
    lo: u8,
    n: u8,
    rev: bool,
}

const fn s(e: u8, c: u8, lo: u8, n: u8) -> Seg {
    Seg {
        e,
        c,
        lo,
        n,
        rev: false,
    }
}
const fn r(e: u8, c: u8, lo: u8, n: u8) -> Seg {
    Seg {
        e,
        c,
        lo,
        n,
        rev: true,
    }
}

const R: u8 = 0;
const G: u8 = 1;
const B: u8 = 2;

// The endpoint bits of each mode in stream order after the mode field, transcribed from bcdec_rs's `bc6h_half`
// reads (its code, not its comments). Two-region modes end at bit 77, one-region modes at bit 65.
const L1: &[Seg] = &[
    s(2, G, 4, 1),
    s(2, B, 4, 1),
    s(3, B, 4, 1),
    s(0, R, 0, 10),
    s(0, G, 0, 10),
    s(0, B, 0, 10),
    s(1, R, 0, 5),
    s(3, G, 4, 1),
    s(2, G, 0, 4),
    s(1, G, 0, 5),
    s(3, B, 0, 1),
    s(3, G, 0, 4),
    s(1, B, 0, 5),
    s(3, B, 1, 1),
    s(2, B, 0, 4),
    s(2, R, 0, 5),
    s(3, B, 2, 1),
    s(3, R, 0, 5),
    s(3, B, 3, 1),
];
const L2: &[Seg] = &[
    s(2, G, 5, 1),
    s(3, G, 4, 1),
    s(3, G, 5, 1),
    s(0, R, 0, 7),
    s(3, B, 0, 1),
    s(3, B, 1, 1),
    s(2, B, 4, 1),
    s(0, G, 0, 7),
    s(2, B, 5, 1),
    s(3, B, 2, 1),
    s(2, G, 4, 1),
    s(0, B, 0, 7),
    s(3, B, 3, 1),
    s(3, B, 5, 1),
    s(3, B, 4, 1),
    s(1, R, 0, 6),
    s(2, G, 0, 4),
    s(1, G, 0, 6),
    s(3, G, 0, 4),
    s(1, B, 0, 6),
    s(2, B, 0, 4),
    s(2, R, 0, 6),
    s(3, R, 0, 6),
];
const L3: &[Seg] = &[
    s(0, R, 0, 10),
    s(0, G, 0, 10),
    s(0, B, 0, 10),
    s(1, R, 0, 5),
    s(0, R, 10, 1),
    s(2, G, 0, 4),
    s(1, G, 0, 4),
    s(0, G, 10, 1),
    s(3, B, 0, 1),
    s(3, G, 0, 4),
    s(1, B, 0, 4),
    s(0, B, 10, 1),
    s(3, B, 1, 1),
    s(2, B, 0, 4),
    s(2, R, 0, 5),
    s(3, B, 2, 1),
    s(3, R, 0, 5),
    s(3, B, 3, 1),
];
const L4: &[Seg] = &[
    s(0, R, 0, 10),
    s(0, G, 0, 10),
    s(0, B, 0, 10),
    s(1, R, 0, 4),
    s(0, R, 10, 1),
    s(3, G, 4, 1),
    s(2, G, 0, 4),
    s(1, G, 0, 5),
    s(0, G, 10, 1),
    s(3, G, 0, 4),
    s(1, B, 0, 4),
    s(0, B, 10, 1),
    s(3, B, 1, 1),
    s(2, B, 0, 4),
    s(2, R, 0, 4),
    s(3, B, 0, 1),
    s(3, B, 2, 1),
    s(3, R, 0, 4),
    s(2, G, 4, 1),
    s(3, B, 3, 1),
];
const L5: &[Seg] = &[
    s(0, R, 0, 10),
    s(0, G, 0, 10),
    s(0, B, 0, 10),
    s(1, R, 0, 4),
    s(0, R, 10, 1),
    s(2, B, 4, 1),
    s(2, G, 0, 4),
    s(1, G, 0, 4),
    s(0, G, 10, 1),
    s(3, B, 0, 1),
    s(3, G, 0, 4),
    s(1, B, 0, 5),
    s(0, B, 10, 1),
    s(2, B, 0, 4),
    s(2, R, 0, 4),
    s(3, B, 1, 1),
    s(3, B, 2, 1),
    s(3, R, 0, 4),
    s(3, B, 4, 1),
    s(3, B, 3, 1),
];
const L6: &[Seg] = &[
    s(0, R, 0, 9),
    s(2, B, 4, 1),
    s(0, G, 0, 9),
    s(2, G, 4, 1),
    s(0, B, 0, 9),
    s(3, B, 4, 1),
    s(1, R, 0, 5),
    s(3, G, 4, 1),
    s(2, G, 0, 4),
    s(1, G, 0, 5),
    s(3, B, 0, 1),
    s(3, G, 0, 4),
    s(1, B, 0, 5),
    s(3, B, 1, 1),
    s(2, B, 0, 4),
    s(2, R, 0, 5),
    s(3, B, 2, 1),
    s(3, R, 0, 5),
    s(3, B, 3, 1),
];
const L7: &[Seg] = &[
    s(0, R, 0, 8),
    s(3, G, 4, 1),
    s(2, B, 4, 1),
    s(0, G, 0, 8),
    s(3, B, 2, 1),
    s(2, G, 4, 1),
    s(0, B, 0, 8),
    s(3, B, 3, 1),
    s(3, B, 4, 1),
    s(1, R, 0, 6),
    s(2, G, 0, 4),
    s(1, G, 0, 5),
    s(3, B, 0, 1),
    s(3, G, 0, 4),
    s(1, B, 0, 5),
    s(3, B, 1, 1),
    s(2, B, 0, 4),
    s(2, R, 0, 6),
    s(3, R, 0, 6),
];
const L8: &[Seg] = &[
    s(0, R, 0, 8),
    s(3, B, 0, 1),
    s(2, B, 4, 1),
    s(0, G, 0, 8),
    s(2, G, 5, 1),
    s(2, G, 4, 1),
    s(0, B, 0, 8),
    s(3, G, 5, 1),
    s(3, B, 4, 1),
    s(1, R, 0, 5),
    s(3, G, 4, 1),
    s(2, G, 0, 4),
    s(1, G, 0, 6),
    s(3, G, 0, 4),
    s(1, B, 0, 5),
    s(3, B, 1, 1),
    s(2, B, 0, 4),
    s(2, R, 0, 5),
    s(3, B, 2, 1),
    s(3, R, 0, 5),
    s(3, B, 3, 1),
];
const L9: &[Seg] = &[
    s(0, R, 0, 8),
    s(3, B, 1, 1),
    s(2, B, 4, 1),
    s(0, G, 0, 8),
    s(2, B, 5, 1),
    s(2, G, 4, 1),
    s(0, B, 0, 8),
    s(3, B, 5, 1),
    s(3, B, 4, 1),
    s(1, R, 0, 5),
    s(3, G, 4, 1),
    s(2, G, 0, 4),
    s(1, G, 0, 5),
    s(3, B, 0, 1),
    s(3, G, 0, 4),
    s(1, B, 0, 6),
    s(2, B, 0, 4),
    s(2, R, 0, 5),
    s(3, B, 2, 1),
    s(3, R, 0, 5),
    s(3, B, 3, 1),
];
const L10: &[Seg] = &[
    s(0, R, 0, 6),
    s(3, G, 4, 1),
    s(3, B, 0, 1),
    s(3, B, 1, 1),
    s(2, B, 4, 1),
    s(0, G, 0, 6),
    s(2, G, 5, 1),
    s(2, B, 5, 1),
    s(3, B, 2, 1),
    s(2, G, 4, 1),
    s(0, B, 0, 6),
    s(3, G, 5, 1),
    s(3, B, 3, 1),
    s(3, B, 5, 1),
    s(3, B, 4, 1),
    s(1, R, 0, 6),
    s(2, G, 0, 4),
    s(1, G, 0, 6),
    s(3, G, 0, 4),
    s(1, B, 0, 6),
    s(2, B, 0, 4),
    s(2, R, 0, 6),
    s(3, R, 0, 6),
];
const L11: &[Seg] = &[
    s(0, R, 0, 10),
    s(0, G, 0, 10),
    s(0, B, 0, 10),
    s(1, R, 0, 10),
    s(1, G, 0, 10),
    s(1, B, 0, 10),
];
const L12: &[Seg] = &[
    s(0, R, 0, 10),
    s(0, G, 0, 10),
    s(0, B, 0, 10),
    s(1, R, 0, 9),
    s(0, R, 10, 1),
    s(1, G, 0, 9),
    s(0, G, 10, 1),
    s(1, B, 0, 9),
    s(0, B, 10, 1),
];
const L13: &[Seg] = &[
    s(0, R, 0, 10),
    s(0, G, 0, 10),
    s(0, B, 0, 10),
    s(1, R, 0, 8),
    r(0, R, 10, 2),
    s(1, G, 0, 8),
    r(0, G, 10, 2),
    s(1, B, 0, 8),
    r(0, B, 10, 2),
];
const L14: &[Seg] = &[
    s(0, R, 0, 10),
    s(0, G, 0, 10),
    s(0, B, 0, 10),
    s(1, R, 0, 4),
    r(0, R, 10, 6),
    s(1, G, 0, 4),
    r(0, G, 10, 6),
    s(1, B, 0, 4),
    r(0, B, 10, 6),
];
const LAYOUT: [&[Seg]; 14] = [L1, L2, L3, L4, L5, L6, L7, L8, L9, L10, L11, L12, L13, L14];

fn regions(m: &Model) -> usize {
    MODES[m.mode as usize].regions as usize
}

/// Index width of a non-anchor texel: 3 bits with two regions, 4 with one.
fn index_bits(two: bool) -> u32 {
    if two {
        3
    } else {
        4
    }
}

fn bits(v: u128, pos: u32, n: u32) -> u32 {
    ((v >> pos) & ((1u128 << n) - 1)) as u32
}

pub fn unpack(b: &[u8; 16]) -> Result<Model, BlockError> {
    let v = u128::from_le_bytes(*b);
    // Convert the encoded mode field to a zero-based model index at the block boundary.
    let (mode, mut pos) = if v & 3 < 2 {
        ((v & 3) as usize, 2)
    } else {
        let f5 = (v & 31) as u32;
        match MODE_FIELD[2..].iter().position(|&p| p == f5) {
            Some(k) => (k + 2, 5),
            None => return Err(BlockError::ReservedMode),
        }
    };
    let info = &MODES[mode];
    // raw[e][c]: the stored field of endpoint e (w, x, y, z), channel c
    let mut raw = [[0u32; 3]; 4];
    for g in LAYOUT[mode] {
        let f = &mut raw[g.e as usize][g.c as usize];
        if g.rev {
            for k in 0..u32::from(g.n) {
                *f |= bits(v, pos + k, 1) << (u32::from(g.lo + g.n) - 1 - k);
            }
        } else {
            *f |= bits(v, pos, u32::from(g.n)) << g.lo;
        }
        pos += u32::from(g.n);
    }
    let two = info.regions == 2;
    debug_assert_eq!(pos, if two { 77 } else { 65 });
    let mask = (1u32 << info.epb) - 1;
    let mut m = Model {
        mode: mode as u8,
        part: 0,
        ep: [[[0; 3]; 2]; 2],
        idx: [0; 16],
    };
    for (e, fields) in raw.iter().take(2 * info.regions as usize).enumerate() {
        for (c, &f) in fields.iter().enumerate() {
            let code = if e == 0 || !info.transformed {
                f
            } else {
                // sign-extend the d-bit delta, add region 0's A, wrap (bcdec's `transform_inverse`)
                let d = u32::from(info.delta[c]);
                let signed = ((f << (32 - d)) as i32) >> (32 - d);
                (signed as u32).wrapping_add(raw[0][c]) & mask
            };
            m.ep[e / 2][e % 2][c] = code as u16;
        }
    }
    if two {
        m.part = bits(v, 77, 5) as u8;
        pos = 82;
    }
    let a = anchors(&m);
    let ib = index_bits(two);
    for (t, index) in m.idx.iter_mut().enumerate() {
        let w = if t == 0 || (two && t == a[1]) {
            ib - 1
        } else {
            ib
        };
        *index = bits(v, pos, w) as u8;
        pos += w;
    }
    debug_assert_eq!(pos, 128);
    Ok(m)
}

pub fn pack(m: &Model) -> Result<[u8; 16], BlockError> {
    let info = MODES.get(m.mode as usize).ok_or(BlockError::Field)?;
    let two = info.regions == 2;
    let mask = (1u32 << info.epb) - 1;
    if m.part >= 32
        || (!two && (m.part != 0 || m.ep[1] != [[0; 3]; 2]))
        || m.ep
            .iter()
            .flatten()
            .flatten()
            .any(|&c| u32::from(c) > mask)
    {
        return Err(BlockError::Field);
    }
    let ib = index_bits(two);
    if m.idx.iter().any(|&i| u32::from(i) >= 1 << ib) {
        return Err(BlockError::Field);
    }
    if !delta_fits(m) {
        return Err(BlockError::DeltaRange);
    }
    let a = anchors(m);
    if a[..info.regions as usize]
        .iter()
        .any(|&t| u32::from(m.idx[t]) >= 1 << (ib - 1))
    {
        return Err(BlockError::AnchorMsb);
    }
    let mut raw = [[0u32; 3]; 4];
    for (e, fields) in raw.iter_mut().take(2 * info.regions as usize).enumerate() {
        for (c, field) in fields.iter_mut().enumerate() {
            let code = u32::from(m.ep[e / 2][e % 2][c]);
            *field = if e == 0 || !info.transformed {
                code
            } else {
                code.wrapping_sub(u32::from(m.ep[0][0][c])) & ((1u32 << info.delta[c]) - 1)
            };
        }
    }
    let mut v = u128::from(MODE_FIELD[m.mode as usize]);
    let mut pos = if m.mode < 2 { 2 } else { 5 };
    for g in LAYOUT[m.mode as usize] {
        let f = raw[g.e as usize][g.c as usize];
        if g.rev {
            for k in 0..u32::from(g.n) {
                v |= u128::from((f >> (u32::from(g.lo + g.n) - 1 - k)) & 1) << (pos + k);
            }
        } else {
            v |= u128::from((f >> g.lo) & ((1u32 << g.n) - 1)) << pos;
        }
        pos += u32::from(g.n);
    }
    if two {
        v |= u128::from(m.part) << 77;
        pos = 82;
    }
    for (t, &index) in m.idx.iter().enumerate() {
        let w = if t == 0 || (two && t == a[1]) {
            ib - 1
        } else {
            ib
        };
        v |= u128::from(index) << pos;
        pos += w;
    }
    Ok(v.to_le_bytes())
}

/// The modular rule for every non-base endpoint of a transformed mode: with `r = (e - A0) mod 2^epb`, it fits a
/// `d`-bit delta iff `r < 2^(d-1)` or `r >= 2^epb - 2^(d-1)`. Always true on D3D 10 and 11.
pub fn delta_fits(m: &Model) -> bool {
    let info = &MODES[m.mode as usize];
    if !info.transformed {
        return true;
    }
    let size = 1u32 << info.epb;
    (1..2 * info.regions as usize).all(|e| {
        (0..3).all(|c| {
            let r = u32::from(m.ep[e / 2][e % 2][c]).wrapping_sub(u32::from(m.ep[0][0][c]))
                & (size - 1);
            let half = 1u32 << (info.delta[c] - 1);
            r < half || r >= size - half
        })
    })
}

/// 0 for one-region modes; the partition's region of `texel` for two.
pub fn region_of(m: &Model, texel: usize) -> usize {
    if regions(m) == 1 {
        0
    } else {
        ((PATTERNS[m.part as usize] >> (2 * texel)) & 3) as usize
    }
}

/// Texel 0 and the partition's second anchor; `[0, 0]` for one-region modes, whose only anchor is texel 0.
pub fn anchors(m: &Model) -> [usize; 2] {
    if regions(m) == 1 {
        [0, 0]
    } else {
        [0, (SKIPS[m.part as usize] >> 4) as usize]
    }
}

/// bcdec's UF16 `unquantize`.
fn unquantise(code: u32, epb: u8) -> u32 {
    if epb >= 15 {
        code
    } else if code == 0 {
        0
    } else if code == (1 << epb) - 1 {
        0xFFFF
    } else {
        ((code << 16) + 0x8000) >> epb
    }
}

/// UF16 `finish_unquantize` of an interpolated value: `(v * 31) >> 6`.
fn finish(v: u32) -> u16 {
    ((v * 31) >> 6) as u16
}

/// An endpoint's decoded half: `(unquantise(code) * 31) >> 6`.
#[cfg(any(test, feature = "test-hooks"))]
pub fn finished(code: u16, epb: u8) -> u16 {
    finish(unquantise(u32::from(code), epb))
}

/// The region's palette as the decoder computes it: entries 0..8 (two regions) or 0..16 (one region); the rest 0.
pub fn palette(m: &Model, region: usize) -> [Rgb; 16] {
    let epb = MODES[m.mode as usize].epb;
    let [a, b] = m.ep[region].map(|p| p.map(|c| unquantise(u32::from(c), epb)));
    let w: &[u32] = if regions(m) == 2 { &W3 } else { &W4 };
    let mut out = [[0u16; 3]; 16];
    for (o, &wi) in out.iter_mut().zip(w) {
        *o = std::array::from_fn(|c| finish(((64 - wi) * a[c] + wi * b[c] + 32) >> 6));
    }
    out
}

pub fn decode(m: &Model) -> [Rgb; 16] {
    let p0 = palette(m, 0);
    let p1 = if regions(m) == 2 { palette(m, 1) } else { p0 };
    std::array::from_fn(|t| {
        let p = if region_of(m, t) == 0 { &p0 } else { &p1 };
        p[m.idx[t] as usize]
    })
}

/// Swaps a region's A and B and inverts its indices where its anchor's index has the top bit set (the decode is
/// unchanged: the weights are symmetric). `None` if an index is out of range or the result fails `delta_fits`
/// (swapping region 0 moves the base of every delta).
pub fn normalise_anchors(m: &Model) -> Option<Model> {
    let two = regions(m) == 2;
    let ib = index_bits(two);
    let top = (1u8 << ib) - 1;
    if m.idx.iter().any(|&i| i > top) {
        return None;
    }
    let mut n = *m;
    let a = anchors(m);
    for (r, &t) in a[..regions(m)].iter().enumerate() {
        if n.idx[t] > top >> 1 {
            n.ep[r].swap(0, 1);
            for (k, index) in n.idx.iter_mut().enumerate() {
                if region_of(m, k) == r {
                    *index = top - *index;
                }
            }
        }
    }
    delta_fits(&n).then_some(n)
}

#[cfg(test)]
mod tests;
