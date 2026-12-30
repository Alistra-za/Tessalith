//! Test metrics for mip colour, alpha and resampling quality.
// Test-only metrics for the mip quality harness (Note LX1). Cost: `lanczos8_level` makes about 16 * scale
// horizontal taps per destination position (duplicate indices merged), then a vertical pass, and runs once per
// scored colour level and edge mode (wrap, clamp), from the baseline's mip 0 (the harness shares the results across configurations). `overshoot_share` is one separable resample of mip 0, `tile_error` reads
// the level and the matching mip-0 region, and the other metrics are one pass over a level (or over mip 0 for the
// bounds and the reference mask), once per level.
use crate::config::*;
use crate::coverage::passes;
use crate::filter::AxisEdge;
use crate::image::Rgba32F;
use crate::mip_quality::{linear_to_srgb_f64, overlaps};
use rayon::prelude::*;

fn sinc(x: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else {
        let p = std::f64::consts::PI * x;
        p.sin() / p
    }
}

// The Lanczos-8 kernel, `x` in destination texels.
pub(crate) fn lanczos8(x: f64) -> f64 {
    if x.abs() >= 8.0 {
        0.0
    } else {
        sinc(x) * sinc(x / 8.0)
    }
}

// Normalised taps for `m` destination texels from `n` source texels, built like `filter::axis_taps_width` (stretch n/m,
// reach ceil(8 s) + 1, duplicates merged, rows summing to 1) but in the harness's own f64 code.
fn lanczos8_taps(n: u32, m: u32, edge: AxisEdge) -> Vec<Vec<(u32, f64)>> {
    if n == m {
        return (0..n).map(|i| vec![(i, 1.0)]).collect();
    }
    let s = f64::from(n) / f64::from(m);
    let reach = (8.0 * s).ceil() + 1.0;
    let last = i64::from(n) - 1;
    (0..m)
        .map(|i| {
            let centre = (f64::from(i) + 0.5) * s;
            let mut row: Vec<(u32, f64)> = Vec::new();
            for j in (centre - reach).floor() as i64..=(centre + reach).ceil() as i64 {
                let w = lanczos8(((j as f64 + 0.5) - centre) / s);
                if w == 0.0 {
                    continue;
                }
                let k = match edge {
                    AxisEdge::Wrap => j.rem_euclid(i64::from(n)),
                    AxisEdge::Clamp => j.clamp(0, last),
                };
                row.push((k as u32, w));
            }
            row.sort_unstable_by_key(|t| t.0);
            row.dedup_by(|cur, prev| {
                let same = cur.0 == prev.0;
                if same {
                    prev.1 += cur.1;
                }
                same
            });
            let sum: f64 = row.iter().map(|t| t.1).sum();
            if sum == 0.0 {
                let k = (u64::from(i) * u64::from(n) / u64::from(m)).min(last as u64);
                return vec![(k as u32, 1.0)];
            }
            for t in &mut row {
                t.1 /= sum;
            }
            row
        })
        .collect()
}

// The band-limited reference: separable Lanczos-8 of mip 0 (linear light) to `to`, in f64, no clamping.
pub(crate) fn lanczos8_level(base: &Rgba32F, to: (u32, u32), edge: AxisEdge) -> Vec<[f64; 3]> {
    let (w, h) = (to.0 as usize, to.1 as usize);
    let sw = base.width as usize;
    let tx = lanczos8_taps(base.width, to.0, edge);
    let ty = lanczos8_taps(base.height, to.1, edge);
    let mut mid = vec![[0f64; 3]; base.height as usize * w];
    mid.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let line = &base.px[y * sw..(y + 1) * sw];
        for (o, taps) in row.iter_mut().zip(&tx) {
            let mut acc = [0f64; 3];
            for &(k, wt) in taps {
                let px = line[k as usize];
                for c in 0..3 {
                    acc[c] += wt * f64::from(px[c]);
                }
            }
            *o = acc;
        }
    });
    let mut out = vec![[0f64; 3]; w * h];
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, o) in row.iter_mut().enumerate() {
            let mut acc = [0f64; 3];
            for &(k, wt) in &ty[y] {
                let p = mid[k as usize * w + x];
                for c in 0..3 {
                    acc[c] += wt * p[c];
                }
            }
            *o = acc;
        }
    });
    out
}

