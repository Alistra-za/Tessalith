use engine::config::*;
use engine::dds::*;
use engine::decode::*;
use engine::encode::{encode_level, EncodeCtx};
use engine::presets::PresetRegistry;
use engine::quantize::EncoderInput;

#[path = "../../bcenc/tests/support/pins.rs"]
mod pins;

use pins::{expect, Pins, Streams};

/// Bytes of one decoded BC1 block: 16 RGBA8 texels.
const DECODED_BLOCK_BYTES: u64 = 64;

fn bc1_block(c0: u16, c1: u16, sel: [u8; 4]) -> [u8; 8] {
    let (a, b) = (c0.to_le_bytes(), c1.to_le_bytes());
    [a[0], a[1], b[0], b[1], sel[0], sel[1], sel[2], sel[3]]
}

/// The texcore NVIDIA decode equals rgbcx's (`unpack_bc1` in `bc1_approx_mode` NVIDIA), through the pins: the run
/// that wrote them also asserted each block equal to the vendored C++, which left the build after commit e2423519.
#[test]
fn rust_bc1_nvidia_equals_rgbcx_on_structured_blocks() {
    let mut pins = Streams::open(
        &pins::test_dir("dds_read"),
        "rust_bc1_nvidia_equals_rgbcx_on_structured_blocks",
    );
    let mut same = |key: &str, blk: [u8; 8]| {
        let d = engine::decode::bc1_block_nvidia(&blk);
        pins.feed(key, d.as_flattened(), 1);
    };
    // Equal endpoints: the mode test is a strict c0 > c1.
    for c in 0..=u16::MAX {
        same("case=equal_endpoints", bc1_block(c, c, [0xE4; 4]));
    }
    // Every endpoint pair of one channel, the other two at each corner, so both modes occur.
    let others = [(0u16, 0u16), (31, 0), (0, 31), (31, 31), (13, 13)];
    for (r0, r1) in (0..32u16).flat_map(|a| (0..32u16).map(move |b| (a, b))) {
        for (o0, o1) in others {
            same(
                "case=pairs:channel=r",
                bc1_block(r0 << 11 | o0 << 6 | o0, r1 << 11 | o1 << 6 | o1, [0xE4; 4]),
            );
            same(
                "case=pairs:channel=b",
                bc1_block(o0 << 11 | o0 << 6 | r0, o1 << 11 | o1 << 6 | r1, [0xE4; 4]),
            );
        }
    }
    for (g0, g1) in (0..64u16).flat_map(|a| (0..64u16).map(move |b| (a, b))) {
        for (o0, o1) in others {
            same(
                "case=pairs:channel=g",
                bc1_block(o0 << 11 | g0 << 5 | o0, o1 << 11 | g1 << 5 | o1, [0xE4; 4]),
            );
        }
    }
    // One million blocks of eight random bytes (xorshift64, seed 0x9E3779B97F4A7C15).
    let mut s = 0x9E37_79B9_7F4A_7C15u64;
    for _ in 0..1_000_000 {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        same("case=random", s.to_le_bytes());
    }
    let n_others = others.len() as u64;
    pins.finish(&[
        expect("case=equal_endpoints", 1 << 16, DECODED_BLOCK_BYTES),
        expect(
            "case=pairs:channel=r",
            32 * 32 * n_others,
            DECODED_BLOCK_BYTES,
        ),
        expect(
            "case=pairs:channel=b",
            32 * 32 * n_others,
            DECODED_BLOCK_BYTES,
        ),
        expect(
            "case=pairs:channel=g",
            64 * 64 * n_others,
            DECODED_BLOCK_BYTES,
        ),
        expect("case=random", 1_000_000, DECODED_BLOCK_BYTES),
    ]);
}

/// Endpoint `c0` values per pinned range of [`rust_bc1_nvidia_equals_rgbcx_on_all_endpoint_pairs`]: 256 ranges of
/// 256 `c0` rows, each row every `c1`.
const C0_ROWS_PER_RANGE: u32 = 256;

/// The pin key of the range holding `c0` rows `first..first + C0_ROWS_PER_RANGE`.
fn c0_range_key(first: u32) -> String {
    format!("c0={first:04x}..{:04x}", first + C0_ROWS_PER_RANGE - 1)
}

/// Every endpoint pair (2^32 blocks). Run once per change to the decoder:
/// `cargo test --offline --release -p engine -p sdc --test dds_read -- --ignored --exact rust_bc1_nvidia_equals_rgbcx_on_all_endpoint_pairs`
/// Each worker owns one fixed range of `c0` rows and hashes it in `c0`, then `c1`, order (D2).
#[test]
#[ignore = "2^32 blocks; run by hand"]
fn rust_bc1_nvidia_equals_rgbcx_on_all_endpoint_pairs() {
    use rayon::prelude::*;
    let mut pins = Pins::open(
        &pins::test_dir("dds_read"),
        "rust_bc1_nvidia_equals_rgbcx_on_all_endpoint_pairs",
    );
    let firsts: Vec<u32> = (0..1u32 << 16)
        .step_by(C0_ROWS_PER_RANGE as usize)
        .collect();
    let ranges: Vec<_> = firsts
        .par_iter()
        .map(|&first| {
            let key = c0_range_key(first);
            let mut h = pins.range(&key);
            for c0 in first..first + C0_ROWS_PER_RANGE {
                for c1 in 0..=u16::MAX {
                    let blk = bc1_block(c0 as u16, c1, [0xE4; 4]);
                    let d = engine::decode::bc1_block_nvidia(&blk);
                    h.update(d.as_flattened(), 1);
                }
            }
            (key, h)
        })
        .collect();
    for (key, h) in ranges {
        pins.finish_range(&key, h);
    }
    let want: Vec<_> = firsts
        .iter()
        .map(|&first| {
            expect(
                c0_range_key(first),
                u64::from(C0_ROWS_PER_RANGE) << 16,
                DECODED_BLOCK_BYTES,
            )
        })
        .collect();
    pins.finish(&want);
}

/// Prints ns per block for the NVIDIA decode over 4,000,000 random blocks (same xorshift64 stream as above).
#[test]
#[ignore = "timing; run by hand with --release and --nocapture"]
fn bc1_nvidia_decode_timing() {
    use std::hint::black_box;
    use std::time::Instant;
    const N: usize = 4_000_000;
    let mut s = 0x9E37_79B9_7F4A_7C15u64;
    let blocks: Vec<[u8; 8]> = (0..N)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s.to_le_bytes()
        })
        .collect();
    let t = Instant::now();
    let mut sum = 0u64;
    for b in &blocks {
        sum += u64::from(engine::decode::bc1_block_nvidia(black_box(b))[5][1]);
    }
    let rust = t.elapsed().as_nanos() as f64 / N as f64;
    black_box(sum);
    println!("rust {rust:.2} ns/block");
}

fn put(b: &mut [u8], off: usize, v: u32) {
    b[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

/// xorshift64 bytes.
fn noise(seed: u64, n: usize) -> Vec<u8> {
    let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 24) as u8
        })
        .collect()
}

/// Smooth RGBA image: the same function of normalised position at every level size, so a mip chain of it
/// stays consistent and block codecs reproduce it closely.
fn smooth(w: u32, h: u32) -> Vec<[u8; 4]> {
    let mut v = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
            // Collinear in RGB, so even a single 4-colour block spans the image closely.
            let t = (fx + fy) / 2.0;
            v.push([
                (60.0 + 100.0 * t) as u8,
                (50.0 + 110.0 * t) as u8,
                (70.0 + 60.0 * t) as u8,
                255,
            ]);
        }
    }
    v
}

fn smooth_hdr(w: u32, h: u32) -> Vec<[u16; 4]> {
    smooth(w, h)
        .iter()
        .map(|p| {
            let f = |c: u8| half::f16::from_f32(0.05 + c as f32 / 255.0 * 3.0).to_bits();
            [f(p[0]), f(p[1]), f(p[2]), 0x3C00]
        })
        .collect()
}

fn chain_dims(w: u32, h: u32) -> Vec<(u32, u32)> {
    let mut v = vec![(w, h)];
    let (mut w, mut h) = (w, h);
    while w > 1 || h > 1 {
        w = (w / 2).max(1);
        h = (h / 2).max(1);
        v.push((w, h));
    }
    v
}

fn profile(st: Subtype, format: Format) -> Profile {
    let mut p = PresetRegistry::builtin()
        .unwrap()
        .profile("cs-quality", Target::Cs, st)
        .unwrap();
    p.format = format;
    p
}

