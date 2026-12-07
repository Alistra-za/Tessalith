//! The combo trial's `tests/repick.rs` (refine-cheap, SHA-256 `39e1d3a3...`), ported. Its count expectations are
//! kept verbatim and run at the knobs it set; its properties run at production's knobs. Not ported:
//! `repick_guard_reindex_improves_the_admissible_decode` (production has no guard-aware re-index). The trial's
//! guard took its qualifying mask from a file; production qualifies the source itself (`PeakGuard::new`), so the
//! guard tests read that mask.

use std::collections::BTreeSet;

use super::super::block::{anchors, decode, pack, region_of, unpack};
use super::super::guard::PeakGuard;
use super::super::metric::{Hdr, InRange};
use super::super::oracle::witness::block_peak;
use super::super::search::{
    hdr_search, refine, value_search, Counts, Observation, ITEM_JOINT, ITEM_REPICK,
};
use super::*;
use crate::h2f;
use texcore::dds::DdsPixelFormat;
use texcore::decode::{decode_level, Decoded};

const D3D_11: u8 = 10;

/// The trial's xorshift (`tests/repick.rs` `Rng`).
struct Rng(u64);

impl Rng {
    fn below(&mut self, limit: u32) -> u16 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % u64::from(limit)) as u16
    }
}

fn blank(mode: u8, part: u8) -> Model {
    Model {
        mode,
        part,
        ep: [[[0; 3]; 2]; 2],
        idx: [0; 16],
    }
}

fn texcore_block(bytes: &[u8; 16]) -> [Rgb; 16] {
    let Decoded::Hdr(px) =
        decode_level(DdsPixelFormat::Bc6hUf16, 4, 4, bytes).expect("decode_level")
    else {
        panic!("BC6H decoded as LDR");
    };
    std::array::from_fn(|t| px[t].map(|v| half::f16::from_f32(v).to_bits()))
}

fn observation(knobs: Option<RepickKnobs>) -> Observation {
    Observation {
        knobs,
        ..Observation::default()
    }
}

/// The re-pick alone on the value route (the trial's `ctx(&InRange)`, items `RREPICK`).
fn value_repick(src: &[[f32; 3]; 16], base: &[u8; 16], obs: &mut Observation) -> [u8; 16] {
    value_search(src, base, ITEM_REPICK, obs)
}

/// The re-pick alone on the HDR metric under the peak guard.
fn hdr_repick(src: &[Rgb; 16], base: &[u8; 16], peak: f32, obs: &mut Observation) -> [u8; 16] {
    hdr_search(src, base, peak, ITEM_REPICK, obs)
}

/// The re-pick alone on the HDR metric with no guard (the trial's context without `hdr`).
fn free_hdr_repick(src: &[Rgb; 16], base: &[u8; 16], obs: &mut Observation) -> [u8; 16] {
    let metric = Hdr::new();
    let sp = src.map(|rgb| metric.src_pre(&rgb));
    refine(&metric, &sp, base, None, ITEM_REPICK, Some(src), obs)
}

#[test]
fn seed_quantisation_finds_the_nearest_finished_endpoint() {
    let mut rng = Rng(0xfb39_d406_a3bf_fcef);
    let widths: BTreeSet<_> = MODES.iter().map(|mode| mode.epb).collect();
    for epb in widths {
        let decoded: Vec<_> = (0..1u32 << epb).map(|c| finished(c as u16, epb)).collect();
        for _ in 0..10_000 {
            let h = rng.below(0x7c00);
            let want = decoded
                .iter()
                .enumerate()
                .min_by_key(|&(_, &v)| v.abs_diff(h))
                .unwrap()
                .0;
            assert_eq!(
                usize::from(seed_code(h, epb)),
                want,
                "epb {epb}, half {h:#06x}"
            );
        }
    }
    assert_eq!(finished(seed_code(0x3c00, 16), 16), 0x3c00);
}

fn recover_generators(mode: u8) {
    let mut rng = Rng(0x948d_475c_1eba_9983);
    let two = mode == D3D_10;
    let regions = if two { 2 } else { 1 };
    let top = if two { 7 } else { 15 };
    let code_top = if two { 30 } else { 494 };
    let wrong = pack(&blank(if two { D3D_11 } else { D3D_10 }, 0)).unwrap();
    for i in 0..2_000 {
        let mut m = blank(mode, if two { rng.below(32) as u8 } else { 0 });
        for ep in &mut m.ep[..regions] {
            for ch in 0..3 {
                let a = rng.below(code_top);
                ep[0][ch] = a;
                ep[1][ch] = a + 1 + rng.below(code_top - u32::from(a));
            }
        }
        for idx in &mut m.idx {
            *idx = rng.below(u32::from(top) + 1) as u8;
        }
        for (r, &a) in anchors(&m)[..regions].iter().enumerate() {
            m.idx[a] = 0;
            let b = (0..16)
                .rev()
                .find(|&t| t != a && region_of(&m, t) == r)
                .unwrap();
            m.idx[b] = top;
        }
        let src = decode(&m).map(|p| p.map(h2f));
        assert!(InRange.block(&src, &texcore_block(&wrong)) > 0);
        let out = value_repick(&src, &wrong, &mut observation(None));
        assert_eq!(
            InRange.block(&src, &texcore_block(&out)),
            0,
            "generator {i}, {m:?}"
        );
    }
}

