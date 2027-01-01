//! Note HG: a set the user marked Advanced skin that holds only `_n`, `_sk` and `_wet` is a shared set: the maps other
//! skin sets use. The GUI shows it as shared, with only those maps, and writes no `.csskin.json` for it.
use crate::support;
use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use image::{ImageBuffer, Rgb};
use sdc_gui::model::bottom::problems;
use sdc_gui::model::cs_skin_json::skin_json_plan;
use sdc_gui::model::pbr_export::json_entries;
use sdc_gui::model::sets::{
    kind_text, set_views, shared_cells, slot_row, DropChoice, DropOutcome, SetView, SlotKind,
};
use sdc_gui::model::AppModel;
use sdc_gui::settings::GuiSettings;
use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;
use support::idle;
use support::{session, shapes};

pub const X: &str = "textures/s/x";

fn colour(dir: &Path, rel: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(64, 64, |x, y| Rgb([(x * 4) as u8, (y * 4) as u8, 90u8]))
        .save(p)
        .unwrap();
}

/// A project at `dir` holding `files` (PNGs), `textures/s/x` marked Advanced skin in `sdc-project.toml`, exported to
/// `<dir>/export`. Tasks 4-6 extend this.
pub fn project(dir: &Path, files: &[&str]) -> AppModel {
    project_toml(
        dir,
        files,
        &format!("[[sets]]\nid = \"{X}\"\nshader = \"advanced_skin\"\n"),
    )
}

/// `project` with the whole text of `sdc-project.toml` given.
pub fn project_toml(dir: &Path, files: &[&str], toml: &str) -> AppModel {
    for f in files {
        colour(dir, f);
    }
    std::fs::write(dir.join("sdc-project.toml"), toml).unwrap();
    let settings = GuiSettings {
        export_folder: Some(dir.join("export")),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(dir.to_path_buf());
    idle(&mut m);
    m
}

/// Layout F of the engine's `shared_skin` tests: `x_normal`, `x_sk`, `x_wet` under `textures/s`.
pub fn shared(dir: &Path) -> AppModel {
    project(
        dir,
        &[
            "textures/s/x_normal.png",
            "textures/s/x_sk.png",
            "textures/s/x_wet.png",
        ],
    )
}

pub fn view(m: &AppModel, id: &str) -> SetView {
    set_views(m)
        .into_iter()
        .find(|v| v.id == id)
        .unwrap_or_else(|| panic!("no set {id}"))
}

fn kinds(v: &SetView) -> Vec<SlotKind> {
    shared_cells(v, slot_row(v.shader.as_ref(), &v.slots))
        .iter()
        .map(|c| c.kind)
        .collect()
}

#[test]
fn a_shared_set_reads_shared() {
    let d = tempfile::tempdir().unwrap();
    let m = shared(d.path());
    let v = view(&m, X);
    assert!(v.shared, "{:?}", v.slots);
    assert!(!v.skin && !v.pbr);
    assert_eq!(kind_text(&m, &v), "shared");
    assert_eq!(
        sdc_gui::model::sets::badge_text(&m, &v),
        "shared skin maps (no JSON)"
    );
    assert!(json_entries(&m).is_empty());
    assert!(skin_json_plan(&m).0.is_empty());
}

#[test]
fn a_shared_set_has_no_skin_skip_row() {
    let d = tempfile::tempdir().unwrap();
    let m = shared(d.path());
    assert!(view(&m, X).shared);
    assert!(
        skin_json_plan(&m).1.iter().all(|(id, ..)| id != X),
        "{:?}",
        skin_json_plan(&m).1
    );
    let rows = problems(&m);
    assert!(
        rows.iter().all(|p| !p.text.contains("Advanced skin needs")),
        "{rows:?}"
    );
}

#[test]
fn a_shared_set_shows_only_its_maps() {
    let d = tempfile::tempdir().unwrap();
    let m = shared(d.path());
    let v = view(&m, X);
    let full = slot_row(v.shader.as_ref(), &v.slots);
    assert!(full.iter().any(|c| c.kind == SlotKind::Diffuse), "{full:?}");
    let mut got = kinds(&v);
    got.sort();
    let mut want = vec![
        SlotKind::Normal,
        SlotKind::SkinSk,
        SlotKind::SkinWet,
        SlotKind::SkinDetail,
    ];
    want.sort();
    assert_eq!(got, want);
}

#[test]
fn a_set_with_only_an_rfaos_is_not_shared() {
    let d = tempfile::tempdir().unwrap();
    let m = project(d.path(), &["textures/s/x_rfaos.png"]);
    let v = view(&m, X);
    assert!(!v.shared, "{:?}", v.slots);
    assert!(kinds(&v).contains(&SlotKind::Diffuse), "all its cards stay");
    assert!(
        skin_json_plan(&m).1.iter().any(|(id, _, why)| id == X
            && matches!(why, sdc_gui::model::cs_skin_json::SkinSkip::NoDiffuse)),
        "{:?}",
        skin_json_plan(&m).1
    );
}

#[test]
fn a_wet_member_of_a_shared_set_keeps_its_tail() {
    let d = tempfile::tempdir().unwrap();
    let m = shared(d.path());
    use sdc_gui::model::rename::{plan_rename, RenameDialog, RenameMode};
    let v = view(&m, X);
    let mut dlg = RenameDialog {
        mode: RenameMode::Inputs,
        keys: v.members.clone(),
        ..RenameDialog::default()
    };
    dlg.recipe.suffix = "2".into();
    let p = plan_rename(&m, &dlg);
    let r = p
        .rows
        .iter()
        .find(|r| r.key == "textures/s/x_wet.png")
        .unwrap_or_else(|| panic!("{:?}", p.rows));
    assert_eq!(r.new, "textures/s/x2_wet.png");
    assert_eq!(r.kind, Some(("_wet".to_string(), "_wet".to_string())));
    // Apply: the saved input mapping and the re-planned output keep the tail.
    let mut m = m;
    m.dialog = Some(sdc_gui::model::Dialog::Rename(dlg));
    assert!(m.apply_rename());
    idle(&mut m);
    assert_eq!(
        m.read_as_of("textures/s/x_wet.png").as_deref(),
        Some("textures/s/x2_wet.png")
    );
    let out = m
        .item("textures/s/x_wet.png")
        .and_then(|i| i.job.as_ref())
        .map(|j| j.output.to_string_lossy().replace('\\', "/"))
        .expect("the wet job");
    assert!(out.ends_with("x2_wet.dds"), "{out}");
}

#[test]
fn a_wet_can_be_dropped_on_a_shared_set() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(
        d.path(),
        &[
            "textures/s/x_normal.png",
            "textures/s/x_sk.png",
            "textures/s/rock.png",
            "textures/s/rock_rfaos.png",
            "textures/s/rock_wet.png",
        ],
    );
    assert!(view(&m, X).shared);
    assert!(view(&m, "textures/s/rock").skin);
    // The shared set has no `_wet` of its own, so the share lands in the empty slot.
    let out = m.drop_choice("textures/s/rock_wet.png", X, DropChoice::Share);
    assert!(matches!(out, DropOutcome::Joined), "{out:?}");
    idle(&mut m);
    assert!(view(&m, X).slots.contains_key(&SlotKind::SkinWet));
}

/// A shared set `x` (with its own `_wet`), a skin set `rock` and an ordinary set `plain`.
fn with_neighbours(dir: &Path) -> AppModel {
    project(
        dir,
        &[
            "textures/s/x_normal.png",
            "textures/s/x_sk.png",
            "textures/s/x_wet.png",
            "textures/s/rock.png",
            "textures/s/rock_rfaos.png",
            "textures/s/rock_wet.png",
            "textures/s/plain.png",
        ],
    )
}

#[test]
fn a_wet_is_still_refused_on_an_ordinary_set() {
    let d = tempfile::tempdir().unwrap();
    let mut m = with_neighbours(d.path());
    assert!(!view(&m, "textures/s/plain").skin && !view(&m, "textures/s/plain").shared);
    let out = m.drop_choice(
        "textures/s/rock_wet.png",
        "textures/s/plain",
        DropChoice::Share,
    );
    assert!(matches!(out, DropOutcome::Refused(_)), "{out:?}");
}

#[test]
fn a_wet_on_an_occupied_shared_slot_asks_to_replace() {
    let d = tempfile::tempdir().unwrap();
    let mut m = with_neighbours(d.path());
    assert!(view(&m, X).shared);
    let out = m.drop_choice("textures/s/rock_wet.png", X, DropChoice::Share);
    assert!(matches!(out, DropOutcome::AskReplace { .. }), "{out:?}");
}

#[test]
fn a_set_given_a_height_map_is_no_longer_shared_and_shows_it() {
    let d = tempfile::tempdir().unwrap();
    let mut m = shared(d.path());
    colour(d.path(), "textures/s/rock_p.png");
    m.replan();
    idle(&mut m);
    m.edit_docs("add", None, true, |_, s| {
        s.add_member(X, "textures/s/rock_p.png")
    });
    idle(&mut m);
    let v = view(&m, X);
    assert!(
        v.members.iter().any(|k| k.ends_with("rock_p.png")),
        "{:?}",
        v.members
    );
    assert!(!v.shared, "{:?}", v.slots);
    assert!(kinds(&v).contains(&SlotKind::Height), "{:?}", kinds(&v));
}

#[test]
fn the_statics_choice_is_off_on_a_shared_set() {
    let d = tempfile::tempdir().unwrap();
    statics_are_off(shared(d.path()));
}

/// A kept `x_wet.dds` (not re-encoded, so no job and no slot) leaves the set shared.
#[test]
fn a_kept_dds_member_leaves_a_set_shared() {
    let d = tempfile::tempdir().unwrap();
    support::bc1_dds(&d.path().join("textures/s/x_wet.dds"));
    let m = project(
        d.path(),
        &["textures/s/x_normal.png", "textures/s/x_sk.png"],
    );
    let v = view(&m, X);
    let wet = v
        .members
        .iter()
        .find(|k| k.ends_with("x_wet.dds"))
        .unwrap_or_else(|| panic!("{:?}", v.members));
    assert!(m.item(wet).is_some_and(|i| i.job.is_none()), "no job");
    assert!(v.shared, "{:?}", v.slots);
    assert_eq!(kind_text(&m, &v), "shared");
    let diffuse = shared_cells(&v, slot_row(v.shader.as_ref(), &v.slots))
        .iter()
        .filter(|c| matches!(c.kind, SlotKind::Diffuse | SlotKind::Rmaos))
        .count();
    assert_eq!(diffuse, 0);
    assert!(skin_json_plan(&m).1.iter().all(|(id, ..)| id != X));
    statics_are_off(m);
}

/// A kept `x_zz9.dds` named by a preset's `[suffix_aliases] zz9 = "n"` leaves the set shared: the engine groups with
/// the loaded aliases, so the GUI reads the member by them too.
#[test]
fn an_aliased_kept_dds_member_leaves_a_set_shared() {
    let d = tempfile::tempdir().unwrap();
    support::bc1_dds(&d.path().join("textures/s/x_zz9.dds"));
    let presets = d.path().join("user-presets");
    std::fs::create_dir_all(&presets).unwrap();
    std::fs::write(
        presets.join("mine.toml"),
        "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\n\
         [suffix_aliases]\nzz9 = \"n\"\n",
    )
    .unwrap();
    let mut m = project(d.path(), &["textures/s/x_sk.png"]);
    m.user_presets = Some(presets);
    m.replan();
    idle(&mut m);
    let v = view(&m, X);
    let kept = v
        .members
        .iter()
        .find(|k| k.ends_with("x_zz9.dds"))
        .unwrap_or_else(|| panic!("{:?}", v.members));
    assert!(m.item(kept).is_some_and(|i| i.job.is_none()), "no job");
    assert!(v.shared, "{:?}", v.slots);
    assert!(skin_json_plan(&m).1.iter().all(|(id, ..)| id != X));
}

fn statics_are_off(mut m: AppModel) {
    use sdc_gui::model::cs_pbr::{Kind, Statics};
    m.add_cs_block(X, Kind::Txst);
    m.set_cs_statics(X, Statics::Always);
    let key = view(&m, X).key;
    m.select_set(&key);
    let mut h = harness(m, 1280.0);
    h.run();
    h.get_by_label("CS PBR records").click();
    h.run();
    for name in ["auto", "always", "never"] {
        let n = h
            .query_all_by_role_and_label(egui::accesskit::Role::Button, name)
            .next()
            .unwrap_or_else(|| panic!("no {name} button"));
        assert!(n.accesskit_node().is_disabled(), "{name}");
    }
    assert_eq!(
        h.query_all_by_label_contains("PGPatcher entry written")
            .count(),
        0
    );
    h.get_by_label(sdc_gui::ui::cs_pbr::SHARED_NO_PGP);
}

fn harness(m: AppModel, w: f32) -> Harness<'static, AppModel> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(w, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h
}

#[test]
fn the_editor_of_a_shared_set_has_rows_for_its_maps_only() {
    let d = tempfile::tempdir().unwrap();
    let mut m = shared(d.path());
    let key = view(&m, X).key;
    m.select_set(&key);
    let mut h = harness(m, 1100.0);
    h.run();
    for label in ["Normal", "Skin", "Skin wet", "Skin detail"] {
        support::slot_rect(&h, label);
    }
    for label in ["Diffuse", "Diffuse (slot 1)", "RMAOS", "RFAOS (slot 6)"] {
        assert_eq!(h.query_all_by_label(label).count(), 0, "{label}");
    }
}

// ---- Task 4: a mapped set writes to its record's paths ----

use engine::sets::OutputKey;
use sdc_gui::model::pbr_export::{export_blocks, path_collisions};
use sdc_gui::model::sets::engine_inputs;
use sdc_gui::sets_doc::TxstMap;

pub const M: &str = "textures/s/e/x";
const REC: &str = "[sets.txst]\nplugin = \"Skyrim.esm\"\nformid = \"000800\"\nedid = \"MyBody\"\n\
    slot1 = \"textures/s/e/femalebody.dds\"\nslot2 = \"textures/s/body_n.dds\"\n";
const M_FILES: &[&str] = &[
    "textures/s/e/x.png",
    "textures/s/e/x_n.png",
    "textures/s/e/x_rfaos.png",
    "textures/s/e/x_wet.png",
];

fn skin_set(id: &str, extra: &str) -> String {
    format!("[[sets]]\nid = \"{id}\"\nshader = \"advanced_skin\"\n{extra}")
}

fn mapped(dir: &Path, extra: &str) -> AppModel {
    project_toml(dir, M_FILES, &(skin_set(M, extra) + REC))
}

fn out(m: &AppModel, key: &str) -> String {
    m.item(key)
        .and_then(|i| i.job.as_ref())
        .map(|j| j.output.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|| panic!("no job for {key}"))
}

fn record(slots: &[(u8, &str)]) -> TxstMap {
    TxstMap {
        plugin: "Skyrim.esm".into(),
        formid: "000800".into(),
        edid: "MyBody".into(),
        slots: slots.iter().map(|(n, p)| (*n, p.to_string())).collect(),
        base: None,
    }
}

