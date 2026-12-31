//! Note AM: the preset creator, a centre tab since Note FB7 (kittest). No presets folder: nothing can be written.
use crate::support;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::AppModel;
use sdc_gui::settings::GuiSettings;

fn harness(model: AppModel) -> Harness<'static, AppModel> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1400.0, 1000.0))
        .build_ui_state(
            |ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model),
            model,
        );
    h
}

#[test]
fn presets_opens_the_creator_and_a_builtin_is_read_only() {
    let mut h = harness(AppModel::placeholder(GuiSettings::default()));
    h.run();
    // R14, K5: Presets… ends the Preset popup, which opens with no folder too.
    h.query_all_by_role(eframe::egui::accesskit::Role::ComboBox)
        .find(|n| {
            n.accesskit_node()
                .value()
                .or(n.accesskit_node().label())
                .is_some_and(|v| v.ends_with(" · default"))
        })
        .expect("the Preset combo")
        .click();
    h.run();
    h.get_by_label("Presets…").click();
    h.run();
    assert!(h.state().presets_open);
    h.state_mut().presets_model().select("cs-quality");
    h.run();
    h.get_by_label_contains("Built-in presets are read-only");
    assert!(
        h.query_by_label("Save preset").is_none(),
        "a built-in offers only Duplicate"
    );
    h.get_by_label("Duplicate").click();
    h.run();
    assert_eq!(h.state_mut().presets_model().id(), "cs-quality-copy");
    h.query_by_label_contains("Built-in presets are read-only")
        .is_none()
        .then_some(())
        .expect("the copy is editable");
}

#[test]
fn the_orm_example_is_shown_read_only_and_never_written() {
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_presets();
    m.presets_model().select("cs-quality");
    m.presets_model().duplicate();
    let mut h = harness(m);
    h.run();
    h.get_by_label_contains("PBR RMAOS —").click();
    h.run();
    h.get_by_label_contains("ORM → RMAOS");
    assert!(!h.state_mut().presets_model().toml_text().contains("orm"));
}

#[test]
fn the_reset_arrow_drops_an_override() {
    use engine::config::Subtype;
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_presets();
    m.presets_model().select("cs-quality");
    m.presets_model().duplicate();
    m.presets_model()
        .set_field(Subtype::Diffuse, "resize", serde_json::json!("half"));
    let mut h = harness(m);
    h.run();
    collapse_pbr(&mut h);
    h.get_by_label("Diffuse — BC7 · linear").click();
    h.run();
    h.get_by_label("Suffixes");
    // Colour rows have no Channel remap or Packing fills.
    assert!(h.query_by_label("Packing fills").is_none());
    h.get_by_label("Alpha");
    h.get_by_label_contains("base: None");
    h.get_by_label("Reset Resize, Diffuse").click();
    h.run();
    assert_eq!(
        h.state_mut()
            .presets_model()
            .field(Subtype::Diffuse, "resize"),
        None
    );
    assert_eq!(resets(&h).count(), 0);
}

/// Note FM20: the preset editor offers the 1-bit alpha box for a BC1 sub-type only, and ticking it sets the field.
#[test]
fn the_one_bit_alpha_box_shows_for_a_bc1_row_only() {
    use eframe::egui::accesskit::Role;
    use engine::config::Subtype;
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_presets();
    m.presets_model().select("cs-quality");
    m.presets_model().duplicate();
    let mut h = harness(m);
    h.run();
    collapse_pbr(&mut h);
    h.get_by_label("Diffuse — BC7 · linear").click();
    h.run();
    h.get_by_label("Alpha");
    assert!(
        h.query_by_label("1-bit alpha").is_none(),
        "no box under BC7"
    );
    h.state_mut().presets_model().set_field(
        Subtype::Diffuse,
        "format",
        serde_json::json!(["bc1", "unorm"]),
    );
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "1-bit alpha")
        .click();
    h.run();
    assert_eq!(
        h.state_mut()
            .presets_model()
            .field(Subtype::Diffuse, "encoder.bc1_alpha"),
        Some(serde_json::json!(true))
    );
}

#[test]
fn hidden_colour_preset_shows_the_bc1_reason_and_keeps_the_help() {
    use eframe::egui::accesskit::Role;
    use engine::config::Subtype;
    use serde_json::json;
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_presets();
    let pm = m.presets_model();
    pm.select("cs-quality");
    pm.duplicate();
    pm.set_field(Subtype::Diffuse, "format", json!(["bc1", "unorm"]));
    pm.set_field(Subtype::Diffuse, "encoder.bc1_alpha", json!(true));
    pm.set_field(Subtype::Diffuse, "alpha.policy", json!("cutout"));
    let mut h = harness(m);
    h.run();
    collapse_pbr(&mut h);
    h.get_by_label_contains("Diffuse — BC1").click();
    h.run();
    let visible = !support::shown_containing(&h, "cannot store colour").is_empty();
    h.get_by_role_and_label(Role::CheckBox, "Keep hidden colour")
        .hover();
    h.run();
    assert!(visible, "no BC1 hint in the row");
    assert!(!support::shown_containing(&h, "another mesh").is_empty());
}

/// Final review (GUI M2): the preset editor has a Perceptual box in Compression for BC1, BC3 and BC7 (vanilla-quality
/// sets it, FM42/FM43); ticking it sets `encoder.perceptual` and ↺ drops only that key.
#[test]
fn the_perceptual_box_sets_and_clears_the_field() {
    use eframe::egui::accesskit::Role;
    use engine::config::Subtype;
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_presets();
    m.presets_model().select("cs-quality");
    m.presets_model().duplicate();
    m.presets_model()
        .set_field(Subtype::Diffuse, "resize", serde_json::json!("half"));
    let mut h = harness(m);
    h.run();
    collapse_pbr(&mut h);
    h.get_by_label("Diffuse — BC7 · linear").click();
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "Perceptual")
        .click();
    h.run();
    let field = |h: &mut egui_kittest::Harness<'_, AppModel>, f: &str| {
        h.state_mut().presets_model().field(Subtype::Diffuse, f)
    };
    assert_eq!(
        field(&mut h, "encoder.perceptual"),
        Some(serde_json::json!(true))
    );
    h.get_by_label("Reset Perceptual, Diffuse").click();
    h.run();
    assert_eq!(field(&mut h, "encoder.perceptual"), None);
    assert_eq!(field(&mut h, "resize"), Some(serde_json::json!("half")));
}

fn with_folder(dir: &std::path::Path) -> AppModel {
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.user_presets = Some(dir.to_path_buf());
    m.open_presets();
    m
}

#[test]
fn unsaved_edits_ask_before_new_and_esc_keeps_them() {
    use engine::config::Subtype;
    let d = tempfile::tempdir().unwrap();
    let mut m = with_folder(d.path());
    m.presets_model().select("cs-quality");
    m.presets_model().duplicate();
    m.presets_model().set_id("edited");
    m.presets_model()
        .set_field(Subtype::Diffuse, "resize", serde_json::json!("half"));
    let mut h = harness(m);
    h.run();
    h.get_by_label("New").click();
    h.run();
    h.get_by_label("Discard unsaved changes to edited?");
    // A7 / R18: the discard question has no Enter default; Enter keeps it open and the edits.
    h.run();
    h.key_press(eframe::egui::Key::Enter);
    h.run();
    h.get_by_label("Discard unsaved changes to edited?");
    assert_eq!(
        h.state_mut().presets_model().id(),
        "edited",
        "Enter kept the edits"
    );
    h.key_press(eframe::egui::Key::Escape);
    h.run();
    h.run();
    assert!(h
        .query_by_label("Discard unsaved changes to edited?")
        .is_none());
    assert_eq!(
        h.state_mut().presets_model().id(),
        "edited",
        "Esc kept the edits"
    );
    h.get_by_label("New").click();
    h.run();
    h.get_by_label("Discard").click();
    h.run();
    assert_eq!(h.state_mut().presets_model().id(), "", "a new preset");
}

#[test]
fn delete_names_the_file_and_broken_files_are_listed_with_open_folder() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("broken.toml"), "id = ").unwrap();
    std::fs::write(
        d.path().join("other-name.toml"),
        "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n",
    )
    .unwrap();
    let mut m = with_folder(d.path());
    m.presets_model().select("mine");
    let mut h = harness(m);
    h.run();
    h.get_by_label("1 preset files did not load:");
    h.get_by_label_contains("broken.toml: ");
    h.get_by_label("Open folder").click();
    h.run();
    assert_eq!(
        h.state_mut().take_shell(),
        [sdc_gui::model::shell::ShellRequest::Open(
            d.path().to_path_buf()
        )]
    );
    h.get_by_label("Delete…").click();
    h.run();
    h.get_by_label_contains("other-name.toml?");
}

