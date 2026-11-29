//! Note LY (file safety, Task 10): the export's final not-written list, and Overwrite's intent, which reaches only the
//! export it starts and expires with it.
mod support;
use engine::publish::{sha256_hex, NotWritten, NotWrittenReason};
use sdc_gui::model::export::{result_line, NotWrittenRow, RowKind};
use sdc_gui::model::meshes::NifReviewRow;
use sdc_gui::model::{AppModel, Dialog, NifExportResult};
use std::path::{Path, PathBuf};
use std::time::Duration;
use support::*;

const WAIT: Duration = Duration::from_secs(120);
/// Bytes another program wrote over an output Tessalith wrote.
const FOREIGN: &[u8] = b"not the DDS Tessalith wrote";
const STALE: &str = "The project changed since this export; export again to choose";
const NOTHING: &str = "Nothing that can be overwritten is selected.";

fn export_and_wait(m: &mut AppModel) -> engine::api::BatchSummary {
    m.export_clicked();
    assert!(m.export.running.is_some(), "{:?}", m.dialog);
    assert!(m.wait_idle(WAIT));
    m.export.summary.clone().unwrap()
}

fn idle(m: &mut AppModel) {
    assert!(m.wait_idle(WAIT), "the model did not settle");
}

/// The DDS the plan writes for `textures/g/{name}.png`.
fn output(m: &AppModel, name: &str) -> PathBuf {
    m.item(&format!("g/{name}.png"))
        .and_then(|i| i.job.as_ref())
        .unwrap_or_else(|| panic!("no job for g/{name}.png"))
        .output
        .clone()
}

fn read(p: &Path) -> Vec<u8> {
    std::fs::read(p).unwrap()
}

fn is_dds(p: &Path) -> bool {
    read(p).starts_with(b"DDS ")
}

fn listed(m: &AppModel) -> Vec<(PathBuf, NotWrittenReason)> {
    m.export
        .not_written
        .iter()
        .map(|r| (r.entry.path.clone(), r.entry.reason.clone()))
        .collect()
}

fn tick_all(m: &mut AppModel) {
    for r in &mut m.export.not_written {
        r.selected = true;
    }
}

fn finished_toasts(m: &AppModel) -> Vec<String> {
    m.messages
        .entries()
        .filter(|e| e.text.starts_with("Export finished:"))
        .map(|e| e.text.clone())
        .collect()
}

/// `ready_project` with sets `names`, exported, then `FOREIGN` written over the colour map output of each set in
/// `changed`, and exported again: the second export finds those files changed since Tessalith wrote them.
fn changed_after_export(dir: &Path, names: &[&str], changed: &[&str]) -> AppModel {
    let mut m = ready_project(dir, names);
    export_and_wait(&mut m);
    for n in changed {
        std::fs::write(output(&m, n), FOREIGN).unwrap();
    }
    export_and_wait(&mut m);
    m
}

fn nif_row(path: &str) -> NifReviewRow {
    NifReviewRow {
        path: path.into(),
        mod_name: "My Mod".into(),
        draft: Default::default(),
        draft_unsaved: false,
        kept_backup: None,
        record: sdc_gui::model::meshes::edit_doc::doc_path(Path::new(""), path).unwrap(),
        record_move_aside: None,
        draft_backup: None,
        export_note: None,
        draft_removals: vec![],
        nif_matches: false,
        blocked: None,
        foreign: None,
        answer: None,
        compaction: None,
    }
}

fn key_of(m: &AppModel, id: &str) -> String {
    sdc_gui::model::sets::set_views(m)
        .iter()
        .find(|v| v.id == id)
        .unwrap_or_else(|| panic!("no set {id}"))
        .key
        .clone()
}

