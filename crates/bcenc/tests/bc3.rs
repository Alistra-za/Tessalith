//! `bcenc`'s BC3 encode equals the vendored rgbcx (`encode_bc3_hq(18, .., rad, BC4_USE_ALL_MODES | BC4_SDC_SEARCH |
//! BC4_SDC_GUARD128 | cut << 8)` through `encoders_sys`, plain or perceptual weights) on the alpha classes paired with
//! the colour classes. The comparisons go through the hidden `bc3_encode_block_raw_cut_on` on every code path the
//! machine has (`support/paths.rs`); it takes the cut as rgbcx's flags do (0 is 128). `bc3_encode_block`, the engine's
//! entry, takes it as a `NonZeroU8` and is checked against that. `Bc1Search::Fast` equals rgbcx's
//! `encode_bc3_hq(BC1_FAST_LEVEL, ..)`. Each path equals the first, and the first equals rgbcx; the first path's
//! bytes are pinned (`support/pins.rs`, `tests/pins/bc3/<test>.json`), keyed by radius, cut and weights.
use bcenc::{
    bc1_encode_block, bc3_encode_block, bc3_encode_block_raw_cut_on, bc4_encode_alpha, Bc1Search,
    BC1_FAST_LEVEL,
};
use std::fmt::Write as _;
use std::num::NonZeroU8;
use std::path::PathBuf;

#[path = "support/gen.rs"]
mod gen;
#[path = "support/paths.rs"]
mod paths;
#[path = "support/pins.rs"]
mod pins;

use pins::{expect, Expect, Mode, Pins, Streams};

/// The search radii the engine uses.
const RADII: [u32; 3] = [4, 5, 10];
/// `CUTS` plus 0, which rgbcx reads as 128 (rgbcx.cpp 3488).
const CUTS: [u8; 5] = [0, 1, 128, 201, 255];

fn streams(test: &str) -> Streams {
    Streams::open(&pins::test_dir("bc3"), test)
}

/// The pin key of one radius, cut and weight set.
fn key(rad: u32, cut: u8, perceptual: bool) -> String {
    format!("radius={rad:02}:cut={cut:03}:perceptual={perceptual}")
}

/// Both outputs, the arguments and the texels on a mismatch, so the block can be replayed.
fn same(px: &[[u8; 4]; 16], rad: u32, cut: u8, perceptual: bool) -> [u8; 16] {
    same_with(px, rad, cut, perceptual, Bc1Search::Default)
}

/// [`same`] at `search`: every path against the first, the first against rgbcx at the level `search` stands for (level
/// 18 for `Default`); returns the first path's bytes.
fn same_with(
    px: &[[u8; 4]; 16],
    rad: u32,
    cut: u8,
    perceptual: bool,
    search: Bc1Search,
) -> [u8; 16] {
    let all = paths::paths();
    let first = bc3_encode_block_raw_cut_on(all[0], px, rad, cut, perceptual, search);
    for &path in &all[1..] {
        let got = bc3_encode_block_raw_cut_on(path, px, rad, cut, perceptual, search);
        assert_eq!(
            got,
            first,
            "bc3 {search:?} on path {} differs from {}, radius {rad}, cut {cut}, perceptual {perceptual}: texels {px:?}",
            path.name(),
            all[0].name()
        );
    }
    let want = match search {
        Bc1Search::Default => encoders_sys::bc3_encode_block(px, rad, cut, perceptual),
        Bc1Search::Fast => {
            encoders_sys::bc3_encode_block_level(px, rad, cut, BC1_FAST_LEVEL, perceptual)
        }
    };
    assert_eq!(
        first, want,
        "bc3 {search:?} on path {}, radius {rad}, cut {cut}, perceptual {perceptual}: texels {px:?}\n  bcenc {first:?}\n  rgbcx {want:?}",
        all[0].name()
    );
    first
}

