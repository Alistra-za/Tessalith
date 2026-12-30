//! `sdc export` (Note PX): opens a project, checks it, runs the window's Export to its end and says what happened.
use super::super::also::phase_name;
use super::super::export::{ExportDetail, RowKind, RunDetail};
use super::super::export_mode::ExportMode;
use super::super::review::DiskState;
use super::super::{AppModel, Approvals, PLAN_CHANGED};
use super::check::{check, written};
use super::inventory::{inspect, stopped, Inspected};
use super::ready;
use engine::api::{BatchSummary, CancelToken, EvScope, CHECKED_IN_PLACE_FAILED};
use engine::command_wire::{
    ExportRequest, ExportResult, FromProgram, PlannedFile, RunPhase, RunTotals, ScanState,
    RESULT_SCHEMA,
};
use engine::events::{EngineEvent, EventKind, SkipKind};
use engine::inventory::OutputState;
use engine::manifest::output_key;
use engine::outcome::{FileKind, FileOutcome, FileState};
use engine::publish::{observe, path_key, Observation};
use engine::sets::set_id;
use engine::unmade::Why;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

const CANCELLED: &str = "The export was cancelled before it wrote a file";

/// Why an attempt started no run.
enum Stop {
    Cancelled,
    /// The project changed between the look at it and the start.
    Changed,
    /// The exit code, and why.
    Refused(i32, String),
}

/// Runs `req` with `m`, a model no folder was opened in yet. `send` gets each event of the run as the engine gave it, and
/// how far the command is. Exit code 0 needs a run that started and reached its end.
pub fn export(
    m: &mut AppModel,
    req: &ExportRequest,
    cancel: CancelToken,
    send: &mut dyn FnMut(FromProgram),
) -> ExportResult {
    let r = result(m, req, cancel.clone(), send);
    cancelled_dry_run(req, &cancel).unwrap_or(r)
}

/// What a dry run ends with once it is cancelled, whatever was found by then: a plan that was cut short would read as all
/// there is. `None` when `req` is no dry run or not cancelled.
pub fn cancelled_dry_run(req: &ExportRequest, cancel: &CancelToken) -> Option<ExportResult> {
    (req.dry_run && cancel.is_cancelled()).then(|| ExportResult {
        exit_code: 1,
        message: Some(CANCELLED.into()),
        ..nothing_yet(req)
    })
}

fn result(
    m: &mut AppModel,
    req: &ExportRequest,
    cancel: CancelToken,
    send: &mut dyn FnMut(FromProgram),
) -> ExportResult {
    let mut r = nothing_yet(req);
    let refused = if !req.folder.is_dir() {
        Some((2, format!("There is no folder {}", req.folder.display())))
    } else if cancel.is_cancelled() {
        Some((1, CANCELLED.to_string()))
    } else {
        None
    };
    if let Some((code, why)) = refused {
        (r.exit_code, r.message) = (code, Some(why));
        return r;
    }
    let ev = if !req.ev {
        EvScope::Off
    } else if req.flags.property.is_empty() {
        EvScope::All
    } else {
        let groups = req
            .flags
            .property
            .iter()
            .map(|s| s.parse())
            .collect::<Result<_, _>>();
        match groups.and_then(EvScope::matching) {
            Ok(scope) => scope,
            Err(why) => {
                r.exit_code = 2;
                r.message = Some(why);
                return r;
            }
        }
    };
    let (to, events) = channel();
    m.export_mode = Some(ExportMode {
        out: req.out.clone(),
        cancel: cancel.clone(),
        events: Some(to),
        foreign: req.overwrite_foreign,
        ev,
        settings: match super::super::export_mode::ExportSettings::try_from(&req.settings) {
            Ok(mut settings) => {
                settings.files = req.files.iter().map(|p| path_key(p)).collect();
                settings
            }
            Err(why) => {
                r.exit_code = 2;
                r.message = Some(why);
                return r;
            }
        },
        flags: req.flags.clone(),
        approvals: Approvals::new(),
    });
    let mut c = Export {
        m,
        req,
        cancel: &cancel,
        events,
        send,
        said: None,
    };
    let files = ["sdc.toml", "sdc-project.toml"].map(|name| req.folder.join(name));
    let look = |stoppable: bool| -> Result<Vec<Observation>, Stop> {
        let one = |p: &PathBuf| match stoppable && cancel.is_cancelled() {
            true => Err(Stop::Cancelled),
            false => Ok(observe(p)),
        };
        files.iter().map(one).collect()
    };
    let mut read = vec![];
    let mut attempt = |r: &mut ExportResult| {
        read = look(true)?;
        c.attempt(r, &|| Ok(look(true)? == read))
    };
    let mut end = attempt(&mut r);
    // Once more, from the start: the choices, blocks and approvals are those of the files as they are then.
    if matches!(end, Err(Stop::Changed)) {
        r = nothing_yet(req);
        end = attempt(&mut r);
        if matches!(end, Err(Stop::Changed)) {
            // What this try found is of files that are gone too.
            r = nothing_yet(req);
        }
    }
    if !matches!(end, Err(Stop::Cancelled)) {
        // A run that was cancelled still says what changed under it.
        if let Ok(now) = look(req.dry_run) {
            let changed = files.iter().zip(read.into_iter().zip(now));
            let changed = changed.filter(|(_, (read, now))| read != now);
            r.changed_on_disk = changed.map(|(p, _)| p.clone()).collect();
        }
    }
    match end {
        Ok(_) if req.dry_run => {}
        Ok(skipped) => ended(&mut r, m, skipped, &cancel),
        Err(stop) => {
            let (code, why) = match stop {
                Stop::Refused(code, why) => (code, why),
                Stop::Cancelled => (1, CANCELLED.into()),
                Stop::Changed => (
                    1,
                    "Nothing was exported: the project's files changed while the export started, and again at the \
                     second try. Run it again when nothing else writes them"
                        .into(),
                ),
            };
            (r.exit_code, r.message) = (code, Some(why));
        }
    }
    r
}

