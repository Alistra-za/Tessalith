//! Test hook (`test-hooks` feature only): counts of the visits the planner's per-file lookups make and of the indexes
//! it builds, so a test can tell a lookup that grows with the batch from one that does not. Each count is kept per
//! thread (`get`, for a test that drives one function) and process-wide (`total`, for a test that plans a whole batch
//! on the planner's worker threads; that test must be the only one of its binary that counts). Without the feature
//! the `visit!` calls compile to nothing.
#![cfg(feature = "test-hooks")]
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

/// One counted lookup or index build of the planner.
#[derive(Clone, Copy, Debug)]
pub enum Row {
    /// `helper::report::reports`: sets visited while indexing who shares a file.
    GroupIndexes,
    GroupEndings,
    ReportShares,
    /// `helper::report::reports`: sharer indexes built.
    SharerBuilds,
    /// `api::explicit_shaders`: sets and choices visited.
    ExplicitShaders,
    /// `api::explicit_shaders`: folded-id indexes built.
    ShaderBuilds,
    /// `helper::plan::plan_fills`: jobs examined while choosing a fill's target.
    FillTargets,
    /// `pack::plan::plan_packing`: files visited while indexing and looking up a recipe source's explicit read.
    PackImages,
    /// `pack::plan::plan_packing`: image-path indexes built.
    PackBuilds,
    /// `api::set_by_key`: set keys compared while finding a candidate's set.
    SetLookup,
    /// `group::join_*`: set keys compared while finding a join's host.
    JoinKeys,
    /// `group::join_*`: sortedness checks of the sets.
    SortChecks,
    /// `api::map_members`: skipped-file records indexed and looked up for a kept DDS.
    SkippedPaths,
    /// `api::KeptDds`: kept-DDS indexes built.
    KeptBuilds,
    /// `also::derive_sets`: jobs and skipped records indexed by set, and sets looked up.
    DerivedKeys,
    /// `also::derive_sets`: per-set indexes built.
    DerivedBuilds,
    /// `api::plan_sets`: member-name splits of the planner's `split_for`.
    MemberSplits,
    /// `AnalysisCache::file` and `file_in_memory`: probes of the in-memory file map.
    CacheProbes,
    /// `AnalysisCache::file`: lookups that went on to the disk store.
    CacheDiskGets,
    /// `derive::plan::plan_derived`: `_m` names built for sets left out.
    LeftOutNames,
    /// `policy::ranked_overrides`: ranked override lists built.
    RankedLists,
    /// `policy::glob_match_input`: hashes of the compiled-glob cache's map, one per operation (`CountingHasher`).
    GlobProbes,
    /// `reuse::Donors::index`: indexes built over the manifest's records.
    DonorBuilds,
    /// `reuse::Donors::find`: records looked at.
    DonorVisits,
    /// `pack::plan::plan_packing`: output paths folded while indexing the writers and looking up an explicit packed path.
    PackOutputs,
    /// Planning pass 2, job and file visits to locate fill targets.
    FillLookups,
    /// Packing pass 1, cancelled paths visited and looked up.
    CancelledPaths,
    /// Packing jobs visited to apply raw-input warnings.
    RetagJobs,
    /// Files visited to build the no-set key index.
    NoSetFiles,
    /// `discover::find`: walks of the inputs.
    Discoveries,
    /// `derive::plan::plan_derived`: owners of a kept height examined for a packed job.
    HeightOwners,
    /// `print::PlanPrint::of`: jobs hashed.
    PrintedJobs,
}

const ROWS: usize = Row::PrintedJobs as usize + 1;

thread_local! {
    static HERE: [Cell<u64>; ROWS] = const { [const { Cell::new(0) }; ROWS] };
}

static ALL: [AtomicU64; ROWS] = [const { AtomicU64::new(0) }; ROWS];

#[doc(hidden)]
pub fn add(row: Row, n: u64) {
    HERE.with(|c| c[row as usize].set(c[row as usize].get() + n));
    ALL[row as usize].fetch_add(n, Ordering::Relaxed);
}

/// The count of `row` on this thread since [`reset`].
#[doc(hidden)]
pub fn get(row: Row) -> u64 {
    HERE.with(|c| c[row as usize].get())
}

/// The count of `row` on every thread since [`reset`].
#[doc(hidden)]
pub fn total(row: Row) -> u64 {
    ALL[row as usize].load(Ordering::Relaxed)
}

/// Zeroes this thread's counts and the process-wide ones.
#[doc(hidden)]
pub fn reset() {
    HERE.with(|c| c.iter().for_each(|x| x.set(0)));
    ALL.iter().for_each(|x| x.store(0, Ordering::Relaxed));
}

/// A hasher that counts each finished hash as a [`Row::GlobProbes`] visit: a hash map hashes its key once per operation.
#[derive(Default)]
pub struct CountingHasher(std::collections::hash_map::DefaultHasher);

impl std::hash::Hasher for CountingHasher {
    fn write(&mut self, bytes: &[u8]) {
        self.0.write(bytes);
    }
    fn finish(&self) -> u64 {
        add(Row::GlobProbes, 1);
        self.0.finish()
    }
}
