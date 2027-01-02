//! Analyse (spec §5.1): statistics used by suggestions, warnings and validation.
//!
//! One pass over the float image, no allocation beyond the result. Every
//! "code" comparison is made on the nearest 8-bit code ([`code8`]) so the
//! thresholds match what an 8-bit viewer of the same data would see.
use crate::checks::CheckStats;
use crate::image::{Rgba32F, SourceInfo};
use crate::presets::AlphaContent;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Minimum, maximum and mean of one channel, in the source's own value domain.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChannelStats {
    pub min: f32,
    pub max: f32,
    pub mean: f64,
}

/// Pixel counts by 8-bit alpha code. `le5` and `ge250` are cumulative bands
/// (they include the 0 and 255/254 codes respectively).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AlphaHistogram {
    pub eq255: u64,
    pub eq0: u64,
    pub le5: u64,
    pub ge250: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Analysis {
    // A lazy preset fact, stored separately in the cache header, never part of the public analysis report.
    #[serde(skip)]
    pub(crate) trial: Option<crate::closer::Trial>,
    // Keep both storage choices when the shader changes the type after pass one.
    #[serde(skip)]
    pub(crate) other_trial: Option<crate::closer::Trial>,
    pub width: u32,
    pub height: u32,
    pub is_pot: bool,
    /// R, G, B, A.
    pub channels: [ChannelStats; 4],
    /// Alpha class. `Constant255` includes near-opaque alpha and a few stray low texels (see [`NEAR_OPAQUE_ALPHA`],
    /// [`ALPHA_SPECK_SHARE`]).
    pub alpha: AlphaContent,
    pub alpha_hist: AlphaHistogram,
    /// R, G and B agree within 4/255 for every pixel.
    pub grayscale: bool,
    /// RG, RB, GB, RA, GA, BA. A bit is set if some pixel differs by more than 4 codes (Note TI4).
    pub differing_pairs: u8,
    /// Share of pixels whose alpha code is not 255.
    pub non_white_share: f64,
    /// Predicted 1x1 alpha (box average of the base).
    pub mean_alpha: f64,
    /// Mean |length - 1| of RGB decoded as `*2 - 1`.
    pub normal_len_err: f64,
    /// Largest Rec. 709 luma over the image (not clamped, so HDR sources report above 1).
    pub peak_luminance: f32,
    /// DXGI format of a DDS input (DECISIONS S6, spec §5.1); `None` for images. Set by the caller from `SourceMeta`.
    pub dds_dxgi: Option<u32>,
    /// The input is a single cube DDS, loaded as a 6:1 strip (DECISIONS DS7). Set by the caller from `SourceMeta`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dds_cube: bool,
    /// NaN and ±∞ samples per channel (R, G, B, A). They are left out of every statistic above; Preprocess replaces
    /// them (DECISIONS S9).
    pub nonfinite: [u64; 4],
    /// Complex grass facts (design §4, §5), for an image whose height is twice its width; `None` otherwise.
    pub grass: Option<crate::grass::GrassFacts>,
    /// `|L - 1|` of the bottom-left texel `(0, h - 1)`, the one CS's complex-grass detector reads, for every shape
    /// (PBR grass design R1); infinite for an empty image.
    pub corner_err: f32,
    /// Artist check stats (DECISIONS Note CL); `None` unless [`AnalyseHints::bands`] asked for them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<CheckStats>,
    /// An OpenEXR with alpha read straight (`alpha.exr_straight`): its stored RGB range and non-finite counts, beside
    /// the un-premultiplied statistics above. Set by the caller from `SourceMeta`; `None` for every other input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exr_stored: Option<ExrStoredStats>,
    /// For an image in a cross's aspect ratio: the smallest R, G and B of the six cells a cubemap uses, leaving out the
    /// unused ones (Note SD4). `None` for every other shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cross_min: Option<[f32; 3]>,
}

/// [`Analysis::exr_stored`]: per channel R, G, B, the smallest and the largest finite stored value (0 when there is
/// none) and the count of NaN and infinite stored values.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExrStoredStats {
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub nonfinite: [u64; 3],
    pub differing_pairs: u8,
}

impl From<crate::load::ExrStored> for ExrStoredStats {
    fn from(s: crate::load::ExrStored) -> Self {
        ExrStoredStats {
            min: s.min(),
            max: s.max(),
            nonfinite: s.nonfinite,
            differing_pairs: s.differing_pairs,
        }
    }
}

/// `normal_len_err` below this reads as unit length, above it as "far from unit length" (CHAN-NORMAL-LENGTH).
pub(crate) const NORMAL_LEN_TOL: f64 = 0.1;

impl Analysis {
    /// Whether the three source channels selected by a swizzle agree within four codes at every pixel.
    pub(crate) fn gray_channels(&self, channels: [usize; 3], straight: bool) -> bool {
        let pairs = match self.exr_stored {
            Some(s) if straight => s.differing_pairs,
            _ => self.differing_pairs,
        };
        crate::image::CHANNEL_PAIRS
            .iter()
            .enumerate()
            .all(|(i, &(a, b))| {
                pairs & (1 << i) == 0 || !channels.contains(&a) || !channels.contains(&b)
            })
    }

