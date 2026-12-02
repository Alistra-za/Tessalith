//! `bcenc`'s channel-weighted BC1 entry (Note NF1): the per-block weights `channel_weights` against a test-local
//! reference written from the formula, the Base and AVX2 paths giving the same bytes, the bytes of the measured spike
//! encoder (rgbcx level 18 with these weights; `bc1_encode_block_extra` of branch `spike/bc1-channel-weighted`,
//! commit e7b5e13d), and the entry differing from the plain one where it should.
use bcenc::bc1::channel::channel_weights;
use bcenc::{bc1_encode_block_channel_on, bc1_encode_block_channel_with, bc1_encode_block_with};
use bcenc::{
    bc3_encode_block_channel_on, bc3_encode_block_channel_with, bc3_encode_block_max_channel_on,
    bc3_encode_block_with,
};
use bcenc::{Bc1Search, Path};

#[path = "support/gen.rs"]
mod gen;
#[path = "support/paths.rs"]
mod paths;

/// The formula, from the plan's Global Constraints, in `u128` and written differently from the port: largest
/// remainders by sorting, the zero fix as a second pass.
fn reference(px: &[[u8; 4]; 16]) -> [i32; 3] {
    let mut d = [0u128; 3];
    for (c, d) in d.iter_mut().enumerate() {
        let lo = px.iter().map(|t| t[c]).min().unwrap();
        let hi = px.iter().map(|t| t[c]).max().unwrap();
        *d = u128::from(hi - lo).max(8);
    }
    let raw = [4 * d[1] * d[2], d[0] * d[2], 4 * d[0] * d[1]];
    let s: u128 = raw.iter().sum();
    let mut w: [u128; 3] = std::array::from_fn(|c| 256 * raw[c] / s);
    let mut order = [0usize, 1, 2];
    order.sort_by_key(|&c| (std::cmp::Reverse(256 * raw[c] % s), c));
    for &c in order.iter().take((256 - w.iter().sum::<u128>()) as usize) {
        w[c] += 1;
    }
    for c in 0..3 {
        if w[c] == 0 {
            let top = (0..3).fold(0, |t, k| if w[k] > w[t] { k } else { t });
            w[top] -= 1;
            w[c] = 1;
        }
    }
    w.map(|v| v as i32)
}

/// 4,096 deterministic blocks: per block a random base and a width of 0..=255 shifted right by 0..=7 for each channel,
/// every texel's channel the base plus a random amount up to its width; random alpha. The spike hash was taken over
/// the same generator (the same `Rng`, seed and draws).
fn seeded_blocks(n: usize) -> Vec<[[u8; 4]; 16]> {
    let mut r = gen::Rng(0xC1C1_5EED_0000_0001);
    (0..n)
        .map(|_| {
            let base: [u32; 3] = std::array::from_fn(|_| u32::from(r.byte()));
            let width: [u32; 3] = std::array::from_fn(|_| u32::from(r.byte() >> r.below(8)));
            std::array::from_fn(|_| {
                let mut t = [0u8; 4];
                for c in 0..3 {
                    t[c] = (base[c] + r.below(u64::from(width[c]) + 1) as u32).min(255) as u8;
                }
                t[3] = r.byte();
                t
            })
        })
        .collect()
}

fn block_with_ranges(base: u8, ranges: [u8; 3]) -> [[u8; 4]; 16] {
    let mut px = [[base, base, base, 255]; 16];
    for c in 0..3 {
        px[1][c] = base + ranges[c];
    }
    px
}

#[test]
fn weights_on_hand_blocks() {
    assert_eq!(
        channel_weights(&block_with_ranges(100, [40, 40, 40])),
        [114, 28, 114]
    );
    assert_eq!(
        channel_weights(&block_with_ranges(100, [64, 0, 64])),
        [64, 128, 64]
    );
    assert_eq!(channel_weights(&[[77, 5, 200, 9]; 16]), [114, 28, 114]);
}

