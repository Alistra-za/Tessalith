//! LE meshes as SE meshes, as a command (Note KY).
use engine::api::CancelToken;
use nif::header::Header;
use nif::write::NifDoc;
use sdc_gui::nif_cmd::rows::{Done, Row, SetState, Usage};
use sdc_gui::nif_cmd::{convert, Lookup, WriteTo};
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> Vec<u8> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../nif/tests/fixtures/");
    std::fs::read(format!("{dir}{name}")).unwrap()
}

/// Without a skin.
fn plain() -> Vec<u8> {
    fixture("TestNifFile_Animated_LE.nif")
}

/// With a skin and a plain shader.
fn worn() -> Vec<u8> {
    fixture("optimize_input_LE.nif")
}

/// The same with the shader type `of` on its first lit shape.
fn shader(of: u32) -> Vec<u8> {
    let b = worn();
    let h = Header::parse(&b).unwrap();
    let all = 0..h.sizes.len();
    let lit: Vec<usize> = all
        .filter(|i| h.kind(*i) == b"BSLightingShaderProperty")
        .collect();
    let mut doc = NifDoc::open(&b).unwrap();
    // The block has the trailer of its type, so a type with none is what it had.
    let mut d = doc.block(lit[0] as u32).to_vec();
    let had = u32::from_le_bytes(d[..4].try_into().unwrap());
    let long = |t: u32| match t {
        6 => 12,
        16 => 28,
        5 => 16,
        1 => 4,
        _ => 0,
    };
    d.truncate(d.len() - long(had));
    d.extend(vec![0; long(of)]);
    d[..4].copy_from_slice(&of.to_le_bytes());
    doc.set_block(lit[0] as u32, d);
    doc.bytes()
}

fn put(dir: &Path, name: &str, b: &[u8]) -> PathBuf {
    let p = dir.join(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b).unwrap();
    p
}

fn to(out: &Path) -> WriteTo {
    WriteTo {
        out: out.to_path_buf(),
        ..WriteTo::default()
    }
}

fn run_to(
    inputs: &[PathBuf],
    head_part: Option<bool>,
    to: &WriteTo,
) -> (Result<Done, Usage>, Vec<Row>) {
    let mut rows = vec![];
    let (none, cancel) = (Lookup::default(), CancelToken::default());
    let done = convert(inputs, true, &none, head_part, to, &cancel, &mut |r| {
        rows.push(r)
    });
    (done, rows)
}

/// The state, the form and the notes of a mesh `b` at `name`.
fn one(name: &str, b: &[u8], given: Option<bool>) -> (SetState, Option<bool>, Vec<String>) {
    let (d, o) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let file = put(d.path(), name, b);
    let (done, mut rows) = run_to(&[file], given, &to(o.path()));
    let Some(Row::Convert {
        state,
        head_part,
        notes,
        ..
    }) = rows.pop()
    else {
        panic!("{rows:?}")
    };
    let refused = matches!(state, SetState::Refused(_));
    assert_eq!(done.unwrap().exit_code, i32::from(refused));
    let new = o.path().join(Path::new(name).file_name().unwrap());
    assert_eq!(new.exists(), state == SetState::Written);
    if let Ok(new) = std::fs::read(new) {
        let h = Header::parse(&new).unwrap();
        assert_eq!(h.bsver, 100);
        let dynamic = h.block_types.iter().any(|t| t == b"BSDynamicTriShape");
        assert_eq!(dynamic, head_part == Some(true));
    }
    // The fixture names a behaviour file itself.
    let own = |n: &String| !n.contains("BeginLoopEnd.hkx");
    (state, head_part, notes.into_iter().filter(own).collect())
}

const NONE: Vec<String> = vec![];

