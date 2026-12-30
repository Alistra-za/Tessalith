//! `sdc nif shape`: arrays into a mesh (Note QC).
mod builder;
use builder::scenes::{bstri_named, lsp, node, texset};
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
fn a_skinned_shape_is_refused_in_one_sentence() {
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
    assert_ne!((new.shader, new.alpha), (Some(2), Some(4)));
    let of = &m.lighting[&new.shader.unwrap()];
    assert_ne!(of.texture_set, Some(3));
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
