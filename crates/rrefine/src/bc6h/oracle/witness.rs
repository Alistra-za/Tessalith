//! Deterministic inputs shared by Rust and kernel tests.

use super::super::block::{anchors, decode, pack, unpack, Model, MODES};
use super::super::block::{delta_fits, palette, region_of};
use super::super::search::swap0;
use crate::{h2f, Rgb};

// Captured at fd3aabe96 over seeds 0..2048 in order, 16 output bytes per seed.
pub const RELEASED_VALUE_SHA256: &str =
    "362ddd74fc41e7c227c4a4580f391ff389905d8e0e56fe0474e613f7551861c1";
pub const RELEASED_HDR_SHA256: &str =
    "f6b97e3b3a9220fc6fa36de184db6ae42e59565563bbe0ff370f1edcfc3037aa";

pub struct ValueCase {
    pub name: &'static str,
    pub src: [[f32; 3]; 16],
    pub base: [u8; 16],
}

pub struct HdrCase {
    pub name: &'static str,
    pub src: [Rgb; 16],
    pub base: [u8; 16],
    pub mip_peak: f32,
}

// Seeds selected by comparing each switched search with its production counterpart.
pub const CURRENT_MODEL_VALUE: &[(&str, u32)] = &[
    ("current_model_value_0", 0),
    ("current_model_value_1", 1),
    ("current_model_value_2", 2),
    ("current_model_value_3", 3),
    ("current_model_value_4", 4),
    ("current_model_value_5", 5),
    ("current_model_value_6", 6),
    ("current_model_value_7", 7),
];
pub const CURRENT_MODEL_HDR: &[(&str, u32)] = &[
    ("current_model_hdr_0", 0),
    ("current_model_hdr_1", 1),
    ("current_model_hdr_2", 2),
    ("current_model_hdr_3", 3),
    ("current_model_hdr_4", 4),
    ("current_model_hdr_5", 5),
    ("current_model_hdr_6", 6),
    ("current_model_hdr_7", 7),
];
pub const TIE_VALUE: &[(&str, u32)] = &[
    ("tie_value_506", 506),
    ("tie_value_1057", 1057),
    ("tie_value_1261", 1261),
    ("tie_value_1904", 1904),
    ("tie_value_2275", 2275),
    ("tie_value_2354", 2354),
    ("tie_value_2872", 2872),
    ("tie_value_3470", 3470),
];
pub const TIE_HDR: &[(&str, u32)] = &[("tie_hdr_7087", 7087)];
pub const MARGIN_HDR: &[(&str, u32)] = &[("margin_hdr_2251", 2251), ("margin_hdr_6040", 6040)];
pub const MOVE_ORDER_HDR: &[(&str, u32)] = &[
    ("move_order_hdr_1", 1),
    ("move_order_hdr_2", 2),
    ("move_order_hdr_4", 4),
    ("move_order_hdr_5", 5),
    ("move_order_hdr_6", 6),
    ("move_order_hdr_7", 7),
    ("move_order_hdr_8", 8),
    ("move_order_hdr_9", 9),
];

