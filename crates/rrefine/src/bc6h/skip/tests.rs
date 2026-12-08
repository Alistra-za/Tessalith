use super::super::block::pack;
use super::super::oracle::witness::{flat, generated};
use super::super::oracle::{decode_block, hdr_error, value_error};
use super::*;
use crate::h2f;

const RESERVED: [u8; 16] = [0b10011, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

#[test]
fn skip_threshold_follows_the_trial_formula() {
    // Hand value: 0.5 * ((1 + 2 + 6) / 3) = 1.5.
    let naturals = [Some(1.0), Some(2.0), Some(6.0)];
    let threshold = skip_threshold(naturals.into_iter());
    assert_eq!(threshold, 1.5);
    let skips = naturals.map(|natural| skips_repick(natural, threshold));
    assert_eq!(skips, [true, false, false]);
}

#[test]
fn the_threshold_sums_in_raster_order() {
    // Hand values: in raster order 1 + 2^53 rounds back to 2^53 (ties to even), and the next 1 again, so the sum is
    // 2^53 and the threshold 0.5 * 2^53 / 3. Sorted or paired (1 + 1 first) the sum is 2^53 + 2.
    let big = 9_007_199_254_740_992.0;
    let naturals = [Some(big), Some(1.0), Some(1.0)];
    assert_eq!(skip_threshold(naturals.into_iter()), 0.5 * (big / 3.0));
    assert_ne!(0.5 * (big / 3.0), 0.5 * ((big + 2.0) / 3.0));
}

#[test]
fn a_block_at_the_threshold_re_picks() {
    let threshold = skip_threshold([Some(1.0), Some(2.0)].into_iter());
    assert_eq!(threshold, 0.75);
    assert!(!skips_repick(Some(0.75), threshold));
    assert!(skips_repick(
        Some(f64::from_bits(0.75_f64.to_bits() - 1)),
        threshold
    ));
    assert!(!skips_repick(
        Some(f64::from_bits(0.75_f64.to_bits() + 1)),
        threshold
    ));
}

#[test]
fn wide_and_unpackable_blocks_stay_out_of_the_mean() {
    let (base, halves) = generated(1);
    let grid = halves.map(|rgb| rgb.map(h2f));
    let mut wide = grid;
    // Hand value: the f32 255e-9 has an ulp of 2^-45 and is off the 2^-32 grid.
    wide[5][1] = 1e-9;
    let on_grid = value_natural(&grid, &base).expect("a Grid block that unpacks");
    assert!(on_grid > 0.0);
    assert_eq!(value_natural(&wide, &base), None, "Wide");
    assert_eq!(value_natural(&grid, &RESERVED), None, "reserved mode");
    assert_eq!(hdr_natural(&halves, &RESERVED), None, "reserved mode");
    let naturals = [
        value_natural(&wide, &base),
        Some(on_grid),
        value_natural(&grid, &RESERVED),
    ];
    assert_eq!(skip_threshold(naturals.into_iter()), 0.5 * on_grid);
    // A block left out of the mean never re-picks, whatever the threshold.
    assert!(skips_repick(None, 0.0));
    assert!(skips_repick(None, -1.0));
}

#[test]
fn an_empty_eligible_set_skips_nothing() {
    assert_eq!(skip_threshold(std::iter::empty()), 0.0);
    assert_eq!(skip_threshold([None, None].into_iter()), 0.0);
    // A zero-error block re-picks at a zero threshold: nothing is below 0.
    assert!(!skips_repick(Some(0.0), 0.0));
}

#[test]
fn naturals_are_the_trial_mean_per_term() {
    // Hand values: a zero-code D3D 11 block decodes to black; a source of 0.5 scales to 127.5, so each of the 48 value
    // terms is 127.5^2 = 16256.25 and so is their mean.
    let black = pack(&flat(10, 0)).unwrap();
    assert_eq!(decode_block(&black), Some([[0; 3]; 16]));
    assert_eq!(value_natural(&[[0.5; 3]; 16], &black), Some(16_256.25));

    // The trial's normalisations: value `e / 2^64 / 48`, HDR `e / 624` (13 exposures, 3 channels, 16 texels).
    for seed in 0..64 {
        let (base, halves) = generated(seed);
        let dec = decode_block(&base).unwrap();
        let src = halves.map(|rgb| rgb.map(h2f));
        let scaled = std::array::from_fn(|i| src[i / 3][i % 3] * 255.0);
        let value = value_error(&scaled, &dec) as f64 / 18_446_744_073_709_551_616.0 / 48.0;
        assert_eq!(
            value_natural(&src, &base).map(f64::to_bits),
            Some(value.to_bits()),
            "seed {seed}"
        );
        let hdr = hdr_error(&halves, &dec) / 624.0;
        assert_eq!(
            hdr_natural(&halves, &base).map(f64::to_bits),
            Some(hdr.to_bits()),
            "seed {seed}"
        );
    }
}
