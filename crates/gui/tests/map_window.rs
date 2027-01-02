//! Note XI. Real type and target folders beside the window, including live edits.
use crate::{
    settings_tab::{harness, target_window},
    support::*,
};
use eframe::egui::accesskit::Role;
use egui_kittest::{
    kittest::{NodeT as _, Queryable},
    Harness,
};
use sdc_gui::model::AppModel;
use std::{fs, path::Path};

const KEY: &str = "textures/a/wall_n.png";
const DETAIL:&str="schema_version=1\nname='Stone relief'\nlayout='normal_ag'\nformat='bc7'\n[normal]\nfrom='_slope'\n[r]\nkind='roughness'\nfrom='_grain'\n[b]\nkind='gloss'\nneutral=90";
const CFG: &str = "[files.'textures/a/wall_n.png']\nsubtype='detail-pack'";
type H = Harness<'static, AppModel>;
fn window(at: &Path, cfg: &str) -> AppModel {
    fs::create_dir_all(at.join("targets")).unwrap();
    fs::create_dir_all(at.join("types")).unwrap();
    fs::write(at.join("types/detail-pack.toml"), DETAIL).unwrap();
    let root = crate::command_check::small(at, cfg, "");
    let mut m = target_window(&root, &at.join("targets"));
    m.dialog = None;
    m.select_item(KEY);
    m
}
fn search(h: &mut H, q: &str) {
    h.get_by_role_and_label(Role::ComboBox, "Texture type")
        .click();
    h.run();
    h.query_all_by_role(Role::TextInput)
        .find(|n| n.is_focused())
        .unwrap()
        .type_text(q);
    h.run();
    h.get_by_label("Your types");
}
#[test]
fn search_a_large_folder_by_id_and_name() {
    let d = tempfile::tempdir().unwrap();
    let types = d.path().join("types");
    fs::create_dir(&types).unwrap();
    let long = "Z".repeat(64);
    for i in 0..199 {
        fs::write(
            types.join(format!("map-{i}.toml")),
            DETAIL.replace("Stone relief", &format!("Choice {i}")),
        )
        .unwrap();
    }
    let m = window(d.path(), "");
    fs::write(
        types.join("detail-pack.toml"),
        DETAIL.replace("Stone relief", &long),
    )
    .unwrap();
    let mut h = harness(m, 1100.);
    h.state_mut().reload_changed();
    idle_long(h.state_mut());
    h.run();
    search(&mut h, "detail-pack");
    h.get_by_label(&long).hover();
    h.run();
    h.get_by_label_contains("normal_ag");
    h.get_by_label(&long).click();
    h.run();
    idle_long(h.state_mut());
    h.run();
    assert_eq!(
        h.get_by_role_and_label(Role::ComboBox, "Texture type")
            .value(),
        Some(long)
    );
    search(&mut h, "choice 197");
    h.get_by_label("Choice 197");
}
#[test]
fn current_value_channels_and_preview() {
    let d = tempfile::tempdir().unwrap();
    let m = window(d.path(), CFG);
    let mut h = harness(m, 1280.);
    assert_eq!(
        h.get_by_role_and_label(Role::ComboBox, "Texture type")
            .value()
            .as_deref(),
        Some("Stone relief")
    );
    h.get_by_role_and_label(
        Role::DisclosureTriangle,
        "Alpha, collapsed: Set by detail-pack.toml",
    );
    for name in ["R  Roughness", "G  Normal Y", "B  Gloss", "A  Normal X"] {
        assert!(h.query_all_by_label(name).count() >= 1, "{name}");
    }
    h.state_mut().double_click_item(KEY);
    idle_long(h.state_mut());
    h.run();
    h.get_by_label("Normal AG").click();
    h.run();
    assert_eq!(
        h.state().view.channel,
        sdc_gui::model::view::Channel::NormalAg
    );
    assert!(h.query_by_label("α-mask").is_none());
}

