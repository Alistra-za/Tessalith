//! Candidate search and scoring from the `proto1c` LZ4-native RDO core.

use crate::bc7d::Bc7Fast;
use crate::cost::{self, bits, Parse, CONT, MAXL, MAX_SPANS};
use crate::hits::hit;
#[cfg(test)]
use crate::hits::Hit;
use crate::{decode, Cancelled, Format, Spec};

/// What a symbol is, which fixes its decoder and guards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// A whole BC7 block with mode, opaque, channel and alpha guards.
    Bc7,
    /// A BC1 block of an opaque texture: three-colour allowed without selector 3.
    Bc1Opaque,
    /// BC3's colour half: no three-colour block.
    Bc1NoThree,
    /// BC3's alpha half: bcdec_rs::bc3 arithmetic, the cut guard.
    Alpha3,
}

#[derive(Clone, Copy, Debug)]
struct Slot {
    /// Byte offset of the symbol within its block.
    off: usize,
    len: usize,
    kind: Kind,
}

const CHAIN_DEPTH: usize = 32;
const MAX_MRU: usize = 16_384 / 8;
const MAX_SOURCES: usize = MAX_MRU + 3;
const BC7_MAX_SOURCES: usize = 8192 / 16 + 3;
const DEDUPE_ENTRIES: usize = 4096;

/// Heap scratch for the search units that can run together in the largest mip.
pub fn search_scratch_bytes(
    format: Format,
    level_bytes: u64,
    independent: bool,
    workers: usize,
) -> u64 {
    let grid = crate::level::GRID as u64;
    let units = if independent {
        // An offset mip can straddle one more grid cell than a grid-aligned mip.
        (level_bytes.div_ceil(grid) + 1).min(workers as u64)
    } else {
        1
    };
    let heads = (1 << HASH_BITS) * size_of::<u32>();
    let dedupe = DEDUPE_ENTRIES * size_of::<(u64, u32)>();
    let palettes = if matches!(format, Format::Bc1 | Format::Bc3) {
        PalCache::N * size_of::<PalEntry>()
    } else {
        0
    };
    // Every encoded byte is in at most one live unit's previous-link table.
    units * (heads + dedupe + palettes) as u64 + level_bytes * size_of::<u32>() as u64
}

const BC1: [Slot; 1] = [Slot {
    off: 0,
    len: 8,
    kind: Kind::Bc1Opaque,
}];
const BC3: [Slot; 2] = [
    Slot {
        off: 0,
        len: 8,
        kind: Kind::Alpha3,
    },
    Slot {
        off: 8,
        len: 8,
        kind: Kind::Bc1NoThree,
    },
];
const BC7: [Slot; 1] = [Slot {
    off: 0,
    len: 16,
    kind: Kind::Bc7,
}];

/// Format-specific search settings from the prototype's `level::params_for`.
fn search_limits(format: Format) -> (usize, usize) {
    let bb = format.block_bytes();
    match format {
        Format::Bc1 | Format::Bc3 => (2048 / bb, 16_384 / bb),
        Format::Bc7 => (8192 / bb, 8192 / bb),
    }
}

#[derive(Clone, Copy, Debug)]
struct Guards {
    /// BC7 opaque guard: in a block whose input alpha is 255 throughout, decoded alpha stays >= this (254, or 255
    /// under exact_opaque).
    opaque_min: u8,
    /// The optional cut: BC7 alpha and BC3's alpha half may not leave more texels on the wrong side than the original.
    cut: Option<u8>,
    /// BC7 channel guard mask, bit 0 R .. bit 3 A.
    exact_mask: u8,
    /// Task 1c (RDO-C-R17): data alpha is kept as the original encodes it. BC3: the alpha half is not searched, so its
    /// 8 bytes stay the input's. BC7: a candidate whose decoded alpha differs from the original block's on any texel is
    /// refused (all 16 texels, mid values too; `exact_mask` bit 3 guards only texels at 0 or 255).
    exact_alpha: bool,
}

/// Every input the core reads for one unit (the core vectors write exactly these).
pub struct Unit<'a> {
    /// The unit's blocks, contiguous, rewritten in place.
    pub blocks: &'a mut [u8],
    /// The encoder input, 16 texels per block (row-major in the block).
    pub px: &'a [[[u8; 4]; 16]],
    /// The smooth-block weight per block and slot.
    pub scale: &'a [[f32; 2]],
    /// Per block: the input alpha is 255 on all 16 texels.
    pub opaque: &'a [bool],
    /// Per block: the original block's count of texels on the wrong side of the cut.
    pub cut_base: &'a [u8],
    /// Per block: the channel guard's texel masks (R, G, B, A).
    pub chan_base: &'a [[u16; 4]],
    /// Blocks per row of the level, so the block above is `row_blocks` earlier in the stream (0: no spatial sources).
    /// A neighbour before the unit's first block is outside the unit and is skipped.
    pub row_blocks: usize,
}

const REACH: usize = 65_535;
const HASH_BITS: u32 = 16;
const NONE: u32 = u32::MAX;

