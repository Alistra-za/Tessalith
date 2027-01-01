//! A target's endings apply to one set, only when the group is selected.
use engine::api::*;
use engine::codes::Code;
use engine::config::*;
use engine::events::*;
use engine::overrides::parse_set;
use engine::policy::{AcceptSuggestions, ResolvedJob};
use engine::presets::ConfigFile;
use engine::session::Session;
use engine::sets::SetEdit;
use engine::shader::{MeshAlpha, Shader, ShaderOrigin};
use std::{fs, path::Path, sync::Arc};
#[path = "common/plan_events.rs"]
mod plan_events;
use plan_events::plan_events as plan;

const BASE: &str = "schema_version=1\nname='Test'\nbased_on='cs'\nnewest_format='bc6h'\n";
const STONE: &str = r#"
[[group]]
id="stone"
name="Stone"
slots=[
 {suffix="",type="diffuse"},
 {suffix="_N",type="gray",required=true},
 {suffix="_DetailP",type="gray",required=true},
 {suffix="_m",type="normal"},
 {suffix="_NormalGL",type="normal"},
 {suffix="_roughness",type="gray"},
 {suffix="_detail_n",type="diffuse"},
 {suffix="_e",type="gray"}
]
"#;
fn game() -> String {
    format!(
        "{BASE}{STONE}{}",
        STONE.replace("stone", "metal").replace("DetailP", "Polish")
    )
}
fn put(d: &Path, stem: &str) {
    let p = d.join("in/textures").join(format!("{stem}.png"));
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    image::ImageBuffer::from_fn(16, 16, |x, y| {
        image::Rgb([120 + x as u8, 90 + 3 * y as u8, 220])
    })
    .save(p)
    .unwrap();
}
fn req(d: &Path, stems: &[&str]) -> BatchRequest {
    for stem in stems {
        put(d, stem);
    }
    fs::create_dir_all(d.join("targets")).unwrap();
    fs::write(d.join("targets/test.toml"), game()).unwrap();
    let mut r = BatchRequest::new(vec![d.join("in")], d.join("out"), Target::Cs);
    r.target = Some("test".parse().unwrap());
    r.targets_dir = Some(d.join("targets"));
    r.recursive = true;
    r.accept = AcceptSuggestions::High;
    r
}
fn job<'a>(p: &'a Plan, name: &str) -> &'a ResolvedJob {
    p.jobs
        .iter()
        .find(|j| j.input.ends_with(name))
        .unwrap_or_else(|| panic!("{name}: {:?}", p.skipped))
}
fn reporter() -> Reporter {
    Reporter::new(Arc::new(NullSink), "groups")
}
fn run(p: Plan) -> (u32, u32) {
    let s = Engine::new()
        .unwrap()
        .run(p, &reporter(), &CancelToken::default())
        .unwrap();
    assert_eq!(s.failed, 0, "{s:?}");
    (s.converted, s.up_to_date)
}
#[test]
fn planning_scale_reads_each_ending_once() {
    use engine::visits::{self, Row};
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &[]);
    for i in 0..64 {
        for suffix in ["", "_n", "_detailp"] {
            put(d.path(), &format!("map{i}{suffix}"));
        }
    }
    for (groups, target) in [(false, "cs"), (false, "test"), (true, "test")] {
        fs::write(
            d.path().join("targets/test.toml"),
            if groups { game() } else { BASE.into() },
        )
        .unwrap();
        r.target = Some(target.parse().unwrap());
        visits::reset();
        let p = plan(r.clone()).0;
        let counts = (
            visits::get(Row::GroupIndexes),
            visits::get(Row::GroupEndings),
        );
        eprintln!("{target} groups={groups}: {counts:?}");
        assert_eq!(counts, if groups { (1, 192) } else { (0, 0) });
        if groups {
            assert_eq!(p.shaders.len(), 64);
        }
    }
}

