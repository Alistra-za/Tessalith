//! Note NA: a PBR feature switched on starts with values that make it show. Emissive and Subsurface fill their colour
//! and strength when those are unset or zero (a value the user set stays); the JSON editor's + menu starts a number
//! where it does something; the CS PBR texture-set ticks start subsurface and fuzz visible. Each test checks the
//! stored settings and the JSON the export writes.
use crate::support;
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
/// Settings written literally before a test acts.
type Edits<'a> = &'a [(&'a str, Value)];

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

#[test]
fn a_texture_block_on_the_second_entry_mirrors_the_first() {
    let d = tempfile::tempdir().unwrap();
    let mut m = model(d.path(), &[("subsurface", json!(true))]);
    m.set_shader(SET, Some(engine::shader::Shader::Pbr.into()));
    m.add_cs_block(SET, Kind::Txst);
    m.set_cs_edids(SET, Kind::Txst, &["RockTXST".to_string()]);
    m.set_cs_statics(SET, sdc_gui::model::cs_pbr::Statics::Always);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.save().unwrap();
    let path = m.sets_doc.as_ref().unwrap().path().to_owned();
    let text = std::fs::read_to_string(&path).unwrap();
    let first = format!("[[sets]]\nid = \"{SET}\"\nsubsurface = true\n\n[[sets]]");
    std::fs::write(&path, text.replacen("[[sets]]", &first, 1)).unwrap();
    m.reload_documents();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let entries = m.sets_doc.as_ref().unwrap().entries();
    assert_eq!(entries.iter().filter(|e| e.id == SET).count(), 2);
    let p = sdc_gui::model::cs_pbr_export::prepare(&m).unwrap();
    let (_, text) = p
        .files
        .iter()
        .find(|(p, _)| p.ends_with("RockTXST.json"))
        .unwrap();
    let file: Value = serde_json::from_str(text).unwrap();
    assert_eq!(file["subsurfaceColor"], json!([1.0, 1.0, 1.0]));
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

/// NS13: the multilayer tick replaces a coat stored dead (strength 0, black colour) in one undo step; a roughness of 0
/// is a mirror coat and stays, and a strength the user set stays.
#[test]
fn ticking_multilayer_replaces_a_dead_coat() {
    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(
        d.path(),
        &[
            ("coat_strength", json!(0.0)),
            ("coat_color", json!([0.0, 0.0, 0.0])),
            ("coat_roughness", json!(0.0)),
        ],
    ));
    let steps = h.state().history.undo.len();
    tick(&mut h, "Multilayer (coat)");
    let m = h.state();
    assert_eq!(stored(m, "coat_strength"), Some(json!(1.0)));
    assert_eq!(stored(m, "coat_color"), Some(json!([1.0, 1.0, 1.0])));
    assert_eq!(
        stored(m, "coat_roughness"),
        Some(json!(0.0)),
        "a mirror coat"
    );
    assert_eq!(stored(m, "coat_specular_level"), Some(json!(0.04)));
    assert_eq!(m.history.undo.len(), steps + 1, "one undo step");
    h.state_mut().undo();
    let m = h.state();
    assert_eq!(stored(m, "coat_strength"), Some(json!(0.0)));
    assert_eq!(stored(m, "coat_color"), Some(json!([0.0, 0.0, 0.0])));
    assert_eq!(stored(m, "coat_specular_level"), None);

    assert_eq!(stored(m, "multilayer"), None, "undo turns the switch off");

    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(d.path(), &[("coat_strength", json!(0.5))]));
    tick(&mut h, "Multilayer (coat)");
    assert_eq!(stored(h.state(), "coat_strength"), Some(json!(0.5)));
    assert_eq!(stored(h.state(), "multilayer"), Some(json!(true)));

    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(d.path(), &[("coat_specular_level", json!(0.0))]));
    tick(&mut h, "Multilayer (coat)");
    assert_eq!(
        stored(h.state(), "coat_specular_level"),
        Some(json!(0.0)),
        "zero specular is a value"
    );
}

/// NS13 fix 1: a companion the TOML holds as a table (read as dotted child keys, so it looks absent) is never
/// replaced by a switch: its text is unchanged, the other companions fill, and one Undo restores all.
#[test]
fn a_switch_never_replaces_a_table_valued_companion() {
    let cases = [
        ("Multilayer (coat)", "coat_color", "coat_strength"),
        ("Multilayer (coat)", "coat_strength", "coat_color"),
        ("Emissive", "emissive_color", "emissive_scale"),
    ];
    for (label, held, filled) in cases {
        let d = tempfile::tempdir().unwrap();
        let mut m = model(d.path(), &[]);
        let table = if held.ends_with("color") {
            "{ r = 0.2, g = 0.3, b = 0.4 }"
        } else {
            "{ x = 0.5 }"
        };
        std::fs::write(
            d.path().join("sdc-project.toml"),
            format!("[[sets]]\nid = \"{SET}\"\n{held} = {table}\n"),
        )
        .unwrap();
        m.sets_doc = Some(sdc_gui::sets_doc::SetsDoc::open(d.path()));
        assert!(!m.sets_doc.as_ref().unwrap().path_open(SET, held));
        let text = |m: &AppModel| m.sets_doc.as_ref().unwrap().text();
        let before = text(&m);
        assert!(before.contains(table), "{held} is stored as a table");
        let mut h = panel(m);
        let steps = h.state().history.undo.len();
        tick(&mut h, label);
        assert!(text(h.state()).contains(table), "{held} text unchanged");
        assert!(stored(h.state(), filled).is_some(), "{filled} filled");
        assert_eq!(h.state().history.undo.len(), steps + 1, "one undo step");
        h.state_mut().undo();
        assert_eq!(text(h.state()), before, "{held} after undo");
        assert_eq!(stored(h.state(), filled), None, "undo takes {filled} back");
    }
}

/// NS13 fix 2: a value the reader turns into null (a non-finite float) or that a texture-set block hides (a flat
/// string beside the block) is the user's: the tick keeps its TOML text, in the model and in the saved file.
#[test]
fn a_switch_keeps_a_non_finite_or_block_hidden_companion() {
    // (switch, TOML under the set's id, the line that must survive, a companion that still fills)
    let cases = [
        (
            "Emissive",
            "emissive_scale = nan\n",
            "emissive_scale = nan",
            "emissive_color",
        ),
        (
            "Multilayer (coat)",
            "coat_roughness = inf\n",
            "coat_roughness = inf",
            "coat_strength",
        ),
        (
            "Multilayer (coat)",
            "coat_strength = \"custom\"\n\n[sets.cs_txst]\nedids = []\n",
            "coat_strength = \"custom\"",
            "coat_color",
        ),
    ];
    for (label, toml, keep, filled) in cases {
        let d = tempfile::tempdir().unwrap();
        let mut m = model(d.path(), &[]);
        let file = d.path().join("sdc-project.toml");
        std::fs::write(&file, format!("[[sets]]\nid = \"{SET}\"\n{toml}")).unwrap();
        m.sets_doc = Some(sdc_gui::sets_doc::SetsDoc::open(d.path()));
        let mut h = panel(m);
        tick(&mut h, label);
        let text = h.state().sets_doc.as_ref().unwrap().text();
        assert!(text.contains(keep), "{keep} kept in the model:\n{text}");
        assert!(stored(h.state(), filled).is_some(), "{filled} filled");
        h.state_mut().save().unwrap();
        let saved = std::fs::read_to_string(&file).unwrap();
        assert!(saved.contains(keep), "{keep} kept in the file:\n{saved}");
    }
}

