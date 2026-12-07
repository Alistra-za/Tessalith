//! Value and HDR errors for a 4 × 4 unsigned BC6H block.

use std::ops::Add;
use std::sync::OnceLock;

#[cfg(test)]
use super::search::Mutation;
use crate::{h2f, Rgb};

#[cfg(feature = "test-hooks")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueAccumulator {
    /// Exact u128 sum on the value grid.
    Grid,
    /// Exact six-limb sum for off-grid values.
    Wide,
}

/// How often the Grid pre-select (`InRange::select`) took its exact slow path.
#[cfg(any(test, feature = "test-hooks"))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PreselectCounts {
    /// `InRange::select` calls.
    pub selects: u64,
    /// Calls with a candidate besides the double winner.
    pub slow: u64,
    /// Exact u128 texel scores those calls made.
    pub exact_scores: u64,
}

#[cfg(any(test, feature = "test-hooks"))]
impl std::ops::AddAssign for PreselectCounts {
    fn add_assign(&mut self, other: Self) {
        self.selects += other.selects;
        self.slow += other.slow;
        self.exact_scores += other.exact_scores;
    }
}

/// Test switches and counters for `Metric::select`; zero-sized in production.
#[derive(Default)]
pub struct SelectHooks {
    #[cfg(test)]
    pub(super) mutation: Option<Mutation>,
    #[cfg(any(test, feature = "test-hooks"))]
    pub(super) counts: PreselectCounts,
}

#[cfg(test)]
impl SelectHooks {
    fn tie_le(&self) -> bool {
        self.mutation == Some(Mutation::TieLe)
    }
}

/// The first entry with the least exact error and that error.
fn first_least<M: Metric + ?Sized>(
    metric: &M,
    s: &M::SrcPre,
    entries: &[M::DecPre],
    #[cfg(test)] tie_le: bool,
) -> (u8, M::Err) {
    let mut best = (0u8, metric.texel(s, &entries[0]));
    for (k, prepared) in entries.iter().enumerate().skip(1) {
        let e = metric.texel(s, prepared);
        let better = e < best.1;
        #[cfg(test)]
        let better = if tie_le { e <= best.1 } else { better };
        if better {
            best = (k as u8, e);
        }
    }
    best
}

/// Error terms prepared for candidate re-indexing.
pub trait Metric {
    #[cfg(feature = "test-hooks")]
    const VALUE_ACCUMULATOR: Option<ValueAccumulator> = None;

    type Src: Copy;
    type SrcPre: Copy;
    type DecPre: Copy + Default;
    type Err: Copy + PartialOrd + Default + Add<Output = Self::Err> + std::fmt::Debug;

    fn src_pre(&self, s: &Self::Src) -> Self::SrcPre;
    fn dec_pre(&self, d: &Rgb) -> Self::DecPre;
    fn texel(&self, s: &Self::SrcPre, d: &Self::DecPre) -> Self::Err;

    fn better(&self, new: Self::Err, old: Self::Err) -> bool;

    /// The palette entry with the least error for one texel, the lowest index among equal errors, and that error.
    fn select(
        &self,
        s: &Self::SrcPre,
        entries: &[Self::DecPre],
        hooks: &mut SelectHooks,
    ) -> (u8, Self::Err) {
        let _ = &hooks;
        first_least(
            self,
            s,
            entries,
            #[cfg(test)]
            hooks.tie_le(),
        )
    }

    /// `select` scored exhaustively: the reference for the Grid pre-select.
    #[cfg(test)]
    fn select_exhaustive(&self, s: &Self::SrcPre, entries: &[Self::DecPre]) -> (u8, Self::Err) {
        first_least(self, s, entries, false)
    }

    #[cfg(any(test, feature = "test-hooks"))]
    fn block(&self, src: &[Self::Src; 16], dec: &[Rgb; 16]) -> Self::Err {
        let prepared = src.each_ref().map(|s| self.src_pre(s));
        self.block_pre(&prepared, dec)
    }

