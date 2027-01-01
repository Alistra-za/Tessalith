#[path = "support/mip.rs"]
mod mip;
use mip::{fixture, formats, put};
use texcore::dds::{full_chain_len, read_dds, read_dds_header, DdsPixelFormat as P};
use texcore::mip_edit::{levels_to_drop, resize, Refused};

#[test]
fn resize_keeps_every_face_level_and_header_byte() {
    for (p, dx) in formats() {
        for cube in [false, true] {
            let mut input = fixture(p, dx, cube, 32, 32, 6);
            let old = read_dds(&input).unwrap();
            assert_eq!(old.format, p);
            input.extend_from_slice(b"trailer");
            let header = old.payload_offset();
            let preview = read_dds_header(&input[..header], input.len() as u64).unwrap();
            assert_eq!(levels_to_drop(&preview, 9).unwrap(), 2);
            let output = resize(&input, 9).unwrap();
            let new = read_dds(&output).unwrap();
            let mut expected = input[..header].to_vec();
            put(&mut expected, 12, 8);
            put(&mut expected, 16, 8);
            put(
                &mut expected,
                20,
                p.level_size(8, if p.block_bytes().is_some() { 8 } else { 1 }) as u32,
            );
            put(&mut expected, 28, 4);
            for face in old.surfaces().chunks(6) {
                for (_, _, r) in &face[2..] {
                    expected.extend_from_slice(&old.data[r.clone()]);
                }
            }
            assert_eq!(new.levels.len(), 4);
            assert_eq!(output, expected, "{p:?}, dx10 {dx}, cube {cube}");
        }
    }
}

#[test]
fn patches_only_recognised_sizes_and_counts_real_levels() {
    for p in [P::Bc1 { srgb: false }, P::Rg8] {
        for (before, after) in [
            (0, 0),
            (1234567, 1234567),
            (p.level_size(16, 8), p.level_size(8, 4)),
            (p.level_size(16, 1), p.level_size(8, 1)),
        ] {
            let mut b = fixture(p, true, false, 16, 8, 5);
            put(&mut b, 28, u32::MAX);
            put(&mut b, 20, before as u32);
            let out = read_dds(&resize(&b, 8).unwrap()).unwrap();
            assert_eq!(out.mip_count, 4);
            assert_eq!(out.linear_size as usize, after);
        }
    }
}

#[test]
fn odd_and_thin_textures_clamp_short_side() {
    for (w, h, x, y) in [(17, 9, 8, 4), (1, 19, 1, 9), (19, 1, 9, 1), (23, 13, 5, 3)] {
        let b = fixture(P::R8, true, false, w, h, full_chain_len(w, h));
        let f = read_dds(&resize(&b, 9).unwrap()).unwrap();
        assert_eq!((f.width, f.height), (x, y));
    }
    let bc = P::Bc3 { srgb: false };
    assert!(resize(&fixture(bc, true, false, 17, 9, 4), 8).is_ok());
    for (w, h) in [(18, 8), (16, 10), (8, 4)] {
        assert!(matches!(
            resize(&fixture(bc, true, false, w, h, 3), w / 2),
            Err(Refused::BlockSize)
        ));
    }
}

#[test]
fn preview_and_no_op() {
    let b = fixture(P::R8, true, false, 9, 4, 1);
    let f = read_dds_header(&b[..148], b.len() as u64).unwrap();
    assert_eq!(levels_to_drop(&f, 9).unwrap(), 0);
    assert!(matches!(resize(&b, 9), Err(Refused::NothingToDo)));
    assert!(matches!(levels_to_drop(&f, 8), Err(Refused::TooFewMips)));
    assert!(matches!(resize(&b, 8), Err(Refused::TooFewMips)));
    assert!(matches!(resize(&b, 0), Err(Refused::ZeroLimit)));
}

#[test]
fn rejects_unsupported_shapes() {
    let mut array = fixture(P::R8, true, false, 8, 8, 2);
    put(&mut array, 140, 2);
    array.extend_from_within(148..);
    let f = read_dds(&array).unwrap();
    assert!(matches!(levels_to_drop(&f, 4), Err(Refused::Array)));
    assert!(matches!(resize(&array, 4), Err(Refused::Array)));
    for (offset, value) in [
        (132, 4),
        (132, 0),
        (140, 0),
        (112, 0x200000),
        (128, 1234),
        (12, 0),
        (16, u32::MAX),
    ] {
        let mut b = fixture(P::R8, true, false, 8, 8, 2);
        put(&mut b, offset, value);
        let check = |error| match (offset, value) {
            (132 | 140, 0) => assert!(matches!(error, Refused::InvalidShape)),
            _ => assert!(matches!(error, Refused::Invalid(_))),
        };
        check(resize(&b, 4).unwrap_err());
    }
}

#[test]
fn rejects_truncated_and_random_input() {
    let mut random = 123u32;
    for dx in [false, true] {
        let b = fixture(P::Bc1 { srgb: false }, dx, true, 8, 8, 4);
        for n in 0..b.len() {
            assert!(matches!(resize(&b[..n], 4), Err(Refused::Invalid(_))));
            let noise: Vec<_> = (0..n)
                .map(|_| {
                    random = random.wrapping_mul(1664525).wrapping_add(1013904223);
                    (random >> 24) as u8
                })
                .collect();
            assert!(matches!(resize(&noise, 4), Err(Refused::Invalid(_))));
        }
    }
}