fn entry(m: &AppModel, id: &str) -> sdc_gui::sets_doc::SetEntry {
    m.sets_doc
        .as_ref()
        .unwrap()
        .entries()
        .iter()
        .find(|e| engine::sets::same_id(&e.id, id))
        .cloned()
        .unwrap_or_else(|| panic!("no entry {id}"))
}

#[test]
fn a_file_writes_to_its_records_path() {
    let d = tempfile::tempdir().unwrap();
    let m = mapped(d.path(), "");
    assert!(out(&m, "textures/s/e/x.png").ends_with("/textures/s/e/femalebody.dds"));
    assert!(out(&m, "textures/s/e/x_n.png").ends_with("/textures/s/body_n.dds"));
    assert_eq!(
        engine_inputs(&m)
            .1
            .get(&OutputKey::File("textures/s/e/x.png".into())),
        Some(&std::path::PathBuf::from("textures/s/e/femalebody.dds"))
    );
}

#[test]
fn the_material_file_follows_the_diffuse() {
    let d = tempfile::tempdir().unwrap();
    let m = mapped(d.path(), "");
    let rows = skin_json_plan(&m).0;
    let row = rows.iter().find(|r| r.0 == M).expect("a plan row");
    let json = row.2.to_string_lossy().replace('\\', "/");
    assert!(
        json.ends_with("/textures/s/e/femalebody.csskin.json"),
        "{json}"
    );
}

#[test]
fn a_file_with_no_record_slot_keeps_its_path() {
    let d = tempfile::tempdir().unwrap();
    let m = mapped(d.path(), "");
    assert!(out(&m, "textures/s/e/x_rfaos.png").ends_with("/textures/s/e/x_rfaos.dds"));
    assert!(out(&m, "textures/s/e/x_wet.png").ends_with("/textures/s/e/x_wet.dds"));
    let d2 = tempfile::tempdir().unwrap();
    let plain = project_toml(d2.path(), M_FILES, &skin_set(M, ""));
    let texts =
        |m: &AppModel| -> Vec<String> { problems(m).iter().map(|p| p.text.clone()).collect() };
    assert_eq!(texts(&m), texts(&plain), "no new warning");
}

#[test]
fn a_packed_output_follows_slot_six() {
    let d = tempfile::tempdir().unwrap();
    let toml = "[[sets]]\nid = \"textures/s/q\"\nshader = \"advanced_skin\"\n[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\nedid = \"Q\"\n\
        slot6 = \"textures/s/z_rfaos.dds\"\n";
    let m = project_toml(
        d.path(),
        &["textures/s/q.png", "textures/s/q_roughness.png"],
        toml,
    );

    let packed = m
        .items
        .iter()
        .find(|i| i.kind == sdc_gui::model::items::ItemKind::Packed)
        .expect("a packed output");
    let o = packed
        .job
        .as_ref()
        .unwrap()
        .output
        .to_string_lossy()
        .replace('\\', "/");
    assert!(o.ends_with("/textures/s/z_rfaos.dds"), "{o}");
}

#[test]
fn the_record_beats_output_name() {
    let d = tempfile::tempdir().unwrap();
    // `output_name` belongs to the set table, so it goes before `[sets.txst]`.
    let toml = skin_set(M, "output_name = \"steel\"\n") + REC;
    let m = project_toml(d.path(), M_FILES, &toml);
    assert!(out(&m, "textures/s/e/x.png").ends_with("/textures/s/e/femalebody.dds"));
    assert!(out(&m, "textures/s/e/x_rfaos.png").ends_with("/textures/s/e/steel_rfaos.dds"));
}

#[test]
fn an_input_name_is_untouched() {
    use sdc_gui::model::rename::{plan_rename, RenameDialog, RenameMode};
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), M_FILES);
    let mut dlg = RenameDialog {
        mode: RenameMode::Inputs,
        keys: view(&m, M).members.clone(),
        ..RenameDialog::default()
    };
    dlg.recipe.suffix = "2".into();
    let _ = plan_rename(&m, &dlg);
    m.dialog = Some(sdc_gui::model::Dialog::Rename(dlg));
    assert!(m.apply_rename());
    idle(&mut m);
    let key = "textures/s/e/x_rfaos.png";
    let alias = m.read_as_of(key);
    assert_eq!(alias.as_deref(), Some("textures/s/e/x2_rfaos.png"));
    let id = set_views(&m)
        .into_iter()
        .find(|v| v.members.iter().any(|k| k == key))
        .unwrap()
        .id;
    m.map_record(&id, record(&[(1, "textures/s/e/femalebody.dds")]))
        .unwrap();
    idle(&mut m);
    assert_eq!(m.read_as_of(key), alias);
    assert!(out(&m, "textures/s/e/x.png").ends_with("femalebody.dds"));
}

#[test]
fn two_sets_on_one_record_path_are_a_collision() {
    let d = tempfile::tempdir().unwrap();
    let rec = "[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\nedid = \"E\"\nslot1 = \"textures/s/same.dds\"\n";
    let toml = format!(
        "{}{rec}{}{rec}",
        skin_set("textures/s/a", ""),
        skin_set("textures/s/b", "")
    );
    let m = project_toml(d.path(), &["textures/s/a.png", "textures/s/b.png"], &toml);
    let rows = path_collisions(&m);
    assert!(rows.iter().any(|r| r.text.contains("same.dds")), "{rows:?}");
    let advice = &rows
        .iter()
        .find(|r| r.text.contains("same.dds"))
        .unwrap()
        .toml;
    assert!(
        advice.contains("record mapping") && advice.contains("[sets.txst]"),
        "{advice}"
    );
    assert!(
        !advice.contains("rename") && !advice.contains("match1"),
        "{advice}"
    );
    assert!(
        export_blocks(&m)
            .iter()
            .any(|r| r.text.contains("same.dds")),
        "export is blocked"
    );
    let n = engine_inputs(&m)
        .1
        .values()
        .filter(|p| p.ends_with("same.dds"))
        .count();
    assert_eq!(n, 1, "the engine sees one of them");
}

#[test]
fn a_replaced_output_name_reserves_no_path() {
    let d = tempfile::tempdir().unwrap();
    let rec = |p: &str| {
        format!("[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\nedid = \"E\"\nslot1 = \"{p}\"\n")
    };
    let toml = format!(
        "{}{}{}{}",
        skin_set("textures/s/a", "output_name = \"steel\"\n"),
        rec("textures/s/body.dds"),
        skin_set("textures/s/b", ""),
        rec("textures/s/steel.dds")
    );
    let m = project_toml(d.path(), &["textures/s/a.png", "textures/s/b.png"], &toml);
    assert!(out(&m, "textures/s/a.png").ends_with("/textures/s/body.dds"));
    assert!(out(&m, "textures/s/b.png").ends_with("/textures/s/steel.dds"));
    assert!(path_collisions(&m).is_empty(), "{:?}", path_collisions(&m));
}

#[test]
fn a_spelling_variant_of_a_record_path_collides() {
    let d = tempfile::tempdir().unwrap();
    let rec = |p: &str| {
        format!("[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\nedid = \"E\"\nslot1 = \"{p}\"\n")
    };
    let toml = format!(
        "{}{}{}{}",
        skin_set("textures/s/a", ""),
        rec("textures/s/same.dds"),
        skin_set("textures/s/b", ""),
        rec("textures/s/./same.dds")
    );
    let m = project_toml(d.path(), &["textures/s/a.png", "textures/s/b.png"], &toml);
    assert!(!path_collisions(&m).is_empty());
    let toml = toml.replace("textures/s/./same.dds", "textures/s//same.dds");
    let d = tempfile::tempdir().unwrap();
    let m = project_toml(d.path(), &["textures/s/a.png", "textures/s/b.png"], &toml);
    assert!(!path_collisions(&m).is_empty());
}

#[test]
fn a_vanilla_collision_is_reported_and_stable() {
    let d = tempfile::tempdir().unwrap();
    let rec = "[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\nedid = \"E\"\nslot1 = \"textures/s/same.dds\"\n";
    let toml =
        format!("[[sets]]\nid = \"textures/s/a\"\n{rec}[[sets]]\nid = \"textures/s/b\"\n{rec}");
    let mut m = project_toml(d.path(), &["textures/s/a.png", "textures/s/b.png"], &toml);
    m.set_target(engine::config::Target::Vanilla);
    idle(&mut m);
    assert!(!path_collisions(&m).is_empty());
    assert!(export_blocks(&m)
        .iter()
        .any(|r| r.text.contains("same.dds")));
    let before = engine_inputs(&m);
    m.replan();
    idle(&mut m);
    assert_eq!(engine_inputs(&m), before, "planning is stable");
    for k in ["textures/s/a.png", "textures/s/b.png"] {
        assert!(
            m.item(k).is_some_and(|i| i.job.is_some()),
            "{k} keeps its job"
        );
    }
    assert_eq!(
        before
            .1
            .values()
            .filter(|p| p.ends_with("same.dds"))
            .count(),
        1
    );
}

/// An `output_name` takes its folder from the file's default output, not from where a removed mapping put it.
#[test]
fn unmapping_restores_the_named_folder() {
    let d = tempfile::tempdir().unwrap();
    let id = "textures/a/x";
    let rec = "[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\nedid = \"E\"\nslot1 = \"textures/b/body.dds\"\n";
    let toml = skin_set(id, "output_name = \"steel\"\n") + rec;
    let mut m = project_toml(d.path(), &["textures/a/x.png"], &toml);
    assert!(out(&m, "textures/a/x.png").ends_with("/textures/b/body.dds"));
    m.unmap_record(id).unwrap();
    idle(&mut m);
    assert!(out(&m, "textures/a/x.png").ends_with("/textures/a/steel.dds"));
    // Through undo, too.
    m.undo();
    idle(&mut m);
    assert!(out(&m, "textures/a/x.png").ends_with("/textures/b/body.dds"));
    m.unmap_record(id).unwrap();
    idle(&mut m);
    assert!(out(&m, "textures/a/x.png").ends_with("/textures/a/steel.dds"));
    m.map_record(id, record(&[(1, "textures/b/body.dds")]))
        .unwrap();
    idle(&mut m);
    m.undo();
    idle(&mut m);
    assert!(out(&m, "textures/a/x.png").ends_with("/textures/a/steel.dds"));
}

/// A packed output takes its named folder from its first source, not from where a removed mapping put it.
#[test]
fn unmapping_a_packed_output_restores_its_named_folder() {
    let d = tempfile::tempdir().unwrap();
    let id = "textures/a/q";
    let rec = "[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\nedid = \"E\"\nslot6 = \"textures/b/z_rfaos.dds\"\n";
    let toml = skin_set(id, "output_name = \"steel\"\n") + rec;
    let mut m = project_toml(
        d.path(),
        &["textures/a/q.png", "textures/a/q_roughness.png"],
        &toml,
    );
    let packed = |m: &AppModel| {
        let i = m
            .items
            .iter()
            .find(|i| i.kind == sdc_gui::model::items::ItemKind::Packed)
            .expect("a packed output");
        i.job
            .as_ref()
            .unwrap()
            .output
            .to_string_lossy()
            .replace('\\', "/")
    };
    assert!(
        packed(&m).ends_with("/textures/b/z_rfaos.dds"),
        "{}",
        packed(&m)
    );
    m.unmap_record(id).unwrap();
    idle(&mut m);
    assert!(
        packed(&m).ends_with("/textures/a/steel_rfaos.dds"),
        "{}",
        packed(&m)
    );
    m.undo();
    idle(&mut m);
    assert!(
        packed(&m).ends_with("/textures/b/z_rfaos.dds"),
        "{}",
        packed(&m)
    );
    m.unmap_record(id).unwrap();
    idle(&mut m);
    m.map_record(id, record(&[(6, "textures/b/z_rfaos.dds")]))
        .unwrap();
    idle(&mut m);
    m.undo();
    idle(&mut m);
    assert!(
        packed(&m).ends_with("/textures/a/steel_rfaos.dds"),
        "{}",
        packed(&m)
    );
}

/// An input renamed into another folder moves the named output with it, even when a mapping held it elsewhere.
#[test]
fn unmapping_after_an_input_rename_uses_the_new_folder() {
    use sdc_gui::model::rename::{RenameDialog, RenameMode};
    let d = tempfile::tempdir().unwrap();
    let toml = skin_set("textures/a/x", "output_name = \"steel\"\n");
    let mut m = project_toml(d.path(), &["textures/a/x.png"], &toml);
    let mut dlg = RenameDialog {
        mode: RenameMode::Inputs,
        keys: vec!["textures/a/x.png".into()],
        ..RenameDialog::default()
    };
    dlg.typed
        .insert("textures/a/x.png".into(), "textures/c/x.png".into());
    m.dialog = Some(sdc_gui::model::Dialog::Rename(dlg));
    assert!(m.apply_rename());
    idle(&mut m);
    assert_eq!(
        m.read_as_of("textures/a/x.png").as_deref(),
        Some("textures/c/x.png")
    );
    let id = set_views(&m)
        .into_iter()
        .find(|v| v.members.iter().any(|k| k == "textures/a/x.png"))
        .unwrap()
        .id;
    assert!(out(&m, "textures/a/x.png").ends_with("/textures/c/steel.dds"));
    m.map_record(&id, record(&[(1, "textures/b/body.dds")]))
        .unwrap();
    idle(&mut m);
    assert!(out(&m, "textures/a/x.png").ends_with("/textures/b/body.dds"));
    m.unmap_record(&id).unwrap();
    idle(&mut m);
    assert!(
        out(&m, "textures/a/x.png").ends_with("/textures/c/steel.dds"),
        "{}",
        out(&m, "textures/a/x.png")
    );
}

/// The engine refuses an alias onto another file's name (IN-ALIAS-INVALID); the file keeps its identity, so does its
/// named output.
#[test]
fn a_refused_alias_leaves_a_named_output_in_its_folder() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(
        d.path().join("sdc.toml"),
        "[inputs.\"textures/a/x.png\"]\nas = \"textures/c/x.png\"\n",
    )
    .unwrap();
    let toml = skin_set("textures/a/x", "output_name = \"steel\"\n");
    let m = project_toml(d.path(), &["textures/a/x.png", "textures/c/x.png"], &toml);
    let o = out(&m, "textures/a/x.png");
    assert!(o.ends_with("/textures/a/steel.dds"), "{o}");
}

