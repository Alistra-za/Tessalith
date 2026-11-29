//! A declared length (`expected`) never sizes an allocation (audit 2026-10-14 finding 1, Note II1). The counter is a
//! global allocator that follows this thread's live bytes, so the file is a test binary of its own.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    static LIVE: Cell<i64> = const { Cell::new(0) };
    static PEAK: Cell<i64> = const { Cell::new(0) };
}

/// Adds `d` to this thread's live bytes. `try_with`: a thread that is starting or ending has no counter, and the
/// allocator must not panic there.
fn add(d: i64) {
    let _ = LIVE.try_with(|l| {
        let v = l.get() + d;
        l.set(v);
        let _ = PEAK.try_with(|p| p.set(p.get().max(v)));
    });
}

struct Counting;
// SAFETY: forwards every call to the system allocator; only adds per-thread counters.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        add(l.size() as i64);
        // SAFETY: the caller's layout contract passes straight through to `System`.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        add(-(l.size() as i64));
        // SAFETY: `p` and `l` come from this allocator, which only forwards to `System`.
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        add(n as i64 - l.size() as i64);
        // SAFETY: `p`, `l` and `n` come from this allocator's caller and pass straight through to `System`.
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static COUNTING: Counting = Counting;

#[test]
fn large_declared_length_does_not_preallocate() {
    let src: Vec<u8> = (0..1024u32).map(|i| (i * 7 % 251) as u8).collect();
    let mut frame = Vec::new();
    lz4f::compress_frame(&src, &mut frame).unwrap();

    let base = LIVE.with(Cell::get);
    PEAK.with(|p| p.set(base));
    let r = lz4f::decompress_frame(&frame, 512 * 1024 * 1024);
    let peak = PEAK.with(Cell::get) - base;

    match r {
        Err(lz4f::Error::TooShort { got, .. }) => assert_eq!(got, 1024),
        other => panic!("expected TooShort, got {other:?}"),
    }
    assert!(peak < 4 * 1024 * 1024, "peak live bytes {peak}");
}
