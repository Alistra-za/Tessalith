//! `export` and `set --npz` (Note KR).
#[path = "../../nif/tests/builder/mod.rs"]
mod builder;

use builder::{scenes, Nif};
use engine::api::CancelToken;
use sdc_gui::nif_cmd::npz::{self, Array, Data};
use sdc_gui::nif_cmd::rows::*;
use sdc_gui::nif_cmd::{export, set, Lookup, SetRequest, WriteTo};
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> Vec<u8> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../nif/tests/fixtures/");
    std::fs::read(format!("{dir}{name}")).unwrap()
}

fn skinned() -> Vec<u8> {
    fixture("TestNifFile_Skinned_SE.nif")
}

fn put(dir: &Path, rel: &str, b: &[u8]) -> PathBuf {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b).unwrap();
    p
}

fn run(inputs: &[PathBuf], to: &WriteTo) -> Result<(Done, Vec<Row>), String> {
    let mut rows = vec![];
    let (none, cancel) = (Lookup::default(), CancelToken::default());
    let done = export(inputs, true, &none, to, &cancel, &mut |r| rows.push(r));
    done.map(|d| (d, rows)).map_err(|e| e.text)
}

fn to(out: PathBuf) -> WriteTo {
    WriteTo {
        out,
        ..WriteTo::default()
    }
}

fn read(b: &[u8]) -> Vec<Array> {
    let npz = npz::Npz::open(b).unwrap();
    let all = npz.names.iter();
    all.map(|n| npz.get(n, npz::MOST).unwrap().unwrap())
        .collect()
}

/// The arrays of one mesh, and its row.
fn exported(b: &[u8]) -> (Vec<Array>, Row) {
    let d = tempfile::tempdir().unwrap();
    let nif = put(d.path(), "a.nif", b);
    let (_, mut rows) = run(&[nif], &to(d.path().join("out"))).unwrap();
    let row = rows.remove(0);
    let arrays = match std::fs::read(d.path().join("out/a.npz")) {
        Ok(b) => read(&b),
        Err(_) => vec![],
    };
    (arrays, row)
}

fn names(a: &[Array]) -> Vec<&str> {
    a.iter().map(|a| &a.name[..]).collect()
}

fn array<'a>(a: &'a mut [Array], name: &str) -> &'a mut Array {
    let has = names(a).join(" ");
    let hit = a.iter_mut().find(|a| a.name == name);
    hit.unwrap_or_else(|| panic!("no {name} in {has}"))
}

fn floats<'a>(a: &'a mut [Array], name: &str) -> &'a mut Vec<f32> {
    match &mut array(a, name).data {
        Data::F32(v) => v,
        d => panic!("{name}: {d:?}"),
    }
}

fn texts(a: &mut [Array], name: &str) -> Vec<String> {
    match &array(a, name).data {
        Data::Text(v) => v.clone(),
        d => panic!("{name}: {d:?}"),
    }
}

/// `set --npz` on one mesh: its row and the new file.
fn given(b: &[u8], arrays: &[Array]) -> (Row, Option<Vec<u8>>) {
    let d = tempfile::tempdir().unwrap();
    let req = SetRequest {
        inputs: vec![put(d.path(), "a.nif", b)],
        npz: Some(put(d.path(), "a.npz", &npz::write(arrays).unwrap())),
        out: d.path().join("out"),
        ..SetRequest::default()
    };
    let mut rows = vec![];
    set(&req, &CancelToken::default(), &mut |r| rows.push(r)).unwrap();
    (
        rows.remove(0),
        std::fs::read(d.path().join("out/a.nif")).ok(),
    )
}

fn why(r: &Row) -> &str {
    match r {
        Row::Failed { why, .. } => why,
        r => panic!("{r:?}"),
    }
}

fn state(r: &Row) -> (&SetState, &[String]) {
    match r {
        Row::Set { state, notes, .. } => (state, notes),
        r => panic!("{r:?}"),
    }
}

