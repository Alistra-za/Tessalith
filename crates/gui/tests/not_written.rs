//! Note LY (file safety, Task 10): the export's final not-written list, and Overwrite's intent, which reaches only the
//! export it starts and expires with it.
use crate::support;
use engine::publish::{sha256_hex, NotWritten, NotWrittenReason};
use sdc_gui::model::export::{result_line, NotWrittenRow, RowKind};
use sdc_gui::model::meshes::NifReviewRow;
use sdc_gui::model::{AppModel, Dialog, NifExportResult};
use std::path::{Path, PathBuf};
use std::time::Duration;
use support::idle_long;
use support::*;

const WAIT: Duration = Duration::from_secs(120);
/// Bytes another program wrote over an output Tessalith wrote.
pub const FOREIGN: &[u8] = b"not the DDS Tessalith wrote";
const STALE: &str = "The project changed since this export; export again to choose";
const NOTHING: &str = "Nothing that can be overwritten is selected.";

pub fn export_and_wait(m: &mut AppModel) -> engine::api::BatchSummary {
    m.export_clicked();
    assert!(m.export.running.is_some(), "{:?}", m.dialog);
    assert!(m.wait_idle(WAIT));
    m.export.summary.clone().unwrap()
}

/// The DDS the plan writes for `textures/g/{name}.png`.
pub fn output(m: &AppModel, name: &str) -> PathBuf {
    m.item(&format!("g/{name}.png"))
        .and_then(|i| i.job.as_ref())
        .unwrap_or_else(|| panic!("no job for g/{name}.png"))
        .output
        .clone()
}

pub fn read(p: &Path) -> Vec<u8> {
    std::fs::read(p).unwrap()
}

pub fn is_dds(p: &Path) -> bool {
    read(p).starts_with(b"DDS ")
}

pub fn listed(m: &AppModel) -> Vec<(PathBuf, NotWrittenReason)> {
    m.export
        .not_written
        .iter()
        .map(|r| (r.entry.path.clone(), r.entry.reason.clone()))
        .collect()
}

pub fn tick_all(m: &mut AppModel) {
    for r in &mut m.export.not_written {
        r.selected = true;
    }
}

pub fn finished_toasts(m: &AppModel) -> Vec<String> {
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

pub fn nif_row(path: &str) -> NifReviewRow {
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

pub fn key_of(m: &AppModel, id: &str) -> String {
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
        Err(NOTHING.to_string()),
        "the new export has found nothing yet"
    );
    idle_long(&mut m);
    assert!(is_dds(&a), "the approved file holds Tessalith's DDS");
    assert!(m.export.not_written.is_empty(), "{:?}", listed(&m));
}

/// Note PX53: the folder of the ticked file is a link to a folder of the project by now, where a texture of the same name
/// has the very bytes the approval is for. Catches an answer that reaches a source.
#[test]
fn an_approval_never_reaches_a_source_behind_a_link() {
    let d = tempfile::tempdir().unwrap();
    let mut m = changed_after_export(d.path(), &["a"], &["a"]);
    let source: PathBuf = d.path().join("textures/h/a.dds").components().collect();
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    std::fs::write(&source, FOREIGN).unwrap();
    m.replan();
    idle_long(&mut m);
    assert_eq!(m.export.not_written.len(), 1, "guard: {:?}", listed(&m));
    let g = output(&m, "a").parent().unwrap().to_path_buf();
    std::fs::rename(&g, d.path().join("moved")).unwrap();
    crate::command_check::dir_link(&g, source.parent().unwrap());
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    assert!(m.export.running.is_some());
    idle_long(&mut m);
    assert!(read(&source) == FOREIGN, "the source is as it was");
    assert_eq!(m.export.summary.as_ref().unwrap().failed, 1);
    let named = source.display().to_string();
    let said = |r: &&sdc_gui::model::export::Row| r.state.label().contains(&named);
    assert_eq!(
        m.export.rows.iter().filter(said).count(),
        1,
        "{:?}",
        m.export.rows
    );
}

/// Note PX53: the same for a borrowed copy, with a texture the plan on screen doesn't know: only the export finds it. Catches
/// a guard that goes by the window's list.
#[test]
fn a_copy_never_replaces_a_source_added_since_the_plan() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _, copy) = crate::pbr_export::vanilla_borrow(d.path());
    let other = m.root.as_ref().unwrap().join("other");
    std::fs::create_dir_all(&other).unwrap();
    let folder = copy.parent().unwrap();
    std::fs::create_dir_all(folder.parent().unwrap()).unwrap();
    crate::command_check::dir_link(folder, &other);
    let source = other.join(copy.file_name().unwrap());
    std::fs::write(&source, FOREIGN).unwrap();
    export_through(&mut m);
    idle_long(&mut m);
    tick_all(&mut m);
    if m.overwrite_not_written().is_ok() {
        if m.review.is_some() {
            m.export_from_review();
        }
        idle_long(&mut m);
    }
    assert!(read(&source) == FOREIGN, "the source is as it was");
    assert!(m.items.iter().all(|i| i.input != source), "guard");
    assert!(m.export.not_written.is_empty(), "{:?}", listed(&m));
    let failed = |f: &&engine::outcome::FileOutcome| {
        f.kind == engine::outcome::FileKind::Copy && f.state.is_failure()
    };
    let why = m
        .export
        .files
        .iter()
        .find(failed)
        .and_then(|f| f.why.clone());
    assert!(why.unwrap().contains("would overwrite the source"));
}

#[test]
fn a_file_changed_after_ticking_is_kept() {
    let d = tempfile::tempdir().unwrap();
    let mut m = changed_after_export(d.path(), &["a"], &["a"]);
    let a = output(&m, "a");
    tick_all(&mut m);
    std::fs::write(&a, b"edited after the tick").unwrap();
    m.overwrite_not_written().unwrap();
    idle_long(&mut m);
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
    idle_long(&mut m);
    assert!(m.not_written_stale());
    assert_eq!(m.overwrite_not_written(), Err(STALE.to_string()));
    assert!(m.export.running.is_none() && !m.export_queued() && m.review.is_none());
    assert!(read(&a) == FOREIGN, "the file is kept");
}

/// Note LY, FS-C31: a borrowed-slot copy edited after Tessalith wrote it is kept and listed as a `Copy` row, and its
/// Overwrite restores the owner's bytes. Catches a copy writer that only notes the kept file (no row to approve).
#[test]
fn an_edited_copy_is_a_row_and_overwritable() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, src, copy) = crate::pbr_export::vanilla_borrow(d.path());
    // The project writes JSON and copies, so the first Export may go through Review.
    export_through(&mut m);
    idle_long(&mut m);
    assert_eq!(read(&copy), read(&src), "guard: the first export copies");
    std::fs::write(&copy, b"edited by hand").unwrap();
    export_through(&mut m);
    idle_long(&mut m);
    assert_eq!(read(&copy), b"edited by hand", "the edit is kept");
    assert_eq!(listed(&m), [(copy.clone(), NotWrittenReason::Changed)]);
    assert_eq!(m.export.not_written[0].kind, RowKind::Copy);
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    if m.review.is_some() {
        m.export_from_review();
    }
    idle_long(&mut m);
    assert_eq!(read(&copy), read(&src), "the approved copy is the owner's");
    assert!(m.export.not_written.is_empty(), "{:?}", listed(&m));
}

