//! Export and its report (M3a spec §2.5, §2.6, §5.5).
use super::bottom::{has_open_warning, rows_with_open_warnings};
use super::export_scope::ExportScope;
use super::review::JsonKind;
use super::AppModel;
use engine::also::AlsoSummary;
use engine::api::{BatchSummary, CancelToken, Stopped, CHECKED_IN_PLACE, CHECKED_IN_PLACE_FAILED};
use engine::codes::{Code, Warning};
use engine::command_wire::RecordFailure;
use engine::events::{copied_name, job_label, EngineEvent, EventKind, SkipKind};
use engine::outcome::{FileOutcome, Omission};
use engine::publish::{path_key, same_file, NotWritten};
use engine::sets::fold_id;
use engine::unmade::Unmade;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub enum RowState {
    Queued,
    Running,
    Done {
        passed: bool,
    },
    /// Written from the file of an earlier output, which it names, instead of encoded (Note RE).
    Copied(String),
    UpToDate,
    /// Checked in place and failed (Note LG10): the file was kept and not written.
    CheckFailed,
    Kept,
    Skipped(SkipKind, String),
    Failed(String),
    Cancelled,
}

impl RowState {
    /// The drawer's one-word state; `Skipped` for an undecided texture says why.
    pub fn label(&self) -> String {
        match self {
            RowState::Queued => "queued".into(),
            RowState::Running => "running".into(),
            RowState::Done { passed: true } => "converted".into(),
            RowState::Done { passed: false } => "validation failed".into(),
            RowState::Copied(from) => format!("copied from {from}"),
            RowState::UpToDate => "up to date".into(),
            RowState::CheckFailed => "up to date, failed validation".into(),
            RowState::Kept | RowState::Skipped(SkipKind::OnExistingSkip, _) => "kept".into(),
            RowState::Skipped(SkipKind::Unresolved | SkipKind::Blocked, _) => {
                "skipped: undecided".into()
            }
            RowState::Skipped(_, reason) => format!("skipped: {reason}"),
            RowState::Failed(e) => format!("failed: {e}"),
            RowState::Cancelled => "cancelled".into(),
        }
    }

    /// A source skip can share its key with a recipe. Keep the recipe's terminal state if its skip arrives later.
    fn accepts_skip(&self) -> bool {
        match self {
            Self::Queued => true,
            Self::Skipped(kind, _) => {
                !matches!(kind, SkipKind::UnknownExisting | SkipKind::OnExistingSkip)
            }
            _ => false,
        }
    }

