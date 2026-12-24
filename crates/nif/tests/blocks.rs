//! Blocks removed and copied (Note KC).
mod builder;
use builder::{scenes, Nif, W};
use nif::blocks::{copy, remove, Changed, Note, Refused};
use nif::header::Header;
use nif::model::read_model;
use nif::schema::links;

fn header(b: &[u8]) -> Header {
    Header::parse(b).unwrap()
}

fn kinds(b: &[u8]) -> Vec<String> {
    let h = header(b);
    (0..h.sizes.len())
        .map(|i| nif::text::lossy(h.kind(i)))
        .collect()
}

fn body(b: &[u8], i: usize) -> Vec<u8> {
    let h = header(b);
    b[h.offsets[i]..h.offsets[i] + h.sizes[i] as usize].to_vec()
}

/// `(path, target)` of every ref of a block.
fn refs(b: &[u8], i: usize) -> Vec<(String, i32)> {
    let l = links(&header(b), b, i).unwrap();
    l.refs.into_iter().map(|r| (r.path, r.to)).collect()
}

fn to(b: &[u8], i: usize, path: &str) -> i32 {
    let r = refs(b, i);
    r.iter()
        .find(|r| r.0 == path)
        .unwrap_or_else(|| panic!("{path} in {r:?}"))
        .1
}

/// The model and the table both read all of it.
fn sound(c: &Changed) {
    let m = read_model(&c.bytes).unwrap();
    assert_eq!(m.problems, Vec::<String>::new());
    for i in 0..header(&c.bytes).sizes.len() {
        links(&header(&c.bytes), &c.bytes, i).unwrap();
    }
}

fn removed(b: &[u8], block: u32) -> Changed {
    let c = remove(b, block).unwrap();
    sound(&c);
    c
}

fn numbers(c: &[(u32, String)]) -> Vec<u32> {
    c.iter().map(|x| x.0).collect()
}

#[test]
fn a_shape_goes_with_what_only_it_used() {
    for bsver in [83, 100] {
        let b = scenes::two(bsver);
        let c = removed(&b, 1);
        assert_eq!(numbers(&c.removed), [1, 3, 5]);
        let shape = kinds(&b)[1].clone();
        let left = [
            "NiNode",
            &shape,
            "BSLightingShaderProperty",
            "BSShaderTextureSet",
            "NiAlphaProperty",
        ];
        assert_eq!(kinds(&c.bytes), left);
        assert_eq!(
            (
                to(&c.bytes, 0, "Children[0]"),
                to(&c.bytes, 0, "Children[1]")
            ),
            (-1, 1)
        );
        assert_eq!(
            (
                to(&c.bytes, 1, "Shader Property"),
                to(&c.bytes, 1, "Alpha Property")
            ),
            (2, 4)
        );
        assert_eq!(body(&c.bytes, 3), body(&b, 6), "B's texture set");
        assert_eq!(header(&c.bytes).strings, header(&b).strings);
        // A plugin's alternate textures name B by its index.
        let shape = "B".into();
        assert_eq!(
            c.notes,
            [Note::Index3d {
                shape,
                was: 1,
                now: 0
            }]
        );
        assert_eq!(removed(&b, 2).notes, []);
    }
}

/// A shape (0) whose shader (1) has `n` controllers in a chain (2…).
fn chain(n: i32) -> Vec<u8> {
    let mut f = Nif::new(100);
    f.block("BSTriShape", scenes::bstri(1, -1));
    f.block("BSLightingShaderProperty", scenes::lsp_body(0, &[], 2, &[]));
    for i in 0..n {
        let next = if i + 1 < n { i + 3 } else { -1 };
        let tail = W::default().i32(-1).u32(9 + i as u32);
        let ctrl = scenes::ctrl_body(next, 0x48, 1, tail);
        f.block("BSLightingShaderPropertyFloatController", ctrl);
    }
    f.bytes()
}