#[inline]
/// Port of the prototype's `core::hash4`.
fn hash4(b: &[u8]) -> usize {
    (u32::from_le_bytes([b[0], b[1], b[2], b[3]]).wrapping_mul(2_654_435_761) >> (32 - HASH_BITS))
        as usize
}

/// The candidate dedupe hash: FNV-1a 64 over the candidate's bytes, from `FNV0`, one `fnv_step` per byte.
const FNV0: u64 = 0xcbf2_9ce4_8422_2325;

#[inline(always)]
/// Port of the prototype's `core::fnv_step`.
fn fnv_step(h: u64, x: u8) -> u64 {
    (h ^ x as u64).wrapping_mul(0x0000_0100_0000_01b3)
}

/// Per-texel scoring data for index-only candidates: the error of each selector and whether it is refused.
struct IndexTable {
    /// [texel][sel] = (nvidia or single error, amd error)
    err: [[(u32, u32); 8]; 16],
    /// [texel][sel] refused (BC1 selector 3 in three-colour mode on an opaque block)
    bad: [[bool; 8]; 16],
    /// [texel][sel] on the wrong side of the cut
    wrong: [[bool; 8]; 16],
    /// every candidate refused (a three-colour BC3 colour half)
    all_bad: bool,
}

/// What a candidate must beat (try_cand's tests): `mse < thresh` and `mse * scale + rl < best_t`. `efail`: the
/// smallest integer error sum whose mse fails them (BC7 and the BC4-style kinds, whose mse is `e as f32 * c`).
struct Lim {
    thresh: f32,
    scale: f32,
    rl: f32,
    best_t: f32,
    efail: u32,
}

/// The smallest `e` in `0..=emax` with `lim.fails(e as f32 * c)`, or `emax + 1` when none fails. Exact: `fails` of
/// `e as f32 * c` is monotone in `e` (see `Lim::fails`), so a binary search finds the boundary, and an error sum
/// that reaches it (even partially, since sums only grow) fails try_cand's own tests.
/// Port of the prototype's `core::efail`.
fn efail(lim: &Lim, c: f32, emax: u32) -> u32 {
    let (mut lo, mut hi) = (0u32, emax + 1);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if lim.fails(mid as f32 * c) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    lo
}

/// Largest error sums: BC7 16 texels x 4 channels x 255^2, BC3 alpha 16 x 255^2.
const EMAX_BC7: u32 = 16 * 4 * 255 * 255;
const EMAX_ALPHA: u32 = 16 * 255 * 255;

impl Lim {
    /// The prototype's `Lim::fails`. With a nonnegative scale, a lower bound on MSE also bounds the score.
    #[inline(always)]
    fn fails(&self, mse: f32) -> bool {
        let cap_allows = mse < self.thresh;
        let score_allows = mse * self.scale + self.rl < self.best_t;
        !cap_allows || (self.scale >= 0.0f32 && !score_allows)
    }
}

/// BC1 palettes by their 4 endpoint bytes (direct-mapped; a pure function of the key, so a hit is exact). Many
/// candidates share a source's endpoints (every span at o = 0 of 4 bytes or more).
type Bc1Pal = ([[[i32; 3]; 4]; 2], bool);
type PalEntry = (u32, bool, Bc1Pal);
struct PalCache {
    ent: Vec<PalEntry>,
}

impl PalCache {
    const N: usize = 1024;
    /// Port of `PalCache::new`.
    fn new() -> PalCache {
        hit!(Hit::PaletteCacheAlloc);
        PalCache {
            ent: vec![(0, false, ([[[0; 3]; 4]; 2], false)); Self::N],
        }
    }
    /// Port of `PalCache::get`.
    #[inline]
    fn get(&mut self, b: &[u8]) -> Bc1Pal {
        let key = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let i = (key.wrapping_mul(2_654_435_761) >> 22) as usize;
        let e = &mut self.ent[i];
        if e.1 && e.0 == key {
            hit!(Hit::PaletteReuse);
        } else {
            hit!(Hit::PaletteCacheMiss);
            *e = (key, true, decode::bc1_palettes(b));
        }
        e.2
    }
}

#[derive(Clone, Copy)]
struct Ctx<'a> {
    spec: Guards,
    kind: Kind,
    px: &'a [[u8; 4]; 16],
    opaque: bool,
    cut_base: u8,
    chan_base: [u16; 4],
    /// BC7 under `exact_alpha`: the original block's decoded alpha per texel.
    alpha_base: [u8; 16],
}

