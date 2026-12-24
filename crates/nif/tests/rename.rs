//! Shapes and nodes renamed with what names them (Note KD).
mod builder;
use builder::{scenes, Nif, W};
use nif::blocks::Refused;
use nif::header::Header;
use nif::rename::{rename, NameNote, NameRefused, Renamed};

/// Every place of a file that holds a text, with the text.
fn texts(b: &[u8]) -> Vec<(u32, String, String)> {
    let h = Header::parse(b).unwrap();
    let mut out = vec![];
    for i in 0..h.sizes.len() {
        let v = nif::schema::read(&h, b, i, usize::MAX).unwrap();
        let mut todo: Vec<(String, &nif::schema::Node)> =
            v.iter().map(|n| (n.name.to_string(), n)).collect();
        while let Some((path, n)) = todo.pop() {
            use nif::schema::Value::*;
            match &n.value {
                Struct(_) if n.ty == "SizedString" => {
                    out.push((i as u32, path, nif::schema::text(&h.strings, n).unwrap()));
                }
                Struct(v) => todo.extend(v.iter().map(|n| (format!("{path}.{}", n.name), n))),
                Array { items, .. } => {
                    let v = items.iter().enumerate();
                    todo.extend(v.map(|(k, n)| (format!("{path}[{k}]"), n)));
                }
                Str(_) => {
                    let t = nif::schema::text(&h.strings, n);
                    out.push((i as u32, path, t.unwrap_or("-".into())));
                }
                _ => {}
            }
        }
    }
    out.sort();
    out
}

/// The places that hold another text than before, `block path`.
fn changed(a: &[u8], r: &Renamed) -> Vec<String> {
    let (a, b) = (texts(a), texts(&r.bytes));
    assert_eq!(a.len(), b.len());
    let v = a.iter().zip(&b).filter(|(a, b)| a != b);
    v.map(|(a, _)| format!("{} {}", a.0, a.1)).collect()
}

/// Root (0) with shape "Door" (1), node "Other" (2) and what `more` adds; two sequences (3, 4), a palette (5), a bone
/// LOD list (6) and a look-at interpolator (7).
fn door(other: &str) -> Nif {
    let mut n = Nif::new(100);
    let (r, d, o) = (n.string("Root"), n.string("Door"), n.string(other));
    let open = n.string("Open");
    n.block("NiNode", scenes::node(r, &[], &[1, 2]));
    n.block("BSTriShape", scenes::bstri_named(d, -1, -1));
    n.block("NiNode", scenes::node(o, &[], &[]));
    for (name, nodes) in [(open, [d, r]), (d, [o, d])] {
        let mut w = W::default().i32(name).u32(2).u32(0);
        for node in nodes {
            w = w
                .i32(-1)
                .i32(-1)
                .u8(0)
                .i32(node)
                .i32(-1)
                .i32(-1)
                .i32(-1)
                .i32(-1);
        }
        let w = w
            .f(1.0)
            .i32(-1)
            .u32(0)
            .fs(&[1.0, 0.0, 1.0])
            .i32(-1)
            .i32(r)
            .u16(0);
        n.block("NiControllerSequence", w.0);
    }
    let w = W::default()
        .i32(0)
        .u32(3)
        .sized("Door")
        .i32(1)
        .sized("Other")
        .i32(2)
        .sized("Door")
        .i32(2);
    n.block("NiDefaultAVObjectPalette", w.0);
    let w = W::default().i32(-1).u32(2).u32(100).i32(d).u32(200).i32(r);
    n.block("BSBoneLODExtraData", w.0);
    // Its pointer says which one is meant.
    let look = scenes::blank("NiLookAtInterpolator", &[("Look At", 1)], None);
    let mut look = look;
    look[6..10].copy_from_slice(&d.to_le_bytes());
    n.block("NiLookAtInterpolator", look);
    n
}

#[test]
fn what_names_the_block_gets_the_new_name() {
    let b = door("Other").bytes();
    let r = rename(&b, &[1], "Gate").unwrap();
    let want = [
        "1 Name",
        "3 Controlled Blocks[0].Node Name",
        "4 Controlled Blocks[1].Node Name",
        // The third entry has the name for another block.
        "5 Objs[0].Name",
        "6 BoneLOD Info[0].Bone Name",
        "7 Look At Name",
    ];
    assert_eq!(changed(&b, &r), want);
    assert!(texts(&r.bytes).iter().filter(|t| t.2 == "Gate").count() == 6);
    // A sequence called Door is no shape.
    assert!(texts(&r.bytes).contains(&(4, "Name".into(), "Door".into())));
    assert_eq!(r.notes, []);
    let (old, new) = (Header::parse(&b).unwrap(), Header::parse(&r.bytes).unwrap());
    assert_eq!(new.strings[..old.strings.len()], old.strings[..]);
    assert_eq!(new.strings.len(), old.strings.len() + 1);
    // And back.
    let back = rename(&r.bytes, &[1], "Door").unwrap();
    assert_eq!(texts(&back.bytes), texts(&b));
}

