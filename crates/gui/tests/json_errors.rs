//! Task 13 (item 11, DECISIONS AG106-AG110): the PGPatcher JSON editor shows its errors on the entries, counts them,
//! walks them with Next error / Prev (F8 / Shift+F8), filters by search, and builds its JSON text once per revision.
use crate::support;
use eframe::egui::{self, accesskit::Role, Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::Harness;
use engine::config::Subtype;
use sdc_gui::model::{Answer, AppModel};
use sdc_gui::ui::{actions, json_editor};
use serde_json::json;
use std::time::Duration;
use support::*;

const ROCK: &str = "landscape/rock01";
const LEAF: &str = "landscape/leaf";
const FOLIAGE: &str = "subsurface foliage is on but the set has no subsurface texture";

fn two_sets(dir: &std::path::Path, leaf: Subtype) -> AppModel {
    let mut m = pbr_opened(dir);
    m.decide("landscape/leaf.png", Answer::Subtype(leaf));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.json_editor_open = true;
    m
}

/// Both sets get the foliage block; the leaf also gets a pitfall (Delete wins over the other alpha keys).
fn broken(dir: &std::path::Path) -> AppModel {
    let mut m = two_sets(dir, Subtype::PbrAlbedo);
    for id in [ROCK, LEAF] {
        m.set_json_value(id, "subsurface_foliage", Some(json!(true)));
    }
    m.set_json_value(LEAF, "alphaprop_delete", Some(json!(true)));
    m.set_json_value(LEAF, "alphaprop_thresh", Some(json!(10)));
    m
}

fn harness(m: AppModel) -> Harness<'static, AppModel> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| json_editor::view(ui, m), m);
    let mut h = h;
    h.run();
    h
}

/// The entries drawn open: each has a "+ key" menu.
fn open_entries(h: &Harness<'static, AppModel>) -> usize {
    h.query_all_by_label("+ key").count()
}

fn collapse_all(h: &mut Harness<'static, AppModel>) {
    while h.query_all_by_label("Collapse").next().is_some() {
        h.query_all_by_label("Collapse").next().unwrap().click();
        h.run();
    }
    assert_eq!(open_entries(h), 0);
}

/// The search box: the second text box of the window (Note BH7 put the JSON name field first).
fn search(h: &mut Harness<'static, AppModel>, text: &str) {
    h.query_all_by_role(Role::TextInput).nth(1).unwrap().click();
    h.run();
    h.query_all_by_role(Role::TextInput)
        .nth(1)
        .unwrap()
        .type_text(text);
    h.run();
}

#[test]
fn json_issues_keep_their_order_spelling_and_owner() {
    use sdc_gui::model::pbr_export::json_issues;
    let d = tempfile::tempdir().unwrap();
    let m = broken(d.path());
    let all = json_issues(&m, &[ROCK, LEAF]);
    let text = format!("{FOLIAGE} (_s)");
    assert_eq!(
        all.errors,
        [(LEAF.into(), text.clone()), (ROCK.into(), text.clone())]
    );
    assert_eq!(all.warnings.len(), 1);
    let (id, warning) = &all.warnings[0];
    assert_eq!(id, LEAF);
    assert!(warning.contains("Delete wins") && !warning.starts_with(LEAF));
    assert!(all.general_errors.is_empty() && all.general_warnings.is_empty());

    let one = json_issues(&m, &[r"Landscape\ROCK01"]);
    assert_eq!(one.errors, all.errors[1..]);
    assert!(one.warnings.is_empty());
    assert_eq!(one.general_errors, [format!("{LEAF}: {text}")]);
    assert_eq!(one.general_warnings, [format!("{LEAF}: {warning}")]);

    let d = tempfile::tempdir().unwrap();
    let mut m = textures_fixture(
        d.path(),
        &["landscape/über.png", "landscape/über_normal.png"],
        "[files.\"landscape/über.png\"]\nsubtype = \"pbr_albedo\"\n[files.\"landscape/über_normal.png\"]\nsubtype = \"pbr_normal\"",
    );
    m.set_json_value("landscape/über", "subsurface_foliage", Some(json!(true)));
    let unicode = json_issues(&m, &[r"Landscape\ÜBER"]);
    assert_eq!(unicode.errors, [("landscape/über".into(), text)]);
    assert!(unicode.general_errors.is_empty());
}

