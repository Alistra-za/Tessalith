//! The Slot commands dialog (`ui::slot_commands`): what each choice in a slot's combo writes, and that a Path waits
//! for Apply and keeps a refusal on its row.
use crate::support;
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use sdc_gui::model::sets::{views, SlotCommand};
use sdc_gui::model::AppModel;
use sdc_gui::ui::State;
use serde_json::{json, Value};
use std::time::Duration;
use support::*;

type App = (AppModel, State);

/// The first set's id, and a harness drawing the app with that set's Slot commands dialog open.
fn open_dialog(m: AppModel) -> (Harness<'static, App>, String) {
    let id = views(&m)
        .iter()
        .find(|v| !v.key.is_empty())
        .map(|v| v.id.clone())
        .expect("a set");
    open_dialog_of(m, &id)
}

fn open_dialog_of(m: AppModel, id: &str) -> (Harness<'static, App>, String) {
    let id = id.to_string();
    let mut state = State::default();
    state.slot_cmds.open = Some(id.clone());
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1280.0, 800.0))
        .build_ui_state(
            |ui, (m, s): &mut App| sdc_gui::ui::draw_with(ui, m, s),
            (m, state),
        );
    h.run();
    (h, id)
}

fn slot2(h: &Harness<'static, App>, id: &str) -> Option<Value> {
    h.state()
        .0
        .sets_doc
        .as_ref()
        .unwrap()
        .entries()
        .iter()
        .find(|e| e.id.as_str() == id)
        .and_then(|e| e.settings.iter().find(|(k, _)| k.as_str() == "slot2"))
        .map(|(_, v)| v.clone())
}

fn pick(h: &mut Harness<'static, App>, choice: &str) {
    h.get_by_role_and_label(Role::ComboBox, "Slot 2 command")
        .click();
    h.run();
    h.get_by_label(choice).click();
    h.run();
}

fn type_path(h: &mut Harness<'static, App>, text: &str) {
    let b = h.get_by_role_and_label(Role::TextInput, "Slot 2 path");
    b.focus();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Slot 2 path")
        .type_text(text);
    h.run();
}

/// Notes NZ5, NZ6: the dialog of an Advanced Skin set with a skin albedo names slots 3 and 8 as the set's cards do; it
/// writes no PGPatcher entry, so the other slots keep the Meshes tab's names.
#[test]
fn an_advanced_skin_set_names_slots_3_and_8_by_its_shader() {
    use engine::config::Subtype;
    use sdc_gui::model::Answer;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.decide("landscape/rock01.png", Answer::Subtype(Subtype::SkinAlbedo));
    m.set_shader(
        "landscape/rock01",
        Some(engine::shader::Shader::AdvancedSkin.into()),
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    let (mut h, _) = open_dialog_of(m, "landscape/rock01");
    h.run();
    for l in [
        "Slot 2 (Normal)",
        "Slot 3 (Skin)",
        "Slot 4 (Height)",
        "Slot 8 (Subsurface)",
    ] {
        h.get_by_label(l);
    }
}

#[test]
fn choosing_clear_writes_an_empty_slot_string() {
    let d = tempfile::tempdir().unwrap();
    let (mut h, id) = open_dialog(opened(d.path()));
    assert_eq!(slot2(&h, &id), None, "premise");
    pick(&mut h, "Clear");
    assert_eq!(slot2(&h, &id), Some(json!("")));
}

#[test]
fn choosing_from_this_set_removes_the_slot_key() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let id = views(&m)
        .iter()
        .find(|v| !v.key.is_empty())
        .unwrap()
        .id
        .clone();
    m.set_slot_command(&id, 2, SlotCommand::Clear).unwrap();
    assert!(m.wait_idle(Duration::from_secs(60)));
    let (mut h, id) = open_dialog(m);
    assert_eq!(slot2(&h, &id), Some(json!("")), "premise");
    pick(&mut h, "From this set");
    assert_eq!(slot2(&h, &id), None);
}

#[test]
fn a_path_waits_for_apply_then_writes() {
    let d = tempfile::tempdir().unwrap();
    let (mut h, id) = open_dialog(opened(d.path()));
    pick(&mut h, "Path");
    assert_eq!(slot2(&h, &id), None, "choosing Path writes nothing");
    assert_eq!(h.state().1.slot_cmds.mode[1], Some(1));
    type_path(&mut h, "effects\\white.dds");
    assert_eq!(slot2(&h, &id), None, "typing writes nothing");
    h.get_by_role_and_label(Role::Button, "Apply").click();
    h.run();
    assert_eq!(slot2(&h, &id), Some(json!("effects\\white.dds")));
    assert_eq!(h.state().1.slot_cmds.mode[1], None);
}

#[test]
fn a_refused_path_keeps_its_error_and_the_mode() {
    let d = tempfile::tempdir().unwrap();
    let (mut h, id) = open_dialog(opened(d.path()));
    pick(&mut h, "Path");
    type_path(&mut h, "effects\\white.png");
    h.get_by_role_and_label(Role::Button, "Apply").click();
    h.run();
    let st = &h.state().1.slot_cmds;
    assert!(
        st.error[1].as_deref().is_some_and(|e| e.contains(".dds")),
        "{:?}",
        st.error[1]
    );
    assert_eq!(st.mode[1], Some(1));
    assert_eq!(slot2(&h, &id), None, "a refused path writes nothing");
}
