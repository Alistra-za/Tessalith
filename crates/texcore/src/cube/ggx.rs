//! CS's specular irradiance chain (SpecularIrradianceCS.hlsl) on a [`Cube`]: a port of render3d's `hdri` chain with
//! every f32 operation in the same order (Note NU4). render3d keeps its own copy.
use super::{cube_dir, dir_at, sample, Cube};
use crate::image::Rgba32F;
use std::f32::consts::{PI, TAU};

/// Unit direction of texel `(x, y)` of a face of `n` texels: the function a chain is driven by.
pub type DirFn<'a> = &'a (dyn Fn(usize, u32, u32, u32) -> [f32; 3] + Sync);

/// CS's getSamplingVector takes the texel's corner (`ThreadID / size`, no + 0.5), Note GM2. render3d's chain uses it;
/// [`specular_chain`] and [`prefilter_cube`] use texel centres so a blurred mip 0 does not shift half a texel.
pub fn corner_dir(face: usize, x: u32, y: u32, n: u32) -> [f32; 3] {
    dir_at(face, x as f32 / n as f32, y as f32 / n as f32)
}

/// 2x2 box mips of one `size`² face down to 1x1, mip 0 included (render3d's `hdri::mip_chain`). Panics unless
/// `size` is a power of two and `face` holds `size`² texels. Note NU4.
pub fn box_face_chain(face: &[[f32; 4]], size: u32) -> Vec<Vec<[f32; 4]>> {
    let mut n = size as usize;
    assert!(
        size.is_power_of_two() && n * n == face.len(),
        "box chain: {} texels for a {size}² face (the size must be a power of two)",
        face.len()
    );
    let mut out = vec![face.to_vec()];
    while n > 1 {
        let (prev, h) = (out.last().expect("mip 0"), n / 2);
        let next = (0..h * h)
            .map(|i| {
                let (x, y) = (i % h * 2, i / h * 2);
                let (a, b, c, d) = (
                    prev[y * n + x],
                    prev[y * n + x + 1],
                    prev[(y + 1) * n + x],
                    prev[(y + 1) * n + x + 1],
                );
                std::array::from_fn(|k| (a[k] + b[k] + c[k] + d[k]) * 0.25)
            })
            .collect();
        out.push(next);
        n = h;
    }
    out
}

/// [`box_face_chain`] of each face, as cubes (the source of [`specular_chain`]). Panics unless `base.size` is a power
/// of two (a face buffer of another length panics too). Named apart from `sample::mip_chain`, the solid-angle chain. Note NU4.
pub fn box_chain(base: &Cube) -> Vec<Cube> {
    let faces: Vec<_> = base
        .faces
        .iter()
        .map(|f| box_face_chain(&f.px, base.size))
        .collect();
    (0..faces[0].len())
        .map(|l| {
            let n = base.size >> l;
            Cube {
                size: n,
                faces: std::array::from_fn(|f| Rgba32F {
                    width: n,
                    height: n,
                    px: faces[f][l].clone(),
                }),
            }
        })
        .collect()
}

/// CS's specular irradiance chain (Dynamic Cubemaps, SpecularIrradianceCS.hlsl): mip 0 as given, mip L the GGX
/// prefilter of the cube at roughness L / (levels − 1) (L/8 at 256², which Lighting.hlsl reads back as
/// `level = roughness × 8`), 16 Hammersley samples with mip-filtered importance sampling from the [`box_chain`], at
/// texel centres. A box chain alone kept bright lights sharp at the rough mips: oily streaks on rough skin (owner
/// 2026-11-02). Panics unless `base.size` is a power of two. Note NU4.
pub fn specular_chain(base: &Cube) -> Vec<Cube> {
    specular_chain_with(base, &cube_dir)
}

/// [`specular_chain`] with its own texel direction, e.g. [`corner_dir`] for render3d's chain.
pub fn specular_chain_with(base: &Cube, dir: DirFn) -> Vec<Cube> {
    let src = box_chain(base);
    // Solid angle of one mip-0 texel.
    let wt = 4.0 * PI / (6 * base.size * base.size) as f32;
    let last = src.len() - 1;
    let mut out = vec![base.clone()];
    for l in 1..=last {
        let r = l as f32 / last as f32;
        out.push(sample::build(base.size >> l, |f, x, y| {
            let n = base.size >> l;
            prefilter(&src, dir(f, x, y, n), r, wt)
        }));
    }
    out
}

