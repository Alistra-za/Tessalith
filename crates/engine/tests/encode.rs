use engine::config::*;
use engine::encode::*;
use engine::image::Rgba32F;
use engine::mips::build_chain;
use engine::ops::preprocess;
use engine::presets::PresetRegistry;
use engine::quantize::{to_encoder_input, EncoderInput};
use std::sync::{atomic::AtomicBool, Arc};

// The BC4 test inputs, shared with the bcenc tests; this file uses only `Rng`.
#[path = "../../bcenc/tests/support/gen.rs"]
mod gen;

#[path = "../../bcenc/tests/support/pins.rs"]
mod pins;

#[path = "encode/a1.rs"]
mod a1;

use pins::{expect, Pins};

fn profile(st: Subtype) -> Profile {
    PresetRegistry::builtin()
        .unwrap()
        .profile("cs-quality", Target::Cs, st)
        .unwrap()
}

fn gradient(w: u32, h: u32) -> Vec<[u8; 4]> {
    (0..w * h)
        .map(|i| {
            [
                (i * 7 % 256) as u8,
                (i * 13 % 256) as u8,
                (i * 3 % 256) as u8,
                255,
            ]
        })
        .collect()
}

fn encode(input: &EncoderInput, w: u32, h: u32, p: &Profile) -> Vec<u8> {
    encode_level(input, w, h, p, &EncodeCtx::default())
        .ok()
        .unwrap()
}

#[test]
fn sizes_per_format_including_sub_block_levels() {
    for (st, fmt, bytes) in [
        (Subtype::Diffuse, Format::Bc7, 16),
        (Subtype::Diffuse, Format::Bc3, 16),
        (Subtype::Diffuse, Format::Bc1, 8),
        (Subtype::Envmask, Format::Bc4, 8),
        (Subtype::ProjectedNoise, Format::Bc4, 8),
        (Subtype::Flow, Format::Bc5, 16),
    ] {
        let mut p = profile(st);
        p.format = fmt;
        let out = encode(&EncoderInput::Ldr(gradient(8, 4)), 8, 4, &p);
        assert_eq!(out.len(), 2 * bytes, "{fmt:?} 8x4");
        for (w, h, blocks) in [(2, 1, 1), (1, 1, 1), (2, 2, 1), (5, 3, 2), (9, 9, 9)] {
            let out = encode(&EncoderInput::Ldr(gradient(w, h)), w, h, &p);
            assert_eq!(out.len(), blocks * bytes, "{fmt:?} {w}x{h}");
        }
    }
    let p = profile(Subtype::PbrEmissive);
    assert_eq!(p.format, Format::Bc6hUf16);
    let hdr = |n| EncoderInput::Hdr(vec![[0x3C00, 0x3C00, 0x3C00, 0x3C00]; n]);
    assert_eq!(encode(&hdr(2), 2, 1, &p).len(), 16);
    assert_eq!(encode(&hdr(1), 1, 1, &p).len(), 16);
    assert_eq!(encode(&hdr(30), 6, 5, &p).len(), 4 * 16);
}

/// Note FM37: a Gray encode of an RGB source writes the red channel, as BC4 and as R8.
#[test]
fn a_gray_encode_of_an_rgb_source_writes_red() {
    let src = Rgba32F::new(4, 4, [200.0 / 255.0, 10.0 / 255.0, 50.0 / 255.0, 1.0]);
    for fmt in [Format::Bc4, Format::R8] {
        let mut p = profile(Subtype::Gray);
        p.format = fmt;
        assert_eq!(p.channels.grayscale_source, GraySource::R);
        let work = preprocess(src.clone(), &p);
        let chain = build_chain(&work, &p);
        let input = to_encoder_input(&chain[0], &work, &p);
        let out = encode(&input, 4, 4, &p);
        let mut dec = [0u8; 16];
        match fmt {
            Format::Bc4 => bcdec_rs::bc4(&out, &mut dec, 4, false),
            _ => dec.copy_from_slice(&out),
        }
        assert!(
            dec.iter().all(|&v| v.abs_diff(200) <= 1),
            "{fmt:?}: {dec:?}"
        );
    }
}

#[test]
fn sub_block_levels_pad_by_edge_replication() {
    // A 1x1 level must encode exactly like the same colour filling a whole block.
    let mut p = profile(Subtype::Diffuse);
    for fmt in [
        Format::Bc7,
        Format::Bc1,
        Format::Bc3,
        Format::Bc4,
        Format::Bc5,
    ] {
        p.format = fmt;
        let px = [200u8, 100, 50, 255];
        let small = encode(&EncoderInput::Ldr(vec![px]), 1, 1, &p);
        let full = encode(&EncoderInput::Ldr(vec![px; 16]), 4, 4, &p);
        assert_eq!(small, full, "{fmt:?}");
    }
    let p = profile(Subtype::PbrEmissive);
    let h = [0x3C00u16, 0x4000, 0x4200, 0x3C00];
    assert_eq!(
        encode(&EncoderInput::Hdr(vec![h]), 1, 1, &p),
        encode(&EncoderInput::Hdr(vec![h; 16]), 4, 4, &p)
    );
}

/// Max mips whose last band has 1, 2 and 3 real rows match the physical base and Rust pass on explicitly replicated edges.
/// In-range linear storage follows MaxPeak, even when all RGB fits the value route's numerical range.
#[test]
fn small_and_odd_bc6h_mips_at_max_equal_an_explicitly_padded_encode() {
    use Bc6hRoute::{MaxPeak, MaxValue};
    let mut s = 0x6C60_0000_0000_0007_u64;
    let mut half = |lo: u16, hi: u16| {
        s = s
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        lo + ((s >> 33) as u16) % (hi - lo)
    };
    let mut mip = |n: usize, above: bool| -> Vec<[u16; 4]> {
        let mut v: Vec<[u16; 4]> = (0..n)
            .map(|_| {
                [
                    half(0x2800, 0x3C00),
                    half(0x3000, 0x3C00),
                    half(0x2C00, 0x3800),
                    0x3C00,
                ]
            })
            .collect();
        if above {
            v[n / 2][1] = 0x4200;
        }
        v
    };
    for (w, h) in [(1u32, 1u32), (6, 5), (5, 2), (7, 6), (3, 3), (9, 7)] {
        let n = (w * h) as usize;
        let (pw, ph) = (w.div_ceil(4) * 4, h.div_ceil(4) * 4);
        for (st, above, want) in [
            (Subtype::Diffuse, false, MaxValue),
            (Subtype::Diffuse, true, MaxPeak),
            (Subtype::PbrEmissive, false, MaxPeak),
        ] {
            let px = mip(n, above && n > 1);
            // A 1x1 mip has one texel, so "above" there is that texel.
            let px = if above && n == 1 {
                vec![[0x3800, 0x4200, 0x3400, 0x3C00]]
            } else {
                px
            };
            let p = bc6h_profile(st, Effort::Max);
            assert_eq!(
                bc6h_level_for(&p, &px),
                want,
                "{st:?} {w}x{h} above={above}"
            );
            let padded: Vec<[u16; 4]> = (0..ph)
                .flat_map(|y| (0..pw).map(move |x| (x, y)))
                .map(|(x, y)| px[(y.min(h - 1) * w + x.min(w - 1)) as usize])
                .collect();
            let mut direct = vec![0u8; (pw / 4 * (ph / 4) * 16) as usize];
            let base = if want == MaxValue {
                encoders_sys::Bc6hLevel::MaxValue
            } else {
                encoders_sys::Bc6hLevel::VeryslowPeak
            };
            encoders_sys::bc6h_compress_rows(&padded, pw, ph, &mut direct, base);
            refine_test_payload(
                &padded,
                pw,
                &mut direct,
                want,
                rrefine::bc6h::mip_peak(&px, w as usize, || false).unwrap(),
            );
            let got = encode(&EncoderInput::Hdr(px), w, h, &p);
            assert!(got == direct, "{st:?} {w}x{h} above={above}");
        }
    }
}

/// A dark opaque ramp that upstream bc7e u5 encodes as mode 6 with a p-bit-0 endpoint, so alpha
/// decodes to 254 (the block `encoders-sys/tests/bc7.rs` uses), tiled over a 64x64 image.
fn dark_ramp_image() -> Vec<[u8; 4]> {
    (0..64 * 64u32)
        .map(|i| {
            let t = ((i / 64 % 4) * 4 + i % 4) as u8;
            [t, t / 2, 100 + t, 255]
        })
        .collect()
}

fn non_opaque_texels(bc7: &[u8]) -> usize {
    bc7.chunks(16)
        .map(|b| {
            let mut d = [0u8; 64];
            bcdec_rs::bc7(b, &mut d, 16);
            d.chunks(4).filter(|t| t[3] != 255).count()
        })
        .sum()
}

#[test]
fn exact_opaque_bc7_decodes_255_everywhere() {
    let mut p = profile(Subtype::ComplexMaterial); // exact_opaque on by default
    p.alpha.policy = AlphaPolicy::Remove;
    assert_eq!(p.format, Format::Bc7);
    assert!(p.alpha.exact_opaque);
    let input = EncoderInput::Ldr(dark_ramp_image());
    // Without the flag this image decodes alpha 254 (DECISIONS Note A), so the check below bites.
    let mut off = p.clone();
    off.alpha.exact_opaque = false;
    assert!(non_opaque_texels(&encode(&input, 64, 64, &off)) > 0);
    assert_eq!(non_opaque_texels(&encode(&input, 64, 64, &p)), 0);
    // A busier opaque image stays exact too.
    let out = encode(&EncoderInput::Ldr(gradient(64, 64)), 64, 64, &p);
    assert_eq!(non_opaque_texels(&out), 0);
}

/// Opaque white noise (xorshift64), alpha 255 everywhere.
fn opaque_noise(seed: u64, n: u32) -> Vec<[u8; 4]> {
    let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            [s as u8, (s >> 8) as u8, (s >> 16) as u8, 255]
        })
        .collect()
}

/// BC7 mode 4 or 5 with a non-zero rotation (alpha is carried by a colour endpoint pair).
fn rotated_mode45(b: &[u8]) -> bool {
    let v = u128::from_le_bytes(b.try_into().unwrap());
    (b[0] & 0x1f == 0x10 && (v >> 5) & 3 != 0) || (b[0] & 0x3f == 0x20 && (v >> 6) & 3 != 0)
}

#[test]
fn exact_opaque_covers_rotated_mode4_and_mode5_on_opaque_noise() {
    let mut p = profile(Subtype::ComplexMaterial);
    p.alpha.policy = AlphaPolicy::Remove;
    p.encoder.perceptual = false; // modes 4/5 are only tried for opaque blocks without perceptual
    p.encoder.effort = Effort::Default;
    assert!(p.alpha.exact_opaque);
    let raw_params = encoders_sys::Bc7Params {
        level: bc7_level(p.encoder.effort),
        perceptual: false,
        exact_opaque: true,
    };
    // `complex_material` ships the data flat tolerance and the G guard (Note LR, LR8), so the engine takes the tuned
    // entry with them; the reference below makes the same call.
    let v = serde_json::to_value(&p.encoder).unwrap();
    assert_eq!(
        (&v["bc7_flat_tolerance"], &v["channel_guard"]),
        (
            &serde_json::json!("data"),
            &serde_json::json!({ "g": true })
        ),
        "complex_material's shipped BC7 settings changed: update the reference call"
    );
    let tune = encoders_sys::Bc7Tune {
        weights: None,
        flat_tolerance: Some(encoders_sys::Bc7FlatTolerance::Data),
        exact_constants: Some(0b010),
        signed_partitions: false,
    };
    // Since bc7e patch 0005 (Q2t) raw bc7e writes no broken rotated block on these inputs (Note LR6; with the shipped
    // tolerance and guard too, LR8), so no block may need the fix; the checks below hold for any block that does.
    let mut fixed = 0;
    for seed in 1..=6 {
        let px = opaque_noise(seed, 64 * 64);
        let out = encode(&EncoderInput::Ldr(px.clone()), 64, 64, &p);
        assert_eq!(non_opaque_texels(&out), 0, "seed {seed}");
        // The unfixed encode: the same bc7e call without any post-encode fix.
        let blocks = encoders_sys::gather_blocks(&px, 64, 64);
        let mut raw = vec![0u8; out.len()];
        for (o, b) in raw.chunks_mut(64 * 16).zip(blocks.chunks(64 * 16)) {
            encoders_sys::bc7e_compress_blocks_tuned(b, o, raw_params, tune);
        }
        fixed += out
            .chunks(16)
            .zip(raw.chunks(16))
            .filter(|(f, r)| f != r)
            .count();
        for (f, r) in out.chunks(16).zip(raw.chunks(16)) {
            // Mode 6 is bc7e's native flag (`raw_params.exact_opaque`); it is never post-fixed.
            if r[0] & 0x7f == 0x40 {
                assert_eq!(f, r, "a mode-6 block must be left as bc7e wrote it");
            }
            if f == r {
                continue;
            }
            assert!(rotated_mode45(r), "only rotated mode 4/5 blocks may change");
            let (mut df, mut dr) = ([0u8; 64], [0u8; 64]);
            bcdec_rs::bc7(f, &mut df, 16);
            bcdec_rs::bc7(r, &mut dr, 16);
            for (tf, tr) in df.chunks(4).zip(dr.chunks(4)) {
                assert_eq!(tf[..3], tr[..3], "RGB must stay bit-identical");
            }
            assert!(dr.chunks(4).any(|t| t[3] != 255), "a fix must be needed");
        }
    }
    println!("blocks the post-fix changed over the six seeds: {fixed}");
}

/// Raw bc7e output for a row-major image: the same calls as the encode stage, without any post-encode fix.
fn raw_bc7e(px: &[[u8; 4]], w: u32, h: u32, params: encoders_sys::Bc7Params) -> Vec<u8> {
    let blocks = encoders_sys::gather_blocks(px, w, h);
    let mut raw = vec![0u8; blocks.len()];
    for (o, b) in raw.chunks_mut(64 * 16).zip(blocks.chunks(64 * 16)) {
        encoders_sys::bc7e_compress_blocks(b, o, params);
    }
    raw
}

fn min_decoded_alpha(bc7: &[u8]) -> u8 {
    bc7.chunks(16)
        .map(|b| {
            let mut d = [0u8; 64];
            bcdec_rs::bc7(b, &mut d, 16);
            d.chunks(4).map(|t| t[3]).min().unwrap()
        })
        .min()
        .unwrap()
}

/// Checks `out` against the raw bc7e bytes of the same opaque input: every block that differs is a rotated
/// mode 4/5 block that decodes alpha 255 throughout and RGB bit-identical to the raw block.
fn only_rotated_blocks_fixed(out: &[u8], raw: &[u8], what: &str) {
    assert_eq!(out.len(), raw.len(), "{what}");
    for (i, (f, r)) in out.chunks(16).zip(raw.chunks(16)).enumerate() {
        if f == r {
            continue;
        }
        assert!(
            rotated_mode45(r),
            "{what} block {i}: only rotated mode 4/5 blocks may change"
        );
        let (mut df, mut dr) = ([0u8; 64], [0u8; 64]);
        bcdec_rs::bc7(f, &mut df, 16);
        bcdec_rs::bc7(r, &mut dr, 16);
        for (tf, tr) in df.chunks(4).zip(dr.chunks(4)) {
            assert_eq!(
                tf[..3],
                tr[..3],
                "{what} block {i}: RGB must stay bit-identical"
            );
            assert_eq!(tf[3], 255, "{what} block {i}: alpha after the fix");
        }
    }
}

/// With `exact_opaque` off, rotated mode 4/5 blocks of all-255 input are still fixed (the fix is lossless, so it is
/// unconditional; fix batch 41), whatever the alpha policy; every other block keeps bc7e's bytes. Since bc7e patch 0005
/// (Q2t) raw bc7e writes no broken rotated block on this input (Note LR6), so the fix has nothing to change here.
#[test]
fn exact_opaque_off_still_fixes_rotated_blocks_and_nothing_else() {
    if encoders_sys::ispc_target() == encoders_sys::IspcTarget::Avx512 {
        eprintln!("skipped: AVX2-path probe");
        return;
    }
    // AMD's bc7e bytes are checked to decode alpha 255 throughout; an Intel CPU writes other bytes (Note JC), so there
    // only the "nothing else" half is checked.
    let probe = !encoders_sys::intel_cpu();
    for policy in [AlphaPolicy::Remove, AlphaPolicy::Data] {
        let mut p = profile(Subtype::Diffuse);
        p.format = Format::Bc7;
        p.encoder.perceptual = false;
        p.alpha.exact_opaque = false;
        p.alpha.policy = policy;
        let px = opaque_noise(1, 64 * 64);
        let out = encode(&EncoderInput::Ldr(px.clone()), 64, 64, &p);
        let raw = raw_bc7e(
            &px,
            64,
            64,
            encoders_sys::Bc7Params {
                level: bc7_level(p.encoder.effort),
                perceptual: false,
                exact_opaque: false,
            },
        );
        let mut want = raw.clone();
        for b in want.chunks_mut(16) {
            encoders_sys::bc7_fixup::force_opaque_rotated(b.try_into().unwrap());
        }
        assert!(
            out == want,
            "{policy:?}: output != bc7e bytes with the rotated fix applied"
        );
        only_rotated_blocks_fixed(&out, &raw, &format!("{policy:?}"));
        if probe {
            assert_eq!(min_decoded_alpha(&out), 255, "{policy:?}");
        }
    }
}

