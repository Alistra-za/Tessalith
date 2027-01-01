//! M6 Track F3a D3/D4: map-kind chips over selected sets, and the right-click menus.
use crate::support;
use engine::config::Subtype;
use sdc_gui::model::bulk::{kind_chips, members_of, MenuAction};
use sdc_gui::model::sets::SlotKind;
use sdc_gui::model::*;
use std::time::Duration;
use support::*;

const ROCK: &str = "landscape/rock01.png";
const LEAF: &str = "landscape/leaf.png";
const ODD: &str = "landscape/odd.png";
const NORMAL: &str = "landscape/rock01_normal.png";
const RMAOS: &str = "landscape/rock01_rmaos";

fn set_of(m: &AppModel, item: &str) -> String {
    sdc_gui::model::sets::views(m)
        .iter()
        .find(|v| v.members.iter().any(|k| k == item))
        .expect("the item's set")
        .key
        .clone()
}

fn strings(k: &[&str]) -> Vec<String> {
    k.iter().map(|s| s.to_string()).collect()
}

/// rock01 as a TruePBR set, and leaf decided as a plain diffuse: two sets.
fn two_sets(dir: &std::path::Path) -> (AppModel, String, String) {
    let mut m = pbr_opened(dir);
    m.decide(LEAF, Answer::Subtype(Subtype::Diffuse));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let (rock, leaf) = (set_of(&m, ROCK), set_of(&m, LEAF));
    m.click_set(&rock, false, false);
    m.click_set(&leaf, true, false);
    (m, rock, leaf)
}

#[test]
fn custom_mode_refusal_disables_export_sets() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _, _) = two_sets(d.path());
    m.targets_dir = Some(d.path().join("targets"));
    m.set_target_id("Lost".parse().unwrap());
    assert!(m.wait_idle(Duration::from_secs(60)));
    let menu = m.set_menu();
    let export = menu.iter().find(|e| e.label == "Export 2 sets").unwrap();
    assert!(export
        .disabled
        .as_ref()
        .is_some_and(|why| why.contains("Lost.toml")));
}

#[test]
fn chips_list_the_kinds_present_with_counts_and_set_coverage() {
    let d = tempfile::tempdir().unwrap();
    let (m, rock, _) = two_sets(d.path());
    let rock_members = sdc_gui::model::sets::views(&m)
        .iter()
        .find(|v| v.key == rock)
        .unwrap()
        .members
        .len();
    let chips = kind_chips(&m, &m.selected_sets());
    let got: Vec<(Option<SlotKind>, usize, usize)> = chips
        .iter()
        .map(|c| (c.kind, c.members.len(), c.sets_with))
        .collect();
    assert_eq!(
        got,
        vec![
            (None, rock_members + 1, 2),
            (Some(SlotKind::Diffuse), 2, 2),
            (Some(SlotKind::Normal), 1, 1),
            (Some(SlotKind::Rmaos), 1, 1),
        ]
    );
    assert_eq!(chips[2].label, "Normal");
}

#[test]
fn the_picked_chip_decides_the_targets_and_select_members_turns_sets_into_textures() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _, _) = two_sets(d.path());
    assert!(m.in_bulk());
    m.bulk.kind = Some(SlotKind::Normal);
    assert_eq!(m.bulk_targets(), strings(&[NORMAL]));
    m.bulk.kind = Some(SlotKind::Rmaos);
    assert_eq!(m.bulk_targets(), strings(&[RMAOS]));
    m.select_members_of_kind(Some(SlotKind::Diffuse));
    assert_eq!(m.selected_items(), strings(&[ROCK, LEAF]));
    assert!(m.selected_sets().is_empty());
    assert_eq!(m.selection, Selection::Item(ROCK.into()));
    assert_eq!(m.bulk_targets(), strings(&[ROCK, LEAF]));
}

#[test]
fn right_click_keeps_a_selected_entry_and_replaces_an_unselected_one() {
    let d = tempfile::tempdir().unwrap();
    let mut m = opened(d.path());
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    m.right_click_item(ROCK);
    assert_eq!(m.selected_items(), strings(&[ROCK, LEAF]));
    m.right_click_item(ODD);
    assert_eq!(m.selected_items(), strings(&[ODD]));
}

