//! Note HH (Task 2): drag a helper onto a set to share it. The file stays where it is (its own set, or no set); the
//! target gets one `share` line, and nothing is copied. The set editor lists it with Stop sharing, the helper panel
//! says where else it goes.
use crate::support;
use eframe::egui;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use engine::config::RawMap;
use engine::pack::ChannelSource;
use sdc_gui::model::items::{helper_target_text, ItemKind, ItemStatus};
use sdc_gui::model::pack_fills::channel_helpers;
use sdc_gui::model::sets::{set_views, DropChoice, DropOutcome, SetView, SlotKind};
use sdc_gui::model::{AppModel, Selection};
use std::path::{Path, PathBuf};
use support::idle;
use support::*;

const AO: &str = "a/rock_ao.png";
const A: &str = "a/rock";
const B: &str = "b/stone";
const RMAOS: &str = "b/stone_rmaos";

/// Task 1's fixture: set `a` (rock, rock_ao) and set `b` (stone, stone_roughness).
fn ab(dir: &Path) -> AppModel {
    support::textures_fixture(
        dir,
        &["a/rock.png", AO, "b/stone.png", "b/stone_roughness.png"],
        "",
    )
}

fn view(m: &AppModel, id: &str) -> SetView {
    set_views(m)
        .into_iter()
        .find(|v| v.id == id)
        .unwrap_or_else(|| panic!("no set {id}"))
}

fn has_view(m: &AppModel, id: &str) -> bool {
    set_views(m).iter().any(|v| v.id == id)
}

fn share_line(m: &AppModel, id: &str) -> Vec<String> {
    m.sets_doc
        .as_ref()
        .unwrap()
        .entries()
        .iter()
        .find(|e| e.id == id)
        .map(|e| e.share.clone())
        .unwrap_or_default()
}

fn sets_text(m: &AppModel) -> String {
    m.sets_doc.as_ref().unwrap().text()
}

/// The paths of `packed`'s recipe sources.
fn sources(m: &AppModel, packed: &str) -> Vec<PathBuf> {
    let i = m.item(packed).unwrap_or_else(|| panic!("no item {packed}"));
    let p = i
        .job
        .as_ref()
        .and_then(|j| j.pack.as_ref())
        .expect("a recipe");
    p.sources.iter().map(|s| s.path.clone()).collect()
}

fn holds(m: &AppModel, packed: &str, file: &str) -> bool {
    sources(m, packed).iter().any(|p| p.ends_with(file))
}

/// Every file under `dir` but the project documents.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                todo.push(p);
            } else if p.extension().is_none_or(|x| x != "toml") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn share(m: &mut AppModel) {
    assert_eq!(m.drop_choice(AO, B, DropChoice::Share), DropOutcome::Joined);
    idle(m);
}

/// `ab` with rock_ao moved out to no set.
fn no_set_ao(dir: &Path) -> AppModel {
    let mut m = ab(dir);
    m.remove_member(A, AO).expect("removed");
    idle(&mut m);
    assert!(m.is_no_set(AO));
    m
}

// ---- the drop ----

/// Note JW5 (A7-1): a helper is shared, never duplicated, wherever it comes from.
#[test]
fn a_helper_is_never_duplicated() {
    use sdc_gui::model::sets::HELPER_DUPLICATE;
    let d = tempfile::tempdir().unwrap();
    let mut m = ab(d.path());
    assert_eq!(m.drop_choices(AO), [DropChoice::Move, DropChoice::Share]);
    assert_eq!(
        m.drop_choices("a/rock.png"),
        [DropChoice::Move, DropChoice::Share, DropChoice::Duplicate]
    );
    let before = files_under(d.path());
    assert_eq!(
        m.drop_choice(AO, B, DropChoice::Duplicate),
        DropOutcome::Refused(HELPER_DUPLICATE.into())
    );
    assert_eq!(
        m.drop_replace(
            AO,
            B,
            DropChoice::Duplicate,
            SlotKind::Rmaos,
            &sdc_gui::model::sets::SlotFill::Empty
        ),
        Err(HELPER_DUPLICATE.to_string())
    );
    // A helper without a raw role still has no slot and cannot be shared as a file.
    m.items.iter_mut().find(|i| i.key == AO).unwrap().helper = None;
    assert_eq!(
        m.drop_choice(AO, B, DropChoice::Share),
        DropOutcome::Refused("Only a raw helper can be shared as a file.".into())
    );
    assert_eq!(m.drop_choices(AO), [DropChoice::Move, DropChoice::Share]);
    assert_eq!(
        m.drop_choice(AO, B, DropChoice::Duplicate),
        DropOutcome::Refused(HELPER_DUPLICATE.into())
    );
    assert_eq!(files_under(d.path()), before, "no file is copied");
}

#[test]
fn share_writes_one_line_and_no_file() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ab(d.path());
    let root = m.root.clone().unwrap();
    let before = files_under(&root);
    share(&mut m);
    assert_eq!(share_line(&m, B), [AO]);
    assert!(view(&m, A).members.iter().any(|k| k == AO), "still in a");
    assert!(
        !view(&m, B).members.iter().any(|k| k == AO),
        "no member of b"
    );
    assert_eq!(files_under(&root), before, "no file written");
}

#[test]
fn the_share_reaches_the_plan() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ab(d.path());
    assert!(!holds(&m, RMAOS, AO));
    share(&mut m);
    assert!(holds(&m, RMAOS, AO), "{:?}", sources(&m, RMAOS));
    assert_eq!(view(&m, B).shared_helpers, [AO]);
    assert!(view(&m, A).shared_helpers.is_empty());
}

#[test]
fn a_lone_helper_still_moves() {
    // A lone cs AO packs an `_rmaos`, so its set has two members; a lone `_opacity` packs nothing.
    let d = tempfile::tempdir().unwrap();
    let mut m = support::textures_fixture(
        d.path(),
        &["a/rock_opacity.png", "b/stone.png", "b/stone_roughness.png"],
        "",
    );
    let op = "a/rock_opacity.png";
    let own = set_views(&m)
        .into_iter()
        .find(|v| v.members.iter().any(|k| k == op))
        .expect("its own set");
    assert_eq!(own.members, [op], "alone in its set");
    assert_eq!(
        m.drop_on_set(op, B),
        DropOutcome::Joined,
        "moved, no question"
    );
    idle(&mut m);
    assert!(view(&m, B).members.iter().any(|k| k == op));
    assert!(share_line(&m, B).is_empty());
}

#[test]
fn a_helper_from_a_real_set_asks() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ab(d.path());
    assert_eq!(
        m.drop_on_set(AO, B),
        DropOutcome::AskChoice { from: A.into() }
    );
    // Share is allowed for it (a raw map, so no finished output to borrow).
    share(&mut m);
}

#[test]
fn a_no_set_helper_asks_and_shares() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_set_ao(d.path());
    assert_eq!(
        m.drop_on_set(AO, B),
        DropOutcome::AskChoice {
            from: "no set".into()
        }
    );
    share(&mut m);
    assert_eq!(share_line(&m, B), [AO]);
    assert!(m.is_no_set(AO), "still in no set");
    assert!(
        set_views(&m)
            .iter()
            .all(|v| !v.members.iter().any(|k| k == AO)),
        "no card holds it"
    );
    let ch = &m
        .item(RMAOS)
        .unwrap()
        .job
        .as_ref()
        .unwrap()
        .pack
        .as_ref()
        .unwrap()
        .channels[2];
    assert!(
        matches!(ch, ChannelSource::Source { path, .. } if path.ends_with(AO)),
        "{ch:?}"
    );
}

#[test]
fn a_no_set_helper_can_still_move() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_set_ao(d.path());
    // Shared first: the move takes the share line with it (Note HH6).
    share(&mut m);
    assert_eq!(m.drop_choice(AO, B, DropChoice::Move), DropOutcome::Joined);
    idle(&mut m);
    assert!(!m.is_no_set(AO));
    assert!(view(&m, B).members.iter().any(|k| k == AO));
    assert!(share_line(&m, B).is_empty(), "{}", sets_text(&m));
}

#[test]
fn a_plain_no_set_texture_still_moves() {
    let d = tempfile::tempdir().unwrap();
    let mut m =
        support::textures_fixture(d.path(), &["a/rock.png", "a/rock_n.png", "b/stone.png"], "");
    m.remove_member(A, "a/rock_n.png").unwrap();
    idle(&mut m);
    assert!(m.is_no_set("a/rock_n.png"));
    assert_eq!(m.drop_on_set("a/rock_n.png", B), DropOutcome::Joined);
    idle(&mut m);
    assert!(view(&m, B).members.iter().any(|k| k == "a/rock_n.png"));
}

#[test]
fn an_empty_set_refuses_a_share() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ab(d.path());
    m.edit_docs("t", None, true, |_, s| s.create_set("e/empty"));
    idle(&mut m);
    assert!(has_view(&m, "e/empty"));
    let before = sets_text(&m);
    assert_eq!(
        m.drop_choice(AO, "e/empty", DropChoice::Share),
        DropOutcome::Refused("e/empty has no texture of its own; move one in first".into())
    );
    assert_eq!(sets_text(&m), before);
}

