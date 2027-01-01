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
                                    replace(&bytes, content, Options::new(effort))
                                } else {
                                    add(&bytes, content, Options::new(effort))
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
    plain_with_fill(bytes, dds, content, effort, false)
}

fn plain_with_fill(
    bytes: &[u8],
    dds: DdsFile,
    content: Content,
    effort: Effort,
    keep: bool,
) -> Result<Vec<u8>, Refused> {
    let missing = levels_to_add(&dds)?;
    if missing == 0 {
        return Err(Refused::NothingToDo);
    }
    let format = encoder(dds.format)?;
    let mut p = profile(content, format, Effort::Max);
    p.alpha.keep_hidden_color = keep;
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
        assert_eq!(
            replace(&bytes, content, Options::new(Effort::Max)).unwrap(),
            expected
        );
        assert_eq!(
            add(&bytes, content, Options::new(Effort::Max)).unwrap(),
            expected
        );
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
        assert_eq!(
            add(&bytes, content, Options::new(Effort::Max)).unwrap(),
            expected
        );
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
                replace(&bytes, content, Options::new(Effort::Fast)).unwrap()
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
            prepare(&bytes, false, content, Options::new(Effort::Fast), false).unwrap();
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
    let edit = prepare_opaque(&bytes, true, Options::new(Effort::Fast)).unwrap();
    assert_eq!(
        edit.finish().unwrap(),
        replace(
            &bytes,
            Content::Colour(Alpha::Opaque),
            Options::new(Effort::Fast)
        )
        .unwrap()
    );
    let pixels = bytes[148..].as_chunks_mut::<8>().0;
    pixels[320][6..].copy_from_slice(&0u16.to_le_bytes());
    pixels[161][6..].copy_from_slice(&0x7e00u16.to_le_bytes());
    let preview = check_opaque(&bytes, true).unwrap_err();
    let build = prepare_opaque(&bytes, true, Options::new(Effort::Max))
        .err()
        .unwrap();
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
        let got = replace(&bytes, content, Options::new(Effort::Fast)).unwrap();
        let expected = plain(&bytes, dds, content, Effort::Fast).unwrap();
        assert!(got == expected, "{format:?} {content:?}");
    }
}

#[test]
fn kept_hidden_colour_matches_whole_image_in_strips() {
    use crate::profile::{CallKind, Recorder};
    let mut bytes = source(P::Rgba8 { srgb: false }, true, 8, 34, 1, false);
    for row in bytes[148..].as_chunks_mut::<32>().0 {
        row[..8].copy_from_slice(&[10, 90, 130, 0, 10, 90, 130, 0]);
    }
    for alpha in [Alpha::Blend, Alpha::Cutout { threshold: 128 }] {
        let kind = Content::Colour(alpha);
        let opts = Options {
            keep_hidden_colour: true,
            ..Options::new(Effort::Fast)
        };
        let rec = Recorder::new();
        let call = rec.begin_call(CallKind::Run, 1);
        let edit = {
            let _job = rec.enter_job(call, "keep.dds");
            prepare(&bytes, false, kind, opts, false).unwrap()
        };
        rec.end_call(call, 0, 0);
        let report = rec.report("keep", vec![]);
        assert_eq!(
            report
                .spans
                .iter()
                .filter(|s| s.0 == Stage::Mips as u8)
                .map(|s| s.6)
                .sum::<u32>(),
            3
        );
        let got = edit.finish().unwrap();
        let dds = read_dds_header(&bytes, bytes.len() as u64).unwrap();
        assert_eq!(
            got,
            plain_with_fill(&bytes, dds, kind, opts.effort, true).unwrap()
        );
        assert_eq!(&got[bytes.len()..bytes.len() + 4], &[10, 90, 130, 0]);
        assert_ne!(got, add(&bytes, kind, Options::new(opts.effort)).unwrap());
    }
}

