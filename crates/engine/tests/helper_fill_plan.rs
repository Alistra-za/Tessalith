//! Note DY (Task 3): which alpha channels the helpers of a set fill (`helper::plan::plan_fills`, Rulings 4-8, 11, 12).
use engine::codes::Code;
use engine::config::*;
use engine::discover::{InputFile, InputKind};
use engine::group::TextureSet;
use engine::helper::plan::{plan_fills, AlphaFacts, FillPlan};
use engine::helper::{AlphaTarget, FillTarget};
use engine::overrides::parse_set;
use engine::policy::*;
use engine::presets::PresetRegistry;
use engine::shader::{Shader, ShaderOrigin, ShaderPick};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

enum Kind {
    // A plain file job of this sub-type.
    Plain(Subtype),
    // A raw map waiting for packing.
    Raw(RawMap),
}

struct Fx {
    files: Vec<InputFile>,
    jobs: Vec<ResolvedJob>,
    facts: BTreeMap<PathBuf, AlphaFacts>,
    set: TextureSet,
}

fn path(name: &str) -> PathBuf {
    PathBuf::from(format!("in/textures/a/{name}"))
}

/// Set `x` of `members`, each 64x64 and empty-alpha unless changed.
fn fx(target: Target, members: &[(&str, Kind)]) -> Fx {
    let reg = PresetRegistry::builtin().unwrap();
    let mut out = Fx {
        files: vec![],
        jobs: vec![],
        facts: BTreeMap::new(),
        set: TextureSet {
            key: "textures/a/x".into(),
            members: (0..members.len()).collect(),
            suffixes: Default::default(),
            shared_skin: false,
            shares: vec![],
        },
    };
    for (name, kind) in members {
        let stem = Path::new(name).file_stem().unwrap().to_string_lossy();
        let f = InputFile {
            path: path(name),
            rel: name.into(),
            game_path: format!("textures/a/{name}"),
            output: PathBuf::from(format!("out/textures/a/{stem}.dds")),
            kind: InputKind::Image,
            real_rel: None,
        };
        let (subtype, status) = match kind {
            Kind::Plain(s) => (*s, JobStatus::Ready),
            Kind::Raw(r) => (Subtype::GenericData, JobStatus::PackingInput { role: *r }),
        };
        out.jobs.push(ResolvedJob {
            input: f.path.clone(),
            output: f.output.clone(),
            game_path: f.game_path.clone(),
            set_key: out.set.key.clone(),
            profile: reg.base_profile(target, subtype),
            provenance: BTreeMap::new(),
            suggestions: vec![],
            warnings: vec![],
            status,
            suffix_alias: None,
            source: None,
            pack: None,
            bake: None,
            shader: None,
            derive: None,
            cube: None,
            fill: None,
            named: None,
            entries: vec![],
            unknown_suffix: false,
            format_from_preset: false,
            target_replacement: None,
            flip_green_forced: false,
            bc1_alpha_before_storage: None,
            read_by_non_pbr: false,
            keeps_blue: false,
            hdr_source: false,
            opaque_alpha: false,
            data_alpha: false,
            offer: Default::default(),
        });
        out.facts.insert(
            f.path.clone(),
            AlphaFacts {
                empty: true,
                size: (64, 64),
            },
        );
        out.files.push(f);
    }
    out
}

fn run(target: Target, sets: &[&str], fx: &mut Fx) -> FillPlan {
    let one = [fx.set.clone()];
    run_sets(target, sets, fx, &one)
}

fn run_sets(target: Target, sets: &[&str], fx: &mut Fx, texture_sets: &[TextureSet]) -> FillPlan {
    run_picked(target, sets, fx, texture_sets, &NO_SHADERS)
}

/// [`run`] with the set's shader picked by hand as `shader`.
fn run_as(target: Target, shader: Shader, sets: &[&str], fx: &mut Fx) -> FillPlan {
    let pick = ShaderPick {
        shader: shader.into(),
        provenance: ShaderOrigin::Set,
        wanted: None,
    };
    let picks = BTreeMap::from([(fx.set.key.clone(), pick)]);
    let one = [fx.set.clone()];
    run_picked(target, sets, fx, &one, &picks)
}

