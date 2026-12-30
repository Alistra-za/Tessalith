//! The bottom panel (layout v2 A1, A9): Files and Messages tabs, its placement under the columns.
use crate::support;
use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::bottom::BottomTab;
use sdc_gui::model::AppModel;
use sdc_gui::ui::columns::{SETS_MIN, TEXTURES_MIN};
use sdc_gui::ui::set_preview::CENTRE_MIN;
use std::time::Duration;
use support::*;

fn harness_at(model: AppModel, size: egui::Vec2) -> Harness<'static, AppModel> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(size)
        .build_ui_state(
            |ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model),
            model,
        );
    h
}

fn harness(model: AppModel) -> Harness<'static, AppModel> {
    harness_at(model, egui::vec2(1400.0, 900.0))
}

fn outer(h: &Harness<'static, AppModel>, id: &str) -> egui::Rect {
    support::panel(&h.ctx, id)
}

#[test]
fn the_panel_starts_collapsed_with_its_tabs_and_toggling_messages_opens_and_closes_it() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(opened(d.path()));
    h.run();
    h.get_by_label("Files");
    // R14: only the panel's Messages tab (the header's button is gone).
    assert_eq!(h.query_all_by_label("Messages").count(), 1);
    assert!(!h.state().bottom.open);
    h.state_mut().toggle_tab(BottomTab::Messages);
    h.run();
    assert!(h.state().messages.is_open());
    h.get_by_label_contains("messages"); // "0 messages"
    h.state_mut().toggle_tab(BottomTab::Messages);
    h.run();
    assert!(!h.state().bottom.open && !h.state().messages.is_open());
}

/// Task 3.1 review: the Ctrl+M hint the header's Messages button carried is on the tab's hover.
#[test]
fn the_messages_tab_hover_names_its_shortcut() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(opened(d.path()));
    h.ctx.global_style_mut(|s| {
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    h.run();
    let want = "Notes and results of this session (Ctrl+M)";
    assert!(h.query_by_label(want).is_none());
    h.get_by_label("Messages").hover();
    h.run();
    h.run();
    h.get_by_label(want);
}

#[test]
fn an_export_opens_the_files_tab() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    decide_all(&mut m);
    m.export_clicked();
    assert!(m.wait_idle(Duration::from_secs(120)));
    assert!(m.bottom.open && m.bottom.tab == BottomTab::Files);
}

#[test]
fn the_panel_spans_the_window_under_the_columns() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(opened(d.path()));
    h.state_mut().show_tab(BottomTab::Files);
    h.run_steps(6);
    // The harness insets the root ui by 8 px; the header spans that width, so the panel must match it.
    let (p, t, top) = (
        outer(&h, "bottom"),
        outer(&h, "textures"),
        outer(&h, "header"),
    );
    assert!(
        (p.left() - top.left()).abs() <= 1.0 && (p.right() - top.right()).abs() <= 1.0,
        "panel {p:?} vs header {top:?}"
    );
    assert!(p.width() > 1300.0, "{p:?}");
    assert!(
        t.bottom() <= p.top() + 0.5,
        "textures {t:?} reaches into {p:?}"
    );
}

#[test]
fn at_1280x800_with_the_panel_open_the_columns_keep_their_minimums() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness_at(opened(d.path()), egui::vec2(1280.0, 800.0));
    h.state_mut().show_tab(BottomTab::Files);
    h.run_steps(6);
    let (t, s) = (outer(&h, "textures"), outer(&h, "sets"));
    assert!(t.width() >= TEXTURES_MIN - 0.5, "textures {}", t.width());
    assert!(s.width() >= SETS_MIN - 0.5, "sets {}", s.width());
    assert!(
        1280.0 - s.right() >= CENTRE_MIN - 0.5,
        "centre {}",
        1280.0 - s.right()
    );
}

// ---- Note RB: one height for every tab ----

const TABS: [BottomTab; 4] = [
    BottomTab::Problems,
    BottomTab::Review,
    BottomTab::Messages,
    BottomTab::Files,
];

/// An opened folder with Review open, no message and nothing exported, so Messages and Files hold less than the panel.
/// `first` is the tab of the first frame, the one that creates the panel.
fn one_height_harness(
    dir: &std::path::Path,
    size: egui::Vec2,
    first: BottomTab,
) -> Harness<'static, AppModel> {
    let mut m = opened(dir);
    m.open_review();
    m.show_tab(first);
    m.messages.clear();
    harness_at(m, size)
}

/// The top of the open panel's ▼, which sits at the same distance from the panel's top edge on every tab.
fn edge_on(h: &mut Harness<'static, AppModel>, tab: BottomTab) -> f32 {
    h.state_mut().show_tab(tab);
    h.run_steps(4);
    h.get_by_label("▼").rect().top()
}

#[track_caller]
fn assert_one_edge(h: &mut Harness<'static, AppModel>, tabs: &[BottomTab], want: f32, when: &str) {
    let got: Vec<_> = tabs.iter().map(|&t| (t, edge_on(h, t))).collect();
    assert!(
        got.iter().all(|(_, e)| (e - want).abs() <= 1.0),
        "{when}: want {want}, got {got:?}"
    );
}

/// Drags the top edge of the panel, open on `tab`, by `dy` (down is positive).
fn drag_edge(h: &mut Harness<'static, AppModel>, tab: BottomTab, dy: f32) {
    edge_on(h, BottomTab::Files);
    let lead = h.get_by_label("▼").rect().top() - outer(h, "bottom").top();
    let from = egui::pos2(600.0, edge_on(h, tab) - lead);
    let to = from + egui::vec2(0.0, dy);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(2);
    h.event(button(from, true));
    h.run_steps(2);
    h.event(egui::Event::PointerMoved(to));
    h.run_steps(2);
    h.event(button(to, false));
    h.run_steps(4);
}

