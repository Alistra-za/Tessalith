#[path = "../../texcore/tests/support/mip.rs"]
mod mip;
use engine::config::Effort;
use engine::mip_edit::{
    add, levels_to_add, replace, resize, Alpha::*, Content, Content::*, Options, Refused,
};
use mip::{fixture, formats, put};
use texcore::dds::{full_chain_len, read_dds, read_dds_header, DdsPixelFormat as P};
use texcore::decode::decode_level_rgba;
use texcore::image::code8;

const MAX: Options<'static> = Options::new(Effort::Max);

#[test]
fn preview_and_refusals() {
    let b = fixture(P::R8, true, false, 9, 4, 1);
    let f = read_dds_header(&b[..148], b.len() as u64).unwrap();
    assert_eq!(levels_to_add(&f).unwrap(), 3);
    let full = fixture(P::R8, true, false, 9, 4, 4);
    assert_eq!(levels_to_add(&read_dds(&full).unwrap()).unwrap(), 0);
    let mut array = fixture(P::R8, true, false, 8, 8, 2);
    put(&mut array, 140, 2);
    array.extend_from_within(148..);
    for edit in [add, replace] {
        assert!(matches!(edit(&array, Linear, MAX), Err(Refused::Array)));
        let cube = fixture(P::R8, true, true, 8, 8, 2);
        assert!(matches!(edit(&cube, Linear, MAX), Err(Refused::Cube)));
        let single = fixture(P::R8, true, false, 1, 1, 1);
        assert!(matches!(
            edit(&single, Linear, MAX),
            Err(Refused::NothingToDo)
        ));
        assert!(matches!(
            edit(&b[..b.len() - 1], Linear, MAX),
            Err(Refused::Invalid(_))
        ));
    }
    for (p, name) in [
        (P::Bc6hSf16, "signed BC6H"),
        (P::La8, "A8L8"),
        (P::Rgba32f, "RGBA32F"),
    ] {
        let b = fixture(p, p.dxgi() != 0, false, 8, 8, 1);
        assert!(
            matches!(levels_to_add(&read_dds(&b).unwrap()), Err(Refused::Unsupported(n)) if n == name)
        );
    }
}

#[test]
fn replace_keeps_level_zero_and_builds_from_it_in_every_encodable_layout() {
    for (p, dx) in formats() {
        if matches!(p, P::Bc6hSf16 | P::La8 | P::Rgba32f) {
            continue;
        }
        let top = fixture(p, dx, false, 9, 7, 1);
        let input = fixture(p, dx, false, 9, 7, 4);
        let output = replace(&input, Linear, MAX).unwrap();
        assert_eq!(output, add(&top, Linear, MAX).unwrap(), "{p:?}");
        let offset = read_dds(&top).unwrap().payload_offset();
        assert_eq!(&top[offset..], &output[offset..top.len()], "{p:?}");
    }
}

#[test]
fn fills_only_missing_levels_in_every_encodable_layout() {
    for (p, dx) in formats() {
        if matches!(p, P::Bc6hSf16 | P::La8 | P::Rgba32f) {
            continue;
        }
        for (w, h, n) in [(9, 7, 1), (22, 10, 2)] {
            let mut b = fixture(p, dx, false, w, h, n);
            let mut prefix = b.clone();
            let count = full_chain_len(w, h);
            put(&mut prefix, 8, read_dds(&b).unwrap().flags | 0x20000);
            put(&mut prefix, 28, count as u32);
            put(&mut prefix, 108, 0x401008);
            b.extend_from_slice(b"not pixels");
            let out = add(&b, Linear, MAX).unwrap();
            assert_eq!(&out[..prefix.len()], prefix);
            let f = read_dds(&out).unwrap();
            assert_eq!(f.format, p);
            assert_eq!(f.levels.len(), count);
            let (x, y, last) = f.levels.last().unwrap();
            assert_eq!((*x, *y, last.end), (1, 1, f.data.len()), "{p:?}");
            assert!(matches!(add(&out, Linear, MAX), Err(Refused::NothingToDo)));
        }
    }
}

#[test]
fn checkerboard_respects_content_regardless_of_tag() {
    for srgb in [true, false] {
        let mut b = fixture(P::Rgba8 { srgb }, true, false, 2, 2, 1);
        for (px, v) in b[148..]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip([0, 255, 255, 0])
        {
            px.copy_from_slice(&[v, v, v, 255]);
        }
        for (content, grey) in [(Colour(Opaque), 188), (Linear, 128)] {
            let out = add(&b, content, MAX).unwrap();
            assert_eq!(&out[164..], &[grey, grey, grey, 255]);
        }
    }
}

