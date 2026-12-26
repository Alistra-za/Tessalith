//! Collision read into triangles (Note KW).
mod builder;
use builder::{scenes, Nif, W};
use nif::collision::{read, Body, Kind, UNIT};
use nif::header::Header;

fn bodies(b: &[u8]) -> Vec<Body> {
    read(&Header::parse(b).unwrap(), b)
}

fn fixture() -> Vec<u8> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");
    std::fs::read(format!("{dir}TestNifFile_Furniture_Col_SE.nif")).unwrap()
}

/// Lowest and highest corner of everything a body has, in Havok units.
fn bounds(b: &Body) -> [[f32; 3]; 2] {
    let mut out = [[f32::MAX; 3], [f32::MIN; 3]];
    for p in b.solids.iter().flat_map(|s| &s.triangles).flatten() {
        for a in 0..3 {
            out[0][a] = out[0][a].min(p[a] / UNIT);
            out[1][a] = out[1][a].max(p[a] / UNIT);
        }
    }
    out
}

fn near(a: [[f32; 3]; 2], b: [[f32; 3]; 2]) {
    let mut both = a.as_flattened().iter().zip(b.as_flattened());
    assert!(both.all(|(a, b)| (a - b).abs() < 1e-3), "{a:?} {b:?}");
}

const HERE: ([f32; 3], [f32; 4]) = ([0.0; 3], [0.0, 0.0, 0.0, 1.0]);

/// A root with one collision object: shapes from block 3 on, the body holds the first of them.
fn with(body: &str, motion: u8, place: ([f32; 3], [f32; 4]), shapes: Vec<(&str, W)>) -> Vec<u8> {
    let mut n = Nif::new(100);
    n.block(
        "BSFadeNode",
        scenes::avobj(scenes::net(-1)).i32(1).u32(0).u32(0).0,
    );
    n.block("bhkCollisionObject", W::default().i32(0).u16(129).i32(2).0);
    let mut b = vec![0u8; 250];
    b[0..4].copy_from_slice(&3i32.to_le_bytes());
    b[4] = 4;
    for (i, v) in place.0.iter().chain(&[0.0]).chain(&place.1).enumerate() {
        b[52 + 4 * i..56 + 4 * i].copy_from_slice(&v.to_le_bytes());
    }
    b[224] = motion;
    n.block(body, b);
    for (kind, w) in shapes {
        n.block(kind, w.0);
    }
    n.bytes()
}

fn one(shapes: Vec<(&str, W)>) -> Body {
    let mut all = bodies(&with("bhkRigidBody", 5, HERE, shapes));
    assert_eq!(all.len(), 1);
    all.remove(0)
}

fn cuboid(half: [f32; 3], r: f32) -> (&'static str, W) {
    let w = W::default().u32(77).f(r).raw(&[0xCD; 8]).fs(&half).f(0.0);
    ("bhkBoxShape", w)
}

/// The place's fourth numbers are 0, as in the game's files.
fn moved(to: i32, rows: [[f32; 3]; 4]) -> (&'static str, W) {
    let mut w = W::default().i32(to).u32(77).f(0.1).raw(&[0; 8]);
    for r in rows {
        w = w.fs(&r).f(0.0);
    }
    ("bhkConvexTransformShape", w)
}

const QUARTER: [[f32; 3]; 3] = [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];

fn list(of: &[i32]) -> (&'static str, W) {
    let mut w = W::default().u32(of.len() as u32);
    for i in of {
        w = w.i32(*i);
    }
    ("bhkListShape", w.u32(77).raw(&[0; 28]))
}

#[test]
fn a_box_is_drawn_at_its_outer_surface() {
    let b = one(vec![cuboid([0.9, 0.4, 0.15], 0.1)]);
    assert_eq!((b.node, b.object, b.body, b.layer), (0, 1, 2, 4));
    assert_eq!((b.kind, &b.left_out[..]), (Kind::Fixed, &[][..]));
    let s = &b.solids[0];
    assert_eq!((s.name, s.material, s.triangles.len()), ("box", 77, 12));
    near(bounds(&b), [[-1.0, -0.5, -0.25], [1.0, 0.5, 0.25]]);
    outwards(&b);
}

