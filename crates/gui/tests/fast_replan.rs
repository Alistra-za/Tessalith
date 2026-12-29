//! Fast re-plan (R2 §5): an edit to a `[files]` key shows a partial plan of the sets it reaches at once; the full
//! plan lands behind it and always wins. `hold_plan_results` parks the plan messages so each test delivers them in
//! the order it wants.
use crate::support;
use engine::config::{AlphaPolicy, GreenConvention, Subtype};
use sdc_gui::model::bottom::{problems, problems_builds, At, Level};
use sdc_gui::model::bulk::MenuAction;
use sdc_gui::model::pbr_export::{export_asks, export_blocks};
use sdc_gui::model::sets::{view_builds, views, Missing, SetView, SlotCommand, SlotFill, SlotKind};
use sdc_gui::model::{Answer, AppModel};
use sdc_gui::settings::GuiSettings;
use sdc_gui::worker::WorkerMsg;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use support::*;

const LEAF: &str = "landscape/leaf.png";
const ROCK: &str = "landscape/rock01.png";
const DDS: &str = "landscape/plate.dds";
const WAIT: &str = "Wait for the plan to finish";

#[test]
fn the_borrowed_slot_warning_follows_partial_plans() {
    use crate::slot_links::{normal_borrow, unused_rows};
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path().join("textures/landscape");
    std::fs::create_dir_all(&r).unwrap();
    for tail in ["", "_n"] {
        image::RgbImage::from_pixel(64, 64, image::Rgb([128, 128, 255]))
            .save(r.join(format!("rock03{tail}.png")))
            .unwrap();
    }
    let mut m = normal_borrow(dir.path());
    m.decide("landscape/rock03.png", Answer::Subtype(Subtype::PbrAlbedo));
    m.decide(
        "landscape/rock03_n.png",
        Answer::Subtype(Subtype::PbrNormal),
    );
    m.decide(
        "landscape/rock03_n.png",
        Answer::Green(GreenConvention::Directx),
    );
    m.edit_docs("Borrow second normal", None, true, |_, s| {
        s.set_borrow("landscape/rock03", 2, Some("landscape/rock02"));
    });
    assert!(m.wait_idle(Duration::from_secs(60)));
    let rows = unused_rows(&m);
    assert_eq!(rows.len(), 2, "both displaced normals warn");
    let other = rows
        .into_iter()
        .find(|p| matches!(&p.at, At::Set{id, ..} if id == "landscape/rock03"))
        .unwrap();
    m.hold_plan_results = true;
    m.edit_docs("Blocking normal format", None, true, |p, _| {
        p.set_file_value("landscape/rock01_normal.png", "header", &json!("dx10"));
        p.set_file_value("landscape/rock01_normal.png", "format", &json!("rgb8"));
    });
    let (mut partials, full) = collect(&mut m, 1, 1);
    let WorkerMsg::Partial {
        result: Ok((partial, scope)),
        ..
    } = &mut partials[0]
    else {
        panic!("expected a partial plan");
    };
    let At::Set { key, .. } = &other.at else {
        panic!("expected a set row")
    };
    // Deliver a partial for the edited set with a stray producer entry for the other borrower.
    scope.remove(key);
    partial.sets.retain(|s| &s.key != key);
    partial.items.retain(|i| i.set_key.as_ref() != Some(key));
    partial.producers.insert(key.clone(), Vec::new());
    deliver(&mut m, partials);
    assert_eq!(unused_rows(&m).as_slice(), std::slice::from_ref(&other));
    finish(&mut m, full);
    assert_eq!(unused_rows(&m), [other]);
}

/// Note RH5: the fast re-plan alone, then the full plan behind it, keep the textures selected behind the open preview.
#[test]
fn a_partial_keeps_the_selection_behind_the_preview() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    let two = [
        "landscape/rock01.png".to_string(),
        "landscape/rock01_normal.png".to_string(),
    ];
    m.click_item(&two[0], false, false);
    m.click_item(&two[1], true, false);
    m.open_active();
    let kept = |m: &AppModel| {
        assert_eq!(m.expanded.as_ref(), Some(&two[1]));
        assert_eq!(m.selected_items(), two);
    };
    kept(&m);
    m.set_field(&two[1], "mips.levels", json!("none"));
    let (partials, full) = collect(&mut m, 1, 1);
    deliver(&mut m, partials);
    kept(&m);
    finish(&mut m, full);
    kept(&m);
}

/// Note RA5: a partial that lands alone ends the pick of a picture its card shows no more.
#[test]
fn a_partial_ends_the_pick_of_a_picture_that_left_its_card() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(d.path(), &[]);
    let (wall, normal) = ("arch/wall", "arch/wall_n.png");
    let target = sdc_gui::model::SetTarget::view(&view_of(&m, wall));
    m.pick_card_picture(target, normal);
    m.set_slot_command(wall, 2, SlotCommand::Clear).unwrap();
    m.hold_plan_results = true;
    m.decide(normal, Answer::Green(GreenConvention::Opengl)); // a partial over arch/wall
    let (partials, full) = collect(&mut m, 1, 0);
    assert_eq!(m.card_item.as_deref(), Some(normal), "premise");
    let applied = m.applied_seq;
    deliver(&mut m, partials);
    assert!(m.applied_seq > applied, "premise: the partial landed");
    assert_eq!(m.card_item, None);
    finish(&mut m, full);
}

/// Note RA7: a texture a partial drops closes its picture at once, not with the full plan behind it.
#[test]
fn a_texture_a_partial_drops_closes_its_picture() {
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    let packed = "landscape/rock01_rmaos";
    m.expand(packed);
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.hold_plan_results = true;
    no_helpers(&mut m);
    let (partials, full) = collect(&mut m, 1, 0);
    assert_eq!(m.expanded.as_deref(), Some(packed), "premise");
    deliver(&mut m, partials);
    assert!(m.item(packed).is_none(), "premise: the partial dropped it");
    assert_eq!(m.expanded, None);
    m.follow_preview();
    assert_eq!(m.expanded, None);
    assert!(m.settings.set_view_3d);
    finish(&mut m, full);
}

/// Note RA8: a plan that lands between the clicks of a double-click ends neither the selection nor Preview's state.
#[test]
fn a_plan_between_two_clicks_keeps_the_selection_they_come_back_to() {
    for full in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = open(d.path(), |_| {});
        m.set_preview_on(false);
        m.click_item(ROCK, false, false);
        m.click_item(LEAF, true, false);
        m.bulk.report = Some("kept".into());
        m.set_field(ROCK, "mips.levels", json!("none"));
        let (partials, planned) = collect(&mut m, 1, 1);
        let (between, after) = if full {
            (planned, partials)
        } else {
            (partials, planned)
        };
        m.click_item(ROCK, false, false);
        let generation = (m.generation(), m.applied_seq);
        deliver(&mut m, between);
        assert_ne!((m.generation(), m.applied_seq), generation, "premise");
        m.double_click_item(ROCK);
        assert_eq!(m.selected_items(), [ROCK, LEAF], "full {full}");
        assert_eq!(m.selection, sdc_gui::model::Selection::Item(LEAF.into()));
        assert_eq!(m.expanded.as_deref(), Some(ROCK));
        assert_eq!(m.bulk.report.as_deref(), Some("kept"));
        assert!(!m.settings.set_view_3d);
        finish(&mut m, after);
    }
}

/// The plan between the clicks can take a selected texture away, or the one that is clicked.
#[test]
fn a_texture_gone_between_two_clicks_is_not_selected_again() {
    const PACKED: &str = "landscape/rock01_rmaos";
    for clicked in [ROCK, PACKED] {
        let d = tempfile::tempdir().unwrap();
        let mut m = pbr_opened_plain(d.path());
        m.set_preview_on(false);
        m.click_item(ROCK, false, false);
        m.click_item(LEAF, true, false);
        m.click_item(PACKED, true, false);
        m.click_item(clicked, false, false);
        no_helpers(&mut m);
        assert!(m.wait_idle(Duration::from_secs(60)));
        assert!(m.item(PACKED).is_none(), "premise: the plan dropped it");
        m.double_click_item(clicked);
        assert!(!m.settings.set_view_3d);
        if clicked == ROCK {
            assert_eq!(m.selected_items(), [ROCK, LEAF]);
            assert_eq!(m.selection, sdc_gui::model::Selection::Item(LEAF.into()));
            assert_eq!(m.expanded.as_deref(), Some(ROCK));
        } else {
            assert!(m.selected_items().is_empty() && m.expanded.is_none());
        }
    }
}

/// rock01's packed texture goes with the next plan.
pub(crate) fn no_helpers(m: &mut AppModel) {
    m.edit_docs("Use no helper", None, true, |p, _| {
        for map in ["roughness", "ao"] {
            let key = format!("landscape/rock01_{map}.png");
            p.set_file_value(&key, "helper.fills", &json!([]));
        }
    });
}

/// The support fixture plus `extra`, opened with its export folder chosen, then holding plan results.
fn open(dir: &Path, extra: impl FnOnce(&Path)) -> AppModel {
    let root = mod_folder(dir);
    extra(&root);
    let mut m = fresh(dir, root);
    m.hold_plan_results = true;
    m
}

fn fresh(dir: &Path, root: PathBuf) -> AppModel {
    let settings = GuiSettings {
        export_folder: Some(dir.join("export")),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, session());
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(root);
    assert!(m.wait_idle(Duration::from_secs(60)));
    choose_export(&mut m, dir.join("export"));
    m
}

fn is_partial(x: &WorkerMsg) -> bool {
    matches!(x, WorkerMsg::Partial { .. })
}

fn seq_of(x: &WorkerMsg) -> u64 {
    match x {
        WorkerMsg::Partial { seq, .. } => *seq,
        _ => u64::MAX,
    }
}

/// Poll until at least `partials` partials and `planned` full plans are parked; returns them, partials by `seq`.
pub(crate) fn collect(
    m: &mut AppModel,
    partials: usize,
    planned: usize,
) -> (Vec<WorkerMsg>, Vec<WorkerMsg>) {
    let end = Instant::now() + Duration::from_secs(60);
    let mut got = vec![];
    loop {
        m.poll();
        // A partial of an edit from before results were held (`decide_all`'s, under load) can land late; the model drops
        // it (its seq is not past `applied_seq`), so it is not one of the partials asked for.
        let floor = m.applied_seq;
        got.extend(
            m.take_held()
                .into_iter()
                .filter(|x| !is_partial(x) || seq_of(x) > floor),
        );
        let p = got.iter().filter(|x| is_partial(x)).count();
        if p >= partials && got.len() - p >= planned {
            let (mut p, f): (Vec<_>, Vec<_>) = got.into_iter().partition(is_partial);
            p.sort_by_key(seq_of);
            return (p, f);
        }
        assert!(Instant::now() < end, "plan messages did not arrive");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Handle `msgs` in this order, then poll with results still held (a plan message arriving meanwhile stays parked).
pub(crate) fn deliver(m: &mut AppModel, msgs: Vec<WorkerMsg>) {
    for x in msgs {
        m.handle_held(x);
    }
    m.poll();
}

/// Deliver the rest and let every plan run through. A plan can land after `collect`, in the poll of `deliver`: it is
/// parked in the model, and nothing else hands it on.
pub(crate) fn finish(m: &mut AppModel, msgs: Vec<WorkerMsg>) {
    m.hold_plan_results = false;
    let parked = m.take_held();
    for x in msgs.into_iter().chain(parked) {
        m.sender().send(x).unwrap();
    }
    assert!(m.wait_idle(Duration::from_secs(60)));
}

#[test]
fn a_carried_view_uses_the_exact_output_spelling_of_the_new_plan() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    let displayed = |m: &AppModel| {
        views(m)
            .iter()
            .flat_map(|v| &v.outputs)
            .find(|(_, key, _)| key == ROCK)
            .unwrap()
            .2
            .clone()
    };
    for case_only in [true, false] {
        let old = displayed(&m);
        m.replan();
        let (_, mut full) = collect(&mut m, 0, 1);
        let WorkerMsg::Planned {
            result: Ok(view), ..
        } = &mut full[0]
        else {
            panic!("full plan")
        };
        let job = view
            .items
            .iter_mut()
            .find(|i| i.key == ROCK)
            .unwrap()
            .job
            .as_mut()
            .unwrap();
        let spelled = if case_only {
            job.output.with_file_name("Rock01.dds")
        } else {
            old.parent()
                .unwrap()
                .join(".")
                .join(old.file_name().unwrap())
        };
        assert_ne!(old.as_os_str(), spelled.as_os_str(), "different spelling");
        job.output = spelled.clone();
        deliver(&mut m, full);
        assert_eq!(
            displayed(&m).as_os_str(),
            spelled.as_os_str(),
            "the Output files line follows the landed plan"
        );
    }
}

fn policy(m: &AppModel, key: &str) -> Option<AlphaPolicy> {
    m.item(key)?.job.as_ref().map(|j| j.profile.alpha.policy)
}

/// What a fresh open must show the same: key, set, status, warnings and the whole job.
fn shape(m: &AppModel) -> Vec<String> {
    m.items
        .iter()
        .map(|i| {
            format!(
                "{} {:?} {:?} {:?} {}",
                i.key,
                i.set_key,
                i.status,
                i.warnings,
                serde_json::to_value(&i.job).unwrap()
            )
        })
        .collect()
}

/// Save, open the folder again in a new window, and compare its items with `m`'s.
fn equals_a_fresh_open(dir: &Path, m: &mut AppModel) {
    m.save().unwrap();
    let again = fresh(dir, m.root.clone().unwrap());
    assert_eq!(shape(m), shape(&again));
}

fn cutout(m: &mut AppModel, key: &str) {
    m.set_field(key, "alpha.policy", json!(AlphaPolicy::Cutout));
}

/// Note SH6: the guard of a partial looks each shared pack up in the partial's keys: a pack costs a few key comparisons,
/// not one for each of the partial's items.
#[test]
fn the_shared_pack_guard_looks_each_pack_up_once() {
    let looked = |packs: usize| {
        let d = tempfile::tempdir().unwrap();
        let mut m = open(d.path(), |_| {});
        let spare = m.items.iter().find(|i| i.key == ROCK).unwrap().clone();
        for n in 0..packs {
            let mut pack = spare.clone();
            pack.key = format!("zz{n}.png");
            pack.set_key = None;
            pack.other_sources = vec![(pack.input.clone(), None)];
            m.items.push(pack);
        }
        m.hold_plan_results = true;
        // Rock's set has two items: a partial of one item looks once per pack either way.
        cutout(&mut m, ROCK);
        let (mut partials, full) = collect(&mut m, 1, 1);
        // A partial of 32 more items, so that a scan and a lookup differ.
        let WorkerMsg::Partial {
            result: Ok((view, _)),
            ..
        } = &mut partials[0]
        else {
            panic!("guard: a partial");
        };
        for n in 0..32 {
            let mut item = spare.clone();
            item.key = format!("extra{n}.png");
            view.items.push(item);
        }
        let before = sdc_gui::model::shared_visits();
        deliver(&mut m, partials);
        let visits = sdc_gui::model::shared_visits() - before;
        assert_eq!(
            policy(&m, ROCK),
            Some(AlphaPolicy::Cutout),
            "guard: it landed"
        );
        finish(&mut m, full);
        visits
    };
    let (ten, twenty) = (looked(10), looked(20));
    assert!(ten > 0, "guard: the packs are looked at");
    assert!(
        (10..=80).contains(&(twenty - ten)),
        "{ten} for 10 packs, {twenty} for 20"
    );
}

#[test]
fn partial_lands_before_full() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    assert_ne!(policy(&m, LEAF), Some(AlphaPolicy::Cutout));
    let rock = policy(&m, ROCK);
    let sdc = m.project.as_ref().unwrap().path().to_path_buf();
    let on_disk = std::fs::read_to_string(&sdc).ok();
    let marks = m.plan_marks();
    cutout(&mut m, LEAF);
    let text = m.project.as_ref().unwrap().text();
    let marks_edit = m.plan_marks();
    let rev = m.items_rev();
    let (partials, full) = collect(&mut m, 1, 1);
    assert_eq!(partials.len(), 1);
    deliver(&mut m, partials);
    assert_eq!(
        policy(&m, LEAF),
        Some(AlphaPolicy::Cutout),
        "the partial shows the edit"
    );
    assert_eq!(policy(&m, ROCK), rock);
    assert!(m.items_rev() > rev, "the views see the splice");
    assert!(!m.partial_pending);
    // Note FL: the panel takes the next edit at once; the status line still says the full plan runs.
    assert_eq!(m.fix_off(), None, "the panel waits only for the partial");
    // Problems lists rows (the fixture's undecided textures), and its fix buttons are enabled by the same `fix_off`
    // (`ui/problems.rs`), so they are live behind the partial too.
    assert!(!sdc_gui::model::bottom::problems(&m).is_empty());
    assert!(!m.plan_wait(), "Problems' fix buttons wait for nothing");
    assert!(m.status_line.ends_with(" · planning…"), "{}", m.status_line);
    let generation = m.generation();
    m.sender()
        .send(WorkerMsg::PlanProgress {
            generation,
            done: 1,
            total: 6,
        })
        .unwrap();
    m.poll();
    assert_eq!(m.plan_progress, Some((1, 6)));
    assert!(
        m.status_line.ends_with(" · planning…"),
        "a progress tick keeps the counts: {}",
        m.status_line
    );
    // Nothing but the edit's own `replan` moved: no `last_inputs` write, no checks run, no project write.
    assert_eq!(m.plan_marks(), marks_edit);
    assert_eq!(marks_edit.1, marks.1);
    assert_eq!(m.project.as_ref().unwrap().text(), text);
    assert_eq!(std::fs::read_to_string(&sdc).ok(), on_disk);
    assert!(m.busy(), "the full plan is still due");
    finish(&mut m, full);
    assert_eq!(policy(&m, LEAF), Some(AlphaPolicy::Cutout));
    assert!(
        m.dirty_keys.is_empty(),
        "the full plan clears the dirty keys"
    );
    equals_a_fresh_open(d.path(), &mut m);
}

