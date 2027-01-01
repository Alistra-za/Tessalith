//! Batch execution, publication and cleanup, and run events.

use super::budget::{budget_limit, job_bytes, thread_pool, Admitted, Budget, ProfileCall};
use super::current::{
    at_verdict, claim_spec, classify_ready_jobs, due_check, ready_verdict, scope_verdict, scoped,
    ClaimInput, Ownership, Presence,
};
use super::error::{lock, panic_message, CancelToken, EngineError};
use super::plan::{
    BatchSummary, Plan, Stopped, CHECKED_IN_PLACE, CHECKED_IN_PLACE_FAILED, SKIPPED_EXISTING,
};
use super::request::{BatchRequest, OnExisting, PreviewVerdict};
use super::settings::Engine;
use crate::codes::{Code, Warning};
use crate::config::*;
use crate::encode::Bc7Route;
use crate::ev_scope::EvScope;
use crate::events::{EventKind, Reporter, SkipKind, Stage};
use crate::manifest::{
    output_key, record_path, slash, Bc6hMaxNames, EncoderVersions, Manifest, ManifestEntry,
    PresetRef,
};
use crate::pipeline::{check_in_place, process_file, FileError, FileResult, FileTracker};
use crate::policy::*;
use crate::profile::{self, Stage as Timing};
use crate::publish::{observe, NotWritten, NotWrittenReason, Observation, Removed, Written};
use crate::reuse::Donors;
use crate::sources::Sources;
use crate::unmade::{outcome, Unmade};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
#[cfg(feature = "test-hooks")]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::Mutex;

/// Refuses to run a request that is only to be planned and looked at (`BatchRequest::plan_only`).
pub(crate) fn refuse_plan_only(req: &BatchRequest) -> Result<(), EngineError> {
    refuse_preview(req.plan_only)
}

fn refuse_preview(preview: bool) -> Result<(), EngineError> {
    if preview {
        return Err(EngineError::Usage(
            "this plan is only a preview and can't be exported; plan again for the export".into(),
        ));
    }
    Ok(())
}

/// The skip code of an unresolved job: its `SUG-LOW-CONFIDENCE` warning.
pub(crate) fn unresolved_code(job: &ResolvedJob) -> Code {
    job.warnings
        .iter()
        .map(|w| w.code)
        .find(|c| *c == Code::SugLowConfidence)
        .unwrap_or(Code::SugLowConfidence)
}

/// Note JA: one run-level line per reason `if-changed` kept outputs, so a run that keeps thousands reports them once.
/// `by_format` and `by_subtype` count the outputs kept for an older encode version.
fn kept_warnings(
    s: &BatchSummary,
    ev: &EvScope,
    by_format: &BTreeMap<Format, u32>,
    by_subtype: &BTreeMap<Subtype, u32>,
) -> Vec<Warning> {
    let outputs = |n: u32| {
        if n == 1 {
            "1 output was".to_string()
        } else {
            format!("{n} outputs were")
        }
    };
    let mut out = vec![];
    if s.kept_older_encode > 0 {
        let n = s.kept_older_encode;
        // The message lists the formats in `Format` order; the data maps come out sorted by id (serde_json has no
        // `preserve_order` here).
        let per = by_format
            .iter()
            .map(|(f, k)| format!("{} {k}", f.id()))
            .collect::<Vec<_>>()
            .join(", ");
        let them = if n == 1 { "it" } else { "them" };
        let how = match ev {
            EvScope::Off => {
                format!("; --ev re-encodes {them}, --ev --property <words> only the matching ones")
            }
            EvScope::Matching(_) => {
                let are = if n == 1 { "it is" } else { "they are" };
                format!("; {are} outside the --property scope")
            }
            // Unreachable: under `All` an output of an older encode version is re-encoded, never kept.
            EvScope::All => String::new(),
        };
        out.push(
            Warning::new(
                Code::OutKeptOlderEncode,
                format!(
                    "{} written by an older encode version and kept ({per}){how}",
                    outputs(n)
                ),
            )
            .with_data(serde_json::json!({
                "count": n,
                "by_format": by_format.iter().map(|(f, k)| (f.id(), *k)).collect::<BTreeMap<_, _>>(),
                "by_subtype": by_subtype.iter().map(|(t, k)| (t.id(), *k)).collect::<BTreeMap<_, _>>(),
            })),
        );
    }
    if s.kept_lower_target > 0 {
        let n = s.kept_lower_target;
        let them = if n == 1 { "it" } else { "them" };
        out.push(
            Warning::new(
                Code::OutKeptLowerTarget,
                format!(
                    "{} encoded at a higher quality target than asked and kept; --on-existing overwrite re-encodes {them}",
                    outputs(n)
                ),
            )
            .with_data(serde_json::json!({ "count": n })),
        );
    }
    out
}