#[test]
fn a_recipe_from_an_earlier_pbr_plan_cannot_replace_a_group() {
    use engine::derive::{recipe::LegacyParams, DeriveMode, DeriveRequest};
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &["rock", "rock_n", "rock_rmaos"]);
    let mut cs = r.clone();
    cs.target = Some(Target::Cs.into());
    let sets = engine::also::derive_sets(&plan(cs).0, &Default::default()).0;
    assert_eq!(sets.len(), 1);
    r.derive = Some(DeriveRequest {
        sets,
        mode: DeriveMode::Vanilla,
        params: LegacyParams::default(),
        drop: vec![],
        left_out: Default::default(),
        scanned: false,
    });
    r.overrides
        .push(parse_set("set:rock.shader=stone").unwrap());
    let p = plan(r).0;
    assert!(p.jobs.iter().all(|j| j.derive.is_none()));
    assert_eq!(job(&p, "rock_n.png").profile.subtype, Subtype::Gray);
}

#[test]
fn picks_belong_to_one_target() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &["rock", "rock_m"]);
    r.set_shaders
        .insert("textures/rock".into(), "stone".parse().unwrap());
    for cli in [false, true] {
        if cli {
            r.overrides
                .push(parse_set("set:rock.shader=metal").unwrap());
        }
        let p = plan(r.clone()).0;
        let pick = job(&p, "rock_m.png").shader.as_ref().unwrap();
        assert_eq!(pick.shader.id(), if cli { "metal" } else { "stone" });
        assert_eq!(pick.provenance, ShaderOrigin::Set);
    }
    r.target = Some(Target::Cs.into());
    assert!(Engine::new().unwrap().preflight(&r).is_err());
}
#[test]
fn only_one_complete_match_gets_the_new_ending() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(
        d.path(),
        &[
            "rock",
            "rock_n",
            "rock_detailp",
            "tin_n",
            "tin_polish",
            "sand_detailp",
            "sand",
            "oak_n",
            "oak_detailp",
            "oak_g",
            "plain",
            "plain_n",
        ],
    );
    let p = plan(r.clone()).0;
    let shader = |f| job(&p, f).shader.as_ref().unwrap().shader.id();
    assert_eq!(shader("rock.png"), "stone");
    assert_eq!(shader("tin_n.png"), "metal");
    for f in ["sand_detailp.png", "oak_detailp.png"] {
        assert!(job(&p, f).set_key.ends_with("_detailp"));
    }
    assert!(!matches!(shader("plain.png"), "stone" | "metal"));
    let twin = STONE.replace("stone", "twin");
    fs::write(
        d.path().join("targets/test.toml"),
        format!("{}{twin}", game()),
    )
    .unwrap();
    let ambiguous = plan(r.clone()).0;
    r.target = Some(Target::Cs.into());
    let ordinary = plan(r).0;
    for f in ["rock.png", "rock_n.png", "rock_detailp.png"] {
        assert_eq!(
            serde_json::to_value(job(&ambiguous, f)).unwrap(),
            serde_json::to_value(job(&ordinary, f)).unwrap()
        );
    }
}
#[test]
fn known_endings_alone_and_bare_do_not_trigger_a_group() {
    let d = tempfile::tempdir().unwrap();
    let r = req(
        d.path(),
        &[
            "rock",
            "rock_n",
            "rock_normalgl",
            "rock_m",
            "tin_n",
            "tin_detailp",
            "tin_g",
        ],
    );
    let minimal = STONE.replace("{suffix=\"_DetailP\",type=\"gray\",required=true},", "");
    fs::write(
        d.path().join("targets/test.toml"),
        format!("{BASE}{minimal}"),
    )
    .unwrap();
    let p = plan(r.clone()).0;
    assert!(p.shaders.values().all(|s| s.shader.builtin().is_some()));
    put(d.path(), "tin_detailp");
    fs::write(d.path().join("targets/test.toml"), game()).unwrap();
    let mut r = r;
    r.overrides.push(parse_set("set:tin.shader=stone").unwrap());
    let (_, ev) = plan(r);
    assert!(ev.iter().any(|e| matches!(&e.kind,EventKind::SetResolved{warnings,..} if warnings.iter().any(|w|w.code==Code::ShaderExtraMap&&w.message.contains("tin_g")))));
}
#[test]
fn the_group_owns_each_name_type_and_byte() {
    let d = tempfile::tempdir().unwrap();
    let pairs = [
        ("", "", Subtype::Diffuse),
        ("_n", "_N", Subtype::Gray),
        ("_detailp", "_DetailP", Subtype::Gray),
        ("_m", "_m", Subtype::Normal),
        ("_normalgl", "_NormalGL", Subtype::Normal),
        ("_roughness", "_roughness", Subtype::Gray),
        ("_detail_n", "_detail_n", Subtype::Diffuse),
        ("_e", "_e", Subtype::Gray),
    ];
    let mut r = req(d.path(), &[]);
    for (suffix, _, _) in pairs {
        put(d.path(), &format!("rock{suffix}"));
    }
    let (p, ev) = plan(r.clone());
    assert_eq!(p.shaders.len(), 1);
    assert_eq!(p.jobs.len(), pairs.len());
    assert!(ev.iter().any(
        |e| matches!(&e.kind,EventKind::SetResolved{pbr:false,recipes,..} if recipes.is_empty())
    ));
    let mut paths = vec![];
    for (i, (input, output, st)) in pairs.iter().enumerate() {
        let j = job(&p, &format!("rock{input}.png"));
        assert_eq!(j.profile.subtype, *st);
        assert_eq!(
            j.output.file_name().unwrap().to_str().unwrap(),
            format!("rock{output}.dds")
        );
        assert!(j.pack.is_none() && j.cube.is_none() && j.fill.is_none());
        paths.push(j.output.clone());
        put(d.path(), &format!("ref{i}"));
        r.overrides
            .push(parse_set(&format!("file:**/ref{i}.png.subtype={}", st.id())).unwrap());
    }
    assert_eq!(run(p).0, pairs.len() as u32);
    r.target = Some(Target::Cs.into());
    r.set_export(d.path().join("compare"));
    r.inputs = (0..pairs.len())
        .map(|i| d.path().join(format!("in/textures/ref{i}.png")))
        .collect();
    let reference = plan(r).0;
    let expected: Vec<_> = (0..pairs.len())
        .map(|i| job(&reference, &format!("ref{i}.png")).output.clone())
        .collect();
    assert_eq!(run(reference).0, pairs.len() as u32);
    for (a, b) in paths.iter().zip(expected) {
        assert!(fs::read(a).unwrap() == fs::read(b).unwrap(), "{a:?}");
    }
}
#[test]
fn hand_types_and_project_rules_beat_slots() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &["rock_n", "rock_detailp"]);
    r.project_config_inline = Some(
        ConfigFile::parse(
            "[[rules]]\nmatch.glob='**/*_n.png'\nsubtype='diffuse'",
            "test",
        )
        .unwrap(),
    );
    r.overrides
        .push(parse_set("file:**/rock_detailp.png.subtype=normal").unwrap());
    let p = plan(r).0;
    assert_eq!(job(&p, "rock_n.png").profile.subtype, Subtype::Diffuse);
    assert_eq!(job(&p, "rock_detailp.png").profile.subtype, Subtype::Normal);
    assert_eq!(p.shaders.values().next().unwrap().shader.id(), "stone");
}
#[test]
fn kept_dds_is_a_real_member_but_a_loose_ingredient_is_not() {
    let d = tempfile::tempdir().unwrap();
    let r = req(d.path(), &["rock", "rock_detailp", "rock_metallic"]);
    let path = d.path().join("in/textures/rock_n.dds");
    let desc = engine::dds::DdsDesc {
        width: 4,
        height: 4,
        format: Format::Rgba8,
        srgb: false,
        header: engine::dds::ResolvedHeader::Dx10,
    };
    fs::write(
        &path,
        engine::dds::dds_bytes(&desc, &[vec![80; 64]]).unwrap(),
    )
    .unwrap();
    let (p, events) = plan(r);
    assert_eq!(p.shaders.values().next().unwrap().shader.id(), "stone");
    assert_eq!(
        p.kept_dds[&path].map.as_ref().unwrap().subtype,
        Some(Subtype::Gray)
    );
    assert!(events.iter().all(|e|!matches!(&e.kind,EventKind::SetResolved{warnings,..} if warnings.iter().any(|w|w.code==Code::ShaderMissingMap))));
    assert_eq!(run(p).0, 2);
}
#[test]
fn missing_warns_but_a_duplicate_blocks_both() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &["rock_n"]);
    r.overrides
        .push(parse_set("set:rock.shader=stone").unwrap());
    let (p, ev) = plan(r.clone());
    assert!(ev.iter().any(|e|matches!(&e.kind,EventKind::SetResolved{warnings,..} if warnings.iter().any(|w|w.code==Code::ShaderMissingMap&&w.message.contains("_DetailP")))));
    assert_eq!(run(p).0, 1);
    put(d.path(), "other_n");
    r.set_edits.push(SetEdit::Move {
        file: "textures/other_n.png".into(),
        to: "textures/rock".into(),
    });
    let (p, ev) = plan(r);
    assert_eq!(
        ev.iter()
            .filter_map(|e| match &e.kind {
                EventKind::SetResolved { warnings, .. } => Some(warnings),
                _ => None,
            })
            .flatten()
            .filter(|w| w.code == Code::InDuplicate
                && w.message.contains("rock_n.png")
                && w.message.contains("other_n.png"))
            .count(),
        1
    );
    assert_eq!(run(p), (0, 0));
}
#[test]
fn a_new_label_or_an_unmatched_group_changes_no_dds() {
    let d = tempfile::tempdir().unwrap();
    let r = req(d.path(), &["rock", "rock_n", "rock_detailp"]);
    let go = |text: String| {
        fs::write(d.path().join("targets/test.toml"), text).unwrap();
        run(plan(r.clone()).0)
    };
    assert_eq!(go(game()), (3, 0));
    let renamed = game()
        .replace("stone", "granite")
        .replace("Stone", "Granite");
    assert_eq!(go(renamed.clone()), (0, 3));
    let changed = renamed.replacen("type=\"gray\"", "type=\"normal\"", 1);
    assert_eq!(go(changed.clone()), (1, 2));
    assert_eq!(go(changed + &STONE.replace("DetailP", "Other")), (0, 3));
}

