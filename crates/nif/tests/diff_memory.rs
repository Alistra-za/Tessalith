//! `diff` copies no name once for each block that has it (Note OY). Alone in its binary: it counts all allocations.
mod builder;

use builder::{scenes, Nif};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

struct Counted;

// SAFETY: every call goes to `System` unchanged; the counters only watch.
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        PEAK.fetch_max(NOW.fetch_add(l.size(), Relaxed) + l.size(), Relaxed);
        // SAFETY: as the caller promises.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        NOW.fetch_sub(l.size(), Relaxed);
        // SAFETY: as the caller promises.
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static ALLOCATOR: Counted = Counted;

#[test]
fn a_long_name_on_thousands_of_blocks_is_not_copied_for_each() {
    let mut n = Nif::new(100);
    let (root, long) = (n.string("Root"), n.string(&"n".repeat(100_000)));
    let children: Vec<i32> = (1..=2000).collect();
    n.block("NiNode", scenes::node(root, &[], &children));
    for _ in &children {
        n.block("NiNode", scenes::node(long, &[], &[]));
    }
    let b = n.bytes();
    let before = NOW.load(Relaxed);
    PEAK.store(before, Relaxed);
    let d = nif::diff::diff(&b, &b).unwrap();
    assert!(d.blocks.is_empty());
    let most = PEAK.load(Relaxed) - before;
    assert!(most < 50 << 20, "{most} bytes at the peak");
}
