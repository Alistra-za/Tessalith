mod app_harness;
#[path = "../../vfs/tests/common/mod.rs"]
mod bsa_fixture;
#[allow(
    dead_code,
    reason = "this test never reads the doc-shot manifest's shot and exempt lists, the render adapter and fonts, or `Manifest::png`; the doc_shots test does"
)]
#[path = "doc_shots/manifest.rs"]
mod manifest;
mod support;

use eframe::egui::{self, Key, Modifiers, ViewportCommand};
use egui_kittest::kittest::{NodeT, Queryable};
use sdc_gui::{model::AppModel, ui::header};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tempfile::TempDir;

const BANNER_OPEN: &str = "Open a texture folder from the Meshes banner";

fn viewport_commands(h: &app_harness::H) -> &[ViewportCommand] {
    &h.output()
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .expect("root viewport output")
        .commands
}

#[test]
fn the_app_asks_for_a_max_size_once_the_gpu_limit_is_known() {
    app_data();
    let m = AppModel::new(
        sdc_gui::settings::GuiSettings::default(),
        None,
        support::session(),
    );
    let mut h = app_harness::plain_harness(m);
    h.state_mut().model.gpu_max_dim = 4096;
    h.run_steps(1);
    let cap = sdc_gui::layout::surface_cap(4096, h.ctx.pixels_per_point());
    let root = h
        .output()
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .expect("root viewport output");
    assert!(
        root.commands
            .iter()
            .any(|c| matches!(c, egui::ViewportCommand::MaxInnerSize(v) if *v == cap)),
        "{:?}",
        root.commands.len()
    );
}

#[test]
fn the_surface_cap_tracks_a_scale_change() {
    let mut h = app_harness::plain_harness(model());
    h.state_mut().model.gpu_max_dim = 4096;
    h.run_steps(1);
    h.set_pixels_per_point(1.5).run_steps(1);
    assert!(viewport_commands(&h).iter().any(|c| {
        matches!(c, ViewportCommand::MaxInnerSize(size) if *size == egui::Vec2::splat(2730.0))
    }));
}

fn clamp_frame(size: egui::Vec2, limit: u32) -> app_harness::H {
    let mut h = app_harness::plain_harness(model());
    h.set_size(size);
    h.state_mut().model.gpu_max_dim = limit;
    h.run_steps(1);
    h
}

#[test]
fn an_oversized_inner_window_gets_the_surface_size() {
    let h = clamp_frame(egui::vec2(800.0, 1100.0), 1024);
    assert!(viewport_commands(&h).iter().any(|c| {
        matches!(c, ViewportCommand::InnerSize(size) if *size == egui::Vec2::splat(1024.0))
    }));
}

#[test]
fn a_surface_clamp_logs_once_and_sends_no_repeat_commands() {
    let mut h = clamp_frame(egui::vec2(1100.0, 800.0), 1024);
    h.run_steps(1);
    assert_eq!(
        h.state()
            .model
            .messages
            .entries()
            .filter(
                |e| e.text == "Window limited to 1024×1024: the graphics card's largest surface."
            )
            .count(),
        1
    );
    assert!(!viewport_commands(&h).iter().any(|c| matches!(
        c,
        ViewportCommand::MaxInnerSize(_) | ViewportCommand::InnerSize(_)
    )));
}

#[test]
fn a_fitting_window_keeps_its_inner_size_without_a_message() {
    let h = clamp_frame(egui::vec2(1024.0, 800.0), 1024);
    assert!(!viewport_commands(&h)
        .iter()
        .any(|c| matches!(c, ViewportCommand::InnerSize(_))));
    assert!(!h
        .state()
        .model
        .messages
        .entries()
        .any(|e| e.text.starts_with("Window limited to ")));
}

#[test]
fn an_unknown_surface_limit_sends_no_size_command() {
    let h = clamp_frame(egui::vec2(1100.0, 800.0), 0);
    assert!(!viewport_commands(&h).iter().any(|c| matches!(
        c,
        ViewportCommand::MaxInnerSize(_) | ViewportCommand::InnerSize(_)
    )));
}

#[test]
fn starting_without_a_render_state_leaves_the_surface_limit_unknown() {
    let app = sdc_gui::app::SdcApp::new(model()).with_render_state(None);
    assert_eq!(app.model.gpu_max_dim, 0);
}

fn app_data() {
    static DATA: OnceLock<TempDir> = OnceLock::new();
    DATA.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        app_harness::redirect_app_data(dir.path());
        dir
    });
}

fn model() -> AppModel {
    app_data();
    AppModel::new(
        support::settings_with_meshes_view(),
        None,
        support::session(),
    )
}

#[test]
fn settings_opens_in_the_meshes_view_and_back_returns() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(support::opened(d.path()));
    header::set_meshes_view(&h.ctx, true);
    app_harness::settle(&mut h, 3);
    h.get_by_label("Settings…").click();
    app_harness::settle(&mut h, 3);
    assert!(header::meshes_view_active(&h.ctx), "the view stays Meshes");
    h.get_by_label("Settings tab");
    h.get_by_label("Close Settings");
    h.get_by_label_contains("Back to meshes").click();
    app_harness::settle(&mut h, 3);
    assert!(!h.state().model.centre_over_meshes);
    h.get_by_label("NIFs");
}

#[test]
fn settings_over_meshes_with_no_project_keeps_the_banner() {
    app_data();
    let m = AppModel::new(
        sdc_gui::settings::GuiSettings::default(),
        None,
        support::session(),
    );
    let mut h = app_harness::plain_harness(m);
    header::set_meshes_view(&h.ctx, true);
    app_harness::settle(&mut h, 3);
    h.get_by_label("Settings…").click();
    app_harness::settle(&mut h, 3);
    h.get_by_label_contains("No project open. This list");
    h.get_by_label_contains("Back to meshes");
    h.get_by_label_contains("App settings: these apply to every project");
    assert!(h.query_by_label("Export without review").is_none());
    assert!(header::meshes_view_active(&h.ctx));
    h.get_by_label_contains("Back to meshes").click();
    app_harness::settle(&mut h, 3);
    h.get_by_label_contains("No project open.");
    assert_eq!(h.query_all_by_label_contains("Back to meshes").count(), 0);
}

/// Opening or closing a docked tool over Meshes must not move the bottom strip's auto ids (partB-r1 I1 review).
#[test]
fn a_docked_tool_toggle_keeps_the_meshes_bottom_bar_focus() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(support::opened(d.path()));
    h.get_by_label("Meshes view").click();
    app_harness::settle(&mut h, 3);
    let role = egui::accesskit::Role::Button;
    support::widget(&h, role, "Files").focus();
    app_harness::settle(&mut h, 2);
    assert!(support::widget(&h, role, "Files").is_focused(), "premise");
    h.state_mut().model.open_presets();
    app_harness::settle(&mut h, 3);
    assert!(h.state().model.centre_over_meshes);
    assert!(
        support::widget(&h, role, "Files").is_focused(),
        "focus kept as the tool opens"
    );
    h.state_mut().model.centre_over_meshes = false;
    app_harness::settle(&mut h, 3);
    assert!(
        support::widget(&h, role, "Files").is_focused(),
        "focus kept as the tool closes"
    );
}

#[test]
fn settings_and_other_docked_tools_yield_to_meshes_or_view_navigation() {
    use sdc_gui::ui::json_editor::WINDOW_TITLE;

    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(support::opened(d.path()));
    h.get_by_label("Meshes view").click();
    app_harness::settle(&mut h, 3);
    h.state_mut().model.open_presets();
    app_harness::settle(&mut h, 3);
    assert!(
        h.state().model.centre_over_meshes,
        "Presets opens over Meshes"
    );
    h.get_by_label("Close Presets");
    h.state_mut().model.open_json_editor();
    app_harness::settle(&mut h, 3);
    h.get_by_label("Presets tab");
    h.get_by_label(&format!("Pop out {WINDOW_TITLE}")).click();
    app_harness::settle(&mut h, 3);
    assert!(h.state().model.json_editor_popped);
    assert!(!h.state().model.centre_over_meshes);
    h.get_by_label("NIFs");
    h.get_by_label(&format!("Dock {WINDOW_TITLE}")).click();
    app_harness::settle(&mut h, 3);
    assert!(h.state().model.centre_over_meshes);
    h.get_by_label(&format!("Close {WINDOW_TITLE}")).click();
    app_harness::settle(&mut h, 3);
    h.state_mut().model.open_presets();
    app_harness::settle(&mut h, 3);
    h.get_by_label("Close Presets").click();
    app_harness::settle(&mut h, 3);
    assert!(!h.state().model.centre_over_meshes);
    h.get_by_label("NIFs");
    h.get_by_label("Settings…").click();
    app_harness::settle(&mut h, 3);
    h.get_by_label("Textures view").click();
    app_harness::settle(&mut h, 3);
    assert!(!h.state().model.centre_over_meshes);
    assert!(!header::meshes_view_active(&h.ctx));
    h.get_by_label("Close Settings");
    h.get_by_label("Meshes view").click();
    app_harness::settle(&mut h, 3);
    h.get_by_label("NIFs");
    h.get_by_label("Settings…").click();
    app_harness::settle(&mut h, 3);
    h.get_by_label("Meshes view").click();
    app_harness::settle(&mut h, 3);
    h.get_by_label("NIFs");
    assert!(!h.state().model.centre_over_meshes);
    h.get_by_label("Settings…").click();
    app_harness::settle(&mut h, 3);
    h.get_by_label("Selection tab").click();
    app_harness::settle(&mut h, 3);
    assert!(!header::meshes_view_active(&h.ctx));
    assert!(!h.state().model.centre_over_meshes);
}

#[test]
fn a_view_click_commits_the_overlay_json_name_once() {
    use eframe::egui::{Event, PointerButton};

    app_data();
    for tab in ["Meshes view", "Textures view"] {
        let d = tempfile::tempdir().unwrap();
        let mut h = app_harness::plain_harness(support::pbr_opened(d.path()));
        header::set_meshes_view(&h.ctx, true);
        h.state_mut().model.open_json_editor();
        app_harness::settle(&mut h, 3);
        h.get_by_label("Back to meshes");
        let steps = h.state().model.history.undo.len();
        h.get_by_label("JSON file name").click();
        h.run_steps(2);
        h.event(Event::Text("Overlay pack".into()));
        h.run_steps(2);
        assert_eq!(h.state().model.history.undo.len(), steps);
        let pos = h.get_by_label(tab).rect().center();
        h.input_mut().events.push(Event::PointerMoved(pos));
        for pressed in [true, false] {
            h.input_mut().events.push(Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
        app_harness::settle(&mut h, 3);
        let m = &h.state().model;
        assert_eq!(
            m.sets_doc.as_ref().unwrap().json_name().as_deref(),
            Some("Overlay pack"),
            "{tab} commits the focused JSON name"
        );
        assert_eq!(m.history.undo.len(), steps + 1);
        assert!(!m.centre_over_meshes);
        assert_eq!(header::meshes_view_active(&h.ctx), tab == "Meshes view");
    }
}

#[test]
fn json_show_commits_the_focused_name_before_selecting_the_set() {
    use sdc_gui::model::{pbr_export::written_json_entries, CentreTab, SetTarget};
    use sdc_gui::sets_doc::SetsDoc;

    app_data();
    for meshes in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = support::pbr_opened(d.path());
        let target = SetTarget::view(&written_json_entries(&m)[0].0).selection();
        m.select_item("landscape/rock01.png");
        let mut h = app_harness::plain_harness_no_mo2(m);
        header::set_meshes_view(&h.ctx, meshes);
        h.state_mut().model.open_json_editor();
        app_harness::settle(&mut h, 3);
        assert_eq!(h.state().model.centre_over_meshes, meshes);
        assert_ne!(h.state().model.selection, target);
        let steps = h.state().model.history.undo.len();
        h.get_by_label("JSON file name").click();
        h.run_steps(2);
        h.event(eframe::egui::Event::Text("Shown pack".into()));
        h.run_steps(2);
        assert!(h.get_by_label("JSON file name").is_focused());
        assert_eq!(h.state().model.history.undo.len(), steps);
        h.get_by_label("Show").click_accesskit();
        app_harness::settle(&mut h, 3);
        let m = &mut h.state_mut().model;
        m.save().unwrap();
        assert_eq!(
            SetsDoc::open(m.root.as_deref().unwrap())
                .json_name()
                .as_deref(),
            Some("Shown pack"),
            "Show commits the focused JSON name"
        );
        assert_eq!(m.history.undo.len(), steps + 1);
        assert_eq!(m.selection, target);
        assert_eq!(m.centre_front(), CentreTab::Selection);
        assert!(!header::meshes_view_active(&h.ctx));
    }
}

fn show_action(m: &AppModel, id: &str) -> sdc_gui::model::messages::EntryAction {
    sdc_gui::model::messages::EntryAction::ShowSet {
        root: m.root.clone().unwrap(),
        id: id.into(),
    }
}

/// Task 7: a Messages row's Show, clicked over the Meshes view, goes back to Textures and shows the card.
#[test]
fn a_show_button_reveals_its_set_from_meshes() {
    use sdc_gui::model::messages::Severity;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened(d.path());
    m.set_field(
        "landscape/rock01.png",
        "subtype",
        serde_json::json!("diffuse"),
    );
    // Cards ahead of rock01: it starts below the Sets column's view.
    m.edit_docs("t", None, true, |_, s| {
        for i in 0..40 {
            s.create_set(&format!("aaa/pad{i:02}"));
        }
    });
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let rock = "landscape/rock01";
    let target = sdc_gui::model::sets::views(&m)
        .iter()
        .find(|v| v.id == rock)
        .map(sdc_gui::model::SetTarget::view)
        .expect("fixture has a rock01 card");
    let action = show_action(&m, rock);
    m.messages.log_with(Severity::Info, "from the log", action);
    let mut h = app_harness::plain_harness(m);
    h.get_by_label("Meshes view").click();
    app_harness::settle(&mut h, 3);
    assert!(header::meshes_view_active(&h.ctx));
    h.get_by_label("NIFs");
    let tab = sdc_gui::ui::messages::button_text(&h.state().model);
    h.get_by_label(&tab).click();
    app_harness::settle(&mut h, 3);
    h.get_by_label("from the log");
    let in_view = |h: &app_harness::H| {
        h.query_all_by_label_contains("Set landscape/rock01, position ")
            .any(|n| support::in_sets_column(h, n.rect()))
    };
    // Back in Textures the card would be off-screen: the click must reveal it, not just select it.
    h.state_mut().model.centre_over_meshes = false;
    header::set_meshes_view(&h.ctx, false);
    app_harness::settle(&mut h, 3);
    assert!(!in_view(&h), "the card starts below the Sets column's view");
    h.get_by_label("Meshes view").click();
    app_harness::settle(&mut h, 3);
    h.get_by_label(&format!("Show {rock}")).click();
    app_harness::settle(&mut h, 3);
    assert!(!header::meshes_view_active(&h.ctx));
    assert!(!h.state().model.centre_over_meshes);
    assert_eq!(h.state().model.selection, target.selection());
    let card: Vec<_> = h
        .query_all_by_label_contains("Set landscape/rock01, position ")
        .map(|n| n.rect())
        .collect();
    assert!(
        card.iter().any(|r| support::in_sets_column(&h, *r)),
        "the card is in the Sets column's view: {card:?}"
    );
}

/// Task 7: a row's Show belongs to the project it was logged in; another project's card of the same ID is not it.
#[test]
fn a_show_button_is_bound_to_its_project() {
    use sdc_gui::model::messages::Severity;
    app_data();
    let wait = std::time::Duration::from_secs(60);
    let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    // A has enough cards before `arch/wall` that it starts below the Sets column's view.
    let wall = |dir: &std::path::Path, pads: usize| {
        let mut m = support::opened(dir);
        m.edit_docs("t", None, true, |_, s| {
            for i in 0..pads {
                s.create_set(&format!("aaa/pad{i:02}"));
            }
            s.create_set("arch/wall");
        });
        assert!(m.wait_idle(wait));
        m.save().unwrap();
        m.root.clone().unwrap()
    };
    let (root_a, root_b) = (wall(da.path(), 40), wall(db.path(), 0));
    // The oracle is the fixture's own ID, not the resolver's output: a document-only card is selected by its ID.
    let wall_sel = || sdc_gui::model::Selection::SetId("arch/wall".into());
    let in_view = |h: &app_harness::H| {
        h.query_all_by_label_contains("Set arch/wall, position ")
            .any(|n| support::in_sets_column(h, n.rect()))
    };
    let mut m = AppModel::new(
        sdc_gui::settings::GuiSettings::default(),
        None,
        support::session(),
    );
    m.open_folder(root_a.clone());
    assert!(m.wait_idle(wait));
    let action = show_action(&m, "arch/wall");
    m.messages
        .log_with(Severity::Info, "logged in A", action.clone());
    let mut h = app_harness::plain_harness(m);
    support::instant_tips(&h.ctx);
    // A's export folder changes under the row: the root is the same project, the card still resolves.
    h.state_mut()
        .model
        .set_export_folder(da.path().join("elsewhere"));
    app_harness::settle(&mut h, 3);
    let tab = sdc_gui::ui::messages::button_text(&h.state().model);
    h.get_by_label(&tab).click();
    app_harness::settle(&mut h, 3);
    h.get_by_label("logged in A");
    assert!(!in_view(&h), "the card starts below the Sets column's view");
    h.get_by_label("Show arch/wall").click();
    app_harness::settle(&mut h, 3);
    assert_eq!(h.state().model.selection, wall_sel());
    // The column took the reveal (`nav.reveal_set` is consumed by its frame) and scrolled the card into view.
    assert!(h.state().model.nav.reveal_set.is_none());
    assert!(in_view(&h), "the revealed card is in the Sets column");
    // Project B has a card of the same ID.
    h.state_mut().model.open_folder(root_b);
    app_harness::settle(&mut h, 3);
    assert!(sdc_gui::model::sets::views(&h.state().model)
        .iter()
        .any(|v| v.id == "arch/wall"));
    assert_eq!(h.state().model.logged_set_target(&action), None);
    h.get_by_label("logged in A");
    let show = h.get_by_label("Show arch/wall");
    assert!(show.accesskit_node().is_disabled());
    show.hover();
    h.run();
    h.get_by_label("That set is no longer listed");
    let (selection, reveal) = (
        h.state().model.selection.clone(),
        h.state().model.nav.reveal_set.clone(),
    );
    h.get_by_label("Show arch/wall").click();
    app_harness::settle(&mut h, 3);
    assert_eq!(h.state().model.selection, selection);
    assert_eq!(h.state().model.nav.reveal_set, reveal);
    // A again, with the card: the link is back.
    h.state_mut().model.open_folder(root_a);
    app_harness::settle(&mut h, 3);
    assert!(!h
        .get_by_label("Show arch/wall")
        .accesskit_node()
        .is_disabled());
    h.state_mut().model.selection = sdc_gui::model::Selection::None;
    app_harness::settle(&mut h, 3);
    assert!(!in_view(&h), "reopened A starts at the top again");
    h.get_by_label("Show arch/wall").click();
    app_harness::settle(&mut h, 3);
    assert_eq!(h.state().model.selection, wall_sel());
    assert!(in_view(&h), "the link is back: the card is revealed");
}

#[test]
fn invalid_header_mo2_pick_shows_the_error_above_the_open_tool() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness_no_mo2(model());
    header::set_meshes_view(&h.ctx, true);
    h.state_mut().model.open_settings_tab();
    app_harness::settle(&mut h, 3);
    let invalid = d.path().join("missing-instance");
    let (backend, requests) = support::recording_picker(Some(invalid.clone()));
    h.state().meshes.picker.set_backend(backend);
    h.get_by_label("MO2…").click();
    h.run_steps(3);
    h.get_by_label("Choose…").click();
    h.run_steps(2);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while h.state().meshes.error.is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "the MO2 pick did not return an error"
        );
        app_harness::settle(&mut h, 1);
    }
    assert_eq!(requests.lock().unwrap().len(), 1);
    h.key_press(Key::Escape);
    h.run_steps(3);
    let error = h.state().meshes.error.as_deref().unwrap();
    assert!(error.contains(invalid.to_str().unwrap()));
    let back = h.get_by_label("Back to meshes").rect();
    let message = h
        .query_by_label(error)
        .expect("the MO2 error must be visible over Settings");
    assert!(message.rect().bottom() <= back.top());
    h.get_by_label("Dismiss").click();
    h.run_steps(3);
    assert!(h.state().meshes.error.is_none());
    h.get_by_label("Back to meshes");
}

fn no_edit_controls(h: &app_harness::H) {
    for label in ["Undo", "Redo", "Save", "Files", "Problems", "Messages"] {
        assert!(
            h.query_all_by_label_contains(label).next().is_none(),
            "{label} is visible"
        );
    }
    assert_eq!(support::header_export_action(h), None);
}

#[test]
fn no_more_button_with_no_project() {
    let mut h = app_harness::plain_harness(model());
    h.set_size(eframe::egui::vec2(1100.0, 800.0));
    app_harness::settle(&mut h, 3);
    h.get_by_label("Settings…");
    assert_eq!(h.query_all_by_label("More header items").count(), 0);
}

#[test]
fn tools_is_hidden_with_no_project() {
    let mut h = app_harness::plain_harness(model());
    app_harness::settle(&mut h, 3);
    h.get_by_label("Settings…");
    assert_eq!(h.query_all_by_label("Tools").count(), 0);
    h.get_by_label("More export options").click();
    h.run_steps(3);
    h.get_by_label("Make marker cube…").click();
    h.run_steps(3);
    assert_eq!(
        h.state().model.dialog,
        Some(sdc_gui::model::Dialog::MakeMarker)
    );
    h.get_by_label("Marker colour");
    h.get_by_label("Save…");
}

#[test]
fn a_launch_with_no_project_shows_the_start_card_even_after_meshes() {
    let mut m = model();
    let dir = tempfile::tempdir().unwrap();
    m.settings.recent.push(dir.path().to_owned());
    let h = app_harness::restored_harness(m);
    assert!(
        !header::meshes_view_active(&h.ctx),
        "the first frame should show Textures"
    );
    for label in [
        "Open",
        "Open folder…",
        "Recent",
        "Settings…",
        "Textures view",
        "Meshes view",
    ] {
        h.get_by_label(label);
    }
    h.get_by_label(dir.path().display().to_string().as_str());
    no_edit_controls(&h);
}

#[test]
fn reopening_a_project_restores_the_saved_meshes_view() {
    let mut m = model();
    let dir = tempfile::tempdir().unwrap();
    m.open_folder(dir.path().to_owned());
    let h = app_harness::restored_harness(m);
    assert!(header::meshes_view_active(&h.ctx));
    h.get_by_label("NIFs");
    h.get_by_label("Save");
}

/// Note RB: the height a drag gave the bottom panel is in gui.toml and comes back after a restart, on Review too. A
/// height nobody dragged is not saved, so the next start works out its own default.
#[test]
fn a_dragged_bottom_panel_height_survives_a_restart() {
    use sdc_gui::model::bottom::BottomTab;
    use sdc_gui::settings::GuiSettings;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("gui.toml");
    let project = d.path().join("mod");
    let height = |h: &app_harness::H| support::panel(&h.ctx, "bottom").height();
    let restarted = |old: &app_harness::H| {
        old.state().model.settings.save(&file).unwrap();
        let (saved, err) = GuiSettings::load(&file);
        assert_eq!(err, None);
        let mut m = support::opened(&project);
        m.settings = saved;
        m.open_review();
        let mut h = app_harness::restored_harness(m);
        app_harness::settle(&mut h, 3);
        // Files is drawn by the one panel id whatever Review uses.
        h.state_mut().model.show_tab(BottomTab::Files);
        app_harness::settle(&mut h, 3);
        h
    };
    let mut h = app_harness::plain_harness(support::opened(&project));
    h.state_mut().model.show_tab(BottomTab::Files);
    app_harness::settle(&mut h, 3);
    let first = height(&h);
    let fresh = restarted(&h);
    assert!((height(&fresh) - first).abs() <= 1.0, "nothing dragged");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains("bottom_height"), "not dragged: {text}");

    let from = egui::pos2(700.0, support::panel(&h.ctx, "bottom").top());
    let to = from - egui::vec2(0.0, 100.0);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    for e in [
        egui::Event::PointerMoved(from),
        button(from, true),
        egui::Event::PointerMoved(to),
        button(to, false),
    ] {
        h.event(e);
        h.run_steps(2);
    }
    app_harness::settle(&mut h, 3);
    let dragged = height(&h);
    assert!(
        (dragged - first - 100.0).abs() <= 2.0,
        "premise: {first} -> {dragged}"
    );
    let again = restarted(&h);
    assert!(
        (height(&again) - dragged).abs() <= 1.0,
        "dragged to {dragged}, {} after the restart",
        height(&again)
    );
}

#[test]
fn the_meshes_view_with_no_project_keeps_its_list_and_a_banner() {
    use sdc_gui::model::picker::{PickerBackend, PickerSpec};
    struct Folder(std::path::PathBuf);
    impl PickerBackend for Folder {
        fn pick(&self, _: &PickerSpec) -> Option<std::path::PathBuf> {
            Some(self.0.clone())
        }
    }
    let mut h = app_harness::plain_harness(model());
    h.get_by_label("Meshes view").click();
    app_harness::settle(&mut h, 3);
    h.get_by_label("NIFs");
    h.get_by_label(
        "No project open. This list is your MO2 instance; open a folder to edit its textures.",
    );
    no_edit_controls(&h);
    h.get_by_label("Open").click();
    h.run_steps(3);
    assert_eq!(
        h.query_all_by_label("Open folder…").count(),
        1,
        "only the open menu item should have the plain name"
    );
    h.get_by_label(BANNER_OPEN);
    h.key_press(Key::Escape);
    h.run_steps(2);
    let dir = tempfile::tempdir().unwrap();
    h.state()
        .model
        .picker
        .set_backend(std::sync::Arc::new(Folder(dir.path().to_owned())));
    h.get_by_label(BANNER_OPEN).click();
    h.run_steps(2);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while h.state().model.picker.busy() {
        assert!(
            std::time::Instant::now() < deadline,
            "folder picker did not finish"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    app_harness::settle(&mut h, 3);
    assert_eq!(h.state().model.root.as_deref(), Some(dir.path()));
    assert!(h.query_by_label("Open folder…").is_none());
    assert!(h.query_by_label(BANNER_OPEN).is_none());
}

#[test]
fn selecting_a_nif_without_editing_it_keeps_edit_controls_hidden() {
    let mut h = app_harness::plain_harness(model());
    header::set_meshes_view(&h.ctx, true);
    h.state_mut().meshes.selected_nif = Some(1);
    h.run_steps(2);
    assert!(h.state().meshes.selected_nif.is_some());
    assert!(h.state().model.nif_review_rows().is_empty());
    no_edit_controls(&h);
}

#[test]
fn a_no_project_files_tab_stays_hidden_even_when_saved_open() {
    let mut m = model();
    m.show_tab(sdc_gui::model::bottom::BottomTab::Files);
    let h = app_harness::plain_harness(m);
    assert!(
        h.query_by_label("Files").is_none(),
        "the Files tab is visible"
    );
    assert!(h.query_by_label_contains("Open export folder").is_none());
}

const MESSAGES_REASON: &str = "Open a texture folder or edit a NIF in Meshes to see Messages.";

#[test]
fn a_hidden_messages_tab_stops_reading_new_entries() {
    let mut m = model();
    m.show_tab(sdc_gui::model::bottom::BottomTab::Messages);
    assert!(m.messages.is_open());
    let mut h = app_harness::plain_harness(m);
    assert!(h.query_by_label("Messages").is_none());
    let m = &mut h.state_mut().model;
    let unread = m.messages.unread();
    m.messages
        .log(sdc_gui::model::messages::Severity::Warning, "New entry");
    assert_eq!(m.messages.unread(), unread + 1);
}

fn start_card_with_unread_message() -> app_harness::H {
    let mut h = app_harness::restored_harness(model());
    h.state_mut().model.messages.clear();
    h.state_mut().model.messages.log(
        sdc_gui::model::messages::Severity::Warning,
        "Folder could not be opened",
    );
    h
}

#[test]
fn hidden_messages_shortcut_keeps_the_entry_unread() {
    let mut h = start_card_with_unread_message();
    h.key_press_modifiers(Modifiers::COMMAND, Key::M);
    h.run_steps(2);
    let m = &h.state().model;
    assert_eq!(m.messages.unread(), 1, "Ctrl+M read an unseen entry");
    assert!(!m.messages.is_open() && !m.bottom.open);
    h.get_by_label(MESSAGES_REASON);
}

/// Q158 (Note RH2): with no folder the row is off like any other: unlisted until typed for, then greyed with the reason.
#[test]
fn hidden_messages_palette_click_keeps_the_entry_unread() {
    let mut h = start_card_with_unread_message();
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run_steps(2);
    assert!(
        h.query_by_label_contains("Messages").is_none(),
        "an off action is listed without being typed for"
    );
    h.state_mut().model.nav.palette.as_mut().unwrap().query = "Messages".into();
    h.run_steps(2);
    let row = "Messages: open a texture folder or edit a NIF in Meshes first";
    h.get_by_label(row).click();
    h.run_steps(2);
    assert_eq!(
        h.state().model.messages.unread(),
        1,
        "the palette read an unseen entry"
    );
    assert!(h.get_by_label(row).accesskit_node().is_disabled());
    h.key_press(Key::Enter);
    h.run_steps(2);
    let m = &h.state().model;
    assert_eq!(m.messages.unread(), 1);
    assert!(!m.messages.is_open() && !m.bottom.open);
    assert!(m.nav.palette.is_some());
}

// ---- Note IL4: the Archives view ----

const ARCHIVES_VIEW: &str = "Archives view";
const VIEW_TABS: [&str; 3] = ["Textures view", "Meshes view", ARCHIVES_VIEW];

fn archives_on(h: &app_harness::H) -> bool {
    header::archives_view_active(&h.ctx)
}

/// Into Archives without a click, so no tab keeps the keyboard focus (a focused widget holds back the action keys).
fn enter_archives(h: &mut app_harness::H) {
    header::set_archives_view(&h.ctx, true);
    h.run_steps(2);
    assert!(archives_on(h), "premise: the Archives view is shown");
}

/// L131: a centre tool opened from Archives is there on the first Meshes frame, not one frame later.
#[test]
fn a_tool_opened_from_archives_is_on_the_first_meshes_frame() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(support::opened(d.path()));
    header::set_meshes_view(&h.ctx, true);
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    h.state_mut().model.open_settings_tab();
    h.run_steps(1);
    assert!(!archives_on(&h), "premise: left Archives");
    h.run_steps(1);
    h.get_by_label("Settings tab");
}

/// The view tab named `name`.
fn view_tab<'h>(h: &'h app_harness::H, name: &'h str) -> egui_kittest::Node<'h> {
    support::widget(h, egui::accesskit::Role::Button, name)
}

/// The view tabs drawn as selected (egui gives a selected button AccessKit's toggled state).
fn selected_tabs(h: &app_harness::H) -> Vec<&'static str> {
    VIEW_TABS
        .into_iter()
        .filter(|n| {
            view_tab(h, n).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
        })
        .collect()
}