/// Trace #22: the Delete confirmation belongs to the preset it was asked on, not to the next one picked.
#[test]
fn the_delete_question_is_per_preset() {
    let d = tempfile::tempdir().unwrap();
    for id in ["aa", "bb"] {
        std::fs::write(
            d.path().join(format!("{id}.toml")),
            format!(
                "schema_version = 1\nid = \"{id}\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n"
            ),
        )
        .unwrap();
    }
    let mut m = with_folder(d.path());
    m.presets_model().select("aa");
    let mut h = harness(m);
    h.run();
    h.get_by_label("Delete…").click();
    h.run();
    h.get_by_label_contains("aa.toml?");
    h.state_mut().presets_model().select("bb");
    h.run();
    h.run();
    assert!(
        h.query_by_label_contains("bb.toml?").is_none(),
        "armed for bb"
    );
    h.get_by_label("Delete…");
}

/// FS-C92 (spec C12): the Delete question holds the hash the file had when "Delete…" opened it. An edit made on disk
/// before "Delete the file" is kept, and the window says why. Catches a hash read at the second click.
#[test]
fn delete_keeps_a_preset_edited_after_the_question_opened() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("mine.toml");
    let text = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n";
    std::fs::write(&path, text).unwrap();
    let mut m = with_folder(d.path());
    m.presets_model().select("mine");
    let mut h = harness(m);
    h.run();
    h.get_by_label("Delete…").click();
    h.run();
    let theirs = text.replace("1.0.0", "2.0.0");
    std::fs::write(&path, &theirs).unwrap();
    h.get_by_label("Delete the file").click();
    h.run();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs);
    h.get_by_label_contains("changed on disk since you chose to delete it; not deleted");
}

#[test]
fn the_orm_example_is_a_read_only_branch_under_rmaos() {
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_presets();
    m.presets_model().select("cs-quality");
    let mut h = harness(m);
    h.run();
    h.get_by_label_contains("PBR RMAOS —").click();
    h.run();
    h.get_by_label_contains("_orm → _rmaos — ORM → RMAOS");
    assert_eq!(h.query_all_by_label_contains("_rmaos — ").count(), 2);
}

#[test]
fn a_branch_shows_its_overrides_hints_the_sub_type_and_resets() {
    use engine::config::Subtype;
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_presets();
    m.presets_model().select("cs-quality");
    m.presets_model().duplicate();
    m.presets_model()
        .set_branch_field(Subtype::Diffuse, "d", "resize", serde_json::json!("half"));
    let mut h = harness(m);
    h.run();
    collapse_pbr(&mut h);
    h.get_by_label("Diffuse — BC7 · linear").click();
    h.run();
    h.get_by_label("_d — BC7 · linear (overrides 1)").click();
    h.run();
    h.get_by_label_contains("inherits: None");
    h.get_by_label("Reset Resize, Diffuse _d").click();
    h.run();
    assert_eq!(
        h.state_mut()
            .presets_model()
            .branch_field(Subtype::Diffuse, "d", "resize"),
        None
    );
    assert!(!h.state_mut().presets_model().toml_text().contains("rules"));
}

#[test]
fn add_alias_opens_its_empty_branch() {
    const TEXT: eframe::egui::accesskit::Role = eframe::egui::accesskit::Role::TextInput;
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_presets();
    m.presets_model().select("cs-quality");
    m.presets_model().duplicate();
    let mut h = harness(m);
    h.run();
    collapse_pbr(&mut h);
    h.get_by_label("Diffuse — BC7 · linear").click();
    h.run();
    h.get_by_role_and_label(TEXT, "New alias _").focus();
    h.run();
    h.get_by_role_and_label(TEXT, "New alias _")
        .type_text("foo");
    h.run();
    h.get_by_label("Add alias").click();
    h.run();
    h.run();
    h.get_by_label("_foo → _d — BC7 · linear");
    h.get_by_label("Remove alias");
}

#[test]
fn the_families_show_in_order_with_their_hints() {
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_presets();
    m.presets_model().select("cs-quality");
    let h = harness(m);
    let y = |label: &str| h.get_by_label(label).rect().top();
    let (pbr, van) = (y("PBR / Community Shaders"), y("Vanilla"));
    assert!(pbr < van, "{pbr} {van}");
    h.get_by_label("PBR / Community Shaders — used under the cs target");
    // pbr_emissive under PBR / CS; glow and complex material under Vanilla (Note AZ).
    let emissive = h.get_by_label_contains("emissive —").rect().top();
    let glow = h.get_by_label_contains("Glow —").rect().top();
    let complex = h.get_by_label_contains("Complex material —").rect().top();
    assert!(pbr < emissive && emissive < van, "{emissive}");
    assert!(van < glow && van < complex, "{glow} {complex}");
}

/// Note JI1: the Presets tab is about presets only; the project's Mode moved to the Settings tab.
#[test]
fn the_presets_tab_has_no_project_block() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened(d.path());
    m.open_presets();
    let mut h = harness(m);
    h.run();
    h.get_by_label("Presets tab");
    h.get_by_label("Built-in presets are read-only: Duplicate makes an editable copy.");
    assert!(h.query_by_label_contains("This project").is_none());
    assert!(h.query_by_label_contains("Mode (this project)").is_none());
    assert!(h
        .query_by_label("This beats the Target set in a preset.")
        .is_none());
}

#[test]
fn the_editor_resolves_default_effort_and_keeps_explicit_choices() {
    use engine::config::{Effort, Subtype};
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_presets();
    m.presets_model().select("cs-quality");
    m.presets_model().duplicate();
    let pm = m.presets_model();
    let before = pm.toml_text();
    for st in [Subtype::PbrEmissive, Subtype::HdrSky] {
        let row = pm.row(st).unwrap();
        let (p, base) = (row.profile.as_ref().unwrap(), row.base.as_ref().unwrap());
        assert_eq!(p.encoder.effort, Effort::Default, "{st:?}");
        assert_eq!(base.encoder.effort, Effort::Default, "{st:?}");
        assert_eq!(pm.field(st, "encoder.effort"), None, "stored value");
    }
    let d = pm.row(Subtype::Diffuse).unwrap();
    assert_eq!(d.profile.as_ref().unwrap().encoder.effort, Effort::Default);
    assert_eq!(pm.toml_text(), before, "showing the default stores nothing");
    // A stored effort is the user's choice, not the default.
    pm.set_field(
        Subtype::PbrEmissive,
        "encoder.effort",
        serde_json::json!("basic"),
    );
    let row = pm.row(Subtype::PbrEmissive).unwrap();
    assert_eq!(row.profile.as_ref().unwrap().encoder.effort, Effort::Fast);
    pm.clear_field(Subtype::PbrEmissive, "encoder.effort");
    let row = pm.row(Subtype::PbrEmissive).unwrap();
    assert_eq!(
        row.profile.as_ref().unwrap().encoder.effort,
        Effort::Default
    );
}

