//! Target files constrain the result of all layers, including synthetic outputs.
use engine::api::*;
use engine::config::*;
use engine::derive::{recipe::LegacyParams, DeriveMode, DeriveRequest};
use engine::events::EventKind;
use engine::manifest::profile_sha256;
use engine::overrides::parse_set;
use engine::policy::{AcceptSuggestions, JobStatus, ResolvedJob};
use image::{ImageBuffer, Rgba};
use std::{fs, path::Path};

#[path = "common/plan_events.rs"]
mod plan_events;
use plan_events::plan_events as plan;

const LIMIT: &str = r#"schema_version = 1
name = "Test"
based_on = "vanilla"
newest_format = "bc3"
"#;

fn request(d: &Path, rules: &str, sets: &[&str]) -> BatchRequest {
    fs::create_dir_all(d.join("targets")).unwrap();
    fs::write(d.join("targets/test.toml"), rules).unwrap();
    let mut r = BatchRequest::new(vec![d.join("in")], d.join("out"), Target::Vanilla);
    r.target = Some("test".parse().unwrap());
    r.targets_dir = Some(d.join("targets"));
    r.accept = AcceptSuggestions::High;
    r.recursive = true;
    r.overrides = sets.iter().map(|s| parse_set(s).unwrap()).collect();
    r
}

fn png(d: &Path, name: &str) {
    let p = d.join("in/textures").join(name);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_pixel(64, 64, Rgba([128u8, 128, 255, 255]))
        .save(p)
        .unwrap();
}

// Exercise the real resolver, including the high-depth rules of cs-max.
fn type_project(d: &Path, base: Target, level: &str) -> BatchRequest {
    use engine::policy::{availability, Availability};
    let file = match base {
        Target::Vanilla => LIMIT.replace("bc3", level),
        Target::Cs => CS.replace("bc5", level),
    };
    let mut r = request(d, &file, &[]);
    for st in Subtype::ALL {
        if availability(base, st) != Availability::Available {
            continue;
        }
        let name = format!("sample{}.png", st.id().replace('_', ""));
        let path = d.join("in/textures").join(&name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let (w, h) = match st {
            Subtype::ComplexGrass => (64, 128),
            Subtype::Cubemap => (384, 64),
            _ => (64, 64),
        };
        ImageBuffer::from_fn(w, h, |x, y| {
            Rgba([32000u16 + (x * 4) as u16, 33000 + y as u16, 63400, 65535])
        })
        .save(path)
        .unwrap();
        r.overrides
            .push(parse_set(&format!("file:**/{name}.subtype={}", st.id())).unwrap());
    }
    r
}

#[test]
fn every_preset_job_has_a_legal_encoding_or_an_unavailable_type() {
    use engine::policy::{allowed_encodings, availability_with, Availability};
    use Format::*;
    let reg = engine::presets::PresetRegistry::builtin().unwrap();
    for base in [Target::Cs, Target::Vanilla] {
        for level in ["bc3", "bc5", "bc7", "bc6h"] {
            if base == Target::Cs && level == "bc3" {
                continue;
            }
            let dir = tempfile::tempdir().unwrap();
            let mut r = type_project(dir.path(), base, level);
            for preset in reg
                .selectable()
                .into_iter()
                .filter(|p| p.target.is_none_or(|t| t == base))
            {
                r.preset = Some(preset.id.clone());
                let (p, _) = plan(r.clone());
                assert_eq!(p.jobs.len(), r.overrides.len(), "{:?}", p.failed);
                let rules = p.rules.as_deref().unwrap();
                for st in Subtype::ALL {
                    let legal = allowed_encodings(st, base);
                    let valid: Vec<_> = legal
                        .iter()
                        .copied()
                        .filter(|(f, _)| rules.allows(*f))
                        .collect();
                    assert_eq!(
                        availability_with(base, st, Some(rules)) == Availability::Available,
                        !valid.is_empty()
                    );
                    if legal.is_empty() {
                        continue;
                    }
                    let j = job(&p, &format!("sample{}.dds", st.id().replace('_', "")));
                    let info = || {
                        format!(
                            "{base:?} {level} {} {st:?}: {:?} {:?}",
                            preset.id, j.status, j.warnings
                        )
                    };
                    if valid.is_empty() {
                        assert!(
                            matches!(j.status, JobStatus::Blocked { .. })
                                && j.warnings
                                    .iter()
                                    .any(|w| w.code.as_str() == "CFG-UNAVAILABLE"),
                            "{}",
                            info()
                        );
                        continue;
                    }
                    assert_eq!(j.profile.subtype, st);
                    assert_eq!(j.status, JobStatus::Ready, "{}", info());
                    assert!(
                        valid.contains(&(j.profile.format, j.profile.color.tag)),
                        "{}",
                        info()
                    );
                    if let Some((from, to)) = j.target_replacement {
                        let expected = match from {
                            Bc4 => R8,
                            Bc5 => Bc1,
                            Bc6hUf16 if level == "bc7" => Bc7,
                            Bc7 if st == Subtype::HairNormalFlow => Rgba8,
                            Bc7 | Bc6hUf16 if j.profile.alpha.policy == AlphaPolicy::Remove => Bc1,
                            Bc7 | Bc6hUf16 => Bc3,
                            _ => panic!("{}", info()),
                        };
                        assert_eq!(to, expected, "{}", info());
                        eprintln!("{level} {} {} {from:?} -> {to:?}", preset.id, st.id());
                    }
                }
            }
        }
    }
}

#[test]
fn bc6h_exports_the_same_profiles_and_bytes_as_the_base() {
    use engine::events::{NullSink, Reporter};
    let rep = Reporter::new(std::sync::Arc::new(NullSink), "bc6h");
    let engine = Engine::new().unwrap();
    for base in [Target::Cs, Target::Vanilla] {
        let dir = tempfile::tempdir().unwrap();
        let mut r = type_project(dir.path(), base, "bc6h");
        let (p, events) = plan(r.clone());
        assert!(replacements(&events).is_empty());
        r.target = Some(base.into());
        r.set_export(dir.path().join("base"));
        let (plain, _) = plan(r);
        assert_eq!(p.jobs.len(), plain.jobs.len());
        let mut paths = vec![];
        for j in &p.jobs {
            let other = plain.jobs.iter().find(|b| b.input == j.input).unwrap();
            assert_eq!(
                serde_json::to_value(&j.profile).unwrap(),
                serde_json::to_value(&other.profile).unwrap()
            );
            paths.push((j.output.clone(), other.output.clone()));
        }
        for run in [p, plain] {
            let summary = engine.run(run, &rep, &CancelToken::default()).unwrap();
            assert_eq!(summary.converted as usize, paths.len(), "{summary:?}");
        }
        for (file, other) in paths {
            assert!(
                fs::read(&file).unwrap() == fs::read(other).unwrap(),
                "{file:?}"
            );
        }
    }
}

#[test]
fn checked_and_planned_requests_keep_the_file_name_across_case_changes() {
    use engine::events::{NullSink, Reporter};
    use engine::session::Session;
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "stone.png");
    let mut req = request(d, LIMIT, &["subtype=diffuse"]);
    req.target = Some("TeST".parse().unwrap());
    let session = Session::new().unwrap();
    let checked = session.engine().check(req.clone()).unwrap();
    let installed = |r: &BatchRequest| assert_eq!(r.target.as_ref().unwrap().as_str(), "test");
    installed(checked.request());
    let rep = Reporter::new(std::sync::Arc::new(NullSink), "test");
    let cancel = CancelToken::default();
    let plan = session.plan_and_keep(req.clone(), &rep, &cancel).unwrap();
    installed(&plan.request);
    assert_eq!(plan.request.sig_without_files(), req.sig_without_files());
    req.target = Some("TEST".parse().unwrap());
    let partial = session.replan_sets(&req, &[], &rep, &cancel).unwrap();
    installed(&partial.plan.request);
}