/// Note RB: before any drag every tab opens at a third of the window's height, at least 240 px, whichever tab is first.
#[test]
fn every_tab_opens_the_panel_at_one_default_height() {
    let d = tempfile::tempdir().unwrap();
    for (height, want) in [(900.0, 300.0), (600.0, 240.0)] {
        for first in TABS {
            let mut h = one_height_harness(d.path(), egui::vec2(1280.0, height), first);
            let edge = edge_on(&mut h, first);
            assert_one_edge(&mut h, &TABS, edge, &format!("{first:?} first at {height}"));
            let got = outer(&h, "bottom").height();
            assert!((got - want).abs() <= 1.0, "{first:?} at {height}: {got}");
        }
    }
}

/// Note RB: a drag on one tab, either way, holds on every tab, after Review closes and after the panel was collapsed.
#[test]
fn a_drag_on_one_tab_holds_on_every_tab() {
    let d = tempfile::tempdir().unwrap();
    for tab in [BottomTab::Review, BottomTab::Files] {
        for dy in [-120.0, 80.0] {
            let mut h = one_height_harness(d.path(), egui::vec2(1280.0, 900.0), tab);
            let before = edge_on(&mut h, tab);
            drag_edge(&mut h, tab, dy);
            let edge = h.get_by_label("▼").rect().top();
            assert!((edge - before - dy).abs() <= 2.0, "{before} -> {edge}");
            assert_one_edge(&mut h, &TABS, edge, &format!("{tab:?} dragged by {dy}"));
            h.state_mut().close_review();
            let left = [BottomTab::Problems, BottomTab::Messages, BottomTab::Files];
            assert_one_edge(&mut h, &left, edge, "after closing Review");
            h.state_mut().collapse_bottom();
            h.run_steps(4);
            assert!(h.query_by_label("▼").is_none(), "collapsed");
            assert_one_edge(&mut h, &left, edge, "opened again");
        }
    }
}

/// What gui.toml would get for the panel's height if it were written now.
fn height_to_save(h: &Harness<'static, AppModel>) -> Option<f32> {
    let m = h.state();
    sdc_gui::layout::capture(
        &h.ctx,
        &Default::default(),
        &m.filter,
        &m.prefs,
        &m.sets_filter,
        &m.view,
        (&Default::default(), &Default::default()),
    )
    .bottom_height
}

/// Note RB4: an edge held in mid-drag is not the user's height yet, so a save in that moment keeps the one before; the
/// release takes the new one. Catches a height taken from each frame of the drag.
#[test]
fn an_edge_held_in_mid_drag_saves_no_height() {
    let d = tempfile::tempdir().unwrap();
    for before in [None, Some(320.0)] {
        let mut h = one_height_harness(d.path(), egui::vec2(1280.0, 900.0), BottomTab::Files);
        if let Some(b) = before {
            sdc_gui::ui::bottom::restore_height(&h.ctx, b);
        }
        h.run_steps(4);
        let panel = outer(&h, "bottom");
        let from = egui::pos2(600.0, panel.top());
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        h.event(egui::Event::PointerMoved(from));
        h.run_steps(2);
        h.event(button(from, true));
        h.run_steps(2);
        let edge = h.get_by_label("▼").rect().top();
        for dy in [-60.0, -120.0] {
            let to = from + egui::vec2(0.0, dy);
            h.event(egui::Event::PointerMoved(to));
            h.run_steps(3);
            let moved = h.get_by_label("▼").rect().top() - edge;
            assert!((moved - dy).abs() <= 2.0, "premise: it follows: {moved}");
            assert_eq!(height_to_save(&h), before, "held at {dy}");
        }
        h.event(button(from + egui::vec2(0.0, -120.0), false));
        h.run_steps(4);
        let got = height_to_save(&h).expect("the release takes it");
        assert!((got - panel.height() - 120.0).abs() <= 2.0, "{got}");
        assert!((outer(&h, "bottom").height() - got).abs() <= 1.0);
    }
}

/// A screen reader's resize has no drag to end: it is the user's height at once.
#[test]
fn an_accesskit_resize_is_the_users_height() {
    use egui::accesskit::{Action, ActionRequest, TreeId};
    let d = tempfile::tempdir().unwrap();
    let mut h = one_height_harness(d.path(), egui::vec2(1280.0, 900.0), BottomTab::Files);
    h.run_steps(4);
    let before = outer(&h, "bottom").height();
    let panel = sdc_gui::ui::panel_ids::panel_id(&h.ctx, "bottom").unwrap();
    h.event(egui::Event::AccessKitActionRequest(ActionRequest {
        action: Action::Increment,
        target_tree: TreeId::ROOT,
        target_node: sdc_gui::ui::panel_ids::resize_id(panel).accesskit_id(),
        data: None,
    }));
    h.run_steps(4);
    let got = height_to_save(&h).expect("kept");
    assert!(got > before + 5.0, "{before} -> {got}");
    assert!((outer(&h, "bottom").height() - got).abs() <= 1.0);
}

/// A still frame writes no height into egui's memory, at the user's height and under a cap; a height that changes is
/// written. Catches the height handed over again in every frame.
#[test]
fn a_still_frame_writes_no_panel_height() {
    let writes = || sdc_gui::ui::paint_counts::Work::PanelSize.count();
    let d = tempfile::tempdir().unwrap();
    let mut h = one_height_harness(d.path(), egui::vec2(1280.0, 900.0), BottomTab::Files);
    sdc_gui::ui::bottom::restore_height(&h.ctx, 500.3);
    for window in [900.0, 600.0] {
        h.set_size(egui::vec2(1280.0, window));
        h.run_steps(4);
        let before = writes();
        h.run_steps(5);
        assert_eq!(writes() - before, 0, "a window {window} tall");
    }
    let before = writes();
    h.set_size(egui::vec2(1280.0, 900.0));
    h.run_steps(4);
    assert_eq!(writes() - before, 1, "the cap lifted");
    assert!((outer(&h, "bottom").height() - 500.3).abs() <= 0.1);
}