fn run_picked(
    target: Target,
    sets: &[&str],
    fx: &mut Fx,
    texture_sets: &[TextureSet],
    shaders: &BTreeMap<String, ShaderPick>,
) -> FillPlan {
    let reg = PresetRegistry::builtin().unwrap();
    let overrides: Vec<_> = sets.iter().map(|s| parse_set(s).unwrap()).collect();
    let allow = Default::default();
    let ctx = ResolveCtx {
        rules: None,
        target,
        registry: &reg,
        preset: if target == Target::Cs {
            "cs-quality"
        } else {
            "vanilla-quality"
        },
        user_config: None,
        project_config: None,
        overrides: &overrides,
        accept: AcceptSuggestions::High,
        allow: &allow,
        files: &engine::overrides::NO_FILE_SCOPES,
        shaders,
        mesh_alpha: &NO_MESH_ALPHA,
        edge_evidence: &NO_EDGE_EVIDENCE,
        export: std::path::Path::new(""),
    };
    plan_fills(&ctx, texture_sets, &fx.files, &mut fx.jobs, &fx.facts)
}

/// The candidates as (helper file, target file, assigned).
fn landed(p: &FillPlan) -> Vec<(String, String, bool)> {
    let n = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
    p.candidates
        .iter()
        .map(|c| (n(&c.fill.source.path), n(&c.target), c.fill.assigned))
        .collect()
}

fn own(h: &str, t: &str, assigned: bool) -> Vec<(String, String, bool)> {
    vec![(h.into(), t.into(), assigned)]
}

fn reason<'a>(p: &'a FillPlan, name: &str) -> &'a str {
    p.not_used
        .get(&path(name))
        .unwrap_or_else(|| panic!("{name} is used: {:?}", p.not_used))
}

fn set_facts(fx: &mut Fx, name: &str, empty: bool, size: u32) {
    fx.facts.insert(
        path(name),
        AlphaFacts {
            empty,
            size: (size, size),
        },
    );
}

fn opacity_pair() -> Fx {
    fx(
        Target::Cs,
        &[
            ("x.png", Kind::Plain(Subtype::Diffuse)),
            ("x_opacity.png", Kind::Raw(RawMap::Opacity)),
        ],
    )
}

#[test]
fn suggested_opacity_targets_empty_diffuse() {
    let mut f = opacity_pair();
    let p = run(Target::Cs, &[], &mut f);
    assert_eq!(landed(&p), own("x_opacity.png", "x.png", false));
    assert!(p.used.contains(&path("x_opacity.png")), "{:?}", p.used);
    assert!(p.not_used.is_empty(), "{:?}", p.not_used);
    let c = &p.candidates[0];
    assert_eq!(c.set_key, "textures/a/x");
    assert_eq!(c.fill.identity(), "a:r");
}

#[test]
fn suggested_opacity_skips_varying_alpha() {
    let mut f = opacity_pair();
    set_facts(&mut f, "x.png", false, 64);
    let p = run(Target::Cs, &[], &mut f);
    assert!(p.candidates.is_empty(), "{:?}", landed(&p));
    assert!(
        reason(&p, "x_opacity.png").contains("already has alpha"),
        "{:?}",
        p.not_used
    );
}

#[test]
fn assigned_fill_replaces_varying_alpha() {
    let mut f = opacity_pair();
    set_facts(&mut f, "x.png", false, 64);
    let p = run(
        Target::Cs,
        &[
            "file:**/x_opacity.png.helper.fills=[\"diffuse.a\"]",
            "file:**/x_opacity.png.helper.read=luma",
            "file:**/x_opacity.png.helper.invert=true",
        ],
        &mut f,
    );
    assert_eq!(landed(&p), own("x_opacity.png", "x.png", true));
    assert_eq!(p.candidates[0].fill.identity(), "a:luma:inv");
}

