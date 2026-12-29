//! Note FB7 (review C6, amendment F): Presets and the TruePBR JSON editor open as centre-column tabs, never as
//! floating windows; Pop out moves a view to an OS window of its own and Dock brings it back.
use crate::support;
use eframe::egui::{self, accesskit::Role};
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::{AppModel, CentreTab};
use sdc_gui::ui::json_editor::{NAME_LABEL, WINDOW_TITLE};
use support::*;

type H = Harness<'static, AppModel>;

fn harness(m: AppModel) -> H {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 1000.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    h
}

#[test]
fn presets_opens_as_a_centre_tab() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened(d.path()));
    // The same menu item as before: Preset ▾ → Presets….
    h.query_all_by_role(Role::ComboBox)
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
    h.run();
    assert!(h.state().presets_open);
    assert_eq!(h.state().centre_front(), CentreTab::Presets);
    assert_in_centre(&h, "Presets tab");
    assert_in_centre(&h, "Pop out Presets");
    assert_in_centre(
        &h,
        "Built-in presets are read-only: Duplicate makes an editable copy.",
    );
    assert_eq!(windows(&h), 0, "no floating Presets window");
}

#[test]
fn json_editor_opens_as_a_centre_tab() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(pbr_opened(d.path()));
    h.get_by_label("Tools").click();
    h.run();
    h.get_by_label(sdc_gui::ui::header::JSON_EDITOR).click();
    h.run();
    h.run();
    assert!(h.state().json_editor_open);
    assert_eq!(h.state().centre_front(), CentreTab::Json);
    assert_in_centre(&h, &format!("{WINDOW_TITLE} tab"));
    assert_in_centre(&h, WINDOW_TITLE);
    assert_in_centre(&h, NAME_LABEL);
    assert_in_centre(&h, &format!("Pop out {WINDOW_TITLE}"));
    assert_eq!(windows(&h), 0, "no floating PGPatcher JSON window");
}

#[test]
fn pop_out_and_dock() {
    for tab in [CentreTab::Presets, CentreTab::Json, CentreTab::Settings] {
        let d = tempfile::tempdir().unwrap();
        let mut m = pbr_opened(d.path());
        match tab {
            CentreTab::Presets => m.open_presets(),
            CentreTab::Settings => m.open_settings_tab(),
            _ => m.open_json_editor(),
        }
        let popped = |m: &AppModel| match tab {
            CentreTab::Presets => m.presets_popped,
            CentreTab::Settings => m.settings_tab_popped,
            _ => m.json_editor_popped,
        };
        let title = match tab {
            CentreTab::Presets => "Presets",
            CentreTab::Settings => "Settings",
            _ => WINDOW_TITLE,
        };
        let (pop, dock) = (format!("Pop out {title}"), format!("Dock {title}"));
        let mut h = harness(m);
        h.run();
        assert_eq!(windows(&h), 0, "{tab:?} starts docked");
        h.get_by_label(&pop).click();
        h.run();
        h.run();
        assert!(popped(h.state()), "{tab:?} popped out");
        assert_eq!(
            h.state().centre_front(),
            CentreTab::Selection,
            "the centre shows the selection again"
        );
        assert!(h.query_by_label(&pop).is_none());
        assert_eq!(windows(&h), 1, "{tab:?} is in a viewport of its own");
        h.get_by_label(&dock).click();
        h.run();
        h.run();
        assert!(!popped(h.state()), "{tab:?} docked");
        assert_eq!(h.state().centre_front(), tab);
        assert_eq!(windows(&h), 0);
        assert_in_centre(&h, &pop);
    }
}

/// Rule 8.4: with Presets docked and the JSON editor and Settings (Note JI1) popped out, the three views' controls
/// keep distinct names.
#[test]
fn docked_and_popped_controls_have_distinct_names() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.json_editor_popped = true;
    m.open_json_editor();
    m.settings_tab_popped = true;
    m.open_settings_tab();
    m.open_presets();
    let mut h = harness(m);
    h.run();
    assert_eq!(
        windows(&h),
        2,
        "the JSON editor and Settings are popped out"
    );
    let mut names: Vec<String> = h
        .query_all_by_role(Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .filter(|l| {
            ["Close", "Pop out", "Dock"]
                .iter()
                .any(|p| l.starts_with(p))
        })
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "Close PGPatcher JSON",
            "Close Presets",
            "Close Settings",
            "Dock PGPatcher JSON",
            "Dock Settings",
            "Pop out Presets"
        ],
        "one of each, no two alike"
    );
}

/// A click on a set in the Sets column brings the selection to the front, even the set already selected.
#[test]
fn a_set_click_brings_the_selection_to_the_front() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    let rock = m
        .sets
        .iter()
        .find(|s| s.key.ends_with("landscape/rock01"))
        .expect("the rock set")
        .key
        .clone();
    m.select_set(&rock);
    m.open_presets();
    let mut h = harness(m);
    h.run();
    assert_eq!(h.state().centre_front(), CentreTab::Presets);
    assert!(h
        .query_by_role_and_label(Role::Button, "Slot commands…")
        .is_none());
    h.query_all_by_label("landscape/rock01")
        .find(|n| in_sets_column(&h, n.rect()))
        .expect("the rock set's card")
        .click();
    h.run();
    h.run();
    assert_eq!(h.state().centre_front(), CentreTab::Selection);
    assert!(h.state().presets_open, "Presets stays open as a tab");
    assert_in_centre(&h, "Slot commands…");
}

