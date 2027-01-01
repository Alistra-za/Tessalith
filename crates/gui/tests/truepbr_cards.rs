//! Note FM33: the TruePBR editors show a feature's card only while the feature is on, or while the JSON still holds its
//! values (then with "kept, not used"). Parallax has no card: its Displacement scale is a row of Material. Each rule
//! runs against the set editor's TruePBR panel and the PGPatcher JSON editor.
use crate::support;
use eframe::egui::{self, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use engine::config::Subtype;
use sdc_gui::model::AppModel;
use sdc_gui::ui::{json_editor, pgp_fields};
use serde_json::{json, Value};
use support::*;

const SET: &str = "landscape/rock01";
const KEPT: &str = "kept, not used";
/// The cards a feature gets while it is on (Parallax has none).
const FEATURE_CARDS: [&str; 5] = [
    "Coat",
    "Emissive settings",
    "Glint settings",
    "Fuzz settings",
    "Parallax settings",
];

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
        .with_size(egui::vec2(700.0, 1400.0))
        .build_ui_state(|ui, m: &mut AppModel| pgp_fields::panel(ui, m, SET), m);
    h.run();
    h
}

/// The JSON editor with one entry (`rock01`; the other set is a skin set, which has none).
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
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1200.0, 1800.0))
        .build_ui_state(|ui, m: &mut AppModel| json_editor::view(ui, m), m);
    h.run();
    assert_eq!(h.query_all_by_label("+ key").count(), 1, "one open entry");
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

fn has(h: &Harness<'static, AppModel>, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

/// The entry as the PGPatcher JSON writes it.
fn written(h: &Harness<'static, AppModel>) -> Value {
    let e = sdc_gui::model::pbr_export::json_entries(h.state())
        .into_iter()
        .find(|(v, _)| v.id == SET)
        .unwrap()
        .1;
    sdc_gui::pgp::writer::document(&[e]).to_value()["entries"][0].clone()
}

fn focus_spin(h: &mut Harness<'static, AppModel>, shown: &str) {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.value().as_deref() == Some(shown))
        .unwrap_or_else(|| panic!("no number box shows {shown}"))
        .focus();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run();
}

fn type_value(h: &mut Harness<'static, AppModel>, shown: &str, text: &str) {
    focus_spin(h, shown);
    h.query_all_by_role(Role::SpinButton)
        .next()
        .unwrap()
        .type_text(text);
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
}

fn tick_of<'a>(h: &'a Harness<'static, AppModel>) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::CheckBox, "Subsurface")
}

fn ticked(h: &Harness<'static, AppModel>) -> bool {
    tick_of(h).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

fn click_tick(h: &mut Harness<'static, AppModel>) {
    tick_of(h).click();
    h.step();
    assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
    h.run();
}

/// The Subsurface group's title (the tick is a CheckBox, the title a Label).
fn sub_group(h: &Harness<'static, AppModel>) -> bool {
    h.query_all_by_label("Subsurface")
        .any(|n| n.accesskit_node().role() == Role::Label)
}

fn type_combo(h: &Harness<'static, AppModel>) -> Option<String> {
    h.query_by_role_and_label(Role::ComboBox, "Subsurface type")
        .and_then(|n| n.value())
}

fn pick_type(h: &mut Harness<'static, AppModel>, entry: &str) {
    h.get_by_role_and_label(Role::ComboBox, "Subsurface type")
        .click();
    h.run();
    assert!(!has(h, "Off"), "the Type list has no Off");
    h.query_all_by_label(entry)
        .find(|n| n.accesskit_node().role() != Role::Label)
        .unwrap_or_else(|| panic!("no {entry} entry"))
        .click();
    h.step();
    assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
    h.run();
}

fn keys(h: &Harness<'static, AppModel>) -> (Option<Value>, Option<Value>) {
    (stored(h, "subsurface"), stored(h, "subsurface_foliage"))
}

fn with_s(dir: &std::path::Path) {
    let dir = mod_folder(dir).join("landscape");
    image::ImageBuffer::from_fn(64, 64, |_, _| image::Rgb([200u8, 100, 50]))
        .save(dir.join("rock01_s.png"))
        .unwrap();
}

/// Note TA: a tick in Features, after Parallax. Unticked, the group goes unless it holds values ("kept, not used",
/// without the Type row).
#[test]
fn the_subsurface_tick_stores_standard_and_shows_the_group_with_type() {
    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(d.path(), &[]));
    assert!(!ticked(&h));
    assert!(!sub_group(&h), "no group while off");
    let y = |l: &str| h.get_by_role_and_label(Role::CheckBox, l).rect().min.y;
    assert!(y("Parallax") < y("Subsurface") && y("Subsurface") < y("Hair"));
    click_tick(&mut h);
    assert_eq!(keys(&h), (Some(json!(true)), None));
    assert_eq!(stored(&h, "subsurface_opacity"), Some(json!(1.0)));
    assert!(ticked(&h) && sub_group(&h));
    assert_eq!(type_combo(&h).as_deref(), Some("Standard"));
    pick_type(&mut h, "Foliage");
    assert_eq!(keys(&h), (None, Some(json!(true))));
    // A Foliage set is ticked, and unticking it removes the Foliage key.
    assert!(ticked(&h));
    click_tick(&mut h);
    assert_eq!(keys(&h), (None, None));
    // The colour and opacity the tick filled stay, so the group does too.
    assert!(sub_group(&h));
    h.get_by_label(KEPT);
    assert_eq!(type_combo(&h), None, "a kept group has no Type");
}

