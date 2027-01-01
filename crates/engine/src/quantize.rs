//! Float level -> encoder input.
//!
//! Quantise is the clamp point for mip 0: `mips::build_chain` returns level 0 as authored (normals renormalised), so
//! every path here clamps to the range its target format can hold before converting.
use crate::analyse::code8;
use crate::config::*;
use crate::encode::{bc6h_rgb_in_range, bc6h_route_for_canonical, bc6h_value_route, Bc6hRoute};
use crate::image::Rgba32F;
use crate::ops::{domain_for, linear_to_srgb, Domain, Work};
use crate::profile::{self, Stage as Timing};
use half::f16;
use rayon::prelude::*;

/// Pixels handed to an encoder: 16-bit grey, 8-bit RGBA or raw IEEE half bits.
#[derive(Debug, Clone, PartialEq)]
pub enum EncoderInput {
    Ldr(Vec<[u8; 4]>),
    L16(Vec<u16>),
    Hdr(Vec<[u16; 4]>),
}

/// Search inputs held alongside a prepared BC6H mip's canonical halves.
pub(crate) struct Bc6hMipRef {
    pub route: Bc6hRoute,
    pub stored_rgb: Option<Vec<[f32; 3]>>,
}

pub(crate) struct PreparedBc6hMip {
    pub halves: Vec<[u16; 4]>,
    pub scoring: Bc6hMipRef,
}

fn half_rgb(rgb: [f32; 3]) -> [u16; 4] {
    let [r, g, b] = rgb.map(|v| f16::from_f32(v).to_bits());
    [r, g, b, f16::ONE.to_bits()]
}

/// Prepare stored values from either the working-domain transfer or the parity runner.
pub(crate) fn prepare_bc6h_mip_from_stored(
    rgb: impl ExactSizeIterator<Item = [f32; 3]>,
    domain: Domain,
    effort: Effort,
) -> PreparedBc6hMip {
    let (halves, scoring) = if bc6h_value_route(effort, domain) == Some(Bc6hRoute::MaxValue) {
        let mut reference = Some(Vec::with_capacity(rgb.len()));
        let halves = rgb
            .map(|rgb| {
                let rgb = rgb.map(clamp_half);
                let q = half_rgb(rgb);
                if let Some(values) = reference.as_mut() {
                    if bc6h_rgb_in_range(&q) {
                        values.push(rgb);
                    } else {
                        reference = None;
                    }
                }
                q
            })
            .collect();
        let route = if reference.is_some() {
            Bc6hRoute::MaxValue
        } else {
            Bc6hRoute::MaxPeak
        };
        (
            halves,
            Bc6hMipRef {
                route,
                stored_rgb: reference,
            },
        )
    } else {
        let halves: Vec<_> = rgb.map(|q| half_rgb(q.map(clamp_half))).collect();
        let route = bc6h_route_for_canonical(effort, domain, &halves);
        (
            halves,
            Bc6hMipRef {
                route,
                stored_rgb: None,
            },
        )
    };
    PreparedBc6hMip { halves, scoring }
}

/// Quantize the levels in output order. Keep BC6H's scoring inputs in the same
/// order, while preserving the slice of quantized pixels used by validation.
pub(crate) fn prepare_encoder_levels<'a>(
    levels: impl Iterator<Item = &'a Rgba32F>,
    work: &Work,
    p: &Profile,
) -> (Vec<EncoderInput>, Vec<Bc6hMipRef>) {
    if p.format != Format::Bc6hUf16 {
        return (
            levels
                .map(|level| to_encoder_input(level, work, p))
                .collect(),
            Vec::new(),
        );
    }
    levels
        .map(|level| {
            let mip = prepare_bc6h_mip_from_stored(
                level.px.iter().map(|q| stored_rgb(q, work.domain)),
                domain_for(p),
                p.encoder.effort,
            );
            (EncoderInput::Hdr(mip.halves), mip.scoring)
        })
        .unzip()
}

