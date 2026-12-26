//! `collision` as a command (Note KW).
use nif::collision::{read, Kind};
use nif::header::Header;
use sdc_gui::nif_cmd::npz::{self, Array, Data, Npz};
use sdc_gui::nif_cmd::rows::{Done, Row, SetState, Usage};
use sdc_gui::nif_cmd::{collision, export, CollisionRequest, Lookup, WriteTo};
use std::path::{Path, PathBuf};

const WOOD: u32 = 500_811_281;
const CLOTH: u32 = 3_839_073_443;

fn to(out: &Path) -> WriteTo {
    WriteTo {
        out: out.to_path_buf(),
        overwrite: true,
        dry_run: false,
        allow_errors: false,
    }
}

/// The fixture: "cylinder_1" (9) and "cylinder_2" (12) below "Furniture" (3), which has a static mesh, and "Constraint"
/// (15), whose body has a constraint.
fn bench(dir: &Path) -> PathBuf {
    let from = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../nif/tests/fixtures/TestNifFile_Furniture_Col_SE.nif"
    );
    let p = dir.join("bench.nif");
    std::fs::copy(from, &p).unwrap();
    p
}

fn ask(node: &str, u: &str, shapes: &[(&str, &str)], materials: &[&str]) -> CollisionRequest {
    let two = |s: &(&str, &str)| (s.0.to_string(), s.1.to_string());
    CollisionRequest {
        node: node.into(),
        for_use: u.into(),
        shapes: shapes.iter().map(two).collect(),
        materials: materials.iter().map(|m| m.to_string()).collect(),
        ..CollisionRequest::default()
    }
}

struct Made {
    done: Done,
    state: SetState,
    notes: Vec<String>,
    bytes: Vec<u8>,
}

fn run(file: &Path, req: &CollisionRequest) -> Made {
    let out = tempfile::tempdir().unwrap();
    let mut rows = vec![];
    let done = collision(file, req, &Lookup::default(), &to(out.path()), &mut |r| {
        rows.push(r)
    });
    let Ok([Row::Blocks { state, notes, .. }]) = rows.first_chunk::<1>().ok_or("no row") else {
        panic!("{rows:?}")
    };
    let bytes = std::fs::read(out.path().join(file.file_name().unwrap())).unwrap_or_default();
    Made {
        done: done.unwrap(),
        state: state.clone(),
        notes: notes.clone(),
        bytes,
    }
}

fn refused(file: &Path, req: &CollisionRequest) -> String {
    let m = run(file, req);
    assert!(m.bytes.is_empty() && m.done.exit_code == 1);
    match m.state {
        SetState::Refused(why) => why,
        s => panic!("{s:?}"),
    }
}

/// The name, material and corner count of every shape on `node`.
fn solids(b: &[u8], node: u32) -> Vec<(&'static str, u32)> {
    let all = read(&Header::parse(b).unwrap(), b);
    let body = all.iter().find(|x| x.node == node).unwrap();
    body.solids.iter().map(|s| (s.name, s.material)).collect()
}

#[test]
fn shapes_go_around_what_is_named() {
    let d = tempfile::tempdir().unwrap();
    let b = bench(d.path());
    let m = run(&b, &ask("", "clutter", &[("box", "cylinder_1")], &["wood"]));
    assert_eq!((m.state, m.done.exit_code), (SetState::Written, 0));
    assert_eq!(solids(&m.bytes, 0), [("box", WOOD)]);
    assert!(
        m.notes[0].starts_with("cylinder_1: a box of 20.0 x 20.0 x 20.0"),
        "{:?}",
        m.notes
    );
    assert!(m.notes.contains(&"mass 10".into()), "{:?}", m.notes);
    // Around each, one of them of cloth; by number too.
    let materials = ["SKY_HAV_MAT_WOOD", "#12=Cloth"];
    let m = run(&b, &ask("#0", "static", &[("hull", "all")], &materials));
    assert_eq!(solids(&m.bytes, 0), [("hull", WOOD), ("hull", CLOTH)]);
    let two = [("capsule", "#9"), ("sphere", "cylinder_2")];
    let m = run(&b, &ask("", "static", &two, &["17"]));
    assert_eq!(solids(&m.bytes, 0), [("capsule", 17), ("sphere", 17)]);
    let mut req = ask("", "weapon", &[("hull", "cylinder_1")], &["WOOD"]);
    (req.corners, req.mass) = (Some(12), Some(3.5));
    let m = run(&b, &req);
    assert!(m.notes[0].contains("12 corners") && m.notes[0].contains("sticks out"));
    assert!(m.notes.contains(&"mass 3.5".into()));
}