/// Task 41's CLI fixture (`cli/tests/cli_convert.rs`, `noise`): 64x64 RGB white noise from an LCG, as
/// `load_image` returns an 8-bit RGB PNG.
fn task41_noise() -> Rgba32F {
    let mut state = 12345u32;
    let mut next = move || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (state >> 24) as f32 / 255.0
    };
    let px = (0..64 * 64)
        .map(|_| {
            let (r, g, b) = (next(), next(), next());
            [r, g, b, 1.0]
        })
        .collect();
    Rgba32F {
        width: 64,
        height: 64,
        px,
    }
}

/// Task 41 / fix batch 41: a diffuse with the defaults (`remove`, `exact_opaque` off) decoded alpha 239 on white
/// noise. Through the pipeline's own stages every mip now decodes alpha >= 254 (spec §5.8), and the only
/// difference from the unfixed bc7e encode is the lossless rotated-block fix. Since bc7e patch 0005 (Q2t) the unfixed
/// encode no longer breaks the guarantee on this input (Note LR6).
#[test]
fn remove_guarantee_holds_on_task41_noise_with_exact_opaque_off() {
    let p = profile(Subtype::Diffuse);
    assert_eq!(
        (p.format, p.alpha.policy, p.alpha.exact_opaque),
        (Format::Bc7, AlphaPolicy::Remove, false)
    );
    let work = preprocess(task41_noise(), &p);
    let chain = build_chain(&work, &p);
    assert_eq!(chain.len(), 7, "full chain 64 -> 1");
    let raw_params = encoders_sys::Bc7Params {
        level: bc7_level(p.encoder.effort),
        perceptual: p.encoder.perceptual,
        exact_opaque: false,
    };
    for (l, level) in chain.iter().enumerate() {
        let EncoderInput::Ldr(px) = to_encoder_input(level, &work, &p) else {
            panic!("LDR input expected");
        };
        assert!(
            px.iter().all(|t| t[3] == 255),
            "mip {l}: removed alpha is 255"
        );
        let (w, h) = (level.width, level.height);
        let out = encode(&EncoderInput::Ldr(px.clone()), w, h, &p);
        let min = min_decoded_alpha(&out);
        assert!(min >= 254, "mip {l}: decoded alpha {min} below 254");
        let raw = raw_bc7e(&px, w, h, raw_params);
        only_rotated_blocks_fixed(&out, &raw, &format!("mip {l}"));
    }
}

#[test]
fn exact_opaque_leaves_transparent_blocks_alone() {
    // Blocks with any alpha < 255 must still decode their alpha (the flag is opaque-only). Every
    // block mixes alpha 255 and alpha 0 texels, so a wrongly forced block would show up as 255s.
    let mut p = profile(Subtype::ComplexMaterial);
    p.alpha.policy = AlphaPolicy::Data;
    p.encoder.perceptual = false; // also allow modes 4/5, which the rotated fix touches
    assert!(p.alpha.exact_opaque);
    let mut off = p.clone();
    off.alpha.exact_opaque = false; // the rotated fix runs with the flag off too
    let src: Vec<[u8; 4]> = (0..16 * 16u32)
        .map(|i| {
            [
                (i * 5) as u8,
                40,
                200,
                if (i + i / 16) % 2 == 0 { 255 } else { 0 },
            ]
        })
        .collect();
    for p in [&p, &off] {
        let out = encode(&EncoderInput::Ldr(src.clone()), 16, 16, p);
        for (bi, blk) in out.chunks(16).enumerate() {
            let mut d = [0u8; 64];
            bcdec_rs::bc7(blk, &mut d, 16);
            let (bx, by) = (bi as u32 % 4 * 4, bi as u32 / 4 * 4);
            for (ti, t) in d.chunks(4).enumerate() {
                let (x, y) = (bx + ti as u32 % 4, by + ti as u32 / 4);
                let want = src[(y * 16 + x) as usize][3] as i32;
                assert!(
                    (t[3] as i32 - want).abs() <= 8,
                    "exact_opaque {}: block {bi} texel {ti}: alpha {} for source {want}",
                    p.alpha.exact_opaque,
                    t[3]
                );
            }
        }
    }
}

/// Four flat quadrant colours on an 8x8 image: block 0 is top-left, 1 top-right, 2 bottom-left,
/// 3 bottom-right (raster order across a multi-row, multi-column level). The BC1 blocks' NVIDIA decode is pinned
/// exactly: all 256 RGBA bytes, as rgbcx's `unpack_bc1(.., set_alpha = true, cBC1NVidia)` decoded the engine's four
/// blocks at commit e2423519 (each quadrant's colour, alpha 255, on all 16 texels).
#[test]
fn blocks_are_in_raster_order() {
    let quads = [
        [255u8, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [255, 255, 255, 255],
    ];
    let px: Vec<[u8; 4]> = (0..64u32)
        .map(|i| quads[((i / 8 / 4) * 2 + i % 8 / 4) as usize])
        .collect();
    let input = EncoderInput::Ldr(px);
    let close = |a: &[u8], b: &[u8; 4]| a[..3].iter().zip(b).all(|(x, y)| x.abs_diff(*y) <= 8);
    let mut p = profile(Subtype::Diffuse);
    p.format = Format::Bc7;
    let bc7 = encode(&input, 8, 8, &p);
    p.format = Format::Bc1;
    let bc1 = encode(&input, 8, 8, &p);
    let mut rgba = Vec::with_capacity(256);
    for (q, want) in quads.iter().enumerate() {
        let mut d = [0u8; 64];
        bcdec_rs::bc7(&bc7[q * 16..q * 16 + 16], &mut d, 16);
        assert!(d.chunks(4).all(|t| close(t, want)), "BC7 block {q}");
        let blk: &[u8; 8] = bc1[q * 8..q * 8 + 8].try_into().unwrap();
        let d = engine::decode::bc1_block_nvidia(blk);
        assert!(d.iter().all(|t| close(t, want)), "BC1 block {q}");
        rgba.extend_from_slice(d.as_flattened());
    }
    // rgbcx's decode at e2423519: each quadrant's exact colour on all 16 texels (see the doc comment).
    let rgbcx: Vec<u8> = quads
        .iter()
        .flat_map(|c| std::iter::repeat_n(*c, 16).flatten())
        .collect();
    assert_eq!(rgba.len(), 256);
    assert_eq!(rgba, rgbcx, "BC1 NVIDIA decode, RGBA of blocks 0..4");
}

#[test]
fn output_is_identical_for_any_thread_count() {
    let mut jobs: Vec<(Profile, EncoderInput)> = vec![];
    for fmt in [
        Format::Bc7,
        Format::Bc3,
        Format::Bc1,
        Format::Bc4,
        Format::Bc5,
    ] {
        let mut p = profile(Subtype::Diffuse);
        p.format = fmt;
        jobs.push((p, EncoderInput::Ldr(gradient(70, 37))));
    }
    let hdr: Vec<[u16; 4]> = (0..70 * 37u32)
        .map(|i| {
            [
                (i * 31 % 0x5000) as u16,
                (i * 17 % 0x4800) as u16,
                0x3C00,
                0x3C00,
            ]
        })
        .collect();
    jobs.push((profile(Subtype::PbrEmissive), EncoderInput::Hdr(hdr)));
    let one = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let many = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    for (p, input) in &jobs {
        let a = one.install(|| encode(input, 70, 37, p));
        let b = many.install(|| encode(input, 70, 37, p));
        let c = encode(input, 70, 37, p);
        assert_eq!(a, b, "{:?}: 1 vs 4 threads", p.format);
        assert_eq!(a, c, "{:?}: 1 thread vs default pool", p.format);
    }
}

fn noise(w: u32, h: u32, seed: u64) -> Vec<[u8; 4]> {
    let mut r = gen::Rng(seed);
    (0..w * h)
        .map(|_| [r.byte(), r.byte(), r.byte(), r.byte()])
        .collect()
}

fn with_radius(mut p: Profile, r: &str) -> Profile {
    p.encoder.bc45_search_radius = serde_json::from_value(serde_json::json!(r)).unwrap();
    p
}

/// The Max endpoint pair search, the historical radius-10 pin and the alias to radius 5.
#[test]
fn max_routes_to_the_pair_search_and_slowest_aliases_default() {
    let px = noise(32, 32, 0x5EA7_C0DE_0000_0001);
    let input = EncoderInput::Ldr(px.clone());
    let blocks = encoders_sys::gather_blocks(&px, 32, 32);
    // Keep the original kernel pin independently of the public radius selector.
    let mut pins = Pins::open(
        &pins::test_dir("encode"),
        "max_routes_to_the_pair_search_and_slowest_keeps_radius_10",
    );
    let formats = [Format::Bc4, Format::Bc5, Format::Bc3];
    let slowest_key = |fmt: Format, perceptual: bool| match fmt {
        Format::Bc4 => "format=bc4:channel=0:radius=10".to_string(),
        Format::Bc5 => "format=bc5:radius=10".to_string(),
        _ => format!("format=bc3:radius=10:cut=128:perceptual={perceptual}"),
    };
    let want_pins: Vec<_> = formats
        .iter()
        .map(|&fmt| {
            expect(
                slowest_key(fmt, profile(Subtype::Diffuse).encoder.perceptual),
                32 / 4 * (32 / 4),
                fmt.block_bytes().unwrap() as u64,
            )
        })
        .collect();
    for fmt in formats {
        let mut p = profile(Subtype::Diffuse);
        p.format = fmt;
        let perceptual = p.encoder.perceptual;
        let max = encode(&input, 32, 32, &with_radius(p.clone(), "max"));
        let alias = encode(&input, 32, 32, &with_radius(p.clone(), "slowest"));
        assert!(
            alias == encode(&input, 32, 32, &with_radius(p, "default")),
            "{fmt:?}: slowest aliases Default"
        );
        let mut radius10 = Vec::with_capacity(max.len());
        let bs = fmt.block_bytes().unwrap();
        assert_eq!(max.len(), blocks.len() / 16 * bs);
        for (i, src) in blocks.chunks(16).enumerate() {
            let src: &[[u8; 4]; 16] = src.try_into().unwrap();
            let historical = match fmt {
                Format::Bc4 => bcenc::bc4_encode_block(src, 0, 10).to_vec(),
                Format::Bc5 => bcenc::bc5_encode_block(src, 10).to_vec(),
                _ => bcenc::bc3_encode_block_with(
                    src,
                    10,
                    std::num::NonZeroU8::new(128).unwrap(),
                    perceptual,
                    bcenc::Bc1Search::Default,
                )
                .to_vec(),
            };
            radius10.extend(historical);
            let want_max: Vec<u8> = match fmt {
                Format::Bc4 => bcenc::bc4_encode_block_max(src, 0).to_vec(),
                Format::Bc5 => bcenc::bc5_encode_block_max(src).to_vec(),
                _ => bcenc::bc3_encode_block_max_with(
                    src,
                    std::num::NonZeroU8::new(128).unwrap(),
                    perceptual,
                    bcenc::Bc1Search::Default,
                )
                .to_vec(),
            };
            assert_eq!(
                &max[i * bs..(i + 1) * bs],
                &want_max[..],
                "{fmt:?} max block {i}"
            );
        }
        assert_ne!(
            radius10, alias,
            "{fmt:?}: the fixture distinguishes radius 5 and 10"
        );
        pins.check(
            &slowest_key(fmt, perceptual),
            &radius10,
            (blocks.len() / 16) as u64,
        );
        assert_ne!(
            max, radius10,
            "{fmt:?}: the fixture must tell Max from Slowest"
        );
    }
    pins.finish(&want_pins);
}

/// BC45-R13: Max's alpha guard reads the texture's cut (`gt 200` is 201), not 128.
#[test]
fn max_bc3_guards_at_the_textures_cut() {
    // bcenc's `gen::MAX_GUARD_FALLBACK`: Max falls back at cut 128 and not at 201.
    const V: [u8; 16] = [
        60, 238, 201, 32, 198, 232, 251, 14, 93, 229, 153, 238, 113, 130, 40, 173,
    ];
    assert_eq!(V, gen::MAX_GUARD_FALLBACK);
    let mut rng = gen::Rng(0x0C07_0042_0000_0003);
    let px: Vec<[u8; 4]> = (0..64)
        .map(|i| {
            let (x, y) = (i % 8, i / 8);
            [rng.byte(), rng.byte(), rng.byte(), V[(y % 4) * 4 + x % 4]]
        })
        .collect();
    let mut p = profile(Subtype::Diffuse);
    p.format = Format::Bc3;
    p.alpha.threshold = 200;
    p.alpha.compare = AlphaCompare::Gt;
    assert_eq!(alpha_cut(&p.alpha), 201);
    let out = encode(&EncoderInput::Ldr(px.clone()), 8, 8, &with_radius(p, "max"));
    let blocks = encoders_sys::gather_blocks(&px, 8, 8);
    for (i, src) in blocks.chunks(16).enumerate() {
        let alpha: [u8; 16] = std::array::from_fn(|t| src[t][3]);
        assert_eq!(alpha, V, "block {i} alpha");
        let half = &out[i * 16..i * 16 + 8];
        assert_eq!(half, bcenc::bc4_encode_alpha_max(&alpha, 201), "block {i}");
        assert_eq!(
            half,
            [0xed, 0x1e, 0x87, 0x22, 0x20, 0x06, 0xd1, 0x66],
            "block {i} literal at cut 201"
        );
        // The fallback at cut 128, which a Max arm that hard-coded 128 would write.
        let at_128 = bcenc::bc4_encode_alpha_max(&alpha, 128);
        assert_eq!(
            at_128,
            [0xea, 0x04, 0x86, 0x2e, 0x20, 0xc5, 0x50, 0x7e],
            "block {i} literal at cut 128"
        );
        assert_ne!(half, at_128, "block {i}");
    }
}

#[test]
fn max_output_is_identical_for_any_thread_count() {
    let one = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let many = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    for fmt in [Format::Bc3, Format::Bc4, Format::Bc5] {
        let mut p = profile(Subtype::Diffuse);
        p.format = fmt;
        let p = with_radius(p, "max");
        for (w, h, px) in [
            (70, 37, gradient(70, 37)),
            (70, 37, noise(70, 37, 0x5EA7_C0DE_0000_0001)),
        ] {
            let input = EncoderInput::Ldr(px);
            let a = one.install(|| encode(&input, w, h, &p));
            let b = many.install(|| encode(&input, w, h, &p));
            let c = encode(&input, w, h, &p);
            assert_eq!(a, b, "{fmt:?}: 1 vs 4 threads");
            assert_eq!(a, c, "{fmt:?}: 1 thread vs default pool");
        }
    }
}

#[test]
fn cancellation_stops_the_level() {
    let ctx = EncodeCtx {
        cancel: Some(Arc::new(AtomicBool::new(true))),
        route: Bc7Route::Std,
        alpha_zero: false,
    };
    let ldr = EncoderInput::Ldr(gradient(16, 16));
    assert!(encode_level(&ldr, 16, 16, &profile(Subtype::Diffuse), &ctx).is_err());
    let hdr = EncoderInput::Hdr(vec![[0x3C00; 4]; 16]);
    assert_eq!(
        encode_level(&hdr, 4, 4, &profile(Subtype::PbrEmissive), &ctx),
        Err(Cancelled)
    );
    let idle = EncodeCtx {
        cancel: Some(Arc::new(AtomicBool::new(false))),
        route: Bc7Route::Std,
        alpha_zero: false,
    };
    assert!(encode_level(&ldr, 16, 16, &profile(Subtype::Diffuse), &idle).is_ok());
}

#[test]
fn effort_and_radius_mappings() {
    use encoders_sys::{Bc6hLevel as H, Bc7Level as L};

    // Hand values from the effort ladder, with native kernel names.
    for (token, bc7, bc6h) in [
        ("ultrafast", L::Ultrafast, Bc6hRoute::Ispc(H::Veryfast)),
        ("fast", L::Basic, Bc6hRoute::Ispc(H::Basic)),
        ("default", L::Veryslow, Bc6hRoute::Ispc(H::VeryslowPeak)),
        ("max", L::Max, Bc6hRoute::MaxPeak),
    ] {
        let effort = serde_json::from_value(serde_json::json!(token)).unwrap();
        assert_eq!(bc7_level(effort), bc7, "{token}");
        assert_eq!(bc6h_level(effort), bc6h, "{token}");
    }
    assert_eq!(radius(SearchRadius::Default), 5);
    assert_eq!(radius(SearchRadius::Max), 10);
    assert_eq!(radius(SearchRadius::Fast), 4);
}

/// `cs-quality`'s `st` profile in BC6H at effort `e`.
fn bc6h_profile(st: Subtype, e: Effort) -> Profile {
    let mut p = profile(st);
    p.format = Format::Bc6hUf16;
    p.encoder.effort = e;
    p
}

/// Notes NC4 and NG. Default and Max take the value route on sRGB-encoded mips whose RGB halves
/// stay at or below 1.0.
#[test]
fn bc6h_level_for_picks_the_value_level_for_in_range_encoded_colour() {
    use encoders_sys::Bc6hLevel as L;
    use engine::ops::{domain_for, Domain};
    // 0.25 to 0.48 in R, 0.5 to 0.73 in G, 0.31 in B, alpha 1.
    let in_range: Vec<[u16; 4]> = (0..16u16)
        .map(|i| [0x3400 + i * 0x40, 0x3800 + i * 0x20, 0x3500, 0x3C00])
        .collect();
    let mut at_one = in_range.clone();
    at_one[5][1] = 0x3C00;
    let mut red_above = in_range.clone();
    red_above[9][0] = 0x3C01;
    let mut blue_above = in_range.clone();
    blue_above[9][2] = 0x3C01;
    let mut alpha_high = in_range.clone();
    alpha_high[3][3] = 0x4400;
    let ispc = Bc6hRoute::Ispc;
    for (e, value, fallback) in [
        (Effort::Ultrafast, ispc(L::Veryfast), ispc(L::Veryfast)),
        (Effort::Fast, ispc(L::Basic), ispc(L::Basic)),
        (
            Effort::Default,
            ispc(L::VeryslowValue),
            ispc(L::VeryslowPeak),
        ),
        (Effort::Max, Bc6hRoute::MaxValue, Bc6hRoute::MaxPeak),
    ] {
        let mut p = bc6h_profile(Subtype::Diffuse, e);
        p.color.content = ColorContent::Srgb;
        assert_eq!(domain_for(&p), Domain::HdrSrgb);
        assert_eq!(bc6h_level_for(&p, &in_range), value, "{e:?}: in range");
        assert_eq!(bc6h_level_for(&p, &at_one), value, "{e:?}: a half at 1.0");
        assert_eq!(bc6h_level_for(&p, &alpha_high), value, "{e:?}: alpha 4.0");
        assert_eq!(
            bc6h_level_for(&p, &red_above),
            fallback,
            "{e:?}: red at 0x3C01"
        );
        assert_eq!(
            bc6h_level_for(&p, &blue_above),
            fallback,
            "{e:?}: blue at 0x3C01"
        );
        p.color.content = ColorContent::Linear;
        assert_eq!(
            bc6h_level_for(&p, &in_range),
            fallback,
            "linear Diffuse {e:?}"
        );
        assert_eq!(domain_for(&p), Domain::Hdr);
        for st in [Subtype::PbrAlbedo, Subtype::HdrSky] {
            let p = bc6h_profile(st, e);
            assert_eq!(domain_for(&p), Domain::Hdr, "{st:?}");
            assert_eq!(bc6h_level_for(&p, &in_range), fallback, "{st:?} {e:?}");
        }
    }
}

/// Note NC4: the level is chosen per mip in `encode_level`. A 32 x 32 float glow at Default (tent, three levels) has
/// one texel at linear 1.5 (stored about 1.19) over mid-tones, so its base holds a half above 1.0 and its two lower
/// mips do not. Each level's payload equals an encode of that level's halves at the level it needs: `VeryslowPeak` for
/// the base, `VeryslowValue` below. On every level the two give different bytes, so a whole-file choice either way
/// fails. At Max the same chain takes `MaxPeak` and `MaxValue`, and Default's payloads are the ones above.
#[test]
fn a_mixed_range_chain_uses_the_level_each_mip_needs() {
    use encoders_sys::Bc6hLevel as L;
    let default = mixed_chain_payloads(Effort::Default, L::VeryslowPeak, L::VeryslowValue);
    let max = mixed_chain_payloads(Effort::Max, L::VeryslowPeak, L::MaxValue);
    // Max's levels are new bytes: no mip of Max's chain may be the Default payload on every mip.
    assert!(
        default.iter().zip(&max).any(|(a, b)| a != b),
        "Max writes Default's chain"
    );
}

/// The mixed-range chain of [`a_mixed_range_chain_uses_the_level_each_mip_needs`] at effort `e`: base at `peak`,
/// the two lower mips at `value`. Returns each mip's payload.
fn mixed_chain_payloads(
    e: Effort,
    peak_level: encoders_sys::Bc6hLevel,
    value_level: encoders_sys::Bc6hLevel,
) -> Vec<Vec<u8>> {
    use encoders_sys::Bc6hLevel as L;
    use engine::ops::{domain_for, preprocess_with, Domain, SourceTransfer};
    let mut payloads = Vec::new();
    let mut p = bc6h_profile(Subtype::Glow, e);
    p.alpha.policy = AlphaPolicy::Remove;
    p.mips.filter = MipFilter::Tent;
    p.mips.levels = MipLevels::Count(3);
    assert_eq!(domain_for(&p), Domain::HdrSrgb);
    let mut rng = gen::Rng(0x0BC6_4000_0000_0001);
    let n = |r: &mut gen::Rng| (r.next() % 64) as f32 / 64.0 * 0.04;
    let mut src = Rgba32F::new(32, 32, [0.0, 0.0, 0.0, 1.0]);
    for y in 0..32 {
        for x in 0..32 {
            let t = (x + y) as f32 / 62.0;
            let q = src.at_mut(x, y);
            q[0] = 0.08 + 0.5 * t + n(&mut rng);
            q[1] = 0.3 - 0.2 * t + n(&mut rng);
            q[2] = 0.05 + 0.25 * (x as f32 / 31.0) + n(&mut rng);
        }
    }
    src.at_mut(13, 7)[..3].copy_from_slice(&[1.5, 1.2, 0.9]);
    let work = preprocess_with(src, &p, SourceTransfer::Linear);
    let chain = build_chain(&work, &p);
    assert_eq!(chain.len(), 3);
    for (i, level) in chain.iter().enumerate() {
        let (w, h) = (level.width, level.height);
        let input = to_encoder_input(level, &work, &p);
        let EncoderInput::Hdr(px) = &input else {
            panic!("level {i}: not half-float input")
        };
        let above = px.iter().any(|q| q[..3].iter().any(|&c| c > 0x3C00));
        assert_eq!(above, i == 0, "level {i}: a half above 1.0");
        let at = |l: L| {
            let mut out = vec![0u8; (w / 4 * (h / 4) * 16) as usize];
            encoders_sys::bc6h_compress_rows(px, w, h, &mut out, l);
            out
        };
        let (peak, value) = (at(peak_level), at(value_level));
        assert_ne!(
            peak, value,
            "{e:?} level {i}: the fixture does not tell the levels apart"
        );
        let mut want = if i == 0 { peak } else { value };
        if e == Effort::Max {
            let route = if i == 0 {
                Bc6hRoute::MaxPeak
            } else {
                Bc6hRoute::MaxValue
            };
            assert_eq!(bc6h_level_for(&p, px), route);
            refine_test_payload(
                px,
                w,
                &mut want,
                route,
                rrefine::bc6h::mip_peak(px, w as usize, || false).unwrap(),
            );
        }
        let got = encode(&input, w, h, &p);
        assert!(got == want, "{e:?} level {i}");
        payloads.push(got);
    }
    payloads
}

/// Note CP: random RGB over a smooth alpha ramp, the case alpha weighting is for.
fn colour_smooth_alpha(w: u32, h: u32) -> Vec<[u8; 4]> {
    let mut s = 0x2545_f491_u32;
    (0..w * h)
        .map(|i| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            let (x, y) = (i % w, i / w);
            let a = (40 + (x * 3 + y * 2) % 180) as u8;
            [s as u8, (s >> 8) as u8, (s >> 16) as u8, a]
        })
        .collect()
}

