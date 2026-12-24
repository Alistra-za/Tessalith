//! Note PW: a shader pick changes the type of the set's own diffuse, and the SHADER-EXTRA-MAP row offers the type the
//! shader expects.
use crate::support::{self, idle};
use eframe::egui;
use egui_kittest::kittest::Queryable;
use engine::codes::Code;
use engine::config::{Subtype, Target};
use engine::policy::AcceptSuggestions;
use engine::shader::Shader;
use image::{ImageBuffer, Rgb};
use sdc_gui::model::bottom::{problems, Fix, Problem};
use sdc_gui::model::sets::{set_views, DropChoice, DropOutcome};
use sdc_gui::model::AppModel;
use sdc_gui::settings::GuiSettings;
use serde_json::json;
use std::path::Path;

const SET: &str = "bake/bake_1001";
const DIFFUSE: &str = "bake/bake_1001.png";
const FUZZ: &str = "other/peach_mask.png";

fn rgb(root: &Path, rel: &str, px: [u8; 3]) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(16, 16, |_, _| Rgb(px))
        .save(p)
        .unwrap();
}

fn open(root: &Path, accept: AcceptSuggestions) -> AppModel {
    let settings = GuiSettings {
        export_folder: Some(root.with_file_name("export")),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, support::session());
    m.accept = accept;
    m.open_folder(root.to_path_buf());
    idle(&mut m);
    m
}

/// A set that opens as PBR by its roughness, and a mask in another set that holds a fuzz role set by hand.
fn maps(root: &Path, pbr: bool) {
    rgb(root, DIFFUSE, [150, 110, 90]);
    rgb(root, "bake/bake_1001_n.png", [128, 128, 255]);
    if pbr {
        rgb(root, "bake/bake_1001_roughness.png", [120, 120, 120]);
        rgb(root, "bake/bake_1001_ao.png", [200, 200, 200]);
    }
    rgb(root, "other/peach.png", [90, 60, 30]);
    rgb(root, FUZZ, [40, 40, 40]);
    let role = format!("[files.\"{FUZZ}\".helper]\nrole = \"fuzz\"\n");
    std::fs::write(root.join("sdc.toml"), role).unwrap();
}

fn share_fuzz(m: &mut AppModel) {
    let out = m.drop_choice(FUZZ, SET, DropChoice::Share);
    assert_eq!(out, DropOutcome::Joined);
    idle(m);
}

fn written(m: &AppModel, key: &str) -> Option<serde_json::Value> {
    m.project.as_ref().unwrap().file_value(key, "subtype")
}

/// The type the plan gives `key`.
fn planned(m: &AppModel, key: &str) -> Subtype {
    m.item(key).unwrap().job.as_ref().unwrap().profile.subtype
}

/// The SHADER-EXTRA-MAP row that names `out`.
fn extra_row(m: &AppModel, out: &str) -> Option<Problem> {
    let rows = problems(m);
    let row = |p: &&Problem| p.code == Some(Code::ShaderExtraMap) && p.text.contains(out);
    rows.iter().find(row).cloned()
}

fn unread(m: &AppModel) -> bool {
    extra_row(m, "bake_1001.dds").is_some()
}

fn pick(m: &mut AppModel, shader: Option<Shader>) {
    m.set_shader(SET, shader);
    idle(m);
}

fn set_type(m: &mut AppModel, key: &str, st: Subtype) {
    m.set_field(key, "subtype", json!(st));
    idle(m);
}
/// What `sdc convert` plans from the saved text.
fn cli_type(root: &Path, m: &AppModel, name: &str) -> Subtype {
    use engine::api::*;
    use engine::events::{new_batch_id, NullSink, Reporter};
    let toml = m.project.as_ref().unwrap().text();
    let mut req = BatchRequest::new(vec![root.to_path_buf()], root.join("../cli"), Target::Cs);
    req.recursive = true;
    req.project_config_inline =
        Some(engine::presets::ConfigFile::parse(&toml, "sdc.toml").unwrap());
    let rep = Reporter::new(std::sync::Arc::new(NullSink), new_batch_id());
    let plan = Engine::new()
        .unwrap()
        .plan(req, &rep, &CancelToken::default())
        .unwrap();
    let job = plan.jobs.iter().find(|j| j.input.ends_with(name));
    job.unwrap().profile.subtype
}