// Re-pick witnesses (Task 11 scratch search over generated seeds 0..512 in order, first four of each). Movers: `0x18`
// (`0x1A`) writes other bytes than `0x08` (`0x0A`). The rest change the `0x18`/`0x1A` bytes when one knob moves off
// the combo trial's: polish every seed, 2 polish sweeps, the lowest 7 polished, 7 partitions, and (HDR only) offering
// only the polished seeds. On the value route an unpolished seed never wins: each polished seed sorts before it by
// (error, seed) and polishing never raises its error, so it ends below the unpolished seed's error, or equal to it and
// offered first, and nothing refuses a seed; the strict `<` then never installs the unpolished one. On the HDR route
// the guard can refuse a polished seed.
pub const REPICK_MOVER_VALUE: &[(&str, u32)] = &[
    ("repick_mover_value_0", 0),
    ("repick_mover_value_1", 1),
    ("repick_mover_value_2", 2),
    ("repick_mover_value_3", 3),
];
pub const REPICK_MOVER_HDR: &[(&str, u32)] = &[
    ("repick_mover_hdr_0", 0),
    ("repick_mover_hdr_1", 1),
    ("repick_mover_hdr_2", 2),
    ("repick_mover_hdr_3", 3),
];
pub const POLISH_EVERY_VALUE: &[(&str, u32)] = &[
    ("polish_every_value_9", 9),
    ("polish_every_value_12", 12),
    ("polish_every_value_30", 30),
    ("polish_every_value_42", 42),
];
pub const POLISH_EVERY_HDR: &[(&str, u32)] = &[
    ("polish_every_hdr_9", 9),
    ("polish_every_hdr_30", 30),
    ("polish_every_hdr_36", 36),
    ("polish_every_hdr_42", 42),
];
pub const POLISH_TWO_VALUE: &[(&str, u32)] = &[
    ("polish_two_value_0", 0),
    ("polish_two_value_18", 18),
    ("polish_two_value_21", 21),
    ("polish_two_value_24", 24),
];
pub const POLISH_TWO_HDR: &[(&str, u32)] = &[
    ("polish_two_hdr_0", 0),
    ("polish_two_hdr_12", 12),
    ("polish_two_hdr_15", 15),
    ("polish_two_hdr_21", 21),
];
pub const PTOP_SEVEN_VALUE: &[(&str, u32)] = &[
    ("ptop_seven_value_9", 9),
    ("ptop_seven_value_51", 51),
    ("ptop_seven_value_168", 168),
    ("ptop_seven_value_183", 183),
];
pub const PTOP_SEVEN_HDR: &[(&str, u32)] = &[
    ("ptop_seven_hdr_114", 114),
    ("ptop_seven_hdr_160", 160),
    ("ptop_seven_hdr_166", 166),
    ("ptop_seven_hdr_241", 241),
];
pub const PARTS_SEVEN_VALUE: &[(&str, u32)] = &[
    ("parts_seven_value_12", 12),
    ("parts_seven_value_187", 187),
    ("parts_seven_value_333", 333),
    ("parts_seven_value_378", 378),
];
pub const PARTS_SEVEN_HDR: &[(&str, u32)] = &[
    ("parts_seven_hdr_42", 42),
    ("parts_seven_hdr_48", 48),
    ("parts_seven_hdr_114", 114),
    ("parts_seven_hdr_117", 117),
];
/// Value blocks whose 0x18 bytes change when the re-pick polishes up to 4 sweeps instead of 3: `generated` seeds in
/// order, the first four (the kernel's sweep limit, `the_sweep_limits_hold`).
pub const POLISH_FOURTH_VALUE: &[(&str, u32)] = &[
    ("polish_fourth_value_3", 3),
    ("polish_fourth_value_6", 6),
    ("polish_fourth_value_15", 15),
    ("polish_fourth_value_21", 21),
];
/// HDR blocks whose 0x1A bytes change when the re-pick polishes up to 4 sweeps instead of 3 (`generated` seeds in order).
pub const POLISH_FOURTH_HDR: &[(&str, u32)] = &[
    ("polish_fourth_hdr_6", 6),
    ("polish_fourth_hdr_21", 21),
    ("polish_fourth_hdr_27", 27),
    ("polish_fourth_hdr_30", 30),
];
/// HDR blocks whose 0x0A bytes change when the sweeps run a ninth time, and whose 0x1A bytes do (`generated` seeds in
/// order, up to 12,000; only two of the second kind lie below that).
pub const NINTH_SWEEP_HDR: &[(&str, u32)] = &[
    ("ninth_sweep_hdr_2741", 2741),
    ("ninth_sweep_hdr_4178", 4178),
    ("ninth_sweep_hdr_4196", 4196),
    ("ninth_sweep_hdr_4199", 4199),
];
pub const NINTH_SWEEP_REPICK_HDR: &[(&str, u32)] = &[
    ("ninth_sweep_repick_hdr_1019", 1019),
    ("ninth_sweep_repick_hdr_5529", 5529),
];
/// HDR blocks whose 0x1A bytes change when the re-pick admits its polished seeds without the guard: a polished seed of
/// least error fails it.
pub const GUARD_POLISHED_HDR: &[(&str, u32)] = &[
    ("guard_polished_hdr_9", 9),
    ("guard_polished_hdr_20", 20),
    ("guard_polished_hdr_34", 34),
    ("guard_polished_hdr_42", 42),
];
/// HDR blocks whose 0x1A bytes change when the re-pick admits its unpolished seeds without the guard: an unchosen seed
/// of least error fails it.
pub const GUARD_RESERVE_HDR: &[(&str, u32)] = &[
    ("guard_reserve_hdr_9", 9),
    ("guard_reserve_hdr_42", 42),
    ("guard_reserve_hdr_117", 117),
    ("guard_reserve_hdr_159", 159),
];
pub const POLISHED_ONLY_HDR: &[(&str, u32)] = &[
    ("polished_only_hdr_42", 42),
    ("polished_only_hdr_117", 117),
    ("polished_only_hdr_159", 159),
    ("polished_only_hdr_183", 183),
];

