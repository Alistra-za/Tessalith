//! GUI tweaks (spec `2026-10-14-sdc-gui-tweaks-design.md`): the input name picker's model, delete sections and their
//! JSON, delete hits, the column checkboxes and arrows, the Preview button and the TruePBR JSON editor window.
use crate::support;
use eframe::egui;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use sdc_gui::model::pbr_export::json_entries;
use sdc_gui::model::sections::{delete_hits, written};
use sdc_gui::model::set_preview::{SetPreview, DEFAULT_CAP};
use sdc_gui::model::viewport3d::FRAME_LABEL;
use sdc_gui::model::AppModel;
use sdc_gui::pgp::writer::{entry_node, EntryInput};
use sdc_gui::sets_doc::SetsDoc;
use sdc_gui::ui::set_preview::{PREPARING, SETTINGS_BUTTON};
use sdc_gui::ui::State;
use serde_json::json;
use support::idle_long;
use support::*;

const ROCK_SET: &str = "landscape/rock01";

fn rock_key(m: &AppModel) -> String {
    json_entries(m)
        .into_iter()
        .find(|(v, _)| v.id == ROCK_SET)
        .expect("the rock set has an entry")
        .0
        .key
}

#[test]
fn an_input_name_aliases_every_member_and_the_set_keeps_its_settings() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_json_value(ROCK_SET, "specular_level", Some(json!(0.5)));
    assert_eq!(
        m.input_name_of(ROCK_SET).as_deref(),
        Some("textures/landscape/rock01")
    );
    let plan = m
        .input_name_plan(ROCK_SET, "textures/landscape/rock02.dds")
        .unwrap();
    let new_of = |k: &str| {
        plan.rows
            .iter()
            .find(|r| r.key == k)
            .map(|r| r.new.clone())
            .unwrap_or_else(|| panic!("no row {k} in {:?}", plan.rows))
    };
    assert_eq!(new_of("landscape/rock01.png"), "landscape/rock02.png");
    assert_eq!(
        new_of("landscape/rock01_normal.png"),
        "landscape/rock02_normal.png"
    );
    assert_eq!(
        plan.retarget,
        Some((ROCK_SET.to_string(), "landscape/rock02".to_string()))
    );
    let steps = m.history.undo.len();
    m.set_input_name(ROCK_SET, "textures/landscape/rock02")
        .unwrap();
    assert_eq!(m.history.undo.len(), steps + 1, "one undo step");
    idle_long(&mut m);
    let v = json_entries(&m)
        .into_iter()
        .find(|(v, _)| v.id == "landscape/rock02")
        .expect("the set under its new name")
        .0;
    assert_eq!(v.settings.get("specular_level"), Some(&json!(0.5)));
    assert!(d.path().join("textures/landscape/rock01.png").exists());
    m.undo();
    idle_long(&mut m);
    assert_eq!(
        m.input_name_of(ROCK_SET).as_deref(),
        Some("textures/landscape/rock01")
    );
}

/// Trace-debug 2026-11-04 #1 (Note FO1): a renamed set's input name moves its entry's `renamed_from`.
#[test]
fn input_name_on_renamed_set_moves_its_entry() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.rename_set(ROCK_SET, "Cliffs").unwrap();
    idle_long(&mut m);
    m.set_json_value("Cliffs", "specular_level", Some(json!(0.5)));
    idle_long(&mut m);
    m.set_input_name("Cliffs", "textures/landscape/rock02")
        .unwrap();
    idle_long(&mut m);
    let entries = m.sets_doc.as_ref().unwrap().entries();
    let e = entries.iter().find(|e| e.id == "Cliffs").expect("entry");
    assert_eq!(e.renamed_from.as_deref(), Some("landscape/rock02"));
    let views = sdc_gui::model::sets::set_views(&m);
    let v = views
        .iter()
        .find(|v| v.id.eq_ignore_ascii_case("Cliffs"))
        .unwrap_or_else(|| {
            panic!(
                "no Cliffs view in {:?}",
                views.iter().map(|v| v.id.clone()).collect::<Vec<_>>()
            )
        });
    assert!(
        v.settings.contains_key("specular_level"),
        "{:?}",
        v.settings
    );
    assert!(
        views.iter().all(|v| v.missing.is_empty()),
        "no entry reports NoFilesLeft or a stale edit: {:?}",
        views.iter().map(|v| &v.missing).collect::<Vec<_>>()
    );
    assert!(views.iter().all(|v| v.id != "landscape/rock02"));
}

