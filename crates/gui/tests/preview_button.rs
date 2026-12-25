//! Note RA: what the centre and the settings window show for a click, with the preview on and off. No GPU: the mesh's
//! view is its frame's node, or `PREPARING` until its first fingerprint is ready.
use crate::support;
use eframe::egui::{self, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use engine::config::Subtype;
use sdc_gui::app::SdcApp;
use sdc_gui::model::bulk::MenuAction;
use sdc_gui::model::set_preview::{SetPreview, DEFAULT_CAP};
use sdc_gui::model::sets::{views, SetView, SlotCommand, SlotFill, SlotKind};
use sdc_gui::model::viewport3d::FRAME_LABEL;
use sdc_gui::model::{AppModel, CentreTab, Selection, SetTarget};
use sdc_gui::ui::set_preview::{settings_window_id, PREPARING, SETTINGS_BUTTON};
use sdc_gui::ui::State;
use serde_json::json;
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
        .with_step_dt(0.02)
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

// ---- a picture on a card, with the mesh up ----

const LEAF: &str = "landscape/leaf";
const DIFFUSE: &str = "landscape/rock01.png";
const WALL: &str = "arch/wall";
const MOSS: &str = "arch/moss";
const WALL_N: &str = "arch/wall_n.png";
/// Over the centre and under its header: at its default place the window covers the cards these tests click.
const WINDOW: Option<[f32; 4]> = Some([800.0, 230.0, 460.0, 600.0]);
/// What the settings window is called while it shows the set's settings alone.
const SET_TITLE: &str = "TruePBR settings";

/// rock01 on its mesh, with the settings window open or not.
fn on_mesh(dir: &std::path::Path, window: bool) -> AppModel {
    let mut m = pbr_opened_plain(dir);
    select(&mut m, ROCK);
    m.settings.set_view_3d = true;
    m.settings.set_settings_open = window;
    m.settings.layout.settings_window = WINDOW;
    open_texture_groups(&mut m);
    m
}

/// moss borrows wall's normal, on its mesh. The two sets have different settings, and wall's files go elsewhere.
pub(crate) fn borrower_on_mesh(dir: &std::path::Path) -> AppModel {
    let mut m = no_albedo_pair_with(dir, &[("moss.png", [60, 120, 60], Subtype::PbrAlbedo)]);
    m.edit_docs("t", None, true, |_, s| s.set_borrow(MOSS, 2, Some(WALL)));
    idle(&mut m);
    m.set_json_value(WALL, "rename", Some(json!(r"textures\stone\other")));
    idle(&mut m);
    m.set_json_value(WALL, "specular_level", Some(json!(0.9)));
    m.set_json_value(MOSS, "specular_level", Some(json!(0.2)));
    idle(&mut m);
    assert!(matches!(
        view(&m, MOSS).slots.get(&SlotKind::Normal),
        Some(SlotFill::Borrowed { item, .. }) if item == WALL_N
    ));
    select(&mut m, MOSS);
    m.settings.set_view_3d = true;
    m.settings.set_settings_open = true;
    m.settings.layout.settings_window = WINDOW;
    open_texture_groups(&mut m);
    m
}

/// The picture named `label` on `set`'s card.
fn chip<'a>(h: &'a H, set: &str, label: &'a str) -> Node<'a> {
    let card = card(h, set);
    let mut on = h
        .query_all_by_label(label)
        .filter(|n| card.contains_rect(n.rect()));
    let n = on.next().unwrap_or_else(|| panic!("no {label} on {set}"));
    assert!(on.next().is_none(), "one {label} on {set}");
    n
}

/// Long enough for the next click to be one of its own, with the mesh following the selection.
fn rest(h: &mut H) {
    h.run_steps(20);
    let (m, s) = h.state_mut();
    s.set3d.poll(&*m);
    h.run_steps(4);
}

fn window(h: &H) -> egui::Rect {
    assert!(window_open(h), "the settings window is open");
    h.ctx.memory(|m| m.area_rect(settings_window_id())).unwrap()
}

/// The settings window's title.
fn title(h: &H) -> String {
    let w = window(h);
    let mut found: Vec<_> = h
        .query_all_by_label_contains(" settings")
        .filter(|n| w.contains(n.rect().center()) && n.rect().top() < w.top() + 30.0)
        .filter_map(|n| n.accesskit_node().label().or(n.accesskit_node().value()))
        .collect();
    found.sort();
    found.dedup();
    assert_eq!(found.len(), 1, "one title: {found:?}");
    found.remove(0)
}

/// The Mipmaps tick is on every texture's settings panel, and on nothing else.
fn mip_ticks(h: &H) -> Vec<(egui::Rect, bool)> {
    h.query_all_by_role_and_label(Role::CheckBox, "Mipmaps")
        .map(|n| (n.rect(), n.accesskit_node().is_disabled()))
        .collect()
}

/// `set` is on its mesh in the centre and `file`'s settings are in the window, nowhere else.
#[track_caller]
fn assert_picked(h: &H, set: &str, file: &str) {
    assert_eq!(title(h), format!("{file} settings"));
    assert_set_on_mesh(h, set);
    let ticks = mip_ticks(h);
    assert_eq!(ticks.len(), 1, "{file}'s settings are shown once");
    assert!(window(h).contains(ticks[0].0.center()), "in the window");
}

/// `set` is selected, alone, and what the mesh shows is it.
#[track_caller]
fn assert_set_on_mesh(h: &H, set: &str) {
    let (m, s) = h.state();
    assert!(!m.in_bulk());
    assert!(
        matches!(m.selection, Selection::Set(_) | Selection::SetId(_)),
        "{:?}",
        m.selection
    );
    assert_eq!(m.resolved_selection().view().unwrap().id, set);
    assert_eq!(m.expanded, None);
    assert!(mesh_up(h) && !slot_rows(h), "{set} is on its mesh");
    assert_eq!(s.set3d.fp.as_ref().unwrap().label, set, "the mesh's set");
}

#[test]
fn a_picture_keeps_the_mesh_and_opens_its_settings_in_the_window() {
    let d = tempfile::tempdir().unwrap();
    let toml = d.path().join("gui.toml");
    let mut m = on_mesh(d.path(), false);
    m.settings_path = Some(toml.clone());
    let mut h = harness(m, 1400.0);
    assert!(!window_open(&h), "premise: closed");
    chip(&h, ROCK, "D").click();
    rest(&mut h);
    assert_picked(&h, ROCK, "rock01.png");
    let (saved, _) = sdc_gui::settings::GuiSettings::load(&toml);
    assert!(saved.set_settings_open && saved.set_view_3d);
    // An edit in the window plans again, in part and in full: the texture stays.
    let tick = mip_ticks(&h)[0].0.center();
    click_at(&mut h, tick);
    idle(&mut h.state_mut().0);
    rest(&mut h);
    assert_picked(&h, ROCK, "rock01.png");
    h.state_mut().0.replan();
    // Frames are drawn while the plan runs, too.
    h.run_steps(3);
    idle(&mut h.state_mut().0);
    rest(&mut h);
    assert_picked(&h, ROCK, "rock01.png");
}

/// With no saved place. `set_preview_layout::a_saved_window_size_reopens_at_the_same_size` pins a saved one.
#[test]
fn the_settings_window_first_opens_over_the_centre() {
    for w in [1100.0, 1280.0, 1600.0] {
        let d = tempfile::tempdir().unwrap();
        let mut m = on_mesh(d.path(), false);
        m.settings.layout.settings_window = None;
        let mut h = harness(m, w);
        chip(&h, ROCK, "D").click();
        rest(&mut h);
        assert_picked(&h, ROCK, "rock01.png");
        let (win, centre) = (window(&h), sdc_gui::ui::centre_rect(&h.ctx).unwrap());
        assert!(
            (win.right() - centre.right()).abs() < 0.5,
            "{w}: {win:?} at the right edge of {centre:?}"
        );
        let button = h.get_by_label(SETTINGS_BUTTON).rect();
        assert!(
            win.top() >= button.bottom() && win.bottom() <= centre.bottom() + 0.5,
            "{w}: {win:?} under {button:?}, inside {centre:?}"
        );
        assert!(!win.intersects(panel(&h.ctx, "textures")), "{w}: {win:?}");
        if centre.width() >= win.width() {
            assert!(!win.intersects(panel(&h.ctx, "sets")), "{w}: {win:?}");
        } else {
            assert!(w < 1200.0, "{w}: the centre has room for the window");
        }
    }
}

fn click_at(h: &mut H, pos: egui::Pos2) {
    h.hover_at(pos);
    h.event(button(pos, true));
    h.event(button(pos, false));
    rest(h);
}

#[test]
fn a_borrowed_picture_keeps_the_cards_own_set() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(borrower_on_mesh(d.path()), 1400.0);
    chip(&h, MOSS, "N").click();
    rest(&mut h);
    assert_picked(&h, MOSS, "wall_n.png");
    let values = |h: &H| {
        let m = &h.state().0;
        ["arch/wall_n.png", "arch/moss.png", "arch/wall.png"].map(|k| {
            m.project
                .as_ref()
                .unwrap()
                .effective_value(k, "mips.levels")
        })
    };
    let sets = |h: &H| h.state().0.sets_doc.as_ref().unwrap().text();
    let (sets_before, steps) = (sets(&h), h.state().0.history.undo.len());
    assert_eq!(values(&h), [None, None, None]);
    let tick = mip_ticks(&h)[0].0.center();
    click_at(&mut h, tick);
    idle(&mut h.state_mut().0);
    rest(&mut h);
    assert_eq!(values(&h), [Some(json!("none")), None, None]);
    assert_eq!(sets(&h), sets_before, "no set's own settings moved");
    assert_eq!(h.state().0.history.undo.len(), steps + 1, "one undo step");
    assert_picked(&h, MOSS, "wall_n.png");

    // The set's settings under the texture's are the card's own set's.
    let levels = |h: &H| {
        let sets = h.state().0.sets_doc.as_ref().unwrap().entries();
        [MOSS, WALL].map(|id| {
            let set = sets.iter().find(|e| e.id == id).unwrap();
            set.settings["specular_level"].clone()
        })
    };
    let level = |h: &H| {
        let n = widget(h, Role::SpinButton, "Specular level");
        assert!(window(h).x_range().contains(n.rect().center().x));
        n.accesskit_node().numeric_value().unwrap()
    };
    assert_eq!(levels(&h), [json!(0.2), json!(0.9)]);
    assert!((level(&h) - 0.2).abs() < 1e-6, "the borrower's own value");
    let (target_node, target_tree) = widget(&h, Role::SpinButton, "Specular level")
        .accesskit_node()
        .locate();
    h.event(egui::Event::AccessKitActionRequest(
        egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::SetValue,
            target_node,
            target_tree,
            data: Some(egui::accesskit::ActionData::NumericValue(0.5)),
        },
    ));
    h.run_steps(2);
    idle(&mut h.state_mut().0);
    rest(&mut h);
    assert_eq!(levels(&h), [json!(0.5), json!(0.9)]);
    assert!((level(&h) - 0.5).abs() < 1e-6);
    h.state_mut().0.undo();
    idle(&mut h.state_mut().0);
    rest(&mut h);
    assert_eq!(levels(&h), [json!(0.2), json!(0.9)]);
    assert_picked(&h, MOSS, "wall_n.png");

    // A pinned slot, then an `sdc.toml` that can't be written: the tick is as in the full settings.
    h.state_mut().0.set_slot_lock(WALL, 2, true).unwrap();
    idle(&mut h.state_mut().0);
    for (read_only, what) in [(false, "pinned"), (true, "read-only")] {
        if read_only {
            make_unusable(&mut h.state_mut().0);
        }
        rest(&mut h);
        assert_picked(&h, MOSS, "wall_n.png");
        let off = mip_ticks(&h)[0].1;
        let m = &mut h.state_mut().0;
        m.settings.set_view_3d = false;
        m.select_item(WALL_N);
        rest(&mut h);
        let full = mip_ticks(&h);
        assert_eq!(full.len(), 1, "{what}: the full settings");
        assert_eq!(off, full[0].1, "{what}: as in the full settings");
        assert_eq!(off, read_only, "{what}");
        select(&mut h.state_mut().0, MOSS);
        h.state_mut().0.settings.set_view_3d = true;
        rest(&mut h);
        chip(&h, MOSS, "N").click();
        rest(&mut h);
    }
}

