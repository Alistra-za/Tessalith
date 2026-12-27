//! The background shader compile (03 §1.4): plain-data jobs in, plain-data results out. Only plain data crosses
//! threads (`ExpandedSource`, `Defines`, `Compiled` are `Send`); the render thread owns every device object.
use crate::compile::{cached, compile, Compiled, CompiledPair, ProgramKey};
use crate::permutation::Defines;
use crate::source::ExpandedSource;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, PoisonError};

/// Spec §2.2: two workers, below-normal priority, not a setting (the encoder shares the CPU).
pub const WORKERS: usize = 2;

/// Starts the error text of a job whose compiler panicked (not memoised by the renderer).
pub const PANIC_PREFIX: &str = "internal error:";

fn is_current(live: &Option<(Arc<AtomicU64>, u64)>) -> bool {
    live.as_ref()
        .is_none_or(|(a, e)| a.load(Ordering::Relaxed) == *e)
}

pub struct CompileJob {
    /// `ProgramKey::pair` of the two stage keys.
    pub key: ProgramKey,
    pub src: Arc<ExpandedSource>,
    pub vs: Defines,
    pub ps: Defines,
    pub cache_dir: PathBuf,
    /// The renderer's load counter and its value when the job was queued; a pool worker drops a job whose
    /// load was replaced since (trace #16). `None`: always runs.
    pub live: Option<(Arc<AtomicU64>, u64)>,
}

impl CompileJob {
    /// False once a newer load replaced the one that queued this job.
    pub fn is_current(&self) -> bool {
        is_current(&self.live)
    }
}

#[derive(Debug, Clone)]
pub struct CompileDone {
    pub key: ProgramKey,
    pub result: Result<Arc<CompiledPair>, String>,
    /// The job's [`CompileJob::live`]: a newer load may come between the job's end and this result being applied.
    pub live: Option<(Arc<AtomicU64>, u64)>,
}

impl CompileDone {
    /// False once a newer load replaced the one that queued the job.
    pub fn is_current(&self) -> bool {
        is_current(&self.live)
    }
}

/// One stage: a disk-cache hit, or a compile.
fn stage(job: &CompileJob, d: &Defines, target: &str) -> Result<Compiled, String> {
    match cached(&job.src, d, target, &job.cache_dir) {
        Some(c) => Ok(c),
        None => compile(&job.src, d, target, &job.cache_dir),
    }
}

/// Both stages.
fn pair(job: &CompileJob) -> Result<CompiledPair, String> {
    let vs = stage(job, &job.vs, "vs_5_0").map_err(|e| format!("vs: {e}"))?;
    let ps = stage(job, &job.ps, "ps_5_0").map_err(|e| format!("ps: {e}"))?;
    Ok(CompiledPair { vs, ps })
}

/// Compiles (or reads from the disk cache) both stages. A panic inside the compiler becomes an error result, so a
/// job is never lost and a shape never stays `Pending` for ever.
pub fn run_job(job: CompileJob) -> CompileDone {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pair(&job)))
        .unwrap_or_else(|_| Err(format!("{PANIC_PREFIX} the shader compiler panicked")));
    CompileDone {
        live: job.live,
        key: job.key,
        result: result.map(Arc::new),
    }
}

fn lower_priority() {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
    };
    // SAFETY: the pseudo-handle of the calling thread is always valid.
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
}

/// `threads` workers at below-normal priority. Every finished job goes to `sink` on the worker thread (the GUI's
/// sink sends it into the render loop's own queue). Dropping the pool lets idle workers exit; a job already
/// running finishes first.
pub struct CompilePool {
    tx: Sender<CompileJob>,
}

impl CompilePool {
    pub fn new(threads: usize, sink: impl Fn(CompileDone) + Send + Sync + 'static) -> CompilePool {
        let (tx, rx) = channel::<CompileJob>();
        let rx = Arc::new(Mutex::new(rx));
        let sink = Arc::new(sink);
        for n in 0..threads.max(1) {
            let (rx, sink) = (rx.clone(), sink.clone());
            let _ = std::thread::Builder::new()
                .name(format!("shader-compile-{n}"))
                .spawn(move || {
                    lower_priority();
                    loop {
                        // The lock is held while waiting: the other workers queue behind it, which is fine.
                        let job = rx.lock().unwrap_or_else(PoisonError::into_inner).recv();
                        let Ok(job) = job else { break };
                        // Dropped, no result: `load_inner` already cleared `inflight`, so nothing waits for it.
                        if !job.is_current() {
                            continue;
                        }
                        sink(run_job(job));
                    }
                });
        }
        CompilePool { tx }
    }

    pub fn submit(&self, job: CompileJob) {
        let _ = self.tx.send(job);
    }
}