impl Ctx<'_> {
    /// Port of `Ctx::eval`, used to score the original symbol.
    #[inline]
    fn eval(&self, b: &[u8]) -> Option<f32> {
        match self.kind {
            Kind::Bc7 => {
                let mut d = [[0u8; 4]; 16];
                if !decode::bc7(b, &mut d) {
                    return None;
                }
                if self.opaque && d.iter().any(|p| p[3] < self.spec.opaque_min) {
                    return None;
                }
                if self.spec.exact_alpha && (0..16).any(|t| d[t][3] != self.alpha_base[t]) {
                    return None;
                }
                for (c, &m) in self.chan_base.iter().enumerate() {
                    if self.spec.exact_mask & (1 << c) != 0
                        && d.iter()
                            .zip(self.px)
                            .enumerate()
                            .any(|(t, (out, px))| (m >> t) & 1 == 1 && out[c] != px[c])
                    {
                        return None;
                    }
                }
                if let Some(cut) = self.spec.cut {
                    let n = (0..16)
                        .filter(|&t| (self.px[t][3] >= cut) != (d[t][3] >= cut))
                        .count();
                    if n > self.cut_base as usize {
                        return None;
                    }
                }
                let mut e = 0u32;
                for (out, px) in d.iter().zip(self.px) {
                    for (&out, &px) in out.iter().zip(px) {
                        let x = px as i32 - out as i32;
                        e += (x * x) as u32;
                    }
                }
                Some(e as f32 * (0.25f32 / 16.0f32))
            }
            Kind::Bc1Opaque | Kind::Bc1NoThree => {
                let (pal, three) = decode::bc1_palettes(b);
                if three && self.kind == Kind::Bc1NoThree {
                    return None;
                }
                let (mut e0, mut e1) = (0u32, 0u32);
                for (t, &px) in self.px.iter().enumerate() {
                    let s = decode::bc1_sel(b, t);
                    if three && s == 3 {
                        return None;
                    }
                    let (a, b) = dual_error(px, pal[0][s], pal[1][s]);
                    e0 += a;
                    e1 += b;
                }
                let k = (1.0f32 / 3.0f32) / 16.0f32;
                Some(0.5f32 * (e0 as f32 * k + e1 as f32 * k))
            }
            Kind::Alpha3 => {
                let pal = decode::bc3_alpha_palette(b[0], b[1]);
                let mut e = 0u32;
                let mut wrong = 0u32;
                let cut = self.spec.cut;
                for t in 0..16 {
                    let v = pal[decode::bc4_sel(b, t)];
                    let x = self.px[t][3] as i32 - v as i32;
                    e += (x * x) as u32;
                    if cut.is_some_and(|cut| (self.px[t][3] >= cut) != (v >= cut)) {
                        wrong += 1;
                    }
                }
                if wrong > self.cut_base as u32 {
                    return None;
                }
                Some(e as f32 * (1.0f32 / 16.0f32))
            }
        }
    }

    /// Port of `Ctx::eval_bc7`, applying the guards and error bound to each decoded texel.
    #[inline(always)]
    fn eval_bc7(&self, mut p: Bc7Fast, lim: &Lim) -> Option<f32> {
        let (mask, cut, omin, xa) = (
            self.spec.exact_mask,
            self.spec.cut,
            self.spec.opaque_min,
            self.spec.exact_alpha,
        );
        let mut e = 0u32;
        let mut wrong = 0u32;
        for t in 0..16 {
            let d = p.next();
            let x = &self.px[t];
            if self.opaque && d[3] < omin {
                hit!(Hit::OpaqueReject);
                return None;
            }
            if xa && d[3] != self.alpha_base[t] {
                hit!(Hit::AlphaReject);
                return None;
            }
            if mask != 0 {
                for c in 0..4 {
                    if mask & (1 << c) != 0 && (self.chan_base[c] >> t) & 1 == 1 && d[c] != x[c] {
                        hit!(Hit::ChannelReject);
                        return None;
                    }
                }
            }
            if cut.is_some_and(|cut| (x[3] >= cut) != (d[3] >= cut)) {
                wrong += 1;
                if wrong > self.cut_base as u32 {
                    hit!(Hit::CutReject);
                    return None;
                }
            }
            for c in 0..4 {
                let q = x[c] as i32 - d[c] as i32;
                e += (q * q) as u32;
            }
            if e >= lim.efail {
                hit!(Hit::ErrorPrune);
                return None;
            }
        }
        Some(e as f32 * (0.25f32 / 16.0f32))
    }

    /// Port of `Ctx::eval_bounded`. The integer errors only grow, and the prototype's f32 score is monotone
    /// in error for nonnegative scale. The BC1 and BC3 paths check partial sums at row boundaries.
    #[inline]
    fn eval_bounded(&self, b: &[u8], lim: &Lim, pc: Option<&mut PalCache>) -> Option<f32> {
        match self.kind {
            Kind::Bc7 => {
                let parsed = Bc7Fast::parse(b);
                #[cfg(test)]
                if parsed.is_none() {
                    hit!(Hit::InvalidMode);
                }
                self.eval_bc7(parsed?, lim)
            }
            Kind::Bc1Opaque | Kind::Bc1NoThree => {
                let (pal, three) = pc.expect("BC1 and BC3 units have a palette cache").get(b);
                if three && self.kind == Kind::Bc1NoThree {
                    hit!(Hit::ThreeColorReject);
                    return None;
                }
                let (mut e0, mut e1) = (0u32, 0u32);
                let k = (1.0f32 / 3.0f32) / 16.0f32;
                for (row, pixels) in self.px.as_chunks::<4>().0.iter().enumerate() {
                    for (column, &px) in pixels.iter().enumerate() {
                        let s = decode::bc1_sel(b, row * 4 + column);
                        if three && s == 3 {
                            hit!(Hit::TransparentReject);
                            return None;
                        }
                        let (a, b) = dual_error(px, pal[0][s], pal[1][s]);
                        e0 += a;
                        e1 += b;
                    }
                    if row < 3 && lim.fails(0.5f32 * (e0 as f32 * k + e1 as f32 * k)) {
                        hit!(Hit::ErrorPrune);
                        return None;
                    }
                }
                Some(0.5f32 * (e0 as f32 * k + e1 as f32 * k))
            }
            Kind::Alpha3 => {
                let pal = decode::bc3_alpha_palette(b[0], b[1]);
                let mut e = 0u32;
                let mut wrong = 0u32;
                let cut = self.spec.cut;
                let sel =
                    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) >> 16;
                for row in 0..4 {
                    for t in row * 4..row * 4 + 4 {
                        let v = pal[((sel >> (3 * t)) & 7) as usize];
                        let x = self.px[t][3] as i32 - v as i32;
                        e += (x * x) as u32;
                        if cut.is_some_and(|cut| (self.px[t][3] >= cut) != (v >= cut)) {
                            wrong += 1;
                            if wrong > self.cut_base as u32 {
                                hit!(Hit::CutReject);
                                return None;
                            }
                        }
                    }
                    if e >= lim.efail {
                        hit!(Hit::ErrorPrune);
                        return None;
                    }
                }
                Some(e as f32 * (1.0f32 / 16.0f32))
            }
        }
    }

    /// Port of `Ctx::index_table`, caching the error and guards for every selector of a fixed palette.
    fn index_table(&self, b: &[u8]) -> Option<IndexTable> {
        let mut it = IndexTable {
            err: [[(0, 0); 8]; 16],
            bad: [[false; 8]; 16],
            wrong: [[false; 8]; 16],
            all_bad: false,
        };
        match self.kind {
            Kind::Bc7 => return None,
            Kind::Bc1Opaque | Kind::Bc1NoThree => {
                let (pal, three) = decode::bc1_palettes(b);
                it.all_bad = three && self.kind == Kind::Bc1NoThree;
                for t in 0..16 {
                    for (s, (&nv, &amd)) in pal[0].iter().zip(&pal[1]).enumerate() {
                        it.err[t][s] = dual_error(self.px[t], nv, amd);
                        it.bad[t][s] = three && s == 3;
                    }
                }
            }
            Kind::Alpha3 => {
                let pal = decode::bc3_alpha_palette(b[0], b[1]);
                let cut = self.spec.cut;
                for t in 0..16 {
                    for (s, &alpha) in pal.iter().enumerate() {
                        let x = self.px[t][3] as i32 - alpha as i32;
                        it.err[t][s] = ((x * x) as u32, 0);
                        it.wrong[t][s] =
                            cut.is_some_and(|cut| (self.px[t][3] >= cut) != (alpha >= cut));
                    }
                }
            }
        }
        Some(it)
    }

    /// Port of `Ctx::eval_index`. The table supplies the same errors as decoding the unchanged palette.
    #[inline]
    fn eval_index(&self, it: &IndexTable, b: &[u8], lim: &Lim) -> Option<f32> {
        if it.all_bad {
            return None;
        }
        // Bounded as eval_bounded (exact for the same reason: the sums only grow).
        match self.kind {
            Kind::Bc1Opaque | Kind::Bc1NoThree => {
                let (mut e0, mut e1) = (0u32, 0u32);
                let k = (1.0f32 / 3.0f32) / 16.0f32;
                for row in 0..4 {
                    let byte = b[4 + row];
                    for i in 0..4 {
                        let t = row * 4 + i;
                        let s = ((byte >> (2 * i)) & 3) as usize;
                        if it.bad[t][s] {
                            return None;
                        }
                        e0 += it.err[t][s].0;
                        e1 += it.err[t][s].1;
                    }
                    if row < 3 && lim.fails(0.5f32 * (e0 as f32 * k + e1 as f32 * k)) {
                        return None;
                    }
                }
                Some(0.5f32 * (e0 as f32 * k + e1 as f32 * k))
            }
            _ => {
                let (mut e, mut wrong) = (0u32, 0u32);
                let sel =
                    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) >> 16;
                for row in 0..4 {
                    for t in row * 4..row * 4 + 4 {
                        let s = ((sel >> (3 * t)) & 7) as usize;
                        e += it.err[t][s].0;
                        wrong += it.wrong[t][s] as u32;
                    }
                    if wrong > self.cut_base as u32 || e >= lim.efail {
                        return None;
                    }
                }
                Some(e as f32 * (1.0f32 / 16.0f32))
            }
        }
    }
}