#[test]
fn a_dds_tessalith_did_not_write_is_listed_after_the_export() {
    let d = tempfile::tempdir().unwrap();
    let m = changed_after_export(d.path(), &["a"], &["a"]);
    let a = output(&m, "a");
    assert_eq!(m.export.not_written.len(), 1, "{:?}", listed(&m));
    let row = &m.export.not_written[0];
    assert_eq!(row.kind, RowKind::Dds);
    assert_eq!(row.entry.path, a);
    assert_eq!(row.entry.reason, NotWrittenReason::Changed);
    assert_eq!(
        row.entry.disk_sha256.as_deref(),
        Some(sha256_hex(FOREIGN).as_str()),
        "the hash an overwrite is bound to"
    );
    assert!(!row.selected && row.approvable());
    let line = result_line(m.export.result.as_ref().unwrap());
    assert!(
        line.contains("1 not written") && !line.contains("protected"),
        "{line}"
    );
    assert_eq!(
        finished_toasts(&m).last().map(String::as_str),
        Some(format!("Export finished: {line}").as_str())
    );
    assert!(read(&a) == FOREIGN, "the file is kept");
}

#[test]
fn overwrite_selected_writes_the_file_with_the_bytes_seen() {
    let d = tempfile::tempdir().unwrap();
    let mut m = changed_after_export(d.path(), &["a"], &["a"]);
    let a = output(&m, "a");
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    assert!(m.export.running.is_some(), "a clean project starts at once");
    assert_eq!(
        m.overwrite_not_written(),
        Err("An export is running.".to_string())
    );
    idle(&mut m);
    assert!(is_dds(&a), "the approved file holds Tessalith's DDS");
    assert!(m.export.not_written.is_empty(), "{:?}", listed(&m));
}

#[test]
fn a_file_changed_after_ticking_is_kept() {
    let d = tempfile::tempdir().unwrap();
    let mut m = changed_after_export(d.path(), &["a"], &["a"]);
    let a = output(&m, "a");
    tick_all(&mut m);
    std::fs::write(&a, b"edited after the tick").unwrap();
    m.overwrite_not_written().unwrap();
    idle(&mut m);
    assert!(
        read(&a) == b"edited after the tick",
        "the later edit is kept"
    );
    assert_eq!(
        listed(&m),
        [(a, NotWrittenReason::ChangedSinceApproved)],
        "the approval was for the bytes the row showed"
    );
}

#[test]
fn overwrite_after_a_project_edit_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let mut m = changed_after_export(d.path(), &["a"], &["a"]);
    let a = output(&m, "a");
    tick_all(&mut m);
    assert!(!m.not_written_stale());
    m.set_field("g/a.png", "header", serde_json::json!("dx10"));
    idle(&mut m);
    assert!(m.not_written_stale());
    assert_eq!(m.overwrite_not_written(), Err(STALE.to_string()));
    assert!(m.export.running.is_none() && !m.export_queued() && m.review.is_none());
    assert!(read(&a) == FOREIGN, "the file is kept");
}

#[test]
fn keep_clears_the_list() {
    let d = tempfile::tempdir().unwrap();
    let mut m = changed_after_export(d.path(), &["a"], &["a"]);
    m.keep_not_written();
    assert!(m.export.not_written.is_empty());
    assert_eq!(
        m.export.notes.last().map(String::as_str),
        Some("Kept 1 file Tessalith did not write")
    );
    assert!(read(&output(&m, "a")) == FOREIGN, "the file is kept");
}

#[test]
fn a_cancelled_overwrite_leaves_no_intent() {
    let d = tempfile::tempdir().unwrap();
    let mut m = changed_after_export(d.path(), &["a"], &["a"]);
    let a = output(&m, "a");
    tick_all(&mut m);
    // Cancelled before the worker starts, so nothing can be written first.
    m.before_export_worker = Some(|m| m.export.running.as_ref().unwrap().cancel());
    m.overwrite_not_written().unwrap();
    idle(&mut m);
    assert!(
        m.export.result.as_ref().unwrap().primary.cancelled > 0,
        "guard: the overwrite ran and was cancelled"
    );
    export_and_wait(&mut m);
    assert!(read(&a) == FOREIGN, "a plain export carries no approval");
    assert_eq!(listed(&m), [(a, NotWrittenReason::Changed)]);
}