/// The listed form of a kept output: why, and the hash seen there when it could be read.
fn not_written(output: &Path, reason: NotWrittenReason, observed: Observation) -> NotWritten {
    NotWritten {
        path: output.to_path_buf(),
        reason,
        disk_sha256: match observed {
            Observation::Present { sha256 } => Some(sha256),
            Observation::Absent | Observation::Unreadable(_) => None,
        },
        staged_left: None,
    }
}

// Note LY: an output that is not ours is kept and named, with why: `OUT-UNKNOWN-EXISTING` without a record,
// `OUT-CHANGED-EXISTING` with one. The text names no flag, as the right one depends on the mode (FS-C10).
pub(crate) fn report_not_written(
    rep: &Reporter,
    job: &ResolvedJob,
    key: &str,
    nw: &NotWritten,
    recorded: bool,
) {
    let emit = |kind| rep.emit_job(Some(key), Some(&job.set_key), Some(&job.input), kind);
    let code = if recorded {
        Code::OutChangedExisting
    } else {
        Code::OutUnknownExisting
    };
    let reason = nw.reason.to_string();
    emit(EventKind::Warning(Warning::new(
        code,
        format!("{}: {reason}; kept", slash(&job.output)),
    )));
    emit(EventKind::FileSkipped {
        kind: SkipKind::UnknownExisting,
        code: Some(code),
        reason,
        check_passed: None,
        not_written: Some(Box::new(nw.clone())),
    });
}

/// Check one admitted current output. Only the manifest is updated on success. Events carry the run loop's `job_key`.
fn check_one(
    job: &ResolvedJob,
    job_key: &str,
    entry: &ManifestEntry,
    cancel: &CancelToken,
    rep: &Reporter,
    manifest: &Manifest,
    state: &Mutex<BatchSummary>,
) {
    let emit = |kind| rep.emit_job(Some(job_key), Some(&job.set_key), Some(&job.input), kind);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        check_in_place(job, entry, cancel, manifest)
    }));
    let (stage, error) = match result {
        Ok(Ok(report)) => {
            for w in report.warnings {
                emit(EventKind::Warning(w));
            }
            let suffix = if report.summary.passed {
                CHECKED_IN_PLACE
            } else {
                CHECKED_IN_PLACE_FAILED
            };
            emit(EventKind::FileSkipped {
                kind: SkipKind::UpToDate,
                code: None,
                reason: format!("up to date; {suffix}"),
                check_passed: Some(report.summary.passed),
                not_written: None,
            });
            let mut s = lock(state);
            s.up_to_date += 1;
            s.checked += 1;
            if !report.summary.passed {
                s.checked_failed += 1;
                s.invalid.push((job.input.clone(), job.output.clone()));
            }
            return;
        }
        Ok(Err(FileError::Cancelled)) => {
            lock(state).cancel(job);
            return;
        }
        Ok(Err(FileError::Failed(stage, error))) => (stage, error),
        Err(panic) => (
            Stage::Validate,
            format!("internal error: {}", panic_message(&*panic)),
        ),
    };
    fail(state, job, stage, &error);
    emit(EventKind::FileFailed { stage, error });
}

/// Count and list one file that failed in the run.
fn fail(state: &Mutex<BatchSummary>, job: &ResolvedJob, stage: Stage, error: &str) {
    let entry = Unmade::failed(&job.input, &job.output, stage, error);
    let mut s = lock(state);
    s.failed += 1;
    s.unmade.push(entry);
}

