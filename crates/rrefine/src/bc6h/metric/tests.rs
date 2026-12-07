use super::{
    double_sum, prepare_value, Hdr, InRange, Metric, PreparedValue, PreselectCounts, SelectHooks,
    WideError, WideValue,
};
use crate::bc6h::oracle::witness::association_blocks;
use crate::{h2f, Rgb};

struct Rng(u64);

impl Rng {
    fn below(&mut self, upper: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32 % upper
    }

    /// A value on the 2^-32 grid with 0 to 24 significant bits, from 2^-32 to below 2^24.
    fn grid(&mut self) -> f32 {
        let bits = self.below(25);
        let m = (u64::from(self.below(1 << 24)) & ((1 << bits) - 1)) as f64;
        let room = if m == 0.0 { 0 } else { m.log2().floor() as i32 };
        let e = self.below(57).min((23 - room) as u32 + 32) as i32 - 32;
        to_grid(m * 2f64.powi(e))
    }

    fn signed(&mut self, radius: i32) -> i32 {
        self.below((2 * radius + 1) as u32) as i32 - radius
    }
}

/// `x` (a non-negative multiple of 2^-32) rounded to f32 and kept below 2^24. Rounding keeps it on the grid: where
/// f32 spacing is finer than 2^-32 the value has at most 24 bits and is exact.
fn to_grid(x: f64) -> f32 {
    let v = (x as f32).min(16_777_215.0);
    assert_eq!((f64::from(v) * 2f64.powi(32)).fract(), 0.0, "{x}");
    v
}

fn one_texel<T: Copy>(zero: T, channel: usize, value: T) -> [[T; 3]; 16] {
    let mut block = [[zero; 3]; 16];
    block[0][channel] = value;
    block
}

#[test]
fn value_reference_stays_pre_half() {
    let reference = 32778.0_f32 / 65535.0;
    let src = one_texel(0.0, 0, reference);
    let hi = one_texel(0, 0, 0x3801);
    let lo = one_texel(0, 0, 0x37ff);
    let PreparedValue::Grid(scaled) = prepare_value(&src) else {
        panic!("the 16-bit reference should use the grid accumulator");
    };
    let e_hi = InRange.block_pre(&scaled, &hi);
    let e_lo = InRange.block_pre(&scaled, &lo);
    assert!(
        InRange.better(e_hi, e_lo) && !InRange.better(e_lo, e_hi),
        "0x3801 {e_hi} against 0x37ff {e_lo}"
    );
    assert_eq!(e_hi, 359_301_120_u128.pow(2));
    assert_eq!(e_lo, 442_859_520_u128.pow(2));
    assert!(!InRange.better(e_hi, e_hi));

    let half = half::f16::from_f32(reference);
    assert_eq!(half.to_bits(), 0x3800);
    let rounded = one_texel(0.0, 0, half.to_f32());
    assert!(InRange.block(&rounded, &lo) < InRange.block(&rounded, &hi));
}

#[test]
fn grid_terms_match_the_value_scorer() {
    let mut rng = Rng(0x0123_4567_89ab_cdef);
    for i in 0..100_000 {
        let k = match i {
            0 => 0,
            1 => 65_535,
            _ => rng.below(65_536),
        };
        let s = k as f32 / 65535.0;
        let d = rng.below(0x3c01) as u16;
        let channel = i % 3;
        let diff = f64::from(s * 255.0 - h2f(d) * 255.0);
        let expected = diff * diff * 2f64.powi(64);
        let PreparedValue::Grid(scaled) = prepare_value(&one_texel(0.0, channel, s)) else {
            panic!("reference {k}/65535 should use the grid accumulator");
        };
        let actual = InRange.block_pre(&scaled, &one_texel(0, channel, d));
        assert_eq!(
            actual, expected as u128,
            "reference {k}/65535, decode {d:#06x}, channel {channel}"
        );
    }
    let max_units = 16_703_520_u128 << 32;
    assert_eq!(
        InRange.block(&[[0.0; 3]; 16], &[[0x7bff; 3]; 16]),
        48 * max_units.pow(2)
    );
}

