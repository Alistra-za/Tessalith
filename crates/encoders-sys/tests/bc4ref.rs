//! Pins the BC4 reference search (docs/research/bc4-family.md): `upstream` to the upstream rgbcx path, `search` to its
//! never-worse rule and to the patched C++ (BC3/BC4/BC5 entry points). The engine's end-to-end check is in
//! `crates/engine/tests/encode.rs`. The differential tests pin the bytes they compare (`bcenc/tests/support/pins.rs`,
//! `tests/pins/bc4ref/<test>.json`), keyed by entry point, channel, radius and cut.
use bcenc::bc4::{search_on, upstream};
use encoders_sys::{bc3_encode_block, bc4_encode_block, bc5_encode_block};
use gen::blocks;
use pins::{expect, Expect, Streams};

#[path = "../../bcenc/tests/support/gen.rs"]
mod gen;
#[path = "../../bcenc/tests/support/paths.rs"]
mod paths;
#[path = "../../bcenc/tests/support/pins.rs"]
mod pins;

fn streams(test: &str) -> Streams {
    Streams::open(&pins::test_dir("bc4ref"), test)
}

const RADII: [u32; 3] = [4, 5, 10];

/// `bc4::search` on every code path the machine has (`paths::paths()`, so `SDC_BCENC_PATHS` is honoured and a
/// named path that is missing panics): the paths must agree byte for byte, and the one result goes to the caller's
/// comparison, so every check below holds on every path.
fn search(v: &[u8; 16], radius: u32, guard: Option<u8>) -> [u8; 8] {
    let mut all = paths::paths().into_iter();
    let first = all.next().expect("no code path available");
    let want = search_on(first, v, radius, guard);
    for p in all {
        assert_eq!(
            search_on(p, v, radius, guard),
            want,
            "{v:?} r {radius} guard {guard:?}: path {} differs from {}",
            p.name(),
            first.name()
        );
    }
    want
}

fn px(v: &[u8; 16], ch: usize) -> [[u8; 4]; 16] {
    let mut p = [[7u8; 4]; 16];
    for i in 0..16 {
        p[i][ch] = v[i];
    }
    p
}

/// The alpha half of `bc3_encode_block` for texels `v` (the colour half is not under test).
fn bc3_alpha(v: &[u8; 16], r: u32, cut: u8) -> [u8; 8] {
    bc3_encode_block(&px(v, 3), r, cut, false)[..8]
        .try_into()
        .unwrap()
}

fn sse(b: &[u8; 8], v: &[u8; 16]) -> u64 {
    let mut d = [0u8; 16];
    bcdec_rs::bc4(b, &mut d, 4, false);
    d.iter()
        .zip(v)
        .map(|(&x, &y)| (x as i64 - y as i64).pow(2) as u64)
        .sum()
}

fn flips(b: &[u8; 8], v: &[u8; 16]) -> u32 {
    let mut d = [0u8; 16];
    bcdec_rs::bc4(b, &mut d, 4, false);
    d.iter()
        .zip(v)
        .filter(|(&x, &y)| (x >= 128) != (y >= 128))
        .count() as u32
}

#[test]
fn upstream_port_equals_ffi() {
    let mut s = streams("upstream_port_equals_ffi");
    let key = |ch: usize, r: u32| format!("channel={ch}:radius={r:02}");
    for v in blocks(20_000) {
        for ch in 0..4 {
            let p = px(&v, ch);
            for r in RADII {
                let got = upstream(&v, r);
                assert_eq!(
                    got,
                    encoders_sys::bc4_encode_block_flags(
                        &p,
                        ch,
                        r,
                        encoders_sys::BC4_USE_ALL_MODES
                    ),
                    "{v:?} ch {ch} r {r}"
                );
                s.feed(&key(ch, r), &got, 1);
            }
        }
    }
    let want: Vec<Expect> = (0..4)
        .flat_map(|ch| RADII.map(|r| expect(key(ch, r), 20_000, 8)))
        .collect();
    s.finish(&want);
}

