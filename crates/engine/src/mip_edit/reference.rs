//! Compare the complete DDS with the whole-image algorithm, including the retained prefix.
use super::*;
use DdsPixelFormat as P;
#[path = "../../../texcore/tests/support/mip.rs"]
mod mip;

fn source(p: P, dx: bool, w: u32, h: u32, levels: usize, zero: bool) -> Vec<u8> {
    let mut bytes = mip::fixture(p, dx, false, w, h, levels);
    let data = &mut bytes[if dx { 148 } else { 128 }..];
    for (i, b) in data.iter_mut().enumerate() {
        *b = (i * 73 + i / 7 * 29 + 19) as u8;
    }
    let a = if zero { 0 } else { 47 };
    match p {
        P::Rgba8 { .. } | P::Bgra8 { .. } => {
            for (i, px) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                px[3] = if i % 5 == 0 { a } else { px[3].max(1) };
            }
        }
        P::Rgba16f => {
            for (i, px) in data.as_chunks_mut::<8>().0.iter_mut().enumerate() {
                px[6..].copy_from_slice(
                    &half::f16::from_f32(if i % 3 == 0 { a as f32 / 255. } else { 1. })
                        .to_le_bytes(),
                );
            }
        }
        P::Bc1 { .. } => {
            for block in data.as_chunks_mut::<8>().0.iter_mut() {
                block[..2].fill(if zero { 0 } else { 255 });
                block[2..4].fill(if zero { 255 } else { 0 });
                block[4] = 0xe7;
            }
        }
        P::Bc2 { .. } | P::Bc3 { .. } | P::Bc7 { .. } => {
            for block in data.as_chunks_mut::<16>().0.iter_mut() {
                match p {
                    P::Bc2 { .. } => block[..8].fill(if zero { 0xe0 } else { 0xe3 }),
                    P::Bc3 { .. } => block[..8].copy_from_slice(&[a, 215, 8, 2, 4, 8, 2, 4]),
                    _ => {
                        // BC7 mode 6, anchor index zero and even endpoint alpha.
                        block[0] = 0x40;
                        block[6] = a;
                        block[7] = 0x37;
                        block[8] = 0x90;
                    }
                }
            }
        }
        _ => {}
    }
    bytes
}