#[test]
fn a_joined_detail_is_not_a_bare_map() {
    let d = tempfile::tempdir().unwrap();
    let r = req(d.path(), &["rock", "rock_n", "rock_detail", "rock_detailp"]);
    let p = plan(r).0;
    assert!(job(&p, "rock_detailp.png")
        .set_key
        .ends_with("rock_detailp"));
}

#[test]
fn two_declared_slots_are_not_generated_rivals() {
    let d = tempfile::tempdir().unwrap();
    let r = req(
        d.path(),
        &[
            "rock",
            "rock_n",
            "rock_detailp",
            "rock_p_generated",
            "rock_p",
        ],
    );
    fs::write(
        d.path().join("targets/test.toml"),
        game()
            .replace("_e\"", "_p_generated\"")
            .replace("_m\"", "_p\""),
    )
    .unwrap();
    let p = plan(r).0;
    assert_eq!(p.jobs.len(), 5);
    assert_eq!(
        job(&p, "rock_p_generated.png").profile.subtype,
        Subtype::Gray
    );
}

#[test]
fn typing_a_loose_map_can_change_membership() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(
        d.path(),
        &["rock", "rock_n", "rock_detailp", "rock_metallic"],
    );
    r.project_config_inline = Some(ConfigFile::parse("", "test").unwrap());
    let s = Session::new().unwrap();
    let cancel = CancelToken::default();
    let p = s.plan_and_keep(r.clone(), &reporter(), &cancel).unwrap();
    assert_eq!(p.shaders.values().next().unwrap().shader.id(), "stone");
    let edit: toml::Table = toml::from_str("subtype='gray'").unwrap();
    let file = "textures/rock_metallic.png";
    r.project_config_inline
        .as_mut()
        .unwrap()
        .files
        .insert(file.into(), serde_json::to_value(&edit).unwrap());
    let full = plan(r.clone()).0;
    assert!(job(&full, "rock_detailp.png")
        .set_key
        .ends_with("rock_detailp"));
    assert!(s
        .replan_sets(&r, &[(file.into(), Some(edit))], &reporter(), &cancel)
        .is_err());
}

