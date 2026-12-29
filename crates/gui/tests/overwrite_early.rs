//! Note RD: the files an export finds that Tessalith did not write are listed, and can be chosen for Overwrite, while
//! it still runs. The chosen overwrite starts by itself once the export has ended, or is dropped with a line in
//! Messages; it never becomes an ordinary export.
use crate::not_written::{
    checkbox, drawer, export_and_wait, finished_toasts, is_dds, key_of, listed, nif_row, output,
    overwrite_button, previewed_written, read, row_boxes, sidecar_row, tick_all, FOREIGN,
};
use crate::support::{
    add_ready_set, colour, export_through, idle_long, pbr_clean_exported, ready_project,
};
use eframe::egui;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use egui_kittest::Harness;
use engine::api::{BatchSummary, CancelToken};
use engine::events::{EngineEvent, EventKind, SkipKind, EVENT_SCHEMA};
use engine::publish::{sha256_hex, NotWritten, NotWrittenReason};
use sdc_gui::model::bottom::{not_written_list_walks, not_written_rows_built};
use sdc_gui::model::{AppModel, Dialog, NifExportResult};
use sdc_gui::worker::WorkerMsg;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

const WAITS: &str = "Overwrites 1 file when this export ends";
const UNDO: &str = "Undo overwrite";
const CHANGED: &str = "the project changed";
const CLOSING: &str = "the window was asked to close; if you keep exporting, click Overwrite again";

/// The write of one output, held until this is dropped: the export cannot end before.
pub(crate) struct Held {
    _go: mpsc::Sender<()>,
    _hook: engine::publish::Hook,
}

pub(crate) fn hold(output: &Path) -> Held {
    let (go, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    Held {
        _go: go,
        _hook: engine::publish::on_before_swap(output, move || {
            let _ = wait.lock().unwrap().recv();
        }),
    }
}

pub(crate) fn until(m: &mut AppModel, what: &str, f: impl Fn(&AppModel) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !f(m) {
        assert!(Instant::now() < end, "{what}: not within 60 s");
        m.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Sets `a` and `b` exported, `FOREIGN` put over `a`'s colour map, and `b`'s source changed, so the next export finds
/// the one and writes the other.
fn one_foreign(dir: &Path) -> (AppModel, PathBuf, PathBuf) {
    let mut m = ready_project(dir, &["a", "b"]);
    export_and_wait(&mut m);
    let (a, b) = (output(&m, "a"), output(&m, "b"));
    std::fs::write(&a, FOREIGN).unwrap();
    change_b(&mut m, dir);
    (m, a, b)
}

fn change_b(m: &mut AppModel, dir: &Path) {
    colour(&dir.join("textures/g/b.png"), 200);
    m.replan();
    idle_long(m);
}

/// `one_foreign`, mid-export: `a` is reported, and the write of `b` waits for the returned guard.
fn mid_export(dir: &Path) -> (AppModel, PathBuf, Held) {
    let (mut m, a, b) = one_foreign(dir);
    let held = hold(&b);
    m.export_clicked();
    assert!(m.export.running.is_some(), "{:?}", m.dialog);
    until(&mut m, "a is listed while b is written", |m| {
        !m.export.not_written.is_empty()
    });
    assert!(m.export.running.is_some() && m.export.summary.is_none());
    (m, a, held)
}

/// `mid_export` with `a` ticked and Overwrite clicked.
fn queued(dir: &Path) -> (AppModel, PathBuf, Held) {
    let (mut m, a, held) = mid_export(dir);
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    (m, a, held)
}

fn end(m: &mut AppModel, held: Held) {
    drop(held);
    idle_long(m);
}

/// The lines in Messages about an overwrite that was dropped.
fn dropped(m: &AppModel) -> Vec<String> {
    m.messages
        .entries()
        .filter(|e| e.text.starts_with("Not overwritten ("))
        .map(|e| e.text.clone())
        .collect()
}

fn because(why: &str) -> Vec<String> {
    vec![format!("Not overwritten (1 file): {why}")]
}

/// Nothing was started after the export: no run, no Review, nothing waiting, and `a` as it was.
fn nothing_started(m: &AppModel, a: &Path, starts: u64) {
    assert_eq!(m.drawer_epoch, starts, "no other export started");
    assert!(m.export.running.is_none() && m.review.is_none() && !m.export_queued());
    assert!(read(a) == FOREIGN, "the file is kept");
}

#[test]
fn a_file_is_listed_and_tickable_while_the_export_runs() {
    let d = tempfile::tempdir().unwrap();
    let (m, a, held) = mid_export(d.path());
    let row = &m.export.not_written[0];
    assert_eq!(row.entry.path, a);
    assert_eq!(row.entry.reason, NotWrittenReason::Changed);
    assert_eq!(row.entry.disk_sha256, Some(sha256_hex(FOREIGN)));
    let mut h = drawer(m);
    h.run_steps(3);
    h.get_by_role_and_label(Role::DisclosureTriangle, "Not written (1)");
    checkbox(&h, &a).click();
    h.run_steps(3);
    assert!(h.state().0.export.not_written[0].selected);
    assert!(!overwrite_button(&h).accesskit_node().is_disabled());
    // The tick is still there when the export has ended, on the only row of that file.
    let m = &mut h.state_mut().0;
    end(m, held);
    assert!(m.export.summary.is_some());
    assert_eq!(listed(m), [(a, NotWrittenReason::Changed)]);
    assert!(m.export.not_written[0].selected);
}

#[test]
fn a_click_during_the_run_overwrites_once_after_it() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, a, held) = queued(d.path());
    let (starts, toasts) = (m.drawer_epoch, finished_toasts(&m).len());
    // A later tick changes nothing until Overwrite is clicked again.
    m.export.not_written[0].selected = false;
    m.poll();
    assert!(read(&a) == FOREIGN && m.drawer_epoch == starts, "it waits");
    end(&mut m, held);
    assert_eq!(m.drawer_epoch, starts + 1, "one export started");
    assert_eq!(finished_toasts(&m).len(), toasts + 2, "the run and it");
    assert!(is_dds(&a), "the file holds Tessalith's DDS");
    assert!(m.export.not_written.is_empty(), "{:?}", listed(&m));
    assert_eq!(dropped(&m), Vec::<String>::new());
    idle_long(&mut m);
    assert_eq!(m.drawer_epoch, starts + 1, "and none after it");
}

/// The retry covers the scope of the export that waited, not the whole project.
#[test]
fn the_overwrite_keeps_the_scope_of_its_export() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a", "b"]);
    m.set_export_without_review(true);
    export_and_wait(&mut m);
    let (a, b) = (output(&m, "a"), output(&m, "b"));
    let b_before = read(&b);
    change_b(&mut m, d.path());
    // `a`'s normal map is written again, which holds the scoped export open.
    let a_n = m
        .item("g/a_n.png")
        .unwrap()
        .job
        .as_ref()
        .unwrap()
        .output
        .clone();
    std::fs::remove_file(&a_n).unwrap();
    std::fs::write(&a, FOREIGN).unwrap();
    let held = hold(&a_n);
    m.export_sets([key_of(&m, "g/a")].into(), "Export set g/a".into());
    until(&mut m, "a is listed", |m| !m.export.not_written.is_empty());
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    end(&mut m, held);
    assert!(is_dds(&a));
    assert!(read(&b) == b_before, "the set outside the scope is not run");
}