#[test]
fn the_controllers_behind_a_removed_one_stay() {
    let b = chain(3);
    for (gone, left) in [(2, [10, 11]), (3, [9, 11]), (4, [9, 10])] {
        let c = removed(&b, gone);
        assert_eq!(numbers(&c.removed), [gone]);
        assert_eq!(to(&c.bytes, 1, "Controller"), 2);
        let next = [2, 3].map(|i| to(&c.bytes, i, "Next Controller"));
        assert_eq!(next, [3, -1], "{gone}");
        // The variable is the last field.
        let vars = [2, 3].map(|i| body(&c.bytes, i)[30..].to_vec());
        assert_eq!(vars, left.map(|v: u32| v.to_le_bytes().to_vec()), "{gone}");
    }
    let c = removed(&chain(1), 2);
    assert_eq!(to(&c.bytes, 1, "Controller"), -1);
    // One whose next is itself is the last one.
    let mut b = chain(1);
    let at = header(&b).offsets[2];
    b[at..at + 4].copy_from_slice(&2i32.to_le_bytes());
    let c = remove(&b, 2).unwrap();
    assert_eq!(to(&c.bytes, 1, "Controller"), -1);
}

/// The next controller goes to the place of a controller, not into a list of children that named one by mistake.
#[test]
fn a_controller_in_a_wrong_place_leaves_nothing_there() {
    let mut n = Nif::new(100);
    n.block("NiNode", scenes::node(-1, &[], &[1]));
    for next in [2, -1] {
        let tail = W::default().i32(-1).u32(9);
        let ctrl = scenes::ctrl_body(next, 0x48, 0, tail);
        n.block("BSLightingShaderPropertyFloatController", ctrl);
    }
    let c = remove(&n.bytes(), 1).unwrap();
    assert_eq!(numbers(&c.removed), [1, 2]);
    assert_eq!(to(&c.bytes, 0, "Children[0]"), -1);
    // Also when the next one stays, because the node has the chain as well.
    let mut b = n.bytes();
    let at = header(&b).offsets[0] + 8;
    b[at..at + 4].copy_from_slice(&1i32.to_le_bytes());
    let c = remove(&b, 1).unwrap();
    assert_eq!(numbers(&c.removed), [1]);
    assert_eq!(to(&c.bytes, 0, "Controller"), 1);
    assert_eq!(to(&c.bytes, 0, "Children[0]"), -1);
}

fn still(b: &[u8], block: u32) -> (u32, String) {
    match remove(b, block).unwrap_err() {
        Refused::StillUsed { by, field, .. } => (by, field),
        e => panic!("{e:?}"),
    }
}

#[test]
fn what_another_block_needs_is_refused() {
    // The palette (4) names the shape (5).
    let clip = scenes::managed_clip();
    let palette = |f: &str| f.starts_with("Objs[0]");
    let (by, field) = still(&clip, 5);
    assert!(by == 4 && palette(&field), "{by} {field}");
    // A controller that a sequence drives, and the texture set of a shader that stays.
    let (by, field) = still(&clip, 7);
    assert!(
        by == 2 && field.starts_with("Controlled Blocks[0]"),
        "{by} {field}"
    );
    assert_eq!(still(&scenes::two(100), 5), (3, "Texture Set".into()));
    // A bone, and the skin of a shape that stays.
    let s = skinned(&["Bone"], "Bone");
    assert_eq!(still(&s, 1), (3, "Bones[0]".into()));
    assert_eq!(still(&s, 3), (2, "Skin".into()));
    // With the shape the skin goes.
    assert_eq!(numbers(&removed(&s, 2).removed), [2, 3, 4]);
}