/// The integer RGB error sums used by the prototype's `eval`, `eval_bounded` and `index_table`.
#[inline]
fn dual_error(px: [u8; 4], nv: [i32; 3], amd: [i32; 3]) -> (u32, u32) {
    let (mut nv_error, mut amd_error) = (0, 0);
    for ((p, n), a) in px.into_iter().zip(nv).zip(amd) {
        let x = i32::from(p) - n;
        let y = i32::from(p) - a;
        nv_error += (x * x) as u32;
        amd_error += (y * y) as u32;
    }
    (nv_error, amd_error)
}

/// Where a kind's palette bytes end (index-only candidates start at or after this offset).
/// Port of the prototype's `core::palette_end`.
fn palette_end(kind: Kind) -> usize {
    match kind {
        Kind::Bc7 => usize::MAX,
        Kind::Bc1Opaque | Kind::Bc1NoThree => 4,
        Kind::Alpha3 => 2,
    }
}

type Symbol = [u8; MAXL];
type Source = (Symbol, usize);
type Candidate = (Symbol, u64, Option<usize>, usize);

/// The prototype's `Mru`: one slot's distinct earlier symbols, most recent first.
struct Mru {
    items: [(Symbol, u32); MAX_MRU],
    len: usize,
}

impl Mru {
    const EMPTY: Self = Self {
        items: [([0; MAXL], 0); MAX_MRU],
        len: 0,
    };

