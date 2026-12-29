//! Layout v2 Task 1.4 (B2; R4, R11): the Review tab in the bottom panel.
use crate::support;
use eframe::egui::{self, Key, Modifiers};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use sdc_gui::model::bottom::BottomTab;
use sdc_gui::model::meshes::export::GuardChoice;
use sdc_gui::model::{pbr_export, AppModel, Selection};
use serde_json::json;
use std::time::Duration;
use support::*;

const ROCK: &str = "landscape/rock01.png";

#[test]
fn reviews_first_screen_is_blockers_list_and_button() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(cs_opened_chosen(d.path()));
    h.state_mut().header_export_clicked();
    settle(&mut h);
    assert!(!h.state().review.as_ref().unwrap().options_open);
    assert_eq!(h.query_all_by_label("Skip these sets").count(), 0);
    assert_eq!(
        h.query_all_by_label_contains("Choose where the Also folders go")
            .count(),
        0
    );
    h.get_by_role_and_label(Role::DisclosureTriangle, "Options");
    assert_eq!(h.query_all_by_label_contains("▸").count(), 0);
    let list = h.get_by_label("What will be written").rect();
    for heading in ["Blockers (", "Undecided ("] {
        assert!(h.get_by_label_contains(heading).rect().bottom() <= list.top());
    }
    let export = h
        .get_by_role_and_label(Role::Button, &h.state().review_button_text())
        .rect();
    assert!(list.bottom() <= export.top());
}

#[test]
fn options_stay_open_until_review_closes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = cs_opened_chosen(d.path());
    m.open_review();
    let mut h = harness(m);
    h.run();
    for open in [true, false, true] {
        h.get_by_role_and_label(Role::DisclosureTriangle, "Options")
            .click();
        h.run();
        assert_eq!(h.state().review.as_ref().unwrap().options_open, open);
        assert_eq!(h.query_by_label("Skip these sets").is_some(), open);
    }
    h.state_mut().open_review();
    h.run();
    assert!(h.state().review.as_ref().unwrap().options_open);
    assert!(h.query_by_label("Skip these sets").is_some());
    h.state_mut().close_review();
    h.state_mut().open_review();
    h.run();
    assert!(!h.state().review.as_ref().unwrap().options_open);
    assert!(h.query_by_label("Skip these sets").is_none());
}

#[test]
fn a_closed_options_still_names_the_also_folders() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_chosen_decided(d.path());
    m.set_also_tick(engine::presets::AlsoTarget::Vanilla, true);
    let mut h = harness(m);
    h.state_mut().header_export_clicked();
    settle(&mut h);
    h.get_by_role_and_label(Role::DisclosureTriangle, "Options · Also export as Vanilla");
    h.get_by_label_contains("plus the Vanilla folder");
}

#[test]
fn a_closed_options_names_the_skipped_sets_and_both_cm_folders() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_chosen_decided(d.path());
    m.set_also_tick(engine::presets::AlsoTarget::Cm, true);
    m.set_skip_also("landscape/rock01", true);
    m.set_skip_also("landscape/leaf", true);
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.header_export_clicked();
    let mut h = harness(m);
    h.run();
    h.get_by_role_and_label(
        Role::DisclosureTriangle,
        "Options · Also export as Vanilla and CM · skipping 2 sets",
    );
    assert!(h.query_by_label("Skip these sets").is_none());
}

#[test]
fn the_closed_header_names_a_saved_skip_only_while_an_also_folder_is_on() {
    use engine::presets::AlsoTarget;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_chosen_decided(d.path());
    m.set_also_tick(AlsoTarget::Vanilla, true);
    m.set_skip_also("landscape/rock01", true);
    m.set_also_tick(AlsoTarget::Vanilla, false);
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.open_review();
    let mut h = harness(m);
    h.run();
    h.get_by_role_and_label(Role::DisclosureTriangle, "Options");
    h.state_mut().set_also_tick(AlsoTarget::Vanilla, true);
    settle(&mut h);
    h.get_by_role_and_label(
        Role::DisclosureTriangle,
        "Options · Also export as Vanilla · skipping 1 set",
    );
}

#[test]
fn an_also_blocker_opens_options_and_names_the_reason_in_blockers() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_chosen_decided(d.path());
    m.set_also_tick(engine::presets::AlsoTarget::Vanilla, true);
    m.set_also_location(&m.root.clone().unwrap());
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.open_review();
    let reason = m.also_gate().unwrap_err();
    let mut h = harness(m);
    h.run();
    assert!(h.state().review.as_ref().unwrap().options_open);
    h.get_by_role_and_label(Role::DisclosureTriangle, "Options");
    h.get_by_role_and_label(Role::Button, "Choose where the Also folders go…");
    let heading = h.get_by_label("Blockers (1)").rect();
    let next = h.get_by_label_contains("Undecided (").rect();
    assert!(h
        .query_all_by_label(&reason)
        .any(|n| n.rect().top() >= heading.bottom() && n.rect().right() <= next.left()));
    assert!(disabled(&h, &h.state().review_button_text()));
    h.get_by_role_and_label(Role::DisclosureTriangle, "Options")
        .click();
    h.run();
    assert!(!h.state().review.as_ref().unwrap().options_open);
    h.get_by_label("Blockers (1)");
    assert!(h.query_by_label("Skip these sets").is_none());
}

#[test]
fn the_footer_says_when_every_output_will_be_reencoded() {
    let d = tempfile::tempdir().unwrap();
    let mut m = cs_opened_chosen(d.path());
    m.open_review();
    let mut h = harness(m);
    let text = "Re-encode every output is on: every file Tessalith recorded is written again.";
    h.run();
    assert!(h.query_by_label(text).is_none());
    h.state_mut().set_reencode_all(true);
    h.run();
    assert!(support::panel(&h.ctx, "review-footer").contains_rect(h.get_by_label(text).rect()));
}

fn harness(model: AppModel) -> Harness<'static, AppModel> {
    harness_dt(model, 0.25)
}

fn harness_dt(model: AppModel, dt: f32) -> Harness<'static, AppModel> {
    let h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_step_dt(dt)
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(
            |ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model),
            model,
        );
    h
}

fn settle(h: &mut Harness<'static, AppModel>) {
    assert!(h.state_mut().wait_idle(Duration::from_secs(120)));
    h.run();
}