/// `b` after `set` with these assignments, on the shapes of these names.
fn changed(b: &[u8], assignments: &[&str], shapes: &[&str]) -> Vec<u8> {
    let d = tempfile::tempdir().unwrap();
    let text = |v: &[&str]| v.iter().map(|a| a.to_string()).collect();
    let req = SetRequest {
        inputs: vec![put(d.path(), "a.nif", b)],
        out: d.path().join("out"),
        assignments: text(assignments),
        shapes: text(shapes),
        ..SetRequest::default()
    };
    let done = set(&req, &CancelToken::default(), &mut |_| ()).unwrap();
    assert_eq!(done.exit_code, 0);
    std::fs::read(d.path().join("out/a.nif")).unwrap()
}

/// With vertex colours on both shapes.
fn coloured() -> Vec<u8> {
    changed(
        &skinned(),
        &["vertex_color=10,20,30", "vertex_alpha=40"],
        &[],
    )
}

#[test]
fn a_mesh_becomes_arrays() {
    let b = coloured();
    let (mut a, row) = exported(&b);
    let of = |s: &str| {
        let kinds = "v uv n tan bit c t world tex W bones skin2bone root2skin part";
        let kinds = kinds.split(' ').map(|k| format!("{s}_{k}"));
        kinds.collect::<Vec<_>>()
    };
    let mut want = vec!["names".to_string(), "blocks".into()];
    want.extend([of("cylinder_1"), of("cylinder_2")].concat());
    want.extend(["nodes", "nodeparents", "nodeworld", "source"].map(String::from));
    assert_eq!(names(&a), want);
    let shape = |a: &mut [Array], k: &str| array(a, &format!("cylinder_1_{k}")).shape.clone();
    for (k, s) in [
        ("v", &[136, 3][..]),
        ("uv", &[136, 2]),
        ("bit", &[136, 3]),
        ("c", &[136, 4]),
        ("t", &[68, 3]),
        ("world", &[4, 4]),
        ("tex", &[]),
        ("W", &[136, 2]),
        ("bones", &[2]),
        ("skin2bone", &[2, 4, 4]),
        ("root2skin", &[4, 4]),
        ("part", &[68]),
    ] {
        assert_eq!(shape(&mut a, k), s, "{k}");
    }
    assert_eq!(texts(&mut a, "names"), ["cylinder_1", "cylinder_2"]);
    assert_eq!(array(&mut a, "blocks").data, Data::I32(vec![3, 9]));
    assert_eq!(texts(&mut a, "cylinder_2_tex"), ["textures\\gray.dds"]);
    let c = floats(&mut a, "cylinder_1_c");
    assert_eq!(c[..4], [10.0, 20.0, 30.0, 40.0].map(|v: f32| v / 255.0));
    let Row::Export {
        state,
        shapes,
        skipped,
        ..
    } = &row
    else {
        panic!("{row:?}")
    };
    assert_eq!(*state, SetState::Written);
    let of = |s: &ExportShape| (s.name.clone(), s.block, s.vertices, s.triangles);
    assert_eq!(of(&shapes[0]), ("cylinder_1".into(), 3, 136, 68));
    assert_eq!((shapes.len(), skipped.len()), (2, 0));
    // The hash that `sha256sum` gives.
    use sha2::Digest;
    let hash = format!("{:x}", sha2::Sha256::digest(&b));
    assert_eq!(texts(&mut a, "source"), [hash]);
}

fn triangle(name: i32) -> Vec<u8> {
    let w = scenes::avobj(scenes::net(name)).fs(&[0.0; 4]);
    let w = w.i32(-1).i32(-1).i32(-1).u64((1 << 44) | 4);
    let w = w
        .u16(1)
        .u16(3)
        .u32(3 * 16 + 6)
        .fs(&[0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0]);
    w.u16(0).u16(1).u16(2).u32(0).0
}

/// Shapes of these names, each a triangle.
fn triangles(names: &[&str]) -> Vec<u8> {
    let mut n = Nif::new(100);
    for name in names {
        let name = n.string(name);
        n.block("BSTriShape", triangle(name));
    }
    n.bytes()
}