/// Root (0), a node `bone` (1), a shape "Skin" (2) with an instance (3) over it and data (4); then nodes `more`.
fn skinned(more: &[&str], bone: &str) -> Vec<u8> {
    let mut n = Nif::new(100);
    let (r, b, s) = (n.string("Root"), n.string(bone), n.string("Skin"));
    let kids: Vec<i32> = [1, 2]
        .into_iter()
        .chain((0..more.len() as i32).map(|i| 5 + i))
        .collect();
    n.block("NiNode", scenes::node(r, &[], &kids));
    n.block("NiNode", scenes::node(b, &[], &[]));
    let mut shape = scenes::bstri_named(s, -1, -1);
    // The skin is the first ref after the bounding sphere.
    let at = scenes::avobj(scenes::net(s)).0.len() + 16;
    shape[at..at + 4].copy_from_slice(&3i32.to_le_bytes());
    n.block("BSTriShape", shape);
    // data, partition, skeleton root, bones
    n.block(
        "NiSkinInstance",
        W::default().i32(4).i32(-1).i32(0).u32(1).i32(1).0,
    );
    // the skin's transform, no bones, no weights
    let identity = [
        1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0,
    ];
    n.block("NiSkinData", W::default().fs(&identity).u32(0).u8(0).0);
    for m in more {
        let m = n.string(m);
        n.block("NiNode", scenes::node(m, &[], &[]));
    }
    n.bytes()
}

#[test]
fn a_file_that_can_not_be_changed_safely_is_refused() {
    let b = scenes::two(100);
    assert_eq!(remove(&b, 0).unwrap_err(), Refused::Root(0));
    assert_eq!(remove(&b, 8).unwrap_err(), Refused::NoBlock(8));
    assert!(matches!(remove(b"no nif", 0).unwrap_err(), Refused::Nif(_)));
    let mut n = Nif::new(100);
    n.block("NiNode", scenes::node(-1, &[], &[1]));
    n.block("BSTriShape", scenes::bstri(-1, -1));
    n.block("SomethingElse", vec![1, 0, 0, 0]);
    let e = remove(&n.bytes(), 1).unwrap_err();
    assert!(
        matches!(
            e,
            Refused::RawBlock {
                into: false,
                block: 2,
                ..
            }
        ),
        "{e:?}"
    );
}

#[test]
fn an_extra_data_entry_is_taken_out() {
    let mut n = Nif::new(100);
    let (r, x) = (n.string("Root"), n.string("BSX"));
    n.block("NiNode", scenes::node(r, &[1, 2, -1], &[3]));
    n.block("BSXFlags", W::default().i32(x).u32(1).0);
    n.block("BSXFlags", W::default().i32(x).u32(2).0);
    n.block("BSTriShape", scenes::bstri(-1, -1));
    let b = n.bytes();
    let c = removed(&b, 1);
    let list: Vec<i32> = refs(&c.bytes, 0)
        .into_iter()
        .filter(|r| r.0.starts_with("Extra"))
        .map(|r| r.1)
        .collect();
    assert_eq!(list, [1, -1]);
    assert_eq!(to(&c.bytes, 0, "Children[0]"), 2);
    assert_eq!(body(&c.bytes, 1), body(&b, 2));
}

/// What nothing reached before is left as it was, with what it uses.
#[test]
fn blocks_nothing_reaches_stay() {
    // Root (0) -> A (1) -> shader (2); an orphan B (3) with the same shader and an own alpha (4).
    let mut n = Nif::new(100);
    let (r, a, b) = (n.string("Root"), n.string("A"), n.string("B"));
    n.block("NiNode", scenes::node(r, &[], &[1]));
    n.block("BSTriShape", scenes::bstri_named(a, 2, -1));
    n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    n.block("BSTriShape", scenes::bstri_named(b, 2, 4));
    n.block("NiAlphaProperty", scenes::net(-1).u16(0xED).u8(128).0);
    let c = removed(&n.bytes(), 1);
    assert_eq!(numbers(&c.removed), [1]);
    let (shader, alpha) = ("Shader Property", "Alpha Property");
    assert_eq!((to(&c.bytes, 2, shader), to(&c.bytes, 2, alpha)), (1, 3));
    // A second root keeps what it reaches.
    n.roots = vec![0, 3];
    let c = removed(&n.bytes(), 1);
    assert_eq!(numbers(&c.removed), [1]);
    let roots = header(&c.bytes).roots(&c.bytes).unwrap();
    assert_eq!(roots, [0, 2]);
}

