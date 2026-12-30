//! `check`'s bones against the skeleton of the mesh's behaviour graph (Note OW).
#[path = "../../nif/tests/builder/mod.rs"]
mod builder;
#[path = "../../modscan/tests/common/mod.rs"]
mod common;
use builder::hkx::{Pack, REST};
use builder::{scenes, Nif, W};
use engine::api::CancelToken;
use sdc_gui::nif_cmd::rows::{Finding, Row, SetState};
use sdc_gui::nif_cmd::{check, move_blocks, Lookup, MoveRequest, WriteTo};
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
fn a_project_named_from_the_data_folder_s_parent_is_read() {
    let d = data(&CHAIN);
    let project = format!("Data\\Meshes\\{PROJECT}");
    let (f, notes) = in_data(d.path(), &mesh(&project, &FLAT));
    assert_eq!((f.len(), notes), (2, Vec::<String>::new()));
}

/// Every bone below the first, and a mesh that has them in a chain: all but the second differ, and none is lost.
#[test]
fn many_bones_that_still_follow_are_not_said_to_be_loose() {
    let names = ["B0", "B1", "B2", "B3", "B4", "B5"];
    let d = data(&names);
    let star: Vec<_> = names.iter().map(|b| (*b, 0i16, REST)).collect();
    let mut p = Pack::default();
    let mut bones = star;
    bones[0].1 = -1;
    p.skeleton("Star", &bones);
    put(d.path(), SKELETON, &p.bytes());
    let chain: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(i, b)| (*b, i as i32 - 1))
        .collect();
    let (f, _) = in_data(d.path(), &mesh(PROJECT, &chain));
    let [f] = f.as_slice() else { panic!("{f:?}") };
    assert!(
        f.text.starts_with("4 bones ") && f.text.contains("move differently"),
        "{}",
        f.text
    );
    assert!(!f.text.contains("follow"), "{}", f.text);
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
    // --mo2 helps with a file that isn't there, not with one that is.
    let note = |d: &Path, project: &str, missing: bool| {
        let (f, notes) = in_data(d, &mesh(project, &FLAT));
        assert!(f.is_empty(), "{f:?}");
        let [note] = notes.as_slice() else {
            panic!("{notes:?}")
        };
        assert!(
            note.starts_with("the bones weren't checked: ") && note.contains("--mo2") == missing,
            "{note}"
        );
        note.clone()
    };
    let d = data(&CHAIN);
    let gone = note(d.path(), "Gone\\Gone.hkx", true);
    assert!(
        gone.contains("meshes\\gone\\gone.hkx isn't found"),
        "{gone}"
    );
    put(d.path(), SKELETON, b"not havok");
    let bad = note(d.path(), PROJECT, false);
    assert!(
        bad.contains("skeleton.hkx") && bad.contains("not a Havok file"),
        "{bad}"
    );
    put(
        d.path(),
        "meshes/weapons/characters/bow.hkx",
        &character_of("..\\..\\..\\skeleton.hkx"),
    );
    let out = note(d.path(), PROJECT, false);
    assert!(out.contains("leads out of the Data folder"), "{out}");
}

/// As in the game, what the named folders have wins; the mesh's own folder serves a mod that isn't switched on.
#[test]
fn what_data_names_wins_and_the_own_folder_comes_after() {
    let data_is = |d: &Path| Lookup {
        data: vec![d.to_path_buf()],
        ..Lookup::default()
    };
    let (d, own) = (data(&CHAIN), data(&["Bow_Base"]));
    let other = tempfile::tempdir().unwrap();
    let loose = put(other.path(), "a.nif", &mesh(PROJECT, &FLAT));
    assert_eq!(said(&loose, &data_is(d.path())).0.len(), 2);
    let nif = put(own.path(), "meshes/a.nif", &mesh(PROJECT, &FLAT));
    assert_eq!(said(&nif, &data_is(d.path())).0.len(), 2);
    let nif = put(d.path(), "meshes/a.nif", &mesh(PROJECT, &FLAT));
    assert_eq!(said(&nif, &data_is(other.path())).0.len(), 2);
}

/// The project and character of one folder, the skeleton of another.
#[test]
fn each_of_the_three_files_is_looked_up_on_its_own() {
    let (a, b) = (data(&CHAIN), tempfile::tempdir().unwrap());
    let skeleton = std::fs::read(a.path().join(SKELETON)).unwrap();
    std::fs::remove_file(a.path().join(SKELETON)).unwrap();
    put(b.path(), SKELETON, &skeleton);
    let other = tempfile::tempdir().unwrap();
    let nif = put(other.path(), "a.nif", &mesh(PROJECT, &FLAT));
    let lookup = Lookup {
        data: vec![a.path().to_path_buf(), b.path().to_path_buf()],
        ..Lookup::default()
    };
    assert_eq!(said(&nif, &lookup).0.len(), 2);
}