/// The owner's report: the set opened as PBR, a fuzz map was shared into it, then the shader was picked.
#[test]
fn advanced_skin_after_a_shared_fuzz_map_changes_the_recorded_diffuse() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    maps(&root, true);
    let mut m = support::opened_as_the_app(root.clone(), d.path().join("export"));
    assert_eq!(written(&m, DIFFUSE), Some(json!("pbr_albedo")));
    share_fuzz(&mut m);
    // The share alone makes the set skin, so the suggestion is no longer what was recorded.
    let job = m.item(DIFFUSE).unwrap().job.clone().unwrap();
    assert_eq!(job.suggestions[0].subtype, Subtype::SkinAlbedo);
    assert_eq!(written(&m, DIFFUSE), Some(json!("pbr_albedo")));
    let before = texts(&m);
    let steps = m.history.undo.len();

    m.set_shader(SET, Some(Shader::AdvancedSkin));
    idle(&mut m);
    assert_eq!(written(&m, DIFFUSE), Some(json!("skin_albedo")));
    assert_eq!(planned(&m, DIFFUSE), Subtype::SkinAlbedo);
    assert!(!unread(&m));
    assert!(m.item("bake/bake_1001_rfaos").is_some(), "Note DQ");
    assert_eq!(cli_type(&root, &m, "bake_1001.png"), Subtype::SkinAlbedo);
    assert_eq!(m.history.undo.len(), steps + 1, "one undo step");
    let after = texts(&m);
    m.undo();
    idle(&mut m);
    assert_eq!(texts(&m), before);
    m.redo();
    idle(&mut m);
    assert_eq!(texts(&m), after);

    m.set_shader(SET, None);
    idle(&mut m);
    assert_eq!(written(&m, DIFFUSE), Some(json!("pbr_albedo")), "DU7");
}

/// Both project files' text.
fn texts(m: &AppModel) -> (String, String) {
    (
        m.project.as_ref().unwrap().text(),
        m.sets_doc.as_ref().unwrap().text(),
    )
}

/// Every pick, over each of the three types written by hand and in both accept modes: the shader reads the diffuse
/// afterwards, and Auto brings the user's type back. The second pick in a row starts from the first's.
#[test]
fn every_pick_gives_a_type_the_shader_reads_and_auto_brings_the_old_one_back() {
    for accept in [AcceptSuggestions::High, AcceptSuggestions::None] {
        for held in [Subtype::Diffuse, Subtype::PbrAlbedo, Subtype::SkinAlbedo] {
            let d = tempfile::tempdir().unwrap();
            let root = d.path().join("textures");
            maps(&root, held != Subtype::Diffuse);
            let mut m = open(&root, accept);
            set_type(&mut m, DIFFUSE, held);
            for s in Shader::ALL {
                pick(&mut m, Some(s));
                let row = format!("{accept:?} {held:?} {}", s.id());
                assert!(!unread(&m), "{row}: {:?}", written(&m, DIFFUSE));
                assert_eq!(
                    written(&m, DIFFUSE),
                    Some(json!(planned(&m, DIFFUSE))),
                    "{row}"
                );
            }
            pick(&mut m, None);
            assert_eq!(written(&m, DIFFUSE), Some(json!(held)), "{accept:?}");
            let listed = m.sets_doc.as_ref().unwrap().auto_skin();
            assert!(listed.is_empty(), "{listed:?}");
        }
    }
}

/// With accept off and nothing written, a pick writes only what the plan would not infer, and Auto leaves nothing.
#[test]
fn an_inferred_diffuse_is_written_only_where_the_shader_does_not_read_it() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    maps(&root, true);
    let mut m = open(&root, AcceptSuggestions::None);
    let before = texts(&m);
    for (s, want) in [
        (Shader::Pbr, None),
        (Shader::Glow, Some("diffuse")),
        (Shader::ComplexGrass, None),
        (Shader::AdvancedSkin, Some("skin_albedo")),
    ] {
        pick(&mut m, Some(s));
        assert_eq!(written(&m, DIFFUSE), want.map(|w| json!(w)), "{}", s.id());
        assert!(!unread(&m), "{}", s.id());
        pick(&mut m, None);
        assert_eq!(written(&m, DIFFUSE), None, "{}", s.id());
    }
    // An `[project]` table or a recipe can stay from the way back; no type does.
    assert!(!texts(&m).0.contains("subtype"), "{before:?}");
}

/// A pinned diffuse keeps its type both ways, and a borrower's pick never writes the lender's file.
#[test]
fn a_pinned_and_a_borrowed_diffuse_stay() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    maps(&root, true);
    let mut m = support::opened_as_the_app(root, d.path().join("export"));
    m.set_slot_lock(SET, 1, true).unwrap();
    idle(&mut m);
    for s in [Shader::AdvancedSkin, Shader::Glow] {
        pick(&mut m, Some(s));
        assert_eq!(written(&m, DIFFUSE), Some(json!("pbr_albedo")), "pinned");
    }
    m.set_slot_lock(SET, 1, false).unwrap();
    pick(&mut m, None);
    m.edit_docs("t", None, true, |_, s| {
        s.create_set("bake/two");
        s.set_borrow("bake/two", 1, Some(SET));
    });
    idle(&mut m);
    let two = set_views(&m).into_iter().find(|v| v.id == "bake/two");
    let slot = two.unwrap().slots[&sdc_gui::model::sets::SlotKind::Diffuse].clone();
    let lent = sdc_gui::model::sets::SlotFill::Borrowed {
        from: SET.into(),
        item: DIFFUSE.into(),
    };
    assert_eq!(slot, lent, "premise");
    for s in [Shader::AdvancedSkin, Shader::Glow] {
        m.set_shader("bake/two", Some(s));
        idle(&mut m);
        assert_eq!(written(&m, DIFFUSE), Some(json!("pbr_albedo")), "borrowed");
    }
}

