use crate::support;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::AppModel;
use support::*;

fn harness(model: AppModel) -> Harness<'static, AppModel> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 900.0))
        .build_ui_state(
            |ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model),
            model,
        );
    h
}

#[test]
fn the_sets_column_shows_badges_and_the_new_set_area() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened(d.path()));
    instant_tooltips(&h);
    h.run();
    assert!(
        h.query_by_label("Defaults").is_none(),
        "the default block is fixed: no Defaults card"
    );
    h.get_by_label("landscape/rock01");
    // Note BM: the fixture is a PBR set under textures/landscape: PBR Landscape, no block yet. Layout v2 A5: the
    // pill says the kind, its hover the long badge.
    h.get_by_label("PBR Landscape").hover();
    h.run();
    h.run();
    h.get_by_label_contains(sdc_gui::model::sets::BADGE_PBR_LANDSCAPE_PGP_ONLY);
    h.get_by_label_contains("Drop here to start a new set");
}

#[test]
fn the_textures_header_offers_the_on_its_own_filter() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened(d.path()));
    h.run();
    h.get_by_label_contains("On its own");
}

#[test]
fn the_rename_dialog_shows_a_collision_and_renames_on_a_free_name() {
    use sdc_gui::model::sets::set_views;
    use sdc_gui::ui::sets_column::Pending;
    use sdc_gui::ui::State;
    let d = tempfile::tempdir().unwrap();
    let model = pbr_opened(d.path());
    let ids: Vec<String> = set_views(&model).into_iter().map(|v| v.id).collect();
    assert!(ids.len() >= 2, "the fixture has two sets: {ids:?}");
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 900.0))
        .build_ui_state(
            |ui, (model, state): &mut (AppModel, State)| sdc_gui::ui::draw_with(ui, model, state),
            (model, State::default()),
        );
    h.state_mut().1.drops.pending = Some(Pending::Rename {
        id: ids[0].clone(),
        text: String::new(),
        error: None,
    });
    h.run();
    h.get_by_label_contains("Rename ");
    h.query_all_by_role(eframe::egui::accesskit::Role::TextInput)
        .last()
        .expect("the rename field")
        .type_text(&ids[1]);
    h.run();
    h.get_by_label("OK").click();
    h.run();
    h.get_by_label_contains("already");
    // A free name renames and closes the dialog.
    if let Some(Pending::Rename { text, .. }) = &mut h.state_mut().1.drops.pending {
        text.clear();
    }
    h.run();
    h.query_all_by_role(eframe::egui::accesskit::Role::TextInput)
        .last()
        .expect("the rename field")
        .type_text("renamed-set");
    h.run();
    use eframe::egui::accesskit::Role;
    assert!(
        h.query_by_role_and_label(Role::TextInput, "New set name")
            .is_some(),
        "the check below sees the dialog's field"
    );
    h.get_by_label("OK").click();
    h.run();
    // The dialog is gone; the header Undo, named `Undo: Rename …` (E28), is not it.
    assert!(h
        .query_by_role_and_label(Role::TextInput, "New set name")
        .is_none());
    let shown = |h: &Harness<'static, (AppModel, State)>| -> Vec<String> {
        set_views(&h.state().0).into_iter().map(|v| v.id).collect()
    };
    assert_eq!(shown(&h), ids, "one card for the set until the plan lands");
    idle(&mut h.state_mut().0);
    let after = shown(&h);
    assert!(after.contains(&"renamed-set".to_string()), "{after:?}");
    assert!(!after.contains(&ids[0]), "{after:?}");
}

#[test]
fn the_set_editor_shows_slot_rows_alpha_and_slot_commands() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    let key = m
        .sets
        .iter()
        .find(|s| s.key.ends_with("landscape/rock01"))
        .unwrap()
        .key
        .clone();
    m.select_set(&key);
    // Tall enough for the packed card's fill rows, which push the commands button down.
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 1200.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run();
    for label in [
        "Diffuse",
        "Normal",
        "RMAOS",
        "Height (slot 4)",
        "Emissive (slot 3)",
        "Subsurface / Coat diffuse (slot 8)",
        "Coat normal / Fuzz (slot 7)",
    ] {
        // The Match row repeats the Diffuse/Normal slot names as its row labels.
        assert!(h.query_all_by_label(label).next().is_some(), "{label}");
    }
    assert!(
        h.query_by_label("Skin (slot 3)").is_none(),
        "the PBR shader has no _sk slot (F1 spec §5)"
    );
    h.get_by_label_contains("Slot alpha type: ");
    // A combo box exposes its text as a value, not a label.
    assert!(
        h.query_all_by_role(eframe::egui::accesskit::Role::ComboBox)
            .any(|n| n.value().as_deref() == Some("BC7 · sRGB")),
        "the diffuse card shows its preset"
    );
    h.get_by_label("Slot commands…").click();
    h.run();
    h.get_by_label_contains("Slot commands: landscape/rock01");
    assert!(
        h.query_all_by_role(eframe::egui::accesskit::Role::ComboBox)
            .any(|n| n.value().as_deref() == Some("From this set")),
        "every slot starts as From this set"
    );
}

#[test]
fn alpha_and_format_edit_the_diffuse_in_one_step_each() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let diffuse = m
        .items
        .iter()
        .find(|i| i.name == "rock01.png")
        .unwrap()
        .key
        .clone();
    m.set_alpha(&diffuse, engine::config::AlphaPolicy::Remove);
    assert_eq!(
        m.project
            .as_ref()
            .unwrap()
            .file_value(&diffuse, "alpha.policy"),
        Some(serde_json::json!("remove"))
    );
    assert_eq!(m.undo_label(), Some("Alpha"));
    m.undo();
    assert_eq!(
        m.project
            .as_ref()
            .unwrap()
            .file_value(&diffuse, "alpha.policy"),
        None
    );
    m.set_format(
        &diffuse,
        engine::config::Format::Bc1,
        engine::config::ColorTag::Srgb,
    );
    let p = m.project.as_ref().unwrap();
    assert_eq!(
        p.file_value(&diffuse, "format"),
        Some(serde_json::json!("bc1"))
    );
    assert_eq!(
        p.file_value(&diffuse, "color.tag"),
        Some(serde_json::json!("srgb"))
    );
    m.undo();
    let p = m.project.as_ref().unwrap();
    assert_eq!(
        p.file_value(&diffuse, "format"),
        None,
        "both fields undo together"
    );
    assert_eq!(p.file_value(&diffuse, "color.tag"), None);
}

#[test]
fn a_bad_slot_path_is_refused_with_the_reason() {
    use sdc_gui::model::sets::SlotCommand;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    assert!(m
        .set_slot_command("landscape/rock01", 3, SlotCommand::Path(r"..\x.dds".into()))
        .is_err());
    assert!(m
        .set_slot_command(
            "landscape/rock01",
            3,
            SlotCommand::Path(r"effects\white.png".into())
        )
        .is_err());
    m.set_slot_command(
        "landscape/rock01",
        3,
        SlotCommand::Path(r"effects\white.dds".into()),
    )
    .unwrap();
    m.set_slot_command("landscape/rock01", 5, SlotCommand::Clear)
        .unwrap();
    let e = m
        .sets_doc
        .as_ref()
        .unwrap()
        .entries()
        .iter()
        .find(|&e| e.id == "landscape/rock01")
        .cloned()
        .unwrap();
    assert_eq!(e.settings["slot3"], serde_json::json!(r"effects\white.dds"));
    assert_eq!(e.settings["slot5"], serde_json::json!(""));
}

/// DECISIONS P13 (owner, 2026-10-14): a typed leading `\` or `/` is dropped, not refused.
#[test]
fn a_typed_leading_backslash_is_dropped_from_set_paths() {
    use sdc_gui::model::sets::SlotCommand;
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_slot_command(
        "landscape/rock01",
        3,
        SlotCommand::Path(r"\effects\white.dds".into()),
    )
    .unwrap();
    m.set_json_value(
        "landscape/rock01",
        "match2",
        Some(json!(r"/landscape\rock01_n")),
    );
    m.set_json_value("landscape/rock01", "path_contains", Some(json!(r"\rock")));
    m.set_output_name("landscape/rock01", Some(r"\steel"))
        .unwrap();
    let e = m
        .sets_doc
        .as_ref()
        .unwrap()
        .entries()
        .iter()
        .find(|&e| e.id == "landscape/rock01")
        .cloned()
        .unwrap();
    assert_eq!(e.settings["slot3"], json!(r"effects\white.dds"));
    assert_eq!(e.settings["match2"], json!(r"landscape\rock01_n"));
    assert_eq!(e.settings["rename"], json!("steel"));
    // Not a path: a leading `\` there means "a whole folder name", so it stays.
    assert_eq!(e.settings["path_contains"], json!(r"\rock"));
}

#[test]
fn a_member_links_back_to_its_set() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let diffuse = m
        .items
        .iter()
        .find(|i| i.name == "rock01.png")
        .unwrap()
        .key
        .clone();
    m.select_item(&diffuse);
    let mut h = harness(m);
    h.run();
    h.get_by_label_contains("← ").click();
    h.run();
    assert!(matches!(
        h.state().selection,
        sdc_gui::model::Selection::Set(_)
    ));
}

fn rock_selected(m: &mut AppModel) {
    let key = m
        .sets
        .iter()
        .find(|s| s.key.ends_with("landscape/rock01"))
        .unwrap()
        .key
        .clone();
    m.select_set(&key);
}

fn rock_settings(
    h: &Harness<'static, AppModel>,
) -> std::collections::BTreeMap<String, serde_json::Value> {
    h.state()
        .sets_doc
        .as_ref()
        .unwrap()
        .entries()
        .iter()
        .find(|&e| e.id == "landscape/rock01")
        .cloned()
        .map(|e| e.settings.into_iter().collect())
        .unwrap_or_default() // no entry yet = nothing written
}

/// Note FB2: the groups sit under the slot rows in one scrolling column, so a control can be below the fold; scroll
/// it into view as a user would before clicking or hovering it.
fn reveal(h: &mut Harness<'static, AppModel>, label: &str) {
    h.get_by_label(label).scroll_to_me();
    h.run();
}

#[test]
fn feature_toggles_grey_their_exclusions_and_reveal_their_groups() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    rock_selected(&mut m);
    let mut h = harness(m);
    h.run();
    widget(
        &h,
        eframe::egui::accesskit::Role::SpinButton,
        "Specular level",
    );
    assert!(
        h.query_by_label("Displacement scale").is_none(),
        "parallax group hidden while off"
    );
    reveal(&mut h, "Parallax");
    h.get_by_label("Parallax").click();
    h.run();
    widget(
        &h,
        eframe::egui::accesskit::Role::SpinButton,
        "Displacement scale",
    );
    reveal(&mut h, "Hair");
    h.get_by_label("Hair").click();
    h.run();
    let s = rock_settings(&h);
    assert_eq!(s["parallax"], serde_json::json!(true));
    assert!(
        !s.contains_key("hair"),
        "hair is greyed while parallax is on"
    );
}

