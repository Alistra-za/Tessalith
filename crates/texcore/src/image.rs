use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Round a stored value to the nearest 8-bit code, clamping to `[0, 1]` first.
/// NaN maps to 0.
#[inline]
pub fn code8(v: f32) -> u8 {
    // `f32::round` is a library call on baseline x86-64, and `as` checks for overflow. Adding 2^23 leaves the nearest
    // whole number, ties to even, in the low mantissa bits; a tie that went down is moved up. Exact for 0..=255.
    const SHIFT: f32 = 8_388_608.0;
    let x = if v > 0.0 { v } else { 0.0 };
    let x = if x < 1.0 { x } else { 1.0 } * 255.0;
    let shifted = x + SHIFT;
    (shifted.to_bits() + u32::from(x - (shifted - SHIFT) >= 0.5)) as u8
}

/// The widest spread, in 8-bit codes, that still counts as one value (Note FM36).
pub const FLAT_CODES: i32 = 4;

/// Bit order for [`differing_pairs`], RGB pairs first.
pub const CHANNEL_PAIRS: [(usize, usize); 6] = [(0, 1), (0, 2), (1, 2), (0, 3), (1, 3), (2, 3)];

/// Accumulate channel pairs that differ by more than four codes anywhere. EXR straight
/// samples are available only before un-premultiplication, so both reads use this rule.
#[inline]
pub fn differing_pairs(mut differing_pairs: u8, code: &[[u8; 4]]) -> u8 {
    if differing_pairs == 0b11_1111 {
        return differing_pairs;
    }
    let mut largest = [0u8; 6];
    for c in code {
        for (i, (a, b)) in CHANNEL_PAIRS.into_iter().enumerate() {
            largest[i] = largest[i].max(c[a].abs_diff(c[b]));
        }
    }
    for (i, d) in largest.into_iter().enumerate() {
        differing_pairs |= u8::from(d > FLAT_CODES as u8) << i;
    }
    differing_pairs
}

/// Float RGBA image, row-major. Values are in the stage's own domain (stored, linear light, vector, …).
#[derive(Debug, Clone, PartialEq)]
pub struct Rgba32F {
    pub width: u32,
    pub height: u32,
    pub px: Vec<[f32; 4]>,
}