/// NS13: a flat dead zero beside a texture-set block is hidden from the settings, so it is an ordinary dead zero: the
/// tick writes the block's `coatStrength` and drops the flat key (the block is the single source, design 5.1).
#[test]
fn a_flat_dead_zero_beside_a_block_is_filled_into_the_block() {
    let d = tempfile::tempdir().unwrap();
    let mut m = model(d.path(), &[]);
    let file = d.path().join("sdc-project.toml");
    std::fs::write(
        &file,
        format!("[[sets]]\nid = \"{SET}\"\ncoat_strength = 0\n\n[sets.cs_txst]\nedids = []\n"),
    )
    .unwrap();
    m.sets_doc = Some(sdc_gui::sets_doc::SetsDoc::open(d.path()));
    let mut h = panel(m);
    tick(&mut h, "Multilayer (coat)");
    let text = h.state().sets_doc.as_ref().unwrap().text();
    assert!(text.contains("coatStrength = 1.0"), "{text}");
    assert!(!text.contains("coat_strength"), "{text}");
}

/// NS13 fix 3: a live flat value beside a texture-set block that lacks the mapped field is hidden from the settings
/// but is the user's: the tick keeps it, in the model and in the saved file. Zero roughness is a value.
#[test]
fn a_switch_keeps_a_live_value_a_block_hides() {
    for keep in [
        "coat_strength = 0.5",
        "coat_roughness = 0",
        "coat_color = [0.2, 0.1, 0.0]",
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = model(d.path(), &[]);
        let file = d.path().join("sdc-project.toml");
        std::fs::write(
            &file,
            format!("[[sets]]\nid = \"{SET}\"\n{keep}\n\n[sets.cs_txst]\nedids = []\n"),
        )
        .unwrap();
        m.sets_doc = Some(sdc_gui::sets_doc::SetsDoc::open(d.path()));
        let mut h = panel(m);
        tick(&mut h, "Multilayer (coat)");
        let text = h.state().sets_doc.as_ref().unwrap().text();
        assert!(text.contains(keep), "{keep} kept in the model:\n{text}");
        h.state_mut().save().unwrap();
        let saved = std::fs::read_to_string(&file).unwrap();
        assert!(saved.contains(keep), "{keep} kept in the file:\n{saved}");
    }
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
        // Foliage is picked in Type from a Standard stored without its companions, so the pick itself must fill them.
        let start: &[(&str, Value)] = match mode {
            "Foliage" => &[("subsurface", json!(true))],
            _ => &[],
        };
        let mut h = panel(model(d.path(), start));
        if mode == "Standard" {
            tick(&mut h, "Subsurface");
        } else {
            assert_eq!(stored(h.state(), "subsurface_color"), None);
            assert_eq!(stored(h.state(), "subsurface_opacity"), None);
            h.get_by_role_and_label(Role::ComboBox, "Subsurface type")
                .click();
            h.run();
            h.query_all_by_label(mode)
                .find(|n| n.accesskit_node().role() != Role::Label)
                .unwrap()
                .click();
            h.step();
            assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
            h.run();
        }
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
    // Adding the Emissive switch fills its colour and scale: the stored values (the writer would write the same
    // defaults with nothing stored), and a stored zero scale is replaced.
    let d = tempfile::tempdir().unwrap();
    let mut h = editor(d.path(), &[("emissive_scale", json!(0.0))]);
    h.get_by_label("+ key").click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Emissive").click();
    h.step();
    assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
    h.run();
    let m = h.state();
    assert_eq!(stored(m, "emissive"), Some(json!(true)));
    assert_eq!(stored(m, "emissive_color"), Some(json!([1.0, 1.0, 1.0])));
    assert_eq!(stored(m, "emissive_scale"), Some(json!(1.0)));
    assert_eq!(written(m)["emissive_color"], json!([1.0, 1.0, 1.0, 1.0]));
    assert_eq!(written(m)["emissive_scale"], json!(1.0));

    // Adding either Subsurface switch fills its colour and opacity, a stored zero opacity included.
    for label in ["Subsurface", "Foliage subsurface"] {
        let d = tempfile::tempdir().unwrap();
        let mut h = editor(d.path(), &[("subsurface_opacity", json!(0.0))]);
        add_key(&mut h, label);
        let m = h.state();
        assert_eq!(
            stored(m, "subsurface_color"),
            Some(json!([1.0, 1.0, 1.0])),
            "{label}"
        );
        assert_eq!(stored(m, "subsurface_opacity"), Some(json!(1.0)), "{label}");
        let e = written(h.state());
        assert_eq!(e["subsurface_color"], json!([1.0, 1.0, 1.0]), "{label}");
        assert_eq!(e["subsurface_opacity"], json!(1.0), "{label}");
    }

    // A number added on its own starts where it does something, not at 0. Each key's feature is switched on first
    // (literally, so nothing is filled), so the entry writes it. The start values are written out here, so changing
    // one in production fails its case.
    let cases: [(&str, &str, Edits, f64); 8] = [
        ("Smooth angle", "smooth_angle", &[], 75.0),
        ("Auto UV", "auto_uv", &[], 1.0),
        ("UV scale", "uv_scale", &[], 1.0),
        (
            "Emissive scale",
            "emissive_scale",
            &[("emissive", json!(true))],
            1.0,
        ),
        (
            "Subsurface opacity",
            "subsurface_opacity",
            &[("subsurface", json!(true))],
            1.0,
        ),
        (
            "Coat specular level",
            "coat_specular_level",
            &[("multilayer", json!(true))],
            0.04,
        ),
        (
            "Coat strength",
            "coat_strength",
            &[("multilayer", json!(true))],
            1.0,
        ),
        (
            "Inner UV scale",
            "inner_uv_scale",
            &[("multilayer", json!(true))],
            1.0,
        ),
    ];
    for (k, _) in sdc_gui::pgp::settings::START_NUMBERS {
        assert!(cases.iter().any(|c| c.1 == k), "{k} is checked");
    }
    for (label, key, on, want) in cases {
        let d = tempfile::tempdir().unwrap();
        let mut h = editor(d.path(), on);
        add_key(&mut h, label);
        assert_eq!(stored(h.state(), key), Some(json!(want)), "{key}");
        assert_eq!(written(h.state())[key], json!(want), "{key} written");
    }
}

/// The JSON editor's pill of a switch stored off: ticking it fills, as the card does. The colour and scale are stored
/// as zero, which only the click replaces (the writer writes a stored zero as it is).
#[test]
fn the_json_editor_pill_brings_the_same_values() {
    let d = tempfile::tempdir().unwrap();
    let mut h = editor(
        d.path(),
        &[
            ("emissive", json!(false)),
            ("emissive_color", json!([0.0, 0.0, 0.0])),
            ("emissive_scale", json!(0.0)),
        ],
    );
    tick(&mut h, "Emissive");
    let m = h.state();
    assert_eq!(stored(m, "emissive_color"), Some(json!([1.0, 1.0, 1.0])));
    assert_eq!(stored(m, "emissive_scale"), Some(json!(1.0)));
    let e = written(h.state());
    assert_eq!(e["emissive"], json!(true));
    assert_eq!(e["emissive_color"], json!([1.0, 1.0, 1.0, 1.0]));
    assert_eq!(e["emissive_scale"], json!(1.0));
}