#[test]
fn stored_codes_go_straight_to_the_export_encoder() {
    use crate::{encode::route, policy::ResolvedJob};
    use texcore::dds::{header_bytes_with, DdsDesc, ResolvedHeader};
    let mut efforts = Vec::new();
    for (p, dx, cube) in [
        (P::Bgra8 { srgb: true }, true, true),
        (P::Rgba8 { srgb: false }, false, false),
        (P::Bgrx8, true, false),
        (P::Rgb8, false, false),
    ] {
        let mut bytes = mip::fixture(p, dx, cube, 8, 8, 3);
        if dx {
            mip::put(&mut bytes, 144, 2);
        }
        let dds = read_dds_header(&bytes, bytes.len() as u64).unwrap();
        let data = &mut bytes[dds.payload_offset()..];
        for (i, b) in data.iter_mut().enumerate() {
            *b = (i * 73 + i / 11 * 19) as u8;
        }
        if p.bytes_per_pixel() == 4 {
            for q in data.as_chunks_mut::<4>().0.iter_mut().step_by(3) {
                q[3] = 0;
            }
        }
        for content in [
            Content::Colour(Alpha::Opaque),
            Content::Normal,
            Content::ModelSpaceNormal,
            Content::Linear,
        ] {
            for effort in [Effort::Fast, Effort::Default, Effort::Max] {
                let mut pf = profile(content, Format::Bc7, effort);
                pf.format = Format::Bc7;
                let opaque = matches!(p, P::Rgb8 | P::Bgrx8);
                pf.alpha.policy = if opaque {
                    AlphaPolicy::Remove
                } else {
                    AlphaPolicy::Data
                };
                let mut job = ResolvedJob::ready_job("i", "o", "", "", pf);
                job.opaque_alpha = opaque;
                job.data_alpha = !opaque;
                let ctx = EncodeCtx {
                    route: route(&job),
                    ..Default::default()
                };
                let mut want = header_bytes_with(
                    &DdsDesc {
                        width: 8,
                        height: 8,
                        format: Format::Bc7,
                        srgb: cube,
                        header: ResolvedHeader::Dx10,
                    },
                    3,
                    cube,
                )
                .unwrap();
                if dx {
                    mip::put(&mut want, 144, 2);
                }
                for (w, h, r) in dds.surfaces() {
                    let codes = bytes[dds.payload_offset()..][r]
                        .chunks_exact(p.bytes_per_pixel())
                        .map(|q| match p {
                            P::Rgba8 { .. } => [q[0], q[1], q[2], q[3]],
                            P::Bgra8 { .. } => [q[2], q[1], q[0], q[3]],
                            _ => [q[2], q[1], q[0], 255],
                        })
                        .collect();
                    want.extend(
                        encode_level(&EncoderInput::Ldr(codes), w, h, &job.profile, &ctx).unwrap(),
                    );
                }
                let got = compress(&bytes, content, effort).unwrap();
                assert!(got == want, "{p:?} {content:?} {effort:?}");
                if cube && matches!(content, Content::Colour(_)) {
                    assert_eq!(
                        got,
                        compress(
                            &bytes,
                            Content::Colour(Alpha::Cutout { threshold: 99 }),
                            effort
                        )
                        .unwrap()
                    );
                    efforts.push(got);
                }
            }
        }
    }
    assert!(efforts.windows(2).all(|s| s[0] != s[1]));
}