/// Note FB1: press the header's Export button, which reads "Review n files" or "Export n files".
fn press_export(h: &mut Harness<'static, AppModel>) {
    let label = header_export_label(h);
    press(h, &label);
}

/// Click `label` the way a pointer does: scroll it into view and settle on it first, because egui hit-tests against
/// the previous frame and a column scrolls inside the space above the footer.
fn press(h: &mut Harness<'static, AppModel>, label: &str) {
    h.get_by_label(label).scroll_to_me();
    h.run();
    h.get_by_label(label).hover();
    h.run();
    h.get_by_label(label).click();
    h.run();
}

fn disabled(h: &Harness<'static, AppModel>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

/// `pbr_ready` with `key = value` on rock01, planned, and Export pressed.
fn reviewing(
    dir: &std::path::Path,
    edits: &[(&str, serde_json::Value)],
) -> Harness<'static, AppModel> {
    reviewing_dt(dir, edits, 0.25)
}

fn reviewing_dt(
    dir: &std::path::Path,
    edits: &[(&str, serde_json::Value)],
    dt: f32,
) -> Harness<'static, AppModel> {
    let mut m = pbr_ready(dir);
    for (k, v) in edits {
        m.set_json_value("landscape/rock01", k, Some(v.clone()));
    }
    assert!(m.wait_idle(Duration::from_secs(60)));
    let mut h = harness_dt(m, dt);
    h.run();
    press_export(&mut h);
    assert!(h.state().review.is_some());
    h
}

#[test]
fn export_opens_the_review_tab_and_no_modal() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(opened(d.path()));
    h.run();
    press_export(&mut h);
    h.get_by_label_contains("Blockers (");
    h.get_by_label_contains("Undecided (");
    h.get_by_label("What will be written");
    assert!(
        h.query_by_label("Undecided textures").is_none(),
        "the old modal's heading"
    );
    assert!(h.state().dialog.is_none());
    // The primary button.
    h.get_by_label_contains("undecided)");
    h.get_by_label("Review");
}

#[test]
fn undecided_summary_is_reused_by_settled_review_frames() {
    use sdc_gui::model::{hot_calls, Hot};
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.open_review();
    let mut h = harness(m);
    h.run();
    let n = h.state().undecided();
    assert!(n > 0);
    let before = hot_calls(Hot::UndecidedBuilds);
    h.step();
    h.step();
    h.get_by_label(&format!("Undecided ({n})"));
    assert_eq!(hot_calls(Hot::UndecidedBuilds) - before, 0);
}

/// Guards against stale Undecided rows after exclusions, no-set edits or scope changes without a replan.
#[test]
fn undecided_summary_follows_run_filters_without_a_plan() {
    use sdc_gui::model::set_groups::GroupTarget;
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    let key = m.item(ROCK).unwrap().set_key.clone().unwrap();
    let all = m.undecided_keys();
    let rock = all
        .iter()
        .filter(|k| m.item(k).unwrap().set_key.as_ref() == Some(&key))
        .cloned()
        .collect::<Vec<_>>();
    assert!(rock.contains(&ROCK.to_string()) && rock.len() < all.len());
    let generation = m.generation();
    m.move_to_group(&["landscape/rock01".into()], GroupTarget::New("out".into()))
        .unwrap();
    m.set_group_excluded("out", true).unwrap();
    assert_eq!(m.undecided_keys().len(), all.len() - rock.len());
    m.set_group_excluded("out", false).unwrap();
    assert_eq!(m.undecided_keys(), all);
    m.sets_doc.as_mut().unwrap().set_no_set(ROCK, true);
    assert!(!m.undecided_keys().iter().any(|k| k == ROCK));
    m.sets_doc.as_mut().unwrap().set_no_set(ROCK, false);
    assert_eq!(m.undecided_keys(), all);
    m.export_sets([key].into(), "Rock".into());
    assert_eq!(m.undecided_keys(), rock);
    m.close_review();
    assert_eq!(m.undecided_keys(), all);
    assert_eq!(m.generation(), generation);
}

/// Guards against showing a decided file as Undecided until the full plan catches up with a partial.
#[test]
fn undecided_summary_follows_a_type_pick_on_the_partial_plan() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_target(engine::config::Target::Vanilla);
    idle(&mut m);
    let has_rock = |m: &AppModel| m.undecided_keys().iter().any(|k| k == ROCK);
    assert!(has_rock(&m));
    crate::packed_tables::fast_only(&mut m, |m| m.set_field(ROCK, "subtype", json!("diffuse")));
    assert!(!has_rock(&m));
    m.hold_plan_results = false;
    m.replan();
    idle(&mut m);
    assert!(!has_rock(&m));
}

/// Review C9 (Note FB4): the headings carry their counts.
#[test]
fn the_review_headings_count_what_blocks_and_what_waits() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.open_review();
    // Note FB1: the missing export folder is a blocker, so it counts.
    let blockers =
        pbr_export::export_blocks(&m).len() + usize::from(m.export_folder_chosen().is_none());
    let undecided = m.undecided_keys().len();
    assert!(undecided >= 1, "undecided {undecided}");
    let mut h = harness(m);
    h.run();
    h.get_by_label(&format!("Blockers ({blockers})"));
    h.get_by_label(&format!("Undecided ({undecided})"));
}

fn nif_row(blocked: Option<&str>) -> sdc_gui::model::meshes::NifReviewRow {
    sdc_gui::model::meshes::NifReviewRow {
        path: r"meshes\x.nif".into(),
        mod_name: "My Mod".into(),
        draft: Default::default(),
        draft_unsaved: false,
        kept_backup: None,
        record: r".sdc\nif-edits\meshes\x.nif.sdc-nifedit.toml".into(),
        record_move_aside: None,
        draft_backup: None,
        export_note: None,
        draft_removals: vec![],
        nif_matches: false,
        blocked: blocked.map(String::from),
        foreign: None,
        answer: None,
        compaction: None,
    }
}

