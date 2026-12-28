//! Task 4 (items 5 and 19): one action list for the keys, the F1 shortcut sheet and the Ctrl+K command palette.
use crate::support;
use eframe::egui::{self, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::nav::{rank, Pick, PALETTE_CAP};
use sdc_gui::model::view::Channel;
use sdc_gui::model::{AppModel, Selection};
use sdc_gui::settings::GuiSettings;
use sdc_gui::ui::actions::{self, actions, Area};
use std::time::Duration;
use support::*;

/// A UI that only reads the keys, as the app does first thing in a frame; the last action that ran is kept.
fn keys_only(m: AppModel) -> Harness<'static, (AppModel, Option<&'static str>)> {
    Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(400.0, 300.0))
        .build_ui_state(
            |ui, (m, fired): &mut (AppModel, Option<&'static str>)| {
                if let Some(id) = actions::keys(ui.ctx(), m, false, false) {
                    *fired = Some(id);
                }
            },
            (m, None),
        )
}

fn press(h: &mut Harness<'static, (AppModel, Option<&'static str>)>, mods: Modifiers, key: Key) {
    h.state_mut().1 = None;
    h.key_press_modifiers(mods, key);
    h.run();
}

#[test]
fn the_action_table_has_unique_ids_and_shortcuts() {
    let all = actions();
    for (i, a) in all.iter().enumerate() {
        assert!(
            all[i + 1..].iter().all(|b| b.id != a.id),
            "id {} twice",
            a.id
        );
        for b in &all[i + 1..] {
            for s in a.keys {
                if b.keys.contains(s) {
                    assert!(
                        a.area.exclusive_with(b.area),
                        "{} and {} share {} in areas that are live together",
                        a.id,
                        b.id,
                        s.text()
                    );
                }
            }
        }
    }
    // The shortcuts that existed before the table are in it.
    for (id, text) in [
        ("save", "Ctrl+S"),
        ("undo", "Ctrl+Z"),
        ("redo", "Ctrl+Y or Ctrl+Shift+Z"),
        ("select-all", "Ctrl+A"),
        ("clear", ""),
        ("rename", "F2"),
        ("close-preview", "Esc"),
        ("problems-accept", "Enter or Space"),
        ("dialog-enter", "Enter"),
        ("dialog-esc", "Esc"),
        ("palette", "Ctrl+K"),
        ("sheet", "F1 or ?"),
    ] {
        assert_eq!(actions::keys_text(id), text, "{id}");
    }
}

#[test]
fn every_shortcut_runs_its_action() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = AppModel::placeholder(GuiSettings::default());
    m.open_folder(dir.path().to_owned());
    let mut h = keys_only(m);
    let mut checked = 0;
    for a in actions() {
        if a.run.is_none() {
            // A dialog's keys, the 3D panel's, the JSON editor's and a Problems row's are handled where they belong (the 3D viewports are not in AppModel).
            assert!(
                matches!(
                    a.area,
                    Area::Dialogs | Area::View3d | Area::JsonEditor | Area::Problems
                ),
                "{} is only listed",
                a.id
            );
            continue;
        }
        for s in a.keys {
            {
                let m = &mut h.state_mut().0;
                m.dialog = None;
                m.nav.palette = None;
                m.nav.sheet = false;
                let picture = a.area == Area::Preview || a.id == "close-preview";
                m.expanded = picture.then(|| "x".to_string());
            }
            // A key of a disabled action does nothing (the palette hides it as well).
            let want = (a.enabled)(&h.state().0).then_some(a.id);
            press(&mut h, s.mods, s.key);
            assert_eq!(h.state().1, want, "{}", s.text());
            checked += 1;
        }
    }
    assert!(checked >= 30, "{checked}");
}

#[test]
fn no_shortcut_fires_from_a_text_field_except_ctrl_k_and_ctrl_s() {
    const LEAF: &str = "landscape/leaf.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.expand(LEAF);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(400.0, 300.0))
        .build_ui_state(
            |ui, (m, fired, text): &mut (AppModel, Option<&'static str>, String)| {
                if let Some(id) = actions::keys(ui.ctx(), m, false, false) {
                    *fired = Some(id);
                }
                let r = ui.text_edit_singleline(text).accessible_name("Test field");
                if !r.has_focus() {
                    r.request_focus();
                }
            },
            (m, None, "hello".to_string()),
        );
    h.run();
    h.run();
    let (mut tried, mut palette) = (0, 0);
    for a in actions() {
        for s in a.keys {
            h.state_mut().1 = None;
            h.state_mut().0.nav.palette = None;
            h.run();
            if a.id == actions::PALETTE {
                // The cursor at the start: Ctrl+K reaching the field would delete the whole text.
                h.key_press(Key::Home);
                h.run();
            }
            h.key_press_modifiers(s.mods, s.key);
            h.run();
            // Note FC8: Ctrl+S commits the field and saves (`ctrl_s_in_a_field_saves`).
            let want = match a.id {
                actions::PALETTE => Some(actions::PALETTE),
                "save" => Some("save"),
                _ => None,
            };
            assert_eq!(h.state().1, want, "{} from a text field", s.text());
            tried += 1;
            palette += usize::from(h.state().1 == Some(actions::PALETTE));
        }
    }
    assert!(
        tried >= 20,
        "letter, Ctrl and Shift shortcuts were tried: {tried}"
    );
    assert_eq!(palette, 1, "only Ctrl+K fired");
    assert_eq!(h.state().2, "hello", "Ctrl+K never reached the field");
    assert_eq!(
        h.state().0.selection,
        Selection::Item(LEAF.into()),
        "Esc left the field and did not clear the selection"
    );
    assert_eq!(
        h.state().0.expanded.as_deref(),
        Some(LEAF),
        "nor turn the preview off"
    );
}

