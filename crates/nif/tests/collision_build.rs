//! Collision made from simple shapes (Note KW).
mod builder;
use builder::{scenes, Nif, W};
use nif::blocks::{Changed, Note, Refused};
use nif::collision::build::{add, axes, change_use, shapes_below, source, Plan, Source, Use};
use nif::collision::fit::Fit;
use nif::collision::{read, Body, Kind, UNIT};
use nif::graph::{place, read_graph, Mat3x4};
use nif::header::Header;
use nif::schema::{leaves, links};
use nif::write::NifDoc;
use std::collections::BTreeMap;

const HULL: Fit = Fit::Hull { corners: 32 };
const WOOD: u32 = 500_811_281;

fn header(b: &[u8]) -> Header {
    Header::parse(b).unwrap()
}

fn fixture(name: &str) -> Vec<u8> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");
    std::fs::read(format!("{dir}{name}")).unwrap()
}

/// All single values of a block, as `dump` names them.
fn values(b: &[u8], block: u32) -> BTreeMap<String, String> {
    let h = header(b);
    let v = nif::schema::read(&h, b, block as usize, usize::MAX).unwrap();
    leaves(&h.strings, &v).into_iter().collect()
}

fn get(b: &[u8], block: u32, path: &str) -> String {
    let v = values(b, block);
    v.get(path)
        .unwrap_or_else(|| panic!("{path}: {v:?}"))
        .clone()
}

fn number(b: &[u8], block: u32, path: &str) -> f32 {
    get(b, block, path).parse().unwrap()
}

/// Root (0), "Door" (1) below it at 100, 0, 0 and turned by 90 degrees, and "Leaf" (2) below that. `bsx`: with these
/// flags on the root (block 3).
fn scene(bsx: Option<u32>) -> Vec<u8> {
    let mut n = Nif::new(100);
    let [root, door, leaf, b] = ["Root", "Door", "Leaf", "BSX"].map(|s| n.string(s));
    let list = bsx.map(|_| 3);
    n.block("BSFadeNode", scenes::node(root, list.as_slice(), &[1]));
    let turn = [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    let av = |name, at: [f32; 3], turn: [f32; 9], kids: &[i32]| {
        let w = scenes::net(name).u32(14).fs(&at).fs(&turn).f(1.0).i32(-1);
        let w = kids.iter().fold(w.u32(kids.len() as u32), |w, k| w.i32(*k));
        w.u32(0).0
    };
    n.block("NiNode", av(door, [100.0, 0.0, 0.0], turn, &[2]));
    let plain = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    n.block("NiNode", av(leaf, [0.0, 0.0, 20.0], plain, &[]));
    if let Some(v) = bsx {
        n.block("BSXFlags", W::default().i32(b).u32(v).0);
    }
    n.bytes()
}

/// The corners of a box of these half sides in Havok units, moved by a place whose lengths are game units.
fn cuboid(half: [f32; 3], at: &Mat3x4) -> Source {
    let corner = |i: usize| {
        let p = [0, 1, 2].map(|a| if i >> a & 1 == 1 { half[a] } else { -half[a] } * UNIT);
        at.map(|r| r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3])
    };
    Source {
        name: "Crate:0".into(),
        points: (0..8).map(corner).collect(),
        axes: axes(at),
        triangles: vec![],
    }
}

/// Turned about two axes, away from everything.
fn aslant() -> Mat3x4 {
    let (s, c) = 0.5f32.sin_cos();
    let (t, d) = 1.1f32.sin_cos();
    // About z, then about x.
    [
        [c, -s, 0.0, 30.0],
        [d * s, d * c, -t, -40.0],
        [t * s, t * c, d, 50.0],
    ]
}

const STILL: Mat3x4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

fn plan<'a>(node: u32, u: Use, shapes: &[(Fit, &'a Source)]) -> Plan<'a> {
    Plan {
        node,
        for_use: u,
        shapes: shapes.iter().map(|(f, s)| (*f, *s, WOOD)).collect(),
        mesh: vec![],
        mass: None,
        replace: false,
    }
}

/// Every block can be read, and stands before the one that names it.
fn sound(c: &Changed) {
    let h = header(&c.bytes);
    h.check_file_length(&c.bytes).unwrap();
    for i in 0..h.sizes.len() {
        nif::schema::read(&h, &c.bytes, i, usize::MAX).unwrap();
        for r in links(&h, &c.bytes, i).unwrap().refs {
            // A constraint stands after its body.
            let first = r.owns && r.field != "Constraints";
            let below = first && h.kind(i).starts_with(b"bhk") && r.to >= 0;
            assert!(!below || r.to < i as i32, "{i} {}", r.path);
        }
    }
    for (i, kind) in &c.added {
        assert_eq!(h.kind(*i as usize), kind.as_bytes());
    }
    assert_eq!(
        nif::model::read_model(&c.bytes).unwrap().problems,
        Vec::<String>::new()
    );
}

fn made(b: &[u8], p: &Plan) -> Changed {
    let c = add(b, p).unwrap();
    sound(&c);
    c
}

fn kinds(c: &Changed) -> Vec<&str> {
    c.added.iter().map(|a| a.1.as_str()).collect()
}

fn of(c: &Changed, kind: &str) -> u32 {
    c.added.iter().find(|a| a.1 == kind).unwrap().0
}

fn body_of(b: &[u8], node: u32) -> Body {
    let all = read(&header(b), b);
    all.into_iter().find(|x| x.node == node).unwrap()
}

/// The corners of what a node's collision draws, in the world.
fn drawn(b: &[u8], node: u32) -> Vec<[f32; 3]> {
    let h = header(b);
    let m = place(&read_graph(&h, b), &h, b, node).unwrap();
    let body = body_of(b, node);
    assert_eq!(body.left_out, Vec::<String>::new());
    let all = body.solids.iter().flat_map(|s| &s.triangles).flatten();
    all.map(|p| m.map(|r| r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3]))
        .collect()
}

fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3)
        .map(|i| (a[i] - b[i]) * (a[i] - b[i]))
        .sum::<f32>()
        .sqrt()
}

/// The farthest a point of `from` is from its nearest one in `to`.
fn farthest(from: &[[f32; 3]], to: &[[f32; 3]]) -> f32 {
    let near = |p: &[f32; 3]| to.iter().map(|q| apart(*p, *q)).fold(f32::MAX, f32::min);
    from.iter().map(near).fold(0.0, f32::max)
}

fn told(c: &Changed) -> Vec<String> {
    let text = |n: &Note| match n {
        Note::Told(t) => t.clone(),
        n => panic!("{n:?}"),
    };
    c.notes.iter().map(text).collect()
}

fn why(r: Result<Changed, Refused>) -> String {
    match r.unwrap_err() {
        Refused::Collision(e) => e,
        e => panic!("{e:?}"),
    }
}

