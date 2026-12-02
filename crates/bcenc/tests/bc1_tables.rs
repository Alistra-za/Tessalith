//! The BC1 tables equal rgbcx's text (`rgbcx.cpp`, `rgbcx_table4.h` with `RGBCX_USE_SMALLER_TABLES` 0), and the dual
//! palettes equal rgbcx's two decoders, through the pins (`support/pins.rs`, `tests/pins/bc1_tables/<test>.json`): one
//! key per table, and one stream per decoder model and colour mode of the palette entries in selector order. The run
//! that wrote the pins also parsed the vendored text and decoded with the C++, which left the build after commit
//! e2423519.
use bcenc::bc1::palette::{dual_err, dual_palette, single_tables, DualPalette, MatchEntry};
use bcenc::bc1::tables::{
    BEST_TOTAL_ORDERINGS3, BEST_TOTAL_ORDERINGS4, MAX_TOTAL_ORDERINGS4, N3, N4,
    UNIQUE_TOTAL_ORDERS3, UNIQUE_TOTAL_ORDERS4,
};

#[path = "support/pins.rs"]
mod pins;

use pins::{expect, Pins, Streams};

#[test]
fn total_ordering_tables_equal_the_vendored_text() {
    // rgbcx's large table: 128 best orderings per four-colour row.
    assert_eq!(MAX_TOTAL_ORDERINGS4, 128);
    // One key per table, a row per block; the u16 table little-endian.
    let mut pins = Pins::open(
        &pins::test_dir("bc1_tables"),
        "total_ordering_tables_equal_the_vendored_text",
    );
    pins.check(
        "UNIQUE_TOTAL_ORDERS4",
        UNIQUE_TOTAL_ORDERS4.as_flattened(),
        N4 as u64,
    );
    pins.check(
        "UNIQUE_TOTAL_ORDERS3",
        UNIQUE_TOTAL_ORDERS3.as_flattened(),
        N3 as u64,
    );
    pins.check(
        "BEST_TOTAL_ORDERINGS3",
        BEST_TOTAL_ORDERINGS3.as_flattened(),
        N3 as u64,
    );
    let best4: Vec<u8> = BEST_TOTAL_ORDERINGS4
        .as_flattened()
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    pins.check("BEST_TOTAL_ORDERINGS4", &best4, N4 as u64);
    // The vendored sizes: 969 four-colour and 153 three-colour orderings, 128 best orderings per four-colour row.
    pins.finish(&[
        expect("UNIQUE_TOTAL_ORDERS4", 969, 4),
        expect("UNIQUE_TOTAL_ORDERS3", 153, 3),
        expect("BEST_TOTAL_ORDERINGS3", 153, 32),
        expect("BEST_TOTAL_ORDERINGS4", 969, 128 * 2),
    ]);
}

/// Five settings of the two channels that are not swept: (first low, second low, first high, second high), as
/// fractions of the code range in 1/16ths.
const SETTINGS: [[usize; 4]; 5] = [
    [0, 0, 0, 0],
    [15, 15, 15, 15],
    [5, 9, 12, 3],
    [15, 0, 0, 15],
    [8, 14, 2, 11],
];

/// The endpoint pairs of [`dual_palette_equals_the_two_decoders`]: per colour mode, one channel swept over its whole
/// code range at each of [`SETTINGS`] for the other two, keeping the pairs whose packed order is that mode's (the
/// decoder reads c0 > c1 as 4-colour and c0 <= c1 as 3-colour). Each pair is (three, low codes, high codes).
fn palette_pairs() -> Vec<(bool, [usize; 3], [usize; 3])> {
    let mut out = Vec::new();
    for three in [false, true] {
        for swept in 0..3 {
            // Code range of each channel: 5, 6, 5 bits.
            let range = [32usize, 64, 32];
            let others: Vec<usize> = (0..3).filter(|&c| c != swept).collect();
            for s in SETTINGS {
                for lo in 0..range[swept] {
                    for hi in 0..range[swept] {
                        let mut l = [0usize; 3];
                        let mut h = [0usize; 3];
                        l[swept] = lo;
                        h[swept] = hi;
                        l[others[0]] = s[0] * (range[others[0]] - 1) / 15;
                        l[others[1]] = s[1] * (range[others[1]] - 1) / 15;
                        h[others[0]] = s[2] * (range[others[0]] - 1) / 15;
                        h[others[1]] = s[3] * (range[others[1]] - 1) / 15;
                        let c0 = l[0] << 11 | l[1] << 5 | l[2];
                        let c1 = h[0] << 11 | h[1] << 5 | h[2];
                        if three == (c0 <= c1) {
                            out.push((three, l, h));
                        }
                    }
                }
            }
        }
    }
    out
}

