//! `check`'s bones against the skeleton of the mesh's behaviour graph (Note OW).
#[path = "../../nif/tests/builder/mod.rs"]
mod builder;
use builder::hkx::{Pack, REST};
use builder::{scenes, Nif, W};
use engine::api::CancelToken;
use sdc_gui::nif_cmd::rows::{Finding, Row};
use sdc_gui::nif_cmd::{check, Lookup};
use std::path::{Path, PathBuf};

const PROJECT: &str = "Weapons\\BowProject.hkx";

/// A root that names `project`, and the nodes `nodes` with the number of the node above each; -1 for the root.
fn mesh(project: &str, nodes: &[(&str, i32)]) -> Vec<u8> {
    let mut n = Nif::new(100);
    let root = n.string("Root");
    let names: Vec<i32> = nodes.iter().map(|x| n.string(x.0)).collect();
    let (bged, path) = (n.string("BGED"), n.string(project));
    let below = |p: i32| -> Vec<i32> {
        let of = nodes.iter().enumerate().filter(|x| x.1 .1 == p);
        of.map(|x| x.0 as i32 + 1).collect()
    };
    let extra = nodes.len() as i32 + 1;
    n.block("NiNode", scenes::node(root, &[extra], &below(-1)));
    for (i, name) in names.into_iter().enumerate() {
        n.block("NiNode", scenes::node(name, &[], &below(i as i32)));
    }
    let data = W::default().i32(bged).i32(path).u8(0).0;
    n.block("BSBehaviorGraphExtraData", data);
    n.bytes()
}

const NESTED: [(&str, i32); 3] = [("Bow_Base", -1), ("Bow_Mid", 0), ("Bow_Tip", 1)];
const FLAT: [(&str, i32); 3] = [("Bow_Base", -1), ("Bow_Mid", -1), ("Bow_Tip", -1)];

/// Each bone below the one before it.
fn skeleton_of(bones: &[&str]) -> Vec<u8> {
    let bones: Vec<_> = bones
        .iter()
        .enumerate()
        .map(|(i, b)| (*b, i as i16 - 1, REST))
        .collect();
    let mut p = Pack::default();
    p.skeleton("Bow", &bones);
    p.bytes()
}

fn project_of(character: &str) -> Vec<u8> {
    let mut p = Pack::default();
    p.project(&[character]);
    p.bytes()
}

fn character_of(rig: &str) -> Vec<u8> {
    let mut p = Pack::default();
    p.character(rig);
    p.bytes()
}

fn put(dir: &Path, rel: &str, b: &[u8]) -> PathBuf {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b).unwrap();
    p
}

const SKELETON: &str = "meshes/weapons/character assets/skeleton.hkx";

/// A data folder with the project of a bow, whose skeleton has `bones` in a chain.
fn data(bones: &[&str]) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let p = |rel: &str, b: &[u8]| put(d.path(), rel, b);
    p(
        "meshes/weapons/bowproject.hkx",
        &project_of("Characters\\Bow.hkx"),
    );
    p(
        "meshes/weapons/characters/bow.hkx",
        &character_of("Character Assets\\skeleton.HKT"),
    );
    p(SKELETON, &skeleton_of(bones));
    d
}

const CHAIN: [&str; 3] = ["Bow_Base", "Bow_Mid", "Bow_Tip"];

/// The findings and notes of the one mesh.
fn said(nif: &Path, lookup: &Lookup) -> (Vec<Finding>, Vec<String>) {
    let mut rows = vec![];
    let cancel = CancelToken::default();
    let done = check(&[nif.to_path_buf()], false, lookup, &cancel, &mut |r| {
        rows.push(r)
    });
    assert_eq!(done.unwrap().exit_code, 0, "{rows:?}");
    let Some(Row::Check {
        findings, notes, ..
    }) = rows.pop()
    else {
        panic!("{rows:?}");
    };
    (findings, notes)
}

/// `b` as a mesh of the data folder `d`.
fn in_data(d: &Path, b: &[u8]) -> (Vec<Finding>, Vec<String>) {
    said(&put(d, "meshes/weapons/bow.nif", b), &Lookup::default())
}

fn nothing(got: (Vec<Finding>, Vec<String>)) {
    assert_eq!(got, (vec![], vec![]));
}

#[test]
fn a_flat_bow_warns_and_a_nested_one_does_not() {
    let d = data(&CHAIN);
    nothing(in_data(d.path(), &mesh(PROJECT, &NESTED)));
    let (f, notes) = in_data(d.path(), &mesh(PROJECT, &FLAT));
    assert_eq!(notes, Vec::<String>::new());
    let blocks: Vec<_> = f.iter().map(|f| (f.error, f.block)).collect();
    assert_eq!(blocks, [(false, Some(2)), (false, Some(3))]);
    assert_eq!(
        f[0].text,
        "bone \"Bow_Mid\" is below no bone here and below \"Bow_Base\" in skeleton.hkx: in game its part doesn't \
         follow \"Bow_Base\""
    );
}

