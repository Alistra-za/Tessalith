//! M6 Track F3b Task 3: the rename plan (spec §4), Apply as one step and one plan (§7), and the menu entries (§6).
use crate::support;
use engine::config::Subtype;
use image::{ImageBuffer, Rgb};
use sdc_gui::model::bulk::{BulkOp, MenuAction};
use sdc_gui::model::rename::*;
use sdc_gui::model::*;
use std::path::{Path, PathBuf};
use support::idle_long;
use support::*;

const ROCK: &str = "landscape/rock01.png";
const LEAF: &str = "landscape/leaf.png";
const RMAOS: &str = "landscape/rock01_rmaos";

fn dialog(m: &mut AppModel) -> &mut RenameDialog {
    match m.dialog.as_mut() {
        Some(Dialog::Rename(d)) => d,
        other => panic!("expected the rename dialog, got {other:?}"),
    }
}

fn plan(m: &AppModel) -> RenamePlan {
    match &m.dialog {
        Some(Dialog::Rename(d)) => plan_rename(m, d),
        _ => panic!("expected the rename dialog to be open"),
    }
}

fn row<'a>(p: &'a RenamePlan, key: &str) -> &'a RenameRow {
    p.rows
        .iter()
        .find(|r| r.key == key)
        .unwrap_or_else(|| panic!("no row {key} in {:?}", p.rows))
}

fn output_of(m: &AppModel, key: &str) -> String {
    m.item(key)
        .and_then(|i| i.job.as_ref())
        .map(|j| j.output.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default()
}

fn set_id_of(m: &AppModel, item: &str) -> String {
    sdc_gui::model::sets::views(m)
        .iter()
        .find(|v| v.members.iter().any(|k| k == item))
        .expect("the item's set")
        .id
        .clone()
}

fn set_key_of(m: &AppModel, item: &str) -> String {
    sdc_gui::model::sets::views(m)
        .iter()
        .find(|v| v.members.iter().any(|k| k == item))
        .expect("the item's set")
        .key
        .clone()
}

/// The Textures-view selection of every member of `item`'s set (Rename inputs is not offered over a set selection).
fn select_members(m: &mut AppModel, item: &str) {
    let members = sdc_gui::model::sets::views(m)
        .iter()
        .find(|v| v.members.iter().any(|k| k == item))
        .expect("the item's set")
        .members
        .clone();
    for (n, k) in members.iter().enumerate() {
        m.click_item(k, n > 0, false);
    }
}

#[test]
fn an_input_alias_is_written_read_and_undone_in_one_step() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.click_item(LEAF, false, false);
    m.run_menu(MenuAction::RenameInputs);
    dialog(&mut m)
        .typed
        .insert(LEAF.into(), "landscape/leaf_n".into());
    let p = plan(&m);
    let r = row(&p, LEAF);
    assert_eq!(r.new, "landscape/leaf_n.png", "the real extension is added");
    assert_eq!(r.kind, Some(("colour".into(), "_n".into())));
    assert_eq!(r.output, "landscape/leaf_n.dds");
    assert!(r.warning.as_deref().unwrap_or("").contains("_n"));
    assert!(p.can_apply());
    let (steps, generation) = (m.history.undo.len(), m.generation());
    assert!(m.apply_rename());
    assert_eq!(m.dialog, None);
    assert_eq!(m.history.undo.len(), steps + 1, "one undo step");
    assert_eq!(m.generation(), generation + 1, "one plan");
    idle_long(&mut m);
    assert_eq!(m.read_as_of(LEAF).as_deref(), Some("landscape/leaf_n.png"));
    assert!(
        output_of(&m, LEAF).ends_with("export/textures/landscape/leaf_n.dds"),
        "{}",
        output_of(&m, LEAF)
    );
    assert!(d.path().join("textures/landscape/leaf.png").exists());
    m.undo();
    idle_long(&mut m);
    assert_eq!(m.read_as_of(LEAF), None);
    assert!(output_of(&m, LEAF).ends_with("export/textures/landscape/leaf.dds"));
}

#[test]
fn the_recipe_runs_find_regex_prefix_suffix_and_case_on_the_base_only() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.click_item(LEAF, false, false);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m).recipe = Recipe {
        find: r"^(\w)(\w+)$".into(),
        replace: "${2}$1".into(),
        regex: true,
        prefix: "p_".into(),
        suffix: "_s".into(),
        case: Case::Upper,
        path: false,
    };
    let p = plan(&m);
    assert_eq!(row(&p, LEAF).new, "landscape/P_EAFL_S.png");
    assert_eq!(p.matched(), (1, 1));
    // A literal find that does not match leaves the base as it is.
    dialog(&mut m).recipe = Recipe {
        find: "zzz".into(),
        replace: "y".into(),
        ..Recipe::default()
    };
    let p = plan(&m);
    assert_eq!(row(&p, LEAF).new, LEAF);
    assert_eq!(p.matched(), (0, 1));
    assert!(!p.can_apply(), "nothing changes");
}

#[test]
fn a_suffix_on_the_name_is_never_touched_by_the_recipe() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.click_item("landscape/rock01_normal.png", false, false);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m).recipe = Recipe {
        prefix: "big_".into(),
        ..Recipe::default()
    };
    let p = plan(&m);
    let r = row(&p, "landscape/rock01_normal.png");
    assert_eq!(r.new, "landscape/big_rock01_normal.png");
    assert_eq!(r.kind, Some(("_normal".into(), "_normal".into())));
    assert_eq!(r.warning, None);
}

#[test]
fn an_invalid_pattern_disables_apply() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.click_item(LEAF, false, false);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m).recipe = Recipe {
        find: "(".into(),
        regex: true,
        ..Recipe::default()
    };
    let p = plan(&m);
    assert!(p.error.as_deref().unwrap_or("").starts_with("pattern:"));
    assert!(!p.can_apply());
    assert!(!m.apply_rename());
}

#[test]
fn two_inputs_renamed_to_one_output_block_apply() {
    let d = tempfile::tempdir().unwrap();
    let r = mod_folder(d.path()).join("landscape");
    ImageBuffer::from_fn(8, 8, |x, y| Rgb([x as u8, y as u8, 9u8]))
        .save(r.join("a.png"))
        .unwrap();
    ImageBuffer::from_fn(8, 8, |x, y| Rgb([y as u8, x as u8, 9u8]))
        .save(r.join("b.tga"))
        .unwrap();
    let mut m = opened(d.path());
    let (a, b) = ("landscape/a.png", "landscape/b.tga");
    m.click_item(a, false, false);
    m.click_item(b, true, false);
    m.open_rename(RenameMode::Inputs);
    let d2 = dialog(&mut m);
    d2.typed.insert(a.into(), "landscape/x.png".into());
    d2.typed.insert(b.into(), "landscape/x.tga".into());
    let p = plan(&m);
    // Different names, one x.dds: the second row is refused.
    let bad: Vec<_> = p.rows.iter().filter(|r| r.problem.is_some()).collect();
    assert_eq!(bad.len(), 1, "{:?}", p.rows);
    assert!(
        bad[0].problem.as_deref().unwrap().contains("x.dds"),
        "{:?}",
        bad[0].problem
    );
    assert!(!m.apply_rename());
}

#[test]
fn input_names_that_collide_or_windows_refuses_block_apply() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.click_item(LEAF, false, false);
    m.click_item(ROCK, true, false);
    m.open_rename(RenameMode::Inputs);
    for (typed, why) in [
        ("landscape/odd.png", "already has this name"),
        ("landscape/CON.png", "reserves"),
        ("../leaf.png", ".."),
        ("landscape/leaf2.tga", "extension"),
        ("landscape/x?.png", "Windows"),
    ] {
        dialog(&mut m).typed.insert(LEAF.into(), typed.into());
        let p = plan(&m);
        let r = row(&p, LEAF);
        assert!(
            r.problem.as_deref().unwrap_or("").contains(why),
            "{typed}: {:?}",
            r.problem
        );
        assert!(!p.can_apply(), "{typed}");
    }
    // Two rows onto one name: the second is refused.
    let d2 = dialog(&mut m);
    d2.typed.insert(LEAF.into(), "landscape/same.png".into());
    d2.typed.insert(ROCK.into(), "landscape/same.png".into());
    let p = plan(&m);
    let problems = p.rows.iter().filter(|r| r.problem.is_some()).count();
    assert_eq!(problems, 1, "{:?}", p.rows);
    // Excluding the refused row lets the other apply.
    let refused = p
        .rows
        .iter()
        .find(|r| r.problem.is_some())
        .unwrap()
        .key
        .clone();
    dialog(&mut m).exclude.insert(refused);
    assert!(plan(&m).can_apply());
}

#[test]
fn packed_outputs_and_locked_slots_are_skipped_in_inputs_mode() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let set = set_id_of(&m, ROCK);
    let diffuse = sdc_gui::model::sets::SlotKind::Diffuse
        .slot_number()
        .unwrap();
    m.set_slot_lock(&set, diffuse, true).unwrap();
    idle_long(&mut m);
    select_members(&mut m, ROCK);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m).recipe.prefix = "x_".into();
    let p = plan(&m);
    assert_eq!(row(&p, ROCK).skipped.as_deref(), Some("skipped (locked)"));
    assert!(row(&p, RMAOS)
        .skipped
        .as_deref()
        .unwrap_or("")
        .contains("packed"));
    assert!(!row(&p, ROCK).writes());
    assert!(row(&p, "landscape/rock01_normal.png").writes());
}

/// `pbr_opened` with `leaf.png` picked as a PBR albedo too: Outputs mode is for PGPatcher PBR sets only (Note HJ1), so
/// the tests that rename `leaf` (and `rock01`) in it use this.
fn pbr_leaf(dir: &Path) -> AppModel {
    use sdc_gui::model::Answer;
    let mut m = pbr_opened(dir);
    m.decide(LEAF, Answer::Subtype(engine::config::Subtype::PbrAlbedo));
    idle_long(&mut m);
    m
}

/// Note NW8, review r2: Undo of a settled Rename outputs step under open Review restores the old DDS path. A press
/// while the Undo's plan runs writes nothing, also once it lands; only a fresh press over the restored rows writes.
#[test]
fn a_review_press_during_the_undo_of_a_rename_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_chosen_decided(d.path());
    m.click_item(ROCK, false, false);
    m.run_menu(MenuAction::RenameOutputs);
    dialog(&mut m).recipe.prefix = "big_".into();
    assert!(m.apply_rename());
    idle_long(&mut m);
    assert!(output_of(&m, ROCK).ends_with("landscape/big_rock01.dds"));
    m.open_review();
    assert!(m.review_gate().is_ok(), "{:?}", m.review_gate());
    m.undo();
    m.export_from_review();
    idle_long(&mut m);
    let rock = d.path().join("export/textures/pbr/landscape/rock01.dds");
    assert!(m.export.summary.is_none() && !rock.exists());
    assert!(m.review.is_some() && output_of(&m, ROCK).ends_with("landscape/rock01.dds"));
    m.export_from_review();
    idle_long(&mut m);
    assert!(rock.exists());
}

#[test]
fn outputs_mode_names_a_set_and_blocks_collisions_and_suffixes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_leaf(d.path());
    let leaf = set_id_of(&m, LEAF);
    m.click_item(LEAF, false, false);
    m.run_menu(MenuAction::RenameOutputs);
    assert_eq!(dialog(&mut m).keys, vec![leaf.clone()]);
    dialog(&mut m).typed.insert(leaf.clone(), "rock01".into());
    let p = plan(&m);
    assert!(row(&p, &leaf)
        .problem
        .as_deref()
        .unwrap_or("")
        .contains("already writes"));
    dialog(&mut m).typed.insert(leaf.clone(), "maple_n".into());
    assert!(row(&plan(&m), &leaf)
        .problem
        .as_deref()
        .unwrap_or("")
        .contains("suffix"));
    dialog(&mut m).typed.clear();
    dialog(&mut m).recipe.prefix = "big_".into();
    let p = plan(&m);
    // Note HJ9: the export folder's frame (a game path).
    assert_eq!(row(&p, &leaf).old, "textures/pbr/landscape/leaf");
    assert_eq!(row(&p, &leaf).new, "textures/pbr/landscape/big_leaf");
    assert_eq!(row(&p, &leaf).output, "textures/pbr/landscape/big_leaf.dds");
    let steps = m.history.undo.len();
    assert!(m.apply_rename());
    assert_eq!(m.history.undo.len(), steps + 1);
    idle_long(&mut m);
    assert_eq!(m.output_name_of(&leaf), None);
    assert_eq!(
        pbr_settings_of(&m, &leaf).unwrap()["rename"],
        serde_json::json!("big_leaf")
    );
    assert!(output_of(&m, LEAF).ends_with("export/textures/pbr/landscape/big_leaf.dds"));
    assert_eq!(m.last_recipe.prefix, "big_", "the recipe is kept");
}