/// Alpha block `i` of `alpha` under colour block `i % colour.len()`.
fn paired(alpha: &[[u8; 16]], colour: &[[[u8; 4]; 16]]) -> Vec<[[u8; 4]; 16]> {
    alpha
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let c = &colour[i % colour.len()];
            std::array::from_fn(|k| [c[k][0], c[k][1], c[k][2], a[k]])
        })
        .collect()
}

/// The alpha classes (15 classes, 30 blocks each) over the colour classes, at every radius and each of `cuts`.
fn classes(test: &str, seeds: [u64; 2], cuts: &[u8], search: Bc1Search) {
    let mut s = streams(test);
    let blocks = paired(
        &gen::alpha_classes(seeds[0], 30),
        &gen::colour_classes(seeds[1], 10),
    );
    for perceptual in [false, true] {
        for px in &blocks {
            for rad in RADII {
                for &cut in cuts {
                    let out = same_with(px, rad, cut, perceptual, search);
                    s.feed(&key(rad, cut, perceptual), &out, 1);
                }
            }
        }
    }
    // `alpha_classes` makes 15 classes.
    let n = 15 * 30;
    let mut want = Vec::new();
    for p in [false, true] {
        for rad in RADII {
            for &cut in cuts {
                want.push(expect(key(rad, cut, p), n, 16));
            }
        }
    }
    s.finish(&want);
}

#[test]
fn bc3_equals_rgbcx_on_block_classes() {
    classes(
        "bc3_equals_rgbcx_on_block_classes",
        [0xBC30_0001, 0xBC30_0002],
        &CUTS,
        Bc1Search::Default,
    );
}

/// `Bc1Search::Fast` on the alpha classes over the colour classes, at every radius the engine uses and cuts 1, 128
/// and 255.
#[test]
fn fast_bc3_is_rgbcx_at_the_fast_level() {
    classes(
        "fast_bc3_is_rgbcx_at_the_fast_level",
        [0xBC30_0011, 0xBC30_0012],
        &[1, 128, 255],
        Bc1Search::Fast,
    );
}

/// The distinguishing draws [`bc3_equals_rgbcx_for_every_cut`] wants per cut, and the draws it tries at most.
const WANTED: usize = 3;
const TRIES: usize = 4000;

/// One cut of the every-cut schedule: the draws it consumed and the indices (within the cut) of the [`WANTED`] draws
/// whose alpha bytes differ at cut and cut + 1.
struct CutDraws {
    draws: usize,
    found: [usize; WANTED],
}

/// One draw for `cut`, the `n`-th over all cuts: 1 to 6 texels exactly on the cut and the rest within a random range
/// of it, under colour block `n % colour.len()`, perceptual on odd `n`. Returns the alpha, the block and the weights.
fn draw(
    r: &mut gen::Rng,
    colour: &[[[u8; 4]; 16]],
    n: usize,
    cut: u8,
) -> ([u8; 16], [[u8; 4]; 16], bool) {
    let range = r.below(120) + 4;
    let on_cut = r.below(6) as usize + 1;
    let alpha: [u8; 16] = std::array::from_fn(|i| {
        if i < on_cut {
            cut
        } else {
            let v = cut as i32 + r.below(2 * range + 1) as i32 - range as i32;
            v.clamp(0, 255) as u8
        }
    });
    let c = &colour[n % colour.len()];
    let px: [[u8; 4]; 16] = std::array::from_fn(|k| [c[k][0], c[k][1], c[k][2], alpha[k]]);
    (alpha, px, n % 2 == 1)
}

/// The draw generator's inputs, shared by the schedule pass and the pinned pass.
fn every_cut_inputs() -> (Vec<[[u8; 4]; 16]>, gen::Rng) {
    (gen::colour_classes(0xBC30_0005, 1), gen::Rng(0xBC30_0006))
}

fn schedule_file() -> PathBuf {
    pins::test_dir("bc3").join("bc3_equals_rgbcx_for_every_cut.schedule.json")
}

