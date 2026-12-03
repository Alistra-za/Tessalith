use super::super::block::anchors;
use super::*;
use crate::h2f;
use texcore::dds::DdsPixelFormat;
use texcore::decode::{decode_level, Decoded};

fn flat(mode: u8, code: u16) -> Model {
    let mut model = Model {
        mode,
        part: 0,
        ep: [[[code; 3]; 2]; 2],
        idx: [0; 16],
    };
    if MODES[usize::from(mode)].regions == 1 {
        model.ep[1] = [[0; 3]; 2];
    }
    model
}

fn texcore_block(b: &[u8; 16]) -> [Rgb; 16] {
    let Decoded::Hdr(px) = decode_level(DdsPixelFormat::Bc6hUf16, 4, 4, b).expect("decode_level")
    else {
        panic!("BC6H decoded as LDR")
    };
    std::array::from_fn(|t| px[t].map(|v| half::f16::from_f32(v).to_bits()))
}

fn value_source(halves: [Rgb; 16]) -> [[f32; 3]; 16] {
    halves.map(|rgb| rgb.map(h2f))
}

fn block_peak(src: &[Rgb; 16]) -> f32 {
    let rgba = src.map(|[r, g, b]| [r, g, b, 0]);
    super::super::mip_peak(&rgba, 4, || false).unwrap()
}

fn reindex<M: Metric>(metric: &M, src: &[M::Src; 16], model: &mut Model) -> M::Err {
    let prepared = src.each_ref().map(|s| metric.src_pre(s));
    let mut errors = [M::Err::default(); 16];
    assert!(reindex_regions(metric, &prepared, model, &mut errors, 0b11));
    fold(&errors)
}

#[test]
fn ordinary_reindex_uses_lowest_index_for_equal_errors() {
    let mut model = flat(13, 100); // D3D 14: several low indices finish to the same half.
    model.ep[0][1] = [105; 3];
    model.idx = [3; 16];
    let target = value_source(decode(&model));
    assert_eq!(reindex(&InRange, &target, &mut model), 0);
    assert_eq!(model.idx, [0; 16]);
}

fn brute_force<M: Metric>(metric: &M, src: &[M::Src; 16], model: &Model) -> M::Err {
    let entries = if MODES[usize::from(model.mode)].regions == 2 {
        8
    } else {
        16
    };
    let upper = delta_fits(&swap0(model));
    let palettes = [palette(model, 0), palette(model, 1)];
    let prepared = src.each_ref().map(|s| metric.src_pre(s));
    let mut dec = decode(model);
    for t in 0..16 {
        let palette = &palettes[region_of(model, t)];
        let count = if t == 0 && !upper {
            entries / 2
        } else {
            entries
        };
        let mut best = None;
        for &p in &palette[..count] {
            dec[t] = p;
            let e = metric.block_pre(&prepared, &dec);
            if best.is_none_or(|(error, _)| e < error) {
                best = Some((e, p));
            }
        }
        dec[t] = best.unwrap().1;
    }
    metric.block_pre(&prepared, &dec)
}

fn check_reindex<M: Metric>(metric: &M, src: &[M::Src; 16], model: Model) {
    let mut indexed = model;
    let error = reindex(metric, src, &mut indexed);
    assert_eq!(
        error,
        metric.block(src, &texcore_block(&pack(&indexed).unwrap()))
    );
    assert!(!metric.better(brute_force(metric, src, &model), error));
}

#[test]
fn reindex_is_optimal_per_texel() {
    for seed in 0..96 {
        let (model, source) = generated(seed);
        check_reindex(&InRange, &value_source(source), model);
        check_reindex(&Hdr::new(), &source, model);
    }
}

#[test]
fn a_zero_error_hdr_block_keeps_its_bytes() {
    let model = flat(10, 0); // D3D mode 11.
    let base = pack(&model).unwrap();
    let mut raised = model;
    raised.ep[0][1] = [1; 3];
    let distinct = pack(&raised).unwrap();
    let black = [[0; 3]; 16];
    assert_ne!(base, distinct);
    let metric = Hdr::new();
    let e0 = metric.block(&black, &texcore_block(&base));
    let e1 = metric.block(&black, &texcore_block(&distinct));
    assert_eq!((e0, e1), (0.0, 0.0));
    assert!(!metric.better(e1, e0), "a zero-error tie is not better");
    assert_eq!(refine_hdr_block(&black, &base, 1e-9), base);
}