/// One level at `roughness` at the base's size, texel centres, any face size: [`specular_chain`]'s prefilter with
/// `sample::mip_chain` as its source, which also takes a size that is no power of two. Alpha goes through the same
/// lobe as colour (an `rgba8` cube may carry data in it). Roughness 0 (or NaN) returns the base. The source mips sum
/// f32 taps, so values must stay far below `f32::MAX` (the engine clamps cube RGB to the half-float range first, Note
/// NU6). Note NU4.
pub fn prefilter_cube(base: &Cube, roughness: f32) -> Cube {
    prefilter_cube_with(base, roughness, 1.0)
}

/// [`prefilter_cube`] with the source-mip bias (CS adds 1 to the mip its PDF picks).
pub(crate) fn prefilter_cube_with(base: &Cube, roughness: f32, lod_bias: f64) -> Cube {
    if roughness.is_nan() || roughness <= 0.0 {
        return base.clone();
    }
    let levels = crate::dds::full_chain_len(base.size, base.size);
    let src = sample::mip_chain(base.clone(), levels);
    let wt = 4.0 * std::f64::consts::PI / (6 * base.size as u64 * base.size as u64) as f64;
    // A tap closer than half a thousandth of the smallest texel (a third of the mean angle) to the texel's centre
    // reads that texel exactly, and blends into the true tap by a thousandth: the f32 direction lookup is off-centre
    // by up to about 1e-4 texel, which an exposed neighbour turns into a visible error at a blur far narrower than a
    // texel.
    let snap = 1e-3 * std::f64::consts::FRAC_PI_2 / base.size as f64 / 3.0;
    let taps = lobe_taps(roughness as f64, wt, lod_bias, snap);
    sample::build(base.size, |f, x, y| {
        lobe(
            &src,
            cube_dir(f, x, y, base.size),
            &taps,
            base.faces[f].at(x, y),
        )
    })
}

/// One importance sample of the lobe, the same at every texel: its angle terms about the texel's direction, its
/// source mip and its weight against the texel centre.
struct Tap {
    sp: f64,
    cp: f64,
    cos_li: f64,
    k: f64,
    raw: f64,
    w: f64,
}

/// The lobe's samples, in f64 and in forms that hold as the roughness goes to 0: with `u` the Hammersley
/// coordinate, `sin^2 = a2 u / (1 - u + a2 u)` and `cos^2 = (1 - u) / (1 - u + a2 u)` avoid `a2 - 1` (which rounds
/// to -1 below `a2` of about 6e-8 in f32), the reflected direction is built from the angle-doubling terms rather
/// than `2 (n.h) h - n`, and the PDF's LOD uses `(d / alpha)^2` so `alpha^4` never underflows. The mip clamps to 0
/// smoothly as the roughness falls, so the limit is the source texel itself.
fn lobe_taps(r: f64, wt: f64, lod_bias: f64, snap: f64) -> Vec<Tap> {
    const SAMPLES: u32 = 16;
    let alpha = r * r;
    let a2 = alpha * alpha;
    let mut taps = Vec::with_capacity(SAMPLES as usize);
    for i in 0..SAMPLES {
        let (u1, u2) = (
            f64::from(i) / f64::from(SAMPLES),
            f64::from(i.reverse_bits()) * 2.328_306_436_538_696_3e-10,
        );
        let den = 1.0 - u2 + a2 * u2;
        let (sin2, cos2) = (a2 * u2 / den, (1.0 - u2) / den);
        let (sin_t, cos_t) = (sin2.sqrt(), cos2.sqrt());
        let (sp, cp) = (std::f64::consts::TAU * u1).sin_cos();
        let cos_li = 1.0 - 2.0 * sin2;
        if cos_li <= 0.0 {
            continue;
        }
        let k = 2.0 * cos_t * sin_t;
        // pdf = a2 / (pi d^2) / 4 with d = sin^2 + a2 cos^2; ws = 1 / (SAMPLES pdf) = 4 pi (d / alpha)^2 / SAMPLES.
        let d = sin2 + a2 * cos2;
        let ws = 4.0 * std::f64::consts::PI * (d / alpha).powi(2) / f64::from(SAMPLES);
        let raw = 0.5 * (ws / wt).log2() + lod_bias;
        // Weight of the true tap against the texel centre: 0 within half the snap radius, rising linearly to 1 at
        // it, so the result is continuous in the blur (a hard snap jumped a full 8-bit step beside an exposed texel).
        let w = if raw <= 0.0 {
            (2.0 * k.atan2(cos_li) / snap - 1.0).clamp(0.0, 1.0)
        } else {
            1.0
        };
        taps.push(Tap {
            sp,
            cp,
            cos_li,
            k,
            raw,
            w,
        });
    }
    taps
}