// The exact sRGB encode (clamped to [0, 1]) rounded to 8-bit codes.
pub(crate) fn srgb_codes(linear: &[[f64; 3]]) -> Vec<[u8; 3]> {
    linear
        .iter()
        .map(|p| p.map(|v| (linear_to_srgb_f64(v) * 255.0).round() as u8))
        .collect()
}

pub(crate) fn srgb_to_linear(v: f64) -> f64 {
    f64::from(texcore::transfer::srgb_to_linear(v as f32))
}

// Mean squared code difference over the masked texels (all when `mask` is None), over the three channels.
pub(crate) fn mse_rgb(a: &[[u8; 3]], b: &[[u8; 3]], mask: Option<&[bool]>) -> f64 {
    debug_assert_eq!(a.len(), b.len());
    let (mut sum, mut n) = (0.0, 0usize);
    for (i, (p, q)) in a.iter().zip(b).enumerate() {
        if mask.is_some_and(|m| !m[i]) {
            continue;
        }
        n += 1;
        for c in 0..3 {
            let d = f64::from(p[c]) - f64::from(q[c]);
            sum += d * d;
        }
    }
    if n == 0 {
        0.0
    } else {
        sum / (3 * n) as f64
    }
}

pub(crate) fn psnr_db(mse: f64) -> f64 {
    10.0 * (255.0f64 * 255.0 / mse.max(1e-10)).log10()
}

// True for the texels within `band` (Chebyshev) of any edge.
pub(crate) fn border_mask(w: u32, h: u32, band: u32) -> Vec<bool> {
    (0..h)
        .flat_map(|y| (0..w).map(move |x| x < band || y < band || w - x <= band || h - y <= band))
        .collect()
}

// Per-texel min and max (linear RGB) over the mip-0 texels each level texel covers.
pub(crate) struct Bounds {
    pub min: Vec<[f64; 3]>,
    pub max: Vec<[f64; 3]>,
}

// Every mip-0 texel with a nonzero `overlaps` weight, on both axes.
pub(crate) fn footprint_bounds(base: &Rgba32F, to: (u32, u32)) -> Bounds {
    let n = to.0 as usize * to.1 as usize;
    let mut b = Bounds {
        min: Vec::with_capacity(n),
        max: Vec::with_capacity(n),
    };
    for y in 0..to.1 {
        for x in 0..to.0 {
            let mut lo = [f64::INFINITY; 3];
            let mut hi = [f64::NEG_INFINITY; 3];
            for (cy, _) in overlaps(y, base.height, to.1) {
                for (cx, _) in overlaps(x, base.width, to.0) {
                    let p = base.at(cx, cy);
                    for c in 0..3 {
                        let v = f64::from(p[c]);
                        lo[c] = lo[c].min(v);
                        hi[c] = hi[c].max(v);
                    }
                }
            }
            b.min.push(lo);
            b.max.push(hi);
        }
    }
    b
}

// The share of texels whose float direct resample (Kaiser at the configuration's `kaiser_width`; edge `ex` across,
// `ey` down, as `mips::resolve_edges` gives them) has a channel outside [0, 1]. Box has no resample: 0.
pub(crate) fn overshoot_share(
    base: &Rgba32F,
    to: (u32, u32),
    f: MipFilter,
    kaiser_width: u8,
    ex: AxisEdge,
    ey: AxisEdge,
) -> f64 {
    if f == MipFilter::Box {
        return 0.0;
    }
    let level = crate::filter::resample_rgb_xy(base, to, f, kaiser_width, ex, ey);
    let out = level
        .px
        .iter()
        .filter(|p| p[..3].iter().any(|v| !(0.0..=1.0).contains(v)))
        .count();
    out as f64 / level.px.len() as f64
}