#[test]
fn baked_codes_match_export_and_leave_other_channels_alone() {
    use crate::bake::{bake_shift, lengths_from, NormalVariance};
    use crate::ops::SourceTransfer;
    let rgba = P::Rgba8 { srgb: false };
    for (w, h, nw, nh, flat) in [
        (16, 32, 16, 32, false),
        (8, 16, 16, 32, false),
        (16, 32, 8, 16, false),
        (8, 32, 13, 23, false),
        (1, 34, 1, 34, false),
        (7, 9, 7, 9, true),
    ] {
        let src = source(rgba, true, w, h, 1, true);
        let mut normal = mip::fixture(P::Rg8, true, false, nw, nh, 1);
        for (i, q) in normal[148..].as_chunks_mut::<2>().0.iter_mut().enumerate() {
            *q = if flat {
                [128, 128]
            } else {
                [110 + (i * 13 % 36) as u8, 120 + (i * 7 % 18) as u8]
            };
        }
        let mut np = profile(Content::Normal, Format::Rg8, Effort::Fast);
        np.format = Format::Rgba8;
        np.mips.levels = MipLevels::Keyword(MipKeyword::None);
        let fit = bake_shift((nw, nh), (w, h)).is_err().then_some((w, h));
        let lengths = lengths_from(
            Rgba32F {
                width: nw,
                height: nh,
                px: decode_input_level_rgba(P::Rg8, nw, nh, &normal[148..]).unwrap(),
            },
            SourceTransfer::Stored,
            &np,
            fit,
        );
        let opts = Options::new(Effort::Fast);
        let plain = replace(&src, Content::Linear, opts).unwrap();
        for (kind, bake, c) in [
            (Subtype::Rmaos, Bake::Roughness(&normal), 0),
            (Subtype::ComplexMaterial, Bake::Gloss(&normal), 1),
        ] {
            let mut p = PresetRegistry::builtin()
                .unwrap()
                .base_profile(Target::Cs, kind);
            p.format = Format::Rgba8;
            p.alpha.policy = AlphaPolicy::Data;
            p.color.content = ColorContent::Linear;
            p.mips.levels = MipLevels::Keyword(MipKeyword::None);
            let work = preprocess(
                Rgba32F {
                    width: w,
                    height: h,
                    px: decode_input_level_rgba(rgba, w, h, &src[148..]).unwrap(),
                },
                &p,
            );
            p.mips.levels = MipLevels::Keyword(MipKeyword::Full);
            p.mips.filter = MipFilter::Box;
            let variance = NormalVariance::new(lengths.clone(), (w, h), p.mips.bake_clamp).unwrap();
            let chain = mips::build_chain_with(&work, &p, Some(&variance));
            let mut want = plain.clone();
            let mut pixels = want[src.len()..].as_chunks_mut::<4>().0.iter_mut();
            for level in &chain[1..] {
                let EncoderInput::Ldr(codes) = to_encoder_input(level, &work, &p) else {
                    unreachable!()
                };
                for q in codes {
                    pixels.next().unwrap()[c] = q[c];
                }
            }
            assert!(pixels.next().is_none());
            assert_ne!(want, plain);
            let options = Options {
                bake: Some(bake),
                ..opts
            };
            let got = replace(&src, Content::Linear, options).unwrap();
            assert!(
                got == want,
                "{kind:?} {w}x{h} from {nw}x{nh}, first mismatch {:?}",
                got.iter().zip(&want).position(|(a, b)| a != b)
            );
            assert_eq!(add(&src, Content::Linear, options).unwrap(), got);
        }
    }
}

#[test]
fn one_wide_channels_keep_their_own_codes_and_effort() {
    for (layout, format) in [(P::R8, Format::Bc4), (P::Rg8, Format::Bc5)] {
        let src = source(layout, false, 4, 32, 5, true);
        let dds = read_dds_header(&src, src.len() as u64).unwrap();
        for effort in [Effort::Fast, Effort::Default, Effort::Max] {
            let mut p = profile(Content::Linear, format, effort);
            p.format = format;
            let got = compress(&src, Content::Linear, effort).unwrap();
            let mut want = Vec::new();
            for (w, h, r) in &dds.levels {
                let codes = src[128..][r.clone()]
                    .chunks_exact(layout.bytes_per_pixel())
                    .map(|q| [q[0], *q.get(1).unwrap_or(&0), 0, 255])
                    .collect();
                want.extend(
                    encode_level(&EncoderInput::Ldr(codes), *w, *h, &p, &EncodeCtx::default())
                        .unwrap(),
                );
            }
            assert_eq!(&got[148..], want);
        }
    }
}

#[test]
fn normal_weights_count_alpha_in_the_last_face_and_level() {
    use crate::encode::Bc7Route;
    let mut bytes = mip::fixture(P::Rgba8 { srgb: false }, true, true, 32, 32, 2);
    let mut seed = 42u32;
    let mut sample = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 25) as u8
    };
    for q in bytes[148..].as_chunks_mut::<4>().0 {
        *q = [64 + sample(), 64 + sample(), 128 + sample(), 255];
    }
    let mut p = profile(Content::Normal, Format::Bc7, Effort::Max);
    p.format = Format::Bc7;
    let input = EncoderInput::Ldr(bytes[148..148 + 32 * 32 * 4].as_chunks::<4>().0.to_vec());
    let encode = |route| {
        encode_level(
            &input,
            32,
            32,
            &p,
            &EncodeCtx {
                route,
                ..Default::default()
            },
        )
        .unwrap()
    };
    let tangent = encode(Bc7Route::Nm);
    let data = encode(Bc7Route::Std);
    assert_ne!(tangent, data);
    for (alpha, expected) in [(255, tangent), (254, data)] {
        *bytes.last_mut().unwrap() = alpha;
        let got = compress(&bytes, Content::Normal, Effort::Max).unwrap();
        assert_eq!(
            &got[148..148 + expected.len()],
            expected,
            "last alpha {alpha}"
        );
    }
}