#[test]
fn colour_data_filters_rgb_like_opaque_and_alpha_like_linear() {
    let mut src = fixture(P::Rgba8 { srgb: true }, true, false, 4, 1, 1);
    src[148..].copy_from_slice(&[255, 0, 0, 0, 0, 0, 255, 128, 0, 255, 0, 0, 0, 255, 0, 0]);
    for edit in [add, replace] {
        let out = edit(&src, Colour(Data), MAX).unwrap();
        let opaque = edit(&src, Colour(Opaque), MAX).unwrap();
        let tail = out[src.len()..].as_chunks::<4>().0;
        assert_eq!(tail[0], [188, 0, 188, 64]);
        assert_eq!(tail[1], [0, 255, 0, 0]);
        assert_eq!(tail[2][3], 32);
        for (px, rgb) in tail.iter().zip(opaque[src.len()..].as_chunks::<4>().0) {
            assert_eq!(px[..3], rgb[..3]);
        }
    }
}

#[test]
fn bc1_data_rounds_average_alpha_to_one_bit_without_fitting_coverage() {
    let p = P::Bc1 { srgb: false };
    let mut src = fixture(p, false, false, 4, 1, 1);
    // Transparent, transparent, white, transparent. The second pair averages to half.
    src[128..].copy_from_slice(&[0, 0, 255, 255, 0xdf, 0, 0, 0]);
    let out = add(&src, Colour(Data), MAX).unwrap();
    let tail = &out[src.len()..];
    let pair = decode_level_rgba(p, 2, 1, &tail[..8]).unwrap();
    assert_eq!(pair[0][3], 0.);
    assert_eq!(pair[1][3], 1.);
    assert!(code8(pair[1][0]).abs_diff(188) < 8);
    assert_eq!(decode_level_rgba(p, 1, 1, &tail[8..]).unwrap()[0][3], 0.);

    // White, transparent, white, transparent. A coverage fit would drop one of the two halves.
    src[132] = 0xdd;
    let out = add(&src, Colour(Data), MAX).unwrap();
    let pair = decode_level_rgba(p, 2, 1, &out[src.len()..src.len() + 8]).unwrap();
    assert_eq!([pair[0][3], pair[1][3]], [1., 1.]);
}

#[test]
fn starts_at_smallest_and_keeps_channel_order() {
    for (p, last) in [
        (P::Rgba8 { srgb: false }, 41),
        (P::Bgra8 { srgb: false }, 41),
        (P::Bgrx8, 255),
    ] {
        let mut b = fixture(p, true, false, 2, 10, 2);
        b[148..228].fill(0);
        for px in b[228..].as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[17, 23, 95, 41]);
        }
        let out = add(&b, Linear, MAX).unwrap();
        assert_eq!(&out[b.len()..], [17, 23, 95, last].repeat(3));
    }
}

#[test]
fn linear_half_floats_average_signed_values_and_keep_hdr_range() {
    let mut b = fixture(P::Rgba16f, true, false, 2, 1, 1);
    let halves = [
        0xc400u16, 0x4000, 0x4400, 0xc000, 0x4000, 0xc000, 0x4000, 0x3c00,
    ];
    for (dst, value) in b[148..].as_chunks_mut::<2>().0.iter_mut().zip(halves) {
        *dst = value.to_le_bytes();
    }
    let out = add(&b, Linear, MAX).unwrap();
    let px = decode_level_rgba(P::Rgba16f, 1, 1, &out[b.len()..]).unwrap();
    assert_eq!(px[0], [-1., 0., 3., -0.5]);
}

#[test]
fn model_space_keeps_negative_z_and_two_channel_normals_rebuild_z() {
    let mut b = fixture(P::Rgba8 { srgb: false }, true, false, 2, 1, 1);
    b[148..].copy_from_slice(&[128, 128, 0, 17, 128, 128, 0, 17]);
    let out = add(&b, ModelSpaceNormal, MAX).unwrap();
    assert_eq!(&out[b.len()..], &[128, 128, 0, 17]);
    let mut b = fixture(P::Rg8, true, false, 2, 1, 1);
    b[148..].copy_from_slice(&[128, 128, 255, 128]);
    let out = add(&b, Normal, MAX).unwrap();
    assert!(out[b.len()].abs_diff(218) <= 1);
}

