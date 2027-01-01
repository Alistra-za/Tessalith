//! M6 Track A (DECISIONS Note S): shader choice, fallback and set warnings at plan level.
use engine::api::*;
use engine::codes::Code;
use engine::config::{AlphaPolicy, Target};
use engine::events::*;
use engine::overrides::{parse_set, Scope};
use engine::policy::AcceptSuggestions;
use engine::shader::{Shader, ShaderOrigin};
use image::{ImageBuffer, Rgb, Rgba};
use std::path::Path;
use std::sync::Arc;

fn put_rgb(dir: &Path, rel: &str, px: [u8; 3]) {
    let p = dir.join("in").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(16, 16, |_, _| Rgb(px))
        .save(p)
        .unwrap();
}

fn plan(dir: &Path, t: Target, sets: &[&str], gui: &[(&str, Shader)]) -> (Plan, Vec<EngineEvent>) {
    plan_with(dir, t, sets, gui, &[])
}

/// `plan` with mesh votes (S-shader-10): `shader::mesh_key` → the shaders the meshes report.
fn plan_with(
    dir: &Path,
    t: Target,
    sets: &[&str],
    gui: &[(&str, Shader)],
    mesh: &[(&str, Vec<Shader>)],
) -> (Plan, Vec<EngineEvent>) {
    let mut req = BatchRequest::new(vec![dir.join("in")], dir.join("out"), t);
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    req.overrides = sets.iter().map(|s| parse_set(s).unwrap()).collect();
    req.set_shaders = gui
        .iter()
        .map(|(k, s)| (k.to_string(), (*s).into()))
        .collect();
    req.mesh_shaders = mesh
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "shaders");
    let p = Engine::new()
        .unwrap()
        .plan(req, &rep, &CancelToken::default())
        .unwrap();
    (p, sink.take())
}

fn wall(dir: &Path) {
    put_rgb(dir, "textures/a/wall.png", [120, 90, 60]);
    put_rgb(dir, "textures/a/wall_n.png", [128, 128, 255]);
}

fn set_event<'a>(ev: &'a [EngineEvent], tail: &str) -> &'a EventKind {
    &ev.iter()
        .find(|e| {
            matches!(e.kind, EventKind::SetResolved { .. })
                && e.set.as_deref().is_some_and(|s| s.ends_with(tail))
        })
        .unwrap()
        .kind
}

#[test]
fn set_scope_parses_and_rejects_misuse() {
    let o = parse_set("set:textures/a/wall.v2.shader=hair").unwrap();
    assert_eq!(o.scope, Scope::Set("textures/a/wall.v2".into()));
    assert_eq!(o.field, "shader");
    for id in ["nope", "auto", "detail-1", "inf", "nan", "true"] {
        let flag = format!("set:wall.shader={id}");
        let choice = parse_set(&flag).unwrap();
        assert_eq!(choice.value, id);
        let mut req = BatchRequest::new(vec![], "out".into(), Target::Cs);
        req.overrides.push(choice);
        let Err(err) = Engine::new().unwrap().preflight(&req) else {
            panic!("{flag}")
        };
        let why = err.to_string();
        for word in ["unknown shader", id, "cs", "hair", "pbr"] {
            assert!(why.contains(word), "{why}");
        }
    }
    assert!(parse_set("set:wall.format=bc7")
        .unwrap_err()
        .contains("only `shader`"));
    assert!(parse_set("shader=hair").is_err());
    assert!(parse_set("file:*.png.shader=hair").is_err());
}

#[test]
fn shader_picks_keep_plain_ids_in_both_fields() {
    use engine::shader::ShaderPick;
    for id in Shader::ALL.iter().map(|s| s.id()).chain(["detail-1"]) {
        let text = serde_json::json!({"shader":id,"provenance":"set","wanted":id});
        let pick: ShaderPick = serde_json::from_value(text.clone()).unwrap();
        assert_eq!(serde_json::to_value(&pick).unwrap(), text);
    }
}

#[test]
fn auto_pick_is_reported_on_the_set() {
    let d = tempfile::tempdir().unwrap();
    wall(d.path());
    let (p, ev) = plan(d.path(), Target::Vanilla, &[], &[]);
    let pick = p.shaders.values().next().unwrap();
    assert_eq!(
        (
            pick.shader.builtin().unwrap(),
            pick.provenance.to_string().as_str()
        ),
        (Shader::Default, "auto:default")
    );
    let EventKind::SetResolved {
        shader, warnings, ..
    } = set_event(&ev, "textures/a/wall")
    else {
        unreachable!()
    };
    assert_eq!(shader.as_ref(), Some(pick));
    assert_eq!(
        warnings.iter().map(|w| w.code).collect::<Vec<_>>(),
        vec![Code::ShaderAuto]
    );
    assert!(p.jobs.iter().all(|j| j.shader.as_ref() == Some(pick)));
}

