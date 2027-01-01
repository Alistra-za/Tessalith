//! Note RA: what the centre and the settings window show for a click, with the preview on and off. No GPU: the mesh's
//! view is its frame's node, or `PREPARING` until its first fingerprint is ready.
use crate::fast_replan::{collect, deliver, finish, no_helpers};
use crate::support;
use eframe::egui::{self, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use engine::config::Subtype;
use sdc_gui::app::SdcApp;
use sdc_gui::model::bulk::MenuAction;
use sdc_gui::model::preview::EncodedState;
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

fn pressed(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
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
        assert!(h.query_by_label("Preview").is_none(), "{what}: no button");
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

/// `set`'s card, beside its pictures.
fn beside(h: &H, set: &str) -> egui::Pos2 {
    card(h, set).left_top() + egui::vec2(30.0, 6.0)
}

/// Clicks at `at` and stops at the first frame with the new selection. `focused`: a text field has the focus, so the
/// click waits a frame.
#[track_caller]
fn first_frame_after_a_click(h: &mut H, at: egui::Pos2, focused: bool) {
    let before = h.state().0.selection.clone();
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
    while h.state().0.selection == before {
        assert!(frames < 4, "focused {focused}: the click selects the set");
        h.step();
        frames += 1;
    }
    assert_eq!(frames, if focused { 2 } else { 1 }, "focused {focused}");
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
        let at = beside(&h, ROCK);
        first_frame_after_a_click(&mut h, at, focused);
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
    h.query_all_by_role(Role::Window)
        .find(|n| n.rect() == w)
        .and_then(|n| n.accesskit_node().label())
        .expect("the window's title")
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
        let button = h.get_by_label("rock01.png settings…").rect();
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

/// `on_mesh` with more helpers than the card has room for.
fn with_overflow(dir: &std::path::Path) -> AppModel {
    let r = mod_folder(dir).join("landscape");
    for n in ["rock01_metallic.png", "rock01_specular.png"] {
        std::fs::copy(r.join("rock01_ao.png"), r.join(n)).unwrap();
    }
    on_mesh(dir, false)
}

const METALLIC: &str = "landscape/rock01_metallic.png";

/// Opens the card's "+K" list and clicks the row of [`METALLIC`].
fn click_overflow_row(h: &mut H) {
    h.get_by_label("3 more helpers fill RMAOS in landscape/rock01")
        .click();
    rest(h);
    h.get_by_label_contains("rock01_metallic.png, fills RMAOS")
        .click();
    rest(h);
}

#[test]
fn an_overflow_row_does_what_its_picture_does() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(with_overflow(d.path()), 1400.0);
    click_overflow_row(&mut h);
    assert_eq!(title(&h), "rock01_metallic.png settings");
    assert_set_on_mesh(&h, ROCK);
    // Without a mesh it opens the texture.
    let d = tempfile::tempdir().unwrap();
    let mut m = with_overflow(d.path());
    m.settings.set_view_3d = false;
    let mut h = harness(m, 1400.0);
    click_overflow_row(&mut h);
    assert_eq!(h.state().0.selection, Selection::Item(METALLIC.into()));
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

// ---- one Preview state for sets and textures ----

const LEAF_PNG: &str = "landscape/leaf.png";
const ODD_PNG: &str = "landscape/odd.png";
const CTRL: egui::Modifiers = egui::Modifiers {
    ctrl: true,
    command: true,
    ..egui::Modifiers::NONE
};

/// `on_mesh`, saving its settings to the file returned.
fn saving(dir: &std::path::Path) -> (AppModel, std::path::PathBuf) {
    let toml = dir.join("gui.toml");
    let mut m = on_mesh(dir, false);
    m.settings_path = Some(toml.clone());
    m.save_settings();
    (m, toml)
}

fn saved_on(toml: &std::path::Path) -> bool {
    sdc_gui::settings::GuiSettings::load(toml).0.set_view_3d
}

/// The tile of texture `key`.
fn tile<'a>(h: &'a H, key: &str) -> Node<'a> {
    let column = panel(&h.ctx, "textures");
    let name: &'a str = &h.state().0.item(key).unwrap().name;
    h.query_all_by_label(name)
        .find(|n| column.contains(n.rect().center()))
        .unwrap_or_else(|| panic!("no tile {name}"))
}

fn click_tile(h: &mut H, key: &str) {
    tile(h, key).click();
    rest(h);
}

/// The picture's toolbar, which nothing else in the centre has.
fn picture_up(h: &H) -> bool {
    h.query_by_label("Fit").is_some()
}

/// `key` alone is selected, Preview is on, and the centre shows its picture.
#[track_caller]
fn assert_picture(h: &H, key: &str) {
    let m = &h.state().0;
    assert_eq!(m.selected_items(), [key]);
    assert_eq!(m.expanded.as_deref(), Some(key));
    assert!(m.settings.set_view_3d);
    assert!(picture_up(h) && !mesh_up(h) && !slot_rows(h) && !window_open(h));
}

/// `key` alone is selected, Preview is off, and the centre shows its full settings.
#[track_caller]
fn assert_settings_only(h: &H, key: &str) {
    let m = &h.state().0;
    assert_eq!(m.selected_items(), [key]);
    assert_eq!(m.expanded, None);
    assert!(!m.settings.set_view_3d);
    assert!(!picture_up(h) && !mesh_up(h) && !slot_rows(h) && !window_open(h));
    assert_eq!(mip_ticks(h).len(), 1);
}

#[test]
fn the_state_is_saved_and_covers_both() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, toml) = saving(d.path());
    m.set_preview_on(false);
    assert!(!saved_on(&toml));
    let root = m.root.clone().unwrap();
    let mut h = harness(m, 1400.0);
    h.get_by_label("Preview").click();
    rest(&mut h);
    assert_set_on_mesh(&h, ROCK);
    assert!(saved_on(&toml));
    click_tile(&mut h, DIFFUSE);
    assert_picture(&h, DIFFUSE);
    let beside = card(&h, LEAF).left_top() + egui::vec2(30.0, 6.0);
    click_at(&mut h, beside);
    assert_set_on_mesh(&h, LEAF);
    let (settings, _) = sdc_gui::settings::GuiSettings::load(&toml);
    let mut m = AppModel::new(settings, None, session());
    m.open_folder(root);
    idle(&mut m);
    let mut h = harness(m, 1400.0);
    assert!(!picture_up(&h), "nothing is selected");
    click_tile(&mut h, DIFFUSE);
    assert_picture(&h, DIFFUSE);
}

#[test]
fn from_a_picture_to_a_set_in_one_frame() {
    for focused in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut h = harness(on_mesh(d.path(), false), 1400.0);
        let old = h.state().1.set3d.fp.as_ref().map(|f| f.label.clone());
        assert_eq!(old.as_deref(), Some(ROCK), "premise: another set's mesh");
        click_tile(&mut h, DIFFUSE);
        assert_picture(&h, DIFFUSE);
        let at = beside(&h, LEAF);
        first_frame_after_a_click(&mut h, at, focused);
        assert!(!picture_up(&h) && !slot_rows(&h), "focused {focused}");
        assert!(h.query_by_label(PREPARING).is_some(), "focused {focused}");
        assert!(h.query_by_label(FRAME_LABEL).is_none(), "the old mesh");
        rest(&mut h);
        assert_set_on_mesh(&h, LEAF);
    }
}

/// The other way round: never the texture's full settings or the old mesh first.
#[test]
fn from_a_set_to_a_picture_in_one_frame() {
    for focused in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut h = harness(on_mesh(d.path(), false), 1400.0);
        assert_set_on_mesh(&h, ROCK);
        let at = tile(&h, DIFFUSE).rect().center();
        first_frame_after_a_click(&mut h, at, focused);
        assert_picture(&h, DIFFUSE);
    }
}

#[test]
fn without_a_device_shift_still_opens_the_settings() {
    for overflow in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = with_overflow(d.path());
        let toml = d.path().join("gui.toml");
        m.settings_path = Some(toml.clone());
        m.save_settings();
        assert!(saved_on(&toml), "premise");
        m.gpu_available = false;
        let mut h = harness(m, 1400.0);
        assert!(slot_rows(&h), "premise: no mesh");
        let key = if overflow {
            click_overflow_row(&mut h);
            METALLIC
        } else {
            chip(&h, ROCK, "D").click_modifiers(egui::Modifiers::SHIFT);
            rest(&mut h);
            DIFFUSE
        };
        let m = &h.state().0;
        assert_eq!(m.selected_items(), [key]);
        assert_eq!(m.expanded, None, "{key}");
        assert!(!picture_up(&h) && !slot_rows(&h), "{key}");
        assert!(!saved_on(&toml), "{key}");
    }
}

/// A Problems link is `problems_notes::a_problems_texture_link_moves_the_picture`, a Files row
/// `app_shell::a_files_row_click_in_textures_moves_the_picture`.
#[test]
fn a_new_selection_moves_the_picture_and_keeps_the_setting() {
    use sdc_gui::ui::review::{apply, RowPick};
    let d = tempfile::tempdir().unwrap();
    let (m, toml) = saving(d.path());
    let mut h = harness(m, 1400.0);
    click_tile(&mut h, DIFFUSE);
    assert_picture(&h, DIFFUSE);
    let m = &h.state().0;
    let order: Vec<String> = m
        .visible_items()
        .iter()
        .map(|&i| m.items[i].key.clone())
        .collect();
    let at = order.iter().position(|k| k == DIFFUSE).unwrap();
    h.key_press(egui::Key::CloseBracket);
    rest(&mut h);
    assert_picture(&h, &order[at + 1]);
    apply(&mut h.state_mut().0, RowPick::Select(DIFFUSE.into()));
    h.step();
    assert_picture(&h, DIFFUSE);
    let job = h.state().0.item(LEAF_PNG).unwrap().job_key.clone();
    assert!(h.state_mut().0.select_job(&job));
    h.step();
    assert_picture(&h, LEAF_PNG);
    let next = h.state().0.next_undecided_after(LEAF_PNG).unwrap();
    h.get_by_label("Confirm").click();
    rest(&mut h);
    assert_picture(&h, &next);
    assert!(saved_on(&toml));
}