fn weighted(w: Option<Bc7Weights>) -> Profile {
    let mut p = profile(Subtype::Diffuse);
    p.alpha.policy = AlphaPolicy::Blend;
    p.alpha.exact_opaque = false;
    p.encoder.perceptual = false;
    p.encoder.bc7_weights = w;
    p
}

/// Every weighting but `linear` (from `Bc7Weights::ALL`, which a unit test ties to the enum).
fn weightings() -> impl Iterator<Item = Bc7Weights> {
    Bc7Weights::ALL
        .into_iter()
        .filter(|w| *w != Bc7Weights::Linear)
}

/// Note CP: unset is the plain bc7e call (Linear is byte-identical to before); every option changes the bytes; with
/// `perceptual` on, the weights are ignored.
#[test]
fn bc7_weighting_options_change_the_bytes_and_unset_is_the_plain_call() {
    let (w, h) = (64, 64);
    let px = colour_smooth_alpha(w, h);
    let input = EncoderInput::Ldr(px.clone());
    let p = weighted(None);
    let linear = encode(&input, w, h, &p);
    let raw = raw_bc7e(
        &px,
        w,
        h,
        encoders_sys::Bc7Params {
            level: bc7_level(p.encoder.effort),
            perceptual: false,
            exact_opaque: false,
        },
    );
    assert_eq!(linear, raw, "no block is opaque, so no fix-up runs");
    // Fix round 1: an explicit `linear` is the plain call too.
    assert_eq!(
        encode(&input, w, h, &weighted(Some(Bc7Weights::Linear))),
        linear
    );
    let mut n = 0;
    for o in weightings() {
        assert_ne!(encode(&input, w, h, &weighted(Some(o))), linear, "{o:?}");
        n += 1;
    }
    assert_eq!(n, Bc7Weights::ALL.len() - 1);
    let mut q = weighted(Some(Bc7Weights::Alpha8));
    q.encoder.perceptual = true;
    let mut r = weighted(None);
    r.encoder.perceptual = true;
    assert_eq!(encode(&input, w, h, &q), encode(&input, w, h, &r));
}

/// Rec.709 luma PSNR of a BC1 or BC3 encode against `px` (bcdec decode).
fn y_psnr(enc: &[u8], fmt: Format, px: &[[u8; 4]], w: u32, h: u32) -> f64 {
    let blocks = encoders_sys::gather_blocks(px, w, h);
    let bs = enc.len() / (blocks.len() / 16);
    let y =
        |t: &[u8]| 0.2126 * f64::from(t[0]) + 0.7152 * f64::from(t[1]) + 0.0722 * f64::from(t[2]);
    let mut se = 0f64;
    for (b, src) in enc.chunks(bs).zip(blocks.chunks(16)) {
        let mut d = [0u8; 64];
        match fmt {
            Format::Bc1 => bcdec_rs::bc1(b, &mut d, 16),
            _ => bcdec_rs::bc3(b, &mut d, 16),
        }
        for (t, s) in d.chunks(4).zip(src) {
            se += (y(t) - y(s)).powi(2);
        }
    }
    10.0 * (255.0f64 * 255.0 / (se / blocks.len() as f64).max(1e-9)).log10()
}

/// FM42: `encoder.perceptual` reaches BC1 and BC3 colour (Rec.709-weighted error) and raises luma PSNR; off is the
/// plain encode.
#[test]
fn perceptual_bc1_raises_y_psnr_on_a_colour_gradient() {
    let (w, h) = (64, 64);
    let mut s = 0x9e37_79b9_u32;
    let px: Vec<[u8; 4]> = (0..w * h)
        .map(|i| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            let (x, y) = (i % w, i / w);
            let n = |k: u32| ((s >> k) & 31) as u8;
            [
                (x * 4) as u8 / 2 + n(0),
                (y * 3) as u8 + n(8),
                ((x ^ y) * 4) as u8 / 2 + n(16),
                255,
            ]
        })
        .collect();
    let input = EncoderInput::Ldr(px.clone());
    for fmt in [Format::Bc1, Format::Bc3] {
        let mut p = profile(Subtype::Diffuse);
        p.format = fmt;
        p.alpha.policy = AlphaPolicy::Remove;
        assert!(!p.encoder.perceptual, "off by default");
        let off = encode(&input, w, h, &p);
        p.encoder.perceptual = true;
        let on = encode(&input, w, h, &p);
        assert!(off != on, "{fmt:?}: perceptual changed no byte");
        let (a, b) = (y_psnr(&off, fmt, &px, w, h), y_psnr(&on, fmt, &px, w, h));
        assert!(
            b > a + 0.2,
            "{fmt:?}: luma PSNR off {a:.2} dB, on {b:.2} dB"
        );
    }
}

/// A 64x64 packed map with alpha 255: R and B are gradients along x and y with their own hashed wobble, so they vary
/// independently; G is 40 or 210 in 8x8 cells (two-valued until the 4x4 level mixes the cells).
fn packed64() -> Vec<[u8; 4]> {
    (0..64u32 * 64)
        .map(|i| {
            let (x, y) = (i % 64, i / 64);
            let h = (x.wrapping_mul(0x9E37) ^ y.wrapping_mul(0x85EB)).wrapping_mul(0x2C1B) >> 7;
            let g = if (x / 8 + y / 8) % 2 == 0 { 40 } else { 210 };
            [
                (x * 3 + (h & 15)) as u8,
                g,
                (y * 3 + ((h >> 4) & 15)) as u8,
                255,
            ]
        })
        .collect()
}

/// `f` on every block of `px` (`w`x`h`, padded as the engine pads), concatenated.
fn per_block(px: &[[u8; 4]], w: u32, h: u32, f: &dyn Fn(&[[u8; 4]; 16]) -> Vec<u8>) -> Vec<u8> {
    encoders_sys::gather_blocks(px, w, h)
        .chunks(16)
        .flat_map(|b| f(b.try_into().unwrap()))
        .collect()
}

/// The channel-weighted BC1 bytes of `px` at the default search (Note NF1).
fn channel_bc1(px: &[[u8; 4]], w: u32, h: u32) -> Vec<u8> {
    per_block(px, w, h, &|b| {
        bcenc::bc1_encode_block_channel_with(b, bcenc::Bc1Search::Default).to_vec()
    })
}

/// The plain BC1 bytes of `px` at the default search, as an unset `bc1_weights` writes them (FM42).
fn plain_bc1(px: &[[u8; 4]], w: u32, h: u32, perceptual: bool) -> Vec<u8> {
    per_block(px, w, h, &|b| {
        bcenc::bc1_encode_block_with(b, true, perceptual, bcenc::Bc1Search::Default).to_vec()
    })
}

/// Converts `img` (saved as `textures/a/x.png`) through the full plan and run with `sets`, returning the profile the
/// plan resolved, the source as the engine loads it, the DDS bytes and the warning codes.
fn convert_raw(
    img: &image::DynamicImage,
    sets: &[&str],
) -> (Profile, Rgba32F, Vec<u8>, Vec<engine::codes::Code>) {
    let (d, mut profiles, summary, events) = run_one(img, sets, false);
    assert_eq!(profiles.len(), 1);
    let codes = warning_codes(&events);
    assert_eq!((summary.converted, summary.failed), (1, 0), "{codes:?}");
    let src = engine::load::load_image(&d.path().join("in/textures/a/x.png"))
        .unwrap()
        .0;
    let bytes = std::fs::read(d.path().join("out/textures/a/x.dds")).unwrap();
    (profiles.remove(0), src, bytes, codes)
}

/// The setup `convert_raw` and `convert_one` share, so the two fixtures build the same request: `img` saved as
/// `in/textures/a/x.png` in a new temp folder (returned, so the caller can read `in` and `out`), planned and run under
/// Community Shaders with `sets`, suggestions accepted at High, outputs overwritten and validation as `validate`.
/// Returns the folder, the planned jobs' profiles, the run's summary and its events.
fn run_one(
    img: &image::DynamicImage,
    sets: &[&str],
    validate: bool,
) -> (
    tempfile::TempDir,
    Vec<Profile>,
    engine::api::BatchSummary,
    Vec<engine::events::EngineEvent>,
) {
    use engine::api::*;
    use engine::events::*;
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("in/textures/a/x.png");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    img.save(&p).unwrap();
    let mut req = BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), Target::Cs);
    req.validate = validate;
    req.recursive = true;
    req.accept = engine::policy::AcceptSuggestions::High;
    req.on_existing = OnExisting::Overwrite;
    req.overrides = sets
        .iter()
        .map(|s| engine::overrides::parse_set(s).unwrap())
        .collect();
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "encode");
    let e = Engine::new().unwrap();
    let plan = e.plan(req, &rep, &CancelToken::default()).unwrap();
    let profiles = plan.jobs.iter().map(|j| j.profile.clone()).collect();
    let summary = e.run(plan, &rep, &CancelToken::default()).unwrap();
    (d, profiles, summary, sink.take())
}