fn focus(h: &mut H) {
    let ctx = h.ctx.clone();
    let m = h.state_mut();
    m.check_sources_on_focus(&ctx);
    m.source_looks.settle();
    m.poll();
    idle_long(m);
    h.run();
}
#[test]
fn presets_bind_by_id_and_keep_a_missing_table() {
    let d = tempfile::tempdir().unwrap();
    let mut m = window(d.path(), CFG);
    let presets = d.path().join("presets");
    fs::create_dir(&presets).unwrap();
    m.user_presets = Some(presets.clone());
    let file = presets.join("mine.toml");
    let src="schema_version=1\nid='mine'\nversion='1.0.0'\nbase='cs-quality'\n[subtypes.detail-pack]\nformat='bc3'\n";
    fs::write(&file, src).unwrap();
    m.open_presets();
    m.presets_model().select("mine");
    let mut h = harness(m, 1280.);
    let st = h
        .state()
        .item(KEY)
        .unwrap()
        .job
        .as_ref()
        .unwrap()
        .profile
        .subtype;
    let pm = h.state_mut().presets_model();
    assert_eq!(
        pm.row(st).unwrap().profile.as_ref().unwrap().format,
        engine::config::Format::Bc3
    );
    let (path, hash) = pm.delete_seen().unwrap();
    fs::remove_file(d.path().join("types/detail-pack.toml")).unwrap();
    focus(&mut h);
    let pm = h.state_mut().presets_model();
    assert!(!pm.deletable());
    assert!(pm.delete(&path, &hash).is_err());
    assert!(pm.save_overwrite().is_err());
    assert_eq!(fs::read_to_string(file).unwrap(), src);
    assert!(h.query_all_by_label_contains("Missing type").count() > 0);
}
#[test]
fn focus_reloads_both_directories_and_links_one_problem_per_file() {
    let d = tempfile::tempdir().unwrap();
    let mut m = window(d.path(), CFG);
    m.set_field(KEY, "format", serde_json::json!("bc3"));
    idle_long(&mut m);
    let mut h = harness(m, 1600.);
    let file = d.path().join("types/detail-pack.toml");
    fs::write(&file, DETAIL.replace("Stone relief", "Rock surface")).unwrap();
    focus(&mut h);
    assert_eq!(
        h.get_by_role_and_label(Role::ComboBox, "Texture type")
            .value()
            .as_deref(),
        Some("Rock surface")
    );
    assert!(h.state().can_undo());
    let target = d.path().join("targets/test.toml");
    fs::write(&target, "invalid=true").unwrap();
    fs::write(&file, "bad=1").unwrap();
    focus(&mut h);
    h.state_mut().dialog = None;
    h.state_mut().clear_selection();
    h.state_mut().open_problems(None);
    h.run();
    for file in ["detail-pack.toml", "test.toml"] {
        assert_eq!(
            sdc_gui::model::bottom::problems(h.state())
                .iter()
                .filter(|p| p.text.contains(file))
                .count(),
            1
        );
    }
    h.get_by_label("Select textures for detail-pack.toml")
        .click();
    h.run();
    assert_eq!(h.state().selected_items(), [KEY]);
    fs::remove_file(&target).unwrap();
    fs::remove_file(&file).unwrap();
    focus(&mut h);
    assert!(h.state().export_off().is_some());
    fs::write(&file, DETAIL).unwrap();
    focus(&mut h);
    assert!(h.state().export_off().is_none());
}
#[test]
fn bulk_changes_both_ways() {
    let d = tempfile::tempdir().unwrap();
    let mut m = window(d.path(), CFG);
    let other = "textures/a/other_n.png";
    flat(&m.root.as_ref().unwrap().join(other));
    m.replan();
    idle_long(&mut m);
    m.select_item(KEY);
    m.click_item(other, true, false);
    let mut h = harness(m, 1600.);
    for (label, id) in [("Stone relief", "detail-pack"), ("Normal map", "normal")] {
        h.get_by_role_and_label(Role::ComboBox, "Texture type")
            .click();
        h.run();
        h.get_by_role_and_label(Role::Button, label).scroll_to_me();
        h.run_steps(5);
        h.get_by_role_and_label(Role::Button, label).click();

        h.run();
        idle_long(h.state_mut());
        h.run();
        for k in [KEY, other] {
            assert_eq!(
                h.state()
                    .item(k)
                    .unwrap()
                    .job
                    .as_ref()
                    .unwrap()
                    .profile
                    .subtype
                    .id(),
                id,
                "{} / {}",
                h.state().project.as_ref().unwrap().text(),
                h.state().status_line
            );
        }
    }
}

