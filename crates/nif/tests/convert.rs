//! LE to SE (Note KY).
mod builder;
use builder::{Nif, W};
use nif::arrays::{shape_arrays, ShapeArrays};
use nif::convert::{to_se, within, Options};
use nif::geom::skin_partition::read_skin_partition;
use nif::graph::read_graph;
use nif::header::Header;
use nif::model::read_model;
use nif::schema::{is_a, links, read, Value};
use nif::write::NifDoc;

fn header(b: &[u8]) -> Header {
    Header::parse(b).unwrap()
}

fn fixture(name: &str) -> Vec<u8> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");
    std::fs::read(format!("{dir}{name}")).unwrap()
}

fn se(b: &[u8]) -> (Vec<u8>, Vec<String>) {
    let c = to_se(b, &Options::default()).unwrap();
    same(b, &c.bytes, "");
    (c.bytes, c.notes)
}

fn refused(b: &[u8]) -> String {
    to_se(b, &Options::default()).unwrap_err()
}

fn kinds(b: &[u8]) -> Vec<String> {
    let h = header(b);
    let all = 0..h.sizes.len();
    all.map(|i| String::from_utf8_lossy(h.kind(i)).into_owned())
        .collect()
}

fn body(b: &[u8], i: usize) -> &[u8] {
    let h = header(b);
    &b[h.offsets[i]..][..h.sizes[i] as usize]
}

/// The number in the field `name` of a block.
fn number(b: &[u8], i: usize, name: &str) -> u64 {
    let of = read(&header(b), b, i, 0).unwrap();
    match of.iter().find(|n| n.name == name).unwrap().value {
        Value::Uint(v) => v,
        Value::Int(v) => v as u64,
        Value::Bitfield { raw, .. } => raw,
        Value::Ref { to, .. } => to as u32 as u64,
        ref v => panic!("{v:?}"),
    }
}

/// The data of a shape. Four vertices of a quad in the plane z = 0, of which the texture's U goes along x.
#[derive(Clone)]
struct Quad {
    n: usize,
    normals: Option<[f32; 3]>,
    tangents: bool,
    colors: Option<[f32; 4]>,
    uv_sets: u16,
    triangles: Vec<[u16; 3]>,
}

const QUAD: Quad = Quad {
    n: 4,
    normals: Some([0.0, 0.0, 1.0]),
    tangents: true,
    colors: None,
    uv_sets: 1,
    triangles: vec![],
};

fn quad() -> Quad {
    Quad {
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        ..QUAD
    }
}

const CORNERS: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

impl Quad {
    fn body(&self) -> Vec<u8> {
        let each = |w: W, v: &dyn Fn(usize) -> Vec<f32>| (0..self.n).fold(w, |w, i| w.fs(&v(i)));
        let w = W::default().u32(0).u16(self.n as u16).u16(0).u8(1);
        let w = each(w, &|i| vec![CORNERS[i % 4][0], CORNERS[i % 4][1], 0.0]);
        let flags = self.uv_sets | if self.tangents { 0x1000 } else { 0 };
        let w = w.u16(flags).u32(0).u8(u8::from(self.normals.is_some()));
        let w = match self.normals {
            None => w,
            Some(v) => {
                let w = each(w, &|_| v.to_vec());
                match self.tangents {
                    true => each(each(w, &|_| vec![0.0, 1.0, 0.0]), &|_| {
                        vec![0.75, 0.5, -0.5]
                    }),
                    false => w,
                }
            }
        };
        let w = w
            .fs(&[1.0, 2.0, 3.0, 4.0])
            .u8(u8::from(self.colors.is_some()));
        let w = self.colors.iter().fold(w, |w, c| each(w, &|_| c.to_vec()));
        let w = (0..self.uv_sets).fold(w, |w, _| each(w, &|i| CORNERS[i % 4].to_vec()));
        let w = w.u16(0).i32(-1).u16(self.triangles.len() as u16);
        let w = w.u32(3 * self.triangles.len() as u32).u8(1);
        let t = self.triangles.as_flattened().iter();
        t.fold(w, |w, v| w.u16(*v)).u16(0).0
    }
}