#[test]
fn vectors_are_unit_length_and_keep_data_alpha() {
    for content in [Normal, ModelSpaceNormal] {
        let mut b = fixture(P::Rgba8 { srgb: false }, true, false, 4, 4, 1);
        for (i, px) in b[148..].as_chunks_mut::<4>().0.iter_mut().enumerate() {
            px.copy_from_slice(if i % 2 == 0 {
                &[255, 128, 128, 20]
            } else {
                &[128, 255, 128, 80]
            });
        }
        let out = add(&b, content, MAX).unwrap();
        for px in decode_level_rgba(P::Rgba8 { srgb: false }, 5, 1, &out[b.len()..]).unwrap() {
            let len = px[..3]
                .iter()
                .map(|c| (c * 2. - 1.).powi(2))
                .sum::<f32>()
                .sqrt();
            assert!((len - 1.).abs() < 0.01);
            assert!((px[3] * 255. - 50.).abs() < 0.01);
        }
    }
}

#[test]
fn hdr_colour_and_linear_keep_highlights() {
    let mut b = fixture(P::Rgba16f, true, false, 2, 1, 1);
    b[148..].copy_from_slice(&[0, 64, 0, 68, 0, 60, 0, 60].repeat(2));
    let out = add(&b, Colour(Opaque), MAX).unwrap();
    assert_eq!(&out[b.len()..], &b[148..156]);
    let px = encoded_mip(P::Bc6hUf16, [0x4000, 0x4400, 0x3c00, 0x3c00], Linear);
    assert!(
        (px[0] - 2.).abs() < 0.1 && (px[1] - 4.).abs() < 0.1,
        "{px:?}"
    );
}

fn encoded_base(p: P, pixel: [u16; 4]) -> Vec<u8> {
    use engine::{
        config::{Subtype, Target},
        encode::{encode_level, EncodeCtx},
        presets::PresetRegistry,
        quantize::EncoderInput,
    };
    let mut profile = PresetRegistry::builtin()
        .unwrap()
        .base_profile(Target::Cs, Subtype::GenericData);
    profile.format = p.as_format().unwrap().0;
    let input = if profile.format.is_hdr() {
        EncoderInput::Hdr(vec![pixel; 16])
    } else {
        EncoderInput::Ldr(vec![pixel.map(|v| v as u8); 16])
    };
    let mut b = fixture(p, true, false, 4, 4, 1);
    b[148..].copy_from_slice(&encode_level(&input, 4, 4, &profile, &EncodeCtx::default()).unwrap());
    b
}

fn encoded_mip(p: P, pixel: [u16; 4], content: Content) -> [f32; 4] {
    let b = encoded_base(p, pixel);
    let out = add(&b, content, MAX).unwrap();
    decode_level_rgba(p, 2, 2, &out[b.len()..]).unwrap()[0]
}

#[test]
fn float_and_block_normals_renormalize_and_keep_alpha() {
    for content in [Normal, ModelSpaceNormal] {
        for p in [P::Rgba16f, P::Bc3 { srgb: false }, P::Bc7 { srgb: false }] {
            let src = if p == P::Rgba16f {
                [0x3a00, 0x3800, 0x3800, 0x3400]
            } else {
                [191, 128, 128, 64]
            };
            let px = encoded_mip(p, src, content);
            assert!(
                (px[0] - 1.).abs() < 0.02 && (px[3] - 0.25).abs() < 0.01,
                "{p:?} {content:?} {px:?}"
            );
        }
    }
}

#[test]
fn block_cutout_clears_the_margin() {
    for p in [P::Bc3 { srgb: false }, P::Bc7 { srgb: false }] {
        for a in [127, 128] {
            let px = encoded_mip(p, [64, 64, 64, a], Colour(Cutout { threshold: 127 }));
            let code = texcore::image::code8(px[3]);
            assert!(
                if a == 127 { code <= 125 } else { code >= 130 },
                "{p:?} {a} -> {code}"
            );
        }
    }
}

#[test]
fn cutout_ranks_positive_alpha_and_keeps_the_margin() {
    let mut b = fixture(P::Rgba8 { srgb: false }, true, false, 8, 8, 2);
    for (n, values, expected) in [
        (32, [0, 127, 100, 126], [0, 130, 100, 130]),
        (48, [0, 60, 0, 200], [0, 130, 0, 200]),
        (64, [0; 4], [0; 4]),
        (32, [20, 127, 128, 220], [20, 125, 130, 220]),
        (0, [20, 127, 128, 220], [20, 125, 130, 220]),
    ] {
        for (i, px) in b[148..].as_chunks_mut::<4>().0.iter_mut().enumerate() {
            px[3] = if i < 64 {
                if i < n {
                    255
                } else {
                    0
                }
            } else {
                values[(i - 64) / 8 * 2 + i % 4 / 2]
            };
        }
        let out = add(&b, Colour(Cutout { threshold: 127 }), MAX).unwrap();
        assert_eq!(
            out[b.len()..][..16]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| p[3])
                .collect::<Vec<_>>(),
            expected
        );
    }
}

