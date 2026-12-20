//! Test hook (`test-hooks` feature only): per-thread counts of the visits the planner's per-file lookups make, so a
//! test can tell a lookup that grows with the batch from one that does not. A test reads the counts of its own thread,
//! so it drives each counted function directly (the planner's worker threads count on their own). Without the feature the `visit!` calls compile to nothing.
#![cfg(feature = "test-hooks")]
use std::cell::Cell;

/// One counted lookup of the planner.
#[derive(Clone, Copy, Debug)]
pub enum Row {
    /// `helper::report::reports`: sets examined while finding who shares a file.
    ReportShares,
    /// `api::explicit_shaders`: set and choice pairs examined.
    ExplicitShaders,
    /// `helper::plan::plan_fills`: jobs examined while choosing a fill's target.
    FillTargets,
    /// `pack::plan::plan_packing`: files examined while reading a recipe source's explicit read.
    PackImages,
    /// `api::set_by_key`: set keys compared while finding a candidate's set.
    SetLookup,
    /// `api::join_members`: set keys compared while finding a join's host.
    JoinKeys,
    /// `api::map_members`: skipped-file records examined for a kept DDS.
    SkippedPaths,
    /// `also::derive_sets`: jobs and skipped records indexed by set, and sets looked up.
    DerivedKeys,
}

thread_local! {
    static COUNTS: [Cell<u64>; 8] = const { [const { Cell::new(0) }; 8] };
}

#[doc(hidden)]
pub fn add(row: Row, n: u64) {
    COUNTS.with(|c| c[row as usize].set(c[row as usize].get() + n));
}

/// The visits `row` has made on this thread since [`reset`].
#[doc(hidden)]
pub fn get(row: Row) -> u64 {
    COUNTS.with(|c| c[row as usize].get())
}

/// Zeroes this thread's counts.
#[doc(hidden)]
pub fn reset() {
    COUNTS.with(|c| c.iter().for_each(|x| x.set(0)));
}