#[test]
fn preset_effort_pickers_keep_hidden_and_legacy_layer_values() {
    use eframe::egui::accesskit::Role;
    use engine::config::Subtype;
    use serde_json::json;

    const FIELD: &str = "encoder.effort";
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("effort-layer.toml");
    std::fs::write(
        &path,
        r#"schema_version = 1
id = "effort-layer"
version = "1.0.0"
base = "cs-quality"

[subtypes.diffuse.encoder]
effort = "veryslow" # hand-written
"#,
    )
    .unwrap();
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.user_presets = Some(d.path().to_path_buf());
    m.open_presets();
    let pm = m.presets_model();
    pm.select("effort-layer");
    pm.set_branch_field(Subtype::Diffuse, "d", FIELD, json!("ultrafast"));
    pm.save().unwrap();

    let mut h = harness(m);
    h.run();
    collapse_pbr(&mut h);
    h.get_by_label("Diffuse — BC7 · linear").click();
    h.run();
    let row = h.get_by_role_and_label(Role::ComboBox, "Effort");
    assert_eq!(row.accesskit_node().value().as_deref(), Some("Default"));
    row.click();
    h.run();
    let row = h.get_by_role_and_label(Role::ComboBox, "Effort");
    let choices = |n: &egui_kittest::Node<'_>| -> Vec<String> {
        n.query_all_by_role(Role::Button)
            .filter_map(|n| n.accesskit_node().label())
            .collect()
    };
    assert_eq!(choices(&row), ["Fast", "Default", "Max"]);
    h.key_press(eframe::egui::Key::Escape);
    h.run();
    h.get_by_label("_d — BC7 · linear (overrides 1)").click();
    h.run();
    let branch = h
        .query_all_by_role_and_label(Role::ComboBox, "Effort")
        .find(|n| n.accesskit_node().value().as_deref() == Some("Ultra fast"))
        .expect("the raw branch value is labeled");
    let branch_rect = branch.rect();
    branch.click();
    h.run();
    let branch = h
        .query_all_by_role_and_label(Role::ComboBox, "Effort")
        .find(|n| n.rect() == branch_rect)
        .unwrap();
    assert_eq!(choices(&branch), ["Fast", "Default", "Max"]);
    h.key_press(eframe::egui::Key::Escape);
    h.run();
    let pm = h.state_mut().presets_model();
    pm.set_field(Subtype::Diffuse, "resize", json!("half"));
    pm.save().unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(r#"effort = "veryslow" # hand-written"#),
        "{text}"
    );
    pm.select("effort-layer");
    assert_eq!(pm.field(Subtype::Diffuse, FIELD), Some(json!("veryslow")));
    assert_eq!(
        pm.branch_field(Subtype::Diffuse, "d", FIELD),
        Some(json!("ultrafast"))
    );
    h.run();
    h.query_all_by_role_and_label(Role::ComboBox, "Effort")
        .find(|n| n.accesskit_node().value().as_deref() == Some("Ultra fast"))
        .unwrap()
        .click();
    h.run();
    h.query_all_by_role_and_label(Role::ComboBox, "Effort")
        .find(|n| n.accesskit_node().value().as_deref() == Some("Ultra fast"))
        .unwrap()
        .get_by_role_and_label(Role::Button, "Max")
        .click();
    h.run();
    let pm = h.state_mut().presets_model();
    assert_eq!(
        pm.branch_field(Subtype::Diffuse, "d", FIELD),
        Some(json!("max"))
    );
    assert_eq!(pm.field(Subtype::Diffuse, FIELD), Some(json!("veryslow")));
}

#[test]
fn saving_a_branch_keeps_the_other_rule_as_authored() {
    use engine::config::Subtype;
    use serde_json::json;

    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("keep-rule.toml");
    let untouched = r#"[[rules]]
match = { glob = '**/armor/**', subtypes = ['diffuse'] }
# Try the longer search on armor.
overrides = { encoder = { effort = 'veryslow' } } # keep this spelling
"#;
    let authored = format!(
        r#"schema_version = 1
id = "keep-rule"
version = "1"
base = "cs-quality"

[[rules]]
match = {{ suffix = "d", subtypes = ["diffuse"] }}
overrides = {{ encoder = {{ effort = "fast" }} }}

{untouched}"#
    );
    std::fs::write(&path, authored).unwrap();
    let mut pm = sdc_gui::model::presets::PresetsModel::new(
        Some(d.path().to_path_buf()),
        engine::config::Target::Cs,
    );
    pm.select("keep-rule");
    pm.set_branch_field(Subtype::Diffuse, "d", "encoder.effort", json!("max"));
    pm.save().unwrap();
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(
        saved.contains(untouched),
        "untouched rule changed:\n{saved}"
    );
    pm.select("keep-rule");
    assert_eq!(
        pm.branch_field(Subtype::Diffuse, "d", "encoder.effort"),
        Some(json!("max"))
    );
    pm.clear_branch_field(Subtype::Diffuse, "d", "encoder.effort");
    pm.save().unwrap();
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(
        saved.contains(untouched),
        "untouched rule changed:\n{saved}"
    );
    assert_eq!(saved.matches("[[rules]]").count(), 1);
    pm.set_branch_field(Subtype::Diffuse, "d", "encoder.effort", json!("fast"));
    pm.save().unwrap();
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(
        saved.contains(untouched),
        "untouched rule changed:\n{saved}"
    );
    assert_eq!(saved.matches("[[rules]]").count(), 2);
}

#[test]
fn resetting_and_reselecting_effort_preserves_the_adjacent_rule_table() {
    let alias = r#"# Try the longer search on this alias.
[[rules]]
match = { glob = '*_foo.*', subtypes = ['diffuse'] }
overrides = { encoder = { effort = 'veryslow' } } # keep this spelling"#;
    let canonical = r#"[[rules]]
match = { suffix = "d", subtypes = ["diffuse"] }
overrides = { encoder = { effort = "fast" } }"#;
    check_reset_and_reselect(&format!("{alias}\n\n{canonical}\n"), alias);
}

#[test]
fn resetting_and_reselecting_effort_preserves_the_adjacent_inline_rule() {
    let alias = r#"    # Try the longer search on this alias.
    { match = { glob = '*_foo.*', subtypes = ['diffuse'] }, overrides = { encoder.effort = 'veryslow' } }, # keep this spelling"#;
    let canonical = r#"    { match = { suffix = "d", subtypes = ["diffuse"] }, overrides = { encoder.effort = "fast" } },"#;
    check_reset_and_reselect(&format!("rules = [\n{alias}\n{canonical}\n]\n"), alias);
}

fn check_reset_and_reselect(rules: &str, alias: &str) {
    use engine::config::{Subtype, Target};
    use sdc_gui::model::presets::PresetsModel;
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keep-alias.toml");
    std::fs::write(
        &path,
        format!("schema_version = 1\nid = 'keep-alias'\nversion = '1'\nbase = 'cs-quality'\nsuffix_aliases = {{ foo = 'd' }}\n\n{rules}"),
    )
    .unwrap();
    let mut pm = PresetsModel::new(Some(dir.path().to_path_buf()), Target::Cs);
    pm.select("keep-alias");
    assert_eq!(pm.status(), &Ok(()));
    let effort = "encoder.effort";
    assert_eq!(
        pm.branch_field(Subtype::Diffuse, "d", effort),
        Some(json!("fast"))
    );
    pm.clear_branch_field(Subtype::Diffuse, "d", effort);
    assert_eq!(pm.branch_field(Subtype::Diffuse, "d", effort), None);
    pm.set_branch_field(Subtype::Diffuse, "d", effort, json!("max"));
    pm.save().unwrap();

    let saved = std::fs::read_to_string(&path).unwrap();
    let parsed: toml::Table = toml::from_str(&saved).unwrap();
    let saved_rules = parsed["rules"].as_array().unwrap();
    assert_eq!(saved_rules.len(), 2, "{saved}");
    assert_eq!(saved_rules[0]["match"]["suffix"].as_str(), Some("d"));
    assert_eq!(saved_rules[1]["match"]["glob"].as_str(), Some("*_foo.*"));
    assert!(
        saved.contains(alias),
        "untouched alias rule changed:\n{saved}"
    );
    pm.select("keep-alias");
    assert_eq!(
        pm.branch_field(Subtype::Diffuse, "d", effort),
        Some(json!("max"))
    );
}

const EFFORT_FIELDS: [&str; 3] = [
    "encoder.effort",
    "encoder.bc1_search",
    "encoder.bc45_search_radius",
];

#[test]
fn saving_an_inline_rule_keeps_the_other_rule_as_authored() {
    use engine::config::{Subtype, Target};
    use sdc_gui::model::presets::PresetsModel;
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("inline-rules.toml");
    let untouched = r#" # Armor rules follow.
    # Try the longer search on armor.
    { match = { glob = '**/armor/**', subtypes = ['diffuse'] }, overrides = { encoder.effort = 'veryslow' } }, # keep this spelling"#;
    let authored = format!(
        r#"schema_version = 1
id = "inline-rules"
version = "1"
base = "cs-quality"
rules = [
    {{ match = {{ suffix = 'd', subtypes = ['diffuse'] }}, overrides = {{ encoder.effort = 'fast' }} }},{untouched}
]
"#
    );
    std::fs::write(&path, authored).unwrap();
    let mut pm = PresetsModel::new(Some(dir.path().to_path_buf()), Target::Cs);
    pm.select("inline-rules");
    assert_eq!(pm.status(), &Ok(()));

    let effort = "encoder.effort";
    for (expected, count) in [(Some("max"), 2), (None, 1), (Some("fast"), 2), (None, 1)] {
        if let Some(value) = expected {
            pm.set_branch_field(Subtype::Diffuse, "d", effort, json!(value));
        } else {
            pm.clear_branch_field(Subtype::Diffuse, "d", effort);
        }
        pm.save().unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(
            saved.contains(untouched),
            "untouched rule changed:\n{saved}"
        );
        let doc = saved.parse::<toml_edit::DocumentMut>().unwrap();
        assert_eq!(doc["rules"].as_array().unwrap().len(), count);
        if expected == Some("max") {
            assert!(
                saved.contains("match = { suffix = 'd', subtypes = ['diffuse'] }"),
                "editing Effort rewrote the rule's matcher:\n{saved}"
            );
        }
        pm.select("inline-rules");
        assert_eq!(
            pm.branch_field(Subtype::Diffuse, "d", effort),
            expected.map(|value| json!(value))
        );
    }
}

