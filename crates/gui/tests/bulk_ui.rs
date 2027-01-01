//! M6 Track F3a: the selection gestures and the bulk panel, drawn.
use crate::support;
use eframe::egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use engine::config::Subtype;
use sdc_gui::model::{AppModel, Dialog, Selection};
use support::*;

const ROCK: &str = "landscape/rock01.png";
const LEAF: &str = "landscape/leaf.png";

/// A harness over `model`. The crate bundles no fonts, so the harness needs the system fonts, as the app does.
fn harness(mut model: AppModel) -> Harness<'static, AppModel> {
    open_texture_groups(&mut model); // groups default to closed; these tests read rows inside them
    plain_harness(model)
}

/// `harness` without opening the groups: the test sets their state itself.
fn plain_harness(model: AppModel) -> Harness<'static, AppModel> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1280.0, 800.0))
        .build_ui_state(
            |ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model),
            model,
        );
    h
}

#[test]
fn ctrl_click_on_tiles_selects_both_and_the_heading_counts_them() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(opened(d.path()));
    h.run();
    h.get_by_label("rock01.png").click();
    h.run();
    h.get_by_label("leaf.png")
        .click_modifiers(Modifiers::COMMAND);
    h.run();
    assert_eq!(
        h.state().selected_items(),
        vec![ROCK.to_string(), LEAF.to_string()]
    );
    assert_eq!(h.query_all_by_label("2 selected").count(), 1);
}

/// Note RH5: Enter and Esc go from the bulk panel to the preview and back, also with a filter that hides a selected
/// tile, and Ctrl+A then selects what is shown.
#[test]
fn a_look_at_the_preview_comes_back_to_the_bulk_panel() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(opened(d.path()));
    h.run();
    tile(&h, ROCK).click();
    h.run();
    tile(&h, LEAF).click_modifiers(Modifiers::COMMAND);
    h.run();
    h.get_by_label("2 textures selected");
    h.state_mut().search = "leaf".into();
    h.run();
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().expanded.as_deref(), Some(LEAF));
    assert!(h.query_by_label("2 textures selected").is_none());
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert_eq!(h.state().expanded, None);
    h.get_by_label("2 textures selected");
    h.get_by_label("2 selected (1 hidden by filter)");
    h.state_mut().search.clear();
    h.run_steps(4);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(4);
    assert_eq!(
        h.state().selected_items().len(),
        h.state().visible_items().len()
    );
}

/// Pins today's behaviour (Unconfirmed 1): Shift-click on a drawn tile selects the range from the last click.
#[test]
fn shift_click_on_tiles_selects_the_range() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(opened(d.path()));
    h.run();
    let shown: Vec<_> = h
        .state()
        .visible_items()
        .into_iter()
        .map(|i| h.state().items[i].key.clone())
        .collect();
    assert!(shown.len() >= 3, "premise: three tiles");
    tile(&h, &shown[0]).click();
    h.run();
    tile(&h, &shown[2]).click_modifiers(Modifiers::SHIFT);
    h.run();
    assert_eq!(h.state().selected_items(), shown[..3].to_vec());
    assert_eq!(h.query_all_by_label("3 selected").count(), 1);
}

/// Final fix wave A7: Reset all for one texture asks in the singular.
#[test]
fn reset_all_of_one_texture_asks_in_the_singular() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.dialog = Some(Dialog::ConfirmResetAll(vec![ROCK.into()]));
    let mut h = harness(m);
    h.run();
    h.get_by_label("Reset all settings of 1 texture?");
}

/// Final fix wave A7: two sets' kind chip that holds one texture heads the bulk panel in the singular.
#[test]
fn a_one_texture_chip_heads_the_panel_in_the_singular() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    // The second set without its first member: that member's kind is in one set only.
    let (id, member) = sdc_gui::model::sets::views(&m)
        .iter()
        .filter(|v| !v.key.is_empty())
        .nth(1)
        .map(|v| (v.id.clone(), v.members[0].clone()))
        .expect("two sets");
    m.remove_member(&id, &member).unwrap();
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let keys: Vec<String> = sdc_gui::model::sets::views(&m)
        .iter()
        .filter(|v| !v.key.is_empty())
        .map(|v| v.key.clone())
        .collect();
    m.click_set(&keys[0], false, false);
    m.click_set(&keys[1], true, false);
    let view = m.bulk_view();
    let chip = view
        .chips
        .iter()
        .find(|c| c.members.len() == 1)
        .unwrap_or_else(|| {
            let n: Vec<usize> = view.chips.iter().map(|c| c.members.len()).collect();
            panic!("precondition: a one-texture chip in {n:?}")
        });
    m.bulk.kind = chip.kind;
    let mut h = harness(m);
    h.run();
    h.get_by_label("1 texture selected");
}

#[test]
fn right_click_on_a_selected_tile_keeps_the_selection_and_opens_the_menu() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    let mut h = harness(m);
    h.run();
    // rock01.png is selected but not active, so only its tile carries that label.
    h.get_by_label("rock01.png").click_secondary();
    h.run();
    assert_eq!(h.state().selected_items().len(), 2);
    h.get_by_label("Reset all settings for 2 selected…").click();
    h.run();
    assert!(matches!(h.state().dialog, Some(Dialog::ConfirmResetAll(_))));
}

#[test]
fn ctrl_a_selects_every_visible_texture_and_esc_keeps_them() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(opened(d.path()));
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    let shown = h.state().visible_items().len();
    assert_eq!(h.state().selected_items().len(), shown);
    h.key_press(Key::Escape);
    h.run();
    // Owner amendment G (Note FB11): Esc never clears the selection.
    assert_eq!(h.state().selected_items().len(), shown);
}

#[test]
fn keys_do_not_reach_the_selection_behind_a_dialog() {
    // Review Focus 3.
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.click_item(ROCK, false, false);
    m.dialog = Some(Dialog::Error("x".into()));
    let mut h = harness(m);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(h.state().selection, Selection::Item(ROCK.into()));
    assert_eq!(h.state().selected_items().len(), 1);
}

#[test]
fn two_selected_sets_are_counted_in_the_sets_heading() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let keys: Vec<String> = sdc_gui::model::sets::views(&m)
        .iter()
        .filter(|v| !v.key.is_empty())
        .map(|v| v.key.clone())
        .collect();
    m.click_set(&keys[0], false, false);
    m.click_set(&keys[1], true, false);
    let mut h = harness(m);
    h.run();
    assert_eq!(h.query_all_by_label("2 selected").count(), 1);
}

#[test]
fn esc_closes_the_slot_commands_modal_and_keeps_the_selection() {
    // Review I1: a modal not tied to `model.dialog` owns Esc.
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let key = sdc_gui::model::sets::views(&m)
        .iter()
        .find(|v| !v.key.is_empty())
        .map(|v| v.key.clone())
        .unwrap();
    m.click_set(&key, false, false);
    let mut state = sdc_gui::ui::State::default();
    state.slot_cmds.open = Some(key.clone());
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1280.0, 800.0))
        .build_ui_state(
            |ui, (m, s): &mut (AppModel, sdc_gui::ui::State)| sdc_gui::ui::draw_with(ui, m, s),
            (m, state),
        );
    h.run();
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().1.slot_cmds.open.is_none(), "Esc closes the modal");
    assert_eq!(h.state().0.selection, Selection::Set(key));
}

#[test]
fn right_click_on_an_unselected_tile_selects_it_alone() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    let mut h = harness(m);
    h.run();
    // Neither selected tile carries this label.
    h.get_by_label("odd.png").click_secondary();
    h.run();
    assert_eq!(
        h.state().selected_items(),
        vec!["landscape/odd.png".to_string()]
    );
}

#[test]
fn ctrl_click_on_a_set_pill_adds_it() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let views = sdc_gui::model::sets::views(&m);
    let keys: Vec<&sdc_gui::model::sets::SetView> =
        views.iter().filter(|v| !v.key.is_empty()).collect();
    let (a, b) = (keys[0].key.clone(), keys[1].key.clone());
    let b_name = keys[1].id.clone();
    m.click_set(&a, false, false);
    let mut h = harness(m);
    h.run();
    h.get_by_label(&b_name).click_modifiers(Modifiers::COMMAND);
    h.run();
    assert_eq!(h.state().selected_sets(), vec![a, b]);
}

#[test]
fn two_selected_textures_show_the_bulk_panel_with_mixed_values() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    // Note JI4: both BC7 (plain diffuses, preflight 4.1), so the Effort row edits `encoder.effort` on both.
    for k in [ROCK, LEAF] {
        m.decide(
            k,
            sdc_gui::model::Answer::Subtype(engine::config::Subtype::Diffuse),
        );
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
        m.set_format(
            k,
            engine::config::Format::Bc7,
            engine::config::ColorTag::Unorm,
        );
        assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    }
    m.set_field(ROCK, "encoder.effort", serde_json::json!("veryfast"));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    let effort = m
        .bulk_view()
        .rows
        .iter()
        .find(|r| r.label == "Effort")
        .cloned()
        .unwrap();
    assert_eq!(
        (effort.field, effort.value, effort.applies),
        ("encoder.effort", None, 2),
        "effort mixed"
    );
    let mut h = harness(m);
    h.run();
    h.get_by_label("2 textures selected");
    assert!(h.query_all_by_label("— mixed · applies to 2 of 2").count() >= 1);
    // The single panel's heading for the active texture is gone.
    assert!(h.query_by_label("Undecided").is_none());
}

#[test]
fn two_selected_sets_show_the_kind_chips() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let keys: Vec<String> = sdc_gui::model::sets::views(&m)
        .iter()
        .filter(|v| !v.key.is_empty())
        .map(|v| v.key.clone())
        .collect();
    m.click_set(&keys[0], false, false);
    m.click_set(&keys[1], true, false);
    let mut h = harness(m);
    h.run();
    h.get_by_label("2 sets selected");
    h.get_by_label_contains("All (").click();
    h.run();
    assert_eq!(h.state().bulk.kind, None);
}

#[test]
fn the_copy_dialog_ticks_every_field_and_check_none_clears_them() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_field(LEAF, "format", serde_json::json!("bc5"));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    m.open_copy_settings();
    let mut h = harness(m);
    h.run();
    h.get_by_label("Check none").click();
    h.run();
    assert!(matches!(
        &h.state().dialog,
        Some(Dialog::CopySettings { fields, .. }) if fields.iter().all(|f| !f.1)
    ));
}

#[test]
fn the_copy_dialog_applies_nothing_with_nothing_ticked() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_field(LEAF, "format", serde_json::json!("bc5"));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    m.open_copy_settings();
    let mut h = harness(m);
    h.run();
    h.get_by_label("Check none").click();
    h.run();
    let apply = h.get_by_label("Apply");
    assert!(apply.accesskit_node().is_disabled());
    apply.click();
    h.run();
    assert!(matches!(
        &h.state().dialog,
        Some(Dialog::CopySettings { .. })
    ));
}

#[test]
fn a_second_frame_with_nothing_changed_does_not_recompute_the_bulk_view() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    let mut h = harness(m);
    h.run();
    let n = h.state().bulk_computes();
    assert!(n >= 1);
    h.run();
    h.run();
    assert_eq!(h.state().bulk_computes(), n);
}

