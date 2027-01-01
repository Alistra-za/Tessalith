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

fn target(d: &Path, groups: &str) {
    fs::write(d.join("targets/test.toml"), format!("{BASE}{groups}")).unwrap();
}
const NESTED: &str = r#"
[[group]]
id="g1"
name="First"
slots=[{suffix="_detail_p",type="normal",required=true}]
[[group]]
id="g2"
name="Second"
slots=[{suffix="",type="diffuse",required=true},{suffix="_p",type="gray",required=true},{suffix="_x",type="gray",required=true}]
"#;
fn move_to(file: &str, to: &str) -> SetEdit {
    SetEdit::Move {
        file: format!("textures/{file}.png"),
        to: format!("textures/{to}"),
    }
}
fn rename(from: &str, to: &str) -> SetEdit {
    SetEdit::Rename {
        from: format!("textures/{from}"),
        to: format!("textures/{to}"),
    }
}
fn picked<'a>(p: &'a Plan, file: &str) -> &'a str {
    job(p, file).shader.as_ref().unwrap().shader.id()
}

#[test]
fn review_nested_endings_are_local_to_each_group() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &["rock_detail", "rock_detail_p", "rock_detail_x"]);
    target(d.path(), NESTED);
    for hand in [false, true] {
        if hand {
            r.overrides
                .push(parse_set("set:rock_detail.shader=g2").unwrap());
        }
        let (p, events) = plan(r.clone());
        for file in ["rock_detail.png", "rock_detail_p.png", "rock_detail_x.png"] {
            assert_eq!(picked(&p, file), "g2", "{file}, hand={hand}");
        }
        assert_eq!(job(&p, "rock_detail_p.png").profile.subtype, Subtype::Gray);
        assert!(events.iter().all(|e|!matches!(&e.kind,EventKind::SetResolved{warnings,..} if warnings.iter().any(|w|w.code==Code::ShaderMissingMap))));
    }
}

#[test]
fn review_rejected_sets_match_ordinary_plans() {
    let d = tempfile::tempdir().unwrap();
    let r = req(d.path(), &[]);
    for stem in ["rock", "a/big_rock", "ñ/Öl", "textures2/under_score"] {
        for end in [
            "",
            "_x",
            "_detail",
            "_detail_n",
            "_detail_p",
            "_extra",
            "_extra_n",
            "_extra_p",
        ] {
            put(d.path(), &format!("{stem}{end}"));
        }
    }
    target(d.path(), "");
    let (base, base_ev) = plan(r.clone());
    for mid in ["detail", "extra"] {
        for tail in ["p", "n"] {
            for hand in [false, true] {
                let mut r = r.clone();
                let extra = format!(",{{suffix='_{mid}_{tail}',type='gray'}}");
                let mut groups=String::from("[[group]]\nid='stone'\nname='Stone'\nslots=[{suffix='',type='diffuse',required=true},{suffix='_x',type='gray',required=true}");
                if hand {
                    r.overrides
                        .push(parse_set("set:rock.shader=stone").unwrap());
                    groups.push_str("]\n[[group]]\nid='metal'\nname='Metal'\nslots=[{suffix='_unused',type='gray',required=true}");
                }
                groups.push_str(&extra);
                groups.push(']');
                target(d.path(), &groups);
                let (p, ev) = plan(r);
                // Only the explicit pick consumes the singleton rock_x. Check every other
                // ordinary set against the complete, unfiltered plan without groups.
                let ordinary = |key: &str| {
                    !hand || !(key.ends_with("/textures/rock") || key.ends_with("/textures/rock_x"))
                };
                let jobs = |p: &Plan| {
                    p.jobs
                        .iter()
                        .filter(|j| ordinary(&j.set_key))
                        .map(|j| serde_json::to_value(j).unwrap())
                        .collect::<Vec<_>>()
                };
                let sets = |ev: &[EngineEvent]| {
                    ev.iter()
                        .filter_map(|e| {
                            if let EventKind::SetResolved {
                                members,
                                warnings,
                                shader,
                                ..
                            } = &e.kind
                            {
                                let key = e.set.as_ref()?;
                                if !ordinary(key) {
                                    return None;
                                }
                                Some((
                                    key.clone(),
                                    members.clone(),
                                    warnings.clone(),
                                    shader.clone(),
                                ))
                            } else {
                                None
                            }
                        })
                        .collect::<Vec<_>>()
                };
                assert_eq!(sets(&ev), sets(&base_ev), "{groups}");
                assert_eq!(jobs(&p), jobs(&base));
            }
        }
    }
}