/// The result of an export that ended (exit 3) before it had anything to say.
pub fn nothing_yet(req: &ExportRequest) -> ExportResult {
    ExportResult {
        schema: RESULT_SCHEMA,
        command: "export".into(),
        exit_code: 3,
        message: None,
        project: req.folder.clone(),
        roots: vec![],
        dry_run: req.dry_run,
        validated: false,
        run: RunTotals::None,
        blocks: vec![],
        questions: vec![],
        files: vec![],
        omissions: vec![],
        record_failures: vec![],
        planned: vec![],
        entries: vec![],
        choices: vec![],
        settings: vec![],
        skipped_settings: vec![],
        notes: vec![],
        recovery: vec![],
        recovery_unread: vec![],
        nif_drafts: vec![],
        scan: ScanState::None,
        changed_on_disk: vec![],
    }
}

struct Export<'a> {
    m: &'a mut AppModel,
    req: &'a ExportRequest,
    cancel: &'a CancelToken,
    events: Receiver<EngineEvent>,
    send: &'a mut dyn FnMut(FromProgram),
    /// The last progress sent.
    said: Option<(RunPhase, usize, usize)>,
}

impl Export<'_> {
    /// One export from the opened folder on. `Ok`: its run started and ended, and whether it left undecided textures out;
    /// or the plan of a dry run is in `r`, with its exit code.
    /// `unchanged`: the two toml files are still as they were before this call.
    fn attempt(
        &mut self,
        r: &mut ExportResult,
        unchanged: &dyn Fn() -> Result<bool, Stop>,
    ) -> Result<bool, Stop> {
        self.go_on()?;
        self.m.open_folder(self.req.folder.clone());
        self.m.refresh_known_paths();
        self.settle(RunPhase::Opening)?;
        if !self.req.files.is_empty() && !self.m.plan_failed {
            // Open Review before polling again: an idle scope ends on the next poll.
            self.m
                .select_export_files(&self.req.files)
                .map_err(|why| Stop::Refused(2, why))?;
        }
        self.m.open_review();
        self.settle(RunPhase::Checking)?;
        let seen = inspect(self.m, self.cancel).map_err(|_| Stop::Cancelled)?;
        self.check(r, &seen)?;
        if self.req.dry_run {
            self.plan(r, &seen)?;
            return match unchanged()? {
                true => Ok(false),
                false => Err(Stop::Changed),
            };
        }
        // Said before the last look at the files, so that nothing but the press follows that look.
        self.progress(RunPhase::Converting);
        let same = unchanged()?;
        self.go_on()?;
        if !same {
            return Err(Stop::Changed);
        }
        let skipped = self.m.undecided() > 0;
        self.press(&seen)?;
        // The worker has the command's token, so a cancel ends the run itself and what it wrote is recorded.
        loop {
            self.progress(match self.m.export.detail {
                None => RunPhase::Converting,
                Some(_) => RunPhase::Finishing,
            });
            if self.m.export_finished() {
                return Ok(skipped);
            }
            self.m.poll();
            for e in self.events.try_iter() {
                (self.send)(FromProgram::Event(Box::new(e)));
            }
            if !self.m.export_finished() {
                std::thread::sleep(POLL);
            }
        }
    }

    fn go_on(&self) -> Result<(), Stop> {
        match self.cancel.is_cancelled() {
            true => Err(Stop::Cancelled),
            false => Ok(()),
        }
    }

    /// Polls until nothing is under way that could change the export.
    fn settle(&mut self, phase: RunPhase) -> Result<(), Stop> {
        loop {
            self.progress(phase);
            self.go_on()?;
            self.m.poll();
            // A worker that panicked may never let the model settle. `check` tells a failed plan.
            if let Some(why) = self.m.take_error().filter(|_| !self.m.plan_failed) {
                return Err(Stop::Refused(3, why));
            }
            let selecting = phase == RunPhase::Opening && !self.req.files.is_empty();
            if (selecting && self.m.plan_settled()) || (!selecting && self.m.settled()) {
                return self.go_on();
            }
            std::thread::sleep(POLL);
        }
    }

    fn progress(&mut self, phase: RunPhase) {
        let (done, total) = match phase {
            RunPhase::Opening | RunPhase::Checking => self.m.plan_progress.unwrap_or_default(),
            RunPhase::Converting | RunPhase::Finishing => self.m.export.progress(),
        };
        if self.said.replace((phase, done, total)) != Some((phase, done, total)) {
            (self.send)(FromProgram::Progress { phase, done, total });
        }
    }

    /// What the settled model says of the project, and whether that stops the export.
    fn check(&mut self, r: &mut ExportResult, seen: &Inspected) -> Result<(), Stop> {
        let m = &*self.m;
        let checked = check(m, seen);
        // A cancelled check has a part of its lists.
        self.go_on()?;
        r.roots = written(m);
        r.choices = m.choices_made();
        if m.export_scope().is_some() {
            r.choices
                .retain(|choice| m.item(&choice.key).is_some_and(|i| m.item_in_run(i)));
        }
        // One that waits for a choice stops the export, and `usage` says it.
        let other = m.skipped_settings();
        let other = other.iter().filter(|s| s.ask().is_none());
        let skipped = m.project_cleaned.skipped.iter().chain(other);
        r.skipped_settings = skipped.map(|s| s.text()).collect();
        r.blocks = checked.blocks;
        r.questions = checked.questions;
        r.recovery = checked.recovery;
        r.recovery_unread = checked.recovery_unread;
        r.nif_drafts = checked.nif_drafts;
        r.scan = checked.scan;
        r.notes = checked.notes;
        if m.keep_shared_json() {
            r.notes.push("PGPatcher JSON left unchanged. A set without an entry gets one on the next export without --preset or --target.".into());
        }
        if self.req.dry_run {
            r.notes.extend_from_slice(&seen.notices);
        }
        let stop = |code, why: &str| Err(Stop::Refused(code, why.to_string()));
        if let Some(why) = checked.usage {
            return stop(2, &why);
        }
        if m.plan_failed {
            let why = r.blocks.first().map_or("Planning failed", |b| &b.text);
            return stop(m.plan_exit_code.unwrap_or(3), why);
        }
        if !r.blocks.is_empty() {
            return stop(1, "Nothing was exported: correct what blocks the export");
        }
        if !r.questions.is_empty() && !self.req.accept_questions && !self.req.dry_run {
            return stop(
                1,
                "Nothing was exported: questions are open. Answer them, or pass --accept-questions",
            );
        }
        Ok(())
    }

    /// What the run would do, and the code it would end with (Note PX34).
    fn plan(&self, r: &mut ExportResult, seen: &Inspected) -> Result<(), Stop> {
        let m = &*self.m;
        let stopped = || stopped(m, self.cancel);
        (r.planned, r.entries) = ready::plan(m, seen, &stopped).ok_or(Stop::Cancelled)?;
        r.notes
            .extend(m.unreadable.iter().map(|w| w.message.clone()));
        let stays = |f: &PlannedFile| {
            use OutputState::{Current, DecidedByRun, WillWrite};
            !matches!(f.state, WillWrite { .. } | Current | DecidedByRun(_))
        };
        let open = !r.questions.is_empty() && !self.req.accept_questions;
        if open {
            let why = "Questions are open. Answer them, or pass --accept-questions";
            r.message = Some(why.into());
        }
        let lacks = r.entries.iter().any(|e| e.failed);
        let short = lacks || !m.unreadable.is_empty() || m.undecided() > 0;
        r.exit_code = i32::from(open || short || r.planned.iter().any(stays));
        Ok(())
    }

    /// Review's Export. `Ok`: the run has started.
    fn press(&mut self, seen: &Inspected) -> Result<(), Stop> {
        if let Some(mode) = self.m.export_mode.as_mut().filter(|mode| mode.foreign) {
            mode.approvals = approvals(seen);
        }
        self.m.export_from_review();
        if self.m.export.running.is_some() {
            return Ok(());
        }
        self.go_on()?;
        if self.m.status_note.as_deref() == Some(PLAN_CHANGED) {
            return Err(Stop::Changed);
        }
        let why = self.m.take_error().or_else(|| self.m.review_gate().err());
        let why = why.unwrap_or_else(|| self.m.status_line.clone());
        Err(Stop::Refused(
            1,
            format!("Nothing was exported: the export did not start: {why}"),
        ))
    }
}

