use super::{prepare_value, Hdr, InRange, Metric, PreparedValue, WideError, WideValue};
use crate::{h2f, Rgb};

struct Rng(u64);

impl Rng {
    fn below(&mut self, upper: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32 % upper
    }

    fn signed(&mut self, radius: i32) -> i32 {
        self.below((2 * radius + 1) as u32) as i32 - radius
    }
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
    let mut rng = Rng(0xabcd_ef01_2345_6789);
    let mut total = 0.0;
    let mut exposure_major = 0.0;
    let mut different_association = false;
    for _ in 0..256 {
        let src: [Rgb; 16] =
            std::array::from_fn(|_| std::array::from_fn(|_| rng.below(0x7c00) as u16));
        let dec = src.map(|p| p.map(|h| (i32::from(h) + rng.signed(64)).clamp(0, 0x7bff) as u16));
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