/// Convert one admitted file under `catch_unwind` and report its outcome. Its claim is finished first, from what its
/// verdict saw (`input`): an output classification did not read is observed here, on the pool, before `file_started`
/// and this job's encode and publish (FS-C14). A file found not ours at publication is kept, reported (its record
/// picks the code) and listed. A file that fails or panics after its output was published (manifest append) is
/// cleaned up by its write's kind (`cleanup_after_failure`), and the failure says what was kept. A panic is reported
/// at the last stage the file entered (review M10).
#[allow(
    clippy::too_many_arguments,
    reason = "one file's call from the batch worker, whose job, request, preset, cancel token, reporter, manifest, summary state, claim inputs, donors and sources each have a different owner; most go on unchanged to process_file"
)]
fn run_one(
    run_call: Option<u32>,
    job: &ResolvedJob,
    req: &BatchRequest,
    preset: &PresetRef,
    cancel: &CancelToken,
    rep: &Reporter,
    manifest: &Manifest,
    state: &Mutex<BatchSummary>,
    input: &ClaimInput,
    bc6h: &Bc6hMaxNames,
    donors: Option<&Donors>,
    sources: &Sources,
) {
    let (set, path) = (Some(job.set_key.as_str()), Some(job.input.as_path()));
    let key = output_key(&req.output_root, &job.output);
    let _job = req
        .profile
        .as_ref()
        .zip(run_call)
        .map(|(r, call)| r.enter_job(call, &key));
    let spec = claim_spec(
        input.entry,
        input.presence,
        input.ownership.clone(),
        input.overwrite,
        input.approved,
        || observe(&job.output),
    );
    let recorded = input.entry.is_some();
    let emit = |kind: EventKind| rep.emit_job(Some(&key), set, path, kind);
    emit(EventKind::FileStarted);
    let tracker = FileTracker::default();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _span = profile::span(Timing::File);
        process_file(
            job,
            req,
            preset,
            cancel,
            rep,
            manifest,
            &tracker,
            &spec.claim(),
            spec.first.clone(),
            bc6h,
            donors.filter(|_| input.creates(req)),
            sources,
        )
    }));
    let (stage, error) = match r {
        Ok(Ok(FileResult::NotWritten(nw))) => {
            report_not_written(rep, job, &key, &nw, recorded);
            let mut s = lock(state);
            s.skipped += 1;
            s.not_written.push(nw);
            return;
        }
        Ok(Ok(FileResult::Written(out))) => {
            for w in &out.report.warnings {
                emit(EventKind::Warning(w.clone()));
            }
            {
                let mut s = lock(state);
                s.converted += 1;
                s.copied += u32::from(out.copied_from.is_some());
                if !out.report.summary.passed {
                    s.validation_failed += 1;
                    s.invalid.push((job.input.clone(), out.output.clone()));
                }
            }
            emit(EventKind::FileDone {
                output: slash(&out.output),
                validation: out.report.summary,
                copied_from: out.copied_from.as_deref().map(slash),
            });
            return;
        }
        Ok(Err(FileError::Cancelled)) => {
            lock(state).cancel(job);
            return;
        }
        Ok(Err(FileError::Failed(stage, error))) => (stage, error),
        Err(panic) => (
            tracker.stage.get(),
            format!("internal error: {}", panic_message(&*panic)),
        ),
    };
    let written = tracker.written.take();
    let written = written
        .as_ref()
        .map(|(kind, sha256)| (kind, sha256.as_str()));
    let kept = kept_note(
        written.map(|(kind, _)| *kind),
        cleanup_after_failure(&job.output, written),
    );
    let error = error + &kept;
    fail(state, job, stage, &error);
    emit(EventKind::FileFailed { stage, error });
}

/// The end of a failure message after `cleanup_after_failure`: what was kept, and where (review r2 C2, r3 I1).
pub(crate) fn kept_note(
    kind: Option<Written>,
    cleanup: std::io::Result<Option<Removed>>,
) -> String {
    match (kind, cleanup) {
        (Some(Written::Replaced), _) => "; the new file is kept without a record".to_owned(),
        (_, Ok(Some(removed))) => match (&removed, removed.retained()) {
            (Removed::KeptAs(_), Some(p)) => {
                format!(
                    "; a different file was found there and kept as {}",
                    slash(p)
                )
            }
            (_, Some(p)) => format!("; it could not be read and was kept at {}", slash(p)),
            (_, None) => String::new(),
        },
        (_, Ok(None)) => String::new(),
        (_, Err(e)) => format!("; it could not be removed ({e})"),
    }
}

/// Spec C4: clean up after a file failed once its output was published (`written`: the kind and the buffer's hash).
/// A created output is removed through `publish::remove_if`, so only while its bytes are the ones written; what it
/// keeps instead (`Removed::retained`) the failure names. A replaced output is kept: it is complete, the file it
/// replaced was Tessalith's and is already gone, and the next run lists it as changed. An adopted one is left alone.
pub(crate) fn cleanup_after_failure(
    output: &Path,
    written: Option<(&Written, &str)>,
) -> std::io::Result<Option<Removed>> {
    match written {
        Some((Written::Created, sha256)) => crate::publish::remove_if(output, sha256).map(Some),
        Some((Written::Replaced | Written::Adopted, _)) | None => Ok(None),
    }
}

/// How often a command says that it still works: `every`. A test build takes the milliseconds in `SDC_TEST_PROGRESS_MS`
/// instead (`test-hooks` feature only), so the lines of a short run can be read.
pub fn progress_every(every: std::time::Duration) -> std::time::Duration {
    #[cfg(feature = "test-hooks")]
    if let Some(ms) = std::env::var("SDC_TEST_PROGRESS_MS")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        return std::time::Duration::from_millis(ms);
    }
    every
}

/// How many of those lines this process has written.
#[cfg(feature = "test-hooks")]
static PROGRESS_LINES: AtomicU64 = AtomicU64::new(0);