/// The strip takes one auto id drawn or not, so the widgets after it keep their ids when a view opens or closes.
#[test]
fn the_tab_strip_keeps_later_auto_ids() {
    let next_id = |open: bool| {
        let mut m = AppModel::placeholder(sdc_gui::settings::GuiSettings::default());
        if open {
            m.open_presets();
        }
        let id = std::cell::Cell::new(None);
        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(egui::vec2(800.0, 400.0))
            .build_ui_state(
                |ui, m: &mut AppModel| {
                    sdc_gui::ui::centre_tabs::strip(ui, m);
                    id.set(Some(ui.next_auto_id()));
                },
                m,
            );
        h.run();
        id.get().expect("drawn")
    };
    assert_eq!(next_id(false), next_id(true));
}

/// A leaf with two edited fields (Note JI3: both in the texture panel): its rows carry a hint and a ↺ each. It is large
/// enough for Half to make it smaller: under the size floor the Resize row's hint is the reason (Note RJ16).
fn edited_leaf(dir: &std::path::Path) -> AppModel {
    let mut m = opened(dir);
    let leaf = m.root.as_ref().unwrap().join("landscape/leaf.png");
    let large =
        image::open(&leaf)
            .unwrap()
            .resize_exact(1024, 1024, image::imageops::FilterType::Nearest);
    large.save(&leaf).unwrap();
    m.replan();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    open_texture_groups(&mut m); // groups default to closed; this test reads rows inside them
    m.select_item("landscape/leaf.png");
    m.set_field(
        "landscape/leaf.png",
        "alpha.threshold",
        serde_json::json!(90),
    );
    m.set_field("landscape/leaf.png", "resize", serde_json::json!("half"));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m
}

fn sized(width: f32, m: AppModel) -> H {
    sized_tall(width, 1000.0, m)
}

fn sized_tall(width: f32, height: f32, m: AppModel) -> H {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(width, height))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    h
}

/// Note FI12 (A9): a row's ↺ is laid out before its hint, so it stays inside the centre at every width (the kittest
/// stands in for screenshots at 1100, 1280 and 1600 px). Note JI3: both edited rows, Threshold and Resize, are the
/// texture panel's.
#[test]
fn the_reset_button_stays_on_the_panel() {
    for width in [1100.0f32, 1280.0, 1600.0] {
        let d = tempfile::tempdir().unwrap();
        // Tall enough that the Size group is on screen.
        let h = sized_tall(width, 1600.0, edited_leaf(d.path()));
        let c = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre is drawn");
        let resets: Vec<_> = h.query_all_by_label("↺").map(|n| n.rect()).collect();
        assert_eq!(
            resets.len(),
            2,
            "{width}: the edited Threshold and Resize rows' ↺: {resets:?}"
        );
        for r in &resets {
            assert!(
                c.expand(0.5).contains_rect(*r),
                "{width}: ↺ {r:?} leaves the centre {c:?}"
            );
        }
    }
}
/// A clipped hint keeps its whole text in the AccessKit name and on one tooltip, never two.
#[test]
fn a_clipped_hint_keeps_its_text_on_hover() {
    let text = "from this texture's settings";
    // Note JI3: measured on the centre's rows (the edited Threshold and Resize rows), the drawer closed.
    let visible = |h: &H| {
        let c = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre is drawn");
        let hints = h
            .query_all_by_label(text)
            .map(|n| n.rect())
            .filter(|r| r.min.x >= c.min.x && r.max.y <= c.max.y)
            .collect::<Vec<_>>();
        (c, hints)
    };
    let d = tempfile::tempdir().unwrap();
    let wide = sized(1600.0, edited_leaf(d.path()));
    let natural = visible(&wide).1[0].width();
    let d = tempfile::tempdir().unwrap();
    let mut h = sized(900.0, edited_leaf(d.path()));
    let (centre, before) = visible(&h);
    assert!(!before.is_empty(), "the edited rows show their hint");
    for r in &before {
        assert!(
            centre.expand(0.5).contains_rect(*r),
            "hint {r:?} leaves the centre {centre:?}"
        );
    }
    assert!(
        before.iter().any(|r| r.width() < natural - 5.0),
        "no hint is clipped: {before:?} vs {natural}"
    );
    let all = h.query_all_by_label(text).count();
    h.get_all_by_label(text)
        .find(|n| n.rect() == before[0])
        .unwrap()
        .hover();
    h.run();
    // The tooltip may be shifted to fit the window, so count every node with the text.
    assert_eq!(
        h.query_all_by_label(text).count(),
        all + 1,
        "one tooltip, not two"
    );
}

/// Note FC8, HS9 (I14): a tab click ends the typing in a focused field before the switch hides its view.
#[test]
fn a_tab_click_commits_the_focused_field_before_switching() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.open_json_editor();
    let mut h = harness(m);
    assert_eq!(h.state().centre_front(), CentreTab::Json);
    let steps = h.state().history.undo.len();
    let label = h.get_by_label(NAME_LABEL).rect();
    h.query_all_by_role(Role::TextInput)
        .filter(|n| (n.rect().center().y - label.center().y).abs() < 6.0)
        .min_by(|a, b| a.rect().left().total_cmp(&b.rect().left()))
        .expect("the JSON name field")
        .click();
    h.run();
    h.event(egui::Event::Text("My Pack".into()));
    h.run();
    h.get_by_label("Selection tab").click();
    h.run_steps(3);
    assert_eq!(h.state().centre_front(), CentreTab::Selection);
    let name = h.state().sets_doc.as_ref().unwrap().json_name();
    assert_eq!(name.as_deref(), Some("My Pack"));
    assert_eq!(h.state().history.undo.len(), steps + 1);
}

