//! Shapes as arrays (Note KR).
#[path = "builder/mod.rs"]
mod builder;

use builder::{scenes, Nif};
use nif::arrays::{shape_arrays, ShapeArrays};
use nif::header::Header;

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn all(b: &[u8]) -> Vec<(u32, Result<ShapeArrays, String>)> {
    let h = Header::parse(b).unwrap();
    let m = nif::model::read_model(b).unwrap();
    let g = nif::graph::read_graph(&h, b);
    let of = |s: &nif::model::ShapeModel| (s.block, shape_arrays(&h, b, &m, &g, s.block, 1 << 26));
    m.shapes.iter().map(of).collect()
}

fn one(b: &[u8], block: u32) -> Result<ShapeArrays, String> {
    all(b).into_iter().find(|a| a.0 == block).unwrap().1
}

/// The bytes of a block, to change them.
fn body(b: &mut [u8], kind: &[u8]) -> std::ops::Range<usize> {
    let h = Header::parse(b).unwrap();
    let i = (0..h.sizes.len()).find(|i| h.kind(*i) == kind).unwrap();
    h.offsets[i]..h.offsets[i] + h.sizes[i] as usize
}

fn find(b: &[u8], what: &[u8]) -> usize {
    b.windows(what.len()).position(|w| w == what).unwrap()
}

/// Values of vertex 7, read with PyNifly.
#[test]
fn values_are_those_of_another_reader() {
    let white = r"textures\white.dds";
    let flash = r"textures\effects\GlowSlightFlash.dds";
    let p1 = [15.826_831, -10.0, -9.2388];
    let p2 = [-8.17317, -10.0, -9.2388];
    let n1 = [0.294_117_7, 0.003_921_628, -0.960_784_3];
    let uv = [0.9375, 0.5];
    for (file, block, count, skinned, p, uv, n, path) in [
        ("Skinned_SE", 3, [136, 68], true, p1, uv, n1, white),
        (
            "Skinned_SE",
            9,
            [136, 68],
            true,
            p2,
            uv,
            n1,
            r"textures\gray.dds",
        ),
        ("Skinned_Dynamic_SE", 3, [136, 68], true, p1, uv, n1, white),
        ("Furniture_Col_SE", 9, [136, 68], false, p1, uv, n1, white),
        ("Optimize_LE", 3, [136, 68], true, p1, uv, n1, white),
        (
            "Animated_LE",
            50,
            [36, 12],
            false,
            [14.763_664, -8.627_034, 0.177_953_72],
            [0.931_248_7, 0.751_996_9],
            [3.261_720_6e-7, -3.261_722_6e-7, 0.999_999_94],
            flash,
        ),
    ] {
        let name = match file {
            "Optimize_LE" => "optimize_input_LE.nif".into(),
            f => format!("TestNifFile_{f}.nif"),
        };
        let a = one(&fixture(&name), block).unwrap();
        assert_eq!([a.positions.len(), a.triangles.len()], count, "{file}");
        assert_eq!((a.positions[7], a.uvs[7]), (p, uv), "{file}");
        let near = a.normals[7]
            .iter()
            .zip(n)
            .all(|(a, b)| (a - b).abs() < 1e-6);
        assert!(
            near && a.diffuse == path,
            "{file}: {:?} {}",
            a.normals[7],
            a.diffuse
        );
        for n in [a.normals.len(), a.tangents.len(), a.bitangents.len()] {
            assert_eq!(n, count[0]);
        }
        assert!([0, count[0]].contains(&a.colors.len()) && a.eye.is_empty());
        assert_eq!(a.skin.is_some(), skinned);
        if let Some(s) = a.skin {
            assert_eq!(s.bones, ["BoneA", "BoneB"]);
            assert_eq!(s.weights[14..16], [1.0, 0.0]);
            assert_eq!(
                (s.skin2bone.len(), s.root2skin[3]),
                (2, [0.0, 0.0, 0.0, 1.0])
            );
            for row in s.weights.chunks(2) {
                assert!((row[0] + row[1] - 1.0).abs() < 1e-3);
            }
        }
        // An LE file has no such list: its partitions count triangles in another order.
        let parts = if skinned && file != "Optimize_LE" {
            68
        } else {
            0
        };
        assert_eq!(a.part, vec![32; parts]);
    }
}

#[test]
fn the_world_is_the_place_in_the_tree() {
    let b = fixture("TestNifFile_DeepGraph_SE.nif");
    let h = Header::parse(&b).unwrap();
    let g = nif::graph::read_graph(&h, &b);
    for (i, a) in all(&b) {
        let world = nif::graph::place(&g, &h, &b, i).unwrap();
        assert_eq!(a.unwrap().world[..3], world);
    }
}