fn many_entries(dir: &std::path::Path, n: usize) -> AppModel {
    use std::fmt::Write as _;

    let mut files = vec![];
    let mut toml = String::new();
    for i in 0..n {
        for (suffix, kind) in [("", "albedo"), ("_normal", "normal")] {
            let file = format!("landscape/p{i:04}{suffix}.png");
            writeln!(toml, "[files.\"{file}\"]\nsubtype = \"pbr_{kind}\"").unwrap();
            files.push(file);
        }
    }
    let names = files.iter().map(String::as_str).collect::<Vec<_>>();
    let mut m = textures_fixture(dir, &names, &toml);
    m.edit_docs("Foliage", None, true, move |_, d| {
        for i in 0..n {
            d.set_value(
                &format!("landscape/p{i:04}"),
                "subsurface_foliage",
                Some(json!(true)),
            );
        }
    });
    idle(&mut m);
    m.json_editor_open = true;
    m
}

#[test]
fn json_issues_fold_ids_once_per_entry_and_issue() {
    use engine::sets::id_folds;
    use sdc_gui::model::pbr_export::{json_issues, written_json_entries};
    let folds = |n| {
        let d = tempfile::tempdir().unwrap();
        let m = many_entries(d.path(), n);
        let entries = written_json_entries(&m);
        assert_eq!(entries.len(), n);
        let ids: Vec<_> = entries.iter().map(|(v, _)| v.id.as_str()).collect();
        // Warm the caches of export blocks and pitfalls. Only issue placement counts.
        let issues = json_issues(&m, &ids);
        assert_eq!(issues.errors.len(), n);
        let before = id_folds();
        let all = json_issues(&m, &ids);
        let general = json_issues(&m, &[]);
        assert_eq!((all.errors.len(), general.general_errors.len()), (n, n));
        id_folds() - before
    };
    let counts = [100, 200].map(folds);
    eprintln!("Issue placement at 100 and 200 entries: {counts:?} folds");
    assert!(
        (100..=400).contains(&counts[0]) && (200..=800).contains(&counts[1]),
        "{counts:?}"
    );
}

#[test]
fn a_large_editor_draws_only_nearby_entries_and_reaches_the_last_error() {
    use sdc_gui::ui::pgp_fields::context_builds;
    let draw = |n| {
        let d = tempfile::tempdir().unwrap();
        let mut h = harness(many_entries(d.path(), n));
        h.get_by_label(&format!("showing {n} of {n}"));
        let before = context_builds();
        h.step();
        (d, h, context_builds() - before)
    };
    let small = draw(100).2;
    let (_d, mut h, large) = draw(300);
    eprintln!("drawn: {small}, {large}");
    assert!(
        (1..40).contains(&small) && (1..40).contains(&large),
        "drawn: {small}, {large}"
    );
    h.key_press_modifiers(Modifiers::SHIFT, Key::F8);
    h.run_steps(20);
    let last = h.get_by_label("landscape/p0299");
    assert!((100.0..900.0).contains(&last.rect().center().y));
    search(&mut h, "p0173");
    h.get_by_label("showing 1 of 300");
    h.get_by_label("landscape/p0173");
}