/// FS-C51 (fs-t12 I2): an edited borrowed copy chosen for Overwrite is listed by Review as written (under "Also
/// updated"), as the export restores the owner's bytes. Catches a copy preview that consults only the record. With a
/// dangling symbolic link in the copy's place it is not listed (skipped where the account cannot make one).
#[test]
fn review_lists_an_approved_copy_and_not_a_linked_one() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _src, copy) = crate::pbr_export::vanilla_borrow(d.path());
    export_through(&mut m);
    idle_long(&mut m);
    std::fs::write(&copy, b"edited by hand").unwrap();
    export_through(&mut m);
    idle_long(&mut m);
    assert_eq!(listed(&m), [(copy.clone(), NotWrittenReason::Changed)]);
    let shown: PathBuf = copy.components().collect();
    let in_review = |m: &mut AppModel| {
        m.expire_review_json();
        m.review_writes()
            .also_updated
            .iter()
            .any(|w| w.path == shown)
    };
    // NIF edits send the export to Review and leave the documents alone.
    m.set_nif_review_rows(vec![nif_row(r"meshes\x.nif")]);
    assert!(!m.not_written_stale(), "guard: the documents are unchanged");
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    assert!(m.review.is_some() && m.export.running.is_none(), "guard");
    idle_long(&mut m);
    assert!(
        in_review(&mut m),
        "the approved copy is previewed as written"
    );
    // A dangling link where the copy was, under the same approval.
    std::fs::remove_file(&copy).unwrap();
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(d.path().join("nowhere.dds"), &copy);
    #[cfg(not(windows))]
    let made = std::os::unix::fs::symlink(d.path().join("nowhere.dds"), &copy);
    if let Err(e) = made {
        assert!(
            cfg!(windows) && e.raw_os_error() == Some(1314),
            "cannot create symbolic link: {e}"
        );
        eprintln!("skipped: missing privilege to create a symbolic link ({e})");
        return;
    }
    assert!(!in_review(&mut m), "a dangling link is not written");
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
    idle_long(&mut m);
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
    idle_long(&mut m);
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
    idle_long(&mut m);
    let b_before = read(&b);
    std::fs::write(&a, FOREIGN).unwrap();
    m.export_sets([key_of(&m, "g/a")].into(), "Export set g/a".into());
    assert!(
        m.review.is_none() && m.export.running.is_some(),
        "guard: the scoped export runs without Review"
    );
    idle_long(&mut m);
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
    idle_long(&mut m);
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
    // The header's Export while the overwrite waits: that click is the user's latest export, with no approval. It
    // cancels the queued overwrite and opens its own Review (review r1, Task 10: the queued click never runs).
    m.header_export_clicked();
    idle_long(&mut m);
    assert_eq!(
        finished_toasts(&m).len(),
        toasts,
        "the queued overwrite did not run when the plan landed"
    );
    assert!(m.review.is_some(), "guard: the header's Review is open");
    m.export_from_review();
    idle_long(&mut m);
    assert_eq!(
        finished_toasts(&m).len(),
        toasts + 1,
        "guard: the header's export ran from its Review"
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
    idle_long(&mut m);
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
    idle_long(&mut m);
    assert!(m.export.summary.is_some(), "{}", m.status_line);
    assert_eq!(
        finished_toasts(&m).len(),
        toasts,
        "no toast before the NIF edits"
    );
    assert_eq!(m.export.not_written.len(), 1, "listed since the engine run");
    assert!(m.export.revision_at_end.is_none(), "but not final");
    assert!(m.take_nif_export_due(), "guard: the NIF tail is due");
    m.nif_export_result(NifExportResult {
        written: 0,
        refused: vec![],
        written_paths: vec![],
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
    idle_long(&mut m);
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
    idle_long(&mut m);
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

/// `changed_after_export` with `names` and `a` changed, a NIF edit that sends the export to Review and leaves the
/// documents alone, every row ticked, and Overwrite pressed: Review is open with the approval of `a`.
fn overwrite_in_review(dir: &Path, names: &[&str]) -> AppModel {
    let mut m = changed_after_export(dir, names, &["a"]);
    m.set_nif_review_rows(vec![nif_row(r"meshes\x.nif")]);
    assert!(!m.not_written_stale(), "guard: the documents are unchanged");
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    assert!(m.review.is_some() && m.export.running.is_none());
    m
}

/// Review's preview after the model settled: whether `p` is listed as written.
pub fn previewed_written(m: &mut AppModel, p: &Path) -> bool {
    idle_long(m);
    m.expire_review_json();
    let shown: PathBuf = p.components().collect();
    m.review_writes().outputs.iter().any(|o| o.path == shown)
}

/// Ends the NIF tail Review's Export queued, so the export's not-written list is made.
fn end_nif_tail(m: &mut AppModel) {
    assert!(m.take_nif_export_due(), "guard: Review's Export ran");
    m.nif_export_result(NifExportResult::default());
}

/// Review r1 (Task 10): Review's Export carries the approval; a dialog that drops that click drops it, so the next
/// Review Export, with no new Overwrite, writes nothing over the foreign file.
#[test]
fn a_dropped_review_export_leaves_no_approval() {
    let d = tempfile::tempdir().unwrap();
    let mut m = overwrite_in_review(d.path(), &["a"]);
    let a = output(&m, "a");
    assert!(
        previewed_written(&mut m, &a),
        "guard: Review previews the approval"
    );
    // Note NW8: Review's Export queues only behind a scan-finished read.
    let _read = scan_read_pending(&mut m);
    m.export_from_review();
    assert!(
        m.export_queued(),
        "guard: Review's Export waits for the read"
    );
    m.dialog = Some(Dialog::Error("a question".into()));
    idle_long(&mut m);
    assert!(m.export.running.is_none() && !m.export_queued());
    assert!(
        m.status_line.starts_with("Export not started"),
        "guard: the click was dropped: {}",
        m.status_line
    );
    m.dialog = None;
    assert!(m.review.is_some(), "guard: Review stays open");
    assert!(
        !previewed_written(&mut m, &a),
        "the preview no longer shows the dropped approval"
    );
    m.export_from_review();
    assert!(m.export.running.is_some(), "guard: the second Export runs");
    idle_long(&mut m);
    assert!(read(&a) == FOREIGN, "the dropped click's approval is gone");
    end_nif_tail(&mut m);
    assert_eq!(listed(&m), [(a, NotWrittenReason::Changed)]);
}

/// FS-C30 (T910 review): Review's Export queued behind a scan-finished read (Note NW8: never behind a plan) does not
/// survive another Export click, even with the scope unchanged: it never runs, so neither it nor its approval writes
/// anything.
#[test]
fn another_export_click_cancels_a_pressed_review_export() {
    let d = tempfile::tempdir().unwrap();
    let mut m = overwrite_in_review(d.path(), &["a"]);
    let a = output(&m, "a");
    let _read = scan_read_pending(&mut m);
    m.export_from_review();
    assert!(
        m.export_queued(),
        "guard: Review's Export waits for the read"
    );
    m.header_export_clicked();
    m.export.summary = None;
    idle_long(&mut m);
    assert!(
        m.export.summary.is_none() && m.export.running.is_none(),
        "Review's queued Export was cancelled"
    );
    assert!(read(&a) == FOREIGN, "the file is kept");
}

/// FS-C30 (T910 review): Review's Export takes the approval as it is pressed, so a dialog that opens before the
/// deferred handler runs drops the press with its approval: after the dialog is dismissed, another Export with no new
/// Overwrite keeps the foreign file.
#[test]
fn a_press_a_dialog_drops_carries_no_approval() {
    let d = tempfile::tempdir().unwrap();
    let mut m = overwrite_in_review(d.path(), &["a"]);
    let a = output(&m, "a");
    assert!(
        previewed_written(&mut m, &a),
        "guard: Review previews the approval"
    );
    m.dialog = Some(Dialog::Error("a question".into()));
    m.export_from_review();
    assert!(m.export.running.is_none() && !m.export_queued());
    m.dialog = None;
    assert!(m.review.is_some(), "guard: Review stays open");
    assert!(
        !previewed_written(&mut m, &a),
        "the preview no longer shows the dropped approval"
    );
    m.export_from_review();
    assert!(m.export.running.is_some(), "guard: the second Export runs");
    idle_long(&mut m);
    assert!(read(&a) == FOREIGN, "the dropped press's approval is gone");
    end_nif_tail(&mut m);
    assert_eq!(listed(&m), [(a, NotWrittenReason::Changed)]);
}

/// FS-C33 (T11 r1 review): any Review press cancels a queued continuation. An approved Review Export waits for a
/// scan-finished read; a second Review press that a dialog drops still cancels it, so once the dialog is dismissed and
/// the read lands, nothing runs and the foreign file is kept.
#[test]
fn a_dropped_second_review_press_cancels_the_queued_one() {
    let d = tempfile::tempdir().unwrap();
    let mut m = overwrite_in_review(d.path(), &["a"]);
    let a = output(&m, "a");
    let dbdir = tempfile::tempdir().unwrap();
    let db = dbdir.path().join("scan.db");
    drop(modscan::store::Store::open(&db).unwrap());
    m.scan_db = Some(db);
    m.refresh_mesh_votes(false);
    assert!(m.votes_pending(), "guard: a scan-finished read is pending");
    m.export_from_review();
    assert!(
        m.export_queued() && m.export.running.is_none(),
        "guard: Review's Export waits for the read"
    );
    m.dialog = Some(Dialog::Error("a question".into()));
    m.export_from_review();
    m.dialog = None;
    // The summary of the export before Overwrite.
    m.export.summary = None;
    idle_long(&mut m);
    assert!(
        m.export.running.is_none() && m.export.summary.is_none(),
        "the first press ran after the second was dropped"
    );
    assert!(read(&a) == FOREIGN, "the file is kept");
}

/// FS-C33 (T11 r1 review, controller answer): a Review press also drops the approval a queued plain export carries.
/// Overwrite queues an approved export behind a scan-finished read; a Review press that a dialog drops still ends it,
/// so once the dialog is dismissed and the read lands, nothing runs (Note RD7: a void approval leaves no ordinary
/// export) and the foreign file is kept and listed. Catches a press that clears only the continuation, and one that
/// takes the approval and leaves its export waiting.
#[test]
fn a_dropped_review_press_drops_a_queued_plain_export_approval() {
    let d = tempfile::tempdir().unwrap();
    let mut m = changed_after_export(d.path(), &["a"], &["a"]);
    let a = output(&m, "a");
    let dbdir = tempfile::tempdir().unwrap();
    let db = dbdir.path().join("scan.db");
    drop(modscan::store::Store::open(&db).unwrap());
    m.scan_db = Some(db);
    m.refresh_mesh_votes(false);
    assert!(m.votes_pending(), "guard: a scan-finished read is pending");
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    assert!(
        m.export.running.is_none() && m.export_queued(),
        "guard: the approved export waits for the read"
    );
    let starts = m.drawer_epoch;
    m.dialog = Some(Dialog::Error("a question".into()));
    m.export_from_review();
    m.dialog = None;
    idle_long(&mut m);
    assert!(read(&a) == FOREIGN, "the queued export kept the approval");
    assert_eq!(m.drawer_epoch, starts, "an ordinary export ran");
    assert_eq!(listed(&m), [(a, NotWrittenReason::Changed)]);
}

/// Review r1 (Task 10): an overwrite queued behind a plan is cancelled by a newer Export set click, so it never runs
/// under the newer scope before the user confirms that click's Review.
#[test]
fn a_newer_export_set_click_cancels_a_queued_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let mut m = changed_after_export(d.path(), &["a", "b"], &["a"]);
    let (a, b) = (output(&m, "a"), output(&m, "b"));
    // `b` is Tessalith's and its source changed: any run that includes it writes it again.
    colour(&d.path().join("textures/g/b.png"), 200);
    let b_before = read(&b);
    tick_all(&mut m);
    m.replan();
    m.overwrite_not_written().unwrap();
    assert!(m.export_queued(), "guard: the overwrite waits for the plan");
    m.export_sets([key_of(&m, "g/b")].into(), "Export set g/b".into());
    assert!(
        m.review.is_some(),
        "guard: the scoped click opens its Review"
    );
    idle_long(&mut m);
    assert!(
        m.export.running.is_none() && m.review.is_some(),
        "nothing runs before the newer Review is confirmed"
    );
    assert!(
        read(&b) == b_before,
        "the set is not written before its Review"
    );
    m.export_from_review();
    idle_long(&mut m);
    assert!(
        read(&b) != b_before,
        "control: Review's Export writes the set"
    );
    assert!(read(&a) == FOREIGN, "the set outside the scope is kept");
}

/// Review r1 (Task 10): another Export click removes the approval an open Review holds, and Review's preview stops
/// showing it as written.
#[test]
fn a_dropped_approval_leaves_reviews_preview() {
    let d = tempfile::tempdir().unwrap();
    let mut m = overwrite_in_review(d.path(), &["a"]);
    let a = output(&m, "a");
    assert!(
        previewed_written(&mut m, &a),
        "guard: Review previews the approval"
    );
    // The header's Export pressed while a dialog is open: dropped, but it still drops the approval.
    m.dialog = Some(Dialog::Error("a question".into()));
    m.header_export_clicked();
    m.dialog = None;
    assert!(m.review.is_some(), "guard: Review stays open");
    assert!(
        !previewed_written(&mut m, &a),
        "the preview no longer shows the dropped approval"
    );
}

/// Review r1 minor (Task 10): Review's Export with an unchanged project writes the approved file; after a document
/// edit it carries no approval and the file is kept.
#[test]
fn a_review_retry_writes_unless_the_project_changed() {
    let d = tempfile::tempdir().unwrap();
    let mut m = overwrite_in_review(d.path(), &["a"]);
    let a = output(&m, "a");
    m.export_from_review();
    idle_long(&mut m);
    assert!(is_dds(&a), "the approved file is written");

    let d = tempfile::tempdir().unwrap();
    let mut m = overwrite_in_review(d.path(), &["a"]);
    let a = output(&m, "a");
    m.set_field("g/a.png", "header", serde_json::json!("dx10"));
    idle_long(&mut m);
    assert!(m.review.is_some(), "guard: Review stays open");
    m.export_from_review();
    assert!(m.export.running.is_some(), "guard: the export runs");
    idle_long(&mut m);
    assert!(read(&a) == FOREIGN, "the edit made the approval void");
    end_nif_tail(&mut m);
    assert_eq!(listed(&m), [(a, NotWrittenReason::Changed)]);
}

/// Bytes another program wrote over a JSON Tessalith wrote.
const FOREIGN_JSON: &str = "{ \"edited\": \"elsewhere\" }\n";

/// Through Review when the export opens it, then settled.
fn export_through_and_wait(m: &mut AppModel) {
    idle_long(m);
    export_through(m);
    idle_long(m);
    assert!(m.export.summary.is_some(), "{:?}", m.review_gate());
}

/// A PBR project with one CS PBR texture set, exported, then `FOREIGN_JSON` written over its JSON and exported
/// again; returns the JSON's path.
fn cs_pbr_json_changed_after_export(dir: &Path) -> (AppModel, PathBuf) {
    use sdc_gui::model::cs_pbr::Kind;
    let mut m = pbr_opened_plain(dir);
    m.add_cs_block("landscape/rock01", Kind::Txst);
    m.set_cs_edids("landscape/rock01", Kind::Txst, &["LandscapeRock01".into()]);
    export_through_and_wait(&mut m);
    let f = m
        .export_root()
        .join("PBRTextureSets")
        .join("LandscapeRock01.json");
    assert!(f.is_file(), "{:?}", m.export.notes);
    std::fs::write(&f, FOREIGN_JSON).unwrap();
    export_through_and_wait(&mut m);
    (m, f)
}

/// Note LY: a CS PBR JSON edited outside Tessalith is a not-written row, and Overwrite writes it and records the hash
/// of what it wrote.
#[test]
fn an_edited_cs_pbr_json_is_listed_and_overwritable() {
    use sdc_gui::model::review::JsonKind;
    let d = tempfile::tempdir().unwrap();
    let (mut m, f) = cs_pbr_json_changed_after_export(d.path());
    assert_eq!(listed(&m), [(f.clone(), NotWrittenReason::Changed)]);
    let row = &m.export.not_written[0];
    assert_eq!(
        row.kind,
        RowKind::Json {
            kind: JsonKind::CsPbr
        }
    );
    assert_eq!(
        row.entry.disk_sha256.as_deref(),
        Some(sha256_hex(FOREIGN_JSON.as_bytes()).as_str())
    );
    assert_eq!(read(&f), FOREIGN_JSON.as_bytes(), "the file is kept");
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    if m.review.is_some() {
        m.export_from_review();
    }
    idle_long(&mut m);
    let now = read(&f);
    assert_ne!(now, FOREIGN_JSON.as_bytes(), "the approved file is written");
    let key = sdc_gui::model::history::record_key(&f);
    let shas = m.sets_doc.as_ref().unwrap().cs_pbr_shas();
    assert_eq!(shas.get(&key), Some(&sha256_hex(&now)));
    assert!(m.export.not_written.is_empty(), "{:?}", listed(&m));
}

/// Review r3 I3: the toast is made after the JSON finishers, so it counts a refusal made after the engine finished.
#[test]
fn the_toast_counts_a_refusal_made_after_the_engine_finished() {
    let d = tempfile::tempdir().unwrap();
    let (m, f) = cs_pbr_json_changed_after_export(d.path());
    assert_eq!(
        listed(&m),
        [(f, NotWrittenReason::Changed)],
        "the only refusal"
    );
    let last = m.messages.entries().last().map(|e| e.text.clone());
    assert!(
        last.as_deref()
            .is_some_and(|t| t.starts_with("Export finished:") && t.contains("1 not written")),
        "{last:?}"
    );
}

/// Spec C1: a project from before per-name PGPatcher records has one legacy hash with no path. It proves nothing about
/// the JSON's own path, so a foreign file there whose bytes happen to hash to it is kept and listed.
#[test]
fn a_legacy_single_hash_is_not_a_claim() {
    use sdc_gui::model::review::JsonKind;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    let p = pgp_json_path(&m);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    // The legacy hash is that of a JSON at another name.
    std::fs::write(p.with_file_name("older name.json"), FOREIGN_JSON).unwrap();
    std::fs::write(&p, FOREIGN_JSON).unwrap();
    let doc = m.sets_doc.as_mut().unwrap();
    doc.set_last_json_sha256(&sha256_hex(FOREIGN_JSON.as_bytes()))
        .unwrap();
    assert!(doc.pgp_json_shas().is_empty(), "guard: no per-name record");
    idle_long(&mut m);
    export_through(&mut m);
    idle_long(&mut m);
    assert!(m.export.summary.is_some(), "{:?}", m.review_gate());
    assert_eq!(listed(&m), [(p.clone(), NotWrittenReason::Unrecorded)]);
    assert_eq!(
        m.export.not_written[0].kind,
        RowKind::Json {
            kind: JsonKind::PgPatcher
        }
    );
    assert_eq!(read(&p), FOREIGN_JSON.as_bytes(), "the file is kept");
}

/// FS-C31 (T11 r1 Critical): the PGPatcher JSON's record for the export folder `σ` never grants the JSON in the export
/// folder `ς`, a separate folder on NTFS with the same fold. A foreign file there holding the first export's bytes is
/// kept and listed when a changed export goes to `ς`.
#[test]
fn a_pgpatcher_record_never_grants_the_json_of_a_fold_twin_folder() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    let (sigma, final_sigma) = (d.path().join("\u{3c3}"), d.path().join("\u{3c2}"));
    std::fs::create_dir(&sigma).unwrap();
    if final_sigma.exists() {
        eprintln!("skipped: this volume folds the two sigmas into one folder");
        return;
    }
    let mut m = pbr_opened_plain(d.path());
    choose_export(&mut m, sigma);
    export_through_and_wait(&mut m);
    let first = pgp_json_path(&m);
    let bytes = read(&first);
    choose_export(&mut m, final_sigma);
    let second = pgp_json_path(&m);
    assert_ne!(first, second, "guard");
    std::fs::create_dir_all(second.parent().unwrap()).unwrap();
    std::fs::write(&second, &bytes).unwrap();
    m.set_json_value("landscape/rock01", "specular_level", Some(json!(0.07)));
    idle_long(&mut m);
    export_through(&mut m);
    idle_long(&mut m);
    assert!(m.export.summary.is_some(), "{:?}", m.review_gate());
    assert_eq!(read(&second), bytes, "the foreign file is kept");
    assert!(
        listed(&m).contains(&(second.clone(), NotWrittenReason::Unrecorded)),
        "{:?}",
        listed(&m)
    );
}

/// FS-C35 (T11 r1 review; Task 11b): Review's preview and the export grant the PGPatcher JSON by one rule, the
/// drawer's approval alone (spec C9: Review asks nothing). An approval of `A` neither previews nor writes once the
/// file holds `B`, nor once it holds the recorded text `R` again; the next export's row shows `R`, and its approval
/// previews the JSON as written and writes it. Catches a preview and a finisher that decide by different rules, either
/// way round, and a preview that falls back to the record after a stale approval (the finisher keeps `R`).
#[test]
fn review_and_the_export_grant_the_pgpatcher_json_alike() {
    use serde_json::json;
    const B: &str = "{ \"edited\": \"again\" }\n";
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    export_through_and_wait(&mut m);
    let p = pgp_json_path(&m);
    let recorded = read(&p);
    // Tessalith's next text differs from R, so R is never adopted as equal bytes. Before the export that makes the
    // list, which a later edit would make stale (FS-C26).
    m.set_json_value("landscape/rock01", "specular_level", Some(json!(0.06)));
    idle_long(&mut m);
    std::fs::write(&p, FOREIGN_JSON).unwrap();
    export_through_and_wait(&mut m);
    assert_eq!(
        listed(&m),
        [(p.clone(), NotWrittenReason::Changed)],
        "guard"
    );
    // NIF edits send the export to Review and leave the documents alone.
    m.set_nif_review_rows(vec![nif_row(r"meshes\x.nif")]);
    // Stale: the file changed after the tick, to B, then (approved as B) back to the recorded text R.
    for (now, what) in [(B.as_bytes(), "B"), (recorded.as_slice(), "R")] {
        tick_all(&mut m);
        m.overwrite_not_written().unwrap();
        assert!(m.review.is_some() && m.export.running.is_none(), "guard");
        std::fs::write(&p, now).unwrap();
        let previewed = previewed_written(&mut m, &p);
        m.export.summary = None;
        m.export_from_review();
        idle_long(&mut m);
        assert!(m.export.summary.is_some(), "{:?}", m.review_gate());
        end_nif_tail(&mut m);
        let written = read(&p) != now;
        assert_eq!(
            (previewed, written),
            (false, false),
            "(previewed, written): the stale approval grants {what} in neither"
        );
        assert_eq!(
            listed(&m),
            [(p.clone(), NotWrittenReason::ChangedSinceApproved)]
        );
    }
    // Fresh: the row now shows R.
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    assert!(m.review.is_some() && m.export.running.is_none(), "guard");
    let previewed = previewed_written(&mut m, &p);
    m.export.summary = None;
    m.export_from_review();
    idle_long(&mut m);
    assert!(m.export.summary.is_some(), "{:?}", m.review_gate());
    let written = read(&p) != recorded;
    assert_eq!(
        (previewed, written),
        (true, true),
        "(previewed, written): the approval of R grants in both"
    );
}

/// FS-C27 (T11 review): Review's preview does not read the legacy single hash as ownership either. A foreign JSON
/// whose bytes hash to it, with no per-name record, is shown as not Tessalith's and is not listed as written, as the
/// export keeps it.
#[test]
fn review_does_not_read_the_legacy_single_hash_as_ownership() {
    use sdc_gui::model::review::{DiskState, JsonKind};
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    let p = pgp_json_path(&m);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, FOREIGN_JSON).unwrap();
    let doc = m.sets_doc.as_mut().unwrap();
    doc.set_last_json_sha256(&sha256_hex(FOREIGN_JSON.as_bytes()))
        .unwrap();
    assert!(doc.pgp_json_shas().is_empty(), "guard: no per-name record");
    idle_long(&mut m);
    m.open_review();
    assert!(m.review.is_some(), "guard: Review is open");
    idle_long(&mut m);
    m.expire_review_json();
    let line = m
        .review_json()
        .into_iter()
        .find(|l| l.kind == JsonKind::PgPatcher)
        .expect("the PGPatcher line");
    assert_eq!(line.state, DiskState::Edited, "not Tessalith's file");
    assert!(!previewed_written(&mut m, &p), "the export keeps the file");
}

