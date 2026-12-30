//! `sdc nif shape` (Note QC): the npz from outside and the row it makes.
#[path = "../../nif/tests/builder/mod.rs"]
mod builder;

use builder::scenes::{bstri_named, lsp, node, texset};
use builder::Nif;
use sdc_gui::nif_cmd::npz::{self, Array, Data};
use sdc_gui::nif_cmd::rows::*;
use sdc_gui::nif_cmd::{self, Lookup, WriteTo};
use std::path::Path;

/// Root (0) with "A" (1; shader 2, texture set 3).
fn mesh() -> Vec<u8> {
    let mut n = Nif::new(100);
    let (root, a) = (n.string("Root"), n.string("A"));
    n.block("NiNode", node(root, &[], &[1]));
    n.block("BSTriShape", bstri_named(a, 2, -1));
    n.block("BSLightingShaderProperty", lsp(0, 3));
    n.block(
        "BSShaderTextureSet",
        texset(&["a.dds", "", "", "", "", "", "", "", ""]),
    );
    n.bytes()
}

fn floats(name: &str, shape: &[usize], v: &[f32]) -> Array {
    Array {
        name: name.into(),
        shape: shape.into(),
        data: Data::F32(v.to_vec()),
    }
}

/// One triangle.
fn arrays(name: &str) -> Vec<Array> {
    let n = |k: &str| format!("{name}_{k}");
    vec![
        floats(
            &n("v"),
            &[3, 3],
            &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        ),
        floats(&n("uv"), &[3, 2], &[0.0, 1.0, 1.0, 1.0, 0.0, 0.0]),
        floats(
            &n("n"),
            &[3, 3],
            &[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0],
        ),
        Array {
            name: n("t"),
            shape: vec![1, 3],
            data: Data::I32(vec![0, 1, 2]),
        },
    ]
}

/// The row of `shape` on the mesh with these arrays.
fn run(all: &[Array], req: ShapeRequest) -> (Done, Row, Option<Vec<u8>>) {
    let d = tempfile::tempdir().unwrap();
    let (file, from, out) = (
        d.path().join("m.nif"),
        d.path().join("a.npz"),
        d.path().join("out"),
    );
    std::fs::write(&file, mesh()).unwrap();
    std::fs::write(&from, npz::write(all).unwrap()).unwrap();
    let to = WriteTo {
        out: out.clone(),
        ..WriteTo::default()
    };
    let req = ShapeRequest { from, ..req };
    let mut rows = vec![];
    let done = nif_cmd::shape(&file, &req, &Lookup::default(), &to, &mut |r| rows.push(r));
    assert_eq!(std::fs::read(&file).unwrap(), mesh(), "the input");
    let written = std::fs::read(out.join("m.nif")).ok();
    (done.unwrap(), rows.pop().unwrap(), written)
}

fn replace() -> ShapeRequest {
    ShapeRequest {
        replace: Some("A".into()),
        ..ShapeRequest::default()
    }
}

fn state(row: &Row) -> (&SetState, &[String]) {
    let Row::Blocks { state, notes, .. } = row else {
        panic!("{row:?}");
    };
    (state, notes)
}

fn refused(all: &[Array], req: ShapeRequest) -> String {
    let (done, row, written) = run(all, req);
    assert_eq!((done.exit_code, written), (1, None));
    match state(&row).0 {
        SetState::Refused(why) => why.clone(),
        s => panic!("{s:?}"),
    }
}

#[test]
fn one_shape_of_an_npz_needs_no_name() {
    let (done, row, written) = run(&arrays("x"), replace());
    let (s, notes) = state(&row);
    assert_eq!((done.exit_code, s), (0, &SetState::Written), "{notes:?}");
    assert!(written.is_some());
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("A: 3 vertices and 1 triangle")),
        "{notes:?}"
    );
}

#[test]
fn like_takes_the_name_of_the_arrays() {
    let mut all = arrays("Glass#7");
    all.extend(arrays("Frame"));
    let like = ShapeRequest {
        like: Some("A".into()),
        name: Some("Glass#7".into()),
        ..ShapeRequest::default()
    };
    let (done, row, written) = run(&all, like);
    assert_eq!(done.exit_code, 0, "{row:?}");
    let m = nif::model::read_model(&written.unwrap()).unwrap();
    let names: Vec<_> = m.shapes.iter().filter_map(|s| s.name.as_deref()).collect();
    assert_eq!(names, ["A", "Glass"]);
}