/// A plan that only gives the selected set another key (its output root moved) is no new selection: the tool in front
/// stays there. Catches a comparison by the key.
#[test]
fn a_plan_that_moves_the_selected_sets_key_leaves_the_tool_in_front() {
    use sdc_gui::model::Selection;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    choose_export(&mut m, d.path().join("one"));
    let rock = |m: &AppModel| {
        let s = m.sets.iter().find(|s| s.key.ends_with("landscape/rock01"));
        s.expect("the rock set").key.clone()
    };
    let old = rock(&m);
    m.select_set(&old);
    m.open_json_editor();
    let mut h = harness(m);
    assert_eq!(h.state().centre_front(), CentreTab::Json, "premise");
    choose_export(h.state_mut(), d.path().join("two"));
    h.run_steps(3);
    let new = rock(h.state());
    assert_ne!(new, old, "premise: the key moved");
    assert_eq!(h.state().selection, Selection::Set(new), "premise");
    assert_eq!(h.state().centre_front(), CentreTab::Json);
    assert_in_centre(&h, NAME_LABEL);
}

// ---- Two windows: a popped-out view in a viewport of its own (Note RT) ----

/// A popped-out view's window: what the test sends it, and what it drew and copied last.
#[derive(Default)]
struct Popped {
    /// One event a frame, as kittest gives them to the main window.
    events: egui::mutex::Mutex<Vec<egui::Event>>,
    tree: std::cell::RefCell<Option<egui_kittest::kittest::State>>,
    /// The next frame carries the title bar's X.
    close: std::cell::Cell<bool>,
    copied: std::cell::RefCell<Vec<String>>,
}

impl Popped {
    fn node<R>(&self, role: Role, name: &str, f: impl FnOnce(egui_kittest::Node<'_>) -> R) -> R {
        let tree = self.tree.borrow();
        let root = tree.as_ref().expect("the window was drawn").root();
        f(egui_kittest::Node::new(root, &self.events, 1.0).get_by_role_and_label(role, name))
    }
    fn click(&self, role: Role, name: &str) {
        self.node(role, name, |n| n.click());
    }
    fn send(&self, e: egui::Event) {
        self.events.lock().push(e);
    }
    fn key(&self, modifiers: egui::Modifiers, key: egui::Key) {
        for pressed in [true, false] {
            self.send(egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            });
        }
    }
}

type Windows =
    std::rc::Rc<std::cell::RefCell<std::collections::BTreeMap<String, std::rc::Rc<Popped>>>>;