#[test]
fn ticking_subsurface_on_tree_anim_meshes_stores_foliage() {
    let d = tempfile::tempdir().unwrap();
    let mut m = model(d.path(), &[]);
    let v = sdc_gui::model::sets::set_views(&m)
        .into_iter()
        .find(|v| v.id == SET)
        .unwrap();
    let Some(sdc_gui::model::sets::SlotFill::Own { item }) =
        v.slots.get(&sdc_gui::model::sets::SlotKind::Diffuse)
    else {
        panic!("an own diffuse");
    };
    let j = m.item(item).and_then(|i| i.job.as_ref()).unwrap();
    let key = engine::shader::colour_mesh_key(&j.game_path, &j.output, Some(j.profile.subtype));
    m.mesh_tree_anim.insert(key.unwrap(), true);
    let mut h = panel(m);
    click_tick(&mut h);
    assert_eq!(keys(&h), (None, Some(json!(true))));
    assert_eq!(type_combo(&h).as_deref(), Some("Foliage"));
    assert_eq!(stored(&h, "subsurface_color"), Some(json!([1.0, 1.0, 1.0])));
    assert_eq!(stored(&h, "subsurface_opacity"), Some(json!(1.0)));
}

/// With an `_s` the tick is on by itself: "(auto)" once, unticking stores the explicit off (AJ8).
#[test]
fn an_auto_subsurface_tick_unticks_to_an_explicit_off() {
    let d = tempfile::tempdir().unwrap();
    with_s(d.path());
    let mut h = panel(model(d.path(), &[]));
    assert!(ticked(&h));
    assert_eq!(h.query_all_by_label("(auto)").count(), 1);
    assert_eq!(type_combo(&h).as_deref(), Some("Standard"));
    click_tick(&mut h);
    assert_eq!(keys(&h), (Some(json!(false)), None));
    assert!(!ticked(&h) && !sub_group(&h));
    // Reset removes it, so the automatic value is back.
    h.get_by_label("reset").click();
    h.run();
    assert_eq!(keys(&h), (None, None));
    assert!(ticked(&h));
    // The tick row's reset removes a Foliage choice too.
    pick_type(&mut h, "Foliage");
    let row = tick_of(&h).rect().center().y;
    h.query_all_by_label("reset")
        .find(|n| (n.rect().center().y - row).abs() < 2.0)
        .expect("a reset beside the tick")
        .click();
    h.run();
    assert_eq!(keys(&h), (None, None));
}

#[test]
fn a_blocked_subsurface_tick_is_greyed_while_off_and_can_be_unticked_while_on() {
    for by in ["hair", "multilayer"] {
        let d = tempfile::tempdir().unwrap();
        let mut h = panel(model(d.path(), &[(by, json!(true))]));
        assert!(tick_of(&h).accesskit_node().is_disabled(), "{by}");
        tick_of(&h).hover();
        h.run();
        h.get_by_label(&format!("off: {by} is on"));

        // Foliage alone, blocked: still ticked, and the tick works.
        let d = tempfile::tempdir().unwrap();
        let mut h = panel(model(
            d.path(),
            &[(by, json!(true)), ("subsurface_foliage", json!(true))],
        ));
        assert!(ticked(&h) && sub_group(&h), "{by}");
        assert!(!tick_of(&h).accesskit_node().is_disabled(), "{by}");
        click_tick(&mut h);
        assert_eq!(stored(&h, "subsurface_foliage"), None, "{by}");
    }
}

