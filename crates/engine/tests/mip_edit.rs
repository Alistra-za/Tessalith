#[path = "../../texcore/tests/support/mip.rs"]
mod mip;
use engine::mip_edit::{
    add, levels_to_add, replace, resize, Alpha::*, Content, Content::*, Refused,
};
use mip::{fixture, formats, put};
use texcore::dds::{full_chain_len, read_dds, read_dds_header, DdsPixelFormat as P};
use texcore::decode::decode_level_rgba;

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
        assert!(matches!(edit(&array, Linear), Err(Refused::Array)));
        let cube = fixture(P::R8, true, true, 8, 8, 2);
        assert!(matches!(edit(&cube, Linear), Err(Refused::Cube)));
        let single = fixture(P::R8, true, false, 1, 1, 1);
        assert!(matches!(edit(&single, Linear), Err(Refused::NothingToDo)));
        assert!(matches!(
            edit(&b[..b.len() - 1], Linear),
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
        let output = replace(&input, Linear).unwrap();
        assert_eq!(output, add(&top, Linear).unwrap(), "{p:?}");
        let offset = read_dds(&top).unwrap().payload_offset();
        let before = &top[offset..];
        let after = &output[offset..top.len()];
        if let P::Bc2 { srgb } = p {
            assert_eq!(read_dds(&output).unwrap().format, P::Bc3 { srgb });
            for (a, b) in before
                .as_chunks::<16>()
                .0
                .iter()
                .zip(after.as_chunks::<16>().0)
            {
                assert_eq!(&a[8..], &b[8..]);
            }
        } else {
            assert_eq!(before, after, "{p:?}");
        }
    }
}

#[test]
fn fills_only_missing_levels_in_every_encodable_layout() {
    for (p, dx) in formats() {
        if matches!(p, P::Bc2 { .. } | P::Bc6hSf16 | P::La8 | P::Rgba32f) {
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
            let out = add(&b, Linear).unwrap();
            assert_eq!(&out[..prefix.len()], prefix);
            let f = read_dds(&out).unwrap();
            assert_eq!(f.format, p);
            assert_eq!(f.levels.len(), count);
            let (x, y, last) = f.levels.last().unwrap();
            assert_eq!((*x, *y, last.end), (1, 1, f.data.len()), "{p:?}");
            assert!(matches!(add(&out, Linear), Err(Refused::NothingToDo)));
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
            let out = add(&b, content).unwrap();
            assert_eq!(&out[164..], &[grey, grey, grey, 255]);
        }
    }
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
        let out = add(&b, Linear).unwrap();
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
    let out = add(&b, Linear).unwrap();
    let px = decode_level_rgba(P::Rgba16f, 1, 1, &out[b.len()..]).unwrap();
    assert_eq!(px[0], [-1., 0., 3., -0.5]);
}

#[test]
fn model_space_keeps_negative_z_and_two_channel_normals_rebuild_z() {
    let mut b = fixture(P::Rgba8 { srgb: false }, true, false, 2, 1, 1);
    b[148..].copy_from_slice(&[128, 128, 0, 17, 128, 128, 0, 17]);
    let out = add(&b, ModelSpaceNormal).unwrap();
    assert_eq!(&out[b.len()..], &[128, 128, 0, 17]);
    let mut b = fixture(P::Rg8, true, false, 2, 1, 1);
    b[148..].copy_from_slice(&[128, 128, 255, 128]);
    let out = add(&b, Normal).unwrap();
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
        let out = add(&b, content).unwrap();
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
    let out = add(&b, Colour(Opaque)).unwrap();
    assert_eq!(&out[b.len()..], &b[148..156]);
    let px = encoded_mip(P::Bc6hUf16, [0x4000, 0x4400, 0x3c00, 0x3c00], Linear);
    assert!(
        (px[0] - 2.).abs() < 0.1 && (px[1] - 4.).abs() < 0.1,
        "{px:?}"
    );
}

fn encoded_mip(p: P, pixel: [u16; 4], content: Content) -> [f32; 4] {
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
    let out = add(&b, content).unwrap();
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
        let out = add(&b, Colour(Cutout { threshold: 127 })).unwrap();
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
        let out = add(&b, Colour(Cutout { threshold: 127 })).unwrap();
        assert_eq!(&out[b.len() + 6..], &a.to_le_bytes());
    }
}