#[test]
fn esc_turns_it_off_for_the_next_texture_too() {
    let d = tempfile::tempdir().unwrap();
    let (m, toml) = saving(d.path());
    let mut h = harness(m, 1400.0);
    click_tile(&mut h, DIFFUSE);
    assert_picture(&h, DIFFUSE);
    h.key_press(egui::Key::Escape);
    rest(&mut h);
    assert_settings_only(&h, DIFFUSE);
    assert!(!saved_on(&toml));
    click_tile(&mut h, LEAF_PNG);
    assert_settings_only(&h, LEAF_PNG);
}

/// Two clicks at a free place of the encoded side.
fn double_click_the_picture(h: &mut H) {
    let at = h.get_by_label_contains("Not encoded").rect().center() + egui::vec2(0.0, 100.0);
    h.hover_at(at);
    h.run_steps(2);
    for _ in 0..2 {
        h.event(button(at, true));
        h.event(button(at, false));
    }
    rest(h);
}

#[test]
fn a_double_click_in_the_picture_turns_it_off() {
    let d = tempfile::tempdir().unwrap();
    let (m, toml) = saving(d.path());
    let mut h = harness(m, 1400.0);
    click_tile(&mut h, DIFFUSE);
    double_click_the_picture(&mut h);
    assert_settings_only(&h, DIFFUSE);
    assert!(!saved_on(&toml));
}

#[test]
fn several_textures_show_the_bulk_panel_and_one_shows_its_picture_again() {
    let d = tempfile::tempdir().unwrap();
    let (m, toml) = saving(d.path());
    let mut h = harness(m, 1400.0);
    click_tile(&mut h, DIFFUSE);
    tile(&h, LEAF_PNG).click_modifiers(CTRL);
    rest(&mut h);
    assert!(h.query_by_label("2 textures selected").is_some());
    assert!(!picture_up(&h) && h.state().0.expanded.is_none());
    assert!(saved_on(&toml));
    click_tile(&mut h, ODD_PNG);
    assert_picture(&h, ODD_PNG);
}

/// Note RH5: Enter, or a double-click on one of the selected tiles, looks at that texture; Esc or a double-click in the
/// picture goes back to the same selection. Preview stays as it was, on or off.
#[test]
fn a_look_over_several_textures_changes_no_setting() {
    for on in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, toml) = saving(d.path());
        m.set_preview_on(on);
        let mut h = harness(m, 1400.0);
        click_tile(&mut h, DIFFUSE);
        tile(&h, LEAF_PNG).click_modifiers(CTRL);
        rest(&mut h);
        h.state_mut().0.bulk.report = Some("kept".into());
        let two = [DIFFUSE.to_string(), LEAF_PNG.to_string()];
        let check = |h: &H, look: Option<&str>| {
            let m = &h.state().0;
            assert_eq!(m.selected_items(), two, "on {on}");
            assert_eq!(m.expanded.as_deref(), look, "on {on}");
            assert_eq!(picture_up(h), look.is_some(), "on {on}");
            assert_eq!(m.selection, Selection::Item(LEAF_PNG.into()));
            assert_eq!(m.bulk.report.as_deref(), Some("kept"), "on {on}");
            assert_eq!(m.settings.set_view_3d, on);
            assert_eq!(saved_on(&toml), on);
        };
        check(&h, None);
        h.key_press(egui::Key::Enter);
        rest(&mut h);
        check(&h, Some(LEAF_PNG));
        h.key_press(egui::Key::Escape);
        rest(&mut h);
        check(&h, None);
        for _ in 0..2 {
            tile(&h, DIFFUSE).click();
        }
        rest(&mut h);
        check(&h, Some(DIFFUSE));
        double_click_the_picture(&mut h);
        check(&h, None);
        // One click on one of them ends the selection, and a double-click later doesn't bring it back.
        click_tile(&mut h, DIFFUSE);
        for _ in 0..2 {
            tile(&h, DIFFUSE).click();
        }
        rest(&mut h);
        assert_picture(&h, DIFFUSE);
    }
}

/// `fast_replan::a_texture_a_partial_drops_closes_its_picture` is the fast re-plan's half.
#[test]
fn a_texture_that_leaves_the_plan_closes_its_picture() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(on_mesh(d.path(), false), 1400.0);
    click_tile(&mut h, LEAF_PNG);
    assert_picture(&h, LEAF_PNG);
    let m = &mut h.state_mut().0;
    std::fs::remove_file(&m.item(LEAF_PNG).unwrap().input).unwrap();
    m.replan();
    idle(m);
    assert_eq!(m.expanded, None);
    rest(&mut h);
    let m = &h.state().0;
    assert!(m.item(LEAF_PNG).is_none() && m.settings.set_view_3d);
    assert_eq!((&m.selection, &m.expanded), (&Selection::None, &None));
    assert!(!picture_up(&h));
    click_tile(&mut h, DIFFUSE);
    assert_picture(&h, DIFFUSE);
}

#[test]
fn a_second_double_click_keeps_the_picture() {
    let d = tempfile::tempdir().unwrap();
    let mut m = on_mesh(d.path(), false);
    m.set_preview_on(false);
    let mut h = harness(m, 1400.0);
    let double_click = |h: &mut H| {
        for _ in 0..2 {
            tile(h, DIFFUSE).click();
        }
        rest(h);
    };
    double_click(&mut h);
    assert_picture(&h, DIFFUSE);
    let m = &mut h.state_mut().0;
    m.encode_now();
    idle(m);
    rest(&mut h);
    let view = &mut h.state_mut().0.view;
    (view.mip, view.zoom) = (2, 3.0);
    rest(&mut h);
    let look = |h: &H| (h.state().0.view.mip, h.state().0.view.zoom);
    assert_eq!(look(&h), (2, 3.0), "premise: nothing refits it");
    double_click(&mut h);
    assert_picture(&h, DIFFUSE);
    assert_eq!(look(&h), (2, 3.0));
    let encoded = &h.state().0.preview.encoded;
    assert!(matches!(encoded, EncodedState::Done(_)), "{encoded:?}");
}

/// With Preview off, a double-click on the texture of a look over several finds its picture as it was: the first click
/// shows that texture alone, but its picture waits for the second.
#[test]
fn a_double_click_on_a_looked_at_tile_keeps_its_picture() {
    let d = tempfile::tempdir().unwrap();
    let mut h = on_tile(d.path(), false, LEAF_PNG);
    tile(&h, DIFFUSE).click_modifiers(CTRL);
    rest(&mut h);
    press(&mut h, egui::Modifiers::NONE, egui::Key::Enter);
    let m = &mut h.state_mut().0;
    idle(m);
    rest(&mut h);
    let m = &mut h.state_mut().0;
    (m.view.mip, m.view.zoom) = (2, 3.0);
    m.encode_now();
    rest(&mut h);
    let look = |h: &H, what: &str| {
        let m = &h.state().0;
        assert_eq!(m.expanded.as_deref(), Some(DIFFUSE), "{what}");
        assert_eq!((m.view.mip, m.view.zoom), (2, 3.0), "{what}");
        let encoded = &m.preview.encoded;
        let running = matches!(encoded, EncodedState::Encoding { .. });
        assert!(running, "{what}: {encoded:?}");
        assert!(!m.settings.set_view_3d, "{what}");
    };
    look(&h, "premise");
    let at = tile(&h, DIFFUSE).rect().center();
    for (n, selected) in [&[DIFFUSE] as &[&str], &[LEAF_PNG, DIFFUSE]]
        .into_iter()
        .enumerate()
    {
        h.hover_at(at);
        for pressed in [true, false] {
            h.event(button(at, pressed));
        }
        h.run_steps(4);
        look(&h, &format!("click {n}"));
        assert_eq!(h.state().0.selected_items(), selected);
        if n == 0 {
            // The app sleeps between events, and nothing else may come to close it.
            let delay = h.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            assert!(delay.as_secs_f64() <= 0.3, "{delay:?}");
        }
    }
    let m = &mut h.state_mut().0;
    idle(m);
    assert!(matches!(m.preview.encoded, EncodedState::Done(_)));
    rest(&mut h);
    // One click alone: the picture goes when no second one can follow.
    click_tile(&mut h, DIFFUSE);
    assert_settings_only(&h, DIFFUSE);
}

/// The tile's key waits a frame, and the plan that lands meanwhile has the texture no more.
#[test]
fn a_texture_gone_before_its_deferred_key_changes_nothing() {
    let packed = "landscape/rock01_rmaos";
    let d = tempfile::tempdir().unwrap();
    let mut h = on_tile(d.path(), false, LEAF_PNG);
    let at = tile(&h, packed).rect().center();
    tab_to(&mut h, at);
    h.input_mut().events.push(pressed(egui::Key::Enter));
    h.step();
    let m = &mut h.state_mut().0;
    assert_eq!(m.after_commit.len(), 1, "premise: it waits");
    m.after_commit
        .push(Box::new(move |m| m.double_click_item(packed)));
    m.after_commit
        .push(Box::new(move |m| m.click_item(packed, false, false)));
    m.after_commit
        .push(Box::new(move |m| m.right_click_item(packed)));
    m.edit_docs("Use no helper", None, true, |p, _| {
        for map in ["roughness", "ao"] {
            let key = format!("landscape/rock01_{map}.png");
            p.set_file_value(&key, "helper.fills", &json!([]));
        }
    });
    idle(m);
    assert!(m.item(packed).is_none(), "premise");
    rest(&mut h);
    assert!(h.state().0.after_commit.is_empty());
    assert_settings_only(&h, LEAF_PNG);
}

