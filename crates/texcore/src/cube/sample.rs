//! Direction-space cube sampling: bilinear fetch across face edges, mip chains and the GGX blur.
use super::{dir_at, dir_to_face, Cube};
use crate::image::Rgba32F;
use rayon::prelude::*;

/// Texel (`x`, `y`) of `face`; an index outside the face is re-addressed through its (extended) texel-centre
/// direction to the nearest texel of the face that direction lands on.
fn texel(c: &Cube, face: usize, x: i64, y: i64) -> [f32; 4] {
    let n = c.size as i64;
    if (0..n).contains(&x) && (0..n).contains(&y) {
        return c.faces[face].at(x as u32, y as u32);
    }
    let nf = c.size as f32;
    let (g, s, t) = dir_to_face(dir_at(face, (x as f32 + 0.5) / nf, (y as f32 + 0.5) / nf));
    let px = ((s * nf).floor() as i64).clamp(0, n - 1) as u32;
    let py = ((t * nf).floor() as i64).clamp(0, n - 1) as u32;
    c.faces[g].at(px, py)
}

/// Bilinear sample of the cube in direction `d`; neighbours past a face edge come from the adjacent face. A tap past
/// a cube corner (outside the face in both x and y) has no texel of its own: it takes the mean of the other three
/// taps, so the corner direction reads the three meeting faces in equal thirds.
pub fn fetch(c: &Cube, d: [f32; 3]) -> [f32; 4] {
    let (face, s, t) = dir_to_face(d);
    let n = c.size as f32;
    let (fx, fy) = (s * n - 0.5, t * n - 0.5);
    let (x0, y0) = (fx.floor(), fy.floor());
    let (wx, wy) = (fx - x0, fy - y0);
    let (x0, y0) = (x0 as i64, y0 as i64);
    let inside = |v: i64| (0..c.size as i64).contains(&v);
    let taps = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| {
        let (x, y) = (x0 + dx, y0 + dy);
        if inside(x) || inside(y) {
            Some(texel(c, face, x, y))
        } else {
            None
        }
    });
    let weights = [
        (1.0 - wx) * (1.0 - wy),
        wx * (1.0 - wy),
        (1.0 - wx) * wy,
        wx * wy,
    ];
    let mut out = [0.0f32; 4];
    for (i, w) in weights.into_iter().enumerate() {
        if w == 0.0 {
            continue;
        }
        let p = taps[i].unwrap_or_else(|| {
            let others = taps.iter().flatten();
            let m = others.clone().count() as f32;
            others.fold([0.0; 4], |a, p| std::array::from_fn(|k| a[k] + p[k] / m))
        });
        for k in 0..4 {
            out[k] += w * p[k];
        }
    }
    out
}

/// A `size` cube whose every texel is `f(face, x, y)`, rows in parallel.
pub fn build(size: u32, f: impl Fn(usize, u32, u32) -> [f32; 4] + Sync) -> Cube {
    Cube {
        size,
        faces: std::array::from_fn(|face| {
            let mut img = Rgba32F::new(size, size, [0.0; 4]);
            img.px
                .par_chunks_mut(size as usize)
                .enumerate()
                .for_each(|(y, row)| {
                    for (x, p) in row.iter_mut().enumerate() {
                        *p = f(face, x as u32, y as u32);
                    }
                });
            img
        }),
    }
}

/// Mean of `k` x `k` fetches spread over output texel (`x`, `y`) of `face` at `size`, each through `map` and
/// weighted by `weight(u, v)` of its face-plane position.
fn footprint_mean(
    c: &Cube,
    (face, x, y): (usize, u32, u32),
    size: u32,
    k: u32,
    map: &impl Fn([f32; 3]) -> [f32; 3],
    weight: impl Fn(f32, f32) -> f32,
) -> [f32; 4] {
    let (mut sum, mut wsum) = ([0.0f32; 4], 0.0f32);
    for j in 0..k {
        for i in 0..k {
            let s = (x as f32 + (i as f32 + 0.5) / k as f32) / size as f32;
            let t = (y as f32 + (j as f32 + 0.5) / k as f32) / size as f32;
            let w = weight(2.0 * s - 1.0, 1.0 - 2.0 * t);
            let p = fetch(c, map(dir_at(face, s, t)));
            for ch in 0..4 {
                sum[ch] += w * p[ch];
            }
            wsum += w;
        }
    }
    sum.map(|v| v / wsum)
}

