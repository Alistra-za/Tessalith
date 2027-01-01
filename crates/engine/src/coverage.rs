//! Coverage-preserving alpha mips (spec §5.5).
//!
//! Rebuilds the idea of AlphaBloom's "Auto Coverage" (tkRiverGamer) and Ignacio Castaño's
//! coverage-preserving mipmap method; see `docs/CREDITS.md`. No code is copied.
//!
//! With the sampled target, the bounded search in [sampled] compares bilinear pass shares after the fit (Note XD).
//! For the default texel target, level 0 defines the target: the fraction `p` of texels whose 8-bit alpha code passes the
//! alpha test. Each lower level is remapped so that exactly `round(p · n)` of its texels pass.
//! A resized texture takes `p` from its source instead and fits level 0 too ([`preserve_coverage_to`], Note HR6).
//! The counter ([`coverage_fraction`]) and the solver
//! ([`preserve_coverage`]) share [`passes`] and the engine's [`code8`] rounding, so they
//! cannot disagree.
//!
//! - **Boundary.** Remapped passing texels land on the smallest float whose code is
//!   [`EDGE_MARGIN_CODES`] above the first passing code, and remapped failing texels at or below
//!   the largest float that many codes under the last failing code (found by search, not code
//!   centres), so BC7's one- or two-code error does not flip them (mipcheck round 2, B6). This
//!   holds for the texels the Bayer split lets through or holds back too, and levels that need
//!   no remap get the same clearance.
//! - **Ties, dithered (owner 2026-10-11, DECISIONS R13).** On thin strands every texel touching
//!   a strand has the same alpha, so whole tied groups cannot reach the target (mipcheck round
//!   2, B1: up to 32x over). Each level instead passes exactly `k = round(p · n)` texels: those
//!   above the k-th largest alpha `v`, plus as many texels tied at `v` as are still needed,
//!   chosen in 8x8 Bayer order of their position. That is deterministic, with no RNG, and spreads
//!   the passing texels along the strand, so foliage and grass keep their coverage at the low
//!   mips players mostly see. Zero alpha is never raised.
//! - **Remap shape (deviation from Castaño).** Castaño scales alpha uniformly by `T/a`, which
//!   halves opaque interiors and breaks `cutout_blend`. Here passing texels map monotonically
//!   onto `[T_pass, 1]` (1.0 stays 1.0) and failing ones onto `[0, T_fail]`, each side keeping
//!   the order of its alphas; only the tied boundary group is split (controller ruling, owner
//!   check; spec §5.5 note).
//! - **Tent ranking (opt-in, Note LX6).** With `mips.coverage_rank = tent` ([`fit_coverage`]) `k` and the remap are
//!   unchanged, but the texels let through are the opaque ones first (Bayer order), then the partly transparent ones
//!   by a tent resample of mip 0's alpha ([`preserve_coverage_ranked`]), and a level already on target is refitted.
//! - **`k = 0`.** A level whose target rounds to zero keeps its box alpha, except that texels
//!   within two codes of the threshold are pushed clear of it (spec §5.5, R13). Its "within
//!   one texel" result relies on the level being a box-filtered descendant of level 0: a box
//!   average passes only if its footprint holds a passing base texel, so ordinary content
//!   stays near `p · n`. It is not a hard bound: failing alpha just under the threshold around
//!   sparse passing texels can lift several footprints at once.
//! - **Task 37 (wiring).** For `cutout_blend` this rewrites the only alpha channel in place:
//!   the blended edge is the remapped alpha, not the box average.
mod sampled;
use crate::analyse::code8;
use crate::config::{AlphaCompare, CoverageRank, Profile};
use crate::filter::resample_alpha;
use crate::image::Rgba32F;
pub(crate) use sampled::{decoded_edges, decoded_fraction, reference, Edges};

/// Does the 8-bit alpha `code` pass an alpha test with `threshold` under `compare`?
pub fn passes(code: u8, threshold: u8, compare: AlphaCompare) -> bool {
    match compare {
        AlphaCompare::Gt => code > threshold,
        AlphaCompare::Ge => code >= threshold,
    }
}

/// Fraction of `alpha` values (in `[0, 1]`) whose rounded 8-bit code passes the test.
/// An empty iterator yields 0.
pub fn coverage_fraction(
    alpha: impl Iterator<Item = f32>,
    threshold: u8,
    compare: AlphaCompare,
) -> f64 {
    let (mut n, mut pass) = (0u64, 0u64);
    for a in alpha {
        n += 1;
        pass += u64::from(passes(code8(a), threshold, compare));
    }
    if n == 0 {
        0.0
    } else {
        pass as f64 / n as f64
    }
}

/// mipcheck round 2, B6: BC7 moves alpha by a code or two, so a remapped texel left exactly on the first passing
/// code can fall below the threshold after encoding (Fence007A at 16^2: 94 -> 78 passing texels). Remapped texels
/// are placed this many codes clear of the threshold on each side (DECISIONS R13).
pub const EDGE_MARGIN_CODES: u8 = 2;

