//! The coat settings sit under the Multilayer checkbox (DECISIONS AJ1-AJ6) and every colour key has the colour field.
use crate::support;
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use sdc_gui::model::AppModel;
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

fn panel(m: AppModel) -> Harness<'static, AppModel> {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(700.0, 1100.0))
        .build_ui_state(
            |ui, m: &mut AppModel| sdc_gui::ui::pgp_fields::panel(ui, m, SET),
            m,
        );
    h.run();
    h
}

fn stored(h: &Harness<'static, AppModel>, key: &str) -> Option<Value> {
    h.state()
        .sets_doc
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

const INPUT: eframe::egui::accesskit::Role = eframe::egui::accesskit::Role::TextInput;

fn hex_box(h: &Harness<'static, AppModel>, shown: &str) -> bool {
    h.query_all_by_role(INPUT)
        .any(|n| n.value().as_deref() == Some(shown))
}

#[test]
fn the_coat_group_shows_under_multilayer_and_not_in_advanced() {
    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(d.path(), &[("multilayer", json!(true))]));
    for l in ["Coat", "Coat colour"] {
        h.get_by_label(l);
    }
    // egui 0.37: the row's Label and its box are both named "Inner UV scale"; the box is the field.
    widget(&h, Role::SpinButton, "Inner UV scale");
    h.get_by_label("Advanced TruePBR settings").click();
    h.run();
    assert_eq!(h.get_all_by_label("Coat colour").count(), 1);
    assert_eq!(
        h.get_all_by_role_and_label(Role::SpinButton, "Inner UV scale")
            .count(),
        1
    );
    assert_eq!(h.get_all_by_label("Coat").count(), 1);
}

#[test]
fn the_coat_group_keeps_its_values_while_multilayer_is_off() {
    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(
        d.path(),
        &[
            ("multilayer", json!(true)),
            (
                "coat_color",
                json!([10.0 / 255.0, 20.0 / 255.0, 30.0 / 255.0]),
            ),
            ("inner_uv_scale", json!(2.0)),
        ],
    ));
    h.get_by_label("Multilayer (coat)").click();
    h.run();
    // Note FM33: with values stored Coat stays listed, open, with the "kept, not used" line and its rows.
    h.get_by_label("Coat colour");
    widget(&h, Role::SpinButton, "Inner UV scale");
    h.get_by_label("Coat");
    h.get_by_label("kept, not used");
    assert_eq!(
        stored(&h, "coat_color"),
        Some(json!([10.0 / 255.0, 20.0 / 255.0, 30.0 / 255.0]))
    );
    assert_eq!(stored(&h, "inner_uv_scale"), Some(json!(2.0)));
    h.get_by_label("Multilayer (coat)").click();
    h.run();
    assert!(h.query_by_label("kept, not used").is_none());
    h.get_by_label("Coat colour");
}

#[test]
fn coat_colour_has_a_hex_box_and_a_commit_is_one_undo_step() {
    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(
        d.path(),
        &[
            (
                "coat_color",
                json!([10.0 / 255.0, 20.0 / 255.0, 30.0 / 255.0]),
            ),
            ("multilayer", json!(true)),
        ],
    ));
    assert!(hex_box(&h, "#0A141E"));
    h.query_all_by_role(INPUT)
        .find(|n| n.value().as_deref() == Some("#0A141E"))
        .unwrap()
        .focus();
    h.run();
    h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, eframe::egui::Key::A);
    h.run();
    h.query_all_by_role(INPUT)
        .find(|n| n.value().as_deref() == Some("#0A141E"))
        .unwrap()
        .type_text("#1A2B3C");
    h.run();
    h.key_press(eframe::egui::Key::Enter);
    h.run();
    h.run();
    // AG133: a hex commit stores 0-1 floats.
    assert_eq!(
        stored(&h, "coat_color"),
        Some(json!([26.0 / 255.0, 43.0 / 255.0, 60.0 / 255.0]))
    );
    h.state_mut().undo();
    assert_eq!(
        stored(&h, "coat_color"),
        Some(json!([10.0 / 255.0, 20.0 / 255.0, 30.0 / 255.0]))
    );
}