/// The floats of the block, as the layout table reads each.
#[test]
fn le_values_are_the_blocks_own() {
    use nif::schema::{Node, Value};
    fn flat(v: &Value, out: &mut Vec<f32>) {
        match v {
            Value::Float(f) => out.push(*f),
            Value::Struct(n) | Value::Array { items: n, .. } => {
                n.iter().for_each(|n| flat(&n.value, out))
            }
            v => panic!("{v:?}"),
        }
    }
    let b = fixture("TestNifFile_Animated_LE.nif");
    let h = Header::parse(&b).unwrap();
    let shape = nif::schema::read(&h, &b, 50, 1).unwrap();
    let named = |n: &[Node], name: &str| n.iter().find(|n| n.name == name).unwrap().value.clone();
    let Value::Ref { to, .. } = named(&shape, "Data") else {
        panic!()
    };
    let data = nif::schema::read(&h, &b, to as usize, usize::MAX).unwrap();
    let want = |name: &str| {
        let mut out = vec![];
        flat(&named(&data, name), &mut out);
        out
    };
    let a = one(&b, 50).unwrap();
    assert_eq!(a.positions.concat(), want("Vertices"));
    assert_eq!(a.uvs.concat(), want("UV Sets"));
    assert_eq!(a.normals.concat(), want("Normals"));
    assert_eq!(a.tangents.concat(), want("Tangents"));
    assert_eq!(a.bitangents.concat(), want("Bitangents"));
    assert_eq!(a.colors.concat(), want("Vertex Colors"));
}

#[test]
fn an_old_shape_leaves_out_triangles_past_its_vertices() {
    let mut b = fixture("TestNifFile_Animated_LE.nif");
    let whole = one(&b, 50).unwrap().triangles;
    let raw: Vec<u8> = whole
        .iter()
        .flatten()
        .flat_map(|i| (*i as u16).to_le_bytes())
        .collect();
    let at = find(&b, &raw);
    b[at + 1] = 0xFF;
    assert_eq!(one(&b, 50).unwrap().triangles, whole[1..]);
}

/// Vanilla SE files hold such shapes beside the new ones.
#[test]
fn an_old_shape_in_an_se_file() {
    let le = fixture("TestNifFile_Animated_LE.nif");
    let mut b = le.clone();
    let line = b.iter().position(|c| *c == b'\n').unwrap() + 1;
    // Version, endian, user version, block count.
    let at = line + 13;
    assert_eq!(b[at..at + 4], 83u32.to_le_bytes());
    b[at] = 100;
    let (new, old) = (one(&b, 50).unwrap(), one(&le, 50).unwrap());
    assert_eq!(new.positions, old.positions);
    assert_eq!((new.colors, new.triangles), (old.colors, old.triangles));
}

/// This file has no weights in its NiSkinData.
#[test]
fn weights_do_not_come_from_the_skin_data() {
    for (_, a) in all(&fixture("TestNifFile_Skinned_NoNiSkinDataWeights.nif")) {
        let s = a.unwrap().skin.unwrap();
        assert_eq!(s.weights.len(), 136 * 2);
        assert!(s.weights.chunks(2).all(|r| r[0] + r[1] == 1.0));
    }
}

/// The first vertex of the first partition that hangs on one bone alone: its four weights, then its four bones.
fn first_weights(b: &mut [u8]) -> usize {
    let skin = body(b, b"NiSkinPartition");
    // 1.0 and three zeros as half floats.
    skin.start + find(&b[skin], &[0, 0x3C, 0, 0, 0, 0, 0, 0])
}

#[test]
fn a_vertex_on_two_bones() {
    let mut b = fixture("TestNifFile_Skinned_SE.nif");
    let before = one(&b, 3).unwrap().skin.unwrap().weights;
    let at = first_weights(&mut b);
    // 0.75 and 0.25.
    b[at..at + 4].copy_from_slice(&[0, 0x3A, 0, 0x34]);
    (b[at + 8], b[at + 9]) = (0, 1);
    let after = one(&b, 3).unwrap().skin.unwrap().weights;
    let changed: Vec<_> = (0..136)
        .filter(|v| before[2 * v..][..2] != after[2 * v..][..2])
        .collect();
    assert_eq!(changed.len(), 1);
    assert_eq!(after[2 * changed[0]..][..2], [0.75, 0.25]);
}