#[test]
fn search_never_worse() {
    for v in blocks(20_000) {
        for r in [4, 5, 10] {
            let s = upstream(&v, r);
            let a = search(&v, r, None);
            assert!(sse(&a, &v) <= sse(&s, &v), "{v:?} r {r}");
            let g = search(&v, r, Some(128));
            assert!(sse(&g, &v) <= sse(&s, &v), "{v:?} r {r} guard");
            assert!(flips(&g, &v) <= flips(&s, &v), "{v:?} r {r} guard");
        }
    }
}

#[test]
fn const_and_binary_blocks_unchanged() {
    let mut checker = [0u8; 16];
    for (i, x) in checker.iter_mut().enumerate() {
        *x = if (i + i / 4) % 2 == 0 { 0 } else { 255 };
    }
    for v in [[0u8; 16], [255; 16], [77; 16], checker] {
        assert_eq!(search(&v, 5, None), upstream(&v, 5), "{v:?}");
        assert_eq!(search(&v, 5, Some(128)), upstream(&v, 5), "{v:?}");
    }
}

#[test]
fn trimmed_range_beats_upstream_on_near_extremes() {
    let v = [
        0, 0, 1, 2, 40, 80, 120, 160, 200, 253, 254, 255, 255, 255, 128, 64,
    ];
    assert!(sse(&search(&v, 5, None), &v) < sse(&upstream(&v, 5), &v));
}

// The vendored C++ (shim flags BC4_SDC_SEARCH, plus BC4_SDC_GUARD128 for BC3 alpha) equals the reference byte for
// byte; radius 10 is `max`.
#[test]
fn ffi_equals_reference() {
    let mut s = streams("ffi_equals_reference");
    let bs = blocks(20_000);
    for (i, v) in bs.iter().enumerate() {
        let w = &bs[(i + 1) % bs.len()];
        for r in RADII {
            for ch in 0..4 {
                let p = px(v, ch);
                let want = search(v, r, None);
                assert_eq!(bc4_encode_block(&p, ch, r), want, "{v:?} ch {ch} r {r}");
                s.feed(&format!("bc4:channel={ch}:radius={r:02}"), &want, 1);
            }
            let want = search(v, r, Some(128));
            assert_eq!(bc3_alpha(v, r, 128), want, "{v:?} bc3 r {r}");
            s.feed(&format!("bc3_alpha:cut=128:radius={r:02}"), &want, 1);
            let mut p = px(v, 0);
            for t in 0..16 {
                p[t][1] = w[t];
            }
            let e = bc5_encode_block(&p, r);
            let (red, green) = (search(v, r, None), search(w, r, None));
            assert_eq!(e[..8], red, "{v:?} bc5 r half r {r}");
            assert_eq!(e[8..], green, "{w:?} bc5 g half r {r}");
            s.feed(&format!("bc5:radius={r:02}"), &[red, green].concat(), 1);
        }
    }
    let mut want = Vec::new();
    for r in RADII {
        for ch in 0..4 {
            want.push(expect(format!("bc4:channel={ch}:radius={r:02}"), 20_000, 8));
        }
        want.push(expect(
            format!("bc3_alpha:cut=128:radius={r:02}"),
            20_000,
            8,
        ));
        want.push(expect(format!("bc5:radius={r:02}"), 20_000, 16));
    }
    s.finish(&want);
}

/// The flag constants in `encoders-sys` reach the C++ as the reference expects (they are only mirrored by hand).
#[test]
fn flag_constants_select_the_reference_arms() {
    use encoders_sys::{
        bc4_encode_block_flags, BC4_SDC_GUARD128, BC4_SDC_SEARCH, BC4_USE_ALL_MODES,
    };
    let mut s = streams("flag_constants_select_the_reference_arms");
    let key = |flags: &str, r: u32| format!("flags={flags}:radius={r:02}");
    for v in blocks(400) {
        let p = px(&v, 0);
        for r in RADII {
            let f = BC4_USE_ALL_MODES | BC4_SDC_SEARCH;
            let want = search(&v, r, None);
            assert_eq!(bc4_encode_block_flags(&p, 0, r, f), want, "{v:?} r {r}");
            s.feed(&key("all_modes+search", r), &want, 1);
            let g = f | BC4_SDC_GUARD128;
            let want = search(&v, r, Some(128));
            assert_eq!(
                bc4_encode_block_flags(&p, 0, r, g),
                want,
                "{v:?} r {r} guard"
            );
            s.feed(&key("all_modes+search+guard128", r), &want, 1);
        }
    }
    let want: Vec<Expect> = RADII
        .iter()
        .flat_map(|&r| {
            ["all_modes+search", "all_modes+search+guard128"].map(|f| expect(key(f, r), 400, 8))
        })
        .collect();
    s.finish(&want);
}

