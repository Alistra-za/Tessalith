//! M4 Task 3: the profile fields `mips.normal_base` and `mips.bake_clamp`, their checks, and provenance `set`; and
//! the range check of `mips.kaiser_width` (Note LX8), planned the same way.
use engine::api::*;
use engine::codes::Code;
use engine::config::*;
use engine::dds::read_dds;
use engine::decode::{decode_level, Decoded};
use engine::events::*;
use engine::overrides::parse_set;
use engine::policy::{AcceptSuggestions, JobStatus, Provenance, ResolvedJob};
use engine::presets::PresetRegistry;
use image::{ImageBuffer, Luma, Rgb, Rgba};
use std::path::Path;
use std::sync::Arc;

fn plan(dir: &Path, sets: &[&str]) -> Plan {
    let mut req = BatchRequest::new(vec![dir.join("in")], dir.join("out"), Target::Cs);
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    req.overrides = sets.iter().map(|s| parse_set(s).unwrap()).collect();
    Engine::new()
        .unwrap()
        .plan(
            req,
            &Reporter::new(Arc::new(NullSink), "t"),
            &CancelToken::default(),
        )
        .unwrap()
}

fn rmaos(dir: &Path) {
    let p = dir.join("in/textures/pbr/iron_rmaos.png");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(16, 16, |x, _| Rgba([(x * 16) as u8, 0, 200, 255]))
        .save(p)
        .unwrap();
}

#[test]
fn every_builtin_profile_renormalises_mip_0_and_clamps_at_a_quarter() {
    let r = PresetRegistry::builtin().unwrap();
    for t in [Target::Cs, Target::Vanilla] {
        for st in Subtype::ALL {
            let p = r.base_profile(t, st);
            assert_eq!(
                (p.mips.normal_base, p.mips.bake_clamp),
                (NormalBase::Renormalize, 0.25),
                "{t:?} {st:?}"
            );
        }
    }
}

#[test]
fn the_new_fields_are_settable_at_every_scope() {
    assert!(parse_set("mips.normal_base=keep").is_ok());
    assert!(parse_set("file:**/iron_n.png.mips.normal_base=keep").is_ok());
    assert!(parse_set("subtype:rmaos.mips.bake_clamp=0.5").is_ok());
    assert!(parse_set("mips.normal_base_typo=keep").is_err());
}

#[test]
fn a_bake_clamp_outside_zero_to_one_is_cfg_invalid_on_a_roughness_member() {
    for (v, bad) in [
        ("0.0", true),
        ("1.5", true),
        ("-0.1", true),
        ("1.0", false),
        ("0.25", false),
    ] {
        let d = tempfile::tempdir().unwrap();
        rmaos(d.path());
        let p = plan(
            d.path(),
            &[&format!("file:**/iron_rmaos.png.mips.bake_clamp={v}")],
        );
        let j = &p.jobs[0];
        let invalid = j.warnings.iter().any(|w| w.code == Code::CfgInvalid);
        assert_eq!(invalid, bad, "{v}: {:?}", j.warnings);
        if bad {
            assert!(
                matches!(&j.status, JobStatus::Error { codes } if codes.contains(&Code::CfgInvalid)),
                "{v}: {:?}",
                j.status
            );
        }
    }
}

/// An `_n` whose columns alternate between ±0.9 in X, so every 2x2 footprint adds the whole limit.
fn steep_n(dir: &Path, rel: &str) {
    let p = dir.join("in").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(16, 16, |x, _| {
        Rgb([if x % 2 == 0 { 242u8 } else { 13 }, 128, 183])
    })
    .save(p)
    .unwrap();
}

/// The job whose output is `name`: a packed output's input is one of its sources.
fn job<'a>(p: &'a Plan, name: &str) -> &'a ResolvedJob {
    p.jobs
        .iter()
        .find(|j| j.output.file_name().is_some_and(|n| n == name))
        .unwrap_or_else(|| panic!("no job for {name}"))
}