#[test]
fn a_static_box() {
    let s = cuboid([1.0, 0.5, 0.25], &STILL);
    let c = made(&scene(None), &plan(0, Use::Static, &[(Fit::Box, &s)]));
    let blocks = [
        "bhkBoxShape",
        "bhkRigidBodyT",
        "bhkCollisionObject",
        "BSXFlags",
    ];
    assert_eq!(kinds(&c), blocks);
    let (b, body, object) = (&c.bytes, of(&c, blocks[1]), of(&c, blocks[2]));
    assert_eq!(get(b, 0, "Collision Object"), object.to_string());
    assert_eq!(get(b, object, "Target"), "0");
    assert!(get(b, object, "Flags").starts_with("129 "));
    // As in evidence 3, 1.3 and 1.5. What isn't named here is 0.
    let mut rest = values(b, body);
    let mut is = |path: &str, want: &str| {
        let v = rest.remove(path).unwrap_or_else(|| panic!("{path}"));
        assert!(
            v == want || v.split(' ').next() == Some(want),
            "{path}: {v}"
        );
    };
    is("Shape", &of(&c, blocks[0]).to_string());
    let info = "Rigid Body Info.";
    for at in ["Havok Filter.", "Rigid Body Info.Havok Filter."] {
        is(&format!("{at}Layer"), "1");
    }
    is("World Object Info.Broad Phase Type", "1");
    is(
        "World Object Info.Property.Capacity and Flags",
        "2147483648",
    );
    for at in ["Entity Info.", info] {
        is(&format!("{at}Collision Response"), "1");
        is(&format!("{at}Process Contact Callback Delay"), "65535");
    }
    for (path, want) in [
        ("Rotation.w", "1"),
        ("Linear Damping", "0.099609375"),
        ("Angular Damping", "0.049804688"),
        ("Time Factor", "1"),
        ("Gravity Factor", "1"),
        ("Friction", "0.5"),
        ("Restitution", "0.4"),
        ("Max Linear Velocity", "104.4"),
        ("Max Angular Velocity", "31.57"),
        ("Penetration Depth", "0.1"),
        ("Motion System", "5"),
        ("Deactivator Type", "1"),
        ("Solver Deactivation", "1"),
        ("Num Shape Keys in Contact Point", "3"),
    ] {
        is(&format!("{info}{path}"), want);
    }
    for (path, v) in rest {
        let zero = v.split(' ').next().unwrap().trim_start_matches('-');
        assert!(zero == "0" || zero == "false", "{path}: {v}");
    }
    let got = drawn(b, 0);
    assert!(farthest(&got, &s.points) < 0.07 && farthest(&s.points, &got) < 0.07);
    assert_eq!(
        told(&c),
        [
            "Crate:0: a box of 140.0 x 70.0 x 35.0, in game units",
            "the root has BSXFlags 130 now",
        ]
    );
}

#[test]
fn each_use_has_its_values() {
    let s = cuboid([1.0, 0.5, 0.25], &STILL);
    let row = |u| {
        let c = made(&scene(None), &plan(0, u, &[(Fit::Box, &s)]));
        let (body, object) = (of(&c, "bhkRigidBodyT"), of(&c, "bhkCollisionObject"));
        let first = |i, p: &str| get(&c.bytes, i, p).split(' ').next().unwrap().to_string();
        let i = "Rigid Body Info.";
        let names = [
            "Havok Filter.Layer",
            "Motion System",
            "Quality Type",
            "Solver Deactivation",
        ];
        let mut row = vec![first(object, "Flags"), first(body, "Havok Filter.Layer")];
        row.extend(names.map(|n| first(body, &format!("{i}{n}"))));
        let more = [
            "Mass",
            "Max Linear Velocity",
            "Max Angular Velocity",
            "Penetration Depth",
        ];
        row.extend(more.map(|n| first(body, &format!("{i}{n}"))));
        row.join(" ")
    };
    assert_eq!(row(Use::Static), "129 1 1 5 0 1 0 104.4 31.57 0.1");
    assert_eq!(row(Use::Clutter), "129 4 4 3 4 2 10 104.4 31.57 0.16666667");
    assert_eq!(row(Use::Weapon), "129 5 5 3 4 2 10 104.4 31.57 0.16666667");
    assert_eq!(row(Use::Animated), "137 2 2 4 1 2 0 1000002 1000002 0.15");
}

fn tensor(b: &[u8], body: u32) -> [f32; 3] {
    ["m11", "m22", "m33"].map(|m| number(b, body, &format!("Rigid Body Info.Inertia Tensor.{m}")))
}

fn three(b: &[u8], block: u32, path: &str) -> [f32; 3] {
    ["x", "y", "z"].map(|a| number(b, block, &format!("Rigid Body Info.{path}.{a}")))
}

fn near(a: [f32; 3], b: [f32; 3]) {
    assert!(apart(a, b) < 2e-3, "{a:?} {b:?}");
}

/// Of mass 6 with half sides of 1, 0.5 and 0.25, each 0.1 larger: 6 / 3 times the sum of two squares.
const SOLID: [f32; 3] = [
    2.0 * (0.36 + 0.1225),
    2.0 * (1.21 + 0.1225),
    2.0 * (1.21 + 0.36),
];

#[test]
fn mass_and_inertia() {
    let away: Mat3x4 = [
        [1.0, 0.0, 0.0, 3.0 * UNIT],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, -UNIT],
    ];
    let s = cuboid([1.0, 0.5, 0.25], &away);
    let mass = |p: Plan| {
        let p = Plan {
            mass: Some(6.0),
            ..p
        };
        made(&scene(None), &p)
    };
    let want = SOLID;
    let c = mass(plan(0, Use::Clutter, &[(Fit::Box, &s)]));
    let body = of(&c, "bhkRigidBodyT");
    near(tensor(&c.bytes, body), want);
    near(three(&c.bytes, body, "Center"), [0.0; 3]);
    near(three(&c.bytes, body, "Translation"), [3.0, 0.0, -1.0]);
    assert!(told(&c).contains(&"mass 6".to_string()));
    // A hull says where it is, and so must its centre.
    let c = mass(plan(0, Use::Clutter, &[(HULL, &s)]));
    let body = of(&c, "bhkRigidBody");
    near(tensor(&c.bytes, body), want);
    near(three(&c.bytes, body, "Center"), [3.0, 0.0, -1.0]);
    // Two boxes side by side: the bounds of both, and the middle by volume.
    let two = cuboid([1.0, 0.5, 0.25], &{
        let mut m = away;
        m[0][3] = 5.0 * UNIT;
        m
    });
    let c = mass(plan(0, Use::Clutter, &[(Fit::Box, &s), (Fit::Box, &two)]));
    let body = of(&c, "bhkRigidBody");
    near(three(&c.bytes, body, "Center"), [4.0, 0.0, -1.0]);
    near(tensor(&c.bytes, body), [0.965, 9.065, 9.54]);
    let small = cuboid([0.25; 3], &STILL);
    let c = mass(plan(0, Use::Clutter, &[(Fit::Box, &s), (Fit::Box, &small)]));
    let body = of(&c, "bhkRigidBody");
    near(
        three(&c.bytes, body, "Center"),
        [3.0 * 8.0 / 9.0, 0.0, -8.0 / 9.0],
    );
    for m in [0.0, -1.0, f32::NAN] {
        let p = plan(0, Use::Clutter, &[(Fit::Box, &s)]);
        assert!(add(&scene(None), &Plan { mass: Some(m), ..p }).is_err());
    }
    let p = plan(0, Use::Static, &[(Fit::Box, &s)]);
    let e = why(add(
        &scene(None),
        &Plan {
            mass: Some(1.0),
            ..p
        },
    ));
    assert!(e.contains("clutter and weapon"), "{e}");
}