/// Every value re-pick witness list.
pub const REPICK_VALUE: [&[(&str, u32)]; 5] = [
    REPICK_MOVER_VALUE,
    POLISH_EVERY_VALUE,
    POLISH_TWO_VALUE,
    PTOP_SEVEN_VALUE,
    PARTS_SEVEN_VALUE,
];
/// Every HDR re-pick witness list.
pub const REPICK_HDR: [&[(&str, u32)]; 6] = [
    REPICK_MOVER_HDR,
    POLISH_EVERY_HDR,
    POLISH_TWO_HDR,
    PTOP_SEVEN_HDR,
    PARTS_SEVEN_HDR,
    POLISHED_ONLY_HDR,
];

/// A stored RGB whose pre-select double sums tie on G halves 0 and 1 (with equal R and B decodes): G scales to
/// 32641 * 2^-32, one unit nearer half 1, and a large R difference swamps the G squares.
pub const FALLBACK_SOURCE: [f32; 3] = [1.0, f32::from_bits(0x3300_0101), 0.0];

/// A `random_block` of `mode` from `seed` whose source is its own decode, with halves capped at 1.0 so production
/// takes MaxValue, and texel `texel` set to `FALLBACK_SOURCE`.
pub struct FallbackWitness {
    pub name: &'static str,
    pub seed: u64,
    pub mode: u8,
    pub texel: usize,
    /// The final bytes also move when the pre-select skips a later entry whose R alone equals the double winner's.
    pub red_only: bool,
}

const fn fw(
    name: &'static str,
    seed: u64,
    mode: u8,
    texel: usize,
    red_only: bool,
) -> FallbackWitness {
    FallbackWitness {
        name,
        seed,
        mode,
        texel,
        red_only,
    }
}

// Blocks whose final bytes change when the Grid pre-select skips its slow path, from a search of 2^16 tries (seeds
// in order, each over the 14 modes and `generated`, texel 1 + seed % 15): 1691 changed, 995 of them also with the
// R-only twin skip; none came from `generated`.
pub const FALLBACK_VALUE: &[FallbackWitness] = &[
    fw("fallback_m13_s0_t1", 0, 13, 1, false),
    fw("fallback_m0_s10_t11", 10, 0, 11, false),
    fw("fallback_m2_s10_t11", 10, 2, 11, false),
    fw("fallback_m4_s10_t11", 10, 4, 11, false),
    fw("fallback_m11_s15_t1", 15, 11, 1, true),
    fw("fallback_m12_s15_t1", 15, 12, 1, true),
    fw("fallback_m13_s15_t1", 15, 13, 1, true),
    fw("fallback_m2_s128_t9", 128, 2, 9, true),
];

