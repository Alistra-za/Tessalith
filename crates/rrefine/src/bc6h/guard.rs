//! HDR peak qualification and final candidate admission (BM-C10).
use crate::{h2f, Rgb};

/// Luminance in the trial's f32 multiply and addition order.
fn lum([r, g, b]: Rgb) -> f32 {
    0.2126_f32 * h2f(r) + 0.7152_f32 * h2f(g) + 0.0722_f32 * h2f(b)
}

/// The peak luminance denominator for an unpadded mip of canonical RGBA halves.
/// `width` is the nonzero row width in texels. Checks cancellation before each row.
pub fn mip_peak(
    rgba: &[[u16; 4]],
    width: usize,
    mut cancelled: impl FnMut() -> bool,
) -> Option<f32> {
    let mut peak = 0.0_f32;
    for row in rgba.chunks(width) {
        if cancelled() {
            return None;
        }
        for &[r, g, b, _] in row {
            peak = peak.max(lum([r, g, b]));
        }
    }
    Some(peak.max(1e-9))
}

fn floored_log_mean(luminance: &[f32; 16]) -> f32 {
    let peak = luminance.iter().copied().fold(-1.0_f32, f32::max);
    let floor = (peak * 2_f32.powi(-12)).max(1e-6);
    let mut log_sum = 0.0_f32;
    for &value in luminance {
        log_sum += value.max(floor).max(1e-6).ln();
    }
    log_sum / 16.0
}

fn qualifies(luminance: &[f32; 16]) -> u16 {
    let log_mean = floored_log_mean(luminance);
    let threshold = 32.0_f32.ln();
    let mut mask = 0_u16;
    for (texel, &value) in luminance.iter().enumerate() {
        if value.max(1e-6).ln() - log_mean >= threshold {
            mask |= 1 << texel;
        }
    }
    mask
}

/// One bit per qualifying source texel, in raster order.
pub fn peak_qmask(src: &[Rgb; 16]) -> u16 {
    qualifies(&src.map(lum))
}

/// Luminance floors taken from the source and original ISPC decode.
#[derive(Clone, Copy, Debug)]
pub struct PeakGuard {
    floor: [f32; 16],
    qmask: u16,
    max_floor: f32,
}

impl PeakGuard {
    /// Qualify texels and capture both floors once, before searching candidates.
    /// `image_peak` is the source mip peak with the scorer's denominator floor.
    pub fn new(src: &[Rgb; 16], ispc_dec: &[Rgb; 16], image_peak: f32) -> Self {
        let source_lum = src.map(lum);
        let qmask = qualifies(&source_lum);
        Self::from_mask(&source_lum, ispc_dec, qmask, image_peak)
    }

    fn from_mask(
        source_lum: &[f32; 16],
        ispc_dec: &[Rgb; 16],
        qmask: u16,
        image_peak: f32,
    ) -> Self {
        let mut base_peak = 0.0_f32;
        let floor = std::array::from_fn(|texel| {
            let base = lum(ispc_dec[texel]);
            base_peak = base_peak.max(base);
            if qmask & (1 << texel) != 0 {
                base.min(source_lum[texel])
            } else {
                0.0
            }
        });
        Self {
            floor,
            qmask,
            max_floor: base_peak.min(image_peak),
        }
    }

    /// One bit per qualifying source texel, in raster order.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn qmask(&self) -> u16 {
        self.qmask
    }

    /// Keep every qualifying texel and the block maximum at or above their floors.
    pub fn admits(&self, dec: &[Rgb; 16]) -> bool {
        let mut peak = 0.0_f32;
        for (texel, &rgb) in dec.iter().enumerate() {
            let value = lum(rgb);
            if self.qmask & (1 << texel) != 0 && value < self.floor[texel] {
                return false;
            }
            peak = peak.max(value);
        }
        peak >= self.max_floor
    }
}

/// Per-texel and block luminance floors for the supplied qualification mask.
#[cfg(any(test, feature = "test-hooks"))]
pub fn guard_floors(
    src: &[Rgb; 16],
    dec: &[Rgb; 16],
    qmask: u16,
    mip_peak: f32,
) -> ([f32; 16], f32) {
    let guard = PeakGuard::from_mask(&src.map(lum), dec, qmask, mip_peak);
    (guard.floor, guard.max_floor)
}

#[cfg(test)]
mod tests;
