//! Track A Task 4 (DECISIONS Note CN): with `BatchRequest::derive`, the vanilla plan replaces each PBR set's jobs
//! with derived jobs. `cs_then` plans `cs`, builds the `DeriveSet`s from that plan with `also::derive_sets` (Task 7)
//! and plans `vanilla` with `derive`.
use engine::analyse::analyse;
use engine::api::*;
use engine::codes::{Code, Severity};
use engine::config::*;
use engine::dds::read_dds;
use engine::decode::{decode_level, Decoded};
use engine::derive::plan::{finish_derived, DeriveCandidate};
use engine::derive::recipe::LegacyParams;
use engine::derive::{
    vanilla_game_path, vanilla_rel, DeriveJob, DeriveKind, DeriveMode, DeriveRequest, DeriveSet,
    DeriveSource,
};
use engine::discover::{InputFile, InputKind};
use engine::events::*;
use engine::group::TextureSet;
use engine::overrides::{parse_set, NO_FILE_SCOPES};
use engine::pack::{ChannelSource, RecipeKind};
use engine::policy::*;
use engine::presets::default_preset_for;
use engine::session::AnalysisCache;
use engine::shader::{MemberMap, Shader, ShaderOrigin};
use image::{ImageBuffer, Rgba};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn png(path: &Path, w: u32, h: u32, px: [u8; 4]) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    ImageBuffer::from_pixel(w, h, Rgba(px)).save(path).unwrap();
    path.to_path_buf()
}

fn fake_dds(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"DDS not a real texture").unwrap();
}

/// `<dir>/<rel>/steel{,_n,_rmaos}.png` (16², opaque), plus `_p` when `p`. `rmaos` = R rough, G metal, B AO.
fn steel(dir: &Path, rel: &str, rmaos: Option<[u8; 4]>, p: bool) {
    let d = dir.join(rel);
    png(&d.join("steel.png"), 16, 16, [200, 200, 200, 255]);
    png(&d.join("steel_n.png"), 16, 16, [128, 128, 255, 255]);
    if let Some(px) = rmaos {
        png(&d.join("steel_rmaos.png"), 16, 16, px);
    }
    if p {
        png(&d.join("steel_p.png"), 16, 16, [100, 100, 100, 255]);
    }
}

fn request(inputs: &Path, out: &Path, target: Target) -> BatchRequest {
    let mut r = BatchRequest::new(vec![inputs.to_path_buf()], out.to_path_buf(), target);
    r.recursive = true;
    r.accept = AcceptSuggestions::High;
    r
}

mod also_support;
#[path = "common/plan_events.rs"]
mod plan_events;
use plan_events::plan_events as plan;

fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// The `DeriveSet`s of a `cs` plan by the slot rule (Task 4 Step 3), as the Also export builds them.
fn derive_sets(cs: &Plan) -> Vec<DeriveSet> {
    engine::also::derive_sets(cs, &BTreeSet::new()).0
}

/// Plans `cs` on `inputs`, then `vanilla` with a derive request built from it; `tweak` edits both.
fn cs_then(
    mode: DeriveMode,
    inputs: &Path,
    out: &Path,
    tweak: impl Fn(&mut BatchRequest, Option<&mut DeriveRequest>),
) -> (Plan, Vec<EngineEvent>) {
    let mut r = request(inputs, &out.join("pbr"), Target::Cs);
    tweak(&mut r, None);
    let (cs, _) = plan(r);
    let mut d = DeriveRequest {
        mode,
        params: LegacyParams::default(),
        sets: derive_sets(&cs),
        drop: vec![],
        left_out: Default::default(),
        scanned: false,
    };
    let mut r = request(inputs, &out.join("vanilla"), Target::Vanilla);
    tweak(&mut r, Some(&mut d));
    r.derive = Some(d);
    plan(r)
}

fn no_tweak(_: &mut BatchRequest, _: Option<&mut DeriveRequest>) {}

/// The job writing `<output root>/<tail>`.
fn out_job<'a>(p: &'a Plan, tail: &str) -> Option<&'a ResolvedJob> {
    let want = slash(&p.request.output_root.join(tail));
    p.jobs.iter().find(|j| slash(&j.output) == want)
}

fn has(j: &ResolvedJob, c: Code) -> bool {
    j.warnings.iter().any(|w| w.code == c)
}

fn event_codes(ev: &[EngineEvent]) -> Vec<Code> {
    let mut out = vec![];
    for e in ev {
        match &e.kind {
            EventKind::Warning(w) => out.push(w.code),
            EventKind::SetResolved { warnings, .. } => out.extend(warnings.iter().map(|w| w.code)),
            _ => {}
        }
    }
    out
}

#[test]
fn vanilla_paths_fold_the_pbr_folder_below_textures() {
    let gp = "textures/pbr/arm/steel.png";
    assert_eq!(
        vanilla_rel(Path::new("textures/PBR/arm/steel.png"), gp),
        PathBuf::from("textures/arm/steel.png")
    );
    assert_eq!(
        vanilla_rel(Path::new("pbr/arm/steel.png"), gp),
        PathBuf::from("arm/steel.png")
    );
    // Only the folder below its own `textures/`, whatever lies as deep as the source's.
    assert_eq!(
        vanilla_rel(Path::new("textures/pbr/kit/pbr/arm/iron.dds"), gp),
        PathBuf::from("textures/kit/pbr/arm/iron.dds")
    );
    // Not directly below `textures/`, or no `textures/`: nothing folds.
    for (rel, gp) in [
        ("textures/arm/pbr/steel.png", "textures/arm/pbr/steel.png"),
        ("pbr/steel.png", "pbr/steel.png"),
        ("textures/pbr.png", "textures/pbr.png"),
        ("textures/kit/pbr/arm/iron.dds", gp),
    ] {
        assert_eq!(vanilla_rel(Path::new(rel), gp), PathBuf::from(rel));
    }
    assert_eq!(
        vanilla_game_path("textures/pbr/arm/steel"),
        "textures/arm/steel"
    );
    assert_eq!(
        vanilla_game_path("textures/arm/pbr/steel"),
        "textures/arm/pbr/steel"
    );
}

#[test]
fn a_pbr_set_becomes_diffuse_and_n_under_vanilla_and_its_pbr_jobs_are_gone() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    steel(&inputs, "textures/pbr/arm", Some([128, 0, 255, 255]), true);
    let (p, ev) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), no_tweak);
    let diffuse = out_job(&p, "textures/arm/steel.dds").expect("the derived diffuse");
    let dj = diffuse.derive.as_ref().unwrap();
    assert_eq!(dj.kind, DeriveKind::VanillaDiffuse);
    assert_eq!(diffuse.profile.subtype, Subtype::Diffuse);
    assert_eq!(
        diffuse.provenance["subtype"].to_string(),
        "recipe:vanilla_diffuse"
    );
    assert!(matches!(diffuse.status, JobStatus::Ready), "{diffuse:#?}");
    let n = out_job(&p, "textures/arm/steel_n.dds").expect("the derived _n");
    assert_eq!(n.derive.as_ref().unwrap().kind, DeriveKind::LegacyN);
    assert_eq!(n.profile.subtype, Subtype::Normal);
    // No PBR output and no fallback job of a member is left.
    assert_eq!(p.jobs.len(), 2, "{:#?}", p.jobs);
    for j in &p.jobs {
        assert!(j.derive.is_some());
        assert!(!slash(&j.output).contains("/pbr/"), "{}", slash(&j.output));
        assert!(j.provenance.contains_key("target"));
        let pick = j.shader.as_ref().unwrap();
        assert_eq!(
            (pick.shader.builtin().unwrap(), &pick.provenance),
            (Shader::Default, &ShaderOrigin::Derived)
        );
        assert!(
            j.game_path.starts_with("textures/arm/steel"),
            "{}",
            j.game_path
        );
    }
    let codes = event_codes(&ev);
    assert!(!codes.contains(&Code::ShaderUnavailable), "{codes:?}");
    assert!(!codes.contains(&Code::ShaderMissingMap), "{codes:?}");
    assert!(!codes.contains(&Code::InDuplicate), "{codes:?}");
}

#[test]
fn a_project_opened_at_textures_folds_pbr_too() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("MyMod/textures");
    steel(&inputs, "pbr/arm", Some([128, 255, 255, 255]), false);
    let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), |r, d| {
        r.mesh_shaders = BTreeMap::from([("textures/arm/steel".to_string(), vec![Shader::Envmap])]);
        if let Some(d) = d {
            d.scanned = true;
        }
    });
    assert!(out_job(&p, "arm/steel.dds").is_some(), "{:#?}", p.jobs);
    assert!(out_job(&p, "arm/steel_n.dds").is_some());
    // The vote was read at textures/arm/steel, not textures/pbr/arm/steel.
    let m = out_job(&p, "arm/steel_m.dds").expect("the env _m");
    assert_eq!(m.derive.as_ref().unwrap().kind, DeriveKind::EnvM);
}

#[test]
fn env_m_needs_an_envmap_vote_and_metal() {
    let run = |votes: Option<Vec<Shader>>, metal: bool| {
        let d = tempfile::tempdir().unwrap();
        let inputs = d.path().join("in");
        steel(
            &inputs,
            "textures/pbr/arm",
            metal.then_some([128, 255, 255, 255]),
            false,
        );
        let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), |r, d| {
            if let Some(v) = &votes {
                r.mesh_shaders = BTreeMap::from([("textures/arm/steel".to_string(), v.clone())]);
            }
            if let Some(d) = d {
                d.scanned = votes.is_some();
            }
        });
        (d, p)
    };
    let (_d, p) = run(Some(vec![Shader::Envmap]), true);
    let m = out_job(&p, "textures/arm/steel_m.dds").expect("the env _m");
    assert_eq!(m.derive.as_ref().unwrap().kind, DeriveKind::EnvM);
    assert_eq!(m.profile.subtype, Subtype::Envmask);
    assert_eq!(m.shader.as_ref().unwrap().shader, Shader::Envmap);

    let (_d, p) = run(Some(vec![Shader::Default]), true);
    assert!(out_job(&p, "textures/arm/steel_m.dds").is_none());
    let diffuse = out_job(&p, "textures/arm/steel.dds").unwrap();
    assert!(diffuse.warnings.is_empty(), "{:?}", diffuse.warnings);
    assert_eq!(diffuse.shader.as_ref().unwrap().shader, Shader::Default);

    // No scan: no env _m, and no note either.
    let (_d, p) = run(None, true);
    assert!(out_job(&p, "textures/arm/steel_m.dds").is_none());
    let diffuse = out_job(&p, "textures/arm/steel.dds").unwrap();
    assert!(diffuse.warnings.is_empty(), "{:?}", diffuse.warnings);

    // No metal and no scan: still no env _m and no note.
    let (_d, p) = run(None, false);
    assert!(out_job(&p, "textures/arm/steel_m.dds").is_none());
    let diffuse = out_job(&p, "textures/arm/steel.dds").unwrap();
    assert!(diffuse.warnings.is_empty(), "{:?}", diffuse.warnings);
}

#[test]
fn cm_mode_writes_only_the_m_unless_keep_metal_brightness() {
    let run = |metal: bool, keep: bool, strength: f64| {
        let d = tempfile::tempdir().unwrap();
        let inputs = d.path().join("in");
        steel(
            &inputs,
            "textures/pbr/arm",
            metal.then_some([128, 255, 255, 255]),
            false,
        );
        let (p, _) = cs_then(DeriveMode::Cm, &inputs, d.path(), |_, d| {
            if let Some(d) = d {
                d.params.keep_metal_brightness = keep;
                d.params.keep_metal_strength = strength;
            }
        });
        let kinds: Vec<DeriveKind> = p
            .jobs
            .iter()
            .map(|j| j.derive.as_ref().unwrap().kind)
            .collect();
        (d, p, kinds)
    };
    let (_d, p, kinds) = run(true, false, 1.0);
    assert_eq!(kinds, [DeriveKind::CmM]);
    let m = out_job(&p, "textures/arm/steel_m.dds").unwrap();
    assert_eq!(m.profile.subtype, Subtype::ComplexMaterial);
    assert_eq!(m.shader.as_ref().unwrap().shader, Shader::ComplexMaterial);
    let (_d, p, kinds) = run(true, true, 1.0);
    assert_eq!(kinds, [DeriveKind::CmM, DeriveKind::CmDiffuse]);
    assert!(out_job(&p, "textures/arm/steel.dds").is_some());
    // TA8: the metal slot is a default (no _rmaos), or the strength is 0.
    assert_eq!(run(false, true, 1.0).2, [DeriveKind::CmM]);
    assert_eq!(run(true, true, 0.0).2, [DeriveKind::CmM]);
}

#[test]
fn a_dds_only_pbr_set_is_skipped_with_derive_dds_source() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    for f in ["steel.dds", "steel_n.dds", "steel_rmaos.dds"] {
        fake_dds(&inputs.join("textures/pbr/arm").join(f));
    }
    png(
        &inputs.join("textures/misc/cup.png"),
        16,
        16,
        [90, 90, 90, 255],
    );
    let (cs, _) = plan(request(&inputs, &d.path().join("pbr"), Target::Cs));
    let mut sets = derive_sets(&cs);
    assert_eq!(sets.len(), 1, "the DDS set is a PBR set");
    assert_eq!(sets[0].dds.len(), 3);
    let mut r = request(&inputs, &d.path().join("vanilla"), Target::Vanilla);
    r.derive = Some(DeriveRequest {
        mode: DeriveMode::Vanilla,
        params: LegacyParams::default(),
        sets: std::mem::take(&mut sets),
        drop: vec![],
        left_out: Default::default(),
        scanned: false,
    });
    let (p, _) = plan(r);
    let skip = p
        .skipped
        .iter()
        .find(|s| s.code == Some(Code::DeriveDdsSource))
        .expect("DERIVE-DDS-SOURCE");
    assert!(slash(&skip.path).contains("/pbr/arm/steel"), "{skip:?}");
    assert_eq!(skip.kind(), SkipKind::DdsInput);
    assert!(p.jobs.iter().all(|j| j.derive.is_none()));
    assert!(out_job(&p, "textures/misc/cup.dds").is_some());
    assert!(!p
        .shaders
        .values()
        .any(|s| s.provenance == ShaderOrigin::Derived));
}

#[test]
fn a_set_without_rmaos_uses_the_slot_defaults() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    // Albedo and `_n` only: the `textures/pbr/` path keeps the set PBR.
    steel(&inputs, "textures/pbr/arm", None, false);
    let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), no_tweak);
    let diffuse = out_job(&p, "textures/arm/steel.dds").expect("diffuse");
    let dj = diffuse.derive.as_ref().unwrap();
    assert_eq!(dj.metal, ChannelSource::Default { value: 0.0 });
    assert_eq!(dj.ao, ChannelSource::Default { value: 1.0 });
    assert_eq!(dj.sources.len(), 1);
    let n = out_job(&p, "textures/arm/steel_n.dds").expect("_n");
    let r = diffuse.profile.packing.roughness_default as f32;
    assert_eq!(
        n.derive.as_ref().unwrap().rough,
        ChannelSource::Default { value: r }
    );
    // The images: diffuse = 0.9 · albedo; `_n` alpha = 0.66 · (1 − r_default).
    let a = engine::derive::assemble::assemble_derived(dj).unwrap();
    assert!((a.image.px[0][0] - 0.9 * 200.0 / 255.0).abs() < 1e-5);
    let a = engine::derive::assemble::assemble_derived(n.derive.as_ref().unwrap()).unwrap();
    assert!((a.image.px[0][3] - 0.66 * (1.0 - r)).abs() < 1e-5);
}