#[test]
fn names_are_made_unique() {
    let (mut a, _) = exported(&triangles(&["S", "S", "", "a\\b", "C:0"]));
    let want = ["S#0", "S#1", "#2", "a/b", "C:0"];
    assert_eq!(texts(&mut a, "names"), want);
    for n in want {
        assert_eq!(floats(&mut a, &format!("{n}_v")).len(), 9);
        assert!(!names(&a).contains(&&format!("{n}_n")[..]), "left out");
    }
    // Two that would meet: "S#1" by its own name, and the second "S".
    let (a, row) = exported(&triangles(&["S", "S", "S#1"]));
    assert!(a.is_empty());
    assert_eq!(why(&row), "two shapes would be called S#1");
}

#[test]
fn exports_keep_what_is_there() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "in/x/a.nif", &skinned());
    put(d.path(), "in/b.nif", &skinned());
    let mut w = to(d.path().join("out"));
    w.dry_run = true;
    let input = [d.path().join("in")];
    let (done, rows) = run(&input, &w).unwrap();
    assert_eq!((done.exit_code, rows.len()), (0, 2));
    assert!(matches!(
        &rows[0],
        Row::Export {
            state: SetState::WouldWrite,
            ..
        }
    ));
    assert!(!w.out.exists(), "a dry run writes nothing");
    w.dry_run = false;
    put(d.path(), "out/b.npz", b"mine");
    let (done, _) = run(&input, &w).unwrap();
    assert_eq!((done.exit_code, done.kept, done.files), (1, 1, 2));
    assert_eq!(std::fs::read(w.out.join("b.npz")).unwrap(), b"mine");
    assert!(w.out.join("x/a.npz").is_file());
    w.overwrite = true;
    assert_eq!(run(&input, &w).unwrap().0.exit_code, 0);
    let b = std::fs::read(w.out.join("b.npz")).unwrap();
    assert!(
        b == std::fs::read(w.out.join("x/a.npz")).unwrap(),
        "equal input, equal bytes"
    );
    assert!(
        run(&input, &to(d.path().join("in"))).is_err(),
        "over an input folder"
    );
}

#[test]
fn node_arrays_of_a_tree() {
    let b = fixture("TestNifFile_DeepGraph_SE.nif");
    let (mut a, _) = exported(&b);
    let nodes = texts(&mut a, "nodes");
    let Data::I32(parents) = array(&mut a, "nodeparents").data.clone() else {
        panic!()
    };
    let h = nif::header::Header::parse(&b).unwrap();
    let g = nif::graph::read_graph(&h, &b);
    let mut blocks: Vec<u32> = g.local.keys().copied().collect();
    blocks.sort();
    assert!(nodes.len() > 20 && nodes.len() == blocks.len());
    assert_eq!(parents[0], -1);
    for (i, block) in blocks.iter().enumerate() {
        let net = nif::net::read_net(&h, &b, *block as usize).unwrap();
        assert_eq!(nodes[i].as_bytes(), h.string(net.name).unwrap());
        if parents[i] >= 0 {
            assert_eq!(g.parent[block], blocks[parents[i] as usize]);
        }
        let world = &floats(&mut a, "nodeworld")[16 * i..][..16];
        let want = nif::graph::place(&g, &h, &b, *block).unwrap();
        assert_eq!(world[..12], want.concat());
        assert_eq!(world[12..], [0.0, 0.0, 0.0, 1.0]);
    }
}

#[test]
fn a_skeleton_gives_its_nodes() {
    let mut n = Nif::new(100);
    let names = ["Root", "Arm"].map(|s| n.string(s));
    n.block("NiNode", scenes::node(names[0], &[], &[1]));
    n.block("NiNode", scenes::node(names[1], &[], &[]));
    let b = n.bytes();
    let (mut a, _) = exported(&b);
    assert_eq!(texts(&mut a, "nodes"), ["Root", "Arm"]);
    assert_eq!(array(&mut a, "nodeparents").data, Data::I32(vec![-1, 0]));
    assert_eq!(array(&mut a, "names").shape, [0]);
    let (row, _) = given(&b, &a);
    assert_eq!(state(&row).0, &SetState::Unchanged);
}

#[test]
fn a_shape_that_cannot_be_exported_is_named() {
    let mut n = Nif::new(83);
    let name = n.string("Strip");
    n.block("NiTriStrips", scenes::shape(83, name, -1, -1).1);
    let (a, row) = exported(&n.bytes());
    assert!(a.is_empty());
    assert!(why(&row).starts_with("Strip: is made of strips"), "{row:?}");
    // Particle systems are no meshes.
    let (a, row) = exported(&fixture("TestNifFile_Animated_LE.nif"));
    let Row::Export {
        shapes, skipped, ..
    } = &row
    else {
        panic!("{row:?}")
    };
    assert_eq!((shapes.len(), skipped.len()), (5, 0));
    assert!(!a.is_empty());
}