#[test]
fn weights_match_the_reference() {
    let mut r = gen::Rng(0xC1C1_0002);
    // Streamed, not collected: a million blocks would hold 64 MB.
    let random = (0..1_000_000).map(move |_| -> [[u8; 4]; 16] {
        let flat = r.below(4) == 0;
        std::array::from_fn(|_| {
            if flat {
                // Narrow blocks reach the floor of 8 and the remainder ties.
                [r.byte() & 3, r.byte() & 15, r.byte() & 63, r.byte()]
            } else {
                [r.byte(), r.byte(), r.byte(), r.byte()]
            }
        })
    });
    for px in gen::colour_classes(0xC1C1_0001, 40)
        .into_iter()
        .chain(random)
    {
        let px = &px;
        let got = channel_weights(px);
        assert_eq!(got, reference(px), "texels {px:?}");
        assert_eq!(got.iter().sum::<i32>(), 256, "texels {px:?}");
        assert!(got.iter().all(|w| (1..=256).contains(w)), "texels {px:?}");
    }
}

#[test]
fn channel_paths_agree() {
    let mut blocks = gen::colour_classes(0xC1C1_0003, 8);
    let mut r = gen::Rng(0xC1C1_0004);
    blocks.extend(
        (0..100_000).map(|_| std::array::from_fn(|_| [r.byte(), r.byte(), r.byte(), r.byte()])),
    );
    let paths = paths::paths();
    for search in [Bc1Search::Default, Bc1Search::Fast] {
        for px in &blocks {
            let base = bc1_encode_block_channel_on(Path::Base, px, search);
            for &path in &paths {
                assert_eq!(
                    bc1_encode_block_channel_on(path, px, search),
                    base,
                    "{search:?} on path {}: texels {px:?}",
                    path.name()
                );
            }
        }
    }
}

fn fnv1a(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= u64::from(b);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

/// The constant is the hash the spike's `bc1_encode_block_extra(px, biased_weights(px, [4, 1, 4], Some((1, 8))),
/// Extra::NONE)` gives over the same blocks, built and run in its own worktree (2026-11-29), not taken from this code.
#[test]
fn channel_bytes_match_the_measured_encoder() {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for px in seeded_blocks(4096) {
        fnv1a(
            &mut hash,
            &bc1_encode_block_channel_with(&px, Bc1Search::Default),
        );
    }
    assert_eq!(hash, 0xd9e7_79b5_7d67_d29a, "got {hash:#018x}");
}

/// Note NF5: the BC3 channel entries give the same bytes on every code path, radius and Max, both searches.
#[test]
fn bc3_channel_paths_agree() {
    let cut = std::num::NonZeroU8::new(128).unwrap();
    let (blocks, paths) = (seeded_blocks(4096), paths::paths());
    for search in [Bc1Search::Default, Bc1Search::Fast] {
        for px in &blocks {
            let base = bc3_encode_block_channel_on(Path::Base, px, 5, cut, search);
            let base_max = bc3_encode_block_max_channel_on(Path::Base, px, cut, search);
            for &path in &paths {
                let what = format!("{search:?} on path {}: texels {px:?}", path.name());
                assert_eq!(
                    bc3_encode_block_channel_on(path, px, 5, cut, search),
                    base,
                    "{what}"
                );
                assert_eq!(
                    bc3_encode_block_max_channel_on(path, px, cut, search),
                    base_max,
                    "max, {what}"
                );
            }
        }
    }
}

/// Note NF5: the channel weights change BC3's colour half on some block, and never its alpha half.
#[test]
fn bc3_channel_colour_differs_from_plain_somewhere() {
    let cut = std::num::NonZeroU8::new(128).unwrap();
    let blocks = seeded_blocks(4096);
    for search in [Bc1Search::Default, Bc1Search::Fast] {
        let mut differs = 0;
        for px in &blocks {
            let got = bc3_encode_block_channel_with(px, 5, cut, search);
            let plain = bc3_encode_block_with(px, 5, cut, false, search);
            assert_eq!(
                got[..8],
                plain[..8],
                "{search:?}: alpha half, texels {px:?}"
            );
            differs += usize::from(got[8..] != plain[8..]);
        }
        assert!(
            differs > 0,
            "{search:?}: channel weights never changed a colour half"
        );
    }
}

#[test]
fn channel_differs_from_plain_somewhere() {
    let blocks = seeded_blocks(4096);
    for search in [Bc1Search::Default, Bc1Search::Fast] {
        let differs = blocks.iter().filter(|px| {
            bc1_encode_block_channel_with(px, search)
                != bc1_encode_block_with(px, true, false, search)
        });
        assert!(
            differs.count() > 0,
            "{search:?}: channel weights never changed a block"
        );
    }
}