#[test]
fn cutout_leaves_half_floats_already_two_codes_clear() {
    let mut b = fixture(P::Rgba16f, true, false, 2, 1, 1);
    for a in [0x3812u16, 0x37db] {
        for pixel in b[148..].as_chunks_mut::<8>().0 {
            pixel[6..].copy_from_slice(&a.to_le_bytes());
        }
        let out = add(&b, Colour(Cutout { threshold: 127 }), MAX).unwrap();
        assert_eq!(&out[b.len() + 6..], &a.to_le_bytes());
    }
}

#[test]
fn tiny_cutout_keeps_box_alpha_when_target_rounds_to_zero() {
    let mut b = fixture(P::Rgba8 { srgb: false }, true, false, 4, 4, 1);
    for (i, px) in b[148..].as_chunks_mut::<4>().0.iter_mut().enumerate() {
        px[3] = if i < 7 { 255 } else { 0 };
    }
    let out = add(&b, Colour(Cutout { threshold: 64 }), MAX).unwrap();
    assert_eq!(out.last(), Some(&112));
}

#[test]
fn threshold_255_leaves_opaque_alpha_alone() {
    for p in [P::Rgba8 { srgb: false }, P::Bc1 { srgb: false }] {
        let mut b = fixture(p, true, false, 2, 2, 1);
        b[148..].fill(if matches!(p, P::Bc1 { .. }) { 0 } else { 255 });
        let out = add(&b, Colour(Cutout { threshold: 255 }), MAX).unwrap();
        assert_eq!(
            decode_level_rgba(p, 1, 1, &out[b.len()..]).unwrap()[0][3],
            1.
        );
    }
}

#[test]
fn bc1_transparency_requires_both_content_and_top_alpha() {
    for transparent in [true, false] {
        let mut b = fixture(P::Bc1 { srgb: false }, false, false, 8, 8, 2);
        b[128..].fill(0);
        if transparent {
            b[132..136].fill(255);
        }
        // Only the upper left 2x2 has three transparent texels, below the blend cut.
        b[160..].copy_from_slice(&[0, 0, 255, 255, 0x3f, 0x57, 0xbb, 0xaa]);
        for content in [
            Linear,
            Normal,
            ModelSpaceNormal,
            Colour(Opaque),
            Colour(Blend),
            Colour(Cutout { threshold: 127 }),
        ] {
            let f = read_dds(&add(&b, content, MAX).unwrap()).unwrap();
            for (w, h, r) in &f.levels[2..] {
                let block = &f.data[r.clone()];
                let px = decode_level_rgba(f.format, *w, *h, block).unwrap();
                let holes = if transparent && matches!(content, Colour(Blend | Cutout { .. })) {
                    px.len() / 4
                } else {
                    0
                };
                assert_eq!(
                    px.iter().filter(|c| c[3] == 0.).count(),
                    holes,
                    "{content:?}"
                );
                if !transparent || !matches!(content, Colour(Blend | Cutout { .. })) {
                    assert!(
                        u16::from_le_bytes([block[0], block[1]])
                            > u16::from_le_bytes([block[2], block[3]])
                    );
                }
            }
        }
    }
}

#[test]
fn signed_half_nonfinite_samples_are_sanitized_before_filtering() {
    let mut b = fixture(P::Rgba16f, true, false, 2, 1, 1);
    b[148..].copy_from_slice(&[0, 124, 0, 252, 0, 126, 0, 124, 0, 0, 0, 0, 0, 64, 0, 124]);
    let out = add(&b, Linear, MAX).unwrap();
    assert_eq!(
        decode_level_rgba(P::Rgba16f, 1, 1, &out[b.len()..]).unwrap()[0],
        [32752., -32752., 1., 65504.]
    );
}

fn check_premultiplied(src: &[u8], tag: &str) {
    let reason = format!("{tag} stores premultiplied alpha; sdc mip can only resize it");
    let header = read_dds_header(src, src.len() as u64).unwrap();
    assert_eq!(levels_to_add(&header).unwrap_err().to_string(), reason);
    for content in [
        Colour(Opaque),
        Colour(Data),
        Colour(Blend),
        Colour(Cutout { threshold: 127 }),
        Normal,
        ModelSpaceNormal,
        Linear,
    ] {
        for edit in [add, replace] {
            assert_eq!(edit(src, content, MAX).unwrap_err().to_string(), reason);
        }
    }
}