/// Backlog L14: the re-encode split (it builds a writers map) is part of the cached view, not redone every frame.
#[test]
fn the_reencode_split_is_computed_with_the_bulk_view_not_per_frame() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    let mut h = harness(m);
    h.run();
    let n = h.state().reencode_splits();
    assert!(n >= 1, "the panel asked for the split");
    h.step();
    h.step();
    h.step();
    assert_eq!(h.state().reencode_splits(), n);
}

#[test]
fn a_mixed_slider_shows_mixed_and_an_idle_frame_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    for k in [ROCK, LEAF] {
        m.set_field(k, "alpha.policy", serde_json::json!("cutout"));
    }
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.set_field(ROCK, "alpha.threshold", serde_json::json!(100));
    m.set_field(LEAF, "alpha.threshold", serde_json::json!(200));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    let before = m.bulk_view().rows.clone();
    let row = before
        .iter()
        .find(|r| r.field == "alpha.threshold")
        .unwrap();
    assert!(row.applies > 0 && row.value.is_none(), "{row:?}");
    let mut h = harness(m);
    h.run();
    h.run();
    assert!(h.query_all_by_value("— mixed").count() >= 1);
    // The slider keeps its own name, which says more than the row's "Threshold" label (E28).
    widget(&h, eframe::egui::accesskit::Role::Slider, "Alpha threshold");
    assert_eq!(h.state_mut().bulk_view().rows, before);
}

/// Review C4 (Note FB4): a row that applies to none of the selection shows "— not set", never the word `null`.
#[test]
fn a_bulk_row_that_applies_to_nothing_reads_not_set_never_null() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    let rows = m.bulk_view().rows.clone();
    assert!(
        rows.iter().any(|r| r.applies == 0),
        "the fixture has a row that applies to 0"
    );
    let mut h = harness(m);
    h.run();
    h.run();
    h.get_by_label("2 textures selected");
    let shown = |h: &Harness<'static, AppModel>, s: &str| {
        h.query_all_by_label(s).count() + h.query_all_by_value(s).count()
    };
    assert_eq!(shown(&h, "null"), 0, "the word null is never drawn");
    assert!(shown(&h, "— not set") >= 1, "an unset combo says so");
}

/// Note HI9: the bulk panel's rows have a `?` after the label, with the row's help on hover.
#[test]
fn a_bulk_row_has_a_question_mark() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    // Every group open but Normal map, so the Compression group is on screen at 800 px.
    open_texture_groups(&mut m);
    sdc_gui::model::panel_groups::set_open(
        &mut m.settings,
        sdc_gui::model::panel_groups::PanelGroup::NormalMap,
        false,
    );
    let mut h = plain_harness(m);
    h.run();
    h.get_by_label("2 textures selected");
    let text = sdc_gui::model::fields::field_help("encoder.effort").unwrap();
    assert!(h.query_all_by_label_contains(text).next().is_none());
    h.get_by_label("Help: Effort").hover();
    h.run();
    assert!(h.query_all_by_label_contains(text).next().is_some());
}

/// Spec 4.7 (Z4/Z8 amended), Note JI3: the bulk panel loops the texture panel's groups, so it has the Size group's
/// rows and DDS header; a Resize pick writes every selected texture in one undo step.
#[test]
fn the_bulk_panel_has_size_and_dds_header_rows() {
    use eframe::egui::accesskit::Role;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    // Groups default to closed; this test reads rows inside them.
    open_texture_groups(&mut m);
    // Tall enough that the Size group is on screen.
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1280.0, 1600.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run();
    h.get_by_label("2 textures selected");
    h.get_by_label("Size");
    // The bulk combos have no name of their own yet: a row's combo is the one on its label's line.
    let combo_on = |h: &Harness<'static, AppModel>, label: &str| {
        let y = h
            .query_all(egui_kittest::kittest::by().role(Role::Label).label(label))
            .next()
            .unwrap_or_else(|| panic!("a {label} row"))
            .rect()
            .center()
            .y;
        let on: Vec<_> = h
            .query_all_by_role(Role::ComboBox)
            .map(|n| n.rect())
            .filter(|r| r.min.y <= y && y <= r.max.y)
            .collect();
        assert_eq!(on.len(), 1, "one combo on the {label} row: {on:?}");
        on[0]
    };
    combo_on(&h, "DDS header");
    let resize = combo_on(&h, "Resize");
    h.query_all_by_role(Role::ComboBox)
        .find(|n| n.rect() == resize)
        .unwrap()
        .click();
    h.run();
    h.get_by_label("Half").click();
    h.run();
    assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
    for k in [ROCK, LEAF] {
        assert_eq!(
            h.state().project.as_ref().unwrap().file_value(k, "resize"),
            Some(serde_json::json!("half")),
            "{k}"
        );
    }
    assert_eq!(h.state().undo_label(), Some("Change Resize on 2 textures"));
}

fn key_of(m: &AppModel, name: &str) -> String {
    m.items
        .iter()
        .find(|i| i.key.ends_with(name))
        .expect("an item with that name")
        .key
        .clone()
}

fn gradient(path: &std::path::Path) {
    image::ImageBuffer::from_fn(64, 64, |x, y| {
        image::Rgb([(x * 4) as u8, (y * 4) as u8, 90u8])
    })
    .save(path)
    .unwrap();
}

/// Nine lone files that ask for a type (GY1: unknown suffix), and `keep.png`, which the app has decided.
fn nine_waiting(dir: &std::path::Path) -> AppModel {
    nine_waiting_with(dir, |_| {})
}

/// `nine_waiting` with `extra` run on the folder before it is opened.
fn nine_waiting_with(dir: &std::path::Path, extra: impl FnOnce(&std::path::Path)) -> AppModel {
    let c = dir.join("textures/clutter");
    std::fs::create_dir_all(&c).unwrap();
    for i in 1..=9 {
        gradient(&c.join(format!("x{i}_bump.png")));
    }
    gradient(&c.join("keep.png"));
    extra(&c);
    let mut m = opened_as_the_app(dir.join("textures"), dir.join("export"));
    assert!(m.wait_idle(WAIT));
    let keep = key_of(&m, "keep.png");
    m.set_field(&keep, "subtype", serde_json::json!("diffuse"));
    assert!(m.wait_idle(WAIT));
    m
}

const WAIT: std::time::Duration = std::time::Duration::from_secs(60);

#[test]
fn bulk_card_asks_for_the_undecided_ones() {
    let d = tempfile::tempdir().unwrap();
    let mut m = nine_waiting(d.path());
    m.select_all_visible();
    assert_eq!(
        m.selected_items()
            .iter()
            .filter(|k| m.subtype_question(k).is_some())
            .count(),
        9
    );
    let mut h = harness(m);
    h.run();
    assert!(h
        .query_by_label("What kind are these 9 textures?")
        .is_some());
    assert!(h
        .query_by_label("1 other selected texture already has a type.")
        .is_some());
    h.get_by_label("Type for 9 textures").click();
    h.run();
    h.get_by_label("Height (parallax)").scroll_to_me();
    h.run();
    h.get_by_label("Height (parallax)").click();
    h.run();
    h.get_by_label("Apply to 9").click();
    h.run();
    assert!(h.state_mut().wait_idle(WAIT));
    assert!(h.state().undecided_keys().is_empty());
}

type Docs = (String, Option<String>);

fn docs(m: &AppModel) -> Docs {
    (
        m.project.as_ref().unwrap().text(),
        m.sets_doc.as_ref().map(|s| s.text()),
    )
}

#[test]
fn apply_to_undecided_is_one_undo_step() {
    let d = tempfile::tempdir().unwrap();
    let mut m = nine_waiting(d.path());
    let before = docs(&m);
    let (steps, generation) = (m.history.undo.len(), m.generation());
    m.select_all_visible();
    let keys = m.selected_undecided();
    m.decide_many(&keys, Subtype::Height);
    assert_eq!(m.history.undo.len(), steps + 1, "one undo step");
    assert_eq!(m.generation(), generation + 1, "one plan");
    assert!(m.wait_idle(WAIT));
    let new_sets: Vec<_> = m
        .messages
        .entries()
        .filter(|e| e.text.contains("new sets"))
        .collect();
    assert_eq!(
        new_sets.len(),
        1,
        "one line for the nine new sets (ruling 6)"
    );
    assert!(
        new_sets[0].text.starts_with("9 new sets: ") && new_sets[0].text.ends_with(" and 6 more."),
        "{}",
        new_sets[0].text
    );
    m.undo();
    assert!(m.wait_idle(WAIT));
    assert_eq!(docs(&m), before, "both documents byte for byte");
    assert_eq!(m.undecided_keys().len(), 9);
}

/// The lines `before` has and `after` lacks, and the lines `after` has and `before` lacks (trimmed, in order).
fn changed_lines(before: &str, after: &str) -> (Vec<String>, Vec<String>) {
    let lines = |t: &str| -> Vec<String> { t.lines().map(|l| l.trim().to_string()).collect() };
    let (b, a) = (lines(before), lines(after));
    let gone = b.iter().filter(|l| !a.contains(l)).cloned().collect();
    let new = a.iter().filter(|l| !b.contains(l)).cloned().collect();
    (gone, new)
}

