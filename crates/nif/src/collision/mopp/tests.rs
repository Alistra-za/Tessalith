use super::compile::compile;
use super::prove::{prove, Proof};
use super::{Code, Fault, RADIUS};
use crate::collision::Triangle;

type Keyed = Vec<(u32, Triangle)>;

/// A tree in a space where a Havok unit is a code unit and the origin is 0, so a triangle is grown by 0.0045.
fn code(bytes: &[u8]) -> Code {
    Code {
        origin: [0.0; 3],
        w: 65536.0,
        bytes: bytes.to_vec(),
    }
}

fn cube(key: u32, lo: f32, hi: f32) -> (u32, Triangle) {
    (key, [[lo; 3], [hi; 3], [lo; 3]])
}

fn ours(tris: &Keyed) -> (Code, Proof) {
    let c = compile(tris).unwrap();
    let p = prove(&c, tris).unwrap();
    (c, p)
}

fn at(key: u32, x: f32) -> (u32, Triangle) {
    (key, [[x, 0.0, 0.0], [x + 0.5, 0.0, 0.0], [x, 0.5, 0.0]])
}

/// Every test on one axis, with the smallest and largest value of two things on it: one below, one above.
#[test]
fn each_test_hides_nothing_only_when_it_is_right() {
    let axes: [([f64; 3], f64); 13] = [
        ([1.0, 0.0, 0.0], 0.0),
        ([0.0, 1.0, 0.0], 0.0),
        ([0.0, 0.0, 1.0], 0.0),
        ([0.0, 0.5, 0.5], 0.0),
        ([0.0, 0.5, -0.5], 127.5),
        ([0.5, 0.0, 0.5], 0.0),
        ([0.5, 0.0, -0.5], 127.5),
        ([0.5, 0.5, 0.0], 0.0),
        ([0.5, -0.5, 0.0], 127.5),
        ([1.0 / 3.0; 3], 0.0),
        ([1.0 / 3.0, 1.0 / 3.0, -1.0 / 3.0], 85.0),
        ([1.0 / 3.0, -1.0 / 3.0, 1.0 / 3.0], 85.0),
        ([1.0 / 3.0, -1.0 / 3.0, -1.0 / 3.0], 170.0),
    ];
    for (n, (of, plus)) in axes.into_iter().enumerate() {
        // A point whose value on this axis is `v`, somewhere in the middle of the space.
        let point = |v: f64| {
            let middle = [100.0, 100.0, 100.0];
            let now: f64 = (0..3).map(|a| of[a] * middle[a]).sum::<f64>() + plus;
            let long: f64 = of.iter().map(|v| v * v).sum();
            [0, 1, 2].map(|a| (middle[a] + (v - now) * of[a] / long) as f32)
        };
        let thing = |key, lo: f64, hi: f64| (key, [point(lo), point(hi), point(lo)]);
        let op = n as u8;
        let passes = |bytes: &[u8], tris: &[(u32, Triangle)]| prove(&code(bytes), tris).is_ok();
        // Two things that touch at 100: the grown one ends a little further.
        let (left, right) = (thing(0, 90.0, 99.9), thing(1, 100.1, 110.0));
        let both = [left, right];
        assert!(passes(&[0x10 + op, 100, 100, 1, 0x30, 0x31], &both), "{n}");
        assert!(!passes(&[0x10 + op, 99, 100, 1, 0x30, 0x31], &both), "{n}");
        assert!(!passes(&[0x10 + op, 100, 101, 1, 0x30, 0x31], &both), "{n}");
        assert!(!passes(&[0x10 + op, 100, 100, 1, 0x31, 0x30], &both), "{n}");
        // The radius is part of it.
        let near = [thing(0, 90.0, 99.999), right];
        assert!(!passes(&[0x10 + op, 100, 100, 1, 0x30, 0x31], &near), "{n}");
        if n > 2 {
            continue;
        }
        // One number for both: below 100 + 1, and from 100 on.
        let up = [thing(0, 90.0, 100.9), right];
        assert!(passes(&[0x20 + op, 100, 1, 0x30, 0x31], &up));
        assert!(!passes(&[0x20 + op, 99, 1, 0x30, 0x31], &up));
        assert!(!passes(&[0x20 + op, 101, 1, 0x30, 0x31], &up));
        let far = [0x23 + op, 100, 100, 0, 1, 0, 2, 0xFF, 0x30, 0x31];
        assert!(passes(&far, &both));
        assert!(!passes(&[&far[..1], &[99], &far[2..]].concat(), &both));
        assert!(!passes(&[&far[..2], &[101], &far[3..]].concat(), &both));
        let one = [thing(0, 90.1, 109.9)];
        assert!(passes(&[0x26 + op, 90, 110, 0x30], &one));
        assert!(!passes(&[0x26 + op, 91, 110, 0x30], &one));
        assert!(!passes(&[0x26 + op, 90, 109, 0x30], &one));
        // In 65,536ths.
        assert!(passes(&[0x29 + op, 90, 0x10, 0, 109, 0xF0, 0, 0x30], &one));
        assert!(!passes(&[0x29 + op, 90, 0x1A, 0, 109, 0xF0, 0, 0x30], &one));
        assert!(!passes(&[0x29 + op, 90, 0x10, 0, 109, 0xE0, 0, 0x30], &one));
    }
}