#[test]
fn clear_input_alias_is_offered_only_when_one_is_selected() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.click_item(LEAF, false, false);
    assert!(!m
        .item_menu()
        .iter()
        .any(|e| e.action == MenuAction::ClearInputAlias));
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m)
        .typed
        .insert(LEAF.into(), "landscape/leaf_n".into());
    assert!(m.apply_rename());
    idle_long(&mut m);
    assert!(m
        .item_menu()
        .iter()
        .any(|e| e.action == MenuAction::ClearInputAlias));
    m.run_menu(MenuAction::ClearInputAlias);
    idle_long(&mut m);
    assert_eq!(m.read_as_of(LEAF), None);
}

#[test]
fn settings_stay_on_the_real_file_across_an_alias() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.decide(LEAF, Answer::Subtype(engine::config::Subtype::Diffuse));
    idle_long(&mut m);
    let before = m.project.as_ref().unwrap().file_value(LEAF, "subtype");
    assert!(before.is_some());
    m.click_item(LEAF, false, false);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m)
        .typed
        .insert(LEAF.into(), "landscape/maple.png".into());
    assert!(m.apply_rename());
    idle_long(&mut m);
    let job = m
        .item(LEAF)
        .and_then(|i| i.job.as_ref())
        .expect("still planned under its key");
    assert_eq!(job.profile.subtype, engine::config::Subtype::Diffuse);
    assert_eq!(
        m.project.as_ref().unwrap().file_value(LEAF, "subtype"),
        before
    );
}

/// `n` small colour textures under `textures/many`, each its own set.
fn many(dir: &Path, n: usize) -> PathBuf {
    let r = dir.join("textures/many");
    std::fs::create_dir_all(&r).unwrap();
    for i in 0..n {
        ImageBuffer::from_fn(8, 8, |x, y| Rgb([(x * 30) as u8, (y * 30) as u8, i as u8]))
            .save(r.join(format!("t{i:03}.png")))
            .unwrap();
    }
    dir.join("textures")
}

#[test]
fn renaming_300_outputs_is_one_step_and_one_plan() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_as_the_app(many(d.path(), 300), d.path().join("export"));
    // Outputs mode is for PGPatcher PBR sets only (Note HJ1): make all 300 PBR albedos in one step.
    let keys: Vec<String> = m.items.iter().map(|i| i.key.clone()).collect();
    m.apply_bulk_edit(
        &keys,
        "subtype",
        BulkOp::Set(serde_json::json!(Subtype::PbrAlbedo)),
    );
    idle_long(&mut m);
    m.select_all_visible();
    m.open_rename(RenameMode::Outputs);
    assert_eq!(dialog(&mut m).keys.len(), 300);
    dialog(&mut m).recipe.prefix = "x_".into();
    let (steps, generation) = (m.history.undo.len(), m.generation());
    assert!(m.apply_rename());
    assert_eq!(m.history.undo.len(), steps + 1, "one undo step");
    assert_eq!(m.generation(), generation + 1, "one plan");
}

fn pbr_settings_of(m: &AppModel, id: &str) -> Option<serde_json::Value> {
    sdc_gui::model::pbr_export::json_entries(m)
        .into_iter()
        .find(|(v, _)| v.id == id)
        .map(|(v, _)| serde_json::json!(v.settings))
}

/// Trace-debug 2026-10-16 #2: an Inputs rename moves the set's sdc-project.toml entry to the new automatic id, as the
/// input name box does (AB1), in the same undo step.
#[test]
fn rename_inputs_moves_set_entry_with_automatic_id() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let set = set_id_of(&m, ROCK);
    assert_eq!(set, "landscape/rock01");
    m.set_json_value(&set, "specular_level", Some(serde_json::json!(0.5)));
    idle_long(&mut m);
    select_members(&mut m, ROCK);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m).recipe.prefix = "steel_".into();
    let steps = m.history.undo.len();
    assert!(m.apply_rename());
    assert_eq!(m.history.undo.len(), steps + 1, "one undo step");
    idle_long(&mut m);
    assert_eq!(set_id_of(&m, ROCK), "landscape/steel_rock01");
    let s = pbr_settings_of(&m, "landscape/steel_rock01").expect("the set under its new id");
    assert_eq!(s["specular_level"], serde_json::json!(0.5));
    assert!(
        sdc_gui::model::sets::views(&m)
            .iter()
            .all(|v| v.id != "landscape/rock01"),
        "no set is left behind under the old id"
    );
    m.undo();
    idle_long(&mut m);
    assert_eq!(set_id_of(&m, ROCK), "landscape/rock01");
    let s = pbr_settings_of(&m, "landscape/rock01").expect("the set under its old id");
    assert_eq!(s["specular_level"], serde_json::json!(0.5));
    assert!(sdc_gui::model::sets::views(&m)
        .iter()
        .all(|v| v.id != "landscape/steel_rock01"));
}

/// Review I1: with a read-only sdc.toml the aliases cannot be written, so the set entry must not move either.
#[test]
fn rename_inputs_on_a_read_only_sdc_toml_moves_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let set = set_id_of(&m, ROCK);
    m.set_json_value(&set, "specular_level", Some(serde_json::json!(0.5)));
    idle_long(&mut m);
    select_members(&mut m, ROCK);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m).recipe.prefix = "steel_".into();
    let bad = d.path().join("bad");
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(bad.join("sdc.toml"), "this is = = not toml\n").unwrap();
    m.project = Some(sdc_gui::project::ProjectDoc::open(&bad));
    let before = m.sets_doc.as_ref().unwrap().text();
    assert!(!m.apply_rename());
    assert_eq!(m.sets_doc.as_ref().unwrap().text(), before);
}

/// Rename ROCK's set inputs with prefix `steel_`, then select its aliased members.
fn alias_rock(m: &mut AppModel) {
    select_members(m, ROCK);
    m.open_rename(RenameMode::Inputs);
    dialog(m).recipe.prefix = "steel_".into();
    assert!(m.apply_rename());
    idle_long(m);
    select_members(m, ROCK);
}

/// Note NW2: clearing the alias takes the set's entry (and Also opt-out) back to the automatic id, in one step.
#[test]
fn clear_input_alias_moves_set_entry_back_with_automatic_id() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_json_value(
        "landscape/rock01",
        "specular_level",
        Some(serde_json::json!(0.5)),
    );
    m.set_skip_also("landscape/rock01", true);
    idle_long(&mut m);
    alias_rock(&mut m);
    assert_eq!(set_id_of(&m, ROCK), "landscape/steel_rock01");
    let steps = m.history.undo.len();
    m.run_menu(MenuAction::ClearInputAlias);
    assert_eq!(m.history.undo.len(), steps + 1, "one undo step");
    idle_long(&mut m);
    assert_eq!(set_id_of(&m, ROCK), "landscape/rock01");
    let s = pbr_settings_of(&m, "landscape/rock01").expect("the set under its own id");
    assert_eq!(s["specular_level"], serde_json::json!(0.5));
    assert!(sdc_gui::model::sets::views(&m)
        .iter()
        .all(|v| v.id != "landscape/steel_rock01"));
    assert!(m.also_skipped("landscape/rock01"));
    assert!(!m.also_skipped("landscape/steel_rock01"));
    m.undo();
    idle_long(&mut m);
    assert_eq!(set_id_of(&m, ROCK), "landscape/steel_rock01");
    let s = pbr_settings_of(&m, "landscape/steel_rock01").expect("the set under the alias id");
    assert_eq!(s["specular_level"], serde_json::json!(0.5));
}

/// Note NW2: a set the user named keeps its id and entry; `renamed_from` follows the automatic id both ways.
#[test]
fn clear_input_alias_keeps_a_user_chosen_set_id() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.rename_set("landscape/rock01", "Cliffs").unwrap();
    idle_long(&mut m);
    m.set_json_value("Cliffs", "specular_level", Some(serde_json::json!(0.5)));
    idle_long(&mut m);
    let renamed_from = |m: &AppModel| {
        m.sets_doc
            .as_ref()
            .unwrap()
            .entries()
            .iter()
            .find(|e| e.id == "Cliffs")
            .and_then(|e| e.renamed_from.clone())
    };
    assert_eq!(renamed_from(&m).as_deref(), Some("landscape/rock01"));
    alias_rock(&mut m);
    assert_eq!(set_id_of(&m, ROCK), "cliffs");
    assert_eq!(renamed_from(&m).as_deref(), Some("landscape/steel_rock01"));
    m.run_menu(MenuAction::ClearInputAlias);
    idle_long(&mut m);
    assert_eq!(set_id_of(&m, ROCK), "cliffs");
    assert_eq!(renamed_from(&m).as_deref(), Some("landscape/rock01"));
    let s = pbr_settings_of(&m, "cliffs").expect("the entry stays under the user's id");
    assert_eq!(s["specular_level"], serde_json::json!(0.5));
}

/// Note NW2: with either file read-only the alias stays, and so does the set entry.
#[test]
fn clear_input_alias_on_a_read_only_sdc_project_moves_nothing() {
    for (project_bad, sets_bad) in [(true, false), (false, true)] {
        let d = tempfile::tempdir().unwrap();
        let mut m = pbr_opened(d.path());
        m.set_json_value(
            "landscape/rock01",
            "specular_level",
            Some(serde_json::json!(0.5)),
        );
        idle_long(&mut m);
        alias_rock(&mut m);
        let bad = d.path().join("bad");
        std::fs::create_dir_all(&bad).unwrap();
        let alias = m.read_as_of(ROCK);
        assert!(alias.is_some());
        if project_bad {
            std::fs::write(bad.join("sdc.toml"), "this is = = not toml\n").unwrap();
            m.project = Some(sdc_gui::project::ProjectDoc::open(&bad));
        }
        if sets_bad {
            std::fs::write(bad.join("sdc-project.toml"), "this is = = not toml\n").unwrap();
            m.sets_doc = Some(sdc_gui::sets_doc::SetsDoc::open(&bad));
        }
        let before = m.sets_doc.as_ref().unwrap().text();
        let read_as = m.read_as_of(ROCK);
        assert!(!m.clear_input_alias(&[ROCK.into()]));
        assert_eq!(m.read_as_of(ROCK), read_as);
        assert_eq!(m.sets_doc.as_ref().unwrap().text(), before);
    }
}

/// Note NW2: the menu entry is off, and a run says why.
#[test]
fn clear_input_alias_menu_says_when_read_only() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    alias_rock(&mut m);
    let bad = d.path().join("bad");
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(bad.join("sdc-project.toml"), "this is = = not toml\n").unwrap();
    m.sets_doc = Some(sdc_gui::sets_doc::SetsDoc::open(&bad));
    let before = m.sets_doc.as_ref().unwrap().text();
    let read_as = m.read_as_of(ROCK);
    let entry = m
        .item_menu()
        .into_iter()
        .find(|e| e.action == MenuAction::ClearInputAlias)
        .expect("the entry is listed");
    assert!(entry.disabled.is_some(), "the entry is disabled");
    let msg = m
        .run_menu(MenuAction::ClearInputAlias)
        .expect("a message, not a silent no-op");
    assert!(msg.contains("read-only"), "{msg}");
    assert_eq!(m.read_as_of(ROCK), read_as);
    assert_eq!(m.sets_doc.as_ref().unwrap().text(), before);
}