#[test]
fn a_bone_past_the_list_is_an_error() {
    let mut b = fixture("TestNifFile_Skinned_SE.nif");
    let at = first_weights(&mut b);
    b[at + 8] = 9;
    let e = one(&b, 3).unwrap_err();
    assert!(e.contains("bone 9 of 2"), "{e}");
    // Without weight it says nothing.
    b[at + 8] = 0;
    b[at + 9] = 9;
    assert!(one(&b, 3).is_ok());
}

#[test]
fn a_dropped_triangle_does_not_shift_part() {
    let mut b = fixture("TestNifFile_Skinned_SE.nif");
    let first = one(&b, 3).unwrap().triangles[0]
        .map(|i| (i as u16).to_le_bytes())
        .concat();
    let skin = body(&mut b, b"NiSkinPartition");
    // `Triangles Copy` ends the partition; `Triangles` comes before it.
    let copy = b[skin.clone()]
        .windows(6)
        .rposition(|w| w == first)
        .unwrap();
    b[skin.start + copy..][..2].copy_from_slice(&[0xFF, 0xFF]);
    let a = one(&b, 3).unwrap();
    assert_eq!((a.triangles.len(), a.part), (67, vec![32; 67]));
}

#[test]
fn part_is_minus_one_when_unknown() {
    let mut b = fixture("TestNifFile_Skinned_SE.nif");
    let skin = body(&mut b, b"BSDismemberSkinInstance");
    let h = Header::parse(&b).unwrap();
    let block = h.offsets.iter().position(|o| *o == skin.start).unwrap();
    // One body part ends the block, after their count: none left.
    let mut own = b[skin].to_vec();
    own.truncate(own.len() - 4);
    let count = own.len() - 4;
    assert_eq!(own[count..], 1u32.to_le_bytes());
    own[count] = 0;
    let mut doc = nif::write::NifDoc::open(&b).unwrap();
    doc.set_block(block as u32, own);
    doc.rebuild_header();
    let a = one(&doc.bytes(), 3).unwrap();
    assert_eq!(a.part, vec![-1; 68]);
}

#[test]
fn what_is_no_mesh_is_named() {
    let le = all(&fixture("TestNifFile_Animated_LE.nif"));
    assert_eq!(le.last().unwrap().1, Err("is a particle system".into()));
    let mut n = Nif::new(83);
    n.block("NiTriStrips", scenes::shape(83, -1, -1, -1).1);
    let e = one(&n.bytes(), 0).unwrap_err();
    assert!(e.contains("made of strips"), "{e}");
}

/// Where field `name` of a block is in the file, and its elements.
fn at(b: &[u8], block: usize, name: &str) -> (usize, Vec<usize>) {
    let h = Header::parse(b).unwrap();
    let fields = nif::schema::read(&h, b, block, usize::MAX).unwrap();
    let f = fields.iter().find(|f| f.name == name).unwrap();
    let start = h.offsets[block];
    let items = match &f.value {
        nif::schema::Value::Array { items, .. } => items.iter().map(|i| start + i.at).collect(),
        _ => vec![],
    };
    (start + f.at, items)
}

fn block_of(b: &[u8], kind: &[u8]) -> usize {
    let h = Header::parse(b).unwrap();
    (0..h.sizes.len()).find(|i| h.kind(*i) == kind).unwrap()
}

/// `b` with another body for `block`.
fn with_body(b: &[u8], block: usize, body: Vec<u8>) -> Vec<u8> {
    let mut doc = nif::write::NifDoc::open(b).unwrap();
    doc.set_block(block as u32, body);
    doc.bytes()
}

fn own(b: &[u8], block: usize) -> Vec<u8> {
    let h = Header::parse(b).unwrap();
    b[h.offsets[block]..][..h.sizes[block] as usize].to_vec()
}

#[test]
fn skin_matrices_are_rotation_scale_and_place() {
    let mut b = fixture("TestNifFile_Skinned_SE.nif");
    let before = one(&b, 3).unwrap().skin.unwrap();
    let data = block_of(&b, b"NiSkinData");
    let bone = at(&b, data, "Bone List").1[1];
    let skin = Header::parse(&b).unwrap().offsets[data];
    // Rotation, translation, scale.
    let put = |b: &mut Vec<u8>, at: usize, from: f32| {
        for i in 0..12 {
            b[at + 4 * i..][..4].copy_from_slice(&(from + i as f32).to_le_bytes());
        }
        b[at + 48..][..4].copy_from_slice(&2f32.to_le_bytes());
    };
    put(&mut b, bone, 1.0);
    put(&mut b, skin, 21.0);
    let want = |f: f32| {
        let row = |i: f32| {
            let r = f + 3.0 * i;
            [2.0 * r, 2.0 * (r + 1.0), 2.0 * (r + 2.0), f + 9.0 + i]
        };
        [row(0.0), row(1.0), row(2.0), [0.0, 0.0, 0.0, 1.0]]
    };
    let s = one(&b, 3).unwrap().skin.unwrap();
    assert_eq!(s.skin2bone, [before.skin2bone[0], want(1.0)]);
    assert_eq!(s.root2skin, want(21.0));
    assert_eq!(s.weights, before.weights);
}