/// Skinned_Dynamic with eyes and eye data.
fn eyes() -> Vec<u8> {
    let b = fixture("TestNifFile_Skinned_Dynamic_SE.nif");
    changed(&b, &["shader_type=16", "eye_data=sides"], &[])
}

#[test]
fn an_export_given_back_changes_nothing() {
    for b in [
        fixture("TestNifFile_DeepGraph_SE.nif"),
        coloured(),
        eyes(),
        skinned(),
    ] {
        let (a, _) = exported(&b);
        let (row, out) = given(&b, &a);
        assert_eq!(state(&row).0, &SetState::Unchanged, "{row:?}");
        assert!(out.is_none());
        let takes = names(&a)
            .iter()
            .any(|n| n.ends_with("_c") || n.ends_with("_eye"));
        assert_eq!(state(&row).1.len(), usize::from(!takes), "{row:?}");
    }
}

#[test]
fn colours_edited_in_an_npz_arrive() {
    let b = coloured();
    let (mut a, _) = exported(&b);
    let c = floats(&mut a, "cylinder_2_c");
    for (i, v) in c.iter_mut().enumerate() {
        *v = (i * 7 % 256) as f32 / 255.0;
    }
    let want = c.clone();
    let (row, out) = given(&b, &a);
    assert_eq!(state(&row), (&SetState::Written, &[][..]));
    let (mut now, _) = exported(&out.unwrap());
    assert_eq!(*floats(&mut now, "cylinder_2_c"), want);
    // All else is as it was.
    now.retain(|x| !["cylinder_2_c", "source"].contains(&&x.name[..]));
    a.retain(|x| !["cylinder_2_c", "source"].contains(&&x.name[..]));
    assert_eq!(now, a);
}

#[test]
fn a_channel_the_mesh_lacks_is_added_and_told() {
    let b = skinned();
    let (mut a, _) = exported(&b);
    a.push(Array {
        name: "cylinder_1_c".into(),
        shape: vec![136, 4],
        data: Data::F32(vec![0.2; 136 * 4]),
    });
    let (row, out) = given(&b, &a);
    let (s, notes) = state(&row);
    assert_eq!((s, notes.len()), (&SetState::Written, 1));
    assert!(
        notes[0].starts_with("cylinder_1: had no vertex colours"),
        "{notes:?}"
    );
    let (mut now, _) = exported(&out.unwrap());
    assert_eq!(
        floats(&mut now, "cylinder_1_c")[..],
        [51.0 / 255.0; 136 * 4]
    );
    assert!(!names(&now).contains(&"cylinder_2_c"));
}

#[test]
fn eye_data_edited_in_an_npz_arrives() {
    let b = eyes();
    let (mut a, _) = exported(&b);
    let e = floats(&mut a, "cylinder_1_eye");
    e.iter_mut()
        .enumerate()
        .for_each(|(i, v)| *v = i as f32 / 8.0);
    let want = e.clone();
    let (_, out) = given(&b, &a);
    let (mut now, _) = exported(&out.unwrap());
    assert_eq!(*floats(&mut now, "cylinder_1_eye"), want);
    floats(&mut a, "cylinder_1_eye")[3] = f32::NAN;
    assert!(why(&given(&b, &a).0).contains("finite"));
}

#[test]
fn another_mesh_is_refused() {
    let b = coloured();
    let (whole, _) = exported(&b);
    type Edit = fn(&mut Vec<Array>);
    let edits: [(Edit, &str); 4] = [
        (
            |a| floats(a, "cylinder_1_v")[5] = f32::from_bits(1),
            "cylinder_1_v",
        ),
        (|a| floats(a, "cylinder_1_v").reverse(), "cylinder_1_v"),
        (|a| a.retain(|x| x.name != "cylinder_2_v"), "cylinder_2_v"),
        (
            |a| {
                let v = array(a, "cylinder_1_v");
                v.shape = vec![135, 3];
                floats(a, "cylinder_1_v").truncate(405);
            },
            "[135, 3]",
        ),
    ];
    for (edit, told) in edits {
        let mut a = whole.clone();
        edit(&mut a);
        let (row, out) = given(&b, &a);
        assert!(why(&row).contains(told) && out.is_none(), "{row:?}");
    }
}