/// [`harness`] with every popped-out view in a viewport of its own, with its own input and keyboard focus, as eframe
/// shows it. By default a kittest context draws such a view inside the main window, where both share one focus.
fn two_windows(m: AppModel) -> (H, Windows) {
    let windows = Windows::default();
    let seen = windows.clone();
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut v| {
        let title = v.builder.title.clone().expect("a title");
        let w = seen.borrow_mut().entry(title).or_default().clone();
        let events = {
            let mut q = w.events.lock();
            let n = q.len().min(1);
            q.drain(..n).collect()
        };
        let mut info = egui::ViewportInfo {
            parent: Some(v.ids.parent),
            ..Default::default()
        };
        if w.close.take() {
            info.events.push(egui::ViewportEvent::Close);
        }
        let mut raw = egui::RawInput {
            viewport_id: v.ids.this,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(980.0, 760.0),
            )),
            events,
            ..Default::default()
        };
        raw.viewports.insert(v.ids.this, info);
        let mut out = ctx.run_ui(raw, |ui| (v.viewport_ui_cb)(ui));
        out.textures_delta.clear();
        let copied = out.platform_output.commands.iter().filter_map(|c| match c {
            egui::OutputCommand::CopyText(t) => Some(t.clone()),
            _ => None,
        });
        w.copied.borrow_mut().extend(copied);
        let update = out.platform_output.accesskit_update.expect("AccessKit");
        let mut tree = w.tree.borrow_mut();
        match tree.as_mut() {
            Some(t) => t.update(update),
            None => *tree = Some(egui_kittest::kittest::State::new(update)),
        }
    });
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            ctx.set_embed_viewports(false);
        })
        .with_size(egui::vec2(1400.0, 1000.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run_steps(3);
    (h, windows)
}

fn window(all: &Windows, title: &str) -> std::rc::Rc<Popped> {
    let all = all.borrow();
    let found = all.iter().find(|(t, _)| t.starts_with(title));
    found
        .unwrap_or_else(|| panic!("no window {title}"))
        .1
        .clone()
}

const NAME_BOX: &str = "JSON file name";
const TYPED: &str = "My Pack";

fn json_name(m: &AppModel) -> Option<String> {
    m.sets_doc.as_ref().unwrap().json_name()
}

/// What sdc-project.toml holds.
fn on_disk(m: &AppModel) -> String {
    std::fs::read_to_string(m.root.as_ref().unwrap().join("sdc-project.toml")).unwrap_or_default()
}

/// Types the JSON name into its box in the popped-out editor's window and leaves the caret there.
fn type_name(h: &mut H, w: &Popped) {
    w.click(Role::TextInput, NAME_BOX);
    h.run_steps(5);
    w.send(egui::Event::Text(TYPED.into()));
    h.run_steps(3);
    assert!(
        w.node(Role::TextInput, NAME_BOX, |n| n.is_focused()),
        "premise: the caret is in the popped-out window"
    );
    assert!(
        !h.ctx.egui_wants_keyboard_input(),
        "premise: and not in the main window"
    );
    assert_eq!(json_name(h.state()), None, "premise: still being typed");
}

/// A saved project with the JSON editor popped out and a name being typed in it: the only change.
fn typing_popped(d: &std::path::Path) -> (H, std::rc::Rc<Popped>) {
    let mut m = pbr_opened(d);
    m.json_editor_popped = true;
    m.open_json_editor();
    m.save().unwrap();
    let (mut h, all) = two_windows(m);
    assert!(!h.state().save_pending(), "premise: nothing to save");
    assert_eq!(windows(&h), 0, "premise: a window of its own");
    let w = window(&all, WINDOW_TITLE);
    type_name(&mut h, &w);
    (h, w)
}

fn command(h: &H, key: egui::Key) {
    h.key_press_modifiers(egui::Modifiers::COMMAND, key);
}

#[track_caller]
fn assert_saved(h: &H, how: &str) {
    assert_eq!(json_name(h.state()).as_deref(), Some(TYPED), "{how}");
    assert!(on_disk(h.state()).contains(TYPED), "{how}: in the file");
    assert!(!h.state().save_pending(), "{how}: nothing is left");
}

/// Note FC8 across windows: every way to save from the main window writes what is being typed in a popped-out one, as
/// one Undo step. Catches a Save that looks at the main window's focus only.
#[test]
fn the_main_window_saves_what_is_typed_in_a_popped_out_view() {
    type Way = (&'static str, fn(&mut H));
    let ways: [Way; 4] = [
        ("Save", |h| h.get_by_label("Save").click()),
        ("Save by AccessKit", |h| {
            h.get_by_label("Save").click_accesskit()
        }),
        ("Ctrl+S", |h| command(h, egui::Key::S)),
        ("the palette's Save", |h| {
            command(h, egui::Key::K);
            h.run_steps(4);
            h.event(egui::Event::Text("save".into()));
            h.run_steps(3);
            h.key_press(egui::Key::Enter);
        }),
    ];
    for (how, save) in ways {
        for dirty in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let (mut h, _w) = typing_popped(d.path());
            if dirty {
                // Another edit that waits for Save.
                h.state_mut().edit_docs("hair", None, false, |_, s| {
                    s.set_value("landscape/rock01", "hair", Some(serde_json::json!(true)))
                });
                h.run_steps(2);
            }
            let steps = h.state().history.undo.len();
            save(&mut h);
            h.run_steps(6);
            assert_saved(&h, &format!("{how}, dirty {dirty}"));
            assert_eq!(h.state().history.undo.len(), steps + 1, "{how}: one step");
        }
    }
}

/// With the popped-out view docked or closed, nothing is being typed: Save is off again. Catches a kept record.
#[test]
fn save_is_off_again_once_nothing_is_typed() {
    for name in ["Dock", "Close"] {
        let d = tempfile::tempdir().unwrap();
        let (mut h, w) = typing_popped(d.path());
        let off = |h: &H| h.get_by_label("Save").accesskit_node().is_disabled();
        assert!(!off(&h), "Save is on while text is typed");
        // Esc takes the typed text back.
        w.key(egui::Modifiers::NONE, egui::Key::Escape);
        h.run_steps(4);
        assert!(off(&h), "{name}: after Esc");
        type_name(&mut h, &w);
        w.key(egui::Modifiers::NONE, egui::Key::Escape);
        w.click(Role::Button, &format!("{name} {WINDOW_TITLE}"));
        h.run_steps(8);
        assert!(!h.state().json_editor_open || !h.state().json_editor_popped);
        assert!(off(&h), "{name}");
        assert_eq!(json_name(h.state()), None, "{name}: Esc kept nothing");
    }
}

/// A press in another window ends the typing, as a press beside a box does in its own window. Catches text that a
/// rename, a delete or another selection in the main window leaves behind.
#[test]
fn a_press_in_another_window_commits_the_typed_text() {
    let d = tempfile::tempdir().unwrap();
    let (mut h, _w) = typing_popped(d.path());
    h.query_all_by_label("landscape/rock01")
        .find(|n| in_sets_column(&h, n.rect()))
        .expect("the rock set's card")
        .click();
    h.run_steps(4);
    assert_eq!(json_name(h.state()).as_deref(), Some(TYPED), "main window");
    // From one popped-out window to another.
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.json_editor_popped = true;
    m.open_json_editor();
    m.settings_tab_popped = true;
    m.open_settings_tab();
    let (mut h, all) = two_windows(m);
    type_name(&mut h, &window(&all, WINDOW_TITLE));
    window(&all, "Settings").click(Role::CheckBox, "Validate exported DDS");
    h.run_steps(5);
    assert_eq!(json_name(h.state()).as_deref(), Some(TYPED), "two popped");
}

/// The other way round: Ctrl+S in a popped-out window writes what is being typed in the main one. Catches a save that
/// runs before the main window has drawn its box again.
#[test]
fn a_popped_out_window_saves_what_is_typed_in_the_main_window() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.open_json_editor();
    m.settings_tab_popped = true;
    m.open_settings_tab();
    m.save().unwrap();
    let (mut h, all) = two_windows(m);
    h.get_by_role_and_label(Role::TextInput, NAME_BOX).click();
    h.run_steps(3);
    h.event(egui::Event::Text(TYPED.into()));
    h.run_steps(3);
    assert!(h.ctx.egui_wants_keyboard_input(), "premise");
    assert_eq!(json_name(h.state()), None, "premise");
    window(&all, "Settings").key(egui::Modifiers::COMMAND, egui::Key::S);
    h.run_steps(6);
    assert_saved(&h, "Ctrl+S");
}