/// Alone and beside another, on a turned node: what is drawn is where the model is.
#[test]
fn a_turned_shape_lands_where_it_is_seen() {
    let half = [1.0, 0.5, 0.25];
    let s = cuboid(half, &aslant());
    let other = cuboid([0.3; 3], &STILL);
    for node in [0, 1, 2] {
        for beside in [false, true] {
            let made = |f: Fit| {
                let mut shapes = vec![(f, &s)];
                shapes.extend(beside.then_some((Fit::Box, &other)));
                let c = made(&scene(None), &plan(node, Use::Static, &shapes));
                let mut got = drawn(&c.bytes, node);
                if beside {
                    let mine = got.len() - 36;
                    let last = got.split_off(mine);
                    assert!(farthest(&other.points, &last) < 0.1);
                }
                got
            };
            for f in [Fit::Box, HULL] {
                let got = made(f);
                assert!(farthest(&got, &s.points) < 0.1, "{f:?} on {node}");
                assert!(farthest(&s.points, &got) < 0.1, "{f:?} on {node}");
            }
            let m = aslant();
            let mid = [m[0][3], m[1][3], m[2][3]];
            let r = (1.0f32 + 0.25 + 0.0625).sqrt() * UNIT;
            for p in made(Fit::Sphere) {
                assert!((apart(p, mid) - r).abs() < 0.1, "on {node}");
            }
            // Along the long side of the box, which is x of the shape.
            let along = [m[0][0], m[1][0], m[2][0]];
            let r = (0.25f32 + 0.0625).sqrt() * UNIT;
            let reach = made(Fit::Capsule).into_iter().map(|p| {
                let d = [0, 1, 2].map(|i| p[i] - mid[i]);
                let on: f32 = (0..3).map(|i| d[i] * along[i]).sum();
                let off = (apart(p, mid).powi(2) - on * on).max(0.0).sqrt();
                assert!(off < r + 0.1, "{off} on {node}");
                on
            });
            let most = reach.fold(0.0, f32::max);
            assert!((most - UNIT - r).abs() < 0.2, "{most} on {node}");
        }
    }
}

#[test]
fn a_list_is_for_two_and_more() {
    let (a, b) = (
        cuboid([1.0, 0.5, 0.25], &aslant()),
        cuboid([0.3; 3], &STILL),
    );
    let one = made(
        &scene(Some(130)),
        &plan(0, Use::Static, &[(Fit::Capsule, &a)]),
    );
    assert_eq!(
        kinds(&one),
        ["bhkCapsuleShape", "bhkRigidBody", "bhkCollisionObject"]
    );
    let one = made(
        &scene(Some(130)),
        &plan(0, Use::Static, &[(Fit::Sphere, &a)]),
    );
    assert_eq!(
        kinds(&one),
        ["bhkSphereShape", "bhkRigidBodyT", "bhkCollisionObject"]
    );
    let p = plan(
        0,
        Use::Static,
        &[(Fit::Box, &a), (HULL, &b), (Fit::Sphere, &b)],
    );
    let c = made(&scene(Some(130)), &p);
    assert_eq!(
        kinds(&c),
        [
            "bhkBoxShape",
            "bhkConvexTransformShape",
            "bhkConvexVerticesShape",
            "bhkSphereShape",
            "bhkConvexTransformShape",
            "bhkListShape",
            "bhkRigidBody",
            "bhkCollisionObject",
        ]
    );
    let (list, put) = (
        values(&c.bytes, of(&c, "bhkListShape")),
        of(&c, "bhkConvexTransformShape"),
    );
    assert!(list["Material.Material"].starts_with(&WOOD.to_string()));
    assert_eq!(
        (&*list["Num Sub Shapes"], &*list["Num Filters"]),
        ("3", "3")
    );
    let of_put = values(&c.bytes, put);
    assert!(of_put["Material.Material"].starts_with(&WOOD.to_string()));
    assert_eq!(of_put["Radius"], "0.1");
    let h = header(&c.bytes);
    let at = h.offsets()[put as usize];
    for row in 0..4 {
        let w = &c.bytes[at + 32 + 16 * row..][..4];
        assert_eq!(w, [0; 4], "the fourth numbers are 0");
    }
    // Materials that differ: the list has that of the first.
    let mut p = p;
    p.shapes[1].2 = 5;
    let c = made(&scene(Some(130)), &p);
    let list = get(&c.bytes, of(&c, "bhkListShape"), "Material.Material");
    assert!(list.starts_with(&WOOD.to_string()), "{list}");
    p.shapes.truncate(1);
    p.shapes = vec![p.shapes[0]; 5];
    made(&scene(None), &p);
    p.shapes = vec![p.shapes[0]; 256];
    let e = why(add(&scene(None), &p));
    assert!(e.starts_with("256 shapes are more than the 255"), "{e}");
    p.shapes.clear();
    assert!(add(&scene(None), &p).is_err());
}

/// Vanilla has 86 lists of 6 to 59 under a tree, with the shape's number as the key and a filter for each.
#[test]
fn six_boxes_get_a_tree() {
    let at = |i: usize| {
        let mut m = aslant();
        m[0][3] += 200.0 * i as f32;
        cuboid([0.3, 0.2, 0.1], &m)
    };
    let boxes: Vec<Source> = (0..6).map(at).collect();
    let all: Vec<_> = boxes.iter().map(|s| (Fit::Box, s)).collect();
    let c = made(&scene(None), &plan(1, Use::Clutter, &all));
    let kinds = kinds(&c);
    assert_eq!(
        kinds[12..16],
        [
            "bhkListShape",
            "bhkMoppBvTreeShape",
            "bhkRigidBody",
            "bhkCollisionObject"
        ]
    );
    let list = of(&c, "bhkListShape");
    assert_eq!(get(&c.bytes, list, "Num Filters"), "6");
    let tree = of(&c, "bhkMoppBvTreeShape");
    assert_eq!(get(&c.bytes, tree, "Shape"), list.to_string());
    assert!(
        told(&c).iter().any(|t| t.starts_with("proven: ")),
        "{:?}",
        told(&c)
    );
    let b = body_of(&c.bytes, 1);
    assert_eq!((b.solids.len(), b.kind), (6, Kind::Physics));
    // Five need none.
    let c = made(&scene(None), &plan(1, Use::Clutter, &all[..5]));
    assert!(!c.added.iter().any(|a| a.1 == "bhkMoppBvTreeShape"));
}

