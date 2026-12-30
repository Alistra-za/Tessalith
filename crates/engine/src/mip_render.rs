//! Test renders and shimmer metrics for decoded mip chains.
// Test-only render metric for the mip quality harness (metric B, spec section 1): GPU-style trilinear frames of a
// decoded chain, a supersampled reference of mip 0, the alpha-test composite and the shimmer measure. Cost:
// `render_candidate` takes n^2 trilinear samples (two bilinear lookups each) per configuration, view and offset;
// `render_reference` takes (16n)^2 bilinear samples of mip 0 with the box pixel filter and (16n + 32)^2 with the
// Gaussian (n <= 128), once per texture per view and filter, plus four box-filtered shimmer frames per view. Rows
// run in parallel (rayon); the reference keeps one row of samples per thread and an (16n + 32) x n buffer.
use crate::config::AlphaCompare;
use crate::coverage::passes;
use crate::image::Rgba32F;
use crate::mip_metrics::{srgb_codes, srgb_to_linear};
use rayon::prelude::*;

// An affine map from screen pixels to mip-0 texels: scale (sx, sy), then rotate by theta (radians).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct View {
    pub sx: f64,
    pub sy: f64,
    pub theta: f64,
}

// The spec's four views: sx = sy = 2^1.25, 2^2.5 and 2^3.75, and the anisotropic sx = 2^1.5, sy = 2^3.5.
pub(crate) const VIEWS: [View; 4] = [
    View {
        sx: 2.378414230005442,
        sy: 2.378414230005442,
        theta: 0.31,
    },
    View {
        sx: 5.656854249492381,
        sy: 5.656854249492381,
        theta: 0.31,
    },
    View {
        sx: 2.8284271247461903,
        sy: 11.313708498984761,
        theta: 0.31,
    },
    View {
        sx: 13.454342644059432,
        sy: 13.454342644059432,
        theta: 0.77,
    },
];

impl View {
    // log2(max(sx, sy)), clamped to the chain's levels [0, levels - 1].
    pub(crate) fn lod(&self, levels: usize) -> f64 {
        let top = levels.saturating_sub(1) as f64;
        self.sx.max(self.sy).log2().clamp(0.0, top)
    }

    // The screen size n: floor(min(w0, h0) / 2^lod) with the clamped lod, clamped to [16, 128].
    pub(crate) fn size(&self, w0: u32, h0: u32, levels: usize) -> u32 {
        let n = (f64::from(w0.min(h0)) / self.lod(levels).exp2()).floor();
        n.clamp(16.0, 128.0) as u32
    }
}

// The shimmer frames' sub-pixel offsets, in pixels.
pub(crate) const OFFSETS: [(f64, f64); 4] = [(0.0, 0.0), (0.25, 0.1), (0.5, 0.35), (0.75, 0.6)];

// What a sample failing the alpha test shows, linear, on every channel.
pub(crate) const BACKGROUND: f64 = 0.18;

// A decoded DDS chain: RGB in linear light when `srgb_tag`, else the stored codes / 255; alpha codes / 255.
pub(crate) struct DecodedChain {
    pub dims: Vec<(u32, u32)>,
    pub px: Vec<Vec<[f64; 4]>>,
    pub srgb_tag: bool,
}

pub(crate) fn decoded_chain(
    levels: &[Vec<[u8; 4]>],
    dims: &[(u32, u32)],
    srgb_tag: bool,
) -> DecodedChain {
    debug_assert_eq!(levels.len(), dims.len());
    let rgb: [f64; 256] = std::array::from_fn(|c| {
        let v = c as f64 / 255.0;
        if srgb_tag {
            srgb_to_linear(v)
        } else {
            v
        }
    });
    let px = levels
        .iter()
        .map(|l| {
            l.iter()
                .map(|p| {
                    [
                        rgb[usize::from(p[0])],
                        rgb[usize::from(p[1])],
                        rgb[usize::from(p[2])],
                        f64::from(p[3]) / 255.0,
                    ]
                })
                .collect()
        })
        .collect();
    DecodedChain {
        dims: dims.to_vec(),
        px,
        srgb_tag,
    }
}