    /// Port of `Mru::touch`.
    fn touch(&mut self, b: &[u8], pos: u32, cap: usize) {
        let mut key = [0; MAXL];
        key[..b.len()].copy_from_slice(b);
        let end = if let Some(i) = self.items[..self.len].iter().position(|(k, _)| *k == key) {
            hit!(Hit::MruReuse);
            i
        } else {
            hit!(Hit::MruInsert);
            if self.len == cap {
                hit!(Hit::MruEvict);
            }
            self.len = (self.len + 1).min(cap);
            self.len - 1
        };
        self.items.copy_within(..end, 1);
        self.items[0] = (key, pos);
    }

    fn entries(&self) -> &[(Symbol, u32)] {
        &self.items[..self.len]
    }
}

/// Statistics of one unit.
#[derive(Default, Clone, Copy, Debug)]
pub struct Stats {
    pub symbols: u64,
    pub modified: u64,
    pub evaluated: u64,
}

/// Longest match at each byte of the original symbol, using only sources before the symbol.
#[inline]
fn original_matches(
    blocks: &[u8],
    sp: usize,
    sym: &[u8],
    head: &[u32],
    prev: &[u32],
) -> ([usize; MAXL], [usize; MAXL]) {
    let l = sym.len();
    let mut ml = [0usize; MAXL];
    let mut mp = [0usize; MAXL];
    for i in 0..=l - 4 {
        let lo = (sp + i).saturating_sub(REACH);
        let mut p = head[hash4(&sym[i..i + 4])];
        let mut depth = 0;
        while p != NONE && depth < CHAIN_DEPTH {
            let pu = p as usize;
            if pu < lo {
                hit!(Hit::BeyondReach);
                break;
            }
            let mut k = 0;
            while i + k < l && pu + k < sp && blocks[pu + k] == sym[i + k] {
                k += 1;
            }
            if k >= 4 && k > ml[i] {
                hit!(Hit::OriginalMatch);
                ml[i] = k;
                mp[i] = pu;
                if k == l - i {
                    break;
                }
            }
            p = prev[pu];
            depth += 1;
        }
    }
    (ml, mp)
}