#[test]
fn explicit_via_cli_and_gui_and_cli_wins() {
    let d = tempfile::tempdir().unwrap();
    wall(d.path());
    let (p, _) = plan(
        d.path(),
        Target::Vanilla,
        &[],
        &[("textures/a/wall", Shader::Hair)],
    );
    assert_eq!(p.shaders.values().next().unwrap().shader, Shader::Hair);
    assert_eq!(
        p.shaders.values().next().unwrap().provenance,
        ShaderOrigin::Set
    );
    let (p, _) = plan(
        d.path(),
        Target::Vanilla,
        &["set:wall.shader=glow"],
        &[("textures/a/wall", Shader::Hair)],
    );
    assert_eq!(
        p.shaders.values().next().unwrap().shader,
        Shader::Glow,
        "the command line wins; a bare base matches"
    );
}

#[test]
fn unavailable_falls_back_with_a_warning() {
    let d = tempfile::tempdir().unwrap();
    wall(d.path());
    let (p, ev) = plan(
        d.path(),
        Target::Vanilla,
        &["set:textures/a/wall.shader=pbr"],
        &[],
    );
    let pick = p.shaders.values().next().unwrap();
    assert_eq!(
        (
            pick.shader.builtin().unwrap(),
            &pick.provenance,
            pick.wanted.as_ref().and_then(|s| s.builtin())
        ),
        (Shader::Default, &ShaderOrigin::Fallback, Some(Shader::Pbr))
    );
    let EventKind::SetResolved { warnings, .. } = set_event(&ev, "textures/a/wall") else {
        unreachable!()
    };
    assert_eq!(
        warnings.iter().map(|w| w.code).collect::<Vec<_>>(),
        vec![Code::ShaderUnavailable]
    );
}

#[test]
fn extra_and_missing_maps_warn_and_everything_still_converts() {
    let d = tempfile::tempdir().unwrap();
    wall(d.path());
    put_rgb(d.path(), "textures/a/wall_g.png", [200, 200, 0]);
    let (p, ev) = plan(
        d.path(),
        Target::Vanilla,
        &["set:wall.shader=parallax"],
        &[],
    );
    let EventKind::SetResolved { warnings, .. } = set_event(&ev, "textures/a/wall") else {
        unreachable!()
    };
    let codes: Vec<Code> = warnings.iter().map(|w| w.code).collect();
    assert_eq!(codes, vec![Code::ShaderExtraMap, Code::ShaderMissingMap]);
    assert_eq!(warnings[0].data["member"], "wall_g.dds");
    assert_eq!(warnings[1].data["map"], "_p");
    assert!(
        p.jobs.iter().any(|j| j.output.ends_with("wall_g.dds")),
        "an extra map still converts"
    );
    assert!(
        !p.jobs.iter().any(|j| j.output.ends_with("wall_p.dds")),
        "nothing is generated"
    );
}