#[test]
fn dx10_premultiplied_mode_matters_only_for_formats_with_alpha() {
    let mut opaque = fixture(P::Rgba8 { srgb: false }, true, false, 8, 8, 1);
    put(&mut opaque, 144, 3);
    add(&opaque, Colour(Opaque), MAX).unwrap();
    for (p, dx) in formats() {
        if !dx {
            continue;
        }
        let mut src = fixture(p, true, false, 8, 8, 2);
        for mode in [2, 0x8000_000a] {
            put(&mut src, 144, mode);
            if matches!(
                p,
                P::Rgba8 { .. }
                    | P::Bgra8 { .. }
                    | P::Rgba16f
                    | P::Rgba32f
                    | P::Bc1 { .. }
                    | P::Bc2 { .. }
                    | P::Bc3 { .. }
                    | P::Bc7 { .. }
            ) {
                check_premultiplied(&src, "DX10");
                let smaller = resize(&src, 4).unwrap();
                assert_eq!(smaller[144..148], src[144..148]);
                assert_eq!(smaller[148..], src[148 + p.level_size(8, 8)..]);
            } else if p != P::Bc6hSf16 {
                add(&src, Linear, MAX).unwrap();
            }
        }
    }
}

#[test]
fn premultiplied_fourccs_allow_only_resize() {
    for (tag, format) in [
        ("DXT2", P::Bc2 { srgb: false }),
        ("DXT4", P::Bc3 { srgb: false }),
    ] {
        let mut src = fixture(format, false, false, 8, 8, 2);
        src[84..88].copy_from_slice(tag.as_bytes());
        check_premultiplied(&src, tag);
        let smaller = resize(&src, 4).unwrap();
        assert_eq!(&smaller[84..88], tag.as_bytes());
        assert_eq!(&smaller[128..], &src[128 + 64..]);
    }
}

#[test]
fn bc2_keeps_the_header_and_retained_blocks() {
    for (dx10, srgb) in [(false, false), (true, false), (true, true)] {
        let p = P::Bc2 { srgb };
        for (w, h, n) in [(3, 2, 1), (23, 11, 1), (23, 11, 2)] {
            let make = |levels| fixture(p, dx10, false, w, h, levels);
            let src = make(n);
            let top = make(1);
            let full = make(full_chain_len(w, h));
            let added = add(&src, Colour(Blend), MAX).unwrap();
            let replaced = replace(&src, Colour(Blend), MAX).unwrap();
            assert_eq!(&added[..src.len()], &full[..src.len()]);
            assert_eq!(&replaced[..top.len()], &full[..top.len()]);
            assert_eq!(replaced, add(&top, Colour(Blend), MAX).unwrap());
            for bytes in [added, replaced] {
                assert_eq!(bytes.len(), full.len());
                assert_eq!(read_dds(&bytes).unwrap().format, p);
            }
        }
    }
}

#[test]
fn bc2_blend_decodes_all_sixteen_nibbles_in_texel_order() {
    let p = P::Bc2 { srgb: false };
    let mut src = fixture(p, false, false, 8, 8, 1);
    // Each 2x2 square becomes one texel of the first new block.
    for (block, start) in src[128..]
        .as_chunks_mut::<16>()
        .0
        .iter_mut()
        .zip([0, 2, 8, 10])
    {
        for (row, values) in block[..8].as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let first = start + (row / 2) as u8 * 4;
            values.copy_from_slice(&[first * 17, (first + 1) * 17]);
        }
    }
    let bytes = add(&src, Colour(Blend), MAX).unwrap();
    let block = &bytes[src.len()..src.len() + 16];
    assert_eq!(block[..8], [0x10, 0x32, 0x54, 0x76, 0x98, 0xba, 0xdc, 0xfe]);
    let decoded = decode_level_rgba(p, 4, 4, block).unwrap();
    for (i, px) in decoded.iter().enumerate() {
        assert_eq!(code8(px[3]), i as u8 * 17);
    }
    // Halfway between two nibbles rounds up at the 8-bit quantizer.
    let mut pair = fixture(p, false, false, 2, 1, 1);
    pair[128] = 0x10;
    let tail = add(&pair, Colour(Blend), MAX).unwrap();
    assert_eq!(&tail[pair.len()..pair.len() + 8], &[0x11; 8]);

    // Fifteen texels at 17 and seventeen at zero average to 255/32.
    // The 1x1 alpha rounds to code 8, just below the first nonzero nibble.
    let mut sparse = fixture(p, false, false, 8, 4, 1);
    sparse[128..136].fill(0x11);
    sparse[135] = 0x01;
    sparse[144..152].fill(0);
    let tail = add(&sparse, Colour(Blend), MAX).unwrap();
    assert_eq!(&tail[tail.len() - 16..tail.len() - 8], &[0; 8]);
}