fn generated(seed: u32) -> (Model, [Rgb; 16]) {
    let mut state = seed;
    let mut next = |n| {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (state >> 12) % n
    };
    let mode = [0, 9, 10][seed as usize % 3];
    let regions = usize::from(MODES[usize::from(mode)].regions);
    let entries = if regions == 2 { 8 } else { 16 };
    let mut model = flat(mode, 0);
    model.part = if regions == 2 { next(32) as u8 } else { 0 };
    let (lo, span, spread, noise) = if mode == 9 {
        (4, 15, 6, 3)
    } else {
        (30, 430, 15, 5)
    };
    let center = std::array::from_fn::<_, 3, _>(|_| lo + next(span) as u16);
    for region in &mut model.ep[..regions] {
        for endpoint in region {
            for (c, &code) in center.iter().enumerate() {
                endpoint[c] = code + next(spread) as u16;
            }
        }
    }
    model.idx = std::array::from_fn(|_| next(entries) as u8);
    for &anchor in &anchors(&model)[..regions] {
        model.idx[anchor] %= entries as u8 / 2;
    }
    let mut target = model;
    for region in &mut target.ep[..regions] {
        for endpoint in region {
            for code in endpoint {
                *code = *code + noise - next(u32::from(2 * noise + 1)) as u16;
            }
        }
    }
    // The target supplies RGB only, so its endpoints and anchors need no packed representation.
    target.idx = std::array::from_fn(|_| next(entries) as u8);
    (model, decode(&target))
}

fn check_output<M: Metric>(
    metric: &M,
    src: &[M::Src; 16],
    base: [u8; 16],
    out: [u8; 16],
    trace: &Trace,
) {
    let model = unpack(&out).unwrap();
    assert_eq!(pack(&model), Ok(out));
    let actual = texcore_block(&out);
    assert_eq!(decode(&model), actual);
    if out != base {
        assert_eq!(trace.model, Some(model));
        assert!(metric.better(
            metric.block(src, &actual),
            metric.block(src, &texcore_block(&base))
        ));
    } else {
        assert!(trace.model.is_none());
    }
}

#[test]
fn output_is_legal_deterministic_and_carries_the_improving_model() {
    let hdr = Hdr::new();
    let mut changed = [0; 2];
    for seed in 0..60 {
        let (model, src) = generated(seed);
        let base = pack(&model).unwrap();
        let value = value_source(src);
        let peak = block_peak(&src);
        let mut observation = Observation::default();
        let out = value_search(&value, &base, &mut observation);
        assert_eq!(refine_value_block(&value, &base), out);
        check_output(&InRange, &value, base, out, &observation.trace);
        changed[0] += usize::from(out != base);

        let mut observation = Observation::default();
        let out = hdr_search(&src, &base, peak, &mut observation);
        assert_eq!(refine_hdr_block(&src, &base, peak), out);
        check_output(&hdr, &src, base, out, &observation.trace);
        assert!(PeakGuard::new(&src, &texcore_block(&base), peak).admits(&texcore_block(&out)));
        changed[1] += usize::from(out != base);
    }
    assert!(changed.into_iter().all(|n| n > 0));
}

#[test]
fn reserved_mode_and_exact_value_decode_keep_base_bytes() {
    let mut reserved = [0; 16];
    reserved[0] = 0b10011;
    assert_eq!(refine_hdr_block(&[[0; 3]; 16], &reserved, 1e-9), reserved);
    assert_eq!(refine_value_block(&[[0.0; 3]; 16], &reserved), reserved);
    for seed in 0..30 {
        let (model, _) = generated(seed);
        let base = pack(&model).unwrap();
        assert_eq!(
            refine_value_block(&value_source(decode(&model)), &base),
            base
        );
    }
}

fn witnesses_move(kind: usize) {
    for seed in 0..32 {
        let (model, src) = generated(seed);
        let base = pack(&model).unwrap();
        let mut observation = Observation::default();
        let out = if kind == 0 {
            hdr_search(&src, &base, block_peak(&src), &mut observation)
        } else {
            value_search(&value_source(src), &base, &mut observation)
        };
        if out != base && observation.trace.accepted[kind] > 0 {
            return;
        }
    }
    panic!("no changed block accepted move {kind}");
}