/// H14: the stored count of textures changed on disk follows the source check, a landed partial (the flags of sets
/// outside its scope stay, those inside it are read again), a reload that clears the items and the full plan behind it.
#[test]
fn the_changed_on_disk_count_follows_each_way_items_land() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    assert_eq!(m.changed_on_disk_count(), 0);
    let root = m.root.clone().unwrap();
    for name in [ROCK, LEAF] {
        image::ImageBuffer::from_fn(32, 32, |_, _| image::Rgb([9u8, 9, 9]))
            .save(root.join(name))
            .unwrap();
    }
    assert_eq!(m.check_sources(), 2);
    let flagged = |m: &AppModel| m.items.iter().filter(|i| i.changed_on_disk).count();
    assert_eq!((m.changed_on_disk_count(), flagged(&m)), (2, 2));
    cutout(&mut m, LEAF);
    let (partials, full) = collect(&mut m, 1, 1);
    deliver(&mut m, partials);
    assert_eq!(
        (m.changed_on_disk_count(), flagged(&m)),
        (1, 1),
        "the partial reads its own set again and keeps the flag of the one outside its scope"
    );
    finish(&mut m, full);
    assert_eq!((m.changed_on_disk_count(), flagged(&m)), (0, 0));
    // A reload clears the items, and the count with them, before any plan lands.
    assert_eq!(m.check_sources(), 0);
    image::ImageBuffer::from_fn(32, 32, |_, _| image::Rgb([7u8, 7, 7]))
        .save(root.join(ROCK))
        .unwrap();
    assert_eq!(m.check_sources(), 1);
    assert_eq!(m.changed_on_disk_count(), 1);
    m.open_folder(root);
    assert_eq!((m.items.len(), m.changed_on_disk_count()), (0, 0));
}

/// H14: a hand edit of `sdc.toml` is counted by the source check's return value but is no texture changed on disk.
#[test]
fn a_hand_edited_project_file_is_not_a_changed_texture() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    m.save().unwrap();
    let toml = m.root.clone().unwrap().join("sdc.toml");
    let on_disk = m.project.as_ref().unwrap().text() + "# by another editor\n";
    std::fs::write(&toml, on_disk).unwrap();
    assert_eq!(m.check_sources(), 1, "guard: the hand edit is seen");
    assert_eq!(m.changed_on_disk_count(), 0);
}
#[test]
fn two_partials_in_a_row_keep_both() {
    for reversed in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = open(d.path(), |_| {});
        cutout(&mut m, LEAF);
        cutout(&mut m, ROCK);
        let (mut partials, full) = collect(&mut m, 2, 2);
        let newest = seq_of(&partials[1]);
        if reversed {
            partials.reverse();
        }
        deliver(&mut m, partials);
        assert_eq!(
            policy(&m, LEAF),
            Some(AlphaPolicy::Cutout),
            "reversed: {reversed}"
        );
        assert_eq!(
            policy(&m, ROCK),
            Some(AlphaPolicy::Cutout),
            "reversed: {reversed}"
        );
        assert_eq!(
            m.applied_seq, newest,
            "an older partial never applies after a newer one"
        );
        finish(&mut m, full);
        equals_a_fresh_open(d.path(), &mut m);
    }
}

#[test]
fn a_partial_after_its_full_plan_is_dropped() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    cutout(&mut m, LEAF);
    let (partials, full) = collect(&mut m, 1, 1);
    finish(&mut m, full);
    let (rev, seq) = (m.items_rev(), m.applied_seq);
    finish(&mut m, partials);
    assert_eq!(m.items_rev(), rev, "the full plan wins");
    assert_eq!(m.applied_seq, seq);
    equals_a_fresh_open(d.path(), &mut m);
}

#[test]
fn edit_during_full_plan() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    cutout(&mut m, LEAF);
    let (p1, f1) = collect(&mut m, 1, 1);
    deliver(&mut m, p1);
    // A second edit while the first full plan is out: that plan is stale now.
    cutout(&mut m, ROCK);
    let (p2, f2) = collect(&mut m, 1, 1);
    deliver(&mut m, f1);
    assert!(m.busy(), "the stale full plan was dropped");
    assert_eq!(policy(&m, LEAF), Some(AlphaPolicy::Cutout));
    deliver(&mut m, p2);
    assert_eq!(policy(&m, LEAF), Some(AlphaPolicy::Cutout));
    assert_eq!(policy(&m, ROCK), Some(AlphaPolicy::Cutout));
    finish(&mut m, f2);
    equals_a_fresh_open(d.path(), &mut m);
}

#[test]
fn undo_after_partial() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    let before = policy(&m, LEAF);
    cutout(&mut m, LEAF);
    let (p1, f1) = collect(&mut m, 1, 1);
    deliver(&mut m, p1);
    assert_eq!(policy(&m, LEAF), Some(AlphaPolicy::Cutout));
    m.undo();
    let (p2, f2) = collect(&mut m, 1, 1);
    assert!(m.dirty_keys.iter().any(|k| k == LEAF));
    deliver(&mut m, p2);
    assert_eq!(
        policy(&m, LEAF),
        before,
        "the undo's partial takes the edit back"
    );
    let mut rest = f1;
    rest.extend(f2);
    finish(&mut m, rest);
    assert_eq!(policy(&m, LEAF), before);
    equals_a_fresh_open(d.path(), &mut m);
}

#[test]
fn needs_full_waits_for_full() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |root| bc1_dds(&root.join(DDS)));
    assert!(
        m.item(DDS).is_some_and(|i| i.job.is_none()),
        "a skipped DDS"
    );
    // Its thumbnail lands at a poll of its own time, and moves `items_rev`.
    let end = Instant::now() + Duration::from_secs(60);
    while m.dds_thumbs_pending() {
        assert!(Instant::now() < end, "the thumbnail did not arrive");
        std::thread::sleep(Duration::from_millis(10));
        m.poll();
    }
    m.set_reencode(&[DDS.to_string()], true);
    assert!(m.partial_pending, "a [files] edit sends a partial");
    let rev = m.items_rev();
    let (partials, full) = collect(&mut m, 1, 1);
    let WorkerMsg::Partial {
        result: Err(why), ..
    } = &partials[0]
    else {
        panic!("reencode needs a full plan")
    };
    assert!(why.contains("reencode"), "{why}");
    deliver(&mut m, partials);
    assert!(!m.partial_pending);
    assert_eq!(m.items_rev(), rev, "nothing changed");
    assert!(m.item(DDS).is_some_and(|i| i.job.is_none()));
    // Note FL: no partial for this edit, so the panel waits for the full plan (Note FK).
    assert_eq!(m.fix_off().as_deref(), Some(WAIT));
    finish(&mut m, full);
    assert_eq!(m.fix_off(), None);
    assert!(
        m.item(DDS).is_some_and(|i| i.job.is_some()),
        "the full plan re-encodes it"
    );
}

/// Note JL10: `spawn_partial` patches the skeleton the edit handed it, not the one the session holds when the thread
/// runs. Here the edit's full plan has already stored the skeleton that holds the edit (the race, made certain), and
/// the partial still answers that the re-encode needs a full plan. The control: handed that stored skeleton, the same
/// partial finds nothing to do, which is what the thread saw when it read the skeleton itself.
#[test]
fn a_partial_patches_the_skeleton_from_the_edit_not_the_stored_one() {
    use sdc_gui::worker::{spawn_partial, PartialEdit};
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |root| bc1_dds(&root.join(DDS)));
    let root = m.root.clone().unwrap();
    let base = m.request().unwrap();
    m.set_reencode(&[DDS.to_string()], true);
    let req = m.request().unwrap();
    let files =
        |r: &engine::api::BatchRequest| r.project_config_inline.as_ref().unwrap().files.clone();
    let entry = files(&req)
        .get(DDS)
        .map(|v| serde_json::from_value::<toml::Table>(v.clone()).unwrap());
    assert!(
        entry.is_some() && !files(&base).contains_key(DDS),
        "{entry:?}"
    );
    let changed = vec![(DDS.to_string(), entry)];

    // A session of the test's own: the base full plan, the edit-time skeleton, then the edit's full plan.
    let session = session();
    let (rep, cancel) = (
        engine::events::Reporter::new(std::sync::Arc::new(engine::events::VecSink::default()), "t"),
        engine::api::CancelToken::default(),
    );
    session.plan_and_keep(base, &rep, &cancel).unwrap();
    let at_edit = session.skeleton().expect("a full plan keeps a skeleton");
    session.plan_and_keep(req.clone(), &rep, &cancel).unwrap();
    let stored = session.skeleton().unwrap();
    assert!(!std::sync::Arc::ptr_eq(&at_edit, &stored));

    let run = |skeleton| {
        let (tx, rx) = std::sync::mpsc::channel();
        let edit = PartialEdit {
            skeleton: Some(skeleton),
            req: req.clone(),
            changed: changed.clone(),
            seq: 1,
        };
        let latest = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1));
        spawn_partial(tx, session.clone(), edit, latest, root.clone());
        match rx.recv_timeout(Duration::from_secs(60)).unwrap() {
            WorkerMsg::Partial { seq: 1, result } => result.map(|_| ()),
            _ => panic!("not this edit's partial"),
        }
    };
    let got = run(at_edit);
    assert!(
        got.as_ref().is_err_and(|why| why.contains("reencode")),
        "{got:?}"
    );
    let stale = run(stored);
    assert!(stale.is_ok(), "{stale:?}");
}

/// Note FL: a partial frees the texture panel only. Export clicked after it queues, Review says "Planning…",
/// and the export runs on the full plan once it lands.
#[test]
fn export_waits_for_full_after_partial() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    m.hold_plan_results = false;
    decide_all(&mut m);
    m.hold_plan_results = true;
    m.set_field(LEAF, "alpha.policy", json!(AlphaPolicy::Blend));
    let (partials, full) = collect(&mut m, 1, 1);
    deliver(&mut m, partials);
    assert_eq!(policy(&m, LEAF), Some(AlphaPolicy::Blend));
    assert_eq!(m.fix_off(), None);
    assert!(m.full_plan_pending(), "Review says Planning…");
    m.export_clicked();
    assert!(m.export_queued(), "the click waits for the full plan");
    assert!(m.export.running.is_none() && m.review.is_none());
    finish(&mut m, full);
    // The queued click ran its checks on the full plan and, with everything decided, exported without Review.
    assert!(!m.export_queued());
    assert!(
        m.review.is_none(),
        "this fixture exports straight from the queue"
    );
    assert!(
        m.export.summary.is_some() && m.export.error.is_none(),
        "the export ran: {:?}",
        m.export.error
    );
    assert_eq!(policy(&m, LEAF), Some(AlphaPolicy::Blend));
}

/// A set of two plain files beside the fixture's: `wall.png` (a diffuse) and `wall_n.png` (a normal).
fn wall(root: &Path) {
    let r = root.join("landscape");
    image::ImageBuffer::from_fn(64, 64, |x, y| image::Rgb([x as u8 * 4, y as u8 * 4, 90u8]))
        .save(r.join("wall.png"))
        .unwrap();
    image::ImageBuffer::from_fn(64, 64, |_, _| image::Rgb([128u8, 128, 255]))
        .save(r.join("wall_n.png"))
        .unwrap();
}

const WALL: &str = "landscape/wall.png";
const WALL_N: &str = "landscape/wall_n.png";

/// Decide `key`'s sub-type and let every plan land, then hold plan results again.
fn decided(m: &mut AppModel, key: &str, st: Subtype) {
    m.hold_plan_results = false;
    m.decide(key, Answer::Subtype(st));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.hold_plan_results = true;
}

fn view_of(m: &AppModel, id: &str) -> SetView {
    views(m).iter().find(|v| v.id == id).expect(id).clone()
}

/// Note FL7: after a partial and its full plan, Problems is what a fresh full build gives. The edit adds an export
/// block (`_g` beside `_sk` in slot 3): the partial shows the set's new slots at once, the block (a project-wide
/// check) waits for the full plan, and the full plan must not keep the blocks of the plan before it.
#[test]
fn problems_after_partial_then_full_equal_fresh() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), wall);
    decided(&mut m, WALL_N, Subtype::SkinSk);
    let clash = |m: &AppModel| {
        problems(m)
            .iter()
            .any(|p| p.level == Level::Blocks && p.text.contains("_g and _sk both use slot 3"))
    };
    assert!(!clash(&m));
    m.decide(WALL, Answer::Subtype(Subtype::Glow));
    let (partials, full) = collect(&mut m, 1, 1);
    deliver(&mut m, partials);
    let v = view_of(&m, "landscape/wall");
    assert!(
        v.slots.contains_key(&SlotKind::Emissive) && v.slots.contains_key(&SlotKind::SkinSk),
        "the partial shows the set's new slots: {:?}",
        v.slots
    );
    assert!(
        !clash(&m),
        "the export blocks stay as of the last full plan until it lands"
    );
    finish(&mut m, full);
    assert!(clash(&m), "the full plan's blocks");
    let after = problems(&m);
    m.save().unwrap();
    let again = fresh(d.path(), m.root.clone().unwrap());
    assert_eq!(*after, *problems(&again));
}

/// Note FL7 (final fixes I3): a block row carried from the last full plan keeps its fix off ("being rechecked")
/// while the full plan of an edit that resolved it is out; other rows' fixes work after the partial.
#[test]
fn a_carried_block_row_waits_for_the_full_plan() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), wall);
    decided(&mut m, WALL_N, Subtype::SkinSk);
    decided(&mut m, WALL, Subtype::Glow);
    let clash = |m: &AppModel| {
        problems(m)
            .iter()
            .find(|p| p.level == Level::Blocks && p.text.contains("_g and _sk both use slot 3"))
            .cloned()
    };
    let row = clash(&m).expect("the clash blocks");
    assert!(row.carried);
    assert_eq!(m.fix_off_for(&row), None, "no plan out: the fix works");
    m.decide(WALL, Answer::Subtype(Subtype::Diffuse));
    let (partials, full) = collect(&mut m, 1, 1);
    deliver(&mut m, partials);
    assert_eq!(m.fix_off(), None, "the partial landed: plain fixes work");
    let row = clash(&m).expect("the block is carried until the full plan");
    let off = m.fix_off_for(&row).expect("a carried row's fix is off");
    assert!(off.contains("rechecked"), "{off}");
    finish(&mut m, full);
    assert!(clash(&m).is_none(), "the full plan dropped the block");
}