/// From the name to the end of the transform and the collision.
fn av(name: i32) -> W {
    let w = W::default()
        .i32(name)
        .u32(0)
        .i32(-1)
        .u32(14)
        .fs(&[1.0, 2.0, 3.0]);
    let w = w.fs(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    w.f(2.0).i32(-1)
}

fn old_shape(name: i32, data: i32, skin: i32, shader: i32) -> W {
    let w = av(name).i32(data).i32(skin).u32(0).i32(-1).u8(0);
    w.i32(shader).i32(-1)
}

fn node(name: i32, children: &[i32]) -> W {
    let w = av(name).u32(children.len() as u32);
    children.iter().fold(w, |w, c| w.i32(*c)).u32(0)
}

/// Root (0) with "A" (1; data 2, shader 3 of `kind` and `flags`).
fn one(kind: &str, q: &Quad, shader: u32, flags: u32) -> Vec<u8> {
    let mut n = Nif::new(83);
    let (root, a) = (n.string("Root"), n.string("A"));
    n.block("NiNode", node(root, &[1]).0);
    let mut s = old_shape(a, 2, -1, 3);
    if kind == "BSLODTriShape" {
        s = s.u32(2).u32(1).u32(0);
    }
    n.block(kind, s.0);
    n.block("NiTriShapeData", q.body());
    let mut lsp = builder::scenes::lsp(shader, -1);
    lsp[16..20].copy_from_slice(&flags.to_le_bytes());
    n.block("BSLightingShaderProperty", lsp);
    n.bytes()
}

#[test]
fn a_static_shape_becomes_a_bstrishape() {
    let b = fixture("TestNifFile_Animated_LE.nif");
    let (c, notes) = se(&b);
    assert_eq!(notes, Vec::<String>::new());
    assert_eq!(header(&c).bsver, 100);
    let gone = ["NiTriShape", "NiTriShapeData"];
    assert!(!kinds(&c).iter().any(|k| gone.contains(&&k[..])));
    let new = nif::edit::validate::validate(&read_model(&c).unwrap(), None);
    let old = nif::edit::validate::validate(&read_model(&b).unwrap(), None);
    assert_eq!(new.len(), old.len(), "{new:?}");
    for (a, b) in arrays(&b).iter().zip(arrays(&c)) {
        // Its particle system has no arrays.
        let (Ok(a), Ok(b)) = (a, b) else { continue };
        for (x, y) in a.uvs.as_flattened().iter().zip(b.uvs.as_flattened()) {
            assert_eq!(half::f16::from_f32(*x).to_f32(), *y);
        }
        for (x, y) in a
            .normals
            .as_flattened()
            .iter()
            .zip(b.normals.as_flattened())
        {
            assert!((-1e-6..=2.0 / 255.0 + 1e-6).contains(&(x - y)), "{x} {y}");
        }
    }
}

#[test]
fn values_are_cut_off() {
    let q = Quad {
        normals: Some([0.0, 0.999, -1.0]),
        colors: Some([0.999, 0.5, 0.0, 1.0]),
        ..quad()
    };
    let (c, notes) = se(&one("NiTriShape", &q, 0, 0));
    assert_eq!(notes, Vec::<String>::new());
    assert_eq!(number(&c, 1, "Vertex Desc"), 0x3B << 44 | 0x0765_0400 | 8);
    // The description, the numbers of triangles and vertices, the size.
    let d = body(&c, 1);
    let at = d.len() - (4 * 32 + 12 + 4);
    assert_eq!(d[at - 8..at], [2, 0, 4, 0, 140, 0, 0, 0]);
    let record = &d[at + 32..at + 64];
    let of = |i: usize| f32::from_le_bytes(record[4 * i..4 * i + 4].try_into().unwrap());
    // The bitangent's x is no byte.
    assert_eq!([0, 1, 2, 3].map(of), [1.0, 0.0, 0.0, 0.75]);
    assert_eq!(record[16..20], [0x00, 0x3C, 0, 0]);
    assert_eq!(record[20..24], [127, 254, 0, 191]);
    assert_eq!(record[24..28], [127, 255, 127, 63]);
    assert_eq!(record[28..32], [254, 127, 0, 255]);
    assert_eq!(d[d.len() - 4..], [0; 4]);
    // The sphere stays, with the shader behind the skin.
    assert_eq!(
        d[at - 44..at - 28],
        *W::default().fs(&[1.0, 2.0, 3.0, 4.0]).0
    );
    assert_eq!(number(&c, 1, "Shader Property"), 2);
}

#[test]
fn odd_values_are_clamped() {
    let q = Quad {
        normals: Some([f32::NAN, 1.5, -7.0]),
        colors: Some([f32::NAN, 1.5, -0.5, 1.0]),
        ..quad()
    };
    let (c, notes) = se(&one("NiTriShape", &q, 0, 0));
    let said = "A has vertex colours outside of 0 to 1, which are cut off";
    assert_eq!(notes, ["A has values that are no numbers", said]);
    let d = body(&c, 1);
    let record = &d[d.len() - (4 * 32 + 12 + 4)..][..32];
    assert_eq!(record[20..23], [0, 255, 0]);
    assert_eq!(record[28..32], [0, 255, 0, 255]);
}

#[test]
fn white_colours_stay() {
    let q = Quad {
        colors: Some([1.0; 4]),
        ..quad()
    };
    let (c, _) = se(&one("NiTriShape", &q, 0, 0));
    assert_eq!(arrays(&c)[0].as_ref().unwrap().colors, [[1.0; 4]; 4]);
}

#[test]
fn everything_else_keeps_its_bytes() {
    for name in ["TestNifFile_Animated_LE.nif", "optimize_input_LE.nif"] {
        let b = fixture(name);
        let (c, _) = se(&b);
        let (h, n) = (header(&b), header(&c));
        let changes = |i: &usize| {
            let k = h.kind(*i);
            is_a(k, "NiGeometry") || k == b"NiTriShapeData" || k == b"NiSkinPartition"
        };
        // The number of each block in the new file: only the data of shapes goes.
        let mut new = vec![];
        let mut next = 0;
        for i in 0..h.sizes.len() {
            let gone = h.kind(i) == b"NiTriShapeData";
            new.push(if gone { -1 } else { next });
            next += i32::from(!gone);
        }
        assert_eq!(next as usize, n.sizes.len());
        assert!((0..h.sizes.len()).any(|i| !changes(&i)));
        for i in (0..h.sizes.len()).filter(|i| !changes(i)) {
            let mut want = body(&b, i).to_vec();
            for r in links(&h, &b, i).unwrap().refs.iter().filter(|r| r.to >= 0) {
                want[r.at..r.at + 4].copy_from_slice(&new[r.to as usize].to_le_bytes());
            }
            assert_eq!(h.kind(i), n.kind(new[i] as usize));
            assert!(want == body(&c, new[i] as usize), "{name}: block {i}");
        }
        assert_eq!(h.strings, n.strings);
        assert_eq!(h.roots(&b).unwrap(), n.roots(&c).unwrap());
    }
}

#[test]
fn an_empty_shape_stays_empty() {
    let mut n = Nif::new(83);
    let (root, a) = (n.string("Root"), n.string("A"));
    n.block("NiNode", node(root, &[1, 2]).0);
    n.block("NiTriShape", old_shape(a, -1, -1, -1).0);
    n.block("NiTriShape", old_shape(a, 3, -1, -1).0);
    let none = Quad {
        n: 0,
        triangles: vec![],
        ..quad()
    };
    n.block("NiTriShapeData", none.body());
    let c = to_se(&n.bytes(), &Options::default()).unwrap();
    assert_eq!(c.notes, Vec::<String>::new());
    assert_eq!(kinds(&c.bytes), ["NiNode", "BSTriShape", "BSTriShape"]);
    let want = av(a).raw(&[0; 16]).i32(-1).i32(-1).i32(-1).raw(&[0; 20]).0;
    for i in [1, 2] {
        links(&header(&c.bytes), &c.bytes, i).unwrap();
        assert_eq!(body(&c.bytes, i), want);
    }
}

#[test]
fn model_space_normals_drop_normals_and_tangents() {
    let (c, notes) = se(&one("NiTriShape", &quad(), 0, 1 << 12));
    assert!(
        notes.len() == 1 && notes[0].starts_with("A loses its normals"),
        "{notes:?}"
    );
    let desc = number(&c, 1, "Vertex Desc");
    assert_eq!(desc >> 44, 0x3);
    let bare = Quad {
        normals: None,
        tangents: false,
        ..quad()
    };
    let (d, notes) = se(&one("NiTriShape", &bare, 0, 1 << 12));
    assert_eq!((notes, d), (vec![], c));
}

#[test]
fn lod_sizes_are_dropped_with_a_note() {
    let (c, notes) = se(&one("BSLODTriShape", &quad(), 0, 0));
    assert!(notes[0].contains("three sizes"), "{notes:?}");
    assert_eq!(c, se(&one("NiTriShape", &quad(), 0, 0)).0);
}

#[test]
fn a_shared_data_block_goes_last() {
    // Two shapes use it, and one of them stays as it is: then it stays too.
    let of = |switch: bool| {
        let mut n = Nif::new(83);
        let (root, a, b) = (n.string("Root"), n.string("A"), n.string("B"));
        match switch {
            true => n.block("NiSwitchNode", node(root, &[2, 3]).u16(0).u32(0).0),
            false => n.block("NiNode", node(root, &[2, 3]).0),
        };
        n.block("NiTriShapeData", quad().body());
        n.block("NiTriShape", old_shape(a, 1, -1, -1).0);
        n.block("NiTriShape", old_shape(b, 1, -1, -1).0);
        se(&n.bytes())
    };
    let (c, notes) = of(false);
    assert_eq!(kinds(&c), ["NiNode", "BSTriShape", "BSTriShape"]);
    assert_eq!(notes, Vec::<String>::new());
    let (c, notes) = of(true);
    let left = ["NiSwitchNode", "NiTriShapeData", "BSTriShape", "NiTriShape"];
    assert_eq!(kinds(&c), left);
    assert!(
        notes.len() == 1 && notes[0].starts_with("B stays as it is"),
        "{notes:?}"
    );
}

#[test]
fn an_se_file_is_unchanged() {
    let b = fixture("TestNifFile_Skinned_SE.nif");
    let c = to_se(&b, &Options { head_part: true }).unwrap();
    assert!(c.bytes == b && c.notes.is_empty());
}

/// "A" (1) with a skin (3) of five bones and the partitions of the plan: the first has the vertices 2, 0 and 3, the
/// second 3, 1 and 0, and neither lists the bones in the order of the skin.
struct Skin {
    /// The partitions of the skins of "A" and "B".
    parts: [i32; 2],
    maps: [[u16; 3]; 2],
    bones: [Vec<u16>; 2],
    weights: [f32; 4],
    wide: u16,
    strips: u16,
    /// The second partition names a vertex's bones in another order.
    turned: bool,
    /// Whether a partition says that it has weights, triangles and bones.
    has: [u8; 3],
    /// How many partitions are written, whether they have a map, and the two bytes at their end.
    count: usize,
    mapped: bool,
    tail: [u8; 2],
    /// Triangles of the data that no partition has.
    more: Vec<[u16; 3]>,
    data: i32,
    kind: &'static str,
    shader: u32,
    second: bool,
}

fn skin() -> Skin {
    Skin {
        parts: [4, -1],
        maps: [[2, 0, 3], [3, 1, 0]],
        bones: [vec![4, 1, 3], vec![2, 4, 3, 1]],
        weights: [0.7, 0.2, 0.1, 0.0],
        wide: 4,
        strips: 0,
        turned: false,
        has: [1; 3],
        count: 2,
        mapped: true,
        tail: [0; 2],
        more: vec![],
        data: 2,
        kind: "NiTriShape",
        shader: 0,
        second: false,
    }
}

impl Skin {
    fn file(&self) -> Vec<u8> {
        let mut n = Nif::new(83);
        let (root, a) = (n.string("Root"), n.string("A"));
        let children = if self.second { &[1, 6][..] } else { &[1] };
        n.block("NiNode", node(root, children).0);
        n.block(self.kind, old_shape(a, self.data, 3, 5).0);
        let q = Quad {
            triangles: [&[[2, 0, 3], [3, 1, 0]], &self.more[..]].concat(),
            ..quad()
        };
        n.block("NiTriShapeData", q.body());
        // Data, partition, skeleton root, bones.
        let skin = |part: i32| {
            let w = W::default().i32(-1).i32(part).i32(0).u32(5);
            (0..5).fold(w, |w, _| w.i32(0)).0
        };
        n.block("NiSkinInstance", skin(self.parts[0]));
        let indices = [
            [[2, 0, 1, 0], [0, 1, 2, 0], [0, 1, 2, 0]],
            [[1, 3, 2, 1], [0, 1, 2, 1], [1, 3, 2, 1]],
        ];
        let mut w = W::default().u32(self.count as u32);
        for (p, ((map, bones), indices)) in
            (0..self.count).zip(self.maps.iter().zip(&self.bones).zip(indices))
        {
            let turn = |mut four: [u8; 4]| {
                four.rotate_left(usize::from(self.turned && p == 1));
                four
            };
            let mut weights = self.weights;
            weights.rotate_left(usize::from(self.turned && p == 1));
            w = w
                .u16(3)
                .u16(1)
                .u16(bones.len() as u16)
                .u16(self.strips)
                .u16(self.wide);
            w = bones.iter().fold(w, |w, b| w.u16(*b));
            let map = map.iter().take(if self.mapped { 3 } else { 0 });
            w = map.fold(w.u8(u8::from(self.mapped)), |w, v| w.u16(*v));
            w = w.u8(self.has[0]);
            let four = weights.into_iter().chain([0.0; 4]).take(self.wide.into());
            let four: Vec<f32> = four.collect();
            let [weighed, faces, boned] = self.has.map(usize::from);
            w = (0..3 * weighed).fold(w, |w, _| w.fs(&four));
            w = (0..self.strips)
                .fold(w, |w, _| w.u16(3))
                .u8(self.has[1])
                .raw(&[0, 0, 1, 0, 2, 0][..6 * faces])
                .u8(self.has[2]);
            for i in indices.into_iter().take(3 * boned) {
                let i: Vec<u8> = turn(i)
                    .into_iter()
                    .chain([0; 4])
                    .take(self.wide.into())
                    .collect();
                w = w.raw(&i);
            }
            w = w.raw(&self.tail);
        }
        n.block("NiSkinPartition", w.0);
        n.block(
            "BSLightingShaderProperty",
            builder::scenes::lsp_body(
                self.shader,
                &[],
                -1,
                match self.shader {
                    16 => &[0.0; 7],
                    6 => &[0.0; 3],
                    _ => &[],
                },
            ),
        );
        if self.second {
            let b = n.string("B");
            n.block("NiTriShape", old_shape(b, 7, 8, 5).0);
            n.block("NiTriShapeData", q.body());
            n.block("NiSkinInstance", skin(self.parts[1]));
        }
        n.bytes()
    }
}

#[test]
fn maps_bones_and_weights() {
    let b = skin().file();
    let (c, notes) = se(&b);
    assert_eq!(notes, Vec::<String>::new());
    let part = kinds(&c)
        .iter()
        .position(|k| k == "NiSkinPartition")
        .unwrap();
    let of = read_skin_partition(&header(&c), &c, part).unwrap();
    let bones = [[4, 1, 3, 4], [2, 4, 3, 4], [3, 4, 1, 4], [4, 1, 3, 4]];
    assert_eq!(of.vertices.bone_indices, bones);
    let d = body(&c, part);
    let size = of.vertex_size as usize;
    for v in 0..4 {
        // Behind the position, the UV, the normal and the tangent.
        let weights = &d[20 + v * size + 28..][..8];
        assert_eq!(weights, [0x9A, 0x39, 0x66, 0x32, 0x66, 0x2E, 0, 0]);
    }
    for (p, want) in of.partitions.iter().zip([[2, 0, 3], [3, 1, 0]]) {
        assert_eq!(
            (&p.triangles[..], &p.triangles_copy[..]),
            (&[want][..], &[want][..])
        );
    }
    // The shape itself has no numbers, and no sphere.
    let d = body(&c, 1);
    assert_eq!(d[d.len() - 12..], [0; 12]);
    let head = av(1).0.len();
    assert_eq!(d[head..head + 16], [0; 16]);
    assert_eq!(number(&c, 1, "Vertex Desc") >> 44, 0x5B);
    assert_eq!(number(&c, 1, "Skin"), 2);
}

#[test]
fn a_skinned_shape_keeps_its_partitions() {
    let (c, _) = se(&fixture("optimize_input_LE.nif"));
    let theirs = fixture("TestNifFile_Optimize_LE_to_SE.nif");
    let of = |b: &[u8]| {
        let all = kinds(b).into_iter().enumerate();
        let all = all.filter(|(_, k)| k == "NiSkinPartition");
        all.map(|(i, _)| read_skin_partition(&header(b), b, i).unwrap())
            .collect::<Vec<_>>()
    };
    let (ours, theirs) = (of(&c), of(&theirs));
    assert!(!ours.is_empty() && ours.len() == theirs.len());
    for (a, b) in ours.iter().zip(&theirs) {
        assert_eq!(a.vertices.bone_weights, b.vertices.bone_weights);
        assert_eq!(a.vertices.bone_indices, b.vertices.bone_indices);
        assert_eq!(a.vertices.positions, b.vertices.positions);
        for (a, b) in a.partitions.iter().zip(&b.partitions) {
            assert_eq!(a.vertex_map, b.vertex_map);
            assert_eq!(a.triangles_copy, b.triangles_copy);
        }
    }
}

#[test]
fn a_head_part_is_dynamic() {
    let b = skin().file();
    let c = to_se(&b, &Options { head_part: true }).unwrap();
    same(&b, &c.bytes, "");
    let c = c.bytes;
    assert_eq!(kinds(&c)[1], "BSDynamicTriShape");
    let d = body(&c, 1);
    // Four vertices of four numbers, the bitangent's x last.
    let own = &d[d.len() - 64..];
    let mut want = W::default();
    for [x, y] in CORNERS {
        want = want.fs(&[x, y, 0.0, 0.75]);
    }
    assert_eq!(own, want.0);
    let head = av(1).0.len();
    assert_eq!(
        d[head..head + 16],
        *W::default().fs(&[1.0, 2.0, 3.0, 4.0]).0
    );
    let desc = number(&c, 1, "Vertex Desc");
    assert_eq!((desc >> 44, desc & 0xFF), (0x45A, 0x46));
    let numbers = [
        "Num Triangles",
        "Num Vertices",
        "Data Size",
        "Dynamic Data Size",
    ];
    assert_eq!(numbers.map(|n| number(&c, 1, n)), [0, 4, 0, 64]);
    // The layout of a real one.
    let real = fixture("TestNifFile_Skinned_Dynamic_SE.nif");
    let i = kinds(&real)
        .iter()
        .position(|k| k == "BSDynamicTriShape")
        .unwrap();
    let desc = number(&real, i, "Vertex Desc");
    assert_eq!((desc >> 44 & 0x401, desc & 0xF0), (0x400, 0x40));
}

/// 1 where x is above 0, for eyes in a head part alone.
#[test]
fn an_eye_knows_its_side() {
    let mut s = skin();
    s.shader = 16;
    let b = s.file();
    let c = to_se(&b, &Options { head_part: true }).unwrap().bytes;
    assert_eq!(number(&c, 1, "Vertex Desc") >> 44, 0x55A);
    // The last number of each vertex, which stand in the partition block.
    let part = kinds(&c)
        .iter()
        .position(|k| k == "NiSkinPartition")
        .unwrap();
    let size = read_skin_partition(&header(&c), &c, part)
        .unwrap()
        .vertex_size as usize;
    let sides = body(&c, part)[20..].chunks(size).take(4);
    let sides: Vec<u8> = sides.flat_map(|v| v[size - 4..].to_vec()).collect();
    assert_eq!(sides, W::default().fs(&[0.0, 1.0, 1.0, 0.0]).0);
    assert_eq!(number(&se(&b).0, 1, "Vertex Desc") >> 44, 0x5B);
    s.shader = 6;
    let c = to_se(&s.file(), &Options { head_part: true }).unwrap();
    assert_eq!(number(&c.bytes, 1, "Vertex Desc") >> 44, 0x45A);
}

#[test]
fn partitions_of_every_form() {
    // Two bones to a vertex, and what is at the end of a partition.
    let mut s = skin();
    (s.wide, s.weights, s.tail) = (2, [0.7, 0.3, 0.0, 0.0], [2, 1]);
    se(&s.file());
    // Without a map its vertices are the first of the shape; the last one is in no partition and hangs on nothing.
    let mut s = skin();
    (s.count, s.maps[0]) = (1, [0, 1, 2]);
    let mapped = se(&s.file()).0;
    s.mapped = false;
    let c = to_se(&s.file(), &Options::default()).unwrap().bytes;
    assert_eq!(c, mapped);
    let part = kinds(&c).iter().position(|k| k == "NiSkinPartition");
    let of = read_skin_partition(&header(&c), &c, part.unwrap()).unwrap();
    assert_eq!(of.vertices.bone_weights[3], [0.0; 4]);
    assert_eq!(of.vertices.bone_indices[3], [0; 4]);
    assert_eq!(of.vertices.bone_indices[0], [3, 4, 1, 4]);
}

#[test]
fn what_a_mesh_loses_is_told() {
    let one_note = |b: &[u8], word: &str| {
        // Not `se`: a value that is no number isn't equal to itself.
        let notes = to_se(b, &Options::default()).unwrap().notes;
        assert!(
            notes.len() == 1 && notes[0].contains(word),
            "{word}: {notes:?}"
        );
    };
    // A copy, some without an area, one of which only the back is drawn, and its back.
    let mut s = skin();
    s.more = vec![[0, 3, 2], [1, 1, 2], [1, 2, 1], [2, 1, 1]];
    assert_eq!(se(&s.file()).1, Vec::<String>::new());
    let of = |more: [u16; 3]| {
        let mut s = skin();
        s.more = vec![more];
        s.file()
    };
    one_note(&of([0, 1, 2]), "SE doesn't draw them: 1");
    one_note(&of([0, 2, 3]), "SE doesn't draw them: 1");
    let mut b = skin().file();
    // The two triangles are the last of the data block, before the number of match groups.
    let data = kinds(&b)
        .iter()
        .position(|k| k == "NiTriShapeData")
        .unwrap();
    let mut doc = NifDoc::open(&b).unwrap();
    let end = body(&b, data).len();
    let t: Vec<u16> = body(&b, data)[end - 14..end - 2]
        .as_chunks()
        .0
        .iter()
        .map(|v| u16::from_le_bytes(*v))
        .collect();
    let back = [t[0], t[2], t[1], t[3], t[5], t[4]].map(u16::to_le_bytes);
    doc.patch(data as u32, end - 14, back.as_flattened())
        .unwrap();
    b = doc.bytes();
    one_note(
        &b,
        "face the other way in its skin partitions, which SE draws: 2",
    );
    let mut s = skin();
    s.weights[0] = f32::NAN;
    one_note(&s.file(), "weights that are no numbers");
    // Half a number has steps of 1/16 from 64 on.
    let b = one("NiTriShape", &quad(), 0, 0);
    let end = body(&b, 2).len() - (12 + 2 + 4 + 2 + 4 + 1);
    let with = |at: usize, v: &[u8]| {
        let mut doc = NifDoc::open(&b).unwrap();
        doc.patch(2, at, v).unwrap();
        doc
    };
    let far = with(end - 2 - 4, &91.03f32.to_le_bytes());
    one_note(&far.bytes(), "move by up to 0.03");
    let past = with(end - 2 - 4, &7e4f32.to_le_bytes());
    one_note(&past.bytes(), "past 65,504");
    // The last number of the positions, normals, tangents, bitangents and texture places.
    for at in [9 + 44, 64 + 44, 112 + 44, 160 + 44, end - 6] {
        let none = with(at, &f32::NAN.to_le_bytes());
        one_note(&none.bytes(), "values that are no numbers");
    }
    let mut more = with(end, &4i32.to_le_bytes());
    more.append(b"NiAdditionalGeometryData", vec![0; 10])
        .unwrap();
    let more = more.bytes();
    one_note(&more, "NiAdditionalGeometryData");
    assert_eq!(kinds(&se(&more).0).len(), 3);
    let bare = Quad {
        normals: None,
        tangents: false,
        ..quad()
    };
    one_note(&one("NiTriShape", &bare, 0, 0), "A has no normals");
    let b = skin().file();
    let mut doc = NifDoc::open(&b).unwrap();
    let emitter = builder::scenes::blank("NiPSysMeshEmitter", &[], Some(("Num Emitter Meshes", 1)));
    doc.append(b"NiPSysMeshEmitter", emitter).unwrap();
    one_note(&doc.bytes(), "particles start from it");
}

/// A small file could ask for any amount: many shapes that name one data block.
#[test]
fn a_mesh_has_no_more_than_its_room() {
    let mut n = Nif::new(83);
    let (root, a, b) = (n.string("Root"), n.string("A"), n.string("B"));
    n.block("NiNode", node(root, &[2, 3]).0);
    n.block("NiTriShapeData", quad().body());
    n.block("NiTriShape", old_shape(a, 1, -1, -1).0);
    n.block("NiTriShape", old_shape(b, 1, -1, -1).0);
    let b = n.bytes();
    let with = |room| within(&b, &Options::default(), room);
    // Four records of 28 bytes and 16 for the copy, the triangles twice, and the block that is read.
    let each = 4 * (28 + 16) + 2 * 12 + quad().body().len();
    let e = with(2 * each - 1).unwrap_err();
    assert!(
        e.starts_with("B: the shapes up to it take more room"),
        "{e}"
    );
    assert_eq!(
        with(2 * each).unwrap(),
        to_se(&b, &Options::default()).unwrap()
    );
}

#[test]
fn an_unskinned_shape_is_never_a_head_part() {
    let b = one("NiTriShape", &quad(), 0, 0);
    let c = to_se(&b, &Options { head_part: true }).unwrap();
    assert_eq!(c.bytes, se(&b).0);
}

#[test]
fn what_the_design_refuses() {
    let with = |f: &dyn Fn(&mut Skin)| {
        let mut s = skin();
        f(&mut s);
        refused(&s.file())
    };
    let sets = Quad {
        uv_sets: 2,
        ..quad()
    };
    let past = Quad {
        triangles: vec![[0, 1, 4]],
        ..quad()
    };
    // Strips have their own data block.
    let mut n = Nif::new(83);
    let (root, a) = (n.string("Root"), n.string("A"));
    n.block("NiNode", node(root, &[1]).0);
    n.block("NiTriStrips", old_shape(a, -1, -1, -1).0);
    let strips = n.bytes();
    let mut n = Nif::new(83);
    n.string("Root");
    n.string("A");
    n.block("NiNode", node(root, &[1]).0);
    n.block("BSSegmentedTriShape", old_shape(a, -1, -1, -1).u32(0).0);
    let segments = n.bytes();
    let mut switched = skin().file();
    let h = header(&switched);
    let mut doc = NifDoc::open(&switched).unwrap();
    doc.set_kind(0, b"NiSwitchNode").unwrap();
    let mut d = body(&switched, 0).to_vec();
    let at = d.len() - 12;
    d.splice(at..at + 8, W::default().u32(2).i32(-1).i32(1).0);
    d.extend([0; 6]);
    doc.set_block(0, d);
    switched = doc.bytes();
    assert_eq!(h.bsver, 83);
    let mut raw = one("NiTriShape", &quad(), 0, 0);
    raw = {
        let mut doc = NifDoc::open(&raw).unwrap();
        doc.append(b"NiNode", vec![1, 2, 3]).unwrap();
        doc.bytes()
    };
    let cases = [
        (strips, "A: it is made of strips"),
        (segments, "A: it has segments"),
        (
            one("NiTriShape", &sets, 0, 0),
            "block 2 (NiTriShapeData) can't be read",
        ),
        (
            one("NiTriShape", &past, 0, 0),
            "A: a triangle names vertex 4 of 4",
        ),
        (
            switched,
            "A: it has a skin, and the second child of a switch node",
        ),
        (raw, "block 4 (NiNode) can't be read"),
    ];
    for (b, want) in cases {
        let got = refused(&b);
        assert!(got.starts_with(want), "{got}");
    }
    type Case<'a> = (&'a dyn Fn(&mut Skin), &'a str);
    let cases: [Case; 13] = [
        (
            &|s| (s.bones[0][1], s.bones[1][3]) = (5, 5),
            "A: its skin partition names bone 5 of 5",
        ),
        (&|s| s.has[0] = 0, "A: its skin partition has no weights"),
        (&|s| s.has[1] = 0, "A: its skin partition has no triangles"),
        (&|s| s.has[2] = 0, "A: its skin partition has no bones"),
        (&|s| s.data = -1, "A: it has a skin and no vertices"),
        (&|s| s.parts[0] = -1, "A: its skin has no partition"),
        (
            &|s| (s.second, s.parts[1]) = (true, 4),
            "B: another shape has the same skin partition",
        ),
        (&|s| s.strips = 1, "A: its skin partition is made of strips"),
        (&|s| s.wide = 5, "A: its vertices hang on 5 bones"),
        (
            &|s| s.bones[0][0] = 256,
            "A: its skin has more than 256 bones",
        ),
        (
            &|s| s.maps[1][1] = 4,
            "A: its skin partition names a vertex",
        ),
        (&|s| s.bones[0].truncate(2), "A: a vertex names a bone"),
        (
            &|s| s.bones[1][1] = 0,
            "A: two skin partitions hang vertex 3",
        ),
    ];
    for (f, want) in cases {
        let got = with(f);
        assert!(got.starts_with(want), "{want}: {got}");
    }
    // A bone without a weight may be another one.
    let mut s = skin();
    s.weights = [1.0, 0.0, 0.0, 0.0];
    s.bones[1][2] = 0;
    se(&s.file());
    // And each partition may name the bones in its own order (rhino.nif of Beyond Skyrim).
    let mut s = skin();
    s.turned = true;
    se(&s.file());
}

#[test]
fn a_partition_of_no_shape_is_refused() {
    let b = skin().file();
    let mut doc = NifDoc::open(&b).unwrap();
    doc.append(b"NiSkinPartition", vec![0; 4]).unwrap();
    assert!(refused(&doc.bytes()).contains("belongs to no shape"));
}

/// Root (0) with "Smoke" (1), whose emitter (2) starts from "A" (3, data 4, shader 5 with a normal map in model space).
fn particles(normals: bool) -> Vec<u8> {
    let mut n = Nif::new(83);
    let (root, smoke, a) = (n.string("Root"), n.string("Smoke"), n.string("A"));
    n.block("NiNode", node(root, &[1, 3]).0);
    let w = old_shape(smoke, -1, -1, -1).raw(&[1, 0, 2, 0, 3, 0, 4, 0]);
    n.block("NiParticleSystem", w.u8(1).u32(1).i32(2).0);
    let emitter = builder::scenes::blank("NiPSysMeshEmitter", &[], Some(("Num Emitter Meshes", 3)));
    n.block("NiPSysMeshEmitter", emitter);
    n.block("NiTriShape", old_shape(a, 4, -1, 5).0);
    let q = Quad {
        normals: normals.then_some([0.0, 0.0, 1.0]),
        tangents: normals,
        ..quad()
    };
    n.block("NiTriShapeData", q.body());
    let mut lsp = builder::scenes::lsp(0, -1);
    lsp[16..20].copy_from_slice(&(1u32 << 12).to_le_bytes());
    n.block("BSLightingShaderProperty", lsp);
    n.bytes()
}

#[test]
fn an_emitter_mesh_gets_its_particle_copy() {
    for normals in [true, false] {
        let (c, _) = se(&particles(normals));
        assert_eq!(kinds(&c)[3], "BSTriShape");
        let d = body(&c, 3);
        let mut want = W::default().u32(4 * 6 + 2 * 3);
        // 0 and 1 as half floats.
        let one = |v: f32| if v > 0.0 { 0x3C00 } else { 0 };
        for [x, y] in CORNERS {
            want = want.u16(one(x)).u16(one(y)).u16(0);
        }
        for _ in 0..4 {
            want = want.u16(0).u16(0).u16(if normals { 0x3C00 } else { 0 });
        }
        want = [0u16, 1, 2, 0, 2, 3].iter().fold(want, |w, v| w.u16(*v));
        assert_eq!(d[d.len() - want.0.len()..], want.0);
        assert_eq!(number(&c, 3, "Particle Data Size"), 30);
    }
    // One emitter can start from several.
    let b = particles(true);
    let mut doc = NifDoc::open(&b).unwrap();
    let second = doc.append(b"NiTriShape", body(&b, 3).to_vec()).unwrap();
    let of = read(&header(&b), &b, 2, 0).unwrap();
    let count = of
        .iter()
        .find(|n| n.name == "Num Emitter Meshes")
        .unwrap()
        .at;
    let mut d = body(&b, 2).to_vec();
    d[count] = 2;
    d.splice(count + 8..count + 8, second.to_le_bytes());
    doc.set_block(2, d);
    let (c, _) = se(&doc.bytes());
    for i in 0..kinds(&c).len() {
        if kinds(&c)[i] == "BSTriShape" {
            assert_eq!(number(&c, i, "Particle Data Size"), 30);
        }
    }
    assert_eq!(kinds(&c).iter().filter(|k| *k == "BSTriShape").count(), 2);
}

#[test]
fn a_particle_system_gets_its_description() {
    let b = particles(true);
    let (c, _) = se(&b);
    let want = av(1).raw(&[0; 16]).i32(-1).i32(-1).i32(-1);
    let want = want
        .u64(0x0840_2000_0400_0051)
        .raw(&[1, 0, 2, 0, 3, 0, 4, 0]);
    let want = want.i32(-1).u8(1).u32(1).i32(2).0;
    assert_eq!(body(&c, 1), want);
    // So do those of strips, and a skin stays.
    let mut doc = NifDoc::open(&b).unwrap();
    doc.set_kind(1, b"BSStripParticleSystem").unwrap();
    let at = av(1).0.len();
    doc.patch(1, at + 4, &2i32.to_le_bytes()).unwrap();
    let (c, _) = se(&doc.bytes());
    let mut skinned = want;
    skinned.splice(at + 16..at + 20, 2i32.to_le_bytes());
    assert_eq!(body(&c, 1), skinned);
}

#[test]
fn an_empty_shape_keeps_its_shader() {
    let b = one("NiTriShape", &quad(), 0, 0);
    let mut doc = NifDoc::open(&b).unwrap();
    let at = av(1).0.len();
    doc.patch(1, at, &(-1i32).to_le_bytes()).unwrap();
    let (c, _) = se(&doc.bytes());
    let kept = number(&c, 1, "Shader Property") as usize;
    assert_eq!(kinds(&c)[kept], "BSLightingShaderProperty");
    // One that counts vertices and has none is no empty one.
    let none = W::default().u32(0).u16(4).u16(0).u8(0).u16(0).u32(0).u8(0);
    let none = none
        .fs(&[0.0; 4])
        .u8(0)
        .u16(0)
        .i32(-1)
        .u16(0)
        .u32(0)
        .u8(0)
        .u16(0);
    let mut doc = NifDoc::open(&b).unwrap();
    doc.set_block(2, none.0);
    let e = refused(&doc.bytes());
    assert_eq!(e, "A: its data counts vertices and has none");
}

#[test]
fn the_third_child_of_a_switch_is_converted() {
    let mut n = Nif::new(83);
    let names = ["Root", "A", "B", "C"].map(|s| n.string(s));
    n.block("NiSwitchNode", node(names[0], &[1, 3, 5]).u16(0).u32(0).0);
    for (i, name) in (1..).zip(&names[1..]) {
        n.block("NiTriShape", old_shape(*name, 2 * i, -1, -1).0);
        n.block("NiTriShapeData", quad().body());
    }
    let (c, notes) = se(&n.bytes());
    let shapes: Vec<_> = kinds(&c)
        .into_iter()
        .filter(|k| k.ends_with("Shape"))
        .collect();
    assert_eq!(shapes, ["BSTriShape", "NiTriShape", "BSTriShape"]);
    assert!(
        notes.len() == 1 && notes[0].starts_with("B stays as it is"),
        "{notes:?}"
    );
}

#[test]
fn missing_tangents_are_calculated() {
    let bare = Quad {
        tangents: false,
        ..quad()
    };
    let (c, notes) = se(&one("NiTriShape", &bare, 0, 0));
    assert_eq!(notes, ["A had no tangents; they are calculated"]);
    let a = arrays(&c).remove(0).unwrap();
    // Along V and along U; 0 is a byte that comes back a little below.
    for (t, b) in a.tangents.iter().zip(&a.bitangents) {
        for (got, want) in t.iter().chain(b).zip([0.0, 1.0, 0.0, 1.0, 0.0, 0.0]) {
            assert!((got - want).abs() < 0.005, "{t:?} {b:?}");
        }
    }
    // A shape without a lit shader gets none, nor does one without a texture place.
    let mut doc_of = one("NiTriShape", &bare, 0, 0);
    let mut doc = NifDoc::open(&doc_of).unwrap();
    let at = body(&doc_of, 1).len() - 8;
    doc.patch(1, at, &(-1i32).to_le_bytes()).unwrap();
    doc_of = doc.bytes();
    assert_eq!(number(&se(&doc_of).0, 1, "Vertex Desc") >> 44, 0xB);
    let blank = Quad { uv_sets: 0, ..bare };
    let (c, notes) = se(&one("NiTriShape", &blank, 0, 0));
    assert_eq!((notes.len(), number(&c, 1, "Vertex Desc") >> 44), (0, 0x9));
}

/// A mirrored texture turns U round and leaves V; a triangle whose texture has no area gives a frame all the same.
#[test]
fn calculated_tangents_are_square_to_the_normal() {
    let bare = Quad {
        tangents: false,
        ..quad()
    };
    let b = one("NiTriShape", &bare, 0, 0);
    // The UVs are 8 numbers before the end's 4 + 2 + 4 + 1 + 12 + 2 bytes.
    let uvs = |of: [[f32; 2]; 4]| {
        let mut doc = NifDoc::open(&b).unwrap();
        let at = body(&b, 2).len() - (32 + 2 + 4 + 2 + 4 + 1 + 12 + 2);
        let v: Vec<u8> = of
            .as_flattened()
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        doc.patch(2, at, &v).unwrap();
        arrays(&se(&doc.bytes()).0).remove(0).unwrap()
    };
    let mirrored = uvs(CORNERS.map(|[x, y]| [1.0 - x, y]));
    assert!(
        (mirrored.bitangents[0][0] + 1.0).abs() < 0.005,
        "{:?}",
        mirrored.bitangents[0]
    );
    assert!((mirrored.tangents[0][1] - 1.0).abs() < 0.005);
    // One texture lies aslant, the other nowhere.
    let aslant = uvs(CORNERS.map(|[x, y]| [x + 0.5 * y, y]));
    assert!(aslant.tangents[0][0] < -0.4, "{:?}", aslant.tangents[0]);
    let flat = uvs([[0.5; 2]; 4]);
    let both = |a: &ShapeArrays| [a.tangents.clone(), a.bitangents.clone()];
    let ([t, b], [u, c]) = (both(&aslant), both(&flat));
    for (t, b) in t.iter().chain(&u).zip(b.iter().chain(&c)) {
        let dot = |a: &[f32; 3], b: &[f32; 3]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
        assert!(t[2].abs() < 0.01 && b[2].abs() < 0.01 && dot(t, b).abs() < 0.02);
        assert!((dot(t, t) - 1.0).abs() < 0.02 && (dot(b, b) - 1.0).abs() < 0.02);
    }
}

#[test]
fn the_second_child_of_a_switch_stays() {
    let mut n = Nif::new(83);
    let names = ["Root", "Switch", "A", "Under", "B"].map(|s| n.string(s));
    n.block("NiNode", node(names[0], &[1]).0);
    n.block("NiSwitchNode", node(names[1], &[2, 4]).u16(0).u32(0).0);
    n.block("NiTriShape", old_shape(names[2], 3, -1, -1).0);
    n.block("NiTriShapeData", quad().body());
    n.block("NiNode", node(names[3], &[5]).0);
    n.block("NiTriShape", old_shape(names[4], 6, -1, -1).0);
    n.block("NiTriShapeData", quad().body());
    let b = n.bytes();
    let (c, notes) = se(&b);
    let want = [
        "NiNode",
        "NiSwitchNode",
        "BSTriShape",
        "NiNode",
        "NiTriShape",
        "NiTriShapeData",
    ];
    assert_eq!(kinds(&c), want);
    assert!(
        notes.len() == 1 && notes[0].starts_with("B stays as it is"),
        "{notes:?}"
    );
    assert_eq!(body(&c, 5), body(&b, 6));
}

/// Every LE mesh below `SDC_MESHES`: it converts, every block of the result can be read, and nothing is lost.
#[test]
#[ignore = "reads the meshes in SDC_MESHES"]
fn real_meshes_convert() {
    let dir = std::env::var_os("SDC_MESHES").unwrap();
    let all = walkdir::WalkDir::new(dir)
        .into_iter()
        .flatten()
        .map(|e| e.into_path());
    let is = |p: &std::path::PathBuf| {
        p.extension().is_some_and(|x| x.eq_ignore_ascii_case("nif")) && p.is_file()
    };
    let all: Vec<_> = all.filter(is).collect();
    let told = std::sync::Mutex::new(std::collections::BTreeMap::<String, (usize, String)>::new());
    let next = std::sync::Mutex::new(all.iter());
    std::thread::scope(|s| {
        for _ in 0..12 {
            s.spawn(|| loop {
                let Some(p) = next.lock().unwrap().next() else {
                    break;
                };
                let Ok(b) = std::fs::read(p) else { continue };
                let Ok(h) = Header::parse(&b) else { continue };
                if h.bsver != 83 {
                    continue;
                }
                for head_part in [false, true] {
                    let say = |k: String| {
                        told.lock()
                            .unwrap()
                            .entry(format!("{head_part} {k}"))
                            .or_insert((0, p.display().to_string()))
                            .0 += 1;
                    };
                    match to_se(&b, &Options { head_part }) {
                        Err(e) => say(format!("REFUSED {}", e.splitn(2, ": ").last().unwrap())),
                        Ok(c) => {
                            say("converted".into());
                            for n in &c.notes {
                                say(format!(
                                    "note: ...{}",
                                    n.chars()
                                        .rev()
                                        .take(40)
                                        .collect::<Vec<_>>()
                                        .into_iter()
                                        .rev()
                                        .collect::<String>()
                                ));
                            }
                            same(&b, &c.bytes, &p.display().to_string());
                        }
                    }
                }
            });
        }
    });
    for (k, (n, p)) in told.into_inner().unwrap() {
        println!("{n:>6} {k}   {p}");
    }
}

/// The LE meshes below `SDC_MESHES` whose path the game has too (`SDC_VANILLA`, its folder `meshes`): a shape of the same
/// name, counts and positions gets the numbers of the game's own. The rest was edited by the mods.
#[test]
#[ignore = "reads the meshes in SDC_MESHES and SDC_VANILLA"]
fn real_shapes_are_the_games() {
    let dir = std::env::var_os("SDC_MESHES").unwrap();
    let game = std::path::PathBuf::from(std::env::var_os("SDC_VANILLA").unwrap());
    let mut told = std::collections::BTreeMap::<&str, usize>::new();
    for p in walkdir::WalkDir::new(dir).into_iter().flatten() {
        let path = p.path().to_string_lossy().to_lowercase();
        let Some((_, rel)) = path.rsplit_once("\\meshes\\") else {
            continue;
        };
        if !rel.ends_with(".nif") {
            continue;
        }
        let (Ok(theirs), Ok(b)) = (std::fs::read(game.join(rel)), std::fs::read(p.path())) else {
            continue;
        };
        if Header::parse(&b).is_ok_and(|h| h.bsver == 83) {
            let ours = to_se(&b, &Options::default()).unwrap().bytes;
            let names = |b: &[u8]| -> Vec<Option<std::sync::Arc<str>>> {
                let m = read_model(b).unwrap();
                m.shapes.into_iter().map(|s| s.name).collect()
            };
            let theirs: Vec<_> = names(&theirs).into_iter().zip(arrays(&theirs)).collect();
            for (name, a) in names(&ours).into_iter().zip(arrays(&ours)) {
                let Ok(a) = a else { continue };
                let same = |t: &&(Option<std::sync::Arc<str>>, Result<ShapeArrays, String>)| {
                    t.0 == name
                        && t.1.as_ref().is_ok_and(|t| {
                            t.positions == a.positions && t.triangles.len() == a.triangles.len()
                        })
                };
                let Some((_, Ok(t))) = theirs.iter().find(same) else {
                    continue;
                };
                let equal = [
                    ("uvs", a.uvs == t.uvs),
                    ("triangles", a.triangles == t.triangles),
                    ("normals", a.normals == t.normals),
                    ("tangents", a.tangents == t.tangents),
                    ("bitangents", a.bitangents == t.bitangents),
                    ("colours", a.colors == t.colors),
                ];
                *told.entry("shapes").or_default() += 1;
                *told.entry("all").or_default() += usize::from(equal.iter().all(|e| e.1));
                for (k, _) in equal.iter().filter(|e| e.1) {
                    *told.entry(k).or_default() += 1;
                }
            }
        }
    }
    println!("{told:?}");
    // On 2026-12-26; fewer is a step back.
    assert!(told["all"] >= 60);
}

fn arrays(b: &[u8]) -> Vec<Result<ShapeArrays, String>> {
    let (h, m) = (header(b), read_model(b).unwrap());
    let g = read_graph(&h, b);
    m.shapes
        .iter()
        .map(|s| shape_arrays(&h, b, &m, &g, s.block, 1 << 28))
        .collect()
}

/// The shapes of `old` and `new` have the same vertices, triangles and names, and every block can be read.
fn same(old: &[u8], new: &[u8], what: &str) {
    let h = header(new);
    h.check_file_length(new).unwrap();
    for i in 0..h.sizes.len() {
        links(&h, new, i).unwrap_or_else(|e| panic!("{what} block {i}: {e}"));
    }
    let (a, b) = (arrays(old), arrays(new));
    assert_eq!(a.len(), b.len(), "{what}");
    for (a, b) in a.iter().zip(&b) {
        match (a, b) {
            (Ok(a), Ok(b)) => {
                assert!(a.positions == b.positions, "{what}");
                assert_eq!(a.uvs.len(), b.uvs.len(), "{what}");
                // Skinned ones are drawn from their partitions; `lost` tells of triangles that these lack.
                assert!(a.skin.is_some() || a.triangles == b.triangles, "{what}");
                assert_eq!(a.world, b.world);
                assert_eq!(a.diffuse, b.diffuse);
            }
            (Err(_), Err(_)) => {}
            (a, b) => panic!("{what}: {:?} {:?}", a.as_ref().err(), b.as_ref().err()),
        }
    }
    every_vertex_keeps_its_bones(old, new, what);
}

/// A partition: the bones, the vertex map, for each vertex its weights and the numbers of its bones in the list, the
/// triangles.
struct Part {
    /// The level of detail, and whether its buffer is global.
    tail: [u8; 2],
    bones: Vec<u16>,
    map: Vec<u16>,
    weights: Vec<Vec<f32>>,
    indices: Vec<Vec<u8>>,
    triangles: Vec<[u16; 3]>,
}

/// Those in the body of a partition block, from `at`; `se` adds what SE has.
fn partitions(d: &[u8], mut at: usize, se: bool) -> Vec<Part> {
    let count = u32::from_le_bytes(d[..4].try_into().unwrap());
    let two = |at: &mut usize| {
        *at += 2;
        u16::from_le_bytes([d[*at - 2], d[*at - 1]])
    };
    let three = |at: &mut usize, n: usize| -> Vec<[u16; 3]> {
        (0..n).map(|_| [two(at), two(at), two(at)]).collect()
    };
    let yes = |at: &mut usize| {
        *at += 1;
        assert_eq!(d[*at - 1], 1);
    };
    let one = |_| {
        let [v, t, b, s, w] = [(); 5].map(|_| usize::from(two(&mut at)));
        assert_eq!(s, 0);
        let bones = (0..b).map(|_| two(&mut at)).collect();
        yes(&mut at);
        let map = (0..v).map(|_| two(&mut at)).collect();
        yes(&mut at);
        let of = |i: usize| f32::from_le_bytes(d[at + 4 * i..at + 4 * i + 4].try_into().unwrap());
        let weights = (0..v)
            .map(|i| (0..w).map(|k| of(i * w + k)).collect())
            .collect();
        at += 4 * v * w;
        yes(&mut at);
        let triangles = three(&mut at, t);
        yes(&mut at);
        let indices = d[at..at + v * w]
            .chunks(w.max(1))
            .map(<[u8]>::to_vec)
            .collect();
        at += v * w + 2;
        let p = Part {
            tail: [d[at - 2], d[at - 1]],
            bones,
            map,
            weights,
            indices,
            triangles,
        };
        if se {
            at += 8;
            assert!(three(&mut at, t) == p.triangles);
        }
        p
    };
    let out = (0..count).map(one).collect();
    assert_eq!(at, d.len());
    out
}

fn every_vertex_keeps_its_bones(old: &[u8], new: &[u8], what: &str) {
    let (h, n) = (header(old), header(new));
    let blocks = |h: &Header| -> Vec<usize> {
        let all = 0..h.sizes.len();
        all.filter(|i| h.kind(*i) == b"NiSkinPartition").collect()
    };
    let body = |h: &Header, b: &[u8], i: usize| b[h.offsets[i]..][..h.sizes[i] as usize].to_vec();
    assert_eq!(blocks(&h).len(), blocks(&n).len(), "{what}");
    for (i, j) in blocks(&h).into_iter().zip(blocks(&n)) {
        let of = read_skin_partition(&n, new, j).unwrap();
        let (i, j) = (body(&h, old, i), body(&n, new, j));
        let size = u32::from_le_bytes(j[4..8].try_into().unwrap()) as usize;
        let (a, b) = (partitions(&i, 4, false), partitions(&j, 20 + size, true));
        assert_eq!(a.len(), b.len());
        for (a, b) in a.iter().zip(&b) {
            assert!(a.bones == b.bones && a.map == b.map && a.indices == b.indices);
            assert!(a.weights == b.weights && a.tail == b.tail, "{what}");
            // Old ones count in the partition, new ones in the shape.
            let through = |t: &[u16; 3]| t.map(|v| a.map[usize::from(v)]);
            assert!(
                a.triangles
                    .iter()
                    .map(through)
                    .eq(b.triangles.iter().copied()),
                "{what}"
            );
            for (k, v) in a.map.iter().enumerate() {
                let v = usize::from(*v);
                // The places without a weight name any bone, and each partition has its own order.
                let sorted = |all: &mut dyn Iterator<Item = (f32, u16)>| {
                    let mut all: Vec<_> = all.filter(|x| x.0 != 0.0).collect();
                    all.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.total_cmp(&b.0)));
                    all
                };
                let old = a.weights[k].iter().zip(&a.indices[k]);
                let mut old = old.map(|(w, i)| {
                    let w = half::f16::from_f32(*w).to_f32();
                    (w, a.bones[usize::from(*i)])
                });
                let (w, i) = (of.vertices.bone_weights[v], of.vertices.bone_indices[v]);
                let mut new = w.into_iter().zip(i.map(u16::from));
                assert_eq!(sorted(&mut old), sorted(&mut new), "{what}");
            }
        }
    }
}