fn spin_values(h: &Harness<'static, AppModel>) -> Vec<String> {
    h.query_all_by_role(eframe::egui::accesskit::Role::SpinButton)
        .filter_map(|n| n.value())
        .collect()
}

#[test]
fn an_unset_number_shows_the_fixed_default_and_an_edit_is_the_sets_own() {
    use sdc_gui::pgp::settings::GLINT_DEFAULTS;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    rock_selected(&mut m);
    let mut h = harness(m);
    h.run();
    assert!(
        h.query_by_label("Defaults").is_none(),
        "there is no Defaults editor"
    );
    let v = spin_values(&h);
    assert!(v.contains(&"0.04".to_string()), "specular level: {v:?}");
    assert!(v.contains(&"1.0".to_string()), "roughness scale: {v:?}");
    assert!(
        h.query_by_label("reset").is_none(),
        "no reset while nothing is the set's own"
    );
    // An edit is the set's own: the reset button appears, and clicking it removes the key.
    h.state_mut().set_json_value(
        "landscape/rock01",
        "roughness_scale",
        Some(serde_json::json!(0.5)),
    );
    h.run();
    assert!(spin_values(&h).contains(&"0.5".to_string()));
    assert_eq!(h.query_all_by_label("reset").count(), 1);
    // The Output files group above the rows moved the button below the 900 px window: scroll to it first.
    h.get_by_label("reset").scroll_to_me();
    h.run();
    h.get_by_label("reset").click();
    h.run();
    assert!(!rock_settings(&h).contains_key("roughness_scale"));
    assert!(h.query_by_label("reset").is_none());
    // The dependent groups show their defaults too: displacement scale, and the four glint values.
    let mut m = pbr_opened_plain(tempfile::tempdir().unwrap().path());
    rock_selected(&mut m);
    m.set_json_value(
        "landscape/rock01",
        "parallax",
        Some(serde_json::json!(true)),
    );
    let mut h = harness(m);
    h.run();
    assert!(
        spin_values(&h).contains(&"1.0".to_string()),
        "displacement scale"
    );
    reveal(&mut h, "Parallax");
    h.get_by_label("Parallax").click();
    h.run();
    reveal(&mut h, "Glint");
    h.get_by_label("Glint").click();
    h.run();
    let v = spin_values(&h);
    for (key, x) in GLINT_DEFAULTS {
        let t = sdc_gui::pgp::schema::spec(key).unwrap().drag.format(x);
        assert!(v.contains(&t), "glint default {t} in {v:?}");
    }
}

/// The PGPatcher panel of `landscape/rock01` alone.
fn panel_harness(m: AppModel) -> Harness<'static, AppModel> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(700.0, 900.0))
        .build_ui_state(
            |ui, m: &mut AppModel| sdc_gui::ui::pgp_fields::panel(ui, m, "landscape/rock01"),
            m,
        );
    h
}

/// Focus the number box showing `shown` and select its text (egui_kittest's DragValue pattern). If the accesskit
/// `focus()` does not put the DragValue into text editing, replace it with `.click()`: a plain click on a DragValue
/// requests focus.
fn focus_spin(h: &mut Harness<'static, AppModel>, shown: &str) {
    h.query_all_by_role(eframe::egui::accesskit::Role::SpinButton)
        .find(|n| n.value().as_deref() == Some(shown))
        .unwrap_or_else(|| panic!("no number box shows {shown}: {:?}", spin_values(h)))
        .focus();
    h.run();
    h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, eframe::egui::Key::A);
    h.run();
}

/// Type one character into the focused widget. Text events go to the focused widget, whichever node sends them.
fn type_char(h: &Harness<'static, AppModel>, c: char) {
    h.query_all_by_role(eframe::egui::accesskit::Role::SpinButton)
        .next()
        .expect("a number box")
        .type_text(&c.to_string());
}

/// F1 spec §2: egui clamps a drag to the range the box reports, so the range is the drag test.
#[test]
fn every_number_box_reports_its_range() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_json_value(
        "landscape/rock01",
        "multilayer",
        Some(serde_json::json!(true)),
    );
    m.set_json_value(
        "landscape/rock01",
        "coat_strength",
        Some(serde_json::json!(0.5)),
    );
    let mut h = panel_harness(m);
    h.run();
    let spins: Vec<_> = h
        .query_all_by_role(eframe::egui::accesskit::Role::SpinButton)
        .map(|n| {
            let a = n.accesskit_node();
            (n.value(), a.min_numeric_value(), a.max_numeric_value())
        })
        .collect();
    assert!(spins.len() >= 5, "{spins:?}");
    for (v, min, max) in &spins {
        assert_eq!(*min, Some(0.0), "{v:?}");
        let unit = v.as_deref() == Some("0.5");
        // The coat colour's R/G/B boxes (now in the main view, AJ1) run 0-10 (AG133).
        let want = if unit { Some(1.0) } else { None };
        assert!(*max == want || *max == Some(10.0), "{v:?} {max:?}");
    }
}

/// F1 spec §2: a typed value outside the range is clamped, and the box says so for that frame.
#[test]
fn typed_values_clamp_and_say_so() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_json_value(
        "landscape/rock01",
        "multilayer",
        Some(serde_json::json!(true)),
    );
    let mut h = panel_harness(m);
    h.run();
    // roughness_scale shows its fixed default 1.0.
    focus_spin(&mut h, "1.0");
    type_char(&h, '-');
    h.run();
    type_char(&h, '5');
    h.step();
    h.get_by_label("clamped to ≥ 0");
    h.key_press(eframe::egui::Key::Enter);
    h.run();
    assert_eq!(rock_settings(&h)["roughness_scale"], serde_json::json!(0.0));
    // coat_strength has no default ("not set"): a 2 becomes 1.
    h.state_mut().set_json_value(
        "landscape/rock01",
        "coat_strength",
        Some(serde_json::json!(0.5)),
    );
    h.run();
    focus_spin(&mut h, "0.5");
    type_char(&h, '2');
    h.step();
    h.get_by_label("clamped to 0–1");
    h.key_press(eframe::egui::Key::Enter);
    h.run();
    assert_eq!(rock_settings(&h)["coat_strength"], serde_json::json!(1.0));
}

/// F1 spec Review Focus 3: a hand-edited value outside the range shows as it is with the note. Drawing it is no
/// edit, so the project stays clean (the writer clamps it on export).
#[test]
fn a_hand_edited_negative_number_shows_as_it_is_and_does_not_dirty_the_project() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_json_value(
        "landscape/rock01",
        "roughness_scale",
        Some(serde_json::json!(-3.0)),
    );
    m.save().unwrap();
    assert!(!m.sets_doc.as_ref().unwrap().is_dirty());
    let mut h = panel_harness(m);
    h.run();
    h.run();
    assert!(
        spin_values(&h).contains(&"-3.0".to_string()),
        "{:?}",
        spin_values(&h)
    );
    h.get_by_label("clamped to ≥ 0");
    assert!(!h.state().sets_doc.as_ref().unwrap().is_dirty());
    assert_eq!(
        rock_settings(&h)["roughness_scale"],
        serde_json::json!(-3.0)
    );
}

#[test]
fn an_unset_number_without_a_default_says_not_set() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    rock_selected(&mut m);
    // The coat numbers have defaults (Note NA5); Inner UV scale has none.
    m.set_json_value(
        "landscape/rock01",
        "multilayer",
        Some(serde_json::json!(true)),
    );
    let mut h = harness(m);
    h.run();
    let n = h.get_by_role_and_label(eframe::egui::accesskit::Role::SpinButton, "Inner UV scale");
    assert_eq!(n.value().as_deref(), Some("not set"));
}

fn rock_with(keys: &[(&str, serde_json::Value)]) -> Harness<'static, AppModel> {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    rock_selected(&mut m);
    for (k, v) in keys {
        m.set_json_value("landscape/rock01", k, Some(v.clone()));
    }
    let mut h = harness(m);
    h.run();
    // Layout v2 A3: the selector is the first row of the Subsurface group, which is closed while Subsurface is off.
    if subsurface_combo(&h).is_none() {
        reveal(&mut h, "Subsurface");
        h.get_by_label("Subsurface").click();
        h.run();
    }
    h
}

/// The Subsurface selector (AG101): a combo box named by its value.
fn subsurface_combo<'a>(h: &'a Harness<'static, AppModel>) -> Option<egui_kittest::Node<'a>> {
    let names = ["Off", "Standard", "Foliage"];
    h.query_all_by_role(eframe::egui::accesskit::Role::ComboBox)
        .find(|n| n.value().is_some_and(|v| names.contains(&v.as_str())))
}

fn disabled(h: &Harness<'static, AppModel>, label: &str) -> bool {
    if label == "Subsurface" {
        return subsurface_combo(h).unwrap().accesskit_node().is_disabled();
    }
    h.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn multilayer_and_subsurface_exclude_each_other() {
    let h = rock_with(&[("subsurface", serde_json::json!(true))]);
    assert!(disabled(&h, "Multilayer (coat)"));
    assert!(
        !disabled(&h, "Subsurface"),
        "the one that is on can be turned off"
    );
    let h = rock_with(&[("multilayer", serde_json::json!(true))]);
    assert!(disabled(&h, "Subsurface"));
}

#[test]
fn hair_greys_the_six_features_it_excludes() {
    let h = rock_with(&[("hair", serde_json::json!(true))]);
    for l in [
        "Emissive",
        "Parallax",
        "Subsurface",
        "Multilayer (coat)",
        "Glint",
        "Fuzz",
    ] {
        assert!(disabled(&h, l), "{l} is greyed while hair is on");
    }
    assert!(!disabled(&h, "Hair"));
}

#[test]
fn unticking_a_switch_removes_its_key() {
    let mut h = rock_with(&[("parallax", serde_json::json!(true))]);
    reveal(&mut h, "Parallax");
    h.get_by_label("Parallax").click();
    h.run();
    assert!(!rock_settings(&h).contains_key("parallax"));
}

#[test]
fn the_tri_buttons_write_true_false_and_remove() {
    let mut h = rock_with(&[]);
    // The header and its rows are low in the set editor's scroll area: bring each into view before clicking.
    h.get_by_label("Advanced TruePBR settings").scroll_to_me();
    h.run();
    h.get_by_label("Advanced TruePBR settings").click();
    h.run();
    // The first Tri row under Advanced TruePBR settings is vertex_colors. Layout v2 A3: group headers show "on" and
    // "off" as plain labels, so the Tri buttons are the first that are not.
    let label = eframe::egui::accesskit::Role::Label;
    h.query_all_by_label("on")
        .find(|n| n.accesskit_node().role() != label)
        .unwrap()
        .scroll_to_me();
    h.run();
    h.query_all_by_label("on")
        .find(|n| n.accesskit_node().role() != label)
        .unwrap()
        .click();
    h.run();
    assert_eq!(rock_settings(&h)["vertex_colors"], serde_json::json!(true));
    h.query_all_by_label("off")
        .find(|n| n.accesskit_node().role() != label)
        .unwrap()
        .click();
    h.run();
    assert_eq!(rock_settings(&h)["vertex_colors"], serde_json::json!(false));
    h.query_all_by_label("not set").next().unwrap().click();
    h.run();
    assert!(!rock_settings(&h).contains_key("vertex_colors"));
}

#[test]
fn an_empty_json_name_restores_the_default() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let default = sdc_gui::model::pbr_export::json_name(&m);
    m.set_json_name("rock-pack");
    m.set_json_name("  ");
    assert_eq!(sdc_gui::model::pbr_export::json_name(&m), default);
    assert_eq!(m.sets_doc.as_ref().unwrap().json_name(), None);
}