fn sets_text(m: &AppModel) -> String {
    m.sets_doc.as_ref().unwrap().text()
}

/// References to the aliased set: a borrower, a group, an intended mark.
fn refer_to(m: &mut AppModel, set: &str, other: &str) {
    m.edit_docs("refs", None, true, |_, d| {
        d.create_set("landscape/borrower");
        d.set_borrow("landscape/borrower", 1, Some(set));
        d.move_to_group(
            &[set.to_string(), other.to_string()],
            &sdc_gui::model::set_groups::GroupTarget::New("G".into()),
        );
        d.set_intended(
            &sdc_gui::sets_doc::IntendedKey {
                code: "X".into(),
                subject: format!("set:{set}"),
                sentence: "meant".into(),
            },
            true,
        );
    });
    idle_long(m);
}

fn borrow_of_borrower(m: &AppModel) -> Option<String> {
    let doc = m.sets_doc.as_ref().unwrap();
    doc.entries()
        .iter()
        .find(|e| e.id == "landscape/borrower")
        .and_then(|e| e.borrow.get(&1).cloned())
}

fn group_sets(m: &AppModel) -> Vec<String> {
    m.sets_doc.as_ref().unwrap().groups()[0].sets.clone()
}

fn intended_subject(m: &AppModel) -> String {
    m.sets_doc.as_ref().unwrap().intended()[0].subject.clone()
}

/// Note NW2: borrows, group membership and intended marks follow several sets back at once, in one step, and redo.
#[test]
fn clear_input_alias_moves_references_for_several_sets_and_redoes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.decide(LEAF, Answer::Subtype(Subtype::PbrAlbedo));
    idle_long(&mut m);
    m.set_json_value(
        "landscape/leaf",
        "specular_level",
        Some(serde_json::json!(0.25)),
    );
    m.set_json_value(
        "landscape/rock01",
        "specular_level",
        Some(serde_json::json!(0.5)),
    );
    idle_long(&mut m);
    select_members(&mut m, ROCK);
    m.click_item(LEAF, true, false);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m).recipe.prefix = "steel_".into();
    assert!(m.apply_rename());
    idle_long(&mut m);
    assert_eq!(set_id_of(&m, ROCK), "landscape/steel_rock01");
    assert_eq!(set_id_of(&m, LEAF), "landscape/steel_leaf");
    refer_to(&mut m, "landscape/steel_rock01", "landscape/steel_leaf");
    select_members(&mut m, ROCK);
    m.click_item(LEAF, true, false);
    let steps = m.history.undo.len();
    assert_eq!(m.run_menu(MenuAction::ClearInputAlias), None);
    assert_eq!(m.history.undo.len(), steps + 1, "one undo step");
    idle_long(&mut m);
    let check = |m: &AppModel| {
        assert_eq!(set_id_of(m, ROCK), "landscape/rock01");
        assert_eq!(set_id_of(m, LEAF), "landscape/leaf");
        assert_eq!(
            pbr_settings_of(m, "landscape/rock01").unwrap()["specular_level"],
            serde_json::json!(0.5)
        );
        assert_eq!(
            pbr_settings_of(m, "landscape/leaf").unwrap()["specular_level"],
            serde_json::json!(0.25)
        );
        assert_eq!(borrow_of_borrower(m).as_deref(), Some("landscape/rock01"));
        assert_eq!(group_sets(m), ["landscape/rock01", "landscape/leaf"]);
        assert_eq!(intended_subject(m), "set:landscape/rock01");
    };
    check(&m);
    m.undo();
    idle_long(&mut m);
    assert_eq!(set_id_of(&m, ROCK), "landscape/steel_rock01");
    assert_eq!(
        borrow_of_borrower(&m).as_deref(),
        Some("landscape/steel_rock01")
    );
    m.redo();
    idle_long(&mut m);
    check(&m);
}

/// Note NW2: a set whose original id already has an entry keeps its entry and every reference; the alias still goes
/// and the kept-entry warning names the set.
#[test]
fn clear_input_alias_keeps_everything_when_the_original_id_has_an_entry() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_json_value(
        "landscape/rock01",
        "specular_level",
        Some(serde_json::json!(0.5)),
    );
    m.set_skip_also("landscape/rock01", true);
    idle_long(&mut m);
    alias_rock(&mut m);
    refer_to(&mut m, "landscape/steel_rock01", "landscape/leaf");
    m.edit_docs("squatter", None, true, |_, d| {
        d.set_borrow("landscape/rock01", 2, Some("landscape/leaf"));
    });
    idle_long(&mut m);
    select_members(&mut m, ROCK);
    assert_eq!(m.run_menu(MenuAction::ClearInputAlias), None);
    idle_long(&mut m);
    assert_eq!(m.read_as_of(ROCK), None, "the alias is cleared");
    let text = sets_text(&m);
    assert!(text.contains("steel_rock01"), "{text}");
    assert_eq!(
        borrow_of_borrower(&m).as_deref(),
        Some("landscape/steel_rock01")
    );
    assert_eq!(group_sets(&m)[0], "landscape/steel_rock01");
    assert_eq!(intended_subject(&m), "set:landscape/steel_rock01");
    assert!(
        project_text(&m).contains("skip = [\"landscape/steel_rock01\"]"),
        "the Also opt-out stays"
    );
    assert!(m
        .messages
        .entries()
        .any(|e| e.text.starts_with("landscape/steel_rock01:")
            && e.text.contains("kept under the old id")));
}

/// Note NW2: the Clear click waits for the plan that follows an Apply, since the set keys it reads are the last
/// plan's.
#[test]
fn clear_input_alias_is_refused_while_a_plan_is_pending() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_json_value(
        "landscape/rock01",
        "specular_level",
        Some(serde_json::json!(0.5)),
    );
    idle_long(&mut m);
    select_members(&mut m, ROCK);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m).recipe.prefix = "steel_".into();
    assert!(m.apply_rename());
    select_members(&mut m, ROCK);
    let entry = m
        .item_menu()
        .into_iter()
        .find(|e| e.action == MenuAction::ClearInputAlias)
        .expect("listed");
    assert!(entry.disabled.is_some(), "off while the plan is out");
    let read_as = m.read_as_of(ROCK);
    let msg = m.run_menu(MenuAction::ClearInputAlias).expect("a message");
    assert!(msg.contains("Planning"), "{msg}");
    assert!(!m.clear_input_alias(&[ROCK.into()]));
    assert_eq!(m.read_as_of(ROCK), read_as);
    idle_long(&mut m);
    assert_eq!(set_id_of(&m, ROCK), "landscape/steel_rock01");
    assert_eq!(
        pbr_settings_of(&m, "landscape/steel_rock01").unwrap()["specular_level"],
        serde_json::json!(0.5)
    );
}

/// Note NW9: the dialog says why Apply is off when the file it would write is read-only.
#[test]
fn the_plan_names_a_read_only_file_in_both_modes() {
    // Inputs: the message names the read-only file, or both.
    for (project_bad, sets_bad, want) in [
        (true, false, "sdc.toml is read-only"),
        (false, true, "sdc-project.toml is read-only"),
        (true, true, "sdc.toml and sdc-project.toml are read-only"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = pbr_opened(d.path());
        select_members(&mut m, ROCK);
        m.open_rename(RenameMode::Inputs);
        dialog(&mut m).recipe.prefix = "steel_".into();
        assert!(plan(&m).can_apply(), "premise: writable");
        let bad = d.path().join("bad");
        std::fs::create_dir_all(&bad).unwrap();
        if project_bad {
            std::fs::write(bad.join("sdc.toml"), "this is = = not toml\n").unwrap();
            m.project = Some(sdc_gui::project::ProjectDoc::open(&bad));
        }
        if sets_bad {
            std::fs::write(bad.join("sdc-project.toml"), "this is = = not toml\n").unwrap();
            m.sets_doc = Some(sdc_gui::sets_doc::SetsDoc::open(&bad));
        }
        let p = plan(&m);
        assert_eq!(p.error.as_deref(), Some(want), "{:?}", p.rows);
        assert!(!p.can_apply());
    }

    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_leaf(d.path());
    m.click_item(LEAF, false, false);
    m.run_menu(MenuAction::RenameOutputs);
    dialog(&mut m).recipe.prefix = "big_".into();
    assert!(plan(&m).can_apply(), "premise: writable");
    let bad = d.path().join("bad");
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(bad.join("sdc-project.toml"), "this is = = not toml\n").unwrap();
    m.sets_doc = Some(sdc_gui::sets_doc::SetsDoc::open(&bad));
    let p = plan(&m);
    assert_eq!(
        p.error.as_deref(),
        Some("sdc-project.toml is read-only"),
        "{:?}",
        p.rows
    );
    assert!(!p.can_apply());
    let recipe = m.last_recipe.clone();
    assert!(!m.apply_rename());
    assert_eq!(m.last_recipe, recipe);
    std::fs::write(bad.join("sdc.toml"), "schema_version = 9\n").unwrap();
    m.project = Some(sdc_gui::project::ProjectDoc::open(&bad));
    m.sets_doc = Some(sdc_gui::sets_doc::SetsDoc::open(d.path()));
    assert_eq!(plan(&m).error.as_deref(), Some("sdc.toml is read-only"));
}

/// Review M1: when the new id already has an entry, the old one stays where it is and the user is told.
#[test]
fn rename_inputs_onto_an_existing_entry_says_the_entry_was_kept() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let set = set_id_of(&m, ROCK);
    m.set_json_value(&set, "specular_level", Some(serde_json::json!(0.5)));
    m.set_json_value(
        "landscape/steel_rock01",
        "specular_level",
        Some(serde_json::json!(0.25)),
    );
    idle_long(&mut m);
    select_members(&mut m, ROCK);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m).recipe.prefix = "steel_".into();
    assert!(m.apply_rename());
    idle_long(&mut m);
    assert!(
        m.messages
            .entries()
            .any(|e| e.text.contains("landscape/rock01") && e.text.contains("kept")),
        "{:?}",
        m.messages
            .entries()
            .map(|e| e.text.clone())
            .collect::<Vec<_>>()
    );
}

/// Trace-debug 2026-10-16 #19: an input renamed onto the path another set writes (through its `output_name`) blocks,
/// or both textures are skipped as IN-DUPLICATE.
#[test]
fn an_input_rename_onto_another_sets_output_blocks_apply() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let leaf = set_id_of(&m, LEAF);
    // Note HJ2: an old project's `output_name` (a vanilla set cannot be given one any more).
    seed_output_name(&mut m, &leaf, "steel");
    assert!(output_of(&m, LEAF).ends_with("export/textures/landscape/steel.dds"));
    m.click_item(ROCK, false, false);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m)
        .typed
        .insert(ROCK.into(), "landscape/steel.png".into());
    let p = plan(&m);
    let r = row(&p, ROCK);
    assert!(
        r.problem
            .as_deref()
            .unwrap_or("")
            .contains("already writes"),
        "{:?}",
        r.problem
    );
    assert!(!p.can_apply());
}

/// Trace-debug 2026-10-16 #35: a case-only rename is previewed and enabled, so Apply stores it as an alias.
#[test]
fn a_case_only_rename_is_stored_as_an_alias() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.click_item(LEAF, false, false);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m).recipe.case = Case::Upper;
    let p = plan(&m);
    assert_eq!(row(&p, LEAF).new, "landscape/LEAF.png");
    assert!(p.can_apply());
    let steps = m.history.undo.len();
    assert!(m.apply_rename());
    assert_eq!(m.history.undo.len(), steps + 1);
    idle_long(&mut m);
    assert_eq!(
        m.project.as_ref().unwrap().read_as(LEAF).as_deref(),
        Some("landscape/LEAF.png")
    );
    // Back to its own name: the alias goes.
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m).recipe.case = Case::Lower;
    assert!(m.apply_rename());
    idle_long(&mut m);
    assert_eq!(m.project.as_ref().unwrap().read_as(LEAF), None);
}