#[test]
fn review_renamed_hand_pick_does_not_take_polish() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &["rock", "rock_n", "rock_polish"]);
    r.set_edits.push(rename("rock", "boulder"));
    r.set_shaders
        .insert("textures/boulder".into(), "stone".parse().unwrap());
    let p = plan(r).0;
    assert!(job(&p, "rock_polish.png").set_key.ends_with("rock_polish"));
    assert_eq!(picked(&p, "rock.png"), "stone");
}

#[test]
fn review_moved_extension_leaves_the_landscape_join_alone() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(
        d.path(),
        &[
            "landscape/a",
            "landscape/a_n",
            "landscape/a_detail_n",
            "landscape/a_detailp",
            "landscape/b",
            "landscape/b_n",
        ],
    );
    target(
        d.path(),
        &STONE.replace(" {suffix=\"_detail_n\",type=\"diffuse\"},", ""),
    );
    r.set_edits
        .push(move_to("landscape/a_detailp", "landscape/b"));
    let p = plan(r).0;
    assert_eq!(picked(&p, "b.png"), "stone");
    assert_eq!(job(&p, "a_detail_n.png").set_key, job(&p, "a.png").set_key);
    assert_eq!(
        job(&p, "a_detail_n.png").profile.subtype,
        Subtype::DetailNormal
    );
}

#[test]
fn review_a_shared_slot_is_typed_for_its_borrower_too() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(
        d.path(),
        &[
            "rock",
            "rock_n",
            "rock_detailp",
            "rock_roughness",
            "wall",
            "wall_n",
        ],
    );
    let file = "textures/rock_roughness.png";
    r.set_edits.push(SetEdit::Share {
        file: file.into(),
        to: "textures/wall".into(),
    });
    r.project_config_inline = Some(ConfigFile::parse("", "test").unwrap());
    let s = Session::new().unwrap();
    let c = CancelToken::default();
    let p = s.plan_and_keep(r.clone(), &reporter(), &c).unwrap();
    assert_eq!(job(&p, "rock_roughness.png").profile.subtype, Subtype::Gray);
    assert_eq!(job(&p, "wall.png").profile.subtype, Subtype::Diffuse);
    assert_eq!(job(&p, "wall_n.png").profile.subtype, Subtype::Normal);
    let edit: toml::Table = toml::from_str("subtype='diffuse'").unwrap();
    r.project_config_inline
        .as_mut()
        .unwrap()
        .files
        .insert(file.into(), serde_json::to_value(&edit).unwrap());
    let fast = s
        .replan_sets(&r, &[(file.into(), Some(edit))], &reporter(), &c)
        .unwrap();
    let full = plan(r).0;
    for name in ["wall.png", "wall_n.png", "rock_roughness.png"] {
        let expected = job(&full, name);
        let part = if fast.scope.contains(&expected.set_key) {
            &fast.plan
        } else {
            &p
        };
        assert_eq!(
            serde_json::to_value(job(part, name)).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
    }
}

fn dds(path: &Path) {
    let desc = engine::dds::DdsDesc {
        width: 4,
        height: 4,
        format: Format::Rgba8,
        srgb: false,
        header: engine::dds::ResolvedHeader::Dx10,
    };
    fs::write(
        path,
        engine::dds::dds_bytes(&desc, &[vec![80; 64]]).unwrap(),
    )
    .unwrap();
}