/// Note LY9: with the drawer's Overwrite approved, Review's JSON line is marked approved for the bytes the row showed.
/// Control: the file edited again after the approval reads as kept, as the export keeps it.
#[test]
fn review_marks_an_approved_edited_json_and_not_one_edited_again() {
    use sdc_gui::model::review::{DiskState, JsonKind};
    use serde_json::json;
    const B: &str = "{ \"edited\": \"again\" }\n";
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    export_through_and_wait(&mut m);
    let p = pgp_json_path(&m);
    m.set_json_value("landscape/rock01", "specular_level", Some(json!(0.06)));
    idle_long(&mut m);
    std::fs::write(&p, FOREIGN_JSON).unwrap();
    export_through_and_wait(&mut m);
    assert_eq!(
        listed(&m),
        [(p.clone(), NotWrittenReason::Changed)],
        "guard"
    );
    let line = |m: &mut AppModel, expire: bool| {
        idle_long(m);
        if expire {
            m.expire_review_json();
        }
        m.review_json()
            .into_iter()
            .find(|l| l.kind == JsonKind::PgPatcher)
            .expect("the PGPatcher line")
    };
    m.set_nif_review_rows(vec![nif_row(r"meshes\x.nif")]);
    m.open_review();
    let unapproved = line(&mut m, true);
    assert_eq!(
        (unapproved.state, unapproved.approved),
        (DiskState::Edited, false)
    );
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    assert!(m.review.is_some(), "guard");
    // No expiry: opening Review with the approval must drop the lines cached without it.
    let approved = line(&mut m, false);
    assert_eq!(
        (approved.state, approved.approved),
        (DiskState::Edited, true)
    );
    std::fs::write(&p, B).unwrap();
    let again = line(&mut m, true);
    assert_eq!((again.state, again.approved), (DiskState::Edited, false));
}