/// Right-clicks `at` and picks **Edit settings for `n` selected**.
fn edit_settings(h: &mut H, at: egui::Pos2, n: usize) {
    h.hover_at(at);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    rest(h);
    h.get_by_label(&format!("Edit settings for {n} selected"))
        .click();
    rest(h);
}

#[test]
fn edit_settings_for_one_shows_its_settings() {
    let d = tempfile::tempdir().unwrap();
    let (m, toml) = saving(d.path());
    let mut h = harness(m, 1400.0);
    click_tile(&mut h, DIFFUSE);
    tile(&h, LEAF_PNG).click_modifiers(CTRL);
    rest(&mut h);
    let at = tile(&h, LEAF_PNG).rect().center();
    edit_settings(&mut h, at, 2);
    assert!(h.query_by_label("2 textures selected").is_some());
    assert!(saved_on(&toml));
    click_tile(&mut h, DIFFUSE);
    assert_picture(&h, DIFFUSE);
    let at = tile(&h, DIFFUSE).rect().center();
    edit_settings(&mut h, at, 1);
    assert_settings_only(&h, DIFFUSE);
    assert!(!saved_on(&toml));
}

#[test]
fn edit_settings_brings_the_selection_forward() {
    for (n, on) in [(1, false), (1, true), (2, false), (2, true)] {
        let d = tempfile::tempdir().unwrap();
        let mut h = on_tile(d.path(), on, DIFFUSE);
        if n == 2 {
            tile(&h, LEAF_PNG).click_modifiers(CTRL);
            rest(&mut h);
        }
        h.state_mut().0.open_presets();
        rest(&mut h);
        assert_eq!(h.state().0.centre_front(), CentreTab::Presets, "premise");
        let at = tile(&h, DIFFUSE).rect().center();
        edit_settings(&mut h, at, n);
        assert_eq!(h.state().0.centre_front(), CentreTab::Selection, "{n} {on}");
        if n == 1 {
            assert_settings_only(&h, DIFFUSE);
        } else {
            assert!(h.query_by_label("2 textures selected").is_some());
        }
    }
}

/// The active texture is the last of thousands: a search for it in every frame would show.
#[test]
fn an_idle_frame_searches_no_selection() {
    let d = tempfile::tempdir().unwrap();
    let mut m = on_mesh(d.path(), false);
    let one = m.item(DIFFUSE).unwrap().clone();
    for n in 0..3000 {
        let mut more = one.clone();
        more.name = format!("z{n:04}.png");
        more.key = format!("landscape/{}", more.name);
        m.items.push(more);
    }
    m.invalidate_views();
    let shown = m.visible_items();
    let last = m.items[*shown.last().unwrap()].key.clone();
    m.click_item(&last, false, false);
    m.select_all_visible();
    assert!(m.selected_items().len() > 3000);
    assert_eq!(m.selected_items().last(), Some(&last));
    assert_eq!(m.selection, Selection::Item(last.clone()), "premise");
    let mut h = harness(m, 1400.0);
    for look in [false, true] {
        if look {
            h.state_mut().0.expand(&last);
            h.run_steps(3);
        }
        let scans = h.state().0.bulk_membership_scans.get();
        h.run_steps(5);
        assert_eq!(h.state().0.bulk_membership_scans.get(), scans, "{look}");
        assert!(h.state().0.in_bulk());
    }
}

#[test]
fn an_idle_frame_opens_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(on_mesh(d.path(), false), 1400.0);
    click_tile(&mut h, DIFFUSE);
    let m = &mut h.state_mut().0;
    m.encode_now();
    idle(m);
    m.view.mip = 2;
    let result = |h: &H| match &h.state().0.preview.encoded {
        EncodedState::Done(out) => out.clone(),
        other => panic!("{other:?}"),
    };
    let before = result(&h);
    for _ in 0..10 {
        h.step();
        assert!(!h.state().0.busy(), "nothing starts");
    }
    assert_eq!(h.state().0.view.mip, 2);
    assert!(std::sync::Arc::ptr_eq(&before, &result(&h)));
}

/// A picture has the centre a set and nothing at all have, so a click never moves what is under the pointer.
#[test]
fn a_picture_moves_no_column() {
    for w in [1100.0, 1280.0, 1400.0] {
        let d = tempfile::tempdir().unwrap();
        let mut h = harness(on_mesh(d.path(), false), w);
        let places = |h: &H| {
            let at = |id| panel(&h.ctx, id);
            (at("textures"), at("sets"), tile(h, DIFFUSE).rect())
        };
        let before = places(&h);
        click_tile(&mut h, DIFFUSE);
        assert_picture(&h, DIFFUSE);
        assert_eq!(places(&h), before, "{w}: from the set to the picture");
        let set = beside(&h, ROCK);
        click_at(&mut h, set);
        assert_set_on_mesh(&h, ROCK);
        assert_eq!(places(&h), before, "{w}: and back");
    }
}

/// Both clicks land where the tile was.
#[test]
fn a_double_click_from_a_set_opens_the_clicked_texture() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(on_mesh(d.path(), false), 1280.0);
    for key in grid(&h).0 {
        assert_set_on_mesh(&h, ROCK);
        let at = tile(&h, &key).rect().center();
        h.hover_at(at);
        h.run_steps(2);
        for _ in 0..2 {
            for pressed in [true, false] {
                h.event(button(at, pressed));
            }
            // A hand leaves the app time to draw the first click's picture.
            h.run_steps(4);
        }
        rest(&mut h);
        assert_picture(&h, &key);
        select(&mut h.state_mut().0, ROCK);
        rest(&mut h);
    }
}

// ---- the keys while Preview is on ----

/// The tile of `key` clicked, with Preview on or off.
fn on_tile(dir: &std::path::Path, on: bool, key: &str) -> H {
    let mut m = on_mesh(dir, false);
    m.set_preview_on(on);
    let mut h = harness(m, 1400.0);
    click_tile(&mut h, key);
    // The picture's mips are known when its source has been read.
    idle(&mut h.state_mut().0);
    h.run_steps(2);
    h
}

/// The tiles as the grid shows them, and how many are in a row.
fn grid(h: &H) -> (Vec<String>, usize) {
    let m = &h.state().0;
    let shown = m.visible_items();
    let keys = shown.iter().map(|&i| m.items[i].key.clone()).collect();
    (keys, m.nav.cols)
}

fn press(h: &mut H, mods: egui::Modifiers, key: egui::Key) {
    h.key_press_modifiers(mods, key);
    rest(h);
}

/// The first tile, or the last for a key that goes back; the grid has more than one row.
fn start_for(h: &H, back: bool) -> (Vec<String>, usize, usize) {
    let (keys, cols) = grid(h);
    assert!(cols >= 2 && keys.len() > cols, "premise: {cols} a row");
    let at = if back { keys.len() - 1 } else { 0 };
    (keys, cols, at)
}

/// `key` moves by one tile, or by a row.
#[track_caller]
fn moves(key: egui::Key, back: bool, row: bool) {
    for on in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut h = on_tile(d.path(), on, DIFFUSE);
        let (keys, cols, at) = start_for(&h, back);
        click_tile(&mut h, &keys[at]);
        press(&mut h, egui::Modifiers::NONE, key);
        let by = if row { cols } else { 1 };
        let to = if back { at - by } else { at + by };
        if on {
            assert_picture(&h, &keys[to]);
        } else {
            assert_settings_only(&h, &keys[to]);
        }
    }
}

#[test]
fn left_moves_to_the_tile_and_its_picture() {
    moves(egui::Key::ArrowLeft, true, false);
}

#[test]
fn right_moves_to_the_tile_and_its_picture() {
    moves(egui::Key::ArrowRight, false, false);
}

#[test]
fn up_moves_to_the_tile_and_its_picture() {
    moves(egui::Key::ArrowUp, true, true);
}

#[test]
fn down_moves_to_the_tile_and_its_picture() {
    moves(egui::Key::ArrowDown, false, true);
}

/// Shift with `key` selects the range; `then`, alone, goes on from its far end to one picture.
#[track_caller]
fn extends(key: egui::Key, back: bool, row: bool, then: egui::Key) {
    let d = tempfile::tempdir().unwrap();
    let mut h = on_tile(d.path(), true, DIFFUSE);
    let (keys, cols, at) = start_for(&h, back);
    click_tile(&mut h, &keys[at]);
    assert_picture(&h, &keys[at]);
    press(&mut h, egui::Modifiers::SHIFT, key);
    let by = if row { cols } else { 1 };
    let to = if back { at - by } else { at + by };
    let range = &keys[at.min(to)..=at.max(to)];
    let m = &h.state().0;
    assert_eq!(m.selected_items(), range);
    assert!(m.settings.set_view_3d && m.expanded.is_none() && !picture_up(&h));
    let title = format!("{} textures selected", range.len());
    assert!(h.query_by_label(&title).is_some());
    press(&mut h, egui::Modifiers::NONE, then);
    let next = if then == egui::Key::ArrowLeft {
        to - 1
    } else {
        to + 1
    };
    assert_picture(&h, &keys[next]);
}