/// From 100 to 116 on each axis, 16 times as large, is all of the space.
#[test]
fn a_rescale_counts_for_what_comes_after_it() {
    let thing = [cube(0, 101.0, 102.0)];
    let ok = |bytes: &[u8]| prove(&code(bytes), &thing);
    let filter = [0x26, 15, 33];
    for (op, by) in [(1u8, 2u32), (2, 4), (3, 8), (4, 16)] {
        let (lo, hi) = (by as u8 - 1, 2 * by as u8 + 1);
        let p = ok(&[op, 100, 100, 100, 0x26, lo, hi, 0x30]).unwrap();
        assert_eq!(
            p,
            Proof {
                depth: 0,
                scale: by
            }
        );
        assert!(ok(&[op, 100, 100, 100, 0x26, lo + 1, hi, 0x30]).is_err());
    }
    // Two of them, one after the other.
    let twice = [4, 100, 100, 100, 1, 10, 10, 10, 0x26, 11, 45, 0x30];
    assert_eq!(ok(&twice).unwrap().scale, 32);
    assert!(ok(&[&twice[..9], &[13], &twice[10..]].concat()).is_err());
    // The tests of 24 bits don't take part.
    ok(&[4, 100, 100, 100, 0x29, 100, 0, 0, 103, 0, 0, 0x30]).unwrap();
    // 2048 is the game's most.
    let far = |n: usize| [[4, 0, 0, 0].repeat(2), [1, 0, 0, 0].repeat(n), vec![0x30]].concat();
    assert_eq!(ok(&far(3)).unwrap().scale, 2048);
    assert_eq!(ok(&far(4)), Err(Fault::Scale { at: 20 }));
    assert_eq!(filter.len(), 3);
}