#[test]
fn bc5_halves_equal_bc4_per_channel() {
    let bs = blocks(4_000);
    for (i, v) in bs.iter().enumerate() {
        let w = &bs[(i + 1) % bs.len()];
        let mut p = px(v, 0);
        for t in 0..16 {
            p[t][1] = w[t];
        }
        let e = bc5_encode_block(&p, 5);
        assert_eq!(e[..8], bc4_encode_block(&p, 0, 5), "{v:?}");
        assert_eq!(e[8..], bc4_encode_block(&p, 1, 5), "{w:?}");
    }
}

#[test]
fn guard_only_on_bc3() {
    // First block of `blocks(20_000)` where the guard changes the reference result.
    let v = [
        101, 185, 152, 193, 87, 248, 130, 84, 241, 174, 246, 200, 103, 217, 60, 5,
    ];
    let (v4, v5) = (search(&v, 5, None), search(&v, 5, Some(128)));
    assert_ne!(v4, v5);
    let mut s = streams("guard_only_on_bc3");
    assert_eq!(bc4_encode_block(&px(&v, 0), 0, 5), v4);
    s.feed("bc4:channel=0:radius=05", &v4, 1);
    assert_eq!(bc5_encode_block(&px(&v, 0), 5)[..8], v4);
    s.feed("bc5:radius=05:half=0", &v4, 1);
    assert_eq!(bc3_alpha(&v, 5, 128), v5);
    s.feed("bc3_alpha:cut=128:radius=05", &v5, 1);
    s.finish(&[
        expect("bc4:channel=0:radius=05", 1, 8),
        expect("bc5:radius=05:half=0", 1, 8),
        expect("bc3_alpha:cut=128:radius=05", 1, 8),
    ]);
}

/// The BC3 guard counts flips across the cutoff it is given (Note FM): the C++ equals the reference for other cutoffs,
/// through `bc3_encode_block` and through the `mode_flag` bits 8..15 directly, and the cutoff does change blocks.
#[test]
fn guard_follows_the_cutoff() {
    use encoders_sys::{
        bc4_encode_block_flags, BC4_SDC_GUARD128, BC4_SDC_SEARCH, BC4_USE_ALL_MODES,
    };
    const RADIUS: u32 = 5;
    const CUTS: [u8; 3] = [64, 128, 200];
    let mut s = streams("guard_follows_the_cutoff");
    let key = |entry: &str, cut: u8| format!("{entry}:cut={cut:03}:radius=05");
    let mut differs = 0;
    for v in blocks(4096) {
        for cut in CUTS {
            let want = search(&v, RADIUS, Some(cut));
            assert_eq!(bc3_alpha(&v, RADIUS, cut), want, "{v:?} cut {cut}");
            s.feed(&key("bc3_alpha", cut), &want, 1);
            let f = BC4_USE_ALL_MODES | BC4_SDC_SEARCH | BC4_SDC_GUARD128 | (cut as u32) << 8;
            assert_eq!(
                bc4_encode_block_flags(&px(&v, 0), 0, RADIUS, f),
                want,
                "{v:?} flags cut {cut}"
            );
            s.feed(&key("bc4_flags", cut), &want, 1);
        }
        differs += (search(&v, RADIUS, Some(200)) != search(&v, RADIUS, Some(128))) as u32;
    }
    assert!(differs > 0, "the cutoff never changed a block");
    let want: Vec<Expect> = CUTS
        .iter()
        .flat_map(|&cut| ["bc3_alpha", "bc4_flags"].map(|e| expect(key(e, cut), 4096, 8)))
        .collect();
    s.finish(&want);
}