/// Note FM30: a smaller scalar map is enlarged to the colour map's size; each derived job of the set says so, and
/// the assembled image has the larger size.
#[test]
fn sources_of_different_sizes_are_resized() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    let dir = inputs.join("textures/pbr/arm");
    png(&dir.join("big.png"), 64, 64, [200, 200, 200, 255]);
    png(&dir.join("big_n.png"), 64, 64, [128, 128, 255, 255]);
    png(&dir.join("big_rmaos.png"), 32, 32, [128, 0, 255, 255]);
    let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), no_tweak);
    for out in ["textures/arm/big.dds", "textures/arm/big_n.dds"] {
        let j = out_job(&p, out).expect(out);
        assert_eq!(j.status, JobStatus::Ready, "{out}: {:?}", j.warnings);
        let w = j
            .warnings
            .iter()
            .find(|w| w.code == Code::PackSourceResized)
            .unwrap_or_else(|| panic!("{out}: {:?}", j.warnings));
        assert!(
            w.message.contains("big_rmaos.png 32x32") && w.message.ends_with("resized to 64x64"),
            "{}",
            w.message
        );
        let a = engine::derive::assemble::assemble_derived(j.derive.as_ref().unwrap()).unwrap();
        assert_eq!((a.image.width, a.image.height), (64, 64));
    }
}

#[test]
fn sources_of_different_aspect_ratios_fail_only_that_set() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    let dir = inputs.join("textures/pbr/arm");
    png(&dir.join("big.png"), 64, 64, [200, 200, 200, 255]);
    png(&dir.join("big_n.png"), 64, 64, [128, 128, 255, 255]);
    png(&dir.join("big_rmaos.png"), 32, 16, [128, 0, 255, 255]);
    steel(&inputs, "textures/pbr/arm", Some([128, 0, 255, 255]), false);
    let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), no_tweak);
    let big = out_job(&p, "textures/arm/big.dds").expect("an error job");
    assert_eq!(
        big.status,
        JobStatus::Error {
            codes: vec![Code::PackSizeMismatch]
        }
    );
    let w = big
        .warnings
        .iter()
        .find(|w| w.code == Code::PackSizeMismatch)
        .unwrap();
    let named: Vec<String> = w.data["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["path"].as_str().unwrap().to_string())
        .collect();
    assert!(named.iter().any(|p| p.ends_with("big.png")), "{named:?}");
    assert!(
        named.iter().any(|p| p.ends_with("big_rmaos.png")),
        "{named:?}"
    );
    assert!(big.provenance.contains_key("target"));
    assert!(matches!(
        out_job(&p, "textures/arm/steel.dds").unwrap().status,
        JobStatus::Ready
    ));
}

#[test]
fn a_derived_output_on_another_jobs_path_is_a_derive_path_conflict() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    let dir = inputs.join("textures/pbr");
    png(&dir.join("a.png"), 16, 16, [200, 200, 200, 255]);
    png(&dir.join("a_n.png"), 16, 16, [128, 128, 255, 255]);
    png(&dir.join("a_rmaos.png"), 16, 16, [128, 0, 255, 255]);
    let plain = png(&inputs.join("textures/a.png"), 16, 16, [50, 60, 70, 255]);
    let (p, ev) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), no_tweak);
    let on_path: Vec<&ResolvedJob> = p
        .jobs
        .iter()
        .filter(|j| slash(&j.output).ends_with("/textures/a.dds"))
        .collect();
    assert_eq!(on_path.len(), 1, "{on_path:#?}");
    let kept = on_path[0];
    assert_eq!(kept.input, plain);
    assert!(matches!(kept.status, JobStatus::Ready));
    // TA12 (final review): the refused job is keyed by its member's own output, apart from the plain job.
    let refused = out_job(&p, "textures/pbr/a.dds").expect("the refused job, keyed apart");
    assert_eq!(
        refused.status,
        JobStatus::Error {
            codes: vec![Code::DerivePathConflict]
        }
    );
    assert!(out_job(&p, "textures/a_n.dds").unwrap().derive.is_some());
    assert!(!event_codes(&ev).contains(&Code::InDuplicate));
    assert!(p.skipped.iter().all(|s| s.code != Some(Code::InDuplicate)));
}

#[test]
fn a_skipped_set_leaves_no_fallback_job() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    steel(&inputs, "textures/pbr/arm", Some([128, 0, 255, 255]), true);
    let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), |_, d| {
        if let Some(d) = d {
            let s = d.sets.remove(0);
            d.drop = s.members;
        }
    });
    assert!(
        p.jobs.iter().all(|j| !slash(&j.input).contains("/steel")),
        "{:#?}",
        p.jobs
    );
}

#[test]
fn a_member_with_no_recipe_role_is_reported_not_written() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    steel(&inputs, "textures/pbr/arm", Some([128, 0, 255, 255]), false);
    let dir = inputs.join("textures/pbr/arm");
    png(&dir.join("steel_g.png"), 16, 16, [255, 0, 0, 255]);
    let (cs, _) = plan(request(&inputs, &d.path().join("pbr"), Target::Cs));
    let sets = derive_sets(&cs);
    let mut r = request(&inputs, &d.path().join("vanilla"), Target::Vanilla);
    r.derive = Some(DeriveRequest {
        mode: DeriveMode::Vanilla,
        params: LegacyParams::default(),
        sets,
        drop: vec![],
        left_out: Default::default(),
        scanned: false,
    });
    let (p, _) = plan(r);
    let diffuse = out_job(&p, "textures/arm/steel.dds").unwrap();
    let notes: Vec<(&str, &str)> = diffuse
        .warnings
        .iter()
        .filter(|w| w.code == Code::DeriveNotConverted)
        .map(|w| {
            (
                w.data["member"].as_str().unwrap(),
                w.data["reason"].as_str().unwrap(),
            )
        })
        .collect();
    assert!(
        notes.iter().any(|(m, r)| m.ends_with("steel_g.png")
            && *r == "no vanilla or complex-material map uses it"),
        "{notes:?}"
    );
    assert!(p.jobs.iter().all(|j| !slash(&j.output).contains("steel_g")));
}

#[test]
fn nif_suggestion_rides_on_the_set_with_glossiness_from_mean_roughness() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    steel(
        &inputs,
        "textures/pbr/arm",
        Some([128, 255, 255, 255]),
        false,
    );
    let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), no_tweak);
    let n = out_job(&p, "textures/arm/steel_n.dds").unwrap();
    let w = n
        .warnings
        .iter()
        .find(|w| w.code == Code::DeriveNifSuggest)
        .expect("DERIVE-NIF-SUGGEST on the _n");
    assert_eq!(w.severity, Severity::Info);
    let g = w.data["glossiness"].as_f64().unwrap();
    assert!((g - 29.5).abs() < 0.1, "{g}");
    assert_eq!(w.data["specular_strength"].as_f64(), Some(1.0));
    assert_eq!(w.data["env_map"].as_bool(), Some(true));
    // Once per set.
    let all: usize = p
        .jobs
        .iter()
        .map(|j| {
            j.warnings
                .iter()
                .filter(|w| w.code == Code::DeriveNifSuggest)
                .count()
        })
        .sum();
    assert_eq!(all, 1);
}

#[test]
fn without_derive_the_vanilla_plan_is_unchanged() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    steel(&inputs, "textures/pbr/arm", Some([128, 0, 255, 255]), true);
    let r = || request(&inputs, &d.path().join("vanilla"), Target::Vanilla);
    let (p, ev) = plan(r());
    // The members' own fallback jobs, under the PBR path; no derived job, origin or code (C6).
    assert!(
        out_job(&p, "textures/pbr/arm/steel.dds").is_some(),
        "{:#?}",
        p.jobs
    );
    assert!(p.jobs.iter().all(|j| j.derive.is_none()));
    assert!(!p
        .shaders
        .values()
        .any(|s| s.provenance == ShaderOrigin::Derived));
    assert!(!event_codes(&ev)
        .iter()
        .any(|c| c.as_str().starts_with("DERIVE-")));
    // A derive request with no set changes nothing either.
    let mut empty = r();
    empty.derive = Some(DeriveRequest {
        mode: DeriveMode::Vanilla,
        params: LegacyParams::default(),
        sets: vec![],
        drop: vec![],
        left_out: Default::default(),
        scanned: false,
    });
    let (q, _) = plan(empty);
    assert_eq!(
        serde_json::to_string(&p.jobs).unwrap(),
        serde_json::to_string(&q.jobs).unwrap()
    );
}

/// P25: a derived job has no cached analysis; the albedo's own stays the albedo's.
#[test]
fn a_derived_job_has_no_cached_analysis() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    steel(&inputs, "textures/pbr/arm", Some([128, 0, 255, 255]), false);
    let (cs, _) = plan(request(&inputs, &d.path().join("pbr"), Target::Cs));
    let mut r = request(&inputs, &d.path().join("vanilla"), Target::Vanilla);
    r.derive = Some(DeriveRequest {
        mode: DeriveMode::Vanilla,
        params: LegacyParams::default(),
        sets: derive_sets(&cs),
        drop: vec![],
        left_out: Default::default(),
        scanned: false,
    });
    let c = AnalysisCache::default();
    let p = Engine::new()
        .unwrap()
        .plan_cached(
            r,
            &Reporter::new(Arc::new(NullSink), "t"),
            &CancelToken::default(),
            &c,
        )
        .unwrap();
    let diffuse = out_job(&p, "textures/arm/steel.dds").unwrap();
    assert!(c.analysis(diffuse).is_none());
    let mut plain = diffuse.clone();
    plain.derive = None;
    let a = c.analysis(&plain).expect("the albedo's own analysis");
    assert_eq!((a.width, a.height), (16, 16));
}

/// The derived jobs' inputs get a terminal event naming the derived output, as packed sources do.
#[test]
fn a_run_reports_each_derive_source_as_consumed() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    steel(&inputs, "textures/pbr/arm", Some([128, 0, 255, 255]), false);
    let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), no_tweak);
    let sink = Arc::new(VecSink::default());
    let s = Engine::new()
        .unwrap()
        .run(
            p,
            &Reporter::new(sink.clone(), "t"),
            &CancelToken::default(),
        )
        .unwrap();
    assert_eq!(s.converted, 2);
    let consumed: BTreeSet<(String, String)> = sink
        .take()
        .into_iter()
        .filter(|e| {
            matches!(
                e.kind,
                EventKind::FileSkipped {
                    kind: SkipKind::PackedSource,
                    ..
                }
            )
        })
        .map(|e| {
            let name = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
            (
                name(Path::new(e.path.as_deref().unwrap())),
                e.job.clone().unwrap_or_default(),
            )
        })
        .collect();
    let names: BTreeSet<&str> = consumed.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        BTreeSet::from(["steel.png", "steel_n.png", "steel_rmaos.png"])
    );
}

/// CN14: a derived grass stack is never planned with `remove`, which would drop the `_n` spec alpha in its bottom
/// half, even on an opaque albedo with an explicit `alpha.policy = remove`. (Task 5 plans grass sets; this drives
/// `finish_derived`, the step every derived job resolves through, directly.)
#[test]
fn a_grass_stack_on_an_opaque_albedo_keeps_its_spec_alpha() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in/textures/landscape/grass");
    let albedo = png(&dir.join("g.png"), 16, 16, [90, 140, 60, 255]);
    let normal = png(&dir.join("g_n.png"), 16, 16, [128, 128, 255, 255]);
    let src = |p: &Path, role: &str| DeriveSource {
        path: p.to_path_buf(),
        role: role.into(),
        stamp: SourceStamp::of(p),
    };
    let job = DeriveJob {
        kind: DeriveKind::GrassStack,
        landscape: false,
        albedo: Some(albedo.clone()),
        normal: Some(normal.clone()),
        // rough 0.5, metal 1, AO 1: 0.66 · 0.5 · 2 = 0.66 → 168.
        rough: ChannelSource::Default { value: 0.5 },
        metal: ChannelSource::Default { value: 1.0 },
        ao: ChannelSource::Default { value: 1.0 },
        height: None,
        curves: None,
        cavity: None,
        gray: GraySource::R,
        params: LegacyParams::default(),
        sources: vec![src(&albedo, "albedo"), src(&normal, "normal")],
    };
    let out = d.path().join("out");
    let input = InputFile {
        path: albedo.clone(),
        rel: PathBuf::from("textures/landscape/grass/g.png"),
        game_path: "textures/landscape/grass/g.png".into(),
        output: out.join("textures/landscape/grass/g.dds"),
        kind: InputKind::Image,
        real_rel: None,
    };
    let c = DeriveCandidate {
        set_key: "k".into(),
        input,
        inherits: None,
        job: job.clone(),
        notes: vec![],
        resized: None,
        nif: None,
    };
    let set = TextureSet {
        key: "k".into(),
        members: vec![0],
        suffixes: BTreeSet::new(),
        shared_skin: false,
        shares: vec![],
    };
    let asm = engine::derive::assemble::assemble_derived(&job).unwrap();
    let analysis = analyse(&asm.image, &asm.info);
    let reg = engine::presets::PresetRegistry::builtin().unwrap();
    let allow = BTreeSet::new();
    let resolve = |overrides: &[engine::overrides::SetOverride]| {
        let ctx = ResolveCtx {
            rules: None,
            target: Target::Vanilla,
            registry: &reg,
            preset: default_preset_for(Target::Vanilla),
            user_config: None,
            project_config: None,
            overrides,
            accept: AcceptSuggestions::High,
            allow: &allow,
            files: &NO_FILE_SCOPES,
            shaders: &NO_SHADERS,
            mesh_alpha: &NO_MESH_ALPHA,
            edge_evidence: &NO_EDGE_EVIDENCE,
            export: std::path::Path::new(""),
        };
        finish_derived(&ctx, &c, &set, &analysis, &asm.info, 0.5)
    };
    let explicit = resolve(&[parse_set("alpha.policy=remove").unwrap()]);
    assert_ne!(explicit.profile.alpha.policy, AlphaPolicy::Remove);
    let job = resolve(&[]);
    assert_ne!(job.profile.alpha.policy, AlphaPolicy::Remove);
    assert_eq!(job.profile.subtype, Subtype::ComplexGrass);

    // Encoded: the bottom half (the `_n`) keeps the spec alpha.
    let mut p = plan(request(&d.path().join("in"), &out, Target::Vanilla)).0;
    p.jobs = vec![ResolvedJob {
        status: JobStatus::Ready,
        ..job
    }];
    let sink = Arc::new(VecSink::default());
    let s = Engine::new()
        .unwrap()
        .run(
            p,
            &Reporter::new(sink.clone(), "t"),
            &CancelToken::default(),
        )
        .unwrap();
    assert_eq!(s.converted, 1, "{:#?}", sink.take());
    let f = read_dds(&std::fs::read(out.join("textures/landscape/grass/g.dds")).unwrap()).unwrap();
    let (w, h, r) = f.levels[0].clone();
    assert_eq!((w, h), (16, 32));
    let Decoded::Ldr(px) = decode_level(f.format, w, h, &f.data[r]).unwrap() else {
        panic!("LDR expected")
    };
    for q in &px[(16 * 16)..] {
        assert!((i32::from(q[3]) - 168).abs() <= 2, "bottom alpha {}", q[3]);
    }
    for q in &px[..(16 * 16)] {
        assert_eq!(q[3], 255);
    }
}