/// Which stored values count as unset or dead (NA2); anything else stays.
#[test]
fn only_an_unset_null_or_zero_companion_is_filled() {
    use sdc_gui::pgp::settings::{enable_fills, Settings};
    let on = [("emissive".to_string(), Some(json!(true)))];
    let fills = |colour: Value, scale: Value| {
        let mut own = Settings::new();
        own.insert("emissive_color".into(), colour);
        own.insert("emissive_scale".into(), scale);
        enable_fills(&on, &own, &[])
            .into_iter()
            .map(|(k, _)| k)
            .collect::<Vec<_>>()
    };
    let both = vec!["emissive_color".to_string(), "emissive_scale".to_string()];
    assert_eq!(fills(Value::Null, Value::Null), both, "null");
    assert_eq!(
        fills(json!([0, 0, 0]), json!(0)),
        both,
        "a legacy 0-255 black and an integer 0"
    );
    assert_eq!(
        fills(json!([0.0, 0.0, 0.0, 0.0]), json!(0.0)),
        both,
        "four zero channels"
    );
    assert!(
        fills(json!([0.0, 0.0, 0.1]), json!(0.5)).is_empty(),
        "set values"
    );
    assert!(
        fills(json!("red"), json!("x")).is_empty(),
        "an invalid value is the user's"
    );
    // No switch turned on, or the switch turned off: nothing.
    assert!(enable_fills(
        &[("emissive".into(), Some(json!(false)))],
        &Settings::new(),
        &[]
    )
    .is_empty());
    assert!(enable_fills(
        &[("parallax".into(), Some(json!(true)))],
        &Settings::new(),
        &[]
    )
    .is_empty());
    // A companion the same edits set is not filled over.
    let mine = [
        ("emissive".to_string(), Some(json!(true))),
        ("emissive_scale".to_string(), Some(json!(2.0))),
    ];
    let got = enable_fills(&mine, &Settings::new(), &[]);
    assert_eq!(
        got,
        vec![("emissive_color".to_string(), Some(json!([1.0, 1.0, 1.0])))]
    );
}

/// NA2: a colour with a channel that is not a number is not black: a click keeps it (it read as 0 and was replaced).
#[test]
fn a_colour_with_a_non_number_channel_is_not_black() {
    use sdc_gui::pgp::settings::{enable_fills, Settings};
    let on = [("emissive".to_string(), Some(json!(true)))];
    let mut own = Settings::new();
    own.insert("emissive_color".into(), json!(["red", 0, 0]));
    own.insert("emissive_scale".into(), json!(2.0));
    assert!(enable_fills(&on, &own, &[]).is_empty());
    own.insert("emissive_color".into(), json!([0.0, 0.0, "x"]));
    assert!(enable_fills(&on, &own, &[]).is_empty());
}

/// NA2: a value of the wrong kind for its key is the user's, whatever it holds: an array of zeros where a number
/// belongs is not a zero scale.
#[test]
fn a_wrong_kind_companion_is_not_dead() {
    use sdc_gui::pgp::settings::{enable_fills, Settings};
    let on = [("emissive".to_string(), Some(json!(true)))];
    let mut own = Settings::new();
    own.insert("emissive_scale".into(), json!([0, 0, 0]));
    own.insert("emissive_color".into(), json!(0));
    assert!(enable_fills(&on, &own, &[]).is_empty());
}

/// NA2: a texture-set row whose value has the wrong type reads as set (ticked), and a click on it only clears it:
/// the tick never writes the start value over it.
#[test]
fn a_wrong_type_texture_set_row_reads_as_set_and_a_click_keeps_it_out_of_the_way() {
    let d = tempfile::tempdir().unwrap();
    let mut m = model(d.path(), &[]);
    m.set_shader(SET, Some(engine::shader::Shader::Pbr.into()));
    m.add_cs_block(SET, Kind::Txst);
    m.set_cs_value(SET, Kind::Txst, "subsurfaceOpacity", Some(json!("half")));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let mut h = harness(m, |ui, m| {
        let views = sdc_gui::model::sets::views(m);
        let v = views.iter().find(|v| v.id == SET).expect("the set");
        sdc_gui::ui::cs_pbr::section(ui, m, v);
    });
    h.get_by_label(sdc_gui::ui::cs_pbr::SECTION).click();
    h.run();
    let row = |h: &Harness<'static, AppModel>| {
        h.get_by_role_and_label(Role::CheckBox, field_label("subsurfaceOpacity"))
            .accesskit_node()
            .toggled()
    };
    assert_eq!(
        row(&h),
        Some(egui::accesskit::Toggled::True),
        "reads as set"
    );
    tick(&mut h, field_label("subsurfaceOpacity"));
    let b = h.state().cs_block(SET, Kind::Txst).unwrap();
    assert_eq!(b.values.get("subsurfaceOpacity"), None, "nothing written");
}

/// NA2: a texture-set value of the wrong type is not in the set's settings (the block reports it), yet it is the
/// user's: choosing Subsurface fills the colour and leaves the opacity as it is.
#[test]
fn a_click_keeps_a_wrong_type_texture_set_value() {
    let d = tempfile::tempdir().unwrap();
    let mut m = model(d.path(), &[]);
    m.set_shader(SET, Some(engine::shader::Shader::Pbr.into()));
    m.add_cs_block(SET, Kind::Txst);
    m.set_cs_value(SET, Kind::Txst, "subsurfaceOpacity", Some(json!("half")));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.set_json_from_control(
        SET,
        vec![("subsurface".to_string(), Some(Value::Bool(true)))],
    );
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let b = m.cs_block(SET, Kind::Txst).unwrap();
    assert_eq!(b.bad, vec!["subsurfaceOpacity".to_string()], "still wrong");
    assert_eq!(b.values.get("subsurfaceOpacity"), None);
    assert_eq!(stored(&m, "subsurface_color"), Some(json!([1.0, 1.0, 1.0])));
}

fn add_key(h: &mut Harness<'static, AppModel>, label: &str) {
    h.get_by_label("+ key").click();
    h.run();
    h.get_by_role_and_label(Role::Button, label).click();
    h.step();
    assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
    h.run();
}

