//! What `check`, `export`, `diff`, `info` and `set --npz` tell about a mesh's geometry and tree (Note OY).
#[path = "../../nif/tests/builder/mod.rs"]
mod builder;

use builder::{scenes, Nif, W};
use engine::api::CancelToken;
use sdc_gui::nif_cmd::rows::*;
use sdc_gui::nif_cmd::{self, set, Lookup, SetRequest, WriteTo};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// One quad with its shader, and what is wrong with it.
#[derive(Clone)]
struct Quad {
    name: &'static str,
    at: [[f32; 3]; 4],
    uvs: [[f32; 2]; 4],
    normal: [u8; 3],
    triangles: Vec<[u16; 3]>,
    sphere: [f32; 4],
    scale: f32,
    shader_type: u32,
    threshold: Option<u8>,
}

impl Default for Quad {
    fn default() -> Quad {
        Quad {
            name: "Quad",
            at: [[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]],
            uvs: [[0., 0.], [1., 0.], [1., 1.], [0., 1.]],
            normal: [128, 128, 255],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            sphere: [0.5, 0.5, 0., 0.75],
            scale: 1.0,
            shader_type: 0,
            threshold: None,
        }
    }
}

/// Root (0), then for each quad a shape, its shader, texture set and alpha.
fn mesh(quads: &[Quad]) -> Vec<u8> {
    let mut n = Nif::new(100);
    let root = n.string("Root");
    let children: Vec<i32> = (0..quads.len()).map(|i| 1 + 4 * i as i32).collect();
    n.block("NiNode", scenes::node(root, &[], &children));
    for (q, at) in quads.iter().zip(&children) {
        let name = n.string(q.name);
        let desc = 6u64 | (0xB << 44);
        let size = 4 * 24 + 6 * q.triangles.len() as u32;
        let mut w = W::default()
            .i32(name)
            .u32(0)
            .i32(-1)
            .u32(14)
            .fs(&[0.0; 3])
            .fs(&[1., 0., 0., 0., 1., 0., 0., 0., 1.])
            .f(q.scale)
            .i32(-1)
            .fs(&q.sphere)
            .i32(-1)
            .i32(at + 1)
            .i32(q.threshold.map_or(-1, |_| at + 3))
            .u64(desc)
            .u16(q.triangles.len() as u16)
            .u16(4)
            .u32(size);
        for (p, uv) in q.at.iter().zip(q.uvs) {
            // Half floats of 0 and 1.
            let half = |v: f32| if v == 0.0 { 0u16 } else { 0x3C00 };
            w = w.fs(p).f(0.0).u16(half(uv[0])).u16(half(uv[1]));
            w = w.raw(&q.normal).u8(128);
        }
        for t in &q.triangles {
            w = w.u16(t[0]).u16(t[1]).u16(t[2]);
        }
        n.block("BSTriShape", w.u32(0).0);
        let trailer: &[f32] = if q.shader_type == 1 { &[1.0] } else { &[] };
        let mut shader = scenes::lsp(q.shader_type, at + 2);
        shader.extend(trailer.iter().flat_map(|v| v.to_le_bytes()));
        n.block("BSLightingShaderProperty", shader);
        n.block(
            "BSShaderTextureSet",
            scenes::texset(&["textures\\a.dds", "textures\\a_n.dds"]),
        );
        let alpha = scenes::net(-1).u16(1 << 9).u8(q.threshold.unwrap_or(0));
        n.block("NiAlphaProperty", alpha.0);
    }
    n.bytes()
}

fn quad(f: impl FnOnce(&mut Quad)) -> Vec<u8> {
    let mut q = Quad::default();
    f(&mut q);
    mesh(&[q])
}

fn put(dir: &Path, rel: &str, b: &[u8]) -> PathBuf {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b).unwrap();
    p
}

fn rows(f: impl FnOnce(&mut dyn FnMut(Row)) -> Result<Done, Usage>) -> (Done, Value) {
    let mut out = vec![];
    let done = f(&mut |r| out.push(serde_json::to_value(r).unwrap())).unwrap();
    (done, Value::Array(out))
}