/// A working-domain pixel's RGB as the file stores it (0..1 before rounding to 8 bits, or the half value):
/// sRGB-encoded for linear light (clamped to [0, 1]) and for encoded HDR colour (the transfer extends above 1, and the
/// stored value is clamped to [0, 65504] after it, P2), `v * 0.5 + 0.5` for vectors, as is for stored values and HDR.
pub fn stored_rgb(q: &[f32; 4], domain: Domain) -> [f32; 3] {
    let enc = |v: f32| linear_to_srgb(v.clamp(0.0, 1.0));
    // Clamped after the transfer: clamping the linear value at 65504 first would cap the stored value at about 107.1.
    // A negative input encodes negative and NaN stays NaN, and `clamp_half` turns both into 0.
    let enc_half = |v: f32| clamp_half(linear_to_srgb(v));
    let signed = |v: f32| v * 0.5 + 0.5;
    match domain {
        Domain::LinearLight => [enc(q[0]), enc(q[1]), enc(q[2])],
        Domain::HdrSrgb => [enc_half(q[0]), enc_half(q[1]), enc_half(q[2])],
        Domain::Normal | Domain::Msn => [signed(q[0]), signed(q[1]), signed(q[2])],
        Domain::SignedRg => [signed(q[0]), signed(q[1]), 0.0],
        Domain::Stored | Domain::DualVector(_) | Domain::Hdr => [q[0], q[1], q[2]],
    }
}

/// Largest finite half-float value.
const HALF_MAX: f32 = 65504.0;

/// Nearest 8-bit code of `v` clamped to `[0, 1]`; NaN maps to 0.
///
/// This is `floor(clamp(v) * 255 + 0.5)` in exact arithmetic, and it *is* [`code8`]: coverage counting
/// uses `code8`, so Quantise must produce bit-identical codes (the two-step f32 `floor(x + 0.5)` can
/// differ from a single rounding for values a hair below a half-code boundary).
pub fn unorm8(v: f32) -> u8 {
    code8(v)
}

/// `v` clamped to the half-float range `[0, 65504]`; -0.0 and NaN give 0. Quantise and the BC6H peak check share it.
pub(crate) fn clamp_half(v: f32) -> f32 {
    // Not `clamp`: it would keep -0.0 (sign bit set) and NaN.
    if v > 0.0 {
        v.min(HALF_MAX)
    } else {
        0.0
    }
}

/// IEEE half bits of `v` clamped to `[0, 65504]` (round to nearest even; NaN maps to 0).
fn half_bits(v: f32) -> u16 {
    f16::from_f32(clamp_half(v)).to_bits()
}

fn quantized<T: Copy + Default + Send>(
    level: &Rgba32F,
    texel: impl Fn(&[f32; 4]) -> T + Sync,
) -> Vec<T> {
    let w = level.width as usize;
    if level.px.len() < 16_384 || level.height == 1 {
        return level.px.iter().map(texel).collect();
    }
    let mut out = vec![T::default(); level.px.len()];
    let rows = out.par_chunks_mut(w).zip(level.px.par_chunks(w));
    profile::for_each_row(rows, Timing::Quantize, |(dst, src)| {
        for (o, q) in dst.iter_mut().zip(src) {
            *o = texel(q);
        }
    });
    out
}