/// A created set's id does not follow an input alias; its named output still does.
#[test]
fn unmapping_a_created_set_after_a_rename_uses_the_new_folder() {
    use sdc_gui::model::rename::{RenameDialog, RenameMode};
    let d = tempfile::tempdir().unwrap();
    let mut m = project_toml(d.path(), &["textures/a/x.png"], "");
    let id = m.drop_new_set("textures/a/x.png").unwrap();
    idle(&mut m);
    support::seed_output_name(&mut m, &id, "steel");
    m.map_record(&id, record(&[(1, "textures/b/body.dds")]))
        .unwrap();
    idle(&mut m);
    assert!(out(&m, "textures/a/x.png").ends_with("/textures/b/body.dds"));
    let mut dlg = RenameDialog {
        mode: RenameMode::Inputs,
        keys: vec!["textures/a/x.png".into()],
        ..RenameDialog::default()
    };
    dlg.typed
        .insert("textures/a/x.png".into(), "textures/c/x.png".into());
    m.dialog = Some(sdc_gui::model::Dialog::Rename(dlg));
    assert!(m.apply_rename());
    idle(&mut m);
    assert!(out(&m, "textures/a/x.png").ends_with("/textures/b/body.dds"));
    m.unmap_record(&id).unwrap();
    idle(&mut m);
    let o = out(&m, "textures/a/x.png");
    assert!(o.ends_with("/textures/c/steel.dds"), "{o}");
}
/// A project opened with a mapping and an output name, then unmapped.
#[test]
fn a_reopened_mapped_and_named_set_unmaps_to_its_named_path() {
    let d = tempfile::tempdir().unwrap();
    let id = "textures/a/x";
    let rec = "[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\nedid = \"E\"\nslot1 = \"textures/b/body.dds\"\n";
    let toml = skin_set(id, "output_name = \"steel\"\n") + rec;
    drop(project_toml(d.path(), &["textures/a/x.png"], &toml));
    let mut m = project_toml(d.path(), &["textures/a/x.png"], &toml);
    assert!(out(&m, "textures/a/x.png").ends_with("/textures/b/body.dds"));
    m.unmap_record(id).unwrap();
    idle(&mut m);
    assert!(out(&m, "textures/a/x.png").ends_with("/textures/a/steel.dds"));
}

/// The derivation reproduces the engine's own default output for files and packed outputs it is not moved from.
#[test]
fn the_default_output_matches_the_plan_when_nothing_moves_it() {
    let d = tempfile::tempdir().unwrap();
    let m = mapped_free(d.path());
    let defaults = sdc_gui::model::sets::DefaultOutputs::new(&m).unwrap();
    let mut n = 0;
    for it in m
        .items
        .iter()
        .filter(|i| i.job.is_some() && !i.job_key.is_empty())
    {
        assert_eq!(
            defaults.key(it, &[]).as_deref(),
            Some(it.job_key.as_str()),
            "{}",
            it.key
        );
        n += 1;
    }
    assert!(n >= 4, "{n} items compared");
}

fn mapped_free(dir: &Path) -> AppModel {
    let mut files = M_FILES.to_vec();
    files.extend(["textures/s/q.png", "textures/s/q_roughness.png"]);
    let toml = skin_set(M, "") + &skin_set("textures/s/q", "");
    project_toml(dir, &files, &toml)
}
/// A set of raw packing maps with no diffuse builds `_rmaos`; slot 6 of its record moves it.
#[test]
fn a_packed_rmaos_follows_slot_six() {
    let d = tempfile::tempdir().unwrap();
    let toml = "[[sets]]\nid = \"textures/s/q\"\n[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\nedid = \"Q\"\n\
        slot6 = \"textures/s/z_rmaos.dds\"\n";
    let m = project_toml(
        d.path(),
        &["textures/s/q_roughness.png", "textures/s/q_ao.png"],
        toml,
    );
    let packed = m
        .items
        .iter()
        .find(|i| i.kind == sdc_gui::model::items::ItemKind::Packed)
        .expect("a packed output");
    let o = packed
        .job
        .as_ref()
        .unwrap()
        .output
        .to_string_lossy()
        .replace('\\', "/");
    assert!(o.ends_with("/textures/s/z_rmaos.dds"), "{o}");
    assert!(!view(&m, "textures/s/q").pbr);
}
#[test]
fn a_pbr_set_ignores_its_mapping() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    let before = engine_inputs(&m).1;
    let out_before = out(&m, "landscape/rock01.png");
    let map = record(&[(1, "textures/landscape/zzz.dds")]);
    m.edit_docs("map", None, true, |_, s| {
        s.set_txst("landscape/rock01", Some(&map))
    });
    idle(&mut m);
    assert!(entry(&m, "landscape/rock01").txst.is_some());
    assert_eq!(engine_inputs(&m).1, before);
    assert_eq!(out(&m, "landscape/rock01.png"), out_before);
}

#[test]
fn a_bad_record_path_is_never_written() {
    let d = tempfile::tempdir().unwrap();
    let toml = skin_set(M, "") + "[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\nedid = \"E\"\nslot2 = \"meshes/x.nif\"\n";
    let m = project_toml(d.path(), M_FILES, &toml);
    assert!(out(&m, "textures/s/e/x_n.png").ends_with("/textures/s/e/x_n.dds"));
}

/// Pin: the mapping is read from the project file, not from a scan.
#[test]
fn a_mapping_survives_an_empty_scan() {
    let d = tempfile::tempdir().unwrap();
    let m = mapped(d.path(), "");
    assert!(out(&m, "textures/s/e/x.png").ends_with("femalebody.dds"));
}

#[test]
fn undoing_a_mapping_restores_the_names() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project(d.path(), M_FILES);
    assert!(out(&m, "textures/s/e/x.png").ends_with("/textures/s/e/x.dds"));
    m.map_record(M, record(&[(1, "textures/s/e/femalebody.dds")]))
        .unwrap();
    idle(&mut m);
    assert!(out(&m, "textures/s/e/x.png").ends_with("femalebody.dds"));
    m.undo();
    idle(&mut m);
    assert!(out(&m, "textures/s/e/x.png").ends_with("/textures/s/e/x.dds"));
    assert!(entry_opt(&m, M).is_none_or(|e| e.txst.is_none()));
    m.redo();
    idle(&mut m);
    m.unmap_record(M).unwrap();
    idle(&mut m);
    assert!(out(&m, "textures/s/e/x.png").ends_with("/textures/s/e/x.dds"));
}

fn entry_opt(m: &AppModel, id: &str) -> Option<sdc_gui::sets_doc::SetEntry> {
    m.sets_doc
        .as_ref()?
        .entries()
        .iter()
        .find(|e| engine::sets::same_id(&e.id, id))
        .cloned()
}

#[test]
fn a_renamed_set_keeps_its_mapping() {
    let d = tempfile::tempdir().unwrap();
    let mut m = mapped(d.path(), "");
    m.rename_set(M, "textures/s/e/renamed").unwrap();
    idle(&mut m);
    let e = entry(&m, "textures/s/e/renamed");
    assert_eq!(e.txst.unwrap().edid, "MyBody");
}

#[test]
fn a_mapping_round_trips_the_file() {
    let d = tempfile::tempdir().unwrap();
    let mut s = sdc_gui::sets_doc::SetsDoc::open(d.path());
    let map = record(&[(1, "textures/a/b.dds"), (6, "textures/a/b_rmaos.dds")]);
    s.set_txst("a/x", Some(&map));
    s.save(false).unwrap();
    let text = std::fs::read_to_string(d.path().join("sdc-project.toml")).unwrap();
    let mut s = sdc_gui::sets_doc::SetsDoc::open(d.path());
    assert_eq!(s.entries()[0].txst.as_ref(), Some(&map));
    s.set_txst("a/x", Some(&map));
    s.save(false).unwrap();
    assert_eq!(
        std::fs::read_to_string(d.path().join("sdc-project.toml")).unwrap(),
        text
    );
}

#[test]
fn no_fill_round_trips() {
    let d = tempfile::tempdir().unwrap();
    let mut s = sdc_gui::sets_doc::SetsDoc::open(d.path());
    s.set_no_fill("a/x", 2, true);
    s.save(false).unwrap();
    let mut s = sdc_gui::sets_doc::SetsDoc::open(d.path());
    assert_eq!(
        s.entries()[0].no_fill.iter().copied().collect::<Vec<_>>(),
        [2]
    );
    s.set_no_fill("a/x", 2, false);
    s.save(false).unwrap();
    let text = std::fs::read_to_string(d.path().join("sdc-project.toml")).unwrap();
    assert!(!text.contains("no_fill"), "{text}");
}
/// `TXST_SHOTS_DIR=<dir> cargo test -p sdc-gui --test it txst_map::render_ -- --ignored`: the card and the editor of the
/// shared set at 1100, 1280 and 1600 px wide.
#[test]
#[ignore = "needs a GPU and TXST_SHOTS_DIR"]
fn render_shared_set_shots() {
    let out = std::path::PathBuf::from(std::env::var_os("TXST_SHOTS_DIR").expect("TXST_SHOTS_DIR"));
    std::fs::create_dir_all(&out).unwrap();
    for w in [1100.0f32, 1280.0, 1600.0] {
        let d = tempfile::tempdir().unwrap();
        let mut m = shared(d.path());
        let key = view(&m, X).key;
        m.select_set(&key);
        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(egui::vec2(w, 700.0))
            .renderer(egui_kittest::wgpu::WgpuTestRenderer::new())
            .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
        for _ in 0..8 {
            h.run_steps(1);
            std::thread::sleep(Duration::from_millis(40));
        }
        h.render()
            .unwrap()
            .save(out.join(format!("shared-{w}.png")))
            .unwrap();
    }
}

// ---- Task 5: record slots fill from the project (Note HG) ----

use sdc_gui::model::bulk::MenuAction;
use sdc_gui::model::sets::{
    slot_shown, BorrowOccupant, BorrowOutcome, SlotCommand, SlotFill, SlotShown,
};

const RECORD_DEST: &str = "textures/v/a";
const LENDER: &str = "textures/v/b";
const LENT_NORMAL: &str = "textures/v/b_normal.png";
const RECORD_NORMAL: &str = "textures/black.dds";

/// Note JW1: an external record fill keeps its chip and path, and supplies no draggable item.
#[test]
fn an_external_record_chip_stays_named_at_rest() {
    use sdc_gui::ui::sets_column::{DragBorrow, DragItem};
    let d = tempfile::tempdir().unwrap();
    let m = record_only_normal(d.path());
    assert!(!view(&m, RECORD_DEST).empty.contains(&SlotKind::Normal));
    let mut h = harness(m, 1100.0);
    h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    h.run();
    let card = h
        .get_by_label_contains("Set textures/v/a, position ")
        .rect();
    let chips: Vec<_> = h
        .query_all_by_label("N, record textures/black.dds")
        .filter(|n| card.contains_rect(n.rect()))
        .map(|n| n.rect())
        .collect();
    assert_eq!(
        chips.len(),
        1,
        "one named external Normal on the destination"
    );
    assert!(!h
        .query_all_by_label("N, empty")
        .any(|n| card.contains_rect(n.rect())));
    let at = chips[0].center();
    h.hover_at(at);
    h.run();
    h.run();
    // the record's path first, then what the slot is
    h.get_by_label(&format!("{RECORD_NORMAL}\nPBR normal"));
    h.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(at + egui::vec2(20.0, 0.0)));
    h.run_steps(2);
    assert!(!egui::DragAndDrop::has_payload_of_type::<DragItem>(&h.ctx));
    assert!(!egui::DragAndDrop::has_payload_of_type::<DragBorrow>(
        &h.ctx
    ));
}

fn record_only_normal(dir: &Path) -> AppModel {
    use engine::config::{GreenConvention, Subtype};
    use sdc_gui::model::Answer;
    let toml = format!(
        "[[sets]]\nid = \"{RECORD_DEST}\"\nshader = \"pbr_landscape\"\n{}",
        txst(&[(2, RECORD_NORMAL)])
    );
    let mut m = project_toml(
        dir,
        &["textures/v/a.png", "textures/v/b.png", LENT_NORMAL],
        &toml,
    );
    m.decide(LENT_NORMAL, Answer::Subtype(Subtype::PbrNormal));
    m.decide(LENT_NORMAL, Answer::Green(GreenConvention::Directx));
    idle(&mut m);
    assert_eq!(
        slot_shown(&view(&m, LENDER), SlotKind::Normal),
        SlotShown::Own { item: LENT_NORMAL }
    );
    let dest = view(&m, RECORD_DEST);
    assert!(!dest.slots.contains_key(&SlotKind::Normal));
    assert_eq!(
        slot_shown(&dest, SlotKind::Normal),
        SlotShown::Record {
            path: RECORD_NORMAL
        }
    );
    m
}

#[test]
fn a_record_fuzz_chip_cannot_lend_coat_from_the_same_numbered_slot() {
    use engine::config::Subtype;
    use sdc_gui::model::Answer;
    const FUZZ: &str = "textures/v/b_f.png";
    const COAT: &str = "textures/v/b_cnr.png";
    const DEST: &str = "textures/v/drop";
    let d = tempfile::tempdir().unwrap();
    let mut m = project_toml(d.path(), &[FUZZ, COAT, "textures/v/a.png"], "");
    m.decide(FUZZ, Answer::Subtype(Subtype::PbrFuzz));
    m.decide(COAT, Answer::Subtype(Subtype::CoatNormal));
    idle(&mut m);
    let path = m.item(FUZZ).unwrap().job_key.clone();
    m.edit_docs("Read the fuzz by path", None, true, |_, s| {
        s.set_txst(RECORD_DEST, Some(&record(&[(7, &path)])));
        s.create_set(DEST);
    });
    idle(&mut m);
    let owner = view(&m, LENDER);
    assert_eq!(
        slot_shown(&owner, SlotKind::Coat),
        SlotShown::Own { item: COAT }
    );
    assert_eq!(
        slot_shown(&owner, SlotKind::Fuzz),
        SlotShown::Own { item: FUZZ }
    );
    let card = view(&m, RECORD_DEST);
    let chip = slot_shown(&card, SlotKind::Fuzz);
    assert_eq!(
        chip,
        SlotShown::Borrowed {
            item: FUZZ,
            from: LENDER
        }
    );
    let SlotShown::Borrowed { item, from } = chip else {
        unreachable!()
    };
    let before = (m.sets_doc.as_ref().unwrap().text(), m.history.undo.len());
    assert_eq!(
        m.drop_borrow(item, from, DEST),
        Ok(BorrowOutcome::Refused(
            "The shared source changed. Drag the chip again.".into()
        ))
    );
    assert_eq!(
        (m.sets_doc.as_ref().unwrap().text(), m.history.undo.len()),
        before
    );
    assert_eq!(m.drop_borrow(COAT, LENDER, DEST), Ok(BorrowOutcome::Joined));
    idle(&mut m);
    assert_eq!(
        entry(&m, DEST).borrow.get(&7).map(String::as_str),
        Some(LENDER)
    );
    assert_eq!(
        slot_shown(&view(&m, DEST), SlotKind::Coat),
        SlotShown::Borrowed {
            item: COAT,
            from: LENDER
        }
    );
}

/// Note PA7: a record's texture fills the editor's row, so its title has no slot number; the empty row beside it does.
#[test]
fn a_record_only_row_shows_no_slot_number() {
    let d = tempfile::tempdir().unwrap();
    let mut m = record_only_normal(d.path());
    let v = view(&m, RECORD_DEST);
    assert_eq!(
        slot_shown(&v, SlotKind::Normal),
        SlotShown::Record {
            path: RECORD_NORMAL
        }
    );
    m.select_set(&v.key);
    let h = harness(m, 1400.0);
    h.get_by_label("Normal thumbnail");
    support::slot_rect(&h, "Normal");
    assert!(h.query_by_label("Normal (slot 2) thumbnail").is_none());
    h.get_by_label("Height (slot 4) thumbnail");
}

