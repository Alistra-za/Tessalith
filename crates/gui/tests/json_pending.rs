//! Trace #18, #20, #21: the JSON editor's pending match pills (added from "+ key", no value yet).
use crate::support;
use eframe::egui::{self, accesskit::Role};
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::AppModel;
use sdc_gui::ui::State;
use support::*;

type H = Harness<'static, (AppModel, State)>;

fn editor(m: AppModel) -> H {
    editor_at(m, egui::vec2(1600.0, 1200.0))
}

fn editor_at(m: AppModel, size: egui::Vec2) -> H {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(size)
        .build_ui_state(
            |ui, (m, s): &mut (AppModel, State)| sdc_gui::ui::draw_with(ui, m, s),
            (m, State::default()),
        );
    let mut h = h;
    h.run();
    h
}

fn pill_rect(h: &H, field: egui::Rect) -> egui::Rect {
    shapes(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Rect(r) if r.rect.contains_rect(field) && r.rect != field => Some(r.rect),
            _ => None,
        })
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .expect("a frame around the path field")
}

fn settled<T: PartialEq + std::fmt::Debug>(h: &mut H, measure: impl Fn(&H) -> T) -> T {
    h.run_steps(4);
    let rects = measure(h);
    for _ in 0..3 {
        h.step();
        assert_eq!(measure(h), rects);
    }
    rects
}

#[test]
fn a_second_match_pill_moves_whole_to_the_next_row() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_json_value(
        "landscape/rock01",
        "match2",
        Some(serde_json::json!("a\\b")),
    );
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.open_json_editor();
    let mut h = editor_at(m, egui::vec2(1480.0, 900.0));
    let (a, b, path) = settled(&mut h, |h| {
        let mut paths = h.query_all_by_label("Match path");
        let first = paths.next().unwrap().rect();
        let second = paths.next().unwrap().rect();
        (pill_rect(h, first), pill_rect(h, second), second)
    });
    assert!(
        b.top() >= a.bottom() && (a.left() - b.left()).abs() < 1.0,
        "{a:?} {b:?}"
    );
    assert!(
        b.height() <= a.height() + 1.0 && path.width() >= 259.0,
        "{a:?} {b:?} {path:?}"
    );
}

#[test]
fn a_mesh_path_pill_wraps_inside_the_minimum_window() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_json_value(
        "landscape/rock01",
        "nif_filter",
        Some(serde_json::json!("armor")),
    );
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.open_json_editor();
    // With both columns hidden the filter fits on a line of its own, but not after the match.
    m.settings.textures_hidden = true;
    m.settings.sets_hidden = true;
    let mut h = editor_at(m, egui::vec2(960.0, 600.0));
    let rects = |h: &H| {
        let label = h.get_by_label("mesh path contains").rect();
        let path = h
            .get_by_role_and_label(Role::TextInput, "Mesh path contains")
            .rect();
        (pill_rect(h, path), label, path)
    };
    let (wide, label, path) = settled(&mut h, rects);
    let first = pill_rect(&h, h.get_by_label("Match path").rect());
    assert!(
        wide.top() >= first.bottom()
            && label.right() < path.left()
            && path.y_range().contains(label.center().y),
        "{first:?} {wide:?} {label:?} {path:?}"
    );

    h.state_mut().0.settings.textures_hidden = false;
    h.state_mut().0.settings.sets_hidden = false;
    let (pill, label, path) = settled(&mut h, rects);
    assert!(
        pill.right() <= 960.0 && pill.contains_rect(label) && path.top() >= label.bottom(),
        "{pill:?} {label:?} {path:?}"
    );
}

/// The values of every match-mode drop-down on screen, in order.
fn modes(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::ComboBox)
        .filter_map(|n| n.accesskit_node().value())
        .filter(|v| v.starts_with("Match: exact, slot") || v == "path contains")
        .collect()
}

/// Click the `n`-th "+ key" menu (sets first, then delete sections), then the item.
fn add_key(h: &mut H, n: usize, via_match: bool, item: &str) {
    h.query_all_by_label("+ key").nth(n).unwrap().click();
    h.run();
    if via_match {
        h.query_all_by_label_contains("Match")
            .last()
            .unwrap()
            .click();
        h.run();
    }
    h.query_all_by_label(item).last().unwrap().click();
    h.run();
    h.run();
}

fn pick_mode(h: &mut H, from: &str, to: &str) {
    h.query_all_by_role(Role::ComboBox)
        .find(|n| n.accesskit_node().value().as_deref() == Some(from))
        .expect("the drop-down")
        .click();
    h.run();
    h.query_all_by_label(to).last().unwrap().click();
    h.run();
    h.run();
}

fn rock_has_match2(m: &AppModel) -> bool {
    m.sets_doc
        .as_ref()
        .unwrap()
        .entries()
        .iter()
        .any(|e| e.settings.contains_key("match2"))
}

#[test]
fn exact_slot_without_a_path_shows_a_pill_and_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.open_json_editor();
    let mut h = editor(m);
    let before = modes(&h).len();
    add_key(&mut h, 0, true, "Match: exact, slot 2 (Normal)");
    assert_eq!(modes(&h).len(), before + 1, "no pill for the new slot");
    assert!(!rock_has_match2(&h.state().0), "an empty match2 was stored");
}

#[test]
fn a_mode_change_moves_a_pending_pill() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.add_section("aaa_one");
    m.open_json_editor();
    let mut h = editor(m);
    // Section 0 is the second "+ key" (the set's is first).
    add_key(&mut h, 1, false, "path contains");
    assert!(modes(&h).iter().any(|v| v == "path contains"));
    pick_mode(&mut h, "path contains", "Match: exact, slot 2 (normal)");
    let now = modes(&h);
    assert!(!now.iter().any(|v| v == "path contains"), "{now:?}");
    assert!(
        now.iter()
            .any(|v| v.starts_with("Match: exact, slot 2 (normal)")),
        "the pill snapped back: {now:?}"
    );
}

