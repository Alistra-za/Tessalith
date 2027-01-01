//! A manual command opens no project or window. The engine owns discovery, inventory and publication.
use super::super::export_mode::ExportSettings;
use super::run::{cancelled_dry_run, check_inputs, ev_scope, nothing_yet};
use engine::api::{
    BatchRequest, CancelToken, Engine, EngineError, OverwriteScope, Stopped,
    CHECKED_IN_PLACE_FAILED,
};
use engine::command_wire::{
    ExportRequest, ExportResult, FromProgram, Manual, PlannedFile, RunTotals,
};
use engine::events::{new_batch_id, EngineEvent, EventKind, EventSink, Reporter, SkipKind};
use engine::inventory::inventory;
use engine::outcome::{FileKind, FileOutcome, FileState};
use engine::session::AnalysisCache;
use engine::unmade::Why;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{mpsc, Arc};

fn request(req: &ExportRequest, mode: Manual) -> Result<(BatchRequest, Option<PathBuf>), String> {
    let s = ExportSettings::try_from(&req.settings)?;
    mode.check(
        req.out.as_deref(),
        req.save,
        req.accept_questions,
        &s.set,
        &req.files,
    )?;
    let out = req.out.clone().ok_or("--manual needs -o")?;
    // No common input root. In particular, don't take the first folder's textures prefix.
    let mut batch = BatchRequest::with_target(vec![], out, s.target);
    batch.inputs.clone_from(&req.files);
    batch.manual = Some(mode);
    batch.project_config_inline = Some(Default::default());
    batch.user_config = engine::presets::user_config_path();
    batch.user_presets = engine::presets::user_presets_dir();
    batch.targets_dir = s.targets_dir;
    batch.command_targets = Some(s.command_targets);
    batch.preset = s.preset;
    batch.preset_files.extend(s.preset_file.iter().cloned());
    batch
        .preset_files
        .extend_from_slice(&req.flags.preset_files);
    batch.allow.clone_from(&req.flags.allow);
    batch.on_existing = req.flags.on_existing;
    batch.overrides = s.set;
    batch.recursive = true;
    batch.validate = req.flags.validate;
    batch.jobs = req.flags.jobs;
    batch.mem_budget = req.flags.mem_budget;
    batch.ev = ev_scope(req)?;
    if req.overwrite_foreign {
        batch.overwrite = OverwriteScope::Foreign;
    }
    Ok((batch, s.preset_file))
}

struct Channel(mpsc::Sender<Box<EngineEvent>>);
impl EventSink for Channel {
    fn emit(&self, event: &EngineEvent) {
        let _ = self.0.send(Box::new(event.clone()));
    }
}

