//! H10: a canonical path key is built in one buffer. The counter is a global allocator that counts this thread's
//! allocation calls, so the file is a test binary of its own.
use nif::path::canon_mesh;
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

/// Allocation calls (alloc and realloc) `f` makes on this thread.
fn calls(f: impl FnOnce()) -> usize {
    let before = CALLS.with(Cell::get);
    f();
    CALLS.with(Cell::get) - before
}

#[test]
fn canon_mesh_of_a_nonempty_path_allocates_once() {
    for raw in [
        "Meshes\\Armor\\Iron\\X.NIF",
        "\\\\Meshes/Armor/x.nif",
        "  /Meshes\\a  ",
    ] {
        let mut out = String::new();
        let n = calls(|| out = canon_mesh(raw));
        assert!(!out.is_empty());
        assert_eq!(n, 1, "{raw:?}");
    }
}