/// Owner 2026-10-19: Whole path runs the recipe over the folders and the base name; the map suffix and the
/// extension stay. Off, Find never sees the folders.
#[test]
fn whole_path_renames_folders_in_bulk() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    m.run_menu(MenuAction::RenameInputs);
    dialog(&mut m).recipe.find = "landscape/".into();
    dialog(&mut m).recipe.replace = "stone/".into();
    let p = plan(&m);
    assert_eq!(
        p.matched().0,
        0,
        "base name only: the folder is not searched"
    );
    assert_eq!(row(&p, ROCK).new, ROCK);
    dialog(&mut m).recipe.path = true;
    let p = plan(&m);
    assert_eq!(p.matched(), (2, 2));
    assert_eq!(row(&p, ROCK).new, "stone/rock01.png");
    assert_eq!(row(&p, LEAF).new, "stone/leaf.png");
    assert!(p.can_apply());
    let r = dialog(&mut m);
    r.recipe.find.clear();
    r.recipe.replace.clear();
    r.recipe.prefix = "src/".into();
    r.recipe.suffix = "_old".into();
    let p = plan(&m);
    assert_eq!(
        row(&p, ROCK).new,
        "src/landscape/rock01_old.png",
        "prefix before the folders, suffix before the extension"
    );
}

// ---- Task 2 (Note FA): pins of what the plan and the menu keys give today, before they were made linear.

/// Every field of every row, one line per row (paths with `/`).
fn project(p: &RenamePlan) -> Vec<String> {
    p.rows
        .iter()
        .map(|r| {
            format!(
                "{}|{}|{}|{:?}|{}|{}|{}|{:?}|{:?}|{:?}",
                r.key,
                r.old,
                r.new,
                r.kind,
                r.output,
                r.included,
                r.matched,
                r.problem,
                r.warning,
                r.skipped
            )
            .replace("\\\\", "/")
        })
        .collect()
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn rename_keys_on_the_fixture_follow_the_selection() {
    let d = tempfile::tempdir().unwrap();
    // `leaf` and `rock01` are PBR sets; `odd` is not and takes no part in Outputs (Note HJ1).
    let mut m = pbr_leaf(d.path());
    m.select_all_visible();
    assert_eq!(
        m.rename_keys(RenameMode::Inputs),
        strs(&[
            "landscape/leaf.png",
            "landscape/odd.png",
            "landscape/rock01.png",
            "landscape/rock01_normal.png",
            "landscape/rock01_rmaos"
        ])
    );
    assert_eq!(
        m.rename_keys(RenameMode::Outputs),
        strs(&["landscape/leaf", "landscape/rock01"])
    );
    // Two textures of one set give that set once; the order is the selection's.
    m.click_item("landscape/rock01_normal.png", false, false);
    m.click_item(ROCK, true, false);
    m.click_item(LEAF, true, false);
    assert_eq!(
        m.rename_keys(RenameMode::Inputs),
        strs(&["landscape/rock01_normal.png", ROCK, LEAF])
    );
    assert_eq!(
        m.rename_keys(RenameMode::Outputs),
        strs(&["landscape/rock01", "landscape/leaf"])
    );
    // Selected sets: Inputs takes their members (a set's own order), Outputs the set ids.
    let (rock_set, leaf_set) = (set_key_of(&m, ROCK), set_key_of(&m, LEAF));
    m.click_set(&leaf_set, false, false);
    m.click_set(&rock_set, true, false);
    assert_eq!(
        m.rename_keys(RenameMode::Inputs),
        strs(&[
            "landscape/leaf.png",
            "landscape/rock01.png",
            "landscape/rock01_ao.png",
            "landscape/rock01_normal.png",
            "landscape/rock01_rmaos",
            "landscape/rock01_roughness.png"
        ])
    );
    assert_eq!(
        m.rename_keys(RenameMode::Outputs),
        strs(&["landscape/leaf", "landscape/rock01"])
    );
}

#[test]
fn rename_keys_skip_textures_that_are_in_no_set_in_outputs_mode() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_leaf(d.path());
    let leaf_set = set_key_of(&m, LEAF);
    m.sets.retain(|s| s.key != leaf_set);
    m.invalidate_views();
    m.click_item(LEAF, false, false);
    m.click_item(ROCK, true, false);
    assert_eq!(m.rename_keys(RenameMode::Inputs), strs(&[LEAF, ROCK]));
    assert_eq!(
        m.rename_keys(RenameMode::Outputs),
        strs(&["landscape/rock01"])
    );
    m.click_item(LEAF, false, false);
    assert_eq!(m.rename_keys(RenameMode::Outputs), Vec::<String>::new());
}

#[test]
fn rename_keys_over_sets_that_share_members_and_a_texture_in_two_sets() {
    let d = tempfile::tempdir().unwrap();
    // Clones of the first set (`leaf`), made a PBR set as Outputs mode needs (Note HJ1).
    let mut m = pbr_leaf(d.path());
    let first = m.sets[0].clone();
    m.sets = (0..3)
        .map(|i| {
            let mut s = first.clone();
            s.key = format!("{}{i:04}", first.key);
            s
        })
        .collect();
    m.invalidate_views();
    let keys: Vec<String> = sdc_gui::model::sets::views(&m)
        .iter()
        .map(|v| v.key.clone())
        .collect();
    // Two sets with the same member: Inputs names it once.
    m.click_set(&keys[2], false, false);
    m.click_set(&keys[0], true, false);
    assert_eq!(m.rename_keys(RenameMode::Inputs), strs(&[LEAF]));
    assert_eq!(
        m.rename_keys(RenameMode::Outputs),
        strs(&["landscape/leaf0002", "landscape/leaf0000"])
    );
    // A texture in all three sets: the first set in display order is its set (Outputs); two of them give it once.
    m.click_item(LEAF, false, false);
    assert_eq!(
        m.rename_keys(RenameMode::Outputs),
        strs(&["landscape/leaf0000"])
    );
    assert_eq!(m.selected_set_total(), 1);
    m.click_item(ROCK, true, false);
    assert_eq!(m.rename_keys(RenameMode::Inputs), strs(&[LEAF, ROCK]));
    assert_eq!(
        m.rename_keys(RenameMode::Outputs),
        strs(&["landscape/leaf0000"])
    );
    assert_eq!(m.selected_set_total(), 1);
}

#[test]
fn aliased_selection_keeps_the_selection_order() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.click_item(LEAF, false, false);
    m.click_item(ROCK, true, false);
    m.open_rename(RenameMode::Inputs);
    let d2 = dialog(&mut m);
    d2.typed.insert(LEAF.into(), "landscape/maple.png".into());
    d2.typed.insert(ROCK.into(), "landscape/stone.png".into());
    assert!(m.apply_rename());
    idle_long(&mut m);
    m.click_item("landscape/odd.png", false, false);
    m.click_item(ROCK, true, false);
    m.click_item(LEAF, true, false);
    assert_eq!(m.aliased_selection(), strs(&[ROCK, LEAF]));
    m.click_item(LEAF, false, false);
    m.click_item("landscape/odd.png", true, false);
    assert_eq!(m.aliased_selection(), strs(&[LEAF]));
    m.click_item("landscape/odd.png", false, false);
    assert_eq!(m.aliased_selection(), Vec::<String>::new());
}

/// The Outputs dialog as the user opens it: the sets of `items` selected, then Rename outputs (Note HJ1).
fn open_outputs(m: &mut AppModel, items: &[&str]) {
    let keys: Vec<String> = items.iter().map(|i| set_key_of(m, i)).collect();
    for (n, k) in keys.iter().enumerate() {
        m.click_set(k, n > 0, false);
    }
    m.open_rename(RenameMode::Outputs);
    assert_eq!(dialog(m).keys.len(), items.len());
}

#[test]
fn the_plan_rows_and_collision_messages_are_pinned() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.select_all_visible();
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m).recipe.prefix = "x_".into();
    assert_eq!(
        project(&plan(&m)),
        strs(&[
            "landscape/leaf.png|landscape/leaf.png|landscape/x_leaf.png|Some((\"colour\", \"colour\"))|landscape/x_leaf.dds|true|true|None|None|None",
            "landscape/odd.png|landscape/odd.png|landscape/x_odd.png|Some((\"colour\", \"colour\"))|landscape/x_odd.dds|true|true|None|None|None",
            "landscape/rock01.png|landscape/rock01.png|landscape/x_rock01.png|Some((\"colour\", \"colour\"))|landscape/x_rock01.dds|true|true|None|None|None",
            "landscape/rock01_normal.png|landscape/rock01_normal.png|landscape/x_rock01_normal.png|Some((\"_normal\", \"_normal\"))|landscape/x_rock01_n.dds|true|true|None|None|None",
            "landscape/rock01_rmaos|landscape/rock01_rmaos|landscape/rock01_rmaos|None||true|false|None|None|Some(\"skipped (a packed output has no file of its own)\")",
        ])
    );
    // Outputs (PGPatcher PBR sets only, Note HJ1): rows in the export folder's frame (HJ9).
    let pd = tempfile::tempdir().unwrap();
    let mut pm = pbr_leaf(pd.path());
    open_outputs(&mut pm, &[LEAF, ROCK]);
    dialog(&mut pm).recipe.prefix = "x_".into();
    assert_eq!(
        project(&plan(&pm)),
        strs(&[
            "landscape/leaf|textures/pbr/landscape/leaf|textures/pbr/landscape/x_leaf|None|textures/pbr/landscape/x_leaf.dds|true|true|None|None|None",
            "landscape/rock01|textures/pbr/landscape/rock01|textures/pbr/landscape/x_rock01|None|textures/pbr/landscape/x_rock01.dds (+2 more)|true|true|None|None|None",
        ])
    );
    // Outputs: two sets onto one name (the second is refused).
    let (leaf, rock) = (set_id_of(&pm, LEAF), set_id_of(&pm, ROCK));
    dialog(&mut pm).recipe.prefix.clear();
    let d2 = dialog(&mut pm);
    d2.typed.insert(leaf.clone(), "same".into());
    d2.typed.insert(rock.clone(), "same".into());
    assert_eq!(
        project(&plan(&pm)),
        strs(&[
            "landscape/leaf|textures/pbr/landscape/leaf|textures/pbr/landscape/same|None|textures/pbr/landscape/same.dds|true|true|None|None|None",
            "landscape/rock01|textures/pbr/landscape/rock01|textures/pbr/landscape/same|None|textures/pbr/landscape/same.dds (+2 more)|true|true|Some(\"landscape/leaf is renamed onto textures/pbr/landscape/same.dds too\")|None|None",
        ])
    );
    // Outputs: a set onto a name a selected set gives up.
    dialog(&mut pm).typed.insert(rock.clone(), "leaf".into());
    assert_eq!(
        project(&plan(&pm))[1],
        "landscape/rock01|textures/pbr/landscape/rock01|textures/pbr/landscape/leaf|None|textures/pbr/landscape/leaf.dds (+2 more)|true|true|None|None|None"
    );
    // Outputs: a set onto the output of a set that is not renamed.
    pm.dialog = None;
    open_outputs(&mut pm, &[ROCK]);
    dialog(&mut pm).typed.insert(rock.clone(), "LEAF".into());
    assert_eq!(
        project(&plan(&pm)),
        strs(&[
            "landscape/rock01|textures/pbr/landscape/rock01|textures/pbr/landscape/LEAF|None|textures/pbr/landscape/LEAF.dds (+2 more)|true|true|Some(\"landscape/leaf already writes textures/pbr/landscape/LEAF.dds\")|None|None",
        ])
    );
    let rock = set_id_of(&m, ROCK);
    // Inputs: onto a name another file has, two files onto one name, one onto a name another file gives up.
    m.select_all_visible();
    m.open_rename(RenameMode::Inputs);
    let d2 = dialog(&mut m);
    d2.typed.insert(LEAF.into(), "landscape/odd.png".into());
    d2.typed.insert(ROCK.into(), "landscape/same.png".into());
    d2.typed
        .insert("landscape/odd.png".into(), "landscape/same.png".into());
    d2.typed.insert(
        "landscape/rock01_normal.png".into(),
        "landscape/leaf.png".into(),
    );
    assert_eq!(
        project(&plan(&m)),
        strs(&[
            "landscape/leaf.png|landscape/leaf.png|landscape/odd.png|Some((\"colour\", \"colour\"))|landscape/odd.dds|true|true|Some(\"landscape/odd.png already has this name\")|None|None",
            "landscape/odd.png|landscape/odd.png|landscape/same.png|Some((\"colour\", \"colour\"))|landscape/same.dds|true|true|None|None|None",
            "landscape/rock01.png|landscape/rock01.png|landscape/same.png|Some((\"colour\", \"colour\"))|landscape/same.dds|true|true|Some(\"landscape/odd.png is renamed to this name too\")|None|None",
            "landscape/rock01_normal.png|landscape/rock01_normal.png|landscape/leaf.png|Some((\"_normal\", \"colour\"))|landscape/leaf.dds|true|true|Some(\"landscape/leaf.png already has this name\")|Some(\"read as colour now (was _normal)\")|None",
            "landscape/rock01_rmaos|landscape/rock01_rmaos|landscape/rock01_rmaos|None||true|false|None|None|Some(\"skipped (a packed output has no file of its own)\")",
        ])
    );
    // A locked slot skips its texture.
    let rock_diffuse = sdc_gui::model::sets::SlotKind::Diffuse
        .slot_number()
        .unwrap();
    m.set_slot_lock(&rock, rock_diffuse, true).unwrap();
    dialog(&mut m).typed.clear();
    dialog(&mut m).recipe.prefix = "y_".into();
    let p = project(&plan(&m));
    assert_eq!(
        p[2],
        "landscape/rock01.png|landscape/rock01.png|landscape/y_rock01.png|Some((\"colour\", \"colour\"))|landscape/y_rock01.dds|true|true|None|None|Some(\"skipped (locked)\")"
    );
    assert_eq!(p[0].matches("skipped").count(), 0);
}