/// A `size` cube whose texels are the mean of 2x2 supersampled `fetch(c, map(dir))`.
pub fn resample(c: &Cube, size: u32, map: impl Fn([f32; 3]) -> [f32; 3] + Sync) -> Cube {
    build(size, |f, x, y| {
        footprint_mean(c, (f, x, y), size, 2, &map, |_, _| 1.0)
    })
}

/// `base` and its halvings, at most `levels` long and never past 1x1. Each texel is the solid-angle-weighted mean of
/// a 4x4 grid of fetches over its footprint on the level above, so edge texels read across faces.
pub fn mip_chain(base: Cube, levels: usize) -> Vec<Cube> {
    let levels = levels
        .min(crate::dds::full_chain_len(base.size, base.size))
        .max(1);
    let mut chain = vec![base];
    while chain.len() < levels {
        let prev = chain.last().unwrap();
        let size = (prev.size / 2).max(1);
        // Texel solid angle on the unit cube is du dv / (1 + u^2 + v^2)^(3/2).
        let next = build(size, |f, x, y| {
            footprint_mean(prev, (f, x, y), size, 4, &|d| d, |u, v| {
                (1.0 + u * u + v * v).powf(-1.5)
            })
        });
        chain.push(next);
    }
    chain
}

/// The roughness of the GGX lobe [`blur`] applies: `sqrt(0.12 x amount)`, `amount` clamped to 0..=1. The constant
/// is fitted to the contrast and highlights real cubemaps kept under the Gaussian cone before it: matching the
/// half-width alone (0.22) lost over a quarter of the contrast to the lobe's tails (Note NU6).
pub fn blur_roughness(amount: f64) -> f32 {
    (0.12 * amount.clamp(0.0, 1.0)).sqrt() as f32
}

/// A GGX lobe at roughness [`blur_roughness`], which keeps about the contrast of the Gaussian cone it
/// replaced (Note NU6). `amount` 0, negative or NaN returns the input.
pub fn blur(c: Cube, amount: f64) -> Cube {
    if amount.is_nan() || amount <= 0.0 {
        return c;
    }
    super::ggx::prefilter_cube(c, blur_roughness(amount))
}

#[cfg(test)]
mod tests {
    use super::*;

    use build as cube_from;

    /// The face texel across the edge from border texel (`x`, `y`) of `face`: one texel further out, re-addressed.
    fn across(c: &Cube, face: usize, x: i32, y: i32) -> [f32; 4] {
        let n = c.size as f32;
        let (g, s, t) = dir_to_face(dir_at(face, (x as f32 + 0.5) / n, (y as f32 + 0.5) / n));
        let px = ((s * n) as i32).clamp(0, c.size as i32 - 1) as u32;
        let py = ((t * n) as i32).clamp(0, c.size as i32 - 1) as u32;
        c.faces[g].at(px, py)
    }