#[test]
fn wrapped_pills_settle_before_error_jumps() {
    use sdc_gui::ui::pgp_fields::context_builds;
    let d = tempfile::tempdir().unwrap();
    let mut m = many_entries(d.path(), 40);
    m.edit_docs("More pills", None, true, |_, doc| {
        for i in 0..40 {
            let id = format!("landscape/p{i:04}");
            for key in [
                "roughness_scale",
                "specular_level",
                "emissive_scale",
                "coat_strength",
            ] {
                doc.set_value(&id, key, Some(json!(1.5)));
            }
        }
    });
    idle(&mut m);
    let before = context_builds();
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(610.0, 800.0))
        .build_ui_state(json_editor::view, m);
    h.run();
    let measured = context_builds() - before;
    let first = h.get_by_label("landscape/p0000").rect().top();
    let second = h.get_by_label("landscape/p0001").rect().top();
    assert!(second - first > 130.0, "pills must wrap");
    let before = context_builds();
    h.step();
    assert!(context_builds() - before < 10);
    h.key_press_modifiers(Modifiers::SHIFT, Key::F8);
    h.run_steps(20);
    let last = h.get_by_label("landscape/p0039");
    assert!(
        (last.rect().top() + second - first - 800.0).abs() < 20.0,
        "last top {}, row height {}",
        last.rect().top(),
        second - first
    );
    assert!((100.0..800.0).contains(&last.rect().center().y));
    h.get_by_label("Next error").click();
    h.run_steps(20);
    assert!((100.0..800.0).contains(&h.get_by_label("landscape/p0000").rect().center().y));
    assert!(
        measured >= 3 * 40,
        "only {measured} layouts including the unwrapped pass"
    );
}

#[test]
fn only_changed_offscreen_entries_are_measured_again() {
    use sdc_gui::ui::pgp_fields::context_builds;
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(many_entries(d.path(), 300));
    let last = "landscape/p0299";
    assert!(h.query_by_label(last).is_none());
    h.state_mut()
        .set_json_value(last, "specular_level", Some(json!(1.5)));
    let before = context_builds();
    h.step();
    let drawn = context_builds() - before;
    assert!(drawn < 40, "{drawn} entries drawn for one edit");
    assert!(
        h.query_by_label(last).is_some(),
        "missed off-screen settings"
    );
    h.step();
    assert!(h.query_by_label(last).is_some(), "confirm the new height");
    h.run();
    assert!(h.query_by_label(last).is_none());
}

#[test]
fn a_delete_warning_remeasures_the_offscreen_entry_it_hits() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(many_entries(d.path(), 40));
    h.state_mut().add_section("");
    h.state_mut()
        .set_section_value(0, "path_contains", Some(json!("p0039")));
    h.step();
    h.get_by_label_contains("Delete section 1 deletes");
    assert!(h.query_by_label("landscape/p0038").is_none());
    h.run();
    assert!(h.query_by_label("landscape/p0039").is_none());
}

fn wheel_down(h: &mut Harness<'static, AppModel>) {
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -1800.0),
        source: egui::MouseWheelSource::Wheel,
        phase: egui::TouchPhase::Move,
        modifiers: Default::default(),
    });
    h.run_steps(15);
}

fn scroll_past_first(h: &mut Harness<'static, AppModel>) {
    h.hover_at(egui::pos2(980.0, 650.0));
    wheel_down(h);
    assert!(h.get_by_label("landscape/p0000").rect().bottom() < 0.0);
}