#[test]
fn wide_value_preserves_off_grid_remainders() {
    let mut reference = [[0.0; 3]; 16];
    reference[0][0] = f32::from_bits(0x3300_0001);
    reference[1][1] = f32::from_bits(1);

    let mut lo = [[0; 3]; 16];
    lo[2][2] = 0x7bff;
    let mut hi = lo;
    hi[0][0] = 1;
    let PreparedValue::Wide(scaled) = prepare_value(&reference) else {
        panic!("the tiny references require the wide accumulator");
    };
    let e_hi = WideValue.block_pre(&scaled, &hi);
    let e_lo = WideValue.block_pre(&scaled, &lo);
    assert!(
        WideValue.better(e_hi, e_lo) && !WideValue.better(e_lo, e_hi),
        "the half step above the midpoint wins: {e_hi:?} against {e_lo:?}"
    );
    assert!(!WideValue.better(e_hi, e_hi));

    // Exact oracle from the three differences. The first scaled source is
    // (255 * 2^16 + 2) * 2^-41, its high decode is 255 * 2^-24.
    // Add 255^2 for the subnormal component and 16_703_520^2 << 298 for blue.
    // The first channel contributes (255 * 2^16 ± 2)^2 << 216.
    assert_eq!(
        e_hi.0,
        [
            0x03f7_060e,
            0xe010_0000_0000_00fe,
            0x00fc_0400_0400_0000,
            0,
            0,
            0xfe01
        ]
    );
    assert_eq!(
        e_lo.0,
        [
            0x03f7_060e,
            0xe010_0000_0000_00fe,
            0x0103_fc00_0400_0000,
            0,
            0,
            0xfe01
        ]
    );
}

#[test]
fn wide_value_accumulates_all_48_maximum_differences() {
    // The tiny reference selects the wide path but rounds away in the
    // subtraction from 65_504 * 255. All 48 contributions have that square.
    let src = one_texel(0.0, 1, f32::from_bits(1));
    let PreparedValue::Wide(scaled) = prepare_value(&src) else {
        panic!("the subnormal reference should use the wide accumulator");
    };
    let error: WideError = WideValue.block_pre(&scaled, &[[0x7bff; 3]; 16]);
    // 48 * 16_703_520^2 << 298, split into high-to-low u64 limbs.
    assert_eq!(error.0, [0xbe51_22ca, 0x0300_0000_0000_0000, 0, 0, 0, 0]);
}

fn scorer_tone(v: f32, exposure: i32) -> f64 {
    (255.0 * (f64::from(v).max(0.0) * 2f64.powi(exposure)).powf(1.0 / 2.2)).clamp(0.0, 255.0)
}

fn scorer_sum(reference: &[[f32; 3]], decoded: &[[f32; 3]]) -> f64 {
    let mut total = 0.0;
    for exposure in -6..=6 {
        let mut exposure_error = 0.0;
        for (r, d) in reference.iter().zip(decoded) {
            for (&rv, &dv) in r.iter().zip(d) {
                let diff = scorer_tone(rv, exposure) - scorer_tone(dv, exposure);
                exposure_error += diff * diff;
            }
        }
        total += exposure_error;
    }
    total
}

#[test]
fn live_tones_match_the_formula_and_clamp() {
    let hdr = Hdr::new();
    assert!(std::ptr::eq(hdr.tones, Hdr::new().tones));
    for half in [0, 1, 0x0191, 0x03ff, 0x0400, 0x2800, 0x3c00, 0x5400, 0x7bff] {
        let [tones, _, _] = hdr.src_pre(&[half, 0, 0]);
        for (i, exposure) in (-6..=6).enumerate() {
            let expected = scorer_tone(h2f(half), exposure);
            assert_eq!(
                tones[i].to_bits(),
                expected.to_bits(),
                "half {half:#06x}, exposure {exposure}"
            );
        }
    }
    let [black, bright, _] = hdr.dec_pre(&[0, 0x7bff, 0]);
    assert_eq!(black, [0.0; 13]);
    assert_eq!(bright, [255.0; 13]);
}

#[cfg(feature = "test-hooks")]
#[test]
fn tone_bytes_are_exposure_major_little_endian() {
    let bytes = super::tone_table_bytes();
    assert_eq!(bytes.len(), 13 * 0x7c00 * 8);
    let hdr = Hdr::new();
    for (index, &chunk) in bytes.as_chunks::<8>().0.iter().enumerate() {
        let (exposure, half) = (index / 0x7c00, index % 0x7c00);
        assert_eq!(
            chunk,
            hdr.tones[half][exposure].to_le_bytes(),
            "entry {index}"
        );
    }
}

fn rounded_sum(reference: f32, decoded: f32) -> i64 {
    (-6..=6)
        .map(|exposure| {
            let quantize = |v| (scorer_tone(v, exposure) * 65_536.0).round() as i64;
            (quantize(reference) - quantize(decoded)).pow(2)
        })
        .sum()
}