#[test]
fn an_unmatched_set_id_is_stale_not_fatal() {
    let d = tempfile::tempdir().unwrap();
    wall(d.path());
    let (_, ev) = plan(
        d.path(),
        Target::Vanilla,
        &["set:nothing/here.shader=hair"],
        &[],
    );
    let stale: Vec<_> = ev
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::Warning(w) if w.code == Code::SetEditStale => Some(w.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(stale.len(), 1);
    assert_eq!(stale[0].data["set"], "nothing/here");
}

#[test]
fn switching_mode_re_resolves() {
    let d = tempfile::tempdir().unwrap();
    wall(d.path());
    put_rgb(d.path(), "textures/a/wall_rmaos.png", [128, 0, 255]);
    let (cs, _) = plan(d.path(), Target::Cs, &[], &[]);
    assert_eq!(cs.shaders.values().next().unwrap().shader, Shader::Pbr);
    let (va, _) = plan(d.path(), Target::Vanilla, &[], &[]);
    assert_eq!(
        va.shaders.values().next().unwrap().provenance,
        ShaderOrigin::Fallback
    );
}

// Controller override (task-4-override.md): `_p` beats a mesh majority, so this uses `_g`.
#[test]
fn meshes_pick_the_shader_unless_a_patchable_map_a_pbr_member_or_a_choice_says_otherwise() {
    let d = tempfile::tempdir().unwrap();
    wall(d.path());
    put_rgb(d.path(), "textures/a/wall_g.png", [128, 128, 128]);
    let hair = [("textures/a/wall", vec![Shader::Hair, Shader::Hair])];
    let (p, ev) = plan_with(d.path(), Target::Vanilla, &[], &[], &hair);
    let pick = p.shaders.values().next().unwrap();
    assert_eq!(
        (
            pick.shader.builtin().unwrap(),
            pick.provenance.to_string().as_str()
        ),
        (Shader::Hair, "auto:mesh")
    );
    let EventKind::SetResolved { warnings, .. } = set_event(&ev, "textures/a/wall") else {
        unreachable!()
    };
    assert_eq!(warnings[0].code, Code::ShaderAuto);
    assert_eq!(warnings[0].data["rule"], "mesh");
    // A key for another texture is no evidence: `_g` decides.
    let (p, _) = plan_with(
        d.path(),
        Target::Vanilla,
        &[],
        &[],
        &[("textures/a/other", vec![Shader::Hair])],
    );
    assert_eq!(p.shaders.values().next().unwrap().shader, Shader::Glow);
    // The explicit choice still wins.
    let (p, _) = plan_with(
        d.path(),
        Target::Vanilla,
        &["set:wall.shader=parallax"],
        &[],
        &hair,
    );
    assert_eq!(p.shaders.values().next().unwrap().shader, Shader::Parallax);
    // A `_p` member beats the mesh: PGPatcher patches the mesh to parallax.
    put_rgb(d.path(), "textures/a/wall_p.png", [128, 128, 128]);
    let (p, _) = plan_with(d.path(), Target::Vanilla, &[], &[], &hair);
    assert_eq!(
        p.shaders.values().next().unwrap().provenance.to_string(),
        "auto:p"
    );
    // A PBR member wins over a Default mesh: the shipped mesh is not patched by PGPatcher yet.
    put_rgb(d.path(), "textures/a/wall_rmaos.png", [128, 0, 255]);
    let (p, _) = plan_with(
        d.path(),
        Target::Cs,
        &[],
        &[],
        &[("textures/a/wall", vec![Shader::Default])],
    );
    assert_eq!(
        p.shaders.values().next().unwrap().provenance.to_string(),
        "auto:pbr"
    );
}

fn put_rgba(dir: &Path, rel: &str, f: impl Fn(u32, u32) -> [u8; 4]) {
    let p = dir.join("in").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(16, 16, |x, y| Rgba(f(x, y)))
        .save(p)
        .unwrap();
}
fn job<'a>(p: &'a Plan, tail: &str) -> &'a engine::policy::ResolvedJob {
    p.jobs
        .iter()
        .find(|j| {
            j.output
                .to_string_lossy()
                .replace('\\', "/")
                .ends_with(tail)
        })
        .unwrap_or_else(|| panic!("no job {tail}"))
}
fn prov(j: &engine::policy::ResolvedJob, f: &str) -> String {
    j.provenance[f].to_string()
}

#[test]
fn hair_diffuse_is_cutout_blend_with_coverage() {
    let d = tempfile::tempdir().unwrap();
    put_rgba(d.path(), "textures/hair/braid.png", |x, _| {
        [90, 60, 30, if x < 8 { 255 } else { 0 }]
    });
    put_rgb(d.path(), "textures/hair/braid_n.png", [128, 128, 255]);
    let (p, _) = plan(d.path(), Target::Vanilla, &[], &[]);
    let j = job(&p, "braid.dds");
    assert_eq!(
        serde_json::to_value(j.profile.alpha.policy).unwrap(),
        "cutout_blend"
    );
    assert_eq!(serde_json::to_value(j.profile.mips.coverage).unwrap(), "on");
    assert_eq!(prov(j, "alpha.policy"), "shader:hair");
    // The shader answered the alpha meaning, whatever else the job waits for.
    if let engine::policy::JobStatus::Unresolved { needs, .. } = &j.status {
        assert!(
            !needs.contains(&engine::policy::Need::AlphaMeaning),
            "{needs:?}"
        );
    }
}

/// Task 4's 6c re-resolve is what applies the pick: an explicit `--set set:wall.shader=hair` changes the member's
/// profile, and without it the same files keep the built-in policy.
#[test]
fn the_set_pick_changes_a_members_profile_through_the_re_resolve() {
    let make = || {
        let d = tempfile::tempdir().unwrap();
        put_rgba(d.path(), "textures/a/wall.png", |x, _| {
            [90, 60, 30, (x * 16) as u8]
        });
        put_rgb(d.path(), "textures/a/wall_n.png", [128, 128, 255]);
        d
    };
    let d = make();
    let (p, _) = plan(d.path(), Target::Vanilla, &["set:wall.shader=hair"], &[]);
    let j = job(&p, "wall.dds");
    assert_eq!(prov(j, "alpha.policy"), "shader:hair");
    assert_eq!(
        serde_json::to_value(j.profile.alpha.policy).unwrap(),
        "cutout_blend"
    );
    let d = make();
    let (p, _) = plan(d.path(), Target::Vanilla, &[], &[]);
    assert_ne!(prov(job(&p, "wall.dds"), "alpha.policy"), "shader:hair");
}