#[test]
fn remove_clears_a_sections_pending_pill_and_shifts_the_next() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.add_section("aaa_one");
    m.add_section("bbb_two");
    m.open_json_editor();
    let mut h = editor(m);
    add_key(&mut h, 1, false, "path contains"); // pending on section 0
    assert!(modes(&h).iter().any(|v| v == "path contains"));
    h.query_all_by_label("Remove").next().unwrap().click(); // removes section 0
    h.run();
    h.run();
    assert!(
        !modes(&h).iter().any(|v| v == "path contains"),
        "a phantom pill on the section that shifted up"
    );
    // The other way round: pending on section 1 follows it when section 0 goes.
    let d2 = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d2.path());
    m.add_section("aaa_one");
    m.add_section("bbb_two");
    m.open_json_editor();
    let mut h = editor(m);
    add_key(&mut h, 2, false, "path contains"); // pending on section 1
    h.query_all_by_label("Remove").next().unwrap().click();
    h.run();
    h.run();
    assert!(
        modes(&h).iter().any(|v| v == "path contains"),
        "the pending pill was lost with its section's index"
    );
}

#[test]
fn a_pending_pill_switched_to_slot_1_stays_visible() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    // Slot 1 turned off (`match1 = ""`) with another match kept, so the set still has an entry and the
    // drop-down offers slot 1.
    m.set_json_value("landscape/rock01", "match1", Some(serde_json::json!("")));
    m.set_json_value(
        "landscape/rock01",
        "match3",
        Some(serde_json::json!("a\\b")),
    );
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.open_json_editor();
    let mut h = editor(m);
    add_key(&mut h, 0, true, "Match: exact, slot 2 (Normal)");
    pick_mode(
        &mut h,
        "Match: exact, slot 2 (Normal)",
        "Match: exact, slot 1 (Diffuse)",
    );
    let now = modes(&h);
    assert!(
        now.iter().any(|v| v.starts_with("Match: exact, slot 1")),
        "the pill vanished: {now:?}"
    );
}

/// Review C15 (Note FB13): plain words on the JSON editor's match and lock controls.
#[test]
fn plain_labels_name_the_match_the_derived_path_and_the_lock() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.open_json_editor();
    let mut h = editor(m);
    assert!(
        modes(&h)
            .iter()
            .any(|v| v == "Match: exact, slot 1 (Diffuse)"),
        "{:?}",
        modes(&h)
    );
    assert!(
        h.query_all_by_label("derived from the set").count() >= 1,
        "the set's own diffuse path says where it comes from"
    );
    assert_eq!(h.query_all_by_label("derived").count(), 0);
    // Each plain label keeps its old term on hover (Review C15).
    let pos = h
        .query_all_by_role(Role::ComboBox)
        .find(|n| n.accesskit_node().value().as_deref() == Some("Match: exact, slot 1 (Diffuse)"))
        .unwrap()
        .rect()
        .center();
    h.hover_at(pos);
    h.run_steps(30);
    assert!(
        h.query_by_label_contains("Exact: a mesh's texture")
            .is_some(),
        "the match drop-down says Exact on hover"
    );
    let pos = h
        .query_all_by_label("derived from the set")
        .next()
        .unwrap()
        .rect()
        .center();
    h.hover_at(pos);
    h.run_steps(30);
    assert!(
        h.query_by_label_contains("Derived: the diffuse's own path")
            .is_some(),
        "the old word on hover"
    );
    // A lock key reads as what it does; the schema label and raw key are on hover.
    let lock = "Keep the original texture (PGPatcher won't replace it): diffuse";
    add_key(&mut h, 0, false, lock);
    assert_eq!(h.query_all_by_label("Lock diffuse").count(), 0);
    let pos = h
        .query_all_by_label_contains("Keep the original texture (PGPatcher won't replace it)")
        .next()
        .expect("the lock pill")
        .rect()
        .center();
    h.hover_at(pos);
    h.run_steps(30);
    assert!(
        h.query_by_label("Lock diffuse (lock_diffuse)").is_some(),
        "the old term (Lock) is on hover"
    );
}

/// The write decision drops the blocker list with no other key moving, so the editor's cache must follow that drop. The
/// target mod's read is waited for first: landing later, it would rebuild the editor on its own.
#[test]
fn the_editor_follows_a_blocker_list_that_is_read_again() {
    use std::time::Duration;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_chosen_decided(d.path());
    m.set_export_without_review(true);
    let (out, target) = (d.path().join("out"), d.path().join("target mod"));
    let inside = target.join("textures out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::create_dir_all(&inside).unwrap();
    let link = d.path().join("export link");
    crate::export_shell::dir_link(&link, &out);
    choose_export(&mut m, link.clone());
    m.set_target_mod(Some(target)).unwrap();
    let end = std::time::Instant::now() + Duration::from_secs(30);
    while m.target().is_none() {
        assert!(m.wait_idle(Duration::from_secs(60)));
        assert!(std::time::Instant::now() < end, "the target mod's read");
        std::thread::yield_now();
    }
    assert!(m.wait_idle(Duration::from_secs(60)));
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(
            |ui, m: &mut AppModel| sdc_gui::ui::json_editor::view(ui, m),
            m,
        );
    h.run();
    h.get_by_label_contains("0 errors, 0 warnings");
    std::fs::remove_dir(&link).unwrap();
    crate::export_shell::dir_link(&link, &inside);
    h.state_mut().header_export_clicked();
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    h.run();
    h.get_by_label_contains("1 error, 0 warnings");
}