/// The strokes painted on `r`, in paint order.
fn strokes(h: &H, r: egui::Rect) -> Vec<egui::Stroke> {
    shapes(h)
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Rect(x) if x.rect == r && !x.stroke.is_empty() => Some(x.stroke),
            _ => None,
        })
        .collect()
}

#[test]
fn the_outline_is_on_the_picked_picture_alone() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(borrower_on_mesh(d.path()), 1400.0);
    let accent = h.ctx.global_style().visuals.selection.stroke.color;
    let outlined = |h: &H, set: &str, label: &str| {
        let r = chip(h, set, label).rect();
        let all = strokes(h, r);
        let last = all.last().expect("a picture has a border");
        assert_eq!(
            all.iter().any(|s| s.color == accent),
            last.color == accent,
            "{set} {label}: nothing is painted over the outline"
        );
        last.color == accent
    };
    let all = |h: &H| {
        [(MOSS, "D"), (MOSS, "N"), (WALL, "D"), (WALL, "N")].map(|(s, l)| outlined(h, s, l))
    };
    assert_eq!(all(&h), [false; 4]);
    chip(&h, MOSS, "N").click();
    rest(&mut h);
    // Off the pictures: a hovered one has a border of its own.
    h.hover_at(egui::pos2(1300.0, 5.0));
    h.run_steps(2);
    assert_eq!(all(&h), [false, true, false, false]);
    // A docked tab in front hides the window.
    h.state_mut().0.open_settings_tab();
    h.run_steps(2);
    assert_eq!(all(&h), [false; 4]);
    h.state_mut().0.centre_tab = CentreTab::Selection;
    h.run_steps(2);
    assert_eq!(all(&h), [false, true, false, false]);
    // Its settings are closed.
    h.state_mut().0.settings.set_settings_open = false;
    h.run_steps(2);
    assert_eq!(all(&h), [false; 4]);
}