#[test]
fn every_layout_matches_plain() {
    use Alpha::*;
    use Content::*;
    for (p, dx) in mip::formats() {
        if matches!(p, P::Bc6hSf16 | P::La8 | P::Rgba32f) {
            continue;
        }
        for (w, h) in [(8, 8), (12, 6), (16, 1), (9, 7), (16, 36), (1, 34)] {
            for zero in [false, true] {
                for levels in [1, 2] {
                    let bytes = source(p, dx, w, h, levels, zero);
                    for content in [
                        Linear,
                        Normal,
                        ModelSpaceNormal,
                        Colour(Opaque),
                        Colour(Data),
                        Colour(Blend),
                        Colour(Cutout { threshold: 119 }),
                        Colour(Cutout { threshold: 255 }),
                    ] {
                        for effort in [Effort::Fast, Effort::Default, Effort::Max] {
                            for rebuild in [false, true] {
                                let mut dds = read_dds_header(&bytes, bytes.len() as u64).unwrap();
                                let got = if rebuild {
                                    dds.levels.truncate(1);
                                    replace(&bytes, content, effort)
                                } else {
                                    add(&bytes, content, effort)
                                }
                                .unwrap();
                                let expected = plain(&bytes, dds, content, effort).unwrap();
                                assert_eq!(
                                    got, expected,
                                    "{p:?} {dx} {w}x{h} {zero} {levels} {content:?} {rebuild} {effort:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

fn plain(bytes: &[u8], dds: DdsFile, content: Content, effort: Effort) -> Result<Vec<u8>, Refused> {
    let missing = levels_to_add(&dds)?;
    if missing == 0 {
        return Err(Refused::NothingToDo);
    }
    let format = encoder(dds.format)?;
    let mut p = profile(content, format, Effort::Max);
    p.encoder.effort = effort;
    p.encoder.bc1_search = if effort == Effort::Fast {
        Bc1Search::Fast
    } else {
        Bc1Search::Default
    };
    p.encoder.bc45_search_radius = match effort {
        Effort::Max => SearchRadius::Max,
        Effort::Default => SearchRadius::Default,
        _ => SearchRadius::Fast,
    };
    let offset = dds.payload_offset();
    let decode = |i: usize| {
        let (width, height, ref range) = dds.levels[i];
        let px =
            decode_input_level_rgba(dds.format, width, height, &bytes[offset..][range.clone()])?;
        Ok::<_, Refused>(Rgba32F { width, height, px })
    };
    let last = dds.levels.len() - 1;
    let mut base = decode(last)?;
    let mut coverage = None;
    let fit = p.alpha.policy == AlphaPolicy::Cutout && p.alpha.threshold < 255;
    if fit
        || (format == Format::Bc1
            && matches!(p.alpha.policy, AlphaPolicy::Blend | AlphaPolicy::Cutout))
    {
        let top = if last == 0 { &base } else { &decode(0)? };
        if fit {
            let passing = top
                .px
                .iter()
                .filter(|px| code8(px[3]) > p.alpha.threshold)
                .count();
            coverage = Some(passing as f64 / top.px.len() as f64);
        }
        p.encoder.bc1_alpha = format == Format::Bc1 && top.px.iter().any(|px| px[3] == 0.);
    }
    if format == Format::Bc1 && matches!(content, Content::Colour(Alpha::Data)) {
        // A one-bit mask rounds the filtered value, independent of level zero's coverage.
        p.encoder.bc1_alpha = base.px.iter().any(|px| px[3] == 0.);
    }
    if format == Format::Bc1 && !p.encoder.bc1_alpha {
        // The engine's BC3 colour-only route guarantees four-colour BC1 blocks.
        p.format_requested = Some(Format::Bc3);
        p.alpha.policy = AlphaPolicy::Remove;
        coverage = None;
    }

    // Preprocess otherwise rounds the base to powers of two or whole blocks.
    // Float output formats also override the vector domain for normals.
    p.mips.levels = MipLevels::Keyword(MipKeyword::None);
    let signed = format == Format::Rgba16f && matches!(content, Content::Linear);
    if signed {
        // The stored domain would replace infinities with LDR endpoints.
        for v in base.px.as_flattened_mut() {
            *v = if v.is_nan() {
                0.
            } else {
                v.clamp(-65504., 65504.)
            };
        }
    }
    p.format = if format.is_hdr()
        && !signed
        && !matches!(content, Content::Normal | Content::ModelSpaceNormal)
    {
        Format::Rgba16f
    } else {
        Format::Rgba8
    };
    let mut work = preprocess(base, &p);
    p.format = format;
    p.mips.levels = MipLevels::Keyword(MipKeyword::Full);
    // SignedRg is the engine's unclamped box average. Its quantizer would drop B.
    if signed {
        work.domain = Domain::SignedRg;
    }
    let chain = mips::build_chain(&work, &p);
    if signed {
        work.domain = Domain::Stored;
    }
    let end = offset + dds.levels[last].2.end;
    let added: usize = chain[1..]
        .iter()
        .map(|m| dds.format.level_size(m.width, m.height))
        .sum();
    let mut out = Vec::with_capacity(end + added);
    out.extend_from_slice(&bytes[..end]);
    patch(&mut out, 8, dds.flags | DDSD_MIPMAPCOUNT);
    patch(&mut out, 28, (dds.levels.len() + missing) as u32);
    patch(&mut out, 108, dds.caps | DDSCAPS_COMPLEX | DDSCAPS_MIPMAP);
    for mut level in chain.into_iter().skip(1) {
        if let Some(target) = coverage {
            preserve_coverage(&mut level, target, p.alpha.threshold);
        }
        // The engine quantizes half-float magnitudes but clamps negatives to zero.
        let mut negative = Vec::new();
        if signed {
            for (i, v) in level.px.as_flattened_mut().iter_mut().enumerate() {
                if *v < 0.0 {
                    negative.push(i);
                    *v = -*v;
                }
            }
        }
        let input = to_encoder_input(&level, &work, &p);
        if matches!(dds.format, DdsPixelFormat::Bc2 { .. }) {
            append_bc2(&mut out, &input, level.width, level.height, &p);
            continue;
        }
        let mut data = encode_level(&input, level.width, level.height, &p, &EncodeCtx::default())
            .expect("no cancellation token");
        for i in negative {
            data[2 * i + 1] |= 0x80;
        }
        if matches!(dds.format, DdsPixelFormat::Rgba8 { .. }) {
            for px in data.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
        }
        out.extend_from_slice(&data);
    }
    Ok(out)
}

#[test]
fn odd_opaque_bc1_uses_the_unweighted_area_box() {
    let mut bytes = mip::fixture(P::Bc1 { srgb: false }, true, false, 21, 1, 1);
    let blocks = bytes[148..].as_chunks_mut::<8>().0;
    blocks.fill([0; 8]);
    // Texel 5 averages green codes 247, 131 and 206 with weights 5/21,
    // 10/21 and 6/21. Dividing by their rounded sum changes 188 to 189
    // and changes the compressed block at Max.
    blocks[2] = [0x40, 0x82, 0xa7, 0x07, 0x9f, 0, 0, 0];
    blocks[3] = [0xe5, 0x7f, 0x7c, 0x06, 0x1d, 0, 0, 0];
    for alpha in [Alpha::Blend, Alpha::Cutout { threshold: 127 }] {
        let content = Content::Colour(alpha);
        let dds = read_dds_header(&bytes, bytes.len() as u64).unwrap();
        let expected = plain(&bytes, dds, content, Effort::Max).unwrap();
        assert_eq!(replace(&bytes, content, Effort::Max).unwrap(), expected);
        assert_eq!(add(&bytes, content, Effort::Max).unwrap(), expected);
    }
}

#[test]
fn bc1_add_uses_top_alpha_and_smallest_level_colours() {
    let mut bytes = mip::fixture(P::Bc1 { srgb: false }, true, false, 8, 8, 2);
    let blocks = bytes[148..].as_chunks_mut::<8>().0;
    blocks[..4].fill([0x12, 0xe8, 0x67, 0x03, 0xe4, 0xb6, 0x19, 0x72]);
    // Three-colour mode with transparent black next to saturated blue and orange.
    blocks[4] = [0x1f, 0x00, 0x20, 0xfc, 0xc3, 0x57, 0x91, 0x6e];
    for alpha in [Alpha::Blend, Alpha::Cutout { threshold: 127 }] {
        let content = Content::Colour(alpha);
        let dds = read_dds_header(&bytes, bytes.len() as u64).unwrap();
        let expected = plain(&bytes, dds, content, Effort::Max).unwrap();
        assert_eq!(add(&bytes, content, Effort::Max).unwrap(), expected);
    }
}

#[test]
fn half_alpha_in_a_later_strip_matches_plain() {
    use crate::profile::{CallKind, Recorder};
    let mut bytes = source(P::Rgba16f, true, 8, 34, 1, false);
    // The two positive fractions straddle the first nonzero 8-bit code.
    for (alpha, fill) in [
        (0.0, true),
        (f32::NAN, true),
        (f32::INFINITY, false),
        (f32::NEG_INFINITY, true),
        (-0.25, true),
        (1.0 / 512.0, true),
        (1.0 / 256.0, false),
    ] {
        let pixel = &mut bytes[148..].as_chunks_mut::<8>().0[16 * 8 + 3];
        pixel[6..].copy_from_slice(&half::f16::from_f32(alpha).to_le_bytes());
        for content in [
            Content::Colour(Alpha::Blend),
            Content::Colour(Alpha::Cutout { threshold: 97 }),
            Content::Linear,
        ] {
            let rec = Recorder::new();
            let call = rec.begin_call(CallKind::Run, 1);
            let got = {
                let _job = rec.enter_job(call, "late.dds");
                replace(&bytes, content, Effort::Fast).unwrap()
            };
            rec.end_call(call, 0, 0);
            let filled = rec
                .report("late", vec![])
                .spans
                .iter()
                .any(|s| s.0 == Stage::Dilate as u8);
            assert_eq!(
                filled,
                fill && matches!(content, Content::Colour(_)),
                "{alpha} {content:?}"
            );
            let dds = read_dds_header(&bytes, bytes.len() as u64).unwrap();
            let expected = plain(&bytes, dds, content, Effort::Fast).unwrap();
            assert!(got == expected, "{alpha} {content:?}");
        }
    }
}

#[test]
fn first_box_runs_in_strips_unless_it_needs_the_whole_image() {
    use crate::profile::{CallKind, Recorder};
    use Alpha::*;
    use Content::*;
    for (width, height, zero, content, boxes) in [
        (24, 34, false, Colour(Blend), 3),
        (24, 34, true, Colour(Blend), 1),
        (24, 34, true, Colour(Cutout { threshold: 120 }), 1),
        (24, 34, true, Colour(Data), 3),
        (1, 34, true, Normal, 3),
        (23, 34, false, Linear, 1),
        (24, 33, false, Linear, 1),
        (24, 1, false, Linear, 1),
    ] {
        let bytes = source(P::Rgba8 { srgb: false }, true, width, height, 1, zero);
        let rec = Recorder::new();
        let call = rec.begin_call(CallKind::Run, 1);
        {
            let _job = rec.enter_job(call, "test.dds");
            prepare(&bytes, false, content, Effort::Fast, false).unwrap();
        }
        rec.end_call(call, 0, 0);
        let report = rec.report("first", vec![]);
        let count = report
            .spans
            .iter()
            .filter(|s| s.0 == Stage::Mips as u8)
            .map(|s| s.6)
            .sum::<u32>();
        assert_eq!(count, boxes, "{width}x{height}, {content:?}, zero={zero}");
    }
}

#[test]
fn earliest_implicit_alpha_error_wins_across_strips() {
    let mut bytes = mip::fixture(P::Rgba16f, true, false, 8, 64, 1);
    for px in bytes[148..].as_chunks_mut::<8>().0 {
        px[6..].copy_from_slice(&0x3c00u16.to_le_bytes());
    }
    let edit = prepare_opaque(&bytes, true, Effort::Fast).unwrap();
    assert_eq!(
        edit.finish().unwrap(),
        replace(&bytes, Content::Colour(Alpha::Opaque), Effort::Fast).unwrap()
    );
    let pixels = bytes[148..].as_chunks_mut::<8>().0;
    pixels[320][6..].copy_from_slice(&0u16.to_le_bytes());
    pixels[161][6..].copy_from_slice(&0x7e00u16.to_le_bytes());
    let preview = check_opaque(&bytes, true).unwrap_err();
    let build = prepare_opaque(&bytes, true, Effort::Max).err().unwrap();
    assert!(preview.to_string().contains("level 0 has NaN alpha"));
    assert_eq!(build.to_string(), preview.to_string());
}

#[test]
fn strip_transfer_is_exact_for_every_code() {
    let mut p = profile(Content::Colour(Alpha::Blend), Format::Rgba8, Effort::Max);
    p.format = Format::Rgba8;
    p.mips.levels = MipLevels::Keyword(MipKeyword::None);
    let mut img = Rgba32F::new(16, 16, [0.; 4]);
    for (i, px) in img.px.iter_mut().enumerate() {
        *px = [i as u8, 255 - i as u8, (i * 71) as u8, 143].map(|v| f32::from(v) / 255.);
    }
    let expected = preprocess(img.clone(), &p);
    let got = crate::ops::preprocess_unorm8(img, &p);
    for (a, b) in got.img.px.iter().zip(expected.img.px) {
        assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits));
    }
}

#[test]
fn large_chains_match_plain_across_parallel_cutoffs() {
    for (format, content) in [
        (P::Rgba8 { srgb: true }, Content::Colour(Alpha::Blend)),
        (P::Rgba8 { srgb: false }, Content::Normal),
        (P::R16, Content::Linear),
        (P::Rgba16f, Content::Linear),
    ] {
        let bytes = source(format, format.dxgi() != 0, 1024, 1024, 1, false);
        let dds = read_dds_header(&bytes, bytes.len() as u64).unwrap();
        let got = replace(&bytes, content, Effort::Fast).unwrap();
        let expected = plain(&bytes, dds, content, Effort::Fast).unwrap();
        assert!(got == expected, "{format:?} {content:?}");
    }
}