    /// Score a decode against the source terms already prepared for this block.
    fn block_pre(&self, src: &[Self::SrcPre; 16], dec: &[Rgb; 16]) -> Self::Err {
        let errors = std::array::from_fn(|t| self.texel(&src[t], &self.dec_pre(&dec[t])));
        fold(&errors)
    }
}

/// Sum cached texel errors with the same association as a full block score.
pub fn fold<E: Copy + Default + Add<Output = E>>(errors: &[E; 16]) -> E {
    let mut acc = E::default();
    for &error in errors {
        acc = acc + error;
    }
    acc
}

const TWO_POW_32: f64 = 4_294_967_296.0;

fn scale_source(s: &[f32; 3]) -> [f32; 3] {
    s.map(|v| v * 255.0)
}

fn scale_decode(d: &Rgb) -> [f32; 3] {
    d.map(|h| h2f(h).max(0.0) * 255.0)
}

/// Scaled value references and the accumulator to use for the entire block.
pub enum PreparedValue {
    Grid([[f32; 3]; 16]),
    Wide([[f32; 3]; 16]),
}

/// Prepare clamped stored RGB before half rounding and choose the metric once.
pub fn prepare_value(src: &[[f32; 3]; 16]) -> PreparedValue {
    let scaled = src.each_ref().map(scale_source);
    if scaled
        .iter()
        .flatten()
        .all(|&v| (f64::from(v) * TWO_POW_32).fract() == 0.0)
    {
        PreparedValue::Grid(scaled)
    } else {
        PreparedValue::Wide(scaled)
    }
}

/// Scale stored RGB into texel-major RGB, if every value lies on the value grid.
/// Sources off the 2^-32 grid after scaling use the Wide Rust search.
pub fn value_grid_source(src: &[[f32; 3]; 16]) -> Option<[f32; 48]> {
    let PreparedValue::Grid(scaled) = prepare_value(src) else {
        return None;
    };
    Some(std::array::from_fn(|i| scaled[i / 3][i % 3]))
}

/// Grid value metric. A scaled finite unsigned half is a multiple of 2^-24
/// (its significand times 255 fits in f32). With a scaled reference on the
/// 2^-32 grid, the subtraction stays on that grid: if f32 spacing is finer,
/// the exact difference is representable, and otherwise rounding stays on it.
/// The largest difference is 65_504 * 255 < 2^24. In 2^-32 units its magnitude
/// is below 2^56, so 48 squares fit below 2^118 in units of 2^-64.
pub struct InRange;

impl Metric for InRange {
    #[cfg(feature = "test-hooks")]
    const VALUE_ACCUMULATOR: Option<ValueAccumulator> = Some(ValueAccumulator::Grid);

    type Src = [f32; 3];
    type SrcPre = [f32; 3];
    type DecPre = [f32; 3];
    type Err = u128;

    fn src_pre(&self, s: &Self::Src) -> Self::SrcPre {
        scale_source(s)
    }

    fn dec_pre(&self, d: &Rgb) -> Self::DecPre {
        scale_decode(d)
    }

    fn texel(&self, s: &Self::SrcPre, d: &Self::DecPre) -> Self::Err {
        let mut acc = 0;
        for c in 0..3 {
            let diff = s[c] - d[c];
            let scaled = f64::from(diff) * TWO_POW_32;
            let units = scaled as i64;
            debug_assert_eq!(units as f64, scaled);
            let magnitude = u128::from(units.unsigned_abs());
            acc += magnitude * magnitude;
        }
        acc
    }

    fn better(&self, new: Self::Err, old: Self::Err) -> bool {
        new < old
    }