fn copied(from: &[u8], block: u32, into: &[u8], under: &str) -> Changed {
    let c = copy(from, block, into, under.as_bytes()).unwrap();
    sound(&c);
    c
}

#[test]
fn a_shape_is_copied_with_all_it_uses() {
    for bsver in [83, 100] {
        let (a, b) = (scenes::two(bsver), scenes::two(bsver));
        let c = copied(&a, 2, &b, "Root");
        assert_eq!(numbers(&c.added), [8, 9, 10, 11]);
        let want = [
            &kinds(&b)[..],
            &[
                "",
                "BSLightingShaderProperty",
                "BSShaderTextureSet",
                "NiAlphaProperty",
            ]
            .map(String::from),
        ];
        let mut want = want.concat();
        want[8] = kinds(&a)[2].clone();
        assert_eq!(kinds(&c.bytes), want);
        assert_eq!(to(&c.bytes, 0, "Children[2]"), 8);
        let shape = ["Shader Property", "Alpha Property"].map(|f| to(&c.bytes, 8, f));
        assert_eq!(shape, [9, 11]);
        assert_eq!(to(&c.bytes, 9, "Texture Set"), 10);
        assert_eq!(body(&c.bytes, 10), body(&a, 6));
        for i in 1..8 {
            assert_eq!(body(&c.bytes, i), body(&b, i), "{i}");
        }
        assert_eq!(c.notes, [Note::NameTwice("B".into())]);
        // And away again.
        let back = removed(&c.bytes, 8);
        assert_eq!(to(&back.bytes, 0, "Children[2]"), -1);
        for i in 1..8 {
            assert_eq!(body(&back.bytes, i), body(&b, i), "{i}");
        }
    }
}

#[test]
fn strings_go_by_their_text() {
    let mut n = Nif::new(100);
    let (x, r) = (n.string("Only in this file"), n.string("Root"));
    n.block("NiNode", scenes::node(r, &[], &[1, 2]));
    n.block("BSTriShape", scenes::bstri_named(x, -1, -1));
    n.block("BSTriShape", scenes::bstri_named(-1, -1, -1));
    let a = n.bytes();
    let b = scenes::two(100);
    let c = copied(&a, 1, &b, "Root");
    let m = read_model(&c.bytes).unwrap();
    assert_eq!(
        m.shape(8).unwrap().name.as_deref(),
        Some("Only in this file")
    );
    let c = copied(&a, 2, &b, "Root");
    assert_eq!(read_model(&c.bytes).unwrap().shape(8).unwrap().name, None);
    assert_eq!(header(&c.bytes).strings, header(&b).strings);
}

#[test]
fn a_controller_inside_follows_the_copy() {
    let mut n = Nif::new(100);
    let r = n.string("Root");
    n.block("NiNode", scenes::node(r, &[], &[]));
    let b = n.bytes();
    let c = copied(&chain(2), 0, &b, "Root");
    assert_eq!(numbers(&c.added), [1, 2, 3, 4]);
    assert_eq!([3, 4].map(|i| to(&c.bytes, i, "Target")), [2, 2]);
    assert_eq!(to(&c.bytes, 3, "Next Controller"), 4);
}

fn target(e: Refused) -> (String, String, usize) {
    match e {
        Refused::Target { path, name, found } => (path, name, found),
        e => panic!("{e:?}"),
    }
}