/// The findings of `check` of `b`, and the exit code.
fn check(b: &[u8]) -> (i32, Vec<Value>) {
    let d = tempfile::tempdir().unwrap();
    let p = [put(d.path(), "a.nif", b)];
    let (done, r) = rows(|row| {
        let c = CancelToken::default();
        nif_cmd::check(&p, false, &Lookup::default(), &c, row)
    });
    (done.exit_code, r[0]["findings"].as_array().unwrap().clone())
}

fn has(findings: &[Value], error: bool, text: &str) -> bool {
    findings
        .iter()
        .any(|f| f["error"] == error && f["text"].as_str().unwrap().contains(text))
}

#[test]
fn check_tells_what_is_wrong_with_the_geometry_and_the_tree() {
    assert_eq!(check(&mesh(&[Quad::default()])), (0, vec![]));
    let found = |b: &[u8], code: i32, text: &str| {
        let (exit, f) = check(b);
        assert!(exit == code && has(&f, code == 4, text), "{text}: {f:?}");
        f
    };
    let f = found(
        &quad(|q| q.triangles[1] = [0, 2, 9]),
        4,
        "1 triangle corners are past the 4 vertices",
    );
    assert_eq!(f[0]["shape"], "Quad");
    found(&quad(|q| q.at[2][0] = f32::NAN), 4, "no number");
    let f = found(&quad(|q| q.sphere = [0.; 4]), 0, "radius 0");
    let fix = f[0]["fix"].as_str().unwrap();
    assert!(
        fix.contains("set --block 1 \"Bounding Sphere.Center=0.5,0.5,0\""),
        "{fix}"
    );
    found(
        &quad(|q| q.at[2] = [40., 1., 0.]),
        0,
        "doesn't hold the vertices",
    );
    found(&quad(|q| q.scale = 0.0), 0, "Scale 0");
    found(&quad(|q| q.threshold = Some(255)), 0, "threshold 255");
    assert_eq!(
        check(&quad(|q| q.threshold = Some(128))).1,
        Vec::<Value>::new()
    );
    found(
        &quad(|q| q.shader_type = 3),
        0,
        "Parallax without a height map",
    );
    found(
        &quad(|q| q.normal = [128; 3]),
        0,
        "4 normals have no length",
    );
    found(
        &quad(|q| q.uvs = [[1., 1.]; 4]),
        0,
        "UVs are all in one point",
    );
    let four = vec![[0, 2, 1], [0, 3, 2], [0, 2, 1], [0, 3, 2]];
    found(&quad(|q| q.triangles = four), 0, "inside out");

    // The root lists itself, and a child twice.
    let mut b = mesh(&[Quad::default()]);
    let h = nif::header::Header::parse(&b).unwrap();
    let child = h.offsets()[0] + h.sizes[0] as usize - 8;
    b[child..child + 4].copy_from_slice(&0i32.to_le_bytes());
    let (exit, f) = check(&b);
    assert!(exit == 4 && has(&f, true, "its own ancestor"), "{f:?}");
}

#[test]
fn check_tells_of_collision_without_the_havok_bit() {
    let of = |bsx: u32| {
        let mut n = Nif::new(100);
        let (root, name) = (n.string("Root"), n.string("BSX"));
        let mut node = scenes::node(root, &[1], &[]);
        // The collision object, the last field of NiAVObject.
        let at = node.len() - 12;
        node[at..at + 4].copy_from_slice(&2i32.to_le_bytes());
        n.block("BSFadeNode", node);
        n.block("BSXFlags", W::default().i32(name).u32(bsx).0);
        n.block("bhkCollisionObject", W::default().i32(0).u16(1).i32(-1).0);
        n.bytes()
    };
    assert_eq!(check(&of(194 | 2)).1, Vec::<Value>::new());
    let (exit, f) = check(&of(192));
    assert!(exit == 0 && has(&f, false, "lack the Havok bit"), "{f:?}");
}