    /// The pixels read as a tangent-space normal map: unit length when decoded as `*2 - 1`, with Z >= 0 so blue sits
    /// high.
    pub fn looks_like_tangent_normal(&self) -> bool {
        self.normal_len_err < NORMAL_LEN_TOL && self.channels[2].mean >= 0.75
    }
}

/// Which artist check stats [`analyse_with`] computes besides the §5.1 statistics. All off by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AnalyseHints {
    /// Band and luma counts; without them no [`CheckStats`] is made.
    pub bands: bool,
    /// The normal map's curl, as stored and flipped.
    pub curl: bool,
    /// Read tangent X from alpha for a packed A/G normal.
    pub normal_ag: bool,
    /// The steep-step share of this channel.
    pub steps: Option<usize>,
    /// The planner reads an OpenEXR as stored, its colours not divided by alpha (Note PP): another image, so another
    /// cache entry. [`analyse_with`] doesn't look at it.
    pub exr_straight: bool,
}

/// DECISIONS Note L: source alpha whose minimum is at least 251/255 (no texel below 251) is opaque within BC
/// tolerance (BC7 re-exports leave 251..=254). The comparison is on the stored float, so an 8-bit source (exact
/// k/255) compares on its codes and a 16-bit or float source against 251/255 itself; [`NEAR_OPAQUE_EPS`] absorbs
/// only the float rounding of the division.
pub const NEAR_OPAQUE_ALPHA: f32 = CS_COMPLEX_GATE_CODE as f32 / 255.0;
const NEAR_OPAQUE_EPS: f32 = 1e-6;

/// DECISIONS Note FM34: texels below [`NEAR_OPAQUE_ALPHA`] that are fewer than this share of the image, with no
/// 4-connected group over [`ALPHA_SPECK_MAX_GROUP`] texels, are noise and the alpha counts as opaque. The smallest
/// real cutout in the survey is 0.31 %; the group cap keeps a small cutout on a large texture asking.
pub const ALPHA_SPECK_SHARE: f64 = 0.001;
pub const ALPHA_SPECK_MAX_GROUP: usize = 16;

/// A stored alpha value that counts as "low": below [`NEAR_OPAQUE_ALPHA`]. Every low-alpha test uses this one.
pub fn is_low_alpha(v: f32) -> bool {
    v < NEAR_OPAQUE_ALPHA - NEAR_OPAQUE_EPS
}

/// Note FM34's stray-texel rule over a width x height alpha plane: `low_count` texels satisfy `is_low` (index
/// `y * width + x`), they are fewer than [`ALPHA_SPECK_SHARE`] of the plane, and no 4-connected group of them is
/// larger than [`ALPHA_SPECK_MAX_GROUP`]. The group walk runs only under the share limit and stops at the first
/// group over the cap, so its work is bounded by the low count.
pub fn low_alpha_is_speck_noise(
    width: usize,
    height: usize,
    low_count: u64,
    is_low: impl Fn(usize) -> bool,
) -> bool {
    let n = width * height;
    if (low_count as f64) >= ALPHA_SPECK_SHARE * n as f64 {
        return false;
    }
    let mut seen = vec![0u64; n.div_ceil(64)];
    // True when `i` was not marked before.
    let mut mark = |i: usize| {
        let (word, bit) = (i / 64, 1u64 << (i % 64));
        let fresh = seen[word] & bit == 0;
        seen[word] |= bit;
        fresh
    };
    for start in (0..n).filter(|&i| is_low(i)) {
        if !mark(start) {
            continue;
        }
        let (mut stack, mut size) = (vec![start], 0);
        while let Some(i) = stack.pop() {
            size += 1;
            if size > ALPHA_SPECK_MAX_GROUP {
                return false;
            }
            let (x, y) = (i % width, i / width);
            let near = [
                (x > 0).then(|| i - 1),
                (x + 1 < width).then(|| i + 1),
                (y > 0).then(|| i - width),
                (y + 1 < height).then(|| i + width),
            ];
            for j in near.into_iter().flatten() {
                if is_low(j) && mark(j) {
                    stack.push(j);
                }
            }
        }
    }
    true
}
/// Community Shaders' complex-material alpha gate, as an 8-bit code (spike S8, DECISIONS Note L): an `_m` whose
/// smallest-mip alpha is at or above it is a plain env mask, and source alpha whose minimum reaches it is opaque.
pub const CS_COMPLEX_GATE_CODE: u8 = 251;

pub use crate::image::{code8, FLAT_CODES};

/// Whether a channel that stores `min..=max` holds one value, to [`FLAT_CODES`].
pub fn is_flat(min: f32, max: f32) -> bool {
    i32::from(code8(max)) - i32::from(code8(min)) <= FLAT_CODES
}

