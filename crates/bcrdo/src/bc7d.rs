//! A BC7 decoder that gives exactly `bcdec_rs::bc7`'s texels (bcdec_rs 0.2.0 `src/lib.rs:778-1229`), split in two:
//! `Bc7Fast::parse` reads the mode, partition, rotation and endpoints once; `next` reads one texel's indices and
//! interpolates it. The scalar integer arithmetic is CPU-independent. Ported from the prototype's `bc7d`,
//! including its `check` against bcdec_rs over every mode.

/// Per mode: subsets, partition bits, rotation bits, index-selection bits, colour bits, alpha bits, per-endpoint
/// p-bit, shared p-bit, index bits, secondary index bits (the BC7 mode table; bcdec_rs's ACTUAL_BITS_COUNT and its
/// mode branches).
#[derive(Clone, Copy)]
struct Mode {
    ns: u32,
    pb: u32,
    rb: u32,
    isb: u32,
    cb: u32,
    ab: u32,
    epb: bool,
    spb: bool,
    ib: u32,
    ib2: u32,
}

const MODES: [Mode; 8] = [
    Mode {
        ns: 3,
        pb: 4,
        rb: 0,
        isb: 0,
        cb: 4,
        ab: 0,
        epb: true,
        spb: false,
        ib: 3,
        ib2: 0,
    },
    Mode {
        ns: 2,
        pb: 6,
        rb: 0,
        isb: 0,
        cb: 6,
        ab: 0,
        epb: false,
        spb: true,
        ib: 3,
        ib2: 0,
    },
    Mode {
        ns: 3,
        pb: 6,
        rb: 0,
        isb: 0,
        cb: 5,
        ab: 0,
        epb: false,
        spb: false,
        ib: 2,
        ib2: 0,
    },
    Mode {
        ns: 2,
        pb: 6,
        rb: 0,
        isb: 0,
        cb: 7,
        ab: 0,
        epb: true,
        spb: false,
        ib: 2,
        ib2: 0,
    },
    Mode {
        ns: 1,
        pb: 0,
        rb: 2,
        isb: 1,
        cb: 5,
        ab: 6,
        epb: false,
        spb: false,
        ib: 2,
        ib2: 3,
    },
    Mode {
        ns: 1,
        pb: 0,
        rb: 2,
        isb: 0,
        cb: 7,
        ab: 8,
        epb: false,
        spb: false,
        ib: 2,
        ib2: 2,
    },
    Mode {
        ns: 1,
        pb: 0,
        rb: 0,
        isb: 0,
        cb: 7,
        ab: 7,
        epb: true,
        spb: false,
        ib: 4,
        ib2: 0,
    },
    Mode {
        ns: 2,
        pb: 6,
        rb: 0,
        isb: 0,
        cb: 5,
        ab: 5,
        epb: true,
        spb: false,
        ib: 2,
        ib2: 0,
    },
];

/// bcdec_rs's `s_mode_has_pbits` (modes 0, 1, 3, 6, 7): the precision a p-bit adds in the expansion step.
const HAS_PBITS: u32 = 0b1100_1011;