/// TA29: a derived pick names no map notes (a kept landscape `_p` has no vanilla role) and round-trips as `derived`.
#[test]
fn a_derived_pick_skips_the_map_notes() {
    let maps = [MemberMap {
        name: "dirt_p.dds".into(),
        suffix: Some("p".into()),
        subtype: Some(Subtype::Height),
    }];
    let pick = |provenance| engine::shader::ShaderPick {
        shader: Shader::Landscape.into(),
        provenance,
        wanted: None,
    };
    assert!(
        !engine::shader::check_maps(&pick(ShaderOrigin::Set), Target::Vanilla, &maps).is_empty()
    );
    assert!(
        engine::shader::check_maps(&pick(ShaderOrigin::Derived), Target::Vanilla, &maps).is_empty()
    );
    assert_eq!(ShaderOrigin::Derived.to_string(), "derived");
    assert_eq!("derived".parse::<ShaderOrigin>(), Ok(ShaderOrigin::Derived));
}

/// Sets an engine test-hook variable for one test and removes it when dropped (as `tests/api.rs` does). The values
/// name output files no other test has, so tests running in parallel never match them.
struct HookVar(&'static str);

impl HookVar {
    fn set(name: &'static str, value: &str) -> HookVar {
        std::env::set_var(name, value);
        HookVar(name)
    }
}

impl Drop for HookVar {
    fn drop(&mut self) {
        std::env::remove_var(self.0);
    }
}

fn plan_and_run(
    mode: DeriveMode,
    inputs: &Path,
    out: &Path,
    tweak: impl Fn(&mut BatchRequest, Option<&mut DeriveRequest>),
) -> (BatchSummary, Vec<EngineEvent>) {
    let mut r = request(inputs, &out.join("pbr"), Target::Cs);
    tweak(&mut r, None);
    let (cs, _) = plan(r);
    let mut d = DeriveRequest {
        mode,
        params: LegacyParams::default(),
        sets: derive_sets(&cs),
        drop: vec![],
        left_out: Default::default(),
        scanned: false,
    };
    let mut r = request(inputs, &out.join("vanilla"), Target::Vanilla);
    tweak(&mut r, Some(&mut d));
    r.derive = Some(d);
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "t");
    let e = Engine::new().unwrap();
    let p = e.plan(r, &rep, &CancelToken::default()).unwrap();
    let s = e.run(p, &rep, &CancelToken::default()).unwrap();
    (s, sink.take())
}

/// Review I1: every discovered file gets exactly one terminal event, whatever the derive step did with it: read by
/// a derived job, not read (`_g`, `steel_bump`), left out (`drop`), in a set with no albedo or a DDS source, or a
/// source of a size-mismatch error job. Task 5: in both modes, with a landscape set whose `_p` is read by the diffuse
/// and kept as its own job (O6), and a grass set whose `_n` the vanilla diffuse does not read.
#[test]
fn every_discovered_file_gets_one_terminal_event() {
    for mode in [DeriveMode::Vanilla, DeriveMode::Cm] {
        one_terminal_event_each(mode);
    }
}

fn one_terminal_event_each(mode: DeriveMode) {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    let dir = inputs.join("textures/pbr/arm");
    steel(&inputs, "textures/pbr/arm", Some([128, 0, 255, 255]), true);
    png(&dir.join("steel_g.png"), 16, 16, [255, 0, 0, 255]);
    png(&dir.join("steel_bump.png"), 16, 16, [128, 128, 255, 255]);
    for base in ["box", "nod"] {
        png(&dir.join(format!("{base}.png")), 16, 16, [90, 90, 90, 255]);
        png(
            &dir.join(format!("{base}_n.png")),
            16,
            16,
            [128, 128, 255, 255],
        );
        png(
            &dir.join(format!("{base}_rmaos.png")),
            16,
            16,
            [128, 0, 255, 255],
        );
    }
    png(&dir.join("big.png"), 32, 32, [200, 200, 200, 255]);
    png(&dir.join("big_n.png"), 32, 32, [128, 128, 255, 255]);
    png(&dir.join("big_rmaos.png"), 16, 16, [128, 0, 255, 255]);
    // TA12: `pip`'s Vanilla diffuse lands on the plain `textures/arm/pip.png`'s output (DERIVE-PATH-CONFLICT).
    png(&dir.join("pip.png"), 16, 16, [90, 90, 90, 255]);
    png(&dir.join("pip_n.png"), 16, 16, [128, 128, 255, 255]);
    png(&dir.join("pip_rmaos.png"), 16, 16, [128, 0, 255, 255]);
    png(
        &inputs.join("textures/arm/pip.png"),
        16,
        16,
        [50, 60, 70, 255],
    );
    png(&dir.join("crate.png"), 16, 16, [90, 90, 90, 255]);
    png(&dir.join("crate_n.png"), 16, 16, [128, 128, 255, 255]);
    fake_dds(&dir.join("crate_rmaos.dds"));
    png(
        &inputs.join("textures/misc/cup.png"),
        16,
        16,
        [90, 90, 90, 255],
    );
    dirt(&inputs, true);
    // A landscape set with no albedo: its kept `_p` (O6) is read by nothing.
    landscape(&inputs, "rock", true);
    // A landscape set whose height is a raw `_height`: packed into the kept Vanilla `_p` and read by the diffuse.
    landscape(&inputs, "mud", false);
    png(
        &inputs.join("textures/landscape/mud_height.png"),
        16,
        16,
        [100, 100, 100, 255],
    );
    grass(&inputs, "textures/landscape/grass", 16);
    // An unfolded set (no `textures/pbr/`) whose derived jobs fail at Load: a truncated rough source (review M1).
    let misc = inputs.join("textures/misc");
    png(&misc.join("ore.png"), 16, 16, [90, 90, 90, 255]);
    png(&misc.join("ore_n.png"), 16, 16, [128, 128, 255, 255]);
    png(&misc.join("ore_rmaos.png"), 16, 16, [128, 0, 255, 255]);
    let bad = d.path().join("elsewhere/bad_rough.png");
    png(&bad, 16, 16, [128, 128, 128, 255]);
    let bytes = std::fs::read(&bad).unwrap();
    std::fs::write(&bad, &bytes[..40]).unwrap();
    let (_, ev) = plan_and_run(mode, &inputs, d.path(), |r, d| {
        gras(r, None);
        if let Some(d) = d {
            let ore = d
                .sets
                .iter_mut()
                .find(|s| s.members.iter().any(|m| slash(m).ends_with("/ore_n.png")))
                .unwrap();
            ore.rough = ChannelSource::Source {
                path: bad.clone(),
                role: RawMap::Roughness,
                invert: false,
                channel: None,
            };
            let rock = d
                .sets
                .iter_mut()
                .find(|s| s.members.iter().any(|m| slash(m).ends_with("/rock_n.png")))
                .unwrap();
            rock.albedo = None;
            let is = |s: &DeriveSet, b: &str| {
                s.members
                    .iter()
                    .any(|m| slash(m).ends_with(&format!("/{b}_n.png")))
            };
            let i = d.sets.iter().position(|s| is(s, "box")).unwrap();
            d.drop = d.sets.remove(i).members;
            let nod = d.sets.iter_mut().find(|s| is(s, "nod")).unwrap();
            (nod.albedo, nod.normal) = (None, None);
            let steel = d.sets.iter_mut().find(|s| is(s, "steel")).unwrap();
            steel.members.push(dir.join("steel_bump.png"));
        }
    });
    let discovered: Vec<(String, String)> = ev
        .iter()
        .filter(|e| matches!(e.kind, EventKind::FileDiscovered { .. }))
        .map(|e| (e.path.clone().unwrap(), e.job.clone().unwrap()))
        .collect();
    assert!(discovered.len() >= 36, "{discovered:#?}");
    // The unfolded failure ends `ore.png` with its own `file_failed` (the derived output is its own key).
    assert!(ev
        .iter()
        .any(|e| matches!(e.kind, EventKind::FileFailed { .. })
            && e.path.as_deref().is_some_and(|p| p.ends_with("/ore.png"))));
    for (path, job) in &discovered {
        let n = ev
            .iter()
            .filter(|e| match &e.kind {
                EventKind::FileSkipped {
                    kind: SkipKind::PackedSource,
                    ..
                } => e.path.as_ref() == Some(path),
                EventKind::FileSkipped { .. }
                | EventKind::FileDone { .. }
                | EventKind::FileFailed { .. } => e.job.as_ref() == Some(job),
                _ => false,
            })
            .count();
        assert_eq!(n, 1, "{mode:?}: {path} ({job}) has {n} terminal events");
    }
}

/// Note PY7: the files of a derived set belong to it, also when a map shared from another set comes first by path.
#[test]
fn a_derived_set_with_a_shared_map_keeps_its_own_key() {
    let d = tempfile::tempdir().unwrap();
    let (inp, out) = (d.path().join("in"), d.path().join("out"));
    let px = [120, 120, 120, 255];
    for f in [
        "a/rock.png",
        "a/rock_ao.png",
        "textures/pbr/c/slab.png",
        "textures/pbr/c/slab_roughness.png",
    ] {
        png(&inp.join(f), 16, 16, px);
    }
    png(
        &inp.join("textures/pbr/c/slab_n.png"),
        16,
        16,
        [128, 128, 255, 255],
    );
    let share = engine::sets::SetEdit::Share {
        file: "a/rock_ao.png".into(),
        to: "textures/pbr/c/slab".into(),
    };
    for mode in [DeriveMode::Vanilla, DeriveMode::Cm] {
        let (p, _) = cs_then(mode, &inp, &out, |r, _| r.set_edits = vec![share.clone()]);
        let of_slab = |j: &&ResolvedJob| j.derive.is_some() && slash(&j.input).contains("/c/");
        let derived: Vec<_> = p.jobs.iter().filter(of_slab).collect();
        assert!(!derived.is_empty(), "{mode:?}: {:?}", p.skipped);
        for j in derived {
            assert!(
                j.set_key.ends_with("c/slab"),
                "{mode:?}: {} {:?}",
                j.set_key,
                j.output
            );
        }
    }
}

/// A specular lent by a PBR set to a set that isn't one: that set's packed `_m` stays, whether the lender is derived or
/// left out, and the specular ends once. The lender's own packed jobs go.
#[test]
fn a_helper_lent_by_a_pbr_set_leaves_the_other_sets_pack_alone() {
    let d = tempfile::tempdir().unwrap();
    let inp = d.path().join("in");
    for f in [
        "arm/steel",
        "arm/steel_roughness",
        "arm/steel_metallic",
        "arm/steel_specular",
        "misc/trim",
    ] {
        let at = inp.join(format!("textures/{f}.png"));
        png(&at, 16, 16, [120, 120, 120, 255]);
    }
    for f in ["arm/steel_n", "misc/trim_n"] {
        let at = inp.join(format!("textures/{f}.png"));
        png(&at, 16, 16, [128, 128, 255, 255]);
    }
    let share = engine::sets::SetEdit::Share {
        file: "textures/arm/steel_specular.png".into(),
        to: "textures/misc/trim".into(),
    };
    for left_out in [false, true] {
        let out = d.path().join(format!("out-{left_out}"));
        let tweak = |r: &mut BatchRequest, d: Option<&mut DeriveRequest>| {
            r.set_edits = vec![share.clone()];
            if let Some(d) = d.filter(|_| left_out) {
                let s = d.sets.remove(0);
                d.drop = s.members;
                d.left_out.ids = [s.id].into();
            }
        };
        let (p, _) = cs_then(DeriveMode::Vanilla, &inp, &out, tweak);
        let packs: Vec<String> = (p.jobs.iter())
            .filter(|j| j.pack.is_some())
            .map(|j| slash(j.output.strip_prefix(&p.request.output_root).unwrap()))
            .collect();
        assert_eq!(packs, ["textures/misc/trim_m.dds"], "left out: {left_out}");
        let (_, ev) = plan_and_run(DeriveMode::Vanilla, &inp, &out, tweak);
        // The `trim_m.dds` it is packed into is done under its path too: that is the output's end.
        let ends = ev.iter().filter(|e| {
            let of = |p: &String| p.ends_with("/steel_specular.png");
            e.path.as_ref().is_some_and(of) && matches!(e.kind, EventKind::FileSkipped { .. })
        });
        assert_eq!(ends.count(), 1, "left out: {left_out}");
    }
}

/// The derived `_m` is named after the set's outputs, as the diffuse and the `_n` beside it, and not after the source.
#[test]
fn a_derived_m_has_the_name_of_the_sets_outputs() {
    for mode in [DeriveMode::Vanilla, DeriveMode::Cm] {
        for albedo in [true, false] {
            let d = tempfile::tempdir().unwrap();
            let inputs = d.path().join("in");
            let metal = Some([128, 255, 255, 255]);
            steel(&inputs, "textures/pbr/arm", metal, false);
            if !albedo {
                std::fs::remove_file(inputs.join("textures/pbr/arm/steel.png")).unwrap();
            }
            let (p, _) = cs_then(mode, &inputs, d.path(), |r, d| {
                for tail in ["", "_n", "_rmaos"] {
                    let at = |name: &str, ext: &str| format!("textures/pbr/arm/{name}{tail}.{ext}");
                    let key = engine::sets::OutputKey::File(at("steel", "png"));
                    r.output_paths.insert(key, at("iron", "dds").into());
                }
                r.mesh_shaders = [("textures/arm/iron".into(), vec![Shader::Envmap])].into();
                if let Some(d) = d {
                    d.scanned = true;
                }
            });
            let m: Vec<String> = (p.jobs.iter())
                .filter(|j| j.profile.subtype.txst_slot() == Some(6))
                .map(|j| slash(j.output.strip_prefix(&p.request.output_root).unwrap()))
                .collect();
            assert_eq!(m, ["textures/arm/iron_m.dds"], "{mode:?}, albedo {albedo}");
        }
    }
}

/// The environment `_m` asks for the mesh of the file the Vanilla folder gets, not for one in the source's folder.
#[test]
fn the_environment_vote_is_the_one_at_the_outputs_place() {
    for (voted, albedo, m) in [
        ("textures/armor/iron", true, true),
        ("textures/armor/iron", false, true),
        ("textures/raw/iron", true, false),
    ] {
        let d = tempfile::tempdir().unwrap();
        let inputs = d.path().join("in");
        steel(&inputs, "textures/raw", Some([128, 255, 255, 255]), false);
        if !albedo {
            std::fs::remove_file(inputs.join("textures/raw/steel.png")).unwrap();
        }
        let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), |r, d| {
            for tail in ["", "_n", "_rmaos"] {
                let key = engine::sets::OutputKey::File(format!("textures/raw/steel{tail}.png"));
                let at = format!("textures/pbr/armor/iron{tail}.dds");
                r.output_paths.insert(key, at.into());
            }
            let shader = Shader::Pbr;
            r.set_shaders
                .insert("textures/raw/steel".into(), shader.into());
            r.mesh_shaders = [(voted.into(), vec![Shader::Envmap])].into();
            if let Some(d) = d {
                d.scanned = true;
            }
        });
        let made = out_job(&p, "textures/armor/iron_m.dds").is_some();
        assert_eq!(made, m, "{voted}, albedo {albedo}");
    }
}

/// A set whose base name ends like an exporter's suffix keeps it whole in the `_m`.
#[test]
fn a_derived_m_loses_only_the_suffix_of_its_own_source() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    let at = |tail: &str| inputs.join(format!("textures/pbr/arm/iron_metal{tail}.png"));
    png(&at("_basecolor"), 16, 16, [200, 200, 200, 255]);
    png(&at("_n"), 16, 16, [128, 128, 255, 255]);
    png(&at("_rmaos"), 16, 16, [128, 255, 255, 255]);
    for no_albedo in [false, true] {
        let (p, _) = cs_then(DeriveMode::Cm, &inputs, d.path(), |_, d| {
            if let Some(d) = d.filter(|_| no_albedo) {
                d.sets[0].albedo = None;
            }
        });
        let made: Vec<String> = (p.jobs.iter())
            .map(|j| slash(j.output.strip_prefix(&p.request.output_root).unwrap()))
            .collect();
        assert_eq!(
            made,
            ["textures/arm/iron_metal_m.dds"],
            "no albedo {no_albedo}"
        );
    }
}

