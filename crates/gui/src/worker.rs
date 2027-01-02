//! Engine work off the UI thread (M3a spec §3): each call runs on its own thread,
//! catches panics at the thread boundary (spec §7.6) and reports through one channel the UI drains each frame.
use crate::model::export::{ExportDetail, RunDetail, RunFailure};
use crate::model::items::PlanView;
use crate::model::preview::{dds_preview, dds_thumbnail, Decoded, PreviewOut, SourceOut};
use engine::api::{BatchRequest, BatchSummary, CancelToken, EngineError, PlanProgress, Stopped};
use engine::config::Subtype;
use engine::events::{EngineEvent, EventSink, Reporter, VecSink};
use engine::policy::{ResolvedJob, SourceStamp};
use engine::session::{Session, Thumbnail};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

/// Why a plan failed.
#[derive(Debug, Clone)]
pub struct PlanFailure {
    pub message: String,
    /// `EngineError::exit_code`; 3 for a panic.
    pub exit_code: i32,
}

impl From<EngineError> for PlanFailure {
    fn from(e: EngineError) -> Self {
        Self {
            exit_code: e.exit_code(),
            message: e.to_string(),
        }
    }
}

/// What one scan-database read returns (`AppModel::refresh_mesh_votes`).
#[derive(Default)]
pub struct MeshEvidence {
    pub votes: std::collections::BTreeMap<String, Vec<engine::shader::Shader>>,
    pub alpha: std::collections::BTreeMap<String, Vec<engine::shader::MeshAlpha>>,
    /// Note NR9: `meshes::clamp_evidence`.
    pub edge: std::collections::BTreeMap<String, engine::edge_evidence::EdgeEvidence>,
    pub gras: std::collections::BTreeSet<String>,
    /// PBR grass design §4.2: `meshes::gras_all_diffuses`.
    pub gras_all: std::collections::BTreeSet<String>,
    pub tree_anim: std::collections::BTreeMap<String, bool>,
}

pub enum WorkerMsg {
    Currency {
        generation: u64,
        request: u64,
        result: Result<CurrencyVerdicts, String>,
    },
    /// Planning has decoded `done` of `total` discovered files (DECISIONS AG91; the header shows a bar).
    PlanProgress {
        generation: u64,
        done: usize,
        total: usize,
    },
    Planned {
        generation: u64,
        result: Result<PlanView, PlanFailure>,
    },
    /// Fast re-plan (R2 §5): the plan of the sets an edit reaches, with those set keys, for the `edit_seq` it was
    /// sent at; `Err` (a `NeedsFull` reason or an engine error) leaves it to the full plan.
    Partial {
        seq: u64,
        result: Result<(PlanView, std::collections::BTreeSet<String>), String>,
    },
    /// A scan-database read for the plan's sets ended (stale generations are dropped).
    MeshVotes {
        generation: u64,
        result: Result<MeshEvidence, String>,
    },
    /// Item 9: the "Used by meshes" read of generation `generation` ended (a stale one is dropped).
    UsedBy {
        generation: u64,
        result: crate::model::used_by::UsedBy,
    },
    /// Note AN: a locked slot's original textures were read (a stale generation is dropped).
    OriginalTextures {
        generation: u64,
        key: (String, u8),
        result: Result<Vec<String>, String>,
    },
    /// The scan's texture and mesh paths were read (`AppModel::refresh_known_paths`).
    KnownPaths {
        generation: u64,
        result: Result<crate::model::known_paths::KnownPaths, String>,
    },
    /// Note HL: the target mod of request `gen` was read (`AppModel::refresh_target_mod`); a stale `gen` is dropped.
    TargetMod {
        gen: u64,
        target: std::sync::Arc<crate::model::target_mod::TargetMod>,
    },
    Event(EngineEvent),
    ExportDone(Result<BatchSummary, String>),
    /// Note SQ: the export's plan differs from the shown one at these output paths. Instead of `ExportDone`.
    PlanChanged(Vec<String>),
    /// Note PX: the ended run's whole answer; sent just before its `ExportDone`.
    ExportDetail(Box<ExportDetail>),
    /// Note CN: an Also export's phases' summary; sent just before its `ExportDone`. The worker then waits on the
    /// sender for the files the JSON finishers wrote into the PBR folder (final review I2; dropped = none).
    AlsoFinished(Box<engine::also::AlsoSummary>, Sender<Vec<PathBuf>>),
    /// Final review I2: the walk of the folders ran after the JSON; only its notes.
    AlsoWalked(Box<engine::also::AlsoSummary>),
    Source {
        token: u64,
        result: Result<Arc<SourceOut>, String>,
    },
    /// The error heatmap of job `id` (`AppModel::heatmap_frame`); `None` when that mip has no source side.
    Heatmap {
        id: u64,
        image: Option<Arc<crate::model::heatmap::HeatImage>>,
    },
    /// Source sizes read from file headers (`AppModel::kick_dims`).
    Dims(Vec<(crate::model::out_size::DimKey, Option<(u32, u32)>)>),
    Encoded {
        token: u64,
        result: Result<Arc<PreviewOut>, String>,
    },
    Panicked {
        what: &'static str,
        message: String,
    },
    /// Meshes view (plan A Task 12): a scan phase advanced.
    ScanProgress {
        done: usize,
        total: usize,
        phase: &'static str,
    },
    /// Before `Scanned`: the scan's open replaced the scan database that was there.
    StoreReplaced,
    /// Meshes view: the scan ended. The error keeps its kind (`PgpRunning`, `Cancelled`, a database error).
    Scanned(Result<modscan::scan::Report, modscan::ScanError>),
    /// Meshes view 3D panel (plan B Task B8): a reply of the render thread.
    Viewport3d(crate::model::viewport3d::V3Reply),
    /// A Save report write ended (AG130): the path and the error, if any.
    ReportSaved {
        path: std::path::PathBuf,
        result: Result<(), String>,
    },
    /// Note FI1: the tile image of the skipped DDS `path` as it was at `stamp` (`spawn_dds_thumbs`).
    DdsThumb {
        cancel: CancelToken,
        path: PathBuf,
        stamp: SourceStamp,
        thumb: Result<Arc<Thumbnail>, String>,
    },
}