/// Port of the prototype's `core::run_unit`. Optimizes one stream unit in place.
/// Pass one pixel block and pair of scales per encoded block. BC3 and BC7 also take one opaque flag,
/// cut count and channel mask per block. BC1 determines selector legality from the block bytes.
/// The caller discards partially written bytes after cancellation.
pub fn run_unit(
    u: &mut Unit<'_>,
    spec: &Spec,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Stats, Cancelled> {
    if spec.lambda <= 0.0 {
        hit!(Hit::LambdaOff);
        return Ok(Stats::default());
    }
    let slots: &[Slot] = match spec.format {
        Format::Bc1 => &BC1,
        Format::Bc3 => &BC3,
        Format::Bc7 => &BC7,
    };
    let block_bytes = spec.format.block_bytes();
    let total = u.blocks.len();
    assert!(total < u32::MAX as usize && total.is_multiple_of(block_bytes));
    let n_blocks = total / block_bytes;
    assert_eq!(u.px.len(), n_blocks);
    assert_eq!(u.scale.len(), n_blocks);
    let has_guard_baselines = spec.format != Format::Bc1;
    if has_guard_baselines {
        assert_eq!(u.opaque.len(), n_blocks);
        assert_eq!(u.cut_base.len(), n_blocks);
        assert_eq!(u.chan_base.len(), n_blocks);
    }
    let guards = Guards {
        opaque_min: spec.opaque_alpha_min.unwrap_or(0),
        cut: spec.cut,
        exact_mask: spec.exact_mask,
        exact_alpha: spec.exact_alpha,
    };
    let mut head = vec![NONE; 1usize << HASH_BITS];
    let mut prev = vec![NONE; total];
    let mut inserted = 0usize;
    let (k_sources, k_cap) = search_limits(spec.format);
    let mut mrus = [Mru::EMPTY; 2];
    // Dedupe table: stamp per entry so it never needs clearing.
    let mut dedupe = vec![(0u64, 0u32); DEDUPE_ENTRIES];
    let mut stamp: u32 = 0;
    let mut st = Stats::default();
    // The continuation state: source position of the byte after the previous symbol's final match, if it ended there.
    let mut cont: Option<usize> = None;
    let mut order = [(0, 0, 0); MAX_SPANS];
    let mut srcs: [Source; MAX_SOURCES] = [([0; MAXL], 0); MAX_SOURCES];
    let mut palc = matches!(spec.format, Format::Bc1 | Format::Bc3).then(PalCache::new);
    let mut cands: [Candidate; MAX_SOURCES] = [([0; MAXL], 0, None, 0); MAX_SOURCES];
    let mut src_heads = [None; BC7_MAX_SOURCES];

    for bi in 0..n_blocks {
        let (opaque, cut_base, chan_base) = if has_guard_baselines {
            (u.opaque[bi], u.cut_base[bi], u.chan_base[bi])
        } else {
            (false, 0, [0; 4])
        };
        for (si, slot) in slots.iter().enumerate() {
            if st.symbols.is_multiple_of(64) && cancelled() {
                hit!(Hit::Cancelled);
                return Err(Cancelled);
            }
            let sp = bi * block_bytes + slot.off;
            let l = slot.len;
            let mut sym = [0u8; MAXL];
            sym[..l].copy_from_slice(&u.blocks[sp..sp + l]);
            st.symbols += 1;
            stamp = stamp.wrapping_add(1);
            let lo = sp.saturating_sub(REACH);

            let (ml, mp) = original_matches(u.blocks, sp, &sym[..l], &head, &prev);
            // Continuation of the previous symbol's final match into this one.
            let mut c0 = 0usize;
            if let Some(cs) = cont {
                while c0 < l && cs + c0 < sp && u.blocks[cs + c0] == sym[c0] {
                    c0 += 1;
                }
            }
            let Parse {
                f,
                suf,
                tail,
                rate: rate0,
                continuation: tail0,
            } = cost::parse(l, &ml, &mp, c0, cont);

            // The driver slices every input at the same level-block range as u.blocks.
            let blk = bi;
            // `sym` is still the original block here (a block is rewritten only at its own turn). A byte-0 = 0 original
            // decodes as nothing; its alpha base stays 0 (D3D decodes the reserved mode as zeros).
            let mut alpha_base = [0u8; 16];
            if spec.exact_alpha && slot.kind == Kind::Bc7 {
                let mut d = [[0u8; 4]; 16];
                if decode::bc7(&sym[..l], &mut d) {
                    alpha_base = std::array::from_fn(|t| d[t][3]);
                }
            }
            let ctx = Ctx {
                spec: guards,
                kind: slot.kind,
                px: &u.px[blk],
                opaque,
                cut_base,
                chan_base,
                alpha_base,
            };
            let lambda = spec.lambda;
            let scale = u.scale[blk][si];
            let mse0 = ctx.eval(&sym[..l]).unwrap_or_else(|| {
                // The original is always legal: score it without the guards it may fail (only the opaque guard can).
                let relaxed = Ctx {
                    spec: Guards {
                        opaque_min: 0,
                        cut: None,
                        exact_mask: 0,
                        exact_alpha: false,
                    },
                    cut_base: 16,
                    ..ctx
                };
                relaxed.eval(&sym[..l]).unwrap_or(0.0)
            });
            let cur_t = mse0 * scale + bits(rate0) * lambda;
            let thresh = 100.0f32 * mse0.max(1.0f32);
            let mut best_t = cur_t;
            let mut best: Option<([u8; MAXL], Option<usize>)> = None;

            // exact_alpha on BC3: the alpha half is not searched (it stays the original); its bytes still feed the
            // hash chain, the sources and the continuation below, as any unchanged symbol's do.
            if spec.exact_alpha && slot.kind == Kind::Alpha3 {
                hit!(Hit::LockedAlphaSlot);
            } else {
                let it = if palette_end(slot.kind) < l {
                    ctx.index_table(&sym[..l])
                } else {
                    None
                };
                let pend = palette_end(slot.kind);
                // FNV states of the symbol's prefixes: a candidate equals the symbol before its span start `o`, so its
                // hash16 continues from hp[o] (the same byte sequence through the same steps: exact).
                let mut hp = [0u64; MAXL + 1];
                hp[0] = FNV0;
                for i in 0..l {
                    hp[i + 1] = fnv_step(hp[i], sym[i]);
                }
                let cand_hash = |cand: &[u8], o: usize| -> u64 {
                    let mut h = hp[o];
                    for &x in &cand[o..] {
                        h = fnv_step(h, x);
                    }
                    h
                };
                let ef_kind: Option<(f32, u32)> = match slot.kind {
                    Kind::Bc7 => Some((0.25f32 / 16.0f32, EMAX_BC7)),
                    Kind::Alpha3 => Some((1.0f32 / 16.0f32, EMAX_ALPHA)),
                    Kind::Bc1Opaque | Kind::Bc1NoThree => None,
                };
                let mut ef_key = (u32::MAX, u32::MAX);
                let mut ef_val = 0u32;
                let mut try_cand = |cand: &[u8],
                                    h: u64,
                                    head: Option<&Bc7Fast>,
                                    rate: u32,
                                    ntail: Option<usize>,
                                    index_only: bool,
                                    best_t: &mut f32,
                                    best: &mut Option<([u8; MAXL], Option<usize>)>,
                                    st: &mut Stats| {
                    let slot_i = (h as usize) & (DEDUPE_ENTRIES - 1);
                    if dedupe[slot_i] == (h, stamp) {
                        hit!(Hit::Duplicate);
                        return;
                    }
                    dedupe[slot_i] = (h, stamp);
                    st.evaluated += 1;
                    let rl = bits(rate) * lambda;
                    let mut lim = Lim {
                        thresh,
                        scale,
                        rl,
                        best_t: *best_t,
                        efail: u32::MAX,
                    };
                    // efail changes only with the rate or best_t: recomputed then, reused otherwise.
                    if let Some((c, emax)) = ef_kind {
                        if rl.to_bits() != ef_key.0 || best_t.to_bits() != ef_key.1 {
                            ef_key = (rl.to_bits(), best_t.to_bits());
                            ef_val = efail(&lim, c, emax);
                        }
                        lim.efail = ef_val;
                    }
                    let e = if index_only {
                        hit!(Hit::IndexOnly);
                        ctx.eval_index(it.as_ref().unwrap(), cand, &lim)
                    } else if let Some(hd) = head {
                        hit!(Hit::ReuseHeader);
                        // The candidate keeps hd's header bytes (see the caller): hd's parse with its index bits.
                        ctx.eval_bc7(
                            hd.with_indices_of(u128::from_le_bytes(cand[..16].try_into().unwrap())),
                            &lim,
                        )
                    } else {
                        ctx.eval_bounded(cand, &lim, palc.as_mut())
                    };
                    if let Some(mse) = e.filter(|&mse| mse < thresh) {
                        let t = mse * scale + rl;
                        if t < *best_t {
                            hit!(Hit::BetterCandidate);
                            *best_t = t;
                            let mut b = [0u8; MAXL];
                            b[..cand.len()].copy_from_slice(cand);
                            *best = Some((b, ntail));
                        }
                    }
                };
                // The continuation candidates (o = 0) first.
                if let Some(cs) = cont {
                    for len in (4..=l).rev() {
                        if cs + len > sp || cs < lo {
                            continue;
                        }
                        let rate = len as u32 * CONT + suf[len];
                        if bits(rate) * lambda >= best_t {
                            continue;
                        }
                        let src = &u.blocks[cs..cs + len];
                        if src == &sym[..len] {
                            continue;
                        }
                        let mut cand = sym;
                        cand[..len].copy_from_slice(src);
                        let ntail = if len == l { Some(cs + len) } else { tail[len] };
                        let index_only = false; // o = 0 is never index-only
                        hit!(Hit::TryContinuation);
                        let h = cand_hash(&cand[..l], 0);
                        try_cand(
                            &cand[..l],
                            h,
                            None,
                            rate,
                            ntail,
                            index_only,
                            &mut best_t,
                            &mut best,
                            &mut st,
                        );
                    }
                }
                // The (o, len) spans in order of rising rate.
                let order = cost::spans(l, &f, &suf, &mut order);
                let is_bc7 = slot.kind == Kind::Bc7;
                let sym_head = if is_bc7 { Bc7Fast::parse(&sym) } else { None };
                let mut src_heads_ready = false;
                // Most-recent sources first, then spatial neighbours, then whole-symbol-only far sources.
                let mut n_srcs = 0;
                for &(content, pos) in mrus[si].entries().iter().take(k_sources) {
                    if pos as usize >= lo {
                        srcs[n_srcs] = (content, pos as usize);
                        n_srcs += 1;
                    }
                }
                if u.row_blocks > 0 && bi > u.row_blocks {
                    for nb in [
                        bi - u.row_blocks - 1,
                        bi - u.row_blocks,
                        bi - u.row_blocks + 1,
                    ] {
                        let p = nb * block_bytes + slot.off;
                        if p >= lo && p + l <= sp {
                            let mut content = [0; MAXL];
                            content[..l].copy_from_slice(&u.blocks[p..p + l]);
                            if !srcs[..n_srcs].iter().any(|(key, _)| *key == content) {
                                hit!(Hit::SpatialSource);
                                srcs[n_srcs] = (content, p);
                                n_srcs += 1;
                            }
                        }
                    }
                }
                let n_near = n_srcs;
                for &(content, pos) in mrus[si].entries().iter().skip(k_sources) {
                    if pos as usize >= lo {
                        hit!(Hit::FarSource);
                        srcs[n_srcs] = (content, pos as usize);
                        n_srcs += 1;
                    }
                }
                let srcs = &srcs[..n_srcs];
                for &(rate, o, len) in order {
                    if bits(rate) * lambda >= best_t {
                        hit!(Hit::RatePrune);
                        break;
                    }
                    let (o, len) = (o as usize, len as usize);
                    let index_only = it.is_some() && o >= pend;
                    // Build and hash this span's candidates first (independent FNV chains the CPU overlaps), then
                    // dedupe and score them in the same source order as before: exact.
                    let mut n_cands = 0;
                    // The span as a byte mask over the symbol held as a u128 (bytes past l are 0 in both), so a
                    // candidate is one blend: the same bytes as copying the span.
                    let symv = u128::from_le_bytes(sym);
                    let mask = (u128::MAX >> (128 - 8 * len)) << (8 * o);
                    let far_ok = o == 0 && len == l;
                    for (sidx, (content, pos)) in srcs.iter().enumerate() {
                        let pos = *pos;
                        if sidx >= n_near && !far_ok {
                            break;
                        }
                        if is_bc7 && o > 0 && content[0] != sym[0] {
                            hit!(Hit::HeadMismatch);
                            continue;
                        }
                        let srcv = u128::from_le_bytes(*content);
                        if (srcv ^ symv) & mask == 0 {
                            continue;
                        }
                        let cand = ((symv & !mask) | (srcv & mask)).to_le_bytes();
                        let ntail = if o + len == l {
                            Some(pos + o + len)
                        } else {
                            tail[o + len]
                        };
                        cands[n_cands] = (cand, cand_hash(&cand[..l], o), ntail, sidx);
                        n_cands += 1;
                    }
                    // BC7 header reuse (exact): a candidate whose bytes [0, hb) are one parsed block's, hb that block's
                    // header bytes, has that block's mode, partition, rotation and endpoints, so its texels are that
                    // parse with the candidate's index bits. The symbol's own header when the span starts at or after
                    // its header bytes; a source's when the span starts at 0 and covers its header bytes.
                    let sym_hd = if is_bc7 && sym_head.is_some_and(|h| o >= h.header_bytes()) {
                        sym_head.as_ref()
                    } else {
                        None
                    };
                    if is_bc7 && o == 0 && !src_heads_ready {
                        // Parsed on first use (src_parsed), since far sources may be many.
                        src_heads[..srcs.len()].fill(None);
                        src_heads_ready = true;
                    }
                    for (cand, h, ntail, s) in &cands[..n_cands] {
                        let mut hd = sym_hd;
                        if is_bc7 && o == 0 {
                            if let Some(sh) = src_heads[*s]
                                .get_or_insert_with(|| Bc7Fast::parse(&srcs[*s].0))
                                .as_ref()
                                .filter(|h| len >= h.header_bytes())
                            {
                                hd = Some(sh);
                            }
                        }
                        try_cand(
                            &cand[..l],
                            *h,
                            hd,
                            rate,
                            *ntail,
                            index_only,
                            &mut best_t,
                            &mut best,
                            &mut st,
                        );
                    }
                }
            }

            // 3. Apply the choice; update the sources, the hash chain and the continuation.
            if let Some((b, ntail)) = best {
                u.blocks[sp..sp + l].copy_from_slice(&b[..l]);
                st.modified += 1;
                cont = ntail;
            } else {
                cont = tail0;
            }
            mrus[si].touch(&u.blocks[sp..sp + l], sp as u32, k_cap);
            let end = sp + l;
            while inserted + 4 <= end {
                let hh = hash4(&u.blocks[inserted..inserted + 4]);
                prev[inserted] = head[hh];
                head[hh] = inserted as u32;
                inserted += 1;
            }
        }
    }
    Ok(st)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_match_reach_is_measured_from_the_match_start() {
        const SP: usize = 65_536;
        let symbol = [1, 2, 3, 4, 0x10, 0x20, 0x30, 0x40];
        let mut blocks = vec![0; SP + symbol.len()];
        blocks[SP..].copy_from_slice(&symbol);
        let mut head = vec![NONE; 1 << HASH_BITS];
        let prev = vec![NONE; SP];

        // Hand values: at i = 4, source 5 is at offset 65,535 (four literals and one match).
        // Source 4 is at offset 65,536, so all eight bytes must be priced as literals.
        for (source, expected_len, expected_bits) in [(5, 4, 56.0), (4, 0, 64.0)] {
            blocks[4..9].fill(0);
            blocks[source..source + 4].copy_from_slice(&symbol[4..]);
            head[hash4(&symbol[4..])] = source as u32;
            let (lengths, positions) = original_matches(&blocks, SP, &symbol, &head, &prev);
            let parsed = cost::parse(symbol.len(), &lengths, &positions, 0, None);
            assert_eq!(
                f64::from(parsed.rate) / 255.0,
                expected_bits,
                "source position {source}: match length {} at byte 4",
                lengths[4]
            );
            assert_eq!(lengths[4], expected_len);
        }
    }

    #[test]
    fn only_bc1_and_bc3_units_allocate_a_palette_cache() {
        let allocations = || {
            crate::hits::counts()
                .into_iter()
                .find_map(|(hit, count)| matches!(hit, Hit::PaletteCacheAlloc).then_some(count))
                .unwrap()
        };
        for (format, expected) in [(Format::Bc7, 0), (Format::Bc1, 1), (Format::Bc3, 1)] {
            let mut block = [0; 16];
            let mut unit = Unit {
                blocks: &mut block[..format.block_bytes()],
                px: &[[[0, 0, 0, 255]; 16]],
                scale: &[[1.0, 1.0]],
                opaque: &[true],
                cut_base: &[0],
                chan_base: &[[0; 4]],
                row_blocks: 0,
            };
            let spec = Spec {
                format,
                lambda: 1.0,
                opaque_alpha_min: None,
                cut: None,
                exact_mask: 0,
                exact_alpha: false,
            };
            let before = allocations();
            run_unit(&mut unit, &spec, &|| false).unwrap();
            assert_eq!(allocations() - before, expected, "{format:?}");
        }
    }
}