#[test]
fn repick_recovers_a_reachable_generator() {
    recover_generators(D3D_10);
}

#[test]
fn repick_recovers_a_one_region_generator() {
    recover_generators(D3D_11);
}

#[test]
fn the_ranking_ignores_the_input_mode() {
    let mut m = blank(D3D_10, 27);
    m.ep = [[[2, 11, 20], [13, 4, 26]], [[29, 6, 15], [23, 27, 7]]];
    for r in 0..2 {
        let texels = (0..16)
            .filter(|&t| region_of(&m, t) == r)
            .collect::<Vec<_>>();
        for (t, idx) in texels
            .into_iter()
            .zip([0, 7, 3, 0, 7, 3].into_iter().cycle())
        {
            m.idx[t] = idx;
        }
    }
    let src = decode(&m).map(|p| p.map(h2f));
    let ranks = [blank(D3D_10, 1), blank(D3D_11, 0)].map(|input| {
        let mut obs = observation(None);
        value_repick(&src, &pack(&input).unwrap(), &mut obs);
        obs.trace.ranked_parts
    });
    assert_eq!(ranks[0], ranks[1]);
    let list = ranks[0].expect("the re-pick ranks every partition");
    assert_eq!(list[0], 27);

    let src = [[0.0; 3]; 16];
    let input = pack(&blank(D3D_11, 0)).unwrap();
    let mut obs = observation(None);
    value_repick(&src, &input, &mut obs);
    assert_eq!(
        obs.trace.ranked_parts,
        Some(std::array::from_fn(|p| p as u8)),
        "equal scores use partition order"
    );
}

fn random_input(rng: &mut Rng, mode: u8) -> [u8; 16] {
    let info = &MODES[usize::from(mode)];
    let two = info.regions == 2;
    let mut m = blank(mode, if two { rng.below(32) as u8 } else { 0 });
    let size = 1u32 << info.epb;
    m.ep[0][0] = std::array::from_fn(|_| rng.below(size));
    let base = m.ep[0][0];
    for ep in
        m.ep.iter_mut()
            .take(usize::from(info.regions))
            .flatten()
            .skip(1)
    {
        for c in 0..3 {
            ep[c] = if info.transformed {
                let width = 1u32 << info.delta[c];
                ((u32::from(base[c]) + size + u32::from(rng.below(width)) - width / 2) % size)
                    as u16
            } else {
                rng.below(size)
            };
        }
    }
    let n = if two { 8 } else { 16 };
    m.idx = std::array::from_fn(|_| rng.below(n) as u8);
    for &a in &anchors(&m)[..usize::from(info.regions)] {
        m.idx[a] &= (n / 2 - 1) as u8;
    }
    pack(&m).unwrap()
}

/// The trial's `compare`: the output never scores worse, and it differs from the input exactly when it is better.
fn compare<M: Metric>(metric: &M, src: &[M::Src; 16], input: &[u8; 16], out: [u8; 16]) -> bool {
    let old = metric.block(src, &texcore_block(input));
    let new = metric.block(src, &texcore_block(&out));
    assert!(new <= old, "{new:?} > {old:?}");
    assert_eq!(out != *input, metric.better(new, old));
    out != *input
}

#[test]
fn repick_never_raises_the_error() {
    let mut rng = Rng(0xba2f_e050_ca98_30b5);
    let mut improved = [0; 2];
    for i in 0..140 {
        let input = random_input(&mut rng, i % 14);
        let src = texcore_block(&input).map(|p| {
            p.map(|v| (i32::from(v) + i32::from(rng.below(257)) - 128).clamp(0, 0x7bff) as u16)
        });
        let ldr = src.map(|p| p.map(|v| (h2f(v).min(1.0) * 65535.0).round() / 65535.0));
        let out = value_repick(&ldr, &input, &mut observation(None));
        improved[0] += usize::from(compare(&InRange, &ldr, &input, out));
        let out = hdr_repick(&src, &input, block_peak(&src), &mut observation(None));
        improved[1] += usize::from(compare(&Hdr::new(), &src, &input, out));
    }
    assert!(
        improved.into_iter().all(|n| n > 0),
        "need improvements for both metrics: {improved:?}"
    );

    let black = [[0; 3]; 16];
    let mut input = blank(D3D_11, 0);
    input.ep[0][1] = [1; 3];
    let input = pack(&input).unwrap();
    let out = free_hdr_repick(&black, &input, &mut observation(None));
    assert!(
        !compare(&Hdr::new(), &black, &input, out),
        "a zero-error tie keeps the input"
    );
}