#[test]
fn bc2_colour_matches_the_best_bc3_colour_including_partial_blocks() {
    let mut src = fixture(P::Bc2 { srgb: false }, false, false, 23, 11, 1);
    let mut other = fixture(P::Bc3 { srgb: false }, false, false, 23, 11, 1);
    for b in [&mut src, &mut other] {
        for block in b[128..].as_chunks_mut::<16>().0 {
            block[..8].fill(255);
        }
    }
    for effort in [Effort::Fast, Effort::Default, Effort::Max] {
        for content in [Colour(Blend), Linear, Normal, ModelSpaceNormal] {
            let bc2 = add(&src, content, Options::new(effort)).unwrap();
            let bc3 = add(&other, content, Options::new(effort)).unwrap();
            assert_eq!(&bc2[84..88], b"DXT3");
            assert_eq!(bc2.len(), bc3.len());
            for (a, b) in bc2[src.len()..]
                .as_chunks::<16>()
                .0
                .iter()
                .zip(bc3[other.len()..].as_chunks::<16>().0)
            {
                assert_eq!(&a[8..], &b[8..], "{content:?}");
            }
        }
    }
}

#[test]
fn bc2_rounds_to_the_nearest_code_on_the_fitted_side() {
    let p = P::Bc2 { srgb: false };
    // Half the top passes. The smaller level forces the fit to move texels
    // within two codes of the cut, less than half a BC2 step.
    for low in [true, false] {
        let mut src = fixture(p, false, false, 16, 16, 2);
        let mut rgba = fixture(P::Rgba8 { srgb: false }, true, false, 16, 16, 2);
        for (i, block) in src[128..].as_chunks_mut::<16>().0.iter_mut().enumerate() {
            if i < 16 {
                block[..8].fill(0xf0);
            } else if low {
                block[..8].copy_from_slice(&[1, 1, 0, 0, 1, 1, 0, 0]);
            } else {
                block[..8].fill(255);
            }
        }
        let before = read_dds(&src).unwrap();
        let mut dst = rgba[148..].as_chunks_mut::<4>().0.iter_mut();
        for (w, h, r) in &before.levels {
            for px in decode_level_rgba(p, *w, *h, &before.data[r.clone()]).unwrap() {
                dst.next().unwrap()[3] = code8(px[3]);
            }
        }
        for alpha in [
            Blend,
            Data,
            Cutout { threshold: 0 },
            Cutout { threshold: 1 },
            Cutout { threshold: 119 },
            Cutout { threshold: 127 },
            Cutout { threshold: 128 },
            Cutout { threshold: 135 },
            Cutout { threshold: 254 },
            Cutout { threshold: 255 },
        ] {
            let encoded = add(&src, Colour(alpha), MAX).unwrap();
            let fitted = add(&rgba, Colour(alpha), MAX).unwrap();
            let mut reference = fitted[rgba.len()..]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|px| px[3]);
            let result = read_dds(&encoded).unwrap();
            for (w, h, r) in &result.levels[2..] {
                let decoded = decode_level_rgba(p, *w, *h, &result.data[r.clone()]).unwrap();
                let passes = |a: u8| matches!(alpha, Cutout { threshold } if a > threshold);
                let fit: Vec<_> = reference.by_ref().take(decoded.len()).collect();
                let count = decoded.iter().filter(|px| passes(code8(px[3]))).count();
                assert_eq!(
                    count,
                    fit.iter().filter(|&&a| passes(a)).count(),
                    "{alpha:?} {w}x{h}"
                );
                for (px, a) in decoded.iter().zip(fit) {
                    let nearest = (0..=15)
                        .map(|n| n * 17u8)
                        .filter(|&c| passes(c) == passes(a))
                        .min_by_key(|&c| c.abs_diff(a))
                        .unwrap();
                    assert_eq!(code8(px[3]), nearest, "{alpha:?} {w}x{h} alpha {a}");
                }
            }
            assert!(reference.next().is_none());
        }
    }
}