/// How long the loops sleep between two polls.
const POLL: Duration = Duration::from_millis(10);

/// What `--overwrite-foreign` lets the finishers replace: the bytes the look saw, at the path it saw them. The engine gets
/// its own scope.
pub(super) fn approvals(seen: &Inspected) -> Approvals {
    let theirs = seen.json.iter().filter(|f| f.state == DiskState::Edited);
    let approval = theirs.filter_map(|f| {
        let sha = f.sha256.clone()?;
        Some((path_key(&f.path), (f.path.clone(), sha)))
    });
    approval.collect()
}

/// The run started and ended. `skipped`: it left undecided textures out.
fn ended(r: &mut ExportResult, m: &mut AppModel, skipped: bool, cancel: &CancelToken) {
    let detail = m.export.detail.take().unwrap_or_default();
    let code = detail.exit_code();
    r.validated = m.export.validated;
    let (files, unread) = dds(m, &detail, &r.roots);
    r.files = files;
    r.files.append(&mut m.export.files);
    r.omissions = std::mem::take(&mut m.export.omissions);
    r.record_failures = std::mem::take(&mut m.export.record_failures);
    r.notes.append(&mut m.export.notes);
    r.message = match (&detail.failed, &detail.run) {
        (Some(f), _) => Some(f.message.clone()),
        (None, Some(RunDetail::Also(s))) => s
            .error
            .as_ref()
            .map(|(phase, why, _)| format!("The {} phase failed: {why}", phase_name(*phase))),
        _ => None,
    };
    // A panic of another worker while the export ran.
    r.notes.extend(
        m.take_error()
            .filter(|said| r.message.as_ref() != Some(said)),
    );
    r.run = totals(detail);
    let lacks = r.files.iter().any(|f| f.state.is_failure())
        || r.omissions.iter().any(|o| o.failure)
        || !r.record_failures.is_empty()
        || skipped
        || unread;
    // Read last: neither the engine nor the finishers know of a cancel that came after their part.
    let cancelled = cancel.is_cancelled();
    if cancelled && r.message.is_none() {
        r.message = Some("The export was cancelled".into());
    }
    r.exit_code = match code {
        2 | 3 => code,
        _ if cancelled || lacks => 1,
        _ => code,
    };
}