#[test]
fn shift_left_extends() {
    extends(egui::Key::ArrowLeft, true, false, egui::Key::ArrowLeft);
}

#[test]
fn shift_right_extends() {
    extends(egui::Key::ArrowRight, false, false, egui::Key::ArrowRight);
}

#[test]
fn shift_up_extends() {
    extends(egui::Key::ArrowUp, true, true, egui::Key::ArrowRight);
}

#[test]
fn shift_down_extends() {
    extends(egui::Key::ArrowDown, false, true, egui::Key::ArrowLeft);
}

#[test]
fn ctrl_a_selects_all_visible() {
    let d = tempfile::tempdir().unwrap();
    let mut h = on_tile(d.path(), true, DIFFUSE);
    let (keys, _) = grid(&h);
    press(&mut h, egui::Modifiers::COMMAND, egui::Key::A);
    let m = &h.state().0;
    assert_eq!(m.selected_items(), keys);
    assert!(m.settings.set_view_3d && !picture_up(&h));
    let title = format!("{} textures selected", keys.len());
    assert!(h.query_by_label(&title).is_some());
}

#[test]
fn f2_opens_rename_for_the_texture() {
    let d = tempfile::tempdir().unwrap();
    let mut h = on_tile(d.path(), true, DIFFUSE);
    press(&mut h, egui::Modifiers::NONE, egui::Key::F2);
    match &h.state().0.dialog {
        Some(sdc_gui::model::Dialog::Rename(r)) => assert_eq!(r.keys, [DIFFUSE]),
        _ => panic!("no rename dialog"),
    }
}

/// Tab until the focus is on the widget over `at`.
fn tab_to(h: &mut H, at: egui::Pos2) {
    for _ in 0..120 {
        let focused = h.ctx.memory(|m| m.focused());
        if focused
            .and_then(|id| h.ctx.read_response(id))
            .is_some_and(|r| r.rect.contains(at))
        {
            return;
        }
        h.key_press(egui::Key::Tab);
        h.run_steps(2);
    }
    panic!("Tab never reached {at:?}");
}

#[track_caller]
fn turns_preview_on(key: egui::Key) {
    const NONE: egui::Modifiers = egui::Modifiers::NONE;
    let d = tempfile::tempdir().unwrap();
    let mut h = on_tile(d.path(), false, DIFFUSE);
    press(&mut h, NONE, key);
    assert_picture(&h, DIFFUSE);
    // On an open picture it changes nothing.
    let view = &mut h.state_mut().0.view;
    (view.mip, view.zoom) = (2, 3.0);
    press(&mut h, NONE, key);
    assert_picture(&h, DIFFUSE);
    let view = &h.state().0.view;
    assert_eq!((view.mip, view.zoom), (2, 3.0));

    // A tile, then a helper's row, that has the focus while another texture is selected.
    let helper = "landscape/rock01_ao.png";
    for item in [DIFFUSE, helper] {
        let d = tempfile::tempdir().unwrap();
        let mut h = on_tile(d.path(), false, LEAF_PNG);
        if item == helper {
            h.get_by_label_contains("Helper rock01_ao.png").focus();
            h.run_steps(2);
        } else {
            let at = tile(&h, item).rect().center();
            tab_to(&mut h, at);
            let ring = h.ctx.global_style().visuals.selection.stroke.color;
            assert!(
                shapes(&h).iter().any(|s| matches!(s, egui::Shape::Rect(r)
                    if r.stroke == egui::Stroke::new(2.0, ring) && r.rect.contains(at))),
                "the focus shows"
            );
        }
        assert_settings_only(&h, LEAF_PNG);
        press(&mut h, NONE, key);
        assert_picture(&h, item);
    }

    // With Shift it is a Shift click.
    let d = tempfile::tempdir().unwrap();
    let mut h = on_tile(d.path(), false, LEAF_PNG);
    let at = tile(&h, DIFFUSE).rect().center();
    tab_to(&mut h, at);
    press(&mut h, egui::Modifiers::SHIFT, key);
    assert!(h.state().0.in_bulk() && h.state().0.expanded.is_none());

    // Over several selected textures it is a look (Note RH5).
    let d = tempfile::tempdir().unwrap();
    let mut h = on_tile(d.path(), false, LEAF_PNG);
    tile(&h, ODD_PNG).click_modifiers(CTRL);
    rest(&mut h);
    let at = tile(&h, DIFFUSE).rect().center();
    tab_to(&mut h, at);
    press(&mut h, NONE, key);
    let m = &h.state().0;
    assert_eq!(m.selected_items(), [LEAF_PNG, ODD_PNG]);
    assert_eq!(m.expanded.as_deref(), Some(DIFFUSE));
    assert!(!m.settings.set_view_3d);

    // A picture on a card still opens its set.
    let d = tempfile::tempdir().unwrap();
    let mut h = on_tile(d.path(), true, LEAF_PNG);
    let at = chip(&h, ROCK, "D").rect().center();
    tab_to(&mut h, at);
    press(&mut h, NONE, key);
    assert_set_on_mesh(&h, ROCK);
}

#[test]
fn enter_turns_preview_on() {
    turns_preview_on(egui::Key::Enter);
}

#[test]
fn space_turns_preview_on() {
    turns_preview_on(egui::Key::Space);
}

/// On a picture after a click on its tile: `esc_turns_it_off_for_the_next_texture_too`.
#[test]
fn esc_turns_preview_off() {
    const NONE: egui::Modifiers = egui::Modifiers::NONE;
    let focus = |h: &mut H, name: &str| {
        h.get_by_label(name).focus();
        h.run_steps(2);
        assert!(h.get_by_label(name).is_focused(), "premise: {name}");
    };
    // After a click in the picture, and with the focus on a button of it.
    for button_focused in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut h = on_tile(d.path(), true, DIFFUSE);
        if button_focused {
            focus(&mut h, "1:1");
        } else {
            let label = h.get_by_label_contains("Not encoded").rect();
            click_at(&mut h, label.center() + egui::vec2(0.0, 100.0));
        }
        assert_picture(&h, DIFFUSE);
        press(&mut h, NONE, egui::Key::Escape);
        assert_settings_only(&h, DIFFUSE);
    }
    // From the mesh.
    for button_focused in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (m, toml) = saving(d.path());
        let mut h = harness(m, 1400.0);
        assert_set_on_mesh(&h, ROCK);
        if button_focused {
            focus(&mut h, SETTINGS_BUTTON);
        }
        press(&mut h, NONE, egui::Key::Escape);
        assert!(slot_rows(&h) && !mesh_up(&h), "focus {button_focused}");
        assert!(!saved_on(&toml));
        assert_eq!(h.state().0.resolved_selection().view().unwrap().id, ROCK);
    }
    // A set's slots without a graphics device: there is nothing to turn off.
    let d = tempfile::tempdir().unwrap();
    let (mut m, toml) = saving(d.path());
    m.gpu_available = false;
    let mut h = harness(m, 1400.0);
    assert!(slot_rows(&h));
    press(&mut h, NONE, egui::Key::Escape);
    assert!(slot_rows(&h) && saved_on(&toml));
}

/// The click waits a frame for the focused button, and Esc comes in the frame that runs it: it finds no mesh any more.
#[test]
fn esc_after_a_deferred_ctrl_click() {
    let d = tempfile::tempdir().unwrap();
    let (m, toml) = saving(d.path());
    let mut h = harness(m, 1400.0);
    let at = chip(&h, LEAF, "D").rect().center();
    h.hover_at(at);
    h.get_by_label(SETTINGS_BUTTON).focus();
    h.run_steps(2);
    let events = &mut h.input_mut().events;
    events.push(egui::Event::ModifiersChanged(CTRL));
    for pressed in [true, false] {
        events.push(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: CTRL,
        });
    }
    h.step();
    assert_eq!(h.state().0.after_commit.len(), 1, "premise: it waits");
    let events = &mut h.input_mut().events;
    events.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    events.push(pressed(egui::Key::Escape));
    h.step();
    assert_eq!(h.state().0.selected_sets().len(), 2);
    assert!(h.query_by_label("2 sets selected").is_some());
    assert!(h.state().0.settings.set_view_3d && saved_on(&toml));
}

/// The other way round: the deferred click leaves one set on its mesh, and the Esc of that frame turns it off.
#[test]
fn esc_after_a_deferred_click_that_brings_the_mesh() {
    let d = tempfile::tempdir().unwrap();
    let (m, toml) = saving(d.path());
    let mut h = harness(m, 1400.0);
    chip(&h, LEAF, "D").click_modifiers(CTRL);
    rest(&mut h);
    assert_eq!(h.state().0.selected_sets().len(), 2, "premise");
    let at = beside(&h, ROCK);
    h.hover_at(at);
    h.get_by_label("Open").focus();
    h.run_steps(2);
    for pressed in [true, false] {
        h.input_mut().events.push(button(at, pressed));
    }
    h.step();
    assert_eq!(h.state().0.after_commit.len(), 1, "premise: it waits");
    assert!(!mesh_up(&h), "premise");
    h.input_mut().events.push(pressed(egui::Key::Escape));
    h.step();
    rest(&mut h);
    assert_eq!(h.state().0.resolved_selection().view().unwrap().id, ROCK);
    assert!(slot_rows(&h) && !mesh_up(&h));
    assert!(!saved_on(&toml));
}