/// The pin key of one decoder model's palettes (`k` 0 NVIDIA, 1 AMD, the palette's own index) in one colour mode.
fn palette_key(k: usize, three: bool) -> String {
    let model = ["nvidia", "amd"][k];
    let colours = if three { 3 } else { 4 };
    format!("palette:model={model}:colours={colours}")
}

#[test]
fn dual_palette_equals_the_two_decoders() {
    let mut s = Streams::open(
        &pins::test_dir("bc1_tables"),
        "dual_palette_equals_the_two_decoders",
    );
    let pairs = palette_pairs();
    for &(three, l, h) in &pairs {
        let p = dual_palette(
            three,
            l[0] as i32,
            l[1] as i32,
            l[2] as i32,
            h[0] as i32,
            h[1] as i32,
            h[2] as i32,
        );
        for k in 0..2 {
            // rgbcx's palette order is linear: 0, 3, 1, 2 are the block's entries 0, 1, 2, 3
            // in a 4-colour block; a 3-colour block is the block's order.
            let order = if three { [0, 1, 2, 3] } else { [0, 3, 1, 2] };
            // The palette's RGB in selector order, 12 bytes per pair.
            let mut rgb = [0u8; 12];
            for (entry, &idx) in order.iter().enumerate() {
                let got = [p.r[k][idx], p.g[k][idx], p.b[k][idx]];
                // The decoders' values are bytes.
                let got = got.map(|v| u8::try_from(v).expect("a palette value fits a byte"));
                rgb[entry * 3..entry * 3 + 3].copy_from_slice(&got);
            }
            s.feed(&palette_key(k, three), &rgb, 1);
        }
    }
    let checked = pairs.len();
    assert!(checked > 30_000, "only {checked} endpoint pairs checked");
    let mut want = Vec::new();
    for three in [false, true] {
        let n = pairs.iter().filter(|c| c.0 == three).count() as u64;
        for k in 0..2 {
            want.push(expect(palette_key(k, three), n, 12));
        }
    }
    s.finish(&want);
}

/// The stored error of every single-colour entry is what `dual_err` says for it, and the entry is the one the C++
/// loop order and tie rule pick: the lowest error over all (lo, hi), a later equal-endpoint pair winning ties.
#[test]
fn single_colour_entries_equal_dual_err() {
    let t = single_tables();
    let cases: [(&str, &[MatchEntry; 256], usize, bool); 4] = [
        ("match5_equals_1", &t.match5_equals_1, 32, false),
        ("match5_half", &t.match5_half, 32, true),
        ("match6_equals_1", &t.match6_equals_1, 64, false),
        ("match6_half", &t.match6_half, 64, true),
    ];
    for (name, table, size, half) in cases {
        // 5-bit tables are the red channel, 6-bit tables the green channel; the others stay 0.
        let (chan, w) = if size == 32 {
            (0, [1, 0, 0])
        } else {
            (1, [0, 1, 0])
        };
        let err = |i: usize, hi: usize, lo: usize| -> u32 {
            // hi is the palette's first endpoint (weight 2 in entry 1), lo the second.
            let mut e = [0i32; 6];
            e[chan] = hi as i32;
            e[3 + chan] = lo as i32;
            let p: DualPalette = dual_palette(half, e[0], e[1], e[2], e[3], e[4], e[5]);
            let mut c = [0u8; 4];
            c[chan] = i as u8;
            dual_err(&p, w, if half { 2 } else { 1 }, c)
        };
        for (i, &got) in table.iter().enumerate() {
            let mut lowest = u32::MAX;
            let (mut best_hi, mut best_lo) = (0, 0);
            for lo in 0..size {
                for hi in 0..size {
                    let e = err(i, hi, lo);
                    if e < lowest || (e == lowest && lo == hi) {
                        lowest = e;
                        best_hi = hi;
                        best_lo = lo;
                    }
                }
            }
            // The C++ clamps the stored error to 255 and the port keeps that clamp; no entry reaches it.
            assert!(
                lowest <= 255,
                "{name}[{i}]: error {lowest} would be clamped"
            );
            assert_eq!(
                (got.hi as usize, got.lo as usize, got.e as u32),
                (best_hi, best_lo, lowest),
                "{name}[{i}]"
            );
            assert_eq!(
                err(i, got.hi as usize, got.lo as usize),
                got.e as u32,
                "{name}[{i}] stored error"
            );
        }
    }
}
