//! `policy::allowed_encodings` (owner, 2026-10-13): the (format, tag) pairs a format picker may offer.
use engine::config::*;
use engine::policy::{allowed_encodings, availability, Availability};
use engine::presets::PresetRegistry;

fn pairs(v: &[(Format, ColorTag)]) -> String {
    v.iter()
        .map(|(f, t)| {
            format!(
                "{}/{}",
                f.id(),
                serde_json::to_value(t).unwrap().as_str().unwrap()
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Every built-in preset's sub-type default (and the encodings its rules or facts switch to) is allowed; the table
/// is printed (`--nocapture`) for the report.
#[test]
fn every_built_in_default_is_allowed() {
    let reg = PresetRegistry::builtin().unwrap();
    let mut bad = vec![];
    for t in [Target::Cs, Target::Vanilla] {
        println!("== {t:?}");
        for st in Subtype::ALL {
            let allowed = allowed_encodings(st, t);
            if availability(t, st) != Availability::Available {
                // CFG-UNAVAILABLE: the file is never written, so no encoding is valid.
                assert!(allowed.is_empty(), "{st:?} {t:?}");
                println!("{:<20} (unavailable)", st.id());
                continue;
            }
            println!("{:<20} {}", st.id(), pairs(&allowed));
            assert!(!allowed.is_empty(), "{st:?} {t:?}");
            let mut wanted = vec![];
            for p in reg.selectable() {
                if p.target.is_none_or(|pt| pt == t) {
                    let prof = reg.profile(&p.id, t, st).unwrap();
                    wanted.push((p.id.clone(), prof.format, prof.color.tag));
                }
            }
            // DECISIONS S3: an LDR emissive becomes BC7 sRGB.
            if st == Subtype::PbrEmissive {
                wanted.push(("hdr-source fact".into(), Format::Bc7, ColorTag::Srgb));
            }
            // cs-compact's BC1 rule for opaque colour keeps the sub-type's tag.
            let bc1 = [
                Subtype::Diffuse,
                Subtype::PbrAlbedo,
                Subtype::Glow,
                Subtype::PbrSubsurface,
                Subtype::PbrFuzz,
                Subtype::SubsurfaceTint,
                Subtype::BacklightTint,
                Subtype::UiSky,
                Subtype::SkinAlbedo,
            ];
            if t == Target::Cs && bc1.contains(&st) {
                let tag = reg.profile("cs-compact", t, st).unwrap().color.tag;
                wanted.push(("cs-compact BC1 rule".into(), Format::Bc1, tag));
            }
            for (src, f, tag) in wanted {
                if !allowed.contains(&(f, tag)) {
                    bad.push(format!("{t:?} {} {src}: {f:?}/{tag:?}", st.id()));
                }
            }
        }
    }
    assert!(bad.is_empty(), "defaults the rules forbid: {bad:#?}");
}

#[test]
fn owner_rules_hold() {
    use Subtype::*;
    assert_eq!(
        allowed_encodings(ComplexGrass, Target::Cs),
        vec![(Format::Bc7, ColorTag::Unorm)]
    );
    // PBR colour is sRGB but for BC6H, which has no tag (Note NC2).
    for st in [PbrAlbedo, PbrSubsurface, PbrFuzz] {
        let a = allowed_encodings(st, Target::Cs);
        assert!(
            a.iter()
                .filter(|(f, _)| !f.is_hdr())
                .all(|(_, t)| *t == ColorTag::Srgb),
            "{st:?}: {a:?}"
        );
    }
    for t in [Target::Cs, Target::Vanilla] {
        for st in Subtype::ALL {
            let a = allowed_encodings(st, t);
            if matches!(
                st.category(),
                Category::Normal | Category::Grayscale | Category::MixedPacked
            ) {
                assert!(
                    a.iter().all(|(_, t)| *t == ColorTag::Unorm),
                    "{st:?} {t:?}: {a:?}"
                );
            }
            if st.category() == Category::Normal {
                assert!(
                    a.iter()
                        .all(|(f, _)| *f != Format::Bc6hUf16 && *f != Format::Bc4),
                    "{st:?} {t:?}: {a:?}"
                );
            }
            if t != Target::Cs {
                assert!(a.iter().all(|(f, t)| !f.is_hdr() && *t != ColorTag::Srgb));
            }
        }
    }
}

/// Notes IP, NZ: CS rebuilds a PBR normal's Z from a two-channel map, so a `pbr_normal` is offered BC5 and RG8 (UNORM
/// only: they have no _SRGB form). The other normal types, and BC4 and R8 on a `pbr_normal`, stay refused.
#[test]
fn a_pbr_normal_is_offered_bc5_and_rg8_and_no_other_xy_format() {
    use Subtype::*;
    let pbr = allowed_encodings(PbrNormal, Target::Cs);
    for f in [Format::Bc5, Format::Rg8] {
        assert!(
            pbr.contains(&(f, ColorTag::Unorm)),
            "pbr_normal: {}",
            pairs(&pbr)
        );
        assert!(!pbr.contains(&(f, ColorTag::Srgb)));
    }
    for f in [Format::Bc4, Format::R8] {
        assert!(!pbr.iter().any(|(x, _)| *x == f), "{f:?}: {}", pairs(&pbr));
    }
    for st in [CoatNormal, Normal, LandscapeNormal, DetailNormal, Msn] {
        for t in [Target::Cs, Target::Vanilla] {
            let a = allowed_encodings(st, t);
            assert!(
                !a.iter()
                    .any(|(f, _)| matches!(f, Format::Bc5 | Format::Rg8)),
                "{st:?} {t:?}: {}",
                pairs(&a)
            );
        }
    }
    assert!(allowed_encodings(PbrNormal, Target::Vanilla).is_empty());
}

#[test]
fn l16_follows_r8_without_becoming_a_default() {
    let reg = PresetRegistry::builtin().unwrap();
    for target in [Target::Cs, Target::Vanilla] {
        for st in Subtype::ALL {
            let a = allowed_encodings(st, target);
            let tags = |id| {
                a.iter()
                    .filter_map(|(f, t)| (f.id() == id).then_some(*t))
                    .collect::<Vec<_>>()
            };
            assert_eq!(tags("l16"), tags("r8"), "{target:?} {st:?}");
            assert!(!tags("l16").contains(&ColorTag::Srgb));
            if availability(target, st) == Availability::Available {
                for p in reg
                    .selectable()
                    .into_iter()
                    .filter(|p| p.target.is_none_or(|t| t == target))
                {
                    assert_ne!(reg.profile(&p.id, target, st).unwrap().format.id(), "l16");
                }
            }
        }
    }
}

/// Note VW: one-channel UNORM under every target.
#[test]
fn gray_allows_bc4_r8_and_l16_only() {
    for t in [Target::Cs, Target::Vanilla] {
        let mut a = allowed_encodings(Subtype::Gray, t);
        a.sort_by_key(|(f, _)| f.id());
        assert_eq!(
            a,
            vec![
                (Format::Bc4, ColorTag::Unorm),
                (Format::L16, ColorTag::Unorm),
                (Format::R8, ColorTag::Unorm)
            ],
            "{t:?}: {}",
            pairs(&a)
        );
    }
}

/// Note PP: four 8-bit channels of vector data, linear, under cs only.
#[test]
fn hair_normal_flow_allows_bc7_and_rgba8_unorm_only() {
    let mut a = allowed_encodings(Subtype::HairNormalFlow, Target::Cs);
    a.sort_by_key(|(f, _)| f.id());
    let want = [Format::Bc7, Format::Rgba8].map(|f| (f, ColorTag::Unorm));
    assert_eq!(a, want, "{}", pairs(&a));
    assert!(allowed_encodings(Subtype::HairNormalFlow, Target::Vanilla).is_empty());
}

/// CS's skin texture loader reads RGBA8, BGRA8, BC1, BC2, BC3 and BC7 only, so a `skin_wet` or `skin_rfaos` is offered
/// nothing else.
#[test]
fn skin_wet_allows_only_cs_loader_formats() {
    let ok = [Format::Bc1, Format::Bc3, Format::Bc7, Format::Rgba8];
    for st in [Subtype::SkinWet, Subtype::SkinRfaos] {
        let a = allowed_encodings(st, Target::Cs);
        assert!(!a.is_empty(), "{st:?}");
        assert!(
            a.iter().all(|(f, _)| ok.contains(f)),
            "{st:?}: {}",
            pairs(&a)
        );
    }
}

/// Note FM38: rgb8 is offered where rgba8 is offered with a linear tag, under both targets, and never with `_SRGB`, a
/// cubemap included (owner ruling T27B-c).
#[test]
fn rgb8_is_allowed_where_rgba8_unorm_is() {
    for t in [Target::Cs, Target::Vanilla] {
        for st in Subtype::ALL {
            let a = allowed_encodings(st, t);
            let rgba8 = a.contains(&(Format::Rgba8, ColorTag::Unorm));
            let rgb8 = a.contains(&(Format::Rgb8, ColorTag::Unorm));
            // CS's skin loader reads no RGB8 (it has no 24-bit format), and a packed hair normal needs its alpha.
            let want = rgba8
                && engine::policy::cs_skin_loader_ok(st, Format::Rgb8)
                && st != Subtype::HairNormalFlow;
            assert_eq!(rgb8, want, "{st:?} {t:?}: {}", pairs(&a));
            assert!(
                !a.iter()
                    .any(|&(f, tag)| f == Format::Rgb8 && tag != ColorTag::Unorm),
                "{st:?} {t:?}: {}",
                pairs(&a)
            );
        }
    }
}