    /// The "Failed only" filter: a failed file or a validation failure.
    pub fn is_failed(&self) -> bool {
        matches!(
            self,
            RowState::Failed(_) | RowState::Done { passed: false } | RowState::CheckFailed
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub job_key: String,
    pub path: String,
    pub state: RowState,
    pub warnings: Vec<Warning>,
    /// A row of an Also folder's phase. Its job key can equal a primary row's.
    pub also: bool,
}

impl Row {
    pub(crate) fn label(&self) -> std::borrow::Cow<'_, str> {
        let name = job_label(&self.job_key);
        if self.also {
            format!("Also: {name}").into()
        } else {
            name
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ExportSummary {
    pub files: usize,
    pub textures: usize,
    pub generated: usize,
    pub sets: usize,
}

/// What a not-written row is (Note LY): which writer refused it, so the drawer and the overwrite route it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowKind {
    Dds,
    Json {
        kind: JsonKind,
    },
    Copy,
    /// `_sdc/generated.json` could not be merged into; `pending` is what it still has to record (Task 13).
    Sidecar {
        pending: crate::sets_doc::SideChanges,
    },
    Nif,
}

/// One file the export did not write because it was not Tessalith's (Note LY), and whether the user ticked it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotWrittenRow {
    pub kind: RowKind,
    pub entry: NotWritten,
    pub selected: bool,
}

impl NotWrittenRow {
    /// A NIF edit's export the mesh layer refused (`ExportOutcome::Foreign`): the file at `path` changed before the
    /// write ("changed during the export"), and `disk_sha256` is the hash seen there, which the row's Overwrite
    /// approves.
    pub fn nif(path: std::path::PathBuf, disk_sha256: Option<String>) -> Self {
        Self::nif_because(
            path,
            disk_sha256,
            engine::publish::NotWrittenReason::ChangedDuringExport,
        )
    }

    /// `nif` for the refusal's own `reason` (FS-C122: a file changed or gone since the user chose to overwrite it).
    pub fn nif_because(
        path: std::path::PathBuf,
        disk_sha256: Option<String>,
        reason: engine::publish::NotWrittenReason,
    ) -> Self {
        Self {
            kind: RowKind::Nif,
            entry: NotWritten {
                path,
                reason,
                disk_sha256,
                staged_left: None,
            },
            selected: false,
        }
    }

    /// An overwrite is bound to the hash the row showed, so a row whose file could not be hashed cannot be approved.
    pub fn approvable(&self) -> bool {
        self.entry.disk_sha256.is_some()
    }

    /// Whether its box can be ticked now. Note RD: `_sdc/generated.json` is written outside the export its Overwrite
    /// belongs to, so its row waits for the end of a running one (`in_flight`).
    pub(crate) fn tickable(&self, in_flight: bool) -> bool {
        self.approvable() && !(in_flight && matches!(self.kind, RowKind::Sidecar { .. }))
    }
}

/// One row of the drawer's Not written section as drawn (Note LY, rule 9.1).
#[derive(Debug)]
pub struct NotWrittenText {
    /// The path as shown, cut at the end; the label shows it whole on hover and keeps it in its accessible value.
    pub shown: String,
    /// The checkbox's name, `Overwrite {path}`: unique per row, as each path is (rule 8.4).
    pub name: String,
    /// Why the file was not written.
    pub reason: String,
    /// The reason's hover: the path, the reason and, when a publish left one, Tessalith's temporary file (FS-C13).
    pub whole: String,
}

impl NotWrittenText {
    fn new(path: &Path, reason: String, whole: String) -> Self {
        #[cfg(feature = "test-hooks")]
        super::bottom::count_not_written_row();
        let shown = path.display().to_string();
        Self {
            name: format!("Overwrite {shown}"),
            shown,
            reason,
            whole,
        }
    }
}

/// Note RD: why the last Overwrite cleared a row's box (`ExportModel::same_name`).
const SAME_NAME: &str =
    "Tessalith can't tell this name from another ticked file's; overwrite them one at a time";

/// The texts of the Not written rows (rule 9.1): a row's are built the first time it is on screen after the list
/// changed, never per frame (`bottom::not_written_rows_built` counts them). Note RD: rows appended while an export runs
/// change nothing of the rows before them, so their texts and counts stay.
#[derive(Debug, Default)]
pub struct NotWrittenTexts {
    /// The list's revision (`ExportModel::list_rev`) and whether an export ran, for `rows` and the counts.
    key: Option<(u64, bool)>,
    /// The documents' revision and the link flag, for `standing` and `link_listed`.
    link_key: Option<(u64, bool)>,
    rows: Vec<Option<NotWrittenText>>,
    /// FS-C58: the linked `_sdc/generated.json`'s standing row.
    standing: Option<NotWrittenText>,
    /// A `Sidecar` row of the list names that file (FS-C70: the standing row stands aside while that row is shown).
    link_listed: bool,
    /// FS-C72: the rows that can be ticked, and those of them ticked, counted as rows are appended and kept by the
    /// drawer's ticks (`tick`, `tick_all`), so no frame walks the list. Every other writer of the list or its ticks
    /// gives it a new revision (`ExportModel::list_changed`), which counts again.
    tickable: usize,
    ticked: usize,
    /// The rows whose boxes wait for the end of the export (`NotWrittenRow::tickable`).
    waiting: usize,
}

impl NotWrittenTexts {
    /// Take in what changed since the last call (once per frame): the rows appended, or every row when `revision` or
    /// `in_flight` moved, and the standing row when the documents or the link flag did.
    pub(crate) fn refresh(
        &mut self,
        rows: &[NotWrittenRow],
        revision: u64,
        in_flight: bool,
        doc: Option<&crate::sets_doc::SetsDoc>,
    ) {
        let key = Some((revision, in_flight));
        if self.key != key || rows.len() < self.rows.len() {
            #[cfg(feature = "test-hooks")]
            super::bottom::count_not_written_walk();
            *self = Self {
                key,
                ..Self::default()
            };
        }
        let mut sidecar = false;
        for r in &rows[self.rows.len()..] {
            if r.tickable(in_flight) {
                self.tickable += 1;
                self.ticked += usize::from(r.selected);
            } else if r.approvable() {
                self.waiting += 1;
            }
            sidecar |= matches!(r.kind, RowKind::Sidecar { .. });
        }
        self.rows.resize_with(rows.len(), || None);
        let link = doc.is_some_and(crate::sets_doc::SetsDoc::sidecar_is_link);
        let link_key = Some((doc.map_or(0, crate::sets_doc::SetsDoc::rev), link));
        if self.link_key == link_key && !sidecar {
            return;
        }
        self.link_key = link_key;
        self.link_listed = false;
        self.standing = doc.filter(|_| link).map(|d| {
            #[cfg(feature = "test-hooks")]
            super::bottom::count_not_written_walk();
            let side = d.sidecar_path();
            self.link_listed = rows
                .iter()
                .any(|r| matches!(r.kind, RowKind::Sidecar { .. }) && r.entry.path == side);
            let text = super::review::SIDECAR_LINK_TEXT;
            let whole = format!("{}: {text}", side.display());
            NotWrittenText::new(&side, text.to_string(), whole)
        });
    }

    /// The texts of row `i` of `rows` (the list `refresh` last saw), built on first use. A row of `same_name`
    /// (`ExportModel::same_name`) says why its box was cleared; its hover keeps the refusal.
    pub(crate) fn row(
        &mut self,
        i: usize,
        rows: &[NotWrittenRow],
        same_name: &HashSet<PathBuf>,
    ) -> Option<&NotWrittenText> {
        let entry = &rows.get(i)?.entry;
        let slot = self.rows.get_mut(i)?;
        Some(slot.get_or_insert_with(|| {
            let whole = entry.to_string();
            let reason = whole
                .strip_prefix(&format!("{}: ", entry.path.display()))
                .unwrap_or(&whole)
                .to_string();
            if same_name.contains(&entry.path) {
                let whole = format!("{whole}. {SAME_NAME}");
                return NotWrittenText::new(&entry.path, SAME_NAME.into(), whole);
            }
            NotWrittenText::new(&entry.path, reason, whole)
        }))
    }

    /// FS-C58: the standing row of a linked sidecar. FS-C70: it stands aside only while the list's own row for that
    /// file is shown (`rows_shown`: the list is not stale), so two boxes never share a name and a stale list never
    /// hides the link.
    pub(crate) fn standing(&self, rows_shown: bool) -> Option<&NotWrittenText> {
        self.standing
            .as_ref()
            .filter(|_| !(rows_shown && self.link_listed))
    }

    /// The files the section counts: the list's rows and the standing row, the linked sidecar once whichever row
    /// stands for it (Task 14 fix round 2).
    pub(crate) fn files(&self, listed: usize) -> usize {
        listed + usize::from(self.standing(true).is_some())
    }

    /// FS-C72: (rows that can be ticked, those of them ticked), as `refresh` counted them and the ticks since kept.
    pub(crate) fn counts(&self) -> (usize, usize) {
        (self.tickable, self.ticked)
    }

    /// Whether some row's box waits for the end of the running export.
    pub(crate) fn any_waiting(&self) -> bool {
        self.waiting > 0
    }

    /// The drawer ticked (`on`) or cleared one tickable row's box.
    pub(crate) fn tick(&mut self, on: bool) {
        self.ticked = if on {
            (self.ticked + 1).min(self.tickable)
        } else {
            self.ticked.saturating_sub(1)
        };
    }

    /// Select all ticked every tickable row (`all`) or cleared every tick.
    pub(crate) fn tick_all(&mut self, all: bool) {
        self.ticked = if all { self.tickable } else { 0 };
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Terminal {
    Written,
    Current,
    Kept,
    NotWritten,
    Failed,
}

impl Terminal {
    fn from_event(kind: &EventKind) -> Option<Self> {
        match kind {
            EventKind::FileDone { validation, .. } if validation.passed => Some(Self::Written),
            EventKind::FileDone { .. } | EventKind::FileFailed { .. } => Some(Self::Failed),
            EventKind::FileSkipped { kind, reason, .. } => match kind {
                SkipKind::UpToDate if reason.ends_with(CHECKED_IN_PLACE_FAILED) => {
                    Some(Self::Failed)
                }
                SkipKind::UpToDate if reason.starts_with("kept:") => Some(Self::Kept),
                SkipKind::UpToDate => Some(Self::Current),
                SkipKind::OnExistingSkip => Some(Self::Kept),
                SkipKind::UnknownExisting => Some(Self::NotWritten),
                _ => None,
            },
            _ => None,
        }
    }
}

fn skipped_source(event: &EngineEvent) -> Option<&str> {
    match event.kind {
        EventKind::FileSkipped { kind, .. }
            if kind != SkipKind::PackedSource && Terminal::from_event(&event.kind).is_none() =>
        {
            event.path.as_deref()
        }
        _ => None,
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcomes {
    pub written: usize,
    /// Of `written`, the files copied from an earlier output instead of encoded (Note RE).
    pub copied: usize,
    pub current: usize,
    pub failed: usize,
    pub kept: usize,
    /// Outputs kept because they were not Tessalith's (Note LY): the rows of the not-written list.
    pub not_written: usize,
    pub cancelled: usize,
    pub skipped_sources: usize,
}

/// ` (2 copied instead of encoded)` after a count of written files; empty for none.
fn copied_part(copied: usize) -> String {
    if copied == 0 {
        return String::new();
    }
    format!(" ({copied} copied instead of encoded)")
}

/// Whether `event` ends a file that was copied and not encoded, and that passed (`Outcomes::written` counts it).
fn copied(event: &EngineEvent) -> bool {
    matches!(&event.kind, EventKind::FileDone { copied_from: Some(_), validation, .. } if validation.passed)
}

impl Outcomes {
    fn line(&self) -> String {
        let mut line = format!(
            "{} written{}, {} up to date, {} failed",
            self.written,
            copied_part(self.copied),
            self.current,
            self.failed
        );
        for (n, label) in [
            (self.kept, "kept"),
            (self.not_written, "not written"),
            (self.cancelled, "cancelled"),
        ] {
            if n > 0 {
                let _ = write!(line, ", {n} {label}");
            }
        }
        if self.skipped_sources > 0 {
            let _ = write!(
                line,
                ", {}",
                super::code_text::counted(
                    self.skipped_sources,
                    "skipped source",
                    "skipped sources"
                )
            );
        }
        line
    }
}

#[derive(Debug, Default)]
pub struct ExportResult {
    pub primary: Outcomes,
    pub phases: Vec<(engine::also::Phase, Outcomes)>,
    pub copied: u32,
    pub phase_error: Option<String>,
}

pub fn result_line(result: &ExportResult) -> String {
    let mut line = result.primary.line();
    for (phase, outcomes) in &result.phases {
        let _ = write!(
            line,
            " · {}: {}",
            super::also::phase_name(*phase),
            outcomes.line()
        );
    }
    if result.copied > 0 {
        let _ = write!(
            line,
            " · {}",
            super::code_text::counted(result.copied as usize, "Vanilla copy", "Vanilla copies")
        );
    }
    if let Some(error) = &result.phase_error {
        let _ = write!(line, " · {error}");
    }
    line
}

/// What a run that gave a summary holds, as the engine gave it.
#[derive(Debug)]
pub enum RunDetail {
    Plain {
        summary: BatchSummary,
        /// The lines `convert` prints for the plan (`Session::export_listed`).
        lines: Vec<String>,
        /// The DDS files of the project as the run found them (Note PX53).
        sources: std::sync::Arc<engine::sources::Sources>,
    },
    /// An error of one of its folders, the PBR folder's included, is in `AlsoSummary::error`.
    Also(AlsoSummary),
}

/// The error that ended an export: an engine error that left no summary, or a panic of its worker.
#[derive(Debug)]
pub struct RunFailure {
    pub exit_code: i32,
    pub message: String,
    pub unmade: Vec<Unmade>,
    /// As `RunDetail::Plain::lines`, of a plain run that stopped after its plan.
    pub lines: Vec<String>,
}

impl From<Stopped> for RunFailure {
    fn from(s: Stopped) -> Self {
        Self {
            exit_code: s.error.exit_code(),
            message: s.error.to_string(),
            unmade: s.unmade,
            lines: s.lines,
        }
    }
}

/// Note PX: the export worker's whole answer. Both are `Some` when a panic ended an Also export after its folders.
#[derive(Debug, Default)]
pub struct ExportDetail {
    pub run: Option<RunDetail>,
    pub failed: Option<RunFailure>,
}

impl From<RunDetail> for ExportDetail {
    fn from(run: RunDetail) -> Self {
        Self {
            run: Some(run),
            failed: None,
        }
    }
}

impl ExportDetail {
    /// The exit code `convert` would end with. The JSON files, and a cancel after the last folder, do not count here.
    pub fn exit_code(&self) -> i32 {
        match (&self.failed, &self.run) {
            (Some(f), _) => f.exit_code,
            (None, Some(RunDetail::Also(s))) => s.exit_code(),
            (None, Some(RunDetail::Plain { summary, .. })) => summary.exit_code(),
            (None, None) => 3, // no answer is no success
        }
    }
}

/// Note PX: what one JSON or copy finisher adds to the export: what the window shows (`notes`, `refused`), and the
/// same as data.
#[derive(Debug, Default)]
pub struct Finishing {
    pub notes: Vec<String>,
    pub refused: Vec<NotWrittenRow>,
    pub files: Vec<FileOutcome>,
    pub omissions: Vec<Omission>,
    /// Note SJ: the export's folder guard, which every writer that takes this asks first.
    pub guard: Option<engine::api::FolderGuard>,
}

impl Finishing {
    /// Why the export may not write `path`.
    // shortcut: resolves the folder on the caller's thread, the window's for the finishers and the NIF export, as their
    // writes run there; move both to a worker when a network export folder stalls the window.
    pub(super) fn refuses(&self, path: &Path) -> Option<String> {
        self.guard.as_ref()?.ask(path.parent()?).err()
    }

    /// Whether the file holds this export's bytes now; `done` gets its path then (FS-C61).
    pub(super) fn add(&mut self, file: FileOutcome, done: &mut Vec<PathBuf>) -> bool {
        let ok = !file.state.is_failure();
        if ok {
            done.push(file.path.clone());
        }
        self.files.push(file);
        ok
    }
}

/// Whether two paths of one `path_key` name one file: the key can join two files, so the disk decides.
fn one_file(a: &Path, b: &Path) -> bool {
    a == b || same_file(a, b).unwrap_or(false)
}

#[derive(Default)]
pub struct ExportModel {
    pub running: Option<CancelToken>,
    /// Note SJ: the guard of this export's request, for the files written after its run.
    pub(super) guard: Option<engine::api::FolderGuard>,
    /// In first-seen order, one per job key.
    pub rows: Vec<Row>,
    /// The stream without its per-mip `Progress` events, for JSON Lines export.
    pub events: Vec<EngineEvent>,
    pub summary: Option<BatchSummary>,
    pub result: Option<ExportResult>,
    /// Note PX: what the worker said when its run ended, an Also export's walk notes added when they come. `None` while
    /// the engine runs.
    pub detail: Option<ExportDetail>,
    /// Reviewed keys plus terminal keys reported by the primary writer.
    pub(super) primary_keys: HashMap<String, Option<Terminal>>,
    pub(super) primary_finished: usize,
    pub error: Option<String>,
    /// What the export did besides converting: the JSON, the vanilla copies, and what was left out.
    pub notes: Vec<String>,
    /// Note PX: every JSON file and borrowed copy this export was to write, with what became of it. A file whose set
    /// has none is in `omissions`.
    pub files: Vec<FileOutcome>,
    /// Note PX: the sets without their JSON file, copy or PGPatcher entry; those known before the run are here from its
    /// start.
    pub omissions: Vec<Omission>,
    /// Note PX, export mode only: each JSON file or copy written without a record in `_sdc/generated.json`.
    pub record_failures: Vec<RecordFailure>,
    /// The export ran with Validate exported DDS on (its `BatchRequest::validate`); the report words follow it.
    pub validated: bool,
    /// Job key to the file the engine plans to write (or wrote): an absolute path with forward slashes.
    pub outputs: HashMap<String, String>,
    /// `outputs` of the Also folders' rows.
    pub also_outputs: HashMap<String, String>,
    /// Progress timing of the running export (set when it starts).
    pub pace: Option<Pace>,
    /// Changes whenever a row, its state or its warnings change; the Files list caches by it.
    pub revision: u64,
    /// `job_key` to its index in `rows` (the drawer's per-event lookup; rebuilt when rows are removed).
    pub(crate) index: HashMap<(bool, String), usize>,
    /// Rows were removed since `index` was built: rebuild it at the next lookup (audit item 6).
    pub(crate) index_stale: bool,
    /// By `(also, path with / separators)`, the job keys of the rows made for that file: a packed source's skip names
    /// the path, not the job of its row.
    pub(super) by_path: HashMap<(bool, String), Vec<String>>,
    /// Note HF9: job keys (lower case) of textures outside this run. The plan still discovers them, but they get no
    /// row: the engine's `write_only` never runs them, so a row would end as "not run".
    pub(crate) outside_run: std::collections::HashSet<String>,
    /// The Vanilla and CM folder names (lower case) of an Also export, which start the job keys of those phases.
    pub(super) also_prefixes: Vec<String>,
    /// Note LY: the files this export did not write because they were not Tessalith's, after the `Sidecar` rows carried
    /// from the list before it (FS-C57: they stay until resolved). Note RD: each row is here once its producer reported
    /// it, in that order; sorted by path when the last producer is done (`AppModel::finish_export_result`). A NIF export
    /// that ends no texture export appends its refusals (`AppModel::nif_export_result`).
    pub not_written: Vec<NotWrittenRow>,
    /// Changes with every change of `not_written` but an append (`NotWrittenTexts`).
    pub(crate) list_rev: u64,
    /// Note RD: the paths Keep dismissed while the export ran, which its summary names again.
    pub(super) kept: HashSet<PathBuf>,
    /// Note RD: the ticked files the last Overwrite left out, each under the key (`publish::path_key`) of one it took:
    /// the approvals hold one file per key.
    pub(crate) same_name: HashSet<PathBuf>,
    /// Note RD: the Overwrite clicked while the export runs, as it was at the click. It starts when the export has ended
    /// (`AppModel::start_queued_overwrite`) or is dropped with a message (`AppModel::drop_queued_overwrite`); its
    /// `revision` is `run_revision` when it starts.
    pub(super) queued: Option<super::ExportIntent>,
    /// TR3: only the plan generation the reader check started on or requested can carry this Overwrite.
    pub(super) queued_readers: Option<u64>,
    /// Note RD: the project revision this export runs for: after its own save at the start, moved along with its own
    /// record writes while nothing else changed the project.
    pub(super) run_revision: Option<u64>,
    /// The run was cancelled, by its token or as its summary says.
    pub(super) cancelled: bool,
    /// Note LY: the project revision when the list was final; a later edit makes the list stale (`not_written_stale`).
    pub revision_at_end: Option<u64>,
    /// Note LY: the Export set / group this export ran for, so an overwrite runs the same scope again.
    pub scope: Option<ExportScope>,
    /// The export's result was made final (`finish_export_result` runs once per export).
    pub(super) finished: bool,
    /// The NIF edits run after this export: the result is made final when they report (`nif_export_result`).
    pub(super) finish_after_nif: bool,
    /// Note LY: the overwrite approvals this export runs with (`OverwriteScope::Approved`'s map, empty without one);
    /// the JSON finishers read them, so they expire with the export, or earlier at a reload (FS-C44).
    pub(super) approvals: BTreeMap<String, (std::path::PathBuf, String)>,
    /// The drawer's Not written texts, built as rows come on screen (`ui::drawer::not_written_section`).
    pub(crate) not_written_texts: NotWrittenTexts,
}

/// The source of `ExportModel::revision`: unique across models, so a cache never mistakes one for another.
static REV: AtomicU64 = AtomicU64::new(1);

fn slash(p: &str) -> String {
    p.replace('\\', "/")
}

/// `a == b` with `\` and `/` equal, without allocating.
fn same_path(a: &str, b: &str) -> bool {
    let sep = |c: u8| c == b'/' || c == b'\\';
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .all(|(x, y)| x == y || (sep(x) && sep(y)))
}

#[cfg(test)]
thread_local! {
    /// The times `reindex` ran on this thread.
    static REINDEXES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

impl ExportModel {
    /// Note RD: from the start of the export to its last producer's end, the NIF edits Review queued included.
    pub(crate) fn in_flight(&self) -> bool {
        self.running.is_some() || self.finish_after_nif
    }

    /// Note RD: how many files the waiting Overwrite replaces, or `None` when none waits.
    pub fn queued_overwrite(&self) -> Option<usize> {
        self.queued.as_ref().map(|i| i.approvals.len())
    }

    /// Clear the boxes of `paths`, which the Overwrite clicked now left out; their rows say why (`same_name`).
    pub(super) fn leave_out(&mut self, paths: HashSet<PathBuf>) {
        if paths.is_empty() && self.same_name.is_empty() {
            return;
        }
        for r in &mut self.not_written {
            r.selected &= !paths.contains(&r.entry.path);
        }
        self.same_name = paths;
        self.list_changed();
    }

    /// `not_written` changed other than by an append.
    pub(super) fn list_changed(&mut self) {
        self.list_rev += 1;
    }

    /// The one way into `files` and `omissions`: each file and each omission is there once, whatever its producers say.
    pub(super) fn take_in(&mut self, f: Finishing) {
        self.notes.extend(f.notes);
        self.not_written.extend(f.refused);
        self.add_files(f.files);
        self.add_omissions(f.omissions);
    }

    fn add_files(&mut self, files: Vec<FileOutcome>) {
        if files.is_empty() {
            return;
        }
        let mut at: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, old) in self.files.iter().enumerate() {
            #[cfg(feature = "test-hooks")]
            super::hot(super::Hot::OutcomesIndexed);
            at.entry(path_key(&old.path)).or_default().push(i);
        }
        for new in files {
            let near = at.entry(path_key(&new.path)).or_default();
            let same = |old: &FileOutcome| old.kind == new.kind && one_file(&old.path, &new.path);
            match near.iter().copied().find(|&i| same(&self.files[i])) {
                Some(i) => {
                    let old = &mut self.files[i];
                    // The first write says what the export did; the next one only finds its text, unless one failed.
                    if old.state.is_failure() || new.state.is_failure() {
                        (old.state, old.why) = (new.state, new.why);
                    }
                    old.path = new.path;
                    old.set = old.set.take().or(new.set);
                }
                None => {
                    near.push(self.files.len());
                    self.files.push(new);
                }
            }
        }
    }

    /// Note PX13's rule for a file, so each is named once, in its last spelling.
    pub(super) fn add_record_failures(&mut self, failures: Vec<RecordFailure>) {
        if failures.is_empty() {
            return;
        }
        let mut at: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, old) in self.record_failures.iter().enumerate() {
            at.entry(path_key(&old.path)).or_default().push(i);
        }
        for new in failures {
            let near = at.entry(path_key(&new.path)).or_default();
            let same = |i: &usize| one_file(&self.record_failures[*i].path, &new.path);
            match near.iter().copied().find(same) {
                Some(i) => self.record_failures[i] = new,
                None => {
                    near.push(self.record_failures.len());
                    self.record_failures.push(new);
                }
            }
        }
    }

    fn add_omissions(&mut self, omissions: Vec<Omission>) {
        if omissions.is_empty() {
            return;
        }
        // `why` names what the set lacks (an EDID, a texture, a folder), so two of one set stay apart.
        let key = |o: &Omission| (o.kind, fold_id(&o.set), o.why.to_lowercase());
        let mut seen: HashSet<_> = self.omissions.iter().map(key).collect();
        let new = omissions.into_iter().filter(|o| seen.insert(key(o)));
        self.omissions.extend(new);
    }

    fn add_engine_row(&mut self, entry: NotWritten) {
        self.not_written.push(NotWrittenRow {
            kind: RowKind::Dds,
            entry,
            selected: false,
        });
    }

    /// The engine's refusals as its summary gives them (an Also export's holds every phase's), merged by path into the
    /// rows its events made (Note RD): a tick holds for the hash it was given for, and a file Keep dismissed stays away.
    pub(super) fn add_engine_rows(&mut self, rows: &[NotWritten]) {
        let at: HashMap<PathBuf, usize> = self
            .not_written
            .iter()
            .enumerate()
            .map(|(i, r)| (r.entry.path.clone(), i))
            .collect();
        for entry in rows {
            if self.kept.contains(&entry.path) {
                continue;
            }
            match at.get(&entry.path) {
                Some(&i) => {
                    let row = &mut self.not_written[i];
                    row.selected &= row.entry.disk_sha256 == entry.disk_sha256;
                    row.entry = entry.clone();
                }
                None => self.add_engine_row(entry.clone()),
            }
        }
        self.list_changed();
    }

    /// The final list, sorted by path. The Files list re-reads on the new revision.
    pub(super) fn set_not_written(&mut self) {
        let rows = std::mem::take(&mut self.not_written);
        self.replace_not_written(rows);
    }

    /// The list as it is now, after an overwrite settled some rows without an export.
    pub(super) fn replace_not_written(&mut self, mut rows: Vec<NotWrittenRow>) {
        rows.sort_by(|a, b| a.entry.path.cmp(&b.entry.path));
        self.not_written = rows;
        self.list_changed();
        self.revision = REV.fetch_add(1, Ordering::Relaxed);
    }

    /// Keep: the list is cleared; returns how many rows it held.
    pub(super) fn keep_not_written(&mut self) -> usize {
        let rows = std::mem::take(&mut self.not_written);
        let n = rows.len();
        if n == 0 {
            return 0;
        }
        self.list_changed();
        self.revision = REV.fetch_add(1, Ordering::Relaxed);
        if self.in_flight() {
            // The end counts the finishers' refusals from the list (`finish_export_result`): these are gone from it.
            if let Some(result) = &mut self.result {
                let later = rows.iter().filter(|r| r.kind != RowKind::Dds);
                result.primary.not_written += later.count();
            }
            self.kept.extend(rows.into_iter().map(|r| r.entry.path));
        }
        n
    }

    /// Primary outputs only. A later Also phase or a discovery cannot change this denominator.
    pub fn progress(&self) -> (usize, usize) {
        let total = self.primary_keys.len();
        if self.summary.is_some() || self.error.is_some() {
            (total, total)
        } else {
            (self.primary_finished, total)
        }
    }

    pub(super) fn primary_outcomes(&self, cancelled: bool) -> Outcomes {
        let primary_batch = self.events.first().map(|e| &e.batch);
        let mut outcomes = Outcomes {
            copied: self
                .events
                .iter()
                .filter(|e| Some(&e.batch) == primary_batch && copied(e))
                .count(),
            skipped_sources: self
                .events
                .iter()
                .filter(|e| Some(&e.batch) == primary_batch)
                .filter_map(skipped_source)
                .collect::<HashSet<_>>()
                .len(),
            ..Default::default()
        };
        for outcome in self.primary_keys.values() {
            match outcome {
                Some(Terminal::Written) => outcomes.written += 1,
                Some(Terminal::Current) => outcomes.current += 1,
                Some(Terminal::Kept) => outcomes.kept += 1,
                Some(Terminal::NotWritten) => outcomes.not_written += 1,
                None if cancelled => outcomes.cancelled += 1,
                Some(Terminal::Failed) | None => outcomes.failed += 1,
            }
        }
        outcomes
    }

    pub(super) fn secondary_outcomes(&self, summary: &BatchSummary, folder: &Path) -> Outcomes {
        let prefix = format!(
            "{}/",
            folder.file_name().unwrap_or_default().to_string_lossy()
        );
        let mut current = 0;
        let mut copies = 0;
        let mut kept = 0;
        let mut not_written = 0;
        let mut skipped_sources = HashSet::new();
        for ev in self.events.iter().filter(|e| {
            self.events
                .first()
                .is_some_and(|first| first.batch != e.batch)
                && e.job.as_ref().is_some_and(|k| k.starts_with(&prefix))
        }) {
            match Terminal::from_event(&ev.kind) {
                Some(Terminal::Current) => current += 1,
                Some(Terminal::Kept) => kept += 1,
                Some(Terminal::NotWritten) => not_written += 1,
                _ => {}
            }
            copies += usize::from(copied(ev));
            skipped_sources.extend(skipped_source(ev));
        }
        Outcomes {
            written: (summary.converted - summary.validation_failed) as usize,
            copied: copies,
            // A failed check in place counts here and not under `current` (`Terminal::from_event`); it wrote nothing.
            failed: (summary.failed + summary.validation_failed + summary.checked_failed) as usize,
            current,
            kept,
            not_written,
            cancelled: summary.cancelled.len(),
            skipped_sources: skipped_sources.len(),
        }
    }

    /// The file of the last running row, for the Export button's progress hover.
    pub fn current_file(&self) -> Option<&str> {
        self.rows
            .iter()
            .rev()
            .find(|r| r.state == RowState::Running)
            .map(|r| r.path.as_str())
    }

    /// Drop the queued rows of `path` (a raw map packed into a recipe).
    fn drop_queued(&mut self, also: bool, path: &str) {
        let Some(keys) = self.by_path.remove(&(also, path.replace('\\', "/"))) else {
            return;
        };
        self.fresh_index();
        for key in keys {
            let at = (also, key);
            let Some(&i) = self.index.get(&at) else {
                continue;
            };
            let r = &self.rows[i];
            if r.state != RowState::Queued || !same_path(&r.path, path) {
                continue;
            }
            self.rows.remove(i);
            self.index.remove(&at);
            for later in self.index.values_mut().filter(|later| **later > i) {
                *later -= 1;
            }
        }
    }

    fn fresh_index(&mut self) {
        if std::mem::take(&mut self.index_stale) {
            self.reindex();
        }
    }

    fn row(&mut self, ev: &EngineEvent) -> Option<&mut Row> {
        self.fresh_index();
        let key = (self.is_also(ev), ev.job.clone()?);
        let i = match self.index.get(&key) {
            Some(&i) => i,
            None => {
                let path = ev.path.as_deref().unwrap_or_default().replace('\\', "/");
                let of_path = self.by_path.entry((key.0, path)).or_default();
                of_path.push(key.1.clone());
                self.index.insert(key.clone(), self.rows.len());
                self.rows.push(Row {
                    also: key.0,
                    job_key: key.1,
                    path: ev.path.clone().unwrap_or_default(),
                    state: RowState::Queued,
                    warnings: vec![],
                });
                self.rows.len() - 1
            }
        };
        Some(&mut self.rows[i])
    }

    fn reindex(&mut self) {
        #[cfg(test)]
        REINDEXES.with(|n| n.set(n.get() + 1));
        self.index = self
            .rows
            .iter()
            .enumerate()
            .map(|(i, r)| ((r.also, r.job_key.clone()), i))
            .collect();
    }

    /// A row for a job that runs: its path is the input the engine reports for the run, which for a packed output
    /// replaces the pre-packed file's path of an earlier `PACK-CONFLICT` skip.
    fn run_row(&mut self, ev: &EngineEvent, state: RowState) {
        let path = ev.path.clone();
        if let Some(r) = self.row(ev) {
            r.state = state;
            if let Some(p) = path {
                r.path = p;
            }
        }
    }

    pub fn on_event(&mut self, ev: EngineEvent) {
        self.on_event_at(ev, Instant::now());
    }

    /// [`Self::on_event`] with the clock given, so the pace can be tested.
    pub fn on_event_at(&mut self, mut ev: EngineEvent, now: Instant) {
        if let EventKind::FileSkipped { not_written, .. } = &mut ev.kind {
            if let Some(refused) = not_written.take() {
                self.add_engine_row(*refused);
            }
        }
        // Progress and the like change no row; every other event may, and the Files list re-filters on a new revision.
        if !matches!(
            ev.kind,
            EventKind::Progress { .. } | EventKind::BatchStarted { .. }
        ) {
            self.revision = REV.fetch_add(1, Ordering::Relaxed);
        }
        let also = self.is_also(&ev);
        let primary_batch = !also;
        let terminal = Terminal::from_event(&ev.kind);
        match &ev.kind {
            EventKind::FileSkipped {
                kind: SkipKind::PackedSource,
                ..
            } => {
                // A raw map consumed by a recipe has no job of its own: drop the row its discovery made.
                if let Some(p) = ev.path.as_deref() {
                    self.drop_queued(also, p);
                }
            }
            EventKind::FileDiscovered { .. }
                if ev.job.as_ref().is_some_and(|j| self.outside(j, also)) => {}
            EventKind::FileDiscovered { output } => {
                self.row(&ev);
                self.note_output(&ev, output);
            }
            // An up-to-date derived output has only its source at discovery.
            EventKind::FilePlanned { job } => {
                self.note_output(&ev, &slash(&job.output.to_string_lossy()))
            }
            EventKind::FileStarted => self.run_row(&ev, RowState::Running),
            EventKind::FileDone {
                output,
                copied_from,
                ..
            } => {
                let passed = terminal == Some(Terminal::Written);
                let state = match copied_from {
                    Some(from) if passed => RowState::Copied(copied_name(output, from).into()),
                    _ => RowState::Done { passed },
                };
                self.run_row(&ev, state);
                self.note_output(&ev, output);
                if primary_batch {
                    self.finished_at(now);
                }
            }
            EventKind::FileSkipped { kind, reason, .. } => {
                let state = match kind {
                    SkipKind::UpToDate if terminal == Some(Terminal::Failed) => {
                        RowState::CheckFailed
                    }
                    SkipKind::UpToDate if terminal == Some(Terminal::Kept) => RowState::Kept,
                    SkipKind::UpToDate => RowState::UpToDate,
                    k => RowState::Skipped(*k, reason.clone()),
                };
                // A skip is not work: it counts in done/total but not in the files/s rate or the ETA. A check in
                // place (Note LG10) is: it reads and decodes the DDS.
                if let Some(r) = self.row(&ev) {
                    if terminal.is_some() || r.state.accepts_skip() {
                        r.state = state;
                    }
                }
                if primary_batch && reason.contains(CHECKED_IN_PLACE) {
                    self.finished_at(now);
                }
            }
            EventKind::FileFailed { error, .. } => {
                let e = error.clone();
                self.run_row(&ev, RowState::Failed(e));
                if primary_batch {
                    self.finished_at(now);
                }
            }
            EventKind::Warning(w) => {
                let w = w.clone();
                if let Some(r) = self.row(&ev) {
                    if !r.warnings.contains(&w) {
                        r.warnings.push(w);
                    }
                }
            }
            EventKind::BatchDone { cancelled, .. } => {
                if let Some(p) = self.pace.as_mut() {
                    p.stop(now);
                }
                let cancelled: HashSet<String> = cancelled.iter().map(|c| slash(c)).collect();
                for r in self.rows.iter_mut().filter(|r| {
                    matches!(r.state, RowState::Queued | RowState::Running)
                        && cancelled.contains(&slash(&r.path))
                }) {
                    r.state = RowState::Cancelled;
                }
            }
            // Audit lead 10: one Progress per mip per file is not kept (a 10k batch held ~120k); rows and pace never
            // read `events`, so only the saved JSON Lines report loses its progress lines.
            EventKind::Progress { .. } => return,
            _ => {}
        }
        if let (true, Some(key), Some(outcome)) = (primary_batch, ev.job.as_ref(), terminal) {
            let entry = self.primary_keys.entry(key.clone()).or_default();
            if entry.replace(outcome).is_none() {
                self.primary_finished += 1;
            }
        }
        self.events.push(ev);
    }

    /// Every phase after the first batch is an Also folder's.
    fn is_also(&self, ev: &EngineEvent) -> bool {
        self.events
            .first()
            .is_some_and(|first| first.batch != ev.batch)
    }

    fn note_output(&mut self, ev: &EngineEvent, output: &str) {
        let also = self.is_also(ev);
        if let Some(k) = &ev.job {
            let of = if also {
                &mut self.also_outputs
            } else {
                &mut self.outputs
            };
            of.insert(k.clone(), output.to_string());
        }
    }

    fn finished_at(&mut self, now: Instant) {
        if let Some(p) = self.pace.as_mut() {
            p.finished(now);
        }
    }

    /// Note HF9: job key `k` is a texture outside the run: its own key, or an Also phase's `<folder>/<key>`.
    fn outside(&self, k: &str, also: bool) -> bool {
        let k = k.to_lowercase();
        if !also {
            return self.outside_run.contains(&k);
        }
        k.split_once('/').is_some_and(|(folder, rest)| {
            self.also_prefixes.iter().any(|p| p == folder) && self.outside_run.contains(rest)
        })
    }

    /// Note HF9: drop the rows that never started whose texture is outside the run. A queued row of a texture in the
    /// run stays, to end as "not run".
    pub(crate) fn drop_unstarted(&mut self) {
        let before = self.rows.len();
        let outside: Vec<bool> = self
            .rows
            .iter()
            .map(|r| self.outside(&r.job_key, r.also))
            .collect();
        let mut i = 0;
        self.rows.retain(|r| {
            i += 1;
            r.state != RowState::Queued || !outside[i - 1]
        });
        if self.rows.len() != before {
            self.index_stale = true;
            self.revision = REV.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Note CN: end every row still queued or running when an Also export ends: failed with `why` ("not run: …"),
    /// else cancelled after a cancel, else failed "not run".
    pub fn end_unfinished(&mut self, cancelled: bool, why: Option<&str>) {
        let state = match why {
            Some(w) => RowState::Failed(format!("not run: {w}")),
            None if cancelled => RowState::Cancelled,
            None => RowState::Failed("not run".into()),
        };
        let mut any = false;
        for r in self
            .rows
            .iter_mut()
            .filter(|r| matches!(r.state, RowState::Queued | RowState::Running))
        {
            r.state = state.clone();
            any = true;
        }
        if any {
            self.revision = REV.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// File labels grouped by code, once per output in each phase.
    pub fn by_code(&self) -> BTreeMap<Code, Vec<String>> {
        let mut m: BTreeMap<Code, Vec<String>> = BTreeMap::new();
        let mut seen = HashSet::new();
        for r in &self.rows {
            for w in &r.warnings {
                if seen.insert((w.code, r.also, &r.job_key)) {
                    m.entry(w.code).or_default().push(r.label().into_owned());
                }
            }
        }
        m
    }

    pub fn to_jsonl(&self) -> String {
        self.events
            .iter()
            .filter_map(|e| serde_json::to_string(e).ok())
            .map(|l| l + "\n")
            .collect()
    }

    pub fn to_markdown(&self) -> String {
        let mut s = String::from("# Tessalith export report\n\n");
        if let Some(b) = &self.summary {
            let validation = match (self.validated, b.validation_failed) {
                (true, n) => format!("validation failed {n}"),
                (false, 0) => "not validated".to_string(),
                (false, n) => format!("validation failed {n} (complex types only)"),
            };
            let checked = if self.validated && b.checked > 0 {
                format!(
                    ", checked in place {} ({} failed)",
                    b.checked, b.checked_failed
                )
            } else {
                String::new()
            };
            let _ = write!(
                s,
                "Converted {}{}, up to date {}, skipped {}, failed {}, {validation}{checked}.\n\n",
                b.converted,
                copied_part(b.copied as usize),
                b.up_to_date,
                b.skipped,
                b.failed
            );
        }
        // Audit 08c-4: what the export did besides converting (a JSON not written or kept, the copies).
        if !self.notes.is_empty() {
            s += "## Export details\n\n";
            for n in &self.notes {
                let _ = writeln!(s, "- {n}");
            }
            s += "\n";
        }
        s += "## Warnings by code\n\n";
        for (code, keys) in self.by_code() {
            let _ = write!(s, "- **{}** ({}): ", code.as_str(), keys.len());
            for (i, key) in keys.iter().enumerate() {
                if i > 0 {
                    s += ", ";
                }
                s += key;
            }
            s.push('\n');
        }
        s += "\n## Files\n\n| Output | State |\n|---|---|\n";
        for r in &self.rows {
            let _ = writeln!(s, "| {} | {} |", r.label(), r.state.label());
        }
        s
    }
}

/// Note JA6: the export's kept outputs in GUI words (no `--ev`), naming only the counts above 0, or `None` when it kept
/// none. One of the export notes, so the Files tab and the Markdown report show it.
pub fn kept_note(s: &BatchSummary) -> Option<String> {
    let parts: Vec<String> = [
        (s.kept_older_encode, "from an older encode version"),
        (s.kept_lower_target, "at a higher quality target"),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, why)| format!("{n} kept {why}"))
    .collect();
    // An output kept for both reasons counts in both (JA6), so the summary cannot tell one output from two when both
    // counts are 1. Name the object only when it is known: "them" if a count is above 1, "it" if the one count is 1.
    let (a, b) = (s.kept_older_encode, s.kept_lower_target);
    let again = match (a.max(b), a + b) {
        (m, _) if m > 1 => " them",
        (_, 1) => " it",
        _ => "",
    };
    (!parts.is_empty()).then(|| {
        format!(
            "{}: tick Re-encode every output (Tools) to encode{again} again",
            parts.join(", ")
        )
    })
}

/// Review Focus 2: discovery skips everything under the output root, so the export folder must not be the opened
/// folder or contain it. A subfolder of the opened folder is fine. P19: one rule, the engine's (TA19 uses it too).
pub fn export_folder_problem(root: &Path, export: &Path) -> Option<String> {
    engine::also::export_folder_problem(root, export)
}

/// The `sdc convert` command that reproduces the export from the saved `sdc.toml` (M3a spec §2.5). The GUI plans
/// with High suggestions accepted (Note U3), so the command does too (audit 08c-2). Set edits in
/// `sdc-project.toml` and mesh evidence are not carried: the CLI reads neither. `--validate` follows the Validate
/// exported DDS setting as it is now (Note LG); like the rest of the command it is rebuilt from the current saved
/// state, not read from the export the Files tab shows.
pub fn cli_command(root: &Path, export: &Path, validate: bool) -> String {
    let q = |p: &Path| format!("\"{}\"", p.to_string_lossy().replace('\\', "/"));
    format!(
        "sdc convert {} --recursive -o {} --accept-suggestions high{}",
        q(root),
        q(export),
        if validate { " --validate" } else { "" }
    )
}

// ---- Task 5: progress line, Files filters and caches (DECISIONS AG35-AG37, AG39) ----

/// The files/s average looks back this far.
pub const RATE_WINDOW: Duration = Duration::from_secs(10);
/// No ETA before this many files have finished ...
pub const ETA_MIN_FILES: usize = 3;
/// ... or this much time has passed.
pub const ETA_MIN_TIME: Duration = Duration::from_secs(2);

/// The timing of one export: when it started and when each file finished. Every method takes the time as an argument
/// (the model passes `Instant::now()`), so the rules are tested with a fake clock.
#[derive(Debug, Clone)]
pub struct Pace {
    start: Instant,
    end: Option<Instant>,
    /// Finish times of the last `RATE_WINDOW`, oldest first.
    recent: VecDeque<Instant>,
}

impl Pace {
    pub fn new(start: Instant) -> Self {
        Pace {
            start,
            end: None,
            recent: VecDeque::new(),
        }
    }

    pub fn finished(&mut self, now: Instant) {
        self.recent.push_back(now);
        while self
            .recent
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) > RATE_WINDOW)
        {
            self.recent.pop_front();
        }
    }

    /// The export ended: the elapsed time stops.
    pub fn stop(&mut self, now: Instant) {
        self.end.get_or_insert(now);
    }

    pub fn elapsed(&self, now: Instant) -> Duration {
        self.end
            .unwrap_or(now)
            .saturating_duration_since(self.start)
    }

    /// Files finished per second over the last `RATE_WINDOW` (or since the start, while that is shorter).
    pub fn rate(&self, now: Instant) -> f64 {
        let span = self.elapsed(now).min(RATE_WINDOW).as_secs_f64();
        let n = self
            .recent
            .iter()
            .filter(|t| now.saturating_duration_since(**t) <= RATE_WINDOW)
            .count();
        if span <= 0.0 {
            0.0
        } else {
            n as f64 / span
        }
    }

    /// `None` until `ETA_MIN_FILES` have finished or `ETA_MIN_TIME` has passed, and while nothing finished lately.
    pub fn eta(&self, done: usize, total: usize, now: Instant) -> Option<Duration> {
        if done < ETA_MIN_FILES && self.elapsed(now) < ETA_MIN_TIME {
            return None;
        }
        let rate = self.rate(now);
        (rate > 0.0).then(|| Duration::from_secs_f64(total.saturating_sub(done) as f64 / rate))
    }

    /// `done/total · elapsed · files/s · ETA`; the ETA is left out while it is `None`.
    pub fn line(&self, done: usize, total: usize, now: Instant) -> String {
        let mut s = format!(
            "{done}/{total} · {} · {:.1} files/s",
            fmt_duration(self.elapsed(now)),
            self.rate(now)
        );
        if let Some(eta) = self.eta(done, total, now) {
            let _ = write!(s, " · ETA {}", fmt_duration(eta));
        }
        s
    }
}

/// `m:ss`, or `h:mm:ss` from an hour on; a fraction of a second rounds up (an ETA never reads 0:00 early).
pub fn fmt_duration(d: Duration) -> String {
    let s = d.as_secs_f64().ceil() as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// The drawer's two Files filters; both on means both must hold.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FileFilter {
    pub failed_only: bool,
    pub has_warnings: bool,
}

impl FileFilter {
    pub fn any(self) -> bool {
        self.failed_only || self.has_warnings
    }

    pub fn matches(self, m: &AppModel) -> impl Fn(&Row) -> bool + '_ {
        let open = has_open_warning(m);
        move |r| (!self.failed_only || r.state.is_failed()) && (!self.has_warnings || open(r))
    }
}

/// The revisions of the export, the items and the intended marks.
type RowRevs = (u64, u64, u64);

/// The visible row indices depend on the filter, the export, the live items and their intended marks.
#[derive(Default)]
pub struct FilesIndex {
    key: Option<(FileFilter, u64, u64, u64)>,
    indices: Vec<usize>,
    /// How many times the filter was computed (tests).
    pub computed: u32,
    /// The rows `counts` last found (failed, with open warnings, both), under `key` without its filter.
    counts: Option<(RowRevs, [usize; 3])>,
    /// How many times the counts were computed (tests).
    pub counted: u32,
}

impl FilesIndex {
    /// How many rows pass `f`.
    pub fn len(&mut self, m: &AppModel, f: FileFilter) -> usize {
        if !f.any() {
            return m.export.rows.len();
        }
        let key = (f, m.export.revision, m.items_rev(), m.doc_rev());
        if self.key != Some(key) {
            self.computed += 1;
            self.indices.clear();
            let matches = f.matches(m);
            self.indices
                .extend((0..m.export.rows.len()).filter(|&i| matches(&m.export.rows[i])));
            self.key = Some(key);
        }
        self.indices.len()
    }

    /// Note RJ2: how many rows a click on each filter (failed, with open warnings) would list beside `f`'s other one;
    /// for a filter that is on, how many it lists (HP4). `None` while there is no row (Note FI14: no counts of nothing
    /// before an export).
    pub fn counts(&mut self, m: &AppModel, f: FileFilter) -> Option<(usize, usize)> {
        if m.export.rows.is_empty() {
            return None;
        }
        let key = (m.export.revision, m.items_rev(), m.doc_rev());
        let [failed, warned, both] = match self.counts {
            Some((k, n)) if k == key => n,
            _ => {
                self.counted += 1;
                let failed = m.export.rows.iter().filter(|r| r.state.is_failed()).count();
                let (warned, both) = rows_with_open_warnings(m);
                self.counts = Some((key, [failed, warned, both]));
                [failed, warned, both]
            }
        };
        Some((
            if f.has_warnings { both } else { failed },
            if f.failed_only { both } else { warned },
        ))
    }

    /// The `i`th row that passes `f`; call [`Self::len`] first in the frame.
    pub fn row<'a>(&self, m: &'a AppModel, f: FileFilter, i: usize) -> Option<&'a Row> {
        let i = if f.any() { *self.indices.get(i)? } else { i };
        m.export.rows.get(i)
    }
}

/// A warning as a Files row's hover shows it: `CODE (severity): message`.
pub fn warning_line(w: &Warning) -> String {
    format!(
        "{} ({}): {}",
        w.code.as_str(),
        format!("{:?}", w.severity).to_lowercase(),
        w.message
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two reports of one file are one outcome: a failure wins over an earlier success, a later success over a failure,
    /// and the first success over the next. Files the disk keeps apart, or does not have, stay apart.
    #[test]
    fn a_file_reported_twice_has_one_outcome() {
        use engine::outcome::{FileKind, FileState as S};
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("a.json");
        let of = |path: &Path, state| FileOutcome::new(FileKind::Hair, None, path, state);
        let merged = |files: Vec<FileOutcome>| {
            let mut m = ExportModel::default();
            for f in files {
                m.take_in(Finishing {
                    files: vec![f],
                    ..Default::default()
                });
            }
            m.files
        };
        for (first, next, want) in [
            (S::Created, S::Current, S::Created),
            (S::Replaced, S::Failed, S::Failed),
            (S::Failed, S::Current, S::Current),
        ] {
            assert_eq!(
                merged(vec![of(&path, first), of(&path, next)]),
                [of(&path, want)]
            );
        }
        let absent = vec![
            of(&path, S::Failed),
            of(&d.path().join("A.json"), S::Failed),
        ];
        assert_eq!(merged(absent.clone()), absent);
    }

    /// Note HF9: an Also folder's name is cut from the keys of its own phase alone, so a primary key that starts
    /// with the same name keeps its row, which a Cancel before the file starts still needs.
    #[test]
    fn a_primary_discovery_is_never_cut_by_an_also_folder_name() {
        let mut m = ExportModel {
            outside_run: ["iron/x.dds".to_string()].into(),
            also_prefixes: vec!["armor".into()],
            ..Default::default()
        };
        for batch in ["first", "also"] {
            m.on_event(EngineEvent {
                schema: engine::events::EVENT_SCHEMA,
                seq: 0,
                ts: String::new(),
                batch: batch.into(),
                job: Some("armor/iron/x.dds".into()),
                set: None,
                path: Some("in/x.png".into()),
                kind: EventKind::FileDiscovered {
                    output: "out/x.dds".into(),
                },
            });
        }
        let rows: Vec<_> = m.rows.iter().map(|r| r.also).collect();
        assert_eq!(rows, [false], "the later phase's x is outside the run");
    }

    /// Note HF9 (review round 1, Minor 2): only queued rows of textures outside the run go; a queued row of one in
    /// the run stays to end as "not run".
    #[test]
    fn drop_unstarted_drops_only_rows_outside_the_run() {
        let row = |k: &str| Row {
            job_key: k.into(),
            path: k.into(),
            state: RowState::Queued,
            warnings: vec![],
            also: k.starts_with("Mod "),
        };
        let mut m = ExportModel {
            rows: vec![row("g/A"), row("g/b"), row("Mod Vanilla/g/a")],
            outside_run: ["g/a".to_string()].into(),
            also_prefixes: vec!["mod vanilla".into()],
            ..Default::default()
        };
        // The discovered rows use the same rule (final review M6): an Also phase's row gets none either.
        assert!(m.outside("Mod Vanilla/g/A", true) && !m.outside("Mod Vanilla/g/A", false));
        assert!(m.outside("g/a", false) && !m.outside("g/b", false));
        m.drop_unstarted();
        let left: Vec<&str> = m.rows.iter().map(|r| r.job_key.as_str()).collect();
        assert_eq!(left, ["g/b"]);
    }

    /// Each raw map of a packed file drops the row its discovery made, on the window's thread: the index of the rows
    /// is not built anew for any of them.
    #[test]
    fn a_packed_source_rebuilds_no_row_index() {
        for n in [100, 200] {
            let mut m = ExportModel::default();
            let of = |key: String, path: String, kind| {
                let mut e = event(0, &key, kind);
                e.path = Some(path);
                e
            };
            let found = || EventKind::FileDiscovered {
                output: "o.dds".into(),
            };
            for i in 0..n {
                m.on_event(of(format!("r{i}.dds"), format!("in/r{i}.png"), found()));
                m.on_event(of(format!("o{i}.dds"), format!("in/o{i}.png"), found()));
            }
            let before = REINDEXES.with(std::cell::Cell::get);
            for i in 0..n {
                let packed = EventKind::FileSkipped {
                    kind: SkipKind::PackedSource,
                    code: None,
                    reason: String::new(),
                    check_passed: None,
                    not_written: None,
                };
                // The engine names the packed output's job and the source's path, in the system's separators.
                m.on_event(of(format!("o{i}.dds"), format!("in\\r{i}.png"), packed));
                m.on_event(of(
                    format!("o{i}.dds"),
                    format!("in/o{i}.png"),
                    EventKind::FileStarted,
                ));
            }
            assert_eq!(REINDEXES.with(std::cell::Cell::get) - before, 0, "{n}");
            let rows: Vec<&str> = m.rows.iter().map(|r| r.job_key.as_str()).collect();
            let want: Vec<String> = (0..n).map(|i| format!("o{i}.dds")).collect();
            assert_eq!(rows, want);
            let running = |r: &Row| r.state == RowState::Running;
            assert!(m.rows.iter().all(running));
        }
    }

    fn event(seq: u64, key: &str, kind: EventKind) -> EngineEvent {
        EngineEvent {
            schema: engine::events::EVENT_SCHEMA,
            seq,
            ts: "2026-11-21T00:00:00.000Z".into(),
            batch: "b".into(),
            set: None,
            path: Some("a.png".into()),
            job: Some(key.into()),
            kind,
        }
    }

    /// An export model that discovered `a/x.dds` and then got `reason` as its up-to-date skip.
    fn up_to_date_with(reason: String) -> ExportModel {
        let mut m = ExportModel::default();
        let found = EventKind::FileDiscovered {
            output: "a/x.dds".into(),
        };
        m.on_event(event(0, "a/x.dds", found));
        let skip = EventKind::FileSkipped {
            kind: SkipKind::UpToDate,
            code: None,
            reason,
            check_passed: None,
            not_written: None,
        };
        m.on_event(event(1, "a/x.dds", skip));
        m
    }

    /// Note LG10: an output checked in place that failed is a failed row, in the Failed only filter, the
    /// Files counts and the report. One that passed, and a keep, are not.
    #[test]
    fn a_failed_check_in_place_is_a_failed_row() {
        use engine::api::{CHECKED_IN_PLACE, CHECKED_IN_PLACE_FAILED};
        let m = up_to_date_with(format!("up to date; {CHECKED_IN_PLACE_FAILED}"));
        assert_eq!(m.rows[0].state, RowState::CheckFailed);
        assert!(m.rows[0].state.is_failed());
        assert_eq!(m.rows[0].state.label(), "up to date, failed validation");
        let o = m.primary_outcomes(false);
        assert_eq!((o.failed, o.current), (1, 0));
        assert!(m
            .to_markdown()
            .contains("| a/x.dds | up to date, failed validation |"));

        let m = up_to_date_with(format!("up to date; {CHECKED_IN_PLACE}"));
        assert_eq!(m.rows[0].state, RowState::UpToDate);
        assert!(!m.rows[0].state.is_failed());
        let o = m.primary_outcomes(false);
        assert_eq!((o.failed, o.current), (0, 1));

        // A keep is never checked (Note LG11).
        let m = up_to_date_with("kept: x".into());
        assert_eq!(m.rows[0].state, RowState::Kept);
    }

    /// Note LG: in an Also phase a failed check in place counts once, under `failed` (from the summary), and not under
    /// `current` (the up-to-date event's terminal is `Failed`).
    #[test]
    fn an_also_phase_counts_a_failed_check_once() {
        use engine::api::CHECKED_IN_PLACE_FAILED;
        let mut m = ExportModel::default();
        // The first batch is the primary one; the phase below is another batch under the `v` folder.
        m.on_event(event(
            0,
            "a/p.dds",
            EventKind::FileDiscovered {
                output: "a/p.dds".into(),
            },
        ));
        let mut skip = event(
            1,
            "v/a/x.dds",
            EventKind::FileSkipped {
                kind: SkipKind::UpToDate,
                code: None,
                reason: format!("up to date; {CHECKED_IN_PLACE_FAILED}"),
                check_passed: None,
                not_written: None,
            },
        );
        skip.batch = "phase".into();
        m.on_event(skip);
        let summary = BatchSummary {
            up_to_date: 1,
            checked: 1,
            checked_failed: 1,
            ..Default::default()
        };
        let o = m.secondary_outcomes(&summary, Path::new("x/v"));
        assert_eq!((o.failed, o.current), (1, 0));
    }

    /// Note LG: with the switch off, a complex-type failure is still reported as one, and `not validated` says nothing
    /// was checked; with it on, the in-place checks are counted.
    #[test]
    fn the_report_shows_mandatory_failures_when_not_validating() {
        let mut m = ExportModel {
            validated: false,
            summary: Some(BatchSummary {
                validation_failed: 1,
                ..Default::default()
            }),
            ..Default::default()
        };
        let md = m.to_markdown();
        assert!(
            md.contains("validation failed 1 (complex types only)"),
            "{md}"
        );
        assert!(!md.contains("not validated"), "{md}");
        m.summary = Some(BatchSummary::default());
        assert!(m.to_markdown().contains("not validated"));
        m.validated = true;
        m.summary = Some(BatchSummary {
            checked: 2,
            checked_failed: 1,
            ..Default::default()
        });
        let md = m.to_markdown();
        assert!(md.contains("checked in place 2 (1 failed)"), "{md}");
        assert!(md.contains("validation failed 0"), "{md}");
    }
}