/// The warning codes among `events`, in order.
fn warning_codes(events: &[engine::events::EngineEvent]) -> Vec<engine::codes::Code> {
    events
        .iter()
        .filter_map(|e| match &e.kind {
            engine::events::EventKind::Warning(w) => Some(w.code),
            _ => None,
        })
        .collect()
}

/// One block's bytes for the profile the plan resolved.
type BlockFn = dyn Fn(&Profile, &[[u8; 4]; 16]) -> Vec<u8>;

/// Note NF2: `encoder.bc1_weights = channel` on plain BC1 `_rmaos` reaches every mip: each level's blocks are the
/// channel entry's encode of that level's quantised input (built with the engine's own mip and quantise steps), and
/// an intermediate level differs from `linear`'s. Unset and `linear` write the plain encode.
#[test]
fn channel_weights_reach_every_mip() {
    let img = image::DynamicImage::ImageRgba8(
        image::ImageBuffer::from_raw(64, 64, packed64().concat()).unwrap(),
    );
    channel_reaches_every_mip(
        &img,
        &["subtype=rmaos", "format=bc1", "alpha.policy=data"],
        8,
        &|_, b| bcenc::bc1_encode_block_channel_with(b, bcenc::Bc1Search::Default).to_vec(),
        &|_, b| bcenc::bc1_encode_block_with(b, true, false, bcenc::Bc1Search::Default).to_vec(),
    );
}

/// Note NF5: on BC3 (`_rmaos` with a varying data alpha) `channel` reaches every mip of the colour half, on the
/// radius search and on `max`: every block is the BC3 channel entry's, whose alpha half is the plain one.
#[test]
fn bc3_channel_weights_reach_every_mip() {
    let px: Vec<[u8; 4]> = packed64()
        .into_iter()
        .enumerate()
        .map(|(i, t)| [t[0], t[1], t[2], ((i % 64 + 2 * (i / 64)) * 3) as u8])
        .collect();
    let img =
        image::DynamicImage::ImageRgba8(image::ImageBuffer::from_raw(64, 64, px.concat()).unwrap());
    fn cut(p: &Profile) -> std::num::NonZeroU8 {
        std::num::NonZeroU8::new(alpha_cut(&p.alpha)).unwrap()
    }
    let base = ["subtype=rmaos", "format=bc3", "alpha.policy=data"];
    channel_reaches_every_mip(
        &img,
        &base,
        16,
        &|p, b| {
            let r = radius(p.encoder.bc45_search_radius);
            bcenc::bc3_encode_block_channel_with(b, r, cut(p), bcenc::Bc1Search::Default).to_vec()
        },
        &|p, b| {
            let r = radius(p.encoder.bc45_search_radius);
            bcenc::bc3_encode_block_with(b, r, cut(p), false, bcenc::Bc1Search::Default).to_vec()
        },
    );
    let max = [base.as_slice(), &["encoder.bc45_search_radius=max"]].concat();
    channel_reaches_every_mip(
        &img,
        &max,
        16,
        &|p, b| {
            assert_eq!(p.encoder.bc45_search_radius, SearchRadius::Max);
            bcenc::bc3_encode_block_max_channel_with(b, cut(p), bcenc::Bc1Search::Default).to_vec()
        },
        &|p, b| {
            bcenc::bc3_encode_block_max_with(b, cut(p), false, bcenc::Bc1Search::Default).to_vec()
        },
    );
}

/// The body of the mip tests above: `img` converted with `base` plus each weighting; `bs` bytes a block.
fn channel_reaches_every_mip(
    img: &image::DynamicImage,
    base: &[&str],
    bs: usize,
    channel_block: &BlockFn,
    plain_block: &BlockFn,
) {
    let run = |w: Option<&str>| {
        let mut sets = base.to_vec();
        sets.extend(w);
        convert_raw(img, &sets)
    };
    // Per level: (the DDS bytes, the level's encoder input, its size).
    let levels = |(p, src, bytes, _): &(Profile, Rgba32F, Vec<u8>, _)| {
        let work = preprocess(src.clone(), p);
        let chain = build_chain(&work, p);
        let f = engine::dds::read_dds(bytes).unwrap();
        assert_eq!(f.levels.len(), chain.len());
        assert!(chain.len() > 3, "a multi-level chain");
        f.levels
            .iter()
            .zip(&chain)
            .map(|((w, h, r), level)| {
                let EncoderInput::Ldr(px) = to_encoder_input(level, &work, p) else {
                    panic!("BC1 and BC3 are LDR")
                };
                (f.data[r.clone()].to_vec(), px, *w, *h)
            })
            .collect::<Vec<_>>()
    };
    let expect = |p: &Profile, px: &[[u8; 4]], w: u32, h: u32, f: &BlockFn| {
        per_block(px, w, h, &|b| f(p, b))
    };
    let channel = run(Some("encoder.bc1_weights=channel"));
    assert_eq!(channel.0.encoder.bc1_weights, Some(Bc1Weights::Channel));
    assert_eq!(channel.0.encoder.bc1_search, Bc1Search::Default);
    assert!(!channel.0.encoder.perceptual);
    assert!(
        !channel
            .3
            .contains(&engine::codes::Code::EncBc1WeightsIgnored),
        "{:?}",
        channel.3
    );
    let linear = run(Some("encoder.bc1_weights=linear"));
    let unset = run(None);
    let (ch, lin) = (levels(&channel), levels(&linear));
    for (l, (bytes, px, w, h)) in ch.iter().enumerate() {
        assert_eq!(
            *bytes,
            expect(&channel.0, px, *w, *h, channel_block),
            "level {l} ({w}x{h})"
        );
    }
    for (what, run) in [("unset", &unset), ("linear", &linear)] {
        for (l, (bytes, px, w, h)) in levels(run).iter().enumerate() {
            assert_eq!(
                *bytes,
                expect(&run.0, px, *w, *h, plain_block),
                "{what} level {l}"
            );
        }
    }
    // The inputs agree (the setting changes no mip), and a level between the first and the last has a block that
    // only the channel weights write.
    let last = ch.len() - 1;
    assert!(ch.iter().zip(&lin).all(|(a, b)| a.1 == b.1));
    assert!(
        (1..last).any(|l| ch[l]
            .0
            .chunks(bs)
            .zip(lin[l].0.chunks(bs))
            .any(|(a, b)| a != b)),
        "no intermediate level differs from linear"
    );
}

/// Note NF2: `channel` changes nothing where it does not apply. Each fixture is one the channel entry would encode
/// differently (asserted first), yet the output is the path's own: perceptual BC1 is the perceptual encode, BC1 with
/// 1-bit alpha is the alpha entry, BC7 is the unset profile's bytes. Perceptual BC3 is the perceptual BC3 encode
/// (Note NF5: BC3 takes the weights only without perceptual).
#[test]
fn channel_weights_are_ignored_where_they_do_not_apply() {
    let (w, h) = (64, 64);
    let px = packed64();
    let channel = channel_bc1(&px, w, h);
    assert_ne!(channel, plain_bc1(&px, w, h, false), "the fixture");
    let with = |p: &Profile, wt: Option<Bc1Weights>| {
        let mut q = p.clone();
        q.encoder.bc1_weights = wt;
        q
    };
    let input = EncoderInput::Ldr(px.clone());
    let mut bc1 = profile(Subtype::Diffuse);
    bc1.format = Format::Bc1;
    bc1.alpha.policy = AlphaPolicy::Remove;
    bc1.encoder.perceptual = false;

    let mut perceptual = bc1.clone();
    perceptual.encoder.perceptual = true;
    let want = plain_bc1(&px, w, h, true);
    assert_ne!(want, channel, "perceptual fixture");
    assert_eq!(
        encode(&input, w, h, &with(&perceptual, Some(Bc1Weights::Channel))),
        want
    );

    // 1-bit alpha: half the blocks opaque, half with transparent texels (alpha already cut to 0/255).
    let cut: Vec<[u8; 4]> = px
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let (x, y) = (i as u32 % w, i as u32 / w);
            let clear = (x / 4 + y / 4) % 2 == 0 && (x + y) % 3 == 0;
            [t[0], t[1], t[2], if clear { 0 } else { 255 }]
        })
        .collect();
    let mut alpha = bc1.clone();
    alpha.encoder.bc1_alpha = true;
    alpha.alpha.policy = AlphaPolicy::Cutout;
    let want = per_block(&cut, w, h, &|b| {
        let mask = b
            .iter()
            .enumerate()
            .fold(0u16, |m, (i, t)| m | (u16::from(t[3] < 128) << i));
        bcenc::bc1_encode_block_alpha_with(b, mask, false, bcenc::Bc1Search::Default).to_vec()
    });
    assert_ne!(want, channel_bc1(&cut, w, h), "1-bit alpha fixture");
    assert_eq!(
        encode(
            &EncoderInput::Ldr(cut.clone()),
            w,
            h,
            &with(&alpha, Some(Bc1Weights::Channel))
        ),
        want
    );

    let mut bc3 = perceptual.clone();
    bc3.format = Format::Bc3;
    let cut = std::num::NonZeroU8::new(alpha_cut(&bc3.alpha)).unwrap();
    let r = radius(bc3.encoder.bc45_search_radius);
    let want = per_block(&px, w, h, &|b| {
        bcenc::bc3_encode_block_with(b, r, cut, true, bcenc::Bc1Search::Default).to_vec()
    });
    let channel3 = per_block(&px, w, h, &|b| {
        bcenc::bc3_encode_block_channel_with(b, r, cut, bcenc::Bc1Search::Default).to_vec()
    });
    assert_ne!(want, channel3, "perceptual BC3 fixture");
    assert_eq!(
        encode(&input, w, h, &with(&bc3, Some(Bc1Weights::Channel))),
        want
    );

    let mut bc7 = bc1.clone();
    bc7.format = Format::Bc7;
    assert_eq!(
        encode(&input, w, h, &with(&bc7, Some(Bc1Weights::Channel))),
        encode(&input, w, h, &with(&bc7, None))
    );
}

/// Note NR4: `base` converted with and without `encoder.bc1_weights=channel` writes the same file, and only the
/// channel run carries ENC-BC1-WEIGHTS-IGNORED (once). The fixture is one the channel entry encodes differently.
fn channel_is_plain(base: &[&str]) {
    let px = packed64();
    let (w, h) = (64, 64);
    assert_ne!(
        channel_bc1(&px, w, h),
        plain_bc1(&px, w, h, false),
        "the fixture"
    );
    let img =
        image::DynamicImage::ImageRgba8(image::ImageBuffer::from_raw(w, h, px.concat()).unwrap());
    let on = convert_raw(&img, &[base, &["encoder.bc1_weights=channel"]].concat());
    let off = convert_raw(&img, base);
    assert_eq!(on.0.encoder.bc1_weights, Some(Bc1Weights::Channel));
    assert_eq!(on.2, off.2, "{base:?}: the bytes of the unweighted job");
    let ignored = |c: &[engine::codes::Code]| {
        c.iter()
            .filter(|c| **c == engine::codes::Code::EncBc1WeightsIgnored)
            .count()
    };
    assert_eq!((ignored(&on.3), ignored(&off.3)), (1, 0), "{base:?}");
}

/// Note NR4 (Q4): a colour map takes no channel weights, on BC1 and on BC3's colour half.
#[test]
fn channel_on_a_colour_map_encodes_plain_bc1() {
    channel_is_plain(&["subtype=diffuse", "format=bc1", "alpha.policy=remove"]);
}

#[test]
fn channel_on_a_colour_bc3_encodes_plain() {
    channel_is_plain(&["subtype=diffuse", "format=bc3", "alpha.policy=data"]);
}

/// Note NR4: a normal map and a two-channel packed map (`flow`) take none either.
#[test]
fn channel_on_normal_and_two_channel_maps_encodes_plain_bc1() {
    channel_is_plain(&["subtype=normal", "format=bc1", "alpha.policy=remove"]);
    channel_is_plain(&["subtype=flow", "format=bc1"]);
}

/// Summed squared alpha error of a BC7 encode against `px` (bcdec decode), and the texel count it sums over.
fn alpha_sse(bc7: &[u8], px: &[[u8; 4]], w: u32, h: u32) -> (f64, usize) {
    let blocks = encoders_sys::gather_blocks(px, w, h);
    assert_eq!(bc7.len(), blocks.len(), "one 16-byte block per 16 texels");
    let mut se = 0f64;
    for (b, src) in bc7.chunks(16).zip(blocks.chunks(16)) {
        let mut d = [0u8; 64];
        bcdec_rs::bc7(b, &mut d, 16);
        for (t, s) in d.chunks(4).zip(src) {
            se += (f64::from(t[3]) - f64::from(s[3])).powi(2);
        }
    }
    (se, blocks.len())
}

fn alpha_psnr(bc7: &[u8], px: &[[u8; 4]], w: u32, h: u32) -> f64 {
    let (se, n) = alpha_sse(bc7, px, w, h);
    let mse = se / n as f64;
    10.0 * (255.0f64 * 255.0 / mse.max(1e-9)).log10()
}

/// Note CP: Alpha x8 raises alpha PSNR over Linear on a smooth alpha under noisy colour.
#[test]
fn bc7_alpha8_raises_alpha_psnr_on_smooth_alpha() {
    let (w, h) = (64, 64);
    let px = colour_smooth_alpha(w, h);
    let input = EncoderInput::Ldr(px.clone());
    let lin = alpha_psnr(&encode(&input, w, h, &weighted(None)), &px, w, h);
    let a8 = alpha_psnr(
        &encode(&input, w, h, &weighted(Some(Bc7Weights::Alpha8))),
        &px,
        w,
        h,
    );
    assert!(
        a8 > lin + 1.0,
        "alpha PSNR linear {lin:.2} dB, alpha8 {a8:.2} dB"
    );
}

/// Note LN: Alpha x64 reaches bc7e (the weight neither overflows nor is ignored): the bytes differ from Linear's and
/// the summed squared alpha error, on an alpha of noise unrelated to a detailed colour, is at most half of Linear's.
#[test]
fn bc7_alpha64_cuts_alpha_error_to_half_of_linear_or_less() {
    let (w, h) = (64, 64);
    let mut s = 0x9e37_79b9_u32;
    let mut next = move || {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        s
    };
    let px: Vec<[u8; 4]> = (0..w * h)
        .map(|_| {
            let (c, a) = (next(), next());
            [c as u8, (c >> 8) as u8, (c >> 16) as u8, a as u8]
        })
        .collect();
    let input = EncoderInput::Ldr(px.clone());
    let lin = encode(&input, w, h, &weighted(Some(Bc7Weights::Linear)));
    let a64 = encode(&input, w, h, &weighted(Some(Bc7Weights::Alpha64)));
    assert_ne!(a64, lin, "alpha64 wrote Linear's bytes");
    let (e_lin, e_64) = (alpha_sse(&lin, &px, w, h).0, alpha_sse(&a64, &px, w, h).0);
    // Measured 2026-11-22: 8096170 against 232792, a ratio of 0.029.
    assert!(
        e_64 <= 0.5 * e_lin,
        "alpha SSE linear {e_lin}, alpha64 {e_64}"
    );
}

/// Note CP: the field is not serialised when unset, so every existing profile hash holds.
#[test]
fn bc7_weights_change_the_profile_hash_only_when_set() {
    let p = weighted(None);
    let v = serde_json::to_value(&p).unwrap();
    assert!(v["encoder"].get("bc7_weights").is_none());
    let q = weighted(Some(Bc7Weights::Alpha8));
    assert_eq!(
        serde_json::to_value(&q).unwrap()["encoder"]["bc7_weights"],
        "alpha8"
    );
    let h = |p: &Profile| engine::manifest::profile_sha256(p).unwrap();
    assert_ne!(h(&p), h(&q));
    assert_eq!(h(&p), h(&weighted(None)));
}

/// The engine's BC4 and BC3 paths (default preset, its radius) end to end against rgbcx, the C++ that the engine's
/// encoder `bcenc` ports (Note HY7): every block, alpha and colour, through the pins, which the run that wrote them
/// also compared with the vendored C++ block by block (it left the build after commit e2423519).
#[test]
fn engine_bc4_and_bc3_bytes_equal_rgbcx() {
    let mut r = gen::Rng(0x1234_5678_9ABC_DEF1);
    let img: Vec<[u8; 4]> = (0..64)
        .map(|_| [r.byte(), r.byte(), r.byte(), r.byte()])
        .collect();
    let gathered = encoders_sys::gather_blocks(&img, 8, 8);
    // The full output: one key per format.
    let mut pins = Pins::open(
        &pins::test_dir("encode"),
        "engine_bc4_and_bc3_bytes_equal_rgbcx",
    );
    let cases = [
        (Format::Bc4, Subtype::Height, 8),
        (Format::Bc3, Subtype::Diffuse, 16),
    ];
    let preset = |st| {
        PresetRegistry::builtin()
            .unwrap()
            .profile(engine::presets::DEFAULT_PRESET, Target::Cs, st)
            .unwrap()
    };
    let key = |fmt: Format, p: &Profile| {
        let rad = radius(p.encoder.bc45_search_radius);
        match fmt {
            Format::Bc4 => format!("format=bc4:channel=0:radius={rad}"),
            _ => format!(
                "format=bc3:radius={rad}:cut=128:perceptual={}",
                p.encoder.perceptual
            ),
        }
    };
    let want_pins: Vec<_> = cases
        .iter()
        .map(|&(fmt, st, bs)| expect(key(fmt, &preset(st)), 4, bs as u64))
        .collect();
    for (fmt, st, _) in cases {
        let mut p = preset(st);
        p.format = fmt;
        let out = encode_level(
            &EncoderInput::Ldr(img.clone()),
            8,
            8,
            &p,
            &EncodeCtx::default(),
        )
        .unwrap();
        pins.check(&key(fmt, &p), &out, (gathered.len() / 16) as u64);
    }
    pins.finish(&want_pins);
}

