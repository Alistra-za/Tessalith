use std::sync::atomic::{AtomicUsize, Ordering};

use rayon::prelude::*;
use sha2::{Digest, Sha256};

use crate::gen::{self, Lcg, Stream};
use crate::{decode, hits, Cancelled, Format, Spec};

/// Input offsets and SHA-256 hashes from `rdoproto-1c --core-vectors 20261129 <out>` (2026-12-02).
/// Source tree SHA-256 f915d224e9eaae73172ce38c73af738be00f3ff8ec2f644c4dad3708ec663bec.
/// RDOCV2 file SHA-256 b23c2b77f4825a6b9842e7e85e3cbfc1925a7ee26d613c283ee0ce963dc4ac05.
/// Task 0b's recorded file is identical. The BC5 rows are omitted under RDO-C-R16.
const RECORDED_PROTO_CORE: [(usize, usize, &str, &str); 9] = [
    (
        16,
        380216,
        "32177646bfeaf465ab5aacd36af5734053dc8e475de633c876741bd90ecf710a",
        "d2d6c2d88e8b5f8961b96783a3d659f01be6e45df1a71607cbee6c9e8eb38179",
    ),
    (
        380264,
        92216,
        "6ab91b2e1b723cb7fc5f569d820476a3ece64f7bb1baa6a082e4df4544882cf2",
        "aa126ae2fc549f4319e6efc72eef57ad853e36665f935ebb2fe2df2fdfc2390f",
    ),
    (
        472512,
        184384,
        "ebe40dfa48d332b2f6e10ec39c38057f4188d8f0c2dc19e775034ca41c8cb696",
        "ee395e2946f2864b8dc2a59ab9807a655db5a95bca2d5ed871bc2ef485b9e7f2",
    ),
    (
        656928,
        414016,
        "7c580194fd5134d16a86c68790e023f1a58a629881c06bd0f1e653a5b54faaae",
        "169b7125652e8ad4e6c41ea8525aba59ecce4fd23f1b4204eb362efed8a06256",
    ),
    (
        1070976,
        100408,
        "74617a6564d1d87f125f07ab49fef9e995355785aa0773df2ab6133d5ddcb353",
        "462aab90f97605890be0ee2dc2336f96e2c1d43bce1ffab266d3cc89673ce9bc",
    ),
    (
        1171416,
        200768,
        "87a3ff181ff37e462cd936493098d1c136370df87e8303978098a3cf6fb46f0a",
        "9ced0488e0fa16c07abe3edd32185c1d7d6683ff382d8e0610ad58315c2e1cbe",
    ),
    (
        2087504,
        414016,
        "7ad985626167fc50157fb5276213aebe70e7a463d202e4c7d087628813d893cb",
        "a88d560ec541c18ef9dddd06ac3b9dc2e513e6e9ad6d45eac8befe8c7a296d23",
    ),
    (
        2501552,
        100408,
        "8e5f018d9f6cebff5e179a21dc8dce6ad5cdf819c86ce724ec9062a2b0964731",
        "45863c9d24a8572fd49be262a1b80741bf562e533f9809a41bfa1578f042e9fd",
    ),
    (
        2601992,
        200768,
        "c0efe9bbf21ff8b89edb3c78377e3c8a047edcba68aac1f57fc89e47ef611269",
        "8ba0f8b94e3a9ce48e853d2aa395b9e95d9ca55bb9f3d1aea0e050f884f14ad4",
    ),
];

#[test]
fn generator_reproduces_the_core_inputs() {
    // Pass the reported RDOCV2 file to compare every input byte directly. The hashes cover the same ranges on CI.
    let file = std::env::var_os("SDC_RDO_CORE_VECTORS")
        .map(|p| std::fs::read(p).expect("RDOCV2 core vectors"));
    if let Some(bytes) = &file {
        assert_eq!(&bytes[..8], b"RDOCV2\0\0");
        assert_eq!(
            u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as u64,
            gen::SEED
        );
        assert_eq!(u32::from_le_bytes(bytes[12..16].try_into().unwrap()), 12);
    }
    let vectors = gen::prototype_vectors();
    assert_eq!(vectors.len(), RECORDED_PROTO_CORE.len());
    for (i, (stream, &(offset, len, hash, output))) in
        vectors.iter().zip(&RECORDED_PROTO_CORE).enumerate()
    {
        let input = stream.vector_input();
        assert_eq!(input.len(), len, "vector {i}");
        if let Some(bytes) = &file {
            assert!(
                input == bytes[offset..offset + len],
                "vector {i}: core input bytes differ"
            );
            assert_eq!(
                hex::encode(&bytes[offset + len..offset + len + 32]),
                output,
                "vector {i}"
            );
        }
        assert_eq!(
            hex::encode(Sha256::digest(&input)),
            hash,
            "vector {i}: input digest"
        );
    }
}