#[test]
fn a_skin_that_counts_two_ways_is_an_error() {
    let b = fixture("TestNifFile_Skinned_SE.nif");
    let data = block_of(&b, b"NiSkinData");
    let start = Header::parse(&b).unwrap().offsets[data];
    let (list, bones) = at(&b, data, "Bone List");
    let mut body = own(&b, data);
    body.truncate(bones[1] - start);
    let count = at(&b, data, "Num Bones").0 - start;
    body[count..count + 4].copy_from_slice(&1u32.to_le_bytes());
    assert!(list > start);
    let e = one(&with_body(&b, data, body), 3).unwrap_err();
    assert!(e.contains("count different bones"), "{e}");
}

/// Two partitions, of body parts 32 and 34, and a triangle that is left out of the first.
#[test]
fn each_triangle_has_the_part_of_its_partition() {
    let b = fixture("TestNifFile_Skinned_SE.nif");
    let skin = block_of(&b, b"NiSkinPartition");
    let start = Header::parse(&b).unwrap().offsets[skin];
    let first = at(&b, skin, "Partitions").1[0] - start;
    let mut body = own(&b, skin);
    let again = body[first..].to_vec();
    body.extend(&again);
    body[..4].copy_from_slice(&2u32.to_le_bytes());
    let mut b = with_body(&b, skin, body);
    let dismember = block_of(&b, b"BSDismemberSkinInstance");
    let mut body = own(&b, dismember);
    let count = body.len() - 8;
    body[count..count + 4].copy_from_slice(&2u32.to_le_bytes());
    body.extend([1, 1, 34, 0]);
    b = with_body(&b, dismember, body);
    let a = one(&b, 3).unwrap();
    assert_eq!(a.part, [vec![32; 68], vec![34; 68]].concat());
    let start = Header::parse(&b).unwrap().offsets[skin];
    let second = at(&b, skin, "Partitions").1[1];
    // `Triangles Copy` ends a partition.
    let copy = second - 68 * 6;
    assert!(copy > start);
    b[copy..copy + 2].copy_from_slice(&[0xFF, 0xFF]);
    let a = one(&b, 3).unwrap();
    assert_eq!(a.part, [vec![32; 67], vec![34; 68]].concat());
    assert_eq!(a.triangles.len(), 135);
}

/// The weights are in the partition alone, which counts vertices its own way.
#[test]
fn an_le_skin_without_weights_is_an_error() {
    let b = fixture("optimize_input_LE.nif");
    let data = block_of(&b, b"NiSkinData");
    let start = Header::parse(&b).unwrap().offsets[data];
    let bones = at(&b, data, "Bone List").1;
    let has = at(&b, data, "Has Vertex Weights").0 - start;
    let old = own(&b, data);
    // Transform, sphere and count of each bone.
    let mut body = old[..bones[0] - start].to_vec();
    for at in &bones {
        body.extend(&old[at - start..][..70]);
    }
    body[has] = 0;
    let e = one(&with_body(&b, data, body), 3).unwrap_err();
    assert!(e.contains("no weights"), "{e}");
}

/// Seven shapes of mods have an empty copy of their vertices in the shape's own block, and no triangles there.
#[test]
fn an_empty_copy_beside_the_partition_is_passed_over() {
    let b = fixture("TestNifFile_Skinned_Dynamic_SE.nif");
    let start = Header::parse(&b).unwrap().offsets[3];
    let mut body = own(&b, 3);
    let [triangles, size] = ["Num Triangles", "Data Size"].map(|f| at(&b, 3, f).0 - start);
    body[triangles..triangles + 2].copy_from_slice(&[0, 0]);
    // The size of a record, in fours.
    let desc = at(&b, 3, "Vertex Desc").0 - start;
    let copy = 136 * 4 * usize::from(body[desc] % 16);
    assert!(copy > 0);
    body[size..size + 4].copy_from_slice(&(copy as u32).to_le_bytes());
    body.splice(size + 4..size + 4, vec![0; copy]);
    let with = one(&with_body(&b, 3, body), 3).unwrap();
    assert_eq!(with, one(&b, 3).unwrap());
    assert_eq!(with.triangles.len(), 68);
}