/// The approval is for the bytes the row showed. The file changes before the retry looks at it, to bytes that are
/// neither those nor Tessalith's.
#[test]
fn a_file_changed_after_the_click_is_kept() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, a, held) = queued(d.path());
    let starts = m.drawer_epoch;
    std::fs::write(&a, b"edited after the click").unwrap();
    end(&mut m, held);
    assert_eq!(m.drawer_epoch, starts + 1, "guard: the overwrite ran");
    assert!(read(&a) == b"edited after the click");
    assert_eq!(listed(&m), [(a, NotWrittenReason::ChangedSinceApproved)]);
}

#[test]
fn undo_drops_the_overwrite_and_keeps_the_ticks() {
    let d = tempfile::tempdir().unwrap();
    let (m, a, held) = queued(d.path());
    let starts = m.drawer_epoch;
    let mut h = drawer(m);
    h.run_steps(3);
    h.get_by_label(WAITS);
    h.get_by_role_and_label(Role::Button, UNDO).click();
    h.run_steps(3);
    assert!(h.query_by_label(WAITS).is_none());
    assert!(h.query_by_role_and_label(Role::Button, UNDO).is_none());
    let m = &mut h.state_mut().0;
    assert!(m.export.not_written[0].selected, "the box stays ticked");
    end(m, held);
    nothing_started(m, &a, starts);
    // One click is enough now.
    m.overwrite_not_written().unwrap();
    idle_long(m);
    assert!(is_dds(&a));
}

/// Keep drops the overwrite too, and the end of the export does not bring back what it dismissed.
#[test]
fn keep_during_the_run_dismisses_the_rows_and_the_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let (m, a, held) = queued(d.path());
    let starts = m.drawer_epoch;
    let mut h = drawer(m);
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Keep this file")
        .click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("Not written (").is_none());
    let m = &mut h.state_mut().0;
    end(m, held);
    let summary = m.export.summary.as_ref().unwrap();
    assert_eq!(summary.not_written.len(), 1, "guard: the summary names it");
    assert_eq!(listed(m), []);
    nothing_started(m, &a, starts);
}

/// A file that is reported after Keep is listed.
#[test]
fn a_file_found_after_keep_is_listed() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _a, held) = mid_export(d.path());
    m.keep_not_written();
    let b = output(&m, "b");
    // `b` changes before its swap, so the engine refuses it at the write.
    std::fs::write(&b, b"written meanwhile").unwrap();
    end(&mut m, held);
    assert_eq!(listed(&m), [(b, NotWrittenReason::ChangedDuringExport)]);
}

/// A second Overwrite replaces the first one's files.
#[test]
fn a_second_overwrite_replaces_the_first() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a", "b", "c"]);
    export_and_wait(&mut m);
    let (a, b, c) = (output(&m, "a"), output(&m, "b"), output(&m, "c"));
    for p in [&a, &c] {
        std::fs::write(p, FOREIGN).unwrap();
    }
    change_b(&mut m, d.path());
    let held = hold(&b);
    m.export_clicked();
    until(&mut m, "both are listed", |m| {
        m.export.not_written.len() == 2
    });
    tick_only(&mut m, &a);
    m.overwrite_not_written().unwrap();
    tick_only(&mut m, &c);
    m.overwrite_not_written().unwrap();
    end(&mut m, held);
    assert!(is_dds(&c));
    assert!(read(&a) == FOREIGN, "the first choice was replaced");
}

/// Where the approval of an Overwrite waits once its export has ended.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Waits {
    /// Review, opened by the Overwrite chosen during the run.
    ReviewAfterTheRun,
    /// Review, opened by an Overwrite clicked after the end.
    Review,
    /// Review's Export, pressed while a scan-database read is out.
    PressedReview,
    /// An Overwrite that needs no Review, clicked while such a read is out.
    ClickedOverwrite,
}

/// The last word is Keep: whatever the approval of an earlier Overwrite waits in, the file stays, and an Export pressed
/// in a Review that is still open does not replace it.
#[test]
fn keep_ends_an_overwrite_wherever_it_waits() {
    use Waits::*;
    let mut wrong = vec![];
    for at in [ReviewAfterTheRun, Review, PressedReview, ClickedOverwrite] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, a) = if at == ReviewAfterTheRun {
            let (mut m, a) = queued_in_the_nif_tail(d.path(), false);
            assert!(m.take_nif_export_due(), "guard");
            m.nif_export_result(NifExportResult::default());
            idle_long(&mut m);
            (m, a)
        } else {
            let (mut m, a, _) = one_foreign(d.path());
            export_and_wait(&mut m);
            tick_all(&mut m);
            (m, a)
        };
        if matches!(at, Review | PressedReview) {
            m.set_nif_review_rows(vec![nif_row(r"meshes\x.nif")]);
            m.overwrite_not_written().unwrap();
        }
        if at != ClickedOverwrite {
            assert!(previewed_written(&mut m, &a), "guard: {at:?}");
            m.review.as_mut().unwrap().options_open = true;
        }
        let read_out = matches!(at, PressedReview | ClickedOverwrite)
            .then(|| crate::support::scan_read_pending(&mut m));
        match at {
            PressedReview => m.export_from_review(),
            ClickedOverwrite => m.overwrite_not_written().unwrap(),
            _ => {}
        }
        assert_eq!(m.export_queued(), read_out.is_some(), "guard: {at:?}");
        let starts = m.drawer_epoch;
        m.keep_not_written();
        idle_long(&mut m);
        if m.drawer_epoch != starts {
            wrong.push((at, "started an export"));
        }
        let stays = m.review.as_ref().map(|r| r.options_open);
        if stays != (at != ClickedOverwrite).then_some(true) {
            wrong.push((at, "Review did not stay as it was"));
        }
        if m.review.is_some() {
            if previewed_written(&mut m, &a) {
                wrong.push((at, "still previewed"));
            }
            let starts = m.drawer_epoch;
            m.export_from_review();
            idle_long(&mut m);
            assert_eq!(m.drawer_epoch, starts + 1, "guard: {at:?}: it exported");
        }
        if read(&a) != FOREIGN {
            wrong.push((at, "the kept file was replaced on disk"));
        }
    }
    assert_eq!(wrong, []);
}