#[test]
fn a_borrow_asks_before_replacing_a_record_only_normal() {
    let d = tempfile::tempdir().unwrap();
    let mut m = record_only_normal(d.path());
    let docs = |m: &AppModel| {
        (
            m.project.as_ref().unwrap().text(),
            m.sets_doc.as_ref().unwrap().text(),
            m.history.undo.len(),
        )
    };
    let existing = BorrowOccupant::Record {
        path: RECORD_NORMAL.into(),
    };
    let ask = |m: &mut AppModel| {
        assert_eq!(
            m.drop_borrow(LENT_NORMAL, LENDER, RECORD_DEST),
            Ok(BorrowOutcome::AskReplace {
                kind: SlotKind::Normal,
                existing: existing.clone()
            })
        )
    };
    let before = docs(&m);
    let mapping = entry(&m, RECORD_DEST).txst;
    ask(&mut m);
    assert_eq!(docs(&m), before);
    assert_eq!(
        slot_shown(&view(&m, RECORD_DEST), SlotKind::Normal),
        SlotShown::Record {
            path: RECORD_NORMAL
        }
    );
    m.replace_borrow(
        LENT_NORMAL,
        LENDER,
        RECORD_DEST,
        SlotKind::Normal,
        &existing,
    )
    .unwrap();
    idle(&mut m);
    assert_eq!(
        slot_shown(&view(&m, RECORD_DEST), SlotKind::Normal),
        SlotShown::Borrowed {
            item: LENT_NORMAL,
            from: LENDER
        }
    );
    let dest = entry(&m, RECORD_DEST);
    assert_eq!(dest.txst, mapping);
    assert_eq!(dest.borrow.get(&2).map(String::as_str), Some(LENDER));
    assert_eq!(m.history.undo.len(), before.2 + 1);
    m.undo();
    idle(&mut m);
    assert_eq!(docs(&m), before);
    assert_eq!(
        slot_shown(&view(&m, RECORD_DEST), SlotKind::Normal),
        SlotShown::Record {
            path: RECORD_NORMAL
        }
    );

    m.set_target(engine::config::Target::Cs);
    m.set_shader(RECORD_DEST, Some(engine::shader::Shader::Pbr.into()));
    m.set_field("textures/v/a.png", "subtype", serde_json::json!("diffuse"));
    m.set_cs_statics(RECORD_DEST, sdc_gui::model::cs_pbr::Statics::Always);
    idle(&mut m);
    assert!(sdc_gui::model::pbr_export::written_json_entries(&m)
        .iter()
        .any(|(v, _)| v.id == RECORD_DEST));
    assert_eq!(
        slot_shown(&view(&m, RECORD_DEST), SlotKind::Normal),
        SlotShown::Record {
            path: RECORD_NORMAL
        }
    );
    ask(&mut m);
    let path = r"textures\other\record_n.dds";
    m.set_slot_command(RECORD_DEST, 2, SlotCommand::Path(path.into()))
        .unwrap();
    idle(&mut m);
    assert!(
        matches!(slot_shown(&view(&m, RECORD_DEST), SlotKind::Normal), SlotShown::Linked(l) if l.path == path)
    );
    let after = docs(&m);
    let why = format!("{RECORD_DEST}'s Normal is linked to {path}: Unlink it first.");
    assert_eq!(
        m.replace_borrow(
            LENT_NORMAL,
            LENDER,
            RECORD_DEST,
            SlotKind::Normal,
            &existing
        ),
        Err(why.clone())
    );
    assert_eq!(m.status_line, why);
    assert_eq!(docs(&m), after);
}

const R_FILES: &[&str] = &[
    "textures/s/x_normal.png",
    "textures/s/x_sk.png",
    "textures/s/x_wet.png",
    "textures/s/e/x.png",
    "textures/s/e/x_rfaos.png",
];
const OTHER: &str = "textures/s/o";
const BODY_N: &str = "textures/s/body_n.dds";

fn txst(slots: &[(u8, &str)]) -> String {
    let mut s = "[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\nedid = \"E\"\n".to_string();
    for (n, p) in slots {
        let _ = writeln!(s, "slot{n} = \"{p}\"");
    }
    s
}

/// Fixture R: the shared-map set `H` (`X`) and the skin set `C` (`M`), both mapped to the same body record, `C` with
/// slot 8 as well. `h` and `c` are extra lines for each set's table.
fn r_toml(h: &str, c: &str) -> String {
    let h_rec = txst(&[
        (1, "textures/s/e/femalebody.dds"),
        (2, BODY_N),
        (3, "textures/s/body_sk.dds"),
    ]);
    let c_rec = txst(&[
        (1, "textures/s/e/femalebody.dds"),
        (2, BODY_N),
        (3, "textures/s/body_sk.dds"),
        (8, "textures/s/e/body_s.dds"),
    ]);
    format!(
        "[[sets]]\nid = \"{X}\"\n{h}{h_rec}[[sets]]\nid = \"{M}\"\nshader = \"advanced_skin\"\n{c}{c_rec}"
    )
}

fn r_with(dir: &Path, files: &[&str], h: &str, c: &str) -> AppModel {
    project_toml(dir, files, &r_toml(h, c))
}

pub fn r(dir: &Path) -> AppModel {
    r_with(dir, R_FILES, "", "")
}

fn borrowed_from(v: &SetView, k: SlotKind) -> Option<String> {
    match v.slots.get(&k) {
        Some(SlotFill::Borrowed { from, .. }) => Some(from.clone()),
        _ => None,
    }
}

#[test]
fn a_record_slot_another_set_writes_is_borrowed() {
    let d = tempfile::tempdir().unwrap();
    let m = r(d.path());
    let c = view(&m, M);
    assert_eq!(borrowed_from(&c, SlotKind::Normal).as_deref(), Some(X));
    assert_eq!(borrowed_from(&c, SlotKind::SkinSk).as_deref(), Some(X));
    assert!(c.filled.contains_key(&2) && c.filled.contains_key(&3));
}

/// Note JW3 (A5-1, HG7): a record fill is a `SlotFill::Borrowed` chip, drawn by the same `chip_row` arm as a borrow
/// line, so it takes the neutral outline too, never amber.
#[test]
fn a_record_fill_chip_is_outlined_neutral() {
    let d = tempfile::tempdir().unwrap();
    let mut files = R_FILES.to_vec();
    files.push("textures/s/x_detail_n.png");
    let m = r_with(d.path(), &files, "", "");
    let c = view(&m, M);
    assert_eq!(
        borrowed_from(&c, SlotKind::Normal).as_deref(),
        Some(X),
        "premise: a record fill"
    );
    assert_eq!(
        borrowed_from(&c, SlotKind::SkinSk).as_deref(),
        Some(X),
        "premise: a record fill"
    );
    assert_eq!(borrowed_from(&c, SlotKind::SkinDetail).as_deref(), Some(X));
    let mut h = harness(m, 1100.0);
    h.run();
    h.run();
    let card = h
        .get_by_label_contains(&format!("Set {M}, position "))
        .rect();
    let strong = h.ctx.global_style().visuals.strong_text_color();
    let shapes = shapes(&h);
    for label in ["N", "SK", "DETAIL_N"] {
        let chips: Vec<_> = h
            .query_all_by_role_and_label(egui::accesskit::Role::Button, label)
            .map(|n| n.rect())
            .filter(|r| card.contains_rect(*r))
            .collect();
        assert_eq!(chips.len(), 1, "the recipient's {label} chip");
        let chip = chips[0];
        let outline = |colour| {
            shapes.iter().any(|s| {
                matches!(s, egui::Shape::Rect(r)
            if r.rect == chip && r.stroke.width == 2.0 && r.stroke.color == colour)
            })
        };
        assert!(outline(strong) && !outline(sdc_gui::ui::status::AMBER));
        let mark =
            egui::Rect::from_min_size(chip.min + egui::vec2(11.0, 2.0), egui::Vec2::splat(10.0));
        assert!(shapes.iter().any(|s| matches!(s, egui::Shape::Rect(r)
            if r.rect == mark && r.fill == h.ctx.global_style().visuals.panel_fill)));
        assert_eq!(
            shapes
                .iter()
                .filter(|s| matches!(s, egui::Shape::Circle(c)
            if c.stroke.width == 1.5 && c.stroke.color == strong && mark.contains(c.center)))
                .count(),
            2
        );
    }
}

#[test]
fn a_fill_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = r(d.path());
    let before = std::fs::read(d.path().join("sdc-project.toml")).unwrap();
    assert!(!view(&m, M).filled.is_empty());
    m.save().unwrap();
    assert_eq!(
        std::fs::read(d.path().join("sdc-project.toml")).unwrap(),
        before
    );
    assert_eq!(before, r_toml("", "").as_bytes());
}

#[test]
fn one_normal_is_written() {
    let d = tempfile::tempdir().unwrap();
    let m = r(d.path());
    let paths = engine_inputs(&m).1;
    let n = paths
        .values()
        .filter(|p| p.to_string_lossy().replace('\\', "/") == BODY_N)
        .count();
    assert_eq!(n, 1, "{paths:?}");
    // C's rfaos bakes from the borrowed normal, so the engine is told about the borrow.
    assert_eq!(
        sdc_gui::model::sets::borrowed_normal(&m)
            .get(M)
            .map(String::as_str),
        Some(X)
    );
    let mut outs = m.items.iter().filter_map(|i| i.job.as_ref()).filter(|j| {
        j.output
            .to_string_lossy()
            .replace('\\', "/")
            .ends_with("/textures/s/body_n.dds")
    });
    assert!(outs.next().is_some() && outs.next().is_none());
}

/// Ruling 3b-F13: a stored `slot2` of any value (`""` or a hand-edited `false`) on the mapped skin set C, which owns
/// an unshared `_rfaos` and no normal, keeps the record from filling slot 2, as on main a0e2610c: the engine is told of
/// no borrowed normal, so C's `_rfaos` bakes as main bakes it. With no slot key the record's normal is borrowed.
#[test]
fn a_stored_slot_key_keeps_the_record_normal_out_of_the_engine_inputs() {
    use serde_json::json;
    let borrowed = |m: &AppModel| sdc_gui::model::sets::borrowed_normal(m).get(M).cloned();
    let d = tempfile::tempdir().unwrap();
    let m = r(d.path());
    assert_eq!(
        borrowed(&m).as_deref(),
        Some(X),
        "no slot key: the record's normal"
    );
    for value in [json!(""), json!(false)] {
        let d = tempfile::tempdir().unwrap();
        let mut m = r(d.path());
        m.set_json_value(M, "slot2", Some(value.clone()));
        idle(&mut m);
        assert_eq!(borrowed(&m), None, "slot2 = {value}");
        assert_eq!(
            m.request().unwrap().borrowed_normal.get(M),
            None,
            "slot2 = {value}: the request the engine gets"
        );
    }
}

/// Ruling 3b-F25: an edit that changes the engine's borrowed normal and plans nothing leaves the plan on screen out of
/// date with no plan running (the slot rule itself plans again then, Note RG4, so the key is written past it).
/// A From another set row then says the plan must run again, not "Planning", and the click refuses with the same.
#[test]
fn with_the_plan_out_of_date_and_none_running_a_member_pick_says_it_must_plan_again() {
    use sdc_gui::model::bulk::MenuAction;
    use serde_json::json;
    const AGAIN: &str = "The plan must run again first: pick a file once a new plan has finished";
    let d = tempfile::tempdir().unwrap();
    let mut m = r(d.path());
    m.edit_docs("By hand", None, false, |_, s| {
        s.set_value(M, "slot2", Some(json!("")))
    });
    idle(&mut m);
    assert!(!m.full_plan_pending(), "premise: no plan is running");
    assert!(!m.inputs_settled(), "premise: the plan is out of date");
    let rows: Vec<_> = set_views(&m)
        .iter()
        .flat_map(|v| {
            SlotKind::ALL
                .iter()
                .filter(|k| k.game_slot().is_some())
                .flat_map(|k| m.slot_menu(&v.id, *k))
                .collect::<Vec<_>>()
        })
        .filter(|e| matches!(e.action, MenuAction::SlotLink { .. }))
        .collect();
    assert!(!rows.is_empty(), "premise: a member is offered");
    for e in &rows {
        assert_eq!(e.disabled.as_deref(), Some(AGAIN), "{e:?}");
    }
    assert_eq!(m.run_menu(rows[0].action.clone()), Some(AGAIN.to_string()));
}

#[test]
fn a_record_slot_nothing_writes_is_supplied() {
    let d = tempfile::tempdir().unwrap();
    let m = r(d.path());
    let c = view(&m, M);
    assert_eq!(
        c.record_supplied.get(&8).map(String::as_str),
        Some("textures/s/e/body_s.dds")
    );
    assert!(!c.filled.contains_key(&8));
    assert!(c.slots.keys().all(|k| k.slot_number() != Some(8)));
}

/// A vanilla set with no `_n` and a record naming a slot-2 path: the missing-map warning goes with no scan.
#[test]
fn a_supplied_slot_clears_its_missing_map() {
    let d = tempfile::tempdir().unwrap();
    let plain = project_toml(
        d.path(),
        &["textures/v/a.png"],
        "[[sets]]\nid = \"textures/v/a\"\nshader = \"pbr_landscape\"\n",
    );
    let warned = |m: &AppModel| {
        view(m, "textures/v/a")
            .set_warnings
            .iter()
            .any(|w| w.code == engine::codes::Code::ShaderMissingMap && w.data["map"] == "_n")
    };
    assert!(
        warned(&plain),
        "{:?}",
        view(&plain, "textures/v/a").set_warnings
    );
    let d2 = tempfile::tempdir().unwrap();
    let toml = format!(
        "[[sets]]\nid = \"textures/v/a\"\nshader = \"pbr_landscape\"\n{}",
        txst(&[(2, "textures/black.dds")])
    );
    let m = project_toml(d2.path(), &["textures/v/a.png"], &toml);
    let v = view(&m, "textures/v/a");
    assert!(v.record_supplied.contains_key(&2));
    assert!(!warned(&m), "{:?}", v.set_warnings);
}

#[test]
fn colour_is_never_borrowed() {
    let d = tempfile::tempdir().unwrap();
    let m = r(d.path());
    let h = view(&m, X);
    assert!(!h.slots.contains_key(&SlotKind::Diffuse));
    assert!(!h.filled.contains_key(&1) && !h.record_supplied.contains_key(&1));
    assert!(h.shared);
}

#[test]
fn a_shared_map_set_of_a_skin_set_is_skin() {
    let d = tempfile::tempdir().unwrap();
    let m = r(d.path());
    let h = view(&m, X);
    assert!(h.shared, "{:?}", h.slots);
    let job = |k: &str| {
        m.item(k)
            .and_then(|i| i.job.as_ref())
            .map(|j| j.profile.subtype)
    };
    assert_eq!(
        job("textures/s/x_normal.png"),
        Some(engine::config::Subtype::PbrNormal)
    );
    assert!(h.slots.contains_key(&SlotKind::SkinWet));
    // R7 is a request to the engine, not a line in the project file.
    assert_eq!(
        sdc_gui::model::sets::set_shaders(&m).get(X),
        Some(&engine::shader::Shader::AdvancedSkin.into())
    );
}