#[test]
fn what_is_there_is_replaced_or_gets_another_use() {
    let d = tempfile::tempdir().unwrap();
    let b = bench(d.path());
    let hull = [("hull", "cylinder_1")];
    let mut req = ask("Furniture", "static", &hull, &["WOOD"]);
    assert!(refused(&b, &req).contains("has collision already"));
    req.replace = true;
    let first = run(&b, &req);
    assert_eq!(solids(&first.bytes, 3), [("hull", WOOD)]);
    // The old one has two materials, so none can be taken from it; the new one has one.
    req.materials.clear();
    assert!(refused(&b, &req).contains("give it a material"));
    let again = d.path().join("again.nif");
    std::fs::write(&again, &first.bytes).unwrap();
    req.shapes[0].0 = "box".into();
    assert_eq!(solids(&run(&again, &req).bytes, 3), [("box", WOOD)]);

    let m = run(&b, &ask("Furniture", "animated", &[], &[]));
    let body = &read(&Header::parse(&m.bytes).unwrap(), &m.bytes)[0];
    assert_eq!((body.kind, body.layer), (Kind::Animated, 2));
    assert!(
        m.notes.contains(&"motion 5 is 4 now".into()),
        "{:?}",
        m.notes
    );
    let m = run(&b, &ask("Furniture", "static", &[], &[]));
    assert_eq!((m.state, m.done.exit_code), (SetState::Unchanged, 0));
    assert!(refused(&b, &ask("", "static", &[], &[])).contains("no collision yet"));
}

#[test]
fn what_does_not_fit_the_file_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let b = bench(d.path());
    let e = refused(&b, &ask("", "static", &[("box", "lid")], &["WOOD"]));
    assert_eq!(
        e,
        "there is no shape lid; the node has cylinder_1, cylinder_2"
    );
    // By its number and by its name.
    let e = refused(
        &b,
        &ask(
            "",
            "static",
            &[("box", "#9")],
            &["#9=ICE", "cylinder_1=WOOD"],
        ),
    );
    assert_eq!(e, "cylinder_1: two materials for the same shape");
    let e = refused(
        &b,
        &ask("Constraint", "static", &[("box", "all")], &["WOOD"]),
    );
    assert!(e.contains("no shape to go around"), "{e}");
    let e = refused(&b, &ask("Lid", "static", &[("box", "all")], &["WOOD"]));
    assert!(e.contains("no node Lid"), "{e}");
    let e = refused(
        &b,
        &ask("", "static", &[("box", "#9")], &["WOOD", "#12=ICE"]),
    );
    assert!(e.contains("cylinder_2: a material for a shape"), "{e}");
    let e = refused(&b, &ask("", "static", &[("box", "all")], &["#12=ICE"]));
    assert!(e.starts_with("cylinder_1: give it a material"), "{e}");
    let six = [("box", "all"), ("hull", "all"), ("capsule", "all")];
    let m = run(&b, &ask("", "static", &six, &["WOOD"]));
    assert_eq!((m.state, solids(&m.bytes, 0).len()), (SetState::Written, 6));
    assert!(
        m.notes.iter().any(|n| n.starts_with("proven: ")),
        "{:?}",
        m.notes
    );
    let e = refused(&b, &ask("", "static", &[("box", "all"); 128], &["WOOD"]));
    assert!(e.starts_with("256 shapes are more than"), "{e}");
    let mut req = ask("Constraint", "static", &[("box", "all")], &["WOOD"]);
    req.replace = true;
    assert!(refused(&b, &req).contains("no shape to go around"));
}