#[test]
fn esc_belongs_to_the_field_menu_or_dialog_first() {
    const NONE: egui::Modifiers = egui::Modifiers::NONE;
    let search = |h: &mut H| {
        h.get_by_role_and_label(Role::TextInput, "Search textures")
            .click();
        rest(h);
        assert!(h.ctx.egui_wants_keyboard_input(), "premise: a field");
    };
    let list = |h: &mut H| {
        let strip = panel(&h.ctx, "preview-settings");
        h.query_all_by_role(Role::ComboBox)
            .find(|n| strip.contains(n.rect().center()))
            .expect("a list beside the picture")
            .click();
        rest(h);
        assert!(egui::Popup::is_any_open(&h.ctx), "premise: a list");
    };
    let dialog = |h: &mut H| {
        h.state_mut().0.dialog = Some(sdc_gui::model::Dialog::Error("Boom".into()));
        rest(h);
    };
    let first: [&dyn Fn(&mut H); 3] = [&search, &list, &dialog];
    for (n, open) in first.into_iter().enumerate() {
        let d = tempfile::tempdir().unwrap();
        let mut h = on_tile(d.path(), true, DIFFUSE);
        open(&mut h);
        press(&mut h, NONE, egui::Key::Escape);
        assert_picture(&h, DIFFUSE);
        assert!(!h.ctx.egui_wants_keyboard_input(), "{n}: the field is left");
        assert!(!egui::Popup::is_any_open(&h.ctx), "{n}");
        assert!(h.state().0.dialog.is_none(), "{n}");
        press(&mut h, NONE, egui::Key::Escape);
        assert_settings_only(&h, DIFFUSE);
    }
}

#[test]
fn the_picture_keys_still_work() {
    use egui::Key;
    use sdc_gui::model::view::Channel;
    const NONE: egui::Modifiers = egui::Modifiers::NONE;
    let d = tempfile::tempdir().unwrap();
    let mut h = on_tile(d.path(), true, DIFFUSE);
    let (keys, _) = grid(&h);
    let at = keys.iter().position(|k| k == DIFFUSE).unwrap();
    press(&mut h, NONE, Key::OpenBracket);
    assert_picture(&h, &keys[at - 1]);
    press(&mut h, NONE, Key::CloseBracket);
    assert_picture(&h, DIFFUSE);
    idle(&mut h.state_mut().0);
    h.run_steps(2);
    let view = |h: &H| h.state().0.view.clone();
    assert!(!view(&h).lens && !view(&h).tile);
    press(&mut h, NONE, Key::L);
    press(&mut h, NONE, Key::T);
    assert!(view(&h).lens && view(&h).tile);
    for (key, channel) in [
        (Key::Num2, Channel::R),
        (Key::Num3, Channel::G),
        (Key::Num4, Channel::B),
        (Key::Num5, Channel::A),
        (Key::Num6, Channel::AlphaMask),
        (Key::Num1, Channel::Rgba),
    ] {
        press(&mut h, NONE, key);
        assert_eq!(view(&h).channel, channel, "{key:?}");
    }
    press(&mut h, NONE, Key::PageDown);
    assert_eq!(view(&h).mip, 1);
    press(&mut h, NONE, Key::PageUp);
    assert_eq!(view(&h).mip, 0);
    assert_picture(&h, DIFFUSE);
}

#[test]
fn a_text_field_keeps_its_keys() {
    use egui::Key;
    let d = tempfile::tempdir().unwrap();
    let mut h = on_tile(d.path(), true, DIFFUSE);
    h.get_by_role_and_label(Role::TextInput, "Search textures")
        .click();
    rest(&mut h);
    let none = egui::Modifiers::NONE;
    for (mods, key) in [
        (none, Key::ArrowLeft),
        (none, Key::ArrowRight),
        (none, Key::ArrowUp),
        (none, Key::ArrowDown),
        (egui::Modifiers::SHIFT, Key::ArrowLeft),
        (egui::Modifiers::COMMAND, Key::A),
        (none, Key::F2),
        (none, Key::Enter),
    ] {
        assert!(h.ctx.egui_wants_keyboard_input(), "before {key:?}");
        press(&mut h, mods, key);
        assert_picture(&h, DIFFUSE);
        assert!(h.state().0.dialog.is_none(), "{key:?}");
    }
}

// ---- the button ----

/// The Preview buttons in the centre.
fn preview_buttons(h: &H) -> Vec<Node<'_>> {
    let centre = sdc_gui::ui::centre_rect(&h.ctx).unwrap();
    h.query_all_by_role_and_label(Role::Button, "Preview")
        .filter(|n| centre.contains(n.rect().center()))
        .collect()
}

/// The one Preview button: whether it is on, and its rect.
#[track_caller]
fn preview_button(h: &H) -> (bool, egui::Rect) {
    let all = preview_buttons(h);
    assert_eq!(all.len(), 1, "one Preview button");
    let on = all[0].accesskit_node().toggled().expect("a toggle");
    (on == egui::accesskit::Toggled::True, all[0].rect())
}

/// The controls of the centre, each with its whole rect and the part of it that takes a click.
fn centre_controls(h: &H) -> Vec<(String, egui::Rect, egui::Rect)> {
    let centre = sdc_gui::ui::centre_rect(&h.ctx).unwrap();
    let hit: Vec<_> = h.ctx.viewport(|v| {
        let all = v.prev_pass.widgets.layers().flat_map(|(_, ws)| ws);
        all.map(|w| (w.rect, w.interact_rect)).collect()
    });
    let roles = [
        Role::Button,
        Role::CheckBox,
        Role::ComboBox,
        Role::Link,
        Role::RadioButton,
        Role::Slider,
        Role::SpinButton,
        Role::TextInput,
    ];
    let mut out = vec![];
    for n in roles.iter().flat_map(|r| h.query_all_by_role(*r)) {
        let r = n.rect();
        if centre.contains(r.center()) {
            let name = n.accesskit_node().label().unwrap_or_default();
            let part = hit.iter().find(|(w, _)| *w == r);
            out.push((name, r, part.map_or(egui::Rect::NOTHING, |w| w.1)));
        }
    }
    out
}

/// The control named `name` is whole, inside the centre and under no other.
#[track_caller]
fn assert_free(h: &H, name: &str, what: &str) {
    let centre = sdc_gui::ui::centre_rect(&h.ctx).unwrap();
    let all = centre_controls(h);
    let at = all.iter().position(|c| c.0 == name);
    let at = at.unwrap_or_else(|| panic!("{what}: no {name}"));
    let (_, r, part) = &all[at];
    assert!(centre.contains_rect(*r), "{what}: {r:?} in {centre:?}");
    assert_eq!(part, r, "{what}: {name} is cut or covered");
    for (i, (other, q, _)) in all.iter().enumerate() {
        let over = r.intersect(*q);
        assert!(
            i == at || over.width() <= 0.5 || over.height() <= 0.5,
            "{what}: {name} {r:?} overlaps {other} {q:?}"
        );
    }
}

/// In the centre's corner, at one place whatever the centre shows, so a second press takes the first one back.
#[test]
fn the_button_is_top_right_in_all_four_views() {
    for w in [960.0, 1100.0, 1280.0, 1600.0] {
        let d = tempfile::tempdir().unwrap();
        let mut h = harness(on_mesh(d.path(), false), w);
        let mut place = None;
        for (texture, on) in [(false, false), (false, true), (true, false), (true, true)] {
            let what = format!("{w}, texture {texture}, on {on}");
            let m = &mut h.state_mut().0;
            if texture {
                m.select_item(DIFFUSE);
            } else {
                select(m, ROCK);
            }
            m.set_preview_on(on);
            rest(&mut h);
            match (texture, on) {
                (false, false) => assert!(slot_rows(&h) && !mesh_up(&h), "{what}"),
                (false, true) => assert_set_on_mesh(&h, ROCK),
                (true, false) => assert_settings_only(&h, DIFFUSE),
                (true, true) => {
                    assert_picture(&h, DIFFUSE);
                    // The strip under 1280 px, else the open settings, which the toolbar spans too.
                    let strip = h.query_by_label("Preview settings").is_some();
                    assert_eq!(strip, w < 1280.0, "{what}");
                }
            }
            let centre = sdc_gui::ui::centre_rect(&h.ctx).unwrap();
            let (shown, r) = preview_button(&h);
            assert_eq!(shown, on, "{what}");
            // The centre has a margin of 8 px.
            let gap = centre.right_top() - r.right_top();
            assert!(
                (gap.x - 8.0).abs() < 0.5 && (gap.y + 8.0).abs() < 0.5,
                "{what}: {r:?} in the corner of {centre:?}"
            );
            assert_eq!(*place.get_or_insert(r), r, "{what}: it stands still");
            assert_free(&h, "Preview", &what);
            click_at(&mut h, r.center());
            assert_eq!(h.state().0.settings.set_view_3d, !on, "{what}: a click");
            assert_eq!(preview_button(&h).0, !on, "{what}: and it says so");
        }
    }
}

/// The keyboard focus stays on the button while it swaps what the centre shows.
#[test]
fn the_button_keeps_the_focus() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(on_mesh(d.path(), false), 1400.0);
    for texture in [false, true] {
        if texture {
            h.state_mut().0.select_item(DIFFUSE);
            rest(&mut h);
        }
        preview_buttons(&h)[0].focus();
        h.run_steps(2);
        for on in [false, true] {
            press(&mut h, egui::Modifiers::NONE, egui::Key::Space);
            assert_eq!(h.state().0.settings.set_view_3d, on, "texture {texture}");
            assert!(preview_buttons(&h)[0].is_focused(), "texture {texture}");
        }
    }
}

#[test]
fn no_button_on_a_set_without_a_graphics_device() {
    for on in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = on_mesh(d.path(), false);
        m.settings.set_view_3d = on;
        m.gpu_available = false;
        let h = harness(m, 1400.0);
        assert!(slot_rows(&h) && !mesh_up(&h), "saved {on}");
        assert!(preview_buttons(&h).is_empty(), "saved {on}");
    }
}