const W2: [u32; 4] = [0, 21, 43, 64];
const W3: [u32; 8] = [0, 9, 18, 27, 37, 46, 55, 64];
const W4: [u32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

/// bcdec_rs's PARTITION_SETS for 2 and 3 subsets, texels row-major, the subset in the low 2 bits and 0x80 on the
/// fix-up (anchor) texels.
#[rustfmt::skip]
static P2: [[u8; 16]; 64] = [
    [128,0,1,1, 0,0,1,1, 0,0,1,1, 0,0,1,129], [128,0,0,1, 0,0,0,1, 0,0,0,1, 0,0,0,129],
    [128,1,1,1, 0,1,1,1, 0,1,1,1, 0,1,1,129], [128,0,0,1, 0,0,1,1, 0,0,1,1, 0,1,1,129],
    [128,0,0,0, 0,0,0,1, 0,0,0,1, 0,0,1,129], [128,0,1,1, 0,1,1,1, 0,1,1,1, 1,1,1,129],
    [128,0,0,1, 0,0,1,1, 0,1,1,1, 1,1,1,129], [128,0,0,0, 0,0,0,1, 0,0,1,1, 0,1,1,129],
    [128,0,0,0, 0,0,0,0, 0,0,0,1, 0,0,1,129], [128,0,1,1, 0,1,1,1, 1,1,1,1, 1,1,1,129],
    [128,0,0,0, 0,0,0,1, 0,1,1,1, 1,1,1,129], [128,0,0,0, 0,0,0,0, 0,0,0,1, 0,1,1,129],
    [128,0,0,1, 0,1,1,1, 1,1,1,1, 1,1,1,129], [128,0,0,0, 0,0,0,0, 1,1,1,1, 1,1,1,129],
    [128,0,0,0, 1,1,1,1, 1,1,1,1, 1,1,1,129], [128,0,0,0, 0,0,0,0, 0,0,0,0, 1,1,1,129],
    [128,0,0,0, 1,0,0,0, 1,1,1,0, 1,1,1,129], [128,1,129,1, 0,0,0,1, 0,0,0,0, 0,0,0,0],
    [128,0,0,0, 0,0,0,0, 129,0,0,0, 1,1,1,0], [128,1,129,1, 0,0,1,1, 0,0,0,1, 0,0,0,0],
    [128,0,129,1, 0,0,0,1, 0,0,0,0, 0,0,0,0], [128,0,0,0, 1,0,0,0, 129,1,0,0, 1,1,1,0],
    [128,0,0,0, 0,0,0,0, 129,0,0,0, 1,1,0,0], [128,1,1,1, 0,0,1,1, 0,0,1,1, 0,0,0,129],
    [128,0,129,1, 0,0,0,1, 0,0,0,1, 0,0,0,0], [128,0,0,0, 1,0,0,0, 129,0,0,0, 1,1,0,0],
    [128,1,129,0, 0,1,1,0, 0,1,1,0, 0,1,1,0], [128,0,129,1, 0,1,1,0, 0,1,1,0, 1,1,0,0],
    [128,0,0,1, 0,1,1,1, 129,1,1,0, 1,0,0,0], [128,0,0,0, 1,1,1,1, 129,1,1,1, 0,0,0,0],
    [128,1,129,1, 0,0,0,1, 1,0,0,0, 1,1,1,0], [128,0,129,1, 1,0,0,1, 1,0,0,1, 1,1,0,0],
    [128,1,0,1, 0,1,0,1, 0,1,0,1, 0,1,0,129], [128,0,0,0, 1,1,1,1, 0,0,0,0, 1,1,1,129],
    [128,1,0,1, 1,0,129,0, 0,1,0,1, 1,0,1,0], [128,0,1,1, 0,0,1,1, 129,1,0,0, 1,1,0,0],
    [128,0,129,1, 1,1,0,0, 0,0,1,1, 1,1,0,0], [128,1,0,1, 0,1,0,1, 129,0,1,0, 1,0,1,0],
    [128,1,1,0, 1,0,0,1, 0,1,1,0, 1,0,0,129], [128,1,0,1, 1,0,1,0, 1,0,1,0, 0,1,0,129],
    [128,1,129,1, 0,0,1,1, 1,1,0,0, 1,1,1,0], [128,0,0,1, 0,0,1,1, 129,1,0,0, 1,0,0,0],
    [128,0,129,1, 0,0,1,0, 0,1,0,0, 1,1,0,0], [128,0,129,1, 1,0,1,1, 1,1,0,1, 1,1,0,0],
    [128,1,129,0, 1,0,0,1, 1,0,0,1, 0,1,1,0], [128,0,1,1, 1,1,0,0, 1,1,0,0, 0,0,1,129],
    [128,1,1,0, 0,1,1,0, 1,0,0,1, 1,0,0,129], [128,0,0,0, 0,1,129,0, 0,1,1,0, 0,0,0,0],
    [128,1,0,0, 1,1,129,0, 0,1,0,0, 0,0,0,0], [128,0,129,0, 0,1,1,1, 0,0,1,0, 0,0,0,0],
    [128,0,0,0, 0,0,129,0, 0,1,1,1, 0,0,1,0], [128,0,0,0, 0,1,0,0, 129,1,1,0, 0,1,0,0],
    [128,1,1,0, 1,1,0,0, 1,0,0,1, 0,0,1,129], [128,0,1,1, 0,1,1,0, 1,1,0,0, 1,0,0,129],
    [128,1,129,0, 0,0,1,1, 1,0,0,1, 1,1,0,0], [128,0,129,1, 1,0,0,1, 1,1,0,0, 0,1,1,0],
    [128,1,1,0, 1,1,0,0, 1,1,0,0, 1,0,0,129], [128,1,1,0, 0,0,1,1, 0,0,1,1, 1,0,0,129],
    [128,1,1,1, 1,1,1,0, 1,0,0,0, 0,0,0,129], [128,0,0,1, 1,0,0,0, 1,1,1,0, 0,1,1,129],
    [128,0,0,0, 1,1,1,1, 0,0,1,1, 0,0,1,129], [128,0,129,1, 0,0,1,1, 1,1,1,1, 0,0,0,0],
    [128,0,129,0, 0,0,1,0, 1,1,1,0, 1,1,1,0], [128,1,0,0, 0,1,0,0, 0,1,1,1, 0,1,1,129],
];

#[rustfmt::skip]
static P3: [[u8; 16]; 64] = [
    [128,0,1,129, 0,0,1,1, 0,2,2,1, 2,2,2,130], [128,0,0,129, 0,0,1,1, 130,2,1,1, 2,2,2,1],
    [128,0,0,0, 2,0,0,1, 130,2,1,1, 2,2,1,129], [128,2,2,130, 0,0,2,2, 0,0,1,1, 0,1,1,129],
    [128,0,0,0, 0,0,0,0, 129,1,2,2, 1,1,2,130], [128,0,1,129, 0,0,1,1, 0,0,2,2, 0,0,2,130],
    [128,0,2,130, 0,0,2,2, 1,1,1,1, 1,1,1,129], [128,0,1,1, 0,0,1,1, 130,2,1,1, 2,2,1,129],
    [128,0,0,0, 0,0,0,0, 129,1,1,1, 2,2,2,130], [128,0,0,0, 1,1,1,1, 129,1,1,1, 2,2,2,130],
    [128,0,0,0, 1,1,129,1, 2,2,2,2, 2,2,2,130], [128,0,1,2, 0,0,129,2, 0,0,1,2, 0,0,1,130],
    [128,1,1,2, 0,1,129,2, 0,1,1,2, 0,1,1,130], [128,1,2,2, 0,129,2,2, 0,1,2,2, 0,1,2,130],
    [128,0,1,129, 0,1,1,2, 1,1,2,2, 1,2,2,130], [128,0,1,129, 2,0,0,1, 130,2,0,0, 2,2,2,0],
    [128,0,0,129, 0,0,1,1, 0,1,1,2, 1,1,2,130], [128,1,1,129, 0,0,1,1, 130,0,0,1, 2,2,0,0],
    [128,0,0,0, 1,1,2,2, 129,1,2,2, 1,1,2,130], [128,0,2,130, 0,0,2,2, 0,0,2,2, 1,1,1,129],
    [128,1,1,129, 0,1,1,1, 0,2,2,2, 0,2,2,130], [128,0,0,129, 0,0,0,1, 130,2,2,1, 2,2,2,1],
    [128,0,0,0, 0,0,129,1, 0,1,2,2, 0,1,2,130], [128,0,0,0, 1,1,0,0, 130,2,129,0, 2,2,1,0],
    [128,1,2,130, 0,129,2,2, 0,0,1,1, 0,0,0,0], [128,0,1,2, 0,0,1,2, 129,1,2,2, 2,2,2,130],
    [128,1,1,0, 1,2,130,1, 129,2,2,1, 0,1,1,0], [128,0,0,0, 0,1,129,0, 1,2,130,1, 1,2,2,1],
    [128,0,2,2, 1,1,0,2, 129,1,0,2, 0,0,2,130], [128,1,1,0, 0,129,1,0, 2,0,0,2, 2,2,2,130],
    [128,0,1,1, 0,1,2,2, 0,1,130,2, 0,0,1,129], [128,0,0,0, 2,0,0,0, 130,2,1,1, 2,2,2,129],
    [128,0,0,0, 0,0,0,2, 129,1,2,2, 1,2,2,130], [128,2,2,130, 0,0,2,2, 0,0,1,2, 0,0,1,129],
    [128,0,1,129, 0,0,1,2, 0,0,2,2, 0,2,2,130], [128,1,2,0, 0,129,2,0, 0,1,130,0, 0,1,2,0],
    [128,0,0,0, 1,1,129,1, 2,2,130,2, 0,0,0,0], [128,1,2,0, 1,2,0,1, 130,0,129,2, 0,1,2,0],
    [128,1,2,0, 2,0,1,2, 129,130,0,1, 0,1,2,0], [128,0,1,1, 2,2,0,0, 1,1,130,2, 0,0,1,129],
    [128,0,1,1, 1,1,130,2, 2,2,0,0, 0,0,1,129], [128,1,0,129, 0,1,0,1, 2,2,2,2, 2,2,2,130],
    [128,0,0,0, 0,0,0,0, 130,1,2,1, 2,1,2,129], [128,0,2,2, 1,129,2,2, 0,0,2,2, 1,1,2,130],
    [128,0,2,130, 0,0,1,1, 0,0,2,2, 0,0,1,129], [128,2,2,0, 1,2,130,1, 0,2,2,0, 1,2,2,129],
    [128,1,0,1, 2,2,130,2, 2,2,2,2, 0,1,0,129], [128,0,0,0, 2,1,2,1, 130,1,2,1, 2,1,2,129],
    [128,1,0,129, 0,1,0,1, 0,1,0,1, 2,2,2,130], [128,2,2,130, 0,1,1,1, 0,2,2,2, 0,1,1,129],
    [128,0,0,2, 1,129,1,2, 0,0,0,2, 1,1,1,130], [128,0,0,0, 2,129,1,2, 2,1,1,2, 2,1,1,130],
    [128,2,2,2, 0,129,1,1, 0,1,1,1, 0,2,2,130], [128,0,0,2, 1,1,1,2, 129,1,1,2, 0,0,0,130],
    [128,1,1,0, 0,129,1,0, 0,1,1,0, 2,2,2,130], [128,0,0,0, 0,0,0,0, 2,1,129,2, 2,1,1,130],
    [128,1,1,0, 0,129,1,0, 2,2,2,2, 2,2,2,130], [128,0,2,2, 0,0,1,1, 0,0,129,1, 0,0,2,130],
    [128,0,2,2, 1,1,2,2, 129,1,2,2, 0,0,2,130], [128,0,0,0, 0,0,0,0, 0,0,0,0, 2,129,1,130],
    [128,0,0,130, 0,0,0,1, 0,0,0,2, 0,0,0,129], [128,2,2,2, 1,2,2,2, 0,2,2,2, 129,2,2,130],
    [128,1,0,129, 2,2,2,2, 2,2,2,2, 2,2,2,130], [128,1,1,129, 2,0,1,1, 130,2,0,1, 2,2,2,0],
];

static P1: [u8; 16] = [128, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

#[inline(always)]
fn interp(a: u32, b: u32, w: u32) -> u32 {
    (a * (64 - w) + b * w + 32) >> 6
}

/// A parsed BC7 block, decoded texel by texel in row-major order (`next`), so the scorer can stop a candidate early.
/// The header is read by a parser monomorphized per mode (every field position a constant, so each read is a constant
/// shift); the indices come from two 64-bit windows (primary indices are at most 63 bits, secondary at most 47).
#[derive(Clone, Copy)]
pub struct Bc7Fast {
    ep: [[[u32; 4]; 2]; 3],
    table: &'static [u8; 16],
    w: &'static [u32],
    w2: &'static [u32],
    win1: u64,
    win2: u64,
    ib: u32,
    ib2: u32,
    t: usize,
    isb: u32,
    rotation: u32,
    /// Where the primary and secondary indices start.
    pos1: u32,
    pos2: u32,
}

impl Bc7Fast {
    /// The block whose header bits `[0, pos1)` are this block's and whose index bits come from `v` (a candidate that
    /// keeps this block's mode, partition and endpoints byte for byte): the same texels a full parse of `v` gives.
    #[inline(always)]
    pub fn with_indices_of(&self, v: u128) -> Bc7Fast {
        let mut c = *self;
        c.win1 = (v >> self.pos1) as u64;
        c.win2 = if self.ib2 > 0 {
            (v >> self.pos2) as u64
        } else {
            0
        };
        c.t = 0;
        c
    }

    /// Bytes `[0, header_bytes())` hold the whole header (mode, partition, rotation, endpoints, p-bits).
    #[inline(always)]
    pub fn header_bytes(&self) -> usize {
        self.pos1.div_ceil(8) as usize
    }
}

#[inline(always)]
fn parse_mode<const MODE: usize>(v: u128) -> Bc7Fast {
    let m = const { MODES[MODE] };
    let mut pos = MODE as u32 + 1;
    let mut rd = |n: u32| -> u32 {
        let x = ((v >> pos) as u32) & ((1u32 << n) - 1);
        pos += n;
        x
    };
    let partition = if m.pb > 0 { rd(m.pb) as usize } else { 0 };
    let rotation = if m.rb > 0 { rd(m.rb) } else { 0 };
    let isb = if m.isb > 0 { rd(1) } else { 0 };
    let ne = (m.ns * 2) as usize;
    let mut e = [[0u32; 4]; 6];
    for c in [0, 1, 2] {
        for x in e.iter_mut().take(ne) {
            x[c] = rd(m.cb);
        }
    }
    if m.ab > 0 {
        for x in e.iter_mut().take(ne) {
            x[3] = rd(m.ab);
        }
    }
    if MODE == 0 || MODE == 1 || MODE == 3 || MODE == 6 || MODE == 7 {
        for x in e.iter_mut().take(ne) {
            for c in x.iter_mut() {
                *c <<= 1;
            }
        }
        if m.spb {
            let i = rd(1);
            let j = rd(1);
            for c in [0, 1, 2] {
                e[0][c] |= i;
                e[1][c] |= i;
                e[2][c] |= j;
                e[3][c] |= j;
            }
        } else if m.epb {
            for x in e.iter_mut().take(ne) {
                let j = rd(1);
                for c in x.iter_mut() {
                    *c |= j;
                }
            }
        }
    }
    let hp = (HAS_PBITS >> MODE) & 1;
    for x in e.iter_mut().take(ne) {
        let j = m.cb + hp;
        for c in x.iter_mut().take(3) {
            *c <<= 8 - j;
            *c |= *c >> j;
        }
        let j = m.ab + hp;
        x[3] <<= 8 - j;
        x[3] |= x[3] >> j;
        if m.ab == 0 {
            x[3] = 0xff;
        }
    }
    let table: &'static [u8; 16] = match m.ns {
        1 => &P1,
        2 => &P2[partition],
        _ => &P3[partition],
    };
    let mut ep = [[[0u32; 4]; 2]; 3];
    for s in 0..m.ns as usize {
        ep[s][0] = e[2 * s];
        ep[s][1] = e[2 * s + 1];
    }
    let w: &'static [u32] = match m.ib {
        2 => &W2,
        3 => &W3,
        _ => &W4,
    };
    let w2: &'static [u32] = if m.ib2 == 2 { &W2 } else { &W3 };
    // Primary indices: 16 texels, one bit less on each of the ns anchors; the secondary ones follow them.
    let pos2 = pos + 16 * m.ib - m.ns;
    let win1 = (v >> pos) as u64;
    let win2 = if m.ib2 > 0 { (v >> pos2) as u64 } else { 0 };
    Bc7Fast {
        ep,
        table,
        w,
        w2,
        win1,
        win2,
        ib: m.ib,
        ib2: m.ib2,
        t: 0,
        isb,
        rotation,
        pos1: pos,
        pos2,
    }
}