// Blocks whose final bytes depend on texel 0's lower-half fallback in the Grid re-index: they change when a failed
// first `normalise_anchors` refuses the move, when texel 0 is limited to the lower half from the start, and when the
// fallback's own pre-select skips its slow path. From a search of 2^16 seeds in order, each over the 14 modes with
// `FALLBACK_SOURCE` at texel 0 (917,504 blocks): 439,467 changed under the first, 297,265 under the second, 809 under
// the third and 627 under all three; kept: the first one-region and the first three two-region blocks of those 627.
pub const TEXEL0_LOWER_VALUE: &[FallbackWitness] = &[
    fw("texel0_lower_m13_s168", 168, 13, 0, false),
    fw("texel0_lower_m4_s342", 342, 4, 0, false),
    fw("texel0_lower_m4_s811", 811, 4, 0, false),
    fw("texel0_lower_m6_s2509", 2509, 6, 0, false),
];

/// The base and stored source of a `FALLBACK_VALUE` or `TEXEL0_LOWER_VALUE` witness.
pub fn fallback_block(witness: &FallbackWitness) -> ([u8; 16], [[f32; 3]; 16]) {
    let base = random_block(witness.seed, witness.mode);
    let decoded = decode(&unpack(&base).unwrap());
    let mut src = decoded.map(|rgb| rgb.map(|h| h2f(h.min(0x3c00))));
    src[witness.texel] = FALLBACK_SOURCE;
    (base, src)
}

// Ordinary seed-0 controls. They cannot detect a skipped final re-score: skipping it changed no output of a valid
// search in 8192 seeds per route; `stale_score_case` exercises the re-score.
pub const SEED_0_CONTROL_VALUE: (&str, u32) = ("seed_0_control_value", 0);
pub const SEED_0_CONTROL_HDR: (&str, u32) = ("seed_0_control_hdr", 0);

/// The final write decision with a stale cached score: a search holds `candidate` with a cached block error of zero,
/// which beats the base's, while a fresh decode of `candidate` scores no better than the base on either route. The
/// final re-score keeps `base`; writing without it gives `candidate`.
pub struct StaleScoreCase {
    pub base: [u8; 16],
    pub candidate: [u8; 16],
    pub src: [Rgb; 16],
    pub value_src: [[f32; 3]; 16],
    pub mip_peak: f32,
}

pub fn stale_score_case() -> StaleScoreCase {
    let (base, src) = generated(0);
    let (candidate, _) = generated(1);
    StaleScoreCase {
        base,
        candidate,
        src,
        value_src: src.map(|rgb| rgb.map(h2f)),
        mip_peak: block_peak(&src),
    }
}

/// The 256 source and decode blocks of `metric/tests.rs` `hdr_block_error_keeps_the_trial_association`: random
/// finite halves, each decode within 64 codes of its source.
pub fn association_blocks() -> Vec<([Rgb; 16], [Rgb; 16])> {
    let mut state = 0xabcd_ef01_2345_6789_u64;
    let mut below = |upper: u32| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 32) as u32 % upper
    };
    (0..256)
        .map(|_| {
            let src: [Rgb; 16] =
                std::array::from_fn(|_| std::array::from_fn(|_| below(0x7c00) as u16));
            let dec = src.map(|p| {
                p.map(|h| (i32::from(h) + below(129) as i32 - 64).clamp(0, 0x7bff) as u16)
            });
            (src, dec)
        })
        .collect()
}