#[test]
fn partial_and_regroup_reuse_the_slot_reading() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &["rock", "rock_n", "rock_detailp", "wood_n"]);
    r.project_config_inline = Some(ConfigFile::parse("", "test").unwrap());
    let s = Session::new().unwrap();
    let cancel = CancelToken::default();
    let p = s.plan_and_keep(r.clone(), &reporter(), &cancel).unwrap();
    let key = job(&p, "rock.png").set_key.clone();
    let edit: toml::Table = toml::from_str("subtype='normal'").unwrap();
    let file = "textures/rock_detailp.png";
    r.project_config_inline
        .as_mut()
        .unwrap()
        .files
        .insert(file.into(), serde_json::to_value(&edit).unwrap());
    let fast = s
        .replan_sets(&r, &[(file.into(), Some(edit))], &reporter(), &cancel)
        .unwrap();
    assert!(fast.scope.contains(&key));
    let full = plan(r.clone()).0;
    for f in ["rock.png", "rock_n.png", "rock_detailp.png"] {
        assert_eq!(
            serde_json::to_value(job(&fast.plan, f)).unwrap(),
            serde_json::to_value(job(&full, f)).unwrap()
        );
    }
    r.set_edits.push(SetEdit::Move {
        file: file.into(),
        to: "textures/wood".into(),
    });
    let regroup = s
        .skeleton()
        .unwrap()
        .regroup(&Default::default(), r.set_edits.clone(), Default::default())
        .unwrap();
    let wood = regroup
        .sets
        .iter()
        .find(|(k, _)| k.ends_with("wood"))
        .unwrap();
    assert!(wood.1.suffixes.contains("detailp"));
    let after = plan(r).0;
    assert_eq!(
        job(&after, "wood_n.png")
            .shader
            .as_ref()
            .unwrap()
            .shader
            .id(),
        "stone"
    );
    assert!(job(&after, "rock.png")
        .shader
        .as_ref()
        .unwrap()
        .shader
        .builtin()
        .is_some());
}
#[test]
fn mesh_and_path_evidence_do_not_enter_group_profiles() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(
        d.path(),
        &[
            "landscape/rock",
            "landscape/rock_n",
            "landscape/rock_detailp",
        ],
    );
    let without = plan(r.clone()).0;
    for key in ["textures/landscape/rock", "textures/landscape/rock.dds"] {
        r.mesh_shaders.insert(key.into(), vec![Shader::Hair]);
        r.gras_diffuses.insert(key.into());
        r.gras_all_diffuses.insert(key.into());
        r.mesh_alpha.insert(
            key.into(),
            vec![MeshAlpha {
                blend: true,
                test: false,
                threshold: 120,
            }],
        );
        r.edge_evidence.insert(
            key.into(),
            engine::edge_evidence::EdgeEvidence {
                u_wrap: Some(true),
                v_wrap: Some(false),
            },
        );
    }
    r.cs_txst_sets.insert("textures/landscape/rock".into());
    let p = plan(r).0;
    for j in &p.jobs {
        assert_eq!(j.shader.as_ref().unwrap().shader.id(), "stone");
        assert_eq!(
            serde_json::to_value(&j.profile).unwrap(),
            serde_json::to_value(
                &job(&without, j.input.file_name().unwrap().to_str().unwrap()).profile
            )
            .unwrap()
        );
        assert!(j.profile.edge_evidence.is_none());
    }
    assert_eq!(job(&p, "rock.png").profile.subtype, Subtype::Diffuse);
}