#[test]
fn a_chosen_shader_on_it_wins() {
    let d = tempfile::tempdir().unwrap();
    let m = r_with(d.path(), R_FILES, "shader = \"skin\"\n", "");
    assert!(!view(&m, X).shared);
    assert_eq!(
        sdc_gui::model::sets::set_shaders(&m).get(X),
        Some(&engine::shader::Shader::Skin.into())
    );
}

#[test]
fn keep_alpha_uses_the_planned_shader_of_a_shared_skin_host() {
    use engine::shader::{Shader, ShaderOrigin};
    use sdc_gui::model::bottom::At;
    let d = tempfile::tempdir().unwrap();
    let normal = "textures/s/x_normal.png";
    for path in R_FILES.iter().copied().chain(["textures/armor/steel.png"]) {
        colour(d.path(), path);
    }
    ImageBuffer::from_fn(64, 64, |x, y| {
        image::Rgba([128u8, 128, 255, (x * 3 + y) as u8])
    })
    .save(d.path().join(normal))
    .unwrap();
    let sets = format!(
        "{}[[sets]]\nid = \"textures/armor/steel\"\nborrow = {{ slot2 = \"{X}\" }}\n",
        r_toml("", "")
    );
    std::fs::write(d.path().join("sdc-project.toml"), sets).unwrap();
    let m = support::opened_as_the_app(d.path().into(), d.path().join("export"));
    let pick = view(&m, X).shader.unwrap();
    assert_eq!(
        (pick.shader, pick.provenance),
        (Shader::AdvancedSkin.into(), ShaderOrigin::Set)
    );
    assert!(problems(&m)
        .iter()
        .any(|r| r.at == At::Texture(normal.into())
            && r.is_note()
            && r.shown().contains("shared with a regular set")));
}

#[test]
fn wet_comes_with_the_normal() {
    let d = tempfile::tempdir().unwrap();
    let m = r(d.path());
    let c = view(&m, M);
    assert_eq!(borrowed_from(&c, SlotKind::SkinWet).as_deref(), Some(X));
    assert!(c.filled.contains_key(&9));
    let rows = skin_json_plan(&m).0;
    let row = rows.iter().find(|r| r.0 == M).expect("a plan row");
    assert_eq!(row.3.wet.as_deref(), Some("textures/s/x_wet.dds"));
}

#[test]
fn its_own_wet_wins() {
    let d = tempfile::tempdir().unwrap();
    let mut files = R_FILES.to_vec();
    files.push("textures/s/e/x_wet.png");
    let m = r_with(d.path(), &files, "", "");
    let c = view(&m, M);
    assert!(matches!(
        c.slots.get(&SlotKind::SkinWet),
        Some(SlotFill::Own { .. })
    ));
    assert!(!c.filled.contains_key(&9));
}

#[test]
fn an_explicit_borrow_of_wet_wins() {
    let d = tempfile::tempdir().unwrap();
    let mut files = R_FILES.to_vec();
    files.extend([
        "textures/s/o.png",
        "textures/s/o_rfaos.png",
        "textures/s/o_wet.png",
    ]);
    let toml = r_toml("", &format!("borrow = {{ slot9 = \"{OTHER}\" }}\n"))
        + &format!("[[sets]]\nid = \"{OTHER}\"\nshader = \"advanced_skin\"\n");
    let m = project_toml(d.path(), &files, &toml);
    let c = view(&m, M);
    assert_eq!(borrowed_from(&c, SlotKind::SkinWet).as_deref(), Some(OTHER));
    assert!(!c.filled.contains_key(&9));
}

#[test]
fn a_host_with_no_wet_fills_nothing() {
    let d = tempfile::tempdir().unwrap();
    let m = r_with(
        d.path(),
        &[
            "textures/s/x_normal.png",
            "textures/s/x_sk.png",
            "textures/s/e/x.png",
            "textures/s/e/x_rfaos.png",
        ],
        "",
        "",
    );
    let c = view(&m, M);
    assert!(!c.slots.contains_key(&SlotKind::SkinWet) && !c.filled.contains_key(&9));
    assert!(c.missing.is_empty());
}

#[test]
fn an_explicit_borrow_wins() {
    let d = tempfile::tempdir().unwrap();
    let mut files = R_FILES.to_vec();
    files.extend(["textures/s/o.png", "textures/s/o_n.png"]);
    let m = r_with(
        d.path(),
        &files,
        "",
        &format!("borrow = {{ slot2 = \"{OTHER}\" }}\n"),
    );
    let c = view(&m, M);
    assert_eq!(borrowed_from(&c, SlotKind::Normal).as_deref(), Some(OTHER));
    assert!(!c.filled.contains_key(&2));
}

#[test]
fn a_pinned_empty_slot_stays_empty() {
    let d = tempfile::tempdir().unwrap();
    let m = r_with(d.path(), R_FILES, "", "lock = [\"slot2\"]\n");
    let c = view(&m, M);
    assert!(!c.slots.contains_key(&SlotKind::Normal) && !c.filled.contains_key(&2));
    assert!(c.filled.contains_key(&3), "the other slot still fills");
}

#[test]
fn its_own_file_wins() {
    let d = tempfile::tempdir().unwrap();
    let mut files = R_FILES.to_vec();
    files.push("textures/s/e/x_n.png");
    let m = r_with(d.path(), &files, "", "");
    let c = view(&m, M);
    assert!(matches!(
        c.slots.get(&SlotKind::Normal),
        Some(SlotFill::Own { .. })
    ));
    assert!(!c.filled.contains_key(&2));
    // H also writes body_n: the existing duplicate row.
    assert!(
        path_collisions(&m)
            .iter()
            .any(|c| format!("{c:?}").contains("body_n.dds")),
        "{:?}",
        path_collisions(&m)
    );
}

#[test]
fn clear_turns_a_fill_off() {
    let d = tempfile::tempdir().unwrap();
    let mut m = r(d.path());
    m.set_slot_command(M, 2, sdc_gui::model::sets::SlotCommand::Clear)
        .unwrap();
    idle(&mut m);
    assert!(entry(&m, M).no_fill.contains(&2));
    assert!(!entry(&m, M).settings.contains_key("slot2"));
    let c = view(&m, M);
    assert!(!c.slots.contains_key(&SlotKind::Normal) && !c.filled.contains_key(&2));
    assert_eq!(c.fill_off.get(&2).map(String::as_str), Some(X));
    m.save().unwrap();
    let text = std::fs::read_to_string(d.path().join("sdc-project.toml")).unwrap();
    assert!(
        text.contains("no_fill") && !text.contains("slot2 = \"\""),
        "{text}"
    );
}

#[test]
fn clear_on_a_wet_fill_turns_it_off() {
    let d = tempfile::tempdir().unwrap();
    let mut m = r(d.path());
    assert!(view(&m, M).filled.contains_key(&9));
    m.clear_slot_borrow(M, 9).unwrap();
    idle(&mut m);
    assert!(entry(&m, M).no_fill.contains(&9));
    let c = view(&m, M);
    assert!(!c.slots.contains_key(&SlotKind::SkinWet));
    assert_eq!(c.fill_off.get(&9).map(String::as_str), Some(X));
}

#[test]
fn a_turned_off_fill_stays_off_after_reopen() {
    let d = tempfile::tempdir().unwrap();
    let mut m = r(d.path());
    m.set_slot_command(M, 2, sdc_gui::model::sets::SlotCommand::Clear)
        .unwrap();
    idle(&mut m);
    m.save().unwrap();
    let mut m2 = AppModel::new(
        GuiSettings {
            export_folder: Some(d.path().join("export")),
            ..GuiSettings::default()
        },
        None,
        session(),
    );
    m2.accept = engine::policy::AcceptSuggestions::None;
    m2.open_folder(d.path().to_path_buf());
    idle(&mut m2);
    assert!(view(&m2, M).fill_off.contains_key(&2));
    assert!(!view(&m2, M).slots.contains_key(&SlotKind::Normal));
}

#[test]
fn restore_turns_it_back_on() {
    let d = tempfile::tempdir().unwrap();
    let mut m = r(d.path());
    assert!(m.restore_fill(M, 2).is_err(), "nothing is off yet");
    m.set_slot_command(M, 2, sdc_gui::model::sets::SlotCommand::Clear)
        .unwrap();
    idle(&mut m);
    m.restore_fill(M, 2).unwrap();
    idle(&mut m);
    assert!(entry(&m, M).no_fill.is_empty());
    assert!(view(&m, M).filled.contains_key(&2));
    m.save().unwrap();
    let text = std::fs::read_to_string(d.path().join("sdc-project.toml")).unwrap();
    assert!(!text.contains("no_fill"), "{text}");
}

#[test]
fn the_menu_offers_restore() {
    let d = tempfile::tempdir().unwrap();
    let mut m = r(d.path());
    let restore = |m: &AppModel| -> Vec<String> {
        m.slot_menu(M, SlotKind::Normal)
            .into_iter()
            .filter(|e| matches!(e.action, MenuAction::RestoreFill { .. }))
            .map(|e| e.label)
            .collect()
    };
    assert!(restore(&m).is_empty());
    // The only command on a wet slot.
    m.clear_slot_borrow(M, 9).unwrap();
    idle(&mut m);
    let wet = m.slot_menu(M, SlotKind::SkinWet);
    assert!(wet
        .iter()
        .any(|e| matches!(e.action, MenuAction::RestoreFill { n: 9, .. })));
    m.restore_fill(M, 9).unwrap();
    idle(&mut m);
    m.set_slot_command(M, 2, sdc_gui::model::sets::SlotCommand::Clear)
        .unwrap();
    idle(&mut m);
    assert_eq!(restore(&m), [format!("From {X}")]);
    assert!(m
        .run_menu(MenuAction::RestoreFill {
            set: M.into(),
            n: 2
        })
        .is_none());
    idle(&mut m);
    assert!(restore(&m).is_empty());
}

#[test]
fn a_deleted_host_map_goes_quietly() {
    let d = tempfile::tempdir().unwrap();
    let mut m = r(d.path());
    assert!(view(&m, M).filled.contains_key(&9));
    std::fs::remove_file(d.path().join("textures/s/x_wet.png")).unwrap();
    m.replan();
    idle(&mut m);
    let c = view(&m, M);
    assert!(!c.filled.contains_key(&9) && !c.slots.contains_key(&SlotKind::SkinWet));
    assert!(c.missing.is_empty(), "{:?}", c.missing);
    assert!(
        problems(&m)
            .iter()
            .all(|p| p.level != sdc_gui::model::bottom::Level::Blocks),
        "{:?}",
        problems(&m)
    );
}

#[test]
fn a_case_difference_still_matches() {
    let d = tempfile::tempdir().unwrap();
    let toml = r_toml("", "").replace(
        "slot2 = \"textures/s/body_n.dds\"\nslot3 = \"textures/s/body_sk.dds\"\n[[sets]]",
        "slot2 = \"textures/s/Body_N.dds\"\nslot3 = \"textures/s/body_sk.dds\"\n[[sets]]",
    );
    assert_ne!(toml, r_toml("", ""), "the H record was edited");
    let m = project_toml(d.path(), R_FILES, &toml);
    assert!(
        view(&m, M).filled.contains_key(&2),
        "{:?}",
        view(&m, M).record_supplied
    );
}

#[test]
fn a_mapped_skin_project_settles() {
    let d = tempfile::tempdir().unwrap();
    let mut m = r(d.path());
    // The plan on screen was made from the inputs the model sends now, within the re-plan bound.
    assert!(m.inputs_settled());
    let marks = m.plan_marks();
    let inputs = engine_inputs(&m);
    m.replan();
    idle(&mut m);
    assert!(m.inputs_settled());
    assert_eq!(
        m.plan_marks().0,
        marks.0,
        "no inputs changed on a fresh plan"
    );
    assert_eq!(engine_inputs(&m), inputs);
}

fn missing_n(v: &SetView) -> bool {
    v.set_warnings
        .iter()
        .any(|w| w.code == engine::codes::Code::ShaderMissingMap && w.data["map"] == "_n/_msn")
}

/// R2 and R9: a borrowed fill removes C's missing-`_n` warning, Clear brings it back, and restoring removes it again.
#[test]
fn a_fill_clears_the_missing_map_warning_and_clear_brings_it_back() {
    let d = tempfile::tempdir().unwrap();
    let mut m = r(d.path());
    assert!(view(&m, M).filled.contains_key(&2));
    assert!(!missing_n(&view(&m, M)), "{:?}", view(&m, M).set_warnings);
    m.set_slot_command(M, 2, sdc_gui::model::sets::SlotCommand::Clear)
        .unwrap();
    idle(&mut m);
    assert!(missing_n(&view(&m, M)), "{:?}", view(&m, M).set_warnings);
    m.restore_fill(M, 2).unwrap();
    idle(&mut m);
    assert!(!missing_n(&view(&m, M)), "{:?}", view(&m, M).set_warnings);
}

// ---- Final review: a created or renamed host (HG2), and the small fixes (HG9) ----

// Sorts before `M`, so it comes first in the writer index for the path its `_wet` writes before R7.
const H: &str = "textures/s/a";
const BODY_S: &str = "textures/s/e/body_s.dds";

