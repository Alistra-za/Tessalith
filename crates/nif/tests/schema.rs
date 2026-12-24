//! The layout table and the reader over it (Note KC).
mod builder;
use builder::{scenes, Nif, W};
use nif::header::Header;
use nif::schema::{is_a, links, parent, read, Link, List, Node, Raw, Value};

/// The block types of the owner's SE meshes, in 60,759 files (2026-12-23).
const MET: &str = include_str!("fixtures/met_types.txt");

fn field<'a>(v: &'a [Node], name: &str) -> &'a Value {
    let mut found = v.iter().filter(|n| n.name == name);
    let n = found.next().unwrap_or_else(|| panic!("no {name}"));
    assert!(found.next().is_none(), "{name} twice");
    &n.value
}

fn first(kind: &str, bsver: u32, body: Vec<u8>) -> (Header, Vec<u8>) {
    let mut n = Nif::new(bsver);
    n.block(kind, body);
    n.string("S");
    let b = n.bytes();
    (Header::parse(&b).unwrap(), b)
}

fn whole(kind: &str, bsver: u32, body: Vec<u8>) -> Result<Vec<Node>, Raw> {
    let (h, b) = first(kind, bsver, body);
    let l = links(&h, &b, 0);
    let r = read(&h, &b, 0, usize::MAX);
    assert_eq!(l.is_ok(), r.is_ok(), "links {l:?}, read {r:?}");
    r
}

#[test]
fn the_table_has_every_type_with_its_parent() {
    let all: Vec<(&str, &str)> = include_str!("fixtures/nifxml_inherit.txt")
        .lines()
        .map(|l| l.split_once(' ').unwrap())
        .collect();
    let mut seen = 0;
    for (name, up) in all {
        if is_a(name.as_bytes(), name) {
            // The list is from an older nif.xml, which had two others.
            let up = match name {
                "BSDecalPlacementVectorExtraData" => "NiIntegerExtraData",
                "bhkLiquidAction" => "bhkUnaryAction",
                _ => up,
            };
            assert_eq!(parent(name.as_bytes()).unwrap_or("-"), up, "{name}");
            seen += 1;
        }
    }
    assert!(seen > 340, "{seen}");
    assert_eq!(MET.lines().count(), 148);
    for t in MET.lines() {
        assert!(is_a(t.as_bytes(), "NiObject"), "{t}");
    }
    assert!(is_a(b"BSFadeNode", "NiNode") && !is_a(b"NiNode", "BSFadeNode"));
    assert!(!is_a(b"BSGeometry", "NiObject"), "Starfield's");
}

/// The leaves cover the block once, in order.
fn covers(v: &[Node], at: &mut usize) {
    for n in v {
        assert_eq!(n.at, *at, "{}", n.name);
        match &n.value {
            Value::Struct(v) => covers(v, at),
            Value::Array { items, len } => {
                assert_eq!(items.len(), *len);
                covers(items, at);
            }
            _ => *at += n.len,
        }
        assert_eq!(n.at + n.len, *at, "{}", n.name);
    }
}

#[test]
fn every_block_of_the_fixtures_reads_without_a_gap() {
    let mut blocks = 0;
    for (f, b) in scenes::all().iter().enumerate() {
        let h = Header::parse(b).unwrap();
        for i in 0..h.sizes.len() {
            let kind = String::from_utf8_lossy(h.kind(i)).into_owned();
            if parent(h.kind(i)).is_none() {
                continue;
            }
            let v = read(&h, b, i, usize::MAX).unwrap_or_else(|e| panic!("{f} {i} {kind}: {e}"));
            let mut at = 0;
            covers(&v, &mut at);
            assert_eq!(at, h.sizes[i] as usize, "{f} {i} {kind}");
            assert!(links(&h, b, i).is_ok());
            blocks += 1;
        }
    }
    assert!(blocks > 50, "{blocks}");
}