#[test]
fn hdr_neighbor_move_improves_a_generated_base() {
    witnesses_move(0);
}

#[test]
fn value_joint_same_direction_improves_a_generated_base() {
    witnesses_move(1);
}

#[test]
fn value_joint_rgb_improves_a_generated_base() {
    witnesses_move(2);
}

#[test]
fn value_joint_opposite_direction_improves_a_generated_base() {
    witnesses_move(3);
}

#[test]
fn value_joint_all_endpoints_improves_a_generated_base() {
    witnesses_move(4);
}

#[cfg(feature = "test-hooks")]
#[test]
fn value_diagnostic_reports_the_accumulator_used_by_reindexing() {
    let base = pack(&flat(10, 0)).unwrap();
    let mut src = [[0.5, 0.25, 0.125]; 16];
    let (grid, used) = refine_value_block_with_accumulator(&src, &base);
    assert_eq!(used, Some(ValueAccumulator::Grid));
    assert_eq!(grid, refine_value_block(&src, &base));
    src[3][1] = f32::from_bits(1);
    let (wide, used) = refine_value_block_with_accumulator(&src, &base);
    assert_eq!(used, Some(ValueAccumulator::Wide));
    assert_eq!(wide, refine_value_block(&src, &base));
    let mut reserved = [0; 16];
    reserved[0] = 0b10011;
    assert_eq!(
        refine_value_block_with_accumulator(&src, &reserved),
        (reserved, None)
    );
}

#[cfg(feature = "test-hooks")]
#[test]
fn value_diagnostic_follows_the_evaluating_metric() {
    let base = pack(&flat(10, 0)).unwrap();
    let src = [[0.5, 0.25, 0.125]; 16];
    let sp = src.map(|rgb| WideValue.src_pre(&rgb));
    // The RGB also fits the grid. Exercise the wide evaluator directly.
    let mut observed = Observation {
        accumulator: Some(ValueAccumulator::Grid),
        ..Observation::default()
    };
    let _ = refine::<_, false>(&WideValue, &sp, &base, None, &mut observed);
    assert_eq!(observed.accumulator, Some(ValueAccumulator::Wide));
}

fn peak_fixture(dim: u16, bright: u16, overshoot: u16) -> (Model, Model) {
    let mut target = flat(10, dim);
    target.ep[0][1] = [bright; 3];
    target.idx[6] = 15;
    let mut base = target;
    base.ep[0][1] = [bright + overshoot; 3];
    (base, target)
}

fn packed_decode(model: &Model) -> [Rgb; 16] {
    texcore_block(&pack(model).unwrap())
}

#[test]
fn the_block_max_cannot_fall_below_the_ispc_max_or_the_image_peak() {
    let (base, target) = peak_fixture(495, 561, 3);
    let original = packed_decode(&base);
    let src = packed_decode(&target);
    let guard = PeakGuard::new(&src, &original, 100.0);
    assert_eq!(guard.qmask(), 0);
    assert!(guard.admits(&original));
    assert!(!guard.admits(&src));

    let mut middle = target;
    middle.ep[0][1] = [562; 3];
    let mid = packed_decode(&middle);
    let between = PeakGuard::new(&src, &original, block_peak(&mid));
    assert!(between.admits(&mid));
    assert!(!between.admits(&src));
}

#[test]
fn lowering_overshoot_to_the_source_is_admitted() {
    let (base, target) = peak_fixture(462, 670, 3);
    let original = packed_decode(&base);
    let src = packed_decode(&target);
    let peak = block_peak(&src);
    let guard = PeakGuard::new(&src, &original, peak);
    assert_eq!(guard.qmask(), 1 << 6);
    assert!(block_peak(&original) > peak);
    assert!(guard.admits(&src));
    let mut below = target;
    below.ep[0][1] = [669; 3];
    assert!(!guard.admits(&packed_decode(&below)));
}

#[test]
fn a_non_qualifying_overshooting_maximum_may_fall_to_the_reference_only() {
    let (base, target) = peak_fixture(429, 561, 3);
    let original = packed_decode(&base);
    let src = packed_decode(&target);
    let peak = block_peak(&src);
    let guard = PeakGuard::new(&src, &original, peak);
    assert_eq!(guard.qmask(), 0);
    assert!(block_peak(&original) > peak);
    assert!(guard.admits(&src));
    let mut below = target;
    below.ep[0][1] = [560; 3];
    assert!(!guard.admits(&packed_decode(&below)));
}

