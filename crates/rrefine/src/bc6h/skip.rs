//! Which blocks of a BC6H Max mip run the re-pick (plan D8, the combo trial's `--skip-rel 0.5`): a block whose base
//! error is below half the mean over the mip's eligible blocks keeps only the sweeps.
//!
//! Runs once per block of every re-picking mip, before the refine: no allocation.

use super::block::{decode, unpack};
use super::metric::{prepare_value, Hdr, InRange, Metric, PreparedValue};
use crate::Rgb;

/// The Grid error's unit is 2^-64 (squared 2^-32 differences).
const TWO_POW_64: f64 = 18_446_744_073_709_551_616.0;
/// Value terms per block: 16 texels x 3 channels.
const VALUE_TERMS: f64 = 48.0;
/// HDR terms per block: 16 texels x 13 exposures x 3 channels.
const HDR_TERMS: f64 = 624.0;
/// The trial's `skip-rel`.
const SKIP_REL: f64 = 0.5;

/// The base's MaxValue block error as the mean squared 8-bit error per channel sample. `None` when the base does not
/// unpack or the source is off the value grid (Wide): such a block never re-picks and stays out of the mean.
pub fn value_natural(src: &[[f32; 3]; 16], base: &[u8; 16]) -> Option<f64> {
    let model = unpack(base).ok()?;
    let PreparedValue::Grid(scaled) = prepare_value(src) else {
        return None;
    };
    Some(InRange.block_pre(&scaled, &decode(&model)) as f64 / TWO_POW_64 / VALUE_TERMS)
}

/// The base's MaxPeak block error as the mean squared tone difference per exposure and channel. `None` when the base
/// does not unpack. `src` holds canonical finite halves (each at most `0x7BFF`, as `refine_hdr_block` takes them); a
/// larger half reads past the tone table and panics.
pub fn hdr_natural(src: &[Rgb; 16], base: &[u8; 16]) -> Option<f64> {
    let model = unpack(base).ok()?;
    let metric = Hdr::new();
    let prepared = src.map(|rgb| metric.src_pre(&rgb));
    Some(metric.block_pre(&prepared, &decode(&model)) / HDR_TERMS)
}

/// Half the mean of the mip's naturals in raster order, summed one by one in that order; `None` entries are left out.
/// 0 when no block is eligible.
pub fn skip_threshold(naturals: impl Iterator<Item = Option<f64>>) -> f64 {
    let (mut sum, mut n) = (0.0_f64, 0_u64);
    for natural in naturals.flatten() {
        sum += natural;
        n += 1;
    }
    if n == 0 {
        0.0
    } else {
        SKIP_REL * (sum / n as f64)
    }
}

/// Whether a block skips the re-pick (the kernel's `no_repick` flag): no natural, or a natural strictly below the
/// threshold. A block at the threshold re-picks.
pub fn skips_repick(natural: Option<f64>, threshold: f64) -> bool {
    natural.is_none_or(|natural| natural < threshold)
}

#[cfg(test)]
mod tests;