#[test]
fn a_finished_texture_still_borrows() {
    let d = tempfile::tempdir().unwrap();
    // `c` has no RMAOS of its own, so the borrow needs no replace.
    let mut m = support::textures_fixture(d.path(), &["a/rock.png", AO, "c/slab.png"], "");
    assert_eq!(
        m.drop_choice("a/rock_rmaos", "c/slab", DropChoice::Share),
        DropOutcome::Joined
    );
    idle(&mut m);
    let e = m.sets_doc.as_ref().unwrap().entries();
    let slab = e.iter().find(|e| e.id == "c/slab").expect("c's entry");
    let n = SlotKind::Rmaos.slot_number().unwrap();
    assert_eq!(
        slab.borrow,
        [(n, A.to_string())].into(),
        "borrow.slot{n} = a/rock"
    );
    assert!(slab.share.is_empty());
}

#[test]
fn a_share_on_its_own_set_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ab(d.path());
    let before = sets_text(&m);
    assert_eq!(m.drop_choice(AO, A, DropChoice::Share), DropOutcome::Joined);
    assert_eq!(sets_text(&m), before);
    // A no-set helper on the set its name puts it in (where Back to its automatic set returns it) writes nothing.
    let mut m = no_set_ao(d.path().join("n").as_path());
    let before = sets_text(&m);
    assert_eq!(m.drop_choice(AO, A, DropChoice::Share), DropOutcome::Joined);
    assert_eq!(sets_text(&m), before);
}

#[test]
fn a_share_line_naming_a_member_draws_no_row() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ab(d.path());
    m.edit_docs("t", None, true, |_, s| s.add_share(A, AO));
    idle(&mut m);
    assert_eq!(share_line(&m, A), [AO], "the hand-written line");
    assert!(view(&m, A).shared_helpers.is_empty());
}

#[test]
fn stop_sharing_what_is_not_shared_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ab(d.path());
    let steps = m.history.undo.len();
    assert_eq!(
        m.stop_sharing(B, AO),
        Err("b/stone does not share rock_ao.png".into())
    );
    assert_eq!(m.history.undo.len(), steps, "no undo step");
}

#[test]
fn stop_sharing_takes_a_line_in_another_case() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ab(d.path());
    m.edit_docs("t", None, true, |_, s| s.add_share(B, "A/Rock_AO.png"));
    idle(&mut m);
    assert_eq!(view(&m, B).shared_helpers, [AO]);
    m.stop_sharing(B, AO).expect("stopped");
    idle(&mut m);
    assert!(share_line(&m, B).is_empty(), "{}", sets_text(&m));
    assert!(view(&m, B).shared_helpers.is_empty());
}

#[test]
fn a_non_helper_still_cannot_be_shared() {
    // Pins of `choice_allowed`: a file with no slot that is no helper, and a no-set texture.
    let d = tempfile::tempdir().unwrap();
    let mut m = support::textures_fixture(
        d.path(),
        &[
            "a/rock.png",
            "a/rock_n.png",
            AO,
            "b/stone.png",
            "b/iron_ore.png",
        ],
        "",
    );
    assert!(!m.item("b/iron_ore.png").unwrap().helper.is_some());
    assert!(matches!(
        m.drop_choice("b/iron_ore.png", A, DropChoice::Share),
        DropOutcome::Refused(r) if r.starts_with("only a finished texture can be shared")
    ));
    m.remove_member(A, "a/rock_n.png").unwrap();
    idle(&mut m);
    assert_eq!(
        m.drop_choice("a/rock_n.png", B, DropChoice::Share),
        DropOutcome::Refused("the texture is in no set".into())
    );
}

#[test]
fn a_helper_no_set_uses_reads_not_used() {
    // b's own `stone_ao.png` sorts before `z/rock_ao.tga` and takes the channel; `z`'s `rock_ao.png` takes its own.
    let d = tempfile::tempdir().unwrap();
    let tga = "z/rock_ao.tga";
    let mut m = support::textures_fixture(
        d.path(),
        &[
            "z/rock.png",
            "z/rock_ao.png",
            tga,
            "b/stone.png",
            "b/stone_roughness.png",
            "b/stone_ao.png",
        ],
        "",
    );
    m.edit_docs("t", None, true, |_, s| s.add_share(B, tga));
    idle(&mut m);
    let h = m.item(tga).unwrap().helper.clone().expect("a helper");
    assert_eq!(h.shared_with.len(), 1, "shared with b");
    assert!(sdc_gui::model::items::used_by(&h).is_none());
    let text = helper_target_text(&h);
    assert!(text.starts_with("not used"), "{text}");
}

/// Note NW4 (review I3): the sharing set's miss of a hand-set target never shows under the home set's fill.
#[test]
fn a_sharing_sets_skipped_target_is_not_shown_under_the_home_sets_fill() {
    let d = tempfile::tempdir().unwrap();
    let helper = "a/rock_opacity.png";
    let mut m = support::textures_fixture(
        d.path(),
        &["a/rock.png", "a/rock_n.png", helper, "b/stone.png"],
        "[files.\"a/rock_opacity.png\"]\nhelper.fills = [\"diffuse.a\", \"n.a\"]\n",
    );
    m.edit_docs("t", None, true, |_, s| s.add_share(B, helper));
    idle(&mut m);
    let h = m.item(helper).unwrap().helper.clone().expect("a helper");
    assert_eq!(h.shared_with.len(), 1, "shared with b");
    // Both land in its own set; the sharing set has a colour texture but no `_n`.
    let alpha = |a| engine::helper::FillTarget::Alpha(a);
    assert!(
        h.fills.contains(&alpha(engine::helper::AlphaTarget::N)),
        "{h:#?}"
    );
    assert!(
        h.fills
            .contains(&alpha(engine::helper::AlphaTarget::Diffuse)),
        "{h:#?}"
    );
    assert!(h.skipped_targets.is_empty(), "{h:#?}");
}

#[test]
fn a_share_survives_reopen() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ab(d.path());
    share(&mut m);
    m.sets_doc.as_mut().unwrap().save(true).unwrap();
    let again = opened_as_the_app(m.root.clone().unwrap(), d.path().join("export"));
    assert_eq!(share_line(&again, B), [AO]);
    assert_eq!(view(&again, B).shared_helpers, [AO]);
    assert!(holds(&again, RMAOS, AO));
}

#[test]
fn stop_sharing_removes_the_line() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ab(d.path());
    share(&mut m);
    m.stop_sharing(B, AO).expect("stopped");
    idle(&mut m);
    assert!(share_line(&m, B).is_empty());
    // The emptied key goes with the line.
    assert!(!toml_has_key(&sets_text(&m), "share"), "{}", sets_text(&m));
    assert!(!sets_text(&m).contains(AO), "{}", sets_text(&m));
    assert!(!holds(&m, RMAOS, AO));
    assert!(view(&m, B).shared_helpers.is_empty());
}

#[test]
fn a_read_only_doc_refuses() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ab(d.path());
    share(&mut m);
    m.sets_doc.as_mut().unwrap().save(true).unwrap();
    let root = m.root.clone().unwrap();
    std::fs::write(root.join("sdc-project.toml"), "[[sets]\nbroken").unwrap();
    m.reload_documents();
    idle(&mut m);
    assert!(m.sets_doc.as_ref().unwrap().read_only());
    assert!(
        matches!(m.drop_choice(AO, B, DropChoice::Share), DropOutcome::Refused(r) if r.starts_with("sdc-project.toml is read-only"))
    );
    assert!(m
        .stop_sharing(B, AO)
        .is_err_and(|e| e.starts_with("sdc-project.toml is read-only")));
}

#[test]
fn a_deleted_shared_file_clears_with_info() {
    // In no set (its no-set entry goes too, HF1) and in a real set.
    for no_set in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = if no_set {
            no_set_ao(d.path())
        } else {
            ab(d.path())
        };
        share(&mut m);
        std::fs::remove_file(m.root.clone().unwrap().join(AO)).unwrap();
        m.reload_changed();
        idle(&mut m);
        idle(&mut m);
        assert!(share_line(&m, B).is_empty(), "{no_set}: {}", sets_text(&m));
        assert!(
            m.messages
                .entries()
                .any(|e| e.severity == sdc_gui::model::messages::Severity::Info
                    && e.text.contains("rock_ao.png")
                    && e.text.contains(B)),
            "{no_set}"
        );
        assert!(view(&m, B).missing.is_empty(), "{no_set}: no red row");
        assert!(m.item(RMAOS).is_some(), "{no_set}: the plan succeeded");
    }
}

#[test]
fn channel_pick_leaves_the_shared_stem_alone() {
    let d = tempfile::tempdir().unwrap();
    let mut m = textures_fixture(
        d.path(),
        &["x_roughness.png", "x_ao.png", "x_ao.tga"],
        "[files.x_ao]\nhelper.invert = true\n",
    );
    let source = |m: &AppModel, name: &str| {
        let ch = &m
            .item("x_rmaos")
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .pack
            .as_ref()
            .unwrap()
            .channels[2];
        assert!(
            matches!(ch, ChannelSource::Source { path, .. } if path.ends_with(name)),
            "{ch:?}"
        );
    };
    source(&m, "x_ao.png");
    m.set_channel_helper("x_rmaos", 2, Some("x_ao.tga"));
    idle(&mut m);
    let p = m.project.as_ref().unwrap();
    assert_eq!(p.file_value("x_ao", "helper.fills"), None, "{}", p.text());
    source(&m, "x_ao.tga");
}