/// Explicit paths under `textures/pbr` whose sources are elsewhere lose that folder as mirrored ones do. A texture that is
/// at the place already is kept, and the set says what it could not write.
#[test]
fn an_explicit_path_under_pbr_is_folded_wherever_its_source_is() {
    for taken in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let inputs = d.path().join("in");
        steel(&inputs, "textures/raw", Some([128, 0, 255, 255]), false);
        if taken {
            let plain = inputs.join("textures/arm/iron.png");
            png(&plain, 16, 16, [90, 90, 90, 255]);
        }
        let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), |r, _| {
            for tail in ["", "_n", "_rmaos"] {
                let key = engine::sets::OutputKey::File(format!("textures/raw/steel{tail}.png"));
                let at = format!("textures/pbr/arm/iron{tail}.dds");
                r.output_paths.insert(key, at.into());
            }
            let shader = Shader::Pbr;
            r.set_shaders
                .insert("textures/raw/steel".into(), shader.into());
        });
        let n = out_job(&p, "textures/arm/iron_n.dds").expect("the `_n`");
        assert!(n.derive.is_some(), "taken: {taken}");
        let at = |j: &&ResolvedJob| slash(&j.output).ends_with("/textures/arm/iron.dds");
        let there: Vec<_> = p.jobs.iter().filter(at).collect();
        let ready: Vec<_> = (there.iter())
            .filter(|j| !matches!(j.status, JobStatus::Error { .. }))
            .collect();
        assert_eq!(ready.len(), 1, "taken: {taken}");
        assert_eq!(ready[0].derive.is_none(), taken);
        // A refusal is keyed by the member's own path.
        let own = out_job(&p, "textures/pbr/arm/iron.dds");
        let refused = own.is_some_and(|j| has(j, Code::DerivePathConflict));
        assert_eq!((own.is_some(), refused), (taken, taken));
    }
}

/// Review M1: DERIVE-NO-ALBEDO is a note on the `_n` under Vanilla, only with a CM diffuse under CM, and a skip
/// for a set with no albedo and no `_n`.
#[test]
fn no_albedo_is_noted_where_a_diffuse_is_lost() {
    let run = |mode: DeriveMode, keep: bool, bare: bool| {
        let d = tempfile::tempdir().unwrap();
        let inputs = d.path().join("in");
        let dir = inputs.join("textures/pbr/arm");
        png(&dir.join("steel_n.png"), 16, 16, [128, 128, 255, 255]);
        png(&dir.join("steel_rmaos.png"), 16, 16, [128, 255, 255, 255]);
        let (p, _) = cs_then(mode, &inputs, d.path(), |_, d| {
            if let Some(d) = d {
                d.params.keep_metal_brightness = keep;
                if bare {
                    d.sets[0].normal = None;
                }
            }
        });
        (d, p)
    };
    let noted = |p: &Plan| p.jobs.iter().any(|j| has(j, Code::DeriveNoAlbedo));
    let (_d, p) = run(DeriveMode::Vanilla, false, false);
    assert!(has(
        out_job(&p, "textures/arm/steel_n.dds").unwrap(),
        Code::DeriveNoAlbedo
    ));
    let (_d, p) = run(DeriveMode::Cm, false, false);
    assert!(out_job(&p, "textures/arm/steel_m.dds").is_some());
    assert!(!noted(&p));
    let (_d, p) = run(DeriveMode::Cm, true, false);
    assert!(noted(&p));
    let (_d, p) = run(DeriveMode::Vanilla, false, true);
    assert!(p.jobs.is_empty(), "{:#?}", p.jobs);
    assert!(p
        .skipped
        .iter()
        .any(|s| s.code == Some(Code::DeriveNoAlbedo)));
}

/// Review M2: a DDS set's first file is skipped once (DERIVE-DDS-SOURCE replaces its IN-DDS-SKIPPED).
#[test]
fn a_dds_set_skips_each_file_once() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    for f in ["steel.dds", "steel_n.dds", "steel_rmaos.dds"] {
        fake_dds(&inputs.join("textures/pbr/arm").join(f));
    }
    let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), no_tweak);
    let paths: Vec<&PathBuf> = p.skipped.iter().map(|s| &s.path).collect();
    let unique: BTreeSet<&PathBuf> = paths.iter().copied().collect();
    assert_eq!(paths.len(), 3, "{:#?}", p.skipped);
    assert_eq!(unique.len(), 3);
    let sink = Arc::new(VecSink::default());
    let s = Engine::new()
        .unwrap()
        .run(p, &Reporter::new(sink, "t"), &CancelToken::default())
        .unwrap();
    assert_eq!(s.skipped, 3);
}

/// Review M3: a `[files]` key for a derived `_m` (its virtual `<base>_m`, TA15) applies and is not unmatched.
#[test]
fn a_files_key_for_a_derived_m_applies_and_matches() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    steel(
        &inputs,
        "textures/pbr/arm",
        Some([128, 255, 255, 255]),
        false,
    );
    let (p, ev) = cs_then(DeriveMode::Cm, &inputs, d.path(), |r, _| {
        let mut cfg = engine::presets::ConfigFile::default();
        cfg.files.insert(
            "textures/pbr/arm/steel_m".into(),
            serde_json::json!({ "alpha": { "threshold": 150 } }),
        );
        r.project_config_inline = Some(cfg);
    });
    let m = out_job(&p, "textures/arm/steel_m.dds").unwrap();
    assert_eq!(m.profile.alpha.threshold, 150);
    assert!(
        !event_codes(&ev).contains(&Code::CfgFileUnmatched),
        "{:?}",
        event_codes(&ev)
    );
}

/// Note PT8: the event names the keys the text names, so the key of an `[inputs]`-renamed albedo's derived `_m` is in
/// neither, and the name on disk, which policy does not read, is in both.
#[test]
fn a_renamed_albedos_derived_m_key_is_in_no_unmatched_event() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    let rmaos = Some([128, 255, 255, 255]);
    steel(&inputs, "textures/pbr/arm", rmaos, false);
    let arm = inputs.join("textures/pbr/arm");
    std::fs::rename(arm.join("steel.png"), arm.join("source.png")).unwrap();
    let toml = "[inputs.\"textures/pbr/arm/source.png\"]\nas = \"textures/pbr/arm/steel.png\"\n\
        [files.\"textures/pbr/arm/steel_m\"]\nalpha.threshold = 150\n\
        [files.\"textures/pbr/arm/source_m\"]\nalpha.threshold = 150\n";
    std::fs::write(inputs.join("sdc.toml"), toml).unwrap();
    let (p, ev) = cs_then(DeriveMode::Cm, &inputs, d.path(), no_tweak);
    let m = out_job(&p, "textures/arm/steel_m.dds").unwrap();
    assert_eq!(m.profile.alpha.threshold, 150);
    let in_events: Vec<&str> = (ev.iter())
        .filter_map(|e| match &e.kind {
            EventKind::Warning(w) if w.code == Code::CfgFileUnmatched => w.data["key"].as_str(),
            _ => None,
        })
        .collect();
    assert_eq!(p.unmatched_keys, ["textures/pbr/arm/source_m"]);
    assert_eq!(in_events, ["textures/pbr/arm/source_m"]);
}

/// Note PU: a derived complex `_m` that is switched on still has no normal to bake: its CM plan holds no `_n` job.
#[test]
fn a_derived_m_switched_on_has_no_bake() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    let rmaos = Some([128, 255, 255, 255]);
    steel(&inputs, "textures/pbr/arm", rmaos, false);
    let (p, _) = cs_then(DeriveMode::Cm, &inputs, d.path(), |r, _| {
        let on = "subtype:complex_material.mips.variance_bake=true";
        r.overrides.push(parse_set(on).unwrap());
    });
    let m = out_job(&p, "textures/arm/steel_m.dds").unwrap();
    assert!(m.derive.is_some() && m.profile.bakes_variance());
    assert!(m.bake.is_none());
    assert!(!m
        .warnings
        .iter()
        .any(|w| w.code.as_str().starts_with("SET-")));
}

/// The same key written with the output's file name (`steel_m.png`, the first source's extension) applies and matches.
#[test]
fn a_files_key_with_a_derived_ms_file_name_applies_and_matches() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    steel(
        &inputs,
        "textures/pbr/arm",
        Some([128, 255, 255, 255]),
        false,
    );
    let (p, ev) = cs_then(DeriveMode::Cm, &inputs, d.path(), |r, _| {
        let mut cfg = engine::presets::ConfigFile::default();
        cfg.files.insert(
            "textures/pbr/arm/steel_m.png".into(),
            serde_json::json!({ "alpha": { "threshold": 150 } }),
        );
        r.project_config_inline = Some(cfg);
    });
    let m = out_job(&p, "textures/arm/steel_m.dds").unwrap();
    assert_eq!(m.profile.alpha.threshold, 150);
    assert!(
        !event_codes(&ev).contains(&Code::CfgFileUnmatched),
        "{:?}",
        event_codes(&ev)
    );
}

/// Review M4: `admit_all`'s failure arms. A derived candidate that panics at Resolve and one whose source fails to
/// decode each fail alone (`FailedFile` at the stage reached); so does a packed recipe that panics at Load.
#[test]
fn derive_and_pack_candidates_fail_alone() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    let dir = inputs.join("textures/pbr/arm");
    steel(&inputs, "textures/pbr/arm", Some([128, 0, 255, 255]), false);
    png(&dir.join("boomd.png"), 16, 16, [90, 90, 90, 255]);
    png(&dir.join("boomd_n.png"), 16, 16, [128, 128, 255, 255]);
    png(&dir.join("boomd_rmaos.png"), 16, 16, [128, 0, 255, 255]);
    {
        let _hook = HookVar::set("SDC_TEST_PANIC_ON_PLAN", "boomd.dds@resolve");
        let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), no_tweak);
        assert_eq!(p.failed.len(), 1, "{:#?}", p.failed);
        let f = &p.failed[0];
        assert!(f.path.ends_with("boomd.png"), "{f:?}");
        assert_eq!(f.stage, Stage::Resolve);
        assert!(
            f.error.contains("internal error") && f.error.contains("test hook"),
            "{}",
            f.error
        );
        assert!(out_job(&p, "textures/arm/boomd_n.dds").is_some());
        assert!(out_job(&p, "textures/arm/steel.dds").is_some());
    }
    // A source that passes the header check but does not decode: the derived jobs that read it fail at Load.
    let bad = d.path().join("elsewhere/bad_rough.png");
    png(&bad, 16, 16, [128, 128, 128, 255]);
    let bytes = std::fs::read(&bad).unwrap();
    std::fs::write(&bad, &bytes[..40]).unwrap();
    let (p, ev) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), |_, d| {
        if let Some(d) = d {
            let s = d
                .sets
                .iter_mut()
                .find(|s| slash(s.albedo.as_deref().unwrap()).ends_with("/steel.png"))
                .unwrap();
            s.rough = ChannelSource::Source {
                path: bad.clone(),
                role: RawMap::Roughness,
                invert: false,
                channel: None,
            };
        }
    });
    let steel_fails: Vec<_> = p
        .failed
        .iter()
        .filter(|f| slash(&f.path).contains("/steel"))
        .collect();
    assert_eq!(steel_fails.len(), 2, "{:#?}", p.failed);
    assert!(steel_fails.iter().all(|f| f.stage == Stage::Load));
    assert!(
        event_codes(&ev).contains(&Code::InDecode),
        "{:?}",
        event_codes(&ev)
    );
    assert!(out_job(&p, "textures/arm/boomd.dds").is_some());

    // Packing pass 2: a recipe that panics at Load fails alone.
    let pk = d.path().join("pk");
    png(&pk.join("boomp.png"), 16, 16, [90, 90, 90, 255]);
    png(
        &pk.join("boomp_roughness.png"),
        16,
        16,
        [120, 120, 120, 255],
    );
    png(&pk.join("boomp_ao.png"), 16, 16, [200, 200, 200, 255]);
    let _hook = HookVar::set("SDC_TEST_PANIC_ON_PLAN", "boomp_rmaos.dds@load");
    let (p, _) = plan(request(&pk, &d.path().join("pk_out"), Target::Cs));
    assert_eq!(p.failed.len(), 1, "{:#?}", p.failed);
    assert_eq!(p.failed[0].stage, Stage::Load);
    assert!(p.failed[0].error.contains("test hook"));
    assert!(p.jobs.iter().all(|j| j.pack.is_none()));
}

/// Note FM36: the Also derive reads a set's raw maps as the set's packed `_rmaos` does, so a G pick on the packed
/// output reaches `DeriveSet::gray` and the default stays R.
#[test]
fn the_derive_set_reads_the_packed_outputs_grayscale_pick() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    let dir = inputs.join("textures/pbr/arm");
    png(&dir.join("steel.png"), 16, 16, [200, 200, 200, 255]);
    png(&dir.join("steel_n.png"), 16, 16, [128, 128, 255, 255]);
    png(&dir.join("steel_roughness.png"), 16, 16, [0, 120, 0, 255]);
    png(&dir.join("steel_ao.png"), 16, 16, [200, 200, 200, 255]);
    let gray = |pick: Option<&str>| {
        let mut r = request(&inputs, &d.path().join("pbr"), Target::Cs);
        r.overrides.extend(pick.map(|p| {
            parse_set(&format!(
                "file:**/steel_rmaos.png.channels.grayscale_source={p}"
            ))
            .unwrap()
        }));
        let (cs, _) = plan(r);
        let sets = derive_sets(&cs);
        assert_eq!(
            sets.len(),
            1,
            "{:#?}",
            cs.jobs.iter().map(|j| &j.output).collect::<Vec<_>>()
        );
        sets[0].gray
    };
    assert_eq!(gray(None), engine::config::GraySource::R);
    assert_eq!(gray(Some("g")), engine::config::GraySource::G);
}

/// `<dir>/textures/landscape/<base>{,_n,_rmaos}.png` (16², opaque), plus `_p` (R 100) when `p`. `_rmaos`: rough
/// 0.8, metal 1 (landscape ignores it), AO 128.
fn landscape(dir: &Path, base: &str, p: bool) {
    landscape_in(dir, "textures/landscape", base, p)
}

/// `landscape` under `<dir>/<sub>` (`textures/pbr/landscape` for the TA12 re-path).
fn landscape_in(dir: &Path, sub: &str, base: &str, p: bool) {
    let d = dir.join(sub);
    png(&d.join(format!("{base}.png")), 16, 16, [200, 200, 200, 255]);
    png(
        &d.join(format!("{base}_n.png")),
        16,
        16,
        [128, 128, 255, 255],
    );
    png(
        &d.join(format!("{base}_rmaos.png")),
        16,
        16,
        [204, 255, 128, 255],
    );
    if p {
        png(
            &d.join(format!("{base}_p.png")),
            16,
            16,
            [100, 100, 100, 255],
        );
    }
}

fn dirt(dir: &Path, p: bool) {
    landscape(dir, "dirt", p);
}

/// `<dir>/<rel>/g{,_n,_rmaos}.png`, a `w`² opaque albedo.
fn grass(dir: &Path, rel: &str, w: u32) {
    let d = dir.join(rel);
    png(&d.join("g.png"), w, w, [90, 140, 60, 255]);
    png(&d.join("g_n.png"), w, w, [128, 128, 255, 255]);
    png(&d.join("g_rmaos.png"), w, w, [128, 0, 255, 255]);
}

/// Picks `pbr_grass` for `textures/landscape/grass/g` by GRAS evidence (both requests).
fn gras(r: &mut BatchRequest, _: Option<&mut DeriveRequest>) {
    r.gras_all_diffuses
        .insert("textures/landscape/grass/g".to_string());
}