#[test]
fn core_matches_the_prototypes_core_vectors() {
    let vectors = gen::prototype_vectors();
    // Run whole units independently. Parallelism here keeps the vector test short.
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    pool.install(|| {
        vectors
            .par_iter()
            .zip(RECORDED_PROTO_CORE.par_iter())
            .enumerate()
            .for_each(|(i, (stream, &(_, _, _, expected)))| {
                let mut out = stream.data.clone();
                stream.run(&mut out, &|| false).unwrap();
                assert_eq!(
                    hex::encode(Sha256::digest(out)),
                    expected,
                    "vector {i}, {:?}",
                    stream.spec.format
                );
            })
    });
}

#[test]
fn bc7_exact_alpha_keeps_every_texels_alpha_and_still_trades_colour() {
    let mut stream = gen::alpha_fixture(Format::Bc7);
    let alpha_changed = |out: &[u8]| {
        out.as_chunks::<16>()
            .0
            .iter()
            .zip(stream.data.as_chunks::<16>().0)
            .any(|(a, b)| {
                let alpha = |b| gen::decode_px(Format::Bc7, b).map(|p| p[3]);
                alpha(a) != alpha(b)
            })
    };
    let mut free = stream.data.clone();
    stream.run(&mut free, &|| false).unwrap();
    assert!(
        alpha_changed(&free),
        "the free pass must change some mid alpha values"
    );
    stream.spec.exact_alpha = true;
    let mut guarded = stream.data.clone();
    stream.run(&mut guarded, &|| false).unwrap();
    assert!(!alpha_changed(&guarded));
    assert_ne!(
        guarded, stream.data,
        "the guarded pass must still trade colour"
    );
}

#[test]
fn bc3_exact_alpha_keeps_the_alpha_half_bytes_and_still_trades_colour() {
    let mut stream = gen::alpha_fixture(Format::Bc3);
    let alpha_changed = |out: &[u8]| {
        out.as_chunks::<16>()
            .0
            .iter()
            .zip(stream.data.as_chunks::<16>().0)
            .any(|(a, b)| a[..8] != b[..8])
    };
    let mut free = stream.data.clone();
    stream.run(&mut free, &|| false).unwrap();
    assert!(
        alpha_changed(&free),
        "the free pass must change some alpha halves"
    );
    stream.spec.exact_alpha = true;
    let mut guarded = stream.data.clone();
    stream.run(&mut guarded, &|| false).unwrap();
    assert!(!alpha_changed(&guarded));
    assert!(guarded
        .as_chunks::<16>()
        .0
        .iter()
        .zip(stream.data.as_chunks::<16>().0)
        .any(|(a, b)| a[8..] != b[8..]));
}

#[test]
fn every_output_block_decodes() {
    for stream in gen::invariant_vectors() {
        let mut out = stream.data.clone();
        stream.run(&mut out, &|| false).unwrap();
        for b in out.chunks_exact(stream.spec.format.block_bytes()) {
            match stream.spec.format {
                Format::Bc1 => {
                    let mut p = [0; 64];
                    bcdec_rs::bc1(b, &mut p, 16);
                    assert!(p.as_chunks::<4>().0.iter().all(|t| t[3] == 255));
                }
                Format::Bc3 => {
                    // A BC3 colour block must encode in four-colour mode.
                    assert!(u16::from_le_bytes([b[8], b[9]]) > u16::from_le_bytes([b[10], b[11]]));
                    let mut p = [0; 64];
                    bcdec_rs::bc3(b, &mut p, 16);
                }
                Format::Bc7 => {
                    let mut p = [[0; 4]; 16];
                    assert!(decode::bc7(b, &mut p), "BC7 reserved mode");
                }
            }
        }
    }
}

#[test]
fn no_block_error_exceeds_its_cap() {
    fn colour_mse(b: &[u8], px: &[[u8; 4]; 16]) -> f32 {
        let (pals, _) = decode::bc1_palettes(b);
        let sse = pals.map(|pal| {
            px.iter()
                .enumerate()
                .map(|(i, p)| {
                    let c = pal[decode::bc1_sel(b, i)];
                    (0..3)
                        .map(|j| (p[j] as i32 - c[j]).pow(2) as u32)
                        .sum::<u32>()
                })
                .sum::<u32>()
        });
        let k = (1.0f32 / 3.0) / 16.0;
        0.5 * (sse[0] as f32 * k + sse[1] as f32 * k)
    }

    fn errors(format: Format, b: &[u8], px: &[[u8; 4]; 16]) -> [f32; 2] {
        let per_channel = |decoded: [[u8; 4]; 16], channels: std::ops::Range<usize>| {
            let n = channels.len();
            let sse: u32 = decoded
                .iter()
                .zip(px)
                .map(|(a, b)| {
                    channels
                        .clone()
                        .map(|c| (a[c] as i32 - b[c] as i32).pow(2) as u32)
                        .sum::<u32>()
                })
                .sum();
            sse as f32 * (1.0 / (16 * n) as f32)
        };
        match format {
            Format::Bc1 => [colour_mse(b, px), 0.0],
            Format::Bc3 => [
                per_channel(gen::decode_px(format, b), 3..4),
                colour_mse(&b[8..], px),
            ],
            Format::Bc7 => [per_channel(gen::decode_px(format, b), 0..4), 0.0],
        }
    }

    let mut n_modified = 0;
    for stream in gen::invariant_vectors() {
        let format = stream.spec.format;
        let bb = format.block_bytes();
        let mut out = stream.data.clone();
        n_modified += stream.run(&mut out, &|| false).unwrap();
        let new = out.chunks_exact(bb);
        let old = stream.data.chunks_exact(bb);
        for (i, ((new, old), px)) in new.zip(old).zip(&stream.px).enumerate() {
            let orig = errors(format, old, px);
            let candidate = errors(format, new, px);
            let sb = if format == Format::Bc3 { 8 } else { bb };
            for slot in 0..bb / sb {
                let span = slot * sb..(slot + 1) * sb;
                if new[span.clone()] != old[span] {
                    assert!(
                        candidate[slot] < 100.0 * orig[slot].max(1.0),
                        "{format:?} block {i} slot {slot}"
                    );
                }
            }
        }
    }
    assert!(n_modified > 0, "must test the cap on accepted changes");
}

