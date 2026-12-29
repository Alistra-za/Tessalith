//! Note JI5: the diffuse slot row's alpha type is a dropdown (the texture panel's alpha meanings) with a Confirm
//! button while the type is only the engine's proposal; the Opaque checkbox is gone.
use crate::support;
use eframe::egui::{self, accesskit::Role};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::look::Combo036 as _;
use sdc_gui::model::code_text::alpha_label;
use sdc_gui::model::AppModel;
use serde_json::json;
use std::time::Duration;
use support::*;

const ROCK: &str = "landscape/rock01.png";
const LEAF: &str = "landscape/leaf.png";

fn harness(m: AppModel) -> Harness<'static, AppModel> {
    harness_at(m, 1400.0)
}

fn harness_at(m: AppModel, w: f32) -> Harness<'static, AppModel> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(w, 1200.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h
}

fn select(m: &mut AppModel, id_end: &str) {
    let key = m
        .sets
        .iter()
        .find(|s| s.key.ends_with(id_end))
        .unwrap_or_else(|| panic!("a set ending {id_end}"))
        .key
        .clone();
    m.select_set(&key);
}

/// PBR set selected, rock01's diffuse decided (no alpha question).
fn rock(dir: &std::path::Path) -> AppModel {
    let mut m = pbr_opened_plain(dir);
    select(&mut m, "landscape/rock01");
    m
}

/// leaf.png decided Diffuse with no alpha answer: it proposes one, and its set is selected.
fn leaf(dir: &std::path::Path) -> AppModel {
    let mut m = opened(dir);
    m.decide(
        LEAF,
        sdc_gui::model::Answer::Subtype(engine::config::Subtype::Diffuse),
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(sdc_gui::model::items::alpha_asked(m.item(LEAF).unwrap()).is_some());
    select(&mut m, "landscape/leaf");
    m
}

fn slot_combo<'a>(h: &'a Harness<'static, AppModel>) -> egui_kittest::Node<'a> {
    let mut all: Vec<_> = h
        .query_all_by_role(Role::ComboBox)
        .filter(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Slot alpha type: "))
        })
        .collect();
    assert_eq!(all.len(), 1, "one slot alpha combo");
    all.remove(0)
}

fn own(m: &AppModel, key: &str) -> Option<serde_json::Value> {
    m.project.as_ref().unwrap().file_value(key, "alpha.policy")
}

#[test]
fn the_slot_row_shows_the_resolved_alpha() {
    let d = tempfile::tempdir().unwrap();
    let m = rock(d.path());
    let want = alpha_label(
        m.item(ROCK)
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .profile
            .alpha
            .policy,
    );
    let mut h = harness(m);
    h.run();
    let name = slot_combo(&h).accesskit_node().label().unwrap();
    assert_eq!(name, format!("Slot alpha type: {want}"));
    assert_eq!(own(h.state(), ROCK), None);
    assert!(h.query_by_label("Opaque").is_none(), "the checkbox is gone");
}

#[test]
fn a_slot_pick_writes_the_policy_in_one_step() {
    let d = tempfile::tempdir().unwrap();
    let m = rock(d.path());
    let shown = alpha_label(
        m.item(ROCK)
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .profile
            .alpha
            .policy,
    );
    // Pick an entry other than the shown one.
    let entry = if shown == "Remove" {
        "Cutout"
    } else {
        "Remove"
    };
    let want = if entry == "Remove" {
        "remove"
    } else {
        "cutout"
    };
    let mut h = harness(m);
    h.run();
    h.get_by_label(&format!("Slot alpha type: {shown}")).click();
    h.run();
    h.get_by_label(entry).click();
    h.run();
    assert_eq!(own(h.state(), ROCK), Some(json!(want)));
    assert_eq!(h.state().undo_label(), Some("Alpha"));
    h.state_mut().undo();
    assert_eq!(own(h.state(), ROCK), None);
}

#[test]
fn picking_the_shown_alpha_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let m = rock(d.path());
    let shown = alpha_label(
        m.item(ROCK)
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .profile
            .alpha
            .policy,
    );
    let mut h = harness(m);
    h.run();
    let pushes = h.state().history.pushes;
    h.get_by_label(&format!("Slot alpha type: {shown}")).click();
    h.run();
    h.get_by_label(shown).click();
    h.run();
    assert_eq!(own(h.state(), ROCK), None);
    assert_eq!(h.state().history.pushes, pushes);
}