#[test]
fn specular_fills_n_alpha_in_non_pbr_set() {
    for (n, want) in [(Subtype::Normal, true), (Subtype::PbrNormal, false)] {
        let mut f = fx(
            Target::Cs,
            &[
                ("x_n.png", Kind::Plain(n)),
                ("x_spec.png", Kind::Raw(RawMap::Specular)),
            ],
        );
        let p = run(Target::Cs, &[], &mut f);
        if want {
            assert_eq!(landed(&p), own("x_spec.png", "x_n.png", false));
        } else {
            assert!(p.candidates.is_empty(), "{:?}", landed(&p));
            assert!(
                reason(&p, "x_spec.png").contains("no non-PBR _n"),
                "{:?}",
                p.not_used
            );
        }
    }
}

fn coat_set() -> Fx {
    fx(
        Target::Cs,
        &[
            ("x_cnr.png", Kind::Plain(Subtype::CoatNormal)),
            ("x_roughness.png", Kind::Raw(RawMap::Roughness)),
        ],
    )
}

#[test]
fn roughness_does_not_suggest_cnr_alpha() {
    let mut f = coat_set();
    let p = run(Target::Cs, &[], &mut f);
    assert!(p.candidates.is_empty(), "{:?}", landed(&p));
    // No alpha target at all: packing alone decides about it.
    assert!(p.not_used.is_empty() && p.used.is_empty(), "{p:?}");
}

#[test]
fn assigned_roughness_fills_cnr_alpha() {
    let mut f = coat_set();
    let p = run(
        Target::Cs,
        &["file:**/x_roughness.png.helper.fills=[\"rmaos.r\",\"cnr.a\"]"],
        &mut f,
    );
    assert_eq!(landed(&p), own("x_roughness.png", "x_cnr.png", true));
}

#[test]
fn vanilla_offers_only_planned_targets() {
    let mut f = fx(
        Target::Vanilla,
        &[
            ("x.png", Kind::Plain(Subtype::Diffuse)),
            ("x_n.png", Kind::Plain(Subtype::Normal)),
            ("x_spec.png", Kind::Raw(RawMap::Specular)),
            ("x_w.png", Kind::Raw(RawMap::FuzzWeight)),
        ],
    );
    let p = run(
        Target::Vanilla,
        &["file:**/x_w.png.helper.role=fuzzweight"],
        &mut f,
    );
    assert_eq!(landed(&p), own("x_spec.png", "x_n.png", false));
    assert_eq!(reason(&p, "x_w.png"), "no _f planned under vanilla");
}

#[test]
fn suggested_fill_of_other_size_is_skipped() {
    let mut f = opacity_pair();
    set_facts(&mut f, "x_opacity.png", true, 32);
    let before = f.jobs.clone();
    let p = run(Target::Cs, &[], &mut f);
    assert!(p.candidates.is_empty(), "{:?}", landed(&p));
    assert_eq!(f.jobs, before);
    let r = reason(&p, "x_opacity.png");
    assert!(r.contains("32x32") && r.contains("64x64"), "{r}");
}

/// Note FM30: an assigned fill of another size and the same aspect ratio lands; the smaller of the two is enlarged
/// when the fill is applied, and the candidate carries the notice.
#[test]
fn assigned_fill_of_other_size_lands_with_a_resize_notice() {
    for size in [32, 128] {
        let mut f = opacity_pair();
        set_facts(&mut f, "x_opacity.png", true, size);
        let p = run(
            Target::Cs,
            &["file:**/x_opacity.png.helper.fills=[\"diffuse.a\"]"],
            &mut f,
        );
        assert_eq!(landed(&p), own("x_opacity.png", "x.png", true), "{size}");
        let w = p.candidates[0]
            .size_warning(Subtype::Diffuse)
            .expect("a resize notice");
        if size == 32 {
            assert_eq!(w.code, Code::PackSourceResized);
            assert!(
                w.message.contains("x_opacity.png 32x32")
                    && w.message.ends_with("resized to 64x64"),
                "{}",
                w.message
            );
        } else {
            // Note NS18: the colour target is the enlarged one, so one Warning replaces the Info.
            assert_eq!(w.code, Code::FillColourUpscaled);
            assert_eq!(
                w.message,
                "x.dds: the colour map is enlarged from 64x64 to 128x128 to match its helper x_opacity.png; use a helper of the colour map's size to keep it sharp."
            );
        }
    }
}

