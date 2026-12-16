use super::super::block::{decode, pack, unpack};
use super::super::guard::PeakGuard;
use super::super::metric::{Hdr, InRange, Metric};
use super::super::{
    peak_qmask, refine_hdr_block, refine_value_block, tone_table, unpacks, value_grid_source,
};
use super::witness::*;
use super::*;
use crate::h2f;
use sha2::{Digest, Sha256};

#[test]
fn value_grid_source_scales_on_grid_and_refuses_off_grid() {
    let (_, halves) = generated(1);
    let mut src = halves.map(|rgb| rgb.map(h2f));
    let scaled = value_grid_source(&src).expect("widened halves fit the value grid");
    for (t, rgb) in src.iter().enumerate() {
        for (c, &v) in rgb.iter().enumerate() {
            assert_eq!(scaled[3 * t + c].to_bits(), (v * 255.0).to_bits());
        }
    }
    // Hand values: 0.5 + 2^-16 is no binary16 (it rounds to 0.5), but times 255 it is 127.5 + 255 * 2^-16, exact in f32
    // (bits 0x42FF01FE) and on the 2^-32 grid, so a stored value between two halves stays on the Grid.
    let between = 0.5 + 2f32.powi(-16);
    assert_eq!(half::f16::from_f32(between).to_bits(), 0x3800);
    src[2][0] = between;
    let scaled = value_grid_source(&src).expect("0.5 + 2^-16 fits the value grid");
    assert_eq!(scaled[6].to_bits(), 0x42FF_01FE);
    // Hand value: the f32 255e-9 has an ulp of 2^-45 and is off the 2^-32 grid.
    src[5][1] = 1e-9;
    assert_eq!(value_grid_source(&src), None);
}

#[test]
fn peak_qmask_is_the_guard_mask() {
    let mut nonzero = false;
    for (base, src) in (0..1024).map(generated).chain([{
        let (base, _) = generated(1);
        let mut src = [[0; 3]; 16];
        src[5] = [0x4c00, 0x4900, 0x4100];
        (base, src)
    }]) {
        let dec = decode(&unpack(&base).unwrap());
        let qmask = PeakGuard::new(&src, &dec, block_peak(&src)).qmask();
        assert_eq!(peak_qmask(&src), qmask);
        nonzero |= qmask != 0;
    }
    assert!(nonzero);
}

fn output_hashes(
    value: impl Fn(&[[f32; 3]; 16], &[u8; 16]) -> [u8; 16],
    hdr: impl Fn(&[Rgb; 16], &[u8; 16], f32) -> [u8; 16],
) -> (String, String) {
    let mut value_hash = Sha256::new();
    let mut hdr_hash = Sha256::new();
    for seed in 0..2048 {
        let (base, src) = generated(seed);
        value_hash.update(value(&src.map(|rgb| rgb.map(h2f)), &base));
        hdr_hash.update(hdr(&src, &base, block_peak(&src)));
    }
    (
        format!("{:x}", value_hash.finalize()),
        format!("{:x}", hdr_hash.finalize()),
    )
}

fn assert_released((value, hdr): (String, String)) {
    assert_eq!(
        (value.as_str(), hdr.as_str()),
        (RELEASED_VALUE_SHA256, RELEASED_HDR_SHA256)
    );
}

#[test]
fn production_refine_keeps_its_released_outputs() {
    assert_released(output_hashes(refine_value_block, refine_hdr_block));
}

#[test]
fn items_at_the_production_masks_are_the_released_outputs() {
    // Hand values: the kernel's item mask (plan D3) is 0x02 neighbour, 0x08 joint; production passes 0x08 and 0x0A.
    assert_eq!((ITEM_NEIGH, ITEM_JOINT), (0x02, 0x08));
    assert_released(output_hashes(
        |src, base| refine_value_block_items(src, base, 0x08),
        |src, base, peak| refine_hdr_block_items(src, base, peak, 0x0A),
    ));
}