#[test]
fn confirm_shows_only_while_undecided() {
    let d = tempfile::tempdir().unwrap();
    let m = leaf(d.path());
    let proposal = sdc_gui::model::items::alpha_asked(m.item(LEAF).unwrap()).unwrap();
    let mut h = harness(m);
    h.run();
    assert_eq!(
        slot_combo(&h).accesskit_node().label().unwrap(),
        format!("Slot alpha type: {}", alpha_label(proposal))
    );
    h.get_by_label("Slot confirm alpha").click();
    h.run();
    assert!(h.state_mut().wait_idle(Duration::from_secs(60)));
    h.run_steps(3);
    assert_eq!(own(h.state(), LEAF), Some(json!(proposal)));
    assert_eq!(h.state().undo_label(), Some("Alpha"));
    assert!(h.query_by_label("Slot confirm alpha").is_none());
}

#[test]
fn the_slot_reset_goes_back_to_the_inherited_alpha() {
    let d = tempfile::tempdir().unwrap();
    let mut m = rock(d.path());
    m.set_alpha(ROCK, engine::config::AlphaPolicy::Blend);
    assert!(m.wait_idle(Duration::from_secs(60)));
    let mut h = harness(m);
    h.run_steps(3);
    assert!(own(h.state(), ROCK).is_some());
    h.get_by_label("Reset slot alpha").click();
    h.run_steps(3);
    assert_eq!(own(h.state(), ROCK), None);
    assert_eq!(h.state().undo_label(), Some("Alpha"));
    assert!(h.query_by_label("Reset slot alpha").is_none());
    // One undo gives the own alpha back.
    h.state_mut().undo();
    assert_eq!(own(h.state(), ROCK), Some(json!("blend")));
}

#[test]
fn the_slot_alpha_waits_for_the_plan() {
    let d = tempfile::tempdir().unwrap();
    let mut m = rock(d.path());
    // A re-plan is running: an edit starts one.
    m.set_alpha(ROCK, engine::config::AlphaPolicy::Blend);
    assert!(m.plan_wait());
    let mut h = harness(m);
    h.ctx.global_style_mut(|s| {
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    h.run_steps(4);
    let c = slot_combo(&h);
    assert!(c.accesskit_node().is_disabled());
    let r = c.rect();
    h.hover_at(r.center());
    h.run_steps(4);
    h.get_by_label("Wait for the plan to finish");
}

/// The natural width of the dropdown showing the longest label, in a bare ui with the app's fonts.
fn natural_width() -> f32 {
    let out = std::cell::Cell::new(0.0);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(600.0, 200.0))
        .build_ui(|ui| {
            ui.spacing_mut().combo_width = 0.0;
            let combo = egui::ComboBox::from_id_salt("measure")
                .selected_text(alpha_label(engine::config::AlphaPolicy::CutoutBlend))
                .show_ui_036(ui, |_| {})
                .response
                .accessible_name("measure");
            out.set(combo.rect.width());
        });
    h.run_steps(3);
    out.get()
}

#[test]
fn alpha_w_fits_the_longest_label() {
    let combo = natural_width();
    let w = sdc_gui::ui::set_editor::ALPHA_W;
    assert!(
        combo <= w && w <= combo + 2.0,
        "ALPHA_W {w} must show `Cutout + Blend` uncut: measured {combo}"
    );
}

/// Note NZ3: Confirm and the ↺ stand under the dropdown, inside its width and the row, so neither widens the column.
#[test]
fn the_alpha_cell_is_as_wide_as_its_dropdown() {
    for (name, asks) in [("Slot confirm alpha", true), ("Reset slot alpha", false)] {
        let d = tempfile::tempdir().unwrap();
        let mut m = if asks { leaf(d.path()) } else { rock(d.path()) };
        if !asks {
            m.set_alpha(ROCK, engine::config::AlphaPolicy::Blend);
            assert!(m.wait_idle(Duration::from_secs(60)));
        }
        let mut h = harness(m);
        h.run_steps(4);
        let combo = slot_combo(&h).rect();
        let under = h.get_by_label(name).rect();
        let thumb = h
            .get_by_role_and_label(Role::Image, "Diffuse thumbnail")
            .rect();
        assert!(
            under.min.y >= combo.max.y && under.max.y <= thumb.max.y,
            "{name}: {under:?} under {combo:?}, in the row {thumb:?}"
        );
        assert!(under.min.x >= combo.min.x && under.max.x <= combo.max.x);
    }
}

/// The alpha combo shares the diffuse row's line with its Format combo.
#[test]
fn the_slot_alpha_sits_on_the_formats_line() {
    for asks in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut h = harness(if asks { leaf(d.path()) } else { rock(d.path()) });
        h.run_steps(4);
        let alpha = slot_combo(&h).rect();
        // The diffuse row's Format combo: the one on the alpha combo's row (it shows a BC format).
        let format = h
            .query_all_by_role(Role::ComboBox)
            .filter(|n| {
                n.accesskit_node()
                    .value()
                    .is_some_and(|v| v.starts_with("BC") || v.starts_with("R8") || v.contains("·"))
            })
            .map(|n| n.rect())
            .min_by(|a, b| {
                (a.center().y - alpha.center().y)
                    .abs()
                    .total_cmp(&(b.center().y - alpha.center().y).abs())
            })
            .expect("the diffuse's format combo");
        assert!(
            (alpha.center().y - format.center().y).abs() <= 2.0,
            "asks {asks}: alpha {alpha:?} vs format {format:?}"
        );
    }
}

