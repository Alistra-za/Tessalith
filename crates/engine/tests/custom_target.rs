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
dx10_header = false
[formats]
allow = ["bc1", "bc3", "rgba8", "rgb8", "r8"]
[formats.replace]
bc7 = { opaque = "bc1", alpha = "bc3" }
bc5 = "bc1"
bc4 = "r8"
"#;

fn request(d: &Path, rules: &str, sets: &[&str]) -> BatchRequest {
    fs::create_dir_all(d.join("targets")).unwrap();
    fs::write(d.join("targets/test.toml"), rules).unwrap();
    let mut r = BatchRequest::new(vec![d.join("in")], d.join("out"), Target::Vanilla);
    r.target_id = Some("test".parse().unwrap());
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

#[test]
fn checked_and_planned_requests_keep_the_file_name_across_case_changes() {
    use engine::events::{NullSink, Reporter};
    use engine::session::Session;
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "stone.png");
    let mut req = request(d, LIMIT, &["subtype=diffuse"]);
    req.target_id = Some("TeST".parse().unwrap());
    let session = Session::new().unwrap();
    let checked = session.engine().check(req.clone()).unwrap();
    let installed = |r: &BatchRequest| assert_eq!(r.target_id.as_ref().unwrap().as_str(), "test");
    installed(checked.request());
    let rep = Reporter::new(std::sync::Arc::new(NullSink), "test");
    let cancel = CancelToken::default();
    let plan = session.plan_and_keep(req.clone(), &rep, &cancel).unwrap();
    installed(&plan.request);
    assert_eq!(plan.request.sig_without_files(), req.sig_without_files());
    req.target_id = Some("TEST".parse().unwrap());
    let partial = session.replan_sets(&req, &[], &rep, &cancel).unwrap();
    installed(&partial.plan.request);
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
fn final_alpha_selects_a_swap_and_only_one_notice_per_pair() {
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
    let rules = LIMIT.replace("opaque = \"bc1\"", "opaque = \"bc3\"");
    let (p, _) = plan(request(
        d,
        &rules,
        &["subtype=diffuse", "alpha.policy=remove"],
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
    let rules = LIMIT
        .replace("\"r8\"]", "\"r8\", \"bc4\", \"bc5\"]")
        .replace("bc5 = \"bc1\"\nbc4 = \"r8\"", "");
    for (st, f, fmt) in [
        ("gray", "bc4", Format::Bc4),
        ("gray", "r8", Format::R8),
        ("normal", "bc5", Format::Bc5),
    ] {
        let mut r = request(
            d,
            &rules,
            &[
                &format!("subtype={st}"),
                &format!("format={f}"),
                "alpha.policy=remove",
            ],
        );
        r.allow.insert(engine::codes::Code::FmtBc5Normal);
        let (p, _) = plan(r);
        check(&p.jobs[0], fmt, HeaderForm::Legacy);
    }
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
    fs::write(
        d.join("targets/test.toml"),
        LIMIT.replace("opaque = \"bc1\"", "opaque = \"rgba8\""),
    )
    .unwrap();
    let after = hashes(r);
    assert_ne!(before[0], after[0]);
    assert_eq!(before[1], after[1]);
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
dx10_header=true
[formats]
allow=["bc1","bc3","bc4","bc6h_uf16","bc7","rgba8"]
[formats.replace]
bc5="bc1"
"#;

#[test]
fn shader_recheck_skips_forbidden_auto_bc5_and_bake_uses_the_resolved_normal() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "pbr/iron_n.png");
    png(d, "pbr/iron_rmaos.png");
    let rules = CS;
    for (rules, f) in [
        (rules.to_owned(), Format::Bc7),
        (
            rules.replace("\"bc7\",", "") + "bc7=\"rgba8\"\n",
            Format::Rgba8,
        ),
    ] {
        let (p, _) = plan(request(d, &rules, &[]));
        check(job(&p, "iron_n.dds"), f, HeaderForm::Auto);
        let baked = job(&p, "iron_rmaos.dds");
        check(baked, f, HeaderForm::Auto);
        assert_eq!(baked.bake.as_ref().unwrap().normal_profile.format, f);
    }
}

#[test]
fn filled_alpha_changes_the_selected_arm() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "x.png");
    png(d, "x_opacity.png");
    let (p, _) = plan(request(
        d,
        LIMIT,
        &[
            "file:**/x.png.subtype=diffuse",
            "file:**/x.png.alpha.policy=blend",
        ],
    ));
    let j = job(&p, "x.dds");
    assert!(j.fill.is_some());
    check(j, Format::Bc3, HeaderForm::Auto);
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
        &["subtype=diffuse", "file:**/two.png.alpha.policy=data"],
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
    vanilla.target_id = None;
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
    r.target_id = Some("other".parse().unwrap());
    assert_eq!(run(r.clone()), (0, 2));
    fs::write(
        d.join("targets/other.toml"),
        LIMIT.replace("opaque = \"bc1\"", "opaque = \"rgba8\""),
    )
    .unwrap();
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
fn a_user_presets_unmapped_format_and_a_user_config_choice_both_block() {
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
        let w = j
            .warnings
            .iter()
            .find(|w| w.code.as_str() == "FMT-TARGET-FORBIDS")
            .unwrap();
        assert!(
            w.message
                .contains(if preset { "trial" } else { "user config" }),
            "{}",
            w.message
        );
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
fn bc3_storage_cannot_hide_either_forbidden_format() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "stone.png");
    for rules in [
        LIMIT
            .replace("\"bc3\", ", "")
            .replace("alpha = \"bc3\"", "alpha = \"rgba8\"")
            .replace("bc5 =", "bc3 = \"rgba8\"\nbc5 ="),
        LIMIT
            .replacen("\"bc1\", ", "", 1)
            .replace("\"bc1\"", "\"rgba8\"")
            + "bc1 = \"rgba8\"\n",
    ] {
        let mut r = request(
            d,
            &rules,
            &["subtype=diffuse", "format=bc3", "alpha.policy=remove"],
        );
        r.allow.insert(engine::codes::Code::FmtTargetForbids);
        let (p, _) = plan(r);
        let j = &p.jobs[0];
        assert_eq!(j.profile.format, Format::Bc1);
        assert!(j
            .warnings
            .iter()
            .any(|w| w.code == engine::codes::Code::FmtTargetForbids));
        assert_ne!(j.status, JobStatus::Ready);
    }
}

#[test]
fn a_failed_recipe_keeps_the_targets_format_on_its_error_job() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    png(d, "iron_roughness.png");
    ImageBuffer::from_pixel(64, 32, Rgba([200u8, 200, 200, 255]))
        .save(d.join("in/textures/iron_ao.png"))
        .unwrap();
    let rules = CS.replace("\"bc7\",", "") + "bc7=\"rgba8\"\n";
    let (p, _) = plan(request(d, &rules, &[]));
    let error = p
        .jobs
        .iter()
        .find(|j| matches!(j.status, JobStatus::Error { .. }))
        .unwrap();
    assert_eq!(
        error.warnings[0].code,
        engine::codes::Code::PackSizeMismatch
    );
    assert_eq!(error.profile.format, Format::Rgba8);
}