/// `G_SET`: a PBR set whose `_g` member turns emissive on by itself (AJ7), selected.
const G_SET: &str = "m/rock01";
fn with_a_g_member(dir: &std::path::Path) -> AppModel {
    use image::{ImageBuffer, Rgb};
    let r = dir.join("m");
    std::fs::create_dir_all(&r).unwrap();
    for (n, c) in [
        ("rock01.png", [90u8, 60, 30]),
        ("rock01_n.png", [128, 128, 255]),
        ("rock01_g.png", [200, 100, 0]),
    ] {
        ImageBuffer::from_fn(64, 64, |_, _| Rgb(c))
            .save(r.join(n))
            .unwrap();
    }
    let settings = sdc_gui::settings::GuiSettings {
        export_folder: Some(dir.join("export")),
        ..Default::default()
    };
    let mut m = AppModel::new(settings, None, session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(dir.to_path_buf());
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.decide(
        "m/rock01.png",
        sdc_gui::model::Answer::Subtype(Subtype::PbrAlbedo),
    );
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let key = m
        .sets
        .iter()
        .find(|s| s.key.ends_with(G_SET))
        .unwrap()
        .key
        .clone();
    m.select_set(&key);
    m
}

/// NA6 (owner): a `_g` member turns emissive on by itself (AJ7), and the entry writes the emissive defaults
/// ([1, 1, 1, 1] and 1) with no click. "Use the mesh's" on each leaves that key out, so PGPatcher keeps the mesh's.
#[test]
fn an_emissive_turned_on_by_a_g_member_writes_the_defaults_unless_the_mesh_is_asked_for() {
    let d = tempfile::tempdir().unwrap();
    let m = with_a_g_member(d.path());
    const ID: &str = G_SET;
    let entry = |m: &AppModel| {
        let e = sdc_gui::model::pbr_export::json_entries(m)
            .into_iter()
            .find(|(v, _)| v.id == ID)
            .expect("the set has an entry")
            .1;
        sdc_gui::pgp::writer::document(&[e]).to_value()["entries"][0].clone()
    };
    let e = entry(&m);
    assert_eq!(e["emissive"], json!(true), "on because the set has a _g");
    assert_eq!(e["emissive_color"], json!([1.0, 1.0, 1.0, 1.0]));
    assert_eq!(e["emissive_scale"], json!(1.0));
    let mut h = harness(m, |ui, m| pgp_fields::panel(ui, m, ID));
    for (button, key) in [
        ("Use the mesh's emissive colour", "emissive_color"),
        ("Use the mesh's emissive scale", "emissive_scale"),
    ] {
        h.get_by_role_and_label(Role::Button, button).click();
        h.step();
        assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
        h.run();
        let m = h.state();
        let stored = m
            .sets_doc
            .as_ref()
            .unwrap()
            .entries()
            .iter()
            .find(|e| e.id == ID)
            .and_then(|e| e.settings.get(key).cloned());
        assert_eq!(stored, Some(json!("mesh")), "{key}");
        assert_eq!(entry(m).get(key), None, "{key} is left out");
    }
    assert_eq!(entry(h.state())["emissive"], json!(true));
    h.get_by_label(pgp_fields::MESH_COLOUR);
    h.get_by_label(pgp_fields::MESH_NUMBER);
    // Emissive off and on again by hand: a stored "mesh" is the user's choice and stays.
    tick(&mut h, "Emissive");
    tick(&mut h, "Emissive");
    let e = entry(h.state());
    assert_eq!(e["emissive"], json!(true));
    assert_eq!(e.get("emissive_color"), None);
    assert_eq!(e.get("emissive_scale"), None);
}

/// NA6: only the emissive colour and scale read "mesh"; a text key holding that word is written as text.
#[test]
fn only_the_emissive_keys_read_the_mesh_marker() {
    let d = tempfile::tempdir().unwrap();
    let m = model(
        d.path(),
        &[("path_contains", json!("mesh")), ("emissive", json!(true))],
    );
    assert_eq!(written(&m)["path_contains"], json!("mesh"));
    assert_eq!(written(&m)["emissive_scale"], json!(1.0));
}

/// NA6: a key that asks for the mesh's value reads "the mesh's own colour" (no swatch) and is left out of the entry;
/// its reset brings the default back. NA4: an unset number with no default reads "not set" and steps from its start
/// value, not from 0.
#[test]
fn the_mesh_fallback_reads_as_the_meshs_own_and_reset_brings_the_default_back() {
    let d = tempfile::tempdir().unwrap();
    // Emissive on literally, so nothing is stored for the colour.
    let mut h = panel(model(d.path(), &[("emissive", json!(true))]));
    assert_eq!(stored(h.state(), "emissive_color"), None);
    h.get_by_label("Emissive colour colour");
    assert_eq!(
        written(h.state())["emissive_color"],
        json!([1.0, 1.0, 1.0, 1.0]),
        "unset writes the default"
    );
    h.get_by_role_and_label(Role::Button, "Use the mesh's emissive colour")
        .click();
    h.step();
    assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
    h.run();
    h.get_by_label(pgp_fields::MESH_COLOUR);
    assert!(
        h.query_by_label("Emissive colour colour").is_none(),
        "no swatch for the mesh's colour"
    );
    assert_eq!(written(h.state()).get("emissive_color"), None);
    // The reset on the colour's row: the one level with the "the mesh's own colour" label.
    let y = h.get_by_label(pgp_fields::MESH_COLOUR).rect().center().y;
    h.get_all_by_label("reset")
        .min_by(|a, b| {
            let d = |n: &egui_kittest::Node<'_>| (n.rect().center().y - y).abs();
            d(a).total_cmp(&d(b))
        })
        .unwrap()
        .click();
    h.step();
    assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
    h.run();
    assert_eq!(stored(h.state(), "emissive_color"), None);
    assert_eq!(
        written(h.state())["emissive_color"],
        json!([1.0, 1.0, 1.0, 1.0])
    );

    // UV scale has no default: "not set", and a key press steps from 1, not from 0.
    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(d.path(), &[]));
    h.get_by_label("Advanced TruePBR settings").click();
    h.run();
    h.get_by_label("UV").click();
    h.run();
    let n = h.get_by_role_and_label(Role::SpinButton, "UV scale");
    assert_eq!(n.value().as_deref(), Some("not set"));
    n.focus();
    h.run();
    h.key_press(egui::Key::ArrowDown);
    h.step();
    assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
    h.run();
    let x = stored(h.state(), "uv_scale")
        .and_then(|v| v.as_f64())
        .unwrap();
    assert!(x > 0.9 && x < 1.0, "started from 1: {x}");
}

/// Note IO1: PGPatcher 2.5.0 removed `cubemap` and `lock_cubemap`; the Advanced groups name no cubemap and offer
/// neither key.
#[test]
fn the_advanced_groups_offer_no_cubemap_key() {
    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(d.path(), &[]));
    h.get_by_label("Advanced TruePBR settings").click();
    h.run();
    assert!(h.query_by_label("UV and cubemap").is_none());
    h.get_by_label("UV").click();
    h.run();
    h.get_by_label("Texture locks").click();
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "UV scale");
    assert!(h.query_all_by_label_contains("Lock RMAOS").next().is_some());
    assert_eq!(h.query_all_by_label_contains("ubemap").count(), 0);
}

/// NA5 (owner): PGPatcher would take an unset subsurface or coat value from a mesh field made for something else
/// (the specular colour, soft lighting, the multilayer parallax values), so while the feature is on an unset one is
/// written as its PBR default and the card shows that default. A set value is written as set; a feature that is off
/// writes none.
#[test]
fn unset_subsurface_and_coat_values_are_written_as_their_pbr_defaults() {
    let d = tempfile::tempdir().unwrap();
    let h = panel(model(d.path(), &[("subsurface", json!(true))]));
    let e = written(h.state());
    assert_eq!(e["subsurface_color"], json!([1.0, 1.0, 1.0]));
    assert_eq!(e["subsurface_opacity"], json!(1.0));
    assert_eq!(
        stored(h.state(), "subsurface_color"),
        None,
        "nothing stored"
    );
    assert!(
        h.query_by_label("Subsurface colour colour").is_some(),
        "the card shows the default"
    );
    assert_eq!(e.get("coat_strength"), None, "multilayer is off");

    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(
        d.path(),
        &[("multilayer", json!(true)), ("coat_strength", json!(0.5))],
    ));
    h.run();
    let e = written(h.state());
    assert_eq!(e["coat_color"], json!([1.0, 1.0, 1.0]));
    assert_eq!(e["coat_strength"], json!(0.5), "a set value stays");
    assert_eq!(e["coat_roughness"], json!(1.0));
    assert_eq!(e["coat_specular_level"], json!(0.04));
    assert_eq!(e.get("subsurface_color"), None, "subsurface is off");
    let n = h.get_by_role_and_label(Role::SpinButton, "Coat roughness");
    assert_eq!(
        n.value().as_deref(),
        Some("1.0"),
        "the card shows the default"
    );
}