/// Hand-built file: `pf` is (flags, fourcc, bits, [r, g, b, a masks]).
fn raw_file(
    (w, h, mips): (u32, u32, u32),
    pf: (u32, [u8; 4], u32, [u32; 4]),
    caps2: u32,
    dx10: Option<[u32; 5]>,
    data: &[u8],
) -> Vec<u8> {
    let mut b = vec![0u8; 128];
    b[..4].copy_from_slice(b"DDS ");
    put(&mut b, 4, 124);
    put(
        &mut b,
        8,
        DDSD_CAPS | DDSD_HEIGHT | DDSD_WIDTH | DDSD_PIXELFORMAT,
    );
    put(&mut b, 12, h);
    put(&mut b, 16, w);
    put(&mut b, 28, mips);
    put(&mut b, 76, 32);
    put(&mut b, 80, pf.0);
    b[84..88].copy_from_slice(&pf.1);
    put(&mut b, 88, pf.2);
    for (i, m) in pf.3.iter().enumerate() {
        put(&mut b, 92 + i * 4, *m);
    }
    put(&mut b, 108, DDSCAPS_TEXTURE);
    put(&mut b, 112, caps2);
    if let Some(d) = dx10 {
        for v in d {
            b.extend_from_slice(&v.to_le_bytes());
        }
    }
    b.extend_from_slice(data);
    b
}

const RGB_FLAGS: u32 = 0x41;

#[test]
fn round_trips_writer_output_and_passes_header_check() {
    for (f, srgb, h) in [
        (Format::Bc7, true, HeaderForm::Auto),
        (Format::Bc1, false, HeaderForm::Auto),
        (Format::Bc4, false, HeaderForm::Legacy),
        (Format::Bc6hUf16, false, HeaderForm::Auto),
    ] {
        let desc = DdsDesc {
            width: 16,
            height: 8,
            format: f,
            srgb,
            header: resolve_header(f, srgb, h),
        };
        let levels: Vec<Vec<u8>> = [(16, 8), (8, 4), (4, 2), (2, 1), (1, 1)]
            .iter()
            .map(|&(w, h)| vec![0u8; level_size(f, w, h)])
            .collect();
        let file = read_dds(&dds_bytes(&desc, &levels).unwrap()).unwrap();
        assert_eq!(
            (file.width, file.height, file.mip_count, file.levels.len()),
            (16, 8, 5, 5)
        );
        assert_eq!(file.format.as_format(), Some((f, srgb)));
        assert!(
            check_header(&file).is_empty(),
            "{f:?}: {:?}",
            check_header(&file)
        );
    }
}

/// Decode `data` straight with the underlying block decoder, independent of `decode_level`.
fn reference_decode(fmt: DdsPixelFormat, w: u32, h: u32, data: &[u8]) -> Vec<[f32; 4]> {
    let (bw, bh) = (w.div_ceil(4) as usize, h.div_ceil(4) as usize);
    let bs = fmt.block_bytes().unwrap();
    let mut out = vec![[0f32; 4]; (w * h) as usize];
    for by in 0..bh {
        for bx in 0..bw {
            let blk = &data[(by * bw + bx) * bs..][..bs];
            let mut px = [[0f32; 4]; 16];
            match fmt {
                // The block decoder alone, which `rust_bc1_nvidia_equals_rgbcx_*` pin to rgbcx's NVIDIA decode.
                DdsPixelFormat::Bc1 { .. } => {
                    let d = engine::decode::bc1_block_nvidia(blk.try_into().unwrap());
                    for (o, p) in px.iter_mut().zip(d) {
                        *o = p.map(f32::from);
                    }
                }
                DdsPixelFormat::Bc3 { .. } | DdsPixelFormat::Bc7 { .. } => {
                    let mut d = [0u8; 64];
                    if matches!(fmt, DdsPixelFormat::Bc3 { .. }) {
                        bcdec_rs::bc3(blk, &mut d, 16);
                    } else {
                        bcdec_rs::bc7(blk, &mut d, 16);
                    }
                    for (o, p) in px.iter_mut().zip(d.chunks(4)) {
                        *o = [p[0], p[1], p[2], p[3]].map(f32::from);
                    }
                }
                DdsPixelFormat::Bc4 => {
                    let mut d = [0u8; 16];
                    bcdec_rs::bc4(blk, &mut d, 4, false);
                    for (o, p) in px.iter_mut().zip(d) {
                        *o = [p, p, p, 255].map(f32::from);
                    }
                }
                DdsPixelFormat::Bc5 => {
                    let mut d = [0u8; 32];
                    bcdec_rs::bc5(blk, &mut d, 8, false);
                    for (o, p) in px.iter_mut().zip(d.chunks(2)) {
                        *o = [p[0], p[1], 0, 255].map(f32::from);
                    }
                }
                DdsPixelFormat::Bc6hUf16 => {
                    let mut d = [0f32; 48];
                    bcdec_rs::bc6h_float(blk, &mut d, 12, false);
                    for (o, p) in px.iter_mut().zip(d.chunks(3)) {
                        *o = [p[0], p[1], p[2], 1.0];
                    }
                }
                _ => unreachable!(),
            }
            for y in 0..4 {
                for x in 0..4 {
                    let (gx, gy) = (bx * 4 + x, by * 4 + y);
                    if gx < w as usize && gy < h as usize {
                        out[gy * w as usize + gx] = px[y * 4 + x];
                    }
                }
            }
        }
    }
    out
}

/// Encode a smooth image at every mip level, write with every header form that applies, read it back, and check
/// the block bytes survive unchanged, `decode_level` matches an independent decode of the same blocks exactly,
/// and the decoded pixels are close to the encoder input.
#[test]
fn encode_write_read_decode_round_trip_every_format_and_header_form() {
    use DdsPixelFormat as P;
    // (format, srgb, header form, subtype, expected pixel format, max abs error vs input on R, G, B)
    let cases = [
        (
            Format::Bc1,
            false,
            HeaderForm::Auto,
            Subtype::Diffuse,
            P::Bc1 { srgb: false },
            24.0,
        ),
        (
            Format::Bc1,
            false,
            HeaderForm::Dx10,
            Subtype::Diffuse,
            P::Bc1 { srgb: false },
            24.0,
        ),
        (
            Format::Bc1,
            true,
            HeaderForm::Auto,
            Subtype::Diffuse,
            P::Bc1 { srgb: true },
            24.0,
        ),
        (
            Format::Bc3,
            false,
            HeaderForm::Auto,
            Subtype::Diffuse,
            P::Bc3 { srgb: false },
            24.0,
        ),
        (
            Format::Bc3,
            false,
            HeaderForm::Dx10,
            Subtype::Diffuse,
            P::Bc3 { srgb: false },
            24.0,
        ),
        (
            Format::Bc3,
            true,
            HeaderForm::Auto,
            Subtype::Diffuse,
            P::Bc3 { srgb: true },
            24.0,
        ),
        (
            Format::Bc4,
            false,
            HeaderForm::Legacy,
            Subtype::Envmask,
            P::Bc4,
            8.0,
        ),
        (
            Format::Bc4,
            false,
            HeaderForm::Auto,
            Subtype::Envmask,
            P::Bc4,
            8.0,
        ),
        (
            Format::Bc5,
            false,
            HeaderForm::Legacy,
            Subtype::Flow,
            P::Bc5,
            8.0,
        ),
        (
            Format::Bc5,
            false,
            HeaderForm::Auto,
            Subtype::Flow,
            P::Bc5,
            8.0,
        ),
        (
            Format::Bc7,
            false,
            HeaderForm::Auto,
            Subtype::Diffuse,
            P::Bc7 { srgb: false },
            6.0,
        ),
        (
            Format::Bc7,
            true,
            HeaderForm::Auto,
            Subtype::Diffuse,
            P::Bc7 { srgb: true },
            6.0,
        ),
    ];
    let (w, h) = (24u32, 12u32);
    // The BC1 levels' decoded pixels, pinned (written while `reference_decode` compared them with rgbcx): one key per
    // header form, sRGB setting and mip.
    let mut pins = Pins::open(
        &pins::test_dir("dds_read"),
        "encode_write_read_decode_round_trip_every_format_and_header_form",
    );
    let bc1_key = |srgb: bool, form: HeaderForm, level: usize| {
        format!("format=bc1:header={form:?}:srgb={srgb}:level={level}")
    };
    let mut want_pins = vec![];
    for (format, srgb, form, ..) in cases {
        if format == Format::Bc1 {
            for (level, &(lw, lh)) in chain_dims(w, h).iter().enumerate() {
                want_pins.push(pins::Expect {
                    key: bc1_key(srgb, form, level),
                    blocks: u64::from(lw.div_ceil(4) * lh.div_ceil(4)),
                    bytes: u64::from(lw * lh * 4),
                });
            }
        }
    }
    for (format, srgb, form, st, want_fmt, tol) in cases {
        let p = profile(st, format);
        let dims = chain_dims(w, h);
        let mut inputs = vec![];
        let mut levels = vec![];
        for &(lw, lh) in &dims {
            let px = smooth(lw, lh);
            levels.push(
                encode_level(
                    &EncoderInput::Ldr(px.clone()),
                    lw,
                    lh,
                    &p,
                    &EncodeCtx::default(),
                )
                .ok()
                .unwrap(),
            );
            inputs.push(px);
        }
        let header = resolve_header(format, srgb, form);
        let desc = DdsDesc {
            width: w,
            height: h,
            format,
            srgb,
            header,
        };
        let bytes = dds_bytes(&desc, &levels).unwrap();
        let file = read_dds(&bytes).unwrap_or_else(|e| panic!("{format:?} {form:?}: {e}"));
        let tag = format!("{format:?} srgb={srgb} {form:?}");
        assert_eq!(file.format, want_fmt, "{tag}");
        assert_eq!(
            file.header_kind,
            if header == ResolvedHeader::Dx10 {
                HeaderKind::Dx10
            } else {
                HeaderKind::Legacy
            },
            "{tag}"
        );
        assert_eq!(file.levels.len(), dims.len(), "{tag}");
        assert!(
            check_header(&file).is_empty(),
            "{tag}: {:?}",
            check_header(&file)
        );
        for (i, ((lw, lh, range), blocks)) in file.levels.iter().zip(&levels).enumerate() {
            assert_eq!((*lw, *lh), dims[i], "{tag} level {i}");
            let got = &file.data[range.clone()];
            assert_eq!(got, &blocks[..], "{tag} level {i}: block bytes differ");
            let Decoded::Ldr(px) = decode_level(file.format, *lw, *lh, got).unwrap() else {
                panic!("{tag}: expected LDR")
            };
            let reference = reference_decode(file.format, *lw, *lh, got);
            assert_eq!(px.len(), reference.len());
            let mut worst = 0f32;
            for ((d, r), src) in px.iter().zip(&reference).zip(&inputs[i]) {
                // Exact against the independent decode of the same blocks.
                assert_eq!(d.map(f32::from), *r, "{tag} level {i}");
                let chans = match want_fmt {
                    P::Bc4 => 1,
                    P::Bc5 => 2,
                    _ => 3,
                };
                for c in 0..chans {
                    worst = worst.max((f32::from(d[c]) - f32::from(src[c])).abs());
                }
            }
            if format == Format::Bc1 {
                let blocks = u64::from(lw.div_ceil(4) * lh.div_ceil(4));
                pins.check(&bc1_key(srgb, form, i), px.as_flattened(), blocks);
            }
            // Sub-block levels are padded by replication, so the error stays small there too.
            assert!(
                worst <= tol,
                "{tag} level {i} ({lw}x{lh}): max error {worst} > {tol}"
            );
        }
    }
    pins.finish(&want_pins);
}