#[test]
fn the_bulk_type_card_uses_only_selected_actionable_type_questions() {
    let d = tempfile::tempdir().unwrap();
    let mut m = nine_waiting_with(d.path(), |c| {
        image::ImageBuffer::from_fn(64, 64, |x, y| {
            image::Rgba([(x * 4) as u8, (y * 4) as u8, 90u8, (x * 4) as u8])
        })
        .save(c.join("halo.png"))
        .unwrap();
        // Waits for a type (suggested diffuse), and fills the Diffuse slot of its own set.
        gradient(&c.join("lock_i.png"));
    });
    // An alpha-only question: the type is decided, the alpha meaning is not.
    let halo = key_of(&m, "halo.png");
    m.set_field(&halo, "subtype", serde_json::json!("diffuse"));
    assert!(m.wait_idle(WAIT));
    assert!(m.subtype_question(&halo).is_none(), "halo asks no type");
    assert!(
        m.item(&halo)
            .unwrap()
            .decisions
            .contains(&sdc_gui::model::items::Decision::AlphaMeaning),
        "halo asks its alpha"
    );
    // A waiting file in a locked slot.
    let (x1, x2, x5) = (
        key_of(&m, "x1_bump.png"),
        key_of(&m, "lock_i.png"),
        key_of(&m, "x5_bump.png"),
    );
    // A lone unknown file has no set card until it is dropped on the empty area, which gives it one.
    for k in [&x1, &x5] {
        m.drop_new_set(k).unwrap();
        assert!(m.wait_idle(WAIT));
    }
    let set_of = |m: &AppModel, k: &str| m.set_of_item_probe(k).expect("a set").id;
    m.set_slot_lock(&set_of(&m, &x2), 1, true).unwrap();
    assert!(m.wait_idle(WAIT));
    assert!(
        sdc_gui::model::sets::locked_items(&m).contains_key(&x2),
        "x2 fills a locked slot"
    );
    // Review runs x5's set only: x1 is selected but outside it, x5 is inside and not selected.
    let scope = m.set_of_item_probe(&x5).unwrap().key;
    m.export_sets([scope].into(), "Export set".into());
    assert!(m.wait_idle(WAIT));
    assert!(m.undecided_keys().contains(&x5) && !m.undecided_keys().contains(&x1));
    let keep = key_of(&m, "keep.png");
    m.click_item(&x1, false, false);
    for k in [&halo, &x2, &keep] {
        m.click_item(k, true, false);
    }
    assert_eq!(m.selected_undecided(), vec![x1.clone()]);
    let (before, steps) = (docs(&m), m.history.undo.len());
    let mut h = harness(m);
    h.run();
    h.get_by_label("What kind is this texture?");
    // keep.png and halo.png (its alpha is the open question, its type is decided).
    h.get_by_label("2 other selected textures already have a type.");
    h.get_by_label("Type for 1 texture").click();
    h.run();
    h.get_by_label("Height (parallax)").scroll_to_me();
    h.run();
    h.get_by_label("Height (parallax)").click();
    h.run();
    h.get_by_label("Apply to 1").click();
    h.run();
    assert!(h.state_mut().wait_idle(WAIT));
    let m = h.state_mut();
    // Both documents: x1's `subtype` is the only [files] change, and the sets document is untouched.
    let (files_gone, files_new) = changed_lines(&before.0, &docs(m).0);
    assert!(files_gone.is_empty(), "{files_gone:?}");
    assert_eq!(
        files_new,
        vec![
            format!("[files.\"{x1}\"]"),
            "subtype = \"height\"".to_string()
        ]
    );
    assert_eq!(docs(m).1, before.1, "the sets document is untouched");
    assert_eq!(
        m.project.as_ref().unwrap().file_value(&x1, "subtype"),
        Some(serde_json::json!("height"))
    );
    assert_eq!(
        m.item(&x1).unwrap().job.as_ref().unwrap().profile.subtype,
        Subtype::Height,
        "the plan holds the new type"
    );
    assert!(m.undecided_keys().contains(&x5), "x5 still waits");
    assert!(
        m.subtype_question(&x2).is_some(),
        "the locked file still waits"
    );
    assert_eq!(m.history.undo.len(), steps + 1);
    m.undo();
    assert!(m.wait_idle(WAIT));
    assert_eq!(docs(m), before, "one Undo restores both texts");
}

#[test]
fn a_stale_bulk_type_choice_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = nine_waiting(d.path());
    m.select_all_visible();
    let keys = m.selected_undecided();
    assert_eq!(keys.len(), 9);
    // The selection moved on to a typed file before the click landed.
    let keep = key_of(&m, "keep.png");
    m.click_item(&keep, false, false);
    let (before, steps) = (docs(&m), m.history.undo.len());
    m.decide_many(&keys, Subtype::Height);
    assert_eq!(
        docs(&m),
        before,
        "no write for a texture no longer selected"
    );
    assert_eq!(m.history.undo.len(), steps);
    // An sdc.toml the app cannot read is read-only for it: a choice that was drawn enabled writes nothing.
    m.select_all_visible();
    let keys = m.selected_undecided();
    m.save().unwrap();
    std::fs::write(m.root.clone().unwrap().join("sdc.toml"), "[[[ not toml").unwrap();
    m.reload_documents();
    assert!(m.wait_idle(WAIT));
    assert!(
        m.toml_read_only_reason().is_some(),
        "the file is read-only for the app"
    );
    assert!(m.fix_off().is_some_and(|r| r.contains("read-only")));
    assert!(
        !m.selected_undecided().is_empty(),
        "the choice is still on offer, so only the read-only guard stops it"
    );
    let (before, steps) = (docs(&m), m.history.undo.len());
    m.decide_many(&keys, Subtype::Height);
    assert_eq!(docs(&m), before, "read-only: nothing written");
    assert_eq!(m.history.undo.len(), steps);
}

/// Open the card's combo and pick Height (the entry sits at the window edge, so it is scrolled to first).
fn pick_height(h: &mut Harness<'static, AppModel>, combo: &str) {
    h.get_by_label(combo).click();
    h.run();
    h.get_by_label("Height (parallax)").scroll_to_me();
    h.run();
    h.get_by_label("Height (parallax)").click();
    h.run();
}

#[test]
fn the_pick_follows_the_selection() {
    let d = tempfile::tempdir().unwrap();
    let mut m = nine_waiting(d.path());
    m.select_all_visible();
    let (x1, x2) = (key_of(&m, "x1_bump.png"), key_of(&m, "x2_bump.png"));
    let mut h = harness(m);
    h.run();
    pick_height(&mut h, "Type for 9 textures");
    assert!(!h.get_by_label("Apply to 9").accesskit_node().is_disabled());
    // Another set of textures asks: the old pick is not carried over to it.
    h.state_mut().click_item(&x1, false, false);
    h.state_mut().click_item(&x2, true, false);
    h.run();
    let combo = h.get_by_label("Type for 2 textures");
    assert_eq!(
        combo.accesskit_node().value().as_deref(),
        Some("Choose a type"),
        "no pick shown"
    );
    assert!(h.get_by_label("Apply to 2").accesskit_node().is_disabled());
    // Back to the nine: the first pick is gone too.
    h.state_mut().select_all_visible();
    h.run();
    assert!(h.get_by_label("Apply to 9").accesskit_node().is_disabled());
}

/// `a_bump.png` is under `textures/` (no grass context); `b_bump.png` is not (a grass context, Note FC10).
fn mixed_grass(dir: &std::path::Path) -> AppModel {
    std::fs::create_dir_all(dir.join("textures/clutter")).unwrap();
    std::fs::create_dir_all(dir.join("loose")).unwrap();
    gradient(&dir.join("textures/clutter/a_bump.png"));
    gradient(&dir.join("loose/b_bump.png"));
    gradient(&dir.join("loose/c_bump.png"));
    let mut m = opened_as_the_app(dir.to_path_buf(), dir.join("export"));
    assert!(m.wait_idle(WAIT));
    m
}

#[test]
fn the_card_offers_only_types_every_waiting_texture_is_offered() {
    use sdc_gui::model::labels::subtype_name;
    let d = tempfile::tempdir().unwrap();
    let mut m = mixed_grass(d.path());
    let (a, b) = (key_of(&m, "a_bump.png"), key_of(&m, "b_bump.png"));
    let grass = |m: &AppModel, k: &str| {
        engine::policy::grass_context(m.item(k).unwrap().job.as_ref().unwrap())
    };
    assert!(
        !grass(&m, &a) && grass(&m, &b),
        "the two files differ in grass context"
    );
    let grass_only = subtype_name(Subtype::ComplexGrass);
    // Control: two grass-context files are offered complex grass.
    let c = key_of(&m, "c_bump.png");
    m.click_item(&b, false, false);
    m.click_item(&c, true, false);
    let mut h = harness(m);
    h.run();
    h.get_by_label("Type for 2 textures").click();
    h.run();
    assert!(
        h.query_by_label(&grass_only).is_some(),
        "offered to a grass file"
    );
    // Both selected: the type is offered to one of them only, so the combo leaves it out.
    let d2 = tempfile::tempdir().unwrap();
    let mut m = mixed_grass(d2.path());
    let (a, b) = (key_of(&m, "a_bump.png"), key_of(&m, "b_bump.png"));
    m.click_item(&a, false, false);
    m.click_item(&b, true, false);
    let mut h = harness(m);
    h.run();
    h.get_by_label("Type for 2 textures").click();
    h.run();
    assert!(h.query_by_label(&grass_only).is_none(), "not offered to a");
    assert!(h.query_by_label("Height (parallax)").is_some());
    // A dispatch of it anyway (the offering is read again at click time) reaches only the texture it is offered to.
    let m = h.state_mut();
    let before = docs(m);
    m.decide_many(&[a.clone(), b.clone()], Subtype::ComplexGrass);
    let (gone, new) = changed_lines(&before.0, &docs(m).0);
    assert!(gone.is_empty(), "{gone:?}");
    assert_eq!(
        new,
        vec![
            format!("[files.\"{b}\"]"),
            "subtype = \"complex_grass\"".to_string()
        ],
        "{a} is not written"
    );
}

/// The offered types follow a grass context that changes under the same selection (backlog L77).
#[test]
fn the_offered_types_follow_a_shader_pick_under_the_same_selection() {
    let d = tempfile::tempdir().unwrap();
    let mut m = mixed_grass(d.path());
    let (a, b) = (key_of(&m, "a_bump.png"), key_of(&m, "b_bump.png"));
    m.click_item(&a, false, false);
    m.click_item(&b, true, false);
    let offered = |m: &mut AppModel| {
        m.bulk_view()
            .offered_to_all
            .contains(&Subtype::ComplexGrass)
    };
    assert!(!offered(&mut m), "premise: a is no grass file");
    // As a plan that finds no `textures` folder above the file would give it (`grass_context`).
    let item = m.items.iter_mut().find(|i| i.key == a).expect("a");
    let job = item.job.as_mut().expect("a's job");
    job.game_path = "loose/a_bump.png".into();
    m.invalidate_views();
    assert_eq!(
        m.selected_items(),
        vec![a, b],
        "premise: the same selection"
    );
    assert!(offered(&mut m));
}

#[test]
fn a_locked_texture_that_has_a_type_counts_as_a_peer() {
    let d = tempfile::tempdir().unwrap();
    let mut m = nine_waiting_with(d.path(), |c| gradient(&c.join("lock_i.png")));
    let (x1, locked) = (key_of(&m, "x1_bump.png"), key_of(&m, "lock_i.png"));
    m.set_field(&locked, "subtype", serde_json::json!("diffuse"));
    assert!(m.wait_idle(WAIT));
    let id = m.set_of_item_probe(&locked).expect("a set").id;
    m.set_slot_lock(&id, 1, true).unwrap();
    assert!(m.wait_idle(WAIT));
    assert!(sdc_gui::model::sets::locked_items(&m).contains_key(&locked));
    m.click_item(&x1, false, false);
    m.click_item(&locked, true, false);
    let mut h = harness(m);
    h.run();
    h.get_by_label("What kind is this texture?");
    h.get_by_label("1 other selected texture already has a type.");
}