/// One texel of the one-roughness prefilter: the [`lobe_taps`] about direction `n`.
fn lobe(src: &[Cube], n: [f32; 3], taps: &[Tap], centre: [f32; 4]) -> [f32; 4] {
    let n = n.map(f64::from);
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let unit = |v: [f64; 3]| v.map(|c| c / dot(v, v).sqrt());
    let t = cross(n, [0.0, 1.0, 0.0]);
    let t = unit(if dot(t, t) < 1e-5 {
        cross(n, [1.0, 0.0, 0.0])
    } else {
        t
    });
    let s = unit(cross(n, t));
    let last = src.len() - 1;
    let centre = centre.map(f64::from);
    let (mut sum, mut weight) = ([0.0f64; 4], 0.0f64);
    for &Tap {
        sp,
        cp,
        cos_li,
        k,
        raw,
        w,
    } in taps
    {
        let tap: [f64; 4] = if w == 0.0 {
            centre
        } else {
            let li: [f64; 3] = std::array::from_fn(|j| cos_li * n[j] + k * (s[j] * cp + t[j] * sp));
            let mip = raw.clamp(0.0, last as f64);
            let lo = mip.floor() as usize;
            let li32 = li.map(|v| v as f32);
            let a = sample::fetch(&src[lo], li32);
            let fr = mip - lo as f64;
            let fetched: [f64; 4] = if fr == 0.0 {
                a.map(f64::from)
            } else {
                let b = sample::fetch(&src[(lo + 1).min(last)], li32);
                std::array::from_fn(|c| f64::from(a[c]) + (f64::from(b[c]) - f64::from(a[c])) * fr)
            };
            if w == 1.0 {
                fetched
            } else {
                std::array::from_fn(|c| centre[c] + (fetched[c] - centre[c]) * w)
            }
        };
        for c in 0..4 {
            sum[c] += tap[c] * cos_li;
        }
        weight += cos_li;
    }
    sum.map(|v| (v / weight).clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32)
}