#[test]
fn unrelated_endings_stay_separate_under_a_hand_pick() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &["rock", "rock_n", "rock_polish"]);
    r.overrides
        .push(parse_set("set:rock.shader=stone").unwrap());
    let p = plan(r).0;
    assert!(job(&p, "rock_polish.png").set_key.ends_with("rock_polish"));
    assert_eq!(
        job(&p, "rock_n.png").shader.as_ref().unwrap().shader.id(),
        "stone"
    );
}

#[test]
fn hand_helpers_can_still_join_by_base() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &["rock", "rock_n", "rock_detailp", "rock_mask"]);
    for s in [
        "file:**/rock_mask.png.helper.role=opacity",
        "file:**/rock_mask.png.helper.fills=[\"diffuse.a\"]",
        "file:**/rock.png.alpha.policy=blend",
    ] {
        r.overrides.push(parse_set(s).unwrap());
    }
    let p = plan(r).0;
    let j = job(&p, "rock.png");
    assert_eq!(j.shader.as_ref().unwrap().shader.id(), "stone");
    assert!(j
        .fill
        .as_ref()
        .is_some_and(|f| f.source.path.ends_with("rock_mask.png")));
    assert_eq!(run(p).0, 3);
}

#[test]
fn an_earlier_in_place_output_does_not_duplicate_a_renamed_slot() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(
        d.path(),
        &["rock", "rock_n", "rock_detailp", "rock_normalgl"],
    );
    r.set_export(d.path().join("in"));
    let first = plan(r.clone()).0;
    assert_eq!(run(first).0, 4);
    let next = plan(r).0;
    assert!(
        next.skipped
            .iter()
            .all(|s| s.code != Some(Code::InDuplicate)),
        "{:?}",
        next.skipped
    );
    assert_eq!(run(next), (0, 4));
}