#[test]
fn an_input_name_outside_the_project_or_the_same_name_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let m = pbr_opened(d.path());
    let e = m.input_name_plan(ROCK_SET, "meshes/rock02").unwrap_err();
    assert!(e.contains("textures/"), "{e}");
    let e = m
        .input_name_plan(ROCK_SET, "textures/landscape/rock01")
        .unwrap_err();
    assert!(e.contains("already"), "{e}");
    // leaf.png already has that name.
    let e = m
        .input_name_plan(ROCK_SET, "textures/landscape/leaf")
        .unwrap_err();
    assert!(e.contains("already has this name"), "{e}");
}

#[test]
fn sections_round_trip_in_sdc_project_toml() {
    let d = tempfile::tempdir().unwrap();
    let mut s = SetsDoc::open(d.path());
    let mut keys = sdc_gui::pgp::settings::Settings::new();
    keys.insert("delete".into(), json!(true));
    keys.insert("match1".into(), json!("landscape\\rock01"));
    s.add_section(&keys);
    s.set_section_value(0, "nif_filter", Some(json!("architecture\\whiterun")));
    s.save(false).unwrap();
    let text = std::fs::read_to_string(d.path().join("sdc-project.toml")).unwrap();
    assert!(text.contains("[[pgp_sections]]"), "{text}");
    let s = SetsDoc::open(d.path());
    let sec = &s.sections()[0];
    assert_eq!(sec["match1"], json!("landscape\\rock01"));
    assert_eq!(sec["nif_filter"], json!("architecture\\whiterun"));
    assert!(s.entries().is_empty(), "a section is not a set");
    let mut s = s;
    s.remove_section(0);
    assert!(s.sections().is_empty());
    assert!(!s.text().contains("pgp_sections"));
}

#[test]
fn retarget_moves_an_automatic_sets_entry_and_a_renamed_ones_source() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(
        d.path().join("sdc-project.toml"),
        "[[sets]]\nid = \"a/one\"\nparallax = true\n\n[[sets]]\nid = \"Shown\"\nrenamed_from = \"b/two\"\n\n\
         [[sets]]\nid = \"c/three\"\nborrow = { slot6 = \"a/one\" }\n",
    )
    .unwrap();
    let mut s = SetsDoc::open(d.path());
    s.retarget_auto("a/one", "a/uno");
    s.retarget_auto("b/two", "b/dos");
    let e = s.entries();
    assert!(e.iter().any(|e| e.id == "a/uno"
        && e.renamed_from.is_none()
        && e.settings.contains_key("parallax")));
    assert!(e
        .iter()
        .any(|e| e.id == "Shown" && e.renamed_from.as_deref() == Some("b/dos")));
    let c = e.iter().find(|e| e.id == "c/three").unwrap();
    assert_eq!(c.borrow.get(&6).map(String::as_str), Some("a/uno"));
}

/// Trace-debug 2026-10-16 #2: a retarget onto an id another entry already has is not done (never two entries).
#[test]
fn retarget_onto_an_existing_entry_leaves_both() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(
        d.path().join("sdc-project.toml"),
        "[[sets]]
id = \"a/one\"
parallax = true

[[sets]]
id = \"a/uno\"
hair = true
",
    )
    .unwrap();
    let mut s = SetsDoc::open(d.path());
    s.retarget_auto("a/one", "a/uno");
    let ids: Vec<String> = s.entries().iter().map(|e| e.id.clone()).collect();
    assert_eq!(ids, ["a/one", "a/uno"]);
}

/// Note HS13: with no entry at `from`, the order list and other sets' borrows follow the retarget.
#[test]
fn retarget_with_no_entry_moves_the_order_and_other_sets_borrows() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(
        d.path().join("sdc-project.toml"),
        "[project]\norder = [\"a/x\", \"a/y\", \"a/w\"]\n\n[[sets]]\nid = \"b/z\"\nborrow = { slot2 = \"a/x\" }\n",
    )
    .unwrap();
    let mut s = SetsDoc::open(d.path());
    s.retarget_auto("a/x", "a/q");
    assert_eq!(s.order(), ["a/q", "a/y", "a/w"]);
    let e = s.entries();
    assert_eq!(e[0].borrow.get(&2).map(String::as_str), Some("a/q"));
    assert_eq!(e.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["b/z"]);
}