/// Note PS4: a complex `_m` reads the limit where its `_n` opts in to the gloss bake, so the range check covers it, with
/// or without that `_n`. Catches a check that asks for packed roughness or a `_cnr` only.
#[test]
fn a_bake_clamp_outside_zero_to_one_is_cfg_invalid_on_a_complex_material() {
    for with_n in [true, false] {
        for (v, bad) in [
            ("0.0", true),
            ("1.5", true),
            ("-0.1", true),
            ("1.0", false),
            ("0.25", false),
        ] {
            let d = tempfile::tempdir().unwrap();
            let m = d.path().join("in/textures/clutter/bolt_m.png");
            std::fs::create_dir_all(m.parent().unwrap()).unwrap();
            ImageBuffer::from_fn(16, 16, |x, _| Rgba([64, (x * 16) as u8, 200, 255]))
                .save(m)
                .unwrap();
            let clamp = format!("file:**/bolt_m.png.mips.bake_clamp={v}");
            let mut sets = vec!["file:**/bolt_m.png.subtype=complex_material", &clamp];
            if with_n {
                steep_n(d.path(), "textures/clutter/bolt_n.png");
                sets.push("file:**/bolt_n.png.subtype=normal");
                sets.push("file:**/bolt_n.png.mips.normal=renormalize_bake");
            }
            let p = plan(d.path(), &sets);
            let j = job(&p, "bolt_m.dds");
            let invalid = j.warnings.iter().any(|w| w.code == Code::CfgInvalid);
            assert_eq!(invalid, bad, "{v}, _n {with_n}: {:?}", j.warnings);
            let failed = matches!(&j.status, JobStatus::Error { codes } if codes.contains(&Code::CfgInvalid));
            assert_eq!(failed, bad, "{v}, _n {with_n}: {:?}", j.status);
            assert_eq!(j.bake.is_some(), with_n && !bad, "{v}, _n {with_n}");
        }
    }
}

/// Note PS4: the limit is the baked texture's own (`_rmaos`), never the `_n`'s, through every way of setting it and for a
/// packed `_rmaos` too. With roughness 0 and every footprint at the cap, mip 1 stores 255 * sqrt(limit): 102 for 0.16,
/// 127.5 stored as 128 for 0.25. Catches the limit read from the `_n`'s profile.
#[test]
fn the_receivers_limit_decides_the_written_mip() {
    let toml = |scope: &str, key: &str, v: f64| {
        format!("[{scope}.\"{key}\"]\nmips = {{ bake_clamp = {v} }}\n")
    };
    for packed in [false, true] {
        for (receiver, normal, want) in [(0.16, 0.25, 102), (0.25, 0.16, 128)] {
            // A packed output's `[files]` key has no extension; a glob matches it with its first source's.
            let key = if packed {
                "iron_rmaos"
            } else {
                "iron_rmaos.png"
            };
            let ways: [(&str, String, Vec<String>); 4] = [
                (
                    "[files]",
                    toml("files", &format!("textures/pbr/{key}"), receiver)
                        + &toml("files", "textures/pbr/iron_n.png", normal),
                    vec![],
                ),
                (
                    "[subtypes]",
                    toml("subtypes", "rmaos", receiver) + &toml("subtypes", "pbr_normal", normal),
                    vec![],
                ),
                (
                    "--set file:",
                    String::new(),
                    vec![
                        format!("file:**/iron_rmaos.png.mips.bake_clamp={receiver}"),
                        format!("file:**/iron_n.png.mips.bake_clamp={normal}"),
                    ],
                ),
                (
                    "--set subtype:",
                    String::new(),
                    vec![
                        format!("subtype:rmaos.mips.bake_clamp={receiver}"),
                        format!("subtype:pbr_normal.mips.bake_clamp={normal}"),
                    ],
                ),
            ];
            for (way, text, mut sets) in ways {
                let at = format!("{way}, packed {packed}, limit {receiver}");
                let d = tempfile::tempdir().unwrap();
                steep_n(d.path(), "textures/pbr/iron_n.png");
                let dir = d.path().join("in/textures/pbr");
                if packed {
                    for f in ["iron_roughness.png", "iron_metallic.png"] {
                        ImageBuffer::from_pixel(16, 16, Luma([0u8]))
                            .save(dir.join(f))
                            .unwrap();
                    }
                } else {
                    ImageBuffer::from_pixel(16, 16, Rgba([0u8, 0, 200, 255]))
                        .save(dir.join("iron_rmaos.png"))
                        .unwrap();
                }
                std::fs::write(d.path().join("in/sdc.toml"), text).unwrap();
                sets.push("subtype:rmaos.format=rgba8".into());
                let p = plan(
                    d.path(),
                    &sets.iter().map(String::as_str).collect::<Vec<_>>(),
                );
                let j = job(&p, "iron_rmaos.dds");
                assert_eq!(j.pack.is_some(), packed, "{at}");
                assert!(j.bake.is_some(), "{at}: {:?}", j.warnings);
                assert_eq!(
                    job(&p, "iron_n.dds").profile.mips.bake_clamp,
                    normal,
                    "{at}: the _n holds the other limit"
                );
                let out = j.output.clone();
                let rep = Reporter::new(Arc::new(NullSink), "t");
                let s = Engine::new()
                    .unwrap()
                    .run(p, &rep, &CancelToken::default())
                    .unwrap();
                assert_eq!(s.failed, 0, "{at}");
                let f = read_dds(&std::fs::read(out).unwrap()).unwrap();
                let (w, h, r) = f.levels[1].clone();
                let Decoded::Ldr(px) = decode_level(f.format, w, h, &f.data[r]).unwrap() else {
                    panic!("LDR expected")
                };
                assert!(px.iter().all(|p| p[0] == want), "{at}: R {}", px[0][0]);
            }
        }
    }
}

