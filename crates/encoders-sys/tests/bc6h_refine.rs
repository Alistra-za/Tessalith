//! The BC6H refine kernel against `rrefine`, its Rust reference: the metric probe's value error, HDR error and guard
//! floors equal the oracles bit for bit on every path, including blocks where a fused multiply-add or another
//! association would change the bits (plan 3.4-bc6h-ispc-refine D4). The refine must not depend on the ISPC path, so
//! nothing here skips on an Intel CPU.
//!
//! Each parity check prints one `PARITY <test> <path> blocks=<n> mismatches=<m> max_rel_diff=<r>` line per path (read
//! with `--nocapture`).

use encoders_sys::{
    bc6h_metric_probe_on, ispc_target, Bc6hMetricProbeInputs, Bc6hRefineProbe, IspcTarget,
};
use rrefine::bc6h::oracle::witness::{association_blocks, generated};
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

/// Blocks side by side in one 4-row band.
fn band(cases: &[Case]) -> (Vec<[u16; 4]>, u32) {
    let width = 4 * cases.len();
    let mut rgba = vec![[0; 4]; 4 * width];
    for (b, case) in cases.iter().enumerate() {
        for (t, &[r, g, bl]) in case.src.iter().enumerate() {
            rgba[(t / 4) * width + 4 * b + t % 4] = [r, g, bl, 0x3c00];
        }
    }
    (rgba, width as u32)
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