#[test]
fn a_dismissed_review_leaves_no_intent() {
    let d = tempfile::tempdir().unwrap();
    let mut m = changed_after_export(d.path(), &["a"], &["a"]);
    let a = output(&m, "a");
    // A blocker that leaves the documents alone: a NIF edit, which only Review's Export writes. (A texture added by
    // file records its type in sdc.toml, which would make the list stale.)
    m.set_nif_review_rows(vec![nif_row(r"meshes\x.nif")]);
    assert!(!m.not_written_stale(), "guard: the documents are unchanged");
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    assert!(m.review.is_some() && m.export.running.is_none());
    m.close_review();
    m.set_nif_review_rows(vec![]);
    export_and_wait(&mut m);
    assert!(read(&a) == FOREIGN, "closing Review dropped the approval");
    assert_eq!(listed(&m), [(a, NotWrittenReason::Changed)]);
}

#[test]
fn overwrite_during_a_plan_runs_after_the_plan_lands() {
    let d = tempfile::tempdir().unwrap();
    let mut m = changed_after_export(d.path(), &["a"], &["a"]);
    let a = output(&m, "a");
    tick_all(&mut m);
    m.replan();
    assert!(m.full_plan_pending(), "guard: a plan is in flight");
    m.overwrite_not_written().unwrap();
    assert!(
        m.export.running.is_none() && m.export_queued(),
        "the overwrite waits for the plan"
    );
    idle(&mut m);
    assert!(is_dds(&a), "the queued overwrite kept its approval");
    assert!(m.export.not_written.is_empty(), "{:?}", listed(&m));
}

#[test]
fn a_clean_scoped_retry_writes_without_review() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a", "b"]);
    m.set_export_without_review(true);
    export_and_wait(&mut m);
    let (a, b) = (output(&m, "a"), output(&m, "b"));
    // `b` is Tessalith's and its source changed: any run that includes it writes it again.
    colour(&d.path().join("textures/g/b.png"), 200);
    m.replan();
    idle(&mut m);
    let b_before = read(&b);
    std::fs::write(&a, FOREIGN).unwrap();
    m.export_sets([key_of(&m, "g/a")].into(), "Export set g/a".into());
    assert!(
        m.review.is_none() && m.export.running.is_some(),
        "guard: the scoped export runs without Review"
    );
    idle(&mut m);
    assert_eq!(listed(&m), [(a.clone(), NotWrittenReason::Changed)]);
    assert_eq!(
        m.export.scope.as_ref().map(|s| s.label.as_str()),
        Some("Export set g/a")
    );
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    assert!(m.review.is_none(), "a clean retry opens no Review");
    assert!(m.export.running.is_some(), "the retry starts at once");
    assert_eq!(
        m.export_scope().map(|s| s.label.as_str()),
        Some("Export set g/a"),
        "the retry runs the same scope"
    );
    idle(&mut m);
    assert!(is_dds(&a), "the approved file in the scope is written");
    assert!(read(&b) == b_before, "the set outside the scope is not run");
    assert!(m.export.not_written.is_empty(), "{:?}", listed(&m));
    // Control: a whole-project run does write `b`, so the check above can tell a scoped retry from a whole one.
    export_and_wait(&mut m);
    assert!(
        read(&b) != b_before,
        "control: a run that includes b writes it"
    );
}

#[test]
fn another_export_click_drops_a_queued_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let mut m = changed_after_export(d.path(), &["a"], &["a"]);
    let a = output(&m, "a");
    tick_all(&mut m);
    let toasts = finished_toasts(&m).len();
    m.replan();
    m.overwrite_not_written().unwrap();
    assert!(m.export_queued(), "guard: the overwrite waits for the plan");
    // The header's Export while the overwrite waits: that click is the user's latest export, with no approval.
    m.header_export_clicked();
    idle(&mut m);
    assert_eq!(
        finished_toasts(&m).len(),
        toasts + 1,
        "guard: an export ran when the plan landed"
    );
    assert!(
        read(&a) == FOREIGN,
        "the header's Export dropped the approval"
    );
    assert_eq!(listed(&m), [(a, NotWrittenReason::Changed)]);
}

#[test]
fn a_dropped_queued_retry_leaves_no_intent() {
    let d = tempfile::tempdir().unwrap();
    let mut m = changed_after_export(d.path(), &["a"], &["a"]);
    let a = output(&m, "a");
    tick_all(&mut m);
    m.replan();
    m.overwrite_not_written().unwrap();
    assert!(m.export_queued(), "guard: the overwrite waits for the plan");
    // A dialog opens before the plan lands: the landing drops the queued export.
    m.dialog = Some(Dialog::Error("a question".into()));
    idle(&mut m);
    assert!(!m.export_queued() && m.export.running.is_none());
    assert!(
        m.status_line.starts_with("Export not started"),
        "{}",
        m.status_line
    );
    m.dialog = None;
    export_and_wait(&mut m);
    assert!(read(&a) == FOREIGN, "the dropped export's approval is gone");
    assert_eq!(listed(&m), [(a, NotWrittenReason::Changed)]);
}