#[test]
fn scrolling_keeps_a_drag_through_release() {
    let d = tempfile::tempdir().unwrap();
    let mut m = many_entries(d.path(), 40);
    m.set_json_value("landscape/p0000", "specular_level", Some(json!(2.0)));
    let mut h = harness(m);
    let start = h
        .get_by_role_and_label(Role::SpinButton, "Specular level")
        .rect()
        .center();
    h.hover_at(start);
    h.drag_at(start);
    h.hover_at(start + egui::vec2(40.0, 0.0));
    h.run_steps(4);
    assert!(h.ctx.dragged_id().is_some());
    wheel_down(&mut h);
    assert!(h.get_by_label("landscape/p0000").rect().bottom() < 0.0);
    let value = |m: &AppModel| {
        sdc_gui::model::sets::views(m)
            .iter()
            .find(|v| v.id == "landscape/p0000")
            .unwrap()
            .settings["specular_level"]
            .as_f64()
            .unwrap()
    };
    let before = value(h.state());
    assert!(
        before > 2.0,
        "the first drag did not change the stored value"
    );
    let end = start + egui::vec2(120.0, 0.0);
    h.hover_at(end);
    h.step();
    assert!(value(h.state()) > before, "drag stopped off screen");
    h.event(egui::Event::PointerButton {
        pos: end,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.step();
    assert!(h.get_by_label("landscape/p0000").rect().bottom() < 0.0);
    h.run_steps(3);
    assert!(h.query_by_label("landscape/p0000").is_none());
}

#[test]
fn shift_tab_reaches_a_skipped_previous_entry() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(many_entries(d.path(), 40));
    h.query_all_by_label("Collapse").nth(1).unwrap().focus();
    h.run_steps(2);
    h.hover_at(egui::pos2(980.0, 650.0));
    wheel_down(&mut h);
    assert!(h.query_by_label("landscape/p0000").is_none());
    assert!(h.get_by_label("landscape/p0001").rect().bottom() < 0.0);
    h.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
    h.run_steps(15);
    h.get_by_label("landscape/p0000");
    let menu = h.query_all_by_label("+ key").next().unwrap();
    assert!(menu.is_focused() && (100.0..900.0).contains(&menu.rect().center().y));
}

#[test]
fn scrolling_keeps_a_draft_and_tab_reaches_the_next_entry() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(many_entries(d.path(), 40));
    h.query_all_by_label("Match path").next().unwrap().focus();
    h.run_steps(2);
    h.event(egui::Event::Text("unfinished".into()));
    h.run_steps(2);
    scroll_past_first(&mut h);
    let field = h.query_all_by_label("Match path").next().unwrap();
    assert!(field.is_focused());
    assert!(field
        .accesskit_node()
        .value()
        .unwrap()
        .contains("unfinished"));
    h.query_all_by_label("+ key").next().unwrap().focus();
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(12);
    let focused = h
        .query_all_by_label("Collapse")
        .find(|n| n.is_focused())
        .unwrap();
    assert!(
        (focused.rect().center().y - h.get_by_label("landscape/p0001").rect().center().y).abs()
            < 8.0
    );
}

#[test]
fn scrolling_keeps_an_open_key_menu() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(many_entries(d.path(), 40));
    h.query_all_by_label("+ key").next().unwrap().click();
    h.run();
    h.get_by_label("Match");
    h.key_press_modifiers(Modifiers::SHIFT, Key::F8);
    h.run_steps(20);
    assert!(h.get_by_label("landscape/p0000").rect().bottom() < 0.0);
    h.get_by_label("Match");
}

#[test]
fn an_error_shows_under_its_entry_and_an_unowned_one_in_general() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(broken(d.path()));
    assert_eq!(
        h.query_all_by_label_contains(FOLIAGE).count(),
        2,
        "one under each entry"
    );
    h.get_by_label_contains("Delete wins");
    assert!(
        h.query_by_label("General").is_none(),
        "nothing is unowned yet"
    );
    h.state_mut()
        .sets_doc
        .as_mut()
        .unwrap()
        .set_json_name(Some("a/b"));
    h.run();
    h.get_by_label("General");
    // The General box names the JSON name problem (the field's own "JSON name:" label aside).
    assert!(h.query_all_by_label_contains("JSON name").any(|n| n
        .accesskit_node()
        .label()
        .as_deref()
        != Some(json_editor::NAME_LABEL)));
}

#[test]
fn the_header_counts_errors_and_warnings() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(broken(d.path()));
    h.get_by_label("2 errors, 1 warning");
    h.state_mut()
        .set_json_value(ROCK, "subsurface_foliage", None);
    h.run();
    h.get_by_label("1 error, 1 warning");
}

#[test]
fn a_skin_set_has_no_entry_and_no_error_here() {
    let d = tempfile::tempdir().unwrap();
    let mut m = two_sets(d.path(), Subtype::SkinAlbedo);
    m.set_json_value(LEAF, "subsurface_foliage", Some(json!(true)));
    m.set_json_value(ROCK, "subsurface_foliage", Some(json!(true)));
    let h = harness(m);
    h.get_by_label("1 error, 0 warnings");
    assert_eq!(h.query_all_by_label_contains(FOLIAGE).count(), 1);
    assert_eq!(open_entries(&h), 1);
}