#[test]
fn a_mesh_is_made_of_the_triangles_themselves() {
    let d = tempfile::tempdir().unwrap();
    let b = bench(d.path());
    // One of them named twice counts once.
    let all = [("mesh", "all"), ("mesh", "cylinder_1")];
    let m = run(&b, &ask("", "static", &all, &["WOOD", "#12=Cloth"]));
    assert_eq!(
        (&m.state, m.done.exit_code),
        (&SetState::Written, 0),
        "{:?}",
        m.notes
    );
    assert_eq!(solids(&m.bytes, 0), [("mesh", WOOD), ("mesh", CLOTH)]);
    let has = |m: &Made, t: &str| assert!(m.notes.iter().any(|n| n.contains(t)), "{:?}", m.notes);
    has(&m, "cylinder_1, cylinder_2: a mesh of ");
    has(&m, "proven: ");
    let e = refused(&b, &ask("", "clutter", &all, &["WOOD"]));
    assert!(e.contains("can't be moved by physics"), "{e}");

    // The same from an export, and without its triangles.
    let out = d.path().join("npz");
    let cancel = engine::api::CancelToken::default();
    let none = Lookup::default();
    export(
        std::slice::from_ref(&b),
        false,
        &none,
        &to(&out),
        &cancel,
        &mut |_| (),
    )
    .unwrap();
    let mut req = ask("", "static", &all, &["WOOD", "cylinder_2=Cloth"]);
    req.from = Some(out.join("bench.npz"));
    let n = run(&b, &req);
    assert_eq!(n.state, SetState::Written, "{:?}", n.notes);
    let triangles = |b: &[u8]| {
        let all = read(&Header::parse(b).unwrap(), b);
        let body = all.into_iter().find(|x| x.node == 0).unwrap();
        body.solids
    };
    assert_eq!(triangles(&n.bytes), triangles(&m.bytes));
    let only = d.path().join("only.npz");
    let v = floats(
        "a_v",
        &[3, 3],
        vec![0.0, 0.0, 0.0, 9.0, 0.0, 0.0, 0.0, 9.0, 0.0],
    );
    std::fs::write(&only, npz::write(&[v]).unwrap()).unwrap();
    req.shapes = vec![("mesh".into(), "a".into())];
    (req.materials, req.from) = (vec!["WOOD".into()], Some(only));
    assert_eq!(
        refused(&b, &req),
        "the npz: a_t isn't an int array of n x 3"
    );
}

#[test]
fn what_can_not_start_is_a_usage_error() {
    let d = tempfile::tempdir().unwrap();
    let b = bench(d.path());
    let usage = |f: &dyn Fn(&mut CollisionRequest)| -> String {
        let mut req = ask("", "clutter", &[("hull", "all")], &["WOOD"]);
        f(&mut req);
        let none = Lookup::default();
        let r: Result<Done, Usage> =
            collision(&b, &req, &none, &to(d.path()), &mut |r| panic!("{r:?}"));
        r.unwrap_err().text
    };
    assert!(usage(&|r| r.for_use = "door".into()).contains("static, clutter, weapon, animated"));
    assert!(usage(&|r| r.shapes[0].0 = "cone".into()).contains("box, sphere, capsule, hull, mesh"));
    let beside = |r: &mut CollisionRequest| r.shapes.push(("mesh".into(), "all".into()));
    assert!(usage(&beside).contains("stands alone"));
    assert!(usage(&|r| r.shapes[0].1.clear()).contains("goes around"));
    for n in [3, 256] {
        assert!(usage(&|r| r.corners = Some(n)).contains("4 to 255"));
    }
    let boxes = |r: &mut CollisionRequest| {
        r.shapes[0].0 = "box".into();
        r.corners = Some(12);
    };
    assert!(usage(&boxes).contains("for a hull"));
    assert!(usage(&|r| r.materials.clear()).contains("give a material"));
    assert!(usage(&|r| r.materials[0] = "WOODEN".into()).contains("STONE, WOOD"));
    assert!(usage(&|r| r.materials.push("ICE".into())).contains("two materials"));
    let twice = ["#9=ICE", "#9=WOOD"].map(String::from);
    assert!(usage(&|r| r.materials.extend(twice.clone())).contains("two materials"));
    for u in ["static", "animated"] {
        let heavy = |r: &mut CollisionRequest| (r.for_use, r.mass) = (u.into(), Some(1.0));
        assert!(usage(&heavy).contains("clutter and weapon"));
    }
    for m in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert!(usage(&|r| r.mass = Some(m)).contains("more than 0"));
    }
    // Without a shape there is nothing these could be for.
    assert!(usage(&|r| r.shapes.clear()).contains("name a shape"));
    let bare = |r: &mut CollisionRequest| {
        r.shapes.clear();
        r.materials.clear();
        r.replace = true;
    };
    assert!(usage(&bare).contains("name a shape"));
    assert!(usage(&|r| r.from = Some(d.path().join("no.npz"))).contains("no.npz"));
}