/// The original draw loop, which decides from the encoder output how many draws each cut takes: every drawn block
/// against rgbcx at both cuts, the distinguishing ones at every radius and at cut 0 too, until [`WANTED`] draws tell
/// the cuts apart. Writes what it found to `file`, as `[{"cut": c, "draws": n, "found": [i, j, k]}, ..]`.
fn write_schedule(file: &std::path::Path) {
    let (colour, mut r) = every_cut_inputs();
    let mut n = 0usize;
    let mut text = String::from("[\n");
    for cut in 1..=254u8 {
        let mut found = Vec::new();
        let mut draws = 0;
        for i in 0..TRIES {
            let (alpha, px, perceptual) = draw(&mut r, &colour, n, cut);
            n += 1;
            draws += 1;
            same(&px, 5, cut, perceptual);
            same(&px, 5, cut + 1, perceptual);
            if bc4_encode_alpha(&alpha, 5, cut) != bc4_encode_alpha(&alpha, 5, cut + 1) {
                for rad in RADII {
                    same(&px, rad, cut, perceptual);
                    same(&px, rad, cut + 1, perceptual);
                    same(&px, rad, 0, perceptual);
                }
                found.push(i);
                if found.len() == WANTED {
                    break;
                }
            }
        }
        assert_eq!(
            found.len(),
            WANTED,
            "blocks whose alpha bytes differ between cut {cut} and {}",
            cut + 1
        );
        let comma = if cut < 254 { "," } else { "" };
        let found: Vec<String> = found.iter().map(usize::to_string).collect();
        let _ = writeln!(
            text,
            "  {{\"cut\": {cut}, \"draws\": {draws}, \"found\": [{}]}}{comma}",
            found.join(", ")
        );
    }
    text.push_str("]\n");
    std::fs::create_dir_all(file.parent().expect("pin folder")).expect("pin folder");
    std::fs::write(file, text).unwrap_or_else(|e| panic!("cannot write {}: {e}", file.display()));
}

/// The schedule of cuts 1 to 254, in order.
fn read_schedule(file: &std::path::Path) -> Vec<CutDraws> {
    let text = std::fs::read_to_string(file).unwrap_or_else(|e| {
        panic!(
            "{}: cannot read the schedule ({e}); a run with SDC_ACCEPT_PINS=1 writes it when it is missing",
            file.display()
        )
    });
    let value: serde_json::Value =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let entries = value.as_array().expect("a JSON array");
    assert_eq!(entries.len(), 254, "{}: one entry per cut", file.display());
    entries
        .iter()
        .zip(1..=254u64)
        .map(|(e, cut)| {
            let num = |v: &serde_json::Value| v.as_u64().expect("a whole number") as usize;
            assert_eq!(
                e["cut"].as_u64(),
                Some(cut),
                "{}: cuts in order",
                file.display()
            );
            let found: Vec<usize> = e["found"]
                .as_array()
                .expect("found")
                .iter()
                .map(num)
                .collect();
            let found: [usize; WANTED] = found.try_into().expect("three found draws");
            CutDraws {
                draws: num(&e["draws"]),
                found,
            }
        })
        .collect()
}

/// The pin key of cut `cut`'s blocks encoded at `at` (`cut`, `cut+1` or `0`): every draw at radius 5 (`rad` `None`),
/// or the distinguishing draws at `rad`.
fn cut_key(cut: u8, rad: Option<u32>, at: &str) -> String {
    match rad {
        None => format!("cut={cut:03}:draws:radius=05:at={at}"),
        Some(rad) => format!("cut={cut:03}:distinguishing:radius={rad:02}:at={at}"),
    }
}