#[test]
fn named_target_config_precedence_and_no_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "stone.png");
    let mut r = request(d, LIMIT, &["subtype=diffuse"]);
    r.target = None;
    let project = d.join("in/sdc.toml");
    let user = d.join("user.toml");
    r.user_config = Some(user.clone());
    fs::write(&user, "target='TeSt'\n").unwrap();
    let (p, events) = plan(r.clone());
    assert_eq!(p.target, Target::Vanilla);
    assert_eq!(p.preset_id, "vanilla-quality");
    assert!(events.iter().any(|e| matches!(&e.kind,EventKind::BatchStarted{target,..} if serde_json::to_value(target).unwrap()=="test")));
    assert_eq!(
        serde_json::to_value(engine::presets::ConfigFile::load(&user).unwrap()).unwrap()["target"],
        "TeSt"
    );
    fs::write(&project, "target='CS'").unwrap();
    assert_eq!(plan(r.clone()).0.target, Target::Cs);
    assert_eq!(
        serde_json::to_value(engine::presets::ConfigFile::load(&project).unwrap()).unwrap()
            ["target"],
        "CS"
    );
    fs::remove_file(&project).unwrap();
    fs::write(&user, "# user\ntarget='Oops'\n").unwrap();
    let err = Engine::new()
        .unwrap()
        .preflight(&r)
        .err()
        .unwrap()
        .to_string();
    assert!(
        err.contains("user.toml:2") && err.contains("Oops.toml"),
        "{err}"
    );
    fs::write(&user, "target='test'").unwrap();
    for bad in ["'typo'", "42", "'../oops'"] {
        fs::write(&project, format!("# first\n\ntarget={bad}\n")).unwrap();
        r.plan_only = true;
        let err = Engine::new()
            .unwrap()
            .preflight(&r)
            .err()
            .expect("must refuse a bad target")
            .to_string();
        assert!(
            err.contains("sdc.toml:3") && err.contains("target"),
            "{err}"
        );
    }
    fs::write(&project, "target='TEST'").unwrap();
    fs::write(
        d.join("targets/test.toml"),
        LIMIT.replace("name =", "title ="),
    )
    .unwrap();
    let err = Engine::new()
        .unwrap()
        .preflight(&r)
        .err()
        .unwrap()
        .to_string();
    assert!(
        err.contains("test.toml:2") && err.contains("title"),
        "{err}"
    );
}