/// Note HS13: an entry already at `to` stays; the order list (one place for the merged id) and borrows move.
#[test]
fn retarget_onto_an_existing_entry_moves_the_order_and_borrows() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(
        d.path().join("sdc-project.toml"),
        "[project]\norder = [\"a/one\", \"a/uno\", \"c/three\"]\n\n[[sets]]\nid = \"a/one\"\nparallax = true\n\n\
         [[sets]]\nid = \"a/uno\"\nhair = true\n\n[[sets]]\nid = \"c/three\"\nborrow = { slot6 = \"a/one\" }\n",
    )
    .unwrap();
    let mut s = SetsDoc::open(d.path());
    s.retarget_auto("a/one", "a/uno");
    let e = s.entries();
    let ids: Vec<&str> = e.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a/one", "a/uno", "c/three"]);
    assert_eq!(s.order(), ["a/uno", "c/three"]);
    let c = e.iter().find(|e| e.id == "c/three").unwrap();
    assert_eq!(c.borrow.get(&6).map(String::as_str), Some("a/uno"));
}

/// Pin: a created set is never retargeted, so the document and its revision stay as they were.
#[test]
fn retarget_leaves_a_created_set_alone() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(
        d.path().join("sdc-project.toml"),
        "[project]\norder = [\"a/x\"]\n\n[[sets]]\nid = \"a/x\"\ncreated = true\n",
    )
    .unwrap();
    let mut s = SetsDoc::open(d.path());
    let (text, rev) = (s.text(), s.rev());
    s.retarget_auto("a/x", "a/q");
    assert_eq!((s.text(), s.rev()), (text, rev));
}

#[test]
fn a_delete_section_is_written_last_with_only_its_keys() {
    let mut s = sdc_gui::pgp::settings::Settings::new();
    s.insert("match2".into(), json!("landscape/rock01_n"));
    s.insert("nif_filter".into(), json!("architecture/whiterun"));
    s.insert("delete".into(), json!(true));
    s.insert("parallax".into(), json!(true));
    assert!(written(&s));
    let v = entry_node(&EntryInput {
        settings: s.clone(),
        section: true,
        ..EntryInput::default()
    })
    .to_value();
    assert_eq!(
        v,
        json!({"match2": "landscape\\rock01_n.dds", "nif_filter": "architecture\\whiterun", "delete": true})
    );
    s.remove("delete");
    let v = entry_node(&EntryInput {
        settings: s.clone(),
        section: true,
        ..EntryInput::default()
    })
    .to_value();
    assert_eq!(v["delete"], json!(true), "a section always deletes");
    let mut only_mesh = sdc_gui::pgp::settings::Settings::new();
    only_mesh.insert("nif_filter".into(), json!("x"));
    only_mesh.insert("delete".into(), json!(true));
    assert!(!written(&only_mesh), "a mesh filter alone matches nothing");
}

#[test]
fn a_delete_section_that_matches_a_sets_texture_is_a_hit_and_goes_in_the_export() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.add_section("landscape\\rock01");
    let hits = delete_hits(&m);
    assert!(
        hits.iter().any(|h| h.section == 0 && h.set_id == ROCK_SET),
        "{hits:?}"
    );
    m.set_section_value(0, "match1", Some(json!("landscape\\elsewhere")));
    assert!(delete_hits(&m).is_empty());
    m.set_section_value(0, "path_contains", Some(json!("rock0")));
    assert!(delete_hits(&m).iter().any(|h| h.set_id == ROCK_SET));
    let hits = delete_hits(&m);
    assert!(
        std::sync::Arc::ptr_eq(&hits, &delete_hits(&m)),
        "no change, no rematch (REPORT #11)"
    );
    let p = sdc_gui::model::pbr_export::prepare(&m).expect("a JSON to write");
    let (id, deps, e) = p.entries.last().unwrap();
    assert_eq!(id, "delete section 1");
    assert!(deps.is_empty() && e.section);
    m.undo();
    m.undo();
    m.undo();
    assert!(m.sections().is_empty(), "each edit is a step");
}

