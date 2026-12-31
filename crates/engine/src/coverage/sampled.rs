//! Coverage at the bilinear sample positions of mip_metrics (Note XD).
use super::{
    clear_of_threshold, code8, coverage_fraction, eligible_indices, first_float_with_code,
    first_passing_code, rank_order, remapped, resample_alpha, unit_alpha, CoverageRank, Profile,
    Rgba32F, EDGE_MARGIN_CODES,
};
use crate::config::{ColorContent, CoverageTarget, MipEdge};
use crate::filter::AxisEdge;
use crate::mips::resolve_edges;
use crate::ops::{domain_for, srgb_to_linear, Domain};
use rayon::prelude::*;

pub(crate) type Edges = (AxisEdge, AxisEdge);

/// Four offsets between adjacent texel centres on each axis are 1, 3, 5 and 7 eighths.
/// The integer numerator is in 64ths of a code. Half a code rounds up.
fn cell(a: u8, b: u8, c: u8, d: u8, cut: i32) -> u64 {
    if i32::from(a.min(b).min(c).min(d)) >= cut {
        return 16;
    }
    if i32::from(a.max(b).max(c).max(d)) < cut {
        return 0;
    }
    let [a, b, c, d] = [a, b, c, d].map(i32::from);
    let mut hits = 0;
    for y in [1, 3, 5, 7] {
        let l = a * (8 - y) + c * y;
        let r = b * (8 - y) + d * y;
        for x in [1, 3, 5, 7] {
            hits += u64::from(l * (8 - x) + r * x >= 64 * cut - 32);
        }
    }
    hits
}

fn fraction(codes: &[u8], width: usize, (ex, ey): Edges, cut: i32) -> f64 {
    if codes.is_empty() {
        return 0.;
    }
    let height = codes.len() / width;
    // At a clamped edge each repeated centre contributes only half a cell.
    let row = |y: usize| {
        let line = |y: usize| &codes[y * width..(y + 1) * width];
        let across = |top: &[u8], bottom: &[u8]| {
            let last = width - 1;
            let mut hits = match ex {
                AxisEdge::Wrap => cell(top[last], top[0], bottom[last], bottom[0], cut),
                AxisEdge::Clamp => {
                    (cell(top[0], top[0], bottom[0], bottom[0], cut)
                        + cell(top[last], top[last], bottom[last], bottom[last], cut))
                        / 2
                }
            };
            for (t, b) in top.windows(2).zip(bottom.windows(2)) {
                hits += cell(t[0], t[1], b[0], b[1], cut);
            }
            hits
        };
        let t = line(y);
        if y + 1 < height {
            across(t, line(y + 1))
        } else if ey == AxisEdge::Wrap {
            across(t, line(0))
        } else {
            (across(t, t) + across(line(0), line(0))) / 2
        }
    };
    let hits: u64 = if codes.len() >= 16384 {
        (0..height).into_par_iter().map(row).sum()
    } else {
        (0..height).map(row).sum()
    };
    hits as f64 / (16. * codes.len() as f64)
}

fn cutoff(p: &Profile) -> i32 {
    first_passing_code(p.alpha.threshold, p.alpha.compare).map_or(256, i32::from)
}

pub(crate) fn decoded_edges(px: &[[u8; 4]], w: u32, h: u32, p: &Profile) -> Edges {
    // Standalone validation has no prepared chain. Only auto needs the decoded RGB seam.
    match p.mips.edge {
        MipEdge::Clamp => (AxisEdge::Clamp, AxisEdge::Clamp),
        MipEdge::Wrap => (AxisEdge::Wrap, AxisEdge::Wrap),
        MipEdge::Auto => {
            // Match the working RGB domain of preprocess_with before comparing seam differences.
            let decode = p.color.content == ColorContent::Srgb
                && matches!(
                    domain_for(p),
                    Domain::LinearLight | Domain::Hdr | Domain::HdrSrgb
                );
            let working = |q: &[u8; 4]| {
                let mut pixel = q.map(|v| f32::from(v) / 255.);
                if decode {
                    for c in &mut pixel[..3] {
                        *c = srgb_to_linear(*c);
                    }
                }
                pixel
            };
            resolve_edges(
                &Rgba32F {
                    width: w,
                    height: h,
                    px: px.iter().map(working).collect(),
                },
                p,
            )
        }
    }
}