#[test]
fn tiny_cutout_keeps_box_alpha_when_target_rounds_to_zero() {
    let mut b = fixture(P::Rgba8 { srgb: false }, true, false, 4, 4, 1);
    for (i, px) in b[148..].as_chunks_mut::<4>().0.iter_mut().enumerate() {
        px[3] = if i < 7 { 255 } else { 0 };
    }
    let out = add(&b, Colour(Cutout { threshold: 64 })).unwrap();
    assert_eq!(out.last(), Some(&112));
}

#[test]
fn threshold_255_leaves_opaque_alpha_alone() {
    for p in [P::Rgba8 { srgb: false }, P::Bc1 { srgb: false }] {
        let mut b = fixture(p, true, false, 2, 2, 1);
        b[148..].fill(if matches!(p, P::Bc1 { .. }) { 0 } else { 255 });
        let out = add(&b, Colour(Cutout { threshold: 255 })).unwrap();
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
            let f = read_dds(&add(&b, content).unwrap()).unwrap();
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
    let out = add(&b, Linear).unwrap();
    assert_eq!(
        decode_level_rgba(P::Rgba16f, 1, 1, &out[b.len()..]).unwrap()[0],
        [32752., -32752., 1., 65504.]
    );
}

#[test]
fn bc2_converts_only_old_alpha_and_format_when_adding_mips() {
    for (fourcc, new_code, dxgi) in [
        (*b"DXT2", *b"DXT4", 0),
        (*b"DXT3", *b"DXT5", 0),
        (*b"DX10", *b"DX10", 74),
        (*b"DX10", *b"DX10", 75),
    ] {
        let p = P::Bc2 { srgb: dxgi == 75 };
        let mut b = fixture(p, dxgi != 0, false, 23, 11, 2);
        b[84..88].copy_from_slice(&fourcc);
        let old = read_dds(&b).unwrap();
        let off = old.payload_offset();
        assert_eq!(levels_to_add(&old).unwrap(), 3);
        b[off..off + 8].fill(0);
        b[off + 16..off + 24].fill(255);
        let mut expected = b[..off].to_vec();
        put(&mut expected, 28, 5);
        expected[84..88].copy_from_slice(&new_code);
        if dxgi != 0 {
            put(&mut expected, 128, dxgi + 3);
        }
        let out = add(&b, Linear).unwrap();
        assert_eq!(&out[..off], expected);
        let new = read_dds(&out).unwrap();
        assert_eq!(new.format, P::Bc3 { srgb: dxgi == 75 });
        assert_eq!(new.levels[..2], old.levels);
        assert_eq!(new.levels.len(), 5);
        for (i, (a, c)) in b[off..]
            .as_chunks::<16>()
            .0
            .iter()
            .zip(new.data.as_chunks::<16>().0.iter())
            .enumerate()
        {
            assert_eq!(&a[8..], &c[8..]);
            let px = decode_level_rgba(new.format, 4, 4, c).unwrap();
            if i < 2 {
                assert!(px.iter().all(|v| v[3] == i as f32));
            }
        }
        let mut full = fixture(p, dxgi != 0, false, 23, 11, 5);
        full[84..88].copy_from_slice(&fourcc);
        assert!(matches!(add(&full, Linear), Err(Refused::NothingToDo)));
    }
}

#[test]
fn bc2_filters_original_alpha_and_fits_to_the_top() {
    let p = P::Bc2 { srgb: false };
    let mut b = fixture(p, false, false, 2, 1, 1);
    b[128..136].copy_from_slice(&[0x10, 0x32, 0x54, 0x76, 0x98, 0xba, 0xdc, 0xfe]);
    let bc3 = P::Bc3 { srgb: false };
    for content in [Linear, Colour(Cutout { threshold: 255 })] {
        let out = add(&b, content).unwrap();
        let last = decode_level_rgba(bc3, 1, 1, &out[b.len()..]).unwrap();
        assert_eq!(texcore::image::code8(last[0][3]), 9);
    }
    let mut b = fixture(p, false, false, 8, 8, 2);
    b[128..176].fill(255);
    b[176..192].fill(0);
    b[192..].fill(0x44);
    let out = add(&b, Colour(Cutout { threshold: 100 })).unwrap();
    let px = decode_level_rgba(bc3, 2, 2, &out[b.len()..]).unwrap();
    assert_eq!(
        px.iter()
            .filter(|v| texcore::image::code8(v[3]) > 100)
            .count(),
        3
    );
}

#[test]
fn bc2_default_cut_and_disabled_cut() {
    let mut b = fixture(P::Bc2 { srgb: false }, false, false, 4, 4, 1);
    let unpack =
        |a: &[u8]| std::array::from_fn::<_, 16, _>(|i| ((a[i / 2] >> (4 * (i % 2))) & 15) * 17);
    // Raw encoding crosses 128 on this block.
    b[128..136].copy_from_slice(&[119, 109, 216, 148, 130, 115, 244, 198]);
    for content in [Colour(Blend), Linear] {
        let out = add(&b, content).unwrap();
        let px = decode_level_rgba(P::Bc3 { srgb: false }, 4, 4, &out[128..144]).unwrap();
        for (before, p) in unpack(&b[128..]).into_iter().zip(px) {
            let after = texcore::image::code8(p[3]);
            assert_eq!(before < 128, after < 128, "{content:?} {before} -> {after}");
            assert!(before.abs_diff(after) <= 17);
        }
    }
    // A cut at 255 would trigger fallback, but threshold 255 disables the guard.
    b[128..136].copy_from_slice(&[240, 254, 240, 254, 160, 45, 217, 8]);
    let out = add(&b, Colour(Cutout { threshold: 255 })).unwrap();
    assert_eq!(
        &out[128..136],
        bcenc::bc4_encode_alpha_max(&unpack(&b[128..]), 128)
    );
}

#[test]
fn bc2_old_alpha_stays_on_its_side_of_every_cut() {
    let mut seed = 42u32;
    let mut rand = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 28) as u8
    };
    for hard in [false, true] {
        let (mut bad_blocks, mut flips, mut peak) = (0, 0, 0);
        for cut in 1..=255u8 {
            let mut b = fixture(P::Bc2 { srgb: false }, false, false, 32, 32, 4);
            b[128..].fill(0);
            for block in b[128..].as_chunks_mut::<16>().0.iter_mut().take(64) {
                for byte in &mut block[..8] {
                    *byte = rand() | rand() << 4;
                }
                if hard {
                    let lo = (cut - 1) / 17;
                    block[..4].copy_from_slice(&[
                        240,
                        lo | ((lo + 1) << 4),
                        240,
                        lo | ((lo + 1) << 4),
                    ]);
                }
            }
            let out = add(&b, Colour(Cutout { threshold: cut - 1 })).unwrap();
            for (a, c) in b[128..]
                .as_chunks::<16>()
                .0
                .iter()
                .zip(out[128..].as_chunks::<16>().0.iter())
                .take(64)
            {
                let alpha = std::array::from_fn(|i| ((a[i / 2] >> (4 * (i % 2))) & 15) * 17);
                let mut raw = *a;
                raw[..8].copy_from_slice(&bcenc::bc4_encode_alpha_max(&alpha, cut));
                let decode =
                    |block: &[u8]| decode_level_rgba(P::Bc3 { srgb: false }, 4, 4, block).unwrap();
                let count = alpha
                    .iter()
                    .zip(decode(&raw))
                    .filter(|(x, p)| (**x < cut) != (texcore::image::code8(p[3]) < cut))
                    .count();
                if count == 0 {
                    assert_eq!(c, &raw);
                } else {
                    bad_blocks += 1;
                    flips += count;
                }
                for (before, p) in alpha.into_iter().zip(decode(c)) {
                    let after = texcore::image::code8(p[3]);
                    assert_eq!(before < cut, after < cut, "{cut} {before} -> {after}");
                    let error = before.abs_diff(after);
                    assert!(error <= if count == 0 { 26 } else { 17 });
                    peak = peak.max(error);
                }
            }
        }
        println!(
            "hard={hard} raw bad blocks={bad_blocks}/16320 raw flips={flips} final peak={peak}"
        );
    }
}

#[test]
fn resize_and_add_commute_on_shared_mips() {
    for p in [P::Bc3 { srgb: false }, P::R8] {
        let b = fixture(p, true, false, 32, 16, 3);
        let a = resize(&add(&b, Linear).unwrap(), 16).unwrap();
        let c = resize(&b, 16).unwrap();
        let d = add(&c, Linear).unwrap();
        assert_eq!(a, d);
        assert_eq!(&a[148..c.len()], &c[148..]);
    }
}