#[test]
fn the_root_of_a_sequence_is_named_too() {
    let b = door("Other").bytes();
    let r = rename(&b, &[0], "Top").unwrap();
    let want = [
        "0 Name",
        "3 Accum Root Name",
        "3 Controlled Blocks[1].Node Name",
        "4 Accum Root Name",
        "6 BoneLOD Info[1].Bone Name",
    ];
    assert_eq!(changed(&b, &r), want);
}

#[test]
fn a_name_two_blocks_have_is_only_changed_for_both() {
    let b = door("Door").bytes();
    match rename(&b, &[1], "Gate").unwrap_err() {
        NameRefused::Shared { by: 3, field, name } => {
            assert_eq!(
                (&*field, &*name),
                ("Controlled Blocks[0].Node Name", "Door")
            );
        }
        e => panic!("{e:?}"),
    }
    let r = rename(&b, &[1, 2], "Gate").unwrap();
    assert_eq!(r.notes, [NameNote::Twice("Gate".into())]);
    assert!(texts(&r.bytes)
        .iter()
        .all(|t| t.2 != "Door" || (t.0, &*t.1) == (4, "Name")));
    // Nothing goes by the name: no reason to refuse.
    let mut n = Nif::new(100);
    let (r, d) = (n.string("Root"), n.string("Door"));
    n.block("NiNode", scenes::node(r, &[], &[1, 2]));
    n.block("BSTriShape", scenes::bstri_named(d, -1, -1));
    n.block("NiNode", scenes::node(d, &[], &[]));
    let b = n.bytes();
    let r = rename(&b, &[1], "Gate").unwrap();
    assert_eq!(changed(&b, &r), ["1 Name"]);
}

#[test]
fn a_look_at_without_a_pointer_goes_by_the_name() {
    let mut n = Nif::new(100);
    let d = n.string("Door");
    n.block("NiNode", scenes::node(d, &[], &[1]));
    n.block("NiNode", scenes::node(d, &[], &[]));
    let mut look = scenes::blank("NiLookAtInterpolator", &[], None);
    look[6..10].copy_from_slice(&d.to_le_bytes());
    n.block("NiLookAtInterpolator", look);
    let b = n.bytes();
    assert!(matches!(
        rename(&b, &[1], "x"),
        Err(NameRefused::Shared { by: 2, .. })
    ));
    let r = rename(&b, &[0, 1], "x").unwrap();
    assert_eq!(changed(&b, &r), ["0 Name", "1 Name", "2 Look At Name"]);
}

#[test]
fn notes_say_what_may_not_follow() {
    // Root (0), "Hand" (1), a shape (2) with a skin (3) and its data (4), and extra data.
    let mut n = Nif::new(100);
    let (r, h, s, x) = (
        n.string("Root"),
        n.string("Hand"),
        n.string("S"),
        n.string("Prn"),
    );
    let hdt = n.string("SKSE\\Plugins\\hdt.XML");
    let prn = n.string("the Hand bone");
    let plain = n.string("nothing");
    n.block("NiNode", scenes::node(r, &[5, 6, 7, 8], &[1, 2]));
    n.block("NiNode", scenes::node(h, &[], &[]));
    let mut shape = scenes::bstri_named(s, -1, -1);
    let at = scenes::avobj(scenes::net(s)).0.len() + 16;
    shape[at..at + 4].copy_from_slice(&3i32.to_le_bytes());
    n.block("BSTriShape", shape);
    n.block(
        "NiSkinInstance",
        W::default().i32(4).i32(-1).i32(0).u32(1).i32(1).0,
    );
    n.block("NiSkinData", W::default().fs(&[0.0; 13]).u32(0).u8(0).0);
    for text in [hdt, prn, plain] {
        n.block("NiStringExtraData", W::default().i32(x).i32(text).0);
    }
    let graph = n.string("actors\\x.hkx");
    n.block(
        "BSBehaviorGraphExtraData",
        W::default().i32(x).i32(graph).u8(0).0,
    );
    let b = n.bytes();
    let outside = |t: &str| NameNote::Outside(t.into());
    let bone = |name: &str| NameNote::Bone {
        name: name.into(),
        skin: 3,
    };
    let (xml, hkx) = (outside("SKSE\\Plugins\\hdt.XML"), outside("actors\\x.hkx"));
    let hand = rename(&b, &[1], "Paw").unwrap().notes;
    assert_eq!(
        hand,
        [
            bone("Hand"),
            xml.clone(),
            outside("the Hand bone"),
            hkx.clone()
        ]
    );
    // The skeleton root counts, a shape is no bone.
    assert_eq!(
        rename(&b, &[0], "Top").unwrap().notes,
        [bone("Root"), xml.clone(), hkx.clone()]
    );
    assert_eq!(
        rename(&b, &[2], "Hand").unwrap().notes,
        [NameNote::Twice("Hand".into()), xml, hkx]
    );
}