// Mean of `sum_c |v - clamp(v, min, max)| / 3` over the texels within `reach` (Chebyshev, no wrap) of a mixed
// texel (some channel's footprint range above `edge_range`), mixed ones included; with the count of those texels.
pub(crate) fn halo(
    level_linear: &[[f64; 3]],
    b: &Bounds,
    w: u32,
    h: u32,
    edge_range: f64,
    reach: u32,
) -> (f64, usize) {
    let (w, h) = (w as usize, h as usize);
    debug_assert_eq!(level_linear.len(), w * h);
    let mut counted = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if (0..3).all(|c| b.max[i][c] - b.min[i][c] <= edge_range) {
                continue;
            }
            let r = reach as usize;
            for yy in y.saturating_sub(r)..=(y + r).min(h - 1) {
                for xx in x.saturating_sub(r)..=(x + r).min(w - 1) {
                    counted[yy * w + xx] = true;
                }
            }
        }
    }
    let (mut sum, mut n) = (0.0, 0usize);
    for (i, _) in counted.iter().enumerate().filter(|(_, &c)| c) {
        let v = level_linear[i];
        let excess: f64 = (0..3)
            .map(|c| (v[c] - v[c].clamp(b.min[i][c], b.max[i][c])).abs())
            .sum();
        sum += excess / 3.0;
        n += 1;
    }
    if n == 0 {
        (0.0, 0)
    } else {
        (sum / n as f64, n)
    }
}

// The share of 4x4 bilinear samples per texel (at `(i + 0.5) / 4`, wrapping) whose rounded alpha code passes.
pub(crate) fn bilinear_coverage(
    alpha: &[u8],
    w: u32,
    h: u32,
    threshold: u8,
    compare: AlphaCompare,
) -> f64 {
    let (wi, hi) = (i64::from(w), i64::from(h));
    let at = |x: i64, y: i64| f64::from(alpha[(y.rem_euclid(hi) * wi + x.rem_euclid(wi)) as usize]);
    let mut pass = 0usize;
    for y in 0..hi {
        for x in 0..wi {
            for sy in 0..4 {
                let v = y as f64 + (f64::from(sy) + 0.5) / 4.0 - 0.5;
                let y0 = v.floor();
                let fy = v - y0;
                for sx in 0..4 {
                    let u = x as f64 + (f64::from(sx) + 0.5) / 4.0 - 0.5;
                    let x0 = u.floor();
                    let fx = u - x0;
                    let (xi, yi) = (x0 as i64, y0 as i64);
                    let top = at(xi, yi) * (1.0 - fx) + at(xi + 1, yi) * fx;
                    let bottom = at(xi, yi + 1) * (1.0 - fx) + at(xi + 1, yi + 1) * fx;
                    let code = (top * (1.0 - fy) + bottom * fy).round().clamp(0.0, 255.0) as u8;
                    pass += usize::from(passes(code, threshold, compare));
                }
            }
        }
    }
    pass as f64 / (w as usize * h as usize * 16) as f64
}

// Mip 0's pass mask area-averaged to `to` by `overlaps`; true where at least half of the area passes.
pub(crate) fn reference_mask(
    base_alpha: &[u8],
    base: (u32, u32),
    to: (u32, u32),
    threshold: u8,
    compare: AlphaCompare,
) -> Vec<bool> {
    let area = f64::from(base.0) * f64::from(base.1);
    let mut mask = Vec::with_capacity(to.0 as usize * to.1 as usize);
    for y in 0..to.1 {
        for x in 0..to.0 {
            let mut sum = 0.0;
            for (cy, wy) in overlaps(y, base.1, to.1) {
                for (cx, wx) in overlaps(x, base.0, to.0) {
                    if passes(base_alpha[(cy * base.0 + cx) as usize], threshold, compare) {
                        sum += wy * wx;
                    }
                }
            }
            mask.push(2.0 * sum >= area);
        }
    }
    mask
}

pub(crate) fn iou(a: &[bool], b: &[bool]) -> f64 {
    assert_eq!(a.len(), b.len(), "iou masks must have the same layout");
    let both = a.iter().zip(b).filter(|(x, y)| **x && **y).count();
    let either = a.iter().zip(b).filter(|(x, y)| **x || **y).count();
    if either == 0 {
        1.0
    } else {
        both as f64 / either as f64
    }
}