/// Note RJ13: one texture has no other to copy to, so its menu has no "Copy settings from ... to 0 selected".
#[test]
fn one_textures_menu_does_not_offer_to_copy_to_none() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened(d.path());
    m.click_item(ROCK, false, false);
    let labels: Vec<String> = m.item_menu().into_iter().map(|e| e.label).collect();
    assert!(!labels.iter().any(|l| l.contains("Copy")), "{labels:?}");
    m.click_item(LEAF, true, false);
    let copy = |e: &sdc_gui::model::bulk::MenuEntry| e.action == MenuAction::CopyFromActive;
    assert!(m.item_menu().iter().any(copy), "two: it is offered");
}

#[test]
fn the_tile_menu_is_a_list_with_counts_and_reasons() {
    let d = tempfile::tempdir().unwrap();
    // ROCK is a PGPatcher PBR set, so Rename outputs is offered (Note HJ1).
    let mut m = pbr_opened(d.path());
    m.click_item(ROCK, false, false);
    m.click_item(LEAF, true, false);
    assert_eq!(m.menu_title(false), "2 textures selected");
    let menu = m.item_menu();
    let got: Vec<(MenuAction, &str)> = menu
        .iter()
        .map(|e| (e.action.clone(), e.label.as_str()))
        .collect();
    assert_eq!(
        got,
        vec![
            (MenuAction::EditSettings, "Edit settings for 2 selected"),
            (
                MenuAction::CopyFromActive,
                "Copy settings from leaf.png to 1 selected…"
            ),
            (MenuAction::ResetAll, "Reset all settings for 2 selected…"),
            // F3b D5: the rename entries are appended.
            (MenuAction::RenameInputs, "Rename inputs…  F2"),
            // One of the two sets qualifies, so the label is singular and carries the count (Note HJ1).
            (MenuAction::RenameOutputs, "Rename output (1)…"),
        ]
    );
    assert_eq!(
        menu[1].disabled.as_deref(),
        Some("leaf.png has no settings of its own")
    );
    assert_eq!(menu[2].disabled, None);
    m.run_menu(MenuAction::ResetAll);
    assert_eq!(
        m.dialog,
        Some(Dialog::ConfirmResetAll(strings(&[ROCK, LEAF])))
    );
}

#[test]
fn the_set_menu_offers_reset_over_members_and_one_entry_per_chip() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, rock, leaf) = two_sets(d.path());
    assert_eq!(m.menu_title(true), "2 sets selected");
    let menu = m.set_menu();
    for a in [MenuAction::EditSettings, MenuAction::ResetAll] {
        assert!(menu.iter().any(|e| e.action == a), "{a:?} in the menu");
    }
    let kinds: Vec<MenuAction> = menu
        .iter()
        .map(|e| e.action.clone())
        .filter(|a| matches!(a, MenuAction::SelectMembersOfKind(_)))
        .collect();
    assert_eq!(
        kinds,
        vec![
            MenuAction::SelectMembersOfKind(None),
            MenuAction::SelectMembersOfKind(Some(SlotKind::Diffuse)),
            MenuAction::SelectMembersOfKind(Some(SlotKind::Normal)),
            MenuAction::SelectMembersOfKind(Some(SlotKind::Rmaos)),
        ]
    );
    m.run_menu(MenuAction::ResetAll);
    let Some(Dialog::ConfirmResetAll(keys)) = m.dialog.clone() else {
        panic!("expected the reset confirm, got {:?}", m.dialog);
    };
    for k in [ROCK, NORMAL, RMAOS, LEAF] {
        assert!(keys.iter().any(|x| x == k), "{k} in {keys:?}");
    }
    assert_eq!(
        m.selected_sets(),
        vec![rock, leaf],
        "the menu keeps the selection"
    );
}