#[test]
fn each_item_alone_moves_its_witness() {
    let (base, src) = generated(0);
    let value = src.map(|rgb| rgb.map(h2f));
    let peak = block_peak(&src);
    assert_eq!(refine_value_block_items(&value, &base, 0), base);
    assert_eq!(refine_hdr_block_items(&src, &base, peak, 0), base);
    for item in [ITEM_NEIGH, ITEM_JOINT] {
        let out = refine_hdr_block_items(&src, &base, peak, item);
        assert_ne!(out, base, "HDR item {item:#04x}");
        assert_ne!(
            refine_value_block_items(&value, &base, item),
            base,
            "value item {item:#04x}"
        );
    }
    assert_ne!(
        refine_hdr_block_items(&src, &base, peak, ITEM_NEIGH),
        refine_hdr_block_items(&src, &base, peak, ITEM_JOINT),
    );
    assert_ne!(
        refine_value_block_items(&value, &base, ITEM_NEIGH),
        refine_value_block_items(&value, &base, ITEM_JOINT),
    );
}

#[test]
fn oracle_errors_are_the_metric() {
    let (base, src) = generated(1);
    let dec = decode(&unpack(&base).unwrap());
    let value = src.map(|rgb| rgb.map(h2f));
    let scaled = std::array::from_fn(|i| value[i / 3][i % 3] * 255.0);
    assert_ne!(InRange.block(&value, &dec), 0);
    assert_eq!(value_error(&scaled, &dec), InRange.block(&value, &dec));
    let hdr = Hdr::new().block(&src, &dec);
    assert!(hdr > 0.0);
    assert_eq!(hdr_error(&src, &dec).to_bits(), hdr.to_bits());
}

#[test]
fn guard_floors_follow_the_supplied_mask_and_mip_peak() {
    // Hand values: equal-channel unit RGB has luminance 1.0 and black has luminance 0.0.
    let mut src = [[0x3c00; 3]; 16];
    let mut dec = src;
    src[1] = [0; 3];
    dec[4] = [0; 3];
    let (floors, max_floor) = guard_floors(&src, &dec, (1 << 1) | (1 << 4) | (1 << 6), 0.75);
    let mut expected = [0.0; 16];
    expected[6] = 1.0;
    assert_eq!(floors, expected);
    assert_eq!(max_floor, 0.75);
}

#[test]
fn block_oracles_and_host_validation_handle_valid_and_reserved_modes() {
    let (base, _) = generated(1);
    let model = unpack(&base).unwrap();
    assert!(unpacks(&base));
    assert_eq!(decode_block(&base), Some(decode(&model)));
    assert_eq!(repack(&base), Some(pack(&model).unwrap()));

    // Hand value from the BC6H mode field: low five bits 10011 are reserved.
    let mut reserved = [0; 16];
    reserved[0] = 0b10011;
    assert!(!unpacks(&reserved));
    assert_eq!(decode_block(&reserved), None);
    assert_eq!(repack(&reserved), None);
}

#[test]
fn host_tone_table_is_the_hdr_metric_table() {
    let table = tone_table();
    // Hand values: one row for each finite unsigned binary16 bit pattern, 13 exposures.
    assert_eq!(table.len(), 0x7c00);
    assert_eq!(table[0], [0.0; 13]);
    assert!(table[0x2000].windows(2).all(|w| w[0] < w[1]));
    assert_eq!(
        value_from_table(table, 0x3c00).to_bits(),
        Hdr::new()
            .block(&[[0x3c00; 3]; 16], &[[0; 3]; 16])
            .to_bits()
    );
}

fn value_from_table(table: &[[f64; 13]], half: u16) -> f64 {
    let mut texel = 0.0;
    for &x in &table[usize::from(half)] {
        for _ in 0..3 {
            texel += x * x;
        }
    }
    (0..16).fold(0.0, |block, _| block + texel)
}

#[test]
fn random_block_builds_valid_nonconstant_blocks_in_every_mode() {
    for mode in 0..14 {
        let a = random_block(0, mode);
        let b = random_block(1, mode);
        assert_eq!(unpack(&a).unwrap().mode, mode);
        assert_eq!(unpack(&b).unwrap().mode, mode);
        assert_ne!(a, b);
    }
}