/// Call it after each line of [`progress_every`]'s; it does something in a test build only.
pub fn progress_written() {
    #[cfg(feature = "test-hooks")]
    PROGRESS_LINES.fetch_add(1, Ordering::SeqCst);
}

/// Call it after a change of what the lines say, with no lock held that writing one takes. With `SDC_TEST_PROGRESS_MS` 0 it
/// returns once a line says the change, however the threads are scheduled; else it does nothing (`test-hooks` feature
/// only): at another interval the lines can take longer than the wait below.
pub fn progress_point() {
    #[cfg(feature = "test-hooks")]
    if std::env::var_os("SDC_TEST_PROGRESS_MS").is_some_and(|ms| ms == "0") {
        // The next line can be one that was put together before the change.
        let said = PROGRESS_LINES.load(Ordering::SeqCst) + 2;
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while PROGRESS_LINES.load(Ordering::SeqCst) < said {
            assert!(
                std::time::Instant::now() < limit,
                "test hook: no progress line in 30 s"
            );
            std::thread::yield_now();
        }
    }
}

/// The OS error create_dir_all would give for a file in the way, without trying a write.
fn folder_conflict(folder: &Path) -> Option<std::io::Error> {
    let _file = crate::inventory::file_on_the_way(folder)?;
    #[cfg(windows)]
    let code = windows_sys::Win32::Foundation::ERROR_ALREADY_EXISTS as i32;
    #[cfg(not(windows))]
    let code = if _file == folder { 17 } else { 20 }; // EEXIST at the leaf, ENOTDIR above it.
    Some(std::io::Error::from_raw_os_error(code))
}

/// Only path conflicts. A dry run neither opens the destination nor tests write access.
pub(crate) fn write_conflict(req: &BatchRequest, output: &Path) -> Option<String> {
    match std::fs::symlink_metadata(output) {
        Ok(m) if m.is_dir() && req.on_existing != OnExisting::Skip => {
            Some(format!("{} is a folder", output.display()))
        }
        Err(_) => {
            let error = folder_conflict(output.parent()?)?;
            Some(format!("{}: {error}", output.display()))
        }
        _ => None,
    }
}

fn done_event(s: &BatchSummary, dry_run: bool) -> EventKind {
    EventKind::BatchDone {
        dry_run,
        ready: dry_run.then_some(s.ready),
        converted: s.converted,
        copied: s.copied,
        up_to_date: s.up_to_date,
        checked: s.checked,
        checked_failed: s.checked_failed,
        skipped: s.skipped,
        skipped_intentional: s.skipped_intentional,
        failed: s.failed,
        validation_failed: s.validation_failed,
        cancelled: s.cancelled.iter().map(|p| slash(p)).collect(),
        not_written: not_written_events(&s.not_written),
    }
}

/// The not-written list as `batch_done` carries it, in the order given.
pub(crate) fn not_written_events(list: &[NotWritten]) -> Vec<crate::events::NotWrittenEvent> {
    list.iter()
        .map(|nw| crate::events::NotWrittenEvent {
            path: slash(&nw.path),
            reason: nw.reason.to_string(),
        })
        .collect()
}

impl Engine {
    /// Report the plan's skipped and failed files, then (unless `dry_run`) convert every ready file and emit
    /// `batch_done`. Cancelled files are listed in `batch_done` and leave no output: the files cancelled while
    /// planning, and once `cancel` is set every ready file not yet started, including one a dry run would only
    /// have listed and one that would have been up to date or kept by `--on-existing`.
    pub fn run(
        &self,
        plan: Plan,
        rep: &Reporter,
        cancel: &CancelToken,
    ) -> Result<BatchSummary, EngineError> {
        self.run_listed(plan, rep, cancel).map_err(|s| s.error)
    }