#[test]
fn resize_and_add_commute_on_shared_mips() {
    for p in [P::Bc2 { srgb: false }, P::Bc3 { srgb: false }, P::R8] {
        let b = fixture(p, true, false, 32, 16, 3);
        let a = resize(&add(&b, Linear, MAX).unwrap(), 16).unwrap();
        let c = resize(&b, 16).unwrap();
        let d = add(&c, Linear, MAX).unwrap();
        assert_eq!(a, d);
        assert_eq!(&a[148..c.len()], &c[148..]);
    }
}

#[test]
fn compression_layouts_and_refusals() {
    use engine::mip_edit::compress;
    for (p, dx) in formats() {
        let src = fixture(p, dx, false, 4, 16, 4);
        let result = compress(&src, Linear, Effort::Fast);
        let expected = match p {
            P::Rgba8 { srgb } | P::Bgra8 { srgb } => P::Bc7 { srgb },
            P::Bgrx8 | P::Rgb8 => P::Bc7 { srgb: false },
            P::Rg8 => P::Bc5,
            P::R8 => P::Bc4,
            _ => {
                let err = result.unwrap_err().to_string().to_ascii_lowercase();
                let name = match p {
                    P::Bc6hSf16 => "bc6h sf16".to_string(),
                    P::Bc6hUf16 => "bc6h uf16".to_string(),
                    P::La8 => "a8l8".to_string(),
                    P::R16 => "l16".to_string(),
                    _ => format!("{p:?}")
                        .split_whitespace()
                        .next()
                        .unwrap()
                        .to_ascii_lowercase(),
                };
                assert!(err.contains(&name), "{p:?} {err}");
                continue;
            }
        };
        let out = read_dds(&result.unwrap()).unwrap();
        assert_eq!(out.format, expected);
        assert_eq!((out.width, out.height, out.levels.len()), (4, 16, 4));
        assert_eq!(out.dx10.unwrap().misc2, u32::from(dx));
    }
    for (w, h) in [(6, 4), (4, 7), (1, 8)] {
        assert!(matches!(
            compress(&fixture(P::R8, true, false, w, h, 1), Linear, Effort::Fast),
            Err(Refused::BlockSize)
        ));
    }
    let mut array = fixture(P::Rg8, true, false, 4, 4, 1);
    put(&mut array, 140, 2);
    array.extend_from_within(148..);
    assert!(matches!(
        compress(&array, Linear, Effort::Max),
        Err(Refused::Array)
    ));
}

#[test]
fn grass_needs_both_the_corner_and_the_bottom_share() {
    use engine::mip_edit::is_complex_grass;
    let p = P::Rgba8 { srgb: false };
    let mut src = fixture(p, true, false, 10, 20, 1);
    src[148 + 400..]
        .as_chunks_mut::<4>()
        .0
        .fill([128, 128, 255, 72]);
    src[148 + 400..148 + 404].fill(0);
    assert!(is_complex_grass(&src).unwrap());
    src[148 + 404..148 + 408].fill(0);
    assert!(!is_complex_grass(&src).unwrap());
    src[148 + 404..148 + 408].copy_from_slice(&[128, 128, 255, 99]);
    src[148 + 760..148 + 764].copy_from_slice(&[128, 128, 248, 77]);
    assert!(!is_complex_grass(&src).unwrap());
    assert!(!is_complex_grass(&fixture(p, true, false, 10, 19, 1)).unwrap());
    assert!(is_complex_grass(&fixture(p, true, true, 8, 8, 1)).is_err());
    assert!(is_complex_grass(&src[..160]).is_err());
}

#[test]
fn grass_bc1_uses_the_last_real_row_of_the_bottom_left_block() {
    use engine::mip_edit::is_complex_grass;
    let mut bc = fixture(P::Bc1 { srgb: false }, false, false, 5, 10, 1);
    let blocks = bc[128..].as_chunks_mut::<8>().0;
    // Blue endpoints 255 and 231. Selector 2 gives 247, within the bottom
    // half's 0.1 tolerance but outside the corner's 0.03 tolerance.
    blocks.fill([0x1f, 0x84, 0x1c, 0x84, 0x55, 0x55, 0x55, 0x55]);
    for block in &mut blocks[2..4] {
        block[5..].fill(0); // rows 5..8
    }
    for block in &mut blocks[4..] {
        block[4..6].copy_from_slice(&[2, 0]); // rows 8 and 9, then padding
    }
    assert!(is_complex_grass(&bc).unwrap());
    bc[128 + 4 * 8 + 5] = 2;
    assert!(!is_complex_grass(&bc).unwrap());
}