#[test]
fn the_list_waits_for_the_nif_tail() {
    let d = tempfile::tempdir().unwrap();
    let mut m = changed_after_export(d.path(), &["a"], &["a"]);
    let toasts = finished_toasts(&m).len();
    m.set_nif_review_rows(vec![nif_row(r"meshes\x.nif")]);
    m.export_clicked();
    assert!(m.review.is_some(), "guard: NIF edits open Review");
    m.export_from_review();
    idle(&mut m);
    assert!(m.export.summary.is_some(), "{}", m.status_line);
    assert_eq!(
        finished_toasts(&m).len(),
        toasts,
        "no toast before the NIF edits"
    );
    assert!(m.export.not_written.is_empty() && m.export.revision_at_end.is_none());
    assert!(m.take_nif_export_due(), "guard: the NIF tail is due");
    m.nif_export_result(NifExportResult {
        written: 0,
        refused: vec![],
        error: None,
    });
    assert_eq!(finished_toasts(&m).len(), toasts + 1);
    assert_eq!(m.export.not_written.len(), 1, "{:?}", listed(&m));
    assert!(m.export.revision_at_end.is_some());
}

#[test]
fn an_unreadable_row_cannot_be_approved() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let path = output(&m, "a");
    m.export.not_written.push(NotWrittenRow {
        kind: RowKind::Dds,
        entry: NotWritten {
            path,
            reason: NotWrittenReason::Unreadable("in use".into()),
            disk_sha256: None,
            staged_left: None,
        },
        selected: true,
    });
    assert!(!m.export.not_written[0].approvable());
    assert_eq!(m.overwrite_not_written(), Err(NOTHING.to_string()));
    assert!(m.export.running.is_none() && !m.export_queued() && m.review.is_none());
}

/// FS-C19: Review opened by an overwrite previews what the approvals do: a file whose bytes are the approved ones is
/// written, an unrecorded one is written if its hash still matches, and one changed after the tick is not written.
#[test]
fn review_opened_by_an_overwrite_previews_the_approvals() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a", "b"]);
    export_and_wait(&mut m);
    add_ready_set(d.path(), "c");
    m.replan();
    idle(&mut m);
    let (a, b, c) = (output(&m, "a"), output(&m, "b"), output(&m, "c"));
    for p in [&a, &b, &c] {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, FOREIGN).unwrap();
    }
    export_and_wait(&mut m);
    assert_eq!(
        listed(&m),
        [
            (a.clone(), NotWrittenReason::Changed),
            (b.clone(), NotWrittenReason::Changed),
            (c.clone(), NotWrittenReason::Unrecorded),
        ]
    );
    tick_all(&mut m);
    std::fs::write(&b, b"edited after the tick").unwrap();
    // NIF edits send the export to Review and leave the documents alone.
    m.set_nif_review_rows(vec![nif_row(r"meshes\x.nif")]);
    assert!(!m.not_written_stale(), "guard: the documents are unchanged");
    m.overwrite_not_written().unwrap();
    assert!(m.review.is_some(), "guard: the NIF edit opens Review");
    idle(&mut m);
    m.expire_review_json();
    let w = m.review_writes();
    let shown = |p: &Path| -> PathBuf { p.components().collect() };
    let written: Vec<&PathBuf> = w.outputs.iter().map(|o| &o.path).collect();
    assert!(written.contains(&&shown(&a)), "{written:?}");
    assert!(written.contains(&&shown(&c)), "{written:?}");
    assert!(
        w.outputs.iter().any(|o| o.path == shown(&c) && o.marked),
        "the unread file's write waits for the hash check"
    );
    assert!(
        w.protected.contains(&shown(&b)),
        "changed since the tick: {:?}",
        w.protected
    );
    assert!(!written.contains(&&shown(&b)));
}