pub(crate) fn decoded_fraction(px: &[[u8; 4]], width: u32, p: &Profile, edges: Edges) -> f64 {
    let codes: Vec<_> = px.iter().map(|q| q[3]).collect();
    fraction(&codes, width as usize, edges, cutoff(p))
}

fn stored(a: f32, cut: i32, binary: bool) -> u8 {
    let c = code8(a);
    if binary {
        u8::from(i32::from(c) >= cut) * 255
    } else {
        c
    }
}

pub(crate) fn reference(level: &Rgba32F, p: &Profile) -> f64 {
    let alpha = level.px.iter().map(|q| q[3]);
    if p.mips.coverage_target == CoverageTarget::Texels {
        return coverage_fraction(alpha, p.alpha.threshold, p.alpha.compare);
    }
    let (cut, binary) = (cutoff(p), p.bc1_one_bit_alpha());
    let codes: Vec<_> = alpha.map(|a| stored(a, cut, binary)).collect();
    fraction(&codes, level.width as usize, resolve_edges(level, p), cut)
}

pub(super) fn fit(chain: &mut [Rgba32F], p: &Profile, source: Option<f64>) -> Option<f64> {
    let (base, rest) = chain.split_first_mut()?;
    // Even a lone, unresized mip can drift in the encoder. Validation needs its reference.
    let target = source.unwrap_or_else(|| reference(base, p));
    if rest.is_empty() && source.is_none() {
        return Some(target);
    }
    let edges = resolve_edges(base, p);
    let ranked = p.mips.coverage_rank == CoverageRank::Tent;
    // The tent must see the unfitted base even when HR6 fits mip 0.
    for level in rest {
        let rank =
            ranked.then(|| resample_alpha(base, (level.width, level.height), edges.0, edges.1));
        solve(level, p, target, edges, rank.as_deref());
    }
    if source.is_some() {
        solve(base, p, target, edges, None);
    }
    Some(target)
}