fn job<'a>(p: &'a Plan, name: &str) -> &'a ResolvedJob {
    p.jobs
        .iter()
        .find(|j| j.output.ends_with(name))
        .unwrap_or_else(|| {
            panic!(
                "{name}: {:?}",
                p.jobs.iter().map(|j| &j.output).collect::<Vec<_>>()
            )
        })
}

fn check(j: &ResolvedJob, format: Format, header: HeaderForm) {
    assert_eq!(
        j.status,
        JobStatus::Ready,
        "{:?}: {:?}",
        j.output,
        j.warnings
    );
    assert_eq!(
        (j.profile.format, j.profile.header),
        (format, header),
        "{:?}",
        j.output
    );
}

#[test]
fn final_alpha_selects_a_replacement_and_only_one_notice_per_pair() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    for name in ["one.png", "two.png", "three.png"] {
        png(d, name);
    }
    let (p, events) = plan(request(
        d,
        LIMIT,
        &["subtype=diffuse", "file:**/three.png.alpha.policy=data"],
    ));
    check(job(&p, "one.dds"), Format::Bc1, HeaderForm::Auto);
    check(job(&p, "two.dds"), Format::Bc1, HeaderForm::Auto);
    check(job(&p, "three.dds"), Format::Bc3, HeaderForm::Auto);
    assert_eq!(events.iter().filter(|e| matches!(&e.kind, EventKind::Warning(w) if w.code.as_str()=="FMT-TARGET-REPLACED")).count(),2);
    let (p, _) = plan(request(
        d,
        LIMIT,
        &["subtype=diffuse", "format=bc3", "alpha.policy=remove"],
    ));
    let j = job(&p, "one.dds");
    check(j, Format::Bc1, HeaderForm::Auto);
    assert_eq!(j.profile.format_requested, Some(Format::Bc3));
}

#[test]
fn hand_picks_name_the_layer_and_cannot_be_allowed() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "stone.png");
    for (config, pick, place) in [
        ("[defaults]\nformat='bc7'", "", "[defaults]"),
        ("[subtypes.diffuse]\nformat='bc7'", "", "[subtypes.diffuse]"),
        (
            "[[rules]]\nmatch={glob='**/stone.png'}\noverrides={format='bc7'}",
            "",
            "rule",
        ),
        ("[files.'textures/stone.png']\nformat='bc7'", "", "[files"),
        ("", "format=bc7", "--set"),
        ("", "header=dx10", "--set"),
    ] {
        let mut r = request(d, LIMIT, &["subtype=diffuse"]);
        if !pick.is_empty() {
            r.overrides.push(parse_set(pick).unwrap());
        }
        let path = d.join("in/sdc.toml");
        fs::write(&path, config).unwrap();
        r.project_config = Some(path);
        r.allow.extend(engine::codes::Code::ALL.iter().copied());
        let (p, _) = plan(r);
        let j = &p.jobs[0];
        let w = j
            .warnings
            .iter()
            .find(|w| w.code.as_str() == "FMT-TARGET-FORBIDS")
            .unwrap_or_else(|| panic!("{place}: {:?}", j.warnings));
        assert_ne!(j.status, JobStatus::Ready);
        assert!(
            w.message.contains(place) && w.message.to_lowercase().contains("bc1"),
            "{}",
            w.message
        );
    }
}

#[test]
fn preset_rule_and_header_give_way_but_unavailable_types_block() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "stone.png");
    let mut r = request(d, LIMIT, &["subtype=diffuse"]);
    let preset = d.join("trial.toml");
    fs::write(&preset,"schema_version=1\nid='trial'\nversion='1.0.0'\nbase='vanilla-quality'\n[[rules]]\nmatch={glob='**/stone.png'}\noverrides={format='bc7',header='dx10'}").unwrap();
    r.preset_files.push(preset);
    r.preset = Some("trial".into());
    check(&plan(r).0.jobs[0], Format::Bc1, HeaderForm::Auto);
    let (p, _) = plan(request(d, LIMIT, &["subtype=complex_grass"]));
    assert!(p.jobs[0]
        .warnings
        .iter()
        .any(|w| w.code.as_str() == "CFG-UNAVAILABLE"));
}