    fn select(
        &self,
        s: &Self::SrcPre,
        entries: &[Self::DecPre],
        hooks: &mut SelectHooks,
    ) -> (u8, Self::Err) {
        let _ = &hooks;
        #[cfg(test)]
        if hooks.tie_le() {
            return first_least(self, s, entries, true);
        }
        let mut sums = [0.0; 16];
        let mut w = 0;
        for (k, d) in entries.iter().enumerate() {
            sums[k] = double_sum(s, d);
            if sums[k] < sums[w] {
                w = k;
            }
        }
        // Each sum is within two roundings of its exact error, so the exact winner's sum lies at most 4 representable
        // doubles above the double winner's; 8 doubles that margin. A later entry with the winner's decode has its
        // error and a higher index, so it can never be picked.
        let limit = sums[w].to_bits() + 8;
        let twin = |d: &[f32; 3]| {
            #[cfg(test)]
            if hooks.mutation == Some(Mutation::DuplicateRedOnly) {
                return d[0].to_bits() == entries[w][0].to_bits();
            }
            d.map(f32::to_bits) == entries[w].map(f32::to_bits)
        };
        let mut candidates = 0u16;
        for (k, d) in entries.iter().enumerate() {
            if k != w && sums[k].to_bits() <= limit && !(k > w && twin(d)) {
                candidates |= 1 << k;
            }
        }
        #[cfg(test)]
        if hooks.mutation == Some(Mutation::NoFallback) {
            candidates = 0;
        }
        #[cfg(any(test, feature = "test-hooks"))]
        {
            hooks.counts.selects += 1;
            hooks.counts.slow += u64::from(candidates != 0);
            hooks.counts.exact_scores += 1 + u64::from(candidates.count_ones());
        }
        if candidates == 0 {
            return (w as u8, self.texel(s, &entries[w]));
        }
        // Slow path: the exact first-of-least over the winner and its candidates, in index order.
        candidates |= 1 << w;
        let mut best: Option<(u8, u128)> = None;
        while candidates != 0 {
            let k = candidates.trailing_zeros() as usize;
            candidates &= candidates - 1;
            let e = self.texel(s, &entries[k]);
            if best.is_none_or(|(_, least)| e < least) {
                best = Some((k as u8, e));
            }
        }
        best.expect("the winner is scored")
    }
}

/// The pre-select's double error: the f32 differences widened to f64, squared and summed as `(R + G) + B`, the order
/// the kernel pins. A Grid difference has at most 24 significant bits, so each square is exact and only the two
/// additions round.
fn double_sum(s: &[f32; 3], d: &[f32; 3]) -> f64 {
    let square = |c: usize| {
        let diff = f64::from(s[c] - d[c]);
        diff * diff
    };
    (square(0) + square(1)) + square(2)
}

/// Exact off-grid square-sum in units of 2^-298. Limbs run from most to
/// least significant so derived ordering compares the full integer.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct WideError([u64; 6]);

impl WideError {
    fn add_square(&mut self, diff: f32) {
        // Ignore the sign when squaring. Subnormals have no implicit bit and
        // share the 2^-149 scale of the smallest normal's significand.
        let bits = diff.to_bits();
        let exponent = (bits >> 23) & 0xff;
        let fraction = bits & 0x7f_ffff;
        let significand = u64::from(fraction | if exponent == 0 { 0 } else { 1 << 23 });
        let shift = 2 * (exponent.max(1) as usize - 1);
        let mut term = u128::from(significand * significand) << (shift % 64);
        // 48 differences below 2^24 need at most 298 + 48 + 6 = 352 bits.
        let end = self.0.len() - shift / 64;
        for limb in self.0[..end].iter_mut().rev() {
            if term == 0 {
                break;
            }
            let sum = u128::from(*limb) + u128::from(term as u64);
            *limb = sum as u64;
            term = (term >> 64) + (sum >> 64);
        }
        debug_assert_eq!(term, 0);
    }
}

impl Add for WideError {
    type Output = Self;

    fn add(mut self, rhs: Self) -> Self {
        let mut carry = 0;
        for (left, right) in self.0.iter_mut().rev().zip(rhs.0.into_iter().rev()) {
            let sum = u128::from(*left) + u128::from(right) + carry;
            *left = sum as u64;
            carry = sum >> 64;
        }
        debug_assert_eq!(carry, 0);
        self
    }
}

/// Value metric for a block with an off-grid scaled reference.
pub struct WideValue;