/// The title bar's X closes the window and keeps what was typed, as its Close does; Esc before it takes the text back.
#[test]
fn the_x_of_a_popped_out_window_keeps_what_was_typed() {
    for esc in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (mut h, w) = typing_popped(d.path());
        if esc {
            w.key(egui::Modifiers::NONE, egui::Key::Escape);
            h.run_steps(3);
        }
        w.close.set(true);
        h.run_steps(4);
        assert!(!h.state().json_editor_open, "closed");
        let want = (!esc).then(|| TYPED.to_string());
        assert_eq!(json_name(h.state()), want, "after Esc: {esc}");
        // Opened again, the box shows the project's name.
        h.state_mut().open_json_editor();
        h.run_steps(3);
        let shown = w.node(Role::TextInput, NAME_BOX, |n| n.accesskit_node().value());
        assert_eq!(shown.unwrap_or_default(), want.unwrap_or_default());
    }
}

/// The Global shortcuts work in a popped-out window as in the main one; the grid's stay the main window's. Catches keys
/// read in the main window only, and arrows or Ctrl+A that move a selection behind the window.
#[test]
fn global_shortcuts_work_in_a_popped_out_window() {
    use egui::{Key, Modifiers};
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.json_editor_popped = true;
    m.open_json_editor();
    m.save().unwrap();
    let (mut h, all) = two_windows(m);
    let w = window(&all, WINDOW_TITLE);
    h.state_mut().set_json_name(TYPED);
    h.run_steps(2);
    let selected = (h.state().selection.clone(), h.state().multi.keys.clone());
    for (mods, key) in [
        (Modifiers::COMMAND, Key::A),
        (Modifiers::NONE, Key::ArrowRight),
        (Modifiers::NONE, Key::Enter),
    ] {
        w.key(mods, key);
        h.run_steps(4);
        let now = (h.state().selection.clone(), h.state().multi.keys.clone());
        assert_eq!(now, selected, "{key:?} is the grid's");
    }
    w.key(Modifiers::COMMAND, Key::Z);
    h.run_steps(4);
    assert_eq!(json_name(h.state()), None, "Ctrl+Z");
    w.key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    h.run_steps(4);
    assert_eq!(json_name(h.state()).as_deref(), Some(TYPED), "Ctrl+Shift+Z");
    assert!(h.state().save_pending(), "premise");
    // A dialog in the main window owns the keys of every window.
    h.state_mut().dialog = Some(sdc_gui::model::Dialog::About);
    h.run_steps(2);
    w.key(Modifiers::COMMAND, Key::S);
    h.run_steps(4);
    assert!(h.state().save_pending(), "Ctrl+S under a dialog");
    h.state_mut().dialog = None;
    h.run_steps(2);
    w.key(Modifiers::COMMAND, Key::S);
    h.run_steps(4);
    assert_saved(&h, "Ctrl+S");
}

/// In a text box of a popped-out window Ctrl+Z stays the box's own, and Ctrl+S ends the edit and saves (Note FC8).
#[test]
fn a_box_of_a_popped_out_window_keeps_its_keys() {
    use egui::{Key, Modifiers};
    let d = tempfile::tempdir().unwrap();
    let (mut h, w) = typing_popped(d.path());
    let steps = h.state().history.undo.len();
    w.key(Modifiers::COMMAND, Key::Z);
    h.run_steps(4);
    assert_eq!(h.state().history.undo.len(), steps, "no step is undone");
    assert!(w.node(Role::TextInput, NAME_BOX, |n| n.is_focused()));
    w.key(Modifiers::COMMAND, Key::A);
    w.send(egui::Event::Text(TYPED.into()));
    h.run_steps(4);
    w.key(Modifiers::COMMAND, Key::S);
    h.run_steps(6);
    assert_saved(&h, "Ctrl+S in the box");
}

/// Ctrl+K and F1 in a popped-out window open in the main window, which comes to the front to take the typing.
#[test]
fn the_palette_and_the_sheet_bring_the_main_window_forward() {
    use egui::{Key, Modifiers, ViewportCommand, ViewportId};
    let d = tempfile::tempdir().unwrap();
    let (mut h, w) = typing_popped(d.path());
    for (mods, key) in [(Modifiers::COMMAND, Key::K), (Modifiers::NONE, Key::F1)] {
        w.key(mods, key);
        let mut focused = false;
        for _ in 0..4 {
            h.run_steps(1);
            let root = &h.output().viewport_output[&ViewportId::ROOT];
            focused |= root.commands.contains(&ViewportCommand::Focus);
        }
        assert!(focused, "{key:?}");
        let nav = &h.state().nav;
        assert!(if key == Key::K {
            nav.palette.is_some()
        } else {
            nav.sheet
        });
        assert_eq!(json_name(h.state()).as_deref(), Some(TYPED), "committed");
        h.key_press(Key::Escape);
        h.run_steps(3);
    }
}