fn check_partial(m: &mut AppModel, resize: &str) {
    use crate::fast_replan::{collect, deliver, finish};
    let profile = |m: &AppModel| {
        let job = m.item(KEY).unwrap().job.as_ref().unwrap();
        serde_json::json!(job.profile)
    };
    let old = profile(m);
    m.hold_plan_results = true;
    m.set_field(KEY, "resize", serde_json::json!(resize));
    assert!(m.partial_pending);
    let (partial, full) = collect(m, 1, 1);
    deliver(m, partial);
    let landed = profile(m);
    assert_ne!(landed, old, "partial applied the new size");
    finish(m, full);
    assert_eq!(profile(m), landed);
}

#[test]
fn revision_under_review_keeps_the_session_and_matches_a_fresh_plan() {
    use crate::export_parity::matches_full_plan;
    use sdc_gui::model::Dialog;
    let d = tempfile::tempdir().unwrap();
    let mut m = window(d.path(), CFG);
    m.set_field(KEY, "format", serde_json::json!("bc3"));
    idle_long(&mut m);
    m.open_review();
    let mut h = harness(m, 1600.);
    h.state_mut().dialog = Some(Dialog::ReloadUnsaved);
    let dir = d.path().join("types");
    let target = d.path().join("targets");
    let before = h
        .state()
        .item(KEY)
        .unwrap()
        .job
        .as_ref()
        .unwrap()
        .profile
        .subtype;
    for (i, folder) in [dir.clone(), target.clone()].iter().enumerate() {
        let file = folder.join("addition.toml");
        let renamed = folder.join("renamed.toml");
        let content = if i == 0 {
            DETAIL
        } else {
            "schema_version=1\nname='Other game'\nbased_on='cs'\nnewest_format='bc7'"
        };
        for step in ["add", "edit", "rename", "delete"] {
            match step {
                "add" => fs::write(&file, content).unwrap(),
                "edit" => fs::write(&file, format!("{content}\n# changed")).unwrap(),
                "rename" => fs::rename(&file, &renamed).unwrap(),
                _ => fs::remove_file(&renamed).unwrap(),
            }
            focus(&mut h);
            let m = h.state_mut();
            assert!(matches!(m.dialog, Some(Dialog::ReloadUnsaved)));
            assert!(m.review.is_some() && m.can_undo());
            assert_eq!(m.selected_items(), [KEY]);
            assert_eq!(
                m.item(KEY).unwrap().job.as_ref().unwrap().profile.subtype,
                before
            );
            let size = if matches!(step, "add" | "rename") {
                "half"
            } else {
                "quarter"
            };
            check_partial(m, size);
            matches_full_plan(m, step);
        }
    }
    h.state_mut().dialog = None;
    fs::write(dir.join("detail-pack.toml"), DETAIL.replace("90", "12")).unwrap();
    focus(&mut h);
    let m = h.state_mut();
    assert!(m.review.is_some());
    assert_ne!(
        m.item(KEY).unwrap().job.as_ref().unwrap().profile.subtype,
        before
    );
    check_partial(m, "half");
    matches_full_plan(m, "file edit under a new definition");
}