/// Both shapes on one skin partition.
fn shared() -> Vec<u8> {
    let b = skinned();
    let h = nif::header::Header::parse(&b).unwrap();
    let kind = nif::scan::scan(&b).unwrap().shapes[0].head.kind;
    let skin = |i: usize| {
        nif::shape_head::decode_head_at(&h, &b, i, kind)
            .unwrap()
            .1
            .shader
            - 4
    };
    let (first, second) = (skin(3), skin(9));
    let mut b = b.clone();
    b.copy_within(first..first + 4, second);
    changed(&b, &["vertex_color=10,20,30"], &[])
}

#[test]
fn shared_vertices_need_equal_values() {
    let b = shared();
    let (mut a, _) = exported(&b);
    floats(&mut a, "cylinder_1_c").fill(1.0);
    let (row, out) = given(&b, &a);
    let e = why(&row);
    assert!(e.contains("cylinder_1") && e.contains("cylinder_2"), "{e}");
    assert!(out.is_none());
    floats(&mut a, "cylinder_2_c").fill(1.0);
    let (_, out) = given(&b, &a);
    let (mut now, _) = exported(&out.unwrap());
    for n in ["cylinder_1_c", "cylinder_2_c"] {
        assert!(floats(&mut now, n).iter().all(|v| *v == 1.0));
    }
    // One alone, without a word on the other.
    a.retain(|x| x.name != "cylinder_2_c");
    assert!(why(&given(&b, &a).0).contains("same values"));
}

#[test]
fn a_changed_source_is_told() {
    let b = coloured();
    let (mut a, _) = exported(&b);
    floats(&mut a, "cylinder_1_c")[0] = 1.0;
    let later = changed(&b, &["glossiness=7"], &[]);
    let (row, out) = given(&later, &a);
    let (s, notes) = state(&row);
    assert_eq!(s, &SetState::Written);
    assert!(notes[0].contains("changed since the export"), "{notes:?}");
    assert!(out.is_some());
}

#[test]
fn wrong_arrays_say_why() {
    let b = coloured();
    let (whole, _) = exported(&b);
    let c = "cylinder_1_c";
    type Edit = fn(&mut Vec<Array>);
    let edits: [(Edit, &str); 8] = [
        (|a| floats(a, "cylinder_1_c")[7] = 255.0, "from 0 to 1"),
        (|a| floats(a, "cylinder_1_c")[7] = -0.01, "from 0 to 1"),
        (|a| floats(a, "cylinder_1_c")[7] = f32::NAN, "from 0 to 1"),
        (
            |a| {
                array(a, "cylinder_1_c").shape = vec![136, 3];
                floats(a, "cylinder_1_c").truncate(408);
            },
            "[136, 4]",
        ),
        (
            |a| array(a, "cylinder_1_c").shape = vec![4, 136],
            "[136, 4]",
        ),
        (
            |a| array(a, "cylinder_1_c").data = Data::I32(vec![0; 544]),
            "float32",
        ),
        (
            |a| array(a, "cylinder_1_c").name = "Body_c".into(),
            "no shape Body; it has cylinder_1, cylinder_2",
        ),
        (
            |a| {
                a.retain(|x| ["names", "cylinder_1_v"].contains(&&x.name[..]));
                array(a, "names").name = "Body|c".into();
            },
            "<shape>_c",
        ),
    ];
    for (edit, told) in edits {
        let mut a = whole.clone();
        edit(&mut a);
        let (row, out) = given(&b, &a);
        assert!(why(&row).contains(told) && out.is_none(), "{told}: {row:?}");
    }
    let mut a = whole.clone();
    // An alpha property isn't needed, and -0.0 is 0.
    floats(&mut a, c)[7] = -0.0;
    assert!(given(&b, &a).1.is_some());
    // Eye data for a shape without eyes.
    a.push(Array {
        name: "cylinder_1_eye".into(),
        shape: vec![136],
        data: Data::F32(vec![0.0; 136]),
    });
    assert!(why(&given(&b, &a).0).contains("eye shader"));
}