#[test]
fn bc6h_round_trip_through_dds() {
    let (w, h) = (16u32, 8u32);
    let p = profile(Subtype::PbrEmissive, Format::Bc6hUf16);
    assert_eq!(p.format, Format::Bc6hUf16);
    let dims = chain_dims(w, h);
    let mut inputs = vec![];
    let mut levels = vec![];
    for &(lw, lh) in &dims {
        let px = smooth_hdr(lw, lh);
        levels.push(
            encode_level(
                &EncoderInput::Hdr(px.clone()),
                lw,
                lh,
                &p,
                &EncodeCtx::default(),
            )
            .ok()
            .unwrap(),
        );
        inputs.push(px);
    }
    let desc = DdsDesc {
        width: w,
        height: h,
        format: Format::Bc6hUf16,
        srgb: false,
        header: ResolvedHeader::Dx10,
    };
    let file = read_dds(&dds_bytes(&desc, &levels).unwrap()).unwrap();
    assert_eq!(file.format, DdsPixelFormat::Bc6hUf16);
    assert!(check_header(&file).is_empty());
    for (i, (lw, lh, range)) in file.levels.iter().enumerate() {
        let got = &file.data[range.clone()];
        assert_eq!(got, &levels[i][..]);
        let Decoded::Hdr(px) = decode_level(file.format, *lw, *lh, got).unwrap() else {
            panic!("expected HDR")
        };
        let reference = reference_decode(file.format, *lw, *lh, got);
        for ((d, r), src) in px.iter().zip(&reference).zip(&inputs[i]) {
            assert_eq!([d[0], d[1], d[2], 1.0], *r);
            for c in 0..3 {
                let s = half::f16::from_bits(src[c]).to_f32();
                assert!(
                    (d[c] - s).abs() <= 0.1 * s + 0.05,
                    "level {i}: {} vs {s}",
                    d[c]
                );
            }
        }
    }
}

/// Reads texconv/bench-produced files when `SDC_BENCH_ROOT` points at the bench tree (read-only; skipped
/// otherwise so the suite carries no absolute path).
#[test]
fn reads_bench_outputs_and_rejects_garbage() {
    if let Some(root) = std::env::var_os("SDC_BENCH_ROOT").map(std::path::PathBuf::from) {
        let b = std::fs::read(root.join("out/bc7e_u5/rgb_real/Bricks104.dds")).unwrap();
        let f = read_dds(&b).unwrap();
        assert_eq!(f.format, DdsPixelFormat::Bc7 { srgb: false });
        assert_eq!(f.levels.len() as u32, f.mip_count);
        let Decoded::Ldr(px) =
            decode_level(f.format, f.width, f.height, &f.data[f.levels[0].2.clone()]).unwrap()
        else {
            panic!()
        };
        assert_eq!(px.len(), (f.width * f.height) as usize);
        let b =
            std::fs::read(root.join("out2/bc4_rgbcx/mask_real/Bricks104_Roughness.dds")).unwrap();
        assert_eq!(read_dds(&b).unwrap().format, DdsPixelFormat::Bc4);
    } else {
        eprintln!("SDC_BENCH_ROOT not set: skipping the bench-file reads");
    }
    assert_eq!(read_dds(b"nope").unwrap_err(), DdsError::NotDds);
    assert_eq!(read_dds(b"").unwrap_err(), DdsError::NotDds);
    let mut t = dds_bytes(
        &DdsDesc {
            width: 8,
            height: 8,
            format: Format::Bc7,
            srgb: false,
            header: ResolvedHeader::Dx10,
        },
        &[vec![0; 64]],
    )
    .unwrap();
    t.truncate(160);
    assert_eq!(read_dds(&t).unwrap_err(), DdsError::Truncated);
}

#[test]
fn header_check_catches_violations() {
    let desc = DdsDesc {
        width: 8,
        height: 8,
        format: Format::Bc7,
        srgb: false,
        header: ResolvedHeader::Dx10,
    };
    let good = dds_bytes(&desc, &[vec![0; 64], vec![0; 16], vec![0; 16], vec![0; 16]]).unwrap();
    assert!(check_header(&read_dds(&good).unwrap()).is_empty());

    let mut b = good.clone();
    put(&mut b, 80, DDPF_FOURCC | DDPF_NORMAL); // NVTT -normal style flag
    put(&mut b, 108, DDSCAPS_TEXTURE); // missing COMPLEX|MIPMAP
    let v = check_header(&read_dds(&b).unwrap());
    assert!(v.iter().any(|s| s.contains("DDPF_NORMAL")), "{v:?}");
    assert!(v.iter().any(|s| s.contains("MIPMAP")), "{v:?}");

    let mut b = good.clone();
    put(
        &mut b,
        8,
        DDSD_CAPS | DDSD_HEIGHT | DDSD_WIDTH | DDSD_PIXELFORMAT,
    );
    put(&mut b, 20, 12345);
    put(&mut b, 36, 1); // reserved1[1]
    let v = check_header(&read_dds(&b).unwrap());
    assert!(v.iter().any(|s| s.contains("LINEARSIZE")), "{v:?}");
    assert!(v.iter().any(|s| s.contains("MIPMAPCOUNT")), "{v:?}");
    assert!(v.iter().any(|s| s.contains("linear size")), "{v:?}");
    assert!(v.iter().any(|s| s.contains("reserved")), "{v:?}");

    for off in [116, 120, 124] {
        let mut b = good.clone();
        put(&mut b, off, 1);
        assert!(read_dds(&b).unwrap().reserved_nonzero, "offset {off}");
    }

    let mut b = good.clone();
    put(&mut b, 132, 2); // dimension: 1D
    put(&mut b, 140, 2); // array size
    put(&mut b, 144, 1); // misc2
    let tail = vec![0u8; 112]; // room for the second array slice
    b.extend_from_slice(&tail);
    let v = check_header(&read_dds(&b).unwrap());
    assert!(v.iter().any(|s| s.contains("DX10 header")), "{v:?}");

    // Mip count larger than the chain: kept in the header field, flagged, and the level table stays bounded.
    let mut b = good.clone();
    put(&mut b, 28, 9);
    let f = read_dds(&b).unwrap();
    assert_eq!((f.mip_count, f.levels.len()), (9, 4));
    assert!(check_header(&f).iter().any(|s| s.contains("exceeds")));

    // ATI1 legacy FourCC is readable but flagged.
    let ati = raw_file((4, 4, 1), (0x4, *b"ATI1", 0, [0; 4]), 0, None, &[0; 8]);
    let f = read_dds(&ati).unwrap();
    assert_eq!(f.format, DdsPixelFormat::Bc4);
    assert!(check_header(&f).iter().any(|s| s.contains("ATI1")));
}