fn open_diffuse_preset(dir: &std::path::Path, id: &str) -> Harness<'static, AppModel> {
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.user_presets = Some(dir.to_path_buf());
    m.open_presets();
    let pm = m.presets_model();
    pm.select(id);
    assert_eq!(pm.status(), &Ok(()));
    let mut h = harness(m);
    h.run();
    collapse_pbr(&mut h);
    h.get_by_label_contains("Diffuse — ").click();
    h.run();
    h
}

fn effort_combo<'a>(h: &'a Harness<'static, AppModel>) -> egui_kittest::Node<'a> {
    h.query_all_by_role_and_label(eframe::egui::accesskit::Role::ComboBox, "Effort")
        .min_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .expect("the first visible Effort combo")
}

fn reset_preset_effort(h: &mut Harness<'static, AppModel>) {
    let y = effort_combo(h).rect().center().y;
    resets(h)
        .find(|n| (n.rect().center().y - y).abs() < 4.0)
        .expect("Reset on the Effort row")
        .click();
    h.run();
}

#[test]
fn preset_effort_can_be_reset_after_switching_to_rgba8() {
    use eframe::egui::accesskit::Role;
    use engine::config::Subtype;
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let mut h = open_diffuse_preset(dir.path(), "cs-quality");
    h.get_by_label("Duplicate").click();
    h.run();

    for (format, field) in [("bc7", "encoder.effort"), ("bc1", "encoder.bc1_search")] {
        h.state_mut().presets_model().set_field(
            Subtype::Diffuse,
            "format",
            json!([format, "unorm"]),
        );
        h.run();
        effort_combo(&h).click();
        h.run();
        effort_combo(&h)
            .get_by_role_and_label(Role::Button, "Fast")
            .click();
        h.run();
        let pm = h.state_mut().presets_model();
        assert_eq!(pm.field(Subtype::Diffuse, field), Some(json!("fast")));
        pm.set_field(Subtype::Diffuse, "format", json!(["rgba8", "unorm"]));
        h.run();

        assert!(effort_combo(&h).accesskit_node().is_disabled());
        assert_eq!(
            effort_combo(&h).accesskit_node().value().as_deref(),
            Some("Fast")
        );
        reset_preset_effort(&mut h);
        assert_eq!(
            h.state_mut().presets_model().field(Subtype::Diffuse, field),
            None
        );
    }
}

fn preset_format_effort(
    format: &str,
    before: [&str; 3],
    closed: &str,
    picked: &str,
    changed: [Option<&str>; 3],
) {
    use eframe::egui::accesskit::Role;
    use engine::config::Subtype;
    use serde_json::json;

    let d = tempfile::tempdir().unwrap();
    let tag = if format == "bc6h_uf16" {
        "n/a"
    } else {
        "unorm"
    };
    let [effort, search, radius] = before;
    let encoder = format!(
        "{{ effort = '{effort}', bc1_search = '{search}', bc45_search_radius = '{radius}' }}"
    );
    std::fs::write(
        d.path().join("format-map.toml"),
        format!(
            r#"schema_version = 1
id = "format-map"
version = "1"
base = "cs-quality"

[subtypes.diffuse]
format = "{format}"
color = {{ content = 'linear', tag = '{tag}' }}
encoder = {encoder}

[[rules]]
match = {{ suffix = 'd', subtypes = ['diffuse'] }}
overrides = {{ format = '{format}', color = {{ tag = '{tag}' }}, encoder = {encoder}, resize = 'half' }}
"#
        ),
    )
    .unwrap();
    for branch in [false, true] {
        let mut h = open_diffuse_preset(d.path(), "format-map");
        if branch {
            let parent = if format == "bc1" { "bc7" } else { "bc1" };
            h.state_mut().presets_model().set_field(
                Subtype::Diffuse,
                "format",
                json!([parent, "unorm"]),
            );
            h.run();
            h.get_by_label_contains("_d — ").click();
            h.run();
        }
        let combo = effort_combo(&h);
        assert_eq!(
            combo.accesskit_node().value().as_deref(),
            Some(closed),
            "{format}, branch={branch}"
        );
        combo.click();
        h.run();
        let combo = effort_combo(&h);
        assert!(combo
            .query_by_role_and_label(Role::Button, "Fast")
            .is_some());
        assert!(combo
            .query_by_role_and_label(Role::Button, "Default")
            .is_some());
        assert_eq!(
            combo.query_by_role_and_label(Role::Button, "Max").is_some(),
            format != "bc1"
        );
        combo.get_by_role_and_label(Role::Button, picked).click();
        h.run();
        let read = |h: &mut Harness<'static, AppModel>, branch: bool| {
            let pm = h.state_mut().presets_model();
            EFFORT_FIELDS.map(|f| {
                if branch {
                    pm.branch_field(Subtype::Diffuse, "d", f)
                } else {
                    pm.field(Subtype::Diffuse, f)
                }
            })
        };
        assert_eq!(
            read(&mut h, branch),
            std::array::from_fn(|i| Some(json!(changed[i].unwrap_or(before[i])))),
            "selection on {format}, branch={branch}"
        );
        reset_preset_effort(&mut h);
        assert_eq!(
            read(&mut h, branch),
            std::array::from_fn(|i| changed[i].is_none().then(|| json!(before[i]))),
            "reset on {format}, branch={branch}"
        );
        assert_eq!(read(&mut h, !branch), before.map(|v| Some(json!(v))));
    }
}

#[test]
fn preset_effort_dispatches_bc1() {
    preset_format_effort(
        "bc1",
        ["max", "fast", "max"],
        "Fast",
        "Default",
        [None, Some("default"), None],
    );
}

#[test]
fn preset_effort_dispatches_bc3() {
    preset_format_effort(
        "bc3",
        ["max", "fast", "default"],
        "Custom: search fast, radius default",
        "Max",
        [None, Some("default"), Some("max")],
    );
}

#[test]
fn preset_effort_dispatches_bc4() {
    preset_format_effort(
        "bc4",
        ["max", "default", "fast"],
        "Fast",
        "Max",
        [None, None, Some("max")],
    );
}

#[test]
fn preset_effort_dispatches_bc5() {
    preset_format_effort(
        "bc5",
        ["max", "default", "fast"],
        "Fast",
        "Max",
        [None, None, Some("max")],
    );
}

#[test]
fn preset_effort_dispatches_bc7() {
    preset_format_effort(
        "bc7",
        ["fast", "default", "max"],
        "Fast",
        "Max",
        [Some("max"), None, None],
    );
}

#[test]
fn preset_effort_dispatches_bc6h() {
    preset_format_effort(
        "bc6h_uf16",
        ["fast", "default", "max"],
        "Fast",
        "Max",
        [Some("max"), None, None],
    );
}

#[test]
fn preset_effort_names_the_overridden_branch_value_and_can_reset_it() {
    use engine::config::Subtype;

    let d = tempfile::tempdir().unwrap();
    std::fs::write(
        d.path().join("overridden.toml"),
        r#"schema_version = 1
id = "overridden"
version = "1"
base = "cs-quality"

[[rules]]
match = { suffix = 'd', subtypes = ['diffuse'] }
overrides = { encoder = { effort = 'ultrafast' } }

[[rules]]
match = { suffix = 'd' }
overrides = { encoder = { effort = 'max' } }
"#,
    )
    .unwrap();
    let mut h = open_diffuse_preset(d.path(), "overridden");
    h.get_by_label_contains("_d — ").click();
    h.run();
    assert_eq!(
        effort_combo(&h).accesskit_node().value().as_deref(),
        Some("Max")
    );
    h.get_by_label_contains("Set here: Ultra fast");
    reset_preset_effort(&mut h);
    assert_eq!(
        h.state_mut()
            .presets_model()
            .branch_field(Subtype::Diffuse, "d", "encoder.effort"),
        None
    );
    assert_eq!(
        effort_combo(&h).accesskit_node().value().as_deref(),
        Some("Max")
    );
    assert!(h.query_by_label_contains("Set here: Ultra fast").is_none());
}