/// The alpha value reads in full under its heading: `m`'s diffuse row at window width `w` (the heading starts at the
/// combo's left edge), on two frames.
fn alpha_reads_in_full(set: &str, m: AppModel, want: &str, w: f32) {
    let mut h = harness_at(m, w);
    h.run_steps(4);
    for frame in 0..2 {
        let combo = slot_combo(&h);
        assert!(
            combo
                .accesskit_node()
                .label()
                .unwrap()
                .starts_with("Slot alpha type: "),
            "AccessKit keeps the full name"
        );
        assert_eq!(
            painted_in(&h, combo.rect()),
            want,
            "{set} {w} frame {frame}: the value is painted in full"
        );
        assert!(
            !painted_cut(&h, combo.rect()),
            "{set} {w}: painted {:?}",
            painted_in(&h, combo.rect())
        );
        // the heading over this combo: the nearest "Alpha" label above it that overlaps it across
        // (the PGPatcher panel's alpha group has a title of its own elsewhere)
        let c = combo.rect();
        let head = h
            .query_all_by_role(Role::Label)
            .filter(|n| {
                let a = n.accesskit_node();
                a.label().as_deref() == Some("Alpha") || a.value().as_deref() == Some("Alpha")
            })
            .map(|n| n.rect())
            .filter(|r| r.max.y <= c.min.y && r.min.x < c.max.x && r.max.x > c.min.x)
            .min_by(|a, b| (c.min.y - a.max.y).total_cmp(&(c.min.y - b.max.y)))
            .unwrap_or_else(|| panic!("{set} {w}: an Alpha heading above the alpha combo"));
        assert!(
            (head.min.x - c.min.x).abs() <= 1.0,
            "{set} {w} frame {frame}: the heading {head:?} starts at the combo {c:?}"
        );
        h.step();
    }
}

/// Pin of the alpha value's place: in full, under its heading, on a set that asks (Confirm shows, the tightest row),
/// at 1280 and at a wide window.
#[test]
fn the_alpha_value_reads_in_full_at_1280_and_1600() {
    for w in [1280.0, 1600.0] {
        let d = tempfile::tempdir().unwrap();
        let m = leaf(d.path());
        let want = alpha_label(sdc_gui::model::items::alpha_asked(m.item(LEAF).unwrap()).unwrap());
        alpha_reads_in_full("leaf", m, want, w);
    }
}

/// The same on a JSON set.
#[test]
fn the_alpha_value_reads_in_full_on_a_json_set() {
    for w in [1280.0, 1600.0] {
        let d = tempfile::tempdir().unwrap();
        let m = rock(d.path());
        let want = alpha_label(
            m.item(ROCK)
                .unwrap()
                .job
                .as_ref()
                .unwrap()
                .profile
                .alpha
                .policy,
        );
        alpha_reads_in_full("rock", m, want, w);
    }
}