// A chain of linear RGB already (a decoded HDR DDS clamped to [0, 1]): tagged, so `sample_linear` filters the values
// as they are and `frame_codes` applies sRGB once, when it writes the frame.
pub(crate) fn decoded_chain_linear(levels: &[Vec<[f64; 4]>], dims: &[(u32, u32)]) -> DecodedChain {
    debug_assert_eq!(levels.len(), dims.len());
    DecodedChain {
        dims: dims.to_vec(),
        px: levels.to_vec(),
        srgb_tag: true,
    }
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

// Bilinear with wrap addressing, texel centres at uv * size - 0.5; `at` reads texel `y * w + x`.
fn bilinear_by(w: u32, h: u32, u: f64, v: f64, at: impl Fn(usize) -> [f64; 4]) -> [f64; 4] {
    let x = u * f64::from(w) - 0.5;
    let y = v * f64::from(h) - 0.5;
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (wi, hi) = (i64::from(w), i64::from(h));
    let (x0, y0) = (x0 as i64, y0 as i64);
    let xa = x0.rem_euclid(wi) as usize;
    let xb = (x0 + 1).rem_euclid(wi) as usize;
    let ya = y0.rem_euclid(hi) as usize * w as usize;
    let yb = (y0 + 1).rem_euclid(hi) as usize * w as usize;
    let (p00, p10, p01, p11) = (at(ya + xa), at(ya + xb), at(yb + xa), at(yb + xb));
    std::array::from_fn(|c| {
        let top = lerp(p00[c], p10[c], fx);
        let bottom = lerp(p01[c], p11[c], fx);
        lerp(top, bottom, fy)
    })
}

pub(crate) fn bilinear(px: &[[f64; 4]], w: u32, h: u32, u: f64, v: f64) -> [f64; 4] {
    bilinear_by(w, h, u, v, |i| px[i])
}

// Trilinear at `lod` (clamped to the chain): bilinear at floor(lod) and the next level, blended by the fraction.
// RGB comes back in linear light: an untagged chain's filtered values are decoded after filtering, as a GPU does
// for a UNORM texture of sRGB content. Alpha is returned as filtered.
pub(crate) fn sample_linear(chain: &DecodedChain, lod: f64, u: f64, v: f64) -> [f64; 4] {
    let last = chain.px.len() - 1;
    let lod = lod.clamp(0.0, last as f64);
    let l0 = lod.floor() as usize;
    let f = lod - l0 as f64;
    let at = |l: usize| {
        let (w, h) = chain.dims[l];
        bilinear(&chain.px[l], w, h, u, v)
    };
    let mut s = at(l0);
    if f > 0.0 {
        let b = at((l0 + 1).min(last));
        for (c, b) in s.iter_mut().zip(b) {
            *c = lerp(*c, b, f);
        }
    }
    if !chain.srgb_tag {
        for c in &mut s[..3] {
            *c = srgb_to_linear(*c);
        }
    }
    s
}

// Screen to texel (mip-0 units): t = (w0/2, h0/2) + R(theta) (sx qx, sy qy), q = p - n/2 for a screen position p in
// pixels (offset included), uv = t / (w0, h0). The candidate and the reference both map through this.
struct ScreenMap {
    centre: (f64, f64),
    // R(theta) diag(sx, sy) as [[a, b], [c, d]].
    m: [f64; 4],
    half_n: f64,
    size: (f64, f64),
}

impl ScreenMap {
    fn new(view: &View, w0: u32, h0: u32, n: u32) -> Self {
        let (sin, cos) = view.theta.sin_cos();
        let size = (f64::from(w0), f64::from(h0));
        ScreenMap {
            centre: (size.0 / 2.0, size.1 / 2.0),
            m: [cos * view.sx, -sin * view.sy, sin * view.sx, cos * view.sy],
            half_n: f64::from(n) / 2.0,
            size,
        }
    }

    fn uv(&self, px: f64, py: f64) -> (f64, f64) {
        let (qx, qy) = (px - self.half_n, py - self.half_n);
        let tx = self.centre.0 + self.m[0] * qx + self.m[1] * qy;
        let ty = self.centre.1 + self.m[2] * qx + self.m[3] * qy;
        (tx / self.size.0, ty / self.size.1)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Cutout {
    pub threshold: u8,
    pub compare: AlphaCompare,
}

// An n x n frame of linear RGB, rows top to bottom.
pub(crate) struct Frame {
    pub n: u32,
    pub px: Vec<[f64; 3]>,
}

// The alpha-test composite: a sample whose rounded alpha code fails shows `BACKGROUND`.
fn composite(s: [f64; 4], cutout: Option<Cutout>) -> [f64; 3] {
    match cutout {
        Some(c) if !passes((s[3] * 255.0).round() as u8, c.threshold, c.compare) => [BACKGROUND; 3],
        _ => [s[0], s[1], s[2]],
    }
}

// One trilinear sample per pixel, at the pixel centre plus `offset`, at the view's lod clamped to the chain.
pub(crate) fn render_candidate(
    chain: &DecodedChain,
    view: &View,
    offset: (f64, f64),
    cutout: Option<Cutout>,
) -> Frame {
    let levels = chain.dims.len();
    let (w0, h0) = chain.dims[0];
    let lod = view.lod(levels);
    let n = view.size(w0, h0, levels);
    let map = ScreenMap::new(view, w0, h0, n);
    let mut px = vec![[0f64; 3]; n as usize * n as usize];
    px.par_chunks_mut(n as usize)
        .enumerate()
        .for_each(|(y, row)| {
            let py = y as f64 + 0.5 + offset.1;
            for (x, o) in row.iter_mut().enumerate() {
                let (u, v) = map.uv(x as f64 + 0.5 + offset.0, py);
                *o = composite(sample_linear(chain, lod, u, v), cutout);
            }
        });
    Frame { n, px }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PixelFilter {
    // The mean of the pixel's 16x16 samples.
    Box,
    // sigma 0.5 pixel, truncated at 1.5 pixels from the pixel centre, normalised.
    Gauss,
}

// Supersamples per pixel on each axis.
const SS: usize = 16;
// The Gaussian's reach from the pixel centre, in samples: truncation at 1.5 pixels (spec section 1), so 24 samples
// each side and 48 taps, and a margin of 16 samples (1 pixel) round the frame.
const GAUSS_REACH: usize = 24;

// The Gaussian's 1D weights over its 48 samples; sample k sits (k + 0.5 - 24) / 16 pixels from the centre.
fn gauss_taps() -> Vec<f64> {
    let w: Vec<f64> = (0..2 * GAUSS_REACH)
        .map(|k| {
            let d = (k as f64 + 0.5 - GAUSS_REACH as f64) / SS as f64;
            (-d * d / (2.0 * 0.5 * 0.5)).exp()
        })
        .collect();
    let sum: f64 = w.iter().sum();
    w.into_iter().map(|v| v / sum).collect()
}

// The reference frame: 16x16 bilinear (wrap) samples of mip 0 per pixel at (x + (i + 0.5) / 16, y + (j + 0.5) / 16)
// plus `offset`, each alpha-tested, then the pixel filter, separably (across each sample row, then down). `levels`
// only sets n, through the view's clamped lod.
pub(crate) fn render_reference(
    base: &Rgba32F,
    levels: usize,
    view: &View,
    offset: (f64, f64),
    cutout: Option<Cutout>,
    filter: PixelFilter,
) -> Frame {
    let (w0, h0) = (base.width, base.height);
    let n = view.size(w0, h0, levels);
    let nu = n as usize;
    let map = ScreenMap::new(view, w0, h0, n);
    let (margin, taps) = match filter {
        PixelFilter::Box => (0, vec![1.0 / SS as f64; SS]),
        PixelFilter::Gauss => (GAUSS_REACH - SS / 2, gauss_taps()),
    };
    // Grid sample s sits at (s - margin + 0.5) / 16 pixels from the frame's edge; pixel x's taps start at s = 16 x.
    let grid = SS * nu + 2 * margin;
    let pos = |s: usize, o: f64| (s as f64 - margin as f64 + 0.5) / SS as f64 + o;
    let mut across = vec![[0f64; 3]; grid * nu];
    across.par_chunks_mut(nu).enumerate().for_each_init(
        || vec![[0f64; 3]; grid],
        |line, (r, out)| {
            let py = pos(r, offset.1);
            for (s, o) in line.iter_mut().enumerate() {
                let (u, v) = map.uv(pos(s, offset.0), py);
                let p = bilinear_by(w0, h0, u, v, |i| base.px[i].map(f64::from));
                *o = composite(p, cutout);
            }
            for (x, o) in out.iter_mut().enumerate() {
                *o = weigh(line[SS * x..].iter(), &taps);
            }
        },
    );
    let mut px = vec![[0f64; 3]; nu * nu];
    px.par_chunks_mut(nu).enumerate().for_each(|(y, row)| {
        for (x, o) in row.iter_mut().enumerate() {
            *o = weigh(across[SS * y * nu + x..].iter().step_by(nu), &taps);
        }
    });
    Frame { n, px }
}

fn weigh<'a>(samples: impl Iterator<Item = &'a [f64; 3]>, taps: &[f64]) -> [f64; 3] {
    let mut acc = [0f64; 3];
    for (p, &w) in samples.zip(taps) {
        for (a, v) in acc.iter_mut().zip(p) {
            *a += w * v;
        }
    }
    acc
}

// The mean over consecutive frame pairs of the mean absolute linear RGB difference (0 for fewer than 2 frames).
pub(crate) fn ffd(frames: &[Frame]) -> f64 {
    if frames.len() < 2 {
        return 0.0;
    }
    let pair = |a: &Frame, b: &Frame| {
        debug_assert_eq!(a.px.len(), b.px.len());
        let sum: f64 =
            a.px.iter()
                .zip(&b.px)
                .map(|(p, q)| (0..3).map(|c| (p[c] - q[c]).abs()).sum::<f64>())
                .sum();
        sum / (3 * a.px.len()) as f64
    };
    let total: f64 = frames.windows(2).map(|w| pair(&w[0], &w[1])).sum();
    total / (frames.len() - 1) as f64
}

// The frame as 8-bit sRGB codes (the exact curve), for the PNG the `ssim2` scorer reads.
pub(crate) fn frame_codes(f: &Frame) -> Vec<[u8; 3]> {
    srgb_codes(&f.px)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mip_metrics::srgb_to_linear;

    // A tagged chain built directly: level l is the constant `values[l]` on RGB, with `alpha`.
    fn constant_chain(w0: u32, h0: u32, values: &[f64], alpha: f64) -> DecodedChain {
        let (mut dims, mut px) = (Vec::new(), Vec::new());
        let (mut w, mut h) = (w0, h0);
        for &v in values {
            dims.push((w, h));
            px.push(vec![[v, v, v, alpha]; (w * h) as usize]);
            w = (w / 2).max(1);
            h = (h / 2).max(1);
        }
        DecodedChain {
            dims,
            px,
            srgb_tag: true,
        }
    }

    // Every pixel of `f` is `want` on every channel within `tol`, and the frame holds n^2 pixels.
    fn assert_frame(f: &Frame, want: f64, tol: f64, what: &str) {
        assert!((16..=128).contains(&f.n), "{what}: n = {}", f.n);
        assert_eq!(f.px.len(), (f.n * f.n) as usize, "{what}: pixel count");
        for (i, p) in f.px.iter().enumerate() {
            for &c in p {
                assert!(
                    (c - want).abs() <= tol,
                    "{what}: pixel {i} is {c}, want {want}"
                );
            }
        }
    }

    #[test]
    fn view_lods_and_sizes() {
        for (v, want) in VIEWS.iter().zip([1.25, 2.5, 3.5, 3.75]) {
            let lod = v.lod(11);
            assert!((lod - want).abs() < 1e-12, "{v:?}: lod {lod}, want {want}");
        }
        let sizes = |w0, h0, levels| VIEWS.map(|v| v.size(w0, h0, levels));
        assert_eq!(sizes(1024, 1024, 11), [128, 128, 90, 76]);
        assert_eq!(sizes(64, 64, 7), [26, 16, 16, 16]);
        let wide = sizes(1024, 512, 11);
        assert_eq!((wide[0], wide[3]), (128, 38));
        for v in &VIEWS {
            assert_eq!(v.lod(2), 1.0, "{v:?}");
            assert_eq!(v.size(64, 64, 2), 32, "{v:?}");
        }
    }

    #[test]
    fn bilinear_uses_texel_centres_and_wraps() {
        let px = [[0.0; 4], [1.0; 4]];
        for (u, want) in [(0.25, 0.0), (0.75, 1.0), (0.0, 0.5), (0.5, 0.5)] {
            let s = bilinear(&px, 2, 1, u, 0.5);
            assert_eq!(s, [want; 4], "u = {u}");
        }
    }

    #[test]
    fn a_constant_texture_renders_the_constant() {
        let base = Rgba32F::new(64, 64, [0.25, 0.25, 0.25, 1.0]);
        let chain = constant_chain(64, 64, &[0.25; 7], 1.0);
        for v in &VIEWS {
            let mut frames = (Vec::new(), Vec::new(), Vec::new());
            for &o in &OFFSETS {
                let c = render_candidate(&chain, v, o, None);
                assert_eq!(c.n, v.size(64, 64, 7));
                assert_frame(&c, 0.25, 1e-9, "candidate");
                let b = render_reference(&base, 7, v, o, None, PixelFilter::Box);
                assert_eq!(b.n, c.n);
                assert_frame(&b, 0.25, 1e-9, "box reference");
                let g = render_reference(&base, 7, v, o, None, PixelFilter::Gauss);
                assert_eq!(g.n, c.n);
                assert_frame(&g, 0.25, 1e-9, "gauss reference");
                frames.0.push(c);
                frames.1.push(b);
                frames.2.push(g);
            }
            assert_eq!(ffd(&frames.0), 0.0, "{v:?}");
            assert_eq!(ffd(&frames.1), 0.0, "{v:?}");
            assert_eq!(ffd(&frames.2), 0.0, "{v:?}");
        }
    }

    #[test]
    fn trilinear_blends_two_levels_by_the_lod_fraction() {
        let chain = constant_chain(64, 64, &[0.0, 0.2, 0.6, 1.0, 1.0], 1.0);
        let v = View {
            sx: 2f64.powf(2.5),
            sy: 2f64.powf(2.5),
            theta: 0.0,
        };
        for &o in &OFFSETS {
            let f = render_candidate(&chain, &v, o, None);
            assert_eq!(f.n, 16);
            assert_frame(&f, 0.8, 1e-9, "trilinear");
        }
    }

    #[test]
    fn the_lod_is_clamped_to_the_chain() {
        let mut chain = constant_chain(64, 64, &[0.0, 0.2, 0.6, 1.0, 1.0], 1.0);
        chain.dims.truncate(3);
        chain.px.truncate(3);
        let v = View {
            sx: 2f64.powf(2.5),
            sy: 2f64.powf(2.5),
            theta: 0.0,
        };
        let f = render_candidate(&chain, &v, (0.0, 0.0), None);
        assert_eq!(f.n, 16);
        assert_frame(&f, 0.6, 1e-9, "clamped");
    }

    #[test]
    fn untagged_chains_filter_codes_and_tagged_chains_filter_light() {
        let level = vec![vec![[0, 0, 0, 0], [255, 255, 255, 255]]];
        let untagged = decoded_chain(&level, &[(2, 1)], false);
        let s = sample_linear(&untagged, 0.0, 0.5, 0.5);
        for &c in &s[..3] {
            assert!((c - 0.2140).abs() < 1e-3, "untagged {c}");
            assert!((c - srgb_to_linear(0.5)).abs() < 1e-12, "untagged {c}");
        }
        assert_eq!(s[3], 0.5, "untagged alpha");
        let tagged = decoded_chain(&level, &[(2, 1)], true);
        let s = sample_linear(&tagged, 0.0, 0.5, 0.5);
        assert_eq!(s, [0.5; 4], "tagged");
    }

    #[test]
    fn box_reference_of_stripes_is_their_mean() {
        let mut base = Rgba32F::new(64, 64, [0.0, 0.0, 0.0, 1.0]);
        for (i, p) in base.px.iter_mut().enumerate() {
            let v = (i % 2) as f32;
            *p = [v, v, v, 1.0];
        }
        let v = View {
            sx: 2.0,
            sy: 2.0,
            theta: 0.0,
        };
        for &o in &OFFSETS {
            let b = render_reference(&base, 7, &v, o, None, PixelFilter::Box);
            assert_eq!(b.n, 32);
            assert_frame(&b, 0.5, 1e-3, "box stripes");
            let g = render_reference(&base, 7, &v, o, None, PixelFilter::Gauss);
            assert_eq!(g.n, 32);
            assert_frame(&g, 0.5, 1e-2, "gauss stripes");
        }
    }

    #[test]
    fn cutout_samples_show_the_background() {
        let cut = Some(Cutout {
            threshold: 127,
            compare: AlphaCompare::Gt,
        });
        let cases = [
            (
                Rgba32F::new(64, 64, [0.5, 0.5, 0.5, 0.0]),
                constant_chain(64, 64, &[0.5; 7], 0.0),
                BACKGROUND,
                1e-12,
            ),
            (
                Rgba32F::new(64, 64, [0.75, 0.75, 0.75, 1.0]),
                constant_chain(64, 64, &[0.75; 7], 1.0),
                0.75,
                1e-9,
            ),
        ];
        for (base, chain, want, tol) in &cases {
            for v in &VIEWS {
                for &o in &OFFSETS {
                    assert_frame(
                        &render_candidate(chain, v, o, cut),
                        *want,
                        *tol,
                        "candidate",
                    );
                    for filter in [PixelFilter::Box, PixelFilter::Gauss] {
                        let r = render_reference(base, 7, v, o, cut, filter);
                        assert_frame(&r, *want, *tol, "reference");
                    }
                }
            }
        }
    }

    #[test]
    fn ffd_is_the_mean_consecutive_difference() {
        let frame = |v: f64| Frame {
            n: 2,
            px: vec![[v; 3]; 4],
        };
        let frames = [frame(0.0), frame(0.1), frame(0.1), frame(0.4)];
        let d = ffd(&frames);
        assert!((d - 0.1333).abs() < 1e-4, "ffd {d}");
    }

    #[test]
    fn frame_codes_use_the_exact_curve() {
        let f = Frame {
            n: 1,
            px: vec![[0.5; 3]],
        };
        assert_eq!(frame_codes(&f), vec![[188; 3]]);
    }

    // Added beyond the brief: the ten tests above use constants or theta 0, so they cannot see a swapped axis, a
    // rotation sign or an ignored offset. A 16x16 texture whose R is x/16 and G is y/16 at texel centres, viewed at
    // one texel a pixel: the candidate at offset 0 reads texel (x, y) exactly, at offset (0.5, 0) the mean of texels
    // x and x + 1 (wrapping), and at theta pi/2 texel (15 - y, x); the references, away from the wrap seam, see the
    // same ramp values (a linear ramp's box or symmetric Gaussian mean is its centre value).
    #[test]
    fn the_screen_map_follows_the_view_and_the_offset() {
        let ramp = |x: u32, y: u32| [f64::from(x) / 16.0, f64::from(y) / 16.0, 0.5, 1.0];
        let px: Vec<[f64; 4]> = (0..16)
            .flat_map(|y| (0..16).map(move |x| ramp(x, y)))
            .collect();
        let chain = DecodedChain {
            dims: vec![(16, 16)],
            px: vec![px.clone()],
            srgb_tag: true,
        };
        let mut base = Rgba32F::new(16, 16, [0.0; 4]);
        for (b, p) in base.px.iter_mut().zip(&px) {
            *b = p.map(|v| v as f32);
        }
        let near = |a: [f64; 3], b: [f64; 4], tol: f64, what: &str| {
            for c in 0..3 {
                assert!((a[c] - b[c]).abs() <= tol, "{what}: {a:?} against {b:?}");
            }
        };
        let flat = View {
            sx: 1.0,
            sy: 1.0,
            theta: 0.0,
        };
        let f = render_candidate(&chain, &flat, (0.0, 0.0), None);
        assert_eq!(f.n, 16);
        let half = render_candidate(&chain, &flat, (0.5, 0.0), None);
        for y in 0..16 {
            for x in 0..16 {
                let i = (y * 16 + x) as usize;
                near(f.px[i], ramp(x, y), 1e-12, "offset 0");
                let (a, b) = (ramp(x, y), ramp((x + 1) % 16, y));
                let mean = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, 0.5, 1.0];
                near(half.px[i], mean, 1e-12, "offset 0.5");
            }
        }
        // Both axes of the offset, in the candidate and the reference: off the wrap seam the ramp reads x + 0.25 and
        // y + 0.1 (the box mean of a linear ramp is its centre value).
        let o = OFFSETS[1];
        let c = render_candidate(&chain, &flat, o, None);
        let b = render_reference(&base, 1, &flat, o, None, PixelFilter::Box);
        assert_eq!(b.n, 16);
        for y in 0..15u32 {
            for x in 0..15u32 {
                let i = (y * 16 + x) as usize;
                let want = [
                    (f64::from(x) + o.0) / 16.0,
                    (f64::from(y) + o.1) / 16.0,
                    0.5,
                    1.0,
                ];
                near(c.px[i], want, 1e-12, "candidate offset");
                if x >= 1 && y >= 1 {
                    near(b.px[i], want, 1e-6, "box reference offset");
                }
            }
        }
        let turned = View {
            sx: 1.0,
            sy: 1.0,
            theta: std::f64::consts::FRAC_PI_2,
        };
        let f = render_candidate(&chain, &turned, (0.0, 0.0), None);
        let b = render_reference(&base, 1, &turned, (0.0, 0.0), None, PixelFilter::Box);
        let g = render_reference(&base, 1, &turned, (0.0, 0.0), None, PixelFilter::Gauss);
        for y in 0..16 {
            for x in 0..16 {
                let i = (y * 16 + x) as usize;
                near(f.px[i], ramp(15 - y, x), 1e-9, "theta pi/2");
                if (1..15).contains(&x) && (1..15).contains(&(15 - y)) {
                    near(b.px[i], ramp(15 - y, x), 1e-6, "box theta pi/2");
                }
                if (2..14).contains(&x) && (2..14).contains(&(15 - y)) {
                    near(g.px[i], ramp(15 - y, x), 1e-6, "gauss theta pi/2");
                }
            }
        }
    }

    // Added beyond the brief: the Gaussian pixel filter is truncated at 1.5 pixels from the pixel centre (spec
    // section 1), 24 samples each side, weights symmetric and summing to 1.
    #[test]
    fn the_gaussian_is_truncated_at_one_and_a_half_pixels() {
        let t = gauss_taps();
        assert_eq!(t.len(), 48);
        assert!((t.iter().sum::<f64>() - 1.0).abs() < 1e-12);
        for (k, (a, b)) in t.iter().zip(t.iter().rev()).enumerate() {
            assert_eq!(a, b, "tap {k}");
        }
        // The outermost tap sits 23.5 samples from the centre, the innermost 0.5: exp(-d^2 / (2 * 0.5^2)).
        let (outer, inner) = (23.5f64 / 16.0, 0.5f64 / 16.0);
        let want = (-(outer * outer - inner * inner) / 0.5).exp();
        assert!(
            (t[0] / t[23] - want).abs() < 1e-12,
            "{} against {want}",
            t[0] / t[23]
        );
    }

    // A single white column on black at unit scale and zero offset: the box and the Gaussian disagree at its centre.
    #[test]
    fn a_white_column_separates_the_box_from_the_gaussian() {
        let mut base = Rgba32F::new(64, 64, [0.0, 0.0, 0.0, 1.0]);
        for y in 0..64 {
            *base.at_mut(32, y) = [1.0, 1.0, 1.0, 1.0];
        }
        let v = View {
            sx: 1.0,
            sy: 1.0,
            theta: 0.0,
        };
        let at = |f: &Frame| f.px[5 * f.n as usize + 32];
        let b = render_reference(&base, 7, &v, (0.0, 0.0), None, PixelFilter::Box);
        assert_eq!(b.n, 64);
        for c in at(&b) {
            assert!((c - 0.75).abs() < 1e-9, "box {c}");
        }
        let g = render_reference(&base, 7, &v, (0.0, 0.0), None, PixelFilter::Gauss);
        for c in at(&g) {
            assert!((c - 0.61096227).abs() < 1e-6, "gauss {c}");
        }
    }

    #[test]
    fn a_tagged_midtone_is_decoded_to_light() {
        let level = vec![vec![
            [0, 0, 0, 0],
            [255, 255, 255, 255],
            [128, 128, 128, 128],
            [0, 0, 0, 0],
        ]];
        let tagged = decoded_chain(&level, &[(4, 1)], true);
        // u = 0.625 is the centre of texel 2.
        let s = sample_linear(&tagged, 0.0, 0.625, 0.5);
        for &c in &s[..3] {
            assert!((c - 0.21586).abs() < 1e-4, "tagged midtone {c}");
        }
        assert!(
            (s[3] - 128.0 / 255.0).abs() < 1e-12,
            "tagged alpha {}",
            s[3]
        );
    }

    #[test]
    fn the_alpha_test_comes_before_the_pixel_filter() {
        // Alpha alternates by column, two texels a pixel: half of each pixel's samples pass, so the box mean of
        // foreground 0.75 and background 0.18 is 0.465 (a test after the filter would see alpha 128 and pass).
        let mut base = Rgba32F::new(64, 64, [0.75, 0.75, 0.75, 0.0]);
        for (i, p) in base.px.iter_mut().enumerate() {
            p[3] = if i % 2 == 0 { 1.0 } else { 0.0 };
        }
        let v = View {
            sx: 2.0,
            sy: 2.0,
            theta: 0.0,
        };
        let cut = Some(Cutout {
            threshold: 127,
            compare: AlphaCompare::Gt,
        });
        let b = render_reference(&base, 7, &v, (0.0, 0.0), cut, PixelFilter::Box);
        assert_eq!(b.n, 32);
        assert_frame(&b, 0.465, 1e-9, "box alpha stripes");
    }

    #[test]
    fn ffd_counts_decreases_as_well_as_increases() {
        let frame = |v: f64| Frame {
            n: 2,
            px: vec![[v; 3]; 4],
        };
        // A monotone sequence gives the same total with signed differences (up to its sign), so reversing the
        // frames cannot tell abs() from a missing one. A zigzag has both signs: |0.3|, |-0.2|, |0.3| give 0.8 / 3,
        // where signed differences give -0.4 / 3 (or +0.4 / 3 the other way round).
        let frames = [frame(0.0), frame(0.3), frame(0.1), frame(0.4)];
        let d = ffd(&frames);
        assert!((d - 0.8 / 3.0).abs() < 1e-12, "ffd {d}");
        let reversed = [frame(0.4), frame(0.1), frame(0.3), frame(0.0)];
        let d = ffd(&reversed);
        assert!((d - 0.8 / 3.0).abs() < 1e-12, "reversed ffd {d}");
    }
}