/// An SE file with shapes of the old kind, whose colours are floats.
#[test]
fn an_old_shape_is_left_alone_or_named() {
    let mut b = fixture("TestNifFile_Animated_LE.nif");
    let le = b.clone();
    let line = b.iter().position(|c| *c == b'\n').unwrap() + 1;
    b[line + 13] = 100;
    let (mut a, _) = exported(&b);
    let name = texts(&mut a, "names").remove(0);
    let key = format!("{name}_c");
    let first = floats(&mut a, &key)[..4].to_vec();
    let bytes: Vec<u8> = first.iter().flat_map(|v| v.to_le_bytes()).collect();
    let at = b.windows(16).position(|w| w == bytes).unwrap();
    // One outside 0 to 1, and one between two bytes.
    b[at..at + 4].copy_from_slice(&1.5f32.to_le_bytes());
    b[at + 4..at + 8].copy_from_slice(&0.3001f32.to_le_bytes());
    let (mut a, _) = exported(&b);
    assert_eq!(floats(&mut a, &key)[..2], [1.5, 0.3001]);
    let (row, _) = given(&b, &a);
    assert_eq!(state(&row).0, &SetState::Unchanged, "{row:?}");
    floats(&mut a, &key)[0] = 1.0;
    floats(&mut a, &key)[1] = 0.3;
    let (row, out) = given(&b, &a);
    assert!(why(&row).starts_with(&name) && out.is_none(), "{row:?}");
    let (a, _) = exported(&le);
    assert!(why(&given(&le, &a).0).contains("LE mesh"));
}

#[test]
fn what_an_npz_cannot_go_with_is_a_usage_error() {
    let d = tempfile::tempdir().unwrap();
    let nif = put(d.path(), "a.nif", &skinned());
    let good = SetRequest {
        npz: Some(put(d.path(), "a.npz", &npz::write(&[]).unwrap())),
        inputs: vec![nif.clone()],
        out: d.path().join("out"),
        ..SetRequest::default()
    };
    let is_usage = |r: &SetRequest| set(r, &CancelToken::default(), &mut |_| ()).is_err();
    assert!(!is_usage(&good));
    let of = |f: &dyn Fn(&mut SetRequest)| {
        let mut r = good.clone();
        f(&mut r);
        r
    };
    for (i, r) in [
        of(&|r| r.assignments = vec!["glossiness=7".into()]),
        of(&|r| r.shapes = vec!["cylinder_1".into()]),
        of(&|r| r.nodes = vec!["Root".into()]),
        of(&|r| r.block = Some(3)),
        of(&|r| r.inputs = vec![d.path().into()]),
        of(&|r| r.inputs.push(nif.clone())),
        of(&|r| r.npz = Some(d.path().join("none.npz"))),
    ]
    .iter()
    .enumerate()
    {
        assert!(is_usage(r), "{i}");
    }
}

/// 40 KB of file, a gigabyte in memory: refused by its size, before it is unpacked.
#[test]
fn an_array_larger_than_the_mesh_is_not_unpacked() {
    let b = coloured();
    let (mut a, _) = exported(&b);
    let c = array(&mut a, "cylinder_1_c");
    c.shape = vec![b.len() + 1];
    c.data = Data::F32(vec![0.0; b.len() + 1]);
    let (row, _) = given(&b, &a);
    let want = format!("cylinder_1_c: more than {} values", b.len());
    assert!(why(&row).contains(&want), "{row:?}");
    let (mut a, _) = exported(&b);
    // Another text in `source` is a note, however long.
    let s = array(&mut a, "source");
    (s.shape, s.data) = (vec![], Data::Text(vec!["x".repeat(65)]));
    let (row, _) = given(&b, &a);
    assert_eq!(
        (state(&row).0, state(&row).1.len()),
        (&SetState::Unchanged, 1)
    );
}