#[test]
fn hair_without_alpha_keeps_remove() {
    let d = tempfile::tempdir().unwrap();
    put_rgb(d.path(), "textures/hair/braid.png", [90, 60, 30]);
    let (p, _) = plan(d.path(), Target::Vanilla, &[], &[]);
    let j = job(&p, "braid.dds");
    assert_eq!(
        serde_json::to_value(j.profile.alpha.policy).unwrap(),
        "remove"
    );
    assert_eq!(prov(j, "alpha.policy"), "analysis");
}

#[test]
fn eye_n_is_model_space() {
    let d = tempfile::tempdir().unwrap();
    put_rgb(d.path(), "textures/eyes/eye.png", [90, 60, 30]);
    put_rgb(d.path(), "textures/eyes/eye_n.png", [128, 128, 255]);
    let (p, _) = plan(d.path(), Target::Vanilla, &[], &[]);
    assert_eq!(job(&p, "eye_n.dds").profile.subtype.id(), "msn");
    // Explicit choice: decided with shader provenance.
    let d = tempfile::tempdir().unwrap();
    wall(d.path());
    let (p, _) = plan(d.path(), Target::Vanilla, &["set:wall.shader=eye"], &[]);
    let n = job(&p, "wall_n.dds");
    assert_eq!(
        (n.profile.subtype.id(), prov(n, "subtype").as_str()),
        ("msn", "shader:eye")
    );
}

#[test]
fn explicit_landscape_makes_the_diffuse_landscape_diffuse() {
    let d = tempfile::tempdir().unwrap();
    wall(d.path());
    let (p, _) = plan(
        d.path(),
        Target::Vanilla,
        &["set:wall.shader=landscape"],
        &[],
    );
    assert_eq!(
        job(&p, "wall.dds").profile.subtype.id(),
        "landscape_diffuse"
    );
}

#[test]
fn multilayer_diffuse_keeps_alpha() {
    let d = tempfile::tempdir().unwrap();
    put_rgba(d.path(), "textures/a/glass.png", |x, _| {
        [90, 90, 90, (x * 16) as u8]
    });
    put_rgb(d.path(), "textures/a/glass_n.png", [128, 128, 255]);
    put_rgb(d.path(), "textures/a/glass_i.png", [40, 40, 90]);
    let (p, _) = plan(d.path(), Target::Vanilla, &[], &[]);
    let j = job(&p, "glass.dds");
    assert_eq!(
        serde_json::to_value(j.profile.alpha.policy).unwrap(),
        "data"
    );
    assert_eq!(prov(j, "alpha.policy"), "shader:multilayer");
}

#[test]
fn env_m_and_parallax_p_are_bc4_by_shader() {
    let d = tempfile::tempdir().unwrap();
    wall(d.path());
    put_rgb(d.path(), "textures/a/wall_m.png", [200, 200, 200]);
    let (p, _) = plan(d.path(), Target::Vanilla, &[], &[]);
    let m = job(&p, "wall_m.dds");
    assert_eq!(
        (
            serde_json::to_value(m.profile.format).unwrap(),
            prov(m, "format")
        ),
        ("bc4".into(), "shader:envmap".to_string())
    );
    let d = tempfile::tempdir().unwrap();
    wall(d.path());
    put_rgb(d.path(), "textures/a/wall_p.png", [128, 128, 128]);
    let (p, _) = plan(d.path(), Target::Cs, &[], &[]);
    let h = job(&p, "wall_p.dds");
    assert_eq!(
        (
            serde_json::to_value(h.profile.format).unwrap(),
            prov(h, "format")
        ),
        ("bc4".into(), "shader:parallax".to_string())
    );
}