/// Ten textures; the search shows the even ones: t00, t02, t04, t06, t08.
fn ten(dir: &std::path::Path) -> AppModel {
    let mut m = opened(dir);
    let base = m.items[0].clone();
    m.items = (0..10)
        .map(|n| {
            let tag = if n % 2 == 0 { "keep" } else { "drop" };
            let mut i = base.clone();
            i.key = format!("t/t{n:02}_{tag}");
            i.name = format!("t{n:02}_{tag}.png");
            i
        })
        .collect();
    m.invalidate_views();
    m.search = "keep".into();
    m
}

fn k(n: u32) -> String {
    format!("t/t{n:02}_keep")
}

#[test]
fn grid_arrows_move_in_the_displayed_order_and_shift_extends() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ten(d.path());
    m.nav.cols = 2;
    let mut h = keys_only(m);
    let sel = |h: &Harness<'static, (AppModel, Option<&'static str>)>| h.state().0.selected_items();
    press(&mut h, Modifiers::NONE, Key::ArrowRight);
    assert_eq!(sel(&h), vec![k(0)], "nothing selected: the first texture");
    press(&mut h, Modifiers::NONE, Key::ArrowRight);
    assert_eq!(sel(&h), vec![k(2)], "t01 is hidden by the search");
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(sel(&h), vec![k(6)], "down a row of two");
    assert_eq!(h.state().0.nav.reveal_item, Some(k(6)), "scrolled to");
    press(&mut h, Modifiers::NONE, Key::ArrowUp);
    assert_eq!(sel(&h), vec![k(2)]);
    press(&mut h, Modifiers::NONE, Key::ArrowLeft);
    press(&mut h, Modifiers::NONE, Key::ArrowLeft);
    assert_eq!(sel(&h), vec![k(0)], "off the grid: no move");
    press(&mut h, Modifiers::SHIFT, Key::ArrowRight);
    assert_eq!(h.state().1, Some("extend-right"));
    assert_eq!(sel(&h), vec![k(0), k(2)]);
    press(&mut h, Modifiers::SHIFT, Key::ArrowDown);
    assert_eq!(sel(&h), vec![k(0), k(2), k(4), k(6)], "from the anchor");
    assert_eq!(
        h.state().0.selection,
        Selection::Item(k(0)),
        "the anchor stays active"
    );
    press(&mut h, Modifiers::NONE, Key::ArrowRight);
    assert_eq!(
        sel(&h),
        vec![k(8)],
        "a plain arrow moves on from the range's end"
    );
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(sel(&h), vec![k(8)], "no row below");
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(h.state().0.expanded, Some(k(8)), "Enter opens the preview");
    // Note RA10: the arrows go on moving through the tiles, and the picture follows.
    for (key, id, to) in [(Key::ArrowLeft, "left", 6), (Key::ArrowUp, "up", 2)] {
        press(&mut h, Modifiers::NONE, key);
        assert_eq!(h.state().1, Some(id));
        assert_eq!(sel(&h), vec![k(to)]);
        h.state_mut().0.follow_preview();
        assert_eq!(h.state().0.expanded, Some(k(to)));
    }
}

/// Note RH5: a look at one texture of several leaves them selected.
#[test]
fn the_preview_keeps_a_multi_selection() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ten(d.path());
    m.nav.cols = 2;
    let mut h = keys_only(m);
    press(&mut h, Modifiers::NONE, Key::ArrowRight);
    press(&mut h, Modifiers::SHIFT, Key::ArrowRight);
    let two = vec![k(0), k(2)];
    press(&mut h, Modifiers::NONE, Key::Enter);
    let m = &h.state().0;
    assert_eq!(m.expanded, Some(k(2)), "the texture the keyboard is on");
    assert_eq!(m.selected_items(), two);
    press(&mut h, Modifiers::NONE, Key::ArrowRight);
    let m = &h.state().0;
    assert_eq!(m.expanded, Some(k(4)), "the arrows move the preview");
    assert_eq!(m.selected_items(), two);
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(h.state().1, None, "Down doesn't end the look");
    press(&mut h, Modifiers::NONE, Key::Escape);
    let m = &h.state().0;
    assert_eq!(m.expanded, None);
    assert_eq!(m.selected_items(), two);
    assert!(m.in_bulk());
    // A Ctrl+click takes the keyboard along.
    let m = &mut h.state_mut().0;
    m.click_item(&k(0), false, false);
    m.click_item(&k(6), true, false);
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(h.state().0.expanded, Some(k(6)));
    // A Shift+click's far end has the keyboard, while the anchor stays active.
    let m = &mut h.state_mut().0;
    m.collapse();
    m.click_item(&k(0), false, false);
    // Not `k(4)`: the arrow above left the keyboard there.
    m.click_item(&k(8), false, true);
    assert_eq!(m.selection, Selection::Item(k(0)));
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(h.state().0.expanded, Some(k(8)));
    // A click on another tile selects it alone, as always.
    h.state_mut().0.click_item(&k(2), false, false);
    assert_eq!(h.state().0.selected_items(), vec![k(2)]);
}