#[test]
fn each_mutation_still_changes_its_witnesses() {
    mutation_cases::check();
    mutation_cases::check_repick();
    crate::bc6h::search::check_final_with_stale_score();
}

#[test]
fn the_repick_item_is_honoured_by_the_items_entry_points() {
    assert_eq!(ITEM_REPICK, 0x10);
    for &(name, seed) in REPICK_MOVER_VALUE {
        let (base, src) = generated(seed);
        let src = src.map(|rgb| rgb.map(h2f));
        assert_ne!(
            refine_value_block_items(&src, &base, ITEM_REPICK | ITEM_JOINT),
            refine_value_block_items(&src, &base, ITEM_JOINT),
            "{name}"
        );
    }
    for &(name, seed) in REPICK_MOVER_HDR {
        let (base, src) = generated(seed);
        let peak = block_peak(&src);
        assert_ne!(
            refine_hdr_block_items(&src, &base, peak, ITEM_REPICK | ITEM_NEIGH | ITEM_JOINT),
            refine_hdr_block_items(&src, &base, peak, ITEM_NEIGH | ITEM_JOINT),
            "{name}"
        );
    }
}

#[test]
fn witness_lists_hold_every_named_case() {
    let value = value_cases();
    let hdr = hdr_cases();
    for name in [
        "lower_half_fallback",
        "same_direction_anchor_swap",
        "alternating_anchor_swap",
        "lowest_index_tie",
        "exact_value",
        "reserved_mode",
    ] {
        assert!(
            value.iter().any(|case| case.name == name),
            "missing value {name}"
        );
    }
    for name in [
        "qualifying_drop",
        "original_block_peak",
        "qualifying_overshoot",
        "nonqualifying_overshoot",
        "black_mip",
        "zero_error",
        "reserved_mode",
    ] {
        assert!(
            hdr.iter().any(|case| case.name == name),
            "missing HDR {name}"
        );
    }
    mutation_cases::check_lists(&value, &hdr);
}

mod mutation_cases {
    use super::*;
    use crate::bc6h::repick::RepickKnobs;
    use crate::bc6h::search::{
        hdr_search, mutate_hdr, mutate_value, value_search, Mutation, Observation,
    };

    pub(super) fn check() {
        for (mutation, seeds) in [
            (Mutation::StaleStart, CURRENT_MODEL_VALUE),
            (Mutation::TieLe, TIE_VALUE),
        ] {
            assert!(
                !seeds.is_empty(),
                "{mutation:?} has no witness for this route"
            );
            for &(name, seed) in seeds {
                let (base, src) = generated(seed);
                let src = src.map(|rgb| rgb.map(h2f));
                assert_ne!(
                    mutate_value(&src, &base, mutation),
                    refine_value_block(&src, &base),
                    "{name}"
                );
            }
        }
        assert!(
            FALLBACK_VALUE.iter().any(|witness| witness.red_only),
            "no witness for the R-only twin skip"
        );
        for witness in FALLBACK_VALUE {
            let (base, src) = fallback_block(witness);
            let exact = refine_value_block(&src, &base);
            let mut mutations = vec![Mutation::NoFallback];
            if witness.red_only {
                mutations.push(Mutation::DuplicateRedOnly);
            }
            for mutation in mutations {
                assert_ne!(
                    mutate_value(&src, &base, mutation),
                    exact,
                    "{} {mutation:?}",
                    witness.name
                );
            }
        }
        assert!(!TEXEL0_LOWER_VALUE.is_empty());
        for witness in TEXEL0_LOWER_VALUE {
            let (base, src) = fallback_block(witness);
            let exact = refine_value_block(&src, &base);
            for mutation in [
                Mutation::NoLowerRetry,
                Mutation::LowerFirst,
                Mutation::LowerNoFallback,
            ] {
                assert_ne!(
                    mutate_value(&src, &base, mutation),
                    exact,
                    "{} {mutation:?}",
                    witness.name
                );
            }
        }
        for (mutation, seeds) in [
            (Mutation::StaleStart, CURRENT_MODEL_HDR),
            (Mutation::TieLe, TIE_HDR),
            (Mutation::NoMargin, MARGIN_HDR),
            (Mutation::JointFirst, MOVE_ORDER_HDR),
        ] {
            assert!(
                !seeds.is_empty(),
                "{mutation:?} has no witness for this route"
            );
            for &(name, seed) in seeds {
                let (base, src) = generated(seed);
                let peak = block_peak(&src);
                assert_ne!(
                    mutate_hdr(&src, &base, peak, mutation),
                    refine_hdr_block(&src, &base, peak),
                    "{name}"
                );
            }
        }
    }