/// Sets `a`, `b` and `c`, with `a` and `c` not Tessalith's, up to where only the NIF result is missing; `a` was chosen
/// for Overwrite during the run, and `c` is ticked in its place since.
fn a_queued_then_c_ticked(dir: &Path) -> (AppModel, PathBuf, PathBuf) {
    let mut m = ready_project(dir, &["a", "b", "c"]);
    export_and_wait(&mut m);
    let (a, b, c) = (output(&m, "a"), output(&m, "b"), output(&m, "c"));
    for p in [&a, &c] {
        std::fs::write(p, FOREIGN).unwrap();
    }
    change_b(&mut m, dir);
    m.set_nif_review_rows(vec![nif_row(r"meshes\x.nif")]);
    let held = hold(&b);
    export_through(&mut m);
    until(&mut m, "both are listed", |m| {
        m.export.not_written.len() == 2
    });
    tick_only(&mut m, &a);
    m.overwrite_not_written().unwrap();
    end(&mut m, held);
    tick_only(&mut m, &c);
    assert!(m.take_nif_export_due(), "guard: the NIF edits are due");
    (m, a, c)
}

fn tick_only(m: &mut AppModel, p: &Path) {
    for r in &mut m.export.not_written {
        r.selected = r.entry.path == p;
    }
}

/// The frame between the NIF result and the poll that starts the waiting overwrite: an Overwrite there replaces it, in
/// Review and without it.
#[test]
fn an_overwrite_just_before_the_start_replaces_the_waiting_one() {
    for review in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, a, c) = a_queued_then_c_ticked(d.path());
        m.nif_export_result(NifExportResult::default());
        if !review {
            m.set_nif_review_rows(vec![]);
        }
        m.overwrite_not_written().unwrap();
        idle_long(&mut m);
        assert_eq!(m.review.is_some(), review, "guard");
        if review {
            m.export_from_review();
            idle_long(&mut m);
        }
        assert!(is_dds(&c), "{review}: the last choice is written");
        assert!(read(&a) == FOREIGN, "{review}: the first one is not");
        assert_eq!(dropped(&m), Vec::<String>::new(), "replaced, not dropped");
    }
}

/// The same frame, with Keep.
#[test]
fn a_keep_just_before_the_start_ends_the_waiting_one() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, a, c) = a_queued_then_c_ticked(d.path());
    let starts = m.drawer_epoch;
    m.nif_export_result(NifExportResult::default());
    m.keep_not_written();
    idle_long(&mut m);
    nothing_started(&m, &a, starts);
    assert!(read(&c) == FOREIGN);
}

/// `σ` and `ς` are two files on NTFS and one approval key (`publish::path_key`): the first tick is taken, the second
/// box is cleared with the reason on its row, and it can be overwritten on its own.
#[test]
fn two_ticked_names_with_one_key_are_overwritten_one_at_a_time() {
    let d = tempfile::tempdir().unwrap();
    let mut m = driven(d.path());
    let (one, two) = (
        d.path().join("out/\u{3c3}.dds"),
        d.path().join("out/\u{3c2}.dds"),
    );
    send(&mut m, "one", kept(refusal(one.clone(), "11")));
    send(&mut m, "two", kept(refusal(two.clone(), "22")));
    tick_all(&mut m);
    let mut h = drawer(m);
    h.run_steps(3);
    h.state_mut().0.overwrite_not_written().unwrap();
    h.run_steps(3);
    let label = |h: &Harness<'static, _>| overwrite_button(h).accesskit_node().label();
    assert_eq!(label(&h).as_deref(), Some("Overwrite 1 selected file"));
    h.get_by_label(
        "Tessalith can't tell this name from another ticked file's; overwrite them one at a time",
    );
    let ticks =
        |m: &AppModel| -> Vec<bool> { m.export.not_written.iter().map(|r| r.selected).collect() };
    let m = &mut h.state_mut().0;
    assert_eq!(ticks(m), [true, false]);
    assert_eq!(m.export.queued_overwrite(), Some(1));
    let said = |m: &AppModel| {
        let lines = m.messages.entries();
        lines.filter(|e| e.text.starts_with("Not ticked (")).count()
    };
    assert_eq!(said(m), 1);
    tick_only(m, &two);
    m.overwrite_not_written().unwrap();
    h.run_steps(3);
    assert!(h
        .query_by_label_contains("Tessalith can't tell this name")
        .is_none());
    let m = &h.state().0;
    assert_eq!((ticks(m), said(m)), (vec![false, true], 1));
}

/// The same two names as real files: the one approved is replaced, the other keeps its bytes until it is chosen alone.
#[test]
fn only_the_approved_one_of_two_files_with_one_key_is_replaced() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["\u{3c3}", "\u{3c2}"]);
    export_and_wait(&mut m);
    for name in ["\u{3c3}", "\u{3c2}"] {
        std::fs::write(output(&m, name), FOREIGN).unwrap();
    }
    export_and_wait(&mut m);
    let [first, second] = &m.export.not_written[..] else {
        panic!("guard: both are listed");
    };
    let (first, second) = (first.entry.path.clone(), second.entry.path.clone());
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    idle_long(&mut m);
    assert!(is_dds(&first), "the first in the list is written");
    assert!(read(&second) == FOREIGN, "the other is not");
    tick_only(&mut m, &second);
    m.overwrite_not_written().unwrap();
    idle_long(&mut m);
    assert!(is_dds(&second));
}

// ---- What drops it ----