/// The palette's rows that start with `prefix` and are enabled (a row reads `{label}   {keys}`).
fn palette_rows(h: &app_harness::H, prefix: &str) -> usize {
    h.query_all_by_label_contains(prefix)
        .filter(|n| {
            let a = n.accesskit_node();
            !a.is_disabled() && a.label().is_some_and(|l| l.starts_with(prefix))
        })
        .count()
}

/// Opens the palette and types `query`.
fn palette_search(h: &mut app_harness::H, query: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run_steps(2);
    h.state_mut()
        .model
        .nav
        .palette
        .as_mut()
        .expect("Ctrl+K opens the palette")
        .query = query.into();
    h.run_steps(2);
}

/// Double-clicks the first word of the Archives page's heading, which selects it as label text.
fn select_the_heading(h: &mut app_harness::H) {
    use eframe::egui::text_selection::LabelSelectionState;
    select_first_word(h, sdc_gui::ui::archives::DROP_HEADING);
    assert!(
        h.ctx.plugin::<LabelSelectionState>().lock().has_selection(),
        "premise: the heading's first word is selected"
    );
}

/// Double-clicks the first word of the label `text`.
fn select_first_word(h: &mut app_harness::H, text: &str) {
    let r = app_harness::rect_of(h, text);
    let at = egui::pos2(r.min.x + 4.0, r.center().y);
    h.hover_at(at);
    for _ in 0..2 {
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
    }
    h.run_steps(2);
    h.remove_cursor();
    h.run_steps(2);
}

/// The texts the last frame put on the clipboard.
fn copied_texts(h: &app_harness::H) -> Vec<String> {
    h.output()
        .platform_output
        .commands
        .iter()
        .filter_map(|c| match c {
            egui::OutputCommand::CopyText(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

/// Note NX2: one Ctrl+C puts one text on the clipboard, the focused field's, though a heading is still selected.
#[test]
fn copying_from_a_text_field_wins_over_a_selected_label() {
    let mut h = app_harness::plain_harness(model());
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    select_the_heading(&mut h);
    palette_search(&mut h, "rock");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    h.event(egui::Event::Copy);
    h.step();
    assert_eq!(copied_texts(&h), ["rock"]);
}

/// The guard of the test above: with no field focused, Ctrl+C still copies the selected label.
#[test]
fn copying_with_no_field_focused_copies_the_selected_label() {
    let mut h = app_harness::plain_harness(model());
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    select_the_heading(&mut h);
    h.event(egui::Event::Copy);
    h.step();
    assert_eq!(copied_texts(&h), ["Drop"]);
}

/// Note NX2: a button that takes the keyboard copies nothing, so the selected label still copies.
#[test]
fn copying_with_a_button_focused_copies_the_selected_label() {
    let mut h = app_harness::plain_harness(model());
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    select_the_heading(&mut h);
    h.key_press(Key::Tab);
    h.run_steps(2);
    assert!(h.ctx.memory(|m| m.focused()).is_some(), "premise: focus");
    assert!(!h.ctx.text_edit_focused(), "premise: not a text field");
    h.event(egui::Event::Copy);
    h.step();
    assert_eq!(copied_texts(&h), ["Drop"]);
}

/// Note NX2: a label double-clicked while the field keeps the keyboard, as the palette's does, copies nothing: Ctrl+C is
/// the field's. Catches a selection dropped only as the field takes the keyboard.
#[test]
fn copying_from_the_palette_copies_the_query_over_a_label_selected_since() {
    let mut h = app_harness::plain_harness(model());
    app_harness::settle(&mut h, 3);
    palette_search(&mut h, "qzqzqz");
    select_first_word(&mut h, "Nothing matches.");
    assert!(h.ctx.text_edit_focused(), "premise: the field keeps it");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    h.event(egui::Event::Copy);
    h.step();
    assert_eq!(copied_texts(&h), ["qzqzqz"]);
}

/// Note NX2: the number box of a dialog that Tab reaches in the frame of the Ctrl+C copies its number, not the dialog's
/// selected text. Catches a check made before the dialogs are drawn.
#[test]
fn copying_from_a_dialogs_number_box_reached_in_the_same_frame_copies_the_number() {
    let mut h = app_harness::plain_harness(model());
    h.state_mut().model.dialog = Some(sdc_gui::model::Dialog::MakeMarker);
    app_harness::settle(&mut h, 3);
    let red = h.state().model.marker.rgb[0].to_string();
    select_first_word(&mut h, sdc_gui::ui::marker_dialog::COLOUR_HELP);
    h.get_by_label("Marker colour").focus();
    h.run_steps(2);
    h.event(egui::Event::Copy);
    h.step();
    assert_eq!(copied_texts(&h), ["F0"], "premise: the text is selected");
    let key = |key, modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    h.input_mut().events.extend([
        key(Key::Tab, Modifiers::NONE),
        key(Key::A, Modifiers::COMMAND),
        egui::Event::Copy,
    ]);
    h.step();
    assert!(h.ctx.text_edit_focused(), "premise: the number box has it");
    assert_eq!(copied_texts(&h), [red]);
}

/// A look at a recent archive that has started: its path, and where the test says whether the file is there.
type HeldLook = (std::path::PathBuf, std::sync::mpsc::Sender<bool>);

/// The app on Archives' Browse tab with the recent archives `recent`. Each look at one waits for the test's answer.
fn recent_archives_app(
    recent: &[std::path::PathBuf],
) -> (app_harness::H, std::sync::mpsc::Receiver<HeldLook>) {
    let (tx, started) = std::sync::mpsc::channel();
    let mut m = model();
    m.settings.archives.recent = recent.to_vec();
    m.recent_archives.set_look(move |p| {
        assert_eq!(std::thread::current().name(), Some("recent folder"));
        let (answer, wait) = std::sync::mpsc::channel();
        let _ = tx.send((p.to_path_buf(), answer));
        match wait.recv_timeout(Duration::from_secs(120)) {
            Ok(true) => Ok(()),
            _ => Err(std::io::ErrorKind::NotFound.into()),
        }
    });
    let mut h = app_harness::plain_harness(m);
    h.run_steps(3);
    assert_eq!(h.state().model.recent_archives.looks, 0, "not in Textures");
    enter_archives(&mut h);
    h.state_mut()
        .archives
        .set_tab(sdc_gui::model::archives::PageTab::Browse);
    h.run_steps(5);
    (h, started)
}

/// The next look to start.
fn look_started(started: &std::sync::mpsc::Receiver<HeldLook>) -> HeldLook {
    let look = started.recv_timeout(Duration::from_secs(60));
    look.expect("a look at a recent archive")
}

/// The archive the page shows or opens.
fn archive_shown(h: &app_harness::H) -> Option<std::path::PathBuf> {
    use sdc_gui::model::archives::Browse;
    match &h.state().archives.browse {
        Browse::Open(o) => Some(o.archive.path().to_path_buf()),
        Browse::Opening(p) => Some(p.clone()),
        _ => None,
    }
}

/// Note IN14: a recent archive on a share that takes long to answer holds up no frame, and each is looked at once. Its
/// link stands until the answer. Catches a look on the window's thread, and one in each frame.
#[test]
fn a_slow_recent_archive_holds_no_frame() {
    let gone = ["one.bsa", "two.bsa"].map(|n| std::path::Path::new("Z:\\share").join(n));
    let (mut h, started) = recent_archives_app(&gone);
    let looks = [look_started(&started), look_started(&started)];
    h.run_steps(5);
    assert_eq!(h.state().model.recent_archives.looks, 2, "each once");
    for name in ["one.bsa", "two.bsa"] {
        h.get_by_label(name);
    }
    for (_, answer) in &looks {
        answer.send(false).unwrap();
    }
    h.state().model.recent_archives.wait_for_answers(2);
    h.run_steps(1);
    for name in ["one.bsa", "two.bsa"] {
        assert!(h.query_by_label(name).is_none(), "{name} is still listed");
    }
}

/// An archive that opens while an older look at it is still out stays listed, whatever that look says. Catches an answer
/// matched by its path alone.
#[test]
fn an_older_look_does_not_drop_an_archive_that_has_opened() {
    let d = tempfile::tempdir().unwrap();
    let bsa = small_archive(d.path());
    let (mut h, started) = recent_archives_app(std::slice::from_ref(&bsa));
    let (_, older) = look_started(&started);
    h.state_mut().archives.open(bsa.clone());
    step_until(&mut h, "the archive", |a| {
        matches!(
            &a.archives.browse,
            sdc_gui::model::archives::Browse::Open(_)
        )
    });
    let (_, newer) = look_started(&started);
    older.send(false).unwrap();
    h.state().model.recent_archives.wait_for_answers(1);
    h.run_steps(1);
    assert_eq!(h.state().model.recent_archives.late, 1, "it was taken");
    assert_eq!(
        h.state().model.settings.archives.recent,
        std::slice::from_ref(&bsa)
    );
    newer.send(true).unwrap();
    h.state().model.recent_archives.wait_for_answers(1);
    h.run_steps(1);
    assert_eq!(h.state().model.recent_archives.late, 1);
    assert_eq!(h.state().model.settings.archives.recent, [bsa]);
}

/// Enter opens the recent archive that has the focus, also in the frame that drops a missing one above it. Catches a
/// link known by its place in the list, or by its file name.
#[test]
fn enter_opens_the_focused_recent_archive_as_one_above_it_goes() {
    let d = tempfile::tempdir().unwrap();
    let [a, b] = ["a", "b"].map(|n| {
        let dir = d.path().join(n);
        std::fs::create_dir(&dir).unwrap();
        small_archive(&dir)
    });
    assert_eq!(a.file_name(), b.file_name(), "premise: one file name");
    let gone = d.path().join("gone.bsa");
    let (mut h, started) = recent_archives_app(&[gone.clone(), a.clone(), b]);
    let mut looks: Vec<HeldLook> = (0..3).map(|_| look_started(&started)).collect();
    looks.sort_by_key(|(p, _)| *p != gone);
    for (_, there) in &looks[1..] {
        there.send(true).unwrap();
    }
    h.state().model.recent_archives.wait_for_answers(2);
    h.run_steps(1);
    let name = a.file_name().unwrap().to_str().unwrap();
    h.query_all_by_label(name)
        .min_by(|x, y| x.rect().top().total_cmp(&y.rect().top()))
        .unwrap()
        .focus();
    h.run_steps(2);
    looks[0].1.send(false).unwrap();
    h.state().model.recent_archives.wait_for_answers(1);
    h.key_press(Key::Enter);
    h.run_steps(1);
    assert!(h.query_by_label("gone.bsa").is_none(), "premise: it goes");
    h.run_steps(2);
    assert_eq!(archive_shown(&h), Some(a));
}

/// While a Create runs, an open compares the archive's folder with the destination on the window's thread, which an
/// offline share would hold up. So a recent archive opens then only after the look at it has answered.
#[test]
fn a_recent_archive_waits_for_its_look_while_a_create_runs() {
    let d = tempfile::tempdir().unwrap();
    let bsa = small_archive(d.path());
    let (mut h, started) = recent_archives_app(std::slice::from_ref(&bsa));
    let (_, answer) = look_started(&started);
    let name = bsa.file_name().unwrap().to_str().unwrap();
    let off = |h: &app_harness::H| {
        let link = h.get_by_label(name);
        let node = link.accesskit_node();
        node.is_disabled()
            .then(|| node.description().unwrap_or_default())
    };
    assert_eq!(off(&h), None, "with no Create the open has its own thread");
    let release = held_create(&mut h, d.path(), false);
    h.state_mut()
        .archives
        .set_tab(sdc_gui::model::archives::PageTab::Browse);
    h.run_steps(2);
    let why = sdc_gui::ui::archives::RECENT_WAITS;
    assert_eq!(off(&h).as_deref(), Some(why));
    h.get_by_label(name).click();
    h.run_steps(3);
    assert_eq!(archive_shown(&h), None, "a click opens nothing yet");
    answer.send(true).unwrap();
    h.state().model.recent_archives.wait_for_answers(1);
    h.run_steps(1);
    assert_eq!(off(&h), None, "in the frame that takes the answer");
    h.get_by_label(name).click();
    h.run_steps(3);
    assert_eq!(archive_shown(&h), Some(bsa));
    drop(release);
}

/// The project's edited document, as a test reads it.
fn project_text(m: &AppModel) -> String {
    std::fs::read_to_string(m.root.as_ref().unwrap().join("sdc.toml")).unwrap_or_default()
}

#[test]
fn the_archives_tab_opens_the_archives_view() {
    let mut h = app_harness::plain_harness(model());
    app_harness::settle(&mut h, 3);
    assert_eq!(selected_tabs(&h), ["Textures view"]);
    h.get_by_label(ARCHIVES_VIEW).click();
    app_harness::settle(&mut h, 3);
    assert!(archives_on(&h));
    h.get_by_label(sdc_gui::ui::archives::DROP_HEADING);
    assert_eq!(selected_tabs(&h), [ARCHIVES_VIEW]);
}

#[test]
fn textures_and_meshes_leave_archives() {
    let mut h = app_harness::plain_harness(model());
    app_harness::settle(&mut h, 3);
    h.get_by_label(ARCHIVES_VIEW).click();
    app_harness::settle(&mut h, 3);
    assert!(archives_on(&h));
    h.get_by_label("Meshes view").click();
    app_harness::settle(&mut h, 3);
    assert!(!archives_on(&h));
    assert!(header::meshes_view_active(&h.ctx));
    assert_eq!(selected_tabs(&h), ["Meshes view"]);
    h.get_by_label(ARCHIVES_VIEW).click();
    app_harness::settle(&mut h, 3);
    assert!(archives_on(&h));
    assert!(
        header::meshes_view_active(&h.ctx),
        "Meshes stays under Archives"
    );
    assert_eq!(selected_tabs(&h), [ARCHIVES_VIEW]);
    header::set_meshes_view(&h.ctx, false);
    app_harness::settle(&mut h, 3);
    assert!(!archives_on(&h));
    assert!(!header::meshes_view_active(&h.ctx));
    assert_eq!(selected_tabs(&h), ["Textures view"]);
}

#[test]
fn a_reveal_leaves_archives_for_its_target() {
    use sdc_gui::model::CentreTab;
    app_data();
    for meshes in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut h = app_harness::plain_harness(support::opened(d.path()));
        header::set_meshes_view(&h.ctx, meshes);
        app_harness::settle(&mut h, 3);
        enter_archives(&mut h);
        {
            let m = &mut h.state_mut().model;
            m.open_settings_tab();
            m.reveal_centre = true;
        }
        h.run_steps(2);
        assert!(!archives_on(&h), "meshes {meshes}");
        assert_eq!(header::meshes_view_active(&h.ctx), meshes);
        app_harness::settle(&mut h, 3);
        assert_eq!(h.state().model.centre_front(), CentreTab::Settings);
        assert_eq!(h.state().model.centre_over_meshes, meshes);
        h.get_by_label("Close Settings");
        assert!(h
            .query_by_label(sdc_gui::ui::archives::DROP_HEADING)
            .is_none());
    }
}

#[test]
fn project_keys_do_nothing_in_archives() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened(d.path());
    // Nothing selected: one step selects the first texture.
    m.grid_move(1, false);
    let first = m.selected_items();
    assert_eq!(first.len(), 1);
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    h.key_press(Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(h.state().model.selected_items(), first, "Right in Archives");
    header::set_meshes_view(&h.ctx, false);
    app_harness::settle(&mut h, 3);
    assert!(!archives_on(&h));
    h.key_press(Key::ArrowRight);
    h.run_steps(3);
    let moved = h.state().model.selected_items();
    assert_eq!(moved.len(), 1);
    assert_ne!(moved, first, "Right in Textures moves on");
}

/// The mod scan's row stays in Archives (the header's MO2… does not, Note IN12): an MO2 pick made in Textures that
/// names no instance leaves its error, which shows under the header in Archives as in Textures, and Dismiss clears it.
#[test]
fn a_mod_scan_error_shows_in_archives_and_dismisses() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness_no_mo2(model());
    app_harness::settle(&mut h, 3);
    let invalid = d.path().join("missing-instance");
    let (backend, requests) = support::recording_picker(Some(invalid.clone()));
    h.state().meshes.picker.set_backend(backend);
    h.get_by_label("MO2…").click();
    h.run_steps(3);
    h.get_by_label("Choose…").click();
    h.run_steps(2);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while h.state().meshes.error.is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "the MO2 pick did not return an error"
        );
        app_harness::settle(&mut h, 1);
    }
    assert_eq!(requests.lock().unwrap().len(), 1);
    h.key_press(Key::Escape);
    h.run_steps(3);
    let error = h.state().meshes.error.clone().unwrap();
    assert!(error.contains(invalid.to_str().unwrap()));
    enter_archives(&mut h);
    assert!(h.query_by_label("MO2…").is_none(), "no MO2… in Archives");
    h.run_steps(3);
    let message = h
        .query_by_label(&error)
        .expect("the scan error must be visible in Archives");
    let heading = h.get_by_label(sdc_gui::ui::archives::OPEN_BUTTON).rect();
    assert!(
        message.rect().bottom() <= heading.top(),
        "the error {:?} is under the header, above the page {heading:?}",
        message.rect()
    );
    h.get_by_label("Dismiss").click();
    h.run_steps(3);
    assert!(h.state().meshes.error.is_none());
    assert!(archives_on(&h));
}

/// A running mod scan keeps its spinner, progress and Cancel in Archives, under the header.
#[test]
fn a_running_scan_shows_progress_and_cancel_in_archives() {
    app_data();
    let mut h = app_harness::plain_harness_no_mo2(model());
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    assert!(support::panel_never_built(&h.ctx, "textures-scan"));
    h.state_mut().meshes.set_scanning_for_test(true);
    h.state_mut().meshes.progress = Some(("Reading", 3, 10));
    h.run_steps(3);
    assert!(archives_on(&h));
    assert!(!support::panel_never_built(&h.ctx, "textures-scan"));
    let row = support::panel(&h.ctx, "textures-scan");
    let header = support::panel(&h.ctx, "header");
    assert!(
        row.top() >= header.bottom() - 0.5,
        "{row:?} under {header:?}"
    );
    h.get_by_label("Scanning mods");
    let cancel = h.get_by_role_and_label(egui::accesskit::Role::Button, "Cancel");
    assert!(row.contains_rect(cancel.rect()));
    assert!(!cancel.accesskit_node().is_disabled());
    let bar = h
        .query_all_by_label_contains("Reading 3/10")
        .find(|n| n.accesskit_node().role() == egui::accesskit::Role::ProgressIndicator)
        .expect("the scan row's progress bar");
    assert!(row.contains_rect(bar.rect()), "{:?} in {row:?}", bar.rect());
    assert_eq!(bar.accesskit_node().numeric_value(), Some(30.0));
    h.state_mut().meshes.set_scanning_for_test(false);
    h.run_steps(3);
    assert!(h.query_by_label("Scanning mods").is_none());
}

/// Focus the input `name`, show then hide the scan row, send one character and say which field took it. The scan row
/// is a panel drawn while scanning and for a stopped scan's status or error: showing or hiding it must keep the auto ids
/// of the fields below it (partB-r1 I1).
fn typed_after_scan_row(h: &mut app_harness::H, role: egui::accesskit::Role, name: &str) -> bool {
    support::widget(h, role, name).focus();
    app_harness::settle(h, 2);
    assert!(
        support::widget(h, role, name).is_focused(),
        "premise: {name} has focus"
    );
    for on in [true, false] {
        h.state_mut().meshes.set_scanning_for_test(on);
        h.state_mut().meshes.progress = on.then_some(("Reading", 3, 10));
        h.run_steps(3);
    }
    h.event(egui::Event::Text("q".into()));
    h.run_steps(2);
    support::widget(h, role, name).is_focused()
        && support::widget(h, role, name).value().as_deref() == Some("q")
}

#[test]
fn the_scan_row_keeps_the_textures_search_focus() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness_no_mo2(support::opened(d.path()));
    app_harness::settle(&mut h, 3);
    assert!(!archives_on(&h));
    let role = egui::accesskit::Role::TextInput;
    assert!(
        typed_after_scan_row(&mut h, role, "Search textures"),
        "the Search textures field kept the key"
    );
}

/// The Archives filter and, as a control, the single table widget (its id comes from the stable scope id).
#[test]
fn the_scan_row_keeps_the_archives_filter_and_table_focus() {
    use bsa_fixture::{build, noise, Rec};
    use sdc_gui::model::archives::Browse;
    app_data();
    let mut h = app_harness::plain_harness_no_mo2(model());
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    let a = tempfile::tempdir().unwrap();
    let bsa = a.path().join("t.bsa");
    let (x, y) = (noise(50, 1), noise(50, 2));
    let recs = [
        Rec {
            folder: b"textures",
            file: b"a.dds",
            data: &x,
            lz4: false,
        },
        Rec {
            folder: b"textures",
            file: b"b.dds",
            data: &y,
            lz4: false,
        },
    ];
    std::fs::write(&bsa, build(&recs, true, false, 0x2)).unwrap();
    h.state_mut().archives.open(bsa);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !matches!(&h.state().archives.browse, Browse::Open(o) if o.sizes_done) {
        assert!(std::time::Instant::now() < end, "the archive never opened");
        app_harness::settle(&mut h, 1);
    }
    let name = sdc_gui::ui::archives::FILTER_NAME;
    assert!(
        typed_after_scan_row(&mut h, egui::accesskit::Role::TextInput, name),
        "the Filter files field kept the key"
    );
    // Control (passes on the old code): the table keeps focus across the same toggle.
    let table = sdc_gui::ui::archives::TABLE_NAME;
    support::widget(&h, egui::accesskit::Role::TextInput, name).focus();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Backspace);
    app_harness::settle(&mut h, 2);
    assert_eq!(
        support::widget(&h, egui::accesskit::Role::TextInput, name)
            .value()
            .as_deref()
            .unwrap_or(""),
        ""
    );
    support::widget(&h, egui::accesskit::Role::ListBox, table).focus();
    app_harness::settle(&mut h, 2);
    assert!(support::widget(&h, egui::accesskit::Role::ListBox, table).is_focused());
    for on in [true, false] {
        h.state_mut().meshes.set_scanning_for_test(on);
        h.run_steps(3);
    }
    assert!(
        support::widget(&h, egui::accesskit::Role::ListBox, table).is_focused(),
        "the table kept focus"
    );
    let cursor = |h: &app_harness::H| match &h.state().archives.browse {
        Browse::Open(o) => o.cursor(),
        _ => None,
    };
    let before = cursor(&h);
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    assert_ne!(cursor(&h), before, "the table took ArrowDown");
}