#[test]
fn a_picture_that_leaves_the_card_closes_its_settings() {
    let gone = |h: &mut H, what: &str| {
        idle(&mut h.state_mut().0);
        rest(h);
        assert_eq!(title(h), SET_TITLE, "{what}");
        assert!(mip_ticks(h).is_empty(), "{what}: no texture's settings");
        assert!(mesh_up(h), "{what}: the mesh stays");
    };
    let clear = |m: &mut AppModel| {
        m.edit_docs("t", None, true, |_, s| s.set_borrow(MOSS, 2, None));
        idle(m);
    };
    let link = |m: &mut AppModel, set: &str, item: &str| {
        let (set, item) = (set.to_string(), item.to_string());
        assert_eq!(m.run_menu(MenuAction::SlotLink { set, n: 2, item }), None);
        idle(m);
    };

    let d = tempfile::tempdir().unwrap();
    let mut h = harness(borrower_on_mesh(d.path()), 1400.0);
    chip(&h, MOSS, "N").click();
    rest(&mut h);
    assert_picked(&h, MOSS, "wall_n.png");
    clear(&mut h.state_mut().0);
    gone(&mut h, "the borrow undone");

    let d = tempfile::tempdir().unwrap();
    let mut m = borrower_on_mesh(d.path());
    clear(&mut m);
    link(&mut m, MOSS, WALL_N);
    let mut h = harness(m, 1400.0);
    let linked = |h: &H| {
        let card = card(h, MOSS);
        let r = h
            .query_all_by_label_contains("N, from set ")
            .map(|n| n.rect())
            .find(|r| card.contains_rect(*r));
        r.expect("the linked chip").center()
    };
    let at = linked(&h);
    click_at(&mut h, at);
    assert_picked(&h, MOSS, "wall_n.png");
    link(&mut h.state_mut().0, MOSS, "arch/leaf_n.png");
    assert!(h.state().0.item(WALL_N).is_some(), "the old source lives");
    gone(&mut h, "a link pointed elsewhere");
    // The new source is on the card now.
    let at = linked(&h);
    click_at(&mut h, at);
    assert_picked(&h, MOSS, "leaf_n.png");

    for replaced in [false, true] {
        let what = if replaced { "linked over" } else { "cleared" };
        let d = tempfile::tempdir().unwrap();
        let mut m = borrower_on_mesh(d.path());
        clear(&mut m);
        select(&mut m, WALL);
        let mut h = harness(m, 1400.0);
        chip(&h, WALL, "N").click();
        rest(&mut h);
        assert_picked(&h, WALL, "wall_n.png");
        let m = &mut h.state_mut().0;
        if replaced {
            link(m, WALL, "arch/leaf_n.png");
        } else {
            m.set_slot_command(WALL, 2, SlotCommand::Clear).unwrap();
        }
        idle(m);
        assert!(
            view(m, WALL).members.iter().any(|k| k == WALL_N),
            "{what}: its file stays a member"
        );
        gone(&mut h, what);
    }

    let d = tempfile::tempdir().unwrap();
    let mut h = harness(on_mesh(d.path(), true), 1400.0);
    let packed = view(&h.state().0, ROCK).slots[&SlotKind::Rmaos].clone();
    let SlotFill::Own { item: packed } = packed else {
        panic!("premise: a packed output, {packed:?}")
    };
    let at = {
        let card = card(&h, ROCK);
        let r = h
            .query_all_by_label_contains("RMAOS, ")
            .map(|n| n.rect())
            .find(|r| card.contains_rect(*r));
        // Its lower half: the helpers dock on the upper corners.
        let r = r.expect("the packed map's chip");
        egui::pos2(r.center().x, r.bottom() - 4.0)
    };
    click_at(&mut h, at);
    let name = h.state().0.item(&packed).unwrap().name.clone();
    assert_picked(&h, ROCK, &name);
    for f in ["roughness", "ao"] {
        let m = &mut h.state_mut().0;
        m.set_helper_fills(&format!("landscape/rock01_{f}.png"), Some(vec![]));
        idle(m);
    }
    assert!(h.state().0.item(&packed).is_none(), "premise: not packed");
    gone(&mut h, "a removed packed output");

    chip(&h, ROCK, "D").click();
    rest(&mut h);
    assert_picked(&h, ROCK, "rock01.png");
    let d = tempfile::tempdir().unwrap();
    let second = pbr_opened_plain(d.path()).root.unwrap();
    h.state_mut().0.open_folder(second);
    idle(&mut h.state_mut().0);
    rest(&mut h);
    assert!(!window_open(&h) && !mesh_up(&h), "another project");
    select(&mut h.state_mut().0, ROCK);
    gone(&mut h, "the same set of another project");
}