#[test]
fn assigned_fill_of_other_aspect_fails_target() {
    let mut f = opacity_pair();
    f.facts.insert(
        path("x_opacity.png"),
        AlphaFacts {
            empty: true,
            size: (64, 32),
        },
    );
    let p = run(
        Target::Cs,
        &["file:**/x_opacity.png.helper.fills=[\"diffuse.a\"]"],
        &mut f,
    );
    assert!(p.candidates.is_empty(), "{:?}", landed(&p));
    let x = f.jobs.iter().find(|j| j.input == path("x.png")).unwrap();
    assert_eq!(
        x.status,
        JobStatus::Error {
            codes: vec![Code::PackSizeMismatch]
        }
    );
    let w = &x.warnings[0];
    assert_eq!(w.code, Code::PackSizeMismatch);
    assert!(
        w.message.contains("64x32") && w.message.contains("64x64"),
        "{}",
        w.message
    );
    // Review 4 I1: the error job keeps the helper, so the run can end it.
    assert_eq!(
        x.fill.as_ref().map(|f| f.source.path.clone()),
        Some(path("x_opacity.png"))
    );
}

#[test]
fn two_assigned_helpers_first_by_path_wins() {
    let mut f = fx(
        Target::Cs,
        &[
            ("x.png", Kind::Plain(Subtype::Diffuse)),
            ("b_o.png", Kind::Raw(RawMap::Opacity)),
            ("a_o.png", Kind::Raw(RawMap::Opacity)),
        ],
    );
    let p = run(
        Target::Cs,
        &[
            "file:**/a_o.png.helper.role=opacity",
            "file:**/a_o.png.helper.fills=[\"diffuse.a\"]",
            "file:**/b_o.png.helper.role=opacity",
            "file:**/b_o.png.helper.fills=[\"diffuse.a\"]",
        ],
        &mut f,
    );
    assert_eq!(landed(&p), own("a_o.png", "x.png", true));
    assert_eq!(reason(&p, "b_o.png"), "diffuse.a is filled by a_o.png");
}

#[test]
fn assigned_beats_suggested() {
    let mut f = fx(
        Target::Cs,
        &[
            ("x.png", Kind::Plain(Subtype::Diffuse)),
            ("x_opacity.png", Kind::Raw(RawMap::Opacity)),
            ("x_zmask.png", Kind::Raw(RawMap::Opacity)),
        ],
    );
    // `x_opacity.png` sorts first by path; the hand-set role still wins.
    let p = run(
        Target::Cs,
        &["file:**/x_zmask.png.helper.role=opacity"],
        &mut f,
    );
    assert_eq!(landed(&p), own("x_zmask.png", "x.png", true));
    assert_eq!(
        reason(&p, "x_opacity.png"),
        "diffuse.a is filled by x_zmask.png"
    );
}

/// Review fix 2: an assigned fill without facts still holds its target; the suggested helper does not take it.
#[test]
fn assigned_without_facts_reserves_its_target() {
    let mut f = fx(
        Target::Cs,
        &[
            ("x.png", Kind::Plain(Subtype::Diffuse)),
            ("x_opacity.png", Kind::Raw(RawMap::Opacity)),
            ("x_zmask.png", Kind::Raw(RawMap::Opacity)),
        ],
    );
    f.facts.remove(&path("x_zmask.png"));
    let p = run(
        Target::Cs,
        &["file:**/x_zmask.png.helper.role=opacity"],
        &mut f,
    );
    assert!(p.candidates.is_empty(), "{:?}", landed(&p));
    assert_eq!(reason(&p, "x_zmask.png"), "x_zmask.png was not analysed");
    assert_eq!(
        reason(&p, "x_opacity.png"),
        "diffuse.a is filled by x_zmask.png"
    );
}