fn rename_menu(
    entries: Vec<sdc_gui::model::bulk::MenuEntry>,
) -> Vec<(MenuAction, String, Option<String>)> {
    entries
        .into_iter()
        .filter(|e| {
            matches!(
                e.action,
                MenuAction::RenameInputs | MenuAction::RenameOutputs | MenuAction::ClearInputAlias
            )
        })
        .map(|e| (e.action, e.label, e.disabled))
        .collect()
}

#[test]
fn the_item_and_set_menus_keep_their_rename_entries_in_order() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_leaf(d.path());
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    let f2 = format!("  {}", sdc_gui::ui::actions::keys_text("rename"));
    assert_eq!(
        rename_menu(m.item_menu()),
        vec![
            (
                MenuAction::RenameInputs,
                format!("Rename inputs…{f2}"),
                None
            ),
            (
                MenuAction::RenameOutputs,
                "Rename outputs…".to_string(),
                None
            ),
        ]
    );
    m.open_rename(RenameMode::Inputs);
    let d2 = dialog(&mut m);
    d2.typed.insert(LEAF.into(), "landscape/maple.png".into());
    assert!(m.apply_rename());
    idle_long(&mut m);
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    assert_eq!(
        rename_menu(m.item_menu()),
        vec![
            (
                MenuAction::RenameInputs,
                format!("Rename inputs…{f2}"),
                None
            ),
            (
                MenuAction::RenameOutputs,
                "Rename outputs…".to_string(),
                None
            ),
            (
                MenuAction::ClearInputAlias,
                "Clear input alias (1)".to_string(),
                None
            ),
        ]
    );
    let (a, b) = (set_key_of(&m, ROCK), set_key_of(&m, LEAF));
    m.click_set(&a, false, false);
    m.click_set(&b, true, false);
    assert_eq!(
        rename_menu(m.set_menu()),
        vec![
            (
                MenuAction::RenameOutputs,
                "Rename outputs…".to_string(),
                None
            ),
            (
                MenuAction::ClearInputAlias,
                "Clear input alias (1)".to_string(),
                None
            ),
        ]
    );
}

const EXPORT_COMMENT: &str = "# rocks stay out of Vanilla";

/// Writes `EXPORT_COMMENT` above `skip` inside `[export]`, through the document's public text and restore (SM-R6).
fn comment_the_export_table(m: &mut AppModel) {
    m.edit_docs("Comment [export]", None, false, |p, _| {
        let text = p.text();
        let at = text.find("skip").expect("an [export] skip line");
        let mut seeded = text.clone();
        seeded.insert_str(at, &format!("{EXPORT_COMMENT}\n"));
        p.restore(&seeded);
    });
}

fn project_text(m: &AppModel) -> String {
    m.project.as_ref().unwrap().text()
}

/// SM-O6: a Textures-view rename of a set's diffuse moves the set's Also export opt-out with it (inside the one
/// undo step), and keeps the `[export]` comments.
#[test]
fn a_textures_view_rename_moves_the_also_opt_out() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_skip_also("landscape/rock01", true);
    idle_long(&mut m);
    comment_the_export_table(&mut m);
    idle_long(&mut m);
    assert!(m.also_skipped("landscape/rock01"));
    assert!(project_text(&m).contains(EXPORT_COMMENT));
    let before_project = project_text(&m);
    let before_sets = m.sets_doc.as_ref().unwrap().text();
    m.click_item(ROCK, false, false);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m).recipe.prefix = "steel_".into();
    assert!(m.apply_rename());
    idle_long(&mut m);
    assert!(
        m.also_skipped("landscape/steel_rock01"),
        "the opt-out follows"
    );
    assert!(
        !m.also_skipped("landscape/rock01"),
        "none left on the old id"
    );
    assert!(
        project_text(&m).contains(EXPORT_COMMENT),
        "the [export] comment survives"
    );
    m.undo();
    idle_long(&mut m);
    assert_eq!(project_text(&m), before_project);
    assert_eq!(m.sets_doc.as_ref().unwrap().text(), before_sets);
    assert!(m.also_skipped("landscape/rock01"));
}

/// One direction of the chain: both diffuses read under unused aliases (physical paths are always reserved, so a
/// chain runs over aliases), `skipped` is the only opted-out set, and the typed names make the retargets
/// `from_a -> to_a` and `from_b -> to_b`, where one's new name is the other's old one.
fn chain(skipped: &str, typed: [(&str, &str); 2], expect_skipped: &str, expect_not: &[&str]) {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.decide(LEAF, Answer::Subtype(Subtype::PbrAlbedo));
    idle_long(&mut m);
    m.edit_docs("aliases", None, true, |p, _| {
        p.set_read_as(ROCK, Some("landscape/a.png"));
        p.set_read_as(LEAF, Some("landscape/b.png"));
    });
    idle_long(&mut m);
    assert_eq!(set_id_of(&m, ROCK), "landscape/a");
    assert_eq!(set_id_of(&m, LEAF), "landscape/b");
    m.set_skip_also(skipped, true);
    idle_long(&mut m);
    let before = project_text(&m);
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    m.open_rename(RenameMode::Inputs);
    for (k, v) in typed {
        dialog(&mut m).typed.insert(k.into(), v.into());
    }
    assert!(
        plan(&m).can_apply(),
        "the chain can apply: {:?}",
        plan(&m).rows
    );
    assert!(m.apply_rename());
    idle_long(&mut m);
    assert!(m.also_skipped(expect_skipped), "the opt-out moved once");
    for id in expect_not {
        assert!(!m.also_skipped(id), "{id} must not be skipped");
    }
    m.undo();
    idle_long(&mut m);
    assert_eq!(project_text(&m), before);
    assert!(m.also_skipped(skipped));
}

/// SM-O6 (SM-R3): `a -> b`, `b -> c` in one Apply moves each opt-out once: a skip on `a` ends on `b`, never `c`.
#[test]
fn a_rename_chain_moves_each_opt_out_once() {
    chain(
        "landscape/a",
        [(ROCK, "landscape/b.png"), (LEAF, "landscape/c.png")],
        "landscape/b",
        &["landscape/c", "landscape/a"],
    );
    // Reverse order: leaf takes rock's alias, rock goes to a new name.
    chain(
        "landscape/b",
        [(LEAF, "landscape/a.png"), (ROCK, "landscape/c.png")],
        "landscape/a",
        &["landscape/c", "landscape/b"],
    );
}

/// SM-O6 fixture: `key_less_json_sets` (two created sets borrow slot 1 from rock01), plus a lamp set whose emissive
/// rock borrows into slot 3, a `specular_level` on rock's entry and a pinned format on rock's diffuse.
fn borrow_fixture(dir: &Path) -> (AppModel, (engine::config::Format, engine::config::ColorTag)) {
    let mut m = key_less_json_sets(dir);
    let r = dir.join("textures/landscape");
    ImageBuffer::from_fn(64, 64, |x, y| Rgb([(x * 4) as u8, (y * 4) as u8, 40u8]))
        .save(r.join("lamp.png"))
        .unwrap();
    ImageBuffer::from_fn(64, 64, |x, _| Rgb([(x * 4) as u8, 10u8, 10u8]))
        .save(r.join("lamp_g.png"))
        .unwrap();
    m.replan();
    idle_long(&mut m);
    m.decide("landscape/lamp.png", Answer::Subtype(Subtype::PbrAlbedo));
    m.decide(
        "landscape/lamp_g.png",
        Answer::Subtype(Subtype::PbrEmissive),
    );
    idle_long(&mut m);
    m.edit_docs("borrow", None, true, |_, s| {
        s.set_borrow("landscape/rock01", 3, Some("landscape/lamp"))
    });
    m.set_json_value(
        "landscape/rock01",
        "specular_level",
        Some(serde_json::json!(0.5)),
    );
    idle_long(&mut m);
    let st = m.item(ROCK).unwrap().job.as_ref().unwrap().profile.subtype;
    let current = m.item(ROCK).unwrap().job.as_ref().unwrap().profile.format;
    let (f, t) = *engine::policy::allowed_encodings(st, m.target)
        .iter()
        .find(|(f, _)| *f != current)
        .expect("a second format for a TruePBR albedo");
    m.set_format(ROCK, f, t);
    idle_long(&mut m);
    (m, (f, t))
}

fn view_of(m: &AppModel, id: &str) -> Option<sdc_gui::model::sets::SetView> {
    sdc_gui::model::sets::views(m)
        .iter()
        .find(|v| v.id == id)
        .cloned()
}

fn slot_n(v: &sdc_gui::model::sets::SetView, n: u8) -> Option<sdc_gui::model::sets::SlotFill> {
    v.slots
        .iter()
        .find(|(k, _)| k.slot_number() == Some(n))
        .map(|(_, f)| f.clone())
}

/// The resolved borrows and settings that must survive a rename of rock's diffuse: slot 3 from lamp, `specular_level`
/// and the created sets' slot 1 from `rock`.
fn assert_rock_kept(
    m: &AppModel,
    rock: &str,
    fmt: (engine::config::Format, engine::config::ColorTag),
) {
    use sdc_gui::model::sets::SlotFill;
    let v = view_of(m, rock).unwrap_or_else(|| panic!("no set {rock}"));
    assert!(
        matches!(slot_n(&v, 3), Some(SlotFill::Borrowed { from, item })
            if from == "landscape/lamp" && item == "landscape/lamp_g.png"),
        "slot 3 stays borrowed from the lamp: {:?}",
        slot_n(&v, 3)
    );
    assert_eq!(pbr_settings_of(m, rock).unwrap()["specular_level"], 0.5);
    for id in ["landscape/empty", "landscape/other"] {
        let c = view_of(m, id).unwrap();
        assert!(
            matches!(slot_n(&c, 1), Some(SlotFill::Borrowed { from, .. }) if from == rock),
            "{id} slot 1 borrows from {rock}: {:?}",
            slot_n(&c, 1)
        );
    }
    let j = m.item(ROCK).unwrap().job.as_ref().unwrap();
    assert_eq!(
        (j.profile.format, j.profile.color.tag),
        fmt,
        "pinned format"
    );
}