/// Undo, then Redo, with the Meshes view up: Textures draws no frame while the picture is off the card.
#[test]
fn a_plan_that_lands_unseen_ends_the_pick() {
    let d = tempfile::tempdir().unwrap();
    let mut m = borrower_on_mesh(d.path());
    for lender in [None, Some(WALL)] {
        m.edit_docs("t", None, true, |_, s| s.set_borrow(MOSS, 2, lender));
        idle(&mut m);
    }
    let mut h = harness(m, 1400.0);
    chip(&h, MOSS, "N").click();
    rest(&mut h);
    assert_picked(&h, MOSS, "wall_n.png");
    let m = &mut h.state_mut().0;
    m.undo();
    idle(m);
    assert!(!view(m, MOSS).slots.contains_key(&SlotKind::Normal));
    m.redo();
    idle(m);
    assert!(view(m, MOSS).slots.contains_key(&SlotKind::Normal));
    rest(&mut h);
    assert_eq!(title(&h), SET_TITLE);
    assert_set_on_mesh(&h, MOSS);
}

#[test]
fn a_picture_on_another_card_moves_the_mesh_there() {
    for expanded in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut h = harness(on_mesh(d.path(), false), 1400.0);
        if expanded {
            h.state_mut().0.expand(DIFFUSE);
            h.run_steps(4);
            assert!(!mesh_up(&h), "premise: a texture's picture");
        }
        chip(&h, LEAF, "D").click();
        rest(&mut h);
        assert_eq!(title(&h), "leaf.png settings", "expanded {expanded}");
        assert_set_on_mesh(&h, LEAF);
    }
}