fn totals(detail: ExportDetail) -> RunTotals {
    let also = |run| match run {
        Some(RunDetail::Also(s)) => Some(s.into()),
        _ => None,
    };
    match (detail.failed, detail.run) {
        (Some(f), run) => RunTotals::Stopped {
            exit_code: f.exit_code,
            message: f.message,
            unmade: f.unmade,
            lines: f.lines,
            also: also(run),
        },
        (None, Some(RunDetail::Plain { summary, lines, .. })) => RunTotals::Plain {
            summary: summary.into(),
            lines,
        },
        (None, Some(RunDetail::Also(s))) => RunTotals::Also(s.into()),
        (None, None) => RunTotals::None,
    }
}

/// The DDS files of the run in the folders `roots`, by path, and whether a folder or file of the project could not be read,
/// which the totals name. Only the events say which files were written or were up to date; the engine's lists have the
/// others. An undecided texture has no row: it is a question.
fn dds(m: &AppModel, detail: &ExportDetail, roots: &[PathBuf]) -> (Vec<FileOutcome>, bool) {
    // By whether the PBR phase said it: the keys of an Also folder start with its name, which a folder of the
    // project can have too.
    let mut failed_sets: HashMap<(bool, &str), &str> = HashMap::new();
    let pbr_batch = m.export.events.first().map(|e| &e.batch);
    let mut unread = false;
    let mut planned: HashMap<(&str, &str), &Path> = HashMap::new();
    let mut set_keys: HashMap<&Path, &str> = HashMap::new();
    let mut rows: BTreeMap<&Path, (FileState, Option<String>)> = BTreeMap::new();
    for e in &m.export.events {
        let Some(key) = &e.job else {
            continue;
        };
        // Two folders can have one key, and each has a batch of its own.
        let at = (e.batch.as_str(), key.as_str());
        let (state, valid) = match &e.kind {
            EventKind::FilePlanned { job } => {
                planned.insert(at, &job.output);
                set_keys.insert(&job.output, &job.set_key);
                continue;
            }
            // One that fails before it is planned has no other event with its set.
            EventKind::FileFailed { .. } => {
                let at = (Some(&e.batch) == pbr_batch, key.as_str());
                failed_sets.extend(e.set.as_deref().map(|set| (at, set)));
                continue;
            }
            EventKind::FileDone { validation, .. } => (FileState::Written, validation.passed),
            EventKind::FileSkipped {
                kind: SkipKind::UpToDate,
                reason,
                ..
            } => (
                FileState::Current,
                !reason.ends_with(CHECKED_IN_PLACE_FAILED),
            ),
            _ => continue,
        };
        // The event's own path is a text, which can't hold every name.
        if let Some(path) = planned.get(&at) {
            rows.insert(path, (state, (!valid).then(|| "failed validation".into())));
        }
    }
    let kept = m.export.not_written.iter();
    for row in kept.filter(|r| r.kind == RowKind::Dds) {
        let why = row.entry.reason.to_string();
        rows.insert(&row.entry.path, (FileState::Kept, Some(why)));
    }
    let (phases, stopped): (Vec<&BatchSummary>, _) = match &detail.run {
        Some(RunDetail::Plain { summary, .. }) => (vec![summary], &[][..]),
        Some(RunDetail::Also(s)) => (s.phases.iter().map(|(_, s)| s).collect(), &s.unmade[..]),
        None => (vec![], &[][..]),
    };
    let roots = roots.iter().filter_map(|r| Some((r, m.planned_root(r)?)));
    let roots: Vec<(&PathBuf, PathBuf)> = roots.collect();
    // The keys of the folders behind the first start with the folder's name.
    let failed_set = |path: &Path| {
        roots.iter().enumerate().find_map(|(i, (folder, root))| {
            let key = output_key(root, path);
            let name = folder.file_name().filter(|_| i > 0);
            let key = name.map_or(key.clone(), |n| format!("{}/{key}", n.to_string_lossy()));
            failed_sets.get(&(i == 0, key.as_str())).copied()
        })
    };
    let failed = detail.failed.iter().flat_map(|f| &f.unmade);
    let unmade = phases.iter().flat_map(|s| &s.unmade);
    for u in unmade.chain(stopped).chain(failed) {
        let state = match u.why {
            Why::NotRun if u.is_cancelled() => FileState::Cancelled,
            Why::Failed | Why::Recipe | Why::NotRun => FileState::Failed,
            Why::Unreadable => {
                unread = true;
                continue;
            }
            Why::NotConverted | Why::LeftOut => continue,
        };
        if let Some(path) = &u.output {
            if let Some(set) = failed_set(path) {
                set_keys.entry(path).or_insert(set);
            }
            rows.insert(path, (state, Some(u.reason.clone())));
        }
    }
    for (_, path) in phases.iter().flat_map(|s| &s.cancelled_to) {
        rows.insert(path, (FileState::Cancelled, Some("cancelled".into())));
    }
    // A set's key starts with the output root of its folder.
    let id = |key: &str| (roots.iter().map(|(_, r)| set_id(r, key))).find(|id| id != key);
    let row = |(path, (state, why)): (&Path, _)| FileOutcome {
        kind: FileKind::Dds,
        set: set_keys.get(path).and_then(|key| id(key)),
        path: path.to_path_buf(),
        state,
        why,
    };
    (rows.into_iter().map(row).collect(), unread)
}