#[test]
fn legacy_only_for_formats_that_need_it() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "stone.png");
    let (p, _) = plan(request(d, LIMIT, &["subtype=gray", "format=r8"]));
    check(&p.jobs[0], Format::R8, HeaderForm::Legacy);
    let (p, _) = plan(request(
        d,
        &LIMIT.replace("bc3", "bc5"),
        &["subtype=gray", "format=r8"],
    ));
    check(&p.jobs[0], Format::R8, HeaderForm::Auto);
}

#[test]
fn hashes_follow_only_changed_profiles() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "stone.png");
    png(d, "grey.png");
    let r = request(
        d,
        LIMIT,
        &[
            "file:**/stone.png.subtype=diffuse",
            "file:**/grey.png.subtype=gray",
        ],
    );
    let hashes = |r| {
        let p = plan(r).0;
        ["stone.dds", "grey.dds"].map(|n| profile_sha256(&job(&p, n).profile).unwrap())
    };
    let before = hashes(r.clone());
    fs::write(
        d.join("targets/test.toml"),
        LIMIT.replace("Test", "Renamed"),
    )
    .unwrap();
    assert_eq!(before, hashes(r.clone()));
    fs::write(d.join("targets/test.toml"), LIMIT.replace("bc3", "bc5")).unwrap();
    let after = hashes(r);
    assert_eq!(before[0], after[0]);
    assert_ne!(before[1], after[1]);
}

#[test]
fn packs_and_derived_heights_use_the_same_rules() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    for n in [
        "steel.png",
        "steel_n.png",
        "steel_rmaos.png",
        "steel_height.png",
    ] {
        png(d, &format!("landscape/{n}"));
    }
    let mut cs = BatchRequest::new(vec![d.join("in")], d.join("cs"), Target::Cs);
    cs.recursive = true;
    cs.accept = AcceptSuggestions::High;
    let mut r = request(d, LIMIT, &[]);
    r.derive = Some(DeriveRequest {
        mode: DeriveMode::Vanilla,
        params: LegacyParams::default(),
        sets: engine::also::derive_sets(&plan(cs).0, &Default::default()).0,
        drop: vec![],
        left_out: Default::default(),
        scanned: false,
    });
    let (p, _) = plan(r);
    check(job(&p, "steel_p.dds"), Format::R8, HeaderForm::Legacy);
    let diffuse = job(&p, "steel.dds");
    assert!(diffuse.derive.is_some());
    assert!(matches!(diffuse.profile.format, Format::Bc1 | Format::Bc3));
    for n in ["iron_glossiness.png", "iron_height.png", "iron_n.png"] {
        png(d, n);
    }
    let (p, _) = plan(request(d, LIMIT, &["set:iron.shader=complex_material"]));
    let packed = job(&p, "iron_m.dds");
    assert!(packed.pack.is_some());
    check(packed, Format::Bc3, HeaderForm::Auto);
}

const CS: &str = r#"schema_version=1
name="Test"
based_on="cs"
newest_format="bc5"
"#;

#[test]
fn automatic_shader_format_does_not_claim_a_forbidden_bc4() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    for name in ["wall.png", "wall_n.png", "wall_p.png"] {
        png(d, name);
    }
    let (p, _) = plan(request(d, LIMIT, &["set:wall.shader=parallax"]));
    let height = job(&p, "wall_p.dds");
    check(height, Format::R8, HeaderForm::Legacy);
    assert!(
        !matches!(
            height.provenance["format"],
            engine::presets::Provenance::Shader(_)
        ),
        "{:?}",
        height.provenance["format"]
    );
}