/// A hand-made host `H` holding `add` and the skin set `M`, both mapped to one record that names slot 8.
fn created_host(dir: &Path, files: &[&str], add: &[&str]) -> AppModel {
    let rec = txst(&[
        (1, "textures/s/e/femalebody.dds"),
        (2, BODY_N),
        (3, "textures/s/body_sk.dds"),
        (8, BODY_S),
    ]);
    let add = add
        .iter()
        .map(|f| format!("\"{f}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let toml = format!(
        "[[sets]]\nid = \"{H}\"\ncreated = true\nadd = [{add}]\n{rec}\
         [[sets]]\nid = \"{M}\"\nshader = \"advanced_skin\"\n{rec}"
    );
    project_toml(dir, files, &toml)
}

fn sub_of(m: &AppModel, key: &str) -> Option<engine::config::Subtype> {
    m.item(key)
        .and_then(|i| i.job.as_ref())
        .map(|j| j.profile.subtype)
}

fn writers(m: &AppModel, path: &str) -> usize {
    m.items
        .iter()
        .filter_map(|i| i.job.as_ref())
        .filter(|j| {
            j.output
                .to_string_lossy()
                .replace('\\', "/")
                .ends_with(&format!("/{path}"))
        })
        .count()
}

#[test]
fn a_created_host_mapped_beside_a_skin_set() {
    use engine::config::Subtype;
    let d = tempfile::tempdir().unwrap();
    let m = created_host(
        d.path(),
        &[
            "textures/s/x_normal.png",
            "textures/s/x_sk.png",
            "textures/s/e/x.png",
            "textures/s/e/x_rfaos.png",
        ],
        &["textures/s/x_normal.png", "textures/s/x_sk.png"],
    );
    let h = view(&m, H);
    assert!(h.shared, "{:?}", h.slots);
    assert_eq!(
        sdc_gui::model::sets::set_shaders(&m).get(H),
        Some(&engine::shader::Shader::AdvancedSkin.into()),
        "R7 gives the shader"
    );
    assert_eq!(
        sub_of(&m, "textures/s/x_normal.png"),
        Some(Subtype::PbrNormal)
    );
    assert_eq!(sub_of(&m, "textures/s/x_sk.png"), Some(Subtype::SkinSk));
    assert_eq!(writers(&m, BODY_N), 1, "one _n");
    assert!(out(&m, "textures/s/x_sk.png").ends_with("/textures/s/body_sk.dds"));
    assert_eq!(
        writers(&m, BODY_S),
        0,
        "the host's _sk is not the record's _s"
    );
    assert_eq!(
        sdc_gui::model::sets::borrowed_normal(&m)
            .get(M)
            .map(String::as_str),
        Some(H),
        "the skin set's bake reads the host's normal"
    );
    assert!(!missing_n(&view(&m, M)));
}

/// The owner's layout: the hand-made host holds its `_wet` too. Before R7 the plan reads that `_wet` as the set's colour
/// map and writes it at the record's slot 1, which must not stop R7.
#[test]
fn a_created_host_with_a_hand_added_wet_is_shared() {
    use engine::config::Subtype;
    let d = tempfile::tempdir().unwrap();
    let m = created_host(
        d.path(),
        &[
            "textures/s/x_normal.png",
            "textures/s/x_sk.png",
            "textures/s/x_wet.png",
            "textures/s/e/x.png",
            "textures/s/e/x_rfaos.png",
        ],
        &[
            "textures/s/x_normal.png",
            "textures/s/x_sk.png",
            "textures/s/x_wet.png",
        ],
    );
    let h = view(&m, H);
    assert!(h.shared, "{:?}", h.slots);
    assert_eq!(sub_of(&m, "textures/s/x_wet.png"), Some(Subtype::SkinWet));
    assert!(out(&m, "textures/s/x_wet.png").ends_with("/textures/s/x_wet.dds"));
    assert_eq!(writers(&m, "textures/s/e/femalebody.dds"), 1);
    assert_eq!(
        borrowed_from(&view(&m, M), SlotKind::SkinWet).as_deref(),
        Some(H),
        "R8"
    );
}

/// R7 reads the members' names: `a_wet` sorts first and takes the plan's Diffuse slot, but `z` is a real colour map.
#[test]
fn a_hand_added_wet_cannot_hide_a_colour_map() {
    let d = tempfile::tempdir().unwrap();
    let m = created_host(
        d.path(),
        &[
            "textures/s/a_wet.png",
            "textures/s/z.png",
            "textures/s/e/x.png",
            "textures/s/e/x_rfaos.png",
        ],
        &["textures/s/a_wet.png", "textures/s/z.png"],
    );
    assert_eq!(view(&m, H).members.len(), 2);
    assert!(view(&m, M).skin);
    assert_eq!(sdc_gui::model::sets::set_shaders(&m).get(H), None);
    assert!(!view(&m, H).shared);
}

/// Names don't change between plans, so R7 settles even where the plan's Diffuse slot would move: `z_n` is typed
/// `diffuse` by hand, and `a_wet` holds that slot only until the set is skin.
#[test]
fn r7_settles_when_a_map_is_typed_as_diffuse() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(
        d.path().join("sdc.toml"),
        "[files.\"textures/s/z_n.png\"]\nsubtype = \"diffuse\"\n",
    )
    .unwrap();
    let mut m = created_host(
        d.path(),
        &[
            "textures/s/a_wet.png",
            "textures/s/z_n.png",
            "textures/s/e/x.png",
            "textures/s/e/x_rfaos.png",
        ],
        &["textures/s/a_wet.png", "textures/s/z_n.png"],
    );
    assert_eq!(
        sub_of(&m, "textures/s/z_n.png"),
        Some(engine::config::Subtype::Diffuse),
        "the [files] entry is read"
    );
    assert!(m.inputs_settled());
    let marks = m.plan_marks();
    let inputs = engine_inputs(&m);
    m.replan();
    idle(&mut m);
    assert!(m.inputs_settled());
    assert_eq!(
        m.plan_marks().0,
        marks.0,
        "no inputs changed on a fresh plan"
    );
    assert_eq!(engine_inputs(&m), inputs);
}

#[test]
fn a_renamed_host_stays_shared() {
    use engine::config::Subtype;
    let d = tempfile::tempdir().unwrap();
    let mut m = r(d.path());
    assert!(view(&m, X).shared);
    let y = "textures/s/y";
    m.rename_set(X, y).unwrap();
    idle(&mut m);
    let v = view(&m, y);
    assert!(v.shared, "{:?}", v.slots);
    assert_eq!(
        sub_of(&m, "textures/s/x_normal.png"),
        Some(Subtype::PbrNormal)
    );
    assert_eq!(sub_of(&m, "textures/s/x_wet.png"), Some(Subtype::SkinWet));
    assert!(
        matches!(v.slots.get(&SlotKind::SkinWet), Some(SlotFill::Own { .. })),
        "{:?}",
        v.slots
    );
    assert_eq!(entry(&m, y).txst.unwrap().edid, "E", "the mapping is kept");
    let c = view(&m, M);
    assert_eq!(borrowed_from(&c, SlotKind::Normal).as_deref(), Some(y));
    assert_eq!(borrowed_from(&c, SlotKind::SkinWet).as_deref(), Some(y));
    assert_eq!(writers(&m, BODY_N), 1);
}

/// A fill turned off whose host has since stopped writing the path can still be turned back on.
#[test]
fn a_stale_no_fill_can_be_undone() {
    let d = tempfile::tempdir().unwrap();
    let mut m = r(d.path());
    m.set_slot_command(M, 2, sdc_gui::model::sets::SlotCommand::Clear)
        .unwrap();
    idle(&mut m);
    std::fs::remove_file(d.path().join("textures/s/x_normal.png")).unwrap();
    m.replan();
    idle(&mut m);
    assert!(entry(&m, M).no_fill.contains(&2));
    assert!(missing_n(&view(&m, M)), "{:?}", view(&m, M).set_warnings);
    let labels: Vec<String> = m
        .slot_menu(M, SlotKind::Normal)
        .into_iter()
        .filter(|e| matches!(e.action, MenuAction::RestoreFill { .. }))
        .map(|e| e.label)
        .collect();
    assert_eq!(labels, ["Use the record's slot"]);
    assert!(m
        .run_menu(MenuAction::RestoreFill {
            set: M.into(),
            n: 2
        })
        .is_none());
    idle(&mut m);
    assert!(entry(&m, M).no_fill.is_empty());
    assert_eq!(
        view(&m, M).record_supplied.get(&2).map(String::as_str),
        Some(BODY_N)
    );
    assert!(!missing_n(&view(&m, M)), "{:?}", view(&m, M).set_warnings);
}

#[test]
fn slot_keys_outside_the_game_slots_are_dropped() {
    let d = tempfile::tempdir().unwrap();
    let toml = skin_set(M, "")
        + &txst(&[
            (0, "textures/s/zero.dds"),
            (1, "textures/s/e/femalebody.dds"),
            (8, BODY_S),
            (9, "textures/s/nine.dds"),
            (10, "textures/s/ten.dds"),
        ]);
    let m = project_toml(d.path(), &["textures/s/e/x.png"], &toml);
    let slots = entry(&m, M).txst.unwrap().slots;
    assert_eq!(slots.keys().copied().collect::<Vec<u8>>(), [1, 8]);
    let v = view(&m, M);
    assert_eq!(
        v.record_supplied.keys().copied().collect::<Vec<u8>>(),
        [8],
        "only slot 8 is supplied"
    );
}

#[test]
fn the_card_says_a_pbr_sets_mapping_is_ignored() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    let id = "landscape/rock01";
    m.map_record(id, record(&[(1, "textures/b/body.dds")]))
        .unwrap();
    idle(&mut m);
    assert!(view(&m, id).pbr);
    let mut h = harness(m, 1280.0);
    h.run();
    let line = "Record: MyBody (000800, Skyrim.esm) (ignored: PGPatcher PBR set)";
    h.get_by_label(line).hover();
    h.run();
    h.get_by_label("slot1: textures/b/body.dds");
}

/// Unmapping takes a table that then holds nothing but its id with it; a table holding anything else stays.
#[test]
fn unmapping_leaves_no_bare_table() {
    let d = tempfile::tempdir().unwrap();
    let toml = format!(
        "[[sets]]\nid = \"{M}\"\nno_fill = [\"slot2\"]\n{}",
        txst(&[(2, BODY_N)])
    );
    let mut m = project_toml(d.path(), &["textures/s/e/x.png"], &toml);
    m.unmap_record(M).unwrap();
    idle(&mut m);
    assert!(entry_opt(&m, M).is_none(), "{:?}", entry_opt(&m, M));
    m.undo();
    idle(&mut m);
    assert!(entry(&m, M).txst.is_some() && entry(&m, M).no_fill.contains(&2));

    let mut s = sdc_gui::sets_doc::SetsDoc::open(d.path());
    s.set_txst("a/x", Some(&record(&[(1, "textures/a/b.dds")])));
    s.set_txst("a/x", None);
    assert!(s.entries().iter().all(|e| e.id != "a/x"));
    s.set_txst("a/y", Some(&record(&[(1, "textures/a/b.dds")])));
    s.set_shader("a/y", Some(engine::shader::Shader::Hair.into()));
    s.set_txst("a/y", None);
    assert!(s
        .entries()
        .iter()
        .any(|e| e.id == "a/y" && e.txst.is_none()));
}

/// FormIDs compare as numbers, however they are written; text that isn't one matches only itself.
#[test]
fn a_formid_compares_as_hex() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project_toml(d.path(), M_FILES, &skin_set(M, ""));
    scan(
        &mut m,
        vec![arch(), trec("Odd", "Arch_Resources.esp", "zzz", &[])],
    );
    let edid_of = |m: &AppModel, formid: &str| {
        let map = TxstMap {
            formid: formid.into(),
            ..arch().to_map()
        };
        m.record_of(&map).map(|r| r.edid.clone())
    };
    for f in ["0x814", "0x0814", "0X814"] {
        assert_eq!(edid_of(&m, f).as_deref(), Some(ARCH), "{f}");
    }
    assert_eq!(edid_of(&m, "0x815"), None);
    assert_eq!(edid_of(&m, "zzz").as_deref(), Some("Odd"));
    assert_eq!(edid_of(&m, "zz"), None);
    // The same record under another spelling keeps a turned-off fill, as "Use new paths" does.
    m.map_record(M, arch().to_map()).unwrap();
    idle(&mut m);
    m.edit_docs("t", None, true, |_, s| s.set_no_fill(M, 2, true));
    idle(&mut m);
    let map = TxstMap {
        formid: "0x0814".into(),
        ..arch().to_map()
    };
    m.map_record(M, map).unwrap();
    idle(&mut m);
    assert!(entry(&m, M).no_fill.contains(&2));
}

/// The index compares game paths: a host in another mod folder still writes the consumer's record path.
#[test]
fn a_host_in_another_mod_folder_is_borrowed() {
    let d = tempfile::tempdir().unwrap();
    let h = "mod_a/textures/s/x";
    let c = "mod_b/textures/s/e/x";
    let toml = format!(
        "[[sets]]\nid = \"{h}\"\n{}[[sets]]\nid = \"{c}\"\nshader = \"advanced_skin\"\n{}",
        txst(&[(1, "textures/s/e/femalebody.dds"), (2, BODY_N)]),
        txst(&[(1, "textures/s/e/femalebody.dds"), (2, BODY_N)]),
    );
    let m = project_toml(
        d.path(),
        &[
            "mod_a/textures/s/x_normal.png",
            "mod_b/textures/s/e/x.png",
            "mod_b/textures/s/e/x_rfaos.png",
        ],
        &toml,
    );
    let v = view(&m, c);
    assert_eq!(borrowed_from(&v, SlotKind::Normal).as_deref(), Some(h));
    assert!(v.record_supplied.is_empty(), "{:?}", v.record_supplied);
    assert!(!missing_n(&v));
}

/// An unmapped host is indexed by its last plan's output path, folded: a mixed-case name still matches.
#[test]
fn an_unmapped_writer_matches_by_its_folded_output_path() {
    let d = tempfile::tempdir().unwrap();
    let host = "textures/s/Body";
    let toml = format!(
        "[[sets]]\nid = \"{host}\"\n[[sets]]\nid = \"{M}\"\nshader = \"advanced_skin\"\n{}",
        txst(&[(1, "textures/s/e/femalebody.dds"), (2, BODY_N)]),
    );
    let m = project_toml(
        d.path(),
        &[
            "textures/s/Body_n.png",
            "textures/s/e/x.png",
            "textures/s/e/x_rfaos.png",
        ],
        &toml,
    );
    let written = out(&m, "textures/s/Body_n.png");
    assert!(written.ends_with("/textures/s/Body_n.dds"), "{written}");
    let v = view(&m, M);
    // Set ids fold case; the file's own spelling is what the index folds.
    assert!(borrowed_from(&v, SlotKind::Normal).is_some_and(|f| f.eq_ignore_ascii_case(host)));
}

/// A PGPatcher PBR set on CS ignores its mapping, so it writes where its plan puts the file, and a record naming
/// that path fills from it.
#[test]
fn a_pbr_set_on_cs_is_a_writer_by_its_output_path() {
    use engine::config::{GreenConvention, Subtype};
    use sdc_gui::model::Answer;
    let pbr = |m: &mut AppModel| {
        m.decide("textures/v/a.png", Answer::Subtype(Subtype::PbrAlbedo));
        m.decide(
            "textures/v/a_normal.png",
            Answer::Subtype(Subtype::PbrNormal),
        );
        m.decide(
            "textures/v/a_normal.png",
            Answer::Green(GreenConvention::Directx),
        );
        idle(m);
    };
    let host = |extra: &str| format!("[[sets]]\nid = \"textures/v/a\"\n{extra}");
    let d = tempfile::tempdir().unwrap();
    let mut probe = project_toml(
        d.path(),
        &["textures/v/a.png", "textures/v/a_normal.png"],
        &host(""),
    );
    pbr(&mut probe);
    assert!(view(&probe, "textures/v/a").pbr, "a PBR set");
    let path = probe
        .item("textures/v/a_normal.png")
        .unwrap()
        .job_key
        .replace('\\', "/");
    assert!(path.ends_with(".dds"), "{path}");
    // The record on the PBR set names somewhere else; the consumer names where the file really goes.
    let d2 = tempfile::tempdir().unwrap();
    let toml =
        host(&txst(&[(2, "textures/elsewhere/zzz_n.dds")])) + &skin_set(M, &txst(&[(2, &path)]));
    let mut m = project_toml(
        d2.path(),
        &[
            "textures/v/a.png",
            "textures/v/a_normal.png",
            "textures/s/e/x.png",
            "textures/s/e/x_rfaos.png",
        ],
        &toml,
    );
    pbr(&mut m);
    assert!(view(&m, "textures/v/a").pbr);
    let v = view(&m, M);
    assert_eq!(
        borrowed_from(&v, SlotKind::Normal).as_deref(),
        Some("textures/v/a"),
        "{:?} {path}",
        v.record_supplied
    );
}
#[test]
fn restore_is_refused_on_a_pinned_slot_and_a_read_only_file() {
    let d = tempfile::tempdir().unwrap();
    let mut m = r(d.path());
    m.set_slot_command(M, 2, sdc_gui::model::sets::SlotCommand::Clear)
        .unwrap();
    idle(&mut m);
    m.set_slot_lock(M, 2, true).unwrap();
    idle(&mut m);
    assert_eq!(
        m.restore_fill(M, 2),
        Err(sdc_gui::model::sets::SLOT_LOCKED.into())
    );
    assert!(entry(&m, M).no_fill.contains(&2), "nothing was written");

    let d = tempfile::tempdir().unwrap();
    let mut m = project_toml(d.path(), R_FILES, "this is = = not toml\n");
    assert!(m.sets_doc.as_ref().unwrap().read_only());
    let e = m.restore_fill(M, 2).unwrap_err();
    assert!(e.contains("read-only"), "{e}");
}