/// One margin-only trial plus at most eleven ranked trials. Apart from the box fit
/// at its original count, positive k gives nested pass sets. Both remap extrema can only decrease,
/// so the real-valued remap can only rise. Keep the best observation even on a plateau
/// or rounding reversal. A tie favours the untouched shape, then the first trial.
fn solve(level: &mut Rgba32F, p: &Profile, target: f64, edges: Edges, rank: Option<&[f32]>) {
    let (threshold, compare) = (p.alpha.threshold, p.alpha.compare);
    let Some(c @ 1..) = first_passing_code(threshold, compare) else {
        return;
    };
    let cut = i32::from(c);
    let binary = p.bc1_one_bit_alpha();
    let t_pass = first_float_with_code(c.saturating_add(EDGE_MARGIN_CODES));
    let t_fail = first_float_with_code(c.saturating_sub(EDGE_MARGIN_CODES).max(1)).next_down();
    let width = level.width;
    let w: Vec<_> = level.px.iter().map(|q| unit_alpha(q[3])).collect();
    clear_of_threshold(level, t_pass, t_fail, threshold, compare);
    let mut codes: Vec<_> = level.px.iter().map(|q| stored(q[3], cut, binary)).collect();
    let mut best = (fraction(&codes, width as usize, edges, cut) - target).abs();
    if best == 0. {
        return;
    }
    // Box at the original count has the same result as k=0. Keep that discontinuity out of the bracket.
    let skip = if p.mips.coverage_rank == CoverageRank::Box {
        codes.iter().filter(|&&v| v >= c).count()
    } else {
        0
    };
    let r = rank.unwrap_or(&w);
    let mut order = eligible_indices(&w);
    let mut pass = vec![false; w.len()];
    let mut prev = 0;
    let (mut lo, mut hi) = (0, order.len() + 1);
    let mut k = ((target * w.len() as f64).round() as usize).clamp(1, hi);
    let (mut low_share, mut high_share) = (0., 1.);
    for step in 0..11 {
        if hi <= lo + 1 {
            break;
        }
        k = k.clamp(lo + 1, hi - 1);
        if k == skip {
            if k + 1 < hi {
                k += 1;
            } else if k > lo + 1 {
                k -= 1;
            } else {
                break;
            }
        }
        // The previous partitions already put [0,lo) inside and [hi,n) outside.
        let end = hi.min(order.len());
        if k < end {
            order[lo..end].select_nth_unstable_by(k - lo, |&i, &j| rank_order(&w, r, width, i, j));
        }
        for &i in &order[k.min(prev)..k.max(prev)] {
            pass[i] = k > prev;
        }
        prev = k;
        let (min_pass, max_fail) = w
            .par_iter()
            .zip(&pass)
            .with_min_len(16384)
            .map(|(&a, &yes)| if yes { (a, 0.) } else { (1., a) })
            .reduce(|| (1., 0.), |(a, b), (x, y)| (a.min(x), b.max(y)));
        let value = |i: usize| remapped(w[i], pass[i], min_pass, max_fail, t_pass, t_fail);
        codes
            .par_iter_mut()
            .with_min_len(16384)
            .enumerate()
            .for_each(|(i, v)| *v = stored(value(i), cut, binary));
        let share = fraction(&codes, width as usize, edges, cut);
        let error = (share - target).abs();
        if error < best {
            best = error;
            level
                .px
                .par_iter_mut()
                .with_min_len(16384)
                .enumerate()
                .for_each(|(i, q)| q[3] = value(i));
            if error == 0. {
                break;
            }
        }
        if share < target {
            lo = k;
            low_share = share;
        } else {
            hi = k;
            high_share = share;
        }
        // Interpolate near the expected count, bisect every third step to escape flat stretches.
        let t = if step % 3 == 2 {
            0.5
        } else {
            (target - low_share) / (high_share - low_share)
        };
        k = lo + (t * (hi - lo) as f64).round() as usize;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AlphaCompare;

    #[test]
    fn grid_matches_the_harness_including_single_axes_and_half_codes() {
        for (w, h) in [(1, 17), (13, 1), (11, 9), (128, 129)] {
            let codes: Vec<_> = (0..w * h).map(|i| (i * 73 + i / 5) as u8).collect();
            for cut in [1, 4, 127, 128, 254, 255] {
                let expected =
                    crate::mip_metrics::bilinear_coverage(&codes, w, h, cut, AlphaCompare::Ge);
                assert_eq!(
                    fraction(
                        &codes,
                        w as usize,
                        (AxisEdge::Wrap, AxisEdge::Wrap),
                        cut.into()
                    ),
                    expected
                );
            }
        }
    }

    #[test]
    fn auto_follows_the_mesh_per_axis_even_below_four_texels() {
        let mut p = crate::ops::tests::cutout_profile();
        p.alpha.threshold = 4;
        p.mips.coverage_target = CoverageTarget::Sampled;
        p.mips.edge = MipEdge::Auto;
        let mut row = Rgba32F::new(2, 1, [0.; 4]);
        let mut column = Rgba32F::new(1, 2, [0.; 4]);
        row.px[1][3] = 4. / 255.;
        column.px[1][3] = 4. / 255.;
        for (u, v, horizontal, vertical) in [(false, true, 0.375, 0.25), (true, false, 0.25, 0.375)]
        {
            p.edge_evidence = Some(crate::edge_evidence::EdgeEvidence {
                u_wrap: Some(u),
                v_wrap: Some(v),
            });
            assert_eq!(reference(&row, &p), horizontal);
            assert_eq!(reference(&column, &p), vertical);
        }
    }

    #[test]
    fn unattainable_target_keeps_the_closest_candidate_and_never_raises_zero() {
        let mut p = crate::ops::tests::cutout_profile();
        p.mips.coverage_target = CoverageTarget::Sampled;
        let mut img = Rgba32F::new(4, 1, [0.; 4]);
        img.px[2][3] = 0.1;
        img.px[1][3] = 0.1;
        let mut chain = [img.clone()];
        fit(&mut chain, &p, Some(0.));
        assert_eq!(chain[0], img);
        // At 30% texel rounding picks one. Both positives must pass to get
        // the closest sampled share (25%), with both zeros untouched.
        fit(&mut chain, &p, Some(0.3));
        assert_eq!(reference(&chain[0], &p), 0.25);
        assert_eq!(
            chain[0].px.iter().map(|q| code8(q[3])).collect::<Vec<_>>(),
            [0, 130, 130, 0]
        );

        // At 100% even the two passing texels cannot cover the zeros.
        // The margin-only candidate covers more than remapping both to 130.
        img.px[1][3] = 0.9;
        img.px[2][3] = 0.9;
        chain[0] = img.clone();
        fit(&mut chain, &p, Some(1.));
        assert_eq!(chain[0], img);
    }
}