#[test]
fn review_only_a_writer_hides_its_earlier_dds() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &["rock", "rock_n", "rock_detailp"]);
    r.set_export(d.path().join("in"));
    let path = d.path().join("in/textures/rock_n.dds");
    dds(&path);
    r.set_edits.push(SetEdit::NoSet {
        file: "textures/rock_n.png".into(),
    });
    let p = plan(r).0;
    assert_eq!(picked(&p, "rock.png"), "stone");
    assert_eq!(
        p.kept_dds[&path].map.as_ref().unwrap().subtype,
        Some(Subtype::Gray)
    );
}

#[test]
fn review_an_ingredient_does_not_hide_a_real_extra_map() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(
        d.path(),
        &["rock", "rock_n", "rock_detailp", "rock_metallic"],
    );
    r.set_export(d.path().join("in"));
    dds(&d.path().join("in/textures/rock_metallic.dds"));
    assert_ne!(picked(&plan(r).0, "rock.png"), "stone");
}

#[test]
fn review_no_set_cannot_trigger_an_automatic_pick() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &["rock_detailp"]);
    target(d.path(),"[[group]]\nid='stone'\nname='Stone'\nslots=[{suffix='_detailp',type='gray',required=true}]");
    r.set_edits.push(SetEdit::NoSet {
        file: "textures/rock_detailp.png".into(),
    });
    assert!(plan(r)
        .0
        .shaders
        .values()
        .all(|s| s.shader.builtin().is_some()));
}

#[test]
fn review_edits_can_address_an_ordinary_extension_set() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &["rock_n", "rock_g", "rock_detailp"]);
    r.set_edits.push(move_to("rock_n", "rock_detailp"));
    let p = plan(r).0;
    assert_eq!(picked(&p, "rock_detailp.png"), "stone");
    assert_eq!(job(&p, "rock_n.png").profile.subtype, Subtype::Gray);
}
#[test]
fn review_edits_can_address_a_renamed_singleton() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &["rock_detailp", "other_n"]);
    r.set_edits = vec![
        rename("rock_detailp", "myrock"),
        move_to("other_n", "myrock"),
    ];
    let p = plan(r).0;
    assert_eq!(picked(&p, "rock_detailp.png"), "stone");
    assert!(job(&p, "other_n.png").set_key.ends_with("myrock"));
}
#[test]
fn review_a_renamed_group_only_set_still_accepts_moves() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &["rock_x", "rock_y", "other_n"]);
    target(d.path(),"[[group]]\nid='stone'\nname='Stone'\nslots=[{suffix='_x',type='gray',required=true},{suffix='_y',type='gray',required=true},{suffix='_n',type='gray'}]");
    r.set_edits = vec![rename("rock", "myrock"), move_to("other_n", "myrock")];
    let p = plan(r).0;
    assert_eq!(picked(&p, "rock_x.png"), "stone");
    assert!(job(&p, "other_n.png").set_key.ends_with("myrock"));
}
#[test]
fn review_a_cubemap_slot_named_px_is_a_single_cross() {
    let d = tempfile::tempdir().unwrap();
    let r = req(d.path(), &["sky_px"]);
    target(
        d.path(),
        "[[group]]\nid='sky'\nname='Sky'\nslots=[{suffix='_px',type='cubemap',required=true}]",
    );
    image::RgbImage::new(64, 48)
        .save(d.path().join("in/textures/sky_px.png"))
        .unwrap();
    let p = plan(r).0;
    let j = job(&p, "sky_px.png");
    assert!(j.output.ends_with("sky_px.dds"), "{j:?}");
    assert_eq!(j.cube.as_ref().unwrap().layout, CubeLayout::Hcross);
    assert_eq!(run(p).0, 1);
}
#[test]
fn review_fill_analysis_uses_the_slot_type() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &["rock_x", "rock_mask"]);
    target(
        d.path(),
        "[[group]]\nid='stone'\nname='Stone'\nslots=[{suffix='_x',type='normal',required=true}]",
    );
    for x in [
        "file:**/rock_mask.png.helper.role=specular",
        "file:**/rock_mask.png.helper.fills=[\"n.a\"]",
    ] {
        r.overrides.push(parse_set(x).unwrap());
    }
    let s = Session::new().unwrap();
    let p = s
        .plan_and_keep(r, &reporter(), &CancelToken::default())
        .unwrap();
    let j = job(&p, "rock_x.png");
    assert!(j.fill.is_some(), "{j:?}");
    assert!(s
        .cache()
        .analysis(j)
        .unwrap()
        .checks
        .unwrap()
        .curl
        .is_some());
}