/// Notes NC9, RC: a normal map can't use Kaiser, so its jobs use box, whichever table or rule of the preset set it. The
/// editor says so on the Mip filter combo ("Kaiser (uses Box)"); the stored preset is unchanged. `cs-max` names Kaiser
/// for colour maps, so its Normal row has a plain Box.
#[test]
fn a_preset_filter_a_row_cannot_use_shows_its_fallback() {
    use engine::config::{MipFilter, Subtype};
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_presets();
    m.presets_model().select("cs-max");
    let normal = m.presets_model().row(Subtype::Normal).unwrap();
    let filter = normal.profile.as_ref().unwrap().mips.filter;
    assert_eq!((filter, normal.filter_fallback), (MipFilter::Box, None));
    let (shown, _) = kaiser_combos(m, Subtype::Normal);
    assert_eq!(shown, [""; 0]);

    let kaiser = "mips = { filter = \"kaiser\" }";
    for (tables, row, branch) in [
        (format!("[categories.normal]\n{kaiser}\n"), true, true),
        (format!("[subtypes.normal]\n{kaiser}\n"), true, true),
        (
            format!("[[rules]]\nmatch = {{ suffix = \"n\", subtypes = [\"normal\"] }}\noverrides = {{ {kaiser} }}\n"),
            false,
            true,
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let head = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\ntarget = \"cs\"\n";
        std::fs::write(d.path().join("mine.toml"), format!("{head}{tables}")).unwrap();
        let mut m = AppModel::placeholder(GuiSettings::default());
        m.user_presets = Some(d.path().to_path_buf());
        m.open_presets();
        m.presets_model().select("mine");
        assert_eq!(m.presets_model().status(), &Ok(()));
        let before = m.presets_model().toml_text();
        let (shown, mut h) = kaiser_combos_in(m, Subtype::Normal, Some("n"));
        let want = usize::from(row) + usize::from(branch);
        assert_eq!(shown, vec!["Kaiser (uses Box)"; want], "{tables}");
        assert_eq!(h.state_mut().presets_model().toml_text(), before);
    }
}

/// Note NC9: a copy of `cs-max` whose diffuse is `color.content = "linear"` shows the Diffuse row as linear BC7, which
/// refuses Kaiser; but the inherited BC6H rule (`min_bit_depth`, `source_alpha`) gives an opaque 16-bit diffuse an
/// HDR format that keeps Kaiser. The combo says Box only for files no such rule changes.
#[test]
fn an_unscoped_filter_fallback_a_source_rule_can_change_is_qualified() {
    use engine::config::{MipFilter, Subtype};
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_presets();
    let pm = m.presets_model();
    pm.select("cs-max");
    pm.duplicate();
    pm.set_field(
        Subtype::Diffuse,
        "color.content",
        serde_json::json!("linear"),
    );
    let p = pm.row(Subtype::Diffuse).unwrap().profile.as_ref().unwrap();
    assert_eq!(
        (p.color.content, p.mips.filter),
        (engine::config::ColorContent::Linear, MipFilter::Kaiser)
    );
    let (shown, _) = kaiser_combos(m, Subtype::Diffuse);
    assert_eq!(shown, ["Kaiser (Box unless a rule applies)"], "{shown:?}");
}

/// Note NC9: a suffix branch's preview cannot know a file's path, so a rule scoped by a glob may still reach its files.
/// A `cs-quality`-based preset with Kaiser for colour maps, linear BC7 on Diffuse, and BC6H for diffuse maps under
/// `**/armor/**` shows the Diffuse row and its `_d` branch qualified: an armour `_d` file in BC6H keeps Kaiser.
#[test]
fn a_branch_qualifies_the_fallback_for_a_rule_on_a_path() {
    use engine::config::Subtype;
    let d = tempfile::tempdir().unwrap();
    std::fs::write(
        d.path().join("armor.toml"),
        "schema_version = 1\nid = \"armor\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\ntarget = \"cs\"\n\n\
[categories.color]\nmips = { filter = \"kaiser\" }\n\n[subtypes.diffuse]\ncolor = { content = \"linear\" }\n\n\
[[rules]]\nmatch = { glob = \"**/armor/**\", subtypes = [\"diffuse\"] }\n\
overrides = { format = \"bc6h_uf16\", color = { tag = \"n/a\" } }\n",
    )
    .unwrap();
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.user_presets = Some(d.path().to_path_buf());
    m.open_presets();
    m.presets_model().select("armor");
    assert_eq!(m.presets_model().status(), &Ok(()));
    let (shown, _) = kaiser_combos_in(m, Subtype::Diffuse, Some("d"));
    assert_eq!(
        shown,
        [
            "Kaiser (Box unless a rule applies)",
            "Kaiser (Box unless a rule applies)"
        ],
        "the row's combo, then the branch's: {shown:?}"
    );
}

/// Opens the Vanilla row of `st` and returns the closed combos whose value starts with "Kaiser".
fn kaiser_combos(
    m: AppModel,
    st: engine::config::Subtype,
) -> (Vec<String>, Harness<'static, AppModel>) {
    kaiser_combos_in(m, st, None)
}

/// [`kaiser_combos`] with the row's `branch` suffix branch open too.
fn kaiser_combos_in(
    m: AppModel,
    st: engine::config::Subtype,
    branch: Option<&str>,
) -> (Vec<String>, Harness<'static, AppModel>) {
    use eframe::egui::accesskit::Role;
    use sdc_gui::ui::settings_panel::subtype_label;
    let mut h = harness(m);
    h.run();
    collapse_pbr(&mut h);
    let headers = std::iter::once(format!("{} — ", subtype_label(st)))
        .chain(branch.map(|b| format!("_{b} — ")));
    for header in headers {
        h.query_all_by_role(Role::Button)
            .chain(h.query_all_by_role(Role::DisclosureTriangle))
            .find(|n| {
                n.accesskit_node()
                    .label()
                    .is_some_and(|l| l.starts_with(&header))
            })
            .unwrap_or_else(|| panic!("no header {header}"))
            .click();
        h.run();
    }
    let shown = h
        .query_all_by_role(Role::ComboBox)
        .filter_map(|n| n.accesskit_node().value().map(|v| v.to_string()))
        .filter(|v| v.starts_with("Kaiser"))
        .collect();
    (shown, h)
}

/// The PBR / CS family comes first and is long: fold it so the Vanilla rows are on screen.
fn collapse_pbr(h: &mut Harness<'static, AppModel>) {
    h.get_by_label("PBR / Community Shaders").click();
    h.run();
}

/// Note NS11: the Presets editor's Format combo names the format alone and a DDS tag row beside it carries the tag;
/// a Format pick writes the pair the type allows (the current tag where the format takes it).
#[test]
fn presets_keep_the_srgb_unorm_choice() {
    use eframe::egui::accesskit::Role;
    use engine::config::Subtype;
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_presets();
    m.presets_model().select("cs-quality");
    m.presets_model().duplicate();
    let mut h = harness(m);
    h.run();
    collapse_pbr(&mut h);
    h.get_by_label("Diffuse — BC7 · linear").click();
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "DDS tag");
    h.get_by_role_and_label(Role::ComboBox, "Format").click();
    h.run();
    assert!(
        h.query_by_label_contains("BC1 · linear").is_none(),
        "bare names only"
    );
    // Equal numbers keep the order of the offer; BC3 is stored as BC1 under this preset's removed alpha.
    assert_eq!(
        support::options_by_bpp(&h),
        [
            "BC1 4 bpp",
            "BC3 4 bpp",
            "BC4 4 bpp",
            "BC5 8 bpp",
            "BC6H 8 bpp",
            "BC7 8 bpp",
            "R8 8 bpp",
            "L16 16 bpp",
            "RG8 16 bpp",
            "RGB8 24 bpp",
            "RGBA8 32 bpp",
            "RGBA16F 64 bpp"
        ]
    );
    h.get_by_label("BC1 4 bpp").click();
    h.run();
    let field = |h: &mut egui_kittest::Harness<'_, AppModel>, f: &str| {
        h.state_mut().presets_model().field(Subtype::Diffuse, f)
    };
    assert_eq!(field(&mut h, "format"), Some(serde_json::json!("bc1")));
    assert_eq!(field(&mut h, "color.tag"), Some(serde_json::json!("unorm")));
}