#[test]
fn next_error_and_prev_wrap_and_open_the_target() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(broken(d.path()));
    collapse_all(&mut h);
    h.get_by_label("Next error").click();
    h.run();
    assert_eq!(open_entries(&h), 1, "the first entry with an error opens");
    h.get_by_label("Next error").click();
    h.run();
    assert_eq!(open_entries(&h), 2, "the second opens");
    h.query_all_by_label("Collapse").next().unwrap().click(); // closes the first again
    h.run();
    assert_eq!(open_entries(&h), 1);
    h.get_by_label("Next error").click();
    h.run();
    assert_eq!(open_entries(&h), 2, "Next wraps to the first and opens it");
    h.query_all_by_label("Collapse").last().unwrap().click(); // closes the second
    h.run();
    h.get_by_label("Prev").click();
    h.run();
    assert_eq!(
        open_entries(&h),
        2,
        "Prev from the first wraps to the last and opens it"
    );
}

#[test]
fn f8_and_shift_f8_walk_the_errors() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(broken(d.path()));
    collapse_all(&mut h);
    h.key_press(Key::F8);
    h.run();
    assert_eq!(open_entries(&h), 1);
    h.key_press_modifiers(Modifiers::SHIFT, Key::F8);
    h.run();
    assert_eq!(open_entries(&h), 2, "Shift+F8 wrapped back to the last");
}

/// Trace #19: with three spots (General, rock, leaf) Shift+F8 from rock must go back to General, not on to leaf.
#[test]
fn shift_f8_goes_backwards_with_three_spots() {
    let d = tempfile::tempdir().unwrap();
    let mut m = broken(d.path());
    m.sets_doc.as_mut().unwrap().set_json_name(Some("a/b"));
    let mut h = harness(m);
    collapse_all(&mut h);
    h.key_press(Key::F8); // General
    h.run();
    h.key_press(Key::F8); // rock
    h.run();
    assert_eq!(open_entries(&h), 1);
    h.key_press_modifiers(Modifiers::SHIFT, Key::F8);
    h.run();
    assert_eq!(open_entries(&h), 1, "Shift+F8 went forward to the leaf");
}

#[test]
fn search_filters_by_name_and_by_path_and_says_how_many() {
    let d = tempfile::tempdir().unwrap();
    let m = broken(d.path());
    let mut h = harness(m);
    h.get_by_label("showing 2 of 2");
    search(&mut h, "LEAF");
    h.get_by_label("showing 1 of 2");
    assert_eq!(open_entries(&h), 1);
    h.get_by_label("2 errors, 1 warning"); // the counts ignore the filter
}

#[test]
fn search_finds_a_path_inside_the_entry() {
    let d = tempfile::tempdir().unwrap();
    let mut m = broken(d.path());
    m.set_json_value(ROCK, "match2", Some(json!("landscape/special_zzz")));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let mut h = harness(m);
    search(&mut h, "SPECIAL_zzz");
    h.get_by_label("showing 1 of 2");
}

/// H16: the search folds a path outside ASCII as `str::to_lowercase` does, in either case, while plain ASCII is
/// compared in place.
#[test]
fn search_folds_a_path_outside_ascii_in_either_case() {
    for query in ["\u{e9}p\u{e9}e", "\u{c9}P\u{c9}E_ZZZ"] {
        let d = tempfile::tempdir().unwrap();
        let mut m = broken(d.path());
        m.set_json_value(ROCK, "match2", Some(json!("landscape/\u{c9}P\u{c9}E_zzz")));
        assert!(m.wait_idle(Duration::from_secs(60)));
        let mut h = harness(m);
        search(&mut h, query);
        h.get_by_label("showing 1 of 2");
    }
}

#[test]
fn next_error_clears_a_filter_that_hides_the_error() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(broken(d.path()));
    search(&mut h, "zzz-no-such-entry");
    h.get_by_label("showing 0 of 2");
    h.get_by_label("2 errors, 1 warning");
    h.get_by_label("Next error").click();
    h.run();
    h.get_by_label("showing 2 of 2");
    assert_eq!(open_entries(&h), 2);
}