#[test]
fn vector_views_follow_the_selected_definition() {
    use sdc_gui::model::view::Channel;
    for (layout, fields, views) in [
        (
            "normal_rgb",
            "[normal]",
            vec![("Normal RGB", Channel::NormalRgb)],
        ),
        (
            "two_vectors",
            "[rg]\nkind='normal'\n[ba]\nkind='direction'",
            vec![
                ("Normal RG", Channel::NormalRg),
                ("Normal BA", Channel::NormalBa),
            ],
        ),
        (
            "values",
            "[r]\nkind='metallic'\n[a]\nkind='opacity'",
            vec![],
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = window(d.path(), CFG);
        fs::write(
            d.path().join("types/detail-pack.toml"),
            format!("schema_version=1\nname='Other'\nlayout='{layout}'\nformat='bc7'\n{fields}"),
        )
        .unwrap();
        m.reload_changed();
        idle_long(&mut m);
        m.double_click_item(KEY);
        idle_long(&mut m);
        let mut h = harness(m, 1100.);
        assert!(h.query_by_label("α-mask").is_none());
        assert!(h.query_by_label("Normal AG").is_none());
        for (button, c) in views {
            h.get_by_label(button).click();
            h.run();
            assert_eq!(h.state().view.channel, c);
        }
    }
}

#[test]
fn unavailable_mode_disables_custom_picks_and_filter_keeps_id() {
    let d = tempfile::tempdir().unwrap();
    let m = window(d.path(), CFG);
    let mut h = harness(m, 1600.);
    crate::textures_filter::filter_button(&h).click();
    h.run();
    crate::textures_filter::combo(&h, "Filter by type").click();
    h.run();
    h.get_by_label("Stone relief").click();
    h.run();
    assert_eq!(h.state().filter.subtype.as_deref(), Some("detail-pack"));
    h.key_press(eframe::egui::Key::Escape);
    h.run();
    h.state_mut().set_target_id("Absent".parse().unwrap());
    idle_long(h.state_mut());
    h.state_mut().dialog = None;
    h.run();
    search(&mut h, "stone relief");
    assert!(h
        .get_by_label("Stone relief")
        .accesskit_node()
        .is_disabled());
}

#[test]
fn loose_channels_distinguish_a_neutral_and_a_gap() {
    let d = tempfile::tempdir().unwrap();
    let mut m = window(d.path(), CFG);
    fs::write(d.path().join("targets/Trial.toml"),"schema_version=1\nname='Trial'\nbased_on='cs'\nnewest_format='bc7'\n[[extra]]\nsuffix='_detailp'\ntype='detail-pack'").unwrap();
    let root = m.root.as_ref().unwrap();
    flat(&root.join("textures/a/wall.png"));
    flat(&root.join("textures/a/wall_slope.png"));
    m.set_target_id("Trial".parse().unwrap());
    idle_long(&mut m);
    let key = m
        .items
        .iter()
        .find(|i| i.key.contains("_detailp"))
        .unwrap()
        .key
        .clone();
    m.select_item(&key);
    let h = harness(m, 1280.);
    for label in [
        "R  Roughness  Missing image",
        "B  Gloss  Neutral 90",
        "A  Normal X  wall_slope.png (R)",
        "G  Normal Y  wall_slope.png (G)",
    ] {
        assert!(h.query_by_label(label).is_some(), "{label}");
    }
}

#[test]
fn missing_type_used_only_in_slots_is_one_problem_beside_the_targets() {
    let d = tempfile::tempdir().unwrap();
    let mut m = window(d.path(), CFG);
    for id in ["first", "second"] {
        fs::write(d.path().join(format!("targets/{id}.toml")),"schema_version=1\nname='Trial'\nbased_on='cs'\nnewest_format='bc7'\n[[extra]]\nsuffix='_detailp'\ntype='absent'").unwrap();
    }
    m.replan();
    idle_long(&mut m);
    m.open_problems(None);
    let h = harness(m, 1280.);
    let problems = sdc_gui::model::bottom::problems(h.state());
    for file in ["first.toml:7", "second.toml:7", "absent.toml:"] {
        assert_eq!(
            problems.iter().filter(|p| p.text.contains(file)).count(),
            1,
            "{file}"
        );
    }
}

#[test]
fn presets_can_open_before_the_first_project() {
    let d = tempfile::tempdir().unwrap();
    let types = d.path().join("types");
    fs::create_dir(&types).unwrap();
    let file = types.join("detail-pack.toml");
    fs::write(&file, DETAIL).unwrap();
    let mut m = AppModel::new(Default::default(), None, session());
    m.targets_dir = Some(d.path().join("targets"));
    m.open_presets();
    let mut h = harness(m, 1100.);
    let names = |h: &mut H| {
        h.state_mut()
            .presets_model()
            .rows()
            .iter()
            .filter_map(|r| r.subtype.definition().map(|d| d.name.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&mut h), ["Stone relief"]);
    fs::remove_file(file).unwrap();
    focus(&mut h);
    assert!(names(&mut h).is_empty());
}

fn review_trial(at: &Path, cfg: &str, ty: &str, file: &str) -> AppModel {
    let mut m = window(at, cfg);
    fs::write(at.join("targets/Trial.toml"),format!("schema_version=1\nname='Trial'\nbased_on='cs'\nnewest_format='bc7'\n[[extra]]\nsuffix='_detailp'\ntype='{ty}'")).unwrap();
    let root = m.root.as_ref().unwrap().join("textures/a");
    flat(&root.join("wall.png"));
    if file.ends_with("dds") {
        bc1_dds(&root.join(file));
    } else {
        flat(&root.join(file));
    }
    m.set_target_id("Trial".parse().unwrap());
    idle_long(&mut m);
    m
}

#[test]
fn review56_failed_extra_is_not_a_material_dependency() {
    use sdc_gui::model::sets::*;
    let d = tempfile::tempdir().unwrap();
    let mut m = review_trial(d.path(), "", "detail-pack", "wall_slope.png");
    flat(&m.root.as_ref().unwrap().join("textures/a/wall_rmaos.png"));
    m.replan();
    idle_long(&mut m);
    let vs = views(&m);
    let v = vs
        .iter()
        .find(|v| {
            feature_slots(v)
                .keys()
                .any(|k| matches!(k, SlotKind::Extra(_)))
        })
        .unwrap();
    assert!(json_files(v).any(|f| matches!(f, JsonFile::Fill(..))));
    assert!(!json_files(v).any(|f| matches!(f, JsonFile::Fill(SlotKind::Extra(_), _))));
    m.set_shader(&v.id, Some(engine::shader::Shader::Pbr.into()));
    choose_export(&mut m, d.path().join("export"));
    idle_long(&mut m);
    export_through(&mut m);
    idle_long(&mut m);
    let json = fs::read_to_string(pgp_json_path(&m)).unwrap_or_else(|e| {
        panic!(
            "{e}: {:?} {:?} {:?}",
            m.status_line, m.export.error, m.dialog
        )
    });
    assert!(json.contains("wall") && !json.contains("detailp"), "{json}");
}

#[test]
fn review56_reload_after_export() {
    let d = tempfile::tempdir().unwrap();
    let mut m = window(d.path(), CFG);
    let old = m.item(KEY).unwrap().job.as_ref().unwrap().profile.subtype;
    let generation = m.generation();
    m.export.running = Some(Default::default());
    fs::write(
        d.path().join("types/detail-pack.toml"),
        DETAIL.replace("relief", "depth"),
    )
    .unwrap();
    for _ in 0..2 {
        m.check_sources_on_focus(&eframe::egui::Context::default());
        m.source_looks.settle();
        m.poll();
    }
    assert_eq!(m.generation(), generation);
    assert_eq!(
        old,
        m.item(KEY).unwrap().job.as_ref().unwrap().profile.subtype
    );
    m.end_export_with(Ok(engine::api::BatchSummary {
        converted: 7,
        ..Default::default()
    }));
    m.poll();
    idle_long(&mut m);
    assert_ne!(
        old,
        m.item(KEY).unwrap().job.as_ref().unwrap().profile.subtype
    );
    assert_eq!(m.generation(), generation + 1);
    assert_eq!(m.export.summary.as_ref().unwrap().converted, 7);
}

fn user_preset(at: &Path, m: &mut AppModel, field: &str) {
    let dir = at.join("presets");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("mine.toml"),format!("schema_version=1\nid='mine'\nversion='1.0.0'\nbase='cs-quality'\n[subtypes.detail-pack]\n{field}\n")).unwrap();
    m.user_presets = Some(dir);
    m.open_presets();
    m.presets_model().select("mine");
}

#[test]
fn review56_custom_preset_checks_new_values() {
    let d = tempfile::tempdir().unwrap();
    let mut m = window(d.path(), CFG);
    let st = m.item(KEY).unwrap().job.as_ref().unwrap().profile.subtype;
    user_preset(d.path(), &mut m, "format='bc3'");
    let pm = m.presets_model();
    pm.set_field(st, "format", serde_json::json!("bc99"));
    assert!(pm.row(st).unwrap().profile.is_err());
    assert!(pm.save_overwrite().is_err());
    assert!(pm.status().as_ref().unwrap_err().contains("detail-pack"));
}

#[test]
fn review56_hand_edited_custom_preset_opens_with_a_reason() {
    let d = tempfile::tempdir().unwrap();
    let mut m = window(d.path(), CFG);
    user_preset(d.path(), &mut m, "format='bc99'");
    let pm = m.presets_model();
    assert_eq!(pm.id(), "mine");
    assert!(
        pm.left_out_text().iter().any(|e| e.contains("bc99"))
            || pm.status().as_ref().is_err_and(|e| e.contains("bc99"))
    );
}

#[test]
fn review56_mesh_votes_and_users() {
    let d = tempfile::tempdir().unwrap();
    let mut m = review_trial(d.path(), CFG, "diffuse", "wall_detailp.png");
    let key = "textures/a/wall_detailp.png";
    let db = d.path().join("scan.db");
    fs::write(&db, []).unwrap();
    m.scan_db = Some(db);
    let votes = m.mesh_vote_keys();
    assert!(votes.contains("textures/a/wall"), "{votes:?}");

    for k in [key, KEY] {
        assert!(m.used_by_for(k).is_none(), "{k}");
    }
    assert!(!votes.contains("textures/a/wall_detailp"), "{votes:?}");
}

#[test]
fn review56_rename_keeps_the_extra_role() {
    use sdc_gui::model::rename::*;
    for file in ["wall_slope.png", "wall_detailp.png"] {
        let d = tempfile::tempdir().unwrap();
        let m = review_trial(d.path(), "", "detail-pack", file);
        let mut dlg = RenameDialog {
            mode: RenameMode::Inputs,
            keys: vec![format!("textures/a/{file}")],
            ..Default::default()
        };
        dlg.recipe.find = "wall".into();
        dlg.recipe.replace = "rock".into();
        let p = plan_rename(&m, &dlg);
        let row = &p.rows[0];
        assert!(row.new.contains("rock"));
        let (from, to) = row.kind.as_ref().unwrap();
        assert_eq!(from, to, "{row:?}");
    }
}

#[test]
fn review56_broken_type_folder_is_not_a_mode() {
    use sdc_gui::model::bottom::{problems, Fix};
    let d = tempfile::tempdir().unwrap();
    let m = window(d.path(), CFG);
    let mut h = harness(m, 1280.);
    let path = d.path().join("types");
    fs::rename(&path, d.path().join("old")).unwrap();
    fs::write(&path, []).unwrap();
    focus(&mut h);
    assert!(problems(h.state()).iter().any(|p|matches!(&p.fix,Some(Fix::TargetFile{file,used:false,keys,..}) if file=="types" && keys.is_empty())));
}

#[test]
fn review56_kept_extra_preview() {
    let d = tempfile::tempdir().unwrap();
    let mut m = review_trial(d.path(), "", "detail-pack", "wall_detailp.dds");
    let key = "textures/a/wall_detailp.dds";
    assert!(m.item(key).unwrap().job.is_none());
    m.double_click_item(key);
    idle_long(&mut m);
    let h = harness(m, 1280.);
    h.get_by_label("Normal AG");
    assert!(h.query_by_label("α-mask").is_none());
}

#[test]
fn review56_missing_type_cannot_duplicate() {
    let d = tempfile::tempdir().unwrap();
    let mut m = window(d.path(), CFG);
    user_preset(d.path(), &mut m, "format='bc3'");
    let mut h = harness(m, 1280.);
    fs::remove_file(d.path().join("types/detail-pack.toml")).unwrap();
    focus(&mut h);
    assert!(h.get_by_label("Duplicate").accesskit_node().is_disabled());
}

#[test]
fn review56_no_skyrim_fills_on_custom_values() {
    let d = tempfile::tempdir().unwrap();
    let mut m = window(d.path(), CFG);
    fs::write(
        d.path().join("types/detail-pack.toml"),
        "schema_version=1\nname='Stone relief'\nlayout='values'\nformat='bc7'\n[r]\nkind='data'",
    )
    .unwrap();
    m.replan();
    idle_long(&mut m);
    user_preset(d.path(), &mut m, "format='bc3'");
    let mut h = harness(m, 1280.);
    h.get_by_label_contains("Stone relief —").scroll_to_me();
    h.run();
    h.get_by_label_contains("Stone relief —").click();
    h.run();
    assert!(h.query_all_by_label_contains("Channel remap").count() > 0);
    assert_eq!(h.query_all_by_label_contains("Packing fills").count(), 0);
}

#[test]
fn review56_kept_group_and_hand_picked_dds_preview() {
    for group in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let key = "textures/a/rock_detailp.dds";
        let mut m = window(
            d.path(),
            if group {
                ""
            } else {
                "[files.'textures/a/rock_detailp.dds']\nsubtype='detail-pack'"
            },
        );
        bc1_dds(&m.root.as_ref().unwrap().join(key));
        if group {
            fs::write(d.path().join("targets/Trial.toml"),"schema_version=1\nname='Trial'\nbased_on='cs'\nnewest_format='bc7'\n[[group]]\nid='stone'\nname='Stone'\nslots=[{suffix='_detailp',type='detail-pack',required=true}]").unwrap();
            m.set_target_id("Trial".parse().unwrap());
        }
        m.replan();
        idle_long(&mut m);
        assert!(m.item(key).unwrap().job.is_none());
        m.double_click_item(key);
        idle_long(&mut m);
        let h = harness(m, 1280.);
        assert!(h.query_by_label("Normal AG").is_some(), "group={group}");
        assert!(h.query_by_label("α-mask").is_none());
    }
}