/// Note FI7 (4b, O5): a NIF edit waiting only for the export folder is listed under its own footer heading.
#[test]
fn a_nif_edit_waiting_for_a_folder_is_listed_not_warned() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_unchosen(d.path());
    assert!(m.export_folder_chosen().is_none());
    m.open_review();
    let blockers =
        pbr_export::export_blocks(&m).len() + usize::from(m.export_folder_chosen().is_none());
    m.set_nif_review_rows(vec![nif_row(Some(
        sdc_gui::model::review::NO_EXPORT_FOLDER,
    ))]);
    let mut h = harness(m);
    h.run();
    h.get_by_label("NIF edits skipped until an export folder is chosen (1)");
    h.get_by_label(r"meshes\x.nif");
    assert!(h.query_by_label_contains("NIF edits (").is_none());
    assert!(h.query_by_label_contains("NIF edits skipped (").is_none());
    h.get_by_label(&format!("Blockers ({blockers})"));
}

/// Note FI7 (4b), Note FM: any other blocked reason is listed under `NIF edits skipped`, with its reason, and gates
/// nothing.
#[test]
fn another_blocked_nif_reason_is_listed_as_skipped() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.open_review();
    m.set_nif_review_rows(vec![nif_row(Some("Resolve the conflicts first."))]);
    let mut h = harness(m);
    h.run();
    h.get_by_label("NIF edits skipped (1)");
    h.get_by_label(r"meshes\x.nif: Resolve the conflicts first.");
    assert!(h
        .query_by_label_contains("until an export folder")
        .is_none());
}

#[test]
fn review_export_is_disabled_with_the_blocker_count() {
    let d = tempfile::tempdir().unwrap();
    let mut h = reviewing(d.path(), &[("emissive", json!(true))]);
    let text = h.state().review_button_text();
    assert!(disabled(&h, &text));
    h.get_by_label("Fix 1 blocker first");
    let rock_key = h
        .state()
        .sets
        .iter()
        .find(|s| s.key.ends_with("rock01"))
        .unwrap()
        .key
        .clone();
    press(&mut h, "Go to set");
    assert_eq!(h.state().selection, Selection::Set(rock_key));
    assert!(h.state().review.is_some(), "Review stays open while fixing");
}

#[test]
fn deciding_a_row_in_review_keeps_the_columns_usable() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_json_name("review-pack");
    let mut h = harness(m);
    h.run();
    press_export(&mut h);
    // One `Set type: X ✓` per row that asks its sub-type with a suggestion, in list order (Backlog L64).
    let with_check: Vec<String> = h
        .state()
        .undecided_keys()
        .into_iter()
        .filter(|k| matches!(h.state().subtype_question(k), Some(Some(_))))
        .collect();
    let at = with_check.iter().position(|k| k == ROCK).unwrap();
    h.get_by_label("New project: nothing saved yet.");
    let before = h.query_all_by_label_contains("Set type: ").count();
    assert_eq!(before, with_check.len());
    let node = h.query_all_by_label_contains("Set type: ").nth(at).unwrap();
    node.scroll_to_me();
    h.run();
    h.query_all_by_label_contains("Set type: ")
        .nth(at)
        .unwrap()
        .hover();
    h.run();
    h.query_all_by_label_contains("Set type: ")
        .nth(at)
        .unwrap()
        .click();
    h.run();
    settle(&mut h);
    assert!(
        !h.state().undecided_keys().contains(&ROCK.to_string()),
        "{with_check:?} at {at}: left {:?}",
        h.state().undecided_keys()
    );
    assert_eq!(
        h.query_all_by_label_contains("Set type: ").count(),
        before - 1
    );
    // The Textures column still takes a click while Review is open (Note DY16: the raw roughness is a helper row now).
    h.hover_at(
        sdc_gui::ui::panel_ids::panel_rect(&h.ctx, "textures")
            .unwrap()
            .center(),
    );
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -300.0),
        source: egui::MouseWheelSource::Wheel,
        phase: egui::TouchPhase::Move,
        modifiers: Default::default(),
    });
    h.run_steps(10);
    let helper = h
        .get_by_label_contains("Helper rock01_roughness.png:")
        .accesskit_node()
        .label()
        .unwrap()
        .to_owned();
    press(&mut h, &helper);
    assert!(
        matches!(&h.state().selection, Selection::Item(k) if k.ends_with("rock01_roughness.png")),
        "{:?}",
        h.state().selection
    );
    assert!(h.state().review.is_some());
}

/// A7: Accept all is off, with the reason, when no listed texture has a suggestion.
#[test]
fn accept_all_suggestions_is_off_when_no_texture_has_one() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(opened(d.path()));
    h.run();
    press_export(&mut h);
    assert!(!disabled(&h, "Accept all suggestions"));
    press(&mut h, "Accept all suggestions");
    settle(&mut h);
    // What is left asks its alpha meaning or an acknowledgement, never a sub-type.
    assert!(!h.state().undecided_keys().is_empty());
    assert!(disabled(&h, "Accept all suggestions"));
    h.get_by_label("Accept all suggestions").hover();
    h.run();
    h.get_by_label("No undecided texture has a suggestion");
}

/// Note FI11 (A11): an undecided texture that only asks its alpha meaning is not accepted here; the hover says why.
#[test]
fn accept_all_explains_an_alpha_proposal() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    // The alpha question only follows a sub-type.
    m.decide(
        "landscape/leaf.png",
        sdc_gui::model::Answer::Subtype(engine::config::Subtype::Diffuse),
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    let mut h = harness(m);
    h.run();
    press_export(&mut h);
    press(&mut h, "Accept all suggestions");
    settle(&mut h);
    let asks_alpha = h.state().undecided_keys().iter().any(|k| {
        let it = h.state().item(k).unwrap();
        it.decisions
            .iter()
            .any(|d| matches!(d, sdc_gui::model::items::Decision::AlphaMeaning))
    });
    assert!(asks_alpha, "a texture still asks its alpha meaning");
    assert!(disabled(&h, "Accept all suggestions"));
    h.get_by_label("Accept all suggestions").hover();
    h.run();
    h.get_by_label("Only type suggestions are accepted here; an alpha meaning needs your answer");
    // Note FM35: Review's row asks it as one line and one dropdown, open on the proposed type.
    h.get_by_label("Alpha: Cutout (proposed) — confirm");
    h.get_by_label("Review alpha type: Cutout");
}