// ---- Task 6: the picker, the card and record changes (Note HG) ----

use eframe::egui::accesskit::Role;
use sdc_gui::model::bottom::{At, Fix, Level};
use sdc_gui::model::known_paths::{KnownPaths, TxstRecord};
use sdc_gui::model::txst_map::{pick_hits, TargetPick};

const ARCH: &str = "Arch_skinbody_elf";

fn trec(edid: &str, plugin: &str, formid: &str, slots: &[(u8, &str)]) -> TxstRecord {
    TxstRecord {
        plugin: plugin.into(),
        winner: plugin.into(),
        formid: formid.into(),
        edid: edid.into(),
        slots: slots.iter().map(|(n, p)| (*n, p.to_string())).collect(),
    }
}

fn arch() -> TxstRecord {
    trec(
        ARCH,
        "Arch_Resources.esp",
        "0x814",
        &[
            (1, "textures/s/e/femalebody.dds"),
            (2, "textures/s/body_n.dds"),
        ],
    )
}

fn scan(m: &mut AppModel, records: Vec<TxstRecord>) {
    m.set_known(KnownPaths {
        records,
        ..KnownPaths::default()
    });
}

/// `M` unmapped, with a scan holding `arch()` and a decoy.
fn unmapped(dir: &Path) -> AppModel {
    let mut m = project_toml(dir, M_FILES, &skin_set(M, ""));
    scan(&mut m, vec![arch(), trec("Other", "O.esp", "0x1", &[])]);
    m
}

/// `M` mapped to `arch()` as the file stores it.
fn stored(dir: &Path, slot2: &str) -> AppModel {
    let toml = skin_set(M, "")
        + &format!(
            "[sets.txst]\nplugin = \"Arch_Resources.esp\"\nformid = \"0x814\"\nedid = \"{ARCH}\"\n\
             slot1 = \"textures/s/e/femalebody.dds\"\nslot2 = \"{slot2}\"\n"
        );
    project_toml(dir, M_FILES, &toml)
}

fn rows(m: &AppModel) -> Vec<sdc_gui::model::bottom::Problem> {
    problems(m)
        .iter()
        .filter(|p| p.text.starts_with("Record "))
        .cloned()
        .collect()
}

#[test]
fn the_filter_matches_every_word() {
    use sdc_gui::model::target_mod::{FileBase, MeshPath};
    let list = [
        TargetPick::Record(arch()),
        TargetPick::Record(trec(
            "Arch_skinbody_human",
            "Arch_Resources.esp",
            "0x900",
            &[],
        )),
        TargetPick::Record(trec(
            "Other",
            "Elf.esp",
            "0x1",
            &[(1, "textures/o/Skin\\x.dds")],
        )),
        TargetPick::Mesh(MeshPath {
            base: "textures/boots/iron".into(),
            slots: Default::default(),
            meshes: 1,
        }),
        TargetPick::Files(FileBase {
            base: "textures/boots/steel".into(),
            slots: Default::default(),
            more: vec![],
        }),
    ];
    let hit = |q: &str| -> Vec<&str> {
        pick_hits(&list, q)
            .into_iter()
            .map(|i| match &list[i] {
                TargetPick::Record(r) => r.edid.as_str(),
                TargetPick::Mesh(m) => m.base.as_str(),
                TargetPick::Files(f) => f.base.as_str(),
            })
            .collect()
    };
    assert_eq!(hit("BOOTS iron"), ["textures/boots/iron"]);
    assert_eq!(hit("steel boots"), ["textures/boots/steel"]);
    assert_eq!(hit("skinbody elf"), [ARCH]);
    assert_eq!(hit("SKINBODY   ELF"), [ARCH]);
    assert_eq!(hit("elf.esp"), ["Other"], "plugin");
    assert_eq!(hit("0x814"), [ARCH], "formid");
    assert_eq!(hit("o/skin"), ["Other"], "colour path, either slash");
    assert_eq!(hit("o\\skin"), ["Other"]);
    assert_eq!(hit("").len(), 5);
    assert!(hit("skinbody zzz").is_empty());
}

#[test]
fn the_preview_lists_each_file() {
    let d = tempfile::tempdir().unwrap();
    let m = unmapped(d.path());
    let prev = m.record_preview(M, &arch());
    let of = |name: &str| prev.iter().find(|(n, _)| n == name).map(|(_, p)| p.clone());
    assert_eq!(
        of("x.png"),
        Some(Some("textures/s/e/femalebody.dds".to_string()))
    );
    assert_eq!(
        of("x_n.png"),
        Some(Some("textures/s/body_n.dds".to_string()))
    );
    assert_eq!(of("x_rfaos.png"), Some(None), "the record has no slot 6");
    assert_eq!(of("x_wet.png"), Some(None), "a wet map has no record slot");
}

#[test]
fn a_changed_record_raises_a_row() {
    let d = tempfile::tempdir().unwrap();
    let mut m = stored(d.path(), "textures/s/body_n.dds");
    scan(&mut m, vec![arch()]);
    assert!(rows(&m).is_empty(), "same paths: no row");
    let mut now = arch();
    now.slots.insert(2, "textures/s/new_n.dds".into());
    scan(&mut m, vec![now]);
    let r = rows(&m);
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0].level, Level::Warning);
    assert_eq!(r[0].text, format!("Record {ARCH} changed"));
    assert_eq!(r[0].fix, Some(Fix::UseRecordPaths(M.into())));
    assert!(matches!(&r[0].at, At::Set { id, .. } if id == M));
}

#[test]
fn use_new_paths_updates_the_copy() {
    let d = tempfile::tempdir().unwrap();
    let mut m = stored(d.path(), "textures/s/body_n.dds");
    let mut now = arch();
    now.slots.insert(1, "textures/s/e/new_body.dds".into());
    now.edid = "Renamed".into();
    scan(&mut m, vec![now.clone()]);
    assert_eq!(rows(&m).len(), 1);
    m.use_record_paths(M).unwrap();
    idle(&mut m);
    let e = entry(&m, M).txst.unwrap();
    assert_eq!(e.slots, now.slots);
    assert_eq!(e.edid, "Renamed");
    assert!(rows(&m).is_empty(), "{:?}", rows(&m));
    // What reaches disk follows the new copy.
    assert!(out(&m, "textures/s/e/x.png").ends_with("/textures/s/e/new_body.dds"));
}

#[test]
fn a_new_override_finds_the_same_record() {
    let d = tempfile::tempdir().unwrap();
    let mut m = stored(d.path(), "textures/s/body_n.dds");
    let map = entry(&m, M).txst.unwrap();
    let mut won = arch();
    won.winner = "Patch.esp".into();
    scan(&mut m, vec![won]);
    assert_eq!(
        m.record_of(&map).map(|r| r.winner.as_str()),
        Some("Patch.esp")
    );
    let mut later = arch();
    later.winner = "Newer.esp".into();
    later.plugin = "ARCH_resources.ESP".into();
    scan(&mut m, vec![later]);
    assert_eq!(
        m.record_of(&map).map(|r| r.winner.as_str()),
        Some("Newer.esp")
    );
    let mut other = arch();
    other.formid = "0x815".into();
    scan(&mut m, vec![other]);
    assert!(
        m.record_of(&map).is_none(),
        "another FormID is another record"
    );
}

#[test]
fn a_missing_record_raises_an_info_row() {
    let d = tempfile::tempdir().unwrap();
    let mut m = stored(d.path(), "textures/s/body_n.dds");
    scan(&mut m, vec![trec("Other", "O.esp", "0x1", &[])]);
    let r = rows(&m);
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0].level, Level::Info);
    assert_eq!(
        r[0].text,
        format!("Record {ARCH} isn't in the latest scan; its stored paths stay")
    );
    assert_eq!(r[0].fix, None);
    // The mapping and the paths it wrote stay.
    assert!(entry(&m, M).txst.is_some());
    assert!(out(&m, "textures/s/e/x.png").ends_with("/textures/s/e/femalebody.dds"));
}

#[test]
fn an_empty_scan_says_nothing() {
    let d = tempfile::tempdir().unwrap();
    let m = stored(d.path(), "textures/s/body_n.dds");
    assert!(m.known.records.is_empty());
    assert!(rows(&m).is_empty());
}

// ---- Task 6: the screens (kittest, 1280 wide) ----

fn pill_of<'a>(h: &'a Harness<'static, AppModel>, id: &'a str) -> egui_kittest::Node<'a> {
    h.query_all_by_label(id).next().expect("the set pill")
}

fn menu_of(m: AppModel) -> Harness<'static, AppModel> {
    let mut h = harness(m, 1280.0);
    h.run();
    pill_of(&h, M).click_secondary();
    h.run();
    h
}

#[test]
fn the_menu_offers_mapping() {
    let d = tempfile::tempdir().unwrap();
    let h = menu_of(unmapped(d.path()));
    h.get_by_label("Map to target…");
    assert!(h.query_by_label("Change mapping…").is_none());
    assert!(h.query_by_label("Remove mapping").is_none());
    let d = tempfile::tempdir().unwrap();
    let mut m = stored(d.path(), "textures/s/body_n.dds");
    scan(&mut m, vec![arch()]);
    let h = menu_of(m);
    h.get_by_label("Change mapping…");
    h.get_by_label("Remove mapping");
    assert!(h.query_by_label("Map to target…").is_none());
}

#[test]
fn the_menu_removes_a_mapping() {
    let d = tempfile::tempdir().unwrap();
    let mut m = stored(d.path(), "textures/s/body_n.dds");
    scan(&mut m, vec![arch()]);
    let mut h = menu_of(m);
    h.get_by_label("Remove mapping").click();
    h.run();
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    assert!(entry(h.state(), M).txst.is_none());
}

#[test]
fn it_is_greyed_with_no_scan() {
    let d = tempfile::tempdir().unwrap();
    let m = project_toml(d.path(), M_FILES, &skin_set(M, ""));
    let mut h = menu_of(m);
    let item = h.get_by_label("Map to target…");
    assert!(item.accesskit_node().is_disabled());
    item.hover();
    h.run();
    h.get_by_label("Scan your mods first");
}

#[test]
fn it_is_greyed_on_a_pbr_set_without_a_target_mod() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened(d.path());
    scan(&mut m, vec![arch()]);
    assert!(view(&m, "landscape/rock01").pbr);
    let mut h = harness(m, 1280.0);
    h.run();
    pill_of(&h, "landscape/rock01").click_secondary();
    h.run();
    // Every row is a record row and records are ignored: nothing could be mapped. With a target mod the item stays
    // on for its mesh and file rows (tests/target_mod.rs `record_rows_are_disabled_on_an_albedo_pbr_set`).
    let item = h.get_by_label("Map to target…");
    assert!(item.accesskit_node().is_disabled());
    item.hover();
    h.run();
    h.get_by_label("PGPatcher PBR sets name their outputs in the JSON; use Rename outputs");
}

fn open_picker(h: &mut Harness<'static, AppModel>) {
    pill_of(h, M).click_secondary();
    h.run();
    h.get_by_label("Map to target…").click();
    h.run();
}

const ROW: &str = "Arch_skinbody_elf (0x814, Arch_Resources.esp)";

/// The list row (a button named `Record <ROW> · used by (N)`); its cells are labels with the same text.
fn row<'a>(h: &'a Harness<'static, AppModel>) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::Button)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.contains(ROW)))
        .expect("the record row")
}

#[test]
fn the_picker_maps_a_record() {
    let d = tempfile::tempdir().unwrap();
    let m = unmapped(d.path());
    let rev = m.sets_doc.as_ref().unwrap().rev();
    let mut h = harness(m, 1280.0);
    h.run();
    open_picker(&mut h);
    h.get_by_label("Search targets").type_text("elf");
    h.run();
    h.get_by_label("1 of 2 records");
    assert!(
        h.query_by_label_contains("Other (0x1").is_none(),
        "filtered out"
    );
    // Nothing is chosen yet: Map is off, with its reason.
    let map = h.get_by_role_and_label(Role::Button, "Map");
    assert!(map.accesskit_node().is_disabled());
    map.hover();
    h.run();
    h.get_by_label("Pick a row first");
    row(&h).click();
    h.run();
    h.get_by_label("x.png → textures/s/e/femalebody.dds");
    h.get_by_label("x_rfaos.png: keeps its own path");
    // Nothing is written before Map; Enter maps the chosen row once no widget has focus (the click took it).
    assert!(entry(h.state(), M).txst.is_none());
    assert_eq!(h.state().sets_doc.as_ref().unwrap().rev(), rev);
    h.key_press(eframe::egui::Key::Enter);
    h.run();
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    let e = entry(h.state(), M).txst.expect("mapped");
    assert_eq!(
        (e.plugin.as_str(), e.formid.as_str()),
        ("Arch_Resources.esp", "0x814")
    );
    assert_eq!(e.slots, arch().slots);
    assert!(out(h.state(), "textures/s/e/x.png").ends_with("/textures/s/e/femalebody.dds"));
}

#[test]
fn cancel_leaves_the_doc_unchanged() {
    let d = tempfile::tempdir().unwrap();
    let m = unmapped(d.path());
    let rev = m.sets_doc.as_ref().unwrap().rev();
    let mut h = harness(m, 1280.0);
    h.run();
    open_picker(&mut h);
    row(&h).click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run();
    assert!(
        h.query_all_by_label_contains(ROW).next().is_none(),
        "the picker closed"
    );
    assert!(entry(h.state(), M).txst.is_none());
    assert_eq!(h.state().sets_doc.as_ref().unwrap().rev(), rev);
}