    fn max_diff(a: [f32; 4], b: [f32; 4]) -> f32 {
        (0..4).map(|k| (a[k] - b[k]).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn dir_to_face_inverts_dir_at() {
        // Off-edge points: on an edge the tie rule picks one of two valid faces.
        let pts = [0.1f32, 0.5, 0.9];
        for f in 0..6 {
            for &s in &pts {
                for &t in &pts {
                    let (g, s2, t2) = dir_to_face(dir_at(f, s, t));
                    assert_eq!(g, f, "face {f} s {s} t {t}");
                    assert!(
                        (s2 - s).abs() < 1e-5 && (t2 - t).abs() < 1e-5,
                        "face {f}: ({s},{t}) -> ({s2},{t2})"
                    );
                }
            }
        }
    }

    #[test]
    fn fetch_crosses_face_edges() {
        let c = cube_from(8, |f, _, _| [f as f32; 4]);
        let r = 0.5f32.sqrt();
        let v = fetch(&c, [r, r, 0.0]);
        assert!(v.iter().all(|&x| (x - 1.0).abs() < 1e-4), "{v:?}");
    }

    #[test]
    fn fetch_at_a_corner_reads_three_faces_in_thirds() {
        let r = 1.0 / 3f32.sqrt();
        // (corner direction, the three faces meeting there)
        for (d, faces) in [([r, r, r], [0, 2, 4]), ([-r, r, -r], [1, 2, 5])] {
            let c = cube_from(8, |f, _, _| {
                let mut p = [0.0; 4];
                if let Some(k) = faces.iter().position(|&g| g == f) {
                    p[k] = 1.0;
                }
                p
            });
            let v = fetch(&c, d);
            assert!(
                v[..3].iter().all(|&x| (x - 1.0 / 3.0).abs() < 1e-3),
                "{d:?}: {v:?}"
            );
        }
    }

    #[test]
    fn zero_direction_is_the_pos_x_centre() {
        assert_eq!(dir_to_face([0.0; 3]), (0, 0.5, 0.5));
    }

    #[test]
    fn mip_chain_reaches_1x1_on_every_face() {
        let chain = mip_chain(cube_from(32, |_, _, _| [0.5; 4]), 99);
        let sizes: Vec<u32> = chain.iter().map(|c| c.size).collect();
        assert_eq!(sizes, [32, 16, 8, 4, 2, 1]);
        for c in &chain {
            assert!(c
                .faces
                .iter()
                .all(|f| f.width == c.size && f.height == c.size));
        }
    }

    #[test]
    fn mips_keep_the_mean_of_a_constant_cube() {
        let k = [0.3, 0.6, 0.9, 1.0];
        for c in mip_chain(cube_from(16, |_, _, _| k), 99) {
            for f in &c.faces {
                assert!(
                    f.px.iter().all(|p| max_diff(*p, k) < 1e-5),
                    "size {}",
                    c.size
                );
            }
        }
    }

    #[test]
    fn last_mip_pos_x_is_the_average_around_pos_x() {
        let c = cube_from(16, |f, _, _| {
            if f == 0 {
                [1.0, 0.0, 0.0, 1.0]
            } else {
                [0.0, 0.0, 1.0, 1.0]
            }
        });
        let chain = mip_chain(c, 99);
        let p = chain.last().unwrap().faces[0].at(0, 0);
        assert!(p[0] > p[2] && p[2] > 0.0 && p[0] < 1.0, "{p:?}");
    }

    #[test]
    fn adjacent_edges_match_at_every_level() {
        let c = cube_from(64, |f, x, y| {
            let d = crate::cube::cube_dir(f, x, y, 64);
            [0.5 + 0.5 * d[0], 0.5 + 0.5 * d[1], 0.5 + 0.5 * d[2], 1.0]
        });
        for lvl in mip_chain(c, 99) {
            let n = lvl.size as i32;
            for f in 0..6 {
                for i in 0..n {
                    // (border texel, inward neighbour, one step outward) for each of the four edges
                    for ((bx, by), (ix, iy), (ox, oy)) in [
                        ((i, 0), (i, 1), (i, -1)),
                        ((i, n - 1), (i, n - 2), (i, n)),
                        ((0, i), (1, i), (-1, i)),
                        ((n - 1, i), (n - 2, i), (n, i)),
                    ] {
                        let a = lvl.faces[f].at(bx as u32, by as u32);
                        let b = across(&lvl, f, ox, oy);
                        let jump = max_diff(a, b);
                        // The brief's flat 0.02 only where texels are small enough to allow it (Note DS3).
                        if n >= 32 {
                            assert!(
                                jump < 0.02,
                                "size {n} face {f} edge texel ({bx},{by}): {jump}"
                            );
                        }
                        if n >= 2 {
                            // Coarse levels: the seam jump is no larger than the in-face step next to it.
                            let step = max_diff(a, lvl.faces[f].at(ix as u32, iy as u32));
                            assert!(
                                jump < step + 0.02,
                                "size {n} face {f} ({bx},{by}): jump {jump} step {step}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// Arrow-like cube: six distinct but muted face colours, a white band on rows 0..n/8 and a black band on columns
    /// 0..n/8. Not Task 5's saturated `arrow_faces`: a 45-degree cone mixes saturated neighbours into each face and
    /// raises its std-dev, so swapping that helper in needs a new criterion (Note DS3).
    fn arrow_cube(n: u32) -> Cube {
        cube_from(n, |f, x, y| {
            if y < n / 8 {
                [1.0; 4]
            } else if x < n / 8 {
                [0.0, 0.0, 0.0, 1.0]
            } else {
                let g = 0.4 + 0.04 * f as f32;
                [g, g + 0.01, g + 0.02, 1.0]
            }
        })
    }

    fn face_std(img: &Rgba32F) -> f32 {
        (0..3)
            .map(|k| {
                let n = img.px.len() as f32;
                let mean = img.px.iter().map(|p| p[k]).sum::<f32>() / n;
                (img.px.iter().map(|p| (p[k] - mean).powi(2)).sum::<f32>() / n).sqrt()
            })
            .sum::<f32>()
            / 3.0
    }

    #[test]
    fn blur_zero_and_nan_are_identity_and_blur_one_flattens() {
        let c = arrow_cube(32);
        assert_eq!(blur(c.clone(), 0.0), c);
        assert_eq!(blur(c.clone(), f64::NAN), c);
        let b = blur(c.clone(), 1.0);
        for f in 0..6 {
            let (before, after) = (face_std(&c.faces[f]), face_std(&b.faces[f]));
            eprintln!("face {f}: std ratio {}", after / before);
            assert!(after < before / 2.0, "face {f}: {before} -> {after}");
        }
    }

    #[test]
    fn a_constant_cube_stays_constant_under_blur() {
        let k = [0.25, 0.5, 0.75, 1.0];
        let c = cube_from(8, |_, _, _| k);
        let b = blur(c.clone(), 0.5);
        for face in &b.faces {
            for p in &face.px {
                for ch in 0..4 {
                    assert!((p[ch] - k[ch]).abs() < 1e-5, "{p:?}");
                }
            }
        }
    }

    /// Not a hard zero: the limit is the source, reached continuously (no cutoff). An alternating-column cube
    /// shows a corrupt LOD at once.
    #[test]
    fn a_near_zero_blur_is_finite_and_stays_at_the_source() {
        let c = cube_from(16, |f, x, y| {
            let v = ((f as u32 * 31 + x * 7 + y * 13) % 17) as f32 / 4.0;
            [v, 4.0 - v, v * 0.5, 0.25]
        });
        for amount in [1e-7, 1e-23, f64::MIN_POSITIVE] {
            let b = blur(c.clone(), amount);
            for (p, q) in b
                .faces
                .iter()
                .flat_map(|f| &f.px)
                .zip(c.faces.iter().flat_map(|f| &f.px))
            {
                for k in 0..4 {
                    assert!(
                        (p[k] - q[k]).abs() < 1e-3,
                        "amount {amount}: {p:?} vs {q:?}"
                    );
                }
            }
        }
    }

    /// Review case: a lobe far narrower than a texel, at a size where `a2 - 1` rounded to -1 in f32, the sample
    /// directions collapsed and neighbouring texels read mip 0 and mip 2 (red 0.51 against 1.00). Texels of one
    /// colour next to each other must read alike.
    #[test]
    fn a_blur_far_below_a_texel_reads_neighbouring_columns_alike() {
        let n = 2048;
        let c = cube_from(n, |_, x, _| {
            if x % 2 == 0 {
                [1.0; 4]
            } else {
                [0.0, 0.0, 0.0, 1.0]
            }
        });
        let b = blur(c.clone(), 0.0008 * 0.22 / 0.12);
        let face = &b.faces[0];
        let mut worst = 0.0f32;
        for y in (0..n).step_by(97) {
            for x in 0..n - 2 {
                worst = worst.max((face.at(x, y)[0] - face.at(x + 2, y)[0]).abs());
            }
        }
        assert!(
            worst < 0.02,
            "neighbouring same-colour texels differ by {worst}"
        );
    }

    /// The jump a narrow-lobe cutoff made at face borders: one white corner texel, blur either side of 0.636, where a
    /// quarter-texel cutoff on a 4 px face fell.
    #[test]
    fn a_small_blur_changes_the_result_continuously() {
        let c = cube_from(4, |f, x, y| {
            if (f, x, y) == (0, 0, 0) {
                [1.0; 4]
            } else {
                [0.0, 0.0, 0.0, 1.0]
            }
        });
        let (a, b) = (blur(c.clone(), 0.63), blur(c.clone(), 0.64));
        let (pa, pb) = (a.faces[0].at(0, 0)[0], b.faces[0].at(0, 0)[0]);
        assert!((pa - pb).abs() < 0.05, "{pa} vs {pb}");
    }

    /// Review case: exposed linear content beside black at a blur far below a texel. The f32 direction lookup
    /// lands about 6e-5 texel off-centre, which read red 16 into the black neighbour.
    #[test]
    fn a_tiny_blur_keeps_black_beside_an_exposed_texel_black() {
        let n = 1024;
        let c = cube_from(n, |f, x, y| {
            if (f, x, y) == (0, 1, 2) {
                [1024.0; 4]
            } else {
                [0.0, 0.0, 0.0, 1.0]
            }
        });
        let b = blur(c.clone(), 1e-12);
        let face = &b.faces[0];
        for (x, y) in [(2, 2), (0, 2), (1, 1), (1, 3)] {
            assert_eq!(face.at(x, y)[0], 0.0, "({x}, {y})");
        }
        assert_eq!(face.at(1, 2)[0], 1024.0);
    }

    /// Review I1: a tap that snapped to the texel centre inside a fixed radius made the black neighbour of an exposed
    /// texel jump from code 0 to 255 within one step of the blur. Swept across the whole transition from
    /// the exact centre to the true tap, the neighbour's 8-bit code moves by at most 1 a step.
    #[test]
    fn a_tiny_blur_brightens_the_neighbour_of_an_exposed_texel_continuously() {
        let c = cube_from(4, |f, x, y| {
            if (f, x, y) == (0, 1, 2) {
                [65536.0, 0.0, 0.0, 1.0]
            } else {
                [0.0, 0.0, 0.0, 1.0]
            }
        });
        let code = |amount: f64| {
            (blur(c.clone(), amount).faces[0].at(1, 1)[0].clamp(0.0, 1.0) * 255.0).round() as i32
        };
        let (lo, hi, steps) = (3.6e-5, 2.2e-4, 4000);
        let mut prev = code(lo);
        let first = prev;
        for i in 1..=steps {
            let amount = lo + (hi - lo) * i as f64 / steps as f64;
            let now = code(amount);
            assert!(
                (now - prev).abs() <= 1,
                "blur {amount}: code {prev} -> {now}"
            );
            prev = now;
        }
        assert_eq!(
            (first, prev),
            (0, 255),
            "the sweep spans the whole transition"
        );
    }

    #[test]
    fn blur_keeps_alpha_like_the_gaussian_did() {
        let a = 64.0 / 255.0;
        let c = cube_from(16, |_, _, _| [0.3, 0.6, 0.9, a]);
        let b = blur(c.clone(), 0.6);
        for p in b.faces.iter().flat_map(|f| &f.px) {
            assert!((p[3] - a).abs() < 1e-5, "{p:?}");
        }
    }

    #[test]
    fn blur_roughness_matches_the_hand_values() {
        for (amount, want) in [
            (0.25, 0.03f64.sqrt()),
            (1.0, 0.12f64.sqrt()),
            (4.0, 0.12f64.sqrt()),
            (0.1, 0.012f64.sqrt()),
        ] {
            let got = blur_roughness(amount);
            assert!(
                (got as f64 - want).abs() < 1e-6,
                "{amount}: {got} vs {want}"
            );
        }
    }

    /// A dark gradient with a bright 2 to 8 degree light on each face: the content a cubemap's reflections live on.
    fn lights(size: u32) -> Cube {
        cube_from(size, |f, x, y| {
            let d = super::super::cube_dir(f, x, y, size);
            let lit = (0..6).any(|k| {
                let at = dir_at(k, 0.3 + 0.08 * k as f32, 0.62 - 0.07 * k as f32);
                let dot = d[0] * at[0] + d[1] * at[1] + d[2] * at[2];
                dot > ((2.0 + 1.2 * k as f32).to_radians()).cos()
            });
            let v = if lit { 1.0 } else { 0.05 + 0.04 * d[2] };
            [v, v, v, 1.0]
        })
    }

    /// The calibration of Note NU6: a blurred cube keeps the contrast the Gaussian cone before it kept (its measured
    /// standard deviation over the source's), within 12%.
    #[test]
    fn the_blur_keeps_the_contrast_of_the_old_gaussian() {
        let std = |c: &Cube| c.faces.iter().map(face_std).sum::<f32>();
        for (style, size, amount, old) in OLD_CONTRAST {
            let c = lights(size);
            let got = std(&blur(c.clone(), amount)) / std(&c);
            eprintln!("{style}: {got:.4} against {old}");
            assert!(
                (got - old).abs() < 0.12 * old,
                "{style}: {got} against {old}"
            );
        }
    }
    const OLD_CONTRAST: [(&str, u32, f64, f32); 4] = [
        ("vanilla_metal", 32, 0.6, 0.2975),
        ("room", 128, 0.35, 0.4340),
        ("eye", 256, 0.35, 0.4340),
        ("hd", 512, 0.1, 0.7852),
    ];

    #[test]
    fn blur_is_the_ggx_prefilter_at_the_mapped_roughness() {
        let c = arrow_cube(32);
        let want = super::super::ggx::prefilter_cube(c.clone(), blur_roughness(0.35));
        assert_eq!(blur(c.clone(), 0.35), want);
    }
}