/// Note HI8: Problems and Review each ask the alpha with their own Confirm, and each answers its row. They are tabs
/// of one bottom panel, so each is checked beside the texture panel, which asks it too.
#[test]
fn problems_and_review_have_their_own_confirm() {
    for surface in ["Problems", "Review"] {
        let d = tempfile::tempdir().unwrap();
        let mut m = opened(d.path());
        m.decide(
            "landscape/leaf.png",
            sdc_gui::model::Answer::Subtype(engine::config::Subtype::Diffuse),
        );
        assert!(m.wait_idle(Duration::from_secs(60)));
        m.select_item("landscape/leaf.png");
        match surface {
            "Problems" => m.open_problems(None),
            _ => m.open_review(),
        }
        let mut h = harness(m);
        h.run();
        for name in [
            "Confirm alpha".to_string(),
            format!("{surface} confirm alpha"),
        ] {
            assert_eq!(h.query_all_by_label(&name).count(), 1, "{name}");
        }
        // Note JI5: the set editor's slot row asks it too, under its own name. It and the texture panel are never up
        // together (one selection), so the set is selected for a look and the item is selected again.
        let set = h
            .state()
            .sets
            .iter()
            .find(|s| s.key.ends_with("landscape/leaf"))
            .unwrap()
            .key
            .clone();
        h.state_mut().select_set(&set);
        h.run_steps(4);
        for (name, n) in [
            ("Slot confirm alpha".to_string(), 1),
            (format!("{surface} confirm alpha"), 1),
            ("Confirm alpha".to_string(), 0),
        ] {
            assert_eq!(h.query_all_by_label(&name).count(), n, "set row: {name}");
        }
        h.state_mut().select_item("landscape/leaf.png");
        h.run_steps(4);
        press(&mut h, &format!("{surface} confirm alpha"));
        settle(&mut h);
        let doc = h.state().project.as_ref().unwrap();
        assert_eq!(
            doc.file_value("landscape/leaf.png", "alpha.policy"),
            Some(serde_json::json!("cutout")),
            "{surface}"
        );
        for name in [
            "Confirm alpha".to_string(),
            format!("{surface} confirm alpha"),
        ] {
            assert!(h.query_by_label(&name).is_none(), "{name}");
        }
    }
}

/// Review Focus 3.
#[test]
fn review_export_is_disabled_with_the_reason_while_read_only() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    reload_unusable(&mut m);
    let reason = m.review_gate().unwrap_err();
    assert!(reason.starts_with("sdc.toml is read-only: "), "{reason}");
    let mut h = harness(m);
    h.run();
    // The banner may say it too: Review adds one label beside its button.
    let without = h.query_all_by_label(&reason).count();
    h.state_mut().open_review();
    h.run();
    let text = h.state().review_button_text();
    assert!(disabled(&h, &text));
    // Note FP8: the Blockers row says it; the text beside the button does not repeat it.
    assert_eq!(h.query_all_by_label(&reason).count(), without + 1);
}

#[test]
fn close_collapses_the_panel_and_drops_the_tab() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(opened(d.path()));
    h.run();
    press_export(&mut h);
    h.get_by_label("Review");
    press(&mut h, "Close");
    assert!(h.state().review.is_none() && !h.state().bottom.open);
    assert!(h.query_by_label("Review").is_none());
    // Opened on a tab it no longer lists, the panel shows Files, never an empty Review.
    h.state_mut().show_tab(BottomTab::Review);
    h.run();
    h.get_by_label("Failed only");
    assert!(h.query_by_label("What will be written").is_none());
}

#[test]
fn ctrl_k_opens_the_palette_while_review_is_open() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(opened(d.path()));
    h.run();
    press_export(&mut h);
    let fields = |h: &Harness<'static, AppModel>| h.query_all_by_role(Role::TextInput).count();
    let before = fields(&h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    assert!(h.state().nav.palette.is_some(), "Ctrl+K opens the palette");
    h.run();
    assert_eq!(
        fields(&h),
        before + 1,
        "the palette's search field is drawn"
    );
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().nav.palette.is_none());
    assert!(h.state().review.is_some());
}

/// C4, R6: an edited PGPatcher JSON is listed under What will be written; spec C9 (supersedes Note FC5's question for
/// it): it has no Keep / Overwrite question in Blockers and counts as no blocker.
#[test]
fn the_edited_json_is_listed_without_a_question() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_ready(d.path());
    export_through(&mut m);
    assert!(m.wait_idle(Duration::from_secs(120)));
    let p = pgp_json_path(&m);
    std::fs::write(&p, "{ \"edited\": true }\n").unwrap();
    let mut h = harness(m);
    h.run();
    press_export(&mut h);
    assert!(h.state().review.is_some());
    h.get_by_label_contains(": edited outside Tessalith");
    let name = p.file_name().unwrap().to_string_lossy().into_owned();
    for label in [
        format!("{name} was edited outside Tessalith"),
        "Keep the edited file".into(),
        "Overwrite it".into(),
    ] {
        assert!(h.query_by_label(&label).is_none(), "{label}");
    }
    assert!(h.state().unanswered_overwrites().is_empty());
}

/// The clipped (clickable) rect of the widget labelled `label`, from the last pass.
fn hit_rect(h: &Harness<'static, AppModel>, label: &str) -> egui::Rect {
    // The Files column lists the same names above the panel: take the one inside the Review panel.
    let panel = support::panel(&h.ctx, "bottom");
    let rect = h
        .query_all_by_label(label)
        .map(|n| n.rect())
        .find(|r| r.top() >= panel.top())
        .unwrap_or_else(|| panic!("{label} in the Review panel"));
    h.ctx.viewport(|v| {
        v.this_pass
            .widgets
            .layers()
            .flat_map(|(_, ws)| ws)
            .find(|w| w.rect == rect)
            .unwrap()
            .interact_rect
    })
}

/// Final review I1: the columns scroll inside the space above the footer, so no column widget can take a click
/// meant for Close, Export or the JSON choice.
#[test]
fn the_columns_stay_above_the_footer() {
    let d = tempfile::tempdir().unwrap();
    let mut h = reviewing(d.path(), &[("emissive", json!(true))]);
    h.set_size(egui::vec2(1400.0, 700.0));
    h.run();
    // set_size applies on the next pass and nothing asks for another, so run() stops after one pass at the new size
    // (the old wide-card layout happened to request two more); the panels settle on the pass after it.
    h.run_steps(1);
    let footer = h.get_by_label("What will be written").rect().top();
    let mut labels: Vec<String> = h
        .state()
        .undecided_keys()
        .iter()
        .filter_map(|k| h.state().item(k).map(|i| i.name.clone()))
        .collect();
    labels.push("Accept all suggestions".into());
    for l in &labels {
        let r = hit_rect(&h, l);
        assert!(
            !r.is_positive() || r.bottom() <= footer,
            "{l}: clickable to {} under the footer at {footer}",
            r.bottom()
        );
    }
}

