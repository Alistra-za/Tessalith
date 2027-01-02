//! Planning failures, source refusals, unmatched override messages and test hooks.

#[cfg(feature = "test-hooks")]
use super::error::CancelToken;
use crate::codes::Code;
use crate::events::Stage;
use crate::load::LoadError;
use crate::pack;
use crate::policy::*;
use crate::unmade::FailedRecipe;
#[cfg(feature = "test-hooks")]
use std::path::Path;
use std::path::PathBuf;
#[cfg(feature = "test-hooks")]
use std::sync::atomic::{AtomicU64, Ordering};

/// Why planning produced no job for a file: its Load failed, or it panicked at the stage it had entered.
pub(super) enum PlanFailure {
    /// A cache hit needs pixels after all. Only the dispatcher can wait for them.
    Deferred(u64),
    Load(LoadError),
    Panic(Stage, String),
    /// Assembling a packed image failed other than by a load error (spec §6.4): a source changed size after
    /// pass 1. A load error of a source is a `PlanFailure::Load`, handled like a pass-1 load failure.
    Pack(String),
}

impl PlanFailure {
    /// An assembly failure: a source's load error is a `Load`, anything else a `Pack`.
    pub(super) fn of_pack(e: pack::assemble::PackError) -> Self {
        match e {
            pack::assemble::PackError::Load(e) => PlanFailure::Load(e),
            e => PlanFailure::Pack(e.to_string()),
        }
    }
}

/// The §10 code of a load failure.
pub(super) fn load_code(e: &LoadError) -> Code {
    match e {
        LoadError::TooLarge { .. } => Code::DimTooLarge,
        LoadError::Decode { .. } => Code::InDecode,
    }
}

/// Note FQ1: a packed file or a cube that a late guard refuses lists what it reads for the end of the plan, as every
/// refused recipe does, and its recipe no longer says it runs.
pub(super) fn refuse_sources(
    j: &ResolvedJob,
    why: &str,
    packed: &mut pack::plan::PackPlan,
    faces: &mut Vec<(String, PathBuf)>,
) {
    if let Some(p) = &j.pack {
        pack::plan::fail_report(&mut packed.reports, &j.set_key, &j.output, why.to_string());
        packed.failed_recipes.push(FailedRecipe {
            set_key: j.set_key.clone(),
            kind: p.kind,
            sources: p.sources.iter().map(|s| s.path.clone()).collect(),
            unnamed: None,
        });
    }
    if let Some(cube) = &j.cube {
        let others = cube.sources.iter().filter(|s| s.path != j.input);
        faces.extend(others.map(|s| (j.set_key.clone(), s.path.clone())));
    }
}

/// The text line for a key of `Plan::unmatched_keys`.
pub fn unmatched_key_line(key: &str) -> String {
    let code = Code::CfgFileUnmatched.as_str();
    format!("info {code} {}", unmatched_key(key))
}

/// The `CFG-FILE-UNMATCHED` message.
pub(super) fn unmatched_key(key: &str) -> String {
    format!("[files] entry '{key}' matches no file")
}

#[cfg(feature = "test-hooks")]
pub(super) static KEY_PATH_FORMS: AtomicU64 = AtomicU64::new(0);

/// Test hook (`test-hooks` feature only): how many paths the unmatched `[files]` key check has turned into match
/// forms in this process.
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub fn key_path_forms() -> u64 {
    KEY_PATH_FORMS.load(Ordering::Relaxed)
}

/// Test hook (`test-hooks` feature only): when `SDC_TEST_CANCEL_ON` names an input's file name, planning cancels
/// the batch just before that file's Load, as a Ctrl-C would, so the CLI's cancelled-plan path can be tested
/// without a console.
#[cfg(feature = "test-hooks")]
pub(super) fn cancel_on_load_for_test(path: &Path, cancel: &CancelToken) {
    if std::env::var_os("SDC_TEST_CANCEL_ON")
        .is_some_and(|v| path.file_name() == Some(v.as_os_str()))
    {
        cancel.cancel();
    }
}

/// Test hook (`test-hooks` feature only, final review I1): when `SDC_TEST_PANIC_ON_PLAN` is `<file name>` or
/// `<file name>@<stage>` (`load`, the default, `analyse` or `resolve`), planning panics as that input enters that
/// stage, to prove per-file panic isolation while planning.
#[cfg(feature = "test-hooks")]
pub(super) fn panic_while_planning_for_test(path: &Path, stage: Stage) {
    let Some(v) = std::env::var_os("SDC_TEST_PANIC_ON_PLAN") else {
        return;
    };
    let v = v.to_string_lossy();
    let (name, at) = v.split_once('@').unwrap_or((&v, "load"));
    let at = match at {
        "analyse" => Stage::Analyse,
        "resolve" => Stage::Resolve,
        _ => Stage::Load,
    };
    if stage == at
        && path
            .file_name()
            .is_some_and(|n| n.to_string_lossy() == name)
    {
        panic!("test hook: SDC_TEST_PANIC_ON_PLAN");
    }
}