/// Note NX2 in a popped-out window: with a selected label, Ctrl+C in a box copies the box's text.
#[test]
fn copying_in_a_popped_out_window_copies_the_boxes_text() {
    let d = tempfile::tempdir().unwrap();
    let (mut h, w) = typing_popped(d.path());
    let at = w.node(Role::Label, NAME_LABEL, |n| n.rect().center());
    w.send(egui::Event::PointerMoved(at));
    for pressed in [true, false, true, false] {
        w.send(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    w.send(egui::Event::PointerGone);
    h.run_steps(8);
    w.send(egui::Event::Copy);
    h.run_steps(2);
    assert_eq!(w.copied.take().len(), 1, "premise: a label is selected");
    w.node(Role::TextInput, NAME_BOX, |n| n.focus());
    h.run_steps(3);
    w.key(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(3);
    w.send(egui::Event::Copy);
    h.run_steps(2);
    assert_eq!(w.copied.take(), [TYPED]);
}

/// Ctrl+M in a popped-out window opens Messages in the main window and brings that forward; the press that closes
/// Messages leaves the windows as they are.
#[test]
fn messages_opened_from_a_popped_out_window_brings_the_main_window_forward() {
    use egui::{Key, Modifiers, ViewportCommand, ViewportId};
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.settings_tab_popped = true;
    m.open_settings_tab();
    let (mut h, all) = two_windows(m);
    let w = window(&all, "Settings");
    for opens in [true, false] {
        w.key(Modifiers::COMMAND, Key::M);
        let mut focused = false;
        for _ in 0..4 {
            h.run_steps(1);
            let root = &h.output().viewport_output[&ViewportId::ROOT];
            focused |= root.commands.contains(&ViewportCommand::Focus);
        }
        assert_eq!(h.state().messages.is_open(), opens, "premise");
        assert_eq!(focused, opens);
    }
}

/// Save's hover says "Nothing to save." only while Save is off. Catches a hover that knows nothing of the text being
/// typed.
#[test]
fn save_does_not_say_nothing_to_save_while_text_is_typed() {
    let d = tempfile::tempdir().unwrap();
    let (mut h, w) = typing_popped(d.path());
    h.get_by_label("Save").hover();
    h.run_steps(60);
    assert!(h.query_by_label("Nothing to save.").is_none(), "typing");
    w.key(egui::Modifiers::NONE, egui::Key::Escape);
    h.run_steps(60);
    h.get_by_label("Nothing to save.");
}

const TYPED_MATCH: &str = "landscape\\typed_rock";

/// A project ready to export and the rock set's Match path being typed, in the popped-out JSON editor or a docked one.
fn typing_a_match_path(d: &std::path::Path, review: bool, popped: bool) -> H {
    let mut m = pbr_opened_chosen_decided(d);
    // Its size is a warning, which no mark takes away, and the header's Export then opens Review.
    std::fs::remove_file(m.root.as_ref().unwrap().join("landscape/odd.png")).unwrap();
    m.replan();
    idle(&mut m);
    m.set_json_name("old");
    m.set_export_without_review(!review);
    let rows: Vec<_> = sdc_gui::model::bottom::problems(&m)
        .iter()
        .filter_map(|p| p.mark.clone())
        .collect();
    m.mark_intended_many(&rows);
    m.save().unwrap();
    m.json_editor_popped = popped;
    m.open_json_editor();
    if review {
        m.open_review();
    }
    idle(&mut m);
    let (mut h, all) = two_windows(m);
    let text = egui::Event::Text(TYPED_MATCH.into());
    if popped {
        let w = window(&all, WINDOW_TITLE);
        w.click(Role::TextInput, "Match path");
        h.run_steps(5);
        w.key(egui::Modifiers::COMMAND, egui::Key::A);
        w.send(text);
        h.run_steps(4);
        assert!(w.node(Role::TextInput, "Match path", |n| n.is_focused()));
    } else {
        h.get_by_label("Match path").click();
        h.run_steps(5);
        command(&h, egui::Key::A);
        h.event(text);
        h.run_steps(4);
        assert!(h.get_by_label("Match path").is_focused());
    }
    assert!(!h.state().unsaved(), "premise: still being typed");
    h
}

/// The exported PGPatcher JSON, when there is one.
fn exported_json(d: &std::path::Path) -> Option<String> {
    std::fs::read_to_string(d.join("export/PBRNIFPatcher/old.json")).ok()
}

/// Note FC8 across windows: the header's Export writes the Match path being typed in a popped-out editor. Catches an
/// export that starts before that box has committed, or before the plan the path starts.
#[test]
fn the_headers_export_writes_a_match_path_typed_in_a_popped_out_view() {
    let d = tempfile::tempdir().unwrap();
    let mut h = typing_a_match_path(d.path(), false, true);
    let label = header_export_label(&h);
    assert!(label.ends_with(" now"), "premise: no Review: {label}");
    h.get_by_label(&label).click();
    h.run_steps(6);
    idle(h.state_mut());
    h.run_steps(3);
    idle(h.state_mut());
    let json = exported_json(d.path()).expect("the export ran");
    assert!(json.contains("typed_rock"), "{json}");
}

/// Notes FC8, NW8: a press on Review's Export commits the Match path typed in a popped-out editor, as in a docked one.
/// The path starts a plan, during which the button is off, so that press writes nothing; the next one writes the path.
#[test]
fn reviews_export_writes_a_match_path_typed_in_a_popped_out_view() {
    let press = |h: &mut H| {
        let text = h.state().review_button_text();
        h.get_by_label(&text).click();
        h.run_steps(6);
        idle(h.state_mut());
        h.run_steps(3);
        idle(h.state_mut());
    };
    for popped in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut h = typing_a_match_path(d.path(), true, popped);
        press(&mut h);
        assert!(h.state().unsaved(), "popped {popped}: the press commits");
        let first = exported_json(d.path());
        assert_eq!(first, None, "popped {popped}: rows never shown");
        press(&mut h);
        let json = exported_json(d.path()).expect("the second press exports");
        assert!(json.contains("typed_rock"), "popped {popped}: {json}");
    }
}

#[derive(Debug)]
struct DroppedFolder(std::path::PathBuf);

impl egui::DroppedFile for DroppedFolder {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        Err("a folder".into())
    }
}

/// F26: a folder dropped while the JSON name is being typed, docked or in its own window, waits for the box to commit.
/// The name stays with the project it was typed in, which then asks about its unsaved changes.
#[test]
fn a_dropped_folder_waits_for_the_name_being_typed() {
    for popped in [false, true] {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let other = pbr_opened(b.path()).root.unwrap();
        let mut h = if popped {
            typing_popped(a.path()).0
        } else {
            let mut m = pbr_opened(a.path());
            m.open_json_editor();
            m.save().unwrap();
            let mut h = harness(m);
            h.get_by_role_and_label(Role::TextInput, NAME_BOX).click();
            h.run_steps(3);
            h.get_by_role_and_label(Role::TextInput, NAME_BOX)
                .type_text(TYPED);
            h.run_steps(3);
            h
        };
        assert_eq!(json_name(h.state()), None, "premise: still being typed");
        let root = h.state().root.clone();
        h.input_mut()
            .dropped_files
            .push(std::sync::Arc::new(DroppedFolder(other)));
        h.run_steps(8);
        assert_eq!(h.state().root, root, "popped {popped}: A asks first");
        assert!(
            matches!(
                h.state().dialog,
                Some(sdc_gui::model::Dialog::OpenUnsaved(_))
            ),
            "popped {popped}"
        );
        assert_eq!(
            json_name(h.state()).as_deref(),
            Some(TYPED),
            "popped {popped}"
        );
    }
}

/// F26: the Meshes view opens a dropped folder at once. A name typed in project A still never reaches project B.
#[test]
fn a_typed_name_is_never_written_into_another_project() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let other = pbr_opened(b.path()).root.unwrap();
    let (mut h, _w) = typing_popped(a.path());
    h.state_mut().dropped(std::slice::from_ref(&other));
    h.run_steps(4);
    assert_eq!(h.state().root.as_ref(), Some(&other), "premise: B is open");
    // Away from the box, so it loses its focus.
    command(&h, egui::Key::S);
    h.run_steps(8);
    assert_eq!(json_name(h.state()), None);
    assert!(!on_disk(h.state()).contains(TYPED));
}