/// Note FL7: the views a partial splices equal a fresh build on the same model, for an edited set and for a set that
/// borrows from it, and Problems' set rows read them at once.
#[test]
fn views_after_a_partial_equal_a_fresh_build() {
    // The leaf becomes a normal: its set's slot and its shader warning change.
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    decided(&mut m, LEAF, Subtype::Diffuse);
    m.decide(LEAF, Answer::Subtype(Subtype::Normal));
    let (partials, _full) = collect(&mut m, 1, 1);
    deliver(&mut m, partials);
    let spliced = views(&m);
    assert!(view_of(&m, "landscape/leaf")
        .slots
        .contains_key(&SlotKind::Normal));
    assert!(
        problems(&m).iter().any(
            |p| matches!(&p.at, At::Set { id, .. } if id == "landscape/leaf")
                && p.text.contains("needs diffuse")
        ),
        "the set's shader row follows the partial"
    );
    m.invalidate_views();
    assert_eq!(*spliced, *views(&m));

    // The leaf borrows the wall's normal; the wall's normal becomes `_sk`, so the borrow finds nothing.
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), wall);
    m.hold_plan_results = false;
    // Pinned, so the share keeps slot 2 when the wall's normal changes its slot (TE3).
    m.edit_docs("borrow", None, true, |_, s| {
        s.set_borrow("landscape/leaf", 2, Some("landscape/wall"));
        s.set_lock("landscape/leaf", 2, true);
    });
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.hold_plan_results = true;
    let leaf = view_of(&m, "landscape/leaf");
    assert!(
        matches!(
            leaf.slots.get(&SlotKind::Normal),
            Some(SlotFill::Borrowed { .. })
        ),
        "{:?} {:?}",
        leaf.slots,
        leaf.missing
    );
    m.decide(WALL_N, Answer::Subtype(Subtype::SkinSk));
    let (partials, _full) = collect(&mut m, 1, 1);
    assert!(
        matches!(&partials[0], WorkerMsg::Partial { result: Ok(_), .. }),
        "a partial"
    );
    deliver(&mut m, partials);
    let spliced = views(&m);
    let leaf = view_of(&m, "landscape/leaf");
    assert!(
        !leaf.slots.contains_key(&SlotKind::Normal) && !leaf.missing.is_empty(),
        "the borrower follows its source: {:?} {:?}",
        leaf.slots,
        leaf.missing
    );
    m.invalidate_views();
    assert_eq!(*spliced, *views(&m));

    // Note JN1 (B2-2): a chain. The leaf borrows the odd set's normal slot, and the odd set borrows the wall's: the
    // leaf fills from the wall, and must follow it after a partial. A pin: the engine's partial groups put every
    // normal borrower in the owner's group, so this partial's scope already holds the leaf, the odd set and the wall
    // (the slot-3 case below is the one a direct borrowers list fails).
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), wall);
    m.hold_plan_results = false;
    m.edit_docs("chain", None, true, |_, s| {
        s.set_borrow("landscape/leaf", 2, Some("landscape/odd"));
        s.set_borrow("landscape/odd", 2, Some("landscape/wall"));
        s.set_lock("landscape/odd", 2, true);
    });
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.hold_plan_results = true;
    let leaf = view_of(&m, "landscape/leaf");
    assert!(
        matches!(
            leaf.slots.get(&SlotKind::Normal),
            Some(SlotFill::Borrowed { from, item }) if from == "landscape/wall" && *item == WALL_N
        ),
        "the leaf fills from the wall through the odd set: {:?} {:?}",
        leaf.slots,
        leaf.missing
    );
    m.decide(WALL_N, Answer::Subtype(Subtype::SkinSk));
    let (partials, _full) = collect(&mut m, 1, 1);
    assert!(
        matches!(&partials[0], WorkerMsg::Partial { result: Ok(_), .. }),
        "a partial"
    );
    deliver(&mut m, partials);
    let spliced = views(&m);
    let leaf = view_of(&m, "landscape/leaf");
    assert!(
        !leaf.slots.contains_key(&SlotKind::Normal)
            && leaf.missing.contains(&Missing::Borrow {
                slot: 2,
                from: "landscape/odd".into(),
                empty: true,
                itself: false,
            }),
        "the far end of the chain follows its source: {:?} {:?}",
        leaf.slots,
        leaf.missing
    );
    m.invalidate_views();
    assert_eq!(*spliced, *views(&m));

    // Note JN1 (B2-2): the same chain on slot 3. The engine's partial groups hold a normal's borrowers (so the chain
    // above is re-planned whole), not a glow's: a partial of the wall alone must still rebuild the leaf, two hops away.
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), wall);
    decided(&mut m, WALL, Subtype::Glow);
    m.hold_plan_results = false;
    m.edit_docs("chain", None, true, |_, s| {
        s.set_borrow("landscape/leaf", 3, Some("landscape/odd"));
        s.set_borrow("landscape/odd", 3, Some("landscape/wall"));
    });
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.hold_plan_results = true;
    let leaf = view_of(&m, "landscape/leaf");
    assert!(
        matches!(
            leaf.slots.get(&SlotKind::Emissive),
            Some(SlotFill::Borrowed { from, item }) if from == "landscape/wall" && *item == WALL
        ),
        "the leaf's glow fills from the wall through the odd set: {:?} {:?}",
        leaf.slots,
        leaf.missing
    );
    m.decide(WALL, Answer::Subtype(Subtype::Diffuse));
    let (partials, _full) = collect(&mut m, 1, 1);
    assert!(
        matches!(&partials[0], WorkerMsg::Partial { result: Ok(_), .. }),
        "a partial"
    );
    deliver(&mut m, partials);
    let spliced = views(&m);
    let leaf = view_of(&m, "landscape/leaf");
    assert!(
        !leaf.slots.contains_key(&SlotKind::Emissive)
            && leaf.missing.contains(&Missing::Borrow {
                slot: 3,
                from: "landscape/odd".into(),
                empty: true,
                itself: false,
            }),
        "the far end of a glow chain follows its source: {:?} {:?}",
        leaf.slots,
        leaf.missing
    );
    m.invalidate_views();
    assert_eq!(*spliced, *views(&m));

    // Notes JN1 (t1), NS15: a loop of shares through the splice path. The leaf shares slot 3 from the odd set, which
    // shares it from the wall, whose own line names the odd set again. The loop closes at the wall, which keeps its
    // own glow, so the odd set and the leaf name it too, until it is a diffuse; then none of the three has a glow. The
    // splice ends and equals a full build, and the borrower always names what its lender names.
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), wall);
    decided(&mut m, WALL, Subtype::Glow);
    m.hold_plan_results = false;
    m.edit_docs("loop", None, true, |_, s| {
        s.set_borrow("landscape/leaf", 3, Some("landscape/odd"));
        s.set_borrow("landscape/odd", 3, Some("landscape/wall"));
        s.set_borrow("landscape/wall", 3, Some("landscape/odd"));
    });
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.hold_plan_results = true;
    assert!(matches!(
        view_of(&m, "landscape/leaf").slots.get(&SlotKind::Emissive),
        Some(SlotFill::Borrowed { from, item }) if from == "landscape/wall" && *item == WALL
    ));
    let glow = |m: &AppModel, id: &str| view_of(m, id).slots.get(&SlotKind::Emissive).cloned();
    assert_eq!(glow(&m, "landscape/leaf"), glow(&m, "landscape/odd"));
    m.decide(WALL, Answer::Subtype(Subtype::Diffuse));
    let (partials, _full) = collect(&mut m, 1, 1);
    assert!(
        matches!(&partials[0], WorkerMsg::Partial { result: Ok(_), .. }),
        "a partial"
    );
    deliver(&mut m, partials);
    let spliced = views(&m);
    let leaf = view_of(&m, "landscape/leaf");
    assert!(
        !leaf.slots.contains_key(&SlotKind::Emissive)
            && leaf.missing.contains(&Missing::Borrow {
                slot: 3,
                from: "landscape/odd".into(),
                empty: true,
                itself: false,
            }),
        "the loop fills nothing after the partial: {:?} {:?}",
        leaf.slots,
        leaf.missing
    );
    assert_eq!(glow(&m, "landscape/leaf"), glow(&m, "landscape/odd"));
    m.invalidate_views();
    assert_eq!(*spliced, *views(&m));
}

/// Plan 3b (E1): a partial plan after a linked-to set's member changes leaves the views a fresh build gives. The
/// linking set (`landscape/rock01`, a PBR set, so it writes a JSON entry) links slot 2 to the plain `landscape/wall`
/// set's normal; the edit is on the wall only. `splice_views` alone rebuilds the wall and its borrowers, not rock01,
/// so rock01's `linked` must not stay stale: a project with a linked slot takes the rebuild-every-view shortcut.
#[test]
fn views_after_a_partial_equal_a_fresh_build_with_a_linked_slot() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), wall);
    // rock01 becomes a PBR set (as `support::pbr_opened` decides it), so `exports_json` holds for it on `cs`.
    m.hold_plan_results = false;
    m.decide("landscape/rock01.png", Answer::Subtype(Subtype::PbrAlbedo));
    m.decide(
        "landscape/rock01_normal.png",
        Answer::Subtype(Subtype::PbrNormal),
    );
    m.decide(
        "landscape/rock01_normal.png",
        Answer::Green(GreenConvention::Directx),
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.run_menu(MenuAction::SlotLink {
        set: "landscape/rock01".into(),
        n: 2,
        item: WALL_N.into(),
    });
    assert!(m.wait_idle(Duration::from_secs(60)));
    let before = view_of(&m, "landscape/rock01").linked[&2].clone();
    assert_eq!(
        before.from.as_deref(),
        Some("landscape/wall"),
        "premise: the link resolves to the wall"
    );
    // A decision on the wall's normal, not a sets-doc edit: a sets-doc edit changes the `ViewKey` and builds every
    // view anyway (`carry_views`, model/mod.rs l.3080-3102, splices only when the key moved inside `items`).
    m.hold_plan_results = true;
    m.decide(WALL_N, Answer::Subtype(Subtype::SkinSk));
    // Wait for one partial and the full plan, as the neighbouring tests do: the two run on separate threads and
    // nothing orders their arrival. A partial always arrives (Ok, or Err when the skeleton refuses), so a refusal
    // fails the premise below at once.
    let (partials, _full) = collect(&mut m, 1, 1);
    assert!(
        matches!(partials.as_slice(), [WorkerMsg::Partial { result: Ok(_), .. }]),
        "premise: the skeleton patched the edit (the partial plan is Ok); a refusal arrives as a partial with an Err result"
    );
    deliver(&mut m, partials);
    let spliced = views(&m);
    assert_ne!(
        view_of(&m, "landscape/rock01").linked[&2],
        before,
        "the link follows its source: the wall's normal is no longer a normal"
    );
    m.invalidate_views();
    assert_eq!(*spliced, *views(&m));
}

/// Plan 3b (E1, ruling 5): a cleared feature slot keeps its `features` through a partial plan of the same set.
#[test]
fn views_after_a_partial_equal_a_fresh_build_with_a_cleared_slot() {
    let d = tempfile::tempdir().unwrap();
    let mut m = no_albedo_pair_with(
        d.path(),
        &[("leaf_g.png", [255, 200, 0], Subtype::PbrEmissive)],
    );
    m.set_slot_command("arch/leaf", 3, SlotCommand::Clear)
        .unwrap();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(
        view_of(&m, "arch/leaf").features.is_some(),
        "premise: the clear sets features"
    );
    m.hold_plan_results = true;
    m.decide("arch/leaf_n.png", Answer::Green(GreenConvention::Opengl)); // a partial over arch/leaf
    let (partials, _full) = collect(&mut m, 1, 1);
    assert!(
        matches!(partials.as_slice(), [WorkerMsg::Partial { result: Ok(_), .. }]),
        "premise: the skeleton patched the edit (the partial plan is Ok); a refusal arrives as a partial with an Err result"
    );
    let applied = m.applied_seq;
    deliver(&mut m, partials);
    assert!(m.applied_seq > applied, "premise: the partial landed");
    let spliced = views(&m);
    m.invalidate_views();
    assert_eq!(*spliced, *views(&m));
}

/// Note HG: a project with texture set records builds every view again after a plan (a fill reads other sets' paths),
/// so the views a partial splices equal a fresh build. The wet map of the shared set goes; the skin set that took it
/// through its record loses it too, though it never borrowed from the shared set by a `borrow` line.
#[test]
fn views_after_a_partial_equal_a_fresh_build_on_a_mapped_project() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("proj");
    for f in [
        "textures/s/x_normal.png",
        "textures/s/x_sk.png",
        "textures/s/x_wet.png",
        "textures/s/e/x.png",
        "textures/s/e/x_rfaos.png",
    ] {
        let p = root.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        image::ImageBuffer::from_fn(64, 64, |x, y| {
            image::Rgb([(x * 4) as u8, (y * 4) as u8, 90u8])
        })
        .save(p)
        .unwrap();
    }
    let rec = |extra: &str| {
        format!(
            "[sets.txst]\nplugin = \"a.esp\"\nformid = \"1\"\nedid = \"E\"\n\
             slot1 = \"textures/s/e/femalebody.dds\"\nslot2 = \"textures/s/body_n.dds\"\n\
             slot3 = \"textures/s/body_sk.dds\"\n{extra}"
        )
    };
    std::fs::write(
        root.join("sdc-project.toml"),
        format!(
            "[[sets]]\nid = \"textures/s/x\"\n{}[[sets]]\nid = \"textures/s/e/x\"\nshader = \"advanced_skin\"\n{}",
            rec(""),
            rec("")
        ),
    )
    .unwrap();
    let mut m = fresh(d.path(), root);
    m.hold_plan_results = true;
    assert!(view_of(&m, "textures/s/e/x").filled.contains_key(&9));
    m.decide("textures/s/x_wet.png", Answer::Subtype(Subtype::Height));
    let (partials, _full) = collect(&mut m, 1, 1);
    deliver(&mut m, partials);
    let spliced = views(&m);
    assert!(
        !view_of(&m, "textures/s/e/x").filled.contains_key(&9),
        "the skin set follows the host's wet"
    );
    m.invalidate_views();
    assert_eq!(*spliced, *views(&m));
}

/// Final fix I2: a full plan builds again only the views of the sets it changed, with no whole build, and the result
/// equals a fresh build. An edit of the sets document, or a plan that changes the engine inputs, builds them whole.
#[test]
fn views_after_a_full_plan_equal_a_fresh_build() {
    // The leaf becomes a normal; only its full plan lands (its partial stays parked).
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), wall);
    decided(&mut m, LEAF, Subtype::Diffuse);
    let _ = views(&m);
    let builds = view_builds(&m);
    m.decide(LEAF, Answer::Subtype(Subtype::Normal));
    let (_partials, full) = collect(&mut m, 1, 1);
    finish(&mut m, full);
    let spliced = views(&m);
    assert!(view_of(&m, "landscape/leaf")
        .slots
        .contains_key(&SlotKind::Normal));
    assert_eq!(
        view_builds(&m),
        builds,
        "no whole build after the full plan"
    );
    m.invalidate_views();
    assert_eq!(*spliced, *views(&m));

    // The leaf borrows the wall's normal (a sets-document edit: built whole), then the wall's normal becomes `_sk`:
    // the borrower outside the edited set follows.
    m.hold_plan_results = false;
    let builds = view_builds(&m);
    // Pinned, so the share keeps slot 2 when the wall's normal changes its slot (TE3).
    m.edit_docs("borrow", None, true, |_, s| {
        s.set_borrow("landscape/leaf", 2, Some("landscape/wall"));
        s.set_lock("landscape/leaf", 2, true);
    });
    assert!(m.wait_idle(Duration::from_secs(60)));
    let _ = views(&m);
    assert!(
        view_builds(&m) > builds,
        "a sets-document edit builds whole"
    );
    assert!(matches!(
        view_of(&m, "landscape/leaf").slots.get(&SlotKind::Normal),
        Some(SlotFill::Borrowed { .. })
    ));
    m.hold_plan_results = true;
    let builds = view_builds(&m);
    m.decide(WALL_N, Answer::Subtype(Subtype::SkinSk));
    let (_partials, full) = collect(&mut m, 1, 1);
    let inputs = m.plan_marks().0;
    finish(&mut m, full);
    let spliced = views(&m);
    let leaf = view_of(&m, "landscape/leaf");
    // The leaf (a normal itself since the first part) loses the borrowed one and lists the empty borrow.
    assert!(
        !matches!(
            leaf.slots.get(&SlotKind::Normal),
            Some(SlotFill::Borrowed { .. })
        ) && !leaf.missing.is_empty(),
        "the borrower follows its source: {:?} {:?}",
        leaf.slots,
        leaf.missing
    );
    // `_sk` changes the engine inputs (output paths), which re-plans once more and moves the views key outside the
    // items: one whole build, as ruled.
    assert!(m.plan_marks().0 > inputs, "the engine inputs changed");
    assert_eq!(view_builds(&m), builds + 1, "built whole once");
    m.invalidate_views();
    assert_eq!(*spliced, *views(&m));
}

/// Final fix round 2 (B): a full plan that changes a helper field (the roughness read as glossiness, packed into the
/// rock's `_rmaos`) and no sub-type: the carried views equal a fresh build.
#[test]
fn views_after_a_helper_change_equal_a_fresh_build() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    let rough = "landscape/rock01_roughness.png";
    let before = shape(&m);
    let _ = views(&m);
    m.hold_plan_results = false;
    m.set_field(rough, "helper.role", json!("glossiness"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_ne!(shape(&m), before, "the plan changed an item");
    let carried = views(&m);
    m.invalidate_views();
    assert_eq!(*carried, *views(&m));
}

/// Final fix (Minor 7): a partial whose sets are not all sets of the landed plan (planned on the skeleton of a full plan
/// that has not landed here yet) is dropped; the panel waits for the full plan.
#[test]
fn a_partial_with_an_unknown_set_is_dropped() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    cutout(&mut m, LEAF);
    let (partials, full) = collect(&mut m, 1, 1);
    let leaf_set = m.item(LEAF).unwrap().set_key.clone().unwrap();
    m.sets.retain(|s| s.key != leaf_set);
    m.invalidate_views();
    let seq = m.applied_seq;
    deliver(&mut m, partials);
    assert_eq!(m.applied_seq, seq, "dropped");
    assert_ne!(policy(&m, LEAF), Some(AlphaPolicy::Cutout));
    assert_eq!(m.fix_off().as_deref(), Some(WAIT));
    finish(&mut m, full);
    assert_eq!(policy(&m, LEAF), Some(AlphaPolicy::Cutout));
}