#[test]
fn a_skin_finds_its_bones_by_name() {
    let a = skinned(&[], "Hand");
    let b = skinned(&["Hand"], "Foot");
    let c = copied(&a, 2, &b, "Root");
    // The bone is B's node 5, the skeleton root B's root.
    assert_eq!(
        (
            to(&c.bytes, 7, "Bones[0]"),
            to(&c.bytes, 7, "Skeleton Root")
        ),
        (5, 0)
    );
    let e = |b: &[u8]| target(copy(&a, 2, b, b"Root").unwrap_err());
    let hand = |n| ("Bones[0]".to_string(), "Hand".to_string(), n);
    assert_eq!(e(&skinned(&[], "Foot")), hand(0));
    assert_eq!(e(&skinned(&["Hand", "Hand"], "Foot")), hand(2));
    // A shape of that name is no bone.
    let mut n = Nif::new(100);
    let (r, h) = (n.string("Root"), n.string("Hand"));
    n.block("NiNode", scenes::node(r, &[], &[1]));
    n.block("BSTriShape", scenes::bstri_named(h, -1, -1));
    assert_eq!(e(&n.bytes()), hand(0));
}

/// A root that is a shape is no skeleton root, and a file may list no root.
#[test]
fn an_odd_root_is_no_panic() {
    let a = skinned(&[], "Hand");
    let mut n = Nif::new(100);
    let (s, r, h) = (n.string("S"), n.string("Top"), n.string("Hand"));
    n.block("BSTriShape", scenes::bstri_named(s, -1, -1));
    n.block("NiNode", scenes::node(r, &[], &[2]));
    n.block("NiNode", scenes::node(h, &[], &[]));
    for roots in [vec![0], vec![], vec![-1]] {
        n.roots = roots;
        let e = target(copy(&a, 2, &n.bytes(), b"Top").unwrap_err());
        assert_eq!((e.0.as_str(), e.2), ("Skeleton Root", 0));
    }
}

#[test]
fn extra_data_goes_into_its_own_list() {
    let b = scenes::root_extras();
    let c = copied(&b, 0, &b, "Root");
    let root = 7;
    assert_eq!(to(&c.bytes, root, "Extra Data List[8]"), 8);
    assert_eq!(body(&c.bytes, 8), body(&b, 0));
}

#[test]
fn the_place_is_a_node_by_name_or_number() {
    let mut n = Nif::new(100);
    let (r, i, s) = (n.string("Root"), n.string("Inner"), n.string("S"));
    n.block("NiNode", scenes::node(r, &[], &[1, 2, 3]));
    n.block("NiNode", scenes::node(i, &[], &[]));
    n.block("BSTriShape", scenes::bstri_named(s, -1, -1));
    n.block("NiNode", scenes::node(s, &[], &[]));
    let b = n.bytes();
    let a = scenes::two(100);
    // Under a node before S, so S gets another index.
    let c = copied(&a, 1, &b, "Inner");
    assert_eq!(to(&c.bytes, 1, "Children[0]"), 4);
    let shape = "S".into();
    assert_eq!(
        c.notes,
        [Note::Index3d {
            shape,
            was: 0,
            now: 1
        }]
    );
    assert_eq!(copied(&a, 1, &b, "#1").bytes, c.bytes);
    // The node of that name, not the shape.
    assert_eq!(to(&copied(&a, 1, &b, "S").bytes, 3, "Children[0]"), 4);
    for bad in ["Nowhere", "#2", "#4", "#x", ""] {
        let e = copy(&a, 1, &b, bad.as_bytes()).unwrap_err();
        assert_eq!(e, Refused::Under(bad.into()));
    }
    n.block("NiNode", scenes::node(i, &[], &[]));
    let e = copy(&a, 1, &n.bytes(), b"Inner").unwrap_err();
    assert_eq!(target(e).2, 2);
}

#[test]
fn what_can_not_be_copied_is_refused() {
    let (le, se) = (scenes::two(83), scenes::two(100));
    let e = |r: Result<Changed, Refused>| r.unwrap_err();
    assert_eq!(e(copy(&le, 1, &se, b"Root")), Refused::Versions);
    assert_eq!(
        e(copy(&se, 3, &se, b"Root")),
        Refused::Kind("BSLightingShaderProperty".into())
    );
    assert_eq!(e(copy(&se, 8, &se, b"Root")), Refused::NoBlock(8));
    let mut n = Nif::new(100);
    let r = n.string("Root");
    n.block("NiNode", scenes::node(r, &[], &[]));
    n.block("SomethingElse", vec![]);
    let raw = n.bytes();
    assert!(matches!(
        e(copy(&raw, 0, &se, b"Root")),
        Refused::RawBlock { into: false, .. }
    ));
    assert!(matches!(
        e(copy(&se, 1, &raw, b"Root")),
        Refused::RawBlock { into: true, .. }
    ));
}

