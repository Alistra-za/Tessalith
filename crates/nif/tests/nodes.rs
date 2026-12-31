//! New files, new nodes and the order of children (Note KT).
mod builder;
use builder::{scenes, Nif, W};
use nif::blocks::{copy, Changed, Note, Refused};
use nif::edit::validate::validate;
use nif::graph::{place, read_graph, Mat3x4};
use nif::header::Header;
use nif::keys::{encode_transform, encode_transform_interp, TransformInterp, TransformKeys};
use nif::keys::{Key, KeyGroup, Rotation};
use nif::model::read_model;
use nif::nodes::{add_node, file, move_nodes, order, rearrange, Move, NewNode, KINDS};
use nif::schema::links;
use nif::write::block_diff;

const NO: f32 = f32::MIN;
const STILL: TransformInterp = TransformInterp {
    translation: [NO; 3],
    rotation: [NO; 4],
    scale: NO,
    data: -1,
};

fn header(b: &[u8]) -> Header {
    Header::parse(b).unwrap()
}

fn fixture(name: &str) -> Vec<u8> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");
    std::fs::read(format!("{dir}{name}")).unwrap()
}

/// Every reader takes it, and the editor has no word against it.
fn sound(b: &[u8]) {
    let h = header(b);
    h.check_file_length(b).unwrap();
    for i in 0..h.sizes.len() {
        links(&h, b, i).unwrap();
        nif::schema::read(&h, b, i, usize::MAX).unwrap();
    }
    let m = read_model(b).unwrap();
    assert_eq!(m.problems, Vec::<String>::new());
    let said = validate(&m, None);
    assert!(said.is_empty(), "{said:?}");
}

fn children(b: &[u8], node: usize) -> Vec<i32> {
    let l = links(&header(b), b, node).unwrap();
    let of = l.refs.iter().filter(|r| r.field == "Children");
    of.map(|r| r.to).collect()
}

fn world(b: &[u8], block: u32) -> Mat3x4 {
    let h = header(b);
    place(&read_graph(&h, b), &h, b, block).unwrap()
}

/// The stored translation.
fn own(b: &[u8], block: usize) -> [f32; 3] {
    let h = header(b);
    let at = nif::net::read_net(&h, b, block).unwrap().end + 4;
    [0, 4, 8].map(|i| f32::from_le_bytes(b[at + i..at + i + 4].try_into().unwrap()))
}

fn near(a: Mat3x4, b: Mat3x4) {
    let mut both = a.as_flattened().iter().zip(b.as_flattened());
    assert!(both.all(|(x, y)| (x - y).abs() < 1e-4), "{a:?} {b:?}");
}