/// SM-O6 (SM-R2), case A: a Textures-view rename of one member, the diffuse, keeps its set's settings and borrows:
/// the entry follows the set's new automatic id, both ways of borrowing still resolve, and the pinned format stays
/// on the renamed file. Whether the other members then group apart by name is the naming rule, not asserted here.
#[test]
fn a_textures_view_rename_of_one_member_keeps_the_sets_settings_and_borrows() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, fmt) = borrow_fixture(d.path());
    assert_rock_kept(&m, "landscape/rock01", fmt);
    let before_sets = m.sets_doc.as_ref().unwrap().text();
    m.click_item(ROCK, false, false);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m).recipe.prefix = "steel_".into();
    assert!(m.apply_rename());
    idle_long(&mut m);
    assert_eq!(set_id_of(&m, ROCK), "landscape/steel_rock01");
    assert_rock_kept(&m, "landscape/steel_rock01", fmt);
    assert!(
        pbr_settings_of(&m, "landscape/rock01").is_none_or(|s| s["specular_level"].is_null()),
        "no entry is left under the old id holding the values"
    );
    m.undo();
    idle_long(&mut m);
    assert_eq!(m.sets_doc.as_ref().unwrap().text(), before_sets);
    assert_rock_kept(&m, "landscape/rock01", fmt);
}

/// SM-O6 (SM-R2), case B: renaming a non-diffuse member alone retargets nothing: rock keeps its id, settings,
/// borrows and format, and the normal stays in its set.
#[test]
fn a_textures_view_rename_of_a_non_diffuse_member_keeps_the_sets_settings_and_borrows() {
    use sdc_gui::model::sets::{SlotFill, SlotKind};
    let d = tempfile::tempdir().unwrap();
    let (mut m, fmt) = borrow_fixture(d.path());
    let normal = "landscape/rock01_normal.png";
    m.click_item(normal, false, false);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m)
        .typed
        .insert(normal.into(), "landscape/rock01_n.png".into());
    assert!(m.apply_rename());
    idle_long(&mut m);
    assert_eq!(
        m.read_as_of(normal).as_deref(),
        Some("landscape/rock01_n.png")
    );
    assert_eq!(set_id_of(&m, ROCK), "landscape/rock01");
    assert_rock_kept(&m, "landscape/rock01", fmt);
    let v = view_of(&m, "landscape/rock01").unwrap();
    assert!(matches!(
        v.slots.get(&SlotKind::Normal),
        Some(SlotFill::Own { .. })
    ));
}
/// SM-O5, Task 1: a set selection never goes to Inputs mode, even by the mode switch's own call.
#[test]
fn set_rename_mode_never_turns_a_set_selection_to_inputs() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_leaf(d.path());
    let (a, b) = (set_key_of(&m, ROCK), set_key_of(&m, LEAF));
    m.click_set(&a, false, false);
    m.click_set(&b, true, false);
    m.open_rename(RenameMode::Outputs);
    m.set_rename_mode(RenameMode::Inputs);
    assert_eq!(dialog(&mut m).mode, RenameMode::Outputs);
}

/// Final fix wave M4: opening the dialog in Inputs mode over a set selection is refused too, by the mode call and by
/// the menu action, with one set selected and with two.
#[test]
fn open_rename_refuses_inputs_over_a_set_selection() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_leaf(d.path());
    let (a, b) = (set_key_of(&m, ROCK), set_key_of(&m, LEAF));
    m.click_set(&a, false, false);
    m.open_rename(RenameMode::Inputs);
    assert!(m.dialog.is_none(), "one set: {:?}", m.dialog);
    m.run_menu(MenuAction::RenameInputs);
    assert!(m.dialog.is_none(), "one set, menu: {:?}", m.dialog);
    m.click_set(&b, true, false);
    m.open_rename(RenameMode::Inputs);
    assert!(m.dialog.is_none(), "two sets: {:?}", m.dialog);
}

/// Rock's diffuse is read as `a` and the leaf's as `b`, in the saved order [a, b].
fn read_as_a_and_b(dir: &Path) -> AppModel {
    let mut m = pbr_opened(dir);
    m.decide(LEAF, Answer::Subtype(Subtype::PbrAlbedo));
    idle_long(&mut m);
    m.edit_docs("aliases", None, true, |p, s| {
        p.set_read_as(ROCK, Some("landscape/a.png"));
        p.set_read_as(LEAF, Some("landscape/b.png"));
        s.set_order(&strs(&["landscape/a", "landscape/b"]));
    });
    idle_long(&mut m);
    assert_eq!(set_id_of(&m, ROCK), "landscape/a");
    assert_eq!(set_id_of(&m, LEAF), "landscape/b");
    m
}

fn set_level(m: &mut AppModel, id: &str, v: f64) {
    m.set_json_value(id, "specular_level", Some(serde_json::json!(v)));
    idle_long(m);
}

/// The `specular_level` the set `id`'s own entry holds.
fn level(m: &AppModel, id: &str) -> Option<f64> {
    let doc = m.sets_doc.as_ref().unwrap();
    let e = doc.entries().iter().find(|e| e.id == id)?.clone();
    e.settings.get("specular_level")?.as_f64()
}

/// Rename rock and the leaf together, in one Apply.
fn rename_both(m: &mut AppModel, rock: &str, leaf: &str) {
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    m.open_rename(RenameMode::Inputs);
    dialog(m).typed.insert(ROCK.into(), rock.into());
    dialog(m).typed.insert(LEAF.into(), leaf.into());
    assert!(plan(m).can_apply(), "{:?}", plan(m).rows);
    assert!(m.apply_rename());
    idle_long(m);
}

/// Undo takes both documents back to the exact text they had.
fn undo_restores(m: &mut AppModel, before: (String, String)) {
    m.undo();
    idle_long(m);
    assert_eq!((project_text(m), sets_text(m)), before);
}

/// Note NW2: `a -> b`, `b -> c` in one Apply moves both sets at once: the order keeps both places, and each set's
/// settings and references go to its own new id, whether or not both have an entry.
#[test]
fn a_rename_chain_moves_the_order_settings_and_references_at_once() {
    for leaf_entry in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = read_as_a_and_b(d.path());
        set_level(&mut m, "landscape/a", 0.5);
        if leaf_entry {
            set_level(&mut m, "landscape/b", 0.25);
        }
        refer_to(&mut m, "landscape/a", "landscape/b");
        let before = (project_text(&m), sets_text(&m));
        rename_both(&mut m, "landscape/b.png", "landscape/c.png");
        assert_eq!(
            m.sets_doc.as_ref().unwrap().order(),
            ["landscape/b", "landscape/c"],
            "leaf entry: {leaf_entry}"
        );
        assert_eq!(set_id_of(&m, ROCK), "landscape/b");
        assert_eq!(set_id_of(&m, LEAF), "landscape/c");
        assert_eq!(level(&m, "landscape/b"), Some(0.5));
        assert_eq!(level(&m, "landscape/c"), leaf_entry.then_some(0.25));
        assert_eq!(level(&m, "landscape/a"), None);
        assert_eq!(borrow_of_borrower(&m).as_deref(), Some("landscape/b"));
        assert_eq!(group_sets(&m), ["landscape/b", "landscape/c"]);
        assert_eq!(intended_subject(&m), "set:landscape/b");
        undo_restores(&mut m, before);
    }
}

/// Note NW2: the chain the other way round (the second set takes the id the first leaves), and a swap.
#[test]
fn a_reverse_chain_and_a_swap_move_both_sets_at_once() {
    for rock_to in ["c", "b"] {
        let d = tempfile::tempdir().unwrap();
        let mut m = read_as_a_and_b(d.path());
        set_level(&mut m, "landscape/a", 0.5);
        set_level(&mut m, "landscape/b", 0.25);
        refer_to(&mut m, "landscape/a", "landscape/b");
        let before = (project_text(&m), sets_text(&m));
        rename_both(
            &mut m,
            &format!("landscape/{rock_to}.png"),
            "landscape/a.png",
        );
        let rock = format!("landscape/{rock_to}");
        assert_eq!(
            m.sets_doc.as_ref().unwrap().order(),
            [rock.as_str(), "landscape/a"]
        );
        assert_eq!(level(&m, &rock), Some(0.5));
        assert_eq!(level(&m, "landscape/a"), Some(0.25));
        assert_eq!(borrow_of_borrower(&m), Some(rock.clone()));
        assert_eq!(group_sets(&m), [rock.as_str(), "landscape/a"]);
        assert_eq!(intended_subject(&m), format!("set:{rock}"));
        undo_restores(&mut m, before);
    }
}

/// Two sets that swap ids swap their Match menus' slots, and Undo swaps them back.
#[test]
fn a_swap_moves_both_match_menus() {
    let d = tempfile::tempdir().unwrap();
    let mut m = read_as_a_and_b(d.path());
    let menus = |a, b| {
        [
            ("landscape/a".to_string(), a),
            ("landscape/b".to_string(), b),
        ]
        .into()
    };
    m.match_menu = menus(4, 6);
    rename_both(&mut m, "landscape/b.png", "landscape/a.png");
    assert_eq!(m.match_menu, menus(6, 4));
    m.undo();
    idle_long(&mut m);
    assert_eq!(m.match_menu, menus(4, 6));
}

/// Note NW2: an entry already at the chain's end keeps the second set where it is, so its id stays taken and the
/// first set stays too, each with its settings, references and opt-out, and a warning names both. With no entry of its
/// own the first set still never mixes its references into the kept one's.
#[test]
fn a_chain_into_a_kept_set_keeps_every_pair() {
    for rock_entry in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = read_as_a_and_b(d.path());
        if rock_entry {
            set_level(&mut m, "landscape/a", 0.5);
        }
        set_level(&mut m, "landscape/b", 0.25);
        m.edit_docs("squatter", None, true, |_, s| {
            s.set_borrow("landscape/c", 2, Some("landscape/odd"));
        });
        idle_long(&mut m);
        m.set_skip_also("landscape/a", true);
        idle_long(&mut m);
        refer_to(&mut m, "landscape/a", "landscape/b");
        let before = (project_text(&m), sets_text(&m));
        rename_both(&mut m, "landscape/b.png", "landscape/c.png");
        assert_eq!(sets_text(&m), before.1, "nothing moved ({rock_entry})");
        assert!(project_text(&m).contains("skip = [\"landscape/a\"]"));
        for id in ["landscape/a:", "landscape/b:"] {
            assert!(
                m.messages
                    .entries()
                    .any(|e| e.text.starts_with(id) && e.text.contains("kept under the old id")),
                "{id}"
            );
        }
        undo_restores(&mut m, before);
    }
}

/// Note NW2: a set the user named follows its own automatic id once, and the set after it in the chain keeps its own.
#[test]
fn a_rename_chain_keeps_a_user_named_sets_source() {
    let d = tempfile::tempdir().unwrap();
    let mut m = read_as_a_and_b(d.path());
    m.rename_set("landscape/a", "cliffs").unwrap();
    idle_long(&mut m);
    set_level(&mut m, "cliffs", 0.5);
    set_level(&mut m, "landscape/b", 0.25);
    let before = (project_text(&m), sets_text(&m));
    rename_both(&mut m, "landscape/b.png", "landscape/c.png");
    assert_eq!(set_id_of(&m, ROCK), "cliffs");
    assert_eq!(set_id_of(&m, LEAF), "landscape/c");
    assert_eq!(level(&m, "cliffs"), Some(0.5));
    assert_eq!(level(&m, "landscape/c"), Some(0.25));
    undo_restores(&mut m, before);
}