/// A cancel through the button, and one that only sets the token: the engine's summary names no cancelled file then.
#[test]
fn a_cancel_drops_the_overwrite_and_keeps_the_ticked_row() {
    for by_button in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, a, held) = queued(d.path());
        let starts = m.drawer_epoch;
        if by_button {
            m.cancel_export();
            assert_eq!(dropped(&m).len(), 1, "at once");
            assert!(m.overwrite_not_written().is_err(), "not while it stops");
            drop(held);
        } else {
            drop(held);
            assert!(m.wait_export_done_queued(Duration::from_secs(60)));
            m.export.running.as_ref().unwrap().cancel();
        }
        idle_long(&mut m);
        assert_eq!(dropped(&m), because("the export was cancelled"));
        nothing_started(&m, &a, starts);
        assert_eq!(listed(&m), [(a, NotWrittenReason::Changed)]);
        assert!(m.export.not_written[0].selected, "one click is enough");
    }
}

#[test]
fn a_failed_export_drops_the_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, a, held) = queued(d.path());
    let starts = m.drawer_epoch;
    m.handle_held(WorkerMsg::Panicked {
        what: "export",
        message: "boom".into(),
    });
    m.dialog = None;
    m.poll();
    assert_eq!(dropped(&m), because("the export failed"));
    nothing_started(&m, &a, starts);
    assert_eq!(listed(&m), [(a, NotWrittenReason::Changed)]);
    assert!(m.export.not_written[0].selected);
    drop(held);
}

/// A file that failed to convert, and a refused file, are no failure of the export.
#[test]
fn a_file_that_fails_does_not_drop_the_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, a, _b) = one_foreign(d.path());
    let bad = d.path().join("textures/g/b_n.png");
    let good = read(&bad);
    let b_n = m
        .item("g/b_n.png")
        .unwrap()
        .job
        .as_ref()
        .unwrap()
        .output
        .clone();
    std::fs::remove_file(&b_n).unwrap();
    let held = hold(&output(&m, "b"));
    m.before_export_worker = Some(|m| {
        let bad = m.root.as_ref().unwrap().join("g/b_n.png");
        std::fs::write(bad, b"bad").unwrap();
    });
    m.export_clicked();
    until(&mut m, "a is listed and b_n failed", |m| {
        !m.export.not_written.is_empty() && m.export.rows.iter().any(|r| r.state.is_failed())
    });
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    // The source is as the plan saw it again, or the retry would need a new plan.
    std::fs::write(&bad, good).unwrap();
    m.replan();
    idle_plan(&mut m);
    end(&mut m, held);
    assert!(is_dds(&a), "{:?}", dropped(&m));
}

/// The plan has landed, with the export still running.
fn idle_plan(m: &mut AppModel) {
    until(m, "the plan lands", |m| !m.full_plan_pending());
}

/// An edit of `[files]` drops it, and so does one of the sets, and the section says why its buttons are off. Each plan
/// lands alone with the export still running: the fast re-plan (`apply_partial`) while the full plan is out, then the
/// full plan (`apply_plan`).
#[test]
fn a_project_edit_during_the_run_drops_the_overwrite() {
    type Edit = fn(&mut AppModel);
    let edits: [(bool, Edit); 2] = [
        (true, |m| {
            m.set_field("g/a.png", "header", serde_json::json!("dx10"))
        }),
        (false, |m| {
            m.edit_docs("t", None, true, |_, s| {
                s.create_set("g/new");
            });
        }),
    ];
    let gone = |m: &mut AppModel, why: &str| {
        m.poll();
        assert_eq!(dropped(m), because(CHANGED), "{why}");
        assert!(m.export.queued_overwrite().is_none(), "{why}");
        assert!(m.not_written_stale(), "{why}");
        assert!(m.overwrite_not_written().is_err(), "{why}");
    };
    for (fast, edit) in edits {
        let d = tempfile::tempdir().unwrap();
        let (mut m, a, held) = queued(d.path());
        let starts = m.drawer_epoch;
        m.hold_plan_results = true;
        edit(&mut m);
        let (mut partial, mut full) = (vec![], vec![]);
        let limit = Instant::now() + Duration::from_secs(60);
        while full.is_empty() || (fast && partial.is_empty()) {
            assert!(Instant::now() < limit, "the plans are not out");
            m.poll();
            for msg in m.take_held() {
                match &msg {
                    WorkerMsg::Partial { seq, result: Ok(_) } if *seq == m.edit_seq => {
                        partial.push(msg)
                    }
                    WorkerMsg::Planned { .. } => full.push(msg),
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(partial.len(), usize::from(fast), "guard");
        gone(&mut m, "before any plan");
        for msg in partial {
            m.handle_held(msg);
            assert_eq!(m.applied_seq, m.edit_seq, "guard: the partial landed");
            assert!(m.full_plan_pending(), "guard: the full plan is out");
            gone(&mut m, "after the partial");
        }
        for msg in full {
            m.handle_held(msg);
        }
        m.hold_plan_results = false;
        idle_plan(&mut m);
        gone(&mut m, "after the full plan");
        let mut h = drawer(m);
        h.run_steps(3);
        h.get_by_label("The project changed since this export started; choose when it has ended");
        assert!(h.query_by_label(WAITS).is_none());
        assert_eq!(row_boxes(&h), Vec::<String>::new());
        let m = &mut h.state_mut().0;
        end(m, held);
        nothing_started(m, &a, starts);
        assert_eq!(dropped(m), because(CHANGED), "one line");
        // As after any export: the list describes the project as it is now, and its tick is kept.
        assert!(!m.not_written_stale() && m.export.not_written[0].selected);
    }
}

/// An automatic type record is a change of the project too. The recorder waits for the engine's run (Note FB5), so it can
/// come only while the NIF edits are written.
#[test]
fn an_automatic_type_record_drops_the_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, a) = queued_in_the_nif_tail(d.path(), false);
    let starts = m.drawer_epoch;
    colour(&m.root.as_ref().unwrap().join("extra_d.png"), 90);
    m.replan();
    idle_plan(&mut m);
    let recorded = m
        .project
        .as_ref()
        .unwrap()
        .file_value("extra_d.png", "subtype");
    assert_eq!(recorded, Some(serde_json::json!("diffuse")), "guard");
    m.poll();
    assert_eq!(dropped(&m), because(CHANGED));
    m.nif_export_result(NifExportResult::default());
    idle_long(&mut m);
    nothing_started(&m, &a, starts);
}

/// A CS PBR project mid-export: the DDS of rock01's colour map is not Tessalith's and is chosen for Overwrite, and the
/// export writes the set's JSON with a new hash record once the engine is done.
fn queued_with_a_record_due(dir: &Path) -> (AppModel, PathBuf, Held) {
    use sdc_gui::model::cs_pbr::Kind;
    let (mut m, _) = pbr_clean_exported(dir);
    m.add_cs_block("landscape/rock01", Kind::Txst);
    m.set_cs_edids("landscape/rock01", Kind::Txst, &["LandscapeRock01".into()]);
    idle_long(&mut m);
    let out = |m: &AppModel, key: &str| m.item(key).unwrap().job.as_ref().unwrap().output.clone();
    let (rock, leaf) = (
        out(&m, "landscape/rock01.png"),
        out(&m, "landscape/leaf.png"),
    );
    std::fs::write(&rock, FOREIGN).unwrap();
    std::fs::remove_file(&leaf).unwrap();
    let held = hold(&leaf);
    export_through(&mut m);
    until(&mut m, "rock01 is listed", |m| {
        !m.export.not_written.is_empty()
    });
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    (m, rock, held)
}

/// The records an export makes of its own JSON are no change of the project.
#[test]
fn the_exports_own_records_keep_the_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, rock, held) = queued_with_a_record_due(d.path());
    let recorded = |m: &AppModel| m.sets_doc.as_ref().unwrap().cs_pbr_shas().len();
    assert_eq!(recorded(&m), 0, "guard: no record yet");
    end(&mut m, held);
    assert_eq!(recorded(&m), 1, "guard: the export recorded its JSON");
    assert_eq!(dropped(&m), Vec::<String>::new());
    assert!(is_dds(&rock));
}