#[test]
fn hdr_0x0191_prefers_0x0192_over_0x0190() {
    let hdr = Hdr::new();
    let src = one_texel(0, 0, 0x0191);
    let up = hdr.block(&src, &one_texel(0, 0, 0x0192));
    let down = hdr.block(&src, &one_texel(0, 0, 0x0190));
    let rounded_up = rounded_sum(h2f(0x0191), h2f(0x0192));
    let rounded_down = rounded_sum(h2f(0x0191), h2f(0x0190));
    assert_eq!((rounded_up, rounded_down), (2_117_348, 2_116_660));
    assert!(
        hdr.better(up, down) && !hdr.better(down, up),
        "0x0192 {up} against 0x0190 {down}; rounded sums {rounded_up} against {rounded_down}"
    );
    assert!((up - 0.000492065).abs() < 1e-9, "0x0192: {up}");
    assert!((down - 0.000493406).abs() < 1e-9, "0x0190: {down}");
}

#[test]
fn hdr_order_matches_the_scorer_on_close_decodes() {
    let hdr = Hdr::new();
    let mut rng = Rng(0x5eed_0000_0000_0042);
    let mut decided = 0;
    for i in 0..100_000 {
        let source: Rgb = std::array::from_fn(|_| rng.below(0x7c00) as u16);
        let decode = |rng: &mut Rng| {
            source.map(|h| {
                if i % 2 == 0 {
                    (i32::from(h) + rng.signed(4)).clamp(0, 0x7bff) as u16
                } else {
                    rng.below(0x7c00) as u16
                }
            })
        };
        let (d1, d2) = (decode(&mut rng), decode(&mut rng));
        let block = |texel| {
            let mut values = [[0; 3]; 16];
            values[0] = texel;
            values
        };
        let src = block(source);
        let e1 = hdr.block(&src, &block(d1));
        let e2 = hdr.block(&src, &block(d2));
        let s1 = scorer_sum(&[source.map(h2f)], &[d1.map(h2f)]);
        let s2 = scorer_sum(&[source.map(h2f)], &[d2.map(h2f)]);
        if (s1 - s2).abs() > s1.max(s2) * 2f64.powi(-40) {
            decided += 1;
            assert_eq!(
                hdr.better(e1, e2),
                s1 < s2,
                "source {source:04x?}, decodes {d1:04x?} {d2:04x?}"
            );
            assert_eq!(
                hdr.better(e2, e1),
                s2 < s1,
                "source {source:04x?}, decodes {d1:04x?} {d2:04x?}"
            );
        }
    }
    assert!(decided > 90_000, "only {decided} triples differ");
}

#[test]
fn hdr_block_error_keeps_the_trial_association() {
    let hdr = Hdr::new();
    let mut total = 0.0;
    let mut exposure_major = 0.0;
    let mut different_association = false;
    let blocks = association_blocks();
    assert_eq!(blocks.len(), 256);
    for (src, dec) in blocks {
        let mut expected: f64 = 0.0;
        for (reference, decoded) in src.iter().zip(&dec) {
            let mut texel_error = 0.0;
            for exposure in -6..=6 {
                for (&r, &d) in reference.iter().zip(decoded) {
                    let diff = scorer_tone(h2f(r), exposure) - scorer_tone(h2f(d), exposure);
                    texel_error += diff * diff;
                }
            }
            expected += texel_error;
        }
        let actual = hdr.block(&src, &dec);
        assert_eq!(actual.to_bits(), expected.to_bits());

        let scorer = scorer_sum(&src.map(|p| p.map(h2f)), &dec.map(|p| p.map(h2f)));
        different_association |= actual.to_bits() != scorer.to_bits();
        total += actual;
        exposure_major += scorer;
    }
    assert!(different_association);
    assert!(((total - exposure_major) / exposure_major).abs() < 1e-12);
}

#[test]
fn hdr_acceptance_requires_the_relative_margin_and_a_strict_decrease() {
    let hdr = Hdr::new();
    let old = 2f64.powi(40);
    assert!(hdr.better(old - 1.0, old));
    assert!(!hdr.better(old - 0.5, old));
    assert!(!hdr.better(old, old));
    assert!(!hdr.better(0.0, 0.0));
}