/// Forwards every engine event into the channel and nothing else, so it never slows the encoders (plan M3 carry).
pub struct ChannelSink(pub Sender<WorkerMsg>);

impl EventSink for ChannelSink {
    fn emit(&self, ev: &EngineEvent) {
        let _ = self.0.send(WorkerMsg::Event(ev.clone()));
    }
}

/// Tests: also gets every event of an export into one of these output roots, straight from the engine.
#[cfg(feature = "test-hooks")]
pub static EVENT_TAPS: std::sync::Mutex<Vec<(PathBuf, Arc<VecSink>)>> =
    std::sync::Mutex::new(vec![]);

/// Hands each event to the tap before the sink under test sees it.
#[cfg(feature = "test-hooks")]
struct Tapped(Option<Arc<VecSink>>, ChannelSink);

#[cfg(feature = "test-hooks")]
impl EventSink for Tapped {
    fn emit(&self, ev: &EngineEvent) {
        if let Some(tap) = &self.0 {
            tap.emit(ev);
        }
        self.1.emit(ev);
    }
}

// Tests: an Also export started from this thread is cancelled at its first `batch_done`, between two folders.
#[cfg(any(test, feature = "test-hooks"))]
thread_local! {
    pub static CANCEL_BETWEEN_FOLDERS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(any(test, feature = "test-hooks"))]
struct CancelAtBatchDone(CancelToken, ChannelSink);

#[cfg(any(test, feature = "test-hooks"))]
impl EventSink for CancelAtBatchDone {
    fn emit(&self, ev: &EngineEvent) {
        if matches!(ev.kind, engine::events::EventKind::BatchDone { .. }) {
            self.0.cancel();
        }
        self.1.emit(ev);
    }
}

/// How often the plan ticker reports.
const PLAN_TICK: Duration = Duration::from_millis(100);

/// Tests: the ticker thread of a plan of one of these folders can't start.
#[cfg(feature = "test-hooks")]
pub static NO_PLAN_TICKER: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(vec![]);

/// AG91: the planner counts each planned file (cache hits included) in the request's `PlanProgress`, and nothing
/// else; this ticker reports those counters until `stop` is dropped. Each plan has its own counters, so a cancelled
/// plan still draining never moves the next plan's bar.
fn plan_ticker(
    tx: Sender<WorkerMsg>,
    root: &Path,
    progress: PlanProgress,
    generation: u64,
    stop: Receiver<()>,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    #[cfg(feature = "test-hooks")]
    if NO_PLAN_TICKER.lock().unwrap().iter().any(|p| p == root) {
        return Err(std::io::Error::other("no thread"));
    }
    #[cfg(not(feature = "test-hooks"))]
    let _ = root;
    std::thread::Builder::new().spawn(move || {
        let mut last = None;
        while let Err(RecvTimeoutError::Timeout) = stop.recv_timeout(PLAN_TICK) {
            let total = progress.total.load(Ordering::Relaxed);
            if total == 0 {
                continue;
            }
            let done = progress.done.load(Ordering::Relaxed);
            if last != Some(done) {
                last = Some(done);
                let _ = tx.send(WorkerMsg::PlanProgress {
                    generation,
                    done,
                    total,
                });
            }
        }
    })
}

pub fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panic".into())
}

// Tests: the thread of the job of this name can't start, for jobs spawned from this thread.
#[cfg(any(test, feature = "test-hooks"))]
thread_local! {
    pub static NO_THREAD: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

fn start_thread(
    what: &'static str,
    f: impl FnOnce() + Send + 'static,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    #[cfg(any(test, feature = "test-hooks"))]
    if NO_THREAD.get() == Some(what) {
        return Err(std::io::Error::other("no thread"));
    }
    std::thread::Builder::new()
        .name(format!("tessalith-{what}"))
        .spawn(f)
}

/// Run `f` on a new thread; a panic becomes `WorkerMsg::Panicked` and the window keeps running.
pub fn spawn_guarded(
    tx: Sender<WorkerMsg>,
    what: &'static str,
    f: impl FnOnce(&Sender<WorkerMsg>) + Send + 'static,
) {
    let refused = move |message| WorkerMsg::Panicked { what, message };
    spawn_or_send(tx, what, refused, f)
}

/// `spawn_guarded` for a job the model waits for: when no thread starts, `refused` makes that job's own failure,
/// tagged with its id, which ends the wait.
pub(crate) fn spawn_or_send(
    tx: Sender<WorkerMsg>,
    what: &'static str,
    refused: impl FnOnce(String) -> WorkerMsg,
    f: impl FnOnce(&Sender<WorkerMsg>) + Send + 'static,
) {
    let back = tx.clone();
    let spawned = start_thread(what, move || {
        if let Err(p) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&tx))) {
            let _ = tx.send(WorkerMsg::Panicked {
                what,
                message: panic_text(&*p),
            });
        }
    });
    if let Err(e) = spawned {
        let _ = back.send(refused(format!("no thread could be started: {e}")));
    }
}

