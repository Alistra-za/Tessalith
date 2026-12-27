//! The BC6H refine kernel against `rrefine`, its Rust reference: the metric probe's value error, HDR error and guard
//! floors equal the oracles bit for bit on every path, including blocks where a fused multiply-add or another
//! association would change the bits (plan 3.4-bc6h-ispc-refine D4), and the MaxValue joint search and the MaxPeak
//! neighbour and joint search write the blocks `rrefine` writes. Equality across the ISPC paths is what these tests
//! measure (BI-C8 makes a difference a reported quality effect, not a stop), so nothing here skips on an Intel CPU. The
//! refine export's block model (unpack, pack, decode) is checked against `bcdec_rs`, an independent decoder.
//!
//! Each parity check prints one `PARITY <test> <path> blocks=<n> mismatches=<m> max_rel_diff=<r>` line per path, and each
//! refine check one `REFINE <test> <route> <path> blocks=<n> mismatches=<m>` line (read with `--nocapture`); a search
//! check adds `kernel_worse=<k> max_rel_err=<r> undecodable=<u>`, the quality effect of its mismatches, and a named peak
//! witness run alone prints `MISMATCH <name> <path>` for each mismatch.

use encoders_sys::{
    bc6h_band_key, bc6h_band_order, bc6h_band_permuted_flags, bc6h_compress_rows_on,
    bc6h_metric_probe_on, bc6h_record_kernel_calls, bc6h_refine_band,
    bc6h_refine_band_final_jobs_on, bc6h_refine_band_jobs_on, bc6h_refine_band_on,
    bc6h_refine_band_probe_on, bc6h_refine_band_probe_order_on, bc6h_refine_band_state_errors_on,
    ispc_target, Bc6hBandOrder, Bc6hLevel, Bc6hMetricProbeInputs, Bc6hPolishJob, Bc6hRefine,
    Bc6hRefineItems, Bc6hRefineProbe, IspcTarget, BC6H_TONE_ROWS,
};
use rrefine::bc6h::oracle::witness::{
    association_blocks, generated, hdr_cases, random_block, trial_repick_hdr_cases,
    trial_repick_value_cases, value_cases, HdrCase, ValueCase, GUARD_POLISHED_HDR,
    GUARD_RESERVE_HDR, NINTH_SWEEP_HDR, NINTH_SWEEP_REPICK_HDR, POLISHED_ONLY_HDR,
    POLISH_FOURTH_HDR, POLISH_FOURTH_VALUE, REPICK_MOVER_HDR, REPICK_MOVER_VALUE,
};
use rrefine::bc6h::oracle::{
    chosen_seeds, chosen_seeds_hdr, decode_block, guard_floors, hdr_error, refine_hdr_block_items,
    refine_value_block_items, regions_and_part, repack, value_error, ITEM_JOINT, ITEM_NEIGH,
    ITEM_REPICK,
};
use rrefine::bc6h::{peak_qmask, tone_table, value_grid_source};
use rrefine::{h2f, Rgb};

/// Every supported target up to `ispc_target()`: SSE2 and AVX2 by default, AVX-512 too with `SDC_TEST_AVX512=1`.
fn paths() -> impl Iterator<Item = IspcTarget> {
    IspcTarget::ALL
        .into_iter()
        .filter(|t| t.supported() && *t <= ispc_target())
}

struct Case {
    src: [Rgb; 16],
    dec: [Rgb; 16],
    value_src: Option<[f32; 48]>,
    qmask: u16,
}

/// Source blocks side by side in one 4-row band.
fn band_of(srcs: &[[Rgb; 16]]) -> (Vec<[u16; 4]>, u32) {
    let width = 4 * srcs.len();
    let mut rgba = vec![[0; 4]; 4 * width];
    for (b, src) in srcs.iter().enumerate() {
        for (t, &[r, g, bl]) in src.iter().enumerate() {
            rgba[(t / 4) * width + 4 * b + t % 4] = [r, g, bl, 0x3c00];
        }
    }
    (rgba, width as u32)
}

fn band(cases: &[Case]) -> (Vec<[u16; 4]>, u32) {
    band_of(&cases.iter().map(|c| c.src).collect::<Vec<_>>())
}

fn mip_peak(rgba: &[[u16; 4]], width: u32) -> f32 {
    rrefine::mip_peak(rgba, width as usize, || false).unwrap()
}

fn probe(cases: &[Case], hdr: bool, mip_peak: f32, target: IspcTarget) -> Vec<Bc6hRefineProbe> {
    let (rgba, width) = band(cases);
    let dec: Vec<_> = cases.iter().map(|c| c.dec).collect();
    let qmask: Vec<_> = cases.iter().map(|c| c.qmask).collect();
    let value: Option<Vec<_>> = cases.iter().map(|c| c.value_src).collect();
    assert!(
        value.is_some() || cases.iter().all(|c| c.value_src.is_none()),
        "every case of a probe has a value source, or none has"
    );
    bc6h_metric_probe_on(
        &rgba,
        width,
        Bc6hMetricProbeInputs {
            dec: &dec,
            value_src: value.as_deref(),
            tones: hdr.then(tone_table),
            qmask: &qmask,
            mip_peak,
        },
        target,
    )
}

/// What `rrefine`'s oracles give for `case`.
fn expected(case: &Case, hdr: bool, mip_peak: f32) -> Bc6hRefineProbe {
    let value = case.value_src.map_or(0, |src| value_error(&src, &case.dec));
    let (floor, max_floor) = guard_floors(&case.src, &case.dec, case.qmask, mip_peak);
    Bc6hRefineProbe {
        value_err: [value as u64, (value >> 64) as u64],
        hdr_err: if hdr {
            hdr_error(&case.src, &case.dec)
        } else {
            0.0
        },
        floor,
        max_floor,
        status: 0,
        repacked: [0; 16],
    }
}

type Bits = ([u64; 2], u64, [u32; 16], u32, u32, [u8; 16]);

fn bits(p: &Bc6hRefineProbe) -> Bits {
    (
        p.value_err,
        p.hdr_err.to_bits(),
        p.floor.map(f32::to_bits),
        p.max_floor.to_bits(),
        p.status,
        p.repacked,
    )
}

/// The largest relative difference between the probe's numbers and the oracle's (0 when every one is equal), so a
/// mismatch report says how far a path is off.
fn max_rel_diff(got: &Bc6hRefineProbe, want: &Bc6hRefineProbe) -> f64 {
    // The u128 difference is taken before f64, which would round both errors first.
    let value = rel_err(probe_value(got), probe_value(want));
    let pairs = [(got.hdr_err, want.hdr_err)]
        .into_iter()
        .chain(
            got.floor
                .iter()
                .zip(&want.floor)
                .map(|(&g, &w)| (f64::from(g), f64::from(w))),
        )
        .chain([(f64::from(got.max_floor), f64::from(want.max_floor))]);
    pairs
        .map(|(g, w)| {
            if g == w {
                0.0
            } else {
                (g - w).abs() / w.abs().max(f64::MIN_POSITIVE)
            }
        })
        .fold(value, f64::max)
}

fn probe_value(p: &Bc6hRefineProbe) -> u128 {
    u128::from(p.value_err[1]) << 64 | u128::from(p.value_err[0])
}

/// `|got - want| / want` of two Grid value errors, the difference taken exactly; 0 when equal.
fn rel_err(got: u128, want: u128) -> f64 {
    if got == want {
        0.0
    } else {
        got.abs_diff(want) as f64 / (want as f64).max(f64::MIN_POSITIVE)
    }
}

/// Probes every case on every path, alone with its block's own peak and in bands of 37 blocks (not a lane multiple)
/// with the band's peak, and panics listing the mismatches after all paths ran.
fn check(test: &str, cases: &[Case], hdr: bool) {
    assert!(!cases.is_empty());
    let mut failures = Vec::new();
    for target in paths() {
        let (mut checked, mut mismatches, mut max_rel) = (0, 0, 0.0_f64);
        let alone = cases.iter().map(|case| {
            let (rgba, width) = band(std::slice::from_ref(case));
            (std::slice::from_ref(case), mip_peak(&rgba, width))
        });
        let banded = cases.chunks(37).map(|chunk| {
            let (rgba, width) = band(chunk);
            (chunk, mip_peak(&rgba, width))
        });
        for (chunk, peak) in alone.chain(banded) {
            for (i, (case, got)) in chunk
                .iter()
                .zip(probe(chunk, hdr, peak, target))
                .enumerate()
            {
                checked += 1;
                let want = expected(case, hdr, peak);
                if bits(&got) != bits(&want) {
                    mismatches += 1;
                    max_rel = max_rel.max(max_rel_diff(&got, &want));
                    if failures.len() < 8 {
                        failures.push(format!(
                            "{target:?} block {i} of {}: got {got:?}, want {want:?}",
                            chunk.len()
                        ));
                    }
                }
            }
        }
        println!(
            "PARITY {test} {} blocks={checked} mismatches={mismatches} max_rel_diff={max_rel:e}",
            target.name()
        );
    }
    assert!(failures.is_empty(), "{test}: {failures:#?}");
}

fn widened(src: &[Rgb; 16]) -> [f32; 48] {
    value_grid_source(&src.map(|rgb| rgb.map(h2f))).expect("widened halves lie on the value grid")
}

fn generated_case(seed: u32) -> Case {
    let (base, src) = generated(seed);
    Case {
        src,
        dec: decode_block(&base).expect("generated bases unpack"),
        value_src: Some(widened(&src)),
        qmask: peak_qmask(&src),
    }
}

#[test]
fn the_metric_probe_matches_rust_on_generated_blocks() {
    let mut cases: Vec<_> = (0..4096).map(generated_case).collect();
    // Generated sources have no qualifying texel (peak_qmask is 0), so the same blocks also run with assorted masks.
    cases.extend((0..4096).map(|seed| Case {
        qmask: (seed as u16).wrapping_mul(0x9e37),
        ..generated_case(seed)
    }));
    check("generated", &cases, true);
}

/// One texel channel of value source `src` against decode half `dec`; every other value equals its decode (0).
fn one_channel(src: f32, src_half: u16, dec: u16) -> Case {
    let mut case = Case {
        src: [[0; 3]; 16],
        dec: [[0; 3]; 16],
        value_src: Some([0.0; 48]),
        qmask: 0,
    };
    case.src[5][1] = src_half;
    case.dec[5][1] = dec;
    case.value_src.as_mut().unwrap()[3 * 5 + 1] = src;
    case
}

fn value_err(case: &Case, target: IspcTarget) -> [u64; 2] {
    probe(std::slice::from_ref(case), false, 1.0, target)[0].value_err
}

#[test]
fn the_value_metric_shifts_both_ways() {
    let tiny = h2f(0x0001) * 255.0;
    // Hand values: half 0x0001 is 2^-24, so the difference is 255 * 2^-24 = 0xFF0000 * 2^-40 with biased exponent 110,
    // which is 0xFF0000 >> 8 = 65,280 units of 2^-32, squared 4,261,478,400.
    let shifted_right = [
        one_channel(tiny, 0x0001, 0x0000),
        one_channel(0.0, 0x0000, 0x0001),
    ];
    // Hand values: 3 * 2^-11, 3 * 2^-10 and 3 * 2^-9 have biased exponents 117, 118 and 119 (a right shift, none and a
    // left shift) and are 3 * 2^21, 3 * 2^22 and 3 * 2^23 units, squared 9 * 2^42, 9 * 2^44 and 9 * 2^46.
    let scaled = [
        (3.0 * 2f32.powi(-11), 39_582_418_599_936),
        (3.0 * 2f32.powi(-10), 158_329_674_399_744),
        (3.0 * 2f32.powi(-9), 633_318_697_598_976),
    ];
    for target in paths() {
        for case in &shifted_right {
            assert_eq!(value_err(case, target), [4_261_478_400, 0], "{target:?}");
        }
        assert_eq!(
            value_err(&one_channel(tiny, 0x0001, 0x0001), target),
            [0, 0],
            "{target:?}: a zero difference"
        );
        for &(src, square) in &scaled {
            assert_eq!(
                value_err(&one_channel(src, 0, 0), target),
                [square, 0],
                "{target:?}: {src}"
            );
        }
    }
    let mut cases: Vec<_> = shifted_right.into();
    cases.push(one_channel(tiny, 0x0001, 0x0001));
    cases.extend(scaled.map(|(src, _)| one_channel(src, 0, 0)));
    check("shifts", &cases, false);
}

#[test]
fn the_value_metric_is_exact_at_the_largest_difference() {
    // Hand value: 65504 * 255 = 16,703,520, exact in f32, the largest scaled source; 0x7BFF is 65504.
    let case = Case {
        src: [[0x7bff; 3]; 16],
        dec: [[0; 3]; 16],
        value_src: Some([16_703_520.0; 48]),
        qmask: 0,
    };
    for target in paths() {
        // Hand value: 48 x 16,703,520^2 x 2^64, the high word holding 48 x 16,703,520^2.
        assert_eq!(
            value_err(&case, target),
            [0, 13_392_363_858_739_200],
            "{target:?}"
        );
    }
    check("largest", &[case], false);
}

#[test]
fn the_value_metric_rounds_the_difference_to_f32() {
    // Hand values: 255 - 255 * 2^-24 rounds in f32 (spacing 2^-16 at 255) to 255 - 2^-16, which is
    // 255 * 2^32 - 2^16 = 1,095,216,594,944 units of 2^-32; the exact (f64) difference would give 255 * 2^32 - 255 * 2^8 =
    // 1,095,216,595,200. Half 0x5BF8 is 255.0.
    let units: u128 = 1_095_216_594_944;
    let exact = (255.0_f64 - f64::from(h2f(0x0001)) * 255.0) * 2f64.powi(32);
    assert_eq!(exact, 1_095_216_595_200.0);
    let square = units * units;
    let case = one_channel(255.0, 0x5bf8, 0x0001);
    for target in paths() {
        assert_eq!(
            value_err(&case, target),
            [square as u64, (square >> 64) as u64],
            "{target:?}"
        );
    }
    check("rounding", &[case], false);
}

/// `hdr_error` with every product fused into its sum, as FMA contraction would compute it.
fn fused_hdr(src: &[Rgb; 16], dec: &[Rgb; 16]) -> f64 {
    let tones = tone_table();
    let mut block = 0.0;
    for (s, d) in src.iter().zip(dec) {
        let mut texel = 0.0_f64;
        for x in 0..13 {
            for c in 0..3 {
                let diff = tones[usize::from(s[c])][x] - tones[usize::from(d[c])][x];
                texel = diff.mul_add(diff, texel);
            }
        }
        block += texel;
    }
    block
}

#[test]
fn the_hdr_sum_matches_rust_where_fusion_would_differ() {
    let cases: Vec<_> = (0..1 << 16)
        .map(generated_case)
        .filter(|c| fused_hdr(&c.src, &c.dec).to_bits() != hdr_error(&c.src, &c.dec).to_bits())
        .map(|c| Case {
            value_src: None,
            ..c
        })
        .take(256)
        .collect();
    assert_eq!(cases.len(), 256, "too few fusion witnesses");
    check("hdr-fusion", &cases, true);
}

fn lum([r, g, b]: Rgb) -> f32 {
    0.2126_f32 * h2f(r) + 0.7152_f32 * h2f(g) + 0.0722_f32 * h2f(b)
}

/// `lum` with both products after the first fused into the sum, as FMA contraction would compute it.
fn fused_lum([r, g, b]: Rgb) -> f32 {
    0.0722_f32.mul_add(h2f(b), 0.7152_f32.mul_add(h2f(g), 0.2126_f32 * h2f(r)))
}

/// Whether a fused `lum` changes a qualifying texel's floor (taken from the decode where it is the lower), and whether
/// it changes the max floor.
fn fusion_changes_floors(case: &Case, mip_peak: f32) -> (bool, bool) {
    let (floor, max_floor) = guard_floors(&case.src, &case.dec, case.qmask, mip_peak);
    let mut peak = 0.0_f32;
    let mut floor_changed = false;
    for t in 0..16 {
        let base = fused_lum(case.dec[t]);
        peak = peak.max(base);
        let fused = if case.qmask & (1 << t) != 0 {
            base.min(fused_lum(case.src[t]))
        } else {
            0.0
        };
        floor_changed |=
            lum(case.dec[t]) < lum(case.src[t]) && fused.to_bits() != floor[t].to_bits();
    }
    (
        floor_changed,
        peak.min(mip_peak).to_bits() != max_floor.to_bits(),
    )
}

#[test]
fn the_guard_floor_matches_rust_where_fusion_would_differ() {
    let (mut floors, mut maxes) = (0, 0);
    let cases: Vec<_> = (0..1 << 16)
        .map(|seed| Case {
            value_src: None,
            // Alternate texels qualify, so the floors of both kinds of texel are checked.
            qmask: 0xa5a5,
            ..generated_case(seed)
        })
        .filter(|c| {
            let (rgba, width) = band(std::slice::from_ref(c));
            let (floor, max) = fusion_changes_floors(c, mip_peak(&rgba, width));
            floors += usize::from(floor);
            maxes += usize::from(max);
            floor || max
        })
        .take(64)
        .collect();
    assert_eq!(cases.len(), 64, "too few fusion witnesses");
    assert!(
        floors > 0 && maxes > 0,
        "{floors} floor and {maxes} max floor witnesses"
    );
    // Without tones, so a fused HDR sum cannot fail this test.
    check("floor-fusion", &cases, false);
}