#[test]
fn a_folder_of_meshes_becomes_one_for_se() {
    let (d, o) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    put(d.path(), "sub/door.nif", &plain());
    put(d.path(), "new.nif", &fixture("TestNifFile_Skinned_SE.nif"));
    put(d.path(), "broken.nif", b"no mesh");
    let inputs = [d.path().to_path_buf()];
    let dry = WriteTo {
        dry_run: true,
        ..to(o.path())
    };
    let state = |rows: &[Row], name: &str| {
        let of = rows.iter().find_map(|r| match r {
            Row::Convert { path, state, .. } if path.ends_with(name) => Some(state.clone()),
            _ => None,
        });
        of.unwrap()
    };
    let (_, rows) = run_to(&inputs, None, &dry);
    assert_eq!(state(&rows, "door.nif"), SetState::WouldWrite);
    assert_eq!(std::fs::read_dir(o.path()).unwrap().count(), 0);

    let (done, rows) = run_to(&inputs, None, &to(o.path()));
    let done = done.unwrap();
    assert_eq!((done.files, done.failed, done.exit_code), (3, 1, 1));
    assert_eq!(state(&rows, "new.nif"), SetState::Unchanged);
    assert_eq!(state(&rows, "door.nif"), SetState::Written);
    assert!(!o.path().join("new.nif").exists());
    let new = std::fs::read(o.path().join("sub/door.nif")).unwrap();
    assert_eq!(Header::parse(&new).unwrap().bsver, 100);
    // What is there stays, unless it may be replaced.
    let (done, rows) = run_to(&inputs, None, &to(o.path()));
    assert!(matches!(state(&rows, "door.nif"), SetState::Kept(_)));
    assert_eq!(done.unwrap().kept, 1);
    let over = WriteTo {
        overwrite: true,
        ..to(o.path())
    };
    let (_, rows) = run_to(&inputs, None, &over);
    assert_eq!(state(&rows, "door.nif"), SetState::Written);
    // The output is no input.
    assert!(run_to(&inputs, None, &to(d.path())).0.is_err());
}

#[test]
fn two_files_of_one_name_and_a_stop() {
    let (d, o) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let both = [
        put(d.path(), "x/a.nif", &plain()),
        put(d.path(), "y/a.nif", &plain()),
    ];
    let (done, rows) = run_to(&both, None, &to(o.path()));
    let why = done.unwrap_err().text;
    assert!(why.contains("would both be written"), "{why}");
    let cancel = CancelToken::default();
    cancel.cancel();
    let (none, to) = (Lookup::default(), to(o.path()));
    let done = convert(&both[..1], true, &none, None, &to, &cancel, &mut |r| {
        panic!("{r:?}")
    });
    let done = done.unwrap();
    assert!(done.cancelled && done.files == 0 && rows.is_empty());
    assert_eq!(std::fs::read_dir(o.path()).unwrap().count(), 0);
}

#[test]
fn a_refused_file_counts() {
    let b = plain();
    let h = Header::parse(&b).unwrap();
    let shape = (0..h.sizes.len()).find(|i| h.kind(*i) == b"NiTriShape");
    let mut doc = NifDoc::open(&b).unwrap();
    doc.set_kind(shape.unwrap() as u32, b"NiTriStrips").unwrap();
    let (state, _, _) = one("a.nif", &doc.bytes(), None);
    let SetState::Refused(why) = state else {
        panic!("{state:?}")
    };
    assert!(why.contains("strips"), "{why}");
}

/// The numbers of blocks move, so errors are compared by their text.
#[test]
fn an_old_error_does_not_stop_the_file() {
    let b = plain();
    let h = Header::parse(&b).unwrap();
    // Behind the shapes, whose data blocks go.
    let last = (0..h.sizes.len()).rfind(|i| h.kind(*i) == b"BSLightingShaderProperty");
    let mut doc = NifDoc::open(&b).unwrap();
    // Glossiness: a number that is none.
    let at = doc.block(last.unwrap() as u32).len();
    let nan = f32::NAN.to_le_bytes();
    let of = nif::schema::read(&h, &b, last.unwrap(), 0).unwrap();
    let gloss = of.iter().find(|n| n.name == "Glossiness").unwrap().at;
    assert!(gloss < at);
    doc.patch(last.unwrap() as u32, gloss, &nan).unwrap();
    let b = doc.bytes();
    let said = nif::edit::validate::validate(&nif::model::read_model(&b).unwrap(), None);
    assert!(!said.is_empty(), "premise: the source has a finding");
    assert_eq!(one("a.nif", &b, None).0, SetState::Written);
}