#[test]
fn a_change_that_adds_an_error_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let file = put(d.path(), "a.nif", &mesh(&[Quad::default()]));
    let run = |value: &str, allow_errors: bool| {
        let req = SetRequest {
            inputs: vec![file.clone()],
            block: Some(1),
            assignments: vec![value.into()],
            out: d.path().join("out"),
            dry_run: true,
            allow_errors,
            ..SetRequest::default()
        };
        rows(|row| set(&req, &CancelToken::default(), row))
    };
    let (done, r) = run("Triangles[0]=0,1,9", false);
    assert_eq!(done.exit_code, 1, "{r}");
    assert!(r[0]["state"]["refused"].is_string(), "{r}");
    assert!(r.to_string().contains("past the 4 vertices"), "{r}");
    let (done, r) = run("Triangles[0]=0,1,9", true);
    assert_eq!((done.exit_code, &r[0]["state"]), (0, &json!("would_write")));
    // A warning refuses nothing.
    let (done, r) = run("Bounding Sphere.Radius=0", false);
    assert_eq!(done.exit_code, 0, "{r}");

    // An error the source has refuses nothing, and one more of the same does.
    std::fs::write(&file, quad(|q| q.triangles[1] = [0, 2, 9])).unwrap();
    let (done, r) = run("Bounding Sphere.Radius=2", false);
    assert_eq!(done.exit_code, 0, "{r}");
    let (done, r) = run("Triangles[0]=0,1,9", false);
    assert_eq!(done.exit_code, 1, "{r}");
}

fn export(b: &[u8]) -> Value {
    let d = tempfile::tempdir().unwrap();
    let p = [put(d.path(), "a.nif", b)];
    let to = WriteTo {
        out: d.path().join("out"),
        ..WriteTo::default()
    };
    let (done, r) = rows(|row| {
        let c = CancelToken::default();
        nif_cmd::export(&p, false, &Lookup::default(), &to, &c, row)
    });
    assert_eq!(done.exit_code, 0, "{r}");
    r
}

#[test]
fn export_says_what_it_leaves_out_and_passes_on() {
    let r = export(&quad(|q| {
        q.triangles = vec![[0, 1, 2], [0, 2, 9], [0, 9, 3]];
        q.at[3][1] = f32::INFINITY;
    }));
    let notes = r[0]["notes"].to_string();
    assert!(
        notes.contains("2 triangles name a vertex past the 4 there are and are left out, the first is triangle 1"),
        "{r}"
    );
    assert!(
        notes.contains("1 vertex positions are no number or not finite, the first vertex 3"),
        "{r}"
    );
    let r = export(&mesh(&[Quad::default()]));
    assert_eq!(r[0]["notes"], json!([]), "{r}");
}

fn diff(a: &[u8], b: &[u8]) -> Value {
    let d = tempfile::tempdir().unwrap();
    let (a, b) = (put(d.path(), "a.nif", a), put(d.path(), "b.nif", b));
    let (done, r) = rows(|row| nif_cmd::diff(&a, &b, &Lookup::default(), row));
    assert_eq!(done.exit_code, 0);
    r[0].clone()
}

#[test]
fn diff_pairs_blocks_by_name_and_place_not_by_number() {
    let named = |name| Quad {
        name,
        ..Quad::default()
    };
    let two = mesh(&[named("A"), named("B")]);
    let doc = nif::write::NifDoc::open(&two).unwrap();
    // The same tree, with shape B's blocks before shape A's.
    let order = [0u32, 5, 6, 7, 8, 1, 2, 3, 4];
    let mut n = Nif::new(100);
    for s in doc.strings() {
        n.string(std::str::from_utf8(s).unwrap());
    }
    let new = |old: i32| order.iter().position(|&o| o as i32 == old).unwrap() as i32;
    for &old in &order {
        let mut body = doc.block(old).to_vec();
        let h = nif::header::Header::parse(&two).unwrap();
        for l in nif::schema::links(&h, &two, old as usize).unwrap().refs {
            let to = i32::from_le_bytes(body[l.at..l.at + 4].try_into().unwrap());
            if to >= 0 {
                body[l.at..l.at + 4].copy_from_slice(&new(to).to_le_bytes());
            }
        }
        n.block(std::str::from_utf8(doc.kind(old)).unwrap(), body);
    }
    let r = diff(&two, &n.bytes());
    assert_eq!(r["blocks"], json!([]), "{r}");

    // Without shape A: only its blocks and the root's list.
    let r = diff(&two, &mesh(&[named("B")]));
    let blocks = r["blocks"].as_array().unwrap();
    let removed = blocks.iter().filter(|b| b["change"] == "removed").count();
    assert_eq!((removed, blocks.len()), (4, 5), "{r}");
}