#[test]
fn preview_keys_step_textures_channels_and_mips() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ten(d.path());
    m.expand(&k(2));
    m.expand_step(1);
    assert_eq!(
        m.expanded,
        Some(k(4)),
        "] skips the texture the search hides"
    );
    m.expand_step(-1);
    m.expand_step(-1);
    assert_eq!(m.expanded, Some(k(0)));
    m.expand_step(-1);
    assert_eq!(m.expanded, Some(k(0)), "[ on the first does nothing");
    let order = [
        Channel::Rgba,
        Channel::R,
        Channel::G,
        Channel::B,
        Channel::A,
        Channel::AlphaMask,
    ];
    for (n, c) in order.into_iter().enumerate() {
        m.pick_channel(n as u32);
        assert_eq!(m.view.channel, c, "key {}", n + 1);
    }

    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.expand("landscape/rock01_rmaos");
    assert!(m.wait_idle(Duration::from_secs(120)));
    let (dims, first, end) = m.preview_mips();
    assert_eq!((first, end, dims[0]), (0, 7, (64, 64)));
    m.view.zoom = 1.0;
    m.step_mip(1);
    assert_eq!(m.view.mip, 1, "PageDown: the next, smaller mip");
    assert_eq!(
        m.view.zoom, 2.0,
        "the same part of the picture stays in view"
    );
    m.step_mip(-1);
    m.step_mip(-1);
    assert_eq!(m.view.mip, 0, "PageUp stops at the first mip");
    for _ in 0..10 {
        m.step_mip(1);
    }
    assert_eq!(m.view.mip, 6, "PageDown stops at the last");
}

#[test]
fn the_palette_ranks_prefix_then_substring_then_subsequence() {
    assert_eq!(rank("ro", "Rock.png"), Some(0));
    assert_eq!(rank("ro", "bedrock.png"), Some(1));
    assert_eq!(rank("ro", "r_o_x.png"), Some(2));
    assert_eq!(rank("ro", "zzz.png"), None);
    assert_eq!(rank("", "anything"), Some(0));

    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let base = m.items[0].clone();
    m.items = ["zzz.png", "r_o_x.png", "bedrock.png", "rock.png"]
        .iter()
        .map(|n| {
            let mut i = base.clone();
            i.key = format!("t/{n}");
            i.name = n.to_string();
            i
        })
        .collect();
    m.invalidate_views();
    let acts = [
        ("a", "Rotate", String::new()),
        ("b", "Errors", String::new()),
    ];
    let hits = m.palette_hits("ro", &acts);
    assert_eq!(hits[0].pick, Pick::Action("a"), "an action prefix first");
    let textures: Vec<&str> = hits
        .iter()
        .filter(|h| matches!(h.pick, Pick::Texture(_)))
        .map(|h| h.label.as_str())
        .collect();
    assert_eq!(textures, ["rock.png", "bedrock.png", "r_o_x.png"]);
    assert!(
        hits.windows(2).all(|w| w[0].rank <= w[1].rank),
        "prefix, then substring, then subsequence: {hits:?}"
    );
    let errors = hits.iter().position(|h| h.label == "Errors").unwrap();
    let bedrock = hits.iter().position(|h| h.label == "bedrock.png").unwrap();
    assert!(
        errors < bedrock,
        "within a rank: actions, then textures, then sets"
    );
}

#[test]
fn the_palette_lists_at_most_200() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let base = m.items[0].clone();
    m.items = (0..10_000)
        .map(|n| {
            let mut i = base.clone();
            i.key = format!("t/tex_{n}");
            i.name = format!("tex_{n}.png");
            i
        })
        .collect();
    m.invalidate_views();
    let t = std::time::Instant::now();
    assert_eq!(m.palette_hits("tex", &[]).len(), PALETTE_CAP);
    assert_eq!(PALETTE_CAP, 200);
    assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    // The next frame with the same query and plan reuses the search (a rename in place is not seen)...
    let first = |m: &mut AppModel, q: &str| m.palette_hits(q, &[])[0].label.clone();
    assert_eq!(first(&mut m, "tex_0"), "tex_0.png");
    m.items[0].name = "tex_0 renamed".into();
    assert_eq!(first(&mut m, "tex_0"), "tex_0.png");
    // ...until the plan (here its revision) changes.
    m.invalidate_views();
    assert_eq!(first(&mut m, "tex_0"), "tex_0 renamed");
}

fn app_harness(m: AppModel) -> Harness<'static, AppModel> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1500.0, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h
}