/// Note NS11 (review I3): a preset that owns both Format and DDS tag has one reset, on Format, which drops both; the
/// DDS tag row has none, so no reset leaves BC7 inheriting the BC6H base's `n/a`.
#[test]
fn the_dds_tag_reset_never_leaves_an_invalid_inherited_pair() {
    use eframe::egui::accesskit::Role;
    use engine::config::Subtype;
    let d = tempfile::tempdir().unwrap();
    std::fs::write(
        d.path().join("hdr.toml"),
        "schema_version = 1\nid = \"hdr\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\
         [subtypes.diffuse]\nformat = \"bc6h_uf16\"\ncolor = { tag = \"n/a\" }\n",
    )
    .unwrap();
    std::fs::write(
        d.path().join("derived.toml"),
        "schema_version = 1\nid = \"derived\"\nversion = \"1.0.0\"\nbase = \"hdr\"\n",
    )
    .unwrap();
    let mut m = with_folder(d.path());
    m.presets_model().select("derived");
    m.presets_model().set_field(
        Subtype::Diffuse,
        "format",
        serde_json::json!(["bc7", "unorm"]),
    );
    let mut h = harness(m);
    h.run();
    collapse_pbr(&mut h);
    h.get_by_label("Diffuse — BC7 · linear").click();
    h.run();
    let line = |h: &egui_kittest::Harness<'_, AppModel>, name: &str| {
        let y = h
            .get_by_role_and_label(Role::ComboBox, name)
            .rect()
            .center()
            .y;
        resets(h)
            .filter(|n| (n.rect().center().y - y).abs() < 4.0)
            .count()
    };
    assert_eq!(line(&h, "Format"), 1, "Format resets the pair");
    assert_eq!(line(&h, "DDS tag"), 0, "the tag never resets alone");
}

/// `text` as the preset `mine`, open in the editor.
fn editor_of(dir: &std::path::Path, text: &str) -> AppModel {
    let head = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\ntarget = \"cs\"\n";
    std::fs::write(dir.join("mine.toml"), format!("{head}{text}")).unwrap();
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.user_presets = Some(dir.to_path_buf());
    m.open_presets();
    m.presets_model().select("mine");
    assert_eq!(m.presets_model().status(), &Ok(()));
    m
}

const CATEGORY_ROWS: [(&str, &[&str]); 3] = [
    (
        "All colour maps",
        &[
            "Mip filter",
            "Kaiser width",
            "Cutout filter",
            "Blend filter",
            "Cutout + blend filter",
            "Mip levels",
            "Edge",
        ],
    ),
    (
        "All normal maps",
        &["Mip levels", "Edge", "Normal base level"],
    ),
    ("All data maps", &["Mip levels", "Edge"]),
];

/// Every category's controls, by the names a screen reader gets.
fn category_controls() -> impl Iterator<Item = String> {
    CATEGORY_ROWS
        .into_iter()
        .flat_map(|(row, fields)| fields.iter().map(move |f| format!("{f}, {row}")))
}

/// The ↺ buttons, whose names begin alike.
fn resets<'a>(h: &'a Harness<'_, AppModel>) -> impl Iterator<Item = egui_kittest::Node<'a>> {
    h.query_all_by_label_contains("Reset ").filter(|n| {
        n.accesskit_node()
            .label()
            .is_some_and(|l| l != "Reset preset")
    })
}

fn open_categories(h: &mut Harness<'static, AppModel>) {
    for (row, _) in CATEGORY_ROWS {
        h.get_by_role_and_label(eframe::egui::accesskit::Role::DisclosureTriangle, row)
            .click();
        h.run();
    }
}

/// Note RC6: one row for each category, once, above both families, with the settings that act on it. The hover names the
/// types it reaches: HDR skies and cubemaps are colour, complex grass is data. Catches a row per family, and the editor's
/// own groups in place of the engine's.
#[test]
fn each_category_has_one_row_above_the_families() {
    use eframe::egui::accesskit::Role;
    use engine::config::{PresetCategory, Subtype};
    use sdc_gui::ui::settings_panel::subtype_label;
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(editor_of(d.path(), ""));
    h.run();
    let family = h.get_by_label("PBR / Community Shaders").rect().top();
    let rows: Vec<_> = CATEGORY_ROWS
        .map(|(row, _)| {
            h.get_by_role_and_label(Role::DisclosureTriangle, row)
                .rect()
        })
        .into();
    assert!(rows.windows(2).all(|r| r[0].bottom() <= r[1].top()));
    assert!(rows[2].bottom() <= family, "{rows:?} {family}");
    for (c, (row, _)) in PresetCategory::ALL.into_iter().zip(CATEGORY_ROWS) {
        h.get_by_role_and_label(Role::DisclosureTriangle, row)
            .hover();
        h.run();
        let tip = h.get_by_label_contains("Applies to ");
        let tip = tip.accesskit_node().value().unwrap_or_default();
        let named: Vec<&str> = tip["Applies to ".len()..]
            .split('.')
            .next()
            .unwrap()
            .split(", ")
            .collect();
        let types = Subtype::ALL
            .into_iter()
            .filter(|st| PresetCategory::of(*st) == c);
        assert_eq!(named, types.map(subtype_label).collect::<Vec<_>>(), "{row}");
    }
    open_categories(&mut h);
    for name in category_controls() {
        h.get_by_role_and_label(Role::ComboBox, &name);
    }
    let combos = h.query_all_by_role(Role::ComboBox);
    let own = combos.filter(|n| {
        n.accesskit_node()
            .label()
            .is_some_and(|l| l.contains(", All "))
    });
    assert_eq!(own.count(), category_controls().count());
}

/// Note RC6: a pick in a category's row is stored for the category, its types name it in their hint, the row counts it, and
/// ↺ drops it.
#[test]
fn a_pick_for_a_category_shows_in_its_types_and_resets() {
    use eframe::egui::accesskit::Role;
    use engine::config::PresetCategory::Color;
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(editor_of(d.path(), ""));
    h.run();
    open_categories(&mut h);
    let name = "Mip levels, All colour maps";
    assert_eq!(
        h.get_by_role_and_label(Role::ComboBox, name)
            .accesskit_node()
            .value()
            .as_deref(),
        Some("Full chain")
    );
    h.get_by_role_and_label(Role::ComboBox, name).click();
    h.run();
    h.get_by_label("3 levels").click();
    h.run();
    let own = |h: &mut Harness<'static, AppModel>, f: &str| {
        h.state_mut().presets_model().category_field(Color, f)
    };
    assert_eq!(own(&mut h, "mips.levels"), Some(serde_json::json!(3)));
    h.get_by_label("All colour maps (sets 1)");
    h.get_by_label("PBR / Community Shaders").click();
    h.run();
    h.get_by_label("Diffuse — BC7 · linear").scroll_to_me();
    h.run();
    h.get_by_label("Diffuse — BC7 · linear").click();
    h.run();
    h.get_by_label("All colour maps: 3 levels");

    // The entry for cutouts says that it follows the filter until it has one.
    let cutout = "Cutout filter, All colour maps";
    let shown = |h: &Harness<'static, AppModel>| {
        h.get_by_role_and_label(Role::ComboBox, cutout)
            .accesskit_node()
            .value()
            .map(|v| v.to_string())
    };
    assert_eq!(shown(&h).as_deref(), Some("As Mip filter"));
    h.get_by_role_and_label(Role::ComboBox, cutout)
        .scroll_to_me();
    h.run();
    h.get_by_role_and_label(Role::ComboBox, cutout).click();
    h.run();
    assert!(
        h.query_by_label("Mitchell").is_none(),
        "it can't be used there"
    );
    h.get_by_label("Tent").click();
    h.run();
    assert_eq!(
        own(&mut h, "mips.alpha_filter.cutout"),
        Some(serde_json::json!("tent"))
    );
    assert_eq!(shown(&h).as_deref(), Some("Tent"));
    // Each names its own field and row, and drops that alone.
    h.get_by_label("Reset Cutout filter, All colour maps")
        .click();
    h.run();
    assert_eq!(own(&mut h, "mips.levels"), Some(serde_json::json!(3)));
    h.get_by_label("Reset Mip levels, All colour maps").click();
    h.run();
    assert_eq!(resets(&h).count(), 0);
    assert_eq!(own(&mut h, "mips.levels"), None);
    assert_eq!(own(&mut h, "mips.alpha_filter.cutout"), None);
    assert!(!h
        .state_mut()
        .presets_model()
        .toml_text()
        .contains("categories"));
}

