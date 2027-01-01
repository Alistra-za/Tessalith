//! Answers on de94a21a5. Exercise the consumers too, including legal pairs on both targets.
use crate::config::*;
use crate::image::{Rgba32F, SourceInfo};
use crate::ops::Domain;
use crate::presets::{AlphaContent, PresetRegistry};
use crate::{checks, encode, manifest, mips, ops, policy, rdo, suggest};
use std::fmt::Write;

#[test]
fn built_in_answers() {
    let registry = PresetRegistry::builtin().unwrap();
    let white = crate::analyse::analyse(
        &Rgba32F::new(4, 4, [0.2, 0.4, 0.6, 1.0]),
        &SourceInfo {
            bit_depth: 8,
            channels: 4,
            has_alpha: true,
            is_float: false,
            stored_half: false,
            reread: false,
        },
    );
    assert_eq!(Subtype::ALL.len(), 35);
    let mut expected = include_str!("../tests/type_info.txt").lines();
    for (index, st) in Subtype::ALL.into_iter().enumerate() {
        assert_eq!(st.info().builtin_index(), Some(index));
        assert_eq!(Subtype::from_id(st.id()), Some(st));
        assert_eq!(
            st.info().requires_data_alpha(),
            st.id() == "hair_normal_flow"
        );
        assert_eq!(st.is_skin_detail(), st.id() == "skin_detail");
        assert_eq!(st.is_pbr_normal(), st.id() == "pbr_normal");
        assert_eq!(st.info().signed_rg(), st.id() == "flow");
        assert_eq!(st.info().self_bakes(), st.id() == "coat_normal");
        assert_eq!(st.is_complex_material(), st.id() == "complex_material");
        assert_eq!(
            st.channel_of(ChannelKind::Gray).is_some(),
            st.id() == "gray"
        );
        assert_eq!(st.is_packed_hair(), st.id() == "hair_normal_flow");
        assert_eq!(
            st.normal_family() == Some(NormalFamily::ModelSpace),
            st.id() == "msn"
        );
        assert_eq!(
            st.is_complex_grass() || st.is_cubemap(),
            matches!(st.id(), "complex_grass" | "cubemap")
        );
        let mut p = registry.base_profile(Target::Cs, st);
        let mut row = format!(
            "{} {} {:?} {:?} {:?} {:?} {:?} guard={}/{} weights={:?}",
            st.id(),
            manifest::encode_version(st),
            st.category(),
            st.normal_family(),
            st.channel_layout(),
            p.format,
            p.alpha.policy,
            p.encoder.channel_guard.mask(),
            p.alpha.exact_opaque,
            p.encoder.bc7_weights
        );
        p.mips.variance_bake = None;
        p.mips.normal_base = NormalBase::Keep;
        p.format = Format::Bc7;
        p.alpha.policy = AlphaPolicy::Data;
        p.encoder.perceptual = false;
        p.encoder.bc7_weights = None;
        p.encoder.rdo = RdoLevel::Off;
        let hints = checks::hints_for_subtype(st, true);
        let work = crate::test_support::work(Rgba32F::new(1, 1, [0.5; 4]), Domain::Stored, true);
        write!(
            row,
            " domain={:?} steps={:?} resize={:?} gloss={:?}",
            ops::domain_for(&p),
            hints.steps,
            st.info()
                .scalar_rules()
                .and_then(|rules| rules.iter().position(|&r| r == MipRule::SquaredRoughness)),
            mips::complex_gloss_channel(&work, &p)
        )
        .unwrap();
        for (name, yes) in [
            ("green", policy::takes_green(st)),
            ("curl", hints.curl),
            ("straight", hints.exr_straight),
            ("detail", checks::low_detail_profile_eligible(&p)),
            ("unit", st.always_unit_base(Format::Bc7)),
            ("unitXY", st.always_unit_base(Format::Bc5)),
            ("rejectKeep", st.needs_unit_base(Format::Bc5)),
            (
                "lengths",
                mips::keeps_normal_lengths(&p, st, Domain::Normal, 2),
            ),
            ("variance", st.receives_variance()),
            ("defaultBake", p.bakes_variance()),
            (
                "selfBake",
                mips::self_bake(&p, Domain::Normal, true).is_some(),
            ),
            ("packDefault", st.info().uses_roughness_default()),
            ("bc1Weights", p.bc1_channel_subtype()),
            ("gone", policy::alpha_gone(&p, &white)),
            ("opaque", policy::alpha_surely_opaque(&p, &white)),
            ("data", policy::alpha_is_data(&p, &white)),
            ("pbr", st.is_pbr_map()),
            ("clip", st.info().clips_sdr()),
        ] {
            if yes {
                write!(row, " {name}").unwrap();
            }
        }
        for a in [AlphaContent::None, AlphaContent::Constant255] {
            write!(
                row,
                " {a:?}={:?}",
                suggest::suggest_alpha(st, a, 1.0).map(|x| x.0)
            )
            .unwrap();
        }
        for alpha in [AlphaPolicy::Data, AlphaPolicy::Remove] {
            p.alpha.policy = alpha;
            p.format = Format::Bc7;
            write!(
                row,
                " {alpha:?}={:?}/{:?}",
                encode::profile_route(&p, "", Effort::Default, false),
                encode::profile_route(&p, "", Effort::Max, true)
            )
            .unwrap();
            for f in [Format::Bc7, Format::Bc1, Format::Bc3] {
                p.format = f;
                write!(row, "/{:?}", rdo::class(&p)).unwrap();
            }
        }
        if policy::resolve_bc3_storage(&mut p).is_some() {
            row.push_str(" bc3To1");
        }
        for target in [Target::Cs, Target::Vanilla] {
            write!(row, " {target:?}={:?}", policy::availability(target, st)).unwrap();
            for (f, t) in policy::allowed_encodings(st, target) {
                write!(row, " {}{:?}", f.id(), t).unwrap();
            }
        }
        assert_eq!(expected.next(), Some(row.as_str()), "{st:?}");
    }
    assert_eq!(expected.next(), None);
}