const PLAIN: [f32; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

/// The start of a node or shape.
fn av(name: i32, at: [f32; 3], turn: [f32; 9], scale: f32, body: i32) -> W {
    let w = scenes::net(name).u32(14).fs(&at).fs(&turn);
    w.f(scale).i32(body)
}

fn list(w: W, kids: &[i32]) -> Vec<u8> {
    let w = w.u32(kids.len() as u32);
    kids.iter().fold(w, |w, k| w.i32(*k)).u32(0).0
}

fn shape(name: i32, at: [f32; 3], skin: i32) -> Vec<u8> {
    let w = av(name, at, PLAIN, 1.0, -1).fs(&[0.0; 4]).i32(skin);
    let w = w.i32(-1).i32(-1).u64(0).u16(0).u16(0);
    w.u32(0).u32(0).0
}

/// Root (0) with "Frame" (1), which is turned by 90 degrees and scaled by 2 and has the children of `kids`: the
/// shapes "A" (2), "B" (3), "C" (4).
fn scene(kids: &[i32]) -> Nif {
    let mut n = Nif::new(100);
    let [root, frame, a, b, c] = ["Root", "Frame", "A", "B", "C"].map(|s| n.string(s));
    n.block("BSFadeNode", scenes::node(root, &[], &[1]));
    let turn = [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    let w = av(frame, [5.0, 6.0, 7.0], turn, 2.0, -1);
    n.block("NiNode", list(w, kids));
    for (i, name) in [a, b, c].into_iter().enumerate() {
        let i = i as f32;
        n.block("BSTriShape", shape(name, [1.5 + i, 20.0, -3.25 * i], -1));
    }
    n
}

fn new_node<'a>(name: &'a str, under: &'a str, holds: &'a [&'a [u8]]) -> NewNode<'a> {
    NewNode {
        kind: "NiNode",
        name: name.as_bytes(),
        under: under.as_bytes(),
        at: [0.7, 100.0, -3.1],
        holds,
    }
}

fn added(b: &[u8], n: &NewNode) -> Changed {
    let c = add_node(b, n).unwrap();
    let h = header(&c.bytes);
    (0..h.sizes.len()).for_each(|i| drop(links(&h, &c.bytes, i).unwrap()));
    assert_eq!(read_model(&c.bytes).unwrap().problems, Vec::<String>::new());
    c
}

#[test]
fn each_kind_reads_back() {
    for kind in KINDS {
        let b = file(kind, b"Crate").unwrap();
        sound(&b);
        let h = header(&b);
        assert_eq!((h.sizes.len(), h.kind(0)), (1, kind.as_bytes()));
        assert_eq!(h.roots(&b).unwrap(), [0]);
        assert_eq!(h.strings, [b"Crate"]);
        let fields = nif::schema::read(&h, &b, 0, usize::MAX).unwrap();
        let leaves = nif::schema::leaves(&h.strings, &fields);
        let value = |f: &str| {
            let hit = leaves.iter().find(|l| l.0 == f);
            hit.map(|l| l.1.clone()).unwrap_or_default()
        };
        let flags = if kind == "NiSwitchNode" {
            "14"
        } else {
            "524302"
        };
        assert_eq!(value("Flags"), flags, "{leaves:?}");
        assert_eq!(
            (value("Scale"), value("Num Children")),
            ("1".into(), "0".into())
        );
        near(world(&b, 0), nif::graph::IDENTITY);
    }
}

/// A node as the vanilla ones are, by the text of its fields.
#[test]
fn own_fields_are_the_common_ones() {
    let text = |kind: &str| {
        let b = file(kind, b"X").unwrap();
        let fields = nif::schema::read(&header(&b), &b, 0, usize::MAX).unwrap();
        format!("{fields:?}")
    };
    assert!(text("NiBillboardNode").contains("Billboard Mode"));
    let b = file("NiBillboardNode", b"X").unwrap();
    assert_eq!(b[b.len() - 10..b.len() - 8], [1, 0], "mode 1");
    let b = file("NiSwitchNode", b"X").unwrap();
    assert_eq!(b[b.len() - 14..b.len() - 8], [3, 0, 0, 0, 0, 0]);
}

#[test]
fn the_header_is_the_games() {
    let mut n = Nif::new(100);
    let name = n.string("Crate");
    let b = file("NiNode", b"Crate").unwrap();
    let mut body = scenes::node(name, &[], &[]);
    body[12..16].copy_from_slice(&0x8000Eu32.to_le_bytes());
    n.block("NiNode", body);
    assert_eq!(b, n.bytes());
    let game = fixture("TestNifFile_Skinned_SE.nif");
    assert_eq!(b[..48], game[..48], "up to the number of blocks");
    assert_eq!(b[52..56], game[52..56], "the version of the game");
}

#[test]
fn a_shape_can_be_copied_into_it() {
    let b = file("BSFadeNode", b"Crate").unwrap();
    let c = copy(&scenes::two(100), 1, &b, b"#0").unwrap();
    assert_eq!((header(&c.bytes).sizes.len(), c.notes.len()), (5, 0));
    assert_eq!(read_model(&c.bytes).unwrap().problems, Vec::<String>::new());
    assert_eq!(children(&c.bytes, 0), [1]);
}

#[test]
fn another_kind_is_refused() {
    let bad = Refused::NewKind("BSOrderedNode".into());
    assert_eq!(file("BSOrderedNode", b"X").unwrap_err(), bad);
    let n = NewNode {
        kind: "BSOrderedNode",
        ..new_node("N", "", &[])
    };
    assert_eq!(add_node(&scene(&[2]).bytes(), &n).unwrap_err(), bad);
}

#[test]
fn an_empty_node_hangs_under_its_parent() {
    let b = scene(&[2, 3, 4]).bytes();
    let c = added(&b, &new_node("N", "Frame", &[]));
    assert_eq!(c.added, [(5, "NiNode".to_string())]);
    assert_eq!(
        (children(&c.bytes, 1), c.notes.len()),
        (vec![2, 3, 4, 5], 0)
    );
    assert_eq!(own(&c.bytes, 5), [0.7, 100.0, -3.1]);
    // The root, by nothing and by its number.
    for root in ["", "#0", "Root"] {
        assert_eq!(
            children(&added(&b, &new_node("N", root, &[])).bytes, 0),
            [1, 5]
        );
    }
    let same = block_diff(&b, &c.bytes).unwrap();
    assert_eq!(same.len(), 3, "the parent, the node, a string: {same:?}");
}

#[test]
fn held_children_stay_where_they_are() {
    let b = scene(&[2, 3, 4]).bytes();
    let c = added(&b, &new_node("N", "Frame", &[b"A", b"#4"]));
    for i in [2, 3, 4] {
        near(world(&c.bytes, i), world(&b, i));
    }
    let want = |i: usize| {
        let (o, at) = (own(&b, i), [0.7f32, 100.0, -3.1]);
        [0, 1, 2].map(|k| o[k] - at[k])
    };
    assert_eq!((own(&c.bytes, 2), own(&c.bytes, 4)), (want(2), want(4)));
    assert_eq!(own(&c.bytes, 3), own(&b, 3));
    assert_ne!(
        world(&c.bytes, 5),
        world(&b, 1),
        "the node is where it was asked to be"
    );
    let diff = block_diff(&b, &c.bytes).unwrap();
    assert_eq!(diff.len(), 5, "parent, two shapes, node, string: {diff:?}");
}

#[test]
fn the_node_takes_the_place_of_its_first_child() {
    let b = scene(&[2, 3, 4]).bytes();
    let c = added(&b, &new_node("N", "Frame", &[b"B"]));
    assert_eq!(
        (children(&c.bytes, 1), children(&c.bytes, 5)),
        (vec![2, 5, 4], vec![3])
    );
    assert_eq!(c.notes, []);
    // In the order they had, whatever order they are named in.
    let c = added(&b, &new_node("N", "Frame", &[b"C", b"A", b"C"]));
    assert_eq!(children(&c.bytes, 1), [5, 3, -1]);
    assert_eq!(children(&c.bytes, 5), [2, 4]);
    let moved = |shape: &str, was, now| Note::Index3d {
        shape: shape.into(),
        was,
        now,
    };
    assert_eq!(c.notes, [moved("B", 1, 2), moved("C", 2, 1)]);
    // Empty places and a child that is listed twice.
    let b = scene(&[-1, 3, 2, 3]).bytes();
    let c = add_node(&b, &new_node("N", "Frame", &[b"B"])).unwrap();
    assert_eq!(
        (children(&c.bytes, 1), children(&c.bytes, 5)),
        (vec![-1, 5, 2, -1], vec![3])
    );
}

#[test]
fn a_collision_object_stays_and_is_told() {
    let mut n = scene(&[2]);
    // A one-piece door: the shape is the root's child, and the root has the body.
    let root = n.string("Root");
    let mut m = Nif::new(100);
    m.strings = n.strings.clone();
    m.block("BSFadeNode", list(av(root, [0.0; 3], PLAIN, 1.0, 2), &[1]));
    m.block("BSTriShape", shape(2, [0.0; 3], -1));
    m.block("bhkCollisionObject", W::default().i32(0).u16(1).i32(-1).0);
    let b = m.bytes();
    let c = added(&b, &new_node("Hinge", "", &[b"A"]));
    let node = "Root".into();
    assert_eq!(c.notes, [Note::Stays { node, block: 2 }]);
    assert_eq!(
        added(&b, &new_node("Hinge", "", &[])).notes,
        [],
        "nothing moves"
    );
    // Further up than the parent.
    let mut n = Nif::new(100);
    let [root, sub, a] = ["Root", "Sub", "A"].map(|s| n.string(s));
    n.block("BSFadeNode", list(av(root, [0.0; 3], PLAIN, 1.0, 3), &[1]));
    n.block("NiNode", scenes::node(sub, &[], &[2]));
    n.block("BSTriShape", shape(a, [0.0; 3], -1));
    n.block("bhkCollisionObject", W::default().i32(0).u16(1).i32(-1).0);
    let c = added(&n.bytes(), &new_node("Hinge", "Sub", &[b"A"]));
    let node = "Root".into();
    assert_eq!(c.notes, [Note::Stays { node, block: 3 }]);
}

/// A .hkx says where a node is from its parent, and nobody reads it here.
#[test]
fn a_node_that_a_behaviour_may_move_is_told() {
    let mut n = Nif::new(100);
    let [root, shelf, a, bged, hkx] =
        ["Root", "Shelf", "A", "BGED", "shelf\\shelf.hkx"].map(|s| n.string(s));
    n.block("BSFadeNode", scenes::node(root, &[4], &[1, 2, 3]));
    n.block("NiNode", scenes::node(shelf, &[], &[]));
    n.block("NiNode", scenes::node(-1, &[], &[]));
    n.block("BSTriShape", shape(a, [0.0; 3], -1));
    let graph = W::default().i32(bged).i32(hkx).u8(0).0;
    n.block("BSBehaviorGraphExtraData", graph);
    let b = n.bytes();
    let c = added(&b, &new_node("Hinge", "", &[b"Shelf", b"#2", b"A"]));
    let (file, child) = ("shelf\\shelf.hkx".into(), "Shelf".into());
    assert_eq!(c.notes, [Note::Behaviour { file, child }]);
    // A shape is no bone, and in a node at 0, 0, 0 the numbers stay right.
    assert_eq!(added(&b, &new_node("Hinge", "", &[b"A"])).notes, []);
    let still = NewNode {
        at: [0.0; 3],
        ..new_node("Hinge", "", &[b"Shelf"])
    };
    assert_eq!(added(&b, &still).notes, []);
}

#[test]
fn a_child_of_two_nodes_is_refused() {
    let mut n = scene(&[2, 3]);
    n.block("NiNode", scenes::node(-1, &[], &[3]));
    let b = n.bytes();
    let e = add_node(&b, &new_node("N", "Frame", &[b"A", b"B"])).unwrap_err();
    let (child, other) = ("B".into(), "".into());
    assert_eq!(e, Refused::Shared { child, other });
    added(&b, &new_node("N", "Frame", &[b"A"]));
}

/// 20,000 tracks that share one interpolator with 20,000 keys, and one long name.
#[test]
fn shared_keys_are_read_once() {
    let mut n = scene(&[2, 3]);
    let long = "x".repeat(300_000);
    let [ty, open, a] = ["NiTransformController", "Open", &*long].map(|s| n.string(s));
    let turns: Vec<_> = (0..20_000)
        .map(|i| (i as f32, [1.0, 0.0, 0.0, 0.0]))
        .collect();
    let k = TransformKeys {
        rotation: Rotation::Quat(group(1, &turns)),
        translation: group(1, &[]),
        scale: group(1, &[]),
    };
    let data = n.block("NiTransformData", encode_transform(&k));
    let i = n.block(
        "NiTransformInterpolator",
        encode_transform_interp(&TransformInterp { data, ..STILL }),
    );
    let mut w = W::default().i32(open).u32(20_000).u32(1);
    for _ in 0..20_000 {
        w = w
            .i32(i)
            .i32(-1)
            .u8(0)
            .i32(a)
            .i32(-1)
            .i32(ty)
            .i32(-1)
            .i32(-1);
    }
    let w = w.f(1.0).i32(-1).u32(2).f(1.0).f(0.0).f(1.0);
    n.block("NiControllerSequence", w.i32(-1).i32(-1).u16(0).0);
    let b = n.bytes();
    let start = std::time::Instant::now();
    added(&b, &new_node("N", "Frame", &[b"A"]));
    assert!(start.elapsed().as_secs() < 3, "{:?}", start.elapsed());
}

#[test]
fn a_child_of_another_node_is_refused() {
    let b = scene(&[2, 3]).bytes();
    for (under, child) in [
        ("", "A"),
        ("Frame", "C"),
        ("Frame", "#1"),
        ("Frame", "x"),
        ("Frame", ""),
    ] {
        let holds = [child.as_bytes()];
        let e = add_node(&b, &new_node("N", under, &holds)).unwrap_err();
        let under = if under.is_empty() { "Root" } else { under };
        let (child, under) = (child.into(), under.into());
        assert_eq!(e, Refused::NotAChild { child, under });
    }
    // A child without a name, and an empty place.
    let mut n = Nif::new(100);
    let root = n.string("Root");
    n.block("NiNode", scenes::node(root, &[], &[1, -1]));
    n.block("BSTriShape", scenes::bstri(-1, -1));
    for child in ["", "#-1"] {
        let e = add_node(&n.bytes(), &new_node("N", "", &[child.as_bytes()])).unwrap_err();
        let (child, under) = (child.into(), "Root".into());
        assert_eq!(e, Refused::NotAChild { child, under });
    }
    let e = add_node(&b, &new_node("N", "A", &[])).unwrap_err();
    assert_eq!(e, Refused::Under("A".into()));
    let mut n = Nif::new(100);
    n.block("NiNode", scenes::node(-1, &[], &[1]));
    n.block(
        "NiAlphaProperty",
        W::default().i32(-1).u32(0).i32(-1).u16(0).u8(0).0,
    );
    let e = add_node(&n.bytes(), &new_node("N", "", &[b"#1"])).unwrap_err();
    assert!(matches!(e, Refused::NotAChild { .. }), "{e:?}");
}

#[test]
fn a_switch_loses_no_place() {
    let mut n = Nif::new(100);
    let [s, a, b] = ["Switch", "A", "B"].map(|s| n.string(s));
    let mut body = scenes::node(s, &[], &[1, 2]);
    body.extend([3, 0, 0, 0, 0, 0]);
    n.block("NiSwitchNode", body);
    n.block("BSTriShape", scenes::bstri_named(a, -1, -1));
    n.block("BSTriShape", scenes::bstri_named(b, -1, -1));
    let b = n.bytes();
    let c = added(&b, &new_node("N", "", &[b"B"]));
    assert_eq!(children(&c.bytes, 0), [1, 3]);
    let e = add_node(&b, &new_node("N", "", &[b"A", b"B"])).unwrap_err();
    assert_eq!(e, Refused::Switch("Switch".into()));
}

fn group<T: Clone>(ty: u32, keys: &[(f32, T)]) -> KeyGroup<T> {
    let key = |(time, value): &(f32, T)| Key {
        time: *time,
        value: value.clone(),
        forward: None,
        backward: None,
        tbc: None,
    };
    KeyGroup {
        key_type: (!keys.is_empty()).then_some(ty),
        keys: keys.iter().map(key).collect(),
    }
}

/// Keys that move, or only turn.
fn keys(moves: bool) -> TransformKeys {
    let at = [(0.0, [0.0; 3]), (1.0, [9.0, 0.0, 0.0])];
    let turn = [(0.0, [1.0, 0.0, 0.0, 0.0]), (1.0, [0.0, 0.0, 0.0, 1.0])];
    TransformKeys {
        rotation: Rotation::Quat(group(1, &turn)),
        translation: group(1, if moves { &at } else { &[] }),
        scale: group(1, &[]),
    }
}

/// `scene` with "A" set by the interpolator `kind`: in a clip, or by a controller of its own.
fn animated(in_clip: bool, kind: &str, own: TransformInterp, k: Option<TransformKeys>) -> Vec<u8> {
    let mut n = scene(&[2, 3]);
    let data = k.map_or(own.data, |k| {
        n.block("NiTransformData", encode_transform(&k))
    });
    let body = match kind {
        "NiPathInterpolator" => {
            W::default()
                .u16(3)
                .u32(1)
                .f(0.0)
                .f(0.0)
                .u16(0)
                .i32(-1)
                .i32(-1)
                .0
        }
        _ => encode_transform_interp(&TransformInterp { data, ..own }),
    };
    let i = n.block(kind, body);
    if in_clip {
        let [a, ty, open] = ["A", "NiTransformController", "Open"].map(|s| n.string(s));
        let w = W::default().i32(open).u32(1).u32(1);
        let w = w
            .i32(i)
            .i32(-1)
            .u8(0)
            .i32(a)
            .i32(-1)
            .i32(ty)
            .i32(-1)
            .i32(-1);
        let w = w.f(1.0).i32(-1).u32(2).f(1.0).f(0.0).f(1.0);
        n.block("NiControllerSequence", w.i32(-1).i32(-1).u16(0).0);
    } else {
        let c = scenes::ctrl_body(-1, 0x48, 2, W::default().i32(i));
        n.block("NiTransformController", c);
    }
    n.bytes()
}

#[test]
fn a_child_that_a_clip_moves_is_refused() {
    let t = "NiTransformInterpolator";
    let held = TransformInterp {
        translation: [1.0, 2.0, 3.0],
        ..STILL
    };
    // Shown and hidden, or filled in by a manager: neither sets a place.
    let mut n = Nif::new(100);
    let [root, a, vis, open] = ["Root", "A", "NiVisController", "Open"].map(|s| n.string(s));
    n.block("NiNode", scenes::node(root, &[], &[1]));
    n.block("BSTriShape", scenes::bstri_named(a, -1, -1));
    n.block("NiBoolInterpolator", W::default().u8(1).i32(-1).0);
    let w = W::default().i32(open).u32(1).u32(1);
    let w = w
        .i32(2)
        .i32(-1)
        .u8(0)
        .i32(a)
        .i32(-1)
        .i32(vis)
        .i32(-1)
        .i32(-1);
    let w = w.f(1.0).i32(-1).u32(2).f(1.0).f(0.0).f(1.0);
    n.block("NiControllerSequence", w.i32(-1).i32(-1).u16(0).0);
    let blend = W::default().u8(1).u8(2).f(0.0).0;
    n.block("NiBlendTransformInterpolator", blend);
    let c = scenes::ctrl_body(-1, 0x68, 1, W::default().i32(4));
    n.block("NiTransformController", c);
    added(&n.bytes(), &new_node("N", "", &[b"A"]));
    for in_clip in [true, false] {
        for b in [
            animated(in_clip, t, STILL, Some(keys(true))),
            animated(in_clip, t, held, Some(keys(false))),
            animated(in_clip, t, held, None),
            animated(in_clip, "NiPathInterpolator", STILL, None),
        ] {
            let by = header(&b).sizes.len() as u32 - 1;
            let e = add_node(&b, &new_node("N", "Frame", &[b"B", b"A"])).unwrap_err();
            let child = "A".into();
            assert_eq!(e, Refused::Placed { child, by });
            // Another child of the same parent.
            added(&b, &new_node("N", "Frame", &[b"B"]));
        }
        // Keys that can't be read as such count, and one number of three doesn't.
        let b = animated(in_clip, t, TransformInterp { data: 1, ..STILL }, None);
        let e = add_node(&b, &new_node("N", "Frame", &[b"A"])).unwrap_err();
        assert!(matches!(e, Refused::Placed { .. }), "{e:?}");
        let part = TransformInterp {
            translation: [1.0, NO, 3.0],
            ..STILL
        };
        added(
            &animated(in_clip, t, part, None),
            &new_node("N", "Frame", &[b"A"]),
        );
        for k in [Some(keys(false)), None] {
            let b = animated(in_clip, t, STILL, k);
            let c = added(&b, &new_node("N", "Frame", &[b"A"]));
            near(world(&c.bytes, 2), world(&b, 2));
        }
    }
}

#[test]
fn a_name_in_use_is_refused() {
    let b = animated(true, "NiTransformInterpolator", STILL, None);
    let e = add_node(&b, &new_node("A", "", &[])).unwrap_err();
    let by = header(&b).sizes.len() as u32 - 1;
    let name = "A".into();
    assert_eq!(e, Refused::NameInUse { name, by });
    // Nothing goes by it: told.
    assert_eq!(
        added(&b, &new_node("B", "", &[])).notes,
        [Note::NameTwice("B".into())]
    );
    let mut n = scene(&[2]);
    let names = [(b"C".to_vec(), 4), (b"New".to_vec(), -1)];
    let palette = nif::clips::encode_palette(0, &names).unwrap();
    n.block("NiDefaultAVObjectPalette", palette);
    let b = n.bytes();
    let e = add_node(&b, &new_node("C", "", &[])).unwrap_err();
    let name = "C".into();
    assert_eq!(e, Refused::NameInUse { name, by: 5 });
    // A name something waits for, whatever its case.
    let name = "new".into();
    let c = added(&b, &new_node("new", "", &[]));
    assert_eq!(c.notes, [Note::Awaited { name, by: 5 }]);
    let e = add_node(&b, &new_node("c", "", &[])).unwrap_err();
    assert!(matches!(e, Refused::NameInUse { by: 5, .. }), "{e:?}");
    // A skin's bone.
    let b = fixture("TestNifFile_Skinned_SE.nif");
    let h = header(&b);
    let bone = (1..h.sizes.len())
        .find(|i| h.kind(*i) == b"NiNode")
        .unwrap();
    let net = nif::net::read_net(&h, &b, bone).unwrap();
    let bone = h.string(net.name).unwrap().to_vec();
    let n = NewNode {
        name: &bone,
        ..new_node("", "", &[])
    };
    assert!(matches!(add_node(&b, &n), Err(Refused::NameInUse { .. })));
}

#[test]
fn a_shape_that_a_skin_places_is_told() {
    let b = fixture("TestNifFile_Skinned_SE.nif");
    let c = add_node(&b, &new_node("N", "", &[b"cylinder_1"])).unwrap();
    assert_eq!(c.notes.last(), Some(&Note::Skinned("cylinder_1".into())));
    near(world(&c.bytes, 3), world(&b, 3));
}

#[test]
fn what_can_not_be_read_or_is_for_le_is_refused() {
    let mut n = scene(&[2]);
    n.block("bhkRigidBody", vec![0; 3]);
    let e = add_node(&n.bytes(), &new_node("N", "", &[])).unwrap_err();
    assert!(matches!(e, Refused::RawBlock { block: 5, .. }), "{e:?}");
    let e = add_node(&scenes::two(83), &new_node("N", "", &[])).unwrap_err();
    assert_eq!(e, Refused::Le);
}

fn ordered(kids: &[i32], first: &[&[u8]]) -> (Vec<i32>, Vec<Note>) {
    let b = scene(kids).bytes();
    let c = order(&b, b"Frame", first).unwrap();
    assert_eq!(c.bytes.len(), b.len());
    // Only the list differs.
    let h = header(&b);
    let list = links(&h, &b, 1).unwrap().lists;
    let list = list.iter().find(|l| l.field == "Children").unwrap();
    let to = h.offsets()[1] + list.end;
    let list = to - 4 * kids.len()..to;
    let changed = (0..b.len()).filter(|i| b[*i] != c.bytes[*i]);
    assert!(changed.clone().all(|i| list.contains(&i)));
    (children(&c.bytes, 1), c.notes)
}

#[test]
fn named_children_come_first() {
    let (kids, notes) = ordered(&[2, 3, 4], &[b"C", b"#3"]);
    assert_eq!(kids, [4, 3, 2]);
    let moved = |shape: &str, was, now| Note::Index3d {
        shape: shape.into(),
        was,
        now,
    };
    assert_eq!(notes, [moved("A", 0, 2), moved("C", 2, 0)]);
    assert_eq!(ordered(&[2, 3, 4], &[b"C"]).0, [4, 2, 3]);
}

#[test]
fn empty_places_stay() {
    assert_eq!(ordered(&[2, -1, 3], &[b"B"]).0, [3, -1, 2]);
    assert_eq!(ordered(&[2, -1, 3, 2], &[b"B", b"B"]).0, [3, -1, 2, 2]);
}

#[test]
fn the_same_order_is_no_change() {
    let b = scene(&[2, 3, 4]).bytes();
    let c = order(&b, b"Frame", &[b"A", b"B"]).unwrap();
    assert!(c.bytes == b && c.notes.is_empty());
}

#[test]
fn two_children_of_one_name_need_a_number() {
    let mut n = scene(&[2, 3, 5]);
    let a = n.string("A");
    n.block("BSTriShape", scenes::bstri_named(a, -1, -1));
    let b = n.bytes();
    let e = order(&b, b"Frame", &[b"A"]).unwrap_err();
    let name = "A".into();
    assert_eq!(e, Refused::Several { name, found: 2 });
    let c = order(&b, b"Frame", &[b"#5"]).unwrap();
    assert_eq!(children(&c.bytes, 1), [5, 2, 3]);
    let e = order(&b, b"Frame", &[b"C"]).unwrap_err();
    assert!(matches!(e, Refused::NotAChild { .. }));
}

/// Around the first shape under the root of every mesh below `SDC_MESHES`: no block moves in the world.
#[test]
#[ignore = "needs SDC_MESHES"]
fn nothing_moves_in_real_meshes() {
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
    let told = std::sync::Mutex::new(std::collections::BTreeMap::<String, (usize, String)>::new());
    let one = |b: &[u8]| -> Result<String, String> {
        let h = Header::parse(b).map_err(|e| e.to_string())?;
        let shape = |i: &&i32| **i >= 0 && nif::schema::is_a(h.kind(**i as usize), "BSTriShape");
        let kids = match nif::graph::is_node(h.kind(0)) {
            true => children(b, 0),
            false => vec![],
        };
        let Some(first) = kids.iter().find(shape) else {
            return Ok("no shape under the root".into());
        };
        let name = format!("#{first}");
        let holds = [name.as_bytes()];
        let n = NewNode {
            at: [100.0, -50.0, 25.5],
            ..new_node("Zz New", "", &holds)
        };
        let c = match add_node(b, &n) {
            Err(Refused::Placed { .. }) => return Ok("a clip sets its place".into()),
            Err(e) => return Err(e.to_string()),
            Ok(c) => c,
        };
        let new = header(&c.bytes);
        let (old, now) = (read_graph(&h, b), read_graph(&new, &c.bytes));
        for i in (0..h.sizes.len()).filter(|i| nif::schema::is_a(h.kind(*i), "NiAVObject")) {
            let (Some(x), Some(y)) = (
                place(&old, &h, b, i as u32),
                place(&now, &new, &c.bytes, i as u32),
            ) else {
                continue;
            };
            let far = x
                .as_flattened()
                .iter()
                .zip(y.as_flattened())
                .map(|(x, y)| (x - y).abs());
            let far = far.fold(0.0, f32::max);
            let size = x.iter().map(|r| r[3].abs()).fold(100.0, f32::max);
            if far > size * 1e-5 {
                return Err(format!("MOVED block {i} by {far}"));
            }
        }
        nif::nodes::order(&c.bytes, b"", &[b"Zz New"]).map_err(|e| e.to_string())?;
        let mut kinds: Vec<&str> = c
            .notes
            .iter()
            .map(|n| match n {
                Note::Index3d { .. } => "index",
                Note::NameTwice(_) => "name",
                Note::Stays { .. } => "collision stays",
                Note::Skinned(_) => "skinned",
                Note::Told(_) => "told",
                Note::Behaviour { .. } => "behaviour",
                Note::Awaited { .. } => "awaited",
            })
            .collect();
        kinds.dedup();
        Ok(format!("done; {kinds:?}"))
    };
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| loop {
                let Some(p) = next.lock().unwrap().next() else {
                    return;
                };
                let said = one(&std::fs::read(p).unwrap()).unwrap_or_else(|e| format!("ERROR {e}"));
                let mut told = told.lock().unwrap();
                let entry = told.entry(said).or_insert((0, p.display().to_string()));
                entry.0 += 1;
            });
        }
    });
    let told = told.into_inner().unwrap();
    told.iter()
        .for_each(|(k, v)| println!("{:6} {k} ({})", v.0, v.1));
    assert!(!told.is_empty() && !told.keys().any(|k| k.contains("MOVED")));
}