#[test]
fn hdr_replacements_clip_highlights_and_keep_the_sdr_transfer_curve() {
    use engine::decode::{decode_level, Decoded};
    use engine::events::{NullSink, Reporter};
    let rep = Reporter::new(std::sync::Arc::new(NullSink), "hdr");
    for (level, format) in [("bc5", Format::Bc1), ("bc7", Format::Bc7)] {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let root = d.join("in/textures");
        fs::create_dir_all(&root).unwrap();
        for file in ["sky.hdr", "lamp.hdr"] {
            // Solid highlights on the left, one per box on the right.
            ImageBuffer::from_fn(64, 64, |x, y| {
                let red = if x < 32 || (x % 2 == 0 && y % 2 == 0) {
                    10.0f32
                } else {
                    0.0
                };
                image::Rgb([red, 0.25, 0.5])
            })
            .save(root.join(file))
            .unwrap();
        }
        let mut r = request(
            d,
            &CS.replace("bc5", level),
            &[
                "mips.filter=box",
                "file:**/sky.hdr.subtype=hdr_sky",
                "file:**/lamp.hdr.subtype=pbr_emissive",
            ],
        );
        r.preset = Some("cs-max".into());
        let (p, _) = plan(r);
        let mut outputs = vec![];
        for (name, srgb) in [("sky.dds", false), ("lamp.dds", true)] {
            let j = job(&p, name);
            assert_eq!(j.status, JobStatus::Ready, "{name} {:?}", j.warnings);
            assert_eq!(
                j.target_replacement,
                Some((Format::Bc6hUf16, format)),
                "{name} {:?}",
                j.warnings
            );
            assert!(
                j.warnings
                    .iter()
                    .any(|w| w.code.as_str() == "LOSS-CLAMP-HDR"),
                "{name} {:?}",
                j.warnings
            );
            outputs.push((j.output.clone(), srgb));
        }
        let summary = Engine::new()
            .unwrap()
            .run(p, &rep, &CancelToken::default())
            .unwrap();
        assert_eq!(summary.converted, 2, "{summary:?}");
        for (file, srgb) in outputs {
            let dds = engine::dds::read_dds(&fs::read(&file).unwrap()).unwrap();
            assert_eq!(dds.format.as_format(), Some((format, srgb)), "{file:?}");
            for (level, (w, h, range)) in dds.levels[..2].iter().enumerate() {
                let Decoded::Ldr(pixels) =
                    decode_level(dds.format, *w, *h, &dds.data[range.clone()]).unwrap()
                else {
                    panic!("{file:?}")
                };
                let mut expected = if srgb {
                    [137, 137, 188, 255]
                } else {
                    [64, 64, 128, 255]
                };
                for (i, pixel) in pixels.into_iter().enumerate() {
                    let x = i % *w as usize;
                    expected[0] = if x < *w as usize / 2 {
                        255
                    } else if level == 1 {
                        expected[1]
                    } else if x.is_multiple_of(2) && (i / *w as usize).is_multiple_of(2) {
                        255
                    } else {
                        0
                    };
                    assert!(
                        pixel
                            .into_iter()
                            .zip(expected)
                            .all(|(a, b)| a.abs_diff(b) <= 5),
                        "{file:?} mip {level} {pixel:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn bc5_uses_sdr_for_emissive_when_the_automatic_bc7_is_forbidden() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "pbr/dim_g.png");
    ImageBuffer::from_pixel(64, 64, image::Rgb([15000u16, 23893, 55123]))
        .save(d.join("in/textures/pbr/lamp_g.png"))
        .unwrap();
    let (p, events) = plan(request(d, CS, &["subtype=pbr_emissive"]));
    let lamp = job(&p, "lamp_g.dds");
    check(lamp, Format::Bc1, HeaderForm::Auto);
    assert_eq!(lamp.profile.color.tag, ColorTag::Srgb);
    assert_eq!(
        lamp.target_replacement,
        Some((Format::Bc6hUf16, Format::Bc1))
    );
    assert!(!matches!(
        lamp.provenance.get("format"),
        Some(engine::presets::Provenance::AnalysisFact(_))
    ));
    check(job(&p, "dim_g.dds"), Format::Bc1, HeaderForm::Auto);
    assert_eq!(replacements(&events).len(), 1);
}

#[test]
fn cube_style_fills_size_and_blur_and_only_eye_needs_a_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let path = d.join("in/textures/cubemaps/room.png");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    ImageBuffer::from_pixel(256, 192, image::Rgb([109u8, 143, 99]))
        .save(path)
        .unwrap();
    let (p, events) = plan(request(d, LIMIT, &["file:**/room.png.cubemap.style=eye"]));
    let cube = job(&p, "room.dds");
    check(cube, Format::Bc1, HeaderForm::Auto);
    assert_eq!(cube.profile.cubemap.face_size, Some(256));
    assert_eq!(cube.profile.cubemap.blur, Some(0.35));
    assert_eq!(cube.target_replacement, Some((Format::Bc7, Format::Bc1)));
    assert_eq!(replacements(&events).len(), 1);

    let (p, events) = plan(request(d, LIMIT, &["file:**/room.png.cubemap.style=room"]));
    let cube = job(&p, "room.dds");
    check(cube, Format::Bc1, HeaderForm::Auto);
    assert_eq!(cube.profile.cubemap.face_size, Some(128));
    assert_eq!(cube.target_replacement, None);
    assert!(replacements(&events).is_empty());
}

#[test]
fn shader_recheck_and_bake_use_the_resolved_normal() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "pbr/iron_n.png");
    png(d, "pbr/iron_rmaos.png");
    let (p, _) = plan(request(d, CS, &[]));
    let normal = job(&p, "iron_n.dds");
    let baked = job(&p, "iron_rmaos.dds");
    check(baked, Format::Bc1, HeaderForm::Auto);
    check(normal, Format::Bc5, HeaderForm::Auto);
    assert_eq!(normal.target_replacement, None);
    assert_eq!(
        baked.bake.as_ref().unwrap().normal_profile.format,
        normal.profile.format
    );
}

#[test]
fn filled_alpha_changes_the_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let textures = d.join("in/textures");
    fs::create_dir_all(&textures).unwrap();
    ImageBuffer::from_pixel(64, 64, image::Rgb([128u8, 128, 255]))
        .save(textures.join("x_n.png"))
        .unwrap();
    let (before, _) = plan(request(d, LIMIT, &[]));
    let j = job(&before, "x_n.dds");
    assert!(j.fill.is_none());
    check(j, Format::Bc1, HeaderForm::Auto);
    ImageBuffer::from_fn(64, 64, |x, _| image::Luma([(4 * x) as u8]))
        .save(textures.join("x_specular.png"))
        .unwrap();
    let (after, _) = plan(request(d, LIMIT, &[]));
    let j = job(&after, "x_n.dds");
    assert!(j.fill.is_some());
    check(j, Format::Bc3, HeaderForm::Auto);
    assert_eq!(j.profile.alpha.policy, AlphaPolicy::Data);
}

#[test]
fn preview_and_incremental_export_follow_the_resolved_settings() {
    use engine::events::{NullSink, Reporter};
    use engine::session::Session;
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "one.png");
    png(d, "two.png");
    let mut r = request(
        d,
        LIMIT,
        &["subtype=diffuse", "file:**/two.png.subtype=gray"],
    );
    let rep = Reporter::new(std::sync::Arc::new(NullSink), "trial");
    let cancel = CancelToken::default();
    let run = |req| {
        let p = plan(req).0;
        let s = Engine::new().unwrap().run(p, &rep, &cancel).unwrap();
        (s.converted, s.up_to_date)
    };
    let s = Session::new().unwrap();
    let p = s.plan_and_keep(r.clone(), &rep, &cancel).unwrap();
    let j = job(&p, "one.dds");
    assert_eq!(s.preview(j, 64, &cancel).unwrap().format, Format::Bc1);
    let mut vanilla = r.clone();
    vanilla.target = Some(Target::Vanilla.into());
    vanilla.overrides.push(parse_set("format=bc1").unwrap());
    let (base, _) = plan(vanilla);
    assert_eq!(
        profile_sha256(&j.profile).unwrap(),
        profile_sha256(&job(&base, "one.dds").profile).unwrap()
    );
    assert_eq!(run(r.clone()), (2, 0));
    let mut refused = r.clone();
    refused.overrides.push(parse_set("format=bc7").unwrap());
    let blocked = s.plan(refused, &rep, &cancel).unwrap();
    assert!(s.preview(job(&blocked, "one.dds"), 64, &cancel).is_err());
    fs::rename(d.join("targets/test.toml"), d.join("targets/other.toml")).unwrap();
    r.target = Some("other".parse().unwrap());
    assert_eq!(run(r.clone()), (0, 2));
    fs::write(d.join("targets/other.toml"), LIMIT.replace("bc3", "bc5")).unwrap();
    assert_eq!(run(r), (1, 1));
}