#[test]
fn the_json_name_is_editable_and_undoable() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_json_name("rock-pack");
    assert_eq!(sdc_gui::model::pbr_export::json_name(&m), "rock-pack");
    m.undo();
    assert_eq!(sdc_gui::model::pbr_export::json_name(&m), "textures");
}

#[test]
fn glint_and_fuzz_switch_the_gui_keys_and_exclude_each_other() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    rock_selected(&mut m);
    let mut h = harness(m);
    h.run();
    assert!(h.query_by_label("Screen-space scale").is_none());
    reveal(&mut h, "Glint");
    h.get_by_label("Glint").click();
    h.run();
    widget(
        &h,
        eframe::egui::accesskit::Role::SpinButton,
        "Screen-space scale",
    );
    let s = rock_settings(&h);
    assert_eq!(s["glint_on"], serde_json::json!(true));
    assert!(
        !s.contains_key("glint"),
        "the switch never writes the table key"
    );
    reveal(&mut h, "Fuzz");
    h.get_by_label("Fuzz").click();
    h.run();
    assert!(
        !rock_settings(&h).contains_key("fuzz_on"),
        "fuzz is greyed while glint is on"
    );
}

#[test]
fn colours_are_edited_as_a_float_per_channel() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    rock_selected(&mut m);
    m.set_json_value(
        "landscape/rock01",
        "emissive",
        Some(serde_json::json!(true)),
    );
    m.set_json_value(
        "landscape/rock01",
        "emissive_color",
        Some(serde_json::json!([10, 20, 30])),
    );
    let mut h = harness(m);
    h.run();
    h.get_by_label("Emissive colour");
    // AG133: an old 0-255 colour shows as value/255, one float per channel.
    for v in ["0.039", "0.078", "0.118"] {
        assert!(
            h.query_all_by_role(eframe::egui::accesskit::Role::SpinButton)
                .any(|n| n.value().as_deref() == Some(v)),
            "a drag value shows {v}"
        );
    }
}

/// Tooltips show at once, so a hover needs no waiting.
fn instant_tooltips(h: &Harness<'static, AppModel>) {
    h.ctx.global_style_mut(|s| {
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
}

#[test]
fn a_filled_coat_slot_greys_fuzz_with_its_reason() {
    use sdc_gui::model::sets::{set_views, SlotFill, SlotKind};
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/landscape");
    std::fs::create_dir_all(&r).unwrap();
    image::ImageBuffer::from_fn(64, 64, |_, _| image::Rgb([128u8, 128, 255]))
        .save(r.join("rock01_cnr.png"))
        .unwrap();
    let mut m = pbr_opened_plain(d.path());
    rock_selected(&mut m);
    let v = set_views(&m)
        .into_iter()
        .find(|v| v.id == "landscape/rock01")
        .unwrap();
    assert!(
        !matches!(v.slots.get(&SlotKind::Coat), None | Some(SlotFill::Empty)),
        "the fixture puts _cnr in the coat slot: {:?}",
        v.slots
    );
    let mut h = harness(m);
    instant_tooltips(&h);
    h.run();
    reveal(&mut h, "Fuzz");
    let fuzz = h.get_by_label("Fuzz");
    assert!(
        fuzz.accesskit_node().is_disabled(),
        "fuzz is greyed while the coat slot is filled"
    );
    assert!(
        h.query_by_label_contains("the set has a coat normal")
            .is_none(),
        "the reason shows only on hover"
    );
    fuzz.hover();
    h.run();
    h.run();
    assert!(
        h.query_by_label_contains("the set has a coat normal (_cnr)")
            .is_some(),
        "the reason shows on hover"
    );
    // The coat normal switch is not greyed by this (only by a filled fuzz slot).
    assert!(!h
        .get_by_label("Multilayer (coat)")
        .accesskit_node()
        .is_disabled());
}

#[test]
fn a_read_only_sets_doc_disables_the_controls_and_explains_why() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    // A sets document that failed to parse is read-only.
    let bad = d.path().join("bad");
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(bad.join("sdc-project.toml"), "this is = = not toml\n").unwrap();
    m.sets_doc = Some(sdc_gui::sets_doc::SetsDoc::open(&bad));
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(700.0, 500.0))
        .build_ui_state(
            |ui, m: &mut AppModel| sdc_gui::ui::pgp_fields::panel(ui, m, "landscape/rock01"),
            m,
        );
    instant_tooltips(&h);
    h.run();
    let n = h.get_by_label("Parallax");
    assert!(n.accesskit_node().is_disabled(), "the control is disabled");
    n.hover();
    h.run();
    h.run();
    assert!(
        h.query_by_label_contains("sdc-project.toml").is_some(),
        "the reason shows on hover"
    );
}

#[test]
fn a_filled_fuzz_slot_greys_the_coat_normal_switch() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/landscape");
    std::fs::create_dir_all(&r).unwrap();
    image::ImageBuffer::from_fn(64, 64, |_, _| image::Rgb([200u8, 200, 200]))
        .save(r.join("rock01_f.png"))
        .unwrap();
    let mut m = pbr_opened(d.path());
    rock_selected(&mut m);
    m.set_json_value(
        "landscape/rock01",
        "multilayer",
        Some(serde_json::json!(true)),
    );
    let mut h = harness(m);
    h.run();
    let node = h.get_by_label("Coat normal (_cnr)");
    assert!(node.accesskit_node().is_disabled());
    assert!(!h
        .get_by_label("Coat diffuse")
        .accesskit_node()
        .is_disabled());
}

/// F1 spec §4: PGPatcher keys are in the TruePBR box, not on the Also export tab (Note JI2).
#[test]
fn the_header_has_the_json_editor_and_the_also_export_tab_has_no_pgpatcher_keys() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    rock_selected(&mut m);
    let mut h = harness(m);
    h.run();
    // Note JI2: the set panel's second tab is Also export (no drawer body); the TruePBR box is on its Material tab.
    // Both launchers are on screen when Tools opens over the Material tab.
    h.get_by_label("Tools").click();
    h.run();
    h.get_by_label("Material: PGPatcher JSON editor…");
    h.get_by_label(sdc_gui::ui::header::JSON_EDITOR);
    h.key_press(eframe::egui::Key::Escape);
    h.run();
    h.get_by_role_and_label(eframe::egui::accesskit::Role::Button, "Also export")
        .click();
    h.run();
    // R14: the editor is available from the header.
    h.get_by_label("Tools").click();
    h.run();
    h.get_by_label(sdc_gui::ui::header::JSON_EDITOR);
    // Close the menu again before the tab checks.
    h.key_press(eframe::egui::Key::Escape);
    h.run();
    h.get_by_label("All sets in this project");
    assert!(h.query_by_label_contains("Preset inspector").is_none());
    assert!(h.query_by_label_contains("PGPatcher (advanced)").is_none());
    assert!(h.query_by_label("Advanced TruePBR settings").is_none());
    h.get_by_role_and_label(eframe::egui::accesskit::Role::Button, "Material")
        .click();
    h.run();
    h.get_by_label("Advanced TruePBR settings");
}

/// F1 spec §4, §6 "Layout": nif_filter, rename and the locks are under "Advanced TruePBR settings", collapsed by
/// default; match1–match8 are only in the Match row. PGPatcher deprecates `path_contains`, so it is offered
/// only on a set that already has one (Note IZ2).
#[test]
fn advanced_truepbr_settings_are_collapsed_and_hold_the_advanced_keys() {
    let d = tempfile::tempdir().unwrap();
    let mut h = panel_harness(pbr_opened(d.path()));
    h.run();
    for l in [
        "Path contains",
        "Mesh path contains",
        "Rename",
        "Lock diffuse",
    ] {
        assert!(
            h.query_by_label(l).is_none(),
            "{l} is hidden while collapsed"
        );
    }
    h.get_by_label("Advanced TruePBR settings").click();
    h.run();
    // egui 0.37: a text key's Label and its box share the name; the box is the field.
    for l in ["Mesh path contains", "Rename"] {
        widget(&h, eframe::egui::accesskit::Role::TextInput, l);
    }
    assert!(h.query_by_label("Path contains").is_none());
    h.get_by_label("Lock diffuse");
    assert!(h.query_by_label_contains("Match slot").is_none());
}

/// Note IZ2: a set that already has a `path_contains` still shows its box, so it can be edited or cleared.
#[test]
fn a_set_with_a_path_contains_still_shows_it() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_json_value(
        "landscape/rock01",
        "path_contains",
        Some(serde_json::json!("rock01")),
    );
    let mut h = panel_harness(m);
    h.run();
    h.get_by_label("Advanced TruePBR settings").click();
    h.run();
    widget(
        &h,
        eframe::egui::accesskit::Role::TextInput,
        "Path contains",
    );
}