#[test]
fn the_json_text_is_built_once_per_revision() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(two_sets(d.path(), Subtype::PbrAlbedo));
    let before = json_editor::cache_builds();
    for _ in 0..10 {
        h.run();
    }
    assert_eq!(
        json_editor::cache_builds(),
        before,
        "no rebuild without a change"
    );
    h.state_mut()
        .set_json_value(ROCK, "subsurface_foliage", Some(json!(true)));
    for _ in 0..10 {
        h.run();
    }
    assert_eq!(
        json_editor::cache_builds(),
        before + 1,
        "one rebuild after an edit"
    );
}

/// Backlog T33: a folded entry builds no `Ctx` (it used to build one, with a linear id search, every frame).
#[test]
fn only_an_open_entry_builds_its_context() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(broken(d.path()));
    collapse_all(&mut h);
    h.run();
    let folded = sdc_gui::ui::pgp_fields::context_builds();
    h.step();
    assert_eq!(
        sdc_gui::ui::pgp_fields::context_builds(),
        folded,
        "two folded entries build 0 contexts"
    );
    h.query_all_by_label("Expand").next().unwrap().click();
    h.run();
    let open = sdc_gui::ui::pgp_fields::context_builds();
    h.step();
    assert_eq!(
        sdc_gui::ui::pgp_fields::context_builds(),
        open + 1,
        "one open entry builds exactly 1"
    );
}

#[test]
fn f8_is_in_the_actions_table() {
    let keys: Vec<_> = actions::actions()
        .iter()
        .filter(|a| a.area == actions::Area::JsonEditor)
        .flat_map(|a| a.keys.iter().map(|s| s.text()))
        .collect();
    assert_eq!(keys, ["F8", "Shift+F8"]);
}

#[test]
fn a_rescan_refreshes_the_editor_without_an_edit() {
    let d = tempfile::tempdir().unwrap();
    let mut m = two_sets(d.path(), Subtype::PbrAlbedo);
    m.set_json_value(ROCK, "rename", Some(json!("rock09")));
    let mut h = harness(m);
    h.run();
    let before = json_editor::cache_builds();
    h.state_mut()
        .set_tree_anim([("landscape/rock01".to_string(), true)].into());
    h.run();
    assert_eq!(
        json_editor::cache_builds(),
        before + 1,
        "new Tree_Anim values rebuild"
    );
    h.state_mut()
        .set_known(sdc_gui::model::known_paths::KnownPaths {
            textures: [("textures/dlc/landscape/rock01.dds".to_string(), 1u16)].into(),
            mesh_dirs: vec![],
            ..Default::default()
        });
    h.run();
    assert_eq!(
        json_editor::cache_builds(),
        before + 2,
        "new known paths rebuild"
    );
}

/// The JSON, delete sections included, is written in cs mode only: no button that does nothing elsewhere.
#[test]
fn another_target_offers_no_delete_section_button() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_target(engine::config::Target::Vanilla);
    assert!(m.wait_idle(Duration::from_secs(60)));
    let h = harness(m);
    h.get_by_label_contains("written in cs mode only");
    assert!(h.query_by_label("+ Add a delete section").is_none());
}