pub fn manual(
    req: &ExportRequest,
    mode: Manual,
    cancel: &CancelToken,
    send: &mut dyn FnMut(FromProgram),
) -> ExportResult {
    if let Some(r) = super::run::refused(req, true) {
        return r;
    }
    let mut r = nothing_yet(req);
    let mut run = || -> Result<(), Stopped> {
        let (batch, preset) = request(req, mode).map_err(EngineError::Usage)?;
        let engine = Engine::new()?;
        r.roots.push(batch.output_root.clone());
        if req.dry_run {
            let list = inventory(&engine, &AnalysisCache::default(), batch, None, cancel)?;
            r.target = Some(list.target.id());
            r.target_name = list.target.rules().map(|r| r.name.clone());
            check_inputs(
                &req.flags,
                preset.as_ref(),
                list.outputs.iter().map(|o| &o.output),
            )
            .map_err(EngineError::Usage)?;
            let mut short = !list.unread.is_empty();
            r.notes = list.notices;
            r.notes.extend(list.unread);
            for row in list.outputs {
                short |= !row.state.succeeds(FileKind::Dds);
                r.planned.push(PlannedFile {
                    kind: FileKind::Dds,
                    phase: row.phase,
                    set: None,
                    source: Some(row.source),
                    root: row.root,
                    output: row.output,
                    state: row.state,
                });
            }
            r.exit_code = i32::from(short);
            return Ok(());
        }

        let (tx, rx) = mpsc::channel();
        let mut paths = BTreeMap::new();
        let mut files = BTreeMap::new();
        let (summary, lines) = std::thread::scope(|s| {
            let worker = s.spawn(move || -> Result<_, Stopped> {
                let rep = Reporter::new(Arc::new(Channel(tx)), new_batch_id());
                let mut plan = engine.plan(batch, &rep, cancel)?;
                check_inputs(
                    &req.flags,
                    preset.as_ref(),
                    plan.jobs.iter().map(|j| &j.output),
                )
                .map_err(EngineError::Usage)?;
                let lines = std::mem::take(&mut plan.notices);
                Ok((engine.run_listed(plan, &rep, cancel)?, lines))
            });
            for event in rx {
                if let EventKind::BatchStarted {
                    target,
                    target_name,
                    ..
                } = &event.kind
                {
                    r.target = Some(target.clone());
                    r.target_name.clone_from(target_name);
                }
                if let Some(key) = &event.job {
                    let state = match &event.kind {
                        EventKind::FilePlanned { job } => {
                            paths.insert(key.clone(), job.output.clone());
                            None
                        }
                        EventKind::FileDone { validation, .. } => {
                            Some((FileState::Written, validation.passed))
                        }
                        EventKind::FileSkipped {
                            kind: SkipKind::UpToDate,
                            reason,
                            ..
                        } => Some((
                            FileState::Current,
                            !reason.ends_with(CHECKED_IN_PLACE_FAILED),
                        )),
                        _ => None,
                    };
                    if let (Some((state, valid)), Some(path)) = (state, paths.get(key)) {
                        let row = FileOutcome::new(FileKind::Dds, None, path, state);
                        files.insert(
                            path.clone(),
                            if valid {
                                row
                            } else {
                                row.because("failed validation")
                            },
                        );
                    }
                }
                send(FromProgram::Event(event));
            }
            worker
                .join()
                .unwrap_or_else(|p| std::panic::resume_unwind(p))
        })?;
        r.validated = req.flags.validate;
        r.exit_code = summary.exit_code();
        let mut row = |path: &std::path::Path, state, why: String| {
            files.insert(
                path.to_owned(),
                FileOutcome::new(FileKind::Dds, None, path, state).because(why),
            );
        };
        for kept in &summary.not_written {
            row(&kept.path, FileState::Kept, kept.reason.to_string());
        }
        for u in &summary.unmade {
            if u.why == Why::Unreadable {
                r.notes.push(u.reason.clone());
                r.exit_code = 1;
            } else if engine::outcome::ExportRow::Unmade(u).skipped_existing() {
                if let Some(path) = &u.output {
                    row(path, FileState::Kept, u.reason.clone());
                }
            } else if matches!(u.why, Why::Failed | Why::NotRun | Why::Recipe) {
                let Some(path) = &u.output else {
                    continue;
                };
                let state = if u.is_cancelled() {
                    FileState::Cancelled
                } else {
                    FileState::Failed
                };
                row(path, state, u.reason.clone());
            }
        }
        for (_, path) in &summary.cancelled_to {
            row(path, FileState::Cancelled, "cancelled".into());
        }
        r.files = files.into_values().collect();
        r.run = RunTotals::Plain {
            summary: summary.into(),
            lines,
        };
        Ok(())
    };
    if let Err(stopped) = run() {
        r.exit_code = stopped.error.exit_code();
        let message = stopped.error.to_string();
        r.message = Some(message.clone());
        r.run = RunTotals::Stopped {
            exit_code: r.exit_code,
            message,
            unmade: stopped.unmade,
            lines: stopped.lines,
            also: None,
        };
    }
    if cancel.is_cancelled() {
        r.exit_code = 1;
        r.message = Some("The export was cancelled".into());
    }
    cancelled_dry_run(req, cancel).unwrap_or(r)
}