#[test]
fn review_auto_cannot_take_a_required_member_of_a_hand_pick() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(
        d.path(),
        &["rock_y", "rock_detail", "rock_detail_p", "rock_detail_x"],
    );
    target(d.path(), &NESTED.replace("_detail_p", "_detail_x"));
    r.overrides
        .push(parse_set("set:rock_detail.shader=g2").unwrap());
    let p = plan(r).0;
    assert_eq!(picked(&p, "rock_detail_x.png"), "g2");
    assert_eq!(job(&p, "rock_detail_p.png").profile.subtype, Subtype::Gray);
    assert!(job(&p, "rock_y.png").set_key.ends_with("rock_y"));
}

#[test]
fn review_losing_a_required_map_returns_a_built_in_member_to_its_own_set() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(
        d.path(),
        &[
            "rock_n",
            "rock_detailp",
            "rock_detail_n",
            "rock_detail_p",
            "hill_n",
        ],
    );
    r.set_edits.push(move_to("rock_detailp", "hill"));
    let p = plan(r).0;
    assert_eq!(picked(&p, "hill_n.png"), "stone");
    assert!(job(&p, "rock_detail_n.png")
        .set_key
        .ends_with("rock_detail"));
    assert_eq!(
        job(&p, "rock_detail_n.png").profile.subtype,
        Subtype::Normal
    );
}

const XY: &str = r#"
[[group]]
id="stone"
name="Stone"
slots=[{suffix="",type="gray",required=true},{suffix="_x",type="gray",required=true}]
"#;
const LAND: &str = r#"
[[group]]
id="stone"
name="Stone"
slots=[{suffix="",type="diffuse",required=true},{suffix="_n",type="normal",required=true},{suffix="_x",type="gray",required=true}]
"#;