fn pack_card(group: bool, width: f32, blue: &str, ready: bool) -> (tempfile::TempDir, H) {
    let d = tempfile::tempdir().unwrap();
    let mut m = window(d.path(), "");
    let slot = if group {
        "[[group]]\nid='stone'\nname='Stone'\nslots=[{suffix='_detailp',type='detail-pack',required=true},{suffix='_n',type='normal'}]"
    } else {
        "[[extra]]\nsuffix='_detailp'\ntype='detail-pack'"
    };
    fs::write(
        d.path().join("targets/Trial.toml"),
        format!("schema_version=1\nname='Trial'\nbased_on='cs'\nnewest_format='bc7'\n{slot}"),
    )
    .unwrap();
    fs::write(d.path().join("types/detail-pack.toml"), format!("schema_version=1\nname='Stone relief'\nlayout='values'\nformat='bc7'\n[r]\nkind='roughness'\nfrom='_grain'\n[b]\nkind='gloss'\n{blue}")).unwrap();
    if ready {
        flat(&m.root.as_ref().unwrap().join("textures/a/wall_detailp.png"));
    }
    flat(&m.root.as_ref().unwrap().join("textures/a/wall_grain.png"));
    m.set_target_id("Trial".parse().unwrap());
    idle_long(&mut m);
    let key = m
        .sets
        .iter()
        .find(|s| s.key.ends_with("wall"))
        .unwrap()
        .key
        .clone();
    m.select_set(&key);
    crate::dds_thumbs::wait_thumbs(&mut m);
    (d, harness(m, width))
}

