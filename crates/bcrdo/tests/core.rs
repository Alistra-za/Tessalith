use bcrdo::prefilter_bc1_strong;

use std::sync::atomic::{AtomicUsize, Ordering};

use bcrdo::core::{run_unit, Unit};
use bcrdo::{Cancelled, Format, Spec};

const BC1_SPEC: Spec = Spec {
    format: Format::Bc1,
    lambda: 1.0,
    opaque_alpha_min: None,
    cut: None,
    exact_mask: 0,
    exact_alpha: false,
};

const SOURCE: [u8; 8] = [0, 8, 0, 0, 0, 0, 0, 0];
const OTHER: [u8; 8] = [255, 255, 255, 7, 85, 85, 85, 85];
const TARGET: [u8; 8] = [0, 16, 0, 0, 0, 0, 0, 0];

fn run_bc1(
    bytes: &mut [u8],
    px: &[[[u8; 4]; 16]],
    lambda: f32,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<u64, Cancelled> {
    let n = px.len();
    let mut unit = Unit {
        blocks: bytes,
        px,
        scale: &vec![[1.0, 0.0]; n],
        opaque: &vec![true; n],
        cut_base: &vec![0; n],
        chan_base: &vec![[0; 4]; n],
        row_blocks: 0,
    };
    run_unit(&mut unit, &Spec { lambda, ..BC1_SPEC }, cancelled).map(|s| s.modified)
}

#[test]
fn scoring_picks_the_hand_choice() {
    // Hand values: target decodes to RGB (16, 0, 0); the source decodes to (8, 0, 0) on both models.
    // The target has two literals and a six-byte match (5 bytes total).
    // The full replacement costs 3 bytes. At lambda 2 the scores are 80 vs 48 + 64/3, and at 1 they are
    // 40 vs 24 + 64/3. The other source's cyan differs far more and fails the cap.
    let px = [
        [[8, 0, 0, 255]; 16],
        [[0, 255, 255, 255]; 16],
        [[16, 0, 0, 255]; 16],
    ];
    let orig = [SOURCE, OTHER, TARGET].concat();
    let mut out = orig.clone();
    assert_eq!(run_bc1(&mut out, &px, 1.0, &|| false), Ok(0));
    assert_eq!(out, orig);
    assert_eq!(run_bc1(&mut out, &px, 2.0, &|| false), Ok(1));
    assert_eq!(out, [SOURCE, OTHER, SOURCE].concat());
}

#[test]
fn lambda_zero_changes_nothing() {
    let orig = [SOURCE, OTHER, TARGET].concat();
    let mut out = orig.clone();
    let px = [
        [[8, 0, 0, 255]; 16],
        [[0, 255, 255, 255]; 16],
        [[8, 0, 0, 255]; 16],
    ];
    assert_eq!(run_bc1(&mut out, &px, 0.0, &|| false), Ok(0));
    assert_eq!(out, orig);
}

#[test]
fn the_cap_refuses_a_cheaper_candidate() {
    let target = [0, 32, 0, 0, 0, 0, 0, 0];
    let orig = [SOURCE, OTHER, target].concat();
    let mut out = orig.clone();
    // Hand values: the original decodes red to 33, while the 3-byte match decodes red to 8.
    // The replacement's MSE is 25^2 / 3 > 100, although saving 16 rate bits at lambda 64 would win.
    let px = [
        [[8, 0, 0, 255]; 16],
        [[0, 255, 255, 255]; 16],
        [[33, 0, 0, 255]; 16],
    ];
    assert_eq!(run_bc1(&mut out, &px, 64.0, &|| false), Ok(0));
    assert_eq!(out, orig);
}

#[test]
fn cancel_ends_the_call() {
    let mut out = [SOURCE, OTHER, TARGET].concat().repeat(43);
    let px = [
        [[8, 0, 0, 255]; 16],
        [[0, 255, 255, 255]; 16],
        [[16, 0, 0, 255]; 16],
    ]
    .repeat(43);
    let calls = AtomicUsize::new(0);
    let cancelled = || calls.fetch_add(1, Ordering::Relaxed) >= 2;
    assert_eq!(run_bc1(&mut out, &px, 2.0, &cancelled), Err(Cancelled));
    assert_eq!(calls.load(Ordering::Relaxed), 3);
    assert_eq!(&out[16..24], &SOURCE);
    assert_eq!(&out[out.len() - 8..], &TARGET);

    let mut prefix = [SOURCE, OTHER, TARGET].concat().repeat(43);
    calls.store(0, Ordering::Relaxed);
    assert!(run_bc1(&mut prefix[..128 * 8], &px[..128], 2.0, &cancelled).is_ok());
    assert_eq!(calls.load(Ordering::Relaxed), 2);
}

// Scalar reference from prefilter.py::bilateral_channel, recomputing both weights at each sample.
fn bilateral_reference(px: &[[u8; 4]], width: i32, height: i32) -> Vec<[u8; 4]> {
    let mirror = |i: i32, n: i32| {
        if n == 1 {
            return 0;
        }
        let period = 2 * (n - 1);
        let folded = i.rem_euclid(period);
        folded.min(period - folded)
    };
    let mut result = px.to_vec();
    for y in 0..height {
        for x in 0..width {
            let i = (y * width + x) as usize;
            for c in 0..3 {
                let mut num = 0.0;
                let mut den = 0.0;
                for dy in -2..=2 {
                    for dx in -2..=2 {
                        let q = px
                            [(mirror(y + dy, height) * width + mirror(x + dx, width)) as usize][c];
                        let t = f64::from(q) - f64::from(px[i][c]);
                        let ws = (-f64::from(dx * dx + dy * dy) / 4.5).exp();
                        let wr = (-(t * t) * (1.0 / 32.0)).exp();
                        let weight = ws * wr;
                        num += weight * f64::from(q);
                        den += weight;
                    }
                }
                result[i][c] = (num / den + 0.5).floor().clamp(0.0, 255.0) as u8;
            }
        }
    }
    result
}

#[test]
fn bilateral_matches_the_reference() {
    for (width, height) in [(7, 5), (1, 7), (7, 1), (2, 2)] {
        let px: Vec<_> = (0..height)
            .flat_map(|y| {
                (0..width).map(move |x| {
                    [
                        (24 + (x * 5 + y * 3) % 11 + 110 * (x >= 3) as i32) as u8,
                        (166 + (x * 3 + y * 7) % 9 - 66 * (y >= 3) as i32) as u8,
                        (91 + (x * 9 + y * 5 + x * y) % 13) as u8,
                        (x * 29 + y * 37 + 3) as u8,
                    ]
                })
            })
            .collect();
        let expected = bilateral_reference(&px, width, height);
        let actual = prefilter_bc1_strong(&px, width as u32, height as u32);
        assert_ne!(expected, px, "{width} x {height} must distinguish a bypass");
        assert_eq!(actual, expected, "{width} x {height}");
        assert!(actual.iter().zip(&px).all(|(a, b)| a[3] == b[3]));
    }
}

#[test]
fn bilateral_keeps_a_constant_pixel_or_image() {
    // Hand value: the weighted mean of a constant is the constant for every channel.
    let px = [[0, 137, 255, 41]; 15];
    assert_eq!(prefilter_bc1_strong(&px, 3, 5), px);
    assert_eq!(prefilter_bc1_strong(&px[..1], 1, 1), px[..1]);
}

#[test]
fn bilateral_pins_the_ordered_f64_sum() {
    let red = hex::decode("9b5e7e6a5f5e6861676f706e80938c72616aa09a5f98a062a0").unwrap();
    let pixels: Vec<_> = red.into_iter().map(|r| [r, 0, 0, 255]).collect();
    // Hand value from the reviewer, taken from NumPy prefilter.py at (2, 2).
    assert_eq!(prefilter_bc1_strong(&pixels, 5, 5)[12][0], 127);
}