/// Texels per block of [`analyse_with`]'s passes: 4 KB of pixels.
const BLOCK: usize = 256;

/// `|length - 1|` of RGB decoded as `*2 - 1`.
#[inline]
fn unit_deviation(p: &[f32; 4]) -> f32 {
    let v = [p[0] * 2.0 - 1.0, p[1] * 2.0 - 1.0, p[2] * 2.0 - 1.0];
    ((v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() - 1.0).abs()
}

/// Compute the §5.1 statistics for `img`. `info` says whether the source file
/// actually carried an alpha channel (the float image always has four).
pub fn analyse(img: &Rgba32F, info: &SourceInfo) -> Analysis {
    analyse_with(img, info, AnalyseHints::default())
}

/// [`analyse`], plus the artist check stats `hints` asks for.
pub fn analyse_with(img: &Rgba32F, info: &SourceInfo, hints: AnalyseHints) -> Analysis {
    let count = img.px.len();
    let n = count.max(1) as f64;
    let mut low_alpha = 0u64;
    let mut nonfinite = [0u64; 4];
    let mut inf255 = 0u64;
    let mut len_n = 0u64;
    let (mut differing_pairs, mut len_err, mut peak) = (0u8, 0.0f64, 0f32);
    let mut codes = hints.bands.then(|| Box::new([[0u64; 256]; 4]));
    let mut alpha_codes = [0u64; 256];
    // One simple pass per statistic over a block that stays in the L1 cache: the compiler turns each into vector code,
    // which it does not do for one loop with everything in it. Every sum still adds its texels in image order.
    let (mut min, mut max, mut sum) = ([f32::MAX; 4], [f32::MIN; 4], [0f64; 4]);
    let mut code = [[0u8; 4]; BLOCK];
    let mut len_dev = [0f32; BLOCK];
    let mut luma = [0f32; BLOCK];
    for px in img.px.chunks(BLOCK) {
        let code = &mut code[..px.len()];
        for (o, &v) in code.as_flattened_mut().iter_mut().zip(px.as_flattened()) {
            *o = code8(v);
        }
        match &mut codes {
            Some(h) => {
                for &c in code.iter() {
                    CheckStats::hist_add(h, c);
                }
            }
            None => {
                for c in code.iter() {
                    alpha_codes[usize::from(c[3])] += 1;
                }
            }
        }
        differing_pairs = crate::image::differing_pairs(differing_pairs, code);
        low_alpha += px
            .iter()
            .map(|p| u64::from(is_low_alpha(p[3])))
            .sum::<u64>();
        let all_finite = px
            .as_flattened()
            .iter()
            .fold(true, |ok, v| ok & v.is_finite());
        if !all_finite {
            for p in px {
                for c in 0..4 {
                    if p[c].is_finite() {
                        min[c] = min[c].min(p[c]);
                        max[c] = max[c].max(p[c]);
                        sum[c] += f64::from(p[c]);
                    } else {
                        nonfinite[c] += 1;
                    }
                }
                inf255 += u64::from(p[3] == f32::INFINITY);
                if p[..3].iter().all(|v| v.is_finite()) {
                    len_err += f64::from(unit_deviation(p));
                    len_n += 1;
                    peak = peak.max(crate::image::luma(p));
                }
            }
            continue;
        }
        for p in px {
            for c in 0..4 {
                min[c] = if p[c] < min[c] { p[c] } else { min[c] };
                max[c] = if p[c] > max[c] { p[c] } else { max[c] };
            }
        }
        for p in px {
            for c in 0..4 {
                sum[c] += f64::from(p[c]);
            }
        }
        for ((d, l), p) in len_dev.iter_mut().zip(&mut luma).zip(px) {
            *d = unit_deviation(p);
            *l = crate::image::luma(p);
        }
        for (&d, &l) in len_dev.iter().zip(&luma).take(px.len()) {
            len_err += f64::from(d);
            peak = if l > peak { l } else { peak };
        }
        len_n += px.len() as u64;
    }
    let alpha_codes = codes.as_ref().map_or(alpha_codes, |h| h[3]);
    let hist = AlphaHistogram {
        eq255: alpha_codes[255],
        eq0: alpha_codes[0],
        le5: alpha_codes[..=5].iter().sum(),
        ge250: alpha_codes[250..].iter().sum(),
    };
    let finite = nonfinite.map(|n| count as u64 - n);
    let mut ch: [ChannelStats; 4] = std::array::from_fn(|c| ChannelStats {
        min: min[c],
        max: max[c],
        mean: sum[c],
    });
    for (c, s) in ch.iter_mut().enumerate() {
        if finite[c] == 0 {
            // No finite sample: report zeros rather than the fold identities.
            (s.min, s.max) = (0.0, 0.0);
        }
        s.mean /= finite[c].max(1) as f64;
    }
    let mut checks = codes.map(|h| CheckStats::from_hist(info.channels == 2, &h));
    if let Some(s) = &mut checks {
        s.curl = hints
            .curl
            .then(|| crate::checks::curl_xy(img, if hints.normal_ag { 3 } else { 0 }));
        s.steep = hints.steps.map(|c| crate::checks::steep_share(img, c));
    }
    let ln = len_n.max(1) as f64;
    // A NaN texel has code 0 but no value: it must not turn all-255 into near-opaque (trace #6). +inf has code 255
    // and is non-finite, so it sits in both counters: take it out of one, and require a finite 255 texel.
    let all_255 = hist.eq255 > inf255 && (hist.eq255 - inf255 + nonfinite[3]) as usize == count;
    let near_opaque = info.has_alpha && !is_low_alpha(ch[3].min);
    // An alpha with no finite sample and a +inf one has no 255 texel to call constant; the zero low texels would
    // otherwise read as speckle (Note NW3).
    let only_inf_alpha = finite[3] == 0 && inf255 > 0;
    let speckled = info.has_alpha
        && !(all_255 || near_opaque || only_inf_alpha)
        && low_alpha_is_speck_noise(img.width as usize, img.height as usize, low_alpha, |i| {
            is_low_alpha(img.px[i][3])
        });
    let alpha = if !info.has_alpha {
        AlphaContent::None
    } else if all_255 || near_opaque || speckled {
        AlphaContent::Constant255
    } else {
        AlphaContent::Varying
    };
    Analysis {
        width: img.width,
        trial: None,
        other_trial: None,
        height: img.height,
        is_pot: img.width.is_power_of_two() && img.height.is_power_of_two(),
        channels: ch,
        alpha,
        alpha_hist: hist,
        grayscale: differing_pairs & 0b111 == 0,
        differing_pairs,
        non_white_share: (count as u64 - hist.eq255) as f64 / n,
        mean_alpha: ch[3].mean,
        normal_len_err: len_err / ln,
        peak_luminance: peak,
        dds_dxgi: None,
        dds_cube: false,
        nonfinite,
        grass: crate::grass::facts(img),
        corner_err: img
            .px
            .get(img.height.saturating_sub(1) as usize * img.width as usize)
            .map_or(f32::INFINITY, |c| {
                crate::grass::unit_err([c[0], c[1], c[2]])
            }),
        checks,
        exr_stored: None,
        cross_min: cross_min(img),
    }
}

/// [`Analysis::cross_min`].
fn cross_min(img: &Rgba32F) -> Option<[f32; 3]> {
    use crate::config::CubeLayout;
    let layout = crate::cube::layout::detect(img.width, img.height)
        .filter(|l| matches!(l, CubeLayout::Hcross | CubeLayout::Vcross))?;
    let (n, at) = crate::cube::layout::cells(layout, img.width, img.height)?;
    let mut min = [f32::INFINITY; 3];
    for (col, row) in at {
        for y in row * n..(row + 1) * n {
            let start = (y * img.width + col * n) as usize;
            for p in &img.px[start..start + n as usize] {
                for c in 0..3 {
                    // As it will be written; `min` alone would pass over a NaN.
                    let v = if p[c].is_finite() {
                        p[c]
                    } else {
                        crate::ops::replacement(p[c], false)
                    };
                    min[c] = min[c].min(v);
                }
            }
        }
    }
    Some(min)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::{Rgba32F, SourceInfo};
    use AlphaContent as Alpha;

    const RGBA8: SourceInfo = SourceInfo {
        bit_depth: 8,
        channels: 4,
        has_alpha: true,
        is_float: false,
        stored_half: false,
        reread: false,
    };

    /// PBR grass design R1: `corner_err` reads texel `(0, h - 1)` of any shape, ignores alpha, and is infinite for an
    /// empty image.
    #[test]
    fn corner_err_reads_the_bottom_left_texel_of_any_shape() {
        const UNIT: [f32; 4] = [0.5, 0.5, 1.0, 1.0];
        const OFF: [f32; 4] = [0.5, 0.5, 0.5, 1.0];
        let corner = |w, h, at: (u32, u32), px: [f32; 4]| {
            let mut img = Rgba32F::new(w, h, OFF);
            *img.at_mut(at.0, at.1) = px;
            analyse(&img, &RGBA8).corner_err
        };
        for (w, h) in [(3, 5), (1, 4), (4, 1), (1, 1)] {
            assert!(corner(w, h, (0, h - 1), UNIT) < 1e-6, "{w}x{h}");
            assert!(
                (corner(w, h, (0, h - 1), [0.5, 0.5, 1.0, 0.0]) < 1e-6),
                "{w}x{h} alpha"
            );
            for at in [(w - 1, h - 1), (0, 0), (w - 1, 0)] {
                if at != (0, h - 1) {
                    assert!(corner(w, h, at, UNIT) > 0.9, "{w}x{h} {at:?}");
                }
            }
        }
        assert_eq!(
            analyse(&Rgba32F::new(0, 0, OFF), &RGBA8).corner_err,
            f32::INFINITY
        );
        assert_eq!(
            analyse(&Rgba32F::new(4, 0, OFF), &RGBA8).corner_err,
            f32::INFINITY
        );
    }

    #[test]
    fn alpha_classification() {
        let opaque = Rgba32F::new(4, 4, [0.5, 0.5, 0.5, 1.0]);
        assert_eq!(analyse(&opaque, &RGBA8).alpha, AlphaContent::Constant255);
        let no_alpha = SourceInfo {
            channels: 3,
            has_alpha: false,
            ..RGBA8
        };
        assert_eq!(analyse(&opaque, &no_alpha).alpha, AlphaContent::None);
        let mut cut = opaque.clone();
        cut.px[0][3] = 0.0;
        let a = analyse(&cut, &RGBA8);
        assert_eq!(a.alpha, AlphaContent::Varying);
        assert_eq!(
            (a.alpha_hist.eq0, a.alpha_hist.eq255, a.alpha_hist.le5),
            (1, 15, 1)
        );
        assert!((a.non_white_share - 1.0 / 16.0).abs() < 1e-12);
        assert!(a.is_pot && a.grayscale);
    }

    #[test]
    fn grayscale_tolerance_is_4_codes() {
        let mut img = Rgba32F::new(2, 1, [0.5, 0.5, 0.5, 1.0]);
        img.px[1] = [0.5, 0.5 + 4.0 / 255.0, 0.5, 1.0];
        assert!(analyse(&img, &RGBA8).grayscale);
        img.px[1] = [0.5, 0.5 + 6.0 / 255.0, 0.5, 1.0];
        assert!(!analyse(&img, &RGBA8).grayscale);
    }

    /// Pairwise tolerance is not transitive: the whole R/G/B spread must be within 4 codes.
    #[test]
    fn grayscale_spread_covers_red_to_blue() {
        let px = |c: [f32; 3]| Rgba32F::new(2, 2, [c[0] / 255.0, c[1] / 255.0, c[2] / 255.0, 1.0]);
        assert!(!analyse(&px([100.0, 104.0, 108.0]), &RGBA8).grayscale);
        assert!(analyse(&px([100.0, 102.0, 104.0]), &RGBA8).grayscale);
    }

    #[test]
    fn normal_length_error() {
        let flat = Rgba32F::new(4, 4, [0.5, 0.5, 1.0, 1.0]); // (0, 0, 1) encoded
        assert!(analyse(&flat, &RGBA8).normal_len_err < 0.01);
        let short = Rgba32F::new(4, 4, [0.75, 0.5, 0.5, 1.0]); // decodes to (0.5, 0, 0)
        assert!((analyse(&short, &RGBA8).normal_len_err - 0.5).abs() < 1e-6);
    }

    /// `code8` against the plain formula: every 16-bit code, and the floats around every code and every half.
    #[test]
    fn code8_equals_round_of_the_clamped_value() {
        let check = |v: f32| {
            let want = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            assert_eq!(code8(v), want, "{v} ({:#x})", v.to_bits());
        };
        (0..=65535u16).for_each(|c| check(f32::from(c) / 65535.0));
        for half in 0..=512u32 {
            let mid = (half as f32 / 2.0 / 255.0).to_bits();
            (mid.saturating_sub(300)..=mid + 300).for_each(|b| check(f32::from_bits(b)));
        }
        [
            f32::NAN,
            -f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MAX,
            f32::MIN,
            -0.0,
            1e-40,
        ]
        .into_iter()
        .for_each(check);
    }

    #[test]
    fn code8_rounds_and_clamps() {
        assert_eq!(code8(0.0), 0);
        assert_eq!(code8(1.0), 255);
        assert_eq!(code8(-3.0), 0);
        assert_eq!(code8(7.5), 255);
        assert_eq!(code8(f32::NAN), 0);
        assert_eq!(code8(127.4 / 255.0), 127);
        assert_eq!(code8(127.6 / 255.0), 128);
    }

    #[test]
    fn nan_and_infinite_samples_are_counted_and_left_out_of_the_statistics() {
        let mut img = Rgba32F::new(4, 1, [0.5, 0.5, 1.0, 1.0]);
        img.px[0] = [f32::NAN, 0.5, 1.0, 1.0];
        img.px[1] = [0.5, f32::INFINITY, 1.0, f32::NAN];
        img.px[2] = [f32::NEG_INFINITY, 0.5, 1.0, 1.0];
        let a = analyse(&img, &RGBA8);
        assert_eq!(a.nonfinite, [2, 1, 0, 1]);
        assert_eq!((a.channels[0].min, a.channels[0].max), (0.5, 0.5));
        assert!(
            (a.channels[0].mean - 0.5).abs() < 1e-12,
            "mean over finite samples"
        );
        assert!(a.channels[1].mean.is_finite() && a.channels[1].max == 0.5);
        assert!((a.mean_alpha - 1.0).abs() < 1e-12);
        // Only the fully finite pixel (index 3) is measured: (0, 0, 1) has unit length.
        assert!(a.normal_len_err < 1e-6);
        assert!(a.peak_luminance.is_finite());
    }

    /// An image over several blocks, one of them with values that are not finite, gives what a per-texel count gives.
    #[test]
    fn the_blocks_add_up_to_the_whole_image() {
        let mut img = Rgba32F::new(100, 9, [0.0; 4]);
        for (i, p) in img.px.iter_mut().enumerate() {
            *p = [
                i as f32 * 0.37 % 1.0,
                i as f32 * 0.11 % 1.0,
                0.9,
                i as f32 % 7.0 / 6.0,
            ];
        }
        img.px[300] = [f32::NAN, 0.5, 9.0, f32::INFINITY];
        img.px[301] = [0.5, f32::NEG_INFINITY, 0.5, 0.25];
        for hints in [false, true].map(|bands| AnalyseHints {
            bands,
            ..Default::default()
        }) {
            let a = analyse_with(&img, &RGBA8, hints);
            for (c, s) in a.channels.iter().enumerate() {
                let v = || img.px.iter().map(|p| p[c]).filter(|v| v.is_finite());
                assert_eq!(s.min, v().fold(f32::MAX, f32::min));
                assert_eq!(s.max, v().fold(f32::MIN, f32::max));
                assert_eq!(s.mean, v().map(f64::from).sum::<f64>() / v().count() as f64);
                assert_eq!(a.nonfinite[c], (900 - v().count()) as u64);
            }
            let alpha =
                |f: &dyn Fn(u8) -> bool| img.px.iter().filter(|p| f(code8(p[3]))).count() as u64;
            assert_eq!(a.alpha_hist.eq255, alpha(&|c| c == 255));
            assert_eq!(a.alpha_hist.eq0, alpha(&|c| c == 0));
            assert_eq!(a.alpha_hist.le5, alpha(&|c| c <= 5));
            assert_eq!(a.alpha_hist.ge250, alpha(&|c| c >= 250));
            let finite = || {
                img.px
                    .iter()
                    .filter(|p| p[..3].iter().all(|v| v.is_finite()))
            };
            let err: f64 = finite().map(|p| f64::from(unit_deviation(p))).sum();
            assert_eq!(a.normal_len_err, err / 898.0);
            assert_eq!(
                a.peak_luminance,
                finite().map(crate::image::luma).fold(0.0, f32::max)
            );
        }
    }

    /// The mean adds the texels in image order: summed per block first, the 1 would be lost beside the 2^55.
    #[test]
    fn the_mean_adds_in_image_order_across_blocks() {
        let mut img = Rgba32F::new(BLOCK as u32 + 2, 1, [0.0; 4]);
        let big = 2f32.powi(55);
        img.px[0][0] = big;
        img.px[BLOCK][0] = -big;
        img.px[BLOCK + 1][0] = 1.0;
        let a = analyse(&img, &RGBA8);
        assert_eq!(a.channels[0].mean, 1.0 / (BLOCK as f64 + 2.0));
    }

    fn alpha_of(a: [f32; 2]) -> AlphaContent {
        let mut img = Rgba32F::new(2, 1, [0.5, 0.5, 0.5, 1.0]);
        img.px[0][3] = a[0];
        img.px[1][3] = a[1];
        analyse(&img, &RGBA8).alpha
    }

    #[test]
    fn plus_inf_alpha_is_not_counted_as_opaque_twice() {
        assert_eq!(
            alpha_of([f32::INFINITY, 0.0]),
            AlphaContent::Varying,
            "+inf has code 255 and is non-finite: it must not fill the all-255 count alone"
        );
    }

    #[test]
    fn plus_inf_with_an_opaque_texel_stays_constant255() {
        assert_eq!(alpha_of([f32::INFINITY, 1.0]), AlphaContent::Constant255);
        assert_eq!(alpha_of([f32::NAN, 1.0]), AlphaContent::Constant255);
        assert_ne!(
            alpha_of([f32::INFINITY, f32::INFINITY]),
            AlphaContent::Constant255,
            "no finite 255 texel"
        );
    }

    #[test]
    fn an_all_nan_channel_reports_zeros_not_nan() {
        let img = Rgba32F::new(2, 2, [f32::NAN, 0.5, 0.5, 1.0]);
        let a = analyse(&img, &RGBA8);
        assert_eq!(a.nonfinite[0], 4);
        assert_eq!(
            (a.channels[0].min, a.channels[0].max, a.channels[0].mean),
            (0.0, 0.0, 0.0)
        );
        assert_eq!(a.normal_len_err, 0.0);
    }

    #[test]
    fn channel_stats_alpha_bands_and_peak() {
        let mut img = Rgba32F::new(3, 1, [0.0, 0.0, 0.0, 1.0]);
        img.px[0] = [0.2, 0.4, 0.6, 254.0 / 255.0];
        img.px[1] = [1.0, 1.0, 1.0, 250.0 / 255.0];
        img.px[2] = [0.0, 0.0, 0.0, 5.0 / 255.0];
        let a = analyse(&img, &RGBA8);
        assert_eq!((a.channels[0].min, a.channels[0].max), (0.0, 1.0));
        assert!((a.channels[1].mean - 1.4 / 3.0).abs() < 1e-6);
        assert_eq!(
            a.alpha_hist,
            AlphaHistogram {
                eq255: 0,
                eq0: 0,
                le5: 1,
                ge250: 2
            }
        );
        assert!((a.mean_alpha - a.channels[3].mean).abs() < 1e-12);
        assert!((a.peak_luminance - 1.0).abs() < 1e-6);
        assert!(!a.is_pot);
    }

    #[test]
    fn hdr_peak_is_not_clamped_and_empty_image_is_safe() {
        let hdr = Rgba32F::new(2, 2, [4.0, 4.0, 4.0, 1.0]);
        assert!(analyse(&hdr, &RGBA8).peak_luminance > 3.9);
        let empty = Rgba32F::new(0, 0, [0.0; 4]);
        let a = analyse(&empty, &RGBA8);
        assert_eq!(a.channels[0].min, 0.0);
        assert!(!a.is_pot && a.normal_len_err == 0.0 && a.non_white_share == 0.0);
    }

    /// DECISIONS Note L: a minimum of 251/255 or more is opaque within BC tolerance; one code below is varying.
    #[test]
    fn near_opaque_alpha_is_constant_at_min_251_and_varying_at_250() {
        let alpha = |codes: &[u8]| {
            let mut img = Rgba32F::new(codes.len() as u32, 1, [0.5, 0.5, 0.5, 1.0]);
            for (p, &c) in img.px.iter_mut().zip(codes) {
                p[3] = f32::from(c) / 255.0;
            }
            analyse(&img, &RGBA8)
        };
        let a = alpha(&[251, 252, 253, 254, 255]);
        assert_eq!(a.alpha, AlphaContent::Constant255);
        assert_eq!(alpha(&[250, 255, 255]).alpha, AlphaContent::Varying);
        assert_eq!(alpha(&[255, 255]).alpha, AlphaContent::Constant255);
        // No alpha channel in the source: never near-opaque.
        let none = SourceInfo {
            channels: 3,
            has_alpha: false,
            ..RGBA8
        };
        let img = Rgba32F::new(2, 1, [0.5, 0.5, 0.5, 251.0 / 255.0]);
        assert_eq!(analyse(&img, &none).alpha, AlphaContent::None);
    }

    #[test]
    fn band_counts_match_a_per_texel_count_and_are_absent_without_hints() {
        use crate::checks::BandCounts;
        let mut img = Rgba32F::new(4, 1, [0.0; 4]);
        for (p, c) in img.px.iter_mut().zip([0u8, 25, 230, 255]) {
            *p = [c as f32 / 255.0; 4];
        }
        let a = analyse_with(
            &img,
            &RGBA8,
            AnalyseHints {
                bands: true,
                ..Default::default()
            },
        );
        let s = a.checks.unwrap();
        assert_eq!(
            s.bands[0],
            BandCounts {
                eq0: 1,
                le4: 1,
                ge251: 1,
                eq255: 1
            }
        );
        assert_eq!(s.bands[3], s.bands[0]);
        assert_eq!(s.texels, 4);
        assert!(!s.two_channel);
        assert_eq!((s.curl, s.steep), (None, None));
        assert_eq!(analyse(&img, &RGBA8).checks, None);
        // Everything else is unchanged by the hints.
        let mut plain = a.clone();
        plain.checks = None;
        assert_eq!(plain, analyse(&img, &RGBA8));
        // A 0x0 image: texels 0, every count 0, no panic.
        let e = analyse_with(
            &Rgba32F::new(0, 0, [0.0; 4]),
            &RGBA8,
            AnalyseHints {
                bands: true,
                curl: true,
                steps: Some(0),
                ..Default::default()
            },
        );
        let e = e.checks.unwrap();
        assert_eq!(e.texels, 0);
        assert_eq!(e.bands, [BandCounts::default(); 4]);
        // Two-channel sources (BC5 / RG8) are flagged; curl and steps run only when hinted.
        let rg = SourceInfo {
            channels: 2,
            has_alpha: false,
            ..RGBA8
        };
        let s = analyse_with(
            &img,
            &rg,
            AnalyseHints {
                bands: true,
                curl: true,
                steps: Some(0),
                ..Default::default()
            },
        )
        .checks
        .unwrap();
        assert!(s.two_channel && s.curl.is_some() && s.steep.is_some());
    }

    /// 16-bit sources: the cutoff is 251/255 in float, so 250.9/255 is varying and 251/255 is not.
    #[test]
    fn near_opaque_cutoff_is_251_over_255_in_float() {
        let src = SourceInfo {
            bit_depth: 16,
            ..RGBA8
        };
        let mut img = Rgba32F::new(2, 1, [0.5, 0.5, 0.5, 1.0]);
        img.px[0][3] = 250.9 / 255.0;
        assert_eq!(analyse(&img, &src).alpha, AlphaContent::Varying);
        img.px[0][3] = 251.0 / 255.0;
        assert_eq!(analyse(&img, &src).alpha, AlphaContent::Constant255);
    }

    /// Trace-debug #6: one NaN alpha texel on an otherwise opaque float source is not "near-opaque" (its code is 0,
    /// which broke the all-255 test while the finite minimum stayed 1.0).
    #[test]
    fn a_nan_alpha_texel_on_an_opaque_source_is_not_near_opaque() {
        let src = SourceInfo {
            is_float: true,
            ..RGBA8
        };
        let mut img = Rgba32F::new(2, 1, [0.5, 0.5, 0.5, 1.0]);
        img.px[0][3] = f32::NAN;
        assert_eq!(analyse(&img, &src).alpha, AlphaContent::Constant255);
    }

    /// An opaque `w` x `h` image with the texels `low` (x, y) at 8-bit alpha code `code`.
    fn specked(
        w: u32,
        h: u32,
        code: u8,
        low: impl IntoIterator<Item = (u32, u32)>,
    ) -> AlphaContent {
        let mut img = Rgba32F::new(w, h, [0.5, 0.5, 0.5, 1.0]);
        for (x, y) in low {
            img.at_mut(x, y)[3] = f32::from(code) / 255.0;
        }
        analyse(&img, &RGBA8).alpha
    }

    /// Note FM34 boundaries: one texel at 250 or at 251 on a large image is opaque; a region at 250 that is 0.5 % of
    /// the image (well over the share, and over the group cap) stays varying.
    #[test]
    fn code_250_is_low_and_251_is_not_at_the_speck_boundaries() {
        assert_eq!(specked(512, 512, 250, [(9, 9)]), Alpha::Constant255);
        assert_eq!(specked(512, 512, 251, [(9, 9)]), Alpha::Constant255);
        // 18 x 18 = 324 texels, 0.5 % of 512 x 512.
        let block = (0..18u32).flat_map(|y| (0..18u32).map(move |x| (100 + x, 100 + y)));
        assert_eq!(specked(512, 512, 250, block.clone()), Alpha::Varying);
        assert_eq!(specked(512, 512, 251, block), Alpha::Constant255);
    }

    /// Note FM34: texels at 250 or below that are fewer than 0.1 % of the image and form no group over 16 are noise.
    #[test]
    fn a_few_low_texels_are_opaque_but_a_real_cutout_or_gradient_is_not() {
        // One texel at 200 on 64 x 64: opaque.
        assert_eq!(specked(64, 64, 200, [(7, 9)]), Alpha::Constant255);
        // The share limit on 64 x 64 (4096 texels, 0.1 % is 4.096): four spread texels are noise, five are not.
        let spread = |n: u32| (0..n).map(|i| (i * 9, i * 9));
        assert_eq!(specked(64, 64, 0, spread(4)), Alpha::Constant255);
        assert_eq!(specked(64, 64, 0, spread(5)), Alpha::Varying);
        // A real cutout (10 % at 0) and a soft gradient.
        let tenth = (0..64u32 * 64 / 10).map(|i| (i % 64, i / 64));
        assert_eq!(specked(64, 64, 0, tenth), Alpha::Varying);
        let mut ramp = Rgba32F::new(64, 64, [0.5, 0.5, 0.5, 1.0]);
        for (i, p) in ramp.px.iter_mut().enumerate() {
            p[3] = (i % 64) as f32 / 63.0;
        }
        assert_eq!(analyse(&ramp, &RGBA8).alpha, Alpha::Varying);
    }

    /// Note FM34: the group cap. 0.1 % of a large image is many texels, so a small real cutout must still ask: a 4 x 4
    /// block (16 texels) is noise, 17 connected texels are not, and a diagonal chain is not connected.
    #[test]
    fn a_connected_group_over_16_texels_is_not_noise() {
        let block =
            |w: u32, h: u32| (0..h).flat_map(move |y| (0..w).map(move |x| (100 + x, 100 + y)));
        assert_eq!(specked(512, 512, 0, block(4, 4)), Alpha::Constant255);
        assert_eq!(specked(512, 512, 0, block(5, 4)), Alpha::Varying);
        let row = |n: u32| (0..n).map(|x| (x, 40));
        assert_eq!(specked(512, 512, 0, row(16)), Alpha::Constant255);
        assert_eq!(specked(512, 512, 0, row(17)), Alpha::Varying);
        // Diagonal neighbours are separate groups.
        assert_eq!(
            specked(512, 512, 0, (0..40).map(|i| (i, i))),
            Alpha::Constant255
        );
        // A 5 x 5 block (25 texels) on a 2048 x 2048 image is under 0.1 % (4194 texels) and still asks.
        assert_eq!(specked(2048, 2048, 0, block(5, 5)), Alpha::Varying);
    }
}