#[test]
fn a_second_bulk_type_cannot_overwrite_a_held_choice() {
    let d = tempfile::tempdir().unwrap();
    let mut m = nine_waiting(d.path());
    m.select_all_visible();
    let keys = m.selected_undecided();
    let before = docs(&m);
    m.hold_plan_results = true;
    let mut h = harness(m);
    h.run();
    h.get_by_label("Type for 9 textures").click();
    h.run();
    h.get_by_label("Height (parallax)").scroll_to_me();
    h.run();
    h.get_by_label("Height (parallax)").click();
    h.run();
    h.get_by_label("Apply to 9").click();
    h.run();
    let after_one = docs(h.state());
    let (steps, generation) = (h.state().history.undo.len(), h.state().generation());
    assert_ne!(after_one, before, "click one wrote");
    assert_eq!(
        h.state().fix_off().as_deref(),
        Some("Wait for the plan to finish")
    );
    assert!(h.get_by_label("Apply to 9").accesskit_node().is_disabled());
    h.get_by_label("Apply to 9").click();
    h.run();
    h.state_mut().decide_many(&keys, Subtype::Diffuse);
    let m = h.state_mut();
    for k in &keys {
        assert_eq!(
            m.project.as_ref().unwrap().file_value(k, "subtype"),
            Some(serde_json::json!("height")),
            "{k}"
        );
    }
    assert_eq!(docs(m), after_one);
    assert_eq!((m.history.undo.len(), m.generation()), (steps, generation));
    m.hold_plan_results = false;
    for msg in m.take_held() {
        m.handle_held(msg);
    }
    assert!(m.wait_idle(WAIT));
    for k in &keys {
        let st = m.item(k).unwrap().job.as_ref().unwrap().profile.subtype;
        assert_eq!(st, Subtype::Height, "{k}");
    }
    m.undo();
    assert!(m.wait_idle(WAIT));
    assert_eq!(docs(m), before, "one Undo restores both texts");
}

/// The BC7 weighting combo of the open bulk panel, found by its row's name.
fn weighting_combo<'a>(h: &'a Harness<'static, AppModel>) -> egui_kittest::Node<'a> {
    use eframe::egui::accesskit::Role;
    let combos: Vec<_> = h
        .query_all_by_role(Role::ComboBox)
        .filter(|n| n.accesskit_node().label().as_deref() == Some("BC7 weighting"))
        .collect();
    assert_eq!(combos.len(), 1, "one BC7 weighting combo");
    combos.into_iter().next().unwrap()
}

/// E14: the bulk BC7 weighting combo offers Perceptual to the diffuse even when the normal is the active texture,
/// whose own lock used to disable the entry for everyone.
#[test]
fn perceptual_reaches_the_diffuse_with_a_normal_active() {
    use sdc_gui::model::bulk::{plan_bulk_edit, BulkOp, Change};
    use sdc_gui::model::fields::WEIGHTING;
    const NORMAL: &str = "landscape/rock01_normal.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    decide_all(&mut m);
    for k in [ROCK, NORMAL] {
        m.set_field(k, WEIGHTING, serde_json::json!("linear"));
        assert!(m.wait_idle(WAIT));
    }
    m.click_item(ROCK, false, false);
    m.click_item(NORMAL, true, false);
    assert_eq!(
        m.selection,
        Selection::Item(NORMAL.to_string()),
        "the normal is active"
    );
    let keys = vec![ROCK.to_string(), NORMAL.to_string()];
    assert!(keys.iter().all(|k| m.is_selected(k, false)));
    let plan = plan_bulk_edit(
        &m,
        &keys,
        WEIGHTING,
        &BulkOp::Set(serde_json::json!("perceptual")),
    );
    assert_eq!(plan[0], (ROCK.to_string(), Change::Write));
    assert!(matches!(plan[1].1, Change::Skip(_)), "{plan:?}");
    let weighting = |m: &AppModel, k: &str| {
        let p = m.project.as_ref().unwrap();
        (
            p.file_value(k, "encoder.perceptual"),
            p.file_value(k, WEIGHTING),
        )
    };
    let normal_before = weighting(&m, NORMAL);
    let mut h = harness(m);
    h.run();
    weighting_combo(&h).scroll_to_me();
    h.run();
    weighting_combo(&h).click();
    h.run();
    let entry = h
        .query_all_by_label_contains("Perceptual")
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Perceptual"))
        })
        .expect("the Perceptual entry");
    assert!(
        !entry.accesskit_node().is_disabled(),
        "enabled for the diffuse"
    );
    assert_eq!(
        entry.accesskit_node().label().as_deref(),
        Some("Perceptual (1 of 2)")
    );
    entry.click();
    h.run();
    assert!(h.state_mut().wait_idle(WAIT));
    h.run();
    let m = h.state();
    assert_eq!(
        m.project
            .as_ref()
            .unwrap()
            .file_value(ROCK, "encoder.perceptual"),
        Some(serde_json::json!(true))
    );
    assert_eq!(
        weighting(m, NORMAL),
        normal_before,
        "the normal is untouched"
    );
}

/// Three normals and a plain diffuse, mipmaps on, the first `selected` of them selected: the reach of each filter,
/// weighting, format and tag differs between the normals and the diffuse.
fn reach_fixture(dir: &std::path::Path, selected: usize) -> (AppModel, Vec<String>) {
    use engine::config::{GreenConvention, Subtype};
    use image::{ImageBuffer, Rgb};
    use sdc_gui::model::Answer;
    let r = dir.join("textures/landscape");
    std::fs::create_dir_all(&r).unwrap();
    for n in ["a_n.png", "b_n.png", "c_n.png"] {
        ImageBuffer::from_fn(64, 64, |_, _| Rgb([128u8, 128, 255]))
            .save(r.join(n))
            .unwrap();
    }
    ImageBuffer::from_fn(64, 64, |x, y| Rgb([(x * 4) as u8, (y * 4) as u8, 90u8]))
        .save(r.join("plain.png"))
        .unwrap();
    let settings = sdc_gui::settings::GuiSettings {
        export_folder: Some(dir.join("export")),
        ..sdc_gui::settings::GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, session());
    m.open_folder(dir.join("textures"));
    assert!(m.wait_idle(WAIT));
    choose_export(&mut m, dir.join("export"));
    let keys: Vec<String> = ["a_n", "b_n", "c_n", "plain"]
        .iter()
        .map(|n| format!("landscape/{n}.png"))
        .collect();
    for k in &keys[..3] {
        m.decide(k, Answer::Subtype(Subtype::Normal));
        m.decide(k, Answer::Green(GreenConvention::Directx));
    }
    m.decide(&keys[3], Answer::Subtype(Subtype::Diffuse));
    assert!(m.wait_idle(WAIT));
    for k in &keys {
        m.set_field(k, "mips.levels", serde_json::json!("full"));
    }
    assert!(m.wait_idle(WAIT));
    m.click_item(&keys[0], false, false);
    for k in &keys[1..selected] {
        m.click_item(k, true, false);
    }
    assert_eq!(m.bulk_view().keys.len(), selected);
    (m, keys[..selected].to_vec())
}

/// A harness 1100 px wide (the narrowest width the layout promises) and tall enough for every popup.
fn narrow_harness(mut m: AppModel) -> Harness<'static, AppModel> {
    open_texture_groups(&mut m);
    Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(eframe::egui::vec2(1100.0, 1500.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m)
}

/// Open the popup of the bulk row `row` over `selected` textures and compare every entry (text, enabled) with the
/// planner's count for each listed option. Filter, weighting and tag options are listed apart from the code under
/// test; the Format pairs come from `bulk_encodings`, which the popup draws too. Every entry stays inside the 1100 px
/// window. Returns the entries.
fn popup_entries(row: &str, selected: usize) -> Vec<(String, bool)> {
    let d = tempfile::tempdir().unwrap();
    let (m, keys) = reach_fixture(d.path(), selected);
    popup_of(row, m, keys)
}

/// [`popup_entries`] over the selection `keys` of `m`.
fn popup_of(row: &str, m: AppModel, keys: Vec<String>) -> Vec<(String, bool)> {
    use eframe::egui::accesskit::Role;
    use sdc_gui::model::bulk::{bulk_encodings, plan_bulk_edit, BulkOp, Change};
    use sdc_gui::model::fields::{WEIGHTING, WEIGHTING_OPTIONS};
    use sdc_gui::model::labels::UNORM_LABEL;
    let selected = keys.len();
    let field = match row {
        "Filter" => sdc_gui::model::fields::FILTER_FIELD.0,
        "BC7 weighting" => WEIGHTING,
        "Format" => "format",
        _ => "color.tag",
    };
    let options: Vec<(String, serde_json::Value)> = match field {
        f if f == sdc_gui::model::fields::FILTER_FIELD.0 => ["Box", "Tent", "Mitchell", "Kaiser"]
            .map(|l| (l.to_string(), serde_json::json!(l.to_lowercase())))
            .to_vec(),
        WEIGHTING => WEIGHTING_OPTIONS
            .iter()
            .map(|o| (o.1.to_string(), serde_json::json!(o.0)))
            .collect(),
        "format" => bulk_encodings(&m, &keys)
            .into_iter()
            .map(|(e, l)| (l, serde_json::json!(e)))
            .collect(),
        // The tags the engine offers with each texture's own format (srgb only where the target writes it).
        _ => {
            let mut v: Vec<(String, serde_json::Value)> = vec![];
            for k in &keys {
                let p = m.item(k).unwrap().job.as_ref().unwrap().profile.clone();
                for ((f, t), _) in sdc_gui::model::fields::encoding_options(m.target, &p) {
                    let label = match t {
                        engine::config::ColorTag::Srgb => "_SRGB",
                        engine::config::ColorTag::Unorm => UNORM_LABEL,
                        engine::config::ColorTag::NotApplicable => continue,
                    };
                    let e = (label.to_string(), serde_json::json!(t));
                    if f == p.format && !v.contains(&e) {
                        v.push(e);
                    }
                }
            }
            assert!(!v.is_empty());
            v
        }
    };
    let mut h = narrow_harness(m);
    h.run();
    let combos: Vec<_> = h
        .query_all_by_role(Role::ComboBox)
        .filter(|n| n.accesskit_node().label().as_deref() == Some(row))
        .collect();
    assert_eq!(combos.len(), 1, "{row}: one combo");
    combos[0].scroll_to_me();
    h.run();
    h.get_by_role_and_label(Role::ComboBox, row).click();
    h.run();
    let tail = format!(" of {selected})");
    let nodes: Vec<_> = h.query_all_by_label_contains(&tail).collect();
    assert!(
        nodes.iter().all(|n| n.rect().max.x <= 1100.0),
        "{row}: an entry runs past the window"
    );
    let mut shown: Vec<(String, bool)> = nodes
        .iter()
        .map(|n| {
            (
                n.accesskit_node().label().unwrap().to_string(),
                n.accesskit_node().is_disabled(),
            )
        })
        .collect();
    let mut want: Vec<(String, bool)> = options
        .iter()
        .map(|(label, v)| {
            let k = plan_bulk_edit(h.state(), &keys, field, &BulkOp::Set(v.clone()))
                .iter()
                .filter(|(_, c)| *c == Change::Write)
                .count();
            let entry = format!("{label} ({k}{tail}");
            let entry = match serde_json::from_value(v.clone()) {
                Ok(f) if field == "format" => format_option(&entry, f),
                _ => entry,
            };
            (entry, k == 0)
        })
        .collect();
    if field == "format" {
        let offer = want.iter().map(|e| e.0.clone()).collect();
        assert_eq!(options_by_bpp(&h), by_bpp(offer), "{row}");
    }
    shown.sort();
    want.sort();
    assert_eq!(shown, want, "{row}");
    shown
}