#[test]
fn the_picker_draws_only_visible_rows() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project_toml(d.path(), M_FILES, &skin_set(M, ""));
    let many: Vec<TxstRecord> = (0..5000)
        .map(|n| {
            trec(
                &format!("Rec{n:04}"),
                "Big.esp",
                &format!("0x{n:X}"),
                &[(1, "textures/b.dds")],
            )
        })
        .collect();
    scan(&mut m, many);
    let mut h = harness(m, 1280.0);
    h.run();
    open_picker(&mut h);
    h.get_by_label("5000 of 5000 records");
    let drawn = h.query_all_by_label_contains(", Big.esp)").count();
    assert!(
        (1..100).contains(&drawn),
        "{drawn} rows built for 5,000 records"
    );
}

#[test]
fn the_card_names_its_record() {
    let d = tempfile::tempdir().unwrap();
    let mut m = stored(d.path(), "textures/s/body_n.dds");
    scan(&mut m, vec![arch()]);
    let mut h = harness(m, 1280.0);
    h.run();
    let line = "Record: Arch_skinbody_elf (0x814, Arch_Resources.esp)";
    h.get_by_label(line).hover();
    h.run();
    h.get_by_label("slot1: textures/s/e/femalebody.dds");
    h.get_by_label("slot2: textures/s/body_n.dds");
}

#[test]
fn a_supplied_slot_says_so() {
    let d = tempfile::tempdir().unwrap();
    // The Advanced skin editor has no `_s` row; its normal row is where a supplied slot shows.
    let toml = skin_set(M, "") + &txst(&[(2, BODY_N)]);
    let mut m = project_toml(d.path(), &["textures/s/e/x.png"], &toml);
    assert_eq!(
        view(&m, M).record_supplied.get(&2).map(String::as_str),
        Some(BODY_N)
    );
    let key = view(&m, M).key;
    m.select_set(&key);
    let mut h = harness(m, 1280.0);
    h.run();
    h.get_by_label("From record: body_n.dds").hover();
    h.run();
    h.get_by_label(BODY_N);
}

#[test]
fn the_problems_row_uses_new_paths() {
    let d = tempfile::tempdir().unwrap();
    let mut m = stored(d.path(), "textures/s/body_n.dds");
    let mut now = arch();
    now.slots.insert(2, "textures/s/new_n.dds".into());
    scan(&mut m, vec![now.clone()]);
    m.open_problems(None);
    let mut h = harness(m, 1280.0);
    h.run();
    h.get_by_label(&format!("Record {ARCH} changed"));
    h.get_by_role_and_label(Role::Button, "Use new paths")
        .click();
    h.run();
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    assert_eq!(entry(h.state(), M).txst.unwrap().slots, now.slots);
    h.run();
    assert!(
        h.query_by_label_contains("changed").is_none(),
        "the row is gone"
    );
}
// ---- Task 6 fix round 1 (Note HG) ----

fn norm(p: &std::path::Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Every `Some(path)` the picker previews for `set` is the path the plan writes once the record is mapped.
fn preview_matches_plan(mut m: AppModel, set: &str, rec: &TxstRecord) -> usize {
    let prev = m.record_preview(set, rec);
    // A packed output is renamed by its record path, so find each item by key from before the mapping.
    let keys: Vec<String> = prev
        .iter()
        .map(|(n, _)| m.items.iter().find(|i| &i.name == n).unwrap().key.clone())
        .collect();
    m.map_record(set, rec.to_map()).unwrap();
    idle(&mut m);
    let mut checked = 0;
    for ((name, path), key) in prev.iter().zip(&keys) {
        let Some(p) = path else { continue };
        let item = m.item(key).unwrap_or_else(|| panic!("no item {name}"));
        let o = norm(&item.job.as_ref().expect("a job").output);
        assert!(
            o.to_lowercase().ends_with(&p.to_lowercase()),
            "{name}: previewed {p}, the plan writes {o}"
        );
        checked += 1;
    }
    checked
}

#[test]
fn the_preview_is_what_the_plan_writes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = mapped_free(d.path());
    let rec = trec(
        "Rec",
        "R.esp",
        "0x9",
        &[
            (1, "textures/s/e/femalebody.dds"),
            (2, "textures/s/body_n.dds"),
            (6, "textures/s/z_rmaos.dds"),
        ],
    );
    scan(&mut m, vec![rec.clone()]);
    // Pin the packed output: the set of raw maps on its own is previewed at slot 6.
    let q = "textures/s/q";
    let prev = m.record_preview(q, &rec);
    assert!(
        prev.iter()
            .any(|(_, p)| p.as_deref() == Some("textures/s/z_rmaos.dds")),
        "{prev:?}"
    );
    assert!(preview_matches_plan(m, q, &rec) >= 1);
    let d = tempfile::tempdir().unwrap();
    let m = mapped_free(d.path());
    assert!(preview_matches_plan(m, M, &rec) >= 2);
}

#[test]
fn a_kept_dds_and_a_refused_path_keep_their_own_path() {
    let d = tempfile::tempdir().unwrap();
    support::bc1_dds(&d.path().join("textures/s/e/x_n.dds"));
    let m = project_toml(
        d.path(),
        &["textures/s/e/x.png", "textures/s/e/x_rfaos.png"],
        &skin_set(M, ""),
    );
    let rec = trec(
        "Rec",
        "R.esp",
        "0x9",
        &[
            (1, "meshes/x.nif"),
            (2, "textures/s/body_n.dds"),
            (6, "textures/s/z.dds"),
        ],
    );
    let prev = m.record_preview(M, &rec);
    let of = |n: &str| prev.iter().find(|(k, _)| k == n).map(|(_, p)| p.clone());
    assert_eq!(of("x_n.dds"), Some(None), "no job: {prev:?}");
    assert_eq!(of("x.png"), Some(None), "a refused path");
    assert_eq!(of("x_rfaos.png"), Some(Some("textures/s/z.dds".into())));
}

#[test]
fn a_new_record_starts_with_every_fill_on() {
    let d = tempfile::tempdir().unwrap();
    let mut m = r(d.path());
    m.set_slot_command(M, 2, sdc_gui::model::sets::SlotCommand::Clear)
        .unwrap();
    idle(&mut m);
    assert!(entry(&m, M).no_fill.contains(&2));
    // The same key keeps it (Use new paths, Change record to its own).
    let own = entry(&m, M).txst.unwrap();
    m.map_record(M, own).unwrap();
    idle(&mut m);
    assert!(entry(&m, M).no_fill.contains(&2), "same record");
    // Another record clears it, in one undo step.
    let other = TxstMap {
        plugin: "b.esp".into(),
        formid: "2".into(),
        edid: "B".into(),
        slots: [(2, BODY_N.to_string())].into(),
        base: None,
    };
    m.map_record(M, other).unwrap();
    idle(&mut m);
    assert!(entry(&m, M).no_fill.is_empty(), "new record");
    m.undo();
    idle(&mut m);
    let e = entry(&m, M);
    assert_eq!(e.txst.unwrap().plugin, "a.esp");
    assert!(e.no_fill.contains(&2), "undo restores it in one step");
    // Unmapping clears it too.
    m.unmap_record(M).unwrap();
    idle(&mut m);
    assert!(entry(&m, M).no_fill.is_empty(), "unmapped");
    m.undo();
    idle(&mut m);
    assert!(entry(&m, M).no_fill.contains(&2));
}

#[test]
fn the_arrow_keys_move_the_highlight_and_enter_in_the_field_maps_nothing() {
    let d = tempfile::tempdir().unwrap();
    let m = unmapped(d.path());
    let mut h = harness(m, 1280.0);
    h.run();
    open_picker(&mut h);
    h.key_press(egui::Key::ArrowDown);
    h.run();
    h.get_by_label("x.png → textures/s/e/femalebody.dds");
    h.key_press(egui::Key::ArrowDown);
    h.run();
    h.get_by_label("x.png: keeps its own path");
    h.key_press(egui::Key::ArrowUp);
    h.run();
    h.get_by_label("x.png → textures/s/e/femalebody.dds");
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(entry(h.state(), M).txst.is_none(), "Enter maps nothing");
    assert!(
        h.query_all_by_label_contains(ROW).next().is_some(),
        "still open"
    );
}

#[test]
fn the_arrow_keys_scroll_the_highlight_into_view() {
    let d = tempfile::tempdir().unwrap();
    let mut m = project_toml(d.path(), M_FILES, &skin_set(M, ""));
    let many: Vec<TxstRecord> = (0..5000)
        .map(|n| trec(&format!("Rec{n:04}"), "Big.esp", &format!("0x{n:X}"), &[]))
        .collect();
    scan(&mut m, many);
    let mut h = harness(m, 1280.0);
    h.run();
    open_picker(&mut h);
    for _ in 0..30 {
        h.key_press(egui::Key::ArrowDown);
        h.run();
    }
    h.run();
    assert!(h
        .query_all_by_label("Rec0029 (0x1D, Big.esp)")
        .next()
        .is_some());
}

#[test]
fn the_card_hover_marks_a_supplied_slot() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(r(d.path()), 1280.0);
    h.run();
    let n = h.query_all_by_label_contains("Record:").count();
    assert!(n >= 1);
    let mut found = false;
    for i in 0..n {
        h.query_all_by_label_contains("Record:")
            .nth(i)
            .unwrap()
            .hover();
        h.run();
        if h.query_by_label("slot8: textures/s/e/body_s.dds (from the record)")
            .is_some()
        {
            found = true;
            assert!(
                h.query_by_label("slot1: textures/s/e/femalebody.dds (from the record)")
                    .is_none(),
                "M writes its own diffuse"
            );
            break;
        }
    }
    assert!(found, "the supplied slot is marked in the hover");
}

/// Screenshots for the Task 6 review (`TXST_SHOTS_DIR` names the folder): the card and editor with a mapped set, the
/// picker with long EDIDs and paths, and the Problems rows. Not a gate.
#[test]
#[ignore = "needs a GPU and TXST_SHOTS_DIR"]
fn render_picker_shots() {
    let out = std::path::PathBuf::from(std::env::var_os("TXST_SHOTS_DIR").expect("TXST_SHOTS_DIR"));
    std::fs::create_dir_all(&out).unwrap();
    let long =
        "Arch_Resources_ExtremelyLongTextureSetRecordName_FemaleBody_ElfVariant_Scaled_UltraDetail";
    let deep = "textures/arch/skin/variants/elf/highpoly/femalebody_ultra_detail_maps/femalebody_elf_albedo_final_v3.dds";
    let mut recs = vec![
        trec(
            long,
            "Arch_Resources_With_A_Very_Long_Plugin_Name_Patched.esp",
            "0x814",
            &[(1, deep), (2, "textures/s/body_n.dds")],
        ),
        arch(),
        trec(
            "Arch_skinbody_human",
            "Arch_Resources.esp",
            "0x900",
            &[(1, "textures/arch/skin/human/femalebody.dds")],
        ),
    ];
    recs[2].winner = "Patch_Of_Everything.esp".into();
    for n in 0..40 {
        recs.push(trec(
            &format!("Filler_{n:02}"),
            "Filler.esp",
            &format!("0x{:X}", 0x1000 + n),
            &[(1, "textures/filler/x.dds")],
        ));
    }
    let shot = |name: &str, w: f32, h: &mut Harness<'static, AppModel>| {
        for _ in 0..8 {
            h.run_steps(1);
            std::thread::sleep(Duration::from_millis(40));
        }
        h.render()
            .unwrap()
            .save(out.join(format!("{name}-{w}.png")))
            .unwrap();
    };
    let build = |m: AppModel, w: f32| {
        let h = Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(egui::vec2(w, 760.0))
            .renderer(egui_kittest::wgpu::WgpuTestRenderer::new())
            .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
        h
    };
    for w in [1100.0f32, 1280.0, 1600.0] {
        // Card, editor and the Problems row: M mapped to the long record, whose paths changed since.
        let d = tempfile::tempdir().unwrap();
        let toml = skin_set(M, "")
            + &format!(
                "[sets.txst]\nplugin = \"Arch_Resources_With_A_Very_Long_Plugin_Name_Patched.esp\"\nformid = \"0x814\"\nedid = \"{long}\"\n\
                 slot1 = \"textures/s/e/femalebody.dds\"\nslot2 = \"textures/s/old_n.dds\"\nslot8 = \"{deep}\"\n"
            );
        let mut m = project_toml(
            d.path(),
            &["textures/s/e/x.png", "textures/s/e/x_wet.png"],
            &toml,
        );
        scan(&mut m, recs.clone());
        let key = view(&m, M).key;
        m.select_set(&key);
        m.open_problems(None);
        let mut h = build(m, w);
        shot("card-editor-problems", w, &mut h);
        // The picker over the same project, opened on the set's menu and one row picked.
        let d = tempfile::tempdir().unwrap();
        let mut m = project_toml(d.path(), M_FILES, &skin_set(M, ""));
        scan(&mut m, recs.clone());
        let mut h = build(m, w);
        h.run();
        open_picker(&mut h);
        h.get_by_label(&format!(
            "{long} (0x814, Arch_Resources_With_A_Very_Long_Plugin_Name_Patched.esp)"
        ))
        .click();
        shot("picker", w, &mut h);
        // The pending dialog lives in a thread-local: close it before the next width.
        h.get_by_role_and_label(Role::Button, "Cancel").click();
        h.run();
    }
}

/// Two slots with a stored link in a set that writes no entry each say what the link keeps out, which is in the set's entry.
/// A frame that changes nothing searches no entry for it, and an edit shows at once.
#[test]
fn a_still_frame_of_link_rows_searches_no_entry() {
    use sdc_gui::model::cs_pbr::{Kind, Statics};
    use sdc_gui::model::txst_map::FILL_LOOKUPS;
    const LEAF: &str = "arch/leaf";
    let d = tempfile::tempdir().unwrap();
    let mut m = support::no_albedo_pair(d.path());
    m.add_cs_block(LEAF, Kind::Txst);
    m.set_cs_statics(LEAF, Statics::Never);
    m.edit_docs("Map a record", None, true, |_, s| {
        let slots = [(4, "textures/other/p.dds"), (5, "textures/other/e.dds")];
        s.set_txst(LEAF, Some(&record(&slots)));
        for n in [4, 5] {
            let path = Some(serde_json::json!(r"textures\cube\x.dds"));
            s.set_value(LEAF, &format!("slot{n}"), path);
        }
    });
    idle(&mut m);
    let key = sdc_gui::model::sets::views(&m);
    let key = key.iter().find(|v| v.id == LEAF).unwrap().key.clone();
    m.select_set(&key);
    let mut h = harness(m, 1400.0);
    let kept = |h: &Harness<'static, AppModel>, n: u8| {
        let says = format!("keeps a record from filling slot {n}.");
        h.query_by_label_contains(&says).is_some()
    };
    assert!(kept(&h, 4) && kept(&h, 5), "premise");
    let searched = || FILL_LOOKUPS.with(std::cell::Cell::get);
    let before = searched();
    h.run_steps(3);
    assert_eq!(searched(), before);
    h.state_mut()
        .edit_docs("No fill", None, true, |_, s| s.set_no_fill(LEAF, 4, true));
    idle(h.state_mut());
    h.run();
    assert_eq!((kept(&h, 4), kept(&h, 5)), (false, true));
}