fn kinds(p: &Plan) -> Vec<DeriveKind> {
    p.jobs
        .iter()
        .filter_map(|j| j.derive.as_ref().map(|d| d.kind))
        .collect()
}

/// TA5, O5, O6: the landscape diffuse alpha is the `_p` R, AO strength 0.3, the `_n` alpha x2.5 with metal ignored;
/// CM writes only an `_m` (R = B = 0, A = `_p` R); the Vanilla folder keeps the `_p`, the CM folder does not.
#[test]
fn landscape_puts_p_in_the_diffuse_alpha_and_uses_ao_0_3() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    dirt(&inputs, true);
    let (p, ev) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), no_tweak);
    let diffuse = out_job(&p, "textures/landscape/dirt.dds").expect("the landscape diffuse");
    assert_eq!(diffuse.profile.subtype, Subtype::LandscapeDiffuse);
    let dj = diffuse.derive.as_ref().unwrap();
    assert_eq!(dj.kind, DeriveKind::VanillaDiffuse);
    assert!(dj.landscape);
    let a = engine::derive::assemble::assemble_derived(dj).unwrap();
    let ao = 128.0 / 255.0;
    let rgb = 200.0 / 255.0 * 0.9 * (1.0 - 0.3 * (1.0 - ao));
    let px = a.image.px[0];
    assert!((px[0] - rgb).abs() < 1e-4, "{px:?} vs {rgb}");
    assert!((px[3] - 100.0 / 255.0).abs() < 1e-6, "alpha {}", px[3]);
    assert!(a.info.has_alpha);
    let n = out_job(&p, "textures/landscape/dirt_n.dds").expect("the landscape _n");
    assert_eq!(n.profile.subtype, Subtype::LandscapeNormal);
    let a = engine::derive::assemble::assemble_derived(n.derive.as_ref().unwrap()).unwrap();
    let spec: f32 = (2.5 * 0.66 * (1.0 - 204.0 / 255.0) * ao).min(1.0);
    assert!(
        (a.image.px[0][3] - spec).abs() < 1e-4,
        "{}",
        a.image.px[0][3]
    );
    // O6: the set's own `_p` job stays in the Vanilla plan, under the derived landscape pick.
    let kept = out_job(&p, "textures/landscape/dirt_p.dds").expect("the kept _p (O6)");
    assert!(kept.derive.is_none());
    assert!(slash(&kept.input).ends_with("dirt_p.png"));
    assert!(matches!(kept.status, JobStatus::Ready), "{kept:#?}");
    for j in &p.jobs {
        let pick = j.shader.as_ref().unwrap();
        assert_eq!(
            (pick.shader.builtin().unwrap(), &pick.provenance),
            (Shader::Landscape, &ShaderOrigin::Derived)
        );
    }
    assert_eq!(p.jobs.len(), 3, "{:#?}", p.jobs);
    assert!(out_job(&p, "textures/landscape/dirt_m.dds").is_none());
    let codes = event_codes(&ev);
    for c in [
        Code::ShaderExtraMap,
        Code::ShaderUnavailable,
        Code::DeriveNifSuggest,
    ] {
        assert!(!codes.contains(&c), "{codes:?}");
    }

    // CM: only the `_m`, even with Keep metal brightness (no metal on landscape, TA5).
    let (p, _) = cs_then(DeriveMode::Cm, &inputs, &d.path().join("cm"), |_, d| {
        if let Some(d) = d {
            d.params.keep_metal_brightness = true;
        }
    });
    assert_eq!(kinds(&p), [DeriveKind::CmM], "{:#?}", p.jobs);
    assert_eq!(p.jobs.len(), 1, "no _p in the CM folder: {:#?}", p.jobs);
    let m = out_job(&p, "textures/landscape/dirt_m.dds").unwrap();
    assert_eq!(m.shader.as_ref().unwrap().shader, Shader::ComplexMaterial);
    let a = engine::derive::assemble::assemble_derived(m.derive.as_ref().unwrap()).unwrap();
    let px = a.image.px[0];
    assert_eq!((px[0], px[2]), (0.0, 0.0));
    assert!((px[3] - 100.0 / 255.0).abs() < 1e-6, "{px:?}");
}

/// Final review I1b (owner ruling, Note GI27): the Vanilla folder keeps a derived landscape set's Projected noise and
/// Detail normal jobs as it keeps the `_p` (O6), re-pathed by TA12; the CM folder never has them. Under `textures/pbr/`
/// the Vanilla path loses the `pbr` folder (fix round 1, Minor 1); `_detailnorm` is a `_detail` alias (the same slot);
/// and the kept `_p` is planned as it is in a set without the two maps (the `api/plan_sets.rs` pick must not change it).
#[test]
fn landscape_noise_and_detail_stay_in_the_vanilla_folder() {
    for sub in ["textures/landscape", "textures/pbr/landscape"] {
        for detail in ["dirt_detail", "dirt_detailnorm"] {
            let d = tempfile::tempdir().unwrap();
            let (plain, inputs) = (d.path().join("plain"), d.path().join("in"));
            landscape_in(&plain, sub, "dirt", true);
            landscape_in(&inputs, sub, "dirt", true);
            let lan = inputs.join(sub);
            png(&lan.join("dirt_noise.png"), 16, 16, [90, 90, 90, 255]);
            png(
                &lan.join(format!("{detail}.png")),
                16,
                16,
                [128, 128, 255, 255],
            );
            let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), no_tweak);
            let why = format!("{sub} / {detail}");
            for (stem, subtype) in [
                ("dirt_noise", Subtype::ProjectedNoise),
                (detail, Subtype::DetailNormal),
            ] {
                let tail = format!("textures/landscape/{stem}.dds");
                let j = out_job(&p, &tail).unwrap_or_else(|| panic!("{why}: {tail} is kept"));
                assert!(j.derive.is_none(), "{why}");
                assert!(slash(&j.input).ends_with(&format!("{stem}.png")), "{why}");
                assert_eq!(j.profile.subtype, subtype, "{why}");
                assert!(
                    !j.game_path.to_lowercase().contains("/pbr/"),
                    "{why}: {}",
                    j.game_path
                );
                assert!(matches!(j.status, JobStatus::Ready), "{why}: {j:#?}");
            }
            // The kept `_p` is the one a set without the two maps keeps.
            let (q, _) = cs_then(DeriveMode::Vanilla, &plain, &d.path().join("q"), no_tweak);
            let (with, without) = (
                out_job(&p, "textures/landscape/dirt_p.dds").expect("the kept _p"),
                out_job(&q, "textures/landscape/dirt_p.dds").expect("the kept _p, no maps"),
            );
            assert_eq!(with.profile, without.profile, "{why}");
            assert_eq!(
                format!("{:?}", with.status),
                format!("{:?}", without.status),
                "{why}"
            );
            assert_eq!(with.game_path, without.game_path, "{why}");
            assert_eq!(
                with.shader
                    .as_ref()
                    .map(|s| (s.shader.builtin().unwrap(), s.provenance.clone())),
                without
                    .shader
                    .as_ref()
                    .map(|s| (s.shader.builtin().unwrap(), s.provenance.clone())),
                "{why}"
            );
            let (c, _) = cs_then(DeriveMode::Cm, &inputs, &d.path().join("cm"), no_tweak);
            for stem in ["dirt_noise", detail] {
                let tail = format!("textures/landscape/{stem}.dds");
                assert!(out_job(&c, &tail).is_none(), "{why}: {tail} in CM");
            }
        }
    }
}
/// TA5: no `_p`, an opaque diffuse with no alpha, and no `_p` job.
#[test]
fn landscape_without_p_has_an_opaque_diffuse() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    dirt(&inputs, false);
    let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), no_tweak);
    assert!(out_job(&p, "textures/landscape/dirt_p.dds").is_none());
    let dj = out_job(&p, "textures/landscape/dirt.dds")
        .unwrap()
        .derive
        .clone()
        .unwrap();
    let a = engine::derive::assemble::assemble_derived(&dj).unwrap();
    assert!(!a.info.has_alpha);
    assert_eq!(
        analyse(&a.image, &a.info).alpha,
        engine::presets::AlphaContent::None
    );
    let out = p.request.output_root.clone();
    let s = Engine::new()
        .unwrap()
        .run(
            p,
            &Reporter::new(Arc::new(NullSink), "t"),
            &CancelToken::default(),
        )
        .unwrap();
    assert_eq!(s.converted, 2);
    let f = read_dds(&std::fs::read(out.join("textures/landscape/dirt.dds")).unwrap()).unwrap();
    let (w, h, r) = f.levels[0].clone();
    let Decoded::Ldr(px) = decode_level(f.format, w, h, &f.data[r]).unwrap() else {
        panic!("LDR expected")
    };
    assert!(px.iter().all(|q| q[3] == 255));
}

/// 08e-1 (b): PBR grass under `textures/landscape/` reaches the derive step as a grass set, not a landscape one.
#[test]
fn grass_under_textures_landscape_is_still_grass() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    grass(&inputs, "textures/landscape/grass", 16);
    let mut r = request(&inputs, &d.path().join("pbr"), Target::Cs);
    gras(&mut r, None);
    let (cs, _) = plan(r);
    assert_eq!(derive_sets(&cs)[0].shader, Shader::PbrGrass);
    for mode in [DeriveMode::Vanilla, DeriveMode::Cm] {
        let (p, _) = cs_then(mode, &inputs, d.path(), gras);
        let j = out_job(&p, "textures/landscape/grass/g.dds").expect("the grass job");
        assert!(!j.derive.as_ref().unwrap().landscape);
        assert_ne!(j.profile.subtype, Subtype::LandscapeDiffuse);
    }
}

/// O3, CN14: Vanilla gets the plain converted diffuse only; CM gets the stack only (64x128), planned through
/// `finish_derived`, so an opaque albedo does not `remove` the `_n` spec alpha.
#[test]
fn grass_is_a_plain_diffuse_under_vanilla_and_a_stack_under_cm() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    grass(&inputs, "textures/landscape/grass", 64);
    let (p, ev) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), gras);
    assert_eq!(kinds(&p), [DeriveKind::VanillaDiffuse], "{:#?}", p.jobs);
    assert_eq!(p.jobs.len(), 1);
    let j = out_job(&p, "textures/landscape/grass/g.dds").unwrap();
    assert_eq!(j.profile.subtype, Subtype::Diffuse);
    assert_eq!(j.shader.as_ref().unwrap().shader, Shader::Default);
    let codes = event_codes(&ev);
    assert!(!codes.contains(&Code::DeriveNifSuggest), "{codes:?}");

    // `[files]` forces `remove`; only the CN14 hook in `finish_derived` turns it into `cutout` (review M2).
    let (p, _) = cs_then(DeriveMode::Cm, &inputs, &d.path().join("cm"), |r, d| {
        gras(r, d);
        let mut cfg = engine::presets::ConfigFile::default();
        cfg.files.insert(
            "textures/landscape/grass/g".into(),
            serde_json::json!({ "alpha": { "policy": "remove" } }),
        );
        r.project_config_inline = Some(cfg);
    });
    assert_eq!(kinds(&p), [DeriveKind::GrassStack], "{:#?}", p.jobs);
    assert_eq!(p.jobs.len(), 1);
    let j = out_job(&p, "textures/landscape/grass/g.dds").unwrap();
    assert_eq!(j.profile.subtype, Subtype::ComplexGrass);
    assert_eq!(j.shader.as_ref().unwrap().shader, Shader::ComplexGrass);
    assert_eq!(j.profile.alpha.policy, AlphaPolicy::Cutout);
    assert_eq!(
        j.provenance["alpha.policy"].to_string(),
        "recipe:grass_stack"
    );
    assert!(matches!(j.status, JobStatus::Ready), "{j:#?}");
    let a = engine::derive::assemble::assemble_derived(j.derive.as_ref().unwrap()).unwrap();
    assert_eq!((a.image.width, a.image.height), (64, 128));
}

/// A grass albedo that is not square power-of-two: the stack fails with `GRASS-SHAPE`, as complex grass does.
#[test]
fn a_grass_stack_of_the_wrong_shape_is_grass_shape() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    grass(&inputs, "textures/landscape/grass", 24);
    // 24² is written at 16² by the PBR export (Note FM29), so the set converts and it is derived (CN99).
    let (p, _) = cs_then(DeriveMode::Cm, &inputs, d.path(), |r, _| gras(r, None));
    let j = out_job(&p, "textures/landscape/grass/g.dds").unwrap();
    assert_eq!(j.derive.as_ref().unwrap().kind, DeriveKind::GrassStack);
    assert!(has(j, Code::GrassShape), "{:?}", j.warnings);
    assert!(!matches!(j.status, JobStatus::Ready), "{j:#?}");
}

/// O6 with a raw `_height` (review I1): a Vanilla derive plans the cs `Parallax` recipe for a landscape set's raw
/// height, so the Vanilla folder gets `dirt_p.dds` and the height is not an unused input. A plan without derive has
/// no such recipe (C6), and the CM folder no `_p`.
#[test]
fn a_landscape_height_becomes_the_vanilla_p() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    dirt(&inputs, false);
    png(
        &inputs.join("textures/landscape/dirt_height.png"),
        16,
        16,
        [100, 100, 100, 255],
    );
    let (p, ev) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), no_tweak);
    let kept = out_job(&p, "textures/landscape/dirt_p.dds").expect("the vanilla _p (O6)");
    assert_eq!(
        kept.pack.as_ref().map(|pk| pk.kind),
        Some(RecipeKind::Parallax)
    );
    assert!(matches!(kept.status, JobStatus::Ready), "{kept:#?}");
    let pick = kept.shader.as_ref().unwrap();
    assert_eq!(
        (pick.shader.builtin().unwrap(), &pick.provenance),
        (Shader::Landscape, &ShaderOrigin::Derived)
    );
    let dj = out_job(&p, "textures/landscape/dirt.dds")
        .unwrap()
        .derive
        .clone()
        .unwrap();
    let a = engine::derive::assemble::assemble_derived(&dj).unwrap();
    assert!((a.image.px[0][3] - 100.0 / 255.0).abs() < 1e-6);
    assert!(!event_codes(&ev).contains(&Code::PackUnusedInput));
    assert!(p.jobs.iter().all(|j| !has(j, Code::PackUnusedInput)));
    assert!(p
        .skipped
        .iter()
        .all(|s| s.code != Some(Code::PackUnusedInput)));

    let (p, _) = cs_then(DeriveMode::Cm, &inputs, &d.path().join("cm"), no_tweak);
    assert!(out_job(&p, "textures/landscape/dirt_p.dds").is_none());
    assert!(p.jobs.iter().all(|j| j.pack.is_none()), "{:#?}", p.jobs);

    let (p, _) = plan(request(&inputs, &d.path().join("plain"), Target::Vanilla));
    assert!(p.jobs.iter().all(|j| j
        .pack
        .as_ref()
        .is_none_or(|pk| pk.kind != RecipeKind::Parallax)));
}