#[test]
fn fallback_is_resolved_under_the_file_too() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "stone.png");
    let mut r = request(d, LIMIT, &["file:**/stone.png.subtype=pbr_albedo"]);
    r.allow.insert(engine::codes::Code::CfgUnavailable);
    let (p, _) = plan(r);
    assert_eq!(p.jobs[0].profile.subtype, Subtype::Diffuse);
    check(&p.jobs[0], Format::Bc1, HeaderForm::Auto);
}

mod also_support;

#[test]
fn named_target_rejects_also_before_planning_or_saving() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "stone.png");
    let mut req = request(d, CS, &[]);
    req.target = None;
    req.plan_only = true;
    fs::write(
        d.join("in/sdc.toml"),
        "target='test'\n[export]\nalso=['vanilla']",
    )
    .unwrap();
    let err = Engine::new().unwrap().preflight(&req).err().unwrap();
    assert_eq!(err.exit_code(), 2);
    assert!(err.to_string().contains("Also export"));
}

#[test]
fn also_cannot_copy_around_the_target() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "stone.png");
    let request = request(d, LIMIT, &[]);
    let spec = also_support::spec(&d.join("also"), &[engine::presets::AlsoTarget::Vanilla]);
    let e = also_support::also(request, &spec).0.unwrap_err();
    assert!(e.to_string().contains("custom target"), "{e}");
    assert!(!d.join("also").exists());
}