/// An edit made just before the export's own record write, with no frame in between, still counts.
#[test]
fn an_edit_before_a_record_write_drops_the_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, rock, held) = queued_with_a_record_due(d.path());
    let starts = m.drawer_epoch;
    drop(held);
    assert!(m.wait_export_done_queued(Duration::from_secs(60)));
    m.set_field("landscape/leaf.png", "header", serde_json::json!("dx10"));
    idle_long(&mut m);
    assert_eq!(
        m.sets_doc.as_ref().unwrap().cs_pbr_shas().len(),
        1,
        "guard: the export recorded its JSON"
    );
    assert_eq!(dropped(&m), because(CHANGED));
    nothing_started(&m, &rock, starts);
}

#[test]
fn a_reload_drops_the_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, a, held) = queued(d.path());
    let starts = m.drawer_epoch;
    m.reload_documents();
    assert_eq!(dropped(&m), because("Reload was requested"));
    idle_plan(&mut m);
    end(&mut m, held);
    nothing_started(&m, &a, starts);
    assert_eq!(dropped(&m).len(), 1);
}

/// FS-C30: every Export button drops it, even one that does nothing while an export runs.
#[test]
fn another_export_click_drops_the_overwrite() {
    let clicks: [fn(&mut AppModel); 4] = [
        |m| m.export_clicked(),
        |m| m.header_export_clicked(),
        |m| m.export_sets([key_of(m, "g/a")].into(), "Export set g/a".into()),
        |m| m.export_from_review(),
    ];
    for (i, click) in clicks.into_iter().enumerate() {
        let d = tempfile::tempdir().unwrap();
        let (mut m, a, held) = queued(d.path());
        click(&mut m);
        assert_eq!(dropped(&m), because("another export was asked for"), "{i}");
        m.close_review();
        let starts = m.drawer_epoch;
        end(&mut m, held);
        nothing_started(&m, &a, starts);
    }
}

/// Another folder is opened while the export still waits for its NIF edits: the drop comes before the teardown makes
/// the old export's result final.
#[test]
fn another_folder_drops_the_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, a) = queued_in_the_nif_tail(d.path(), false);
    let other = tempfile::tempdir().unwrap();
    add_ready_set(other.path(), "x");
    m.open_folder(other.path().join("textures"));
    let starts = m.drawer_epoch;
    assert_eq!(dropped(&m), because("another folder was opened"));
    idle_long(&mut m);
    nothing_started(&m, &a, starts);
}

/// A source, or an `sdc.toml`, that changed on disk during the run needs a new plan first: the overwrite does not wait
/// for one.
#[test]
fn a_changed_source_drops_the_overwrite_and_starts_no_plain_export() {
    let changes: [fn(&Path); 2] = [
        |t| colour(&t.join("g/a.png"), 10),
        |t| {
            let toml = t.join("sdc.toml");
            let text = std::fs::read_to_string(&toml).unwrap();
            std::fs::write(&toml, text + "\n# by hand\n").unwrap();
        },
    ];
    for change in changes {
        let d = tempfile::tempdir().unwrap();
        let (mut m, a, held) = queued(d.path());
        let starts = m.drawer_epoch;
        change(&d.path().join("textures"));
        end(&mut m, held);
        idle_long(&mut m);
        assert_eq!(dropped(&m), because("a new plan is needed first"));
        nothing_started(&m, &a, starts);
    }
}

#[test]
fn a_plan_in_flight_at_the_end_drops_the_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, a, held) = queued(d.path());
    let starts = m.drawer_epoch;
    m.hold_plan_results = true;
    m.replan();
    drop(held);
    until(&mut m, "the export ends", |m| m.export.running.is_none());
    m.poll();
    m.hold_plan_results = false;
    for msg in m.take_held() {
        m.handle_held(msg);
    }
    idle_long(&mut m);
    assert_eq!(dropped(&m), because("a new plan is needed first"));
    nothing_started(&m, &a, starts);
}

/// The user's own Export, clicked before the Overwrite and waiting for a plan, stays: the Overwrite goes, whether that
/// export starts after the first one or while it still waits for its NIF edits.
#[test]
fn an_export_that_waits_already_wins_over_the_overwrite() {
    for nif_tail in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, a, b) = one_foreign(d.path());
        if nif_tail {
            m.set_nif_review_rows(vec![nif_row(r"meshes\x.nif")]);
        }
        let held = hold(&b);
        export_through(&mut m);
        until(&mut m, "a is listed", |m| !m.export.not_written.is_empty());
        m.set_nif_review_rows(vec![]);
        m.hold_plan_results = true;
        m.replan();
        m.export_clicked();
        assert!(m.export_queued(), "guard: the click waits for the plan");
        tick_all(&mut m);
        m.overwrite_not_written().unwrap();
        let starts = m.drawer_epoch;
        drop(held);
        until(&mut m, "the export ends", |m| m.export.running.is_none());
        m.poll();
        m.hold_plan_results = false;
        for msg in m.take_held() {
            m.handle_held(msg);
        }
        idle_long(&mut m);
        let why = if nif_tail {
            "another export was asked for"
        } else {
            "a new plan is needed first"
        };
        assert_eq!(dropped(&m), because(why));
        assert_eq!(m.drawer_epoch, starts + 1, "the user's own export ran");
        assert!(read(&a) == FOREIGN, "with no approval");
    }
}