/// The fill of the painted frame around `rect` (the Export button's).
fn fill_at(h: &Harness<'static, AppModel>, rect: egui::Rect) -> egui::Color32 {
    fn flat(s: &egui::Shape, out: &mut Vec<egui::Shape>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| flat(s, out)),
            s => out.push(s.clone()),
        }
    }
    let mut all = vec![];
    for c in &h.output().shapes {
        flat(&c.shape, &mut all);
    }
    all.iter()
        .find_map(|s| match s {
            egui::Shape::Rect(r)
                if r.rect.expand(1.0).contains_rect(rect)
                    && rect.expand(1.0).contains_rect(r.rect) =>
            {
                Some(r.fill)
            }
            _ => None,
        })
        .expect("the Export button's frame")
}

/// The NIF edit of `foreign_nif` with `answer`.
fn answered_nif(answer: Option<GuardChoice>) -> sdc_gui::model::meshes::NifReviewRow {
    sdc_gui::model::meshes::NifReviewRow {
        answer,
        ..foreign_nif()
    }
}

/// A NIF edit whose export path holds a file Tessalith did not write: Review asks Keep or Overwrite for it.
fn foreign_nif() -> sdc_gui::model::meshes::NifReviewRow {
    sdc_gui::model::meshes::NifReviewRow {
        foreign: Some([1; 32]),
        ..nif_row(None)
    }
}

/// Review open on a foreign NIF (spec C9: an edited PGPatcher JSON no longer gates): the gate waits for Keep or
/// Overwrite until `answer_once`.
fn awaiting_an_answer(dir: &std::path::Path, dt: f32) -> Harness<'static, AppModel> {
    let mut m = pbr_ready(dir);
    export_through(&mut m);
    assert!(m.wait_idle(Duration::from_secs(120)));
    m.set_nif_review_rows(vec![foreign_nif()]);
    let mut h = harness_dt(m, dt);
    h.run();
    press_export(&mut h);
    assert!(h.state().review.is_some());
    assert!(h.state().review_gate().is_err());
    h
}

/// Answer Overwrite with one model call, then step to the first frame the gate passes on.
fn answer_once(h: &mut Harness<'static, AppModel>) {
    h.state_mut()
        .set_nif_review_rows(vec![answered_nif(Some(GuardChoice::Overwrite))]);
    // The next frame is the first the gate passes.
    for _ in 0..6 {
        h.step();
        if h.state().review_gate().is_ok() {
            break;
        }
    }
    h.step();
}

/// Note FM25 (was Note CF11's fade): Export is the accent the frame it becomes ready and plain again at once.
#[test]
fn export_is_the_accent_once_ready_and_plain_when_not() {
    let d = tempfile::tempdir().unwrap();
    let mut h = awaiting_an_answer(d.path(), 0.05);
    let text = h.state().review_button_text();
    let accent = h.ctx.global_style().visuals.selection.bg_fill;
    let off = fill_at(&h, h.get_by_label(&text).rect());
    answer_once(&mut h);
    assert!(!disabled(&h, &text));
    assert_eq!(fill_at(&h, h.get_by_label(&text).rect()), accent);
    // The answer is taken away: the gate fails and the disabled look returns.
    h.state_mut().set_nif_review_rows(vec![answered_nif(None)]);
    h.step();
    h.step();
    assert!(disabled(&h, &text));
    assert_eq!(fill_at(&h, h.get_by_label(&text).rect()), off);
}
/// Guard, green from the start (K11): the button is live on the frame the gate passes.
#[test]
fn the_review_export_works_on_the_frame_it_becomes_ready() {
    let d = tempfile::tempdir().unwrap();
    let mut h = awaiting_an_answer(d.path(), 0.05);
    let text = h.state().review_button_text();
    answer_once(&mut h);
    h.get_by_label(&text).click();
    h.step();
    assert!(h.state().export.running.is_some() || h.state().export.summary.is_some());
}

/// Note NW8: an action that meets the first frame Export is enabled on was made over a button never offered: it writes
/// nothing and asks for a frame, and the next press works.
#[test]
fn a_press_on_the_first_enabled_frame_writes_nothing_and_the_next_one_works() {
    let d = tempfile::tempdir().unwrap();
    let mut h = awaiting_an_answer(d.path(), 0.05);
    let text = h.state().review_button_text();
    assert!(disabled(&h, &text), "guard: never enabled yet");
    h.state_mut()
        .set_nif_review_rows(vec![answered_nif(Some(GuardChoice::Overwrite))]);
    assert!(h.state().review_gate().is_ok(), "guard: the gate passes");
    let before = h.state().export.summary.clone();
    h.get_by_label(&text).click_accesskit();
    h.step();
    assert!(
        h.state().export.running.is_none() && h.state().review.is_some(),
        "the press started an export"
    );
    assert_eq!(h.state().export.summary, before);
    assert!(h.ctx.has_requested_repaint(), "a frame was asked for");
    h.get_by_label(&text).click_accesskit();
    h.step();
    assert!(h.state().export.running.is_some(), "the next press works");
}

fn review_at(dir: &std::path::Path, size: egui::Vec2) -> Harness<'static, AppModel> {
    let mut m = opened(dir);
    m.open_review();
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(size)
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run_steps(8);
    h
}

/// Note RB: Review opens at the panel's one default, a third of the window's height, while the user has not resized it.
#[test]
fn review_opens_at_a_third_of_the_window() {
    let d = tempfile::tempdir().unwrap();
    let h = review_at(d.path(), egui::vec2(1400.0, 864.0));
    let p = support::panel(&h.ctx, "bottom");
    assert!((p.height() - 288.0).abs() <= 1.0, "{p:?}");
}

