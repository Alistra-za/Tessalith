//! `bcenc`'s BC1 encode at every level it ports (`bcenc::bc1::LEVELS`) equals the vendored rgbcx at that level
//! (`encode_bc1(level, .., allow_3color, false)` through `encoders_sys`, plain or perceptual weights), and so do the
//! two callers rgbcx passes the level to: one-bit alpha with no bit set and BC3's colour half (Note HY15). The inputs
//! are the colour classes in the four modes and every grey, solid and as a two-value block. Every comparison runs on
//! every code path the machine has (`support/paths.rs`), through the hidden `_on` entries: each path equals the first,
//! and the first equals rgbcx. The first path's bytes are pinned (`support/pins.rs`, `tests/pins/levels/<test>.json`),
//! keyed by stream (BC3's colour and alpha halves apart), level, mode, radius and cut.
use bcenc::bc1::LEVELS;
use bcenc::{bc1_encode_block_level_on, bc4_encode_alpha_on, Path};

#[path = "support/gen.rs"]
mod gen;
#[path = "support/paths.rs"]
mod paths;
#[path = "support/pins.rs"]
mod pins;

use pins::{expect, Streams};

/// The `(allow_3color, perceptual)` combinations.
const MODES: [(bool, bool); 4] = [(false, false), (false, true), (true, false), (true, true)];

/// The length of [`blocks`]: 300 blocks per colour class, 256 solid greys, 255 two-value greys.
const BLOCKS: u64 = 300 * gen::COLOUR_CLASSES as u64 + 256 + 255;

fn streams(test: &str) -> Streams {
    Streams::open(&pins::test_dir("levels"), test)
}

/// `got` on every path against the first path; returns the first path's bytes.
fn on_every_path<const N: usize>(got: impl Fn(Path) -> [u8; N], what: &str) -> [u8; N] {
    let all = paths::paths();
    let first = got(all[0]);
    for &path in &all[1..] {
        assert_eq!(
            got(path),
            first,
            "{what}: path {} differs from {}",
            path.name(),
            all[0].name()
        );
    }
    first
}

/// The colour classes, every solid grey and every grey block of two adjacent values.
fn blocks() -> Vec<[[u8; 4]; 16]> {
    let mut b = gen::colour_classes(0xC0_0001, 300);
    for v in 0..=255u8 {
        b.push([[v, v, v, 255]; 16]);
    }
    for v in 0..255u8 {
        let w = v + 1;
        b.push(std::array::from_fn(|i| {
            let g = if i % 3 == 0 { w } else { v };
            [g, g, g, 255]
        }));
    }
    b
}

#[test]
fn every_level_is_rgbcx() {
    let mut s = streams("every_level_is_rgbcx");
    let key =
        |level: u32, a: bool, p: bool| format!("level={level:02}:allow_3color={a}:perceptual={p}");
    let blocks = blocks();
    for level in LEVELS {
        for (allow_3color, perceptual) in MODES {
            for px in &blocks {
                let what = format!(
                    "bc1 level {level}, allow_3color {allow_3color}, perceptual {perceptual}: texels {px:?}"
                );
                let got = on_every_path(
                    |path| bc1_encode_block_level_on(path, px, level, allow_3color, perceptual),
                    &what,
                );
                let want =
                    encoders_sys::bc1_encode_block_level(px, level, allow_3color, perceptual);
                assert_eq!(got, want, "{what}\n  bcenc {got:?}\n  rgbcx {want:?}");
                s.feed(&key(level, allow_3color, perceptual), &got, 1);
            }
        }
    }
    let want: Vec<_> = LEVELS
        .iter()
        .flat_map(|&l| MODES.map(|(a, p)| expect(key(l, a, p), BLOCKS, 8)))
        .collect();
    s.finish(&want);
}