#[test]
fn cubemap_flag_is_reported_and_all_faces_required() {
    let mip = [0u8; 8]; // one 4x4 BC1 block
    let faces = 6;
    let data: Vec<u8> = mip.repeat(faces);
    let b = raw_file(
        (4, 4, 1),
        (0x4, *b"DXT1", 0, [0; 4]),
        0x200 | 0xFC00,
        None,
        &data,
    );
    let f = read_dds(&b).unwrap();
    assert!(f.is_cubemap);
    assert_eq!(f.levels, vec![(4, 4, 0..8)]);
    assert!(check_header(&f).iter().any(|s| s.contains("cubemap")));
    // One face short.
    let b = raw_file(
        (4, 4, 1),
        (0x4, *b"DXT1", 0, [0; 4]),
        0x200 | 0xFC00,
        None,
        &data[..40],
    );
    assert_eq!(read_dds(&b).unwrap_err(), DdsError::Truncated);
    // DX10 cubemap through miscFlags, one cube.
    let b = raw_file(
        (4, 4, 1),
        (0x4, *b"DX10", 0, [0; 4]),
        0,
        Some([71, 3, 4, 1, 0]),
        &data,
    );
    assert!(read_dds(&b).unwrap().is_cubemap);
    let b = raw_file(
        (4, 4, 1),
        (0x4, *b"DX10", 0, [0; 4]),
        0,
        Some([71, 3, 4, 1, 0]),
        &data[..40],
    );
    assert_eq!(read_dds(&b).unwrap_err(), DdsError::Truncated);
    // DX10 array of 3 slices needs 3x the data; array size 0 is read as 1.
    let b = raw_file(
        (4, 4, 1),
        (0x4, *b"DX10", 0, [0; 4]),
        0,
        Some([71, 3, 0, 3, 0]),
        &data[..24],
    );
    assert!(read_dds(&b).is_ok());
    let b = raw_file(
        (4, 4, 1),
        (0x4, *b"DX10", 0, [0; 4]),
        0,
        Some([71, 3, 0, 3, 0]),
        &data[..23],
    );
    assert_eq!(read_dds(&b).unwrap_err(), DdsError::Truncated);
    let b = raw_file(
        (4, 4, 1),
        (0x4, *b"DX10", 0, [0; 4]),
        0,
        Some([71, 3, 0, 0, 0]),
        &data[..8],
    );
    assert!(read_dds(&b).is_ok());
}

#[test]
fn bc4_and_bc5_decode_layouts() {
    let block4 = [255u8, 0, 0, 0, 0, 0, 0, 0]; // endpoint0 = 255, all indices 0
    let Decoded::Ldr(p) = decode_level(DdsPixelFormat::Bc4, 4, 4, &block4).unwrap() else {
        panic!()
    };
    assert_eq!(p[0], [255, 255, 255, 255]);
    let mut block5 = [0u8; 16];
    block5[0] = 200;
    block5[8] = 100;
    let Decoded::Ldr(p) = decode_level(DdsPixelFormat::Bc5, 4, 4, &block5).unwrap() else {
        panic!()
    };
    assert_eq!(p[0], [200, 100, 0, 255]);
}

/// `decode_level` decodes BC1 as rgbcx's NVIDIA model does, through the pin (written while the test also compared it
/// with the vendored C++, which left the build after commit e2423519).
#[test]
fn bc1_decodes_through_rgbcx_as_nvidia() {
    let block = [0x1f, 0xf8, 0xe0, 0x07, 0x1b, 0x1b, 0x1b, 0x1b];
    let Decoded::Ldr(px) = decode_level(DdsPixelFormat::Bc1 { srgb: false }, 4, 4, &block).unwrap()
    else {
        panic!()
    };
    let mut pins = Pins::open(
        &pins::test_dir("dds_read"),
        "bc1_decodes_through_rgbcx_as_nvidia",
    );
    let key = "format=bc1:srgb=false:size=4x4";
    pins.check(key, px.as_flattened(), 1);
    assert_eq!(px[0][3], 255);
    pins.finish(&[expect(key, 1, DECODED_BLOCK_BYTES)]);
}

