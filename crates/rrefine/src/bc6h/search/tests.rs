use super::super::oracle::witness::{
    alternating_case, block_peak, fallback_case, flat, generated_model as generated,
    lowest_index_case, peak_fixture, qualifying_drop, same_direction_case, stale_score_case,
};
use super::*;
use crate::h2f;
use texcore::dds::DdsPixelFormat;
use texcore::decode::{decode_level, Decoded};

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

fn reindex<M: Metric>(metric: &M, src: &[M::Src; 16], model: &mut Model) -> M::Err {
    let prepared = src.each_ref().map(|s| metric.src_pre(s));
    let mut errors = [M::Err::default(); 16];
    assert!(reindex_regions(
        metric,
        &prepared,
        model,
        &mut errors,
        0b11,
        &mut SelectHooks::default()
    ));
    fold(&errors)
}

#[test]
fn ordinary_reindex_uses_lowest_index_for_equal_errors() {
    let (mut model, src) = lowest_index_case();
    let target = value_source(src);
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
        let out = value_search(&value, &base, ITEM_JOINT, &mut observation);
        assert_eq!(refine_value_block(&value, &base), out);
        check_output(&InRange, &value, base, out, &observation.trace);
        changed[0] += usize::from(out != base);

        let mut observation = Observation::default();
        let out = hdr_search(&src, &base, peak, ITEM_NEIGH | ITEM_JOINT, &mut observation);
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
            hdr_search(
                &src,
                &base,
                block_peak(&src),
                ITEM_NEIGH | ITEM_JOINT,
                &mut observation,
            )
        } else {
            value_search(&value_source(src), &base, ITEM_JOINT, &mut observation)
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
    let _ = refine(
        &WideValue,
        &sp,
        &base,
        None,
        ITEM_JOINT,
        None,
        &mut observed,
    );
    assert_eq!(observed.accumulator, Some(ValueAccumulator::Wide));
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

#[test]
fn a_move_that_drops_a_qualifying_texel_is_refused() {
    let (model, src, candidate) = qualifying_drop(packed_decode);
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
fn the_lower_half_fallback_has_its_own_candidates() {
    // Hand values: D3D mode 14 (16-bit codes, 4-bit deltas). Palette entries 4 to 7 share R half 1, G is half 0 up to
    // entry 6 and half 1 from entry 7, and entries 5 to 7 share B half 2; R keeps rising above entry 7. Every texel
    // has the D11 fixture's source, so entries 5 to 7 have equal double sums and entry 7 the least exact error. B's
    // delta of -8 cannot swap to +8, so texel 0 falls back to the lower half.
    let mut model = flat(13, 0);
    model.ep[0] = [[1, 0, 9], [8, 6, 1]];
    let sp = [InRange.src_pre(&[1.0, f32::from_bits(0x3300_0101), 0.0]); 16];
    let dp = palette(&model, 0).map(|p| InRange.dec_pre(&p));

    let mut first = model;
    first.idx = std::array::from_fn(|t| InRange.select_exhaustive(&sp[t], &dp).0);
    assert!(first.idx[0] >= 8, "{:?}", first.idx);
    assert_eq!(normalise_anchors(&first), None);

    let lower = InRange.select_exhaustive(&sp[0], &dp[..8]);
    assert_eq!(lower.0, 7);
    let mut terr = [0; 16];
    let mut indexed = model;
    let mut hooks = SelectHooks::default();
    assert!(reindex_regions(
        &InRange,
        &sp,
        &mut indexed,
        &mut terr,
        1,
        &mut hooks
    ));
    assert_eq!((indexed.idx[0], terr[0]), lower);
    // 16 texels, then texel 0 again over the lower half: a texel 0 limited to the lower half from the start makes 16.
    assert_eq!(hooks.counts.selects, 17);

    let mut no_fallback = SelectHooks {
        mutation: Some(Mutation::NoFallback),
        ..SelectHooks::default()
    };
    let (argmin_double, _) = InRange.select(&sp[0], &dp[..8], &mut no_fallback);
    assert_eq!(argmin_double, 5);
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
    let (model, src, _) = qualifying_drop(packed_decode);
    let base = pack(&model).unwrap();
    let peak = block_peak(&src);
    let (out, mask) = refine_hdr_block_with_mask(&src, &base, peak);
    assert_eq!(mask, Some((1 << 5) | (1 << 7)));
    assert_eq!(out, refine_hdr_block(&src, &base, peak));
}

// A correct search's cached score equals the fresh score after every accept.
// Inject a stale score at the write decision to exercise the defensive re-score.
pub(in crate::bc6h) fn check_final_with_stale_score() {
    let case = stale_score_case();
    let model = unpack(&case.base).unwrap();
    let candidate = unpack(&case.candidate).unwrap();
    assert_ne!(case.base, case.candidate);
    fn finish<M: Metric>(
        metric: &M,
        src: &[M::Src; 16],
        model: Model,
        candidate: Model,
        base: &[u8; 16],
        bytes: [u8; 16],
    ) {
        let sp = src.map(|rgb| metric.src_pre(&rgb));
        let original_error = metric.block_pre(&sp, &decode(&model));
        let stale_error = M::Err::default();
        assert!(metric.better(stale_error, original_error));
        assert!(!metric.better(metric.block_pre(&sp, &decode(&candidate)), original_error));
        let mut observation = Observation::default();
        let mut search = Search {
            metric,
            sp: &sp,
            guard: None,
            cur: candidate,
            terr: [stale_error; 16],
            err: stale_error,
            bytes,
            sweep_start: None,
            observation: &mut observation,
        };
        assert_eq!(search.finish(base, original_error), *base);
        search.observation.mutation = Some(Mutation::NoFinalCheck);
        assert_eq!(search.finish(base, original_error), bytes);
    }
    finish(
        &InRange,
        &case.value_src,
        model,
        candidate,
        &case.base,
        case.candidate,
    );
    finish(
        &Hdr::new(),
        &case.src,
        model,
        candidate,
        &case.base,
        case.candidate,
    );
}