#[test]
fn keys_and_jumps() {
    let one = |bytes: &[u8], key: u32| prove(&code(bytes), &[cube(key, 1.0, 2.0)]).map(|_| ());
    for (bytes, key) in [
        (vec![0x4F], 31),
        (vec![0x50, 200], 200),
        (vec![0x51, 1, 2], 0x102),
        (vec![0x52, 1, 2, 3], 0x1_0203),
        (vec![0x53, 1, 2, 3, 4], 0x102_0304),
        (vec![0x09, 5, 0x31], 6),
        (vec![0x0A, 1, 0, 0x09, 2, 0x31], 0x103),
        (vec![0x0B, 1, 0, 0, 0, 0x31], 0x100_0001),
        (vec![0x05, 1, 0xFF, 0x30], 0),
        (vec![0x06, 0, 1, 0xFF, 0x30], 0),
        (vec![0x07, 0, 0, 1, 0xFF, 0x30], 0),
        (vec![0x70, 0, 0, 0, 6, 0xFF, 0x30], 0),
        // What stands behind the last leaf is no fault.
        (vec![0x30, 0xCD, 0xCD], 0),
    ] {
        assert_eq!(one(&bytes, key), Ok(()), "{bytes:x?}");
        assert_eq!(one(&bytes, key + 1), Err(Fault::Unknown(key)), "{bytes:x?}");
    }
    assert_eq!(one(&[0x05, 9, 0x30], 0), Err(Fault::End(11)));
    assert_eq!(one(&[0x52, 1], 0), Err(Fault::End(0)));
    assert_eq!(one(&[], 0), Err(Fault::End(0)));
    let ring = [0x70, 0, 0, 0, 0];
    assert_eq!(one(&ring, 0), Err(Fault::Bad { at: 0, byte: 0x70 }));
    assert_eq!(one(&[0x60], 0), Err(Fault::Bad { at: 0, byte: 0x60 }));
    // Of a split's own numbers: a key twice, and one that is nowhere.
    let two = [0x10, 255, 0, 1, 0x30, 0x30];
    assert_eq!(one(&two, 0), Err(Fault::Twice(0)));
    let both = [cube(0, 1.0, 2.0), cube(5, 1.0, 2.0)];
    assert_eq!(prove(&code(&[0x30]), &both), Err(Fault::Missing(5)));
    assert_eq!(
        prove(&code(&[0x30]), &[both[0], both[0]]),
        Err(Fault::Twice(0))
    );
    let deep = [
        [0x10, 255, 0, 1, 0x30].repeat(0),
        [0x10, 255, 0, 0].repeat(29),
        vec![0x30],
    ]
    .concat();
    assert_eq!(one(&deep, 0), Err(Fault::Deep(28)));
}

#[test]
fn what_is_no_number_fails() {
    let test = [0x26, 0, 255, 0x30];
    for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let t = [(0, [[1.0; 3], [v, 1.0, 1.0], [1.0; 3]])];
        assert!(prove(&code(&test), &t).is_err());
        assert!(compile(&t).is_err());
        let c = Code {
            w: v,
            ..code(&test)
        };
        assert!(prove(&c, &[cube(0, 1.0, 2.0)]).is_err());
    }
}

/// Does a box find a leaf? Straight from the rules, for a box of grid cells.
fn finds(c: &[u8], at: usize, lo: f64, hi: f64, out: &mut Vec<u32>) {
    let n = |i: usize| c.get(at + i).map_or(0.0, |v| f64::from(*v));
    match c.get(at) {
        Some(0x10) => {
            if lo < n(1) {
                finds(c, at + 4, lo, hi, out);
            }
            if hi >= n(2) {
                finds(c, at + 4 + n(3) as usize, lo, hi, out);
            }
        }
        Some(0x26) if hi >= n(1) && lo < n(2) => finds(c, at + 3, lo, hi, out),
        Some(b @ 0x30..=0x4F) => out.push(u32::from(b - 0x30)),
        _ => {}
    }
}

/// Every byte of a small tree with every value: what still passes also hides nothing from a box on a grid.
#[test]
fn each_changed_byte_is_found_or_harmless() {
    let line = |key, lo: f32, hi: f32| (key, [[lo, 1.0, 1.0], [hi, 1.0, 1.0], [lo, 1.0, 1.0]]);
    let all = [
        line(0, 10.1, 20.0),
        line(1, 30.1, 40.0),
        line(2, 35.1, 50.0),
    ];
    let tree = [
        0x10, 21, 30, 4, 0x26, 10, 21, 0x30, 0x10, 41, 35, 1, 0x31, 0x32,
    ];
    prove(&code(&tree), &all).unwrap();
    let (mut passed, mut found) = (0, 0);
    for i in 0..tree.len() {
        for v in 0..=255u8 {
            let mut t = tree;
            t[i] = v;
            // Instructions the small reader doesn't know are the prover's own business.
            if [0, 4, 8].contains(&i) && ![0x10, 0x26].contains(&v) {
                continue;
            }
            if prove(&code(&t), &all).is_err() {
                found += 1;
                continue;
            }
            passed += 1;
            for cell in 0..240 {
                let (lo, hi) = (f64::from(cell) / 4.0, f64::from(cell) / 4.0 + 0.25);
                let mut keys = vec![];
                finds(&t, 0, lo, hi, &mut keys);
                for (key, c) in &all {
                    let touches = f64::from(c[0][0]) <= hi && f64::from(c[1][0]) >= lo;
                    assert!(
                        !touches || keys.contains(key),
                        "byte {i} = {v}, box from {lo}"
                    );
                }
            }
        }
    }
    assert!(passed > tree.len() && found > 1000, "{passed} {found}");
}