/// Note NW4 (bug 8): a hand-set target with no job is listed when the helper fills another one; a suggested helper
/// has no hand-set targets to list.
#[test]
fn a_hand_set_target_with_no_job_is_listed_as_skipped_when_the_helper_lands_elsewhere() {
    let members = [
        ("x_n.png", Kind::Plain(Subtype::Normal)),
        ("x_opacity.png", Kind::Raw(RawMap::Opacity)),
    ];
    let helper = |fills: &str| {
        [
            "file:**/x_opacity.png.helper.role=opacity".to_string(),
            format!("file:**/x_opacity.png.helper.fills=[{fills}]"),
        ]
    };
    let mut f = fx(Target::Cs, &members);
    let sets = helper("\"n.a\",\"f.a\"");
    let p = run(Target::Cs, &sets.each_ref().map(String::as_str), &mut f);
    assert_eq!(landed(&p), own("x_opacity.png", "x_n.png", true));
    assert_eq!(
        p.skipped_targets[&("textures/a/x".to_string(), path("x_opacity.png"))],
        vec![(
            FillTarget::Alpha(AlphaTarget::F),
            "no _f planned".to_string()
        )]
    );

    // The planner keeps it too when nothing lands; the report leaves it to `not_used`.
    let mut f = fx(Target::Cs, &members);
    let sets = helper("\"f.a\"");
    let p = run(Target::Cs, &sets.each_ref().map(String::as_str), &mut f);
    assert!(p.candidates.is_empty(), "{:?}", landed(&p));
    assert_eq!(reason(&p, "x_opacity.png"), "no _f planned");

    let mut f = opacity_pair();
    let p = run(Target::Cs, &[], &mut f);
    assert!(p.skipped_targets.is_empty(), "{p:?}");
}

/// Note NW4 (review I3): a shared helper fills `n.a` and `f.a` in its own set and only `n.a` in a sharing set.
#[test]
fn a_sharing_sets_miss_is_keyed_by_that_set() {
    let mut f = fx(
        Target::Cs,
        &[
            ("x_n.png", Kind::Plain(Subtype::Normal)),
            ("x_f.png", Kind::Plain(Subtype::PbrFuzz)),
            ("x_opacity.png", Kind::Raw(RawMap::Opacity)),
            ("y_n.png", Kind::Plain(Subtype::Normal)),
        ],
    );
    let mut b = f.set.clone();
    b.key = "textures/a/y".into();
    b.members = vec![3];
    b.shares = vec![2];
    f.set.members = vec![0, 1, 2];
    let both = [f.set.clone(), b];
    let p = run_sets(
        Target::Cs,
        &[
            "file:**/x_opacity.png.helper.role=opacity",
            "file:**/x_opacity.png.helper.fills=[\"n.a\",\"f.a\"]",
        ],
        &mut f,
        &both,
    );
    assert_eq!(p.candidates.len(), 3, "{:?}", landed(&p));
    let key = |set: &str| (set.to_string(), path("x_opacity.png"));
    assert_eq!(p.skipped_targets.get(&key("textures/a/x")), None, "{p:?}");
    assert_eq!(
        p.skipped_targets[&key("textures/a/y")],
        vec![(
            FillTarget::Alpha(AlphaTarget::F),
            "no _f planned".to_string()
        )]
    );
}

/// Review fix 1: the fill's stamp is the helper job's `source`, never read from disk (the paths here do not exist).
#[test]
fn fill_stamp_comes_from_the_helper_job() {
    let mut f = opacity_pair();
    let stamp = SourceStamp {
        size: 123,
        mtime_ns: 456,
    };
    f.jobs[1].source = Some(stamp);
    let p = run(Target::Cs, &[], &mut f);
    assert_eq!(p.candidates[0].fill.source.stamp, Some(stamp));
}

#[test]
fn cube_job_is_never_a_target() {
    let mut f = fx(
        Target::Cs,
        &[
            ("x.png", Kind::Plain(Subtype::Cubemap)),
            ("x_opacity.png", Kind::Raw(RawMap::Opacity)),
        ],
    );
    f.jobs[0].cube = Some(engine::cube::CubeJob {
        layout: CubeLayout::Faces,
        sources: vec![engine::cube::CubeSource {
            path: path("x.png"),
            stamp: None,
            face: None,
        }],
    });
    let p = run(Target::Cs, &[], &mut f);
    assert!(p.candidates.is_empty(), "{:?}", landed(&p));
    f.jobs[0].profile.subtype = Subtype::Diffuse;
    let p = run(Target::Cs, &[], &mut f);
    assert!(
        p.candidates.is_empty(),
        "a diffuse with a cube: {:?}",
        landed(&p)
    );
}