#[test]
fn many_bones_make_one_finding() {
    let chain = ["B0", "B1", "B2", "B3", "B4"];
    let d = data(&chain);
    let flat = chain.map(|b| (b, -1));
    let (f, _) = in_data(d.path(), &mesh(PROJECT, &flat));
    let [f] = f.as_slice() else { panic!("{f:?}") };
    assert_eq!(f.block, Some(2));
    assert!(
        f.text.starts_with("4 bones ") && f.text.ends_with("B1, B2, B3, B4"),
        "{}",
        f.text
    );
}

#[test]
fn nodes_that_one_side_lacks_are_passed_over() {
    let d = data(&CHAIN);
    let between = [
        ("Bow_Base", -1),
        ("Extra", 0),
        ("Bow_Mid", 1),
        ("Bow_Tip", 2),
    ];
    nothing(in_data(d.path(), &mesh(PROJECT, &between)));
    nothing(in_data(
        d.path(),
        &mesh(PROJECT, &[("Bow_Base", -1), ("Bow_Tip", 0)]),
    ));
    // Below Bow_Mid too, which the skeleton has the other way round.
    let turned = [("Bow_Base", -1), ("Bow_Tip", 0), ("Bow_Mid", 1)];
    let (f, _) = in_data(d.path(), &mesh(PROJECT, &turned));
    assert!(
        f.iter()
            .any(|f| f.text.ends_with("doesn't follow \"Bow_Mid\"")),
        "{f:?}"
    );
}

#[test]
fn names_are_compared_without_case() {
    let d = data(&CHAIN);
    let nested = [("BOW_BASE", -1), ("bow_mid", 0), ("Bow_TIP", 1)];
    nothing(in_data(d.path(), &mesh(PROJECT, &nested)));
    let flat = [("BOW_BASE", -1), ("bow_mid", -1)];
    assert_eq!(in_data(d.path(), &mesh(PROJECT, &flat)).0.len(), 1);
}

#[test]
fn what_is_not_animated_by_a_skeleton_is_left_alone() {
    let d = data(&CHAIN);
    // No files are needed to know that.
    nothing(in_data(d.path(), &mesh("AuxBones\\Tail\\Tail.hkx", &FLAT)));
    // One node can't be below the wrong one.
    nothing(in_data(
        d.path(),
        &mesh("Gone\\Gone.hkx", &[] as &[(&str, i32)]),
    ));
    let one = data(&["Bow_Base"]);
    nothing(in_data(one.path(), &mesh(PROJECT, &FLAT)));
}

#[test]
fn a_skeleton_that_is_not_found_or_does_not_read_is_a_note() {
    let note = |d: &Path, project: &str| {
        let (f, notes) = in_data(d, &mesh(project, &FLAT));
        assert!(f.is_empty(), "{f:?}");
        let [note] = notes.as_slice() else {
            panic!("{notes:?}")
        };
        assert!(
            note.starts_with("the bones weren't checked: ") && note.contains("--mo2"),
            "{note}"
        );
        note.clone()
    };
    let d = data(&CHAIN);
    let gone = note(d.path(), "Gone\\Gone.hkx");
    assert!(
        gone.contains("meshes\\Gone\\Gone.hkx isn't found"),
        "{gone}"
    );
    put(d.path(), SKELETON, b"not havok");
    let bad = note(d.path(), PROJECT);
    assert!(
        bad.contains("skeleton.hkx") && bad.contains("not a Havok file"),
        "{bad}"
    );
    put(
        d.path(),
        "meshes/weapons/characters/bow.hkx",
        &character_of("..\\..\\..\\skeleton.hkx"),
    );
    let out = note(d.path(), PROJECT);
    assert!(out.contains("leads out of the Data folder"), "{out}");
}

#[test]
fn the_mesh_s_own_folder_comes_first_and_then_data() {
    let (d, other) = (data(&CHAIN), tempfile::tempdir().unwrap());
    let lookup = Lookup {
        data: vec![d.path().to_path_buf()],
        ..Lookup::default()
    };
    let loose = put(other.path(), "a.nif", &mesh(PROJECT, &FLAT));
    assert_eq!(said(&loose, &lookup).0.len(), 2);
    // The other folder's skeleton has no chain that the mesh could miss.
    let own = data(&["Bow_Base"]);
    let nif = put(own.path(), "meshes/a.nif", &mesh(PROJECT, &FLAT));
    nothing(said(&nif, &lookup));
}

#[test]
fn a_ring_of_nodes_ends() {
    let d = data(&CHAIN);
    let mut n = Nif::new(100);
    let names = ["Bow_Base", "Bow_Mid"].map(|s| n.string(s));
    let (bged, path) = (n.string("BGED"), n.string(PROJECT));
    n.block("NiNode", scenes::node(names[0], &[2], &[1]));
    n.block("NiNode", scenes::node(names[1], &[], &[0]));
    n.block(
        "BSBehaviorGraphExtraData",
        W::default().i32(bged).i32(path).u8(0).0,
    );
    let p = put(d.path(), "meshes/ring.nif", &n.bytes());
    let mut rows = vec![];
    let cancel = CancelToken::default();
    check(&[p], false, &Lookup::default(), &cancel, &mut |r| {
        rows.push(r)
    })
    .unwrap();
    assert!(matches!(rows.as_slice(), [Row::Check { .. }]), "{rows:?}");
}