/// The corners of a hull are moved in and have a radius, so at a sharp edge it ends elsewhere than the model does.
#[test]
fn six_sharp_hulls_get_a_tree() {
    let wedge = |i: usize| {
        let x = 200.0 * i as f32;
        let points = [
            [x, 0.0, 0.0],
            [x + 150.0, 10.0, 3.0],
            [x + 20.0, 90.0, 0.0],
            [x + 40.0, 30.0, 12.0],
        ];
        Source::new(format!("Wedge{i}"), &points, &aslant())
    };
    let all: Vec<Source> = (0..6).map(wedge).collect();
    let shapes: Vec<_> = all.iter().map(|s| (HULL, s)).collect();
    let c = made(&scene(None), &plan(1, Use::Static, &shapes));
    assert!(told(&c).iter().any(|t| t.starts_with("proven: ")));
    // A list too far away is refused with the reason, as a mesh is.
    let mut far = all.clone();
    let points = far.iter_mut().flat_map(|s| &mut s.points);
    points.for_each(|p| p[0] += 800_000.0);
    let shapes: Vec<_> = far.iter().map(|s| (Fit::Box, s)).collect();
    let e = why(add(&scene(None), &plan(1, Use::Static, &shapes)));
    assert!(e.contains("too coarse"), "{e}");
}

/// A floor of 200 x 200 units and a wall on its edge; both face the room.
fn floor_and_wall(at: &Mat3x4) -> [Source; 2] {
    let flat = |name: &str, points: [[f32; 3]; 4]| {
        let mut s = Source::new(name.into(), &points, at);
        s.connect(&[[0, 1, 2], [0, 2, 3]], at).unwrap();
        s
    };
    let (a, b, c, d) = (
        [0.0; 3],
        [200.0, 0.0, 0.0],
        [200.0, 200.0, 0.0],
        [0.0, 200.0, 0.0],
    );
    let (e, f) = ([0.0, 0.0, 100.0], [200.0, 0.0, 100.0]);
    [flat("Floor", [a, b, c, d]), flat("Wall", [a, e, f, b])]
}

const STONE: u32 = 3_741_512_247;

fn mesh_plan<'a>(node: u32, u: Use, s: &'a [Source; 2]) -> Plan<'a> {
    Plan {
        mesh: vec![(&s[0], WOOD), (&s[1], STONE)],
        ..plan(node, u, &[])
    }
}

#[test]
fn a_floor_and_a_wall() {
    let s = floor_and_wall(&aslant());
    let c = made(&scene(None), &mesh_plan(1, Use::Static, &s));
    assert_eq!(
        kinds(&c),
        [
            "bhkCompressedMeshShapeData",
            "bhkCompressedMeshShape",
            "bhkMoppBvTreeShape",
            "bhkRigidBody",
            "bhkCollisionObject",
            "BSXFlags",
        ]
    );
    let shape = of(&c, "bhkCompressedMeshShape");
    assert_eq!(get(&c.bytes, shape, "Target"), "0", "the root");
    let b = body_of(&c.bytes, 1);
    assert_eq!((b.kind, b.layer), (Kind::Fixed, 1));
    let materials: Vec<_> = b
        .solids
        .iter()
        .map(|s| (s.name, s.material, s.triangles.len()))
        .collect();
    assert_eq!(materials, [("mesh", WOOD, 2), ("mesh", STONE, 2)]);
    // Where they are seen, in the same order of corners: half a step of 0.001 and rounding away at most.
    let want = s
        .iter()
        .flat_map(|s| s.triangles.iter().flat_map(|t| t.map(|i| s.points[i])));
    for (a, b) in drawn(&c.bytes, 1).into_iter().zip(want) {
        assert!(apart(a, b) < 0.08, "{a:?} {b:?}");
    }
    let t = told(&c);
    assert!(
        t[0].starts_with("Floor, Wall: a mesh of 4 triangles in 2 chunks"),
        "{t:?}"
    );
    assert!(t.iter().any(|t| t.starts_with("proven: ")), "{t:?}");
    // One a clip moves is a mesh as well.
    let c = made(&scene(None), &mesh_plan(1, Use::Animated, &s));
    let b = body_of(&c.bytes, 1);
    assert_eq!((b.kind, b.layer, b.solids.len()), (Kind::Animated, 2, 2));
    // Its materials follow another use.
    let c = change_use(&c.bytes, 1, Use::Static, None).unwrap();
    assert!(told(&c)
        .iter()
        .any(|t| t.contains("the mesh's materials is 1 now")));
}

/// Mirrored, the corners would go round the other way, and the ground would be open from above.
#[test]
fn a_mirrored_mesh_still_faces_out() {
    let mut place = STILL;
    place[0][0] = -1.0;
    let s = floor_and_wall(&place);
    let c = made(&scene(None), &mesh_plan(0, Use::Static, &s));
    let [a, b, d] = [0, 1, 2].map(|i| drawn(&c.bytes, 0)[i]);
    let up = (b[0] - a[0]) * (d[1] - a[1]) - (b[1] - a[1]) * (d[0] - a[0]);
    assert!(up > 0.0);
}

/// None of the game's is as small, as large or as far away.
#[test]
fn an_odd_size_is_told_and_what_is_too_far_refused() {
    let with = |by: f32, away: f32| {
        let mut s = floor_and_wall(&STILL);
        for p in s.iter_mut().flat_map(|s| &mut s.points) {
            *p = p.map(|v| v * by + away);
        }
        add(&scene(None), &mesh_plan(0, Use::Static, &s))
    };
    let odd = |r: Result<Changed, _>| -> Vec<String> {
        let all = told(&r.unwrap());
        all.into_iter().filter(|t| t.contains("any mesh")).collect()
    };
    assert_eq!(odd(with(1.0, 0.0)), Vec::<String>::new());
    let one = |r, word: &str| {
        let t = odd(r);
        assert!(t.len() == 1 && t[0].contains(word), "{t:?}");
    };
    one(with(0.02, 0.0), "4.0 game units long, smaller");
    one(with(100.0, 0.0), "20000 game units long, larger");
    one(with(1.0, 20_000.0), "game units from the node, farther");
    let e = why(with(1.0, 800_000.0));
    assert!(e.contains("too coarse"), "{e}");
}

#[test]
fn what_no_mesh_can_be() {
    let s = floor_and_wall(&STILL);
    for u in [Use::Clutter, Use::Weapon] {
        let e = why(add(&scene(None), &mesh_plan(1, u, &s)));
        assert!(e.contains("can't be moved by physics"), "{e}");
    }
    let mut p = mesh_plan(1, Use::Static, &s);
    p.shapes = plan(1, Use::Static, &[(Fit::Box, &s[0])]).shapes;
    assert!(why(add(&scene(None), &p)).contains("stands alone"));
    let with = |f: &dyn Fn(&mut Source)| {
        let mut s = s.clone();
        f(&mut s[1]);
        why(add(&scene(None), &mesh_plan(1, Use::Static, &s)))
    };
    let e = with(&|s| s.triangles = vec![[0, 1, 2]; 29_999]);
    assert!(e.contains("30001 triangles are more than the 30000"), "{e}");
    let e = with(&|s| s.points[1][0] = f32::NAN);
    assert_eq!(e, "Wall has a corner that is no number");
    let mut one = s[0].clone();
    for bad in [-1, 4] {
        let e = one.connect(&[[0, 1, bad]], &STILL).unwrap_err().to_string();
        assert_eq!(e, "Floor has a triangle without its corners");
    }
    let mut empty = s.clone();
    empty.iter_mut().for_each(|s| s.triangles.clear());
    let e = why(add(&scene(None), &mesh_plan(1, Use::Static, &empty)));
    assert!(e.contains("no triangle with an area"), "{e}");
}