#[test]
fn reads_and_decodes_uncompressed_and_legacy_forms() {
    let rgba = [10u8, 20, 30, 40, 50, 60, 70, 80];
    let m = |r, g, b, a| [r, g, b, a];
    type Case = (DdsPixelFormat, Vec<u8>, [u8; 4], [u8; 4]);
    let cases: Vec<Case> = vec![
        (
            DdsPixelFormat::Rgba8 { srgb: false },
            rgba.to_vec(),
            [10, 20, 30, 40],
            [50, 60, 70, 80],
        ),
        (
            DdsPixelFormat::Bgra8 { srgb: false },
            rgba.to_vec(),
            [30, 20, 10, 40],
            [70, 60, 50, 80],
        ),
        (
            DdsPixelFormat::Bgrx8,
            rgba.to_vec(),
            [30, 20, 10, 255],
            [70, 60, 50, 255],
        ),
        (
            DdsPixelFormat::R8,
            vec![7, 9],
            [7, 7, 7, 255],
            [9, 9, 9, 255],
        ),
        (
            DdsPixelFormat::Rg8,
            vec![1, 2, 3, 4],
            [1, 2, 0, 255],
            [3, 4, 0, 255],
        ),
    ];
    let legacy = [
        (32, m(0xff, 0xff00, 0xff_0000, 0xff00_0000)),
        (32, m(0xff_0000, 0xff00, 0xff, 0xff00_0000)),
        (32, m(0xff_0000, 0xff00, 0xff, 0)),
        (8, m(0xff, 0, 0, 0)),
        (16, m(0xff, 0xff00, 0, 0)),
    ];
    let dxgi = [28, 87, 88, 61, 49];
    for (i, (fmt, data, p0, p1)) in cases.iter().enumerate() {
        let (bits, masks) = legacy[i];
        for file in [
            raw_file((2, 1, 1), (RGB_FLAGS, [0; 4], bits, masks), 0, None, data),
            raw_file(
                (2, 1, 1),
                (0x4, *b"DX10", 0, [0; 4]),
                0,
                Some([dxgi[i], 3, 0, 1, 0]),
                data,
            ),
        ] {
            let f = read_dds(&file).unwrap();
            assert_eq!(f.format, *fmt);
            assert_eq!(f.levels, vec![(2, 1, 0..data.len())]);
            assert_eq!(
                decode_level(f.format, 2, 1, &f.data).unwrap(),
                Decoded::Ldr(vec![*p0, *p1]),
                "{fmt:?}"
            );
        }
    }
    // DX10 sRGB RGBA8 keeps its tag.
    let f = read_dds(&raw_file(
        (2, 1, 1),
        (0x4, *b"DX10", 0, [0; 4]),
        0,
        Some([29, 3, 0, 1, 0]),
        &rgba,
    ))
    .unwrap();
    assert_eq!(f.format, DdsPixelFormat::Rgba8 { srgb: true });
    assert_eq!(f.format.as_format(), None);

    // Half and float RGBA, DX10 and the legacy D3DFMT FourCCs.
    let one = half::f16::from_f32(1.0).to_le_bytes();
    let half_px: Vec<u8> = [one, [0, 0], one, one].concat();
    for file in [
        raw_file(
            (1, 1, 1),
            (0x4, *b"DX10", 0, [0; 4]),
            0,
            Some([10, 3, 0, 1, 0]),
            &half_px,
        ),
        raw_file(
            (1, 1, 1),
            (0x4, [113, 0, 0, 0], 0, [0; 4]),
            0,
            None,
            &half_px,
        ),
    ] {
        let f = read_dds(&file).unwrap();
        assert_eq!(f.format, DdsPixelFormat::Rgba16f);
        assert_eq!(
            decode_level(f.format, 1, 1, &f.data).unwrap(),
            Decoded::Hdr(vec![[1.0, 0.0, 1.0]])
        );
    }
    let f32_px: Vec<u8> = [1.5f32, 2.5, 3.5, 1.0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    for file in [
        raw_file(
            (1, 1, 1),
            (0x4, *b"DX10", 0, [0; 4]),
            0,
            Some([2, 3, 0, 1, 0]),
            &f32_px,
        ),
        raw_file(
            (1, 1, 1),
            (0x4, [116, 0, 0, 0], 0, [0; 4]),
            0,
            None,
            &f32_px,
        ),
    ] {
        let f = read_dds(&file).unwrap();
        assert_eq!(f.format, DdsPixelFormat::Rgba32f);
        assert_eq!(
            decode_level(f.format, 1, 1, &f.data).unwrap(),
            Decoded::Hdr(vec![[1.5, 2.5, 3.5]])
        );
    }

    // Legacy FourCC forms for the block formats, including the DXT2/3/4/5 and BC4U/BC5U/ATI aliases.
    for (cc, fmt, size) in [
        (*b"DXT1", DdsPixelFormat::Bc1 { srgb: false }, 8),
        (*b"DXT2", DdsPixelFormat::Bc2 { srgb: false }, 16),
        (*b"DXT3", DdsPixelFormat::Bc2 { srgb: false }, 16),
        (*b"DXT4", DdsPixelFormat::Bc3 { srgb: false }, 16),
        (*b"DXT5", DdsPixelFormat::Bc3 { srgb: false }, 16),
        (*b"ATI1", DdsPixelFormat::Bc4, 8),
        (*b"BC4U", DdsPixelFormat::Bc4, 8),
        (*b"ATI2", DdsPixelFormat::Bc5, 16),
        (*b"BC5U", DdsPixelFormat::Bc5, 16),
    ] {
        let f = read_dds(&raw_file(
            (4, 4, 1),
            (0x4, cc, 0, [0; 4]),
            0,
            None,
            &vec![0; size],
        ))
        .unwrap();
        assert_eq!(f.format, fmt, "{cc:?}");
        assert_eq!(f.header_kind, HeaderKind::Legacy);
        assert_eq!(&f.fourcc, &cc);
    }
}

#[test]
fn malformed_headers_are_rejected_without_panicking() {
    let ok = |cc: [u8; 4], dx10: Option<[u32; 5]>| {
        raw_file((4, 4, 1), (0x4, cc, 0, [0; 4]), 0, dx10, &[0; 16])
    };
    // Unknown FourCC and unknown / typeless / unsupported-sRGB DXGI values.
    assert!(
        matches!(read_dds(&ok(*b"XXXX", None)), Err(DdsError::Unsupported(s)) if s.contains("XXXX"))
    );
    for d in [0, 1, 70, 93, 100, 115, 0xFFFF_FFFF] {
        assert!(
            matches!(
                read_dds(&ok(*b"DX10", Some([d, 3, 0, 1, 0]))),
                Err(DdsError::Unsupported(_))
            ),
            "dxgi {d}"
        );
    }
    // Unknown uncompressed masks: 24-bit in R, G, B order has no matching pixel format (B, G, R reads since Note FM38).
    let b = raw_file(
        (4, 4, 1),
        (RGB_FLAGS, [0; 4], 24, [0xff, 0xff00, 0xff_0000, 0]),
        0,
        None,
        &[0; 48],
    );
    assert!(matches!(read_dds(&b), Err(DdsError::Unsupported(_))));
    // Zero dimensions, wrong structure sizes.
    for (w, h) in [(0, 4), (4, 0), (0, 0)] {
        let b = raw_file((w, h, 1), (0x4, *b"DXT1", 0, [0; 4]), 0, None, &[0; 8]);
        assert!(
            matches!(read_dds(&b), Err(DdsError::Unsupported(_))),
            "{w}x{h}"
        );
    }
    for (off, v) in [(4, 123), (4, 0), (76, 31), (76, 0)] {
        let mut b = ok(*b"DXT1", None);
        put(&mut b, off, v);
        assert!(
            matches!(read_dds(&b), Err(DdsError::Unsupported(_))),
            "{off}={v}"
        );
    }
    // DX10 marker without the extension block.
    let mut b = ok(*b"DX10", None);
    b.truncate(140);
    assert_eq!(read_dds(&b).unwrap_err(), DdsError::Truncated);
    // Magic only, and every prefix of a valid file.
    assert_eq!(read_dds(b"DDS ").unwrap_err(), DdsError::Truncated);
}

#[test]
fn absurd_dimensions_and_counts_fail_cheaply() {
    // 4 GiB-ish dimensions with 16 bytes of data: Truncated, no allocation from the header.
    for (w, h) in [
        (u32::MAX, u32::MAX),
        (u32::MAX, 1),
        (1, u32::MAX),
        (1 << 20, 1 << 20),
        (65536, 65536),
    ] {
        for (cc, dx10) in [
            (*b"DXT1", None),
            (*b"DX10", Some([98, 3, 0, 1, 0])),
            (*b"DX10", Some([2, 3, 0, 1, 0])),
        ] {
            let b = raw_file((w, h, 1), (0x4, cc, 0, [0; 4]), 0, dx10, &[0; 16]);
            assert_eq!(read_dds(&b).unwrap_err(), DdsError::Truncated, "{w}x{h}");
        }
    }
    // Mip count far beyond any chain, with and without enough data.
    for mips in [32, 33, 1000, u32::MAX] {
        let b = raw_file(
            (4, 4, mips),
            (0x4, *b"DXT1", 0, [0; 4]),
            0,
            None,
            &[0; 8 + 8 + 8],
        );
        let f = read_dds(&b).unwrap();
        assert_eq!((f.mip_count, f.levels.len()), (mips, 3));
        assert!(!check_header(&f).is_empty());
    }
    let b = raw_file(
        (4096, 4096, u32::MAX),
        (0x4, *b"DXT1", 0, [0; 4]),
        0,
        None,
        &[0; 100],
    );
    assert_eq!(read_dds(&b).unwrap_err(), DdsError::Truncated);
    // Huge array size and cube counts are bounded by the data actually present.
    let b = raw_file(
        (4, 4, 1),
        (0x4, *b"DX10", 0, [0; 4]),
        0,
        Some([71, 3, 4, u32::MAX, 0]),
        &[0; 64],
    );
    assert_eq!(read_dds(&b).unwrap_err(), DdsError::Truncated);
}

#[test]
fn level_size_overflow_is_checked_in_reader_and_writer() {
    use DdsPixelFormat as P;
    assert_eq!(P::Rgba32f.checked_level_size(u32::MAX, u32::MAX), None);
    assert_eq!(P::Rgba32f.level_size(u32::MAX, u32::MAX), usize::MAX);
    assert_eq!(
        P::Bc7 { srgb: false }.checked_level_size(u32::MAX, u32::MAX),
        None
    );
    assert_eq!(P::R8.checked_level_size(3, 5), Some(15));
    assert_eq!(checked_level_size(Format::Bc7, u32::MAX, u32::MAX), None);
    assert_eq!(level_size(Format::Bc7, u32::MAX, u32::MAX), usize::MAX);
    assert_eq!(checked_level_size(Format::Bc1, 5, 5), Some(32));

    let desc = DdsDesc {
        width: u32::MAX,
        height: u32::MAX,
        format: Format::Bc7,
        srgb: false,
        header: ResolvedHeader::Dx10,
    };
    assert_eq!(
        dds_bytes(&desc, &[vec![0; 16]]),
        Err(DdsError::SizeOverflow {
            level: 0,
            width: u32::MAX,
            height: u32::MAX
        })
    );
    // Also when only a deeper level would overflow nothing else misreports it.
    let r = decode_level(P::Rgba32f, u32::MAX, u32::MAX, &[0; 64]);
    assert_eq!(r.unwrap_err(), DdsError::Truncated);
}

#[test]
fn every_truncation_and_every_header_byte_flip_is_handled() {
    let desc = DdsDesc {
        width: 8,
        height: 8,
        format: Format::Bc7,
        srgb: true,
        header: ResolvedHeader::Dx10,
    };
    let levels = vec![noise(1, 64), noise(2, 16), noise(3, 16), noise(4, 16)];
    let good = dds_bytes(&desc, &levels).unwrap();
    assert!(read_dds(&good).is_ok());
    for n in 0..good.len() {
        let r = read_dds(&good[..n]);
        assert!(r.is_err(), "prefix {n} unexpectedly parsed");
    }
    // Trailing bytes are tolerated.
    let mut longer = good.clone();
    longer.extend_from_slice(&[1, 2, 3]);
    assert!(read_dds(&longer).is_ok());
    // Any single-byte change in the 148-byte header may be rejected or accepted, but must not panic, and an
    // accepted file must decode level 0 without panicking.
    for i in 0..148 {
        for v in [0u8, 1, 0x7f, 0x80, 0xff] {
            let mut b = good.clone();
            b[i] = v;
            if let Ok(f) = read_dds(&b) {
                for (w, h, r) in &f.levels {
                    let _ = decode_level(f.format, *w, *h, &f.data[r.clone()]);
                }
                let _ = check_header(&f);
            }
        }
    }
}

#[test]
fn decode_rejects_short_data_and_survives_arbitrary_blocks() {
    use DdsPixelFormat as P;
    let block_formats = [
        P::Bc1 { srgb: false },
        P::Bc2 { srgb: false },
        P::Bc3 { srgb: false },
        P::Bc4,
        P::Bc5,
        P::Bc6hUf16,
        P::Bc6hSf16,
        P::Bc7 { srgb: true },
    ];
    for fmt in block_formats {
        let bs = fmt.block_bytes().unwrap();
        // Non-multiple-of-4 sizes, arbitrary and structured block bytes.
        for (w, h) in [(1, 1), (3, 5), (4, 4), (7, 9), (13, 2)] {
            let n = fmt.level_size(w, h);
            for seed in 0..64u64 {
                let mut data = noise(seed, n);
                if seed % 8 == 0 {
                    data.iter_mut()
                        .for_each(|b| *b = if seed % 16 == 0 { 0 } else { 0xff });
                }
                let d = decode_level(fmt, w, h, &data).unwrap();
                let len = match d {
                    Decoded::Ldr(v) => v.len(),
                    Decoded::Hdr(v) => v.len(),
                };
                assert_eq!(len, (w * h) as usize, "{fmt:?} {w}x{h}");
            }
            assert_eq!(
                decode_level(fmt, w, h, &vec![0; n - 1]).unwrap_err(),
                DdsError::Truncated
            );
            assert_eq!(
                decode_level(fmt, w, h, &[]).unwrap_err(),
                DdsError::Truncated
            );
            assert!(n >= bs);
        }
        // Every BC7 mode byte and BC6H mode pattern.
        for first in 0..=255u8 {
            let mut blk = noise(first as u64 + 1000, bs);
            blk[0] = first;
            decode_level(fmt, 4, 4, &blk).unwrap();
        }
        // Absurd dimensions with a small buffer: error, not allocation.
        assert_eq!(
            decode_level(fmt, u32::MAX, u32::MAX, &vec![0; bs]).unwrap_err(),
            DdsError::Truncated
        );
        assert_eq!(
            decode_level(fmt, 1 << 20, 1 << 20, &vec![0; bs]).unwrap_err(),
            DdsError::Truncated
        );
        assert!(matches!(
            decode_level(fmt, 0, 4, &vec![0; bs]),
            Err(DdsError::Unsupported(_))
        ));
        assert!(matches!(
            decode_level(fmt, 4, 0, &vec![0; bs]),
            Err(DdsError::Unsupported(_))
        ));
    }
    for fmt in [
        P::Rgba8 { srgb: false },
        P::Bgra8 { srgb: false },
        P::Bgrx8,
        P::R8,
        P::Rg8,
        P::Rgba16f,
        P::Rgba32f,
    ] {
        assert_eq!(
            decode_level(fmt, u32::MAX, 3, &[0; 32]).unwrap_err(),
            DdsError::Truncated
        );
        assert_eq!(
            decode_level(fmt, 2, 2, &[0; 3]).unwrap_err(),
            DdsError::Truncated
        );
        let n = fmt.level_size(3, 2);
        let d = decode_level(fmt, 3, 2, &noise(5, n + 5)).unwrap(); // extra bytes ignored
        match d {
            Decoded::Ldr(v) => assert_eq!(v.len(), 6),
            Decoded::Hdr(v) => assert_eq!(v.len(), 6),
        }
    }
}

/// Codex-B I2: an uncompressed DDS declares `DDSD_PITCH` and a row pitch (bytes per row), not `DDSD_LINEARSIZE`
/// and the surface size.
#[test]
fn uncompressed_header_uses_the_row_pitch() {
    let base = DDSD_CAPS | DDSD_HEIGHT | DDSD_WIDTH | DDSD_PIXELFORMAT;
    // DDPF_RGB | DDPF_ALPHAPIXELS, 32 bits, RGBA masks: legacy RGBA8.
    let rgba8 = (0x41, [0; 4], 32, [0xff, 0xff00, 0xff_0000, 0xff00_0000]);
    let mut good = raw_file((4, 4, 1), rgba8, 0, None, &[0; 64]);
    put(&mut good, 8, base | DDSD_PITCH);
    put(&mut good, 20, 16);
    let f = read_dds(&good).unwrap();
    assert_eq!(f.format, DdsPixelFormat::Rgba8 { srgb: false });
    assert!(check_header(&f).is_empty(), "{:?}", check_header(&f));

    // A pitch that is not one row: here the whole surface, as a compressed header would carry.
    let mut b = good.clone();
    put(&mut b, 20, 64);
    let v = check_header(&read_dds(&b).unwrap());
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(v[0].contains("pitch 64 != row pitch 16"), "{v:?}");

    // LINEARSIZE instead of PITCH.
    let mut b = good.clone();
    put(&mut b, 8, base | DDSD_LINEARSIZE);
    let v = check_header(&read_dds(&b).unwrap());
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(v[0].contains("PITCH"), "{v:?}");

    // Row pitch is width x bytes per pixel, also for an odd width: R8 3x2 has pitch 3.
    let r8 = (0x2_0000, [0; 4], 8, [0xff, 0, 0, 0]);
    let mut b = raw_file((3, 2, 1), r8, 0, None, &[0; 6]);
    put(&mut b, 8, base | DDSD_PITCH);
    put(&mut b, 20, 3);
    let f = read_dds(&b).unwrap();
    assert_eq!(f.format, DdsPixelFormat::R8);
    assert!(check_header(&f).is_empty(), "{:?}", check_header(&f));
}

/// Codex-B I3: a legacy volume declaration (`DDSD_DEPTH` with depth > 1, or `DDSCAPS2_VOLUME`) is not a 2D
/// texture. It is rejected as unsupported, whether or not every depth slice is present, instead of being read as
/// its first slice.
#[test]
fn legacy_volume_textures_are_unsupported() {
    const VOLUME: u32 = 0x20_0000; // DDSCAPS2_VOLUME
    let block = [0u8; 8]; // one 4x4 BC1 block
    let volume = |depth_flag: bool, depth: u32, caps2: u32, data: &[u8]| {
        let mut b = raw_file((4, 4, 1), (0x4, *b"DXT1", 0, [0; 4]), caps2, None, data);
        let flags = DDSD_CAPS | DDSD_HEIGHT | DDSD_WIDTH | DDSD_PIXELFORMAT | DDSD_LINEARSIZE;
        put(
            &mut b,
            8,
            if depth_flag {
                flags | DDSD_DEPTH
            } else {
                flags
            },
        );
        put(&mut b, 20, 8);
        put(&mut b, 24, depth);
        put(&mut b, 108, DDSCAPS_TEXTURE | DDSCAPS_COMPLEX);
        b
    };
    let unsupported =
        |b: &[u8]| matches!(read_dds(b), Err(DdsError::Unsupported(s)) if s == "volume texture");
    // The review's case: depth 2 declared, only the first slice present (truncated depth payload).
    assert!(unsupported(&volume(true, 2, VOLUME, &block)));
    // Every slice present: still a volume.
    assert!(unsupported(&volume(true, 2, VOLUME, &block.repeat(2))));
    // Either declaration alone.
    assert!(unsupported(&volume(true, 2, 0, &block.repeat(2))));
    assert!(unsupported(&volume(false, 0, VOLUME, &block)));
    // A depth of 1 is a plain 2D texture.
    let f = read_dds(&volume(true, 1, 0, &block)).unwrap();
    assert_eq!(f.levels, vec![(4, 4, 0..8)]);
}

#[test]
fn dxgi_round_trips_through_the_pixel_format() {
    for d in [
        2u32, 10, 28, 29, 49, 61, 71, 72, 74, 75, 77, 78, 80, 83, 87, 88, 91, 95, 96, 98, 99,
    ] {
        let f = from_dxgi(d).unwrap_or_else(|| panic!("{d}"));
        assert_eq!(f.dxgi(), d);
    }
    assert_eq!(from_dxgi(91), Some(DdsPixelFormat::Bgra8 { srgb: true }));
    assert_eq!(from_dxgi(12345), None);
}

#[test]
fn decode_level_rgba_keeps_float_alpha_and_scales_ldr() {
    use engine::decode::decode_level_rgba;
    let h: Vec<u8> = [2.0f32, 0.5, 0.25, 0.75]
        .iter()
        .flat_map(|v| half::f16::from_f32(*v).to_le_bytes())
        .collect();
    assert_eq!(
        decode_level_rgba(DdsPixelFormat::Rgba16f, 1, 1, &h).unwrap(),
        vec![[2.0, 0.5, 0.25, 0.75]]
    );
    assert_eq!(
        decode_level_rgba(DdsPixelFormat::R8, 1, 1, &[51]).unwrap(),
        vec![[0.2, 0.2, 0.2, 1.0]]
    );
    assert_eq!(
        decode_level_rgba(DdsPixelFormat::Rgba16f, 2, 2, &h).unwrap_err(),
        DdsError::Truncated
    );
}

/// Review Focus 2: a padded row pitch is reported by `check_header`, and the level still decodes as stored.
#[test]
fn a_padded_pitch_is_a_header_issue_not_a_panic() {
    let mut hd = [0u32; 31];
    hd[0] = 124;
    hd[1] = 0x1 | 0x2 | 0x4 | 0x8 | 0x1000;
    hd[2] = 2;
    hd[3] = 3;
    hd[4] = 16;
    hd[6] = 1;
    hd[18] = 32;
    hd[19] = 0x40 | 0x1;
    hd[21] = 32;
    hd[22] = 0xff_0000;
    hd[23] = 0xff00;
    hd[24] = 0xff;
    hd[25] = 0xff00_0000;
    hd[26] = 0x1000;
    let mut b = b"DDS ".to_vec();
    for v in hd {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&[7u8; 3 * 2 * 4]);
    let f = read_dds(&b).unwrap();
    assert!(
        check_header(&f)
            .iter()
            .any(|m| m.contains("pitch 16 != row pitch 12")),
        "{:?}",
        check_header(&f)
    );
    assert!(decode_level(f.format, 3, 2, &f.data[f.levels[0].2.clone()]).is_ok());
}

/// Fix wave (final review minor 1): a DX10 header with `D3D10_RESOURCE_DIMENSION_TEXTURE3D` is a volume even without
/// the legacy volume flags. It is refused, not relabelled 2D.
#[test]
fn dx10_texture3d_without_volume_flags_is_unsupported() {
    let good = dds_bytes(
        &DdsDesc {
            width: 8,
            height: 8,
            format: Format::Bc7,
            srgb: false,
            header: ResolvedHeader::Dx10,
        },
        &[vec![0; 64]],
    )
    .unwrap();
    let mut b = good.clone();
    put(&mut b, 132, 4); // D3D10_RESOURCE_DIMENSION_TEXTURE3D
    assert!(
        matches!(read_dds(&b), Err(DdsError::Unsupported(s)) if s == "volume texture"),
        "{:?}",
        read_dds(&b)
    );
}

/// Branch review I1: `read_dds_header` on a file's first `DDS_HEADER_MAX` bytes and its length gives `read_dds`'s
/// verdict and fields (without `data`) on every prefix and header byte flip, a cube, a DX10 array and a volume.
#[test]
fn the_header_read_agrees_with_the_full_read() {
    let agree = |b: &[u8]| {
        let head = read_dds_header(&b[..b.len().min(DDS_HEADER_MAX)], b.len() as u64);
        let full = read_dds(b).map(|mut f| {
            assert_eq!(
                head.as_ref().unwrap().payload_offset(),
                b.len() - f.data.len()
            );
            f.data.clear();
            f
        });
        assert_eq!(
            format!("{head:?}"),
            format!("{full:?}"),
            "{} bytes",
            b.len()
        );
    };
    let dx10 = |format| DdsDesc {
        width: 8,
        height: 8,
        format,
        srgb: false,
        header: ResolvedHeader::Dx10,
    };
    let good = dds_bytes(
        &dx10(Format::Bc7),
        &[noise(1, 64), noise(2, 16), noise(3, 16), noise(4, 16)],
    )
    .unwrap();
    for n in 0..=good.len() {
        agree(&good[..n]);
    }
    for i in 0..148 {
        for v in [0u8, 1, 0x7f, 0x80, 0xff] {
            let mut b = good.clone();
            b[i] = v;
            agree(&b);
        }
    }
    let mut array = good.clone();
    put(&mut array, 140, 2);
    agree(&array);
    array.extend_from_slice(&good[148..]);
    agree(&array);
    let mut volume = good.clone();
    put(&mut volume, 132, 4);
    agree(&volume);
    let mut legacy = dx10(Format::Bc1);
    (legacy.header, legacy.width, legacy.height) = (ResolvedHeader::Legacy, 4, 4);
    let face = vec![0u8; 8];
    let cube = dds_bytes_cube(&legacy, &vec![face.clone(); 6]).unwrap();
    for n in [cube.len(), cube.len() - 1, 128, 100] {
        agree(&cube[..n]);
    }
    let small = dds_bytes(&legacy, &[face]).unwrap();
    assert!(
        small.len() < DDS_HEADER_MAX,
        "a file shorter than the DX10 header"
    );
    agree(&small);
}

/// Note FM17 (ruling T7-a): a BC1 DDS read as an input decodes model-less (`bcdec_rs`), not as NVIDIA. A 4-colour block
/// the two decoders disagree on (found by search, so the test does not hard-code either one's rounding) loads as the
/// exact decode; a 3-colour block with index 3 loads transparent.
#[test]
fn a_bc1_dds_input_decodes_exactly() {
    let fmt = DdsPixelFormat::Bc1 { srgb: false };
    let ldr = |d: Decoded| match d {
        Decoded::Ldr(v) => v,
        _ => panic!("BC1 decodes to LDR"),
    };
    let mut s = 0x9e3779b9u32;
    let mut next = || {
        s = s.wrapping_mul(1664525).wrapping_add(1013904223);
        (s >> 16) as u8
    };
    let diverging = (0..100_000)
        .find_map(|_| {
            let mut blk: [u8; 8] = std::array::from_fn(|_| next());
            if u16::from_le_bytes([blk[0], blk[1]]) <= u16::from_le_bytes([blk[2], blk[3]]) {
                blk.swap(0, 2);
                blk.swap(1, 3);
            }
            let (a, b) = (
                ldr(decode_level(fmt, 4, 4, &blk).unwrap()),
                ldr(decode_input_level(fmt, 4, 4, &blk).unwrap()),
            );
            (a != b).then_some(blk)
        })
        .expect("no 4-colour block decodes differently: the input decode is the NVIDIA one");
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, block: [u8; 8]| {
        let b = dds_bytes(
            &DdsDesc {
                width: 4,
                height: 4,
                format: Format::Bc1,
                srgb: false,
                header: ResolvedHeader::Dx10,
            },
            &[block.to_vec()],
        )
        .unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, b).unwrap();
        path
    };
    let (img, _) = engine::load::load_image(&write("four.dds", diverging)).unwrap();
    let exact = ldr(decode_input_level(fmt, 4, 4, &diverging).unwrap());
    let nvidia = ldr(decode_level(fmt, 4, 4, &diverging).unwrap());
    let px = |q: [u8; 4]| [q[0], q[1], q[2]].map(|c| c as f32 / 255.0);
    assert_eq!(&img.px[0][..3], &px(exact[0]), "exact decode");
    assert_ne!(exact, nvidia);

    let three = [0, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff];
    let (img, _) = engine::load::load_image(&write("three.dds", three)).unwrap();
    assert!(img.px.iter().all(|p| *p == [0.0; 4]), "{:?}", &img.px[..2]);
}