/// Root (0), "Low" (1) at 5 units up with "A" (2), and "B" (3) under the root.
fn tree() -> Vec<u8> {
    let mut n = Nif::new(100);
    let names = ["Root", "Low", "A", "B"].map(|s| n.string(s));
    n.block("NiNode", scenes::node(names[0], &[], &[1, 3]));
    let mut low = scenes::node(names[1], &[], &[2]);
    low[24..28].copy_from_slice(&5f32.to_le_bytes());
    n.block("NiNode", low);
    for name in &names[2..] {
        n.block("BSTriShape", triangle(*name));
    }
    n.bytes()
}

fn skipped(r: &Row) -> &[String] {
    match r {
        Row::Export { skipped, .. } => skipped,
        r => panic!("{r:?}"),
    }
}

/// The count of extra data, which is behind the name.
fn broken(b: &[u8], block: usize) -> Vec<u8> {
    let at = nif::header::Header::parse(b).unwrap().offsets[block];
    let mut b = b.to_vec();
    b[at + 4..at + 8].copy_from_slice(&[0xFF; 4]);
    b
}

#[test]
fn what_can_not_be_read_is_named() {
    let b = tree();
    let (mut a, row) = exported(&b);
    assert_eq!(skipped(&row), Vec::<String>::new());
    assert_eq!(floats(&mut a, "A_world")[11], 5.0);
    let (mut a, row) = exported(&broken(&b, 3));
    assert_eq!(texts(&mut a, "names"), ["A"]);
    assert!(skipped(&row).len() == 1 && skipped(&row)[0].starts_with("block 3: a shape"));
    let (mut a, row) = exported(&broken(&b, 1));
    assert!(skipped(&row)[0].starts_with("block 1: a node"), "{row:?}");
    assert_eq!(texts(&mut a, "nodes"), ["Root"]);
    // A skeleton keeps its other nodes.
    let mut n = Nif::new(100);
    let names = ["Root", "Arm"].map(|s| n.string(s));
    n.block("NiNode", scenes::node(names[0], &[], &[1]));
    n.block("NiNode", scenes::node(names[1], &[], &[]));
    let (mut a, row) = exported(&broken(&n.bytes(), 1));
    assert!(skipped(&row)[0].starts_with("block 1: a node"), "{row:?}");
    assert_eq!(texts(&mut a, "nodes"), ["Root"]);
    // Nothing is left: no file.
    let (a, row) = exported(&broken(&broken(&b, 2), 3));
    assert!(
        a.is_empty() && why(&row).starts_with("block 2: a shape"),
        "{row:?}"
    );
}

/// "S#1" says which block it was, and a tool may have given the blocks other numbers.
#[test]
fn a_number_is_only_good_for_the_file_it_came_from() {
    let b = triangles(&["S", "S", "Other"]);
    let (whole, _) = exported(&b);
    let colour = |name: &str| Array {
        name: format!("{name}_c"),
        shape: vec![3, 4],
        data: Data::F32(vec![0.2; 12]),
    };
    let with = |name: &str| [whole.clone(), vec![colour(name)]].concat();
    let later = changed(&b, &["translation=1,2,3"], &["Other"]);
    assert!(given(&b, &with("S#1")).1.is_some());
    assert!(why(&given(&later, &with("S#1")).0).starts_with("S#1: the NIF changed"));
    assert!(given(&later, &with("Other")).1.is_some());
    // The same npz once more: what a number names has the values already.
    let once = given(&b, &with("S#1")).1.unwrap();
    assert_eq!(state(&given(&once, &with("S#1")).0).0, &SetState::Unchanged);
}

#[test]
fn a_name_too_long_for_an_array_is_refused() {
    let mut b = triangles(&[&"~".repeat(150)]);
    b.iter_mut().filter(|c| **c == b'~').for_each(|c| *c = 0xE9);
    let names = texts(&mut exported(&b).0, "names");
    assert_eq!(names, ["\u{e9}".repeat(150)]);
    let long = "x".repeat(300);
    let (_, row) = exported(&triangles(&["A", &long]));
    assert!(why(&row).starts_with("block 1: its name"), "{row:?}");
    let mut n = Nif::new(100);
    let name = n.string(&long);
    n.block("NiNode", scenes::node(name, &[], &[]));
    assert!(why(&exported(&n.bytes()).1).contains("name of a node"));
}