#[test]
fn what_an_npz_must_not_be() {
    let two: Vec<Array> = [arrays("x"), arrays("y")].concat();
    let why = refused(&two, replace());
    assert!(why.contains("--name") && why.contains("x, y"), "{why}");
    let wrong = ShapeRequest {
        name: Some("z".into()),
        ..replace()
    };
    assert!(refused(&two, wrong).contains("z_v"));
    let edit = |i: usize, f: &dyn Fn(&mut Array)| {
        let mut all = arrays("x");
        f(&mut all[i]);
        refused(&all, replace())
    };
    let why = edit(3, &|a| a.data = Data::F32(vec![0.0, 1.0, 2.0]));
    assert!(why.contains("x_t") && why.contains("int32"), "{why}");
    let why = edit(0, &|a| a.data = Data::I32(vec![0; 9]));
    assert!(why.contains("x_v") && why.contains("float32"), "{why}");
    let why = edit(1, &|a| a.shape = vec![2, 3]);
    assert!(why.contains("x_uv") && why.contains("[2, 3]"), "{why}");
    let why = edit(0, &|a| a.shape = vec![9]);
    assert!(why.contains("x_v"), "{why}");
    // Weights and the names of their bones go together.
    for (k, say) in [("eye", "eye data"), ("W", "x_bones"), ("bones", "x_W")] {
        let mut all = arrays("x");
        all.push(floats(&format!("x_{k}"), &[3], &[0.0; 3]));
        let why = refused(&all, replace());
        assert!(why.contains(say), "{why}");
    }
    let mut none = arrays("x");
    none.remove(3);
    assert!(refused(&none, replace()).contains("x_t"));
    assert!(refused(&[], replace()).contains("_v"));
    // No rows.
    let mut empty = arrays("x");
    empty[3] = Array {
        name: "x_t".into(),
        shape: vec![0, 3],
        data: Data::I32(vec![]),
    };
    assert!(refused(&empty, replace()).contains("x_t: no rows"));
}

#[test]
fn a_file_that_is_no_npz_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("m.nif");
    std::fs::write(&file, mesh()).unwrap();
    let to = WriteTo {
        out: d.path().join("out"),
        ..WriteTo::default()
    };
    let go = |from: &Path| {
        let req = ShapeRequest {
            from: from.into(),
            ..replace()
        };
        let mut rows = vec![];
        let done = nif_cmd::shape(&file, &req, &Lookup::default(), &to, &mut |r| rows.push(r));
        (done, rows)
    };
    assert!(go(&d.path().join("gone.npz")).0.is_err());
    let text = d.path().join("text.npz");
    std::fs::write(&text, "no zip").unwrap();
    let (done, rows) = go(&text);
    assert_eq!(done.unwrap().exit_code, 1);
    assert!(state(&rows[0]).0 != &SetState::Written);
}

#[test]
fn arrays_that_are_not_taken_are_told() {
    let mut all = arrays("x");
    all.push(floats("x_col", &[3], &[0.0; 3]));
    all.push(floats("x_color", &[3], &[0.0; 3]));
    all.push(floats("x_tex", &[1], &[0.0]));
    // Of another shape, whose name begins the same.
    all.extend(arrays("x_low"));
    let req = ShapeRequest {
        name: Some("x".into()),
        ..replace()
    };
    let (done, row, _) = run(&all, req);
    assert_eq!(done.exit_code, 0, "{row:?}");
    let notes = state(&row).1;
    let told: Vec<_> = notes.iter().filter(|n| n.contains("not used")).collect();
    assert_eq!(told.len(), 1, "{notes:?}");
    assert!(told[0].starts_with("x_col, x_color:"), "{told:?}");
}

#[test]
fn the_npz_is_not_written_over() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("m.nif");
    std::fs::write(&file, mesh()).unwrap();
    let out = d.path().join("out");
    std::fs::create_dir(&out).unwrap();
    // An npz by the name the mesh will have.
    let from = out.join("m.nif");
    let npz = npz::write(&arrays("x")).unwrap();
    std::fs::write(&from, &npz).unwrap();
    let to = WriteTo {
        out,
        overwrite: true,
        ..WriteTo::default()
    };
    let req = ShapeRequest {
        from: from.clone(),
        ..replace()
    };
    let got = nif_cmd::shape(&file, &req, &Lookup::default(), &to, &mut |_| {});
    let e = got.unwrap_err().text;
    assert!(e.contains("--from"), "{e}");
    assert_eq!(std::fs::read(&from).unwrap(), npz);
}