#[test]
fn values_are_those_of_the_other_readers() {
    let b = scenes::lsp_shape(1, &[0.75]);
    let h = Header::parse(&b).unwrap();
    let i = scenes::block_of(&h, "BSLightingShaderProperty");
    let l = nif::props::decode_lighting(&h, &b, i).unwrap();
    let v = read(&h, &b, i, 32).unwrap();
    assert_eq!(*field(&v, "Glossiness"), Value::Float(80.0));
    assert_eq!(*field(&v, "Environment Map Scale"), Value::Float(0.75));
    let Value::Named { raw, names } = field(&v, "Shader Type") else {
        panic!();
    };
    assert_eq!(
        (*raw, names.as_slice()),
        (1, ["Environment Map"].as_slice())
    );
    let Value::Named { raw, names } = field(&v, "Shader Flags 1") else {
        panic!();
    };
    assert_eq!(*raw, u64::from(l.slsf1));
    assert_eq!(names.len(), l.slsf1.count_ones() as usize);
    let set = Value::Ref {
        to: l.texture_set,
        owns: true,
        wants: "BSShaderTextureSet",
    };
    assert_eq!(*field(&v, "Texture Set"), set);

    let long = "textures\\architecture\\whiterun\\a_path_past_32_characters.dds";
    let b = scenes::one_shape_set(&[long, "b"]);
    let h = Header::parse(&b).unwrap();
    let i = scenes::block_of(&h, "BSShaderTextureSet");
    let v = read(&h, &b, i, 1).unwrap();
    let Value::Array { len: 2, items } = field(&v, "Textures") else {
        panic!("{v:?}");
    };
    assert_eq!(items.len(), 1, "cut");
    let Value::Struct(s) = &items[0].value else {
        panic!();
    };
    assert_eq!(*field(s, "Value"), Value::Bytes(long.into()), "not cut");

    let b = scenes::alpha_shape(0x12ED);
    let h = Header::parse(&b).unwrap();
    let v = read(&h, &b, scenes::block_of(&h, "NiAlphaProperty"), 32).unwrap();
    let Value::Bitfield {
        raw: 0x12ED,
        members,
    } = field(&v, "Flags")
    else {
        panic!("{v:?}");
    };
    assert_eq!(members[0], ("Alpha Blend", Value::Uint(1)));
    let source = Value::Named {
        raw: 6,
        names: vec!["SRC_ALPHA"],
    };
    assert_eq!(members[1], ("Source Blend Mode", source));
}

#[test]
fn links_are_where_the_other_readers_find_them() {
    let b = scenes::root_extras();
    let h = Header::parse(&b).unwrap();
    let net = nif::net::read_net(&h, &b, 7).unwrap();
    let start = h.offsets()[7];
    let l = links(&h, &b, 7).unwrap();
    let extra: Vec<&Link> = (l.refs.iter())
        .filter(|r| r.field == "Extra Data List")
        .collect();
    let at: Vec<usize> = extra.iter().map(|r| r.at + start).collect();
    assert_eq!(at, (0..8).map(|i| net.extra_at(i)).collect::<Vec<_>>());
    assert_eq!(extra[3].to, -1);
    assert_eq!(extra[4].path, "Extra Data List[4]");
    assert!(extra.iter().all(|r| r.owns && r.wants == "NiExtraData"));
    let c = l.refs.iter().find(|r| r.field == "Controller").unwrap();
    assert_eq!(c.at + start, net.controller_at());
    let list = List {
        field: "Extra Data List",
        count_at: net.extra_at(0) - start - 4,
        end: net.controller_at() - start,
        len: 8,
    };
    assert_eq!(l.lists[0], list);
    let fields: Vec<&str> = l.lists.iter().map(|l| l.field).collect();
    assert_eq!(fields, ["Extra Data List", "Children", "Effects"]);
    assert_eq!(l.strings, [0], "the name");

    // Pointers back do not own.
    let b = scenes::managed_clip();
    let h = Header::parse(&b).unwrap();
    let m = scenes::block_of(&h, "NiControllerManager");
    let l = links(&h, &b, m).unwrap();
    let target = l.refs.iter().find(|r| r.field == "Target").unwrap();
    assert_eq!((target.at, target.owns), (22, false));
    let seq = l
        .refs
        .iter()
        .find(|r| r.field == "Controller Sequences")
        .unwrap();
    assert!(seq.owns);
}