/// Run `f`; a panic first sends `failed(message)`, the job's own failure tagged with its id, so a stale job's
/// panic never ends a newer job, then unwinds on to `spawn_guarded`'s dialog.
pub(crate) fn or_send<T>(
    tx: &Sender<WorkerMsg>,
    f: impl FnOnce() -> T,
    failed: impl FnOnce(String) -> WorkerMsg,
) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|p| {
        let _ = tx.send(failed(panic_text(&*p)));
        std::panic::resume_unwind(p)
    })
}

/// Review reads the same request as Export. Discoveries from this plan belong to neither Files nor progress.
pub fn spawn_currency(
    tx: Sender<WorkerMsg>,
    session: Arc<Session>,
    req: BatchRequest,
    cancel: CancelToken,
    generation: u64,
    request: u64,
) {
    let refused = move |e| WorkerMsg::Currency {
        generation,
        request,
        result: Err(e),
    };
    spawn_or_send(tx, "currency", refused, move |tx| {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let rep = Reporter::new(
                Arc::new(engine::events::NullSink),
                engine::events::new_batch_id(),
            );
            session
                .plan(req, &rep, &cancel)
                .and_then(|plan| {
                    let mut verdicts = session
                        .engine()
                        .currency_preview(&plan, &cancel)?
                        .into_iter()
                        .map(|(key, verdict)| (key, Some(verdict)))
                        .collect();
                    check_destinations(
                        &mut verdicts,
                        &plan.request.output_root,
                        plan.jobs.iter().map(|j| j.output.as_path()),
                        &cancel,
                    )?;
                    Ok(verdicts)
                })
                .map_err(|e| e.to_string())
        }))
        .unwrap_or_else(|p| Err(panic_text(&*p)));
        let _ = tx.send(WorkerMsg::Currency {
            generation,
            request,
            result,
        });
    });
}

/// A ready key remains in the preview even when its destination makes the write conditional.
pub type CurrencyVerdicts = std::collections::BTreeMap<String, Option<engine::api::PreviewVerdict>>;

fn check_destinations<'a>(
    verdicts: &mut CurrencyVerdicts,
    root: &std::path::Path,
    paths: impl Iterator<Item = &'a std::path::Path>,
    cancel: &CancelToken,
) -> Result<(), EngineError> {
    for path in paths {
        if cancel.is_cancelled() {
            return Err(EngineError::Fatal("currency preview cancelled".into()));
        }
        let key = engine::manifest::output_key(root, path);
        if let Some(verdict @ Some(engine::api::PreviewVerdict::WillWrite)) = verdicts.get_mut(&key)
        {
            let absent = std::fs::symlink_metadata(path)
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
            if !absent || !path.parent().is_some_and(std::path::Path::is_dir) {
                *verdict = None;
            }
        }
    }
    Ok(())
}

/// Plan (through the session's cache) and run, streaming every event into the channel, then send `ExportDone`.
pub fn spawn_export(
    tx: Sender<WorkerMsg>,
    session: Arc<Session>,
    req: BatchRequest,
    cancel: CancelToken,
) {
    spawn_guarded(tx, "export", move |tx| {
        let sink = ChannelSink(tx.clone());
        #[cfg(feature = "test-hooks")]
        let tap = {
            let taps = EVENT_TAPS.lock().unwrap();
            let mine = taps.iter().find(|(root, _)| *root == req.output_root);
            mine.map(|(_, tap)| tap.clone())
        };
        #[cfg(feature = "test-hooks")]
        let sink = Tapped(tap, sink);
        let rep = Reporter::new(Arc::new(sink), engine::events::new_batch_id());
        // The export's token is its own: a re-plan never cancels it, so its skeleton must not replace the edit's.
        match session.export_listed(req, &rep, &cancel) {
            Ok((summary, lines, sources)) => {
                let run = RunDetail::Plain {
                    summary: summary.clone(),
                    lines,
                    sources,
                };
                send_end(tx, run.into(), Ok(summary));
            }
            Err(stopped) => send_stopped(tx, stopped),
        }
    });
}

/// The two messages that end a run, in the order the model needs them.
fn send_end(tx: &Sender<WorkerMsg>, detail: ExportDetail, done: Result<BatchSummary, String>) {
    let _ = tx.send(WorkerMsg::ExportDetail(Box::new(detail)));
    let _ = tx.send(WorkerMsg::ExportDone(done));
}

/// [`send_end`] for a run an engine error stopped.
fn send_stopped(tx: &Sender<WorkerMsg>, stopped: Stopped) {
    // Note SQ: not an export's end: nothing ran, and the model puts back what the start took.
    if let EngineError::PlanChanged(changed) = stopped.error {
        let _ = tx.send(WorkerMsg::PlanChanged(changed));
        return;
    }
    let failure = RunFailure::from(stopped);
    let message = failure.message.clone();
    let detail = ExportDetail {
        run: None,
        failed: Some(failure),
    };
    send_end(tx, detail, Err(message));
}