/// The row's first button gives the type the shader reads, as the Texture type row does: one undo step, the packed
/// output follows, and the row goes. Its name holds the file.
#[test]
fn the_row_offers_the_expected_type_first() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    maps(&root, true);
    let mut m = support::opened_as_the_app(root, d.path().join("export"));
    pick(&mut m, Some(Shader::AdvancedSkin));
    set_type(&mut m, DIFFUSE, Subtype::PbrAlbedo);
    let row = extra_row(&m, "bake_1001.dds").expect("the row");
    let change = Fix::ChangeType(DIFFUSE.into(), Subtype::SkinAlbedo);
    assert_eq!(row.fix, Some(change));
    assert_eq!(row.second_fix, Some(Fix::ChangeShader(SET.into())));
    let steps = m.history.undo.len();
    m.open_problems(None);
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    let button = "Change type to Skin albedo: bake_1001.png";
    let at = h.get_by_label(button).rect().center();
    // The packed output's row has a Change shader… of its own.
    let shader = format!("Change shader for {SET} (SHADER-EXTRA-MAP)");
    let beside = h
        .query_all_by_label(&shader)
        .map(|n| n.rect().center())
        .find(|c| (c.y - at.y).abs() <= 4.0);
    assert!(
        at.x < beside.expect("on the same row").x,
        "the first button"
    );
    assert!(h
        .query_by_label(&format!("Remove bake_1001.png from {SET}"))
        .is_none());
    h.get_by_label(button).click();
    h.step();
    idle(h.state_mut());
    h.run();
    let m = h.state();
    assert_eq!(written(m, DIFFUSE), Some(json!("skin_albedo")));
    assert!(m.item("bake/bake_1001_rfaos").is_some(), "Note DQ");
    assert!(!unread(m), "the row is gone");
    assert_eq!(m.history.undo.len(), steps + 1, "one undo step");
    assert!(h.query_by_label(button).is_none());
}

/// Remove from set stays where the shader reads nothing in the member's slot, and where it takes one of several types.
#[test]
fn a_member_with_no_one_expected_type_keeps_remove_from_set() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    maps(&root, false);
    rgb(&root, "bake/bake_1001_g.png", [9, 9, 9]);
    let mut m = support::opened_as_the_app(root, d.path().join("export"));
    set_type(&mut m, "bake/bake_1001_n.png", Subtype::Msn);
    pick(&mut m, Some(Shader::Default));
    for name in ["bake_1001_g", "bake_1001_n"] {
        let row = extra_row(&m, &format!("{name}.dds")).unwrap_or_else(|| panic!("{name}"));
        let remove = Fix::RemoveMember {
            set_id: SET.into(),
            item: format!("bake/{name}.png"),
        };
        assert_eq!(row.fix, Some(remove), "{name}");
    }
    // Eye reads one type of normal, a model-space one.
    pick(&mut m, Some(Shader::Eye));
    set_type(&mut m, "bake/bake_1001_n.png", Subtype::Normal);
    let row = extra_row(&m, "bake_1001_n.dds").expect("the normal");
    let change = Fix::ChangeType("bake/bake_1001_n.png".into(), Subtype::Msn);
    assert_eq!(row.fix, Some(change));
}

/// The fast re-plan of another edit keeps the row and its type, as the full plan does. (The type change itself sends the
/// full plan alone: it moves the packed output.)
#[test]
fn the_fast_re_plan_keeps_the_rows_type() {
    use sdc_gui::worker::WorkerMsg;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    maps(&root, true);
    let mut m = support::opened_as_the_app(root, d.path().join("export"));
    pick(&mut m, Some(Shader::AdvancedSkin));
    set_type(&mut m, DIFFUSE, Subtype::PbrAlbedo);
    m.hold_plan_results = true;
    m.set_field(DIFFUSE, "resize", json!("half"));
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while m.plan_wait() {
        assert!(std::time::Instant::now() < end, "no partial plan");
        m.poll();
        for x in m.take_held() {
            if matches!(x, WorkerMsg::Partial { .. }) {
                m.handle_held(x);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(m.full_plan_pending(), "premise: only the fast one landed");
    let row = extra_row(&m, "bake_1001.dds").expect("the row");
    let change = Fix::ChangeType(DIFFUSE.into(), Subtype::SkinAlbedo);
    assert_eq!(row.fix, Some(change));
}

/// Vanilla has no PBR or skin type, so a regular pick there gives a plain diffuse too.
#[test]
fn a_vanilla_pick_changes_the_diffuse_too() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    maps(&root, false);
    let toml = format!("target = \"vanilla\"\n[files.\"{DIFFUSE}\"]\nsubtype = \"pbr_albedo\"\n");
    std::fs::write(root.join("sdc.toml"), toml).unwrap();
    let mut m = open(&root, AcceptSuggestions::None);
    assert_eq!(m.target, Target::Vanilla, "premise");
    for (s, want) in [(Some(Shader::Glow), "diffuse"), (None, "pbr_albedo")] {
        pick(&mut m, s);
        assert_eq!(written(&m, DIFFUSE), Some(json!(want)), "{s:?}");
    }
}