#[test]
fn shift_does_what_a_plain_click_does() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(on_mesh(d.path(), false), 1400.0);
    chip(&h, ROCK, "D").click_modifiers(egui::Modifiers::SHIFT);
    rest(&mut h);
    assert_picked(&h, ROCK, "rock01.png");
}

#[test]
fn ctrl_still_selects_several() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(on_mesh(d.path(), true), 1400.0);
    chip(&h, ROCK, "D").click();
    rest(&mut h);
    let ctrl = egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
    // Twice, as a double-click: that is one click.
    for _ in 0..2 {
        chip(&h, LEAF, "D").click_modifiers(ctrl);
    }
    rest(&mut h);
    let m = &h.state().0;
    assert_eq!(m.selected_sets().len(), 2);
    assert!(m.in_bulk() && !mesh_up(&h) && !window_open(&h));
    // Back to one set: the texture picked before is not remembered.
    select(&mut h.state_mut().0, ROCK);
    rest(&mut h);
    assert_eq!(title(&h), SET_TITLE);
}

/// A docked tool in front: the frame that selects several already shows them.
#[test]
fn a_ctrl_click_brings_the_bulk_panel_over_a_docked_tab_at_once() {
    let d = tempfile::tempdir().unwrap();
    let mut m = on_mesh(d.path(), false);
    m.open_presets();
    let mut h = harness(m, 1400.0);
    assert_eq!(h.state().0.centre_front(), CentreTab::Presets);
    h.ctx
        .options_mut(|o| o.max_passes = std::num::NonZeroUsize::MIN);
    let at = chip(&h, LEAF, "D").rect().center();
    h.hover_at(at);
    h.run_steps(2);
    // In one frame: a queued click takes a frame an event, so frames after the release would hide a stale one.
    let modifiers = egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
    let changed = egui::Event::ModifiersChanged(modifiers);
    h.input_mut().events.push(changed);
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        });
    }
    h.step();
    assert!(h.state().0.in_bulk(), "premise: the click selects both");
    assert!(h.query_by_label("2 sets selected").is_some());
}