/// Note FS1 (T12): a slot's Format and each fill's Source show the landed plan, so they wait while an edit is planned. A
/// pick back to the shown value was dropped before. The number box beside them stays live (Note RI6). Catches a gate on
/// the read-only file alone, and one that takes the box along.
#[test]
fn the_slot_format_and_the_fill_sources_wait_for_the_plan() {
    use engine::config::{ColorTag, Format};
    const COMBOS: [&str; 3] = [
        "Diffuse format",
        "roughness channel source",
        "metallic channel source",
    ];
    fn all(h: &Harness<'static, AppModel>) -> (String, usize, usize) {
        let m = h.state();
        let text = m.project.as_ref().unwrap().text();
        (text, m.history.undo.len(), m.history.redo.len())
    }
    fn off(h: &Harness<'static, AppModel>, name: &str) -> bool {
        let combo = widget(h, Role::ComboBox, name);
        combo.accesskit_node().is_disabled()
    }
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(rock(d.path()));
    instant_tips(&h.ctx);
    h.run();
    let shown = |h: &Harness<'static, AppModel>| {
        let job = h.state().item(ROCK).unwrap().job.clone().unwrap();
        (job.profile.format, job.profile.color.tag)
    };
    let (was, tag) = shown(&h);
    assert_ne!(was, Format::Bc1, "premise");
    assert!(COMBOS.iter().all(|c| !off(&h, c)), "premise");
    h.state_mut().hold_plan_results = true;
    h.state_mut().set_format(ROCK, Format::Bc1, tag);
    // Behind the pick itself, and behind its Undo, which leaves a step on Redo.
    for redo in [0, 1] {
        if redo == 1 {
            h.state_mut().undo();
        }
        h.run_steps(4);
        assert!(h.state().plan_wait(), "premise");
        let before = all(&h);
        assert_eq!(before.2, redo);
        for name in COMBOS {
            assert!(off(&h, name), "{name} waits");
            widget(&h, Role::ComboBox, name).click();
            let at = |h: &Harness<'_, AppModel>| widget(h, Role::ComboBox, name).rect();
            let says = hover_says(&mut h, at, "Wait for the plan to finish");
            assert!(says, "{name} says why");
        }
        assert_eq!(all(&h), before);
        let fill = widget(&h, Role::SpinButton, "metallic fill");
        assert!(!fill.accesskit_node().is_disabled());
    }
    let land = |h: &mut Harness<'static, AppModel>| {
        h.state_mut().hold_plan_results = false;
        idle(h.state_mut());
        h.run();
    };
    land(&mut h);
    assert!(COMBOS.iter().all(|c| !off(&h, c)));
    for f in [Format::Bc1, was] {
        widget(&h, Role::ComboBox, "Diffuse format").click();
        h.run();
        let label = sdc_gui::model::fields::format_label(f, ColorTag::Srgb);
        h.get_by_label(&format_option(&label, f)).click();
        h.run_steps(3);
        land(&mut h);
        assert_eq!(shown(&h).0, f);
    }
}

#[test]
fn a_failed_plan_keeps_slot_picks_and_direct_resets_live() {
    let d = tempfile::tempdir().unwrap();
    let mut m = rock(d.path());
    m.set_alpha(ROCK, engine::config::AlphaPolicy::Blend);
    idle(&mut m);
    let mut h = harness(m);
    instant_tips(&h.ctx);
    h.run();
    let controls = |h: &Harness<'static, AppModel>| {
        let mut disabled = Vec::new();
        for name in [
            "Diffuse size",
            "Diffuse format",
            "roughness channel source",
            "metallic channel source",
        ] {
            disabled.push(
                widget(h, Role::ComboBox, name)
                    .accesskit_node()
                    .is_disabled(),
            );
        }
        disabled.push(slot_combo(h).accesskit_node().is_disabled());
        disabled.push(
            widget(h, Role::SpinButton, "metallic fill")
                .accesskit_node()
                .is_disabled(),
        );
        disabled
    };
    assert_eq!(controls(&h), [false; 6]);
    let m = h.state_mut();
    m.hold_plan_results = true;
    m.set_field(ROCK, "resize", json!("half"));
    crate::sets_model::fail_the_plan(m);
    assert!(!m.plan_wait() && m.toml_read_only_reason().is_none());
    h.run_steps(4);
    assert_eq!(controls(&h), [false; 6]);
    assert!(!h
        .get_by_label("Reset slot alpha")
        .accesskit_node()
        .is_disabled());
    h.state_mut().hold_plan_results = false;
    h.get_by_label("Reset slot alpha").click();
    h.run_steps(4);
    idle(h.state_mut());
    h.run_steps(4);
    assert_eq!(own(h.state(), ROCK), None);
    assert_eq!(controls(&h), [false; 6]);
}