/// E14: each of the four value-dependent popups lists every option as "{option} ({k} of {n})", enabled exactly when
/// the planner (`plan_bulk_edit`) says a write reaches some texture.
#[test]
fn the_value_dependent_popups_show_every_option_with_the_planners_reach() {
    for row in ["Filter", "BC7 weighting", "Format", "DDS tag"] {
        popup_entries(row, 4);
    }
}

/// E14: an option no selected texture can take is listed, disabled, with its zero (three normals: only Box, and no
/// Perceptual).
#[test]
fn an_option_nothing_can_take_is_listed_disabled_with_zero() {
    let filter = popup_entries("Filter", 3);
    assert!(filter.contains(&("Box (3 of 3)".to_string(), false)));
    for o in ["Tent", "Mitchell", "Kaiser"] {
        assert!(
            filter.contains(&(format!("{o} (0 of 3)"), true)),
            "{o}: {filter:?}"
        );
    }
    let weighting = popup_entries("BC7 weighting", 3);
    assert!(
        weighting.contains(&("Perceptual (0 of 3)".to_string(), true)),
        "{weighting:?}"
    );
    assert!(
        weighting.contains(&("Alpha ×8 (3 of 3)".to_string(), false)),
        "{weighting:?}"
    );
}

/// E14: a PBR albedo takes _SRGB and a PBR normal UNORM: the tag popup offers both, each with its own reach.
#[test]
fn the_tag_popup_offers_both_tags_where_the_target_writes_srgb() {
    const NORMAL: &str = "landscape/rock01_normal.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.click_item(ROCK, false, false);
    m.click_item(NORMAL, true, false);
    let keys = vec![ROCK.to_string(), NORMAL.to_string()];
    let tag = popup_of("DDS tag", m, keys);
    assert!(tag.iter().any(|(l, _)| l.starts_with("_SRGB (")), "{tag:?}");
    assert!(
        tag.iter()
            .any(|(l, _)| l.starts_with("UNORM (as stored) (")),
        "{tag:?}"
    );
}

/// E14: at 1100 px the longest notes (the BC7 weighting and Format rows name every option) stay inside the window and
/// keep their whole text in their name and on hover.
#[test]
fn a_long_reach_note_stays_inside_the_panel_with_its_text_on_hover() {
    use sdc_gui::model::bulk::bulk_fields;
    let d = tempfile::tempdir().unwrap();
    let (mut m, keys) = reach_fixture(d.path(), 4);
    // The diffuse sets its own weighting, filter and format, so each of the three rows ends in a reset button.
    m.set_field(
        &keys[3],
        sdc_gui::model::fields::WEIGHTING,
        serde_json::json!("alpha2"),
    );
    m.set_field(
        &keys[3],
        sdc_gui::model::fields::FILTER_FIELD.0,
        serde_json::json!("tent"),
    );
    m.set_format(
        &keys[3],
        engine::config::Format::Bc7,
        engine::config::ColorTag::Unorm,
    );
    assert!(m.wait_idle(WAIT));
    let notes: Vec<String> = bulk_fields(&m, &keys)
        .into_iter()
        .filter(|r| ["BC7 weighting", "Format", "Filter"].contains(&r.label))
        .map(|r| r.note())
        .collect();
    assert_eq!(notes.len(), 3);
    let mut h = narrow_harness(m);
    instant_tips(&h.ctx);
    h.run();
    for note in &notes {
        h.get_by_label(note).scroll_to_me();
        h.run();
        let n = h.get_by_label(note);
        let (left, right) = (n.rect().min.x, n.rect().max.x);
        assert!(right <= 1100.0 - 8.0, "{note}: ends at {right}");
        assert!(left < right, "{note}");
        h.get_by_label(note).hover();
        h.run();
        assert!(
            h.query_all_by_label(note).count() >= 2,
            "{note}: the hover repeats it"
        );
    }
    // The reset buttons after the notes stay inside the window too.
    let resets = ["Reset BC7 weighting", "Reset Format", "Reset Filter"]
        .map(|name| h.get_by_label(name).rect().right());
    assert!(resets.iter().all(|x| *x <= 1100.0 - 8.0), "{resets:?}");
    // The longest of them does not fit its column: it is cut, not drawn at its full width. The last hover is moved
    // off the note first, or its tooltip repeats the text.
    h.get_by_label("Reset Filter").hover();
    h.run();
    let longest = notes.iter().max_by_key(|n| n.len()).unwrap();
    let r = h.get_by_label(longest).rect();
    let font = eframe::egui::TextStyle::Small.resolve(&h.ctx.global_style());
    let full = h.ctx.fonts_mut(|f| {
        f.layout_no_wrap(longest.clone(), font, eframe::egui::Color32::WHITE)
            .size()
            .x
    });
    assert!(r.width() < full - 1.0, "cut: {} of {full}", r.width());
}

/// Note RH6: the note and the ↺ after it have a column of 120 px or more, also with the centre at its floor of 360 px (a
/// 960 px window), and a note is cut only where it fills its part of that column.
#[test]
fn a_bulk_note_takes_the_free_width_of_its_row() {
    for width in [960.0, 1100.0, 1280.0, 1600.0, 2200.0] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, keys) = reach_fixture(d.path(), 4);
        for (field, v) in [
            (sdc_gui::model::fields::WEIGHTING, "alpha2"),
            (sdc_gui::model::fields::FILTER_FIELD.0, "tent"),
        ] {
            m.set_field(&keys[3], field, serde_json::json!(v));
        }
        assert!(m.wait_idle(WAIT));
        open_texture_groups(&mut m);
        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(eframe::egui::vec2(width, 1500.0))
            .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
        h.run();
        let resets =
            ["Reset BC7 weighting", "Reset Filter"].map(|name| h.get_by_label(name).rect().right());
        assert!(
            resets.iter().all(|x| *x <= width - 8.0),
            "{width}: {resets:?}"
        );
        if width == 960.0 {
            let heading = h.get_by_label("4 textures selected").rect().left();
            assert!((599.0..=601.0).contains(&heading), "guard: the floor");
        }
        let mut cut = None;
        let font = eframe::egui::TextStyle::Small.resolve(&h.ctx.global_style());
        let mut seen = 0;
        // The Green row is no grid row: its note stands after the buttons, so it has no column of 120 px.
        let green = h.get_by_label("Treat as DirectX").rect().y_range();
        for n in h.query_all_by_label_contains("applies to ") {
            let text = n.accesskit_node().value().unwrap_or_default();
            let full = h.ctx.fonts_mut(|f| {
                f.layout_no_wrap(text.clone(), font.clone(), eframe::egui::Color32::WHITE)
                    .size()
                    .x
            });
            let r = n.rect();
            assert!(
                r.left() + 120.0 <= width - 7.0 || green.contains(r.center().y),
                "{width}: {text:?} at {r:?}"
            );
            if r.width() < full - 1.0 {
                assert!(width < 1200.0, "{width}: {text:?} is cut to {r:?}");
                // The column less the gap, the ↺ and the part of a word before the "…".
                assert!(r.width() > 60.0, "{width}: {text:?} is cut to {r:?}");
                cut = Some(text.clone());
            }
            assert!(r.right() <= width - 8.0, "{width}: {text:?} ends at {r:?}");
            seen += 1;
        }
        assert!(seen >= 3, "{width}: {seen} notes");
        if width == 960.0 {
            let cut = cut.expect("a mixed row's note is cut at the floor");
            instant_tips(&h.ctx);
            h.query_all_by_label(&cut).next().unwrap().hover();
            h.run();
            assert!(h.query_all_by_label(&cut).count() >= 2, "whole on hover");
        }
    }
}

/// Note RH6: the closed Compression group says "Effort" once.
#[test]
fn a_mixed_effort_is_named_once_in_the_groups_summary() {
    use sdc_gui::model::panel_groups::PanelGroup;
    let d = tempfile::tempdir().unwrap();
    let (mut m, keys) = reach_fixture(d.path(), 2);
    let summary = |m: &mut AppModel| {
        let v = m.bulk_view();
        let (_, s) = v
            .groups
            .iter()
            .find(|(g, _)| *g == PanelGroup::Compression)
            .unwrap();
        s.text.clone()
    };
    assert!(
        summary(&mut m).contains("Effort Default"),
        "{}",
        summary(&mut m)
    );
    m.set_field(&keys[0], "encoder.effort", serde_json::json!("fast"));
    assert!(m.wait_idle(WAIT));
    let s = summary(&mut m);
    assert!(
        s.contains("Effort: mixed") && !s.contains("Effort Effort"),
        "{s}"
    );
}

/// E14: the unit of the note's wording: groups by equal reach, two at most, then "others vary".
#[test]
fn a_third_group_of_reaches_reads_others_vary() {
    use sdc_gui::model::bulk::BulkField;
    let mut f = BulkField {
        field: sdc_gui::model::fields::FILTER_FIELD.0,
        label: "Filter",
        value: Some(serde_json::json!("box")),
        applies: 4,
        edited: 0,
        skipped: vec![],
        hover: String::new(),
        total: 4,
        formats_differ: false,
        option_reach: ["A", "B", "C", "D"]
            .iter()
            .zip([4, 3, 2, 3])
            .map(|(l, k)| (l.to_string(), serde_json::json!(l), k))
            .collect(),
        floor_stop: None,
    };
    assert_eq!(f.note(), "A: 4 of 4 · B, D: 3 of 4 · others vary");
    // The widest group is never the one folded away: groups sort by reach, ties keep option order.
    let mut g = f.clone();
    g.option_reach = ["X", "Y", "Z"]
        .iter()
        .zip([1, 2, 4])
        .map(|(l, k)| (l.to_string(), serde_json::json!(l), k))
        .collect();
    assert_eq!(g.note(), "Z: 4 of 4 · Y: 2 of 4 · others vary");
    // No option reaches any texture: one plain count.
    g.option_reach.iter_mut().for_each(|o| o.2 = 0);
    assert_eq!(g.note(), "applies to 0 of 4");
    f.option_reach.truncate(2);
    f.value = None;
    assert_eq!(f.note(), "— mixed · A: 4 of 4 · B: 3 of 4");
}

/// E14: a pick that reaches some texture dispatches even though the active texture (the normal) already has that
/// value: the diffuse takes it.
#[test]
fn a_pick_dispatches_when_the_active_texture_already_has_the_value() {
    use sdc_gui::model::fields::WEIGHTING;
    const NORMAL: &str = "landscape/rock01_normal.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    decide_all(&mut m);
    m.set_field(NORMAL, WEIGHTING, serde_json::json!("linear"));
    assert!(m.wait_idle(WAIT));
    m.set_field(ROCK, WEIGHTING, serde_json::json!("alpha2"));
    assert!(m.wait_idle(WAIT));
    m.click_item(ROCK, false, false);
    m.click_item(NORMAL, true, false);
    let mut h = harness(m);
    h.run();
    weighting_combo(&h).scroll_to_me();
    h.run();
    weighting_combo(&h).click();
    h.run();
    let entry = h
        .query_all_by_label_contains("Linear")
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Linear ("))
        })
        .expect("the Linear entry");
    assert_eq!(
        entry.accesskit_node().label().as_deref(),
        Some("Linear (2 of 2)")
    );
    entry.click();
    h.run();
    assert!(h.state_mut().wait_idle(WAIT));
    let m = h.state();
    let job = m.item(ROCK).unwrap().job.clone().unwrap();
    let shown = sdc_gui::model::fields::field_view(m.target, &job, WEIGHTING).unwrap();
    assert_eq!(
        shown.value,
        serde_json::json!("linear"),
        "the diffuse took Linear"
    );
}