#[test]
fn a_user_preset_yields_but_a_user_config_choice_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "stone.png");
    for preset in [true, false] {
        let mut r = request(d, LIMIT, &["subtype=diffuse"]);
        let file = d.join("trial.toml");
        if preset {
            fs::write(&file,"schema_version=1\nid='trial'\nversion='1.0.0'\nbase='vanilla-quality'\n[subtypes.diffuse]\nformat='rg8'").unwrap();
            r.preset_files.push(file);
            r.preset = Some("trial".into());
        } else {
            fs::write(&file, "[defaults]\nformat='bc7'").unwrap();
            r.user_config = Some(file);
        }
        let (p, _) = plan(r);
        let j = &p.jobs[0];
        if preset {
            check(j, Format::Bc1, HeaderForm::Auto);
            continue;
        }
        let w = j
            .warnings
            .iter()
            .find(|w| w.code.as_str() == "FMT-TARGET-FORBIDS")
            .unwrap();
        assert!(w.message.contains("user config"), "{}", w.message);
        assert!(!engine::policy::allow_lifts(j, w.code));
    }
}

#[test]
fn a_stale_session_requires_a_full_plan_and_missing_rules_stop_it() {
    use engine::events::{NullSink, Reporter};
    use engine::session::{Partial, Session};
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "stone.png");
    let req = request(d, LIMIT, &["subtype=diffuse"]);
    let rep = Reporter::new(std::sync::Arc::new(NullSink), "test");
    let cancel = CancelToken::default();
    let session = Session::new().unwrap();
    session.plan_and_keep(req.clone(), &rep, &cancel).unwrap();
    fs::remove_file(d.join("targets/test.toml")).unwrap();
    assert!(matches!(
        session.replan_sets(&req, &[], &rep, &cancel),
        Err(Partial::NeedsFull("the target file changed"))
    ));
    assert!(session.plan(req, &rep, &cancel).is_err());
}

#[test]
fn a_failed_recipe_keeps_the_targets_format_on_its_error_job() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "iron_roughness.png");
    ImageBuffer::from_pixel(64, 32, Rgba([200u8, 200, 200, 255]))
        .save(d.join("in/textures/iron_ao.png"))
        .unwrap();
    let (p, _) = plan(request(d, CS, &[]));
    let error = p
        .jobs
        .iter()
        .find(|j| matches!(j.status, JobStatus::Error { .. }))
        .unwrap();
    assert_eq!(
        error.warnings[0].code,
        engine::codes::Code::PackSizeMismatch
    );
    assert_eq!(error.profile.format, Format::Bc3);
}

fn preset_rule(d: &Path, r: &mut BatchRequest, id: &str, base: &str, fields: &str) {
    let file = d.join(format!("{id}.toml"));
    let text = format!(
        "schema_version=1
id='{id}'
version='1.0.0'
base='{base}'
[[rules]]
match={{glob='**/stone.png'}}
overrides={{{fields}}}"
    );
    fs::write(&file, text).unwrap();
    r.preset_files.push(file);
    r.preset = Some(id.into());
}

fn replacements(events: &[engine::events::EngineEvent]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::Warning(w) if w.code == engine::codes::Code::FmtTargetReplaced => {
                Some(w.message.as_str())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn unavailable_and_unresolved_jobs_make_no_replacement_notice() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "stone.png");
    let (p, events) = plan(request(d, LIMIT, &["subtype=complex_grass"]));
    assert_eq!(p.jobs[0].target_replacement, None);
    assert!(replacements(&events).is_empty());
    ImageBuffer::from_fn(64, 64, |x, _| Rgba([128u8, 128, 255, (x * 4) as u8]))
        .save(d.join("in/textures/stone.png"))
        .unwrap();
    let (p, events) = plan(request(d, LIMIT, &["subtype=diffuse"]));
    assert!(matches!(p.jobs[0].status, JobStatus::Unresolved { .. }));
    assert!(replacements(&events).is_empty());
}

#[test]
fn only_written_sets_announce_replacements() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "stone.png");
    png(d, "grey.png");
    let mut r = request(
        d,
        LIMIT,
        &[
            "file:**/stone.png.subtype=diffuse",
            "file:**/grey.png.subtype=gray",
        ],
    );
    let (p, _) = plan(r.clone());
    r.write_only = Some([job(&p, "grey.dds").set_key.clone()].into_iter().collect());
    let (_, events) = plan(r);
    let notices = replacements(&events);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("bc4"));
}

#[test]
fn preset_rules_named_like_configs_are_still_presets() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "stone.png");
    for id in ["user", "project"] {
        let mut r = request(d, LIMIT, &["subtype=diffuse"]);
        preset_rule(d, &mut r, id, "vanilla-quality", "format='rg8'");
        let (p, _) = plan(r);
        check(&p.jobs[0], Format::Bc1, HeaderForm::Auto);
    }
}