#[test]
fn enter_in_the_palette_selects_the_texture() {
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness(opened(d.path()));
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    assert!(h.state().nav.palette.is_some(), "Ctrl+K opens the palette");
    h.state_mut().nav.palette.as_mut().unwrap().query = "leaf".into();
    h.run();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().nav.palette.is_none(), "Enter closes it");
    assert_eq!(
        h.state().selection,
        Selection::Item("landscape/leaf.png".into()),
        "and selects the texture"
    );
    assert_eq!(h.state().nav.reveal_item, None, "the grid scrolled to it");
    // Down then Enter picks the second result at once (the arrows do not take the focus out of the field).
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.state_mut().nav.palette.as_mut().unwrap().query = "rock01".into();
    h.run();
    h.run();
    let second = h
        .state_mut()
        .palette_hits("rock01", &[])
        .get(1)
        .map(|h| h.pick.clone())
        .expect("two textures match");
    h.key_press(Key::ArrowDown);
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert!(h.state().nav.palette.is_none(), "the first Enter picks");
    let Pick::Texture(k) = second else {
        panic!("{second:?}")
    };
    assert_eq!(h.state().selection, Selection::Item(k));
    // Esc closes the palette without picking.
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().nav.palette.is_none());
}

#[test]
fn f1_opens_the_sheet_and_it_lists_ctrl_z() {
    let d = tempfile::tempdir().unwrap();
    let mut h = app_harness(opened(d.path()));
    h.run();
    h.key_press(Key::F1);
    h.run();
    h.run();
    assert!(h.state().nav.sheet);
    h.get_by_label("Ctrl+Z");
    h.get_by_label("Textures grid");
    h.get_by_label("Dialogs");
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.state().nav.sheet, "Esc closes it");
    h.key_press(Key::Questionmark);
    h.run();
    assert!(h.state().nav.sheet, "? opens it too");
}

#[test]
fn the_user_guide_lists_every_shortcut() {
    let doc = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/wiki/GUI-Guide.md"),
    )
    .unwrap()
    .replace("\r\n", "\n");
    let table = actions::markdown_table();
    assert!(
        doc.contains(&table),
        "docs/wiki/GUI-Guide.md's shortcut table is out of date; it should read:\n{table}"
    );
}

#[test]
fn a_texture_moved_to_scrolls_into_view() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let base = m.items[0].clone();
    m.items = (0..300)
        .map(|n| {
            let mut i = base.clone();
            i.key = format!("t/tex_{n:03}");
            i.name = format!("tex_{n:03}.png");
            i
        })
        .collect();
    m.invalidate_views();
    let mut h = app_harness(m);
    h.run();
    let n = |h: &Harness<'static, AppModel>, l: &str| h.query_all_by_label(l).count();
    assert_eq!(n(&h, "tex_299.png"), 0, "off screen at first");
    h.state_mut()
        .palette_pick(&Pick::Texture("t/tex_299".into()));
    h.run();
    h.run();
    assert_eq!(
        n(&h, "tex_299.png"),
        2,
        "the grid scrolled to it (the tile and the settings panel)"
    );
    h.state_mut()
        .palette_pick(&Pick::Texture("t/tex_000".into()));
    h.run();
    h.run();
    assert_eq!(n(&h, "tex_000.png"), 2, "and back to the top");
    assert_eq!(n(&h, "tex_299.png"), 0);
}

fn save_enabled(m: &AppModel) -> bool {
    (actions::action("save").unwrap().enabled)(m)
}

/// Note NW11: Save is on for the user's unsaved edits or a pending migration, never for automatic recordings alone.
#[test]
fn save_ignores_automatic_recordings_and_follows_real_edits() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::auto_project(d.path());
    assert!(m.needs_write() && !m.save_pending(), "only automatic types");
    assert!(!save_enabled(&m), "nothing of the user's to save");
    support::set_type(&mut m, "other_unknown.png", "diffuse");
    assert!(m.save_pending());
    assert!(save_enabled(&m), "a real edit");
}

/// An edit the engine refuses is still the user's: Save stays on, and says why it writes nothing.
#[test]
fn save_stays_on_for_an_edit_the_engine_refuses() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::auto_project(d.path());
    m.edit_docs("Schema", None, true, |p, _| {
        p.restore("schema_version = 9\n")
    });
    assert!(m.project.as_ref().unwrap().read_only());
    assert!(m.unsaved() && save_enabled(&m), "the edit counts");
    assert!(m.save().is_err() && m.dialog.is_some());
}

#[test]
fn a_disabled_action_does_not_run_from_its_key() {
    let d = tempfile::tempdir().unwrap();
    let mut h = keys_only(opened(d.path()));
    assert!(!h.state().0.is_dirty() && !h.state().0.can_undo());
    press(&mut h, Modifiers::COMMAND, Key::S);
    assert_eq!(h.state().1, None, "Ctrl+S on a clean project");
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(h.state().1, None, "Ctrl+Z with no history");
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(h.state().1, None, "Enter with no texture selected");
}