    /// [`Engine::run`] that also gives what a stopped run did not make.
    pub fn run_listed(
        &self,
        mut plan: Plan,
        rep: &Reporter,
        cancel: &CancelToken,
    ) -> Result<BatchSummary, Stopped> {
        refuse_preview(plan.preview || plan.request.plan_only)?;
        plan.check_export_types()?;
        let mut timing = ProfileCall::begin(&plan.request, profile::CallKind::Run);
        let _batch = timing.as_ref().map(|t| t.recorder.enter_batch(t.id));
        let _span = profile::span(Timing::Run);
        let run_call = timing.as_ref().map(|t| t.id);
        // Note HF9: a partial or excluding run covers the listed sets only, from its first event and count; an entry
        // with no set (an input duplicate) is a project-wide fact and stays.
        if let Some(only) = &plan.request.write_only {
            let listed = |s: Option<&String>| s.is_none_or(|s| only.contains(s));
            plan.skipped.retain(|s| listed(s.set.as_ref()));
            plan.failed.retain(|f| listed(f.set.as_ref()));
            plan.fill_ends.retain(|(_, _, set)| only.contains(set));
        }
        let carried = std::mem::take(&mut plan.carried_not_written);
        let req = &plan.request;
        let mut summary = BatchSummary {
            failed: plan.failed.len() as u32,
            cancelled: plan.cancelled.clone(),
            cancelled_to: plan.cancelled_to.clone(),
            not_written: carried,
            ..Default::default()
        };
        // Every skip carries the file's set key (review M9).
        let key = |out: &Path| output_key(&req.output_root, out);
        let skip = |output: &Path,
                    set: Option<&str>,
                    path: &Path,
                    kind: SkipKind,
                    code: Option<Code>,
                    reason: String,
                    s: &mut BatchSummary| {
            rep.emit_job(
                Some(&key(output)),
                set,
                Some(path),
                EventKind::FileSkipped {
                    kind,
                    code,
                    reason,
                    check_passed: None,
                    not_written: None,
                },
            );
            s.skipped += 1;
        };
        if req.keep_lost && cancel.is_cancelled() {
            return Err(crate::inventory::cancelled().into());
        }
        let skips = plan.reported_skips();
        let earlier = plan.skipped.len() - skips.len();
        for s in &skips {
            let kind = s.kind();
            skip(
                &s.output,
                s.set.as_deref(),
                &s.path,
                kind,
                s.code,
                s.reason.clone(),
                &mut summary,
            );
            if kind != SkipKind::Duplicate {
                summary.skipped_intentional += 1;
            }
        }
        if earlier > 0 {
            rep.emit(
                None,
                None,
                EventKind::Warning(
                    Warning::new(
                        Code::InDdsSkipped,
                        format!(
                            "{earlier} earlier outputs in the input folder were not re-read (DDS inputs are not re-encoded by default)"
                        ),
                    )
                    .with_data(serde_json::json!({ "count": earlier })),
                ),
            );
        }
        for f in &plan.failed {
            rep.emit_job(
                Some(&key(&f.output)),
                f.set.as_deref(),
                Some(&f.path),
                EventKind::FileFailed {
                    stage: f.stage,
                    error: f.error.clone(),
                },
            );
        }
        // Note DY (review 4 I1): a helper whose target has no job ends with the output it filled.
        for (helper, output, set) in &plan.fill_ends {
            rep.emit_job(
                Some(&key(output)),
                Some(set),
                Some(helper),
                EventKind::FileSkipped {
                    kind: SkipKind::PackedSource,
                    code: None,
                    reason: format!("filled into {}", slash(output)),
                    check_passed: None,
                    not_written: None,
                },
            );
        }
        // The conflict skip ends a kept map even when the winner failed before it got a job (VH6).
        // A file a recipe packs already ends with the pack event (CN26).
        let mut derive_read: BTreeSet<&Path> = plan
            .derive_own
            .iter()
            .map(PathBuf::as_path)
            .chain(
                plan.skipped
                    .iter()
                    .filter(|s| s.code == Some(Code::DerivePathConflict))
                    .map(|s| s.path.as_path()),
            )
            .chain(
                plan.scoped_jobs()
                    .filter_map(|j| j.pack.as_ref())
                    .flat_map(|pk| pk.sources.iter().map(|s| s.path.as_path())),
            )
            .collect();
        // A refused job's failure, a taken output path's skip and a load failure each end a file that another set's
        // recipe may pack too.
        let refused_inputs: BTreeSet<&Path> = (plan.scoped_jobs())
            .filter(|j| matches!(j.status, JobStatus::Error { .. }))
            .map(|j| j.input.as_path())
            .chain(
                (plan.skipped.iter())
                    .filter(|s| s.code == Some(Code::InDuplicate))
                    .map(|s| s.path.as_path()),
            )
            .chain(plan.failed.iter().map(|f| f.path.as_path()))
            .collect();
        for job in plan.scoped_jobs() {
            let (set, path) = (Some(job.set_key.as_str()), Some(job.input.as_path()));
            // A raw map consumed by a recipe has no job of its own: its terminal event names the packed output. So
            // does each file a derived job reads (Note CN23), once, naming the first derived output it feeds.
            let consumed = job
                .pack
                .iter()
                .flat_map(|pk| pk.sources.iter().map(|s| (&s.path, "packed")))
                .chain(
                    job.derive
                        .iter()
                        .flat_map(|d| d.sources.iter().map(|s| (&s.path, "derived")))
                        // Note DY: so does a helper, with the first output it fills, unless a recipe packs it too.
                        .chain(job.fill.iter().map(|f| (&f.source.path, "filled")))
                        .filter(|(p, _)| derive_read.insert(p.as_path())),
                )
                // DECISIONS DS8: each face of a face-set cube (a broken set lists its lead file only), keyed by the
                // cube's output like a packed source.
                .chain(
                    job.cube
                        .iter()
                        .filter(|c| c.layout == crate::config::CubeLayout::Faces)
                        .flat_map(|c| c.sources.iter().map(|s| (&s.path, "cubed"))),
                );
            for (path, how) in consumed
                .filter(|(p, how)| *how != "packed" || !refused_inputs.contains(p.as_path()))
            {
                rep.emit_job(
                    Some(&key(&job.output)),
                    set,
                    Some(path),
                    EventKind::FileSkipped {
                        kind: SkipKind::PackedSource,
                        code: None,
                        reason: format!("{how} into {}", slash(&job.output)),
                        check_passed: None,
                        not_written: None,
                    },
                );
            }
            let (code, reason) = outcome(job);
            let kind = match &job.status {
                JobStatus::Ready => continue,
                JobStatus::Unresolved { .. } => SkipKind::Unresolved,
                JobStatus::Blocked { .. } => SkipKind::Blocked,
                // Spec §4.4/§6.4 (DECISIONS Note M4): it does not make the batch partial.
                JobStatus::PackingInput { .. } => {
                    let kind = SkipKind::PackingInput;
                    let ended = EventKind::FileSkipped {
                        kind,
                        code,
                        reason,
                        check_passed: None,
                        not_written: None,
                    };
                    rep.emit_job(Some(&key(&job.output)), set, path, ended);
                    continue;
                }
                // Spec §10: an error-severity code fails the file.
                JobStatus::Error { .. } => {
                    summary.failed += 1;
                    let (stage, error) = (Stage::Resolve, reason);
                    let ended = EventKind::FileFailed { stage, error };
                    rep.emit_job(Some(&key(&job.output)), set, path, ended);
                    continue;
                }
            };
            skip(
                &job.output,
                set,
                &job.input,
                kind,
                code,
                reason,
                &mut summary,
            );
        }
        summary.unmade = plan.not_made(&skips);
        if req.dry_run {
            if let Some(e) = folder_conflict(&req.output_root) {
                let root = req.output_root.display();
                return Err(Stopped {
                    error: EngineError::Fatal(format!("output root {root}: {e}")),
                    unmade: plan.not_run(),
                    lines: vec![],
                });
            }
            for job in plan.ready_jobs() {
                if cancel.is_cancelled() {
                    summary.cancel(job);
                } else if let Some(error) = write_conflict(req, &job.output) {
                    let stage = Stage::Write;
                    summary.failed += 1;
                    let entry = Unmade::failed(&job.input, &job.output, stage, &error);
                    summary.unmade.push(entry);
                    let (set, path) = (Some(job.set_key.as_str()), Some(job.input.as_path()));
                    let ended = EventKind::FileFailed { stage, error };
                    rep.emit_job(Some(&key(&job.output)), set, path, ended);
                } else {
                    summary.ready += 1;
                }
            }
            summary.cancelled.sort();
            rep.emit(None, None, done_event(&summary, true));
            return Ok(summary);
        }

        // Carry 8: the encoders' tables (bc7e, the BC6H profiles) are global state; set them once before any encode.
        encoders_sys::init();
        plan.sources.look_again();
        let manifest = Manifest::for_request(req);
        let start = || {
            req.guard_folders(plan.ready_jobs().map(|j| j.output.as_path()))?;
            std::fs::create_dir_all(&req.output_root).map_err(|e| {
                EngineError::Fatal(format!("output root {}: {e}", req.output_root.display()))
            })?;
            let unusable = |e: std::io::Error| {
                EngineError::Fatal(format!("manifest {}: {e}", manifest.path().display()))
            };
            let existing = manifest.load().map_err(unusable)?;
            Ok((existing, thread_pool(req.jobs)?))
        };
        let (existing, pool) = match start() {
            Ok(ready) => ready,
            Err(error) => {
                let mut unmade = std::mem::take(&mut summary.unmade);
                plan.add_not_run(&mut unmade, plan.ready_jobs());
                return Err(Stopped {
                    error,
                    unmade,
                    lines: vec![],
                });
            }
        };
        // Note JA: the outputs kept for an older encode version, per format and per sub-type, for the run's one line.
        let mut older_by_format: BTreeMap<Format, u32> = BTreeMap::new();
        let mut older_by_subtype: BTreeMap<Subtype, u32> = BTreeMap::new();
        enum Work<'a> {
            Encode(&'a ResolvedJob, PresetRef, ClaimInput<'a>),
            Check(&'a ResolvedJob, String, &'a ManifestEntry),
        }
        let mut todo = vec![];
        let encoders = EncoderVersions::current(Bc7Route::Std);
        let bc6h = Bc6hMaxNames::current();
        for (job, job_key, record, recorded, look) in {
            let _span = profile::span(Timing::RunClassify);
            classify_ready_jobs(run_call, &plan, &existing, &encoders, &bc6h, &pool, cancel)
        } {
            if cancel.is_cancelled() {
                summary.cancel(job);
                continue;
            }
            let (mut presence, recorded, ownership) =
                at_verdict(job, req, &encoders, &bc6h, record, recorded, look);
            let exists = presence != Presence::Absent;
            let scope = scoped(req, &job.output);
            let verdict = scope_verdict(
                ready_verdict(req.on_existing, exists, recorded, ownership.as_ref()),
                scope,
                presence,
                ownership.as_ref(),
            );
            let reason = match verdict {
                PreviewVerdict::OnExistingSkip => {
                    let reason = SKIPPED_EXISTING;
                    summary.unmade.push(Unmade::kept(job, reason));
                    skip(
                        &job.output,
                        Some(&job.set_key),
                        &job.input,
                        SkipKind::OnExistingSkip,
                        None,
                        reason.into(),
                        &mut summary,
                    );
                    summary.skipped_intentional += 1;
                    continue;
                }
                PreviewVerdict::UnknownExisting => {
                    // Review I1: read once, so the listed file carries the hash an approval binds to.
                    let observed = observe(&job.output);
                    if observed == Observation::Absent {
                        // Gone since the verdict's look (review T3 minor): written from `Absent`, so no-clobber, and
                        // a file put there meanwhile is kept.
                        presence = Presence::Absent;
                        None
                    } else {
                        let reason = match &observed {
                            Observation::Unreadable(e) => NotWrittenReason::Unreadable(e.clone()),
                            _ => NotWrittenReason::Unrecorded,
                        };
                        let nw = not_written(&job.output, reason, observed);
                        report_not_written(rep, job, &job_key, &nw, false);
                        summary.not_written.push(nw);
                        summary.skipped += 1;
                        continue;
                    }
                }
                PreviewVerdict::ChangedExisting => {
                    // `ready_verdict` gives it only for `NotOurs`; anything else still keeps the file.
                    let (reason, observed) = match ownership {
                        Some(Ownership::NotOurs { reason, observed }) => (reason, observed),
                        _ => (NotWrittenReason::Changed, observe(&job.output)),
                    };
                    let nw = not_written(&job.output, reason, observed);
                    report_not_written(rep, job, &job_key, &nw, true);
                    summary.not_written.push(nw);
                    summary.skipped += 1;
                    continue;
                }
                PreviewVerdict::WillWrite => None,
                // Only `preview_approval` makes these; the run decides an approval at publication.
                PreviewVerdict::ChangedSinceApproved | PreviewVerdict::WillWriteIfUnchanged => {
                    unreachable!("a preview-only verdict reached the run")
                }
                PreviewVerdict::Current => {
                    if let Some(entry) = due_check(req, record) {
                        todo.push(Work::Check(job, job_key.clone(), entry));
                        continue;
                    }
                    Some("up to date".into())
                }
                PreviewVerdict::Kept {
                    older_encode,
                    lower_target,
                } => {
                    let mut why = vec![];
                    if older_encode {
                        summary.kept_older_encode += 1;
                        *older_by_format.entry(job.profile.format).or_default() += 1;
                        *older_by_subtype.entry(job.profile.subtype).or_default() += 1;
                        why.push(match req.ev {
                            EvScope::Matching(_) => {
                                "written by an older encode version (outside the --property scope)"
                            }
                            _ => "written by an older encode version (--ev re-encodes it)",
                        });
                    }
                    if lower_target {
                        summary.kept_lower_target += 1;
                        why.push("encoded at a higher quality target");
                    }
                    Some(format!("kept: {}", why.join("; ")))
                }
            };
            if let Some(reason) = reason {
                summary.up_to_date += 1;
                rep.emit_job(
                    Some(&job_key),
                    Some(&job.set_key),
                    Some(&job.input),
                    EventKind::FileSkipped {
                        kind: SkipKind::UpToDate,
                        code: None,
                        reason,
                        check_passed: None,
                        not_written: None,
                    },
                );
                continue;
            }
            // Spec §3.7 (Task 26a): an aliased file records its alias preset and that preset's chain.
            let preset = match &job.suffix_alias {
                Some(a) => plan
                    .registry
                    .alias_chain(&a.preset, plan.target)
                    .ok()
                    .and_then(|c| PresetRef::for_preset(&plan.registry, &a.preset, Some(&c))),
                None => PresetRef::for_preset(&plan.registry, &plan.preset_id, None),
            };
            match preset {
                Some(p) => {
                    // Review r2 I2, FS-C14: a present output classification did not read is read once, at the start
                    // of its job on the pool (`run_one`), before its encode.
                    let input = ClaimInput {
                        entry: record,
                        presence,
                        ownership,
                        overwrite: req.on_existing == OnExisting::Overwrite || scope.foreign,
                        approved: scope.approved,
                    };
                    todo.push(Work::Encode(job, p, input));
                }
                None => {
                    summary.failed += 1;
                    let stage = Stage::Resolve;
                    let error = "internal error: the resolving preset is not in the registry";
                    summary
                        .unmade
                        .push(Unmade::failed(&job.input, &job.output, stage, error));
                    rep.emit_job(
                        Some(&key(&job.output)),
                        Some(&job.set_key),
                        Some(&job.input),
                        EventKind::FileFailed {
                            stage,
                            error: error.into(),
                        },
                    );
                }
            }
        }