impl Bc7Fast {
    /// Parses a block; `None` for byte 0 = 0.
    #[inline]
    pub fn parse(b: &[u8]) -> Option<Bc7Fast> {
        if b[0] == 0 {
            return None;
        }
        let v = u128::from_le_bytes(b[..16].try_into().unwrap());
        Some(match b[0].trailing_zeros() {
            0 => parse_mode::<0>(v),
            1 => parse_mode::<1>(v),
            2 => parse_mode::<2>(v),
            3 => parse_mode::<3>(v),
            4 => parse_mode::<4>(v),
            5 => parse_mode::<5>(v),
            6 => parse_mode::<6>(v),
            _ => parse_mode::<7>(v),
        })
    }

    /// The next texel (row-major), RGBA, as bcdec_rs writes it.
    #[inline(always)]
    pub fn next(&mut self) -> [u8; 4] {
        let t = self.t;
        self.t += 1;
        let ps = self.table[t];
        // One bit less on an anchor (0x80 set); written without a branch.
        let bits = self.ib - (ps >> 7) as u32;
        let idx = (self.win1 & ((1u64 << bits) - 1)) as usize;
        self.win1 >>= bits;
        let s = (ps & 3) as usize;
        let (lo, hi) = (&self.ep[s][0], &self.ep[s][1]);
        let w = self.w[idx];
        // Secondary index (modes 4 and 5; one bit less on texel 0). Modes without one read 0 bits of an empty window
        // and keep `w` for both weights. The selects are written without branches.
        let bits2 = self.ib2 - (t == 0 && self.ib2 > 0) as u32;
        let idx2 = (self.win2 & ((1u64 << bits2) - 1)) as usize;
        self.win2 >>= bits2;
        let w2 = self.w2[idx2];
        let has2 = self.ib2 > 0;
        let wc = if has2 && self.isb == 1 { w2 } else { w };
        let wa = if has2 && self.isb == 0 { w2 } else { w };
        let r = interp(lo[0], hi[0], wc);
        let g = interp(lo[1], hi[1], wc);
        let b = interp(lo[2], hi[2], wc);
        let a = interp(lo[3], hi[3], wa);
        // The rotation as a channel permutation (the swaps of bcdec_rs) read from a table, not a branch.
        let v = [r as u8, g as u8, b as u8, a as u8];
        let p = &ROT[self.rotation as usize];
        [v[p[0]], v[p[1]], v[p[2]], v[p[3]]]
    }
}