#[test]
fn up_and_down_wait_for_a_drawn_grid() {
    let d = tempfile::tempdir().unwrap();
    // Never drawn: nav.cols is 0, so Up and Down do nothing instead of stepping by one.
    let mut h = keys_only(ten(d.path()));
    press(&mut h, Modifiers::NONE, Key::ArrowRight);
    let at = h.state().0.selected_items();
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(h.state().1, None);
    assert_eq!(h.state().0.selected_items(), at);
    // The Textures column drew: it knows its width.
    let mut h = app_harness(ten(d.path()));
    h.run();
    assert!(h.state().nav.cols >= 1, "the drawn grid sets the width");
    // Hidden: the next frame has no row width again.
    h.state_mut().settings.textures_hidden = true;
    h.run();
    h.run();
    assert_eq!(h.state().nav.cols, 0, "a hidden column has no rows");
}

/// Note FC8 (supersedes AG23/AG32's refusal): Ctrl+S in a text field ends the edit, so the field commits, and saves.
#[test]
fn ctrl_s_in_a_field_saves() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_field(
        "landscape/rock01.png",
        "alpha.policy",
        serde_json::json!("remove"),
    );
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    assert!(m.is_dirty());
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(400.0, 300.0))
        .build_ui_state(
            |ui, (m, text): &mut (AppModel, String)| {
                actions::keys(ui.ctx(), m, false, false);
                let r = ui.text_edit_singleline(text).accessible_name("Test field");
                if !r.has_focus() {
                    r.request_focus();
                }
            },
            (m, "x".to_string()),
        );
    h.run();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.run();
    h.run();
    assert!(!h.state().0.is_dirty(), "saved");
    assert!(!h
        .state()
        .0
        .messages
        .entries()
        .any(|e| e.text.contains("leave the text field first")));
}

/// Alpha of a modal backdrop: the last full-width black rect (egui multiplies an Area fade into its shapes). None until something is painted; a new Area first pass is an invisible sizing pass.
fn frame_alpha<S>(h: &Harness<'_, S>) -> Option<u8> {
    fn rects(s: &egui::Shape, out: &mut Vec<egui::epaint::RectShape>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| rects(s, out)),
            egui::Shape::Rect(r) => out.push(r.clone()),
            _ => {}
        }
    }
    let mut all = Vec::new();
    h.output()
        .shapes
        .iter()
        .for_each(|c| rects(&c.shape, &mut all));
    all.iter()
        .rev()
        .find(|r| {
            r.rect.width() >= 1400.0
                && r.fill.to_srgba_unmultiplied()[..3] == [0; 3]
                && r.fill.a() > 0
        })
        .map(|r| r.fill.a())
}

/// Steps (20 ms each, so a 0.2 s fade cannot finish in one) until an overlay frame is painted; returns its alpha on
/// that first visible frame and once settled.
fn first_and_rest(h: &mut Harness<'static, AppModel>) -> (u8, u8) {
    for _ in 0..6 {
        h.step();
        if let Some(first) = frame_alpha(h) {
            h.run_steps(20);
            return (first, frame_alpha(h).expect("still painted"));
        }
    }
    panic!("no overlay was painted");
}

fn fast_app(m: AppModel) -> Harness<'static, AppModel> {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1500.0, 900.0))
        .with_step_dt(0.02)
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    // kittest zeroes the stock animation time, which would turn every Area fade off.
    h.ctx.global_style_mut(|s| s.animation_time = 0.2);
    h.run();
    h
}

/// Note CF3: an overlay opened from the keyboard is at its resting opacity on its first visible frame; one opened
/// with the mouse (the error dialog is the control) still fades in, so the pin can see a fade.
#[test]
fn the_palette_and_the_sheet_open_without_a_fade() {
    let d = tempfile::tempdir().unwrap();
    let mut h = fast_app(opened(d.path()));
    h.key_press(Key::F1);
    let (first, rest) = first_and_rest(&mut h);
    assert_eq!(first, rest, "the sheet faded in");
    h.key_press(Key::Escape);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    let (first, rest) = first_and_rest(&mut h);
    assert_eq!(first, rest, "the palette faded in");
    h.key_press(Key::Escape);
    h.run();
    h.state_mut().dialog = Some(sdc_gui::model::Dialog::Error("Boom".into()));
    let (first, rest) = first_and_rest(&mut h);
    assert!(first < rest, "the control must fade: {first} vs {rest}");
}