/// A later Also folder that can't be written is an error of the export, though its first folder is complete. Catches a
/// check of the export's own result alone.
#[test]
fn a_failed_also_folder_drops_the_overwrite() {
    use engine::presets::AlsoTarget;
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::also_export::project(d.path());
    m.set_also_tick(AlsoTarget::Cm, true);
    idle_long(&mut m);
    std::fs::create_dir_all(m.also_folders()[2].join("_sdc/manifest.jsonl")).unwrap();
    export_through(&mut m);
    idle_long(&mut m);
    m.dialog = None;
    let out = |n: &str| {
        let mut items = m.items.iter();
        let item = items.find(|i| i.name == n).unwrap();
        item.job.as_ref().unwrap().output.clone()
    };
    let (a, b) = (out("steel.png"), out("steel_n.png"));
    std::fs::write(&a, FOREIGN).unwrap();
    std::fs::remove_file(&b).unwrap();
    let held = hold(&b);
    export_through(&mut m);
    until(&mut m, "a is listed", |m| !m.export.not_written.is_empty());
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    let starts = m.drawer_epoch;
    end(&mut m, held);
    assert!(m.export.error.is_none(), "guard: the first folder is fine");
    assert_eq!(dropped(&m), because("part of the export failed"));
    nothing_started(&m, &a, starts);
}

/// A question that opened while the NIF edits were written: one line, and nothing starts behind it.
#[test]
fn a_dialog_opened_in_the_nif_tail_drops_the_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, a) = queued_in_the_nif_tail(d.path(), false);
    let starts = m.drawer_epoch;
    m.dialog = Some(Dialog::Error("a question".into()));
    m.nif_export_result(NifExportResult::default());
    let lines = m.messages.entries().count();
    idle_long(&mut m);
    assert_eq!(dropped(&m), because("a question was still open"));
    assert_eq!(m.messages.entries().count(), lines + 1);
    nothing_started(&m, &a, starts);
}

/// A cancel after the engine's run, while the NIF result is still out.
#[test]
fn a_cancel_in_the_nif_tail_drops_the_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, a) = queued_in_the_nif_tail(d.path(), false);
    let starts = m.drawer_epoch;
    m.cancel_export();
    m.nif_export_result(NifExportResult::default());
    m.set_nif_review_rows(vec![]);
    idle_long(&mut m);
    assert_eq!(dropped(&m), because("the export was cancelled"));
    nothing_started(&m, &a, starts);
}

/// A dialog open when the export ends: nothing starts behind it.
#[test]
fn an_open_dialog_at_the_end_drops_the_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, a, held) = queued(d.path());
    let starts = m.drawer_epoch;
    let other = d.path().join("elsewhere");
    std::fs::create_dir(&other).unwrap();
    assert!(!m.request_open(other));
    assert!(matches!(m.dialog, Some(Dialog::ExportRunning(_))));
    end(&mut m, held);
    assert_eq!(dropped(&m), because("a question was still open"));
    nothing_started(&m, &a, starts);
}

/// A request to close the window drops it, and **Keep exporting** does not bring it back. The window's own close is in
/// `app_shell::a_minimized_close_starts_no_waiting_overwrite`.
#[test]
fn a_close_request_drops_the_overwrite_for_good() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, a, held) = queued(d.path());
    let starts = m.drawer_epoch;
    assert!(!m.request_close(), "guard: the running export asks");
    m.resolve_export_running(sdc_gui::model::AfterExport::Close, false);
    end(&mut m, held);
    assert_eq!(dropped(&m), because(CLOSING));
    nothing_started(&m, &a, starts);
}

// ---- The other producers ----

/// `queued`, started from Review with a NIF edit, up to where only the NIF edit's result is missing.
fn queued_in_the_nif_tail(dir: &Path, without_review: bool) -> (AppModel, PathBuf) {
    let (mut m, a, b) = one_foreign(dir);
    m.set_export_without_review(without_review);
    m.set_nif_review_rows(vec![nif_row(r"meshes\x.nif")]);
    let held = hold(&b);
    export_through(&mut m);
    until(&mut m, "a is listed", |m| !m.export.not_written.is_empty());
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    end(&mut m, held);
    assert!(m.export.summary.is_some() && m.export.running.is_none());
    (m, a)
}

#[test]
fn the_overwrite_waits_for_the_nif_edits() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, a) = queued_in_the_nif_tail(d.path(), false);
    let starts = m.drawer_epoch;
    assert!(read(&a) == FOREIGN && m.review.is_none(), "it waits");
    assert!(m.take_nif_export_due(), "guard: the NIF edits are due");
    m.nif_export_result(NifExportResult::default());
    // The app hands the rows over again after the NIF export; the edit is written now.
    m.set_nif_review_rows(vec![]);
    idle_long(&mut m);
    assert_eq!(m.drawer_epoch, starts + 1);
    assert!(is_dds(&a));
}

/// A NIF edit still waiting sends the overwrite to Review, as after any export, whatever **Export without review**
/// says. Review shows the approval; closing it drops it, and its own Export uses it. A Review open already keeps what
/// was set in it. Catches a delivery that opens a new one.
#[test]
fn the_overwrite_opens_review_when_a_click_after_the_end_would() {
    for (without_review, open, close) in [
        (false, false, false),
        (true, false, true),
        (true, true, false),
    ] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, a) = queued_in_the_nif_tail(d.path(), without_review);
        let starts = m.drawer_epoch;
        assert!(m.take_nif_export_due(), "guard");
        if open {
            m.open_review();
            m.review.as_mut().unwrap().options_open = true;
        }
        m.nif_export_result(NifExportResult::default());
        idle_long(&mut m);
        assert_eq!(m.drawer_epoch, starts, "Review first");
        assert!(m.export.running.is_none());
        assert_eq!(m.review.as_ref().map(|r| r.options_open), Some(open));
        assert!(previewed_written(&mut m, &a), "Review shows the approval");
        if close {
            m.close_review();
            m.set_nif_review_rows(vec![]);
            export_and_wait(&mut m);
            assert!(read(&a) == FOREIGN, "closing Review dropped it");
        } else {
            m.export_from_review();
            idle_long(&mut m);
            assert!(is_dds(&a), "Review's own Export uses it");
        }
    }
}