/// Notes RB4, RB7: the height the user chose outlives windows too low for it, a save and a restart in one of them.
#[test]
fn the_users_height_survives_a_low_window_and_a_restart() {
    let d = tempfile::tempdir().unwrap();
    let size = |height| egui::vec2(1280.0, height);
    let height = |h: &Harness<'static, AppModel>| outer(h, "bottom").height();
    let mut h = one_height_harness(d.path(), size(864.0), BottomTab::Review);
    sdc_gui::ui::bottom::restore_height(&h.ctx, 500.0);
    h.run_steps(4);
    assert_eq!(height(&h), 500.0, "premise");
    let low = |h: &mut Harness<'static, AppModel>| {
        for window in [600.0, 200.0, 600.0] {
            h.set_size(size(window));
            h.run_steps(4);
            assert!(height(h) < 500.0, "premise: {window} px is too low");
        }
    };
    let saved = |h: &Harness<'static, AppModel>| {
        let m = h.state();
        let layout = sdc_gui::layout::capture(
            &h.ctx,
            &Default::default(),
            &m.filter,
            &m.prefs,
            &m.sets_filter,
            &m.view,
            (&Default::default(), &Default::default()),
        );
        let file = d.path().join("gui.toml");
        let settings = sdc_gui::settings::GuiSettings {
            layout,
            ..Default::default()
        };
        settings.save(&file).unwrap();
        sdc_gui::settings::GuiSettings::load(&file).0.layout
    };
    low(&mut h);
    let layout = saved(&h);
    assert_eq!(layout.bottom_height, Some(500.0), "gui.toml");
    let mut h = one_height_harness(d.path(), size(600.0), BottomTab::Review);
    sdc_gui::layout::restore_ctx(&h.ctx, &layout, true);
    low(&mut h);
    assert_eq!(saved(&h).bottom_height, Some(500.0), "saved again");
    h.set_size(size(864.0));
    h.run_steps(4);
    assert_eq!(height(&h), 500.0, "back in a tall window");
}

/// Note RB: the lowest height a drag reaches is 160 px on every tab, and Review's footer still fits in it.
#[test]
fn the_lowest_height_is_the_same_on_every_tab() {
    let d = tempfile::tempdir().unwrap();
    let mut h = one_height_harness(d.path(), egui::vec2(1280.0, 800.0), BottomTab::Problems);
    // The footer's one optional line, so it is at its tallest.
    h.state_mut().reencode_all = true;
    drag_edge(&mut h, BottomTab::Problems, 400.0);
    let edge = h.get_by_label("▼").rect().top();
    assert_one_edge(&mut h, &TABS, edge, "dragged to the bottom");
    let height = outer(&h, "bottom").height();
    assert!((height - 160.0).abs() <= 1.0, "{height}");
    edge_on(&mut h, BottomTab::Review);
    let text = h.state().review_button_text();
    let export = h
        .get_by_role_and_label(egui::accesskit::Role::Button, &text)
        .rect();
    let (panel, footer) = (outer(&h, "bottom"), outer(&h, "review-footer"));
    assert!(panel.contains_rect(export), "{export:?} in {panel:?}");
    assert!(
        footer.top() > edge,
        "the footer {footer:?} is over the tabs"
    );
}

/// Note RB2: at the lowest height the Files tab scrolls to every control, the not-written list's buttons included.
/// Catches a body that is cut at the panel's edge.
#[test]
fn files_reaches_its_buttons_at_the_lowest_height() {
    use egui::accesskit::Role;
    use sdc_gui::model::export::NotWrittenRow;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.export.not_written = (0..12)
        .map(|i| NotWrittenRow::nif(d.path().join(format!("m{i}.nif")), Some("1f".into())))
        .collect();
    m.export.not_written[0].selected = true;
    m.show_tab(BottomTab::Files);
    let mut h = harness_at(m, egui::vec2(1280.0, 800.0));
    sdc_gui::ui::bottom::restore_height(&h.ctx, 160.0);
    h.run_steps(6);
    let panel = outer(&h, "bottom");
    assert!((panel.height() - 160.0).abs() <= 1.0, "{panel:?}");
    let room = (h.get_by_label("▼").rect().bottom(), panel.bottom());
    for name in [
        "Overwrite 1 selected file",
        "Save report…",
        "Failed only",
        "Keep these 12 files",
    ] {
        // Back to the top: each control is reached from there.
        h.state_mut().show_tab(BottomTab::Messages);
        h.run_steps(2);
        h.state_mut().show_tab(BottomTab::Files);
        h.run_steps(2);
        for _ in 0..40 {
            h.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, 40.0),
                source: egui::MouseWheelSource::Wheel,
                phase: egui::TouchPhase::Move,
                modifiers: Default::default(),
            });
            h.run_steps(2);
        }
        support::wheel_to(&mut h, panel.center(), room, name, |h| {
            h.query_all_by_label(name).next().map(|n| n.rect())
        });
    }
    h.get_by_role_and_label(Role::Button, "Keep these 12 files")
        .click();
    h.run_steps(4);
    assert!(h.state().export.not_written.is_empty(), "Keep was pressed");
}

/// Note RB2: at the lowest height nothing of Review's sections is drawn over its footer, side by side or stacked, and
/// the sections and the lists of what will be written can be scrolled to. Catches egui's 64 px least scroll area.
#[test]
fn review_draws_nothing_over_its_footer_at_the_lowest_height() {
    use egui::accesskit::Role;
    let d = tempfile::tempdir().unwrap();
    support::write_undecided_pngs(d.path(), 12);
    for width in [1280.0, 1100.0] {
        let mut h = one_height_harness(d.path(), egui::vec2(width, 800.0), BottomTab::Review);
        h.state_mut().reencode_all = true;
        for height in [160.0, 200.0, 240.0] {
            sdc_gui::ui::bottom::restore_height(&h.ctx, height);
            h.run_steps(6);
            let at = format!("{width} wide, {height} tall");
            let (panel, footer) = (outer(&h, "bottom"), outer(&h, "review-footer"));
            assert!((panel.height() - height).abs() <= 1.0, "{at}: {panel:?}");
            let top = h.get_by_label("▼").rect().bottom();
            assert!(footer.top() >= top, "{at}: {footer:?} over the tabs");
            let export = h.state().review_button_text();
            for name in ["Close", export.as_str()] {
                let r = h.get_by_role_and_label(Role::Button, name).rect();
                assert!(footer.contains_rect(r), "{at}: {name} {r:?}");
            }
            for bar in h.query_all_by_role(Role::ScrollBar).map(|n| n.rect()) {
                let above = bar.top() < footer.top() && bar.top() > panel.top();
                assert!(
                    !above || bar.bottom() <= footer.top() + 1.0,
                    "{at}: a section's bar {bar:?} over {footer:?}"
                );
            }
        }
        sdc_gui::ui::bottom::restore_height(&h.ctx, 160.0);
        h.run_steps(6);
        let (panel, footer) = (outer(&h, "bottom"), outer(&h, "review-footer"));
        let room = (h.get_by_label("▼").rect().bottom(), footer.top());
        let over = egui::pos2(panel.left() + 60.0, (room.0 + room.1) / 2.0);
        for name in ["Accept all suggestions", "What will be written"] {
            support::wheel_to(&mut h, over, room, name, |h| {
                h.query_all_by_label(name).next().map(|n| n.rect())
            });
        }
    }
}