#[test]
fn helper_never_fills_itself() {
    let mut f = fx(Target::Cs, &[("x_d.png", Kind::Plain(Subtype::Diffuse))]);
    let p = run(
        Target::Cs,
        &[
            "file:**/x_d.png.helper.role=opacity",
            "file:**/x_d.png.helper.fills=[\"diffuse.a\"]",
        ],
        &mut f,
    );
    assert!(p.candidates.is_empty(), "{:?}", landed(&p));
    assert!(p.not_used.contains_key(&path("x_d.png")), "{p:?}");
}

const FLOW: &str = "file:**/x_flow.png.helper.role=hairflow";
const ONLY_N: &str = "a hair flow only fills N blue + alpha";

/// Set `x` with `x_n` of sub-type `n` and `x_flow` as a waiting hair flow.
fn hair_set(target: Target, n: Subtype) -> Fx {
    fx(
        target,
        &[
            ("x_n.png", Kind::Plain(n)),
            ("x_flow.png", Kind::Raw(RawMap::HairFlow)),
        ],
    )
}

/// Note PP: `helper.read` and `helper.invert` left from an earlier role have no say in a two-channel fill.
#[test]
fn a_hair_flow_fills_the_normals_blue_and_alpha() {
    let mut f = hair_set(Target::Cs, Subtype::Normal);
    let sets = [
        FLOW,
        "file:**/x_flow.png.helper.read=a",
        "file:**/x_flow.png.helper.invert=true",
    ];
    let p = run_as(Target::Cs, Shader::Hair, &sets, &mut f);
    assert_eq!(landed(&p), own("x_flow.png", "x_n.png", true));
    let fill = &p.candidates[0].fill;
    assert_eq!(fill.source.role, RawMap::HairFlow);
    assert_eq!(fill.identity(), "ba:rg");
    assert_eq!((fill.read, fill.invert), (None, false));
    assert!(p.used.contains(&path("x_flow.png")) && p.not_used.is_empty());
}

#[test]
fn a_hair_flow_needs_a_cs_hair_normal() {
    for (target, n, shader, why) in [
        (
            Target::Vanilla,
            Subtype::Normal,
            Shader::Hair,
            "packed hair is a Community Shaders feature",
        ),
        (
            Target::Cs,
            Subtype::PbrNormal,
            Shader::Hair,
            "no non-PBR _n planned",
        ),
        (
            Target::Cs,
            Subtype::Normal,
            Shader::Envmap,
            "the set's shader is not Hair",
        ),
    ] {
        let mut f = hair_set(target, n);
        let p = run_as(target, shader, &[FLOW], &mut f);
        assert!(p.candidates.is_empty(), "{why}: {:?}", landed(&p));
        assert_eq!(reason(&p, "x_flow.png"), why);
    }
}

#[test]
fn a_hair_flow_skips_an_already_packed_normal() {
    let mut f = hair_set(Target::Cs, Subtype::HairNormalFlow);
    let p = run_as(Target::Cs, Shader::Hair, &[FLOW], &mut f);
    assert!(p.candidates.is_empty(), "{:?}", landed(&p));
    assert_eq!(reason(&p, "x_flow.png"), "x_n already holds a flow");
}

/// A list left from an earlier role: each target but `n.ba` is refused by itself.
#[test]
fn a_hair_flow_takes_no_other_target() {
    let planned = |list: &str| {
        let mut f = fx(
            Target::Cs,
            &[
                ("x.png", Kind::Plain(Subtype::Diffuse)),
                ("x_n.png", Kind::Plain(Subtype::Normal)),
                ("x_flow.png", Kind::Raw(RawMap::HairFlow)),
            ],
        );
        let fills = format!("file:**/x_flow.png.helper.fills=[{list}]");
        run_as(Target::Cs, Shader::Hair, &[FLOW, &fills], &mut f)
    };
    for t in ["\"diffuse.a\"", "\"n.a\"", "\"rmaos.r\"", "\"p.r\""] {
        let p = planned(t);
        assert!(p.candidates.is_empty(), "{t}: {:?}", landed(&p));
        assert_eq!(reason(&p, "x_flow.png"), ONLY_N, "{t}");
    }
    let p = planned("\"rmaos.r\",\"n.ba\",\"diffuse.a\"");
    assert_eq!(landed(&p), own("x_flow.png", "x_n.png", true));
    let refused = |id: &str| (FillTarget::parse(id).unwrap(), ONLY_N.to_string());
    assert_eq!(
        p.skipped_targets[&("textures/a/x".to_string(), path("x_flow.png"))],
        [refused("rmaos.r"), refused("diffuse.a")]
    );
}