fn moved(b: &[u8], blocks: &[&[u8]], under: &[u8], keep_local: bool) -> Result<Changed, Refused> {
    let m = Move {
        blocks,
        under,
        keep_local,
    };
    move_nodes(b, &m)
}

/// Root (0): "Frame" (1: turned, scale 2; children A (2), B (3)), "Turn" (4: turned, scale 0.5; child C (5)).
fn two_frames() -> Nif {
    let mut n = Nif::new(100);
    let [root, frame, a, b, other, c] =
        ["Root", "Frame", "A", "B", "Turn", "C"].map(|s| n.string(s));
    n.block("BSFadeNode", scenes::node(root, &[], &[1, 4]));
    let turn = [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    let w = av(frame, [5.0, 6.0, 7.0], turn, 2.0, -1);
    n.block("NiNode", list(w, &[2, 3]));
    n.block("BSTriShape", shape(a, [1.5, 20.0, -3.25], -1));
    n.block("BSTriShape", shape(b, [2.5, 0.0, 1.0], -1));
    let turn = [1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0];
    let w = av(other, [-4.0, 1.0, 9.0], turn, 0.5, -1);
    n.block("NiNode", list(w, &[5]));
    n.block("BSTriShape", shape(c, [8.0, 8.0, 8.0], -1));
    n
}

fn told(c: &Changed) -> Vec<&str> {
    let of = c.notes.iter().filter_map(|n| match n {
        Note::Told(t) => Some(t.as_str()),
        _ => None,
    });
    of.collect()
}

#[test]
fn a_move_keeps_every_world_place() {
    let b = two_frames().bytes();
    let c = moved(&b, &[b"A", b"#1"], b"Turn", false).unwrap();
    assert_eq!(children(&c.bytes, 0), [4], "the list loses the entry");
    assert_eq!(children(&c.bytes, 1), [3]);
    assert_eq!(children(&c.bytes, 4), [5, 2, 1]);
    for block in 0..6 {
        near(world(&b, block), world(&c.bytes, block));
    }
    assert_ne!(own(&b, 2), own(&c.bytes, 2));
    assert_eq!(read_model(&c.bytes).unwrap().problems, Vec::<String>::new());
    // Back again: the numbers it had.
    let back = moved(&c.bytes, &[b"A"], b"Frame", false).unwrap();
    let both = own(&b, 2).into_iter().zip(own(&back.bytes, 2));
    assert!(both.into_iter().all(|(x, y)| (x - y).abs() < 1e-4));
}

#[test]
fn keep_local_leaves_the_numbers() {
    let b = two_frames().bytes();
    let c = moved(&b, &[b"A"], b"Turn", true).unwrap();
    assert_eq!(own(&b, 2), own(&c.bytes, 2));
    assert_eq!(children(&c.bytes, 4), [5, 2]);
    assert!(
        told(&c).iter().any(|t| t.contains("keeps its numbers")),
        "{c:?}"
    );
}

#[test]
fn what_has_that_parent_already_is_left() {
    let b = two_frames().bytes();
    assert_eq!(moved(&b, &[b"A", b"B"], b"Frame", false).unwrap().bytes, b);
}

#[test]
fn moves_that_can_not_be_are_refused() {
    let b = two_frames().bytes();
    let why = |blocks: &[&[u8]], under: &[u8]| {
        let e = moved(&b, blocks, under, false).unwrap_err();
        e.to_string()
    };
    assert!(why(&[b"Root"], b"Frame").contains("root"));
    assert!(why(&[b"Frame"], b"Frame").contains("below itself"));
    assert!(why(&[b"Nothing"], b"Frame").contains("Nothing"));
    assert!(why(&[b"A"], b"B").contains("no node B"));
    // Below itself, two down.
    let c = moved(&b, &[b"Turn"], b"Frame", false).unwrap().bytes;
    let e = moved(&c, &[b"Frame"], b"Turn", false).unwrap_err();
    assert!(e.to_string().contains("below itself"), "{e}");
    // A child of two nodes.
    let mut n = two_frames();
    n.block("NiNode", scenes::node(-1, &[], &[2]));
    let e = moved(&n.bytes(), &[b"A"], b"Turn", false).unwrap_err();
    assert!(e.to_string().contains("more than one"), "{e}");
    // No node holds it.
    let mut n = two_frames();
    let lone = n.string("Lone");
    n.block("BSTriShape", shape(lone, [0.0; 3], -1));
    let e = moved(&n.bytes(), &[b"Lone"], b"Turn", false).unwrap_err();
    assert!(e.to_string().contains("no node holds"), "{e}");
}

#[test]
fn a_new_parent_with_scale_zero_is_refused() {
    let mut n = Nif::new(100);
    let [root, zero, a] = ["Root", "Zero", "A"].map(|s| n.string(s));
    n.block("BSFadeNode", scenes::node(root, &[], &[1, 2]));
    n.block("NiNode", list(av(zero, [0.0; 3], PLAIN, 0.0, -1), &[]));
    n.block("BSTriShape", shape(a, [1.0; 3], -1));
    let e = moved(&n.bytes(), &[b"A"], b"Zero", false).unwrap_err();
    assert!(e.to_string().contains("scale 0"), "{e}");
    let c = moved(&n.bytes(), &[b"A"], b"Zero", true).unwrap();
    assert_eq!(children(&c.bytes, 1), [2]);
}

#[test]
fn a_switch_keeps_the_place_empty() {
    let mut n = Nif::new(100);
    let [root, switch, a, b] = ["Root", "Switch", "A", "B"].map(|s| n.string(s));
    n.block("BSFadeNode", scenes::node(root, &[], &[1]));
    let mut body = list(av(switch, [0.0; 3], PLAIN, 1.0, -1), &[2, 3]);
    body.extend([3, 0, 0, 0, 0, 0]);
    n.block("NiSwitchNode", body);
    n.block("BSTriShape", shape(a, [1.0; 3], -1));
    n.block("BSTriShape", shape(b, [2.0; 3], -1));
    let c = moved(&n.bytes(), &[b"A"], b"Root", false).unwrap();
    assert_eq!(children(&c.bytes, 1), [-1, 3]);
    assert_eq!(children(&c.bytes, 0), [1, 2]);
    assert!(told(&c).iter().any(|t| t.contains("place")), "{c:?}");
}

/// `two_frames` with a controller on "A" that has keys on one channel: 0 translation, 1 rotation, 2 scale.
fn animated_a(channel: usize) -> Vec<u8> {
    fn group<T>(on: bool, value: T) -> KeyGroup<T> {
        let key = Key {
            time: 0.0,
            value,
            forward: None,
            backward: None,
            tbc: None,
        };
        KeyGroup {
            key_type: on.then_some(1),
            keys: on.then_some(key).into_iter().collect(),
        }
    }
    let mut n = two_frames();
    let data = TransformKeys {
        rotation: match channel {
            1 => Rotation::Quat(group(true, [1.0, 0.0, 0.0, 0.0])),
            _ => Rotation::None,
        },
        translation: group(channel == 0, [1.0, 2.0, 3.0]),
        scale: group(channel == 2, 2.0),
    };
    let d = n.block("NiTransformData", encode_transform(&data));
    let i = TransformInterp { data: d, ..STILL };
    let i = n.block("NiTransformInterpolator", encode_transform_interp(&i));
    let w = W::default().i32(-1).u16(8).f(1.0).f(0.0).f(0.0).f(1.0);
    n.block("NiTransformController", w.i32(2).i32(i).0);
    n.bytes()
}

/// A lid's clip turns it and nothing else; `move` changes the turn and the scale as much as the place.
#[test]
fn a_clip_that_moves_turns_or_scales_and_the_3d_index_are_noted() {
    for channel in 0..3 {
        let c = moved(&animated_a(channel), &[b"A"], b"Turn", false).unwrap();
        assert!(
            told(&c).iter().any(|t| t.contains("a clip or controller")),
            "{channel}: {c:?}"
        );
        let index = c.notes.iter().filter(|n| matches!(n, Note::Index3d { .. }));
        assert_eq!(index.count(), 3, "{c:?}");
    }
}

/// Root (0) > "Switch" (1, shows its first) > "Shown" (2), "Other" (3); Root > "Out" (4) > shape "A" (5).
fn switch_above() -> Vec<u8> {
    let mut n = Nif::new(100);
    let [root, switch, shown, other, out, a] =
        ["Root", "Switch", "Shown", "Other", "Out", "A"].map(|s| n.string(s));
    n.block("BSFadeNode", scenes::node(root, &[], &[1, 4]));
    let mut body = list(av(switch, [0.0; 3], PLAIN, 1.0, -1), &[2, 3]);
    body.extend([3, 0, 0, 0, 0, 0]);
    n.block("NiSwitchNode", body);
    n.block("NiNode", scenes::node(shown, &[], &[]));
    n.block("NiNode", scenes::node(other, &[], &[]));
    n.block("NiNode", scenes::node(out, &[], &[5]));
    n.block("BSTriShape", shape(a, [1.0; 3], -1));
    n.bytes()
}

#[test]
fn what_a_switch_further_up_shows_or_leaves_out_is_noted() {
    let b = switch_above();
    let off = moved(&b, &[b"A"], b"Other", false).unwrap();
    assert!(
        told(&off).iter().any(|t| t.contains("isn't shown now")),
        "{off:?}"
    );
    let on = moved(&off.bytes, &[b"A"], b"Out", false).unwrap();
    assert!(
        told(&on).iter().any(|t| t.contains("is shown now")),
        "{on:?}"
    );
    let same = moved(&b, &[b"A"], b"Shown", false).unwrap();
    assert_eq!(told(&same), Vec::<&str>::new());
}

#[test]
fn a_node_that_is_hidden_is_noted() {
    let mut n = two_frames();
    let dark = n.string("Dark");
    let mut body = list(av(dark, [0.0; 3], PLAIN, 1.0, -1), &[]);
    body[12..16].copy_from_slice(&15u32.to_le_bytes()); // flags, bit 0: hidden
    n.block("NiNode", body);
    let e = moved(&n.bytes(), &[b"A"], b"Dark", false);
    // Block 6 is in no list yet.
    assert!(e.unwrap_err().to_string().contains("no node holds"));
    let held = moved(&n.bytes(), &[b"Turn"], b"Root", false).unwrap();
    assert_eq!(told(&held), Vec::<&str>::new(), "it was there");
    let mut b = n.bytes();
    b = added(&b, &new_node("N", "Root", &[])).bytes;
    let mut doc = nif::write::NifDoc::open(&b).unwrap();
    let mut d = doc.block(7).to_vec();
    d[12..16].copy_from_slice(&15u32.to_le_bytes());
    doc.set_block(7, d);
    let b = doc.bytes();
    let c = moved(&b, &[b"A"], b"N", false).unwrap();
    assert!(
        told(&c).iter().any(|t| t.contains("isn't shown now")),
        "{c:?}"
    );
}

#[test]
fn what_turns_to_the_camera_is_noted() {
    let mut n = Nif::new(100);
    let [root, board, a] = ["Root", "Board", "A"].map(|s| n.string(s));
    n.block("BSFadeNode", scenes::node(root, &[], &[1, 2]));
    let mut body = list(av(board, [0.0; 3], PLAIN, 1.0, -1), &[]);
    body.extend(1u16.to_le_bytes()); // mode
    n.block("NiBillboardNode", body);
    n.block("BSTriShape", shape(a, [1.0; 3], -1));
    let under = moved(&n.bytes(), &[b"A"], b"Board", false).unwrap();
    assert!(
        told(&under).iter().any(|t| t.contains("turns with Board")),
        "{under:?}"
    );
    let back = moved(&under.bytes, &[b"A"], b"Root", false).unwrap();
    assert!(
        told(&back).iter().any(|t| t.contains("no longer turns")),
        "{back:?}"
    );
}

/// "A" leaves "Frame", which has a collision object and a behaviour graph above it.
#[test]
fn collision_a_constraint_and_a_behaviour_graph_are_noted() {
    let mut n = two_frames();
    let (bged, path) = (n.string("BGED"), n.string("GenericBehaviors\\Lever.hkx"));
    let extra = n.block(
        "BSBehaviorGraphExtraData",
        W::default().i32(bged).i32(path).u8(0).0,
    );
    let body = n.block("bhkSphereShape", W::default().u32(0).f(1.0).0);
    let object = n.block("bhkCollisionObject", W::default().i32(1).u16(0).i32(body).0);
    let w = W::default().u32(2).i32(body).i32(-1).u32(1);
    n.block("bhkBallAndSocketConstraint", w.fs(&[0.0; 8]).0);
    let b = n.bytes();
    let mut doc = nif::write::NifDoc::open(&b).unwrap();
    let h = header(&b);
    let mut root = scenes::node(
        h.strings.iter().position(|s| s == b"Root").unwrap() as i32,
        &[extra],
        &[1, 4],
    );
    doc.set_block(0, std::mem::take(&mut root));
    // The collision object of "Frame": the ref before its children list.
    let mut d = doc.block(1).to_vec();
    let at = d.len() - 4 - 2 * 4 - 4 - 4;
    d[at..at + 4].copy_from_slice(&object.to_le_bytes());
    doc.set_block(1, d);
    let b = doc.bytes();

    let shape = moved(&b, &[b"A"], b"Turn", false).unwrap();
    let said = told(&shape).join("\n");
    assert!(said.contains("stays on Frame"), "{said}");
    assert!(!said.contains("Lever.hkx"), "a shape is no node: {said}");
    let node = moved(&b, &[b"Frame"], b"Turn", false).unwrap();
    let said = told(&node).join("\n");
    assert!(
        said.contains("Lever.hkx may set the place of Frame"),
        "{said}"
    );
    assert!(said.contains("a constraint holds its collision"), "{said}");
    let skeleton = rearrange(&b, &[(1, 4)], false, false).unwrap();
    assert!(!told(&skeleton).join("\n").contains("Lever.hkx"));
}

/// Root (0) > "M" (1) > "In" (2) > shape "A" (3); Root > "Still" (4), "N" (5). M's own turn and scale are plain.
fn family() -> Nif {
    let mut n = Nif::new(100);
    let [root, m, inner, a, still, other] =
        ["Root", "M", "In", "A", "Still", "N"].map(|s| n.string(s));
    n.block("BSFadeNode", scenes::node(root, &[], &[1, 4, 5]));
    n.block("NiNode", scenes::node(m, &[], &[2]));
    n.block("NiNode", scenes::node(inner, &[], &[3]));
    n.block("BSTriShape", shape(a, [1.0; 3], -1));
    n.block("NiNode", scenes::node(still, &[], &[]));
    n.block("NiNode", scenes::node(other, &[], &[]));
    n
}

fn controller(n: &mut Nif, target: i32, own: TransformInterp) {
    let i = n.block("NiTransformInterpolator", encode_transform_interp(&own));
    let w = W::default().i32(-1).u16(8).f(1.0).f(0.0).f(0.0).f(1.0);
    n.block("NiTransformController", w.i32(target).i32(i).0);
}

const AWAY: TransformInterp = TransformInterp {
    translation: [0.0, 0.0, 9.0],
    ..STILL
};

/// The notes of a move that are about clips.
fn carried(b: &[u8], block: &[u8], under: &[u8]) -> Vec<String> {
    let c = moved(b, &[block], under, false).unwrap();
    let of = told(&c)
        .into_iter()
        .filter(|t| t.contains("clip or controller"));
    of.map(str::to_owned).collect()
}

#[test]
fn leaving_and_coming_under_a_node_that_a_clip_moves_is_noted() {
    let mut n = family();
    controller(&mut n, 1, AWAY);
    let b = n.bytes();
    let left = ["A: can no longer move with M in a clip or controller"];
    assert_eq!(carried(&b, b"A", b"Still"), left);
    assert_eq!(
        carried(&b, b"Still", b"In"),
        ["Still: can move with M in a clip or controller"]
    );
    // Below the same moving node, before and after.
    assert_eq!(carried(&b, b"A", b"M"), Vec::<String>::new());
    let skeleton = rearrange(&b, &[(3, 4)], false, false).unwrap();
    assert_eq!(told(&skeleton), left);
    // Old and new parent are moved by different nodes.
    controller(&mut n, 5, AWAY);
    assert_eq!(
        carried(&n.bytes(), b"A", b"N"),
        [
            "A: can move with N in a clip or controller",
            "A: can no longer move with M in a clip or controller"
        ]
    );
}

#[test]
fn a_controller_that_holds_a_node_where_it_is_carries_nothing() {
    let mut n = family();
    controller(
        &mut n,
        1,
        TransformInterp {
            scale: 1.0,
            ..STILL
        },
    );
    assert_eq!(carried(&n.bytes(), b"A", b"Still"), Vec::<String>::new());
    // A held scale that is not the node's own does carry.
    let grown = TransformInterp {
        scale: 2.0,
        ..STILL
    };
    let mut n = family();
    controller(&mut n, 1, grown);
    assert_eq!(
        carried(&n.bytes(), b"A", b"Still"),
        ["A: can no longer move with M in a clip or controller"]
    );
}

#[test]
fn a_moving_node_three_levels_up_is_noted() {
    let mut n = Nif::new(100);
    let [root, m, mid, low, a, still] =
        ["Root", "M", "Mid", "Low", "A", "Still"].map(|s| n.string(s));
    n.block("BSFadeNode", scenes::node(root, &[], &[1, 5]));
    n.block("NiNode", scenes::node(m, &[], &[2]));
    n.block("NiNode", scenes::node(mid, &[], &[3]));
    n.block("NiNode", scenes::node(low, &[], &[4]));
    n.block("BSTriShape", shape(a, [1.0; 3], -1));
    n.block("NiNode", scenes::node(still, &[], &[]));
    controller(&mut n, 1, AWAY);
    assert_eq!(
        carried(&n.bytes(), b"A", b"Still"),
        ["A: can no longer move with M in a clip or controller"]
    );
}

/// A sequence `name` of `manager` with one track: `interp` moves the node `node`.
fn sequence(n: &mut Nif, name: &str, manager: i32, node: &str, own: TransformInterp) -> i32 {
    let i = n.block("NiTransformInterpolator", encode_transform_interp(&own));
    let [name, node, kind] = [name, node, "NiTransformController"].map(|s| n.string(s));
    let w = W::default().i32(name).u32(1).u32(1);
    let w = w.i32(i).i32(-1).u8(0).i32(node).i32(-1);
    let w = w.i32(kind).i32(-1).i32(-1);
    let w = w.f(1.0).i32(-1).u32(0).f(1.0).f(0.0).f(1.0);
    n.block("NiControllerSequence", w.i32(manager).i32(-1).u16(0).0)
}

/// Of two clips, the one whose channel reads otherwise below the new parent is named.
#[test]
fn the_note_names_a_clip_whose_channel_differs() {
    let turned = TransformInterp {
        rotation: [1.0, 0.0, 0.0, 0.0],
        ..STILL
    };
    for turn_first in [false, true] {
        let mut n = Nif::new(100);
        let [root, a, off] = ["Root", "A", "Off"].map(|s| n.string(s));
        n.block("BSFadeNode", scenes::node(root, &[], &[1, 2]));
        n.block("BSTriShape", shape(a, [1.0; 3], -1));
        n.block(
            "NiNode",
            list(av(off, [0.0, 0.0, 9.0], PLAIN, 1.0, -1), &[]),
        );
        let mut clips = [AWAY, turned];
        if turn_first {
            clips.reverse();
        }
        let [first, second] = clips.map(|own| sequence(&mut n, "Open", -1, "A", own));
        let places = if turn_first { second } else { first };
        let said = carried(&n.bytes(), b"A", b"Off").join("\n");
        assert!(said.contains(&format!("(block {places})")), "{said}");
    }
}

/// Root (0) > "Door" (1), "Door" (2) > shape "A" (3); Root > "Still" (4). Each of `palettes` names "Door" its own way.
fn two_doors(palettes: &[i32]) -> Nif {
    let mut n = Nif::new(100);
    let [root, door, a, still] = ["Root", "Door", "A", "Still"].map(|s| n.string(s));
    n.block("BSFadeNode", scenes::node(root, &[], &[1, 2, 4]));
    n.block("NiNode", scenes::node(door, &[], &[]));
    n.block("NiNode", scenes::node(door, &[], &[3]));
    n.block("BSTriShape", shape(a, [1.0; 3], -1));
    n.block("NiNode", scenes::node(still, &[], &[]));
    for &to in palettes {
        let names = [(b"Door".to_vec(), to)];
        let body = nif::clips::encode_palette(0, &names).unwrap();
        n.block("NiDefaultAVObjectPalette", body);
    }
    n
}

/// A manager listing `sequence`, with its palette in block `palette`.
fn manager(n: &mut Nif, sequence: i32, palette: i32) {
    let tail = W::default().u8(0).u32(1).i32(sequence).i32(palette);
    n.block("NiControllerManager", scenes::ctrl_body(-1, 0x4C, 0, tail));
}

/// The node the clip in block `sequence` moves.
fn played(b: &[u8], sequence: i32) -> Vec<u32> {
    let m = read_model(b).unwrap();
    let motion = nif::motion::clip(&header(b), b, &m, sequence as u32);
    motion.tracks.iter().map(|t| t.node).collect()
}

#[test]
fn with_two_managers_each_clip_goes_by_its_own_palette() {
    // Palettes 5 and 6; interpolator 7, sequence 8, then 9 and 10; managers 11 and 12.
    let mut n = two_doors(&[1, 2]);
    let one = sequence(&mut n, "One", 11, "Door", STILL);
    let two = sequence(&mut n, "Two", 12, "Door", AWAY);
    manager(&mut n, one, 5);
    manager(&mut n, two, 6);
    let b = n.bytes();
    assert_eq!(played(&b, one), [1]);
    assert_eq!(played(&b, two), [2]);
    assert_eq!(
        carried(&b, b"A", b"Still"),
        ["A: can no longer move with Door in a clip or controller"]
    );
}

#[test]
fn managers_that_share_a_palette_each_go_by_it() {
    // Palettes 5 and 6; interpolator 7, sequence 8, then 9 and 10; managers 11 and 12, both with 6.
    let mut n = two_doors(&[1, 2]);
    let one = sequence(&mut n, "One", 11, "Door", AWAY);
    let two = sequence(&mut n, "Two", 12, "Door", AWAY);
    manager(&mut n, one, 6);
    manager(&mut n, two, 6);
    let b = n.bytes();
    assert_eq!((played(&b, one), played(&b, two)), (vec![2], vec![2]));
}

/// As before: with one manager a name is what the first palette of the file says.
#[test]
fn with_one_manager_a_clip_plays_as_before() {
    let mut n = two_doors(&[1, 2]);
    let one = sequence(&mut n, "One", 9, "Door", AWAY);
    manager(&mut n, one, 6);
    assert_eq!(played(&n.bytes(), one), [1]);
}

#[test]
fn a_clip_of_a_sequence_and_a_visibility_controller_carry_too() {
    let mut n = family();
    let [name, node, kind] = ["Open", "M", "NiTransformController"].map(|s| n.string(s));
    let i = n.block("NiTransformInterpolator", encode_transform_interp(&AWAY));
    let w = W::default().i32(name).u32(1).u32(1);
    let w = w.i32(i).i32(-1).u8(0).i32(node).i32(-1);
    let w = w.i32(kind).i32(-1).i32(-1);
    let w = w.f(1.0).i32(-1).u32(0).f(1.0).f(0.0).f(1.0);
    n.block("NiControllerSequence", w.i32(-1).i32(-1).u16(0).0);
    let mut empty = family();
    let vis = scenes::ctrl_body(-1, 0x68, 5, W::default().i32(-1));
    empty.block("NiVisController", vis);
    assert_eq!(carried(&empty.bytes(), b"A", b"N"), Vec::<String>::new());
    // Hidden by its value, with no keys.
    let i = n.block("NiBoolInterpolator", W::default().u8(0).i32(-1).0);
    let vis = scenes::ctrl_body(-1, 0x68, 5, W::default().i32(i));
    n.block("NiVisController", vis);
    assert_eq!(
        carried(&n.bytes(), b"A", b"N"),
        [
            "A: can show and hide with N in a clip or controller",
            "A: can no longer move with M in a clip or controller"
        ]
    );
}

/// bug-254: a held value of 2 is none; without keys such a track plays nothing. One that can't be read counts.
#[test]
fn a_visibility_interpolator_without_a_value_or_keys_is_not_noted() {
    let said_of = |interp: &str, value: u8, data: Option<(&str, Vec<u8>)>| {
        let mut n = family();
        let data = data.map_or(-1, |(kind, body)| n.block(kind, body));
        let i = n.block(interp, W::default().u8(value).i32(data).0);
        let vis = scenes::ctrl_body(-1, 0x68, 5, W::default().i32(i));
        n.block("NiVisController", vis);
        !carried(&n.bytes(), b"A", b"N").is_empty()
    };
    assert!(!said_of("NiBoolTimelineInterpolator", 2, None));
    let said = |value, data| said_of("NiBoolInterpolator", value, data);
    let keys = || ("NiBoolData", W::default().u32(1).u32(5).f(0.0).u8(0).0);
    let none = || ("NiBoolData", W::default().u32(0).0);
    assert!(!said(2, None));
    assert!(!said(2, Some(none())));
    assert!(said(2, Some(keys())));
    let other = ("NiFloatData", W::default().u32(0).0);
    assert!(said(2, Some(other)), "data that is no bool data");
    assert!(said(0, None));
    assert!(said(1, Some(none())));
}

/// Note QG: a place is a distance, so parents one unit apart differ however far from the origin they are.
#[test]
fn a_parent_one_unit_away_differs_far_from_the_origin() {
    let note = |from: f32, x: f32| {
        let mut n = Nif::new(100);
        let [root, was, a, is] = ["Root", "Was", "A", "Is"].map(|s| n.string(s));
        n.block("BSFadeNode", scenes::node(root, &[], &[1, 3]));
        let at = |name, x| list(av(name, [x, 0.0, 0.0], PLAIN, 1.0, -1), &[]);
        n.block(
            "NiNode",
            list(av(was, [from, 0.0, 0.0], PLAIN, 1.0, -1), &[2]),
        );
        n.block("BSTriShape", shape(a, [1.0; 3], -1));
        n.block("NiNode", at(is, x));
        controller(&mut n, 2, AWAY);
        !carried(&n.bytes(), b"A", b"Is").is_empty()
    };
    assert!(!note(100000.0, 100000.0));
    assert!(note(100000.0, 100001.0));
    assert!(note(0.0, 0.001));
}

/// The block's own controller: what it sets reads the parent's place, turn or scale.
#[test]
fn a_clip_of_the_block_is_noted_only_where_the_parents_differ_in_what_it_sets() {
    let turn = [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    // Root (0) > shape "A" (1), "Same" (2), "Off" (3), "Turned" (4), "Big" (5).
    let note = |own: TransformInterp, under: &[u8]| {
        let mut n = Nif::new(100);
        let [root, a, same, off, turned, big] =
            ["Root", "A", "Same", "Off", "Turned", "Big"].map(|s| n.string(s));
        n.block("BSFadeNode", scenes::node(root, &[], &[1, 2, 3, 4, 5]));
        n.block("BSTriShape", shape(a, [1.0; 3], -1));
        n.block("NiNode", scenes::node(same, &[], &[]));
        n.block(
            "NiNode",
            list(av(off, [0.0, 0.0, 9.0], PLAIN, 1.0, -1), &[]),
        );
        n.block("NiNode", list(av(turned, [0.0; 3], turn, 1.0, -1), &[]));
        n.block("NiNode", list(av(big, [0.0; 3], PLAIN, 2.0, -1), &[]));
        controller(&mut n, 1, own);
        !carried(&n.bytes(), b"A", under).is_empty()
    };
    let scale = TransformInterp {
        scale: 1.0,
        ..STILL
    };
    let rotation = TransformInterp {
        rotation: [1.0, 0.0, 0.0, 0.0],
        ..STILL
    };
    // Which of Same, Off, Turned, Big get the note.
    let said = |own| [&b"Same"[..], b"Off", b"Turned", b"Big"].map(|u| note(own, u));
    assert_eq!(said(scale), [false, false, false, true]);
    assert_eq!(said(rotation), [false, false, true, false]);
    assert_eq!(said(AWAY), [false, true, true, true]);
}