/// Every cut from 1 to 255 is told apart from its neighbour. Most blocks encode to the same bytes at cut c and c + 1
/// (the guard only acts when the search would move more texels across the cut than the mode-loop block does), so a
/// wrong cut by one would pass a test on arbitrary blocks. For each c this draws blocks with 1 to 6 texels exactly on c
/// and the rest within a random range of it until three give different alpha bytes at c and c + 1 (radius 5), and
/// compares every drawn block with rgbcx at both cuts, the three at every radius and at cut 0 too.
///
/// How many draws a cut takes depends on the encoder's output, so the draw counts and the three distinguishing draws
/// per cut are a schedule (`bc3_equals_rgbcx_for_every_cut.schedule.json` beside the pin file), written once by
/// [`write_schedule`] in an accept run that finds it missing. Every run replays exactly that schedule, asserts that the
/// alpha bytes at cut and cut + 1 differ at exactly its distinguishing draws, and pins every block (each stream's
/// weights alternate draw by draw, as drawn).
#[test]
fn bc3_equals_rgbcx_for_every_cut() {
    let file = schedule_file();
    if Mode::from_env() == Mode::Accept && !file.exists() {
        write_schedule(&file);
    }
    let schedule = read_schedule(&file);
    let mut s = streams("bc3_equals_rgbcx_for_every_cut");
    let (colour, mut r) = every_cut_inputs();
    let mut n = 0usize;
    let mut want = Vec::new();
    for (cut, c) in (1..=254u8).zip(&schedule) {
        for i in 0..c.draws {
            let (alpha, px, perceptual) = draw(&mut r, &colour, n, cut);
            n += 1;
            s.feed(
                &cut_key(cut, None, "cut"),
                &same(&px, 5, cut, perceptual),
                1,
            );
            let next = same(&px, 5, cut + 1, perceptual);
            s.feed(&cut_key(cut, None, "cut+1"), &next, 1);
            let differs = bc4_encode_alpha(&alpha, 5, cut) != bc4_encode_alpha(&alpha, 5, cut + 1);
            assert_eq!(
                differs,
                c.found.contains(&i),
                "cut {cut}, draw {i}: the alpha bytes at cut and cut + 1 differ: {differs}; the schedule's distinguishing draws are {:?}",
                c.found
            );
            if differs {
                for rad in RADII {
                    for (at, at_cut) in [("cut", cut), ("cut+1", cut + 1), ("0", 0)] {
                        let out = same(&px, rad, at_cut, perceptual);
                        s.feed(&cut_key(cut, Some(rad), at), &out, 1);
                    }
                }
            }
        }
        for at in ["cut", "cut+1"] {
            want.push(expect(cut_key(cut, None, at), c.draws as u64, 16));
        }
        for rad in RADII {
            for at in ["cut", "cut+1", "0"] {
                want.push(expect(cut_key(cut, Some(rad), at), WANTED as u64, 16));
            }
        }
    }
    s.finish(&want);
}

/// The two halves are the BC1 colour encode without three-colour blocks and the BC4 alpha search, and a cut of 0 is a
/// cut of 128 (rgbcx.cpp 3527-3528, 3488).
#[test]
fn bc3_is_bc4_alpha_then_four_colour_bc1() {
    let mut s = streams("bc3_is_bc4_alpha_then_four_colour_bc1");
    let blocks = paired(
        &gen::alpha_classes(0xBC30_0003, 4),
        &gen::colour_classes(0xBC30_0004, 4),
    );
    for perceptual in [false, true] {
        for px in &blocks {
            let alpha: [u8; 16] = std::array::from_fn(|k| px[k][3]);
            let b = same(px, 5, 0, perceptual);
            s.feed(&key(5, 0, perceptual), &b, 1);
            assert_eq!(b[..8], bc4_encode_alpha(&alpha, 5, 128), "texels {px:?}");
            let b128 = same(px, 5, 128, perceptual);
            s.feed(&key(5, 128, perceptual), &b128, 1);
            assert_eq!(b, b128, "texels {px:?}");
            assert_eq!(
                b[8..],
                bc1_encode_block(px, false, perceptual),
                "texels {px:?}"
            );
        }
    }
    // 15 alpha classes, 4 each.
    let want: Vec<Expect> = [false, true]
        .iter()
        .flat_map(|&p| [0, 128].map(|cut| expect(key(5, cut, p), 15 * 4, 16)))
        .collect();
    s.finish(&want);
}

