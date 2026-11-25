//! Note LU: a PBR feature switched on starts with values that make it show. Emissive and Subsurface fill their colour
//! and strength when those are unset or zero (a value the user set stays); the JSON editor's + menu starts a number
//! where it does something; the CS PBR texture-set ticks start subsurface and fuzz visible. Each test checks the
//! stored settings and the JSON the export writes.
mod support;
use eframe::egui::{self, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use engine::config::Subtype;
use sdc_gui::model::cs_pbr::{field_label, Kind};
use sdc_gui::model::AppModel;
use sdc_gui::ui::{json_editor, pgp_fields};
use serde_json::{json, Value};
use support::*;

const SET: &str = "landscape/rock01";

fn model(dir: &std::path::Path, edits: &[(&str, Value)]) -> AppModel {
    let mut m = pbr_opened(dir);
    let key = m
        .sets
        .iter()
        .find(|s| s.key.ends_with(SET))
        .unwrap()
        .key
        .clone();
    m.select_set(&key);
    for (k, v) in edits {
        m.set_json_value(SET, k, Some(v.clone()));
    }
    m
}

fn harness(m: AppModel, draw: fn(&mut egui::Ui, &mut AppModel)) -> Harness<'static, AppModel> {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1200.0, 1800.0))
        .build_ui_state(draw, m);
    h.run();
    h
}

fn panel(m: AppModel) -> Harness<'static, AppModel> {
    harness(m, |ui, m| pgp_fields::panel(ui, m, SET))
}

/// The JSON editor with one entry (`rock01`; the other set becomes a skin set, which has none).
fn editor(dir: &std::path::Path, edits: &[(&str, Value)]) -> Harness<'static, AppModel> {
    let mut m = pbr_opened(dir);
    m.decide(
        "landscape/leaf.png",
        sdc_gui::model::Answer::Subtype(Subtype::SkinAlbedo),
    );
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.json_editor_open = true;
    for (k, v) in edits {
        m.set_json_value(SET, k, Some(v.clone()));
    }
    let h = harness(m, json_editor::view);
    assert_eq!(h.query_all_by_label("+ key").count(), 1, "one open entry");
    h
}

/// The set's own settings as the document holds them (a texture-set block's mapped values included).
fn stored(m: &AppModel, key: &str) -> Option<Value> {
    m.sets_doc
        .as_ref()
        .unwrap()
        .entries()
        .iter()
        .find(|&e| e.id == SET)
        .cloned()?
        .settings
        .into_iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
}

/// The entry as the PGPatcher JSON writes it.
fn written(m: &AppModel) -> Value {
    let e = sdc_gui::model::pbr_export::json_entries(m)
        .into_iter()
        .find(|(v, _)| v.id == SET)
        .unwrap()
        .1;
    sdc_gui::pgp::writer::document(&[e]).to_value()["entries"][0].clone()
}

/// The checkbox labelled `label` (a group header may share the text).
fn tick(h: &mut Harness<'static, AppModel>, label: &str) {
    h.query_all_by_label(label)
        .find(|n| n.accesskit_node().role() == Role::CheckBox)
        .unwrap_or_else(|| panic!("no {label} checkbox"))
        .click();
    h.step();
    assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
    h.run();
}

#[test]
fn ticking_emissive_writes_a_white_colour_and_scale_1() {
    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(d.path(), &[]));
    assert_eq!(stored(h.state(), "emissive"), None, "the fixture has no _g");
    assert_eq!(written(h.state()).get("emissive_color"), None);
    let steps = h.state().history.undo.len();
    tick(&mut h, "Emissive");
    let m = h.state();
    assert_eq!(stored(m, "emissive"), Some(json!(true)));
    assert_eq!(stored(m, "emissive_color"), Some(json!([1.0, 1.0, 1.0])));
    assert_eq!(stored(m, "emissive_scale"), Some(json!(1.0)));
    let e = written(m);
    assert_eq!(e["emissive"], json!(true));
    // PGPatcher reads `emissive_color` only with four numbers.
    assert_eq!(e["emissive_color"], json!([1.0, 1.0, 1.0, 1.0]));
    assert_eq!(e["emissive_scale"], json!(1.0));
    assert_eq!(m.history.undo.len(), steps + 1, "one undo step");
    h.state_mut().undo();
    let m = h.state();
    for k in ["emissive", "emissive_color", "emissive_scale"] {
        assert_eq!(stored(m, k), None, "undo takes back {k}");
    }
}

#[test]
fn a_set_colour_stays_and_a_zero_scale_is_replaced() {
    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(
        d.path(),
        &[
            ("emissive_color", json!([0.5, 0.25, 0.125])),
            ("emissive_scale", json!(0.0)),
        ],
    ));
    tick(&mut h, "Emissive");
    let m = h.state();
    assert_eq!(stored(m, "emissive_color"), Some(json!([0.5, 0.25, 0.125])));
    assert_eq!(stored(m, "emissive_scale"), Some(json!(1.0)));

    // A black colour is the dead value: it is replaced; a scale the user set stays.
    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(
        d.path(),
        &[
            ("emissive_color", json!([0.0, 0.0, 0.0])),
            ("emissive_scale", json!(3.5)),
        ],
    ));
    tick(&mut h, "Emissive");
    let m = h.state();
    assert_eq!(stored(m, "emissive_color"), Some(json!([1.0, 1.0, 1.0])));
    assert_eq!(stored(m, "emissive_scale"), Some(json!(3.5)));
}