/// Owner amendment G (Note FB11): Esc closes things and never clears the selection.
#[test]
fn esc_keeps_the_selection() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.selection = Selection::Item("landscape/leaf.png".into());
    let mut h = app_harness(m);
    h.run();
    h.run();
    // The type picker: "Type for this texture" on the Undecided card (an undecided texture, as here), else the
    // "Texture type" row of a decided one (TPC-T4-1: the card owns the type question).
    let panel = |h: &Harness<'static, AppModel>| {
        ["Type for this texture", "Texture type"]
            .iter()
            .map(|l| {
                h.query_all_by_role_and_label(egui::accesskit::Role::ComboBox, l)
                    .count()
            })
            .sum::<usize>()
    };
    assert_eq!(panel(&h), 1, "the settings panel shows the texture");
    h.key_press(Key::Escape);
    h.run();
    h.run();
    assert_eq!(
        h.state().selection,
        Selection::Item("landscape/leaf.png".into())
    );
    assert_eq!(panel(&h), 1, "and still shows it after Esc");
}
#[test]
fn esc_still_closes() {
    let d = tempfile::tempdir().unwrap();
    // The expanded preview.
    let mut m = ten(d.path());
    m.expand(&k(2));
    let mut h = keys_only(m);
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(h.state().0.expanded, None, "Esc collapses the preview");
    assert_eq!(h.state().0.selection, Selection::Item(k(2)));
    // A dialog and a popup (the palette), in the whole app.
    let mut m = opened(d.path());
    m.selection = Selection::Item("landscape/leaf.png".into());
    let mut h = app_harness(m);
    h.run();
    h.state_mut().dialog = Some(sdc_gui::model::Dialog::Error("Boom".into()));
    h.run();
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().dialog.is_none(), "Esc closes the dialog");
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.run();
    assert!(h.state().nav.palette.is_some());
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().nav.palette.is_none(), "Esc closes the palette");
    h.key_press(Key::F1);
    h.run();
    h.run();
    assert!(h.state().nav.sheet, "F1 opens the sheet");
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.state().nav.sheet, "Esc closes the sheet");
    assert_eq!(
        h.state().selection,
        Selection::Item("landscape/leaf.png".into()),
        "the selection stayed through every Esc"
    );
}

/// Note FB7 x FB11: with a docked Presets tab in front, the grid keys do not move the selection from under it.
#[test]
fn grid_keys_wait_while_a_docked_view_is_in_front() {
    use sdc_gui::model::CentreTab;
    let d = tempfile::tempdir().unwrap();
    let mut m = ten(d.path());
    m.open_presets();
    assert_eq!(m.centre_front(), CentreTab::Presets);
    let mut h = keys_only(m);
    press(&mut h, Modifiers::NONE, Key::ArrowRight);
    assert_eq!(h.state().1, None, "no grid action ran");
    assert!(h.state().0.selected_items().is_empty());
    assert_eq!(h.state().0.centre_front(), CentreTab::Presets);
}

/// Note FI8 (D8): the palette's result rows are the buttons whose name is "label   detail".
fn palette_rows_selected(h: &Harness<'static, AppModel>) -> usize {
    h.query_all_by_role(egui::accesskit::Role::Button)
        .filter(|n| {
            let a = n.accesskit_node();
            a.label().is_some_and(|l| l.contains("   "))
                && a.toggled() == Some(egui::accesskit::Toggled::True)
        })
        .count()
}

/// An opened folder with a texture selected, so that "Clear the selection" (the first empty-query row) is enabled
/// and would show as a change.
fn palette_app(d: &std::path::Path) -> Harness<'static, AppModel> {
    let mut m = opened(d);
    m.click_item("landscape/leaf.png", false, false);
    let mut h = app_harness(m);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.run();
    assert!(h.state().nav.palette.is_some(), "Ctrl+K opens the palette");
    h
}

#[test]
fn enter_on_an_empty_palette_does_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut h = palette_app(d.path());
    let before = h.state().selected_items().len();
    assert_eq!(before, 1, "a texture is selected");
    assert_eq!(
        palette_rows_selected(&h),
        0,
        "an empty palette highlights no row"
    );
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().nav.palette.is_some(), "the palette stays open");
    assert_eq!(h.state().selected_items().len(), before, "no action ran");
    assert!(
        h.state().review.is_none() && h.state().dialog.is_none(),
        "Export did not start"
    );
}

#[test]
fn enter_on_a_typed_query_runs_the_top_hit() {
    let d = tempfile::tempdir().unwrap();
    let mut h = palette_app(d.path());
    h.state_mut().nav.palette.as_mut().unwrap().query = "keyb".into();
    h.run();
    h.run();
    assert_eq!(palette_rows_selected(&h), 1, "the top hit is highlighted");
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().nav.palette.is_none(), "Enter closes the palette");
    assert!(h.state().nav.sheet, "and opens the shortcut sheet");
}

#[test]
fn arrow_then_enter_runs_the_highlight() {
    let d = tempfile::tempdir().unwrap();
    let mut h = palette_app(d.path());
    h.key_press(Key::ArrowDown);
    h.run();
    assert_eq!(palette_rows_selected(&h), 1, "the arrow highlights a row");
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().nav.palette.is_none(), "Enter runs it and closes");
    assert!(
        sdc_gui::ui::header::archives_view_active(&h.ctx),
        "the first row, Archives, ran"
    );
    assert_eq!(h.state().selected_items().len(), 1, "and no other row");
}

/// The palette's row whose name starts with `start`.
fn palette_row<'a>(
    h: &'a Harness<'static, AppModel>,
    start: &'a str,
) -> Option<egui_kittest::Node<'a>> {
    h.query_all_by_role(egui::accesskit::Role::Button)
        .find(|n| {
            let a = n.accesskit_node();
            a.label().is_some_and(|l| l.starts_with(start))
        })
}

/// `palette_app` with `query` typed.
fn palette_with(d: &std::path::Path, query: &str) -> Harness<'static, AppModel> {
    let mut h = palette_app(d);
    h.state_mut().nav.palette.as_mut().unwrap().query = query.into();
    h.run();
    h.run();
    h
}