/// The smallest `x` in `[0, 1]` whose 8-bit code is at least `code`. `code8` is monotone and non-negative f32 bit
/// patterns order like their values, so a binary search over the bits finds the exact boundary.
fn first_float_with_code(code: u8) -> f32 {
    if code == 0 {
        return 0.0;
    }
    let ok = |bits: u32| code8(f32::from_bits(bits)) >= code;
    // Invariant: `lo` fails, `hi` passes (every code is reached by 1.0).
    let (mut lo, mut hi) = (0u32, 1.0f32.to_bits());
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if ok(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    f32::from_bits(hi)
}

/// The first 8-bit code that passes, or `None` when none does (`gt 255`).
fn first_passing_code(threshold: u8, compare: AlphaCompare) -> Option<u8> {
    (0..=255u8).find(|&c| passes(c, threshold, compare))
}

/// Alpha as the solver sees it: clamped to `[0, 1]`, with NaN, negatives and values below
/// `f32::MIN_POSITIVE` treated as 0 (they all have code 0, and dividing by them is unsafe).
fn unit_alpha(x: f32) -> f32 {
    if x >= f32::MIN_POSITIVE {
        x.min(1.0)
    } else {
        0.0
    }
}

/// Rank of texel (x, y) in the 8x8 ordered-dither (Bayer) matrix, 0..64: the order in which texels tied at the
/// coverage boundary are let through (owner 2026-10-11, DECISIONS R13). The bit-reversed interleave of `x ^ y` and
/// `y`; deterministic, no RNG.
fn bayer8(x: u32, y: u32) -> u32 {
    let (a, b) = ((x ^ y) & 7, y & 7);
    ((a & 1) << 5)
        | ((b & 1) << 4)
        | ((a & 2) << 2)
        | ((b & 2) << 1)
        | ((a & 4) >> 1)
        | ((b & 4) >> 2)
}

/// Which texels pass so that exactly `k` do: every texel above the k-th largest alpha `v`, plus as many texels tied
/// at `v` as are still needed, in hierarchical Bayer order of their position (ties by index). Zero alpha is never raised, so with
/// fewer than `k` positive texels every positive one passes; `None` when none is positive. `w` is the level's alpha
/// as [`unit_alpha`] reads it, row-major with `width` texels per row.
fn exact_pass_set(w: &[f32], width: u32, k: usize) -> Option<Vec<bool>> {
    let positive = w.iter().filter(|&&a| a > 0.0).count();
    let k = k.min(positive);
    if k == 0 {
        return None;
    }
    let mut scratch = w.to_vec();
    let (_, &mut v, _) = scratch.select_nth_unstable_by(k - 1, |x, y| y.total_cmp(x));
    let mut pass: Vec<bool> = w.iter().map(|&a| a > v).collect();
    let above = pass.iter().filter(|&&p| p).count();
    let mut tied: Vec<usize> = (0..w.len()).filter(|&i| w[i] == v).collect();
    tied.sort_by_cached_key(|&i| bayer_key(i, width));
    for &i in tied.iter().take(k - above) {
        pass[i] = true;
    }
    Some(pass)
}

/// The order in which tied texels are let through: hierarchical Bayer, the 8x8 rank first, then the rank of the 8x8
/// block, then of the 64x64 block, so a partial rank class is spread over the whole level (on a grid-aligned tied set
/// the fine rank alone has only 8 values and the index tie-break would fill it top rows first); then the index.
fn bayer_key(i: usize, width: u32) -> (u32, u32, u32, usize) {
    let (x, y) = (i as u32 % width, i as u32 / width);
    (
        bayer8(x, y),
        bayer8(x >> 3, y >> 3),
        bayer8(x >> 6, y >> 6),
        i,
    )
}

/// The indices of the texels with `b > 0`. The vector is reserved at `b.len()` slots up front, so it never relocates
/// while it fills and stays inside the one `usize` a texel that `api::rank_bytes` charges.
fn eligible_indices(b: &[f32]) -> Vec<usize> {
    let mut eligible = Vec::with_capacity(b.len());
    eligible.extend((0..b.len()).filter(|&i| b[i] > 0.0));
    eligible
}

fn rank_order(b: &[f32], r: &[f32], width: u32, i: usize, j: usize) -> std::cmp::Ordering {
    let (oi, oj) = (b[i] >= 1.0, b[j] >= 1.0);
    oj.cmp(&oi)
        .then_with(|| {
            if oi {
                std::cmp::Ordering::Equal
            } else {
                r[j].total_cmp(&r[i])
            }
        })
        .then_with(|| bayer_key(i, width).cmp(&bayer_key(j, width)))
}

/// Which texels pass under a rank alpha (Note LX6). The eligible texels have `b > 0` (zero is never raised). Opaque
/// ones (`b >= 1`) come first, in [`bayer_key`] order (their rank is not read, so opaque stays opaque while there are
/// `k` places); then the partly transparent ones by `r` descending, then [`bayer_key`]. The first `min(k, eligible)`
/// pass; `None` when none is eligible. `b` is the level's alpha as [`unit_alpha`] reads it and `r` its rank, both
/// row-major with `width` texels per row. Cost: one index a texel and a selection (linear), once per fitted level.
fn exact_pass_set_ranked(b: &[f32], r: &[f32], width: u32, k: usize) -> Option<Vec<bool>> {
    let mut eligible = eligible_indices(b);
    let k = k.min(eligible.len());
    if k == 0 {
        return None;
    }
    // A strict total order (the key ends in the index), so the k selected are the same however the selection runs.
    eligible.select_nth_unstable_by(k - 1, |&i, &j| rank_order(b, r, width, i, j));
    let mut pass = vec![false; b.len()];
    for &i in &eligible[..k] {
        pass[i] = true;
    }
    Some(pass)
}

/// Rewrite alpha so exactly the texels in `pass` pass. Passing texels map monotonically onto `[t_pass, 1]` (the
/// smallest goes to `t_pass`, 1.0 stays 1.0); failing ones onto `[0, t_fail]` (the largest goes to `t_fail`). Each
/// side keeps the order of its alphas.
fn remap(level: &mut Rgba32F, w: &[f32], pass: &[bool], t_pass: f32, t_fail: f32) {
    let lo_pass = w
        .iter()
        .zip(pass)
        .filter(|(_, p)| **p)
        .map(|(a, _)| *a)
        .fold(1.0f32, f32::min);
    let hi_fail = w
        .iter()
        .zip(pass)
        .filter(|(_, p)| !**p)
        .map(|(a, _)| *a)
        .fold(0.0f32, f32::max);
    for (q, (&a, &p)) in level.px.iter_mut().zip(w.iter().zip(pass)) {
        q[3] = remapped(a, p, lo_pass, hi_fail, t_pass, t_fail);
    }
}

fn remapped(a: f32, p: bool, lo_pass: f32, hi_fail: f32, t_pass: f32, t_fail: f32) -> f32 {
    if p {
        if a >= 1.0 {
            1.0
        } else {
            // a >= lo_pass and a < 1, so lo_pass < 1; the result is >= t_pass, and a = lo_pass gives t_pass.
            (t_pass + (a - lo_pass) * ((1.0 - t_pass) / (1.0 - lo_pass))).min(1.0)
        }
    } else if a <= 0.0 {
        0.0 // zero alpha stays zero (invisible texels are never lifted toward the threshold)
    } else if a >= hi_fail {
        t_fail // the largest failing alpha (an unchosen tied texel included) lands exactly on t_fail
    } else {
        // 0 < a < hi_fail here; capped so f32 rounding cannot lift it past t_fail.
        (a * (t_fail / hi_fail)).min(t_fail)
    }
}

/// Push every texel within the margin of the threshold to the edge of the margin on its own side: passing alpha
/// below `t_pass` rises to it, failing alpha above `t_fail` drops to it. Pass counts do not change; alpha already
/// clear of the threshold (and zero) is untouched.
fn clear_of_threshold(
    level: &mut Rgba32F,
    t_pass: f32,
    t_fail: f32,
    threshold: u8,
    compare: AlphaCompare,
) {
    for q in &mut level.px {
        if passes(code8(q[3]), threshold, compare) {
            q[3] = q[3].max(t_pass);
        } else if q[3] > t_fail {
            q[3] = t_fail;
        }
    }
}

/// Rewrite the alpha of every level `>= 1` so it passes exactly `k = round(p · n)` texels, `p` the pass fraction of
/// level 0 (the reference, left untouched): the texels above the k-th largest alpha, plus texels tied with it in
/// Bayer order of position (owner 2026-10-11, DECISIONS R13). Passing texels are remapped onto `[T_pass, 1]` and
/// failing ones onto `[0, T_fail]`, `T_pass` and `T_fail` [`EDGE_MARGIN_CODES`] codes clear of the threshold (mipcheck
/// B6). A level is not remapped when `k = 0`, when it already passes `k`, or when it has no positive alpha; zero alpha
/// is never raised, so a level with fewer than `k` positive texels passes all of them. A `k = 0` or on-target level
/// keeps its alpha except that texels inside the margin are pushed clear on their own side.
pub fn preserve_coverage(chain: &mut [Rgba32F], threshold: u8, compare: AlphaCompare) {
    let Some((base, rest)) = chain.split_first_mut() else {
        return;
    };
    let p = coverage_fraction(base.px.iter().map(|q| q[3]), threshold, compare);
    fit_levels(rest, p, threshold, compare, None);
}

/// [`preserve_coverage`] against a given pass fraction `p`: every level, level 0 included, is fitted to
/// `k = round(p · n)`. A resized texture's reference is its source's coverage (Note HR6).
pub fn preserve_coverage_to(chain: &mut [Rgba32F], p: f64, threshold: u8, compare: AlphaCompare) {
    fit_levels(chain, p, threshold, compare, None);
}

/// The coverage fit under `mips.coverage_rank = tent` (Note LX6). `target` `None`: level 0 is the reference and is left
/// alone, as [`preserve_coverage`]; `Some(p)`: every level is fitted to `p`, as [`preserve_coverage_to`]. `rank[i]` is
/// level i's rank alpha (row-major, one value a texel); `rank[0]` is unused, level 0 ranks by its own alpha. `k` and
/// the remap are [`preserve_coverage`]'s; the pass set is [`exact_pass_set_ranked`]'s, and a level already on target
/// is fitted too (the rank may place its `k` texels elsewhere).
pub fn preserve_coverage_ranked(
    chain: &mut [Rgba32F],
    target: Option<f64>,
    threshold: u8,
    compare: AlphaCompare,
    rank: &[Vec<f32>],
) {
    debug_assert_eq!(rank.len(), chain.len(), "one rank per level");
    match target {
        None => {
            let Some((base, rest)) = chain.split_first_mut() else {
                return;
            };
            let p = coverage_fraction(base.px.iter().map(|q| q[3]), threshold, compare);
            fit_levels(rest, p, threshold, compare, Some((1, rank)));
        }
        Some(p) => fit_levels(chain, p, threshold, compare, Some((0, rank))),
    }
}

/// Returns the reference share for validation, in the same units as the fit.
/// The coverage fit of a finished chain for profile `p` (both production callers, `pipeline::apply_coverage` and
/// `grass::build`, check `alpha_present && p.coverage_enabled()` first). `target` as [`preserve_coverage_ranked`]. With
/// `mips.coverage_rank = tent` each level >= 1 gets a rank alpha, a tent resample of mip 0's alpha before the fit with
/// mip 0's resolved edges (Note LX6); with `box` this is [`preserve_coverage`] or [`preserve_coverage_to`]. Cost
/// under tent with the texel target: one single-channel resample from mip 0 and one ranked selection per level; `api::job_bytes` charges
/// what they hold.
pub(crate) fn fit_coverage(chain: &mut [Rgba32F], p: &Profile, target: Option<f64>) -> Option<f64> {
    if p.mips.coverage_target == crate::config::CoverageTarget::Sampled {
        return sampled::fit(chain, p, target);
    }
    let (threshold, compare) = (p.alpha.threshold, p.alpha.compare);
    if p.mips.coverage_rank == CoverageRank::Box {
        match target {
            None => preserve_coverage(chain, threshold, compare),
            Some(src) => preserve_coverage_to(chain, src, threshold, compare),
        }
        return target.or_else(|| chain.first().map(|l| reference(l, p)));
    }
    let rank: Vec<Vec<f32>> = match chain.split_first() {
        Some((base, rest)) if !rest.is_empty() => {
            let (ex, ey) = crate::mips::resolve_edges(base, p);
            std::iter::once(Vec::new())
                .chain(
                    rest.iter()
                        .map(|l| resample_alpha(base, (l.width, l.height), ex, ey)),
                )
                .collect()
        }
        _ => vec![Vec::new(); chain.len()],
    };
    preserve_coverage_ranked(chain, target, threshold, compare, &rank);
    target.or_else(|| chain.first().map(|l| reference(l, p)))
}

/// Fit each of `levels` to pass `k = round(p · n)` texels, by the rules of [`preserve_coverage`]. With `ranked`
/// (`first`, the chain index of `levels[0]`, and every level's rank) the pass set is [`exact_pass_set_ranked`]'s and
/// no level is skipped as already on target (Note LX6).
fn fit_levels(
    levels: &mut [Rgba32F],
    p: f64,
    threshold: u8,
    compare: AlphaCompare,
    ranked: Option<(usize, &[Vec<f32>])>,
) {
    // No passing code (`gt 255`): p = 0. Every code passes (`ge 0`): every level is full.
    let Some(c) = first_passing_code(threshold, compare) else {
        return;
    };
    if c == 0 {
        return;
    }
    // Remapped texels that pass land on code `c + margin` or above, those that fail on `c - 1 - margin` or below
    // (each clamped to the code range), so BC7 error cannot flip them (mipcheck B6).
    let t_pass = first_float_with_code(c.saturating_add(EDGE_MARGIN_CODES));
    let t_fail = first_float_with_code(c.saturating_sub(EDGE_MARGIN_CODES).max(1)).next_down();
    let pass_count = |l: &Rgba32F| {
        l.px.iter()
            .filter(|q| passes(code8(q[3]), threshold, compare))
            .count()
    };
    for (i, level) in levels.iter_mut().enumerate() {
        let n = level.px.len();
        let k = ((p * n as f64).round() as usize).min(n);
        // "No texel passes" is the target: the box alpha is left alone (spec §5.5). So is a level already on target,
        // unless it is ranked. Those levels keep their box alpha, but texels inside the margin are pushed clear on their
        // own side.
        if k == 0 || (ranked.is_none() && pass_count(level) == k) {
            clear_of_threshold(level, t_pass, t_fail, threshold, compare);
            continue;
        }
        let w: Vec<f32> = level.px.iter().map(|q| unit_alpha(q[3])).collect();
        // `None`: no positive alpha to let through, so the dither cannot apply and the box alpha stays.
        let pass = match ranked {
            None => exact_pass_set(&w, level.width, k),
            // Level 0 ranks by its own alpha.
            Some((first, rank)) => {
                let r = if first + i == 0 { &w } else { &rank[first + i] };
                exact_pass_set_ranked(&w, r, level.width, k)
            }
        };
        let Some(pass) = pass else {
            continue;
        };
        remap(level, &w, &pass, t_pass, t_fail);
        debug_assert_eq!(pass_count(level), pass.iter().filter(|&&b| b).count());
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::config::{AlphaCompare, MipEdge};
    use crate::image::Rgba32F;

    fn alpha_of(img: &Rgba32F) -> impl Iterator<Item = f32> + '_ {
        img.px.iter().map(|p| p[3])
    }

    /// 64x64 sparse "foliage": alpha = u^4 for a deterministic uniform u (continuous values, so
    /// every count is achievable). Box-filtered down.
    fn foliage_chain() -> Vec<Rgba32F> {
        let mut base = Rgba32F::new(64, 64, [0.0; 4]);
        let mut s: u32 = 12345;
        for p in &mut base.px {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let u = (s >> 8) as f32 / (1u32 << 24) as f32;
            p[3] = u * u * u * u;
        }
        box_chain(base)
    }

    /// Box-filter `base` down to 1x1 (power-of-two sizes), as `mips.rs` does for alpha.
    fn box_chain(base: Rgba32F) -> Vec<Rgba32F> {
        let mut chain = vec![base];
        while chain.last().unwrap().width > 1 {
            let p = chain.last().unwrap();
            let mut n = Rgba32F::new(p.width / 2, p.height / 2, [0.0; 4]);
            for y in 0..n.height {
                for x in 0..n.width {
                    let a = (p.at(2 * x, 2 * y)[3]
                        + p.at(2 * x + 1, 2 * y)[3]
                        + p.at(2 * x, 2 * y + 1)[3]
                        + p.at(2 * x + 1, 2 * y + 1)[3])
                        / 4.0;
                    n.at_mut(x, y)[3] = a;
                }
            }
            chain.push(n);
        }
        chain
    }

    #[test]
    fn comparisons() {
        assert!(passes(128, 127, AlphaCompare::Gt) && !passes(127, 127, AlphaCompare::Gt));
        assert!(passes(127, 127, AlphaCompare::Ge));
    }

    #[test]
    fn without_preservation_sparse_foliage_vanishes() {
        let c = foliage_chain();
        let base = coverage_fraction(alpha_of(&c[0]), 127, AlphaCompare::Gt);
        assert!((base - 0.159).abs() < 0.02, "base coverage {base}"); // P(u^4 > 0.5) = 1 - 0.5^0.25
        assert!(coverage_fraction(alpha_of(&c[3]), 127, AlphaCompare::Gt) < 0.05);
    }

    /// Test-local walk: the smallest f32 in [0, 1] whose 8-bit code is at least `c`.
    fn smallest_float_with_code(c: u8) -> f32 {
        let mut x = ((f32::from(c) - 0.5) / 255.0).max(0.0);
        while x > 0.0 && code8(x) >= c {
            x = x.next_down();
        }
        while code8(x) < c {
            x = x.next_up();
        }
        x
    }

    /// The first 8-bit code that passes.
    fn first_code(threshold: u8, compare: AlphaCompare) -> u8 {
        (0..=255u8)
            .find(|&c| passes(c, threshold, compare))
            .unwrap()
    }

    fn pass_count(img: &Rgba32F, threshold: u8, compare: AlphaCompare) -> usize {
        alpha_of(img)
            .filter(|&a| passes(code8(a), threshold, compare))
            .count()
    }

    /// Every level >= 1 passes within one texel of `p * n`, `p` the level-0 pass fraction.
    fn assert_within_one_texel(chain: &[Rgba32F], threshold: u8, compare: AlphaCompare) {
        let p = coverage_fraction(alpha_of(&chain[0]), threshold, compare);
        for l in &chain[1..] {
            let want = p * l.px.len() as f64;
            let got = pass_count(l, threshold, compare) as f64;
            assert!(
                (got - want).abs() <= 1.0,
                "{threshold} {compare:?} {}x{}: {got} passing vs p*n = {want}",
                l.width,
                l.height
            );
        }
    }

    #[test]
    fn foliage_every_level_within_one_texel() {
        let mut c = foliage_chain();
        preserve_coverage(&mut c, 127, AlphaCompare::Gt);
        assert_within_one_texel(&c, 127, AlphaCompare::Gt);
    }

    #[test]
    fn foliage_low_and_other_thresholds_within_one_texel() {
        for (threshold, compare) in [
            (5, AlphaCompare::Gt),
            (5, AlphaCompare::Ge),
            (20, AlphaCompare::Gt),
            (64, AlphaCompare::Gt),
            (127, AlphaCompare::Ge),
            (200, AlphaCompare::Ge),
        ] {
            let mut c = foliage_chain();
            preserve_coverage(&mut c, threshold, compare);
            assert_within_one_texel(&c, threshold, compare);
        }
    }

    #[test]
    fn near_boundary_values_below_the_quantile_do_not_pass() {
        // Codex counterexample: a 4x4 base with p = 4/16 whose box mip has four distinct
        // alphas just around 0.5. Only the largest may pass at level 1.
        let mut base = Rgba32F::new(4, 4, [0.0; 4]);
        let blocks = [
            [1.0, 1.0, 0.0, 0.0],
            [1.0, 0.999, 0.0, 0.0],
            [0.499; 4],
            [0.4985; 4],
        ];
        for (b, vals) in (0u32..).zip(&blocks) {
            let (bx, by) = (2 * (b % 2), 2 * (b / 2));
            for (i, &v) in (0u32..).zip(vals) {
                base.at_mut(bx + i % 2, by + i / 2)[3] = v;
            }
        }
        let mut c = box_chain(base);
        let mut lvl1: Vec<f32> = alpha_of(&c[1]).collect();
        lvl1.sort_by(f32::total_cmp);
        lvl1.dedup();
        assert_eq!(lvl1.len(), 4, "level 1 alphas must be distinct: {lvl1:?}");
        assert_eq!(
            coverage_fraction(alpha_of(&c[0]), 127, AlphaCompare::Gt),
            0.25
        );
        preserve_coverage(&mut c, 127, AlphaCompare::Gt);
        assert_eq!(pass_count(&c[1], 127, AlphaCompare::Gt), 1);
    }

    #[test]
    fn bayer8_is_the_standard_8x8_ordered_dither() {
        let mut seen = [false; 64];
        for y in 0..8 {
            for x in 0..8 {
                seen[bayer8(x, y) as usize] = true;
                assert_eq!(bayer8(x, y), bayer8(x + 8, y + 16), "the matrix tiles");
            }
        }
        assert!(seen.iter().all(|&s| s), "a permutation of 0..64");
        let row0: Vec<u32> = (0..8).map(|x| bayer8(x, 0)).collect();
        assert_eq!(row0, [0, 32, 8, 40, 2, 34, 10, 42]);
        assert_eq!(bayer8(0, 1), 48);
    }

    #[test]
    fn binary_tie_lets_exactly_k_through_in_bayer_order() {
        // One opaque texel per 2x2 footprint: level 1 is four tied 0.25s and k = 1. The old solver passed all four;
        // now exactly one passes, the texel with the lowest Bayer rank, (0, 0).
        let mut base = Rgba32F::new(4, 4, [0.0; 4]);
        for (x, y) in [(0, 0), (2, 0), (0, 2), (2, 2)] {
            base.at_mut(x, y)[3] = 1.0;
        }
        let mut c = box_chain(base);
        assert!(alpha_of(&c[1]).all(|a| a == 0.25));
        preserve_coverage(&mut c, 127, AlphaCompare::Gt);
        assert_eq!(pass_count(&c[1], 127, AlphaCompare::Gt), 1);
        assert!(passes(code8(c[1].px[0][3]), 127, AlphaCompare::Gt));
    }

    #[test]
    fn mipcheck_b1_three_texel_repro_gets_exactly_k() {
        // RESULTS-2 B1, smallest reproduction: alpha 255 at (0,0), (0,2), (2,0). Level 1 holds three tied 0.25s and
        // k = round(3/16 * 4) = 1; the old solver passed all three.
        let mut base = Rgba32F::new(4, 4, [0.0; 4]);
        for (x, y) in [(0, 0), (0, 2), (2, 0)] {
            base.at_mut(x, y)[3] = 1.0;
        }
        let mut c = box_chain(base);
        preserve_coverage(&mut c, 128, AlphaCompare::Ge);
        assert_eq!(pass_count(&c[1], 128, AlphaCompare::Ge), 1);
    }

    #[test]
    fn ties_are_split_in_bayer_order_to_reach_k_exactly() {
        // Footprints with 3, 1, 1, 1 opaque texels: level 1 = [0.75, 0.25, 0.25, 0.25], k = round(1.5) = 2. The 0.75
        // passes, and one of the three tied 0.25s: (1, 1) has the lowest Bayer rank of (1,0), (0,1), (1,1).
        let mut base = Rgba32F::new(4, 4, [0.0; 4]);
        for (x, y) in [(0, 0), (1, 0), (0, 1), (2, 0), (0, 2), (2, 2)] {
            base.at_mut(x, y)[3] = 1.0;
        }
        let mut c = box_chain(base);
        preserve_coverage(&mut c, 127, AlphaCompare::Gt);
        assert_eq!(pass_count(&c[1], 127, AlphaCompare::Gt), 2);
        let pass: Vec<bool> = alpha_of(&c[1])
            .map(|a| passes(code8(a), 127, AlphaCompare::Gt))
            .collect();
        assert_eq!(pass, [true, false, false, true]);
    }

    /// 64x64 with a one-texel vertical strand every 16 columns (p = 1/16): every level's alphas are tied.
    fn strands() -> Vec<Rgba32F> {
        let mut base = Rgba32F::new(64, 64, [0.0; 4]);
        for y in 0..64 {
            for x in (0..64).step_by(16) {
                base.at_mut(x, y)[3] = 1.0;
            }
        }
        box_chain(base)
    }

    #[test]
    fn thin_tied_strands_keep_coverage_within_one_texel_down_to_4x4() {
        let mut c = strands();
        preserve_coverage(&mut c, 127, AlphaCompare::Gt);
        let p = coverage_fraction(alpha_of(&c[0]), 127, AlphaCompare::Gt);
        for l in c.iter().skip(1).filter(|l| l.px.len() >= 16) {
            let k = p * l.px.len() as f64;
            let got = pass_count(l, 127, AlphaCompare::Gt) as f64;
            assert!(
                (got - k).abs() <= 1.0,
                "{}x{}: {got} passing for k = {k}",
                l.width,
                l.height
            );
        }
    }

    #[test]
    fn the_dither_is_deterministic() {
        let (mut a, mut b) = (strands(), strands());
        preserve_coverage(&mut a, 127, AlphaCompare::Gt);
        preserve_coverage(&mut b, 127, AlphaCompare::Gt);
        assert_eq!(a, b);
        let (mut a, mut b) = (foliage_chain(), foliage_chain());
        preserve_coverage(&mut a, 64, AlphaCompare::Ge);
        preserve_coverage(&mut b, 64, AlphaCompare::Ge);
        assert_eq!(a, b);
    }

    #[test]
    fn foliage_every_level_reaches_k_exactly() {
        let mut c = foliage_chain();
        preserve_coverage(&mut c, 127, AlphaCompare::Gt);
        let p = coverage_fraction(alpha_of(&c[0]), 127, AlphaCompare::Gt);
        for l in &c[1..] {
            let k = ((p * l.px.len() as f64).round() as usize).min(l.px.len());
            if k > 0 {
                assert_eq!(
                    pass_count(l, 127, AlphaCompare::Gt),
                    k,
                    "{}x{}",
                    l.width,
                    l.height
                );
            }
        }
    }

    #[test]
    fn opaque_interior_stays_opaque() {
        // 8x8 base, Gt 127: an opaque 4x4 block, the rest at 0.4, so p = 16/64. Level 1's top
        // group is exactly 1.0 and already has the target count: it must stay 1.0.
        let mut base = Rgba32F::new(8, 8, [0.0, 0.0, 0.0, 0.4]);
        for y in 0..4 {
            for x in 0..4 {
                base.at_mut(x, y)[3] = 1.0;
            }
        }
        let mut c = box_chain(base);
        preserve_coverage(&mut c, 127, AlphaCompare::Gt);
        assert_eq!(alpha_of(&c[1]).filter(|&a| a == 1.0).count(), 4);
        assert_eq!(pass_count(&c[1], 127, AlphaCompare::Gt), 4);

        // Same block plus two 3-of-4 footprints, Gt 200: k = round(22/4) = 6 selects the 0.75
        // group, which is remapped up while the opaque interior keeps exactly 1.0.
        let mut base = Rgba32F::new(8, 8, [0.0; 4]);
        for y in 0..4 {
            for x in 0..4 {
                base.at_mut(x, y)[3] = 1.0;
            }
        }
        for (x, y) in [(4, 0), (5, 0), (4, 1), (4, 4), (5, 4), (4, 5)] {
            base.at_mut(x, y)[3] = 1.0;
        }
        let mut c = box_chain(base);
        preserve_coverage(&mut c, 200, AlphaCompare::Gt);
        assert_eq!(alpha_of(&c[1]).filter(|&a| a == 1.0).count(), 4);
        assert_eq!(pass_count(&c[1], 200, AlphaCompare::Gt), 6);
    }

    #[test]
    fn opaque_anchor_with_lower_passing_group_demotes_the_lower_group() {
        // Level 1 (4x4): 3 x 1.0, 5 x 0.9, 8 x 0.2. Base p = 3/16, so k = 3 and the nearest
        // achievable count is the 1.0 group. The 0.9s already pass, so leaving the level alone
        // would over-cover (8). They must drop to the largest failing float, 1.0 stays 1.0.
        for compare in [AlphaCompare::Gt, AlphaCompare::Ge] {
            let mut base = Rgba32F::new(4, 4, [0.0; 4]);
            for x in 0..3 {
                base.at_mut(x, 0)[3] = 1.0;
            }
            let mut lvl1 = Rgba32F::new(4, 4, [0.0; 4]);
            for (i, p) in lvl1.px.iter_mut().enumerate() {
                p[3] = match i {
                    0..=2 => 1.0,
                    3..=7 => 0.9,
                    _ => 0.2,
                };
            }
            assert_eq!(pass_count(&lvl1, 127, compare), 8);
            let mut c = vec![base, lvl1];
            preserve_coverage(&mut c, 127, compare);
            let t_fail =
                smallest_float_with_code(first_code(127, compare) - EDGE_MARGIN_CODES).next_down();
            assert_eq!(pass_count(&c[1], 127, compare), 3, "{compare:?}");
            for (i, p) in c[1].px.iter().enumerate() {
                match i {
                    0..=2 => assert_eq!(p[3], 1.0),
                    3..=7 => assert_eq!(p[3], t_fail, "{compare:?}"),
                    _ => assert!(p[3] > 0.0 && p[3] < t_fail, "order kept: {}", p[3]),
                }
            }
        }
    }

    #[test]
    fn boundary_texel_lands_two_codes_above_the_threshold() {
        for compare in [AlphaCompare::Gt, AlphaCompare::Ge] {
            let first = first_code(127, compare);
            // p = 4/16, so k = 1 at level 1: only the 0.3 texel passes.
            let mut base = Rgba32F::new(4, 4, [0.0; 4]);
            for x in 0..4 {
                base.at_mut(x, 0)[3] = 1.0;
            }
            let mut lvl1 = Rgba32F::new(2, 2, [0.0; 4]);
            lvl1.px[0][3] = 0.3;
            lvl1.px[1][3] = 0.2997;
            lvl1.px[2][3] = 0.1;
            let mut c = vec![base, lvl1];
            preserve_coverage(&mut c, 127, compare);
            let t_pass = smallest_float_with_code(first + EDGE_MARGIN_CODES);
            assert_eq!(c[1].px[0][3], t_pass, "{compare:?}");
            assert_eq!(code8(c[1].px[0][3]), first + EDGE_MARGIN_CODES);
            // The runner-up sits at least two codes under the last failing code (first - 1).
            assert!(
                code8(c[1].px[1][3]) <= first - 1 - EDGE_MARGIN_CODES,
                "{compare:?}: {}",
                code8(c[1].px[1][3])
            );
            assert_eq!(pass_count(&c[1], 127, compare), 1);
        }
    }

    #[test]
    fn remapped_levels_keep_a_margin_around_the_threshold() {
        // gt 127: the first passing code is 128 and the last failing one 127, so a remapped level holds no code in
        // 126..=129.
        let boxed = foliage_chain();
        let mut c = boxed.clone();
        preserve_coverage(&mut c, 127, AlphaCompare::Gt);
        let mut remapped = 0;
        for (l, b) in c.iter().zip(&boxed).skip(1) {
            if l == b {
                continue;
            }
            remapped += 1;
            for a in alpha_of(l) {
                let code = code8(a);
                assert!(
                    code <= 125 || code >= 130,
                    "{}x{}: code {code} inside the margin",
                    l.width,
                    l.height
                );
            }
        }
        assert!(remapped > 0, "the fixture must exercise the remap");
    }

    #[test]
    fn the_margin_holds_after_the_bayer_split() {
        // Thin tied strands (Task 1): the texels the split lets through sit two codes above the threshold, the tied
        // texels it holds back two codes below, and the count stays exact.
        let boxed = strands();
        let mut c = boxed.clone();
        preserve_coverage(&mut c, 127, AlphaCompare::Gt);
        let p = coverage_fraction(alpha_of(&c[0]), 127, AlphaCompare::Gt);
        let mut split = 0;
        for (l, b) in c.iter().zip(&boxed).skip(1) {
            if l == b {
                continue;
            }
            split += 1;
            let k = ((p * l.px.len() as f64).round() as usize).min(l.px.len());
            assert_eq!(
                pass_count(l, 127, AlphaCompare::Gt),
                k,
                "{}x{}",
                l.width,
                l.height
            );
            for a in alpha_of(l) {
                let code = code8(a);
                assert!(
                    code <= 125 || code >= 130,
                    "{}x{}: code {code}",
                    l.width,
                    l.height
                );
            }
        }
        assert!(split > 0, "the fixture must exercise the split");
    }

    #[test]
    fn a_level_already_on_target_is_still_pushed_clear_of_the_threshold() {
        // Task 1 review, Minor 3: levels skipped as already on k keep their box alpha, which can sit right on the
        // threshold code. Level 1 (2x2) has k = 2: one texel on the first passing code, one on the last failing code,
        // one opaque, one two codes under that. The count stays 2; each side ends two codes clear.
        for compare in [AlphaCompare::Gt, AlphaCompare::Ge] {
            let first = first_code(127, compare);
            let pass_alpha = smallest_float_with_code(first);
            let fail_alpha = pass_alpha.next_down();
            assert_eq!(code8(fail_alpha), first - 1);
            let mut base = Rgba32F::new(4, 4, [0.0; 4]);
            for x in 0..4 {
                base.at_mut(x, 0)[3] = 1.0;
                base.at_mut(x, 1)[3] = 1.0;
            }
            let mut lvl1 = Rgba32F::new(2, 2, [0.0; 4]);
            lvl1.px[0][3] = pass_alpha;
            lvl1.px[1][3] = fail_alpha;
            lvl1.px[2][3] = 1.0;
            lvl1.px[3][3] = smallest_float_with_code(first - 1 - EDGE_MARGIN_CODES);
            let mut c = vec![base, lvl1];
            assert_eq!(pass_count(&c[1], 127, compare), 2);
            preserve_coverage(&mut c, 127, compare);
            let codes: Vec<u8> = alpha_of(&c[1]).map(code8).collect();
            assert_eq!(pass_count(&c[1], 127, compare), 2, "{compare:?}");
            assert_eq!(codes[0], first + EDGE_MARGIN_CODES, "{compare:?}");
            assert!(codes[1] <= first - 1 - EDGE_MARGIN_CODES, "{compare:?}");
            assert_eq!(c[1].px[2][3], 1.0);
            assert!(codes[3] <= first - 1 - EDGE_MARGIN_CODES, "{compare:?}");
        }
    }

    #[test]
    fn a_zero_target_level_is_pushed_clear_of_the_threshold_too() {
        // k = 0 leaves the box alpha alone (spec) except for texels within the margin of the threshold, which move to
        // the side they were on.
        let mut base = Rgba32F::new(4, 4, [0.0; 4]);
        base.px[0][3] = 1.0; // 1/16 coverage -> k = round(4/16) = 0 at 2x2
        let fail_alpha = smallest_float_with_code(128).next_down(); // code 127, fails gt 127
        let mut lvl1 = Rgba32F::new(2, 2, [0.0; 4]);
        lvl1.px[0][3] = fail_alpha;
        lvl1.px[1][3] = 0.25;
        let mut c = vec![base, lvl1];
        preserve_coverage(&mut c, 127, AlphaCompare::Gt);
        assert!(code8(c[1].px[0][3]) <= 125);
        assert!(c[1].px[0][3] > 0.0);
        assert_eq!(c[1].px[1][3], 0.25);
        assert_eq!(pass_count(&c[1], 127, AlphaCompare::Gt), 0);
    }

    #[test]
    fn base_level_and_non_alpha_channels_are_untouched() {
        let mut c = foliage_chain();
        for l in &mut c {
            for p in &mut l.px {
                p[0] = 0.25;
            }
        }
        let before = c.clone();
        preserve_coverage(&mut c, 127, AlphaCompare::Gt);
        assert_eq!(c[0], before[0]);
        for l in &c[1..] {
            assert!(l.px.iter().all(|p| p[0] == 0.25));
        }
    }

    #[test]
    fn zero_target_levels_are_left_alone() {
        let mut base = Rgba32F::new(4, 4, [0.0; 4]);
        base.px[0][3] = 1.0; // 1/16 coverage
        let mut lvl1 = Rgba32F::new(2, 2, [0.0; 4]);
        lvl1.px[0][3] = 0.25; // k = round(4/16) = 0 -> unchanged
        let mut c = vec![base, lvl1.clone()];
        preserve_coverage(&mut c, 127, AlphaCompare::Gt);
        assert_eq!(c[1], lvl1);
    }

    #[test]
    fn degenerate_inputs_do_not_panic_or_change() {
        // Empty chain and empty counter.
        preserve_coverage(&mut [], 127, AlphaCompare::Gt);
        assert_eq!(
            coverage_fraction(std::iter::empty(), 127, AlphaCompare::Gt),
            0.0
        );
        // All-zero base: p = 0, so lower levels are untouched.
        let mut c = vec![
            Rgba32F::new(4, 4, [0.0; 4]),
            Rgba32F::new(2, 2, [0.0, 0.0, 0.0, 0.3]),
        ];
        let before = c.clone();
        preserve_coverage(&mut c, 127, AlphaCompare::Gt);
        assert_eq!(c, before);
        // Opaque base but an all-zero lower level: nothing positive to scale.
        let mut c = vec![
            Rgba32F::new(4, 4, [0.0, 0.0, 0.0, 1.0]),
            Rgba32F::new(2, 2, [0.0; 4]),
        ];
        let before = c.clone();
        preserve_coverage(&mut c, 127, AlphaCompare::Gt);
        assert_eq!(c, before);
    }

    #[test]
    fn mostly_empty_level_falls_back_to_smallest_positive_alpha() {
        // Full coverage wanted (k = 4) but only one positive texel: it becomes the scaling anchor.
        let base = Rgba32F::new(4, 4, [0.0, 0.0, 0.0, 1.0]);
        let mut lvl1 = Rgba32F::new(2, 2, [0.0; 4]);
        lvl1.px[0][3] = 0.01;
        let mut c = vec![base, lvl1];
        preserve_coverage(&mut c, 127, AlphaCompare::Gt);
        assert!(passes(code8(c[1].px[0][3]), 127, AlphaCompare::Gt));
        assert_eq!(c[1].px[1][3], 0.0);
    }

    #[test]
    fn a_grid_aligned_tied_set_is_spread_over_the_whole_level() {
        // 256x256, tied alpha only in columns x % 8 == 0 (the fine Bayer rank has just 8 values there), k leaves the last
        // rank class partly filled. The 32-row bands must get about the same share, not top rows first.
        let (w, h) = (256u32, 256u32);
        let a: Vec<f32> = (0..w * h)
            .map(|i| if (i % w) % 8 == 0 { 0.5 } else { 0.0 })
            .collect();
        let k = 5000;
        let pass = exact_pass_set(&a, w, k).unwrap();
        assert_eq!(pass.iter().filter(|&&p| p).count(), k);
        let bands: Vec<usize> = (0..8)
            .map(|b| {
                let rows = (b * 32 * w) as usize..((b + 1) * 32 * w) as usize;
                pass[rows].iter().filter(|&&p| p).count()
            })
            .collect();
        let mean = k as f64 / 8.0;
        for n in &bands {
            assert!(
                (*n as f64 - mean).abs() <= 0.1 * mean,
                "bands {bands:?} vs mean {mean}"
            );
        }
    }

    /// Note HR6: with a given reference, level 0 is fitted too.
    #[test]
    fn preserve_coverage_to_fits_level_0() {
        // 4x4, alpha 0.9 on 8 texels (the left two columns), 0.1 on the rest: 8 pass `ge 128`.
        let mut l0 = Rgba32F::new(4, 4, [0.0, 0.0, 0.0, 0.1]);
        for (i, px) in l0.px.iter_mut().enumerate() {
            if i % 4 < 2 {
                px[3] = 0.9;
            }
        }
        let mut chain = vec![l0];
        preserve_coverage_to(&mut chain, 0.25, 128, AlphaCompare::Ge);
        let pass = alpha_of(&chain[0])
            .filter(|&a| passes(code8(a), 128, AlphaCompare::Ge))
            .count();
        assert_eq!(pass, 4);
    }

    /// Note HR6: a reference of 0 or 1 invents nothing and does not panic.
    #[test]
    fn preserve_coverage_to_at_the_ends() {
        for (p, alpha, want) in [(0.0, 0.1_f32, 0usize), (1.0, 0.9, 16), (1.0, 0.0, 0)] {
            let mut chain = vec![Rgba32F::new(4, 4, [0.0, 0.0, 0.0, alpha])];
            preserve_coverage_to(&mut chain, p, 128, AlphaCompare::Ge);
            let pass = alpha_of(&chain[0])
                .filter(|&a| passes(code8(a), 128, AlphaCompare::Ge))
                .count();
            assert_eq!(pass, want, "p = {p}, alpha = {alpha}");
        }
    }

    #[test]
    fn exact_pass_set_edge_cases() {
        // k = n with every texel positive: all pass.
        let all = exact_pass_set(&[0.5; 16], 4, 16).unwrap();
        assert!(all.iter().all(|&p| p));
        // Fewer positive texels than k: every positive passes, zero is never raised.
        let mut w = [0.0f32; 16];
        w[3] = 0.2;
        w[9] = 0.7;
        let pass = exact_pass_set(&w, 4, 5).unwrap();
        assert_eq!(pass.iter().filter(|&&p| p).count(), 2);
        assert!(pass[3] && pass[9]);
        // No positive texel: nothing to do.
        assert!(exact_pass_set(&[0.0; 4], 2, 2).is_none());
        // A fully tied 2x2 with k = 2 takes ranks 0 and 16: (0, 0) and (1, 1).
        assert_eq!(
            exact_pass_set(&[0.5; 4], 2, 2).unwrap(),
            [true, false, false, true]
        );
        // A fully tied 1x1.
        assert_eq!(exact_pass_set(&[0.5], 1, 1).unwrap(), [true]);
    }

    /// Note LX6: the alpha of `uneven()`'s mip 0 at column `x`, tiled every 8 columns: 1.0 in columns 0, 3 and 4.
    pub(crate) fn uneven_alpha(x: u32) -> f32 {
        if matches!(x % 8, 0 | 3 | 4) {
            1.0
        } else {
            0.0
        }
    }

    /// Note LX6: an uneven mask, 8x2 with alpha 1.0 in columns 0, 3 and 4 of both rows (p = 3/8), box-filtered by
    /// `mips::box_down` to 4x1, 2x1 and 1x1 (`box_chain` halves the height unconditionally and would give 2x0). Its
    /// level 1 is 0.5, 0.5, 0.5, 0: three tied candidates, unlike `strands()`, whose evenly spaced strands also tie on
    /// the tent rank.
    pub(crate) fn uneven() -> Vec<Rgba32F> {
        let mut base = Rgba32F::new(8, 2, [0.0; 4]);
        for y in 0..2 {
            for x in 0..8 {
                base.at_mut(x, y)[3] = uneven_alpha(x);
            }
        }
        let mut chain = vec![base];
        while chain.last().unwrap().px.len() > 1 {
            let next = crate::mips::box_down(chain.last().unwrap());
            chain.push(next);
        }
        chain
    }

    #[test]
    fn sampled_matches_exhaustive_finished_levels() {
        use crate::config::CoverageTarget;
        let mut p = crate::ops::tests::cutout_profile();
        p.mips.coverage_target = CoverageTarget::Sampled;
        let (t, cmp) = (p.alpha.threshold, p.alpha.compare);
        let score = |l: &Rgba32F| {
            let a: Vec<_> = alpha_of(l).map(code8).collect();
            crate::mip_metrics::bilinear_coverage(&a, l.width, l.height, t, cmp)
        };
        for rank in [CoverageRank::Box, CoverageRank::Tent] {
            p.mips.coverage_rank = rank;
            for seed in 0..24 {
                let mut base = Rgba32F::new(6, 6, [0.0; 4]);
                for (i, q) in base.px.iter_mut().enumerate() {
                    q[3] = [0., 0., 1., 0.49, 0.51, 0.9, 0.2][(i * i + seed * i + seed) % 7];
                }
                let lower = crate::mips::box_down(&base);
                let mut chain = vec![base.clone(), lower.clone()];
                let target = score(&base);
                let ranks = tent_rank(&chain);
                let error = |l: &Rgba32F| (score(l) - target).abs();
                let mut best = 1.0_f64;
                for k in 0..=9 {
                    let mut trial = [lower.clone()];
                    fit_levels(
                        &mut trial,
                        k as f64 / 9.,
                        t,
                        cmp,
                        (rank == CoverageRank::Tent).then_some((1, &ranks)),
                    );
                    best = best.min(error(&trial[0]));
                }
                fit_coverage(&mut chain, &p, None);
                assert_eq!(chain[0], base);
                assert_eq!(error(&chain[1]), best, "{rank:?} seed {seed}");
                for (a, b) in lower.px.iter().zip(&chain[1].px) {
                    if a[3] == 0.0 {
                        assert_eq!(b[3], 0.);
                    }
                }
            }
        }
    }

    /// The rank alpha of every level >= 1 as `fit_coverage` builds it under tent with wrap edges; `rank[0]` unused.
    fn tent_rank(chain: &[Rgba32F]) -> Vec<Vec<f32>> {
        std::iter::once(vec![])
            .chain(chain[1..].iter().map(|l| {
                crate::filter::resample_alpha(
                    &chain[0],
                    (l.width, l.height),
                    crate::filter::AxisEdge::Wrap,
                    crate::filter::AxisEdge::Wrap,
                )
            }))
            .collect()
    }

    fn pass_set(img: &Rgba32F, threshold: u8, compare: AlphaCompare) -> Vec<bool> {
        alpha_of(img)
            .map(|a| passes(code8(a), threshold, compare))
            .collect()
    }

    /// Note LX6: the ranked fit passes min(k, positive texels) on every level and never lifts a zero. Catches a fit
    /// that counts zero alpha as eligible: `uneven()`'s last level-1 column is 0 and is given the highest rank.
    #[test]
    fn tent_rank_passes_exactly_k_and_never_lifts_zero() {
        let boxed = foliage_chain();
        let mut c = boxed.clone();
        preserve_coverage_ranked(&mut c, None, 127, AlphaCompare::Gt, &tent_rank(&boxed));
        assert_eq!(c[0], boxed[0], "level 0 is the reference");
        let p = coverage_fraction(alpha_of(&c[0]), 127, AlphaCompare::Gt);
        for (l, b) in c.iter().zip(&boxed).skip(1) {
            let n = l.px.len();
            let k = ((p * n as f64).round() as usize).min(n);
            let positive = alpha_of(b).filter(|&a| a > 0.0).count();
            let (w, h) = (l.width, l.height);
            assert_eq!(
                pass_count(l, 127, AlphaCompare::Gt),
                k.min(positive),
                "{w}x{h}"
            );
            for (a, was) in alpha_of(l).zip(alpha_of(b)) {
                if was == 0.0 {
                    assert_eq!(a, 0.0, "{w}x{h}");
                }
            }
        }
        // The zero witness: column 3 of level 1 has box alpha 0 and the highest rank; k = 2 of the three 0.5s pass.
        let mut c = uneven();
        let mut rank = tent_rank(&c);
        rank[1] = vec![0.0, 0.0, 0.0, 1.0];
        preserve_coverage_ranked(&mut c, None, 127, AlphaCompare::Gt, &rank);
        assert_eq!(c[1].px[3][3], 0.0);
        assert_eq!(pass_count(&c[1], 127, AlphaCompare::Gt), 2);
    }

    /// Note LX6: opaque texels go first whatever their rank. 16x16 whose level 1 has 3 opaque texels and 8 at 0.25
    /// (one opaque base texel each), so p = 20/256 and k = 5. Catches a fit that orders opaque texels by the rank too:
    /// the second rank puts every 0.25 above every opaque texel.
    #[test]
    fn tent_rank_lets_opaque_texels_through_first() {
        let mut base = Rgba32F::new(16, 16, [0.0; 4]);
        let opaque = [(1, 1), (5, 2), (3, 6)];
        for &(x, y) in &opaque {
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                base.at_mut(2 * x + dx, 2 * y + dy)[3] = 1.0;
            }
        }
        for (x, y) in [
            (0, 4),
            (2, 3),
            (4, 0),
            (6, 5),
            (7, 7),
            (6, 1),
            (1, 6),
            (4, 4),
        ] {
            base.at_mut(2 * x, 2 * y)[3] = 1.0;
        }
        let boxed = box_chain(base);
        assert_eq!(alpha_of(&boxed[1]).filter(|&a| a == 1.0).count(), 3);
        assert_eq!(alpha_of(&boxed[1]).filter(|&a| a == 0.25).count(), 8);
        let tent = tent_rank(&boxed);
        let mut against = tent.clone();
        against[1] = alpha_of(&boxed[1])
            .map(|a| if a == 1.0 { 0.0 } else { 1.0 })
            .collect();
        for rank in [tent, against] {
            let mut c = boxed.clone();
            preserve_coverage_ranked(&mut c, None, 127, AlphaCompare::Gt, &rank);
            assert_eq!(pass_count(&c[1], 127, AlphaCompare::Gt), 5);
            for &(x, y) in &opaque {
                assert_eq!(c[1].at(x, y)[3], 1.0, "({x}, {y})");
            }
        }
    }

    /// Note LX6: with more opaque texels than k, the opaque texels split in the hierarchical Bayer key and index order,
    /// never by rank. Level 1 (4x4) has 10 opaque texels and k = 4; the Bayer ranks of the opaque indices 7, 13, 1, 11
    /// are 24, 28, 32, 36, the lowest four. The rank prefers the 0.3s, and among opaque texels the higher Bayer ranks,
    /// so a fit that read it for opaque texels would pass others.
    #[test]
    fn more_opaque_texels_than_k_split_in_bayer_order() {
        let mut base = Rgba32F::new(8, 8, [0.0; 4]);
        for q in &mut base.px[..16] {
            q[3] = 1.0; // p = 16/64, so k = 4 at 4x4
        }
        let opaque = [1, 3, 4, 6, 7, 9, 11, 12, 13, 14];
        let mut lvl1 = Rgba32F::new(4, 4, [0.0, 0.0, 0.0, 0.3]);
        let mut rank = vec![1.0f32; 16];
        for &i in &opaque {
            lvl1.px[i][3] = 1.0;
            rank[i] = bayer8(i as u32 % 4, i as u32 / 4) as f32 / 64.0;
        }
        let mut c = vec![base, lvl1];
        preserve_coverage_ranked(&mut c, None, 127, AlphaCompare::Gt, &[vec![], rank]);
        let passing: Vec<usize> = (0..16)
            .filter(|&i| passes(code8(c[1].px[i][3]), 127, AlphaCompare::Gt))
            .collect();
        assert_eq!(passing, [1, 7, 11, 13]);
        assert!(passing.iter().all(|&i| c[1].px[i][3] == 1.0));
    }

    /// Note LX6: on `uneven()`'s level 1 (box alpha 0.5, 0.5, 0.5, 0; k = round(1.5) = 2) the box fit passes columns 0
    /// and 2 (Bayer order among ties) and the tent-ranked fit columns 1 and 2: columns 1 and 2 each hold two opaque
    /// source columns in the tent's reach, column 0 one. Catches a rank that is ignored or point-sampled.
    #[test]
    fn tent_rank_moves_the_pass_set_on_an_uneven_mask() {
        let boxed = uneven();
        let dims: Vec<(u32, u32)> = boxed.iter().map(|l| (l.width, l.height)).collect();
        assert_eq!(dims, [(8, 2), (4, 1), (2, 1), (1, 1)]);
        assert_eq!(
            alpha_of(&boxed[1]).collect::<Vec<_>>(),
            [0.5, 0.5, 0.5, 0.0]
        );
        let rank = tent_rank(&boxed);
        let mut plain = boxed.clone();
        preserve_coverage(&mut plain, 127, AlphaCompare::Gt);
        let mut ranked = boxed.clone();
        preserve_coverage_ranked(&mut ranked, None, 127, AlphaCompare::Gt, &rank);
        assert_eq!(
            pass_set(&plain[1], 127, AlphaCompare::Gt),
            [true, false, true, false]
        );
        assert_eq!(
            pass_set(&ranked[1], 127, AlphaCompare::Gt),
            [false, true, true, false]
        );
        // Wrap: column 3's taps reach source column 0 (8 wraps to 0) with weight 1/8.
        assert_eq!(rank[1], [0.375, 0.5, 0.5, 0.125]);
    }

    /// Note LX6: `fit_coverage` takes the rank's edges from mip 0 through `mips::resolve_edges`. On `uneven()` wrap
    /// passes columns 1 and 2 of level 1; clamp (column 0's taps read source column 0 twice, column 3's never reach it)
    /// ranks columns 0 to 2 all at 0.5, so the Bayer order passes columns 0 and 2. Mip 0's RGB decides `auto`: all
    /// zero has no seam on x (y has under 4 texels), so `auto` wraps; a step with constant pairs at each end of x
    /// (0 for x < 4, 1 above) has `d_in` 0 and a seam of 1, so `auto` clamps. Catches fixed edges, an unresolved
    /// `auto`, or an `auto` that always means wrap.
    #[test]
    fn fit_coverage_takes_the_rank_edges_from_mip_0() {
        let mut p = crate::ops::tests::cutout_profile();
        p.mips.coverage_rank = CoverageRank::Tent;
        let (t, cmp) = (p.alpha.threshold, p.alpha.compare);
        let (wrap, clamp) = ([false, true, true, false], [true, false, true, false]);
        let stepped = || {
            let mut c = uneven();
            for y in 0..2 {
                for x in 4..8 {
                    c[0].at_mut(x, y)[..3].copy_from_slice(&[1.0; 3]);
                }
            }
            c
        };
        for (edge, rgb_step, want) in [
            (MipEdge::Wrap, false, wrap),
            (MipEdge::Clamp, false, clamp),
            (MipEdge::Auto, false, wrap),
            (MipEdge::Wrap, true, wrap),
            (MipEdge::Auto, true, clamp),
        ] {
            p.mips.edge = edge;
            let mut c = if rgb_step { stepped() } else { uneven() };
            fit_coverage(&mut c, &p, None);
            assert_eq!(pass_set(&c[1], t, cmp), want, "{edge:?} step {rgb_step}");
            assert_eq!(pass_count(&c[1], t, cmp), 2, "{edge:?} step {rgb_step}");
        }
    }

    /// Note LX6: the stored alpha of a partly transparent texel is the remap of its box alpha, not a flat value. Four
    /// texels with box alpha 0.25, 0.5, 0.75, 0.875 and k = 2, the last two ranked on top: the lowest passing alpha
    /// (0.75) lands on `t_pass`, 0.875 halfway to 1, the highest failing (0.5) on `t_fail` and 0.25 at `t_fail / 2`.
    /// Catches a fit that flattens passing partials to `t_pass` and failing ones to `t_fail`.
    #[test]
    fn ranked_remap_keeps_the_gradient_of_partly_transparent_texels() {
        let mut base = Rgba32F::new(8, 2, [0.0; 4]);
        for q in &mut base.px[..8] {
            q[3] = 1.0; // p = 1/2, so k = 2 at 4x1
        }
        let mut lvl1 = Rgba32F::new(4, 1, [0.0; 4]);
        for (q, a) in lvl1.px.iter_mut().zip([0.25, 0.5, 0.75, 0.875]) {
            q[3] = a;
        }
        let rank = vec![vec![], vec![0.0, 0.1, 0.5, 1.0]];
        let mut c = vec![base, lvl1];
        preserve_coverage_ranked(&mut c, None, 127, AlphaCompare::Gt, &rank);
        let code = first_passing_code(127, AlphaCompare::Gt).unwrap();
        let t_pass = first_float_with_code(code + EDGE_MARGIN_CODES);
        let t_fail = first_float_with_code(code - EDGE_MARGIN_CODES).next_down();
        let got: Vec<f32> = alpha_of(&c[1]).collect();
        let want = [t_fail / 2.0, t_fail, t_pass, t_pass + (1.0 - t_pass) / 2.0];
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() < 1e-6, "{got:?} vs {want:?}");
        }
    }

    /// Note LX6: the selection's index vector is reserved at `b.len()` slots, the one `usize` a texel that
    /// `api::rank_bytes` charges. Growing from empty on 3000 eligible texels ends at capacity 4096. A test cannot see
    /// the allocator relocate, so this checks the capacity left after the build.
    #[test]
    fn eligible_indices_are_reserved_at_the_texel_count() {
        let b = vec![0.5f32; 3000];
        assert_eq!(eligible_indices(&b).len(), 3000);
        assert!(eligible_indices(&b).capacity() <= b.len());
        let sparse: Vec<f32> = (0..3000).map(|i| (i % 3 == 0) as u8 as f32).collect();
        let e = eligible_indices(&sparse);
        assert_eq!(e.len(), 1000);
        assert!(e.capacity() <= sparse.len());
    }

    /// Note LX6: no "already on target" shortcut under tent. 8x8 fitted to p = 1/16 (`target` Some, as after a resize),
    /// gt 150: level 1 (4x4) has one passing 0.75 at (0, 0) and five failing 0.5s in a cross around (2, 2), so its box
    /// count already equals k = 1 and the box fit keeps (0, 0). The tent rank of (2, 2) is 0.65625 (its own two
    /// opaque texels plus two from each arm), of (0, 0) 0.421875, so the ranked fit passes (2, 2) instead.
    #[test]
    fn tent_rank_refits_a_level_already_on_target() {
        let mut base = Rgba32F::new(8, 8, [0.0; 4]);
        for (x, y) in [
            (0, 0),
            (1, 0),
            (0, 1), // (0, 0) at level 1: 0.75
            (4, 4),
            (5, 5), // (2, 2): 0.5
            (3, 4),
            (3, 5), // (1, 2), next to (2, 2)
            (6, 4),
            (6, 5), // (3, 2)
            (4, 3),
            (5, 3), // (2, 1)
            (4, 6),
            (5, 6), // (2, 3)
        ] {
            base.at_mut(x, y)[3] = 1.0;
        }
        let boxed = box_chain(base);
        let (t, cmp, p) = (150, AlphaCompare::Gt, 1.0 / 16.0);
        let on_target = pass_set(&boxed[1], t, cmp);
        assert_eq!(on_target.iter().filter(|&&b| b).count(), 1);
        assert!(on_target[0]);
        let rank = tent_rank(&boxed);
        let mut plain = boxed.clone();
        preserve_coverage_to(&mut plain, p, t, cmp);
        let mut ranked = boxed.clone();
        preserve_coverage_ranked(&mut ranked, Some(p), t, cmp, &rank);
        let (a, b) = (pass_set(&plain[1], t, cmp), pass_set(&ranked[1], t, cmp));
        assert_eq!(a, on_target, "the box fit keeps the on-target set");
        assert_eq!(b.iter().filter(|&&x| x).count(), 1);
        assert!(b[10], "{b:?}");
        assert_ne!(plain[1], ranked[1]);
        // Level 0 is fitted too (k = 4 of its 13 opaque texels) and ranks by its own alpha, as the box fit does.
        assert_eq!(pass_count(&ranked[0], t, cmp), 4);
        assert_eq!(ranked[0], plain[0]);
        assert_eq!((rank[1][0], rank[1][10]), (0.421875, 0.65625));
    }
}