#[test]
fn adding_a_target_keeps_the_automatic_fuzz_green() {
    use engine::helper::FillTarget;
    let d = tempfile::tempdir().unwrap();
    let mask = "x_mask.png";
    let mut m = textures_fixture(
        d.path(),
        &["x.png", "x_roughness.png", mask],
        "[files.\"x_mask.png\"]\nhelper.role = 'fuzz'\n",
    );
    let before = m.project.as_ref().unwrap().text();
    let target = |channel| FillTarget::Packed {
        suffix: "rfaos",
        channel,
    };
    let h = m.item(mask).unwrap().helper.as_ref().unwrap();
    let mut fills = m.current_fills(mask, h);
    assert_eq!(fills, [target(1)]);
    assert!(h.options.contains(&target(2)));
    fills.push(target(2));
    m.set_helper_fills(mask, Some(fills));
    idle(&mut m);
    let h = m.item(mask).unwrap().helper.as_ref().unwrap();
    assert!(h.skipped_targets.is_empty(), "{:?}", h.skipped_targets);
    let pack = m
        .item("x_rfaos")
        .unwrap()
        .job
        .as_ref()
        .unwrap()
        .pack
        .as_ref()
        .unwrap();
    for ch in &pack.channels[1..=2] {
        assert!(
            matches!(ch, ChannelSource::Source { path, .. } if path.ends_with(mask)),
            "{ch:?}"
        );
    }
    m.undo();
    idle(&mut m);
    assert_eq!(m.project.as_ref().unwrap().text(), before);
}

#[test]
fn the_picker_offers_a_shared_helper() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ab(d.path());
    let listed = |m: &AppModel| -> Vec<String> {
        channel_helpers(m, RMAOS)
            .into_iter()
            .map(|(k, ..)| k)
            .collect()
    };
    assert!(!listed(&m).iter().any(|k| k == AO));
    share(&mut m);
    assert!(listed(&m).iter().any(|k| k == AO), "{:?}", listed(&m));
    m.set_channel_helper(RMAOS, 2, Some(AO));
    idle(&mut m);
    let text = m.project.as_ref().unwrap().text();
    assert!(
        text.contains("[files.\"a/rock_ao.png\"]") && text.contains("rmaos.b"),
        "{text}"
    );
}

#[test]
fn an_edit_on_the_helper_refreshes_the_target() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ab(d.path());
    share(&mut m);
    m.set_helper_invert(AO, true);
    idle(&mut m);
    let ch = &m
        .item(RMAOS)
        .unwrap()
        .job
        .as_ref()
        .unwrap()
        .pack
        .as_ref()
        .unwrap()
        .channels[2];
    assert!(
        matches!(ch, ChannelSource::Source { path, invert: true, .. } if path.ends_with(AO)),
        "{ch:?}"
    );
}

#[test]
fn a_share_keeps_a_waiting_sets_card() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::textures_fixture(d.path(), &["a/rock.png", AO, "b/iron_ore.png"], "");
    let ore = "b/iron_ore.png";
    assert!(m.item(ore).unwrap().waiting, "precondition: it waits");
    let key = m.item(ore).unwrap().set_key.clone().unwrap();
    assert!(set_views(&m).iter().all(|v| v.key != key), "no card");
    m.edit_docs("t", None, true, |_, s| s.add_share("b/iron_ore", AO));
    idle(&mut m);
    assert!(set_views(&m).iter().any(|v| v.key == key), "the card shows");
    assert!(m.item(ore).unwrap().waiting, "the member still waits (GY1)");
}

#[test]
fn export_set_does_not_pull_in_the_helpers_set() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ab(d.path());
    share(&mut m);
    let b = view(&m, B).key;
    m.export_sets([b.clone()].into(), "Export set b/stone".into());
    let keys = m.export_scope().expect("a scope").keys.clone();
    assert_eq!(keys, [b].into());
    // E3: a scoped export opens its Review; b asks nothing, so Review's Export is open and writes.
    assert!(m.review.is_some(), "{:?}", m.dialog);
    assert!(
        m.review_gate().is_ok(),
        "b asks nothing: {:?}",
        m.review_gate()
    );
    m.export_from_review();
    idle(&mut m);
    // A shared AO next to a roughness makes `b` a PBR set, so it writes under `textures/pbr/`.
    let written = files_under(&m.export_root());
    let named = |n: &str| written.iter().any(|p| p.ends_with(n));
    assert!(named("stone_rmaos.dds"), "{written:?}");
    assert!(
        !named("rock.dds") && !named("rock_rmaos.dds"),
        "a is not in the run: {written:?}"
    );
}

#[test]
fn the_helper_row_says_where_it_goes() {
    // A lone opacity map fills nothing in its own set, so the share is all it does.
    let d = tempfile::tempdir().unwrap();
    let op = "a/rock_opacity.png";
    let mut m = support::textures_fixture(
        d.path(),
        &[op, "b/stone.png", "b/stone_roughness.png"],
        "[files.\"a/rock_opacity.png\"]\nhelper.fills = [\"diffuse.a\"]\n",
    );
    m.edit_docs("t", None, true, |_, s| s.add_share(B, op));
    idle(&mut m);
    let i = m.item(op).unwrap();
    let h = i.helper.clone().expect("a helper");
    assert!(h.fills.is_empty(), "{:?}", h.fills);
    assert_eq!(helper_target_text(&h), "used by stone");
    assert!(
        matches!(i.status, ItemStatus::PackedInto(_)),
        "{:?}",
        i.status
    );
}

/// `a`'s roughness shared into `c/slab`: both sets pack an `_rmaos` from it.
fn shared_roughness(dir: &Path) -> AppModel {
    let rough = "a/rock_roughness.png";
    let mut m = support::textures_fixture(dir, &["a/rock.png", rough, "c/slab.png"], "");
    assert_eq!(
        m.drop_choice(rough, "c/slab", DropChoice::Share),
        DropOutcome::Joined
    );
    idle(&mut m);
    m
}

/// The packed job writing `name`, whatever its item key.
fn packed_job<'a>(m: &'a AppModel, name: &str) -> &'a engine::policy::ResolvedJob {
    m.items
        .iter()
        .filter_map(|i| i.job.as_ref())
        .find(|j| j.pack.is_some() && j.output.ends_with(name))
        .unwrap_or_else(|| panic!("no packed job writes {name}"))
}

/// Note PY7: each set's packed output is its own item, keyed under its own set's name.
#[test]
fn a_shared_roughness_gives_each_set_its_own_packed_item() {
    let d = tempfile::tempdir().unwrap();
    let m = shared_roughness(d.path());
    let out = |key: &str| {
        let i = m.item(key).unwrap_or_else(|| panic!("no item {key}"));
        assert_eq!(i.kind, ItemKind::Packed, "{key}");
        i.job.as_ref().unwrap().output.clone()
    };
    assert!(out("a/rock_rmaos").ends_with("a/rock_rmaos.dds"));
    let slab = out("c/slab_rmaos");
    assert!(slab.ends_with("c/slab_rmaos.dds"), "{slab:?}");
    let members = |id: &str| view(&m, id).members;
    assert!(
        members(A).iter().any(|k| k == "a/rock_rmaos"),
        "{:?}",
        members(A)
    );
    assert!(
        !members(A).iter().any(|k| k == "c/slab_rmaos"),
        "{:?}",
        members(A)
    );
    assert!(
        members("c/slab").iter().any(|k| k == "c/slab_rmaos"),
        "{:?}",
        members("c/slab")
    );
    assert!(
        !members("c/slab").iter().any(|k| k == "a/rock_rmaos"),
        "{:?}",
        members("c/slab")
    );
}

/// Note HS2 regression: a fill written under the sharing set's packed key reaches that set's job.
#[test]
fn a_fill_on_a_sharing_sets_packed_output_reaches_the_engine() {
    let d = tempfile::tempdir().unwrap();
    let mut m = shared_roughness(d.path());
    m.set_pack_fill("c/slab_rmaos", RawMap::Ao, Some(200));
    idle(&mut m);
    assert_eq!(
        packed_job(&m, "c/slab_rmaos.dds")
            .pack
            .as_ref()
            .unwrap()
            .channels[2],
        ChannelSource::Fill {
            role: RawMap::Ao,
            code: 200
        }
    );
}

/// Note HS11 with HS2: the sharing set's packed item `c/slab_rmaos` names no file's automatic set, so it does not
/// block renaming a set to `a/slab`.
#[test]
fn a_shared_packed_item_does_not_block_a_rename() {
    let d = tempfile::tempdir().unwrap();
    let mut m = shared_roughness(d.path());
    assert!(m.item("c/slab_rmaos").is_some(), "precondition");
    assert_eq!(m.rename_set(A, "a/slab"), Ok(()));
}