/// Spec C9 (P2, Task 11b): an edited PGPatcher JSON is no Review blocker. The export writes the textures and lists the
/// JSON like any JSON: kept, `Changed`, with the hash seen there. Catches an edited JSON still sending the export to
/// Review.
#[test]
fn an_edited_pgpatcher_json_exports_without_review() {
    use sdc_gui::model::review::JsonKind;
    let d = tempfile::tempdir().unwrap();
    let (mut m, p) = pbr_with_edited_json(d.path());
    let edited = read(&p);
    // A texture for this export to write: its output is gone.
    let dds = m
        .item("landscape/rock01.png")
        .and_then(|i| i.job.as_ref())
        .expect("rock01's job")
        .output
        .clone();
    std::fs::remove_file(&dds).unwrap();
    m.export_clicked();
    assert!(m.review.is_none(), "an edited PGPatcher JSON opened Review");
    assert!(m.export.running.is_some(), "{:?}", m.status_line);
    idle_long(&mut m);
    assert!(is_dds(&dds), "the texture is written");
    assert_eq!(read(&p), edited, "the JSON is kept");
    assert_eq!(listed(&m), [(p.clone(), NotWrittenReason::Changed)]);
    let row = &m.export.not_written[0];
    assert_eq!(
        row.kind,
        RowKind::Json {
            kind: JsonKind::PgPatcher
        }
    );
    assert_eq!(
        row.entry.disk_sha256.as_deref(),
        Some(sha256_hex(&edited).as_str())
    );
}

/// Spec C9: the drawer's Overwrite is the edited PGPatcher JSON's only overwrite. Ticked and overwritten, it is written
/// with no Review, and its per-path record is the hash of what was written. Catches an Overwrite that still waits for
/// Review's question, or an overwrite that keeps the first export's record or records another hash.
#[test]
fn an_edited_pgpatcher_json_is_a_row_and_overwritable() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    let (mut m, p) = pbr_clean_exported(d.path());
    // Tessalith's next text differs from the first export's, so the overwrite must record a new hash. Before the export
    // that makes the list, which a later edit would make stale (FS-C26).
    m.set_json_value("landscape/rock01", "specular_level", Some(json!(0.06)));
    idle_long(&mut m);
    std::fs::write(&p, FOREIGN_JSON).unwrap();
    let edited = read(&p);
    m.export_clicked();
    assert!(m.review.is_none(), "an edited PGPatcher JSON opened Review");
    idle_long(&mut m);
    assert_eq!(
        listed(&m),
        [(p.clone(), NotWrittenReason::Changed)],
        "guard"
    );
    let key = sdc_gui::model::history::record_key(&p);
    let before = m
        .sets_doc
        .as_ref()
        .unwrap()
        .pgp_json_shas()
        .get(&key)
        .cloned();
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    assert!(m.review.is_none(), "Overwrite opened Review");
    idle_long(&mut m);
    let now = read(&p);
    assert_ne!(now, edited, "the approved JSON is written");
    assert!(
        String::from_utf8_lossy(&now).contains("rock01"),
        "Tessalith's text: {}",
        String::from_utf8_lossy(&now)
    );
    assert_ne!(
        before.as_ref(),
        Some(&sha256_hex(&now)),
        "guard: the first export recorded other text"
    );
    let shas = m.sets_doc.as_ref().unwrap().pgp_json_shas();
    assert_eq!(shas.get(&key), Some(&sha256_hex(&now)));
    assert!(m.export.not_written.is_empty(), "{:?}", listed(&m));
}

/// Review r3 I3 (moved here with the question, Task 11b): an approval binds the hash its row showed. The row is ticked;
/// before the overwrite starts, the file goes back to the text Tessalith recorded there (R). The approval alone decides,
/// so the record cannot authorize the replace: the file keeps R and the row says `ChangedSinceApproved`. Catches a stale
/// approval dropped before `publish`, leaving the record to authorize the replace.
#[test]
fn a_pgpatcher_json_changed_after_ticking_is_kept() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    let (mut m, p) = pbr_clean_exported(d.path());
    let recorded = read(&p);
    // Tessalith's next text differs from R, so R is never adopted as equal bytes (FS-C1). Before the export that makes
    // the list, which a later edit would make stale (FS-C26).
    m.set_json_value("landscape/rock01", "specular_level", Some(json!(0.06)));
    idle_long(&mut m);
    std::fs::write(&p, FOREIGN_JSON).unwrap();
    m.export_clicked();
    assert!(m.review.is_none(), "an edited PGPatcher JSON opened Review");
    idle_long(&mut m);
    assert_eq!(
        listed(&m),
        [(p.clone(), NotWrittenReason::Changed)],
        "guard"
    );
    tick_all(&mut m);
    std::fs::write(&p, &recorded).unwrap();
    m.overwrite_not_written().unwrap();
    idle_long(&mut m);
    assert!(m.export.summary.is_some(), "{:?}", m.status_line);
    assert_eq!(read(&p), recorded, "the file keeps R");
    assert_eq!(listed(&m), [(p, NotWrittenReason::ChangedSinceApproved)]);
}

/// Review I4 (moved here with the question, Task 11b): the PGPatcher JSON edited during the approved overwrite, after
/// staging and before the swap, is kept, and its row says `ChangedDuringExport`.
#[test]
fn a_pgpatcher_json_edited_during_the_overwrite_is_kept() {
    const DURING: &str = "{ \"edited\": \"during\" }\n";
    let d = tempfile::tempdir().unwrap();
    let (mut m, p) = pbr_with_edited_json(d.path());
    m.export_clicked();
    assert!(m.review.is_none(), "an edited PGPatcher JSON opened Review");
    idle_long(&mut m);
    assert_eq!(
        listed(&m),
        [(p.clone(), NotWrittenReason::Changed)],
        "guard"
    );
    tick_all(&mut m);
    let q = p.clone();
    let _hook = engine::publish::on_before_swap(&p, move || std::fs::write(&q, DURING).unwrap());
    m.overwrite_not_written().unwrap();
    idle_long(&mut m);
    assert_eq!(read(&p), DURING.as_bytes(), "the edit stays");
    assert_eq!(listed(&m), [(p, NotWrittenReason::ChangedDuringExport)]);
}

/// `pbr_with_edited_json` exported once (the JSON kept and listed `Changed`) and its row ticked; returns the model, the
/// JSON's path and its edited bytes.
fn edited_pgpatcher_json_ticked(dir: &Path) -> (AppModel, PathBuf, Vec<u8>) {
    let (mut m, p) = pbr_with_edited_json(dir);
    let edited = read(&p);
    m.export_clicked();
    assert!(m.review.is_none(), "guard: no Review");
    idle_long(&mut m);
    assert_eq!(
        listed(&m),
        [(p.clone(), NotWrittenReason::Changed)],
        "guard"
    );
    tick_all(&mut m);
    (m, p, edited)
}

/// FS-C44 (T11b review I1): a reload while the drawer's overwrite runs revokes that export's approvals, so its
/// PGPatcher finisher grants by record only: the edited JSON keeps its bytes and is listed `Changed`. Catches a reload
/// that clears only the queued intent, leaving the running export's approval to replace the file.
#[test]
fn a_reload_during_the_overwrite_revokes_its_approval() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, p, edited) = edited_pgpatcher_json_ticked(d.path());
    m.overwrite_not_written().unwrap();
    assert!(m.export.running.is_some(), "guard: the overwrite runs");
    // The finishers run when the model takes the engine's result, so this reload comes before them.
    m.reload_documents();
    idle_long(&mut m);
    let summary = m.export.summary.as_ref().expect("the export finished");
    assert!(
        summary.cancelled.is_empty(),
        "guard: {:?}",
        summary.cancelled
    );
    assert_eq!(read(&p), edited, "the edited JSON is kept");
    assert_eq!(listed(&m), [(p, NotWrittenReason::Changed)]);
}