/// Backlog D29: **Show** waits a frame; a plan that changes the set's key, a rename or a removal meanwhile takes it to
/// that set, or says that it is gone. It never opens another set.
#[test]
fn show_follows_its_set_or_says_it_is_gone() {
    for change in ["key", "rename", "delete"] {
        let d = tempfile::tempdir().unwrap();
        let mut m = two_sets(d.path(), Subtype::PbrAlbedo);
        m.open_json_editor();
        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(egui::vec2(1400.0, 900.0))
            .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
        h.run();
        // Entries are listed by name: the leaf, then the rock.
        h.query_all_by_label("Show").nth(1).unwrap().focus();
        h.run();
        press_in_one_frame(&mut h, Key::Enter);
        let m = h.state_mut();
        let id = match change {
            "key" => {
                choose_export(m, d.path().join("elsewhere"));
                ROCK
            }
            "rename" => {
                m.rename_set(ROCK, "landscape/granite").unwrap();
                "landscape/granite"
            }
            _ => {
                assert!(m.delete_set(ROCK));
                ""
            }
        };
        h.run_steps(8);
        assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
        h.run_steps(4);
        let now = h.state().resolved_selection();
        let shown = now.view().map(|v| v.id.clone());
        if id.is_empty() {
            assert_eq!(shown, None, "{change}");
            let said = |e: &sdc_gui::model::messages::Entry| e.text == "landscape/rock01 is gone";
            assert!(h.state().messages.entries().any(said), "{change}");
        } else {
            assert_eq!(shown.as_deref(), Some(id), "{change}");
        }
    }
}

/// Q197: the mesh-folder picker finds a folder by a search with a slash, and stores the pick with `\`.
#[test]
fn the_mesh_folder_picker_searches_with_a_slash() {
    let d = tempfile::tempdir().unwrap();
    let mut m = two_sets(d.path(), Subtype::PbrAlbedo);
    m.set_json_value(ROCK, "nif_filter", Some(json!("x")));
    m.set_known(sdc_gui::model::known_paths::KnownPaths {
        mesh_dirs: vec!["armor/iron".into(), "clutter".into()],
        ..Default::default()
    });
    let mut h = harness(m);
    let row = h.get_by_label("mesh path contains").rect().center().y;
    let x = h.get_by_label("mesh path contains").rect().right();
    h.query_all_by_label("▾")
        .filter(|n| (n.rect().center().y - row).abs() < 8.0 && n.rect().left() > x)
        .min_by(|a, b| a.rect().left().total_cmp(&b.rect().left()))
        .expect("the folder picker")
        .click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Filter paths")
        .focus();
    h.run();
    h.event(egui::Event::Text("armor/iron".into()));
    h.run();
    assert!(
        h.query_by_label("clutter").is_none(),
        "the search took the text"
    );
    h.get_by_label("armor/iron").click();
    h.run();
    let stored = &h.state().sets_doc.as_ref().unwrap().entries();
    let e = stored.iter().find(|e| e.id == ROCK).unwrap();
    assert_eq!(e.settings["nif_filter"], json!("armor\\iron"));
}

/// Q116: a hand-written key that only starts with `match` is shown, as any unknown key is.
#[test]
fn a_key_that_only_starts_with_match_has_a_row() {
    let d = tempfile::tempdir().unwrap();
    let mut m = two_sets(d.path(), Subtype::PbrAlbedo);
    m.set_json_value(ROCK, "matching_x", Some(json!(1)));
    // Only `glint_on` and `fuzz_on` are switches of their own.
    m.set_json_value(ROCK, "matching_on", Some(json!(true)));
    let h = harness(m);
    h.get_by_label("matching_x: 1");
    h.get_by_label("matching_on: true");
}

/// The two sets with `lines` written by hand into the rock's table.
fn rock_with(dir: &std::path::Path, lines: &str) -> AppModel {
    let mut m = two_sets(dir, Subtype::PbrAlbedo);
    m.set_json_value(ROCK, "specular_level", Some(json!(0.5)));
    m.save().unwrap();
    let path = m.root.as_ref().unwrap().join("sdc-project.toml");
    drop(m);
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches("specular_level = 0.5").count(), 1, "{text}");
    let text = text.replace(
        "specular_level = 0.5",
        &format!("specular_level = 0.5\n{lines}"),
    );
    std::fs::write(&path, text).unwrap();
    two_sets(dir, Subtype::PbrAlbedo)
}

/// Presses the `×` of the pill `label`.
fn remove_pill(h: &mut Harness<'static, AppModel>, label: &str) {
    let row = h.get_by_label(label).rect();
    h.query_all_by_label("×")
        .filter(|n| (n.rect().center().y - row.center().y).abs() < 8.0)
        .filter(|n| n.rect().left() >= row.right())
        .min_by(|a, b| a.rect().left().total_cmp(&b.rect().left()))
        .expect("the pill's remove button")
        .click();
    h.run();
}

