//! Test hook (`test-hooks` feature only): lets a test act between the planner's dispatcher (which has read the
//! analysis cache and admitted a file) and that file's worker, which is otherwise a thread race.
#![cfg(feature = "test-hooks")]
use crate::analyse::{AnalyseHints, Analysis};
use crate::api::CancelToken;
use crate::image::SourceInfo;
use crate::policy::SourceStamp;
use crate::session::{AnalysisCache, Thumbnail};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// What happens to each dispatched input before its worker starts.
#[derive(Default)]
pub struct Boundary {
    /// Inputs another session has analysed meanwhile: each is written to the disk store (not to memory) under the
    /// stamp and hints the dispatcher used.
    pub late_disk_hits: Vec<(PathBuf, Analysis, SourceInfo)>,
    /// An input file name whose dispatch cancels the batch once it is admitted.
    pub cancel_on: Option<std::ffi::OsString>,
}

static HOOK: Mutex<Option<Boundary>> = Mutex::new(None);

/// Sets (or, with `None`, clears) the hook for every plan in this process.
pub fn set(b: Option<Boundary>) {
    *HOOK.lock().unwrap_or_else(|e| e.into_inner()) = b;
}

static BUDGET: Mutex<(u64, usize)> = Mutex::new((0, 0));

/// In the deferred-planning test process, force contention on zero-byte reads
/// and observe the admitted bytes when each worker reaches the read.
pub static DEFER_READS: std::sync::OnceLock<fn(u64)> = std::sync::OnceLock::new();

pub(crate) fn record_budget(used: (u64, usize)) {
    *BUDGET.lock().unwrap_or_else(|e| e.into_inner()) = used;
}

/// The (bytes, files) still admitted when the last plan's workers had all finished: (0, 0) unless a reservation leaked.
pub fn admitted_after_last_plan() -> (u64, usize) {
    *BUDGET.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn run(
    cache: &AnalysisCache,
    path: &Path,
    stamp: Option<SourceStamp>,
    hints: AnalyseHints,
    cancel: &CancelToken,
) {
    let guard = HOOK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(b) = guard.as_ref() else { return };
    if let (Some(s), Some(d), Some((_, a, info))) = (
        stamp,
        &cache.disk,
        b.late_disk_hits.iter().find(|(p, ..)| p == path),
    ) {
        let thumb = Thumbnail {
            width: 1,
            height: 1,
            rgba: vec![0; 4],
        };
        d.put_file(path, s, hints, a, *info, Some(&thumb));
    }
    if b.cancel_on.as_deref() == path.file_name() {
        cancel.cancel();
    }
}