fn ordinary_plan(stems: &[&str], groups: &str) {
    let d = tempfile::tempdir().unwrap();
    let r = req(d.path(), stems);
    target(d.path(), "");
    let (base, base_events) = plan(r.clone());
    target(d.path(), groups);
    let (got, events) = plan(r);
    let sets = |events: &[EngineEvent]| {
        events
            .iter()
            .filter_map(|e| {
                let EventKind::SetResolved {
                    members,
                    shader,
                    warnings,
                    ..
                } = &e.kind
                else {
                    return None;
                };
                Some((
                    e.set.clone(),
                    members.clone(),
                    shader.clone(),
                    warnings.clone(),
                ))
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(sets(&events), sets(&base_events), "{stems:?}");
    assert_eq!(got.jobs.len(), base.jobs.len());
    for (j, b) in got.jobs.iter().zip(&base.jobs) {
        assert_eq!(
            serde_json::to_value(j).unwrap(),
            serde_json::to_value(b).unwrap()
        );
    }
}

#[test]
fn round2_no_partial_takeover_of_an_ordinary_set() {
    let stone = XY
        .replace(
            "type=\"gray\",required=true},{suffix=\"_x\"",
            "type=\"diffuse\",required=true},{suffix=\"_x\"",
        )
        .replace("}]", "},{suffix='_detail_p',type='gray'}]");
    ordinary_plan(
        &[
            "rock",
            "rock_x",
            "rock_detail",
            "rock_detail_n",
            "rock_detail_p",
        ],
        &stone,
    );
    // Without a bare detail, the detail normal and height still belong together.
    ordinary_plan(
        &["rock", "rock_x", "rock_detail_n", "rock_detail_p"],
        &stone,
    );
}

const OVERLAP: &str = r#"
[[group]]
id="g1"
name="Short"
slots=[{suffix="",type="diffuse",required=true},{suffix="_z",type="gray",required=true},{suffix="_detail_p",type="gray",required=true}]
[[group]]
id="g2"
name="Long"
slots=[{suffix="",type="diffuse",required=true},{suffix="_p",type="gray",required=true},{suffix="_x",type="gray",required=true}]
"#;
const COLOR: &str = r#"
[[group]]
id="g3"
name="Colour"
slots=[{suffix="_base_color",type="diffuse",required=true},{suffix="_x",type="gray",required=true}]
[[group]]
id="g4"
name="Other"
slots=[{suffix="",type="diffuse",required=true},{suffix="_color",type="gray",required=true},{suffix="_y",type="gray",required=true}]
"#;
#[test]
fn round2_overlapping_candidates_leave_the_maps_ordinary() {
    ordinary_plan(
        &[
            "rock",
            "rock_z",
            "rock_detail",
            "rock_detail_p",
            "rock_detail_x",
        ],
        OVERLAP,
    );
    ordinary_plan(
        &["rock", "rock_z", "rock_deep_p", "rock_deep_x"],
        &OVERLAP.replace("_detail_p", "_deep_p").replace(
            "suffix=\"\",type=\"diffuse\",required=true",
            "suffix=\"\",type=\"diffuse\"",
        ),
    );
}

#[test]
fn round2_own_and_incoming_count_equally() {
    ordinary_plan(
        &["rock_base_color", "rock_x", "rock_base", "rock_base_y"],
        COLOR,
    );
}

#[test]
fn round2_bare_names_agree_in_a_plan_and_without_a_plan() {
    for suffix in ["wet", "detail", "detailnorm"] {
        let d = tempfile::tempdir().unwrap();
        let stem = format!("stone_{suffix}");
        let mut r = req(d.path(), &[&stem, &format!("{stem}_x")]);
        target(d.path(), XY);
        for hand in [false, true] {
            if hand {
                r.overrides
                    .push(parse_set(&format!("set:{stem}.shader=stone")).unwrap());
            }
            let p = plan(r.clone()).0;
            let j = job(&p, &format!("{stem}.png"));
            assert_eq!(j.profile.subtype, Subtype::Gray, "{stem}");
            assert_eq!(j.shader.as_ref().unwrap().shader.id(), "stone");
            let rules = p.rules.as_ref().unwrap();
            assert_eq!(
                rules.group_slot("stone", &stem, &Default::default()),
                Some(0)
            );
            assert_eq!(
                rules.group_types(&stem).collect::<Vec<_>>(),
                [Subtype::Gray]
            );
        }
    }
}

fn remove_map(stem: &str) -> SetEdit {
    SetEdit::Remove {
        file: format!("textures/{stem}.png"),
    }
}

#[test]
fn round2_released_members_get_their_own_pick() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &["rock", "rock_x", "rock_y"]);
    target(
        d.path(),
        r#"
[[group]]
id="stone"
name="Stone"
slots=[{suffix="",type="diffuse",required=true},{suffix="_x",type="gray",required=true},{suffix="_y",type="gray",required=true}]
[[group]]
id="solo_y"
name="Solo"
slots=[{suffix="_y",type="normal",required=true}]
"#,
    );
    assert_eq!(picked(&plan(r.clone()).0, "rock.png"), "stone");
    r.set_edits.push(remove_map("rock_x"));
    for hand in [false, true] {
        if hand {
            r.set_shaders
                .insert("textures/rock_y".into(), "solo_y".parse().unwrap());
        }
        let p = plan(r.clone()).0;
        let j = job(&p, "rock_y.png");
        assert_eq!(picked(&p, "rock_y.png"), "solo_y");
        assert_eq!(j.profile.subtype, Subtype::Normal);
        assert_eq!(
            j.shader.as_ref().unwrap().provenance == ShaderOrigin::Set,
            hand
        );
    }
}

#[test]
fn round2_an_edit_that_makes_a_group_returns_the_companion() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(
        d.path(),
        &[
            "landscape/a",
            "landscape/a_n",
            "landscape/a_detail_n",
            "landscape/other_x",
        ],
    );
    target(d.path(), LAND);
    r.set_edits
        .push(move_to("landscape/other_x", "landscape/a"));
    let (p, events) = plan(r);
    assert_eq!(picked(&p, "a.png"), "stone");
    assert!(job(&p, "a_detail_n.png").set_key.ends_with("/a_detail"));
    assert!(events.iter().all(|e|!matches!(&e.kind,EventKind::SetResolved{warnings,..} if warnings.iter().any(|w|w.code==Code::InDuplicate))));
    assert_eq!(run(p).0, 4);
}