/// One decoded level: width, height, RGBA8 texels.
type Level = (u32, u32, Vec<[u8; 4]>);

/// Converts `img` (saved as `textures/a/x.png`) through the full plan + run with `sets`, returning the summary, the
/// warning codes and the decoded RGBA8 texels of every level of the output.
fn convert_one(
    img: image::DynamicImage,
    sets: &[&str],
) -> (
    engine::api::BatchSummary,
    Vec<engine::codes::Code>,
    Vec<Level>,
) {
    let (d, _, summary, events) = run_one(&img, sets, true);
    let codes = warning_codes(&events);
    let bytes = std::fs::read(d.path().join("out/textures/a/x.dds"))
        .unwrap_or_else(|e| panic!("{e}: {summary:?} {events:#?}"));
    let f = engine::dds::read_dds(&bytes).unwrap();
    assert!(matches!(f.format, engine::dds::DdsPixelFormat::Bc1 { .. }));
    let levels = f
        .levels
        .iter()
        .map(|(w, h, r)| {
            match engine::decode::decode_level(f.format, *w, *h, &f.data[r.clone()]).unwrap() {
                engine::decode::Decoded::Ldr(px) => (*w, *h, px),
                engine::decode::Decoded::Hdr(_) => panic!("BC1 decodes LDR"),
            }
        })
        .collect();
    (summary, codes, levels)
}

fn rgba64(f: impl Fn(u32, u32) -> u8) -> image::DynamicImage {
    image::DynamicImage::ImageRgba8(image::ImageBuffer::from_fn(64, 64, |x, y| {
        image::Rgba([(x * 4) as u8, (y * 4) as u8, 90, f(x, y)])
    }))
}

/// Note FM: BC1 1-bit alpha decodes every level to alpha 0 or 255, and mip 0 is the source cut at the default cutoff
/// (`gt` 127, so alpha >= 128 is opaque).
#[test]
fn bc1_alpha_cutout_decodes_one_bit_at_every_mip() {
    let a = |x: u32, y: u32| [0u8, 60, 200, 255][((x / 3 + y / 5) % 4) as usize];
    let (summary, codes, levels) = convert_one(
        rgba64(a),
        &[
            "subtype=diffuse",
            "format=bc1",
            "alpha.policy=cutout",
            "encoder.bc1_alpha=true",
            "mips.filter=box",
        ],
    );
    assert_eq!(
        (summary.converted, summary.failed, summary.validation_failed),
        (1, 0, 0),
        "{codes:?}"
    );
    assert!(levels.len() > 1);
    for (l, (_, _, px)) in levels.iter().enumerate() {
        assert!(
            px.iter().all(|p| p[3] == 0 || p[3] == 255),
            "mip {l}: alpha other than 0 or 255"
        );
        assert!(
            px.iter().all(|p| p[3] == 255 || *p == [0, 0, 0, 0]),
            "mip {l}: a transparent texel that is not black"
        );
    }
    let src = rgba64(a).to_rgba8();
    for (i, p) in levels[0].2.iter().enumerate() {
        let s = src.get_pixel(i as u32 % 64, i as u32 / 64).0;
        assert_eq!(
            p[3] == 255,
            s[3] >= 128,
            "mip 0 texel {i}: source alpha {}",
            s[3]
        );
        // The fit follows the opaque texels only, so they keep their colour.
        if p[3] == 255 {
            let err = (0..3)
                .map(|c| (p[c] as i32 - s[c] as i32).abs())
                .max()
                .unwrap();
            assert!(err <= 12, "mip 0 texel {i}: {p:?} vs {s:?}");
        }
    }
}

/// Note FM (P8): `blend` with BC1 1-bit alpha uses the coverage-preserving mips, so the share of opaque texels holds
/// across the chain. Box mips alone would lose these thin lines (7/16 opaque) once a level averages them below 128.
#[test]
fn bc1_alpha_blend_keeps_coverage_across_mips() {
    let (summary, codes, levels) = convert_one(
        rgba64(|x, y| if x % 4 == 0 || y % 4 == 0 { 255 } else { 0 }),
        &[
            "subtype=diffuse",
            "format=bc1",
            "alpha.policy=blend",
            "encoder.bc1_alpha=true",
        ],
    );
    assert_eq!((summary.converted, summary.failed), (1, 0), "{codes:?}");
    let cov = |px: &[[u8; 4]]| px.iter().filter(|p| p[3] == 255).count() as f64 / px.len() as f64;
    let base = cov(&levels[0].2);
    assert!((base - 7.0 / 16.0).abs() < 1e-9, "base coverage {base}");
    for (l, (w, h, px)) in levels
        .iter()
        .enumerate()
        .filter(|(_, (w, h, _))| w * h >= 64)
    {
        let c = cov(px);
        assert!(
            (c - base).abs() <= 0.03,
            "mip {l} ({w}x{h}): coverage {c:.3} vs base {base:.3}"
        );
    }
    assert!(
        !codes.contains(&engine::codes::Code::ValCoverage),
        "{codes:?}"
    );
}

/// Note HR6: a resized cutout is fitted to its source's coverage, mip 0 included. The 64x64 source has one opaque
/// texel in eight (alpha 255 at x % 4 == 0, y even); halved to 32x32, every box footprint holds at most one, so a box
/// mip 0 has alpha 64 and passes nothing (0% against the source's 12.5%).
#[test]
fn a_resized_cutout_export_keeps_the_source_coverage() {
    let a = |x: u32, y: u32| {
        if x.is_multiple_of(4) && y.is_multiple_of(2) {
            255
        } else {
            0
        }
    };
    let (summary, codes, levels) = convert_one(
        rgba64(a),
        &[
            "subtype=diffuse",
            "format=bc1",
            "alpha.policy=cutout",
            "encoder.bc1_alpha=true",
            "resize=half",
            "resize_floor=16",
        ],
    );
    assert_eq!((summary.converted, summary.failed), (1, 0), "{codes:?}");
    assert!(
        !codes.contains(&engine::codes::Code::ValCoverage),
        "{codes:?}"
    );
    let (w, h, px) = &levels[0];
    assert_eq!((*w, *h), (32, 32));
    let src = rgba64(a).to_rgba8();
    let src_cov = src.pixels().filter(|p| p.0[3] > 127).count() as f64 / (64.0 * 64.0);
    let cov = px.iter().filter(|p| p[3] > 127).count() as f64 / px.len() as f64;
    assert!(
        (cov - src_cov).abs() * 100.0 <= 2.0,
        "mip 0 coverage {cov:.3} vs source {src_cov:.3}"
    );
}

/// `p` with `patch` merged in and read back through serde, as a settings layer reaches a profile (an unknown key
/// fails here).
fn with(p: &Profile, patch: serde_json::Value) -> Profile {
    let mut v = serde_json::to_value(p).unwrap();
    engine::presets::merge_json(&mut v, &patch);
    serde_json::from_value(v).unwrap()
}

/// `p` with one `--set` string applied (its scope ignored).
fn with_set(p: &Profile, set: &str) -> Profile {
    let o = engine::overrides::parse_set(set).unwrap();
    with(p, engine::overrides::to_patch(&o.field, &o.value))
}

/// The seed of encoders-sys's `exact_constant_fixture` (Note LR, LR12).
const EXACT_SEED: u32 = 0x5C0C_2026;

/// encoders-sys's `xc_fixture` (`tests/bc7.rs`, Note LR, LR12, LR14), copied: a 64x64 opaque image, row-major, whose
/// channels with `Some(v)` are v on every texel (all 0 or all 255) and whose other channels are per-block clusters
/// from the LCG `s = s * 1664525 + 1013904223` (each draw `s >> 24`), each centre on the p-bit the flat value does not
/// want: by block k % 4 two noisy clusters, a solid half beside a noisy one, near-solid, solid.
fn xc_fixture(seed: u32, flat: [Option<u8>; 3]) -> Vec<[u8; 4]> {
    let v = flat.into_iter().flatten().next().expect("a flat channel");
    assert!(
        flat.into_iter().flatten().all(|x| x == v) && (v == 0 || v == 255),
        "{flat:?}"
    );
    let free: Vec<usize> = (0..3).filter(|&c| flat[c].is_none()).collect();
    let mut s = seed;
    let mut next = move || {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (s >> 24) as i32
    };
    let centre = |d: i32| {
        if v == 0 {
            255 - 2 * (d % 16)
        } else {
            2 * (d % 16)
        }
    };
    let mut px = vec![[v, v, v, 255]; 64 * 64];
    for k in 0..256 {
        let (bx, by) = (k % 16 * 4, k / 16 * 4);
        let kind = k % 4;
        let c: [Vec<i32>; 2] =
            std::array::from_fn(|_| free.iter().map(|_| centre(next())).collect());
        for t in 0..16 {
            let (x, y) = (t % 4, t / 4);
            let vals: Vec<i32> = match kind {
                1 if x < 2 => c[0].clone(),
                0 | 1 => c[x / 2].iter().map(|m| m + next() % 5 - 2).collect(),
                2 => {
                    let up = i32::from(next() % 3 == 0);
                    c[0].iter().map(|m| m + up).collect()
                }
                _ => c[0].clone(),
            };
            let p = &mut px[(by + y) * 64 + bx + x];
            for (&ch, m) in free.iter().zip(vals) {
                p[ch] = m.clamp(0, 255) as u8;
            }
        }
    }
    px
}

/// The BC7 mode of a block.
fn bc7_mode(b: &[u8]) -> u32 {
    b[0].trailing_zeros()
}

/// Every block of `bc7` decoded (bcdec), with its mode, in raster order.
fn decoded_blocks(bc7: &[u8]) -> Vec<(u32, [u8; 64])> {
    bc7.chunks(16)
        .map(|b| {
            let mut d = [0u8; 64];
            bcdec_rs::bc7(b, &mut d, 16);
            (bc7_mode(b), d)
        })
        .collect()
}

/// Texels whose channel `c` does not decode as `want`.
fn off_texels(bc7: &[u8], c: usize, want: u8) -> usize {
    decoded_blocks(bc7)
        .iter()
        .map(|(_, d)| d.chunks(4).filter(|t| t[c] != want).count())
        .sum()
}

/// Note LR (LR8): `sdc-base` guards G on `rmaos`, so a flat metal of 0 or 255 decodes exactly. `xc_fixture` as an
/// opaque `_rmaos` (G flat, R and B clusters on the p-bit G does not want), encoded through the engine with the
/// profile `cs-quality` resolves for `rmaos`.
#[test]
fn rmaos_keeps_flat_metal_exact() {
    let p = profile(Subtype::Rmaos);
    assert_eq!(p.format, Format::Bc7);
    for g in [0u8, 255] {
        let px = xc_fixture(EXACT_SEED, [None, Some(g), None]);
        let out = encode(&EncoderInput::Ldr(px), 64, 64, &p);
        assert_eq!(off_texels(&out, 1, g), 0, "G {g}: texels decoded off");
    }
}

/// Note LR (LR8): `complex_material` keeps A (exact opaque) and guards G. With alpha 255 every decoded alpha is 255;
/// G = 255 is exact in every block (the forced p-bit 1 decodes it), and G = 0 in every block whose mode is not 6,
/// where the forced p-bits may lose it (A wins, BC7-C4). The resolved effort is `sdc-base`'s Default, which has
/// p-bit-free opaque modes, so few or no mode-6 blocks are expected; the counts are printed.
#[test]
fn complex_material_keeps_alpha_and_flat_metal() {
    let p = profile(Subtype::ComplexMaterial);
    assert_eq!(p.format, Format::Bc7);
    assert!(p.alpha.exact_opaque);
    assert_eq!(p.encoder.effort, Effort::Default);
    for g in [0u8, 255] {
        let px = xc_fixture(EXACT_SEED, [None, Some(g), None]);
        let out = encode(&EncoderInput::Ldr(px), 64, 64, &p);
        assert_eq!(off_texels(&out, 3, 255), 0, "G {g}: alpha below 255");
        let blocks = decoded_blocks(&out);
        let mode6 = blocks.iter().filter(|(m, _)| *m == 6).count();
        // Only G = 0 may lose to A's forced p-bits, and only in mode 6.
        let off: usize = blocks
            .iter()
            .filter(|(m, _)| g == 255 || *m != 6)
            .map(|(_, d)| d.chunks(4).filter(|t| t[1] != g).count())
            .sum();
        let off6 = off_texels(&out, 1, g) - off;
        println!(
            "G {g}: {mode6} mode-6 blocks of {}, {off6} texels off in them",
            blocks.len()
        );
        assert_eq!(off, 0, "G {g}: texels decoded off");
    }
}

/// A 64x64 weight-alpha colour image, row-major, from encoders-sys's `flat_alpha_blocks` LCG (`s = s * 1664525 +
/// 1013904223`, each draw `s >> 24`) seeded with `seed`: block k (row-major blocks) is a ramp between two random colours
/// when k is even and random colour noise when it is odd, and its alpha is 0 throughout when k % 3 is 0, 255
/// throughout when it is 1, and random per texel when it is 2.
fn weight_alpha_fixture(seed: u32) -> Vec<[u8; 4]> {
    let mut s = seed;
    let mut next = move || {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (s >> 24) as i32
    };
    let mut px = vec![[0u8; 4]; 64 * 64];
    for k in 0..256usize {
        let ends = [[next(), next(), next()], [next(), next(), next()]];
        for t in 0..16usize {
            let mut c: [u8; 4] = if k % 2 == 0 {
                let t = t as i32;
                std::array::from_fn(|c| {
                    if c == 3 {
                        0
                    } else {
                        (ends[0][c] + (ends[1][c] - ends[0][c]) * t / 15) as u8
                    }
                })
            } else {
                [next() as u8, next() as u8, next() as u8, 0]
            };
            c[3] = match k % 3 {
                0 => 0,
                1 => 255,
                _ => next() as u8,
            };
            px[(k / 16 * 4 + t / 4) * 64 + k % 16 * 4 + t % 4] = c;
        }
    }
    px
}

/// The texels, and the blocks holding them, whose decoded alpha leaves the source's 0 or 255 in a source block whose
/// alpha is 0 throughout or 255 throughout; and how many such blocks there are.
fn flat_alpha_off(px: &[[u8; 4]], out: &[u8]) -> (usize, usize, usize) {
    let src = encoders_sys::gather_blocks(px, 64, 64);
    let (mut texels, mut blocks, mut flat) = (0, 0, 0);
    for (blk, s) in out.chunks(16).zip(src.chunks(16)) {
        let a = s[0][3];
        if !matches!(a, 0 | 255) || s.iter().any(|t| t[3] != a) {
            continue;
        }
        flat += 1;
        let mut d = [0u8; 64];
        bcdec_rs::bc7(blk, &mut d, 16);
        let n = d.chunks(4).filter(|t| t[3] != a).count();
        (texels, blocks) = (texels + n, blocks + usize::from(n > 0));
    }
    (texels, blocks, flat)
}

/// Note NC (NC7): `pbr_subsurface` and `pbr_fuzz` keep their alpha as a weight, so `sdc-base` turns their channel guard's
/// A on: through the engine with the profile `cs-quality` resolves, every block of `weight_alpha_fixture` whose alpha
/// is 0 or 255 throughout decodes it exactly. Without A, `pbr_fuzz` loses it in some of those blocks (the counts are
/// printed).
#[test]
fn the_weight_guard_keeps_flat_alpha_exact() {
    let px = weight_alpha_fixture(0xA17A_2026);
    for st in [Subtype::PbrFuzz, Subtype::PbrSubsurface] {
        let p = profile(st);
        assert_eq!((p.format, p.alpha.policy), (Format::Bc7, AlphaPolicy::Data));
        let out = encode(&EncoderInput::Ldr(px.clone()), 64, 64, &p);
        let (texels, blocks, flat) = flat_alpha_off(&px, &out);
        assert!(flat > 0, "the fixture holds no flat-alpha block");
        assert_eq!(
            (texels, blocks),
            (0, 0),
            "{st:?}: texels and blocks of {flat} flat-alpha blocks decoded off"
        );
    }
    // The unguarded witness is AMD's bytes; an Intel CPU writes other bytes (Note JC), so there only the guarded half
    // above is checked.
    if encoders_sys::intel_cpu() {
        eprintln!("skipped: the unguarded witness is AMD's bytes (Note JC)");
        return;
    }
    let mut off = profile(Subtype::PbrFuzz);
    off.alpha.exact_opaque = false;
    let out = encode(&EncoderInput::Ldr(px.clone()), 64, 64, &off);
    let (texels, blocks, flat) = flat_alpha_off(&px, &out);
    println!("unguarded: {texels} texels off in {blocks} of {flat} flat-alpha blocks");
    assert!(texels > 0, "unguarded keeps every flat alpha");
}