/// Note SH5: a hand edit of `sdc.toml` taken at the return to the window, and **Reload from disk** for either file,
/// revoke the running export's approvals too: the JSON it holds was made from the text before.
#[test]
fn a_hand_edit_taken_during_the_overwrite_revokes_its_approval() {
    use sdc_gui::model::DocKind;
    for how in [None, Some(DocKind::SdcToml), Some(DocKind::Project)] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, p, edited) = edited_pgpatcher_json_ticked(d.path());
        m.overwrite_not_written().unwrap();
        assert!(m.export.running.is_some(), "guard: the overwrite runs");
        let toml = m.project.as_ref().unwrap().path().to_path_buf();
        let text = std::fs::read_to_string(&toml).unwrap();
        std::fs::write(&toml, format!("# by hand\n{text}")).unwrap();
        match how {
            None => {
                m.check_sources();
            }
            Some(which) => m.resolve_external_change(which, false),
        }
        idle_long(&mut m);
        assert!(m.export.summary.is_some(), "guard: the export finished");
        assert_eq!(read(&p), edited, "{how:?}: the edited JSON is kept");
        assert_eq!(listed(&m), [(p, NotWrittenReason::Changed)], "{how:?}");
    }
}

/// FS-C43 (Task 11b): a reload drops an overwrite that has not started yet, whether it waits for a plan or is held by
/// Review, so the next export keeps the edited JSON and lists it. Catches a reload that leaves the queued intent, or
/// Review's, for the next export.
#[test]
fn a_reload_drops_an_overwrite_that_has_not_started() {
    for held_by_review in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (mut m, p, edited) = edited_pgpatcher_json_ticked(d.path());
        if held_by_review {
            // NIF edits send the export to Review and leave the documents alone.
            m.set_nif_review_rows(vec![nif_row(r"meshes\x.nif")]);
            m.overwrite_not_written().unwrap();
            assert!(m.review.is_some() && m.export.running.is_none(), "guard");
        } else {
            m.replan();
            assert!(m.full_plan_pending(), "guard: a plan is in flight");
            m.overwrite_not_written().unwrap();
            assert!(m.export.running.is_none() && m.export_queued(), "guard");
        }
        m.reload_documents();
        idle_long(&mut m);
        assert!(m.export.running.is_none() && m.review.is_none(), "guard");
        m.export.summary = None;
        export_through(&mut m);
        idle_long(&mut m);
        assert!(m.export.summary.is_some(), "{:?}", m.review_gate());
        if held_by_review {
            end_nif_tail(&mut m);
        }
        assert_eq!(read(&p), edited, "held by Review: {held_by_review}");
        assert_eq!(listed(&m), [(p, NotWrittenReason::Changed)]);
    }
}

/// FS-C45 (T11b review I2): Review's PGPatcher preview asks the destination itself whether it is a link, as `publish`
/// does. The approved edited bytes `A` are moved behind a symbolic link at the JSON's path, and Tessalith's text
/// differs from `A`. Review previews the JSON as not written, and the export keeps the link and lists it as `Link`.
/// Catches a preview that follows the link and grants on its target's approved hash.
#[cfg(windows)]
#[test]
fn review_previews_a_linked_pgpatcher_json_as_not_written() {
    use serde_json::json;
    let d = tempfile::tempdir().unwrap();
    let (mut m, p) = pbr_clean_exported(d.path());
    // Tessalith's next text differs from A. Before the export that makes the list, which a later edit would make
    // stale (FS-C26).
    m.set_json_value("landscape/rock01", "specular_level", Some(json!(0.06)));
    idle_long(&mut m);
    std::fs::write(&p, FOREIGN_JSON).unwrap();
    m.export_clicked();
    idle_long(&mut m);
    assert_eq!(
        listed(&m),
        [(p.clone(), NotWrittenReason::Changed)],
        "guard"
    );
    let target = d.path().join("theirs.json");
    std::fs::write(&target, FOREIGN_JSON).unwrap();
    std::fs::remove_file(&p).unwrap();
    if let Err(e) = std::os::windows::fs::symlink_file(&target, &p) {
        assert!(
            cfg!(windows) && e.raw_os_error() == Some(1314),
            "cannot create symbolic link: {e}"
        );
        eprintln!("skipped: missing privilege to create a symbolic link ({e})");
        return;
    }
    // NIF edits send the export to Review and leave the documents alone.
    m.set_nif_review_rows(vec![nif_row(r"meshes\x.nif")]);
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    assert!(m.review.is_some() && m.export.running.is_none(), "guard");
    assert!(!previewed_written(&mut m, &p), "the link is not written");
    m.export.summary = None;
    m.export_from_review();
    idle_long(&mut m);
    assert!(m.export.summary.is_some(), "{:?}", m.review_gate());
    end_nif_tail(&mut m);
    assert!(
        std::fs::symlink_metadata(&p).unwrap().is_symlink(),
        "the link stays"
    );
    assert_eq!(read(&target), FOREIGN_JSON.as_bytes());
    assert_eq!(listed(&m), [(p, NotWrittenReason::Link)]);
}

/// FS-C17 (T11 review): Review's preview follows the overwrite: an edited CS PBR JSON chosen for Overwrite is listed
/// as written.
#[test]
fn review_lists_an_approved_cs_pbr_json() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, f) = cs_pbr_json_changed_after_export(d.path());
    assert_eq!(listed(&m), [(f.clone(), NotWrittenReason::Changed)]);
    assert!(!previewed_written(&mut m, &f), "guard: no approval yet");
    // NIF edits send the export to Review and leave the documents alone.
    m.set_nif_review_rows(vec![nif_row(r"meshes\x.nif")]);
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    assert!(m.review.is_some() && m.export.running.is_none());
    assert!(
        previewed_written(&mut m, &f),
        "the approved JSON is written"
    );
}

/// FS-C30 (T910 review): a second Review Export pressed while the first waits for a scan-finished read (Note NW8:
/// never for a plan) replaces the first's continuation with one that carries no approval, and Review's cached preview
/// is made again without it.
#[test]
fn a_second_review_press_drops_the_first_presss_preview() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, f) = cs_pbr_json_changed_after_export(d.path());
    m.set_nif_review_rows(vec![nif_row(r"meshes\x.nif")]);
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    assert!(previewed_written(&mut m, &f), "guard: Review previews it");
    let shown: PathBuf = f.components().collect();
    let listed_now = |m: &AppModel| m.review_writes().outputs.iter().any(|o| o.path == shown);
    // Read without forcing the cache to expire: the line is the one Review would draw this frame.
    let json_approved = |m: &AppModel| {
        m.review_json_shared()
            .iter()
            .any(|l| l.path.components().collect::<PathBuf>() == shown && l.approved)
    };
    let _read = scan_read_pending(&mut m);
    m.export_from_review();
    assert!(m.export_queued(), "guard: the first press waits");
    assert!(listed_now(&m), "guard: the pressed approval is previewed");
    assert!(json_approved(&m), "guard: the JSON line is approved");
    m.export_from_review();
    assert!(m.export_queued(), "guard: the second press waits");
    assert!(!listed_now(&m), "the replaced press's approval is gone");
    assert!(
        !json_approved(&m),
        "the JSON line still shows the dropped approval"
    );
}

/// Note LY, FS-C30: a plan that fails while Review's approved Export waits for it drops the approval, and the preview
/// Review draws (the output list and the JSON line) follows at once, not when their caches run out.
#[test]
fn a_failed_replan_drops_the_approval_from_both_previews() {
    use sdc_gui::worker::{PlanFailure, WorkerMsg};
    let d = tempfile::tempdir().unwrap();
    let (mut m, f) = cs_pbr_json_changed_after_export(d.path());
    m.set_nif_review_rows(vec![nif_row(r"meshes\x.nif")]);
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    assert!(previewed_written(&mut m, &f), "guard: Review previews it");
    let shown: PathBuf = f.components().collect();
    let listed_now = |m: &AppModel| m.review_writes().outputs.iter().any(|o| o.path == shown);
    let json_approved = |m: &AppModel| {
        m.review_json_shared()
            .iter()
            .any(|l| l.path.components().collect::<PathBuf>() == shown && l.approved)
    };
    let _read = scan_read_pending(&mut m);
    m.export_from_review();
    assert!(m.export_queued(), "guard: the press waits");
    m.hold_plan_results = true;
    m.replan();
    let generation = m.generation();
    assert!(
        listed_now(&m) && json_approved(&m),
        "guard: both previews carry the queued approval while the plan runs"
    );
    m.hold_plan_results = false;
    m.sender()
        .send(WorkerMsg::Planned {
            generation,
            result: Err(PlanFailure {
                message: "boom".into(),
                exit_code: 3,
            }),
        })
        .unwrap();
    m.poll();
    assert!(
        !m.export_queued(),
        "guard: the failed plan dropped the press"
    );
    assert!(!listed_now(&m), "the output list still shows the approval");
    assert!(!json_approved(&m), "the JSON line still shows the approval");
}
/// Note LY: a project edit voids the overwrite Review held, and the JSON line Review draws follows at once, before any
/// replan lands (the line cache is not kept past the project revision its approvals were made for).
#[test]
fn a_project_edit_voids_the_approved_json_line_at_once() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, f) = cs_pbr_json_changed_after_export(d.path());
    m.set_nif_review_rows(vec![nif_row(r"meshes\x.nif")]);
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    assert!(previewed_written(&mut m, &f), "guard: Review previews it");
    let shown: PathBuf = f.components().collect();
    let json_approved = |m: &AppModel| {
        m.review_json_shared()
            .iter()
            .any(|l| l.path.components().collect::<PathBuf>() == shown && l.approved)
    };
    assert!(json_approved(&m), "guard: the JSON line is approved");
    // A replan also clears Review's cache, masking a missing project revision in its key.
    let project = m.project.as_mut().unwrap();
    let rev = project.rev();
    project.set_file_value("landscape/rock01.png", "header", &serde_json::json!("dx10"));
    assert_ne!(project.rev(), rev);
    assert!(
        !json_approved(&m),
        "the line still shows an approval the edit voided"
    );
}
/// Review C6, spec C14: a case-only rename whose text is unchanged keeps Tessalith's file: publication adopts it
/// under the new spelling (on Windows the same file), and only its name changes.
#[test]
fn a_case_only_rename_with_unchanged_text_keeps_the_file() {
    use sdc_gui::model::cm_json::{finish, PendingCm};
    let d = tempfile::tempdir().unwrap();
    let m = d.path().join("m");
    std::fs::create_dir_all(&m).unwrap();
    let text = "{\n    \"specular_strength\": 1.0\n}\n";
    let pending = |rel: &str| PendingCm {
        root: d.path().to_path_buf(),
        files: vec![(rel.into(), text.into())],
        ..Default::default()
    };
    let mut fin = sdc_gui::model::export::Finishing::default();
    std::fs::write(m.join("Iron_M.dds"), b"dds").unwrap();
    let none = Default::default();
    let rec = finish(
        &pending("m/Iron_M.json"),
        &Default::default(),
        &none,
        &mut fin,
        &mut vec![],
    );
    std::fs::rename(m.join("Iron_M.dds"), m.join("iron_m.dds")).unwrap();
    let rec = finish(
        &pending("m/iron_m.json"),
        &rec,
        &none,
        &mut fin,
        &mut vec![],
    );
    let (notes, refused) = (fin.notes, fin.refused);
    assert!(refused.is_empty(), "{notes:?}");
    let mut names: Vec<String> = std::fs::read_dir(&m)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["iron_m.dds", "iron_m.json"], "{notes:?}");
    assert_eq!(read(&m.join("iron_m.json")), text.as_bytes());
    let key = sdc_gui::model::history::record_key(&m.join("iron_m.json"));
    assert_eq!(rec.get(&key), Some(&sha256_hex(text.as_bytes())));
}