#[test]
fn explicit_layers_beat_the_shader_default() {
    let d = tempfile::tempdir().unwrap();
    wall(d.path());
    put_rgb(d.path(), "textures/a/wall_p.png", [128, 128, 128]);
    // --set format
    let (p, _) = plan(
        d.path(),
        Target::Cs,
        &["file:**/wall_p.png.format=bc7"],
        &[],
    );
    let h = job(&p, "wall_p.dds");
    assert_eq!(
        (
            serde_json::to_value(h.profile.format).unwrap(),
            prov(h, "format")
        ),
        ("bc7".into(), "user".to_string())
    );
    // a project config [subtypes.height] table
    std::fs::write(
        d.path().join("in/sdc.toml"),
        "[subtypes.height]\nformat = \"bc7\"\n",
    )
    .unwrap();
    let (p, _) = plan(d.path(), Target::Cs, &[], &[]);
    assert_eq!(prov(job(&p, "wall_p.dds"), "format"), "project_config");
    // a rule that names the sub-type beats the eye sub-type effect
    std::fs::write(
        d.path().join("in/sdc.toml"),
        "[[rules]]\nmatch = { glob = \"**/wall_n.png\" }\nsubtype = \"normal\"\n",
    )
    .unwrap();
    let (p, _) = plan(d.path(), Target::Cs, &["set:wall.shader=eye"], &[]);
    assert_eq!(job(&p, "wall_n.dds").profile.subtype.id(), "normal");
}

/// S-mips-0 / S-mips-13 (Track C), Note NQ1: the hair `cutout` keeps an unscoped Kaiser (not a fallback, no notice)
/// and bars Mitchell: unscoped, Mitchell falls back to box with CFG-FILTER-IGNORED (Info); file-scoped, it stays and
/// is CFG-INVALID.
#[test]
fn hair_cutout_and_a_non_box_filter() {
    let soft = |x: u32, _| [90, 60, 30, (x * 16) as u8];
    let d = tempfile::tempdir().unwrap();
    put_rgba(d.path(), "textures/hair/braid.png", soft);
    let (p, _) = plan(d.path(), Target::Vanilla, &["mips.filter=kaiser"], &[]);
    let j = job(&p, "braid.dds");
    assert_eq!(prov(j, "alpha.policy"), "shader:hair");
    assert_eq!(
        serde_json::to_value(j.profile.mips.filter).unwrap(),
        "kaiser"
    );
    assert_ne!(prov(j, "mips.filter"), "fallback");
    assert!(
        !j.warnings.iter().any(|w| w.code == Code::CfgFilterIgnored),
        "{:?}",
        j.warnings
    );
    let (p, _) = plan(d.path(), Target::Vanilla, &["mips.filter=mitchell"], &[]);
    let j = job(&p, "braid.dds");
    assert_eq!(
        (
            serde_json::to_value(j.profile.mips.filter).unwrap(),
            prov(j, "mips.filter")
        ),
        ("box".into(), "fallback".to_string())
    );
    assert!(
        j.warnings.iter().any(|w| w.code == Code::CfgFilterIgnored),
        "{:?}",
        j.warnings
    );
    let (p, _) = plan(
        d.path(),
        Target::Vanilla,
        &["file:**/braid.png.mips.filter=mitchell"],
        &[],
    );
    let j = job(&p, "braid.dds");
    assert!(
        j.warnings.iter().any(|w| w.code == Code::CfgInvalid),
        "{:?}",
        j.warnings
    );
}

#[test]
fn shader_provenance_round_trips_and_orders() {
    use engine::presets::Provenance;
    assert_eq!(Provenance::Shader("hair".into()).to_string(), "shader:hair");
    assert_eq!(
        "shader:hair".parse::<Provenance>().unwrap(),
        Provenance::Shader("hair".into())
    );
    assert!(Provenance::Shader(String::new()) < Provenance::Suffix(String::new()));
    assert!(Provenance::Shader(String::new()) > Provenance::AnalysisFact(String::new()));
}

// Final review I1: a colour member that keeps its `_d` in the output name is looked up by that stem.
#[test]
fn a_suffixed_colour_member_finds_its_mesh_votes() {
    let d = tempfile::tempdir().unwrap();
    put_rgb(d.path(), "textures/a/wall_d.png", [120, 90, 60]);
    put_rgb(d.path(), "textures/a/wall_n.png", [128, 128, 255]);
    let hair = [("textures/a/wall_d", vec![Shader::Hair, Shader::Hair])];
    let (p, _) = plan_with(d.path(), Target::Vanilla, &[], &[], &hair);
    assert_eq!(
        p.shaders.values().next().unwrap().provenance.to_string(),
        "auto:mesh"
    );
}

// Final review I2: a GUI id is canonical, so a bare one names only the set at the root.
#[test]
fn a_bare_gui_id_names_only_its_own_set() {
    let d = tempfile::tempdir().unwrap();
    put_rgb(d.path(), "wall.png", [120, 90, 60]);
    put_rgb(d.path(), "sub/wall.png", [120, 90, 60]);
    let (p, _) = plan(d.path(), Target::Vanilla, &[], &[("wall", Shader::Glow)]);
    let shader = |tail: &str| {
        p.shaders
            .iter()
            .find(|(k, _)| k.ends_with(tail))
            .unwrap()
            .1
            .shader
            .clone()
    };
    assert_eq!(shader("/sub/wall"), Shader::Default);
    assert_eq!(shader("out/wall"), Shader::Glow);
}