/// Notes FB6, RC6: a built-in shows its category's settings and none can be changed.
#[test]
fn a_built_ins_categories_are_read_only() {
    use eframe::egui::accesskit::Role;
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_presets();
    m.presets_model().select("cs-max");
    let mut h = harness(m);
    h.run();
    for (row, _) in [
        ("All colour maps (sets 1)", 0),
        ("All normal maps", 0),
        ("All data maps", 0),
    ] {
        h.get_by_role_and_label(Role::DisclosureTriangle, row)
            .click();
        h.run();
    }
    for name in category_controls() {
        let combo = h.get_by_role_and_label(Role::ComboBox, &name);
        assert!(combo.accesskit_node().is_disabled(), "{name}");
    }
    let filter = h.get_by_role_and_label(Role::ComboBox, "Mip filter, All colour maps");
    assert_eq!(filter.accesskit_node().value().as_deref(), Some("Kaiser"));
    h.get_by_label("base: Box");
}

/// Note RC6: the hover of a filter that a row doesn't use says what is used and why: the preset's own entry for cutouts, or
/// box for a type that can't take the filter. Neither says that it was set for every type.
#[test]
fn the_hover_of_a_replaced_filter_says_why() {
    use engine::config::Subtype;
    let cutout = "[categories.color]\nmips = { filter = \"mitchell\", alpha_filter = { cutout = \"tent\" } }\n[subtypes.diffuse]\nalpha.policy = \"cutout\"\n";
    let normal = "[categories.normal]\nmips.filter = \"tent\"\n";
    for (text, st, shown, says) in [
        (
            cutout,
            Subtype::Diffuse,
            "Mitchell (uses Tent)",
            "The preset has a filter of its own for this type's alpha policy (mips.alpha_filter.cutout): its files use Tent.",
        ),
        (
            normal,
            Subtype::Normal,
            "Tent (uses Box)",
            "Normal map can't keep it as shown: tent, Mitchell and Kaiser are for sRGB colour only; this texture uses box. Its files use Box (CFG-FILTER-IGNORED).",
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let (_, mut h) = kaiser_combos(editor_of(d.path(), text), st);
        h.get_by_value(shown).hover();
        h.run();
        h.get_by_label(says);
    }
}

/// Note RC6: what can't be used in the preset is named above the rows, and that it stays in the file.
#[test]
fn the_left_out_settings_are_named_in_the_editor() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(editor_of(d.path(), "[defaults]\nmips.levels = 3\n"));
    h.run();
    h.get_by_label("Not used, and kept in the file:");
    h.get_by_label("mine.toml: skipped \"mips\": a preset sets its mipmaps in [categories.color], [categories.normal] and [categories.data], not for every texture");
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(editor_of(d.path(), ""));
    h.run();
    assert!(h.query_by_label_contains("Not used").is_none());
}

/// Note RC6: with a hint and a ↺ in each row, the categories fit the centre at the widths users have, and so does the text
/// of what isn't used.
#[test]
fn the_category_rows_fit_the_centre() {
    use eframe::egui::accesskit::Role;
    let text = "[categories.color.mips]\nfilter = \"kaiser\"\nkaiser_width = 5\nalpha_filter = { cutout = \"tent\", blend = \"tent\", cutout_blend = \"tent\" }\nlevels = \"none\"\nedge = \"clamp\"\n[categories.normal.mips]\nlevels = \"none\"\nedge = \"clamp\"\nnormal_base = \"keep\"\n[categories.data.mips]\nlevels = \"none\"\nedge = \"clamp\"\n";
    for width in [1100.0, 1280.0, 1600.0] {
        let (d, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut m = support::opened(root.path());
        std::fs::write(
            d.path().join("mine.toml"),
            format!("schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n[defaults]\nmips.levels = 3\n{text}"),
        )
        .unwrap();
        m.user_presets = Some(d.path().to_path_buf());
        m.open_presets();
        m.presets_model().select("mine");
        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(eframe::egui::vec2(width, 900.0))
            .build_ui_state(sdc_gui::ui::draw, m);
        h.run();
        for (row, n) in [
            ("All colour maps", 7),
            ("All normal maps", 3),
            ("All data maps", 2),
        ] {
            let title = format!("{row} (sets {n})");
            h.get_by_role_and_label(Role::DisclosureTriangle, &title)
                .click();
            h.run();
        }
        // The centre's own rect grows with a row that is too wide, so the window's edge is the limit.
        let left = sdc_gui::ui::centre_rect(&h.ctx).unwrap().left();
        let texts = h.query_all_by_role(Role::Label).filter(|n| {
            let text = n.accesskit_node().value().unwrap_or_default();
            text.starts_with("base: ") || text.contains("skipped \"mips\"")
        });
        let texts: Vec<_> = texts.map(|n| n.rect()).collect();
        assert_eq!(texts.len(), category_controls().count() + 1, "{width}");
        for r in texts {
            assert!(r.left() >= left && r.right() <= width, "{width} {r:?}");
        }
        for name in category_controls() {
            let r = h.get_by_role_and_label(Role::ComboBox, &name).rect();
            assert!(
                r.left() >= left && r.right() <= width,
                "{width} {name} {r:?}"
            );
        }
        for name in category_controls() {
            let r = h.get_by_label(&format!("Reset {name}")).rect();
            assert!(r.right() <= width, "{width} {name} {r:?}");
        }
        let target = h.get_by_role_and_label(Role::ComboBox, "Preset target");
        assert!(
            target.rect().right() <= width,
            "{width} {:?}",
            target.rect()
        );
        let label = h.get_by_role_and_label(Role::Label, "Target").rect();
        let off = label.center().y - target.rect().center().y;
        assert!(off.abs() < 4.0, "{width}: Target stands by its label");
    }
}

/// A fill that isn't set says so, a typed 0 sets it, and a visit without a number sets nothing. Catches a box that shows 0
/// for it, where a 0 is no change, and one that commits what it shows.
#[test]
fn a_fill_of_zero_can_be_typed() {
    use eframe::egui::{accesskit::Role, Key};
    use engine::config::Subtype;
    use serde_json::json;
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_presets();
    m.presets_model().select("cs-quality");
    m.presets_model().duplicate();
    let mut h = harness(m);
    h.run();
    h.get_by_label_contains("PBR RMAOS —").click();
    h.run();
    let shown = |h: &Harness<'_, AppModel>, name: &str| {
        let node = h.get_by_role_and_label(Role::SpinButton, name);
        node.accesskit_node().value().map(|v| v.to_string())
    };
    let fill = |h: &mut Harness<'_, AppModel>, role: &str| {
        let field = format!("packing.fill.{role}");
        h.state_mut().presets_model().field(Subtype::Rmaos, &field)
    };
    let edit = |h: &mut Harness<'_, AppModel>, name: &str, text: &str| {
        let node = h.get_by_role_and_label(Role::SpinButton, name);
        node.scroll_to_me();
        h.run();
        h.get_by_role_and_label(Role::SpinButton, name).click();
        h.run();
        if !text.is_empty() {
            h.event(eframe::egui::Event::Text(text.into()));
            h.run();
        }
        h.key_press(Key::Enter);
        h.run();
    };
    edit(&mut h, "Specular fill value", "");
    assert_eq!(fill(&mut h, "specular"), None, "only looked at");
    assert!(!h.state_mut().presets_model().toml_text().contains("fill"));
    edit(&mut h, "AO fill value", "0");
    assert_eq!(fill(&mut h, "ao"), Some(json!(0)));
    assert_eq!(shown(&h, "AO fill value").as_deref(), Some("0"));
    edit(&mut h, "AO fill value", "-1");
    assert_eq!(fill(&mut h, "ao"), Some(json!(0)), "no fill is below 0");
    let unset = shown(&h, "Roughness fill value");
    assert_eq!(unset.as_deref(), Some("— not set"));
    edit(&mut h, "AO fill value", "300");
    assert_eq!(fill(&mut h, "ao"), Some(json!(255)));
}