/// Final review Issue 2: both sets' packed outputs export, each to its own set's folder, with no collision row and no
/// Review block.
#[test]
fn a_shared_roughness_exports_both_packed_outputs() {
    let d = tempfile::tempdir().unwrap();
    let mut m = shared_roughness(d.path());
    m.export_clicked();
    assert!(m.review.is_none(), "no Review block");
    assert!(m.dialog.is_none(), "{:?}", m.dialog);
    idle(&mut m);
    let written = files_under(&m.export_root());
    for tail in ["a/rock_rmaos.dds", "c/slab_rmaos.dds"] {
        assert!(written.iter().any(|p| p.ends_with(tail)), "{written:?}");
    }
    assert!(
        sdc_gui::model::pbr_export::path_collisions(&m).is_empty(),
        "{:?}",
        sdc_gui::model::pbr_export::path_collisions(&m)
    );
}

/// Final review Issue 2: a sharing set's packed output is named after the set (`DefaultOutputs::key`), so an output
/// name moves it to `c/maple_m`, not to the helper's folder under the helper's name.
#[test]
fn an_output_name_on_a_sharing_set_names_its_packed_output() {
    let d = tempfile::tempdir().unwrap();
    let mut m = shared_roughness(d.path());
    m.set_target(engine::config::Target::Vanilla);
    idle(&mut m);
    complex_material(&mut m, "c/slab");
    complex_material(&mut m, "a/rock");
    seed_output_name(&mut m, "c/slab", "maple");
    seed_output_name(&mut m, A, "boulder");
    let paths = sdc_gui::model::sets::engine_inputs(&m).1;
    let packed = |set: &str| {
        paths
            .iter()
            .find(|(k, _)| matches!(k, engine::sets::OutputKey::Packed { set: s, .. } if s == set))
            .map(|(_, p)| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|| panic!("no packed path for {set}: {paths:?}"))
    };
    assert!(packed("c/slab").ends_with("c/maple_m.dds"), "{paths:?}");
    assert!(packed(A).ends_with("a/boulder_m.dds"), "{paths:?}");
}

// ---- the UI ----

fn harness(m: AppModel, w: f32) -> Harness<'static, AppModel> {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(w, 900.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    h.run();
    h
}

fn editing_b(dir: &Path, helper: &str) -> AppModel {
    let mut m = support::textures_fixture(
        dir,
        &["a/rock.png", helper, "b/stone.png", "b/stone_roughness.png"],
        "",
    );
    assert_eq!(
        m.drop_choice(helper, B, DropChoice::Share),
        DropOutcome::Joined
    );
    idle(&mut m);
    let key = view(&m, B).key;
    m.select_set(&key);
    m
}

/// Note JW3 (A5-1): a shared-helper row is outlined in the strong text colour with the link mark, never amber.
#[test]
fn a_shared_helper_row_is_outlined_neutral_with_the_link_mark() {
    let d = tempfile::tempdir().unwrap();
    let mut h = harness(editing_b(d.path(), AO), 1100.0);
    h.get_by_role_and_label(Role::Button, "Stop sharing rock_ao.png")
        .scroll_to_me();
    h.run();
    h.run();
    let centre = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre");
    let name = h
        .query_all_by_label("rock_ao.png (shared)")
        .map(|n| n.rect())
        .find(|r| centre.contains(r.center()))
        .expect("the row's name");
    let strong = h.ctx.global_style().visuals.strong_text_color();
    let shapes = shapes(&h);
    let stop = h
        .get_by_role_and_label(Role::Button, "Stop sharing rock_ao.png")
        .rect();
    let row = shapes
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Rect(r)
                if r.stroke.width == 1.0
                    && r.rect.contains_rect(name)
                    && r.rect.contains_rect(stop)
                    && r.rect.height() <= name.height().max(stop.height()).max(20.0) + 6.0 =>
            {
                Some(r)
            }
            _ => None,
        })
        .min_by(|a, b| a.rect.area().total_cmp(&b.rect.area()))
        .expect("the shared row outline");
    assert_eq!(row.stroke.color, strong);
    let right = name.left() - h.ctx.global_style().spacing.item_spacing.x;
    let mark = egui::Rect::from_center_size(
        egui::pos2(right - 6.0, name.center().y),
        egui::Vec2::splat(12.0),
    );
    assert!(row.rect.contains_rect(mark));
    assert_eq!(
        shapes
            .iter()
            .filter(|s| matches!(s, egui::Shape::Circle(c)
        if c.stroke.width == 1.5 && c.stroke.color == strong && mark.contains(c.center)))
            .count(),
        2
    );
}

#[test]
fn the_target_lists_the_shared_helper_with_stop() {
    let d = tempfile::tempdir().unwrap();
    let m = editing_b(d.path(), AO);
    let mut h = harness(m, 1100.0);
    let centre = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre");
    assert!(
        h.query_all_by_label_contains("rock_ao.png")
            .any(|n| centre.contains(n.rect().center())),
        "a row names it in the editor"
    );
    // Below the slot rows: scrolled into view first, as a user would.
    h.get_by_role_and_label(Role::Button, "Stop sharing rock_ao.png")
        .scroll_to_me();
    h.run();
    h.run();
    // A pointer click: the ✕ must not sit under the editor's scroll bar.
    h.get_by_role_and_label(Role::Button, "Stop sharing rock_ao.png")
        .click();
    h.run();
    h.run();
    let m = h.state_mut();
    idle(m);
    assert!(share_line(m, B).is_empty(), "{}", sets_text(m));
}

#[test]
fn a_click_on_the_row_selects_the_helper() {
    let d = tempfile::tempdir().unwrap();
    let m = editing_b(d.path(), AO);
    let mut h = harness(m, 1100.0);
    let centre = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre");
    let stop = h.get_by_role_and_label(Role::Button, "Stop sharing rock_ao.png");
    stop.scroll_to_me();
    h.run();
    h.run();
    let stop = h
        .get_by_role_and_label(Role::Button, "Stop sharing rock_ao.png")
        .rect();
    let name = h
        .query_all_by_label("rock_ao.png (shared)")
        .map(|n| n.rect())
        .find(|r| centre.contains(r.center()))
        .expect("the row's name");
    // The blank between the name and the ✕: neither widget, only the row.
    let at = egui::pos2((name.max.x + stop.min.x) / 2.0, stop.center().y);
    assert!(name.max.x + 4.0 < stop.min.x, "a gap to click");
    h.hover_at(at);
    h.run();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        });
    }
    // The set editor waits out a double click before it selects.
    for _ in 0..60 {
        h.run_steps(1);
        if h.state().selection == Selection::Item(AO.into()) {
            break;
        }
    }
    assert_eq!(h.state().selection, Selection::Item(AO.into()));
    assert_eq!(share_line(h.state(), B), [AO], "a row click edits nothing");
}

#[test]
fn the_helper_panel_lists_where_it_goes() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ab(d.path());
    share(&mut m);
    let b = view(&m, B).key;
    m.select_item(AO);
    let mut h = harness(m, 1100.0);
    h.get_by_label("Shared with");
    // egui names a link by its text (role Label); the set card's own label is "Set b/stone, …".
    let centre = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre");
    h.query_all_by_label(B)
        .find(|n| centre.contains(n.rect().center()))
        .expect("the link in the panel")
        .click();
    h.run();
    assert_eq!(h.state().selection, Selection::Set(b));
}

/// Note HI16: the tick's hover says which other sets use the file; unticked, none of them does.
#[test]
fn a_shared_helpers_tick_names_the_sets() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ab(d.path());
    share(&mut m);
    let packed_with_ao = |m: &AppModel| -> Vec<String> {
        m.items
            .iter()
            .filter(|i| i.job.as_ref().is_some_and(|j| j.pack.is_some()))
            .filter(|i| holds(m, &i.key, "rock_ao.png"))
            .map(|i| i.key.clone())
            .collect()
    };
    assert!(holds(&m, RMAOS, AO));
    assert!(
        packed_with_ao(&m).len() >= 2,
        "a and b both use it: {:?}",
        packed_with_ao(&m)
    );
    m.select_item(AO);
    let mut h = harness(m, 1100.0);
    h.get_by_role_and_label(Role::CheckBox, "Helper").hover();
    h.run();
    assert!(h
        .query_by_label_contains("Also used by 1 other set")
        .is_some());
    h.get_by_role_and_label(Role::CheckBox, "Helper").click();
    h.run();
    let m = h.state_mut();
    idle(m);
    assert_eq!(
        m.project.as_ref().unwrap().file_value(AO, "helper.role"),
        Some(serde_json::json!("none"))
    );
    assert!(packed_with_ao(m).is_empty(), "{:?}", packed_with_ao(m));
    assert_eq!(share_line(m, B), [AO], "the share line stays");
}