/// Note RB: at 1280x800 the default height keeps Review usable: every footer control is inside the panel, and a column
/// longer than its room scrolls above the footer.
#[test]
fn review_is_usable_at_the_default_height_at_1280x800() {
    let d = tempfile::tempdir().unwrap();
    support::write_undecided_pngs(d.path(), 12);
    let h = review_at(d.path(), egui::vec2(1280.0, 800.0));
    assert!(h.state().undecided() >= 12, "premise: a long column");
    let (panel, footer) = (
        support::panel(&h.ctx, "bottom"),
        support::panel(&h.ctx, "review-footer"),
    );
    let export = h.state().review_button_text();
    for (role, name) in [
        (Role::CheckBox, OPT_OUT_TICK),
        (Role::Button, "Close"),
        (Role::Button, export.as_str()),
    ] {
        let r = h.get_by_role_and_label(role, name).rect();
        assert!(panel.contains_rect(r), "{name} {r:?} outside {panel:?}");
    }
    let undecided = h.get_by_label_contains("Undecided (").rect();
    let bar = h
        .query_all_by_role(Role::ScrollBar)
        .map(|n| n.rect())
        .find(|r| r.top() >= undecided.bottom() - 1.0 && r.bottom() <= footer.top() + 1.0)
        .expect("the Undecided column's scroll bar, above the footer");
    assert!(bar.height() >= 60.0, "room for three rows: {bar:?}");
}

/// Note FB10: under 1200 px the columns stack in one scroll area; wider, they sit side by side.
#[test]
fn review_columns_stack_under_1200() {
    let d = tempfile::tempdir().unwrap();
    let pos = |h: &Harness<'static, AppModel>, l: &str| h.get_by_label_contains(l).rect();
    let h = review_at(d.path(), egui::vec2(1100.0, 864.0));
    let (b, u) = (pos(&h, "Blockers ("), pos(&h, "Undecided ("));
    assert!(
        u.top() > b.bottom() - 1.0 && u.left() <= b.left() + 1.0,
        "{b:?} {u:?}"
    );
    let h = review_at(d.path(), egui::vec2(1536.0, 864.0));
    let (b, u) = (pos(&h, "Blockers ("), pos(&h, "Undecided ("));
    assert!(
        u.left() > b.right() && (u.top() - b.top()).abs() < 2.0,
        "{b:?} {u:?}"
    );
}

/// Note FB10 round 1: the stack switch follows the window width: 1199 stacks, 1200 sits side by side.
#[test]
fn review_stacks_at_1199_and_not_at_1200() {
    let d = tempfile::tempdir().unwrap();
    let stacked = |w: f32| {
        let h = review_at(d.path(), egui::vec2(w, 864.0));
        let (b, u) = (
            h.get_by_label_contains("Blockers (").rect(),
            h.get_by_label_contains("Undecided (").rect(),
        );
        u.top() > b.bottom() - 1.0
    };
    assert!(stacked(1199.0));
    assert!(!stacked(1200.0));
}

/// Note FB10 round 1: a Review height the user set survives a visit to another tab.
#[test]
fn a_review_resize_sticks_across_a_tab_switch() {
    use egui::containers::panel::PanelState;
    let d = tempfile::tempdir().unwrap();
    let mut h = review_at(d.path(), egui::vec2(1400.0, 864.0));
    let id =
        sdc_gui::ui::panel_ids::panel_id(&h.ctx, "bottom").expect("the Review panel was built");
    let height =
        |h: &Harness<'static, AppModel>| PanelState::load(&h.ctx, id).unwrap().outer_rect.height();
    let before = height(&h);
    // Drag the panel's top edge down by 120 px.
    let edge = egui::pos2(
        700.0,
        PanelState::load(&h.ctx, id).unwrap().outer_rect.top(),
    );
    let to = edge + egui::vec2(0.0, 120.0);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.event(egui::Event::PointerMoved(edge));
    h.run_steps(2);
    h.event(button(edge, true));
    h.run_steps(2);
    h.event(egui::Event::PointerMoved(to));
    h.run_steps(2);
    h.event(button(to, false));
    h.run_steps(4);
    let want = height(&h);
    assert!(want < before - 100.0, "dragged: {before} -> {want}");
    h.state_mut().show_tab(BottomTab::Problems);
    h.run_steps(4);
    h.state_mut().show_tab(BottomTab::Review);
    h.run_steps(4);
    assert!((height(&h) - want).abs() < 2.0, "{}", height(&h));
}

const OPT_OUT_TICK: &str = "Export without review next time";
const OPT_OUT_WAIT: &str = "Export without review can be set once the folder has finished opening.";

#[test]
fn reviews_opt_out_tick_sets_the_project_key() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(support::opened_chosen_decided(d.path()));
    h.state_mut().header_export_clicked();
    settle(&mut h);
    h.get_by_role_and_label(Role::CheckBox, OPT_OUT_TICK)
        .click();
    settle(&mut h);
    assert!(h.state().export_without_review());
    // Ticking it again turns it off.
    h.get_by_role_and_label(Role::CheckBox, OPT_OUT_TICK)
        .click();
    settle(&mut h);
    assert!(!h.state().export_without_review());
}

// Round 1: the tick sits left of Close, and every footer control lies inside the Review panel at 1100 points.
#[test]
fn reviews_opt_out_tick_sits_left_of_close_inside_the_footer() {
    let d = tempfile::tempdir().unwrap();
    let h = review_at(d.path(), egui::vec2(1100.0, 864.0));
    let panel = support::panel(&h.ctx, "bottom");
    let tick = h.get_by_role_and_label(Role::CheckBox, OPT_OUT_TICK).rect();
    let close = h.get_by_role_and_label(Role::Button, "Close").rect();
    let export_text = h.state().review_button_text();
    let export = h.get_by_role_and_label(Role::Button, &export_text).rect();
    assert!(tick.right() <= close.left(), "{tick:?} {close:?}");
    assert!(close.right() <= export.left(), "{close:?} {export:?}");
    for (name, r) in [("tick", tick), ("Close", close), ("Export", export)] {
        assert!(panel.contains_rect(r), "{name} {r:?} outside {panel:?}");
    }
}

// Minor: a project document that takes no edit draws the box off with its own reason.
#[test]
fn reviews_opt_out_tick_is_off_for_a_read_only_project_document() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::opened_chosen_decided(d.path());
    let bad = d.path().join("bad");
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(bad.join("sdc-project.toml"), "[[sets]\nbroken").unwrap();
    m.sets_doc = Some(sdc_gui::sets_doc::SetsDoc::open(&bad));
    assert!(m.sets_doc.as_ref().unwrap().read_only(), "guard");
    m.open_review();
    let mut h = harness(m);
    h.run();
    assert!(disabled(&h, OPT_OUT_TICK));
    h.get_by_label(OPT_OUT_TICK).hover();
    h.run_steps(8);
    h.get_by_label_contains("sdc-project.toml is read-only");
    h.get_by_role_and_label(Role::CheckBox, OPT_OUT_TICK)
        .click();
    h.run();
    assert!(!h.state().export_without_review());
}