#[test]
fn the_json_editors_show_selects_the_set_it_was_pressed_on() {
    use sdc_gui::model::pbr_export::written_json_entries;
    use sdc_gui::model::Selection;
    let d = tempfile::tempdir().unwrap();
    let m = key_less_json_sets(d.path());
    let candidates = json_entries(&m);
    let written = written_json_entries(&m);
    for id in ["landscape/empty", "landscape/other"] {
        assert!(
            candidates
                .iter()
                .any(|(v, _)| v.key.is_empty() && v.id == id),
            "{id} must have a candidate entry"
        );
        assert!(
            written.iter().any(|(v, _)| v.key.is_empty() && v.id == id),
            "{id} must survive the statics rule"
        );
    }
    let expected: Vec<_> = written
        .into_iter()
        .map(|(v, _)| {
            let selection = if v.key.is_empty() {
                Selection::SetId(v.id.clone())
            } else {
                Selection::Set(v.key)
            };
            (v.id, selection)
        })
        .collect();
    let mut h = harness(m, false);
    for (i, (id, want)) in expected.iter().enumerate() {
        let texture = "landscape/rock01.png";
        h.state_mut().0.expand(texture);
        h.run();
        let ctx = h.ctx.clone();
        sdc_gui::ui::actions::run("json-editor", &mut h.state_mut().0, &ctx);
        h.run();
        assert_eq!(h.state().0.centre_tab, sdc_gui::model::CentreTab::Json);
        assert_eq!(h.state().0.expanded.as_deref(), Some(texture));
        assert_eq!(h.query_all_by_label("Show").count(), expected.len());
        h.query_all_by_label("Show").nth(i).unwrap().scroll_to_me();
        h.run();
        h.query_all_by_label("Show").nth(i).unwrap().click();
        h.run();
        assert_eq!(&h.state().0.selection, want, "Show on {id}");
        assert!(
            h.state().0.expanded.is_none(),
            "Show on {id} must close the preview"
        );
        if id == "landscape/other" {
            assert_eq!(h.state().0.centre_tab, sdc_gui::model::CentreTab::Selection);
            let centre = sdc_gui::ui::centre_rect(&h.ctx).unwrap();
            assert!(
                h.query_all_by_label(id)
                    .any(|n| centre.contains(n.rect().center())),
                "the second borrower's editor head"
            );
        }
    }
}

#[test]
fn fix_path_from_the_3d_view_focuses_the_owning_field() {
    use egui_kittest::kittest::NodeT;
    use sdc_gui::model::SetTarget;
    let d = tempfile::tempdir().unwrap();
    let mut m = key_less_json_sets(d.path());
    let id = "landscape/other";
    let bad = r"..\name";
    m.set_json_value(id, "rename", Some(json!(bad)));
    idle_long(&mut m);
    let key = rock_key(&m);
    m.select_set(&key);
    m.settings.set_view_3d = true;
    m.settings.set_settings_open = false;
    m.open_problems(None);
    let mut h = harness(m, true);
    let (m, state) = h.state_mut();
    state.set3d.poll(m);
    h.run_steps(4);
    h.get_by_label(FRAME_LABEL);
    assert!(!h.state().0.settings.set_settings_open);
    h.get_by_label("Fix path").scroll_to_me();
    h.run_steps(4);
    h.get_by_label("Fix path").click();
    h.run_steps(4);
    assert!(h
        .query_all_by_role(egui::accesskit::Role::TextInput)
        .any(|n| n.accesskit_node().is_focused()
            && n.accesskit_node().value().as_deref() == Some(bad)));
    assert_eq!(h.state().0.selection, SetTarget::Id(id.into()).selection());
    assert!(h.query_by_label(FRAME_LABEL).is_none());
}

type H = Harness<'static, (AppModel, State)>;

