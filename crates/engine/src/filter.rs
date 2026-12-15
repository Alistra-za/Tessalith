//! Mip and resize filters (spec §5.5, DECISIONS S-mips-2).
use crate::config::{Category, MipEdge, MipFilter, Profile, Subtype, DEFAULT_KAISER_WIDTH};
use crate::image::Rgba32F;
use crate::profile::{self, Stage as Timing};
use rayon::prelude::*;

const NOT_SRGB_COLOUR: &str =
    "tent, Mitchell and Kaiser are for sRGB colour only; this texture uses box";
const HDR_NOT_COLOUR: &str = "HDR mips use box, tent or Kaiser, and tent or Kaiser only on colour or HDR maps without alpha weighting";
const ALPHA_WEIGHTED: &str =
    "alpha-tested and blended colour takes box, tent or Kaiser; Mitchell rings at cutout edges";
const CUBE_KAISER: &str = "a cubemap builds its mips in direction space; Kaiser does not apply";

/// Why `p.mips.filter` cannot be used for this profile (S-mips-2), or Ok. Box is always allowed. Tent, Mitchell
/// and Kaiser need sRGB colour; alpha-weighted sRGB colour takes box, tent or Kaiser (Notes FM28, NQ1). An HDR
/// format (`is_hdr()`) on a colour or HDR sub-type without alpha weighting takes tent or Kaiser, Kaiser not on a
/// cubemap (Note LZ2); policy turns that Kaiser into tent for an image with a value above 1 (CFG-FILTER-RANGE). An
/// HDR Kaiser result is clamped to [0, 1] like sRGB (KF-C18, `mips::clamp_rgb_filtered`); HDR box and tent keep
/// values above 1.
pub fn filter_allowed(p: &Profile) -> Result<(), &'static str> {
    use crate::ops::{domain_for, Domain};
    let f = p.mips.filter;
    if f == MipFilter::Box {
        return Ok(());
    }
    let domain = domain_for(p);
    if domain.is_hdr() {
        if !matches!(f, MipFilter::Tent | MipFilter::Kaiser) {
            return Err("HDR mips use box, tent or Kaiser");
        }
        if !matches!(p.category, Category::Color | Category::Hdr) {
            return Err(HDR_NOT_COLOUR);
        }
        // Its faces get their own area resize and a direction-space chain with no tap tables.
        if f == MipFilter::Kaiser && p.subtype == Subtype::Cubemap {
            return Err(CUBE_KAISER);
        }
    } else if p.category != Category::Color || domain != Domain::LinearLight {
        return Err(NOT_SRGB_COLOUR);
    }
    if p.alpha_weighted_mips() {
        if domain.is_hdr() {
            return Err(HDR_NOT_COLOUR);
        }
        if !matches!(f, MipFilter::Tent | MipFilter::Kaiser) {
            return Err(ALPHA_WEIGHTED);
        }
    }
    Ok(())
}

/// Kernel support in destination texels (RESULTS-2 B8, S-mips-4), Kaiser at the default width 3.
#[cfg(test)]
pub fn radius(f: MipFilter) -> f64 {
    radius_w(f, DEFAULT_KAISER_WIDTH)
}

/// Kernel support with Kaiser at half-width `kaiser_width` (`mips.kaiser_width`, Note LX8); the other filters ignore it.
pub fn radius_w(f: MipFilter, kaiser_width: u8) -> f64 {
    match f {
        MipFilter::Box => 0.5,
        MipFilter::Tent => 1.0,
        MipFilter::Mitchell => 2.0,
        MipFilter::Kaiser => f64::from(kaiser_width),
    }
}

/// Modified Bessel I0 as the 25-term power series `Σ_{k=0}^{24} ((z/2)^k / k!)²`.
fn bessel_i0(z: f64) -> f64 {
    let (mut term, mut sum) = (1.0f64, 1.0f64);
    for k in 1..25 {
        term *= z / 2.0 / k as f64;
        sum += term * term;
    }
    sum
}

fn sinc(t: f64) -> f64 {
    if t == 0.0 {
        return 1.0;
    }
    let a = std::f64::consts::PI * t;
    a.sin() / a
}

/// Kernel weight at `x` destination texels from the centre, as RESULTS-2 B8 measured them (S-mips-4): tent,
/// Mitchell B = C = 1/3, Kaiser width 3, alpha 4, stretch 1. Box is the unit box of half-width 0.5.
pub fn kernel(f: MipFilter, x: f64) -> f64 {
    kernel_w(f, x, DEFAULT_KAISER_WIDTH)
}

/// [`kernel`] with Kaiser at half-width `kaiser_width`, which sets both its cutoff and its Bessel window; alpha stays 4
/// and stretch 1 at every width (Note LX8). The other filters ignore it.
pub fn kernel_w(f: MipFilter, x: f64, kaiser_width: u8) -> f64 {
    let a = x.abs();
    match f {
        MipFilter::Box => f64::from(u8::from(a <= 0.5)),
        MipFilter::Tent => (1.0 - a).max(0.0),
        MipFilter::Mitchell => {
            const B: f64 = 1.0 / 3.0;
            const C: f64 = 1.0 / 3.0;
            if a < 1.0 {
                ((12.0 - 9.0 * B - 6.0 * C) * a * a * a
                    + (-18.0 + 12.0 * B + 6.0 * C) * a * a
                    + (6.0 - 2.0 * B))
                    / 6.0
            } else if a < 2.0 {
                ((-B - 6.0 * C) * a * a * a
                    + (6.0 * B + 30.0 * C) * a * a
                    + (-12.0 * B - 48.0 * C) * a
                    + (8.0 * B + 24.0 * C))
                    / 6.0
            } else {
                0.0
            }
        }
        MipFilter::Kaiser => kaiser_kernel(x, kaiser_width, bessel_i0(KAISER_ALPHA)),
    }
}

/// The Kaiser window's alpha, at every width (Note LX8).
const KAISER_ALPHA: f64 = 4.0;

#[cfg(all(test, debug_assertions))]
thread_local! {
    /// Test-only count of [`kaiser_kernel`] calls on this thread (debug builds only, so the release test exe that the
    /// timing harness runs carries no counter).
    static KAISER_KERNEL_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// [`kernel_w`]'s Kaiser arm, with `bessel_i0(KAISER_ALPHA)` passed in as `i0_alpha` so a tap table computes it once.
fn kaiser_kernel(x: f64, kaiser_width: u8, i0_alpha: f64) -> f64 {
    const STRETCH: f64 = 1.0;
    #[cfg(all(test, debug_assertions))]
    KAISER_KERNEL_CALLS.with(|c| c.set(c.get() + 1));
    let t = x / f64::from(kaiser_width);
    if t.abs() < 1.0 {
        sinc(x * STRETCH) * bessel_i0(KAISER_ALPHA * (1.0 - t * t).sqrt()) / i0_alpha
    } else {
        0.0
    }
}

/// Samples of the Kaiser kernel averaged over one source texel (NVTT 2's `Filter::sampleBox`).
const KAISER_SAMPLES: u32 = 32;

/// The Kaiser weight of source texel `j` (spanning `[j, j + 1]`) for a destination texel centred at `centre`, both in
/// source texels, with stretch `s = n/m`: the kernel's mean at the texel's 32 evenly spaced midpoints, as NVTT 2
/// does, and NVTT 3.2.5 matched it on the measured stripe (Note LX8). Cost: 32 kernel calls per tap, in the tap setup only.
fn kaiser_texel_mean(j: f64, centre: f64, s: f64, kaiser_width: u8, i0_alpha: f64) -> f64 {
    let n = f64::from(KAISER_SAMPLES);
    let sum: f64 = (0..KAISER_SAMPLES)
        .map(|k| {
            kaiser_kernel(
                ((j + (f64::from(k) + 0.5) / n) - centre) / s,
                kaiser_width,
                i0_alpha,
            )
        })
        .sum();
    sum / n
}

/// How many source texels either side of a destination centre `axis_taps` visits: `ceil(radius · n/m) + 1`.
fn tap_reach(n: u32, m: u32, f: MipFilter, kaiser_width: u8) -> f64 {
    let s = f64::from(n) / f64::from(m);
    (radius_w(f, kaiser_width) * s).ceil() + 1.0
}

/// The capacity of each tap row `axis_taps` builds: 1 when the axis keeps its size, else `2·reach + 2`, every
/// source texel the row's loop can visit (`floor(c − reach) ..= ceil(c + reach)` with a whole `reach`). The rows are
/// allocated at exactly this, so `api::job_bytes` charges the allocation (MQ-C17).
pub(crate) fn tap_row_capacity(n: u32, m: u32, f: MipFilter, kaiser_width: u8) -> usize {
    if n == m {
        1
    } else {
        2 * tap_reach(n, m, f, kaiser_width) as usize + 2
    }
}

/// The raw-weight vector [`axis_taps_width`] holds while it builds one Kaiser table at an integer stretch
/// (`n != m`, `n % m == 0`): `tap_row_capacity` weights of 8 B. 0 for any other filter or stretch.
pub(crate) fn kaiser_raw_bytes(n: u32, m: u32, f: MipFilter, kaiser_width: u8) -> u64 {
    if f == MipFilter::Kaiser && n != m && n.is_multiple_of(m) {
        tap_row_capacity(n, m, f, kaiser_width) as u64 * std::mem::size_of::<f64>() as u64
    } else {
        0
    }
}

/// Row 0's raw Kaiser weights, one per source texel its loop visits (`floor(c0 − reach) ..= ceil(c0 + reach)`), for
/// an integer stretch (`n != m`, `n % m == 0`); `None` otherwise. With `s` whole, row `i`'s centre is `c0 + i·s`, so
/// translating `j` and the centre by the same whole number leaves every one of the 32 sample arguments bit-identical:
/// each row reads these weights at `j − floor(c_i − reach)`. At a fractional stretch the translation is not exact.
fn kaiser_raw_row0(n: u32, m: u32, kaiser_width: u8, i0_alpha: f64) -> Option<Vec<f64>> {
    let f = MipFilter::Kaiser;
    if n == m || !n.is_multiple_of(m) {
        return None;
    }
    let s = f64::from(n) / f64::from(m);
    let reach = tap_reach(n, m, f, kaiser_width);
    let centre = 0.5 * s;
    let mut raw = Vec::with_capacity(tap_row_capacity(n, m, f, kaiser_width));
    for j in (centre - reach).floor() as i64..=(centre + reach).ceil() as i64 {
        raw.push(kaiser_texel_mean(
            j as f64,
            centre,
            s,
            kaiser_width,
            i0_alpha,
        ));
    }
    Some(raw)
}

/// The raw weights [`axis_taps_width`] caches for `(n, m)` at `kaiser_width`; `None` when it caches none.
#[cfg(test)]
pub(crate) fn kaiser_raw_weights(n: u32, m: u32, kaiser_width: u8) -> Option<Vec<f64>> {
    kaiser_raw_row0(n, m, kaiser_width, bessel_i0(KAISER_ALPHA))
}

/// The bytes one `axis_taps` table holds: `m` rows, each a `Vec` header and [`tap_row_capacity`] entries.
pub(crate) fn tap_table_bytes(n: u32, m: u32, f: MipFilter, kaiser_width: u8) -> u64 {
    let entry = std::mem::size_of::<(u32, f64)>() as u64;
    let row = std::mem::size_of::<Vec<(u32, f64)>>() as u64;
    u64::from(m) * (row + tap_row_capacity(n, m, f, kaiser_width) as u64 * entry)
}

/// One axis's resolved edge: `mips.edge = auto` is settled to one of these by `mips::resolve_edges`, so the taps
/// have no unresolved case (Note NR6a).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AxisEdge {
    Wrap,
    Clamp,
}