/// Rule "landscape" (spec §4.2): a set under `textures/landscape/` picks the landscape shader, and so does one whose
/// path only has a `landscape` folder deeper in (the path-component fallback). Its members are landscape maps.
#[test]
fn landscape_is_auto_picked_by_its_folder_or_a_landscape_path_component() {
    for base in ["textures/landscape/dirt", "textures/mymod/landscape/dirt"] {
        let d = tempfile::tempdir().unwrap();
        put_rgb(d.path(), &format!("{base}.png"), [110, 90, 70]);
        put_rgb(d.path(), &format!("{base}_n.png"), [128, 128, 255]);
        let (p, ev) = plan(d.path(), Target::Vanilla, &[], &[]);
        let pick = p.shaders.values().next().unwrap();
        assert_eq!(
            (
                pick.shader.builtin().unwrap(),
                pick.provenance.to_string().as_str()
            ),
            (Shader::Landscape, "auto:landscape"),
            "{base}"
        );
        let EventKind::SetResolved { warnings, .. } = set_event(&ev, base) else {
            unreachable!()
        };
        assert_eq!(
            warnings.iter().map(|w| w.code).collect::<Vec<_>>(),
            vec![Code::ShaderAuto],
            "{base}: no extra or missing map"
        );
        assert_eq!(
            job(&p, "dirt.dds").profile.subtype.id(),
            "landscape_diffuse"
        );
        assert_eq!(
            job(&p, "dirt_n.dds").profile.subtype.id(),
            "landscape_normal"
        );
    }
}

/// S-shader-4 under `AcceptSuggestions::High`: an auto-picked shader's member sub-type is a high-confidence
/// suggestion, so the planned run decides it (provenance `suggestion`, the shader named in the reason).
#[test]
fn under_accept_high_an_auto_shader_decides_its_member_subtype() {
    let d = tempfile::tempdir().unwrap();
    put_rgb(d.path(), "textures/eyes/eye.png", [90, 60, 30]);
    put_rgb(d.path(), "textures/eyes/eye_n.png", [128, 128, 255]);
    let (p, _) = plan(d.path(), Target::Vanilla, &[], &[]);
    assert_eq!(
        p.shaders.values().next().unwrap().provenance.to_string(),
        "auto:eyes_path"
    );
    let n = job(&p, "eye_n.dds");
    assert_eq!(
        (n.profile.subtype.id(), prov(n, "subtype").as_str()),
        ("msn", "suggestion")
    );
    assert!(
        n.suggestions[0]
            .reason
            .contains("eye shader (auto:eyes_path)"),
        "{:?}",
        n.suggestions
    );
    assert!(
        !matches!(n.status, engine::policy::JobStatus::Unresolved { .. }),
        "{:?}",
        n.status
    );
}

/// Note NR3a: under a PBR Landscape pick a set's `_n` is `pbr_normal`: decided by an owner's pick, and the top
/// suggestion at High confidence under an automatic pick that decides nothing.
#[test]
fn a_pbr_landscape_normal_is_typed_pbr_normal() {
    let d = tempfile::tempdir().unwrap();
    for f in ["rock.png", "rock_n.png", "rock_rmaos.png"] {
        let px = if f == "rock_n.png" {
            [128, 128, 255]
        } else {
            [128, 90, 70]
        };
        put_rgb(d.path(), &format!("textures/landscape/{f}"), px);
    }
    let (p, _) = plan(
        d.path(),
        Target::Cs,
        &[],
        &[("textures/landscape/rock", Shader::PbrLandscape)],
    );
    assert_eq!(
        p.shaders.values().next().unwrap().provenance,
        ShaderOrigin::Set
    );
    let n = job(&p, "rock_n.dds");
    assert_eq!(
        (n.profile.subtype.id(), prov(n, "subtype").as_str()),
        ("pbr_normal", "shader:pbr_landscape")
    );
    assert!(
        !matches!(n.status, engine::policy::JobStatus::Unresolved { .. }),
        "{:?}",
        n.status
    );

    let mut req = BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), Target::Cs);
    req.recursive = true;
    req.accept = AcceptSuggestions::None;
    let rep = Reporter::new(Arc::new(VecSink::default()), "shaders");
    let p = Engine::new()
        .unwrap()
        .plan(req, &rep, &CancelToken::default())
        .unwrap();
    assert_eq!(
        p.shaders.values().next().unwrap().shader,
        Shader::PbrLandscape
    );
    let top = &job(&p, "rock_n.dds").suggestions[0];
    assert_eq!(
        (top.subtype, top.confidence),
        (
            engine::config::Subtype::PbrNormal,
            engine::suggest::Confidence::High
        )
    );
}