#[test]
fn an_overflow_row_does_what_its_picture_does() {
    let r = |d: &std::path::Path| {
        let r = mod_folder(d).join("landscape");
        for n in ["rock01_metallic.png", "rock01_specular.png"] {
            std::fs::copy(r.join("rock01_ao.png"), r.join(n)).unwrap();
        }
        on_mesh(d, false)
    };
    let open = |h: &mut H| {
        h.get_by_label("3 more helpers fill RMAOS in landscape/rock01")
            .click();
        rest(h);
    };
    let row = "rock01_metallic.png, fills RMAOS";
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(r(d.path()), 1400.0);
    open(&mut h);
    h.get_by_label_contains(row).click();
    rest(&mut h);
    assert_eq!(title(&h), "rock01_metallic.png settings");
    assert_set_on_mesh(&h, ROCK);
    // Without a mesh it opens the texture.
    let d = tempfile::tempdir().unwrap();
    let mut m = r(d.path());
    m.settings.set_view_3d = false;
    let mut h = harness(m, 1400.0);
    open(&mut h);
    h.get_by_label_contains(row).click();
    rest(&mut h);
    assert_eq!(
        h.state().0.selection,
        Selection::Item("landscape/rock01_metallic.png".into())
    );
}

#[test]
fn a_double_click_keeps_the_mesh() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(on_mesh(d.path(), false), 1400.0);
    for _ in 0..2 {
        chip(&h, ROCK, "D").click();
    }
    rest(&mut h);
    assert_picked(&h, ROCK, "rock01.png");
}