#[test]
fn a_hair_tint_shape_needs_an_answer() {
    for of in [4, 6, 16] {
        let b = shader(of);
        let (state, form, _) = one("a.nif", &b, None);
        let SetState::Refused(why) = &state else {
            panic!("{of}: {state:?}")
        };
        assert!(
            why.contains("--head-part") && why.contains("--no-head-part"),
            "{why}"
        );
        assert_eq!(form, None);
        assert_eq!(
            one("a.nif", &b, Some(true)),
            (SetState::Written, Some(true), NONE)
        );
        let (state, form, notes) = one("a.nif", &b, Some(false));
        assert_eq!((state, form), (SetState::Written, Some(false)));
        assert!(
            notes[0].contains("--no-head-part made it a plain mesh"),
            "{notes:?}"
        );
    }
    assert_eq!(
        one("a.nif", &shader(0), None),
        (SetState::Written, Some(false), NONE)
    );
}

#[test]
fn facegen_is_a_head_part_by_itself() {
    let at = "meshes/actors/character/FaceGenData/FaceGeom/skyrim.esm/00012345.nif";
    let (state, form, notes) = one(at, &shader(4), None);
    assert_eq!((state, form, notes), (SetState::Written, Some(true), NONE));
}

#[test]
fn names_that_look_like_hair_need_an_answer() {
    let note = |name: &str, given| one(name, &worn(), given).2;
    let asks = |name: &str, b: &[u8], what: &str| {
        let (state, form, _) = one(name, b, None);
        let SetState::Refused(why) = &state else {
            panic!("{name}: {state:?}")
        };
        assert!(
            why.starts_with(what) && why.contains("--head-part"),
            "{why}"
        );
        assert_eq!(form, None);
    };
    for name in [
        "meshes/hair/a.nif",
        "meshes/x/MaleBrows.nif",
        "meshes/x/eyes1.nif",
        "meshes/x/MouthHuman.nif",
        "meshes/x/headelf.nif",
        "meshes/beards/a.nif",
        "meshes/x/scar02.nif",
    ] {
        asks(name, &worn(), "its path");
        assert_eq!(note(name, Some(true)), NONE);
    }
    // The name of a shape.
    let b = worn();
    let h = Header::parse(&b).unwrap();
    let all: Vec<_> = (0..h.sizes.len())
        .filter(|i| h.kind(*i) == b"NiTriShape")
        .collect();
    let mut doc = NifDoc::open(&b).unwrap();
    let beard = doc.string(b"MaleBeard01").unwrap();
    for i in all {
        doc.patch(i as u32, 0, &beard.to_le_bytes()).unwrap();
    }
    let own = "meshes/actors/character/character assets/a.nif";
    asks(own, &doc.bytes(), "the name of its shape MaleBeard01");
    let horse = one("meshes/actors/horse/a.nif", &doc.bytes(), None);
    assert_eq!((horse.0, horse.1), (SetState::Written, Some(false)));
    // A chair, and a folder above `meshes`.
    for name in ["meshes/x/chair.nif", "Hair Mod/meshes/x/a.nif"] {
        let (state, form, notes) = one(name, &worn(), None);
        assert_eq!(
            (state, form, notes),
            (SetState::Written, Some(false), NONE),
            "{name}"
        );
    }
    // A shape without a skin is never one.
    let (_, form, notes) = one("meshes/hair/a.nif", &plain(), None);
    assert_eq!((form, notes), (None, NONE));
}

#[test]
fn an_option_that_fits_nothing_is_told() {
    let (state, form, notes) = one("a.nif", &worn(), Some(true));
    assert_eq!((state, form), (SetState::Written, Some(true)));
    assert!(notes[0].contains("nothing in it looks like"), "{notes:?}");
    assert_eq!(one("a.nif", &worn(), Some(false)).2, NONE);
    assert_eq!(one("a.nif", &plain(), Some(true)).2, NONE);
}