fn harness(m: AppModel, preview: bool) -> H {
    let state = State {
        set3d: if preview {
            SetPreview::new(None, DEFAULT_CAP)
        } else {
            SetPreview::default()
        },
        ..State::default()
    };
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1600.0, 900.0))
        .build_ui_state(
            |ui, (m, s): &mut (AppModel, State)| sdc_gui::ui::draw_with(ui, m, s),
            (m, state),
        );
    h
}

/// Note JI1: the column ticks are the Settings tab's Columns group (they were the header's eyes).
#[test]
fn the_settings_column_ticks_hide_columns_and_the_arrows_collapse_and_expand_them() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.open_settings_tab();
    let mut h = harness(m, false);
    h.run();
    h.get_by_label("Textures column").click();
    h.run();
    assert!(h.state().0.settings.textures_hidden);
    assert!(h.query_by_label("Textures").is_none());
    h.get_by_label("Textures column").click();
    h.run();
    assert!(!h.state().0.settings.textures_hidden);
    h.get_by_label("Collapse Textures").click();
    h.run();
    assert!(h.state().0.settings.textures_collapsed);
    let strip = h.get_by_label("Textures");
    assert!(strip.rect().width() < 30.0);
    strip.click();
    h.run();
    assert!(!h.state().0.settings.textures_collapsed);
}

/// The collapse arrow's glyph is not its name (the audit in `accessible_names.rs` counts a name equal to the hover as
/// hover-only, so the name differs from "Collapse the Textures column").
#[test]
fn the_collapse_arrows_have_names() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(opened(d.path()), false);
    h.run();
    let arrow = h.get_by_label("Collapse Textures");
    assert_eq!(
        egui_kittest::kittest::NodeT::accesskit_node(&arrow).role(),
        egui::accesskit::Role::Button
    );
    assert!(h.query_by_label("◀").is_none(), "the glyph is not the name");
}

#[test]
fn the_preview_button_swaps_the_slot_cards_for_the_mesh_and_keeps_the_truepbr_settings() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    let key = rock_key(&m);
    m.select_set(&key);
    let mut h = harness(m, true);
    h.run();
    h.get_by_label("Diffuse thumbnail");
    widget(&h, egui::accesskit::Role::SpinButton, "Specular level");
    assert!(h.query_by_label(FRAME_LABEL).is_none());
    h.get_by_label("Preview").click();
    h.run();
    assert!(h.state().0.settings.set_view_3d);
    // The 3D view (no poll in this harness, so it may still be preparing).
    assert!(h.query_by_label(FRAME_LABEL).is_some() || h.query_by_label(PREPARING).is_some());
    assert!(h.query_by_label("Diffuse thumbnail").is_none());
    // AG132: the TruePBR settings are in their window.
    assert!(h.query_by_label("Specular level").is_none());
    h.get_by_label(SETTINGS_BUTTON).click();
    h.run();
    widget(&h, egui::accesskit::Role::SpinButton, "Specular level");
    h.get_by_label("Preview").click();
    h.run();
    assert!(!h.state().0.settings.set_view_3d);
    h.get_by_label("Diffuse thumbnail");
}

#[test]
fn the_json_editor_shows_each_set_and_adds_a_delete_section_that_crosses_out_the_set() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.open_json_editor();
    let mut h = harness(m, false);
    h.run();
    h.get_by_label(sdc_gui::ui::json_editor::WINDOW_TITLE);
    assert!(
        h.query_all_by_label("Show").count() >= 1,
        "the rock set's pill"
    );
    h.get_by_label("+ Add a delete section").click();
    h.run();
    assert_eq!(h.state().0.sections().len(), 1);
    h.get_by_label("Delete section 1");
    h.get_by_label_contains("matches no texture");
    h.state_mut()
        .0
        .set_section_value(0, "match1", Some(json!("landscape\\rock01")));
    h.run();
    h.get_by_label_contains("Delete section 1 deletes the shapes this set is for");
    h.get_by_label("Close PGPatcher JSON").click();
    h.run();
    assert!(!h.state().0.json_editor_open);
}