/// Note LX8: `mips.kaiser_width` outside 3 to 8 is CFG-INVALID, checked like `mips.bake_clamp` above, on an
/// otherwise eligible Kaiser diffuse. Catches a missing range check (a `u8` parses 2 and 9) and an off-by-one bound.
#[test]
fn a_kaiser_width_outside_three_to_eight_is_rejected() {
    for (v, bad) in [("2", true), ("9", true), ("3", false), ("8", false)] {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("in/textures/clutter/wall.png");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        ImageBuffer::from_fn(16, 16, |x, y| {
            Rgba([(x * 16) as u8, (y * 16) as u8, 90, 255])
        })
        .save(p)
        .unwrap();
        let p = plan(
            d.path(),
            &[
                "file:**/wall.png.subtype=diffuse",
                "file:**/wall.png.mips.filter=kaiser",
                &format!("file:**/wall.png.mips.kaiser_width={v}"),
            ],
        );
        let j = &p.jobs[0];
        assert_eq!(j.profile.mips.filter, MipFilter::Kaiser, "{v}");
        let invalid = j.warnings.iter().any(|w| w.code == Code::CfgInvalid);
        assert_eq!(invalid, bad, "{v}: {:?}", j.warnings);
        if bad {
            assert!(
                matches!(&j.status, JobStatus::Error { codes } if codes.contains(&Code::CfgInvalid)),
                "{v}: {:?}",
                j.status
            );
        } else {
            assert!(
                matches!(j.status, JobStatus::Ready),
                "{v}: {:?} {:?}",
                j.status,
                j.warnings
            );
        }
    }
}

#[test]
fn srgb_content_on_a_roughness_member_is_tag_content_mismatch() {
    let d = tempfile::tempdir().unwrap();
    rmaos(d.path());
    let p = plan(d.path(), &["file:**/iron_rmaos.png.color.content=srgb"]);
    let w = p.jobs[0]
        .warnings
        .iter()
        .find(|w| w.code == Code::TagContentMismatch)
        .expect("TAG-CONTENT-MISMATCH");
    assert!(w.message.contains("roughness"), "{}", w.message);
}

#[test]
fn provenance_set_round_trips() {
    assert_eq!(Provenance::Set.to_string(), "set");
    assert_eq!("set".parse::<Provenance>(), Ok(Provenance::Set));
    assert_eq!(
        serde_json::to_value(Provenance::Set).unwrap(),
        serde_json::json!("set")
    );
}