/// A height two landscapes share gives each its own `_p` in the Vanilla folder. One that is left out, or that can't be
/// derived, gets none, and the other keeps its own.
#[test]
fn a_shared_height_makes_a_p_only_for_the_sets_that_are_derived() {
    let share = engine::sets::SetEdit::Share {
        file: "textures/landscape/dirt_height.png".into(),
        to: "textures/landscape/mud".into(),
    };
    for (left_out, unmade, want) in [
        (None, None, vec!["dirt_p", "mud_p"]),
        (Some("mud"), None, vec!["dirt_p"]),
        (Some("dirt"), None, vec!["mud_p"]),
        (None, Some("mud"), vec!["dirt_p"]),
        (None, Some("dirt"), vec!["mud_p"]),
    ] {
        let d = tempfile::tempdir().unwrap();
        let inputs = d.path().join("in");
        for base in ["dirt", "mud"] {
            landscape(&inputs, base, false);
        }
        let at = |name: &str| inputs.join(format!("textures/landscape/{name}.png"));
        png(&at("dirt_height"), 16, 16, [100, 100, 100, 255]);
        if let Some(set) = unmade {
            // Another shape than the set's other maps.
            png(&at(&format!("{set}_rmaos")), 32, 16, [204, 255, 128, 255]);
        }
        let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), |r, d| {
            r.set_edits = vec![share.clone()];
            if let (Some(d), Some(set)) = (d, left_out) {
                let i = (d.sets.iter())
                    .position(|s| s.id.ends_with(set))
                    .expect("the set");
                let s = d.sets.remove(i);
                d.drop = s.members;
                d.left_out.ids = [s.id].into();
            }
        });
        let mut made: Vec<String> = (p.jobs.iter())
            .filter(|j| j.pack.is_some() && matches!(j.status, JobStatus::Ready))
            .map(|j| j.output.file_stem().unwrap().to_string_lossy().into_owned())
            .collect();
        made.sort();
        assert_eq!(made, want, "left out {left_out:?}, not derived {unmade:?}");
    }
}

/// Final review M4a: a no-albedo PBR landscape set under `textures/pbr/` keeps its `_p` (O6), and that `_p` gets no
/// misleading `DERIVE-NOT-CONVERTED`: its kept job ends it.
#[test]
fn a_kept_p_of_a_no_albedo_set_is_not_called_not_converted() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    let dir = inputs.join("textures/pbr/landscape");
    png(&dir.join("rock.png"), 16, 16, [200, 200, 200, 255]);
    png(&dir.join("rock_n.png"), 16, 16, [128, 128, 255, 255]);
    png(&dir.join("rock_rmaos.png"), 16, 16, [204, 255, 128, 255]);
    png(&dir.join("rock_p.png"), 16, 16, [100, 100, 100, 255]);
    let (s, ev) = plan_and_run(DeriveMode::Vanilla, &inputs, d.path(), |_, d| {
        if let Some(d) = d {
            assert_eq!(d.sets[0].shader, Shader::PbrLandscape);
            d.sets[0].albedo = None;
        }
    });
    let p_events: Vec<&EngineEvent> = ev
        .iter()
        .filter(|e| {
            e.path
                .as_deref()
                .is_some_and(|p| p.ends_with("/rock_p.png"))
        })
        .filter(|e| {
            matches!(
                e.kind,
                EventKind::FileSkipped { .. } | EventKind::FileDone { .. }
            )
        })
        .collect();
    assert_eq!(p_events.len(), 1, "{p_events:#?}");
    assert!(
        matches!(p_events[0].kind, EventKind::FileDone { .. }),
        "{p_events:#?}"
    );
    assert_eq!(s.failed, 0);
}

/// Final review M4b: a landscape set whose every derived job fails at plan time (sources of different aspect
/// ratios) does not keep its `_p`: the `_p` follows its set.
#[test]
fn a_p_follows_its_set_when_the_set_does_not_derive() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    let dir = inputs.join("textures/landscape");
    png(&dir.join("rock.png"), 32, 32, [200, 200, 200, 255]);
    png(&dir.join("rock_n.png"), 32, 32, [128, 128, 255, 255]);
    png(&dir.join("rock_rmaos.png"), 32, 16, [204, 255, 128, 255]);
    png(&dir.join("rock_p.png"), 16, 16, [100, 100, 100, 255]);
    let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), no_tweak);
    assert!(p.jobs.iter().all(|j| j.derive.is_none()), "{:#?}", p.jobs);
    assert!(
        out_job(&p, "textures/landscape/rock_p.dds").is_none(),
        "{:#?}",
        p.jobs
    );
    assert!(p
        .skipped
        .iter()
        .any(|s| s.path.ends_with("rock_p.png") && s.code == Some(Code::DeriveNotConverted)));
}

/// Trace-debug #17: a `_d` colour member keeps its `_d` in the vanilla file (`steel_d.dds`), so the env-map gate
/// looks the vote up at `textures/arm/steel_d`, the key the GUI asks the scan for (Notes CN17 and CN68, CV).
#[test]
fn env_m_vote_is_read_at_the_colour_members_own_key_for_a_d_set() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    let a = inputs.join("textures/pbr/arm");
    png(&a.join("steel_d.png"), 16, 16, [200, 200, 200, 255]);
    png(&a.join("steel_n.png"), 16, 16, [128, 128, 255, 255]);
    png(&a.join("steel_rmaos.png"), 16, 16, [128, 255, 255, 255]);
    let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), |r, d| {
        r.mesh_shaders =
            BTreeMap::from([("textures/arm/steel_d".to_string(), vec![Shader::Envmap])]);
        if let Some(d) = d {
            d.scanned = true;
        }
    });
    let outs: Vec<_> = p.jobs.iter().map(|j| j.output.clone()).collect();
    assert!(
        p.jobs.iter().any(|j| j
            .derive
            .as_ref()
            .is_some_and(|d| d.kind == DeriveKind::EnvM)),
        "{outs:?}"
    );
}

/// Note GW1: outside a landscape set `_detail` is no detail map and no layer, so it waits for a decision and the PBR
/// set is left out of Also with the reason named.
#[test]
fn an_undecided_detail_file_leaves_a_pbr_set_out_of_also() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    steel(&inputs, "textures/pbr/arm", Some([128, 0, 255, 255]), false);
    png(
        &inputs.join("textures/pbr/arm/steel_detail.png"),
        16,
        16,
        [128, 128, 255, 255],
    );
    let (cs, _) = plan(request(&inputs, &d.path().join("pbr"), Target::Cs));
    let (sets, _, notes) = engine::also::derive_sets(&cs, &BTreeSet::new());
    assert!(sets.is_empty(), "{sets:?}");
    assert!(
        notes
            .iter()
            .any(|n| n.why == "not derived: 1 map undecided in the PBR export"),
        "{:?}",
        notes.iter().map(|n| &n.why).collect::<Vec<_>>()
    );
}

/// Note HS6: a set with a failed recipe (here PACK-SIZE-MISMATCH: the metal map has another aspect ratio) is not
/// derived: its packed `_rmaos` does not exist, so Also would derive from maps the export did not convert.
#[test]
fn a_failed_rmaos_recipe_leaves_a_pbr_set_out_of_also() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    let arm = inputs.join("textures/pbr/arm");
    png(&arm.join("x.png"), 16, 16, [200, 200, 200, 255]);
    png(&arm.join("x_n.png"), 16, 16, [128, 128, 255, 255]);
    png(&arm.join("x_roughness.png"), 16, 16, [220, 220, 220, 255]);
    png(&arm.join("x_metallic.png"), 16, 8, [90, 90, 90, 255]);
    let (cs, _) = plan(request(&inputs, &d.path().join("pbr"), Target::Cs));
    let failed = cs
        .jobs
        .iter()
        .find(|j| j.output.to_string_lossy().ends_with("x_rmaos.dds"))
        .expect("the _rmaos job");
    assert!(
        matches!(&failed.status, JobStatus::Error { codes } if codes == &vec![Code::PackSizeMismatch]),
        "{:?}",
        failed.status
    );
    assert!(cs.shaders.values().any(|p| p.shader.is_pbr_family()));
    let (sets, drop, notes) = engine::also::derive_sets(&cs, &BTreeSet::new());
    assert!(sets.is_empty(), "{sets:?}");
    assert!(
        notes
            .iter()
            .any(|n| n.why == "not derived: 1 map failed in the PBR export"),
        "{:?}",
        notes.iter().map(|n| &n.why).collect::<Vec<_>>()
    );
    for f in ["x_metallic.png", "x_roughness.png"] {
        // The absolute path the Also phases compare against, not just a file name.
        assert!(drop.contains(&arm.join(f)), "{f}: {drop:?}");
    }
}

/// `cs_then`'s tweak: `steel_n.png` typed plain `normal` in both plans.
fn plain_steel_n(r: &mut BatchRequest, _: Option<&mut DeriveRequest>) {
    r.overrides = vec![parse_set("file:**/steel_n.png.subtype=normal").unwrap()];
}

/// N-8 (Note JS4): an own plain normal is the PBR set's `_n`, so the Also export writes its `legacy_n` (a new file;
/// no existing output changes) and the derived diffuse lists no DERIVE-NOT-CONVERTED for it.
#[test]
fn an_own_plain_normal_feeds_the_also_legacy_n() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    steel(&inputs, "textures/pbr/arm", Some([128, 0, 255, 255]), false);
    let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), plain_steel_n);
    assert!(kinds(&p).contains(&DeriveKind::LegacyN), "{:?}", kinds(&p));
    let diffuse = out_job(&p, "textures/arm/steel.dds").expect("the derived diffuse");
    assert!(
        !diffuse
            .warnings
            .iter()
            .any(|w| w.code == Code::DeriveNotConverted
                && w.data["member"]
                    .as_str()
                    .is_some_and(|m| m.ends_with("steel_n.png"))),
        "{:?}",
        diffuse.warnings
    );
}

/// Note IP2 (agent ruling): a per-file `format = "bc5"` on a TruePBR set's `_n` is the `pbr_normal`'s, not its Also ->
/// Vanilla `legacy_n`'s (a `normal`, which BC5 would block and which stores the specular in alpha). The twin takes the
/// preset's format; only the format the type forbids is dropped. Note NZ: an RG8 `_n` is dropped alike.
#[test]
fn a_two_channel_pbr_n_does_not_hand_its_format_to_the_legacy_n() {
    for (via_files, format) in [
        (true, Format::Bc5),
        (false, Format::Bc5),
        (true, Format::Rg8),
        (false, Format::Rg8),
    ] {
        let id = format.id();
        let d = tempfile::tempdir().unwrap();
        let inputs = d.path().join("in");
        steel(&inputs, "textures/pbr/arm", Some([128, 0, 255, 255]), false);
        let tweak = |r: &mut BatchRequest, _: Option<&mut DeriveRequest>| {
            if !via_files {
                r.overrides = vec![parse_set(&format!("file:**/steel_n.png.format={id}")).unwrap()];
            }
        };
        if via_files {
            std::fs::write(
                inputs.join("sdc.toml"),
                format!("[files.\"textures/pbr/arm/steel_n.png\"]\nformat = \"{id}\"\n"),
            )
            .unwrap();
        }
        let mut r = request(&inputs, &d.path().join("pbr"), Target::Cs);
        tweak(&mut r, None);
        let (cs, _) = plan(r);
        let own = out_job(&cs, "textures/pbr/arm/steel_n.dds").expect("the pbr _n");
        assert_eq!(
            (own.profile.subtype, own.profile.format),
            (Subtype::PbrNormal, format),
            "files {via_files}: {:?}",
            own.warnings
        );
        assert_eq!(own.status, JobStatus::Ready, "{id}: {:?}", own.warnings);
        let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), tweak);
        let twin = out_job(&p, "textures/arm/steel_n.dds").expect("the legacy_n");
        assert_eq!(twin.profile.subtype, Subtype::Normal, "files {via_files}");
        assert_eq!(
            (twin.profile.format, twin.status.clone()),
            (Format::Bc7, JobStatus::Ready),
            "files {via_files}: {:?}",
            twin.warnings
        );
        assert!(!has(twin, Code::FmtBc5Normal), "{:?}", twin.warnings);
    }
}

/// Note IP2 (T1-02): only a format inherited from a source of another type is dropped. An explicitly typed plain
/// `normal` supplying the `legacy_n` is the same type, so its acknowledged BC5 is written as before. The RED is the
/// format assertion.
#[test]
fn a_same_type_normals_acknowledged_bc5_reaches_the_legacy_n() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    steel(&inputs, "textures/pbr/arm", Some([128, 0, 255, 255]), false);
    let tweak = |r: &mut BatchRequest, _: Option<&mut DeriveRequest>| {
        r.overrides = vec![
            parse_set("file:**/steel_n.png.subtype=normal").unwrap(),
            parse_set("file:**/steel_n.png.format=bc5").unwrap(),
        ];
        r.allow.extend([Code::FmtBc5Normal, Code::LossAlphaData]);
    };
    let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), tweak);
    let twin = out_job(&p, "textures/arm/steel_n.dds").expect("the legacy_n");
    assert_eq!(twin.profile.subtype, Subtype::Normal);
    assert_eq!(twin.profile.format, Format::Bc5, "{:?}", twin.warnings);
    assert!(has(twin, Code::FmtBc5Normal), "acknowledged, so still said");
}

/// A 16-bit opaque `steel.png`, so a PBR albedo may be BC6H.
fn steel_albedo_16(inputs: &Path) {
    let p = inputs.join("textures/pbr/arm/steel.png");
    image::ImageBuffer::from_pixel(16, 16, image::Rgb::<u16>([40000, 30000, 20000]))
        .save(p)
        .unwrap();
}

/// Note IP2 (T1-05): the format a derived diffuse drops comes with its tag when the fallback format cannot take it.
/// A BC6H `n/a` PBR albedo gives the Vanilla diffuse the preset's BC7, not BC7 with `n/a`. The RED is the status.
#[test]
fn a_dropped_bc6h_takes_its_na_tag_with_it() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    steel(&inputs, "textures/pbr/arm", Some([128, 0, 255, 255]), false);
    steel_albedo_16(&inputs);
    std::fs::write(
        inputs.join("sdc.toml"),
        "[files.\"textures/pbr/arm/steel.png\"]\nformat = \"bc6h_uf16\"\ncolor.tag = \"n/a\"\n",
    )
    .unwrap();
    let (cs, _) = plan(request(&inputs, &d.path().join("pbr"), Target::Cs));
    let own = out_job(&cs, "textures/pbr/arm/steel.dds").expect("the albedo");
    assert_eq!(own.profile.format, Format::Bc6hUf16, "{:?}", own.warnings);
    let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), no_tweak);
    let diffuse = out_job(&p, "textures/arm/steel.dds").expect("the derived diffuse");
    assert_eq!(
        (diffuse.profile.format, diffuse.status.clone()),
        (Format::Bc7, JobStatus::Ready),
        "{:?}",
        diffuse.warnings
    );
}

/// N-8 (Note JS4): with a `pbr_normal` and a plain normal in one PBR set, `legacy_n` reads the `pbr_normal` whichever
/// sorts first. Before the role widens only the `pbr_normal` fills `_n`, so this passes then too (a pin).
#[test]
fn legacy_n_prefers_the_pbr_normal_in_either_order() {
    for plain_first in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let inputs = d.path().join("in");
        steel(&inputs, "textures/pbr/arm", Some([128, 0, 255, 255]), false);
        png(
            &inputs.join("textures/pbr/other/steel_n.png"),
            16,
            16,
            [128, 128, 255, 255],
        );
        let (plain, pbr) = if plain_first {
            ("arm/steel_n.png", "other/steel_n.png")
        } else {
            ("other/steel_n.png", "arm/steel_n.png")
        };
        let mut r = request(&inputs, &d.path().join("pbr"), Target::Cs);
        r.overrides = vec![parse_set(&format!("file:**/{plain}.subtype=normal")).unwrap()];
        r.set_edits = vec![engine::sets::SetEdit::Move {
            file: "textures/pbr/other/steel_n.png".into(),
            to: "textures/pbr/arm/steel".into(),
        }];
        let (cs, _) = plan(r);
        let sets = derive_sets(&cs);
        let s = sets
            .iter()
            .find(|s| {
                s.members
                    .iter()
                    .any(|m| slash(m).ends_with("arm/steel.png"))
            })
            .expect("the set");
        assert!(
            s.normal.as_ref().is_some_and(|n| slash(n).ends_with(pbr)),
            "plain first {plain_first}: {:?}",
            s.normal
        );
    }
}