/// PBR grass (Task 5 fix round 1): the JSON editor's "+ key" menu offers no key grass ignores on a pbr_grass set,
/// since it would be stored, never shown, and come back on a switch to pbr; a pbr set still offers it.
#[test]
fn the_json_editor_add_menu_hides_grass_ignored_keys_on_a_pbr_grass_set() {
    let offers_emissive = |grass: bool| {
        let d = tempfile::tempdir().unwrap();
        let mut m = pbr_opened(d.path());
        if grass {
            m.set_shader(ROCK_SET, Some(engine::shader::Shader::PbrGrass.into()));
            idle_long(&mut m);
        }
        m.open_json_editor();
        let mut h = harness(m, false);
        h.run();
        let before = h.query_all_by_label("Emissive").count();
        h.query_all_by_label("+ key").next().unwrap().click();
        h.run();
        h.query_all_by_label("Emissive").count() > before
    };
    assert!(offers_emissive(false), "a pbr set offers emissive");
    assert!(!offers_emissive(true), "a pbr_grass set does not");
}

/// Trace-debug #12: three delete sections; type into section `typed`'s match1, then click section `removed`'s Remove.
/// Returns the match1 values left. The focus loss must edit the typed section, never a shifted neighbour.
fn remove_while_typing(typed: usize, removed: usize) -> Vec<String> {
    use egui_kittest::kittest::by;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    for p in ["aaa_one", "bbb_two", "ccc_three"] {
        m.add_section(p);
    }
    m.open_json_editor();
    let mut h = harness(m, false);
    h.run();
    let was = ["aaa_one", "bbb_two", "ccc_three"][typed];
    h.get(by().role(egui::accesskit::Role::TextInput).value(was))
        .click();
    h.run();
    h.key_press(egui::Key::End);
    h.run();
    h.input_mut().events.push(egui::Event::Text("X".into()));
    h.run();
    h.query_all_by_label("Remove").nth(removed).unwrap().click();
    h.run();
    h.run();
    h.state()
        .0
        .sections()
        .iter()
        .map(|s| {
            s.get("match1")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        })
        .collect()
}

#[test]
fn remove_section_with_focused_match_does_not_edit_next_section() {
    assert_eq!(remove_while_typing(1, 1), ["aaa_one", "ccc_three"]);
}

#[test]
fn remove_earlier_section_while_typing_in_a_later_one_edits_the_typed_section() {
    assert_eq!(remove_while_typing(2, 0), ["bbb_two", "ccc_threeX"]);
}

/// Trace-debug 2026-10-16 #33: with sdc-project.toml read-only the set entry cannot follow the new name, so neither
/// the input name box nor an Inputs rename writes the aliases.
#[test]
fn an_input_name_is_refused_while_sdc_project_toml_is_read_only() {
    use sdc_gui::model::rename::RenameMode;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let key = rock_key(&m);
    let bad = d.path().join("bad");
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(bad.join("sdc-project.toml"), "this is = = not toml\n").unwrap();
    m.sets_doc = Some(SetsDoc::open(&bad));
    assert!(m.sets_doc.as_ref().unwrap().read_only());
    let before = m.project.as_ref().unwrap().text();
    let e = m
        .set_input_name(ROCK_SET, "textures/landscape/rock02")
        .unwrap_err();
    assert!(e.contains("sdc-project.toml"), "{e}");
    m.click_set(&key, false, false);
    m.open_rename(RenameMode::Inputs);
    if let Some(sdc_gui::model::Dialog::Rename(r)) = m.dialog.as_mut() {
        r.recipe.prefix = "steel_".into();
    }
    assert!(!m.apply_rename());
    assert_eq!(m.project.as_ref().unwrap().text(), before);
}

/// Note SI: a dot inside a texture's name is part of the name.
#[test]
fn a_delete_section_on_a_dotted_name_warns_on_that_set_alone() {
    let d = tempfile::tempdir().unwrap();
    let x = d.path().join("textures/x");
    std::fs::create_dir_all(&x).unwrap();
    for name in ["rock.png", "rock.v2.png"] {
        image::RgbImage::from_pixel(16, 16, image::Rgb([9, 9, 9]))
            .save(x.join(name))
            .unwrap();
    }
    let mut m = opened_as_the_app(d.path().join("textures"), d.path().join("export"));
    for (path, set) in [("x\\rock.v2", "x/rock.v2"), ("x\\rock", "x/rock")] {
        m.add_section(path);
        let i = m.sections().len() - 1;
        let hit: Vec<String> = delete_hits(&m)
            .iter()
            .filter(|h| h.section == i)
            .map(|h| h.set_id.clone())
            .collect();
        assert_eq!(hit, [set], "{path}");
        let written = &written_sections(&m)[i];
        assert_eq!(written["match1"], json!(format!("{path}.dds")));
    }
}