/// Note CN: the Also export (`start_also_listed`: the PBR, Vanilla and CM phases), tagged "export" like `spawn_export`, so
/// the `Panicked` router ends it. Sends `AlsoFinished`, `ExportDetail`, then `ExportDone`: an `Err` when the run failed or its PBR
/// phase did (CN56: `start_also_listed` returns `Ok` then, and nothing must be written after it); otherwise every phase's
/// counts, with the copies (left out of `batch_done`) counted as written. Then (final review I2) it waits for the
/// JSON the model wrote into the PBR folder, runs `finish_also` (the walk of the folders) and sends `AlsoWalked`.
pub fn spawn_export_also(
    tx: Sender<WorkerMsg>,
    session: Arc<Session>,
    req: BatchRequest,
    spec: engine::also::AlsoSpec,
    cancel: CancelToken,
) {
    #[cfg(any(test, feature = "test-hooks"))]
    let cancel_between = CANCEL_BETWEEN_FOLDERS.get();
    spawn_guarded(tx, "export", move |tx| {
        let sink: Arc<dyn EventSink> = Arc::new(ChannelSink(tx.clone()));
        #[cfg(any(test, feature = "test-hooks"))]
        let sink = match cancel_between {
            true => Arc::new(CancelAtBatchDone(cancel.clone(), ChannelSink(tx.clone()))),
            false => sink,
        };
        export_also(tx, sink, &session, req, &spec, &cancel);
    });
}

/// `spawn_export_also` on this thread, its events into `sink`.
fn export_also(
    tx: &Sender<WorkerMsg>,
    sink: Arc<dyn EventSink>,
    session: &Session,
    req: BatchRequest,
    spec: &engine::also::AlsoSpec,
    cancel: &CancelToken,
) {
    let (engine, cache) = (session.engine(), session.cache());
    let checked = engine.check(req).map_err(Stopped::from);
    let run = match checked
        .and_then(|c| engine::also::start_also_listed(engine, cache, c, spec, sink, cancel))
    {
        Err(stopped) => return send_stopped(tx, stopped),
        Ok(run) => run,
    };
    let (json_tx, json_rx) = std::sync::mpsc::channel();
    let before = run.summary.notes.len();
    let summary = Box::new(run.summary.clone());
    let _ = tx.send(WorkerMsg::AlsoFinished(summary, json_tx));
    let detail = RunDetail::Also(run.summary.clone()).into();
    send_end(tx, detail, also_done(&run.summary));
    // A model that dropped the sender (a panic, a new export) sends nothing: no extra file, never a hang.
    let extra = json_rx.recv().unwrap_or_default();
    let mut s = engine::also::finish_also(run, &extra, cancel);
    s.notes.drain(..before);
    let _ = tx.send(WorkerMsg::AlsoWalked(Box::new(s)));
}

/// An Also export's `ExportDone`: `Err` when its PBR phase failed (CN56), else every phase's counts with the copies
/// (left out of `batch_done`) counted as written.
pub(crate) fn also_done(s: &engine::also::AlsoSummary) -> Result<BatchSummary, String> {
    match &s.error {
        Some((engine::also::Phase::Pbr, msg, _)) => Err(msg.clone()),
        _ => {
            let mut b = s.combined();
            b.converted += s.copied;
            Ok(b)
        }
    }
}

/// A plan, with a panic turned into this plan's failure, so a superseded plan's panic is dropped by its
/// generation like any stale result (audit left-out).
fn plan_result(f: impl FnOnce() -> Result<PlanView, PlanFailure>) -> Result<PlanView, PlanFailure> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|p| {
        Err(PlanFailure {
            exit_code: 3,
            message: format!("internal error in plan: {}", panic_text(&*p)),
        })
    })
}

pub fn spawn_plan(
    tx: Sender<WorkerMsg>,
    session: Arc<Session>,
    req: BatchRequest,
    cancel: CancelToken,
    generation: u64,
    root: PathBuf,
) {
    let refused = move |e| {
        let result = Err(PlanFailure {
            exit_code: 3,
            message: format!("could not start planning: {e}"),
        });
        WorkerMsg::Planned { generation, result }
    };
    spawn_or_send(tx, "plan", refused, move |tx| {
        let mut req = req;
        let recipes = crate::model::recipes_written(&req);
        let progress = PlanProgress::default();
        req.plan_progress = Some(progress.clone());
        let events = Arc::new(VecSink::default());
        let (stop, stop_rx) = std::sync::mpsc::channel();
        let ticker = plan_ticker(tx.clone(), &root, progress, generation, stop_rx);
        let ticker = match ticker {
            Ok(ticker) => ticker,
            Err(e) => {
                let result = Err(PlanFailure {
                    exit_code: 3,
                    message: format!("could not start planning: {e}"),
                });
                let _ = tx.send(WorkerMsg::Planned { generation, result });
                return;
            }
        };
        let rep = Reporter::new(events.clone(), engine::events::new_batch_id());
        let result = plan_result(|| {
            // Note FL3: the one storing call; `replan` cancels this token before the next edit's plan starts.
            session
                .plan_and_keep(req, &rep, &cancel)
                .map(|plan| PlanView {
                    planned: crate::model::old_names::planned(&plan),
                    print: Some(Arc::new(engine::print::PlanPrint::of(&plan))),
                    recipes,
                    ..PlanView::build(&plan, &events.take(), &session, &root)
                })
                .map_err(PlanFailure::from)
        });
        // The ticker's last report is queued before `Planned`, so none of this generation follows it.
        drop(stop);
        let _ = ticker.join();
        let _ = tx.send(WorkerMsg::Planned { generation, result });
    });
}

