//! `sdc nif shape` with a skinned shape (Note QD).
mod builder;
use builder::scenes::{bstri_named, lsp, node, texset};
use builder::{Nif, W};
use nif::arrays::{shape_arrays, ShapeArrays, SkinArrays};
use nif::blocks::{Changed, Note, Refused};
use nif::geom::skin_partition::{read_skin_partition, SkinPartition};
use nif::graph::read_graph;
use nif::header::Header;
use nif::model::read_model;
use nif::put_shape::{put, Arrays, Target, Weights};

type Mat4 = [[f32; 4]; 4];

const MODEL_SPACE: u32 = 1 << 12;

/// From the skin to a bone at (`x`, 0, 0).
fn at(x: f32) -> Mat4 {
    [
        [1.0, 0.0, 0.0, -x],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

/// A quarter turn about Z, then (1, 2, 3).
const TURNED: Mat4 = [
    [0.0, -1.0, 0.0, 1.0],
    [1.0, 0.0, 0.0, 2.0],
    [0.0, 0.0, 1.0, 3.0],
    [0.0, 0.0, 0.0, 1.0],
];

fn transform(w: W, m: &Mat4) -> W {
    let w = m[..3].iter().fold(w, |w, r| w.fs(&r[..3]));
    w.fs(&[m[0][3], m[1][3], m[2][3]]).f(1.0)
}

/// Two quads, at x = 0 and x = 10, each 2 wide, seen from +Z.
fn corners() -> Vec<[f32; 3]> {
    [0.0, 10.0]
        .iter()
        .flat_map(|x| {
            [[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]].map(|[a, b]| [x + a, b, 0.0])
        })
        .collect()
}

fn faces() -> Vec<[u16; 3]> {
    vec![[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]]
}

/// What the old skin is.
struct Old {
    slsf1: u32,
    /// Body parts of the two quads; empty for a `NiSkinInstance` with one partition.
    parts: Vec<u16>,
    /// Another shape of the same skin.
    shared: bool,
}

const OLD: Old = Old {
    slsf1: 1 << 31 | 2,
    parts: Vec::new(),
    shared: false,
};

/// Root (0) with the bones B0 to B`bones - 1` (blocks 1 on), then "A", skin instance, skin data, partitions, shader and
/// texture set. The old skin hangs on B2, B0, B1 in this order: the first quad on B0, the second on B1. B2 is turned.
fn scene(bones: usize, old: &Old) -> Vec<u8> {
    let mut n = Nif::new(100);
    let root = n.string("Root");
    let names: Vec<i32> = (0..bones).map(|i| n.string(&format!("B{i}"))).collect();
    let a = n.string("A");
    let other = n.string("Other");
    let shape = bones as i32 + 1;
    let mut children: Vec<i32> = (1..=shape).collect();
    if old.shared {
        children.push(shape + 6);
    }
    n.block("NiNode", node(root, &[], &children));
    for name in &names {
        n.block("NiNode", node(*name, &[], &[]));
    }
    let mut body = bstri_named(a, shape + 4, -1);
    // Skin, then the layout: position and skin, 28 bytes.
    let skin_at = body.len() - 32;
    body[skin_at..skin_at + 4].copy_from_slice(&(shape + 1).to_le_bytes());
    body[skin_at + 12..skin_at + 20].copy_from_slice(&((0x41u64 << 44) | 7).to_le_bytes());
    n.block("BSTriShape", body);

    let lists: Vec<(Vec<[u16; 3]>, Vec<u16>)> = match old.parts.len() {
        2 => vec![
            (faces()[..2].to_vec(), (0..4).collect()),
            (faces()[2..].to_vec(), (4..8).collect()),
        ],
        _ => vec![(faces(), (0..8).collect())],
    };
    let w = W::default().i32(shape + 2).i32(shape + 3).i32(0).u32(3);
    let w = w.i32(3).i32(1).i32(2);
    match old.parts.is_empty() {
        true => n.block("NiSkinInstance", w.0),
        false => {
            let w = old.parts.iter().fold(w.u32(2), |w, p| w.u16(0x101).u16(*p));
            n.block("BSDismemberSkinInstance", w.0)
        }
    };
    let w = transform(W::default(), &at(0.0)).u32(3).u8(1);
    let w = [TURNED, at(0.0), at(10.0)]
        .iter()
        .fold(w, |w, m| transform(w, m).fs(&[0.0, 0.0, 0.0, 1.0]).u16(0));
    n.block("NiSkinData", w.0);
    let desc = (0x41u64 << 44) | 7;
    let w = W::default()
        .u32(lists.len() as u32)
        .u32(8 * 28)
        .u32(28)
        .u64(desc);
    let w = corners().iter().enumerate().fold(w, |w, (v, p)| {
        // One weight of 1 on the second bone of the skin (B0) or the third (B1).
        let bone = if v < 4 { 1 } else { 2 };
        w.fs(p)
            .f(0.0)
            .u16(0x3C00)
            .u16(0)
            .u32(0)
            .u8(bone)
            .u8(0)
            .u8(0)
            .u8(0)
    });
    let w = lists.iter().fold(w, |w, (tris, map)| {
        let w = w
            .u16(map.len() as u16)
            .u16(tris.len() as u16)
            .u16(3)
            .u16(0)
            .u16(4);
        let w = w.u16(0).u16(1).u16(2).u8(1);
        let w = map.iter().fold(w, |w, v| w.u16(*v)).u8(1);
        let w = map.iter().fold(w, |w, _| w.fs(&[1.0, 0.0, 0.0, 0.0])).u8(1);
        let all = |w: W| tris.iter().flatten().fold(w, |w, v| w.u16(*v));
        let w = all(w).u8(1);
        let w = map
            .iter()
            .fold(w, |w, v| w.u8(if *v < 4 { 1 } else { 2 }).u8(0).u8(0).u8(0));
        all(w.u8(0).u8(0).u64(desc))
    });
    n.block("NiSkinPartition", w.0);
    let mut shader = lsp(0, shape + 5);
    shader[16..20].copy_from_slice(&old.slsf1.to_le_bytes());
    n.block("BSLightingShaderProperty", shader);
    n.block(
        "BSShaderTextureSet",
        texset(&["a.dds", "", "", "", "", "", "", "", ""]),
    );
    if old.shared {
        let mut body = bstri_named(other, shape + 4, -1);
        body[skin_at..skin_at + 4].copy_from_slice(&(shape + 1).to_le_bytes());
        n.block("BSTriShape", body);
    }
    n.bytes()
}

/// The two quads with the columns `bones`: what `each` says of a vertex is a column and a weight.
fn arrays(bones: &[&str], each: impl Fn(usize) -> Vec<(usize, f32)>) -> Arrays {
    let positions = corners();
    let n = positions.len();
    let mut weights = vec![0.0; n * bones.len()];
    for v in 0..n {
        for (bone, w) in each(v) {
            weights[v * bones.len() + bone] = w;
        }
    }
    Arrays {
        key: "q".into(),
        uvs: positions
            .iter()
            .map(|p| [p[0] / 16.0, -p[1] / 2.0])
            .collect(),
        normals: vec![[0.0, 0.0, 1.0]; n],
        triangles: faces().iter().map(|t| t.map(i32::from)).collect(),
        positions,
        skin: Some(Weights {
            bones: bones.iter().map(|b| b.as_bytes().to_vec()).collect(),
            weights,
            ..Weights::default()
        }),
        ..Arrays::default()
    }
}

/// Bones in another order than in the old skin: B1, B0, and B2 with no weight.
fn plain() -> Arrays {
    arrays(&["B1", "B0", "B2"], |v| {
        vec![(if v < 4 { 1 } else { 0 }, 1.0)]
    })
}

fn replace(b: &[u8], a: &Arrays) -> Result<Changed, Refused> {
    put(b, a, &Target::Replace(b"A"))
}

fn why(b: &[u8], a: &Arrays) -> String {
    replace(b, a).unwrap_err().to_string()
}

fn read(b: &[u8], block: u32) -> ShapeArrays {
    let h = Header::parse(b).unwrap();
    let m = read_model(b).unwrap();
    shape_arrays(&h, b, &m, &read_graph(&h, b), block, 1 << 24).unwrap()
}

fn told(c: &Changed) -> String {
    let notes = c.notes.iter().map(|n| match n {
        Note::Told(t) => t.clone(),
        n => format!("{n:?}"),
    });
    notes.collect::<Vec<_>>().join("\n")
}

fn body(b: &[u8], block: usize) -> &[u8] {
    let h = Header::parse(b).unwrap();
    &b[h.offsets[block]..][..h.sizes[block] as usize]
}

fn partitions(b: &[u8]) -> SkinPartition {
    let h = Header::parse(b).unwrap();
    let i = (0..h.sizes.len()).rfind(|&i| h.kind(i) == b"NiSkinPartition");
    read_skin_partition(&h, b, i.unwrap()).unwrap()
}

/// Flags and body part of each partition, from the end of the dismember block.
fn dismember(b: &[u8], block: usize) -> Vec<(u16, u16)> {
    let d = body(b, block);
    let two = |at: usize| u16::from_le_bytes([d[at], d[at + 1]]);
    let bones = u32::from_le_bytes(d[12..16].try_into().unwrap()) as usize;
    let at = 16 + 4 * bones;
    let n = u32::from_le_bytes(d[at..at + 4].try_into().unwrap()) as usize;
    assert_eq!(d.len(), at + 4 + 4 * n);
    (0..n)
        .map(|i| (two(at + 4 + 4 * i), two(at + 6 + 4 * i)))
        .collect()
}

fn errors(b: &[u8]) -> Vec<String> {
    let found = nif::check::check(b).into_iter();
    found
        .filter(|f| f.warning.level == nif::edit::validate::Level::Error)
        .map(|f| f.warning.text)
        .collect()
}

fn skin(a: &ShapeArrays) -> &SkinArrays {
    a.skin.as_ref().unwrap()
}

/// The weight of vertex `v` on the bone `name`.
fn weight(a: &ShapeArrays, v: usize, name: &str) -> f32 {
    let s = skin(a);
    let k = s.bones.iter().position(|b| b == name).unwrap();
    s.weights[v * s.bones.len() + k]
}

#[test]
fn a_skinned_shape_gets_the_arrays() {
    let b = scene(3, &OLD);
    let c = replace(&b, &plain()).unwrap();
    let got = read(&c.bytes, 4);
    assert_eq!(got.positions, corners());
    assert_eq!(got.triangles, plain().triangles);
    // The order of the arrays' columns, with their weights and the binds of the old skin by name.
    assert_eq!(skin(&got).bones, ["B1", "B0", "B2"]);
    assert_eq!(skin(&got).skin2bone, [at(10.0), at(0.0), TURNED]);
    assert_eq!(skin(&got).weights, plain().skin.unwrap().weights);
    assert_eq!(errors(&c.bytes), Vec::<String>::new());
    // The shape block: empty sphere, no vertices or triangles of its own, no particle copy.
    let s = body(&c.bytes, 4);
    assert_eq!(s[72..88], [0; 16]);
    assert_eq!(s[108..], [0; 12]);
    assert_eq!(s[88..100], body(&b, 4)[88..100]);
    let p = partitions(&c.bytes);
    assert_eq!(p.partitions.len(), 1);
    let x = &p.partitions[0];
    assert_eq!(x.bones, [0, 1]);
    assert_eq!(x.triangles, x.triangles_copy);
    assert!(
        told(&c).contains("8 vertices and 4 triangles (it had 8 and 4)"),
        "{}",
        told(&c)
    );
    assert!(!told(&c).contains(".tri"), "{}", told(&c));
    assert!(!told(&c).contains("stands at"), "{}", told(&c));
    // Twice is once.
    assert_eq!(replace(&c.bytes, &plain()).unwrap().bytes, c.bytes);
}

#[test]
fn at_most_four_bones_of_weight_one_in_all() {
    let b = scene(6, &OLD);
    // Five on vertex 0, with the smallest in the second column; a sum of 2 on vertex 1.
    let a = arrays(&["B0", "B1", "B2", "B3", "B4", "B5"], |v| match v {
        0 => vec![(0, 0.3), (1, 0.05), (2, 0.25), (3, 0.2), (4, 0.2)],
        1 => vec![(0, 1.5), (1, 0.5)],
        _ => vec![(0, 1.0)],
    });
    let mut a = a;
    a.skin.as_mut().unwrap().skin2bone = (0..6).map(|i| at(i as f32)).collect();
    let c = replace(&b, &a).unwrap();
    let got = read(&c.bytes, 7);
    let near = |x: f32, y: f32| (x - y).abs() < 0.001;
    assert!(
        near(weight(&got, 0, "B0"), 0.3 / 0.95),
        "{:?}",
        skin(&got).weights
    );
    assert!(near(weight(&got, 0, "B4"), 0.2 / 0.95));
    assert_eq!(weight(&got, 0, "B1"), 0.0);
    assert!(near(weight(&got, 1, "B0"), 0.75) && near(weight(&got, 1, "B1"), 0.25));
    let t = told(&c);
    assert!(t.contains("1 vertex hangs on more than 4 bones"), "{t}");
    assert!(
        t.contains("1 vertex had weights that didn't add up to 1"),
        "{t}"
    );
}

#[test]
fn a_bind_comes_from_the_arrays_or_else_the_replaced_shape() {
    let b = scene(4, &OLD);
    // B3 is new to the skin.
    let mut a = arrays(&["B3", "B0"], |v| vec![(usize::from(v < 4), 1.0)]);
    let e = why(&b, &a);
    assert!(e.contains("B3") && e.contains("q_skin2bone"), "{e}");
    a.skin.as_mut().unwrap().skin2bone = vec![TURNED, at(5.0)];
    let c = replace(&b, &a).unwrap();
    let got = read(&c.bytes, 5);
    assert_eq!(skin(&got).skin2bone, [TURNED, at(5.0)]);
    let t = told(&c);
    assert!(t.contains("no longer hangs on B2, B1"), "{t}");
    assert!(t.contains("now also hangs on B3"), "{t}");
    // The transform of the whole skin.
    a.skin.as_mut().unwrap().root2skin = Some(TURNED);
    let got = read(&replace(&b, &a).unwrap().bytes, 5);
    assert_eq!(skin(&got).root2skin, TURNED);
}

#[test]
fn a_bone_the_mesh_lacks_is_refused_and_one_without_weight_is_left_out() {
    let b = scene(3, &OLD);
    let a = arrays(&["B0", "Tail"], |_| vec![(0, 0.5), (1, 0.5)]);
    let e = why(&b, &a);
    assert!(e.contains("no bone Tail"), "{e}");
    let a = arrays(&["B0", "SBP_32"], |_| vec![(0, 1.0)]);
    let c = replace(&b, &a).unwrap();
    assert_eq!(skin(&read(&c.bytes, 4)).bones, ["B0"]);
    assert!(told(&c).contains("SBP_32"), "{}", told(&c));
}

#[test]
fn a_bone_sphere_is_in_the_space_of_the_bone() {
    let b = scene(3, &OLD);
    let mut a = arrays(&["B2", "B0"], |v| vec![(usize::from(v >= 4), 1.0)]);
    a.skin.as_mut().unwrap().skin2bone = vec![TURNED, at(0.0)];
    let c = replace(&b, &a).unwrap();
    // NiSkinData: transform, count, flag; then transform, sphere, count and weights of each bone.
    let d = body(&c.bytes, 6);
    assert_eq!(d[56], 1);
    let f = |at: usize| f32::from_le_bytes(d[at..at + 4].try_into().unwrap());
    let sphere: Vec<f32> = (0..4).map(|i| f(57 + 52 + 4 * i)).collect();
    // The first quad turned: x from -2 to 0, y from 0 to 2, then (1, 2, 3).
    assert_eq!(sphere, [0.0, 3.0, 3.0, 2f32.sqrt()]);
    let at = 57 + 52 + 16;
    assert_eq!(u16::from_le_bytes([d[at], d[at + 1]]), 4);
    assert_eq!(f(at + 2 + 6 + 2), 1.0);
    assert_eq!(u16::from_le_bytes([d[at + 8], d[at + 9]]), 1);
}

#[test]
fn body_parts_come_from_the_arrays() {
    let old = Old {
        parts: vec![32, 34],
        ..OLD
    };
    let b = scene(3, &old);
    let mut a = plain();
    // Mixed: the parts are not the quads of the old shape.
    a.part = vec![38, 32, 38, 32];
    let c = replace(&b, &a).unwrap();
    // The second has the same bones as the first: no new set of them begins.
    assert_eq!(dismember(&c.bytes, 5), [(0x101, 38), (0x1, 32)]);
    let got = read(&c.bytes, 4);
    assert_eq!(got.part, [38, 38, 32, 32]);
    assert_eq!(got.triangles, [[0, 1, 2], [4, 5, 6], [0, 2, 3], [4, 6, 7]]);
    let p = partitions(&c.bytes);
    // The map in the order the triangles first use the vertices.
    assert_eq!(p.partitions[0].vertex_map, [0, 1, 2, 4, 5, 6]);
    assert_eq!(p.partitions[1].vertex_map, [0, 2, 3, 4, 6, 7]);
    assert_eq!(errors(&c.bytes), Vec::<String>::new());
}

#[test]
fn body_parts_else_come_from_the_nearest_old_triangle() {
    let old = Old {
        parts: vec![32, 34],
        ..OLD
    };
    let b = scene(3, &old);
    // The second quad first, so that the order of the triangles says nothing.
    let mut a = plain();
    a.triangles.rotate_left(2);
    let c = replace(&b, &a).unwrap();
    let got = read(&c.bytes, 4);
    assert_eq!(got.part, [34, 34, 32, 32]);
    assert_eq!(got.triangles, a.triangles);
    let t = told(&c);
    assert!(
        t.contains("body part of the nearest old triangle: 34 (2), 32 (2)"),
        "{t}"
    );
    // A shape without body parts has none to give.
    let mut a = plain();
    a.part = vec![30; 4];
    let c = replace(&scene(3, &OLD), &a).unwrap();
    assert!(read(&c.bytes, 4).part.is_empty());
    assert!(told(&c).contains("q_part: not used"), "{}", told(&c));
}

/// A strip of `bones` triangles, each on a bone of its own.
fn one_bone_each(bones: usize) -> Arrays {
    let names: Vec<String> = (0..bones).map(|i| format!("B{i}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let n = bones * 3;
    let mut a = arrays(&names, |_| vec![]);
    a.positions = (0..n)
        .map(|v| [v as f32, f32::from(v % 3 == 2), 0.0])
        .collect();
    a.uvs = vec![[0.0; 2]; n];
    a.normals = vec![[0.0, 0.0, 1.0]; n];
    a.triangles = (0..bones as i32)
        .map(|t| [3 * t, 3 * t + 1, 3 * t + 2])
        .collect();
    let skin = a.skin.as_mut().unwrap();
    skin.weights = vec![0.0; n * bones];
    (0..n).for_each(|v| skin.weights[v * bones + v / 3] = 1.0);
    skin.skin2bone = (0..bones).map(|i| at(i as f32)).collect();
    a
}

#[test]
fn a_shape_hangs_on_at_most_256_bones() {
    assert!(replace(&scene(256, &OLD), &one_bone_each(256)).is_ok());
    let e = why(&scene(257, &OLD), &one_bone_each(257));
    assert!(e.contains("257 bones") && e.contains("256"), "{e}");
}

#[test]
fn a_partition_holds_at_most_sixty_bones() {
    let mut a = one_bone_each(70);
    let old = Old {
        parts: vec![32, 34],
        ..OLD
    };
    a.part = vec![32; 70];
    let c = replace(&scene(70, &old), &a).unwrap();
    let p = partitions(&c.bytes);
    let sizes: Vec<usize> = p.partitions.iter().map(|x| x.bones.len()).collect();
    assert_eq!(sizes, [60, 10]);
    assert_eq!(dismember(&c.bytes, 72), [(0x101, 32), (0x101, 32)]);
    let got = read(&c.bytes, 71);
    assert_eq!(got.triangles, a.triangles);
    assert_eq!(skin_weights(&got), a.skin.unwrap().weights);
    assert_eq!(errors(&c.bytes), Vec::<String>::new());
}

fn skin_weights(a: &ShapeArrays) -> Vec<f32> {
    skin(a).weights.clone()
}

#[test]
fn like_makes_a_skin_of_its_own() {
    let old = Old {
        parts: vec![32, 34],
        ..OLD
    };
    let b = scene(3, &old);
    let like = Target::Like {
        shape: b"A",
        under: b"",
        name: b"New",
    };
    let c = put(&b, &plain(), &like).unwrap();
    let kinds: Vec<&str> = c.added.iter().map(|a| a.1.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "BSLightingShaderProperty",
            "BSShaderTextureSet",
            "NiSkinData",
            "NiSkinPartition",
            "BSDismemberSkinInstance",
            "BSTriShape"
        ]
    );
    // All but the root, which holds the new shape, is as it was.
    for block in 1..10 {
        assert_eq!(body(&c.bytes, block), body(&b, block), "block {block}");
    }
    let new = read(&c.bytes, 15);
    assert_eq!(new.part, [32, 32, 34, 34]);
    assert_eq!(skin(&new).bones, ["B1", "B0", "B2"]);
    assert_eq!(skin(&new).skin2bone, [at(10.0), at(0.0), TURNED]);
    assert_eq!(errors(&c.bytes), Vec::<String>::new());
}

#[test]
fn a_model_space_map_stores_no_normals() {
    let old = Old {
        slsf1: 1 << 31 | MODEL_SPACE | 2,
        ..OLD
    };
    let c = replace(&scene(3, &old), &plain()).unwrap();
    let got = read(&c.bytes, 4);
    assert!(got.normals.is_empty() && got.tangents.is_empty());
    let p = partitions(&c.bytes);
    // Position 16, UV 4, weights and bones 12.
    assert_eq!((p.vertex_size, p.vertex_desc.0 >> 44), (32, 0x43));
}

#[test]
fn what_a_skin_is_not_made_of() {
    let b = scene(3, &OLD);
    let edit = |f: &dyn Fn(&mut Weights)| {
        let mut a = plain();
        f(a.skin.as_mut().unwrap());
        why(&b, &a)
    };
    let e = edit(&|s| s.weights[3 + 1] = -0.5);
    assert!(e.contains("q_W: row 1"), "{e}");
    let e = edit(&|s| s.weights[6] = f32::NAN);
    assert!(e.contains("q_W: row 2"), "{e}");
    let e = edit(&|s| s.weights.truncate(21));
    assert!(e.contains("q_W") && e.contains("8 vertices"), "{e}");
    let e = edit(&|s| s.weights[3 * 5] = 0.0);
    assert!(e.contains("q_W: row 5 has no weight"), "{e}");
    let e = edit(&|s| s.skin2bone = vec![at(0.0); 2]);
    assert!(e.contains("q_skin2bone") && e.contains("3 bones"), "{e}");
    let mut bad = at(0.0);
    bad[1][3] = f32::INFINITY;
    let e = edit(&|s| s.skin2bone = vec![at(0.0), bad, at(0.0)]);
    assert!(e.contains("q_skin2bone: matrix 1"), "{e}");
    // Sheared, and mirrored.
    for (row, value) in [(1, 1.0), (0, -1.0)] {
        let mut bad = at(0.0);
        bad[row][0] = value;
        let e = edit(&|s| s.skin2bone = vec![bad, at(0.0), at(0.0)]);
        assert!(e.contains("q_skin2bone: matrix 0"), "{e}");
    }
    let e = edit(&|s| s.root2skin = Some(bad));
    assert!(e.contains("q_root2skin"), "{e}");
    let e = edit(&|s| {
        s.bones[2] = b"B0".to_vec();
        s.skin2bone = vec![at(0.0); 3];
    });
    assert!(e.contains("B0") && e.contains("twice"), "{e}");
    let parted = Old {
        parts: vec![32, 34],
        ..OLD
    };
    let parted = scene(3, &parted);
    let mut a = plain();
    a.part = vec![32; 3];
    assert!(why(&parted, &a).contains("q_part: 3 rows"));
    a.part = vec![70_000; 4];
    assert!(why(&parted, &a).contains("q_part: row 0"));
    // Weights and a shape that has a skin go together.
    let mut a = plain();
    a.skin = None;
    let e = why(&b, &a);
    assert!(e.contains("A is skinned") && e.contains("q_W"), "{e}");
    let shared = Old {
        shared: true,
        ..OLD
    };
    let e = why(&scene(3, &shared), &plain());
    assert!(e.contains("another shape"), "{e}");
}

/// A vertex that no triangle uses is in no partition; without a weight it is refused all the same, and told so.
#[test]
fn a_loose_vertex_needs_a_weight_too() {
    let b = scene(3, &OLD);
    let mut a = plain();
    a.positions.push([50.0, 0.0, 0.0]);
    a.uvs.push([0.0; 2]);
    a.normals.push([0.0, 0.0, 1.0]);
    a.skin.as_mut().unwrap().weights.extend([0.0; 3]);
    let e = why(&b, &a);
    assert!(
        e.contains("row 8 has no weight") && e.contains("no triangle"),
        "{e}"
    );
}
