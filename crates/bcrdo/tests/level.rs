use bcrdo::{apply_level, prefilter_bc1_strong, Cancelled, Format, Place, Spec, Stats};
use rayon::ThreadPoolBuilder;
use std::sync::atomic::{AtomicUsize, Ordering};

fn spec(format: Format, lambda: f32) -> Spec {
    Spec {
        format,
        lambda,
        opaque_alpha_min: None,
        cut: None,
        exact_mask: 0,
        exact_alpha: false,
    }
}

const LINKED: Place = Place {
    offset: 128,
    independent: false,
};
const STRONG: f32 = f32::from_bits(0x404787ed);

fn encode_bc1(px: &[[u8; 4]], w: usize, h: usize) -> Vec<u8> {
    let cols = w.div_ceil(4);
    (0..cols * h.div_ceil(4))
        .flat_map(|i| {
            let (x, y) = (i % cols * 4, i / cols * 4);
            let block =
                std::array::from_fn(|t| px[(y + t / 4).min(h - 1) * w + (x + t % 4).min(w - 1)]);
            bcenc::bc1_encode_block(&block, false, false)
        })
        .collect()
}

fn strong_input(w: usize, h: usize, mut seed: u32) -> Vec<[u8; 4]> {
    (0..w * h)
        .map(|i| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let (x, y) = (i % w, i / w);
            let noise = (seed >> 28) as u8;
            let shade = if (x + y) % 4 < 2 { 65 } else { 164 };
            [shade + noise, shade + 11, shade + 17 - noise, 255]
        })
        .collect()
}

fn strong_candidate(baseline: &[u8], pixels: &[[u8; 4]], w: u32, h: u32) -> Vec<u8> {
    let mut candidate = baseline.to_vec();
    apply_level(
        &mut candidate,
        pixels,
        w,
        h,
        LINKED,
        &spec(Format::Bc1, STRONG),
        &|| false,
    )
    .unwrap();
    candidate
}

#[test]
fn bc1_strong_scores_the_supplied_pixels() {
    let (w, h) = (32, 24);
    // The seed makes both inputs noisy enough to saturate the smooth weights at 1.
    // Keeping the filtered baseline in both arms isolates the scoring pixels.
    let seed = 963;
    let mut input = strong_input(w, h, seed);
    for (i, p) in input.iter_mut().enumerate() {
        let tile = (i / w / 4) * (w / 4) + i % w / 4;
        p[1] += ((tile * 17 + seed as usize) % 9) as u8;
    }
    let filtered = prefilter_bc1_strong(&input, w as u32, h as u32);
    let baseline = encode_bc1(&filtered, w, h);
    let unfiltered_baseline = encode_bc1(&input, w, h);
    let filtered_candidate = strong_candidate(&baseline, &filtered, w as u32, h as u32);
    assert_ne!(
        filtered_candidate,
        strong_candidate(&baseline, &input, w as u32, h as u32)
    );
    assert_ne!(
        filtered_candidate,
        strong_candidate(&unfiltered_baseline, &input, w as u32, h as u32)
    );
}

#[test]
fn tiny_bc1_strong_keeps_its_filtered_encode() {
    for (w, h) in [(3, 9), (9, 3)] {
        let input = strong_input(w, h, 2);
        let filtered = prefilter_bc1_strong(&input, w as u32, h as u32);
        let baseline = encode_bc1(&filtered, w, h);
        assert_ne!(baseline, encode_bc1(&input, w, h), "{w}x{h}");
        let mut output = baseline.clone();
        let calls = AtomicUsize::new(0);
        let cancelled = || {
            calls.fetch_add(1, Ordering::Relaxed);
            false
        };
        assert_eq!(
            apply_level(
                &mut output,
                &filtered,
                w as u32,
                h as u32,
                LINKED,
                &spec(Format::Bc1, STRONG),
                &cancelled
            ),
            Ok(Stats::default())
        );
        assert_eq!(
            calls.load(Ordering::Relaxed),
            1,
            "{w}x{h} must skip the search"
        );
        assert_eq!(output, baseline, "{w}x{h}");
    }
}

fn bc7_pixels(block: &[u8]) -> [[u8; 4]; 16] {
    let mut pixels = [0u8; 64];
    bcdec_rs::bc7(block, &mut pixels, 16);
    pixels.as_chunks::<4>().0.try_into().unwrap()
}

#[test]
fn apply_level_is_identical_for_any_thread_count() {
    for format in [Format::Bc1, Format::Bc7] {
        let w = 1024usize;
        let h = if format == Format::Bc1 { 192 } else { w };
        let mut pixels = strong_input(w, h, 7);
        let baseline = if format == Format::Bc1 {
            encode_bc1(&pixels, w, h)
        } else {
            let cols = w / 4;
            let mut baseline = Vec::with_capacity(w * h);
            for i in 0..w * h / 16 {
                let mut block = [0u8; 16];
                block[0] = 64;
                // A small family of related valid blocks with a different last index.
                block[2] = (i % 7) as u8;
                block[15] = ((i / 7) % 8) as u8;
                baseline.extend(block);
                let decoded = bc7_pixels(&block);
                for (t, c) in decoded.into_iter().enumerate() {
                    pixels[(i / cols * 4 + t / 4) * w + i % cols * 4 + t % 4] = c;
                }
            }
            baseline
        };
        let run = |threads| {
            let mut output = baseline.clone();
            let pool = ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            let stats = pool
                .install(|| {
                    apply_level(
                        &mut output,
                        &pixels,
                        w as u32,
                        h as u32,
                        Place {
                            offset: 148,
                            independent: true,
                        },
                        &spec(format, 8.0),
                        &|| false,
                    )
                })
                .unwrap();
            (output, stats)
        };
        let one = run(1);
        assert!(one.1.modified > 0, "{format:?}");
        assert_eq!(run(2), one, "{format:?}");
        assert_eq!(run(7), one, "{format:?}");
    }
}

#[test]
fn cancel_fires_inside_a_unit() {
    let input = strong_input(64, 32, 4);
    let mut bytes = encode_bc1(&input, 64, 32);
    let calls = AtomicUsize::new(0);
    let cancelled = || calls.fetch_add(1, Ordering::Relaxed) >= 3;
    assert_eq!(
        apply_level(
            &mut bytes,
            &input,
            64,
            32,
            LINKED,
            &spec(Format::Bc1, 8.0),
            &cancelled
        ),
        Err(Cancelled)
    );
    // The fourth call occurs at symbol 64, after entry, pre-unit and symbol-0 probes.
    assert_eq!(calls.load(Ordering::Relaxed), 4);
}