/// Every triangle of a shape around `middle` is seen from outside.
fn outwards(b: &Body) {
    let [lo, hi] = bounds(b);
    let mid = [0, 1, 2].map(|a| (lo[a] + hi[a]) / 2.0 * UNIT);
    for t in b.solids.iter().flat_map(|s| &s.triangles) {
        let d = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let (u, v, m) = (d(t[1], t[0]), d(t[2], t[0]), d(t[0], mid));
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        assert!(n[0] * m[0] + n[1] * m[1] + n[2] * m[2] > 0.0, "{t:?}");
    }
}

#[test]
fn balls_capsules_and_hulls() {
    let b = one(vec![("bhkSphereShape", W::default().u32(1).f(2.0))]);
    assert_eq!(b.solids[0].name, "sphere");
    near(bounds(&b), [[-2.0; 3], [2.0; 3]]);
    outwards(&b);
    let ends = |a: [f32; 3], b: [f32; 3]| {
        let w = W::default().u32(1).f(0.5).raw(&[0; 8]);
        ("bhkCapsuleShape", w.fs(&a).f(0.5).fs(&b).f(0.5))
    };
    let b = one(vec![ends([1.0, 0.0, 3.0], [1.0, 0.0, -1.0])]);
    assert_eq!(b.solids[0].name, "capsule");
    near(bounds(&b), [[0.5, -0.5, -1.5], [1.5, 0.5, 3.5]]);
    outwards(&b);
    let mut w = W::default().u32(1).f(0.05).raw(&[0; 24]).u32(8);
    for i in 0..8 {
        w = w.fs(&[0, 1, 2].map(|a| if i >> a & 1 == 1 { 0.95 } else { -0.95 }));
        w = w.f(0.0);
    }
    w = w.u32(6);
    for (a, s) in (0..6).map(|i| (i / 2, if i % 2 == 0 { 1.0 } else { -1.0 })) {
        w = w
            .fs(&[0, 1, 2].map(|i| if i == a { s } else { 0.0 }))
            .f(-1.0);
    }
    let b = one(vec![("bhkConvexVerticesShape", w)]);
    assert_eq!(
        (b.solids[0].name, b.solids[0].triangles.len()),
        ("hull", 12)
    );
    near(bounds(&b), [[-1.0; 3], [1.0; 3]]);
    outwards(&b);
}

#[test]
fn shapes_in_a_list_stand_where_their_transforms_say() {
    let place = [QUARTER[0], QUARTER[1], QUARTER[2], [10.0, 0.0, 0.0]];
    let b = one(vec![
        list(&[4, 6]),
        moved(5, place),
        cuboid([1.9, 0.4, 0.4], 0.1),
        cuboid([0.4, 0.4, 0.4], 0.1),
    ]);
    assert_eq!(b.solids.len(), 2);
    // The long side is x, and the quarter turn puts it on y.
    let first = Body {
        solids: vec![b.solids[0].clone()],
        ..b.clone()
    };
    near(bounds(&first), [[9.5, -2.0, -0.5], [10.5, 2.0, 0.5]]);
    near(bounds(&b), [[-0.5, -2.0, -0.5], [10.5, 2.0, 0.5]]);
}

#[test]
fn only_a_t_body_is_placed() {
    let h = std::f32::consts::FRAC_1_SQRT_2;
    let place = ([10.0, 0.0, 0.0], [0.0, 0.0, h, h]);
    let shape = || vec![cuboid([1.9, 0.4, 0.4], 0.1)];
    let b = &bodies(&with("bhkRigidBodyT", 4, place, shape()))[0];
    assert_eq!(b.kind, Kind::Animated);
    near(bounds(b), [[9.5, -2.0, -0.5], [10.5, 2.0, 0.5]]);
    let b = &bodies(&with("bhkRigidBody", 3, place, shape()))[0];
    assert_eq!(b.kind, Kind::Physics);
    near(bounds(b), [[-2.0, -0.5, -0.5], [2.0, 0.5, 0.5]]);
}