#[test]
fn nested_tag_reports_the_subtype_table() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "stone.png");
    for name in ["sdc.toml", "user config"] {
        let mut r = request(d, LIMIT, &["subtype=diffuse"]);
        let path = d.join("test.toml");
        fs::write(&path, "[subtypes.diffuse]\ncolor.tag='srgb'").unwrap();
        if name == "sdc.toml" {
            r.project_config = Some(path)
        } else {
            r.user_config = Some(path)
        }
        let (p, _) = plan(r);
        let warnings = &p.jobs[0].warnings;
        assert!(
            warnings
                .iter()
                .any(|w| w.code == engine::codes::Code::FmtTargetForbids
                    && w.message.contains(&format!("{name} [subtypes.diffuse]"))),
            "{warnings:?}"
        );
    }
}

#[test]
fn replacement_drops_obsolete_preset_settings_but_keeps_hand_picks() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "stone.png");
    let mut r = request(d, LIMIT, &["subtype=diffuse"]);
    let fields = "format='bc7',encoder={bc7_weights='alpha2',bc7_flat_tolerance='data',channel_guard={g=true},effort='max'}";
    preset_rule(d, &mut r, "project", "vanilla-quality", fields);
    let (p, _) = plan(r.clone());
    let j = &p.jobs[0];
    check(j, Format::Bc1, HeaderForm::Auto);
    assert_eq!(j.profile.encoder.bc7_weights, None);
    assert!(!j
        .warnings
        .iter()
        .any(|w| w.code == engine::codes::Code::EncWeightsIgnored));
    let (base, _) = plan(request(d, LIMIT, &["subtype=diffuse", "format=bc1"]));
    assert_eq!(
        profile_sha256(&j.profile).unwrap(),
        profile_sha256(&base.jobs[0].profile).unwrap()
    );
    let path = d.join("manual.toml");
    let config = "[[rules]]
match={glob='**/stone.png'}
overrides={encoder={bc7_weights='alpha2',channel_guard={r=true}}}";
    fs::write(&path, config).unwrap();
    r.project_config = Some(path);
    let (p, _) = plan(r);
    let j = &p.jobs[0];
    assert_eq!(j.profile.encoder.bc7_weights, Some(Bc7Weights::Alpha2));
    assert!(j.profile.encoder.channel_guard.r);
    assert!(!j.profile.encoder.channel_guard.g);
    assert!(j
        .warnings
        .iter()
        .any(|w| w.code == engine::codes::Code::EncWeightsIgnored));
}

#[test]
fn manual_source_refusals_make_no_replacement_notice() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let mut r = request(d, LIMIT, &["subtype=diffuse", "alpha.policy=remove"]);
    let image = d.join("stone.png");
    ImageBuffer::from_pixel(64, 64, image::Rgb([128u8, 128, 255]))
        .save(&image)
        .unwrap();
    let source = d.join("stone.dds");
    fs::write(&source, b"kept input").unwrap();
    r.inputs = vec![image, source];
    r.manual = Some(engine::command_wire::Manual {
        ignore_suffixes: true,
    });
    r.set_export(d.to_path_buf());
    r.accept = AcceptSuggestions::None;
    let (p, events) = plan(r);
    assert!(p.jobs.is_empty());
    assert!(
        p.failed
            .iter()
            .any(|f| f.error.contains("overwrite the source")),
        "{:?}",
        p.failed
    );
    assert!(replacements(&events).is_empty());
}

#[test]
fn uncompressed_replacement_drops_preset_search_and_perceptual_only() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "stone.png");
    let mut r = request(d, CS, &["subtype=hair_normal_flow"]);
    let fields = "format='bc7',encoder={bc1_search='fast',bc45_search_radius='max',bc1_alpha=true,perceptual=true,rdo='light'}";
    preset_rule(d, &mut r, "trial", "cs-quality", fields);
    let (p, _) = plan(r.clone());
    let j = &p.jobs[0];
    check(j, Format::Rgba8, HeaderForm::Auto);
    let e = &j.profile.encoder;
    assert!(!e.perceptual && !e.bc1_alpha);
    assert_eq!(e.rdo, RdoLevel::Off);
    assert_eq!(e.bc1_search, Bc1Search::Default);
    assert_eq!(e.bc45_search_radius, SearchRadius::Default);
    r.overrides
        .push(parse_set("encoder.perceptual=true").unwrap());
    assert!(plan(r.clone()).0.jobs[0].profile.encoder.perceptual);
    let mut r = request(d, LIMIT, &["subtype=diffuse"]);
    preset_rule(d, &mut r, "trial", "vanilla-quality", fields);
    let (p, _) = plan(r);
    let e = &p.jobs[0].profile.encoder;
    assert!(e.perceptual && e.bc1_alpha);
    assert_eq!(e.rdo, RdoLevel::Light);
    assert_eq!(e.bc1_search, Bc1Search::Fast);
    assert_eq!(e.bc45_search_radius, SearchRadius::Default);
}