/// E14 (I1): while an edit is in flight the reach entries are off, as the old editor's busy gate had them.
#[test]
fn the_reach_entries_are_off_while_an_edit_is_in_flight() {
    const NORMAL: &str = "landscape/rock01_normal.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    decide_all(&mut m);
    m.click_item(ROCK, false, false);
    m.click_item(NORMAL, true, false);
    m.hold_plan_results = true;
    m.set_field(ROCK, "mips.levels", serde_json::json!(3));
    assert!(m.edit_busy(), "the edit's plan is in flight");
    let mut h = harness(m);
    h.run_steps(6);
    weighting_combo(&h).scroll_to_me();
    h.run_steps(4);
    weighting_combo(&h).click();
    h.run_steps(4);
    let entries: Vec<_> = h.query_all_by_label_contains(" of 2)").collect();
    assert!(entries.len() >= 5, "the popup is open: {}", entries.len());
    assert!(
        entries.iter().all(|n| n.accesskit_node().is_disabled()),
        "every entry is off while busy"
    );
}

/// E14: an `sdc.toml` the app cannot read is read-only for it, and the reach entries are off: the panel greys every
/// row under its amber reason, so the combo does not open and a click writes nothing (the setup of
/// `a_stale_bulk_type_choice_writes_nothing`).
#[test]
fn the_reach_entries_are_off_while_sdc_toml_is_read_only() {
    const NORMAL: &str = "landscape/rock01_normal.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    decide_all(&mut m);
    m.save().unwrap();
    std::fs::write(m.root.clone().unwrap().join("sdc.toml"), "[[[ not toml").unwrap();
    m.reload_documents();
    assert!(m.wait_idle(WAIT));
    let why = m
        .toml_read_only_reason()
        .expect("premise: the file is read-only for the app");
    m.click_item(ROCK, false, false);
    m.click_item(NORMAL, true, false);
    let before = docs(&m);
    let mut h = harness(m);
    h.run();
    assert!(
        h.query_all_by_label(&why).next().is_some(),
        "the reason is shown"
    );
    weighting_combo(&h).scroll_to_me();
    h.run();
    assert!(
        weighting_combo(&h).accesskit_node().is_disabled(),
        "premise: the row is drawn, and off"
    );
    weighting_combo(&h).click();
    h.run();
    assert_eq!(
        h.query_all_by_label_contains(" of 2)").count(),
        0,
        "no entry can be picked"
    );
    assert_eq!(docs(h.state()), before);
}

/// E14: while an edit is in flight, an entry no selected texture can take keeps its own reason (waiting would not turn
/// it on), and an entry that reaches some texture says to wait.
#[test]
fn a_zero_reach_entry_keeps_its_reason_while_an_edit_is_in_flight() {
    use eframe::egui::accesskit::Role;
    let d = tempfile::tempdir().unwrap();
    let (mut m, keys) = reach_fixture(d.path(), 3);
    m.hold_plan_results = true;
    m.set_field(&keys[0], "mips.levels", serde_json::json!(3));
    assert!(m.edit_busy(), "premise: the edit's plan is in flight");
    let mut h = narrow_harness(m);
    instant_tips(&h.ctx);
    h.run_steps(6);
    h.get_by_role_and_label(Role::ComboBox, "Filter")
        .scroll_to_me();
    h.run_steps(4);
    h.get_by_role_and_label(Role::ComboBox, "Filter").click();
    h.run_steps(4);
    for (entry, why) in [
        (
            "Tent (0 of 3)",
            "None of the selected textures can take this",
        ),
        ("Box (3 of 3)", "Wait for the plan to finish"),
    ] {
        assert!(
            h.get_by_label(entry).accesskit_node().is_disabled(),
            "{entry} is off"
        );
        h.get_by_label(entry).hover();
        h.run_steps(4);
        assert!(h.query_by_label(why).is_some(), "{entry}: {why}");
    }
}

/// Note RB5: over several textures the Filter list counts the ones each filter reaches, so the row's help says that,
/// not the one-texture sentence.
#[test]
fn the_bulk_filter_help_speaks_of_the_selected_textures() {
    use eframe::egui::accesskit::Role;
    let d = tempfile::tempdir().unwrap();
    let (m, _) = reach_fixture(d.path(), 3);
    let mut h = narrow_harness(m);
    instant_tips(&h.ctx);
    h.run_steps(6);
    h.get_by_role_and_label(Role::ComboBox, "Filter")
        .scroll_to_me();
    h.run_steps(4);
    h.get_by_role_and_label(Role::Label, "Help: Filter").hover();
    h.run_steps(4);
    let help = "How each smaller mipmap is averaged. Box is the default. Kaiser keeps more detail. Each filter shows how many of the selected textures it applies to.";
    assert!(h.query_by_label(help).is_some(), "the row's help");
}

/// E14 (M5): a texture filling a locked slot is not reached, and the count says so as the planner does.
#[test]
fn a_slot_locked_member_is_left_out_of_the_reach() {
    const NORMAL: &str = "landscape/rock01_normal.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.set_slot_lock("landscape/rock01", 1, true).unwrap();
    assert!(m.wait_idle(WAIT));
    m.click_item(ROCK, false, false);
    m.click_item(NORMAL, true, false);
    let keys = vec![ROCK.to_string(), NORMAL.to_string()];
    // popup_of compares every entry with `plan_bulk_edit`, which skips the locked slot's texture.
    let filter = popup_of("Filter", m, keys);
    assert!(
        filter.contains(&("Box (1 of 2)".to_string(), false)),
        "{filter:?}"
    );
}

/// `harness` with instant tooltips, so a hover shows its text on the next frame.
fn hover_harness(model: AppModel) -> Harness<'static, AppModel> {
    let h = harness(model);
    instant_tips(&h.ctx);
    h
}

/// The tile of `key`: its exact file name outside the Sets column (a "packed into ..." badge never matches exactly).
fn tile<'a>(h: &'a Harness<'static, AppModel>, key: &str) -> egui_kittest::Node<'a> {
    let name: &'a str = &h.state().items.iter().find(|i| i.key == key).unwrap().name;
    let mut found: Vec<_> = h
        .query_all_by_label(name)
        .filter(|n| !in_sets_column(h, n.rect()))
        .collect();
    assert_eq!(found.len(), 1, "one tile named {name}");
    found.remove(0)
}

/// Pins today's behaviour (AG48/CD14, ruling 3d-R5): Ctrl+A keeps a packed tile. It passes before the hover change.
#[test]
fn ctrl_a_includes_packed_tiles() {
    use sdc_gui::model::items::ItemKind;
    let d = tempfile::tempdir().unwrap();
    let mut h = hover_harness(opened(d.path()));
    h.run();
    let packed = h
        .state()
        .items
        .iter()
        .find(|i| i.kind == ItemKind::Packed)
        .unwrap()
        .key
        .clone();
    tile(&h, &packed).click();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    let selected = h.state().selected_items();
    assert!(selected.contains(&packed) && selected.len() > 1);
    assert!(selected
        .iter()
        .all(|k| h.state().item(k).unwrap().helper.is_none()));
}

#[test]
fn a_packed_tile_says_what_it_is_made_from() {
    use sdc_gui::model::items::ItemKind;
    let d = tempfile::tempdir().unwrap();
    let mut h = hover_harness(opened(d.path()));
    h.run();
    let key = h
        .state()
        .items
        .iter()
        .find(|i| i.kind == ItemKind::Packed)
        .unwrap()
        .key
        .clone();
    // Rulings 3d-F-9 and 3d-F-9b: the tile's node carries its key, status and warnings, never the pack lines, which
    // stay on hover (and on helper rows). The node is looked up in the Textures column, and exactly one must match,
    // so the checks below can't pass on no node (ruling 3d-F-11).
    let column =
        sdc_gui::ui::panel_ids::panel_rect(&h.ctx, "textures").expect("the Textures column");
    let nodes: Vec<_> = h
        .query_all(egui_kittest::kittest::by().predicate(|n| {
            n.description().is_some() && n.label().is_some_and(|l| l.starts_with(key.as_str()))
        }))
        .filter(|n| column.contains_rect(n.rect()))
        .collect();
    assert_eq!(
        nodes.len(),
        1,
        "the {key} tile's node in the Textures column"
    );
    let name = nodes[0].accesskit_node().label().unwrap_or_default();
    assert!(!name.contains("Packed output, made from"), "{name:?}");
    assert!(!name.contains("Bulk edits"), "{name:?}");
    tile(&h, &key).hover();
    h.run();
    h.run();
    // Only the drawn tooltip counts here.
    assert_eq!(
        shown_containing(
            &h,
            "Packed output, made from rock01_ao.png and rock01_roughness.png. Bulk edits change unlocked settings on this output."
        )
        .len(),
        1
    );
}

/// The drawn helper row named by `name`: the Button outside the Sets column.
fn helper_row_of<'a>(h: &'a Harness<'static, AppModel>, name: &'a str) -> egui_kittest::Node<'a> {
    h.query_all_by_label_contains(name)
        .find(|n| {
            n.accesskit_node().role() == eframe::egui::accesskit::Role::Button
                && n.accesskit_node()
                    .label()
                    .is_some_and(|l| l.starts_with("Helper "))
                && !in_sets_column(h, n.rect())
        })
        .expect("the drawn helper row")
}

/// The target label ("→ ..." on the right) drawn in the helper row of `name`: the hover the pack lines live on.
fn target_label_of<'a>(h: &'a Harness<'static, AppModel>, name: &'a str) -> egui_kittest::Node<'a> {
    let row = helper_row_of(h, name).rect();
    ["→", "used by", "not used"]
        .into_iter()
        .flat_map(|w| h.query_all_by_label_contains(w))
        .find(|n| row.contains(n.rect().center()))
        .unwrap_or_else(|| {
            let all: Vec<_> = h
                .query_all_by_label_contains("")
                .map(|n| (n.accesskit_node().label().unwrap_or_default(), n.rect()))
                .collect();
            panic!("no target label in {row:?}: {all:?}")
        })
}

#[test]
fn a_packed_source_says_what_changing_it_changes() {
    let d = tempfile::tempdir().unwrap();
    let mut h = hover_harness(opened(d.path()));
    h.run();
    let src = "landscape/rock01_roughness.png";
    let helper = h.state().item(src).unwrap();
    assert!(helper.helper.is_some(), "exercise the helper row");
    let name = helper.name.clone();
    h.state_mut().filter.hide_helpers = false;
    h.run();
    helper_row_of(&h, &name).scroll_to_me();
    h.run();
    target_label_of(&h, &name).hover();
    h.run();
    assert!(h
        .query_by_label_contains("changing this file changes landscape/rock01_rmaos.dds.")
        .is_some());
    assert!(h
        .query_by_label_contains(
            "Bulk edits skip this source because it has no settings of its own."
        )
        .is_some());
    // Ruling 3d-T19-1: the row's AccessKit description holds the lines; its name does not.
    let row = helper_row_of(&h, &name);
    let node = row.accesskit_node();
    assert!(node
        .description()
        .is_some_and(|d| d.contains("changing this file changes landscape/rock01_rmaos.dds.")));
    assert!(!node
        .label()
        .unwrap_or_default()
        .contains("changing this file"));
}