/// A clean project starts at once with **Export without review** on and off, and a Review opened during the run does
/// not change that.
#[test]
fn a_clean_overwrite_starts_at_once_whatever_the_preference() {
    for (without_review, open) in [(false, false), (true, false), (false, true)] {
        let d = tempfile::tempdir().unwrap();
        let mut m = ready_project(d.path(), &["a", "b"]);
        m.set_export_without_review(without_review);
        export_and_wait(&mut m);
        let (a, b) = (output(&m, "a"), output(&m, "b"));
        std::fs::write(&a, FOREIGN).unwrap();
        change_b(&mut m, d.path());
        let held = hold(&b);
        m.export_clicked();
        until(&mut m, "a is listed", |m| !m.export.not_written.is_empty());
        tick_all(&mut m);
        m.overwrite_not_written().unwrap();
        if open {
            m.open_review();
        }
        end(&mut m, held);
        assert!(is_dds(&a), "{without_review} {open}: {:?}", dropped(&m));
        assert!(m.review.is_none());
    }
}

/// The Also folders: a file found in the first folder is listed at once, the overwrite waits for the walk after the
/// last one, and a cancel during that walk still drops it.
#[test]
fn the_overwrite_waits_for_the_also_folders() {
    use engine::presets::AlsoTarget;
    for cancel in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = ready_project(d.path(), &["a"]);
        m.set_also_tick(AlsoTarget::Vanilla, true);
        idle_long(&mut m);
        assert!(m.also_on(), "{}", m.status_line);
        export_through(&mut m);
        idle_long(&mut m);
        let a = output(&m, "a");
        assert!(is_dds(&a), "guard: {:?}", m.review_gate());
        std::fs::write(&a, FOREIGN).unwrap();
        let mine = m.also_folders()[1].join("mine.txt");
        std::fs::write(&mine, b"mine").unwrap();
        let (go, wait) = mpsc::channel::<()>();
        let wait = Mutex::new(wait);
        let _hook = engine::publish::on_walk_entry(&mine, move || {
            let _ = wait.lock().unwrap().recv();
        });
        export_through(&mut m);
        until(&mut m, "the walk", |m| {
            m.export.summary.is_some() && m.export.running.is_some()
        });
        assert!(m.export.not_written.iter().any(|r| r.entry.path == a));
        tick_all(&mut m);
        m.overwrite_not_written().unwrap();
        let starts = m.drawer_epoch;
        m.poll();
        assert!(read(&a) == FOREIGN && m.review.is_none(), "it waits");
        if cancel {
            m.export.running.as_ref().unwrap().cancel();
        }
        drop(go);
        idle_long(&mut m);
        if cancel {
            assert_eq!(dropped(&m), because("the export was cancelled"));
            nothing_started(&m, &a, starts);
        } else {
            // An Also tick sends every export through Review.
            assert!(m.review.is_some(), "{:?}", dropped(&m));
            m.export_from_review();
            idle_long(&mut m);
            assert!(is_dds(&a));
        }
    }
}

/// A copy in an Also folder that is not Tessalith's is listed while the next copy is written, before any summary.
#[test]
fn an_also_copy_is_listed_while_the_export_runs() {
    use engine::presets::AlsoTarget;
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a", "b"]);
    m.set_also_tick(AlsoTarget::Vanilla, true);
    idle_long(&mut m);
    export_through(&mut m);
    idle_long(&mut m);
    let copy = |m: &AppModel, n: &str| {
        let [first, vanilla, _] = m.also_folders();
        vanilla.join(output(m, n).strip_prefix(first).unwrap())
    };
    let (a, b) = (copy(&m, "a"), copy(&m, "b"));
    std::fs::write(&a, FOREIGN).unwrap();
    std::fs::remove_file(&b).unwrap();
    let held = hold(&b);
    export_through(&mut m);
    until(&mut m, "the copy is listed", |m| {
        m.export.not_written.iter().any(|r| r.entry.path == a)
    });
    assert!(m.export.summary.is_none(), "guard: still copying");
    assert!(m.export.not_written[0].approvable(), "with its hash");
    end(&mut m, held);
    assert_eq!(listed(&m).len(), 1, "once");
}

/// `_sdc/generated.json` is written outside the export, so its row waits for the end: no tick, not by Select all
/// either, and an Overwrite clicked meanwhile leaves the file alone. After the end the row works as before.
#[test]
fn the_generated_records_file_waits_for_the_end() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, a, b) = one_foreign(d.path());
    let side = sidecar_row(&mut m, b"{not json", b"{not json");
    let held = hold(&b);
    m.export_clicked();
    until(&mut m, "a is listed", |m| {
        m.export.not_written.iter().any(|r| r.entry.path == a)
    });
    let mut h = drawer(m);
    h.run_steps(3);
    let n = checkbox(&h, &side);
    assert!(n.accesskit_node().is_disabled());
    assert_eq!(
        n.accesskit_node().description().as_deref(),
        Some("Available when the export ends")
    );
    h.get_by_role_and_label(Role::CheckBox, "Select all files not written")
        .click();
    h.run_steps(3);
    let label = overwrite_button(&h).accesskit_node().label();
    assert_eq!(label.as_deref(), Some("Overwrite 1 selected file"));
    let m = &mut h.state_mut().0;
    tick_all(m);
    m.overwrite_not_written().unwrap();
    assert!(read(&side) == b"{not json");
    end(m, held);
    assert!(is_dds(&a), "guard: the overwrite ran");
    assert!(read(&side) == b"{not json", "only a click after the end");
    tick_all(m);
    m.overwrite_not_written().unwrap();
    assert!(read(&side) != b"{not json");
}

/// A model with an export marked as running, whose events the test sends.
fn driven(dir: &Path) -> AppModel {
    let mut m = ready_project(dir, &["a"]);
    m.export.running = Some(CancelToken::default());
    m
}

fn send(m: &mut AppModel, job: &str, kind: EventKind) {
    m.handle_held(WorkerMsg::Event(EngineEvent {
        schema: EVENT_SCHEMA,
        seq: 0,
        ts: String::new(),
        batch: "b".into(),
        set: None,
        path: Some(format!("in/{job}.png")),
        job: Some(format!("{job}.dds")),
        kind,
    }));
}

fn refusal(path: PathBuf, sha: &str) -> NotWritten {
    NotWritten {
        path,
        reason: NotWrittenReason::Changed,
        disk_sha256: Some(sha.into()),
        staged_left: None,
    }
}