#[test]
fn every_ported_branch_is_taken() {
    let before = hits::counts();
    for stream in gen::prototype_vectors()
        .into_iter()
        .chain(gen::invariant_vectors())
        .chain(coverage_streams())
    {
        let mut out = stream.data.clone();
        stream.run(&mut out, &|| false).unwrap();
    }
    for format in [Format::Bc3, Format::Bc7] {
        let mut stream = gen::alpha_fixture(format);
        stream.spec.exact_alpha = true;
        let mut out = stream.data.clone();
        stream.run(&mut out, &|| false).unwrap();
        stream.spec.lambda = 0.0;
        stream.run(&mut out, &|| false).unwrap();
        stream.spec.lambda = 8.0;
        let polls = AtomicUsize::new(0);
        let result = stream.run(&mut out, &|| polls.fetch_add(1, Ordering::Relaxed) == 2);
        assert_eq!(result, Err(Cancelled));
    }

    let missed: Vec<_> = before
        .iter()
        .zip(hits::counts())
        .filter_map(|(&(_, a), (hit, b))| (a == b).then_some(hit))
        .collect();
    assert!(missed.is_empty(), "branches missed: {missed:?}");
}

fn coverage_streams() -> [Stream; 3] {
    // The original match chain hits a word exactly 65,536 bytes back in a linked unit.
    let a = [0, 8, 1, 0, 0, 0, 0, 0];
    let b = [0xff, 0xff, 0x1f, 0, 0x55, 0x55, 0x55, 0x55];
    let bb = 8;
    let mut linked = b.repeat(8256);
    linked[..bb].copy_from_slice(&a);
    linked[65_536..65_536 + bb].copy_from_slice(&a);
    let px = linked
        .chunks_exact(bb)
        .map(|b| gen::decode_px(Format::Bc1, b))
        .collect();
    let spec = Spec {
        format: Format::Bc1,
        lambda: 1.0,
        opaque_alpha_min: None,
        cut: None,
        exact_mask: 0,
        exact_alpha: false,
    };
    let reach = gen::prepare(spec, 64, 128, false, linked, px);

    // More than 256 distinct symbols in one row put the preceding row's blocks outside the regular MRU.
    let row_blocks = 264;
    let mut rows = Vec::new();
    for endpoint in 1..=2 * row_blocks as u16 {
        rows.extend(endpoint.to_le_bytes());
        rows.extend([0; 6]);
    }
    let px = rows
        .chunks_exact(bb)
        .map(|b| gen::decode_px(Format::Bc1, b))
        .collect();
    let spatial = gen::prepare(
        Spec {
            lambda: 0.001,
            ..spec
        },
        row_blocks,
        0,
        false,
        rows,
        px,
    );

    let spec = Spec {
        format: Format::Bc7,
        lambda: 64.0,
        exact_mask: 2,
        cut: Some(128),
        opaque_alpha_min: Some(254),
        ..spec
    };
    let mut r = Lcg(119);
    let a = gen::mode6([24, 24], [0, 0], [95, 95], [127, 127], [0, 0], 0);
    let b = gen::mode6([24, 24], [2, 2], [95, 95], [64, 64], [0, 0], 0);
    let c = gen::mode6([24, 24], [0, 0], [95, 95], [127, 127], [0, 0], 0x1000);
    let mut data = Vec::new();
    for i in 0..128 {
        let mut block = [b, a, c, a][i % 4];
        if i == 0 {
            block[0] = 0; // A reserved mode can be drawn as a candidate but cannot be written.
        }
        block[15] = r.next() as u8;
        data.extend(block);
    }
    let px = data
        .as_chunks::<16>()
        .0
        .iter()
        .map(|b| gen::decode_px(Format::Bc7, b))
        .collect();
    let guards = gen::prepare(spec, 16, 0, false, data, px);
    [reach, spatial, guards]
}