/// The text of the project before and after Remove on the pill `label`, both as saved.
fn removed_from(lines: &str, label: &str) -> (String, String, AppModelState) {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(rock_with(d.path(), lines));
    let path = h.state().root.as_ref().unwrap().join("sdc-project.toml");
    let before = std::fs::read_to_string(&path).unwrap();
    let undo = h.state().history.undo.len();
    remove_pill(&mut h, label);
    h.state_mut().save().unwrap();
    let after = std::fs::read_to_string(&path).unwrap();
    let said = |e: &sdc_gui::model::messages::Entry| {
        e.text.contains("stands more than once in sdc-project.toml")
    };
    let state = AppModelState {
        steps: h.state().history.undo.len() - undo,
        refused: h.state().messages.entries().any(said),
    };
    (before, after, state)
}

struct AppModelState {
    steps: usize,
    refused: bool,
}

/// Q116: Remove takes the one value the row shows, and its own line alone goes from the file.
#[test]
fn removing_an_unknown_key_takes_only_that_row() {
    for (lines, label, gone, left) in [
        ("plain_extra = 3", "plain_extra: 3", "plain_extra = 3", ""),
        (
            "matching = { x = { keep = 9 } }\n\"matching.x\" = 1",
            "matching.x: 1",
            "\"matching.x\" = 1",
            "",
        ),
        (
            "matching = { x = { keep = 9 } }",
            "matching.x.keep: 9",
            "matching = { x = { keep = 9 } }",
            "",
        ),
        (
            "\"a.b\" = { c = 1, d = 2 }",
            "a.b.c: 1",
            "\"a.b\" = { c = 1, d = 2 }",
            "\"a.b\" = { d = 2 }",
        ),
        (
            "skin = { extra_on = { keep = 9 } }\n\"skin.extra_on\" = 1",
            "skin.extra_on: 1",
            "\"skin.extra_on\" = 1",
            "",
        ),
    ] {
        let (before, after, state) = removed_from(lines, label);
        let gone = format!("{gone}\n");
        let left = if left.is_empty() {
            String::new()
        } else {
            format!("{left}\n")
        };
        assert_eq!(after, before.replacen(&gone, &left, 1), "{lines}");
        assert_eq!((state.steps, state.refused), (1, false), "{lines}");
    }
}

/// Q116: a name that stands twice, or in a block beside another, is left for the user.
#[test]
fn an_unknown_name_that_stands_twice_is_refused() {
    for (lines, label) in [
        (
            "\"matching.x_on\" = 1\nmatching = { x_on = 2 }",
            "matching.x_on: 2",
        ),
        (
            "matching = { x_on = 2 }\n\"matching.x_on\" = 1",
            "matching.x_on: 1",
        ),
        (
            "\"cm.glossiness\" = 1\ncm = { glossiness = 80 }",
            "cm.glossiness: 1",
        ),
    ] {
        let (before, after, state) = removed_from(lines, label);
        assert_eq!(after, before, "{lines}");
        assert_eq!((state.steps, state.refused), (0, true), "{lines}");
    }
}

/// Q116: the comments of what goes, and of a table that goes with it, stay in the file.
#[test]
fn removing_an_unknown_key_keeps_its_comments() {
    for (lines, label, key) in [
        (
            "# above\n\"matching.extra_on\" = 1 # beside",
            "matching.extra_on: 1",
            "matching.extra_on",
        ),
        (
            "# above\nmatching.extra_on = 1 # beside",
            "matching.extra_on: 1",
            "extra_on",
        ),
        (
            "# above\nmatching = { extra_on = 1 } # beside",
            "matching.extra_on: 1",
            "extra_on",
        ),
    ] {
        let (_, after, state) = removed_from(lines, label);
        assert_eq!(state.steps, 1, "{lines}");
        assert!(!after.contains(key), "{after}");
        assert!(
            after.contains("# above") && after.contains("# beside"),
            "{after}"
        );
    }
}