/// `m`'s `_sdc/generated.json` made to hold `now`, and a ticked `Sidecar` row listing it as holding `listed`, with one
/// pending CS PBR record.
pub fn sidecar_row(m: &mut AppModel, listed: &[u8], now: &[u8]) -> PathBuf {
    use sdc_gui::sets_doc::SideChanges;
    let side = m.sets_doc.as_ref().unwrap().sidecar_path();
    std::fs::create_dir_all(side.parent().unwrap()).unwrap();
    std::fs::write(&side, now).unwrap();
    let pending = SideChanges {
        tables: [(
            "cs_pbr_sha256".to_string(),
            [("a.json".to_string(), Some("1".to_string()))].into(),
        )]
        .into(),
        last_json_sha256: None,
    };
    m.export.not_written.push(NotWrittenRow {
        kind: RowKind::Sidecar { pending },
        entry: NotWritten {
            path: side.clone(),
            reason: NotWrittenReason::Unparsable,
            disk_sha256: Some(sha256_hex(listed)),
            staged_left: None,
        },
        selected: true,
    });
    side
}

/// The `Sidecar` rows of the list, with their reasons.
fn sidecar_rows(m: &AppModel) -> Vec<NotWrittenReason> {
    m.export
        .not_written
        .iter()
        .filter(|r| matches!(r.kind, RowKind::Sidecar { .. }))
        .map(|r| r.entry.reason.clone())
        .collect()
}

/// FS-C57 (fs-t13 I4): a mixed Overwrite (a `Sidecar` row and a DDS row) while another process holds
/// `_sdc/generated.lock`: the DDS retry starts, and the `Sidecar` row stays on the list. Catches a timed-out row kept
/// only on the list the starting export replaces.
#[cfg(windows)]
#[test]
fn a_locked_sidecar_row_stays_through_a_mixed_overwrite() {
    use engine::publish::test_support::LockChild;
    let d = tempfile::tempdir().unwrap();
    let mut m = changed_after_export(d.path(), &["a"], &["a"]);
    let side = sidecar_row(&mut m, b"{not json", b"{not json");
    tick_all(&mut m);
    let child = LockChild::spawn(
        "not_written::lock_child",
        &side.with_file_name("generated.lock"),
    );
    m.overwrite_not_written().unwrap();
    child.release();
    assert!(m.export.running.is_some(), "guard: the DDS retry started");
    idle_long(&mut m);
    assert!(is_dds(&output(&m, "a")), "guard: the DDS row was written");
    assert_eq!(sidecar_rows(&m), [NotWrittenReason::Unparsable]);
    assert_eq!(read(&side), b"{not json");
}

/// FS-C57: a `Sidecar` row whose Overwrite is refused because the file changed since it was listed stays through the
/// export that Overwrite sends through Review. Catches a refusal carried only by an export that starts at once.
#[test]
fn a_refused_sidecar_row_stays_through_review() {
    let d = tempfile::tempdir().unwrap();
    let mut m = changed_after_export(d.path(), &["a"], &["a"]);
    let side = sidecar_row(&mut m, b"{not json", b"{still not json");
    m.set_nif_review_rows(vec![nif_row(r"meshes\x.nif")]);
    assert!(!m.not_written_stale(), "guard: the documents are unchanged");
    tick_all(&mut m);
    m.overwrite_not_written().unwrap();
    assert!(m.review.is_some() && m.export.running.is_none(), "guard");
    m.export_from_review();
    assert!(m.export.running.is_some(), "guard: Review's Export runs");
    idle_long(&mut m);
    end_nif_tail(&mut m);
    assert!(is_dds(&output(&m, "a")), "guard: the DDS row was written");
    assert_eq!(sidecar_rows(&m), [NotWrittenReason::ChangedSinceApproved]);
    assert_eq!(read(&side), b"{still not json");
}

/// FS-C57: the same refusal stays through an Overwrite that waits for a plan. Catches a refusal carried only by an
/// export that starts at once.
#[test]
fn a_refused_sidecar_row_stays_through_a_queued_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let mut m = changed_after_export(d.path(), &["a"], &["a"]);
    let side = sidecar_row(&mut m, b"{not json", b"{still not json");
    tick_all(&mut m);
    m.replan();
    assert!(m.full_plan_pending(), "guard: a plan is in flight");
    m.overwrite_not_written().unwrap();
    assert!(
        m.export.running.is_none() && m.export_queued(),
        "guard: the overwrite waits for the plan"
    );
    idle_long(&mut m);
    assert!(is_dds(&output(&m, "a")), "guard: the queued retry ran");
    assert_eq!(sidecar_rows(&m), [NotWrittenReason::ChangedSinceApproved]);
    assert_eq!(read(&side), b"{still not json");
}

/// The second process of the lock tests (`engine::publish::test_support::LockChild`); a plain run only says so
/// (Note LH3).
#[test]
fn lock_child() {
    engine::publish::test_support::run_lock_child()
}

/// Task 13: a writer meets another process holding `_sdc/generated.lock`: after the wait it reports `Locked` and writes
/// nothing; once the other lets go it writes. Catches a read-merge-write without the lock, which writes at once.
#[cfg(windows)]
#[test]
fn a_writer_is_refused_while_another_process_holds_the_lock() {
    use engine::publish::test_support::LockChild;
    use sdc_gui::sets_doc::{SetsDoc, SideChanges, SideWrite};
    let d = tempfile::tempdir().unwrap();
    let mut doc = SetsDoc::open(d.path());
    let side = doc.sidecar_path();
    let changes = SideChanges {
        tables: [(
            "cs_pbr_sha256".to_string(),
            [("a.json".to_string(), Some("1".to_string()))].into(),
        )]
        .into(),
        last_json_sha256: None,
    };
    let child = LockChild::spawn(
        "not_written::lock_child",
        &side.with_file_name("generated.lock"),
    );
    assert_eq!(doc.record_changes(&changes).unwrap(), SideWrite::Locked);
    assert!(!side.exists(), "nothing is written under another's lock");
    child.release();
    assert_eq!(doc.record_changes(&changes).unwrap(), SideWrite::Written);
    assert!(read(&side).starts_with(b"{"));
}

/// FS-C55 (fs-t13 I2): a lock timeout records nothing anywhere, as its note says: the writable `sdc-project.toml` is
/// left as it was, so no save follows with a record the sidecar never took. Catches a record made in the document
/// before the lock is taken.
#[cfg(windows)]
#[test]
fn a_lock_timeout_leaves_the_document_as_it_was() {
    use engine::publish::test_support::LockChild;
    use sdc_gui::sets_doc::{SetsDoc, SideChanges, SideWrite};
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("sdc-project.toml"), "[project]\n").unwrap();
    let mut doc = SetsDoc::open(d.path());
    assert!(!doc.read_only(), "guard: the document is writable");
    let (text, dirty) = (doc.text(), doc.is_dirty());
    let changes = SideChanges {
        tables: [(
            "cs_pbr_sha256".to_string(),
            [("a.json".to_string(), Some("1".to_string()))].into(),
        )]
        .into(),
        last_json_sha256: Some(Some("L".to_string())),
    };
    let lock = doc.sidecar_path().with_file_name("generated.lock");
    let child = LockChild::spawn("not_written::lock_child", &lock);
    assert_eq!(doc.record_changes(&changes).unwrap(), SideWrite::Locked);
    child.release();
    assert_eq!(doc.text(), text, "the document takes nothing");
    assert_eq!(doc.is_dirty(), dirty);
    assert!(doc.cs_pbr_shas().is_empty());
    assert_eq!(doc.last_json_sha256(), None);
}

// ---- Task 14: the Files drawer's Not written section (C8) ----

use eframe::egui;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use egui_kittest::Harness;
use sdc_gui::model::bottom::{not_written_list_walks, not_written_rows_built, BottomTab};
use sdc_gui::ui::drawer::DrawerState;

pub type Drawer = Harness<'static, (AppModel, DrawerState)>;

const UNREADABLE_HOVER: &str = "This file could not be read, so it cannot be overwritten from here";

/// The bottom panel on the Files tab at 1280x800, a size users have.
pub fn drawer(mut m: AppModel) -> Drawer {
    m.show_tab(BottomTab::Files);
    Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        .with_size(egui::vec2(1280.0, 800.0))
        .build_ui_state(
            |ui, (m, st): &mut (AppModel, DrawerState)| sdc_gui::ui::bottom::draw(ui, m, st, false),
            (m, DrawerState::default()),
        )
}