#[test]
fn grass_needs_three_stored_colour_channels() {
    use engine::mip_edit::is_complex_grass;
    // Missing blue decodes as zero for XY. Replicated grey 201 also
    // looks unit length after mapping to signed components.
    let mut positives = Vec::new();
    for (p, dx, code) in [
        (P::Bc5, true, 128),
        (P::Rg8, true, 128),
        (P::Bc4, true, 201),
        (P::R8, true, 201),
        (P::R8, false, 201), // legacy L8
        (P::R16, false, 201),
        (P::La8, false, 201),
    ] {
        let mut src = fixture(p, dx, false, 4, 8, 1);
        let data = &mut src[if dx { 148 } else { 128 }..];
        if p.block_bytes().is_some() {
            data.as_chunks_mut::<8>()
                .0
                .fill([code, 0, 0, 0, 0, 0, 0, 0]);
        } else {
            data.fill(code);
        }
        if is_complex_grass(&src).unwrap() {
            positives.push((p, dx));
        }
    }
    assert!(
        positives.is_empty(),
        "false positives (format, DX10): {positives:?}"
    );
}

#[test]
fn bake_refuses_float_destinations() {
    use engine::mip_edit::Bake;
    let mut normal = fixture(P::Rg8, true, false, 4, 4, 1);
    normal[148..].fill(128);
    for p in [P::Rgba16f, P::Bc6hUf16] {
        let src = encoded_base(p, [0x4000, 0x4000, 0x3800, 0x3c00]);
        for edit in [add, replace] {
            edit(&src, Linear, MAX).unwrap();
            for bake in [Bake::Roughness(&normal), Bake::Gloss(&normal)] {
                let opt = Options {
                    bake: Some(bake),
                    ..MAX
                };
                let err = edit(&src, Linear, opt).unwrap_err();
                assert_eq!(
                    err.to_string(),
                    "Cannot bake variance into a floating-point texture (RGBA16F or BC6H)."
                );
            }
        }
    }
}

#[test]
fn bake_rejects_bad_normals_and_non_linear_content() {
    use engine::mip_edit::Bake;
    let src = fixture(P::Rg8, true, false, 8, 8, 1);
    let mut array = src.clone();
    put(&mut array, 140, 2);
    array.extend_from_within(148..);
    for bad in [&src[..150], &array, &fixture(P::Rg8, true, true, 8, 8, 1)] {
        let opt = Options {
            bake: Some(Bake::Roughness(bad)),
            ..MAX
        };
        assert!(replace(&src, Linear, opt)
            .unwrap_err()
            .to_string()
            .to_lowercase()
            .contains("normal"));
    }
    let opt = Options {
        bake: Some(Bake::Gloss(&src)),
        ..MAX
    };
    for content in [Normal, ModelSpaceNormal, Colour(Opaque), Colour(Data)] {
        assert!(add(&src, content, opt).is_err());
    }
    assert!(engine::mip_edit::prepare_opaque(&src, true, opt).is_err());
}

#[test]
fn adding_below_the_top_discards_variance_already_baked() {
    use engine::mip_edit::Bake;
    let mut src = fixture(P::Rgba8 { srgb: false }, true, false, 16, 16, 3);
    src[148..].as_chunks_mut::<4>().0.fill([30, 225, 97, 163]);
    let mut normal = fixture(P::Rg8, true, false, 16, 16, 1);
    for (i, px) in normal[148..].as_chunks_mut::<2>().0.iter_mut().enumerate() {
        *px = [if i % 2 == 0 { 191 } else { 64 }, 128];
    }
    let plain = add(&src, Linear, MAX).unwrap();
    fn with(n: &[u8]) -> Options<'_> {
        Options {
            bake: Some(Bake::Roughness(n)),
            ..MAX
        }
    }
    assert_eq!(add(&src, Linear, with(&normal)).unwrap(), plain);
    assert_ne!(
        replace(&src, Linear, with(&normal)).unwrap(),
        replace(&src, Linear, MAX).unwrap()
    );
    for (i, px) in normal[148..].as_chunks_mut::<2>().0.iter_mut().enumerate() {
        px[1] = if (i / 4) % 2 == 0 { 150 } else { 105 };
    }
    let baked = add(&src, Linear, with(&normal)).unwrap();
    assert_eq!(&baked[148..src.len()], &src[148..]);
    assert!(baked[src.len()] > 30);
    assert_eq!(&baked[src.len() + 1..src.len() + 4], &[225, 97, 163]);
}