/// One edit's inputs to a fast re-plan (`spawn_partial`).
pub struct PartialEdit {
    /// The session's skeleton when the edit was made, read before its full plan starts: read in the partial's thread,
    /// it could be the one that plan stored meanwhile, which already holds the edit.
    pub skeleton: Option<Arc<engine::skeleton::Skeleton>>,
    pub req: BatchRequest,
    /// The current entry of every `[files]` key changed since the last landed full plan (`None`: removed).
    pub changed: Vec<(String, Option<toml::Table>)>,
    /// The edit's `edit_seq`.
    pub seq: u64,
}

/// Fast re-plan (R2 §5): `Session::replan_sets_on` the edit's skeleton for its changed keys, sent as
/// `Partial { seq }`. Never cancelled: a newer edit's `seq` drops it. When `latest` (the newest edit's `seq`, with a
/// partial or not) has moved past `seq` before the work starts, it is skipped and an `Err` is sent.
pub fn spawn_partial(
    tx: Sender<WorkerMsg>,
    session: Arc<Session>,
    edit: PartialEdit,
    latest: Arc<std::sync::atomic::AtomicU64>,
    root: PathBuf,
) {
    let PartialEdit {
        skeleton,
        req,
        changed,
        seq,
    } = edit;
    let refused = move |e| WorkerMsg::Partial {
        seq,
        result: Err(e),
    };
    spawn_or_send(tx, "partial plan", refused, move |tx| {
        if latest.load(Ordering::SeqCst) > seq {
            let result = Err("superseded by a newer partial plan".to_string());
            let _ = tx.send(WorkerMsg::Partial { seq, result });
            return;
        }
        let events = Arc::new(VecSink::default());
        let rep = Reporter::new(events.clone(), engine::events::new_batch_id());
        // A panic is this partial's failure: the full plan behind it reports for itself.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            session
                .replan_sets_on(
                    skeleton.as_deref(),
                    &req,
                    &changed,
                    &rep,
                    &CancelToken::default(),
                )
                .map(|p| {
                    let view = PlanView {
                        recipes: crate::model::recipes_written(&req),
                        ..PlanView::build(&p.plan, &events.take(), &session, &root)
                    };
                    (view, p.scope)
                })
                .map_err(|e| e.to_string())
        }))
        .unwrap_or_else(|p| Err(format!("partial plan panicked: {}", panic_text(&*p))));
        let _ = tx.send(WorkerMsg::Partial { seq, result });
    });
}

/// The source side of the preview: the chain the encoder would receive (nothing is encoded).
pub fn spawn_source(
    tx: Sender<WorkerMsg>,
    session: Arc<Session>,
    job: ResolvedJob,
    face: usize,
    max: u32,
    cancel: CancelToken,
    token: u64,
) {
    let refused = move |e| WorkerMsg::Source {
        token,
        result: Err(e),
    };
    spawn_or_send(tx, "preview", refused, move |tx| {
        let result = or_send(
            tx,
            || {
                session
                    .preview_source_face(&job, face, max, &cancel)
                    .map(|p| Arc::new(SourceOut::new(p)))
                    .map_err(|e| e.to_string())
            },
            |e| WorkerMsg::Source {
                token,
                result: Err(e),
            },
        );
        let _ = tx.send(WorkerMsg::Source { token, result });
    });
}

/// Both sides: encode every mip within `max` and decode them again for the heatmap and the fallback path.
pub fn spawn_encode(
    tx: Sender<WorkerMsg>,
    session: Arc<Session>,
    job: ResolvedJob,
    max: u32,
    cancel: CancelToken,
    token: u64,
    rdo: bool,
) {
    let refused = move |e| WorkerMsg::Encoded {
        token,
        result: Err(e),
    };
    spawn_or_send(tx, "preview", refused, move |tx| {
        let result = or_send(
            tx,
            || {
                let cap = crate::model::cube_cross::preview_cap(&job, max);
                let preview = if rdo {
                    session.preview(&job, cap, &cancel)
                } else {
                    session.preview_without_rdo(&job, cap, &cancel)
                };
                preview
                    .map(|r| {
                        Arc::new(
                            PreviewOut {
                                note: None,
                                decoded: Decoded::of(&r),
                                subtype: Some(job.profile.subtype),
                                result: r,
                            }
                            .decode_if_cpu_path(),
                        )
                    })
                    .map_err(|e| e.to_string())
            },
            |e| WorkerMsg::Encoded {
                token,
                result: Err(e),
            },
        );
        let _ = tx.send(WorkerMsg::Encoded { token, result });
    });
}

/// A DDS input shows only its own bytes: read the file, keep the mips within `max`, decode them. `subtype`: what its
/// name says it is.
pub fn spawn_dds(
    tx: Sender<WorkerMsg>,
    path: PathBuf,
    subtype: Option<Subtype>,
    max: u32,
    token: u64,
) {
    let refused = move |e| WorkerMsg::Encoded {
        token,
        result: Err(e),
    };
    spawn_or_send(tx, "preview", refused, move |tx| {
        let result = or_send(
            tx,
            || dds_preview(&path, max).map(|o| Arc::new(PreviewOut { subtype, ..o })),
            |e| WorkerMsg::Encoded {
                token,
                result: Err(e),
            },
        );
        let _ = tx.send(WorkerMsg::Encoded { token, result });
    });
}