#[test]
fn the_keys_on_a_focused_picture_with_a_mesh() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(on_mesh(d.path(), true), 1400.0);
    for key in [egui::Key::Enter, egui::Key::Space] {
        for (mods, want) in [
            (egui::Modifiers::SHIFT, "rock01.png settings"),
            (egui::Modifiers::NONE, SET_TITLE),
        ] {
            h.get_by_label_contains("Set landscape/rock01, position ")
                .focus();
            h.run_steps(2);
            for _ in 0..20 {
                h.key_press(egui::Key::Tab);
                h.run_steps(2);
                if chip(&h, ROCK, "D").is_focused() {
                    break;
                }
            }
            assert!(chip(&h, ROCK, "D").is_focused(), "Tab reached the picture");
            h.key_press_modifiers(mods, key);
            rest(&mut h);
            assert_eq!(title(&h), want, "{mods:?} + {key:?}");
            assert_set_on_mesh(&h, ROCK);
        }
    }
    // A screen reader's click is a pointer's, also on a picture that has the focus.
    chip(&h, ROCK, "D").focus();
    h.run_steps(2);
    chip(&h, ROCK, "D").click_accesskit();
    rest(&mut h);
    assert_picked(&h, ROCK, "rock01.png");
}

#[test]
fn a_click_beside_the_pictures_goes_back_to_the_sets_settings() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(on_mesh(d.path(), false), 1400.0);
    chip(&h, ROCK, "D").click();
    rest(&mut h);
    assert_picked(&h, ROCK, "rock01.png");
    let beside = card(&h, ROCK).left_top() + egui::vec2(30.0, 6.0);
    click_at(&mut h, beside);
    assert_eq!(title(&h), SET_TITLE);
    assert_set_on_mesh(&h, ROCK);
    assert!(mip_ticks(&h).is_empty());
}

/// The preview off, and saved on without a graphics device.
#[test]
fn without_a_mesh_nothing_changed() {
    for no_device in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = on_mesh(d.path(), false);
        m.settings.set_view_3d = no_device;
        m.gpu_available = !no_device;
        m.clear_selection();
        let mut h = harness(m, 1400.0);
        chip(&h, ROCK, "D").click();
        rest(&mut h);
        let set = SetTarget::view(&view(&h.state().0, ROCK)).selection();
        assert_eq!(h.state().0.selection, set, "no device {no_device}");
        assert!(slot_rows(&h) && !mesh_up(&h) && !window_open(&h));
        chip(&h, ROCK, "D").click_modifiers(egui::Modifiers::SHIFT);
        rest(&mut h);
        assert_eq!(h.state().0.selection, Selection::Item(DIFFUSE.into()));
        let ticks = mip_ticks(&h);
        assert_eq!(ticks.len(), 1, "no device {no_device}: the full settings");
        assert!(sdc_gui::ui::centre_rect(&h.ctx)
            .unwrap()
            .contains(ticks[0].0.center()));
        assert!(!window_open(&h) && !h.state().0.settings.set_settings_open);
    }
}