/// Final review Minor 2 (parked Task 14): the slot cards' Format and the alpha type write `sdc.toml`; while it is read-only
/// they are disabled and say why on hover (the edit would be dropped silently).
#[test]
fn a_read_only_sdc_toml_disables_format_and_alpha_and_explains_why() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    rock_selected(&mut m);
    let bad = d.path().join("bad");
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(bad.join("sdc.toml"), "this is = = not toml\n").unwrap();
    m.project = Some(sdc_gui::project::ProjectDoc::open(&bad));
    assert!(m.project.as_ref().unwrap().read_only());
    let mut h = harness(m);
    instant_tooltips(&h);
    h.run();
    let combos: Vec<_> = h
        .query_all_by_role(eframe::egui::accesskit::Role::ComboBox)
        .filter(|n| {
            n.accesskit_node()
                .value()
                .or(n.accesskit_node().label())
                .is_some_and(|t| t.contains("BC"))
        })
        .collect();
    assert!(!combos.is_empty(), "the slot cards show a format");
    assert!(
        combos.iter().all(|n| n.accesskit_node().is_disabled()),
        "every format is disabled"
    );
    let alpha = h.get_by_label_contains("Slot alpha type: ");
    assert!(alpha.accesskit_node().is_disabled());
    alpha.hover();
    h.run();
    h.run();
    assert!(
        h.query_by_label_contains("sdc.toml is read-only").is_some(),
        "the reason shows on hover"
    );
}

#[test]
fn hovering_a_pills_warning_badge_lists_the_warnings() {
    use engine::codes::{Code, Warning};
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    // The fixture's other sets carry SHADER-MISSING-MAP; only rock01's member warnings are under test.
    for s in m.sets.iter_mut() {
        s.warnings.clear();
    }
    let key = sdc_gui::model::sets::set_views(&m)
        .into_iter()
        .find(|v| v.id == "landscape/rock01")
        .unwrap()
        .members[0]
        .clone();
    let member = m.items.iter_mut().find(|i| i.key == key).unwrap();
    let name = member.name.clone();
    // Two more problems keep the badge's count apart from the other cards' "⚠ 1" (the fixture's PACK-DEFAULTED
    // notes no longer count, review E2).
    member.warnings = vec![
        Warning::new(Code::LossAlphaData, "the alpha would be lost"),
        Warning::new(Code::ChanNotGray, "not grey"),
        Warning::new(Code::LossReencode, "decoded again"),
    ];
    m.invalidate_views();
    let total: usize = sdc_gui::model::sets::set_views(&m)
        .into_iter()
        .find(|v| v.id == "landscape/rock01")
        .unwrap()
        .members
        .iter()
        .filter_map(|k| m.item(k))
        // The badge counts problems, not the fixture's PACK-DEFAULTED notes (review E2).
        .map(|i| {
            i.warnings
                .iter()
                .filter(|w| sdc_gui::model::counts_toward_badge(w))
                .count()
        })
        .sum();
    let mut h = harness(m);
    instant_tooltips(&h);
    h.run();
    // egui 0.37 also names the badge with its hover text; only the shown tooltip counts.
    assert!(
        shown_containing(&h, "the alpha would be lost").is_empty(),
        "the warning shows only on hover"
    );
    h.get_by_label(&format!("⚠ {total}")).hover();
    h.run();
    h.run();
    let line = format!("{name}: LOSS-ALPHA-DATA the alpha would be lost");
    assert_eq!(shown_containing(&h, &line).len(), 1, "{line}");
}

/// Every item of a PBR project carries exactly `ws` as its warnings.
fn with_only_warnings(ws: &[engine::codes::Warning]) -> (tempfile::TempDir, AppModel) {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    for i in m.items.iter_mut() {
        i.warnings = vec![];
    }
    // Set warnings (SHADER-*) count on the pill too.
    for s in m.sets.iter_mut() {
        s.warnings.clear();
    }
    let key = sdc_gui::model::sets::set_views(&m)
        .into_iter()
        .find(|v| v.id == "landscape/rock01")
        .unwrap()
        .members[0]
        .clone();
    m.items.iter_mut().find(|i| i.key == key).unwrap().warnings = ws.to_vec();
    m.invalidate_views();
    (d, m)
}

#[test]
fn an_info_only_warning_shows_no_badge_on_the_pill_or_the_tile() {
    use engine::codes::{Code, Warning};
    let (_d, m) = with_only_warnings(&[Warning::new(Code::DimResized, "dropped")]);
    let mut h = harness(m);
    h.run();
    assert_eq!(
        h.query_all_by_label_contains("⚠").count(),
        0,
        "no amber badge"
    );
}

#[test]
fn a_warning_level_warning_still_shows_the_pill_and_tile_badge() {
    use engine::codes::{Code, Warning};
    let (_d, m) = with_only_warnings(&[
        Warning::new(Code::LossReencode, "re-encoded"),
        Warning::new(Code::DimResized, "dropped"),
    ]);
    let mut h = harness(m);
    h.run();
    // The pill counts the Warning only, not the Info beside it; the tile shows the bare badge.
    h.get_by_label("⚠ 1");
    h.get_by_label("⚠");
}

/// A set's own warnings (`SetView::set_warnings`, the plan's SHADER-* lines) count in its pill's ⚠ badge beside
/// its members' warnings; an Info set line (SHADER-AUTO) does not.
#[test]
fn a_sets_own_warnings_count_in_the_pill_badge() {
    use engine::codes::{Code, Warning};
    let (_d, mut m) = with_only_warnings(&[Warning::new(Code::LossReencode, "re-encoded")]);
    let key = sdc_gui::model::sets::set_views(&m)
        .into_iter()
        .find(|v| v.id == "landscape/rock01")
        .unwrap()
        .key;
    m.sets.iter_mut().find(|s| s.key == key).unwrap().warnings = vec![
        Warning::new(Code::ShaderMissingMap, "the pbr shader needs _rmaos"),
        Warning::new(Code::ShaderAuto, "shader pbr picked automatically (pbr)"),
    ];
    m.invalidate_views();
    let v = sdc_gui::model::sets::set_views(&m)
        .into_iter()
        .find(|v| v.key == key)
        .unwrap();
    assert_eq!(
        v.set_warnings.len(),
        2,
        "the view carries the set's warnings"
    );
    let mut h = harness(m);
    instant_tooltips(&h);
    h.run();
    h.get_by_label("⚠ 2").hover();
    h.run();
    h.run();
    h.get_by_label_contains("landscape/rock01: SHADER-MISSING-MAP the pbr shader needs _rmaos");
}

/// M6 Track E spec §3.1 (Note U2): a `_coat` source in the Subsurface slot titles its card "Coat colour + strength".
#[test]
fn a_coat_source_titles_the_subsurface_card_coat_colour_and_strength() {
    use sdc_gui::model::sets::{card_title, SlotKind, SlotNames};
    let pbr = |slot, key| card_title(slot, key, None, SlotNames::Pbr);
    assert_eq!(
        pbr(SlotKind::Subsurface, "landscape/rock01_s.png"),
        "Subsurface / Coat diffuse"
    );
    assert_eq!(
        pbr(SlotKind::Subsurface, "landscape/rock01_Coat.png"),
        "Coat colour + strength"
    );
    assert_eq!(pbr(SlotKind::Diffuse, "landscape/rock01.png"), "Diffuse");
    let d = tempfile::tempdir().unwrap();
    let r = d.path().join("textures/landscape");
    std::fs::create_dir_all(&r).unwrap();
    image::ImageBuffer::from_fn(64, 64, |x, _| image::Rgba([200u8, 180, 160, (x * 4) as u8]))
        .save(r.join("rock01_coat.png"))
        .unwrap();
    let mut m = pbr_opened(d.path());
    rock_selected(&mut m);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 1200.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run();
    h.get_by_label("Coat colour + strength");
    assert!(h.query_by_label("Subsurface / Coat diffuse").is_none());
    // Final wave Group 2: the Output files line of that file takes the row's title, not the bare slot's name.
    h.get_by_label_contains("Output files").click();
    h.run();
    assert!(
        h.query_by_label_contains("Coat colour + strength: ")
            .is_some(),
        "the _coat output line reads as its row"
    );
    assert!(
        h.query_by_label_contains("Subsurface / Coat diffuse")
            .is_none(),
        "no output line calls the _coat Subsurface"
    );
}

fn text_inputs(h: &Harness<'static, AppModel>) -> Vec<String> {
    h.query_all_by_role(eframe::egui::accesskit::Role::TextInput)
        .filter_map(|n| n.value())
        .collect()
}

/// F1 spec §3.2: the Match row lists the default match1.
#[test]
fn the_match_row_lists_the_default_match1() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    rock_selected(&mut m);
    let mut h = harness(m);
    h.run();
    h.get_by_label("Match");
    assert!(
        text_inputs(&h).contains(&r"landscape\rock01".to_string()),
        "{:?}",
        text_inputs(&h)
    );
    assert!(h.query_by_label_contains("matches nothing").is_none());
}

fn click(h: &mut Harness<'static, AppModel>, label: &str) {
    h.get_by_label(label).click();
    h.step();
    assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
    h.run();
}

fn add_match(h: &mut Harness<'static, AppModel>, entry: &str) {
    h.get_by_label("Add a match").click();
    h.run();
    click(h, entry);
}

/// F1 spec §3.2, §6: × on the diffuse turns it off and the set warns; + adds the normal and brings the derived
/// diffuse back.
#[test]
fn a_removed_match_warns_and_plus_brings_it_back() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    rock_selected(&mut m);
    let mut h = harness(m);
    h.run();
    click(&mut h, "Stop matching on Diffuse");
    assert_eq!(rock_settings(&h)["match1"], serde_json::json!(""));
    // Review E4: the row is also a reason on the set editor's status line, and in the name of the button that marks it;
    // the warning is the other node.
    let of_status_line =
        |l: String| l.ends_with(" — go to the fix") || l.starts_with("That's intended: ");
    assert_eq!(
        h.query_all_by_label_contains("this entry matches nothing")
            .filter(|n| !n.accesskit_node().label().is_some_and(of_status_line))
            .count(),
        1
    );
    add_match(&mut h, "2 · Normal");
    assert_eq!(
        rock_settings(&h)["match2"],
        serde_json::json!(r"landscape\rock01_n")
    );
    assert!(text_inputs(&h).contains(&r"landscape\rock01_n".to_string()));
    assert!(h
        .query_by_label_contains("this entry matches nothing")
        .is_none());
    add_match(&mut h, "1 · Diffuse");
    assert!(
        !rock_settings(&h).contains_key("match1"),
        "back to the derived default"
    );
    assert!(text_inputs(&h).contains(&r"landscape\rock01".to_string()));
}

/// Final wave Group 4 (Important 5): each click on a match is its own Undo step and one Undo takes back the last click
/// only.
#[test]
fn each_match_click_is_one_undo_step() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    rock_selected(&mut m);
    let mut h = harness(m);
    h.run();
    let steps = h.state().history.undo.len();
    add_match(&mut h, "2 · Normal");
    assert_eq!(
        rock_settings(&h)["match2"],
        serde_json::json!(r"landscape\rock01_n"),
        "premise: + turns the normal's match on"
    );
    click(&mut h, "Stop matching on Normal");
    assert!(
        !rock_settings(&h).contains_key("match2"),
        "premise: × turns it off"
    );
    assert_eq!(
        h.state().history.undo.len(),
        steps + 2,
        "two clicks, two Undo steps"
    );
    h.state_mut().undo();
    assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
    h.run();
    assert_eq!(
        rock_settings(&h)["match2"],
        serde_json::json!(r"landscape\rock01_n"),
        "one Undo takes back the second click only"
    );
}