/// Note SI: a typed Match path is what the set's entry matches, so the warning follows it.
#[test]
fn the_delete_warning_follows_a_typed_match_path() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let hit = |m: &AppModel| delete_hits(m).iter().any(|h| h.set_id == ROCK_SET);
    m.add_section("");
    m.set_section_value(0, "match2", Some(json!("landscape\\rock01_n")));
    assert!(
        hit(&m),
        "the set's own normal, while the diffuse match is its own"
    );
    let typed = "architecture\\whiterun\\wrstone";
    m.set_json_value(ROCK_SET, "match1", Some(json!(typed)));
    idle_long(&mut m);
    assert!(
        !hit(&m),
        "shapes the entry is for no longer carry that normal"
    );
    let p = sdc_gui::model::pbr_export::prepare(&m).expect("a JSON to write");
    let set = p
        .entries
        .iter()
        .find(|e| e.0 == ROCK_SET)
        .expect("the set's entry");
    assert_eq!(
        entry_node(&set.2).to_value()["match1"],
        json!(format!("{typed}.dds"))
    );
    m.set_section_value(0, "match2", None);
    m.set_section_value(0, "match1", Some(json!("landscape\\rock01")));
    assert!(
        !hit(&m),
        "the entry no longer matches the set's own diffuse"
    );
    m.set_section_value(0, "match1", Some(json!(typed)));
    assert!(hit(&m), "{:?}", delete_hits(&m));
    m.set_section_value(0, "match1", None);
    m.set_section_value(0, "path_contains", Some(json!("wrstone")));
    assert!(hit(&m));
    // The entry's own `path_contains`, against each kind of section match.
    m.set_json_value(ROCK_SET, "match1", None);
    m.set_json_value(ROCK_SET, "path_contains", Some(json!("wrstone")));
    idle_long(&mut m);
    m.set_section_value(0, "path_contains", Some(json!("architecture\\wrstone")));
    assert!(hit(&m), "the section's text holds the entry's");
    m.set_section_value(0, "path_contains", None);
    m.set_section_value(0, "match1", Some(json!("architecture\\wrstone01")));
    assert!(hit(&m), "the section's path holds the entry's text");
    m.set_section_value(0, "match1", Some(json!("architecture\\other")));
    assert!(!hit(&m));
}

/// The delete sections as the export writes them.
fn written_sections(m: &AppModel) -> Vec<serde_json::Value> {
    let p = sdc_gui::model::pbr_export::prepare(m).expect("a JSON to write");
    let sections = p.entries.iter().filter(|e| e.2.section);
    sections.map(|e| entry_node(&e.2).to_value()).collect()
}

/// Note SI3: a stored match is written as it stands, however it looks; the editor names one that looks wrong.
#[test]
fn a_stored_delete_match_is_written_as_it_stands_and_named() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let toml = "[[pgp_sections]]\nmatch1 = 'clutter\\old\\..\\glow01'\nmatch2 = 'C:\\x\\a_n'\n\
                match3 = 'clutter\\\\b_g'\ndelete = true\n";
    std::fs::write(d.path().join("sdc-project.toml"), toml).unwrap();
    m.sets_doc = Some(SetsDoc::open(d.path()));
    let v = &written_sections(&m)[0];
    assert_eq!(v["match1"], json!("clutter\\old\\..\\glow01.dds"));
    assert_eq!(v["match2"], json!("C:\\x\\a_n.dds"));
    assert_eq!(v["match3"], json!("clutter\\\\b_g.dds"));
    m.open_json_editor();
    let mut h = harness(m, false);
    h.run();
    h.get_by_label_contains("match1: must not contain '..'");
    h.get_by_label_contains("match2: must be relative, not name a drive");
    h.get_by_label_contains("match3: a doubled separator");
}