/// One run: the skeleton of one data folder is not that of the next, and each row says what it lacked.
#[test]
fn each_data_folder_has_its_own_skeleton() {
    let (chain, one) = (data(&CHAIN), data(&["Bow_Base"]));
    let (none, damaged) = (tempfile::tempdir().unwrap(), data(&CHAIN));
    put(damaged.path(), SKELETON, b"not havok");
    let at = |d: &Path| put(d, "meshes/a.nif", &mesh(PROJECT, &FLAT));
    let inputs = [chain.path(), one.path(), none.path(), damaged.path()].map(at);
    let mut rows = vec![];
    let cancel = CancelToken::default();
    check(&inputs, false, &Lookup::default(), &cancel, &mut |r| {
        rows.push(r)
    })
    .unwrap();
    let got: Vec<_> = rows
        .iter()
        .map(|r| {
            let Row::Check {
                findings,
                notes,
                unfound,
                ..
            } = r
            else {
                panic!("{r:?}")
            };
            (findings.len(), notes.len(), *unfound)
        })
        .collect();
    assert_eq!(
        got,
        [(2, 0, false), (0, 0, false), (0, 1, true), (0, 1, false)]
    );
}

/// As in the game: the mesh, project and character of one mod, the skeleton of a mod above it.
#[test]
fn a_load_order_gives_the_skeleton_that_wins() {
    let mo2 = common::instance_fixture("+B\n+A\n");
    let mods = mo2.path().join("mods");
    let (low, high) = (data(&["Bow_Base"]), data(&CHAIN));
    for rel in [
        "meshes/weapons/bowproject.hkx",
        "meshes/weapons/characters/bow.hkx",
        SKELETON,
    ] {
        put(
            &mods.join("A"),
            rel,
            &std::fs::read(low.path().join(rel)).unwrap(),
        );
    }
    let own = put(
        &mods.join("A"),
        "meshes/weapons/bow.nif",
        &mesh(PROJECT, &FLAT),
    );
    let skeleton = std::fs::read(high.path().join(SKELETON)).unwrap();
    put(&mods.join("B"), SKELETON, &skeleton);
    let lookup = Lookup {
        mo2: Some(mo2.path().to_path_buf()),
        ..Lookup::default()
    };
    assert_eq!(said(&own, &lookup).0.len(), 2);
    let by_game_path = Path::new("meshes\\weapons\\bow.nif");
    assert_eq!(said(by_game_path, &lookup).0.len(), 2);
}

#[test]
fn a_mesh_in_an_archive_is_checked_with_the_archive_s_files() {
    let d = tempfile::tempdir().unwrap();
    let bow = mesh(PROJECT, &FLAT);
    let project = project_of("Characters\\Bow.hkx");
    let character = character_of("Character Assets\\skeleton.hkx");
    let skeleton = skeleton_of(&CHAIN);
    let bsa = common::bsa(&[
        ("meshes\\weapons", "bow.nif", &bow),
        ("meshes\\weapons", "bowproject.hkx", &project),
        ("meshes\\weapons\\characters", "bow.hkx", &character),
        (
            "meshes\\weapons\\character assets",
            "skeleton.hkx",
            &skeleton,
        ),
    ]);
    let archive = put(d.path(), "Mod.bsa", &bsa);
    let (f, notes) = said(
        &archive.join("meshes\\weapons\\bow.nif"),
        &Lookup::default(),
    );
    assert_eq!((f.len(), notes), (2, Vec::<String>::new()));
}

/// A ring longer than the way the graph reader looks back stays in the graph: the walk up has to end by itself.
#[test]
fn a_ring_of_nodes_ends() {
    const RING: i32 = 300;
    let d = data(&CHAIN);
    let mut n = Nif::new(100);
    let root = n.string("Root");
    let [base, mid] = ["Bow_Base", "Bow_Mid"].map(|s| n.string(s));
    let filler: Vec<i32> = (0..RING).map(|i| n.string(&format!("F{i}"))).collect();
    let (bged, path) = (n.string("BGED"), n.string(PROJECT));
    // 0 the root, 1 Bow_Base below it, 2 Bow_Mid in the ring, which is 3 and up.
    let extra = 3 + RING;
    n.block("NiNode", scenes::node(root, &[extra], &[1]));
    n.block("NiNode", scenes::node(base, &[], &[]));
    n.block("NiNode", scenes::node(mid, &[], &[]));
    for (i, name) in filler.into_iter().enumerate() {
        let i = i as i32;
        let next = 3 + (i + 1) % RING;
        let kids: &[i32] = if i == 0 { &[next, 2] } else { &[next] };
        n.block("NiNode", scenes::node(name, &[], kids));
    }
    let data = W::default().i32(bged).i32(path).u8(0).0;
    n.block("BSBehaviorGraphExtraData", data);
    let b = n.bytes();
    let h = nif::header::Header::parse(&b).unwrap();
    let g = nif::graph::read_graph(&h, &b);
    let last = (2 + RING) as u32;
    assert_eq!(g.parent.get(&3), Some(&last), "premise: the ring stands");
    let (f, _) = in_data(d.path(), &b);
    let [f] = f.as_slice() else { panic!("{f:?}") };
    assert_eq!(f.block, Some(2));
}