#[test]
fn diff_tells_what_differs_in_a_shape() {
    let a = mesh(&[Quad::default()]);
    assert_eq!(diff(&a, &a)["blocks"], json!([]));
    let r = diff(&a, &quad(|q| q.at[2][0] = 1.5));
    let shapes: Vec<&Value> = r["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|b| b["change"].get("geometry"))
        .collect();
    assert_eq!(
        shapes,
        [
            &json!({"vertices": [4, 4], "triangles": [2, 2], "arrays": [{"name": "positions", "values": 1, "largest": 0.5}]})
        ],
        "{r}"
    );
    let r = diff(&a, &quad(|q| q.triangles.truncate(1)));
    assert!(r.to_string().contains("\"triangles\":[2,1]"), "{r}");
}

#[test]
fn info_says_the_parent_the_collision_and_the_counts_of_le_shapes() {
    let d = tempfile::tempdir().unwrap();
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../nif/tests/fixtures/");
    let le = std::fs::read(format!("{dir}optimize_input_LE.nif")).unwrap();
    let col = std::fs::read(format!("{dir}TestNifFile_Furniture_Col_SE.nif")).unwrap();
    let info = |b: &[u8]| {
        let p = [put(d.path(), "a.nif", b)];
        let (_, r) = rows(|row| {
            let c = CancelToken::default();
            nif_cmd::info(&p, false, &Lookup::default(), &c, row)
        });
        r[0].clone()
    };
    let r = info(&le);
    let shape = &r["shapes"][0];
    assert!(
        shape["vertices"].as_u64() > Some(0) && shape["triangles"].as_u64() > Some(0),
        "{r}"
    );
    assert_eq!(r["collision"], json!([]), "{r}");
    let r = info(&col);
    let on = r["collision"].as_array().unwrap();
    assert!(!on.is_empty(), "{r}");
    let nodes = r["nodes"].as_array().unwrap();
    assert!(nodes[0]["parent"].is_null(), "{r}");
    assert!(nodes.iter().skip(1).all(|n| n["parent"].is_u64()), "{r}");
}

#[test]
fn an_npz_that_fits_no_shape_is_a_failure() {
    let d = tempfile::tempdir().unwrap();
    let file = put(d.path(), "a.nif", &mesh(&[Quad::default()]));
    let npz_of = |name: &str, b: &[u8]| {
        let nif = put(d.path(), name, b);
        let to = WriteTo {
            out: d.path().join("npz"),
            ..WriteTo::default()
        };
        let c = CancelToken::default();
        nif_cmd::export(&[nif], false, &Lookup::default(), &to, &c, &mut |_| ()).unwrap();
        d.path().join("npz").join(name.replace(".nif", ".npz"))
    };
    let run = |npz: PathBuf| {
        let req = SetRequest {
            inputs: vec![file.clone()],
            npz: Some(npz),
            out: d.path().join("out"),
            ..SetRequest::default()
        };
        rows(|row| set(&req, &CancelToken::default(), row))
    };
    let (done, r) = run(npz_of("same.nif", &mesh(&[Quad::default()])));
    assert_eq!((done.exit_code, &r[0]["state"]), (0, &json!("unchanged")));
    let other = quad(|q| q.at[2][0] = 7.0);
    let (done, r) = run(npz_of("other.nif", &other));
    assert_eq!(done.exit_code, 1, "{r}");
    assert!(r.to_string().contains("nothing applied"), "{r}");
}

/// Through `run`, as the program does it.
#[test]
fn check_textures_lists_those_that_are_not_found() {
    let d = tempfile::tempdir().unwrap();
    let data = d.path().join("data");
    let file = put(&data, "meshes/a.nif", &mesh(&[Quad::default()]));
    put(&data, "textures/a.dds", b"x");
    let run = |textures: bool| {
        let req: NifRequest = serde_json::from_value(json!({
            "cwd": d.path(), "lookup": {"data": [], "mo2": null, "profile": null},
            "to": {"out": "", "dry_run": false, "overwrite": false, "allow_errors": false},
            "command": {"check": {"paths": [&file], "recursive": false, "textures": textures}},
        }))
        .unwrap();
        let c = CancelToken::default();
        rows(|row| nif_cmd::run(req, d.path().into(), &c, row))
    };
    let (done, r) = run(false);
    assert_eq!((done.exit_code, &r[0]["findings"]), (0, &json!([])));
    let (done, r) = run(true);
    let f = r[0]["findings"].as_array().unwrap();
    assert_eq!((done.exit_code, f.len()), (0, 1), "{r}");
    assert_eq!(
        (&f[0]["shape"], &f[0]["text"]),
        (
            &json!("Quad"),
            &json!("Texture not found, slot 2: textures/a_n.dds")
        )
    );
}

#[test]
fn set_names_only_what_it_wrote_where_two_shapes_share_a_name() {
    let d = tempfile::tempdir().unwrap();
    let other = Quad {
        at: [[0., 0., 5.], [1., 0., 5.], [1., 1., 5.], [0., 1., 5.]],
        ..Quad::default()
    };
    let file = put(d.path(), "a.nif", &mesh(&[Quad::default(), other]));
    let req = SetRequest {
        inputs: vec![file],
        shapes: vec!["#1".into()],
        assignments: vec!["name=Other".into()],
        out: d.path().join("out"),
        dry_run: true,
        ..SetRequest::default()
    };
    let (_, r) = rows(|row| set(&req, &CancelToken::default(), row));
    let changes = r[0]["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1, "{r}");
    assert_eq!(changes[0]["block"], 1, "{r}");
}

/// The LE fixture with `set` values, and the numbers of its first shape's data and skin partition.
fn le(values: &[(u32, &str, &str)]) -> Vec<u8> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../nif/tests/fixtures/");
    let b = std::fs::read(format!("{dir}optimize_input_LE.nif")).unwrap();
    let mut doc = nif::write::NifDoc::open(&b).unwrap();
    for (block, path, value) in values {
        nif::schema::set(&mut doc, *block, path, value).unwrap();
    }
    doc.bytes()
}

/// `b` without the triangles of the first shape: its data block (4) and its one skin partition (7). `set` can't take
/// entries out of an array.
fn without_triangles(b: &[u8]) -> Vec<u8> {
    let mut doc = nif::write::NifDoc::open(b).unwrap();
    let u16_at = |v: &[u8], at: usize| usize::from(u16::from_le_bytes([v[at], v[at + 1]]));
    let mut data = doc.block(4).to_vec();
    // Num Triangles, Num Triangle Points, Has Triangles.
    let head = [68, 0, 204, 0, 0, 0, 1];
    let at = data.windows(7).position(|w| w == head).unwrap();
    data[at..at + 7].fill(0);
    data.drain(at + 7..at + 7 + 68 * 6);
    doc.set_block(4, data);
    let mut part = doc.block(7).to_vec();
    // One partition: vertices, triangles, bones, strips and weights per vertex, the bones, then the vertex map and the
    // weights, each after its flag.
    assert_eq!((part[0], u16_at(&part, 6)), (1, 68));
    let (vertices, bones, wide) = (u16_at(&part, 4), u16_at(&part, 8), u16_at(&part, 12));
    let at = 14 + 2 * bones + 1 + 2 * vertices + 1 + 4 * wide * vertices + 1;
    part.drain(at..at + 68 * 6);
    part[6..8].fill(0);
    doc.set_block(7, part);
    doc.bytes()
}

/// A fault that the source had is no reason to refuse the conversion.
#[test]
fn convert_takes_an_le_skin_that_had_no_triangles() {
    let b = without_triangles(&le(&[]));
    let (exit, f) = check(&b);
    assert!(
        exit == 4 && has(&f, true, "Nothing of it is drawn: no triangles"),
        "{f:?}"
    );
    let d = tempfile::tempdir().unwrap();
    let p = [put(d.path(), "a.nif", &b)];
    let to = WriteTo {
        out: d.path().join("out"),
        ..WriteTo::default()
    };
    let (done, r) = rows(|row| {
        let c = CancelToken::default();
        nif_cmd::convert(&p, false, &Lookup::default(), None, &to, &c, row)
    });
    assert_eq!(done.exit_code, 0, "{r}");
}
/// Two faults in one shape can be mended one block at a time.
#[test]
fn set_mends_one_of_two_faults_of_a_shape() {
    let b = le(&[
        (4, "Triangles[0]", "0,1,900"),
        (7, "Partitions[0].Vertex Map[0]", "900"),
    ]);
    let (_, f) = check(&b);
    assert!(has(&f, true, "triangle corners are past"), "{f:?}");
    assert!(has(&f, true, "corners in the skin partitions"), "{f:?}");
    let d = tempfile::tempdir().unwrap();
    let file = put(d.path(), "a.nif", &b);
    let req = SetRequest {
        inputs: vec![file],
        block: Some(4),
        assignments: vec!["Triangles[0]=0,1,2".into()],
        out: d.path().join("out"),
        dry_run: true,
        ..SetRequest::default()
    };
    let (done, r) = rows(|row| set(&req, &CancelToken::default(), row));
    assert_eq!(done.exit_code, 0, "{r}");
}

#[test]
fn check_tells_of_a_sphere_that_is_no_number_and_of_opaque_pixels() {
    let (_, f) = check(&quad(|q| q.sphere[0] = f32::NAN));
    assert!(has(&f, false, "sphere is no number"), "{f:?}");
    let (_, f) = check(&quad(|q| q.threshold = Some(255)));
    assert!(has(&f, false, "only fully opaque pixels are seen"), "{f:?}");
}

#[test]
fn a_position_that_became_no_number_differs_by_no_amount() {
    let r = diff(&mesh(&[Quad::default()]), &quad(|q| q.at[2][0] = f32::NAN));
    assert!(r.to_string().contains("\"values\":1"), "{r}");
    assert!(!r.to_string().contains("\"largest\":0.0"), "{r}");
}

#[test]
fn check_tells_of_a_shape_far_from_all_others_and_of_weights() {
    let far = Quad {
        name: "Far",
        at: [
            [9000., 0., 0.],
            [9001., 0., 0.],
            [9001., 1., 0.],
            [9000., 1., 0.],
        ],
        sphere: [9000.5, 0.5, 0., 0.75],
        ..Quad::default()
    };
    let (_, f) = check(&mesh(&[Quad::default(), far]));
    assert!(has(&f, false, "units away from every other shape"), "{f:?}");
    let b = le(&[(7, "Partitions[0].Vertex Weights[0]", "0.5")]);
    let (_, f) = check(&b);
    assert!(has(&f, false, "don't add up to 1"), "{f:?}");
}

#[test]
fn a_renamed_bone_is_no_changed_weight() {
    let d = tempfile::tempdir().unwrap();
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../nif/tests/fixtures/");
    let b = std::fs::read(format!("{dir}TestNifFile_Skinned_SE.nif")).unwrap();
    let file = put(d.path(), "a.nif", &b);
    let req = SetRequest {
        inputs: vec![file.clone()],
        nodes: vec!["BoneA".into()],
        assignments: vec!["name=BoneC".into()],
        out: d.path().join("out"),
        ..SetRequest::default()
    };
    let (done, r) = rows(|row| set(&req, &CancelToken::default(), row));
    assert_eq!(done.exit_code, 0, "{r}");
    assert!(!r.to_string().contains("geometry"), "{r}");
    let new = d.path().join("out/a.nif");
    let (_, r) = rows(|row| nif_cmd::diff(&file, &new, &Lookup::default(), row));
    assert!(!r.to_string().contains("geometry"), "{r}");
}

/// The error names the shape, and the new name doesn't make it a new one.
#[test]
fn a_shape_whose_place_is_no_number_can_be_renamed() {
    let d = tempfile::tempdir().unwrap();
    let file = put(d.path(), "a.nif", &quad(|q| q.scale = f32::NAN));
    let req = SetRequest {
        inputs: vec![file],
        shapes: vec!["#1".into()],
        assignments: vec!["name=Other".into()],
        out: d.path().join("out"),
        dry_run: true,
        ..SetRequest::default()
    };
    let (done, r) = rows(|row| set(&req, &CancelToken::default(), row));
    assert_eq!(
        (done.exit_code, &r[0]["state"]),
        (0, &json!("would_write")),
        "{r}"
    );
}
