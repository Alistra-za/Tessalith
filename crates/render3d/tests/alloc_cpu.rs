//! Allocation counts of the per-frame matrix maths (hot-path sweep H02, H03): `inverse4`, `world_rows` and
//! `ViewValues::new` need no heap scratch for the inverses and flattened world rows (the owned `Vec<Vec<f32>>` values remain). The counter is per thread (tests run in parallel), and a
//! global allocator makes this file a `[[test]]` of its own.
use render3d::scene::{inverse4, world_rows, Camera, Mat3x4, Mat4, View, ViewValues};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

mod common;

thread_local! {
    static CALLS: Cell<usize> = const { Cell::new(0) };
    /// Two sizes to watch for, and how often they were asked for.
    static WATCH: Cell<([usize; 2], usize)> = const { Cell::new(([0; 2], 0)) };
}

struct Counting;
// SAFETY: forwards every call to the system allocator; only bumps per-thread counters.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let _ = CALLS.try_with(|c| c.set(c.get() + 1));
        let _ = WATCH.try_with(|w| {
            let (sizes, n) = w.get();
            w.set((sizes, n + usize::from(sizes.contains(&l.size()))));
        });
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

/// Allocation calls this thread makes while `f` runs.
fn count<R>(f: impl FnOnce() -> R) -> (usize, R) {
    let before = CALLS.with(Cell::get);
    let r = f();
    (CALLS.with(Cell::get) - before, r)
}

fn view() -> View {
    let cam = Camera::Orbit {
        target: [10.0, -20.0, 30.0],
        yaw: 0.7,
        pitch: 0.4,
        distance: 250.0,
    };
    View::new(&cam, Some(([0.0, 0.0, 60.0], 40.0)), 1280, 720)
}

/// Today's (allocating) `inverse4`, kept as the reference the fixed-array one must equal bit for bit.
fn inverse4_reference(m: &Mat4) -> Mat4 {
    let a: Vec<f64> = m.iter().flatten().map(|&v| v as f64).collect();
    let mut inv = [0.0f64; 16];
    for (i, out) in inv.iter_mut().enumerate() {
        let (r, c) = (i / 4, i % 4);
        let minor: Vec<f64> = (0..4)
            .filter(|&rr| rr != c)
            .flat_map(|rr| (0..4).filter(move |&cc| cc != r).map(move |cc| (rr, cc)))
            .map(|(rr, cc)| a[rr * 4 + cc])
            .collect();
        let det3 = minor[0] * (minor[4] * minor[8] - minor[5] * minor[7])
            - minor[1] * (minor[3] * minor[8] - minor[5] * minor[6])
            + minor[2] * (minor[3] * minor[7] - minor[4] * minor[6]);
        *out = if (r + c) % 2 == 0 { det3 } else { -det3 };
    }
    let det: f64 = (0..4).map(|k| a[k] * inv[k * 4]).sum();
    let mut out = [[0.0f32; 4]; 4];
    if det.abs() > 1e-30 {
        for i in 0..16 {
            out[i / 4][i % 4] = (inv[i] / det) as f32;
        }
    }
    out
}

fn table() -> Vec<Mat4> {
    let v = view();
    let identity = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let general = [
        [2.0, -1.0, 0.5, 3.0],
        [0.25, 4.0, -2.0, 1.0],
        [1.5, 0.0, 3.0, -0.75],
        [-1.0, 2.0, 0.125, 5.0],
    ];
    let near_singular = [
        [1.0, 2.0, 3.0, 4.0],
        [2.0, 4.0, 6.0, 8.000001],
        [0.0, 1.0, 0.0, 1.0],
        [1.0, 0.0, 1.0, 0.0],
    ];
    let singular = [[1.0, 2.0, 3.0, 4.0]; 4];
    vec![
        identity,
        general,
        near_singular,
        singular,
        v.view,
        v.proj,
        v.view_proj,
    ]
}

#[test]
fn inverse4_equals_the_allocating_reference_bit_for_bit() {
    for m in table() {
        let (new, old) = (inverse4(&m), inverse4_reference(&m));
        let bits = |x: &Mat4| x.map(|r| r.map(f32::to_bits));
        assert_eq!(bits(&new), bits(&old), "{m:?}");
    }
}

#[test]
fn world_rows_is_view_world_in_register_order() {
    let v = view();
    let model: Mat3x4 = [
        [1.0, 0.5, 0.0, 100.0],
        [-0.0, 2.0, 0.25, -50.0],
        [0.125, 0.0, 3.0, 7.0],
    ];
    let w = world_rows(&v, &model);
    for (r, row) in model.iter().enumerate() {
        let want = [row[0], row[1], row[2], row[3] - v.eye[r]];
        let bits = |x: &[f32]| x.iter().map(|f| f.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(&w[r * 4..r * 4 + 4]), bits(&want), "row {r}");
    }
    assert!(v.eye.iter().any(|e| *e != 0.0));
}

/// Shapes of one permutation share its program: none takes a copy of the bytecode.
#[test]
fn ten_shapes_copy_no_bytecode() {
    let cache = tempfile::tempdir().unwrap();
    let mut r = common::renderer(cache.path(), common::FLAT);
    let shape = |i| common::plane_shape(i, common::IDENT, [1.0; 3], 0);
    let nif = render3d::ParsedNif {
        shapes: (0..10).map(shape).collect(),
        ..Default::default()
    };
    let rep = r.load_parsed(&nif, &|_| None);
    assert!(rep.compile_errors.is_empty(), "{rep:?}");
    // The vertex and the pixel shader, as the disk cache has them.
    let sizes: Vec<usize> = std::fs::read_dir(cache.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "cso"))
        .map(|p| std::fs::metadata(p).unwrap().len() as usize)
        .collect();
    assert_eq!(sizes.len(), 2, "one program");
    WATCH.set(([sizes[0], sizes[1]], 0));
    r.load_parsed(&nif, &|_| None);
    let copies = WATCH.replace(([0; 2], 0)).1;
    assert_eq!(copies, 0, "allocations as long as a shader");
}

#[test]
fn inverse4_allocates_nothing() {
    let m = view().view_proj;
    let (n, _) = count(|| inverse4(&m));
    assert_eq!(n, 0);
}

#[test]
fn world_rows_allocates_nothing() {
    let v = view();
    let model: Mat3x4 = [
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 2.0],
        [0.0, 0.0, 1.0, 3.0],
    ];
    let (n, _) = count(|| world_rows(&v, &model));
    assert_eq!(n, 0);
}

/// Before H02 one build made 215 allocations, 49 per `inverse4` x 4; the threshold is 215 - 68. The rest is the
/// `Vec<Vec<f32>>` representation, which stays (out of scope).
#[test]
fn one_view_values_build_drops_its_inverse_allocations() {
    let v = view();
    let (n, _) = count(|| ViewValues::new(&v));
    assert!(n <= THRESHOLD, "{n} allocations");
}
const THRESHOLD: usize = 147;