/// The first entry with the least double sum: the pick without D11's slow path.
fn argmin_double(s: &[f32; 3], entries: &[[f32; 3]]) -> u8 {
    let mut w = 0;
    for k in 1..entries.len() {
        if double_sum(s, &entries[k]) < double_sum(s, &entries[w]) {
            w = k;
        }
    }
    w as u8
}

fn grid_select(s: &[f32; 3], entries: &[[f32; 3]]) -> ((u8, u128), PreselectCounts) {
    let mut hooks = SelectHooks::default();
    let pick = InRange.select(s, entries, &mut hooks);
    (pick, hooks.counts)
}

#[test]
fn the_slow_path_decides_an_equal_double_sum() {
    // Hand values (plan D11): stored G 0x3300_0101 scales to 32641 * 2^-32 after f32 rounding, and halves 0x0000 and
    // 0x0001 scale to 0 and 65280 * 2^-32. R's 255^2 swamps both G squares: the double sums are equal, the exact
    // errors differ by 32641^2 - 32639^2.
    let s = InRange.src_pre(&[1.0, f32::from_bits(0x3300_0101), 0.0]);
    let entries = [[0, 0x0000, 0], [0, 0x0001, 0]].map(|h| InRange.dec_pre(&h));
    let g_units = |k: usize| f64::from(s[1] - entries[k][1]) * 2f64.powi(32);
    assert_eq!((g_units(0), g_units(1)), (32641.0, -32639.0));
    // 0x1.fc02000000008p+15 twice.
    assert_eq!(
        entries.map(|d| double_sum(&s, &d).to_bits()),
        [0x40EF_C020_0000_0008; 2]
    );
    let [e0, e1] = entries.map(|d| InRange.texel(&s, &d));
    assert_eq!(e0 - e1, 130_560);
    assert_eq!(argmin_double(&s, &entries), 0);
    let (pick, counts) = grid_select(&s, &entries);
    assert_eq!(pick, (1, (65_025_u128 << 64) + 1_065_304_321));
    assert_eq!(
        counts,
        PreselectCounts {
            selects: 1,
            slow: 1,
            exact_scores: 2
        }
    );
}

#[test]
fn the_slow_path_reaches_one_representable_value_higher() {
    // Hand values found by search: every value has at most 24 significant bits, and the exact winner's double sum is
    // the next double above the double winner's.
    let scaled = |units: [u32; 3]| {
        units.map(|u| {
            let exact = f64::from(u) * 2f64.powi(-32);
            let v = exact as f32;
            assert_eq!(f64::from(v), exact);
            v
        })
    };
    let s = [0.0; 3];
    let entries = [
        scaled([426_598_624, 15_139_764, 3_052]),
        scaled([426_598_592, 15_139_803, 161_650]),
    ];
    let [dw, dx] = entries.map(|d| double_sum(&s, &d).to_bits());
    assert_eq!(dx - dw, 1);
    let [ew, ex] = entries.map(|d| InRange.texel(&s, &d));
    assert_eq!(ew - ex, 3);
    let (pick, counts) = grid_select(&s, &entries);
    assert_eq!(pick, (1, ex));
    assert_eq!((counts.slow, counts.exact_scores), (1, 2));
}

#[test]
fn the_window_holds_eight_doubles_and_not_nine() {
    // Hand values (t5a review): zero source, winner [1, 0, 0] with double sum 1 (ulp 2^-52). [1, 2^-25, 2^-25] sums to
    // 1 + 8 * 2^-52, the window's last double, so it is scored exactly; [1, 3 * 2^-26, 0] sums to 1 + 9 * 2^-52, just
    // outside. Both have a larger exact error, so the winner stays.
    let s = [0.0; 3];
    let w = [1.0, 0.0, 0.0];
    for (other, gap, exact_scores) in [
        ([1.0, 2f32.powi(-25), 2f32.powi(-25)], 8, 2),
        ([1.0, 3.0 * 2f32.powi(-26), 0.0], 9, 1),
    ] {
        let entries = [w, other];
        let [dw, dx] = entries.map(|d| double_sum(&s, &d).to_bits());
        assert_eq!(dx - dw, gap);
        let (pick, counts) = grid_select(&s, &entries);
        assert_eq!(pick, (0, InRange.texel(&s, &w)));
        assert_eq!(counts.exact_scores, exact_scores, "gap {gap}");
    }
}

/// A grid value within a few thousand units of `x` at a random scale, at least 0.
fn near(rng: &mut Rng, x: f32) -> f32 {
    let width = rng.below(13);
    let step = f64::from(rng.below(1 << width)) * 2f64.powi(rng.below(44) as i32 - 32);
    let v = if rng.below(2) == 0 {
        f64::from(x) + step
    } else {
        f64::from(x) - step
    };
    to_grid(v.max(0.0))
}