impl Metric for WideValue {
    #[cfg(feature = "test-hooks")]
    const VALUE_ACCUMULATOR: Option<ValueAccumulator> = Some(ValueAccumulator::Wide);

    type Src = [f32; 3];
    type SrcPre = [f32; 3];
    type DecPre = [f32; 3];
    type Err = WideError;

    fn src_pre(&self, s: &Self::Src) -> Self::SrcPre {
        scale_source(s)
    }

    fn dec_pre(&self, d: &Rgb) -> Self::DecPre {
        scale_decode(d)
    }

    fn texel(&self, s: &Self::SrcPre, d: &Self::DecPre) -> Self::Err {
        let mut error = WideError::default();
        for c in 0..3 {
            error.add_square(s[c] - d[c]);
        }
        error
    }

    fn better(&self, new: Self::Err, old: Self::Err) -> bool {
        new < old
    }
}

const MIN_EXPOSURE: i32 = -6;
const MAX_EXPOSURE: i32 = 6;
const EXPOSURES: usize = 13;
const HALVES: usize = 0x7c00;
const TWO_POW_M40: f64 = 1.0 / 1_099_511_627_776.0;

type Tones = [f64; EXPOSURES];
static TONE_TABLE: OnceLock<Vec<Tones>> = OnceLock::new();

/// The trial rtables formula for mPSNR at exposure c.
fn tone(v: f32, c: i32) -> f64 {
    let s = 2f64.powi(c);
    let t = |v: f32| (255.0 * ((v as f64).max(0.0) * s).powf(1.0 / 2.2)).clamp(0.0, 255.0);
    t(v)
}

/// Half-major HDR tone table for finite unsigned binary16, with exposures -6 through 6.
pub fn tone_table() -> &'static [[f64; 13]] {
    TONE_TABLE.get_or_init(|| {
        let mut table = vec![[0.0; EXPOSURES]; HALVES];
        for c in MIN_EXPOSURE..=MAX_EXPOSURE {
            for (half, scores) in table.iter_mut().enumerate() {
                scores[(c - MIN_EXPOSURE) as usize] = tone(h2f(half as u16), c);
            }
        }
        table
    })
}

/// Serialize the live HDR tones as exposure-major little-endian f64 bytes.
#[cfg(feature = "test-hooks")]
pub fn tone_table_bytes() -> Vec<u8> {
    let table = tone_table();
    let mut bytes = Vec::with_capacity(EXPOSURES * HALVES * std::mem::size_of::<f64>());
    for exposure in 0..EXPOSURES {
        for scores in table {
            bytes.extend_from_slice(&scores[exposure].to_le_bytes());
        }
    }
    bytes
}

/// mPSNR error over exposures -6 through 6.
pub struct Hdr {
    // Half-major for contiguous copies when preparing source or palette entries.
    tones: &'static [Tones],
}

impl Hdr {
    /// Construct the metric, initializing the process-wide tones on first use.
    pub fn new() -> Self {
        Self {
            tones: tone_table(),
        }
    }
}

impl Default for Hdr {
    fn default() -> Self {
        Self::new()
    }
}

impl Metric for Hdr {
    type Src = Rgb;
    type SrcPre = [Tones; 3];
    type DecPre = [Tones; 3];
    type Err = f64;

    fn src_pre(&self, s: &Rgb) -> Self::SrcPre {
        s.map(|h| self.tones[usize::from(h)])
    }

    fn dec_pre(&self, d: &Rgb) -> Self::DecPre {
        self.src_pre(d)
    }

    fn texel(&self, s: &Self::SrcPre, d: &Self::DecPre) -> Self::Err {
        let mut acc = 0.0;
        for exposure in 0..EXPOSURES {
            for channel in 0..3 {
                let diff = s[channel][exposure] - d[channel][exposure];
                acc += diff * diff;
            }
        }
        acc
    }

    /// The relative margin exceeds the f64 summation error of 624 terms.
    fn better(&self, new: Self::Err, old: Self::Err) -> bool {
        new < old && new <= old * (1.0 - TWO_POW_M40)
    }
}

#[cfg(test)]
mod tests;