/// Q9 of Note NR3a: the retype drops the `_n`'s alpha, though it varies. As the `landscape_normal` a plain PBR pick
/// leaves it, the same file keeps it.
#[test]
fn a_pbr_landscape_normal_drops_its_alpha() {
    let d = tempfile::tempdir().unwrap();
    for f in ["rock.png", "rock_rmaos.png"] {
        put_rgb(d.path(), &format!("textures/landscape/{f}"), [128, 90, 70]);
    }
    put_rgba(d.path(), "textures/landscape/rock_n.png", |x, y| {
        [128, 128, 255, (x * 15 + y) as u8]
    });
    for (shader, subtype, policy) in [
        (Shader::PbrLandscape, "pbr_normal", AlphaPolicy::Remove),
        (Shader::Pbr, "landscape_normal", AlphaPolicy::Data),
    ] {
        let (p, _) = plan(
            d.path(),
            Target::Cs,
            &[],
            &[("textures/landscape/rock", shader)],
        );
        let n = &job(&p, "rock_n.dds").profile;
        assert_eq!(
            (n.subtype.id(), n.alpha.policy),
            (subtype, policy),
            "{shader:?}"
        );
    }
}

/// Note BM, NR3a: a CS PBR set on a landscape path, or one the GUI says has a texture-set block, auto-picks
/// `pbr_landscape`; its jobs are those of the same set picked as `pbr` except the `_n`, which is `pbr_normal` under
/// `pbr_landscape` (on a landscape path `pbr` keeps `landscape_normal`); vanilla keeps its `pbr` fallback.
#[test]
fn pbr_landscape_is_auto_picked_and_resolves_like_pbr_but_its_n() {
    let jobs = |p: &Plan| {
        p.jobs
            .iter()
            .map(|j| serde_json::to_string(&(&j.output, &j.profile)).unwrap())
            .collect::<Vec<_>>()
    };
    let pick = |p: &Plan| {
        let s = p.shaders.values().next().unwrap();
        (
            s.shader.builtin().unwrap(),
            s.provenance.to_string(),
            s.wanted.as_ref().map(|s| s.builtin().unwrap()),
        )
    };
    for (base, id, txst) in [
        ("textures/landscape/rock", "textures/landscape/rock", false),
        ("textures/a/rock", "textures/a/rock", true),
    ] {
        let d = tempfile::tempdir().unwrap();
        put_rgb(d.path(), &format!("{base}.png"), [110, 90, 70]);
        put_rgb(d.path(), &format!("{base}_n.png"), [128, 128, 255]);
        put_rgb(d.path(), &format!("{base}_rmaos.png"), [128, 0, 255]);
        let run = |gui: &[(&str, Shader)]| {
            let mut req =
                BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), Target::Cs);
            req.recursive = true;
            req.accept = AcceptSuggestions::High;
            req.set_shaders = gui
                .iter()
                .map(|(k, s)| (k.to_string(), (*s).into()))
                .collect();
            if txst {
                req.cs_txst_sets = [id.to_string()].into();
            }
            let rep = Reporter::new(Arc::new(VecSink::default()), "shaders");
            Engine::new()
                .unwrap()
                .plan(req, &rep, &CancelToken::default())
                .unwrap()
        };
        let auto = run(&[]);
        assert_eq!(
            pick(&auto),
            (Shader::PbrLandscape, "auto:pbr_landscape".into(), None),
            "{base}"
        );
        let pbr = run(&[(id, Shader::Pbr)]);
        assert_eq!(pick(&pbr).0, Shader::Pbr);
        let (ja, jp) = (jobs(&auto), jobs(&pbr));
        assert_eq!(ja.len(), jp.len());
        let n_of = |p: &Plan| job(p, "rock_n.dds").profile.subtype.id();
        assert_eq!(n_of(&auto), "pbr_normal", "{base}");
        for (i, (a, b)) in ja.iter().zip(&jp).enumerate() {
            if auto.jobs[i]
                .output
                .to_string_lossy()
                .ends_with("rock_n.dds")
            {
                // The `cs_txst` row's `_n` is `pbr_normal` under both picks already (suggest.rs).
                assert_eq!(
                    a == b,
                    txst,
                    "{base}: the _n differs from pbr only on a landscape path"
                );
            } else {
                assert_eq!(a, b, "{base}: same job as pbr");
            }
        }
        assert_eq!(
            n_of(&pbr),
            if txst {
                "pbr_normal"
            } else {
                "landscape_normal"
            }
        );
    }
    let d = tempfile::tempdir().unwrap();
    put_rgb(d.path(), "textures/landscape/rock.png", [110, 90, 70]);
    put_rgb(d.path(), "textures/landscape/rock_rmaos.png", [128, 0, 255]);
    let (p, _) = plan(d.path(), Target::Vanilla, &[], &[]);
    assert_eq!(
        p.shaders.values().next().unwrap().wanted,
        Some(Shader::Pbr.into())
    );
}