#[test]
fn undo_and_redo_are_off_in_archives() {
    // A NIF edit in the Meshes history, with Meshes under Archives.
    let (_t, _d, mut h) = nif_edit_in_meshes();
    assert_eq!(nif_ops(&h), (1, false));
    enter_archives(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    header::set_meshes_view(&h.ctx, true);
    h.run_steps(2);
    assert!(!archives_on(&h));
    assert_eq!(nif_ops(&h), (1, false), "the NIF edit is still applied");
    // Control: in Meshes the same key undoes it, so the fixture's edit is a live NIF history step.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    assert_eq!(nif_ops(&h), (0, true), "Ctrl+Z in Meshes");

    // A real edit in the Textures history.
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened(d.path());
    m.set_field(
        "landscape/rock01.png",
        "subtype",
        serde_json::json!("diffuse"),
    );
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(m.can_undo());
    let steps = m.history.undo.len();
    let label = m.undo_label().map(String::from);
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    app_harness::settle(&mut h, 3);
    let m = &h.state().model;
    assert_eq!(m.history.undo.len(), steps, "Ctrl+Z in Archives");
    assert!(!m.can_redo());
    assert_eq!(m.undo_label().map(String::from), label);
    palette_search(&mut h, "Undo");
    assert_eq!(palette_rows(&h, "Undo   "), 0, "the palette offers Undo");
}

/// (NIF ops, NIF can redo).
fn nif_ops(h: &app_harness::H) -> (usize, bool) {
    let e = h.state().meshes.edit.as_ref().unwrap();
    (e.doc.ops.len(), e.history.can_redo())
}

/// The app in the Meshes view with an open NIF edit of one step, as `nif_edit.rs` builds it: an MO2 instance whose
/// mod A has one NIF, scanned, the NIF selected and edited (its glossiness).
fn nif_edit_in_meshes() -> (TempDir, TempDir, app_harness::H) {
    use nif::edit::{Op, Role};
    use nif::fields::{Field, Value};
    app_data();
    let t = tempfile::tempdir().unwrap();
    let model = support::opened(&t.path().join("mod"));
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    let game = r.join("Game");
    std::fs::create_dir_all(game.join("Data")).unwrap();
    std::fs::write(
        r.join("ModOrganizer.ini"),
        format!(
            "[General]\ngamePath=@ByteArray({})\nselected_profile=@ByteArray(Default)\n",
            game.display().to_string().replace('\\', "\\\\")
        ),
    )
    .unwrap();
    let nif = std::fs::read(format!(
        "{}/../nif/tests/fixtures/TestNifFile_Skinned_SE.nif",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    for (rel, bytes) in [
        ("mods/A/meshes/x.nif", &nif[..]),
        ("profiles/Default/modlist.txt", b"+A\n"),
        (
            "profiles/Default/settings.ini",
            b"[General]\nLocalSettings=true\n",
        ),
    ] {
        let p = r.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
    std::fs::create_dir_all(r.join("overwrite")).unwrap();
    let mut app = sdc_gui::app::SdcApp::new(model);
    let m = &mut app.meshes;
    m.procs = sdc_gui::model::meshes::no_procs;
    m.store_path = Some(r.join("scan.db"));
    m.activate_with(None);
    m.use_instance(r.to_path_buf(), "Default".into());
    m.request_scan();
    assert!(m.take_request());
    m.start();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    m.poll();
    while m.scanning() {
        assert!(std::time::Instant::now() < end, "scan did not end");
        std::thread::sleep(std::time::Duration::from_millis(10));
        m.poll();
    }
    assert_eq!(m.error, None);
    let a = m.mods.iter().find(|row| row.name == "A").unwrap().id;
    m.select_mod(a);
    let c = m.nifs[0].copy_id;
    m.select_nif(c);
    let root = app.model.nif_export_root();
    let m = &mut app.meshes;
    m.set_nif_export_root(root);
    m.open_edit();
    assert_eq!(m.error, None);
    let e = m.edit.as_ref().unwrap();
    let (shape, shader) = e
        .model
        .shapes
        .iter()
        .find_map(|s| {
            s.shader
                .filter(|b| e.model.lighting.contains_key(b))
                .map(|b| (s.block, b))
        })
        .expect("a lit shape");
    let cur = e.model.lighting[&shader].lighting.params.glossiness;
    let op = Op::SetField {
        at: nif::edit::anchor_role(&e.model, Some(shape), Role::Shader).unwrap(),
        field: Field::Glossiness,
        value: Value::F32(40.5f32.to_bits()),
        base: Value::F32(cur.to_bits()),
    };
    let key = nif::edit::merge_key(&op);
    m.edit_push(vec![op], Some(key));
    m.edit.as_mut().unwrap().flush();
    let mut h = app_harness::plain_app_harness(app);
    header::set_meshes_view(&h.ctx, true);
    h.run_steps(4);
    (t, d, h)
}

#[test]
fn off_actions_do_nothing_in_archives() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(support::opened(d.path()));
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    let fields = |m: &AppModel| {
        (
            m.bottom.open,
            m.messages.is_open(),
            m.export.running.is_some(),
            m.review.is_some(),
            m.settings.set_view_3d,
            m.preview.live,
        )
    };
    let before = fields(&h.state().model);
    h.key_press_modifiers(Modifiers::COMMAND, Key::M);
    h.run_steps(2);
    for id in ["export", "set-3d", "live"] {
        let ctx = h.ctx.clone();
        sdc_gui::ui::actions::run(id, &mut h.state_mut().model, &ctx);
        h.run_steps(2);
    }
    assert_eq!(fields(&h.state().model), before);
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run_steps(2);
    assert!(h.state().model.nav.palette.is_some(), "Ctrl+K in Archives");
}

/// The header's widgets named `label` (any role), as the header panel holds them.
fn header_has(h: &app_harness::H, label: &str) -> bool {
    let panel = support::panel(&h.ctx, "header");
    h.query_all_by_label(label)
        .any(|n| panel.contains_rect(n.rect()))
}

/// Note IN12: Archives has no MO2…, Preset, Tools or Save in its header and no count line under it, since none of
/// them acts on a project there; the mod scan's row still shows.
#[test]
fn archives_hides_project_only_header_controls() {
    const COUNT: &str = "12 files → 7 textures";
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(support::opened(d.path()));
    h.set_size(egui::vec2(1600.0, 800.0));
    h.state_mut().model.status_line = COUNT.into();
    app_harness::settle(&mut h, 3);
    let project_only = |h: &app_harness::H| {
        [
            header_has(h, "MO2…"),
            header_has(h, "Preset"),
            header_has(h, "Tools"),
            header_has(h, "Save"),
            h.query_by_label_contains(COUNT).is_some(),
            h.query_by_label_contains("VRAM").is_some(),
        ]
    };
    assert_eq!(project_only(&h), [true; 6], "premise: Textures draws them");
    enter_archives(&mut h);
    app_harness::settle(&mut h, 3);
    assert_eq!(project_only(&h), [false; 6], "in Archives");
    assert!(header_has(&h, "Settings…"), "the shared tabs stay");
    assert!(support::panel_never_built(&h.ctx, "textures-scan"));
    h.state_mut().meshes.error = Some("Scan failed: the lock is held".into());
    app_harness::settle(&mut h, 2);
    assert!(!support::panel_never_built(&h.ctx, "textures-scan"));
    h.get_by_label("Scan failed: the lock is held");
}

/// Note IN12: the bottom bar (Problems, Messages, Files) is drawn in Archives as in Textures, at the same place and
/// height, with the page above it.
#[test]
fn the_bottom_bar_stays_in_archives() {
    use egui::accesskit::Role;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut textures = app_harness::plain_harness(support::opened(d.path()));
    app_harness::settle(&mut textures, 3);
    let mut h = app_harness::plain_harness(support::opened(d.path()));
    enter_archives(&mut h);
    app_harness::settle(&mut h, 3);
    assert!(
        !support::panel_never_built(&h.ctx, "header"),
        "premise: the header is built"
    );
    assert!(
        !support::panel_never_built(&h.ctx, "bottom-strip"),
        "the bottom bar is drawn in Archives"
    );
    h.get_by_label_contains("Problems");
    h.get_by_label_contains("Files");
    let (a, t) = (
        support::panel(&h.ctx, "bottom-strip"),
        support::panel(&textures.ctx, "bottom-strip"),
    );
    assert_eq!(a, t, "the same bar, so the same central height");
    for n in h.query_all(egui_kittest::kittest::by().predicate(|n| n.bounding_box().is_some())) {
        let kind = n.accesskit_node().role();
        if matches!(
            kind,
            Role::Button | Role::Label | Role::TextInput | Role::CheckBox
        ) && !a.contains_rect(n.rect())
        {
            assert!(
                !n.rect().shrink(1.0).intersects(a),
                "{:?} {:?} runs under the bar {a:?}",
                n.accesskit_node().label(),
                n.rect()
            );
        }
    }
    // The Messages tab offers no shortcut in Archives (Ctrl+M is off there, Note IL4) and still opens by a click.
    support::instant_tips(&h.ctx);
    support::instant_tips(&textures.ctx);
    for (app, shortcut) in [(&mut h, false), (&mut textures, true)] {
        let tab = |app: &app_harness::H| {
            app.query_all_by_label_contains("Messages")
                .find(|n| a.contains_rect(n.rect()))
                .map(|n| n.rect())
                .expect("the Messages tab")
        };
        app.event(egui::Event::PointerMoved(tab(app).center()));
        app_harness::settle(app, 2);
        let tip = "Notes and results of this session";
        app.get_by_label_contains(tip);
        assert_eq!(
            app.query_by_label_contains("Ctrl+M").is_some(),
            shortcut,
            "the Messages tooltip's shortcut"
        );
        app.event(egui::Event::PointerButton {
            pos: tab(app).center(),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        });
        app.event(egui::Event::PointerButton {
            pos: tab(app).center(),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        });
        app_harness::settle(app, 2);
        assert!(app.state().model.bottom.open, "the click opens the panel");
    }
    // An open panel takes the same room in both views.
    assert_eq!(
        support::panel(&h.ctx, "bottom"),
        support::panel(&textures.ctx, "bottom"),
        "the open panel"
    );
}

/// The Problems tab with a project edit that Undo can take back: `g.png` re-typed from complex grass to PBR leaves an
/// Info row whose fix is Undo (Note FC3).
fn project_with_an_undoable_row(dir: &std::path::Path) -> AppModel {
    use engine::config::{ColorTag, Format};
    use engine::shader::Shader;
    let t = dir.join("textures/plants");
    std::fs::create_dir_all(&t).unwrap();
    image::ImageBuffer::from_fn(32, 64, |_, y| {
        image::Rgba([64u8, 128, 38, if y % 3 == 0 { 255 } else { 0 }])
    })
    .save(t.join("g.png"))
    .unwrap();
    image::ImageBuffer::from_fn(32, 32, |_, _| image::Rgb([100u8, 0, 255]))
        .save(t.join("g_rmaos.png"))
        .unwrap();
    let mut m = support::opened(dir);
    m.accept = engine::policy::AcceptSuggestions::High;
    m.replan();
    let idle = |m: &mut AppModel| assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    idle(&mut m);
    let set = sdc_gui::model::sets::set_views(&m)
        .into_iter()
        .find(|v| v.members.iter().any(|k| k == "plants/g.png"))
        .expect("the set")
        .id;
    m.set_shader(&set, Some(Shader::ComplexGrass.into()));
    idle(&mut m);
    m.set_format("plants/g.png", Format::Bc7, ColorTag::Unorm);
    idle(&mut m);
    m.set_shader(&set, Some(Shader::Pbr.into()));
    idle(&mut m);
    m
}

/// Note IN12: the bottom bar's project writes are not drawn in Archives, whose action guard keeps Undo and Export out:
/// Review's Export (Review open when Archives is entered), and, in the next test, a Problems row's Undo.
#[test]
fn archives_draws_no_review_export() {
    app_data();
    let in_panel = |h: &app_harness::H, panel: &str, label: &str| {
        let area = support::panel(&h.ctx, panel);
        h.query_all_by_label(label)
            .any(|n| area.contains_rect(n.rect()))
    };
    // Review's footer.
    let d = tempfile::tempdir().unwrap();
    let mut m = support::pbr_opened_chosen_decided(d.path());
    m.open_review();
    let export = m.review_button_text();
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    assert!(
        in_panel(&h, "bottom", &export),
        "premise: Review draws {export}"
    );
    enter_archives(&mut h);
    app_harness::settle(&mut h, 3);
    assert!(
        !in_panel(&h, "bottom", &export),
        "Review's Export is drawn in Archives"
    );
    assert!(h.state().model.export.running.is_none(), "nothing exports");
}

#[test]
fn archives_draws_no_row_undo() {
    use egui::accesskit::Role;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = project_with_an_undoable_row(d.path());
    m.toggle_tab(sdc_gui::model::bottom::BottomTab::Problems);
    assert!(m.bottom.open);
    let steps = m.history.undo.len();
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    let undo = "Undo this change";
    assert!(
        h.query_by_role_and_label(Role::Button, undo).is_some(),
        "premise: the Problems row has Undo"
    );
    enter_archives(&mut h);
    app_harness::settle(&mut h, 3);
    assert!(
        h.query_by_role_and_label(Role::Button, undo).is_none(),
        "the row's Undo is drawn in Archives"
    );
    assert_eq!(h.state().model.history.undo.len(), steps);
}

/// Note IN12: a Files row clicked in Archives selects its texture and shows it in Textures; a row whose texture is
/// gone selects nothing and leaves Archives shown.
#[test]
fn a_files_row_click_in_archives_shows_the_texture() {
    use sdc_gui::model::Selection;
    app_data();
    let in_archives = |m: AppModel| {
        let mut m = m;
        m.bottom.open = true;
        m.bottom.tab = sdc_gui::model::bottom::BottomTab::Files;
        let mut h = app_harness::plain_harness(m);
        app_harness::settle(&mut h, 3);
        enter_archives(&mut h);
        app_harness::settle(&mut h, 3);
        h.state_mut().model.selection = Selection::None;
        h
    };
    let d = tempfile::tempdir().unwrap();
    let (m, _) = support::pbr_clean_exported(d.path());
    let key = m
        .export
        .rows
        .first()
        .expect("an exported file")
        .job_key
        .clone();
    let item = m
        .items
        .iter()
        .find(|i| i.job_key == key)
        .expect("the row's texture")
        .key
        .clone();
    // Review B-03: another texture's picture is open.
    let mut m = m;
    let other = m
        .items
        .iter()
        .find(|i| i.key != item)
        .expect("a second texture")
        .key
        .clone();
    m.expand(&other);
    let mut h = in_archives(m);
    assert_eq!(h.state().model.expanded.as_deref(), Some(other.as_str()));
    h.get_by_label(&key).click();
    app_harness::settle(&mut h, 3);
    assert!(!archives_on(&h), "Textures is shown");
    assert!(!header::meshes_view_active(&h.ctx));
    assert_eq!(
        h.state().model.selection,
        Selection::Item(item.clone()),
        "the row's own texture is selected"
    );
    assert_eq!(
        h.state().model.expanded.as_deref(),
        Some(item.as_str()),
        "the picture is the row's texture's"
    );

    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = support::pbr_clean_exported(d.path());
    let gone = "textures/landscape/gone_n.dds".to_string();
    assert!(m.items.iter().all(|i| i.job_key != gone), "premise");
    m.export.rows[0].job_key = gone.clone();
    let mut h = in_archives(m);
    h.get_by_label(&gone).click();
    app_harness::settle(&mut h, 3);
    assert!(archives_on(&h), "no texture matches, so Archives stays");
    assert_eq!(h.state().model.selection, Selection::None);
}

/// Note RA7: the same Files click in Textures moves the picture too.
#[test]
fn a_files_row_click_in_textures_moves_the_picture() {
    use sdc_gui::model::Selection;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = support::pbr_clean_exported(d.path());
    let key = m.export.rows[0].job_key.clone();
    let item = m
        .items
        .iter()
        .find(|i| i.job_key == key)
        .expect("the row's texture")
        .key
        .clone();
    let other = m
        .items
        .iter()
        .find(|i| i.key != item)
        .expect("a second texture")
        .key
        .clone();
    m.expand(&other);
    m.bottom.open = true;
    m.bottom.tab = sdc_gui::model::bottom::BottomTab::Files;
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    assert_eq!(h.state().model.expanded.as_deref(), Some(other.as_str()));
    h.get_by_label(&key).click();
    app_harness::settle(&mut h, 3);
    let m = &h.state().model;
    assert_eq!(m.selection, Selection::Item(item.clone()));
    assert_eq!(m.expanded, Some(item));
    assert!(m.settings.set_view_3d);
}

/// Note IN12: Archives keeps the Files tab's rows and Keep, and draws no Overwrite, which would start a project export
/// over the edited file. Catches a drawer that offers Overwrite there: the ticked row's click would replace the bytes.
#[test]
fn archives_draws_no_files_overwrite() {
    use egui::accesskit::Role;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::ready_project(d.path(), &["a"]);
    let wait = std::time::Duration::from_secs(120);
    m.export_clicked();
    assert!(m.wait_idle(wait));
    let out = m
        .item("g/a.png")
        .and_then(|i| i.job.as_ref())
        .expect("the job")
        .output
        .clone();
    const EDITED: &[u8] = b"edited by hand";
    std::fs::write(&out, EDITED).unwrap();
    m.export_clicked();
    assert!(m.wait_idle(wait));
    assert_eq!(m.export.not_written.len(), 1, "premise: the edit is listed");
    m.export.not_written[0].selected = true;
    m.bottom.open = true;
    m.bottom.tab = sdc_gui::model::bottom::BottomTab::Files;
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    let overwrite = "Overwrite 1 selected file";
    assert!(
        h.query_by_role_and_label(Role::Button, overwrite).is_some(),
        "premise: Textures offers {overwrite}"
    );
    enter_archives(&mut h);
    app_harness::settle(&mut h, 3);
    assert!(
        h.query_by_role_and_label(Role::Button, overwrite).is_none(),
        "{overwrite} is drawn in Archives"
    );
    h.get_by_role_and_label(Role::Button, "Keep this file");
    assert!(h.state().model.export.running.is_none(), "nothing exports");
    assert_eq!(std::fs::read(&out).unwrap(), EDITED, "the edit is kept");
}

/// Note IN12: Archives draws no Review Export button but keeps the reason the footer gives for it.
#[test]
fn archives_keeps_the_review_footer_reason() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened_unchosen(d.path());
    m.open_review();
    let why = m.review_gate().expect_err("premise: Export is gated");
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    let shown = |h: &app_harness::H| {
        let area = support::panel(&h.ctx, "bottom");
        h.query_all_by_label(&why)
            .filter(|n| area.contains_rect(n.rect()))
            .count()
    };
    let before = shown(&h);
    assert!(before >= 1, "premise: Review shows {why:?}");
    enter_archives(&mut h);
    app_harness::settle(&mut h, 3);
    assert_eq!(shown(&h), before, "the reason {why:?} in Archives");
}

#[test]
fn ctrl_s_still_saves_in_archives() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened(d.path());
    m.set_field(
        "landscape/rock01.png",
        "subtype",
        serde_json::json!("diffuse"),
    );
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(m.unsaved());
    let on_disk = project_text(&m);
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    // The key is the way to save here: the header has no Save button.
    assert!(!header_has(&h, "Save"), "no Save button in Archives");
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    app_harness::settle(&mut h, 3);
    assert!(!h.state().model.unsaved());
    assert_ne!(project_text(&h.state().model), on_disk);
}

#[test]
fn opening_a_project_leaves_archives() {
    let wait = |h: &mut app_harness::H| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while h.state().model.picker.busy() {
            assert!(std::time::Instant::now() < end, "the picker never closed");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        app_harness::settle(h, 3);
    };
    let pick_from_palette = |h: &mut app_harness::H| {
        palette_search(h, "Open folder");
        let row = "Open folder…   ";
        let mut rows: Vec<_> = h
            .query_all_by_label_contains(row)
            .filter(|n| {
                n.accesskit_node()
                    .label()
                    .is_some_and(|l| l.starts_with(row))
            })
            .collect();
        assert_eq!(rows.len(), 1, "the palette's Open folder… row");
        rows.pop().unwrap().click();
        h.run_steps(4);
        assert!(h.state().model.nav.palette.is_none());
    };
    let mut h = app_harness::plain_harness(model());
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    // A dismissed picker starts no open.
    let (backend, asked, release) = support::held_picker(None);
    h.state().model.picker.set_backend(backend);
    pick_from_palette(&mut h);
    release.send(()).unwrap();
    wait(&mut h);
    assert_eq!(asked.lock().unwrap().len(), 1);
    assert!(archives_on(&h), "a dismissed picker stays in Archives");
    assert_eq!(h.state().model.root, None);
    // A folder never opened before.
    let dir = tempfile::tempdir().unwrap();
    let (backend, asked, release) = support::held_picker(Some(dir.path().to_owned()));
    h.state().model.picker.set_backend(backend);
    pick_from_palette(&mut h);
    release.send(()).unwrap();
    wait(&mut h);
    assert_eq!(asked.lock().unwrap().len(), 1);
    assert!(!archives_on(&h));
    assert_eq!(h.state().model.root.as_deref(), Some(dir.path()));
    assert!(h
        .query_by_label(sdc_gui::ui::archives::DROP_HEADING)
        .is_none());
    h.get_by_label("Save");
    // An open held while it loads, then cancelled: back to the folder before.
    enter_archives(&mut h);
    let other = tempfile::tempdir().unwrap();
    h.state_mut().model.hold_plan_results = true;
    assert!(h.state_mut().model.request_open(other.path().to_owned()));
    h.run_steps(3);
    assert!(!archives_on(&h), "an open leaves Archives when it starts");
    assert!(h.state().model.can_cancel_open());
    h.state_mut().model.cancel_open();
    h.run_steps(3);
    assert!(!archives_on(&h));
    assert_eq!(h.state().model.root.as_deref(), Some(dir.path()));
}

#[test]
fn the_archives_view_is_not_saved() {
    app_data();
    for meshes in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let m = support::opened(d.path());
        let root = m.root.clone().unwrap();
        let mut h = app_harness::plain_harness(m);
        header::set_meshes_view(&h.ctx, meshes);
        app_harness::settle(&mut h, 3);
        enter_archives(&mut h);
        let ctx = h.ctx.clone();
        h.state_mut()
            .sync_layout_at(&ctx, std::time::Instant::now());
        let layout = h.state().model.settings.layout.clone();
        assert_eq!(layout.meshes_view, meshes);
        let settings = sdc_gui::settings::GuiSettings {
            layout,
            ..Default::default()
        };
        let mut m = AppModel::new(settings, None, support::session());
        m.open_folder(root);
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        let h = app_harness::restored_harness(m);
        assert!(!archives_on(&h), "a restored app is not in Archives");
        assert_eq!(header::meshes_view_active(&h.ctx), meshes);
    }
}

#[test]
fn the_header_fits_three_tabs() {
    use egui::accesskit::Role;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(support::opened(d.path()));
    h.set_size(egui::vec2(640.0, 800.0));
    app_harness::settle(&mut h, 3);
    for archives in [false, true] {
        header::set_archives_view(&h.ctx, archives);
        app_harness::settle(&mut h, 3);
        let panel = support::panel(&h.ctx, "header");
        let tabs: Vec<_> = VIEW_TABS.map(|n| view_tab(&h, n).rect()).into();
        for (name, r) in VIEW_TABS.iter().zip(&tabs) {
            assert!(
                panel.contains_rect(*r) && r.right() <= 640.0,
                "{name} in Archives {archives}: {r:?}"
            );
        }
        for n in h
            .query_all_by_role(Role::Button)
            .chain(h.query_all_by_role(Role::ComboBox))
        {
            let (label, r) = (n.accesskit_node().label().unwrap_or_default(), n.rect());
            if !panel.contains_rect(r) || VIEW_TABS.contains(&label.as_str()) {
                continue;
            }
            for (name, tab) in VIEW_TABS.iter().zip(&tabs) {
                assert!(
                    !tab.shrink(0.5).intersects(r.shrink(0.5)),
                    "in Archives {archives}: {name} {tab:?} overlaps {label} {r:?}"
                );
            }
        }
    }
}

#[test]
fn the_header_hides_export_and_open_in_archives() {
    use egui::accesskit::Role;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(support::opened(d.path()));
    app_harness::settle(&mut h, 3);
    let in_header = |h: &app_harness::H, name: &str| {
        let panel = support::panel(&h.ctx, "header");
        h.query_all_by_label(name)
            .any(|n| panel.contains_rect(n.rect()))
    };
    let export = support::header_export_label(&h);
    let dest = h
        .get_by_label_contains("Export to: ")
        .accesskit_node()
        .label()
        .unwrap();
    let shown = |h: &app_harness::H| {
        [
            support::header_export_action(h) == Some(export.clone()),
            in_header(h, &dest),
            h.query_by_role_and_label(Role::Button, "Open").is_some(),
        ]
    };
    assert_eq!(shown(&h), [true; 3]);
    for back in ["Textures view", "Meshes view"] {
        h.get_by_label(ARCHIVES_VIEW).click();
        app_harness::settle(&mut h, 3);
        assert!(archives_on(&h));
        assert_eq!(shown(&h), [false; 3], "in Archives");
        assert!(!in_header(&h, "Save"), "Save is a project control");
        h.get_by_label(back).click();
        app_harness::settle(&mut h, 3);
        assert_eq!(shown(&h), [true; 3], "back in {back}");
    }
}

#[test]
fn the_header_hides_more_export_options_in_archives() {
    let mut h = app_harness::plain_harness(model());
    app_harness::settle(&mut h, 3);
    let more = |h: &app_harness::H| h.query_by_label("More export options").is_some();
    assert!(more(&h));
    enter_archives(&mut h);
    app_harness::settle(&mut h, 3);
    assert!(!more(&h), "in Archives");
    header::set_archives_view(&h.ctx, false);
    app_harness::settle(&mut h, 3);
    assert!(more(&h), "back in Textures");
}

/// Note RH2: the palette reaches each view and MO2…, wherever the header has it.
#[test]
fn the_palette_opens_the_views_and_mo2() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(support::opened(d.path()));
    app_harness::settle(&mut h, 3);
    let pick = |h: &mut app_harness::H, query: &str| {
        palette_search(h, query);
        h.key_press(Key::Enter);
        app_harness::settle(h, 3);
        assert!(h.state().model.nav.palette.is_none(), "{query}");
    };
    for (query, tab) in [
        ("meshes", "Meshes view"),
        ("archives", ARCHIVES_VIEW),
        ("textures", "Textures view"),
        ("archives", ARCHIVES_VIEW),
    ] {
        pick(&mut h, query);
        assert_eq!(selected_tabs(&h), [tab]);
    }
    palette_search(&mut h, "mo2");
    assert_eq!(palette_rows(&h, "MO2…"), 0, "Archives has no MO2…");
    h.key_press(Key::Escape);
    h.run_steps(2);
    pick(&mut h, "settings");
    assert!(!archives_on(&h), "as the header's Settings…");
    // Wide, and where MO2… sits in the header's overflow menu.
    for width in [1600.0, 1100.0] {
        h.set_size(egui::vec2(width, 800.0));
        app_harness::settle(&mut h, 3);
        assert_eq!(
            h.query_by_label("More header items").is_some(),
            width < 1200.0,
            "premise: {width}"
        );
        pick(&mut h, "mo2");
        assert!(h.query_by_label("Scan a folder…").is_some(), "{width}");
        h.key_press(Key::Escape);
        app_harness::settle(&mut h, 3);
        assert!(h.query_by_label("Scan a folder…").is_none(), "{width}");
    }
}

#[test]
fn the_palette_offers_no_export_in_archives() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(support::opened(d.path()));
    app_harness::settle(&mut h, 3);
    assert!(h.state().model.can_export(), "premise: the project exports");
    palette_search(&mut h, "Export");
    assert_eq!(
        palette_rows(&h, "Export   "),
        1,
        "the palette offers Export"
    );
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert!(h.state().model.nav.palette.is_none());
    enter_archives(&mut h);
    palette_search(&mut h, "Export");
    assert_eq!(palette_rows(&h, "Export   "), 0, "in Archives");
    h.key_press(Key::Escape);
    h.run_steps(2);
    let review = h.state().model.review.is_some();
    let ctx = h.ctx.clone();
    sdc_gui::ui::actions::run("export", &mut h.state_mut().model, &ctx);
    app_harness::settle(&mut h, 3);
    assert!(h.state().model.export.running.is_none());
    assert_eq!(h.state().model.review.is_some(), review);
}

/// Note IL4: in Archives a drop opens only a `.bsa` file (any case), there, even with Meshes (which opens a dropped
/// folder) under it.
#[test]
fn a_drop_in_archives_opens_only_a_bsa_file() {
    use sdc_gui::model::archives::{Browse, PageTab};
    let mut h = app_harness::plain_harness(model());
    header::set_meshes_view(&h.ctx, true);
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    let dir = tempfile::tempdir().unwrap();
    let bsa = dir.path().join("Mod.BSA");
    std::fs::write(&bsa, b"not an archive").unwrap();
    let text = dir.path().join("notes.txt");
    std::fs::write(&text, b"notes").unwrap();
    #[derive(Debug)]
    struct Dropped(std::path::PathBuf);
    impl egui::DroppedFile for Dropped {
        fn path(&self) -> &std::path::Path {
            &self.0
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            std::fs::read(&self.0).map_err(|e| e.to_string())
        }
    }
    // One drop of several paths: a folder and a text file open nothing; with a `.bsa` among them, the `.bsa` opens.
    for paths in [
        vec![dir.path().to_owned(), text.clone()],
        vec![text, bsa.clone()],
    ] {
        for p in paths {
            h.input_mut()
                .dropped_files
                .push(std::sync::Arc::new(Dropped(p)));
        }
        app_harness::settle(&mut h, 3);
        assert_eq!(h.state().model.root, None);
        assert!(archives_on(&h));
        if !matches!(h.state().archives.browse, Browse::Empty) {
            break;
        }
    }
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while h.state().archives.busy() {
        assert!(std::time::Instant::now() < end, "the archive never opened");
        app_harness::settle(&mut h, 1);
    }
    match &h.state().archives.browse {
        Browse::Failed { path, message } => {
            assert_eq!(path, &bsa, "only the .bsa file opens");
            assert_eq!(message, "not a BSA archive");
        }
        _ => panic!("the dropped .bsa was not opened"),
    }

    h.state_mut().archives.set_tab(PageTab::Create);
    app_harness::settle(&mut h, 1);
    let bsa = small_archive(dir.path());
    h.input_mut()
        .dropped_files
        .push(std::sync::Arc::new(Dropped(bsa.clone())));
    app_harness::settle(&mut h, 1);
    step_until(
        &mut h,
        "the archive dropped on Create",
        |a| matches!(&a.archives.browse, Browse::Open(o) if o.archive.path() == bsa),
    );
    assert!(
        matches!(h.state().archives.tab, PageTab::Browse),
        "the dropped archive must be visible in Browse"
    );
}