/// A row for `path` with `reason`; `sha` is the hash an overwrite is bound to (`None`: unreadable).
pub fn listed_row(path: PathBuf, reason: NotWrittenReason, sha: Option<&str>) -> NotWrittenRow {
    NotWrittenRow {
        kind: RowKind::Dds,
        entry: NotWritten {
            path,
            reason,
            disk_sha256: sha.map(str::to_owned),
            staged_left: None,
        },
        selected: false,
    }
}

pub fn shown(p: &Path) -> String {
    p.display().to_string()
}

/// The box named "Overwrite {path}".
fn row_box<'a, S>(h: &'a Harness<'static, S>, path: &Path) -> egui_kittest::Node<'a> {
    let name = format!("Overwrite {}", shown(path));
    let mut found = h
        .query_all_by_role(Role::CheckBox)
        .filter(|n| n.accesskit_node().label().as_deref() == Some(name.as_str()));
    let node = found.next().unwrap_or_else(|| panic!("no box {name}"));
    assert!(found.next().is_none(), "two boxes {name}");
    node
}

pub fn checkbox<'a>(h: &'a Drawer, path: &Path) -> egui_kittest::Node<'a> {
    row_box(h, path)
}

/// The `Overwrite …` checkboxes on screen, by name.
pub fn row_boxes(h: &Drawer) -> Vec<String> {
    h.query_all_by_role(Role::CheckBox)
        .filter_map(|n| n.accesskit_node().label())
        .filter(|l| l.starts_with("Overwrite "))
        .collect()
}

/// The `Overwrite …` button (its count changes with the ticks).
pub fn overwrite_button(h: &Drawer) -> egui_kittest::Node<'_> {
    h.query_all_by_role(Role::Button)
        .find(|n| {
            n.accesskit_node().label().is_some_and(|l| {
                l.starts_with("Overwrite ")
                    && (l.ends_with(" selected file") || l.ends_with(" selected files"))
            })
        })
        .expect("the Overwrite button")
}

/// Note LY (C8): after an export with refusals the drawer heads a "Not written (n)" section, each row naming its file
/// and why it was kept. Catches a section that is never drawn, and a row that names its file but not the reason.
#[test]
fn the_section_lists_each_file_with_its_reason() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let out = d.path().join("out");
    let rows = [
        (out.join("a.dds"), NotWrittenReason::Changed),
        (out.join("b.dds"), NotWrittenReason::Unproven),
        (out.join("c.dds"), NotWrittenReason::AppearedDuringExport),
    ];
    for (p, why) in &rows {
        m.export
            .not_written
            .push(listed_row(p.clone(), why.clone(), Some("ab")));
    }
    let mut h = drawer(m);
    h.run();
    h.get_by_role_and_label(Role::DisclosureTriangle, "Not written (3)");
    for (p, why) in &rows {
        h.get_by_label(&shown(p));
        checkbox(&h, p);
        h.get_by_label(&why.to_string());
    }
}

/// C8: Overwrite needs a ticked row; ticking one enables it, and its click runs the export again over that file.
/// Catches an always-enabled button.
#[test]
fn overwrite_button_needs_a_tick() {
    let d = tempfile::tempdir().unwrap();
    let m = changed_after_export(d.path(), &["a"], &["a"]);
    let a = output(&m, "a");
    let mut h = drawer(m);
    h.run();
    let b = overwrite_button(&h);
    assert_eq!(
        b.accesskit_node().label().as_deref(),
        Some("Overwrite 0 selected files")
    );
    assert!(b.accesskit_node().is_disabled(), "no tick, no Overwrite");
    checkbox(&h, &a).click();
    h.run();
    assert!(
        h.state().0.export.not_written[0].selected,
        "the tick reaches the row"
    );
    let b = overwrite_button(&h);
    assert_eq!(
        b.accesskit_node().label().as_deref(),
        Some("Overwrite 1 selected file")
    );
    assert!(!b.accesskit_node().is_disabled());
    assert!(read(&a) == FOREIGN, "guard: nothing written yet");
    b.click();
    h.step();
    let m = &mut h.state_mut().0;
    assert!(
        m.export.running.is_some() || m.export_queued(),
        "the click runs the export again"
    );
    idle_long(m);
    assert!(is_dds(&a), "the ticked file holds Tessalith's DDS");
}

/// Rule 5.2: Enter never overwrites, with nothing focused and with the Overwrite button focused. RED by mutation: an
/// Enter that calls Overwrite, and a plain button, which egui clicks on Enter while it has focus.
#[test]
fn enter_never_overwrites() {
    let d = tempfile::tempdir().unwrap();
    let m = changed_after_export(d.path(), &["a"], &["a"]);
    let a = output(&m, "a");
    let mut h = drawer(m);
    h.run();
    checkbox(&h, &a).click();
    h.run();
    assert!(h.state().0.export.not_written[0].selected, "guard: ticked");
    h.key_press(egui::Key::Enter);
    h.run();
    let m = &h.state().0;
    assert!(
        m.export.running.is_none() && !m.export_queued() && m.review.is_none(),
        "Enter with nothing focused started an export"
    );
    overwrite_button(&h).focus();
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    let m = &h.state().0;
    assert!(
        m.export.running.is_none() && !m.export_queued() && m.review.is_none(),
        "Enter started an export"
    );
    assert_eq!(listed(m), [(a.clone(), NotWrittenReason::Changed)]);
    assert!(read(&a) == FOREIGN, "the file is kept");
}

/// FS-C69: Enter on a focused Keep keeps the list and its ticks, as on Overwrite. Catches a Keep button that takes
/// egui's keyboard click.
#[test]
fn enter_on_a_focused_keep_keeps_the_list() {
    let d = tempfile::tempdir().unwrap();
    let m = changed_after_export(d.path(), &["a"], &["a"]);
    let a = output(&m, "a");
    let mut h = drawer(m);
    h.run();
    checkbox(&h, &a).click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Keep this file")
        .focus();
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    let m = &h.state().0;
    assert_eq!(
        listed(m),
        [(a, NotWrittenReason::Changed)],
        "the list stays"
    );
    assert!(m.export.not_written[0].selected, "and its tick");
}

/// Note KI on the section's two buttons: Enter or Space alone on the focused button does nothing; a pointer or
/// AccessKit click acts even when that key is pressed in the same frame.
#[test]
fn a_click_with_a_key_in_the_same_frame_overwrites_and_keeps() {
    let started =
        |m: &AppModel| m.export.running.is_some() || m.export_queued() || m.review.is_some();
    for (key, accesskit) in KEY_AND_CLICK {
        for button in ["Overwrite 1 selected file", "Keep this file"] {
            let what = format!("{button}, {key:?}, AccessKit {accesskit}");
            let d = tempfile::tempdir().unwrap();
            let mut m = changed_after_export(d.path(), &["a"], &["a"]);
            tick_all(&mut m);
            let mut h = drawer(m);
            h.run();
            focus_button(&mut h, button);
            h.key_press(key);
            h.run();
            assert!(!started(&h.state().0), "{what}: the key alone");
            assert_eq!(listed(&h.state().0).len(), 1, "{what}: the key alone");
            focus_button(&mut h, button);
            click_with_key(&mut h, button, key, accesskit);
            let m = &mut h.state_mut().0;
            if button.starts_with("Keep") {
                assert!(
                    m.export.not_written.is_empty(),
                    "{what}: the list is cleared"
                );
            } else {
                assert!(started(m), "{what}: no export started");
                idle_long(m);
            }
        }
    }
}

/// C8, rule 7.2: once the project changed since the export, the section says so in one line, lists no box to tick and
/// disables both buttons with that line on hover. Catches a stale list that still offers its rows and Overwrite.
#[test]
fn a_stale_list_says_so_and_disables_both_buttons() {
    let d = tempfile::tempdir().unwrap();
    let mut m = changed_after_export(d.path(), &["a"], &["a"]);
    tick_all(&mut m);
    m.set_field("g/a.png", "header", serde_json::json!("dx10"));
    idle_long(&mut m);
    assert!(m.not_written_stale(), "guard: the project changed");
    let mut h = drawer(m);
    h.run();
    h.get_by_label(STALE);
    assert_eq!(row_boxes(&h), Vec::<String>::new(), "no box to tick");
    let ow = overwrite_button(&h);
    assert!(ow.accesskit_node().is_disabled());
    assert_eq!(ow.accesskit_node().description().as_deref(), Some(STALE));
    let keep = h.get_by_role_and_label(Role::Button, "Keep this file");
    assert!(keep.accesskit_node().is_disabled());
}

/// C8: Keep clears the list (the files stay as they are), and the section goes with it. Catches a Keep button that is
/// drawn but never wired.
#[test]
fn keep_in_the_drawer_clears_the_list() {
    let d = tempfile::tempdir().unwrap();
    let m = changed_after_export(d.path(), &["a"], &["a"]);
    let a = output(&m, "a");
    let mut h = drawer(m);
    h.run();
    h.get_by_role_and_label(Role::Button, "Keep this file")
        .click();
    h.run();
    assert!(
        h.state().0.export.not_written.is_empty(),
        "the list is cleared"
    );
    assert!(h.query_by_label_contains("Not written (").is_none());
    assert!(read(&a) == FOREIGN, "the file is kept");
}

/// Rules 9.1-9.2: 10 000 rows lay out only the ones on screen, each built once per list, not per frame; the wheel
/// reaches the last. Catches a plain loop over every row, a list rebuilt every frame, and an empty drawer passing.
#[test]
fn ten_thousand_rows_build_only_the_visible_ones() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let out = d.path().join("out");
    let path = |i: usize| out.join(format!("t{i:05}.dds"));
    for i in 0..10_000 {
        m.export
            .not_written
            .push(listed_row(path(i), NotWrittenReason::Changed, Some("ab")));
    }
    let before = not_written_rows_built();
    let mut h = drawer(m);
    h.run();
    let on_screen = row_boxes(&h).len();
    assert!((3..50).contains(&on_screen), "{on_screen} rows on screen");
    let built = not_written_rows_built() - before;
    assert!(built < 60, "{built} rows built for the first screen");
    h.run_steps(3);
    assert_eq!(
        not_written_rows_built() - before,
        built,
        "frames with nothing changed build no row"
    );
    // Scroll by input: hover the list, then one long wheel turn.
    let first = h.get_by_label(&shown(&path(0))).rect().center();
    h.hover_at(first);
    h.run();
    let mid = not_written_rows_built();
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -1.0e7),
        source: egui::MouseWheelSource::Wheel,
        phase: egui::TouchPhase::Move,
        modifiers: Default::default(),
    });
    let mut last = mid;
    for _ in 0..20 {
        h.run_steps(2);
        let now = not_written_rows_built();
        if now == last {
            break;
        }
        last = now;
    }
    checkbox(&h, &path(9999));
    let built = not_written_rows_built() - mid;
    assert!(built < 60, "{built} rows built on the way to the end");
}