#[test]
fn round2_partial_reuses_the_pre_edit_companion_decision() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(
        d.path(),
        &[
            "landscape/a",
            "landscape/a_n",
            "landscape/a_detail_n",
            "landscape/a_x",
            "landscape/c",
        ],
    );
    target(d.path(), LAND);
    r.set_edits.push(remove_map("landscape/a_x"));
    r.project_config_inline = Some(ConfigFile::parse("", "test").unwrap());
    let s = Session::new().unwrap();
    let c = CancelToken::default();
    let p = s.plan_and_keep(r.clone(), &reporter(), &c).unwrap();
    assert_eq!(
        job(&p, "a_detail_n.png").profile.subtype,
        Subtype::DetailNormal
    );
    let file = "textures/landscape/c.png";
    let edit: toml::Table = toml::from_str("format='rgba8'").unwrap();
    r.project_config_inline
        .as_mut()
        .unwrap()
        .files
        .insert(file.into(), serde_json::to_value(&edit).unwrap());
    let fast = s
        .replan_sets(&r, &[(file.into(), Some(edit))], &reporter(), &c)
        .unwrap();
    let full = plan(r).0;
    assert_eq!(
        serde_json::to_value(job(&fast.plan, "c.png")).unwrap(),
        serde_json::to_value(job(&full, "c.png")).unwrap()
    );
}

#[test]
fn round2_word_final_sigma_uses_the_set_key_fold() {
    let d = tempfile::tempdir().unwrap();
    let r = req(d.path(), &["\u{3b1}\u{3a3}", "\u{3b1}\u{3a3}_x"]);
    target(d.path(), &XY.replacen("gray", "diffuse", 1));
    assert_eq!(picked(&plan(r).0, "\u{3b1}\u{3a3}.png"), "stone");
}