/// The arrays that `export` writes of the skinned fixture's first shape, and the fixture.
fn skinned() -> (Vec<u8>, Vec<Array>, String) {
    let b = include_bytes!("../../nif/tests/fixtures/TestNifFile_Skinned_SE.nif").to_vec();
    let (all, name) = exported(&b);
    (b, all, name)
}

/// The arrays of the first skinned shape of the export of `mesh`, and its name.
fn exported(mesh: &[u8]) -> (Vec<Array>, String) {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("m.nif"), mesh).unwrap();
    let to = WriteTo {
        out: d.path().join("out"),
        ..WriteTo::default()
    };
    let inputs = [d.path().join("m.nif")];
    nif_cmd::export(
        &inputs,
        false,
        &Lookup::default(),
        &to,
        &engine::api::CancelToken::default(),
        &mut |_| {},
    )
    .unwrap();
    let b = std::fs::read(d.path().join("out/m.npz")).unwrap();
    let npz = npz::Npz::open(&b).unwrap();
    let name = npz.names.iter().find_map(|n| n.strip_suffix("_W")).unwrap();
    let name = name.to_string();
    let of = npz
        .names
        .iter()
        .filter(|n| n.starts_with(&format!("{name}_")));
    let all = of
        .map(|n| npz.get(n, npz::MOST).unwrap().unwrap())
        .collect();
    (all, name)
}

fn on(mesh: &[u8], all: &[Array], name: &str) -> (Done, Row, Option<Vec<u8>>) {
    let d = tempfile::tempdir().unwrap();
    let (file, from) = (d.path().join("m.nif"), d.path().join("a.npz"));
    std::fs::write(&file, mesh).unwrap();
    std::fs::write(&from, npz::write(all).unwrap()).unwrap();
    let to = WriteTo {
        out: d.path().join("out"),
        ..WriteTo::default()
    };
    let req = ShapeRequest {
        from,
        name: Some(name.into()),
        replace: Some(name.into()),
        ..ShapeRequest::default()
    };
    let mut rows = vec![];
    let done = nif_cmd::shape(&file, &req, &Lookup::default(), &to, &mut |r| rows.push(r));
    let written = std::fs::read(d.path().join("out/m.nif")).ok();
    (done.unwrap(), rows.pop().unwrap(), written)
}

#[test]
fn an_export_of_a_skinned_shape_goes_back() {
    let (b, all, name) = skinned();
    let (done, row, written) = on(&b, &all, &name);
    let (_, notes) = state(&row);
    assert_eq!(done.exit_code, 0, "{row:?}");
    assert!(!notes.iter().any(|n| n.contains("not used")), "{notes:?}");
    let (again, _) = exported(&written.unwrap());
    for k in ["v", "t", "W", "bones", "skin2bone", "root2skin", "part"] {
        let of = |v: &[Array]| v.iter().find(|a| a.name == format!("{name}_{k}")).cloned();
        assert_eq!(of(&again), of(&all), "{k}");
    }
}

#[test]
fn skin_arrays_that_are_wrong_are_refused_by_name() {
    let (b, all, name) = skinned();
    let refused = |k: &str, f: &dyn Fn(&mut Array)| {
        let mut all = all.clone();
        let want = format!("{name}_{k}");
        match all.iter_mut().find(|a| a.name == want) {
            Some(a) => f(a),
            None => panic!("no {want}"),
        }
        let (done, row, written) = on(&b, &all, &name);
        assert_eq!((done.exit_code, written), (1, None), "{k}");
        match state(&row).0 {
            SetState::Refused(why) => assert!(why.contains(&want), "{k}: {why}"),
            s => panic!("{s:?}"),
        }
    };
    refused("W", &|a| a.shape = vec![a.shape.iter().product()]);
    refused("bones", &|a| {
        a.data = Data::F32(vec![0.0; a.shape[0]]);
    });
    refused("skin2bone", &|a| a.shape = vec![a.shape[0] * 16]);
    refused("root2skin", &|a| a.shape = vec![2, 8]);
    refused("part", &|a| {
        a.data = Data::F32(vec![0.0; a.shape[0]]);
    });
}

#[test]
fn skin_arrays_beside_a_static_shape_are_told() {
    let mut all = arrays("x");
    for k in ["part", "root2skin", "skin2bone"] {
        all.push(floats(&format!("x_{k}"), &[1], &[0.0]));
    }
    let (done, row, _) = run(&all, replace());
    assert_eq!(done.exit_code, 0, "{row:?}");
    let notes = state(&row).1;
    let told = notes.iter().find(|n| n.contains("not used")).unwrap();
    for k in ["x_part", "x_root2skin", "x_skin2bone"] {
        assert!(told.contains(k), "{told}");
    }
}
