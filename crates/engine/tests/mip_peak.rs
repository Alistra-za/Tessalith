//! A separate binary keeps unrelated tests out of the process-wide allocation peak.
use engine::config::Effort;
use engine::mip_edit::{replace, Bake, Content, Options};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use texcore::dds::{header_bytes, DdsDesc, Format, ResolvedHeader};

struct Peak;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static HIGH: AtomicUsize = AtomicUsize::new(0);

// SAFETY: layouts and pointers pass straight through to System. Accounting never allocates.
unsafe impl GlobalAlloc for Peak {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        // SAFETY: the caller supplies a valid layout.
        let ptr = unsafe { System.alloc(l) };
        if !ptr.is_null() {
            HIGH.fetch_max(LIVE.fetch_add(l.size(), Relaxed) + l.size(), Relaxed);
        }
        ptr
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Relaxed);
        // SAFETY: p came from System with this layout.
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static ALLOC: Peak = Peak;

#[test]
fn bake_4096_stays_below_one_full_float_image() {
    let texture = |format: Format| {
        let mut bytes = header_bytes(
            &DdsDesc {
                width: 4096,
                height: 4096,
                format,
                srgb: false,
                header: ResolvedHeader::Dx10,
            },
            1,
        )
        .unwrap();
        bytes.resize(148 + texcore::dds::level_size(format, 4096, 4096), 0x40);
        bytes
    };
    let src = texture(Format::Rgba8);
    let normal = texture(Format::Bc7);
    let base = LIVE.load(Relaxed);
    HIGH.store(base, Relaxed);
    let out = replace(
        &src,
        Content::Linear,
        Options {
            bake: Some(Bake::Roughness(&normal)),
            ..Options::new(Effort::Fast)
        },
    )
    .unwrap();
    let peak = HIGH.load(Relaxed) - base;
    eprintln!("4K bake peak above inputs including output = {peak} bytes");
    assert!(out.len() > src.len());
    assert!(peak < 4096 * 4096 * 16, "{peak} bytes");
}