#[test]
fn repick_respects_the_guard() {
    let mut input = blank(D3D_11, 0);
    input.ep[0] = [[500; 3]; 2];
    let input = pack(&input).unwrap();
    let dec = texcore_block(&input);
    for add_peak in [false, true] {
        let mut witnessed = false;
        for h in 0x3bb0..0x3c10 {
            let mut src = [[0; 3]; 16];
            src[0] = [h; 3];
            if add_peak {
                src[15] = [0x4400; 3];
            }
            let peak = block_peak(&src);
            let free = texcore_block(&free_hdr_repick(&src, &input, &mut observation(None)));
            let guard = PeakGuard::new(&src, &dec, peak);
            // Hand values: a lone bright texel among black ones qualifies; so do two.
            assert_eq!(guard.qmask(), if add_peak { 0x8001 } else { 0x0001 });
            if guard.admits(&free) {
                continue;
            }
            let mut obs = observation(None);
            let out = hdr_repick(&src, &input, peak, &mut obs);
            assert!(
                guard.admits(&texcore_block(&out)),
                "half {h:#06x}, second peak {add_peak}"
            );
            assert!(obs.counts.guard_refusals > 0);
            witnessed = true;
            break;
        }
        assert!(
            witnessed,
            "the free search must witness a loss, second peak {add_peak}"
        );
    }
}

/// The trial's `unity_guard_fixture`: a white source, a base at the largest half, the guard at a unit peak.
fn unity_guard_fixture() -> ([Rgb; 16], [u8; 16]) {
    let src = [[0x3c00; 3]; 16];
    let mut input = blank(D3D_11, 0);
    input.ep[0] = [[1023; 3]; 2];
    (src, pack(&input).unwrap())
}

const fn trial_knobs(parts: usize, polish: u32) -> RepickKnobs {
    RepickKnobs {
        parts,
        ptop: usize::MAX,
        polish,
    }
}

#[test]
fn repick_counts_all_improving_seeds_that_pass_the_guard() {
    let (src, input) = unity_guard_fixture();
    assert_eq!(texcore_block(&input), [[0x7bff; 3]; 16]);
    let mut obs = observation(Some(trial_knobs(8, 0)));
    let out = hdr_repick(&src, &input, 1.0, &mut obs);
    assert_eq!(texcore_block(&out), src);
    let Counts {
        guard_refusals,
        accepted,
        passed,
        ..
    } = obs.counts;
    assert_eq!(guard_refusals, 74);
    assert_eq!(accepted, 1);
    assert_eq!(obs.trace.repicked, 1);
    assert_eq!(passed, 10, "all improving seeds admitted by the guard");
    assert_eq!(passed + guard_refusals, 84);
}

#[test]
fn repick_honours_parts_and_polish() {
    let (src, input) = unity_guard_fixture();
    for (parts, reindexed, seeds) in [(4, 56, 44), (8, 96, 84)] {
        for polish in [0, 1] {
            let mut obs = observation(Some(trial_knobs(parts, polish)));
            hdr_repick(&src, &input, 1.0, &mut obs);
            // The best orientation of each one-region mode enters polish once.
            assert_eq!(
                obs.counts.sweeps,
                u64::from(polish) * seeds,
                "parts {parts}, polish {polish}"
            );
            if polish == 0 {
                assert_eq!(obs.counts.unrepresentable, 0);
                // Ten modes per partition, plus four orientations for each one-region mode.
                assert_eq!(obs.counts.candidates, reindexed, "parts {parts}");
            }
        }
    }
}

#[test]
fn repick_carries_its_model() {
    let mut rng = Rng(0xb026_ece6_1926_162b);
    let mut changed = 0;
    for i in 0..112 {
        let input = random_input(&mut rng, i % 14);
        let src = texcore_block(&random_input(&mut rng, (i + 7) % 14));
        let mut obs = observation(None);
        let out = hdr_repick(&src, &input, block_peak(&src), &mut obs);
        let parsed = unpack(&out).unwrap();
        if out != input {
            assert_eq!(Some(parsed), obs.trace.model);
            assert_eq!(decode(&parsed), texcore_block(&out));
            assert_eq!(obs.trace.repicked, 1);
            changed += 1;
        }
    }
    assert!(changed > 0, "a changed output must exercise the trace");
}

#[test]
fn a_wide_block_ignores_the_repick() {
    let (base, halves) = super::super::oracle::witness::generated(4);
    let mut src = halves.map(|rgb| rgb.map(h2f));
    // Hand value: the f32 255e-9 has an ulp of 2^-45 and is off the 2^-32 grid.
    src[5][1] = 1e-9;
    let mut obs = observation(None);
    let out = value_search(&src, &base, ITEM_REPICK | ITEM_JOINT, &mut obs);
    assert_eq!(obs.trace.ranked_parts, None, "no ranking ran");
    assert_eq!(
        out,
        value_search(&src, &base, ITEM_JOINT, &mut observation(None))
    );
}

#[test]
fn production_knobs_are_the_combo_trials() {
    // Hand values: the combo trial's `--parts 8 --ptop 8 --polish 3` (maxplus-combo `pc2-candidates.cmds`).
    assert_eq!((REPICK_PARTS, REPICK_PTOP, REPICK_POLISH), (8, 8, 3));
    assert_eq!(ITEM_REPICK, 0x10);
}