impl From<AxisEdge> for MipEdge {
    fn from(e: AxisEdge) -> Self {
        match e {
            AxisEdge::Wrap => MipEdge::Wrap,
            AxisEdge::Clamp => MipEdge::Clamp,
        }
    }
}

/// [`axis_taps_width`] at the default Kaiser width ([`DEFAULT_KAISER_WIDTH`]), like [`resample_rgb`].
#[cfg(test)]
pub(crate) fn axis_taps(n: u32, m: u32, f: MipFilter, edge: AxisEdge) -> Vec<Vec<(u32, f64)>> {
    axis_taps_width(n, m, f, DEFAULT_KAISER_WIDTH, edge)
}

/// Normalised `(source index, weight)` taps for each of `m` destination texels resampled from `n` source texels
/// (RESULTS-2 B8 `weight_matrix`, generalised to any n -> m; S-mips-4). The kernel is stretched by `n/m`, so a
/// downscale widens it in source texels. Tent and Mitchell take the kernel at each source texel's centre; Kaiser,
/// at half-width `kaiser_width`, takes its mean over the texel ([`kaiser_texel_mean`], Note LX8); the other filters
/// ignore the width. Edges wrap or clamp; duplicate indices are merged and each row sums to 1. Cost: runs once per
/// axis per level of an output and once per axis of a down resize; Kaiser's 32 kernel calls per tap are spent here,
/// never in the texel loops that read the taps, and a wider Kaiser makes longer rows (the texel loops scale with the
/// width). At an integer stretch Kaiser computes row 0's raw weights once ([`kaiser_raw_row0`]) and every row reads
/// them, so the kernel is called `(row length) x 32` times, not `m` times that; the bytes are the per-row ones. That
/// vector is live while the table builds ([`kaiser_raw_bytes`]). Not used for Box: the box chain is the recursive pair/area path in [`crate::mips`]. `auto` is resolved
/// to an [`AxisEdge`] before this (`mips::resolve_edges`, Note NR6a).
pub(crate) fn axis_taps_width(
    n: u32,
    m: u32,
    f: MipFilter,
    kaiser_width: u8,
    edge: AxisEdge,
) -> Vec<Vec<(u32, f64)>> {
    debug_assert!(n >= 1 && m >= 1, "axis_taps {n} -> {m}");
    debug_assert!(n >= m, "axis_taps downscales only: {n} -> {m}");
    if n == m {
        return (0..n).map(|i| vec![(i, 1.0)]).collect();
    }
    let s = f64::from(n) / f64::from(m);
    let reach = tap_reach(n, m, f, kaiser_width);
    let capacity = tap_row_capacity(n, m, f, kaiser_width);
    let last = i64::from(n) - 1;
    let i0_alpha = bessel_i0(KAISER_ALPHA);
    let raw = if f == MipFilter::Kaiser {
        kaiser_raw_row0(n, m, kaiser_width, i0_alpha)
    } else {
        None
    };
    (0..m)
        .map(|i| {
            let centre = (f64::from(i) + 0.5) * s;
            let mut row: Vec<(u32, f64)> = Vec::with_capacity(capacity);
            let first = (centre - reach).floor() as i64;
            for j in first..=(centre + reach).ceil() as i64 {
                let w = if let Some(raw) = &raw {
                    raw[(j - first) as usize]
                } else if f == MipFilter::Kaiser {
                    kaiser_texel_mean(j as f64, centre, s, kaiser_width, i0_alpha)
                } else {
                    kernel(f, ((j as f64 + 0.5) - centre) / s)
                };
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

/// [`resample_rgb_xy`] with `edge` on both axes and Kaiser at the default width 3. Profile-driven resamples pass
/// the profile's width to [`resample_rgb_xy`].
#[cfg(test)]
pub(crate) fn resample_rgb(src: &Rgba32F, to: (u32, u32), f: MipFilter, edge: AxisEdge) -> Rgba32F {
    resample_rgb_xy(src, to, f, DEFAULT_KAISER_WIDTH, edge, edge)
}

/// Separable polyphase resample of RGB to `(w, h)` (RESULTS-2 B8, S-mips-4): horizontal then vertical, each tap
/// row accumulated in f64, Kaiser at half-width `kaiser_width` (the other filters ignore it). `ex` builds the
/// horizontal taps, `ey` the vertical ones; both resolved ([`AxisEdge`]). Alpha of the
/// result is 0.0; there is no clamping here (the caller clamps overshoot).
pub(crate) fn resample_rgb_xy(
    src: &Rgba32F,
    to: (u32, u32),
    f: MipFilter,
    kaiser_width: u8,
    ex: AxisEdge,
    ey: AxisEdge,
) -> Rgba32F {
    resample_core::<3>(src, to, f, kaiser_width, ex, ey)
}

/// Alpha-weighted tent (Note FM28): the taps of [`resample_rgb_xy`] with `MipFilter::Tent`, each multiplied by the
/// source alpha, RGB divided by the weighted sum. Where that sum is 0 (every tap transparent) the plain tent RGB is
/// used. Alpha of the result is 0.0; the caller keeps the area-exact box alpha (S-mips-2).
#[cfg(test)]
pub(crate) fn resample_rgb_weighted(src: &Rgba32F, to: (u32, u32), edge: AxisEdge) -> Rgba32F {
    resample_rgb_weighted_xy(src, to, edge, edge)
}

/// `resample_rgb_weighted` with its own edge per axis, for the weighted pass and its plain fallback alike.
pub(crate) fn resample_rgb_weighted_xy(
    src: &Rgba32F,
    to: (u32, u32),
    ex: AxisEdge,
    ey: AxisEdge,
) -> Rgba32F {
    let (tent, w) = (MipFilter::Tent, DEFAULT_KAISER_WIDTH);
    let mut out = resample_core::<4>(src, to, tent, w, ex, ey);
    if out.px.iter().any(|p| p[3] < 0.0) {
        let plain = resample_core::<3>(src, to, tent, w, ex, ey);
        for (o, d) in out.px.iter_mut().zip(&plain.px) {
            if o[3] < 0.0 {
                *o = *d;
            }
        }
    }
    out
}

/// The guard of [`resample_rgb_weighted_kaiser_xy`]: a texel keeps its weighted Kaiser colour only where the Kaiser
/// weight sum (its Kaiser-filtered alpha) is at least this, and at least [`WEIGHTED_KAISER_TENT_SHARE`] of the weighted
/// tent's sum (Note NQ2).
pub const WEIGHTED_KAISER_MIN_SUM: f64 = 1.0 / 255.0;
/// See [`WEIGHTED_KAISER_MIN_SUM`].
pub const WEIGHTED_KAISER_TENT_SHARE: f64 = 0.5;

/// Alpha-weighted Kaiser RGB at half-width `kaiser_width`: each tap is multiplied by the source alpha and RGB divided
/// by the weighted sum. Kaiser's negative lobes can leave that sum tiny or negative next to transparent texels, so a
/// texel whose sum is under max([`WEIGHTED_KAISER_MIN_SUM`], [`WEIGHTED_KAISER_TENT_SHARE`] x the weighted tent's
/// sum) takes the weighted tent colour ([`resample_rgb_weighted_xy`], bit for bit), or the plain tent where the tent
/// sum is not positive. Alpha of the result is 0.0; there is no clamping here (the caller clamps overshoot). Note NQ2.
pub(crate) fn resample_rgb_weighted_kaiser_xy(
    src: &Rgba32F,
    to: (u32, u32),
    kaiser_width: u8,
    ex: AxisEdge,
    ey: AxisEdge,
) -> Rgba32F {
    let mut out = resample_core_sums::<4, true>(src, to, MipFilter::Kaiser, kaiser_width, ex, ey);
    let tent = resample_core_sums::<4, true>(src, to, MipFilter::Tent, kaiser_width, ex, ey);
    let mut plain: Option<Rgba32F> = None;
    for (i, o) in out.px.iter_mut().enumerate() {
        let t = tent.px[i];
        let floor = WEIGHTED_KAISER_MIN_SUM.max(WEIGHTED_KAISER_TENT_SHARE * f64::from(t[3]));
        if f64::from(o[3]) >= floor {
            o[3] = 0.0;
            continue;
        }
        *o = if t[3] > 0.0 {
            [t[0], t[1], t[2], 0.0]
        } else {
            let p = plain.get_or_insert_with(|| {
                resample_core::<3>(src, to, MipFilter::Tent, kaiser_width, ex, ey)
            });
            p.px[i]
        };
    }
    out
}

/// The alpha channel of `src` resampled to `to` with tent taps from `axis_taps` (`ex` across, `ey` down), separable, horizontal then vertical,
/// accumulated in f64 with an f64 intermediate (Note LX6: the rank alpha of a tent-ranked coverage fit, never
/// stored). Tent only, so no Kaiser width reaches it (MQ-C17). Row-major, `to.0` values a row.
pub(crate) fn resample_alpha(
    src: &Rgba32F,
    to: (u32, u32),
    ex: AxisEdge,
    ey: AxisEdge,
) -> Vec<f32> {
    debug_assert!(src.width >= 1 && src.height >= 1 && to.0 >= 1 && to.1 >= 1);
    let (tent, w) = (MipFilter::Tent, DEFAULT_KAISER_WIDTH);
    let tx = axis_taps_width(src.width, to.0, tent, w, ex);
    let ty = axis_taps_width(src.height, to.1, tent, w, ey);
    let (sw, dw) = (src.width as usize, to.0 as usize);
    // Each sum folds from +0.0, so an all-zero footprint ranks as +0.0 under `total_cmp`.
    let mut mid = vec![0f64; src.height as usize * dw];
    mid.par_chunks_mut(dw).enumerate().for_each(|(y, row)| {
        let line = &src.px[y * sw..(y + 1) * sw];
        for (o, taps) in row.iter_mut().zip(&tx) {
            *o = taps.iter().fold(0.0f64, |acc, &(k, wt)| {
                acc + wt * f64::from(line[k as usize][3])
            });
        }
    });
    let mut out = vec![0f32; dw * to.1 as usize];
    out.par_chunks_mut(dw)
        .zip(ty.par_iter())
        .for_each(|(row, taps)| {
            for (x, o) in row.iter_mut().enumerate() {
                let a = taps
                    .iter()
                    .fold(0.0f64, |acc, &(k, wt)| acc + wt * mid[k as usize * dw + x]);
                *o = a as f32;
            }
        });
    out
}

/// The polyphase pass over `N` accumulator channels: `N == 3` is the plain RGB resample, `N == 4` the alpha-weighted
/// one, which multiplies each tap by the source alpha, keeps the weight sum in the fourth channel and divides by it.
/// A weighted texel with no weight comes back with alpha -1.0 for [`resample_rgb_weighted_xy`] to fill in. The plain
/// path has a 3-channel intermediate and does the same arithmetic as before. The edge pair only picks which taps are
/// built, once per axis; the loops below never read it.
fn resample_core<const N: usize>(
    src: &Rgba32F,
    to: (u32, u32),
    f: MipFilter,
    kaiser_width: u8,
    ex: AxisEdge,
    ey: AxisEdge,
) -> Rgba32F {
    resample_core_sums::<N, false>(src, to, f, kaiser_width, ex, ey)
}

/// [`resample_core`]; with `SUMS` a weighted texel with weight keeps its weight sum in alpha (at least
/// `f32::MIN_POSITIVE`, so a positive sum never reads as 0), for the guard of [`resample_rgb_weighted_kaiser_xy`].
fn resample_core_sums<const N: usize, const SUMS: bool>(
    src: &Rgba32F,
    (w, h): (u32, u32),
    f: MipFilter,
    kaiser_width: u8,
    ex: AxisEdge,
    ey: AxisEdge,
) -> Rgba32F {
    const { assert!(N == 3 || N == 4) };
    let weighted = N == 4;
    debug_assert!(src.width >= 1 && src.height >= 1 && w >= 1 && h >= 1);
    #[cfg(test)]
    pass_marks::mark(None);
    let tx = axis_taps_width(src.width, w, f, kaiser_width, ex);
    #[cfg(test)]
    pass_marks::mark(Some(pass_marks::Part::TapsX));
    // A square resample with equal edges has equal tables: borrow the horizontal one (no clone).
    let ty_own;
    let ty: &[Vec<(u32, f64)>] = if src.width == src.height && w == h && ex == ey {
        &tx
    } else {
        ty_own = axis_taps_width(src.height, h, f, kaiser_width, ey);
        &ty_own
    };
    #[cfg(test)]
    pass_marks::mark(Some(pass_marks::Part::TapsY));
    let (sw, dw) = (src.width as usize, w as usize);
    let mut mid = vec![[0f32; N]; src.height as usize * dw];
    let rows = mid.par_chunks_mut(dw).enumerate();
    let horizontal = |(y, row): (usize, &mut [[f32; N]])| {
        let line = &src.px[y * sw..(y + 1) * sw];
        for (o, taps) in row.iter_mut().zip(&tx) {
            let mut acc = [0f64; N];
            for &(k, wt) in taps {
                let px = line[k as usize];
                let wt = if weighted { wt * f64::from(px[3]) } else { wt };
                for (a, v) in acc.iter_mut().zip(&px[..3]) {
                    *a += wt * f64::from(*v);
                }
                if let Some(sum) = acc.get_mut(3) {
                    *sum += wt;
                }
            }
            // Saturate: a huge finite source must not become Inf, then NaN in the vertical pass.
            *o = acc.map(|v| v.clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32);
        }
    };
    match profile::capture() {
        None => rows.for_each(horizontal),
        Some(cap) => {
            let _join = profile::span(Timing::RowJoin);
            rows.for_each(|row| {
                let _row = cap.span(Timing::FilterRows);
                horizontal(row);
            });
        }
    }
    #[cfg(test)]
    pass_marks::mark(Some(pass_marks::Part::Horizontal));
    let mut out = Rgba32F::new(w, h, [0.0; 4]);
    let rows = out.px.par_chunks_mut(dw).zip(ty.par_iter());
    let vertical = |(row, taps): (&mut [[f32; 4]], &Vec<(u32, f64)>)| {
        for (x, o) in row.iter_mut().enumerate() {
            let mut acc = [0f64; N];
            for &(k, wt) in taps {
                for (a, v) in acc.iter_mut().zip(mid[k as usize * dw + x]) {
                    *a += wt * f64::from(v);
                }
            }
            let wsum = acc.get(3).copied().unwrap_or(1.0);
            *o = if !weighted {
                [acc[0] as f32, acc[1] as f32, acc[2] as f32, 0.0]
            } else if wsum > 0.0 {
                let [r, g, b] = [acc[0], acc[1], acc[2]].map(|v| (v / wsum) as f32);
                let sum = if SUMS {
                    (wsum as f32).max(f32::MIN_POSITIVE)
                } else {
                    0.0
                };
                [r, g, b, sum]
            } else {
                [0.0, 0.0, 0.0, -1.0]
            };
        }
    };
    match profile::capture() {
        None => rows.for_each(vertical),
        Some(cap) => {
            let _join = profile::span(Timing::RowJoin);
            rows.for_each(|row| {
                let _row = cap.span(Timing::FilterRows);
                vertical(row);
            });
        }
    }
    #[cfg(test)]
    pass_marks::mark(Some(pass_marks::Part::Vertical));
    out
}

/// Test-only pass marks for the faster-Kaiser timing harness (`kaiser_timing`): `resample_core` marks its entry and
/// the end of each part, and [`pass_marks::record`] returns each part's time since the previous mark. Recording is
/// per thread: `record` must run on the thread that calls `resample_core` (inside a pool's `install`, never around
/// it). Cost when recording is off: one thread-local read per mark, five marks per resample.
#[cfg(test)]
pub(crate) mod pass_marks {
    use std::cell::RefCell;
    use std::time::{Duration, Instant};

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Part {
        TapsX,
        TapsY,
        Horizontal,
        Vertical,
    }

    struct Recording {
        last: Instant,
        parts: Vec<(Part, Duration)>,
        /// Every mark in call order, entry marks as `None`.
        events: Vec<Option<Part>>,
    }

    thread_local! {
        static RECORDING: RefCell<Option<Recording>> = const { RefCell::new(None) };
    }

    /// Puts back the recording state `record` found, also when `f` panics.
    struct Restore(Option<Option<Recording>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(prev) = self.0.take() {
                RECORDING.with(|r| *r.borrow_mut() = prev);
            }
        }
    }

    /// Runs `f` with recording on for the current thread and returns each part's duration, in call order.
    pub(crate) fn record<T>(f: impl FnOnce() -> T) -> (T, Vec<(Part, Duration)>) {
        let (out, mine) = run(f);
        (out, mine.map(|m| m.parts).unwrap_or_default())
    }

    /// Runs `f` with recording on and returns every mark in call order: `None` for an entry, `Some(part)` for a part end.
    pub(crate) fn record_events<T>(f: impl FnOnce() -> T) -> (T, Vec<Option<Part>>) {
        let (out, mine) = run(f);
        (out, mine.map(|m| m.events).unwrap_or_default())
    }

    fn run<T>(f: impl FnOnce() -> T) -> (T, Option<Recording>) {
        let fresh = Recording {
            last: Instant::now(),
            parts: Vec::new(),
            events: Vec::new(),
        };
        let mut restore = Restore(Some(RECORDING.with(|r| r.replace(Some(fresh)))));
        let out = f();
        let prev = restore.0.take().expect("set above");
        let mine = RECORDING.with(|r| r.replace(prev));
        (out, mine)
    }

    /// `None` marks the reference instant (the entry of a resample); `Some(part)` ends that part. A no-op unless
    /// [`record`] is running on this thread.
    pub(super) fn mark(p: Option<Part>) {
        RECORDING.with(|r| {
            if let Some(rec) = r.borrow_mut().as_mut() {
                let now = Instant::now();
                rec.events.push(p);
                if let Some(p) = p {
                    rec.parts.push((p, now - rec.last));
                }
                rec.last = now;
            }
        });
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // The keyless guard for the mip quality opt-ins (Note LX4): a verbatim copy of `axis_taps`, `resample_core` and
    // `resample_rgb_weighted` as they stood before them, over a test-only edge type so a new `AxisEdge` variant
    // cannot break it. Never edit these; a change that moves default bytes must fail against them. Cost: the same
    // as the production resample, once per call.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum FrozenEdge {
        Wrap,
        Clamp,
    }

    /// The two edge types paired at the boundary, with no conversion function (so no wildcard arm).
    pub(crate) const EDGE_PAIRS: [(AxisEdge, FrozenEdge); 2] = [
        (AxisEdge::Wrap, FrozenEdge::Wrap),
        (AxisEdge::Clamp, FrozenEdge::Clamp),
    ];

    pub(crate) fn frozen_axis_taps(
        n: u32,
        m: u32,
        f: MipFilter,
        edge: FrozenEdge,
    ) -> Vec<Vec<(u32, f64)>> {
        debug_assert!(n >= 1 && m >= 1, "axis_taps {n} -> {m}");
        debug_assert!(n >= m, "axis_taps downscales only: {n} -> {m}");
        if n == m {
            return (0..n).map(|i| vec![(i, 1.0)]).collect();
        }
        let s = f64::from(n) / f64::from(m);
        let reach = (radius(f) * s).ceil() + 1.0;
        let last = i64::from(n) - 1;
        (0..m)
            .map(|i| {
                let centre = (f64::from(i) + 0.5) * s;
                let mut row: Vec<(u32, f64)> = Vec::new();
                for j in (centre - reach).floor() as i64..=(centre + reach).ceil() as i64 {
                    let w = kernel(f, ((j as f64 + 0.5) - centre) / s);
                    if w == 0.0 {
                        continue;
                    }
                    let k = match edge {
                        FrozenEdge::Wrap => j.rem_euclid(i64::from(n)),
                        FrozenEdge::Clamp => j.clamp(0, last),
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

    pub(crate) fn frozen_resample_rgb(
        src: &Rgba32F,
        to: (u32, u32),
        f: MipFilter,
        edge: FrozenEdge,
    ) -> Rgba32F {
        frozen_resample_core::<3>(src, to, f, edge)
    }

    pub(crate) fn frozen_resample_rgb_weighted(
        src: &Rgba32F,
        to: (u32, u32),
        edge: FrozenEdge,
    ) -> Rgba32F {
        let mut out = frozen_resample_core::<4>(src, to, MipFilter::Tent, edge);
        if out.px.iter().any(|p| p[3] < 0.0) {
            let plain = frozen_resample_core::<3>(src, to, MipFilter::Tent, edge);
            for (o, d) in out.px.iter_mut().zip(&plain.px) {
                if o[3] < 0.0 {
                    *o = *d;
                }
            }
        }
        out
    }

    fn frozen_resample_core<const N: usize>(
        src: &Rgba32F,
        (w, h): (u32, u32),
        f: MipFilter,
        edge: FrozenEdge,
    ) -> Rgba32F {
        const { assert!(N == 3 || N == 4) };
        let weighted = N == 4;
        debug_assert!(src.width >= 1 && src.height >= 1 && w >= 1 && h >= 1);
        let tx = frozen_axis_taps(src.width, w, f, edge);
        let ty = frozen_axis_taps(src.height, h, f, edge);
        let (sw, dw) = (src.width as usize, w as usize);
        let mut mid = vec![[0f32; N]; src.height as usize * dw];
        let rows = mid.par_chunks_mut(dw).enumerate();
        let horizontal = |(y, row): (usize, &mut [[f32; N]])| {
            let line = &src.px[y * sw..(y + 1) * sw];
            for (o, taps) in row.iter_mut().zip(&tx) {
                let mut acc = [0f64; N];
                for &(k, wt) in taps {
                    let px = line[k as usize];
                    let wt = if weighted { wt * f64::from(px[3]) } else { wt };
                    for (a, v) in acc.iter_mut().zip(&px[..3]) {
                        *a += wt * f64::from(*v);
                    }
                    if let Some(sum) = acc.get_mut(3) {
                        *sum += wt;
                    }
                }
                // Saturate: a huge finite source must not become Inf, then NaN in the vertical pass.
                *o = acc.map(|v| v.clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32);
            }
        };
        match profile::capture() {
            None => rows.for_each(horizontal),
            Some(cap) => {
                let _join = profile::span(Timing::RowJoin);
                rows.for_each(|row| {
                    let _row = cap.span(Timing::FilterRows);
                    horizontal(row);
                });
            }
        }
        let mut out = Rgba32F::new(w, h, [0.0; 4]);
        let rows = out.px.par_chunks_mut(dw).zip(ty.par_iter());
        let vertical = |(row, taps): (&mut [[f32; 4]], &Vec<(u32, f64)>)| {
            for (x, o) in row.iter_mut().enumerate() {
                let mut acc = [0f64; N];
                for &(k, wt) in taps {
                    for (a, v) in acc.iter_mut().zip(mid[k as usize * dw + x]) {
                        *a += wt * f64::from(v);
                    }
                }
                let wsum = acc.get(3).copied().unwrap_or(1.0);
                *o = if !weighted {
                    [acc[0] as f32, acc[1] as f32, acc[2] as f32, 0.0]
                } else if wsum > 0.0 {
                    let [r, g, b] = [acc[0], acc[1], acc[2]].map(|v| (v / wsum) as f32);
                    [r, g, b, 0.0]
                } else {
                    [0.0, 0.0, 0.0, -1.0]
                };
            }
        };
        match profile::capture() {
            None => rows.for_each(vertical),
            Some(cap) => {
                let _join = profile::span(Timing::RowJoin);
                rows.for_each(|row| {
                    let _row = cap.span(Timing::FilterRows);
                    vertical(row);
                });
            }
        }
        out
    }

    // The faster-Kaiser guard (Note LZ): a verbatim copy of today's Kaiser taps and resample, self-contained. It calls
    // no production function or constant of this file (its own sinc, Bessel I0, kernel, texel mean, sample count and
    // reach), so a production change cannot move both sides. Never edit these after the faster-Kaiser plan's Task 2.
    const FROZEN_KAISER_SAMPLES: u32 = 32;

    fn frozen_bessel_i0(z: f64) -> f64 {
        let (mut term, mut sum) = (1.0f64, 1.0f64);
        for k in 1..25 {
            term *= z / 2.0 / k as f64;
            sum += term * term;
        }
        sum
    }

    fn frozen_sinc(t: f64) -> f64 {
        if t == 0.0 {
            return 1.0;
        }
        let a = std::f64::consts::PI * t;
        a.sin() / a
    }

    fn frozen_kaiser_kernel(x: f64, width: u8) -> f64 {
        const ALPHA: f64 = 4.0;
        const STRETCH: f64 = 1.0;
        let t = x / f64::from(width);
        if t.abs() < 1.0 {
            frozen_sinc(x * STRETCH) * frozen_bessel_i0(ALPHA * (1.0 - t * t).sqrt())
                / frozen_bessel_i0(ALPHA)
        } else {
            0.0
        }
    }

    fn frozen_kaiser_texel_mean(j: f64, centre: f64, s: f64, width: u8) -> f64 {
        let n = f64::from(FROZEN_KAISER_SAMPLES);
        let sum: f64 = (0..FROZEN_KAISER_SAMPLES)
            .map(|k| frozen_kaiser_kernel(((j + (f64::from(k) + 0.5) / n) - centre) / s, width))
            .sum();
        sum / n
    }

    /// Row `i`'s visit sequence `(j, raw weight)` in visit order, before the zero skip, fold, sort and merge.
    pub(crate) fn frozen_kaiser_raw_row(n: u32, m: u32, width: u8, i: u32) -> Vec<(i64, f64)> {
        let s = f64::from(n) / f64::from(m);
        let reach = (f64::from(width) * s).ceil() + 1.0;
        let centre = (f64::from(i) + 0.5) * s;
        (((centre - reach).floor() as i64)..=((centre + reach).ceil() as i64))
            .map(|j| (j, frozen_kaiser_texel_mean(j as f64, centre, s, width)))
            .collect()
    }

    pub(crate) fn frozen_kaiser_axis_taps(
        n: u32,
        m: u32,
        width: u8,
        edge: FrozenEdge,
    ) -> Vec<Vec<(u32, f64)>> {
        if n == m {
            return (0..n).map(|i| vec![(i, 1.0)]).collect();
        }
        let last = i64::from(n) - 1;
        (0..m)
            .map(|i| {
                let mut row: Vec<(u32, f64)> = Vec::new();
                for (j, w) in frozen_kaiser_raw_row(n, m, width, i) {
                    if w == 0.0 {
                        continue;
                    }
                    let k = match edge {
                        FrozenEdge::Wrap => j.rem_euclid(i64::from(n)),
                        FrozenEdge::Clamp => j.clamp(0, last),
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

    pub(crate) fn frozen_kaiser_resample(
        src: &Rgba32F,
        (w, h): (u32, u32),
        width: u8,
        ex: FrozenEdge,
        ey: FrozenEdge,
    ) -> Rgba32F {
        let tx = frozen_kaiser_axis_taps(src.width, w, width, ex);
        let ty = frozen_kaiser_axis_taps(src.height, h, width, ey);
        let (sw, dw) = (src.width as usize, w as usize);
        let mut mid = vec![[0f32; 3]; src.height as usize * dw];
        mid.par_chunks_mut(dw)
            .enumerate()
            .for_each(|(y, row): (usize, &mut [[f32; 3]])| {
                let line = &src.px[y * sw..(y + 1) * sw];
                for (o, taps) in row.iter_mut().zip(&tx) {
                    let mut acc = [0f64; 3];
                    for &(k, wt) in taps {
                        let px = line[k as usize];
                        for (a, v) in acc.iter_mut().zip(&px[..3]) {
                            *a += wt * f64::from(*v);
                        }
                    }
                    *o = acc.map(|v| v.clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32);
                }
            });
        let mut out = Rgba32F::new(w, h, [0.0; 4]);
        out.px.par_chunks_mut(dw).zip(ty.par_iter()).for_each(
            |(row, taps): (&mut [[f32; 4]], &Vec<(u32, f64)>)| {
                for (x, o) in row.iter_mut().enumerate() {
                    let mut acc = [0f64; 3];
                    for &(k, wt) in taps {
                        for (a, v) in acc.iter_mut().zip(mid[k as usize * dw + x]) {
                            *a += wt * f64::from(v);
                        }
                    }
                    *o = [acc[0] as f32, acc[1] as f32, acc[2] as f32, 0.0];
                }
            },
        );
        out
    }

    /// The seeded fixture of the frozen guards: a `w`x`h` image of LCG noise with RGB in [0, 0.25) left of the middle
    /// column and [0.75, 1) from it, alpha in [0, 1). Noise alone stays inside its footprints; the hard step makes
    /// Mitchell and Kaiser ring, so a footprint clamp on Mitchell, or one missing from Kaiser, would change the
    /// chain and resize bytes the guards built on it pin (Note NQ3).
    pub(crate) fn guard_image(w: u32, h: u32, seed: u32) -> Rgba32F {
        let mut seed = seed;
        let mut rnd = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / 16_777_216.0
        };
        let mut img = Rgba32F::new(w, h, [0.0; 4]);
        for (i, p) in img.px.iter_mut().enumerate() {
            let low = (i as u32 % w) < w / 2;
            let rgb = |v: f32| if low { v * 0.25 } else { 0.75 + v * 0.25 };
            *p = [rgb(rnd()), rgb(rnd()), rgb(rnd()), rnd()];
        }
        img
    }

    /// KF-C3 and KF-C18 in small: the HDR path's Kaiser chain, clamped at 1 like sRGB, equals the sRGB path's Kaiser
    /// chain from the same linear mip 0, exactly (an f32 value comparison: signed zeros agree, NaN differs). A 64x32
    /// hard 0/1 step, so an unclamped chain would ring above 1 (the comparison is not vacuous). Catches Kaiser still
    /// refused on HDR (its box chain differs), a different width, edge or arithmetic on the HDR side, and the clamp
    /// at 1 missing (the overshoot above 1 differs from sRGB's 1).
    #[test]
    fn hdr_and_srgb_kaiser_chains_agree() {
        use crate::config::{AlphaPolicy, ColorTag, Format, Target};
        use crate::ops::{preprocess_with, SourceTransfer};
        let mut img = Rgba32F::new(64, 32, [0.0, 0.0, 0.0, 1.0]);
        for (i, px) in img.px.iter_mut().enumerate() {
            if i % 64 >= 32 {
                px[..3].copy_from_slice(&[1.0; 3]);
            }
        }
        let reg = crate::presets::PresetRegistry::builtin().unwrap();
        let mut srgb = reg.base_profile(Target::Cs, Subtype::Glow);
        srgb.format = Format::Bc7;
        srgb.color.tag = ColorTag::Unorm;
        srgb.alpha.policy = AlphaPolicy::Remove;
        srgb.mips.filter = MipFilter::Kaiser;
        let mut hdr = srgb.clone();
        hdr.format = Format::Bc6hUf16;
        hdr.color.tag = ColorTag::NotApplicable;
        let chain = |p: &Profile| {
            let w = preprocess_with(img.clone(), p, SourceTransfer::Stored);
            crate::mips::build_chain_for_output(&w, p, None, Subtype::Glow)
        };
        // The K3 harness's own comparison (`kaiser_timing::k3`).
        let levels = crate::kaiser_timing::k3::compare(&chain(&hdr), &chain(&srgb)).unwrap();
        assert_eq!(levels.len(), 6, "64x32 has levels 1 to 6");
        assert_eq!(levels.iter().map(|l| l.differing).sum::<u64>(), 0);
        assert_eq!(levels.iter().map(|l| l.above_one).sum::<u64>(), 0);
    }

    /// Pin of existing behaviour (Note LX4): today's resample equals its frozen copy bit for bit in all four lanes,
    /// for tent and Mitchell and for the weighted tent (whose seeded alpha has some zero-weight texels). Kaiser left
    /// the list when its taps became the mean over each source texel (Note LX8, ruling MQ-C12).
    #[test]
    fn the_resample_matches_its_frozen_copy() {
        let img = guard_image(37, 23, 0x7a11);
        let lanes = |a: &Rgba32F, b: &Rgba32F| {
            a.px.len() == b.px.len()
                && a.px
                    .iter()
                    .zip(&b.px)
                    .all(|(x, y)| (0..4).all(|c| x[c].to_bits() == y[c].to_bits()))
        };
        for to in [(18, 11), (9, 5), (1, 1)] {
            for (edge, fe) in EDGE_PAIRS {
                for f in [MipFilter::Tent, MipFilter::Mitchell] {
                    let (a, b) = (
                        resample_rgb(&img, to, f, edge),
                        frozen_resample_rgb(&img, to, f, fe),
                    );
                    assert!(lanes(&a, &b), "{f:?} {edge:?} {to:?}");
                }
                let (a, b) = (
                    resample_rgb_weighted(&img, to, edge),
                    frozen_resample_rgb_weighted(&img, to, fe),
                );
                assert!(lanes(&a, &b), "weighted {edge:?} {to:?}");
            }
        }
        // A fully transparent row exercises the weighted fallback.
        let mut clear = img.clone();
        for p in &mut clear.px[..37 * 4] {
            p[3] = 0.0;
        }
        for (edge, fe) in EDGE_PAIRS {
            let (a, b) = (
                resample_rgb_weighted(&clear, (18, 11), edge),
                frozen_resample_rgb_weighted(&clear, (18, 11), fe),
            );
            assert!(lanes(&a, &b), "weighted fallback {edge:?}");
        }
    }

    /// Pin (passes at RED; the mutation `KAISER_SAMPLES` 32 -> 16 in production makes it fail): Kaiser's resample and
    /// tap tables equal the self-contained frozen copy bit for bit, at widths 3, 6 and 8, both edges on each axis.
    /// Catches a later change to any Kaiser bit (fewer samples, another reach, another kernel or fold order).
    #[test]
    fn kaiser_matches_its_frozen_copy() {
        for img in [guard_image(37, 23, 0x7a11), guard_image(64, 32, 0x2b)] {
            for to in [(18, 11), (9, 5), (1, 1), (32, 16), (4, 2)] {
                for width in [3u8, 6, 8] {
                    for (ex, fx) in EDGE_PAIRS {
                        for (ey, fy) in EDGE_PAIRS {
                            let a = resample_rgb_xy(&img, to, MipFilter::Kaiser, width, ex, ey);
                            let b = frozen_kaiser_resample(&img, to, width, fx, fy);
                            assert!(
                                bits_equal(&a, &b),
                                "{}x{} to {to:?} width {width} {ex:?}/{ey:?}",
                                img.width,
                                img.height
                            );
                        }
                    }
                }
            }
        }
        for (n, m) in [
            (64, 32),
            (64, 16),
            (1024, 512),
            (1024, 1),
            (1000, 125),
            (1000, 62),
            (5, 2),
            (3, 1),
            (37, 9),
            (8192, 2),
        ] {
            for width in [3u8, 6, 8] {
                for (edge, fe) in EDGE_PAIRS {
                    let a = axis_taps_width(n, m, MipFilter::Kaiser, width, edge);
                    let b = frozen_kaiser_axis_taps(n, m, width, fe);
                    let same = a.len() == b.len()
                        && a.iter().zip(&b).all(|(x, y)| {
                            x.len() == y.len()
                                && x.iter()
                                    .zip(y)
                                    .all(|(p, q)| p.0 == q.0 && p.1.to_bits() == q.1.to_bits())
                        });
                    assert!(same, "taps {n} -> {m} width {width} {edge:?}");
                }
            }
        }
    }

    /// Kernel calls `f` makes on this thread (debug builds carry the counter).
    #[cfg(debug_assertions)]
    fn kernel_calls<T>(f: impl FnOnce() -> T) -> (T, usize) {
        KAISER_KERNEL_CALLS.with(|c| c.set(0));
        let out = f();
        (out, KAISER_KERNEL_CALLS.with(std::cell::Cell::get))
    }

    /// Kaiser taps make `(row length) x 32` kernel calls at an integer stretch (one raw row, shared by every row), and
    /// `m` times that at a fractional one; a square resample with equal edges builds one table. Catches no reuse
    /// (1024 -> 128 would count 128 x 51 x 32), reuse at a fractional stretch (1000 -> 62 would count too few), and a
    /// vertical table rebuilt for equal axes (the 32 -> 8 resample would count double one table).
    #[cfg(debug_assertions)]
    #[test]
    fn kaiser_taps_reuse_the_raw_weights_only_at_integer_stretch() {
        let k = MipFilter::Kaiser;
        let (_, c) = kernel_calls(|| axis_taps_width(1024, 128, k, 3, AxisEdge::Wrap));
        // Hand value: s = 8, reach = 25, so at most 2 * 25 + 2 = 52 texels x 32 calls = 1664.
        assert_eq!(tap_reach(1024, 128, k, 3), 25.0);
        assert!(c <= 52 * 32, "{c} calls at 1024 -> 128");
        assert!(c >= 51 * 32, "{c} calls at 1024 -> 128 (one raw row)");
        let (_, c) = kernel_calls(|| axis_taps_width(1000, 62, k, 3, AxisEdge::Wrap));
        let s = 1000.0 / 62.0;
        let reach = tap_reach(1000, 62, k, 3);
        let visited: usize = (0..62)
            .map(|i| {
                let centre = (f64::from(i) + 0.5) * s;
                ((centre + reach).ceil() as i64 - (centre - reach).floor() as i64 + 1) as usize
            })
            .sum();
        assert_eq!(c, 32 * visited, "no reuse at 1000 -> 62");
        let img = guard_image(32, 32, 9);
        let (_, one) = kernel_calls(|| axis_taps_width(32, 8, k, 3, AxisEdge::Wrap));
        let (_, clamp) = kernel_calls(|| axis_taps_width(32, 8, k, 3, AxisEdge::Clamp));
        let (_, same) =
            kernel_calls(|| resample_rgb_xy(&img, (8, 8), k, 3, AxisEdge::Wrap, AxisEdge::Wrap));
        assert_eq!(same, one, "equal edges build one table");
        let (_, mixed) =
            kernel_calls(|| resample_rgb_xy(&img, (8, 8), k, 3, AxisEdge::Wrap, AxisEdge::Clamp));
        assert_eq!(mixed, one + clamp, "different edges build both");
    }

    /// Kaiser taps equal the frozen copy bit for bit (a pin at RED: the old code already matched; the mutation that
    /// drops the `n % m == 0` condition reuses rows at any stretch and must fail it at 1000 -> 62 and 5 -> 2), and the
    /// premises the reuse rests on hold. Catches normalised-row reuse (edge rows differ), raw reuse at a fractional
    /// stretch (rows differ in bits), a kernel that is not exact under translation (rows differ at 1024 -> 128), and a
    /// vertical table borrowed when it is not equal.
    #[test]
    fn kaiser_taps_match_the_frozen_taps_bit_for_bit() {
        let k = MipFilter::Kaiser;
        for (n, m) in [
            (64, 32),
            (64, 16),
            (1024, 512),
            (1024, 1),
            (1000, 125),
            (1000, 62),
            (5, 2),
            (3, 1),
            (37, 9),
            (8192, 2),
            (16, 4),
            (48, 16),
            (96, 32),
        ] {
            for width in [3u8, 6, 8] {
                for (edge, fe) in EDGE_PAIRS {
                    let a = axis_taps_width(n, m, k, width, edge);
                    let b = frozen_kaiser_axis_taps(n, m, width, fe);
                    let same = a.len() == b.len()
                        && a.iter().zip(&b).all(|(x, y)| {
                            x.len() == y.len()
                                && x.iter()
                                    .zip(y)
                                    .all(|(p, q)| p.0 == q.0 && p.1.to_bits() == q.1.to_bits())
                        });
                    assert!(same, "taps {n} -> {m} width {width} {edge:?}");
                }
            }
        }
        // Premise 1: at the clamped edge a normalised row differs from an inner one, by offset from the centre.
        let t = frozen_kaiser_axis_taps(64, 16, 3, FrozenEdge::Clamp);
        let by_offset = |i: usize| -> Vec<(i64, u64)> {
            t[i].iter()
                .map(|&(k, w)| (i64::from(k) - 4 * i as i64, w.to_bits()))
                .collect()
        };
        let (edge_row, inner_row) = (by_offset(0), by_offset(8));
        let differs_at_a_shared_offset = edge_row
            .iter()
            .any(|&(o, wa)| inner_row.iter().any(|&(p, wb)| o == p && wa != wb));
        assert!(
            differs_at_a_shared_offset,
            "edge rows differ in weight bits at an offset both share"
        );
        // Premise 2: at a fractional stretch the raw weights differ from row to row.
        let raw_bits = |n, m, i| -> Vec<u64> {
            frozen_kaiser_raw_row(n, m, 3, i)
                .iter()
                .map(|r| r.1.to_bits())
                .collect()
        };
        assert_ne!(raw_bits(5, 2, 0), raw_bits(5, 2, 1), "5 -> 2 rows differ");
        // Premise 3: at an integer stretch they are the same bits on every row.
        let row0 = raw_bits(1024, 128, 0);
        for i in [1, 64, 127] {
            assert_eq!(raw_bits(1024, 128, i), row0, "1024 -> 128 row {i}");
        }
        assert_eq!(
            kaiser_raw_weights(1024, 128, 3)
                .unwrap()
                .iter()
                .map(|w| w.to_bits())
                .collect::<Vec<_>>(),
            row0
        );
        assert!(kaiser_raw_weights(1000, 62, 3).is_none());
        // The vertical table is borrowed for a square resample with equal edges, and only then.
        let img = guard_image(32, 32, 9);
        for (e, fe) in EDGE_PAIRS {
            let a = resample_rgb_xy(&img, (8, 8), k, 3, e, e);
            assert!(bits_equal(
                &a,
                &frozen_kaiser_resample(&img, (8, 8), 3, fe, fe)
            ));
        }
        let a = resample_rgb_xy(&img, (8, 8), k, 3, AxisEdge::Wrap, AxisEdge::Clamp);
        let b = frozen_kaiser_resample(&img, (8, 8), 3, FrozenEdge::Wrap, FrozenEdge::Clamp);
        assert!(bits_equal(&a, &b), "mixed edges");
    }

    /// Every lane of `a` equals `b`'s bit for bit.
    fn bits_equal(a: &Rgba32F, b: &Rgba32F) -> bool {
        (a.width, a.height) == (b.width, b.height)
            && a.px.len() == b.px.len()
            && a.px
                .iter()
                .zip(&b.px)
                .all(|(x, y)| (0..4).all(|c| x[c].to_bits() == y[c].to_bits()))
    }

    /// The test-only pass marks (faster-Kaiser plan, Task 1) bracket one resample: each `resample_core` call records
    /// tap setup x, tap setup y, the horizontal and the vertical pass once each, in that order, on the calling thread
    /// and inside a 1-thread pool, and the image is the same with recording on or off (both runs use the instrumented
    /// code, so this does not pin the image against the pre-mark build; the frozen-copy tests do). Catches a mark
    /// inside a row loop (a part more than once), a missing mark, a missing entry mark (the event log lacks the
    /// `None` before each quadruple), recording that leaks across calls, and recording that changes output.
    #[test]
    fn the_pass_marks_bracket_one_resample() {
        use pass_marks::{record, record_events, Part};
        use std::time::Duration;
        const FOUR: [Part; 4] = [Part::TapsX, Part::TapsY, Part::Horizontal, Part::Vertical];
        let names = |parts: &[(Part, Duration)]| parts.iter().map(|p| p.0).collect::<Vec<_>>();
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap();
        // No target is larger than its source on either axis (`axis_taps_width` downscales only).
        let cases = [
            (guard_image(37, 23, 0x7a11), vec![(18, 11), (9, 5), (1, 1)]),
            (
                guard_image(64, 64, 0x6464),
                vec![(32, 32), (18, 11), (9, 5), (1, 1)],
            ),
        ];
        let filters = [
            (MipFilter::Kaiser, 3),
            (MipFilter::Kaiser, 6),
            (MipFilter::Tent, DEFAULT_KAISER_WIDTH),
            (MipFilter::Mitchell, DEFAULT_KAISER_WIDTH),
        ];
        let edges = [
            (AxisEdge::Wrap, AxisEdge::Clamp),
            (AxisEdge::Clamp, AxisEdge::Wrap),
        ];
        for (img, sizes) in &cases {
            for &to in sizes {
                for (f, width) in filters {
                    for (ex, ey) in edges {
                        let at = format!(
                            "{}x{} -> {to:?} {f:?} width {width} {ex:?}/{ey:?}",
                            img.width, img.height
                        );
                        let run = || resample_rgb_xy(img, to, f, width, ex, ey);
                        let plain = run();
                        assert!(record(|| ()).1.is_empty(), "{at}: a call outside record");
                        let (marked, parts) = record(run);
                        assert_eq!(names(&parts), FOUR, "{at}");
                        assert!(
                            bits_equal(&marked, &plain),
                            "{at}: the marks changed the image"
                        );
                        run();
                        assert!(record(|| ()).1.is_empty(), "{at}: recording leaked");
                        let (_, parts) = pool.install(|| record(run));
                        assert_eq!(names(&parts), FOUR, "{at}: 1-thread pool");
                    }
                }
            }
        }
        // The transparent-rows fixture of `the_resample_matches_its_frozen_copy`, clamped down, so output row 0 reads
        // only transparent rows and the weighted tent runs its plain fallback: two resamples, two quadruples.
        let mut clear = guard_image(37, 23, 0x7a11);
        for p in &mut clear.px[..37 * 4] {
            p[3] = 0.0;
        }
        let (ex, ey) = (AxisEdge::Wrap, AxisEdge::Clamp);
        let weighted = resample_core::<4>(
            &clear,
            (18, 11),
            MipFilter::Tent,
            DEFAULT_KAISER_WIDTH,
            ex,
            ey,
        );
        assert!(
            weighted.px.iter().any(|p| p[3] < 0.0),
            "premise: some texel has no weight, so the fallback runs"
        );
        let (_, parts) = record(|| resample_rgb_weighted_xy(&clear, (18, 11), ex, ey));
        assert_eq!(names(&parts), [FOUR, FOUR].concat(), "weighted fallback");
        // Each resample marks its own entry, so tap setup x never includes work outside the call: two resamples log
        // an entry mark before each quadruple, in order (no timing involved).
        let (img, to) = (&cases[0].0, (18, 11));
        let (_, events) = record_events(|| {
            resample_rgb_xy(img, to, MipFilter::Kaiser, 3, ex, ey);
            resample_rgb_xy(img, to, MipFilter::Kaiser, 3, ex, ey);
        });
        let quad = || FOUR.map(Some);
        let want: Vec<Option<Part>> = [[None].as_slice(), &quad(), &[None], &quad()].concat();
        assert_eq!(events, want, "an entry mark opens each resample");
    }

    /// Pin (passes at RED): the one-edge forms are the `_xy` forms with that edge on both axes, bit for bit.
    #[test]
    fn the_one_edge_resample_is_the_xy_form_with_that_edge_twice() {
        for (w, h, to) in [(16, 8, (4, 2)), (13, 7, (5, 3))] {
            let img = guard_image(w, h, 0x2b);
            for edge in [AxisEdge::Wrap, AxisEdge::Clamp] {
                for f in [MipFilter::Tent, MipFilter::Mitchell, MipFilter::Kaiser] {
                    let (a, b) = (
                        resample_rgb(&img, to, f, edge),
                        resample_rgb_xy(&img, to, f, DEFAULT_KAISER_WIDTH, edge, edge),
                    );
                    assert!(bits_equal(&a, &b), "{f:?} {edge:?} {w}x{h} -> {to:?}");
                }
                let (a, b) = (
                    resample_rgb_weighted(&img, to, edge),
                    resample_rgb_weighted_xy(&img, to, edge, edge),
                );
                assert!(bits_equal(&a, &b), "weighted {edge:?} {w}x{h} -> {to:?}");
            }
        }
    }

    /// Each axis takes its own edge. An axis kept at its size has identity taps, so its edge reads nothing, and the
    /// `_xy` form must equal the frozen one-edge resample under the other axis's edge, bit for bit. The first three
    /// lines of the resampled axis are transparent and the last opaque, so the weighted tent's first output line has
    /// no weight under clamp (the plain fallback runs) and some under wrap: the fallback's edge is checked too.
    #[test]
    fn the_xy_forms_take_each_axis_its_own_edge() {
        let (mut tall, mut wide) = (guard_image(8, 16, 0x51de), guard_image(16, 8, 0x51de));
        for (i, p) in tall.px.iter_mut().enumerate() {
            match i / 8 {
                0..=2 => p[3] = 0.0,
                15 => p[3] = 1.0,
                _ => {}
            }
        }
        for (i, p) in wide.px.iter_mut().enumerate() {
            match i % 16 {
                0..=2 => p[3] = 0.0,
                15 => p[3] = 1.0,
                _ => {}
            }
        }
        for (other, _) in EDGE_PAIRS {
            for (edge, fe) in EDGE_PAIRS {
                for f in [MipFilter::Tent, MipFilter::Mitchell, MipFilter::Kaiser] {
                    // Kaiser's taps are no longer the frozen ones (Note LX8, MQ-C12): its reference is the live
                    // one-edge resample, which still tells a swapped or reused edge apart.
                    let one_edge = |img: &Rgba32F| match f {
                        MipFilter::Kaiser => resample_rgb(img, (8, 8), f, edge),
                        _ => frozen_resample_rgb(img, (8, 8), f, fe),
                    };
                    let want = one_edge(&tall);
                    let got = resample_rgb_xy(&tall, (8, 8), f, DEFAULT_KAISER_WIDTH, other, edge);
                    assert!(
                        bits_equal(&got, &want),
                        "{f:?} across {other:?}, down {edge:?}"
                    );
                    let want = one_edge(&wide);
                    let got = resample_rgb_xy(&wide, (8, 8), f, DEFAULT_KAISER_WIDTH, edge, other);
                    assert!(
                        bits_equal(&got, &want),
                        "{f:?} across {edge:?}, down {other:?}"
                    );
                }
                let want = frozen_resample_rgb_weighted(&tall, (8, 8), fe);
                let got = resample_rgb_weighted_xy(&tall, (8, 8), other, edge);
                assert!(
                    bits_equal(&got, &want),
                    "weighted across {other:?}, down {edge:?}"
                );
                let want = frozen_resample_rgb_weighted(&wide, (8, 8), fe);
                let got = resample_rgb_weighted_xy(&wide, (8, 8), edge, other);
                assert!(
                    bits_equal(&got, &want),
                    "weighted across {edge:?}, down {other:?}"
                );
            }
        }
        // The fixture's premise: under clamp the first row falls back to the plain tent; under wrap it does not.
        let first_row = |img: &Rgba32F| img.px[..8].to_vec();
        let clamp = frozen_resample_rgb_weighted(&tall, (8, 8), FrozenEdge::Clamp);
        let plain = frozen_resample_rgb(&tall, (8, 8), MipFilter::Tent, FrozenEdge::Clamp);
        assert_eq!(first_row(&clamp), first_row(&plain));
        let wrap = frozen_resample_rgb_weighted(&tall, (8, 8), FrozenEdge::Wrap);
        assert_ne!(first_row(&clamp), first_row(&wrap));
    }

    #[test]
    fn kernel_values_at_known_points() {
        let close = |a: f64, b: f64| (a - b).abs() < 1e-12;
        assert!(
            close(kernel(MipFilter::Tent, 0.5), 0.5) && close(kernel(MipFilter::Tent, 1.0), 0.0)
        );
        assert!(close(kernel(MipFilter::Mitchell, 0.0), 8.0 / 9.0));
        assert!(close(kernel(MipFilter::Mitchell, 1.0), 1.0 / 18.0));
        assert!(close(kernel(MipFilter::Mitchell, 2.0), 0.0));
        assert!(close(kernel(MipFilter::Kaiser, 0.0), 1.0));
        assert!(
            kernel(MipFilter::Kaiser, 1.0).abs() < 1e-12
                && kernel(MipFilter::Kaiser, 2.0).abs() < 1e-12
        );
        assert_eq!(kernel(MipFilter::Kaiser, 3.0), 0.0);
        assert!(kernel(MipFilter::Kaiser, 1.5) < 0.0); // a negative lobe
    }

    #[test]
    fn kernel_literal_values_derived_by_hand() {
        // Mitchell B = C = 1/3 on 1 <= |x| < 2 is (-7/3 x³ + 12 x² - 20 x + 32/3) / 6; at 1.5 that is -5/144.
        assert!((kernel(MipFilter::Mitchell, 1.5) - (-0.034_722_222_222)).abs() < 1e-9);
        // Kaiser w3 α4: sinc(0.5) I0(4 √(1 - 1/36)) / I0(4) = (2/π)(10.769546 / 11.301922), by a Taylor expansion
        // of I0 about 4 (I0(4) = 11.3019219521, I1(4) = 9.7594651537).
        assert!((kernel(MipFilter::Kaiser, 0.5) - 0.606_631_826).abs() < 1e-8);
    }

    #[test]
    fn every_tap_row_sums_to_one() {
        for f in [MipFilter::Tent, MipFilter::Mitchell, MipFilter::Kaiser] {
            for edge in [AxisEdge::Wrap, AxisEdge::Clamp] {
                for (n, m) in [
                    (4u32, 2u32),
                    (4, 1),
                    (8, 1),
                    (16, 4),
                    (1000, 512),
                    (600, 512),
                    (5, 2),
                    (3, 1),
                ] {
                    for row in axis_taps(n, m, f, edge) {
                        let s: f64 = row.iter().map(|t| t.1).sum();
                        assert!((s - 1.0).abs() < 1e-12, "{f:?} {edge:?} {n}->{m}: {s}");
                        assert!(row.iter().all(|t| t.0 < n));
                    }
                }
            }
        }
    }

    /// Note LX8 (MQ-C12): the audit's stripe probe, 64 black texels with white at x = 32, halved with wrap. NVTT
    /// 3.2.5's DLL returned linear 0.428814 at output x = 16, which is that tap's weight. Catches centre sampling
    /// (0.443077), a 16-point mean (0.428854) and a 64-point mean (0.428804).
    #[test]
    fn kaiser_matches_nvtt3_on_the_stripe_probe() {
        let taps = axis_taps_width(
            64,
            32,
            MipFilter::Kaiser,
            DEFAULT_KAISER_WIDTH,
            AxisEdge::Wrap,
        );
        let w = taps[16].iter().find(|t| t.0 == 32).map(|t| t.1).unwrap();
        assert!((w - 0.428814).abs() < 2e-6, "{w}");
    }

    /// Note LX8: at 4:1 the mean is still over the source texel (model values of NVTT 2's formula; centre sampling
    /// gives 0.1901665 and 0.2420662). Catches a mean over one destination texel (about 0.17127 and 0.20929).
    #[test]
    fn kaiser_mean_holds_at_four_to_one() {
        let taps = axis_taps_width(
            64,
            16,
            MipFilter::Kaiser,
            DEFAULT_KAISER_WIDTH,
            AxisEdge::Wrap,
        );
        let at = |j: u32| taps[8].iter().find(|t| t.0 == j).map(|t| t.1).unwrap();
        assert!((at(32) - 0.1889329).abs() < 2e-6, "{}", at(32));
        assert!((at(33) - 0.2398711).abs() < 2e-6, "{}", at(33));
    }

    /// MQ-C15: tent and Mitchell keep centre-sampled taps, bit for bit against the frozen copy, at any Kaiser width.
    /// Catches a mean applied to every filter, and a width that reaches them.
    #[test]
    fn tent_and_mitchell_taps_are_unchanged() {
        for (n, m) in [(64, 32), (64, 16), (37, 9)] {
            for (edge, fe) in EDGE_PAIRS {
                for f in [MipFilter::Tent, MipFilter::Mitchell] {
                    let bits = |rows: Vec<Vec<(u32, f64)>>| -> Vec<Vec<(u32, u64)>> {
                        rows.into_iter()
                            .map(|r| r.into_iter().map(|(k, w)| (k, w.to_bits())).collect())
                            .collect()
                    };
                    for width in [DEFAULT_KAISER_WIDTH, 8] {
                        assert_eq!(
                            bits(axis_taps_width(n, m, f, width, edge)),
                            bits(frozen_axis_taps(n, m, f, fe)),
                            "{f:?} width {width} {edge:?} {n} -> {m}"
                        );
                    }
                }
            }
        }
    }

    /// Note LX8: `mips.kaiser_width = 6` widens the taps and the window. 64 -> 32, row 16 (centre 33, wrap): nonzero
    /// weights on exactly sources 21..=44 at width 6 and 27..=38 at width 3, and the width-6 weight on source 32 is
    /// 0.4359479550 (recomputed by the plan review). Catches a width that widens the reach but not the kernel (width-3
    /// support) and a wrong window shape with the right support.
    #[test]
    fn kaiser_width_six_widens_the_taps() {
        let row = |width: u8| {
            axis_taps_width(64, 32, MipFilter::Kaiser, width, AxisEdge::Wrap).swap_remove(16)
        };
        let sources = |r: &[(u32, f64)]| r.iter().map(|t| t.0).collect::<Vec<_>>();
        let (six, three) = (row(6), row(3));
        assert_eq!(sources(&six), (21..=44).collect::<Vec<_>>());
        assert_eq!(sources(&three), (27..=38).collect::<Vec<_>>());
        let w = six.iter().find(|t| t.0 == 32).unwrap().1;
        assert!((w - 0.4359479550).abs() < 2e-6, "{w}");
    }

    /// Note LX8: an independent check of the vertical width. A 1x64 image with white at row 32, reduced to 1x32 with
    /// wrap: output row 16 is the tap weight of source 32, 0.4359479550 at width 6 and 0.4288139762 at width 3 (the
    /// value the horizontal tests pin). Catches a width hard-coded to 3 on the vertical taps only.
    #[test]
    fn kaiser_width_reaches_the_vertical_taps() {
        let mut src = Rgba32F::new(1, 64, [0.0; 4]);
        src.px[32] = [1.0; 4];
        for (width, want) in [(6, 0.4359479550), (3, 0.4288139762)] {
            let out = resample_rgb_xy(
                &src,
                (1, 32),
                MipFilter::Kaiser,
                width,
                AxisEdge::Wrap,
                AxisEdge::Wrap,
            );
            let got = f64::from(out.px[16][0]);
            assert!((got - want).abs() < 2e-6, "width {width}: {got}");
        }
    }

    /// MQ-C17: every tap row is allocated at the bound `api::job_bytes` charges, 2·reach + 2 entries. Catches rows that
    /// grow by doubling: 4 entries for a tent row of bound 8, 32 for a width-6 Kaiser row of bound 28.
    #[test]
    fn tap_rows_are_allocated_at_the_charged_bound() {
        for (f, width, bound) in [
            (MipFilter::Tent, DEFAULT_KAISER_WIDTH, 8),
            (MipFilter::Kaiser, 6, 28),
        ] {
            assert_eq!(tap_row_capacity(64, 32, f, width), bound);
            for edge in [AxisEdge::Wrap, AxisEdge::Clamp] {
                for row in axis_taps_width(64, 32, f, width, edge) {
                    assert_eq!(row.capacity(), bound, "{f:?} width {width} {edge:?}");
                }
            }
        }
        assert_eq!(tap_row_capacity(16, 16, MipFilter::Kaiser, 8), 1);
    }

    #[test]
    fn tent_edges_wrap_and_clamp_differ_as_computed_by_hand() {
        // 4 -> 2, input [1, 0, 0, 0]. Taps of each output: 1/8, 3/8, 3/8, 1/8 at j-1..j+2 around centre 2i+1.
        let mut img = Rgba32F::new(4, 1, [0.0; 4]);
        img.px[0][0] = 1.0;
        let w = resample_rgb(&img, (2, 1), MipFilter::Tent, AxisEdge::Wrap);
        let c = resample_rgb(&img, (2, 1), MipFilter::Tent, AxisEdge::Clamp);
        let r = |i: &Rgba32F| [i.px[0][0], i.px[1][0]];
        assert!(
            (r(&w)[0] - 0.375).abs() < 1e-6 && (r(&w)[1] - 0.125).abs() < 1e-6,
            "{:?}",
            r(&w)
        );
        assert!(
            (r(&c)[0] - 0.5).abs() < 1e-6 && r(&c)[1].abs() < 1e-6,
            "{:?}",
            r(&c)
        );
    }

    #[test]
    fn a_huge_finite_value_stays_finite() {
        // 16 -> 8: output 4 sits at centre 9; its positive lobe (px 7..=10) at +MAX and the rest at -MAX make the
        // positive weights sum above 1, so an unsaturated f32 cast overflows.
        let mut img = Rgba32F::new(16, 1, [0.0; 4]);
        for (x, p) in img.px.iter_mut().enumerate() {
            let v = if (7..=10).contains(&x) {
                f32::MAX
            } else {
                -f32::MAX
            };
            *p = [v, v, v, 1.0];
        }
        for f in [MipFilter::Mitchell, MipFilter::Kaiser] {
            let o = resample_rgb(&img, (8, 1), f, AxisEdge::Clamp);
            assert!(
                o.px.iter().all(|p| p[..3].iter().all(|v| v.is_finite())),
                "{f:?}"
            );
        }
    }

    #[test]
    fn a_constant_image_stays_constant() {
        let img = Rgba32F::new(12, 7, [0.25, 0.5, 0.75, 1.0]);
        for f in [MipFilter::Tent, MipFilter::Mitchell, MipFilter::Kaiser] {
            for edge in [AxisEdge::Wrap, AxisEdge::Clamp] {
                let o = resample_rgb(&img, (4, 2), f, edge);
                assert!(o.px.iter().all(|p| (p[0] - 0.25).abs() < 1e-6
                    && (p[1] - 0.5).abs() < 1e-6
                    && (p[2] - 0.75).abs() < 1e-6
                    && p[3] == 0.0));
            }
        }
    }

    /// b8.py `weight_matrix`, restated in f64: dense `n_in/factor × n_in`, wrap edges, rows normalised. Kaiser's
    /// weight is the kernel's mean at 32 midpoints across the source texel (NVTT 2 `sampleBox`, Note LX8), restated
    /// here rather than calling the production helper.
    fn weight_matrix(n_in: usize, factor: usize, f: MipFilter) -> Vec<Vec<f64>> {
        let reach = (radius(f) * factor as f64).ceil() as i64 + 1;
        let fac = factor as f64;
        let weight = |i: i64, centre: f64| match f {
            MipFilter::Kaiser => {
                (0..32)
                    .map(|k| kernel(f, (i as f64 + (k as f64 + 0.5) / 32.0 - centre) / fac))
                    .sum::<f64>()
                    / 32.0
            }
            _ => kernel(f, ((i as f64 + 0.5) - centre) / fac),
        };
        (0..n_in / factor)
            .map(|j| {
                let centre = (j as f64 + 0.5) * factor as f64;
                let idx =
                    (centre - reach as f64).floor() as i64..=(centre + reach as f64).ceil() as i64;
                let w: Vec<(i64, f64)> = idx.map(|i| (i, weight(i, centre))).collect();
                let s: f64 = w.iter().map(|t| t.1).sum();
                let mut row = vec![0.0; n_in];
                for (i, v) in w {
                    row[i.rem_euclid(n_in as i64) as usize] += v / s;
                }
                row
            })
            .collect()
    }

    /// b8.py `down`: `Wy · img · Wxᵀ` per RGB channel, in f64.
    fn reference(img: &Rgba32F, factor: usize, f: MipFilter) -> Vec<[f64; 3]> {
        let w = img.width as usize;
        let (wx, wy) = (
            weight_matrix(w, factor, f),
            weight_matrix(img.height as usize, factor, f),
        );
        let mut out = Vec::new();
        for ry in &wy {
            for rx in &wx {
                let mut acc = [0.0f64; 3];
                for (i, a) in ry.iter().enumerate() {
                    for (j, b) in rx.iter().enumerate() {
                        let p = img.px[i * w + j];
                        for (s, v) in acc.iter_mut().zip(p) {
                            *s += a * b * f64::from(v);
                        }
                    }
                }
                out.push(acc);
            }
        }
        out
    }

    #[test]
    fn resample_matches_an_f64_weight_matrix_reference() {
        let mut state: u64 = 0x5dc0de;
        let mut img = Rgba32F::new(16, 8, [0.0; 4]);
        for p in img.px.iter_mut() {
            for c in p.iter_mut() {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                *c = (state >> 40) as f32 / (1u64 << 24) as f32;
            }
        }
        for f in [MipFilter::Tent, MipFilter::Mitchell, MipFilter::Kaiser] {
            let o = resample_rgb(&img, (4, 2), f, AxisEdge::Wrap);
            let r = reference(&img, 4, f);
            assert_eq!(o.px.len(), r.len());
            let max =
                o.px.iter()
                    .zip(&r)
                    .flat_map(|(a, b)| (0..3).map(move |c| (f64::from(a[c]) - b[c]).abs()))
                    .fold(0.0f64, f64::max);
            assert!(max < 1e-5, "{f:?}: max |sdc - reference| = {max}");
        }
    }

    #[test]
    fn weighted_tent_is_the_plain_tent_for_opaque_input_and_falls_back_where_nothing_has_weight() {
        let mut img = Rgba32F::new(8, 8, [0.0; 4]);
        for (i, p) in img.px.iter_mut().enumerate() {
            *p = [i as f32 / 64.0, (i * 7 % 64) as f32 / 64.0, 0.5, 1.0];
        }
        let close = |a: &Rgba32F, b: &Rgba32F| {
            a.px.iter()
                .zip(&b.px)
                .all(|(x, y)| (0..3).all(|c| (x[c] - y[c]).abs() < 1e-5) && x[3] == 0.0)
        };
        let plain = resample_rgb(&img, (4, 4), MipFilter::Tent, AxisEdge::Wrap);
        assert!(close(
            &resample_rgb_weighted(&img, (4, 4), AxisEdge::Wrap),
            &plain
        ));
        // Fully transparent: no weight anywhere, so the plain tent RGB is used.
        for p in &mut img.px {
            p[3] = 0.0;
        }
        let w = resample_rgb_weighted(&img, (4, 4), AxisEdge::Wrap);
        let plain = resample_rgb(&img, (4, 4), MipFilter::Tent, AxisEdge::Wrap);
        assert!(close(&w, &plain));
    }

    // Seeded LCG image, RGB in [0, 1), alpha from `alpha(x, y, random)`.
    fn seeded(seed: u64, size: u32, alpha: impl Fn(u32, u32, f32) -> f32) -> Rgba32F {
        let mut s = seed;
        let mut next = || {
            s = s
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((s >> 40) as f32) / 16_777_216.0
        };
        let mut img = Rgba32F::new(size, size, [0.0; 4]);
        for y in 0..size {
            for x in 0..size {
                let (r, g, b, a) = (next(), next(), next(), next());
                *img.at_mut(x, y) = [r, g, b, alpha(x, y, a)];
            }
        }
        img
    }

    #[test]
    fn weighted_kaiser_of_a_constant_colour_is_that_colour() {
        for a in [1.0, 0.5] {
            let src = Rgba32F::new(16, 16, [0.25, 0.5, 0.75, a]);
            let out =
                resample_rgb_weighted_kaiser_xy(&src, (8, 8), 3, AxisEdge::Wrap, AxisEdge::Wrap);
            for p in &out.px {
                for (c, want) in [0.25f32, 0.5, 0.75].into_iter().enumerate() {
                    assert!((p[c] - want).abs() < 1e-6, "a={a}: {p:?}");
                }
                assert_eq!(p[3], 0.0);
            }
        }
    }

    #[test]
    fn an_all_transparent_footprint_takes_the_plain_tent() {
        let mut src = Rgba32F::new(16, 16, [0.0; 4]);
        for y in 0..16 {
            for x in 0..16 {
                *src.at_mut(x, y) = [x as f32 / 15.0, 0.5, 0.75, 0.0];
            }
        }
        let (w, e) = (AxisEdge::Wrap, AxisEdge::Wrap);
        let got = resample_rgb_weighted_kaiser_xy(&src, (8, 8), 3, w, e);
        let want = resample_rgb_xy(&src, (8, 8), MipFilter::Tent, 3, w, e);
        for (g, t) in got.px.iter().zip(&want.px) {
            assert!(
                (0..3).all(|c| g[c].to_bits() == t[c].to_bits()),
                "{g:?} {t:?}"
            );
        }
    }

    // The weight sum of each level-1 texel (its filtered alpha), from the public tap tables, in f64.
    fn weight_sums(img: &Rgba32F, f: MipFilter) -> Vec<f64> {
        let (w, h) = (img.width / 2, img.height / 2);
        let tx = axis_taps_width(img.width, w, f, DEFAULT_KAISER_WIDTH, AxisEdge::Wrap);
        let ty = axis_taps_width(img.height, h, f, DEFAULT_KAISER_WIDTH, AxisEdge::Wrap);
        let mut out = vec![];
        for row in &ty {
            for col in &tx {
                let mut s = 0.0;
                for &(j, wy) in row {
                    for &(i, wx) in col {
                        s += wy * wx * f64::from(img.at(i, j)[3]);
                    }
                }
                out.push(s);
            }
        }
        out
    }

    /// Sparse opaque texels on transparent ones put Kaiser's negative lobes on some texels' only opaque neighbours.
    /// A guard that refuses only a sum of 0 or below divides by a tiny sum and keeps a spike instead of the tent.
    #[test]
    fn a_texel_whose_kaiser_sum_collapses_takes_the_weighted_tent_bit_for_bit() {
        let img = seeded(5, 32, |_, _, a| if a < 0.15 { 1.0 } else { 0.0 });
        let (w, e) = (AxisEdge::Wrap, AxisEdge::Wrap);
        let got = resample_rgb_weighted_kaiser_xy(&img, (16, 16), DEFAULT_KAISER_WIDTH, w, e);
        let tent = resample_rgb_weighted_xy(&img, (16, 16), w, e);
        let (k, t) = (
            weight_sums(&img, MipFilter::Kaiser),
            weight_sums(&img, MipFilter::Tent),
        );
        let (mut fell_back, mut kept) = (0, 0);
        for (i, (&ks, &ts)) in k.iter().zip(&t).enumerate() {
            let floor = (1.0f64 / 255.0).max(0.5 * ts);
            let same = (0..3).all(|c| got.px[i][c].to_bits() == tent.px[i][c].to_bits());
            if ks < floor - 1e-6 && ts > 1e-6 {
                fell_back += 1;
                assert!(same, "texel {i}: {:?} {:?}", got.px[i], tent.px[i]);
            } else if ks > floor + 1e-3 && !same {
                kept += 1;
            }
        }
        assert!(fell_back > 0, "the fixture has no texel under the guard");
        assert!(kept > 0, "no texel above the guard kept its Kaiser colour");
    }

    /// With every texel opaque the weights are the plain Kaiser taps. Catches the weighted path running another
    /// kernel or ignoring `kaiser_width`.
    #[test]
    fn opaque_weighted_kaiser_is_the_plain_kaiser() {
        let img = seeded(11, 32, |_, _, _| 1.0);
        for width in [3u8, 8] {
            for edge in [AxisEdge::Wrap, AxisEdge::Clamp] {
                let got = resample_rgb_weighted_kaiser_xy(&img, (16, 16), width, edge, edge);
                let want = resample_rgb_xy(&img, (16, 16), MipFilter::Kaiser, width, edge, edge);
                for (g, p) in got.px.iter().zip(&want.px) {
                    for c in 0..3 {
                        assert!((g[c] - p[c]).abs() < 1e-5, "w{width} {edge:?}: {g:?} {p:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn identity_size_is_a_copy() {
        let mut img = Rgba32F::new(3, 2, [0.0; 4]);
        for (i, p) in img.px.iter_mut().enumerate() {
            p[0] = i as f32;
        }
        let o = resample_rgb(&img, (3, 2), MipFilter::Kaiser, AxisEdge::Wrap);
        assert!(o.px.iter().zip(&img.px).all(|(a, b)| a[0] == b[0]));
    }

    /// Note LX6: `resample_alpha` is the tent polyphase pass on alpha, `ex` across and `ey` down (tent only since
    /// MQ-C17). It matches the red channel of the tent `resample_rgb_xy` on an image whose red is that alpha (an f32
    /// intermediate there, so within 1e-6), for both mixed edge pairs, which differ on this fixture: a resampler that
    /// swapped or reused one edge would miss one.
    #[test]
    fn resample_alpha_is_the_polyphase_pass_on_alpha() {
        let mut src = Rgba32F::new(16, 8, [0.0; 4]);
        for (i, q) in src.px.iter_mut().enumerate() {
            let a = ((i * 37 + 11) % 64) as f32 / 63.0;
            *q = [a, 0.0, 0.0, a];
        }
        let pairs = [
            (AxisEdge::Clamp, AxisEdge::Wrap),
            (AxisEdge::Wrap, AxisEdge::Clamp),
        ];
        for (ex, ey) in pairs {
            let got = resample_alpha(&src, (4, 2), ex, ey);
            let tent = MipFilter::Tent;
            let want = resample_rgb_xy(&src, (4, 2), tent, DEFAULT_KAISER_WIDTH, ex, ey);
            assert_eq!(got.len(), want.px.len());
            for (i, (g, w)) in got.iter().zip(&want.px).enumerate() {
                assert!(
                    (g - w[0]).abs() <= 1e-6,
                    "{ex:?} {ey:?} [{i}]: {g} vs {}",
                    w[0]
                );
            }
        }
        let [a, b] = pairs.map(|(ex, ey)| resample_alpha(&src, (4, 2), ex, ey));
        assert_ne!(a, b);
    }
}
