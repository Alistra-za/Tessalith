//! Pins the BC4 reference search (docs/research/bc4-family.md): `upstream` to the upstream rgbcx path, `search` to its
//! never-worse rule, and bcenc's BC3/BC4/BC5 entry points to the patched C++'s. The engine's end-to-end check is in
//! `crates/engine/tests/encode.rs`. The differential tests pin the reference's bytes (`support/pins.rs`,
//! `tests/pins/bc4_search/<test>.json`), keyed by entry point, channel, radius and cut. The run that wrote the pins
//! also asserted them equal to the vendored C++'s entry points, which left the build after commit e2423519.
use bcenc::bc4::{search_on, upstream};
use bcenc::{Bc1Search, Path};
use gen::blocks;
use pins::{expect, Expect, Streams};
use std::num::NonZeroU8;

#[path = "support/gen.rs"]
mod gen;
#[path = "support/paths.rs"]
mod paths;
#[path = "support/pins.rs"]
mod pins;

fn streams(test: &str) -> Streams {
    Streams::open(&pins::test_dir("bc4_search"), test)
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

/// `f` on every code path the machine has (`paths::paths()`): the paths must agree byte for byte; returns the one
/// result.
fn on_every_path<const N: usize>(what: &str, f: impl Fn(Path) -> [u8; N]) -> [u8; N] {
    let mut all = paths::paths().into_iter();
    let first = all.next().expect("no code path available");
    let want = f(first);
    for p in all {
        assert_eq!(
            f(p),
            want,
            "{what}: path {} differs from {}",
            p.name(),
            first.name()
        );
    }
    want
}

/// bcenc's BC4 entry point (`bc4_encode_block`) on channel `ch` of `p`, on every path and through the public wrapper.
fn bc4_entry(p: &[[u8; 4]; 16], ch: usize, r: u32) -> [u8; 8] {
    let got = on_every_path("bc4", |path| bcenc::bc4_encode_block_on(path, p, ch, r));
    assert_eq!(bcenc::bc4_encode_block(p, ch, r), got, "bc4 public wrapper");
    got
}

/// bcenc's BC5 entry point (`bc5_encode_block`), on every path and through the public wrapper.
fn bc5_entry(p: &[[u8; 4]; 16], r: u32) -> [u8; 16] {
    let got = on_every_path("bc5", |path| bcenc::bc5_encode_block_on(path, p, r));
    assert_eq!(bcenc::bc5_encode_block(p, r), got, "bc5 public wrapper");
    got
}

/// The alpha half of bcenc's BC3 entry point (`bc3_encode_block`) at `cut` for alpha `v`, on every path and through
/// the public wrapper.
fn bc3_alpha_entry(v: &[u8; 16], r: u32, cut: NonZeroU8) -> [u8; 8] {
    let p = px(v, 3);
    let got = on_every_path("bc3", |path| {
        bcenc::bc3_encode_block_raw_cut_on(path, &p, r, cut.get(), false, Bc1Search::Default)
    });
    assert_eq!(
        bcenc::bc3_encode_block(&p, r, cut, false),
        got,
        "bc3 public wrapper"
    );
    got[..8].try_into().unwrap()
}

/// HELPER-ONLY coverage: the vendored C++'s raw-flags interface (`bc4_encode_block_flags`: `BC4_USE_ALL_MODES |
/// BC4_SDC_SEARCH`, `BC4_SDC_GUARD128`, the cut in `mode_flag` bits 8..15) left the build after commit e2423519 and has
/// no bcenc entry point. Its pinned streams (`flags=…`, `bc4_flags:…`) are now fed by the reference search with that
/// guard, so they check [`search`] alone, not an entry point.
fn flags_arm_helper_only(v: &[u8; 16], r: u32, guard: Option<u8>) -> [u8; 8] {
    search(v, r, guard)
}

fn px(v: &[u8; 16], ch: usize) -> [[u8; 4]; 16] {
    let mut p = [[7u8; 4]; 16];
    for i in 0..16 {
        p[i][ch] = v[i];
    }
    p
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
            for r in RADII {
                s.feed(&key(ch, r), &upstream(&v, r), 1);
            }
        }
    }
    let want: Vec<Expect> = (0..4)
        .flat_map(|ch| RADII.map(|r| expect(key(ch, r), 20_000, 8)))
        .collect();
    s.finish(&want);
}