/// Note NW2: Clear makes the same chain: `b_albedo.png` read as `a` returns to `b` while `c.png`, read as `b`, returns
/// to `c`.
#[test]
fn clearing_aliases_that_form_a_chain_moves_both_sets_at_once() {
    const B: &str = "landscape/b_albedo.png";
    const C: &str = "landscape/c.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    for f in [B, C] {
        let p = m.root.clone().unwrap().join(f);
        ImageBuffer::from_fn(64, 64, |x, y| Rgb([(x * 4) as u8, (y * 4) as u8, 40u8]))
            .save(p)
            .unwrap();
    }
    m.replan();
    idle_long(&mut m);
    for f in [B, C] {
        m.decide(f, Answer::Subtype(Subtype::PbrAlbedo));
    }
    idle_long(&mut m);
    m.edit_docs("aliases", None, true, |p, s| {
        p.set_read_as(B, Some("landscape/a.png"));
        p.set_read_as(C, Some("landscape/b.png"));
        s.set_order(&strs(&["landscape/a", "landscape/b"]));
    });
    idle_long(&mut m);
    assert_eq!(set_id_of(&m, B), "landscape/a");
    assert_eq!(set_id_of(&m, C), "landscape/b");
    set_level(&mut m, "landscape/a", 0.5);
    let before = (project_text(&m), sets_text(&m));
    assert!(m.clear_input_alias(&[B.into(), C.into()]));
    idle_long(&mut m);
    assert_eq!(set_id_of(&m, B), "landscape/b");
    assert_eq!(set_id_of(&m, C), "landscape/c");
    assert_eq!(
        m.sets_doc.as_ref().unwrap().order(),
        ["landscape/b", "landscape/c"]
    );
    assert_eq!(level(&m, "landscape/b"), Some(0.5));
    assert_eq!(level(&m, "landscape/c"), None);
    undo_restores(&mut m, before);
}

/// Two `[inputs]` keys on rock's diffuse, the exact one first in the file; the engine's order is the keys' own.
fn two_keys_on_rock(dir: &Path, stem_alias: &str) -> AppModel {
    let mut m = pbr_opened(dir);
    let keys = format!(
        "\n[inputs.\"landscape/rock01.png\"]\nas = \"landscape/b.png\"\n\n[inputs.\"landscape/rock01\"]\nas = \"{stem_alias}\"\n"
    );
    m.edit_docs("two keys", None, true, |p, _| {
        let text = p.text() + &keys;
        p.restore(&text);
    });
    idle_long(&mut m);
    m
}

/// The name the engine read rock's diffuse under in the last plan.
fn engine_reads(m: &AppModel) -> String {
    m.item(ROCK)
        .unwrap()
        .job
        .as_ref()
        .unwrap()
        .game_path
        .clone()
}

/// Note NW3: with two `[inputs]` keys on one file the GUI shows the alias the engine used (the first valid one in key
/// order), Clear removes both keys, and the set's settings return to its own id from the alias in use.
#[test]
fn the_gui_reads_and_clears_the_alias_the_engine_chose() {
    // The second alias changes the extension, which the engine refuses, so there the exact key's alias is in use.
    for (stem_alias, used) in [("landscape/a.png", "a"), ("landscape/a.tga", "b")] {
        let d = tempfile::tempdir().unwrap();
        let mut m = two_keys_on_rock(d.path(), stem_alias);
        let used = format!("landscape/{used}");
        assert!(
            engine_reads(&m).ends_with(&format!("{used}.png")),
            "premise: {}",
            engine_reads(&m)
        );
        assert_eq!(m.read_as_of(ROCK), Some(format!("{used}.png")));
        assert_eq!(set_id_of(&m, ROCK), used);
        set_level(&mut m, &used, 0.5);
        assert!(m.clear_input_alias(&[ROCK.into()]));
        idle_long(&mut m);
        assert!(
            !project_text(&m).contains("[inputs"),
            "{}",
            project_text(&m)
        );
        assert!(engine_reads(&m).ends_with("landscape/rock01.png"));
        assert_eq!(level(&m, "landscape/rock01"), Some(0.5));
        assert_eq!(level(&m, &used), None);
    }
}

/// Note NW3: a new alias is written where the engine reads it, not on the key it refuses.
#[test]
fn a_new_alias_on_a_file_with_two_keys_takes_effect() {
    let d = tempfile::tempdir().unwrap();
    let mut m = two_keys_on_rock(d.path(), "landscape/a.png");
    m.edit_docs("alias", None, true, |p, _| {
        p.set_read_as(ROCK, Some("landscape/c.png"))
    });
    idle_long(&mut m);
    assert_eq!(m.read_as_of(ROCK).as_deref(), Some("landscape/c.png"));
    assert!(
        engine_reads(&m).ends_with("landscape/c.png"),
        "{}",
        engine_reads(&m)
    );
}

/// Note NW2: a set with no entry of its own does not move its place in the order or its references onto an id that a
/// set staying where it is has an entry for; the set moving onto the kept one is kept too, and both are named.
#[test]
fn a_chain_whose_end_has_an_entry_keeps_a_set_without_one() {
    let d = tempfile::tempdir().unwrap();
    let mut m = read_as_a_and_b(d.path());
    set_level(&mut m, "landscape/a", 0.5);
    m.edit_docs("stationary", None, true, |_, s| {
        s.set_borrow("landscape/c", 2, Some("landscape/odd"));
        s.set_order(&strs(&["landscape/a", "landscape/b", "landscape/c"]));
    });
    idle_long(&mut m);
    refer_to(&mut m, "landscape/a", "landscape/b");
    let before = (project_text(&m), sets_text(&m));
    rename_both(&mut m, "landscape/b.png", "landscape/c.png");
    assert_eq!(
        m.sets_doc.as_ref().unwrap().order(),
        ["landscape/a", "landscape/b", "landscape/c"]
    );
    assert_eq!(sets_text(&m), before.1);
    for id in ["landscape/a:", "landscape/b:"] {
        assert!(
            m.messages
                .entries()
                .any(|e| e.text.starts_with(id) && e.text.contains("kept under the old id")),
            "{id}"
        );
    }
    undo_restores(&mut m, before);
}

/// Note NW2: a created set keeps its id when its diffuse is read under another name, so its Also opt-out stays, from
/// the rename dialog, Clear and the input name box.
#[test]
fn a_created_set_keeps_its_also_opt_out() {
    const SET: &str = "landscape/rock01";
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.edit_docs("created", None, true, |_, s| {
        s.create_set(SET);
        s.add_member(SET, ROCK);
    });
    idle_long(&mut m);
    m.set_skip_also(SET, true);
    idle_long(&mut m);
    let kept = |m: &AppModel, what: &str| {
        assert_eq!(set_id_of(m, ROCK), SET, "{what}: the created set stays");
        assert!(m.also_skipped(SET), "{what}: {}", project_text(m));
    };
    kept(&m, "premise");
    m.click_item(ROCK, false, false);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m)
        .typed
        .insert(ROCK.into(), "landscape/b.png".into());
    assert!(m.apply_rename());
    idle_long(&mut m);
    kept(&m, "rename");
    assert!(m.clear_input_alias(&[ROCK.into()]));
    idle_long(&mut m);
    kept(&m, "clear");
    m.set_input_name(SET, "textures/landscape/b").unwrap();
    idle_long(&mut m);
    assert_eq!(m.read_as_of(ROCK).as_deref(), Some("landscape/b.png"));
    kept(&m, "input name");
}

const WALL_PNG: &str = "landscape/wall.png";
const WALL_TGA: &str = "landscape/wall.tga";

/// `wall.png` and `wall.tga` in the project, with the `[inputs]` table `inputs`.
fn two_walls(dir: &Path, inputs: &str) -> AppModel {
    walls(dir, &[WALL_PNG, WALL_TGA], inputs)
}

fn walls(dir: &Path, files: &[&str], inputs: &str) -> AppModel {
    let mut m = pbr_opened(dir);
    for f in files {
        let p = m.root.clone().unwrap().join(f);
        ImageBuffer::from_fn(64, 64, |x, y| Rgb([(x * 4) as u8, (y * 4) as u8, 40u8]))
            .save(p)
            .unwrap();
    }
    m.edit_docs("walls", None, true, |p, _| {
        let text = p.text() + inputs;
        p.restore(&text);
    });
    m.replan();
    idle_long(&mut m);
    m
}

/// The name the last plan read `key` under.
fn planned_name(m: &AppModel, key: &str) -> String {
    let i = m.item(key).unwrap_or_else(|| panic!("no item {key}"));
    i.job.as_ref().expect("a job").game_path.clone()
}

/// Note NW3: a key without an extension names both `wall.png` and `wall.tga`. Clear and Rename on the TGA leave the
/// PNG's alias as it is, whether or not the TGA has a key of its own, and the TGA's new name takes effect.
#[test]
fn clear_and_rename_leave_an_alias_another_file_uses() {
    const SHARED: &str = "\n[inputs.\"landscape/wall\"]\nas = \"landscape/stone.png\"\n";
    const OWN: &str = "\n[inputs.\"landscape/wall.tga\"]\nas = \"landscape/brick.tga\"\n";
    for own in [true, false] {
        for clear in [true, false] {
            let what = format!("own key {own}, clear {clear}");
            let d = tempfile::tempdir().unwrap();
            let inputs = format!("{SHARED}{}", if own { OWN } else { "" });
            let mut m = two_walls(d.path(), &inputs);
            assert!(
                planned_name(&m, WALL_PNG).ends_with("landscape/stone.png"),
                "premise"
            );
            if clear {
                m.clear_input_alias(&[WALL_TGA.into()]);
            } else {
                m.click_item(WALL_TGA, false, false);
                m.open_rename(RenameMode::Inputs);
                dialog(&mut m)
                    .typed
                    .insert(WALL_TGA.into(), "landscape/slab.tga".into());
                assert!(m.apply_rename(), "{what}");
            }
            idle_long(&mut m);
            let text = project_text(&m);
            assert!(text.contains(SHARED.trim()), "{what}: {text}");
            assert!(!text.contains("brick"), "{what}: {text}");
            assert!(
                planned_name(&m, WALL_PNG).ends_with("landscape/stone.png"),
                "{what}"
            );
            let tga = if clear {
                WALL_TGA
            } else {
                "landscape/slab.tga"
            };
            assert!(planned_name(&m, WALL_TGA).ends_with(tga), "{what}");
        }
    }
}

/// Note NW3: the PNG whose alias is the shared key is renamed and cleared on that key, the one the engine reads.
#[test]
fn the_shared_key_in_use_is_written_and_cleared() {
    let d = tempfile::tempdir().unwrap();
    let mut m = two_walls(
        d.path(),
        "\n[inputs.\"landscape/wall\"]\nas = \"landscape/stone.png\"\n",
    );
    m.click_item(WALL_PNG, false, false);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m)
        .typed
        .insert(WALL_PNG.into(), "landscape/slab.png".into());
    assert!(m.apply_rename());
    idle_long(&mut m);
    assert!(planned_name(&m, WALL_PNG).ends_with("landscape/slab.png"));
    assert!(m.clear_input_alias(&[WALL_PNG.into()]));
    assert!(
        !project_text(&m).contains("[inputs"),
        "{}",
        project_text(&m)
    );
}

/// Types the names `names` into the Rename dialog for these files and applies it.
fn rename_as(m: &mut AppModel, names: &[(&str, &str)]) -> bool {
    m.click_item(names[0].0, false, false);
    for (key, _) in &names[1..] {
        m.click_item(key, true, false);
    }
    m.open_rename(RenameMode::Inputs);
    let typed = names.iter().map(|(k, n)| (k.to_string(), n.to_string()));
    dialog(m).typed.extend(typed);
    m.apply_rename()
}

/// Its name without the extension is `wall.png`.
const COMPOUND: &str = "landscape/wall.png.tga";