#[test]
fn select_equals_the_exhaustive_reference() {
    let mut rng = Rng(0x0d11_5e1e_c7ed_0001);
    let mut counts = PreselectCounts::default();
    let mut ties = 0;
    for case in 0..1 << 20 {
        let n = if case % 2 == 0 { 8 } else { 16 };
        let s: [f32; 3] = std::array::from_fn(|_| rng.grid());
        let mut entries = [[0.0_f32; 3]; 16];
        let pattern = rng.below(4);
        for entry in &mut entries[..n] {
            *entry = std::array::from_fn(|c| match pattern {
                0 => rng.grid(),
                _ => near(&mut rng, s[c]),
            });
        }
        if pattern == 2 || pattern == 3 {
            // One large shared channel swamps the others.
            let c = rng.below(3) as usize;
            let far = to_grid(f64::from(s[c]) + f64::from(1 << (10 + rng.below(13))));
            for entry in &mut entries[..n] {
                entry[c] = far;
            }
        }
        if pattern == 1 || pattern == 3 {
            // Entries equidistant from the source in one channel: equal exact errors with distinct decodes.
            for _ in 0..4 {
                let (i, j) = (rng.below(n as u32) as usize, rng.below(n as u32) as usize);
                let c = rng.below(3) as usize;
                let offset = f64::from(s[c]).min(f64::from(near(&mut rng, 0.0)));
                entries[j] = entries[i];
                entries[i][c] = to_grid(f64::from(s[c]) + offset);
                entries[j][c] = to_grid(f64::from(s[c]) - offset);
            }
        }
        // Duplicates of the winner at a lower and a higher index.
        let (w, _) = InRange.select_exhaustive(&s, &entries[..n]);
        let w = usize::from(w);
        if w > 0 && rng.below(2) == 0 {
            entries[rng.below(w as u32) as usize] = entries[w];
        }
        if w + 1 < n && rng.below(2) == 0 {
            entries[w + 1 + rng.below((n - w - 1) as u32) as usize] = entries[w];
        }
        for len in [n, n / 2] {
            let mut hooks = SelectHooks::default();
            let got = InRange.select(&s, &entries[..len], &mut hooks);
            let want = InRange.select_exhaustive(&s, &entries[..len]);
            assert_eq!(got, want, "case {case}, {len} entries: {s:?} {entries:?}");
            counts += hooks.counts;
            let bits = |d: &[f32; 3]| d.map(f32::to_bits);
            let winner = entries[usize::from(want.0)];
            ties += usize::from(
                entries[..len]
                    .iter()
                    .any(|d| bits(d) != bits(&winner) && InRange.texel(&s, d) == want.1),
            );
        }
    }
    assert!(counts.slow >= 1000, "{counts:?}");
    assert!(ties >= 1000, "{ties} exact ties between distinct decodes");
}

#[test]
fn a_flat_palette_takes_no_slow_path() {
    let s = InRange.src_pre(&[0.2, 0.5, 0.7]);
    let entries = [InRange.dec_pre(&[0x3400, 0x3800, 0x3a00]); 16];
    let (pick, counts) = grid_select(&s, &entries);
    assert_eq!(pick, (0, InRange.texel(&s, &entries[0])));
    assert_ne!(pick.1, 0);
    assert_eq!(
        counts,
        PreselectCounts {
            selects: 1,
            slow: 0,
            exact_scores: 1
        }
    );
}

#[test]
fn a_zero_error_entry_wins_alone() {
    // Hand values: an error of 2^-64 (one unit in one channel) has a double sum of 2^-64, far more than 8
    // representable doubles above zero.
    let unit = 2f32.powi(-32);
    let s = [7.0 * 2f32.powi(-30), 0.0, 9.0 * 2f32.powi(-28)];
    let mut entries = [[1.0_f32; 3]; 16];
    entries[0] = [s[0] + unit, s[1], s[2]];
    entries[1] = [s[0], s[1] + unit, s[2]];
    entries[2] = s;
    entries[5] = s;
    assert_eq!(InRange.texel(&s, &entries[0]), 1);
    let (pick, counts) = grid_select(&s, &entries);
    assert_eq!(pick, (2, 0));
    assert_eq!(
        counts,
        PreselectCounts {
            selects: 1,
            slow: 0,
            exact_scores: 1
        }
    );
}