/// Three strips of 3, 5 and 4 points. LE and SE have the block alike.
#[test]
fn strips_have_their_own_lengths() {
    let geometry = |w: W| {
        // group, vertices, keep, compress, has vertices, data flags, material crc, has normals, centre and radius,
        // has colours, consistency, additional data
        let w = w.i32(0).u16(0).u8(0).u8(0).u8(0).u16(0).u32(0).u8(0);
        w.fs(&[0.0; 4]).u8(0).u16(0).i32(-1)
    };
    let mut w = geometry(W::default()).u16(4).u16(3);
    for n in [3, 5, 4] {
        w = w.u16(n);
    }
    w = w.u8(1);
    for p in 0..12 {
        w = w.u16(p);
    }
    for bsver in [83, 100] {
        let (h, b) = first("NiTriStripsData", bsver, w.0.clone());
        links(&h, &b, 0).unwrap();
        let v = read(&h, &b, 0, 2).unwrap();
        let Value::Array { len: 12, items } = field(&v, "Points") else {
            panic!("{v:?}");
        };
        assert_eq!(items.len(), 2);
    }
}

/// SE's partition has the vertices and a second triangle list; LE's has neither.
fn partition(se: bool, vertex_size: u32, desc: u64, data: usize) -> Vec<u8> {
    let mut w = W::default().u32(1);
    if se {
        w = w.u32(data as u32).u32(vertex_size).u64(desc);
        w = w.raw(&vec![0; data]);
    }
    // vertices, triangles, bones, strips, weights per vertex, the bone, vertex map
    w = w.u16(3).u16(1).u16(1).u16(0).u16(4).u16(0).u8(1);
    w = w.u16(0).u16(1).u16(2);
    // weights, faces, bone indices, LOD level, global VB
    w = w.u8(1).fs(&[0.25; 12]).u8(1).u16(0).u16(1).u16(2);
    w = w.u8(1).raw(&[0; 12]).u8(0).u8(0);
    if se {
        w = w.u64(desc).u16(0).u16(1).u16(2);
    }
    w.0
}

/// A position, a bitangent, skin weights: 16 + 12 bytes.
const SKINNED: u64 = (0x51 << 44) | 7;

#[test]
fn le_and_se_have_their_own_fields() {
    let v = whole("NiSkinPartition", 83, partition(false, 0, 0, 0)).unwrap();
    assert!(v.iter().all(|n| n.name != "Vertex Data"));
    let v = whole("NiSkinPartition", 100, partition(true, 28, SKINNED, 84)).unwrap();
    let Value::Array { len: 3, items } = field(&v, "Vertex Data") else {
        panic!("{v:?}");
    };
    let Value::Struct(vertex) = &items[0].value else {
        panic!();
    };
    let names: Vec<&str> = vertex.iter().map(|n| n.name).collect();
    assert_eq!(
        names,
        ["Vertex", "Bitangent X", "Bone Weights", "Bone Indices"]
    );
    assert!(whole("NiSkinPartition", 83, partition(true, 28, SKINNED, 84)).is_err());
    assert!(whole("NiSkinPartition", 100, partition(false, 0, 0, 0)).is_err());
}