#[test]
fn a_derived_diffuse_requested_as_bc3_with_remove_writes_marked_bc1() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    dirt(&inputs, false);
    let (p, events) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), |req, derive| {
        if derive.is_some() {
            req.overrides.extend([
                parse_set("subtype:landscape_diffuse.format=bc3").unwrap(),
                parse_set("subtype:landscape_diffuse.alpha.policy=remove").unwrap(),
            ]);
        }
    });
    let key = "textures/landscape/dirt.dds";
    let j = out_job(&p, key).unwrap();
    assert!(j.derive.is_some());
    assert_eq!(j.profile.format, Format::Bc1);
    assert_eq!(j.profile.format_requested, Some(Format::Bc3));
    assert_eq!(
        j.warnings
            .iter()
            .filter(|w| w.code == Code::FmtBc3AsBc1)
            .count(),
        1
    );
    let out = p.request.output_root.clone();
    let s = Engine::new()
        .unwrap()
        .run(
            p,
            &Reporter::new(Arc::new(NullSink), "derive"),
            &CancelToken::default(),
        )
        .unwrap();
    assert_eq!(s.converted, 2);
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(&e.kind, EventKind::Warning(w) if w.code == Code::FmtBc3AsBc1))
            .count(),
        1
    );
    let dds = read_dds(&std::fs::read(out.join(key)).unwrap()).unwrap();
    assert_eq!(dds.format, engine::dds::DdsPixelFormat::Bc1 { srgb: false });
}

/// Note IP2 (T1-R2-02): a `color.tag` that matches only the derived output's own folded path is the destination's
/// own choice, even beside an inherited BC6H format dropped from the source: it keeps its CFG-INVALID.
#[test]
fn a_tag_aimed_at_the_vanilla_output_alone_keeps_its_diagnostic() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    steel(&inputs, "textures/pbr/arm", Some([128, 0, 255, 255]), false);
    steel_albedo_16(&inputs);
    std::fs::write(
        inputs.join("sdc.toml"),
        "[files.\"textures/pbr/arm/steel.png\"]\nformat = \"bc6h_uf16\"\ncolor.tag = \"n/a\"\n",
    )
    .unwrap();
    let tweak = |r: &mut BatchRequest, d: Option<&mut DeriveRequest>| {
        if d.is_some() {
            r.overrides = vec![parse_set("file:textures/arm/steel.png.color.tag=n/a").unwrap()];
        }
    };
    let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), tweak);
    let diffuse = out_job(&p, "textures/arm/steel.dds").expect("the derived diffuse");
    assert_eq!(
        diffuse.profile.format,
        Format::Bc7,
        "{:?}",
        diffuse.warnings
    );
    assert!(has(diffuse, Code::CfgInvalid), "{:?}", diffuse.warnings);
}

/// The same tag in a real Also export: the Vanilla diffuse fails and isn't written, its `_n` and the PBR files are.
#[test]
fn a_tag_aimed_at_the_vanilla_output_alone_writes_no_vanilla_file() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in/Mod");
    steel(&inputs, "textures/pbr/arm", Some([128, 0, 255, 255]), false);
    steel_albedo_16(&inputs);
    let toml = "[export]\nalso = [\"vanilla\"]\n[files.\"textures/pbr/arm/steel.png\"]\nformat = \"bc6h_uf16\"\ncolor.tag = \"n/a\"\n";
    std::fs::write(inputs.join("sdc.toml"), toml).unwrap();
    let out = d.path().join("out");
    let mut req = request(&inputs, &out, Target::Cs);
    req.overrides = vec![parse_set("file:textures/arm/steel.png.color.tag=n/a").unwrap()];
    let e = Engine::new().unwrap();
    let spec = engine::also::AlsoSpec {
        cfg: e.check(req.clone()).unwrap().export(),
        location: out.clone(),
        scanned: false,
        pbr_only: Default::default(),
    };
    let sink = Arc::new(VecSink::default());
    let cache = AnalysisCache::default();
    let s = engine::also::run_also(
        &e,
        &cache,
        req,
        &spec,
        sink.clone(),
        &CancelToken::default(),
    );
    let s = s.unwrap();
    let all = s.combined();
    assert_eq!((all.failed, s.error), (1, None), "{:?}", all.unmade);
    let key = "Mod Vanilla/textures/arm/steel.dds";
    let said = sink.take().iter().any(|e| {
        e.job
            .as_deref()
            .is_some_and(|j| j.eq_ignore_ascii_case(key))
            && matches!(&e.kind, EventKind::Warning(w) if w.code == Code::CfgInvalid)
    });
    assert!(said, "CFG-INVALID on {key}");
    assert!(!out.join(key).exists());
    for written in [
        "Mod Vanilla/textures/arm/steel_n.dds",
        "Mod PBR/textures/pbr/arm/steel.dds",
    ] {
        assert!(out.join(written).is_file(), "{written}");
    }
}

/// Note NR5 (Q7): a derived `landscape_diffuse` is never blocked by an inherited value. IP2 decides the drop while it
/// layers, before the alpha policy is known, so a source's `bc1` is dropped whether or not `remove` follows.
#[test]
fn a_derived_landscape_diffuse_still_drops_a_source_bc1() {
    for remove in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let inputs = d.path().join("in");
        landscape_in(&inputs, "textures/pbr/landscape", "dirt", false);
        std::fs::write(
            inputs.join("sdc.toml"),
            "[files.\"textures/pbr/landscape/dirt.png\"]\nsubtype = \"pbr_albedo\"\nformat = \"bc1\"\n",
        )
        .unwrap();
        let (cs, _) = plan(request(&inputs, &d.path().join("pbr"), Target::Cs));
        let own = out_job(&cs, "textures/pbr/landscape/dirt.dds").expect("the albedo");
        assert_eq!(own.profile.format, Format::Bc1, "{:?}", own.warnings);
        assert_eq!(own.profile.subtype, Subtype::PbrAlbedo);
        let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), |r, derive| {
            if derive.is_some() && remove {
                r.overrides
                    .push(parse_set("subtype:landscape_diffuse.alpha.policy=remove").unwrap());
            }
        });
        let j = out_job(&p, "textures/landscape/dirt.dds").expect("the derived diffuse");
        assert_eq!(j.profile.subtype, Subtype::LandscapeDiffuse);
        assert_eq!(
            (j.profile.format, j.status.clone()),
            (Format::Bc7, JobStatus::Ready),
            "remove {remove}: {:?}",
            j.warnings
        );
    }
}

fn inherit_notes(j: &ResolvedJob) -> Vec<&engine::codes::Warning> {
    j.warnings
        .iter()
        .filter(|w| w.code == Code::CfgInheritDropped)
        .collect()
}

/// Note NR8: a per-file format the derived job's own type forbids is dropped, and the job says so once, naming the
/// field, the value and where it was set.
#[test]
fn a_dropped_source_format_is_reported_once() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    steel(&inputs, "textures/pbr/arm", Some([128, 0, 255, 255]), false);
    std::fs::write(
        inputs.join("sdc.toml"),
        "[files.\"textures/pbr/arm/steel_n.png\"]\nformat = \"bc5\"\n",
    )
    .unwrap();
    let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), no_tweak);
    let twin = out_job(&p, "textures/arm/steel_n.dds").expect("the legacy_n");
    assert_eq!(
        (twin.profile.format, twin.status.clone()),
        (Format::Bc7, JobStatus::Ready),
        "{:?}",
        twin.warnings
    );
    let notes = inherit_notes(twin);
    assert_eq!(notes.len(), 1, "{:?}", twin.warnings);
    let data = &notes[0].data;
    assert_eq!(data["field"], "format");
    assert_eq!(data["value"], "bc5");
    assert_eq!(data["from"], "project_file");
    assert_eq!(
        notes[0].message,
        "`format = bc5` from the texture's own [files] entry is not carried to this output"
    );
}

/// Note NR8 guard: a source format this job's type allows is inherited, with no note. Mutation: emit on every
/// from-source entry.
#[test]
fn an_allowed_source_format_is_inherited_silently() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    steel(&inputs, "textures/pbr/arm", Some([128, 0, 255, 255]), false);
    std::fs::write(
        inputs.join("sdc.toml"),
        "[files.\"textures/pbr/arm/steel_n.png\"]\nformat = \"bc7\"\n",
    )
    .unwrap();
    let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), no_tweak);
    let twin = out_job(&p, "textures/arm/steel_n.dds").expect("the legacy_n");
    assert_eq!(twin.profile.format, Format::Bc7, "{:?}", twin.warnings);
    assert!(inherit_notes(twin).is_empty(), "{:?}", twin.warnings);
}

/// Note NR8: the tag that goes with a dropped BC6H is a second note, one per field.
#[test]
fn a_dropped_bc6h_tag_is_reported() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    steel(&inputs, "textures/pbr/arm", Some([128, 0, 255, 255]), false);
    steel_albedo_16(&inputs);
    std::fs::write(
        inputs.join("sdc.toml"),
        "[files.\"textures/pbr/arm/steel.png\"]\nformat = \"bc6h_uf16\"\ncolor.tag = \"n/a\"\n",
    )
    .unwrap();
    let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), no_tweak);
    let diffuse = out_job(&p, "textures/arm/steel.dds").expect("the derived diffuse");
    let mut fields: Vec<String> = inherit_notes(diffuse)
        .iter()
        .map(|w| w.data["field"].as_str().unwrap().into())
        .collect();
    fields.sort();
    assert_eq!(fields, ["color.tag", "format"], "{:?}", diffuse.warnings);
}

/// Note NR8 (Note NR5, Q7): a derived `landscape_diffuse` drops a source's `bc1` and says so, and stays Ready.
#[test]
fn a_derived_landscape_diffuse_reports_its_dropped_bc1() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    landscape_in(&inputs, "textures/pbr/landscape", "dirt", false);
    std::fs::write(
        inputs.join("sdc.toml"),
        "[files.\"textures/pbr/landscape/dirt.png\"]\nsubtype = \"pbr_albedo\"\nformat = \"bc1\"\n",
    )
    .unwrap();
    let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), no_tweak);
    let j = out_job(&p, "textures/landscape/dirt.dds").expect("the derived diffuse");
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    let notes = inherit_notes(j);
    assert_eq!(notes.len(), 1, "{:?}", j.warnings);
    assert_eq!(notes[0].data["value"], "bc1");
}

/// Backlog B42: a height many landscape sets share is looked up among its owners for a packed job, not walked.
#[test]
fn a_shared_landscape_height_is_looked_up_not_walked() {
    use engine::visits::{self, Row};
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    for n in 0..4 {
        landscape(&inputs, &format!("dirt{n}"), false);
    }
    let height = "textures/landscape/dirt0_height.png";
    png(&inputs.join(height), 16, 16, [100, 100, 100, 255]);
    let lend = |r: &mut BatchRequest, _: Option<&mut DeriveRequest>| {
        r.set_edits = (1..4)
            .map(|n| engine::sets::SetEdit::Share {
                file: height.into(),
                to: format!("textures/landscape/dirt{n}"),
            })
            .collect();
    };
    visits::reset();
    let (p, _) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), lend);
    let packed = (p.jobs.iter())
        .filter(|j| {
            j.pack
                .as_ref()
                .is_some_and(|k| k.kind == RecipeKind::Parallax)
        })
        .count() as u64;
    assert_eq!(packed, 4, "guard: each set packs the height");
    // One entry each time, for the few times a job is asked about: walking the four owners examines far more.
    let seen = visits::get(Row::HeightOwners);
    assert!(seen > 0 && seen <= 4 * packed, "{seen}");
}

#[test]
fn also_clash_unchanged_paths_keep_duplicate_reports() {
    unchanged_duplicates(false);
}

#[test]
fn also_clash_an_unrelated_prefix_keeps_duplicate_reports() {
    unchanged_duplicates(true);
}

fn unchanged_duplicates(prefix: bool) {
    let (_d, inputs, loc) = also_support::project(|root| {
        also_support::steel(root);
        png(
            &root.join("textures/pbr/arm/steel_normal.png"),
            16,
            16,
            [165, 115, 240, 255],
        );
    });
    let mut req = request(&inputs, &loc, Target::Cs);
    let mut spec = also_support::spec(&loc, &[engine::presets::AlsoTarget::Vanilla]);
    if prefix {
        also_support::dirt(&inputs);
        let key = engine::sets::OutputKey::File("textures/landscape/dirt_n.png".into());
        req.output_paths
            .insert(key.clone(), "textures/pbr/landscape/dirt_n.dds".into());
        spec.pbr_only.insert(key, None);
    }
    let (result, events) = also_support::also(req, &spec);
    assert!(result.unwrap().error.is_none());
    let mut duplicates = events
        .iter()
        .filter(|e| {
            matches!(
                e.kind,
                EventKind::FileSkipped {
                    code: Some(Code::InDuplicate),
                    ..
                }
            )
        })
        .map(|e| e.job.as_deref().unwrap())
        .collect::<Vec<_>>();
    duplicates.sort();
    let pbr = "textures/pbr/arm/steel_n.dds";
    let vanilla = "Mod Vanilla/textures/pbr/arm/steel_n.dds";
    assert_eq!(duplicates, [vanilla, vanilla, pbr, pbr]);
}

/// Without a stored name, removing just the automatic PBR prefix restores the source name.
/// The moved normal and its old set's own normal then have the same canonical output.
#[test]
fn also_clash_without_a_stored_name() {
    use engine::sets::{OutputKey, SetEdit};
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("Mod");
    let dir = inputs.join("textures/wall");
    png(&dir.join("brick_n.png"), 16, 16, [167, 89, 235, 255]);
    png(&dir.join("brick_normal.png"), 16, 16, [128, 128, 255, 255]);
    png(&dir.join("stone_rmaos.png"), 16, 16, [128, 0, 217, 255]);
    let moved = "textures/wall/brick_normal.png";
    let key = OutputKey::File(moved.into());
    let mut req = request(&inputs, &d.path().join("out"), Target::Cs);
    req.overrides = vec![
        parse_set("file:**/brick_normal.png.subtype=pbr_normal").unwrap(),
        parse_set("file:**/brick_n.png.subtype=normal").unwrap(),
    ];
    req.set_edits.push(SetEdit::Move {
        file: moved.into(),
        to: "textures/wall/stone".into(),
    });
    req.set_shaders
        .insert("textures/wall/stone".into(), Shader::Pbr.into());
    req.set_shaders
        .insert("textures/wall/brick".into(), Shader::Default.into());
    let (main, _) = plan(req.clone());
    assert_eq!(
        main.skipped
            .iter()
            .filter(|s| s.code == Some(Code::InDuplicate))
            .count(),
        2
    );
    req.output_paths
        .insert(key.clone(), "textures/pbr/wall/stone_n.dds".into());
    let mut spec = also_support::spec(d.path(), also_support::BOTH);
    spec.pbr_only.insert(key, None);
    let (result, events) = also_support::also(req, &spec);
    assert!(result.unwrap().error.is_none());
    let codes = event_codes(&events);
    assert!(codes.contains(&Code::DerivePathConflict), "{codes:?}");
    assert!(!events.iter().any(|e| matches!(
        e.kind,
        EventKind::FileSkipped {
            code: Some(Code::InDuplicate),
            ..
        }
    )));
    let bytes =
        |folder| std::fs::read(d.path().join(folder).join("textures/wall/brick_n.dds")).unwrap();
    assert!(bytes("Mod PBR") == bytes("Mod Vanilla"));
}