#[test]
fn a_black_image_uses_the_scorer_floor() {
    let black_base = flat(10, 0);
    let black = packed_decode(&black_base);
    let peak = block_peak(&black);
    assert_eq!(peak, 1e-9);
    assert!(PeakGuard::new(&black, &black, peak).admits(&black));

    let mut bright = black_base;
    bright.ep[0][1] = [2; 3];
    bright.idx[3] = 15;
    let original = packed_decode(&bright);
    assert!(block_peak(&original) > peak);
    let guard = PeakGuard::new(&black, &original, peak);
    assert!(!guard.admits(&black));
    assert!(guard.admits(&original));
}

#[test]
fn hdr_search_keeps_the_original_block_peak_floor() {
    let (base, target) = peak_fixture(495, 561, 3);
    let bytes = pack(&base).unwrap();
    let original = texcore_block(&bytes);
    let src = packed_decode(&target);
    let guard = PeakGuard::new(&src, &original, 100.0);
    assert_eq!(guard.qmask(), 0);
    let out = refine_hdr_block(&src, &bytes, 100.0);
    assert!(
        guard.admits(&texcore_block(&out)),
        "the search lowered the original block peak"
    );
}

#[test]
fn hdr_search_keeps_the_scorer_floor_on_a_black_mip() {
    let src = [[0; 3]; 16];
    let mut model = flat(10, 0);
    model.ep[0][1] = [2; 3];
    model.idx[3] = 15;
    let base = pack(&model).unwrap();
    let peak = block_peak(&src);
    let out = refine_hdr_block(&src, &base, peak);
    assert_ne!(
        texcore_block(&out),
        src,
        "a positive original peak forbids an all-black output"
    );
}

fn qualifying_drop() -> (Model, [Rgb; 16], [Rgb; 16]) {
    // At this brightness all tone exposures saturate, allowing the search to
    // lower the bright texel in order to better fit the 15 dim texels.
    let mut base = flat(9, 25);
    base.ep[0][1] = [50; 3];
    base.ep[1][1] = [58; 3];
    base.idx = std::array::from_fn(|t| u8::from(region_of(&base, t) == 0));
    base.idx[5] = 7;
    base.idx[7] = 7;
    let mut lowered = base;
    lowered.ep[0][1] = [48; 3];
    let candidate = packed_decode(&lowered);
    let mut source = candidate;
    source[5] = packed_decode(&base)[5];
    (base, source, candidate)
}

#[test]
fn a_move_that_drops_a_qualifying_texel_is_refused() {
    let (model, src, candidate) = qualifying_drop();
    let base = pack(&model).unwrap();
    let original = texcore_block(&base);
    let peak = block_peak(&src);
    let guard = PeakGuard::new(&src, &original, peak);
    assert_eq!(guard.qmask(), (1 << 5) | (1 << 7));
    assert_eq!(block_peak(&candidate), peak);
    let metric = Hdr::new();
    assert!(metric.better(
        metric.block(&src, &candidate),
        metric.block(&src, &original)
    ));
    assert!(!guard.admits(&candidate));

    let out = refine_hdr_block(&src, &base, peak);
    assert!(PeakGuard::new(&src, &original, peak).admits(&texcore_block(&out)));
}

fn fallback_case() -> (Model, [Rgb; 16]) {
    let mut model = flat(0, 300);
    model.ep[0] = [[32, 300, 300], [16, 300, 300]];
    model.ep[1] = [[24, 300, 300]; 2];
    model.idx = [5, 1, 2, 7, 0, 6, 3, 4, 1, 2, 3, 4, 5, 6, 7, 2];
    let source = decode(&model);
    // The original anchor must be in the lower half. Swapping the R endpoints
    // would require a +16 delta. Give the base a G error for the joint search.
    model.idx[0] = 0;
    for endpoint in &mut model.ep[0] {
        endpoint[1] += 1;
    }
    (model, source)
}