#[test]
fn the_row_stays_inside_the_column() {
    let d = tempfile::tempdir().unwrap();
    let long =
        "a/rock_with_a_name_long_enough_to_need_truncation_at_eleven_hundred_points_wide_ao.png";
    let m = editing_b(d.path(), long);
    let h = harness(m, 1100.0);
    let centre = sdc_gui::ui::centre_rect(&h.ctx).expect("the centre");
    let name = long.rsplit('/').next().unwrap();
    let stop_name = format!("Stop sharing {name}");
    let stop = h.get_by_role_and_label(Role::Button, &stop_name).rect();
    let mut rects: Vec<egui::Rect> = h
        .query_all_by_label_contains("rock_with_a_name")
        .map(|n| n.rect())
        .filter(|r| r.min.x < centre.max.x && r.min.x >= centre.min.x)
        .collect();
    rects.push(stop);
    assert!(rects.len() >= 2, "the row's name and its button");
    for r in rects {
        assert!(
            r.max.x <= centre.max.x,
            "ends at {} past {}",
            r.max.x,
            centre.max.x
        );
    }
}

#[test]
fn a_helper_row_drags_onto_a_card() {
    let d = tempfile::tempdir().unwrap();
    let m = no_set_ao(d.path());
    let mut h = harness(m, 1500.0);
    let row = h
        .query_all_by_role(Role::Button)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Helper rock_ao.png:"))
        })
        .expect("the helper row")
        .rect();
    let sets = support::panel(&h.ctx, "sets");
    let card = h
        .query_all_by_label(B)
        .map(|n| n.rect())
        .find(|r| sets.contains(r.center()))
        .expect("stone's card");
    let at = row.center();
    let press = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    h.hover_at(at);
    h.run();
    h.event(press(at, true));
    h.run();
    let to = card.center();
    for step in 1..=6 {
        let p = at + (to - at) * (step as f32 / 6.0);
        h.event(egui::Event::PointerMoved(p));
        h.run_steps(2);
    }
    h.event(press(to, false));
    h.run_steps(3);
    h.get_by_label("rock_ao.png is in no set");
    assert!(h
        .query_by_label("Duplicate the source for this set")
        .is_none());
    // The dialog's Share goes through `drop_choice`: the line is written.
    h.get_by_role_and_label(Role::Button, "Share (use this file here too, no copy)")
        .click();
    h.run();
    let m = h.state_mut();
    idle(m);
    assert_eq!(share_line(m, B), [AO]);
    assert!(m.is_no_set(AO));
}

/// A click on a Textures-column helper row still selects it, now that the row also drags.
#[test]
fn a_click_on_a_helper_row_still_selects() {
    let d = tempfile::tempdir().unwrap();
    let m = ab(d.path());
    let mut h = harness(m, 1500.0);
    h.query_all_by_role(Role::Button)
        .find(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("Helper rock_ao.png:"))
        })
        .expect("the helper row")
        .click();
    h.run();
    h.run();
    assert_eq!(h.state().selection, Selection::Item(AO.into()));
}

/// Review pictures of the set editor with a shared helper at 1100, 1280 and 1600 px (egui-ui-rules step 5). Needs a
/// GPU and `SDC_SHOTS_DIR`: `cargo test -p sdc-gui --test it helper_share::shots -- --ignored`.
#[test]
#[ignore = "needs a GPU and SDC_SHOTS_DIR"]
fn shots() {
    let Ok(out) = std::env::var("SDC_SHOTS_DIR") else {
        return;
    };
    let d = tempfile::tempdir().unwrap();
    let long = "a/rock_with_a_long_name_ao.png";
    for w in [1100.0, 1280.0, 1600.0] {
        let d = d.path().join(format!("{w}"));
        let m = editing_b(&d, long);
        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
            })
            .with_size(egui::vec2(w, 900.0))
            .with_pixels_per_point(1.0)
            .wgpu()
            .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
        h.run_steps(10);
        let img = h.render().expect("render");
        img.save(Path::new(&out).join(format!("helper-share-editor-{w}.png")))
            .expect("save png");
    }
}

/// Note NW5: the key index holds the helper, so the failed recipe's Problems row points at its own set and names the
/// file, not at the helper's. Control: a failure of the helper's own set still points at the texture.
#[test]
fn a_failed_recipe_row_under_a_shared_key_points_at_its_own_set() {
    use sdc_gui::model::bottom::{problems, At};
    let d = tempfile::tempdir().unwrap();
    let mut m = ab(d.path());
    let base = m.items.clone();
    let helper = m.item(AO).expect("the helper").clone();
    let b = view(&m, B);
    assert!(helper.set_key.is_some() && helper.set_key != Some(b.key.clone()));
    let mut row_of = |set: Option<String>| {
        let mut failed = helper.clone();
        failed.kind = ItemKind::Image;
        failed.status = ItemStatus::Failed("boom".into());
        failed.set_key = set;
        m.items = base.iter().cloned().chain([failed]).collect();
        m.invalidate_views();
        let rows = problems(&m);
        let row = rows.iter().find(|p| p.text.contains("boom")).unwrap();
        (row.at.clone(), row.text.clone())
    };
    let (at, text) = row_of(Some(b.key.clone()));
    assert!(
        matches!(&at, At::Set { key, .. } if *key == b.key),
        "{at:?}"
    );
    assert!(text.contains(AO), "{text}");
    let (at, _) = row_of(helper.set_key.clone());
    assert!(matches!(&at, At::Texture(k) if k == AO), "{at:?}");
}

/// Note NW5: a failed recipe whose first source is another set's helper shows under its own set, and the helper's own
/// item does not take its place in the de-duplication.
#[test]
fn a_failed_recipe_with_a_shared_first_source_shows_under_its_own_set() {
    let d = tempfile::tempdir().unwrap();
    let m = ab(d.path());
    let root = m.root.clone().unwrap();
    let out = d.path().join("plan_out");
    let mut req =
        engine::api::BatchRequest::new(vec![root.clone()], out.clone(), engine::config::Target::Cs);
    req.recursive = true;
    let target = engine::sets::set_key(&out, B);
    let helper = root.join(AO);
    let session = engine::session::Session::new().unwrap();
    let rep =
        engine::events::Reporter::new(std::sync::Arc::new(engine::events::VecSink::default()), "t");
    let mut plan = session
        .plan_and_keep(req, &rep, &engine::api::CancelToken::default())
        .unwrap();
    plan.failed.push(engine::api::FailedFile {
        path: helper.clone(),
        output: out.join("b/stone_rmaos.dds"),
        stage: engine::events::Stage::Load,
        error: "boom".into(),
        set: Some(target.clone()),
    });
    let failed = |plan: &engine::api::Plan| {
        let view = sdc_gui::model::items::PlanView::build(plan, &[], &session, &root);
        view.items
            .iter()
            .filter(|i| matches!(i.status, ItemStatus::Failed(_)))
            .map(|i| (i.key.clone(), i.kind, i.set_key.clone()))
            .collect::<Vec<_>>()
    };
    // One row, under the failed recipe's set: the helper's own recipe did not fail.
    assert_eq!(
        failed(&plan),
        [(AO.to_string(), ItemKind::Image, Some(target))]
    );
    // Control: a failure of the helper's own set is the helper's, once.
    let own = plan.helpers.iter().find(|h| h.path == helper).unwrap();
    let own = own.set_key.clone();
    plan.failed[0].set = Some(own.clone());
    assert_eq!(
        failed(&plan),
        [(AO.to_string(), ItemKind::Helper, Some(own))]
    );
}

/// Note PY: a pick made in a set that borrows the helper finds the target under the borrower's name, while the helper's
/// own set packs the other output. Catches the names compared as the home set packs them.
#[test]
fn a_borrowers_pick_finds_the_target_under_its_own_name() {
    const ROUGH: &str = "a/rock_roughness.png";
    const OWN: &str = "b/stone_ao.png";
    let d = tempfile::tempdir().unwrap();
    let toml = "[files.\"a/rock_roughness.png\"]\nhelper.fills = [\"rmaos.r\", \"rmaos.b\"]\n";
    let files = ["a/rock.png", ROUGH, "b/stone.png", OWN];
    let mut m = support::textures_fixture(d.path(), &files, toml);
    m.edit_docs("t", None, true, |_, s| s.add_share(B, ROUGH));
    idle(&mut m);
    m.set_shader(B, Some(engine::shader::Shader::AdvancedSkin));
    idle(&mut m);
    // The item's key follows its first source, so the output is found by its file.
    let packed = |m: &AppModel, file: &str| {
        let i = (m.items.iter())
            .find(|i| {
                i.job
                    .as_ref()
                    .is_some_and(|j| j.pack.is_some() && j.output.ends_with(file))
            })
            .unwrap_or_else(|| panic!("no {file}"));
        let pk = i.job.as_ref().unwrap().pack.as_ref().unwrap();
        let from = [0, 2].map(|c| match &pk.channels[c] {
            ChannelSource::Source { path, .. } => path.file_name().unwrap().to_str().unwrap(),
            _ => "",
        });
        (i.key.clone(), from.map(String::from))
    };
    let list = |m: &AppModel, k: &str| m.project.as_ref().unwrap().file_value(k, "helper.fills");
    let ids = |v: &[&str]| Some(serde_json::json!(v));
    let (rough, own) = ("rock_roughness.png", "stone_ao.png");
    assert_eq!(packed(&m, "rock_rmaos.dds").1, [rough; 2], "premise");
    let (key, from) = packed(&m, "stone_rfaos.dds");
    assert_eq!(from, [rough; 2], "premise");
    m.set_channel_helper(&key, 0, None);
    idle(&mut m);
    assert_eq!(list(&m, ROUGH), ids(&["rmaos.b"]));
    assert_eq!(packed(&m, "stone_rfaos.dds").1, ["", rough]);
    m.undo();
    idle(&mut m);
    m.set_channel_helper(&key, 0, Some(OWN));
    idle(&mut m);
    assert_eq!(list(&m, ROUGH), ids(&["rmaos.b"]));
    assert_eq!(list(&m, OWN), ids(&["rfaos.r"]));
    let (key, from) = packed(&m, "stone_rfaos.dds");
    assert_eq!(from, [own, rough]);
    // Back to the borrowed file: both sets read it, and its own set shows its own name.
    m.set_channel_helper(&key, 0, Some(ROUGH));
    idle(&mut m);
    assert_eq!(packed(&m, "stone_rfaos.dds").1, [rough; 2]);
    assert_eq!(packed(&m, "rock_rmaos.dds").1, [rough; 2]);
    let h = m.item(ROUGH).unwrap().helper.clone().unwrap();
    let shown: Vec<String> = (m.current_fills(ROUGH, &h).iter())
        .map(|t| t.id())
        .collect();
    assert_eq!(shown, ["rmaos.b", "rmaos.r"]);
}