#[test]
fn only_a_requested_fill_is_made() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(
        d.path(),
        &["rock", "rock_n", "rock_detailp", "rock_opacity"],
    );
    let p = plan(r.clone()).0;
    assert!(job(&p, "rock.png").fill.is_none());
    r.overrides
        .push(parse_set("file:**/rock.png.alpha.policy=blend").unwrap());
    r.overrides
        .push(parse_set("file:**/rock_opacity.png.helper.fills=[\"diffuse.a\"]").unwrap());
    let p = plan(r).0;
    assert!(job(&p, "rock.png").fill.is_some());
    assert_eq!(run(p).0, 3);
}

#[test]
fn no_built_in_companions_bakes_or_derive_for_groups() {
    let d = tempfile::tempdir().unwrap();
    let r = req(
        d.path(),
        &[
            "rock",
            "rock_n",
            "rock_detailp",
            "rock_m",
            "rock_height",
            "rock_metallic",
            "rock_opacity",
        ],
    );
    let text = game()
        .replace("type=\"diffuse\"", "type=\"pbr_albedo\"")
        .replace(
            "suffix=\"_N\",type=\"gray\"",
            "suffix=\"_N\",type=\"pbr_normal\"",
        )
        .replace(
            "suffix=\"_DetailP\",type=\"gray\"",
            "suffix=\"_DetailP\",type=\"rmaos\"",
        )
        .replace(
            "suffix=\"_m\",type=\"normal\"",
            "suffix=\"_m\",type=\"msn\"",
        );
    fs::write(d.path().join("targets/test.toml"), text).unwrap();
    let (p, ev) = plan(r);
    assert!(engine::also::derive_sets(&p, &Default::default())
        .0
        .is_empty());
    let main = job(&p, "rock.png").shader.as_ref().unwrap();
    assert_eq!(main.shader.id(), "stone");
    assert!(p
        .jobs
        .iter()
        .all(|j| j.bake.is_none() && j.pack.is_none() && j.fill.is_none() && j.derive.is_none()));
    assert!(p
        .jobs
        .iter()
        .flat_map(|j| &j.warnings)
        .all(|w| w.code != Code::SetMissingCompanion));
    assert!(ev
        .iter()
        .all(|e| !matches!(&e.kind, EventKind::SetResolved { bake: true, .. })));
}

#[test]
fn a_group_cannot_take_a_map_from_an_explicit_ordinary_set() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &["rock", "rock_n", "rock_detailp"]);
    r.overrides.push(parse_set("set:rock.shader=hair").unwrap());
    let p = plan(r.clone()).0;
    assert!(job(&p, "rock_detailp.png")
        .set_key
        .ends_with("rock_detailp"));
    assert_eq!(
        job(&p, "rock_n.png").shader.as_ref().unwrap().shader,
        Shader::Hair
    );
    r.overrides[0] = parse_set("set:rock_detailp.shader=stone").unwrap();
    let p = plan(r).0;
    assert_eq!(
        job(&p, "rock_detailp.png")
            .shader
            .as_ref()
            .unwrap()
            .shader
            .id(),
        "stone"
    );
    assert!(job(&p, "rock_n.png")
        .shader
        .as_ref()
        .unwrap()
        .shader
        .builtin()
        .is_some());
}