/// F26: looking at the JSON name is no edit, so a stored name keeps its leading space.
#[test]
fn leaving_the_json_name_untouched_changes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.edit_docs("seed", None, false, |_, s| {
        s.set_json_name(Some(" My Pack"))
    });
    idle(&mut m);
    m.open_json_editor();
    m.save().unwrap();
    assert_eq!(json_name(&m).as_deref(), Some(" My Pack"), "premise");
    let steps = m.history.undo.len();
    let mut h = harness(m);
    h.get_by_role_and_label(Role::TextInput, NAME_BOX).click();
    h.run_steps(3);
    command(&h, egui::Key::S);
    h.run_steps(4);
    assert_eq!(json_name(h.state()).as_deref(), Some(" My Pack"));
    assert_eq!(h.state().history.undo.len(), steps);
}

/// F26: an export told to stop so that `other` can open ends after its current file.
fn stop_for(m: &mut AppModel, other: &std::path::Path) {
    use sdc_gui::model::AfterExport;
    m.export.running = Some(engine::api::CancelToken::default());
    assert!(!m.request_open(other.into()));
    m.resolve_export_running(AfterExport::Open(other.into()), true);
}

/// The export's last file is done: the folder that waited may open.
fn export_ends(h: &mut H) {
    h.state_mut()
        .sender()
        .send(sdc_gui::worker::WorkerMsg::ExportDone(Ok(
            engine::api::BatchSummary::default(),
        )))
        .unwrap();
    h.state_mut().poll();
    h.run_steps(8);
}

/// F26: a name typed while an export is stopping is committed to its own project before the waiting folder opens, which
/// then asks about it, and Cancel keeps it.
#[test]
fn a_folder_that_waited_for_an_export_waits_for_the_name_typed_meanwhile() {
    use sdc_gui::model::Dialog;
    for popped in [false, true] {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let other = pbr_opened(b.path()).root.unwrap();
        let mut m = pbr_opened(a.path());
        m.json_editor_popped = popped;
        m.open_json_editor();
        m.save().unwrap();
        let mut h = if popped {
            let (mut h, all) = two_windows(m);
            stop_for(h.state_mut(), &other);
            h.run_steps(3);
            type_name(&mut h, &window(&all, WINDOW_TITLE));
            h
        } else {
            let mut h = harness(m);
            stop_for(h.state_mut(), &other);
            h.run_steps(3);
            h.get_by_role_and_label(Role::TextInput, NAME_BOX).click();
            h.run_steps(3);
            h.get_by_role_and_label(Role::TextInput, NAME_BOX)
                .type_text(TYPED);
            h.run_steps(3);
            h
        };
        assert_eq!(json_name(h.state()), None, "premise: still being typed");
        let root = h.state().root.clone();
        export_ends(&mut h);
        assert_eq!(h.state().root, root, "popped {popped}: A asks first");
        assert!(
            matches!(h.state().dialog, Some(Dialog::OpenUnsaved(_))),
            "popped {popped}"
        );
        assert_eq!(
            json_name(h.state()).as_deref(),
            Some(TYPED),
            "popped {popped}"
        );
        h.key_press(egui::Key::Escape);
        h.run_steps(8);
        assert_eq!(h.state().dialog, None, "popped {popped}");
        assert_eq!(h.state().root, root, "popped {popped}: Cancel stays in A");
        assert_eq!(
            json_name(h.state()).as_deref(),
            Some(TYPED),
            "popped {popped}"
        );
    }
}

/// The wait for a field never keeps the folder shut: with nothing focused it opens, and a popped-out window closed
/// while its field had the caret hands over its text first.
#[test]
fn a_folder_that_waited_still_opens_without_focus_or_after_its_window_closed() {
    use sdc_gui::model::Dialog;
    for popped in [false, true] {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let other = pbr_opened(b.path()).root.unwrap();
        let mut m = pbr_opened(a.path());
        m.json_editor_popped = popped;
        m.open_json_editor();
        m.save().unwrap();
        let mut h = harness(m);
        stop_for(h.state_mut(), &other);
        h.run_steps(3);
        export_ends(&mut h);
        assert_eq!(h.state().root.as_ref(), Some(&other), "popped {popped}");
    }
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let other = pbr_opened(b.path()).root.unwrap();
    let mut m = pbr_opened(a.path());
    m.json_editor_popped = true;
    m.open_json_editor();
    m.save().unwrap();
    let (mut h, all) = two_windows(m);
    stop_for(h.state_mut(), &other);
    h.run_steps(3);
    let w = window(&all, WINDOW_TITLE);
    type_name(&mut h, &w);
    w.close.set(true);
    h.run_steps(5);
    export_ends(&mut h);
    assert!(matches!(h.state().dialog, Some(Dialog::OpenUnsaved(_))));
    assert_eq!(json_name(h.state()).as_deref(), Some(TYPED));
}