#[test]
fn foliage_exclusions_in_the_json_key_menu_work_both_ways() {
    for (on, off) in [
        ("subsurface_foliage", "Hair"),
        ("subsurface_foliage", "Multilayer (coat)"),
        ("hair", "Foliage subsurface"),
        ("multilayer", "Foliage subsurface"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut h = editor(d.path(), &[(on, json!(true))]);
        h.get_by_label("+ key").click();
        h.run();
        assert!(
            h.get_by_label(off).accesskit_node().is_disabled(),
            "{on}: {off}"
        );
    }
}

/// Note TA6: a Foliage set excludes what a Standard one does.
#[test]
fn either_subsurface_type_greys_hair_and_multilayer() {
    for key in ["subsurface", "subsurface_foliage"] {
        for label in ["Hair", "Multilayer (coat)"] {
            let d = tempfile::tempdir().unwrap();
            let mut h = panel(model(d.path(), &[(key, json!(true))]));
            let tick = h.get_by_role_and_label(Role::CheckBox, label);
            assert!(tick.accesskit_node().is_disabled(), "{key}: {label}");
            tick.hover();
            h.run();
            h.get_by_label("off: subsurface is on");
        }
    }
    // A feature that is on can still be unticked beside a Foliage.
    for (by, label) in [("hair", "Hair"), ("multilayer", "Multilayer (coat)")] {
        let d = tempfile::tempdir().unwrap();
        let h = panel(model(
            d.path(),
            &[(by, json!(true)), ("subsurface_foliage", json!(true))],
        ));
        let tick = h.get_by_role_and_label(Role::CheckBox, label);
        assert!(!tick.accesskit_node().is_disabled(), "{label}");
    }
}

/// Note TA7: unticking keeps a hand-written table under either Subsurface key.
#[test]
fn unticking_subsurface_keeps_a_hand_written_table() {
    for (on, table) in [
        ("subsurface", "subsurface_foliage"),
        ("subsurface_foliage", "subsurface"),
    ] {
        let table = format!("{table} = {{ tint = [0.2, 0.4, 0.1] }}");
        let d = tempfile::tempdir().unwrap();
        let mut m = model(d.path(), &[(on, json!(true)), ("hair", json!(true))]);
        assert!(m.save().is_ok());
        let file = m.root.clone().unwrap().join("sdc-project.toml");
        let text = std::fs::read_to_string(&file).unwrap();
        let line = format!("{on} = true");
        let hand = text.replacen(&line, &format!("{line}\n{table}"), 1);
        assert_ne!(hand, text);
        std::fs::write(&file, hand).unwrap();
        m.reload_documents();
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        let mut h = panel(m);
        click_tick(&mut h);
        assert_eq!(stored(&h, on), None, "{table}");
        h.state_mut().undo();
        h.run();
        assert_eq!(stored(&h, on), Some(json!(true)), "one step: {table}");
        click_tick(&mut h);
        assert!(h.state_mut().save().is_ok());
        h.state_mut().reload_documents();
        assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
        h.run();
        assert!(!ticked(&h), "{table}");
        let saved = std::fs::read_to_string(&file).unwrap();
        assert!(saved.contains(&table), "{saved}");
    }
}

#[test]
fn a_subsurface_conflict_is_ticked_and_either_type_solves_it() {
    let both = [
        ("subsurface", json!(true)),
        ("subsurface_foliage", json!(true)),
    ];
    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(d.path(), &both));
    assert!(ticked(&h));
    assert_eq!(
        type_combo(&h).as_deref(),
        Some("Standard + Foliage (conflict)")
    );
    h.get_by_label_contains("are both on");
    pick_type(&mut h, "Standard");
    assert_eq!(keys(&h), (Some(json!(true)), None));
    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(d.path(), &both));
    pick_type(&mut h, "Foliage");
    assert_eq!(keys(&h), (None, Some(json!(true))));
    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(d.path(), &both));
    click_tick(&mut h);
    assert_eq!(keys(&h), (None, None));
}

/// On PBR grass Features has no other feature, and both types are offered (grass ignores neither key).
#[test]
fn a_pbr_grass_set_has_the_subsurface_tick() {
    let d = tempfile::tempdir().unwrap();
    let mut m = model(d.path(), &[]);
    m.set_shader(SET, Some(engine::shader::Shader::PbrGrass.into()));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let mut h = panel(m);
    assert!(!has(&h, "Emissive"), "a grass panel");
    click_tick(&mut h);
    assert_eq!(keys(&h), (Some(json!(true)), None));
    pick_type(&mut h, "Foliage");
    assert_eq!(keys(&h), (None, Some(json!(true))));
}