/// A source feeding two packs lists both outputs once each; each output lists just its own sources.
#[test]
fn a_shared_source_lists_every_output_it_feeds() {
    use sdc_gui::model::sets::{DropChoice, DropOutcome};
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    for f in ["a/rock.png", "a/rock_roughness.png", "c/slab.png"] {
        let p = root.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        if f.contains('_') {
            image::ImageBuffer::from_fn(64, 64, |x, y| image::Luma([(x * 3 + y) as u8]))
                .save(p)
                .unwrap();
        } else {
            image::ImageBuffer::from_fn(64, 64, |x, y| {
                image::Rgb([(x * 4) as u8, (y * 4) as u8, 90u8])
            })
            .save(p)
            .unwrap();
        }
    }
    let mut m = opened_as_the_app(root, d.path().join("export"));
    let rough = "a/rock_roughness.png";
    assert_eq!(
        m.drop_choice(rough, "c/slab", DropChoice::Share),
        DropOutcome::Joined
    );
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    let tip = |k: &str| sdc_gui::ui::columns::tile_tooltip(&m, m.item(k).unwrap(), false);
    let outs: Vec<String> = ["a/rock_rmaos", "c/slab_rmaos"].map(tip).into();
    // rock's own roughness makes its diffuse `pbr_albedo`; slab's diffuse stays a diffuse, a PBR pick with no
    // `pbr_albedo` (Note HL5). Both write under `textures\pbr\` (Note RL).
    let pbr_owner = |id: &str| {
        let views = sdc_gui::model::sets::views(&m);
        let v = views.iter().find(|v| v.id == id).unwrap();
        (v.pbr, v.json)
    };
    assert_eq!(
        pbr_owner("a/rock"),
        (true, true),
        "premise: rock owns its prefix"
    );
    assert_eq!(
        pbr_owner("c/slab"),
        (false, true),
        "premise: slab is a JSON set only"
    );
    // The source is a helper: the hover drawn on its row's target label lists both outputs, once each.
    let mut h = hover_harness(m);
    h.run();
    h.state_mut().filter.hide_helpers = false;
    h.run();
    let name = h.state().item(rough).unwrap().name.clone();
    helper_row_of(&h, &name).scroll_to_me();
    h.run();
    target_label_of(&h, &name).hover();
    h.run();
    h.run();
    let node = h
        .query_by_label_contains("changing this file changes")
        .expect("the helper's hover");
    // A tooltip's text is the Label's value.
    let src = node.accesskit_node().value().unwrap_or_default();
    assert_eq!(
        src.matches("changing this file changes").count(),
        2,
        "{src}"
    );
    assert!(
        src.contains(
            "Packed into pbr/a/rock_rmaos.dds: changing this file changes pbr/a/rock_rmaos.dds."
        ),
        "{src}"
    );
    assert!(
        src.contains(
            "Packed into pbr/c/slab_rmaos.dds: changing this file changes pbr/c/slab_rmaos.dds."
        ),
        "{src}"
    );
    assert!(src.contains("Bulk edits skip this source"), "{src}");
    for t in outs {
        assert!(
            t.contains("Packed output, made from rock_roughness.png. Bulk edits"),
            "{t}"
        );
    }
}

/// Preservation (passes before and after the hover change, a pin and not a RED): a packed output takes its own
/// unlocked field on its own key; the consumed source with no job is skipped.
#[test]
fn a_packed_output_writes_its_own_mip_levels() {
    use sdc_gui::model::bulk::{plan_bulk_edit, BulkOp, Change, NO_SETTINGS};
    use sdc_gui::model::items::ItemKind;
    use sdc_gui::project::ProjectDoc;
    use serde_json::json;

    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let packed = "landscape/rock01_rmaos";
    let src = "landscape/rock01_roughness.png";
    let out = m.item(packed).unwrap();
    assert_eq!(out.kind, ItemKind::Packed);
    assert!(out.job.is_some() && m.item(src).unwrap().job.is_none());
    let field = "mips.levels";
    let doc = m.project.as_ref().unwrap();
    assert_eq!(doc.file_value(packed, field), None);
    assert_eq!(doc.file_value(src, field), None);
    let keys = [packed.to_owned(), src.to_owned()];
    let op = BulkOp::Set(json!("none"));
    assert_eq!(
        plan_bulk_edit(&m, &keys, field, &op),
        vec![
            (packed.to_owned(), Change::Write),
            (src.to_owned(), Change::Skip(NO_SETTINGS.into()))
        ]
    );
    m.apply_bulk_edit(&keys, field, op);
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.save().unwrap();
    let root = m.root.as_ref().unwrap();
    assert!(root.join("sdc.toml").is_file());
    let saved = ProjectDoc::open(root);
    assert_eq!(saved.file_value(packed, field), Some(json!("none")));
    assert_eq!(saved.file_value(src, field), None);
}

/// Note FB3 (G-H07): Apply writes the keys it was given that are still selected and ask for a type, once each, whatever
/// the order the card sent them in: a repeated key, a key that is not selected and a reversed list change nothing in
/// what is written or in the step's one plan.
#[test]
fn apply_to_undecided_takes_each_selected_key_once_in_the_order_given() {
    let write = |ask: &dyn Fn(&[String]) -> Vec<String>| {
        let d = tempfile::tempdir().unwrap();
        let mut m = nine_waiting(d.path());
        m.select_all_visible();
        let keys = m.selected_undecided();
        assert_eq!(keys.len(), 9);
        let ask = ask(&keys);
        let steps = m.history.undo.len();
        m.decide_many(&ask, Subtype::Height);
        assert_eq!(m.history.undo.len(), steps + 1, "one undo step");
        assert!(m.wait_idle(WAIT));
        (docs(&m).0, m.selected_undecided().len())
    };
    let clean = write(&|k| vec![k[8].clone(), k[2].clone(), k[0].clone()]);
    let messy = write(&|k| {
        vec![
            k[8].clone(),
            k[2].clone(),
            k[8].clone(),
            "no/such.png".to_string(),
            k[0].clone(),
            k[2].clone(),
        ]
    });
    assert_eq!(clean.1, 6, "three of nine were decided");
    // The writes follow the order the card sent (x9, x3, x1), not the alphabet or the selection's order.
    let at = |name: &str| {
        clean
            .0
            .find(name)
            .unwrap_or_else(|| panic!("{name} not written: {}", clean.0))
    };
    assert!(
        at("x9_bump") < at("x3_bump") && at("x3_bump") < at("x1_bump"),
        "{}",
        clean.0
    );
    assert_eq!(messy, clean);
}

/// Note FB3 (G-H11): the type picked in the bulk card belongs to the selection it was made for. It stays through a plan
/// that rebuilds the same keys, and is gone (Apply off) once another set of textures is selected.
#[test]
fn the_bulk_type_pick_follows_its_selection_not_the_view_that_shows_it() {
    let d = tempfile::tempdir().unwrap();
    let mut m = nine_waiting(d.path());
    m.select_all_visible();
    let mut h = harness(m);
    h.run();
    h.get_by_label("Type for 9 textures").click();
    h.run();
    h.get_by_label("Height (parallax)").scroll_to_me();
    h.run();
    h.get_by_label("Height (parallax)").click();
    h.run();
    assert!(!h.get_by_label("Apply to 9").accesskit_node().is_disabled());
    h.state_mut().replan();
    assert!(h.state_mut().wait_idle(WAIT));
    h.run();
    assert!(
        !h.get_by_label("Apply to 9").accesskit_node().is_disabled(),
        "the same nine textures keep their pick through a plan"
    );
    let keys = h.state().selected_undecided();
    let (first, rest) = keys.split_first().unwrap();
    h.state_mut().click_item(first, false, false);
    for k in &rest[..2] {
        h.state_mut().click_item(k, true, false);
    }
    h.run();
    assert!(
        h.get_by_label("Apply to 3").accesskit_node().is_disabled(),
        "three other textures start without a pick"
    );
}

/// Note PM (G-H11): a pick made in one project is not carried into another that has textures of the same names.
#[test]
fn a_bulk_type_pick_does_not_follow_the_selection_into_another_folder() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut m = nine_waiting(a.path());
    let other = b.path().join("textures/clutter");
    std::fs::create_dir_all(&other).unwrap();
    for i in 1..=9 {
        gradient(&other.join(format!("x{i}_bump.png")));
    }
    m.select_all_visible();
    let mut h = harness(m);
    h.run();
    h.get_by_label("Type for 9 textures").click();
    h.run();
    h.get_by_label("Height (parallax)").scroll_to_me();
    h.run();
    h.get_by_label("Height (parallax)").click();
    h.run();
    assert!(!h.get_by_label("Apply to 9").accesskit_node().is_disabled());
    h.state_mut().open_folder(b.path().join("textures"));
    assert!(h.state_mut().wait_idle(WAIT));
    h.run();
    h.state_mut().select_all_visible();
    h.run();
    let keys = h.state().selected_undecided();
    assert_eq!(keys.len(), 9, "{keys:?}");
    assert!(
        h.get_by_label("Apply to 9").accesskit_node().is_disabled(),
        "the pick from the first folder is still there"
    );
    assert_eq!(
        h.get_by_label("Type for 9 textures").value().as_deref(),
        Some("Choose a type")
    );
}

/// Note FC10 (G-H11): the type offered to every selected texture is kept with the cached view, which a changed target
/// rebuilds: a pick the new target does not offer shows no pick and leaves Apply off.
#[test]
fn a_bulk_type_pick_goes_when_the_target_stops_offering_it() {
    use engine::policy::offered_for;
    let d = tempfile::tempdir().unwrap();
    let mut m = nine_waiting(d.path());
    let from = m.target;
    let (st, to) = Subtype::ALL
        .iter()
        .find_map(|&st| {
            [engine::config::Target::Cs, engine::config::Target::Vanilla]
                .iter()
                .find(|&&t| offered_for(from, st, false) && !offered_for(t, st, false))
                .map(|&t| (st, t))
        })
        .expect("a type one target offers and another does not");
    m.select_all_visible();
    let mut h = harness(m);
    h.run();
    let label = sdc_gui::ui::settings_panel::subtype_label(st);
    h.get_by_label("Type for 9 textures").click();
    h.run();
    h.get_by_label(&label).scroll_to_me();
    h.run();
    h.get_by_label(&label).click();
    h.run();
    assert!(!h.get_by_label("Apply to 9").accesskit_node().is_disabled());
    h.state_mut().set_target(to);
    assert!(h.state_mut().wait_idle(WAIT));
    h.run();
    assert!(
        h.get_by_label("Apply to 9").accesskit_node().is_disabled(),
        "{label} is not offered under {to:?}, but the pick stayed"
    );
}