/// It is there for one set or texture of the plan alone.
#[test]
fn no_button_without_one_selected_entry() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(on_mesh(d.path(), false), 1400.0);
    assert_eq!(preview_buttons(&h).len(), 1, "premise: a set");
    type Show = fn(&mut AppModel);
    let shows: [(&str, Show); 4] = [
        ("nothing", |m| m.clear_selection()),
        ("several textures", |m| m.select_all_visible()),
        ("a set that is gone", |m| {
            m.selection = Selection::SetId("landscape/gone".into())
        }),
        ("a texture that is gone", |m| {
            m.selection = Selection::Item("landscape/gone.png".into())
        }),
    ];
    for on in [false, true] {
        for (what, show) in shows {
            let m = &mut h.state_mut().0;
            m.set_preview_on(on);
            show(m);
            rest(&mut h);
            assert!(preview_buttons(&h).is_empty(), "{what}, on {on}");
        }
    }
}

/// Four reasons, the longest wider than half the room: the three shown wrap beside the button. In the smallest window, where
/// they take two lines at most, "+N more" and the button are still there.
#[test]
fn long_reasons_wrap_beside_the_button() {
    use engine::codes::{Code, Warning};
    for (w, height) in [(1100.0, 900.0), (960.0, 600.0)] {
        for on in [false, true] {
            let what = format!("{w}x{height}, on {on}");
            let d = tempfile::tempdir().unwrap();
            let mut m = on_mesh(d.path(), false);
            m.settings.set_view_3d = on;
            for i in m.items.iter_mut() {
                i.warnings.clear();
                if i.key == DIFFUSE {
                    i.warnings = vec![
                        Warning::new(Code::LossReencode, "again"),
                        Warning::new(Code::TagContentMismatch, "tag"),
                        Warning::new(Code::InNonfinite, "nan"),
                        Warning::new(Code::LossAlphaData, "alpha"),
                    ];
                }
            }
            m.invalidate_views();
            if height < 700.0 {
                // The open bottom panel makes the centre short.
                m.open_problems(None);
            }
            let mut h = harness(m, w);
            h.set_size(egui::vec2(w, height));
            rest(&mut h);
            let reasons: Vec<egui::Rect> = h
                .query_all_by_label_contains("— go to the fix")
                .map(|n| n.rect())
                .collect();
            let (_, button) = preview_button(&h);
            if height > 700.0 {
                assert_eq!(reasons.len(), 3, "{what}");
                let lines = reasons.iter().filter(|r| r.top() > button.bottom());
                assert!(lines.count() > 0, "{what}: premise: they wrap");
            } else {
                assert!(!reasons.is_empty(), "{what}");
                let more = h.get_by_label_contains(" more in Problems").rect();
                assert!(more.bottom() <= button.top() + 48.0, "{what}: {more:?}");
                assert!(more.right() <= button.left(), "{what}: {more:?}");
            }
            for r in &reasons {
                assert!(r.right() <= button.left(), "{what}: {r:?} by {button:?}");
            }
            assert_free(&h, "Preview", &what);
        }
    }
}

#[test]
fn double_click_enter_and_space_on_a_tile_turn_it_on() {
    for key in [None, Some(egui::Key::Enter), Some(egui::Key::Space)] {
        let d = tempfile::tempdir().unwrap();
        let mut h = on_tile(d.path(), false, DIFFUSE);
        assert!(!preview_button(&h).0, "premise: off");
        match key {
            Some(key) => press(&mut h, egui::Modifiers::NONE, key),
            None => {
                for _ in 0..2 {
                    tile(&h, DIFFUSE).click();
                }
                rest(&mut h);
            }
        }
        assert_picture(&h, DIFFUSE);
        assert!(preview_button(&h).0, "{key:?}");
    }
}

/// A look over several textures (Note RH5) is a picture too: the button is on, whatever is saved, and a click goes back
/// to the bulk panel, as Esc does. The palette's command does the same.
#[test]
fn the_button_ends_a_look_over_several_textures() {
    for (on, command) in [(false, false), (true, false), (false, true), (true, true)] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, toml) = saving(d.path());
        m.set_preview_on(on);
        let mut h = harness(m, 1400.0);
        click_tile(&mut h, DIFFUSE);
        tile(&h, LEAF_PNG).click_modifiers(CTRL);
        rest(&mut h);
        press(&mut h, egui::Modifiers::NONE, egui::Key::Enter);
        assert!(picture_up(&h), "premise: a look, saved {on}");
        let (shown, r) = preview_button(&h);
        assert!(shown, "saved {on}");
        let run = |h: &mut H| {
            let ctx = h.ctx.clone();
            sdc_gui::ui::actions::run("set-3d", &mut h.state_mut().0, &ctx);
            rest(h);
        };
        if command {
            run(&mut h);
        } else {
            click_at(&mut h, r.center());
        }
        assert!(!picture_up(&h), "saved {on}, command {command}");
        assert_eq!(h.state().0.selected_items(), [DIFFUSE, LEAF_PNG]);
        assert!(h.query_by_label("2 textures selected").is_some());
        assert_eq!(saved_on(&toml), on, "command {command}");
        // With no picture over them the command still sets what the next single one shows.
        run(&mut h);
        assert_eq!(saved_on(&toml), !on, "command {command}");
    }
}

/// The click ends the look and writes nothing, also when a plan lands before it acts and leaves one texture selected:
/// that one then shows its own picture.
#[test]
fn a_plan_that_lands_in_a_click_on_a_look_changes_no_setting() {
    let packed = "landscape/rock01_rmaos";
    for full in [false, true] {
        for looked in [DIFFUSE, packed] {
            let what = format!("full {full}, a look at {looked}");
            let d = tempfile::tempdir().unwrap();
            let (m, toml) = saving(d.path());
            let mut h = harness(m, 1400.0);
            click_tile(&mut h, DIFFUSE);
            tile(&h, packed).click_modifiers(CTRL);
            rest(&mut h);
            h.state_mut().0.expand(looked);
            rest(&mut h);
            assert!(picture_up(&h) && h.state().0.in_bulk(), "premise: {what}");
            let m = &mut h.state_mut().0;
            m.hold_plan_results = true;
            no_helpers(m);
            let (partials, planned) = collect(m, 1, 1);
            let (first, then) = if full {
                (planned, partials)
            } else {
                (partials, planned)
            };
            click_in_one_frame(&mut h);
            let m = &mut h.state_mut().0;
            assert_eq!(m.after_commit.len(), 1, "premise: it waits, {what}");
            deliver(m, first);
            assert!(!m.in_bulk() && m.item(packed).is_none(), "premise: {what}");
            h.run_steps(2);
            finish(&mut h.state_mut().0, then);
            rest(&mut h);
            assert!(saved_on(&toml), "{what}");
            assert_picture(&h, DIFFUSE);
        }
    }
}

/// The press and the release of a click on the Preview button, in one frame of one pass: egui may draw a frame again,
/// which would hide a wrong first pass.
fn click_in_one_frame(h: &mut H) {
    let at = preview_button(h).1.center();
    click_once_at(h, at);
}

fn click_once_at(h: &mut H, at: egui::Pos2) {
    h.hover_at(at);
    h.run_steps(2);
    h.ctx
        .options_mut(|o| o.max_passes = std::num::NonZeroUsize::MIN);
    for pressed in [true, false] {
        h.input_mut().events.push(button(at, pressed));
    }
    h.step();
}

const RMAOS: &str = "landscape/rock01_rmaos";

/// **Bake limit** of `RMAOS`, which writes when it loses the focus, not while it is typed in.
fn bake_limit(h: &H) -> Option<serde_json::Value> {
    let p = h.state().0.project.as_ref().unwrap();
    p.effective_value(RMAOS, "mips.bake_clamp")
}

/// Types 0.5 into **Bake limit** and stays in the field.
fn type_bake_limit(h: &mut H) {
    h.get_by_role_and_label(Role::SpinButton, "Bake limit")
        .focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("0.5".into()));
    h.run_steps(2);
    assert_ne!(bake_limit(h), Some(json!(0.5)), "premise: not written yet");
}

/// The click takes away the field that is being typed in; its value is written first.
fn typed_then_clicked(click: fn(&mut H)) {
    let d = tempfile::tempdir().unwrap();
    let mut m = on_mesh(d.path(), false);
    m.set_preview_on(false);
    m.select_item(RMAOS);
    let mut h = harness(m, 1600.0);
    h.set_size(egui::vec2(1600.0, 1600.0));
    rest(&mut h);
    type_bake_limit(&mut h);
    click(&mut h);
    h.run_steps(2);
    idle(&mut h.state_mut().0);
    rest(&mut h);
    assert_picture(&h, RMAOS);
    assert_eq!(bake_limit(&h), Some(json!(0.5)));
}

#[test]
fn a_click_on_the_button_keeps_what_is_being_typed() {
    typed_then_clicked(click_in_one_frame);
}

#[test]
fn a_screen_readers_click_keeps_what_is_being_typed() {
    typed_then_clicked(|h| preview_buttons(h)[0].click_accesskit());
}