/// A preset without a Target shows the project's Mode, also after a change with the tab open, in the centre and popped out,
/// and what the editor says stays. Catches rows built once for the Mode at the start.
#[test]
fn a_mode_change_reaches_the_open_preset() {
    use engine::config::Target;
    for popped in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = support::opened(d.path());
        m.user_presets = Some(d.path().join("presets"));
        m.presets_popped = popped;
        m.open_presets();
        m.presets_model().select("fast-preview");
        let mut h = harness(m);
        h.run();
        h.get_by_label("Loads as a cs preset");
        h.state_mut().presets_model().error = Some("still here".into());
        let mut land = |edit: fn(&mut AppModel), says: &str| {
            edit(h.state_mut());
            assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
            h.run();
            h.get_by_label(says);
            h.get_by_label("still here");
        };
        land(
            |m| m.set_target(Target::Vanilla),
            "Loads as a vanilla preset",
        );
        land(|m| m.undo(), "Loads as a cs preset");
    }
}

/// B26, Note SE2: Save writes a preset file with the line end that most of its lines have, and its byte order mark; the
/// preview shows the text without them. Catches a file written back with LF.
#[test]
fn save_keeps_the_line_end_of_the_file() {
    use engine::config::{Subtype, Target};
    use sdc_gui::model::presets::PresetsModel;
    let lines = [
        "schema_version = 1",
        "id = \"ends\"",
        "version = \"1.0.0\"",
        "base = \"cs-quality\"",
        "",
        "# note",
        "[subtypes.normal]",
        "resize = \"half\"",
    ];
    let of = |end: &str| lines.map(|l| format!("{l}{end}")).concat();
    let mixed = |most: &str, few: &str| of(most).replacen(most, few, 2);
    let bom = '\u{feff}';
    for (was, kept) in [
        (of("\r\n"), of("\r\n")),
        (of("\n"), of("\n")),
        (
            format!("{bom}{}", of("\r\n")),
            format!("{bom}{}", of("\r\n")),
        ),
        (
            of("\r\n").trim_end().to_string(),
            of("\r\n").trim_end().to_string(),
        ),
        (mixed("\r\n", "\n"), of("\r\n")),
        (mixed("\n", "\r\n"), of("\n")),
    ] {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("ends.toml");
        std::fs::write(&file, &was).unwrap();
        let mut pm = PresetsModel::new(Some(d.path().to_path_buf()), Target::Cs);
        pm.select("ends");
        assert_eq!(pm.status(), &Ok(()), "{was:?}");
        assert!(!pm.toml_text().contains(['\r', bom]), "{was:?}");
        pm.save().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), kept, "{was:?}");
        pm.set_field(Subtype::Normal, "mips.levels", serde_json::json!(5));
        pm.save().unwrap();
        let saved = std::fs::read_to_string(&file).unwrap();
        let crlf = saved.matches("\r\n").count();
        assert!(
            crlf == 0 || crlf == saved.matches('\n').count(),
            "{saved:?}"
        );
        assert_eq!(crlf > 0, kept.contains('\r'), "{saved:?}");
    }
}

/// Backlog D30, D33: the preset editor's number boxes write once, when the box is left, never per digit, and `inf` is
/// no number.
#[test]
fn a_preset_number_is_written_once_and_only_a_number() {
    use eframe::egui::{accesskit::Role, Event, Key};
    use engine::config::Subtype;
    use serde_json::json;
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_presets();
    m.presets_model().select("cs-quality");
    m.presets_model().duplicate();
    m.presets_model()
        .set_field(Subtype::Diffuse, "alpha.policy", json!("cutout"));
    let mut h = harness(m);
    h.run();
    for (branch, st, name, field) in [
        (
            "PBR RMAOS —",
            Subtype::Rmaos,
            "AO fill value",
            "packing.fill.ao",
        ),
        (
            "Diffuse —",
            Subtype::Diffuse,
            "Alpha threshold",
            "alpha.threshold",
        ),
    ] {
        if st == Subtype::Diffuse {
            collapse_pbr(&mut h);
        }
        h.get_by_label_contains(branch).click();
        h.run();
        let value = |h: &mut Harness<'_, AppModel>| h.state_mut().presets_model().field(st, field);
        crate::support::leave_number_box(&mut h, name, "inf");
        assert_eq!(value(&mut h), None, "{name}: inf");
        h.get_by_role_and_label(Role::SpinButton, name).focus();
        h.run_steps(4);
        for digit in ["2", "0"] {
            h.event(Event::Text(digit.into()));
            h.run_steps(4);
            assert_eq!(value(&mut h), None, "{name}: while typing");
        }
        h.key_press(Key::Tab);
        h.run_steps(4);
        assert_eq!(value(&mut h), Some(json!(20)), "{name}");
    }
}

/// D30: Save preset, New and Duplicate take the number still being typed, however the button is pressed.
#[test]
fn a_preset_button_takes_the_number_still_being_typed() {
    use eframe::egui::{accesskit::Role, Event, PointerButton, Pos2};
    use engine::config::Subtype;
    use sdc_gui::model::presets::PresetsModel;
    fn button(at: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }
    fn press(h: &mut Harness<'_, AppModel>, label: &str, how: &str) {
        if how == "accesskit" {
            h.get_by_role_and_label(Role::Button, label).click();
        } else {
            let at = h.get_by_role_and_label(Role::Button, label).rect().center();
            h.input_mut().events.push(Event::PointerMoved(at));
            h.run_steps(2);
            h.input_mut().events.push(button(at, true));
            if how == "two frames" {
                h.step();
            }
            h.input_mut().events.push(button(at, false));
        }
        h.run_steps(8);
    }
    fn typing(dir: &std::path::Path, saved: bool) -> Harness<'static, AppModel> {
        let mut m = AppModel::placeholder(GuiSettings::default());
        m.open_presets();
        let pm = m.presets_model();
        *pm = PresetsModel::new(Some(dir.to_path_buf()), engine::config::Target::Cs);
        pm.select("cs-quality");
        pm.duplicate();
        if saved {
            pm.save().unwrap();
        }
        let mut h = harness(m);
        h.run();
        h.get_by_label_contains("PBR RMAOS —").click();
        h.run();
        h.get_by_role_and_label(Role::SpinButton, "AO fill value")
            .focus();
        h.run_steps(4);
        h.event(Event::Text("20".into()));
        h.run_steps(4);
        h
    }
    for how in ["one frame", "two frames", "accesskit"] {
        for saved in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let mut h = typing(d.path(), saved);
            press(&mut h, "Save preset", how);
            let file = d.path().join("cs-quality-copy.toml");
            let text = std::fs::read_to_string(file).unwrap_or_default();
            assert!(text.contains("ao = 20"), "{how} saved={saved}: {text:?}");
        }
        for label in ["New", "Duplicate"] {
            let d = tempfile::tempdir().unwrap();
            let mut h = typing(d.path(), true);
            press(&mut h, label, how);
            let pm = h.state_mut().presets_model();
            assert_eq!(pm.id(), "cs-quality-copy", "{how} {label}: asks first");
            assert_eq!(
                pm.field(Subtype::Rmaos, "packing.fill.ao"),
                Some(serde_json::json!(20)),
                "{how} {label}"
            );
            assert!(h.query_by_label("Discard").is_some(), "{how} {label}");
        }
    }
}

/// The cubemap type's Mip filter says on its combo that a cubemap never uses it.
#[test]
fn the_cubemap_types_filter_says_it_does_nothing() {
    use eframe::egui::accesskit::Role;
    let dir = tempfile::tempdir().unwrap();
    let mut h = open_diffuse_preset(dir.path(), "cs-quality");
    // Close Diffuse, so that the only Mip filter of a type is the cube's.
    h.get_by_label_contains("Diffuse \u{2014} ").click();
    h.run();
    let header = "Cubemap \u{2014} ";
    h.get_by_label_contains(header).scroll_to_me();
    h.run();
    h.get_by_label_contains(header).click();
    h.run();
    support::instant_tips(&h.ctx);
    let filter = |h: &Harness<'_, AppModel>| {
        h.query_all_by_role_and_label(Role::ComboBox, "Mip filter")
            .max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
            .expect("a Mip filter combo")
            .rect()
    };
    h.query_all_by_role_and_label(Role::ComboBox, "Mip filter")
        .max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .expect("a Mip filter combo")
        .scroll_to_me();
    h.run();
    assert!(support::hover_says(
        &mut h,
        filter,
        "no effect on a cubemap"
    ));
}