#[derive(Debug)]
struct DroppedPath(std::path::PathBuf);
impl egui::DroppedFile for DroppedPath {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

fn drop_paths(h: &mut app_harness::H, paths: &[&std::path::Path]) {
    for p in paths {
        h.input_mut()
            .dropped_files
            .push(std::sync::Arc::new(DroppedPath(p.to_path_buf())));
    }
}

/// Notes FS4, JW2: a dialog owns the window in the Meshes view too: a folder dropped under it opens nothing, and the
/// dialog stays. Catches a guard that only the other views ask.
#[test]
fn a_drop_under_a_dialog_opens_nothing_in_the_meshes_view() {
    use sdc_gui::model::Dialog;
    let d = tempfile::tempdir().unwrap();
    let other = support::mod_folder(&d.path().join("other"));
    let mut h = app_harness::plain_harness(support::opened(&d.path().join("project")));
    header::set_meshes_view(&h.ctx, true);
    app_harness::settle(&mut h, 3);
    let root = h.state().model.root.clone();
    assert!(!h.state().model.unsaved(), "premise: no question to ask");
    h.state_mut().model.dialog = Some(Dialog::About);
    app_harness::settle(&mut h, 2);
    drop_paths(&mut h, &[&other]);
    app_harness::settle(&mut h, 2);
    assert_eq!(h.state().model.root, root, "under a dialog");
    assert_eq!(h.state().model.dialog, Some(Dialog::About));
    h.state_mut().model.dialog = None;
    // The palette is a modal that is no `Dialog`.
    palette_search(&mut h, "rock");
    drop_paths(&mut h, &[&other]);
    app_harness::settle(&mut h, 2);
    assert_eq!(h.state().model.root, root, "under the palette");
    assert!(h.state().model.nav.palette.is_some());
    h.key_press(Key::Escape);
    app_harness::settle(&mut h, 3);
    drop_paths(&mut h, &[&other]);
    app_harness::settle(&mut h, 2);
    assert_eq!(h.state().model.root, Some(other), "with nothing open");
}

type Draft = (
    Option<std::path::PathBuf>,
    String,
    Option<std::path::PathBuf>,
    Option<&'static str>,
);

fn draft_of(h: &app_harness::H) -> Draft {
    let a = &h.state().archives;
    let c = &a.create;
    (
        c.input.clone(),
        c.name.clone(),
        c.dest.clone(),
        a.kept_note(c),
    )
}

fn on_create(h: &mut app_harness::H) {
    enter_archives(h);
    h.state_mut()
        .archives
        .set_tab(sdc_gui::model::archives::PageTab::Create);
    app_harness::settle(h, 1);
}

/// A Create tab with `first` chosen and a Name and Destination the person typed over the filled-in ones.
fn edited_create(h: &mut app_harness::H, first: &std::path::Path, dest: &std::path::Path) {
    let a = &mut h.state_mut().archives;
    a.set_create_input(first.to_owned());
    a.create.name = "Typed Name".into();
    a.create.dest = Some(dest.to_owned());
    app_harness::settle(h, 1);
}

fn wait_picker(h: &mut app_harness::H) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while h.state().archives.picker.busy() {
        assert!(std::time::Instant::now() < end, "the picker never closed");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    app_harness::settle(h, 2);
}

fn choose(h: &mut app_harness::H, folder: &std::path::Path) {
    let (backend, _) = support::recording_picker(Some(folder.to_owned()));
    h.state_mut().archives.picker.set_backend(backend);
    h.get_by_label("Choose the folder to pack").click();
    h.run_steps(2);
    wait_picker(h);
}

/// A project harness whose export folder `export` exists, and whose Create tab shows.
fn project_on_create(d: &std::path::Path) -> (app_harness::H, std::path::PathBuf) {
    app_data();
    let m = support::opened(d);
    let export = d.join("export");
    assert_eq!(m.export_folder_chosen().as_deref(), Some(&*export));
    std::fs::create_dir_all(&export).unwrap();
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    on_create(&mut h);
    (h, export)
}

/// Note IN16: a folder dropped while Create shows is the Mod folder; a `.bsa` in the same drop still opens in Browse
/// and leaves the Mod folder alone; a drop in Browse changes nothing; of several folders the first wins.
#[test]
fn a_dropped_folder_on_create_sets_the_mod_folder() {
    use sdc_gui::model::archives::{Browse, PageTab};
    let mut h = app_harness::plain_harness(model());
    app_harness::settle(&mut h, 3);
    on_create(&mut h);
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Sunken Keep");
    let second = dir.path().join("Second Mod");
    std::fs::create_dir_all(folder.join("textures")).unwrap();
    std::fs::create_dir_all(&second).unwrap();
    let notes = dir.path().join("notes.txt");
    std::fs::write(&notes, b"notes").unwrap();
    drop_paths(&mut h, &[&notes, &folder, &second]);
    app_harness::settle(&mut h, 1);
    let (input, name, dest, _) = draft_of(&h);
    assert_eq!(input.as_deref(), Some(&*folder));
    assert!(!name.is_empty());
    assert!(dest.is_some());
    assert_eq!(h.state().archives.tab, PageTab::Create);

    let bsa = small_archive(dir.path());
    drop_paths(&mut h, &[&second, &bsa]);
    app_harness::settle(&mut h, 1);
    step_until(
        &mut h,
        "the archive dropped with a folder",
        |a| matches!(&a.archives.browse, Browse::Open(o) if o.archive.path() == bsa),
    );
    assert_eq!(h.state().archives.tab, PageTab::Browse);
    assert_eq!(h.state().archives.create.input.as_deref(), Some(&*folder));

    drop_paths(&mut h, &[&second]);
    app_harness::settle(&mut h, 1);
    assert_eq!(h.state().archives.create.input.as_deref(), Some(&*folder));
}

/// Review B-04: a folder dropped while the Ctrl+K palette owns the window changes nothing in the Create draft.
#[test]
fn a_folder_dropped_over_the_palette_leaves_the_create_draft() {
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(model());
    app_harness::settle(&mut h, 3);
    on_create(&mut h);
    let first = d.path().join("first mod");
    let typed_dest = d.path().join("typed destination");
    let second = d.path().join("second mod");
    std::fs::create_dir_all(&second).unwrap();
    edited_create(&mut h, &first, &typed_dest);
    h.state_mut()
        .archives
        .create
        .exclude_files
        .push("textures/skip.dds".into());
    app_harness::settle(&mut h, 1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run_steps(3);
    assert!(h.state().model.nav.palette.is_some(), "premise: palette");
    drop_paths(&mut h, &[&second]);
    app_harness::settle(&mut h, 2);
    let a = &h.state().archives.create;
    assert_eq!(a.input.as_deref(), Some(&*first), "the Mod folder changed");
    assert_eq!(a.dest.as_deref(), Some(&*typed_dest));
    assert_eq!(a.exclude_files, ["textures/skip.dds"], "the picks went");
    assert!(h.state().model.nav.palette.is_some(), "the palette closed");
}

/// Note IN16: a drop, the link and Choose… start from the same edited draft and the same folder, and reach the same
/// draft, kept Name and Destination and kept note.
#[test]
fn the_drop_the_link_and_choose_reach_the_same_draft() {
    use sdc_gui::ui::archives::USE_EXPORT;
    let d = tempfile::tempdir().unwrap();
    let (mut link, export) = project_on_create(d.path());
    let first = d.path().join("first mod");
    let typed_dest = d.path().join("typed destination");
    let notes = d.path().join("notes.txt");
    std::fs::write(&notes, b"notes").unwrap();

    edited_create(&mut link, &first, &typed_dest);
    link.get_by_label(USE_EXPORT).click();
    link.run_steps(2);

    let mut drop = app_harness::plain_harness(model());
    app_harness::settle(&mut drop, 3);
    on_create(&mut drop);
    edited_create(&mut drop, &first, &typed_dest);
    drop_paths(&mut drop, &[&notes, &export, &first]);
    app_harness::settle(&mut drop, 1);

    let mut pick = app_harness::plain_harness(model());
    app_harness::settle(&mut pick, 3);
    on_create(&mut pick);
    edited_create(&mut pick, &first, &typed_dest);
    choose(&mut pick, &export);

    let want = draft_of(&pick);
    assert_eq!(want.0.as_deref(), Some(&*export));
    assert_eq!(want.1, "Typed Name", "a typed Name is kept");
    assert_eq!(
        want.2.as_deref(),
        Some(&*typed_dest),
        "a typed Destination is kept"
    );
    assert!(want.3.is_some(), "and the note says so");
    assert_eq!(draft_of(&link), want);
    assert_eq!(draft_of(&drop), want);
}

/// Note IN16: the link is there only with an open project whose own export folder exists.
#[test]
fn the_project_export_link_fills_the_mod_folder() {
    use sdc_gui::ui::archives::USE_EXPORT;
    let link = |h: &app_harness::H| h.query_by_label(USE_EXPORT).is_some();
    let d = tempfile::tempdir().unwrap();

    // No project, but a global export folder that exists: not a mod's, so no link.
    let global = d.path().join("global");
    std::fs::create_dir_all(&global).unwrap();
    app_data();
    let mut settings = support::settings_with_meshes_view();
    settings.export_folder = Some(global);
    let mut h = app_harness::plain_harness(AppModel::new(settings, None, support::session()));
    app_harness::settle(&mut h, 3);
    on_create(&mut h);
    assert!(!link(&h), "no project, no link");

    let p = tempfile::tempdir().unwrap();
    let m = support::opened(p.path());
    let export = p.path().join("export");
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    on_create(&mut h);
    assert!(!link(&h), "the export folder does not exist yet");

    std::fs::create_dir_all(&export).unwrap();
    let tab = |h: &mut app_harness::H, t| h.state_mut().archives.set_tab(t);
    tab(&mut h, sdc_gui::model::archives::PageTab::Browse);
    tab(&mut h, sdc_gui::model::archives::PageTab::Create);
    app_harness::settle(&mut h, 1);
    assert!(link(&h), "an existing export folder offers the link");
    h.get_by_label(USE_EXPORT).click();
    h.run_steps(2);
    assert_eq!(h.state().archives.create.input.as_deref(), Some(&*export));

    {
        let m = &mut h.state_mut().model;
        m.root = None;
        m.sets_doc = None;
    }
    app_harness::settle(&mut h, 2);
    assert!(!link(&h), "a closed project takes its link with it");
}

/// Note IN16: a project file that does not parse leaves the export folder in `gui.toml`, which belongs to no mod.
#[test]
fn a_read_only_project_offers_no_export_link() {
    use sdc_gui::ui::archives::USE_EXPORT;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let global = d.path().join("global");
    std::fs::create_dir_all(&global).unwrap();
    let root = support::mod_folder(d.path());
    std::fs::write(root.join("sdc-project.toml"), "target = [\n").unwrap();
    let settings = sdc_gui::settings::GuiSettings {
        export_folder: Some(global),
        ..sdc_gui::settings::GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, support::session());
    m.open_folder(root);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(m.sets_doc.as_ref().unwrap().read_only(), "premise");
    assert!(m.export_folder_chosen().is_some_and(|f| f.is_dir()));
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    on_create(&mut h);
    assert!(h.query_by_label(USE_EXPORT).is_none());
}

/// Note IN16: an export folder removed while Create stays open changes nothing when the link is used, and the link
/// goes; a window focus regain finds it first.
#[test]
fn a_removed_export_folder_leaves_the_draft_alone() {
    use sdc_gui::ui::archives::USE_EXPORT;
    let d = tempfile::tempdir().unwrap();
    let (mut h, export) = project_on_create(d.path());
    let first = d.path().join("first mod");
    let typed_dest = d.path().join("typed destination");
    edited_create(&mut h, &first, &typed_dest);
    let before = draft_of(&h);
    assert!(h.query_by_label(USE_EXPORT).is_some(), "premise");

    std::fs::remove_dir_all(&export).unwrap();
    h.get_by_label(USE_EXPORT).click();
    h.run_steps(2);
    assert_eq!(draft_of(&h), before);
    assert!(h.query_by_label(USE_EXPORT).is_none());

    std::fs::create_dir_all(&export).unwrap();
    h.state_mut()
        .archives
        .set_tab(sdc_gui::model::archives::PageTab::Browse);
    h.state_mut()
        .archives
        .set_tab(sdc_gui::model::archives::PageTab::Create);
    app_harness::settle(&mut h, 1);
    assert!(h.query_by_label(USE_EXPORT).is_some(), "premise: back");
    std::fs::remove_dir_all(&export).unwrap();
    h.input_mut().focused = false;
    h.run_steps(1);
    let release = hold_folder_look(&mut h);
    h.input_mut().focused = true;
    h.run_steps(2);
    assert!(
        h.query_by_label(USE_EXPORT).is_some(),
        "the recheck waits for the export folder's answer"
    );
    drop(release);
    h.state().model.folder_looks.borrow_mut().settle();
    h.run_steps(2);
    assert!(
        h.query_by_label(USE_EXPORT).is_none(),
        "a focus regain looks again"
    );
}

/// The export folder's looks wait until the sender is dropped, as on a drive that doesn't answer.
fn hold_folder_look(h: &mut app_harness::H) -> std::sync::mpsc::Sender<()> {
    let looks = h.state_mut().model.folder_looks.get_mut();
    looks.settle();
    let (release, held) = std::sync::mpsc::channel();
    let held = std::sync::Mutex::new(held);
    looks.set_look(move |p| {
        let _ = held.lock().unwrap().recv();
        p.metadata().ok().map(|m| m.file_type())
    });
    release
}

/// Note RF: an old file deleted in Explorer leaves the Files tab's list when the window has the focus again.
#[test]
fn a_focus_regain_looks_at_the_old_files_again() {
    use sdc_gui::model::{hot_calls, Hot};
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::ready_project(d.path(), &["a"]);
    support::export_through(&mut m);
    support::idle_long(&mut m);
    let g = m.root.clone().unwrap().join("g");
    let old = m.item("g/a.png").unwrap().job.as_ref().unwrap();
    let old = old.output.clone();
    for map in ["", "_n"] {
        let at = |set: &str| g.join(format!("{set}{map}.png"));
        std::fs::rename(at("a"), at("head")).unwrap();
    }
    m.replan();
    support::idle_long(&mut m);
    support::export_through(&mut m);
    support::idle_long(&mut m);
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    h.get_by_label("Old names (2)");
    std::fs::remove_file(old).unwrap();
    app_harness::settle(&mut h, 3);
    h.get_by_label("Old names (2)");
    h.input_mut().focused = false;
    h.run_steps(1);
    let release = hold_folder_look(&mut h);
    let looked = hot_calls(Hot::OldNameChecks);
    h.input_mut().focused = true;
    app_harness::settle(&mut h, 3);
    assert_eq!(
        hot_calls(Hot::OldNameChecks),
        looked,
        "the old files wait for the export folder's answer"
    );
    h.get_by_label("Old names (2)");
    drop(release);
    h.state().model.folder_looks.borrow_mut().settle();
    app_harness::settle(&mut h, 3);
    assert_eq!(hot_calls(Hot::OldNameChecks), looked + 1, "once");
    h.get_by_label("Old names (1)");
}

/// Note ST1: Archives rechecks the destination of the project that is open, not the one it held before the switch.
#[test]
fn a_return_right_after_a_switch_rechecks_no_old_destination() {
    use sdc_gui::model::{hot_calls, Hot};
    app_data();
    let d = tempfile::tempdir().unwrap();
    let m = support::opened(&d.path().join("a"));
    assert!(m.export_folder_chosen().is_some());
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    h.input_mut().focused = false;
    h.run_steps(1);
    let other = d.path().join("b");
    std::fs::create_dir(&other).unwrap();
    h.state_mut().model.open_folder(other);
    assert!(h.state().model.export_folder_chosen().is_none());
    let asked = hot_calls(Hot::ExportDirChecks);
    h.input_mut().focused = true;
    app_harness::settle(&mut h, 3);
    assert_eq!(hot_calls(Hot::ExportDirChecks), asked);
}

/// Note ST1: a return to the window reads no source file on the window's thread, and marks what changed once the
/// look has answered.
#[test]
fn a_focus_regain_looks_at_the_sources_off_the_window_thread() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let m = support::ready_project(d.path(), &["a"]);
    let source = m.item("g/a.png").unwrap().input.clone();
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    let mut bytes = std::fs::read(&source).unwrap();
    bytes.push(0);
    std::fs::write(&source, bytes).unwrap();
    h.input_mut().focused = false;
    h.run_steps(1);
    let before = sdc_gui::model::source_reads();
    h.input_mut().focused = true;
    h.step();
    assert_eq!(sdc_gui::model::source_reads(), before);
    step_until(&mut h, "the mark", |a| a.model.changed_on_disk_count() == 1);
}

/// Note IN16: while a Choose… dialog is open a drop and the link do nothing, so its answer is not undone by them
/// and does not undo them.
#[test]
fn a_dropped_folder_and_the_link_wait_for_a_held_picker() {
    use sdc_gui::model::picker::{PickerBackend, PickerSpec};
    use sdc_gui::ui::archives::USE_EXPORT;
    struct Held(
        std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
        std::path::PathBuf,
    );
    impl PickerBackend for Held {
        fn pick(&self, _: &PickerSpec) -> Option<std::path::PathBuf> {
            let _ = self.0.lock().unwrap().recv();
            Some(self.1.clone())
        }
    }
    let d = tempfile::tempdir().unwrap();
    let (mut h, _export) = project_on_create(d.path());
    let answer = d.path().join("answer");
    let dropped = d.path().join("dropped");
    std::fs::create_dir_all(&answer).unwrap();
    std::fs::create_dir_all(&dropped).unwrap();
    let (release, gate) = std::sync::mpsc::channel();
    h.state_mut()
        .archives
        .picker
        .set_backend(std::sync::Arc::new(Held(
            std::sync::Mutex::new(gate),
            answer.clone(),
        )));
    h.get_by_label("Choose the folder to pack").click();
    h.run_steps(2);
    assert!(
        h.state().archives.picker.busy(),
        "premise: the dialog is open"
    );

    drop_paths(&mut h, &[&dropped]);
    h.run_steps(2);
    assert!(
        h.get_by_label(USE_EXPORT).accesskit_node().is_disabled(),
        "the link is off while the dialog is open"
    );
    h.get_by_label(USE_EXPORT).click();
    h.run_steps(2);
    assert_eq!(h.state().archives.create.input, None, "held: nothing set");

    release.send(()).unwrap();
    wait_picker(&mut h);
    assert_eq!(
        h.state().archives.create.input.as_deref(),
        Some(&*answer),
        "the answer applies"
    );
}

/// Note IN16: between the dialog closing and Archives taking its answer, a dropped folder is a later choice than
/// that answer, so the drop wins and the old answer is discarded.
#[test]
fn a_drop_after_the_dialog_closed_beats_the_undrained_answer() {
    use sdc_gui::model::picker::{PickerBackend, PickerSpec};
    struct Held(
        std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
        std::path::PathBuf,
    );
    impl PickerBackend for Held {
        fn pick(&self, _: &PickerSpec) -> Option<std::path::PathBuf> {
            let _ = self.0.lock().unwrap().recv();
            Some(self.1.clone())
        }
    }
    let d = tempfile::tempdir().unwrap();
    let (mut h, _export) = project_on_create(d.path());
    let answer = d.path().join("answer");
    let dropped = d.path().join("dropped");
    std::fs::create_dir_all(&answer).unwrap();
    std::fs::create_dir_all(&dropped).unwrap();
    let (release, gate) = std::sync::mpsc::channel();
    h.state_mut()
        .archives
        .picker
        .set_backend(std::sync::Arc::new(Held(
            std::sync::Mutex::new(gate),
            answer.clone(),
        )));
    h.get_by_label("Choose the folder to pack").click();
    h.run_steps(2);
    assert!(h.state().archives.picker.busy(), "premise: dialog open");

    release.send(()).unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while h.state().archives.picker.busy() {
        assert!(std::time::Instant::now() < end, "the picker never closed");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        h.state().archives.create.input,
        None,
        "premise: the answer is queued, not yet taken"
    );
    drop_paths(&mut h, &[&dropped]);
    app_harness::settle(&mut h, 3);
    assert_eq!(
        h.state().archives.create.input.as_deref(),
        Some(&*dropped),
        "the later drop stands"
    );
}

/// Note IN16, the link as the drop: a click on **Use the open project's export folder** after the dialog closed and
/// before its answer was taken stands, and the old answer is discarded.
#[test]
fn the_link_after_the_dialog_closed_beats_the_undrained_answer() {
    use sdc_gui::model::picker::{PickerBackend, PickerSpec};
    use sdc_gui::ui::archives::USE_EXPORT;
    struct Held(
        std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
        std::path::PathBuf,
    );
    impl PickerBackend for Held {
        fn pick(&self, _: &PickerSpec) -> Option<std::path::PathBuf> {
            let _ = self.0.lock().unwrap().recv();
            Some(self.1.clone())
        }
    }
    let d = tempfile::tempdir().unwrap();
    let (mut h, export) = project_on_create(d.path());
    let answer = d.path().join("answer");
    std::fs::create_dir_all(&answer).unwrap();
    let (release, gate) = std::sync::mpsc::channel();
    h.state_mut()
        .archives
        .picker
        .set_backend(std::sync::Arc::new(Held(
            std::sync::Mutex::new(gate),
            answer,
        )));
    h.get_by_label("Choose the folder to pack").click();
    h.run_steps(2);
    assert!(h.state().archives.picker.busy(), "premise: dialog open");
    release.send(()).unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while h.state().archives.picker.busy() {
        assert!(std::time::Instant::now() < end, "the picker never closed");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.get_by_label(USE_EXPORT).click();
    app_harness::settle(&mut h, 3);
    assert_eq!(
        h.state().archives.create.input.as_deref(),
        Some(&*export),
        "the later link stands"
    );
}

/// Guard for the Archives redesign: a `.bsa` dropped in Archives opens in Browse and leaves an unsaved project open.
#[test]
fn a_dropped_archive_keeps_a_dirty_project_open() {
    use sdc_gui::model::archives::{Browse, PageTab};
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened(d.path());
    m.set_field(
        "landscape/rock01.png",
        "subtype",
        serde_json::json!("diffuse"),
    );
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(m.is_dirty(), "premise: the project has an unsaved edit");
    let root = m.root.clone();
    assert!(root.is_some(), "premise: a project is open");
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    let a = tempfile::tempdir().unwrap();
    let bsa = small_archive(a.path());
    #[derive(Debug)]
    struct Dropped(std::path::PathBuf);
    impl egui::DroppedFile for Dropped {
        fn path(&self) -> &std::path::Path {
            &self.0
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            std::fs::read(&self.0).map_err(|e| e.to_string())
        }
    }
    h.input_mut()
        .dropped_files
        .push(std::sync::Arc::new(Dropped(bsa.clone())));
    app_harness::settle(&mut h, 1);
    step_until(
        &mut h,
        "the dropped archive",
        |a| matches!(&a.archives.browse, Browse::Open(o) if o.archive.path() == bsa),
    );
    assert_eq!(h.state().archives.tab, PageTab::Browse);
    assert_eq!(h.state().model.root, root, "the project stays open");
    assert!(h.state().model.is_dirty(), "and keeps its unsaved edit");
    assert!(archives_on(&h));
}

/// Note FC8 in Archives: Ctrl+S with the file filter focused saves the project, and the filter keeps its text.
#[test]
fn ctrl_s_in_the_filter_saves_the_project() {
    use bsa_fixture::{build, compressible, noise, Rec};
    use sdc_gui::model::archives::Browse;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened(d.path());
    m.set_field(
        "landscape/rock01.png",
        "subtype",
        serde_json::json!("diffuse"),
    );
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(m.unsaved());
    let on_disk = project_text(&m);
    let a = tempfile::tempdir().unwrap();
    let bsa = a.path().join("t.bsa");
    let (big, small) = (compressible(300, 1), noise(50, 2));
    let recs = [
        Rec {
            folder: b"textures",
            file: b"a.dds",
            data: &big,
            lz4: true,
        },
        Rec {
            folder: b"textures",
            file: b"b.dds",
            data: &small,
            lz4: false,
        },
    ];
    std::fs::write(&bsa, build(&recs, true, false, 0x2)).unwrap();
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    h.state_mut().archives.open(bsa);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !matches!(&h.state().archives.browse, Browse::Open(o) if o.sizes_done) {
        assert!(std::time::Instant::now() < end, "the archive never opened");
        app_harness::settle(&mut h, 1);
    }
    let name = sdc_gui::ui::archives::FILTER_NAME;
    support::widget(&h, egui::accesskit::Role::TextInput, name).focus();
    app_harness::settle(&mut h, 2);
    support::widget(&h, egui::accesskit::Role::TextInput, name).type_text("a.d");
    app_harness::settle(&mut h, 2);
    assert!(support::widget(&h, egui::accesskit::Role::TextInput, name).is_focused());
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    app_harness::settle(&mut h, 3);
    assert!(!h.state().model.unsaved());
    assert_ne!(project_text(&h.state().model), on_disk);
    assert!(archives_on(&h));
    match &h.state().archives.browse {
        Browse::Open(o) => assert_eq!(o.filter, "a.d"),
        _ => panic!("the archive is no longer open"),
    }
    assert_eq!(
        support::widget(&h, egui::accesskit::Role::TextInput, name)
            .value()
            .as_deref(),
        Some("a.d")
    );
}

/// Note IK9: a running Pack keeps frames coming (`SdcApp::ui` polls the job and schedules the repaint), so its result
/// lands with no input; once it is done, Pack asks for none. Twelve 100 KiB payloads, not real DDS.
#[test]
fn running_pack_keeps_frames_coming() {
    use sdc_gui::model::PackState;
    use std::time::{Duration, Instant};
    app_data();
    let d = tempfile::tempdir().unwrap();
    let input = d.path().join("Mod");
    for i in 0..12u64 {
        let p = input.join(format!(r"textures\l\{i:02}.dds"));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let mut x = i.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let bytes: Vec<u8> = (0..102_400)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect();
        std::fs::write(p, bytes).unwrap();
    }
    let settings = sdc_gui::settings::GuiSettings {
        export_folder: Some(input),
        ..Default::default()
    };
    let mut h = app_harness::plain_harness(AppModel::new(settings, None, support::session()));
    // Nothing else is pending before the pack starts.
    app_harness::quiet(&mut h);
    let poll = Duration::from_millis(50);
    let delay =
        |h: &app_harness::H| h.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    // The idle app asks for no frame at all.
    h.run_steps(1);
    assert_eq!(delay(&h), Duration::MAX, "premise: idle before the pack");
    let (release, hold) = std::sync::mpsc::channel::<()>();
    {
        let m = &mut h.state_mut().model;
        m.open_pack_dialog();
        m.pack.draft.dest = d.path().join("out");
        m.pack.draft.name = "X".into();
        m.pack.hold_after_first_file = Some(hold);
        m.start_pack();
    }
    let end = Instant::now() + Duration::from_secs(30);
    while !matches!(h.state().model.pack_state(), PackState::Running { progress, .. } if progress.files_done == 1)
    {
        assert!(Instant::now() < end, "no first progress within 30 s");
        std::thread::sleep(Duration::from_millis(10));
        h.run_steps(1);
    }
    // The dialog's fade and its new widgets settle; the held job is the only thing left running.
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(20));
        h.run_steps(1);
    }
    assert!(h.state().model.pack.running());
    assert!(
        delay(&h) <= poll,
        "a held Pack asks for no frame: {:?}",
        delay(&h)
    );
    drop(release);
    // From here on, only the frames the app asks for.
    let end = Instant::now() + Duration::from_secs(30);
    while !matches!(h.state().model.pack_state(), PackState::Done(_)) {
        let wait = delay(&h);
        assert!(wait <= poll, "a running Pack asks for no frame: {wait:?}");
        assert!(Instant::now() < end, "the pack did not end within 30 s");
        std::thread::sleep(wait);
        h.run_steps(1);
    }
    assert!(
        matches!(h.state().model.pack_state(), PackState::Done(Ok(_))),
        "{:?}",
        h.state().model.pack_state()
    );
    for _ in 0..10 {
        h.run_steps(1);
    }
    // Idle again, as before the pack: no slower repaint left behind either.
    assert_eq!(
        delay(&h),
        Duration::MAX,
        "a finished Pack still asks for frames"
    );
}

// ---- Note NW1: Pack releases the archive the Archives page holds in its destination ----

/// An export folder of twelve 100 KiB payloads (not real DDS) whose bytes follow `seed`.
fn pack_input(dir: &std::path::Path, seed: u64) -> std::path::PathBuf {
    let input = dir.join("Mod");
    for i in 0..12u64 {
        let p = input.join(format!(r"textures\l\{i:02}.dds"));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let mut x = (i + seed * 100).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let bytes: Vec<u8> = (0..102_400)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect();
        std::fs::write(p, bytes).unwrap();
    }
    input
}

fn pack_harness(input: std::path::PathBuf) -> app_harness::H {
    app_data();
    let settings = sdc_gui::settings::GuiSettings {
        export_folder: Some(input),
        ..Default::default()
    };
    let mut h = app_harness::plain_harness(AppModel::new(settings, None, support::session()));
    app_harness::quiet(&mut h);
    h
}

/// The dialog's Pack click, as a user makes it, to `dest` under `name`; returns the finished state.
fn click_pack(h: &mut app_harness::H, dest: &std::path::Path, name: &str) -> Result<(), String> {
    press_pack(h, dest, name);
    pack_done(h)
}

/// The click of `click_pack`, queued for the next frame.
fn press_pack(h: &mut app_harness::H, dest: &std::path::Path, name: &str) {
    {
        let m = &mut h.state_mut().model;
        m.close_pack_result();
        m.open_pack_dialog();
        m.pack.draft.dest = dest.to_path_buf();
        m.pack.draft.name = name.into();
    }
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Pack")
        .click();
}

/// The state of a clicked pack once it has finished.
fn pack_done(h: &mut app_harness::H) -> Result<(), String> {
    use sdc_gui::model::PackState;
    step_until(h, "the pack or its question", |a| {
        !a.model.pack.running() && !matches!(a.model.pack_state(), PackState::Editing)
    });
    if matches!(h.state().model.pack_state(), PackState::Asking(_)) {
        h.run_steps(1);
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Replace 1 archive")
            .click();
        h.run_steps(1);
        step_until(h, "the pack", |a| {
            matches!(a.model.pack_state(), PackState::Done(_))
        });
    }
    match h.state().model.pack_state() {
        PackState::Done(Ok(_)) => Ok(()),
        other => Err(format!("{other:?}")),
    }
}

fn only_bsa(dir: &std::path::Path) -> std::path::PathBuf {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "bsa"))
        .collect();
    assert_eq!(v.len(), 1, "premise: one archive in {dir:?}: {v:?}");
    v.remove(0)
}

fn open_in_browse(h: &mut app_harness::H, path: std::path::PathBuf) {
    use sdc_gui::model::archives::Browse;
    h.state_mut().archives.open(path.clone());
    step_until(
        h,
        "the archive",
        |a| matches!(&a.archives.browse, Browse::Open(o) if o.archive.path() == path.as_path()),
    );
}

/// A second pack over the first's archive: Ok, and the file really was replaced.
#[cfg(windows)]
fn pack_again_replaces(h: &mut app_harness::H, dest: &std::path::Path, bsa: &std::path::Path) {
    let before = std::fs::read(bsa).unwrap();
    click_pack(h, dest, "Mod").unwrap();
    assert_ne!(
        std::fs::read(bsa).unwrap(),
        before,
        "the archive was replaced"
    );
}

#[cfg(windows)]
#[test]
fn pack_releases_archive_open_in_destination() {
    let d = tempfile::tempdir().unwrap();
    let input = pack_input(d.path(), 1);
    let dest = d.path().join("out");
    let mut h = pack_harness(input);
    click_pack(&mut h, &dest, "Mod").unwrap();
    let bsa = only_bsa(&dest);
    open_in_browse(&mut h, bsa.clone());
    pack_input(d.path(), 2);
    pack_again_replaces(&mut h, &dest, &bsa);
    assert!(matches!(
        h.state().archives.browse,
        sdc_gui::model::archives::Browse::Empty
    ));
}

#[cfg(windows)]
#[test]
fn pack_releases_extract_result_archive() {
    use sdc_gui::model::archives::Job;
    let d = tempfile::tempdir().unwrap();
    let input = pack_input(d.path(), 1);
    let (dest, other) = (d.path().join("out"), d.path().join("other"));
    let mut h = pack_harness(input);
    click_pack(&mut h, &dest, "Mod").unwrap();
    click_pack(&mut h, &other, "Mod").unwrap();
    let bsa = only_bsa(&dest);
    open_in_browse(&mut h, bsa.clone());
    let a = &mut h.state_mut().archives;
    a.extract_dest = Some(d.path().join("extracted"));
    a.request_extract(vfs::archive::Scope::All);
    step_until(&mut h, "the extract", |a| {
        matches!(a.archives.job, Job::Extracted { .. })
    });
    // Browse moves to the other folder's archive; only the extract result holds the destination's.
    open_in_browse(&mut h, only_bsa(&other));
    pack_input(d.path(), 2);
    pack_again_replaces(&mut h, &dest, &bsa);
    assert!(matches!(h.state().archives.job, Job::Idle));
}

#[cfg(windows)]
#[test]
fn pack_leaves_an_archive_open_in_another_folder() {
    use sdc_gui::model::archives::Browse;
    let d = tempfile::tempdir().unwrap();
    let input = pack_input(d.path(), 1);
    let (dest, other) = (d.path().join("out"), d.path().join("other"));
    let mut h = pack_harness(input);
    click_pack(&mut h, &other, "Mod").unwrap();
    let kept = only_bsa(&other);
    open_in_browse(&mut h, kept.clone());
    click_pack(&mut h, &dest, "Mod").unwrap();
    assert!(
        matches!(&h.state().archives.browse, Browse::Open(o) if o.archive.path() == kept.as_path()),
        "the other folder's archive stays open"
    );
}

/// An archive still opening when Pack is clicked is stopped and joined before the swap. Its worker is held, with the
/// archive open, until the click tells it to stop, so Browse never gets past Opening.
#[cfg(windows)]
#[test]
fn pack_releases_an_archive_still_opening() {
    use sdc_gui::model::archives::Browse;
    let d = tempfile::tempdir().unwrap();
    let input = pack_input(d.path(), 1);
    let dest = d.path().join("out");
    let mut h = pack_harness(input);
    click_pack(&mut h, &dest, "Mod").unwrap();
    let bsa = only_bsa(&dest);
    let (hold, held) = std::sync::mpsc::channel();
    h.state_mut().archives.hold_messages.push_back(held);
    h.state_mut().archives.open(bsa.clone());
    pack_input(d.path(), 2);
    let before = std::fs::read(&bsa).unwrap();
    press_pack(&mut h, &dest, "Mod");
    assert!(
        matches!(h.state().archives.browse, Browse::Opening(_)),
        "guard: still opening at the click"
    );
    // The click tells the worker to stop and then joins it, so another thread ends the hold once it has.
    let told = h.state().archives.open_stop_flag();
    let release = std::thread::spawn(move || {
        while !told.load(std::sync::atomic::Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        drop(hold);
    });
    h.run_steps(1);
    assert!(
        matches!(h.state().archives.browse, Browse::Empty),
        "the click released the opening archive"
    );
    release.join().unwrap();
    pack_done(&mut h).unwrap();
    assert_ne!(
        std::fs::read(&bsa).unwrap(),
        before,
        "the archive was replaced"
    );
}

/// A click the edited draft refuses releases nothing, and a later valid draft does not start by itself.
#[cfg(windows)]
#[test]
fn a_refused_pack_click_releases_nothing_and_leaves_no_request() {
    use sdc_gui::model::archives::{Browse, Job};
    use sdc_gui::model::PackState;
    let d = tempfile::tempdir().unwrap();
    let input = pack_input(d.path(), 1);
    let dest = d.path().join("out");
    let mut h = pack_harness(input);
    click_pack(&mut h, &dest, "Mod").unwrap();
    let bsa = only_bsa(&dest);
    open_in_browse(&mut h, bsa.clone());
    let a = &mut h.state_mut().archives;
    a.extract_dest = Some(d.path().join("extracted"));
    a.request_extract(vfs::archive::Scope::All);
    step_until(&mut h, "the extract", |a| {
        matches!(a.archives.job, Job::Extracted { .. })
    });
    {
        let m = &mut h.state_mut().model;
        m.close_pack_result();
        m.open_pack_dialog();
        m.pack.draft.dest = dest.clone();
        m.pack.draft.name.clear();
        assert!(m.pack.draft.problem().is_some(), "premise: refused");
        m.pack_clicked();
    }
    h.run_steps(4);
    let kept = |h: &app_harness::H| {
        matches!(&h.state().archives.browse, Browse::Open(o) if o.archive.path() == bsa.as_path())
            && matches!(h.state().archives.job, Job::Extracted { .. })
    };
    assert!(kept(&h), "a refused click released the page");
    assert!(matches!(h.state().model.pack_state(), PackState::Editing));
    h.state_mut().model.pack.draft.name = "Mod".into();
    h.run_steps(4);
    assert!(matches!(h.state().model.pack_state(), PackState::Editing));
    assert!(kept(&h), "a later valid draft started by itself");
}

/// Guard: each view draws the dialog, and the click starts Pack from any of them, in the click's own frame.
#[test]
fn pack_click_starts_pack_from_each_view() {
    for view in ["textures", "archives", "meshes"] {
        let d = tempfile::tempdir().unwrap();
        let input = pack_input(d.path(), 1);
        let mut h = pack_harness(input);
        match view {
            "archives" => enter_archives(&mut h),
            "meshes" => {
                header::set_meshes_view(&h.ctx, true);
                app_harness::settle(&mut h, 3);
            }
            _ => {}
        }
        {
            let m = &mut h.state_mut().model;
            m.open_pack_dialog();
            m.pack.draft.dest = d.path().join("out");
            m.pack.draft.name = "Mod".into();
        }
        h.run_steps(2);
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Pack")
            .click();
        h.run_steps(1);
        assert!(
            !matches!(
                h.state().model.pack_state(),
                sdc_gui::model::PackState::Editing
            ),
            "{view}: Pack did not start in the click's frame"
        );
        step_until(&mut h, "the pack", |a| {
            matches!(a.model.pack_state(), sdc_gui::model::PackState::Done(_))
        });
    }
}

// ---- Note IL4: extract from the Archives view (Task B3) ----

const LONG_FOLDER: &str = r"D:\Modding\Staging\runneradmin\AppData\Local\Temp\a rather long folder name number 0\a rather long folder name number 1\mods\Landscape textures at full resolution";

/// Five small files under `meshes`, in `dir\small.bsa`.
fn small_archive(dir: &std::path::Path) -> std::path::PathBuf {
    use bsa_fixture::{build, noise, Rec};
    let data: Vec<Vec<u8>> = (0..5).map(|i| noise(100 + i, i as u64)).collect();
    let names: Vec<String> = (0..5).map(|i| format!("f{i}.nif")).collect();
    let recs: Vec<Rec> = names
        .iter()
        .zip(&data)
        .map(|(n, d)| Rec {
            folder: b"meshes",
            file: n.as_bytes(),
            data: d,
            lz4: false,
        })
        .collect();
    let p = dir.join("small.bsa");
    std::fs::write(&p, build(&recs, false, false, 0x1)).unwrap();
    p
}

/// Steps frames (with real time between them) until `done` holds, at most 30 s.
fn step_until(h: &mut app_harness::H, what: &str, done: impl Fn(&sdc_gui::app::SdcApp) -> bool) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !done(h.state()) {
        assert!(std::time::Instant::now() < end, "{what} within 30 s");
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.run_steps(1);
    }
}

