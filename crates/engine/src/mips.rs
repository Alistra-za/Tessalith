//! Float mip chain (spec §5.5). Box (the default) is recursive and unchanged; tent, Mitchell and Kaiser (S-mips-3)
//! build each level's RGB directly from mip 0 with `crate::filter::resample_rgb_xy`, the kernel widened by the
//! level's scale. How the two compose:
//! - **Box:** recursive means, including the authored lengths of standalone kept normals.
//! - **Non-box:** the box loop still runs, so the accumulation, alpha and the roughness and coat bakes are exactly
//!   as for box. After `finalize` and before the bakes, RGB is overwritten by the direct resample and clamped to
//!   the domain again (linear light [0, 1], HDR ≥ 0). Alpha always stays the recursive box.
//! - **Footprint clamp** (Note NQ3): Kaiser RGB, on every texture type, is clamped to each texel's mip-0 footprint
//!   ([`footprint_bounds`]) before that domain clamp. Mitchell's never is. `mips.anti_ringing` is ignored (NQ9).
//! - **Coverage:** the coverage fit stores a remap of the (box) alpha; with `mips.coverage_rank = tent` it also ranks
//!   candidates by a tent resample of mip 0's alpha, never stored (Note LX6).
//! - **Alpha-weighted RGB** takes box, tent or Kaiser (Note NQ1). Tent weights each tap by the source alpha
//!   (`crate::filter::resample_rgb_weighted_xy`); Kaiser is the guarded weighted resample
//!   ([`crate::filter::resample_rgb_weighted_kaiser_xy`]); Mitchell would ring at cutout edges.
//! - **Box-only contents:** normal renormalisation, the `_cnr` self-bake, `LengthPyramid` and roughness r² are box
//!   only (S-mips-2); `effective_filter` returns box for them, and for Mitchell on alpha-weighted RGB, even if a
//!   blocked profile reached the chain.
//! - **Odd sizes**: the level size is the box chain's, and the resample takes any n -> m.
//!
//! An *accumulation* chain is built by repeated box filtering of the unnormalised base; every output
//! level is a *finalised* copy (√ back from squared roughness, renormalised vectors, clamps). Mip 0 is the base as
//! authored except where `base_level` normalises its vectors. Advanced Skin detail and tangent normal outputs in
//! formats that drop Z start at unit length even under Keep. Kept XYZ base and coat normals carry mean authored
//! length separately from the vector mean (DECISIONS R1, LA). A `_cnr`'s data alpha accumulates as r² (Note PR7). A
//! complex `_m`'s gloss takes its levels from an unweighted r² chain of its own (r = 1 − g), except the smallest
//! written one: that keeps the plain chain's value, or where a bake finds variance, the bake with half the constant
//! (Notes PS1, PS3).
//! A `_cnr` whose `mips.variance_bake` is on (the default) widens its own coat roughness (alpha) from its own
//! mean unit directions (DECISIONS R2, LA3); no other sub-type's switch is read here: the `_n` -> `_rmaos` bake
//! and the `normal` -> complex `_m` gloss bake (Note CL40) arrive through [`build_chain_with`].
use crate::bake::{baked_roughness, variance_add, NormalVariance};
use crate::config::*;
use crate::filter::AxisEdge;
use crate::image::Rgba32F;
use crate::ops::{Domain, Work};

/// Number of levels for a `w`×`h` base: full = `dds::full_chain_len`, the one chain-length rule the DDS header shares, `none` = 1, a count is capped at full.
pub fn level_count(w: u32, h: u32, levels: &MipLevels) -> u32 {
    let full = crate::dds::full_chain_len(w.max(1), h.max(1)) as u32;
    match levels {
        MipLevels::Keyword(MipKeyword::Full) => full,
        MipLevels::Keyword(MipKeyword::None) => 1,
        MipLevels::Count(n) => (*n).clamp(1, full),
    }
}

/// Source texels covered by destination texel `d` when every texel pairs up exactly: a size-1 axis
/// maps to its single texel, an even size to the 2-texel box.
fn pair_footprint(d: u32, src: u32) -> std::ops::Range<u32> {
    if src == 1 {
        0..1
    } else {
        2 * d..2 * d + 2
    }
}

/// One box step. Even and size-1 axes take the 2x2 pair path; any axis with an odd size > 1 uses
/// [`area_resample`]. Power-of-two images only ever run the pair path.
pub(crate) fn downsample(prev: &Rgba32F, weighted: bool) -> Rgba32F {
    downsample_read(prev, weighted, |k| k)
}

/// [`downsample`] of mip 0 with roughness channel `square`, if any, squared as each texel is read (α = r²): packed and
/// coat roughness share it, so both round alike (Note PR7).
pub(crate) fn downsample_base(base: &Rgba32F, weighted: bool, square: Option<usize>) -> Rgba32F {
    match square {
        Some(c) => downsample_read(base, weighted, |k| {
            square_channel(k, c, BakeRule::Roughness)
        }),
        None => downsample(base, weighted),
    }
}

/// The base is squared before any box weights are applied (Notes PR7, PS3).
pub(crate) fn square_channel(mut k: [f32; 4], c: usize, rule: BakeRule) -> [f32; 4] {
    let r = match rule {
        BakeRule::Roughness => k[c],
        BakeRule::Gloss => 1.0 - k[c].clamp(0.0, 1.0),
    };
    k[c] = r * r;
    k
}

// Keep the common packed-map loop specialised, including a file copy.
pub(crate) const RED_ROUGHNESS: [MipRule; 4] = [
    MipRule::SquaredRoughness,
    MipRule::Plain,
    MipRule::Plain,
    MipRule::Plain,
];

/// Convert to the accumulation domain once, before either resize or the first box.
#[inline]
pub(crate) fn square_lanes(mut px: [f32; 4], rules: [MipRule; 4]) -> [f32; 4] {
    for (c, rule) in rules.into_iter().enumerate() {
        let bake = match rule {
            MipRule::Plain => continue,
            MipRule::SquaredRoughness => BakeRule::Roughness,
            MipRule::InverseSquaredRoughness => BakeRule::Gloss,
        };
        px = square_channel(px, c, bake);
    }
    px
}

#[inline]
pub(crate) fn restore_lanes(px: &mut [f32; 4], rules: [MipRule; 4], add: f32) {
    for (value, rule) in px.iter_mut().zip(rules) {
        match rule {
            MipRule::Plain => {}
            MipRule::SquaredRoughness => *value = baked_roughness(*value, add),
            MipRule::InverseSquaredRoughness => *value = 1.0 - baked_roughness(*value, add),
        }
    }
}

pub(crate) fn downsample_read(
    prev: &Rgba32F,
    weighted: bool,
    read: impl Fn([f32; 4]) -> [f32; 4] + Sync,
) -> Rgba32F {
    let odd = |n: u32| n > 1 && n % 2 == 1;
    if odd(prev.width) || odd(prev.height) {
        let size = ((prev.width / 2).max(1), (prev.height / 2).max(1));
        return area_resample_read(prev, size, weighted, read);
    }
    let (w, h) = ((prev.width / 2).max(1), (prev.height / 2).max(1));
    let mut out = Rgba32F::new(w, h, [0.0; 4]);
    box_pairs(prev, weighted, read, &mut out.px);
    out
}

/// Both source axes are even or one. The destination holds exactly the halved rows.
pub(crate) fn box_pairs(
    prev: &Rgba32F,
    weighted: bool,
    read: impl Fn([f32; 4]) -> [f32; 4] + Sync,
    out: &mut [[f32; 4]],
) {
    let w = (prev.width / 2).max(1);
    debug_assert_eq!(out.len(), w as usize * (prev.height / 2).max(1) as usize);
    rows(out, w, |y, row| {
        let ys = pair_footprint(y as u32, prev.height);
        for (x, px) in row.iter_mut().enumerate() {
            let xs = pair_footprint(x as u32, prev.width);
            let n = (xs.len() * ys.len()) as f32;
            let mut sum = [0.0f32; 4];
            let mut sum_weighted = [0.0f32; 3];
            for cy in ys.clone() {
                for cx in xs.clone() {
                    let k = read(prev.at(cx, cy));
                    for c in 0..4 {
                        sum[c] += k[c];
                    }
                    if weighted {
                        for c in 0..3 {
                            sum_weighted[c] += k[c] * k[3];
                        }
                    }
                }
            }
            let use_weights = weighted && sum[3] > 0.0;
            for c in 0..3 {
                px[c] = if use_weights {
                    sum_weighted[c] / sum[3]
                } else {
                    sum[c] / n
                };
            }
            px[3] = sum[3] / n;
        }
    });
}

// Short strips and the tail of a chain cost less than a Rayon join.
fn rows(px: &mut [[f32; 4]], width: u32, f: impl Fn(usize, &mut [[f32; 4]]) + Sync) {
    use rayon::prelude::*;
    if px.is_empty() {
        return;
    }
    let w = width as usize;
    if px.len() >= 65_536 && px.len() / w > 16 {
        px.par_chunks_mut(w)
            .enumerate()
            .for_each(|(y, row)| f(y, row));
    } else {
        for (y, row) in px.chunks_mut(w).enumerate() {
            f(y, row);
        }
    }
}

pub(crate) fn normalize_base(img: &mut Rgba32F, domain: Domain, base: NormalBase) {
    rows(&mut img.px, img.width, |_, row| {
        for px in row {
            normalize_base_direction(px, domain, base);
        }
    });
}

/// One unweighted box step (the bake's length pyramid, `bake::LengthPyramid::build`).
pub(crate) fn box_down(prev: &Rgba32F) -> Rgba32F {
    downsample(prev, false)
}

/// Per-axis area weights: destination texel `i` of `m` covers the source interval
/// `[i*n/m, (i+1)*n/m)` of `n` texels; each source texel contributes its overlap length. Weights of
/// one destination texel sum to 1.
fn axis_footprint(i: u32, n: u32, m: u32) -> impl Iterator<Item = (u32, f64)> {
    let (i, n, m) = (u64::from(i), u64::from(n), u64::from(m));
    // Work in units of 1/m texel: destination covers [i*n, (i+1)*n), source j covers [j*m, (j+1)*m).
    let (lo, hi) = (i * n, (i + 1) * n);
    (lo / m..hi.div_ceil(m).min(n)).map(move |j| {
        let overlap = hi.min((j + 1) * m) - lo.max(j * m);
        (j as u32, overlap as f64 / n as f64)
    })
}

fn axis_weights(n: u32, m: u32) -> Vec<Vec<(u32, f64)>> {
    (0..m).map(|i| axis_footprint(i, n, m).collect()).collect()
}

/// Area-exact box resample of `prev` to `w`×`h` (any size, enlarging an axis included: `axis_weights`), accumulated in f64. Weighted RGB uses
/// area x alpha as the weight.
pub(crate) fn area_resample(prev: &Rgba32F, to: (u32, u32), weighted: bool) -> Rgba32F {
    area_resample_read(prev, to, weighted, |k| k)
}

fn area_resample_read(
    prev: &Rgba32F,
    (w, h): (u32, u32),
    weighted: bool,
    read: impl Fn([f32; 4]) -> [f32; 4],
) -> Rgba32F {
    let (wx, wy) = (axis_weights(prev.width, w), axis_weights(prev.height, h));
    let mut out = Rgba32F::new(w, h, [0.0; 4]);
    for (y, ys) in wy.iter().enumerate() {
        for (x, xs) in wx.iter().enumerate() {
            let mut sum = [0.0f64; 4];
            let mut sum_weighted = [0.0f64; 3];
            for &(cy, vy) in ys {
                for &(cx, vx) in xs {
                    let k = read(prev.at(cx, cy));
                    let area = vx * vy;
                    for c in 0..4 {
                        sum[c] += area * f64::from(k[c]);
                    }
                    if weighted {
                        for c in 0..3 {
                            sum_weighted[c] += area * f64::from(k[c]) * f64::from(k[3]);
                        }
                    }
                }
            }
            let mut px = sum.map(|v| v as f32);
            if weighted && sum[3] > 0.0 {
                for c in 0..3 {
                    px[c] = (sum_weighted[c] / sum[3]) as f32;
                }
            }
            *out.at_mut(x as u32, y as u32) = px;
        }
    }
    out
}

/// Rescale an RGB vector to unit length in place (spec §5.5). A zero `Normal` vector becomes flat +Z; a zero
/// `_msn` vector stays zero (model space has no flat default).
pub(crate) fn normalize_vector(px: &mut [f32; 4], domain: Domain) {
    let len = vector_length(px);
    if len > 1e-8 {
        for c in &mut px[..3] {
            *c /= len;
        }
    } else if domain == Domain::Normal {
        px[..3].copy_from_slice(&[0.0, 0.0, 1.0]);
    }
}

fn vector_length(px: &[f32; 4]) -> f32 {
    (px[0] * px[0] + px[1] * px[1] + px[2] * px[2]).sqrt()
}

/// Mip 0 as stored (spec §5.4, DECISIONS R1): a normal map's base vectors at unit length unless
/// `mips.normal_base = keep` and the output supports that base. Other domains keep the authored values.
/// Advanced Skin detail needs unit directions because CS reconstructs BC5 Z and normalizes BC7 RGB.
pub(crate) fn base_level(work: &Work, p: &Profile, output: Subtype) -> Rgba32F {
    let mut out = work.img.clone();
    if (p.mips.normal_base == NormalBase::Renormalize || output.always_unit_base(p.format))
        && matches!(work.domain, Domain::Normal | Domain::Msn)
    {
        normalize_base(&mut out, work.domain, p.mips.normal_base);
    }
    out
}

/// Alpha-weighted RGB filtering (spec §5.5) is for colour. A vector chain (normal, `_msn`, `_flow`, packed hair) or a roughness
/// chain is never weighted, even with an alpha-tested policy forced on it (Task 29 carry, DECISIONS R11):
/// weighting would bend the vectors, and the bake's footprint lengths, toward opaque texels.
pub(crate) fn weighted_rgb(work: &Work, p: &Profile) -> bool {
    work.alpha_present
        && p.alpha_weighted_mips()
        // A forced blend or cutout must still average kept data as numbers (XB1).
        && (!p.alpha.keep_hidden_color || PresetCategory::of(p.subtype) == PresetCategory::Color)
        && work.squared_roughness.is_none()
        && !matches!(
            work.domain,
            Domain::Normal | Domain::Msn | Domain::SignedRg | Domain::DualVector(_)
        )
}

/// The filter the RGB levels use (S-mips-3): `p.mips.filter` when policy allows it ([`crate::filter::filter_allowed`]),
/// else box. Alpha-weighted RGB takes box, tent or Kaiser (Notes FM28, NQ1). The policy check is the gate; this is a
/// backstop for a blocked job.
pub(crate) fn effective_filter(work: &Work, p: &Profile) -> MipFilter {
    let weighted_ok =
        !weighted_rgb(work, p) || matches!(p.mips.filter, MipFilter::Tent | MipFilter::Kaiser);
    if crate::filter::filter_allowed(p).is_ok() && weighted_ok {
        p.mips.filter
    } else {
        MipFilter::Box
    }
}

/// The non-box RGB of a level or resize from `src` (mip 0): for alpha-weighted colour the guarded weighted Kaiser
/// ([`crate::filter::resample_rgb_weighted_kaiser_xy`]) or the weighted tent, else the plain polyphase resample, with
/// Kaiser at `p.mips.kaiser_width`, with edge `ex` across and `ey` down ([`resolve_edges`]).
/// Alpha of the result is 0.
pub(crate) fn resample_direct(
    src: &Rgba32F,
    to: (u32, u32),
    filt: MipFilter,
    p: &Profile,
    weighted: bool,
    (ex, ey): (AxisEdge, AxisEdge),
) -> Rgba32F {
    let kaiser_width = p.mips.kaiser_width;
    if weighted && filt == MipFilter::Kaiser {
        use crate::filter::resample_rgb_weighted_kaiser_xy;
        if p.alpha.keep_hidden_color {
            resample_rgb_weighted_kaiser_xy::<true>(src, to, kaiser_width, ex, ey)
        } else {
            resample_rgb_weighted_kaiser_xy::<false>(src, to, kaiser_width, ex, ey)
        }
    } else if weighted {
        crate::filter::resample_rgb_weighted_xy(src, to, ex, ey)
    } else {
        crate::filter::resample_rgb_xy(src, to, filt, kaiser_width, ex, ey)
    }
}

// Note NR6b: 2.0 kept. Over 8450 labelled axes (72 clamp) the ratio barely separates wrap from clamp: balanced
// accuracy 0.580 at 2.0, best cut 2.07 at 0.586 (gain 0.007, bootstrap 95% 0.005 to 0.008), under the 0.05 needed to move it.
// The label is the mesh's sampler mode, which almost every mesh sets to wrap, so a mesh's clamp mode (NR9) is the better signal.
pub(crate) const SEAM_WRAP_RATIO: f64 = 2.0;

/// The seam ratio of one axis of `img` (spec §4), on RGB only: `d_seam` is the mean over the lines and channels of
/// |first - last| texel, `d_in` the mean of the two inner neighbour differences at the edges (|first - second| and
/// |second last - last|); the ratio is `d_seam / d_in`, 0 when both are 0 and infinite when only `d_in` is. A ratio
/// near 1 says the opposite edges continue each other (the texture tiles). The axis needs 2 texels or more. Cost:
/// reads 4 texels per line, once per call.
pub(crate) fn seam_ratio(img: &Rgba32F, along_x: bool) -> f64 {
    let (n, lines) = if along_x {
        (img.width, img.height)
    } else {
        (img.height, img.width)
    };
    debug_assert!(n >= 2, "a seam needs 2 texels: {n}");
    let at = |line: u32, i: u32| {
        if along_x {
            img.at(i, line)
        } else {
            img.at(line, i)
        }
    };
    let diff = |a: [f32; 4], b: [f32; 4], c: usize| (f64::from(a[c]) - f64::from(b[c])).abs();
    let (mut seam, mut inner) = (0.0f64, 0.0f64);
    for line in 0..lines {
        let (first, second) = (at(line, 0), at(line, 1));
        let (penult, last) = (at(line, n - 2), at(line, n - 1));
        for c in 0..3 {
            seam += diff(first, last, c);
            inner += diff(first, second, c) + diff(penult, last, c);
        }
    }
    let samples = f64::from(lines) * 3.0;
    let (d_seam, d_in) = (seam / samples, inner / (2.0 * samples));
    if d_in > 0.0 {
        d_seam / d_in
    } else if d_seam > 0.0 {
        f64::INFINITY
    } else {
        0.0
    }
}

/// The edge pair (across, down) a polyphase resample of `img` uses. An explicit `wrap` or `clamp` is returned for
/// both axes without reading the image. `auto` resolves per axis (Notes LX5, NR9): `landscape_diffuse` always wraps;
/// the meshes' clamp mode (`p.edge_evidence`) decides an axis at any size; where they disagree or the scan has none,
/// an axis under 4 texels wraps, else it wraps when its [`seam_ratio`] is at most [`SEAM_WRAP_RATIO`], else clamps.
/// Cost: under `auto`, [`seam_ratio`] on each axis the meshes leave open (4 columns or rows), once per output or resize.
pub(crate) fn resolve_edges(img: &Rgba32F, p: &Profile) -> (AxisEdge, AxisEdge) {
    match p.mips.edge {
        MipEdge::Wrap => return (AxisEdge::Wrap, AxisEdge::Wrap),
        MipEdge::Clamp => return (AxisEdge::Clamp, AxisEdge::Clamp),
        MipEdge::Auto => {}
    }
    if p.subtype.is_landscape_diffuse() {
        return (AxisEdge::Wrap, AxisEdge::Wrap);
    }
    let (u, v) = p
        .edge_evidence
        .map_or((None, None), |e| (e.u_wrap, e.v_wrap));
    (
        auto_axis(img.width, u, || seam_ratio(img, true)),
        auto_axis(img.height, v, || seam_ratio(img, false)),
    )
}

/// One axis of `n` texels under `auto` (not `landscape_diffuse`): the meshes' mode (`Some(true)` wraps, `Some(false)`
/// clamps, at any size, as the explicit value the GUI records), else wrap under 4 texels, else by `ratio`, which is
/// only measured when nothing before it decided.
pub(crate) fn auto_axis(n: u32, mesh_wrap: Option<bool>, ratio: impl FnOnce() -> f64) -> AxisEdge {
    match mesh_wrap {
        Some(true) => AxisEdge::Wrap,
        Some(false) => AxisEdge::Clamp,
        None if n < 4 || ratio() <= SEAM_WRAP_RATIO => AxisEdge::Wrap,
        None => AxisEdge::Clamp,
    }
}

/// The domain clamp of RGB for a level >= 1: both HDR domains at 0 and above, linear light and stored codes in [0, 1];
/// vectors and `SignedRg` are untouched.
pub(crate) fn clamp_rgb(px: &mut [f32; 4], domain: Domain) {
    match domain {
        Domain::Hdr | Domain::HdrSrgb => {
            for c in &mut px[..3] {
                *c = c.max(0.0);
            }
        }
        Domain::LinearLight | Domain::Stored | Domain::DualVector(_) => {
            for c in &mut px[..3] {
                *c = c.clamp(0.0, 1.0);
            }
        }
        Domain::Normal | Domain::Msn | Domain::SignedRg => {}
    }
}

/// [`clamp_rgb`] for a polyphase result of effective filter `filt`: a Kaiser result in either HDR domain is also
/// clamped at 1 like sRGB (KF-C18, owner decision 2026-11-29; Note NC3): the ceiling is 1, not the source's peak, so a
/// source peaking below 1 can still ring above its peak; HDR box and tent keep their values above 1.
pub(crate) fn clamp_rgb_filtered(px: &mut [f32; 4], domain: Domain, filt: MipFilter) {
    if domain.is_hdr() && filt == MipFilter::Kaiser {
        clamp_rgb(px, Domain::LinearLight);
    } else {
        clamp_rgb(px, domain);
    }
}

/// Whether the footprint clamp runs for effective filter `filt`. Kaiser's negative lobes ring past the source range on
/// every texture type, and the clamp measured better than none (Note NQ3); Mitchell is never clamped (NQ3). Not
/// `mips.anti_ringing`, which is ignored (NQ9).
pub(crate) fn anti_ringing(filt: MipFilter) -> bool {
    filt == MipFilter::Kaiser
}