/// Two nodes that are each other's child: no end otherwise.
#[test]
fn a_loop_of_refs_ends() {
    let mut n = Nif::new(100);
    let (r, x, y) = (n.string("Root"), n.string("X"), n.string("Y"));
    n.block("NiNode", scenes::node(r, &[], &[1]));
    n.block("NiNode", scenes::node(x, &[], &[2]));
    n.block("NiNode", scenes::node(y, &[], &[1]));
    let b = n.bytes();
    assert_eq!(
        numbers(&copy(&b, 1, &scenes::two(100), b"Root").unwrap().added),
        [8, 9]
    );
    assert_eq!(numbers(&remove(&b, 1).unwrap().removed), [1, 2]);
}

/// A `kind` block of zeros with no refs but `set`, and `list` refs in the array behind the count `count`.
fn blank(kind: &str, set: &[(&str, i32)], list: Option<(&str, i32)>) -> Vec<u8> {
    let one = |body: Vec<u8>| {
        let mut n = Nif::new(100);
        n.block(kind, body);
        n.bytes()
    };
    let fits = |n: &usize| {
        let b = one(vec![0; *n]);
        links(&header(&b), &b, 0).is_ok()
    };
    let mut d = vec![0; (0..2000).find(fits).unwrap()];
    if let Some((count, to)) = list {
        let b = one(d.clone());
        let v = nif::schema::read(&header(&b), &b, 0, 0).unwrap();
        let at = v.iter().find(|n| n.name == count).unwrap().at;
        d[at..at + 4].copy_from_slice(&1u32.to_le_bytes());
        d.splice(at + 4..at + 4, to.to_le_bytes());
        // The new ref is past the end of a file of one block.
        let b = one([&d[..at + 4], &[0; 4], &d[at + 8..]].concat());
        for r in links(&header(&b), &b, 0).unwrap().refs {
            if r.at != at + 4 {
                d[r.at..r.at + 4].copy_from_slice(&(-1i32).to_le_bytes());
            }
        }
        return d;
    }
    let b = one(d.clone());
    for r in links(&header(&b), &b, 0).unwrap().refs {
        let to = set.iter().find(|s| s.0 == r.path).map_or(-1, |s| s.1);
        d[r.at..r.at + 4].copy_from_slice(&to.to_le_bytes());
    }
    d
}

/// Root (0) with "Door" (1) and "Wall" (2). Door has a collision (3) with a body (4), which is tied (5) to the body
/// (7) of Wall's collision (6).
fn tied() -> Vec<u8> {
    let mut n = Nif::new(100);
    let names = ["Root", "Door", "Wall"].map(|s| n.string(s));
    n.block("NiNode", scenes::node(names[0], &[], &[1, 2]));
    for (name, collision) in [(names[1], 3), (names[2], 6)] {
        let mut d = scenes::node(name, &[], &[]);
        // The collision is the last field before the counts of the two lists.
        let at = d.len() - 12;
        d[at..at + 4].copy_from_slice(&i32::to_le_bytes(collision));
        n.block("NiNode", d);
    }
    let ends = [
        ("Constraint Info.Entity A", 4),
        ("Constraint Info.Entity B", 7),
    ];
    n.block(
        "bhkCollisionObject",
        blank("bhkCollisionObject", &[("Target", 1), ("Body", 4)], None),
    );
    n.block(
        "bhkRigidBody",
        blank("bhkRigidBody", &[], Some(("Num Constraints", 5))),
    );
    let tie = blank("bhkBallAndSocketConstraint", &ends, None);
    n.block("bhkBallAndSocketConstraint", tie);
    n.block(
        "bhkCollisionObject",
        blank("bhkCollisionObject", &[("Target", 2), ("Body", 7)], None),
    );
    n.block("bhkRigidBody", blank("bhkRigidBody", &[], None));
    n.bytes()
}