/// Archives shown with `path` open and every size in.
fn archive_open(h: &mut app_harness::H, path: std::path::PathBuf) {
    use sdc_gui::model::archives::Browse;
    enter_archives(h);
    h.state_mut().archives.open(path);
    step_until(
        h,
        "the archive",
        |a| matches!(&a.archives.browse, Browse::Open(o) if o.sizes_done),
    );
}

/// Extract all into `dest`, held after its first count (its only batch is written by then); the returned sender lets
/// it finish.
fn held_extract(h: &mut app_harness::H, dest: std::path::PathBuf) -> std::sync::mpsc::Sender<()> {
    use sdc_gui::model::archives::Job;
    let (release, hold) = std::sync::mpsc::channel();
    let a = &mut h.state_mut().archives;
    a.hold_after_first_file = Some(hold);
    a.extract_dest = Some(dest);
    a.request_extract(vfs::archive::Scope::All);
    step_until(
        h,
        "the first count",
        |a| matches!(&a.archives.job, Job::Extracting { progress, .. } if progress.files_done > 0),
    );
    release
}

fn close_event(h: &mut app_harness::H) {
    h.input_mut()
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
}

fn sent(h: &app_harness::H, what: fn(&ViewportCommand) -> bool) -> bool {
    viewport_commands(h).iter().any(what)
}

fn is_close(c: &ViewportCommand) -> bool {
    matches!(c, ViewportCommand::Close)
}

fn is_cancel_close(c: &ViewportCommand) -> bool {
    matches!(c, ViewportCommand::CancelClose)
}

/// How many `CancelClose` commands `cmds` holds: one close event is cancelled exactly once (review r1 finding 4).
fn cancels(cmds: &[ViewportCommand]) -> usize {
    cmds.iter().filter(|c| is_cancel_close(c)).count()
}

/// The root input of a close asked while the window is minimized (from the taskbar).
fn minimized_close() -> egui::RawInput {
    let mut raw = egui::RawInput::default();
    raw.viewports.insert(
        egui::ViewportId::ROOT,
        egui::ViewportInfo {
            minimized: Some(true),
            events: vec![egui::ViewportEvent::Close],
            ..Default::default()
        },
    );
    raw
}

/// The root viewport's commands from a logic-only pass.
fn root_commands(out: &egui::LogicOutput) -> Vec<ViewportCommand> {
    out.viewport_commands
        .get(&egui::ViewportId::ROOT)
        .cloned()
        .unwrap_or_default()
}

/// Note IQ4: with no archive job, a close asked while minimized goes through the ordinary close in the logic-only pass;
/// an unsaved edit holds it and asks, and the window comes back so the question can be answered (ruling C2). A close
/// asked from the shown window restores nothing.
#[test]
fn a_minimized_close_with_an_unsaved_edit_asks_first() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened(&d.path().join("project"));
    m.set_field(
        "landscape/rock01.png",
        "subtype",
        serde_json::json!("diffuse"),
    );
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(m.unsaved(), "premise");
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    assert!(!h.state().archives.job_running(), "premise: no archive job");
    let root = root_commands(&app_harness::logic_only(&mut h, &minimized_close()));
    assert_eq!(
        cancels(&root),
        1,
        "the unsaved edit holds the close once: {root:?}"
    );
    assert!(
        root.contains(&ViewportCommand::Minimized(false)),
        "a held close restores the minimized window: {root:?}"
    );
    assert_eq!(
        h.state().model.dialog,
        Some(sdc_gui::model::Dialog::CloseUnsaved)
    );
    close_event(&mut h);
    h.run_steps(1);
    assert_eq!(
        cancels(viewport_commands(&h)),
        1,
        "the shown window's close is held once"
    );
    assert!(
        !sent(&h, |c| matches!(c, ViewportCommand::Minimized(_))),
        "a shown window is not restored"
    );
}

/// Note SH7: a lost device during a job leaves a mark, which the next open of the folder says once and removes. The
/// lost device itself ends the process, so the test calls what runs before that.
#[test]
fn a_job_cut_by_a_lost_device_is_said_at_the_next_open() {
    use engine::api::{BatchSummary, CancelToken};
    app_data();
    let d = tempfile::tempdir().unwrap();
    let m = support::ready_project(d.path(), &["a"]);
    let root = m.root.clone().unwrap();
    let mark = root.join("sdc.toml.recovery.cut");
    let mut h = app_harness::plain_harness(m);
    assert_eq!(h.state_mut().mark_cut_job(), None);
    assert!(!mark.exists(), "no job, no mark");
    // A result already queued: the job ended.
    let m = &mut h.state_mut().model;
    m.export.running = Some(CancelToken::default());
    m.queue_export_done(Ok(BatchSummary::default()));
    assert_eq!(h.state_mut().mark_cut_job(), None);
    assert!(!mark.exists(), "a queued result, no mark");
    // An export whose result is taken but whose NIF writes wait for a frame has not ended.
    h.state_mut().model.owe_nif_writes();
    let said = h.state_mut().mark_cut_job().expect("the NIFs are owed");
    assert!(said.contains("an export"), "{said}");
    std::fs::remove_file(&mark).unwrap();
    assert!(h.state_mut().model.take_nif_export_due());
    // An older mark of ours is replaced.
    std::fs::write(
        &mark,
        "The graphics device was lost during Pack, which may have been interrupted: check its output.",
    )
    .unwrap();
    h.state_mut().model.export.running = Some(CancelToken::default());
    let said = h.state_mut().mark_cut_job().expect("said for the dialog");
    assert!(
        said.contains("an export") && !said.contains("Pack"),
        "{said}"
    );
    assert_eq!(std::fs::read_to_string(&mark).unwrap(), said);
    h.state_mut().model.export.running = None;
    for told in [true, false] {
        let mut next = AppModel::new(Default::default(), None, support::session());
        next.open_folder(root.clone());
        support::idle(&mut next);
        let shown = next.messages.entries().any(|e| e.text == said);
        assert_eq!(shown, told);
        assert!(!mark.exists(), "the mark is taken");
    }
    // With no project open there is no mark; the dialog alone says it.
    let mut h =
        app_harness::plain_harness(AppModel::new(Default::default(), None, support::session()));
    h.state_mut().model.export.running = Some(CancelToken::default());
    assert!(h.state_mut().mark_cut_job().is_some());
}
/// Note SH7: a texture export through Review owes no NIF write, so its queued result ends it.
#[test]
fn a_finished_review_export_without_nifs_is_not_said_to_be_cut() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let m = support::ready_project(d.path(), &["a"]);
    let mut h = app_harness::plain_harness(m);
    let m = &mut h.state_mut().model;
    m.open_review();
    support::idle(m);
    m.export_from_review();
    assert!(m.export.running.is_some(), "premise: the export runs");
    assert!(m.wait_export_done_queued(Duration::from_secs(60)));
    assert_eq!(h.state_mut().mark_cut_job(), None);
}

/// Note SH7: what runs before a lost device ends the app takes a job's result and opens nothing: a folder picked just
/// before would have its warnings said in a window that is never drawn.
#[test]
fn a_lost_device_opens_no_picked_folder() {
    use sdc_gui::model::picker::{PickerPurpose, PickerSpec};
    app_data();
    let d = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let elsewhere = support::ready_project(other.path(), &["b"]).root.unwrap();
    let m = support::ready_project(d.path(), &["a"]);
    let root = m.root.clone();
    let mut h = app_harness::plain_harness(m);
    let ctx = h.ctx.clone();
    let m = &mut h.state_mut().model;
    let (backend, _) = support::recording_picker(Some(elsewhere));
    m.picker.set_backend(backend);
    assert!(m
        .picker
        .request(&ctx, PickerPurpose::OpenFolder, None, PickerSpec::folder()));
    let end = Instant::now() + Duration::from_secs(60);
    while m.picker.busy() {
        assert!(Instant::now() < end, "the dialog never closed");
        std::thread::sleep(Duration::from_millis(5));
    }
    h.state_mut().mark_cut_job();
    assert_eq!(h.state().model.root, root);
    // The Archives view's pick is taken by its own poll.
    let (backend, _) = support::recording_picker(Some(d.path().to_path_buf()));
    let picker = &h.state().archives.picker;
    picker.set_backend(backend);
    assert!(picker.request(
        &ctx,
        PickerPurpose::ArchiveExtractFolder,
        None,
        PickerSpec::folder()
    ));
    while picker.busy() {
        assert!(Instant::now() < end, "the dialog never closed");
        std::thread::sleep(Duration::from_millis(5));
    }
    h.state_mut().mark_cut_job();
    assert_eq!(h.state().archives.extract_dest, None);
}

/// Note RN3: an edited user preset and an untouched duplicate are asked about; Enter, Esc and **Keep open** keep the
/// edit.
#[test]
fn a_close_with_an_unsaved_preset_asks_first() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    std::fs::write(
        d.path().join("mine.toml"),
        "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\ntarget = \"cs\"\n",
    )
    .unwrap();
    let mut m = AppModel::new(Default::default(), None, support::session());
    m.user_presets = Some(d.path().to_path_buf());
    let mut h = app_harness::plain_harness(m);
    let pm = h.state_mut().model.presets_model();
    pm.select("mine");
    let draft = pm.draft.as_mut().expect("loaded");
    draft.table.insert("version".into(), "2.0.0".into());
    let version = |h: &mut app_harness::H| {
        let pm = h.state_mut().model.presets_model();
        let v = pm.draft.as_ref().and_then(|d| d.table.get("version"));
        v.and_then(|v| v.as_str()).map(str::to_string)
    };
    for keep in [Some(Key::Enter), Some(Key::Escape), None] {
        assert_eq!(cancels(&close_pass(&mut h, false)), 1, "{keep:?}: held");
        h.run_steps(2);
        h.get_by_label("Preset not saved");
        match keep {
            Some(key) => h.key_press(key),
            None => h.get_by_label("Keep open").click(),
        }
        h.run_steps(3);
        assert_eq!(h.state().model.dialog, None, "{keep:?}");
        assert_eq!(version(&mut h).as_deref(), Some("2.0.0"), "{keep:?}");
    }
    close_pass(&mut h, false);
    h.run_steps(2);
    h.get_by_label("Close without saving").click();
    let asked_again = (0..6).any(|_| {
        h.run_steps(1);
        sent(&h, is_close)
    });
    assert!(asked_again, "it asks for the close again");
    assert_eq!(cancels(&close_pass(&mut h, false)), 0, "and closes");
    let pm = h.state_mut().model.presets_model();
    pm.select("cs-quality");
    pm.duplicate();
    assert_eq!(
        cancels(&close_pass(&mut h, false)),
        1,
        "a duplicate is unsaved"
    );
}
/// Note RN3: **Close without saving** holds for the draft it was said for and for the next close check only. The draft
/// is kept while another question holds the window, and a changed draft is asked about again.
#[test]
fn a_preset_yes_never_drops_a_draft_for_a_window_that_stays() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened(d.path());
    support::decide_all(&mut m);
    m.save().unwrap();
    m.presets_model()
        .new_preset(engine::config::Target::Vanilla);
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    let say_yes = |h: &mut app_harness::H| {
        assert_eq!(cancels(&close_pass(h, false)), 1, "the preset holds it");
        h.run_steps(2);
        h.get_by_label("Preset not saved");
        h.get_by_label("Close without saving").click();
        h.run_steps(2);
    };
    say_yes(&mut h);
    let m = &mut h.state_mut().model;
    m.set_field("landscape/leaf.png", "format", serde_json::json!("rgba8"));
    assert_eq!(cancels(&close_pass(&mut h, false)), 1, "the edit holds it");
    assert!(
        h.state_mut().model.presets_model().dirty(),
        "the draft is there"
    );
    h.run_steps(2);
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    h.state_mut().model.undo();
    support::idle(&mut h.state_mut().model);
    // The yes went with the held close: it asks again.
    say_yes(&mut h);
    let pm = h.state_mut().model.presets_model();
    let draft = pm.draft.as_mut().expect("kept");
    draft.table.insert("version".into(), "2.0.0".into());
    say_yes(&mut h);
    assert_eq!(
        cancels(&close_pass(&mut h, false)),
        0,
        "this draft was answered"
    );
}

/// Note RN3: a `nan` in the draft, which no `==` finds equal to itself, doesn't ask again after **Close without saving**.
#[test]
fn a_preset_yes_holds_for_a_draft_with_a_nan() {
    app_data();
    let mut m = AppModel::new(Default::default(), None, support::session());
    m.presets_model()
        .new_preset(engine::config::Target::Vanilla);
    let mut h = app_harness::plain_harness(m);
    let pm = h.state_mut().model.presets_model();
    let draft = pm.draft.as_mut().expect("new");
    draft.table.insert("odd".into(), f64::NAN.into());
    assert_eq!(
        cancels(&close_pass(&mut h, false)),
        1,
        "the preset holds it"
    );
    h.run_steps(2);
    h.get_by_label("Close without saving").click();
    h.run_steps(2);
    assert_eq!(cancels(&close_pass(&mut h, false)), 0, "and closes");
}

/// Note RN3: **Save** in the close question that can't write keeps the window, and the form the question covered comes
/// back however the failure is answered; a reload of the documents takes a Rename with them, as Reload does.
#[test]
fn a_failed_save_at_close_gives_the_covered_form_back() {
    use sdc_gui::model::rename::{RenameDialog, RenameMode};
    use sdc_gui::model::Dialog;
    app_data();
    let rename = Dialog::Rename(RenameDialog {
        mode: RenameMode::Inputs,
        keys: vec!["landscape/leaf.png".into()],
        exclude: ["landscape/leaf.png".to_string()].into(),
        typed: [("landscape/leaf.png".into(), "landscape/oak.png".into())].into(),
        ..RenameDialog::default()
    });
    // The buttons pressed after Save; `flag` makes the file read-only, which raises no dialog.
    for (form, answer, flag) in [
        (&rename, Some("Cancel"), false),
        (&rename, Some("Overwrite with my changes"), false),
        (&rename, Some("Reload from disk"), false),
        (&Dialog::Pack, Some("Cancel"), false),
        (&Dialog::Pack, Some("Reload from disk"), false),
        (&rename, None, true),
    ] {
        let what = format!("{answer:?}, flag {flag}, pack {}", *form == Dialog::Pack);
        let d = tempfile::tempdir().unwrap();
        let mut m = support::opened(d.path());
        support::decide_all(&mut m);
        m.save().unwrap();
        m.set_field("landscape/leaf.png", "format", serde_json::json!("rgba8"));
        support::idle(&mut m);
        let toml = m.root.clone().unwrap().join("sdc.toml");
        let mut h = app_harness::plain_harness(m);
        app_harness::settle(&mut h, 3);
        if *form == Dialog::Pack {
            h.state_mut().model.open_pack_dialog();
            h.state_mut().model.pack.draft.name = "mine".into();
        }
        h.state_mut().model.dialog = Some(form.clone());
        h.run_steps(3);
        let before = h.state().model.dialog.clone();
        let writable = std::fs::metadata(&toml).unwrap().permissions();
        if flag {
            let mut off = writable.clone();
            off.set_readonly(true);
            std::fs::set_permissions(&toml, off).unwrap();
        } else {
            let text = std::fs::read_to_string(&toml).unwrap();
            std::fs::write(&toml, format!("# by hand\n{text}")).unwrap();
        }
        assert_eq!(cancels(&close_pass(&mut h, false)), 1, "{what}: held");
        h.run_steps(2);
        // The header has a Save too.
        h.get_all_by_label("Save")
            .find(|n| n.rect().center().y > 200.0)
            .expect("the question's Save")
            .click();
        h.run_steps(3);
        if let Some(answer) = answer {
            h.get_by_label(answer).click();
            h.run_steps(3);
        }
        std::fs::set_permissions(&toml, writable).unwrap();
        let dropped = answer == Some("Reload from disk") && *form == rename;
        let want = if dropped { None } else { before };
        assert_eq!(h.state().model.dialog, want, "{what}");
        if *form == Dialog::Pack {
            assert_eq!(h.state().model.pack.draft.name, "mine", "{what}");
        }
    }
}

/// Note RN3: the sets file alone is unsaved and `sdc.toml` changes under the save question: the return to the window
/// reads it, so a Rename the question covers does not come back over the new text. Pack's form does.
#[test]
fn a_covered_rename_does_not_outlive_a_hand_edit_of_sdc_toml() {
    use sdc_gui::model::rename::{RenameDialog, RenameMode};
    use sdc_gui::model::Dialog;
    app_data();
    let rename = Dialog::Rename(RenameDialog {
        mode: RenameMode::Inputs,
        keys: vec!["landscape/leaf.png".into()],
        typed: [("landscape/leaf.png".into(), "landscape/oak.png".into())].into(),
        ..RenameDialog::default()
    });
    for form in [&rename, &Dialog::Pack] {
        let pack = *form == Dialog::Pack;
        let d = tempfile::tempdir().unwrap();
        let mut m = support::opened(d.path());
        support::decide_all(&mut m);
        m.save().unwrap();
        m.set_json_name("mine");
        support::idle(&mut m);
        let root = m.root.clone().unwrap();
        let mut h = app_harness::plain_harness(m);
        app_harness::settle(&mut h, 3);
        if pack {
            h.state_mut().model.open_pack_dialog();
            h.state_mut().model.pack.draft.name = "mine".into();
        }
        h.state_mut().model.dialog = Some(form.clone());
        h.run_steps(3);
        let before = h.state().model.dialog.clone();
        for file in ["sdc-project.toml", "sdc.toml"] {
            if file == "sdc.toml" {
                assert_eq!(cancels(&close_pass(&mut h, false)), 1, "held");
                h.run_steps(2);
                h.get_all_by_label("Save")
                    .find(|n| n.rect().center().y > 200.0)
                    .expect("the question's Save")
                    .click();
                h.run_steps(3);
                assert_eq!(
                    h.state().model.dialog,
                    Some(Dialog::ExternalChange(sdc_gui::model::DocKind::Project)),
                    "premise"
                );
            }
            let path = root.join(file);
            let text = std::fs::read_to_string(&path).unwrap();
            std::fs::write(&path, format!("# by hand\n{text}")).unwrap();
        }
        h.state_mut().model.check_sources();
        support::idle(&mut h.state_mut().model);
        h.get_by_label("Cancel").click();
        h.run_steps(3);
        let want = if pack { before } else { None };
        assert_eq!(h.state().model.dialog, want, "pack {pack}");
        if pack {
            assert_eq!(h.state().model.pack.draft.name, "mine");
        }
    }
}
/// Note RN3: another folder opened after a **Save** at close that failed gets no form of the folder before.
#[test]
fn a_covered_form_does_not_follow_into_another_folder() {
    use sdc_gui::model::rename::{RenameDialog, RenameMode};
    use sdc_gui::model::Dialog;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened(&d.path().join("one"));
    support::decide_all(&mut m);
    m.save().unwrap();
    m.set_field("landscape/leaf.png", "format", serde_json::json!("rgba8"));
    support::idle(&mut m);
    let toml = m.root.clone().unwrap().join("sdc.toml");
    let other = support::mod_folder(&d.path().join("two"));
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    h.state_mut().model.dialog = Some(Dialog::Rename(RenameDialog {
        mode: RenameMode::Inputs,
        keys: vec!["landscape/leaf.png".into()],
        ..RenameDialog::default()
    }));
    h.run_steps(3);
    let text = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(&toml, format!("# by hand\n{text}")).unwrap();
    assert_eq!(cancels(&close_pass(&mut h, false)), 1, "held");
    h.run_steps(2);
    // The header has a Save too.
    h.get_all_by_label("Save")
        .find(|n| n.rect().center().y > 200.0)
        .expect("the question's Save")
        .click();
    h.run_steps(3);
    // A folder dropped on the window, then **Don't save**.
    h.state_mut().model.resolve_open_unsaved(other, false);
    h.run_steps(4);
    assert_eq!(h.state().model.dialog, None);
}

/// Note RN3: a Rename or Pack form that a close question covers comes back, filled in, when the window is kept.
#[test]
fn keeping_the_window_brings_back_the_form_the_question_covered() {
    use sdc_gui::model::rename::{RenameDialog, RenameMode};
    use sdc_gui::model::Dialog;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened(d.path());
    support::decide_all(&mut m);
    m.save().unwrap();
    m.presets_model()
        .new_preset(engine::config::Target::Vanilla);
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    let rename = Dialog::Rename(RenameDialog {
        mode: RenameMode::Inputs,
        keys: vec!["landscape/leaf.png".into()],
        exclude: ["landscape/leaf.png".to_string()].into(),
        typed: [("landscape/leaf.png".into(), "landscape/oak.png".into())].into(),
        ..RenameDialog::default()
    });
    // Each close question by the button that keeps the window; `None` presses the key.
    let keep = |h: &mut app_harness::H, form: &Dialog, label: Option<&str>, key: Key| {
        h.state_mut().model.dialog = Some(form.clone());
        h.run_steps(3);
        let before = h.state().model.dialog.clone();
        assert_eq!(cancels(&close_pass(h, false)), 1, "held");
        h.run_steps(2);
        match label {
            Some(label) => h.get_by_label(label).click(),
            None => h.key_press(key),
        }
        h.run_steps(3);
        assert_eq!(h.state().model.dialog, before, "{label:?} {key:?}");
    };
    for form in [&rename, &Dialog::Pack] {
        if *form == Dialog::Pack {
            h.state_mut().model.open_pack_dialog();
            h.state_mut().model.pack.draft.name = "mine".into();
        }
        keep(&mut h, form, Some("Keep open"), Key::Enter);
        keep(&mut h, form, None, Key::Enter);
        keep(&mut h, form, None, Key::Escape);
    }
    assert_eq!(h.state().model.pack.draft.name, "mine");
    // Ticks and typed values of the other dialogs, also after the window was closed twice.
    let ticks = Dialog::CopySettings {
        from: "landscape/leaf.png".into(),
        to: vec!["landscape/rock01.png".into()],
        fields: vec![("format".into(), false)],
    };
    for form in [&ticks, &Dialog::MakeMarker] {
        h.state_mut().model.dialog = Some(form.clone());
        h.run_steps(3);
        let before = h.state().model.dialog.clone();
        assert_eq!(cancels(&close_pass(&mut h, false)), 1, "held");
        assert_eq!(cancels(&close_pass(&mut h, false)), 1, "held");
        h.run_steps(2);
        h.get_by_label("Keep open").click();
        h.run_steps(3);
        assert_eq!(h.state().model.dialog, before);
    }
    // The project's question gives it back too.
    let m = &mut h.state_mut().model;
    m.dialog = None;
    m.set_field("landscape/leaf.png", "format", serde_json::json!("rgba8"));
    support::idle(m);
    keep(&mut h, &rename, None, Key::Escape);
}

/// Note RN3: a preset that is as it was loaded or saved is not asked about.
#[test]
fn a_close_with_an_untouched_preset_asks_nothing() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    std::fs::write(
        d.path().join("mine.toml"),
        "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\ntarget = \"cs\"\n",
    )
    .unwrap();
    let mut m = AppModel::new(Default::default(), None, support::session());
    m.user_presets = Some(d.path().to_path_buf());
    let mut h = app_harness::plain_harness(m);
    for id in ["cs-quality", "mine"] {
        let pm = h.state_mut().model.presets_model();
        pm.select(id);
        assert_eq!(pm.id(), id, "premise");
        assert_eq!(cancels(&close_pass(&mut h, false)), 0, "{id}");
    }
}

/// Note RN3: the preset question comes after the project's. **Don't save**, then **Keep open** on the preset: the edits
/// stay dropped and the plan is the files'.
#[test]
fn the_preset_question_comes_after_the_projects() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened(d.path());
    support::decide_all(&mut m);
    m.save().unwrap();
    m.set_field("landscape/leaf.png", "format", serde_json::json!("rgba8"));
    support::idle(&mut m);
    m.presets_model()
        .new_preset(engine::config::Target::Vanilla);
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    close_without_saving(&mut h, false);
    let generation = h.state().model.generation();
    assert_eq!(
        cancels(&close_pass(&mut h, false)),
        1,
        "the preset holds it"
    );
    h.run_steps(3);
    assert_eq!(
        h.state().model.generation(),
        generation,
        "no plan under the question"
    );
    h.get_by_label("Keep open").click();
    h.run_steps(4);
    support::idle(&mut h.state_mut().model);
    let m = &h.state().model;
    assert_eq!(m.dialog, None);
    assert!(!m.unsaved(), "the edits are dropped");
    assert_ne!(m.generation(), generation, "planned once the window stays");
}

/// Note KO2: a mesh scan that ends under the NIF question after **Don't save** plans nothing either: its plan's own
/// correction would bring the project's question back.
#[test]
fn a_scan_that_ends_under_the_nif_question_plans_nothing() {
    use sdc_gui::model::Dialog;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let root = support::mod_folder(d.path());
    std::fs::copy(
        root.join("landscape/leaf.png"),
        root.join("landscape/body_sk.png"),
    )
    .unwrap();
    std::fs::write(
        root.join("sdc.toml"),
        "[files.\"landscape/body_sk.png\"]\nsubtype = \"skin_sk\"\nformat = \"bc7\"\ncolor.tag = \"unorm\"\n",
    )
    .unwrap();
    let mut m = AppModel::new(Default::default(), None, support::session());
    m.open_folder(root);
    support::idle(&mut m);
    assert!(m.unsaved(), "premise: the plan corrected the format");
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    close_without_saving(&mut h, false);
    h.state_mut().model.dialog = Some(Dialog::NifUnsaved {
        why: "Could not save the edits.".into(),
        edit: 1,
    });
    h.run_steps(3);
    let status = h.state().model.status_line.clone();
    // What a finished scan with new evidence does.
    h.state_mut().model.replan();
    support::idle(&mut h.state_mut().model);
    assert!(!h.state().model.unsaved(), "the edits stay dropped");
    assert_eq!(h.state().model.status_line, status, "nothing is said of it");
    h.get_by_label("Keep open").click();
    h.run_steps(4);
    support::idle(&mut h.state_mut().model);
    assert!(h.state().model.unsaved(), "planned once the window stays");
}

/// Closes the window and answers **Don't save**; the frame that asks for the close again is the last one drawn.
fn close_without_saving(h: &mut app_harness::H, minimized: bool) {
    let cmds = close_pass(h, minimized);
    assert_eq!(cancels(&cmds), 1, "premise: the unsaved edit holds it");
    h.run_steps(2);
    h.get_by_label("Don't save").click();
    for _ in 0..6 {
        h.run_steps(1);
        if sent(h, is_close) {
            return;
        }
    }
    panic!("Don't save asks for the close again");
}

/// **Don't save** drops a correction that a plan made by itself, and the window closes. The guard takes in a landed plan
/// first, so a plan of the files read again would make the correction again and ask again. Catches a plan started by
/// **Don't save**.
#[test]
fn dont_save_drops_a_plans_own_correction_for_good() {
    app_data();
    for minimized in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let root = support::mod_folder(d.path());
        std::fs::copy(
            root.join("landscape/leaf.png"),
            root.join("landscape/body_sk.png"),
        )
        .unwrap();
        std::fs::write(
            root.join("sdc.toml"),
            "[files.\"landscape/body_sk.png\"]\nsubtype = \"skin_sk\"\nformat = \"bc7\"\ncolor.tag = \"unorm\"\n",
        )
        .unwrap();
        let mut m = AppModel::new(Default::default(), None, support::session());
        m.open_folder(root);
        support::idle(&mut m);
        assert!(m.unsaved(), "premise: the plan corrected the format");
        let mut h = app_harness::plain_harness(m);
        app_harness::settle(&mut h, 3);
        close_without_saving(&mut h, minimized);
        support::idle(&mut h.state_mut().model);
        let cmds = close_pass(&mut h, minimized);
        assert_eq!(cancels(&cmds), 0, "minimized {minimized}: it asks again");
        assert_eq!(h.state().model.dialog, None);
    }
}

/// When the NIF question keeps the window open after **Don't save** (Note KO2), the app plans the files again, but only
/// then: under the question a plan could correct the project and make the close ask once more. Catches the plan and the
/// Review of the dropped edits left on screen.
#[test]
fn dont_save_then_keep_open_shows_the_plan_of_the_files() {
    use sdc_gui::model::Dialog;
    const LEAF: &str = "landscape/leaf.png";
    let format = |m: &AppModel| m.item(LEAF).unwrap().job.as_ref().unwrap().profile.format;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened(d.path());
    support::decide_all(&mut m);
    m.save().unwrap();
    let saved = format(&m);
    m.set_field(LEAF, "format", serde_json::json!("rgba8"));
    support::idle(&mut m);
    assert_ne!(format(&m), saved, "premise: the edit planned");
    m.open_review();
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    assert!(h.state().model.review.is_some(), "premise: Review is open");
    close_without_saving(&mut h, false);
    // What the close guard raises for a NIF edit that no save can keep.
    h.state_mut().model.dialog = Some(Dialog::NifUnsaved {
        why: "Could not save the edits.".into(),
        edit: 1,
    });
    let generation = h.state().model.generation();
    h.run_steps(3);
    let m = &h.state().model;
    assert_eq!(m.generation(), generation, "no plan under the question");
    assert!(m.review.is_none(), "Review of the dropped edits is closed");
    h.get_by_label("Keep open").click();
    h.run_steps(4);
    support::idle(&mut h.state_mut().model);
    h.run_steps(2);
    let m = &h.state().model;
    assert_eq!(m.dialog, None);
    assert!(!m.unsaved(), "the edits are dropped");
    assert_eq!(format(m), saved, "the plan is the files'");
}