#[test]
fn what_sticks_out_and_what_is_too_thin_is_told() {
    let ball = |i: usize| {
        let z = 1.0 - 2.0 * (i as f32 + 0.5) / 1000.0;
        let (s, c) = (2.4 * i as f32).sin_cos();
        let r = (1.0 - z * z).sqrt();
        [r * c, r * s, z].map(|v| v * 100.0)
    };
    let s = Source {
        triangles: vec![],
        name: "Ball".into(),
        points: (0..1000).map(ball).collect(),
        axes: axes(&STILL),
    };
    let c = made(
        &scene(None),
        &plan(0, Use::Static, &[(Fit::Hull { corners: 12 }, &s)]),
    );
    let t = &told(&c)[0];
    assert!(
        t.starts_with("Ball: a hull of 12 corners, ") && t.contains("sticks out"),
        "{t}"
    );
    let s = cuboid([1.0, 0.5, 0.0], &STILL);
    let c = made(&scene(None), &plan(0, Use::Static, &[(Fit::Box, &s)]));
    assert_eq!(told(&c)[0], "Crate:0: a box of 140.0 x 70.0 x 0.7 (the thinnest side a box can have is 0.7), in game units");
    let e = why(add(&scene(None), &plan(0, Use::Static, &[(HULL, &s)])));
    assert!(e.starts_with("Crate:0 is flat"), "{e}");
    let s = cuboid([1.0, 0.5, 0.00004], &STILL);
    let e = why(add(&scene(None), &plan(0, Use::Static, &[(HULL, &s)])));
    assert!(e.starts_with("Crate:0 is flat"), "{e}");
    // The radius rounds the edges, so it stays small on something big.
    let s = cuboid([5.0; 3], &STILL);
    let c = made(&scene(None), &plan(0, Use::Static, &[(HULL, &s)]));
    let r = number(&c.bytes, of(&c, "bhkConvexVerticesShape"), "Radius");
    assert!(r > 0.0 && r <= 0.05, "{r}");
}

#[test]
fn what_cant_have_collision() {
    let s = cuboid([1.0, 0.5, 0.25], &STILL);
    let p = |node| plan(node, Use::Static, &[(Fit::Box, &s)]);
    let mut n = Nif::new(100);
    let names = ["Root", "Big", "Below"].map(|s| n.string(s));
    let scaled = |name, scale: f32, kid: i32| {
        let w = scenes::net(name).u32(14).fs(&[0.0; 3]);
        let w = w
            .fs(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0])
            .f(scale);
        w.i32(-1).u32(1).i32(kid).u32(0).0
    };
    n.block("BSFadeNode", scenes::node(names[0], &[], &[1]));
    n.block("NiNode", scaled(names[1], 2.0, 2));
    // Half of twice is one, and the node above is still scaled.
    n.block("NiNode", scaled(names[2], 0.5, -1));
    let b = n.bytes();
    add(&b, &p(0)).unwrap();
    for node in [1, 2] {
        assert!(why(add(&b, &p(node))).contains("scale"));
    }
    assert_eq!(add(&b, &p(3)), Err(Refused::NoBlock(3)));
    let mut mirror = scene(None);
    let at = header(&mirror).offsets()[2] + 12 + 4 + 12;
    let one = &mut mirror[at..at + 4];
    assert_eq!(*one, 1.0f32.to_le_bytes());
    one.copy_from_slice(&(-1.0f32).to_le_bytes());
    assert_eq!(
        why(add(&mirror, &p(2))),
        "Leaf is mirrored, and a body can't be"
    );
    add(&mirror, &p(1)).unwrap();
    let real = fixture("TestNifFile_Furniture_Col_SE.nif");
    assert!(why(add(&real, &p(9))).contains("BSTriShape"));
    let mut le = Nif::new(83);
    le.block("NiNode", scenes::node(-1, &[], &[]));
    assert_eq!(add(&le.bytes(), &p(0)), Err(Refused::Le));
    assert_eq!(
        change_use(&le.bytes(), 0, Use::Static, None),
        Err(Refused::Le)
    );
}