/// NA7 (owner): the texture-set file mirrors the PGPatcher entry: a mapped key the block leaves out is written as the
/// entry writes it (the subsurface defaults of NA5, the glint values), a key the block holds stays the block's, and a
/// set with statics Never keeps its block as it is.
#[test]
fn the_texture_set_file_mirrors_the_pgpatcher_entry() {
    use sdc_gui::model::cs_pbr::Statics;
    let d = tempfile::tempdir().unwrap();
    let mut m = model(d.path(), &[("subsurface", json!(true))]);
    m.set_shader(SET, Some(engine::shader::Shader::Pbr.into()));
    m.add_cs_block(SET, Kind::Txst);
    m.set_cs_edids(SET, Kind::Txst, &["RockTXST".to_string()]);
    m.set_cs_value(
        SET,
        Kind::Txst,
        "glintParameters",
        Some(json!({"enabled": true})),
    );
    m.set_cs_value(SET, Kind::Txst, "specularLevel", Some(json!(0.06)));
    // No scan in a test: Always writes the entry.
    m.set_cs_statics(SET, Statics::Always);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let file = |m: &AppModel| -> Value {
        let p = sdc_gui::model::cs_pbr_export::prepare(m).unwrap();
        let (_, text) = p
            .files
            .iter()
            .find(|(path, _)| path.ends_with("RockTXST.json"))
            .expect("the texture-set file");
        serde_json::from_str(text).unwrap()
    };
    let f = file(&m);
    let e = written(&m);
    assert_eq!(f["subsurfaceColor"], json!([1.0, 1.0, 1.0]));
    assert_eq!(f["subsurfaceOpacity"], json!(1.0));
    assert_eq!(
        f["subsurfaceColor"], e["subsurface_color"],
        "the two files agree"
    );
    assert_eq!(f["specularLevel"], json!(0.06), "the block's own value");
    let g = &f["glintParameters"];
    assert_eq!(g["enabled"], json!(true));
    assert_eq!(
        g["logMicrofacetDensity"],
        e["glint"]["log_microfacet_density"]
    );
    assert_eq!(g["logMicrofacetDensity"], json!(10.0), "AG123, not CS's 40");
    assert_eq!(f.get("coatColor"), None, "multilayer is off");

    // No entry written: the block as it is.
    m.set_cs_statics(SET, Statics::Never);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let f = file(&m);
    assert_eq!(f.get("subsurfaceColor"), None);
    assert_eq!(f["glintParameters"], json!({"enabled": true}));
}

/// NA7 (owner, 2026-11-29: "prefer keeping"): statics on Auto with a scan that cannot be read ("no scan") is not
/// unlinked. The set's PGPatcher entry is not written, but its texture-set file keeps the values mirrored from the
/// entry it would write; Never still writes the block as it is.
#[test]
fn a_missing_scan_keeps_the_texture_set_mirror() {
    use sdc_gui::model::cs_pbr::{Statics, StaticsStatus};
    let d = tempfile::tempdir().unwrap();
    let mut m = model(d.path(), &[("subsurface", json!(true))]);
    m.set_shader(SET, Some(engine::shader::Shader::Pbr.into()));
    m.add_cs_block(SET, Kind::Txst);
    m.set_cs_edids(SET, Kind::Txst, &["RockTXST".to_string()]);
    m.set_cs_value(
        SET,
        Kind::Txst,
        "glintParameters",
        Some(json!({"enabled": true})),
    );
    m.set_cs_value(SET, Kind::Txst, "specularLevel", Some(json!(0.06)));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let v = sdc_gui::model::sets::set_views(&m)
        .into_iter()
        .find(|v| v.id == SET)
        .unwrap();
    assert!(
        matches!(m.statics_status(&v), Some(StaticsStatus::NoScan(_))),
        "the fixture has no readable scan"
    );
    assert!(!m.pgp_written(&v), "no entry is written without a scan");
    let file = |m: &AppModel| -> Value {
        let p = sdc_gui::model::cs_pbr_export::prepare(m).unwrap();
        let (_, text) = p
            .files
            .iter()
            .find(|(path, _)| path.ends_with("RockTXST.json"))
            .expect("the texture-set file");
        serde_json::from_str(text).unwrap()
    };
    let f = file(&m);
    assert_eq!(f["subsurfaceColor"], json!([1.0, 1.0, 1.0]), "{f}");
    assert_eq!(f["subsurfaceOpacity"], json!(1.0));
    assert_eq!(f["specularLevel"], json!(0.06), "the block's own value");
    assert_eq!(
        f["glintParameters"]["logMicrofacetDensity"],
        json!(10.0),
        "AG123, not CS's 40"
    );

    // The card says the same as the file.
    let mut h = harness(m, |ui, m| {
        let v = sdc_gui::model::sets::set_views(m)
            .into_iter()
            .find(|v| v.id == SET)
            .unwrap();
        sdc_gui::ui::cs_pbr::section(ui, m, &v);
    });
    h.get_by_label(sdc_gui::ui::cs_pbr::SECTION).click();
    h.run();
    assert!(h
        .query_all_by_label_contains(sdc_gui::ui::cs_pbr::ENTRY_VALUE)
        .next()
        .is_some());
    h.state_mut().set_cs_statics(SET, Statics::Never);
    assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
    h.run();
    assert!(h
        .query_all_by_label_contains(sdc_gui::ui::cs_pbr::ENTRY_VALUE)
        .next()
        .is_none());
    let f = file(h.state());
    assert_eq!(f.get("subsurfaceColor"), None, "Never is unlinked");
}

