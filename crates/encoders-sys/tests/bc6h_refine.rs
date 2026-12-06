//! The BC6H refine kernel against `rrefine`, its Rust reference: the metric probe's value error, HDR error and guard
//! floors equal the oracles bit for bit on every path, including blocks where a fused multiply-add or another
//! association would change the bits (plan 3.4-bc6h-ispc-refine D4). The refine must not depend on the ISPC path, so
//! nothing here skips on an Intel CPU. The refine export's block model (unpack, pack, decode) is checked against
//! `bcdec_rs`, an independent decoder.
//!
//! Each parity check prints one `PARITY <test> <path> blocks=<n> mismatches=<m> max_rel_diff=<r>` line per path, and each
//! refine check one `REFINE <test> <route> <path> blocks=<n> mismatches=<m>` line (read with `--nocapture`).

use encoders_sys::{
    bc6h_metric_probe_on, bc6h_refine_band, bc6h_refine_band_on, bc6h_refine_band_probe_on,
    ispc_target, Bc6hMetricProbeInputs, Bc6hRefine, Bc6hRefineItems, Bc6hRefineProbe, IspcTarget,
    BC6H_TONE_ROWS,
};
use rrefine::bc6h::oracle::witness::{association_blocks, generated, random_block};
use rrefine::bc6h::oracle::{decode_block, guard_floors, hdr_error, value_error};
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
    let value = |p: &Bc6hRefineProbe| {
        (u128::from(p.value_err[1]) << 64 | u128::from(p.value_err[0])) as f64
    };
    let pairs = [(value(got), value(want)), (got.hdr_err, want.hdr_err)]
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
        .fold(0.0, f64::max)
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
    // Hand values: half 0x0001 is 2^-24, so the difference is 255 * 2^-24 = 0xFF0000 * 2^-48 with biased exponent 110,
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
    qmask: u16,
    /// Value route only: leave the block.
    keep: bool,
}

fn block(base: [u8; 16], seed: u64) -> Block {
    Block {
        base,
        src: noise(seed),
        qmask: (seed as u16).wrapping_mul(0x9e37),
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
    let srcs: Vec<_> = blocks.iter().map(|b| b.src).collect();
    let (rgba, width) = band_of(&srcs);
    let mut out: Vec<u8> = blocks.iter().flat_map(|b| b.base).collect();
    let no_repick = vec![true; blocks.len()];
    let value_src: Vec<_> = srcs.iter().map(widened).collect();
    let keep: Vec<_> = blocks.iter().map(|b| b.keep).collect();
    let qmask: Vec<_> = blocks.iter().map(|b| b.qmask).collect();
    let refine = match route {
        Route::Value => Bc6hRefine::Value {
            src: &value_src,
            keep: &keep,
            no_repick: &no_repick,
        },
        Route::Peak => Bc6hRefine::Peak {
            tones: tone_table(),
            mip_peak,
            qmask: &qmask,
            no_repick: &no_repick,
        },
    };
    let probe = bc6h_refine_band_probe_on(&rgba, width, &mut out, refine, items, target);
    (out.as_chunks::<16>().0.to_vec(), probe)
}

/// The probe of a block the kernel leaves unmoved, from the oracles on `bcdec`'s decode: a kept block's is all zero, a
/// reserved one's status 1 and otherwise zero.
fn unmoved_probe(block: &Block, route: Route, mip_peak: f32) -> Bc6hRefineProbe {
    if block.keep && matches!(route, Route::Value) {
        return Bc6hRefineProbe::default();
    }
    if reserved(&block.base) {
        return Bc6hRefineProbe {
            status: 1,
            ..Bc6hRefineProbe::default()
        };
    }
    let dec = bcdec(&block.base);
    match route {
        Route::Value => {
            let value = value_error(&widened(&block.src), &dec);
            Bc6hRefineProbe {
                value_err: [value as u64, (value >> 64) as u64],
                repacked: block.base,
                ..Bc6hRefineProbe::default()
            }
        }
        Route::Peak => {
            let (floor, max_floor) = guard_floors(&block.src, &dec, block.qmask, mip_peak);
            Bc6hRefineProbe {
                hdr_err: hdr_error(&block.src, &dec),
                floor,
                max_floor,
                repacked: block.base,
                ..Bc6hRefineProbe::default()
            }
        }
    }
}

/// Item masks a band of the unmoved-model tests runs with, in turn: none of them moves a block yet.
const ITEMS: [u32; 5] = [0x08, 0x0a, 0x18, 0x1a, 0xff];

/// Refines `blocks` in bands of `per_band` on both routes and every path, the peak route against each band's own peak,
/// and panics listing the blocks whose bytes changed or whose probe differs from `unmoved_probe`, after all ran.
fn check_unmoved(test: &str, blocks: &[Block], per_band: usize) {
    let mut failures = Vec::new();
    for target in paths() {
        for route in [Route::Value, Route::Peak] {
            let mut mismatches = 0;
            for (i, chunk) in blocks.chunks(per_band).enumerate() {
                let (rgba, width) = band_of(&chunk.iter().map(|b| b.src).collect::<Vec<_>>());
                let peak = mip_peak(&rgba, width);
                let items = ITEMS[i % ITEMS.len()];
                let (out, probe) = refine(chunk, route, peak, items, target);
                for (k, b) in chunk.iter().enumerate() {
                    let want = unmoved_probe(b, route, peak);
                    if out[k] != b.base || bits(&probe[k]) != bits(&want) {
                        mismatches += 1;
                        if failures.len() < 8 {
                            failures.push(format!(
                                "{target:?} {route:?} band {i} block {k} items {items:#x}: base {:?} out {:?}, got \
                                 {:?}, want {want:?}",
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
    check_unmoved("every-mode", &blocks, 16);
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
    check_unmoved("reserved", &blocks, 16);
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
    check_unmoved("keep", &blocks, 16);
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
                let want = unmoved_probe(b, route, peak);
                if out[0] != b.base || bits(&probe[0]) != bits(&want) {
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

#[test]
fn the_production_entry_leaves_every_block() {
    // A control (no move exists yet): the entry the engine calls, without a probe, on a band of mixed modes with a
    // reserved block and a kept one, on both routes and both item sets.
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
    let no_repick = vec![true; blocks.len()];
    let base: Vec<u8> = blocks.iter().flat_map(|b| b.base).collect();
    for target in paths() {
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
                let peak_route = matches!(refine, Bc6hRefine::Peak { .. });
                assert_eq!(out, base, "{target:?} {items:?} peak route {peak_route}");
            }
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