#[test]
fn a_picked_kind_that_left_after_a_replan_falls_back_to_all_visibly() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _, _) = two_sets(d.path());
    m.bulk.kind = Some(SlotKind::Normal);
    assert_eq!(m.bulk_targets(), strings(&[NORMAL]));
    m.decide(NORMAL, Answer::Subtype(Subtype::Diffuse));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let sets = m.selected_sets();
    let shown: Vec<Option<SlotKind>> = kind_chips(&m, &sets).iter().map(|c| c.kind).collect();
    assert!(!shown.contains(&Some(SlotKind::Normal)), "{shown:?}");
    let all = kind_chips(&m, &sets)[0].members.clone();
    assert_eq!(m.bulk_targets(), all, "no more than the chips show");
    assert_eq!(m.bulk.kind, None, "the chip row shows All");
}

/// The members of the set under `key`, from the views.
fn members_in(m: &AppModel, key: &str) -> Vec<String> {
    sdc_gui::model::sets::views(m)
        .iter()
        .find(|v| v.key == key)
        .unwrap()
        .members
        .clone()
}

/// Output order follows `set_keys`, then member order, whichever way the model lists the sets: both orders are
/// asked, so a version that walks the model's views returns one of them wrongly.
#[test]
fn members_of_keeps_first_seen_order_and_counts_a_shared_member_once() {
    let d = tempfile::tempdir().unwrap();
    let (m, rock, leaf) = two_sets(d.path());
    let (r, l) = (members_in(&m, &rock), members_in(&m, &leaf));
    let both = [r.clone(), l.clone()].concat();
    let rev = [l, r].concat();
    assert_ne!(both, rev, "guard: the two orders differ");
    let ask = |keys: &[&String]| {
        let keys: Vec<String> = keys.iter().map(|k| (*k).clone()).collect();
        members_of(&m, &keys, None)
    };
    assert_eq!(ask(&[&rock, &leaf]), both);
    assert_eq!(ask(&[&leaf, &rock]), rev);
    // A set named again adds nothing, wherever it comes.
    assert_eq!(ask(&[&leaf, &rock, &leaf, &rock]), rev);
}

#[test]
fn members_of_filters_by_kind() {
    let d = tempfile::tempdir().unwrap();
    let (m, rock, leaf) = two_sets(d.path());
    let keys = [leaf.clone(), rock.clone()];
    assert_eq!(
        members_of(&m, &keys, Some(SlotKind::Diffuse)),
        strings(&[LEAF, ROCK])
    );
    assert_eq!(
        members_of(&m, &keys, Some(SlotKind::Normal)),
        strings(&[NORMAL])
    );
    assert!(members_of(&m, &[leaf], Some(SlotKind::Normal)).is_empty());
}

#[test]
fn members_of_skips_unknown_set_keys_and_reads_a_duplicate_key_once() {
    let d = tempfile::tempdir().unwrap();
    let (m, rock, _) = two_sets(d.path());
    let keys = [
        "no/such/set".to_string(),
        rock.clone(),
        rock.clone(),
        String::new(),
    ];
    assert_eq!(members_of(&m, &keys, None), members_in(&m, &rock));
    assert!(members_of(&m, &["no/such/set".to_string()], None).is_empty());
}

/// The All chip is `members_of(None)` and each kind chip is `members_of(Some(kind))`, for the same sets in either
/// order.
#[test]
fn kind_chips_all_chip_equals_members_of_none() {
    let d = tempfile::tempdir().unwrap();
    let (m, rock, leaf) = two_sets(d.path());
    for keys in [[rock.clone(), leaf.clone()], [leaf.clone(), rock.clone()]] {
        let chips = kind_chips(&m, &keys);
        assert_eq!(chips[0].members, members_of(&m, &keys, None));
        for c in &chips[1..] {
            assert_eq!(c.members, members_of(&m, &keys, c.kind), "{:?}", c.kind);
        }
    }
    let dup = [leaf.clone(), rock.clone(), leaf];
    assert_eq!(kind_chips(&m, &dup)[0].members, members_of(&m, &dup, None));
}