/// NA7 (review): glint turned on in the JSON settings with no glint key in the block turns the file's glint on too; a
/// block value of the wrong type stays out and reported, never replaced by the entry's; the card's unset mapped rows
/// name the entry's value while the entry is written, and CS's default alone once it is not.
#[test]
fn the_texture_set_mirror_turns_glint_on_and_keeps_a_wrong_type_value_out() {
    use sdc_gui::model::cs_pbr::Statics;
    use sdc_gui::ui::cs_pbr::ENTRY_VALUE;
    let d = tempfile::tempdir().unwrap();
    let mut m = model(
        d.path(),
        &[("subsurface", json!(true)), ("glint_on", json!(true))],
    );
    m.set_shader(SET, Some(engine::shader::Shader::Pbr.into()));
    m.add_cs_block(SET, Kind::Txst);
    m.set_cs_edids(SET, Kind::Txst, &["RockTXST".to_string()]);
    m.set_cs_value(SET, Kind::Txst, "subsurfaceOpacity", Some(json!("half")));
    m.set_cs_statics(SET, Statics::Always);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let p = sdc_gui::model::cs_pbr_export::prepare(&m).unwrap();
    let (_, text) = p
        .files
        .iter()
        .find(|(path, _)| path.ends_with("RockTXST.json"))
        .expect("the texture-set file");
    let f: Value = serde_json::from_str(text).unwrap();
    assert_eq!(f["glintParameters"]["enabled"], json!(true), "{text}");
    assert_eq!(f["glintParameters"]["logMicrofacetDensity"], json!(10.0));
    assert_eq!(f["subsurfaceColor"], json!([1.0, 1.0, 1.0]));
    assert_eq!(f.get("subsurfaceOpacity"), None, "{text}");
    assert!(
        p.notes
            .iter()
            .any(|n| n.contains("subsurfaceOpacity has the wrong type")),
        "{:?}",
        p.notes
    );

    let mut h = harness(m, |ui, m| {
        let v = sdc_gui::model::sets::set_views(m)
            .into_iter()
            .find(|v| v.id == SET)
            .unwrap();
        sdc_gui::ui::cs_pbr::section(ui, m, &v);
    });
    h.get_by_label(sdc_gui::ui::cs_pbr::SECTION).click();
    h.run();
    assert!(h
        .query_by_label_contains(&format!("{ENTRY_VALUE}CS default: 0, 0, 0"))
        .is_some());
    h.state_mut().set_cs_statics(SET, Statics::Never);
    assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
    h.run();
    assert!(h.query_by_label_contains(ENTRY_VALUE).is_none());
    assert!(h
        .query_all_by_label_contains("CS default: 0, 0, 0")
        .next()
        .is_some());
}

/// NA7: a glint box the block leaves unset starts from the value the file will carry: the entry's 10 while the file
/// mirrors the entry, CS's 40 when it does not (statics Never) or when the entry writes no glint (multilayer wins).
#[test]
fn the_glint_density_box_starts_from_the_mirrored_value() {
    use sdc_gui::model::cs_pbr::Statics;
    let shown = |extra: Edits, statics: Statics| -> f64 {
        let d = tempfile::tempdir().unwrap();
        let mut m = model(d.path(), extra);
        m.set_shader(SET, Some(engine::shader::Shader::Pbr.into()));
        m.add_cs_block(SET, Kind::Txst);
        m.set_cs_edids(SET, Kind::Txst, &["RockTXST".to_string()]);
        m.set_cs_value(
            SET,
            Kind::Txst,
            "glintParameters",
            Some(json!({"enabled": true})),
        );
        m.set_cs_statics(SET, statics);
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        let mut h = harness(m, |ui, m| {
            let v = sdc_gui::model::sets::set_views(m)
                .into_iter()
                .find(|v| v.id == SET)
                .unwrap();
            sdc_gui::ui::cs_pbr::section(ui, m, &v);
        });
        h.get_by_label(sdc_gui::ui::cs_pbr::SECTION).click();
        h.run();
        let n = h.get_by_role_and_label(Role::SpinButton, "Log microfacet density");
        n.value().unwrap().parse().unwrap()
    };
    assert_eq!(shown(&[], Statics::Always), 10.0, "the entry's value");
    assert_eq!(
        shown(&[], Statics::Never),
        40.0,
        "CS's own: nothing is mirrored"
    );
    assert_eq!(
        shown(&[("multilayer", json!(true))], Statics::Always),
        40.0,
        "the entry writes no glint beside multilayer"
    );
}

/// Round 2 (NA7): a set with no active matcher is left out of the PGPatcher JSON, so its texture-set file takes
/// nothing from the entry: the card shows CS's 40 for the glint density, as the file will, not the entry's 10.
#[test]
fn the_card_and_the_file_agree_for_a_set_that_matches_nothing() {
    use sdc_gui::model::cs_pbr::Statics;
    let d = tempfile::tempdir().unwrap();
    let mut m = model(d.path(), &[("match1", json!(""))]);
    m.set_shader(SET, Some(engine::shader::Shader::Pbr.into()));
    m.add_cs_block(SET, Kind::Txst);
    m.set_cs_edids(SET, Kind::Txst, &["RockTXST".to_string()]);
    m.set_cs_value(
        SET,
        Kind::Txst,
        "glintParameters",
        Some(json!({"enabled": true})),
    );
    m.set_cs_statics(SET, Statics::Always);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let p = sdc_gui::model::cs_pbr_export::prepare(&m).unwrap();
    let (_, text) = p
        .files
        .iter()
        .find(|(path, _)| path.ends_with("RockTXST.json"))
        .expect("the texture-set file");
    let f: Value = serde_json::from_str(text).unwrap();
    assert_eq!(f["glintParameters"], json!({"enabled": true}), "{text}");
    let mut h = harness(m, |ui, m| {
        let views = sdc_gui::model::sets::views(m);
        let v = views.iter().find(|v| v.id == SET).expect("the set");
        sdc_gui::ui::cs_pbr::section(ui, m, v);
    });
    h.get_by_label(sdc_gui::ui::cs_pbr::SECTION).click();
    h.run();
    let n = h.get_by_role_and_label(Role::SpinButton, "Log microfacet density");
    assert_eq!(n.value().unwrap().parse::<f64>().unwrap(), 40.0);
    assert!(h
        .query_all_by_label_contains(sdc_gui::ui::cs_pbr::ENTRY_VALUE)
        .next()
        .is_none());
}

/// Round 3: the texture-set EDID picker offers the scan's records whatever the statics mode.
#[test]
fn the_edid_picker_keeps_scan_suggestions_on_every_statics_mode() {
    use sdc_gui::model::cs_pbr::{set_key, SetFacts, Statics};
    for statics in [Statics::Auto, Statics::Always, Statics::Never] {
        let d = tempfile::tempdir().unwrap();
        let mut m = model(d.path(), &[]);
        m.set_shader(SET, Some(engine::shader::Shader::Pbr.into()));
        m.add_cs_block(SET, Kind::Txst);
        m.set_cs_statics(SET, statics);
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        let v = sdc_gui::model::sets::set_views(&m)
            .into_iter()
            .find(|v| v.id == SET)
            .unwrap();
        m.cs_pbr.facts.borrow_mut().insert(
            set_key(&v).unwrap(),
            Ok(SetFacts {
                plugins_unread: false,
                txst_edids: vec!["ScanRock".to_string()].into(),
                statics: vec![].into(),
            }),
        );
        let mut h = harness(m, |ui, m| {
            let views = sdc_gui::model::sets::views(m);
            let v = views.iter().find(|v| v.id == SET).expect("the set");
            sdc_gui::ui::cs_pbr::section(ui, m, v);
        });
        h.get_by_label(sdc_gui::ui::cs_pbr::SECTION).click();
        h.run();
        assert!(
            h.query_all_by_label_contains("+ ScanRock").next().is_some(),
            "{statics:?}"
        );
    }
}