/// M6 Track D: the palette the search scores with (`bc4::pal`) is what bcdec (and D3D hardware) decodes, for every
/// endpoint pair in both the 8-value and the 6-value mode; otherwise the search optimises for a palette nobody
/// decodes.
#[test]
fn pal_equals_bcdec_for_every_endpoint_pair() {
    // Texel i uses selector i % 8 (3 bits per texel after the two endpoint bytes).
    let sels: u64 = (0..16u64).fold(0, |acc, i| acc | ((i % 8) << (3 * i)));
    for e0 in 0..=255u8 {
        for e1 in 0..=255u8 {
            let mut blk = [0u8; 8];
            blk[..2].copy_from_slice(&[e0, e1]);
            blk[2..].copy_from_slice(&sels.to_le_bytes()[..6]);
            let mut dec = [0u8; 16];
            bcdec_rs::bc4(&blk, &mut dec, 4, false);
            assert_eq!(bcenc::bc4::pal(e0, e1), dec[..8], "endpoints ({e0}, {e1})");
        }
    }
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

// bcenc's BC4, BC3 and BC5 entry points against the pins of the vendored C++'s entry points (shim flags
// BC4_SDC_SEARCH, plus BC4_SDC_GUARD128 for BC3 alpha), which the run that wrote them asserted equal to the
// reference search. Radius 10 is `max`.
#[test]
fn ffi_equals_reference() {
    let mut s = streams("ffi_equals_reference");
    let bs = blocks(20_000);
    let cut = NonZeroU8::new(128).unwrap();
    for (i, v) in bs.iter().enumerate() {
        let w = &bs[(i + 1) % bs.len()];
        for r in RADII {
            for ch in 0..4 {
                let got = bc4_entry(&px(v, ch), ch, r);
                s.feed(&format!("bc4:channel={ch}:radius={r:02}"), &got, 1);
            }
            let got = bc3_alpha_entry(v, r, cut);
            s.feed(&format!("bc3_alpha:cut=128:radius={r:02}"), &got, 1);
            let mut p = px(v, 0);
            for t in 0..16 {
                p[t][1] = w[t];
            }
            s.feed(&format!("bc5:radius={r:02}"), &bc5_entry(&p, r), 1);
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

/// HELPER-ONLY (see [`flags_arm_helper_only`]): the C++ flag arms (`BC4_USE_ALL_MODES | BC4_SDC_SEARCH`, then with
/// `BC4_SDC_GUARD128`) equalled the reference's search without and with the guard; the pins hold those bytes, and
/// the reference search now feeds them.
#[test]
fn flag_constants_select_the_reference_arms() {
    let mut s = streams("flag_constants_select_the_reference_arms");
    let key = |flags: &str, r: u32| format!("flags={flags}:radius={r:02}");
    for v in blocks(400) {
        for r in RADII {
            let got = flags_arm_helper_only(&v, r, None);
            s.feed(&key("all_modes+search", r), &got, 1);
            let got = flags_arm_helper_only(&v, r, Some(128));
            s.feed(&key("all_modes+search+guard128", r), &got, 1);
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

/// The guard reaches bcenc's BC3 alpha half only: its BC4 and BC5 entry points give the unguarded search.
#[test]
fn guard_only_on_bc3() {
    // First block of `blocks(20_000)` where the guard changes the reference result.
    let v = [
        101, 185, 152, 193, 87, 248, 130, 84, 241, 174, 246, 200, 103, 217, 60, 5,
    ];
    let (v4, v5) = (search(&v, 5, None), search(&v, 5, Some(128)));
    assert_ne!(v4, v5);
    let mut s = streams("guard_only_on_bc3");
    assert_eq!(bcenc::bc4_encode_block(&px(&v, 0), 0, 5), v4);
    s.feed("bc4:channel=0:radius=05", &v4, 1);
    assert_eq!(bcenc::bc5_encode_block(&px(&v, 0), 5)[..8], v4);
    s.feed("bc5:radius=05:half=0", &v4, 1);
    let cut = NonZeroU8::new(128).unwrap();
    assert_eq!(bcenc::bc3_encode_block(&px(&v, 3), 5, cut, false)[..8], v5);
    s.feed("bc3_alpha:cut=128:radius=05", &v5, 1);
    s.finish(&[
        expect("bc4:channel=0:radius=05", 1, 8),
        expect("bc5:radius=05:half=0", 1, 8),
        expect("bc3_alpha:cut=128:radius=05", 1, 8),
    ]);
}

/// The BC3 guard counts flips across the cutoff it is given (Note FM): bcenc's BC3 entry point against the pins of
/// the C++'s `bc3_encode_block` for other cutoffs; the C++'s `mode_flag` bits 8..15 stream is helper-only now
/// ([`flags_arm_helper_only`]); and the cutoff does change blocks.
#[test]
fn guard_follows_the_cutoff() {
    const RADIUS: u32 = 5;
    const CUTS: [u8; 3] = [64, 128, 200];
    let mut s = streams("guard_follows_the_cutoff");
    let key = |entry: &str, cut: u8| format!("{entry}:cut={cut:03}:radius=05");
    let mut differs = 0;
    for v in blocks(4096) {
        for cut in CUTS {
            let got = bc3_alpha_entry(&v, RADIUS, NonZeroU8::new(cut).unwrap());
            s.feed(&key("bc3_alpha", cut), &got, 1);
            let got = flags_arm_helper_only(&v, RADIUS, Some(cut));
            s.feed(&key("bc4_flags", cut), &got, 1);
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