/// Review r1 finding 1, ruling C11: a Pack or an export whose result is already queued when the close comes has ended
/// for that close, so it asks nothing. The close waits once for the drawn frame that finishes the job's follow-up
/// work, and the app then closes once by itself, shown or minimized, with no second close needed.
#[test]
fn a_close_after_a_queued_result_goes_through() {
    use engine::api::{BatchSummary, CancelToken};
    use sdc_gui::model::{Dialog, PackState};
    use std::time::{Duration, Instant};
    app_data();
    let mut held = Vec::new();
    for (job, minimized) in [
        ("pack", false),
        ("pack", true),
        ("export", false),
        ("export", true),
    ] {
        let case = format!("{job}, minimized {minimized}");
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("Mod");
        for i in 0..3u8 {
            let p = input.join(format!(r"textures\l\{i}.dds"));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, vec![i; 10_000]).unwrap();
        }
        let settings = sdc_gui::settings::GuiSettings {
            export_folder: Some(input),
            ..Default::default()
        };
        let mut h = app_harness::plain_harness(AppModel::new(settings, None, support::session()));
        app_harness::settle(&mut h, 3);
        if job == "pack" {
            let (release, hold) = std::sync::mpsc::channel::<()>();
            {
                let m = &mut h.state_mut().model;
                m.open_pack_dialog();
                m.pack.draft.dest = d.path().join("out");
                m.pack.draft.name = "X".into();
                m.pack.hold_after_first_file = Some(hold);
                m.start_pack();
            }
            step_until(
                &mut h,
                "the first packed file",
                |a| matches!(a.model.pack_state(), PackState::Running { progress, .. } if progress.files_done == 1),
            );
            drop(release);
            // No frame from here on: the result waits in the channel.
            let end = Instant::now() + Duration::from_secs(30);
            while !h.state().model.pack.result_queued() {
                assert!(
                    Instant::now() < end,
                    "{case}: the pack did not end within 30 s"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(
                h.state().model.pack.running(),
                "{case}: premise: not polled yet"
            );
        } else {
            let m = &mut h.state_mut().model;
            m.export.running = Some(CancelToken::default());
            m.queue_export_done(Ok(BatchSummary::default()));
        }
        let cmds = close_pass(&mut h, minimized);
        let m = &h.state().model;
        let ended = match job {
            "pack" => matches!(m.pack_state(), PackState::Done(Ok(_))),
            _ => m.export.running.is_none(),
        };
        if !ended {
            held.push(format!(
                "{case}: the close was judged before the result was taken"
            ));
        }
        held.extend(deferred_close(&mut h, &cmds, minimized, 1, &case));
        if matches!(
            h.state().model.dialog,
            Some(Dialog::PackRunning | Dialog::ExportRunning(_) | Dialog::CloseUnsaved)
        ) {
            held.push(format!("{case}: a question: {:?}", h.state().model.dialog));
        }
    }
    assert!(held.is_empty(), "closes held by an ended job: {held:#?}");
}

/// Note RD: the window is asked to close from the taskbar while an Overwrite chosen during the export waits and the
/// export's end is already on the channel. The poll that takes that end, before the close is judged, starts nothing.
#[test]
fn a_minimized_close_starts_no_waiting_overwrite() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::ready_project(d.path(), &["a", "b"]);
    let wait = Duration::from_secs(120);
    m.export_clicked();
    assert!(m.wait_idle(wait));
    let out = |m: &AppModel, key: &str| m.item(key).unwrap().job.as_ref().unwrap().output.clone();
    let (a, b) = (out(&m, "g/a.png"), out(&m, "g/b.png"));
    std::fs::write(&a, b"not Tessalith's").unwrap();
    std::fs::remove_file(&b).unwrap();
    let (go, held) = std::sync::mpsc::channel::<()>();
    let held = std::sync::Mutex::new(held);
    let _hook = engine::publish::on_before_swap(&b, move || {
        let _ = held.lock().unwrap().recv();
    });
    m.export_clicked();
    let end = Instant::now() + wait;
    while m.export.not_written.is_empty() {
        assert!(
            Instant::now() < end,
            "the file is not listed during the run"
        );
        m.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
    m.export.not_written[0].selected = true;
    m.overwrite_not_written().unwrap();
    let starts = m.drawer_epoch;
    let mut h = app_harness::plain_harness(m);
    drop(go);
    let m = &mut h.state_mut().model;
    assert!(m.export.running.is_some(), "guard: no poll took the end");
    assert!(m.wait_export_done_queued(wait));
    close_pass(&mut h, true);
    let m = &h.state().model;
    assert!(m.export.summary.is_some(), "guard: the pass took the end");
    assert!(m.export.running.is_none() && m.review.is_none() && m.drawer_epoch == starts);
    let said = "Not overwritten (1 file): the window was asked to close; if you keep exporting, click Overwrite again";
    assert_eq!(m.messages.entries().filter(|e| e.text == said).count(), 1);
    assert_eq!(std::fs::read(&a).unwrap(), b"not Tessalith's");
}

/// The close event's pass: a drawn frame, or eframe's minimized `App::logic` pass. Its root commands.
fn close_pass(h: &mut app_harness::H, minimized: bool) -> Vec<ViewportCommand> {
    if minimized {
        root_commands(&app_harness::logic_only(h, &minimized_close()))
    } else {
        close_event(h);
        h.run_steps(1);
        viewport_commands(h).to_vec()
    }
}

/// Ruling C11: a close whose pass ended a job is held once (a minimized window restored) and the app then issues
/// `want` `Close` commands by itself, the close pass's own and three drawn frames' counted. What differs, by line.
fn deferred_close(
    h: &mut app_harness::H,
    cmds: &[ViewportCommand],
    minimized: bool,
    want: usize,
    case: &str,
) -> Vec<String> {
    let mut wrong = Vec::new();
    if cancels(cmds) != 1 {
        wrong.push(format!(
            "{case}: {} CancelClose, want 1: {cmds:?}",
            cancels(cmds)
        ));
    }
    if minimized && !cmds.contains(&ViewportCommand::Minimized(false)) {
        wrong.push(format!("{case}: the window is not restored: {cmds:?}"));
    }
    let mut closes = cmds.iter().filter(|c| is_close(c)).count();
    for _ in 0..3 {
        h.run_steps(1);
        closes += viewport_commands(h).iter().filter(|c| is_close(c)).count();
    }
    if closes != want {
        wrong.push(format!("{case}: {closes} Close, want {want}"));
    }
    wrong
}

/// L207: NIF writes still owed (a Review approve or an Overwrite with no project queues them for the next frame) hold
/// a close until a drawn frame has done them, minimized too.
#[test]
fn a_close_waits_for_owed_nif_writes() {
    app_data();
    for overwrite in [false, true] {
        let mut h = app_harness::plain_harness(model());
        app_harness::settle(&mut h, 3);
        let m = &mut h.state_mut().model;
        match overwrite {
            true => m.owe_nif_overwrite(),
            false => m.owe_nif_writes(),
        }
        let cmds = close_pass(&mut h, true);
        assert_eq!(cancels(&cmds), 1, "{overwrite}: {cmds:?}");
        assert!(
            cmds.contains(&ViewportCommand::Minimized(false)),
            "{overwrite}: {cmds:?}"
        );
        assert!(!cmds.iter().any(is_close), "{overwrite}: {cmds:?}");
        assert!(h.state().model.owes_nif_writes(), "{overwrite}: premise");
        let mut closes = 0;
        for _ in 0..3 {
            h.run_steps(1);
            let sent = viewport_commands(&h).iter().filter(|c| is_close(c)).count();
            if sent > 0 {
                assert!(
                    !h.state().model.owes_nif_writes(),
                    "{overwrite}: closed before the write"
                );
            }
            closes += sent;
        }
        assert_eq!(closes, 1, "{overwrite}");
    }
}

/// Rulings C9, C11: an extract or a Create whose result is already queued when the close comes has ended for that
/// close, so it asks nothing; the close waits once for the drawn frame and the app then closes once by itself, shown
/// or minimized. A recovery report queued behind a Stop and close holds the new close once and is shown (Note IQ5),
/// without a question and without closing.
#[test]
fn a_close_after_a_queued_archive_result_goes_through() {
    use egui::accesskit::Role;
    use sdc_gui::model::archives::{CreateFailure, Job};
    use std::time::{Duration, Instant};
    app_data();
    let mut wrong = Vec::new();
    for (job, minimized) in [
        ("extract", false),
        ("extract", true),
        ("create", false),
        ("create", true),
        ("recovery", false),
        ("recovery", true),
    ] {
        let case = format!("{job}, minimized {minimized}");
        let d = tempfile::tempdir().unwrap();
        let mut h = app_harness::plain_harness(model());
        let release = match job {
            "extract" => {
                app_harness::settle(&mut h, 3);
                archive_open(&mut h, small_archive(d.path()));
                held_extract(&mut h, d.path().join("out"))
            }
            _ => held_create(&mut h, d.path(), job == "recovery"),
        };
        if job == "recovery" {
            close_event(&mut h);
            h.run_steps(2);
            support::widget(&h, Role::Button, "Stop and close").click();
            h.run_steps(1);
            assert!(h.state().archives.job_stopping(), "{case}: premise");
        }
        header::set_meshes_view(&h.ctx, false);
        h.run_steps(1);
        release.send(()).unwrap();
        // No frame from here on: the result waits in the channel.
        let end = Instant::now() + Duration::from_secs(30);
        while !h.state().archives.job_result_queued() {
            assert!(
                Instant::now() < end,
                "{case}: the job did not end within 30 s"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            h.state().archives.job_running(),
            "{case}: premise: not polled yet"
        );
        let cmds = close_pass(&mut h, minimized);
        let a = &h.state().archives;
        let ended = match job {
            "extract" => matches!(a.job, Job::Extracted { .. }),
            "create" => matches!(a.job, Job::Created { result: Ok(_), .. }),
            _ => matches!(
                a.job,
                Job::Created {
                    result: Err(CreateFailure::Moved(_)),
                    ..
                }
            ),
        };
        if !ended {
            wrong.push(format!(
                "{case}: the close was judged before the result was taken"
            ));
        }
        // A recovery report keeps the window open and is shown; the others close once by themselves.
        let recovery = job == "recovery";
        wrong.extend(deferred_close(
            &mut h,
            &cmds,
            minimized,
            usize::from(!recovery),
            &case,
        ));
        if h.state().archives.close_question {
            wrong.push(format!("{case}: a question"));
        }
        if recovery {
            assert!(archives_on(&h), "{case}: the report is shown");
            h.get_by_label_contains("Run the same create again to finish.");
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The close request while an extract runs: it is cancelled, Archives shows with the question. Stop and close closes
/// once the job has ended; Keep going leaves the window; with an unsaved project edit the ordinary close asks then.
/// Minimized, eframe runs only `App::logic` for the close (tB3 I1): that pass cancels it and restores the window, and
/// the question answers on the next drawn frame.
/// kittest cannot see the OS window close, so the viewport commands and the model's state are what is checked.
#[test]
fn closing_the_window_waits_for_an_archive_job() {
    use egui::accesskit::Role;
    use sdc_gui::model::archives::Job;
    use sdc_gui::ui::archives::CLOSE_QUESTION;
    app_data();
    for case in ["stop", "keep", "unsaved", "minimized"] {
        let d = tempfile::tempdir().unwrap();
        let m = if case == "unsaved" {
            let mut m = support::opened(&d.path().join("project"));
            m.set_field(
                "landscape/rock01.png",
                "subtype",
                serde_json::json!("diffuse"),
            );
            assert!(m.wait_idle(std::time::Duration::from_secs(60)));
            assert!(m.unsaved());
            m
        } else {
            model()
        };
        let mut h = app_harness::plain_harness(m);
        app_harness::settle(&mut h, 3);
        archive_open(&mut h, small_archive(d.path()));
        let release = held_extract(&mut h, d.path().join("out"));
        // Asked from Textures, the question still shows in Archives.
        header::set_archives_view(&h.ctx, false);
        h.run_steps(1);
        if case == "minimized" {
            let root = root_commands(&app_harness::logic_only(&mut h, &minimized_close()));
            assert_eq!(
                cancels(&root),
                1,
                "the logic-only pass cancels the close once: {root:?}"
            );
            assert!(
                root.contains(&ViewportCommand::Minimized(false)),
                "the logic-only pass restores the window: {root:?}"
            );
            assert!(
                archives_on(&h),
                "Archives is chosen before any frame is drawn"
            );
            // The restored window's next drawn frame: eframe's next input replaces the viewport info, so no close.
            h.run_steps(1);
        } else {
            close_event(&mut h);
            h.run_steps(1);
            assert_eq!(
                cancels(viewport_commands(&h)),
                1,
                "{case}: the close is cancelled once"
            );
        }
        assert!(!sent(&h, is_close), "{case}");
        assert!(archives_on(&h), "{case}: Archives shows");
        h.run_steps(1);
        h.get_by_label(CLOSE_QUESTION);
        if case == "keep" || case == "minimized" {
            support::widget(&h, Role::Button, "Keep going").click();
            // The click acts after its frame is drawn; the next frame has no question.
            h.run_steps(2);
            assert!(h.query_by_label(CLOSE_QUESTION).is_none());
            let a = &h.state().archives;
            assert!(a.job_running() && !a.job_stopping(), "the job still runs");
            release.send(()).unwrap();
            step_until(&mut h, "the job's end", |a| {
                matches!(a.archives.job, Job::Extracted { .. })
            });
            let mut closed = sent(&h, is_close);
            for _ in 0..5 {
                h.run_steps(1);
                closed |= sent(&h, is_close);
            }
            assert!(!closed, "Keep going leaves the window open");
            continue;
        }
        support::widget(&h, Role::Button, "Stop and close").click();
        h.run_steps(1);
        assert!(h.state().archives.job_stopping());
        assert!(!sent(&h, is_close), "{case}: not while the job is held");
        // Once it is stopping, a close asks nothing and the window waits.
        close_event(&mut h);
        h.run_steps(1);
        assert_eq!(cancels(viewport_commands(&h)), 1, "{case}");
        assert!(!sent(&h, is_close), "{case}");
        h.run_steps(1);
        assert!(
            h.query_by_label(CLOSE_QUESTION).is_none(),
            "{case}: no question once stopping"
        );
        release.send(()).unwrap();
        // The frame whose poll takes the result is the one that closes.
        step_until(&mut h, "the job's end", |a| {
            matches!(a.archives.job, Job::Extracted { .. })
        });
        let mut closed = sent(&h, is_close);
        if case == "unsaved" {
            for _ in 0..3 {
                h.run_steps(1);
                closed |= sent(&h, is_close);
            }
            assert!(!closed, "an unsaved edit still asks");
            assert_eq!(
                h.state().model.dialog,
                Some(sdc_gui::model::Dialog::CloseUnsaved)
            );
        } else {
            assert!(closed, "the window closes once the job has ended");
        }
    }
}

/// tB3 I4: a close request while an extract runs and the Pack dialog is open over Archives. Pack steps aside for the
/// close question with its dialog and draft kept, Keep going answers by a click or from the keyboard, and Pack is back
/// once it has.
#[test]
fn the_close_question_is_answered_over_an_open_pack_dialog() {
    use egui::accesskit::Role;
    use sdc_gui::model::archives::Job;
    use sdc_gui::model::Dialog;
    use sdc_gui::ui::archives::CLOSE_QUESTION;
    use sdc_gui::ui::pack_dialog::TITLE;
    app_data();
    for how in ["click", "keys"] {
        let d = tempfile::tempdir().unwrap();
        let mut h = app_harness::plain_harness(model());
        app_harness::settle(&mut h, 3);
        archive_open(&mut h, small_archive(d.path()));
        let release = held_extract(&mut h, d.path().join("out"));
        {
            let m = &mut h.state_mut().model;
            m.open_pack_dialog();
            m.pack.draft.name = "Kept".into();
        }
        h.run_steps(2);
        assert!(h.query_by_label(TITLE).is_some(), "premise: Pack shows");
        close_event(&mut h);
        h.run_steps(1);
        assert_eq!(
            cancels(viewport_commands(&h)),
            1,
            "{how}: the close is cancelled once"
        );
        // egui keeps the last frame's top modal layer for one more frame.
        h.run_steps(2);
        h.get_by_label(CLOSE_QUESTION);
        assert!(
            h.query_by_label(TITLE).is_none(),
            "{how}: Pack steps aside for the question"
        );
        let on =
            |h: &app_harness::H, name: &str| support::widget(h, Role::Button, name).is_focused();
        if how == "click" {
            // Review r1 finding 2: another view does not bring Pack back while the question waits in Archives.
            for view in ["Textures view", "Meshes view", "Archives view"] {
                view_tab(&h, view).click();
                h.run_steps(2);
                assert!(
                    h.query_by_label(TITLE).is_none(),
                    "Pack stays aside in {view}"
                );
                assert!(
                    h.state().archives.close_question,
                    "the question waits ({view})"
                );
                assert_eq!(h.state().model.dialog, Some(Dialog::Pack), "{view}");
            }
            assert!(archives_on(&h), "premise: back in Archives");
            support::widget(&h, Role::Button, "Keep going").click();
        } else {
            assert!(on(&h, "Keep going"), "the question has the keyboard");
            for then in ["Stop and close", "Keep going"] {
                h.key_press(Key::Tab);
                h.step();
                assert!(on(&h, then), "Tab reaches {then}");
            }
            h.key_press(Key::Enter);
        }
        h.run_steps(2);
        assert!(
            h.query_by_label(CLOSE_QUESTION).is_none(),
            "{how}: Keep going answered"
        );
        let a = &h.state().archives;
        assert!(
            a.job_running() && !a.job_stopping(),
            "{how}: the job still runs"
        );
        assert_eq!(h.state().model.dialog, Some(Dialog::Pack), "{how}");
        assert_eq!(
            h.state().model.pack.draft.name,
            "Kept",
            "{how}: Pack's draft is kept"
        );
        h.get_by_label(TITLE);
        assert!(!sent(&h, is_close), "{how}");
        release.send(()).unwrap();
        step_until(&mut h, "the job's end", |a| {
            matches!(a.archives.job, Job::Extracted { .. })
        });
    }
}

/// Task C6: a close request while a Create runs. Keep going leaves it running and the window open; Stop and close
/// cancels it (nothing is published) and closes once it has ended.
#[test]
fn closing_the_window_while_creating() {
    use egui::accesskit::Role;
    use sdc_gui::model::archives::{CreateFailure, Job, PageTab};
    use sdc_gui::ui::archives::CLOSE_QUESTION;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let input = d.path().join("MyMod");
    bsa_fixture::mod_folder(&input);
    let dest = d.path().join("out");
    let mut h = app_harness::plain_harness(model());
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    let (release, hold) = std::sync::mpsc::channel();
    let a = &mut h.state_mut().archives;
    a.set_tab(PageTab::Create);
    a.set_create_input(input);
    a.create.dest = Some(dest.clone());
    a.hold_after_first_file = Some(hold);
    a.create_request = true;
    step_until(
        &mut h,
        "the first file",
        |a| matches!(&a.archives.job, Job::Creating { progress, .. } if progress.files_done > 0),
    );
    close_event(&mut h);
    h.run_steps(1);
    assert!(cancels(viewport_commands(&h)) == 1 && !sent(&h, is_close));
    h.run_steps(1);
    h.get_by_label(CLOSE_QUESTION);
    support::widget(&h, Role::Button, "Keep going").click();
    h.run_steps(2);
    assert!(h.query_by_label(CLOSE_QUESTION).is_none());
    let a = &h.state().archives;
    assert!(
        a.job_running() && !a.job_stopping(),
        "the create still runs"
    );
    let mut closed = false;
    for _ in 0..3 {
        h.run_steps(1);
        closed |= sent(&h, is_close);
    }
    assert!(!closed, "Keep going leaves the window open");
    close_event(&mut h);
    h.run_steps(1);
    assert!(cancels(viewport_commands(&h)) == 1 && !sent(&h, is_close));
    h.run_steps(1);
    support::widget(&h, Role::Button, "Stop and close").click();
    h.run_steps(1);
    assert!(h.state().archives.job_stopping());
    assert!(!sent(&h, is_close), "not while the create is held");
    release.send(()).unwrap();
    // The frame whose poll takes the result is the one that closes.
    step_until(&mut h, "the create's end", |a| {
        matches!(a.archives.job, Job::Created { .. })
    });
    assert!(
        sent(&h, is_close),
        "the window closes once the create has ended"
    );
    assert!(matches!(
        &h.state().archives.job,
        Job::Created {
            result: Err(CreateFailure::Cancelled),
            ..
        }
    ));
    assert!(!dest.join("MyMod.bsa").exists(), "nothing was published");
}

#[test]
fn closing_the_window_while_asked() {
    use egui::accesskit::Role;
    use sdc_gui::model::archives::{CreateFailure, Job, PageTab};
    use sdc_gui::ui::archives::CLOSE_QUESTION;

    app_data();
    let d = tempfile::tempdir().unwrap();
    let input = d.path().join("MyMod");
    bsa_fixture::mod_folder(&input);
    let dest = d.path().join("out");
    std::fs::create_dir(&dest).unwrap();
    let archive = dest.join("MyMod.bsa");
    std::fs::write(&archive, b"old archive").unwrap();
    let mut h = app_harness::plain_harness(model());
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    let a = &mut h.state_mut().archives;
    a.set_tab(PageTab::Create);
    a.set_create_input(input);
    a.create.dest = Some(dest);
    a.create_request = true;
    step_until(&mut h, "a replacement question or result", |a| {
        matches!(
            &a.archives.job,
            Job::Creating {
                question: Some(_),
                ..
            } | Job::Created { .. }
        )
    });
    assert!(
        matches!(
            &h.state().archives.job,
            Job::Creating {
                question: Some(_),
                ..
            }
        ),
        "Create must wait for an answer"
    );
    close_event(&mut h);
    h.run_steps(1);
    assert!(cancels(viewport_commands(&h)) == 1 && !sent(&h, is_close));
    h.run_steps(1);
    h.get_by_label(CLOSE_QUESTION);
    support::widget(&h, Role::Button, "Stop and close").click();
    h.run_steps(1);
    step_until(&mut h, "the cancelled create", |a| {
        matches!(a.archives.job, Job::Created { .. })
    });
    assert!(
        sent(&h, is_close),
        "the worker ended and the window can close"
    );
    assert!(matches!(
        &h.state().archives.job,
        Job::Created {
            result: Err(CreateFailure::Cancelled),
            ..
        }
    ));
    assert_eq!(std::fs::read(&archive).unwrap(), b"old archive");
}

/// Note IN19: in the whole app Escape answers the replace question (nothing else in the view reads it first), and
/// Don't replace has the focus.
#[test]
fn escape_answers_the_replace_question_in_the_app() {
    use sdc_gui::model::archives::{CreateFailure, Job, PageTab};

    app_data();
    let d = tempfile::tempdir().unwrap();
    let input = d.path().join("MyMod");
    bsa_fixture::mod_folder(&input);
    let dest = d.path().join("out");
    std::fs::create_dir(&dest).unwrap();
    let archive = dest.join("MyMod.bsa");
    std::fs::write(&archive, b"old archive").unwrap();
    let mut h = app_harness::plain_harness(model());
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    let a = &mut h.state_mut().archives;
    a.set_tab(PageTab::Create);
    a.set_create_input(input);
    a.create.dest = Some(dest);
    a.create_request = true;
    step_until(&mut h, "a replacement question", |a| {
        a.archives.asked() || matches!(a.archives.job, Job::Created { .. })
    });
    assert!(h.state().archives.asked(), "Create must wait for an answer");
    h.run_steps(2);
    assert!(
        support::widget(&h, egui::accesskit::Role::Button, "Don't replace").is_focused(),
        "Don't replace has no focus"
    );
    h.key_press(egui::Key::Escape);
    step_until(&mut h, "the decline", |a| {
        matches!(a.archives.job, Job::Created { .. })
    });
    assert!(matches!(
        &h.state().archives.job,
        Job::Created {
            result: Err(CreateFailure::Declined(_)),
            ..
        }
    ));
    assert_eq!(std::fs::read(&archive).unwrap(), b"old archive");
}

/// The whole app on the Create tab with a replace question up over `MyMod.bsa` (old bytes `b"old archive"`).
fn asked_app(d: &std::path::Path) -> (app_harness::H, std::path::PathBuf) {
    use sdc_gui::model::archives::{Job, PageTab};

    app_data();
    let input = d.join("MyMod");
    bsa_fixture::mod_folder(&input);
    let dest = d.join("out");
    std::fs::create_dir(&dest).unwrap();
    let archive = dest.join("MyMod.bsa");
    std::fs::write(&archive, b"old archive").unwrap();
    let mut h = app_harness::plain_harness(model());
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    let a = &mut h.state_mut().archives;
    a.set_tab(PageTab::Create);
    a.set_create_input(input);
    a.create.dest = Some(dest);
    a.create_request = true;
    step_until(&mut h, "a replacement question", |a| {
        a.archives.asked() || matches!(a.archives.job, Job::Created { .. })
    });
    assert!(h.state().archives.asked(), "Create must wait for an answer");
    h.run_steps(2);
    (h, archive)
}

/// T20B-01: Escape in the Ctrl+K palette closes the palette; the question stays.
#[test]
fn escape_in_the_palette_leaves_the_replace_question() {
    let d = tempfile::tempdir().unwrap();
    let (mut h, archive) = asked_app(d.path());
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run_steps(3);
    assert!(h.state().model.nav.palette.is_some(), "premise: palette");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.state().model.nav.palette.is_none(), "the palette stayed");
    assert!(h.state().archives.asked(), "Escape declined the question");
    assert_eq!(std::fs::read(&archive).unwrap(), b"old archive");
}

/// T20B-R2-04: a native folder picker the palette opened has the keyboard; its Escape is not the question's.
#[test]
fn escape_with_a_picker_open_leaves_the_replace_question() {
    use sdc_gui::model::picker::{PickerBackend, PickerSpec};
    struct Held(std::sync::Mutex<std::sync::mpsc::Receiver<()>>);
    impl PickerBackend for Held {
        fn pick(&self, _: &PickerSpec) -> Option<std::path::PathBuf> {
            let _ = self.0.lock().unwrap().recv();
            None
        }
    }
    let d = tempfile::tempdir().unwrap();
    let (mut h, archive) = asked_app(d.path());
    let (release, gate) = std::sync::mpsc::channel();
    h.state()
        .model
        .picker
        .set_backend(std::sync::Arc::new(Held(std::sync::Mutex::new(gate))));
    palette_search(&mut h, "Open folder");
    let row = "Open folder…   ";
    let mut rows: Vec<_> = h
        .query_all_by_label_contains(row)
        .filter(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with(row))
        })
        .collect();
    assert_eq!(rows.len(), 1, "the palette's Open folder… row");
    rows.pop().unwrap().click();
    h.run_steps(3);
    assert!(h.state().model.picker.busy(), "premise: the dialog is open");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.state().archives.asked(), "Escape declined the question");
    assert_eq!(std::fs::read(&archive).unwrap(), b"old archive");
    // T23-04: Enter on the focused Don't replace is a click the button would take; the picker has the keyboard.
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Don't replace")
        .focus();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(h.state().archives.asked(), "Enter declined the question");
    assert_eq!(std::fs::read(&archive).unwrap(), b"old archive");
    release.send(()).unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while h.state().model.picker.busy() {
        assert!(std::time::Instant::now() < end, "the picker never closed");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// T23-01: Shift+Tab from the shared header's Archives tab, which registers before the page, lands on Replace and
/// stays there on the pass after (no queued move to the Meshes tab).
#[test]
fn shift_tab_from_the_header_tab_enters_the_question_and_stays() {
    use egui::accesskit::Role;
    let d = tempfile::tempdir().unwrap();
    let (mut h, _archive) = asked_app(d.path());
    h.get_by_role_and_label(Role::Button, "Archives view")
        .focus();
    h.run_steps(2);
    assert!(h
        .get_by_role_and_label(Role::Button, "Archives view")
        .is_focused());
    h.input_mut().events.push(egui::Event::Key {
        key: Key::Tab,
        pressed: true,
        modifiers: Modifiers::SHIFT,
        repeat: false,
        physical_key: None,
    });
    h.step();
    h.step();
    h.step();
    assert!(
        support::widget(&h, Role::Button, "Replace 1 archive").is_focused(),
        "the focus did not stay on Replace"
    );
}

/// T23-02: Ctrl+K with the close prompt up opens no palette, and Enter then answers the prompt.
#[test]
fn ctrl_k_leaves_the_close_prompt_its_keyboard() {
    let d = tempfile::tempdir().unwrap();
    let (mut h, archive) = asked_app(d.path());
    assert!(h.state_mut().archives.blocks_close());
    h.run_steps(3);
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run_steps(3);
    assert!(h.state().model.nav.palette.is_none(), "the palette opened");
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(!h.state().archives.close_question, "Enter did not answer");
    assert!(h.state().archives.asked(), "the question was answered");
    assert_eq!(std::fs::read(&archive).unwrap(), b"old archive");
}

/// T20B-02: with the window's close prompt up, the keys answer it, not the question.
#[test]
fn the_close_prompt_has_the_keyboard_over_the_replace_question() {
    use egui::accesskit::Role;
    use sdc_gui::model::archives::{CreateFailure, Job};

    // Keep going by Enter: the question is still pending and gets its focus back.
    let d = tempfile::tempdir().unwrap();
    let (mut h, archive) = asked_app(d.path());
    assert!(h.state_mut().archives.blocks_close());
    h.run_steps(3);
    assert!(
        support::widget(&h, Role::Button, "Keep going").is_focused(),
        "Keep going has no focus"
    );
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(
        !h.state().archives.close_question,
        "Keep going did not answer"
    );
    assert!(h.state().archives.asked(), "Enter declined the question");
    assert!(
        support::widget(&h, Role::Button, "Don't replace").is_focused(),
        "the question did not take the focus back"
    );
    assert_eq!(std::fs::read(&archive).unwrap(), b"old archive");

    // Stop and close by keys: Shift+Tab from Keep going, Enter.
    let d = tempfile::tempdir().unwrap();
    let (mut h, archive) = asked_app(d.path());
    assert!(h.state_mut().archives.blocks_close());
    h.run_steps(3);
    h.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
    h.run_steps(3);
    assert!(support::widget(&h, Role::Button, "Stop and close").is_focused());
    h.key_press(Key::Enter);
    step_until(&mut h, "the cancelled create", |a| {
        matches!(a.archives.job, Job::Created { .. })
    });
    assert!(matches!(
        &h.state().archives.job,
        Job::Created {
            result: Err(CreateFailure::Cancelled),
            ..
        }
    ));
    assert_eq!(std::fs::read(&archive).unwrap(), b"old archive");
}

/// Review T23-R2-01: Shift+Tab from the header's Archives tab on the frame the first question lands, before its
/// buttons have ids, queues no move to the Meshes tab.
#[test]
fn shift_tab_on_the_frame_the_first_question_lands_stays_off_the_meshes_tab() {
    use egui::accesskit::Role;
    use vfs::archive::{CreateOptions, Fate, ForeignFile, ForeignWhy, Mode};
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(model());
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    h.state_mut()
        .archives
        .set_tab(sdc_gui::model::archives::PageTab::Create);
    h.run_steps(2);
    support::widget(&h, Role::Button, "Archives view").focus();
    h.run_steps(2);
    assert!(support::widget(&h, Role::Button, "Archives view").is_focused());
    let options = CreateOptions {
        input: d.path().join("Mod"),
        name: "Mod".into(),
        dest: d.path().join("packed"),
        max_size: 2_000_000_000,
        mode: Mode::Lz4,
        loader_plugin: false,
        exclude: Vec::new(),
        exclude_except: Vec::new(),
        exclude_files: Vec::new(),
    };
    let files = vec![ForeignFile {
        fate: Some(Fate::ReplacedOrRemoved),
        name: "Mod.bsa".into(),
        path: d.path().join("packed").join("Mod.bsa"),
        seen: None,
        why: ForeignWhy::NotOurs,
        also_listed_by: Vec::new(),
    }];
    h.state_mut()
        .archives
        .show_question_for_tests(options, files);
    h.input_mut().events.push(egui::Event::Key {
        key: egui::Key::Tab,
        pressed: true,
        modifiers: Modifiers::SHIFT,
        repeat: false,
        physical_key: None,
    });
    h.step();
    for pass in 0..3 {
        h.step();
        assert!(
            !support::widget(&h, Role::Button, "Meshes view").is_focused(),
            "the Meshes tab took the focus on pass {pass}"
        );
    }
    assert!(
        support::widget(&h, Role::Button, "Don't replace").is_focused(),
        "the question's default did not keep the focus"
    );
}

/// Review B-02: with the close prompt up over a waiting question, Tab and Shift+Tab cycle between its two buttons and
/// never reach a header tab; Enter answers it and the question is still pending.
#[test]
fn tab_with_the_close_prompt_up_stays_on_its_two_buttons() {
    use egui::accesskit::Role;
    let d = tempfile::tempdir().unwrap();
    let (mut h, archive) = asked_app(d.path());
    assert!(h.state_mut().archives.blocks_close());
    h.run_steps(3);
    let on = |h: &app_harness::H| {
        ["Stop and close", "Keep going"]
            .into_iter()
            .find(|name| support::widget(h, Role::Button, name).is_focused())
            .unwrap_or("neither")
    };
    assert_eq!(on(&h), "Keep going", "premise");
    let press = |h: &mut app_harness::H, modifiers: Modifiers| {
        h.input_mut().events.push(egui::Event::Key {
            key: Key::Tab,
            pressed: true,
            modifiers,
            repeat: false,
            physical_key: None,
        });
        h.step();
    };
    for (modifiers, then) in [
        (Modifiers::NONE, "Stop and close"),
        (Modifiers::NONE, "Keep going"),
        (Modifiers::NONE, "Stop and close"),
        (Modifiers::SHIFT, "Keep going"),
        (Modifiers::SHIFT, "Stop and close"),
        (Modifiers::SHIFT, "Keep going"),
    ] {
        press(&mut h, modifiers);
        assert_eq!(on(&h), then, "after {modifiers:?} Tab");
        h.step();
        assert_eq!(on(&h), then, "the pass after {modifiers:?} Tab");
    }
    assert!(h.state().archives.close_question, "the prompt was left");
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(!h.state().archives.close_question, "Enter did not answer");
    assert!(h.state().archives.asked(), "the question was answered");
    assert_eq!(std::fs::read(&archive).unwrap(), b"old archive");
}

/// Archives on Create, a Create of a mod folder in `dir` that ends in a recovery report (`CreateError::Moved`), held
/// after its first file; the returned sender lets it finish.
fn held_moved_create(h: &mut app_harness::H, dir: &std::path::Path) -> std::sync::mpsc::Sender<()> {
    held_create(h, dir, true)
}

/// `held_moved_create`, or with `moved` false a Create that ends as it would (a successful run).
fn held_create(
    h: &mut app_harness::H,
    dir: &std::path::Path,
    moved: bool,
) -> std::sync::mpsc::Sender<()> {
    use sdc_gui::model::archives::{Job, PageTab};
    use vfs::archive::CreateError;
    use vfs::pack::PackError;
    let input = dir.join("MyMod");
    bsa_fixture::mod_folder(&input);
    app_harness::settle(h, 3);
    enter_archives(h);
    let (release, hold) = std::sync::mpsc::channel();
    let a = &mut h.state_mut().archives;
    a.set_tab(PageTab::Create);
    a.set_create_input(input);
    a.create.dest = Some(dir.join("out"));
    a.hold_after_first_file = Some(hold);
    a.create_result_override = moved.then(|| CreateError::Moved {
        cause: Box::new(CreateError::Pack(PackError::Io {
            path: dir.join("out/MyMod.bsa"),
            source: std::io::Error::other("archive move failed"),
        })),
        old: Vec::new(),
        unrepaired: Vec::new(),
        record_name: "pack-mymod.json".into(),
    });
    a.create_request = true;
    step_until(
        h,
        "the first file",
        |a| matches!(&a.archives.job, Job::Creating { progress, .. } if progress.files_done > 0),
    );
    release
}

/// Ruling C10: a recovery report that has not been drawn yet holds a close once, asking nothing, and that close shows
/// Archives on Create; once the report has been drawn, the next close goes through. Covered with the result landed
/// (polled while Textures shows) and queued (not yet polled), shown and minimized.
#[test]
fn an_unseen_recovery_report_holds_one_close() {
    use sdc_gui::model::archives::{CreateFailure, Job, PageTab};
    use std::time::{Duration, Instant};
    app_data();
    let mut wrong = Vec::new();
    for (landed, minimized) in [(true, false), (true, true), (false, false), (false, true)] {
        let case = format!("landed {landed}, minimized {minimized}");
        let d = tempfile::tempdir().unwrap();
        let mut h = app_harness::plain_harness(model());
        let release = held_moved_create(&mut h, d.path());
        h.state_mut().archives.set_tab(PageTab::Browse);
        header::set_meshes_view(&h.ctx, false);
        h.run_steps(1);
        release.send(()).unwrap();
        if landed {
            step_until(&mut h, "the recovery result", |a| {
                matches!(a.archives.job, Job::Created { .. })
            });
            h.run_steps(1);
            assert!(!archives_on(&h), "{case}: premise: the view is left alone");
        } else {
            let end = Instant::now() + Duration::from_secs(30);
            while !h.state().archives.job_result_queued() {
                assert!(
                    Instant::now() < end,
                    "{case}: the job did not end within 30 s"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let cmds = if minimized {
            root_commands(&app_harness::logic_only(&mut h, &minimized_close()))
        } else {
            close_event(&mut h);
            h.run_steps(1);
            viewport_commands(&h).to_vec()
        };
        if cancels(&cmds) != 1 {
            wrong.push(format!("{case}: {} CancelClose, want 1", cancels(&cmds)));
            continue;
        }
        // Review r2 finding 5: the held pass itself issues no Close.
        assert!(
            !cmds.iter().any(is_close),
            "{case}: no Close on the held pass: {cmds:?}"
        );
        if minimized {
            assert!(
                cmds.contains(&ViewportCommand::Minimized(false)),
                "{case}: the held close restores the window: {cmds:?}"
            );
        }
        h.run_steps(1);
        let a = &h.state().archives;
        assert!(
            matches!(
                a.job,
                Job::Created {
                    result: Err(CreateFailure::Moved(_)),
                    ..
                }
            ),
            "{case}: the report landed"
        );
        assert!(archives_on(&h), "{case}: the close shows Archives");
        assert_eq!(a.tab, PageTab::Create, "{case}: on Create");
        assert!(!a.close_question, "{case}: no question");
        h.get_by_label_contains("Run the same create again to finish.");
        assert!(!sent(&h, is_close), "{case}");
        close_event(&mut h);
        h.run_steps(1);
        assert_eq!(
            cancels(viewport_commands(&h)),
            0,
            "{case}: the next close goes through"
        );
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Ruling C11 (review r2 finding 2): a close asked while an extract runs raises its question; when the job ends by
/// itself before anyone answers (here before the restored or next frame), the close runs again by itself through the
/// ordinary checks: the app closes once, or an unsaved edit asks.
#[test]
fn a_job_that_ends_under_its_unanswered_question_lets_the_close_run() {
    use std::time::{Duration, Instant};
    app_data();
    let mut wrong = Vec::new();
    for (minimized, unsaved) in [(false, false), (true, false), (false, true)] {
        let case = format!("minimized {minimized}, unsaved {unsaved}");
        let d = tempfile::tempdir().unwrap();
        let m = if unsaved {
            let mut m = support::opened(&d.path().join("project"));
            m.set_field(
                "landscape/rock01.png",
                "subtype",
                serde_json::json!("diffuse"),
            );
            assert!(m.wait_idle(Duration::from_secs(60)));
            assert!(m.unsaved(), "premise");
            m
        } else {
            model()
        };
        let mut h = app_harness::plain_harness(m);
        app_harness::settle(&mut h, 3);
        archive_open(&mut h, small_archive(d.path()));
        let release = held_extract(&mut h, d.path().join("out"));
        let cmds = close_pass(&mut h, minimized);
        assert_eq!(cancels(&cmds), 1, "{case}: the close is held: {cmds:?}");
        assert!(h.state().archives.close_question, "{case}: premise: asked");
        release.send(()).unwrap();
        let end = Instant::now() + Duration::from_secs(30);
        while !h.state().archives.job_result_queued() {
            assert!(
                Instant::now() < end,
                "{case}: the job did not end within 30 s"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut closes = 0;
        for _ in 0..4 {
            h.run_steps(1);
            closes += viewport_commands(&h).iter().filter(|c| is_close(c)).count();
        }
        let want = usize::from(!unsaved);
        if closes != want {
            wrong.push(format!("{case}: {closes} Close, want {want}"));
        }
        if unsaved && h.state().model.dialog != Some(sdc_gui::model::Dialog::CloseUnsaved) {
            wrong.push(format!(
                "{case}: no unsaved question: {:?}",
                h.state().model.dialog
            ));
        }
        if h.state().archives.close_question {
            wrong.push(format!("{case}: the job's question is still up"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Ruling C11 with Note IQ5: a Create that ends in a recovery report while its close question is still unanswered
/// shows the report instead of letting the close run; the next close, once it has been drawn, goes ahead.
#[test]
fn a_recovery_report_under_its_unanswered_question_is_shown() {
    use std::time::{Duration, Instant};
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(model());
    let release = held_moved_create(&mut h, d.path());
    let cmds = close_pass(&mut h, false);
    assert_eq!(cancels(&cmds), 1, "{cmds:?}");
    assert!(h.state().archives.close_question, "premise: asked");
    release.send(()).unwrap();
    let end = Instant::now() + Duration::from_secs(30);
    while !h.state().archives.job_result_queued() {
        assert!(Instant::now() < end, "the job did not end within 30 s");
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut closes = 0;
    for _ in 0..4 {
        h.run_steps(1);
        closes += viewport_commands(&h).iter().filter(|c| is_close(c)).count();
    }
    assert_eq!(closes, 0, "the report keeps the window open");
    assert!(archives_on(&h));
    assert!(!h.state().archives.close_question, "no question");
    h.get_by_label_contains("Run the same create again to finish.");
    close_event(&mut h);
    h.run_steps(1);
    assert_eq!(
        cancels(viewport_commands(&h)),
        0,
        "the next close goes ahead"
    );
}

/// L208: an export ended by Cancel and close, and a Create that ends in a recovery report, in the same drawn frame:
/// the export's close doesn't run past the report.
#[test]
fn an_export_close_does_not_pass_a_report_landing_in_its_frame() {
    use sdc_gui::model::AfterExport;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(model());
    let release = held_moved_create(&mut h, d.path());
    {
        let m = &mut h.state_mut().model;
        m.export.running = Some(Default::default());
        m.resolve_export_running(AfterExport::Close, true);
    }
    release.send(()).unwrap();
    let end = Instant::now() + Duration::from_secs(30);
    while !h.state().archives.job_result_queued() {
        assert!(Instant::now() < end, "the job did not end within 30 s");
        std::thread::sleep(Duration::from_millis(10));
    }
    h.state_mut()
        .model
        .queue_export_done(Ok(Default::default()));
    let mut closes = 0;
    for _ in 0..4 {
        h.run_steps(1);
        closes += viewport_commands(&h).iter().filter(|c| is_close(c)).count();
    }
    assert!(h.state().model.export.running.is_none(), "premise");
    assert_eq!(closes, 0, "the report keeps the window open");
    assert!(archives_on(&h));
    h.get_by_label_contains("Run the same create again to finish.");
    close_event(&mut h);
    h.run_steps(1);
    assert_eq!(
        cancels(viewport_commands(&h)),
        0,
        "the next close goes ahead"
    );
}

/// Ruling C11 (review r2 finding 3): a recovery report shown on Browse is seen only once the Create tab has drawn it.
/// A close on the frame right after the click that selects Create, which drew Browse, is held once and shows it.
#[test]
fn a_report_counts_as_seen_only_once_create_draws_it() {
    use egui::accesskit::Role;
    use sdc_gui::model::archives::{Job, PageTab};
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(model());
    let release = held_moved_create(&mut h, d.path());
    h.state_mut().archives.set_tab(PageTab::Browse);
    h.run_steps(1);
    release.send(()).unwrap();
    step_until(&mut h, "the recovery result", |a| {
        matches!(a.archives.job, Job::Created { .. })
    });
    h.run_steps(1);
    const REPORT: &str = "Run the same create again to finish.";
    assert!(
        h.query_all_by_label_contains(REPORT).next().is_none(),
        "premise: Browse does not draw the report"
    );
    support::widget(&h, Role::Button, "Create tab").click();
    h.run_steps(1);
    assert_eq!(
        h.state().archives.tab,
        PageTab::Create,
        "premise: the click landed"
    );
    assert!(
        h.query_all_by_label_contains(REPORT).next().is_none(),
        "premise: the click's frame drew Browse"
    );
    close_event(&mut h);
    h.run_steps(1);
    let cmds = viewport_commands(&h).to_vec();
    assert_eq!(
        cancels(&cmds),
        1,
        "the unseen report holds the close: {cmds:?}"
    );
    assert!(!cmds.iter().any(is_close), "{cmds:?}");
    h.get_by_label_contains(REPORT);
}

/// Ruling C12: a recovery report that lands while Browse shows is kept when the next job (an Extract) replaces the
/// result: it goes to the Messages log once, it still holds a close once, and that close shows it, paths and all, on
/// Create; the next close goes ahead.
#[test]
fn a_recovery_report_outlives_the_next_job() {
    use sdc_gui::model::archives::{CreateFailure, Job, PageTab};
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(model());
    let release = held_create(&mut h, &d.path().join("create"), true);
    // Opened once Create runs: a Create start closes Browse when it cannot tell the archive is outside its destination.
    archive_open(&mut h, small_archive(d.path()));
    h.state_mut().archives.set_tab(PageTab::Browse);
    h.run_steps(1);
    release.send(()).unwrap();
    step_until(&mut h, "the recovery result", |a| {
        matches!(a.archives.job, Job::Created { .. })
    });
    let text = match &h.state().archives.job {
        Job::Created {
            result: Err(CreateFailure::Moved(text)),
            ..
        } => text.clone(),
        _ => panic!("the result is the recovery failure"),
    };
    {
        let a = &mut h.state_mut().archives;
        a.extract_dest = Some(d.path().join("extracted"));
        assert_eq!(a.extract_problem(), None, "premise: Extract is on");
        let scope = a.extract_scope().expect("a shown file");
        a.request_extract(scope);
    }
    step_until(&mut h, "the extract", |a| {
        matches!(a.archives.job, Job::Extracted { .. })
    });
    h.run_steps(1);
    let logged = |h: &app_harness::H| {
        h.state()
            .model
            .messages
            .entries()
            .filter(|e| e.text == text)
            .count()
    };
    assert_eq!(logged(&h), 1, "the report is in the Messages log once");
    close_event(&mut h);
    h.run_steps(1);
    let cmds = viewport_commands(&h).to_vec();
    assert_eq!(
        cancels(&cmds),
        1,
        "the unseen report holds the close: {cmds:?}"
    );
    assert!(!cmds.iter().any(is_close), "{cmds:?}");
    h.run_steps(1);
    assert!(archives_on(&h));
    assert_eq!(h.state().archives.tab, PageTab::Create);
    h.get_by_label(&text);
    close_event(&mut h);
    h.run_steps(1);
    assert_eq!(
        cancels(viewport_commands(&h)),
        0,
        "the next close goes ahead"
    );
    assert_eq!(logged(&h), 1, "still once");
}

/// Ruling C12: the kept recovery report's own x ends it: it leaves Create and no longer holds a close.
#[test]
fn the_kept_recovery_reports_x_dismisses_it() {
    use egui::accesskit::Role;
    use sdc_gui::model::archives::{Job, PageTab};
    use sdc_gui::ui::archives::DISMISS_REPORT_NAME;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(model());
    let release = held_create(&mut h, &d.path().join("create"), true);
    archive_open(&mut h, small_archive(d.path()));
    h.state_mut().archives.set_tab(PageTab::Browse);
    h.run_steps(1);
    release.send(()).unwrap();
    step_until(&mut h, "the recovery result", |a| {
        matches!(a.archives.job, Job::Created { .. })
    });
    {
        let a = &mut h.state_mut().archives;
        a.extract_dest = Some(d.path().join("extracted"));
        let scope = a.extract_scope().expect("a shown file");
        a.request_extract(scope);
    }
    step_until(&mut h, "the extract", |a| {
        matches!(a.archives.job, Job::Extracted { .. })
    });
    h.run_steps(1);
    close_event(&mut h);
    h.run_steps(2);
    assert_eq!(h.state().archives.tab, PageTab::Create);
    assert!(
        h.state().archives.kept_report_apart().is_some(),
        "premise: the report is kept apart from the result band"
    );
    support::widget(&h, Role::Button, DISMISS_REPORT_NAME).click();
    h.run_steps(2);
    assert_eq!(
        h.state().archives.kept_report_apart(),
        None,
        "the x took the click"
    );
    assert!(
        h.query_all_by_label_contains("Run the same create again to finish.")
            .next()
            .is_none(),
        "the report left Create"
    );
    close_event(&mut h);
    h.run_steps(1);
    assert_eq!(
        cancels(viewport_commands(&h)),
        0,
        "a dismissed report holds no close"
    );
}

/// Ruling C12: an open Pack dialog waits under a recovery report that a Stop and close brought up, so the report is on
/// top and its controls take clicks; Pack comes back, as it was, once the report is dismissed.
#[test]
fn pack_waits_under_a_recovery_report() {
    use egui::accesskit::Role;
    use sdc_gui::model::archives::Job;
    use sdc_gui::model::Dialog;
    use sdc_gui::ui::archives::DISMISS_NAME;
    use sdc_gui::ui::pack_dialog::TITLE;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(model());
    let release = held_moved_create(&mut h, d.path());
    {
        let m = &mut h.state_mut().model;
        m.open_pack_dialog();
        m.pack.draft.name = "Kept".into();
    }
    h.run_steps(2);
    close_event(&mut h);
    h.run_steps(3);
    support::widget(&h, Role::Button, "Stop and close").click();
    h.run_steps(1);
    assert!(h.state().archives.job_stopping(), "premise");
    release.send(()).unwrap();
    step_until(&mut h, "the recovery result", |a| {
        matches!(a.archives.job, Job::Created { .. })
    });
    for _ in 0..3 {
        h.run_steps(1);
        assert!(
            h.query_by_label(TITLE).is_none(),
            "Pack does not cover the report"
        );
        h.get_by_label_contains("Run the same create again to finish.");
    }
    assert!(!sent(&h, is_close));
    support::widget(&h, Role::Button, DISMISS_NAME).click();
    h.run_steps(3);
    assert!(
        matches!(h.state().archives.job, Job::Idle),
        "the report's x took the click"
    );
    h.get_by_label(TITLE);
    assert_eq!(h.state().model.dialog, Some(Dialog::Pack));
    assert_eq!(
        h.state().model.pack.draft.name,
        "Kept",
        "Pack is back as it was"
    );
}

/// Ruling C14: a recovery report sets aside only the Pack draft, never Pack's close question. With Pack running,
/// the first close shows the unseen report; the second asks about Pack above the report, and the answer works.
#[test]
fn a_recovery_report_never_hides_packs_close_question() {
    use egui::accesskit::Role;
    use sdc_gui::model::archives::{CreateFailure, Job, PageTab};
    use sdc_gui::model::{Dialog, PackState};
    app_data();
    let d = tempfile::tempdir().unwrap();
    let input = d.path().join("Mod");
    for i in 0..3u8 {
        let p = input.join(format!(r"textures\l\{i}.dds"));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, vec![i; 10_000]).unwrap();
    }
    let settings = sdc_gui::settings::GuiSettings {
        export_folder: Some(input),
        ..Default::default()
    };
    let mut h = app_harness::plain_harness(AppModel::new(settings, None, support::session()));
    let create = held_moved_create(&mut h, d.path());
    let (pack, hold) = std::sync::mpsc::channel::<()>();
    {
        let m = &mut h.state_mut().model;
        m.open_pack_dialog();
        m.pack.draft.dest = d.path().join("packed");
        m.pack.draft.name = "X".into();
        m.pack.hold_after_first_file = Some(hold);
        m.start_pack();
    }
    step_until(
        &mut h,
        "the first packed file",
        |a| matches!(a.model.pack_state(), PackState::Running { progress, .. } if progress.files_done == 1),
    );
    header::set_meshes_view(&h.ctx, false);
    h.run_steps(1);
    create.send(()).unwrap();
    step_until(&mut h, "the recovery result", |a| {
        matches!(
            a.archives.job,
            Job::Created {
                result: Err(CreateFailure::Moved(_)),
                ..
            }
        )
    });
    let report = "Run the same create again to finish.";
    assert!(!archives_on(&h), "premise: the report is not seen yet");
    let first = close_pass(&mut h, false);
    assert_eq!(cancels(&first), 1, "the first close is held");
    h.run_steps(2);
    assert!(archives_on(&h), "the first close shows the report");
    assert_eq!(h.state().archives.tab, PageTab::Create);
    h.get_by_label_contains(report);
    let second = close_pass(&mut h, false);
    assert_eq!(cancels(&second), 1, "Pack still runs, so the close is held");
    h.run_steps(2);
    assert_eq!(h.state().model.dialog, Some(Dialog::PackRunning));
    assert!(
        h.query_by_label("Pack is running").is_some(),
        "the Pack close question shows above the report"
    );
    h.get_by_label_contains(report);
    support::widget(&h, Role::Button, "Keep packing").click();
    h.run_steps(2);
    assert_eq!(
        h.state().model.dialog,
        Some(Dialog::Pack),
        "the answer went through"
    );
    assert!(h.state().model.pack.running(), "Pack keeps going");
    assert!(!sent(&h, is_close));
    h.get_by_label_contains(report);
    drop(pack);
}

/// L212: after "Stop the pack and close" the Pack window is no draft, so a recovery report doesn't hide its progress.
#[test]
fn a_stopping_pack_shows_over_a_recovery_report() {
    use sdc_gui::model::archives::{CreateFailure, Job};
    use sdc_gui::model::PackState;
    use sdc_gui::ui::pack_dialog::TITLE;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let input = d.path().join("Mod");
    for i in 0..3u8 {
        let p = input.join(format!(r"textures\l\{i}.dds"));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, vec![i; 10_000]).unwrap();
    }
    let settings = sdc_gui::settings::GuiSettings {
        export_folder: Some(input),
        ..Default::default()
    };
    let mut h = app_harness::plain_harness(AppModel::new(settings, None, support::session()));
    let create = held_moved_create(&mut h, d.path());
    let (pack, hold) = std::sync::mpsc::channel::<()>();
    {
        let m = &mut h.state_mut().model;
        m.open_pack_dialog();
        m.pack.draft.dest = d.path().join("packed");
        m.pack.draft.name = "X".into();
        m.pack.hold_after_first_file = Some(hold);
        m.start_pack();
    }
    step_until(
        &mut h,
        "the first packed file",
        |a| matches!(a.model.pack_state(), PackState::Running { progress, .. } if progress.files_done == 1),
    );
    create.send(()).unwrap();
    step_until(&mut h, "the recovery result", |a| {
        matches!(
            a.archives.job,
            Job::Created {
                result: Err(CreateFailure::Moved(_)),
                ..
            }
        )
    });
    close_pass(&mut h, false);
    h.run_steps(2);
    close_pass(&mut h, false);
    h.run_steps(2);
    support::widget(&h, egui::accesskit::Role::Button, "Stop the pack and close").click();
    h.run_steps(2);
    assert!(h.state().model.pack.stopping(), "premise");
    assert!(archives_on(&h), "premise: the report's view");
    assert!(h.query_by_label(TITLE).is_some(), "Pack's progress shows");
    drop(pack);
}

/// Note IQ5: a Pack stopping after a plain Cancel waits under a recovery report like the draft, so the report is not
/// counted as seen while the Pack window covers it.
#[test]
fn a_cancelled_pack_does_not_cover_an_unseen_recovery_report() {
    use sdc_gui::model::archives::{CreateFailure, Job};
    use sdc_gui::model::PackState;
    use sdc_gui::ui::pack_dialog::TITLE;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let input = d.path().join("Mod");
    for i in 0..3u8 {
        let p = input.join(format!(r"textures\l\{i}.dds"));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, vec![i; 10_000]).unwrap();
    }
    let settings = sdc_gui::settings::GuiSettings {
        export_folder: Some(input),
        ..Default::default()
    };
    let mut h = app_harness::plain_harness(AppModel::new(settings, None, support::session()));
    let create = held_moved_create(&mut h, d.path());
    let (pack, hold) = std::sync::mpsc::channel::<()>();
    {
        let m = &mut h.state_mut().model;
        m.open_pack_dialog();
        m.pack.draft.dest = d.path().join("packed");
        m.pack.draft.name = "X".into();
        m.pack.hold_after_first_file = Some(hold);
        m.start_pack();
    }
    step_until(
        &mut h,
        "the first packed file",
        |a| matches!(a.model.pack_state(), PackState::Running { progress, .. } if progress.files_done == 1),
    );
    h.state_mut().model.cancel_pack();
    create.send(()).unwrap();
    step_until(&mut h, "the recovery result", |a| {
        matches!(
            a.archives.job,
            Job::Created {
                result: Err(CreateFailure::Moved(_)),
                ..
            }
        )
    });
    h.run_steps(2);
    assert!(h.state().model.pack.stopping(), "premise");
    assert!(archives_on(&h), "premise: the report's view");
    assert!(
        h.query_by_label(TITLE).is_none(),
        "Pack does not cover the report"
    );
    let cmds = close_pass(&mut h, false);
    assert_eq!(cancels(&cmds), 1, "Pack still ends: {cmds:?}");
    h.run_steps(2);
    assert!(
        h.query_by_label(TITLE).is_some(),
        "a Pack stopping for the close shows its progress"
    );
    drop(pack);
}

/// Review r1 finding 3: a recovery report with no close waiting leaves the view the user chose alone.
#[test]
fn a_recovery_report_without_a_close_stays_off_screen() {
    use sdc_gui::model::archives::{CreateFailure, Job};
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(model());
    let release = held_moved_create(&mut h, d.path());
    header::set_meshes_view(&h.ctx, false);
    h.run_steps(1);
    assert!(!archives_on(&h), "premise: Textures shows");
    release.send(()).unwrap();
    step_until(&mut h, "the recovery result", |a| {
        matches!(
            a.archives.job,
            Job::Created {
                result: Err(CreateFailure::Moved(_)),
                ..
            }
        )
    });
    for _ in 0..3 {
        assert!(!archives_on(&h), "no close waited, so Textures stays");
        h.run_steps(1);
    }
}

#[test]
fn a_recovery_report_stays_reachable_after_stop_and_close() {
    use egui::accesskit::Role;
    use sdc_gui::model::archives::{CreateFailure, Job, Mark, PageTab};

    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(model());
    let release = held_moved_create(&mut h, d.path());
    close_event(&mut h);
    h.run_steps(2);
    support::widget(&h, Role::Button, "Stop and close").click();
    h.run_steps(1);
    assert!(h.state().archives.job_stopping());
    // fix-r1 F5: the user switches to Textures while the stopped Create finishes.
    header::set_meshes_view(&h.ctx, false);
    h.run_steps(1);
    assert!(!archives_on(&h), "premise: Textures shows");
    release.send(()).unwrap();
    step_until(&mut h, "the recovery result", |a| {
        matches!(a.archives.job, Job::Created { .. })
    });
    assert!(!sent(&h, is_close), "the recovery report must stay visible");
    assert!(archives_on(&h), "the recovery report brings Archives back");
    assert_eq!(h.state().archives.tab, PageTab::Create);
    let archives = &h.state().archives;
    let Job::Created {
        result: Err(CreateFailure::Moved(text)),
        ..
    } = &archives.job
    else {
        panic!("the result is the recovery failure");
    };
    assert!(text.lines().count() > 1, "a multi-line report: {text}");
    assert_eq!(
        archives.result_headline(),
        Some((Mark::Failed, text.lines().next().unwrap()))
    );
    assert!(
        archives.details_open(),
        "a recovery report opens its details"
    );
    h.get_by_label(text);
    h.get_by_label_contains("Run the same create again to finish.");
    // Review r1 finding 3: the report brought Archives up once; the user's next switch away stands.
    header::set_meshes_view(&h.ctx, false);
    for _ in 0..3 {
        h.run_steps(1);
        assert!(!archives_on(&h), "Textures stays once chosen again");
    }
    assert!(!sent(&h, is_close), "the pending close was cleared");
    close_event(&mut h);
    h.run_steps(1);
    assert!(!sent(&h, is_cancel_close), "a new close may proceed");
}

/// While an extract runs `SdcApp::ui` keeps frames coming, so its result lands with no input; once it is done the app
/// asks for none.
#[test]
fn a_running_archive_job_keeps_frames_coming() {
    use sdc_gui::model::archives::Job;
    use std::time::{Duration, Instant};
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(model());
    archive_open(&mut h, small_archive(d.path()));
    app_harness::quiet(&mut h);
    let poll = Duration::from_millis(50);
    let delay =
        |h: &app_harness::H| h.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    h.run_steps(1);
    assert_eq!(delay(&h), Duration::MAX, "premise: idle before the extract");
    let release = held_extract(&mut h, d.path().join("out"));
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(20));
        h.run_steps(1);
    }
    assert!(h.state().archives.job_running());
    assert!(
        delay(&h) <= poll,
        "a held extract asks for no frame: {:?}",
        delay(&h)
    );
    drop(release);
    let end = Instant::now() + Duration::from_secs(30);
    while !matches!(h.state().archives.job, Job::Extracted { .. }) {
        let wait = delay(&h);
        assert!(
            wait <= poll,
            "a running extract asks for no frame: {wait:?}"
        );
        assert!(Instant::now() < end, "the extract did not end within 30 s");
        std::thread::sleep(wait);
        h.run_steps(1);
    }
    for _ in 0..10 {
        h.run_steps(1);
    }
    assert_eq!(
        delay(&h),
        Duration::MAX,
        "a finished extract still asks for frames"
    );
}

#[test]
fn the_archives_open_folder_reaches_the_shell() {
    use sdc_gui::model::archives::Job;
    use sdc_gui::model::shell::ShellRequest;
    let d = tempfile::tempdir().unwrap();
    let dest = d.path().join("out");
    let mut h = app_harness::plain_harness(model());
    h.state_mut().shell_log = Some(vec![]);
    archive_open(&mut h, small_archive(d.path()));
    drop(held_extract(&mut h, dest.clone()));
    step_until(&mut h, "the extract", |a| {
        matches!(a.archives.job, Job::Extracted { .. })
    });
    h.run_steps(2);
    support::widget(&h, egui::accesskit::Role::Button, "Open folder").click();
    h.run_steps(2);
    assert_eq!(h.state().shell_log, Some(vec![ShellRequest::Open(dest)]));
    assert_eq!(h.state().archives.open_folder_request, None, "taken");
}

#[test]
fn open_folder_when_done_asks_the_shell() {
    use sdc_gui::model::archives::Job;
    use sdc_gui::model::shell::ShellRequest;
    let d = tempfile::tempdir().unwrap();
    let dest = d.path().join("out");
    let mut h = app_harness::plain_harness(model());
    h.state_mut().shell_log = Some(vec![]);
    archive_open(&mut h, small_archive(d.path()));
    h.state_mut().archives.open_when_done = true;
    drop(held_extract(&mut h, dest.clone()));
    step_until(&mut h, "the extract", |a| {
        matches!(a.archives.job, Job::Extracted { .. })
    });
    h.run_steps(2);
    assert_eq!(h.state().shell_log, Some(vec![ShellRequest::Open(dest)]));
    assert_eq!(h.state().archives.open_folder_request, None, "taken");
}

/// Archives has no Export control and no extract folder in the header: Extract and its destination are on the page.
#[test]
fn the_header_has_no_extract_or_export_control_in_archives() {
    use egui::accesskit::Role;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(support::opened(d.path()));
    app_harness::settle(&mut h, 3);
    let in_header = |h: &app_harness::H, what: &str| {
        let panel = support::panel(&h.ctx, "header");
        h.query_all_by_label_contains(what)
            .filter(|n| panel.contains_rect(n.rect()))
            .count()
    };
    assert!(in_header(&h, "Export") > 0, "premise: Textures exports");
    enter_archives(&mut h);
    app_harness::settle(&mut h, 2);
    assert_eq!(in_header(&h, "Export"), 0, "no Export control in Archives");
    assert_eq!(in_header(&h, "xtract"), 0, "no extract control");
    assert!(h
        .query_by_role_and_label(Role::Button, "Choose the extract folder")
        .is_none());
    assert_eq!(in_header(&h, "Save"), 0, "no Save control in Archives");
}

/// With a project open, the Archives header's controls (the view tabs and Settings…) share one row at 1,055 px.
#[test]
fn the_archives_header_is_one_row_at_1055() {
    use egui::accesskit::Role;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(support::opened(d.path()));
    h.set_size(egui::vec2(1055.0, 800.0));
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    app_harness::settle(&mut h, 2);
    let panel = support::panel(&h.ctx, "header");
    // The panel grows with a control that sticks out, so the width to fit is the window's.
    let window = h.ctx.content_rect().x_range();
    let ws: Vec<(String, egui::Rect)> = h
        .query_all_by_role(Role::Button)
        .chain(h.query_all_by_role(Role::ComboBox))
        // By height alone, so a control past either end is listed too.
        .filter(|n| panel.y_range().contains(n.rect().center().y))
        .map(|n| (n.accesskit_node().label().unwrap_or_default(), n.rect()))
        .collect();
    for (label, r) in &ws {
        assert!(
            window.contains(r.left()) && window.contains(r.right()),
            "{label} {r:?} runs off the window {window:?}"
        );
    }
    for kept in ["Archives view", "Settings…"] {
        assert!(ws.iter().any(|(l, _)| l == kept), "{kept} is drawn: {ws:?}");
    }
    assert!(!ws.iter().any(|(l, _)| l == "Save"), "no Save: {ws:?}");
    let rows: std::collections::BTreeSet<i32> = ws
        .iter()
        .map(|(_, r)| r.center().y.round() as i32)
        .collect();
    assert_eq!(rows.len(), 1, "one header row: {ws:?}");
    // Note KF: nothing stands before the first tab, so no separator is drawn there.
    let first = ws.iter().map(|(_, r)| r.left()).fold(f32::MAX, f32::min);
    let line = h.output().shapes.iter().any(|c| match &c.shape {
        egui::Shape::LineSegment { points: [a, b], .. } => {
            a.x == b.x && a.x < first && panel.contains(a.lerp(*b, 0.5))
        }
        _ => false,
    });
    assert!(!line, "a separator before the first tab at {first}");
}

/// The Extract row with a long folder: the destination button is cut, and nothing in the row overlaps or runs off the
/// window.
#[test]
fn the_extract_row_fits_a_long_folder() {
    use egui::accesskit::Role;
    app_data();
    for w in [640.0, 1055.0] {
        let d = tempfile::tempdir().unwrap();
        let mut h = app_harness::plain_harness(model());
        h.set_size(egui::vec2(w, 800.0));
        archive_open(&mut h, small_archive(d.path()));
        h.state_mut().archives.extract_dest = Some(LONG_FOLDER.into());
        app_harness::settle(&mut h, 3);
        let name = format!("Extract destination: {LONG_FOLDER}");
        let ws = [
            (
                "Extract",
                support::widget(&h, Role::Button, "Extract all 5 files").rect(),
            ),
            (
                "destination",
                support::widget(&h, Role::Button, &name).rect(),
            ),
            (
                "tick",
                support::widget(&h, Role::CheckBox, "Open folder when done").rect(),
            ),
        ];
        for (i, (a, ra)) in ws.iter().enumerate() {
            assert!(
                ra.right() <= w + 0.5,
                "at {w}: {a} {ra:?} runs off the window"
            );
            for (b, rb) in &ws[i + 1..] {
                assert!(
                    !ra.shrink(0.5).intersects(rb.shrink(0.5)),
                    "at {w}: {a} {ra:?} overlaps {b} {rb:?}"
                );
            }
        }
    }
}

/// The extract folder lives in the app for the session: neither the settings nor the layout hold it, so a restart
/// starts with none.
#[test]
fn the_extract_folder_is_not_saved() {
    app_data();
    let d = tempfile::tempdir().unwrap();
    let m = support::opened(d.path());
    let root = m.root.clone().unwrap();
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    enter_archives(&mut h);
    let folder = d.path().join("Extract here");
    h.state_mut().archives.extract_dest = Some(folder.clone());
    app_harness::settle(&mut h, 2);
    let ctx = h.ctx.clone();
    h.state_mut()
        .sync_layout_at(&ctx, std::time::Instant::now());
    h.state_mut().model.save_settings();
    let settings = h.state().model.settings.clone();
    let text = toml::to_string(&settings).unwrap();
    assert!(!text.contains("Extract here"), "{text}");
    let mut m = AppModel::new(settings, None, support::session());
    m.open_folder(root);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let h = app_harness::restored_harness(m);
    assert_eq!(h.state().archives.extract_dest, None);
}

/// The Archives page on the Create tab with a folder and a destination, no rules, and its first count ready.
fn counted_create_page() -> (app_harness::H, tempfile::TempDir) {
    use sdc_gui::model::archives::{PageTab, SurveyShown};
    let mut h = app_harness::plain_harness(model());
    enter_archives(&mut h);
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("Counted");
    std::fs::create_dir_all(input.join("meshes")).unwrap();
    std::fs::write(input.join("meshes").join("a.nif"), b"x").unwrap();
    let dest = dir.path().join("out");
    std::fs::create_dir_all(&dest).unwrap();
    let a = &mut h.state_mut().archives;
    a.set_tab(PageTab::Create);
    a.set_create_input(input);
    a.create.dest = Some(dest);
    step_until(&mut h, "the first count", |app| {
        matches!(app.archives.survey_shown(), SurveyShown::Ready(_))
    });
    assert_eq!(h.state().archives.surveys_started(), 1);
    (h, dir)
}

/// Note IN17: coming back to the Create tab counts the folder again; nothing watches it meanwhile.
#[test]
fn entering_create_counts_again() {
    use sdc_gui::model::archives::{PageTab, SurveyShown};
    let (mut h, _dir) = counted_create_page();
    h.run_steps(5);
    assert_eq!(
        h.state().archives.surveys_started(),
        1,
        "no timer counts again"
    );
    h.state_mut().archives.set_tab(PageTab::Browse);
    h.run_steps(3);
    h.state_mut().archives.set_tab(PageTab::Create);
    step_until(&mut h, "the second count", |app| {
        matches!(app.archives.survey_shown(), SurveyShown::Ready(_))
    });
    assert_eq!(h.state().archives.surveys_started(), 2);
}

/// Note IN17: coming back to the Archives view from another view counts the folder again.
#[test]
fn entering_archives_counts_again() {
    use sdc_gui::model::archives::SurveyShown;
    let (mut h, _dir) = counted_create_page();
    header::set_archives_view(&h.ctx, false);
    h.run_steps(3);
    assert!(!archives_on(&h), "premise: the view is left");
    enter_archives(&mut h);
    step_until(&mut h, "the second count", |app| {
        matches!(app.archives.survey_shown(), SurveyShown::Ready(_))
    });
    assert_eq!(h.state().archives.surveys_started(), 2);
}

/// Note IM7: a survey counts only while the Archives view is on screen.
#[test]
fn leaving_the_page_cancels_the_survey() {
    use sdc_gui::model::archives::{PageTab, SurveyShown};
    let mut h = app_harness::plain_harness(model());
    enter_archives(&mut h);
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("Counted");
    std::fs::create_dir_all(&input).unwrap();
    std::fs::write(input.join("a.psd"), b"x").unwrap();
    let dest = dir.path().join("out");
    std::fs::create_dir_all(&dest).unwrap();
    let (_release, hold) = std::sync::mpsc::channel();
    let (exited, exit) = std::sync::mpsc::channel();
    let a = &mut h.state_mut().archives;
    a.set_tab(PageTab::Create);
    a.set_create_input(input);
    a.create.dest = Some(dest);
    a.create.exclude_text = "*.psd".into();
    a.hold_survey = Some(hold);
    a.survey_exited = Some(exited);
    step_until(
        &mut h,
        "the held count",
        |app| matches!(app.archives.survey_shown(), SurveyShown::Counting(n) if n > 0),
    );
    header::set_archives_view(&h.ctx, false);
    h.run_steps(2);
    exit.recv_timeout(std::time::Duration::from_secs(5))
        .expect("the count ends when the page is left");
    h.run_steps(3);
    assert!(matches!(
        h.state().archives.survey_shown(),
        SurveyShown::Off
    ));
    assert_eq!(h.state().archives.surveys_started(), 1);
}

/// Review 9b-2: a set box waits in Textures while another view has the window (a close asked under a running extract
/// goes to Archives). The shortcuts work in a view that does not draw it, and it is still there on the way back.
fn refusal_left_in_textures(archives: bool) {
    use egui::accesskit::Role;
    use sdc_gui::model::archives::Job;
    use sdc_gui::ui::archives::CLOSE_QUESTION;
    use sdc_gui::ui::sets_column::Pending;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness::plain_harness(support::opened(&d.path().join("project")));
    app_harness::settle(&mut h, 3);
    let mut release = None;
    if archives {
        archive_open(&mut h, small_archive(d.path()));
        release = Some(held_extract(&mut h, d.path().join("out")));
        header::set_archives_view(&h.ctx, false);
    }
    let refused = Some(Pending::Refused("why".into()));
    h.state_mut().state.drops.pending.clone_from(&refused);
    h.run_steps(2);
    h.get_by_label("Can't do that");
    if archives {
        close_event(&mut h);
        h.run_steps(2);
        h.get_by_label(CLOSE_QUESTION);
        support::widget(&h, Role::Button, "Keep going").click();
    } else {
        header::set_meshes_view(&h.ctx, true);
    }
    h.run_steps(3);
    assert_eq!(archives_on(&h), archives, "premise");
    assert_eq!(header::meshes_view_active(&h.ctx), !archives, "premise");
    assert!(h.query_by_label(CLOSE_QUESTION).is_none());
    assert!(h.query_by_label("Can't do that").is_none());
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run_steps(2);
    assert!(
        h.state().model.nav.palette.is_some(),
        "Ctrl+K, archives: {archives}"
    );
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert!(h.state().model.nav.palette.is_none(), "premise");
    header::set_archives_view(&h.ctx, false);
    header::set_meshes_view(&h.ctx, false);
    h.run_steps(2);
    assert_eq!(h.state().state.drops.pending, refused);
    h.get_by_label("Can't do that");
    if let Some(release) = release {
        release.send(()).unwrap();
        step_until(&mut h, "the job's end", |a| {
            matches!(a.archives.job, Job::Extracted { .. })
        });
    }
}

#[test]
fn a_refusal_left_in_textures_blocks_no_keys_in_archives() {
    refusal_left_in_textures(true);
}

#[test]
fn a_refusal_left_in_textures_blocks_no_keys_in_meshes() {
    refusal_left_in_textures(false);
}

/// F26: a folder dropped on the Meshes view waits for the field being typed in, then asks about that edit.
#[test]
fn a_folder_dropped_on_the_meshes_view_waits_for_the_typed_field() {
    use egui::accesskit::Role;
    use sdc_gui::model::Dialog;
    app_data();
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let other = support::opened(b.path()).root.unwrap();
    let mut m = support::opened(a.path());
    m.save().unwrap();
    let root = m.root.clone();
    let mut h = app_harness::plain_harness(m);
    header::set_meshes_view(&h.ctx, true);
    app_harness::settle(&mut h, 3);
    h.state_mut().model.open_json_editor();
    app_harness::settle(&mut h, 3);
    assert!(header::meshes_view_active(&h.ctx), "premise: over Meshes");
    h.get_by_role_and_label(Role::TextInput, "JSON file name")
        .click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::TextInput, "JSON file name")
        .type_text("My Pack");
    h.run_steps(3);
    drop_paths(&mut h, &[&other]);
    h.run_steps(8);
    let m = &h.state().model;
    assert_eq!(m.root, root, "A asks first");
    assert!(matches!(m.dialog, Some(Dialog::OpenUnsaved(_))));
    assert_eq!(
        m.sets_doc.as_ref().unwrap().json_name().as_deref(),
        Some("My Pack")
    );
}

/// **Don't save** takes an open Rename with the edits, so the question says so before it is pressed.
#[test]
fn the_save_question_says_that_dont_save_closes_an_open_rename() {
    use sdc_gui::model::rename::{RenameDialog, RenameMode};
    use sdc_gui::model::Dialog;
    app_data();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened(d.path());
    support::decide_all(&mut m);
    m.save().unwrap();
    m.set_field("landscape/leaf.png", "format", serde_json::json!("rgba8"));
    support::idle(&mut m);
    let mut h = app_harness::plain_harness(m);
    app_harness::settle(&mut h, 3);
    h.state_mut().model.dialog = Some(Dialog::Rename(RenameDialog {
        mode: RenameMode::Inputs,
        keys: vec!["landscape/leaf.png".into()],
        ..RenameDialog::default()
    }));
    h.run_steps(3);
    assert_eq!(cancels(&close_pass(&mut h, false)), 1, "held");
    h.run_steps(2);
    h.get_by_label("Don't save also closes the open Rename dialog without applying it.");
}

/// A dialog with typed text that the export question covers is there again when the export ends under the question,
/// and after **Stop the export and close** when a later question keeps the window.
#[test]
fn a_covered_form_outlives_the_export_that_the_close_waits_for() {
    use engine::api::{BatchSummary, CancelToken};
    use sdc_gui::model::rename::{RenameDialog, RenameMode};
    use sdc_gui::model::Dialog;
    app_data();
    for stop in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = support::opened(d.path());
        support::decide_all(&mut m);
        m.save().unwrap();
        m.presets_model()
            .new_preset(engine::config::Target::Vanilla);
        let mut h = app_harness::plain_harness(m);
        app_harness::settle(&mut h, 3);
        let m = &mut h.state_mut().model;
        m.export.running = Some(CancelToken::default());
        m.dialog = Some(Dialog::Rename(RenameDialog {
            mode: RenameMode::Inputs,
            keys: vec!["landscape/leaf.png".into()],
            typed: [("landscape/leaf.png".into(), "landscape/oak.png".into())].into(),
            ..RenameDialog::default()
        }));
        h.run_steps(3);
        let typed = h.state().model.dialog.clone();
        assert_eq!(cancels(&close_pass(&mut h, false)), 1, "held");
        h.run_steps(2);
        if stop {
            h.get_by_label("Stop the export and close").click();
            h.run_steps(4);
        }
        h.state_mut()
            .model
            .queue_export_done(Ok(BatchSummary::default()));
        h.run_steps(if stop { 1 } else { 4 });
        if stop {
            // The frame after the export's end is the close the user asked for, at its next question.
            assert_eq!(
                cancels(&close_pass(&mut h, false)),
                1,
                "the preset holds it"
            );
            h.run_steps(2);
            h.get_by_label("Keep open").click();
            h.run_steps(4);
        }
        assert_eq!(h.state().model.dialog, typed, "stop {stop}");
    }
}

/// What was typed or ticked is there after **Keep open**, also after **Don't save** and a later question; a form
/// about the dropped documents is gone.
#[test]
fn typed_values_outlive_dont_save_and_a_later_keep_open() {
    use sdc_gui::model::rename::{RenameDialog, RenameMode};
    use sdc_gui::model::set_json_copy::{JsonGroup, JsonRow};
    use sdc_gui::model::Dialog;
    app_data();
    let row = |key: &str| JsonRow {
        group: JsonGroup::Pgp,
        key: key.into(),
        label: key.into(),
        value: serde_json::json!(0.5),
    };
    let ticks = Dialog::CopySetJson {
        source: "landscape/rock01".into(),
        paste: false,
        to: vec!["landscape/leaf".into()],
        rows: vec![
            (row("specular_level"), false),
            (row("roughness_scale"), true),
        ],
    };
    let rename = Dialog::Rename(RenameDialog {
        mode: RenameMode::Inputs,
        keys: vec!["landscape/leaf.png".into()],
        typed: [("landscape/leaf.png".into(), "landscape/oak.png".into())].into(),
        ..RenameDialog::default()
    });
    for (form, edited, kept) in [
        (&ticks, false, true),
        (&Dialog::MakeMarker, true, true),
        (&rename, true, false),
        (&ticks, true, false),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = support::opened(d.path());
        support::decide_all(&mut m);
        m.save().unwrap();
        if edited {
            m.set_field("landscape/leaf.png", "format", serde_json::json!("rgba8"));
            support::idle(&mut m);
        }
        let on_disk = std::fs::read_to_string(m.root.clone().unwrap().join("sdc.toml")).unwrap();
        m.presets_model()
            .new_preset(engine::config::Target::Vanilla);
        let mut h = app_harness::plain_harness(m);
        app_harness::settle(&mut h, 3);
        if *form == Dialog::MakeMarker {
            h.state_mut().model.open_marker_dialog();
            h.state_mut().model.marker.rgb = [11, 22, 33];
            h.state_mut().model.marker.roughness = Some(0.25);
        }
        h.state_mut().model.dialog = Some(form.clone());
        h.run_steps(3);
        let before = h.state().model.dialog.clone();
        if edited {
            close_without_saving(&mut h, false);
        }
        assert_eq!(
            cancels(&close_pass(&mut h, false)),
            1,
            "the preset holds it"
        );
        h.run_steps(2);
        h.get_by_label("Keep open").click();
        h.run_steps(4);
        support::idle(&mut h.state_mut().model);
        let m = &h.state().model;
        assert_eq!(m.dialog, before.filter(|_| kept), "{edited}");
        assert_eq!(m.project.as_ref().unwrap().text(), on_disk);
        if *form == Dialog::MakeMarker {
            assert_eq!(
                (m.marker.rgb, m.marker.roughness),
                ([11, 22, 33], Some(0.25))
            );
        }
    }
}

#[cfg(windows)]
#[test]
fn a_pack_waits_for_the_look_before_it_releases_and_starts() {
    use egui::accesskit::Role;
    use sdc_gui::model::archives::Browse;
    use sdc_gui::model::PackState;
    let d = tempfile::tempdir().unwrap();
    let input = pack_input(d.path(), 1);
    let dest = d.path().join("out");
    let mut h = pack_harness(input);
    click_pack(&mut h, &dest, "Mod").unwrap();
    let bsa = only_bsa(&dest);
    open_in_browse(&mut h, bsa.clone());
    pack_input(d.path(), 2);
    let before = std::fs::read(&bsa).unwrap();
    let gate = std::sync::Arc::new(std::sync::Mutex::new(()));
    let looks = gate.clone();
    h.state_mut().archives.look_gate = Some(std::sync::Arc::new(move || drop(looks.lock())));
    for cancel in [true, false] {
        let held = gate.lock().unwrap();
        press_pack(&mut h, &dest, "Mod");
        h.run_steps(3);
        h.get_by_label("Checking the folder…");
        assert!(!h.state().model.pack.running(), "no answer yet");
        assert!(
            matches!(h.state().archives.browse, Browse::Open(_)),
            "nothing is released before the answer"
        );
        h.state_mut().model.pack_clicked();
        h.run_steps(2);
        assert!(!h.state().model.pack.running(), "a second click");
        assert!(h.state_mut().model.request_close(), "a look holds no close");
        if cancel {
            h.get_by_role_and_label(Role::Button, "Cancel").click();
            h.run_steps(3);
            drop(held);
            let start = std::time::Instant::now();
            step_until(&mut h, "the old answer", |_| {
                start.elapsed() > std::time::Duration::from_millis(500)
            });
            assert!(matches!(h.state().model.pack_state(), PackState::Editing));
            assert!(matches!(h.state().archives.browse, Browse::Open(_)));
            assert_eq!(std::fs::read(&bsa).unwrap(), before);
        } else {
            drop(held);
            step_until(&mut h, "the answer", |a| {
                !matches!(a.model.pack_state(), PackState::Checking(_))
            });
            pack_done(&mut h).unwrap();
            assert!(matches!(h.state().archives.browse, Browse::Empty));
            assert_ne!(std::fs::read(&bsa).unwrap(), before);
        }
    }
}

#[test]
fn a_pack_or_create_with_no_thread_to_check_with_says_so() {
    use sdc_gui::model::archives::PageTab;
    use sdc_gui::model::PackState;
    let d = tempfile::tempdir().unwrap();
    let input = pack_input(d.path(), 1);
    let dest = d.path().join("out");
    let mut h = pack_harness(input.clone());
    let said = |h: &app_harness::H| {
        h.state()
            .model
            .messages
            .entries()
            .filter(|e| e.text.contains("could not start a thread"))
            .count()
    };
    h.state_mut().archives.fail_look_in = Some(0);
    press_pack(&mut h, &dest, "Mod");
    h.run_steps(4);
    assert!(matches!(h.state().model.pack_state(), PackState::Editing));
    assert_eq!(said(&h), 1, "Pack");
    h.state_mut().model.close_pack_result();
    let a = &mut h.state_mut().archives;
    a.set_tab(PageTab::Create);
    a.set_create_input(input);
    a.fail_look_in = Some(0);
    a.start_create();
    h.run_steps(4);
    assert!(!h.state().archives.job_running());
    assert_eq!(said(&h), 2, "Create");
}

#[test]
fn a_minimized_window_starts_the_pack_it_waited_for() {
    let d = tempfile::tempdir().unwrap();
    let input = pack_input(d.path(), 1);
    let dest = d.path().join("out");
    let mut h = pack_harness(input);
    let gate = std::sync::Arc::new(std::sync::Mutex::new(()));
    let looks = gate.clone();
    h.state_mut().archives.look_gate = Some(std::sync::Arc::new(move || drop(looks.lock())));
    let held = gate.lock().unwrap();
    press_pack(&mut h, &dest, "Mod");
    h.run_steps(3);
    assert!(!h.state().model.pack.running(), "premise: waiting");
    drop(held);
    let mut raw = minimized_close();
    for v in raw.viewports.values_mut() {
        v.events.clear();
    }
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !h.state().model.pack.running() {
        app_harness::logic_only(&mut h, &raw);
        assert!(std::time::Instant::now() < end, "no pack while minimized");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// M4: a close that waited for a job's end also waits for the Open folder look, but not for ever.
#[test]
fn a_close_waits_a_little_for_the_open_folder_look() {
    use engine::api::{BatchSummary, CancelToken};
    for answers in [true, false] {
        app_data();
        let d = tempfile::tempdir().unwrap();
        let mut h = app_harness::plain_harness(model());
        app_harness::settle(&mut h, 3);
        let gate = std::sync::Arc::new(std::sync::Mutex::new(()));
        let looks = gate.clone();
        h.state_mut().shell_log = Some(vec![]);
        h.state_mut().archives.look_gate = Some(std::sync::Arc::new(move || drop(looks.lock())));
        // With an answer to come, a wait no slow machine can use up; without one, the real half second.
        if answers {
            h.state_mut().archives.open_wait = Some(std::time::Duration::from_secs(600));
        }
        let held = gate.lock().unwrap();
        let m = &mut h.state_mut().model;
        m.export.running = Some(CancelToken::default());
        m.queue_export_done(Ok(BatchSummary::default()));
        h.state_mut().archives.open_folder_request = Some(d.path().to_path_buf());
        close_pass(&mut h, true);
        h.run_steps(1);
        if answers {
            assert!(!sent(&h, is_close), "closed before the look");
        }
        let held = if answers {
            drop(held);
            None
        } else {
            Some(held)
        };
        let start = std::time::Instant::now();
        loop {
            h.run_steps(1);
            if sent(&h, is_close) {
                break;
            }
            assert!(
                start.elapsed() < std::time::Duration::from_secs(30),
                "no close"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let opened = h.state().shell_log.as_ref().is_some_and(|l| !l.is_empty());
        assert_eq!(opened, answers);
        drop(held);
    }
}

#[test]
fn a_wanted_folder_yields_to_close_archives_and_the_palette() {
    app_data();
    for case in ["close", "archives", "palette"] {
        let d = tempfile::tempdir().unwrap();
        let other = support::mod_folder(&d.path().join("other"));
        let mut h = app_harness::plain_harness(support::opened(&d.path().join("project")));
        let root = h.state().model.root.clone();
        match case {
            "archives" => {
                enter_archives(&mut h);
                h.state_mut().archives.close_question = true;
            }
            "palette" => palette_search(&mut h, "rock"),
            _ => close_event(&mut h),
        }
        let ctx = h.ctx.clone();
        let model = &mut h.state_mut().model;
        model.open_recent(&ctx, other.clone());
        model.recent.wait_for_answers(1);
        model.poll_recent();
        h.run_steps(3);
        assert_eq!(h.state().model.root, root, "{case}");
        assert!(
            h.state()
                .model
                .messages
                .entries()
                .any(|e| e.text.contains(&other.display().to_string())),
            "{case}"
        );
    }
}

#[test]
fn a_wanted_folder_leaves_archives_replace_unanswered() {
    let d = tempfile::tempdir().unwrap();
    let (mut h, archive) = asked_app(d.path());
    let other = support::mod_folder(&d.path().join("other"));
    let ctx = h.ctx.clone();
    let m = &mut h.state_mut().model;
    m.open_recent(&ctx, other.clone());
    m.recent.wait_for_answers(1);
    h.run_steps(4);
    assert!(h.state().model.root.is_none());
    assert!(archives_on(&h) && h.state().archives.asked());
    assert!(h
        .state()
        .model
        .messages
        .entries()
        .any(|e| e.text.contains(&other.display().to_string())));
    assert_eq!(std::fs::read(&archive).unwrap(), b"old archive");
}

/// bug-251: a Mod folder choice that a job makes the page throw away is told, once; a drop that chooses no folder, and
/// one with no job, say nothing.
#[test]
fn a_folder_choice_thrown_away_for_a_job_is_told() {
    use sdc_gui::model::archives::PageTab;
    use std::sync::{Arc, Mutex};
    let d = tempfile::tempdir().unwrap();
    let (input, other) = (d.path().join("In"), d.path().join("Other"));
    std::fs::create_dir_all(input.join("meshes")).unwrap();
    std::fs::write(input.join("meshes").join("a.nif"), b"x").unwrap();
    std::fs::create_dir(&other).unwrap();
    let file = input.join("meshes").join("a.nif");
    // When the drop is made and answers, what it holds, and the lines that say so.
    for (when, dropped, lines) in [
        ("idle", &other, 0),
        ("running", &other, 1),
        ("running", &file, 0),
        ("checking", &other, 1),
        ("started", &other, 1),
        ("started", &file, 0),
    ] {
        let mut h = app_harness::plain_harness(model());
        app_harness::settle(&mut h, 1);
        let gates: [Arc<Mutex<()>>; 2] = Default::default();
        let held_create = gates[0].lock().unwrap();
        let held_drop = gates[1].lock().unwrap();
        let hold = |gate: &Arc<Mutex<()>>| {
            let gate = gate.clone();
            Some(Arc::new(move || drop(gate.lock())) as Arc<dyn Fn() + Send + Sync>)
        };
        let m = &mut h.state_mut().archives;
        m.set_tab(PageTab::Create);
        m.set_create_input(input.clone());
        m.create.dest = Some(d.path().join(format!("out {when} {lines}")));
        match when {
            "running" => {
                let options = vfs::archive::CreateOptions {
                    input: input.clone(),
                    name: "In".into(),
                    dest: d.path().join("out"),
                    max_size: 1 << 30,
                    mode: vfs::archive::Mode::Lz4,
                    loader_plugin: false,
                    exclude: vec![],
                    exclude_except: vec![],
                    exclude_files: vec![],
                };
                m.show_question_for_tests(options, vec![]);
            }
            "checking" | "started" => {
                m.look_gate = hold(&gates[0]);
                m.start_create();
                assert!(m.create_checking(), "guard: the run waits to start");
            }
            _ => {}
        }
        m.look_gate = hold(&gates[1]);
        m.drop_folders(std::slice::from_ref(dropped));
        m.look_gate = None;
        if when == "started" {
            drop(held_create);
            let end = Instant::now() + Duration::from_secs(30);
            while h.state().archives.create_checking() {
                assert!(Instant::now() < end, "the run never started");
                app_harness::settle(&mut h, 1);
            }
            drop(held_drop);
            app_harness::settle(&mut h, 10);
        } else {
            drop(held_drop);
            app_harness::settle(&mut h, 10);
            drop(held_create);
            app_harness::settle(&mut h, 5);
        }
        let said = (h.state().model.messages.entries())
            .filter(|e| e.text.contains("folder choice was not used"))
            .count();
        assert_eq!(said, lines, "{when} {}", dropped.display());
    }
}

/// Note QG3: each choice thrown away is told, whichever look answers first, and when one poll takes both answers.
#[test]
fn every_folder_choice_thrown_away_is_told_in_either_order() {
    use sdc_gui::model::archives::PageTab;
    use std::sync::{Arc, Mutex};
    let d = tempfile::tempdir().unwrap();
    for first in [Some(0), Some(1), None] {
        let mut h = app_harness::plain_harness(model());
        app_harness::settle(&mut h, 1);
        let gates: [Arc<Mutex<()>>; 2] = Default::default();
        let mut held = gates.each_ref().map(|g| Some(g.lock().unwrap()));
        let m = &mut h.state_mut().archives;
        m.set_tab(PageTab::Create);
        let options = vfs::archive::CreateOptions {
            input: d.path().to_path_buf(),
            name: "In".into(),
            dest: d.path().join("out"),
            max_size: 1 << 30,
            mode: vfs::archive::Mode::Lz4,
            loader_plugin: false,
            exclude: vec![],
            exclude_except: vec![],
            exclude_files: vec![],
        };
        m.show_question_for_tests(options, vec![]);
        // Each look keeps its hook until its answer is queued.
        let looks = gates.each_ref().map(|gate| {
            let gate = gate.clone();
            let hook: Arc<dyn Fn() + Send + Sync> = Arc::new(move || drop(gate.lock()));
            let look = Arc::downgrade(&hook);
            m.look_gate = Some(hook);
            m.drop_folders(&[d.path().to_path_buf()]);
            m.look_gate = None;
            look
        });
        match first {
            Some(first) => {
                for i in [first, 1 - first] {
                    held[i] = None;
                    app_harness::settle(&mut h, 10);
                }
            }
            None => {
                held = [None, None];
                // Both answers are in before the one frame that polls them.
                let end = Instant::now() + Duration::from_secs(30);
                while looks.iter().any(|l| l.strong_count() > 0) {
                    assert!(Instant::now() < end, "the looks never answered");
                    std::thread::yield_now();
                }
                h.step();
            }
        }
        let said = (h.state().model.messages.entries())
            .filter(|e| e.text.contains("folder choice was not used"))
            .count();
        assert_eq!(said, 2, "first look {first:?}");
    }
}