#[test]
fn a_source_is_the_shape_in_the_world() {
    let b = fixture("TestNifFile_Furniture_Col_SE.nif");
    let h = header(&b);
    let g = read_graph(&h, &b);
    assert_eq!(shapes_below(&h, &g, 0), [9, 12]);
    assert_eq!(shapes_below(&h, &g, 3), [9, 12]);
    assert_eq!(shapes_below(&h, &g, 9), [9]);
    assert!(shapes_below(&h, &g, 15).is_empty());
    let s = source(&b, 9).unwrap();
    assert_eq!((&*s.name, s.points.len()), ("cylinder_1", 136));
    // The first vertex is at 12, -10, -10, and the node at y 85.12416.
    assert!(apart(s.points[0], [12.0, 75.12416, -10.0]) < 1e-3);
    assert_eq!(s.axes, axes(&STILL));
    // Without the scale, and right-handed for a mirrored one.
    let near = |a: [[f32; 3]; 3], b: [[f32; 3]; 3]| (0..3).all(|i| apart(a[i], b[i]) < 1e-6);
    let twice = [
        [0.0, -2.0, 0.0, 1.0],
        [2.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 2.0, 1.0],
    ];
    let want = [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    assert!(near(axes(&twice), want));
    let mirrored = twice.map(|r| [r[0], r[1], -r[2], r[3]]);
    assert!(near(axes(&mirrored), want));
    let skinned = fixture("TestNifFile_Skinned_SE.nif");
    let h = header(&skinned);
    let shape = shapes_below(&h, &read_graph(&h, &skinned), 0)[0];
    match source(&skinned, shape).unwrap_err() {
        Refused::Collision(e) => assert!(e.contains("skinned"), "{e}"),
        e => panic!("{e:?}"),
    }
}

/// The bits of BSXFlags after a change.
fn bsx(c: &Changed) -> u32 {
    let h = header(&c.bytes);
    let i = (0..h.sizes.len())
        .find(|i| h.kind(*i) == b"BSXFlags")
        .unwrap();
    number(&c.bytes, i as u32, "Integer Data") as u32
}

#[test]
fn bsx_follows_the_count() {
    let s = cuboid([1.0, 0.5, 0.25], &STILL);
    let with = |b: &[u8], node, u| made(b, &plan(node, u, &[(Fit::Box, &s)]));
    let first = |flags, node, u| bsx(&with(&scene(flags), node, u));
    assert_eq!(first(None, 0, Use::Static), 130);
    assert_eq!(first(None, 0, Use::Clutter), 194);
    assert_eq!(first(Some(1), 0, Use::Static), 131);
    assert_eq!(first(None, 1, Use::Animated), 138);
    assert_eq!(first(Some(130), 1, Use::Animated), 138);
    assert_eq!(first(Some(1), 1, Use::Animated), 139);
    // The root names a new one.
    let c = with(&scene(None), 0, Use::Static);
    let i = of(&c, "BSXFlags").to_string();
    assert_eq!(get(&c.bytes, 0, "Extra Data List[0]"), i);
    assert_eq!(get(&c.bytes, of(&c, "BSXFlags"), "Name"), "BSX");
    // A second object, and a third.
    let c = with(&c.bytes, 1, Use::Animated);
    assert_eq!(bsx(&c), 10);
    assert!(told(&c).contains(&"BSXFlags 130 is 10 now".to_string()));
    let c = with(&c.bytes, 2, Use::Clutter);
    assert_eq!(bsx(&c), 74);
    // What another tool set stays when nothing here changed it.
    let still = with(&scene(Some(130 | 64)), 0, Use::Static);
    assert_eq!(bsx(&still), 130 | 64);
    // The only one that moved doesn't any more.
    let c = change_use(&c.bytes, 2, Use::Static, None).unwrap();
    assert_eq!(bsx(&c), 10);
    // Replacing changes no count.
    let door = with(&scene(Some(1)), 1, Use::Animated);
    let p = plan(1, Use::Animated, &[(HULL, &s)]);
    let c = made(&door.bytes, &Plan { replace: true, ..p });
    assert_eq!(bsx(&c), 139);
    assert_eq!(told(&c).len(), 1);
    // A constraint keeps Articulated; the fixture has two objects already.
    let real = fixture("TestNifFile_Furniture_Col_SE.nif");
    assert_eq!(bsx(&with(&real, 0, Use::Clutter)), 202);
    let one = with(&scene(Some(130)), 0, Use::Static).bytes;
    let mut one = NifDoc::open(&one).unwrap();
    let w = W::default().u32(2).i32(-1).i32(-1).u32(1).fs(&[0.0; 8]);
    one.append(b"bhkBallAndSocketConstraint", w.0).unwrap();
    assert_eq!(bsx(&with(&one.bytes(), 1, Use::Animated)), 138);
}

/// A file whose only object is that of `kind`, with a body, or a phantom.
fn owned(kind: &str, body: &str, constraints: &[i32]) -> Vec<u8> {
    let mut n = Nif::new(100);
    let [root, name] = ["Root", "BSX"].map(|s| n.string(s));
    let w = W::default().raw(&nif::net::encode_net(root, &[4], -1));
    let w = w.u32(14).fs(&[0.0; 3]);
    let w = w.fs(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]).f(1.0);
    n.block("NiNode", w.i32(3).u32(0).u32(0).0);
    let w = W::default().u32(WOOD).f(0.1).raw(&[0; 8]);
    n.block("bhkBoxShape", w.fs(&[0.4; 3]).f(0.0).0);
    let mut d = W::default().i32(1).raw(&[0; 24]).0;
    match body {
        "bhkSimpleShapePhantom" => d.extend([0; 72]),
        _ => {
            d.resize(244, 0);
            d.extend((constraints.len() as u32).to_le_bytes());
            constraints.iter().for_each(|c| d.extend(c.to_le_bytes()));
            d.extend([0; 2]);
        }
    }
    n.block(body, d);
    let mut w = W::default().i32(0).u16(129).i32(2);
    if kind == "bhkBlendCollisionObject" {
        w = w.fs(&[1.0, 1.0]);
    }
    n.block(kind, w.0);
    n.block("BSXFlags", W::default().i32(name).u32(2).0);
    n.block("NiNode", scenes::node(-1, &[], &[]));
    n.bytes()
}

#[test]
fn a_constraint_a_phantom_and_a_blend_object_stop_it() {
    let s = cuboid([1.0, 0.5, 0.25], &STILL);
    let p = |node| Plan {
        replace: true,
        ..plan(node, Use::Static, &[(Fit::Box, &s)])
    };
    let blend = owned("bhkBlendCollisionObject", "bhkRigidBody", &[]);
    let phantom = owned("bhkSPCollisionObject", "bhkSimpleShapePhantom", &[]);
    let odd = owned("bhkCollisionObject", "bhkSimpleShapePhantom", &[]);
    let real = fixture("TestNifFile_Furniture_Col_SE.nif");
    for (b, node, names) in [
        (&blend, 0, "bhkBlendCollisionObject"),
        (&phantom, 0, "bhkSPCollisionObject"),
        (&odd, 0, "no rigid body"),
        (&real, 15, "bhkBreakableConstraint"),
    ] {
        let e = why(add(b, &p(node)));
        assert!(e.contains(names), "{e}");
        let e = why(change_use(b, node, Use::Static, None));
        assert!(e.contains(names), "{e}");
    }
    // Two objects with one body.
    let two = owned("bhkCollisionObject", "bhkRigidBody", &[]);
    let mut two = NifDoc::open(&two).unwrap();
    let object = W::default().i32(5).u16(129).i32(2).0;
    two.append(b"bhkCollisionObject", object).unwrap();
    let e = why(add(&two.bytes(), &p(0)));
    assert!(
        e.starts_with("block 6, a bhkCollisionObject, belongs"),
        "{e}"
    );
    // In a file with a skeleton's object only Havok is touched.
    let c = made(&blend, &p(5));
    assert_eq!((bsx(&c), c.notes.len()), (2, 1));
}

#[test]
fn an_existing_body_needs_replace() {
    let b = fixture("TestNifFile_Furniture_Col_SE.nif");
    let s = cuboid([1.0, 0.5, 0.25], &STILL);
    let p = plan(3, Use::Static, &[(Fit::Box, &s)]);
    let e = why(add(&b, &p));
    assert!(
        e.starts_with("Furniture has collision already, block 8"),
        "{e}"
    );
    let c = made(&b, &Plan { replace: true, ..p });
    let gone: Vec<u32> = c.removed.iter().map(|r| r.0).collect();
    assert_eq!(gone, [4, 5, 6, 7, 8]);
    assert_eq!(
        kinds(&c),
        ["bhkBoxShape", "bhkRigidBodyT", "bhkCollisionObject"]
    );
    assert!(farthest(&s.points, &drawn(&c.bytes, 3)) < 0.1);
    // A body that stands before its node: the node's own number changes.
    let mut n = Nif::new(100);
    let names = ["Root", "Low"].map(|s| n.string(s));
    n.block("BSFadeNode", scenes::node(names[0], &[], &[4]));
    let w = W::default().u32(WOOD).f(0.1).raw(&[0; 8]);
    n.block("bhkBoxShape", w.fs(&[0.4; 3]).f(0.0).0);
    let mut d = 1i32.to_le_bytes().to_vec();
    d.resize(250, 0);
    n.block("bhkRigidBody", d);
    n.block("bhkCollisionObject", W::default().i32(4).u16(129).i32(2).0);
    let w = scenes::net(names[1]).u32(14).fs(&[0.0; 3]);
    let w = w.fs(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]).f(1.0);
    n.block("NiNode", w.i32(3).u32(0).u32(0).0);
    let loose = n.block("NiNode", scenes::node(-1, &[], &[]));
    let two = floor_and_wall(&STILL);
    let p = Plan {
        replace: true,
        ..mesh_plan(4, Use::Static, &two)
    };
    assert!(told(&made(&n.bytes(), &p))
        .iter()
        .any(|t| t.starts_with("proven")));
    let p = plan(4, Use::Animated, &[(Fit::Box, &s)]);
    let c = made(&n.bytes(), &Plan { replace: true, ..p });
    let object = of(&c, "bhkCollisionObject");
    assert_eq!(get(&c.bytes, 1, "Collision Object"), object.to_string());
    assert_eq!(get(&c.bytes, object, "Target"), "1");
    assert_eq!(c.removed.len(), 3);
    assert_eq!(header(&c.bytes).kind(loose as usize - 3), b"NiNode");
    assert_eq!(bsx(&c), 138, "a file without the block gets all of it");
}