    /// The `0x18`/`0x1A` bytes with one re-pick knob or switch off production's.
    fn repick_variant(
        route_hdr: bool,
        seed: u32,
        mutation: Option<Mutation>,
        knobs: Option<RepickKnobs>,
    ) -> [u8; 16] {
        let (base, src) = generated(seed);
        let mut observation = Observation {
            mutation,
            knobs,
            ..Observation::default()
        };
        if route_hdr {
            hdr_search(
                &src,
                &base,
                block_peak(&src),
                ITEM_REPICK | ITEM_NEIGH | ITEM_JOINT,
                &mut observation,
            )
        } else {
            value_search(
                &src.map(|rgb| rgb.map(h2f)),
                &base,
                ITEM_REPICK | ITEM_JOINT,
                &mut observation,
            )
        }
    }

    pub(super) fn check_repick() {
        let knobs = |parts, ptop, polish| {
            Some(RepickKnobs {
                parts,
                ptop,
                polish,
            })
        };
        let variants = [
            (
                "polish every seed",
                POLISH_EVERY_VALUE,
                POLISH_EVERY_HDR,
                knobs(8, usize::MAX, 3),
            ),
            (
                "2 polish sweeps",
                POLISH_TWO_VALUE,
                POLISH_TWO_HDR,
                knobs(8, 8, 2),
            ),
            (
                "polish the lowest 7",
                PTOP_SEVEN_VALUE,
                PTOP_SEVEN_HDR,
                knobs(8, 7, 3),
            ),
            (
                "7 partitions",
                PARTS_SEVEN_VALUE,
                PARTS_SEVEN_HDR,
                knobs(7, 8, 3),
            ),
        ];
        // Hand value: these knobs move one step off production's.
        assert_eq!((REPICK_PARTS, REPICK_PTOP, REPICK_POLISH), (8, 8, 3));
        for (what, value, hdr, knobs) in variants {
            for (route_hdr, seeds) in [(false, value), (true, hdr)] {
                assert!(!seeds.is_empty(), "{what}");
                for &(name, seed) in seeds {
                    assert_ne!(
                        repick_variant(route_hdr, seed, None, knobs),
                        repick_variant(route_hdr, seed, None, None),
                        "{name}: {what}"
                    );
                }
            }
        }
        assert!(!POLISH_FOURTH_VALUE.is_empty());
        for &(name, seed) in POLISH_FOURTH_VALUE {
            assert_ne!(
                repick_variant(false, seed, None, knobs(8, 8, 4)),
                repick_variant(false, seed, None, None),
                "{name}: 4 polish sweeps"
            );
        }
        let all = ITEM_REPICK | ITEM_NEIGH | ITEM_JOINT;
        let hdr =
            |seed: u32, items: u32, mutation: Option<Mutation>, knobs: Option<RepickKnobs>| {
                let (base, src) = generated(seed);
                let mut observation = Observation {
                    mutation,
                    knobs,
                    ..Observation::default()
                };
                hdr_search(&src, &base, block_peak(&src), items, &mut observation)
            };
        for (what, seeds, items, mutation, knobs) in [
            (
                "4 polish sweeps",
                POLISH_FOURTH_HDR,
                all,
                None,
                knobs(8, 8, 4),
            ),
            (
                "a ninth sweep",
                NINTH_SWEEP_HDR,
                ITEM_NEIGH | ITEM_JOINT,
                Some(Mutation::NinthSweep),
                None,
            ),
            (
                "a ninth sweep",
                NINTH_SWEEP_REPICK_HDR,
                all,
                Some(Mutation::NinthSweep),
                None,
            ),
            (
                "polished seeds unguarded",
                GUARD_POLISHED_HDR,
                all,
                Some(Mutation::UnguardedPolished),
                None,
            ),
            (
                "unpolished seeds unguarded",
                GUARD_RESERVE_HDR,
                all,
                Some(Mutation::UnguardedReserve),
                None,
            ),
        ] {
            assert!(!seeds.is_empty(), "{what}");
            for &(name, seed) in seeds {
                let production = hdr(seed, items, None, None);
                // The same search without the mutation or knob is production's; with it the bytes change.
                assert_ne!(
                    hdr(seed, items, mutation, knobs),
                    production,
                    "{name}: {what}"
                );
            }
        }
        assert!(!POLISHED_ONLY_HDR.is_empty());
        for &(name, seed) in POLISHED_ONLY_HDR {
            assert_ne!(
                repick_variant(true, seed, Some(Mutation::PolishedOnly), None),
                repick_variant(true, seed, None, None),
                "{name}"
            );
        }
    }