fn put_dds(dir: &Path, rel: &str) {
    use engine::config::Format;
    use engine::dds::{dds_bytes, level_size, DdsDesc, ResolvedHeader};
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let desc = DdsDesc {
        width: 16,
        height: 16,
        format: Format::Bc7,
        srgb: false,
        header: ResolvedHeader::Dx10,
    };
    let levels = vec![vec![0x11; level_size(Format::Bc7, 16, 16)]];
    std::fs::write(p, dds_bytes(&desc, &levels).unwrap()).unwrap();
}

fn map_codes(ev: &[EngineEvent]) -> Vec<Code> {
    ev.iter()
        .flat_map(|e| match &e.kind {
            EventKind::SetResolved { warnings, .. } => warnings.iter().map(|w| w.code).collect(),
            _ => vec![],
        })
        .filter(|c| matches!(c, Code::ShaderMissingMap | Code::ShaderExtraMap))
        .collect()
}

/// Audit 08b-2: a kept (skipped) DDS `_n` fills the `_n` slot, and an in-place run's own earlier outputs raise no
/// map warnings.
#[test]
fn a_kept_dds_normal_fills_n_and_earlier_outputs_raise_no_map_warnings() {
    let d = tempfile::tempdir().unwrap();
    put_rgb(d.path(), "textures/a/wall.png", [120, 90, 60]);
    put_dds(&d.path().join("in"), "textures/a/wall_n.dds");
    let (_, ev) = plan(d.path(), Target::Cs, &[], &[]);
    assert!(map_codes(&ev).is_empty(), "{:?}", map_codes(&ev));

    // In place (Note BC2): the output root is the input folder, which holds the earlier outputs.
    let d = tempfile::tempdir().unwrap();
    wall(d.path());
    put_dds(&d.path().join("in"), "textures/a/wall.dds");
    put_dds(&d.path().join("in"), "textures/a/wall_n.dds");
    let mut req = BatchRequest::new(vec![d.path().join("in")], d.path().join("in"), Target::Cs);
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "shaders");
    Engine::new()
        .unwrap()
        .plan(req, &rep, &CancelToken::default())
        .unwrap();
    let ev = sink.take();
    assert!(map_codes(&ev).is_empty(), "{:?}", map_codes(&ev));
}

/// N-8 (Note JS4): end to end on cs, an own plain normal in an explicit `pbr` set raises no SHADER code; it still
/// converts to `wall_n.dds`.
#[test]
fn an_own_plain_normal_in_a_pbr_set_raises_no_shader_code() {
    let d = tempfile::tempdir().unwrap();
    wall(d.path());
    put_rgb(d.path(), "textures/a/wall_rmaos.png", [200, 20, 255]);
    let (p, ev) = plan(
        d.path(),
        Target::Cs,
        &[
            "set:wall.shader=pbr",
            "file:**/wall.png.subtype=pbr_albedo",
            "file:**/wall_n.png.subtype=normal",
            "file:**/wall_rmaos.png.subtype=rmaos",
        ],
        &[],
    );
    let EventKind::SetResolved { warnings, .. } = set_event(&ev, "textures/a/wall") else {
        unreachable!()
    };
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(p.jobs.iter().any(|j| j.output.ends_with("wall_n.dds")));
}

/// N-8: a kept `_n.dds` (suggested a vanilla normal) fills an explicit `pbr` set's `_n` with no SHADER code.
#[test]
fn a_kept_dds_normal_in_a_pbr_set_raises_no_shader_code() {
    let d = tempfile::tempdir().unwrap();
    put_rgb(d.path(), "textures/a/wall.png", [120, 90, 60]);
    put_dds(&d.path().join("in"), "textures/a/wall_n.dds");
    let (_, ev) = plan(
        d.path(),
        Target::Cs,
        &["set:wall.shader=pbr", "file:**/wall.png.subtype=pbr_albedo"],
        &[],
    );
    let EventKind::SetResolved { warnings, .. } = set_event(&ev, "textures/a/wall") else {
        unreachable!()
    };
    assert!(
        !warnings.iter().any(|w| w.code == Code::ShaderExtraMap
            || (w.code == Code::ShaderMissingMap && w.data["map"] == "_n")),
        "{warnings:?}"
    );
}