#[test]
fn every_colour_key_gets_the_colour_field() {
    for (on, key, rgb, shown) in [
        ("emissive", "emissive_color", 0x0A141E, "#0A141E"),
        ("subsurface", "subsurface_color", 0x010203, "#010203"),
        ("multilayer", "coat_color", 0x040506, "#040506"),
        ("fuzz_on", "fuzz.color", 0x070809, "#070809"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let [_, r, g, b] = u32::to_be_bytes(rgb).map(|c| f64::from(c) / 255.0);
        let h = panel(model(
            d.path(),
            &[(on, json!(true)), (key, json!([r, g, b]))],
        ));
        assert!(hex_box(&h, shown), "{key} has a hex box");
    }
}

#[test]
fn a_cnr_member_shows_multilayer_auto_and_unticking_stores_an_explicit_off() {
    let d = tempfile::tempdir().unwrap();
    mod_folder(d.path());
    image::ImageBuffer::from_fn(64, 64, |_, _| image::Rgb([128u8, 128, 255]))
        .save(d.path().join("textures/landscape/rock01_cnr.png"))
        .unwrap();
    let mut h = panel(model(d.path(), &[]));
    h.get_by_label("Coat colour");
    assert!(h.query_all_by_label("(auto)").count() >= 2);
    assert_eq!(stored(&h, "multilayer"), None, "nothing is stored");
    h.get_by_label("Multilayer (coat)").click();
    h.run();
    assert_eq!(stored(&h, "multilayer"), Some(json!(false)));
    assert!(h.query_by_label("Coat colour").is_none());
}

/// The swatch beside the hex box that shows `shown`.
fn swatch_left_of(h: &Harness<'static, AppModel>, shown: &str) -> eframe::egui::Pos2 {
    use egui_kittest::kittest::by;
    let hex = h
        .query_all_by_role(INPUT)
        .find(|n| n.value().as_deref() == Some(shown))
        .expect("the hex box")
        .rect();
    h.query_all(by().predicate(|n| n.bounding_box().is_some()))
        .map(|n| n.rect())
        .filter(|r| {
            r.max.x <= hex.min.x + 0.5 && r.center().y > hex.min.y && r.center().y < hex.max.y
        })
        .max_by(|a, b| a.max.x.total_cmp(&b.max.x))
        .expect("the swatch")
        .center()
}

fn click_at(h: &mut Harness<'static, AppModel>, p: eframe::egui::Pos2) {
    for pressed in [true, false] {
        h.input_mut()
            .events
            .push(eframe::egui::Event::PointerButton {
                pos: p,
                button: eframe::egui::PointerButton::Primary,
                pressed,
                modifiers: eframe::egui::Modifiers::NONE,
            });
    }
    h.run();
}

/// AG133: 1.25 shows as 1.250, the hex box shows it clamped (#FFFFFF), and neither showing nor opening and closing the
/// picker changes what is stored; the writer writes 1.25.
#[test]
fn a_channel_above_one_shows_round_trips_and_survives_the_picker() {
    let d = tempfile::tempdir().unwrap();
    let c = json!([1.25, 1.25, 1.25]);
    let mut h = panel(model(
        d.path(),
        &[("fuzz_on", json!(true)), ("fuzz.color", c.clone())],
    ));
    assert!(
        h.query_all_by_role(eframe::egui::accesskit::Role::SpinButton)
            .any(|n| n.value().as_deref() == Some("1.250")),
        "the R box shows 1.250"
    );
    assert!(hex_box(&h, "#FFFFFF"), "the hex box is clamped for display");
    let swatch = swatch_left_of(&h, "#FFFFFF");
    click_at(&mut h, swatch);
    assert!(
        eframe::egui::Popup::is_any_open(&h.ctx),
        "the colour square opened"
    );
    h.key_press(eframe::egui::Key::Escape);
    h.run();
    click_at(&mut h, eframe::egui::pos2(690.0, 1090.0));
    assert_eq!(
        stored(&h, "fuzz.color"),
        Some(c),
        "the picker did not clobber 1.25"
    );
    let e = sdc_gui::model::pbr_export::json_entries(h.state())
        .into_iter()
        .find(|(v, _)| v.id == SET)
        .unwrap()
        .1;
    let v = sdc_gui::pgp::writer::document(&[e]).to_value();
    assert_eq!(v["entries"][0]["fuzz"]["color"], json!([1.25, 1.25, 1.25]));
}

/// AG133: Fuzz on with no colour shows the 0.08 default (#141414) and stores nothing until edited.
#[test]
fn fuzz_starts_from_its_default_colour_and_weight() {
    let d = tempfile::tempdir().unwrap();
    let h = panel(model(d.path(), &[("fuzz_on", json!(true))]));
    assert!(hex_box(&h, "#141414"), "0.08 shows as #141414");
    assert!(h
        .query_all_by_role(eframe::egui::accesskit::Role::SpinButton)
        .any(|n| n.value().as_deref() == Some("0.080")));
    assert_eq!(stored(&h, "fuzz.color"), None);
}

/// Note SS1: a colour typed as whole numbers reads as written and is saved back as typed.
#[test]
fn a_whole_number_colour_saves_back_as_typed() {
    let d = tempfile::tempdir().unwrap();
    let mut m = model(
        d.path(),
        &[("fuzz_on", json!(true)), ("fuzz.color", json!([1, 1, 1]))],
    );
    m.save().unwrap();
    let root = m.root.clone().unwrap();
    let mut again = AppModel::new(sdc_gui::settings::GuiSettings::default(), None, session());
    again.open_folder(root);
    assert!(again.wait_idle(std::time::Duration::from_secs(60)));
    let h = panel(again);
    assert_eq!(stored(&h, "fuzz.color"), Some(json!([1, 1, 1])));
    assert!(hex_box(&h, "#FFFFFF"));
}

/// AG133: a float colour is saved as floats and reads back the same.
#[test]
fn a_float_colour_round_trips_through_save_and_reopen() {
    use sdc_gui::pgp::settings::rgb_of;
    for c in [[1.0, 1.0, 1.0], [1.25, 1.25, 1.25]] {
        let d = tempfile::tempdir().unwrap();
        let mut m = model(
            d.path(),
            &[("fuzz_on", json!(true)), ("fuzz.color", json!(c))],
        );
        m.save().unwrap();
        let root = m.root.clone().unwrap();
        let mut again = AppModel::new(sdc_gui::settings::GuiSettings::default(), None, session());
        again.open_folder(root);
        assert!(again.wait_idle(std::time::Duration::from_secs(60)));
        let h = panel(again);
        let v = stored(&h, "fuzz.color").expect("stored");
        assert_eq!(rgb_of(&v), Some(c), "{v}");
    }
}

/// Note NW10: the entry's JSON for `settings`, and the notes the export's `finish` makes for it. The entry is one
/// `finish` publishes (no dependency holds it back), as that of a set outside the run whose DDS are on disk is.
fn entry_json(settings: &[(&str, Value)]) -> (Value, Vec<String>) {
    let settings: sdc_gui::pgp::settings::Settings = settings
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    let e = sdc_gui::pgp::writer::EntryInput {
        settings,
        ..Default::default()
    };
    let d = tempfile::tempdir().unwrap();
    let p = sdc_gui::model::pbr_export::PendingJson {
        root: d.path().to_path_buf(),
        path: d.path().join("PBRNIFPatcher").join("x.json"),
        entries: vec![("the_set".to_string(), vec![], e.clone())],
        copies: vec![],
        leaves_sets_out: true,
        held: vec![],
        outside: Default::default(),
    };
    let mut fin = sdc_gui::model::export::Finishing::default();
    sdc_gui::model::pbr_export::finish(&p, &[], None, None, &mut fin);
    let mut notes = fin.notes;
    notes.retain(|w| w.contains("not a colour"));
    (sdc_gui::pgp::writer::entry_node(&e).to_value(), notes)
}

/// A colour that is not three numbers writes nothing, in the `fuzz` object as at the top level, and the export names
/// its key once. Catches the `fuzz` arm falling back to the default for a present colour (old behaviour).
#[test]
fn a_malformed_colour_writes_nothing_and_the_export_names_it() {
    let (v, w) = entry_json(&[("fuzz_on", json!(true)), ("fuzz.color", json!("red"))]);
    assert!(v["fuzz"].get("color").is_none(), "{v}");
    assert!(v["fuzz"].get("weight").is_some(), "{v}");
    assert!(w.len() == 1 && w[0].contains("fuzz.color"), "{w:?}");
    assert!(w[0].starts_with("the_set: "), "{w:?}");
    let (v, w) = entry_json(&[("multilayer", json!(true)), ("coat_color", json!([1, 1]))]);
    assert!(v.get("coat_color").is_none(), "{v}");
    assert!(w.len() == 1 && w[0].contains("coat_color"), "{w:?}");
}

/// A colour with a channel that is not a number is malformed, not black with a hole; a colour written as a TOML table
/// reaches the writer as `<key>.<child>` settings and is malformed too, never unset. Catches `rgb_of`'s 0.0 for a
/// text channel and the table reading as an unset key.
#[test]
fn a_text_channel_or_a_table_colour_is_malformed() {
    let (v, w) = entry_json(&[
        ("fuzz_on", json!(true)),
        ("fuzz.color", json!([0.2, "red", 0.4])),
    ]);
    assert!(v["fuzz"].get("color").is_none(), "{v}");
    assert!(w.len() == 1 && w[0].contains("fuzz.color"), "{w:?}");
    let (v, w) = entry_json(&[("fuzz_on", json!(true)), ("fuzz.color.r", json!(1))]);
    assert!(v["fuzz"].get("color").is_none(), "{v}");
    assert!(w.len() == 1 && w[0].contains("fuzz.color"), "{w:?}");
    let (v, w) = entry_json(&[
        ("multilayer", json!(true)),
        ("coat_color", json!([0.2, null, 0.4])),
    ]);
    assert!(v.get("coat_color").is_none(), "{v}");
    assert!(w.len() == 1 && w[0].contains("coat_color"), "{w:?}");
}

/// Pins: a good colour and an unset one are unchanged, and neither is named.
#[test]
fn a_good_or_unset_fuzz_colour_still_writes_and_is_not_named() {
    let (v, w) = entry_json(&[
        ("fuzz_on", json!(true)),
        ("fuzz.color", json!([0.0275, 0.0314, 0.0353])),
    ]);
    assert_eq!(v["fuzz"]["color"], json!([0.0275, 0.0314, 0.0353]));
    assert!(w.is_empty(), "{w:?}");
    let (v, w) = entry_json(&[("fuzz_on", json!(true))]);
    assert_eq!(v["fuzz"]["color"], json!([0.08, 0.08, 0.08]));
    assert!(w.is_empty(), "{w:?}");
}