#[test]
fn a_named_hkx_or_tri_is_told() {
    let b = plain();
    let mut doc = NifDoc::open(&b).unwrap();
    doc.string(b"meshes\\a\\Door.HKX").unwrap();
    doc.string(b"a.tri").unwrap();
    let (_, _, notes) = one("a.nif", &doc.bytes(), None);
    let want = [
        "it names meshes\\a\\Door.HKX, which isn't converted; one for LE doesn't work in SE",
        "it names a.tri, which isn't converted",
    ];
    assert_eq!(notes, want);
}

#[test]
fn an_archive_in_the_folder_is_named() {
    let (d, o) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    put(d.path(), "a.nif", &plain());
    put(d.path(), "sub/Old.BSA", b"");
    let (done, rows) = run_to(&[d.path().to_path_buf()], None, &to(o.path()));
    let done = done.unwrap();
    assert_eq!((done.files, done.exit_code), (1, 0));
    let Row::Convert { path, notes, .. } = &rows[0] else {
        panic!("{rows:?}")
    };
    assert!(
        path.ends_with("Old.BSA") && notes[0].contains("an archive"),
        "{rows:?}"
    );
    // Without a mesh beside it.
    std::fs::remove_file(d.path().join("a.nif")).unwrap();
    let (done, _) = run_to(&[d.path().to_path_buf()], None, &to(o.path()));
    let why = done.unwrap_err().text;
    assert!(
        why.contains("no .nif file found") && why.contains("Old.BSA"),
        "{why}"
    );
    // It isn't looked for where meshes aren't.
    let (none, cancel) = (Lookup::default(), CancelToken::default());
    let dir = [d.path().to_path_buf()];
    let done = convert(
        &dir,
        false,
        &none,
        None,
        &to(o.path()),
        &cancel,
        &mut |_| (),
    );
    let why = done.unwrap_err().text;
    assert!(!why.contains("Old.BSA"), "{why}");
}

/// FaceGen files for SE often have bytes behind their end.
#[test]
fn a_file_for_se_is_unchanged_whatever_it_holds() {
    let mut b = fixture("TestNifFile_Skinned_SE.nif");
    b.extend([0; 9]);
    assert_eq!(one("a.nif", &b, None).0, SetState::Unchanged);
}

/// Every mesh for LE in the archives below `SDC_MESHES`, as a dry run.
#[test]
#[ignore = "reads the archives in SDC_MESHES"]
fn packed_meshes_convert() {
    let dir = std::env::var_os("SDC_MESHES").unwrap();
    let all = walkdir::WalkDir::new(dir)
        .into_iter()
        .flatten()
        .map(|e| e.into_path());
    let all: Vec<PathBuf> = all
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("bsa")) && p.is_file())
        .collect();
    let next = std::sync::Mutex::new(all.iter());
    let told = std::sync::Mutex::new(std::collections::BTreeMap::<String, (usize, String)>::new());
    std::thread::scope(|s| {
        for _ in 0..10 {
            s.spawn(|| loop {
                let Some(file) = next.lock().unwrap().next() else {
                    break;
                };
                let out = tempfile::tempdir().unwrap();
                let dry = WriteTo {
                    dry_run: true,
                    ..to(out.path())
                };
                let mut count = |r: Row| {
                    let (k, p) = match r {
                        Row::Convert {
                            state: SetState::Unchanged,
                            ..
                        } => return,
                        Row::Convert {
                            state: SetState::Refused(why),
                            path,
                            ..
                        } => (format!("refused: {why}"), path),
                        Row::Convert { state, path, .. } => (format!("{state:?}"), path),
                        Row::Failed { path, why } => (format!("failed: {why}"), path),
                        _ => return,
                    };
                    told.lock().unwrap().entry(k).or_insert((0, p)).0 += 1;
                };
                let (none, cancel) = (Lookup::default(), CancelToken::default());
                let _ = convert(
                    std::slice::from_ref(file),
                    true,
                    &none,
                    Some(false),
                    &dry,
                    &cancel,
                    &mut count,
                );
            });
        }
    });
    for (k, (n, p)) in told.into_inner().unwrap() {
        println!("{n:>6} {k}   {p}");
    }
}