/// Every control that takes the settings window away, by a click in one frame and by a screen reader's: what is being
/// typed in the window is written first.
#[test]
fn what_is_typed_in_the_settings_window_survives_every_way_out() {
    use engine::codes::{Code, Warning};
    type Prepare = fn(&mut AppModel);
    let ways: [(&str, Prepare); 6] = [
        (" settings…", |_| {}),
        ("Close window", |_| {}),
        ("(Assign…) — go to the fix", |m| {
            let key = view(m, ROCK).key;
            m.sets.iter_mut().find(|s| s.key == key).unwrap().warnings =
                vec![Warning::new(Code::ShaderMissingMap, "no _n")
                    .with_data(json!({"map": "_n", "shader": "pbr"}))];
            m.invalidate_views();
        }),
        ("Open the JSON editor", |m| {
            m.add_section("landscape\\rock01");
            idle(m);
        }),
        // In a menu, so a pointer's click has opened that first, which takes the focus.
        (sdc_gui::ui::header::JSON_EDITOR, |_| {}),
        ("Presets…", |_| {}),
    ];
    let mut lost = vec![];
    for (name, prepare) in ways {
        let menu = [sdc_gui::ui::header::JSON_EDITOR, "Presets…"].contains(&name);
        for reader in [false, true] {
            if menu && !reader {
                continue;
            }
            let d = tempfile::tempdir().unwrap();
            let mut m = on_mesh(d.path(), true);
            // Under the controls.
            m.settings.layout.settings_window = Some([800.0, 300.0, 460.0, 560.0]);
            prepare(&mut m);
            let target = m.resolved_selection().target.clone().unwrap();
            m.pick_card_picture(target, RMAOS);
            let mut h = harness(m, 1600.0);
            h.set_size(egui::vec2(1600.0, 1600.0));
            rest(&mut h);
            assert!(window_open(&h), "premise: {name}");
            type_bake_limit(&mut h);
            if name == "Presets…" {
                h.state_mut().0.choose_preset = Some(h.ctx.cumulative_pass_nr());
                h.run_steps(3);
            } else if menu {
                h.get_by_label("Tools").click_accesskit();
                h.run_steps(3);
            }
            let mut on = h.query_all_by_label_contains(name);
            let n = on.next().unwrap_or_else(|| panic!("no {name}"));
            let at = n.rect().center();
            if reader {
                n.click_accesskit();
                drop(on);
                h.step();
            } else {
                drop(on);
                click_once_at(&mut h, at);
            }
            h.run_steps(4);
            assert!(
                !window_open(&h),
                "{name} at {at}, reader {reader}: it goes away"
            );
            idle(&mut h.state_mut().0);
            if bake_limit(&h) != Some(json!(0.5)) {
                lost.push(format!("{name}, reader {reader}"));
            }
        }
    }
    assert!(lost.is_empty(), "the typed value is lost: {lost:#?}");
}

/// A click on a slot row's picture waits out a double-click. The texture a plan drops meanwhile is not selected, and
/// Preview's state stays: with it on the rows show only where nothing can draw a mesh.
#[test]
fn a_slot_rows_texture_gone_before_its_click_acts_changes_nothing() {
    for on in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, toml) = saving(d.path());
        m.set_preview_on(on);
        let mut h = harness_with(m, State::default(), 1400.0);
        let set = h.state().0.selection.clone();
        let at = h
            .query_all_by_label_contains(" thumbnail")
            .find(|n| n.accesskit_node().label().unwrap().contains("RMAOS"))
            .expect("the packed map's row")
            .rect()
            .center();
        click_once_at(&mut h, at);
        let m = &mut h.state_mut().0;
        no_helpers(m);
        idle(m);
        assert!(m.item(RMAOS).is_none(), "premise: it left the plan");
        assert_eq!(m.selection, set, "premise: the click still waits");
        h.run_steps(40);
        assert_eq!(h.state().0.selection, set, "saved {on}");
        assert!(slot_rows(&h), "saved {on}");
        assert_eq!(saved_on(&toml), on);
    }
}

/// The button is drawn before the rest of the centre, which stays whole in the frame of the click.
#[test]
fn the_frame_of_the_click_is_drawn_whole() {
    let texts = |h: &H| {
        let centre = sdc_gui::ui::centre_rect(&h.ctx).unwrap();
        let all = shapes(h).into_iter().filter_map(|s| match s {
            egui::Shape::Text(t) if centre.contains(t.pos) => Some(t.galley.text().to_string()),
            _ => None,
        });
        all.collect::<Vec<_>>()
    };
    for texture in [false, true] {
        for on in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let mut m = on_mesh(d.path(), false);
            m.set_preview_on(on);
            if texture {
                m.select_item(DIFFUSE);
            }
            let mut h = harness(m, 1600.0);
            rest(&mut h);
            idle(&mut h.state_mut().0);
            rest(&mut h);
            let before = texts(&h);
            click_in_one_frame(&mut h);
            assert_eq!(texts(&h), before, "texture {texture}, on {on}");
            h.run_steps(2);
            assert_eq!(h.state().0.settings.set_view_3d, !on);
        }
    }
}

// ---- the mesh's settings button ----

/// The rect painted as `r`'s frame.
fn frame_of(h: &H, r: egui::Rect) -> egui::epaint::RectShape {
    let near = |a: egui::Rect| a.expand(0.6).contains_rect(r) && r.expand(0.6).contains_rect(a);
    let found = shapes(h).into_iter().find_map(|s| match s {
        egui::Shape::Rect(x) if near(x.rect) => Some(x),
        _ => None,
    });
    found.unwrap_or_else(|| panic!("nothing is painted at {r:?}"))
}

#[test]
fn the_button_is_filled_while_closed_and_outlined_while_open() {
    use egui::accesskit::Toggled;
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let d = tempfile::tempdir().unwrap();
        let mut h = harness(on_mesh(d.path(), false), 1400.0);
        h.ctx.set_theme(theme);
        rest(&mut h);
        let selection = h.ctx.global_style().visuals.selection;
        let ring = |h: &H, r: egui::Rect| {
            let want = egui::Stroke::new(2.0, selection.stroke.color);
            let drawn = |s: &egui::Shape| match s {
                egui::Shape::Rect(x) => x.stroke == want && x.rect.contains_rect(r),
                _ => false,
            };
            shapes(h).iter().any(drawn)
        };
        let state = |h: &H| {
            let n = h.get_by_role_and_label(Role::Button, SETTINGS_BUTTON);
            (n.accesskit_node().toggled(), n.rect())
        };
        let (toggled, r) = state(&h);
        assert_eq!(toggled, Some(Toggled::False), "{theme:?}");
        assert_eq!(frame_of(&h, r).fill, selection.bg_fill, "{theme:?}: filled");
        assert!(!ring(&h, r), "{theme:?}: no ring before any focus");
        let normal = preview_button(&h).1.height();
        assert_eq!(
            r.height(),
            normal,
            "{theme:?}: no taller than its neighbour"
        );
        h.get_by_label(SETTINGS_BUTTON).focus();
        h.run_steps(2);
        assert!(ring(&h, r), "{theme:?}: the focus shows");
        press(&mut h, egui::Modifiers::NONE, egui::Key::Enter);
        assert!(window_open(&h), "{theme:?}: Enter opens it");
        let (toggled, same) = state(&h);
        assert_eq!(toggled, Some(Toggled::True), "{theme:?}");
        assert_eq!(same, r, "{theme:?}: it stands still");
        assert!(h.get_by_label(SETTINGS_BUTTON).is_focused(), "{theme:?}");
        h.ctx.memory_mut(|m| m.stop_text_input());
        h.run_steps(2);
        assert_eq!(state(&h).1, r, "{theme:?}: nor does the focus move it");
        let frame = frame_of(&h, r);
        assert_eq!(frame.fill.a(), 0, "{theme:?}: {frame:?}");
        assert!(!frame.stroke.is_empty(), "{theme:?}: outlined");
        click_at(&mut h, r.center());
        assert!(!window_open(&h), "{theme:?}: a click closes it");
    }
}

#[test]
fn closing_and_reopening_keeps_the_texture() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(on_mesh(d.path(), false), 1400.0);
    chip(&h, ROCK, "N").click();
    rest(&mut h);
    let file = "rock01_normal.png";
    assert_picked(&h, ROCK, file);
    h.get_by_label("Close window").click();
    rest(&mut h);
    assert!(!window_open(&h) && !h.state().0.settings.set_settings_open);
    h.get_by_label(&format!("{file} settings…")).click();
    rest(&mut h);
    assert_picked(&h, ROCK, file);
}

#[test]
fn it_names_what_it_opens() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(on_mesh(d.path(), false), 1400.0);
    let only = |h: &H, want: &str| {
        let all: Vec<_> = h
            .query_all_by_label_contains(" settings…")
            .filter_map(|n| n.accesskit_node().label())
            .collect();
        assert_eq!(all, [want]);
    };
    only(&h, SETTINGS_BUTTON);
    chip(&h, ROCK, "D").click();
    rest(&mut h);
    only(&h, "rock01.png settings…");
    let at = beside(&h, ROCK);
    click_at(&mut h, at);
    only(&h, SETTINGS_BUTTON);
}