/// Note LR (LR8): a user's `encoder.channel_guard.b = true` on a type `sdc-base` guards nothing (`diffuse`) keeps a
/// flat B of 0 or 255 exact.
#[test]
fn a_user_guard_keeps_a_flat_channel() {
    let base = profile(Subtype::Diffuse);
    assert!(!base.encoder.perceptual && base.format == Format::Bc7);
    let p = with_set(&base, "encoder.channel_guard.b=true");
    for b in [0u8, 255] {
        let px = xc_fixture(EXACT_SEED, [None, None, Some(b)]);
        let out = encode(&EncoderInput::Ldr(px.clone()), 64, 64, &p);
        assert_eq!(off_texels(&out, 2, b), 0, "B {b}: texels decoded off");
        // The fixture puts R and G on the p-bit B does not want, so unguarded it loses B somewhere.
        let plain = encode(&EncoderInput::Ldr(px), 64, 64, &base);
        let lost = off_texels(&plain, 2, b);
        let blocks = decoded_blocks(&plain)
            .iter()
            .filter(|(_, d)| d.chunks(4).any(|t| t[2] != b))
            .count();
        println!("B {b} unguarded: {lost} texels off in {blocks} blocks");
        assert!(lost > 0, "B {b}: unguarded is exact too");
    }
}

/// Note LR (LR8): under perceptual the channel guard still applies (a constraint, not a weighting): a perceptual
/// colour profile with `encoder.channel_guard.g = true` keeps a flat G exact. Perceptual weights G highly, so
/// unguarded it rarely loses G: of `xc_fixture` at seeds `EXACT_SEED` + 0 to 4 with G 0 and 255 (searched when this
/// was written), only seed + 3 with G 255 loses it (one texel), which makes that fixture the witness.
#[test]
fn perceptual_guard_keeps_flat_green() {
    let mut base = profile(Subtype::Diffuse);
    base.encoder.perceptual = true;
    let p = with(
        &base,
        serde_json::json!({ "encoder": { "channel_guard": { "g": true } } }),
    );
    for (seed, g) in [(EXACT_SEED, 0u8), (EXACT_SEED, 255), (EXACT_SEED + 3, 255)] {
        let px = xc_fixture(seed, [None, Some(g), None]);
        let out = encode(&EncoderInput::Ldr(px), 64, 64, &p);
        assert_eq!(
            off_texels(&out, 1, g),
            0,
            "{seed:#x} G {g}: texels decoded off"
        );
    }
    // The witness is AMD's bytes (one texel on the AVX2 and AVX-512 paths); an Intel CPU writes other bytes (Note JC),
    // so there only the guarded half above is checked.
    if encoders_sys::intel_cpu() {
        eprintln!("skipped: the unguarded witness is AMD's bytes (Note JC)");
        return;
    }
    let witness = xc_fixture(EXACT_SEED + 3, [None, Some(255), None]);
    let plain = encode(&EncoderInput::Ldr(witness), 64, 64, &base);
    let lost = off_texels(&plain, 1, 255);
    println!("unguarded witness: {lost} texels off");
    assert!(lost > 0, "unguarded keeps the witness's G");
}

/// encoders-sys's `opaque_white_noise` (`tests/bc7.rs`, Task 4 step F2's input), copied: 128x128 opaque xorshift64
/// noise, row-major.
fn f2_noise() -> Vec<[u8; 4]> {
    let mut s = 0x1234_5678_9ABC_DEF1u64;
    (0..128 * 128)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            [s as u8, (s >> 8) as u8, (s >> 16) as u8, 255]
        })
        .collect()
}

/// BC7-O16, O20 (Note LR, LR8): `encoder.bc7_flat_tolerance` applies under perceptual, through the tuned entry with the
/// level's perceptual weights: on Task 4 step F2's noise `data` writes other bytes than perceptual alone, and
/// `default` is the plain perceptual call.
#[test]
fn perceptual_bc7_takes_the_flat_tolerance() {
    let mut p = profile(Subtype::Diffuse);
    p.encoder.perceptual = true;
    let px = f2_noise();
    let input = EncoderInput::Ldr(px.clone());
    let default = encode(&input, 128, 128, &p);
    let mut plain = raw_bc7e(
        &px,
        128,
        128,
        encoders_sys::Bc7Params {
            level: bc7_level(p.encoder.effort),
            perceptual: true,
            exact_opaque: p.alpha.exact_opaque,
        },
    );
    for b in plain.chunks_mut(16) {
        encoders_sys::bc7_fixup::force_opaque_rotated(b.try_into().unwrap());
    }
    assert!(default == plain, "default is not the plain perceptual call");
    let data = encode(
        &input,
        128,
        128,
        &with(
            &p,
            serde_json::json!({ "encoder": { "bc7_flat_tolerance": "data" } }),
        ),
    );
    let changed = default
        .chunks(16)
        .zip(data.chunks(16))
        .filter(|(a, b)| a != b)
        .count();
    println!("data changed {changed} of {} blocks", default.len() / 16);
    // Few blocks (4 of 1,024 on the AMD AVX2 and AVX-512 paths), so the count is AMD's bytes; an Intel CPU writes
    // other bytes (Note JC) and could change none here.
    if encoders_sys::intel_cpu() {
        eprintln!("skipped: the changed-block control is AMD's bytes (Note JC)");
    } else {
        assert!(changed > 0, "data wrote perceptual alone's bytes");
    }
    let explicit = with(
        &p,
        serde_json::json!({ "encoder": { "bc7_flat_tolerance": "default" } }),
    );
    assert!(encode(&input, 128, 128, &explicit) == default);
}

/// An alpha-0 `_m` source for the zero-fix tests (Note LR, LR18): `xc_fixture`'s rmaos-like colour (R and B clusters on
/// the p-bit G does not want), G flat at 255 in the top half and at 0 in the bottom half. `height` puts a varying
/// alpha on blocks whose `(bx + by) % 3 != 0` and keeps the other blocks at alpha 0; without it alpha is 0 throughout.
fn alpha_zero_m(height: bool) -> Rgba32F {
    let (hi, lo) = (
        xc_fixture(EXACT_SEED, [None, Some(255), None]),
        xc_fixture(EXACT_SEED + 1, [None, Some(0), None]),
    );
    let px = (0..64 * 64usize)
        .map(|i| {
            let (x, y) = (i % 64, i / 64);
            let [r, g, b, _] = if y < 32 { hi[i] } else { lo[i] };
            let a = if height && (x / 4 + y / 4) % 3 != 0 {
                (10 + (x * 5 + y * 3) % 200) as u8
            } else {
                0
            };
            [r, g, b, a].map(|c| f32::from(c) / 255.0)
        })
        .collect();
    Rgba32F {
        width: 64,
        height: 64,
        px,
    }
}

/// What the zero-fix tests check at one mip: in every all-0 source block (alpha 0 at all 16 texels) every decoded alpha
/// is 0, and in every block whose source G is 0 or 255 throughout every G decodes exactly. Returns the failures and
/// the (alpha-0 blocks, flat-G blocks) it checked. G flat in only part of a block is best effort (BC7-C10) and is not
/// asserted.
fn zero_m_failures(
    px: &[[u8; 4]],
    w: u32,
    h: u32,
    out: &[u8],
    what: &str,
) -> (Vec<String>, usize, usize) {
    let (mut bad, mut zero, mut flat) = (vec![], 0, 0);
    let src = encoders_sys::gather_blocks(px, w, h);
    for (i, (blk, s)) in out.chunks(16).zip(src.chunks(16)).enumerate() {
        let mut d = [0u8; 64];
        bcdec_rs::bc7(blk, &mut d, 16);
        if s.iter().all(|t| t[3] == 0) {
            zero += 1;
            if d.chunks(4).any(|t| t[3] != 0) {
                bad.push(format!("{what} block {i}: alpha decodes above 0"));
            }
        }
        let g0 = s[0][1];
        if (g0 == 0 || g0 == 255) && s.iter().all(|t| t[1] == g0) {
            flat += 1;
            if d.chunks(4).any(|t| t[1] != g0) {
                bad.push(format!("{what} block {i}: G {g0} decodes off"));
            }
        }
    }
    (bad, zero, flat)
}

/// The profile of an alpha-0 `_m` (complex material on, parallax off) at `effort`, with A as given.
fn zero_m_profile(effort: Effort, a: bool) -> Profile {
    let mut p = profile(Subtype::ComplexMaterial);
    p.alpha.parallax = Some(false);
    p.alpha.exact_opaque = a;
    p.encoder.effort = effort;
    p
}

/// `zero_m_failures` over every mip of both sources at each effort, with A as given. Returns every failure and the
/// totals checked.
fn zero_m_run(a: bool) -> (Vec<String>, usize, usize) {
    let (mut bad, mut zero, mut flat) = (vec![], 0, 0);
    for effort in [
        Effort::Ultrafast,
        Effort::Fast,
        Effort::Default,
        Effort::Max,
    ] {
        let p = zero_m_profile(effort, a);
        for height in [false, true] {
            let work = preprocess(alpha_zero_m(height), &p);
            for (l, level) in build_chain(&work, &p).iter().enumerate() {
                let EncoderInput::Ldr(px) = to_encoder_input(level, &work, &p) else {
                    panic!("LDR input expected");
                };
                let (w, h) = (level.width, level.height);
                let out = encode(&EncoderInput::Ldr(px.clone()), w, h, &p);
                let what = format!("{effort:?} height {height} A {a} mip {l}");
                let (b, z, f) = zero_m_failures(&px, w, h, &out, &what);
                bad.extend(b);
                (zero, flat) = (zero + z, flat + f);
            }
        }
    }
    (bad, zero, flat)
}

/// BC7-O29 (e2), G3 (Note LR, LR18): the profile `cs-quality` resolves for `complex_material` (A on, G guarded) keeps
/// alpha 0 in every all-0 block and G exact in every flat-G block, at each effort and every mip. A pin of existing
/// behaviour: A, not the zero fix, keeps the 0 (the fix has nothing left to do on these blocks).
#[test]
fn complex_m_keeps_alpha_zero_and_g_with_a_on() {
    let p = profile(Subtype::ComplexMaterial);
    assert!(p.alpha.exact_opaque, "cs-quality resolves A on for _m");
    assert!(p.encoder.channel_guard.g, "and the G guard");
    let (bad, zero, flat) = zero_m_run(true);
    println!("checked {zero} all-0 blocks and {flat} flat-G blocks");
    assert!(zero > 0 && flat > 0, "the sources hold no block to check");
    assert!(
        bad.is_empty(),
        "{} failures, first: {:?}",
        bad.len(),
        &bad[..bad.len().min(6)]
    );
}

/// BC7-O29 (e2): an alpha-0 `_m` with A off is encoded as with A (the route): the bytes equal the A-on encode's, and
/// the same two properties hold. Before the route (with the ungated fix, and no route) 30 flat-G blocks lost G 255 and
/// no alpha stayed above 0, because the fix cleared the p-bits of blocks the A-off kernel left above 0 (G3); with the
/// zero arm off and no route 33 blocks kept alpha above 0 and G held (Task 6r report, Fix round 1). The two properties
/// are checked before the byte equality, so a regression shows the G3 symptom, not only "A off is not encoded as A on"
/// (BC7-C37).
#[test]
fn alpha_zero_m_with_a_off_keeps_alpha_and_g() {
    let (bad, zero, flat) = zero_m_run(false);
    println!("checked {zero} all-0 blocks and {flat} flat-G blocks");
    assert!(zero > 0 && flat > 0, "the sources hold no block to check");
    assert!(
        bad.is_empty(),
        "{} failures, first: {:?}",
        bad.len(),
        &bad[..bad.len().min(6)]
    );
    let payload_efforts = [
        Effort::Ultrafast,
        Effort::Fast,
        Effort::Default,
        Effort::Max,
    ];
    assert!(
        payload_efforts.contains(&Effort::Fast),
        "Fast needs the payload equality check"
    );
    for effort in payload_efforts {
        let (on, off) = (zero_m_profile(effort, true), zero_m_profile(effort, false));
        let work = preprocess(alpha_zero_m(false), &on);
        for level in build_chain(&work, &on).iter() {
            let EncoderInput::Ldr(px) = to_encoder_input(level, &work, &on) else {
                panic!("LDR input expected");
            };
            let input = EncoderInput::Ldr(px);
            let (w, h) = (level.width, level.height);
            assert!(
                encode(&input, w, h, &on) == encode(&input, w, h, &off),
                "{effort:?} {w}x{h}: A off is not encoded as A on"
            );
        }
    }
}

/// Note NU2: a parallax-on `_m` whose source has no alpha is written with alpha 0 (the pipeline zeroes it), so the job's
/// `EncodeCtx::alpha_zero` gives it the alpha-0 route: A and the exact-0 fix. Without the flag the profile-only route
/// (A off, no fix) leaves blocks whose alpha decodes above 0 (33 in the Task 6r report).
#[test]
fn a_parallax_on_m_without_source_alpha_keeps_alpha_zero() {
    let ctx = EncodeCtx {
        alpha_zero: true,
        ..Default::default()
    };
    let (mut bad, mut zero) = (vec![], 0);
    for effort in [
        Effort::Ultrafast,
        Effort::Fast,
        Effort::Default,
        Effort::Max,
    ] {
        let mut p = zero_m_profile(effort, false);
        p.alpha.parallax = Some(true);
        let work = preprocess(alpha_zero_m(false), &p);
        for (l, level) in build_chain(&work, &p).iter().enumerate() {
            let EncoderInput::Ldr(px) = to_encoder_input(level, &work, &p) else {
                panic!("LDR input expected");
            };
            let (w, h) = (level.width, level.height);
            let out = encode_level(&EncoderInput::Ldr(px.clone()), w, h, &p, &ctx).unwrap();
            let (b, z, _) = zero_m_failures(&px, w, h, &out, &format!("{effort:?} mip {l}"));
            bad.extend(b);
            zero += z;
        }
    }
    assert!(zero > 0, "the source holds no all-0 block to check");
    assert!(
        bad.is_empty(),
        "{} failures, first: {:?}",
        bad.len(),
        &bad[..bad.len().min(6)]
    );
}
/// `rrefine`'s production Max refine (Note NN6) of `out`, the ISPC bases of `halves` (`width` wide, the source): each
/// block's natural on its base, the mip's skip threshold over them in raster order, then per block the re-pick unless
/// it skips, and the route's Max search.
fn refine_test_payload(
    halves: &[[u16; 4]],
    width: u32,
    out: &mut [u8],
    route: Bc6hRoute,
    peak: f32,
) {
    use rrefine::bc6h::oracle::{
        refine_hdr_block_items, refine_value_block_items, ITEM_JOINT, ITEM_NEIGH, ITEM_REPICK,
    };
    use rrefine::bc6h::{hdr_natural, skip_threshold, skips_repick, value_natural};
    let w = width as usize;
    let src = |i: usize| -> [[u16; 3]; 16] {
        let (x, y) = (i % (w / 4) * 4, i / (w / 4) * 4);
        std::array::from_fn(|t| {
            let [r, g, b, _] = halves[(y + t / 4) * w + x + t % 4];
            [r, g, b]
        })
    };
    let value = |i: usize| src(i).map(|q| q.map(|h| half::f16::from_bits(h).to_f32()));
    let naturals: Vec<Option<f64>> = out
        .as_chunks::<16>()
        .0
        .iter()
        .enumerate()
        .map(|(i, base)| match route {
            Bc6hRoute::MaxValue => value_natural(&value(i), base),
            Bc6hRoute::MaxPeak => hdr_natural(&src(i), base),
            Bc6hRoute::Ispc(_) => unreachable!(),
        })
        .collect();
    let threshold = skip_threshold(naturals.iter().copied());
    for (i, base) in out.as_chunks_mut::<16>().0.iter_mut().enumerate() {
        let pick = if skips_repick(naturals[i], threshold) {
            0
        } else {
            ITEM_REPICK
        };
        *base = match route {
            Bc6hRoute::MaxValue => refine_value_block_items(&value(i), base, ITEM_JOINT | pick),
            Bc6hRoute::MaxPeak => {
                refine_hdr_block_items(&src(i), base, peak, ITEM_NEIGH | ITEM_JOINT | pick)
            }
            Bc6hRoute::Ispc(_) => unreachable!(),
        };
    }
}