/// `BSStripPSysData` is below `NiPSysData`, which has a maximum in place of a vertex count, and so no vertices even
/// when it says it has some.
#[test]
fn only_and_except_take_the_types_below_in() {
    // group, maximum, keep, compress, has vertices, data flags, material crc, has normals, centre and radius,
    // has colours, consistency, additional data
    let w = W::default().i32(0).u16(1000).u8(0).u8(0).u8(1);
    let w = w.u16(0).u32(0).u8(1).fs(&[0.0; 4]).u8(1).u16(0).i32(-1);
    // radii, active, sizes, rotations, angles, axes, texture indices, offsets, aspect ratio, flags and speeds
    let w = w.u8(1).u16(0).u8(1).u8(1).u8(1).u8(1).u8(1);
    let w = w.u32(0).f(1.0).u16(0).fs(&[0.0; 3]);
    // rotation speeds; points, caps, prepass
    let w = w.u8(1).u16(9).f(0.0).f(0.0).u8(0);
    let v = whole("BSStripPSysData", 100, w.0).unwrap();
    assert_eq!(*field(&v, "BS Max Vertices"), Value::Uint(1000));
    assert!(v.iter().all(|n| n.name != "Num Vertices"));
    assert_eq!(*field(&v, "Max Point Count"), Value::Uint(9));
}

#[test]
fn a_block_that_does_not_fit_is_raw() {
    let good = partition(true, 28, SKINNED, 84);
    let mut long = good.clone();
    long.push(0);
    let size = Raw::Size {
        read: good.len(),
        declared: good.len() + 1,
    };
    assert_eq!(whole("NiSkinPartition", 100, long).unwrap_err(), size);
    for n in 0..good.len() {
        assert!(
            whole("NiSkinPartition", 100, good[..n].to_vec()).is_err(),
            "{n}"
        );
    }
    assert_eq!(
        whole("NoSuchBlock", 100, vec![]).unwrap_err(),
        Raw::UnknownType
    );
    // A node: name, extra data, controller, flags, transform, collision, children, effects.
    let node = |name: i32, child: i32| scenes::avobj(scenes::net(name)).u32(1).i32(child).u32(0).0;
    assert!(
        whole("NiNode", 100, node(0, 0)).is_ok(),
        "itself: a wrong mesh, a right layout"
    );
    for (name, child, path, value) in [
        (0, 1, "Children[0]", 1),
        (0, -2, "Children[0]", -2),
        (1, -1, "Name", 1),
    ] {
        let path = path.to_string();
        let e = whole("NiNode", 100, node(name, child)).unwrap_err();
        assert_eq!(e, Raw::Range { path, value });
    }
}

#[test]
fn a_ref_to_a_block_of_another_type_is_read() {
    let v = whole(
        "NiNode",
        100,
        scenes::avobj(scenes::net(-1)).u32(0).u32(1).i32(0).0,
    );
    assert!(v.is_ok(), "{v:?}");
}

#[test]
fn hostile_numbers_end_at_once() {
    let start = std::time::Instant::now();
    let node = |children: u32| scenes::avobj(scenes::net(-1)).u32(children).u32(0).0;
    assert!(whole("NiNode", 100, node(u32::MAX)).is_err());
    // Vertices of 0 bytes, by the descriptor and by the size.
    assert!(whole("NiSkinPartition", 100, partition(true, 1, 0, 84)).is_err());
    assert!(whole("NiSkinPartition", 100, partition(true, 0, SKINNED, 84)).is_err());
    // The size says 84 vertices, which take no bytes: only the vertices are wrong.
    let mut b = partition(true, 1, 0, 0);
    b[4..8].copy_from_slice(&84u32.to_le_bytes());
    let e = whole("NiSkinPartition", 100, b).unwrap_err();
    let (path, why) = ("Vertex Data[0]".to_string(), "an element of no size");
    assert_eq!(e, Raw::Bad { path, why });
    // A bounding volume in a bounding volume, 20,000 deep.
    let mut w = W::default().i32(-1).u32(0).u32(0).u8(1);
    for _ in 0..20_000 {
        w = w.u32(4).u32(1);
    }
    assert!(whole("NiCollisionData", 100, w.0).is_err());
    // Two deep is fine: target, modes, use, union of one, a sphere.
    let w = W::default()
        .i32(-1)
        .u32(0)
        .u32(0)
        .u8(1)
        .u32(4)
        .u32(1)
        .u32(0);
    assert!(whole("NiCollisionData", 100, w.fs(&[0.0; 4]).0).is_ok());
    assert!(start.elapsed().as_secs() < 2);
}