/// Note PY: the owner's report of 2026-12-24. The Advanced Skin set `south/old_ear` holds a roughness from another folder,
/// read as `north/ear_roughness.png`, so its first source is named like the packed output of the set `north/ear`, whose
/// entry says `rmaos`. `more` goes into `sdc.toml`.
fn ears(dir: &Path, more: &str) -> AppModel {
    let bake = "north/bake_Old_NorthEars.Mat_roughness.png";
    let root = dir.join("textures");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("sdc-project.toml"),
        format!("[[sets]]\nid = \"south/old_ear\"\nshader = \"advanced_skin\"\nadd = [\"{bake}\"]\nshare = [\"north/ear_ao.png\"]\n"),
    )
    .unwrap();
    let toml = format!(
        "[inputs.\"{bake}\"]\nas = \"north/ear_roughness.png\"\n[files.\"{bake}\"]\nhelper.fills = [\"rfaos.r\"]\n\
         [files.\"north/ear_ao.png\"]\nhelper.fills = [\"rfaos.b\"]\n[files.\"south/old_ear.png\"]\nsubtype = \"skin_albedo\"\n{more}"
    );
    let files = [
        "south/old_ear.png",
        bake,
        "north/ear.png",
        "north/ear_ao.png",
    ];
    support::textures_fixture(dir, &files, &toml)
}

const OWN_RFAOS: &str = "[files.\"south/old_ear_rfaos\"]\npacking.recipe = \"rfaos\"\n";
const OTHER_RMAOS: &str = "[files.\"north/ear_rmaos\"]\npacking.recipe = \"rmaos\"\n";

/// The packed outputs of the set `id`: the recipe, and the files of R and B.
fn packs_of(m: &AppModel, id: &str) -> Vec<(String, [String; 2])> {
    let key = view(m, id).key;
    let jobs = m.items.iter().filter(|i| i.set_key.as_ref() == Some(&key));
    jobs.filter_map(|i| i.job.as_ref()?.pack.as_ref())
        .map(|p| {
            let from = [0, 2].map(|c| match &p.channels[c] {
                ChannelSource::Source { path, .. } => {
                    path.file_name().unwrap().to_string_lossy().into_owned()
                }
                _ => String::new(),
            });
            (p.kind.suffix().to_string(), from)
        })
        .collect()
}

const BAKE: &str = "bake_Old_NorthEars.Mat_roughness.png";

fn from_other_folder(recipe: &str) -> Vec<(String, [String; 2])> {
    vec![(recipe.into(), [BAKE, "ear_ao.png"].map(String::from))]
}

/// Note PY7. Catches the recipe read under the first source's name, which is another set's.
#[test]
fn a_sets_own_recipe_decides() {
    let own_rmaos = "[files.\"south/old_ear_rmaos\"]\npacking.recipe = \"rmaos\"\n";
    let other_rfaos = "[files.\"north/ear_rfaos\"]\npacking.recipe = \"rfaos\"\n";
    for (what, more, want) in [
        ("both", format!("{OWN_RFAOS}{OTHER_RMAOS}"), "rfaos"),
        ("the other's alone", OTHER_RMAOS.to_string(), "rfaos"),
        ("neither", String::new(), "rfaos"),
        ("swapped", format!("{own_rmaos}{other_rfaos}"), "rmaos"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let m = ears(d.path(), &more);
        assert_eq!(
            packs_of(&m, "south/old_ear"),
            from_other_folder(want),
            "{what}"
        );
        let own = |k: &&String| k.starts_with("south/old_ear_");
        assert_eq!(m.unmatched_keys.iter().find(own), None, "{what}");
    }
}

/// A recipe left on the other suffix is reported.
#[test]
fn a_recipe_left_on_the_other_suffix_is_still_unmatched() {
    let d = tempfile::tempdir().unwrap();
    let toml = "[files.\"a/x_rfaos\"]\npacking.recipe = \"rmaos\"\n";
    let m = support::textures_fixture(d.path(), &["a/x.png", "a/x_ao.png"], toml);
    assert!(m.item("a/x_rmaos").is_some(), "premise");
    assert_eq!(m.unmatched_keys, ["a/x_rfaos"]);
}

/// Note PY7: the fast re-plan has this set alone in its scope and still knows the other set's name.
#[test]
fn a_fast_re_plan_leaves_another_sets_recipe_out() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ears(d.path(), OTHER_RMAOS);
    m.edit_docs("t", None, true, |_, s| {
        s.remove_share("south/old_ear", "north/ear_ao.png")
    });
    idle(&mut m);
    let want = vec![("rfaos".to_string(), [BAKE.to_string(), String::new()])];
    assert_eq!(packs_of(&m, "south/old_ear"), want, "premise");
    let bake = format!("north/{BAKE}");
    crate::packed_tables::fast_only(&mut m, |m| m.set_helper_invert(&bake, true));
    assert_eq!(packs_of(&m, "south/old_ear"), want);
}

/// Note PY7: a renamed set's output keeps the name of its diffuse, and the recipe controls write there.
#[test]
fn a_renamed_sets_recipe_stays_on_its_output() {
    use engine::config::PackRecipe;
    for name in ["a/wall", "a/wall_n"] {
        let d = tempfile::tempdir().unwrap();
        let files = ["a/rock.png", "a/rock_roughness.png", "a/rock_ao.png"];
        let mut m = support::textures_fixture(d.path(), &files, "");
        m.edit_docs("t", None, true, |_, s| s.rename_set("a/rock", name));
        idle(&mut m);
        assert_eq!(
            m.set_packing_recipe("a/rock_rmaos", PackRecipe::Rfaos),
            None
        );
        idle(&mut m);
        let p = m.project.as_ref().unwrap();
        let on = p.file_value("a/rock_rfaos", "packing.recipe");
        assert_eq!(on, Some(serde_json::json!("rfaos")), "{name}");
        assert_eq!(packs_of(&m, name)[0].0, "rfaos", "{name}");
        assert_eq!(m.unmatched_keys, Vec::<String>::new(), "{name}");
    }
}

/// Note PY7: without a shader pick only the written recipe makes the `_rfaos`.
#[test]
fn a_sets_own_recipe_decides_under_an_automatic_shader() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ears(d.path(), &format!("{OWN_RFAOS}{OTHER_RMAOS}"));
    m.edit_docs("t", None, true, |_, s| s.set_shader("south/old_ear", None));
    idle(&mut m);
    assert_eq!(packs_of(&m, "south/old_ear"), from_other_folder("rfaos"));
}

/// Note PY7: the recipe controls of an output whose map comes from another folder reach the entry the engine reads, and
/// leave the other set's alone.
#[test]
fn the_recipe_controls_use_the_sets_own_name() {
    use engine::config::PackRecipe;
    let d = tempfile::tempdir().unwrap();
    let mut m = ears(d.path(), &format!("{OWN_RFAOS}{OTHER_RMAOS}"));
    let recipe = |m: &AppModel, k: &str| {
        let p = m.project.as_ref().unwrap();
        p.file_value(k, "packing.recipe")
    };
    let card = |m: &AppModel| {
        let set = view(m, "south/old_ear").key;
        let mut packed =
            (m.items.iter()).filter(|i| i.job.as_ref().is_some_and(|j| j.pack.is_some()));
        packed
            .find(|i| i.set_key.as_ref() == Some(&set))
            .unwrap()
            .key
            .clone()
    };
    let key = card(&m);
    assert_eq!(m.explicit_recipe(&key), PackRecipe::Rfaos);
    assert_eq!(m.set_packing_recipe(&key, PackRecipe::Rmaos), None);
    idle(&mut m);
    assert_eq!(
        recipe(&m, "south/old_ear_rmaos"),
        Some(serde_json::json!("rmaos"))
    );
    assert_eq!(recipe(&m, "south/old_ear_rfaos"), None);
    m.undo();
    idle(&mut m);
    m.clear_packing_recipe(&card(&m));
    idle(&mut m);
    assert!(!m.recipe_written(&card(&m)));
    assert_eq!(recipe(&m, "south/old_ear_rfaos"), None);
    assert_eq!(
        recipe(&m, "north/ear_rmaos"),
        Some(serde_json::json!("rmaos"))
    );
    assert_eq!(packs_of(&m, "south/old_ear"), from_other_folder("rfaos"));
}