/// Rotation 1 swaps A and R, 2 swaps A and G, 3 swaps A and B (bcdec_rs's `match rotation`).
const ROT: [[usize; 4]; 4] = [[0, 1, 2, 3], [3, 1, 2, 0], [0, 3, 2, 1], [0, 1, 3, 2]];

/// Compares `Bc7Fast` with `bcdec_rs::bc7` on `n` LCG blocks per mode (random bytes with byte 0's low bits set to
/// the mode's prefix), both parsed directly and through `with_indices_of` (a block keeping another's header bytes).
/// Returns the count of texels that differ.
#[cfg(test)]
#[test]
fn bc7_decoder_matches_bcdec_rs_in_every_mode() {
    let n = 4096;
    let mut r = crate::gen::Lcg(11);
    let mut bad = 0usize;
    for mode in 0..8u32 {
        for _ in 0..n {
            let mut b = [0u8; 16];
            for x in b.iter_mut() {
                *x = r.next() as u8;
            }
            let low = (2u32 << mode) - 1;
            b[0] = ((b[0] as u32 & !low) | (1 << mode)) as u8;
            let mut want = [0u8; 64];
            bcdec_rs::bc7(&b, &mut want, 16);
            // A block that keeps b's header bytes and takes random bytes after them, decoded through b's parse.
            let hb = Bc7Fast::parse(&b).expect("valid mode").header_bytes();
            let mut c = b;
            for x in c.iter_mut().skip(hb) {
                *x = r.next() as u8;
            }
            let mut want_c = [0u8; 64];
            bcdec_rs::bc7(&c, &mut want_c, 16);
            let mut g = Bc7Fast::parse(&b)
                .expect("valid mode")
                .with_indices_of(u128::from_le_bytes(c));
            for t in 0..16 {
                if g.next() != want_c[t * 4..t * 4 + 4] {
                    bad += 1;
                }
            }
            let mut f = Bc7Fast::parse(&b).expect("valid mode");
            for t in 0..16 {
                if f.next() != want[t * 4..t * 4 + 4] {
                    bad += 1;
                }
            }
        }
    }
    assert_eq!(bad, 0);
    assert!(Bc7Fast::parse(&[0; 16]).is_none());
}