/// Note RO4: the PNG's full name is the key that names the compound TGA, and only that one can take the alias. Catches a new
/// name of the PNG that is written over it, alone or with the TGA's own.
#[test]
fn a_new_name_is_not_written_over_the_alias_of_another_file() {
    let line = "[inputs.\"landscape/wall.png\"]\nas = \"landscape/stone.tga\"\n";
    let open = |dir: &Path, files: &[&str]| {
        let m = walls(dir, files, &format!("\n{line}"));
        assert!(
            planned_name(&m, COMPOUND).ends_with("landscape/stone.tga"),
            "premise"
        );
        m
    };
    let brick = (WALL_PNG, "landscape/brick.png");
    let tile = (COMPOUND, "landscape/tile.tga");
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), &[WALL_PNG, COMPOUND]);
    let before = project_text(&m);
    assert!(rename_as(&mut m, &[brick]), "{}", m.status_line);
    idle_long(&mut m);
    assert!(project_text(&m).contains(line), "{}", project_text(&m));
    assert!(planned_name(&m, WALL_PNG).ends_with(brick.1));
    assert!(planned_name(&m, COMPOUND).ends_with("landscape/stone.tga"));
    assert!(m.clear_input_alias(&[WALL_PNG.into()]));
    idle_long(&mut m);
    assert_eq!(project_text(&m), before);
    assert!(rename_as(&mut m, &[brick, tile]), "{}", m.status_line);
    idle_long(&mut m);
    for (key, name) in [brick, tile] {
        assert!(
            planned_name(&m, key).ends_with(name),
            "{}",
            project_text(&m)
        );
    }

    // `wall` names a third file, so the PNG has no name of its own.
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), &[WALL_PNG, COMPOUND, WALL_TGA]);
    let before = (project_text(&m), sets_text(&m));
    assert!(!rename_as(&mut m, &[brick]), "{}", project_text(&m));
    assert_eq!((project_text(&m), sets_text(&m)), before);
    let why = format!("[inputs.\"{WALL_PNG}\"] in sdc.toml also renames {COMPOUND}");
    assert!(m.status_line.contains(&why), "{}", m.status_line);
    m.dialog = None;
    assert!(rename_as(&mut m, &[brick, tile]), "{}", m.status_line);
    idle_long(&mut m);
    for (key, name) in [brick, tile] {
        assert!(
            planned_name(&m, key).ends_with(name),
            "{}",
            project_text(&m)
        );
    }
}

/// Note RO4: a key that gives another file its name too is neither rewritten nor removed for one of them. Catches a line of
/// the other file that is written over, one that goes with the key, and a refusal once the set records have moved.
#[test]
fn an_alias_key_that_names_another_file_is_refused_unless_both_change() {
    let own = "\n[inputs.\"landscape/wall\"]\nas = \"landscape/stone\"\n\n[inputs.\"landscape/wall.tga\"]\nas = \"landscape/slate.tga\"\n";
    let compound = "\n[inputs.\"landscape/wall.png\"]\nas = \"landscape/stone\"\n";
    for (inputs, file, other, key) in [
        (own, WALL_PNG, WALL_TGA, "landscape/wall"),
        (own, WALL_TGA, WALL_PNG, "landscape/wall"),
        (compound, COMPOUND, WALL_PNG, "landscape/wall.png"),
        (compound, WALL_PNG, COMPOUND, "landscape/wall.png"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = walls(d.path(), &[file, other], inputs);
        let before = (project_text(&m), sets_text(&m), m.history.undo.len());
        let ext = &file[file.len() - 3..];
        for clear in [true, false] {
            m.status_line.clear();
            let done = if clear {
                m.clear_input_alias(&[file.into()])
            } else {
                rename_as(&mut m, &[(file, &format!("landscape/slab.{ext}"))])
            };
            let what = format!("{file}, clear {clear}: {}", m.status_line);
            assert!(!done, "{what}");
            let named = format!("[inputs.\"{key}\"] in sdc.toml also renames {other}");
            assert!(m.status_line.contains(&named), "{what}");
            let now = (project_text(&m), sets_text(&m), m.history.undo.len());
            assert_eq!(now, before, "{what}");
            m.dialog = None;
        }
        assert!(m.clear_input_alias(&[file.into(), other.into()]));
        assert!(!project_text(&m).contains("[inputs"), "{file}");
        idle_long(&mut m);
        m.undo();
        idle_long(&mut m);
        assert_eq!(project_text(&m), before.0);
        let names = [
            (WALL_PNG, "landscape/slab.png"),
            (COMPOUND, "landscape/tile.tga"),
            (WALL_TGA, "landscape/tile.tga"),
        ];
        let names: Vec<_> = (names.into_iter())
            .filter(|n| [file, other].contains(&n.0))
            .collect();
        assert!(rename_as(&mut m, &names), "{file}: {}", m.status_line);
        idle_long(&mut m);
        for (key, name) in names {
            assert!(
                planned_name(&m, key).ends_with(name),
                "{}",
                project_text(&m)
            );
        }
    }
}

/// Note RO4: the shown name is the engine's where the first of two aliases is another file's name, a name another file's
/// alias has first, or a file in a folder that is not read. Catches a new name on the key that is not in use.
#[test]
fn the_name_shown_is_the_one_the_engine_took() {
    let leaf = "\n[inputs.\"landscape/leaf.png\"]\nas = \"landscape/c.png\"\n";
    for (first, more, takes_first) in [
        (LEAF, "", false),
        ("landscape/c.png", leaf, false),
        ("_sdc/stone.png", "", true),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = two_keys_on_rock(d.path(), first);
        let hidden = m.root.clone().unwrap().join("_sdc");
        std::fs::create_dir_all(&hidden).unwrap();
        std::fs::copy(m.root.clone().unwrap().join(LEAF), hidden.join("stone.png")).unwrap();
        m.edit_docs("more", None, true, |p, _| {
            let text = p.text() + more;
            p.restore(&text);
        });
        idle_long(&mut m);
        let used = if takes_first {
            first
        } else {
            "landscape/b.png"
        };
        assert!(
            engine_reads(&m).ends_with(used),
            "premise: {}",
            engine_reads(&m)
        );
        assert_eq!(m.read_as_of(ROCK).as_deref(), Some(used));
        let before = project_text(&m);
        assert!(
            rename_as(&mut m, &[(ROCK, "landscape/slab.png")]),
            "{}",
            m.status_line
        );
        let line = |name: &str| format!("as = \"{name}\"\n");
        let at = if takes_first {
            "rock01\"]\n"
        } else {
            "rock01.png\"]\n"
        };
        let (old, new) = (
            format!("{at}{}", line(used)),
            format!("{at}{}", line("landscape/slab.png")),
        );
        assert!(before.contains(&old), "{before}");
        assert_eq!(project_text(&m), before.replace(&old, &new));
        idle_long(&mut m);
        assert!(engine_reads(&m).ends_with("landscape/slab.png"));
        assert!(m.clear_input_alias(&[ROCK.into()]));
        idle_long(&mut m);
        assert!(!project_text(&m).contains("rock01.png\"]\nas"));
        assert!(engine_reads(&m).ends_with(ROCK));
        assert_eq!(project_text(&m).contains("[inputs"), !more.is_empty());
    }
}

/// Note PB5: which files a key names is looked up once for a Clear of many. Catches a read of `[inputs]` for each file.
#[test]
fn a_clear_of_many_aliases_reads_the_keys_no_more_often() {
    let walks = |n: usize| {
        let d = tempfile::tempdir().unwrap();
        let files: Vec<String> = (0..n).map(|i| format!("t{i}.png")).collect();
        let alias = |i: usize| format!("[inputs.t{i}]\nas = \"u{i}\"\n");
        let toml: String = (0..n).map(alias).collect();
        let names: Vec<&str> = files.iter().map(String::as_str).collect();
        let mut m = flat_fixture(d.path(), &names, &toml);
        let before = sdc_gui::project::alias_walks();
        assert!(m.clear_input_alias(&files), "{}", m.status_line);
        let walks = sdc_gui::project::alias_walks() - before;
        assert!(!project_text(&m).contains("[inputs"));
        walks
    };
    assert_eq!(walks(4), walks(40));
}

/// Note NW3: every tile asks for its file's alias on each frame, so the keys are read once per document revision.
#[test]
fn asking_for_an_alias_again_reads_no_keys() {
    let d = tempfile::tempdir().unwrap();
    let mut m = two_keys_on_rock(d.path(), "landscape/a.png");
    m.read_as_of(ROCK);
    let before = sdc_gui::project::alias_walks();
    for _ in 0..10 {
        for key in [ROCK, LEAF] {
            m.read_as_of(key);
        }
    }
    assert_eq!(sdc_gui::project::alias_walks(), before);
    m.edit_docs("alias", None, true, |p, _| p.set_read_as(ROCK, None));
    assert_eq!(m.read_as_of(ROCK), None, "an edit is seen at once");
}

/// Note HE8(a): a kept DDS writes nothing, so it shares no output with the source beside it.
#[test]
fn a_kept_dds_beside_its_source_does_not_block_an_input_name() {
    let d = tempfile::tempdir().unwrap();
    bc1_dds(&d.path().join("textures/landscape/rock01.dds"));
    let mut m = opened(d.path());
    let dds = "landscape/rock01.dds";
    assert!(m.item(dds).unwrap().kept_dds(), "guard: a kept DDS");
    let set = set_id_of(&m, ROCK);
    assert_eq!(set_id_of(&m, dds), set, "guard: one set holds both");
    let p = m.input_name_plan(&set, "textures/landscape/stone");
    assert!(p.is_ok(), "{:?}", p.err());
    m.click_item(ROCK, false, false);
    m.click_item(dds, true, false);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m).recipe.prefix = "x_".into();
    let p = plan(&m);
    assert!(p.can_apply(), "{:?}", p.rows);
    assert!(m.apply_rename(), "{}", m.status_line);
    idle_long(&mut m);
    assert!(
        m.item(ROCK).unwrap().job.is_some(),
        "the source still converts"
    );
    assert!(m.item(dds).unwrap().kept_dds(), "the DDS is still kept");
}

#[test]
fn an_input_takes_the_name_of_a_kept_dds_left_alone() {
    let d = tempfile::tempdir().unwrap();
    bc1_dds(&d.path().join("textures/landscape/lone.dds"));
    let mut m = opened(d.path());
    m.click_item(LEAF, false, false);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m)
        .typed
        .insert(LEAF.into(), "landscape/lone.png".into());
    let p = plan(&m);
    assert_eq!(row(&p, LEAF).problem, None);
    assert!(p.can_apply());
}

/// A duplicate has no job either, but the engine counts its output.
#[test]
fn two_duplicate_inputs_still_cannot_be_renamed_onto_one_output() {
    let d = tempfile::tempdir().unwrap();
    for name in ["wall.png", "wall.tga"] {
        let p = d.path().join("textures/landscape").join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        image::RgbImage::from_pixel(64, 64, image::Rgb([90, 90, 90]))
            .save(p)
            .unwrap();
    }
    let mut m = opened(d.path());
    let keys = ["landscape/wall.png", "landscape/wall.tga"];
    for k in keys {
        let it = m.item(k).unwrap();
        assert!(it.job.is_none() && !it.job_key.is_empty(), "guard: {k}");
    }
    m.click_item(keys[0], false, false);
    m.click_item(keys[1], true, false);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m).recipe.prefix = "x_".into();
    let p = plan(&m);
    assert!(
        p.rows.iter().any(|r| r
            .problem
            .as_deref()
            .is_some_and(|w| w.contains("is renamed to write"))),
        "{:?}",
        p.rows
    );
}

/// Note HE8(a), the other way round: the kept DDS is the file renamed, and it takes the name a source writes.
#[test]
fn a_kept_dds_may_be_renamed_beside_the_source_that_writes_that_name() {
    let d = tempfile::tempdir().unwrap();
    bc1_dds(&d.path().join("textures/landscape/spare.dds"));
    let mut m = opened(d.path());
    let spare = "landscape/spare.dds";
    m.click_item(spare, false, false);
    m.open_rename(RenameMode::Inputs);
    dialog(&mut m)
        .typed
        .insert(spare.into(), "landscape/rock01.dds".into());
    let p = plan(&m);
    assert_eq!(row(&p, spare).problem, None);
    assert!(p.can_apply());
}