#[test]
fn a_block_without_a_name_passes_nothing_on() {
    let mut n = Nif::new(100);
    n.string("x");
    n.block("NiNode", scenes::node(-1, &[], &[]));
    let mut w = W::default().i32(-1).u32(1).u32(0);
    w = w
        .i32(-1)
        .i32(-1)
        .u8(0)
        .i32(-1)
        .i32(-1)
        .i32(-1)
        .i32(-1)
        .i32(-1);
    let w = w
        .f(1.0)
        .i32(-1)
        .u32(0)
        .fs(&[1.0, 0.0, 1.0])
        .i32(-1)
        .i32(-1)
        .u16(0);
    n.block("NiControllerSequence", w.0);
    let b = n.bytes();
    let r = rename(&b, &[0], "New").unwrap();
    assert_eq!(changed(&b, &r), ["0 Name"]);
    // The name it has already changes nothing.
    assert!(
        rename(&r.bytes, &[0], "New").unwrap()
            == Renamed {
                bytes: r.bytes.clone(),
                notes: vec![]
            }
    );
}

#[test]
fn what_can_not_be_renamed_is_refused() {
    let b = door("Other").bytes();
    assert_eq!(rename(&b, &[1], "").unwrap_err(), NameRefused::Empty);
    assert_eq!(rename(&b, &[3], "x").unwrap_err(), NameRefused::NoObject(3));
    assert_eq!(
        rename(&b, &[8], "x").unwrap_err(),
        NameRefused::File(Refused::NoBlock(8))
    );
    assert!(matches!(
        rename(&b, &[1], "\u{4e00}"),
        Err(NameRefused::Set(_))
    ));
    assert!(matches!(
        rename(b"x", &[1], "x"),
        Err(NameRefused::File(Refused::Nif(_)))
    ));
    let mut n = door("Other");
    n.block("SomethingElse", vec![1]);
    let e = rename(&n.bytes(), &[1], "x").unwrap_err();
    assert!(
        matches!(e, NameRefused::File(Refused::RawBlock { block: 8, .. })),
        "{e:?}"
    );
}

/// An entry that points at nothing is about no block.
#[test]
fn a_palette_entry_without_a_block_is_left_alone() {
    let mut n = Nif::new(100);
    let (r, d) = (n.string("Root"), n.string("Door"));
    n.block("NiNode", scenes::node(r, &[], &[1, 3]));
    n.block("NiNode", scenes::node(d, &[], &[]));
    let w = W::default()
        .i32(0)
        .u32(2)
        .sized("Door")
        .i32(-1)
        .sized("Door")
        .i32(1);
    n.block("NiDefaultAVObjectPalette", w.0);
    n.block("NiNode", scenes::node(d, &[], &[]));
    let b = n.bytes();
    let r = rename(&b, &[1], "Gate").unwrap();
    assert_eq!(changed(&b, &r), ["1 Name", "2 Objs[1].Name"]);
}

/// 50,000 uses of one name: the time must not grow with the square of that.
#[test]
fn many_uses_of_a_name_are_changed_in_one_go() {
    const N: usize = 50_000;
    let mut n = Nif::new(100);
    let d = n.string("Door");
    n.block("NiNode", scenes::node(d, &[], &[]));
    let mut palette = W::default().i32(0).u32(N as u32);
    let mut bones = W::default().i32(-1).u32(N as u32);
    for _ in 0..N {
        palette = palette.sized("Door").i32(0);
        bones = bones.u32(1).i32(d);
    }
    n.block("NiDefaultAVObjectPalette", palette.0);
    n.block("BSBoneLODExtraData", bones.0);
    let b = n.bytes();
    let start = std::time::Instant::now();
    let r = rename(&b, &[0], "A longer name").unwrap();
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    let h = Header::parse(&r.bytes).unwrap();
    let (_, objs) = nif::clips::read_palette(&h, &r.bytes, 1).unwrap();
    assert!(objs.len() == N && objs.iter().all(|o| o.0 == b"A longer name" && o.1 == 0));
    let v = nif::schema::read(&h, &r.bytes, 2, usize::MAX).unwrap();
    let names = nif::schema::leaves(&h.strings, &v);
    assert_eq!(names.iter().filter(|x| x.1 == "A longer name").count(), N);
}