/// Note RH2: "settings" opened nothing and selected every texture, by letters scattered over the long label of Ctrl+A.
#[test]
fn settings_can_be_opened_from_the_palette() {
    let d = tempfile::tempdir().unwrap();
    let mut h = palette_with(d.path(), "settings");
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().nav.palette.is_none());
    assert_eq!(
        h.state().centre_front(),
        sdc_gui::model::CentreTab::Settings
    );
    assert_eq!(h.state().selected_items(), ["landscape/leaf.png"]);
}

/// Note RH2: the highlight stays on the action it was put on while the list changes under it, and Enter does nothing
/// once that action is gone.
#[test]
fn a_changed_list_never_moves_the_palettes_highlight_to_another_action() {
    let d = tempfile::tempdir().unwrap();
    let mut h = palette_app(d.path());
    for _ in 0..2 {
        h.key_press(Key::ArrowDown);
        h.run();
    }
    let clear = |h: &Harness<'static, AppModel>| {
        palette_row(h, "Clear the selection")
            .is_some_and(|n| n.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True))
    };
    assert!(clear(&h), "guard: the second row");
    // A docked tool in front: the grid's actions go off in the frame the Enter arrives in.
    h.state_mut().open_presets();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().nav.palette.is_some(), "nothing ran");
    assert_eq!(palette_rows_selected(&h), 0);
    // The rows before the highlighted one change.
    h.state_mut().centre_tab = sdc_gui::model::CentreTab::Selection;
    h.run();
    while palette_row(&h, "Keyboard shortcuts")
        .is_none_or(|n| n.accesskit_node().toggled() != Some(egui::accesskit::Toggled::True))
    {
        h.key_press(Key::ArrowDown);
        h.run();
    }
    h.state_mut().open_presets();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().nav.palette.is_none());
    assert!(h.state().nav.sheet, "the highlighted action ran");
}

/// Note RH2: a texture picked here ends a look over several, and the centre shows it: its picture while Preview is on.
#[test]
fn a_texture_picked_in_the_palette_is_what_the_centre_shows() {
    for on in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = ten(d.path());
        m.set_preview_on(on);
        m.click_item(&k(0), false, false);
        m.click_item(&k(2), true, false);
        m.open_active();
        m.expand_step(1);
        assert_eq!(m.expanded, Some(k(4)));
        for n in [4, 6] {
            m.palette_pick(&Pick::Texture(k(n)));
            m.follow_preview();
            assert_eq!(m.selected_items(), vec![k(n)]);
            assert_eq!(m.expanded, on.then(|| k(n)));
        }
    }
}

/// Note RH2: Export is offered where the header offers it: with no folder open, for NIF edits.
#[test]
fn the_palette_exports_nif_edits_without_a_folder() {
    let mut m = AppModel::new(GuiSettings::default(), None, session());
    m.set_nif_review_rows(vec![nif_row("meshes/a.nif", None)]);
    let mut h = app_harness(m);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.state_mut().nav.palette.as_mut().unwrap().query = "export".into();
    h.run();
    h.run();
    assert_eq!(palette_rows_selected(&h), 1, "Export is on");
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().review.is_some(), "Review opened");
}

/// Q158: with no folder open, a pending NIF edit in Meshes gives the Messages tab its bar, so the row is on.
#[test]
fn the_palette_opens_messages_over_nif_edits_without_a_folder() {
    let mut m = AppModel::new(GuiSettings::default(), None, session());
    m.set_nif_review_rows(vec![nif_row("meshes/a.nif", None)]);
    let mut h = app_harness(m);
    sdc_gui::ui::header::set_meshes_view(&h.ctx, true);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.state_mut().nav.palette.as_mut().unwrap().query = "messages".into();
    h.run();
    h.run();
    assert_eq!(palette_rows_selected(&h), 1, "Messages is on");
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().messages.is_open(), "Messages opened");
}

/// Note RH2: a query with no result to pick yet takes its first match once an action comes on, but not for an Enter of
/// that same frame.
#[test]
fn a_match_that_becomes_available_is_highlighted_and_an_enter_of_that_frame_does_nothing() {
    let mut h = app_harness(AppModel::new(GuiSettings::default(), None, session()));
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    // From a query that has a result, so what was highlighted before does not count for the new one.
    for (query, selected) in [
        ("keyboard", 1),
        ("export", 0),
        ("keyboard", 1),
        ("export", 0),
    ] {
        h.state_mut().nav.palette.as_mut().unwrap().query = query.into();
        h.run();
        assert_eq!(palette_rows_selected(&h), selected, "{query}");
    }
    h.state_mut()
        .set_nif_review_rows(vec![nif_row("meshes/a.nif", None)]);
    h.key_press(Key::Enter);
    h.run();
    assert!(h.state().review.is_none(), "the row was not on screen yet");
    assert_eq!(palette_rows_selected(&h), 1);
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().review.is_some(), "Review opened");
}