/// The + menu offers every slot without a row. A slot the set fills starts from the set's path for it; an empty slot
/// adds an empty row that warns until a path is typed.
#[test]
fn the_plus_menu_offers_the_free_slots_and_an_empty_slot_adds_an_empty_row() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    rock_selected(&mut m);
    let mut h = harness(m);
    h.run();
    h.get_by_label("Add a match").click();
    h.run();
    for n in 2..=8 {
        h.get_by_label_contains(&format!("{n} · "));
    }
    h.get_by_label("6 · RMAOS").click();
    h.run();
    assert_eq!(
        rock_settings(&h)["match6"],
        serde_json::json!(r"landscape\rock01_rmaos")
    );
    assert!(h.query_by_label_contains(EMPTY_ROW).is_none());
    h.get_by_label("Add a match").click();
    h.run();
    assert!(h.query_by_label_contains("6 · ").is_none(), "already a row");
    h.get_by_label("3 · Emissive").click();
    h.run();
    assert_eq!(rock_settings(&h)["match3"], serde_json::json!(""));
    h.get_by_label_contains(EMPTY_ROW);
    assert!(
        text_inputs(&h).contains(&String::new()),
        "{:?}",
        text_inputs(&h)
    );
}

const EMPTY_ROW: &str = "this row matches nothing until a path is entered";

/// Final review Minor 8: typing into a path box of the Match row. Clearing match1 turns the diffuse match off (`""`),
/// pasting the path back with `.dds` stores it without, and pasting the derived default (with `.dds`) is no edit.
#[test]
fn typing_into_the_match1_row_clears_and_pastes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.save().unwrap();
    rock_selected(&mut m);
    let mut h = harness(m);
    h.run();
    let type_into = |h: &mut Harness<'static, AppModel>, from: &str, to: &str| {
        h.query_all_by_role(eframe::egui::accesskit::Role::TextInput)
            .find(|n| n.value().as_deref() == Some(from))
            .expect("the row")
            .focus();
        h.run();
        h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, eframe::egui::Key::A);
        h.run();
        // Text replaces the selection; Backspace clears it.
        if to.is_empty() {
            h.key_press(eframe::egui::Key::Backspace);
        } else {
            h.event(eframe::egui::Event::Text(to.into()));
        }
        h.run();
        h.key_press(eframe::egui::Key::Enter);
        h.run();
    };
    // The derived default pasted back with .dds is the same path: nothing is written.
    type_into(&mut h, r"landscape\rock01", r"landscape\rock01.dds");
    assert!(!rock_settings(&h).contains_key("match1"));
    assert!(!h.state().sets_doc.as_ref().unwrap().is_dirty());
    type_into(&mut h, r"landscape\rock01", r"landscape\other.dds");
    assert_eq!(
        rock_settings(&h)["match1"],
        serde_json::json!(r"landscape\other")
    );
    type_into(&mut h, r"landscape\other", "");
    assert_eq!(rock_settings(&h)["match1"], serde_json::json!(""));
    h.get_by_label("this entry matches nothing");
}

/// F1 Review Focus 4 (plan): leaving a row unchanged writes nothing: the default match1 does not become a key, and
/// the project stays clean.
#[test]
fn leaving_a_match_unchanged_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.save().unwrap();
    rock_selected(&mut m);
    let mut h = harness(m);
    h.run();
    h.query_all_by_role(eframe::egui::accesskit::Role::TextInput)
        .find(|n| n.value().as_deref() == Some(r"landscape\rock01"))
        .expect("the match1 row")
        .focus();
    h.run();
    h.key_press(eframe::egui::Key::Enter);
    h.run();
    assert!(!rock_settings(&h).contains_key("match1"));
    assert!(!h.state().sets_doc.as_ref().unwrap().is_dirty());
}

/// F1 spec §5: a filled slot the set's shader cannot use stays, and says why on hover.
#[test]
fn a_filled_slot_the_shader_cannot_use_says_why() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_shader("landscape/rock01", Some(engine::shader::Shader::Default));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let v = sdc_gui::model::sets::set_views(&m)
        .into_iter()
        .find(|v| v.id == "landscape/rock01")
        .unwrap();
    assert_eq!(
        v.shader.as_ref().map(|p| p.shader),
        Some(engine::shader::Shader::Default)
    );
    assert!(
        v.slots.contains_key(&sdc_gui::model::sets::SlotKind::Rmaos),
        "the fixture still packs _rmaos under the Default shader: {:?}",
        v.slots
    );
    rock_selected(&mut m);
    let mut h = harness(m);
    instant_tooltips(&h);
    h.run();
    assert!(
        h.query_by_label("Height (slot 4)").is_none(),
        "Default has no height slot"
    );
    // Final review Minor 7: the unusable card is outlined (2 px amber); the same set under its PBR shader is not.
    let mut base = pbr_opened(&d.path().join("base"));
    rock_selected(&mut base);
    let mut hb = harness(base);
    hb.run();
    assert_eq!(
        amber_outlines(&h),
        amber_outlines(&hb) + 1,
        "one card outlined"
    );
    // K11: the Sets column's "RMAOS" chip is not the card.
    let rmaos = outside_sets(&h, "RMAOS");
    rmaos.hover();
    h.run();
    h.run();
    h.get_by_label_contains("the Default shader does not use slot 6");
}

/// The 2 px amber rectangle outlines painted in the last frame (the unusable-slot card stroke, set_editor.rs).
fn amber_outlines(h: &Harness<'static, AppModel>) -> usize {
    use eframe::egui::{Color32, Shape, Stroke};
    fn walk(s: &Shape, n: &mut usize) {
        match s {
            Shape::Rect(r) if r.stroke == Stroke::new(2.0, Color32::from_rgb(230, 160, 30)) => {
                *n += 1
            }
            Shape::Vec(v) => v.iter().for_each(|x| walk(x, n)),
            _ => {}
        }
    }
    let mut n = 0;
    for c in &h.output().shapes {
        walk(&c.shape, &mut n);
    }
    n
}

/// Review fix: a card whose slot holds two members (`_cnr` and `_f`) shows both, names both in its conflict line,
/// and removes either from the card.
fn clash_harness(d: &std::path::Path) -> Harness<'static, AppModel> {
    let r = d.join("textures/landscape");
    std::fs::create_dir_all(&r).unwrap();
    for n in ["rock01_cnr.png", "rock01_f.png"] {
        image::ImageBuffer::from_fn(64, 64, |_, _| image::Rgb([128u8, 128, 255]))
            .save(r.join(n))
            .unwrap();
    }
    let mut m = pbr_opened(d);
    rock_selected(&mut m);
    let mut h = harness(m);
    h.run();
    h
}

fn members(h: &Harness<'static, AppModel>) -> Vec<String> {
    sdc_gui::model::sets::set_views(h.state())
        .into_iter()
        .find(|v| v.id == "landscape/rock01")
        .unwrap()
        .members
}

#[test]
fn a_clashing_slot_card_shows_and_removes_either_member() {
    for name in ["rock01_f.png", "rock01_cnr.png"] {
        let d = tempfile::tempdir().unwrap();
        let mut h = clash_harness(d.path());
        h.get_by_label_contains("rock01_cnr.png and rock01_f.png both use slot 7");
        h.get_by_label("Remove rock01_cnr.png");
        h.get_by_label("Remove rock01_f.png");
        let key = format!("landscape/{name}");
        assert!(members(&h).contains(&key));
        h.get_by_label(&format!("Remove {name}")).click();
        h.run();
        assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
        h.run();
        assert!(!members(&h).contains(&key), "{name} left the set");
        assert!(h.query_by_label_contains("both use slot 7").is_none());
    }
}

/// Ruling 3b-F8: the editor's conflict line and its Remove buttons read what Export's clash reads. A clear or a typed
/// path on slot 7 (`_cnr` + `_f`) or slot 3 (`_g` + `_sk`) leaves one path in the JSON, so the editor shows no conflict
/// and Export has no clash block; before the command both show one.
#[test]
fn a_slot_the_json_overrides_shows_no_conflict_as_export_has_none() {
    use sdc_gui::model::sets::SlotCommand;
    let blocks = |m: &AppModel| -> Vec<String> {
        sdc_gui::model::pbr_export::export_blocks(m)
            .iter()
            .map(|i| i.text.clone())
            .collect()
    };
    let cases = [
        (
            7u8,
            ["rock01_cnr.png", "rock01_f.png"],
            "_cnr and _f both use slot 7",
        ),
        (
            3,
            ["rock01_g.png", "rock01_sk.png"],
            "_g and _sk both use slot 3",
        ),
    ];
    for (n, files, block) in cases {
        let block = format!("landscape/rock01: {block}");
        let line = format!("{} and {} both use slot {n}", files[0], files[1]);
        for cmd in [
            SlotCommand::Clear,
            SlotCommand::Path(r"effects\white.dds".into()),
        ] {
            let d = tempfile::tempdir().unwrap();
            let r = d.path().join("textures/landscape");
            std::fs::create_dir_all(&r).unwrap();
            for f in files {
                image::ImageBuffer::from_fn(64, 64, |_, _| image::Rgb([128u8, 128, 255]))
                    .save(r.join(f))
                    .unwrap();
            }
            let mut m = pbr_opened(d.path());
            if n == 3 {
                // As `pbr_export::emissive_and_skin_sk_clash_on_any_set`: the two are decided by hand.
                let pick = |m: &mut AppModel, f: &str, s: &str| {
                    m.set_field(&format!("landscape/{f}"), "subtype", serde_json::json!(s))
                };
                pick(&mut m, files[0], "glow");
                pick(&mut m, files[1], "skin_sk");
                assert!(m.wait_idle(std::time::Duration::from_secs(60)));
            }
            rock_selected(&mut m);
            let mut h = harness(m);
            h.run();
            h.get_by_label_contains(&line);
            for f in files {
                h.get_by_label(&format!("Remove {f}"));
            }
            assert!(
                blocks(h.state()).contains(&block),
                "premise ({cmd:?}): {:?}",
                blocks(h.state())
            );
            h.state_mut()
                .set_slot_command("landscape/rock01", n, cmd.clone())
                .unwrap();
            assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
            h.run();
            assert!(
                !blocks(h.state()).contains(&block),
                "{cmd:?}: {:?}",
                blocks(h.state())
            );
            assert!(
                h.query_by_label_contains(&format!("both use slot {n}"))
                    .is_none(),
                "{cmd:?}: the editor shows a conflict Export does not have"
            );
            for f in files {
                assert!(
                    h.query_by_label(&format!("Remove {f}")).is_none(),
                    "{cmd:?}: Remove {f} is offered"
                );
            }
        }
    }
}