#[test]
fn file_pack_neutral_in_set_panel() {
    for group in [true, false] {
        let (_d, h) = pack_card(group, 1280., "neutral=128", false);
        h.get_by_label("B: neutral 128");
    }
}

#[test]
fn file_pack_ingredient_docks_on_output() {
    for (group, width) in [(false, 1100.), (true, 1280.), (true, 1600.)] {
        let (_d, h) = pack_card(group, width, "neutral=128", false);
        ingredient_thumb(&h);
        let badge = h.get_by_role_and_label(Role::Button, "wall_grain.png, fills Stone relief R");
        assert!(badge.rect().width() <= 20. && badge.rect().height() <= 20.);
        assert!(h
            .query_by_label_contains("filled by wall_grain.png")
            .is_some());
    }
}

fn ingredient_thumb(h: &H) {
    let source = h.state().item("textures/a/wall_grain.png").unwrap();
    let thumb = source.thumb.as_ref().expect("ingredient thumbnail");
    assert_eq!(thumb.rgba[..3], [128, 128, 255]);
}

#[test]
fn file_pack_refused_keeps_the_group_chip() {
    let (_d, h) = pack_card(true, 1100., "from='_shine'", false);
    h.get_by_role_and_label(Role::Button, "wall_grain.png, fills Stone relief R");
}
#[test]
fn file_pack_refused_keeps_ingredient_thumbnail() {
    for group in [false, true] {
        let (_d, h) = pack_card(group, 1280., "from='_shine'", false);
        ingredient_thumb(&h);
    }
}
#[test]
fn file_pack_ready_made_keeps_unused_thumbnail() {
    for group in [true, false] {
        let (_d, h) = pack_card(group, 1600., "neutral=128", true);
        ingredient_thumb(&h);
    }
}