const PACKED: &str = "landscape/rock01_rmaos";
const ROUGH: &str = "landscape/rock01_roughness.png";

fn failed_edit(mut m: AppModel, edit: impl FnOnce(&mut AppModel)) -> Harness<'static, AppModel> {
    m.hold_plan_results = true;
    edit(&mut m);
    assert!(m.plan_wait());
    crate::sets_model::fail_the_plan(&mut m);
    m.hold_plan_results = false;
    let mut h = harness(m);
    h.run_steps(4);
    h
}

#[test]
fn a_failed_plan_allows_retrying_an_unchanged_document() {
    use engine::config::AlphaPolicy;
    let d = tempfile::tempdir().unwrap();
    let mut h = failed_edit(rock(d.path()), |m| m.set_alpha(ROCK, AlphaPolicy::Blend));
    let steps = h.state().history.pushes;
    slot_combo(&h).click();
    h.run_steps(3);
    h.get_by_label("Blend").click();
    h.run_steps(3);
    assert!(h.state().plan_wait());
    assert_eq!(h.state().history.pushes, steps);
    idle(h.state_mut());
    assert_eq!(
        h.state()
            .item(ROCK)
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .profile
            .alpha
            .policy,
        AlphaPolicy::Blend
    );
}

#[test]
fn a_failed_plan_allows_picking_the_alpha_still_shown() {
    use engine::config::AlphaPolicy;
    let d = tempfile::tempdir().unwrap();
    let m = rock(d.path());
    let shown = m
        .item(ROCK)
        .unwrap()
        .job
        .as_ref()
        .unwrap()
        .profile
        .alpha
        .policy;
    assert_ne!(shown, AlphaPolicy::Blend);
    let mut h = failed_edit(m, |m| m.set_alpha(ROCK, AlphaPolicy::Blend));
    slot_combo(&h).click();
    h.run_steps(3);
    h.get_by_label(alpha_label(shown)).click();
    h.run_steps(3);
    assert_eq!(own(h.state(), ROCK), Some(json!(shown)));
}

#[test]
fn a_failed_plan_allows_confirming_the_proposed_alpha() {
    let d = tempfile::tempdir().unwrap();
    let m = leaf(d.path());
    let proposal = sdc_gui::model::items::alpha_asked(m.item(LEAF).unwrap()).unwrap();
    let mut h = failed_edit(m, |m| m.set_field(LEAF, "resize", json!("half")));
    h.get_by_label("Slot confirm alpha").click();
    h.run_steps(3);
    assert_eq!(own(h.state(), LEAF), Some(json!(proposal)));
}

#[test]
fn a_failed_plan_allows_picking_the_format_still_shown() {
    use engine::config::Format;
    let d = tempfile::tempdir().unwrap();
    let m = rock(d.path());
    let p = &m.item(ROCK).unwrap().job.as_ref().unwrap().profile;
    let (was, tag) = (p.format, p.color.tag);
    assert_ne!(was, Format::Bc1);
    let mut h = failed_edit(m, |m| m.set_format(ROCK, Format::Bc1, tag));
    widget(&h, Role::ComboBox, "Diffuse format").click();
    h.run_steps(3);
    let label = sdc_gui::model::fields::format_label(was, tag);
    h.get_by_label(&format_option(&label, was)).click();
    h.run_steps(3);
    assert_eq!(
        h.state()
            .project
            .as_ref()
            .unwrap()
            .file_value(ROCK, "format"),
        Some(json!(was))
    );
}

#[test]
fn a_failed_plan_allows_picking_the_helper_still_shown() {
    use sdc_gui::model::pack_fills::{fill_rows, FillRow};
    let d = tempfile::tempdir().unwrap();
    let mut h = failed_edit(rock(d.path()), |m| m.set_channel_helper(PACKED, 0, None));
    widget(&h, Role::ComboBox, "roughness channel source").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "rock01_roughness.png")
        .click();
    h.run_steps(3);
    idle(h.state_mut());
    assert!(
        matches!(&fill_rows(h.state(), PACKED)[0], FillRow::FromFile {key, hand_set:true, ..} if key == ROUGH)
    );
}