/// Quantise one finalised level (see `mips::build_chain`) to what the encoder for `p` consumes.
///
/// `_flow` (`Domain::SignedRg`): R and G are signed vector components stored as `v * 0.5 + 0.5`; B is
/// written as 0, because preprocess never decodes B and the BC5 encoder reads only R and G.
/// Alpha is `unorm8(a)` when the channel is present, else 255: this is the only place a removed
/// alpha is synthesised.
pub fn to_encoder_input(level: &Rgba32F, work: &Work, p: &Profile) -> EncoderInput {
    if p.format == Format::L16 {
        return EncoderInput::L16(quantized(level, |q| {
            let v = stored_rgb(q, work.domain)[0];
            (v.clamp(0.0, 1.0) * 65535.0).round() as u16
        }));
    }
    if p.format.is_hdr() {
        let one = f16::ONE.to_bits();
        // DECISIONS S4: rgba16f stores alpha as a half when it is kept; BC6H has no alpha.
        let keep_alpha = p.format == Format::Rgba16f && work.alpha_present;
        return EncoderInput::Hdr(quantized(level, |q| {
            // Note NC3: encoded colour stores sRGB-encoded halves; `Hdr` stores the values as they are.
            let rgb = stored_rgb(q, work.domain);
            [
                half_bits(rgb[0]),
                half_bits(rgb[1]),
                half_bits(rgb[2]),
                if keep_alpha { half_bits(q[3]) } else { one },
            ]
        }));
    }
    // Note FM: BC1 1-bit alpha cuts every level at the alpha-test cutoff (after the coverage mips). A transparent texel
    // decodes as black, so it is quantised as black too and validation compares like with like.
    let cut =
        (work.alpha_present && p.bc1_one_bit_alpha()).then(|| crate::encode::alpha_cut(&p.alpha));
    let texel = |q: &[f32; 4]| {
        let rgb = stored_rgb(q, work.domain);
        let a = if work.alpha_present {
            unorm8(q[3])
        } else {
            255
        };
        let px = [unorm8(rgb[0]), unorm8(rgb[1]), unorm8(rgb[2]), a];
        match cut {
            Some(c) if a < c => [0; 4],
            Some(_) => [px[0], px[1], px[2], 255],
            None => px,
        }
    };
    EncoderInput::Ldr(quantized(level, texel))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::preprocess;
    use crate::test_support::profile;

    #[test]
    fn clamp_half_matches_the_documented_range() {
        assert_eq!(clamp_half(-0.0).to_bits(), 0);
        assert_eq!(clamp_half(f32::NAN), 0.0);
        assert_eq!(clamp_half(1e9), 65504.0);
        assert_eq!(clamp_half(1.5), 1.5);
    }

    fn work(px: [f32; 4], domain: Domain, alpha_present: bool) -> Work {
        Work {
            img: Rgba32F::new(1, 1, px),
            alpha_present,
            domain,
            squared_roughness: None,
            nonfinite_samples: 0,
            source_coverage: None,
        }
    }

    #[test]
    fn parallel_l16_matches_serial_texels() {
        let mut level = crate::test_support::rnd_image(137, 121, 37);
        for q in &mut level.px {
            q[0] = q[0] * 1.4 - 0.2;
        }
        let mut p = profile(Subtype::Height);
        p.format = Format::L16;
        let w = work(level.px[0], Domain::Stored, false);
        let EncoderInput::L16(out) = to_encoder_input(&level, &w, &p) else {
            panic!()
        };
        assert_eq!(out.len(), level.px.len());
        for (i, (q, actual)) in level.px.iter().zip(out).enumerate() {
            let expected = (q[0].clamp(0., 1.) * 65535.).round() as u16;
            assert_eq!(actual, expected, "texel {i}");
        }
    }

    #[test]
    fn parallel_hdr_matches_serial_texels() {
        let mut level = crate::test_support::rnd_image(137, 121, 61);
        for q in &mut level.px {
            q[0] -= 0.25;
            q[1] *= 7.;
            q[2] *= 80000.;
        }
        level.px[543] = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.0];
        for (format, alpha) in [
            (Format::Rgba16f, true),
            (Format::Rgba16f, false),
            (Format::Bc6hUf16, true),
        ] {
            let mut p = profile(Subtype::Diffuse);
            p.format = format;
            let w = work(level.px[0], Domain::Hdr, alpha);
            let EncoderInput::Hdr(out) = to_encoder_input(&level, &w, &p) else {
                panic!()
            };
            assert_eq!(out.len(), level.px.len());
            for (i, (&q, actual)) in level.px.iter().zip(out).enumerate() {
                let mut expected = q.map(|v| {
                    if v > 0. {
                        f16::from_f32(v.min(65504.)).to_bits()
                    } else {
                        0
                    }
                });
                if !alpha || format == Format::Bc6hUf16 {
                    expected[3] = f16::ONE.to_bits();
                }
                assert_eq!(actual, expected, "{format:?} alpha={alpha} texel {i}");
            }
        }
    }

    #[test]
    fn transfer_rows_match_individual_texels() {
        let mut img = Rgba32F::new(137, 121, [0.0; 4]);
        for (i, q) in img.px.iter_mut().enumerate() {
            let v = i as f32 / (137. * 121. - 1.);
            *q = [v - 0.1, 1.2 - v, v * v, (i % 17) as f32 / 16.0];
        }
        for (alpha, cut) in [(false, false), (true, false), (true, true)] {
            let mut p = profile(Subtype::Diffuse);
            if cut {
                p.format = Format::Bc1;
                p.encoder.bc1_alpha = true;
            }
            assert_eq!(p.bc1_one_bit_alpha(), cut);
            let w = work(img.px[0], Domain::LinearLight, alpha);
            let EncoderInput::Ldr(out) = to_encoder_input(&img, &w, &p) else {
                panic!()
            };
            assert_eq!(out.len(), img.px.len());
            for (&q, actual) in img.px.iter().zip(out) {
                let single = Rgba32F::new(1, 1, q);
                assert_eq!(
                    to_encoder_input(&single, &w, &p),
                    EncoderInput::Ldr(vec![actual])
                );
            }
        }
    }

    fn ldr(w: &Work, st: Subtype) -> [u8; 4] {
        let EncoderInput::Ldr(q) = to_encoder_input(&w.img, w, &profile(st)) else {
            panic!()
        };
        q[0]
    }

    fn hdr(px: [f32; 4]) -> [u16; 4] {
        let p = profile(Subtype::PbrEmissive);
        let w = work(px, Domain::Hdr, false);
        let EncoderInput::Hdr(h) = to_encoder_input(&w.img, &w, &p) else {
            panic!()
        };
        h[0]
    }

    #[test]
    fn eight_bit_sources_survive_load_preprocess_quantise_exactly() {
        for st in [
            Subtype::Diffuse,
            Subtype::PbrAlbedo,
            Subtype::GenericData,
            Subtype::Normal,
            Subtype::Msn,
        ] {
            let mut img = Rgba32F::new(256, 1, [0.0; 4]);
            for (k, px) in img.px.iter_mut().enumerate() {
                let v = k as f32 / 255.0;
                *px = [v, v, v, v];
            }
            let p = profile(st);
            let w = preprocess(img, &p);
            let EncoderInput::Ldr(q) = to_encoder_input(&w.img, &w, &p) else {
                panic!()
            };
            for (k, c) in q.iter().enumerate() {
                assert_eq!(c[0] as usize, k, "{st:?} code {k}");
                assert_eq!(c[1] as usize, k, "{st:?} code {k} (G)");
                if st != Subtype::Normal {
                    // Normal blue is Z, floored at 0 by preprocess (so codes below 128 stay 128).
                    assert_eq!(c[2] as usize, k, "{st:?} code {k} (B)");
                }
            }
        }
    }

    #[test]
    fn signed_rg_round_trips_and_blue_is_zero() {
        let p = profile(Subtype::Flow);
        let mut img = Rgba32F::new(256, 1, [0.0; 4]);
        for (k, px) in img.px.iter_mut().enumerate() {
            let v = k as f32 / 255.0;
            *px = [v, 1.0 - v, 0.7, 1.0];
        }
        let w = preprocess(img, &p);
        assert_eq!(w.domain, Domain::SignedRg);
        let EncoderInput::Ldr(q) = to_encoder_input(&w.img, &w, &p) else {
            panic!()
        };
        for (k, c) in q.iter().enumerate() {
            assert_eq!(c[0] as usize, k);
            assert_eq!(c[1] as usize, 255 - k);
            assert_eq!(c[2], 0);
        }
    }

    #[test]
    fn removed_alpha_is_255_and_hdr_is_half() {
        let p = profile(Subtype::Diffuse); // remove
        let w = preprocess(Rgba32F::new(1, 1, [0.5, 0.5, 0.5, 0.2]), &p);
        assert!(!w.alpha_present);
        assert_eq!(ldr(&w, Subtype::Diffuse)[3], 255);
        assert_eq!(hdr([2.0, -1.0, 0.5, 1.0]), [0x4000, 0x0000, 0x3800, 0x3C00]);
    }

    #[test]
    fn present_alpha_is_quantised() {
        let w = work([0.0, 0.0, 0.0, 0.5], Domain::Stored, true);
        assert_eq!(ldr(&w, Subtype::GenericData)[3], 128);
        let w = work([0.0, 0.0, 0.0, 2.0], Domain::Stored, true);
        assert_eq!(ldr(&w, Subtype::GenericData)[3], 255);
        let w = work([0.0, 0.0, 0.0, -2.0], Domain::Stored, true);
        assert_eq!(ldr(&w, Subtype::GenericData)[3], 0);
    }

    #[test]
    fn mip0_out_of_range_is_clamped_per_path() {
        // LinearLight: a float source above 1 must saturate, not wrap or go NaN through powf.
        let w = work([1.5, -0.5, 1.0, 1.0], Domain::LinearLight, true);
        assert_eq!(&ldr(&w, Subtype::PbrAlbedo)[..3], &[255, 0, 255]);
        // Stored and vector domains clamp after their mapping.
        let w = work([3.0, -3.0, 0.0, 1.0], Domain::Stored, true);
        assert_eq!(&ldr(&w, Subtype::GenericData)[..3], &[255, 0, 0]);
        let w = work([3.0, -3.0, 0.0, 1.0], Domain::Normal, true);
        assert_eq!(&ldr(&w, Subtype::Normal)[..3], &[255, 0, 128]);
        let w = work([3.0, -3.0, 0.0, 1.0], Domain::SignedRg, true);
        assert_eq!(&ldr(&w, Subtype::Flow)[..3], &[255, 0, 0]);
    }

    #[test]
    fn hdr_clamps_to_half_range() {
        assert_eq!(hdr([-5.0, -0.0, 0.0, 1.0])[..3], [0, 0, 0]);
        assert_eq!(
            hdr([65504.0, 70000.0, 1e30, 1.0])[..3],
            [0x7BFF, 0x7BFF, 0x7BFF]
        );
        assert_eq!(hdr([f32::NAN, 0.0, 0.0, 0.0])[0], 0);
        assert_eq!(hdr([0.0; 4])[3], 0x3C00, "alpha is always 1.0");
    }

    #[test]
    fn half_conversion_exact_values() {
        assert_eq!(half_bits(0.0), 0x0000);
        assert_eq!(half_bits(1.0), 0x3C00);
        assert_eq!(half_bits(0.5), 0x3800);
        assert_eq!(half_bits(65504.0), 0x7BFF);
        assert_eq!(half_bits(2f32.powi(-14)), 0x0400, "smallest normal");
        assert_eq!(half_bits(2f32.powi(-24)), 0x0001, "smallest subnormal");
        assert_eq!(half_bits(3.0 * 2f32.powi(-24)), 0x0003, "subnormal");
        // Round to nearest even: 1 + 2^-11 is a tie between 0x3C00 and 0x3C01 -> even (0x3C00);
        // 1 + 3*2^-11 is a tie between 0x3C01 and 0x3C02 -> even (0x3C02).
        assert_eq!(half_bits(1.0 + 2f32.powi(-11)), 0x3C00);
        assert_eq!(half_bits(1.0 + 3.0 * 2f32.powi(-11)), 0x3C02);
        assert_eq!(half_bits(1.0 + 2f32.powi(-11) + 2f32.powi(-20)), 0x3C01);
    }

    #[test]
    fn unorm8_matches_code8_and_code_boundaries() {
        let mut vals = vec![
            -1.0,
            -0.0,
            0.0,
            1.0,
            2.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ];
        for k in 1..=255u32 {
            let c = k as f32 / 255.0;
            let lo = (k as f32 - 0.5) / 255.0;
            let hi = (k as f32 + 0.5) / 255.0;
            for v in [c, lo, hi] {
                vals.extend([
                    v,
                    f32::from_bits(v.to_bits() + 1),
                    f32::from_bits(v.to_bits() - 1),
                ]);
            }
        }
        for i in 0..100_000u32 {
            vals.push(i as f32 / 99_999.0);
        }
        for v in vals {
            assert_eq!(unorm8(v), code8(v), "v = {v:e}");
        }
        for k in 0..=255u32 {
            assert_eq!(unorm8(k as f32 / 255.0) as u32, k);
        }
        assert_eq!(unorm8(f32::NAN), 0);
        // Nearest code, just below / above a half-code boundary.
        assert_eq!(unorm8(f32::from_bits((10.5f32 / 255.0).to_bits() - 2)), 10);
        assert_eq!(unorm8(f32::from_bits((10.5f32 / 255.0).to_bits() + 2)), 11);
    }

    #[test]
    fn rgba16f_keeps_alpha_as_half_and_bc6h_forces_one() {
        let mut p = profile(Subtype::PbrEmissive);
        p.format = Format::Rgba16f;
        let w = work([2.0, 0.5, 0.25, 0.5], Domain::Hdr, true);
        let EncoderInput::Hdr(h) = to_encoder_input(&w.img, &w, &p) else {
            panic!()
        };
        assert_eq!(h[0][3], f16::from_f32(0.5).to_bits());
        let w = work([2.0, 0.5, 0.25, 0.5], Domain::Hdr, false);
        let EncoderInput::Hdr(h) = to_encoder_input(&w.img, &w, &p) else {
            panic!()
        };
        assert_eq!(h[0][3], f16::ONE.to_bits());
        assert_eq!(
            hdr([2.0, 0.5, 0.25, 0.5])[3],
            f16::ONE.to_bits(),
            "BC6H unchanged"
        );
    }
}