/// The engine's entry point: every non-zero cut gives the bytes rgbcx gives for that cut.
#[test]
fn bc3_with_a_non_zero_cut_equals_rgbcx() {
    let mut s = streams("bc3_with_a_non_zero_cut_equals_rgbcx");
    let blocks = paired(
        &gen::alpha_classes(0xBC30_0007, 1),
        &gen::colour_classes(0xBC30_0008, 1),
    );
    for cut in 1..=255u8 {
        let px = &blocks[cut as usize % blocks.len()];
        for perceptual in [false, true] {
            let out = same(px, 5, cut, perceptual);
            s.feed(&key(5, cut, perceptual), &out, 1);
            assert_eq!(
                bc3_encode_block(px, 5, NonZeroU8::new(cut).unwrap(), perceptual),
                out,
                "cut {cut}, texels {px:?}"
            );
        }
    }
    let want: Vec<Expect> = (1..=255u8)
        .flat_map(|cut| [false, true].map(|p| expect(key(5, cut, p), 1, 16)))
        .collect();
    s.finish(&want);
}

/// 50 million blocks over 16 threads at radius 5, the cut and the weight set changing from block to block, in
/// batches so memory stays small. Run with `-- --ignored`.
#[test]
#[ignore = "50 million blocks, about 7 minutes on 16 threads"]
fn bc3_equals_rgbcx_on_50_million_blocks() {
    fifty_million_blocks("bc3_equals_rgbcx_on_50_million_blocks", Bc1Search::Default);
}

/// [`bc3_equals_rgbcx_on_50_million_blocks`] at `Bc1Search::Fast`, on the same blocks.
#[test]
#[ignore = "50 million blocks, fast search"]
fn bc3_equals_rgbcx_on_50_million_blocks_fast() {
    fifty_million_blocks(
        "bc3_equals_rgbcx_on_50_million_blocks_fast",
        Bc1Search::Fast,
    );
}

/// The pin key of thread `t`'s blocks (seeded by `t`; the cut and the weights change from block to block).
fn range_key(t: u64) -> String {
    format!("range={t:02}:radius=05")
}

fn fifty_million_blocks(test: &str, search: Bc1Search) {
    const THREADS: u64 = 16;
    const PER_THREAD: usize = 3_125_000; // 16 x 3.125 million = 50 million
    let mut pins = Pins::open(&pins::test_dir("bc3"), test);
    let start = std::time::Instant::now();
    let done: Vec<(usize, pins::RangeHash)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..THREADS)
            .map(|t| {
                let mut h = pins.range(&range_key(t));
                s.spawn(move || {
                    let mut n = 0;
                    let mut batch = 0u64;
                    while n < PER_THREAD {
                        let seed = 0x8_0000_0000 + (t * 10_000 + batch) * 0x9E37_79B9;
                        let blocks = paired(
                            &gen::alpha_classes(seed, 200),
                            &gen::colour_classes(seed ^ 0x55, 100),
                        );
                        for px in &blocks {
                            if n == PER_THREAD {
                                break;
                            }
                            let cut = CUTS[n % CUTS.len()];
                            let out = same_with(px, 5, cut, (n / CUTS.len()) % 2 == 1, search);
                            h.update(&out, 1);
                            n += 1;
                        }
                        batch += 1;
                    }
                    (n, h)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let mut totals = Vec::new();
    for (t, (n, h)) in (0..THREADS).zip(done) {
        pins.finish_range(&range_key(t), h);
        totals.push(n);
    }
    pins.finish(
        &(0..THREADS)
            .map(|t| expect(range_key(t), PER_THREAD as u64, 16))
            .collect::<Vec<_>>(),
    );
    let total: usize = totals.iter().sum();
    assert_eq!(total, 50_000_000);
    eprintln!(
        "{total} blocks at radius 5 ({search:?}), 0 mismatches, {:.1} s",
        start.elapsed().as_secs_f64()
    );
}