/// Round 3: the card's line under the PGPatcher box says what export writes: a set whose entry matches nothing is left
/// out of the PGPatcher JSON even with statics Always.
#[test]
fn the_entry_status_text_matches_what_export_writes() {
    use sdc_gui::model::cs_pbr::Statics;
    let d = tempfile::tempdir().unwrap();
    let mut m = model(d.path(), &[("match1", json!(""))]);
    m.add_cs_block(SET, Kind::Txst);
    m.set_cs_statics(SET, Statics::Always);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(
        sdc_gui::model::pbr_export::json_entries(&m)
            .iter()
            .all(|(v, _)| v.id != SET),
        "export writes no entry for it"
    );
    let h = harness(m, |ui, m| {
        let views = sdc_gui::model::sets::views(m);
        let v = views.iter().find(|v| v.id == SET).expect("the set");
        sdc_gui::ui::cs_pbr::card(ui, m, v);
    });
    assert!(h
        .query_all_by_label_contains("Ticked by you: PGPatcher entry written")
        .next()
        .is_none());
    h.get_by_label_contains(sdc_gui::ui::cs_pbr::NO_ENTRY_NO_MATCH);
}

/// Round 4: the PGPatcher box shows and edits the stored preference only, even where the entry matches nothing (the
/// status line alone says nothing is written): from Never one click saves Always, from Always one click saves Never.
#[test]
fn the_pgpatcher_box_shows_the_stored_preference_when_nothing_matches() {
    use sdc_gui::model::cs_pbr::Statics;
    for (from, to) in [
        (Statics::Never, Statics::Always),
        (Statics::Always, Statics::Never),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = model(d.path(), &[("match1", json!(""))]);
        m.add_cs_block(SET, Kind::Txst);
        m.set_cs_statics(SET, from);
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        let mut h = harness(m, |ui, m| {
            let views = sdc_gui::model::sets::views(m);
            let v = views.iter().find(|v| v.id == SET).expect("the set");
            sdc_gui::ui::cs_pbr::card(ui, m, v);
        });
        let toggled = |h: &Harness<'static, AppModel>| {
            h.get_by_role_and_label(Role::CheckBox, sdc_gui::model::cs_pbr::PGP_BOX)
                .accesskit_node()
                .toggled()
        };
        let on = |b: bool| {
            Some(if b {
                egui::accesskit::Toggled::True
            } else {
                egui::accesskit::Toggled::False
            })
        };
        assert_eq!(toggled(&h), on(from == Statics::Always), "{from:?}");
        tick(&mut h, sdc_gui::model::cs_pbr::PGP_BOX);
        let b = h.state().cs_block(SET, Kind::Txst).unwrap();
        assert_eq!(b.statics, to, "one click from {from:?}");
        assert_eq!(toggled(&h), on(to == Statics::Always), "{to:?}");
    }
}

/// Round 3 (NA2): an unlinked PBR Landscape set still draws the row of a texture-set value of the wrong type, ticked,
/// though the landscape shader never reads that field.
#[test]
fn an_unlinked_set_shows_its_malformed_texture_set_rows() {
    use sdc_gui::model::cs_pbr::Statics;
    let d = tempfile::tempdir().unwrap();
    let mut m = model(d.path(), &[]);
    m.add_cs_block(SET, Kind::Txst);
    m.set_cs_statics(SET, Statics::Never);
    m.set_cs_value(SET, Kind::Txst, "subsurfaceOpacity", Some(json!("half")));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let h = harness(m, |ui, m| {
        let views = sdc_gui::model::sets::views(m);
        let v = views.iter().find(|v| v.id == SET).expect("the set");
        sdc_gui::ui::cs_pbr::card(ui, m, v);
    });
    let row = h.get_by_role_and_label(Role::CheckBox, field_label("subsurfaceOpacity"));
    assert_eq!(
        row.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
}

/// Round 2: the CS card's mirror answer is the plan's, however the plan arrives. A re-plan (`carry_views` keeps the
/// views' storage) that stops the set being a PGPatcher JSON set takes the mirrored row texts away.
#[test]
fn the_card_follows_a_replan_that_changes_what_the_set_writes() {
    use sdc_gui::model::cs_pbr::Statics;
    use sdc_gui::ui::cs_pbr::ENTRY_VALUE;
    let d = tempfile::tempdir().unwrap();
    let mut m = model(d.path(), &[]);
    m.add_cs_block(SET, Kind::Txst);
    m.set_cs_edids(SET, Kind::Txst, &["RockTXST".to_string()]);
    m.set_cs_statics(SET, Statics::Always);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    // The set stays a PBR Landscape set (its card) when the plan stops it being a PGPatcher JSON set.
    let mut h = harness(m, |ui, m| {
        let views = sdc_gui::model::sets::views(m);
        let v = views.iter().find(|v| v.id == SET).expect("the set");
        sdc_gui::ui::cs_pbr::card(ui, m, v);
    });
    h.run();
    assert!(
        h.query_all_by_label_contains(ENTRY_VALUE).next().is_some(),
        "written"
    );
    for k in ["landscape/rock01.png", "landscape/rock01_normal.png"] {
        h.state_mut().decide(
            k,
            sdc_gui::model::Answer::Subtype(if k.ends_with("_normal.png") {
                Subtype::Normal
            } else {
                Subtype::Diffuse
            }),
        );
        assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
    }
    h.run();
    let v = sdc_gui::model::sets::set_views(h.state())
        .into_iter()
        .find(|v| v.id == SET)
        .unwrap();
    assert!(!v.json, "the plan made it no JSON set");
    assert!(
        h.query_all_by_label_contains(ENTRY_VALUE).next().is_none(),
        "the card says what the new plan writes"
    );
}

/// The CS PBR card's texture-set ticks for subsurface and fuzz start visible; the subsurface values reach the
/// PGPatcher entry through the block (design §5.1).
#[test]
fn texture_set_ticks_start_subsurface_and_fuzz_visible() {
    let d = tempfile::tempdir().unwrap();
    // Subsurface on (set literally, so nothing is filled) so the entry writes the subsurface group.
    let mut m = model(d.path(), &[("subsurface", json!(true))]);
    // An explicit PBR shader keeps the set out of PBR Landscape, whose card hides the subsurface and fuzz rows.
    m.set_shader(SET, Some(engine::shader::Shader::Pbr.into()));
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

fn sets_text(m: &AppModel) -> String {
    m.sets_doc.as_ref().unwrap().text()
}

/// Undo and Redo walk through `at`: the text before the last `at.len() - 1` steps, and after each.
fn undo_and_redo(m: &mut AppModel, what: &str, at: &[String]) {
    for (i, text) in at.iter().enumerate().rev().skip(1) {
        m.undo();
        assert_eq!(&sets_text(m), text, "{what}: undo to {i}");
    }
    for (i, text) in at.iter().enumerate().skip(1) {
        m.redo();
        assert_eq!(&sets_text(m), text, "{what}: redo to {i}");
    }
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
}

/// Review 9c-1: a true, a false and the reset that takes either back are a step each, in every block of a set.
/// Numbers still merge, and a batch stays one step.
#[test]
fn every_true_or_false_of_a_set_is_a_step_of_its_own() {
    type Write = fn(&mut AppModel, Option<Value>);
    let d = tempfile::tempdir().unwrap();
    let mut m = model(d.path(), &[]);
    m.add_cs_block(SET, Kind::Txst);
    m.add_section("a/b");
    m.edit_docs("t", None, true, |_, s| {
        s.set_xpmf(SET, Some(Default::default()))
    });
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let switches: [(&str, Write); 7] = [
        ("pgp", |m, v| m.set_json_value(SET, "vertex_colors", v)),
        ("cs", |m, v| {
            m.set_cs_value(SET, Kind::Txst, "glintParameters.enabled", v)
        }),
        ("shared", |m, v| {
            m.set_shared_value(SET, "glintParameters.enabled", v)
        }),
        ("cm", |m, v| m.set_cm_value(SET, "specular_enabled", v)),
        ("xpmf", |m, v| m.set_xpmf_value(SET, "waterFade", v)),
        ("skin", |m, v| m.set_skin_value(SET, "DetailEnabled", v)),
        ("section", |m, v| m.set_section_value(0, "delete", v)),
    ];
    let mut merged = vec![];
    for (what, write) in switches {
        let steps = m.history.undo.len();
        let mut at = vec![sets_text(&m)];
        for v in [Some(false), None, Some(true), Some(false), None] {
            write(&mut m, v.map(Value::Bool));
            assert!(m.wait_idle(std::time::Duration::from_secs(60)));
            at.push(sets_text(&m));
        }
        assert!(
            at.windows(2).all(|w| w[0] != w[1]),
            "premise, {what}: {at:?}"
        );
        match m.history.undo.len() - steps {
            5 => undo_and_redo(&mut m, what, &at),
            n => merged.push((what, n)),
        }
    }
    assert!(merged.is_empty(), "steps for 5 clicks: {merged:?}");
    let steps = m.history.undo.len();
    for x in [0.25, 0.5, 0.75] {
        m.set_json_value(SET, "emissive_scale", Some(json!(x)));
    }
    assert_eq!(m.history.undo.len(), steps + 1, "a dragged number");
    m.set_json_values(
        SET,
        vec![
            ("vertex_colors".into(), Some(json!(true))),
            ("zbuffer_write".into(), Some(json!(false))),
        ],
    );
    assert_eq!(m.history.undo.len(), steps + 2, "a batch");
}

/// Review 9c-1: emissive is on by itself. Unticking it writes `false`; its reset removes the key, and one Undo brings
/// the `false` back.
#[test]
fn resetting_an_automatic_feature_is_a_step_of_its_own() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(with_a_g_member(d.path()), |ui, m| {
        pgp_fields::panel(ui, m, G_SET)
    });
    let steps = h.state().history.undo.len();
    let mut at = vec![sets_text(h.state())];
    tick(&mut h, "Emissive");
    at.push(sets_text(h.state()));
    assert!(at[1].contains("emissive = false"), "{}", at[1]);
    h.get_by_role_and_label(Role::Button, "reset").click();
    h.step();
    assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
    h.run();
    at.push(sets_text(h.state()));
    assert!(!at[2].contains("emissive"), "{}", at[2]);
    assert_eq!(h.state().history.undo.len(), steps + 2);
    undo_and_redo(h.state_mut(), "reset", &at);
}

/// Note PB9: a switch turned on is a step of its own. With both companions held as tables the second click writes no
/// fill, so it is a lone edit of the same key as the first; one Undo gives the text from right before it. Turning
/// the switch on plans no more than before.
#[test]
fn switching_a_feature_off_and_on_gives_two_undo_steps() {
    let d = tempfile::tempdir().unwrap();
    let mut m = model(d.path(), &[]);
    std::fs::write(
        d.path().join("sdc-project.toml"),
        format!(
            "[[sets]]\nid = \"{SET}\"\nemissive_color = {{ r = 0.2, g = 0.3, b = 0.4 }}\n\
             emissive_scale = {{ x = 0.5 }}\nemissive = true\n"
        ),
    )
    .unwrap();
    m.sets_doc = Some(sdc_gui::sets_doc::SetsDoc::open(d.path()));
    let on = sets_text(&m);
    let mut h = panel(m);
    let steps = h.state().history.undo.len();
    let plans = h.state().generation();
    tick(&mut h, "Emissive");
    assert_eq!(stored(h.state(), "emissive"), None);
    let off = sets_text(h.state());
    tick(&mut h, "Emissive");
    assert_eq!(
        sets_text(h.state()),
        on,
        "premise: the second click fills nothing"
    );
    assert_eq!(
        h.state().generation(),
        plans,
        "a material switch plans nothing"
    );
    assert_eq!(h.state().history.undo.len(), steps + 2);
    undo_and_redo(h.state_mut(), "off and on", &[on.clone(), off, on]);
}

/// AJ8: an untick stores `false` also when the set holds an explicit `true` for a feature its texture turns on.
#[test]
fn unticking_an_explicit_true_on_an_automatic_feature_stores_false() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(with_a_g_member(d.path()), |ui, m| {
        pgp_fields::panel(ui, m, G_SET)
    });
    for want in ["emissive = false", "emissive = true", "emissive = false"] {
        tick(&mut h, "Emissive");
        let text = sets_text(h.state());
        assert!(text.contains(want), "{want}: {text}");
    }
}