/// A mesh: a big triangle, and a chunk with a strip of four and a loose triangle.
fn mesh(index: u16, material: u32, place: u16) -> Vec<(&'static str, W)> {
    let w = W::default().raw(&[0; 52]).i32(4);
    let mut d = W::default().u32(17).u32(18).u32(0x3FFFF).u32(0x1FFFF);
    d = d.f(0.001).raw(&[0; 34]).u32(0).u32(0).u32(0);
    d = d.u32(2).u32(11).u32(1).u32(22).u32(1).u32(0);
    d = d.u32(1).fs(&[0.0; 4]).fs(&HERE.1);
    d = d.u32(3).fs(&[0.0; 4]).fs(&[90.0, 0.0, 0.0, 0.0]);
    d = d.fs(&[0.0, 90.0, 0.0, 0.0]);
    d = d.u32(1).u16(0).u16(1).u16(2).u32(1).u16(0);
    d = d.u32(1).fs(&[5.0, 0.0, 0.0, 0.0]).u32(material);
    d = d.u16(0xFFFF).u16(place).u32(12);
    for v in [[0, 0, 0], [1000, 0, 0], [0, 2000, 0], [1000, 2000, 0]] {
        d = v.into_iter().fold(d, W::u16);
    }
    d = d.u32(7);
    d = [0, 1, 2, 3, 0, 1, index].into_iter().fold(d, W::u16);
    d = d.u32(1).u16(4).u32(7).raw(&[0; 14]).u32(0);
    vec![
        ("bhkCompressedMeshShape", w),
        ("bhkCompressedMeshShapeData", d),
    ]
}

#[test]
fn a_mesh_is_big_triangles_strips_and_loose_ones() {
    let b = one(mesh(2, 0, 0));
    let of: Vec<_> = b
        .solids
        .iter()
        .map(|s| (s.name, s.material, s.triangles.len()))
        .collect();
    assert_eq!(of, [("mesh", 11, 3), ("mesh", 22, 1)]);
    let t = |x: [[f32; 2]; 3]| x.map(|p| [p[0] * UNIT, p[1] * UNIT, 0.0]);
    let (a, b1, c, d) = ([5.0, 0.0], [6.0, 0.0], [5.0, 2.0], [6.0, 2.0]);
    for (got, want) in b.solids[0].triangles.iter().zip([
        t([a, b1, c]),
        // The second of a strip turns the other way.
        t([b1, d, c]),
        t([a, b1, c]),
    ]) {
        let mut both = got.as_flattened().iter().zip(want.as_flattened());
        assert!(both.all(|(a, b)| (a - b).abs() < 0.01), "{got:?} {want:?}");
    }
    assert_eq!(b.solids[1].triangles[0][1], [90.0 * UNIT, 0.0, 0.0]);
}