        // Both a validation in place and a publication append a record. No worker has started yet.
        if !todo.is_empty() {
            manifest.check_appendable().map_err(|e| {
                let pending = todo.iter().map(|work| match work {
                    Work::Encode(job, ..) | Work::Check(job, ..) => *job,
                });
                let mut unmade = std::mem::take(&mut summary.unmade);
                plan.add_not_run(&mut unmade, pending);
                Stopped {
                    error: EngineError::Fatal(format!(
                        "manifest {}: {e}",
                        manifest.path().display()
                    )),
                    unmade,
                    lines: vec![],
                }
            })?;
        }

        // Note RE: built only for an output that would be created, so a run whose files are all there pays nothing.
        let creates = |w: &Work| matches!(w, Work::Encode(_, _, input) if input.creates(req));
        let donors = todo.iter().any(creates).then(|| {
            let replaced = todo
                .iter()
                .filter_map(|w| match w {
                    Work::Encode(job, _, input) if input.presence != Presence::Absent => {
                        Some(record_path(&req.output_root, &job.output).to_lowercase())
                    }
                    _ => None,
                })
                .collect();
            Donors::index(req, &encoders, &bc6h, existing.values(), &replaced)
        });

        let workers = pool.current_num_threads();
        let budget = Budget::new(budget_limit(req), workers);
        let listed = summary.unmade.len();
        let state = Mutex::new(summary);
        // Admission runs on the calling thread (outside the pool) and only spawns admitted files, so no pool thread
        // ever blocks on the budget. A pool thread blocked in `acquire` while its nested band-parallel encode stole
        // another file's task could otherwise hold budget forever (deadlock).
        let join = profile::span(Timing::ScopeJoin);
        pool.in_place_scope(|scope| {
            let _span = profile::span(Timing::Dispatch);
            for work in &todo {
                let job = match *work {
                    Work::Check(job, ..) | Work::Encode(job, ..) => job,
                };
                if cancel.is_cancelled() {
                    lock(&state).cancel(job);
                    continue;
                }
                let est = {
                    let _span = profile::span(Timing::RunAdmitEstimate);
                    let search_workers = if matches!(work, Work::Encode(..)) {
                        workers
                    } else {
                        0
                    };
                    job_bytes(job, search_workers)
                };
                {
                    let _span = profile::span(Timing::RunAdmitWait);
                    budget.acquire(est);
                }
                let admitted = Admitted(&budget, est);
                if cancel.is_cancelled() {
                    drop(admitted);
                    lock(&state).cancel(job);
                    continue;
                }
                let (state, manifest, bc6h) = (&state, &manifest, &bc6h);
                let (donors, sources) = (donors.as_ref(), &plan.sources);
                scope.spawn(move |_| {
                    let _admitted = admitted;
                    if cancel.is_cancelled() {
                        lock(state).cancel(job);
                        return;
                    }
                    match *work {
                        Work::Check(_, ref job_key, entry) => {
                            check_one(job, job_key, entry, cancel, rep, manifest, state)
                        }
                        Work::Encode(_, ref preset, ref input) => run_one(
                            run_call, job, req, preset, cancel, rep, manifest, state, input, bc6h,
                            donors, sources,
                        ),
                    }
                });
            }
        });
        drop(join);
        if let Some(t) = &mut timing {
            t.limit = budget.limit;
            t.peak = budget.peak.load(Ordering::Relaxed);
        }
        let mut summary = state.into_inner().unwrap_or_else(|e| e.into_inner());
        summary.cancelled.sort();
        // The workers list their failures in any order.
        summary.unmade[listed..].sort_by(|a, b| (&a.input, &a.output).cmp(&(&b.input, &b.output)));
        summary.not_written.sort_by(|a, b| a.path.cmp(&b.path));
        for w in kept_warnings(&summary, &req.ev, &older_by_format, &older_by_subtype) {
            rep.emit(None, None, EventKind::Warning(w));
        }
        rep.emit(None, None, done_event(&summary, false));
        Ok(summary)
    }
}

#[cfg(test)]
mod run_tests;