#[test]
fn a_static_body_becomes_animated() {
    let b = fixture("TestNifFile_Furniture_Col_SE.nif");
    let c = change_use(&b, 3, Use::Animated, None).unwrap();
    sound(&c);
    let first = |i, p: &str| get(&c.bytes, i, p).split(' ').next().unwrap().to_string();
    assert_eq!(first(8, "Flags"), "137");
    assert_eq!(first(7, "Havok Filter.Layer"), "2");
    let info = |p: &str| first(7, &format!("Rigid Body Info.{p}"));
    let names = [
        "Havok Filter.Layer",
        "Motion System",
        "Quality Type",
        "Solver Deactivation",
    ];
    assert_eq!(names.map(info), ["2", "4", "1", "2"]);
    assert_eq!(info("Max Linear Velocity"), "1000002");
    assert_eq!(info("Penetration Depth"), "0.15");
    // The mesh: both of its materials' layers, and nothing else.
    let (old, new) = (values(&b, 4), values(&c.bytes, 4));
    let changed: Vec<&str> = old
        .iter()
        .filter(|(k, v)| new[*k] != **v)
        .map(|x| &**x.0)
        .collect();
    assert_eq!(
        changed,
        [
            "Chunk Materials[0].Filter.Layer",
            "Chunk Materials[1].Filter.Layer"
        ]
    );
    let others = nif::write::block_diff(&b, &c.bytes).unwrap();
    assert_eq!(others.len(), 3, "{others:?}");
    assert_eq!(bsx(&c), 138);
    let t = told(&c);
    assert!(t.contains(&"motion 5 is 4 now".into()), "{t:?}");
    assert!(
        t.contains(&"greatest speed 104.4 is 1000002 now".into()),
        "{t:?}"
    );
    // Again: nothing is left to do.
    let again = change_use(&c.bytes, 3, Use::Animated, None).unwrap();
    assert_eq!((again.bytes == c.bytes, again.notes.len()), (true, 0));
    let back = change_use(&c.bytes, 3, Use::Static, None).unwrap();
    assert_eq!(values(&back.bytes, 4), old);
    assert_eq!(body_of(&back.bytes, 3).kind, Kind::Fixed);
    assert!(why(change_use(&b, 3, Use::Clutter, None)).contains("mesh"));
    assert!(why(change_use(&b, 0, Use::Static, None)).contains("no collision yet"));
}

#[test]
fn a_size_without_an_inertia_is_refused() {
    let s = cuboid([1.0, 0.5, 0.25], &STILL);
    let c = made(&scene(None), &plan(1, Use::Static, &[(Fit::Box, &s)]));
    let mut b = c.bytes.clone();
    let at = header(&b).offsets()[of(&c, "bhkBoxShape") as usize] + 16;
    b[at..at + 4].copy_from_slice(&1e30f32.to_le_bytes());
    let e = why(change_use(&b, 1, Use::Clutter, None));
    assert_eq!(e, "its shape or its mass is too large to have an inertia");
}

#[test]
fn a_mass_without_an_inertia_is_refused() {
    let s = cuboid([10.0, 0.5, 0.25], &STILL);
    let p = Plan {
        mass: Some(1e38),
        ..plan(1, Use::Clutter, &[(Fit::Box, &s)])
    };
    assert!(why(add(&scene(None), &p)).contains("or its mass is too large"));
    // What physics moves already keeps its own, whatever its size would give.
    let c = made(&scene(None), &plan(1, Use::Clutter, &[(Fit::Box, &s)]));
    let mut b = c.bytes.clone();
    let at = header(&b).offsets()[of(&c, "bhkBoxShape") as usize] + 16;
    b[at..at + 4].copy_from_slice(&1e30f32.to_le_bytes());
    change_use(&b, 1, Use::Weapon, None).unwrap();
}

#[test]
fn clutter_from_an_existing_box_gets_its_inertia() {
    // On a T body, moved and turned.
    let turned: Mat3x4 = [
        [0.0, -1.0, 0.0, 3.0 * UNIT],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, -UNIT],
    ];
    let s = cuboid([1.0, 0.5, 0.25], &turned);
    let b = made(&scene(None), &plan(0, Use::Static, &[(Fit::Box, &s)])).bytes;
    let c = change_use(&b, 0, Use::Clutter, Some(6.0)).unwrap();
    let body = body_of(&c.bytes, 0).body;
    near(tensor(&c.bytes, body), SOLID);
    near(three(&c.bytes, body, "Center"), [0.0; 3]);
    let info = |c: &Changed, p: &str| number(&c.bytes, body, &format!("Rigid Body Info.{p}"));
    assert_eq!(info(&c, "Mass"), 6.0);
    assert!((info(&c, "Penetration Depth") - 0.5 / 3.0).abs() < 1e-4);
    assert_eq!(bsx(&c), 194);
    // What moves already keeps its mass and tensor.
    let mut own = c.bytes.clone();
    let at = header(&own).offsets()[body as usize] + 116;
    own[at..at + 4].copy_from_slice(&7f32.to_le_bytes());
    let w = change_use(&own, 0, Use::Weapon, None).unwrap();
    assert_eq!((info(&w, "Mass"), tensor(&w.bytes, body)[0]), (6.0, 7.0));
    let w = change_use(&own, 0, Use::Weapon, Some(12.0)).unwrap();
    near(tensor(&w.bytes, body), SOLID.map(|v| 2.0 * v));
    let still = change_use(&own, 0, Use::Static, None).unwrap();
    assert_eq!(
        (info(&still, "Mass"), tensor(&still.bytes, body)),
        (0.0, [0.0; 3])
    );
    assert!(change_use(&own, 0, Use::Static, Some(1.0)).is_err());
}