    pub(super) fn check_lists(value: &[ValueCase], hdr: &[HdrCase]) {
        for &(name, seed) in [CURRENT_MODEL_VALUE, TIE_VALUE, &[SEED_0_CONTROL_VALUE]]
            .into_iter()
            .chain(REPICK_VALUE)
            .flatten()
        {
            let (base, src) = generated(seed);
            let case = value.iter().find(|case| case.name == name).expect(name);
            assert_eq!(case.base, base, "{name}");
            assert_eq!(case.src, src.map(|rgb| rgb.map(h2f)), "{name}");
        }
        assert!(!FALLBACK_VALUE.is_empty() && !TEXEL0_LOWER_VALUE.is_empty());
        for (witness, prefix) in FALLBACK_VALUE
            .iter()
            .map(|w| (w, "fallback_"))
            .chain(TEXEL0_LOWER_VALUE.iter().map(|w| (w, "texel0_lower_")))
        {
            let name = witness.name;
            assert!(name.starts_with(prefix), "{name}");
            let (base, src) = fallback_block(witness);
            let case = value.iter().find(|case| case.name == name).expect(name);
            assert_eq!((case.base, case.src), (base, src), "{name}");
            assert_eq!(unpack(&base).unwrap().mode, witness.mode, "{name}");
            assert!(src[witness.texel] == FALLBACK_SOURCE, "{name}");
            // FALLBACK_VALUE plants away from the anchor; TEXEL0_LOWER_VALUE at region 0's anchor, texel 0.
            assert_eq!(witness.texel == 0, prefix == "texel0_lower_", "{name}");
            assert!(prefix == "fallback_" || !witness.red_only, "{name}");
            // In range (every stored half at most 1.0) and on the Grid, so production refines it with `InRange`.
            assert!(
                src.iter()
                    .flatten()
                    .all(|&v| half::f16::from_f32(v).to_bits() <= 0x3c00),
                "{name}"
            );
            assert!(value_grid_source(&src).is_some(), "{name}");
        }
        for &(name, seed) in [
            CURRENT_MODEL_HDR,
            TIE_HDR,
            MARGIN_HDR,
            MOVE_ORDER_HDR,
            &[SEED_0_CONTROL_HDR],
        ]
        .into_iter()
        .chain(REPICK_HDR)
        .flatten()
        {
            let (base, src) = generated(seed);
            let case = hdr.iter().find(|case| case.name == name).expect(name);
            assert_eq!(case.base, base, "{name}");
            assert_eq!(case.src, src, "{name}");
            assert_eq!(
                case.mip_peak.to_bits(),
                block_peak(&src).to_bits(),
                "{name}"
            );
        }
    }
}