#[test]
fn review_trial_output_notice_scrolls_at_the_lowest_height() {
    let d = tempfile::tempdir().unwrap();
    support::write_undecided_pngs(d.path(), 12);
    let mut h = one_height_harness(d.path(), egui::vec2(1100.0, 800.0), BottomTab::Review);
    let notice = format!(
        "Skipped 2 source images in {}.",
        "a long output folder/".repeat(28)
    );
    h.state_mut().skipped_sources = Some(notice.clone());
    sdc_gui::ui::bottom::restore_height(&h.ctx, 160.0);
    h.run_steps(6);
    let (panel, footer) = (outer(&h, "bottom"), outer(&h, "review-footer"));
    let room = (h.get_by_label("▼").rect().bottom(), footer.top());
    let before = h.get_by_label(&notice).rect().top();
    let over = egui::pos2(panel.left() + 60.0, (room.0 + room.1) / 2.0);
    support::wheel_to(&mut h, over, room, "What will be written", |h| {
        h.query_all_by_label("What will be written")
            .next()
            .map(|n| n.rect())
    });
    assert!(h
        .query_by_label(&notice)
        .is_none_or(|n| n.rect().top() < before));
}

// ---- Task 1.6: the Problems tab, click-throughs and green dots ----

/// Every item of a PBR project carries exactly `ws` as its warnings (copy of set_editor_ui.rs, K16).
fn with_only_warnings(ws: &[engine::codes::Warning]) -> (tempfile::TempDir, AppModel) {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    for i in m.items.iter_mut() {
        i.warnings = vec![];
    }
    for s in m.sets.iter_mut() {
        s.warnings.clear();
    }
    let key = rock01(&m).members[0].clone();
    m.items.iter_mut().find(|i| i.key == key).unwrap().warnings = ws.to_vec();
    m.invalidate_views();
    (d, m)
}

fn rock01(m: &AppModel) -> sdc_gui::model::sets::SetView {
    sdc_gui::model::sets::set_views(m)
        .into_iter()
        .find(|v| v.id == "landscape/rock01")
        .unwrap()
}

/// `n` undecided textures cloned from a planned one (textures_filter.rs::many, K16).
fn many_undecided(dir: &std::path::Path, n: usize) -> AppModel {
    use engine::codes::Code;
    use sdc_gui::model::items::{Decision, ItemStatus};
    let mut m = opened(dir);
    let base = m.items.iter().find(|i| i.job.is_some()).unwrap().clone();
    m.items = (0..n)
        .map(|n| {
            let mut i = base.clone();
            i.key = format!("t/t{n:05}");
            i.name = format!("t{n:05}.png");
            i.status = ItemStatus::NeedsDecision;
            i.decisions = vec![Decision::Acknowledge(Code::DimSmall)];
            i.warnings = vec![];
            i.set_key = None;
            i
        })
        .collect();
    m.sets = vec![];
    m.invalidate_views();
    m
}

fn idle(h: &mut Harness<'static, AppModel>) {
    h.run();
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    h.run();
}

/// Note HC4: `Kinds ▾` hides one kind of row in this project and shows it again. The Review gate still counts it.
#[test]
fn a_hidden_kind_leaves_the_list_but_not_the_ready_count() {
    use engine::codes::{Code, Warning};
    use sdc_gui::model::bottom::{flagged, kinds};
    // Review E2: PACK-DEFAULTED is a note with no button now, so it is not in this list; a Problem code stands in.
    let row = sdc_gui::model::code_text::code_sentence(Code::LossReencode);
    let (_d, mut m) = with_only_warnings(&[
        Warning::new(Code::LossReencode, "re-encoded"),
        Warning::new(Code::ChanNotGray, "not grey"),
    ]);
    let grey = sdc_gui::model::code_text::code_sentence(Code::ChanNotGray);
    let ready = flagged(&m).ready_rows;
    m.open_problems(None);
    let mut h = harness(m);
    h.run();
    let shown = |h: &Harness<'static, AppModel>, t: &str| h.query_all_by_label(t).count();
    assert_eq!(shown(&h, row), 1, "the row shows");
    assert_eq!(shown(&h, grey), 1);
    h.get_by_label("Kinds ▾").click();
    h.run();
    let what = sdc_gui::model::code_text::code_line(Code::LossReencode);
    let tick = format!("{} (1)", what.split(" — ").next().unwrap());
    let tick = tick.as_str();
    h.get_by_label(tick).click();
    h.run();
    assert_eq!(shown(&h, row), 0, "hidden");
    assert_eq!(shown(&h, grey), 1, "the other kind stays");
    assert_eq!(h.state().hidden_kinds(), [Code::LossReencode]);
    assert_eq!(
        flagged(h.state()).ready_rows,
        ready,
        "the gate still counts it"
    );
    assert_eq!(kinds(h.state()).len(), 2, "the menu still offers it");
    // The menu stays open, so the same tick brings it back.
    h.get_by_label(tick).click();
    h.run();
    assert_eq!(shown(&h, row), 1);
    assert!(h.state().hidden_kinds().is_empty());
    assert!(h.state().settings.problems_hidden.is_empty());
}