/// PBR grass design §4.3: a pbr_grass panel has no emissive, parallax, hair, coat, glint or fuzz switch, keeps the
/// grass keys, and the Subsurface selector's Off removes the stored key (no grass default since AS8).
#[test]
fn a_pbr_grass_panel_shows_only_the_grass_keys() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_shader("landscape/rock01", Some(engine::shader::Shader::PbrGrass));
    m.set_json_value(
        "landscape/rock01",
        "subsurface",
        Some(serde_json::json!(true)),
    );
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let mut h = panel_harness(m);
    h.run();
    for gone in [
        "Emissive",
        "Parallax",
        "Hair",
        "Multilayer (coat)",
        "Glint",
        "Fuzz",
    ] {
        assert!(
            h.query_by_label(gone).is_none(),
            "{gone} is hidden on PBR grass"
        );
    }
    widget(
        &h,
        eframe::egui::accesskit::Role::SpinButton,
        "Roughness scale",
    );
    widget(
        &h,
        eframe::egui::accesskit::Role::SpinButton,
        "Specular level",
    );
    // DECISIONS AS8: main's selector replaces the checkbox; without an `_s` nothing turns it back on, so Off removes it.
    h.query_all_by_role(eframe::egui::accesskit::Role::ComboBox)
        .find(|n| n.value().as_deref() == Some("Standard"))
        .unwrap()
        .click();
    h.run();
    h.get_by_label("Off").click();
    h.run();
    assert!(!rock_settings(&h).contains_key("subsurface"));
}

/// Trace-debug #53: a 60 fps harness on the rock set, the set keys of rock and leaf.
fn click_harness() -> (
    tempfile::TempDir,
    Harness<'static, AppModel>,
    String,
    String,
) {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let key = |m: &AppModel, id: &str| {
        sdc_gui::model::sets::set_views(m)
            .into_iter()
            .find(|v| v.id == id)
            .unwrap()
            .key
    };
    let (rock, leaf) = (key(&m, "landscape/rock01"), key(&m, "landscape/leaf"));
    m.select_set(&rock);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run();
    (d, h, rock, leaf)
}

/// A single click on the Diffuse row's thumbnail.
fn click_diffuse_thumb(h: &mut Harness<'static, AppModel>) {
    let p = h.get_by_label("Diffuse thumbnail").rect().center();
    h.hover_at(p);
    h.drag_at(p);
    h.drop_at(p);
    h.step();
}

#[test]
fn pending_click_does_not_follow_a_set_switch() {
    let (_d, mut h, _rock, leaf) = click_harness();
    click_diffuse_thumb(&mut h);
    h.state_mut().select_set(&leaf);
    for _ in 0..90 {
        h.step();
    }
    assert_eq!(h.state().selection, sdc_gui::model::Selection::Set(leaf));
}

#[test]
fn pending_click_dropped_when_view_skipped_a_pass() {
    let (_d, mut h, rock, leaf) = click_harness();
    click_diffuse_thumb(&mut h);
    h.state_mut().select_set(&leaf);
    h.step();
    h.step();
    h.state_mut().select_set(&rock);
    for _ in 0..90 {
        h.step();
    }
    assert_eq!(h.state().selection, sdc_gui::model::Selection::Set(rock));
}

/// The probe of the two tests above: without a set switch the click does select the texture.
#[test]
fn a_single_click_on_a_thumbnail_selects_its_texture() {
    let (_d, mut h, _rock, _leaf) = click_harness();
    click_diffuse_thumb(&mut h);
    for _ in 0..90 {
        h.step();
    }
    assert!(matches!(
        h.state().selection,
        sdc_gui::model::Selection::Item(_)
    ));
}

/// Layout v2 A2: rock01 (plain PBR) at 1400 wide with its slot rows drawn.
fn rows_harness(d: &std::path::Path, height: f32) -> Harness<'static, AppModel> {
    let mut m = pbr_opened_plain(d);
    rock_selected(&mut m);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, height))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run();
    h
}

#[test]
fn slot_rows_line_up_label_thumb_file_and_format() {
    let d = tempfile::tempdir().unwrap();
    let h = rows_harness(d.path(), 900.0);
    let diffuse = slot_rect(&h, "Diffuse");
    let normal = slot_rect(&h, "Normal");
    assert!(
        normal.min.y > diffuse.max.y - 1.0,
        "one row per slot, top to bottom: {diffuse:?} {normal:?}"
    );
    assert!(
        (normal.min.x - diffuse.min.x).abs() < 1.0,
        "labels in one column"
    );
    let combos: Vec<_> = h
        .query_all_by_role(eframe::egui::accesskit::Role::ComboBox)
        .filter(|n| n.value().as_deref().is_some_and(|v| v.contains("BC")))
        .map(|n| n.rect())
        .collect();
    assert!(combos.len() >= 2, "{combos:?}");
    assert!(
        combos
            .windows(2)
            .all(|w| (w[0].min.x - w[1].min.x).abs() < 1.0),
        "formats in one column: {combos:?}"
    );
}

#[test]
fn an_empty_slot_is_one_dim_row_with_assign() {
    let d = tempfile::tempdir().unwrap();
    let mut h = rows_harness(d.path(), 1200.0);
    // Height, slot 3, slot 7 and slot 8 are empty in the fixture (K6).
    assert_eq!(h.query_all_by_label("Assign…").count(), 4);
    let height = slot_rect(&h, "Height (slot 4)");
    let before = h.query_all_by_label("Height").count();
    h.query_all_by_label("Assign…")
        .find(|n| (n.rect().center().y - height.center().y).abs() < 20.0)
        .expect("Assign… on the Height row")
        .click();
    h.run();
    // Note FB2 (C14): the menu's header is the slot label ("Height"), no "Slot 4:" prefix.
    assert_eq!(h.query_all_by_label("Height").count(), before + 1);
}

#[test]
fn a_row_shows_the_size_of_its_texture() {
    let d = tempfile::tempdir().unwrap();
    let mut h = rows_harness(d.path(), 900.0);
    // The size needs the dims worker (K7).
    for _ in 0..200 {
        if h.state_mut().size_of("landscape/rock01.png").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        h.run();
    }
    h.run();
    let size = h.get_by_role_and_label(eframe::egui::accesskit::Role::ComboBox, "Diffuse size");
    assert_eq!(size.value().as_deref(), Some("64×64"));
    // The File cell's weak line is the weight alone (Note NZ4).
    let weight = sdc_gui::model::out_size::human(
        h.state_mut()
            .size_of("landscape/rock01.png")
            .expect("a size")
            .file_bytes(),
    );
    assert!(h.query_all_by_label(&weight).count() >= 1, "{weight}");
}

/// K8: a regression pin (Slot commands… is already a plain button): it stays one, after the last row.
#[test]
fn slot_commands_is_a_normal_button_after_the_rows() {
    let d = tempfile::tempdir().unwrap();
    let h = rows_harness(d.path(), 1200.0);
    let b = h.get_by_label("Slot commands…").rect();
    assert!(b.width() < 200.0, "not a full-width bar");
    assert!(b.min.y > slot_rect(&h, "Subsurface / Coat diffuse (slot 8)").max.y);
}

/// Note FI6: the top of the first slot row (the "Diffuse" card title in the centre, right of the Sets column).
fn diffuse_top(h: &Harness<'static, AppModel>) -> f32 {
    let left = h.get_by_label("Slot commands…").rect().min.x;
    h.query_all_by_label("Diffuse")
        .map(|n| n.rect())
        .filter(|r| r.min.x >= left - 1.0)
        .map(|r| r.min.y)
        .fold(f32::MAX, f32::min)
}

/// Wheel inside the visible editor. A slot row can already be below the viewport before scrolling.
fn scroll_editor(h: &mut Harness<'static, AppModel>) {
    let centre = sdc_gui::ui::centre_rect(&h.ctx).unwrap();
    let bar = h
        .query_all_by_role(eframe::egui::accesskit::Role::ScrollBar)
        .map(|n| n.rect())
        .find(|r| r.height() > r.width() && centre.contains(r.center()))
        .expect("the editor has a vertical scroll bar");
    let at = eframe::egui::pos2(centre.center().x, bar.center().y);
    h.event(eframe::egui::Event::PointerMoved(at));
    h.run();
    h.event(eframe::egui::Event::MouseWheel {
        unit: eframe::egui::MouseWheelUnit::Point,
        delta: eframe::egui::vec2(0.0, -3000.0),
        source: eframe::egui::MouseWheelSource::Wheel,
        modifiers: eframe::egui::Modifiers::NONE,
        phase: eframe::egui::TouchPhase::Move,
    });
    // The wheel scrolls smoothly over several frames.
    h.run_steps(30);
}

/// Short, so both the texture panel and the set editor overflow and scroll.
fn short_harness(mut m: AppModel) -> Harness<'static, AppModel> {
    // Start these editor walks at the saved fixture, with the normal recorder enabled.
    m.accept = engine::policy::AcceptSuggestions::High;
    m.replan();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.save().unwrap();
    m.reload_documents();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(!m.can_undo());
    check_close(&mut m, (false, false), (false, false));
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 300.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h
}

fn set_keys(m: &AppModel) -> Vec<String> {
    m.sets.iter().map(|s| s.key.clone()).collect()
}

fn walk_scrolled_edit(m: &mut AppModel) {
    let set = "landscape/rock01";
    if !m.can_undo() {
        m.set_json_value(set, "roughness_scale", Some(serde_json::json!(0.5)));
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    }
    let edited = m.sets_doc.as_ref().unwrap().text();
    check_close(m, (false, true), (false, true));
    m.undo();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(!m.can_undo());
    check_close(m, (false, false), (false, false));
    record_another_colour(m);
    check_close(m, (false, false), (false, false));
    m.redo();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(!m.can_redo());
    assert_eq!(m.sets_doc.as_ref().unwrap().text(), edited);
    assert_eq!(
        m.project
            .as_ref()
            .unwrap()
            .file_value("extra_d.png", "subtype"),
        Some(serde_json::json!("diffuse"))
    );
    check_close(m, (false, true), (true, true));
}