#[test]
fn broken_shapes_are_told_and_nothing_else_is_lost() {
    // A corner past the chunk, a material and a transform past their lists.
    for m in [mesh(9, 0, 0), mesh(2, 5, 0), mesh(2, 0, 3)] {
        let b = one(m);
        assert!(b.solids.is_empty());
        assert_eq!(b.left_out, ["block 3: a shape that can't be read"]);
    }
    let good = || cuboid([0.4; 3], 0.1);
    let b = one(vec![
        list(&[4, 99, -1, 5]),
        good(),
        ("bhkPlaneShape", W::default()),
    ]);
    assert_eq!(b.solids.len(), 1);
    assert_eq!(b.left_out, ["a bhkPlaneShape", "a shape that isn't there"]);
    // One that holds itself, twice: 2^16 ways, and it ends.
    let b = one(vec![list(&[3, 3, 4]), good()]);
    assert!(b.left_out[0].contains("limit"), "{:?}", b.left_out);
    let b = one(vec![cuboid([f32::NAN; 3], 0.1)]);
    assert!(b.solids.is_empty() && b.left_out.len() == 1);
    let flat = W::default()
        .u32(1)
        .f(0.05)
        .raw(&[0; 24])
        .u32(3)
        .raw(&[0; 48]);
    let b = one(vec![("bhkConvexVerticesShape", flat.u32(0))]);
    assert_eq!(b.left_out, ["block 3: a hull without a volume"]);
    let mopp = one(vec![("bhkMoppBvTreeShape", W::default().i32(-1))]);
    assert_eq!(mopp.left_out, ["a shape that isn't there"]);
    // The body itself: its node still shows that it has one.
    let mut m = Nif::new(100);
    m.block("NiNode", W::default().0);
    m.block("bhkCollisionObject", W::default().i32(0).u16(129).i32(2).0);
    m.block("bhkRigidBody", vec![0; 40]);
    let b = &bodies(&m.bytes())[0];
    assert_eq!((b.node, b.object, b.solids.len()), (0, 1, 0));
    assert_eq!(b.left_out, ["a body that can't be read"]);
    // Cut off at every length.
    for n in 0..60 {
        let mut m = mesh(2, 0, 0);
        m[1].1 .0.truncate(4 * n);
        assert!(one(m).solids.is_empty());
    }
}

/// A list can name one shape many times, and a file is read whenever it is opened.
#[test]
fn a_shape_that_is_slow_to_read_counts_as_more() {
    let hull = |planes: u32| {
        let w = W::default().u32(1).f(0.05).raw(&[0; 24]).u32(2);
        let mut w = w.fs(&[1.0; 4]).fs(&[-1.0; 4]).u32(planes);
        for i in 0..planes {
            let (s, c) = (i as f32).sin_cos();
            w = w.fs(&[s, c, 0.0, -1.0]);
        }
        ("bhkConvexVerticesShape", w)
    };
    let b = one(vec![list(&[4; 90_000]), hull(1000)]);
    assert!((1..=8).contains(&b.solids.len()), "{}", b.solids.len());
    assert_eq!(b.left_out, ["shapes past the limit of one file"]);
    let b = one(vec![hull(1025)]);
    assert_eq!(
        (b.solids.len(), &b.left_out[..]),
        (0, &["a hull of 1025 planes".to_string()][..])
    );
    // Few planes and many corners.
    let (kind, _) = hull(0);
    let w = W::default().u32(1).f(0.05).raw(&[0; 24]).u32(100_000);
    let w = (0..100_000).fold(w, |w, i| w.fs(&[(i % 3) as f32, (i % 2) as f32, 1.0, 0.0]));
    let planes = [
        [0.0, 0.0, 1.0, -1.0],
        [0.0, 0.0, -1.0, 0.0],
        [1.0, 0.0, 0.0, -1.0],
    ];
    let w = planes.iter().fold(w.u32(3), |w, p| w.fs(p));
    let b = one(vec![list(&[4; 90_000]), (kind, w)]);
    assert!(b
        .left_out
        .contains(&"shapes past the limit of one file".into()));
    // One mesh whose strips all name one corner, in many chunks; and one of many big triangles.
    let past = &["shapes past the limit of one file".to_string()][..];
    let head = || {
        let d = W::default().u32(17).u32(18).u32(0).u32(0).f(0.001);
        let d = d.raw(&[0; 34]).u32(0).u32(0).u32(0);
        let d = d.u32(1).u32(11).u32(1).u32(0);
        d.u32(1).fs(&[0.0; 4]).fs(&HERE.1)
    };
    let chunk = |d: W| {
        let d = d.fs(&[0.0; 4]).u32(0).u16(0xFFFF).u16(0);
        let d = d.u32(3).raw(&[0; 6]).u32(65_535).raw(&[0; 2 * 65_535]);
        d.u32(1).u16(65_535).u32(0)
    };
    let strips = (0..62).fold(head().u32(0).u32(0).u32(62), |d, _| chunk(d));
    let big = 4_000_001;
    let flat = head().u32(1).fs(&[0.0; 4]).u32(big);
    let flat = flat.raw(&vec![0; 12 * big as usize]).u32(0);
    for d in [strips, flat] {
        let mut m = mesh(2, 0, 0);
        m[1].1 = d;
        let b = one(m);
        assert_eq!((b.solids.len(), &b.left_out[..]), (0, past));
    }
    let [shape, (kind, data)] = <[_; 2]>::try_from(mesh(2, 0, 0)).ok().unwrap();
    let data = (kind, data.raw(&[0; 1 << 20]));
    let b = one(vec![list(&[5; 90_000]), data, shape]);
    assert!((2..=140).contains(&b.solids.len()), "{}", b.solids.len());
}