#[test]
fn one_triangle_is_one_leaf() {
    let key = 1 << 18;
    let (c, p) = ours(&vec![at(key, 3.0)]);
    assert_eq!(c.bytes.len(), 13, "{:x?}", c.bytes);
    assert_eq!(c.bytes[9..], [0x52, 4, 0, 0]);
    assert_eq!(p.depth, 0);
    let low = [3.0 - RADIUS, -RADIUS, -RADIUS];
    assert_eq!(c.origin, low);
    assert_eq!(
        c.w,
        (254.0 * 65536.0 / (0.5 + 2.0 * f64::from(RADIUS))) as f32
    );
    assert!(compile(&[]).is_err());
}

/// The left side is as long as each kind of split can jump.
#[test]
fn a_far_branch_uses_the_long_split() {
    let mut kinds = [false; 3];
    for n in (2..200).chain([30_000]) {
        // All on one spot, so no test but the splits.
        let all: Keyed = (0..n).map(|i| at(i * 70_001, 0.0)).collect();
        let (c, p) = ours(&all);
        // Behind the first tests, which are the same for all.
        let split = c
            .bytes
            .iter()
            .position(|b| (0x10..0x26).contains(b))
            .unwrap();
        let s = &c.bytes[split..];
        let kind = match (s[0], s[3]) {
            (0x23..=0x25, _) => 1,
            (_, 4) if s[4] == 7 => 2,
            _ => 0,
        };
        let left = match kind {
            0 => usize::from(s[3]),
            1 => usize::from(s[5]) << 8 | usize::from(s[6]),
            _ => 70_000,
        };
        assert!(
            [0..=255, 256..=65_535, 65_536..=1 << 24][kind].contains(&left),
            "{n}"
        );
        kinds[kind] = true;
        if n == 30_000 {
            assert_eq!(p.depth, 15);
        }
    }
    assert_eq!(kinds, [true; 3]);
}

#[test]
fn far_clusters_stay_under_the_scale() {
    let cluster = |from: u32, x: f32| (0..64u32).map(move |i| at(from + i, x + 0.01 * i as f32));
    let all: Keyed = cluster(0, 0.0).chain(cluster(64, 400.0)).collect();
    let (_, p) = ours(&all);
    assert!(p.scale > 1 && p.scale <= 256, "{p:?}");
}

/// Of every length, and a mesh whose parts are nowhere near each other.
#[test]
fn many_triangles_are_all_found() {
    let mut seed = 7u32;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1 << 24) as f32
    };
    for (n, size) in [(3, 1.0), (50, 0.01), (500, 30.0), (3000, 2000.0)] {
        let mut corner = |c: [f32; 3], by: f32| c.map(|v| v + by * (next() - 0.5));
        let mut all: Keyed = vec![];
        for i in 0..n {
            let c = corner([0.0; 3], size);
            let t = [
                corner(c, size / 20.0),
                corner(c, size / 20.0),
                corner(c, size / 5.0),
            ];
            all.push((i * 70_001, t));
        }
        let (mut c, _) = ours(&all);
        // With two of its keys swapped it isn't right any more.
        let (a, b) = (all[0].1, all[1].1);
        (all[0].1, all[1].1) = (b, a);
        assert!(prove(&c, &all).is_err());
        (all[0].1, all[1].1) = (a, b);
        c.origin[0] += size / 100.0 + 0.01;
        assert!(prove(&c, &all).is_err());
    }
}