#[test]
fn an_open_answer_commits_the_focused_field_in_either_window() {
    use sdc_gui::model::{picker::PickerPurpose, Dialog};
    for recent in [true, false] {
        for popped in [true, false] {
            let d = tempfile::tempdir().unwrap();
            let other = mod_folder(&d.path().join("other"));
            let mut h = if popped {
                typing_popped(&d.path().join("first")).0
            } else {
                let mut m = pbr_opened(&d.path().join("first"));
                m.open_json_editor();
                m.save().unwrap();
                let mut h = harness(m);
                h.get_by_role_and_label(Role::TextInput, NAME_BOX).click();
                h.run_steps(3);
                h.event(egui::Event::Text(TYPED.into()));
                h.run_steps(3);
                assert!(h.ctx.egui_wants_keyboard_input());
                assert_eq!(json_name(h.state()), None);
                h
            };
            let file = h.state().sets_doc.as_ref().unwrap().path().to_owned();
            if recent {
                let ctx = h.ctx.clone();
                h.state_mut().open_recent(&ctx, other.clone());
                h.state().recent.wait_for_answers(1);
            } else {
                crate::picker::ask(
                    &h.state().picker,
                    PickerPurpose::OpenFolder,
                    None,
                    Some(other.clone()),
                );
                h.state_mut().poll();
            }
            h.run_steps(6);
            assert!(
                matches!(&h.state().dialog, Some(Dialog::OpenUnsaved(p)) if *p == other),
                "recent {recent}, popped {popped}: {:?}",
                h.state().dialog
            );
            assert_eq!(json_name(h.state()).as_deref(), Some(TYPED));
            h.state_mut().resolve_open_unsaved(other, true);
            assert!(std::fs::read_to_string(file).unwrap().contains(TYPED));
        }
    }
}

fn pick_project(m: &mut AppModel, other: &std::path::Path) {
    crate::picker::ask(
        &m.picker,
        sdc_gui::model::picker::PickerPurpose::OpenFolder,
        None,
        Some(other.into()),
    );
    m.poll();
}

fn assert_open_cancelled(h: &H, root: &Option<std::path::PathBuf>, other: &std::path::Path) {
    assert_eq!(&h.state().root, root);
    assert!(
        h.state()
            .messages
            .entries()
            .any(|e| e.text.contains(&other.display().to_string())),
        "missing folder in Messages"
    );
}

#[test]
fn a_wanted_folder_rechecks_the_dialog_after_typing() {
    use sdc_gui::model::Dialog;
    let d = tempfile::tempdir().unwrap();
    let other = mod_folder(&d.path().join("other"));
    let (mut h, _w) = typing_popped(&d.path().join("first"));
    let root = h.state().root.clone();
    pick_project(h.state_mut(), &other);
    h.step();
    assert_eq!(json_name(h.state()).as_deref(), Some(TYPED));
    h.state_mut().dialog = Some(Dialog::About);
    h.run_steps(3);
    assert_eq!(h.state().dialog, Some(Dialog::About));
    h.state_mut().dialog = None;
    h.run_steps(3);
    assert_open_cancelled(&h, &root, &other);
}

#[test]
fn a_wanted_folder_respects_a_popped_presets_question() {
    let d = tempfile::tempdir().unwrap();
    let other = mod_folder(&d.path().join("other"));
    let mut m = opened(&d.path().join("first"));
    let root = m.root.clone();
    m.open_presets();
    m.presets_popped = true;
    let target = m.target;
    m.presets_model().new_preset(target);
    m.presets_model().set_id("unsaved");
    let (mut h, all) = two_windows(m);
    let w = window(&all, "Presets");
    w.click(Role::Button, "New");
    h.run_steps(6);
    w.node(Role::Button, "Discard", |_| ());
    pick_project(h.state_mut(), &other);
    h.run_steps(3);
    assert_open_cancelled(&h, &root, &other);
    w.node(Role::Button, "Discard", |_| ());
}

#[test]
fn a_wanted_folder_never_displaces_an_open_dialog() {
    use sdc_gui::model::Dialog;
    for source in ["Recent", "export", "drop"] {
        let d = tempfile::tempdir().unwrap();
        let other = mod_folder(&d.path().join("other"));
        let mut h = harness(opened(&d.path().join("first")));
        let root = h.state().root.clone();
        if source == "export" {
            stop_for(h.state_mut(), &other);
        }
        h.state_mut().dialog = Some(Dialog::About);
        match source {
            "Recent" => {
                let ctx = h.ctx.clone();
                h.state_mut().open_recent(&ctx, other.clone());
                h.state().recent.wait_for_answers(1);
            }
            "export" => export_ends(&mut h),
            _ => h
                .input_mut()
                .dropped_files
                .push(std::sync::Arc::new(DroppedFolder(other.clone()))),
        }
        h.run_steps(3);
        assert_eq!(h.state().dialog, Some(Dialog::About), "{source}");
        h.state_mut().dialog = None;
        h.run_steps(3);
        assert_open_cancelled(&h, &root, &other);
    }
}