// Mean absolute pass-share difference over the level's 8x8 tiles (edge tiles partial) against the same region of
// mip 0; None when the level is under 8x8.
pub(crate) fn tile_error(
    level_alpha: &[u8],
    level: (u32, u32),
    base_alpha: &[u8],
    base: (u32, u32),
    threshold: u8,
    compare: AlphaCompare,
) -> Option<f64> {
    if level.0 < 8 || level.1 < 8 {
        return None;
    }
    // Mip-0 texel j covers [j * level, (j + 1) * level) in units of 1/level texels; the tile's region is
    // [t0 * base, t1 * base) in the same units.
    let span = |t0: u32, t1: u32, base_len: u32, level_len: u32| {
        let (lo, hi) = (
            u64::from(t0) * u64::from(base_len),
            u64::from(t1) * u64::from(base_len),
        );
        let step = u64::from(level_len);
        (lo / step..hi.div_ceil(step))
            .map(move |j| (j as u32, (hi.min((j + 1) * step) - lo.max(j * step)) as f64))
            .collect::<Vec<_>>()
    };
    let (mut sum, mut tiles) = (0.0, 0usize);
    for ty in (0..level.1).step_by(8) {
        let ty1 = (ty + 8).min(level.1);
        let rows = span(ty, ty1, base.1, level.1);
        for tx in (0..level.0).step_by(8) {
            let tx1 = (tx + 8).min(level.0);
            let cols = span(tx, tx1, base.0, level.0);
            let mut level_pass = 0usize;
            for y in ty..ty1 {
                for x in tx..tx1 {
                    level_pass += usize::from(passes(
                        level_alpha[(y * level.0 + x) as usize],
                        threshold,
                        compare,
                    ));
                }
            }
            let level_share = level_pass as f64 / ((ty1 - ty) * (tx1 - tx)) as f64;
            let mut base_pass = 0.0;
            for &(cy, wy) in &rows {
                for &(cx, wx) in &cols {
                    if passes(base_alpha[(cy * base.0 + cx) as usize], threshold, compare) {
                        base_pass += wy * wx;
                    }
                }
            }
            let area =
                f64::from(tx1 - tx) * f64::from(base.0) * f64::from(ty1 - ty) * f64::from(base.1);
            sum += (level_share - base_pass / area).abs();
            tiles += 1;
        }
    }
    Some(sum / tiles as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::resample_rgb;

    fn image(w: u32, h: u32, f: impl Fn(u32, u32) -> f32) -> Rgba32F {
        let mut img = Rgba32F::new(w, h, [0.0; 4]);
        for y in 0..h {
            for x in 0..w {
                let v = f(x, y);
                *img.at_mut(x, y) = [v, v, v, 1.0];
            }
        }
        img
    }

    #[test]
    fn lanczos8_kernel_values() {
        assert_eq!(lanczos8(0.0), 1.0);
        for x in [1.0, 2.0, 7.0] {
            assert!(lanczos8(x).abs() < 1e-12, "{x}");
        }
        assert!((lanczos8(0.5) - 0.632536).abs() < 1e-5);
        assert_eq!(lanczos8(8.0), 0.0);
    }

    #[test]
    fn a_constant_stays_constant_under_both_edges() {
        let base = image(12, 7, |_, _| 0.25);
        for edge in [AxisEdge::Wrap, AxisEdge::Clamp] {
            let level = lanczos8_level(&base, (3, 2), edge);
            assert_eq!(level.len(), 6);
            for p in level {
                for v in p {
                    assert!((v - 0.25).abs() < 1e-12, "{edge:?} {v}");
                }
            }
        }
    }

    #[test]
    fn wrap_and_clamp_references_differ_at_a_seam() {
        let base = image(16, 4, |x, _| if x < 8 { 0.0 } else { 1.0 });
        let wrap = lanczos8_level(&base, (4, 1), AxisEdge::Wrap);
        let clamp = lanczos8_level(&base, (4, 1), AxisEdge::Clamp);
        assert_eq!((wrap.len(), clamp.len()), (4, 4));
        assert!((wrap[0][0] - clamp[0][0]).abs() > 1e-3);
        // Texel 0 reaches past the left edge: wrap pulls in the bright far side, clamp repeats the dark edge.
        assert!((wrap[0][0] - 0.046809763).abs() < 1e-6, "{}", wrap[0][0]);
        assert!((clamp[0][0] + 0.012261031).abs() < 1e-6, "{}", clamp[0][0]);
    }

    #[test]
    fn the_vertical_pass_uses_the_same_edges() {
        let base = image(4, 16, |_, y| if y < 8 { 0.0 } else { 1.0 });
        let wrap = lanczos8_level(&base, (1, 4), AxisEdge::Wrap);
        let clamp = lanczos8_level(&base, (1, 4), AxisEdge::Clamp);
        assert!((wrap[0][0] - 0.046809763).abs() < 1e-6, "{}", wrap[0][0]);
        assert!((clamp[0][0] + 0.012261031).abs() < 1e-6, "{}", clamp[0][0]);
    }

    #[test]
    fn srgb_codes_use_the_exact_curve() {
        let codes = srgb_codes(&[[0.5; 3], [0.0; 3], [1.0; 3], [1.5; 3]]);
        assert_eq!(codes, vec![[188; 3], [0; 3], [255; 3], [255; 3]]);
        assert!((srgb_to_linear(188.0 / 255.0) - 0.5).abs() < 3e-3);
    }

    #[test]
    fn psnr_of_one_code_unit_and_of_equal_images() {
        assert!((psnr_db(1.0) - 48.1308).abs() < 1e-4);
        assert!((psnr_db(0.0) - 148.1308).abs() < 1e-4);
    }

    #[test]
    fn mse_counts_masked_texels_only() {
        let a = [[0u8; 3], [10; 3], [0; 3]];
        let b = [[0u8; 3], [0; 3], [2; 3]];
        assert!((mse_rgb(&a, &b, None) - (100.0 + 4.0) / 3.0).abs() < 1e-12);
        let mask = [true, false, true];
        assert!((mse_rgb(&a, &b, Some(&mask)) - 2.0).abs() < 1e-12);
    }

    #[test]
    fn border_mask_marks_three_texels_from_each_edge() {
        let m = border_mask(10, 10, 3);
        assert_eq!((m.iter().filter(|&&b| b).count(), m.len()), (84, 100));
        // (3, 3) and (6, 6) are the first and last texels inside the band.
        assert!(!m[3 * 10 + 3] && !m[6 * 10 + 6] && m[3 * 10 + 2] && m[6 * 10 + 7]);
        let all = border_mask(4, 4, 3);
        assert_eq!(all.len(), 16);
        assert!(all.iter().all(|&b| b));
    }

    #[test]
    fn footprint_bounds_match_a_brute_force_scan_on_odd_sizes() {
        let (sw, sh) = (13u32, 7u32);
        let mut seed = 12345u64;
        let mut base = Rgba32F::new(sw, sh, [0.0; 4]);
        for p in &mut base.px {
            for c in &mut p[..3] {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                *c = ((seed >> 40) as f32) / 16_777_216.0;
            }
        }
        for to in [(5u32, 3u32), (2, 1), (1, 1)] {
            let b = footprint_bounds(&base, to);
            assert_eq!(b.min.len(), (to.0 * to.1) as usize);
            for y in 0..to.1 {
                for x in 0..to.0 {
                    let mut lo = [f64::INFINITY; 3];
                    let mut hi = [f64::NEG_INFINITY; 3];
                    for sy in 0..sh {
                        for sx in 0..sw {
                            let hit = |i: u32, src: u32, dest: u32, j: u32| {
                                let (a, z) = (
                                    u64::from(i) * u64::from(src),
                                    u64::from(i + 1) * u64::from(src),
                                );
                                let (c, d) = (
                                    u64::from(j) * u64::from(dest),
                                    u64::from(j + 1) * u64::from(dest),
                                );
                                a < d && c < z
                            };
                            if hit(x, sw, to.0, sx) && hit(y, sh, to.1, sy) {
                                let p = base.at(sx, sy);
                                for c in 0..3 {
                                    lo[c] = lo[c].min(f64::from(p[c]));
                                    hi[c] = hi[c].max(f64::from(p[c]));
                                }
                            }
                        }
                    }
                    let i = (y * to.0 + x) as usize;
                    assert_eq!(b.min[i], lo, "{to:?} min at {x},{y}");
                    assert_eq!(b.max[i], hi, "{to:?} max at {x},{y}");
                }
            }
        }
    }

    #[test]
    fn overshoot_is_zero_for_box_and_tent_and_positive_for_kaiser_on_a_step() {
        let base = image(32, 8, |x, _| if x < 16 { 0.0 } else { 1.0 });
        let to = (16, 4);
        let (wrap, w3) = (AxisEdge::Wrap, DEFAULT_KAISER_WIDTH);
        let kaiser = overshoot_share(&base, to, MipFilter::Kaiser, w3, wrap, wrap);
        assert!(kaiser > 0.0, "{kaiser}");
        assert_eq!(
            overshoot_share(&base, to, MipFilter::Tent, w3, wrap, wrap),
            0.0
        );
        assert_eq!(
            overshoot_share(&base, to, MipFilter::Box, w3, wrap, wrap),
            0.0
        );
        // The share is the count of out-of-range texels over all texels.
        let level = resample_rgb(&base, to, MipFilter::Kaiser, AxisEdge::Wrap);
        let out = level
            .px
            .iter()
            .filter(|p| p[..3].iter().any(|v| !(0.0..=1.0).contains(v)))
            .count();
        assert!((kaiser - out as f64 / 64.0).abs() < 1e-12);
    }

    // Out-of-range texels of the 16x4 Kaiser level of the 32x8 step (4 columns around the step, 4 rows).
    const OVERSHOOT_STEP_TEXELS: usize = 16;

    #[test]
    fn overshoot_sees_a_step_in_green_alone() {
        let mut base = Rgba32F::new(32, 8, [0.0, 0.0, 0.0, 1.0]);
        for y in 0..8 {
            for x in 16..32 {
                base.at_mut(x, y)[1] = 1.0;
            }
        }
        let share = overshoot_share(
            &base,
            (16, 4),
            MipFilter::Kaiser,
            DEFAULT_KAISER_WIDTH,
            AxisEdge::Wrap,
            AxisEdge::Wrap,
        );
        assert_eq!(share, OVERSHOOT_STEP_TEXELS as f64 / 64.0);
    }

    /// The step transposed (down, not across) and scored with its own edge per axis: Clamp down sees one step, Wrap
    /// down a second one at the seam, so the first axis's edge routed into both arguments changes the count.
    #[test]
    fn overshoot_takes_each_axis_its_own_edge() {
        let base = image(8, 32, |_, y| if y < 16 { 0.0 } else { 1.0 });
        let to = (4, 16);
        let share =
            |ex, ey| overshoot_share(&base, to, MipFilter::Kaiser, DEFAULT_KAISER_WIDTH, ex, ey);
        // 2 of the 16 rows overshoot with clamp down, 4 with wrap down; 4 columns each.
        assert_eq!(share(AxisEdge::Wrap, AxisEdge::Clamp), 2.0 * 4.0 / 64.0);
        assert_eq!(share(AxisEdge::Wrap, AxisEdge::Wrap), 4.0 * 4.0 / 64.0);
    }

    fn flat_bounds(lo_hi: &[(f64, f64)]) -> Bounds {
        Bounds {
            min: lo_hi.iter().map(|&(l, _)| [l; 3]).collect(),
            max: lo_hi.iter().map(|&(_, h)| [h; 3]).collect(),
        }
    }

    #[test]
    fn halo_counts_the_neighbours_of_an_edge() {
        let b = flat_bounds(&[(0.2, 0.2), (0.2, 0.8), (0.8, 0.8), (0.8, 0.8)]);
        let v: Vec<[f64; 3]> = [0.1, 0.5, 0.9, 0.8].iter().map(|&x| [x; 3]).collect();
        let (mean, n) = halo(&v, &b, 4, 1, 0.1, 3);
        assert!((mean - 0.05).abs() < 1e-12, "{mean}");
        assert_eq!(n, 4);
        let (mean, n) = halo(&v, &b, 4, 1, 0.1, 0);
        assert_eq!((mean, n), (0.0, 1));
        let flat = flat_bounds(&[(0.2, 0.2); 4]);
        assert_eq!(halo(&v, &flat, 4, 1, 0.1, 3), (0.0, 0));
        // No wrap: the mixed texel at x = 0 of a 9 wide level reaches x = 3, not x = 8.
        let mut spec = vec![(0.5, 0.5); 9];
        spec[0] = (0.1, 0.9);
        let b9 = flat_bounds(&spec);
        let v9 = vec![[0.5; 3]; 9];
        assert_eq!(halo(&v9, &b9, 9, 1, 0.1, 3).1, 4);
    }

    #[test]
    fn halo_reach_is_chebyshev_and_clipped_in_two_dimensions() {
        // One mixed corner of a 3x3 level at reach 1: itself, two edge neighbours and the diagonal.
        let mut spec = vec![(0.5, 0.5); 9];
        spec[0] = (0.1, 0.9);
        let b = flat_bounds(&spec);
        let v = vec![[0.5; 3]; 9];
        assert_eq!(halo(&v, &b, 3, 3, 0.1, 1).1, 4);
    }

    #[test]
    fn bilinear_coverage_of_a_half_mask_is_half() {
        let alpha: Vec<u8> = (0..64).map(|i| if i % 8 < 4 { 255 } else { 0 }).collect();
        assert_eq!(bilinear_coverage(&alpha, 8, 8, 127, AlphaCompare::Gt), 0.5);
    }

    #[test]
    fn bilinear_coverage_interpolates_and_wraps_before_rounding() {
        // Point sampling gives 1/2, clamped bilinear 3/8, truncated codes 0; wrapped and rounded gives 1/4.
        assert_eq!(bilinear_coverage(&[0, 4], 2, 1, 3, AlphaCompare::Gt), 0.25);
    }

    #[test]
    fn reference_mask_weights_partial_overlaps() {
        // Each 2x1 footprint holds one third of passing area, so an unweighted vote would say true.
        let m = reference_mask(&[0, 255, 0], (3, 1), (2, 1), 127, AlphaCompare::Gt);
        assert_eq!(m, vec![false, false]);
    }

    #[test]
    #[should_panic(expected = "same layout")]
    fn iou_rejects_masks_of_different_lengths() {
        iou(&[false], &[false, true]);
    }

    #[test]
    fn reference_mask_thresholds_the_area_mean_at_half() {
        let m = reference_mask(&[255, 255, 255, 0], (4, 1), (2, 1), 127, AlphaCompare::Gt);
        assert_eq!(m, vec![true, true]);
        let m = reference_mask(&[255, 0, 0, 0], (4, 1), (2, 1), 127, AlphaCompare::Gt);
        assert_eq!(m, vec![true, false]);
    }

    #[test]
    fn iou_hand_cases() {
        let (t, f) = (true, false);
        assert!((iou(&[t, t, f, f], &[t, f, t, f]) - 1.0 / 3.0).abs() < 1e-12);
        assert_eq!(iou(&[f, f], &[f, f]), 1.0);
    }

    #[test]
    fn tile_error_is_zero_when_shares_match_and_none_below_8() {
        let level: Vec<u8> = (0..64)
            .map(|i| if (i % 8 + i / 8) % 3 == 0 { 255 } else { 0 })
            .collect();
        let mut base = Vec::new();
        for y in 0..16usize {
            for x in 0..16usize {
                base.push(level[(y / 2) * 8 + x / 2]);
            }
        }
        let e = tile_error(&level, (8, 8), &base, (16, 16), 127, AlphaCompare::Gt).unwrap();
        assert!(e.abs() < 1e-12, "{e}");
        // A base that is all opaque against a level with a third of it passing is off by the share.
        let opaque = vec![255u8; 256];
        let e = tile_error(&level, (8, 8), &opaque, (16, 16), 127, AlphaCompare::Gt).unwrap();
        assert!((e - 43.0 / 64.0).abs() < 1e-12, "{e}");
        let small = vec![255u8; 16];
        assert_eq!(
            tile_error(&small, (4, 4), &base, (16, 16), 127, AlphaCompare::Gt),
            None
        );
    }

    #[test]
    fn tile_error_scores_each_tile_and_the_partial_edge_tile_alike() {
        // Level 9x8: only the last column passes. Base 18x16: only the first two columns pass. Both cover a
        // ninth of the image, so one global coverage difference is 0; the tiles are off by 1/8 and 1.
        let level: Vec<u8> = (0..72).map(|i| if i % 9 == 8 { 255 } else { 0 }).collect();
        let base: Vec<u8> = (0..288).map(|i| if i % 18 < 2 { 255 } else { 0 }).collect();
        let e = tile_error(&level, (9, 8), &base, (18, 16), 127, AlphaCompare::Gt).unwrap();
        assert!((e - 9.0 / 16.0).abs() < 1e-12, "{e}");
    }
}