#[test]
fn the_set_editor_opens_at_its_top_after_a_scrolled_texture() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    rock_selected(&mut m);
    let set = m.selection.clone();
    let mut h = short_harness(m);
    h.run();
    let top = diffuse_top(&h);
    let diffuse = h
        .state()
        .items
        .iter()
        .find(|i| i.name == "rock01.png")
        .unwrap()
        .key
        .clone();
    h.state_mut().select_item(&diffuse);
    h.run();
    let back = h.get_by_label_contains("← ").rect();
    scroll_editor(&mut h);
    assert!(
        h.get_by_label_contains("← ").rect().min.y < back.min.y - 20.0,
        "the texture panel scrolled"
    );
    match set {
        sdc_gui::model::Selection::Set(k) => h.state_mut().select_set(&k),
        s => panic!("{s:?}"),
    }
    h.run();
    assert!(
        (diffuse_top(&h) - top).abs() < 1.0,
        "the first slot row is at the top: {} vs {top}",
        diffuse_top(&h)
    );
    walk_scrolled_edit(h.state_mut());
}

#[test]
fn going_back_to_a_set_opens_it_at_its_top() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    let mut keys = set_keys(&m);
    assert!(keys.len() >= 2, "{keys:?}");
    // rock01 first: its editor is the tall one.
    keys.sort_by_key(|k| !k.ends_with("landscape/rock01"));
    m.select_set(&keys[0]);
    let mut h = short_harness(m);
    h.run();
    let top = diffuse_top(&h);
    scroll_editor(&mut h);
    assert!(diffuse_top(&h) < top - 20.0, "set A's editor scrolled");
    // B is scrolled too, so the old shared offset would survive the way back.
    h.state_mut().select_set(&keys[1]);
    h.run();
    let top_b = diffuse_top(&h);
    scroll_editor(&mut h);
    assert!(diffuse_top(&h) < top_b - 20.0, "set B's editor scrolled");
    h.state_mut().select_set(&keys[0]);
    h.run();
    assert!(
        (diffuse_top(&h) - top).abs() < 1.0,
        "set A reopens at its top: {} vs {top}",
        diffuse_top(&h)
    );
    walk_scrolled_edit(h.state_mut());
}

/// A guard: it passes before the fix too. The reset fires on a switch only, never on a re-plan of the same set.
#[test]
fn the_offset_survives_a_replan_of_the_same_set() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    rock_selected(&mut m);
    let mut h = short_harness(m);
    h.run();
    let top = diffuse_top(&h);
    scroll_editor(&mut h);
    let scrolled = diffuse_top(&h);
    assert!(scrolled < top - 20.0, "the editor scrolled");
    h.state_mut().set_json_value(
        "landscape/rock01",
        "roughness_scale",
        Some(serde_json::json!(0.5)),
    );
    assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
    h.run();
    h.run();
    assert!(
        (diffuse_top(&h) - scrolled).abs() < 1.0,
        "the offset is kept: {} vs {scrolled}",
        diffuse_top(&h)
    );
    walk_scrolled_edit(h.state_mut());
}

#[test]
fn the_bulk_panel_opens_at_its_top_after_a_scrolled_set() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    sdc_gui::model::panel_groups::set_open(
        &mut m.settings,
        sdc_gui::model::panel_groups::PanelGroup::Alpha,
        true,
    );
    m.select_all_visible();
    assert!(m.in_bulk());
    let mut h = short_harness(m);
    h.run();
    // The bulk panel's first group header (Alpha; the Type group moved to the first screen). egui 0.37 reports the
    // header as a `DisclosureTriangle` named for the title and state (0.36.2: a `Button`).
    let first_header_y = |h: &Harness<'static, AppModel>| {
        widget(
            h,
            eframe::egui::accesskit::Role::DisclosureTriangle,
            "Alpha, expanded",
        )
        .rect()
        .min
        .y
    };
    // The set editor is scrolled first; the bulk panel then opens at its top, not at that offset.
    rock_selected(h.state_mut());
    h.run();
    h.state_mut().select_all_visible();
    h.run();
    let top = first_header_y(&h);
    rock_selected(h.state_mut());
    h.run();
    let set_top = diffuse_top(&h);
    scroll_editor(&mut h);
    assert!(diffuse_top(&h) < set_top - 20.0, "the set editor scrolled");
    h.state_mut().select_all_visible();
    h.run();
    assert!(
        (first_header_y(&h) - top).abs() < 1.0,
        "the bulk panel is at its top: {} vs {top}",
        first_header_y(&h)
    );
    walk_scrolled_edit(h.state_mut());
}

const PACKED: &str = "landscape/rock01_rmaos";

fn metallic(h: &Harness<'static, AppModel>) -> Option<serde_json::Value> {
    let doc = h.state().project.as_ref().unwrap();
    doc.file_value(PACKED, "packing.fill.metallic")
}

/// The project's text, and the depths of Undo and Redo.
fn state_of(h: &Harness<'static, AppModel>) -> (String, usize, usize) {
    let m = h.state();
    let text = m.project.as_ref().unwrap().text();
    (text, m.history.undo.len(), m.history.redo.len())
}

fn metallic_box<'a>(h: &'a Harness<'static, AppModel>) -> egui_kittest::Node<'a> {
    widget(
        h,
        eframe::egui::accesskit::Role::SpinButton,
        "metallic fill",
    )
}

/// Types `n` into the metallic fill's box, over what it shows, and leaves it with Enter.
fn type_metallic(h: &mut Harness<'static, AppModel>, n: u8) {
    use eframe::egui::{Event, Key, Modifiers};
    metallic_box(h).focus();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    h.event(Event::Text(n.to_string()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

/// rock01's editor with the metallic fill `landed` (None: the default, 0), the plan of what follows held back.
fn metallic_harness(d: &std::path::Path, landed: Option<u8>) -> Harness<'static, AppModel> {
    let mut m = pbr_opened_plain(d);
    if landed.is_some() {
        m.set_pack_fill(PACKED, engine::config::RawMap::Metallic, landed);
        idle(&mut m);
    }
    rock_selected(&mut m);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 1200.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    h.state_mut().hold_plan_results = true;
    h
}

/// T75: while a fill's plan is out, a number typed next is compared with what the project says now, not with the landed
/// one. Catches a compare with the shown plan (100, 200, 100 left 200), and one with the number sent last (after an Undo
/// the old number was then an edit of its own and ended Redo).
#[test]
fn a_fill_typed_behind_a_plan_is_compared_with_the_project() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    let mut h = metallic_harness(d.path(), Some(100));
    let steps = state_of(&h).1;
    type_metallic(&mut h, 200);
    assert_eq!(metallic(&h), Some(json!(200)));
    assert!(h.state().plan_wait(), "premise: the landed fill is 100");
    let sent = state_of(&h);
    type_metallic(&mut h, 200);
    assert_eq!(state_of(&h), sent, "the same number is no edit");
    type_metallic(&mut h, 100);
    assert_eq!(metallic(&h), Some(json!(100)));
    assert_eq!(state_of(&h).1, steps + 2);

    // Undo: 200 again, though neither the landed plan nor the box sent it last.
    h.state_mut().undo();
    h.run_steps(3);
    assert_eq!(metallic_box(&h).value().as_deref(), Some("200"));
    let undone = state_of(&h);
    assert_eq!((undone.1, undone.2), (steps + 1, 1));
    type_metallic(&mut h, 200);
    assert_eq!(state_of(&h), undone);
    // Redo: 100 again.
    h.state_mut().redo();
    h.run_steps(3);
    let redone = state_of(&h);
    type_metallic(&mut h, 100);
    assert_eq!(state_of(&h), redone);
    type_metallic(&mut h, 200);
    assert_eq!(metallic(&h), Some(json!(200)));
    h.state_mut().hold_plan_results = false;
    idle(h.state_mut());
    h.run();
    assert_eq!(metallic_box(&h).value().as_deref(), Some("200"));
}

/// T75: with no number of the texture's own left in the project. Taken back before its plan landed, the inherited one
/// still stands in the landed plan; one that has landed hides it, so the box waits (Note FS1).
#[test]
fn a_fill_taken_back_behind_a_plan_is_not_lost() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    let mut h = metallic_harness(d.path(), None);
    type_metallic(&mut h, 200);
    h.state_mut().undo();
    h.run_steps(3);
    let undone = state_of(&h);
    assert_eq!((metallic(&h), undone.2), (None, 1));
    assert_eq!(metallic_box(&h).value().as_deref(), Some("0"));
    type_metallic(&mut h, 0);
    assert_eq!(state_of(&h), undone);
    type_metallic(&mut h, 200);
    assert_eq!(metallic(&h), Some(json!(200)));

    let d = tempfile::tempdir().unwrap();
    let mut h = metallic_harness(d.path(), Some(200));
    instant_tips(&h.ctx);
    h.get_by_label("Reset metallic fill").click();
    h.run_steps(4);
    let reset = state_of(&h);
    assert_eq!(metallic(&h), None);
    assert!(metallic_box(&h).accesskit_node().is_disabled());
    let at = |h: &Harness<'_, AppModel>| {
        let role = eframe::egui::accesskit::Role::SpinButton;
        widget(h, role, "metallic fill").rect()
    };
    assert!(hover_says(&mut h, at, "Wait for the plan to finish"));
    metallic_box(&h).click();
    h.run_steps(2);
    assert!(!metallic_box(&h).is_focused());
    assert_eq!(state_of(&h), reset);
    h.state_mut().hold_plan_results = false;
    idle(h.state_mut());
    h.run();
    assert_eq!(metallic_box(&h).value().as_deref(), Some("0"));
    type_metallic(&mut h, 200);
    assert_eq!(metallic(&h), Some(json!(200)));
}

/// T75: the texture's type gives the roughness, which wins over the output's own glossiness, so the plan of another
/// texture can't change it. Catches the masked fill taken for one that is on its way.
#[test]
fn a_masked_inverse_fill_does_not_make_the_box_wait() {
    use crate::packed_tables::{zinc_of, RMAOS};
    use engine::config::RawMap;
    let more = format!(
        "[subtypes.rmaos.packing.fill]\nroughness = 9\n[files.\"{RMAOS}\"]\npacking.fill.glossiness = 51\n"
    );
    let d = tempfile::tempdir().unwrap();
    let mut m = zinc_of(d.path(), &["ao.png"], &more);
    let set = m.sets.iter().find(|s| s.key.ends_with("pbr/zinc"));
    let key = set.expect("the zinc set").key.clone();
    m.select_set(&key);
    let mut h = harness(m);
    h.run();
    let fill = |h: &Harness<'static, AppModel>| {
        let role = eframe::egui::accesskit::Role::SpinButton;
        let b = widget(h, role, "roughness fill");
        (b.value(), b.accesskit_node().is_disabled())
    };
    let nine = (Some("9".to_string()), false);
    assert_eq!(fill(&h), nine);
    h.state_mut().hold_plan_results = true;
    let m = h.state_mut();
    m.set_pack_fill("pbr/rock_rmaos", RawMap::Metallic, Some(40));
    h.run_steps(3);
    assert!(h.state().plan_wait(), "premise: another texture's plan");
    assert_eq!(fill(&h), nine);
    // The output's own number still decides at once.
    h.state_mut()
        .set_pack_fill(RMAOS, RawMap::Roughness, Some(7));
    h.run_steps(3);
    assert_eq!(fill(&h), (Some("7".to_string()), false));
    // Taken back before its plan landed, it leaves the type's.
    h.state_mut().set_pack_fill(RMAOS, RawMap::Roughness, None);
    h.run_steps(3);
    assert_eq!(fill(&h), nine);
}