#[test]
fn cube_round_trips_through_the_reader() {
    for (fmt, hdr) in [
        (Format::Bc1, ResolvedHeader::Legacy),
        (Format::Bc7, ResolvedHeader::Dx10),
    ] {
        let d = DdsDesc {
            width: 16,
            height: 16,
            format: fmt,
            srgb: false,
            header: hdr,
        };
        let mut levels = vec![];
        for face in 0..6u8 {
            let mut s = 16;
            for l in 0..5 {
                levels.push(vec![face * 16 + l; level_size(fmt, s, s)]);
                s /= 2;
            }
        }
        let f = read_dds(&dds_bytes_cube(&d, &levels).unwrap()).unwrap();
        assert!(f.is_cubemap);
        let s = f.surfaces();
        assert_eq!(s.len(), 30);
        for (k, (_, _, r)) in s.iter().enumerate() {
            assert_eq!(&f.data[r.clone()], &levels[k][..], "surface {k}");
        }
    }
}

#[test]
fn check_header_accepts_a_written_cube_and_flags_partial_ones() {
    let d = DdsDesc {
        width: 8,
        height: 8,
        format: Format::Bc7,
        srgb: false,
        header: ResolvedHeader::Dx10,
    };
    let mut levels = vec![];
    for _ in 0..6 {
        for s in [8u32, 4, 2, 1] {
            levels.push(vec![0; level_size(Format::Bc7, s, s)]);
        }
    }
    let good = dds_bytes_cube(&d, &levels).unwrap();
    assert!(check_header(&read_dds(&good).unwrap()).is_empty());
    let mut partial = good.clone();
    put(&mut partial, 112, 0x0600 | 0x200);
    let issues = check_header(&read_dds(&partial).unwrap());
    assert!(
        issues.iter().any(|m| m.contains("partial cube")),
        "{issues:?}"
    );
    let mut wide = good.clone();
    put(&mut wide, 12, 4);
    let issues = check_header(&read_dds(&wide).unwrap());
    assert!(
        issues.iter().any(|m| m.contains("not square")),
        "{issues:?}"
    );
}