/// rgbcx's `encode_bc1_alpha(level, ..)` with no bit set is `encode_bc1(level, .., true, false)`.
#[test]
fn opaque_alpha_at_every_level_is_rgbcx() {
    let mut s = streams("opaque_alpha_at_every_level_is_rgbcx");
    let key = |level: u32, p: bool| format!("level={level:02}:mask=0000:perceptual={p}");
    let blocks = blocks();
    for level in LEVELS {
        for perceptual in [false, true] {
            for px in &blocks {
                let what =
                    format!("bc1 alpha level {level}, perceptual {perceptual}: texels {px:?}");
                let got = on_every_path(
                    |path| bc1_encode_block_level_on(path, px, level, true, perceptual),
                    &what,
                );
                let want = encoders_sys::bc1_encode_block_alpha_level(px, 0, level, perceptual);
                assert_eq!(got, want, "{what}\n  bcenc {got:?}\n  rgbcx {want:?}");
                s.feed(&key(level, perceptual), &got, 1);
            }
        }
    }
    let want: Vec<_> = LEVELS
        .iter()
        .flat_map(|&l| [false, true].map(|p| expect(key(l, p), BLOCKS, 8)))
        .collect();
    s.finish(&want);
}

/// rgbcx's `encode_bc3_hq(level, ..)` is the BC4 alpha search, then `encode_bc1(level, .., false, false)`. The alpha
/// half does not depend on the level; it is checked at every radius and cut on alpha classes over colour classes, so
/// it is not trivial. The colour half does not depend on the radius or the cut; it is checked once per block, on those
/// blocks and on [`blocks`] (alpha 255).
#[test]
fn bc3_at_every_level_is_rgbcx() {
    let mut s = streams("bc3_at_every_level_is_rgbcx");
    let colour_key =
        |level: u32, p: bool| format!("colour:level={level:02}:radius=05:cut=128:perceptual={p}");
    let alpha_key = |level: u32, p: bool, rad: u32, cut: u8| {
        format!("alpha:level={level:02}:radius={rad:02}:cut={cut:03}:perceptual={p}")
    };
    let alpha = gen::alpha_classes(0xC0_0002, 10);
    let with_alpha: Vec<[[u8; 4]; 16]> = gen::colour_classes(0xC0_0003, 30)
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let a = &alpha[i % alpha.len()];
            std::array::from_fn(|k| [c[k][0], c[k][1], c[k][2], a[k]])
        })
        .collect();
    let opaque = blocks();
    for level in LEVELS {
        for perceptual in [false, true] {
            for px in with_alpha.iter().chain(&opaque) {
                let what =
                    format!("bc3 colour, level {level}, perceptual {perceptual}: texels {px:?}");
                let got = on_every_path(
                    |path| bc1_encode_block_level_on(path, px, level, false, perceptual),
                    &what,
                );
                let want = encoders_sys::bc3_encode_block_level(px, 5, 128, level, perceptual);
                assert_eq!(want[8..], got, "{what}");
                s.feed(&colour_key(level, perceptual), &got, 1);
            }
            for px in &with_alpha {
                let a: [u8; 16] = std::array::from_fn(|k| px[k][3]);
                for rad in [4, 5, 10] {
                    for cut in [1u8, 128, 255] {
                        let what = format!(
                            "bc3 alpha, level {level}, radius {rad}, cut {cut}: texels {px:?}"
                        );
                        let got =
                            on_every_path(|path| bc4_encode_alpha_on(path, &a, rad, cut), &what);
                        let want =
                            encoders_sys::bc3_encode_block_level(px, rad, cut, level, perceptual);
                        assert_eq!(want[..8], got, "{what}");
                        s.feed(&alpha_key(level, perceptual, rad, cut), &got, 1);
                    }
                }
            }
        }
    }
    // 30 colour blocks per class; the opaque blocks are `BLOCKS`.
    let with = 30 * gen::COLOUR_CLASSES as u64;
    let mut want = Vec::new();
    for level in LEVELS {
        for p in [false, true] {
            want.push(expect(colour_key(level, p), with + BLOCKS, 8));
            for rad in [4, 5, 10] {
                for cut in [1u8, 128, 255] {
                    want.push(expect(alpha_key(level, p, rad, cut), with, 8));
                }
            }
        }
    }
    s.finish(&want);
}