#[test]
fn a_failed_plan_allows_picking_value_over_a_pending_helper() {
    use sdc_gui::model::pack_fills::{fill_rows, FillRow};
    let d = tempfile::tempdir().unwrap();
    let mut h = failed_edit(rock(d.path()), |m| {
        m.set_channel_helper(PACKED, 1, Some(ROUGH))
    });
    widget(&h, Role::ComboBox, "metallic channel source").click();
    h.run_steps(3);
    h.get_by_label("Value").click();
    h.run_steps(3);
    assert!(h.state().plan_wait());
    idle(h.state_mut());
    assert!(matches!(
        fill_rows(h.state(), PACKED)[1],
        FillRow::Value { .. }
    ));
}

#[test]
fn a_failed_plan_allows_typing_the_fill_from_the_last_plan() {
    use egui::{Event, Key, Modifiers};
    use engine::config::RawMap;
    let d = tempfile::tempdir().unwrap();
    let mut m = rock(d.path());
    m.set_pack_fill(PACKED, RawMap::Metallic, Some(93));
    idle(&mut m);
    let mut h = failed_edit(m, |m| m.set_pack_fill(PACKED, RawMap::Metallic, Some(74)));
    widget(&h, Role::SpinButton, "metallic fill").focus();
    h.run_steps(3);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(!h.state().plan_wait(), "Esc must leave the edit alone");
    widget(&h, Role::SpinButton, "metallic fill").focus();
    h.run_steps(3);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(3);
    h.event(Event::Text("93".into()));
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(
        h.state()
            .project
            .as_ref()
            .unwrap()
            .file_value(PACKED, "packing.fill.metallic"),
        Some(json!(93))
    );
}

#[test]
fn a_failed_plan_allows_stepping_back_to_the_last_fill() {
    use egui::Key;
    use engine::config::RawMap;
    let d = tempfile::tempdir().unwrap();
    let mut m = rock(d.path());
    m.set_pack_fill(PACKED, RawMap::Metallic, Some(93));
    idle(&mut m);
    let mut h = failed_edit(m, |m| m.set_pack_fill(PACKED, RawMap::Metallic, Some(74)));
    for end in [Key::Escape, Key::Tab] {
        widget(&h, Role::SpinButton, "metallic fill").focus();
        h.run_steps(3);
        for key in [Key::ArrowUp, Key::ArrowDown] {
            h.key_press(key);
            h.run_steps(3);
            assert!(!h.state().plan_wait());
        }
        h.key_press(end);
        h.run_steps(4);
        let commit = end == Key::Tab;
        let doc = h.state().project.as_ref().unwrap();
        assert_eq!(
            doc.file_value(PACKED, "packing.fill.metallic"),
            Some(json!(if commit { 93 } else { 74 })),
            "{end:?}"
        );
        assert_eq!(h.state().plan_wait(), commit);
    }
}

#[test]
fn a_failed_mode_change_uses_the_new_mode_for_format_picks() {
    use engine::config::{ColorTag, Format, Target};
    let d = tempfile::tempdir().unwrap();
    let mut h = failed_edit(rock(d.path()), |m| m.set_target(Target::Vanilla));
    assert_eq!(h.state().target, Target::Cs);
    widget(&h, Role::ComboBox, "Diffuse format").click();
    h.run_steps(3);
    let label = sdc_gui::model::fields::format_label(Format::Bc7, ColorTag::Srgb);
    let stray = format!("{label}{}", sdc_gui::model::fields::NOT_VALID);
    let offered = [&label, &stray].into_iter().any(|name| {
        h.query_by_label(&format_option(name, Format::Bc7))
            .is_some_and(|n| !n.accesskit_node().is_disabled())
    });
    let before = h.state().project.as_ref().unwrap().text();
    h.state_mut().set_format(ROCK, Format::Bc7, ColorTag::Srgb);
    let written = h.state().project.as_ref().unwrap().text() != before;
    assert_eq!((offered, written), (false, false));
}