/// One command gives the flat bow the skeleton's tree, and then `check` has nothing to say.
#[test]
fn a_flat_bow_is_moved_into_the_skeleton_s_tree() {
    let d = data(&CHAIN);
    let flat = put(d.path(), "meshes/weapons/bow.nif", &mesh(PROJECT, &FLAT));
    let (f, _) = said(&flat, &Lookup::default());
    assert!(f.iter().all(|f| f
        .fix
        .as_deref()
        .is_some_and(|x| x.contains("--as-skeleton") && x.contains("--mo2"))));
    let out = d.path().join("out");
    let fix = |file: &Path| {
        let req = MoveRequest {
            as_skeleton: true,
            ..MoveRequest::default()
        };
        let to = WriteTo {
            out: out.clone(),
            overwrite: true,
            ..WriteTo::default()
        };
        let mut rows = vec![];
        move_blocks(file, &req, &Lookup::default(), &to, &mut |r| rows.push(r)).unwrap();
        let Some(Row::Blocks { state, notes, .. }) = rows.pop() else {
            panic!("{rows:?}");
        };
        (state, notes)
    };
    let (state, notes) = fix(&flat);
    assert_eq!(state, SetState::Written, "{notes:?}");
    let fixed = std::fs::read(out.join("bow.nif")).unwrap();
    assert_eq!(fixed, mesh(PROJECT, &NESTED), "the tree of the nested bow");
    nothing(in_data(d.path(), &fixed));
    // What is right stays as it is.
    let right = put(
        d.path(),
        "meshes/weapons/right.nif",
        &mesh(PROJECT, &NESTED),
    );
    assert_eq!(fix(&right).0, SetState::Unchanged);
    // Without the skeleton nothing is guessed.
    std::fs::remove_file(d.path().join(SKELETON)).unwrap();
    let (state, _) = fix(&flat);
    assert!(
        matches!(&state, SetState::Refused(why) if why.contains("skeleton.hkx isn't found")),
        "{state:?}"
    );
}

/// The topmost bone hangs below another one: the skeleton has none above it.
#[test]
fn a_topmost_bone_below_another_goes_beside_the_topmost() {
    let d = data(&CHAIN);
    let turned = [("Bow_Mid", -1), ("Bow_Base", 0)];
    let p = put(d.path(), "meshes/weapons/bow.nif", &mesh(PROJECT, &turned));
    let req = MoveRequest {
        as_skeleton: true,
        ..MoveRequest::default()
    };
    let to = WriteTo {
        out: d.path().join("out"),
        ..WriteTo::default()
    };
    let mut rows = vec![];
    move_blocks(&p, &req, &Lookup::default(), &to, &mut |r| rows.push(r)).unwrap();
    let b = std::fs::read(d.path().join("out/bow.nif")).expect("written");
    let h = nif::header::Header::parse(&b).unwrap();
    let g = nif::graph::read_graph(&h, &b);
    // Block 1 is Bow_Mid, 2 Bow_Base.
    assert_eq!((g.parent.get(&2), g.parent.get(&1)), (Some(&0), Some(&2)));
    nothing(in_data(d.path(), &b));
}

/// bug-227: the archive holds the mesh, and the .hkx files lie loose in the archive's folder, which wins over it.
#[test]
fn a_mesh_in_an_archive_is_checked_with_the_loose_files_beside_it() {
    let d = data(&CHAIN);
    let one_bone = skeleton_of(&["Bow_Base"]);
    let bow = mesh(PROJECT, &FLAT);
    let bsa = common::bsa(&[
        ("meshes\\weapons", "bow.nif", &bow),
        (
            "meshes\\weapons\\character assets",
            "skeleton.hkx",
            &one_bone,
        ),
    ]);
    let archive = put(d.path(), "Mod.bsa", &bsa);
    let (f, notes) = said(
        &archive.join("meshes\\weapons\\bow.nif"),
        &Lookup::default(),
    );
    assert_eq!((f.len(), notes), (2, Vec::<String>::new()));
}