// ---- Note FM38: legacy uncompressed layouts (24-bit RGB, A8L8, L16) ----

/// A legacy header's pixel-format block: DDPF_RGB for a colour layout, DDPF_LUMINANCE (0x20000) for a grey one.
const LUMINANCE: u32 = 0x2_0000;

/// 3 x 2 is an odd width: a reader that padded rows to 4 bytes, or to a multiple of 4 pixels, would misplace the second
/// row. Bytes are B, G, R.
#[test]
fn a_24_bit_bgr_file_reads_with_its_rows_unpadded() {
    let data: Vec<u8> = (1..=18).collect();
    let file = raw_file(
        (3, 2, 1),
        (RGB_FLAGS, [0; 4], 24, [0xff_0000, 0xff00, 0xff, 0]),
        0,
        None,
        &data,
    );
    let f = read_dds(&file).unwrap();
    assert_eq!(f.format, DdsPixelFormat::Rgb8);
    assert_eq!(f.levels, vec![(3, 2, 0..18)]);
    let want: Vec<[u8; 4]> = data.chunks(3).map(|c| [c[2], c[1], c[0], 255]).collect();
    assert_eq!(
        decode_level(f.format, 3, 2, &f.data).unwrap(),
        Decoded::Ldr(want)
    );
}

#[test]
fn an_a8l8_file_reads_as_grey_with_alpha() {
    let file = raw_file(
        (2, 1, 1),
        (LUMINANCE | 1, [0; 4], 16, [0xff, 0, 0, 0xff00]),
        0,
        None,
        &[10, 200, 30, 40],
    );
    let f = read_dds(&file).unwrap();
    assert_eq!(f.format, DdsPixelFormat::La8);
    assert_eq!(
        decode_level(f.format, 2, 1, &f.data).unwrap(),
        Decoded::Ldr(vec![[10, 10, 10, 200], [30, 30, 30, 40]])
    );
}

