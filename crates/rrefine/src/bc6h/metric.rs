//! Value and HDR errors for a 4 × 4 unsigned BC6H block.

use std::ops::Add;
use std::sync::OnceLock;

use crate::{h2f, Rgb};

#[cfg(feature = "test-hooks")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueAccumulator {
    /// Exact u128 sum on the value grid.
    Grid,
    /// Exact six-limb sum for off-grid values.
    Wide,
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