#[test]
fn an_empty_list_fills_nothing() {
    let mut f = hair_set(Target::Cs, Subtype::Normal);
    let sets = [FLOW, "file:**/x_flow.png.helper.fills=[]"];
    let p = run_as(Target::Cs, Shader::Hair, &sets, &mut f);
    assert!(p.candidates.is_empty(), "{:?}", landed(&p));
    assert!(p.used.is_empty(), "{:?}", p.used);
}

#[test]
fn no_other_role_takes_n_ba() {
    let mut f = fx(
        Target::Cs,
        &[
            ("x_n.png", Kind::Plain(Subtype::Normal)),
            ("x_ao.png", Kind::Raw(RawMap::Ao)),
        ],
    );
    let sets = ["file:**/x_ao.png.helper.fills=[\"n.ba\"]"];
    let p = run_as(Target::Cs, Shader::Hair, &sets, &mut f);
    assert!(p.candidates.is_empty(), "{:?}", landed(&p));
    assert_eq!(
        reason(&p, "x_ao.png"),
        "only a hair flow fills N blue + alpha"
    );
}

/// `n.a` and `n.ba` are one physical alpha. Catches two winners in one file, and a path order that lets an assigned
/// `x_a.png` in first.
#[test]
fn a_hair_flow_wins_the_normals_alpha() {
    for (spec, assigned) in [
        ("x_a.png", true),
        ("x_z.png", true),
        ("x_a.png", false),
        ("x_z.png", false),
    ] {
        let mut f = fx(
            Target::Cs,
            &[
                ("x_n.png", Kind::Plain(Subtype::Normal)),
                (spec, Kind::Raw(RawMap::Specular)),
                ("x_flow.png", Kind::Raw(RawMap::HairFlow)),
            ],
        );
        let role = format!("file:**/{spec}.helper.role=specular");
        let sets: &[&str] = if assigned { &[FLOW, &role] } else { &[FLOW] };
        let p = run_as(Target::Cs, Shader::Hair, sets, &mut f);
        assert_eq!(landed(&p), own("x_flow.png", "x_n.png", true), "{spec}");
        assert_eq!(
            reason(&p, spec),
            "x_n alpha is filled by x_flow.png",
            "{spec} {assigned}"
        );
    }
    // A flow that cannot land leaves the alpha to the specular.
    let mut f = fx(
        Target::Cs,
        &[
            ("x_n.png", Kind::Plain(Subtype::Normal)),
            ("x_spec.png", Kind::Raw(RawMap::Specular)),
            ("x_flow.png", Kind::Raw(RawMap::HairFlow)),
        ],
    );
    let p = run_as(Target::Cs, Shader::Envmap, &[FLOW], &mut f);
    assert_eq!(landed(&p), own("x_spec.png", "x_n.png", false));
}

#[test]
fn two_hair_flows_the_first_by_path_wins() {
    let mut f = fx(
        Target::Cs,
        &[
            ("x_n.png", Kind::Plain(Subtype::Normal)),
            ("x_flow.png", Kind::Raw(RawMap::HairFlow)),
            ("x_dirs.png", Kind::Raw(RawMap::HairFlow)),
        ],
    );
    let sets = [FLOW, "file:**/x_dirs.png.helper.role=hairflow"];
    let p = run_as(Target::Cs, Shader::Hair, &sets, &mut f);
    assert_eq!(landed(&p), own("x_dirs.png", "x_n.png", true));
    assert_eq!(
        reason(&p, "x_flow.png"),
        "x_n blue + alpha is filled by x_dirs.png"
    );
}