/// Note HF1 (G-H18): a selected set whose files all go to no set loses its card, so it leaves the set selection too.
#[test]
fn a_selected_set_whose_files_go_to_no_set_leaves_the_set_selection() {
    let d = tempfile::tempdir().unwrap();
    let mut m = nine_waiting_with(d.path(), |c| gradient(&c.join("keep2.png")));
    let (keep, keep2) = (key_of(&m, "keep.png"), key_of(&m, "keep2.png"));
    m.set_field(&keep2, "subtype", serde_json::json!("diffuse"));
    assert!(m.wait_idle(WAIT));
    let sets: Vec<String> = [&keep, &keep2]
        .iter()
        .map(|k| m.set_of_item_probe(k).expect("a set").key)
        .collect();
    m.click_set(&sets[0], false, false);
    m.click_set(&sets[1], true, false);
    let id = m.set_of_item_probe(&keep2).unwrap().id;
    assert!(m.delete_set(&id), "{id}");
    assert!(m.wait_idle(WAIT));
    assert_eq!(m.selected_sets(), sets[..1].to_vec());
}

/// Note PM (G-H11): a pick abandoned when the selection was cleared does not come back with the same textures selected
/// again; the same selection kept through a plan (the replan test above) keeps it.
#[test]
fn a_bulk_type_pick_does_not_come_back_after_the_selection_was_cleared() {
    let d = tempfile::tempdir().unwrap();
    let mut m = nine_waiting(d.path());
    m.select_all_visible();
    let mut h = harness(m);
    h.run();
    h.get_by_label("Type for 9 textures").click();
    h.run();
    h.get_by_label("Height (parallax)").scroll_to_me();
    h.run();
    h.get_by_label("Height (parallax)").click();
    h.run();
    assert!(!h.get_by_label("Apply to 9").accesskit_node().is_disabled());
    h.state_mut().clear_selection();
    h.run();
    h.state_mut().select_all_visible();
    h.run();
    assert!(
        h.get_by_label("Apply to 9").accesskit_node().is_disabled(),
        "the abandoned pick came back"
    );
    assert_eq!(
        h.get_by_label("Type for 9 textures").value().as_deref(),
        Some("Choose a type")
    );
}

/// A cubemap and `x.png`, whose entry in `sdc.toml` takes no edit, both selected.
fn a_cube_and_a_file_with_no_table(dir: &std::path::Path) -> AppModel {
    image::RgbImage::from_pixel(384, 64, image::Rgb([90, 90, 90]))
        .save(dir.join("cube.png"))
        .unwrap();
    let toml = "[files]\n\"x.png\" = \"bad\"\n[files.\"cube.png\"]\nsubtype = \"cubemap\"\n";
    let mut m = flat_fixture(dir, &["x.png"], toml);
    m.click_item("cube.png", false, false);
    m.click_item("x.png", true, false);
    m
}

/// The bulk Resize note counts only the textures Resize writes (backlog L26).
#[test]
fn the_resize_note_counts_only_what_resize_writes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = a_cube_and_a_file_with_no_table(d.path());
    let view = m.bulk_view();
    let resize = view.rows.iter().find(|r| r.field == "resize").unwrap();
    assert_eq!((resize.applies, resize.total), (1, 2), "premise");
    let size = view.groups.iter().find(|g| g.0.title() == "Size").unwrap();
    let said = format!("{} {:?}", size.1.text, size.1.hover);
    assert!(said.contains("no effect on a cubemap"), "{said}");
}

/// The bulk Texture type list says how many textures a type reaches where a packing recipe can't follow it, on that
/// type alone, asked once per opening (backlog L48).
#[test]
fn custom_mode_bulk_omits_complex_grass() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    std::fs::write(
        d.path().join("Trial.toml"),
        include_str!("../../../targets/classic-skyrim.toml"),
    )
    .unwrap();
    m.targets_dir = Some(d.path().into());
    m.set_target_id("trial".parse().unwrap());
    idle_long(&mut m);
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    let mut h = harness(m);
    h.run();
    h.get_by_role_and_label(eframe::egui::accesskit::Role::ComboBox, "Texture type")
        .click();
    h.run_steps(4);
    let name = sdc_gui::ui::settings_panel::subtype_label;
    h.get_by_label(&name(Subtype::Glow));
    assert!(h
        .query_by_label_contains(&name(Subtype::ComplexGrass))
        .is_none());
    h.key_press(eframe::egui::Key::Escape);
    h.run_steps(4);
    h.state_mut().set_target_id("Lost".parse().unwrap());
    idle_long(h.state_mut());
    h.state_mut().dialog = None;
    h.run_steps(4);
    h.get_by_role_and_label(eframe::egui::accesskit::Role::ComboBox, "Texture type")
        .click();
    h.run_steps(4);
    assert!(h.query_by_label(&name(Subtype::Glow)).is_none());
}

#[test]
fn the_type_list_counts_the_textures_that_refuse_a_type() {
    use eframe::egui::accesskit::Role;
    let d = tempfile::tempdir().unwrap();
    // `iron`'s recipe has text that can't be used, so its `_rmaos` can't become the `_rfaos` a skin albedo asks for.
    let recipe = "[files.\"pbr/iron_rmaos\"]\npacking.recipe = 5\n";
    let mut m = crate::packed_tables::project(d.path(), recipe);
    m.click_item("pbr/rock.png", false, false);
    m.click_item("pbr/iron.png", true, false);
    let mut h = harness(m);
    h.run();
    let before = h.state().bulk_counts().3;
    h.get_by_role_and_label(Role::ComboBox, "Texture type")
        .click();
    h.run_steps(4);
    let name = sdc_gui::ui::settings_panel::subtype_label;
    h.get_by_label(&format!("{} (1 of 2)", name(Subtype::SkinAlbedo)));
    // Both take this one, so its entry has no count.
    h.get_by_label(&name(Subtype::Glow));
    assert_eq!(h.state().bulk_counts().3 - before, 1);
}

/// A type no selected texture can take is off in the list (backlog L48).
#[test]
fn a_type_that_no_texture_takes_is_off_in_the_list() {
    use eframe::egui::accesskit::Role;
    let d = tempfile::tempdir().unwrap();
    let recipes = "[files.\"pbr/iron_rmaos\"]\npacking.recipe = 5\n[files.\"pbr/rock_rmaos\"]\npacking.recipe = 5\n";
    let mut m = crate::packed_tables::project(d.path(), recipes);
    m.click_item("pbr/rock.png", false, false);
    m.click_item("pbr/iron.png", true, false);
    let mut h = harness(m);
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "Texture type")
        .click();
    h.run_steps(4);
    let name = sdc_gui::ui::settings_panel::subtype_label;
    let none = format!("{} (0 of 2)", name(Subtype::SkinAlbedo));
    let entry = h.get_by_label(&none);
    assert!(entry.accesskit_node().is_disabled());
    assert!(!h
        .get_by_label(&name(Subtype::Glow))
        .accesskit_node()
        .is_disabled());
}

/// Backlog D34: `12 8` in the mixed **Threshold** box is no number, not 128 for every selected texture.
#[test]
fn a_blank_inside_a_mixed_threshold_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    for k in [ROCK, LEAF] {
        m.set_field(k, "alpha.policy", serde_json::json!("cutout"));
    }
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.set_field(ROCK, "alpha.threshold", serde_json::json!(100));
    m.set_field(LEAF, "alpha.threshold", serde_json::json!(200));
    assert!(m.wait_idle(std::time::Duration::from_secs(60)));
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    let before = m.bulk_view().rows.clone();
    let mut h = harness(m);
    h.run();
    let at = h.query_all_by_value("— mixed").next().unwrap().rect();
    h.query_all_by_role(eframe::egui::accesskit::Role::SpinButton)
        .find(|n| (n.rect().center().y - at.center().y).abs() < 4.0)
        .expect("the slider's box")
        .focus();
    h.run_steps(4);
    h.event(eframe::egui::Event::Text("12 8".into()));
    h.run_steps(4);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(h.state_mut().wait_idle(std::time::Duration::from_secs(60)));
    assert_eq!(h.state_mut().bulk_view().rows, before);
}

#[test]
fn the_undecided_card_follows_a_failed_mode_switch() {
    use engine::config::Target;
    let picks = [Target::Vanilla, Target::Cs].map(|to| {
        let d = tempfile::tempdir().unwrap();
        let mut m = nine_waiting(d.path());
        if to == Target::Cs {
            m.set_target(Target::Vanilla);
            assert!(m.wait_idle(WAIT));
        }
        assert_ne!(m.target, to);
        m.select_all_visible();
        m.hold_plan_results = true;
        m.set_target(to);
        crate::sets_model::fail_the_plan(&mut m);
        let st = Subtype::PbrAlbedo;
        let view = m.bulk_view();
        let mut h = harness(m);
        h.run();
        h.get_by_label("Type for 9 textures").click();
        h.run();
        let listed = h
            .query_by_label(&sdc_gui::ui::settings_panel::subtype_label(st))
            .is_some();
        let keys = &view.undecided.0;
        let m = h.state_mut();
        m.decide_many(keys, st);
        let written = keys
            .iter()
            .filter(|k| {
                m.project.as_ref().unwrap().file_value(k, "subtype") == Some(serde_json::json!(st))
            })
            .count();
        (view.offered_to_all.contains(&st), listed, written)
    });
    assert_eq!(picks, [(false, false, 0), (true, true, 9)]);
}

#[test]
fn bulk_slot_names_follow_a_failed_mode_switch() {
    use eframe::egui::accesskit::Role;
    use engine::config::Target;
    let d = tempfile::tempdir().unwrap();
    let mut m = textures_fixture(d.path(), &["a.png", "b.png"],
        "[defaults]\nresize = \"half\"\nresize_floor = 4\nresize_relative_to = \"slot6\"\n[files.\"a.png\"]\nsubtype = \"pbr_albedo\"\n[files.\"b.png\"]\nsubtype = \"pbr_albedo\"\n");
    m.select_all_visible();
    assert_eq!(m.target, Target::Cs);
    m.hold_plan_results = true;
    m.set_target(Target::Vanilla);
    crate::sets_model::fail_the_plan(&mut m);
    let view = m.bulk_view();
    let size = view.groups.iter().find(|g| g.0.title() == "Size").unwrap();
    let slot = "Slot 6 · Env mask";
    assert!(size.1.text.contains(slot), "{}", size.1.text);
    let mut h = harness(m);
    h.run();
    h.get_by_label("Relative to").scroll_to_me();
    h.run();
    let y = h.get_by_label("Relative to").rect().center().y;
    let combo = h
        .query_all_by_role(Role::ComboBox)
        .find(|n| n.rect().min.y <= y && y <= n.rect().max.y)
        .unwrap();
    combo.click();
    h.run();
    assert!(
        h.query_by_label(slot).is_some(),
        "RMAOS offered: {}",
        h.query_by_label("Slot 6 · RMAOS").is_some()
    );
}