/// Note SI3, P13: a typed leading separator is dropped; a newly typed drive path is not stored and stays in the box.
#[test]
fn a_typed_drive_path_stays_in_the_box_and_is_not_stored() {
    use egui_kittest::kittest::{by, NodeT as _};
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.add_section("aaa_one");
    m.set_section_value(0, "match1", Some(json!("\\textures\\aaa_two")));
    let stored = |m: &AppModel| m.sections()[0]["match1"].clone();
    assert_eq!(stored(&m), json!("textures\\aaa_two"));
    m.open_json_editor();
    let mut h = harness(m, false);
    h.run();
    let role = egui::accesskit::Role::TextInput;
    h.get(by().role(role).value("textures\\aaa_two")).click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run();
    let drive = "C:\\Data\\textures\\glow01";
    h.input_mut().events.push(egui::Event::Text(drive.into()));
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    h.run();
    assert_eq!(stored(&h.state().0), json!("textures\\aaa_two"));
    let kept = h.query_all_by_role(role);
    assert!(kept
        .into_iter()
        .any(|n| n.accesskit_node().value().as_deref() == Some(drive)));
    h.get_by_label_contains("not stored");
}

/// Note SI1: `path_contains` is compared with the diffuse as PGPatcher prepares it.
#[test]
fn path_contains_is_compared_with_the_prepared_diffuse() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let hit = |m: &AppModel| delete_hits(m).iter().any(|h| h.set_id == ROCK_SET);
    m.add_section("");
    m.set_section_value(0, "path_contains", Some(json!(".dds")));
    assert!(!hit(&m), "PGPatcher drops the extension before it searches");
    m.remove_section(0);
    m.set_json_value(ROCK_SET, "match1", Some(json!("")));
    m.set_json_value(
        ROCK_SET,
        "path_contains",
        Some(json!("textures\\architecture\\")),
    );
    idle_long(&mut m);
    m.add_section("architecture\\wrstone");
    assert!(hit(&m), "the entry's text is in the section's diffuse");
    m.set_section_value(0, "match1", None);
    m.set_section_value(0, "path_contains", Some(json!(".dds")));
    assert!(!hit(&m), "PGPatcher drops the extension before it searches");
    // PGPatcher drops a doubled separator in front of the file name.
    m.set_json_value(ROCK_SET, "path_contains", Some(json!("textures\\foo\\bar")));
    idle_long(&mut m);
    m.set_section_value(0, "path_contains", None);
    m.set_section_value(0, "match1", Some(json!("foo\\\\bar")));
    assert!(hit(&m), "{:?}", m.sections());
    m.set_json_value(
        ROCK_SET,
        "path_contains",
        Some(json!("textures\\architecture\\")),
    );
    idle_long(&mut m);
    m.set_section_value(0, "match1", None);
    m.set_section_value(0, "path_contains", Some(json!(".dds")));
    let p = sdc_gui::model::pbr_export::prepare(&m).expect("a JSON to write");
    let set = p
        .entries
        .iter()
        .find(|e| e.0 == ROCK_SET)
        .expect("the set's entry");
    let v = entry_node(&set.2).to_value();
    assert_eq!(v["path_contains"], json!("textures\\architecture\\"));
    assert_eq!(written_sections(&m)[0]["path_contains"], json!(".dds"));
}

/// A refused path stays in its box when a section above it is removed.
#[test]
fn removing_a_section_keeps_the_refused_text_of_the_next() {
    use egui_kittest::kittest::{by, NodeT as _};
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.add_section("aaa_one");
    m.add_section("bbb_two");
    m.open_json_editor();
    let mut h = harness(m, false);
    h.run();
    let role = egui::accesskit::Role::TextInput;
    h.get(by().role(role).value("bbb_two")).click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run();
    let drive = "C:\\Data\\textures\\glow01";
    h.input_mut().events.push(egui::Event::Text(drive.into()));
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    h.get_all_by_label("Remove").next().unwrap().click();
    h.run();
    h.run();
    let written = written_sections(&h.state().0);
    assert_eq!(written.len(), 1);
    assert_eq!(written[0]["match1"], json!("bbb_two.dds"));
    let kept = h.query_all_by_role(role);
    assert!(kept
        .into_iter()
        .any(|n| n.accesskit_node().value().as_deref() == Some(drive)));
    h.get_by_label_contains("not stored");
}