/// The mesh's view with everything it reads in the background: its lines above the mesh are all there.
fn mesh_ready(h: &mut H) {
    let t = std::time::Instant::now();
    loop {
        rest(h);
        if !h.state().1.set3d.busy() {
            return rest(h);
        }
        assert!(t.elapsed().as_secs() < 60, "the mesh's view is ready");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// The name beside it gives way, the button is cut at its end, and the mesh keeps its height.
#[test]
fn a_long_file_name_is_cut_and_keeps_its_name() {
    let file = format!("{}.png", "f".repeat(116));
    for w in [960.0, 1100.0, 1280.0, 1600.0] {
        for own_diffuse in [true, false] {
            for long_set in [true, false] {
                let what = format!("{w}, own diffuse {own_diffuse}, long set name {long_set}");
                let d = tempfile::tempdir().unwrap();
                let mut m = no_albedo_pair(d.path());
                let (mut id, item) = if own_diffuse {
                    (WALL.to_string(), WALL_N)
                } else {
                    ("arch/leaf".to_string(), "arch/leaf_n.png")
                };
                if long_set {
                    let long = format!("arch/{}", "n".repeat(195));
                    if own_diffuse {
                        m.set_input_name(&id, &format!("textures/{long}")).unwrap();
                    } else {
                        m.rename_set(&id, &long).unwrap();
                    }
                    idle(&mut m);
                    id = long;
                }
                m.items.iter_mut().find(|i| i.key == item).unwrap().name = file.clone();
                select(&mut m, &id);
                m.settings.set_view_3d = true;
                open_texture_groups(&mut m);
                let mut h = harness(m, w);
                mesh_ready(&mut h);
                let mesh = |h: &H| h.get_by_label(FRAME_LABEL).rect();
                let before = mesh(&h);
                let sets = panel(&h.ctx, "sets").right();
                assert!(before.left() >= sets, "{what}: {before:?} beside {sets}");
                assert_free(&h, SETTINGS_BUTTON, &what);
                let m = &mut h.state_mut().0;
                m.pick_card_picture(SetTarget::view(&view(m, &id)), item);
                m.settings.set_settings_open = false;
                mesh_ready(&mut h);
                let name = format!("{file} settings…");
                assert_free(&h, &name, &what);
                let button = h.get_by_label(&name);
                let r = button.rect();
                let help = button.accesskit_node().description().unwrap_or_default();
                assert!(help.contains(&name), "{what}: {help}");
                let painted = painted_in(&h, r);
                assert!(
                    painted.ends_with('…') && painted_elided(&h, r) && painted.len() > 10,
                    "{what}: {painted}"
                );
                let named = if own_diffuse {
                    let r = h
                        .get_by_role_and_label(Role::TextInput, "Input name")
                        .rect();
                    // The box's own 160 px, inside its frame's margin.
                    assert!(r.width() >= 160.0, "{what}: the name box {r:?}");
                    r
                } else {
                    let centre = sdc_gui::ui::centre_rect(&h.ctx).unwrap();
                    h.query_all_by_label(&id)
                        .map(|n| n.rect())
                        .find(|r| centre.contains(r.center()))
                        .expect("the heading")
                };
                assert!(
                    named.right() <= r.left() && r.y_range().contains(named.center().y),
                    "{what}: {named:?} in the row of {r:?}"
                );
                assert_eq!(mesh(&h), before, "{what}: the mesh keeps its room");
                // The cut button works on all of its width, and opens the settings it names.
                click_at(&mut h, r.right_center() - egui::vec2(4.0, 0.0));
                assert_eq!(title(&h), format!("{file} settings"), "{what}");
                let ticks = mip_ticks(&h);
                assert!(
                    ticks.len() == 1 && window(&h).contains(ticks[0].0.center()),
                    "{what}: {ticks:?}"
                );
            }
        }
    }
}

#[test]
fn no_button_when_there_is_nothing_to_open() {
    let d = tempfile::tempdir().unwrap();
    let mut m = on_mesh(d.path(), false);
    m.settings.layout.settings_window = None;
    m.set_target(engine::config::Target::Vanilla);
    idle(&mut m);
    let mut h = harness(m, 1400.0);
    let v = view(&h.state().0, ROCK);
    assert!(!v.skin, "premise: a plain set");
    assert!(mesh_up(&h), "premise");
    assert!(h.query_by_label_contains(" settings…").is_none());
    // A picture on its card has settings.
    chip(&h, ROCK, "D").click();
    rest(&mut h);
    assert_eq!(title(&h), "rock01.png settings");
    // Three long reasons push the button down (Note RJ14); the window opens under it all the same (Note RA6).
    let button = h.get_by_label("rock01.png settings…").rect();
    assert!(window(&h).top() >= button.bottom(), "{button:?}");
}

// ---- the table of Note RA ----

/// What the centre and the settings window show for each click, from a fresh selection.
#[test]
fn every_row_of_the_table_with_real_clicks() {
    let shift = egui::Modifiers::SHIFT;
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(on_mesh(d.path(), false), 1400.0);
    let fresh = |h: &mut H, on: bool| {
        let m = &mut h.state_mut().0;
        m.clear_selection();
        m.set_preview_on(on);
        m.settings.set_settings_open = false;
        rest(h);
        assert!(!mesh_up(h) && !picture_up(h) && !slot_rows(h) && !window_open(h));
    };
    let assert_slots = |h: &H| {
        let set = SetTarget::view(&view(&h.state().0, ROCK)).selection();
        assert_eq!(h.state().0.selection, set);
        assert!(slot_rows(h) && !mesh_up(h) && !picture_up(h) && !window_open(h));
        assert!(mip_ticks(h).is_empty(), "no texture's settings");
    };

    // A set.
    for on in [false, true] {
        fresh(&mut h, on);
        let at = beside(&h, ROCK);
        click_at(&mut h, at);
        if on {
            assert_set_on_mesh(&h, ROCK);
            assert!(!window_open(&h) && mip_ticks(&h).is_empty());
        } else {
            assert_slots(&h);
        }
    }
    // A picture on its card, plain and with Shift.
    for on in [false, true] {
        for mods in [egui::Modifiers::NONE, shift] {
            fresh(&mut h, on);
            chip(&h, ROCK, "N").click_modifiers(mods);
            rest(&mut h);
            match (on, mods == shift) {
                (true, _) => assert_picked(&h, ROCK, "rock01_normal.png"),
                (false, false) => assert_slots(&h),
                (false, true) => assert_settings_only(&h, "landscape/rock01_normal.png"),
            }
        }
    }
    // And with Ctrl: both sets, whatever the button says.
    for on in [false, true] {
        fresh(&mut h, on);
        for set in [ROCK, LEAF] {
            chip(&h, set, "D").click_modifiers(CTRL);
            rest(&mut h);
        }
        let m = &h.state().0;
        assert!(m.in_bulk(), "on {on}");
        assert_eq!(m.selected_sets().len(), 2, "on {on}");
        assert_eq!(m.settings.set_view_3d, on);
        assert!(!mesh_up(&h) && !picture_up(&h) && !slot_rows(&h) && !window_open(&h));
    }
    // A tile.
    for on in [false, true] {
        fresh(&mut h, on);
        click_tile(&mut h, DIFFUSE);
        let ticks = mip_ticks(&h);
        assert_eq!(ticks.len(), 1, "on {on}");
        if on {
            assert_picture(&h, DIFFUSE);
            let beside = panel(&h.ctx, "preview-settings");
            assert!(beside.contains(ticks[0].0.center()), "beside the picture");
        } else {
            assert_settings_only(&h, DIFFUSE);
        }
    }
}

const GROUP_SET: &str = "textures/a/wall";
fn stone_card(dir: &std::path::Path) -> AppModel {
    let mut m =
        crate::export_parity::group_window(dir, "[[sets]]\nid='textures/a/wall'\nshader='stone'\n");
    m.settings.set_view_3d = false;
    select(&mut m, GROUP_SET);
    m
}

#[test]
fn round16_a_group_texture_still_has_a_flat_preview() {
    let d = tempfile::tempdir().unwrap();
    let mut m = stone_card(d.path());
    m.click_item("textures/a/wall_n.png", false, false);
    let mut h = harness(m, 1280.);
    assert!(!preview_buttons(&h)[0].accesskit_node().is_disabled());
    preview_buttons(&h)[0].click();
    settle(&mut h);
    assert!(h.state().0.expanded.is_some());
    assert!(!mesh_up(&h));
}

#[test]
fn round16_losing_the_only_group_keeps_the_unavailable_card() {
    let d = tempfile::tempdir().unwrap();
    let mut m = stone_card(d.path());
    std::fs::write(
        d.path().join("Trial.toml"),
        "schema_version=1\nname='Moon'\nbased_on='cs'\nnewest_format='bc6h'\n",
    )
    .unwrap();
    m.replan();
    idle_long(&mut m);
    assert!(m.export_hold().unwrap().contains("stone"));
    m.dialog = None;
    let v = view(&m, GROUP_SET);
    assert!(v.slots.is_empty(), "{:?}", v.slots);
    assert!(sdc_gui::model::sets::editor_cells(&v).is_empty());
    let h = harness(m, 1280.);
    assert!(
        h.query_all_by_value("stone (unavailable)").next().is_some()
            || h.query_all_by_label_contains("stone (unavailable)")
                .next()
                .is_some()
    );
    assert!(preview_buttons(&h)[0].accesskit_node().is_disabled());
}

#[test]
fn round16_the_group_slot_row_offers_explorer() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(stone_card(d.path()), 1600.);
    let centre = sdc_gui::ui::centre_rect(&h.ctx).unwrap();
    h.query_all_by_label_contains("(_n)")
        .find(|n| centre.contains(n.rect().center()))
        .unwrap()
        .click_secondary();
    settle(&mut h);
    h.get_by_label("Show in Explorer");
}

#[test]
fn round16_output_lines_follow_the_group_slot_title() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(stone_card(d.path()), 1600.);
    h.get_by_label_contains("Output files").click();
    settle(&mut h);
    let shows = |h: &H| {
        let v = view(&h.state().0, GROUP_SET);
        let label = format!(
            "{}: ",
            v.slot_label(sdc_gui::model::sets::editor_cells(&v)[1].kind)
        );
        h.query_by_label_contains(&label).is_some()
    };
    assert!(shows(&h));
    let m = &mut h.state_mut().0;
    m.set_field("textures/a/wall_n.png", "subtype", json!("diffuse"));
    idle_long(m);
    settle(&mut h);
    assert!(shows(&h));
}