/// L22: a reason of the status line, pressed from the keyboard, waits a frame; a plan that gives the set another key
/// meanwhile does not lose it. Catches the key read at the press, and a press that leads nowhere: the plan keeps the set
/// selected on its own, but only the reason gives the slot's **Assign…** the focus.
#[test]
fn a_reason_follows_a_key_that_changes_meanwhile() {
    use engine::codes::{Code, Warning};
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    choose_export(&mut m, d.path().join("one"));
    m.remove_member("landscape/rock01", "landscape/rock01_normal.png")
        .unwrap();
    idle(&mut m);
    let rock = |m: &AppModel| {
        let s = m
            .sets
            .iter()
            .position(|s| s.key.ends_with("landscape/rock01"));
        s.expect("the rock set")
    };
    let i = rock(&m);
    m.sets[i].warnings = vec![Warning::new(Code::ShaderMissingMap, "no _n")
        .with_data(serde_json::json!({"map": "_n", "shader": "pbr"}))];
    m.invalidate_views();
    let old = m.sets[i].key.clone();
    m.select_set(&old);
    let mut h = harness(m);
    h.run();
    let reason = h.get_by_label_contains("(Assign…) — go to the fix");
    let name = reason.accesskit_node().label().unwrap();
    support::focus_button(&mut h, &name);
    support::press_in_one_frame(&mut h, eframe::egui::Key::Enter);
    choose_export(h.state_mut(), d.path().join("two"));
    assert_ne!(h.state().sets[rock(h.state())].key, old, "premise");
    h.run_steps(4);
    let now = h.state().resolved_selection();
    assert_eq!(now.view().map(|v| v.id.as_str()), Some("landscape/rock01"));
    let focused: Vec<f32> = h
        .query_all_by_label("Assign…")
        .filter(|n| n.is_focused())
        .map(|n| n.rect().top())
        .collect();
    let slot = h.get_by_label("Normal (slot 2) thumbnail").rect();
    assert_eq!(focused.len(), 1, "the slot's Assign…");
    assert!(
        (focused[0] - slot.top()).abs() < 4.0,
        "{focused:?}, {slot:?}"
    );
}

/// T76: the red answer to a refused ✕ goes once an act on the set's slots goes through. Catches a line that stays until
/// the next file is dropped.
#[test]
fn a_refusal_goes_when_the_act_goes_through() {
    use eframe::egui::accesskit::Role;
    const SET: &str = "landscape/zed";
    const LOCKED: &str = "is locked; unlock it first";
    let d = tempfile::tempdir().unwrap();
    for map in ["", "_cnr", "_f"] {
        support::colour(
            &d.path().join(format!("textures/landscape/zed{map}.png")),
            9,
        );
    }
    let mut m = pbr_ready(d.path());
    m.set_slot_lock(SET, 7, true).unwrap();
    idle(&mut m);
    let v = sdc_gui::model::sets::views(&m);
    let key = v.iter().find(|v| v.id == SET).unwrap().key.clone();
    m.select_set(&key);
    let mut h = harness(m);
    h.run();
    let remove = |h: &mut Harness<'static, AppModel>| {
        h.get_by_role_and_label(Role::Button, "Remove zed_f.png")
            .click();
        settle_editor(h);
    };
    remove(&mut h);
    assert_eq!(h.query_all_by_label_contains(LOCKED).count(), 1);
    h.state_mut().set_slot_lock(SET, 7, false).unwrap();
    settle_editor(&mut h);
    remove(&mut h);
    let gone = h.state().item("landscape/zed_f.png").is_none_or(|_| {
        let views = sdc_gui::model::sets::views(h.state());
        let v = views.iter().find(|v| v.id == SET).unwrap();
        !v.members.iter().any(|m| m == "landscape/zed_f.png")
    });
    assert!(gone, "premise: it went through");
    assert_eq!(h.query_all_by_label_contains(LOCKED).count(), 0);
}

/// T76: a slot command that changed the set takes the red line away, picked in the editor or on the card; one that
/// changed nothing, or was refused, leaves it. Catches a line cleared by **Show in Explorer**, and a card that clears none.
#[test]
fn a_slot_command_clears_the_refusal_only_when_it_changed_the_slot() {
    use eframe::egui::accesskit::Role;
    use sdc_gui::model::bulk::MenuAction;
    use sdc_gui::model::sets::SlotCommand;
    use sdc_gui::ui::sets_column::{DropState, SlotNote};
    use sdc_gui::ui::slot_commands;
    const SET: &str = "landscape/zed";
    const LOCKED: &str = "is locked; unlock it first";
    let locked = |d: &std::path::Path| {
        for map in ["", "_cnr", "_f"] {
            support::colour(&d.join(format!("textures/landscape/zed{map}.png")), 9);
        }
        let mut m = pbr_ready(d);
        m.set_slot_lock(SET, 7, true).unwrap();
        idle(&mut m);
        m
    };
    let says = |h: &Harness<'static, AppModel>| h.query_all_by_label_contains(LOCKED).count();
    for slot in ["Coat normal / Fuzz thumbnail", "CNR"] {
        let d = tempfile::tempdir().unwrap();
        let mut m = locked(d.path());
        let v = sdc_gui::model::sets::views(&m);
        let key = v.iter().find(|v| v.id == SET).unwrap().key.clone();
        m.select_set(&key);
        let mut h = harness(m);
        h.run();
        h.get_by_role_and_label(Role::Button, "Remove zed_f.png")
            .click();
        settle_editor(&mut h);
        assert_eq!(says(&h), 1, "premise");
        for (entry, left) in [("Show in Explorer", 1), ("Unpin this slot", 0)] {
            h.get_by_label(slot).click_secondary();
            h.run();
            h.get_by_label(entry).click();
            settle_editor(&mut h);
            assert_eq!(says(&h), left, "{slot}: {entry}");
        }
        assert_eq!(h.state_mut().take_shell().len(), 1, "premise: it showed");
    }

    // The entries a menu can still hold when they no longer apply, and those of another set.
    let d = tempfile::tempdir().unwrap();
    let mut m = locked(d.path());
    let set = |s: &str| s.to_string();
    let clear = |s: &str, n| MenuAction::Slot {
        set: set(s),
        n,
        cmd: SlotCommand::Clear,
    };
    let pgp = MenuAction::PgpLock {
        set: set(SET),
        n: 7,
        on: true,
    };
    for (a, stays) in [
        (clear(SET, 7), true),
        (clear("landscape/rock01", 2), true),
        (
            MenuAction::SlotPath {
                set: set(SET),
                n: 2,
            },
            true,
        ),
        (clear(SET, 2), false),
        (pgp, false),
    ] {
        let mut drops = DropState::default();
        drops.slot_note = Some(SlotNote {
            set: set(SET),
            text: set(LOCKED),
            error: true,
            rev: 0,
        });
        slot_commands::run(&mut m, &mut Default::default(), &mut drops, a.clone());
        assert_eq!(drops.slot_note.is_some(), stays, "{a:?}");
        idle(&mut m);
    }
}

fn settle_editor(h: &mut Harness<'static, AppModel>) {
    h.run_steps(3);
    idle(h.state_mut());
    h.run();
}

/// Note FN2: Esc leaves a fill box with the old value, also where the text in it had changed. egui 0.37 says twice that
/// the box lost the focus and applies the text the second time. Catches a check of Esc in that frame alone.
#[test]
fn esc_in_a_fill_box_keeps_the_old_value() {
    use eframe::egui::{Event, Key, Modifiers};
    let d = tempfile::tempdir().unwrap();
    let mut h = metallic_harness(d.path(), Some(100));
    h.state_mut().hold_plan_results = false;
    let before = state_of(&h);
    metallic_box(&h).focus();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text("50".into()));
    h.run_steps(2);
    h.key_press(Key::Escape);
    h.run_steps(6);
    assert_eq!(state_of(&h), before);
    assert_eq!(metallic_box(&h).value().as_deref(), Some("100"));
}

/// F47: under a pending rename the output name's Clear can do nothing, so it is off.
#[test]
fn clearing_the_output_name_is_off_while_a_rename_is_pending() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    seed_output_name(&mut m, "landscape/rock01", "boulder");
    let key = m
        .sets
        .iter()
        .find(|s| s.key.ends_with("landscape/rock01"))
        .unwrap()
        .key
        .clone();
    m.select_set(&key);
    // Nothing polls the model here, so the rename stays pending.
    m.rename_set("landscape/rock01", "landscape/rock02")
        .unwrap();
    let mut h = harness(m);
    h.run();
    assert!(h.get_by_label("Clear").accesskit_node().is_disabled());
}

/// Backlog D35: the refusal under the slots goes when the slot is unpinned elsewhere, or by an Undo.
#[test]
fn a_refusal_goes_when_the_pin_goes_elsewhere() {
    use eframe::egui::accesskit::Role;
    const SET: &str = "landscape/zed";
    const LOCKED: &str = "is locked; unlock it first";
    for undo in [false, true] {
        let d = tempfile::tempdir().unwrap();
        for map in ["", "_cnr", "_f"] {
            support::colour(
                &d.path().join(format!("textures/landscape/zed{map}.png")),
                9,
            );
        }
        let mut m = pbr_ready(d.path());
        m.set_slot_lock(SET, 7, true).unwrap();
        idle(&mut m);
        let v = sdc_gui::model::sets::views(&m);
        let key = v.iter().find(|v| v.id == SET).unwrap().key.clone();
        m.select_set(&key);
        let mut h = harness(m);
        h.run();
        h.get_by_role_and_label(Role::Button, "Remove zed_f.png")
            .click();
        settle_editor(&mut h);
        assert_eq!(h.query_all_by_label_contains(LOCKED).count(), 1, "premise");
        if undo {
            h.state_mut().undo();
        } else {
            h.state_mut().set_slot_lock(SET, 7, false).unwrap();
        }
        settle_editor(&mut h);
        assert_eq!(
            h.query_all_by_label_contains(LOCKED).count(),
            0,
            "undo {undo}"
        );
    }
}