/// Note PY7: two sets that hold each other's roughness are two items with their own names, files, members and settings,
/// and a fill edit lands on its set alone, in the fast re-plan as in the full plan.
#[test]
fn two_sets_that_swap_a_roughness_stay_apart() {
    let d = tempfile::tempdir().unwrap();
    let files = [
        "south/old_ear.png",
        "south/old_ear_roughness.png",
        "north/ear.png",
        "north/ear_roughness.png",
    ];
    let toml = "[files.\"north/ear_rmaos\"]\npacking.fill.ao = 222\n";
    let mut m = support::textures_fixture(d.path(), &files, toml);
    m.edit_docs("t", None, true, |_, s| {
        s.add_member("south/old_ear", "north/ear_roughness.png");
        s.add_member("north/ear", "south/old_ear_roughness.png");
    });
    idle(&mut m);
    let shown = |m: &AppModel| {
        ["south/old_ear", "north/ear"].map(|id| {
            let key = format!("{id}_rmaos");
            let i = m.item(&key).unwrap_or_else(|| panic!("no {key}"));
            let v = view(m, id);
            assert_eq!(i.set_key.as_ref(), Some(&v.key), "{id}");
            assert!(v.members.contains(&key), "{:?}", v.members);
            let job = i.job.as_ref().unwrap();
            assert!(
                job.output.ends_with(format!("{key}.dds")),
                "{:?}",
                job.output
            );
            let channels = &job.pack.as_ref().unwrap().channels;
            let ChannelSource::Source { path, .. } = &channels[0] else {
                panic!("{id}: {:?}", channels[0]);
            };
            let b = match &channels[2] {
                ChannelSource::Fill { code, .. } => Some(*code),
                _ => None,
            };
            (path.file_name().unwrap().to_string_lossy().into_owned(), b)
        })
    };
    let (north, south) = ("ear_roughness.png", "old_ear_roughness.png");
    let want = |own: Option<u8>| [(north.to_string(), own), (south.to_string(), Some(222))];
    assert_eq!(shown(&m), want(None));
    crate::packed_tables::fast_only(&mut m, |m| {
        m.set_pack_fill("south/old_ear_rmaos", RawMap::Ao, Some(11))
    });
    assert_eq!(shown(&m), want(Some(11)), "the fast re-plan");
    m.hold_plan_results = false;
    m.replan();
    idle(&mut m);
    assert_eq!(shown(&m), want(Some(11)), "the full plan");
    let doc = m.project.as_ref().unwrap();
    let on = |k: &str| doc.file_value(k, "packing.fill.ao");
    assert_eq!(on("south/old_ear_rmaos"), Some(serde_json::json!(11)));
    assert_eq!(on("north/ear_rmaos"), Some(serde_json::json!(222)));
    assert_eq!(m.unmatched_keys, Vec::<String>::new());
}

/// Note PY7: an output name moves the file of a set whose roughness comes from elsewhere, and its key stays.
#[test]
fn an_output_name_moves_only_the_file_of_a_moved_in_map() {
    // The second has the diffuse's base, so only the folder tells the two apart.
    for map in ["b/stone_roughness.png", "b/rock_roughness.png"] {
        let d = tempfile::tempdir().unwrap();
        let files = ["a/rock.png", map];
        let mut m = support::textures_fixture(d.path(), &files, "");
        m.edit_docs("t", None, true, |_, s| {
            s.add_member("a/rock", map);
            s.set_shader("a/rock", Some(engine::shader::Shader::AdvancedSkin));
            s.set_output_name("a/rock", Some("wall"));
        });
        idle(&mut m);
        let job = m.item("a/rock_rfaos").and_then(|i| i.job.clone()).unwrap();
        assert!(job.output.ends_with("a/wall_rfaos.dds"), "{:?}", job.output);
    }
}

/// Note PY7: two folders below one parent, as the GUI edits them (engine `packed_names::the_ears_of_one_head_keep_their_names_and_settings`).
#[test]
fn the_ears_of_one_head_are_two_items() {
    use engine::config::PackRecipe;
    const SKIN: &str = "people/skin";
    let at = |f: &str| format!("{SKIN}/{f}");
    let pairs = [
        ("south/ear", "north/old_ear_roughness.png"),
        ("north/ear", "south/bake_roughness.png"),
    ];
    let shared = ["ear_ao.png", "ear_fuzz.png"];
    let files: Vec<String> = (pairs.iter())
        .flat_map(|(set, map)| [at(&format!("{set}.png")), at(map)])
        .chain(shared.map(at))
        .collect();
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let toml: String = (pairs.iter())
        .map(|(set, map)| {
            format!(
                "[inputs.\"{}\"]\nas = \"{}_roughness.png\"\n",
                at(map),
                at(set)
            )
        })
        .collect();
    let d = tempfile::tempdir().unwrap();
    let mut m = support::textures_fixture(d.path(), &files, &toml);
    m.edit_docs("t", None, true, |_, s| {
        for (set, map) in pairs {
            s.add_member(&at(set), &at(map));
            shared.iter().for_each(|f| s.add_share(&at(set), &at(f)));
            s.set_shader(&at(set), Some(engine::shader::Shader::AdvancedSkin));
        }
    });
    idle(&mut m);
    let shown = |m: &AppModel| {
        pairs.map(|(set, map)| {
            let key = format!("{}_rfaos", at(set));
            let i = m.item(&key).unwrap_or_else(|| panic!("no {key}"));
            assert_eq!(i.set_key, Some(view(m, &at(set)).key), "{set}");
            let job = i.job.as_ref().unwrap();
            assert!(
                job.output.ends_with(format!("{key}.dds")),
                "{:?}",
                job.output
            );
            assert!(job.input.ends_with(at(map)), "{:?}", job.input);
            match &job.pack.as_ref().unwrap().channels[3] {
                ChannelSource::Fill { code, .. } => Some(*code),
                _ => None,
            }
        })
    };
    assert_eq!(shown(&m), [None, None]);
    let key = format!("{}_rfaos", at("south/ear"));
    crate::packed_tables::fast_only(&mut m, |m| {
        m.set_pack_fill(&key, RawMap::Specular, Some(11))
    });
    assert_eq!(shown(&m), [Some(11), None]);
    m.hold_plan_results = false;
    m.replan();
    idle(&mut m);
    assert_eq!(shown(&m), [Some(11), None]);
    assert_eq!(m.set_packing_recipe(&key, PackRecipe::Rmaos), None);
    idle(&mut m);
    assert!(m.item(&format!("{}_rmaos", at("south/ear"))).is_some());
    assert!(m.item(&format!("{}_rfaos", at("north/ear"))).is_some());
    assert_eq!(m.unmatched_keys, Vec::<String>::new());
}

/// Note PY7: the diffuse and the map are in one real folder, and `[inputs]` reads the diffuse in another. The map is
/// moved in or shared. Catches the output name put on the folder of the map.
#[test]
fn an_output_name_stays_in_the_folder_the_diffuse_is_read_in() {
    for shared in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let toml = "[inputs.\"a/rock.png\"]\nas = \"b/rock.png\"\n";
        let files = ["a/rock.png", "a/rock_roughness.png"];
        let mut m = support::textures_fixture(d.path(), &files, toml);
        m.edit_docs("t", None, true, |_, s| {
            if shared {
                s.add_share("b/rock", "a/rock_roughness.png");
            } else {
                s.add_member("b/rock", "a/rock_roughness.png");
            }
            s.set_shader("b/rock", Some(engine::shader::Shader::AdvancedSkin));
            s.set_output_name("b/rock", Some("wall"));
        });
        idle(&mut m);
        // Both below one root, in the folder the diffuse is read in.
        let outputs = |m: &AppModel, base: &str| {
            let of = |k: &str| {
                let i = m.item(k).unwrap_or_else(|| panic!("no {k}"));
                i.job.as_ref().unwrap().output.clone()
            };
            let (diffuse, pack) = (of("a/rock.png"), of(&format!("a/{base}_rfaos")));
            assert_eq!(pack, diffuse.with_file_name("wall_rfaos.dds"));
            diffuse
        };
        let first = outputs(&m, "rock");
        assert!(first.ends_with("b/wall.dds"), "{first:?}");

        // A new alias after the plan has settled moves both.
        m.set_input_name("b/rock", "textures/c/slab").unwrap();
        idle(&mut m);
        let second = outputs(&m, "slab");
        let root = first.parent().unwrap().parent().unwrap();
        assert_eq!(second, root.join("c/wall.dds"));
    }
}