#[test]
fn emissive_off_then_on_keeps_the_values_changed_in_between() {
    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(d.path(), &[]));
    tick(&mut h, "Emissive");
    h.state_mut()
        .set_json_value(SET, "emissive_scale", Some(json!(2.0)));
    h.run();
    tick(&mut h, "Emissive");
    assert_eq!(stored(h.state(), "emissive"), None, "off");
    tick(&mut h, "Emissive");
    let m = h.state();
    assert_eq!(stored(m, "emissive_scale"), Some(json!(2.0)));
    assert_eq!(written(m)["emissive_scale"], json!(2.0));
}

#[test]
fn choosing_a_subsurface_mode_writes_a_white_colour_and_opacity_1() {
    for mode in ["Standard", "Foliage"] {
        let d = tempfile::tempdir().unwrap();
        let mut h = panel(model(d.path(), &[]));
        // The group is closed while subsurface is off.
        h.get_by_label("Subsurface").click();
        h.run();
        h.query_all_by_role(Role::ComboBox)
            .find(|n| n.value().as_deref() == Some("Off"))
            .expect("the Subsurface mode combo reads Off")
            .click();
        h.run();
        h.query_all_by_label(mode)
            .find(|n| n.accesskit_node().role() != Role::Label)
            .unwrap()
            .click();
        h.step();
        assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
        h.run();
        let m = h.state();
        assert_eq!(
            stored(m, "subsurface_color"),
            Some(json!([1.0, 1.0, 1.0])),
            "{mode}"
        );
        assert_eq!(stored(m, "subsurface_opacity"), Some(json!(1.0)), "{mode}");
        let e = written(m);
        assert_eq!(e["subsurface_color"], json!([1.0, 1.0, 1.0]), "{mode}");
        assert_eq!(e["subsurface_opacity"], json!(1.0), "{mode}");
    }
}

#[test]
fn the_json_editor_plus_menu_brings_the_same_values() {
    // Adding the Emissive switch fills its colour and scale.
    let d = tempfile::tempdir().unwrap();
    let mut h = editor(d.path(), &[]);
    h.get_by_label("+ key").click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Emissive").click();
    h.step();
    assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
    h.run();
    let m = h.state();
    assert_eq!(stored(m, "emissive"), Some(json!(true)));
    assert_eq!(written(m)["emissive_color"], json!([1.0, 1.0, 1.0, 1.0]));
    assert_eq!(written(m)["emissive_scale"], json!(1.0));

    // A number added on its own starts where it does something, not at 0.
    for (label, key, start) in [
        ("Subsurface opacity", "subsurface_opacity", 1.0),
        ("UV scale", "uv_scale", 1.0),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut h = editor(d.path(), &[("subsurface", json!(true))]);
        h.get_by_label("+ key").click();
        h.run();
        h.get_by_role_and_label(Role::Button, label).click();
        h.step();
        assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
        h.run();
        assert_eq!(stored(h.state(), key), Some(json!(start)), "{key}");
    }
}

/// The CS PBR card's texture-set ticks for subsurface and fuzz start visible; the subsurface values reach the
/// PGPatcher entry through the block (design §5.1).
#[test]
fn texture_set_ticks_start_subsurface_and_fuzz_visible() {
    let d = tempfile::tempdir().unwrap();
    // Subsurface on (set literally, so nothing is filled) so the entry writes the subsurface group.
    let mut m = model(d.path(), &[("subsurface", json!(true))]);
    // An explicit PBR shader keeps the set out of PBR Landscape, whose card hides the subsurface and fuzz rows.
    m.set_shader(SET, Some(engine::shader::Shader::Pbr));
    m.add_cs_block(SET, Kind::Txst);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(stored(&m, "subsurface_color"), None);
    let mut h = harness(m, |ui, m| {
        let v = sdc_gui::model::sets::set_views(m)
            .into_iter()
            .find(|v| v.id == SET)
            .unwrap();
        sdc_gui::ui::cs_pbr::section(ui, m, &v);
    });
    h.get_by_label(sdc_gui::ui::cs_pbr::SECTION).click();
    h.run();
    for (field, want) in [
        ("subsurfaceColor", json!([1.0, 1.0, 1.0])),
        ("subsurfaceOpacity", json!(1.0)),
        ("fuzzColor", json!([0.08, 0.08, 0.08])),
        ("fuzzWeight", json!(1.0)),
    ] {
        tick(&mut h, field_label(field));
        let b = h.state().cs_block(SET, Kind::Txst).unwrap();
        assert_eq!(b.values.get(field), Some(&want), "{field}");
        let text = sdc_gui::model::cs_pbr_export::to_text(Kind::Txst, &b.values);
        let file: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(file[field], want, "{field} in {text}");
    }
    let e = written(h.state());
    assert_eq!(e["subsurface_color"], json!([1.0, 1.0, 1.0]));
    assert_eq!(e["subsurface_opacity"], json!(1.0));
}