/// The source texels of destination texel `i` of `m` from `n`: every texel [`axis_footprint`] gives a nonzero
/// overlap, as one contiguous range.
fn footprint_span(i: u32, n: u32, m: u32) -> std::ops::Range<usize> {
    let mut texels = axis_footprint(i, n, m);
    let first = texels.next().map_or(0, |t| t.0 as usize);
    let last = texels.last().map_or(first, |t| t.0 as usize);
    first..last + 1
}

/// Per-channel min and max of RGB over each `to` texel's source footprint ([`axis_footprint`] on both axes, odd sizes
/// included); alpha 0. Separable: rows to `to.0` x `src.height`, then columns. Cost: reads every source texel about
/// once (a boundary texel or row shared by two spans is read twice), once per level and down resize of every Kaiser
/// texture (Note NQ3); both passes run in parallel; it holds the two row-pass images and the two bounds
/// images (`api::job_bytes` charges them).
/// For kept hidden colour, only an entirely hidden footprint takes bounds from hidden RGB (XB1).
pub(crate) fn footprint_bounds(
    src: &Rgba32F,
    to: (u32, u32),
    visible_first: bool,
) -> (Rgba32F, Rgba32F) {
    if visible_first {
        bounds::<true>(src, to)
    } else {
        bounds::<false>(src, to)
    }
}

fn bounds<const VISIBLE_FIRST: bool>(src: &Rgba32F, to: (u32, u32)) -> (Rgba32F, Rgba32F) {
    use rayon::prelude::*;
    let (sw, dw) = (src.width as usize, to.0 as usize);
    let xs: Vec<_> = (0..to.0)
        .map(|x| footprint_span(x, src.width, to.0))
        .collect();
    let ys: Vec<_> = (0..to.1)
        .map(|y| footprint_span(y, src.height, to.1))
        .collect();
    const EMPTY: ([f32; 4], [f32; 4]) = (
        [f32::INFINITY, f32::INFINITY, f32::INFINITY, 0.0],
        [f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY, 0.0],
    );
    // The row minimum's spare alpha carries visibility into the column pass. A visible span
    // replaces all earlier hidden bounds, even when those came from a different row.
    fn fold<const VISIBLE_FIRST: bool>(
        lo: &mut [f32; 4],
        hi: &mut [f32; 4],
        l: &[f32; 4],
        h: &[f32; 4],
    ) {
        if VISIBLE_FIRST {
            match (lo[3] > 0.0, l[3] > 0.0) {
                (true, false) => return,
                (false, true) => {
                    *lo = *l;
                    *hi = *h;
                    return;
                }
                _ => {}
            }
        }
        for c in 0..3 {
            lo[c] = lo[c].min(l[c]);
            hi[c] = hi[c].max(h[c]);
        }
    }
    let mut row_lo = Rgba32F::new(to.0, src.height, [0.0; 4]);
    let mut row_hi = row_lo.clone();
    let rows = row_lo
        .px
        .par_chunks_mut(dw)
        .zip(row_hi.px.par_chunks_mut(dw));
    rows.enumerate().for_each(|(y, (lo, hi))| {
        let line = &src.px[y * sw..(y + 1) * sw];
        for ((l, h), span) in lo.iter_mut().zip(hi.iter_mut()).zip(&xs) {
            (*l, *h) = EMPTY;
            for px in &line[span.clone()] {
                fold::<VISIBLE_FIRST>(l, h, px, px);
            }
        }
    });
    let mut out_lo = Rgba32F::new(to.0, to.1, [0.0; 4]);
    let mut out_hi = out_lo.clone();
    // Each destination row folds its whole span; a boundary row shared by two spans is read twice (MQ-C16).
    let rows = out_lo
        .px
        .par_chunks_mut(dw)
        .zip(out_hi.px.par_chunks_mut(dw));
    rows.zip(ys.par_iter()).for_each(|((lo, hi), span)| {
        for (x, (l, h)) in lo.iter_mut().zip(hi.iter_mut()).enumerate() {
            (*l, *h) = EMPTY;
            for r in span.clone() {
                fold::<VISIBLE_FIRST>(l, h, &row_lo.px[r * dw + x], &row_hi.px[r * dw + x]);
            }
            if VISIBLE_FIRST {
                l[3] = 0.0;
                h[3] = 0.0;
            }
        }
    });
    (out_lo, out_hi)
}

/// RGB clamped into one texel's footprint bounds (Note LX4). `max` then `min`, so no bound order can panic.
pub(crate) fn clamp_to_footprint(px: &mut [f32; 4], lo: &[f32; 4], hi: &[f32; 4]) {
    for c in 0..3 {
        px[c] = px[c].max(lo[c]).min(hi[c]);
    }
}

/// The accumulator stays unbaked. Only the copy written to this level takes
/// the variance, once per texel regardless of the number of receivers.
fn finalize(
    acc: &Rgba32F,
    work: &Work,
    index: usize,
    bake: Option<&NormalVariance>,
    own: Option<(&Rgba32F, f64)>,
) -> Rgba32F {
    let mut img = acc.clone();
    let Some(rules) = work.squared_roughness else {
        finalize_in_place(&mut img, work.domain, None);
        return img;
    };
    if rules == RED_ROUGHNESS && bake.is_none() && own.is_none() {
        finalize_in_place(&mut img, work.domain, Some(0));
        return img;
    }
    let domain = work.domain;
    let width = img.width;
    rows(&mut img.px, width, |y, row| {
        for (x, px) in row.iter_mut().enumerate() {
            let add = if let Some((normals, t)) = own {
                variance_add(vector_length(&normals.px[y * width as usize + x]), t)
            } else {
                bake.map_or(0., |b| b.add_at(index, x as u32, y as u32))
            };
            restore_lanes(px, rules, add);
            match domain {
                Domain::Normal | Domain::Msn => normalize_vector(px, domain),
                d => clamp_rgb(px, d),
            }
        }
    });
    img
}

pub(crate) fn finalize_in_place(img: &mut Rgba32F, domain: Domain, square: Option<usize>) {
    rows(&mut img.px, img.width, |_, row| {
        for px in row {
            if let Some(c) = square {
                px[c] = px[c].max(0.0).sqrt();
            }
            match domain {
                Domain::Normal | Domain::Msn => normalize_vector(px, domain),
                d => clamp_rgb(px, d),
            }
        }
    });
}

/// Finalised mip levels, level 0 first, in the Work's domain.
///
/// Under Keep, mip 0 retains authored vectors except for Advanced Skin detail and tangent normal outputs that
/// drop Z. Lower mips carry mean authored length for kept XYZ base and coat normals. Other normal maps use unit
/// vectors below mip 0. Quantisation clamps the stored values for the target format.
pub fn build_chain(work: &Work, p: &Profile) -> Vec<Rgba32F> {
    build_chain_with(work, p, None)
}

/// [`build_chain`] with a packed roughness's variance bake (spec §6.2): where `bake` adds variance, R is stored as
/// `(min(α² + add, 1))^¼`, α the footprint mean of r²; every other value is bit-identical to [`build_chain`].
/// A glossiness channel (`complex_material` G) bakes the same on r = 1 − g (Notes CL40, PS3); `bake` is ignored on
/// anything else.
pub fn build_chain_with(work: &Work, p: &Profile, bake: Option<&NormalVariance>) -> Vec<Rgba32F> {
    build_chain_for_output(work, p, bake, p.subtype)
}

pub(crate) fn keeps_normal_lengths(
    p: &Profile,
    output: Subtype,
    domain: Domain,
    levels: u32,
) -> bool {
    p.mips.normal_base == NormalBase::Keep
        && levels > 1
        && domain == Domain::Normal
        && output.info().retains_lengths()
        && stores_xyz(p.format)
}

fn kept_length(px: &[f32; 4]) -> f64 {
    let [x, y, z, _] = px.map(f64::from);
    (x * x + y * y + z * z).sqrt()
}

pub(crate) fn normalize_base_direction(px: &mut [f32; 4], domain: Domain, base: NormalBase) {
    // A finite kept vector can overflow the f32 sum of squares. Preserve the default path's arithmetic.
    if base == NormalBase::Keep && vector_length(px).is_infinite() {
        let len = kept_length(px);
        for c in &mut px[..3] {
            *c = (f64::from(*c) / len) as f32;
        }
    } else {
        normalize_vector(px, domain);
    }
}

fn footprint_mean(
    src: &Rgba32F,
    (w, h): (u32, u32),
    x: u32,
    y: u32,
    sample: impl Fn(usize) -> f64,
) -> f64 {
    let mut mean = 0.0;
    for (cy, wy) in axis_footprint(y, src.height, h) {
        for (cx, wx) in axis_footprint(x, src.width, w) {
            mean += wy * wx * sample(cy as usize * src.width as usize + cx as usize);
        }
    }
    mean
}

/// Whether an output's alpha is a coat roughness, whose levels below mip 0 average α = r² (Note PR7): a `coat_normal`
/// that keeps a data alpha. Resolved once per output.
pub(crate) fn averages_coat_roughness(p: &Profile, alpha_present: bool) -> bool {
    !p.subtype.is_custom()
        && p.subtype.mip_rules()[3] == MipRule::SquaredRoughness
        && alpha_present
        && p.alpha.policy == AlphaPolicy::Data
}

/// The glossiness channel whose levels average α = (1 − g)² (Note PS3): `complex_material` G in the stored domain; an
/// `_m` stored as sRGB is filtered in linear light, where 1 − g is no roughness. Resolved once per output.
pub(crate) fn complex_gloss_channel(work: &Work, p: &Profile) -> Option<usize> {
    if !p.subtype.is_complex_material() || work.domain != Domain::Stored {
        return None;
    }
    p.subtype.info().channel_of(ChannelKind::Glossiness)
}

fn kept_normal_chain(
    base: &Rgba32F,
    levels: u32,
    coat: Option<f64>,
    coat_roughness: bool,
) -> Vec<Rgba32F> {
    let mut out = Vec::with_capacity(levels as usize);
    out.push(base.clone());
    let mut coat_directions = coat.map(|clamp| {
        let mut directions = base.clone();
        for px in &mut directions.px {
            normalize_base_direction(px, Domain::Normal, NormalBase::Keep);
        }
        (clamp, directions)
    });
    let mut acc = None;
    // Half lengths fit the rolling f32 buffers even for a diagonal of f32::MAX components.
    let mut half_lengths: Vec<f32> = Vec::new();
    for _ in 1..levels {
        let prev = acc.as_ref().unwrap_or(base);
        let mut next = match &acc {
            Some(prev) => box_down(prev),
            None => downsample_base(base, false, coat_roughness.then_some(3)),
        };
        let size = (next.width, next.height);
        let mut next_lengths = Vec::with_capacity(next.px.len());
        let mut stored = next.clone();
        for y in 0..next.height {
            for x in 0..next.width {
                let px = next.at_mut(x, y);
                // An even box sums in f32 before dividing. Retry an overflowing component in f64.
                for (channel, value) in px[..3].iter_mut().enumerate() {
                    if !value.is_finite() {
                        *value =
                            footprint_mean(prev, size, x, y, |i| f64::from(prev.px[i][channel]))
                                as f32;
                    }
                }
                let half = if acc.is_none() {
                    footprint_mean(prev, size, x, y, |i| kept_length(&prev.px[i]) * 0.5)
                } else {
                    footprint_mean(prev, size, x, y, |i| f64::from(half_lengths[i]))
                };
                next_lengths.push(half as f32);
                let radius = 2.0 * half;
                let len = kept_length(px);
                let dest = stored.at_mut(x, y);
                if len > 1e-8 {
                    let max = f64::from(px[0].abs().max(px[1].abs()).max(px[2].abs()));
                    let scale = (radius / len).min(1.0 / max);
                    for c in 0..3 {
                        dest[c] = (f64::from(px[c]) * scale) as f32;
                    }
                } else {
                    dest[..3].copy_from_slice(&[0.0, 0.0, radius.min(1.0) as f32]);
                }
            }
        }
        half_lengths = next_lengths;
        if let Some((_, directions)) = &mut coat_directions {
            *directions = box_down(directions);
        }
        if coat_roughness {
            finalize_coat(&mut stored, coat_directions.as_ref().map(|(t, d)| (d, *t)));
        }
        out.push(stored);
        acc = Some(next);
    }
    out
}

// A grass half uses a synthetic profile for filtering, but the stack owns its normal storage.
pub(crate) fn build_chain_for_output(
    work: &Work,
    p: &Profile,
    bake: Option<&NormalVariance>,
    output: Subtype,
) -> Vec<Rgba32F> {
    let n = level_count(work.img.width, work.img.height, &p.mips.levels);
    if let Domain::DualVector(dv) = work.domain {
        return crate::dual_vector::chain(&work.img, n, dv);
    }
    let coat = self_bake(p, work.domain, work.alpha_present);
    let coat_roughness = averages_coat_roughness(p, work.alpha_present);
    if keeps_normal_lengths(p, output, work.domain, n) {
        return kept_normal_chain(&work.img, n, coat, coat_roughness);
    }
    let weighted = weighted_rgb(work, p);
    let gloss = complex_gloss_channel(work, p);
    let gloss_bake = bake.filter(|_| gloss.is_some());
    let filt = effective_filter(work, p);
    let ringing = anti_ringing(filt);
    let mut out = Vec::with_capacity(n as usize);
    // Mip 0 stays as authored (Note HD1).
    out.push(base_level(work, p, output));
    let mut ag = p
        .subtype
        .info()
        .normal_ag()
        .then(|| crate::dual_vector::ag_normals(&work.img));
    if let Some(n) = &ag {
        crate::dual_vector::write_ag(&mut out[0], n);
    }
    // The polyphase edges, resolved once per output from mip 0 (Note LX5); box reads none.
    let edges = (filt != MipFilter::Box).then(|| resolve_edges(&out[0], p));
    let square = coat_roughness.then_some(3);
    // `acc` is the unnormalised accumulation level; the first step reads the base directly, so the base is not cloned
    // a second time.
    let mut acc: Option<Rgba32F> = None;
    // The gloss channel's own chain of α = (1 − g)², never baked.
    let mut gacc: Option<Rgba32F> = None;
    for level in 1..n as usize {
        let next = match &acc {
            Some(prev) => downsample(prev, weighted),
            None => {
                let src = if matches!(work.domain, Domain::Normal | Domain::Msn) {
                    &out[0]
                } else {
                    &work.img
                };
                match work.squared_roughness {
                    // Packed R is authored data even if the profile forces a vector domain.
                    Some(RED_ROUGHNESS) => downsample_base(&work.img, weighted, Some(0)),
                    Some(rules) => downsample_read(src, weighted, |k| square_lanes(k, rules)),
                    None => downsample_base(src, weighted, square),
                }
            }
        };
        if let Some(prev) = &mut ag {
            *prev = box_down(prev);
        }
        let own = coat.map(|t| (ag.as_ref().unwrap_or(&next), t));
        let mut fin = finalize(&next, work, level, bake, own);
        if let Some(n) = &ag {
            crate::dual_vector::write_ag(&mut fin, n);
        }
        if let Some(edges) = edges {
            // S-mips-3: RGB straight from mip 0 at this level's size; alpha keeps the box value above.
            let size = (next.width, next.height);
            let direct = resample_direct(&out[0], size, filt, p, weighted, edges);
            // Note LX4: the footprint clamp first, the domain clamp last, so the domain limit always holds.
            if ringing {
                let (lo, hi) =
                    footprint_bounds(&out[0], size, weighted && p.alpha.keep_hidden_color);
                for (i, (px, d)) in fin.px.iter_mut().zip(&direct.px).enumerate() {
                    px[..3].copy_from_slice(&d[..3]);
                    clamp_to_footprint(px, &lo.px[i], &hi.px[i]);
                    clamp_rgb_filtered(px, work.domain, filt);
                }
            } else {
                for (px, d) in fin.px.iter_mut().zip(&direct.px) {
                    px[..3].copy_from_slice(&d[..3]);
                    clamp_rgb_filtered(px, work.domain, filt);
                }
            }
        }
        // Community Shaders decides "complex" from the smallest written level alone, so that level keeps the plain
        // chain's gloss and the smaller add (Notes PS1, PS3).
        let smallest = level + 1 == n as usize;
        if let Some(c) = gloss.filter(|_| !smallest || gloss_bake.is_some()) {
            // Unweighted: alpha weights the colour chain by parallax height, not the gloss mean.
            let mean = match gacc.take() {
                Some(prev) => downsample(&prev, false),
                None => {
                    downsample_read(&work.img, false, |k| square_channel(k, c, BakeRule::Gloss))
                }
            };
            let alpha = |i: usize| mean.px[i][c];
            match gloss_bake {
                Some(b) if smallest => bake_smallest_gloss(&mut fin, level, b, c, alpha),
                Some(b) => write_gloss(&mut fin, c, alpha, |x, y| b.add_at(level, x, y)),
                None => write_gloss(&mut fin, c, alpha, |_, _| 0.0),
            }
            gacc = Some(mean);
        }
        if coat_roughness {
            finalize_coat(&mut fin, coat.map(|t| (&next, t)));
        }
        out.push(fin);
        acc = Some(next);
    }
    out
}

/// Gloss channel `c` of a level that is not the smallest (Note PS3): `1 − baked_roughness(alpha(i), add(x, y))`.
/// `alpha(i)` is the footprint mean of α = (1 − g)², g clamped per mip-0 texel; `add` is 0 without a bake.
pub(crate) fn write_gloss(
    level: &mut Rgba32F,
    c: usize,
    alpha: impl Fn(usize) -> f32,
    add: impl Fn(u32, u32) -> f32,
) {
    let w = level.width;
    for (i, px) in level.px.iter_mut().enumerate() {
        px[c] = 1.0 - baked_roughness(alpha(i), add(i as u32 % w, i as u32 / w));
    }
}

/// The opt-in gloss bake ([`BakeRule::Gloss`], Note CL40) of the smallest written level: `alpha` as in
/// [`write_gloss`], and a texel whose `_n` footprint adds no variance keeps the plain chain's value bit for bit.
pub(crate) fn bake_smallest_gloss(
    level: &mut Rgba32F,
    index: usize,
    b: &NormalVariance,
    c: usize,
    alpha: impl Fn(usize) -> f32,
) {
    let w = level.width;
    for (i, px) in level.px.iter_mut().enumerate() {
        let add = b.smallest_gloss_add_at(index, i as u32 % w, i as u32 / w);
        if add > 0.0 {
            px[c] = 1.0 - baked_roughness(alpha(i), add);
        }
    }
}

/// Clamp for roughness or gloss widened from the texture's own tangent normal (R2, XI9).
pub(crate) fn self_bake(p: &Profile, domain: Domain, alpha_present: bool) -> Option<f64> {
    (p.subtype.info().self_bakes()
        && (domain == Domain::Normal || p.subtype.info().normal_ag())
        && p.bakes_variance()
        && alpha_present
        && p.alpha.policy == AlphaPolicy::Data)
        .then_some(p.mips.bake_clamp)
}