/// FS-C72, rule 9.2: the drawer keeps its approvable and ticked counts as the list and the ticks change, so a frame
/// never walks the whole list, idle or after a tick or Select all, and the counts it shows stay right. Catches a count
/// taken by a walk every frame (`not_written_list_walks` counts each walk).
#[test]
fn an_idle_drawer_never_walks_the_whole_list() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let out = d.path().join("out");
    let path = |i: usize| out.join(format!("t{i:05}.dds"));
    for i in 0..10_000 {
        m.export
            .not_written
            .push(listed_row(path(i), NotWrittenReason::Changed, Some("ab")));
    }
    let mut h = drawer(m);
    h.run();
    let walks = not_written_list_walks();
    let label = |h: &Drawer| overwrite_button(h).accesskit_node().label();
    assert_eq!(label(&h).as_deref(), Some("Overwrite 0 selected files"));
    h.run_steps(3);
    assert_eq!(not_written_list_walks(), walks, "idle frames walk the list");
    checkbox(&h, &path(0)).click();
    h.run();
    assert_eq!(label(&h).as_deref(), Some("Overwrite 1 selected file"));
    const ALL: &str = "Select all files not written";
    h.get_by_role_and_label(Role::CheckBox, ALL).click();
    h.run();
    assert_eq!(
        label(&h).as_deref(),
        Some("Overwrite 10,000 selected files")
    );
    checkbox(&h, &path(0)).click();
    h.run();
    assert_eq!(label(&h).as_deref(), Some("Overwrite 9,999 selected files"));
    let sel = h.get_by_role_and_label(Role::CheckBox, ALL);
    assert_ne!(
        sel.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True),
        "one row unticked, so not all are"
    );
    h.run_steps(3);
    assert_eq!(
        not_written_list_walks(),
        walks,
        "a tick or Select all walks the list to count"
    );
}

/// C8: a row whose file could not be hashed cannot be approved: its box is disabled and says why, and Select all
/// skips it. Catches a box enabled for every row, and a Select all that ticks every row.
#[test]
fn an_unreadable_row_has_a_disabled_checkbox() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let (ok, bad) = (d.path().join("out/a.dds"), d.path().join("out/b.dds"));
    m.export.not_written.push(listed_row(
        ok.clone(),
        NotWrittenReason::Changed,
        Some("ab"),
    ));
    m.export.not_written.push(listed_row(
        bad.clone(),
        NotWrittenReason::Unreadable("in use".into()),
        None,
    ));
    let mut h = drawer(m);
    h.run();
    assert!(!checkbox(&h, &ok).accesskit_node().is_disabled());
    let b = checkbox(&h, &bad);
    assert!(b.accesskit_node().is_disabled(), "an unreadable row's box");
    assert_eq!(
        b.accesskit_node().description().as_deref(),
        Some(UNREADABLE_HOVER)
    );
    h.get_by_role_and_label(Role::CheckBox, "Select all files not written")
        .click();
    h.run();
    let ticks: Vec<bool> = h
        .state()
        .0
        .export
        .not_written
        .iter()
        .map(|r| r.selected)
        .collect();
    assert_eq!(ticks, [true, false], "Select all skips the unreadable row");
    let b = overwrite_button(&h);
    assert_eq!(
        b.accesskit_node().label().as_deref(),
        Some("Overwrite 1 selected file")
    );
}

/// Rule 8.4: every row's box has its own name, the whole path, even when two files share a name in two folders.
/// Catches a box named by the file name alone.
#[test]
fn each_checkbox_has_its_own_name() {
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let rows = [
        d.path().join("x/a.dds"),
        d.path().join("y/a.dds"),
        d.path().join("y/b.dds"),
    ];
    for p in &rows {
        m.export
            .not_written
            .push(listed_row(p.clone(), NotWrittenReason::Changed, Some("ab")));
    }
    let mut h = drawer(m);
    h.run();
    let names = row_boxes(&h);
    let want: Vec<String> = rows
        .iter()
        .map(|p| format!("Overwrite {}", shown(p)))
        .collect();
    assert_eq!(names, want);
}

/// `link` becomes a directory junction (Windows; a symlink elsewhere) to `target`. Neither needs admin rights.
fn dir_link(link: &Path, target: &Path) {
    #[cfg(windows)]
    {
        let ok = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(ok.status.success(), "mklink /J failed: {ok:?}");
    }
    #[cfg(not(windows))]
    std::os::unix::fs::symlink(target, link).unwrap();
}

/// FS-C70: the finisher lists the linked sidecar as a `Sidecar` row (so the standing row stands aside), then a project
/// edit makes the list stale and hides its rows: the standing row shows again while the sidecar is still a link.
/// Catches a standing row deduplicated against rows the stale list no longer shows.
#[test]
fn a_stale_list_still_shows_a_linked_sidecar() {
    use sdc_gui::model::cs_pbr::Kind;
    let d = tempfile::tempdir().unwrap();
    let mut m = pbr_opened_plain(d.path());
    m.add_cs_block("landscape/rock01", Kind::Txst);
    m.set_cs_edids("landscape/rock01", Kind::Txst, &["LandscapeRock01".into()]);
    export_through_and_wait(&mut m);
    let side = m.sets_doc.as_ref().unwrap().sidecar_path();
    assert!(side.is_file(), "guard: the export wrote the sidecar");
    let elsewhere = d.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::remove_file(&side).unwrap();
    dir_link(&side, &elsewhere);
    m.reload_documents();
    idle_long(&mut m);
    // The record the document holds and the link does not is retried (FS-C54), and the finisher refuses the link.
    export_through_and_wait(&mut m);
    let linked = |m: &AppModel| {
        m.export
            .not_written
            .iter()
            .any(|r| matches!(r.kind, RowKind::Sidecar { .. }) && r.entry.path == side)
    };
    assert!(
        linked(&m),
        "guard: the finisher listed the link: {:?}",
        listed(&m)
    );
    m.set_field("landscape/rock01.png", "header", serde_json::json!("dx10"));
    idle_long(&mut m);
    assert!(m.not_written_stale(), "guard: the project changed");
    assert!(linked(&m), "guard: the stale list still holds the row");
    assert_eq!(
        m.export.not_written.len(),
        1,
        "guard: the link is the only refusal: {:?}",
        listed(&m)
    );
    let mut h = drawer(m);
    h.run();
    h.get_by_label(STALE);
    assert_eq!(
        row_boxes(&h),
        [format!("Overwrite {}", shown(&side))],
        "only the standing row is shown"
    );
    // Fix round 2: the header counts the sidecar once, whichever row stands for it.
    h.get_by_role_and_label(Role::DisclosureTriangle, "Not written (1)");
}

/// FS-C58, FS-C65: a `_sdc/generated.json` the last load saw as a link stands in the drawer's Not written section and
/// under Review's "Not Tessalith's" until a reload sees a plain valid file. Catches a row only an export makes, and one
/// that stays after the file is a plain one again. FS-C71: the text is FS-C58's, pinned here, and Review's count of
/// "Not Tessalith's" includes the link.
#[test]
fn a_linked_sidecar_shows_in_review_and_the_drawer_until_a_reload_sees_a_file() {
    const LINK_TEXT: &str = "is a link; Tessalith neither reads nor replaces it";
    let d = tempfile::tempdir().unwrap();
    let mut m = ready_project(d.path(), &["a"]);
    let side = m.sets_doc.as_ref().unwrap().sidecar_path();
    std::fs::create_dir_all(side.parent().unwrap()).unwrap();
    let _ = std::fs::remove_file(&side);
    let elsewhere = d.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    dir_link(&side, &elsewhere);
    m.reload_documents();
    idle_long(&mut m);
    assert!(
        m.sets_doc.as_ref().unwrap().sidecar_is_link(),
        "guard: the load saw a link"
    );
    assert!(
        m.export.not_written.is_empty(),
        "guard: no export made a row"
    );
    let link_line = format!("{}: {LINK_TEXT}", shown(&side));
    m.open_review();
    idle_long(&mut m);
    let w = m.review_writes();
    assert_eq!(
        w.links,
        std::slice::from_ref(&side),
        "Review lists the link"
    );
    assert!(
        w.also_updated.iter().all(|e| e.path != side),
        "never as a file it updates: {:?}",
        w.also_updated
    );
    let count = m.written_text();
    assert!(count.ends_with(" · Not Tessalith's (1)"), "{count}");
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            sdc_gui::fonts::install_system_fonts(ctx).expect("system fonts");
        })
        // Tall, so Review's capped footer list reaches its last group.
        .with_size(egui::vec2(1500.0, 2000.0))
        .build_ui_state(|ui, m: &mut AppModel| sdc_gui::ui::draw(ui, m), m);
    h.run();
    h.get_by_label("Not Tessalith's");
    h.get_by_label(&link_line);
    h.state_mut().close_review();
    h.state_mut().show_tab(BottomTab::Files);
    h.run();
    h.get_by_role_and_label(Role::DisclosureTriangle, "Not written (1)");
    h.get_by_label(&shown(&side));
    h.get_by_label(LINK_TEXT);
    assert!(
        row_box(&h, &side).accesskit_node().is_disabled(),
        "a link is never overwritten"
    );
    // The file is a plain one again: the reload clears both.
    // A junction is removed as a directory; a Unix symlink as a file.
    #[cfg(windows)]
    std::fs::remove_dir(&side).unwrap();
    #[cfg(not(windows))]
    std::fs::remove_file(&side).unwrap();
    std::fs::write(&side, b"{}").unwrap();
    let m = h.state_mut();
    m.reload_documents();
    idle_long(m);
    assert!(!m.sets_doc.as_ref().unwrap().sidecar_is_link(), "guard");
    m.show_tab(BottomTab::Files);
    h.run();
    assert!(
        h.query_by_label_contains("Not written").is_none(),
        "the section goes with the link"
    );
    assert!(h.query_by_label(LINK_TEXT).is_none());
    let m = h.state_mut();
    m.open_review();
    idle_long(m);
    assert!(m.review_writes().links.is_empty());
    h.run();
    assert!(h.query_by_label(&link_line).is_none());
}