#[test]
fn only_active_feature_cards_show() {
    let d = tempfile::tempdir().unwrap();
    // The set editor: Parallax on, nothing else.
    let h = panel(model(d.path(), &[("parallax", json!(true))]));
    for t in FEATURE_CARDS {
        assert!(!has(&h, t), "no {t} card");
    }
    h.get_by_label("Material");
    widget(&h, Role::SpinButton, "Displacement scale");
    // Note TA: Subsurface is switched by its Features tick, so its card goes too. NiAlphaProperty holds its own flag
    // boxes: it stays, closed.
    assert!(!sub_group(&h));
    h.get_by_label("NiAlphaProperty");
    assert!(!has(&h, "Override flags"), "NiAlphaProperty is closed");

    // The JSON editor draws no cards; it lists the keys the entry has.
    let d = tempfile::tempdir().unwrap();
    let h = editor(d.path(), &[("parallax", json!(true))]);
    for t in FEATURE_CARDS.into_iter().chain([
        "Subsurface",
        "NiAlphaProperty",
        "Glint",
        "Fuzz",
        "Emissive",
    ]) {
        assert!(!has(&h, t), "no {t} in the JSON editor");
    }
    h.get_by_label("Parallax");

    // Every feature off and nothing stored: no feature card in either editor (Parallax's row is absent too).
    let d = tempfile::tempdir().unwrap();
    let h = panel(model(d.path(), &[]));
    for t in FEATURE_CARDS {
        assert!(!has(&h, t), "no {t} card with every feature off");
    }
    assert!(!has(&h, "Displacement scale") && !has(&h, KEPT));
    let d = tempfile::tempdir().unwrap();
    let h = editor(d.path(), &[("roughness_scale", json!(0.5))]);
    for t in FEATURE_CARDS {
        assert!(
            !has(&h, t),
            "no {t} in the JSON editor with every feature off"
        );
    }
    assert!(!has(&h, "Displacement scale") && !has(&h, KEPT));
}

/// A feature that is on but blocked (Glint while Multilayer is on) keeps its card with the blocked header; stored
/// values show their rows and the line, and none show without values.
#[test]
fn a_blocked_feature_with_stored_values_shows_rows_and_the_line() {
    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(
        d.path(),
        &[
            ("multilayer", json!(true)),
            ("glint_on", json!(true)),
            ("glint.screen_space_scale", json!(2.0)),
        ],
    ));
    h.get_by_label("Glint settings");
    h.get_by_label(KEPT);
    widget(&h, Role::SpinButton, "Screen-space scale");
    assert_eq!(stored(&h, "glint.screen_space_scale"), Some(json!(2.0)));
    assert!(written(&h).get("glint").is_none(), "blocked: not written");
    h.state_mut()
        .set_json_value(SET, "glint.screen_space_scale", None);
    h.run();
    h.get_by_label("Glint settings");
    assert!(!has(&h, KEPT), "no stored value, no line");
}

#[test]
fn ticking_glint_shows_its_card() {
    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(d.path(), &[]));
    assert!(!has(&h, "Glint settings"));
    h.get_by_label("Glint").click();
    h.run();
    h.get_by_label("Glint settings");
    widget(&h, Role::SpinButton, "Screen-space scale");
    assert_eq!(stored(&h, "glint_on"), Some(json!(true)));
    h.get_by_label("Glint").click();
    h.run();
    assert!(!has(&h, "Glint settings"), "unticking hides it again");

    // The JSON editor: the + key menu adds the Glint key, which then has its own pill and offers the glint values.
    let d = tempfile::tempdir().unwrap();
    let mut h = editor(d.path(), &[("parallax", json!(true))]);
    h.get_by_label("+ key").click();
    h.run();
    h.get_by_label_contains("Glint").click();
    h.run();
    assert_eq!(stored(&h, "glint_on"), Some(json!(true)));
    assert!(!has(&h, "Glint settings"), "the editor has no cards");
    h.get_by_label("+ key").click();
    h.run();
    h.get_by_label("Screen-space scale");
}