/// Note FI1: decode the skipped DDS and loose ingredient tile images in order, one message each.
pub fn spawn_dds_thumbs(
    tx: Sender<WorkerMsg>,
    paths: Vec<(PathBuf, SourceStamp)>,
    cancel: CancelToken,
) {
    spawn_guarded(tx, "dds thumbnails", move |tx| {
        for (path, stamp) in paths {
            if cancel.is_cancelled() {
                return;
            }
            // A decoder panic fails this file only (it lands as a refused file, not read again), not the batch.
            let thumb = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("dds"))
                {
                    dds_thumbnail(&path)
                } else {
                    engine::load::load_image(&path)
                        .map(|(img, info)| engine::session::make_thumbnail(&img, &info))
                        .map_err(|e| e.to_string())
                }
            }))
            .unwrap_or_else(|_| Err("the thumbnail decoder panicked".to_string()))
            .map(Arc::new);
            if cancel.is_cancelled() {
                return;
            }
            let reply = WorkerMsg::DdsThumb {
                cancel: cancel.clone(),
                path,
                stamp,
                thumb,
            };
            if tx.send(reply).is_err() {
                return;
            }
        }
    });
}

/// Meshes view (plan A Task 12): scan `source` into the store at `db` (opened on this thread; the UI keeps its own
/// read connection). `procs` lists running process names for the PGPatcher gate. Progress and the result go to `tx`;
/// a panic becomes `Panicked { what: "scan" }`.
pub fn start_scan(
    source: modscan::scan::Source,
    db: PathBuf,
    procs: fn() -> Vec<String>,
    tx: Sender<WorkerMsg>,
    cancel: Arc<std::sync::atomic::AtomicBool>,
) {
    let refused = |why| {
        let error = modscan::ScanError::Io(std::io::Error::other(why));
        WorkerMsg::Scanned(Err(modscan::ScanError::NotStarted(Box::new(error))))
    };
    spawn_or_send(tx, "scan", refused, move |tx| {
        let progress = |p: modscan::scan::Progress| {
            let _ = tx.send(WorkerMsg::ScanProgress {
                done: p.done,
                total: p.total,
                phase: p.phase,
            });
        };
        let result = modscan::store::Store::open_to_scan(&db).and_then(|mut store| {
            if store.replaced() {
                let _ = tx.send(WorkerMsg::StoreReplaced);
            }
            match modscan::scan::run(&source, &mut store, &cancel, &progress, &procs) {
                // The store is not as it was before this scan, whatever stopped it.
                Err(modscan::ScanError::NotStarted(e)) if store.replaced() => Err(*e),
                r => r,
            }
        });
        let _ = tx.send(WorkerMsg::Scanned(result));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::also::{AlsoSpec, AlsoSummary, Phase};
    use engine::config::Target;
    use engine::overrides::parse_set;
    use engine::presets::{AlsoTarget, ExportConfig};
    use std::path::Path;

    #[test]
    fn a_cancelled_dds_worker_sends_nothing() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("input.dds");
        std::fs::write(&path, b"invalid").unwrap();
        let stamp = SourceStamp::of(&path).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = CancelToken::default();
        cancel.cancel();
        spawn_dds_thumbs(tx, vec![(path, stamp)], cancel);
        assert_eq!(rx.iter().count(), 0);
    }

    fn png(path: &Path, px: [u8; 3]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image::RgbImage::from_pixel(16, 16, image::Rgb(px))
            .save(path)
            .unwrap();
    }

    /// `mods/Mod` with a PBR set and a plain one, and its request; the Also folders go beside it.
    fn request(d: &Path) -> BatchRequest {
        let root = d.join("mods/Mod");
        let arm = root.join("textures/pbr/arm");
        png(&arm.join("steel.png"), [200; 3]);
        png(&arm.join("steel_n.png"), [128, 128, 255]);
        png(&arm.join("steel_rmaos.png"), [128, 255, 200]);
        png(&root.join("textures/clutter/cup_n.png"), [128, 128, 255]);
        let mut req = BatchRequest::new(vec![root], d.join("out"), Target::Cs);
        req.recursive = true;
        req.accept = engine::policy::AcceptSuggestions::High;
        req
    }

    fn spec(d: &Path) -> AlsoSpec {
        AlsoSpec {
            cfg: ExportConfig {
                also: vec![AlsoTarget::Vanilla, AlsoTarget::Cm],
                ..Default::default()
            },
            location: d.join("mods"),
            scanned: false,
            pbr_only: Default::default(),
        }
    }

    /// Runs the plain or the Also worker to its end; its `ExportDetail` and the `ExportDone` right after it.
    fn ended(
        req: BatchRequest,
        spec: Option<AlsoSpec>,
        cancel_between: bool,
    ) -> (ExportDetail, Result<BatchSummary, String>) {
        let session = Arc::new(Session::new().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = CancelToken::default();
        match spec {
            None => spawn_export(tx, session, req, cancel),
            Some(spec) => {
                CANCEL_BETWEEN_FOLDERS.set(cancel_between);
                spawn_export_also(tx, session, req, spec, cancel)
            }
        }
        let mut last = None;
        for msg in rx {
            match (last.take(), msg) {
                (Some(WorkerMsg::ExportDetail(d)), WorkerMsg::ExportDone(r)) => return (*d, r),
                (_, WorkerMsg::ExportDone(_)) => panic!("no detail just before the end"),
                (_, WorkerMsg::Panicked { message, .. }) => panic!("{message}"),
                (_, msg) => last = Some(msg),
            }
        }
        panic!("the worker sent no end");
    }

    fn also(d: ExportDetail) -> AlsoSummary {
        match d.run {
            Some(RunDetail::Also(s)) => s,
            other => panic!("{other:?}"),
        }
    }

    fn names(unmade: &[engine::unmade::Unmade]) -> Vec<String> {
        let mut v: Vec<String> = (unmade.iter())
            .filter_map(|u| u.input.as_ref()?.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    const ALL: [&str; 4] = ["cup_n.png", "steel.png", "steel_n.png", "steel_rmaos.png"];

    #[test]
    fn a_failed_export_keeps_its_exit_code_and_its_lists() {
        type Case = (&'static str, bool, fn(&Path, &mut BatchRequest), i32, bool);
        let bad_key: fn(&Path, &mut BatchRequest) =
            |_, r| r.overrides.push(parse_set("format=bc6h_uf16").unwrap());
        let no_input: fn(&Path, &mut BatchRequest) = |d, r| r.inputs = vec![d.join("mods/None")];
        let vanilla: fn(&Path, &mut BatchRequest) = |_, r| r.target = Some(Target::Vanilla.into());
        let no_preset: fn(&Path, &mut BatchRequest) = |_, r| r.preset = Some("none".into());
        let no_root: fn(&Path, &mut BatchRequest) =
            |d, _| std::fs::write(d.join("out"), b"a file").unwrap();
        let cases: [Case; 6] = [
            ("plain, plan", false, no_input, 2, false),
            ("plain, setup", false, no_preset, 2, false),
            ("plain, output root", false, no_root, 3, true),
            ("Also, plan", true, no_input, 2, false),
            ("Also, Vanilla preflight", true, bad_key, 2, false),
            ("Also, after its PBR plan", true, vanilla, 2, true),
        ];
        for (what, with_also, breaks, code, listed) in cases {
            let d = tempfile::tempdir().unwrap();
            let mut req = request(d.path());
            breaks(d.path(), &mut req);
            let (detail, done) = ended(req, with_also.then(|| spec(d.path())), false);
            assert_eq!(detail.exit_code(), code, "{what}: {detail:?}");
            assert!(detail.run.is_none(), "{what}");
            let failed = detail.failed.expect(what);
            assert_eq!(done, Err(failed.message.clone()), "{what}");
            let want: &[&str] = if listed { &ALL } else { &[] };
            assert_eq!(names(&failed.unmade), want, "{what}");
        }
        // An unwritable PBR folder leaves the summary, which holds the error and the list.
        let d = tempfile::tempdir().unwrap();
        let req = request(d.path());
        std::fs::write(d.path().join("mods/Mod PBR"), b"a file").unwrap();
        let (detail, done) = ended(req, Some(spec(d.path())), false);
        assert_eq!(detail.exit_code(), 3);
        let s = also(detail);
        let (phase, message, _) = s.error.as_ref().unwrap();
        assert_eq!((*phase, done), (Phase::Pbr, Err(message.clone())));
        assert_eq!(names(&s.unmade), ALL);
        assert_eq!(s.not_run, [Phase::Vanilla, Phase::Cm]);
    }

    /// The export with a manifest that can't be read in the folder of `phase`; the folders before it are clean.
    /// `want` is all it lists as not made; no folder that ended holds any.
    fn folder_error(phase: Phase, name: &str, want: &[&str]) -> AlsoSummary {
        let d = tempfile::tempdir().unwrap();
        let req = request(d.path());
        let manifest = d.path().join("mods").join(name).join("_sdc/manifest.jsonl");
        std::fs::create_dir_all(manifest).unwrap();
        let (detail, done) = ended(req, Some(spec(d.path())), false);
        assert_eq!(done.unwrap().exit_code(), 0, "guard: the rest is clean");
        assert_eq!(detail.exit_code(), 3);
        let s = also(detail);
        assert_eq!(s.error.as_ref().map(|e| e.0), Some(phase));
        assert_eq!(unmade_lines(&s.unmade, d.path()), want);
        for (ended, b) in &s.phases {
            assert!(b.unmade.is_empty(), "{ended:?}: {:?}", b.unmade);
        }
        s
    }

    /// Each entry as `why: input -> output: reason`, below `d`, sorted.
    fn unmade_lines(unmade: &[engine::unmade::Unmade], d: &Path) -> Vec<String> {
        let below = |p: &Option<PathBuf>| match p {
            Some(p) => (p.strip_prefix(d).unwrap().to_string_lossy()).replace('\\', "/"),
            None => "none".into(),
        };
        let mut v: Vec<String> = (unmade.iter())
            .map(|u| {
                let (input, output) = (below(&u.input), below(&u.output));
                format!("{:?}: {input} -> {output}: {}", u.why, u.reason)
            })
            .collect();
        v.sort();
        v
    }

    #[test]
    fn a_vanilla_error_after_a_clean_pbr_folder_is_the_exit_code() {
        let s = folder_error(
            Phase::Vanilla,
            "Mod Vanilla",
            &[
                "NotRun: mods/Mod/textures/clutter/cup_n.png -> mods/Mod Vanilla/textures/clutter/cup_n.dds: not started",
                "NotRun: mods/Mod/textures/pbr/arm/steel.png -> mods/Mod Vanilla/textures/arm/steel.dds: not started",
                "NotRun: mods/Mod/textures/pbr/arm/steel_n.png -> mods/Mod Vanilla/textures/arm/steel_n.dds: not started",
            ],
        );
        assert_eq!(s.not_run, [Phase::Cm]);
    }

    #[test]
    fn a_cm_error_after_two_clean_folders_is_the_exit_code() {
        let s = folder_error(
            Phase::Cm,
            "Mod CM",
            &["NotRun: mods/Mod/textures/pbr/arm/steel.png -> mods/Mod CM/textures/arm/steel_m.dds: not started"],
        );
        assert_eq!(s.phases.len(), 2);
    }

    #[test]
    fn a_cancel_between_two_folders_is_partial() {
        let d = tempfile::tempdir().unwrap();
        let req = request(d.path());
        let (detail, done) = ended(req, Some(spec(d.path())), true);
        let done = done.unwrap();
        assert!(done.cancelled.is_empty() && done.exit_code() == 0, "guard");
        assert_eq!(detail.exit_code(), 1);
        let s = also(detail);
        assert_eq!(s.cancelled_after, Some(Phase::Pbr));
        assert_eq!(s.not_run, [Phase::Vanilla, Phase::Cm]);
    }

    /// The lines are `convert`'s, in its order: a fill that can't land, a key and a `--set` glob that match nothing.
    /// `convert` prints them before it starts, so a run that can't make its output folder has them too.
    #[test]
    fn a_plain_export_keeps_the_lines_convert_prints() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("in");
        png(&root.join("textures/a/x.png"), [120, 90, 60]);
        png(&root.join("textures/a/x_mask.png"), [90; 3]);
        let toml = "[files.\"textures/a/none\"]\nformat = \"bc7\"\n[files.\"textures/a/x_mask\"]\n\
                    helper.role = \"opacity\"\nhelper.fills = [\"diffuse.a\", \"n.a\"]\n";
        std::fs::write(root.join("sdc.toml"), toml).unwrap();
        let mut req = BatchRequest::new(vec![root], d.path().join("out"), Target::Cs);
        req.recursive = true;
        req.accept = engine::policy::AcceptSuggestions::High;
        req.overrides = [
            "file:**/x.png.subtype=diffuse",
            "alpha.policy=blend",
            "file:**/nope.png.format=bc7",
        ]
        .map(|s| parse_set(s).unwrap())
        .to_vec();
        let mut blocked = req.clone();
        blocked.output_root = d.path().join("file");
        std::fs::write(&blocked.output_root, b"no folder").unwrap();
        let (detail, done) = ended(req, None, false);
        assert_eq!(detail.exit_code(), 0);
        let Some(RunDetail::Plain { summary, lines, .. }) = detail.run else {
            panic!("a plain run");
        };
        assert_eq!(Ok(summary), done);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines[0].starts_with("helper x_mask.png: n.a not filled: "));
        assert_eq!(lines[1], engine::api::unmatched_key_line("textures/a/none"));
        assert!(lines[2].contains("file:**/nope.png"), "{}", lines[2]);

        let (detail, done) = ended(blocked, None, false);
        assert!(detail.run.is_none() && done.is_err(), "{detail:?}");
        let failed = detail.failed.unwrap();
        assert!(!failed.unmade.is_empty(), "it stopped after its plan");
        assert_eq!(failed.lines, lines);
    }

    #[test]
    fn a_plan_failure_is_the_engines_error() {
        for (e, code) in [
            (EngineError::Usage("usage".into()), 2),
            (EngineError::Config("config".into()), 2),
            (EngineError::Fatal("fatal".into()), 3),
        ] {
            let message = e.to_string();
            let f = PlanFailure::from(e);
            assert_eq!((f.message, f.exit_code), (message, code));
        }
    }

    #[test]
    fn a_plan_failure_has_the_engines_exit_code() {
        let session = Arc::new(Session::new().unwrap());
        for (preset, folder, want) in [(Some("none"), "mods/Mod", 2), (None, "mods/None", 2)] {
            let d = tempfile::tempdir().unwrap();
            let mut req = request(d.path());
            req.preset = preset.map(Into::into);
            req.inputs = vec![d.path().join(folder)];
            let (tx, rx) = std::sync::mpsc::channel();
            let root = req.inputs[0].clone();
            spawn_plan(tx, session.clone(), req, CancelToken::default(), 1, root);
            let failure = rx
                .into_iter()
                .find_map(|m| match m {
                    WorkerMsg::Planned { result, .. } => Some(result.err()),
                    _ => None,
                })
                .flatten();
            assert_eq!(failure.expect("a failure").exit_code, want);
        }
    }

    #[test]
    fn a_replaced_preview_stops_checking_destinations() {
        let cancel = engine::api::CancelToken::default();
        let mut visited = 0;
        let paths = ["first", "second", "third"].iter().map(|p| {
            visited += 1;
            if visited == 2 {
                cancel.cancel();
            }
            std::path::Path::new(p)
        });
        let result = super::check_destinations(
            &mut Default::default(),
            std::path::Path::new(""),
            paths,
            &cancel,
        );
        assert_eq!(visited, 2);
        assert!(result.is_err());
    }
    #[test]
    fn a_panicking_plan_is_a_plan_failure_of_its_generation() {
        let r = super::plan_result(|| panic!("boom"));
        let Err(f) = r else { panic!("a failure") };
        assert!(f.message.contains("boom"), "{}", f.message);
        assert_eq!(f.exit_code, 3);
    }
}