fn same_direction_case() -> (Model, [Rgb; 16]) {
    let mut base = flat(0, 101);
    base.ep[0] = [[28, 101, 101], [42, 101, 101]];
    base.ep[1] = [[43, 101, 101]; 2];
    let mut moved = base;
    moved.ep[0][0][0] -= 1;
    moved.ep[0][1][0] -= 1;
    // Moving both R endpoints down shifts the best anchor into the upper
    // half. Region 1's R delta is +16 before the swap and fits after it.
    assert!(!delta_fits(&moved));
    assert!(delta_fits(&swap0(&moved)));
    let original = palette(&base, 0);
    let want = palette(&moved, 0)[4][0];
    let mut target = decode(&base);
    let lower = (0..4)
        .min_by_key(|&k| original[k][0].abs_diff(want))
        .unwrap() as u8;
    for t in [0, 1, 4, 5, 8, 9, 12, 13] {
        target[t][0] = want;
        base.idx[t] = lower;
    }
    (base, target)
}

#[test]
fn the_lower_half_fallback_keeps_the_block_valid() {
    let (model, src) = fallback_case();
    let base = pack(&model).unwrap();
    let value = value_source(src);
    let out = refine_value_block(&value, &base);
    assert_eq!(
        out,
        [
            0x40, 0x02, 0x96, 0x58, 0x72, 0x00, 0x00, 0x00, 0x0c, 0x03, 0x64, 0xfd, 0x18, 0xdd,
            0x31, 0xb8
        ]
    );
    assert!(
        InRange.block(&value, &texcore_block(&out)) < InRange.block(&value, &texcore_block(&base))
    );
}

#[test]
fn a_same_direction_move_can_pack_after_anchor_swap() {
    let (model, src) = same_direction_case();
    let base = pack(&model).unwrap();
    let value = value_source(src);
    let out = refine_value_block(&value, &base);
    assert_eq!(
        out,
        [
            0x20, 0x85, 0x32, 0xca, 0x90, 0x00, 0x00, 0x00, 0x04, 0x01, 0x3c, 0x60, 0x03, 0x36,
            0x60, 0x03
        ]
    );
    assert!(
        InRange.block(&value, &texcore_block(&out)) < InRange.block(&value, &texcore_block(&base))
    );
}

fn alternating_case() -> (Model, [Rgb; 16]) {
    let base = Model {
        mode: 0,
        part: 0,
        ep: [
            [[263, 263, 145], [264, 265, 156]],
            [[261, 263, 159], [268, 261, 144]],
        ],
        idx: [1, 6, 6, 2, 2, 4, 3, 6, 4, 3, 3, 6, 5, 4, 3, 0],
    };
    let mut target = base;
    target.ep[0][0][2] = 158;
    target.ep[0][1][2] = 143;
    for (i, t) in [0, 1, 4, 5, 8, 9, 12, 13].into_iter().enumerate() {
        target.idx[t] = if i % 2 == 0 { 0 } else { 7 };
    }
    (base, decode(&target))
}

#[test]
fn alternating_endpoints_can_pack_after_anchor_swap() {
    let (model, src) = alternating_case();
    let base = pack(&model).unwrap();
    assert_eq!(
        refine_value_block(&value_source(src), &base),
        [
            0xf0, 0xa0, 0x83, 0x3c, 0x09, 0x41, 0xf0, 0x38, 0xbc, 0x02, 0x70, 0x0b, 0x9f, 0xf1,
            0x19, 0x1f
        ]
    );
}

#[test]
fn hdr_search_admits_an_overshoot_reduction_to_the_source() {
    for (dim, bright) in [(462, 670), (429, 561)] {
        let (base, target) = peak_fixture(dim, bright, 3);
        let base = pack(&base).unwrap();
        let src = packed_decode(&target);
        let out = refine_hdr_block(&src, &base, block_peak(&src));
        assert_eq!(texcore_block(&out), src);
    }
}

#[cfg(feature = "test-hooks")]
#[test]
fn hdr_diagnostic_reports_the_mask_used_by_admission() {
    let (model, src, _) = qualifying_drop();
    let base = pack(&model).unwrap();
    let peak = block_peak(&src);
    let (out, mask) = refine_hdr_block_with_mask(&src, &base, peak);
    assert_eq!(mask, Some((1 << 5) | (1 << 7)));
    assert_eq!(out, refine_hdr_block(&src, &base, peak));
}