fn kept(nw: NotWritten) -> EventKind {
    EventKind::FileSkipped {
        kind: SkipKind::UnknownExisting,
        code: None,
        reason: nw.reason.to_string(),
        check_passed: None,
        not_written: Some(Box::new(nw)),
    }
}

/// The summary's list joins the rows by path: no file twice, a tick kept only for the hash it was given for, a file
/// only the summary names added, one that Keep dismissed left out.
#[test]
fn the_summary_joins_the_rows_by_path_and_hash() {
    let d = tempfile::tempdir().unwrap();
    let mut m = driven(d.path());
    let p = |n: &str| d.path().join("out").join(n);
    send(&mut m, "z", kept(refusal(p("z.dds"), "0")));
    m.keep_not_written();
    send(&mut m, "c", kept(refusal(p("c.dds"), "1")));
    send(&mut m, "b", kept(refusal(p("b.dds"), "1")));
    tick_all(&mut m);
    m.end_export_with(Ok(BatchSummary {
        not_written: vec![
            refusal(p("a.dds"), "1"),
            refusal(p("b.dds"), "2"),
            refusal(p("c.dds"), "1"),
            refusal(p("z.dds"), "0"),
        ],
        ..Default::default()
    }));
    let rows: Vec<_> = (m.export.not_written.iter())
        .map(|r| {
            (
                r.entry.path.clone(),
                r.entry.disk_sha256.clone(),
                r.selected,
            )
        })
        .collect();
    let row = |n: &str, sha: &str, on| (p(n), Some(sha.to_string()), on);
    assert_eq!(
        rows,
        [
            row("a.dds", "1", false),
            row("b.dds", "2", false),
            row("c.dds", "1", true)
        ]
    );
}

// ---- The section ----

/// A file that could not be hashed is listed during the run with its box off, and nothing ticks it.
#[test]
fn a_row_without_a_hash_stays_unticked_during_a_run() {
    let d = tempfile::tempdir().unwrap();
    let mut m = driven(d.path());
    let path = d.path().join("out/a.dds");
    let unread = NotWritten {
        disk_sha256: None,
        ..refusal(path.clone(), "")
    };
    send(&mut m, "a", kept(unread));
    let mut h = drawer(m);
    h.run_steps(3);
    assert!(checkbox(&h, &path).accesskit_node().is_disabled());
    let all = h.get_by_role_and_label(Role::CheckBox, "Select all files not written");
    assert!(all.accesskit_node().is_disabled());
    let m = &mut h.state_mut().0;
    tick_all(m);
    assert!(m.overwrite_not_written().is_err() && m.export.queued_overwrite().is_none());
}

/// FS-C72 while rows arrive: 10 000 of them over 100 frames, among other events of the engine and with a document
/// edited meanwhile, build the visible texts once and never walk the list, and the counts stay right. Catches a cache
/// keyed on the export's revision or on the list's length.
#[test]
fn ten_thousand_rows_arriving_cost_the_visible_ones_once() {
    let d = tempfile::tempdir().unwrap();
    let mut h = drawer(driven(d.path()));
    let path = |i: usize| d.path().join(format!("out/t{i:05}.dds"));
    let (mut built, mut walks) = (0, 0);
    for frame in 0..100 {
        let m = &mut h.state_mut().0;
        for i in frame * 100..(frame + 1) * 100 {
            let job = format!("t{i:05}");
            send(m, &job, EventKind::FileStarted);
            send(m, &job, kept(refusal(path(i), "ab")));
        }
        if frame == 50 {
            m.sets_doc.as_mut().unwrap().create_set("g/new");
        }
        h.run_steps(1);
        if frame == 0 {
            checkbox(&h, &path(1)).click();
            h.run_steps(2);
            (built, walks) = (not_written_rows_built(), not_written_list_walks());
        }
    }
    assert_eq!(h.state().0.export.not_written.len(), 10_000, "guard");
    assert_eq!(not_written_rows_built(), built, "texts built again");
    assert_eq!(not_written_list_walks(), walks, "the list was walked");
    let label = |h: &Harness<'static, _>| overwrite_button(h).accesskit_node().label();
    assert_eq!(label(&h).as_deref(), Some("Overwrite 1 selected file"));
    h.get_by_role_and_label(Role::CheckBox, "Select all files not written")
        .click();
    h.run_steps(2);
    assert_eq!(
        label(&h).as_deref(),
        Some("Overwrite 10,000 selected files")
    );
}

/// Rule 5.2, FS-C69: with an export running too, neither key presses Overwrite or Keep.
#[test]
fn enter_and_space_press_neither_button_during_a_run() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, a, held) = mid_export(d.path());
    tick_all(&mut m);
    let starts = m.drawer_epoch;
    let mut h = drawer(m);
    h.run_steps(3);
    for key in [egui::Key::Enter, egui::Key::Space] {
        overwrite_button(&h).focus();
        h.run_steps(2);
        h.key_press(key);
        h.run_steps(3);
        assert!(h.query_by_label(WAITS).is_none(), "{key:?}");
        h.get_by_role_and_label(Role::Button, "Keep this file")
            .focus();
        h.run_steps(2);
        h.key_press(key);
        h.run_steps(3);
        assert_eq!(h.state().0.export.not_written.len(), 1, "{key:?}");
    }
    // Control: a pointer does.
    overwrite_button(&h).click();
    h.run_steps(3);
    h.get_by_label(WAITS);
    h.get_by_role_and_label(Role::Button, UNDO).click();
    h.run_steps(3);
    let m = &mut h.state_mut().0;
    end(m, held);
    nothing_started(m, &a, starts);
}

/// Archives keeps project exports out (Note IN12): the rows, Keep and a waiting Undo show there, Overwrite does not.
#[test]
fn archives_shows_a_waiting_overwrite_with_undo() {
    let d = tempfile::tempdir().unwrap();
    let (m, a, _held) = queued(d.path());
    let mut h = drawer(m);
    sdc_gui::ui::header::set_archives_view(&h.ctx, true);
    h.run_steps(3);
    checkbox(&h, &a);
    h.get_by_role_and_label(Role::Button, "Keep this file");
    assert_eq!(
        h.query_all_by_label_contains("selected file").count(),
        0,
        "no Overwrite"
    );
    h.get_by_label(WAITS);
    h.get_by_role_and_label(Role::Button, UNDO).click();
    h.run_steps(3);
    assert!(h.query_by_label(WAITS).is_none());
}
