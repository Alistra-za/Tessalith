//! `sdc nif shape`: arrays into a mesh (Note QC).
mod builder;
use builder::scenes::{blank, bstri_named, effect, lsp, node, texset, two};
use builder::Nif;
use nif::arrays::{shape_arrays, ShapeArrays};
use nif::blocks::{Changed, Note, Refused};
use nif::graph::read_graph;
use nif::header::Header;
use nif::model::read_model;
use nif::put_shape::{put, Arrays, Target};

const MODEL_SPACE: u32 = 1 << 12;

/// Root (0) with "A" (1; shader 2, texture set 3, alpha 4) and "B" (5) with nothing.
fn scene(slsf1: u32, texture: &str) -> Vec<u8> {
    let mut n = Nif::new(100);
    let (root, a, b) = (n.string("Root"), n.string("A"), n.string("B"));
    n.block("NiNode", node(root, &[], &[1, 5]));
    n.block("BSTriShape", bstri_named(a, 2, 4));
    let mut shader = lsp(0, 3);
    shader[16..20].copy_from_slice(&slsf1.to_le_bytes());
    n.block("BSLightingShaderProperty", shader);
    n.block(
        "BSShaderTextureSet",
        texset(&[texture, "", "", "", "", "", "", "", ""]),
    );
    n.block("NiAlphaProperty", {
        let mut d = builder::W::default().i32(-1).u32(0).i32(-1).u16(4844).0;
        d.push(128);
        d
    });
    n.block("BSTriShape", bstri_named(b, -1, -1));
    n.bytes()
}