fn floats(name: &str, shape: &[usize], v: Vec<f32>) -> Array {
    Array {
        name: name.into(),
        shape: shape.to_vec(),
        data: Data::F32(v),
    }
}

#[test]
fn shapes_can_come_from_an_npz() {
    let d = tempfile::tempdir().unwrap();
    let b = bench(d.path());
    let out = d.path().join("npz");
    let cancel = engine::api::CancelToken::default();
    let files = [b.clone()];
    export(
        &files,
        false,
        &Lookup::default(),
        &to(&out),
        &cancel,
        &mut |_| (),
    )
    .unwrap();
    let mut req = ask(
        "",
        "clutter",
        &[("hull", "all"), ("box", "cylinder_2")],
        &["WOOD"],
    );
    let own = run(&b, &req);
    req.from = Some(out.join("bench.npz"));
    let same = run(&b, &req);
    assert!(
        own.bytes == same.bytes && own.notes == same.notes,
        "{:?}",
        same.notes
    );

    // Points of one's own; without a place they are in the space of the node, here at y 85.12416.
    let z = d.path().join("own.npz");
    let corners = |half: f32| {
        let at = |i: usize| [0, 1, 2].map(|a| if i >> a & 1 == 1 { half } else { -half });
        (0..8).flat_map(at).collect::<Vec<f32>>()
    };
    let put = |arrays: &[Array], node: &str| {
        std::fs::write(&z, npz::write(arrays).unwrap()).unwrap();
        let mut req = ask(node, "static", &[("box", "all")], &["WOOD"]);
        (req.from, req.replace) = (Some(z.clone()), true);
        req
    };
    let v = |half| floats("Lid_v", &[8, 3], corners(half));
    let m = run(&b, &put(&[v(20.0)], "Furniture"));
    assert_eq!(m.notes.len(), 1, "{:?}", m.notes);
    let top = |b: &[u8]| {
        let all = read(&Header::parse(b).unwrap(), b);
        let body = all.into_iter().find(|x| x.node == 3).unwrap();
        let y = body.solids.iter().flat_map(|s| &s.triangles).flatten();
        y.map(|p| p[1]).fold(f32::MIN, f32::max)
    };
    assert!((top(&m.bytes) - 20.0).abs() < 0.01, "{}", top(&m.bytes));
    // In the world with one, which is 85.12416 further down there.
    let mut world = vec![0.0; 16];
    for i in [0, 5, 10, 15] {
        world[i] = 1.0;
    }
    world[7] = 85.12416;
    let m = run(
        &b,
        &put(&[v(20.0), floats("Lid_world", &[4, 4], world)], "Furniture"),
    );
    assert!((top(&m.bytes) - 20.0).abs() < 0.01, "{}", top(&m.bytes));
    // Metres in place of game units.
    let m = run(&b, &put(&[v(0.3)], "Furniture"));
    assert!(
        m.notes.last().unwrap().contains("scale and place"),
        "{:?}",
        m.notes
    );

    let bones = Array {
        name: "Lid_bones".into(),
        shape: vec![1],
        data: Data::Text(vec!["Spine".into()]),
    };
    let e = refused(&b, &put(&[v(20.0), bones], "Furniture"));
    assert!(e.contains("Lid is skinned"), "{e}");
    let flat = floats("Lid_v", &[12, 2], corners(1.0));
    let e = refused(&b, &put(&[flat], "Furniture"));
    assert!(e.contains("n x 3"), "{e}");
    let wrong = floats("Lid_world", &[2, 8], vec![0.0; 16]);
    let e = refused(&b, &put(&[v(20.0), wrong], "Furniture"));
    assert!(e.contains("4 x 4"), "{e}");
    let mut req = put(&[v(20.0)], "Furniture");
    req.shapes[0].1 = "cylinder_1".into();
    assert_eq!(
        refused(&b, &req),
        "there is no shape cylinder_1; the npz has Lid"
    );
    std::fs::write(&z, b"no zip").unwrap();
    assert!(refused(&b, &req).contains("npz"));
    let whole = std::fs::read(out.join("bench.npz")).unwrap();
    assert!(Npz::open(&whole)
        .unwrap()
        .names
        .contains(&"cylinder_1_v".into()));
}