#[test]
fn parallax_puts_displacement_scale_under_roughness_scale() {
    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(d.path(), &[]));
    assert!(
        !has(&h, "Displacement scale"),
        "no row while Parallax is off"
    );
    h.get_by_label("Parallax").click();
    h.run();
    assert!(!has(&h, "Parallax settings"), "Parallax has no card");
    // egui 0.37: each row's box carries the row's name too; the rows are compared by their Labels.
    let rough = widget(&h, Role::Label, "Roughness scale").rect();
    let disp = widget(&h, Role::Label, "Displacement scale").rect();
    let features = h.get_by_label("Features").rect();
    assert!(
        disp.min.y > rough.max.y - 1.0 && (disp.min.x - rough.min.x).abs() < 1.0,
        "under Roughness scale: {rough:?} {disp:?}"
    );
    assert!(disp.max.y < features.min.y, "inside the Material card");
    // The row edits the same key as the old card did, in the same number format.
    h.state_mut()
        .set_json_value(SET, "displacement_scale", Some(json!(0.4)));
    h.run();
    assert!(h.query_all_by_label("reset").next().is_some());
    type_value(&mut h, "0.4", "0.7");
    assert_eq!(stored(&h, "displacement_scale"), Some(json!(0.7)));
    assert_eq!(written(&h)["displacement_scale"], json!(0.7));
    h.get_by_label("Parallax").click();
    h.run();
    assert!(!has(&h, "Parallax settings"));

    // The JSON editor keeps its own pill for the key.
    let d = tempfile::tempdir().unwrap();
    let mut h = editor(
        d.path(),
        &[
            ("parallax", json!(true)),
            ("displacement_scale", json!(0.4)),
        ],
    );
    assert!(!has(&h, "Parallax settings"));
    widget(&h, Role::SpinButton, "Displacement scale");
    type_value(&mut h, "0.4", "0.7");
    assert_eq!(stored(&h, "displacement_scale"), Some(json!(0.7)));
    assert_eq!(written(&h)["displacement_scale"], json!(0.7));
}

#[test]
fn a_feature_off_with_stored_values_says_kept_not_used() {
    // Glint: the card stays, with the line; the values stay as they were.
    let values = [
        ("glint.screen_space_scale", json!(2.0)),
        ("glint.microfacet_roughness", json!(0.3)),
    ];
    let mut edits = vec![("glint_on", json!(true))];
    edits.extend(values.clone());
    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(d.path(), &edits));
    assert!(!has(&h, KEPT));
    h.get_by_label("Glint").click();
    h.run();
    h.get_by_label("Glint settings");
    h.get_by_label(KEPT);
    widget(&h, Role::SpinButton, "Screen-space scale");
    widget(&h, Role::SpinButton, "Microfacet roughness");
    for (k, v) in &values {
        assert_eq!(stored(&h, k).as_ref(), Some(v), "{k} is kept as written");
    }
    assert!(written(&h).get("glint").is_none(), "off: nothing written");
    // The rows reset: the first reset removes its value only, and the writer still writes no glint.
    h.query_all_by_label("reset").next().unwrap().click();
    h.run();
    assert_eq!(stored(&h, "glint.screen_space_scale"), None);
    assert_eq!(
        stored(&h, "glint.microfacet_roughness"),
        Some(json!(0.3)),
        "the other value is untouched"
    );
    assert!(written(&h).get("glint").is_none());
    h.state_mut()
        .set_json_value(SET, "glint.screen_space_scale", Some(json!(2.0)));
    h.run();
    h.get_by_label("Glint").click();
    h.run();
    assert!(!has(&h, KEPT));
    widget(&h, Role::SpinButton, "Screen-space scale");

    // Parallax: the Displacement scale row stays, with the line.
    let d = tempfile::tempdir().unwrap();
    let mut h = panel(model(
        d.path(),
        &[
            ("parallax", json!(true)),
            ("displacement_scale", json!(0.4)),
        ],
    ));
    assert!(!has(&h, KEPT));
    h.get_by_label("Parallax").click();
    h.run();
    widget(&h, Role::SpinButton, "Displacement scale");
    h.get_by_label(KEPT);
    assert_eq!(stored(&h, "displacement_scale"), Some(json!(0.4)));
    assert!(written(&h).get("displacement_scale").is_none());

    // Subsurface (its colour is a field of the card) and a card that never had values: nothing to keep.
    let d = tempfile::tempdir().unwrap();
    let h = panel(model(
        d.path(),
        &[("subsurface_color", json!([0.5, 0.5, 0.5]))],
    ));
    h.get_by_label(KEPT);
    let d = tempfile::tempdir().unwrap();
    let h = panel(model(d.path(), &[("multilayer", json!(true))]));
    assert!(!has(&h, KEPT));

    // The JSON editor: the key's pill says so.
    let d = tempfile::tempdir().unwrap();
    let h = editor(d.path(), &[("displacement_scale", json!(0.4))]);
    h.get_by_label(KEPT);
    let d = tempfile::tempdir().unwrap();
    let h = editor(
        d.path(),
        &[
            ("parallax", json!(true)),
            ("displacement_scale", json!(0.4)),
        ],
    );
    assert!(!has(&h, KEPT));
}