/// A quad in the plane z = 0, seen from +Z, with U along x and V against y.
fn quad() -> Arrays {
    Arrays {
        key: "q".into(),
        positions: vec![
            [0.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [2.0, 2.0, 0.0],
            [0.0, 2.0, 0.0],
        ],
        uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        normals: vec![[0.0, 0.0, 1.0]; 4],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        ..Arrays::default()
    }
}

fn replace(b: &[u8], a: &Arrays) -> Result<Changed, Refused> {
    put(b, a, &Target::Replace(b"A"))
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

#[test]
fn the_shape_gets_the_arrays_and_keeps_the_rest() {
    let b = scene(1 << 31, "a.dds");
    let c = replace(&b, &quad()).unwrap();
    let got = read(&c.bytes, 1);
    let want = quad();
    assert_eq!(got.positions, want.positions);
    assert_eq!(got.uvs, want.uvs);
    assert_eq!(got.triangles, want.triangles);
    // V grows towards -y, U towards +x.
    for i in 0..4 {
        assert!(got.tangents[i][1] < -0.99, "{:?}", got.tangents[i]);
        assert!(got.bitangents[i][0] > 0.99, "{:?}", got.bitangents[i]);
    }
    assert!(got.colors.is_empty());
    // Name to collision, then skin, shader and alpha.
    assert_eq!(body(&c.bytes, 1)[..72], body(&b, 1)[..72]);
    assert_eq!(body(&c.bytes, 1)[88..100], body(&b, 1)[88..100]);
    // The middle of the box, and the farthest vertex.
    let sphere: Vec<f32> = body(&c.bytes, 1)[72..88]
        .chunks(4)
        .map(|x| f32::from_le_bytes(x.try_into().unwrap()))
        .collect();
    assert_eq!(sphere, [1.0, 1.0, 0.0, 2f32.sqrt()]);
    // Position 16, UV 4, normal 4, tangent 4.
    let desc = u64::from_le_bytes(body(&c.bytes, 1)[100..108].try_into().unwrap());
    assert_eq!((desc & 15, desc >> 44), (7, 0x1b));
    for block in [0, 2, 3, 4, 5] {
        assert_eq!(body(&c.bytes, block), body(&b, block), "block {block}");
    }
    assert!(
        told(&c).contains("4 vertices and 2 triangles"),
        "{}",
        told(&c)
    );
    assert!(told(&c).contains(".tri"), "{}", told(&c));
    // The same arrays again change nothing.
    let again = replace(&c.bytes, &read_back(&c.bytes, 1)).unwrap();
    assert_eq!(again.bytes, c.bytes);
    assert!(!told(&again).contains(".tri"), "{}", told(&again));
}

fn read_back(b: &[u8], block: u32) -> Arrays {
    let g = read(b, block);
    Arrays {
        key: "q".into(),
        positions: g.positions,
        uvs: g.uvs,
        normals: g.normals,
        tangents: g.tangents,
        bitangents: g.bitangents,
        colors: g.colors,
        triangles: g.triangles,
        world: Some(g.world),
        ..Arrays::default()
    }
}

#[test]
fn a_mirrored_texture_turns_the_tangent_frame() {
    let b = scene(1 << 31, "a.dds");
    let mut a = quad();
    a.uvs.iter_mut().for_each(|uv| uv[0] = 1.0 - uv[0]);
    let got = read(&replace(&b, &a).unwrap().bytes, 1);
    assert!(got.bitangents[0][0] < -0.99, "{:?}", got.bitangents[0]);
    assert!(got.tangents[0][1] < -0.99, "{:?}", got.tangents[0]);
}

#[test]
fn colours_round_and_a_given_frame_stays() {
    let b = scene(1 << 31, "a.dds");
    let mut a = quad();
    a.colors = vec![[0.5, 0.0, 1.0, 0.25]; 4];
    a.tangents = vec![[1.0, 0.0, 0.0]; 4];
    a.bitangents = vec![[0.0, 1.0, 0.0]; 4];
    let got = read(&replace(&b, &a).unwrap().bytes, 1);
    assert_eq!(got.colors[0], [128.0, 0.0, 255.0, 64.0].map(|v| v / 255.0));
    assert!(got.tangents[0][0] > 0.99 && got.bitangents[0][1] > 0.99);
    // A short or a somewhat long one stays, as the game has such; one past what a byte holds is made 1 long.
    a.tangents = vec![
        [0.25, 0.0, 0.0],
        [0.9, 0.9, 0.0],
        [3.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
    ];
    let c = replace(&b, &a).unwrap();
    assert!(
        told(&c).contains("q_tan: 1 is no unit vector"),
        "{}",
        told(&c)
    );
    let got = read(&c.bytes, 1).tangents;
    let near = |x: f32, y: f32| (x - y).abs() < 0.005;
    assert!(
        near(got[0][0], 0.25) && near(got[1][1], 0.9) && near(got[2][0], 1.0),
        "{got:?}"
    );
}

#[test]
fn model_space_normals_store_none() {
    let b = scene(1 << 31 | MODEL_SPACE, "a.dds");
    let c = replace(&b, &quad()).unwrap();
    let got = read(&c.bytes, 1);
    assert!(got.normals.is_empty() && got.tangents.is_empty());
    assert!(told(&c).contains("model space"), "{}", told(&c));
    let mut a = quad();
    a.normals.clear();
    assert!(replace(&b, &a).is_ok());
}

#[test]
fn what_is_told() {
    let b = scene(1 << 31, "a.dds");
    let mut a = quad();
    a.positions.push([9.0, 9.0, 9.0]);
    a.uvs.push([0.0, 0.0]);
    a.normals.push([0.0, 0.0, 3.0]);
    a.triangles.push([1, 1, 2]);
    let c = replace(&b, &a).unwrap();
    let t = told(&c);
    for want in [
        "1 triangle has no area",
        "1 vertex is in no triangle",
        "q_n: 1 is no unit vector",
    ] {
        assert!(t.contains(want), "{want}: {t}");
    }
    assert!(read(&c.bytes, 1).normals[4][2] > 0.99);
    // Corners the other way round than the normals say.
    let mut a = quad();
    a.triangles = vec![[0, 2, 1], [0, 3, 2]];
    let t = told(&replace(&b, &a).unwrap());
    assert!(t.contains("face away from their normals"), "{t}");
}

#[test]
fn what_is_refused() {
    type Edit = &'static dyn Fn(&mut Arrays);
    let b = scene(1 << 31, "a.dds");
    let why = |f: &dyn Fn(&mut Arrays)| {
        let mut a = quad();
        f(&mut a);
        replace(&b, &a).unwrap_err().to_string()
    };
    let cases: [(Edit, &str); 12] = [
        (&|a| a.triangles[1][2] = 4, "q_t: row 1 names vertex 4 of 4"),
        (
            &|a| a.triangles[0][0] = -1,
            "q_t: row 0 names vertex -1 of 4",
        ),
        (&|a| a.triangles.clear(), "q_t: no rows"),
        (&|a| a.positions.clear(), "q_v: no rows"),
        (&|a| a.positions[2][1] = f32::NAN, "q_v: row 2"),
        (&|a| a.uvs[3][0] = 1e9, "q_uv: row 3"),
        (&|a| a.normals[1] = [0.0; 3], "q_n: row 1"),
        (&|a| a.colors = vec![[2.0; 4]; 4], "q_c: row 0"),
        (&|a| a.normals.truncate(3), "q_n: 3 rows"),
        (&|a| a.uvs.clear(), "q_uv"),
        (&|a| a.normals.clear(), "q_n"),
        (&|a| a.tangents = vec![[1.0, 0.0, 0.0]; 4], "q_bit"),
    ];
    for (f, want) in cases {
        let got = why(f);
        assert!(got.contains(want), "{want}: {got}");
    }
    let many = why(&|a| {
        a.positions.resize(65_536, [0.0; 3]);
        a.uvs.resize(65_536, [0.0; 2]);
        a.normals.resize(65_536, [0.0, 0.0, 1.0]);
    });
    assert!(many.contains("65535"), "{many}");
    // Without a texture, UVs may be left out.
    let plain = scene(1 << 31, "");
    let mut a = quad();
    a.uvs.clear();
    assert!(replace(&plain, &a).is_ok());
    for (target, want) in [(&b"C"[..], "no shape C"), (b"#2", "no shape #2")] {
        let e = put(&b, &quad(), &Target::Replace(target)).unwrap_err();
        assert!(e.to_string().contains(want), "{e}");
    }
}

#[test]
fn a_skinned_shape_needs_weights() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");
    let b = std::fs::read(format!("{dir}TestNifFile_Skinned_SE.nif")).unwrap();
    let m = read_model(&b).unwrap();
    let block = format!("#{}", m.shapes[0].block);
    for target in [
        Target::Replace(block.as_bytes()),
        Target::Like {
            shape: block.as_bytes(),
            under: b"",
            name: b"N",
        },
    ] {
        let e = put(&b, &quad(), &target).unwrap_err().to_string();
        assert!(e.contains("skinned") && !e.contains('\n'), "{e}");
    }
}

#[test]
fn like_makes_a_shape_with_copies_of_shader_texture_set_and_alpha() {
    let b = scene(1 << 31, "a.dds");
    let like = Target::Like {
        shape: b"A",
        under: b"",
        name: b"New",
    };
    let c = put(&b, &quad(), &like).unwrap();
    let kinds: Vec<&str> = c.added.iter().map(|a| a.1.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "BSLightingShaderProperty",
            "BSShaderTextureSet",
            "NiAlphaProperty",
            "BSTriShape"
        ]
    );
    let m = read_model(&c.bytes).unwrap();
    let new = m.shapes.iter().find(|s| s.name.as_deref() == Some("New"));
    let new = new.unwrap();
    assert_eq!((new.shader, new.alpha), (Some(6), Some(8)));
    assert_eq!(m.lighting[&6].texture_set, Some(7));
    assert_eq!(read(&c.bytes, new.block).positions, quad().positions);
    let g = read_graph(&Header::parse(&c.bytes).unwrap(), &c.bytes);
    assert_eq!(g.parent[&new.block], 0);
    for block in 1..6 {
        assert_eq!(body(&c.bytes, block), body(&b, block), "block {block}");
    }
    // A name the file has is told.
    let like = Target::Like {
        shape: b"A",
        under: b"",
        name: b"B",
    };
    let t = told(&put(&b, &quad(), &like).unwrap());
    assert!(t.contains("NameTwice"), "{t}");
}

/// `b` with other bytes at `at` of a block.
fn patched(b: &[u8], block: u32, at: usize, bytes: &[u8]) -> Vec<u8> {
    let mut doc = nif::write::NifDoc::open(b).unwrap();
    doc.patch(block, at, bytes).unwrap();
    doc.bytes()
}

fn floats(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// Root (0) with "A" (1), the node "N" (6) and "B" (5), in this order; "A" is of `kind` and ends with `tail`, and
/// its shader is `shader`. The emitter (7) starts particles from "A" when `emitter`.
fn other(kind: &str, tail: &[u8], shader: (&str, Vec<u8>), emitter: bool) -> Vec<u8> {
    let mut n = Nif::new(100);
    let (root, a, b, under) = (
        n.string("Root"),
        n.string("A"),
        n.string("B"),
        n.string("N"),
    );
    n.block("NiNode", node(root, &[], &[1, 6, 5]));
    n.block(kind, [bstri_named(a, 2, -1), tail.to_vec()].concat());
    n.block(shader.0, shader.1);
    n.block(
        "BSShaderTextureSet",
        texset(&["a.dds", "", "", "", "", "", "", "", ""]),
    );
    n.block("NiAlphaProperty", {
        let mut d = builder::W::default().i32(-1).u32(0).i32(-1).u16(4844).0;
        d.push(128);
        d
    });
    n.block("BSTriShape", bstri_named(b, -1, -1));
    n.block("NiNode", node(under, &[], &[]));
    if emitter {
        let list = Some(("Num Emitter Meshes", 1));
        n.block("NiPSysMeshEmitter", blank("NiPSysMeshEmitter", &[], list));
    }
    n.bytes()
}

fn lit(slsf1: u32) -> (&'static str, Vec<u8>) {
    let mut shader = lsp(0, 3);
    shader[16..20].copy_from_slice(&slsf1.to_le_bytes());
    ("BSLightingShaderProperty", shader)
}

#[test]
fn the_sphere_is_about_the_middle_of_the_box() {
    let b = scene(1 << 31, "a.dds");
    let mut a = quad();
    // Neither the mean of the corners nor the smallest sphere has this middle.
    a.positions = vec![
        [0.0, 0.0, 0.0],
        [4.0, 0.0, 0.0],
        [2.0, 4.0, 0.0],
        [1.0, 1.0, 0.0],
    ];
    let c = replace(&b, &a).unwrap();
    assert_eq!(
        body(&c.bytes, 1)[72..88],
        floats(&[2.0, 2.0, 0.0, 8f32.sqrt()])
    );
}

#[test]
fn a_place_that_is_not_the_roots_is_told() {
    let still = scene(1 << 31, "a.dds");
    let t = told(&replace(&still, &quad()).unwrap());
    assert!(!t.contains("stands at"), "{t}");
    // Name, extra data count, controller, flags, then the translation.
    let moved = patched(&still, 1, 16, &floats(&[0.0, 9.5, 0.25]));
    let t = told(&replace(&moved, &quad()).unwrap());
    assert!(
        t.contains("q_v counts from the shape, which stands at 0, 9.5, 0.25"),
        "{t}"
    );
    // With the shape's own place in the arrays there is nothing to tell; with another, that it isn't applied.
    let place = |y| {
        let mut a = quad();
        a.world = Some([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, y],
            [0.0, 0.0, 1.0, 0.25],
            [0.0, 0.0, 0.0, 1.0],
        ]);
        told(&replace(&moved, &a).unwrap())
    };
    assert!(!place(9.5).contains("stands at"), "{}", place(9.5));
    let t = place(1.0);
    assert!(
        t.contains("q_world isn't applied: q_v counts from the shape, which stands at"),
        "{t}"
    );
    // A node: the new shape counts from it.
    let b = patched(
        &other("BSTriShape", &[], lit(1 << 31), false),
        6,
        16,
        &floats(&[3.0, 0.0, 0.0]),
    );
    let like = Target::Like {
        shape: b"A",
        under: b"N",
        name: b"New",
    };
    let t = told(&put(&b, &quad(), &like).unwrap());
    assert!(
        t.contains("counts from the node that holds the new shape, which stands at 3, 0, 0"),
        "{t}"
    );
}

#[test]
fn under_another_node() {
    let b = other("BSTriShape", &[], lit(1 << 31), false);
    let like = Target::Like {
        shape: b"A",
        under: b"N",
        name: b"New",
    };
    let c = put(&b, &quad(), &like).unwrap();
    let m = read_model(&c.bytes).unwrap();
    let new = m.shapes.iter().find(|s| s.name.as_deref() == Some("New"));
    let g = read_graph(&Header::parse(&c.bytes).unwrap(), &c.bytes);
    assert_eq!(g.parent[&new.unwrap().block], 6);
    // "B" comes after "N" in the tree.
    let t = told(&c);
    assert!(t.contains("Index3d") && t.contains("\"B\""), "{t}");
    assert!(!t.contains("switch node"), "{t}");
}

#[test]
fn under_a_switch_node_is_told() {
    let b = scene(1 << 31, "a.dds");
    let switch = nif::nodes::NewNode {
        kind: "NiSwitchNode",
        name: b"S",
        under: b"",
        at: [0.0; 3],
        holds: &[],
    };
    let b = nif::nodes::add_node(&b, &switch).unwrap().bytes;
    let like = Target::Like {
        shape: b"A",
        under: b"S",
        name: b"New",
    };
    let t = told(&put(&b, &quad(), &like).unwrap());
    assert!(t.contains("switch node"), "{t}");
}

/// The block table and the geometry reader don't know it, and no mesh of the game has one.
#[test]
fn a_shape_with_levels_is_refused_by_its_kind() {
    let b = other("BSMeshLODTriShape", &[0; 12], lit(1 << 31), false);
    let e = replace(&b, &quad()).unwrap_err().to_string();
    assert!(e.contains("A is a BSMeshLODTriShape"), "{e}");
}

/// An emitter mesh gets the copy, in half floats: positions, normals, triangles. The normals are there also when the
/// records have none.
#[test]
fn an_emitter_mesh_gets_its_copy() {
    let half = |v: f32| half::f16::from_f32(v).to_le_bytes();
    let a = quad();
    let mut want = (4u32 * 6 + 2 * 3).to_le_bytes().to_vec();
    for v in [&a.positions, &a.normals] {
        want.extend(v.as_flattened().iter().flat_map(|x| half(*x)));
    }
    want.extend([0u16, 1, 2, 0, 2, 3].iter().flat_map(|v| v.to_le_bytes()));
    for slsf1 in [1 << 31, 1 << 31 | MODEL_SPACE] {
        let b = other("BSTriShape", &[], lit(slsf1), true);
        let c = replace(&b, &a).unwrap();
        let block = body(&c.bytes, 1);
        assert_eq!(block[block.len() - want.len()..], want[..], "{slsf1:#x}");
    }
}

#[test]
fn an_effect_shader_needs_uvs_for_its_texture_and_no_normals() {
    let b = other(
        "BSTriShape",
        &[],
        ("BSEffectShaderProperty", effect("t.dds", "")),
        false,
    );
    let mut a = quad();
    a.normals.clear();
    let c = replace(&b, &a).unwrap();
    assert!(read(&c.bytes, 1).tangents.is_empty());
    a.uvs.clear();
    let e = replace(&b, &a).unwrap_err().to_string();
    assert!(e.contains("q_uv"), "{e}");
}

#[test]
fn what_can_not_be_changed() {
    let b = scene(1 << 31, "a.dds");
    // Landscape and eye data, in the layout behind the sphere and three refs.
    for flag in [0x80u64, 0x100] {
        let b = patched(&b, 1, 100, &(flag << 44).to_le_bytes());
        let e = replace(&b, &quad()).unwrap_err().to_string();
        assert!(e.contains("eye, landscape"), "{flag:#x}: {e}");
    }
    let e = replace(&two(83), &quad()).unwrap_err();
    assert_eq!(e, Refused::Le);
    let mut a = quad();
    a.positions[1][0] = 1e20;
    let e = replace(&b, &a).unwrap_err().to_string();
    assert!(e.contains("q_v: row 1") && e.contains("1e18"), "{e}");
}

#[test]
fn a_facegen_head_is_refused() {
    let b = other("BSDynamicTriShape", &[0; 4], lit(1 << 31), false);
    let e = replace(&b, &quad()).unwrap_err().to_string();
    assert!(e.contains("FaceGen"), "{e}");
}