impl Rgba32F {
    #[inline]
    pub fn new(width: u32, height: u32, fill: [f32; 4]) -> Self {
        Rgba32F {
            width,
            height,
            px: vec![fill; (width as usize) * (height as usize)],
        }
    }
    #[inline]
    pub fn at(&self, x: u32, y: u32) -> [f32; 4] {
        self.px[(y * self.width + x) as usize]
    }
    #[inline]
    pub fn at_mut(&mut self, x: u32, y: u32) -> &mut [f32; 4] {
        &mut self.px[(y * self.width + x) as usize]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SourceInfo {
    pub bit_depth: u8,
    pub channels: u8,
    pub has_alpha: bool,
    pub is_float: bool,
    /// A BC6H or RGBA16F DDS input (Note NC3, P4): half floats a texture stored, not linear light, so on a non-PBR
    /// colour sub-type they are read as sRGB-encoded values. False for every other source, RGBA32F DDS included.
    #[serde(default)]
    pub stored_half: bool,
    /// The pixels differ from a plain read of the samples, which is what 3.6 and earlier made of the file: turned by
    /// its orientation tag, or a TIFF's colour divided by its associated alpha (Note SD2).
    #[serde(default)]
    pub reread: bool,
}

/// Rec. 709 luma of a texel (a packed channel's `LUMA_CHANNEL`, `helper.read = luma`, `channels.grayscale_source`).
#[inline]
pub fn luma(q: &[f32; 4]) -> f32 {
    luma_rgb(q[0], q[1], q[2])
}

/// Rec. 709 luma of three channels. The BC6H peak check, the validator and the analyser share it; the operand
/// order is part of the float result.
#[inline]
pub fn luma_rgb(r: f32, g: f32, b: f32) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// The largest power of two ≤ `v` (`v` ≥ 1).
fn floor_pow2(v: u64) -> u64 {
    1 << v.ilog2()
}

/// The power-of-two size of a `w`×`h` image (spec B4). The longer side L rounds up to the next power of two when it
/// is within 5 % of it, else down. The shorter side is first scaled with it (Ss = S × L' / L), then rounds up when
/// within 15 % of the next power of two, else down (owner, 2026-11-02: 1024×768 becomes 1024×512, 2000×900 becomes
/// 2048×1024); never below 1. Axes keep their orientation.
pub fn pot_dims((w, h): (u32, u32)) -> (u32, u32) {
    let (l, s) = (u64::from(w.max(h).max(1)), u64::from(w.min(h).max(1)));
    let lp = if l.is_power_of_two() {
        l
    } else {
        let down = floor_pow2(l);
        if 100 * l >= 95 * 2 * down {
            2 * down
        } else {
            down
        }
    };
    // Ss = num / den, compared in integers.
    let (num, den) = (s * lp, l);
    let sp = if num < den {
        1
    } else {
        let down = floor_pow2(num / den);
        if down * den == num || 100 * num < 85 * 2 * down * den {
            down
        } else {
            2 * down
        }
    };
    let (lp, sp) = (lp as u32, sp as u32);
    if w >= h {
        (lp, sp)
    } else {
        (sp, lp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pair_maxima_keep_earlier_bits_and_include_the_block_tail() {
        let mut bits = 0;
        for (i, (a, b)) in [(0, 1), (0, 2), (1, 2), (0, 3), (1, 3), (2, 3)]
            .into_iter()
            .enumerate()
        {
            let mut block = [[100; 4]; 253];
            block[0] = [96, 100, 97, 99];
            let at = [1, 252, 15, 16, 240, 72][i];
            block[at][a] = 103;
            block[at][b] = 98;
            bits = differing_pairs(bits, &block);
            assert_eq!(bits, (1 << (i + 1)) - 1);
        }
        assert_eq!(differing_pairs(bits, &[]), 0b11_1111);
    }

    /// Pin: operand order decides the float bits (the 16288.79 triple differs when the sum is reordered).
    #[test]
    fn luma_rgb_is_the_old_expression_bit_for_bit() {
        for (r, g, b) in [
            (-0.0f32, -0.0, -0.0),
            (65504.0, 65504.0, 65504.0),
            (65504.0, 0.1, 1e-3),
            (16288.79, -7254.173, 46.70107),
            (f32::MIN_POSITIVE, 0.5, 1.0),
            (f32::NAN, 0.5, 0.25),
            (f32::INFINITY, 1.0, 0.0),
        ] {
            let want = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let got = luma_rgb(r, g, b);
            if want.is_nan() {
                assert!(got.is_nan());
            } else {
                assert_eq!(got.to_bits(), want.to_bits(), "{r} {g} {b}");
            }
            let wrapped = luma(&[r, g, b, 1.0]);
            if want.is_nan() {
                assert!(wrapped.is_nan());
            } else {
                assert_eq!(wrapped.to_bits(), want.to_bits(), "luma {r} {g} {b}");
            }
        }
    }

    #[test]
    fn indexing_is_row_major() {
        let mut img = Rgba32F::new(3, 2, [0.0; 4]);
        *img.at_mut(2, 1) = [1.0, 0.5, 0.25, 1.0];
        assert_eq!(img.px[5], [1.0, 0.5, 0.25, 1.0]);
        assert_eq!(img.at(2, 1)[1], 0.5);
    }

    /// Note FM29 (spec B4): the long side rounds up within 5 %, the short side at its scale within 15 %.
    #[test]
    fn pot_rule_examples() {
        for ((w, h), out) in [
            ((1000, 1000), (1024, 1024)),
            ((2000, 1000), (2048, 1024)),
            ((2000, 900), (2048, 1024)),
            ((4096, 1000), (4096, 1024)),
            ((900, 900), (512, 512)),
            ((973, 973), (1024, 1024)),
            ((972, 972), (512, 512)),
            ((1024, 768), (1024, 512)),
            ((768, 1024), (512, 1024)),
            ((1024, 880), (1024, 1024)),
            ((1024, 860), (1024, 512)),
            ((3, 5), (2, 4)),
            ((4096, 1), (4096, 1)),
            ((1, 1), (1, 1)),
            ((512, 256), (512, 256)),
        ] {
            assert_eq!(pot_dims((w, h)), out, "{w}x{h}");
        }
        // The short side scales below 1: it stays 1.
        assert_eq!(pot_dims((4000, 1)), (4096, 1));
        assert_eq!(pot_dims((900, 1)), (512, 1));
    }
}