/// Note PY7: a pack refused for its sources' sizes keeps its entry; the one under the map's name is reported.
#[test]
fn a_refused_packs_entry_is_not_unmatched() {
    let d = tempfile::tempdir().unwrap();
    let toml = "[files.\"a/rock_rmaos\"]\npacking.fill.metallic = 9\n[files.\"b/stone_rmaos\"]\npacking.fill.metallic = 9\n";
    let files = ["a/rock.png", "a/rock_ao.png", "b/stone_roughness.png"];
    let mut m = support::textures_fixture(d.path(), &files, toml);
    let ao = m.root.clone().unwrap().join("a/rock_ao.png");
    image::GrayImage::from_pixel(64, 16, image::Luma([90]))
        .save(ao)
        .unwrap();
    m.edit_docs("t", None, true, |_, s| {
        s.add_member("a/rock", "b/stone_roughness.png")
    });
    m.replan();
    idle(&mut m);
    assert!(m.item("a/rock_rmaos").is_none(), "premise: refused");
    assert_eq!(m.unmatched_keys, ["b/stone_rmaos"]);
}

/// Note PY7: two packed files with one `[files]` key. The one that is not written has one row that names both, and its set
/// says that the recipe failed. The map is moved in from another folder, or shared from the folder of both diffuses.
#[test]
fn a_refused_key_is_one_problem_with_both_files() {
    use engine::events::RecipeStatus;
    use sdc_gui::model::bottom::problems;
    for (stone, shared) in [
        ("maps/stone_roughness.png", false),
        ("src/stone_roughness.png", true),
    ] {
        let d = tempfile::tempdir().unwrap();
        let toml = "[inputs.\"src/other.png\"]\nas = \"b/rock.png\"\n[files.\"src/rock_rmaos\"]\nmips.filter = \"box\"\n";
        let files = [
            "src/rock.png",
            "src/rock_roughness.png",
            "src/other.png",
            stone,
        ];
        let mut m = support::textures_fixture(d.path(), &files, toml);
        m.edit_docs("t", None, true, |_, s| {
            if shared {
                s.add_share("b/rock", stone);
            } else {
                s.add_member("b/rock", stone);
            }
        });
        idle(&mut m);
        let rows: Vec<String> = (problems(&m).iter())
            .filter(|p| p.text.contains("b/rock_rmaos.dds"))
            .map(|p| p.text.clone())
            .collect();
        assert_eq!(rows.len(), 1, "{stone}: {rows:?}");
        assert!(rows[0].contains("src/rock_rmaos.dds"), "{}", rows[0]);
        let key = view(&m, "b/rock").key;
        let set = m.sets.iter().find(|s| s.key == key).unwrap();
        assert_eq!(set.recipes[0].status, RecipeStatus::Failed, "{stone}");
        assert_eq!(m.unmatched_keys, Vec::<String>::new());
        if shared {
            // The set it comes from packs it as before.
            let h = m.item(stone).and_then(|i| i.helper.clone());
            let h = h.expect("the shared map is still a helper");
            assert_eq!(h.set_key, view(&m, "src/stone").key);
            assert!(!h.fills.is_empty(), "{h:?}");
        }
    }
}

/// The recipe, the fill and the recipe controls of the set `a/rock` after each switch.
fn assert_packs(m: &AppModel, recipe: engine::config::PackRecipe, what: &str) {
    use engine::config::PackRecipe;
    let set = view(m, A).key;
    let jobs = m.items.iter().filter(|i| i.set_key.as_ref() == Some(&set));
    let (key, pack) = jobs
        .filter_map(|i| Some((i.key.clone(), i.job.as_ref()?.pack.as_ref()?)))
        .next()
        .unwrap_or_else(|| panic!("{what}: nothing packed"));
    let suffix = if recipe == PackRecipe::Rfaos {
        "rfaos"
    } else {
        "rmaos"
    };
    assert_eq!(pack.kind.suffix(), suffix, "{what}");
    let r = &pack.channels[0];
    assert!(
        matches!(r, ChannelSource::Fill { code: 100, .. }),
        "{what}: {r:?}"
    );
    assert_eq!(m.explicit_recipe(&key), recipe, "{what}: {key}");
    assert!(m.recipe_written(&key), "{what}: {key}");
    assert_eq!(m.unmatched_keys, Vec::<String>::new(), "{what}");
}

/// A set without a diffuse: `_rmaos` starts at the metallic moved in from `b`, `_rfaos` at its own AO in `a`, so the two
/// outputs have other names. The recipe and the fill have to reach the engine under each.
#[test]
fn a_recipe_switch_follows_the_name_to_another_folder() {
    use engine::config::PackRecipe;
    let d = tempfile::tempdir().unwrap();
    let files = ["a/rock_ao.png", "b/rock_metallic.png"];
    let mut m = support::textures_fixture(d.path(), &files, "");
    m.edit_docs("t", None, true, |_, s| {
        s.add_member(A, "b/rock_metallic");
    });
    idle(&mut m);
    let card = |m: &AppModel| {
        let set = view(m, A).key;
        let jobs = m.items.iter().filter(|i| i.set_key.as_ref() == Some(&set));
        let mut packed = jobs.filter(|i| i.job.as_ref().is_some_and(|j| j.pack.is_some()));
        packed.next().expect("a packed output").key.clone()
    };
    assert_eq!(card(&m), "b/rock_rmaos", "premise");
    m.set_pack_fill("b/rock_rmaos", RawMap::Roughness, Some(100));
    idle(&mut m);
    for (i, recipe) in [PackRecipe::Rfaos, PackRecipe::Rmaos, PackRecipe::Rfaos]
        .into_iter()
        .enumerate()
    {
        let key = card(&m);
        assert_eq!(m.set_packing_recipe(&key, recipe), None, "{i}");
        idle(&mut m);
        assert_packs(&m, recipe, &format!("switch {i}"));
    }
    m.clear_packing_recipe(&card(&m));
    idle(&mut m);
    assert!(!m.recipe_written(&card(&m)));
    assert_eq!(card(&m), "b/rock_rmaos");
}

#[test]
fn a_switch_uses_the_joined_helpers_name() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::flat_fixture(
        d.path(),
        &["x.png", "x_ao.png", "x_mask.png"],
        "[files.\"x_mask.png\"]\nhelper.role = \"roughness\"\n[files.x_rmaos]\npacking.fill.specular = 40\n");
    switch_and_replay(&mut m, "x_rmaos", "x_rfaos", "x_rfaos", false);
    m.undo();
    idle(&mut m);
    switch_and_replay(&mut m, "x_rmaos", "x_rfaos", "x_rfaos", true);
}

#[test]
fn a_switch_probes_hand_channels_as_written() {
    let d = tempfile::tempdir().unwrap();
    let mut m = support::textures_fixture(
        d.path(),
        &[AO, "b/rock_roughness.png"],
        "[files.\"b/rock_roughness.png\"]\nhelper.fills = [\"rfaos.r\"]\n[files.\"b/rock_rmaos\"]\npacking.fill.specular = 40\n");
    m.edit_docs("move", None, true, |_, s| {
        s.add_member(A, "b/rock_roughness.png")
    });
    idle(&mut m);
    switch_and_replay(
        &mut m,
        "b/rock_rmaos",
        "b/rock_rfaos",
        "a/rock_rfaos",
        false,
    );
}

fn switch_and_replay(m: &mut AppModel, old: &str, new: &str, entry: &str, follow: bool) {
    use engine::config::PackRecipe;
    let docs = |m: &AppModel| {
        (
            m.project.as_ref().unwrap().text(),
            m.sets_doc.as_ref().unwrap().text(),
        )
    };
    let check = |m: &AppModel, key: &str| {
        let job = m
            .item(key)
            .and_then(|i| i.job.as_ref())
            .unwrap_or_else(|| panic!("{key} missing in {:?}", docs(m)));
        assert_eq!(
            job.pack.as_ref().unwrap().channels[3],
            ChannelSource::Fill {
                role: RawMap::Specular,
                code: 40
            }
        );
    };
    check(m, old);
    let before = docs(m);
    if follow {
        m.set_field("x.png", "subtype", serde_json::json!("skin_albedo"));
    } else {
        assert_eq!(m.set_packing_recipe(old, PackRecipe::Rfaos), None);
    }
    idle(m);
    check(m, new);
    assert_eq!(
        m.project
            .as_ref()
            .unwrap()
            .file_value(entry, "packing.recipe"),
        Some(serde_json::json!("rfaos"))
    );
    assert_eq!(
        m.project
            .as_ref()
            .unwrap()
            .file_value(new, "packing.fill.specular"),
        Some(serde_json::json!(40))
    );
    assert_eq!(m.explicit_recipe(new), PackRecipe::Rfaos);
    let after = docs(m);
    m.undo();
    idle(m);
    assert_eq!(docs(m), before);
    check(m, old);
    m.redo();
    idle(m);
    assert_eq!(docs(m), after);
    check(m, new);
}