/// The mesh's bounds are in its block, and its T body turns them by half a turn and moves them. The hull's plain body has
/// a translation too, which doesn't count: `dump` shows both.
#[test]
fn a_real_file() {
    let all = bodies(&fixture());
    let of: Vec<_> = all
        .iter()
        .map(|x| (x.object, x.node, x.kind, x.layer))
        .collect();
    assert_eq!(of, [(8, 3, Kind::Fixed, 1), (19, 15, Kind::Physics, 4)]);
    near(
        bounds(&all[0]),
        [[-0.7901, -0.3700, -0.0065], [0.7949, 0.3710, 1.7115]],
    );
    let of: Vec<_> = all[0].solids.iter().map(|s| (s.name, s.material)).collect();
    assert_eq!(of, [("mesh", 500_811_281), ("mesh", 3_839_073_443)]);
    near(
        bounds(&all[1]),
        [[-0.2065, -0.2053, 0.0159], [0.1813, 0.2540, 0.5669]],
    );
    assert_eq!(all[1].solids[0].name, "hull");
}

/// Every mesh below `SDC_MESHES`: what is read, and the count of the prototype (evidence 3, 4.1).
#[test]
#[ignore = "needs SDC_MESHES"]
fn real_collision_is_read() {
    let root = std::path::PathBuf::from(std::env::var("SDC_MESHES").unwrap());
    let (mut dirs, mut files) = (vec![root], vec![]);
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
            match e.is_dir() {
                true => dirs.push(e),
                false if e.extension().is_some_and(|x| x.eq_ignore_ascii_case("nif")) => {
                    files.push(e)
                }
                false => {}
            }
        }
    }
    let next = std::sync::Mutex::new(files.iter());
    let told = std::sync::Mutex::new(std::collections::BTreeMap::<String, usize>::new());
    std::thread::scope(|s| {
        for _ in 0..12 {
            s.spawn(|| loop {
                let Some(f) = next.lock().unwrap().next() else {
                    break;
                };
                let b = std::fs::read(f).unwrap();
                let Ok(h) = Header::parse(&b) else { continue };
                let all = read(&h, &b);
                let mut told = told.lock().unwrap();
                for x in &all {
                    *told.entry(format!("{:?}", x.kind)).or_default() += 1;
                    for s in &x.solids {
                        *told.entry(format!("solid {}", s.name)).or_default() += 1;
                        *told.entry(format!("triangles {}", s.name)).or_default() +=
                            s.triangles.len();
                    }
                    for l in &x.left_out {
                        let l = l.split(": ").last().unwrap();
                        *told.entry(format!("left out {l}")).or_default() += 1;
                        if !l.starts_with("a bhk") {
                            println!("{} {l}", f.display());
                        }
                    }
                }
            });
        }
    });
    let told = told.into_inner().unwrap();
    println!("{told:#?}");
    assert_eq!(told["triangles mesh"], 2_712_790);
}
