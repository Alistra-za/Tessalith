//! Note RA: what the centre and the settings window show for a click, with the preview on and off. No GPU: the mesh's
//! view is its frame's node, or `PREPARING` until its first fingerprint is ready.
use crate::support;
use eframe::egui::{self, accesskit::Role};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use sdc_gui::app::SdcApp;
use sdc_gui::model::set_preview::{SetPreview, DEFAULT_CAP};
use sdc_gui::model::sets::{views, SetView};
use sdc_gui::model::viewport3d::FRAME_LABEL;
use sdc_gui::model::{AppModel, Selection, SetTarget};
use sdc_gui::ui::set_preview::{settings_window_id, PREPARING};
use sdc_gui::ui::State;
use support::*;

type H = Harness<'static, (AppModel, State)>;

const ROCK: &str = "landscape/rock01";

/// The harness with a preview that can draw. It isn't settled: the mesh never goes idle, so tests use `run_steps`.
fn harness(m: AppModel, w: f32) -> H {
    let state = State {
        set3d: SetPreview::new(None, DEFAULT_CAP),
        ..State::default()
    };
    harness_with(m, state, w)
}

fn harness_with(m: AppModel, state: State, w: f32) -> H {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(w, 900.0))
        .build_ui_state(
            |ui, (m, s): &mut (AppModel, State)| sdc_gui::ui::draw_with(ui, m, s),
            (m, state),
        );
    settle(&mut h);
    h
}

fn settle(h: &mut H) {
    for _ in 0..3 {
        h.run_steps(3);
        let (m, s) = h.state_mut();
        s.set3d.poll(&*m);
    }
    h.run_steps(2);
}

fn view(m: &AppModel, id: &str) -> SetView {
    views(m).iter().find(|v| v.id == id).unwrap().clone()
}

fn select(m: &mut AppModel, id: &str) {
    let t = SetTarget::view(&view(m, id));
    m.select_target(t);
}

fn mesh_up(h: &H) -> bool {
    h.query_by_label(FRAME_LABEL).is_some() || h.query_by_label(PREPARING).is_some()
}

fn slot_rows(h: &H) -> bool {
    h.query_by_label("Slot commands…").is_some()
}

fn window_open(h: &H) -> bool {
    h.ctx.memory(|m| {
        m.areas()
            .visible_layer_ids()
            .iter()
            .any(|l| l.id == settings_window_id())
    })
}

fn card(h: &H, id: &str) -> egui::Rect {
    h.get_by_label_contains(&format!("Set {id}, position "))
        .rect()
}

fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// Without a graphics device nothing can draw a mesh, whatever the saved setting says.
#[test]
fn without_a_graphics_device_a_set_shows_its_slots() {
    let model = |d: &std::path::Path| {
        let mut m = pbr_opened_plain(d);
        select(&mut m, ROCK);
        m.settings.set_view_3d = true;
        m.settings.set_settings_open = true;
        m
    };
    let check = |h: &H, what: &str| {
        assert!(slot_rows(h), "{what}: the slot rows");
        assert!(!mesh_up(h), "{what}: no mesh");
        for l in ["2D", "3D"] {
            assert!(h.query_by_label(l).is_none(), "{what}: no {l} switch");
        }
        assert!(!window_open(h), "{what}: no settings window");
    };
    let d = tempfile::tempdir().unwrap();
    let mut app = SdcApp::new(model(d.path())).with_render_state(None);
    let m = std::mem::replace(&mut app.model, AppModel::placeholder(Default::default()));
    let state = std::mem::take(&mut app.state);
    assert!(state.set3d.enabled, "premise: the app's own preview");
    check(&harness_with(m, state, 1400.0), "the app without a device");
    let d = tempfile::tempdir().unwrap();
    check(
        &harness_with(model(d.path()), State::default(), 1400.0),
        "a disabled preview",
    );
}

/// The columns draw before the centre, so a set chosen in one is what the centre shows in that same frame.
#[test]
fn the_centre_changes_in_the_frame_of_the_click() {
    for focused in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = pbr_opened_plain(d.path());
        m.clear_selection();
        m.settings.set_view_3d = true;
        let mut h = harness(m, 1400.0);
        let at = card(&h, ROCK).left_top() + egui::vec2(30.0, 6.0);
        if focused {
            h.get_by_role_and_label(Role::TextInput, "Search sets")
                .click();
            h.run_steps(2);
            assert!(h.ctx.egui_wants_keyboard_input(), "premise: a field");
        }
        h.hover_at(at);
        h.run_steps(2);
        // One pass a frame: egui may draw a frame again when its layout is new, which would hide a wrong first pass.
        h.ctx
            .options_mut(|o| o.max_passes = std::num::NonZeroUsize::MIN);
        // In one frame: then the field still has the focus on the release, and the click waits for its commit.
        for pressed in [true, false] {
            h.input_mut().events.push(button(at, pressed));
        }
        let mut frames = 0;
        while h.state().0.selection == Selection::None {
            assert!(frames < 4, "focused {focused}: the click selects the set");
            h.step();
            frames += 1;
        }
        assert_eq!(frames, if focused { 2 } else { 1 }, "focused {focused}");
        assert!(
            mesh_up(&h) && !slot_rows(&h),
            "focused {focused}: the first frame with the set shows its mesh"
        );
    }
}