/// One texel: SpecularIrradianceCS.hlsl `main` with N = V = `n`.
fn prefilter(src: &[Cube], n: [f32; 3], r: f32, wt: f32) -> [f32; 4] {
    const SAMPLES: u32 = 16;
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let unit = |v: [f32; 3]| v.map(|c| c / dot(v, v).sqrt());
    let t = cross(n, [0.0, 1.0, 0.0]);
    let t = unit(if dot(t, t) < 1e-5 {
        cross(n, [1.0, 0.0, 0.0])
    } else {
        t
    });
    let s = unit(cross(n, t));
    let a2 = (r * r).powi(2);
    let last = src.len() - 1;
    let (mut sum, mut weight) = ([0.0f32; 3], 0.0f32);
    for i in 0..SAMPLES {
        let (u1, u2) = (
            i as f32 / SAMPLES as f32,
            i.reverse_bits() as f32 * 2.328_306_4e-10,
        );
        let cos_t = ((1.0 - u2) / (1.0 + (a2 - 1.0) * u2)).sqrt();
        let sin_t = (1.0 - cos_t * cos_t).max(0.0).sqrt();
        let (sp, cp) = (TAU * u1).sin_cos();
        let h: [f32; 3] =
            std::array::from_fn(|k| s[k] * sin_t * cp + t[k] * sin_t * sp + n[k] * cos_t);
        let nh = dot(n, h);
        let li: [f32; 3] = std::array::from_fn(|k| 2.0 * nh * h[k] - n[k]);
        let cos_li = dot(n, li);
        if cos_li <= 0.0 {
            continue;
        }
        let d = nh.max(0.0).powi(2) * (a2 - 1.0) + 1.0;
        let pdf = a2 / (PI * d * d) * 0.25;
        let ws = 1.0 / (SAMPLES as f32 * pdf);
        let mip = (0.5 * (ws / wt).log2() + 1.0).clamp(0.0, last as f32);
        let lo = mip.floor() as usize;
        let hi = (lo + 1).min(last);
        let (a, b) = (sample::fetch(&src[lo], li), sample::fetch(&src[hi], li));
        let f = mip - lo as f32;
        for k in 0..3 {
            sum[k] += (a[k] + (b[k] - a[k]) * f) * cos_li;
        }
        weight += cos_li;
    }
    [sum[0] / weight, sum[1] / weight, sum[2] / weight, 1.0]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cube::cube_dir;
    use crate::image::Rgba32F;

    fn seeded(size: u32, f: impl Fn(usize, u32, u32) -> [f32; 4]) -> Cube {
        let faces = std::array::from_fn(|face| {
            let mut img = Rgba32F::new(size, size, [0.0; 4]);
            for y in 0..size {
                for x in 0..size {
                    img.px[(y * size + x) as usize] = f(face, x, y);
                }
            }
            img
        });
        Cube { size, faces }
    }

    fn hash(f: usize, x: u32, y: u32, k: u32) -> f32 {
        let mut h = (f as u32 * 7919 + x * 104_729 + y * 1_299_709 + k * 15_485_863)
            .wrapping_mul(2_654_435_761);
        h ^= h >> 15;
        (h % 4096) as f32 / 1024.0
    }

    const C: [f32; 4] = [0.25, 0.5, 0.75, 1.0];

    #[test]
    fn a_constant_cube_stays_constant_at_every_level() {
        let chain = specular_chain(&seeded(8, |_, _, _| C));
        assert_eq!(chain.len(), 4);
        for (l, c) in chain.iter().enumerate() {
            assert_eq!(c.size, 8 >> l);
            for face in &c.faces {
                for p in &face.px {
                    for k in 0..3 {
                        assert!((p[k] - C[k]).abs() < 1e-6, "level {l}: {p:?}");
                    }
                    if l > 0 {
                        assert_eq!(p[3], 1.0);
                    }
                }
            }
        }
    }

    #[test]
    fn a_bright_texel_spreads_more_at_rougher_levels() {
        let c = seeded(16, |f, x, y| {
            if (f, x, y) == (0, 5, 6) {
                [1.0; 4]
            } else {
                [0.0; 4]
            }
        });
        let chain = specular_chain(&c);
        assert_eq!(chain.len(), 5);
        assert_eq!(chain[0], c);
        let frac: Vec<f32> = chain
            .iter()
            .map(|l| {
                let lit: usize = l
                    .faces
                    .iter()
                    .map(|f| f.px.iter().filter(|p| p[0] > 1e-6).count())
                    .sum();
                lit as f32 / (6 * l.size * l.size) as f32
            })
            .collect();
        assert!(frac[1] < frac[3], "{frac:?}");
        // The brightest texel of level 1 is the one over the lit texel, on its own face, and it is spread below the
        // plain box mean (0.25): a box-only chain or a permuted face puts it elsewhere or at 0.25.
        let l1 = &chain[1];
        let (mut best, mut at) = (0.0f32, (0, 0, 0));
        for (f, face) in l1.faces.iter().enumerate() {
            for (i, p) in face.px.iter().enumerate() {
                if p[0] > best {
                    (best, at) = (p[0], (f, i as u32 % 8, i as u32 / 8));
                }
            }
        }
        assert_eq!(at, (0, 2, 3), "peak at {at:?} = {best}");
        assert!(best < 0.25, "{best}");
    }

    #[test]
    fn size_one_gives_mip_zero_and_a_non_power_of_two_panics() {
        let one = seeded(1, |_, _, _| C);
        assert_eq!(specular_chain(&one).len(), 1);
        assert_eq!(box_chain(&one).len(), 1);
        assert!(std::panic::catch_unwind(|| specular_chain(&seeded(6, |_, _, _| C))).is_err());
    }

    #[test]
    #[should_panic(expected = "power of two")]
    fn a_non_power_of_two_box_chain_panics() {
        box_chain(&seeded(6, |_, _, _| C));
    }

    #[test]
    #[should_panic(expected = "power of two")]
    fn a_non_power_of_two_specular_chain_panics() {
        specular_chain(&seeded(6, |_, _, _| C));
    }

    #[test]
    fn box_chain_halves_by_the_2x2_mean() {
        let c = seeded(4, |f, x, y| {
            std::array::from_fn(|k| hash(f, x, y, k as u32))
        });
        let chain = box_chain(&c);
        assert_eq!(chain.len(), 3);
        assert_eq!((chain[1].size, chain[2].size), (2, 1));
        for f in 0..6 {
            for y in 0..2 {
                for x in 0..2 {
                    let at = |dx, dy| c.faces[f].px[((2 * y + dy) * 4 + 2 * x + dx) as usize];
                    let (a, b, cc, d) = (at(0, 0), at(1, 0), at(0, 1), at(1, 1));
                    let want: [f32; 4] =
                        std::array::from_fn(|k| (a[k] + b[k] + cc[k] + d[k]) * 0.25);
                    assert_eq!(chain[1].faces[f].px[(y * 2 + x) as usize], want);
                }
            }
        }
    }

    #[test]
    fn prefilter_cube_takes_any_face_size_and_keeps_a_constant() {
        let out = prefilter_cube(&seeded(6, |_, _, _| C), 0.3);
        assert_eq!(out.size, 6);
        for p in out.faces.iter().flat_map(|f| &f.px) {
            for k in 0..3 {
                assert!((p[k] - C[k]).abs() < 1e-6, "{p:?}");
            }
        }
    }

    fn smooth(size: u32) -> Cube {
        seeded(size, |f, x, y| {
            let d = cube_dir(f, x, y, size);
            [d[0] + 2.0, d[1] + 2.0, d[2] + 2.0, 1.0]
        })
    }

    #[test]
    fn prefilter_cube_at_a_roughness_is_that_level_of_the_specular_chain() {
        let c = smooth(8);
        let a = prefilter_cube(&c, 1.0 / 3.0);
        let chain = specular_chain(&c);
        assert_eq!(chain.len(), 4);
        let b = &chain[1];
        assert_eq!(b.size, 4);
        assert_eq!(a.size, 8);
        // Different sizes: each chain texel against the mean of the 2x2 prefiltered texels over it, on every face. A
        // swapped roughness or a permuted face moves them by far more than the source-chain difference.
        for f in 0..6 {
            for y in 0..4usize {
                for x in 0..4usize {
                    for ch in 0..3 {
                        let at =
                            |dx: usize, dy: usize| a.faces[f].px[(2 * y + dy) * 8 + 2 * x + dx][ch];
                        let mean = (at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1)) / 4.0;
                        let want = b.faces[f].px[y * 4 + x][ch];
                        assert!(
                            (mean - want).abs() < 0.1,
                            "face {f} ({x}, {y}) channel {ch}: {mean} {want}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_tiny_roughness_approaches_the_input_and_zero_is_exact() {
        let c = seeded(16, |f, x, y| {
            std::array::from_fn(|k| hash(f, x, y, k as u32))
        });
        assert_eq!(prefilter_cube(&c, 0.0), c);
        // roughness^4 underflows f32 at 1e-12; the result is still finite and at the source.
        for (r, tol) in [(0.01, 2e-2), (1e-4, 1e-3), (1e-12, 1e-3)] {
            let out = prefilter_cube(&c, r);
            for (p, q) in out
                .faces
                .iter()
                .flat_map(|f| &f.px)
                .zip(c.faces.iter().flat_map(|f| &f.px))
            {
                for k in 0..4 {
                    assert!((p[k] - q[k]).abs() < tol, "roughness {r}: {p:?} {q:?}");
                }
            }
        }
    }
    #[test]
    fn prefilter_cube_keeps_a_constant_alpha() {
        let k = [0.25, 0.5, 0.75, 64.0 / 255.0];
        let out = prefilter_cube(&seeded(8, |_, _, _| k), 0.3);
        for p in out.faces.iter().flat_map(|f| &f.px) {
            assert!((p[3] - k[3]).abs() < 1e-6, "{p:?}");
        }
    }
}