/// `hdr_error` summing each texel channel by channel (channels outer), and with the 16 texel errors folded pairwise.
fn other_associations(src: &[Rgb; 16], dec: &[Rgb; 16]) -> (f64, f64) {
    let tones = tone_table();
    let mut channel_major = 0.0;
    let mut texels = [0.0_f64; 16];
    for (t, (s, d)) in src.iter().zip(dec).enumerate() {
        let mut texel = 0.0;
        for c in 0..3 {
            for x in 0..13 {
                let diff = tones[usize::from(s[c])][x] - tones[usize::from(d[c])][x];
                texel += diff * diff;
            }
        }
        channel_major += texel;
        texels[t] = hdr_error(&one_texel(*s), &one_texel(*d));
    }
    let mut pairwise = texels.to_vec();
    while pairwise.len() > 1 {
        pairwise = pairwise.chunks(2).map(|p| p[0] + p[1]).collect();
    }
    (channel_major, pairwise[0])
}

/// A block whose texel 0 is `rgb` and whose other texels are black, so its HDR error is texel 0's.
fn one_texel(rgb: Rgb) -> [Rgb; 16] {
    let mut block = [[0; 3]; 16];
    block[0] = rgb;
    block
}

#[test]
fn the_hdr_sum_keeps_rust_association() {
    let (mut channels, mut pairs) = (0, 0);
    let mut witness = |src: [Rgb; 16], dec: [Rgb; 16]| {
        let rust = hdr_error(&src, &dec).to_bits();
        let (channel_major, pairwise) = other_associations(&src, &dec);
        let (channel, pair) = (channel_major.to_bits() != rust, pairwise.to_bits() != rust);
        channels += usize::from(channel);
        pairs += usize::from(pair);
        (channel || pair).then_some(Case {
            src,
            dec,
            value_src: None,
            qmask: 0,
        })
    };
    let mut cases: Vec<_> = association_blocks()
        .into_iter()
        .filter_map(|(src, dec)| witness(src, dec))
        .collect();
    let from_association = cases.len();
    cases.extend(
        (0..1 << 16)
            .filter_map(|seed| {
                let c = generated_case(seed);
                witness(c.src, c.dec)
            })
            .take(64),
    );
    assert!(
        from_association > 0 && cases.len() == from_association + 64,
        "{from_association} association and {} generated witnesses",
        cases.len() - from_association
    );
    assert!(
        channels > 0 && pairs > 0,
        "{channels} channel-order and {pairs} pairwise witnesses"
    );
    check("association", &cases, true);
}

/// The block's decode by `bcdec_rs`, an independent decoder, so a layout error shared by `rrefine`'s and the kernel's
/// tables still fails.
fn bcdec(base: &[u8; 16]) -> [Rgb; 16] {
    let mut h = [0u16; 48];
    bcdec_rs::bc6h_half(base, &mut h, 12, false);
    std::array::from_fn(|t| [h[3 * t], h[3 * t + 1], h[3 * t + 2]])
}

/// Hand values (`rrefine` block.rs `BlockError::ReservedMode`): the four reserved five-bit mode fields.
const RESERVED_FIELDS: [u8; 4] = [0b10011, 0b10111, 0b11011, 0b11111];

fn reserved(base: &[u8; 16]) -> bool {
    RESERVED_FIELDS.contains(&(base[0] & 0x1f))
}

/// Source halves up to `0x7BFF` from a seed, so a block's decode differs from its source on nearly every texel.
fn noise(seed: u64) -> [Rgb; 16] {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    std::array::from_fn(|_| {
        std::array::from_fn(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((state >> 33) % 0x7c00) as u16
        })
    })
}

#[derive(Clone, Copy, Debug)]
enum Route {
    Value,
    Peak,
}

struct Block {
    base: [u8; 16],
    src: [Rgb; 16],
    /// `peak_qmask(src)`, the mask production passes and `rrefine`'s MaxPeak search derives itself.
    qmask: u16,
    /// Value route only: leave the block.
    keep: bool,
}

fn block(base: [u8; 16], seed: u64) -> Block {
    let src = noise(seed);
    Block {
        base,
        src,
        qmask: peak_qmask(&src),
        keep: false,
    }
}

/// `blocks` refined as one band on `route` (the peak route against `mip_peak`) with item mask `items`: the band's
/// blocks after the call and the probe.
fn refine(
    blocks: &[Block],
    route: Route,
    mip_peak: f32,
    items: u32,
    target: IspcTarget,
) -> (Vec<[u8; 16]>, Vec<Bc6hRefineProbe>) {
    let no_repick = vec![true; blocks.len()];
    refine_in(
        blocks,
        route,
        mip_peak,
        items,
        target,
        &no_repick,
        Bc6hBandOrder::Grouped,
    )
}

/// `refine` with these re-pick flags and the blocks handed to the kernel in `order`.
fn refine_in(
    blocks: &[Block],
    route: Route,
    mip_peak: f32,
    items: u32,
    target: IspcTarget,
    no_repick: &[bool],
    order: Bc6hBandOrder,
) -> (Vec<[u8; 16]>, Vec<Bc6hRefineProbe>) {
    let srcs: Vec<_> = blocks.iter().map(|b| b.src).collect();
    let (rgba, width) = band_of(&srcs);
    let mut out: Vec<u8> = blocks.iter().flat_map(|b| b.base).collect();
    let value_src: Vec<_> = srcs.iter().map(widened).collect();
    let keep: Vec<_> = blocks.iter().map(|b| b.keep).collect();
    let qmask: Vec<_> = blocks.iter().map(|b| b.qmask).collect();
    let refine = match route {
        Route::Value => Bc6hRefine::Value {
            src: &value_src,
            keep: &keep,
            no_repick,
        },
        Route::Peak => Bc6hRefine::Peak {
            tones: tone_table(),
            mip_peak,
            qmask: &qmask,
            no_repick,
        },
    };
    let probe =
        bc6h_refine_band_probe_order_on(&rgba, width, &mut out, refine, items, target, order);
    (out.as_chunks::<16>().0.to_vec(), probe)
}

fn split(value: u128) -> [u64; 2] {
    [value as u64, (value >> 64) as u64]
}

/// Stored RGB of a block of halves: the value route's source before half rounding.
fn stored(src: &[Rgb; 16]) -> [[f32; 3]; 16] {
    src.map(|rgb| rgb.map(h2f))
}

/// The item mask `rrefine` searches a block with: `items` without the re-pick when the block skips it (flag bit 1).
fn block_items(items: u32, no_repick: bool) -> u32 {
    if no_repick {
        items & !ITEM_REPICK
    } else {
        items
    }
}

/// What the kernel writes for `block` on `route` with item mask `items` and its re-pick flag, and its probe, from the
/// oracles on `bcdec`'s decode: a kept block (value route) is left with an all-zero probe, a reserved one is left with
/// status 1 and the rest zero. On the value route the kernel reads the joint and re-pick bits (0x18) of `items` and
/// writes `rrefine`'s value search; on the peak route it reads the neighbour, joint and re-pick bits (0x1A) and writes
/// `rrefine`'s MaxPeak search.
fn expected_block(
    block: &Block,
    route: Route,
    mip_peak: f32,
    items: u32,
    no_repick: bool,
) -> ([u8; 16], Bc6hRefineProbe) {
    let items = block_items(items, no_repick);
    if block.keep && matches!(route, Route::Value) {
        return (block.base, Bc6hRefineProbe::default());
    }
    if reserved(&block.base) {
        let probe = Bc6hRefineProbe {
            status: 1,
            ..Bc6hRefineProbe::default()
        };
        return (block.base, probe);
    }
    match route {
        Route::Value => {
            let written = refine_value_block_items(
                &stored(&block.src),
                &block.base,
                items & (ITEM_JOINT | ITEM_REPICK),
            );
            let value = value_error(&widened(&block.src), &bcdec(&written));
            let probe = Bc6hRefineProbe {
                value_err: split(value),
                repacked: block.base,
                ..Bc6hRefineProbe::default()
            };
            (written, probe)
        }
        Route::Peak => {
            let written = refine_hdr_block_items(
                &block.src,
                &block.base,
                mip_peak,
                items & (ITEM_NEIGH | ITEM_JOINT | ITEM_REPICK),
            );
            (
                written,
                peak_probe(&block.src, &block.base, &written, mip_peak),
            )
        }
    }
}

/// The peak route's probe of `written` for a base that unpacks: the HDR error of the block written, and the guard
/// floors admission used (of the base's decode, for `peak_qmask(src)`).
fn peak_probe(
    src: &[Rgb; 16],
    base: &[u8; 16],
    written: &[u8; 16],
    mip_peak: f32,
) -> Bc6hRefineProbe {
    let (floor, max_floor) = guard_floors(src, &bcdec(base), peak_qmask(src), mip_peak);
    Bc6hRefineProbe {
        hdr_err: hdr_error(src, &bcdec(written)),
        floor,
        max_floor,
        repacked: *base,
        ..Bc6hRefineProbe::default()
    }
}

/// Item masks a band of the block-model tests runs with, in turn.
const ITEMS: [u32; 5] = [0x08, 0x0a, 0x18, 0x1a, 0xff];

/// The block-model tests' re-pick flags: every other block of a band skips the re-pick.
fn alternate(n: usize) -> Vec<bool> {
    (0..n).map(|k| k % 2 == 1).collect()
}

/// Refines `blocks` in bands of `per_band` on both routes and every path, the peak route against each band's own peak
/// and every other block skipping the re-pick, and panics listing the blocks whose bytes or probe differ from
/// `expected_block`, after all ran.
fn check_model(test: &str, blocks: &[Block], per_band: usize) {
    let mut failures = Vec::new();
    // The oracle once per band and route (the expectation is the same on every path).
    let bands: Vec<_> = blocks
        .chunks(per_band)
        .enumerate()
        .map(|(i, chunk)| {
            let (rgba, width) = band_of(&chunk.iter().map(|b| b.src).collect::<Vec<_>>());
            let peak = mip_peak(&rgba, width);
            let items = ITEMS[i % ITEMS.len()];
            let no_repick = alternate(chunk.len());
            let want = [Route::Value, Route::Peak].map(|route| -> Vec<_> {
                chunk
                    .iter()
                    .zip(&no_repick)
                    .map(|(b, &n)| expected_block(b, route, peak, items, n))
                    .collect()
            });
            (chunk, peak, items, no_repick, want)
        })
        .collect();
    for target in paths() {
        for (r, route) in [Route::Value, Route::Peak].into_iter().enumerate() {
            let mut mismatches = 0;
            for (i, (chunk, peak, items, no_repick, want)) in bands.iter().enumerate() {
                let (peak, items) = (*peak, *items);
                let order = Bc6hBandOrder::Grouped;
                let (out, probe) = refine_in(chunk, route, peak, items, target, no_repick, order);
                for (k, b) in chunk.iter().enumerate() {
                    let (want_out, want) = want[r][k];
                    if out[k] != want_out || bits(&probe[k]) != bits(&want) {
                        mismatches += 1;
                        if failures.len() < 8 {
                            failures.push(format!(
                                "{target:?} {route:?} band {i} block {k} items {items:#x}: base {:?} out {:?} want \
                                 {want_out:?}, got {:?}, want {want:?}",
                                b.base, out[k], probe[k]
                            ));
                        }
                    }
                }
            }
            println!(
                "REFINE {test} {route:?} {} blocks={} mismatches={mismatches}",
                target.name(),
                blocks.len()
            );
        }
    }
    assert!(failures.is_empty(), "{test}: {failures:#?}");
}

#[test]
fn the_model_repacks_and_decodes_every_mode() {
    let blocks: Vec<_> = (0..14u8)
        .flat_map(|mode| {
            (0..512u64)
                .map(move |seed| block(random_block(seed, mode), seed * 14 + u64::from(mode)))
        })
        .collect();
    // The peak route's admission has qualifying texels to guard.
    let guarded = blocks.iter().filter(|b| b.qmask != 0).count();
    println!(
        "GUARD every-mode qmask_nonzero={guarded} of {}",
        blocks.len()
    );
    assert!(guarded > 0);
    check_model("every-mode", &blocks, 16);
}

#[test]
fn a_reserved_mode_is_reported_and_kept() {
    let mut blocks = Vec::new();
    for (k, field) in RESERVED_FIELDS.into_iter().enumerate() {
        for seed in 0..4u64 {
            let s = 4 * seed + k as u64;
            let mut base = random_block(s + 1, (s % 14) as u8);
            base[0] = (base[0] & !0x1f) | field;
            blocks.push(block(base, 100 + s));
            // A block that unpacks beside it in the same band.
            blocks.push(block(random_block(s + 50, ((s + 5) % 14) as u8), 200 + s));
        }
    }
    assert_eq!(blocks.iter().filter(|b| reserved(&b.base)).count(), 16);
    check_model("reserved", &blocks, 16);
}

/// A block both kept and in a reserved mode is left with an all-zero report (status 0: keep wins), beside a reserved
/// block that is not kept (status 1). A pin of the export's order (plan Task 5 addendum from the Task 3 review).
#[test]
fn a_kept_reserved_block_reports_status_0() {
    let mut base = random_block(11, 3);
    base[0] = (base[0] & !0x1f) | RESERVED_FIELDS[0];
    assert!(reserved(&base));
    let blocks = [
        Block {
            keep: true,
            ..block(base, 11)
        },
        block(base, 12),
    ];
    for target in paths() {
        let (out, probe) = refine(&blocks, Route::Value, 0.0, 0x08, target);
        assert_eq!(out, [base; 2], "{target:?}");
        assert!(
            bits(&probe[0]) == bits(&Bc6hRefineProbe::default()),
            "{target:?}: {:?}",
            probe[0]
        );
        assert_eq!(probe[1].status, 1, "{target:?}");
    }
}

#[test]
fn a_kept_block_is_left_unscored() {
    let blocks: Vec<_> = (0..16u64)
        .map(|seed| Block {
            keep: seed % 3 == 1,
            ..block(random_block(seed + 300, (seed % 14) as u8), 300 + seed)
        })
        .collect();
    // Only the value route has keep flags; on the peak route every block is scored.
    check_model("keep", &blocks, 16);
}