/// The Max encode of stored `rgb` in `domain`, observed and with its base captured, from the default Rayon pool and
/// from a one-worker pool (asserted equal), checked against a `base_only` and a `time_phases` encode: the route, the
/// block observations, the payload and the base.
fn max_bands_checked(
    rgb: &[[f32; 3]],
    w: u32,
    h: u32,
    domain: engine::ops::Domain,
) -> (
    Bc6hRoute,
    Vec<Option<Bc6hBlockObservation>>,
    Vec<u8>,
    Vec<u8>,
) {
    let options = Bc6hProbeOptions {
        observe_blocks: true,
        capture_base: true,
        ..Default::default()
    };
    let encode = |options| {
        encode_bc6h_stored_for_test(
            rgb.iter().copied(),
            w,
            h,
            domain,
            Effort::Max,
            options,
            &EncodeCtx::default(),
        )
        .unwrap()
    };
    let plain = encode(options);
    let one = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap()
        .install(|| encode(options));
    assert_eq!(plain.payload, one.payload);
    assert_eq!(plain.blocks, one.blocks);
    let base = encode(Bc6hProbeOptions {
        base_only: true,
        ..options
    });
    assert_eq!(plain.base.as_deref(), Some(base.payload.as_slice()));
    assert!(plain.phases.is_none());
    assert_eq!(
        plain.payload,
        encode(Bc6hProbeOptions {
            time_phases: true,
            ..options
        })
        .payload
    );
    (
        plain.route,
        plain.blocks.unwrap(),
        plain.payload,
        base.payload,
    )
}

#[test]
fn max_bc6h_bands_keep_block_masks_and_worker_count_independent() {
    use engine::ops::Domain;
    use rrefine::bc6h::ValueAccumulator::{Grid, Wide};

    let (w, h) = (8, 9);
    let mut rgb = vec![[0.015625; 3]; (w * h) as usize];
    rgb[(w + 2) as usize] = [32.0, 24.0, 12.0];
    rgb[(5 * w + 4) as usize] = [8.0, 7.0, 4.0];
    let (route, blocks, payload, base) = max_bands_checked(&rgb, w, h, Domain::Hdr);
    assert_eq!(route, Bc6hRoute::MaxPeak);
    assert_eq!(
        blocks,
        [1 << 6, 0, 0, 1 << 4, 0, 0].map(|mask| Some(Bc6hBlockObservation::Peak(mask)))
    );
    let rust = stored_max_in(
        Domain::Hdr,
        &rgb,
        w,
        h,
        Bc6hProbeOptions {
            rust_refine: true,
            ..Default::default()
        },
        &EncodeCtx::default(),
    )
    .unwrap();
    // Rust moves no block of this mip, so the kernel must move none either.
    assert_eq!(rust.payload, base, "the Rust MaxPeak refine moved a block");
    assert!(
        payload == rust.payload,
        "MaxPeak block {:?} differs from the Rust refine",
        first_block_diff(&payload, &rust.payload)
    );

    // Two 64x highlights in every other block: the per-texel guard decides blocks and the refine moves some, so the
    // pool comparison covers a MaxPeak payload that must change.
    let (w, h) = (32, 16);
    let rgb = hdr_rgb(w, h, 0x7064, Some(64.0));
    let (route, blocks, payload, base) = max_bands_checked(&rgb, w, h, Domain::Hdr);
    assert_eq!(route, Bc6hRoute::MaxPeak);
    let both = Some(Bc6hBlockObservation::Peak((1 << 5) | (1 << 10)));
    assert!(
        blocks.contains(&both),
        "no block qualifies twice: {blocks:?}"
    );
    assert_ne!(
        payload, base,
        "the two-highlight MaxPeak refine moved no block"
    );
    let rust = stored_max_in(
        Domain::Hdr,
        &rgb,
        w,
        h,
        Bc6hProbeOptions {
            rust_refine: true,
            observe_blocks: true,
            ..Default::default()
        },
        &EncodeCtx::default(),
    )
    .unwrap();
    assert_eq!(rust.blocks.as_deref(), Some(blocks.as_slice()));
    assert!(
        payload == rust.payload,
        "two-highlight MaxPeak block {:?} differs from the Rust refine",
        first_block_diff(&payload, &rust.payload)
    );

    // In range: MaxValue over three bands of four blocks, block 6 (band 1) near-black green off the value grid.
    let (w, h) = (16, 12);
    let mut rgb = in_range_rgb(w, h, 0xBA4D);
    for t in 0..16u32 {
        rgb[((4 + t / 4) * w + 8 + t % 4) as usize][1] = 2.0e-7 * (1 + t) as f32;
    }
    let (route, blocks, payload, base) = max_bands_checked(&rgb, w, h, Domain::HdrSrgb);
    assert_eq!(route, Bc6hRoute::MaxValue);
    let want: Vec<_> = (0..12)
        .map(|b| {
            Some(Bc6hBlockObservation::Value(if b == 6 {
                Wide
            } else {
                Grid
            }))
        })
        .collect();
    assert_eq!(blocks, want);
    assert_ne!(payload, base, "the MaxValue refine moved no block");
}

/// In-range stored RGB on the 16-bit grid (`v / 65535`, v from 8000 to 62000): a diagonal ramp per channel with
/// noise, so the blocks hold no exact BC6H line, and every value scaled by 255 lies on the value grid.
fn in_range_rgb(w: u32, h: u32, seed: u64) -> Vec<[f32; 3]> {
    let mut rng = gen::Rng(seed);
    (0..w * h)
        .map(|i| {
            let t = (i % w + i / w) as f32 / (w + h) as f32;
            [0.0f32, 0.3, 0.6].map(|phase| {
                let v = (t + phase).fract() * 50000.0 + 8000.0 + rng.below(4000) as f32;
                v.floor() / 65535.0
            })
        })
        .collect()
}

fn stored_max(
    rgb: &[[f32; 3]],
    w: u32,
    h: u32,
    options: Bc6hProbeOptions,
    ctx: &EncodeCtx,
) -> Result<Bc6hProbeOutput, Cancelled> {
    stored_max_in(engine::ops::Domain::HdrSrgb, rgb, w, h, options, ctx)
}

fn stored_max_in(
    domain: engine::ops::Domain,
    rgb: &[[f32; 3]],
    w: u32,
    h: u32,
    options: Bc6hProbeOptions,
    ctx: &EncodeCtx,
) -> Result<Bc6hProbeOutput, Cancelled> {
    encode_bc6h_stored_for_test(rgb.iter().copied(), w, h, domain, Effort::Max, options, ctx)
}

/// Linear HDR stored RGB: a diagonal ramp per channel from about 0.02 to 6 with noise, so the blocks hold no exact
/// BC6H line. With `highlight`, texels 5 and 10 of every other block (in raster block order) are that many times
/// brighter, so at 64 they qualify for the peak guard (`rrefine::bc6h::peak_qmask`: 32x the block's log mean). Two
/// highlights, not one: the block peak's own floor already holds a lone highlight, so only the second one's floor
/// shows whether the per-texel guard reached the refine.
fn hdr_rgb(w: u32, h: u32, seed: u64, highlight: Option<f32>) -> Vec<[f32; 3]> {
    let mut rng = gen::Rng(seed);
    let bw = w.div_ceil(4);
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let t = (x + y) as f32 / (w + h) as f32;
            let rgb = [0.0f32, 0.3, 0.6].map(|phase| {
                let v = (t + phase).fract() * 6.0 + 0.02;
                v * (1.0 + rng.below(256) as f32 / 1024.0)
            });
            let texel = (x % 4, y % 4);
            let hot =
                (x / 4 + y / 4 * bw).is_multiple_of(2) && (texel == (1, 1) || texel == (2, 2));
            match highlight {
                Some(k) if hot => rgb.map(|v| v * k),
                _ => rgb,
            }
        })
        .collect()
}

/// Plan 3.4-bc6h-ispc-refine Task 7: the kernel refines a MaxPeak mip as `rrefine`'s per-block search does
/// (`rust_refine`, the oracle), on the CPU's path and on forced SSE2 and AVX2: a whole size and two padded ones, a mip
/// whose highlights qualify for the peak guard, and an all-black mip (peak floor 1e-9, no qualifying texel).
#[test]
fn max_peak_kernel_refine_equals_the_rust_refine() {
    use encoders_sys::IspcTarget;
    use engine::ops::Domain;
    let ctx = EncodeCtx::default();
    let targets = [None, Some(IspcTarget::Sse2), Some(IspcTarget::Avx2)];
    let mut cases: Vec<(String, u32, u32, Vec<[f32; 3]>)> = [(64u32, 32u32), (9, 7), (13, 5)]
        .into_iter()
        .map(|(w, h)| {
            let rgb = hdr_rgb(w, h, 0x7000 + u64::from(w * h), None);
            (format!("{w}x{h}"), w, h, rgb)
        })
        .collect();
    cases.push((
        "64x highlight".into(),
        32,
        16,
        hdr_rgb(32, 16, 0x7064, Some(64.0)),
    ));
    cases.push(("all black".into(), 12, 8, vec![[0.0; 3]; 96]));
    for (name, w, h, rgb) in &cases {
        for target in targets
            .into_iter()
            .filter(|t| t.is_none_or(IspcTarget::supported))
        {
            let encode = |rust_refine| {
                let options = Bc6hProbeOptions {
                    target,
                    capture_base: true,
                    observe_blocks: true,
                    rust_refine,
                    ..Default::default()
                };
                stored_max_in(Domain::Hdr, rgb, *w, *h, options, &ctx).unwrap()
            };
            let (kernel, rust) = (encode(false), encode(true));
            let what = format!("{name} {target:?}");
            assert_eq!(kernel.route, Bc6hRoute::MaxPeak, "{what}");
            assert_eq!(kernel.base, rust.base, "{what}: the two sides' bases");
            assert_eq!(kernel.blocks, rust.blocks, "{what}: observations");
            let masks: Vec<u16> = kernel
                .blocks
                .iter()
                .flatten()
                .map(|b| match b {
                    Some(Bc6hBlockObservation::Peak(m)) => *m,
                    other => panic!("{what}: observation {other:?}"),
                })
                .collect();
            if name == "all black" {
                assert!(masks.iter().all(|&m| m == 0), "{what}: {masks:?}");
            } else {
                assert_ne!(
                    Some(&rust.payload),
                    rust.base.as_ref(),
                    "{what}: the Rust refine moved no block"
                );
            }
            if name == "64x highlight" {
                let both = masks.iter().filter(|&&m| m == (1 << 5) | (1 << 10)).count();
                assert!(
                    both > 0 && masks.iter().all(|&m| m & !((1 << 5) | (1 << 10)) == 0),
                    "{what}: qualifying texels {masks:?}"
                );
            }
            assert!(
                kernel.payload == rust.payload,
                "{what}: block {:?} differs from the Rust refine",
                first_block_diff(&kernel.payload, &rust.payload)
            );
        }
    }
}

/// Task 7: a raw MaxPeak mip with malformed halves (NaN `0x7E00`, -inf `0xFC00`, +inf `0x7C00`) is repaired first
/// (`0`, `0`, `0x7BFF`, as `raw_max_bc6h_matches_explicitly_canonical_rgb` pins) and then refined in the kernel as
/// `rrefine` refines the canonical halves, at the canonical halves' mip peak.
#[test]
fn a_repaired_hdr_mip_refines_alike() {
    let p = bc6h_profile(Subtype::HdrSky, Effort::Max);
    let (w, h) = (9u32, 7u32);
    let mut canonical: Vec<[u16; 4]> = hdr_rgb(w, h, 0x7E9A, None)
        .iter()
        .map(|c| {
            let [r, g, b] = c.map(|v| half::f16::from_f32(v).to_bits());
            [r, g, b, 0x3C00]
        })
        .collect();
    let mut raw = canonical.clone();
    for (i, (bad, repaired)) in [(0x7E00u16, 0u16), (0xFC00, 0), (0x7C00, 0x7BFF)]
        .into_iter()
        .enumerate()
    {
        let t = 17 * i + 3;
        raw[t][i] = bad;
        canonical[t][i] = repaired;
    }
    assert_eq!(bc6h_level_for(&p, &raw), Bc6hRoute::MaxPeak);
    let (pw, ph) = (12u32, 8u32);
    let padded: Vec<[u16; 4]> = (0..ph)
        .flat_map(|y| (0..pw).map(move |x| (x, y)))
        .map(|(x, y)| canonical[(y.min(h - 1) * w + x.min(w - 1)) as usize])
        .collect();
    let mut want = vec![0u8; (pw / 4 * (ph / 4) * 16) as usize];
    encoders_sys::bc6h_compress_rows(
        &padded,
        pw,
        ph,
        &mut want,
        encoders_sys::Bc6hLevel::VeryslowPeak,
    );
    let base = want.clone();
    let peak = rrefine::bc6h::mip_peak(&canonical, w as usize, || false).unwrap();
    refine_test_payload(&padded, pw, &mut want, Bc6hRoute::MaxPeak, peak);
    assert_ne!(want, base, "the Rust refine moved no block");
    for (name, input) in [("raw", raw), ("canonical", canonical)] {
        let got = encode(&EncoderInput::Hdr(input), w, h, &p);
        assert!(
            got == want,
            "{name}: block {:?} differs from the Rust refine of the canonical halves",
            first_block_diff(&got, &want)
        );
    }
}

/// Task 7: a cancel raised after a MaxPeak band's refine fails the mip, after the first of three bands and after the
/// third; a hook that never fires changes nothing.
#[test]
fn a_cancel_after_the_first_peak_band_returns_cancelled() {
    use engine::ops::Domain;
    use std::sync::atomic::Ordering;
    let (w, h) = (16u32, 12u32);
    let rgb = hdr_rgb(w, h, 0xCA2D, Some(64.0));
    let run = |cancel_at| {
        let flag = Arc::new(AtomicBool::new(false));
        let ctx = EncodeCtx {
            cancel: Some(flag.clone()),
            ..Default::default()
        };
        let options = Bc6hProbeOptions {
            cancel_at,
            ..Default::default()
        };
        let out = stored_max_in(Domain::Hdr, &rgb, w, h, options, &ctx);
        (
            out.map(|o| (o.route, o.payload)),
            flag.load(Ordering::Relaxed),
        )
    };
    let (plain, set) = run(None);
    assert!(!set);
    let (route, plain) = plain.unwrap();
    assert_eq!(route, Bc6hRoute::MaxPeak);
    for n in [1, 3] {
        let (out, set) = run(Some(Bc6hCancelAt::AfterBands(n)));
        assert!(set, "AfterBands({n}) did not set the flag");
        assert_eq!(out, Err(Cancelled), "AfterBands({n})");
    }
    let (out, set) = run(Some(Bc6hCancelAt::AfterBands(4)));
    assert!(!set, "AfterBands(4) fired on a mip of three bands");
    assert_eq!(out, Ok((Bc6hRoute::MaxPeak, plain)));
}

/// The first 16-byte block where `a` and `b` differ.
fn first_block_diff(a: &[u8], b: &[u8]) -> Option<usize> {
    a.chunks(16).zip(b.chunks(16)).position(|(x, y)| x != y)
}

/// Plan 3.4-bc6h-ispc-refine Task 5: the kernel refines a MaxValue mip as `rrefine`'s per-block search does
/// (`rust_refine`, the oracle), on the CPU's path and on forced SSE2 and AVX2, at a whole size and two padded ones.
#[test]
fn max_value_kernel_refine_equals_the_rust_refine() {
    use encoders_sys::IspcTarget;
    let ctx = EncodeCtx::default();
    let targets = [None, Some(IspcTarget::Sse2), Some(IspcTarget::Avx2)];
    for (w, h) in [(64u32, 32u32), (9, 7), (13, 5)] {
        let rgb = in_range_rgb(w, h, 0x5000 + u64::from(w * h));
        for target in targets
            .into_iter()
            .filter(|t| t.is_none_or(IspcTarget::supported))
        {
            let encode = |rust_refine| {
                let options = Bc6hProbeOptions {
                    target,
                    capture_base: true,
                    rust_refine,
                    ..Default::default()
                };
                stored_max(&rgb, w, h, options, &ctx).unwrap()
            };
            let (kernel, rust) = (encode(false), encode(true));
            let what = format!("{w}x{h} {target:?}");
            assert_eq!(kernel.route, Bc6hRoute::MaxValue, "{what}");
            assert_eq!(kernel.base, rust.base, "{what}: the two sides' bases");
            assert_ne!(
                Some(&rust.payload),
                rust.base.as_ref(),
                "{what}: the Rust refine moved no block"
            );
            assert!(
                kernel.payload == rust.payload,
                "{what}: block {:?} differs from the Rust refine",
                first_block_diff(&kernel.payload, &rust.payload)
            );
        }
    }
}