/// Every mesh below `SDC_MESHES`: each fit around its first shape goes on the root, in place of what is there. The file
/// stays readable, a hull is closed, and no corner of the model is farther outside than told.
#[test]
#[ignore = "needs SDC_MESHES"]
fn real_meshes_get_shapes() {
    let files = meshes();
    let next = std::sync::Mutex::new(files.iter());
    let told = std::sync::Mutex::new(BTreeMap::<String, (usize, String)>::new());
    let one = |b: &[u8]| -> Vec<String> {
        let Ok(h) = Header::parse(b) else {
            return vec!["no header".into()];
        };
        let g = read_graph(&h, b);
        let Some(first) = shapes_below(&h, &g, 0).into_iter().next() else {
            return vec!["no shape".into()];
        };
        let s = match source(b, first) {
            Ok(s) => s,
            Err(e) => {
                let e = e.to_string();
                let kinds = ["skinned", "particle", "vertices"];
                let e = kinds.into_iter().find(|k| e.contains(k)).unwrap_or(&e);
                return vec![format!("source: {e}")];
            }
        };
        let fits = [Fit::Box, Fit::Sphere, Fit::Capsule, HULL];
        if h.bsver != 100 {
            return vec!["LE".into()];
        }
        let mut out = vec![];
        for (f, u) in fits
            .into_iter()
            .zip([Use::Static, Use::Clutter, Use::Weapon, Use::Clutter])
        {
            let name = format!("{f:?}");
            let p = Plan {
                replace: true,
                ..plan(0, u, &[(f, &s)])
            };
            let c = match add(b, &p) {
                Ok(c) => c,
                Err(Refused::Collision(e)) => {
                    let e = e.split_once(" of ").map_or(&*e, |e| e.0);
                    let e = e
                        .replace(&s.name, "")
                        .replace(|c: char| c.is_ascii_digit(), "");
                    out.push(format!("{name}: {e}"));
                    continue;
                }
                Err(e) => {
                    out.push(format!("BAD {name}: {e}"));
                    continue;
                }
            };
            sound(&c);
            let body = body_of(&c.bytes, 0);
            let w = place(&g, &h, b, 0).unwrap();
            // How far outside each face the farthest point is.
            let mut out_by = 0f32;
            for t in body.solids.iter().flat_map(|s| &s.triangles) {
                let d =
                    |a: [f32; 3], b: [f32; 3]| [0, 1, 2].map(|i| f64::from(a[i]) - f64::from(b[i]));
                let (u, v) = (d(t[1], t[0]), d(t[2], t[0]));
                let n = [
                    u[1] * v[2] - u[2] * v[1],
                    u[2] * v[0] - u[0] * v[2],
                    u[0] * v[1] - u[1] * v[0],
                ];
                let l = n.iter().map(|v| v * v).sum::<f64>().sqrt();
                // The direction of a sliver is noise.
                let long = u.iter().chain(&v).map(|v| v * v).sum::<f64>();
                if l < 1e-2 * long || long < 1e-4 {
                    continue;
                }
                for p in s.points.iter().step_by(1 + s.points.len() / 300) {
                    let p = [0, 1, 2].map(|i| p[i] - w[i][3]);
                    let p = [0, 1, 2].map(|c| (0..3).map(|r| w[r][c] * p[r]).sum::<f32>());
                    let e = d(p, t[0]);
                    let over = (0..3).map(|i| e[i] * n[i]).sum::<f64>() / l;
                    out_by = out_by.max(over as f32);
                }
            }
            let (lo, hi) = s
                .points
                .iter()
                .fold(([f32::MAX; 3], [f32::MIN; 3]), |(l, h), p| {
                    (
                        [0, 1, 2].map(|i| l[i].min(p[i])),
                        [0, 1, 2].map(|i| h[i].max(p[i])),
                    )
                });
            let size = (0..3).map(|i| hi[i] - lo[i]).fold(1.0, f32::max);
            // A ball is drawn with flat faces, up to 2 % inside.
            let share = 100.0 * out_by / size;
            let round = matches!(f, Fit::Sphere | Fit::Capsule);
            let most = if round {
                3.0
            } else if f == Fit::Box {
                0.1
            } else {
                11.0
            };
            let step = [0.1, 1.0, 3.0, 11.0].into_iter().find(|s| share <= *s);
            let bad = if share > most || body.solids.len() != 1 {
                "BAD "
            } else {
                ""
            };
            let step = step.map_or(format!("{share:.0}"), |s| s.to_string());
            out.push(format!("{bad}{name}: outside under {step} %"));
        }
        out
    };
    std::thread::scope(|s| {
        for _ in 0..12 {
            s.spawn(|| loop {
                let Some(f) = next.lock().unwrap().next() else {
                    break;
                };
                let b = std::fs::read(f).unwrap();
                for line in one(&b) {
                    let mut told = told.lock().unwrap();
                    let e = told.entry(line).or_insert((0, f.display().to_string()));
                    e.0 += 1;
                }
            });
        }
    });
    let told = told.into_inner().unwrap();
    for (line, (n, f)) in &told {
        println!("{n:6} {line}   {f}");
    }
    let bad: Vec<_> = told.iter().filter(|t| t.0.starts_with("BAD")).collect();
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Every NIF below `SDC_MESHES`.
fn meshes() -> Vec<std::path::PathBuf> {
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
    files
}

/// Every mesh of the game that can have it gets collision of its own triangles, all shapes in one; each is proven before
/// `add` gives it back.
#[test]
#[ignore = "needs SDC_MESHES"]
fn real_meshes_get_a_mesh() {
    let files = meshes();
    let next = std::sync::Mutex::new(files.iter());
    let told = std::sync::Mutex::new(BTreeMap::<String, (usize, String)>::new());
    let lists = std::sync::atomic::AtomicUsize::new(0);
    let one = |b: &[u8]| -> (String, usize, f32) {
        let Ok(h) = Header::parse(b) else {
            return ("no header".into(), 0, 0.0);
        };
        let g = read_graph(&h, b);
        let all = shapes_below(&h, &g, 0).into_iter();
        let all: Vec<Source> = all.filter_map(|i| source(b, i).ok()).collect();
        if all.is_empty() {
            return ("no shape that can be used".into(), 0, 0.0);
        }
        let n = all.iter().map(|s| s.triangles.len()).sum();
        let p = Plan {
            mesh: all.iter().map(|s| (s, WOOD)).collect(),
            replace: true,
            ..plan(0, Use::Static, &[])
        };
        let start = std::time::Instant::now();
        let c = add(b, &p);
        let took = start.elapsed().as_secs_f32();
        // As a long list of hulls too.
        if (6..=255).contains(&all.len()) {
            let hulls: Vec<_> = all.iter().map(|s| (HULL, s)).collect();
            let p = plan(0, Use::Static, &hulls);
            match add(b, &Plan { replace: true, ..p }) {
                Ok(_) => _ = lists.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                Err(e) => assert!(!e.to_string().contains("is wrong"), "{e}"),
            }
        }
        match c {
            Ok(c) => {
                sound(&c);
                ("made".into(), n, took)
            }
            Err(e) => {
                let e = e.to_string();
                let e = e.rsplit(": ").next().unwrap_or_default();
                (e.replace(|c: char| c.is_ascii_digit(), ""), 0, 0.0)
            }
        }
    };
    let most = std::sync::Mutex::new((0.0f32, 0, String::new()));
    std::thread::scope(|s| {
        for _ in 0..12 {
            s.spawn(|| loop {
                let Some(f) = next.lock().unwrap().next() else {
                    break;
                };
                let (kind, n, took) = one(&std::fs::read(f).unwrap());
                let name = f.display().to_string();
                let mut most = most.lock().unwrap();
                if took > most.0 {
                    *most = (took, n, name.clone());
                }
                told.lock().unwrap().entry(kind).or_insert((0, name)).0 += 1;
            });
        }
    });
    let told = told.into_inner().unwrap();
    for (k, (n, f)) in &told {
        println!("{n:>6} {k}   {f}");
    }
    println!("slowest: {:?}", most.into_inner().unwrap());
    println!("lists of hulls: {lists:?}");
    assert!(told["made"].0 > 10_000);
    assert!(!told.keys().any(|k| k.contains("is wrong")), "{told:?}");
}