#[test]
fn a_band_of_mixed_regions_matches_block_by_block() {
    // Alternating two-region (0..10) and one-region (10..14) modes.
    let blocks: Vec<_> = (0..16u64)
        .map(|b| {
            let mode = if b % 2 == 0 {
                b / 2 % 10
            } else {
                10 + b / 2 % 4
            } as u8;
            block(random_block(7000 + b, mode), 7000 + b)
        })
        .collect();
    let (rgba, width) = band_of(&blocks.iter().map(|b| b.src).collect::<Vec<_>>());
    // One peak for every call, so the singles and the bands see the same guard inputs.
    let peak = mip_peak(&rgba, width);
    let mut failures = Vec::new();
    for target in paths() {
        for (route, items) in [(Route::Value, 0x08), (Route::Peak, 0x0a)] {
            let singles: Vec<_> = blocks
                .iter()
                .map(|b| refine(std::slice::from_ref(b), route, peak, items, target))
                .collect();
            for (k, (b, (out, probe))) in blocks.iter().zip(&singles).enumerate() {
                let (want_out, want) = expected_block(b, route, peak, items, true);
                if out[0] != want_out || bits(&probe[0]) != bits(&want) {
                    failures.push(format!(
                        "{target:?} {route:?} single {k}: got {:?}, want {want:?}",
                        probe[0]
                    ));
                }
            }
            // Widths 8, 12 and 64.
            for per_band in [2, 3, 16] {
                for (c, chunk) in blocks.chunks(per_band).enumerate() {
                    let (out, probe) = refine(chunk, route, peak, items, target);
                    for k in 0..chunk.len() {
                        let (single_out, single_probe) = &singles[c * per_band + k];
                        if out[k] != single_out[0] || bits(&probe[k]) != bits(&single_probe[0]) {
                            failures.push(format!(
                                "{target:?} {route:?} band of {per_band}, block {} differs from its single call",
                                c * per_band + k
                            ));
                        }
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// The first `random_block` of a two-region `mode` whose partition (`rrefine`'s unpack) is `part`, from seed `from`.
fn block_with_part(mode: u8, part: u8, from: u64) -> [u8; 16] {
    (from..from + 100_000)
        .map(|seed| random_block(seed, mode))
        .find(|b| regions_and_part(b) == Some((2, part)))
        .expect("a block with the partition")
}

#[test]
fn the_group_key_reads_mode_and_partition() {
    let mut drawn = [false; 32];
    for mode in 0..14u8 {
        for seed in 0..512u64 {
            let base = random_block(seed, mode);
            let (regions, part) = regions_and_part(&base).expect("a random block unpacks");
            if regions == 2 {
                drawn[usize::from(part)] = true;
            }
            for no_repick in [false, true] {
                let want = 34 * u8::from(no_repick) + if regions == 1 { 0 } else { 1 + part };
                let got = bc6h_band_key(&base, false, no_repick);
                assert_eq!(got, want, "mode {mode} seed {seed} no_repick {no_repick}");
                let kept = bc6h_band_key(&base, true, no_repick);
                assert_eq!(
                    kept, 67,
                    "kept, mode {mode} seed {seed} no_repick {no_repick}"
                );
            }
        }
    }
    assert!(drawn.iter().all(|&d| d), "a partition was never drawn");
    for field in RESERVED_FIELDS {
        for seed in 0..512u64 {
            let mut base = random_block(seed, (seed % 14) as u8);
            base[0] = (base[0] & !0x1f) | field;
            assert_eq!(regions_and_part(&base), None);
            for (keep, no_repick) in [(false, false), (false, true), (true, false), (true, true)] {
                let got = bc6h_band_key(&base, keep, no_repick);
                assert_eq!(got, 67, "field {field:#07b} seed {seed}");
            }
        }
    }
    // Hand values (plan Task 5c).
    let two = block_with_part(0, 31, 0);
    let one = random_block(1, 10);
    assert_eq!(
        [false, true].map(|n| bc6h_band_key(&two, false, n)),
        [32, 66]
    );
    assert_eq!(
        [false, true].map(|n| bc6h_band_key(&one, false, n)),
        [0, 34]
    );
    assert_eq!(
        [false, true].map(|n| bc6h_band_key(&two, true, n)),
        [67, 67]
    );
    assert_eq!(
        [false, true].map(|n| bc6h_band_key(&one, true, n)),
        [67, 67]
    );
}

/// Two-region partition 4, one-region, two-region partition 4, one-region (kept in the tests), one-region.
fn five_blocks() -> Vec<u8> {
    [
        block_with_part(0, 4, 0),
        random_block(2, 10),
        block_with_part(3, 4, 0),
        random_block(4, 11),
        random_block(5, 13),
    ]
    .concat()
}

#[test]
fn the_band_order_is_a_stable_counting_sort() {
    let blocks = five_blocks();
    let keep = [false, false, false, true, false];
    let no_repick = [false; 5];
    let keys: Vec<_> = (0..5)
        .map(|b| {
            let base = blocks[16 * b..16 * b + 16].try_into().unwrap();
            bc6h_band_key(base, keep[b], no_repick[b])
        })
        .collect();
    assert_eq!(keys, [5, 0, 5, 67, 0]);
    // Hand value.
    assert_eq!(bc6h_band_order(&blocks, &keep, &no_repick), [1, 4, 0, 2, 3]);
}

#[test]
fn the_flags_follow_their_blocks() {
    let blocks = five_blocks();
    let keep = [false, false, false, true, false];
    let no_repick = [false, true, true, false, false];
    // Hand values: block 4 (key 0), block 0 (key 5), block 1 (key 34, bit 1), block 2 (key 39, bit 1), block 3 (kept,
    // bit 0).
    assert_eq!(bc6h_band_order(&blocks, &keep, &no_repick), [4, 0, 1, 2, 3]);
    assert_eq!(
        bc6h_band_permuted_flags(&blocks, &keep, &no_repick),
        [0, 0, 2, 2, 1]
    );
}

/// A band of `n` blocks mixing one- and two-region modes, partitions, reserved fields, kept blocks (value route only)
/// and both re-pick flags; its first two blocks already swap under grouping. Returns the blocks and the re-pick flags.
fn mixed_band(n: usize) -> (Vec<Block>, Vec<bool>) {
    const MODES: [u8; 14] = [3, 12, 7, 10, 0, 13, 5, 11, 1, 9, 2, 8, 4, 6];
    let blocks = (0..n)
        .map(|i| {
            let seed = 9000 + i as u64;
            let mut base = random_block(seed, MODES[i % 14]);
            if i % 7 == 3 {
                base[0] = (base[0] & !0x1f) | RESERVED_FIELDS[i / 7 % 4];
            }
            Block {
                keep: i % 5 == 4,
                ..block(base, seed)
            }
        })
        .collect();
    (blocks, (0..n).map(|i| i % 3 != 1).collect())
}

/// Widths 4, 8, 12, 64 and 260 in blocks (260 is not a whole number of gangs on any path).
const GUARD_BLOCKS: [usize; 5] = [1, 2, 3, 16, 65];

/// The guard below compares something: on every band of two or more blocks, on both routes, grouping moves blocks.
#[test]
fn the_guard_bands_change_order_under_grouping() {
    for n in GUARD_BLOCKS.into_iter().filter(|&n| n > 1) {
        let (blocks, no_repick) = mixed_band(n);
        let bases: Vec<u8> = blocks.iter().flat_map(|b| b.base).collect();
        for value_route in [true, false] {
            let keep: Vec<_> = blocks.iter().map(|b| b.keep && value_route).collect();
            let order = bc6h_band_order(&bases, &keep, &no_repick);
            let moved = (0..n).filter(|&k| order[k] as usize != k).count();
            println!("ORDER blocks={n} value_route={value_route} moved={moved}");
            assert!(
                moved > 0,
                "{n} blocks, value route {value_route}: grouping moves no block"
            );
        }
    }
}

#[test]
fn grouped_and_raster_orders_write_the_same_bytes_and_probes() {
    let mut failures = Vec::new();
    for n in GUARD_BLOCKS {
        let (blocks, no_repick) = mixed_band(n);
        let (rgba, width) = band_of(&blocks.iter().map(|b| b.src).collect::<Vec<_>>());
        let peak = mip_peak(&rgba, width);
        for (route, items) in [(Route::Value, 0x08), (Route::Peak, 0x0a)] {
            for target in paths() {
                let run = |order| refine_in(&blocks, route, peak, items, target, &no_repick, order);
                let (grouped_out, grouped) = run(Bc6hBandOrder::Grouped);
                let (raster_out, raster) = run(Bc6hBandOrder::Raster);
                let mut mismatches = 0;
                for k in 0..n {
                    if grouped_out[k] != raster_out[k] || bits(&grouped[k]) != bits(&raster[k]) {
                        mismatches += 1;
                        if failures.len() < 8 {
                            failures.push(format!(
                                "{target:?} {route:?} width {width} block {k}: grouped {:?} {:?}, raster {:?} {:?}",
                                grouped_out[k], grouped[k], raster_out[k], raster[k]
                            ));
                        }
                    }
                }
                println!(
                    "REFINE grouped-vs-raster {route:?} {} width={width} blocks={n} mismatches={mismatches}",
                    target.name()
                );
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn the_production_entry_writes_the_expected_blocks() {
    // The entry the engine calls, without a probe, on a band of mixed modes with a reserved block and a kept one, every
    // other block skipping the re-pick, on both routes and both item sets: the value route writes rrefine's value
    // search, the peak route its MaxPeak search, each with the re-pick under MaxRepick.
    let mut blocks: Vec<_> = (0..14u64)
        .map(|mode| block(random_block(9000 + mode, mode as u8), 9000 + mode))
        .collect();
    blocks[3].base[0] = (blocks[3].base[0] & !0x1f) | RESERVED_FIELDS[2];
    blocks[6].keep = true;
    let srcs: Vec<_> = blocks.iter().map(|b| b.src).collect();
    let (rgba, width) = band_of(&srcs);
    let peak = mip_peak(&rgba, width);
    let value_src: Vec<_> = srcs.iter().map(widened).collect();
    let keep: Vec<_> = blocks.iter().map(|b| b.keep).collect();
    let qmask: Vec<_> = blocks.iter().map(|b| b.qmask).collect();
    let no_repick = alternate(blocks.len());
    let base: Vec<u8> = blocks.iter().flat_map(|b| b.base).collect();
    for target in paths() {
        let mut written = Vec::new();
        for items in [Bc6hRefineItems::Max, Bc6hRefineItems::MaxRepick] {
            for refine in [
                Bc6hRefine::Value {
                    src: &value_src,
                    keep: &keep,
                    no_repick: &no_repick,
                },
                Bc6hRefine::Peak {
                    tones: tone_table(),
                    mip_peak: peak,
                    qmask: &qmask,
                    no_repick: &no_repick,
                },
            ] {
                let mut out = base.clone();
                bc6h_refine_band_on(&rgba, width, &mut out, refine, items, target);
                let route = match refine {
                    Bc6hRefine::Value { .. } => Route::Value,
                    Bc6hRefine::Peak { .. } => Route::Peak,
                };
                // Hand values (plan D3): the kernel masks of Max and MaxRepick.
                let mask = match (route, items) {
                    (Route::Value, Bc6hRefineItems::Max) => 0x08,
                    (Route::Peak, Bc6hRefineItems::Max) => 0x0a,
                    (Route::Value, Bc6hRefineItems::MaxRepick) => 0x18,
                    (Route::Peak, Bc6hRefineItems::MaxRepick) => 0x1a,
                };
                let want: Vec<u8> = blocks
                    .iter()
                    .zip(&no_repick)
                    .flat_map(|(b, &n)| expected_block(b, route, peak, mask, n).0)
                    .collect();
                assert_eq!(out, want, "{target:?} {items:?} {route:?}");
                assert_ne!(
                    out, base,
                    "{target:?} {items:?} {route:?}: the route moves a block"
                );
                written.push(out);
            }
        }
        // MaxRepick re-picks a block on each route: [value Max, peak Max, value MaxRepick, peak MaxRepick].
        assert_ne!(
            written[0], written[2],
            "{target:?}: no value block re-picked"
        );
        assert_ne!(
            written[1], written[3],
            "{target:?}: no peak block re-picked"
        );
    }
}

/// A MaxValue block: its base and its stored RGB (the source before half rounding).
#[derive(Clone, Copy)]
struct ValueBlock {
    base: [u8; 16],
    src: [[f32; 3]; 16],
}

impl ValueBlock {
    fn of_halves(base: [u8; 16], src: &[Rgb; 16]) -> Self {
        ValueBlock {
            base,
            src: stored(src),
        }
    }

    fn of_case(case: &ValueCase) -> Self {
        ValueBlock {
            base: case.base,
            src: case.src,
        }
    }

    fn value_src(&self) -> [f32; 48] {
        value_grid_source(&self.src).expect("value search sources lie on the value grid")
    }

    /// The band's halves; the value route scores `value_src`, and its re-pick (item 0x10) seeds from these halves.
    fn halves(&self) -> [Rgb; 16] {
        self.src
            .map(|rgb| rgb.map(|v| half::f16::from_f32(v).to_bits()))
    }

    /// The Grid error of `bytes` against this block's source; `None` for a block that does not unpack.
    fn error_of(&self, bytes: &[u8; 16]) -> Option<u128> {
        decode_block(bytes).map(|dec| value_error(&self.value_src(), &dec))
    }
}

/// `rrefine`'s joint search of `b` (item mask 0x08, the MaxValue production mask) and the Grid error of what it writes
/// (`None` when it writes a block that does not unpack: the base of a reserved mode).
fn rust_value(b: &ValueBlock) -> ([u8; 16], Option<u128>) {
    rust_value_items(b, ITEM_JOINT)
}

/// `rust_value` with item mask `items`.
fn rust_value_items(b: &ValueBlock, items: u32) -> ([u8; 16], Option<u128>) {
    let out = refine_value_block_items(&b.src, &b.base, items);
    (out, b.error_of(&out))
}

/// How a check runs the kernel: the item mask and each block's re-pick flag (one per block of the whole check).
#[derive(Clone, Copy)]
struct Items<'a> {
    mask: u32,
    no_repick: &'a [bool],
}

/// The kernel's value route on one band of `blocks` with `items` (its flags for these blocks), the blocks handed over in
/// `order`: the blocks after the call and the probe.
fn kernel_value(
    blocks: &[ValueBlock],
    items: Items<'_>,
    target: IspcTarget,
    order: Bc6hBandOrder,
) -> (Vec<[u8; 16]>, Vec<Bc6hRefineProbe>) {
    let halves: Vec<_> = blocks.iter().map(ValueBlock::halves).collect();
    let (rgba, width) = band_of(&halves);
    let mut out: Vec<u8> = blocks.iter().flat_map(|b| b.base).collect();
    let src: Vec<_> = blocks.iter().map(ValueBlock::value_src).collect();
    let keep = vec![false; blocks.len()];
    let refine = Bc6hRefine::Value {
        src: &src,
        keep: &keep,
        no_repick: items.no_repick,
    };
    let probe =
        bc6h_refine_band_probe_order_on(&rgba, width, &mut out, refine, items.mask, target, order);
    (out.as_chunks::<16>().0.to_vec(), probe)
}

/// Blocks compared and how the kernel's differ: `kernel_worse` counts mismatches whose written error exceeds Rust's,
/// `max_rel_err` is the largest `|kernel - rust| / rust` of the two errors (the quality effect of a difference), and
/// `undecodable` counts mismatches where the kernel wrote a block that does not unpack (no error to compare) while Rust
/// did not.
#[derive(Default)]
struct Tally {
    blocks: usize,
    mismatches: usize,
    kernel_worse: usize,
    max_rel_err: f64,
    undecodable: usize,
}

impl Tally {
    /// Adds one mismatch whose written errors are `got` (kernel) and `want` (Rust), `None` for a block that does not
    /// unpack; `rel` is `|got - want| / want` of two decodable errors.
    fn mismatch<E: PartialOrd>(
        &mut self,
        got: Option<E>,
        want: Option<E>,
        rel: impl Fn(E, E) -> f64,
    ) {
        self.mismatches += 1;
        match (got, want) {
            (Some(got), Some(want)) => {
                self.kernel_worse += usize::from(got > want);
                self.max_rel_err = self.max_rel_err.max(rel(got, want));
            }
            (None, Some(_)) => self.undecodable += 1,
            _ => {}
        }
    }
}

/// Refines `blocks` on `target` in bands of `per_band` with `items` and compares each written block and its probe with
/// `oracle` (`rust_value_items` of each block with its item mask), adding to `tally` and to `failures` (the first 8).
fn compare_value(
    blocks: &[ValueBlock],
    oracle: &[([u8; 16], Option<u128>)],
    per_band: usize,
    items: Items<'_>,
    target: IspcTarget,
    tally: &mut Tally,
    failures: &mut Vec<String>,
) {
    for (i, chunk) in blocks.chunks(per_band).enumerate() {
        let band = Items {
            no_repick: &items.no_repick[i * per_band..i * per_band + chunk.len()],
            ..items
        };
        let (out, probe) = kernel_value(chunk, band, target, Bc6hBandOrder::Grouped);
        for (k, b) in chunk.iter().enumerate() {
            let (want, want_err) = oracle[i * per_band + k];
            let got_err = b.error_of(&out[k]);
            let want_probe = match repack(&b.base) {
                Some(repacked) => Bc6hRefineProbe {
                    value_err: split(got_err.unwrap_or(0)),
                    repacked,
                    ..Bc6hRefineProbe::default()
                },
                None => Bc6hRefineProbe {
                    status: 1,
                    ..Bc6hRefineProbe::default()
                },
            };
            tally.blocks += 1;
            if out[k] != want || bits(&probe[k]) != bits(&want_probe) {
                tally.mismatch(got_err, want_err, rel_err);
                if failures.len() < 8 {
                    failures.push(format!(
                        "{target:?} band {i} block {k} of {}: base {:?}, kernel {:?} (error {got_err:?}), rust {want:?} \
                         (error {want_err:?}), probe {:?}",
                        chunk.len(),
                        b.base,
                        out[k],
                        probe[k]
                    ));
                }
            }
        }
    }
}

fn report(test: &str, route: Route, target: IspcTarget, tally: &Tally) {
    println!(
        "REFINE {test} {route:?} {} blocks={} mismatches={} kernel_worse={} max_rel_err={:e} undecodable={}",
        target.name(),
        tally.blocks,
        tally.mismatches,
        tally.kernel_worse,
        tally.max_rel_err,
        tally.undecodable
    );
}

/// Refines `blocks` on every path in bands of each size in `bands` and panics listing the blocks that differ from
/// `rrefine`'s joint search, after all ran.
fn check_value(test: &str, blocks: &[ValueBlock], bands: &[usize]) {
    let no_repick = vec![true; blocks.len()];
    check_value_items(
        test,
        blocks,
        bands,
        Items {
            mask: ITEM_JOINT,
            no_repick: &no_repick,
        },
    );
}

/// `check_value` with `items`, against `rrefine`'s value search with each block's item mask. With the re-pick bit it
/// also prints `REPICKED <test> Value n`, the blocks whose bytes the re-pick changes, and asserts there is one.
fn check_value_items(test: &str, blocks: &[ValueBlock], bands: &[usize], items: Items<'_>) {
    assert!(!blocks.is_empty());
    let oracle: Vec<_> = blocks
        .iter()
        .zip(items.no_repick)
        .map(|(b, &n)| rust_value_items(b, block_items(items.mask, n)))
        .collect();
    if items.mask & ITEM_REPICK != 0 {
        let repicked = blocks
            .iter()
            .zip(&oracle)
            .filter(|(b, (want, _))| rust_value_items(b, items.mask & !ITEM_REPICK).0 != *want)
            .count();
        println!("REPICKED {test} Value {repicked}");
        assert!(repicked > 0, "{test}: no value block re-picked");
    }
    let mut failures = Vec::new();
    for target in paths() {
        let mut tally = Tally::default();
        for &per_band in bands {
            compare_value(
                blocks,
                &oracle,
                per_band,
                items,
                target,
                &mut tally,
                &mut failures,
            );
        }
        report(test, Route::Value, target, &tally);
    }
    assert!(failures.is_empty(), "{test}: {failures:#?}");
}

fn generated_value(seed: u32) -> ValueBlock {
    let (base, src) = generated(seed);
    ValueBlock::of_halves(base, &src)
}

#[test]
fn value_refine_matches_rust_on_witnesses() {
    let cases = value_cases();
    for prefix in [
        "current_model_value_",
        "tie_value_",
        "seed_0_control_value",
        "fallback_",
        "texel0_lower_",
    ] {
        assert!(
            cases.iter().any(|c| c.name.starts_with(prefix)),
            "no {prefix} witness"
        );
    }
    let blocks: Vec<_> = cases.iter().map(ValueBlock::of_case).collect();
    // Each alone, then side by side in bands of 16.
    check_value("witnesses", &blocks, &[1, 16]);
}

#[test]
fn value_refine_matches_rust_on_generated_blocks() {
    let blocks: Vec<_> = (0..8192).map(generated_value).collect();
    check_value("generated", &blocks, &[16]);
}

/// The decode of `base` with each RGB half moved by up to 6 codes, and one texel in 8 by up to 96, within
/// `0..=0x7BFF`.
fn perturbed(base: &[u8; 16], seed: u64) -> [Rgb; 16] {
    let dec = decode_block(base).expect("random blocks unpack");
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut next = |n: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) % n
    };
    dec.map(|rgb| {
        let reach = if next(8) == 0 { 96 } else { 6 };
        rgb.map(|h| {
            (i64::from(h) + next(2 * reach + 1) as i64 - reach as i64).clamp(0, 0x7bff) as u16
        })
    })
}

#[test]
fn value_refine_matches_rust_on_random_mode_bases() {
    let blocks: Vec<_> = (0..14u8)
        .flat_map(|mode| {
            (0..256u64).map(move |seed| {
                let base = random_block(seed * 14 + u64::from(mode) + 1, mode);
                ValueBlock::of_halves(base, &perturbed(&base, seed * 14 + u64::from(mode)))
            })
        })
        .collect();
    check_value("random-modes", &blocks, &[16]);
}

/// In-range colour blocks (MaxValue's input), as `tests/bc6h.rs` `in_range_block` makes them: per channel a random base
/// and span (up to 400 half codes), each texel random within them, halves 0x2C00..=0x3C00.
fn in_range(i: u32) -> [Rgb; 16] {
    let mut state = i.wrapping_mul(0x27d4_eb2f) ^ 0x1656_67b1;
    let mut range = |lo: u32, hi: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        lo + (state >> 8) % (hi - lo + 1)
    };
    let mut src = [[0u16; 3]; 16];
    for c in 0..3 {
        let base = range(0x2c00, 0x3c00 - 400);
        let span = range(0, 400);
        for texel in &mut src {
            texel[c] = (base + range(0, span)) as u16;
        }
    }
    src
}

#[test]
fn value_refine_matches_rust_on_kernel_bases() {
    // 16 strips of 256 blocks; each path refines the MaxValue base it encoded itself (bases differ by path).
    let sources: Vec<_> = (0..4096).map(in_range).collect();
    let mut failures = Vec::new();
    for target in paths() {
        let mut tally = Tally::default();
        for strip in sources.chunks(256) {
            let (rgba, width) = band_of(strip);
            let mut bases = vec![0u8; strip.len() * 16];
            bc6h_compress_rows_on(&rgba, width, 4, &mut bases, Bc6hLevel::MaxValue, target);
            let blocks: Vec<_> = strip
                .iter()
                .zip(bases.as_chunks::<16>().0)
                .map(|(src, &base)| ValueBlock::of_halves(base, src))
                .collect();
            let oracle: Vec<_> = blocks.iter().map(rust_value).collect();
            let no_repick = vec![true; blocks.len()];
            let items = Items {
                mask: ITEM_JOINT,
                no_repick: &no_repick,
            };
            compare_value(
                &blocks,
                &oracle,
                strip.len(),
                items,
                target,
                &mut tally,
                &mut failures,
            );
        }
        report("kernel-bases", Route::Value, target, &tally);
    }
    assert!(failures.is_empty(), "kernel-bases: {failures:#?}");
}

/// Whether `rrefine`'s joint search moves `b`.
fn moves(b: &ValueBlock) -> bool {
    rust_value(b).0 != b.base
}

/// The first `n` generated blocks that `moves` takes. The seeds are bounded, so an oracle that moves nothing fails a
/// test instead of hanging it.
fn value_movers(n: usize, moves: impl Fn(&ValueBlock) -> bool) -> Vec<ValueBlock> {
    let movers: Vec<_> = (0..256)
        .map(generated_value)
        .filter(moves)
        .take(n)
        .collect();
    assert_eq!(movers.len(), n, "blocks that move among 256 generated ones");
    movers
}

#[test]
#[should_panic(expected = "blocks that move among 256 generated ones")]
fn a_search_that_moves_nothing_fails() {
    value_movers(1, |_| false);
}

#[test]
fn a_narrow_band_and_diverging_lanes_match() {
    let movers = value_movers(3, moves);
    // Widths 4, 8 and 12: fewer blocks than any path's lanes.
    for n in 1..=3 {
        check_value(&format!("narrow-{}", 4 * n), &movers[..n], &[n]);
    }
    // A block whose search still accepts a move in its 8th sweep: searching again from its output moves it further.
    let capped = (0..1 << 14)
        .map(generated_value)
        .find(|b| {
            let (once, _) = rust_value(b);
            refine_value_block_items(&b.src, &once, ITEM_JOINT) != once
        })
        .expect("no generated block reaches the sweep cap");
    // A block whose first sweep accepts nothing: its source is its own decode.
    let still = value_cases()
        .iter()
        .find(|c| c.name == "exact_value")
        .map(ValueBlock::of_case)
        .expect("the exact_value witness");
    assert_eq!(rust_value(&still).0, still.base);
    // The still block on lane 0 of every gang (4, 8 or 16 lanes) and the capped one beside it, so a sweep loop that
    // stops when lane 0 stops, or that lets one lane's stop end another's search, writes a different block.
    let band: Vec<_> = (0..16u32)
        .map(|i| match i % 4 {
            0 => still,
            1 => capped,
            _ => movers[i as usize % 3],
        })
        .collect();
    check_value("diverging", &band, &[16]);
}

/// Hand-packed D3D mode 11 (model mode 10: one region, 10-bit endpoints stored as they are): mode field 0b00011, A then
/// B (R, G, B, 10 bits each), then the 16 indices (texel 0's 3 bits, the rest 4).
fn pack_mode_10(a: [u16; 3], b: [u16; 3], idx: [u8; 16]) -> [u8; 16] {
    let mut v: u128 = 0b00011;
    let mut pos = 5;
    for code in a.into_iter().chain(b) {
        v |= u128::from(code) << pos;
        pos += 10;
    }
    for (t, &i) in idx.iter().enumerate() {
        v |= u128::from(i) << pos;
        pos += if t == 0 { 3 } else { 4 };
    }
    assert_eq!(pos, 128);
    let bytes = v.to_le_bytes();
    assert_eq!(repack(&bytes), Some(bytes), "not a mode 10 block");
    bytes
}

#[test]
fn a_move_past_the_code_range_is_refused() {
    // Each base has region 0's A at an end of the code range (0 or 1023) on R. The joint move of both R endpoints by
    // -1 (or +1) would take A out of range, so rrefine refuses it; clamped, A stays and only B moves, which is the
    // source's own model (error 0). A kernel that clamps writes that model; rrefine's search cannot reach it.
    let idx = std::array::from_fn(|t| t as u8);
    let fixtures = [
        ([0, 400, 400], [300, 400, 400], [299, 400, 400]),
        ([1023, 400, 400], [600, 400, 400], [601, 400, 400]),
    ];
    let blocks: Vec<_> = fixtures
        .iter()
        .map(|&(a, b, clamped_b)| {
            let clamped = pack_mode_10(a, clamped_b, idx);
            let block = ValueBlock::of_halves(
                pack_mode_10(a, b, idx),
                &decode_block(&clamped).expect("mode 10 unpacks"),
            );
            assert_eq!(block.error_of(&clamped), Some(0));
            let (rust, rust_err) = rust_value(&block);
            assert!(
                rust != clamped && rust_err > Some(0),
                "rrefine reaches the clamped model"
            );
            block
        })
        .collect();
    // Each edge block beside a block whose search moves, so a refused lane cannot stop or corrupt its neighbour.
    let movers = value_movers(blocks.len(), moves);
    let mixed: Vec<_> = blocks
        .iter()
        .zip(movers)
        .flat_map(|(&edge, mover)| [edge, mover])
        .collect();
    check_value("code-range", &mixed, &[1, 4]);
}

/// A value-search mover at item masks 0 and 0x08: the value route searches only with its joint bit, and the probe
/// scores what it writes.
#[test]
fn a_value_mover_moves_only_with_the_joint_bit() {
    let mover = value_movers(1, moves)[0];
    let (rgba, width) = band_of(&[mover.halves()]);
    for target in paths() {
        for items in [0, ITEM_JOINT] {
            let want = refine_value_block_items(&mover.src, &mover.base, items);
            assert_eq!(want != mover.base, items != 0);
            let mut out = mover.base.to_vec();
            let refine = Bc6hRefine::Value {
                src: &[mover.value_src()],
                keep: &[false],
                no_repick: &[true],
            };
            let probe = bc6h_refine_band_probe_on(&rgba, width, &mut out, refine, items, target);
            assert_eq!(out, want, "{target:?} items {items:#04x}");
            assert_eq!(
                probe[0].value_err,
                split(mover.error_of(&want).expect("the written block unpacks")),
                "{target:?} items {items:#04x}"
            );
        }
    }
}

/// The value route scores the stored source, not its binary16 rounding (plan Task 4 review): two sources with the same
/// halves whose searches differ.
#[test]
fn the_value_route_scores_the_stored_source_not_its_half() {
    // Hand values: D3D mode 11 with A = 450 and B = 455 on every channel and every base index 0. Texel t's source is
    // palette entry t's decode, except texel 5's: 0.41064453125 (half 0x3692) on every channel, half-way between entries
    // 0 (0x368D) and 1 (0x3697), so the first of the two wins it; 2^-14 more rounds to the same half and is nearer entry 1.
    let base = pack_mode_10([450; 3], [455; 3], [0; 16]);
    let entries = decode_block(&pack_mode_10(
        [450; 3],
        [455; 3],
        std::array::from_fn(|t| t as u8),
    ))
    .expect("mode 10 unpacks");
    assert_eq!((entries[0], entries[1]), ([0x368d; 3], [0x3697; 3]));
    let tie = h2f(0x3692);
    assert_eq!(f64::from(tie), 0.41064453125);
    let fixture = |texel5: f32| {
        let mut src = stored(&entries);
        src[5] = [texel5; 3];
        ValueBlock { base, src }
    };
    let (tied, nearer) = (fixture(tie), fixture(tie + 2f32.powi(-14)));
    assert_eq!(tied.halves(), nearer.halves());
    assert_ne!(
        rust_value(&tied).0,
        rust_value(&nearer).0,
        "the fixture's searches write the same block"
    );
    check_value("stored-source", &[tied, nearer], &[1, 2]);
}

/// A MaxPeak block: its base and its source halves (each at most `0x7BFF`).
#[derive(Clone, Copy)]
struct PeakBlock {
    base: [u8; 16],
    src: [Rgb; 16],
}

/// The blocks of one kernel call and the mip peak they are refined against; `label` (a witness's name, or empty) is
/// printed with each of its mismatches.
struct PeakBand {
    blocks: Vec<PeakBlock>,
    mip_peak: f32,
    label: &'static str,
}

impl PeakBand {
    /// `blocks` against their own band's peak.
    fn own_peak(blocks: Vec<PeakBlock>) -> Self {
        let (rgba, width) = band_of(&blocks.iter().map(|b| b.src).collect::<Vec<_>>());
        PeakBand {
            mip_peak: mip_peak(&rgba, width),
            blocks,
            label: "",
        }
    }
}

fn generated_peak(seed: u32) -> PeakBlock {
    let (base, src) = generated(seed);
    PeakBlock { base, src }
}

/// A `random_block` of `mode` with a noise source (`noise`).
fn noise_peak(seed: u64, mode: u8) -> PeakBlock {
    PeakBlock {
        base: random_block(seed, mode),
        src: noise(seed),
    }
}

/// The HDR error of `bytes` against `src`; `None` for a block that does not unpack.
fn hdr_of(src: &[Rgb; 16], bytes: &[u8; 16]) -> Option<f64> {
    decode_block(bytes).map(|dec| hdr_error(src, &dec))
}

/// `rrefine`'s MaxPeak search of each block of `band` with item mask `items`.
fn rust_peak(band: &PeakBand, items: u32) -> Vec<[u8; 16]> {
    rust_peak_items(
        band,
        Items {
            mask: items,
            no_repick: &vec![true; band.blocks.len()],
        },
    )
}

/// `rust_peak` with each block's item mask from `items` (its flags for this band).
fn rust_peak_items(band: &PeakBand, items: Items<'_>) -> Vec<[u8; 16]> {
    band.blocks
        .iter()
        .zip(items.no_repick)
        .map(|(b, &n)| {
            refine_hdr_block_items(&b.src, &b.base, band.mip_peak, block_items(items.mask, n))
        })
        .collect()
}

/// The kernel's peak route on `band` with `items` (its flags for this band; qualification masks from `peak_qmask`), the
/// blocks handed over in `order`: the blocks after the call and the probe.
fn kernel_peak(
    band: &PeakBand,
    items: Items<'_>,
    target: IspcTarget,
    order: Bc6hBandOrder,
) -> (Vec<[u8; 16]>, Vec<Bc6hRefineProbe>) {
    let (rgba, width) = band_of(&band.blocks.iter().map(|b| b.src).collect::<Vec<_>>());
    let mut out: Vec<u8> = band.blocks.iter().flat_map(|b| b.base).collect();
    let qmask: Vec<_> = band.blocks.iter().map(|b| peak_qmask(&b.src)).collect();
    let refine = Bc6hRefine::Peak {
        tones: tone_table(),
        mip_peak: band.mip_peak,
        qmask: &qmask,
        no_repick: items.no_repick,
    };
    let probe =
        bc6h_refine_band_probe_order_on(&rgba, width, &mut out, refine, items.mask, target, order);
    (out.as_chunks::<16>().0.to_vec(), probe)
}

/// `|got - want| / want` of two HDR errors; 0 when equal.
fn rel_err_hdr(got: f64, want: f64) -> f64 {
    if got == want {
        0.0
    } else {
        (got - want).abs() / want.abs().max(f64::MIN_POSITIVE)
    }
}

/// Refines `band` on `target` with `items` (its flags for this band) in `order` and compares each written block with
/// `oracle` (`rust_peak_items` of the band) and its probe with the HDR error of what it wrote and the guard floors of its
/// base, adding to `tally` and to `failures` (the first 8).
fn compare_peak(
    band: &PeakBand,
    oracle: &[[u8; 16]],
    items: Items<'_>,
    target: IspcTarget,
    order: Bc6hBandOrder,
    tally: &mut Tally,
    failures: &mut Vec<String>,
) {
    let (out, probe) = kernel_peak(band, items, target, order);
    for (k, b) in band.blocks.iter().enumerate() {
        let want = oracle[k];
        let want_probe = if reserved(&b.base) {
            Bc6hRefineProbe {
                status: 1,
                ..Bc6hRefineProbe::default()
            }
        } else {
            let written = if decode_block(&out[k]).is_some() {
                &out[k]
            } else {
                &want
            };
            peak_probe(&b.src, &b.base, written, band.mip_peak)
        };
        tally.blocks += 1;
        if out[k] != want || bits(&probe[k]) != bits(&want_probe) {
            let (got_err, want_err) = (hdr_of(&b.src, &out[k]), hdr_of(&b.src, &want));
            tally.mismatch(got_err, want_err, rel_err_hdr);
            if !band.label.is_empty() {
                println!("MISMATCH {} {}", band.label, target.name());
            }
            if failures.len() < 8 {
                failures.push(format!(
                    "{target:?} {order:?} block {k} of {} (mip peak {}): base {:?}, kernel {:?} (error {got_err:?}), \
                     rust {want:?} (error {want_err:?}), probe {:?}, want {want_probe:?}",
                    band.blocks.len(),
                    band.mip_peak,
                    b.base,
                    out[k],
                    probe[k]
                ));
            }
        }
    }
}

/// Refines every band on every path with item mask `items`, grouped as production hands them over, and panics listing
/// the blocks that differ from `rrefine`'s MaxPeak search at that band's peak, after all ran.
fn check_peak(test: &str, bands: &[PeakBand], items: u32) {
    check_peak_items(test, bands, items, false);
}

/// `check_peak` with every block re-picking (`repick`, with 0x10 in `items`) or none. With the re-pick it also prints
/// `REPICKED <test> Peak n`, the blocks whose bytes the re-pick changes, and asserts there is one.
fn check_peak_items(test: &str, bands: &[PeakBand], items: u32, repick: bool) {
    assert!(!bands.is_empty());
    let flags: Vec<_> = bands
        .iter()
        .map(|band| vec![!repick; band.blocks.len()])
        .collect();
    let band_items = |i: usize| Items {
        mask: items,
        no_repick: &flags[i],
    };
    let oracle: Vec<_> = bands
        .iter()
        .enumerate()
        .map(|(i, band)| rust_peak_items(band, band_items(i)))
        .collect();
    if repick {
        let repicked: usize = bands
            .iter()
            .zip(&oracle)
            .map(|(band, want)| {
                let sweeps = rust_peak(band, items & !ITEM_REPICK);
                sweeps.iter().zip(want).filter(|(s, w)| s != w).count()
            })
            .sum();
        println!("REPICKED {test} Peak {repicked}");
        assert!(repicked > 0, "{test}: no peak block re-picked");
    }
    let mut failures = Vec::new();
    for target in paths() {
        let mut tally = Tally::default();
        for (i, (band, want)) in bands.iter().zip(&oracle).enumerate() {
            let order = Bc6hBandOrder::Grouped;
            let items = band_items(i);
            compare_peak(band, want, items, target, order, &mut tally, &mut failures);
        }
        report(test, Route::Peak, target, &tally);
    }
    assert!(failures.is_empty(), "{test}: {failures:#?}");
}

#[test]
fn peak_refine_matches_rust_on_witnesses() {
    let cases = hdr_cases();
    for prefix in [
        "current_model_hdr_",
        "tie_hdr_",
        "margin_hdr_",
        "move_order_hdr_",
        "seed_0_control_hdr",
        "qualifying_drop",
        "original_block_peak",
        "qualifying_overshoot",
        "nonqualifying_overshoot",
        "black_mip",
        "zero_error",
        "reserved_mode",
    ] {
        assert!(
            cases.iter().any(|c| c.name.starts_with(prefix)),
            "no {prefix} witness"
        );
    }
    let block = |c: &HdrCase| PeakBlock {
        base: c.base,
        src: c.src,
    };
    // Each alone against its own mip peak, then side by side in bands of 16 against the band's.
    let mut bands: Vec<_> = cases
        .iter()
        .map(|c| PeakBand {
            blocks: vec![block(c)],
            mip_peak: c.mip_peak,
            label: c.name,
        })
        .collect();
    let all: Vec<_> = cases.iter().map(block).collect();
    bands.extend(all.chunks(16).map(|c| PeakBand::own_peak(c.to_vec())));
    check_peak("witnesses", &bands, ITEM_NEIGH | ITEM_JOINT);
}

/// Item masks 0, 0x02 and 0x08 alone against the oracle with the same mask, on blocks where each moves differently.
#[test]
fn each_peak_item_matches_rust_alone() {
    let witness = PeakBand::own_peak(vec![generated_peak(0)]);
    let [none, neigh, joint] =
        [0, ITEM_NEIGH, ITEM_JOINT].map(|items| rust_peak(&witness, items)[0]);
    let base = witness.blocks[0].base;
    assert!(none == base && neigh != base && joint != base && neigh != joint);
    let blocks: Vec<_> = (0..512).map(generated_peak).collect();
    let mut bands = vec![witness];
    bands.extend(blocks.chunks(16).map(|c| PeakBand::own_peak(c.to_vec())));
    for items in [0, ITEM_NEIGH, ITEM_JOINT] {
        check_peak(&format!("items-{items:#04x}"), &bands, items);
    }
}

#[test]
fn peak_refine_matches_rust_on_generated_blocks() {
    let blocks: Vec<_> = (0..4096).map(generated_peak).collect();
    // Each alone against its own peak (the guard's block maximum can be the mip peak) and against 64 times it (the
    // block maximum is the base's), then in bands of 16 against the band's peak.
    let mut bands = Vec::new();
    for b in &blocks {
        let own = PeakBand::own_peak(vec![*b]);
        let high = 64.0 * own.mip_peak;
        bands.push(own);
        bands.push(PeakBand {
            blocks: vec![*b],
            mip_peak: high,
            label: "",
        });
    }
    bands.extend(blocks.chunks(16).map(|c| PeakBand::own_peak(c.to_vec())));
    check_peak("generated", &bands, ITEM_NEIGH | ITEM_JOINT);
}

/// HDR colour blocks: per channel a random base exponent range and span (up to 600 half codes), each texel random
/// within them, halves 0x2C00..=0x4A58; every other block has one texel 32 to 128 times brighter (its exponent raised
/// by 5 to 7), so its source qualifies for peak admission.
fn hdr_source(i: u32) -> [Rgb; 16] {
    let mut state = i.wrapping_mul(0x2c1b_3c6d) ^ 0x297a_2d39;
    let mut range = |lo: u32, hi: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        lo + (state >> 8) % (hi - lo + 1)
    };
    let mut src = [[0u16; 3]; 16];
    for c in 0..3 {
        let base = range(0x2c00, 0x4800);
        let span = range(0, 600);
        for texel in &mut src {
            texel[c] = (base + range(0, span)) as u16;
        }
    }
    if i.is_multiple_of(2) {
        let t = range(0, 15) as usize;
        let up = range(5, 7) << 10;
        for h in &mut src[t] {
            *h = (u32::from(*h) + up).min(0x7bff) as u16;
        }
    }
    src
}

#[test]
fn peak_refine_matches_rust_on_kernel_bases() {
    // 8 strips of 256; each path refines the VeryslowPeak base it encoded itself (bases differ by path).
    let sources: Vec<_> = (0..2048).map(hdr_source).collect();
    let guarded = sources.iter().filter(|s| peak_qmask(s) != 0).count();
    println!(
        "GUARD kernel-bases qmask_nonzero={guarded} of {}",
        sources.len()
    );
    assert!(guarded > 0);
    let items = ITEM_NEIGH | ITEM_JOINT;
    let mut failures = Vec::new();
    for target in paths() {
        let (mut tally, mut moved) = (Tally::default(), 0);
        for strip in sources.chunks(256) {
            let (rgba, width) = band_of(strip);
            let mut bases = vec![0u8; strip.len() * 16];
            bc6h_compress_rows_on(&rgba, width, 4, &mut bases, Bc6hLevel::VeryslowPeak, target);
            let band = PeakBand::own_peak(
                strip
                    .iter()
                    .zip(bases.as_chunks::<16>().0)
                    .map(|(&src, &base)| PeakBlock { base, src })
                    .collect(),
            );
            let oracle = rust_peak(&band, items);
            moved += band
                .blocks
                .iter()
                .zip(&oracle)
                .filter(|(b, want)| b.base != **want)
                .count();
            let order = Bc6hBandOrder::Grouped;
            let no_repick = vec![true; band.blocks.len()];
            let items = Items {
                mask: items,
                no_repick: &no_repick,
            };
            compare_peak(
                &band,
                &oracle,
                items,
                target,
                order,
                &mut tally,
                &mut failures,
            );
        }
        report("kernel-bases", Route::Peak, target, &tally);
        println!("MOVED kernel-bases {} {moved}", target.name());
        assert!(moved > 0, "{target:?}: no kernel base moves");
    }
    assert!(failures.is_empty(), "kernel-bases: {failures:#?}");
}

/// One band of one- and two-region blocks (`generated` cycles modes 0, 9 and 10; `noise_peak` every mode) handed to the
/// kernel grouped and in raster order: both write `rrefine`'s blocks.
#[test]
fn a_peak_band_of_mixed_regions_matches() {
    let blocks: Vec<_> = (0..64u32)
        .map(|i| {
            if i % 2 == 0 {
                generated_peak(i)
            } else {
                noise_peak(u64::from(i) + 500, (i / 2 % 14) as u8)
            }
        })
        .collect();
    let band = PeakBand::own_peak(blocks);
    let no_repick = vec![true; band.blocks.len()];
    let items = Items {
        mask: ITEM_NEIGH | ITEM_JOINT,
        no_repick: &no_repick,
    };
    let oracle = rust_peak(&band, items.mask);
    let mut failures = Vec::new();
    for target in paths() {
        for order in [Bc6hBandOrder::Grouped, Bc6hBandOrder::Raster] {
            let mut tally = Tally::default();
            compare_peak(
                &band,
                &oracle,
                items,
                target,
                order,
                &mut tally,
                &mut failures,
            );
            report(&format!("mixed-{order:?}"), Route::Peak, target, &tally);
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// One 64-block peak band through the production entry on a Rayon worker, whose stack (2 MiB unless set) holds the
/// kernel's frame as an engine worker's does.
#[test]
fn a_peak_band_runs_on_a_rayon_worker() {
    let band = PeakBand::own_peak(
        (0..64u64)
            .map(|i| noise_peak(i + 700, (i % 14) as u8))
            .collect(),
    );
    let want: Vec<u8> = rust_peak(&band, ITEM_NEIGH | ITEM_JOINT).concat();
    let (rgba, width) = band_of(&band.blocks.iter().map(|b| b.src).collect::<Vec<_>>());
    let qmask: Vec<_> = band.blocks.iter().map(|b| peak_qmask(&b.src)).collect();
    let base: Vec<u8> = band.blocks.iter().flat_map(|b| b.base).collect();
    let mip_peak = band.mip_peak;
    for target in paths() {
        let (rgba, qmask, mut out) = (rgba.clone(), qmask.clone(), base.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        rayon::spawn(move || {
            let no_repick = vec![true; qmask.len()];
            let refine = Bc6hRefine::Peak {
                tones: tone_table(),
                mip_peak,
                qmask: &qmask,
                no_repick: &no_repick,
            };
            bc6h_refine_band_on(&rgba, width, &mut out, refine, Bc6hRefineItems::Max, target);
            tx.send(out).expect("the test waits for the worker");
        });
        let out = rx.recv().expect("the worker finishes the band");
        let differing = out
            .chunks(16)
            .zip(want.chunks(16))
            .filter(|(got, want)| got != want)
            .count();
        assert_eq!(
            differing, 0,
            "{target:?}: blocks that differ from rrefine's"
        );
    }
}

/// The blocks and flag bytes the refine kernel is handed (recorded at the call): grouped, with the flags in the
/// blocks' order (plan Task 5c review: the hooks above compute their own permuted copies).
#[test]
fn the_kernel_is_handed_the_grouped_blocks_and_their_flags() {
    let blocks = five_blocks();
    let no_repick = [false, true, true, false, false];
    let rgba = vec![[0, 0, 0, 0x3c00]; 4 * 20];
    let in_order = |order: [usize; 5]| -> Vec<u8> {
        order
            .iter()
            .flat_map(|&b| blocks[16 * b..16 * b + 16].to_vec())
            .collect()
    };
    let value = bc6h_record_kernel_calls(|| {
        let mut out = blocks.clone();
        let refine = Bc6hRefine::Value {
            src: &[[0.0; 48]; 5],
            keep: &[false, false, false, true, false],
            no_repick: &no_repick,
        };
        bc6h_refine_band(&rgba, 20, &mut out, refine, Bc6hRefineItems::Max);
    });
    // Hand values, as `the_flags_follow_their_blocks`: keys 5, 34, 39, 67 (kept), 0.
    assert_eq!(value.len(), 1);
    assert_eq!(value[0].flags, [0, 0, 2, 2, 1]);
    assert_eq!(value[0].blocks, in_order([4, 0, 1, 2, 3]));
    let peak = bc6h_record_kernel_calls(|| {
        let mut out = blocks.clone();
        let refine = Bc6hRefine::Peak {
            tones: tone_table(),
            mip_peak: 1.0,
            qmask: &[0; 5],
            no_repick: &no_repick,
        };
        bc6h_refine_band(&rgba, 20, &mut out, refine, Bc6hRefineItems::Max);
    });
    // Hand values: the peak route has no keep flag, so the keys are 5, 34, 39, 0, 0.
    assert_eq!(peak.len(), 1);
    assert_eq!(peak[0].flags, [0, 0, 0, 2, 2]);
    assert_eq!(peak[0].blocks, in_order([3, 4, 0, 1, 2]));
}

/// The value witnesses whose name starts with `prefix` (`value_cases`).
fn value_witnesses(prefix: &str) -> Vec<ValueBlock> {
    let blocks: Vec<_> = value_cases()
        .iter()
        .filter(|c| c.name.starts_with(prefix))
        .map(ValueBlock::of_case)
        .collect();
    assert!(!blocks.is_empty(), "no {prefix} witness");
    blocks
}

/// The HDR witnesses whose name starts with `prefix` (`hdr_cases`), each alone at its own mip peak.
fn hdr_witnesses(prefix: &str) -> Vec<PeakBand> {
    let bands: Vec<_> = hdr_cases()
        .into_iter()
        .filter(|c| c.name.starts_with(prefix))
        .map(|c| PeakBand {
            blocks: vec![PeakBlock {
                base: c.base,
                src: c.src,
            }],
            mip_peak: c.mip_peak,
            label: c.name,
        })
        .collect();
    assert!(!bands.is_empty(), "no {prefix} witness");
    bands
}

/// Every block re-picks.
fn every(n: usize) -> Vec<bool> {
    vec![false; n]
}

/// The re-pick (item 0x10) before the sweeps, every block re-picking, writes `rrefine`'s blocks on both routes (0x18 on
/// the value route, 0x1A on the peak route): `generated` seeds 0..2048 in bands of 16, the peak route at each band's
/// peak.
#[test]
fn repick_matches_rust_on_generated_blocks() {
    let value: Vec<_> = (0..2048).map(generated_value).collect();
    let items = Items {
        mask: ITEM_JOINT | ITEM_REPICK,
        no_repick: &every(value.len()),
    };
    check_value_items("repick-generated", &value, &[16], items);
    let peak: Vec<_> = (0..2048).map(generated_peak).collect();
    let bands: Vec<_> = peak
        .chunks(16)
        .map(|c| PeakBand::own_peak(c.to_vec()))
        .collect();
    let items = ITEM_NEIGH | ITEM_JOINT | ITEM_REPICK;
    check_peak_items("repick-generated", &bands, items, true);
}

/// The combo trial's `tests/repick.rs` sources (`trial_repick_value_cases`, `trial_repick_hdr_cases`) re-picked as
/// production re-picks them (0x18, 0x1A): the kernel writes `rrefine`'s blocks, in bands of 16 and, except the 4,000
/// value generators, each alone.
#[test]
fn repick_matches_rust_on_trial_fixtures() {
    let cases = trial_repick_value_cases();
    for prefix in [
        "trial_generator_two",
        "trial_generator_one",
        "trial_ranking",
        "trial_zero_source",
        "trial_never_raises",
    ] {
        assert!(
            cases.iter().any(|c| c.name == prefix),
            "no {prefix} value case"
        );
    }
    let value: Vec<_> = cases.iter().map(ValueBlock::of_case).collect();
    let mask = ITEM_JOINT | ITEM_REPICK;
    let all = Items {
        mask,
        no_repick: &every(value.len()),
    };
    check_value_items("repick-trial", &value, &[16], all);
    let rest: Vec<_> = cases
        .iter()
        .filter(|c| !c.name.starts_with("trial_generator"))
        .map(ValueBlock::of_case)
        .collect();
    let alone = Items {
        mask,
        no_repick: &every(rest.len()),
    };
    check_value_items("repick-trial-alone", &rest, &[1], alone);

    let cases = trial_repick_hdr_cases();
    for prefix in [
        "trial_never_raises",
        "trial_zero_tie",
        "trial_guard",
        "trial_guard_two_peaks",
        "trial_unity_guard",
        "trial_carries_model",
    ] {
        assert!(
            cases.iter().any(|c| c.name == prefix),
            "no {prefix} HDR case"
        );
    }
    let block = |c: &HdrCase| PeakBlock {
        base: c.base,
        src: c.src,
    };
    let mut bands: Vec<_> = cases
        .iter()
        .map(|c| PeakBand {
            blocks: vec![block(c)],
            mip_peak: c.mip_peak,
            label: c.name,
        })
        .collect();
    bands.extend(
        cases
            .chunks(16)
            .map(|c| PeakBand::own_peak(c.iter().map(block).collect())),
    );
    check_peak_items(
        "repick-trial",
        &bands,
        ITEM_NEIGH | ITEM_JOINT | ITEM_REPICK,
        true,
    );
}

/// A value block whose re-pick ranking needs the pre-select's exact slow path: every texel's R is one half between the
/// 6-bit endpoints' two top decodes (0x7918 and 0x7BFF), so its error swamps the double sums, and G and B are
/// subnormal, so the ranking palette's entries tie in doubles while their exact errors differ. The base is a
/// `random_block` of mode `seed % 14`.
fn rank_tie_block(seed: u64) -> ValueBlock {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut next = |n: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((state >> 33) % n) as u16
    };
    let r = 0x7a00 + next(0x100);
    let b = next(4);
    let src = std::array::from_fn(|_| [r, next(0x400), b]);
    ValueBlock::of_halves(random_block(seed + 1, (seed % 14) as u8), &src)
}

/// Scratch-search seeds (Task 12, 8,192 seeds in order, the first four of 535) whose 0x18 bytes change when only the
/// ranking's pre-select skips its slow path (the sweeps, seeds and polish exact).
const RANK_SLOW_PATH_SEEDS: [u64; 4] = [22, 24, 47, 49];

/// The re-pick ranks partitions by each texel's exact least error (`rank_partitions` takes `Metric::select`'s error,
/// which on the value route is the pre-select's exact pick): blocks whose ranking takes the pre-select's slow path
/// (`rank_tie_block`) write `rrefine`'s blocks, alone and side by side.
#[test]
fn the_ranking_scores_each_texel_exactly() {
    let blocks: Vec<_> = RANK_SLOW_PATH_SEEDS.map(rank_tie_block).to_vec();
    let items = Items {
        mask: ITEM_JOINT | ITEM_REPICK,
        no_repick: &every(blocks.len()),
    };
    check_value_items("rank-slow-path", &blocks, &[1, blocks.len()], items);
}

/// The re-pick installs a seed outside the polished 8 on the HDR route, where the guard can refuse a polished seed: the
/// recorded `POLISHED_ONLY_HDR` witnesses (Task 11's search; offering only the polished seeds changes their bytes, which
/// rrefine's `each_mutation_still_changes_its_witnesses` checks). On the value route an unpolished seed never wins
/// (`witness.rs`). Each alone at its own peak, then the four in one band.
#[test]
fn an_unpolished_seed_can_win() {
    let mut bands = hdr_witnesses("polished_only_hdr_");
    assert_eq!(bands.len(), POLISHED_ONLY_HDR.len());
    let all = bands.iter().flat_map(|b| b.blocks.clone()).collect();
    bands.push(PeakBand::own_peak(all));
    let items = ITEM_NEIGH | ITEM_JOINT | ITEM_REPICK;
    check_peak_items("unpolished-seed", &bands, items, true);
}

/// A block whose flag skips the re-pick (bit 1) runs the sweeps only: each re-pick mover (`repick_mover_*`: 0x18 or
/// 0x1A writes other bytes than 0x08 or 0x0A) twice in one band, skipping then re-picking.
#[test]
fn a_skipped_block_runs_the_sweeps_only() {
    let movers = value_witnesses("repick_mover_value_");
    assert_eq!(movers.len(), REPICK_MOVER_VALUE.len());
    let blocks: Vec<_> = movers.iter().flat_map(|&b| [b, b]).collect();
    let no_repick: Vec<_> = (0..blocks.len()).map(|k| k % 2 == 0).collect();
    for b in &movers {
        assert_ne!(
            rust_value_items(b, ITEM_JOINT | ITEM_REPICK).0,
            rust_value_items(b, ITEM_JOINT).0,
            "a value mover the re-pick does not move"
        );
    }
    let items = Items {
        mask: ITEM_JOINT | ITEM_REPICK,
        no_repick: &no_repick,
    };
    check_value_items("skipped", &blocks, &[blocks.len()], items);

    // Each HDR mover twice in a band of its own, at its own peak (the peak it moves at).
    let movers = hdr_witnesses("repick_mover_hdr_");
    assert_eq!(movers.len(), REPICK_MOVER_HDR.len());
    let bands: Vec<_> = movers
        .iter()
        .map(|m| PeakBand {
            blocks: vec![m.blocks[0]; 2],
            mip_peak: m.mip_peak,
            label: m.label,
        })
        .collect();
    let items = Items {
        mask: ITEM_NEIGH | ITEM_JOINT | ITEM_REPICK,
        no_repick: &[true, false],
    };
    let oracle: Vec<_> = bands.iter().map(|b| rust_peak_items(b, items)).collect();
    for pair in &oracle {
        assert_ne!(pair[0], pair[1], "an HDR mover the re-pick does not move");
    }
    let mut failures = Vec::new();
    for target in paths() {
        let mut tally = Tally::default();
        for (band, want) in bands.iter().zip(&oracle) {
            let order = Bc6hBandOrder::Grouped;
            compare_peak(band, want, items, target, order, &mut tally, &mut failures);
        }
        report("skipped", Route::Peak, target, &tally);
    }
    assert!(failures.is_empty(), "skipped: {failures:#?}");
}

/// 0x18 and 0x1A on a band whose blocks change order under grouping, with opposite re-pick flags on neighbours: the
/// re-pick movers `generated` 0..4 (Task 11's `repick_mover_*`) between noise blocks of every mode. Grouped, raster
/// and `rrefine` write the same blocks and probes on every path.
#[test]
fn a_grouped_repick_band_matches_raster_and_rust() {
    let blocks: Vec<_> = (0..16u64)
        .map(|i| {
            if i % 4 == 0 {
                let (base, src) = generated(i as u32 / 4);
                Block {
                    base,
                    src,
                    qmask: peak_qmask(&src),
                    keep: false,
                }
            } else {
                block(random_block(8000 + i, (i % 14) as u8), 8000 + i)
            }
        })
        .collect();
    let no_repick = alternate(blocks.len());
    let bases: Vec<u8> = blocks.iter().flat_map(|b| b.base).collect();
    let order = bc6h_band_order(&bases, &vec![false; blocks.len()], &no_repick);
    assert!(
        order.iter().enumerate().any(|(k, &b)| b as usize != k),
        "grouping moves no block"
    );
    let (rgba, width) = band_of(&blocks.iter().map(|b| b.src).collect::<Vec<_>>());
    let peak = mip_peak(&rgba, width);
    let mut failures = Vec::new();
    for (route, items) in [(Route::Value, 0x18), (Route::Peak, 0x1a)] {
        let want: Vec<_> = blocks
            .iter()
            .zip(&no_repick)
            .map(|(b, &n)| expected_block(b, route, peak, items, n))
            .collect();
        let repicked = blocks
            .iter()
            .zip(&want)
            .filter(|(b, w)| expected_block(b, route, peak, items, true).0 != w.0)
            .count();
        println!("REPICKED grouped-repick {route:?} {repicked}");
        assert!(repicked > 0, "{route:?}: no block re-picked");
        for target in paths() {
            for order in [Bc6hBandOrder::Grouped, Bc6hBandOrder::Raster] {
                let (out, probe) =
                    refine_in(&blocks, route, peak, items, target, &no_repick, order);
                let mismatches = (0..blocks.len())
                    .filter(|&k| out[k] != want[k].0 || bits(&probe[k]) != bits(&want[k].1))
                    .count();
                println!(
                    "REFINE grouped-repick {route:?} {} {order:?} blocks={} mismatches={mismatches}",
                    target.name(),
                    blocks.len()
                );
                if mismatches > 0 {
                    failures.push(format!(
                        "{target:?} {route:?} {order:?}: {mismatches} blocks differ"
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// One 64-block band re-picking every block on both routes through the production entry (MaxRepick) on a Rayon worker,
/// whose stack (2 MiB unless set) holds the kernel's frame with the re-pick's seed records as an engine worker's does.
#[test]
fn a_repick_band_runs_on_a_rayon_worker() {
    let blocks: Vec<_> = (0..64u64)
        .map(|i| block(random_block(i + 700, (i % 14) as u8), i + 700))
        .collect();
    let (rgba, width) = band_of(&blocks.iter().map(|b| b.src).collect::<Vec<_>>());
    let peak = mip_peak(&rgba, width);
    let value_src: Vec<_> = blocks.iter().map(|b| widened(&b.src)).collect();
    let qmask: Vec<_> = blocks.iter().map(|b| b.qmask).collect();
    let base: Vec<u8> = blocks.iter().flat_map(|b| b.base).collect();
    for (route, mask) in [(Route::Value, 0x18), (Route::Peak, 0x1a)] {
        let want: Vec<u8> = blocks
            .iter()
            .flat_map(|b| expected_block(b, route, peak, mask, false).0)
            .collect();
        for target in paths() {
            let (rgba, value_src, qmask, mut out) =
                (rgba.clone(), value_src.clone(), qmask.clone(), base.clone());
            let (tx, rx) = std::sync::mpsc::channel();
            rayon::spawn(move || {
                let n = qmask.len();
                let (keep, no_repick) = (vec![false; n], vec![false; n]);
                let refine = match route {
                    Route::Value => Bc6hRefine::Value {
                        src: &value_src,
                        keep: &keep,
                        no_repick: &no_repick,
                    },
                    Route::Peak => Bc6hRefine::Peak {
                        tones: tone_table(),
                        mip_peak: peak,
                        qmask: &qmask,
                        no_repick: &no_repick,
                    },
                };
                bc6h_refine_band_on(
                    &rgba,
                    width,
                    &mut out,
                    refine,
                    Bc6hRefineItems::MaxRepick,
                    target,
                );
                tx.send(out).expect("the test waits for the worker");
            });
            let out = rx.recv().expect("the worker finishes the band");
            let differing = out
                .chunks(16)
                .zip(want.chunks(16))
                .filter(|(got, want)| got != want)
                .count();
            assert_eq!(
                differing, 0,
                "{target:?} {route:?}: blocks that differ from rrefine's"
            );
        }
    }
}

/// `generated(seed)` as a block of either route; the re-pick moves seeds 0..4 (`repick_mover_*`).
fn mover(seed: u32) -> Block {
    let (base, src) = generated(seed);
    Block {
        base,
        src,
        qmask: peak_qmask(&src),
        keep: false,
    }
}

/// `blocks` as one band on every path, in grouped and in raster order, against `expected_block`.
fn check_one_band(test: &str, blocks: &[Block], no_repick: &[bool], route: Route, items: u32) {
    let srcs: Vec<_> = blocks.iter().map(|b| b.src).collect();
    let (rgba, width) = band_of(&srcs);
    let peak = mip_peak(&rgba, width);
    let want: Vec<_> = blocks
        .iter()
        .zip(no_repick)
        .map(|(b, &n)| expected_block(b, route, peak, items, n))
        .collect();
    for target in paths() {
        for order in [Bc6hBandOrder::Grouped, Bc6hBandOrder::Raster] {
            let (out, probe) = refine_in(blocks, route, peak, items, target, no_repick, order);
            let differing: Vec<_> = (0..blocks.len())
                .filter(|&k| out[k] != want[k].0 || bits(&probe[k]) != bits(&want[k].1))
                .collect();
            assert!(
                differing.is_empty(),
                "{test}: {target:?} {route:?} {order:?} items {items:#x}, {} blocks: {differing:?} differ from rrefine",
                blocks.len()
            );
        }
    }
}

/// The polish jobs of `blocks` as one band on `route` (items 0x18 or 0x1a), in list order.
fn polish_jobs_on(
    route: Route,
    blocks: &[Block],
    no_repick: &[bool],
    target: IspcTarget,
) -> Vec<Bc6hPolishJob> {
    let srcs: Vec<_> = blocks.iter().map(|b| b.src).collect();
    let (rgba, width) = band_of(&srcs);
    let value_src: Vec<_> = srcs.iter().map(widened).collect();
    let keep: Vec<_> = blocks.iter().map(|b| b.keep).collect();
    let qmask: Vec<_> = blocks.iter().map(|b| b.qmask).collect();
    let (refine, items) = match route {
        Route::Value => (
            Bc6hRefine::Value {
                src: &value_src,
                keep: &keep,
                no_repick,
            },
            0x18,
        ),
        Route::Peak => (
            Bc6hRefine::Peak {
                tones: tone_table(),
                mip_peak: mip_peak(&rgba, width),
                qmask: &qmask,
                no_repick,
            },
            0x1a,
        ),
    };
    let mut out: Vec<u8> = blocks.iter().flat_map(|b| b.base).collect();
    bc6h_refine_band_jobs_on(&rgba, width, &mut out, refine, items, target)
}

/// The value route's polish jobs of `blocks` as one band (items 0x18), in list order.
fn polish_jobs(blocks: &[Block], no_repick: &[bool], target: IspcTarget) -> Vec<Bc6hPolishJob> {
    polish_jobs_on(Route::Value, blocks, no_repick, target)
}

/// The polish pool's first list (Note PC1): each re-picked block enters `rrefine`'s chosen seeds at their ranks, and
/// the list is sorted by region count, partition, kernel block and rank, so a gang holds one shape.
fn check_grouped(route: Route) {
    let mut blocks: Vec<_> = (0..64u64)
        .map(|i| match i % 4 {
            0 | 1 => mover(i as u32),
            _ => block(random_block(i + 300, (i % 14) as u8), i + 300),
        })
        .collect();
    blocks[4].keep = true;
    blocks[8].base[0] = (blocks[8].base[0] & !0x1f) | RESERVED_FIELDS[0];
    let no_repick = alternate(64);
    let bases: Vec<u8> = blocks.iter().flat_map(|b| b.base).collect();
    // The peak route has no keep flag, so it does not order by it.
    let keep: Vec<_> = blocks
        .iter()
        .map(|b| b.keep && matches!(route, Route::Value))
        .collect();
    let order = bc6h_band_order(&bases, &keep, &no_repick);
    let kernel_block = |b: u32| order.iter().position(|&o| o == b).unwrap();
    for target in paths() {
        let jobs = polish_jobs_on(route, &blocks, &no_repick, target);
        for (b, block) in blocks.iter().enumerate() {
            let mut own: Vec<_> = jobs.iter().filter(|j| j.block as usize == b).collect();
            own.sort_by_key(|j| j.rank);
            // The peak route has no keep flag.
            let kept = block.keep && matches!(route, Route::Value);
            let left = kept || reserved(&block.base) || no_repick[b];
            let want = match (left, route) {
                (true, _) => Vec::new(),
                (false, Route::Value) => chosen_seeds(&stored(&block.src)),
                (false, Route::Peak) => chosen_seeds_hdr(&block.src),
            };
            let slots: Vec<_> = own.iter().map(|j| j.slot).collect();
            assert_eq!(slots, want, "{target:?}: the jobs of block {b}");
            for (rank, j) in own.iter().enumerate() {
                assert_eq!(usize::from(j.rank), rank, "{target:?}: block {b}");
                // Slots 80 to 83 are the one-region modes.
                assert_eq!(j.regions, if j.slot < 80 { 2 } else { 1 });
            }
        }
        let keys: Vec<_> = jobs
            .iter()
            .map(|j| (j.regions, j.part, kernel_block(j.block), j.rank))
            .collect();
        let shapes: std::collections::BTreeSet<_> = keys.iter().map(|k| (k.0, k.1)).collect();
        assert!(shapes.len() > 8, "{} shapes", shapes.len());
        assert!(
            keys.is_sorted(),
            "{target:?}: the polish jobs are not grouped by shape: {:?}",
            &keys[..16]
        );
    }
}

#[test]
fn the_polish_jobs_are_grouped_by_shape() {
    check_grouped(Route::Value);
}

/// The same on the peak route, whose seeds are chosen by the HDR error and which has no keep flag.
#[test]
fn the_peak_polish_jobs_are_grouped_by_shape() {
    check_grouped(Route::Peak);
}

/// The final pool's first list (Note PC2): every live block once, sorted by region count, partition and kernel block of
/// the shape of its state after the pick, which is the re-pick winner's where one wins and the base's otherwise.
fn check_final_grouped(route: Route) {
    let mut blocks: Vec<_> = (0..64u64)
        .map(|i| match i % 4 {
            0 | 1 => mover(i as u32),
            _ => block(random_block(i + 300, (i % 14) as u8), i + 300),
        })
        .collect();
    blocks[4].keep = true;
    blocks[8].base[0] = (blocks[8].base[0] & !0x1f) | RESERVED_FIELDS[0];
    let no_repick = alternate(64);
    let srcs: Vec<_> = blocks.iter().map(|b| b.src).collect();
    let (rgba, width) = band_of(&srcs);
    let peak = mip_peak(&rgba, width);
    let bases: Vec<u8> = blocks.iter().flat_map(|b| b.base).collect();
    // The peak route has no keep flag, so it does not order by it.
    let kept = |b: &Block| b.keep && matches!(route, Route::Value);
    let keep: Vec<_> = blocks.iter().map(kept).collect();
    let order = bc6h_band_order(&bases, &keep, &no_repick);
    let kernel_block = |b: u32| order.iter().position(|&o| o == b).unwrap();
    // The state's shape: the winner's, from the re-pick alone (item 0x10), else the base's.
    let shapes: Vec<_> = blocks
        .iter()
        .enumerate()
        .map(|(k, b)| {
            if kept(b) || reserved(&b.base) {
                return None;
            }
            let (state, _) = expected_block(b, route, peak, ITEM_REPICK, no_repick[k]);
            regions_and_part(&state)
        })
        .collect();
    let moved = blocks
        .iter()
        .zip(&shapes)
        .filter(|(b, s)| s.is_some() && **s != regions_and_part(&b.base))
        .count();
    assert!(moved >= 6, "{moved} blocks change shape");
    let live: Vec<u32> = (0..64).filter(|&k| shapes[k as usize].is_some()).collect();
    let items = match route {
        Route::Value => 0x18,
        Route::Peak => 0x1a,
    };
    let value_src: Vec<_> = srcs.iter().map(widened).collect();
    let qmask: Vec<_> = blocks.iter().map(|b| b.qmask).collect();
    for target in paths() {
        let refine = match route {
            Route::Value => Bc6hRefine::Value {
                src: &value_src,
                keep: &keep,
                no_repick: &no_repick,
            },
            Route::Peak => Bc6hRefine::Peak {
                tones: tone_table(),
                mip_peak: peak,
                qmask: &qmask,
                no_repick: &no_repick,
            },
        };
        let mut out = bases.clone();
        let jobs = bc6h_refine_band_final_jobs_on(&rgba, width, &mut out, refine, items, target);
        let mut entered: Vec<u32> = jobs.iter().map(|j| j.block).collect();
        entered.sort_unstable();
        assert_eq!(entered, live, "{target:?}: the blocks of the final list");
        for j in &jobs {
            let want = shapes[j.block as usize].unwrap();
            assert_eq!((j.regions, j.part), want, "{target:?}: block {}", j.block);
        }
        let keys: Vec<_> = jobs
            .iter()
            .map(|j| (j.regions, j.part, kernel_block(j.block)))
            .collect();
        assert!(
            keys.is_sorted(),
            "{target:?}: the final jobs are not grouped by the winner's shape: {:?}",
            &keys[..16.min(keys.len())]
        );
    }
}

#[test]
fn the_final_sweeps_are_grouped_by_the_winner() {
    check_final_grouped(Route::Value);
    check_final_grouped(Route::Peak);
}

/// Among re-pick seeds of equal error the lowest slot wins, not the first in rank order: seed 83 (the 16-bit one-region
/// mode) is exact from the start and ranks first, seed 2 becomes exact in the polish, and mode 2 is written.
#[test]
fn equal_errors_take_the_lower_slot() {
    let b = ValueBlock::of_halves([0; 16], &[[3, 0, 0]; 16]);
    // Hand values: mode 2 (field 00010) and the bytes rrefine writes.
    let want = [
        0x02, 0, 0, 0, 0x08, 0, 0, 0, 0x80, 0, 0x94, 0x24, 0x49, 0x92, 0x24, 0x49,
    ];
    assert_eq!(b.error_of(&want), Some(0));
    for mask in [ITEM_REPICK, ITEM_REPICK | ITEM_JOINT] {
        assert_eq!(rust_value_items(&b, mask).0, want, "rrefine, {mask:#x}");
        for target in paths() {
            let items = Items {
                mask,
                no_repick: &[false],
            };
            let (out, _) = kernel_value(&[b], items, target, Bc6hBandOrder::Grouped);
            assert_eq!(out, [want], "{target:?}, {mask:#x}");
        }
    }
}

/// Bands whose last gang is partly filled, with one re-picked block among 16 and with none, and a 4-block band whose
/// blocks are all kept (value route) or all reserved modes: no job enters either pool.
#[test]
fn small_and_sparse_bands_match_rust() {
    for (route, items) in [(Route::Value, 0x18), (Route::Peak, 0x1a)] {
        for n in [1, 3, 17] {
            let blocks: Vec<_> = (0..n).map(mover).collect();
            check_one_band("small", &blocks, &every(blocks.len()), route, items);
        }
        let blocks: Vec<_> = (0..16).map(mover).collect();
        let one: Vec<_> = (0..16).map(|k| k != 2).collect();
        check_one_band("sparse", &blocks, &one, route, items);
        check_one_band("none", &blocks, &[true; 16], route, items);
        let mut reserved: Vec<_> = (0..4).map(mover).collect();
        for b in &mut reserved {
            b.base[0] = (b.base[0] & !0x1f) | RESERVED_FIELDS[1];
        }
        check_one_band("all reserved", &reserved, &every(4), route, items);
        if matches!(route, Route::Value) {
            let mut kept: Vec<_> = (0..4).map(mover).collect();
            kept.iter_mut().for_each(|b| b.keep = true);
            check_one_band("all kept", &kept, &every(4), route, items);
        }
    }
}

/// All meaningful item combinations (the four of production among them) plus selected ignored-bit combinations (0x04,
/// 0x20 on top of them), on both routes, with every block re-picking and with none.
#[test]
fn every_mask_matches_rust() {
    let blocks: Vec<_> = (0..4)
        .map(mover)
        .chain((0..5).map(|i| block(random_block(600 + i, 3 * i as u8), 600 + i)))
        .collect();
    // A re-pick alone moves a mover, so a mask whose re-pick is dropped shows.
    for b in &blocks[..4] {
        assert_ne!(expected_block(b, Route::Value, 0.0, 0x10, false).0, b.base);
    }
    // A joint search alone moves a mover, so an ignored bit that reads as 0x08 shows under 0x14 with the re-pick skipped.
    assert!(blocks[..4]
        .iter()
        .any(|b| expected_block(b, Route::Value, 0.0, 0x08, true).0 != b.base));
    for route in [Route::Value, Route::Peak] {
        for items in [
            0x00, 0x02, 0x08, 0x0a, 0x10, 0x12, 0x18, 0x1a, 0xff, 0x04, 0x06, 0x0c, 0x14, 0x1c,
            0x1e, 0x20, 0x34,
        ] {
            for skip in [false, true] {
                let no_repick = vec![skip; blocks.len()];
                check_one_band("mask", &blocks, &no_repick, route, items);
            }
        }
    }
}

/// `generated` seeds whose bytes change, under 0x10 and under 0x18, when a seed is polished by up to 4 sweeps instead
/// of 3 (a search with rrefine's own knob over seeds in order, the first four).
const FOURTH_POLISH_SWEEP_SEEDS: [u32; 4] = [
    POLISH_FOURTH_VALUE[0].1,
    POLISH_FOURTH_VALUE[1].1,
    POLISH_FOURTH_VALUE[2].1,
    POLISH_FOURTH_VALUE[3].1,
];
/// `generated` seeds whose joint search still accepts a move in a ninth sweep, under 0x08 and under 0x18 (the same
/// search, the first four of each).
const NINTH_SWEEP_SEEDS: [u32; 4] = [56, 360, 368, 927];
const NINTH_SWEEP_REPICK_SEEDS: [u32; 4] = [123, 327, 502, 637];

/// The polish stops after 3 sweeps and the joint search after 8, on blocks where one more sweep writes other bytes.
#[test]
fn the_sweep_limits_hold() {
    let check = |test: &str, seeds: [u32; 4], mask: u32| {
        let blocks = seeds.map(generated_value);
        let items = Items {
            mask,
            no_repick: &every(4),
        };
        check_value_items(test, &blocks, &[1, 4], items);
        blocks
    };
    check("fourth-polish", FOURTH_POLISH_SWEEP_SEEDS, ITEM_REPICK);
    check("fourth-polish", FOURTH_POLISH_SWEEP_SEEDS, 0x18);
    for (seeds, mask) in [(NINTH_SWEEP_SEEDS, 0x08), (NINTH_SWEEP_REPICK_SEEDS, 0x18)] {
        for b in check("ninth-sweep", seeds, mask) {
            // A search that starts from the written block runs the ninth sweep first.
            let written = ValueBlock {
                base: rust_value_items(&b, mask).0,
                ..b
            };
            assert_ne!(rust_value(&written).0, written.base, "no ninth sweep");
        }
    }
}

/// A kept block and a reserved mode between re-picked ones: both keep their bytes, and the others are `rrefine`'s.
#[test]
fn a_reserved_mode_and_a_kept_block_keep_their_bytes() {
    let mut blocks: Vec<_> = (0..5).map(mover).collect();
    blocks[1].keep = true;
    blocks[3].base[0] = (blocks[3].base[0] & !0x1f) | RESERVED_FIELDS[1];
    check_one_band("left", &blocks, &every(5), Route::Value, 0x18);
    let want = [0, 2, 4].map(|k| expected_block(&blocks[k], Route::Value, 0.0, 0x18, false).0);
    assert!(want
        .iter()
        .zip([0, 2, 4])
        .all(|(w, k)| *w != blocks[k].base));
    for target in paths() {
        let jobs = polish_jobs(&blocks, &every(5), target);
        let entered: std::collections::BTreeSet<_> = jobs.iter().map(|j| j.block).collect();
        assert!(
            entered.into_iter().eq([0, 2, 4]),
            "{target:?}: a left block is polished"
        );
    }
}

/// The production re-pick on both routes and every path in a thread with a 512 KiB stack, the wrapper and the kernel's
/// helpers included (the kernel's own chain is held to 393,216 bytes, Note PC2).
#[test]
fn a_repick_fits_a_small_stack() {
    let blocks: Vec<_> = (0..35).map(mover).collect();
    let (rgba, width) = band_of(&blocks.iter().map(|b| b.src).collect::<Vec<_>>());
    let mip_peak = mip_peak(&rgba, width);
    let src: Vec<_> = blocks.iter().map(|b| widened(&b.src)).collect();
    let qmask: Vec<_> = blocks.iter().map(|b| b.qmask).collect();
    let (keep, no_repick) = (every(35), every(35));
    let value = Bc6hRefine::Value {
        src: &src,
        keep: &keep,
        no_repick: &no_repick,
    };
    let peak = Bc6hRefine::Peak {
        tones: tone_table(),
        mip_peak,
        qmask: &qmask,
        no_repick: &no_repick,
    };
    for (route, refine, mask) in [(Route::Value, value, 0x18), (Route::Peak, peak, 0x1a)] {
        let want: Vec<u8> = blocks
            .iter()
            .flat_map(|b| expected_block(b, route, mip_peak, mask, false).0)
            .collect();
        for target in paths() {
            let mut out: Vec<u8> = blocks.iter().flat_map(|b| b.base).collect();
            std::thread::scope(|s| {
                let run = || {
                    let items = Bc6hRefineItems::MaxRepick;
                    bc6h_refine_band_on(&rgba, width, &mut out, refine, items, target);
                };
                std::thread::Builder::new()
                    .stack_size(512 * 1024)
                    .spawn_scoped(s, run)
                    .expect("a thread starts");
            });
            assert!(out == want, "{target:?} {route:?}");
        }
    }
}

/// The peak route's polish stops after 3 sweeps and its final search after 8: blocks where one more sweep writes other
/// bytes (`rrefine`'s polish knob and its `NinthSweep` mutation, `POLISH_FOURTH_HDR` and the lists after it), each alone
/// at its own peak.
#[test]
fn the_peak_sweep_limits_hold() {
    let all = ITEM_NEIGH | ITEM_JOINT | ITEM_REPICK;
    for (test, seeds, items) in [
        ("peak-fourth-polish", POLISH_FOURTH_HDR, all),
        ("peak-ninth-sweep", NINTH_SWEEP_HDR, ITEM_NEIGH | ITEM_JOINT),
        ("peak-ninth-sweep-repick", NINTH_SWEEP_REPICK_HDR, all),
    ] {
        assert!(!seeds.is_empty(), "{test}");
        let bands: Vec<_> = seeds
            .iter()
            .map(|&(_, seed)| PeakBand::own_peak(vec![generated_peak(seed)]))
            .collect();
        check_peak_items(test, &bands, items, items & ITEM_REPICK != 0);
    }
}

/// The peak route admits each record on its own: the witnesses are blocks whose bytes change when `rrefine`'s re-pick
/// admits its polished seeds without the guard (`GUARD_POLISHED_HDR`) or its unpolished ones (`GUARD_RESERVE_HDR`), each
/// alone at its own peak and all in one band.
#[test]
fn the_guard_judges_every_record() {
    let items = ITEM_NEIGH | ITEM_JOINT | ITEM_REPICK;
    for (test, seeds) in [
        ("guard-polished", GUARD_POLISHED_HDR),
        ("guard-reserve", GUARD_RESERVE_HDR),
    ] {
        assert!(!seeds.is_empty(), "{test}");
        let blocks: Vec<_> = seeds.iter().map(|&(_, s)| generated_peak(s)).collect();
        let mut bands: Vec<_> = blocks
            .iter()
            .map(|&b| PeakBand::own_peak(vec![b]))
            .collect();
        bands.push(PeakBand::own_peak(blocks));
        check_peak_items(test, &bands, items, true);
    }
}

/// A job reads the guard floors and mask of its own block, not those of the block at its place in the list: one band of
/// the guard witnesses and their neighbours, whose blocks have 15 different floors and sort into another order.
#[test]
fn floors_follow_their_job() {
    let seeds: Vec<u32> = [
        GUARD_POLISHED_HDR,
        GUARD_RESERVE_HDR,
        POLISHED_ONLY_HDR,
        POLISH_FOURTH_HDR,
    ]
    .into_iter()
    .flatten()
    .map(|&(_, s)| s)
    .chain([116, 183, 198, 2, 4, 5, 7, 8])
    .collect::<std::collections::BTreeSet<_>>()
    .into_iter()
    .collect();
    let mut blocks: Vec<_> = seeds.iter().map(|&s| generated_peak(s)).collect();
    // One bright texel puts a texel into a block's guard mask; the smooth sources have none.
    let spiky: Vec<_> = blocks
        .iter()
        .enumerate()
        .map(|(i, &b)| {
            let mut b = b;
            b.src[i % 16] = [0x5a00; 3];
            b
        })
        .collect();
    blocks.extend(spiky);
    // The guard fixtures: blocks whose moves the guard refuses at a qualifying texel, so a wrong mask or wrong floors
    // admit a move.
    let guarded = hdr_cases()
        .into_iter()
        .chain(trial_repick_hdr_cases())
        .filter(|c| {
            [
                "qualifying_",
                "nonqualifying_",
                "original_block_peak",
                "trial_guard",
                "trial_unity_guard",
            ]
            .iter()
            .any(|p| c.name.starts_with(p))
        })
        .map(|c| PeakBlock {
            base: c.base,
            src: c.src,
        });
    blocks.extend(guarded);
    let band = PeakBand::own_peak(blocks);
    let floors: std::collections::BTreeSet<_> = band
        .blocks
        .iter()
        .map(|b| {
            let dec = decode_block(&b.base).expect("a valid base");
            guard_floors(&b.src, &dec, peak_qmask(&b.src), band.mip_peak)
                .1
                .to_bits()
        })
        .collect();
    assert!(floors.len() >= 15, "{} floors", floors.len());
    // Blocks of one shape key differ in their mask, so a job that read the mask of the block at its place in the list
    // would be told.
    let as_blocks: Vec<_> = band
        .blocks
        .iter()
        .map(|b| Block {
            base: b.base,
            src: b.src,
            qmask: peak_qmask(&b.src),
            keep: false,
        })
        .collect();
    let target = paths().next().expect("a path");
    let jobs = polish_jobs_on(Route::Peak, &as_blocks, &every(as_blocks.len()), target);
    let mut masks = std::collections::BTreeMap::<(u8, u8), std::collections::BTreeSet<u16>>::new();
    for j in &jobs {
        masks
            .entry((j.regions, j.part))
            .or_default()
            .insert(as_blocks[j.block as usize].qmask);
    }
    assert!(
        masks.values().any(|m| m.len() >= 2),
        "no shape key holds blocks of two masks: {masks:?}, masks {:?}",
        as_blocks.iter().map(|b| b.qmask).collect::<Vec<_>>()
    );
    check_peak_items(
        "floors",
        &[band],
        ITEM_NEIGH | ITEM_JOINT | ITEM_REPICK,
        true,
    );
}

/// A reserved mode and a block that skips the re-pick between re-picked neighbours, on the peak route: neither enters the
/// job list, both keep `rrefine`'s bytes (the skipped one runs the sweeps only).
#[test]
fn a_reserved_mode_and_a_skipped_block_keep_their_peak_bytes() {
    let mut blocks: Vec<_> = (0..9).map(mover).collect();
    blocks[3].base[0] = (blocks[3].base[0] & !0x1f) | RESERVED_FIELDS[1];
    let mut no_repick = every(9);
    no_repick[1] = true;
    check_one_band("peak-left", &blocks, &no_repick, Route::Peak, 0x1a);
    let (rgba, width) = band_of(&blocks.iter().map(|b| b.src).collect::<Vec<_>>());
    let peak = mip_peak(&rgba, width);
    let re_picked: [u32; 7] = [0, 2, 4, 5, 6, 7, 8];
    let moved = re_picked
        .iter()
        .filter(|&&k| {
            expected_block(&blocks[k as usize], Route::Peak, peak, 0x1a, false).0
                != blocks[k as usize].base
        })
        .count();
    assert!(moved >= 3, "{moved} re-picked blocks move");
    for target in paths() {
        let jobs = polish_jobs_on(Route::Peak, &blocks, &no_repick, target);
        let entered: std::collections::BTreeSet<_> = jobs.iter().map(|j| j.block).collect();
        assert!(
            entered.into_iter().eq(re_picked),
            "{target:?}: a left block is polished"
        );
    }
}

/// The scratch is given exactly where the item bits say (Note PC1): on the value route when items has 0x08 or 0x10, on the
/// peak route when it has 0x02, 0x08 or 0x10; every other mask only probes.
#[test]
fn the_scratch_is_given_where_the_items_read_it() {
    let blocks = [mover(0)];
    let srcs = [blocks[0].src];
    let (rgba, width) = band_of(&srcs);
    let peak = mip_peak(&rgba, width);
    let value_src = [widened(&srcs[0])];
    let qmask = [blocks[0].qmask];
    let target = paths().next().expect("a path");
    for route in [Route::Value, Route::Peak] {
        let read = match route {
            Route::Value => 0x18,
            Route::Peak => 0x1a,
        };
        for items in 0..=0xffu32 {
            let refine = match route {
                Route::Value => Bc6hRefine::Value {
                    src: &value_src,
                    keep: &[false],
                    no_repick: &[false],
                },
                Route::Peak => Bc6hRefine::Peak {
                    tones: tone_table(),
                    mip_peak: peak,
                    qmask: &qmask,
                    no_repick: &[false],
                },
            };
            let mut out = blocks[0].base.to_vec();
            let calls = bc6h_record_kernel_calls(|| {
                bc6h_refine_band_probe_on(&rgba, width, &mut out, refine, items, target);
            });
            assert_eq!(calls.len(), 1);
            assert_eq!(
                !calls[0].scratch.is_empty(),
                items & read != 0,
                "{route:?} items {items:#x}"
            );
        }
    }
}

/// A winner the re-pick installs and no sweep moves is written (item 0x10 alone runs no sweep, and the movers include
/// blocks whose full search writes the winner as it is): the state is changed by the pick, not by a sweep.
#[test]
fn a_winner_that_never_moves_is_written() {
    let blocks: Vec<_> = (0..8).map(mover).collect();
    let (rgba, width) = band_of(&blocks.iter().map(|b| b.src).collect::<Vec<_>>());
    let peak = mip_peak(&rgba, width);
    for (route, full) in [(Route::Value, 0x18), (Route::Peak, 0x1a)] {
        let mut written = 0;
        let mut unmoved = 0;
        for b in &blocks {
            let winner = expected_block(b, route, peak, 0x10, false).0;
            written += usize::from(winner != b.base);
            unmoved += usize::from(
                winner != b.base && expected_block(b, route, peak, full, false).0 == winner,
            );
        }
        assert!(written >= 3, "{route:?}: {written} blocks re-picked");
        assert!(unmoved >= 1, "{route:?}: no winner the sweeps leave alone");
        check_one_band("winner-alone", &blocks, &every(8), route, 0x10);
        check_one_band("winner-swept", &blocks, &every(8), route, full);
    }
}

/// A block whose base already decodes to its source changes in no sweep, and a reserved mode between swept neighbours is
/// left: both keep their exact bytes. A pin of existing behaviour, not a guard: writing an unchanged valid base back gives
/// the same bytes, so no mutation catches it.
#[test]
fn a_block_that_never_changes_keeps_its_base() {
    let exact = |seed: u64, mode: u8| {
        let base = random_block(seed, mode);
        Block {
            base,
            src: bcdec(&base),
            qmask: peak_qmask(&bcdec(&base)),
            keep: false,
        }
    };
    let mut blocks = vec![
        exact(1, 3),
        exact(2, 11),
        exact(3, 0),
        exact(4, 7),
        exact(5, 12),
    ];
    blocks[2].base[0] = (blocks[2].base[0] & !0x1f) | RESERVED_FIELDS[2];
    for route in [Route::Value, Route::Peak] {
        for items in [0x08, 0x0a, 0x18, 0x1a, 0xff] {
            let (rgba, width) = band_of(&blocks.iter().map(|b| b.src).collect::<Vec<_>>());
            let peak = mip_peak(&rgba, width);
            for b in &blocks {
                assert_eq!(expected_block(b, route, peak, items, false).0, b.base);
            }
            check_one_band("unchanged", &blocks, &every(5), route, items);
            check_one_band("unchanged-skipped", &blocks, &[true; 5], route, items);
        }
    }
}

/// One block of zero source and its own base, for the refusal tests.
fn one_block() -> (Vec<[u16; 4]>, Vec<u8>) {
    (vec![[0, 0, 0, 0x3c00]; 16], random_block(1, 0).to_vec())
}

fn refuse_value(
    rgba: &[[u16; 4]],
    width: u32,
    out: &mut [u8],
    src: &[[f32; 48]],
    keep: &[bool],
    no_repick: &[bool],
) {
    bc6h_refine_band(
        rgba,
        width,
        out,
        Bc6hRefine::Value {
            src,
            keep,
            no_repick,
        },
        Bc6hRefineItems::Max,
    );
}

fn refuse_peak(rgba: &[[u16; 4]], tones: &[[f64; 13]], qmask: &[u16], no_repick: &[bool]) {
    let mut out = random_block(1, 0).to_vec();
    bc6h_refine_band(
        rgba,
        4,
        &mut out,
        Bc6hRefine::Peak {
            tones,
            mip_peak: 1.0,
            qmask,
            no_repick,
        },
        Bc6hRefineItems::Max,
    );
}

#[test]
#[should_panic(expected = "a source RGB half exceeds 0x7BFF")]
fn a_peak_band_with_an_infinite_half_is_refused() {
    let (mut rgba, _) = one_block();
    rgba[9][2] = 0x7c00;
    refuse_peak(&rgba, tone_table(), &[0], &[true]);
}

#[test]
#[should_panic(expected = "a decode half exceeds 0x7BFF")]
fn a_probe_decode_with_an_infinite_half_is_refused() {
    let (rgba, _) = one_block();
    let mut dec = [[0u16; 3]; 16];
    dec[3][1] = 0x7c00;
    bc6h_metric_probe_on(
        &rgba,
        4,
        Bc6hMetricProbeInputs {
            dec: &[dec],
            value_src: None,
            tones: None,
            qmask: &[0],
            mip_peak: 1.0,
        },
        ispc_target(),
    );
}

#[test]
#[should_panic(expected = "a source RGB half exceeds 0x7BFF")]
fn a_probe_of_the_hdr_metric_with_an_infinite_source_half_is_refused() {
    let (mut rgba, _) = one_block();
    rgba[15][1] = 0x7c00;
    bc6h_metric_probe_on(
        &rgba,
        4,
        Bc6hMetricProbeInputs {
            dec: &[[[0x3c00; 3]; 16]],
            value_src: None,
            tones: Some(tone_table()),
            qmask: &[0],
            mip_peak: 1.0,
        },
        ispc_target(),
    );
}

#[test]
#[should_panic(expected = "a decode half exceeds 0x7BFF")]
fn a_probe_of_the_value_metric_with_an_infinite_decode_half_is_refused() {
    let (rgba, _) = one_block();
    let mut dec = [[0u16; 3]; 16];
    dec[7][0] = 0x7c00;
    bc6h_metric_probe_on(
        &rgba,
        4,
        Bc6hMetricProbeInputs {
            dec: &[dec],
            value_src: Some(&[[0.0; 48]]),
            tones: None,
            qmask: &[0],
            mip_peak: 1.0,
        },
        ispc_target(),
    );
}

#[test]
#[should_panic(expected = "a source RGB half exceeds 0x7BFF")]
fn a_probe_of_both_metrics_with_an_infinite_source_half_is_refused() {
    let (mut rgba, _) = one_block();
    rgba[0][0] = 0x7c00;
    bc6h_metric_probe_on(
        &rgba,
        4,
        Bc6hMetricProbeInputs {
            dec: &[[[0x3c00; 3]; 16]],
            value_src: Some(&[[0.0; 48]]),
            tones: Some(tone_table()),
            qmask: &[0],
            mip_peak: 1.0,
        },
        ispc_target(),
    );
}

#[test]
#[should_panic(expected = "width must be a positive multiple of 4")]
fn a_width_not_a_multiple_of_4_is_refused() {
    let (rgba, mut out) = one_block();
    refuse_value(&rgba[..12], 3, &mut out, &[[0.0; 48]], &[false], &[true]);
}

#[test]
#[should_panic(expected = "pixel count does not match width*4")]
fn a_short_band_is_refused() {
    let (rgba, mut out) = one_block();
    refuse_value(&rgba[..15], 4, &mut out, &[[0.0; 48]], &[false], &[true]);
}

#[test]
#[should_panic(expected = "out must hold 16 bytes per block")]
fn a_short_out_is_refused() {
    let (rgba, mut out) = one_block();
    refuse_value(&rgba, 4, &mut out[..15], &[[0.0; 48]], &[false], &[true]);
}

/// The probe hook checks the band before it sizes the probe from `width` (a pin: the export's own check also refuses).
#[test]
#[should_panic(expected = "out must hold 16 bytes per block")]
fn the_probe_hook_refuses_a_short_out() {
    let (rgba, mut out) = one_block();
    bc6h_refine_band_probe_on(
        &rgba,
        4,
        &mut out[..15],
        Bc6hRefine::Value {
            src: &[[0.0; 48]],
            keep: &[false],
            no_repick: &[true],
        },
        0x08,
        ispc_target(),
    );
}

#[test]
#[should_panic(expected = "one value source per block")]
fn a_short_value_source_is_refused() {
    let (rgba, mut out) = one_block();
    refuse_value(&rgba, 4, &mut out, &[], &[false], &[true]);
}

#[test]
#[should_panic(expected = "one keep flag per block")]
fn a_short_keep_is_refused() {
    let (rgba, mut out) = one_block();
    refuse_value(&rgba, 4, &mut out, &[[0.0; 48]], &[], &[true]);
}

#[test]
#[should_panic(expected = "one re-pick flag per block")]
fn a_short_no_repick_is_refused() {
    let (rgba, mut out) = one_block();
    refuse_value(&rgba, 4, &mut out, &[[0.0; 48]], &[false], &[]);
}

#[test]
#[should_panic(expected = "one qualification mask per block")]
fn a_short_qmask_is_refused() {
    let (rgba, _) = one_block();
    refuse_peak(&rgba, tone_table(), &[], &[true]);
}

#[test]
#[should_panic(expected = "the tone table has 0x7C00 rows")]
fn a_short_tone_table_is_refused() {
    let (rgba, _) = one_block();
    refuse_peak(&rgba, &tone_table()[..BC6H_TONE_ROWS - 1], &[0], &[true]);
}

/// The 39 squared tone differences of one texel (624 per block), exposures outer and channels inner (`Hdr::texel`'s order).
fn texel_terms(s: &Rgb, d: &Rgb) -> [f64; 39] {
    let tones = tone_table();
    let mut terms = [0.0; 39];
    for x in 0..13 {
        for c in 0..3 {
            let diff = tones[usize::from(s[c])][x] - tones[usize::from(d[c])][x];
            terms[3 * x + c] = diff * diff;
        }
    }
    terms
}

/// A block's error summed in an order other than `Hdr::block`'s: `Flat` runs one sum over all 624 terms (the texel sums
/// folded into the outer sum), `Tree` adds the 16 texel sums as a balanced tree. `Rust` is `Hdr::block`'s own order, the
/// control that shows the copy of the texel terms is right: each texel one chain of 39 terms, the 16 folded in order.
#[derive(Clone, Copy)]
enum SumOrder {
    Rust,
    Flat,
    Tree,
    /// The texels folded from the last to the first.
    Reversed,
    /// The channels of every texel added blue first.
    Channels,
}

fn other_order_error(src: &[Rgb; 16], dec: &[Rgb; 16], order: SumOrder) -> f64 {
    match order {
        SumOrder::Rust => {
            let mut acc = 0.0;
            for t in 0..16 {
                let mut texel = 0.0;
                for term in texel_terms(&src[t], &dec[t]) {
                    texel += term;
                }
                acc += texel;
            }
            acc
        }
        SumOrder::Flat => {
            let mut acc = 0.0;
            for t in 0..16 {
                for term in texel_terms(&src[t], &dec[t]) {
                    acc += term;
                }
            }
            acc
        }
        SumOrder::Reversed => {
            let mut acc = 0.0;
            for t in (0..16).rev() {
                let mut texel = 0.0;
                for term in texel_terms(&src[t], &dec[t]) {
                    texel += term;
                }
                acc += texel;
            }
            acc
        }
        SumOrder::Channels => {
            let mut acc = 0.0;
            for t in 0..16 {
                let mut texel = 0.0;
                let terms = texel_terms(&src[t], &dec[t]);
                for x in 0..13 {
                    for c in (0..3).rev() {
                        texel += terms[3 * x + c];
                    }
                }
                acc += texel;
            }
            acc
        }
        SumOrder::Tree => {
            let mut level: Vec<f64> = (0..16)
                .map(|t| {
                    let mut acc = 0.0;
                    for term in texel_terms(&src[t], &dec[t]) {
                        acc += term;
                    }
                    acc
                })
                .collect();
            while level.len() > 1 {
                level = level.chunks(2).map(|p| p[0] + p[1]).collect();
            }
            level[0]
        }
    }
}

/// Blocks whose 16 texel errors differ by orders of magnitude, with one large among small at each of the 16 places in
/// turn: the source is the base's decode, each texel moved by a few ulps at a scale of its own, the block's turn texel
/// moved far.
fn order_sensitive_blocks(count: usize, salt: u64) -> Vec<Block> {
    let mut state = salt.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut blocks = Vec::new();
    while blocks.len() < count {
        let i = blocks.len();
        let base = random_block(next(), (i % 14) as u8);
        let Some(dec) = decode_block(&base) else {
            continue;
        };
        let mut src = dec;
        for (t, texel) in src.iter_mut().enumerate() {
            for half in texel.iter_mut() {
                let r = next();
                let h = u32::from(*half);
                let h = if t == i % 16 {
                    (h + 0x0600 + (r % 0x300) as u32) % 0x7bff
                } else {
                    let step = 1 + (r >> 8) as u32 % (1 << (r % 9));
                    if r & 1 == 0 {
                        (h + step).min(0x7bff)
                    } else {
                        h.saturating_sub(step)
                    }
                };
                *half = h as u16;
            }
        }
        // A bright texel puts texels into the guard mask, so the floors are the lesser of two luminances.
        if i % 2 == 0 {
            src[(i / 2 + 5) % 16] = [0x5a00 + (next() % 0x100) as u16, 0x5900, 0x5b00];
        }
        blocks.push(Block {
            base,
            qmask: peak_qmask(&src),
            src,
            keep: false,
        });
    }
    blocks
}

/// The peak route's base error and state error, bit for bit against `Hdr::block` (Note PC2). The kernel sums a block's
/// 16 texel errors in several places and the compiler may add in any order under fast-math; each place has one order per
/// target, which this fixes: the pick pass's sum of the base's error (record 0), and the error of the state a pass leaves
/// in record 8, whose chain of accepted moves runs through the polish's and the final sweeps' sums (`bc6r_hdr_fold`).
/// Where the blocks differ from `Hdr::block` under another order, the check is shown to be able to see it. The order is
/// fixed per target in the committed objects, so 2,000 blocks show a wrong one; the same check on 20,000 blocks (items
/// 0x10) and 4,000 (items 0x1A) was run once, at be6352b88, and found every sum in Rust's order.
#[test]
fn the_base_error_is_summed_in_rusts_order() {
    let blocks = order_sensitive_blocks(2_000, 7);
    let live: Vec<usize> = (0..blocks.len())
        .filter(|&k| !reserved(&blocks[k].base))
        .collect();
    assert_eq!(live.len(), blocks.len());
    let decs: Vec<[Rgb; 16]> = blocks
        .iter()
        .map(|b| decode_block(&b.base).unwrap())
        .collect();
    let want: Vec<f64> = (0..blocks.len())
        .map(|k| hdr_error(&blocks[k].src, &decs[k]))
        .collect();
    for k in 0..blocks.len() {
        assert_eq!(
            other_order_error(&blocks[k].src, &decs[k], SumOrder::Rust).to_bits(),
            want[k].to_bits(),
            "block {k}: the control order is not Hdr::block's"
        );
    }
    // The first two move the whole sum, so most blocks show them; the others move one step of it.
    for (name, order, share) in [
        ("flat", SumOrder::Flat, 2),
        ("tree", SumOrder::Tree, 2),
        ("reversed", SumOrder::Reversed, 4),
        ("channels", SumOrder::Channels, 4),
    ] {
        let differ = (0..blocks.len())
            .filter(|&k| {
                other_order_error(&blocks[k].src, &decs[k], order).to_bits() != want[k].to_bits()
            })
            .count();
        println!("ORDER {name} blocks={} differ={differ}", blocks.len());
        assert!(
            differ * share > blocks.len(),
            "the {name} order differs on only {differ} blocks"
        );
    }
    let spread = |size: usize, items: u32| {
        for target in paths() {
            let (mut written, mut checked) = (0, 0);
            for (b, chunk) in blocks[..size].chunks(250).enumerate() {
                let srcs: Vec<_> = chunk.iter().map(|b| b.src).collect();
                let (rgba, width) = band_of(&srcs);
                let peak = mip_peak(&rgba, width);
                let qmask: Vec<_> = chunk.iter().map(|b| b.qmask).collect();
                let no_repick = vec![false; chunk.len()];
                let refine = Bc6hRefine::Peak {
                    tones: tone_table(),
                    mip_peak: peak,
                    qmask: &qmask,
                    no_repick: &no_repick,
                };
                let bases: Vec<u8> = chunk.iter().flat_map(|b| b.base).collect();
                let mut out = bases.clone();
                let errors =
                    bc6h_refine_band_state_errors_on(&rgba, width, &mut out, refine, items, target);
                for (k, e) in errors.iter().enumerate() {
                    let at = b * 250 + k;
                    checked += 1;
                    assert_eq!(
                        e.base,
                        want[at].to_bits(),
                        "{target:?} items {items:#x} block {at}: the base error is {} for Rust's {}",
                        f64::from_bits(e.base),
                        want[at]
                    );
                    let (floors, max_floor) =
                        guard_floors(&chunk[k].src, &decs[at], chunk[k].qmask, peak);
                    let want_floors: [u32; 17] = std::array::from_fn(|i| {
                        if i < 16 {
                            floors[i].to_bits()
                        } else {
                            max_floor.to_bits()
                        }
                    });
                    assert_eq!(
                        e.floors, want_floors,
                        "{target:?} items {items:#x} block {at}: the guard floors"
                    );
                    let mut now = [0; 16];
                    now.copy_from_slice(&out[16 * k..16 * k + 16]);
                    written += usize::from(now != chunk[k].base);
                    // An unchanged block keeps its base, and its state still holds that base's error.
                    let dec = decode_block(&now).unwrap();
                    assert_eq!(
                        e.state,
                        hdr_error(&chunk[k].src, &dec).to_bits(),
                        "{target:?} items {items:#x} block {at}: the state's error"
                    );
                }
            }
            println!(
                "STATE {target:?} items {items:#x} blocks={checked} written_checked={written}"
            );
            assert!(
                written >= size / 20,
                "{target:?} items {items:#x}: only {written} blocks written"
            );
        }
    };
    spread(2_000, 0x10);
    spread(400, 0x1a);
}