const RESERVED: [u8; 16] = [0b10011, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

/// Grid source fixtures and named value-search edge cases.
pub fn value_cases() -> Vec<ValueCase> {
    let (tie, tie_source) = lowest_index_case();
    let (exact, _) = generated_model(0);
    let from_model =
        |name, (model, src): (Model, [Rgb; 16])| value_case(name, pack(&model).unwrap(), src);
    let mut cases = vec![
        from_model("lower_half_fallback", fallback_case()),
        from_model("same_direction_anchor_swap", same_direction_case()),
        from_model("alternating_anchor_swap", alternating_case()),
        from_model("lowest_index_tie", (tie, tie_source)),
        from_model("exact_value", (exact, decode(&exact))),
        value_case("reserved_mode", RESERVED, [[0; 3]; 16]),
    ];
    cases.extend(
        [CURRENT_MODEL_VALUE, TIE_VALUE, &[SEED_0_CONTROL_VALUE]]
            .into_iter()
            .chain(REPICK_VALUE)
            .flatten()
            .map(|&(name, seed)| {
                let (base, src) = generated(seed);
                value_case(name, base, src)
            }),
    );
    cases.extend(
        FALLBACK_VALUE
            .iter()
            .chain(TEXEL0_LOWER_VALUE)
            .map(|witness| {
                let (base, src) = fallback_block(witness);
                ValueCase {
                    name: witness.name,
                    src,
                    base,
                }
            }),
    );
    cases
}

fn value_case(name: &'static str, base: [u8; 16], src: [Rgb; 16]) -> ValueCase {
    ValueCase {
        name,
        src: src.map(|rgb| rgb.map(h2f)),
        base,
    }
}

/// Guard and move-order fixtures with their source mip peak.
pub fn hdr_cases() -> Vec<HdrCase> {
    let (qualified, qualified_src, _) = qualifying_drop(decode);
    let (peak, peak_target) = peak_fixture(495, 561, 3);
    let (over, over_target) = peak_fixture(462, 670, 3);
    let (nonqual, nonqual_target) = peak_fixture(429, 561, 3);
    let zero = flat(10, 0);
    let mut black_mip = zero;
    black_mip.ep[0][1] = [2; 3];
    black_mip.idx[3] = 15;
    let black = [[0; 3]; 16];
    let from_model = |name, model: Model, src| hdr_case(name, pack(&model).unwrap(), src);
    let mut max_case = from_model("original_block_peak", peak, decode(&peak_target));
    max_case.mip_peak = 100.0;
    let mut cases = vec![
        from_model("qualifying_drop", qualified, qualified_src),
        max_case,
        from_model("qualifying_overshoot", over, decode(&over_target)),
        from_model("nonqualifying_overshoot", nonqual, decode(&nonqual_target)),
        from_model("black_mip", black_mip, black),
        from_model("zero_error", zero, black),
        hdr_case("reserved_mode", RESERVED, black),
    ];
    cases.extend(
        [
            CURRENT_MODEL_HDR,
            TIE_HDR,
            MARGIN_HDR,
            MOVE_ORDER_HDR,
            &[SEED_0_CONTROL_HDR],
        ]
        .into_iter()
        .chain(REPICK_HDR)
        .flatten()
        .map(|&(name, seed)| {
            let (base, src) = generated(seed);
            hdr_case(name, base, src)
        }),
    );
    cases
}

fn hdr_case(name: &'static str, base: [u8; 16], src: [Rgb; 16]) -> HdrCase {
    HdrCase {
        name,
        src,
        base,
        mip_peak: block_peak(&src),
    }
}

/// A valid packed unsigned block for a zero-based BC6H mode in 0..14.
pub fn random_block(seed: u64, mode: u8) -> [u8; 16] {
    // Xorshift's all-zero state is absorbing.
    let mut rng = Rng(if seed == 0 {
        0x9E37_79B9_7F4A_7C15
    } else {
        seed
    });
    pack(&random_model(&mut rng, mode)).unwrap()
}

/// The original Rust search fixture as a packed base and source RGB halves.
pub fn generated(seed: u32) -> ([u8; 16], [Rgb; 16]) {
    let (model, src) = generated_model(seed);
    (pack(&model).unwrap(), src)
}

pub(in crate::bc6h) fn flat(mode: u8, code: u16) -> Model {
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

pub(in crate::bc6h) fn generated_model(seed: u32) -> (Model, [Rgb; 16]) {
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

pub(in crate::bc6h) fn block_peak(src: &[Rgb; 16]) -> f32 {
    let rgba = src.map(|[r, g, b]| [r, g, b, 0]);
    super::super::mip_peak(&rgba, 4, || false).unwrap()
}

pub(in crate::bc6h) fn peak_fixture(dim: u16, bright: u16, overshoot: u16) -> (Model, Model) {
    let mut target = flat(10, dim);
    target.ep[0][1] = [bright; 3];
    target.idx[6] = 15;
    let mut base = target;
    base.ep[0][1] = [bright + overshoot; 3];
    (base, target)
}

pub(in crate::bc6h) fn qualifying_drop(
    decode_model: impl Fn(&Model) -> [Rgb; 16],
) -> (Model, [Rgb; 16], [Rgb; 16]) {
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
    let candidate = decode_model(&lowered);
    let mut source = candidate;
    source[5] = decode_model(&base)[5];
    (base, source, candidate)
}

pub(in crate::bc6h) fn fallback_case() -> (Model, [Rgb; 16]) {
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

pub(in crate::bc6h) fn same_direction_case() -> (Model, [Rgb; 16]) {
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

pub(in crate::bc6h) fn alternating_case() -> (Model, [Rgb; 16]) {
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

pub(in crate::bc6h) fn lowest_index_case() -> (Model, [Rgb; 16]) {
    // D3D mode 14 has several low indices that finish to the same half.
    let mut model = flat(13, 100);
    model.ep[0][1] = [105; 3];
    model.idx = [3; 16];
    (model, decode(&model))
}

// The combo trial's re-pick fixtures (refine-cheap `tests/repick.rs`, ported in `repick/tests.rs`).
const D3D_10: u8 = 9;
const D3D_11: u8 = 10;

/// The trial's xorshift: `Rng`'s steps, drawn as `u16`.
pub(in crate::bc6h) struct TrialRng(pub(in crate::bc6h) u64);

impl TrialRng {
    pub(in crate::bc6h) fn below(&mut self, limit: u32) -> u16 {
        let mut rng = Rng(self.0);
        self.0 = rng.next();
        (self.0 % u64::from(limit)) as u16
    }
}

/// The trial's `blank`: a model of `mode` and `part` with zero endpoints and indices.
pub(in crate::bc6h) fn blank(mode: u8, part: u8) -> Model {
    Model {
        mode,
        part,
        ep: [[[0; 3]; 2]; 2],
        idx: [0; 16],
    }
}

/// The trial's `recover_generators` model: D3D mode 10 (`two`) or 11, each region's B at least one code above its A
/// per channel, its anchor at index 0 and its last other texel at the top index, so the re-pick can reach it exactly.
pub(in crate::bc6h) fn trial_generator(rng: &mut TrialRng, two: bool) -> Model {
    let regions = if two { 2 } else { 1 };
    let top = if two { 7 } else { 15 };
    let code_top = if two { 30 } else { 494 };
    let mut m = if two {
        blank(D3D_10, rng.below(32) as u8)
    } else {
        blank(D3D_11, 0)
    };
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
    m
}

/// The trial's `random_input`: a packed block of `mode` with random codes, deltas within range and anchors in the
/// lower half.
pub(in crate::bc6h) fn random_input(rng: &mut TrialRng, mode: u8) -> [u8; 16] {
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

/// The trial's `unity_guard_fixture`: a white source and a base at the largest half (refined at a unit peak).
pub(in crate::bc6h) fn unity_guard_fixture() -> ([Rgb; 16], [u8; 16]) {
    let src = [[0x3c00; 3]; 16];
    let mut input = blank(D3D_11, 0);
    input.ep[0] = [[1023; 3]; 2];
    (src, pack(&input).unwrap())
}

/// The decode of `base`, each half moved by -128..=128 codes within `0..=0x7BFF` (the trial's
/// `repick_never_raises_the_error` source).
fn trial_perturbed(rng: &mut TrialRng, base: &[u8; 16]) -> [Rgb; 16] {
    decode(&unpack(base).unwrap()).map(|p| {
        p.map(|v| (i32::from(v) + i32::from(rng.below(257)) - 128).clamp(0, 0x7bff) as u16)
    })
}

/// The trial's `tests/repick.rs` sources on the value route, with the bases it re-picks: the 2,000 generators of each
/// of D3D modes 10 and 11 from an all-zero base of the other mode, the ranking fixture (partition 27) from two bases,
/// an all-zero source, and the 140 `repick_never_raises_the_error` sources on a 16-bit grid.
pub fn trial_repick_value_cases() -> Vec<ValueCase> {
    let stored = |src: &[Rgb; 16]| src.map(|p| p.map(h2f));
    let mut cases = Vec::new();
    for two in [true, false] {
        let mut rng = TrialRng(0x948d_475c_1eba_9983);
        let wrong = pack(&blank(if two { D3D_11 } else { D3D_10 }, 0)).unwrap();
        for _ in 0..2_000 {
            let src = stored(&decode(&trial_generator(&mut rng, two)));
            let name = if two {
                "trial_generator_two"
            } else {
                "trial_generator_one"
            };
            cases.push(ValueCase {
                name,
                src,
                base: wrong,
            });
        }
    }
    let mut ranked = blank(D3D_10, 27);
    ranked.ep = [[[2, 11, 20], [13, 4, 26]], [[29, 6, 15], [23, 27, 7]]];
    for r in 0..2 {
        let texels: Vec<_> = (0..16).filter(|&t| region_of(&ranked, t) == r).collect();
        for (t, idx) in texels
            .into_iter()
            .zip([0, 7, 3, 0, 7, 3].into_iter().cycle())
        {
            ranked.idx[t] = idx;
        }
    }
    for input in [blank(D3D_10, 1), blank(D3D_11, 0)] {
        cases.push(ValueCase {
            name: "trial_ranking",
            src: stored(&decode(&ranked)),
            base: pack(&input).unwrap(),
        });
    }
    cases.push(ValueCase {
        name: "trial_zero_source",
        src: [[0.0; 3]; 16],
        base: pack(&blank(D3D_11, 0)).unwrap(),
    });
    let mut rng = TrialRng(0xba2f_e050_ca98_30b5);
    for i in 0..140 {
        let base = random_input(&mut rng, i % 14);
        let src = trial_perturbed(&mut rng, &base);
        cases.push(ValueCase {
            name: "trial_never_raises",
            src: src.map(|p| p.map(|v| (h2f(v).min(1.0) * 65535.0).round() / 65535.0)),
            base,
        });
    }
    cases
}

/// The trial's `tests/repick.rs` sources on the HDR route, each at its own block peak unless named: the 140
/// `repick_never_raises_the_error` sources, its black source on a one-code base, `repick_respects_the_guard`'s sweep of a
/// bright texel 0 (alone and with a second peak at texel 15) on a flat base, the unity guard fixture at peak 1.0 and the
/// 112 `repick_carries_its_model` pairs.
pub fn trial_repick_hdr_cases() -> Vec<HdrCase> {
    let mut cases = Vec::new();
    let mut rng = TrialRng(0xba2f_e050_ca98_30b5);
    for i in 0..140 {
        let base = random_input(&mut rng, i % 14);
        cases.push(hdr_case(
            "trial_never_raises",
            base,
            trial_perturbed(&mut rng, &base),
        ));
    }
    let mut one_code = blank(D3D_11, 0);
    one_code.ep[0][1] = [1; 3];
    cases.push(hdr_case(
        "trial_zero_tie",
        pack(&one_code).unwrap(),
        [[0; 3]; 16],
    ));
    let mut flat_500 = blank(D3D_11, 0);
    flat_500.ep[0] = [[500; 3]; 2];
    let flat_500 = pack(&flat_500).unwrap();
    for (name, second_peak) in [("trial_guard", false), ("trial_guard_two_peaks", true)] {
        for h in 0x3bb0..0x3c10 {
            let mut src = [[0; 3]; 16];
            src[0] = [h; 3];
            if second_peak {
                src[15] = [0x4400; 3];
            }
            cases.push(hdr_case(name, flat_500, src));
        }
    }
    let (white, top) = unity_guard_fixture();
    cases.push(HdrCase {
        name: "trial_unity_guard",
        src: white,
        base: top,
        mip_peak: 1.0,
    });
    let mut rng = TrialRng(0xb026_ece6_1926_162b);
    for i in 0..112 {
        let base = random_input(&mut rng, i % 14);
        let src = decode(&unpack(&random_input(&mut rng, (i + 7) % 14)).unwrap());
        cases.push(hdr_case("trial_carries_model", base, src));
    }
    cases
}

pub(in crate::bc6h) struct Rng(pub(in crate::bc6h) u64);

impl Rng {
    pub(in crate::bc6h) fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    pub(in crate::bc6h) fn below(&mut self, n: u32) -> u32 {
        (self.next() % u64::from(n)) as u32
    }
}

pub(in crate::bc6h) fn mask(epb: u8) -> u32 {
    (1u32 << epb) - 1
}

/// A code with a share of edge values (0, 1, max - 1, max).
fn code(rng: &mut Rng, epb: u8) -> u16 {
    let m = mask(epb);
    (match rng.below(8) {
        0 => 0,
        1 => 1,
        2 => m - 1,
        3 => m,
        _ => rng.below(m + 1),
    }) as u16
}

/// A signed `d`-bit delta with a share of the range's ends and zero.
fn delta(rng: &mut Rng, d: u8) -> i32 {
    let half = 1i32 << (d - 1);
    match rng.below(8) {
        0 => -half,
        1 => half - 1,
        2 => 0,
        _ => rng.below(1 << d) as i32 - half,
    }
}

pub(in crate::bc6h) fn model_index_bits(mode: u8) -> u8 {
    if MODES[mode as usize].regions == 2 {
        3
    } else {
        4
    }
}

/// A valid model built by construction: base codes, deltas drawn in their signed range and wrapped, anchors' top
/// bits clear.
pub(in crate::bc6h) fn random_model(rng: &mut Rng, mode: u8) -> Model {
    let info = &MODES[mode as usize];
    let regions = info.regions as usize;
    let mut m = Model {
        mode,
        part: if regions == 2 { rng.below(32) as u8 } else { 0 },
        ep: [[[0; 3]; 2]; 2],
        idx: [0; 16],
    };
    for channel in &mut m.ep[0][0] {
        *channel = code(rng, info.epb);
    }
    for e in 1..2 * regions {
        for c in 0..3 {
            m.ep[e / 2][e % 2][c] = if info.transformed {
                ((i32::from(m.ep[0][0][c]) + delta(rng, info.delta[c])) as u32 & mask(info.epb))
                    as u16
            } else {
                code(rng, info.epb)
            };
        }
    }
    let ib = model_index_bits(mode);
    for index in &mut m.idx {
        *index = rng.below(1 << ib) as u8;
    }
    let a = anchors(&m);
    for &t in &a[..regions] {
        m.idx[t] &= (1 << (ib - 1)) - 1;
    }
    m
}