// Ruling 3c-13: while the folder's open can still be cancelled the setter refuses, so the tick is drawn off.
#[test]
fn reviews_opt_out_tick_is_off_while_the_open_can_be_cancelled() {
    let a = tempfile::tempdir().unwrap();
    let od = tempfile::tempdir().unwrap();
    let mut m = support::opened_chosen_decided(a.path());
    m.open_folder(support::mod_folder(od.path()));
    assert!(m.can_cancel_open(), "guard: the open is in flight");
    m.open_review();
    assert!(m.review.is_some(), "guard: Review is open");
    let mut h = harness(m);
    h.run();
    assert!(disabled(&h, OPT_OUT_TICK));
    h.get_by_label(OPT_OUT_TICK).hover();
    h.run_steps(8);
    h.get_by_label(OPT_OUT_WAIT);
    h.get_by_role_and_label(Role::CheckBox, OPT_OUT_TICK)
        .click();
    h.run();
    assert!(!h.state().export_without_review());
}

/// Review over `n` undecided textures `mystery_<i>.png`, every third one with a sentence on a second line, at `width`.
/// With `settings`, each also has fills in `sdc.toml` that can't be used, which is a blocker row.
fn long_review(dir: &std::path::Path, n: usize, settings: bool, width: f32) -> H {
    support::write_undecided_pngs(dir, n);
    for i in (0..n).step_by(3) {
        support::flat_png(
            &dir.join("textures"),
            &format!("mystery_{i}.png"),
            [9, 9, 9],
        );
        image::RgbImage::from_pixel(3, 3, image::Rgb([9u8, 9, 9]))
            .save(dir.join(format!("textures/mystery_{i}.png")))
            .unwrap();
    }
    if settings {
        let entry = |i| format!("[files.\"mystery_{i}.png\"]\nhelper.fills = 5\n\n");
        let text: String = (0..n).map(entry).collect();
        std::fs::write(dir.join("textures/sdc.toml"), text).unwrap();
    }
    let mut m = support::opened_as_the_app(dir.join("textures"), dir.join("export"));
    m.open_review();
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(width, 864.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    h.run_steps(8);
    h
}

type H = Harness<'static, AppModel>;

/// The textures whose name links are laid out, from the top down.
fn linked(h: &H) -> Vec<(String, egui::Rect)> {
    let mut on: Vec<_> = h
        .query_all_by_role(Role::Link)
        .filter_map(|n| Some((n.accesskit_node().label()?, n.rect())))
        .filter(|(l, _)| l.starts_with("mystery_"))
        .collect();
    on.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
    on
}

/// Turns the wheel over the Undecided column until `done`.
fn wheel(h: &mut H, by: f32, done: impl Fn(&H) -> bool) {
    let at = h
        .get_by_label_contains("Undecided (")
        .rect()
        .center_bottom();
    h.hover_at(at + egui::vec2(0.0, 40.0));
    for _ in 0..400 {
        if done(h) {
            return;
        }
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, by),
            source: egui::MouseWheelSource::Wheel,
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
        });
        h.run_steps(3);
    }
    panic!("the wheel never got there");
}

/// L44, Q146: Review lays out the rows near the view, not every blocker and every undecided texture, side by side and
/// stacked; the headings still count them all. Catches one column of the two left out, and a count of the rows drawn.
#[test]
fn review_draws_only_the_rows_near_the_view() {
    const N: usize = 1_000;
    let d = tempfile::tempdir().unwrap();
    for width in [1400.0, 1100.0] {
        let h = long_review(d.path(), N, true, width);
        let m = h.state();
        let settings = sdc_gui::model::bottom::choice_rows(m).len();
        assert_eq!((settings, m.undecided()), (N, N), "premise");
        h.get_by_label(&format!("Blockers ({N})"));
        if width > 1200.0 {
            h.get_by_label(&format!("Undecided ({N})"));
        }
        let drawn = linked(&h).len();
        assert!((1..100).contains(&drawn), "{width}: {drawn} rows");
    }
}

/// Q146: the wheel reaches the last undecided row and the button under it, and the rows on the way are whole, in list
/// order and apart. Catches an estimated height for a row in view, and a list that ends before its last row.
#[test]
fn the_wheel_reaches_the_last_undecided_row() {
    let d = tempfile::tempdir().unwrap();
    for width in [1400.0, 1100.0] {
        let mut h = long_review(d.path(), 120, false, width);
        let keys = h.state().undecided_keys();
        let last = keys.last().unwrap().clone();
        let room = support::panel(&h.ctx, "review-footer").top();
        let in_order = |h: &H| {
            let on = linked(h);
            let at: Vec<usize> = on
                .iter()
                .map(|(l, _)| keys.iter().position(|k| k == l).unwrap())
                .collect();
            assert!(at.windows(2).all(|w| w[1] == w[0] + 1), "{at:?}");
            let apart = |w: &[(String, egui::Rect)]| w[1].1.top() >= w[0].1.bottom();
            assert!(on.windows(2).all(apart), "{on:?}");
        };
        in_order(&h);
        wheel(&mut h, -300.0, |h| {
            in_order(h);
            h.query_by_label("Accept all suggestions")
                .is_some_and(|n| n.rect().bottom() <= room)
        });
        h.run_steps(20);
        let accept = h.get_by_label("Accept all suggestions").rect();
        let (label, rect) = linked(&h).pop().unwrap();
        assert_eq!(label, last);
        assert!(rect.bottom() <= accept.top());
        h.get_by_role_and_label(Role::Link, &last).click();
        h.run_steps(3);
        assert_eq!(h.state().selection, Selection::Item(last));
        if width > 1200.0 {
            wheel(&mut h, 300.0, |h| {
                in_order(h);
                linked(h)[0].0 == keys[0]
            });
        }
    }
}