/// Note RH2: under a dialog the palette waits: the arrows are the dialog's, and it is back when the dialog is gone.
#[test]
fn the_palette_waits_under_a_dialog() {
    let d = tempfile::tempdir().unwrap();
    let mut h = palette_app(d.path());
    h.state_mut().dialog = Some(sdc_gui::model::Dialog::CloseUnsaved);
    h.run();
    h.key_press(Key::ArrowDown);
    h.run();
    assert_eq!(palette_rows_selected(&h), 0);
    h.state_mut().dialog = None;
    h.run();
    h.run();
    assert!(h.state().nav.palette.is_some());
    assert_eq!(
        palette_rows_selected(&h),
        0,
        "the arrow was not the palette's"
    );
    h.event(egui::Event::Text("mo2".into()));
    h.run();
    let query = &h.state().nav.palette.as_ref().unwrap().query;
    assert_eq!(query, "mo2", "the search field has the focus again");
}

/// Note RH2: a match by scattered letters is listed, and only an arrow key or a click picks it.
#[test]
fn a_scattered_match_waits_for_an_arrow() {
    let d = tempfile::tempdir().unwrap();
    let mut h = palette_with(d.path(), "clslc");
    assert!(palette_row(&h, "Clear the selection").is_some(), "listed");
    assert_eq!(palette_rows_selected(&h), 0, "nothing is highlighted");
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().nav.palette.is_some(), "the palette stays open");
    assert_eq!(h.state().selected_items().len(), 1, "no action ran");
    h.key_press(Key::ArrowDown);
    h.run();
    assert_eq!(palette_rows_selected(&h), 1);
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().nav.palette.is_none());
    assert!(h.state().selected_items().is_empty(), "the first row ran");
}

/// Note RH2: an action that is off is the greyed top row when it matches best, and Enter does nothing on it.
#[test]
fn an_action_that_is_off_says_why_when_it_matches_best() {
    let d = tempfile::tempdir().unwrap();
    let mut h = palette_with(d.path(), "redo");
    assert!(!h.state().can_redo());
    let row = palette_row(&h, "Redo: nothing to redo").expect("the row");
    assert!(row.accesskit_node().is_disabled());
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().nav.palette.is_some(), "the palette stays open");
    assert!(!h.state().json_editor_open);
    // A better match than the action that is off leaves it out.
    h.state_mut().nav.palette.as_mut().unwrap().query = "leaf.png".into();
    h.run();
    h.run();
    assert_eq!(palette_rows_selected(&h), 1);
    h.state_mut().nav.palette.as_mut().unwrap().query = "edo".into();
    h.state_mut().items[0].name = "edo.png".into();
    h.state_mut().invalidate_views();
    h.run();
    h.run();
    assert!(palette_row(&h, "Redo:").is_none(), "edo.png matches better");
}

/// Note RH2: each word of the query at the start of a word of the name, in order, is a match like a substring.
#[test]
fn words_that_start_the_names_words_are_a_real_match() {
    assert_eq!(rank("open pre", "Open the expanded preview"), Some(1));
    assert_eq!(rank("op pr", "wall_open-preview.png"), Some(1));
    assert_eq!(rank("pre open", "Open the preview"), None, "in order");
    assert_eq!(rank("open view", "Open the preview"), Some(2));
}

/// Backlog T22: with a docked Presets tab in front, the preview keys do not run on the hidden preview.
#[test]
fn preview_keys_wait_while_a_docked_view_is_in_front() {
    use sdc_gui::model::CentreTab;
    let d = tempfile::tempdir().unwrap();
    let mut m = ten(d.path());
    m.expand(&k(2));
    m.open_presets();
    assert_eq!(m.centre_front(), CentreTab::Presets);
    let mut h = keys_only(m);
    press(&mut h, Modifiers::NONE, Key::CloseBracket);
    press(&mut h, Modifiers::NONE, Key::Num2);
    assert_eq!(h.state().1, None, "no preview action ran");
    assert_eq!(h.state().0.expanded, Some(k(2)));
    assert_eq!(h.state().0.centre_front(), CentreTab::Presets);
}

/// A column hidden or shown from the keyboard in Settings leaves the focus on its tick, so Space takes it back. Catches a
/// hidden column that gives its auto id to the centre.
#[test]
fn space_hides_and_shows_a_column_without_losing_the_focus() {
    let hidden = |m: &AppModel| [m.settings.textures_hidden, m.settings.sets_hidden];
    for (n, name) in ["Textures column", "Sets column"].into_iter().enumerate() {
        let d = tempfile::tempdir().unwrap();
        let mut m = opened(d.path());
        m.open_settings_tab();
        let mut h = app_harness(m);
        h.run();
        let tick = |h: &Harness<'static, AppModel>| {
            h.get_by_role_and_label(egui::accesskit::Role::CheckBox, name)
                .is_focused()
        };
        h.get_by_role_and_label(egui::accesskit::Role::CheckBox, name)
            .focus();
        h.run();
        assert!(tick(&h), "premise: {name}");
        for want in [true, false] {
            h.key_press(Key::Space);
            h.run_steps(3);
            assert_eq!(hidden(h.state())[n], want, "{name}");
            assert!(tick(&h), "{name}, hidden {want}: the focus is gone");
        }
    }
}