/// AG101, AJ8: unticking one subsurface mode leaves neither on, whichever the `_s` would switch on by itself.
#[test]
fn unticking_a_subsurface_mode_never_brings_the_other() {
    use image::{ImageBuffer, Rgb};
    for (folder, auto, chosen, label) in [
        (
            "m",
            "subsurface",
            "subsurface_foliage",
            "Foliage subsurface",
        ),
        ("plants", "subsurface_foliage", "subsurface", "Subsurface"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let r = d.path().join(folder);
        std::fs::create_dir_all(&r).unwrap();
        for (n, c) in [
            ("rock01.png", [90u8, 60, 30]),
            ("rock01_n.png", [128, 128, 255]),
            ("rock01_s.png", [9, 99, 9]),
        ] {
            ImageBuffer::from_fn(64, 64, |_, _| Rgb(c))
                .save(r.join(n))
                .unwrap();
        }
        let settings = sdc_gui::settings::GuiSettings {
            export_folder: Some(d.path().join("export")),
            ..Default::default()
        };
        let mut m = AppModel::new(settings, None, session());
        m.accept = engine::policy::AcceptSuggestions::None;
        m.open_folder(d.path().to_path_buf());
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        let answer = |m: &mut AppModel, file: &str, a| {
            m.decide(&format!("{folder}/{file}"), a);
            assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        };
        use engine::config::GreenConvention;
        use sdc_gui::model::Answer;
        answer(&mut m, "rock01.png", Answer::Subtype(Subtype::PbrAlbedo));
        answer(&mut m, "rock01_n.png", Answer::Subtype(Subtype::PbrNormal));
        answer(
            &mut m,
            "rock01_n.png",
            Answer::Green(GreenConvention::Directx),
        );
        m.set_field(
            &format!("{folder}/rock01_s.png"),
            "subtype",
            json!("pbr_subsurface"),
        );
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        let id = format!("{folder}/rock01");
        let entry = |m: &AppModel| {
            let e = sdc_gui::model::pbr_export::json_entries(m)
                .into_iter()
                .find(|(v, _)| v.id == id)
                .unwrap()
                .1;
            sdc_gui::pgp::writer::document(&[e]).to_value()["entries"][0].clone()
        };
        assert_eq!(entry(&m)[auto], json!(true), "premise: {folder}");
        m.set_json_value(&id, chosen, Some(json!(true)));
        m.json_editor_open = true;
        let mut h = harness(m, json_editor::view);
        tick(&mut h, label);
        let e = entry(h.state());
        assert_eq!(e.get("subsurface"), None, "{folder}: {e}");
        assert_eq!(e.get("subsurface_foliage"), None, "{folder}: {e}");
    }
}