/// Q146: Tab goes on into the rows that were not laid out yet, and brings each into view.
#[test]
fn tab_goes_on_through_the_undecided_rows() {
    let d = tempfile::tempdir().unwrap();
    let mut h = long_review(d.path(), 120, false, 1400.0);
    let keys = h.state().undecided_keys();
    h.get_by_role_and_label(Role::Link, &keys[0]).focus();
    h.run_steps(2);
    let (top, bottom) = (
        h.get_by_label_contains("Undecided (").rect().bottom(),
        support::panel(&h.ctx, "review-footer").top(),
    );
    let mut next = 1;
    for _ in 0..200 {
        h.key_press(Key::Tab);
        h.run_steps(12);
        let on = linked(&h).into_iter().find(|(l, _)| {
            let n = h.get_by_role_and_label(Role::Link, l);
            n.is_focused()
        });
        if let Some((l, r)) = on {
            assert_eq!(l, keys[next], "each row in turn");
            assert!(r.top() >= top - 1.0 && r.bottom() <= bottom + 1.0, "{r:?}");
            next += 1;
        }
        if next > 40 {
            break;
        }
    }
    assert_eq!(next, 41, "Tab got as far as the row before this one");
}

/// L22's neighbour: a blocker's **Go to set**, pressed from the keyboard, waits a frame; a plan that gives the set
/// another key meanwhile does not lose it.
#[test]
fn go_to_set_follows_a_key_that_changes_meanwhile() {
    let d = tempfile::tempdir().unwrap();
    let mut h = reviewing(d.path(), &[("emissive", json!(true))]);
    h.state_mut().selection = Selection::None;
    support::focus_button(&mut h, "Go to set");
    support::press_in_one_frame(&mut h, Key::Enter);
    assert!(
        !matches!(h.state().selection, Selection::Set(_)),
        "premise: it waits"
    );
    choose_export(h.state_mut(), d.path().join("elsewhere"));
    h.run_steps(4);
    let now = h.state().resolved_selection();
    assert_eq!(now.view().map(|v| v.id.as_str()), Some("landscape/rock01"));
}

/// T20's neighbour: a number typed into the box of **Keep metal brightness**'s strength is one edit, written when the box
/// is left. Catches a write per digit, and `-inf` taken for the least.
#[test]
fn typing_the_metal_strength_is_one_edit() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_chosen_decided(d.path());
    m.set_also_tick(engine::presets::AlsoTarget::Cm, true);
    m.set_also_settings(|c| c.legacy.keep_metal_brightness = true);
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.open_review();
    m.review.as_mut().unwrap().options_open = true;
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1400.0, 1600.0))
        .build_ui_state(|ui, model: &mut AppModel| sdc_gui::ui::draw(ui, model), m);
    sdc_gui::ui::bottom::restore_height(&h.ctx, 1000.0);
    h.run();
    let now = |h: &H| {
        (
            h.state().history.undo.len(),
            h.state().project.as_ref().unwrap().text(),
        )
    };
    let (steps, text) = now(&h);
    let rail = support::widget(&h, Role::Slider, "Keep metal brightness strength").rect();
    let focus = |h: &H| {
        let boxes: Vec<_> = h
            .query_all_by_role(Role::SpinButton)
            .filter(|n| (n.rect().center().y - rail.center().y).abs() < 4.0)
            .filter(|n| n.rect().min.x >= rail.min.x)
            .collect();
        assert_eq!(boxes.len(), 1, "the slider's own box");
        boxes[0].focus();
    };
    focus(&h);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text("-inf".into()));
    h.run();
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_eq!(now(&h), (steps, text.clone()), "-inf is no number");
    focus(&h);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    for c in ["0", ".", "2", "5"] {
        h.event(egui::Event::Text(c.into()));
        h.step();
        assert_eq!(
            now(&h),
            (steps, text.clone()),
            "nothing is written while typing"
        );
    }
    h.key_press(Key::Enter);
    settle(&mut h);
    let (after, text) = now(&h);
    assert_eq!(after, steps + 1);
    assert!(text.contains("keep_metal_strength = 0.25"), "{text}");
}

/// B31: the press that commits a typed Match path meets the plan it started, so nothing is exported; a line beside the
/// button says so, and neither the button nor the footer moves for it.
#[test]
fn a_press_lost_to_a_typed_match_path_says_so() {
    const LINE: &str = "The plan has changed. Check it, then press Export again.";
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_ready(d.path());
    let key = m
        .sets
        .iter()
        .find(|s| s.key.ends_with("landscape/rock01"))
        .unwrap()
        .key
        .clone();
    m.select_set(&key);
    let mut h = harness(m);
    h.run();
    press_export(&mut h);
    settle(&mut h);
    h.query_all_by_role(Role::TextInput)
        .find(|n| n.value().as_deref() == Some(r"landscape\rock01"))
        .expect("the Match path box")
        .focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    h.event(egui::Event::Text(r"landscape\other".into()));
    h.run();
    assert!(
        h.query_by_label(LINE).is_none(),
        "guard: nothing pressed yet"
    );
    let text = h.state().review_button_text();
    let button = h.get_by_label(&text).rect();
    let footer = support::panel(&h.ctx, "review-footer");
    h.hover_at(button.center());
    h.run();
    h.drag_at(button.center());
    h.step();
    h.step();
    h.drop_at(button.center());
    h.step();
    settle(&mut h);
    assert!(
        h.state().export.summary.is_none(),
        "guard: nothing exported"
    );
    h.get_by_label(LINE);
    let text = h.state().review_button_text();
    let after = h.get_by_label(&text).rect();
    assert_eq!(after.y_range(), button.y_range());
    assert_eq!(after.right(), button.right());
    assert_eq!(support::panel(&h.ctx, "review-footer"), footer);
    // The next press exports, and the line is gone.
    press(&mut h, &text);
    settle(&mut h);
    assert!(h.state().export.summary.is_some(), "the next press exports");
    assert!(h.query_by_label(LINE).is_none());
}

/// F28: with a tick on, the NIF edits go to the PBR folder below the Also location, and their row says that folder.
#[test]
fn a_nif_row_names_the_also_folder_it_is_written_to() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.set_also_location(&d.path().join("mods"));
    m.set_also_tick(engine::presets::AlsoTarget::Vanilla, true);
    assert!(m.wait_idle(Duration::from_secs(60)));
    let want = m.nif_export_root().expect("an export folder is chosen");
    assert_ne!(Some(&want), m.export_folder_chosen().as_ref());
    m.open_review();
    m.set_nif_review_rows(vec![nif_row(None)]);
    let mut h = harness(m);
    h.run();
    h.get_by_label_contains(&format!("written to {}", want.display()));
}