/// Note FL: the partial alone updates the edited set's item rows: answering an undecided alpha removes its row.
#[test]
fn problems_rows_of_the_edited_set_change_after_partial() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    m.hold_plan_results = false;
    m.decide(LEAF, Answer::Subtype(Subtype::Diffuse));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.hold_plan_results = true;
    let undecided = |m: &AppModel| {
        problems(m)
            .iter()
            .any(|p| p.level == Level::Decide && p.at == At::Texture(LEAF.into()))
    };
    assert!(undecided(&m), "the leaf's alpha is undecided");
    m.decide(LEAF, Answer::Alpha(AlphaPolicy::Cutout));
    let (partials, _full) = collect(&mut m, 1, 1);
    assert!(undecided(&m), "nothing landed yet");
    deliver(&mut m, partials);
    assert!(m.busy(), "the full plan is still out");
    assert!(!undecided(&m), "the partial removed the leaf's Decide row");
}

/// Adds `n` single-texture sets to the model, each a clone of `of`'s item under its own key, set and output.
fn add_copies(m: &mut AppModel, of: &str, n: usize) {
    let item = m.item(of).expect("the item").clone();
    let set = m
        .sets
        .iter()
        .find(|s| item.set_key.as_ref() == Some(&s.key))
        .expect("its set")
        .clone();
    for i in 0..n {
        let key = format!("big/s{i:05}.png");
        let mut it = item.clone();
        it.key.clone_from(&key);
        it.job_key = format!("big/s{i:05}.dds");
        it.set_key = Some(format!("{}{i:05}", set.key));
        let mut s = set.clone();
        s.key = format!("{}{i:05}", set.key);
        s.members = vec![key];
        m.items.push(it);
        m.sets.push(s);
    }
    m.items.sort_by_cached_key(|i| i.key.to_lowercase());
    m.invalidate_views();
}

/// Note FL7: the first frame after a partial builds only the edited set's view again and carries the other views, the
/// export blocks and the asks over. A rebuilt view holds a new `id` allocation; a carried one keeps its own.
#[test]
fn problems_rebuild_after_partial_is_per_set() {
    const N: usize = 40;
    const OTHER: &str = "dlc/landscape/rock01.png";
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |root| colour(&root.join(OTHER), 90));
    m.hold_plan_results = false;
    m.decide(ROCK, Answer::Subtype(Subtype::PbrAlbedo));
    m.set_json_value("landscape/rock01", "rename", Some(json!("rock09")));
    m.decide(OTHER, Answer::Subtype(Subtype::Normal));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.hold_plan_results = true;
    add_copies(&mut m, LEAF, N);
    let ids = |m: &AppModel| -> Vec<(String, *const u8)> {
        views(m)
            .iter()
            .map(|v| (v.id.clone(), v.id.as_ptr()))
            .collect()
    };
    for st in [Subtype::Diffuse, Subtype::Normal] {
        m.decide(OTHER, Answer::Subtype(st));
        let (partials, _full) = collect(&mut m, 1, 0);
        // Read after the last poll: a DDS thumbnail that lands in one drops the views.
        assert!(!problems(&m).is_empty());
        let (before, blocks, asks) = (ids(&m), export_blocks(&m), export_asks(&m));
        assert!(before.len() > N);
        let (whole, lists) = (view_builds(&m), problems_builds(&m));
        for x in partials {
            m.handle_held(x);
        }
        let landed = m.item(OTHER).and_then(|i| i.job.as_ref());
        assert_eq!(landed.map(|j| j.profile.subtype), Some(st), "it landed");
        assert!(!problems(&m).is_empty());
        assert_eq!(problems_builds(&m), lists + 1, "the list was built");
        assert_eq!(view_builds(&m), whole, "no whole build of the views");
        let after = ids(&m);
        let rebuilt: Vec<&str> = after
            .iter()
            .filter(|v| !before.contains(v))
            .map(|v| v.0.as_str())
            .collect();
        assert_eq!(rebuilt, ["dlc/landscape/rock01"], "only the edited set");
        assert!(
            Arc::ptr_eq(&blocks, &export_blocks(&m)),
            "the export blocks were carried"
        );
        assert_eq!(export_asks(&m), asks, "the asks were carried");
    }
}

/// Note FL7: on a big project the first frame after a partial (the set views and Problems) costs under a tenth of the
/// same frame after a full plan. A ratio, but of wall-clock times, so a busy machine can fail it;
/// `problems_rebuild_after_partial_is_per_set` checks the reuse itself.
#[test]
#[ignore = "timing; run alone on a quiet machine"]
fn the_frame_after_a_partial_costs_a_tenth_of_a_full_plans() {
    const N: usize = 4000;
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    add_copies(&mut m, ROCK, N);
    // What a frame reads that a plan invalidates: the Sets column's views and Problems (which reads the export blocks
    // and asks).
    let frame = |m: &AppModel| {
        let n = problems_builds(m);
        let t = Instant::now();
        let v = views(m);
        let p = problems(m);
        let e = t.elapsed();
        assert_eq!(problems_builds(m), n + 1, "the list was built");
        assert!(!p.is_empty() && v.len() > N);
        e
    };
    let full = (0..3)
        .map(|_| {
            m.invalidate_views();
            frame(&m)
        })
        .min()
        .unwrap();
    let (mut splice, mut partial) = (Duration::MAX, Duration::MAX);
    for p in [AlphaPolicy::Cutout, AlphaPolicy::Blend, AlphaPolicy::Cutout] {
        m.set_field(LEAF, "alpha.policy", json!(p));
        let (partials, _full) = collect(&mut m, 1, 0);
        let t = Instant::now();
        for x in partials {
            m.handle_held(x);
        }
        splice = splice.min(t.elapsed());
        assert_eq!(policy(&m, LEAF), Some(p), "the partial landed");
        partial = partial.min(frame(&m));
        m.poll();
    }
    eprintln!(
        "{N} sets: frame after a full plan {full:?}; after a partial: apply {splice:?}, frame {partial:?}"
    );
    assert!(
        partial * 10 < full,
        "the frame after a partial took {partial:?}, not under a tenth of the {full:?} after a full plan"
    );
}

#[test]
fn a_global_edit_sends_no_partial() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    // The export folder is outside `[files]`: the request differs from the landed one.
    m.set_export_folder(d.path().join("export2"));
    assert!(!m.partial_pending);
    let (partials, full) = collect(&mut m, 0, 1);
    assert!(partials.is_empty());
    assert_eq!(
        m.fix_off().as_deref(),
        Some(WAIT),
        "a global edit waits for the full plan"
    );
    finish(&mut m, full);
    // A `[files]` edit after it landed sends one again.
    m.hold_plan_results = true;
    cutout(&mut m, LEAF);
    assert!(m.partial_pending);
    let (_, full) = collect(&mut m, 1, 1);
    finish(&mut m, full);
}

#[test]
fn subtype_edit_on_the_fast_path_clears_an_invalid_format() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    m.hold_plan_results = false;
    let normal = engine::policy::allowed_encodings(Subtype::Normal, m.target);
    let pair = engine::policy::allowed_encodings(Subtype::Diffuse, m.target)
        .into_iter()
        .find(|p| !normal.contains(p))
        .expect("a diffuse encoding a normal map does not allow");
    m.set_format(LEAF, pair.0, pair.1);
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(m
        .project
        .as_ref()
        .unwrap()
        .file_value(LEAF, "format")
        .is_some());
    assert!(m.encoding_note.is_none());
    let steps = m.history.undo.len();
    m.hold_plan_results = true;
    m.set_field(LEAF, "subtype", json!(Subtype::Normal));
    let (partials, full) = collect(&mut m, 1, 1);
    assert!(
        matches!(partials[0], WorkerMsg::Partial { result: Ok(_), .. }),
        "the fast path ran"
    );
    deliver(&mut m, partials);
    finish(&mut m, full);
    let p = m.project.as_ref().unwrap();
    assert_eq!(p.file_value(LEAF, "format"), None);
    assert_eq!(p.file_value(LEAF, "color.tag"), None);
    let (line, _) = m.encoding_note.clone().expect("a note");
    assert!(line.contains("format reset to the default"), "{line}");
    assert_eq!(
        m.history.undo.len(),
        steps + 1,
        "folded into the edit's step"
    );
    m.undo();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(m
        .project
        .as_ref()
        .unwrap()
        .file_value(LEAF, "format")
        .is_some());
}

/// Note NF2 (CODING_STANDARDS B3b): rock01 is BC7 under an inherited `encoder.bc1_weights = "channel"`, so the full
/// plan gives it one ENC-BC1-WEIGHTS-IGNORED Note naming the format. A file-level `linear` removes the Note on the
/// fast re-plan alone, and the full plan behind it and a fresh open agree.
#[test]
fn an_ignored_bc1_weighting_note_clears_on_the_fast_replan() {
    use engine::codes::Code;
    use engine::config::{Bc1Weights, Format};
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |root| {
        std::fs::write(
            root.join("sdc.toml"),
            "[defaults.encoder]\nbc1_weights = \"channel\"\n\n[files.\"landscape/rock01.png\"]\nformat = \"bc7\"\n",
        )
        .unwrap();
    });
    // Undecided, rock01 has a Decide row and no Note.
    decided(&mut m, ROCK, Subtype::Rmaos);
    let notes = |m: &AppModel| -> Vec<(Level, String)> {
        problems(m)
            .iter()
            .filter(|p| {
                p.code == Some(Code::EncBc1WeightsIgnored) && p.at == At::Texture(ROCK.into())
            })
            .map(|p| (p.level, p.shown().to_string()))
            .collect()
    };
    let weights = |m: &AppModel| {
        let p = &m.item(ROCK).unwrap().job.as_ref().unwrap().profile;
        (p.format, p.encoder.bc1_weights)
    };
    assert_eq!(weights(&m), (Format::Bc7, Some(Bc1Weights::Channel)));
    assert_eq!(
        notes(&m),
        [(
            Level::Info,
            "Channel weighted (the BC1/BC3 weighting) has no effect: the format is not BC1 or BC3, so it is ignored. The file is fine."
                .to_string()
        )],
        "the full plan's one Note"
    );
    m.set_field(ROCK, "encoder.bc1_weights", json!("linear"));
    let (partials, full) = collect(&mut m, 1, 1);
    assert!(
        matches!(partials[0], WorkerMsg::Partial { result: Ok(_), .. }),
        "the fast path ran"
    );
    deliver(&mut m, partials);
    assert!(m.busy(), "the full plan is still out");
    assert_eq!(weights(&m), (Format::Bc7, Some(Bc1Weights::Linear)));
    assert_eq!(notes(&m), vec![], "the partial alone removed the Note");
    finish(&mut m, full);
    assert_eq!(notes(&m), vec![], "the full plan agrees");
    m.save().unwrap();
    let again = fresh(d.path(), m.root.clone().unwrap());
    assert_eq!(weights(&again), (Format::Bc7, Some(Bc1Weights::Linear)));
    assert_eq!(notes(&again), vec![], "a fresh open agrees");
}