#[test]
fn a_body_tied_to_another_is_not_copied_without_it() {
    let a = tied();
    let ends = [
        ("Constraint Info.Entity A", 4),
        ("Constraint Info.Entity B", 7),
    ];
    for (path, at) in ends {
        assert_eq!(to(&a, 5, path), at);
    }
    let e = target(copy(&a, 1, &scenes::two(100), b"Root").unwrap_err());
    assert_eq!(e, ("Constraint Info.Entity B".into(), String::new(), 0));
    // With both of them it goes, and so does the one that nothing is tied to from inside.
    copied(&a, 0, &scenes::two(100), "Root");
    let c = copied(&a, 2, &scenes::two(100), "Root");
    assert_eq!(to(&c.bytes, 9, "Target"), 8);
    assert_eq!(still(&a, 6), (5, "Constraint Info.Entity B".into()));
}

/// A controller, a collision or a particle modifier works on the block that has it. Another block of that name in the
/// other file doesn't have it.
#[test]
fn what_works_on_a_block_is_not_copied_without_it() {
    // Root (0) -> "Door" (1) with a collision (2) that says it is Root's.
    let mut n = Nif::new(100);
    let (r, d) = (n.string("Root"), n.string("Door"));
    n.block("NiNode", scenes::node(r, &[], &[1]));
    let mut door = scenes::node(d, &[], &[]);
    let at = door.len() - 12;
    door[at..at + 4].copy_from_slice(&2i32.to_le_bytes());
    n.block("NiNode", door);
    n.block(
        "bhkCollisionObject",
        blank("bhkCollisionObject", &[("Target", 0)], None),
    );
    let a = n.bytes();
    let e = copy(&a, 1, &scenes::two(100), b"Root").unwrap_err();
    let kind = "bhkCollisionObject".to_string();
    assert_eq!(
        e,
        Refused::Outside {
            block: 2,
            kind,
            target: 0
        }
    );

    // "Mgr" (1) has a manager (3) whose sequence (4) drives the controller (5) of "Door" (2).
    let mut n = Nif::new(100);
    let (r, m, d) = (n.string("Root"), n.string("Mgr"), n.string("Door"));
    n.block("NiNode", scenes::node(r, &[], &[1, 2]));
    for (name, ctrl) in [(m, 3), (d, 5)] {
        let mut b = scenes::node(name, &[], &[]);
        b[8..12].copy_from_slice(&i32::to_le_bytes(ctrl));
        n.block("NiNode", b);
    }
    let tail = W::default().u8(0).u32(1).i32(4).i32(-1);
    n.block("NiControllerManager", scenes::ctrl_body(-1, 0x48, 1, tail));
    let w = W::default().i32(-1).u32(1).u32(0).i32(-1).i32(5).u8(0);
    let w = w.i32(-1).i32(-1).i32(-1).i32(-1).i32(-1);
    let w = w
        .f(1.0)
        .i32(-1)
        .u32(0)
        .fs(&[1.0, 0.0, 1.0])
        .i32(3)
        .i32(-1)
        .u16(0);
    n.block("NiControllerSequence", w.0);
    let tail = W::default().i32(-1);
    n.block(
        "NiTransformController",
        scenes::ctrl_body(-1, 0x48, 2, tail),
    );
    let a = n.bytes();
    // The other file has a "Door" of its own.
    let e = copy(&a, 1, &tied(), b"Root").unwrap_err();
    let kind = "NiTransformController".to_string();
    assert_eq!(
        e,
        Refused::Outside {
            block: 5,
            kind,
            target: 2
        }
    );
    assert_eq!(numbers(&copied(&a, 0, &tied(), "Root").added).len(), 6);
}