#[test]
fn refused_unfolded_set_has_its_own_failure_key() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    for dir in ["textures/pbr/weapons", "textures/weapons"] {
        steel(&inputs, dir, Some([100, 200, 250, 255]), false);
    }
    let (summary, events) = plan_and_run(DeriveMode::Vanilla, &inputs, d.path(), |r, _| {
        r.set_shaders
            .insert("textures/weapons/steel".into(), Shader::Pbr.into());
    });
    let mut done = BTreeSet::new();
    let mut failed = BTreeSet::new();
    for e in events {
        match e.kind {
            EventKind::FileDone { .. } => {
                done.insert(e.job.unwrap());
            }
            EventKind::FileFailed { .. } => {
                failed.insert(e.job.unwrap());
            }
            _ => {}
        }
    }
    assert!(done.contains("textures/weapons/steel.dds"), "{done:?}");
    assert_eq!(summary.failed, 2);
    assert_eq!(failed.len(), 2);
    assert!(failed.is_disjoint(&done), "{failed:?} vs {done:?}");
}

fn diffuse_mip0(path: &Path) -> Vec<[u8; 4]> {
    let f = read_dds(&std::fs::read(path).unwrap()).unwrap();
    let (w, h, r) = f.levels[0].clone();
    assert_eq!((w, h), (16, 16));
    let Decoded::Ldr(px) = decode_level(f.format, w, h, &f.data[r]).unwrap() else {
        panic!("LDR expected")
    };
    px
}

#[test]
fn float_albedo_clamps_before_enlargement() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    let dir = inputs.join("textures/pbr/arm");
    for stem in ["iron", "steel"] {
        png(
            &dir.join(format!("{stem}_rmaos.png")),
            16,
            16,
            [90, 31, 128, 255],
        );
    }
    let color = |x, y| {
        [
            if x < 4 { 255u8 } else { 117 },
            if y < 4 { 0 } else { 187 },
            83,
        ]
    };
    ImageBuffer::from_fn(8, 8, |x, y| image::Rgb(color(x, y)))
        .save(dir.join("steel.png"))
        .unwrap();
    image::DynamicImage::ImageRgb32F(ImageBuffer::from_fn(8, 8, |x, y| {
        let [r, g, b] = color(x, y).map(|c| engine::ops::srgb_to_linear(f32::from(c) / 255.0));
        image::Rgb([if x < 4 { 4.0 } else { r }, if y < 4 { -0.2 } else { g }, b])
    }))
    .save(dir.join("iron.exr"))
    .unwrap();
    for mode in [DeriveMode::Vanilla, DeriveMode::Cm] {
        let (s, _) = plan_and_run(mode, &inputs, d.path(), |r, derive| {
            if let Some(d) = derive {
                d.params.keep_metal_brightness = true;
                r.overrides.push(parse_set("format=rgba8").unwrap());
            }
        });
        assert_eq!(s.failed, 0);
        let out = d.path().join("vanilla/textures/arm");
        let png = diffuse_mip0(&out.join("steel.dds"));
        let exr = diffuse_mip0(&out.join("iron.dds"));
        let delta = [0, 1, 2].map(|i| {
            png.iter()
                .zip(&exr)
                .map(|(a, b)| a[i].abs_diff(b[i]))
                .max()
                .unwrap()
        });
        assert!(delta.iter().all(|&n| n <= 1), "{mode:?}: {delta:?}");
    }
}

#[test]
fn float_albedo_reports_nan_and_infinities() {
    let d = tempfile::tempdir().unwrap();
    let inputs = d.path().join("in");
    let dir = inputs.join("textures/pbr/arm");
    png(&dir.join("iron_rmaos.png"), 16, 16, [90, 31, 128, 255]);
    image::DynamicImage::ImageRgb32F(ImageBuffer::from_fn(16, 16, |x, y| {
        image::Rgb(if (x, y) == (2, 5) {
            [f32::NAN, f32::INFINITY, f32::NEG_INFINITY]
        } else {
            [0.2, 0.3, 0.4]
        })
    }))
    .save(dir.join("iron.exr"))
    .unwrap();
    let (_, events) = cs_then(DeriveMode::Vanilla, &inputs, d.path(), |_, _| {});
    let samples: Vec<_> = events
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::Warning(w) if w.code == Code::InNonfinite => w.data["samples"].as_u64(),
            _ => None,
        })
        .collect();
    assert_eq!(samples, [3]);
}

#[test]
fn float_albedo_matches_png_and_only_its_legacy_recipe_is_stale() {
    use engine::manifest::{sha256_file, Manifest, ManifestRecord};
    use engine::ops::srgb_to_linear;
    let mut differences = vec![];
    let mut rewrites = vec![];
    for mode in [DeriveMode::Vanilla, DeriveMode::Cm] {
        let d = tempfile::tempdir().unwrap();
        let inputs = d.path().join("in");
        let dir = inputs.join("textures/pbr/arm");
        let rgb = [128u8, 83, 192];
        png(
            &dir.join("steel.png"),
            16,
            16,
            [rgb[0], rgb[1], rgb[2], 255],
        );
        let linear = rgb.map(|c| srgb_to_linear(f32::from(c) / 255.0));
        image::DynamicImage::ImageRgb32F(ImageBuffer::from_pixel(16, 16, image::Rgb(linear)))
            .save(dir.join("iron.exr"))
            .unwrap();
        for stem in ["steel", "iron"] {
            png(
                &dir.join(format!("{stem}_rmaos.png")),
                16,
                16,
                [90, 208, 201, 255],
            );
        }
        let run = || {
            plan_and_run(mode, &inputs, d.path(), |r, derive| {
                if let Some(d) = derive {
                    d.params.keep_metal_brightness = true;
                    r.overrides.push(parse_set("format=rgba8").unwrap());
                }
            })
            .0
        };
        let out = d.path().join("vanilla");
        let png_key = "textures/arm/steel.dds";
        let exr_key = "textures/arm/iron.dds";
        let summary = run();
        assert_eq!(summary.failed, 0);
        let png_px = diffuse_mip0(&out.join(png_key));
        let exr_px = diffuse_mip0(&out.join(exr_key));
        let manifest = Manifest::at(&out);
        let records = manifest.read().unwrap();
        let identity = records[png_key].sources[0].derive.as_ref().unwrap();
        let bytes = sha256_file(&out.join(png_key)).unwrap();
        // 3.7.0, uncompressed RGBA8 so the byte pin is independent of the block encoder.
        let (old_id, old_bytes) = match mode {
            DeriveMode::Vanilla => (
                "670974213fd268ef00ebb681765d809c6b99acdf5df6d4ea7d4f1750c715b643",
                "c3f99853a48fe67759d5c61493cf27c6fa19ac3da37f9cc460627e0517a03f5f",
            ),
            DeriveMode::Cm => (
                "d4935fc3a0e5d98edb57a20fdf790f5bd62f2886de2eacf6436328c0c4ec66d0",
                "779232ea1e0e4d0901a5ca8550a430c49faf2416c004dfc22cc82789dde37dd3",
            ),
        };
        assert_eq!(identity, old_id);
        assert_eq!(bytes, old_bytes);
        assert_eq!(png_px.len(), exr_px.len());
        differences.push(
            png_px
                .iter()
                .flatten()
                .zip(exr_px.iter().flatten())
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap(),
        );
        // In 3.7.0 both albedos used the same path-independent recipe.
        for key in [png_key, exr_key] {
            let mut old: ManifestRecord = serde_json::from_value(records[key].raw.clone()).unwrap();
            old.engine_version = "3.7.0".into();
            for (source, previous) in old.sources.iter_mut().zip(&records[png_key].sources) {
                source.derive = Some(identity.clone());
                source.derive_role.clone_from(&previous.derive_role);
            }
            manifest.append(&old).unwrap();
        }
        let again = run();
        let updated = manifest.read().unwrap();
        rewrites.push((
            again.converted,
            updated[exr_key].sources[0].derive.as_ref() != Some(identity),
        ));
        assert_eq!(updated[png_key].engine_version, "3.7.0");
        assert_eq!(run().converted, 0);
    }
    assert!(
        differences.iter().all(|&n| n <= 1),
        "{differences:?}, {rewrites:?}"
    );
    assert_eq!(rewrites, [(1, true); 2]);
}

fn height_clash(
    plain: &str,
) -> (
    tempfile::TempDir,
    BatchRequest,
    engine::also::AlsoSpec,
    String,
) {
    use engine::sets::OutputKey;
    let (d, inputs, loc) = also_support::project(|root| {
        landscape(root, "stone", true);
        let dir = root.join("textures/landscape");
        png(
            &dir.join(format!("{plain}_p.png")),
            16,
            16,
            [171, 171, 171, 255],
        );
    });
    let mut req = request(&inputs, &loc, Target::Cs);
    let mut spec = also_support::spec(&loc, &[engine::presets::AlsoTarget::Vanilla]);
    req.set_shaders.insert(
        "textures/landscape/stone".into(),
        Shader::PbrLandscape.into(),
    );
    req.set_shaders.insert(
        format!("textures/landscape/{plain}"),
        Shader::Landscape.into(),
    );
    let key = OutputKey::File("textures/landscape/stone_p.png".into());
    let output = format!("textures/landscape/{plain}_p.dds");
    req.output_paths.insert(
        key.clone(),
        format!("textures/pbr/landscape/{plain}_p.dds").into(),
    );
    spec.pbr_only.insert(key, Some(output.clone().into()));
    (d, req, spec, output)
}

#[test]
fn also_clash_plain_height_wins_over_a_kept_landscape_height() {
    for plain in ["brick", "wall"] {
        let (_d, req, spec, output) = height_clash(plain);
        let loc = &spec.location;
        let (result, events) = also_support::also(req, &spec);
        assert!(result.unwrap().error.is_none());
        let pbr = std::fs::read(loc.join("Mod PBR").join(&output)).unwrap();
        let vanilla = loc.join("Mod Vanilla").join(&output);
        let skipped = events
            .iter()
            .filter_map(|e| match &e.kind {
                EventKind::FileSkipped { code, reason, .. }
                    if e.job.as_deref()?.starts_with("Mod Vanilla/") =>
                {
                    Some((e.path.as_deref()?, *code, reason))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(vanilla.exists(), "{skipped:?}");
        assert!(std::fs::read(&vanilla).unwrap() == pbr);
        assert!(
            skipped
                .iter()
                .any(|(p, code, why)| p.ends_with("stone_p.png")
                    && *code == Some(Code::DerivePathConflict)
                    && why.contains(&output)),
            "{skipped:?}"
        );
    }
}

#[test]
fn also_clash_plain_winner_reexports_as_listed() {
    use engine::inventory::{inventory, OutputState};
    use engine::publish::{path_key, sha256_hex, NotWrittenReason};
    let mut wrong = vec![];
    for change in [
        "source",
        "setting",
        "foreign",
        "approved",
        "overwrite",
        "landscape",
    ] {
        let (_d, mut req, mut spec, output) = height_clash("brick");
        let source = req.inputs[0].join("textures/landscape/brick_p.png");
        let vanilla = spec.location.join("Mod Vanilla").join(&output);
        let mut pbr = spec.location.join("Mod PBR").join(&output);
        if change == "setting" {
            // Different paths force a Vanilla encode even when the profiles match.
            let key = engine::sets::OutputKey::File("textures/landscape/brick_p.png".into());
            let other = PathBuf::from("textures/landscape/other_p.dds");
            pbr = spec.location.join("Mod PBR").join(&other);
            req.output_paths.insert(key.clone(), other);
            spec.pbr_only.insert(key, Some(output.clone().into()));
        }
        if change == "landscape" {
            std::fs::remove_file(&source).unwrap();
        }
        assert!(also_support::also(req.clone(), &spec)
            .0
            .unwrap()
            .error
            .is_none());
        let old = std::fs::read(&vanilla).unwrap();
        let foreign = b"another tool";
        match change {
            "source" | "landscape" => {
                png(&source, 32, 32, [73, 73, 73, 255]);
            }
            "setting" => req
                .overrides
                .push(parse_set("file:**/brick_p.png.format=rgba8").unwrap()),
            _ => {
                std::fs::write(&vanilla, foreign).unwrap();
                if change == "approved" {
                    let entry = (path_key(&vanilla), (vanilla.clone(), sha256_hex(foreign)));
                    req.overwrite = OverwriteScope::Approved([entry].into());
                } else if change == "overwrite" {
                    req.on_existing = OnExisting::Overwrite;
                }
            }
        }
        let before = std::fs::read(&vanilla).unwrap();
        let row = inventory(
            &Engine::new().unwrap(),
            &AnalysisCache::default(),
            req.clone(),
            Some(&spec),
            &CancelToken::default(),
        )
        .unwrap()
        .outputs
        .into_iter()
        .find(|r| r.output == vanilla && r.source == source)
        .unwrap();
        assert_eq!(row.copied_from.is_none(), change == "setting", "{change}");
        assert!(std::fs::read(&vanilla).unwrap() == before);
        let (summary, events) = also_support::also(req, &spec);
        assert!(summary.unwrap().error.is_none());
        let new = std::fs::read(pbr).unwrap();
        let disk = std::fs::read(vanilla).unwrap();
        let mut winner = events.iter().filter(|e| {
            e.path.as_ref().is_some_and(|p| p.ends_with("brick_p.png"))
                && e.job
                    .as_ref()
                    .is_some_and(|j| j.starts_with("Mod Vanilla/"))
        });
        let wrote = winner
            .clone()
            .any(|e| matches!(e.kind, EventKind::FileDone { .. }));
        let agrees = if change == "foreign" {
            row.state == OutputState::Kept(NotWrittenReason::Changed.to_string())
                && winner.any(|e| {
                    matches!(&e.kind, EventKind::FileSkipped { reason, .. }
                    if reason == &NotWrittenReason::Changed.to_string())
                })
                && !wrote
                && disk == foreign
        } else {
            let listed = match row.state {
                OutputState::WillWrite { exists: true } => true,
                OutputState::DecidedByRun(_) => row.copied_from.is_some() && change != "approved",
                _ => false,
            };
            listed
                && wrote
                && disk == new
                && disk != before
                && (matches!(change, "approved" | "overwrite") || new != old)
        };
        if !agrees {
            wrong.push((change, row.state, wrote, disk == new, new != old));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn also_clash_plain_failure_ends_the_kept_height_once() {
    let (_d, req, spec, _) = height_clash("brick");
    std::fs::write(
        req.inputs[0].join("textures/landscape/brick_p.png"),
        b"broken",
    )
    .unwrap();
    let (_, events) = also_support::also(req, &spec);
    let vanilla = |name: &str| {
        events
            .iter()
            .filter(|e| {
                e.job
                    .as_ref()
                    .is_some_and(|j| j.starts_with("Mod Vanilla/"))
                    && e.path.as_ref().is_some_and(|p| p.ends_with(name))
            })
            .map(|e| &e.kind)
            .collect::<Vec<_>>()
    };
    assert!(vanilla("brick_p.png")
        .iter()
        .any(|e| matches!(e, EventKind::FileFailed { .. })));
    assert!(spec
        .location
        .join("Mod Vanilla/textures/landscape/stone.dds")
        .exists());
    let ends: Vec<_> = vanilla("stone_p.png")
        .into_iter()
        .filter(|k| {
            matches!(
                k,
                EventKind::FileDone { .. }
                    | EventKind::FileFailed { .. }
                    | EventKind::FileSkipped { .. }
            )
        })
        .collect();
    assert!(
        matches!(
            ends.as_slice(),
            [EventKind::FileSkipped {
                code: Some(Code::DerivePathConflict),
                ..
            }]
        ),
        "{ends:?}"
    );
}