/// Note NF4 (CODING_STANDARDS B3b): a Format reset from rock01's own BC1 to the inherited BC7 drops its own channel
/// pick once the full plan says what the format is. The fast re-plan alone writes nothing, so the pick is still there
/// and the engine ignores it on BC7; the full plan's follow-up drops it, in the reset's undo step.
#[test]
fn a_format_reset_drops_the_channel_pick_after_the_full_plan() {
    use engine::codes::Code;
    use engine::config::{ColorTag, Format};
    use sdc_gui::model::fields::BC1_WEIGHTING;
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    decided(&mut m, ROCK, Subtype::Rmaos);
    m.hold_plan_results = false;
    m.set_format(ROCK, Format::Bc1, ColorTag::Unorm);
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.set_field(ROCK, BC1_WEIGHTING, json!("channel"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.hold_plan_results = true;
    let state = |m: &AppModel| {
        let j = m.item(ROCK).unwrap().job.as_ref().unwrap();
        let ignored = j
            .warnings
            .iter()
            .any(|w| w.code == Code::EncBc1WeightsIgnored);
        let own = m.project.as_ref().unwrap().file_value(ROCK, BC1_WEIGHTING);
        (j.profile.format, own, ignored)
    };
    assert_eq!(state(&m), (Format::Bc1, Some(json!("channel")), false));
    let steps = m.history.undo.len();
    m.clear_field(ROCK, "format");
    let (partials, full) = collect(&mut m, 1, 1);
    assert!(
        matches!(partials[0], WorkerMsg::Partial { result: Ok(_), .. }),
        "the fast path ran"
    );
    deliver(&mut m, partials);
    assert!(m.busy(), "the full plan is still out");
    assert_eq!(
        state(&m),
        (Format::Bc7, Some(json!("channel")), true),
        "the partial alone writes nothing"
    );
    finish(&mut m, full);
    assert_eq!(
        state(&m),
        (Format::Bc7, None, false),
        "the full plan drops it"
    );
    assert_eq!(m.history.undo.len(), steps + 1, "in the reset's step");
}

/// rock01 and leaf as BC1 diffuses, each with its own Channel weighted pick; plans run through, then results are held.
fn two_channel_picks(m: &mut AppModel) -> Vec<String> {
    use engine::config::{ColorTag, Format};
    use sdc_gui::model::fields::BC1_WEIGHTING;
    decided(m, ROCK, Subtype::Rmaos);
    decided(m, LEAF, Subtype::Rmaos);
    m.hold_plan_results = false;
    m.decide(LEAF, Answer::Alpha(AlphaPolicy::Remove));
    let keys = vec![ROCK.to_string(), LEAF.to_string()];
    for k in &keys {
        m.set_format(k, Format::Bc1, ColorTag::Unorm);
        assert!(m.wait_idle(Duration::from_secs(60)));
        m.set_field(k, BC1_WEIGHTING, json!("channel"));
        assert!(m.wait_idle(Duration::from_secs(60)));
    }
    m.hold_plan_results = true;
    keys
}

/// `k`'s format, its own `encoder.bc1_weights`, and whether it has an ENC-BC1-WEIGHTS-IGNORED Note.
fn bc1_state(m: &AppModel, k: &str) -> (engine::config::Format, Option<serde_json::Value>, bool) {
    let j = m.item(k).unwrap().job.as_ref().unwrap();
    let ignored = j
        .warnings
        .iter()
        .any(|w| w.code == engine::codes::Code::EncBc1WeightsIgnored);
    let own = m
        .project
        .as_ref()
        .unwrap()
        .file_value(k, sdc_gui::model::fields::BC1_WEIGHTING);
    (j.profile.format, own, ignored)
}

/// Note NF4 (review A3, CODING_STANDARDS B3b): a bulk Format reset over two own channel picks. The fast re-plan alone
/// writes nothing; the full plan drops both picks in the bulk reset's one step, and one Undo brings back both formats
/// and both picks.
#[test]
fn a_bulk_format_reset_drops_the_channel_picks_in_its_step() {
    use engine::config::Format;
    use sdc_gui::model::bulk::BulkOp;
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    let keys = two_channel_picks(&mut m);
    let steps = m.history.undo.len();
    m.apply_bulk_edit(&keys, "format", BulkOp::Clear);
    let pushes = m.history.pushes;
    let (partials, full) = collect(&mut m, 1, 1);
    assert!(
        matches!(partials[0], WorkerMsg::Partial { result: Ok(_), .. }),
        "the fast path ran"
    );
    deliver(&mut m, partials);
    assert!(m.busy(), "the full plan is still out");
    for k in &keys {
        assert_eq!(
            bc1_state(&m, k),
            (Format::Bc7, Some(json!("channel")), true),
            "{k}: the partial alone writes nothing"
        );
    }
    finish(&mut m, full);
    for k in &keys {
        assert_eq!(
            bc1_state(&m, k),
            (Format::Bc7, None, false),
            "{k}: the full plan drops it"
        );
    }
    assert_eq!(m.history.undo.len(), steps + 1, "in the bulk reset's step");
    // Final review 4: both drops are one snapshot folded into the reset's step, not one step pushed per texture.
    assert_eq!(m.history.pushes, pushes, "no push per texture");
    m.undo();
    assert!(m.wait_idle(Duration::from_secs(60)));
    for k in &keys {
        assert_eq!(
            bc1_state(&m, k),
            (Format::Bc1, Some(json!("channel")), false),
            "{k}: one Undo"
        );
    }
}

/// Note NF4 (final review 3, CODING_STANDARDS B3b): a Format reset over rock01's own channel pick is undone before
/// its full plan lands, so its follow-up never ran, then redone. The step keeps its follow-up, so the redone reset's
/// fast re-plan writes nothing and its full plan drops the pick in the redone step: no hidden override, no Note, and
/// one Undo still brings back BC1 and the pick.
#[test]
fn a_redo_after_an_early_undo_completes_the_format_reset() {
    use engine::config::{ColorTag, Format};
    use sdc_gui::model::fields::BC1_WEIGHTING;
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    decided(&mut m, ROCK, Subtype::Rmaos);
    m.hold_plan_results = false;
    m.set_format(ROCK, Format::Bc1, ColorTag::Unorm);
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.set_field(ROCK, BC1_WEIGHTING, json!("channel"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.hold_plan_results = true;
    let steps = m.history.undo.len();
    m.clear_field(ROCK, "format");
    let (reset_p, reset_f) = collect(&mut m, 1, 1);
    deliver(&mut m, reset_p);
    assert_eq!(
        bc1_state(&m, ROCK),
        (Format::Bc7, Some(json!("channel")), true),
        "premise: the reset's partial alone writes nothing"
    );
    m.undo();
    let (undo_p, undo_f) = collect(&mut m, 1, 1);
    m.redo();
    let (redo_p, redo_f) = collect(&mut m, 1, 1);
    deliver(&mut m, redo_p);
    assert_eq!(
        bc1_state(&m, ROCK),
        (Format::Bc7, Some(json!("channel")), true),
        "the redone reset's partial writes nothing"
    );
    // The older messages are stale by now and dropped; the redone reset's full plan lands last.
    let rest = reset_f
        .into_iter()
        .chain(undo_p)
        .chain(undo_f)
        .chain(redo_f)
        .collect();
    finish(&mut m, rest);
    assert_eq!(
        bc1_state(&m, ROCK),
        (Format::Bc7, None, false),
        "the redone reset's full plan drops it"
    );
    assert_eq!(m.history.undo.len(), steps + 1, "in the redone step");
    m.undo();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(
        bc1_state(&m, ROCK),
        (Format::Bc1, Some(json!("channel")), false),
        "one Undo"
    );
}

/// Notes NF4, PB6 (CODING_STANDARDS B3b): leaf owns `perceptual = true` over the project's inherited `true`. A Channel
/// weighted pick by Copy settings or by a bulk edit writes `perceptual = false` with it at once, so the fast re-plan
/// alone and the full plan both encode it. One step: one Undo brings back leaf's own `perceptual = true` and no pick.
#[test]
fn a_copied_or_bulk_channel_pick_overrides_an_inherited_perceptual_at_once() {
    use engine::config::{Bc1Weights, ColorTag, Format};
    use sdc_gui::model::bulk::BulkOp;
    use sdc_gui::model::fields::BC1_WEIGHTING;
    for how in ["copy", "bulk"] {
        let d = tempfile::tempdir().unwrap();
        let mut m = open(d.path(), |root| {
            std::fs::write(
                root.join("sdc.toml"),
                "[defaults.encoder]\nperceptual = true\n",
            )
            .unwrap();
        });
        decided(&mut m, ROCK, Subtype::Rmaos);
        decided(&mut m, LEAF, Subtype::Rmaos);
        m.hold_plan_results = false;
        m.decide(LEAF, Answer::Alpha(AlphaPolicy::Remove));
        for k in [ROCK, LEAF] {
            m.set_format(k, Format::Bc1, ColorTag::Unorm);
            assert!(m.wait_idle(Duration::from_secs(60)));
        }
        m.set_field(ROCK, BC1_WEIGHTING, json!("channel"));
        assert!(m.wait_idle(Duration::from_secs(60)));
        m.project
            .as_mut()
            .unwrap()
            .set_file_value(LEAF, "encoder.perceptual", &json!(true));
        m.replan();
        assert!(m.wait_idle(Duration::from_secs(60)));
        m.hold_plan_results = true;
        let own = |m: &AppModel| {
            (
                own_of(m, LEAF, "encoder.perceptual"),
                own_of(m, LEAF, BC1_WEIGHTING),
            )
        };
        let encodes = |m: &AppModel| {
            let p = job_of(m, LEAF).profile;
            (p.encoder.perceptual, p.encoder.bc1_weights)
        };
        assert_eq!(own(&m), (Some(json!(true)), None), "premise: {how}");
        let steps = m.history.undo.len();
        if how == "copy" {
            m.apply_copy_settings(ROCK, &[LEAF.to_string()], &[BC1_WEIGHTING.to_string()]);
        } else {
            m.apply_bulk_edit(
                &[LEAF.to_string()],
                BC1_WEIGHTING,
                BulkOp::Set(json!("channel")),
            );
        }
        let (partials, full) = collect(&mut m, 1, 1);
        assert!(
            matches!(partials[0], WorkerMsg::Partial { result: Ok(_), .. }),
            "{how}: the fast path ran"
        );
        deliver(&mut m, partials);
        let picked = (Some(json!(false)), Some(json!("channel")));
        let encoded = (false, Some(Bc1Weights::Channel));
        assert_eq!(
            (own(&m), encodes(&m)),
            (picked.clone(), encoded),
            "{how}: the partial"
        );
        finish(&mut m, full);
        assert_eq!(
            (own(&m), encodes(&m)),
            (picked, encoded),
            "{how}: the full plan"
        );
        assert_eq!(m.history.undo.len(), steps + 1, "{how}: one step");
        m.undo();
        assert!(m.wait_idle(Duration::from_secs(60)));
        assert_eq!(own(&m), (Some(json!(true)), None), "{how}: one Undo");
    }
}

/// Note NF4 (final review 4, CODING_STANDARDS B3b): leaf, its own BC1 or BC3 with its own channel pick, becomes a
/// height map, a grey map that takes BC4 or R8 only. The fast re-plan writes nothing; the full plan's automatic
/// cleanup (Note JG3) clears the format, and the next settled plan drops the pick the inherited format leaves inert,
/// both in the type edit's step: one Undo brings back the type, the format and the pick.
#[test]
fn an_automatic_format_clear_drops_the_channel_pick_in_the_type_edits_step() {
    use engine::config::Format;
    use sdc_gui::model::fields::BC1_WEIGHTING;
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    decided(&mut m, LEAF, Subtype::Diffuse);
    m.hold_plan_results = false;
    m.decide(LEAF, Answer::Alpha(AlphaPolicy::Cutout));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let allowed = |st| sdc_gui::model::format_rule::allowed(st, m.target);
    let height = allowed(Subtype::Height);
    let pair = allowed(Subtype::Diffuse)
        .into_iter()
        .find(|p| matches!(p.0, Format::Bc1 | Format::Bc3) && !height.contains(p))
        .expect("a BC1 or BC3 diffuse encoding a height map does not allow");
    m.set_format(LEAF, pair.0, pair.1);
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.set_field(LEAF, BC1_WEIGHTING, json!("channel"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.hold_plan_results = true;
    let state = |m: &AppModel| {
        (
            job_of(m, LEAF).profile.subtype,
            own_of(m, LEAF, "format").is_some(),
            own_of(m, LEAF, BC1_WEIGHTING),
        )
    };
    assert_eq!(
        state(&m),
        (Subtype::Diffuse, true, Some(json!("channel"))),
        "premise"
    );
    let steps = m.history.undo.len();
    m.set_field(LEAF, "subtype", json!(Subtype::Height));
    let (partials, full) = collect(&mut m, 1, 1);
    deliver(&mut m, partials);
    let (_, format, pick) = state(&m);
    assert_eq!(
        (format, pick),
        (true, Some(json!("channel"))),
        "the partial (or its request for a full plan) writes nothing"
    );
    finish(&mut m, full);
    let f = job_of(&m, LEAF).profile.format;
    assert!(
        !matches!(f, Format::Bc1 | Format::Bc3),
        "premise: the normal's own format is {f:?}"
    );
    assert_eq!(
        state(&m),
        (Subtype::Height, false, None),
        "the cleanup and its follow-up"
    );
    assert!(!bc1_state(&m, LEAF).2, "no ignored-setting Note");
    let note = m.encoding_note.as_ref().map(|(line, _)| line.clone());
    assert!(
        note.as_deref()
            .is_some_and(|l| l.contains("format reset to the default")),
        "the cleanup's note survives its follow-up: {note:?}"
    );
    assert_eq!(m.history.undo.len(), steps + 1, "in the type edit's step");
    m.undo();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(
        state(&m),
        (Subtype::Diffuse, true, Some(json!("channel"))),
        "one Undo"
    );
}

/// Final re-review R4: the automatic cleanup gives leaf's type step (it had no merge key) a key for its follow-up
/// without a push. rock01's Format reset after it, over its own Channel pick, is a step of its own: it never takes
/// that key and merges into the type step. One Undo takes back rock01's reset only, a second leaf's type change.
#[test]
fn a_format_reset_after_an_automatic_cleanup_is_its_own_undo_step() {
    use engine::config::Format;
    use sdc_gui::model::fields::BC1_WEIGHTING;
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    decided(&mut m, LEAF, Subtype::Diffuse);
    decided(&mut m, ROCK, Subtype::Diffuse);
    m.hold_plan_results = false;
    m.decide(LEAF, Answer::Alpha(AlphaPolicy::Cutout));
    assert!(m.wait_idle(Duration::from_secs(60)));
    let allowed = |st| sdc_gui::model::format_rule::allowed(st, m.target);
    let height = allowed(Subtype::Height);
    let pair = allowed(Subtype::Diffuse)
        .into_iter()
        .find(|p| matches!(p.0, Format::Bc1 | Format::Bc3) && !height.contains(p))
        .expect("a BC1 or BC3 diffuse encoding a height map does not allow");
    for k in [LEAF, ROCK] {
        m.set_format(k, pair.0, pair.1);
        assert!(m.wait_idle(Duration::from_secs(60)));
        m.set_field(k, BC1_WEIGHTING, json!("channel"));
        assert!(m.wait_idle(Duration::from_secs(60)));
    }
    let state = |m: &AppModel, k: &str| {
        (
            job_of(m, k).profile.subtype,
            own_of(m, k, "format").is_some(),
            own_of(m, k, BC1_WEIGHTING),
        )
    };
    let picked = (Subtype::Diffuse, true, Some(json!("channel")));
    assert_eq!(
        (state(&m, LEAF), state(&m, ROCK)),
        (picked.clone(), picked.clone()),
        "premise"
    );
    let steps = m.history.undo.len();
    m.set_field(LEAF, "subtype", json!(Subtype::Height));
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(
        state(&m, LEAF),
        (Subtype::Height, false, None),
        "premise: the cleanup and its follow-up"
    );
    assert_eq!(m.history.undo.len(), steps + 1, "premise: one type step");
    m.clear_field(ROCK, "format");
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(own_of(&m, ROCK, "format").is_none(), "premise: the reset");
    assert_eq!(m.history.undo.len(), steps + 2, "two steps");
    m.undo();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(
        (state(&m, LEAF), state(&m, ROCK)),
        ((Subtype::Height, false, None), picked.clone()),
        "the first Undo takes back rock01's reset only"
    );
    m.undo();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(
        (state(&m, LEAF), state(&m, ROCK)),
        (picked.clone(), picked),
        "the second Undo takes back leaf's type change"
    );
}

/// Note NF4 (review A4, CODING_STANDARDS B3b): rock01 keeps the old Perceptual tick's own `perceptual = false` over an
/// inherited `true`. Copy settings copies its row as Linear, so the fast re-plan and the full plan both show leaf,
/// which inherited Perceptual, encoding without it.
#[test]
fn a_copied_legacy_perceptual_off_reads_linear_on_the_fast_replan() {
    use engine::config::{ColorTag, Format};
    use sdc_gui::model::fields::BC1_WEIGHTING;
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |root| {
        std::fs::write(
            root.join("sdc.toml"),
            "[defaults.encoder]\nperceptual = true\n",
        )
        .unwrap();
    });
    decided(&mut m, ROCK, Subtype::Diffuse);
    decided(&mut m, LEAF, Subtype::Diffuse);
    m.hold_plan_results = false;
    m.decide(LEAF, Answer::Alpha(AlphaPolicy::Cutout));
    for k in [ROCK, LEAF] {
        m.set_format(k, Format::Bc1, ColorTag::Unorm);
        assert!(m.wait_idle(Duration::from_secs(60)));
    }
    m.project
        .as_mut()
        .unwrap()
        .set_file_value(ROCK, "encoder.perceptual", &json!(false));
    m.replan();
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.hold_plan_results = true;
    let perceptual = |m: &AppModel, k: &str| {
        m.item(k)
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .profile
            .encoder
            .perceptual
    };
    assert!(
        !perceptual(&m, ROCK) && perceptual(&m, LEAF),
        "premise: rock01 off, leaf inherits"
    );
    m.apply_copy_settings(ROCK, &[LEAF.to_string()], &[BC1_WEIGHTING.to_string()]);
    let (partials, full) = collect(&mut m, 1, 1);
    assert!(
        matches!(partials[0], WorkerMsg::Partial { result: Ok(_), .. }),
        "the fast path ran"
    );
    deliver(&mut m, partials);
    let own = |m: &AppModel| {
        let p = m.project.as_ref().unwrap();
        (
            p.file_value(LEAF, "encoder.perceptual"),
            p.file_value(LEAF, BC1_WEIGHTING),
        )
    };
    assert_eq!(own(&m), (Some(json!(false)), Some(json!("linear"))));
    assert!(!perceptual(&m, LEAF), "the partial");
    finish(&mut m, full);
    assert!(!perceptual(&m, LEAF), "the full plan");
}

const ONE_BIT: &str = "1-bit alpha BC1 keeps the plain or perceptual weights";

/// Packed maps of three or more channels other than `_rmaos` (Note NR4), one of which takes BC1 (the copy destinations'
/// type).
const OTHER_TYPES: [Subtype; 3] = [
    Subtype::GenericData,
    Subtype::SkinRfaos,
    Subtype::ComplexMaterial,
];

fn job_of(m: &AppModel, k: &str) -> engine::policy::ResolvedJob {
    m.item(k).unwrap().job.clone().unwrap()
}

fn own_of(m: &AppModel, k: &str, f: &str) -> Option<serde_json::Value> {
    m.project.as_ref().unwrap().file_value(k, f)
}

/// Note NF4: Copy settings' reason for no BC1/BC3 weighting write beside a Texture type write.
const TYPE_COPIED: &str =
    "Texture type is copied too; copy the weighting again once the new type is applied";

/// The BC1/BC3 weighting line of the Copy report.
fn weighting_line(m: &AppModel) -> String {
    let r = m.bulk.report.as_deref().unwrap_or_default();
    r.lines()
        .find(|l| l.starts_with("BC1/BC3 weighting: "))
        .unwrap_or_default()
        .to_string()
}

/// Note NF4 (re-review item 2): a project on `target` whose user preset `mine` sets `diffuse_encoder` under
/// `[subtypes.rmaos.encoder]`. rock01 is a BC3 diffuse with its own Channel weighted pick, leaf its own BC1 of
/// another colour type that takes BC1 (returned). `extra` adds files first. Plans run through, then results are held.
fn copy_type_fixture(
    dir: &Path,
    target: engine::config::Target,
    diffuse_encoder: &str,
    extra: impl FnOnce(&Path),
) -> (AppModel, Subtype) {
    use engine::config::{ColorTag, Format};
    use sdc_gui::model::fields::BC1_WEIGHTING;
    let presets = dir.join("presets");
    std::fs::create_dir_all(&presets).unwrap();
    let base = engine::presets::default_preset_for(target);
    // The candidate destination types encode without Perceptual, whatever the base preset gives them.
    let plain: String = OTHER_TYPES
        .iter()
        .map(|st| format!("\n[subtypes.{}.encoder]\nperceptual = false\n", st.id()))
        .collect();
    std::fs::write(
        presets.join("mine.toml"),
        format!(
            "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"{base}\"\n\n\
             [subtypes.rmaos.encoder]\n{diffuse_encoder}\n{plain}"
        ),
    )
    .unwrap();
    let root = mod_folder(dir);
    extra(&root);
    let target_id = serde_json::to_value(target).unwrap();
    std::fs::write(
        root.join("sdc.toml"),
        format!(
            "target = \"{}\"\npreset = \"mine\"\n",
            target_id.as_str().unwrap()
        ),
    )
    .unwrap();
    let settings = GuiSettings {
        export_folder: Some(dir.join("export")),
        ..GuiSettings::default()
    };
    let mut m = AppModel::new(settings, None, session());
    m.user_presets = Some(presets);
    m.accept = engine::policy::AcceptSuggestions::None;
    m.open_folder(root);
    assert!(m.wait_idle(Duration::from_secs(60)));
    choose_export(&mut m, dir.join("export"));
    assert_eq!(m.target, target, "premise: the project's target");
    let allowed = |st: Subtype| sdc_gui::model::format_rule::allowed(st, m.target);
    assert!(
        allowed(Subtype::Rmaos).contains(&(Format::Bc1, ColorTag::Unorm))
            && allowed(Subtype::Rmaos).contains(&(Format::Bc3, ColorTag::Unorm)),
        "premise: diffuse takes BC1 and BC3"
    );
    let other = OTHER_TYPES
        .into_iter()
        .find(|st| allowed(*st).contains(&(Format::Bc1, ColorTag::Unorm)))
        .expect("a colour type that takes BC1");
    decided(&mut m, ROCK, Subtype::Rmaos);
    decided(&mut m, LEAF, other);
    m.hold_plan_results = false;
    m.set_field(ROCK, "alpha.policy", json!("data"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.set_format(ROCK, Format::Bc3, ColorTag::Unorm);
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.set_field(ROCK, BC1_WEIGHTING, json!("channel"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.set_format(LEAF, Format::Bc1, ColorTag::Unorm);
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.hold_plan_results = true;
    let rock = job_of(&m, ROCK);
    assert_eq!(
        (rock.profile.subtype, rock.profile.format),
        (Subtype::Rmaos, Format::Bc3),
        "premise: the source"
    );
    assert_eq!(
        rock.profile.encoder.bc1_weights,
        Some(engine::config::Bc1Weights::Channel)
    );
    let leaf = job_of(&m, LEAF);
    assert_eq!(
        (
            leaf.profile.subtype,
            leaf.profile.format,
            leaf.profile.bc1_one_bit_alpha(),
            leaf.profile.encoder.perceptual,
            own_of(&m, LEAF, "format").is_some(),
            own_of(&m, LEAF, BC1_WEIGHTING),
        ),
        (other, Format::Bc1, false, false, true, None),
        "premise: the destination is its own BC1, not 1-bit, not perceptual, with no pick"
    );
    (m, other)
}

fn copy_type_and_channel(m: &mut AppModel) {
    m.apply_copy_settings(
        ROCK,
        &[LEAF.to_string()],
        &[
            "subtype".to_string(),
            sdc_gui::model::fields::BC1_WEIGHTING.to_string(),
        ],
    );
}

/// The Copy report's weighting line when the copied Texture type skipped the one destination's weighting.
fn type_copied_line() -> String {
    format!("BC1/BC3 weighting: written to 0 of 1; locked on 1 of 1: {TYPE_COPIED}")
}

/// Note NF4 (fix round 4, CODING_STANDARDS B3b): Copying Texture type (diffuse, from a BC3 source) and Channel
/// weighted onto a BC1 texture of another type writes the type and skips the weighting at the click, with the reason
/// in the report, whether the new type's preset would accept Channel weighted (no preset change) or turn on 1-bit
/// alpha (`bc1_alpha = true` for diffuses). The partial and the full plan both show the destination as a diffuse with
/// neither weighting key of its own and no ignored-setting Note.
#[test]
fn a_copied_type_skips_the_weighting_at_the_click() {
    use engine::config::{Format, Target};
    for (diffuse_encoder, one_bit) in [("", false), ("bc1_alpha = true", true)] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, _) = copy_type_fixture(d.path(), Target::Cs, diffuse_encoder, |_| {});
        assert_eq!(
            job_of(&m, ROCK).profile.encoder.bc1_alpha,
            one_bit,
            "premise: the diffuse preset's 1-bit alpha ({diffuse_encoder:?})"
        );
        copy_type_and_channel(&mut m);
        assert_eq!(weighting_line(&m), type_copied_line(), "at the click");
        let state = |m: &AppModel| {
            let p = job_of(m, LEAF).profile;
            (
                p.subtype,
                p.bc1_one_bit_alpha(),
                own_of(m, LEAF, "encoder.perceptual"),
                bc1_state(m, LEAF),
            )
        };
        let want = (Subtype::Rmaos, one_bit, None, (Format::Bc1, None, false));
        let (partials, full) = collect(&mut m, 1, 1);
        assert!(
            matches!(partials[0], WorkerMsg::Partial { result: Ok(_), .. }),
            "the fast path ran"
        );
        deliver(&mut m, partials);
        assert_eq!(state(&m), want, "the partial ({diffuse_encoder:?})");
        finish(&mut m, full);
        assert_eq!(state(&m), want, "the full plan ({diffuse_encoder:?})");
    }
}

/// Note NF4 (fix round 4, CODING_STANDARDS B3b): on Community Shaders, leaf sits in a set with a fuzz map, so its
/// type change makes the fast re-plan ask for a full plan (Fuzz-19). The skip at the click does not depend on that:
/// the full plan alone shows leaf a 1-bit-alpha diffuse with no own pick and no ignored-setting Note.
#[test]
fn a_copied_type_skips_the_weighting_when_only_the_full_plan_lands() {
    use engine::config::{Format, Target};
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = copy_type_fixture(d.path(), Target::Cs, "bc1_alpha = true", |root| {
        image::GrayImage::from_fn(64, 64, |x, _| image::Luma([x as u8]))
            .save(root.join("landscape/leaf_fuzz.png"))
            .unwrap();
    });
    copy_type_and_channel(&mut m);
    assert_eq!(weighting_line(&m), type_copied_line(), "at the click");
    let (partials, full) = collect(&mut m, 1, 1);
    assert!(
        matches!(&partials[0], WorkerMsg::Partial { result: Err(e), .. } if e.contains("full")),
        "premise: the fast path asks for a full plan"
    );
    deliver(&mut m, partials);
    finish(&mut m, full);
    let leaf = job_of(&m, LEAF);
    assert_eq!(leaf.profile.subtype, Subtype::Rmaos);
    assert!(leaf.profile.bc1_one_bit_alpha(), "the full plan: 1-bit");
    assert_eq!(
        bc1_state(&m, LEAF),
        (Format::Bc1, None, false),
        "the full plan"
    );
    assert_eq!(weighting_line(&m), type_copied_line(), "the full plan");
}

/// Note NF4 (fix round 4, the Perceptual case): the user preset turns on Perceptual for diffuses, and rock01's
/// Channel weighted pick carries its own `perceptual = false`. Copying Texture type, Format (BC3) and Channel weighted
/// onto leaf writes the type and the format and skips the weighting, so leaf gets neither weighting key (no
/// `perceptual = false` either) on the fast re-plan or the full plan. The copy is one step: one Undo restores leaf's
/// type and its own BC1.
#[test]
fn one_undo_takes_back_a_copy_whose_weighting_was_skipped() {
    use engine::config::{Format, Target};
    use sdc_gui::model::fields::BC1_WEIGHTING;
    let d = tempfile::tempdir().unwrap();
    let (mut m, other) = copy_type_fixture(d.path(), Target::Cs, "perceptual = true", |_| {});
    m.hold_plan_results = false;
    m.set_field(LEAF, "alpha.policy", json!("data"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.hold_plan_results = true;
    assert!(
        own_of(&m, ROCK, "encoder.perceptual") == Some(json!(false)),
        "premise: the source's pick overrides the inherited Perceptual"
    );
    let steps = m.history.undo.len();
    m.apply_copy_settings(
        ROCK,
        &[LEAF.to_string()],
        &[
            "subtype".to_string(),
            "format".to_string(),
            BC1_WEIGHTING.to_string(),
        ],
    );
    assert_eq!(weighting_line(&m), type_copied_line(), "at the click");
    let state = |m: &AppModel| {
        (
            job_of(m, LEAF).profile.subtype,
            own_of(m, LEAF, "encoder.perceptual"),
            bc1_state(m, LEAF),
        )
    };
    let want = (Subtype::Rmaos, None, (Format::Bc3, None, false));
    let (partials, full) = collect(&mut m, 1, 1);
    assert!(
        matches!(partials[0], WorkerMsg::Partial { result: Ok(_), .. }),
        "the fast path ran"
    );
    deliver(&mut m, partials);
    assert_eq!(state(&m), want, "the partial");
    finish(&mut m, full);
    assert_eq!(state(&m), want, "the full plan");
    assert_eq!(m.history.undo.len(), steps + 1, "one step");
    m.undo();
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(
        state(&m),
        (other, None, (Format::Bc1, None, false)),
        "one Undo"
    );
}

/// Note NF4 (fix round 4, re-review r3 finding 2): leaf's own 1-bit alpha locks Channel weighted before the copy, but
/// that lock reads the old type's profile, so Copy of Texture type and Channel weighted reports the type's reason, not
/// the 1-bit lock's; the full plan shows no own pick.
#[test]
fn a_copied_type_replaces_an_earlier_lock_reason() {
    use engine::config::{Format, Target};
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = copy_type_fixture(d.path(), Target::Cs, "", |_| {});
    m.hold_plan_results = false;
    m.set_field(LEAF, "encoder.bc1_alpha", json!(true));
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(job_of(&m, LEAF).profile.bc1_one_bit_alpha(), "premise");
    copy_type_and_channel(&mut m);
    assert_eq!(weighting_line(&m), type_copied_line(), "at the click");
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(job_of(&m, LEAF).profile.subtype, Subtype::Rmaos);
    assert_eq!(
        bc1_state(&m, LEAF),
        (Format::Bc1, None, false),
        "the full plan"
    );
}

const STONE: &str = "landscape/stone.png";
const BC1_WEIGHTING_FIELD: &str = sdc_gui::model::fields::BC1_WEIGHTING;

/// `copy_type_fixture` (no preset change) plus stone, its own opaque BC1 diffuse (the source's type) with no
/// weighting pick, and leaf's other type (returned). Plans run through; results are not held.
fn copy_type_fixture_with_stone(dir: &Path) -> (AppModel, Subtype) {
    use engine::config::{ColorTag, Format, Target};
    let (mut m, other) = copy_type_fixture(dir, Target::Cs, "", |root| {
        image::RgbImage::from_fn(64, 64, |x, y| {
            image::Rgb([(x * 4) as u8, 60, (y * 4) as u8])
        })
        .save(root.join(STONE))
        .unwrap();
    });
    decided(&mut m, STONE, Subtype::Rmaos);
    m.hold_plan_results = false;
    m.set_format(STONE, Format::Bc1, ColorTag::Unorm);
    assert!(m.wait_idle(Duration::from_secs(60)));
    let p = job_of(&m, STONE).profile;
    assert_eq!(
        (
            p.subtype,
            p.format,
            p.bc1_one_bit_alpha(),
            own_of(&m, STONE, BC1_WEIGHTING_FIELD)
        ),
        (Subtype::Rmaos, Format::Bc1, false, None),
        "premise: stone"
    );
    (m, other)
}

/// Note NF4 (round 5): stone's type change to leaf's other type is still planning (its results held, so stone's
/// landed profile still says diffuse) when rock01's diffuse and Channel weighted are copied onto it. The copy changes
/// stone's document type back, so the weighting is skipped; once the plans land stone is a diffuse with no own pick.
#[test]
fn a_copy_over_a_pending_type_edit_skips_by_the_document() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, other) = copy_type_fixture_with_stone(d.path());
    m.hold_plan_results = true;
    m.set_field(STONE, "subtype", json!(other));
    let (partials, full) = collect(&mut m, 1, 1);
    assert_eq!(
        job_of(&m, STONE).profile.subtype,
        Subtype::Rmaos,
        "premise: stale"
    );
    m.apply_copy_settings(
        ROCK,
        &[STONE.to_string()],
        &["subtype".to_string(), BC1_WEIGHTING_FIELD.to_string()],
    );
    assert_eq!(weighting_line(&m), type_copied_line(), "at the click");
    finish(&mut m, partials.into_iter().chain(full).collect());
    assert_eq!(job_of(&m, STONE).profile.subtype, Subtype::Rmaos);
    assert_eq!(own_of(&m, STONE, BC1_WEIGHTING_FIELD), None, "no pick");
}

/// Note NF4: Copy settings' reason for no BC1/BC3 weighting write while the source's or the destination's plan is
/// behind its documents.
const PLAN_RUNNING: &str = "a plan is still running; copy the weighting again once it finishes";

/// The Copy report's weighting line when a running plan skipped the one destination's weighting.
fn plan_running_line() -> String {
    format!("BC1/BC3 weighting: written to 0 of 1; locked on 1 of 1: {PLAN_RUNNING}")
}

/// Note NF4 (round 5, the reverse; final review 1): leaf (the other type) owns Channel weighted, and stone's change to
/// that type is still planning when leaf's type and weighting are copied onto it. Stone's document already has the
/// type, but its landed plan is a type behind, so the weighting is skipped with the running plan's reason; once the
/// plans land stone has the type and no pick, and a second Copy writes the weighting.
#[test]
fn a_copy_of_a_pending_type_edit_skips_the_weighting_until_it_lands() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, other) = copy_type_fixture_with_stone(d.path());
    m.set_field(LEAF, BC1_WEIGHTING_FIELD, json!("channel"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.hold_plan_results = true;
    m.set_field(STONE, "subtype", json!(other));
    let (partials, full) = collect(&mut m, 1, 1);
    assert_eq!(
        job_of(&m, STONE).profile.subtype,
        Subtype::Rmaos,
        "premise: stale"
    );
    let copy = |m: &mut AppModel| {
        m.apply_copy_settings(
            LEAF,
            &[STONE.to_string()],
            &["subtype".to_string(), BC1_WEIGHTING_FIELD.to_string()],
        )
    };
    copy(&mut m);
    assert_eq!(weighting_line(&m), plan_running_line(), "at the click");
    finish(&mut m, partials.into_iter().chain(full).collect());
    assert_eq!(job_of(&m, STONE).profile.subtype, other);
    assert_eq!(own_of(&m, STONE, BC1_WEIGHTING_FIELD), None, "no pick");
    copy(&mut m);
    assert_eq!(
        weighting_line(&m),
        "BC1/BC3 weighting: written to 1 of 1",
        "once the plans landed"
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(encodes_channel(&m, STONE));
}

/// Note NF4 (final review 1, the reviewer's case): leaf's change to diffuse, whose preset turns on 1-bit alpha, is
/// still planning when rock01's diffuse and Channel weighted are copied onto it. The type is no change for leaf's
/// document, so only the plan's state decides: with both results out, or with the fast re-plan asking for a full plan
/// (Community Shaders, a fuzz map in leaf's set), leaf's landed plan is the old type's, and the weighting is skipped
/// with the running plan's reason; once the partial has landed, leaf's plan is current and the 1-bit lock skips it.
/// Every way, the settled plan shows leaf a 1-bit diffuse with no own pick and no ignored-setting Note.
#[test]
fn a_copy_onto_a_pending_type_edit_decides_from_a_current_plan_only() {
    use engine::config::{Format, Target};
    // A type change to `_rmaos` does not take the fast re-plan, so the old "partial landed" window (a current fast plan
    // judging the 1-bit lock) cannot happen here; `copying_only_the_weighting_onto_one_bit_alpha_keeps_the_lock`
    // covers that lock.
    for window in ["both out", "full plan only"] {
        let d = tempfile::tempdir().unwrap();
        let fuzz = |root: &Path| {
            image::GrayImage::from_fn(64, 64, |x, _| image::Luma([x as u8]))
                .save(root.join("landscape/leaf_fuzz.png"))
                .unwrap();
        };
        let (mut m, other) = copy_type_fixture(d.path(), Target::Cs, "bc1_alpha = true", fuzz);
        m.set_field(LEAF, "subtype", json!(Subtype::Rmaos));
        let (partials, full) = collect(&mut m, 1, 1);
        let rest = match window {
            "both out" => partials.into_iter().chain(full).collect(),
            _ => {
                assert!(
                    matches!(&partials[0], WorkerMsg::Partial { result: Err(e), .. } if e.contains("full")),
                    "premise: {window}: the fast path asks for a full plan"
                );
                deliver(&mut m, partials);
                full
            }
        };
        assert_eq!(job_of(&m, LEAF).profile.subtype, other, "premise: {window}");
        copy_type_and_channel(&mut m);
        assert_eq!(
            weighting_line(&m),
            plan_running_line(),
            "at the click: {window}"
        );
        finish(&mut m, rest);
        let leaf = job_of(&m, LEAF);
        assert_eq!(leaf.profile.subtype, Subtype::Rmaos, "{window}");
        assert!(leaf.profile.bc1_one_bit_alpha(), "{window}: 1-bit");
        assert_eq!(
            bc1_state(&m, LEAF),
            (Format::Bc1, None, false),
            "{window}: the settled plan"
        );
    }
}

/// Note NF4 (final review 1, the source): leaf's Channel weighted pick is still planning when its weighting is copied
/// onto stone. With both results out leaf's landed plan still reads Linear, so the copy is skipped with the running
/// plan's reason (stone's own plan is current); once the partial has landed the copy writes Channel weighted. Either
/// way stone ends up encoding Channel weighted, the skipped one after a second Copy.
#[test]
fn a_copy_from_a_pending_weighting_pick_waits_for_its_plan() {
    for partial_first in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, _) = copy_type_fixture_with_stone(d.path());
        m.hold_plan_results = true;
        m.set_field(LEAF, BC1_WEIGHTING_FIELD, json!("channel"));
        let (partials, full) = collect(&mut m, 1, 1);
        let copy = |m: &mut AppModel| {
            m.apply_copy_settings(
                LEAF,
                &[STONE.to_string()],
                &[BC1_WEIGHTING_FIELD.to_string()],
            )
        };
        if partial_first {
            deliver(&mut m, partials);
            copy(&mut m);
            assert_eq!(
                weighting_line(&m),
                "BC1/BC3 weighting: written to 1 of 1",
                "after the partial"
            );
            finish(&mut m, full);
        } else {
            copy(&mut m);
            assert_eq!(weighting_line(&m), plan_running_line(), "both out");
            assert_eq!(own_of(&m, STONE, BC1_WEIGHTING_FIELD), None, "no write");
            finish(&mut m, partials.into_iter().chain(full).collect());
            copy(&mut m);
            assert!(m.wait_idle(Duration::from_secs(60)));
        }
        assert!(encodes_channel(&m, STONE), "partial first: {partial_first}");
    }
}

/// `copy_type_fixture` (rock01 a BC3 diffuse owning Channel weighted) plus stone and wall, opaque BC1 diffuses; stone
/// owns Channel weighted too, wall has no pick. Plans run through, then results are held.
fn channel_trio(dir: &Path) -> AppModel {
    use engine::config::{ColorTag, Format, Target};
    let (mut m, _) = copy_type_fixture(dir, Target::Cs, "", |root| {
        for k in [STONE, WALL] {
            image::RgbImage::from_fn(64, 64, |x, y| {
                image::Rgb([(x * 4) as u8, 60, (y * 4) as u8])
            })
            .save(root.join(k))
            .unwrap();
        }
    });
    for k in [STONE, WALL] {
        decided(&mut m, k, Subtype::Rmaos);
        m.hold_plan_results = false;
        m.set_format(k, Format::Bc1, ColorTag::Unorm);
        assert!(m.wait_idle(Duration::from_secs(60)));
    }
    m.set_field(STONE, BC1_WEIGHTING_FIELD, json!("channel"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.hold_plan_results = true;
    let wall = job_of(&m, WALL).profile;
    assert!(
        encodes_channel(&m, ROCK) && encodes_channel(&m, STONE),
        "premise: rock01 and stone"
    );
    assert_eq!(
        (
            wall.format,
            wall.bc1_one_bit_alpha(),
            own_of(&m, WALL, BC1_WEIGHTING_FIELD)
        ),
        (Format::Bc1, false, None),
        "premise: wall"
    );
    m
}

/// Note PB6: rock01's Channel weighted copied onto stone, which owns Channel weighted already, changes nothing: no step,
/// no plan. A Copy from stone to wall then writes Channel weighted at once, and wall encodes it whether the fast re-plan
/// lands first or the full plan alone (the partial behind it dropped).
#[test]
fn an_equal_channel_copy_is_no_edit() {
    for window in ["fast re-plan", "full plan"] {
        let d = tempfile::tempdir().unwrap();
        let mut m = channel_trio(d.path());
        let copy = |m: &mut AppModel, from: &str, to: &str| {
            m.apply_copy_settings(from, &[to.to_string()], &[BC1_WEIGHTING_FIELD.to_string()])
        };
        let steps = (m.history.undo.len(), m.history.pushes, m.edit_seq);
        copy(&mut m, ROCK, STONE);
        assert_eq!(
            (m.history.undo.len(), m.history.pushes, m.edit_seq),
            steps,
            "premise: {window}: the equal copy records no step and asks for no plan"
        );
        copy(&mut m, STONE, WALL);
        assert_eq!(
            weighting_line(&m),
            "BC1/BC3 weighting: written to 1 of 1",
            "{window}: the next Copy"
        );
        let (partials, full) = collect(&mut m, 1, 1);
        if window == "fast re-plan" {
            deliver(&mut m, partials);
            assert!(encodes_channel(&m, WALL), "{window}: wall on the partial");
            finish(&mut m, full);
        } else {
            // The full plan always wins: the partial after it is dropped.
            finish(&mut m, full.into_iter().chain(partials).collect());
        }
        assert!(encodes_channel(&m, WALL), "{window}: wall");
    }
}

/// Whether `k` encodes Channel weighted from its own pick.
fn encodes_channel(m: &AppModel, k: &str) -> bool {
    let p = job_of(m, k).profile;
    own_of(m, k, BC1_WEIGHTING_FIELD) == Some(json!("channel"))
        && p.encoder.bc1_weights == Some(engine::config::Bc1Weights::Channel)
        && !p.encoder.perceptual
}

/// Note NF4 (follow-up): one Copy of Texture type and Channel weighted onto leaf (another type) and stone (already a
/// diffuse): only leaf's type changes, so only leaf skips the weighting; stone's is written as without a type.
#[test]
fn a_copy_skips_the_weighting_only_where_the_type_changes() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = copy_type_fixture_with_stone(d.path());
    m.apply_copy_settings(
        ROCK,
        &[LEAF.to_string(), STONE.to_string()],
        &["subtype".to_string(), BC1_WEIGHTING_FIELD.to_string()],
    );
    assert_eq!(
        weighting_line(&m),
        format!("BC1/BC3 weighting: written to 1 of 2; locked on 1 of 2: {TYPE_COPIED}"),
        "at the click"
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert_eq!(job_of(&m, LEAF).profile.subtype, Subtype::Rmaos);
    assert_eq!(own_of(&m, LEAF, BC1_WEIGHTING_FIELD), None, "leaf skipped");
    assert!(encodes_channel(&m, STONE), "stone written");
}

/// Note NF4 (follow-up): Copy of Texture type and Channel weighted onto stone, which already has the source's type:
/// the type changes no inheritance, so the weighting is written.
#[test]
fn a_copied_type_the_destination_already_has_writes_the_weighting() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = copy_type_fixture_with_stone(d.path());
    m.apply_copy_settings(
        ROCK,
        &[STONE.to_string()],
        &["subtype".to_string(), BC1_WEIGHTING_FIELD.to_string()],
    );
    assert_eq!(
        weighting_line(&m),
        "BC1/BC3 weighting: written to 1 of 1",
        "at the click"
    );
    assert!(m.wait_idle(Duration::from_secs(60)));
    assert!(encodes_channel(&m, STONE));
}

/// Note NF4 (fix round 4, a control for the skip): Copy of Channel weighted alone onto leaf (its own BC1, no 1-bit
/// alpha) still writes it at the click; the partial and the full plan both encode leaf Channel weighted.
#[test]
fn copying_only_the_weighting_still_writes_it() {
    use engine::config::{Bc1Weights, Format, Target};
    use sdc_gui::model::fields::BC1_WEIGHTING;
    let d = tempfile::tempdir().unwrap();
    let (mut m, other) = copy_type_fixture(d.path(), Target::Cs, "", |_| {});
    m.apply_copy_settings(ROCK, &[LEAF.to_string()], &[BC1_WEIGHTING.to_string()]);
    assert_eq!(
        weighting_line(&m),
        "BC1/BC3 weighting: written to 1 of 1",
        "at the click"
    );
    let state = |m: &AppModel| {
        let p = job_of(m, LEAF).profile;
        (p.subtype, p.encoder.bc1_weights, bc1_state(m, LEAF))
    };
    let want = (
        other,
        Some(Bc1Weights::Channel),
        (Format::Bc1, Some(json!("channel")), false),
    );
    let (partials, full) = collect(&mut m, 1, 1);
    deliver(&mut m, partials);
    assert_eq!(state(&m), want, "the partial");
    finish(&mut m, full);
    assert_eq!(state(&m), want, "the full plan");
}

/// Note NF4 (fix round 4, a control for the skip): Copy of Channel weighted alone onto leaf with its own 1-bit alpha
/// keeps the lock's reason, not the copied type's, in the report at the click, and writes no pick (the all-skipped
/// Copy makes no edit, so no plan follows).
#[test]
fn copying_only_the_weighting_onto_one_bit_alpha_keeps_the_lock() {
    use engine::config::{Format, Target};
    use sdc_gui::model::fields::BC1_WEIGHTING;
    let d = tempfile::tempdir().unwrap();
    let (mut m, _) = copy_type_fixture(d.path(), Target::Cs, "", |_| {});
    m.hold_plan_results = false;
    m.set_field(LEAF, "encoder.bc1_alpha", json!(true));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.hold_plan_results = true;
    assert!(job_of(&m, LEAF).profile.bc1_one_bit_alpha(), "premise");
    m.apply_copy_settings(ROCK, &[LEAF.to_string()], &[BC1_WEIGHTING.to_string()]);
    assert_eq!(
        weighting_line(&m),
        format!("BC1/BC3 weighting: written to 0 of 1; locked on 1 of 1: {ONE_BIT}"),
        "at the click"
    );
    assert_eq!(bc1_state(&m, LEAF), (Format::Bc1, None, false), "no pick");
}

/// Note NF4 (review A2, CODING_STANDARDS B3b): Copy settings of Format (BC1) and Channel weighted onto a BC3 with its
/// own 1-bit alpha skips the weighting, so the fast re-plan and the full plan both show BC1 with its own Linear and no
/// ignored-setting Note.
#[test]
fn a_copy_onto_one_bit_alpha_leaves_no_ignored_channel_pick() {
    use engine::config::{ColorTag, Format};
    use sdc_gui::model::fields::BC1_WEIGHTING;
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |_| {});
    two_channel_picks(&mut m);
    m.hold_plan_results = false;
    m.set_field(LEAF, BC1_WEIGHTING, json!("linear"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.set_field(LEAF, "encoder.bc1_alpha", json!(true));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.set_field(LEAF, "alpha.policy", json!("data"));
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.set_format(LEAF, Format::Bc3, ColorTag::Unorm);
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.hold_plan_results = true;
    assert_eq!(bc1_state(&m, LEAF).0, Format::Bc3, "premise");
    m.apply_copy_settings(
        ROCK,
        &[LEAF.to_string()],
        &["format".to_string(), BC1_WEIGHTING.to_string()],
    );
    let (partials, full) = collect(&mut m, 1, 1);
    assert!(
        matches!(partials[0], WorkerMsg::Partial { result: Ok(_), .. }),
        "the fast path ran"
    );
    deliver(&mut m, partials);
    // Leaf's own Linear, picked over its Channel weighted above, stays.
    let kept = (Format::Bc1, Some(json!("linear")), false);
    assert_eq!(bc1_state(&m, LEAF), kept, "the partial: no copied pick");
    finish(&mut m, full);
    assert_eq!(bc1_state(&m, LEAF), kept, "the full plan");
}

/// The bulk BC7 weighting row's reach of (Linear, Perceptual) over the diffuse and the normal, checked against what
/// the planner's write reaches.
fn weighting_reach(m: &AppModel) -> (usize, usize) {
    use sdc_gui::model::bulk::{bulk_fields, plan_bulk_edit, BulkOp, Change};
    use sdc_gui::model::fields::WEIGHTING;
    const NORMAL: &str = "landscape/rock01_normal.png";
    let keys = vec![ROCK.to_string(), NORMAL.to_string()];
    let row = bulk_fields(m, &keys)
        .into_iter()
        .find(|r| r.field == WEIGHTING)
        .unwrap();
    for (label, v, k) in &row.option_reach {
        let writes = plan_bulk_edit(m, &keys, WEIGHTING, &BulkOp::Set(v.clone()))
            .iter()
            .filter(|(_, c)| *c == Change::Write)
            .count();
        assert_eq!(*k, writes, "{label}");
    }
    let of = |name: &str| row.option_reach.iter().find(|o| o.0 == name).unwrap().2;
    (of("Linear"), of("Perceptual"))
}

/// E14 and the fast re-plan's rule (CODING_STANDARDS B3b): the bulk rows' per-option reach is right after a partial
/// plan on its own and after the full plan on its own. Data alpha on the diffuse bars Perceptual there (colour maps
/// without data alpha only), so Perceptual reaches no texture and Linear still reaches both.
#[test]
fn the_bulk_reach_follows_the_partial_plan_and_the_full_plan_each_alone() {
    for partial_first in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = opened(d.path());
        decide_all(&mut m);
        assert_eq!(weighting_reach(&m), (2, 1));
        m.hold_plan_results = true;
        m.edit_docs("Data alpha", None, true, |p, _| {
            p.set_file_value(ROCK, "alpha.policy", &json!("data"));
        });
        let (partials, full) = collect(&mut m, 1, 1);
        if partial_first {
            deliver(&mut m, partials);
            assert_eq!(weighting_reach(&m), (2, 0), "after the partial plan alone");
            finish(&mut m, full);
        } else {
            // The full plan lands without the partial applied; the stale partial arrives behind it.
            deliver(&mut m, full);
            // Under load the edit can start a second full plan (the first lands stale): deliver full plans until one
            // lands, never a partial.
            let end = Instant::now() + Duration::from_secs(60);
            while weighting_reach(&m) != (2, 0) {
                assert!(Instant::now() < end, "no full plan landed the edit");
                m.poll();
                let more: Vec<_> = m
                    .take_held()
                    .into_iter()
                    .filter(|x| !is_partial(x))
                    .collect();
                deliver(&mut m, more);
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(weighting_reach(&m), (2, 0), "after the full plan alone");
            finish(&mut m, partials);
        }
        assert_eq!(weighting_reach(&m), (2, 0), "settled");
    }
}

/// Note PC4, PC6 and the fast re-plan's rule (CODING_STANDARDS B3b): turning the data in a Max `rmaos`'s alpha into a
/// cutout takes the signed route off it, and removing the alpha of a cutout, or turning it into data, gives it the route
/// (the opaque claim, the data fact), and the open preview's encode goes stale either way, after the partial plan on its own and after the full plan on its
/// own. Catches a plan that keeps the facts of the plan before, or leaves the open preview as it was.
#[test]
fn the_signed_route_follows_the_partial_plan_and_the_full_plan_each_alone() {
    use engine::encode::{route, Bc7Route};
    use sdc_gui::model::preview::EncodedState;
    const MAP: &str = "landscape/map.png";
    let seen = |m: &AppModel| {
        let job = m.item(MAP).unwrap().job.as_ref().unwrap();
        (
            route(job),
            matches!(m.preview.encoded, EncodedState::Stale(_)),
        )
    };
    let flows = [
        (("data", Bc7Route::PdmSigned), ("cutout", Bc7Route::Pdm)),
        (("cutout", Bc7Route::Pdm), ("remove", Bc7Route::PdmSigned)),
        (("cutout", Bc7Route::Pdm), ("data", Bc7Route::PdmSigned)),
    ];
    for (partial_first, (before, after)) in [true, false]
        .into_iter()
        .flat_map(|p| flows.map(|f| (p, f)))
    {
        let d = tempfile::tempdir().unwrap();
        let root = mod_folder(d.path());
        image::RgbaImage::from_fn(64, 64, |x, y| {
            image::Rgba([(x * 4) as u8, (y * 4) as u8, 90, (40 + 2 * x) as u8])
        })
        .save(root.join(MAP))
        .unwrap();
        let mut m = fresh(d.path(), root);
        m.edit_docs("A Max data map", None, true, |p, _| {
            p.set_file_value(MAP, "subtype", &json!("rmaos"));
            p.set_file_value(MAP, "encoder.effort", &json!("max"));
            p.set_file_value(MAP, "alpha.policy", &json!(before.0));
        });
        assert!(m.wait_idle(Duration::from_secs(60)));
        m.expand(MAP);
        m.encode_now();
        assert!(m.wait_idle(Duration::from_secs(60)));
        assert!(matches!(m.preview.encoded, EncodedState::Done(_)));
        assert_eq!(seen(&m), (before.1, false), "premise");
        m.hold_plan_results = true;
        m.edit_docs("Change the alpha policy", None, true, |p, _| {
            p.set_file_value(MAP, "alpha.policy", &json!(after.0));
        });
        let (partials, full) = collect(&mut m, 1, 1);
        let want = (after.1, true);
        if partial_first {
            deliver(&mut m, partials);
            assert_eq!(seen(&m), want, "after the partial plan alone");
            finish(&mut m, full);
        } else {
            deliver(&mut m, full);
            // Under load the first full plan can land stale, as above: deliver full plans until one lands.
            let end = Instant::now() + Duration::from_secs(60);
            while seen(&m).0 != want.0 {
                assert!(Instant::now() < end, "no full plan landed the edit");
                m.poll();
                let more = m.take_held().into_iter().filter(|x| !is_partial(x));
                let more: Vec<_> = more.collect();
                deliver(&mut m, more);
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(seen(&m), want, "after the full plan alone");
            finish(&mut m, partials);
        }
        assert_eq!(seen(&m), want, "settled");
    }
}

#[test]
fn either_plan_keeps_marked_storage_and_the_authored_landscape_pin() {
    use super::bc3_as_bc1::{opened as open_landscape, ROCK as LANDSCAPE};
    use engine::config::{ColorTag, Format};
    use sdc_gui::model::fields::{encoding_options, hidden_reason};
    use sdc_gui::model::inspector::inspector_rows;

    for partial_first in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, _) = open_landscape(d.path(), "bc3", "blend");
        m.set_field(LANDSCAPE, "encoder.bc1_alpha", json!(true));
        assert!(m.wait_idle(Duration::from_secs(60)));
        m.hold_plan_results = true;
        m.set_field(LANDSCAPE, "alpha.policy", json!("remove"));
        let (partials, full) = collect(&mut m, 1, 1);
        let (first, held) = if partial_first {
            (partials, full)
        } else {
            (full, partials)
        };
        deliver(&mut m, first);
        if partial_first {
            assert!(
                !m.partial_pending,
                "the partial landed with the full plan held"
            );
        }
        let assert_marked = |m: &AppModel| {
            let j = m.item(LANDSCAPE).unwrap().job.as_ref().unwrap();
            assert!(j.profile.stores_bc3_colour_as_bc1());
            assert_eq!(j.profile.format, Format::Bc1);
            assert!(!j.profile.encoder.bc1_alpha);
            assert_eq!(j.bc1_alpha_before_storage, Some(true));
            let rows = inspector_rows(j, m.session.as_ref().unwrap().engine().registry());
            let requested = rows.iter().find(|r| r.field == "format_requested").unwrap();
            assert_eq!(requested.value, json!("bc3"));
            assert_eq!(requested.provenance, "project_file");
            assert_eq!(
                hidden_reason(&j.profile, "encoder.bc1_alpha"),
                Some("alpha is removed from the BC3 request")
            );
            let options = encoding_options(m.target, &j.profile);
            assert!(options
                .iter()
                .any(|(e, _)| *e == (Format::Bc3, ColorTag::Unorm)));
            // Alpha is removed here, so a direct BC1 is offered too (Note NR5).
            assert!(options.iter().any(|(e, _)| e.0 == Format::Bc1));
            assert_eq!(
                m.project.as_ref().unwrap().file_value(LANDSCAPE, "format"),
                Some(json!("bc3"))
            );
            assert!(m.encoding_note.is_none());
        };
        assert_marked(&m);
        finish(&mut m, held);
        assert_marked(&m);
    }
}

/// Note NP3: a TruePBR `_n` a Default set (one that reads Z directly, Note IR) borrows hides BC5 in its own pickers
/// after a `[files]` edit, whichever plan lands first. `mips.kaiser_width` neither hides BC5 nor retypes the normal; its
/// new value shows the job is the edited one (`mips.anti_ringing` cannot: Note NQ9 resets it on every job).
#[test]
fn either_plan_keeps_a_lent_normal_out_of_bc5() {
    use super::pbr_bc5_pickers::{lend_to, model, N};
    use engine::config::Format;
    use engine::shader::Shader;
    use sdc_gui::model::fields::{hides_format, retypes_for_two_channels};

    // Note NZ1: a lent plain `normal` carries `read_by_non_pbr` through either plan too.
    for (partial_first, plain) in [(true, false), (false, false), (true, true), (false, true)] {
        let d = tempfile::tempdir().unwrap();
        let mut m = model(d.path(), None, false);
        if plain {
            m.decide(N, Answer::Subtype(engine::config::Subtype::Normal));
            assert!(m.wait_idle(std::time::Duration::from_secs(120)));
            let j = m.item(N).unwrap().job.as_ref().unwrap();
            assert!(
                retypes_for_two_channels(j, Some(engine::presets::AlphaContent::None)),
                "offered until it is lent"
            );
        }
        lend_to(&mut m, Shader::Default, true);
        let job = |m: &AppModel| m.item(N).unwrap().job.clone().unwrap();
        assert_eq!(job(&m).profile.mips.kaiser_width, 3, "the starting value");
        m.hold_plan_results = true;
        m.set_field(N, "mips.kaiser_width", json!(6));
        let (partials, full) = collect(&mut m, 1, 1);
        let (first, held) = if partial_first {
            (partials, full)
        } else {
            (full, partials)
        };
        deliver(&mut m, first);
        if partial_first {
            assert!(
                !m.partial_pending,
                "the partial landed with the full plan held"
            );
        }
        let hidden = |m: &AppModel, when: &str| {
            let j = job(m);
            assert_eq!(
                j.profile.mips.kaiser_width, 6,
                "{when}, partial first {partial_first}"
            );
            let hidden = if plain {
                !retypes_for_two_channels(&j, Some(engine::presets::AlphaContent::None))
            } else {
                hides_format(&j, Format::Bc5)
            };
            assert!(
                hidden,
                "{when}, partial first {partial_first}, plain {plain}"
            );
        };
        hidden(&m, "first delivery");
        finish(&mut m, held);
        hidden(&m, "settled");
    }
}

fn copy_checklist_after_landing(format: engine::config::Format, partial_first: bool) {
    use super::bc6h_colour_gui::{harness, project_in};
    use eframe::egui::accesskit::{Role, Toggled};
    use egui_kittest::kittest::{NodeT, Queryable};
    use engine::config::{ColorTag, Format};
    use sdc_gui::model::Dialog;

    const SOURCE: &str = "a/source.png";
    const DEST: &str = "a/dest.png";
    let (pin, row) = match format {
        Format::Bc3 => ("encoder.bc1_alpha = true", "1-bit alpha: true"),
        Format::Bc7 => ("encoder.perceptual = true", "BC1/BC3 weighting: perceptual"),
        _ => unreachable!(),
    };
    let d = tempfile::tempdir().unwrap();
    let config = format!(
        r#"
preset = "before-copy"
[files."{SOURCE}"]
subtype = "diffuse"
{pin}
[files."{DEST}"]
subtype = "diffuse"
"#,
    );
    let preset = |id, format| {
        format!(
            r#"
schema_version = 1
id = "{id}"
version = "1.0.0"
base = "cs-quality"
[subtypes.diffuse]
format = "{format}"
color.tag = "unorm"
alpha.policy = "remove"
"#,
        )
    };
    let after = if format == Format::Bc3 { "bc3" } else { "bc7" };
    let mut m = project_in(
        d.path(),
        Some(&config),
        &[
            ("before-copy", &preset("before-copy", "bc1")),
            ("after-copy", &preset("after-copy", after)),
        ],
        |root| {
            colour(&root.join("source.png"), 91);
            colour(&root.join("dest.png"), 91);
        },
        session(),
    );
    let profile = |m: &AppModel| {
        m.item(SOURCE)
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .profile
            .clone()
    };
    assert_eq!(profile(&m).format, Format::Bc1);
    assert!(!profile(&m).stores_bc3_colour_as_bc1());
    m.click_item(DEST, false, false);
    m.click_item(SOURCE, true, false);
    m.hold_plan_results = true;
    if partial_first {
        m.set_format(SOURCE, format, ColorTag::Unorm);
    } else {
        m.set_preset(Some("after-copy".into()));
    }
    m.open_copy_settings();
    let mut h = harness(m);
    h.get_by_role_and_label(Role::Button, "Check none").click();
    h.run();
    h.get_by_role_and_label(Role::CheckBox, row).click();
    h.run();
    assert_eq!(
        h.get_by_role_and_label(Role::CheckBox, row)
            .accesskit_node()
            .toggled(),
        Some(Toggled::True),
    );
    assert!(!h
        .get_by_role_and_label(Role::Button, "Apply")
        .accesskit_node()
        .is_disabled());

    let (partials, full) = collect(h.state_mut(), usize::from(partial_first), 1);
    let (first, held) = if partial_first {
        (partials, full)
    } else {
        (full, partials)
    };
    deliver(h.state_mut(), first);
    if partial_first {
        assert!(!h.state().partial_pending);
    }
    let landed = profile(h.state());
    if format == Format::Bc3 {
        assert!(landed.stores_bc3_colour_as_bc1());
    } else {
        assert_eq!(landed.format, Format::Bc7);
    }
    h.run();
    assert!(matches!(
        h.state().dialog,
        Some(Dialog::CopySettings { .. })
    ));
    let row_name = row.split_once(':').unwrap().0;
    let row_prefix = format!("{row_name}:");
    let offers_write = h.query_all_by_role(Role::CheckBox).any(|n| {
        let node = n.accesskit_node();
        !node.is_disabled()
            && node
                .label()
                .is_some_and(|label| label.starts_with(&row_prefix))
    });
    let can_apply = !h
        .get_by_role_and_label(Role::Button, "Apply")
        .accesskit_node()
        .is_disabled();
    assert_eq!(
        (offers_write, can_apply),
        (false, false),
        "{row_name} checklist availability and Apply enabled state"
    );

    h.get_by_role_and_label(Role::CheckBox, "Texture type: diffuse")
        .click();
    h.run();
    assert!(!h
        .get_by_role_and_label(Role::Button, "Apply")
        .accesskit_node()
        .is_disabled());
    finish(h.state_mut(), held);
}

#[test]
fn the_copy_checklist_drops_one_bit_alpha_after_the_full_plan() {
    copy_checklist_after_landing(engine::config::Format::Bc3, false);
}

#[test]
fn the_copy_checklist_drops_one_bit_alpha_after_the_fast_replan() {
    copy_checklist_after_landing(engine::config::Format::Bc3, true);
}

#[test]
fn the_copy_checklist_drops_bc1_weighting_after_the_full_plan() {
    copy_checklist_after_landing(engine::config::Format::Bc7, false);
}

#[test]
fn the_copy_checklist_drops_bc1_weighting_after_the_fast_replan() {
    copy_checklist_after_landing(engine::config::Format::Bc7, true);
}

/// Note N2, HH1 (G-H17): a set's add, remove and share lines resolve to the first item of the plan that their key names
/// (an extensionless key, another case, a stem), a share of one of the set's own members is left out, an absent file is
/// missing, and a partial that splices the set says the same as a fresh build and as the full plan after it.
#[test]
fn set_lines_after_a_partial_equal_a_fresh_build_and_the_full_plan() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), wall);
    m.hold_plan_results = false;
    m.edit_docs("lines", None, true, |_, s| {
        // A share of another set's file (another case, no extension), of one of its own members, and an absent one.
        s.add_share("landscape/leaf", "LANDSCAPE/WALL_N");
        s.add_share("landscape/leaf", LEAF);
        s.add_member("landscape/leaf", "absent/Nope.png");
        s.add_remove_line("landscape/leaf", "absent/gone");
    });
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.hold_plan_results = true;
    let lines = |m: &AppModel| {
        let v = view_of(m, "landscape/leaf");
        (v.shared_helpers.clone(), v.missing.clone())
    };
    let (shared, missing) = lines(&m);
    assert_eq!(
        shared,
        [WALL_N.to_string()],
        "the member share is left out: {shared:?}"
    );
    assert!(
        missing
            .iter()
            .any(|x| format!("{x:?}").contains("absent/Nope.png"))
            && missing
                .iter()
                .any(|x| format!("{x:?}").contains("absent/gone")),
        "{missing:?}"
    );
    m.decide(LEAF, Answer::Subtype(Subtype::Normal));
    let (partials, full) = collect(&mut m, 1, 1);
    deliver(&mut m, partials);
    let spliced = lines(&m);
    let spliced_views = views(&m);
    m.invalidate_views();
    assert_eq!(
        *spliced_views,
        *views(&m),
        "the partial equals a fresh build"
    );
    assert_eq!(spliced, lines(&m));
    finish(&mut m, full);
    assert_eq!(spliced, lines(&m), "the full plan after it says the same");
}

/// Note PP and the fast re-plan's rule (CODING_STANDARDS B3b): a hair flow is no source of a packed output, though its
/// fill list names one, after the partial plan on its own and after the full plan on its own. (A `helper.role` edit has no
/// partial plan, so the role is there from the start.)
#[test]
fn a_hair_flow_is_no_packed_source_after_either_plan_alone() {
    const AO: &str = "landscape/rock01_ao.png";
    let listed = |m: &AppModel| -> Vec<String> {
        sdc_gui::model::pack_fills::channel_helpers(m, "landscape/rock01_rmaos")
            .into_iter()
            .map(|(_, name, _)| name)
            .collect()
    };
    for partial_first in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = open(d.path(), |root| {
            let toml = format!("[files.\"{AO}\"]\nhelper.role = \"hairflow\"\n");
            std::fs::write(root.join("sdc.toml"), toml).unwrap();
        });
        assert_eq!(listed(&m), ["rock01_roughness.png"], "as opened");
        m.set_field(AO, "helper.fills", json!(["rmaos.b"]));
        let (partials, full) = collect(&mut m, 1, 1);
        let (first, rest) = if partial_first {
            (partials, full)
        } else {
            (full, partials)
        };
        deliver(&mut m, first);
        let h = m.item(AO).unwrap().helper.as_ref().unwrap();
        assert!(h.fills_hand_set, "landed, partial first: {partial_first}");
        assert!(h.fills.is_empty(), "{:?}", h.fills);
        assert_eq!(listed(&m), ["rock01_roughness.png"], "{partial_first}");
        finish(&mut m, rest);
        assert_eq!(listed(&m), ["rock01_roughness.png"], "settled");
    }
}

/// Note PP: the item of a normal with a flow packed into it keeps the analysis of the normal's own file, which its checks
/// read, after the partial plan on its own and after the full plan on its own.
#[test]
fn a_packed_hair_normal_keeps_its_source_analysis_after_either_plan_alone() {
    const NORMAL: &str = "hair/x_n.png";
    // Blue is 1.0 in the normal and 0.0 (flow X) in the packed image.
    let source_blue = |m: &AppModel| {
        let i = m.item(NORMAL).unwrap();
        assert!(i.job.as_ref().unwrap().fill.is_some(), "packed");
        assert!(i.analysis.as_ref().unwrap().channels[2].mean < 0.1);
        i.source_normal.as_ref().expect("its own").channels[2].mean
    };
    for partial_first in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mut m = open(d.path(), |root| {
            std::fs::create_dir_all(root.join("hair")).unwrap();
            for (name, px) in [
                ("x.png", [90u8, 60, 30]),
                ("x_n.png", [128, 128, 255]),
                ("x_flow.png", [0, 128, 0]),
            ] {
                image::ImageBuffer::from_pixel(64, 64, image::Rgb(px))
                    .save(root.join("hair").join(name))
                    .unwrap();
            }
            let toml = "[files.\"hair/x_flow.png\"]\nhelper.role = \"hairflow\"\n";
            std::fs::write(root.join("sdc.toml"), toml).unwrap();
        });
        assert!(source_blue(&m) > 0.9, "as opened");
        m.set_field(NORMAL, "channels.flip_green", json!(true));
        let (partials, full) = collect(&mut m, 1, 1);
        let (first, rest) = if partial_first {
            (partials, full)
        } else {
            (full, partials)
        };
        deliver(&mut m, first);
        let job = m.item(NORMAL).unwrap().job.as_ref().unwrap();
        assert!(job.profile.channels.flip_green, "landed, {partial_first}");
        assert!(source_blue(&m) > 0.9, "partial first: {partial_first}");
        finish(&mut m, rest);
        assert!(source_blue(&m) > 0.9, "settled");
    }
}

/// Note RJ4: a partial plan of a set with an unreadable normal doesn't bring its missing-map row back, and nor does the
/// full plan. Catches a filter that only one of the two plan paths applies.
#[test]
fn an_unreadable_map_is_not_missing_after_a_partial_either() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), |root| {
        wall(root);
        std::fs::write(root.join(WALL_N), b"not a png").unwrap();
    });
    let missing = |m: &AppModel| {
        problems(m)
            .iter()
            .filter(|p| matches!(&p.at, At::Set { id, .. } if id == "landscape/wall"))
            .filter(|p| p.text.contains(" needs "))
            .count()
    };
    assert_eq!(missing(&m), 0, "the first full plan");
    cutout(&mut m, WALL);
    let (partials, full) = collect(&mut m, 1, 1);
    deliver(&mut m, partials);
    assert_eq!(
        policy(&m, WALL),
        Some(AlphaPolicy::Cutout),
        "the partial landed"
    );
    assert_eq!(missing(&m), 0, "after the partial");
    finish(&mut m, full);
    assert_eq!(missing(&m), 0, "after the full plan");
}

#[test]
fn a_share_follows_the_document_while_the_lenders_rename_waits() {
    let d = tempfile::tempdir().unwrap();
    let mut m = open(d.path(), wall);
    m.hold_plan_results = false;
    m.edit_docs("borrow", None, true, |_, s| {
        s.set_borrow("landscape/leaf", 2, Some("landscape/wall"));
    });
    assert!(m.wait_idle(Duration::from_secs(60)));
    m.hold_plan_results = true;
    let new = "landscape/wall2";
    m.rename_set("landscape/wall", new).unwrap();
    assert!(m.full_plan_pending());
    let entries = m.sets_doc.as_ref().unwrap().entries();
    let leaf = entries.iter().find(|e| e.id == "landscape/leaf").unwrap();
    assert_eq!(leaf.borrow[&2], new);
    let check = |m: &AppModel| {
        assert_eq!(
            view_of(m, "landscape/leaf").slots[&SlotKind::Normal],
            SlotFill::Borrowed {
                from: new.into(),
                item: WALL_N.into()
            }
        );
    };
    check(&m);
    m.hold_plan_results = false;
    assert!(m.wait_idle(Duration::from_secs(60)));
    check(&m);
}