/// The coat roughness of one level, whose alpha arrives as the footprint mean of r² (Note PR7): r = [`baked_roughness`],
/// widened where the level's own footprint length adds variance. `bake` is the mean unit directions before
/// renormalising and the clamp `t`, `None` without the self-bake.
fn finalize_coat(level: &mut Rgba32F, bake: Option<(&Rgba32F, f64)>) {
    for (i, px) in level.px.iter_mut().enumerate() {
        let add = bake.map_or(0.0, |(d, t)| variance_add(vector_length(&d.px[i]), t));
        px[3] = baked_roughness(px[3], add);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ops::preprocess;
    use crate::test_support::{profile, rnd_image, work};

    /// `raw` with RGB clamped per texel to the footprint bounds of `src` at `raw`'s size (the production Kaiser clamp,
    /// Note NQ3, as a reference); alpha untouched.
    pub(crate) fn footprint_clamped(src: &Rgba32F, mut raw: Rgba32F) -> Rgba32F {
        let (lo, hi) = footprint_bounds(src, (raw.width, raw.height), false);
        for (i, px) in raw.px.iter_mut().enumerate() {
            clamp_to_footprint(px, &lo.px[i], &hi.px[i]);
        }
        raw
    }

    #[test]
    fn parallel_box_matches_serial_texels() {
        // Even source, non-square result just above the 65,536-texel cutoff.
        let mut src = rnd_image(514, 518, 81);
        for y in 34..36 {
            for x in 28..30 {
                src.at_mut(x, y)[3] = 0.;
            }
        }
        for weighted in [false, true] {
            let got = downsample(&src, weighted);
            assert_eq!((got.width, got.height), (257, 259));
            for y in 0..259 {
                for x in 0..257 {
                    let taps = [
                        src.at(2 * x, 2 * y),
                        src.at(2 * x + 1, 2 * y),
                        src.at(2 * x, 2 * y + 1),
                        src.at(2 * x + 1, 2 * y + 1),
                    ];
                    let alpha = taps.iter().map(|p| p[3]).sum::<f32>();
                    let expected: [f32; 4] = std::array::from_fn(|c| {
                        if weighted && c < 3 && alpha > 0. {
                            taps.iter().map(|p| p[c] * p[3]).sum::<f32>() / alpha
                        } else {
                            taps.iter().map(|p| p[c]).sum::<f32>() / 4.
                        }
                    });
                    assert_eq!(
                        got.at(x, y).map(f32::to_bits),
                        expected.map(f32::to_bits),
                        "{x},{y} weighted={weighted}"
                    );
                }
            }
        }
    }

    #[test]
    fn parallel_normalization_matches_serial_texels() {
        let mut img = rnd_image(257, 259, 65);
        img.px[257][..3].fill(0.);
        for p in &mut img.px {
            p[1] = -p[1];
        }
        for domain in [Domain::Normal, Domain::Msn] {
            let mut got = img.clone();
            normalize_base(&mut got, domain, NormalBase::Renormalize);
            for (i, (&[x, y, z, a], actual)) in img.px.iter().zip(got.px).enumerate() {
                let len = (x * x + y * y + z * z).sqrt();
                let expected = if len > 1e-8 {
                    [x / len, y / len, z / len, a]
                } else if domain == Domain::Normal {
                    [0., 0., 1., a]
                } else {
                    [x, y, z, a]
                };
                assert_eq!(
                    actual.map(f32::to_bits),
                    expected.map(f32::to_bits),
                    "{domain:?} {i}"
                );
            }
        }
    }

    #[test]
    fn parallel_finalization_matches_serial_texels() {
        let mut img = rnd_image(257, 259, 93);
        for p in &mut img.px {
            p[0] -= 0.3;
            p[1] *= 1.5;
        }
        for domain in [Domain::Stored, Domain::Normal] {
            let mut got = img.clone();
            finalize_in_place(&mut got, domain, Some(3));
            for (i, (&[x, y, z, a], actual)) in img.px.iter().zip(got.px).enumerate() {
                let expected = if domain == Domain::Normal {
                    let len = (x * x + y * y + z * z).sqrt();
                    [x / len, y / len, z / len, a.sqrt()]
                } else {
                    [x.max(0.), y.min(1.), z, a.sqrt()]
                };
                assert_eq!(
                    actual.map(f32::to_bits),
                    expected.map(f32::to_bits),
                    "{domain:?} {i}"
                );
            }
        }
    }

    #[test]
    fn empty_images_have_no_rows_to_process() {
        let mut img = Rgba32F::new(0, 0, [0.; 4]);
        normalize_base(&mut img, Domain::Normal, NormalBase::Renormalize);
        finalize_in_place(&mut img, Domain::Stored, Some(1));
        assert!(img.px.is_empty());
    }

    fn coat(img: Rgba32F) -> (Work, Profile) {
        let p = profile(Subtype::CoatNormal);
        (preprocess(img, &p), p)
    }

    #[test]
    fn cnr_profiles_self_bake_by_default() {
        assert!(profile(Subtype::CoatNormal).bakes_variance());
        assert!(!profile(Subtype::PbrNormal).bakes_variance());
    }

    #[test]
    fn a_flat_coat_normal_keeps_its_coat_roughness_bit_for_bit() {
        let mut img = Rgba32F::new(4, 4, [0.5, 0.5, 1.0, 0.0]);
        for (i, px) in img.px.iter_mut().enumerate() {
            px[3] = i as f32 / 15.0;
        }
        let (w, p) = coat(img);
        let mut off = p.clone();
        off.mips.variance_bake = Some(false);
        assert_eq!(build_chain(&w, &p), build_chain(&w, &off));
    }

    #[test]
    fn a_bumpy_coat_normal_widens_its_own_coat_roughness_by_the_formula() {
        // (0.6, 0, 0.8) and (-0.6, 0, 0.8): the level-1 footprint length is 0.8.
        let mut img = Rgba32F::new(2, 1, [0.8, 0.5, 0.9, 0.4]);
        img.px[1] = [0.2, 0.5, 0.9, 0.2];
        let (w, p) = coat(img);
        let c = build_chain(&w, &p);
        // Note PR7: α is the mean of r², not the plain mean squared.
        let alpha = (0.4f64.powi(2) + 0.2f64.powi(2)) / 2.0;
        let l = 0.8f64;
        let add = ((1.0 - l * l) / (3.0 * l - l * l * l)).min(0.0625);
        let want = (alpha * alpha + add).min(1.0).powf(0.25);
        let got = f64::from(c[1].px[0][3]);
        assert!((got - want).abs() < 1e-5, "{got} vs {want}");
        assert!(got > alpha.sqrt() + 0.01);
        assert_eq!(c[0].px[0][3], 0.4); // mip 0 keeps the source coat roughness
    }

    #[test]
    fn kept_coat_carries_length_and_bakes_only_direction_changes() {
        let mut img = Rgba32F::new(4, 4, [0.0, 0.0, 0.9, 0.2]);
        for y in 0..4 {
            *img.at_mut(2, y) = [0.14, 0.0, 0.48, 0.3];
            *img.at_mut(3, y) = [-0.14, 0.0, 0.48, 0.5];
        }
        let w = work(img, Domain::Normal, true);
        let mut p = profile(Subtype::CoatNormal);
        p.mips.normal_base = NormalBase::Keep;
        let baked = build_chain(&w, &p);
        p.mips.variance_bake = Some(false);
        let plain = build_chain(&w, &p);
        assert_eq!(plain[0], w.img);
        assert_eq!(baked[0], w.img);
        // Note PR7: α is the footprint's mean r²: 0.2² | (0.3² + 0.5²) / 2 | (2 × 0.2² + 0.3² + 0.5²) / 4.
        for level in 1..=2 {
            for y in 0..plain[level].height {
                for x in 0..plain[level].width {
                    let (radius, alpha, add): (f32, f64, f64) = match (level, x) {
                        (1, 0) => (0.9, 0.04, 0.0),
                        (1, _) => (0.5, 0.17, 0.039293),
                        _ => (0.7, 0.105, 0.019812),
                    };
                    let a = plain[level].at(x, y);
                    let b = baked[level].at(x, y);
                    assert!((a[2] - radius).abs() < 1e-6, "mip {level} x{x}: {a:?}");
                    assert_eq!(&a[..2], &[0.0, 0.0]);
                    assert_eq!(&a[..3], &b[..3]);
                    assert!((f64::from(a[3]) - alpha.sqrt()).abs() < 1e-6);
                    if add == 0.0 {
                        assert_eq!(a[3], b[3]);
                    } else {
                        assert!((f64::from(b[3]) - (alpha * alpha + add).powf(0.25)).abs() < 1e-5);
                    }
                }
            }
        }
    }

    #[test]
    fn large_finite_kept_vectors_bake_from_their_unit_directions() {
        // The signed components are finite, but their squares exceed f32::MAX.
        let mut img = Rgba32F::new(4, 4, [0.5, 0.5, 1e20, 0.25]);
        for y in 0..4 {
            *img.at_mut(2, y) = [0.28e20, 0.5, 0.96e20, 0.25];
            *img.at_mut(3, y) = [-0.28e20, 0.5, 0.96e20, 0.25];
        }
        let (work, mut coat) = coat(img.clone());
        coat.mips.normal_base = NormalBase::Keep;
        let chain = build_chain(&work, &coat);
        let mut normal = profile(Subtype::PbrNormal);
        normal.mips.normal_base = NormalBase::Keep;
        let lengths =
            crate::bake::lengths_from(img, crate::ops::SourceTransfer::Stored, &normal, None);
        let external = NormalVariance::new(lengths, (4, 4), 0.25).unwrap();
        for (level, x, want) in [(1, 0, 0.0_f64), (1, 1, 0.039293), (2, 0, 0.019812)] {
            let add = f64::from(external.add_at(level, x, 0));
            let alpha = f64::from(chain[level].at(x, 0)[3]);
            let want_alpha = (0.25_f64.powi(4) + want).powf(0.25);
            assert!((add - want).abs() < 1e-6 && (alpha - want_alpha).abs() < 1e-5,
                "mip {level} x{x}: external add {add} vs {want}, coat alpha {alpha} vs {want_alpha}");
        }
    }

    #[test]
    fn the_switch_turns_the_coat_self_bake_off() {
        let mut img = Rgba32F::new(2, 1, [0.8, 0.5, 0.9, 0.4]);
        img.px[1] = [0.2, 0.5, 0.9, 0.2];
        let (w, mut p) = coat(img);
        p.mips.variance_bake = Some(false);
        let c = build_chain(&w, &p);
        // Note PR7: no add, so √(mean r²) = √0.1, not the plain mean 0.3.
        assert!(
            (c[1].px[0][3] - 0.316_228).abs() < 1e-6,
            "{}",
            c[1].px[0][3]
        );
    }

    /// Note PR7: only a data alpha is coat roughness; a coat alpha under another policy keeps the plain mean, under
    /// renormalise and Keep. Catches the r² rule keyed on the sub-type alone.
    #[test]
    fn a_coat_alpha_that_is_not_data_keeps_the_plain_mean() {
        let mut img = Rgba32F::new(2, 1, [0.8, 0.5, 0.9, 0.4]);
        img.px[1] = [0.2, 0.5, 0.9, 0.2];
        for base in [NormalBase::Renormalize, NormalBase::Keep] {
            let (w, mut p) = coat(img.clone());
            p.mips.normal_base = base;
            p.alpha.policy = AlphaPolicy::Blend;
            let a = build_chain(&w, &p)[1].px[0][3];
            assert!((a - 0.3).abs() < 1e-6, "{base:?}: {a}");
        }
    }

    /// Note PR7: an odd axis weights r² by overlap and each level reduces the one above: 5 -> 2 -> 1 with r = 1 in the
    /// middle texel alone gives α 0.2 at both levels, stored as √0.2 (whole texels would give 1/3), under
    /// renormalise and Keep.
    #[test]
    fn odd_sizes_weight_squared_coat_roughness_by_overlap() {
        let mut img = Rgba32F::new(5, 1, [0.0, 0.0, 1.0, 0.0]);
        img.px[2][3] = 1.0;
        for base in [NormalBase::Renormalize, NormalBase::Keep] {
            let mut p = profile(Subtype::CoatNormal);
            p.mips.normal_base = base;
            let c = build_chain(&work(img.clone(), Domain::Normal, true), &p);
            assert_eq!(c.len(), 3);
            for px in c[1..].iter().flat_map(|l| &l.px) {
                assert!((px[3] - 0.2f32.sqrt()).abs() < 1e-6, "{base:?}: {px:?}");
            }
        }
    }

    /// Note PR7: the 11 -> 5 -> 2 case of `odd_kept_normals_use_recursive_footprints_at_mip_two` for coat roughness: r = 1
    /// in texel 4 alone has weight 3/11 in mip 1's middle cell, which has weight 1/5 in the right cell of mip 2. Direct
    /// reduction from mip 0 gives 0 there.
    #[test]
    fn odd_coat_roughness_reduces_the_level_above() {
        let mut img = Rgba32F::new(11, 1, [0.0, 0.0, 1.0, 0.0]);
        img.px[4][3] = 1.0;
        for base in [NormalBase::Renormalize, NormalBase::Keep] {
            let mut p = profile(Subtype::CoatNormal);
            p.mips.normal_base = base;
            let c = build_chain(&work(img.clone(), Domain::Normal, true), &p);
            assert_eq!((c[1].width, c[2].width), (5, 2));
            let got = c[2].px[1][3];
            assert!(
                (got - (3.0f32 / 55.0).sqrt()).abs() < 1e-6,
                "{base:?}: {got}"
            );
        }
    }

    /// Note PR7: coat roughness and `_rmaos` R are the same arithmetic, bit for bit, on even and odd sizes under both base
    /// modes. Codes 3, 20, 86, 94 have an RMS of exactly 64.5 codes, so squares summed in f64 write 64 where the packed
    /// channel writes 65.
    #[test]
    fn coat_roughness_matches_packed_roughness_bit_for_bit() {
        let boundary = vec![3u8, 20, 86, 94];
        let noise = |n: u32| {
            (0..n)
                .map(|i| (i * 97 + i * i * 13) as u8)
                .collect::<Vec<_>>()
        };
        for (w, h, codes) in [(2, 2, boundary), (16, 8, noise(128)), (11, 5, noise(55))] {
            let image = |texel: fn(f32) -> [f32; 4]| Rgba32F {
                width: w,
                height: h,
                px: codes.iter().map(|&c| texel(f32::from(c) / 255.0)).collect(),
            };
            let p = profile(Subtype::Rmaos);
            // Not through `preprocess`, which resizes an odd size to a power of two and averages coat alpha plainly there.
            let mut rmaos = work(image(|r| [r, 0.5, 0.5, 1.0]), Domain::Stored, false);
            rmaos.squared_roughness = p.subtype.info().scalar_rules();
            let packed = build_chain(&rmaos, &p);
            for base in [NormalBase::Renormalize, NormalBase::Keep] {
                let cnr = work(image(|r| [0.0, 0.0, 1.0, r]), Domain::Normal, true);
                let mut p = profile(Subtype::CoatNormal);
                p.mips.normal_base = base;
                p.mips.variance_bake = Some(false);
                let chain = build_chain(&cnr, &p);
                assert_eq!(chain.len(), packed.len());
                for (level, (a, b)) in chain.iter().zip(&packed).enumerate() {
                    for (x, y) in a.px.iter().zip(&b.px) {
                        assert_eq!(
                            x[3].to_bits(),
                            y[0].to_bits(),
                            "{w}x{h} {base:?} mip {level}"
                        );
                    }
                }
                if w == 2 {
                    assert_eq!(crate::quantize::unorm8(chain[1].px[0][3]), 65, "{base:?}");
                }
            }
        }
    }

    /// A packed roughness reduces the authored values even when an API caller's profile puts it in the vector domain
    /// (the planner resets the category). R 1 and 0.5 store x = 1 and 0, so mip 1 is √0.5 beside z = 0.25, normalised.
    /// Reducing the renormalised mip 0 instead gives z = 0.5 and x = 0.8165.
    #[test]
    fn packed_roughness_in_a_vector_domain_reduces_the_authored_values() {
        use crate::quantize::{stored_rgb, unorm8};
        for st in [Subtype::Rmaos, Subtype::SkinRfaos] {
            let mut p = profile(st);
            p.category = Category::Normal;
            p.channels.reconstruct_z = false;
            let mut img = Rgba32F::new(2, 1, [1.0, 0.5, 0.5, 1.0]);
            img.px[1] = [0.5, 0.5, 0.75, 1.0];
            let w = preprocess(img, &p);
            assert_eq!(w.domain, Domain::Normal);
            let px = build_chain(&w, &p)[1].px[0];
            assert!((px[0] - 0.942_809).abs() < 1e-5, "{st:?}: {px:?}");
            assert_eq!(
                stored_rgb(&px, w.domain).map(unorm8),
                [248, 128, 170],
                "{st:?}"
            );
        }
    }

    /// Roughness of a float source is squared as it is, outside [0, 1] too: (1.5² + 0) / 4 = 0.5625 = 0.75², and
    /// ((-0.6)² + 0.2²) / 4 = 0.1. Clamped first, they would store 0.5 and 0.1.
    #[test]
    fn float_roughness_outside_the_unit_range_is_squared_unclamped() {
        for (rough, want) in [
            ([1.5, 0.0, 0.0, 0.0], 0.75),
            ([-0.6, 0.2, 0.0, 0.0], 0.316_228),
        ] {
            let image = |texel: fn(f32) -> [f32; 4]| Rgba32F {
                width: 2,
                height: 2,
                px: rough.map(texel).to_vec(),
            };
            let check = |st: Subtype, base: NormalBase, img: Rgba32F, c: usize| {
                let mut p = profile(st);
                p.mips.variance_bake = Some(false);
                p.mips.normal_base = base;
                let chain = build_chain(&preprocess(img, &p), &p);
                assert_eq!(chain[0].px[0][c], rough[0], "{st:?}: mip 0 as authored");
                let got = chain[1].px[0][c];
                assert!(
                    (got - want).abs() < 1e-6,
                    "{st:?} {base:?} {rough:?}: {got}"
                );
            };
            for st in [Subtype::Rmaos, Subtype::SkinRfaos] {
                check(
                    st,
                    NormalBase::Renormalize,
                    image(|r| [r, 0.5, 0.5, 1.0]),
                    0,
                );
            }
            for base in [NormalBase::Renormalize, NormalBase::Keep] {
                check(Subtype::CoatNormal, base, image(|r| [0.5, 0.5, 1.0, r]), 3);
            }
        }
    }

    /// Note PR7: the rule is the mips' alone. A resized coat alpha keeps the plain mean in mip 0 (0.3 for 0.2 and
    /// 0.4), where `rmaos` R averages r² (0.3162). Catches coat alpha reaching resize as an r² channel.
    #[test]
    fn a_resize_still_averages_coat_roughness_plainly() {
        for (st, c, want) in [
            (Subtype::CoatNormal, 3, 0.3),
            (Subtype::Rmaos, 0, 0.316_228),
        ] {
            let mut p = profile(st);
            p.resize = ResizeMode::Half;
            p.resize_floor = 1;
            let mut img = Rgba32F::new(4, 4, [0.4; 4]);
            for px in img.px.iter_mut().step_by(2) {
                *px = [0.2; 4];
            }
            let w = preprocess(img, &p);
            assert_eq!((w.img.width, w.img.height), (2, 2), "{st:?}");
            for px in &build_chain(&w, &p)[0].px {
                assert!((px[c] - want).abs() < 1e-5, "{st:?}: {px:?}");
            }
        }
    }

    #[test]
    fn short_normals_at_mip_0_are_renormalised_by_default() {
        let mut img = Rgba32F::new(2, 1, [0.0, 0.0, 0.5, 0.7]);
        img.px[1] = [0.0, 0.0, 0.0, 0.7]; // a zero vector becomes flat +Z
        let c = build_chain(&work(img, Domain::Normal, true), &profile(Subtype::Normal));
        assert_eq!(c[0].px[0], [0.0, 0.0, 1.0, 0.7]);
        assert_eq!(c[0].px[1], [0.0, 0.0, 1.0, 0.7]); // the (specular) alpha is untouched
    }

    #[test]
    fn invalid_xy_keep_uses_a_unit_base_in_the_raw_chain() {
        let mut img = Rgba32F::new(2, 1, [0.3, 0.0, 0.4, 0.25]);
        img.px[1] = [-0.15, 0.0, 0.2, 0.75];
        let w = work(img, Domain::Normal, true);
        for st in [
            Subtype::Normal,
            Subtype::LandscapeNormal,
            Subtype::PbrNormal,
        ] {
            let mut p = profile(st);
            p.mips.normal_base = NormalBase::Keep;
            for fmt in [Format::Bc5, Format::Rg8, Format::Bc4, Format::R8] {
                p.format = fmt;
                let chain = build_chain(&w, &p);
                for (px, want) in [
                    (chain[0].px[0], [0.6, 0.0, 0.8, 0.25]),
                    (chain[0].px[1], [-0.6, 0.0, 0.8, 0.75]),
                    (chain[1].px[0], [0.0, 0.0, 1.0, 0.5]),
                ] {
                    assert!(
                        px.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6),
                        "{st:?} {fmt:?}: {px:?}, expected {want:?}"
                    );
                }
            }
        }
    }

    fn assert_texel(got: [f32; 4], want: [f32; 4]) {
        assert!(
            got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-5),
            "{got:?}, expected {want:?}"
        );
    }

    #[test]
    fn kept_xy_base_normalizes_large_finite_vectors() {
        let mut p = profile(Subtype::DetailNormal);
        p.mips.normal_base = NormalBase::Keep;
        p.format = Format::Bc5;
        let w = work(
            Rgba32F::new(1, 1, [3.0e30, 0.0, 4.0e30, 0.25]),
            Domain::Normal,
            true,
        );
        assert_texel(build_chain(&w, &p)[0].px[0], [0.6, 0.0, 0.8, 0.25]);
    }

    #[test]
    fn kept_normal_mips_store_mean_base_length() {
        let mut img = Rgba32F::new(2, 1, [0.6, 0.0, 0.0, 1.0]);
        img.px[1] = [0.0, 0.0, 0.3, 1.0];
        let mut p = profile(Subtype::Normal);
        let renormalised = build_chain(&work(img.clone(), Domain::Normal, true), &p);
        p.mips.normal_base = NormalBase::Keep;
        let kept = build_chain(&work(img.clone(), Domain::Normal, true), &p);
        assert_eq!(kept[0].px, img.px);
        assert_ne!(renormalised[0].px, img.px);
        let h = std::f32::consts::FRAC_1_SQRT_2;
        // Default: level 1 averages the written unit vectors (1,0,0) and (0,0,1).
        let v = renormalised[1].px[0];
        assert!((v[0] - h).abs() < 1e-5 && (v[2] - h).abs() < 1e-5, "{v:?}");
        // Keep the mean authored direction and the mean of the two base lengths.
        let len = (0.3f32 * 0.3 + 0.15 * 0.15).sqrt();
        assert_texel(
            kept[1].px[0],
            [0.45 * 0.3 / len, 0.0, 0.45 * 0.15 / len, 1.0],
        );

        let mut tile = Rgba32F::new(4, 4, [0.0, 0.0, 0.9, 0.1]);
        for y in 0..4 {
            *tile.at_mut(2, y) = [0.28, 0.0, 0.96, 0.3];
            *tile.at_mut(3, y) = [-0.28, 0.0, 0.96, 0.7];
        }
        let w = work(tile, Domain::Normal, true);
        for st in [
            Subtype::Normal,
            Subtype::LandscapeNormal,
            Subtype::PbrNormal,
        ] {
            let mut p = profile(st);
            p.mips.normal_base = NormalBase::Keep;
            let chain = build_chain(&w, &p);
            assert_eq!(chain[0], w.img);
            for y in 0..2 {
                assert_texel(chain[1].at(0, y), [0.0, 0.0, 0.9, 0.1]);
                assert_texel(chain[1].at(1, y), [0.0, 0.0, 1.0, 0.5]);
            }
            assert_texel(chain[2].px[0], [0.0, 0.0, 0.95, 0.3]);
        }
    }

    #[test]
    fn kept_normal_mips_reduce_raw_vectors() {
        let mut img = Rgba32F::new(8, 1, [0.0, 0.0, 0.3, 0.75]);
        for group in img.px.as_chunks_mut::<4>().0 {
            group[0] = [0.9, 0.0, 0.0, 0.0];
            group[1] = [-0.3, 0.0, 0.0, 1.0];
        }
        let mut p = profile(Subtype::Normal);
        p.mips.normal_base = NormalBase::Keep;
        let chain = build_chain(&work(img, Domain::Normal, true), &p);
        for &[left, right] in chain[1].px.as_chunks::<2>().0 {
            assert_texel(left, [0.6, 0.0, 0.0, 0.5]);
            assert_texel(right, [0.0, 0.0, 0.3, 0.75]);
        }
        let component = 0.45 * std::f32::consts::FRAC_1_SQRT_2;
        for level in &chain[2..] {
            for &px in &level.px {
                assert_texel(px, [component, 0.0, component, 0.625]);
            }
        }
    }

    #[test]
    fn kept_normal_radius_is_capped_only_for_storage() {
        let mut img = Rgba32F::new(4, 1, [0.0, 0.0, 1.0, 1.0]);
        img.px[0] = [1.0, 1.0, 0.0, 1.0];
        img.px[1] = [1.0, -0.5, 0.0, 1.0];
        let mut p = profile(Subtype::Normal);
        p.mips.normal_base = NormalBase::Keep;
        let chain = build_chain(&work(img, Domain::Normal, true), &p);
        assert_texel(chain[1].px[0], [1.0, 0.25, 0.0, 1.0]);
        let radius = (2.0f32.sqrt() + 1.25f32.sqrt() + 2.0) / 4.0;
        let x = radius / 2.0625f32.sqrt();
        assert_texel(chain[2].px[0], [x, 0.25 * x, x, 1.0]);
    }

    #[test]
    fn finite_large_kept_normals_reach_the_component_cap() {
        use crate::quantize::{stored_rgb, unorm8};

        let mut p = profile(Subtype::Normal);
        p.mips.normal_base = NormalBase::Keep;
        for (input, expected) in [
            ([2e19, 0.0, 0.0, 1.0], [255, 128, 128]),
            ([f32::MAX, -f32::MAX, 0.0, 1.0], [255, 0, 128]),
        ] {
            let w = work(Rgba32F::new(2, 2, input), Domain::Normal, true);
            let px = build_chain(&w, &p)[1].px[0];
            assert_eq!(stored_rgb(&px, w.domain).map(unorm8), expected, "{px:?}");
            assert!(px[..3].iter().all(|c| (-1.0..=1.0).contains(c)), "{px:?}");
        }
    }

    #[test]
    fn zero_and_cancelling_kept_normals_keep_their_mean_lengths() {
        let mut img = Rgba32F::new(4, 1, [0.0; 4]);
        img.px[2] = [0.4, 0.0, 0.0, 0.25];
        img.px[3] = [-0.4, 0.0, 0.0, 0.75];
        let mut p = profile(Subtype::Normal);
        p.mips.normal_base = NormalBase::Keep;
        let chain = build_chain(&work(img, Domain::Normal, true), &p);
        assert_texel(chain[1].px[0], [0.0; 4]);
        assert_texel(chain[1].px[1], [0.0, 0.0, 0.4, 0.5]);
        assert_texel(chain[2].px[0], [0.0, 0.0, 0.2, 0.25]);
    }

    #[test]
    fn odd_kept_normals_weight_lengths_by_overlap() {
        let mut img = Rgba32F::new(5, 1, [0.0; 4]);
        img.px[2] = [0.0, 0.0, 0.5, 1.0];
        img.px[4] = [0.0, 0.0, 1.0, 0.5];
        let mut p = profile(Subtype::Normal);
        p.mips.normal_base = NormalBase::Keep;
        let chain = build_chain(&work(img, Domain::Normal, true), &p);
        assert_texel(chain[1].px[0], [0.0, 0.0, 0.1, 0.2]);
        assert_texel(chain[1].px[1], [0.0, 0.0, 0.5, 0.4]);
        assert_texel(chain[2].px[0], [0.0, 0.0, 0.3, 0.3]);
    }

    #[test]
    fn odd_kept_normals_use_recursive_footprints_at_mip_two() {
        let mut img = Rgba32F::new(11, 1, [0.0, 0.0, 0.5, 0.0]);
        img.px[4] = [1.0, 0.0, 0.0, 1.0];
        let mut p = profile(Subtype::Normal);
        p.mips.normal_base = NormalBase::Keep;
        let chain = build_chain(&work(img, Domain::Normal, true), &p);
        assert_eq!((chain[1].width, chain[2].width), (5, 2));
        // Texel 4 has weight 3/11 in mip 1's middle cell, which has weight 1/5 in the right cell.
        let weight = 3.0f32 / 55.0;
        let z = (1.0 - weight) * 0.5;
        let radius = weight + z;
        let scale = radius / weight.hypot(z);
        assert_texel(chain[2].px[1], [weight * scale, 0.0, z * scale, weight]);
    }

    #[test]
    fn skin_detail_normals_stay_unit_in_both_base_modes() {
        let w = work(
            Rgba32F::new(2, 1, [0.0, 0.0, 0.5, 0.25]),
            Domain::Normal,
            true,
        );
        let mut p = profile(Subtype::SkinDetail);
        for mode in [NormalBase::Renormalize, NormalBase::Keep] {
            p.mips.normal_base = mode;
            let bases = [Format::Bc5, Format::Bc7].map(|fmt| {
                p.format = fmt;
                let chain = build_chain(&w, &p);
                assert_eq!(chain[1].px[0], [0.0, 0.0, 1.0, 0.25]);
                chain[0].px[0]
            });
            assert_eq!(bases, [[0.0, 0.0, 1.0, 0.25]; 2], "BC5 and BC7 {mode:?}");
        }
    }

    #[test]
    fn msn_mip_0_is_renormalised_by_length_only() {
        let mut img = Rgba32F::new(2, 1, [0.0, -0.3, -0.4, 1.0]);
        img.px[1] = [0.0, 0.0, 0.0, 1.0];
        let c = build_chain(&work(img, Domain::Msn, true), &profile(Subtype::Msn));
        let v = c[0].px[0];
        assert!(v[0].abs() < 1e-6 && (v[1] + 0.6).abs() < 1e-6 && (v[2] + 0.8).abs() < 1e-6);
        assert_eq!(&c[0].px[1][..3], &[0.0, 0.0, 0.0]); // no flat default in model space
    }

    #[test]
    fn colour_and_data_mip_0_is_never_renormalised() {
        let img = Rgba32F::new(2, 1, [0.2, 0.2, 0.2, 1.0]);
        let c = build_chain(
            &work(img.clone(), Domain::Stored, false),
            &profile(Subtype::GenericData),
        );
        assert_eq!(c[0].px, img.px);
    }

    #[test]
    fn a_forced_cutout_does_not_alpha_weight_normals_or_roughness() {
        // An opaque +X and an invisible +Z: weighting would give +X, the vector chain averages both.
        let mut img = Rgba32F::new(2, 1, [0.0, 0.0, 1.0, 0.0]);
        img.px[0] = [1.0, 0.0, 0.0, 1.0];
        let mut p = profile(Subtype::Normal);
        p.alpha.policy = AlphaPolicy::Cutout;
        let c = build_chain(&work(img, Domain::Normal, true), &p);
        let v = c[1].px[0];
        assert!(
            (v[0] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5
                && (v[2] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5,
            "{v:?}"
        );
        // Roughness: r = 1 opaque and r = 0 invisible average to sqrt(0.5) on alpha = r², not 1.
        let mut p = profile(Subtype::Rmaos);
        p.alpha.policy = AlphaPolicy::Cutout;
        let mut img = Rgba32F::new(2, 1, [0.0, 0.0, 0.0, 0.0]);
        img.px[0] = [1.0, 0.0, 0.0, 1.0];
        let w = Work {
            img,
            alpha_present: true,
            domain: Domain::Stored,
            squared_roughness: Some(Subtype::Rmaos.mip_rules()),
            nonfinite_samples: 0,
            source_coverage: None,
        };
        let c = build_chain(&w, &p);
        assert!(
            (c[1].px[0][0] - 0.5f32.sqrt()).abs() < 1e-6,
            "{:?}",
            c[1].px[0]
        );
    }

    /// Notes PR7, PS3: R of `rmaos` and `skin_rfaos`, `coat_normal` data A and `complex_material` G (r = 1 - g) average
    /// α = r²; every other channel keeps a plain mean. 0.2 and 0.4 average to 0.3 plainly and to 0.3162 in α space, as
    /// gloss to 0.2929. Mip 1 is not the smallest level, which gloss leaves plain.
    #[test]
    fn only_roughness_channels_are_averaged_in_alpha_space() {
        let mut checked = vec![];
        for st in Subtype::ALL {
            let mut p = profile(st);
            p.mips.filter = MipFilter::Box;
            p.resize = crate::config::ResizeMode::None;
            p.mips.levels = MipLevels::Keyword(MipKeyword::Full);
            let mut img = Rgba32F::new(4, 1, [0.2; 4]);
            img.px[1] = [0.4; 4];
            let w = preprocess(img, &p);
            let channels: &[usize] = match w.domain {
                Domain::Stored => &[0, 1, 2, 3],
                Domain::Normal | Domain::Msn => &[3],
                _ => continue,
            };
            let c = build_chain(&w, &p);
            for &ch in channels {
                let (a, b) = (w.img.px[0][ch], w.img.px[1][ch]);
                if (ch == 3 && !w.alpha_present) || a == b {
                    continue;
                }
                let rms = |a: f32, b: f32| ((a * a + b * b) / 2.0).sqrt();
                let want = match (st, ch) {
                    (Subtype::Rmaos | Subtype::SkinRfaos, 0) | (Subtype::CoatNormal, 3) => {
                        rms(a, b)
                    }
                    (Subtype::ComplexMaterial, 1) => 1.0 - rms(1.0 - a, 1.0 - b),
                    _ => (a + b) / 2.0,
                };
                let got = c[1].px[0][ch];
                assert!(
                    (got - want).abs() < 1e-6,
                    "{st:?} channel {ch}: {got} vs {want}"
                );
                checked.push((st, ch));
            }
        }
        for must in [
            (Subtype::Rmaos, 0),
            (Subtype::SkinRfaos, 0),
            (Subtype::ComplexMaterial, 1),
            (Subtype::CoatNormal, 3),
        ] {
            assert!(checked.contains(&must), "{must:?} not reached: {checked:?}");
        }
    }

    #[test]
    fn level_counts() {
        assert_eq!(
            level_count(256, 64, &MipLevels::Keyword(MipKeyword::Full)),
            9
        );
        assert_eq!(
            level_count(256, 64, &MipLevels::Keyword(MipKeyword::None)),
            1
        );
        assert_eq!(level_count(256, 64, &MipLevels::Count(3)), 3);
        assert_eq!(level_count(256, 64, &MipLevels::Count(40)), 9);
        assert_eq!(level_count(1, 1, &MipLevels::Keyword(MipKeyword::Full)), 1);
    }

    #[test]
    fn box_chain_of_checkerboard_and_non_square() {
        let mut img = Rgba32F::new(4, 2, [0.0, 0.0, 0.0, 1.0]);
        for y in 0..2 {
            for x in 0..4 {
                img.at_mut(x, y)[0] = ((x + y) % 2) as f32;
            }
        }
        let c = build_chain(
            &work(img, Domain::Stored, false),
            &profile(Subtype::GenericData),
        );
        assert_eq!(
            c.iter().map(|l| (l.width, l.height)).collect::<Vec<_>>(),
            [(4, 2), (2, 1), (1, 1)]
        );
        assert!(c[1].px.iter().all(|p| (p[0] - 0.5).abs() < 1e-6));
        assert!((c[2].px[0][0] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn one_pixel_high_chain_halves_width_only() {
        let mut img = Rgba32F::new(4, 1, [0.0, 0.0, 0.0, 1.0]);
        for (x, v) in [0.0f32, 1.0, 0.5, 0.25].into_iter().enumerate() {
            img.px[x][0] = v;
        }
        let c = build_chain(
            &work(img, Domain::Stored, false),
            &profile(Subtype::GenericData),
        );
        assert_eq!(
            c.iter().map(|l| (l.width, l.height)).collect::<Vec<_>>(),
            [(4, 1), (2, 1), (1, 1)]
        );
        assert!((c[1].px[0][0] - 0.5).abs() < 1e-6 && (c[1].px[1][0] - 0.375).abs() < 1e-6);
        assert!((c[2].px[0][0] - 0.4375).abs() < 1e-6);
    }

    #[test]
    fn odd_size_axis_still_covers_every_texel() {
        // Safety net only (NPOT is blocked upstream): a 3x1 base must not drop its last texel.
        let mut img = Rgba32F::new(3, 1, [0.0, 0.0, 0.0, 1.0]);
        img.px[2][0] = 0.9;
        let c = build_chain(
            &work(img, Domain::Stored, false),
            &profile(Subtype::GenericData),
        );
        assert_eq!(c.len(), 2);
        assert!((c[1].px[0][0] - 0.3).abs() < 1e-6);
    }

    #[test]
    fn alpha_weighted_rgb_ignores_invisible_colour() {
        let mut img = Rgba32F::new(2, 2, [0.0, 1.0, 0.0, 0.0]);
        img.px[0] = [1.0, 0.0, 0.0, 1.0];
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Blend;
        let c = build_chain(&work(img, Domain::LinearLight, true), &p);
        assert_eq!(c[1].px[0], [1.0, 0.0, 0.0, 0.25]);
    }

    #[test]
    fn zero_alpha_footprint_falls_back_to_plain_average() {
        let mut img = Rgba32F::new(2, 1, [0.2, 0.4, 0.6, 0.0]);
        img.px[1] = [0.4, 0.0, 0.2, 0.0];
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Cutout;
        let c = build_chain(&work(img, Domain::LinearLight, true), &p);
        let v = c[1].px[0];
        assert!(
            (v[0] - 0.3).abs() < 1e-6 && (v[1] - 0.2).abs() < 1e-6 && (v[2] - 0.4).abs() < 1e-6
        );
        assert_eq!(v[3], 0.0);
    }

    #[test]
    fn alpha_weighting_is_off_when_alpha_dropped_or_policy_is_data() {
        let mut img = Rgba32F::new(2, 1, [0.0, 0.0, 0.0, 1.0]);
        img.px[0] = [1.0, 0.0, 0.0, 1.0];
        img.px[1] = [0.0, 0.0, 0.0, 0.0];
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Blend;
        // alpha channel was removed: plain average even though the policy would weight.
        let c = build_chain(&work(img.clone(), Domain::LinearLight, false), &p);
        assert!((c[1].px[0][0] - 0.5).abs() < 1e-6);
        // data alpha: plain average.
        p.alpha.policy = AlphaPolicy::Data;
        let c = build_chain(&work(img, Domain::LinearLight, true), &p);
        assert!((c[1].px[0][0] - 0.5).abs() < 1e-6 && (c[1].px[0][3] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn weighted_chain_matches_base_footprint_average_at_level_2() {
        // 4x1 with alphas 1, 0, 0.5, 0.5: the level-2 colour is sum(c*a)/sum(a) over all four texels.
        let mut img = Rgba32F::new(4, 1, [0.0, 0.0, 0.0, 0.0]);
        img.px[0] = [1.0, 0.0, 0.0, 1.0];
        img.px[1] = [0.0, 1.0, 0.0, 0.0];
        img.px[2] = [0.0, 0.0, 1.0, 0.5];
        img.px[3] = [0.0, 0.0, 1.0, 0.5];
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Cutout;
        let c = build_chain(&work(img, Domain::LinearLight, true), &p);
        let v = c[2].px[0];
        assert!((v[0] - 0.5).abs() < 1e-6 && v[1].abs() < 1e-6 && (v[2] - 0.5).abs() < 1e-6);
        assert!((v[3] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn normals_renormalised_from_level_1_only() {
        let mut img = Rgba32F::new(2, 1, [0.0, 0.0, 1.0, 1.0]);
        img.px[0] = [1.0, 0.0, 0.0, 1.0];
        let c = build_chain(
            &work(img.clone(), Domain::Normal, true),
            &profile(Subtype::Normal),
        );
        assert_eq!(c[0].px, img.px);
        let v = c[1].px[0];
        assert!(
            (v[0] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5
                && (v[2] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5
        );
        assert_eq!(v[3], 1.0); // specular alpha is a plain box, not part of the vector
    }

    #[test]
    fn normal_with_cancelling_vectors_falls_back_to_flat() {
        let mut img = Rgba32F::new(2, 1, [0.0, 0.0, 0.0, 1.0]);
        img.px[0] = [1.0, 0.0, 0.0, 1.0];
        img.px[1] = [-1.0, 0.0, 0.0, 1.0];
        let c = build_chain(&work(img, Domain::Normal, true), &profile(Subtype::Normal));
        assert_eq!(&c[1].px[0][..3], &[0.0, 0.0, 1.0]);
    }

    #[test]
    fn msn_is_length_only_without_z_clamp_or_flat_fallback() {
        // R = X, G = Z, B = Y. Negative "Z" must survive: no Normal-style z >= 0 clamp.
        let mut img = Rgba32F::new(2, 1, [0.0, 0.0, 0.0, 1.0]);
        img.px[0] = [0.0, -0.3, -0.4, 1.0];
        img.px[1] = [0.0, -0.3, -0.4, 1.0];
        let c = build_chain(&work(img, Domain::Msn, true), &profile(Subtype::Msn));
        let v = c[1].px[0];
        assert!(v[0].abs() < 1e-6 && (v[1] + 0.6).abs() < 1e-6 && (v[2] + 0.8).abs() < 1e-6);
        // exactly cancelling vectors stay zero: Msn has no flat-normal default.
        let mut img = Rgba32F::new(2, 1, [0.0, 0.0, 0.0, 1.0]);
        img.px[0] = [1.0, 0.0, 0.0, 1.0];
        img.px[1] = [-1.0, 0.0, 0.0, 1.0];
        let w = work(img, Domain::Msn, true);
        let mut p = profile(Subtype::Msn);
        for mode in [NormalBase::Renormalize, NormalBase::Keep] {
            p.mips.normal_base = mode;
            let c = build_chain(&w, &p);
            assert_eq!(&c[1].px[0][..3], &[0.0, 0.0, 0.0]);
        }
    }

    #[test]
    fn flow_is_never_normalised_even_though_presets_say_renormalize() {
        let p = profile(Subtype::Flow);
        assert_eq!(p.mips.normal, NormalMips::Renormalize);
        let mut img = Rgba32F::new(2, 1, [0.0, 0.0, 0.0, 1.0]);
        img.px[0] = [1.0, 0.0, 0.0, 1.0];
        img.px[1] = [0.0, 1.0, 0.0, 1.0];
        let c = build_chain(&work(img, Domain::SignedRg, true), &p);
        let v = c[1].px[0];
        let len = (v[0] * v[0] + v[1] * v[1]).sqrt();
        assert!(len < 0.75, "length {len}");
        assert!((v[0] - 0.5).abs() < 1e-6 && (v[1] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn flow_keeps_negative_components() {
        let mut img = Rgba32F::new(2, 1, [-0.5, -0.25, 0.0, 1.0]);
        img.px[1] = [-0.5, -0.75, 0.0, 1.0];
        let c = build_chain(&work(img, Domain::SignedRg, true), &profile(Subtype::Flow));
        assert!((c[1].px[0][0] + 0.5).abs() < 1e-6 && (c[1].px[0][1] + 0.5).abs() < 1e-6);
    }

    #[test]
    fn roughness_is_averaged_as_alpha_r_squared() {
        let mut img = Rgba32F::new(2, 1, [0.0, 0.0, 0.0, 1.0]);
        img.px[1][0] = 1.0;
        let w = preprocess(img, &profile(Subtype::Rmaos));
        let c = build_chain(&w, &profile(Subtype::Rmaos));
        assert!((c[1].px[0][0] - 0.5f32.sqrt()).abs() < 1e-6);
        assert_eq!(c[0].px[1][0], 1.0);
    }

    #[test]
    fn roughness_mip_0_is_untouched_and_other_channels_are_plain() {
        let mut img = Rgba32F::new(2, 1, [0.3, 0.2, 0.1, 1.0]);
        img.px[1] = [0.6, 0.4, 0.3, 1.0];
        let p = profile(Subtype::Rmaos);
        let w = preprocess(img, &p);
        let c = build_chain(&w, &p);
        assert_eq!(c[0].px, w.img.px);
        assert!((c[1].px[0][0] - ((0.09f32 + 0.36) / 2.0).sqrt()).abs() < 1e-6);
        assert!((c[1].px[0][1] - 0.3).abs() < 1e-6 && (c[1].px[0][2] - 0.2).abs() < 1e-6);
    }

    #[test]
    fn hdr_levels_clamp_negatives_but_keep_highlights() {
        let mut img = Rgba32F::new(2, 1, [-1.0, 4.0, 0.5, 1.0]);
        img.px[1] = [-3.0, 8.0, 0.5, 1.0];
        let c = build_chain(
            &work(img.clone(), Domain::Hdr, false),
            &profile(Subtype::PbrEmissive),
        );
        assert_eq!(c[0].px, img.px); // mip 0 passes through
        assert_eq!(&c[1].px[0][..3], &[0.0, 6.0, 0.5]);
    }

    #[test]
    fn linear_light_and_stored_levels_clamp_to_unit_range() {
        let mut img = Rgba32F::new(2, 1, [1.4, -0.2, 0.5, 1.0]);
        img.px[1] = [1.4, -0.2, 0.5, 1.0];
        for d in [Domain::LinearLight, Domain::Stored] {
            let c = build_chain(&work(img.clone(), d, false), &profile(Subtype::GenericData));
            assert_eq!(&c[1].px[0][..3], &[1.0, 0.0, 0.5]);
        }
    }

    #[test]
    fn none_keyword_gives_a_single_level() {
        let mut p = profile(Subtype::GenericData);
        p.mips.levels = MipLevels::Keyword(MipKeyword::None);
        let c = build_chain(
            &work(Rgba32F::new(8, 8, [0.5; 4]), Domain::Stored, false),
            &p,
        );
        assert_eq!(c.len(), 1);
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-6
    }

    /// Red = 1 on one line (column `at` when `across_x`, else row `at`), 0 elsewhere; alpha 1.
    fn line_image(w: u32, h: u32, across_x: bool, at: u32) -> Rgba32F {
        let mut img = Rgba32F::new(w, h, [0.0, 0.0, 0.0, 1.0]);
        for y in 0..h {
            for x in 0..w {
                if (across_x && x == at) || (!across_x && y == at) {
                    img.at_mut(x, y)[0] = 1.0;
                }
            }
        }
        img
    }

    #[test]
    fn odd_width_centre_column_is_area_exact_at_every_level() {
        // 5x4 -> 2x2 -> 1x1. The centre column is split half and half between the two columns:
        // 0.5 / 2.5 = 0.2 everywhere (overlapping whole texels would give 1/3).
        let c = build_chain(
            &work(line_image(5, 4, true, 2), Domain::Stored, false),
            &profile(Subtype::GenericData),
        );
        assert_eq!(c.len(), 3);
        for l in &c[1..] {
            assert!(l.px.iter().all(|p| close(p[0], 0.2) && p[3] == 1.0));
        }
    }

    #[test]
    fn odd_height_centre_row_is_area_exact_at_every_level() {
        let c = build_chain(
            &work(line_image(4, 5, false, 2), Domain::Stored, false),
            &profile(Subtype::GenericData),
        );
        assert_eq!(c.len(), 3);
        for l in &c[1..] {
            assert!(l.px.iter().all(|p| close(p[0], 0.2) && p[3] == 1.0));
        }
    }

    #[test]
    fn odd_square_centre_texel_keeps_total_energy() {
        // 5x5 -> 2x2 -> 1x1: each child gets (0.5 * 0.5) / (2.5 * 2.5) = 0.04, and the mean of the
        // whole image is 1/25 = 0.04 at the last level.
        let mut img = Rgba32F::new(5, 5, [0.0, 0.0, 0.0, 1.0]);
        img.at_mut(2, 2)[0] = 1.0;
        let c = build_chain(
            &work(img, Domain::Stored, false),
            &profile(Subtype::GenericData),
        );
        assert_eq!(c.len(), 3);
        assert!(c[1].px.iter().all(|p| close(p[0], 0.04)));
        assert!(close(c[2].px[0][0], 0.04));
    }

    #[test]
    fn odd_width_plain_alpha_average_uses_area_weights() {
        // Alpha is data here (plain mean): a single opaque centre texel of 5 gives 0.2 per child.
        let mut img = Rgba32F::new(5, 1, [0.0; 4]);
        img.px[2][3] = 1.0;
        let mut p = profile(Subtype::GenericData);
        p.alpha.policy = AlphaPolicy::Data;
        let c = build_chain(&work(img, Domain::Stored, true), &p);
        assert!(close(c[1].px[0][3], 0.2) && close(c[1].px[1][3], 0.2));
        assert!(close(c[2].px[0][3], 0.2));
    }

    #[test]
    fn odd_width_alpha_weighted_rgb_uses_area_times_alpha() {
        let mut img = Rgba32F::new(5, 1, [0.0; 4]);
        for (i, (r, a)) in [
            (0.2f32, 1.0f32),
            (0.4, 0.5),
            (0.6, 1.0),
            (0.8, 0.25),
            (1.0, 0.0),
        ]
        .into_iter()
        .enumerate()
        {
            img.px[i] = [r, 0.0, 0.0, a];
        }
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Cutout;
        let c = build_chain(&work(img, Domain::LinearLight, true), &p);
        // child 0 covers texels 0, 1 and half of 2; child 1 half of 2, then 3 and 4.
        let c0 = (0.2 * 1.0 + 0.4 * 0.5 + 0.6 * 0.5) / (1.0 + 0.5 + 0.5);
        let c1 = (0.6 * 0.5 + 0.8 * 0.25) / (0.5 + 0.25);
        assert!(close(c[1].px[0][0], c0) && close(c[1].px[1][0], c1));
        assert!(close(c[1].px[0][3], 2.0 / 2.5) && close(c[1].px[1][3], 0.75 / 2.5));
        // The last level equals the base-footprint weighted mean: sum(c a) / sum(a).
        let direct = (0.2 + 0.2 + 0.6 + 0.2) / 2.75;
        assert!(close(c[2].px[0][0], direct), "{}", c[2].px[0][0]);
        assert!(close(c[2].px[0][3], 2.75 / 5.0));
    }

    #[test]
    fn area_path_agrees_with_pair_path_on_even_sizes() {
        let mut seed = 7u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / 16_777_216.0
        };
        for (w, h) in [(8u32, 8u32), (16, 2), (1, 8), (6, 4)] {
            let mut img = Rgba32F::new(w, h, [0.0; 4]);
            for p in &mut img.px {
                *p = [rnd(), rnd(), rnd(), if rnd() < 0.3 { 0.0 } else { rnd() }];
            }
            for weighted in [false, true] {
                let a = area_resample(&img, ((w / 2).max(1), (h / 2).max(1)), weighted);
                let b = downsample(&img, weighted);
                assert_eq!((a.width, a.height), (b.width, b.height));
                for (pa, pb) in a.px.iter().zip(&b.px) {
                    for c in 0..4 {
                        assert!((pa[c] - pb[c]).abs() < 1e-6, "{w}x{h} weighted={weighted}");
                    }
                }
            }
        }
    }

    #[test]
    fn weighted_chain_carries_child_alpha_as_weight() {
        // 4x1, alphas 1, 1, 0.25, 0 (the last colour is invisible and must not leak). Level 1 has
        // alphas 1 and 0.125, so the weights at level 2 are unequal: the result is
        // sum(c a) / sum(a) over the base, not the plain mean of the level-1 colours.
        let mut img = Rgba32F::new(4, 1, [0.0; 4]);
        img.px[0] = [1.0, 0.0, 0.0, 1.0];
        img.px[1] = [0.0, 1.0, 0.0, 1.0];
        img.px[2] = [0.0, 0.0, 1.0, 0.25];
        img.px[3] = [1.0, 1.0, 1.0, 0.0];
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Cutout;
        let c = build_chain(&work(img, Domain::LinearLight, true), &p);
        let v = c[2].px[0];
        let (e0, e1, e2) = (1.0 / 2.25, 1.0 / 2.25, 0.25 / 2.25);
        assert!(
            close(v[0], e0) && close(v[1], e1) && close(v[2], e2),
            "{v:?}"
        );
        assert!(close(v[3], 2.25 / 4.0));
    }

    #[test]
    fn weighted_chain_matches_direct_footprint_mean_at_every_level() {
        let alphas = [1.0f32, 0.5, 0.0, 0.25, 0.75, 0.125, 1.0, 0.0];
        let reds = [0.9f32, 0.1, 0.7, 0.3, 0.5, 0.2, 0.8, 0.4];
        let mut img = Rgba32F::new(8, 1, [0.0; 4]);
        for i in 0..8 {
            img.px[i] = [reds[i], 0.0, 0.0, alphas[i]];
        }
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Blend;
        let c = build_chain(&work(img, Domain::LinearLight, true), &p);
        assert_eq!(c.len(), 4);
        for (k, level) in c.iter().enumerate().skip(1) {
            let span = 1usize << k;
            for (i, px) in level.px.iter().enumerate() {
                let r = i * span..(i + 1) * span;
                let sa: f32 = alphas[r.clone()].iter().sum();
                let sca: f32 = r.clone().map(|j| reds[j] * alphas[j]).sum();
                assert!(close(px[3], sa / span as f32), "level {k} texel {i}");
                if sa > 0.0 {
                    assert!(close(px[0], sca / sa), "level {k} texel {i}");
                }
            }
        }
    }

    #[test]
    fn nan_source_sample_does_not_poison_the_chain() {
        let mut img = Rgba32F::new(4, 4, [1.0, 1.0, 1.0, 1.0]);
        img.px[0][0] = f32::NAN;
        let p = profile(Subtype::GenericData);
        let w = preprocess(img, &p);
        let c = build_chain(&w, &p);
        assert_eq!(c.len(), 3);
        for l in &c {
            assert!(l.px.iter().all(|p| p.iter().all(|v| v.is_finite())));
        }
        // NaN counts as 0: 15 of 16 base texels are white.
        assert!(close(c[2].px[0][0], 15.0 / 16.0), "{}", c[2].px[0][0]);
        assert_eq!(&c[2].px[0][1..3], &[1.0, 1.0]);
    }

    #[test]
    fn infinities_become_finite_before_accumulation() {
        // LDR: +inf -> 1, -inf -> 0.
        let mut img = Rgba32F::new(2, 1, [0.5, 0.5, 0.5, 1.0]);
        img.px[0][0] = f32::INFINITY;
        img.px[1][1] = f32::NEG_INFINITY;
        let mut p = profile(Subtype::GenericData);
        p.alpha.policy = AlphaPolicy::Data;
        let w = preprocess(img, &p);
        assert_eq!(&w.img.px[0][..3], &[1.0, 0.5, 0.5]);
        assert_eq!(&w.img.px[1][..3], &[0.5, 0.0, 0.5]);
        let c = build_chain(&w, &p);
        assert!(close(c[1].px[0][0], 0.75) && close(c[1].px[0][1], 0.25));
        // HDR: +inf -> 65504 (largest finite half), -inf -> 0.
        let mut p = profile(Subtype::PbrEmissive);
        p.color.content = ColorContent::Linear;
        let mut img = Rgba32F::new(2, 1, [1.0, 1.0, 1.0, 1.0]);
        img.px[0][0] = f32::INFINITY;
        img.px[1][1] = f32::NEG_INFINITY;
        let w = preprocess(img, &p);
        assert_eq!(w.img.px[0][0], 65504.0);
        assert_eq!(w.img.px[1][1], 0.0);
        let c = build_chain(&w, &p);
        assert!(close(c[1].px[0][0], (65504.0 + 1.0) / 2.0));
    }

    #[test]
    fn non_finite_vector_samples_decode_to_unit_extremes() {
        // Normal maps: -inf is the most negative component (-1 after decode), +inf is +1.
        let mut p = profile(Subtype::Normal);
        p.channels.reconstruct_z = false;
        p.channels.flip_green = false;
        let w = preprocess(
            Rgba32F::new(1, 1, [f32::NEG_INFINITY, f32::INFINITY, f32::NAN, 1.0]),
            &p,
        );
        assert_eq!(w.img.px[0][0], -1.0);
        assert_eq!(w.img.px[0][1], 1.0);
        assert_eq!(w.img.px[0][2], 0.0); // NaN -> 0 -> decoded -1 -> z clamps to 0
        assert!(w.img.px[0][3].is_finite());
        // Flow: only RG are vector channels.
        let mut p = profile(Subtype::Flow);
        p.alpha.policy = AlphaPolicy::Data;
        let w = preprocess(
            Rgba32F::new(1, 1, [f32::NEG_INFINITY, f32::INFINITY, 0.5, 1.0]),
            &p,
        );
        assert_eq!(&w.img.px[0][..2], &[-1.0, 1.0]);
    }

    #[test]
    fn non_finite_alpha_is_sanitised_when_alpha_is_kept() {
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Blend;
        let mut img = Rgba32F::new(4, 1, [0.5, 0.5, 0.5, 0.5]);
        img.px[0][3] = f32::NAN;
        img.px[1][3] = f32::INFINITY;
        img.px[2][3] = f32::NEG_INFINITY;
        let w = preprocess(img, &p);
        assert!(w.alpha_present);
        let a: Vec<f32> = w.img.px.iter().map(|p| p[3]).collect();
        assert_eq!(a, [0.0, 1.0, 0.0, 0.5]);
        let c = build_chain(&w, &p);
        assert!(c
            .iter()
            .all(|l| l.px.iter().all(|p| p.iter().all(|v| v.is_finite()))));
    }

    #[test]
    fn hdr_negatives_are_clamped_before_accumulation() {
        // Without the base clamp mip 1 would be (-4 + 8) / 2 = 2 while mip 0 encodes as 0 and 8.
        let mut p = profile(Subtype::PbrEmissive);
        p.color.content = ColorContent::Linear;
        let mut img = Rgba32F::new(2, 1, [-4.0, 1.0, 1.0, 1.0]);
        img.px[1][0] = 8.0;
        let w = preprocess(img, &p);
        assert_eq!(w.domain, Domain::Hdr);
        let c = build_chain(&w, &p);
        assert_eq!((c[0].px[0][0], c[0].px[1][0]), (0.0, 8.0));
        assert!(close(c[1].px[0][0], 4.0));
    }

    #[test]
    fn box_is_the_default_and_unchanged() {
        assert_eq!(profile(Subtype::Diffuse).mips.filter, MipFilter::Box);
        // The pre-M6 chain is restated by the existing tests; this asserts the non-box branch is not taken.
        let w = work(rnd_image(8, 8, 1), Domain::LinearLight, false);
        let p = profile(Subtype::Diffuse);
        assert_eq!(effective_filter(&w, &p), MipFilter::Box);
    }

    #[test]
    fn non_box_levels_are_resampled_directly_from_mip_0() {
        for f in [MipFilter::Tent, MipFilter::Mitchell, MipFilter::Kaiser] {
            let mut p = profile(Subtype::Diffuse);
            p.alpha.policy = AlphaPolicy::Remove;
            p.mips.filter = f;
            let img = rnd_image(16, 16, 7);
            let c = build_chain(&work(img.clone(), Domain::LinearLight, false), &p);
            for (k, level) in c.iter().enumerate().skip(1) {
                let mut d = crate::filter::resample_rgb(
                    &img,
                    (level.width, level.height),
                    f,
                    AxisEdge::Wrap,
                );
                if f == MipFilter::Kaiser {
                    d = footprint_clamped(&img, d);
                }
                for (a, b) in level.px.iter().zip(&d.px) {
                    for ch in 0..3 {
                        assert!(
                            (a[ch] - b[ch].clamp(0.0, 1.0)).abs() < 1e-6,
                            "{f:?} level {k}"
                        );
                    }
                }
            }
            // Not recursive: resampling level 1 again gives a different level 2.
            let rec =
                crate::filter::resample_rgb(&c[1], (c[2].width, c[2].height), f, AxisEdge::Wrap);
            let diff = c[2]
                .px
                .iter()
                .zip(&rec.px)
                .map(|(a, b)| (a[0] - b[0]).abs())
                .fold(0.0f32, f32::max);
            assert!(diff > 1e-4, "{f:?}: {diff}");
        }
    }

    #[test]
    fn non_box_alpha_stays_the_box_alpha_bit_for_bit() {
        let img = rnd_image(16, 16, 3); // random alpha
        let mut bx = profile(Subtype::Diffuse);
        bx.alpha.policy = AlphaPolicy::Data;
        let mut k = bx.clone();
        k.mips.filter = MipFilter::Kaiser;
        let w = work(img, Domain::LinearLight, true);
        let (a, b) = (build_chain(&w, &bx), build_chain(&w, &k));
        for (la, lb) in a.iter().zip(&b) {
            assert!(la.px.iter().zip(&lb.px).all(|(x, y)| x[3] == y[3]));
        }
        assert_ne!(a[1].px, b[1].px); // RGB did change
    }

    /// Opaque green texels with a transparent red column every 4th: nothing but green may reach any level.
    fn green_with_red_transparent_columns() -> Rgba32F {
        let mut img = Rgba32F::new(16, 16, [0.0, 1.0, 0.0, 1.0]);
        for y in 0..16 {
            for x in (0..16).step_by(4) {
                *img.at_mut(x, y) = [1.0, 0.0, 0.0, 0.0];
            }
        }
        img
    }

    fn cutout_tent() -> Profile {
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Cutout;
        p.mips.filter = MipFilter::Tent;
        p
    }

    #[test]
    fn tent_and_kaiser_are_effective_on_alpha_weighted_colour_but_mitchell_is_not() {
        let w = work(
            green_with_red_transparent_columns(),
            Domain::LinearLight,
            true,
        );
        let mut p = cutout_tent();
        assert_eq!(effective_filter(&w, &p), MipFilter::Tent);
        p.mips.filter = MipFilter::Kaiser;
        assert_eq!(effective_filter(&w, &p), MipFilter::Kaiser);
        p.mips.filter = MipFilter::Mitchell;
        assert_eq!(effective_filter(&w, &p), MipFilter::Box);
    }

    /// Note NQ1: the weighted Kaiser leaves alpha as the box chain's, bit for bit, under every weighted policy, and
    /// its RGB is neither the box's nor the weighted tent's. Catches Kaiser falling back to box (equal RGB) and a
    /// weighted Kaiser that writes alpha.
    #[test]
    fn weighted_kaiser_keeps_the_box_alpha_bit_for_bit() {
        let mut img = rnd_image(32, 32, 7);
        for y in 0..32 {
            for x in 10..14 {
                img.at_mut(x, y)[3] = 0.0;
            }
        }
        let w = work(img, Domain::LinearLight, true);
        for policy in [
            AlphaPolicy::Cutout,
            AlphaPolicy::Blend,
            AlphaPolicy::CutoutBlend,
        ] {
            let mut kaiser = cutout_tent();
            kaiser.alpha.policy = policy;
            kaiser.mips.filter = MipFilter::Kaiser;
            let mut boxed = kaiser.clone();
            boxed.mips.filter = MipFilter::Box;
            let mut tent = kaiser.clone();
            tent.mips.filter = MipFilter::Tent;
            let (k, b, t) = (
                build_chain(&w, &kaiser),
                build_chain(&w, &boxed),
                build_chain(&w, &tent),
            );
            assert!(k.len() > 2 && k.len() == b.len());
            for (lk, lb) in k.iter().zip(&b) {
                assert!(
                    lk.px
                        .iter()
                        .zip(&lb.px)
                        .all(|(x, y)| x[3].to_bits() == y[3].to_bits()),
                    "{policy:?}"
                );
            }
            assert_ne!(k[1].px, b[1].px, "{policy:?}: RGB equals box");
            assert_ne!(k[1].px, t[1].px, "{policy:?}: RGB equals tent");
        }
    }

    /// [`hard_step_off_the_pairs`] with alpha 1 on the left and 0.4 from column 33.
    fn hard_step_with_alpha() -> Rgba32F {
        let mut img = hard_step_off_the_pairs();
        for (i, px) in img.px.iter_mut().enumerate() {
            px[3] = if i % 64 >= 33 { 0.4 } else { 1.0 };
        }
        img
    }

    /// Note NQ3: the weighted Kaiser is clamped to each footprint like the plain one, whatever the key, and its alpha
    /// is the box's. Premise: the unclamped weighted resample rings (at level 1, by more than 1/255). Catches a
    /// weighted path that skips the clamp, and a chain that falls back to box (the assert_ne).
    #[test]
    fn weighted_kaiser_stays_inside_each_footprint() {
        let img = hard_step_with_alpha();
        let w = work(img.clone(), Domain::LinearLight, true);
        for (width, edge) in [
            (3u8, MipEdge::Wrap),
            (8, MipEdge::Clamp),
            (8, MipEdge::Auto),
        ] {
            let mut p = cutout_tent();
            p.mips.filter = MipFilter::Kaiser;
            (p.mips.kaiser_width, p.mips.edge) = (width, edge);
            let chain = build_chain(&w, &p);
            let (ex, ey) = resolve_edges(&img, &p);
            let size = (chain[1].width, chain[1].height);
            let raw =
                crate::filter::resample_rgb_weighted_kaiser_xy::<false>(&img, size, width, ex, ey);
            let ring = worst_outside(&img, &raw);
            assert!(ring > 1.0 / 255.0, "{width} {edge:?}: premise {ring}");
            for (l, level) in chain.iter().enumerate().skip(1) {
                assert_eq!(
                    worst_outside(&chain[0], level),
                    0.0,
                    "{width} {edge:?} level {l}"
                );
            }
            let mut off = p.clone();
            off.mips.anti_ringing = false;
            let mut on = p.clone();
            on.mips.anti_ringing = true;
            assert_eq!(
                build_chain(&w, &off),
                build_chain(&w, &on),
                "{width} {edge:?}"
            );
            let mut bx = p.clone();
            bx.mips.filter = MipFilter::Box;
            let boxed = build_chain(&w, &bx);
            assert_ne!(chain[1].px, boxed[1].px, "{width} {edge:?}: chain is box");
            for (lk, lb) in chain.iter().zip(&boxed) {
                assert!(lk
                    .px
                    .iter()
                    .zip(&lb.px)
                    .all(|(x, y)| x[3].to_bits() == y[3].to_bits()));
            }
        }
    }

    /// Note NQ1: with alpha 1 everywhere the weighted Kaiser is the clamped plain Kaiser (the weighted kernel with
    /// unit weights). Catches a weighted path that runs another kernel; the chain is box before the change.
    #[test]
    fn opaque_weighted_kaiser_is_the_clamped_plain_kaiser() {
        let mut img = rnd_image(32, 32, 23);
        for px in &mut img.px {
            px[3] = 1.0;
        }
        let mut cutout = cutout_tent();
        cutout.mips.filter = MipFilter::Kaiser;
        let mut remove = cutout.clone();
        remove.alpha.policy = AlphaPolicy::Remove;
        let weighted = build_chain(&work(img.clone(), Domain::LinearLight, true), &cutout);
        let plain = build_chain(&work(img, Domain::LinearLight, false), &remove);
        assert!(weighted.len() > 2 && weighted.len() == plain.len());
        for (k, (a, b)) in weighted.iter().zip(&plain).enumerate().skip(1) {
            for (x, y) in a.px.iter().zip(&b.px) {
                assert!((0..3).all(|c| (x[c] - y[c]).abs() < 1e-5), "level {k}");
            }
        }
    }

    /// Review Focus 1: a cutout policy on an image without alpha (`alpha_present` false) is not weighted, so it takes
    /// the plain clamped Kaiser, the same chain as `Remove`. Catches the filter still barred on a cutout policy.
    #[test]
    fn a_cutout_policy_without_alpha_takes_the_clamped_plain_kaiser() {
        let img = rnd_image(32, 32, 29);
        let mut cutout = cutout_tent();
        cutout.mips.filter = MipFilter::Kaiser;
        let mut remove = cutout.clone();
        remove.alpha.policy = AlphaPolicy::Remove;
        let w = work(img, Domain::LinearLight, false);
        assert_eq!(effective_filter(&w, &cutout), MipFilter::Kaiser);
        assert_eq!(build_chain(&w, &cutout), build_chain(&w, &remove));
    }

    #[test]
    fn weighted_tent_ignores_transparent_colour() {
        let w = work(
            green_with_red_transparent_columns(),
            Domain::LinearLight,
            true,
        );
        let c = build_chain(&w, &cutout_tent());
        assert!(c.len() > 2);
        for (k, level) in c.iter().enumerate().skip(1) {
            for q in &level.px {
                assert!(
                    q[0].abs() < 1e-6 && (q[1] - 1.0).abs() < 1e-6 && q[2].abs() < 1e-6,
                    "level {k}: {q:?}"
                );
            }
        }
    }

    #[test]
    fn weighted_tent_alpha_is_the_box_alpha() {
        let w = work(rnd_image(16, 16, 11), Domain::LinearLight, true);
        let tent = cutout_tent();
        let mut bx = tent.clone();
        bx.mips.filter = MipFilter::Box;
        let (a, b) = (build_chain(&w, &bx), build_chain(&w, &tent));
        for (la, lb) in a.iter().zip(&b) {
            assert!(la.px.iter().zip(&lb.px).all(|(x, y)| x[3] == y[3]));
        }
        assert_ne!(a[1].px, b[1].px); // RGB did change
    }

    #[test]
    fn weighted_tent_is_not_the_plain_tent() {
        // A random alpha makes the weights uneven: the weighted level differs from the unweighted one.
        let img = rnd_image(16, 16, 5);
        let w = work(img.clone(), Domain::LinearLight, true);
        let c = build_chain(&w, &cutout_tent());
        let plain = crate::filter::resample_rgb(&img, (8, 8), MipFilter::Tent, AxisEdge::Wrap);
        assert!(c[1]
            .px
            .iter()
            .zip(&plain.px)
            .any(|(a, b)| (a[0] - b[0]).abs() > 1e-3));
    }

    #[test]
    fn kaiser_overshoot_is_clamped_in_linear_light() {
        // A one-texel white spike on black: Kaiser rings below 0 next to it at level 1.
        let mut img = Rgba32F::new(16, 16, [0.0, 0.0, 0.0, 1.0]);
        img.at_mut(8, 8)[..3].copy_from_slice(&[1.0, 1.0, 1.0]);
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Remove;
        p.mips.filter = MipFilter::Kaiser;
        let c = build_chain(&work(img.clone(), Domain::LinearLight, false), &p);
        let raw = crate::filter::resample_rgb(&img, (8, 8), MipFilter::Kaiser, AxisEdge::Wrap);
        assert!(raw.px.iter().any(|q| q[0] < 0.0), "the fixture must ring");
        assert!(c
            .iter()
            .skip(1)
            .all(|l| l.px.iter().all(|q| (0.0..=1.0).contains(&q[0]))));
    }

    #[test]
    fn hdr_tent_keeps_highlights_and_never_goes_negative() {
        // bc6h_uf16 and rgba16f are both HDR formats (F2); rgba16f keeps alpha, so it is removed here.
        for fmt in [Format::Bc6hUf16, Format::Rgba16f] {
            let mut img = Rgba32F::new(8, 8, [0.1, 0.1, 0.1, 1.0]);
            img.at_mut(3, 3)[0] = 100.0;
            let mut p = profile(Subtype::PbrEmissive);
            p.format = fmt;
            p.alpha.policy = AlphaPolicy::Remove;
            p.mips.filter = MipFilter::Tent;
            let w = work(img, Domain::Hdr, false);
            assert_eq!(effective_filter(&w, &p), MipFilter::Tent, "{fmt:?}");
            let c = build_chain(&w, &p);
            assert!(c[1].px.iter().any(|q| q[0] > 1.0), "{fmt:?}");
            assert!(
                c.iter().all(|l| l.px.iter().all(|q| q[0] >= 0.0)),
                "{fmt:?}"
            );
        }
    }

    #[test]
    fn box_only_contents_ignore_a_non_box_filter() {
        // A blocked profile (CFG-INVALID) never runs, but the chain itself must still be the box chain.
        for (st, dom) in [
            (Subtype::Normal, Domain::Normal),
            (Subtype::Msn, Domain::Msn),
            (Subtype::Flow, Domain::SignedRg),
            (Subtype::GenericData, Domain::Stored),
        ] {
            let img = rnd_image(8, 8, 5);
            let p = profile(st);
            let mut k = p.clone();
            k.mips.filter = MipFilter::Kaiser;
            let w = work(img, dom, true);
            assert_eq!(build_chain(&w, &p), build_chain(&w, &k), "{st:?}");
        }
        // Alpha-weighted colour; Mitchell is still barred there.
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Cutout;
        let mut k = p.clone();
        k.mips.filter = MipFilter::Mitchell;
        let w = work(rnd_image(8, 8, 9), Domain::LinearLight, true);
        assert_eq!(build_chain(&w, &p), build_chain(&w, &k));
    }

    #[test]
    fn baked_roughness_is_identical_under_any_filter_setting() {
        // A roughness member is box-only: build_chain_with + a NormalVariance gives equal chains for box and kaiser.
        // Fixture restated from `bake::tests` (`bumpy` normals, `ramp` roughness, written mip 0).
        use crate::bake::LengthPyramid;
        use crate::ops::preprocess;
        let mut normals = Rgba32F::new(16, 16, [0.0, 0.0, 0.0, 1.0]);
        for y in 0..16 {
            for x in 0..16 {
                let nx = 0.6 * (x as f32 * 1.3 + y as f32 * 0.7).sin();
                let ny = 0.6 * (x as f32 * 0.9 - y as f32 * 1.1).cos();
                let nz = (1.0 - nx * nx - ny * ny).sqrt();
                *normals.at_mut(x, y) = [nx * 0.5 + 0.5, ny * 0.5 + 0.5, nz * 0.5 + 0.5, 1.0];
            }
        }
        let nw = preprocess(normals, &profile(Subtype::PbrNormal));
        let mut written = nw.img;
        for px in &mut written.px {
            normalize_vector(px, nw.domain);
        }
        let mut rough = Rgba32F::new(16, 16, [0.0, 0.0, 0.8, 1.0]);
        for y in 0..16 {
            for x in 0..16 {
                rough.at_mut(x, y)[0] = 0.15 + 0.7 * ((x * 3 + y * 2) % 16) as f32 / 16.0;
            }
        }
        let pr = profile(Subtype::Rmaos);
        let rw = preprocess(rough, &pr);
        let nv = NormalVariance::new(LengthPyramid::build(&written), (16, 16), 0.25).unwrap();
        let mut pk = pr.clone();
        pk.mips.filter = MipFilter::Kaiser;
        let baked = build_chain_with(&rw, &pr, Some(&nv));
        assert_ne!(baked, build_chain(&rw, &pr)); // the bake is live
        assert_eq!(baked, build_chain_with(&rw, &pk, Some(&nv)));
    }

    /// The fixture of the two gloss tests: an `_n` twice the `_m`'s size (shift 1), its written (normalised) texels,
    /// and an `_m` whose G varies inside most footprints, with a 2x2 block of float gloss 1.5 (constant across one mip-1
    /// footprint; it checks the M3 clamp to g 1).
    fn gloss_fixture(flat_normal: bool) -> (Rgba32F, Rgba32F) {
        const W: u32 = 8;
        let mut normals = Rgba32F::new(2 * W, 2 * W, [0.5, 0.5, 1.0, 1.0]);
        for y in 0..2 * W {
            for x in 0..2 * W {
                if flat_normal {
                    continue;
                }
                let nx = 0.6 * (x as f32 * 1.3 + y as f32 * 0.7).sin();
                let ny = 0.6 * (x as f32 * 0.9 - y as f32 * 1.1).cos();
                let nz = (1.0 - nx * nx - ny * ny).sqrt();
                *normals.at_mut(x, y) = [nx * 0.5 + 0.5, ny * 0.5 + 0.5, nz * 0.5 + 0.5, 1.0];
            }
        }
        let nw = preprocess(normals, &profile(Subtype::Normal));
        let mut written = nw.img;
        for px in &mut written.px {
            normalize_vector(px, nw.domain);
        }
        let mut img = Rgba32F::new(W, W, [0.25, 0.0, 0.5, 0.0]);
        for y in 0..W {
            for x in 0..W {
                img.at_mut(x, y)[1] = 0.3 + 0.6 * ((x * 5 + y * 3) % W) as f32 / W as f32;
            }
        }
        for (x, y) in [(2, 2), (3, 2), (2, 3), (3, 3)] {
            img.at_mut(x, y)[1] = 1.5;
        }
        (written, img)
    }

    /// Note NU1: a blend `_m` weights its plain chain by alpha (parallax height), but the gloss bake's alpha mean is the
    /// arithmetic footprint mean: g [0, 1, 1, 1] gives mean α 0.25, not the alpha-weighted 0.10.
    #[test]
    fn complex_material_gloss_bake_ignores_the_alpha_weighting() {
        use crate::bake::LengthPyramid;
        let mut normals = Rgba32F::new(8, 8, [0.0; 4]);
        for y in 0..8 {
            for x in 0..8 {
                let nx = if (x + y) % 2 == 0 { 0.8f32 } else { -0.8 };
                *normals.at_mut(x, y) = [nx * 0.5 + 0.5, 0.5, 0.6 * 0.5 + 0.5, 1.0];
            }
        }
        let nw = preprocess(normals, &profile(Subtype::Normal));
        let mut written = nw.img;
        for px in &mut written.px {
            normalize_vector(px, nw.domain);
        }
        let mut p = profile(Subtype::ComplexMaterial);
        p.alpha.policy = AlphaPolicy::Blend;
        // 4x4, so that mip 1 is not the smallest level.
        let mut img = Rgba32F::new(4, 4, [0.25, 1.0, 0.5, 0.75]);
        for (x, y) in [(0, 0), (2, 0), (0, 2), (2, 2)] {
            *img.at_mut(x, y) = [0.25, 0.0, 0.5, 0.25];
        }
        let wk = work(img, Domain::Stored, true);
        assert!(weighted_rgb(&wk, &p));
        let nv = NormalVariance::new(LengthPyramid::build(&written), (4, 4), 0.25).unwrap();
        assert_eq!(nv.shift(), 1);
        assert!(
            (nv.add_at(1, 0, 0) - 0.0625).abs() < 1e-9,
            "{}",
            nv.add_at(1, 0, 0)
        );
        let baked = build_chain_with(&wk, &p, Some(&nv));
        let want = 1.0 - (0.25f64 * 0.25 + 0.0625).powf(0.25);
        assert!(
            (f64::from(baked[1].px[0][1]) - want).abs() < 1e-5,
            "{} vs {want}",
            baked[1].px[0][1]
        );
    }

    /// Without variance anywhere the baked chain is the unbaked chain, bit for bit.
    #[test]
    fn complex_material_gloss_without_variance_is_the_plain_chain() {
        use crate::bake::LengthPyramid;
        let (written, img) = gloss_fixture(true);
        let p = profile(Subtype::ComplexMaterial);
        let wk = work(img, Domain::Stored, false);
        let nv = NormalVariance::new(LengthPyramid::build(&written), (8, 8), 0.25).unwrap();
        let plain = build_chain(&wk, &p);
        let baked = build_chain_with(&wk, &p, Some(&nv));
        assert_eq!(plain.len(), baked.len());
        for (u, v) in plain.iter().zip(&baked) {
            for (a, b) in u.px.iter().zip(&v.px) {
                assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits));
            }
        }
    }

    /// Note NU1: with a `_n` twice the `_m`'s size (shift 1), every level's G from mip 1 on (mip 0 stays as authored,
    /// Note HD1) is `1 − (ᾱ² + add)^¼`, ᾱ the f64 mean of (1 − clamp(g, 0, 1))² over the level's mip-0 footprint; the
    /// add restated in f64 from the written `_n`'s footprint (the `_m` level + 1). Where it is 0 the smallest level keeps
    /// the unbaked chain's value and the others give `1 − √ᾱ` (Note PS3). R, B and A are untouched.
    #[test]
    fn complex_material_gloss_bakes_the_mean_alpha_with_a_larger_normal() {
        use crate::bake::LengthPyramid;
        const W: u32 = 8;
        let t = 0.25f64;
        let (written, img) = gloss_fixture(false);
        let p = profile(Subtype::ComplexMaterial);
        let src = img.clone();
        let wk = work(img, Domain::Stored, false);
        let nv = NormalVariance::new(LengthPyramid::build(&written), (W, W), t).unwrap();
        assert_eq!(nv.shift(), 1);
        let plain = build_chain(&wk, &p);
        let baked = build_chain_with(&wk, &p, Some(&nv));
        assert_eq!(plain.len(), baked.len());
        let add_ref = |level: u32, x: u32, y: u32| {
            if level == 0 {
                return 0.0; // Note HD1: mip 0 stays as authored
            }
            let f = 1u32 << (level + 1);
            let mut s = [0.0f64; 3];
            for j in 0..f {
                for i in 0..f {
                    let q = written.at(x * f + i, y * f + j);
                    for c in 0..3 {
                        s[c] += f64::from(q[c]);
                    }
                }
            }
            let n = f64::from(f * f);
            let l = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt() / n;
            if l >= crate::bake::NOISE_FLOOR_L {
                0.0
            } else {
                let kappa = (3.0 * l - l * l * l) / (1.0 - l * l);
                // The smallest level (3, of an 8x8 `_m`) keeps half the constant (Note PS1).
                let numerator = if level == 3 { 0.5 } else { 1.0 };
                (numerator / kappa).min(t * t)
            }
        };
        for (level, (u, v)) in plain.iter().zip(&baked).enumerate() {
            for y in 0..u.height {
                for x in 0..u.width {
                    let (a, b) = (u.at(x, y), v.at(x, y));
                    assert_eq!((a[0], a[2], a[3]), (b[0], b[2], b[3]));
                    let add = add_ref(level as u32, x, y);
                    let want = if add > 0.0 || (1..3).contains(&level) {
                        let f = 1u32 << level;
                        let mut mean = 0.0f64;
                        for j in 0..f {
                            for i in 0..f {
                                let g = f64::from(src.at(x * f + i, y * f + j)[1]);
                                mean += (1.0 - g.clamp(0.0, 1.0)).powi(2);
                            }
                        }
                        mean /= f64::from(f * f);
                        1.0 - (mean * mean + add).min(1.0).powf(0.25)
                    } else {
                        f64::from(a[1])
                    };
                    assert!(
                        (f64::from(b[1]) - want).abs() < 1e-5,
                        "mip {level} ({x}, {y}): {} vs {want} (add {add})",
                        b[1]
                    );
                }
            }
        }
        assert_eq!(baked[0], plain[0]); // Note HD1
        assert!(add_ref(1, 0, 0) > 0.0); // and mip 1 still bakes
    }

    /// Note PS1: a baked complex `_m` adds 1/κ to every level but the smallest, which adds 1/(2κ). Hand values for a
    /// footprint length of 0.95 everywhere: mip 1 texel 0 from α 0.4, mip 2 from α 0.28 (0.402644 with 1/κ). 8x1 with
    /// three of its four levels repeats the pattern, so both values hold: a limited chain is exempt in its last level
    /// alone (0.344642 at mip 1 otherwise).
    #[test]
    fn only_the_smallest_gloss_level_bakes_with_the_old_constant() {
        let mut p = profile(Subtype::ComplexMaterial);
        for (w, levels) in [
            (4, MipLevels::Keyword(MipKeyword::Full)),
            (8, MipLevels::Count(3)),
        ] {
            p.mips.levels = levels;
            let mut img = Rgba32F::new(w, 1, [0.25, 0.6, 0.5, 1.0]);
            for px in img.px.iter_mut().step_by(4) {
                px[1] = 0.2;
            }
            let mut normals = Rgba32F::new(w, 1, [0.312_250, 0.0, 0.95, 1.0]);
            for px in normals.px.iter_mut().skip(1).step_by(2) {
                px[0] = -0.312_250;
            }
            let lengths = crate::bake::LengthPyramid::build(&normals);
            let nv = NormalVariance::new(lengths, (w, 1), 0.25).unwrap();
            let c = build_chain_with(&work(img, Domain::Stored, false), &p, Some(&nv));
            assert_eq!(c.len(), 3);
            for (level, want) in [(1, 0.323_916_f32), (2, 0.433_673)] {
                let got = c[level].px[0][1];
                assert!(
                    (got - want).abs() < 1e-5,
                    "{w}x1 mip {level}: {got} vs {want}"
                );
            }
        }
    }

    /// The smallest written level of a baked complex `_m`, restated so that no change to the production chain can move
    /// it: the box chain (weighted by alpha when `weighted`), the unweighted chain of α = (1 − clamp(g))² seeded in f32,
    /// and the add `min(2 · 0.25/κ, t²)`. Only `LengthPyramid::level` is shared with production (Note PS1).
    fn frozen_smallest_gloss(
        base: &Rgba32F,
        levels: u32,
        weighted: bool,
        (lengths, shift, t): (&crate::bake::LengthPyramid, i32, f64),
    ) -> Rgba32F {
        fn half(prev: &Rgba32F, weighted: bool) -> Rgba32F {
            let odd = |n: u32| n > 1 && n % 2 == 1;
            let (w, h) = ((prev.width / 2).max(1), (prev.height / 2).max(1));
            let mut out = Rgba32F::new(w, h, [0.0; 4]);
            if odd(prev.width) || odd(prev.height) {
                let cover = |i: u32, n: u32, m: u32| -> Vec<(u32, f64)> {
                    let (i, n, m) = (u64::from(i), u64::from(n), u64::from(m));
                    let (lo, hi) = (i * n, (i + 1) * n);
                    (lo / m..hi.div_ceil(m).min(n))
                        .map(|j| {
                            let overlap = hi.min((j + 1) * m) - lo.max(j * m);
                            (j as u32, overlap as f64 / n as f64)
                        })
                        .collect()
                };
                for y in 0..h {
                    for x in 0..w {
                        let (mut sum, mut colour) = ([0.0f64; 4], [0.0f64; 3]);
                        for (cy, vy) in cover(y, prev.height, h) {
                            for (cx, vx) in cover(x, prev.width, w) {
                                let k = prev.at(cx, cy);
                                let area = vx * vy;
                                for c in 0..4 {
                                    sum[c] += area * f64::from(k[c]);
                                }
                                for c in 0..3 {
                                    colour[c] += area * f64::from(k[c]) * f64::from(k[3]);
                                }
                            }
                        }
                        let mut px = sum.map(|v| v as f32);
                        if weighted && sum[3] > 0.0 {
                            for c in 0..3 {
                                px[c] = (colour[c] / sum[3]) as f32;
                            }
                        }
                        *out.at_mut(x, y) = px;
                    }
                }
                return out;
            }
            let pair = |d: u32, n: u32| if n == 1 { 0..1 } else { 2 * d..2 * d + 2 };
            for y in 0..h {
                for x in 0..w {
                    let (ys, xs) = (pair(y, prev.height), pair(x, prev.width));
                    let n = (xs.len() * ys.len()) as f32;
                    let (mut sum, mut colour) = ([0.0f32; 4], [0.0f32; 3]);
                    for cy in ys {
                        for cx in xs.clone() {
                            let k = prev.at(cx, cy);
                            for c in 0..4 {
                                sum[c] += k[c];
                            }
                            for c in 0..3 {
                                colour[c] += k[c] * k[3];
                            }
                        }
                    }
                    let mut px = sum.map(|v| v / n);
                    if weighted && sum[3] > 0.0 {
                        for c in 0..3 {
                            px[c] = colour[c] / sum[3];
                        }
                    }
                    *out.at_mut(x, y) = px;
                }
            }
            out
        }
        let mut alpha = base.clone();
        for px in &mut alpha.px {
            let r = 1.0 - px[1].clamp(0.0, 1.0);
            px[1] = r * r;
        }
        let mut plain = base.clone();
        for _ in 1..levels {
            (plain, alpha) = (half(&plain, weighted), half(&alpha, false));
        }
        let spread = lengths.level((levels as i32 - 1 + shift) as usize).unwrap();
        assert_eq!((spread.width, spread.height), (plain.width, plain.height));
        for (i, px) in plain.px.iter_mut().enumerate() {
            for c in &mut px[..3] {
                *c = c.clamp(0.0, 1.0);
            }
            let l = f64::from(spread.len[i]);
            let add = if l.is_nan() || l >= 0.999 {
                0.0
            } else if l <= 0.0 {
                (t * t) as f32
            } else {
                let v = 0.25 / ((3.0 * l - l * l * l) / (1.0 - l * l));
                (2.0 * v).min(t * t) as f32
            };
            if add > 0.0 {
                let a = alpha.px[i][1].max(0.0);
                px[1] = 1.0 - (a * a + add).min(1.0).powf(0.25);
            }
        }
        plain
    }

    /// Unit normals whose columns tilt left and right in turn, so the mean over an even footprint is (0, 0, z): flat in
    /// the first quarter of the width, then z about 0.96, 0.9 and 0.6.
    fn tilted_normals(w: u32, h: u32) -> Rgba32F {
        let mut img = Rgba32F::new(w, h, [0.0, 0.0, 1.0, 1.0]);
        for y in 0..h {
            for x in (0..w).filter(|x| x * 4 >= w) {
                let z = [0.96f32, 0.9, 0.6][(x * 4 / w) as usize - 1] - 0.01 * (y * 4 / h) as f32;
                let tilt = (1.0 - z * z).sqrt();
                *img.at_mut(x, y) = [if x % 2 == 0 { tilt } else { -tilt }, 0.0, z, 1.0];
            }
        }
        img
    }

    /// Note PS1: Community Shaders decides "complex" from the smallest `_m` mip alone, so that level keeps its value bit
    /// for bit. The first case is the one an f64 reduction misses: the same stored code, four f32 steps away.
    #[test]
    fn the_smallest_baked_gloss_level_is_frozen_bit_for_bit() {
        use crate::bake::LengthPyramid;
        let mut p = profile(Subtype::ComplexMaterial);
        // Texels of the smallest levels whose add is 0, below the cap, and at it.
        let mut adds = [0usize; 3];
        let mut check =
            |img: &Rgba32F, normals: &Rgba32F, p: &Profile, alpha: bool, t: f64, tag: &str| {
                let lengths = LengthPyramid::build(normals);
                let size = (img.width, img.height);
                let shift = crate::bake::bake_shift((normals.width, normals.height), size).unwrap();
                let wk = work(img.clone(), Domain::Stored, alpha);
                let weighted = p.alpha.policy == AlphaPolicy::Blend;
                assert_eq!(weighted_rgb(&wk, p), weighted, "{tag}");
                let nv = NormalVariance::new(lengths.clone(), size, t).unwrap();
                let chain = build_chain_with(&wk, p, Some(&nv));
                let n = level_count(size.0, size.1, &p.mips.levels);
                assert_eq!(chain.len(), n as usize, "{tag}");
                let want = frozen_smallest_gloss(img, n, weighted, (&lengths, shift, t));
                let got = chain.last().unwrap();
                assert_eq!((got.width, got.height), (want.width, want.height), "{tag}");
                for (i, (a, b)) in got.px.iter().zip(&want.px).enumerate() {
                    let same = a.map(f32::to_bits) == b.map(f32::to_bits);
                    assert!(same, "{tag} texel {i}: {a:?} vs {b:?}");
                }
                for &l in &lengths.level((n as i32 - 1 + shift) as usize).unwrap().len {
                    // Hand value: 0.5/κ reaches the default's t² = 0.0625 at a length of about 0.870.
                    let class = [l >= 0.999, l > 0.875 && l < 0.999, l < 0.865];
                    for (count, hit) in adds.iter_mut().zip(class) {
                        *count += usize::from(hit);
                    }
                }
                want
            };

        let mut img = Rgba32F::new(2, 2, [0.25, 0.0, 0.5, 1.0]);
        for (px, code) in img.px.iter_mut().zip([14u8, 20, 86, 94]) {
            px[1] = f32::from(code) / 255.0;
        }
        let mut normals = Rgba32F::new(2, 2, [0.312_25, 0.0, 0.95, 1.0]);
        for y in 0..2 {
            normals.at_mut(1, y)[0] = -0.312_25;
        }
        let g = check(&img, &normals, &p, false, 0.25, "2x2").px[0][1];
        assert_eq!(g, 0.185_271_68);

        for (w, h) in [(64u32, 32u32), (16, 4), (11, 5)] {
            let mut img = rnd_image(w, h, w * 31 + h);
            img.at_mut(5, 1)[1] = -0.5;
            img.at_mut(w - 2, h - 1)[1] = 1.5;
            for (y, x) in (0..4).flat_map(|y| (0..4).map(move |x| (y, x))) {
                img.at_mut(x, y)[3] = 0.0;
            }
            let mut sizes = vec![(w, h)];
            if w.is_power_of_two() {
                sizes.extend([(2 * w, 2 * h), (w / 2, h / 2)]);
            }
            for levels in [MipLevels::Keyword(MipKeyword::Full), MipLevels::Count(3)] {
                for policy in [AlphaPolicy::Data, AlphaPolicy::Blend] {
                    for &(nw, nh) in &sizes {
                        p.mips.levels = levels;
                        p.alpha.policy = policy;
                        // 0.1 caps every add above 0.01, which a clamp fixed at the default does not.
                        for t in [0.25, 0.1] {
                            let tag = format!("{w}x{h} {levels:?} {policy:?}, _n {nw}x{nh}, t {t}");
                            check(&img, &tilted_normals(nw, nh), &p, true, t, &tag);
                        }
                    }
                }
            }
        }
        assert!(adds.iter().all(|&n| n > 0), "{adds:?}");
    }

    /// Note PS3: a complex `_m`'s gloss averages (1 - g)² in every level but the smallest written one, which keeps the
    /// plain mean, also under a level count. Hand values for G 0.2, 0.6, 0.6, 0.6. Catches the r² rule in the last level
    /// (0.470850), an exemption keyed on the 1x1 level (0.367544 with two levels) and a mean of finished levels (0.483772).
    #[test]
    fn gloss_averages_alpha_in_every_level_but_the_smallest() {
        let mut img = Rgba32F::new(4, 1, [0.25, 0.6, 0.5, 1.0]);
        img.px[0][1] = 0.2;
        let wk = work(img, Domain::Stored, false);
        let mut p = profile(Subtype::ComplexMaterial);
        for (levels, want) in [
            (
                MipLevels::Keyword(MipKeyword::Full),
                &[0.2f32, 0.367_544, 0.5][..],
            ),
            (MipLevels::Count(2), &[0.2, 0.4]),
            (MipLevels::Keyword(MipKeyword::None), &[0.2]),
        ] {
            p.mips.levels = levels;
            let c = build_chain(&wk, &p);
            assert_eq!(c.len(), want.len(), "{levels:?}");
            for (level, want) in want.iter().enumerate() {
                let got = c[level].px[0][1];
                assert!(
                    (got - want).abs() < 1e-6,
                    "{levels:?} mip {level}: {got} vs {want}"
                );
            }
        }
    }

    /// Note PS3: beside a type without a gloss channel under the same profile, a complex `_m` differs in G alone and
    /// never in the smallest written level, bit for bit, on even, long, odd and limited chains, with weighted colour too.
    /// Catches gloss reached through the colour chain (it turns the alpha weights off) and any other last level.
    #[test]
    fn the_smallest_gloss_level_is_the_plain_chain_bit_for_bit() {
        let full = MipLevels::Keyword(MipKeyword::Full);
        for (w, h, levels) in [
            (16, 16, full),
            (16, 4, full),
            (11, 5, full),
            (16, 8, MipLevels::Count(3)),
        ] {
            for policy in [AlphaPolicy::Data, AlphaPolicy::Blend] {
                let mut p = profile(Subtype::ComplexMaterial);
                p.mips.filter = MipFilter::Box;
                p.mips.levels = levels;
                p.alpha.policy = policy;
                let wk = work(rnd_image(w, h, w * 31 + h), Domain::Stored, true);
                assert_eq!(weighted_rgb(&wk, &p), policy == AlphaPolicy::Blend);
                let got = build_chain(&wk, &p);
                p.subtype = Subtype::GenericData;
                let plain = build_chain(&wk, &p);
                assert_eq!(got.len(), plain.len());
                let last = got.len() - 1;
                for (level, (a, b)) in got.iter().zip(&plain).enumerate() {
                    let same = |c: usize| {
                        a.px.iter()
                            .zip(&b.px)
                            .all(|(a, b)| a[c].to_bits() == b[c].to_bits())
                    };
                    let tag = format!("{w}x{h} {policy:?} mip {level}");
                    assert!(same(0) && same(2) && same(3), "{tag}: R, B or A moved");
                    assert_eq!(same(1), level == 0 || level == last, "{tag}: G");
                }
            }
        }
    }

    /// Note PS3: a blend `_m` weights R and B by alpha, never its gloss mean: G 0, 0.9, 0.9, 0.9 with A 0.25 and 0.75
    /// gives 1 - √((1 + 3 x 0.01) / 4), not the weighted 0.6699.
    #[test]
    fn a_blend_complex_m_averages_gloss_unweighted() {
        let mut p = profile(Subtype::ComplexMaterial);
        p.alpha.policy = AlphaPolicy::Blend;
        let mut img = Rgba32F::new(4, 4, [0.6, 0.9, 0.2, 0.75]);
        *img.at_mut(0, 0) = [0.1, 0.0, 0.8, 0.25];
        let wk = work(img, Domain::Stored, true);
        assert!(weighted_rgb(&wk, &p));
        let got = build_chain(&wk, &p)[1].px[0];
        assert!((got[1] - 0.492_556).abs() < 1e-5, "{}", got[1]);
        assert!((got[0] - 0.55).abs() < 1e-6, "weighted R {}", got[0]);
    }

    /// Note PS3: a constant gloss goes through 1 - √((1 - g)²) and keeps its code, for all 256.
    #[test]
    fn uniform_gloss_keeps_every_code() {
        let p = profile(Subtype::ComplexMaterial);
        for k in 0..=255u8 {
            let img = Rgba32F::new(8, 8, [0.25, f32::from(k) / 255.0, 0.5, 1.0]);
            for (level, l) in build_chain(&work(img, Domain::Stored, false), &p)
                .iter()
                .enumerate()
            {
                for px in &l.px {
                    assert_eq!(crate::quantize::unorm8(px[1]), k, "mip {level}: {}", px[1]);
                }
            }
        }
    }

    /// Note PS3: G of an `_m` stored as sRGB is filtered in linear light, where 1 - g is no roughness, so it keeps the
    /// plain mean. Catches the rule keyed on the sub-type alone.
    #[test]
    fn an_srgb_complex_m_keeps_the_plain_mean() {
        let mut p = profile(Subtype::ComplexMaterial);
        p.mips.filter = MipFilter::Box;
        p.color.content = ColorContent::Srgb;
        let wk = preprocess(rnd_image(16, 16, 7), &p);
        assert_eq!(wk.domain, Domain::LinearLight);
        let got = build_chain(&wk, &p);
        p.subtype = Subtype::GenericData;
        assert_eq!(got, build_chain(&wk, &p));
    }

    /// Pin of existing behaviour (Note LX4, the keyless guard): every non-box level's RGB is the frozen resample of
    /// mip 0 after the domain clamp, and its alpha the box chain's, bit for bit. Tent and Mitchell only: Kaiser's taps
    /// became the mean over each source texel on purpose (Note LX8, ruling MQ-C12).
    #[test]
    fn polyphase_chains_keep_their_bits() {
        use crate::filter::tests::{frozen_resample_rgb, guard_image, EDGE_PAIRS};
        let img = guard_image(37, 23, 0x7a11);
        let w = work(img, Domain::LinearLight, false);
        let mut bx = profile(Subtype::Diffuse);
        bx.alpha.policy = AlphaPolicy::Remove;
        let boxed = build_chain(&w, &bx);
        for (edge, fe) in EDGE_PAIRS {
            for f in [MipFilter::Tent, MipFilter::Mitchell] {
                let mut p = bx.clone();
                (p.mips.filter, p.mips.edge) = (f, edge.into());
                let c = build_chain(&w, &p);
                assert_eq!(c.len(), boxed.len());
                for (k, level) in c.iter().enumerate().skip(1) {
                    let want = frozen_resample_rgb(&c[0], (level.width, level.height), f, fe);
                    for ((got, mut d), b) in level.px.iter().zip(want.px).zip(&boxed[k].px) {
                        clamp_rgb(&mut d, Domain::LinearLight);
                        let same = (0..3).all(|ch| got[ch].to_bits() == d[ch].to_bits());
                        assert!(same, "{f:?} {edge:?} level {k}: {got:?} vs {d:?}");
                        assert_eq!(got[3].to_bits(), b[3].to_bits(), "{f:?} {edge:?} level {k}");
                    }
                }
            }
        }
    }

    /// Pin (passes at RED; the mutation `KAISER_SAMPLES` 32 -> 16 makes it fail): a Kaiser chain of a 64x32 noise
    /// image at widths 3 and 6, edge Wrap, has every level's RGB equal to the self-contained frozen Kaiser resample of
    /// mip 0 after the footprint clamp (Note NQ3) and the domain clamp, bit for bit. Catches a chain that changes any Kaiser bit or builds from the level above.
    #[test]
    fn kaiser_chains_keep_their_bits() {
        use crate::filter::tests::{frozen_kaiser_resample, FrozenEdge};
        let w = work(rnd_image(64, 32, 7), Domain::LinearLight, false);
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Remove;
        (p.mips.filter, p.mips.edge) = (MipFilter::Kaiser, MipEdge::Wrap);
        for width in [3u8, 6] {
            p.mips.kaiser_width = width;
            let c = build_chain(&w, &p);
            assert!(c.len() > 3);
            for (k, level) in c.iter().enumerate().skip(1) {
                let size = (level.width, level.height);
                let want = footprint_clamped(
                    &c[0],
                    frozen_kaiser_resample(&c[0], size, width, FrozenEdge::Wrap, FrozenEdge::Wrap),
                );
                assert_eq!(level.px.len(), want.px.len(), "width {width} level {k}");
                for (got, mut d) in level.px.iter().zip(want.px) {
                    clamp_rgb(&mut d, Domain::LinearLight);
                    let same = (0..3).all(|ch| got[ch].to_bits() == d[ch].to_bits());
                    assert!(same, "width {width} level {k}: {got:?} vs {d:?}");
                }
            }
        }
    }

    /// Note LX8: `mips.kaiser_width` reaches the chain. On a noisy opaque 32x32, every Kaiser level at width 6 is the
    /// width-6 resample of mip 0 after the footprint and domain clamps, bit for bit, and differs from width 3; a tent chain is the
    /// same at both widths. Catches a chain that drops the width (width-3 bytes) and one that hands it to tent.
    #[test]
    fn kaiser_width_reaches_the_chain() {
        let w = work(rnd_image(32, 32, 19), Domain::LinearLight, false);
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Remove;
        p.mips.filter = MipFilter::Kaiser;
        let three = build_chain(&w, &p);
        p.mips.kaiser_width = 6;
        let six = build_chain(&w, &p);
        assert!(six.len() > 2 && six.len() == three.len());
        let wrap = AxisEdge::Wrap;
        for (k, (level, old)) in six.iter().zip(&three).enumerate().skip(1) {
            let size = (level.width, level.height);
            let want = footprint_clamped(
                &six[0],
                crate::filter::resample_rgb_xy(&six[0], size, MipFilter::Kaiser, 6, wrap, wrap),
            );
            for (got, mut d) in level.px.iter().zip(want.px) {
                clamp_rgb(&mut d, Domain::LinearLight);
                let same = (0..3).all(|ch| got[ch].to_bits() == d[ch].to_bits());
                assert!(same, "level {k}: {got:?} vs {d:?}");
            }
            assert_ne!(level.px, old.px, "level {k}: width 6 equals width 3");
        }
        p.mips.filter = MipFilter::Tent;
        let tent_six = build_chain(&w, &p);
        p.mips.kaiser_width = 3;
        assert_eq!(tent_six, build_chain(&w, &p));
    }

    /// 32x8: R is 0.2 in columns under 15 and 0.8 from there (an odd step, so level-1 texel 7 covers both), G the
    /// reverse, B a flat 0.5; opaque.
    fn step_image() -> Rgba32F {
        let mut img = Rgba32F::new(32, 8, [0.0, 0.0, 0.5, 1.0]);
        for y in 0..8 {
            for x in 0..32 {
                let low = x < 15;
                let px = img.at_mut(x, y);
                px[0] = if low { 0.2 } else { 0.8 };
                px[1] = if low { 0.8 } else { 0.2 };
            }
        }
        img
    }

    fn kaiser_diffuse(key: bool) -> Profile {
        let mut p = profile(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Remove;
        p.mips.filter = MipFilter::Kaiser;
        p.mips.anti_ringing = key;
        p
    }

    /// The largest distance of any RGB value of `level` outside the harness's footprint bounds of `base`.
    fn worst_outside(base: &Rgba32F, level: &Rgba32F) -> f64 {
        let b = crate::mip_metrics::footprint_bounds(base, (level.width, level.height));
        let mut worst = 0.0f64;
        for (i, px) in level.px.iter().enumerate() {
            for (c, &v) in px[..3].iter().enumerate() {
                let v = f64::from(v);
                worst = worst.max(b.min[i][c] - v).max(v - b.max[i][c]);
            }
        }
        worst
    }

    /// Note NQ3: every Kaiser level is clamped to its footprint, with `mips.anti_ringing` off or on. The premise is the
    /// raw level-1 resample, which rings. Catches a clamp that still reads the key (the key-off chain rings).
    #[test]
    fn kaiser_is_footprint_clamped_whatever_the_key() {
        let w = work(step_image(), Domain::LinearLight, false);
        let off = build_chain(&w, &kaiser_diffuse(false));
        let on = build_chain(&w, &kaiser_diffuse(true));
        let p = kaiser_diffuse(false);
        let (ex, ey) = resolve_edges(&off[0], &p);
        let size = (off[1].width, off[1].height);
        let raw = crate::filter::resample_rgb_xy(&off[0], size, MipFilter::Kaiser, 3, ex, ey);
        let ring = worst_outside(&off[0], &raw);
        assert!(ring > 1e-4, "the fixture must ring: {ring}");
        for (k, level) in off.iter().enumerate().skip(1) {
            let out = worst_outside(&off[0], level);
            assert!(out <= 1e-7, "level {k}: {out} outside its footprint");
        }
        assert_eq!(off, on);
    }

    /// Note NQ3: Mitchell is never clamped, the key on or off. Premise: its key-off level 1 rings outside its
    /// footprint. Catches a clamp that still reads the key for Mitchell.
    #[test]
    fn mitchell_is_never_footprint_clamped() {
        let w = work(step_image(), Domain::LinearLight, false);
        let mut off = kaiser_diffuse(false);
        off.mips.filter = MipFilter::Mitchell;
        let mut on = off.clone();
        on.mips.anti_ringing = true;
        let (a, b) = (build_chain(&w, &off), build_chain(&w, &on));
        let ring = worst_outside(&a[0], &a[1]);
        assert!(ring > 1e-4, "the fixture must ring: {ring}");
        assert_eq!(a, b);
    }

    /// A 64x32 hard step, 0 left of the middle column and 1 from it, opaque: Kaiser rings below 0 and above 1 at it.
    fn hard_step() -> Rgba32F {
        let mut img = Rgba32F::new(64, 32, [0.0, 0.0, 0.0, 1.0]);
        for (i, px) in img.px.iter_mut().enumerate() {
            if i % 64 >= 32 {
                px[..3].copy_from_slice(&[1.0; 3]);
            }
        }
        img
    }

    /// [`hard_step`] with column 32 at 0.25: the level-1 texel over columns 32 and 33 holds two different values, and
    /// its kernel is not symmetric about the step (a step on the pair's boundary leaves every footprint flat, and one
    /// in its middle gives 0.5 at every width).
    fn hard_step_off_the_pairs() -> Rgba32F {
        let mut img = hard_step();
        for (i, px) in img.px.iter_mut().enumerate() {
            if i % 64 == 32 {
                px[..3].copy_from_slice(&[0.25; 3]);
            }
        }
        img
    }

    fn kaiser_glow_bc6h() -> Profile {
        let mut p = profile(Subtype::Glow);
        p.format = Format::Bc6hUf16;
        p.color.tag = ColorTag::NotApplicable;
        p.alpha.policy = AlphaPolicy::Remove;
        p.mips.filter = MipFilter::Kaiser;
        p
    }

    /// Note LZ2, KF-C18: an Hdr-domain `glow` BC6H chain with Kaiser over a 0/1 step is clamped to [0, 1] at every
    /// level, like sRGB. The premise: the direct resample of level 1 goes below 0 and above 1, so both clamps are
    /// live. Catches Kaiser still falling back to box on HDR, the clamp at 1 missing on the Hdr Kaiser path (the
    /// overshoot above 1 survives), and the Hdr clamp at 0 dropped.
    #[test]
    fn hdr_kaiser_chain_clamps_to_0_and_1() {
        let p = kaiser_glow_bc6h();
        let w = work(hard_step(), Domain::Hdr, false);
        let c = build_chain_for_output(&w, &p, None, Subtype::Glow);
        let (ex, ey) = resolve_edges(&c[0], &p);
        let raw = crate::filter::resample_rgb_xy(
            &c[0],
            (c[1].width, c[1].height),
            MipFilter::Kaiser,
            p.mips.kaiser_width,
            ex,
            ey,
        );
        assert!(
            raw.px.iter().any(|q| q[..3].iter().any(|&v| v < 0.0)),
            "the fixture must ring below 0"
        );
        assert!(
            raw.px.iter().any(|q| q[..3].iter().any(|&v| v > 1.0)),
            "the fixture must ring above 1"
        );
        for (k, level) in c.iter().enumerate().skip(1) {
            assert!(
                level
                    .px
                    .iter()
                    .all(|q| q[..3].iter().all(|&v| (0.0..=1.0).contains(&v))),
                "level {k} outside [0, 1]"
            );
        }
    }

    /// KF-C18: the clamp at 1 is the HDR Kaiser path's alone. A 0/4 step through box and tent on the Hdr domain keeps
    /// its values above 1 (the flat side stays near 4 at every level); Kaiser on the same image is 1 there. Catches the clamp at 1 applied to every Hdr chain
    /// (box or tent bytes moved) and one missing from Kaiser.
    #[test]
    fn only_the_hdr_kaiser_chain_clamps_at_1() {
        let mut img = hard_step();
        for px in &mut img.px {
            for v in &mut px[..3] {
                *v *= 4.0;
            }
        }
        let w = work(img, Domain::Hdr, false);
        let max = |f: MipFilter| {
            let mut p = kaiser_glow_bc6h();
            p.mips.filter = f;
            let c = build_chain_for_output(&w, &p, None, Subtype::Glow);
            c.iter()
                .skip(1)
                .flat_map(|l| l.px.iter().flat_map(|q| q[..3].iter().copied()))
                .fold(0.0f32, f32::max)
        };
        assert!(max(MipFilter::Box) > 3.9, "box keeps 4");
        assert!(max(MipFilter::Tent) > 3.9, "tent keeps 4");
        assert_eq!(max(MipFilter::Kaiser), 1.0, "Kaiser stops at 1");
    }

    /// FNV-1a over the bits of every texel (all four lanes) of every level of `c`, level sizes included.
    fn chain_digest(c: &[Rgba32F]) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mut eat = |v: u32| {
            for b in v.to_le_bytes() {
                h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }
        };
        for l in c {
            eat(l.width);
            eat(l.height);
            for q in &l.px {
                for v in q {
                    eat(v.to_bits());
                }
            }
        }
        h
    }

    /// KF-C18 pin: the complete Hdr box and tent chains of the ringing 0/1 step keep the bits they had before the
    /// Kaiser clamp. The digests are the values of those chains at 4acbe510 (the commit before the clamp), computed
    /// from a build of it, not by hand. Catches a clamp at 1 reaching box or tent, and box substituted for tent (or
    /// the reverse), which the plateau value alone does not see.
    #[test]
    fn hdr_box_and_tent_chains_keep_their_bits() {
        let w = work(hard_step(), Domain::Hdr, false);
        let digest = |f: MipFilter| {
            let mut p = kaiser_glow_bc6h();
            p.mips.filter = f;
            chain_digest(&build_chain_for_output(&w, &p, None, Subtype::Glow))
        };
        assert_eq!(digest(MipFilter::Box), 0x5937_a8b0_1cde_6349, "box chain");
        assert_eq!(digest(MipFilter::Tent), 0xa34d_0574_714b_8dd7, "tent chain");
        assert_ne!(digest(MipFilter::Box), digest(MipFilter::Tent));
    }

    /// The HDR Kaiser path is footprint-clamped without the key (Note NQ3) and takes `mips.kaiser_width`: the raw
    /// level-1 resample rings outside its footprint, every level of the key-off chain stays inside; width 6 changes
    /// level 1. Catches a clamp skipped on the Hdr domain and a width ignored there.
    #[test]
    fn hdr_kaiser_is_clamped_and_takes_kaiser_width() {
        let w = work(hard_step_off_the_pairs(), Domain::Hdr, false);
        let mut p = kaiser_glow_bc6h();
        let chain = build_chain_for_output(&w, &p, None, Subtype::Glow);
        let (ex, ey) = resolve_edges(&chain[0], &p);
        let size = (chain[1].width, chain[1].height);
        let mut raw = crate::filter::resample_rgb_xy(&chain[0], size, MipFilter::Kaiser, 3, ex, ey);
        for px in &mut raw.px {
            clamp_rgb(px, Domain::Hdr);
        }
        assert!(worst_outside(&chain[0], &raw) > 1e-4, "raw must ring");
        for (k, level) in chain.iter().enumerate().skip(1) {
            let out = worst_outside(&chain[0], level);
            assert!(out <= 1e-7, "level {k}: {out} outside its footprint");
        }
        p.mips.kaiser_width = 6;
        let wide = build_chain_for_output(&w, &p, None, Subtype::Glow);
        assert_ne!(wide[1].px, chain[1].px, "width 6 must change level 1");
    }

    /// Passes without the key too (a pin of the exact value): wrap edges, columns alternating 0.25 and 0.75 (alpha 0
    /// and 1), 2:1. By symmetry every level-1 texel is the mean of both, 0.5, and 0.5 lies inside its footprint
    /// [0.25, 0.75], so a correct clamp leaves it. Catches a clamp that replaces every RGB with its footprint
    /// minimum (0.25) or maximum, and one that reaches the fourth lane (alpha would clamp to the bounds' 0).
    #[test]
    fn anti_ringing_keeps_alternating_columns_at_their_mean() {
        let mut img = Rgba32F::new(16, 16, [0.0; 4]);
        for y in 0..16 {
            for x in 0..16 {
                let even = x % 2 == 0;
                let v = if even { 0.25 } else { 0.75 };
                *img.at_mut(x, y) = [v, v, v, if even { 0.0 } else { 1.0 }];
            }
        }
        let w = work(img, Domain::LinearLight, false);
        for f in [MipFilter::Mitchell, MipFilter::Kaiser] {
            let mut p = kaiser_diffuse(false);
            (p.mips.filter, p.mips.edge) = (f, MipEdge::Wrap);
            let c = build_chain(&w, &p);
            assert_eq!((c[1].width, c[1].height), (8, 8));
            for px in &c[1].px {
                assert!(px.iter().all(|&v| (v - 0.5).abs() < 1e-6), "{f:?}: {px:?}");
            }
        }
    }

    #[test]
    fn a_constant_footprint_keeps_its_value_exactly() {
        let w = work(step_image(), Domain::LinearLight, false);
        let c = build_chain(&w, &kaiser_diffuse(false));
        let b = crate::mip_metrics::footprint_bounds(&c[0], (c[1].width, c[1].height));
        let mut flat = 0;
        for (i, px) in c[1].px.iter().enumerate() {
            if b.min[i][0] == b.max[i][0] && b.max[i][0] == f64::from(0.2f32) {
                flat += 1;
                assert_eq!(&px[..3], &[0.2, 0.8, 0.5], "texel {i}");
            }
        }
        assert!(flat > 0, "no all-0.2 footprint at level 1");
    }

    /// Passes at RED (the default and the gate): the old key changes no box or tent chain.
    #[test]
    fn the_old_key_changes_no_box_or_tent_chain() {
        assert!(!profile(Subtype::Diffuse).mips.anti_ringing);
        let w = work(rnd_image(16, 16, 13), Domain::LinearLight, false);
        for f in [MipFilter::Box, MipFilter::Tent] {
            let mut off = profile(Subtype::Diffuse);
            off.alpha.policy = AlphaPolicy::Remove;
            off.mips.filter = f;
            let mut on = off.clone();
            on.mips.anti_ringing = true;
            let (a, b) = (build_chain(&w, &off), build_chain(&w, &on));
            assert_eq!(a.len(), b.len());
            for (la, lb) in a.iter().zip(&b) {
                let same = la
                    .px
                    .iter()
                    .zip(&lb.px)
                    .all(|(x, y)| x.iter().zip(y).all(|(u, v)| u.to_bits() == v.to_bits()));
                assert!(same, "{f:?}");
            }
        }
    }

    /// Beyond the brief's list, the chain's twin of `resize::tests::the_domain_clamp_runs_after_the_footprint_clamp`.
    /// Passes at RED (`clamp_rgb` alone already gives 1.0); catches a reversed clamp order in the chain, where the
    /// footprint clamp of an all-2.0 mip 0 would put 2.0 back after the domain clamp.
    #[test]
    fn the_chain_domain_clamp_runs_after_the_footprint_clamp() {
        let w = work(
            Rgba32F::new(16, 8, [2.0, 2.0, 2.0, 1.0]),
            Domain::LinearLight,
            false,
        );
        let c = build_chain(&w, &kaiser_diffuse(false));
        assert!(c.len() > 2);
        for (k, level) in c.iter().enumerate().skip(1) {
            for px in &level.px {
                assert_eq!(&px[..3], &[1.0, 1.0, 1.0], "level {k}: {px:?}");
            }
        }
    }

    #[test]
    fn footprint_bounds_agree_with_the_harness_on_odd_sizes() {
        let img = rnd_image(13, 7, 21);
        let tall = rnd_image(64, 65, 22);
        for (img, to) in [
            (&img, (6, 3)),
            (&img, (3, 1)),
            (&img, (1, 1)),
            (&tall, (64, 64)),
        ] {
            let (lo, hi) = footprint_bounds(img, to, false);
            let b = crate::mip_metrics::footprint_bounds(img, to);
            assert_eq!(
                (lo.width, lo.height, hi.width, hi.height),
                (to.0, to.1, to.0, to.1)
            );
            for (i, (l, h)) in lo.px.iter().zip(&hi.px).enumerate() {
                for c in 0..3 {
                    assert!(
                        (f64::from(l[c]) - b.min[i][c]).abs() <= 1e-7,
                        "{to:?} texel {i}"
                    );
                    assert!(
                        (f64::from(h[c]) - b.max[i][c]).abs() <= 1e-7,
                        "{to:?} texel {i}"
                    );
                }
                assert_eq!((l[3], h[3]), (0.0, 0.0), "{to:?} texel {i}");
            }
        }
    }

    #[test]
    fn the_halo_guard_sees_the_ringing_and_reads_zero_once_clamped() {
        let w = work(step_image(), Domain::LinearLight, false);
        let c = build_chain(&w, &kaiser_diffuse(false));
        let halo = |l1: &Rgba32F| {
            let (lw, lh) = (l1.width, l1.height);
            let b = crate::mip_metrics::footprint_bounds(&c[0], (lw, lh));
            let level: Vec<[f64; 3]> = l1
                .px
                .iter()
                .map(|q| [0, 1, 2].map(|i| f64::from(q[i])))
                .collect();
            crate::mip_metrics::halo(&level, &b, lw, lh, 0.1, 3)
        };
        let p = kaiser_diffuse(false);
        let (ex, ey) = resolve_edges(&c[0], &p);
        let raw = crate::filter::resample_rgb_xy(
            &c[0],
            (c[1].width, c[1].height),
            MipFilter::Kaiser,
            p.mips.kaiser_width,
            ex,
            ey,
        );
        let (ring, n) = halo(&raw);
        assert!(ring > 1e-4 && n > 0, "raw halo {ring} over {n}");
        let (clamped, n) = halo(&c[1]);
        assert!(
            clamped.abs() <= 1e-6 && n > 0,
            "chain halo {clamped} over {n}"
        );
    }

    #[test]
    fn thin_lines_are_exact_for_box_and_tent() {
        // B8 "Thin lines: box and tent are exact either way": a 1-texel line every 4 columns of a 16x16 image;
        // level 2 (4x4) is 0.25 everywhere for box and for tent (wrap).
        let mut img = Rgba32F::new(16, 16, [0.0, 0.0, 0.0, 1.0]);
        for y in 0..16 {
            for x in (0..16).step_by(4) {
                img.at_mut(x, y)[0] = 1.0;
            }
        }
        for f in [MipFilter::Box, MipFilter::Tent] {
            let mut p = profile(Subtype::Diffuse);
            p.alpha.policy = AlphaPolicy::Remove;
            p.mips.filter = f;
            let w = work(img.clone(), Domain::LinearLight, false);
            assert_eq!(effective_filter(&w, &p), f);
            let c = build_chain(&w, &p);
            assert_eq!((c[2].width, c[2].height), (4, 4));
            assert!(
                c[2].px.iter().all(|q| close(q[0], 0.25)),
                "{f:?}: {:?}",
                c[2].px
            );
        }
    }

    /// A `w`x`h` opaque image with RGB `rgb(x, y)`.
    fn image_of(w: u32, h: u32, rgb: impl Fn(u32, u32) -> [f32; 3]) -> Rgba32F {
        let mut img = Rgba32F::new(w, h, [0.0, 0.0, 0.0, 1.0]);
        for y in 0..h {
            for x in 0..w {
                img.at_mut(x, y)[..3].copy_from_slice(&rgb(x, y));
            }
        }
        img
    }

    /// 64x64, every channel `x/64` (exact in f32), rows equal: the left and right edges do not continue each other.
    fn atlas() -> Rgba32F {
        image_of(64, 64, |x, _| [x as f32 / 64.0; 3])
    }

    fn auto_edge(st: Subtype) -> Profile {
        let mut p = profile(st);
        p.mips.edge = MipEdge::Auto;
        p
    }

    /// `0.5 + a * sin(2 pi * cycles * i / n)` as f32.
    fn wave(a: f64, cycles: f64, i: u32, n: u32) -> f32 {
        (0.5 + a * (2.0 * std::f64::consts::PI * cycles * f64::from(i) / f64::from(n)).sin()) as f32
    }

    #[test]
    fn a_tiling_texture_has_a_seam_ratio_near_one() {
        let img = image_of(64, 64, |x, _| [wave(0.4, 3.0, x, 64); 3]);
        let r = seam_ratio(&img, true);
        assert!((0.9..=1.1).contains(&r), "{r}");
        assert_eq!(
            resolve_edges(&img, &auto_edge(Subtype::Diffuse)),
            (AxisEdge::Wrap, AxisEdge::Wrap)
        );
    }

    #[test]
    fn an_atlas_edge_clamps_its_axis_only() {
        let img = atlas();
        // d_seam = 63/64 and d_in = 1/64 on every row and channel, all exact.
        assert_eq!(seam_ratio(&img, true), 63.0);
        assert_eq!(seam_ratio(&img, false), 0.0);
        assert_eq!(
            resolve_edges(&img, &auto_edge(Subtype::Diffuse)),
            (AxisEdge::Clamp, AxisEdge::Wrap)
        );
    }

    /// Four texels [0, 1/8, 7/8, 1/2]: d_seam = 1/2, the inner differences are 1/8 and 3/8, so d_in = 1/4 and the ratio
    /// is exactly 2, which wraps (the cut is inclusive). Either inner difference alone gives 4 or 4/3.
    #[test]
    fn a_seam_ratio_of_exactly_two_wraps_on_the_mean_of_both_inner_differences() {
        let row = [0.0f32, 0.125, 0.875, 0.5];
        let img = image_of(4, 4, |x, _| [row[x as usize]; 3]);
        assert_eq!(seam_ratio(&img, true), 2.0);
        assert_eq!(
            resolve_edges(&img, &auto_edge(Subtype::Diffuse)),
            (AxisEdge::Wrap, AxisEdge::Wrap)
        );
    }

    #[test]
    fn landscape_diffuse_always_wraps() {
        assert_eq!(
            resolve_edges(&atlas(), &auto_edge(Subtype::LandscapeDiffuse)),
            (AxisEdge::Wrap, AxisEdge::Wrap)
        );
    }

    /// The 3-wide case is a pin: on 3 texels d_seam is at most twice d_in, so the ratio alone already wraps; the
    /// 1-wide one has no inner neighbour to read. Both have a `y/64` ramp down, so the long axis clamps (a length
    /// check on the wrong axis would wrap it).
    #[test]
    fn narrow_flat_and_flat_inside_axes() {
        let p = auto_edge(Subtype::Diffuse);
        for w in [3, 1] {
            let img = image_of(w, 64, |_, y| [y as f32 / 64.0; 3]);
            assert_eq!(
                resolve_edges(&img, &p),
                (AxisEdge::Wrap, AxisEdge::Clamp),
                "{w}x64"
            );
        }
        // A constant image: d_seam = d_in = 0 reads as ratio 0, not NaN.
        let flat = Rgba32F::new(8, 8, [0.25, 0.5, 0.75, 1.0]);
        assert_eq!(seam_ratio(&flat, true), 0.0);
        assert_eq!(resolve_edges(&flat, &p), (AxisEdge::Wrap, AxisEdge::Wrap));
        // Columns 0 to 3 at 0, 4 to 7 at 1: flat inside each edge, a jump across the seam.
        let step = image_of(8, 8, |x, _| [if x < 4 { 0.0 } else { 1.0 }; 3]);
        assert_eq!(seam_ratio(&step, true), f64::INFINITY);
        assert_eq!(resolve_edges(&step, &p).0, AxisEdge::Clamp);
    }

    /// Pin (passes at RED): an explicit edge is used as set, against what the seam would pick.
    #[test]
    fn explicit_edges_resolve_to_themselves() {
        let tiling = image_of(64, 64, |x, y| {
            [wave(0.4, 3.0, x, 64), wave(0.3, 2.0, y, 64), 0.5]
        });
        for (img, edge, want) in [
            (atlas(), MipEdge::Wrap, AxisEdge::Wrap),
            (tiling, MipEdge::Clamp, AxisEdge::Clamp),
        ] {
            let mut p = profile(Subtype::Diffuse);
            p.mips.edge = edge;
            assert_eq!(resolve_edges(&img, &p), (want, want));
        }
    }

    /// Guard (Note NR6a): every `mips.edge` resolves to a wrap or clamp per axis. The type has no `auto`, so this
    /// passes before and after the change; it pins the explicit values and the ratio's picks.
    #[test]
    fn resolve_edges_never_returns_auto() {
        let tiling = image_of(64, 64, |x, y| {
            [wave(0.4, 3.0, x, 64), wave(0.4, 3.0, y, 64), 0.5]
        });
        let (w, c) = (AxisEdge::Wrap, AxisEdge::Clamp);
        for (img, ratio_pick) in [(tiling, (w, w)), (atlas(), (c, w))] {
            for (edge, want) in [
                (MipEdge::Wrap, (w, w)),
                (MipEdge::Clamp, (c, c)),
                (MipEdge::Auto, ratio_pick),
            ] {
                let mut p = profile(Subtype::Diffuse);
                p.mips.edge = edge;
                assert_eq!(resolve_edges(&img, &p), want, "{edge:?}");
            }
        }
    }

    fn with_evidence(mut p: Profile, u: Option<bool>, v: Option<bool>) -> Profile {
        p.edge_evidence = Some(crate::edge_evidence::EdgeEvidence {
            u_wrap: u,
            v_wrap: v,
        });
        p
    }

    fn step_8x8() -> Rgba32F {
        image_of(8, 8, |x, _| [if x < 4 { 0.0 } else { 1.0 }; 3])
    }

    /// Note NR9: a flat image says wrap on both axes; the meshes clamp U, so U clamps and V (undecided) keeps the ratio.
    #[test]
    fn a_mesh_clamp_mode_beats_the_ratio_per_axis() {
        let flat = Rgba32F::new(8, 8, [0.25, 0.5, 0.75, 1.0]);
        let p = with_evidence(auto_edge(Subtype::Diffuse), Some(false), None);
        assert_eq!(resolve_edges(&flat, &p), (AxisEdge::Clamp, AxisEdge::Wrap));
    }

    /// The step image's ratio clamps U; the meshes wrap U and clamp V, so both axes follow the meshes.
    #[test]
    fn a_mesh_wrap_mode_beats_a_clamping_ratio() {
        let p = with_evidence(auto_edge(Subtype::Diffuse), Some(true), Some(false));
        assert_eq!(
            resolve_edges(&step_8x8(), &p),
            (AxisEdge::Wrap, AxisEdge::Clamp)
        );
    }

    /// Guards: an undecided or absent hint is the ratio's; an explicit edge and `landscape_diffuse` ignore the meshes,
    /// and an undecided narrow axis wraps.
    #[test]
    fn the_mesh_hint_leaves_the_ratio_explicit_edges_and_landscape_alone() {
        let (w, c) = (AxisEdge::Wrap, AxisEdge::Clamp);
        let flat = Rgba32F::new(8, 8, [0.25, 0.5, 0.75, 1.0]);
        for (img, ratio_pick) in [(flat, (w, w)), (step_8x8(), (c, w))] {
            let auto = auto_edge(Subtype::Diffuse);
            assert_eq!(resolve_edges(&img, &auto), ratio_pick);
            let none = with_evidence(auto.clone(), None, None);
            assert_eq!(resolve_edges(&img, &none), ratio_pick);
            for (edge, want) in [(MipEdge::Wrap, (w, w)), (MipEdge::Clamp, (c, c))] {
                let mut p = with_evidence(auto.clone(), Some(false), Some(true));
                p.mips.edge = edge;
                assert_eq!(resolve_edges(&img, &p), want, "{edge:?}");
            }
        }
        let land = with_evidence(
            auto_edge(Subtype::LandscapeDiffuse),
            Some(false),
            Some(false),
        );
        assert_eq!(resolve_edges(&atlas(), &land), (w, w));
        let narrow = image_of(3, 64, |_, y| [y as f32 / 64.0; 3]);
        let p = with_evidence(auto_edge(Subtype::Diffuse), None, Some(false));
        assert_eq!(resolve_edges(&narrow, &p), (w, c));
    }

    /// Note NR9: a clamp hint resolves as the explicit `clamp` it is recorded as, at any size, so the GUI's bytes before
    /// the record equal its bytes and the CLI's after it.
    #[test]
    fn a_clamp_hint_on_a_narrow_axis_gives_the_bytes_of_explicit_clamp() {
        // A centre impulse on a 3-texel axis, constant down the rows, so only the narrow axis can tell the edges apart.
        let img = image_of(3, 32, |x, _| [if x == 1 { 1.0 } else { 0.0 }, 0.25, 0.5]);
        let mut auto = auto_edge(Subtype::Diffuse);
        auto.mips.filter = MipFilter::Mitchell;
        let hinted = with_evidence(auto.clone(), Some(false), Some(false));
        let with_edge = |edge| {
            let mut p = auto.clone();
            p.mips.edge = edge;
            p
        };
        let (explicit, wrap) = (with_edge(MipEdge::Clamp), with_edge(MipEdge::Wrap));
        let chain = |p: &Profile| build_chain(&work(img.clone(), Domain::LinearLight, false), p);
        let (a, b, w) = (chain(&hinted), chain(&explicit), chain(&wrap));
        assert_eq!(a.len(), b.len());
        assert!(a.iter().zip(&b).all(|(x, y)| x.px == y.px));
        // Control: the fixture tells the two edges apart, so the equality above is not a tie.
        assert!(b.iter().zip(&w).any(|(x, y)| x.px != y.px));
        assert_eq!(resolve_edges(&img, &hinted), resolve_edges(&img, &explicit));
    }

    /// R = x/64 makes x an atlas (G and B do not vary across, so its ratio stays 63); G tiles down.
    fn atlas_across_tiling_down() -> Rgba32F {
        image_of(64, 64, |x, y| {
            [x as f32 / 64.0, wave(0.25, 1.0, y, 64), 0.5]
        })
    }

    #[test]
    fn kaiser_auto_uses_the_resolved_edge_per_axis() {
        let w = work(atlas_across_tiling_down(), Domain::LinearLight, false);
        let mut p = auto_edge(Subtype::Diffuse);
        p.alpha.policy = AlphaPolicy::Remove;
        p.mips.filter = MipFilter::Kaiser;
        assert_eq!(effective_filter(&w, &p), MipFilter::Kaiser);
        let c = build_chain(&w, &p);
        let base = &c[0];
        assert_eq!(resolve_edges(base, &p), (AxisEdge::Clamp, AxisEdge::Wrap));
        let mut bx = p.clone();
        bx.mips.filter = MipFilter::Box;
        let boxed = build_chain(&w, &bx);
        assert!(c.len() > 2 && c.len() == boxed.len());
        let clamped = |(ex, ey): (AxisEdge, AxisEdge), size: (u32, u32)| {
            let raw = crate::filter::resample_rgb_xy(
                base,
                size,
                MipFilter::Kaiser,
                p.mips.kaiser_width,
                ex,
                ey,
            );
            let mut img = footprint_clamped(base, raw);
            for px in &mut img.px {
                clamp_rgb(px, Domain::LinearLight);
            }
            img
        };
        for (k, level) in c.iter().enumerate().skip(1) {
            let want = clamped(
                (AxisEdge::Clamp, AxisEdge::Wrap),
                (level.width, level.height),
            );
            for ((got, d), b) in level.px.iter().zip(&want.px).zip(&boxed[k].px) {
                let same = (0..3).all(|ch| got[ch].to_bits() == d[ch].to_bits());
                assert!(same, "level {k}: {got:?} vs {d:?}");
                // Preprocessing set alpha to 1; the resampler's lane four is 0 and is never copied.
                assert_eq!(got[3].to_bits(), b[3].to_bits(), "level {k}");
            }
        }
        // The fixture tells the axes apart at level 1: clamping down changes G on a top or bottom row, and wrapping
        // across changes R on a left or right column.
        let (lw, lh) = (c[1].width, c[1].height);
        let rows = |img: &Rgba32F| -> Vec<f32> {
            (0..lw)
                .flat_map(|x| [img.at(x, 0)[1], img.at(x, lh - 1)[1]])
                .collect()
        };
        let cols = |img: &Rgba32F| -> Vec<f32> {
            (0..lh)
                .flat_map(|y| [img.at(0, y)[0], img.at(lw - 1, y)[0]])
                .collect()
        };
        assert_ne!(
            rows(&clamped((AxisEdge::Clamp, AxisEdge::Clamp), (lw, lh))),
            rows(&c[1])
        );
        assert_ne!(
            cols(&clamped((AxisEdge::Wrap, AxisEdge::Wrap), (lw, lh))),
            cols(&c[1])
        );
    }
}