/// Task 5: the raw path (no stored values, so the halves are the source) refines in the kernel, malformed halves
/// repaired first, as `raw_max_bc6h_matches_explicitly_canonical_rgb` does.
#[test]
fn raw_max_value_refines_in_the_kernel() {
    let p = bc6h_profile(Subtype::Diffuse, Effort::Max);
    let (w, h) = (9u32, 7u32);
    let mut canonical: Vec<[u16; 4]> = in_range_rgb(w, h, 0x7A11)
        .iter()
        .map(|c| {
            let [r, g, b] = c.map(|v| half::f16::from_f32(v).to_bits());
            [r, g, b, 0x3C00]
        })
        .collect();
    let mut raw = canonical.clone();
    // Hand values: halves the repair maps to 0, spread over blocks and channels.
    for (i, bad) in [0x8000u16, 0xBC00, 0xFC00, 0x7E00, 0xFE01]
        .into_iter()
        .enumerate()
    {
        let t = 13 * i + 2;
        raw[t][i % 3] = bad;
        canonical[t][i % 3] = 0;
    }
    assert_eq!(bc6h_level_for(&p, &raw), Bc6hRoute::MaxValue);
    let (pw, ph) = (12u32, 8u32);
    let padded: Vec<[u16; 4]> = (0..ph)
        .flat_map(|y| (0..pw).map(move |x| (x, y)))
        .map(|(x, y)| canonical[(y.min(h - 1) * w + x.min(w - 1)) as usize])
        .collect();
    let mut want = vec![0u8; (pw / 4 * (ph / 4) * 16) as usize];
    encoders_sys::bc6h_compress_rows(
        &padded,
        pw,
        ph,
        &mut want,
        encoders_sys::Bc6hLevel::MaxValue,
    );
    let base = want.clone();
    refine_test_payload(&padded, pw, &mut want, Bc6hRoute::MaxValue, 0.0);
    assert_ne!(want, base, "the Rust refine moved no block");
    let got = encode(&EncoderInput::Hdr(raw), w, h, &p);
    assert!(
        got == want,
        "block {:?} differs from the Rust refine of the canonical halves",
        first_block_diff(&got, &want)
    );
}

/// Task 5 (BI-C3): a block off the value grid (Wide) is left by the kernel and refined by `rrefine` after it, beside
/// Grid blocks in the same band. The test searches generated near-black blocks for one whose Rust refine moves its
/// base.
#[test]
fn a_wide_block_is_refined_by_rust_beside_grid_blocks() {
    use rrefine::bc6h::ValueAccumulator::{Grid, Wide};
    use rrefine::bc6h::{refine_value_block, value_grid_source};
    let (w, h) = (16u32, 4u32);
    let ramp = in_range_rgb(w, h, 0x31DE);
    let ctx = EncodeCtx::default();
    let options = Bc6hProbeOptions {
        observe_blocks: true,
        capture_base: true,
        ..Default::default()
    };
    let (out, base, rust) = (0..64u64)
        .find_map(|seed| {
            let mut rng = gen::Rng(0xDA2C_0000 + seed);
            let mut rgb = ramp.clone();
            for t in 0..16 {
                // Green below 2^-9 / 255: scaled by 255 it falls between the value grid's 2^-32 steps.
                rgb[(t / 4) * w as usize + 4 + t % 4][1] = (1 + rng.below(64)) as f32 * 1.0e-7;
            }
            let block: [[f32; 3]; 16] =
                std::array::from_fn(|t| rgb[(t / 4) * w as usize + 4 + t % 4]);
            assert!(
                value_grid_source(&block).is_none(),
                "seed {seed}: block 1 is on the grid"
            );
            let out = stored_max(&rgb, w, h, options, &ctx).unwrap();
            let base: [u8; 16] = out.base.as_ref().unwrap()[16..32].try_into().unwrap();
            let rust = refine_value_block(&block, &base);
            (rust != base).then_some((out, base, rust))
        })
        .expect("no generated near-black block whose Rust refine moves its base");
    assert_eq!(
        out.blocks.unwrap(),
        [Grid, Wide, Grid, Grid].map(|a| Some(Bc6hBlockObservation::Value(a)))
    );
    assert_ne!(out.payload[16..32], base, "block 1 kept its base");
    assert_eq!(out.payload[16..32], rust, "block 1 is not Rust's refine");
}

/// Task 5: a cancel raised after a band's refine fails the mip, whether later bands are still to start (after the first
/// of three) or all have run (after the third: only the end-of-mip check sees it); a hook that never fires changes
/// nothing.
#[test]
fn a_cancel_after_the_first_band_returns_cancelled() {
    use std::sync::atomic::Ordering;
    let (w, h) = (16u32, 12u32);
    let rgb = in_range_rgb(w, h, 0xCA2C);
    let run = |cancel_at| {
        let flag = Arc::new(AtomicBool::new(false));
        let ctx = EncodeCtx {
            cancel: Some(flag.clone()),
            ..Default::default()
        };
        let options = Bc6hProbeOptions {
            cancel_at,
            ..Default::default()
        };
        let out = stored_max(&rgb, w, h, options, &ctx).map(|o| o.payload);
        (out, flag.load(Ordering::Relaxed))
    };
    let (plain, set) = run(None);
    assert!(!set);
    let plain = plain.unwrap();
    for n in [1, 3] {
        let (out, set) = run(Some(Bc6hCancelAt::AfterBands(n)));
        assert!(set, "AfterBands({n}) did not set the flag");
        assert_eq!(out, Err(Cancelled), "AfterBands({n})");
    }
    let (out, set) = run(Some(Bc6hCancelAt::AfterBands(4)));
    assert!(!set, "AfterBands(4) fired on a mip of three bands");
    assert_eq!(out, Ok(plain));
}

/// One MaxValue (`hdr` false, in-range sRGB) or MaxPeak (`hdr` true, linear) mip whose within-block noise shrinks
/// eightfold from each band of four rows to the next, so its bands' block errors differ widely: band 0's re-pick flags
/// differ from the later bands', and a skip threshold taken per band re-picks other blocks than the mip's own.
fn banded_rgb(w: u32, h: u32, hdr: bool) -> Vec<[f32; 3]> {
    let mut rng = gen::Rng(0xBA2D + u64::from(hdr));
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let t = (x + y) as f32 / (w + h) as f32;
            let amp = 16u32 << (3 * (h.div_ceil(4) - 1 - y / 4));
            [0.0f32, 0.3, 0.6].map(|phase| {
                let noise = rng.below(u64::from(amp)) as f32;
                if hdr {
                    ((t + phase).fract() * 6.0 + 0.02) * (1.0 + noise / 8192.0)
                } else {
                    ((t + phase).fract() * 40000.0 + 8000.0 + noise).floor() / 65535.0
                }
            })
        })
        .collect()
}

/// Plan 3.4-bc6h-ispc-refine Task 13: with the `repick` hook the kernel re-picks a mip as `rrefine`'s re-pick reference
/// does (`rust_refine`), on both routes, at a whole size and a padded one, on the CPU's path and on forced SSE2 and
/// AVX2; on each, the reference's re-pick moves blocks that the plain Max refine leaves.
#[test]
fn kernel_repick_equals_the_rust_repick() {
    use encoders_sys::Bc6hRefineItems::{Max, MaxRepick};
    use encoders_sys::IspcTarget;
    use engine::ops::Domain;
    let ctx = EncodeCtx::default();
    let targets = [None, Some(IspcTarget::Sse2), Some(IspcTarget::Avx2)];
    for (w, h) in [(64u32, 32u32), (9, 7)] {
        let seed = u64::from(w * h);
        let cases = [
            (
                Domain::HdrSrgb,
                Bc6hRoute::MaxValue,
                in_range_rgb(w, h, 0x1300 + seed),
            ),
            (
                Domain::Hdr,
                Bc6hRoute::MaxPeak,
                hdr_rgb(w, h, 0x1350 + seed, Some(64.0)),
            ),
        ];
        for (domain, route, rgb) in &cases {
            for target in targets
                .into_iter()
                .filter(|t| t.is_none_or(IspcTarget::supported))
            {
                let encode = |rust_refine, items| {
                    let options = Bc6hProbeOptions {
                        target,
                        capture_base: true,
                        observe_blocks: true,
                        rust_refine,
                        items: Some(items),
                        ..Default::default()
                    };
                    stored_max_in(*domain, rgb, w, h, options, &ctx).unwrap()
                };
                let what = format!("{route:?} {w}x{h} {target:?}");
                let (rust, max) = (encode(true, MaxRepick), encode(true, Max));
                assert_eq!(rust.route, *route, "{what}");
                assert_eq!(rust.base, max.base, "{what}: the bases");
                assert_ne!(rust.payload, max.payload, "{what}: no block re-picked");
                let kernel = encode(false, MaxRepick);
                assert_eq!(kernel.route, *route, "{what}");
                assert_eq!(kernel.base, rust.base, "{what}: the two sides' bases");
                assert_eq!(kernel.blocks, rust.blocks, "{what}: observations");
                assert!(
                    kernel.payload == rust.payload,
                    "{what}: block {:?} differs from the Rust re-pick",
                    first_block_diff(&kernel.payload, &rust.payload)
                );
            }
        }
    }
}

/// Task 13: the kernel re-picks exactly the blocks whose `natural` on the encode's own base is not below half the mean
/// over the whole mip's blocks in raster order, under one worker and several. Every block equals `rrefine`'s search of
/// its base with or without the re-pick as that skip says. The fixture checks that band 0's flags reused for every band,
/// or a threshold taken per band, would each change a block that moves when re-picked.
#[test]
fn the_skip_mean_is_raster_order_and_worker_independent() {
    use engine::ops::Domain;
    use rrefine::bc6h::oracle::{
        refine_hdr_block_items, refine_value_block_items, ITEM_JOINT, ITEM_NEIGH, ITEM_REPICK,
    };
    use rrefine::bc6h::{hdr_natural, mip_peak, skip_threshold, skips_repick, value_natural};
    let (w, h) = (32u32, 16u32);
    let bw = (w / 4) as usize;
    for hdr in [false, true] {
        let rgb = banded_rgb(w, h, hdr);
        let domain = if hdr { Domain::Hdr } else { Domain::HdrSrgb };
        let options = Bc6hProbeOptions {
            items: Some(encoders_sys::Bc6hRefineItems::MaxRepick),
            capture_base: true,
            ..Default::default()
        };
        let encode = |workers: usize| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(workers)
                .build()
                .unwrap()
                .install(|| stored_max_in(domain, &rgb, w, h, options, &EncodeCtx::default()))
                .unwrap()
        };
        let out = encode(1);
        let want_route = if hdr {
            Bc6hRoute::MaxPeak
        } else {
            Bc6hRoute::MaxValue
        };
        assert_eq!(out.route, want_route);
        let base = out.base.as_deref().expect("the base is captured");
        // Whole blocks and in-range values: the halves are the stored values' own, with no padding.
        let halves: Vec<[u16; 4]> = rgb
            .iter()
            .map(|c| {
                let [r, g, b] = c.map(|v| half::f16::from_f32(v).to_bits());
                [r, g, b, 0x3C00]
            })
            .collect();
        let texel = |i: usize, t: usize| (4 * (i / bw) + t / 4) * w as usize + 4 * (i % bw) + t % 4;
        let stored = |i: usize| -> [[f32; 3]; 16] { std::array::from_fn(|t| rgb[texel(i, t)]) };
        let src = |i: usize| -> [[u16; 3]; 16] {
            std::array::from_fn(|t| {
                let [r, g, b, _] = halves[texel(i, t)];
                [r, g, b]
            })
        };
        let base_of = |i: usize| -> [u8; 16] { base[16 * i..16 * i + 16].try_into().unwrap() };
        let blocks = base.len() / 16;
        let naturals: Vec<Option<f64>> = (0..blocks)
            .map(|i| {
                if hdr {
                    hdr_natural(&src(i), &base_of(i))
                } else {
                    value_natural(&stored(i), &base_of(i))
                }
            })
            .collect();
        let threshold = skip_threshold(naturals.iter().copied());
        let peak = mip_peak(&halves, w as usize, || false).unwrap();
        let refine = |i: usize, repick: bool| {
            let pick = if repick { ITEM_REPICK } else { 0 };
            if hdr {
                refine_hdr_block_items(&src(i), &base_of(i), peak, ITEM_NEIGH | ITEM_JOINT | pick)
            } else {
                refine_value_block_items(&stored(i), &base_of(i), ITEM_JOINT | pick)
            }
        };
        let skip: Vec<bool> = naturals
            .iter()
            .map(|&n| skips_repick(n, threshold))
            .collect();
        for (i, &skip) in skip.iter().enumerate() {
            assert_eq!(
                out.payload[16 * i..16 * i + 16],
                refine(i, !skip),
                "{want_route:?} block {i}"
            );
        }
        let moves = |i: usize| refine(i, true) != refine(i, false);
        assert!(
            (bw..blocks).any(|i| skip[i] != skip[i % bw] && moves(i)),
            "{want_route:?}: band 0's flags reused would move no block"
        );
        let band_skip = |i: usize| {
            let band = &naturals[i / bw * bw..(i / bw + 1) * bw];
            skips_repick(naturals[i], skip_threshold(band.iter().copied()))
        };
        assert!(
            (0..blocks).any(|i| band_skip(i) != skip[i] && moves(i)),
            "{want_route:?}: a per-band threshold would move no block"
        );
        for workers in [2, 3, 8] {
            assert!(
                encode(workers).payload == out.payload,
                "{want_route:?}: {workers} workers"
            );
        }
    }
}

/// Task 13: a cancel raised once the base pass of a re-picking mip has finished fails the mip, on both routes and both
/// refines, as one raised after its first refined band does; a mip that does not re-pick has no base pass, so there the
/// hook never fires and the encode is unchanged.
#[test]
fn a_cancel_between_passes_returns_cancelled() {
    use encoders_sys::Bc6hRefineItems::{Max, MaxRepick};
    use engine::ops::Domain;
    use std::sync::atomic::Ordering;
    let (w, h) = (16u32, 12u32);
    for (domain, rgb) in [
        (Domain::HdrSrgb, in_range_rgb(w, h, 0xCA2E)),
        (Domain::Hdr, hdr_rgb(w, h, 0xCA2F, Some(64.0))),
    ] {
        for rust_refine in [true, false] {
            let run = |repick, cancel_at| {
                let flag = Arc::new(AtomicBool::new(false));
                let ctx = EncodeCtx {
                    cancel: Some(flag.clone()),
                    ..Default::default()
                };
                let options = Bc6hProbeOptions {
                    items: Some(if repick { MaxRepick } else { Max }),
                    rust_refine,
                    cancel_at,
                    ..Default::default()
                };
                let out = stored_max_in(domain, &rgb, w, h, options, &ctx).map(|o| o.payload);
                (out, flag.load(Ordering::Relaxed))
            };
            let what = format!("{domain:?} rust_refine {rust_refine}");
            let (plain, set) = run(true, None);
            assert!(!set, "{what}");
            assert!(plain.is_ok(), "{what}");
            for at in [Bc6hCancelAt::AfterBasePass, Bc6hCancelAt::AfterBands(1)] {
                let (out, set) = run(true, Some(at));
                assert!(set, "{what}: {at:?} did not set the flag");
                assert_eq!(out, Err(Cancelled), "{what}: {at:?}");
            }
            let (max, _) = run(false, None);
            let (out, set) = run(false, Some(Bc6hCancelAt::AfterBasePass));
            assert!(
                !set,
                "{what}: AfterBasePass fired on a mip without the re-pick"
            );
            assert_eq!(out, max, "{what}");
        }
    }
}

#[test]
fn raw_max_bc6h_matches_explicitly_canonical_rgb() {
    let mut p = profile(Subtype::Diffuse);
    p.format = Format::Bc6hUf16;
    p.encoder.effort = Effort::Max;

    let mixed = [[0x7e00, 0x0001, 0x7bff, 0xffff]];
    assert_eq!(
        canonical_bc6h_halves_for_test(&mixed).as_ref(),
        &[[0x0000, 0x0001, 0x7bff, 0xffff]],
        "repair must preserve the valid neighbors and alpha"
    );

    for (raw, canonical) in [
        (0x8000, 0),
        (0xbc00, 0),
        (0xfc00, 0),
        (0x7e00, 0),
        (0xfe01, 0),
        (0x7c00, 0x7bff),
        (0x0001, 0x0001),
        (0x7bff, 0x7bff),
    ] {
        let input = |x| vec![[x, 0x3800, 0x3c00, 0xffff]; 16];
        let want = input(canonical);
        let got = input(raw);
        assert_eq!(
            bc6h_level_for(&p, &got),
            bc6h_level_for(&p, &want),
            "half {raw:#06x}: route"
        );
        assert_eq!(
            encode_level(&EncoderInput::Hdr(got), 4, 4, &p, &EncodeCtx::default()).unwrap(),
            encode_level(&EncoderInput::Hdr(want), 4, 4, &p, &EncodeCtx::default()).unwrap(),
            "half {raw:#06x}: payload"
        );
    }
}
