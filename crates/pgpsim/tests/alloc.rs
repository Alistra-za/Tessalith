//! H06: the `match1`..`match8` and `slot1`..`slot8` key names are static, so indexing, failed candidates and the slot
//! pass allocate no key strings. The counter is a global allocator that counts this thread's allocation calls, so the
//! file is a test binary of its own. Each `OLD_*` is the count the formatting code made, measured before the change.
mod common;
use common::{sdc_default, shape, NIF};
use pgpsim::{prepare, shape_matches, simulate_file, MatchIndex, SimResult};
use serde_json::{json, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    static CALLS: Cell<usize> = const { Cell::new(0) };
}

struct Counting;
// SAFETY: forwards every call to the system allocator; only bumps a per-thread counter.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let _ = CALLS.try_with(|c| c.set(c.get() + 1));
        // SAFETY: the caller's layout contract passes straight through to `System`.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: `p` and `l` come from this allocator, which only forwards to `System`.
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let _ = CALLS.try_with(|c| c.set(c.get() + 1));
        // SAFETY: `p`, `l` and `n` come from this allocator's caller and pass straight through to `System`.
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static COUNTING: Counting = Counting;

/// Allocation calls (alloc and realloc) `f` makes on this thread, and its result.
fn calls<T>(f: impl FnOnce() -> T) -> (usize, T) {
    let before = CALLS.with(Cell::get);
    let out = f();
    (CALLS.with(Cell::get) - before, out)
}

const ENTRIES: usize = 1000;
const OLD_INDEX: usize = 14_000;
const SHAPES: usize = 100;
const CANDIDATES: usize = 100;
const OLD_MATCH: usize = 210_000;
const OLD_FILE: usize = 93;

#[test]
fn indexing_and_failed_candidates_build_no_match_key_strings() {
    let prepared: Vec<Value> = (0..ENTRIES)
        .map(|i| {
            prepare(
                &json!({"match_diffuse": format!("rock{i}_d")}),
                &Value::Null,
            )
        })
        .collect();
    let (n, ix) = calls(|| MatchIndex::new(&prepared));
    assert_eq!(ix, MatchIndex::new(&prepared));
    assert!(
        n + 8 * ENTRIES <= OLD_INDEX,
        "{n} calls to index {ENTRIES} entries, {OLD_INDEX} before"
    );

    // `path_contains` fails, so each candidate falls through to the `matchN` loop.
    let cands: Vec<Value> = (0..CANDIDATES)
        .map(|i| prepare(&json!({"path_contains": format!("zzz{i}")}), &Value::Null))
        .collect();
    let shapes: Vec<_> = (0..SHAPES)
        .map(|i| {
            shape(&[
                &format!("textures\\landscape\\rock{i}_d.dds"),
                &format!("textures\\landscape\\rock{i}_n.dds"),
            ])
        })
        .collect();
    let (n, hits) = calls(|| {
        shapes
            .iter()
            .flat_map(|s| cands.iter().map(|c| shape_matches(c, NIF, &s.slots)))
            .filter(|&m| m)
            .count()
    });
    assert_eq!(hits, 0);
    assert!(
        n + 8 * SHAPES * CANDIDATES <= OLD_MATCH,
        "{n} calls for {SHAPES} shapes x {CANDIDATES} failed candidates, {OLD_MATCH} before"
    );
}

#[test]
fn one_file_simulation_builds_no_slot_key_strings() {
    let entries = [json!({"match_diffuse": "rock01_d"})];
    let source = shape(&[
        "textures\\landscape\\rock01_d.dds",
        "textures\\landscape\\rock01_n.dds",
    ]);
    let default = sdc_default();
    let run = || simulate_file(&entries, &default, NIF, &source, &|_| true);
    assert!(matches!(run(), SimResult::Patched { .. }));
    let (n, r) = calls(run);
    assert!(matches!(r, SimResult::Patched { .. }));
    // `apply_slots` runs twice (the missing check and the application), eight `slotN` keys each. `OLD_FILE` was
    // measured with the one-buffer path keys (H10) already in place, so only the key strings differ.
    assert!(
        n + 16 <= OLD_FILE,
        "{n} calls for one simulate_file, {OLD_FILE} before"
    );
}