#[test]
fn round2_generated_plans_do_not_depend_on_spelling_order() {
    use std::collections::BTreeMap;
    let mut seed = 91_u32;
    let tails = [
        "",
        "_x",
        "_y",
        "_z",
        "_detail",
        "_detail_n",
        "_detail_p",
        "_detail_x",
        "_base",
        "_base_color",
        "_base_y",
        "_base_n",
        "_coat",
        "_coat_p",
        "_coat_x",
    ];
    let cases: Vec<_> = (0..48)
        .map(|i| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let bits = if i == 0 { 0x702 } else { seed >> 9 };
            tails
                .iter()
                .enumerate()
                .filter(|(n, _)| bits & (1 << n) != 0)
                .map(|(_, s)| *s)
                .collect::<Vec<_>>()
        })
        .collect();
    let groups = format!(
        "{}{}{}",
        COLOR,
        OVERLAP,
        OVERLAP
            .replace("g1", "g5")
            .replace("g2", "g6")
            .replace("_detail_p", "_coat_p")
            .replace("_z", "_y")
            .replace("_x", "_coat_x")
    );
    let mut blocks = groups.split("[[group]]").skip(1).collect::<Vec<_>>();
    blocks.reverse();
    let reversed = blocks
        .into_iter()
        .map(|body| {
            let id = body.split("id=\"g").nth(1).unwrap().as_bytes()[0] - b'0';
            format!(
                "[[group]]{}",
                body.replace(&format!("id=\"g{id}\""), &format!("id=\"g{}\"", 7 - id))
            )
        })
        .collect::<String>();
    let compare = |reverse: bool| {
        let d = tempfile::tempdir().unwrap();
        let r = req(d.path(), &[]);
        let mut ids = BTreeMap::new();
        for (i, t) in cases.iter().enumerate() {
            let n = if reverse { cases.len() - 1 - i } else { i };
            let id = format!("s{n:02}");
            ids.insert(id.clone(), i);
            for tail in t {
                put(d.path(), &format!("{id}/rock{tail}"));
            }
        }
        target(d.path(), "");
        let base = plan(r.clone()).0;
        target(d.path(), if reverse { &reversed } else { &groups });
        let (p, ev) = plan(r);
        let mut snapshots = BTreeMap::<usize, Vec<_>>::new();
        let mut ordinary = Vec::new();
        for j in &p.jobs {
            let pick = j.shader.as_ref().unwrap();
            if pick.shader.builtin().is_some() {
                ordinary.push(j.input.as_path());
            }
            let name = j.input.file_name().unwrap();
            let dir = j
                .input
                .parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap();
            let mut shader = pick.shader.id().to_owned();
            if reverse && pick.shader.builtin().is_none() {
                shader = format!("g{}", 7 - (shader.as_bytes()[1] - b'0'));
            }
            snapshots
                .entry(ids[dir])
                .or_default()
                .push(serde_json::json!([
                    name,
                    j.set_key.rsplit('/').next(),
                    j.output.file_name(),
                    j.profile,
                    shader,
                    j.warnings.iter().map(|w| w.code).collect::<Vec<_>>()
                ]));
        }
        // Any ordinary set left after automatic joins must be intact, in discovery order.
        let untouched = |key: &str| {
            p.shaders
                .get(key)
                .is_some_and(|pick| pick.shader.builtin().is_some())
        };
        let expected = base
            .jobs
            .iter()
            .filter(|j| untouched(&j.set_key))
            .collect::<Vec<_>>();
        assert_eq!(
            ordinary,
            expected
                .iter()
                .map(|j| j.input.as_path())
                .collect::<Vec<_>>()
        );
        for (a, b) in p
            .jobs
            .iter()
            .filter(|j| untouched(&j.set_key))
            .zip(expected)
        {
            assert_eq!(
                serde_json::to_value(a).unwrap(),
                serde_json::to_value(b).unwrap()
            );
        }
        for e in ev {
            if let EventKind::SetResolved {
                warnings,
                shader: Some(pick),
                ..
            } = e.kind
            {
                if pick.shader.builtin().is_none() {
                    assert!(
                        warnings.iter().all(|w| w.code != Code::ShaderMissingMap),
                        "{warnings:?}"
                    );
                }
            }
        }
        snapshots
    };
    assert_eq!(compare(false), compare(true));
}

#[test]
fn round2_a_no_set_sibling_does_not_prevent_taking_the_whole_set() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(
        d.path(),
        &["rock", "rock_x", "rock_detail_n", "rock_detail_p"],
    );
    target(
        d.path(),
        &XY.replace("}]", "},{suffix='_detail_p',type='gray'}]"),
    );
    r.set_edits.push(SetEdit::NoSet {
        file: "textures/rock_detail_n.png".into(),
    });
    let p = plan(r).0;
    assert_eq!(picked(&p, "rock.png"), "stone");
    assert_eq!(job(&p, "rock_detail_p.png").profile.subtype, Subtype::Gray);
}

#[test]
fn round2_an_edited_group_also_returns_a_skin_wet_companion() {
    let d = tempfile::tempdir().unwrap();
    let mut r = req(d.path(), &["a", "a_n", "a_rfaos", "a_wet", "other_x"]);
    target(
        d.path(),
        &LAND.replace("}]", "},{suffix='_rfaos',type='gray'}]"),
    );
    assert!(job(&plan(r.clone()).0, "a_wet.png").set_key.ends_with("/a"));
    r.set_edits.push(move_to("other_x", "a"));
    let p = plan(r).0;
    assert_eq!(picked(&p, "a.png"), "stone");
    assert!(job(&p, "a_wet.png").set_key.ends_with("/a_wet"));
}