/// Some tools write the 16-bit A8L8 layout with a bit count of 8; the masks still name it, and it holds two bytes a texel.
#[test]
fn an_a8l8_file_with_an_8_bit_count_reads_the_same() {
    let file = raw_file(
        (2, 1, 1),
        (LUMINANCE | 1, [0; 4], 8, [0xff, 0, 0, 0xff00]),
        0,
        None,
        &[10, 200, 30, 40],
    );
    let f = read_dds(&file).unwrap();
    assert_eq!(f.format, DdsPixelFormat::La8);
    assert_eq!(f.levels, vec![(2, 1, 0..4)]);
    assert_eq!(
        decode_level(f.format, 2, 1, &f.data).unwrap(),
        Decoded::Ldr(vec![[10, 10, 10, 200], [30, 30, 30, 40]])
    );
}

/// L16 is little-endian 16-bit grey; the LDR decode keeps the high byte.
#[test]
fn an_l16_file_reads_as_grey() {
    let file = raw_file(
        (2, 1, 1),
        (LUMINANCE, [0; 4], 16, [0xffff, 0, 0, 0]),
        0,
        None,
        &[0x34, 0x12, 0xff, 0x80],
    );
    let f = read_dds(&file).unwrap();
    assert_eq!(f.format, DdsPixelFormat::R16);
    assert_eq!(f.levels, vec![(2, 1, 0..4)]);
    assert_eq!(
        decode_level(f.format, 2, 1, &f.data).unwrap(),
        Decoded::Ldr(vec![[0x12, 0x12, 0x12, 255], [0x80, 0x80, 0x80, 255]])
    );
}

/// The layouts the reader still does not know keep the one error.
#[test]
fn other_legacy_layouts_stay_unsupported() {
    for (bits, masks) in [
        (16, [0xf800, 0x7e0, 0x1f, 0]),      // R5G6B5
        (16, [0x7c00, 0x3e0, 0x1f, 0x8000]), // A1R5G5B5
        (16, [0xf00, 0xf0, 0xf, 0xf000]),    // A4R4G4B4
        (32, [0xff, 0xff00, 0xff_0000, 0]),  // X8B8G8R8
        (8, [0, 0, 0, 0xff]),                // A8
        (24, [0xff, 0xff00, 0xff_0000, 0]),  // RGB order, not BGR
    ] {
        let file = raw_file(
            (2, 2, 1),
            (RGB_FLAGS, [0; 4], bits, masks),
            0,
            None,
            &[0; 32],
        );
        assert!(
            matches!(read_dds(&file), Err(DdsError::Unsupported(s)) if s.starts_with("uncompressed layout")),
            "{bits} bits {masks:x?}"
        );
    }
}

/// Write `Format::Rgb8` with a full mip chain through the encoder and the writer, read it back: a legacy header with
/// 24 bits and the B, G, R masks, no DX10 block, `3 * w * h` bytes a level, and the same pixels out as went in.
#[test]
fn rgb8_output_round_trips_through_the_reader() {
    let (w, h) = (7u32, 5u32);
    let p = profile(Subtype::Diffuse, Format::Rgb8);
    let desc = DdsDesc {
        width: w,
        height: h,
        format: Format::Rgb8,
        srgb: false,
        header: resolve_header(Format::Rgb8, false, HeaderForm::Auto),
    };
    assert_eq!(desc.header, ResolvedHeader::Legacy);
    // DX10 has no 24-bit format, so an explicit `dx10` still writes the legacy header.
    assert_eq!(
        resolve_header(Format::Rgb8, false, HeaderForm::Dx10),
        ResolvedHeader::Legacy
    );
    let dims = chain_dims(w, h);
    assert_eq!(dims.len(), 3);
    let (mut src, mut levels) = (vec![], vec![]);
    for (i, &(lw, lh)) in dims.iter().enumerate() {
        let px: Vec<[u8; 4]> = (0..lw * lh)
            .map(|k| {
                [
                    (k * 5 + i as u32 * 11) as u8,
                    (k * 3 + 1) as u8,
                    (k * 7 + 2) as u8,
                    255,
                ]
            })
            .collect();
        let bytes = encode_level(
            &EncoderInput::Ldr(px.clone()),
            lw,
            lh,
            &p,
            &EncodeCtx::default(),
        )
        .ok()
        .unwrap();
        assert_eq!(bytes.len(), 3 * (lw * lh) as usize);
        src.push(px);
        levels.push(bytes);
    }
    let bytes = dds_bytes(&desc, &levels).unwrap();
    let want: usize = dims.iter().map(|&(a, b)| 3 * (a * b) as usize).sum();
    assert_eq!(bytes.len(), 128 + want);
    let u = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
    assert_eq!(u(80), DDPF_RGB, "no FourCC, no alpha flag");
    assert_eq!(
        (u(88), u(92), u(96), u(100), u(104)),
        (24, 0xff_0000, 0xff00, 0xff, 0)
    );
    assert_eq!(u(20), 3 * w, "the pitch is one unpadded row");
    let f = read_dds(&bytes).unwrap();
    assert_eq!(f.header_kind, HeaderKind::Legacy);
    assert_eq!(f.format, DdsPixelFormat::Rgb8);
    assert_eq!(f.format.as_format(), Some((Format::Rgb8, false)));
    assert_eq!(f.mip_count, 3);
    assert!(check_header(&f).is_empty(), "{:?}", check_header(&f));
    for ((lw, lh, r), px) in f.levels.iter().zip(&src) {
        assert_eq!(
            decode_level(f.format, *lw, *lh, &f.data[r.clone()]).unwrap(),
            Decoded::Ldr(px.clone())
        );
    }
}

/// Ruling T27B-c: a 24-bit cubemap (the owner's load order has one under textures\cubemaps) writes with the legacy
/// header and the cube caps, and reads back as six faces with their mips.
#[test]
fn an_rgb8_cube_round_trips_with_a_legacy_header() {
    let size = 4u32;
    let desc = DdsDesc {
        width: size,
        height: size,
        format: Format::Rgb8,
        srgb: false,
        header: resolve_header(Format::Rgb8, false, HeaderForm::Auto),
    };
    let dims = chain_dims(size, size);
    let mut levels = vec![];
    for face in 0..6u8 {
        for &(w, h) in &dims {
            // B, G, R of the face: a different colour per face.
            levels.push([face + 1, face * 3, face * 5 + 2].repeat((w * h) as usize));
        }
    }
    let bytes = dds_bytes_cube(&desc, &levels).unwrap();
    let u = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
    let per_face: usize = dims.iter().map(|&(w, h)| 3 * (w * h) as usize).sum();
    assert_eq!(bytes.len(), 128 + 6 * per_face, "no DX10 block");
    assert_eq!((u(80), u(88)), (DDPF_RGB, 24));
    assert_eq!(u(112), DDSCAPS2_CUBE_ALLFACES);
    let f = read_dds(&bytes).unwrap();
    assert_eq!(f.header_kind, HeaderKind::Legacy);
    assert_eq!(f.format, DdsPixelFormat::Rgb8);
    assert!(f.is_cubemap);
    assert_eq!(f.levels.len(), 3);
    assert!(check_header(&f).is_empty(), "{:?}", check_header(&f));
    let surfaces = f.surfaces();
    assert_eq!(surfaces.len(), 18);
    for (i, (w, h, r)) in surfaces.iter().enumerate() {
        let face = (i / 3) as u8;
        let want = Decoded::Ldr(vec![
            [face * 5 + 2, face * 3, face + 1, 255];
            (w * h) as usize
        ]);
        assert_eq!(
            decode_level(f.format, *w, *h, &f.data[r.clone()]).unwrap(),
            want,
            "surface {i}"
        );
    }
    assert!(
        engine::cube::checks::inspect_issues("textures/cubemaps/x.dds", &f).is_empty(),
        "a full 24-bit cube has no cube issue"
    );
}

/// `resolve_header` never picks DX10 for rgb8, but a hand-built description that asks for it is refused, not
/// written as a file with no valid DXGI format.
#[test]
fn an_rgb8_dx10_header_is_refused() {
    let desc = DdsDesc {
        width: 4,
        height: 4,
        format: Format::Rgb8,
        srgb: false,
        header: ResolvedHeader::Dx10,
    };
    assert_eq!(
        dds_bytes(&desc, &[vec![0; 48]]),
        Err(DdsError::NoDx10Form {
            format: Format::Rgb8
        })
    );
}

/// Backlog T13: a legacy cube whose caps2 lists some faces only is a partial cube, even when its data is sized
/// for the faces it lists.
#[test]
fn a_legacy_partial_cube_is_reported_as_one() {
    let b = raw_file(
        (4, 4, 1),
        (0x4, *b"DXT1", 0, [0; 4]),
        0x200 | 0x400, // +X only
        None,
        &[0u8; 8],
    );
    match read_dds(&b).unwrap_err() {
        DdsError::Unsupported(m) => assert!(m.contains("partial cube"), "{m}"),
        e => panic!("expected Unsupported, got {e:?}"),
    }
}