/// Note FM24 took the warnings out of Review, so the `Kinds ▾` hover no longer says Review lists them; it says what a
/// hidden row still does (Note HC4: Ready ignores the hiding) and its scope, this project (review E18).
#[test]
fn the_kinds_hover_says_what_a_hidden_row_still_does() {
    use engine::codes::{Code, Warning};
    let (_d, mut m) = with_only_warnings(&[Warning::new(Code::ChanNotGray, "not grey")]);
    m.open_problems(None);
    let mut h = harness(m);
    h.ctx.global_style_mut(|s| {
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    h.run();
    h.get_by_label("Kinds ▾").hover();
    h.run();
    h.run();
    assert!(
        h.query_by_label_contains("review still lists every warning")
            .is_none(),
        "Review lists no warning (Note FM24)"
    );
    h.get_by_label(
        "Hide kinds of row you don't need in this project. Blocks and questions always show. A hidden row still \
         counts for Ready, and the tab shows how many are hidden.",
    );
}

/// Note HC4: a question can't be hidden, so a project of questions has no `Kinds ▾`.
#[test]
fn a_question_is_no_kind_to_hide() {
    let d = tempfile::tempdir().unwrap();
    let m = many_undecided(d.path(), 2);
    assert!(sdc_gui::model::bottom::kinds(&m).is_empty());
}

#[test]
fn the_need_a_decision_count_opens_problems_filtered_to_undecided() {
    use sdc_gui::model::bottom::ProblemsFilter;
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(opened(d.path()));
    h.run();
    h.get_by_label_contains("undecided").click();
    h.run();
    assert_eq!(h.state().bottom.tab, BottomTab::Problems);
    assert_eq!(h.state().bottom.filter, Some(ProblemsFilter::Undecided));
    h.get_by_label("Undecided only ×");
}

#[test]
fn a_set_badge_opens_problems_filtered_to_its_set() {
    use engine::codes::{Code, Warning};
    use sdc_gui::model::bottom::ProblemsFilter;
    let (_d, m) = with_only_warnings(&[Warning::new(Code::LossReencode, "re-encoded")]);
    let key = rock01(&m).key;
    let mut h = harness(m);
    h.run();
    h.get_by_label("⚠ 1").click();
    h.run();
    assert_eq!(h.state().bottom.tab, BottomTab::Problems);
    assert_eq!(h.state().bottom.filter, Some(ProblemsFilter::Set(key)));
    h.get_by_label("Set: landscape/rock01 ×");
}

#[test]
fn a_problems_row_selects_its_texture_and_decides_in_place() {
    use engine::codes::Code;
    use sdc_gui::model::items::Decision;
    use sdc_gui::model::Selection;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    // The alpha question only follows a sub-type.
    m.decide(
        "landscape/leaf.png",
        sdc_gui::model::Answer::Subtype(engine::config::Subtype::Diffuse),
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    let mut h = harness(m);
    h.state_mut().open_problems(None);
    h.run();
    h.get_by_label("landscape/odd.png").click();
    h.run();
    assert!(matches!(&h.state().selection, Selection::Item(k) if k == "landscape/odd.png"));
    // Rows follow the item order, so odd is the last row with an Acknowledge.
    let n = h.query_all_by_label("Acknowledge").count();
    assert!(n >= 1);
    h.query_all_by_label("Acknowledge").last().unwrap().click();
    idle(&mut h);
    let has = |h: &Harness<'static, AppModel>, k: &str, f: fn(&Decision) -> bool| {
        h.state().item(k).unwrap().decisions.iter().any(f)
    };
    let ack = |d: &Decision| matches!(d, Decision::Acknowledge(Code::DimSmall));
    assert!(!has(&h, "landscape/odd.png", ack), "odd lost its question");
    let alpha = |d: &Decision| matches!(d, Decision::AlphaMeaning);
    assert!(has(&h, "landscape/leaf.png", alpha));
    // Note FM35: the row's dropdown opens on the proposed type; picking an entry answers.
    pick_alpha(&mut h, "Problems", "Cutout", "Cutout");
    idle(&mut h);
    assert!(
        !has(&h, "landscape/leaf.png", alpha),
        "leaf lost its alpha question"
    );
}

#[test]
fn a_read_only_project_disables_the_fix_buttons_with_the_reason() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    reload_unusable(&mut m);
    m.open_problems(None);
    let mut h = harness(m);
    h.run();
    let mut seen = 0;
    for label in ["Set type…", "Problems alpha type: Cutout", "Acknowledge"] {
        for n in h.query_all_by_label(label) {
            seen += 1;
            assert!(n.accesskit_node().is_disabled(), "{label} is enabled");
        }
    }
    assert!(seen >= 3, "only {seen} fix buttons found");
    // Note FB9: the one-click accepts and "Accept all suggestions (n)" too.
    let accepts: Vec<_> = h
        .query_all_by_label_contains("Set type: ")
        .chain(h.query_all_by_label_contains("Accept all suggestions"))
        .collect();
    assert!(accepts.len() >= 2, "only {} accept buttons", accepts.len());
    assert!(accepts.iter().all(|n| n.accesskit_node().is_disabled()));
    assert!(h
        .state()
        .fix_off()
        .unwrap()
        .contains("sdc.toml is read-only"));
}

/// A mod folder with one short normal (decodes to length 0.3, R != G) and a model opened on it.
fn short_normal_model(dir: &std::path::Path) -> AppModel {
    let root = mod_folder(dir);
    image::ImageBuffer::from_fn(64, 64, |_, _| image::Rgb([153u8, 140, 153]))
        .save(root.join("landscape/x_n.png"))
        .unwrap();
    let settings = sdc_gui::settings::GuiSettings {
        export_folder: Some(dir.join("export")),
        ..Default::default()
    };
    let mut m = AppModel::new(settings, None, session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(root);
    assert!(m.wait_idle(Duration::from_secs(60)));
    choose_export(&mut m, dir.join("export"));
    m.open_problems(None);
    m
}

fn z_row_code(m: &AppModel, code: engine::codes::Code) -> bool {
    sdc_gui::model::bottom::problems(m).iter().any(|p| {
        p.code == Some(code)
            && matches!(&p.at, sdc_gui::model::bottom::At::Texture(k) if k == "landscape/x_n.png")
    })
}

/// x_n.png's Rebuild Z button, named for its file (rule 8.4).
const X_N_REBUILD_Z: &str = "Rebuild Z for x_n.png";

#[test]
fn the_z_row_offers_rebuild_z_and_it_clears_the_row() {
    use engine::codes::Code;
    let d = tempfile::tempdir().unwrap();
    let mut m = short_normal_model(d.path());
    m.decide(
        "landscape/x_n.png",
        sdc_gui::model::Answer::Subtype(engine::config::Subtype::Normal),
    );
    m.decide(
        "landscape/x_n.png",
        sdc_gui::model::Answer::Green(engine::config::GreenConvention::Directx),
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(z_row_code(&m, Code::ChanNormalLength));
    let mut h = harness(m);
    h.run();
    h.get_by_label(X_N_REBUILD_Z).click();
    idle(&mut h);
    let v = h
        .state()
        .project
        .as_ref()
        .unwrap()
        .file_value("landscape/x_n.png", "channels.reconstruct_z");
    assert_eq!(v, Some(serde_json::json!(true)));
    assert!(!z_row_code(h.state(), Code::ChanNormalLength));
    assert!(!z_row_code(h.state(), Code::SugContradiction));
}

/// Note DP4: the last export repeats the live warning on an `At::File` row; only the live row is listed.
#[test]
fn an_exported_short_normal_still_shows_one_z_row() {
    use engine::codes::Code;
    use sdc_gui::model::bottom::{problems, At};
    let d = tempfile::tempdir().unwrap();
    let mut m = short_normal_model(d.path());
    decide_all(&mut m);
    m.decide(
        "landscape/x_n.png",
        sdc_gui::model::Answer::Subtype(engine::config::Subtype::Normal),
    );
    m.decide(
        "landscape/x_n.png",
        sdc_gui::model::Answer::Green(engine::config::GreenConvention::Directx),
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.export_clicked();
    assert!(m.wait_idle(Duration::from_secs(120)));
    let z = |m: &AppModel| {
        problems(m)
            .iter()
            .filter(|p| p.code == Some(Code::ChanNormalLength))
            .map(|p| p.at.clone())
            .collect::<Vec<_>>()
    };
    let rows = &m.export.rows;
    assert!(
        rows.iter()
            .any(|r| r.warnings.iter().any(|w| w.code == Code::ChanNormalLength)),
        "the export row carries the warning"
    );
    assert_eq!(z(&m), vec![At::Texture("landscape/x_n.png".into())]);
    m.open_problems(None);
    let mut h = harness(m);
    h.run();
    h.get_by_label(X_N_REBUILD_Z).click();
    idle(&mut h);
    assert!(!z(h.state()).contains(&At::Texture("landscape/x_n.png".into())));
    // Review E25: the file on disk is still short, so the last export's row comes back as a queued note with no
    // button until the next export rewrites the file.
    let row = problems(h.state())
        .iter()
        .find(|p| p.code == Some(Code::ChanNormalLength))
        .cloned()
        .expect("the last export's row");
    assert!(matches!(row.at, At::File(_)), "{:?}", row.at);
    assert_eq!(row.level, sdc_gui::model::bottom::Level::Queued);
    assert_eq!(row.fix, None);
    assert_eq!(
        row.text,
        "Rebuild Z is on for this file: export again to rewrite it"
    );
    h.state_mut().poll();
    h.state_mut().invalidate_views();
    h.run();
    assert!(h.query_by_label(X_N_REBUILD_Z).is_none());
}

#[test]
fn rebuild_z_is_disabled_on_a_read_only_sdc_toml() {
    let d = tempfile::tempdir().unwrap();
    let mut m = short_normal_model(d.path());
    reload_unusable(&mut m);
    // Read-only means no decision can be made, so the row is put on the item directly.
    let w = engine::codes::Warning::new(engine::codes::Code::ChanNormalLength, "not unit length");
    let i = m
        .items
        .iter_mut()
        .find(|i| i.key == "landscape/x_n.png")
        .unwrap();
    i.status = sdc_gui::model::items::ItemStatus::Ready;
    i.warnings = vec![w];
    m.invalidate_views();
    let mut h = harness(m);
    h.run();
    let b = h.get_by_label(X_N_REBUILD_Z);
    assert!(b.accesskit_node().is_disabled());
    h.ctx.global_style_mut(|s| {
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    b.hover();
    h.run();
    h.run();
    h.get_by_label_contains("sdc.toml is read-only");
}

#[test]
fn the_problems_tab_draws_only_the_rows_on_screen() {
    let d = tempfile::tempdir().unwrap();
    let mut m = many_undecided(d.path(), 2000);
    m.open_problems(None);
    let mut h = harness(m);
    h.run();
    let shown = h.query_all_by_label_contains("t/t0").count();
    assert!((1..100).contains(&shown), "{shown} problem links");
    // One build, and the filtered list is not rebuilt per frame.
    let builds = sdc_gui::model::bottom::problems_builds(h.state());
    let filters = sdc_gui::model::bottom::filtered_builds(h.state());
    assert!(filters >= 1);
    h.run_steps(3);
    assert_eq!(sdc_gui::model::bottom::problems_builds(h.state()), builds);
    assert_eq!(sdc_gui::model::bottom::filtered_builds(h.state()), filters);
}

/// What the columns should draw: a dot per ready tile and per ready set.
fn ready_dots(m: &AppModel) -> (usize, usize) {
    use sdc_gui::model::bottom::{set_ready, tile_ready};
    let tiles = m.items.iter().filter(|i| tile_ready(m, i)).count();
    let sets = sdc_gui::model::sets::set_views(m)
        .iter()
        .filter(|v| set_ready(m, v))
        .count();
    (tiles, sets)
}

#[test]
fn a_ready_set_and_tile_show_a_green_dot() {
    use sdc_gui::model::bottom::{set_ready, tile_ready};
    let d = tempfile::tempdir().unwrap();
    let m = opened(d.path());
    let v = rock01(&m);
    assert!(!set_ready(&m, &v), "undecided members");
    assert!(!tile_ready(&m, m.item("landscape/rock01.png").unwrap()));
    let (tiles, sets) = ready_dots(&m);
    let mut h = harness(m);
    h.run();
    assert_eq!(h.query_all_by_label("ready").count(), tiles + sets);
    decide_all(h.state_mut());
    // The rest of the fixture warns (neutral defaults, shader notes); a clean project is what turns green.
    for i in h.state_mut().items.iter_mut() {
        i.warnings.clear();
    }
    for st in h.state_mut().sets.iter_mut() {
        st.warnings.clear();
    }
    h.state_mut().invalidate_views();
    h.run();
    let (tiles, sets) = ready_dots(h.state());
    assert!(set_ready(h.state(), &rock01(h.state())));
    assert!(tiles > 0 && sets > 0, "tiles {tiles}, sets {sets}");
    assert_eq!(h.query_all_by_label("ready").count(), tiles + sets);
}

#[test]
/// Note FB1 (was the A12 dot): the header Export is clean only with a folder open and chosen and nothing undecided.
fn the_header_export_is_clean_only_with_a_folder_and_nothing_undecided() {
    let m = AppModel::new(Default::default(), None, session());
    assert!(!m.export_is_clean(), "no folder");
    // E3: with no folder the label has no count to give; with one, the header reads Review in every state below.
    assert_eq!(m.header_export_text(), "Export");
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    assert!(!m.export_is_clean(), "textures are undecided");
    assert!(m.header_export_text().starts_with("Review "));
    decide_all(&mut m);
    m.poll();
    for i in m.items.iter_mut() {
        i.warnings.clear();
    }
    for st in m.sets.iter_mut() {
        st.warnings.clear();
    }
    m.invalidate_views();
    {
        assert!(sdc_gui::model::bottom::problems(&m).is_empty());
        assert!(m.export_is_clean());
        assert!(
            m.header_export_text().starts_with("Review "),
            "clean still reads Review"
        );
    }
    // Nothing to export (an empty project, or items cleared while the plan runs) is never "ready".
    m.items.clear();
    m.invalidate_views();
    assert!(!m.export_is_clean(), "nothing to export");
    assert!(m.header_export_text().starts_with("Review "));
}

#[test]
fn the_set_editor_points_to_problems_instead_of_listing_codes() {
    use sdc_gui::model::bottom::ProblemsFilter;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let key = rock01(&m).key;
    m.select_set(&key);
    // Review E4: the status line's first reason is a row in Problems, so its click opens Problems on the set.
    let reasons = sdc_gui::model::bottom::set_reasons(&m, &key);
    assert!(
        matches!(
            reasons.first().map(|r| &r.go),
            Some(sdc_gui::model::bottom::ReasonGo::Row(_))
        ),
        "{reasons:?}"
    );
    let mut h = harness(m);
    h.run();
    assert!(h
        .query_all_by_label_contains("IN-GREEN-UNSTATED:")
        .next()
        .is_none());
    let first = h
        .query_all_by_label_contains(" — go to the fix")
        .min_by(|a, b| a.rect().left().total_cmp(&b.rect().left()))
        .expect("a reason on the status line");
    first.click();
    idle(&mut h);
    assert_eq!(h.state().bottom.filter, Some(ProblemsFilter::Set(key)));
}

#[test]
fn the_status_dot_names_its_state() {
    use sdc_gui::ui::status::{dot, Status};
    let mut h = Harness::new_ui(|ui| {
        for s in [Status::Blocks, Status::Warning, Status::Ready] {
            dot(ui, s);
        }
    });
    h.run();
    for l in ["blocks export", "warning", "ready"] {
        h.get_by_label(l);
    }
}

/// Final review I2: at 1280x800 a long pitfall row cuts its sentence (full text on hover) and keeps its buttons
/// inside the panel.
#[test]
fn at_1280x800_a_long_problems_row_keeps_its_buttons_on_screen() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_ready(d.path());
    m.set_json_value("landscape/rock01", "match8", Some(json!(r"x\leaf_s.dds")));
    m.set_json_value("landscape/rock01", "alphaprop_thresh", Some(json!(128)));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.open_problems(None);
    let mut h = harness_at(m, egui::vec2(1280.0, 800.0));
    idle(&mut h);
    let panel = outer(&h, "bottom");
    // The list scrolls: a row cut by its bottom edge is clipped there (`show_rows` draws one more), so a button only
    // has to start above the panel's bottom; the right edge (final review I2) and the top are checked whole. The
    // right edge is the window's too: a too-wide row widens the panel's rect past it (final fix wave A12).
    let right = panel.right().min(1280.0);
    let inside = |r: egui::Rect| {
        r.left() >= panel.left()
            && r.right() <= right
            && r.top() >= panel.top()
            && r.top() < panel.bottom()
    };
    let mut seen = 0;
    for label in [
        "Go to set",
        "Set type…",
        "Problems alpha type: Cutout",
        "Acknowledge",
    ] {
        for n in h.query_all_by_label(label) {
            seen += 1;
            assert!(
                inside(n.rect()),
                "{label} at {:?} is outside the panel {panel:?} or the window",
                n.rect()
            );
        }
    }
    // Note FB9: the wider one-click accept stays inside too.
    for n in h.query_all_by_label_contains("Set type: ") {
        seen += 1;
        assert!(
            inside(n.rect()),
            "{:?} at {:?} is outside the panel {panel:?} or the window",
            n.accesskit_node().label(),
            n.rect()
        );
    }
    assert!(seen >= 3, "only {seen} buttons");
    let long = sdc_gui::model::pbr_export::export_asks(h.state())
        .into_iter()
        .map(|a| a.text)
        .max_by_key(|t| t.len())
        .unwrap();
    h.get_by_label(&long).hover();
    h.run();
    // The row is the only node with the sentence until the hover adds the tooltip.
    assert!(
        h.query_all_by_label(&long).count() > 1,
        "the hover shows the sentence"
    );
}

/// `problems()` calls over one settled frame, the bottom panel closed (Problems' rows would add their own).
fn lookups_per_frame(m: AppModel) -> u64 {
    use sdc_gui::model::bottom::problem_lookups;
    // K8: the height catch-up takes a frame per newly exposed card.
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .with_max_steps(16)
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    assert!(!h.state().bottom.open);
    let before = problem_lookups(h.state());
    h.step();
    problem_lookups(h.state()) - before
}

#[test]
fn set_cards_do_not_look_up_problems_per_card() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let small = lookups_per_frame(opened(a.path()));
    let big = lookups_per_frame(many_sets(b.path(), 500));
    assert_eq!(
        small, big,
        "3 sets: {small} lookups a frame, 500 sets: {big}"
    );
}

/// What `export_files` counts, without the cache.
fn uncached_export_files(m: &AppModel) -> usize {
    use sdc_gui::model::items::ItemStatus;
    m.items
        .iter()
        .filter(|i| {
            i.job.is_some()
                && !matches!(
                    i.status,
                    ItemStatus::NeedsDecision
                        | ItemStatus::PackedInto(_)
                        | ItemStatus::Skipped(_)
                        | ItemStatus::Error(_)
                )
        })
        .count()
}

#[test]
fn export_files_follows_a_decision_without_a_frame_of_lag() {
    use sdc_gui::model::bottom::export_files_builds;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    assert!(m.undecided() > 0);
    // Review reads `export_files` every frame (its button text and gate).
    m.open_review();
    let mut h = harness(m);
    h.run();
    let builds = export_files_builds(h.state());
    assert!(builds >= 1);
    h.run_steps(3);
    assert_eq!(
        export_files_builds(h.state()),
        builds,
        "cached across frames"
    );
    let before = h.state().export_files();
    assert!(h.state().header_export_text().starts_with("Review "));
    decide_all(h.state_mut());
    // The text follows the last decision with no frame in between.
    // E3: the Review label reads `export_files()` live (only the write-now label is held while a plan runs).
    assert!(
        h.state().header_export_text().starts_with("Review "),
        "{}",
        h.state().header_export_text()
    );
    assert!(h.state().undecided() == 0);
    h.run();
    assert_eq!(export_files_builds(h.state()), builds + 1);
    let m = h.state();
    let files = uncached_export_files(m);
    assert!(
        files > before,
        "the decisions add files ({before} -> {files})"
    );
    assert_eq!(m.export_files(), files);
    assert!(
        m.header_export_text().ends_with(&format!("{files} files…")),
        "{}",
        m.header_export_text()
    );
    // Undo until a texture is undecided again: the count drops on the next frame too.
    for _ in 0..7 {
        h.state_mut().undo();
        assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
        if uncached_export_files(h.state()) < files {
            break;
        }
    }
    h.run();
    let m = h.state();
    assert_eq!(m.export_files(), uncached_export_files(m));
    assert!(m.export_files() < files, "undo removes a file");
    // Directly, with no frame between: `export_files` must notice the new view key itself.
    h.state_mut().items.clear();
    h.state_mut().invalidate_views();
    assert_eq!(h.state().export_files(), 0);
}

#[test]
fn a_ready_set_that_gains_a_warning_loses_its_green_dot() {
    use sdc_gui::model::bottom::set_ready;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    decide_all(&mut m);
    for i in m.items.iter_mut() {
        i.warnings.clear();
    }
    for st in m.sets.iter_mut() {
        st.warnings.clear();
    }
    m.invalidate_views();
    let mut h = harness(m);
    h.run();
    let ready = h.query_all_by_label("ready").count();
    assert!(set_ready(h.state(), &rock01(h.state())));
    // A warning on a member: the cached flagged keys must follow the new problems build.
    let w = engine::codes::Warning::new(engine::codes::Code::LossReencode, "re-encoded");
    let key = rock01(h.state()).members[0].clone();
    h.state_mut()
        .items
        .iter_mut()
        .find(|i| i.key == key)
        .unwrap()
        .warnings
        .push(w);
    h.state_mut().invalidate_views();
    h.run();
    assert!(!set_ready(h.state(), &rock01(h.state())));
    assert!(h.query_all_by_label("ready").count() < ready);
}

/// Owner 2026-10-20 ("1 yes"): the checks filter narrows Problems to the artist checks' rows. Note FC3: it is the
/// `Checks` pill, pressed again to clear.
#[test]
fn the_checks_filter_shows_only_check_rows() {
    use engine::codes::{Code, Warning};
    use sdc_gui::model::bottom::{problems, Level, ProblemsFilter};
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    decide_all(&mut m);
    // Only the Z-sign check: give_a_check blues out the fixture's rock01_normal.
    give_a_check(&mut m, d.path());
    m.poll();
    for i in m.items.iter_mut() {
        i.warnings.clear();
    }
    for st in m.sets.iter_mut() {
        st.warnings.clear();
    }
    m.items
        .iter_mut()
        .find(|i| i.key == "landscape/rock01.png")
        .unwrap()
        .warnings = vec![Warning::new(Code::ChanNotGray, "a plain warning row")];
    m.invalidate_views();
    let levels: Vec<Level> = problems(&m).iter().map(|p| p.level).collect();
    assert_eq!(
        levels,
        vec![Level::Warning, Level::Check],
        "{:?}",
        problems(&m)
    );
    // Note FB8: a row shows its code's sentence.
    let check = problems(&m)[1].shown().to_string();
    let plain = sdc_gui::model::code_text::code_sentence(Code::ChanNotGray);
    m.open_problems(None);
    let mut h = harness(m);
    h.run();
    let shown = |h: &Harness<'static, AppModel>, t: &str| h.query_all_by_label(t).count();
    assert_eq!(shown(&h, plain), 1);
    assert_eq!(shown(&h, &check), 1);
    h.get_by_label(sdc_gui::ui::problems::CHECKS_PILL).click();
    h.run();
    assert_eq!(h.state().bottom.filter, Some(ProblemsFilter::Checks));
    assert_eq!(shown(&h, plain), 0);
    assert_eq!(shown(&h, &check), 1);
    h.get_by_label(sdc_gui::ui::problems::CHECKS_PILL).click();
    h.run();
    assert_eq!(h.state().bottom.filter, None);
    assert_eq!(shown(&h, plain), 1);
    assert_eq!(shown(&h, &check), 1);
    // With no check rows there is no Checks button.
    h.state_mut().set_checks(sdc_gui::settings::ChecksSettings {
        green: false,
        ..Default::default()
    });
    h.state_mut().poll();
    h.run();
    assert_eq!(shown(&h, &check), 0);
    assert!(h.query_by_label_contains("Checks").is_none());
}
