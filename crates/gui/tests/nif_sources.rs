//! The NIF commands on meshes in an archive and in a load order (Note KS).
#[path = "../../vfs/tests/common/mod.rs"]
mod archives;
#[path = "../../nif/tests/builder/mod.rs"]
mod builder;
#[path = "../../modscan/tests/common/mod.rs"]
mod mo2;

use archives::{build, Rec};
use builder::scenes;
use engine::api::CancelToken;
use mo2::{instance_fixture, put};
use sdc_gui::nif_cmd::rows::*;
use sdc_gui::nif_cmd::{check, copy, diff, dump, info, remove, set, Lookup, SetRequest, WriteTo};
use std::path::{Path, PathBuf};

/// An archive of `folder\file` names, as stored.
fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
    raw(&files
        .iter()
        .map(|(n, b)| (n.as_bytes(), *b))
        .collect::<Vec<_>>())
}

fn raw(files: &[(&[u8], &[u8])]) -> Vec<u8> {
    let rec = |(name, data): &(&'static [u8], &'static [u8])| {
        let at = name.iter().rposition(|c| *c == b'\\').unwrap();
        Rec {
            folder: &name[..at],
            file: &name[at + 1..],
            data,
            lz4: data.len() % 2 == 0,
        }
    };
    // The fixture borrows for as long as it is built.
    let leaked: Vec<(&'static [u8], &'static [u8])> = files
        .iter()
        .map(|(n, b)| (&*n.to_vec().leak(), &*b.to_vec().leak()))
        .collect();
    let recs: Vec<Rec> = leaked.iter().map(rec).collect();
    build(&recs, false, false, 1)
}

/// A mesh whose shape shines with `gloss`.
fn mesh(gloss: f32) -> Vec<u8> {
    let b = scenes::lsp_shape(0, &[]);
    let h = nif::header::Header::parse(&b).unwrap();
    let m = nif::model::read_model(&b).unwrap();
    let a = nif::edit::assign::parse(&format!("glossiness={gloss}")).unwrap();
    let ops = nif::edit::assign::ops(&h, &b, &m, m.shapes[0].block, &a).unwrap();
    nif::edit::apply(&b, &ops).unwrap().bytes
}

fn gloss(r: &Row) -> String {
    let Row::Info(i) = r else { panic!("{r:?}") };
    let f = i.shapes[0].fields.iter().find(|f| f.name == "glossiness");
    f.unwrap().value.clone()
}

fn rows(input: &Path, lookup: &Lookup) -> Result<Vec<Row>, String> {
    let mut rows = vec![];
    let cancel = CancelToken::default();
    let done = info(&[input.into()], false, lookup, &cancel, &mut |r| {
        rows.push(r)
    });
    done.map(|_| rows).map_err(|e| e.text)
}

fn alone(input: &Path) -> Result<Vec<Row>, String> {
    rows(input, &Lookup::default())
}

fn path(r: &Row) -> &str {
    match r {
        Row::Info(i) => &i.path,
        Row::Failed { path, .. } => path,
        r => panic!("{r:?}"),
    }
}

fn names(rows: &[Row]) -> Vec<&str> {
    let name = |r| Path::new(path(r)).file_name().unwrap().to_str().unwrap();
    rows.iter().map(name).collect()
}

fn setting(inputs: &[PathBuf], lookup: &Lookup, out: &Path) -> SetRequest {
    SetRequest {
        inputs: inputs.to_vec(),
        lookup: lookup.clone(),
        out: out.into(),
        assignments: vec!["glossiness=7".into()],
        ..SetRequest::default()
    }
}

fn run_set(req: &SetRequest) -> Result<(Done, Vec<Row>), String> {
    let mut rows = vec![];
    let done = set(req, &CancelToken::default(), &mut |r| rows.push(r));
    done.map(|d| (d, rows)).map_err(|e| e.text)
}

#[test]
fn an_archive_path_is_an_input() {
    let d = tempfile::tempdir().unwrap();
    let b = mesh(33.0);
    put(d.path(), "Mod.bsa", &archive(&[("Meshes\\A\\One.nif", &b)]));
    put(d.path(), "loose.nif", &b);
    // Either separator, any case.
    for inner in ["Mod.bsa/meshes/a/one.nif", "mod.BSA\\Meshes\\A\\ONE.NIF"] {
        let packed = alone(&d.path().join(inner)).unwrap();
        let loose = alone(&d.path().join("loose.nif")).unwrap();
        let (Row::Info(p), Row::Info(l)) = (&packed[0], &loose[0]) else {
            panic!("{packed:?}")
        };
        assert!(p.path.ends_with("Meshes\\A\\One.nif"), "{}", p.path);
        let mut p = p.clone();
        p.path.clone_from(&l.path);
        assert_eq!(p, *l);
    }
}

#[test]
fn an_archive_alone_means_its_meshes() {
    let d = tempfile::tempdir().unwrap();
    let b = mesh(1.0);
    let files: [(&str, &[u8]); 4] = [
        ("meshes\\b.nif", &b),
        ("textures\\a.dds", b"dds"),
        ("meshes\\a\\a.NIF", &b),
        (
            "meshes\\actors\\character\\facegendata\\facegeom\\x.esp\\1.nif",
            &b,
        ),
    ];
    let file = put_at(d.path(), "Mod.bsa", &archive(&files));
    assert_eq!(names(&alone(&file).unwrap()), ["b.nif", "a.NIF", "1.nif"]);
    let none = put_at(d.path(), "T.bsa", &archive(&files[1..2]));
    let e = alone(&none).unwrap_err();
    assert!(e.contains("T.bsa") && e.contains("no .nif"), "{e}");
}

fn put_at(dir: &Path, rel: &str, b: &[u8]) -> PathBuf {
    put(dir, rel, b);
    dir.join(rel)
}

#[test]
fn a_wildcard_inside_an_archive() {
    let d = tempfile::tempdir().unwrap();
    let b = mesh(1.0);
    let files: [(&str, &[u8]); 4] = [
        ("meshes\\a\\one.nif", &b),
        ("meshes\\a\\two.nif", &b),
        ("meshes\\a\\deep\\one.nif", &b),
        ("meshes\\a\\one.dds", b"x"),
    ];
    let file = put_at(d.path(), "Mod.bsa", &archive(&files));
    let of = |rule: &str| {
        let r = alone(&file.join(rule));
        r.map(|r| names(&r).join(" "))
    };
    assert_eq!(of("meshes\\a\\*.nif").unwrap(), "one.nif two.nif");
    assert_eq!(of("meshes/a/on?.*").unwrap(), "one.nif");
    assert_eq!(of("meshes\\**").unwrap(), "one.nif two.nif one.nif");
    assert_eq!(of("one.*").unwrap(), "one.nif one.nif", "at any depth");
    let folder = PathBuf::from(format!("{}\\", file.join("meshes\\a\\deep").display()));
    assert_eq!(names(&alone(&folder).unwrap()), ["one.nif"]);
    let accent = raw(&[(b"meshes\\caf\xe9.nif", &b)]);
    let accent = put_at(d.path(), "Accent.bsa", &accent);
    assert_eq!(alone(&accent.join("meshes\\caf?.nif")).unwrap().len(), 1);
    // A name given whole is one file, not a rule for any depth.
    assert!(of("one.nif").unwrap_err().contains("no mesh one.nif"));
    let e = of("meshes\\a").unwrap_err();
    assert!(e.contains("meshes\\a\\**"), "{e}");
    let e = of("meshes\\a\\one.dds").unwrap_err();
    assert!(e.contains("not a .nif"), "{e}");
    assert!(of("meshes\\b\\*.nif").unwrap_err().contains("Mod.bsa"));
    assert!(of("meshes\\a**b").unwrap_err().contains("**"));
}

#[test]
fn outputs_keep_the_game_path() {
    let d = tempfile::tempdir().unwrap();
    let b = mesh(1.0);
    let bytes = archive(&[("Meshes\\A\\One.nif", &b), ("meshes\\two.nif", &b)]);
    let file = put_at(d.path(), "Mod.bsa", &bytes);
    let out = d.path().join("out");
    let (done, rows) = run_set(&setting(
        std::slice::from_ref(&file),
        &Lookup::default(),
        &out,
    ))
    .unwrap();
    assert_eq!((done.exit_code, rows.len()), (0, 2), "{rows:?}");
    for f in ["Meshes/A/One.nif", "meshes/two.nif"] {
        assert_eq!(gloss(&alone(&out.join(f)).unwrap()[0]), "7");
    }
    let stored = std::fs::read_dir(out.join("Meshes")).unwrap();
    let stored: Vec<_> = stored.map(|e| e.unwrap().file_name()).collect();
    assert!(stored.contains(&"A".into()), "{stored:?}");
    assert!(std::fs::read(&file).unwrap() == bytes);
}

/// Such a name would write outside the output folder.
#[test]
fn a_bad_stored_name_is_a_failed_row() {
    let d = tempfile::tempdir().unwrap();
    let b = mesh(1.0);
    let bad = ["meshes\\..\\..\\up.nif", "C:\\a.nif", "meshes\\con.nif"];
    let mut files: Vec<(&str, &[u8])> = bad.iter().map(|n| (*n, &b[..])).collect();
    files.push(("meshes\\good.nif", &b));
    let file = put_at(d.path(), "Mod.bsa", &archive(&files));
    let out = d.path().join("x/out");
    let (done, rows) = run_set(&setting(&[file.join("*.nif")], &Lookup::default(), &out)).unwrap();
    assert_eq!((done.exit_code, done.failed), (1, 3), "{rows:?}");
    let failed = rows.iter().filter(|r| matches!(r, Row::Failed { .. }));
    assert_eq!(failed.count(), 3);
    assert!(out.join("meshes/good.nif").is_file());
    assert_eq!(std::fs::read_dir(d.path().join("x")).unwrap().count(), 1);
    // The row names the archive, also for a name with a drive.
    let named = |r: &Row| matches!(r, Row::Failed { path, .. } if path.contains("Mod.bsa"));
    assert_eq!(rows.iter().filter(|r| named(r)).count(), 3);
    // Named whole, too.
    let r = alone(&file.join("meshes\\con.nif")).unwrap();
    assert!(named(&r[0]), "{r:?}");
}

#[test]
fn a_folder_named_like_an_archive_is_a_folder() {
    let d = tempfile::tempdir().unwrap();
    let file = put_at(d.path(), "Mod.bsa/meshes/a.nif", &mesh(1.0));
    assert_eq!(names(&alone(&file).unwrap()), ["a.nif"]);
    let lookup = Lookup::default();
    let cancel = CancelToken::default();
    let done = info(
        &[d.path().join("Mod.bsa")],
        true,
        &lookup,
        &cancel,
        &mut |_| (),
    );
    assert_eq!(done.unwrap().files, 1);
}

#[test]
fn the_same_path_twice_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let (a, b) = (mesh(1.0), mesh(2.0));
    let one = put_at(d.path(), "A.bsa", &archive(&[("meshes\\a.nif", &a)]));
    let two = put_at(d.path(), "B.bsa", &archive(&[("MESHES\\A.nif", &b)]));
    let out = d.path().join("out");
    let e = run_set(&setting(&[one, two], &Lookup::default(), &out)).unwrap_err();
    assert!(e.contains("A.bsa") && e.contains("B.bsa"), "{e}");
    assert!(e.contains("would both be written"), "{e}");
    let twice = archive(&[("meshes\\a.nif", &a), ("meshes\\A.nif", &b)]);
    let twice = put_at(d.path(), "C.bsa", &twice);
    assert!(run_set(&setting(
        std::slice::from_ref(&twice),
        &Lookup::default(),
        &out
    ))
    .is_err());
    let none = Lookup::default();
    let e = diff(&twice.join("meshes/a.nif"), &twice, &none, &mut |_| ());
    assert!(e.unwrap_err().text.contains("twice"));
}

#[test]
fn one_file_commands_refuse_an_archive_and_a_wildcard() {
    let d = tempfile::tempdir().unwrap();
    let b = mesh(1.0);
    let files: [(&str, &[u8]); 1] = [("meshes\\a.nif", &b)];
    let bsa = put_at(d.path(), "A.bsa", &archive(&files));
    let good = bsa.join("meshes\\a.nif");
    let to = WriteTo {
        out: d.path().join("out"),
        ..WriteTo::default()
    };
    let (none, cancel) = (Lookup::default(), CancelToken::default());
    let every = |f: &Path| -> Vec<Result<Done, Usage>> {
        let mut block = setting(&[f.into()], &none, &to.out);
        block.block = Some(1);
        block.assignments = vec!["Glossiness=7".into()];
        block.dry_run = true;
        vec![
            dump(f, None, false, &none, &cancel, &mut |_| ()),
            diff(f, &good, &none, &mut |_| ()),
            diff(&good, f, &none, &mut |_| ()),
            remove(f, 1, &none, &to, &mut |_| ()),
            copy(f, 1, &good, "#0", &none, &to, &mut |_| ()),
            copy(&good, 1, f, "#0", &none, &to, &mut |_| ()),
            set(&block, &cancel, &mut |_| ()),
        ]
    };
    for bad in [bsa.clone(), bsa.join("meshes\\*.nif"), bsa.join("*.nif")] {
        for (i, r) in every(&bad).into_iter().enumerate() {
            assert!(r.is_err(), "command {i} took {}", bad.display());
        }
    }
    for (i, r) in every(&good).into_iter().enumerate() {
        assert!(r.is_ok(), "command {i}: {r:?}");
    }
}

/// 0xE9 is an e with an accent; the rules' own key refuses it.
#[test]
fn a_name_with_an_accent_is_matched_and_named() {
    let d = tempfile::tempdir().unwrap();
    let b = mesh(1.0);
    let bytes = raw(&[(b"meshes\\caf\xe9.nif", &b)]);
    let file = put_at(d.path(), "Mod.bsa", &bytes);
    let whole = [
        "",
        "meshes\\*.nif",
        "meshes\\caf\u{e9}.nif",
        "Meshes/CAF\u{e9}.NIF",
    ];
    for inner in whole {
        let arg = match inner {
            "" => file.clone(),
            i => file.join(i),
        };
        let r = alone(&arg);
        assert_eq!(names(&r.unwrap()), ["caf\u{e9}.nif"], "{inner}");
    }
}

#[test]
fn a_file_that_is_no_archive_is_told() {
    let d = tempfile::tempdir().unwrap();
    let cut = put_at(d.path(), "cut.bsa", b"BSA\0 cut");
    assert!(alone(&cut).unwrap_err().contains("cut.bsa"));
    let mut le = archive(&[("meshes\\a.nif", &mesh(1.0))]);
    le[4] = 104;
    let le = put_at(d.path(), "le.bsa", &le);
    let e = alone(&le.join("meshes\\a.nif")).unwrap_err();
    assert!(e.contains("104"), "{e}");
    // Beside a file that can be read, before any row.
    let good = put_at(d.path(), "a.nif", &mesh(1.0));
    let lookup = Lookup::default();
    let mut n = 0;
    let cancel = CancelToken::default();
    let r = check(&[good, le], false, &lookup, &cancel, &mut |_| n += 1);
    assert!(r.is_err() && n == 0);
}

/// Mod A above B, and two archives of the game.
fn order() -> (tempfile::TempDir, Lookup) {
    let m = instance_fixture("+A\n+B\n");
    let bsa = |gloss: f32, more: &str| {
        let b = mesh(gloss);
        archive(&[("meshes\\x\\one.nif", &b), (more, &b)])
    };
    let data = "Game/Data/Skyrim - Textures";
    put(
        m.path(),
        &format!("{data}0.bsa"),
        &bsa(1.0, "meshes\\x\\old.nif"),
    );
    put(
        m.path(),
        &format!("{data}1.bsa"),
        &bsa(2.0, "meshes\\x\\new.nif"),
    );
    let lookup = Lookup {
        mo2: Some(m.path().into()),
        ..Lookup::default()
    };
    (m, lookup)
}

#[test]
fn the_winner_of_a_load_order_is_read() {
    let (m, lookup) = order();
    let arg = Path::new("Meshes/X/one.nif");
    let of = |l: &Lookup| {
        let r = rows(arg, l).unwrap();
        assert_eq!(r.len(), 1);
        (gloss(&r[0]), path(&r[0]).to_string())
    };
    // The later archive beats the earlier one, a loose file both, and the higher mod the lower.
    let (g, p) = of(&lookup);
    assert!(g == "2" && p.contains("Textures1.bsa"), "{g} {p}");
    put(m.path(), "mods/B/meshes/x/one.nif", &mesh(3.0));
    assert_eq!(of(&lookup).0, "3");
    let a = put_at(m.path(), "mods/A/meshes/x/one.nif", &mesh(4.0));
    let (g, p) = of(&lookup);
    assert_eq!(g, "4");
    assert_eq!(
        std::fs::canonicalize(p).unwrap(),
        std::fs::canonicalize(a).unwrap()
    );
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "meshes/x/one.nif", &mesh(5.0));
    let both = Lookup {
        data: vec![d.path().into()],
        ..lookup.clone()
    };
    assert_eq!(of(&both).0, "5");
    // Written where the game has it, from an archive too.
    let out = d.path().join("out");
    let inputs = [arg.to_path_buf(), "meshes\\x\\old.nif".into()];
    let (done, _) = run_set(&setting(&inputs, &lookup, &out)).unwrap();
    assert_eq!(done.exit_code, 0);
    assert!(out.join("meshes/x/one.nif").is_file() && out.join("meshes/x/old.nif").is_file());
}

/// bug-257: a plugins.txt that can't be read stops the lookup; it is no empty list.
#[test]
fn an_unreadable_plugins_txt_is_said() {
    let (m, lookup) = order();
    let p = m.path().join("profiles/Default/plugins.txt");
    let _ = std::fs::remove_file(&p);
    std::fs::create_dir_all(&p).unwrap();
    let e = rows(Path::new("meshes\\x\\one.nif"), &lookup).unwrap_err();
    assert!(e.contains("plugins.txt"), "{e}");
}

#[test]
fn a_wildcard_takes_each_game_path_once() {
    let (m, lookup) = order();
    put(m.path(), "mods/A/meshes/x/one.nif", &mesh(4.0));
    put(m.path(), "mods/B/Meshes/X/ONE.nif", &mesh(3.0));
    put(m.path(), "mods/B/meshes/y/two.nif", &mesh(3.0));
    let face = "actors/character/facegendata/facegeom/x.esp/1.nif";
    put(m.path(), &format!("mods/B/meshes/{face}"), &mesh(8.0));
    let of = |rule: &str| {
        let r = rows(Path::new(rule), &lookup).unwrap();
        let all = r.iter().zip(names(&r));
        all.map(|(r, n)| format!("{n} {}", gloss(r)))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        of("meshes\\x\\*.nif"),
        ["new.nif 2", "old.nif 1", "one.nif 4"]
    );
    assert_eq!(of("meshes/**").len(), 5);
    assert_eq!(of("meshes\\**\\facegeom\\**"), ["1.nif 8"], "a face");
    assert_eq!(of("meshes\\y\\"), ["two.nif 3"]);
    let other = archive(&[("meshes\\x\\one.txt", b"text")]);
    put(m.path(), "Game/Data/Skyrim - Textures2.bsa", &other);
    assert_eq!(of("meshes\\x\\one.*"), ["one.nif 4"]);
    let e = rows(Path::new("meshes\\z\\*.nif"), &lookup).unwrap_err();
    assert!(e.contains("load order"), "{e}");
    let e = rows(Path::new("meshes\\z.nif"), &lookup).unwrap_err();
    assert!(e.contains("load order"), "{e}");
    let e = rows(Path::new("meshes\\..\\..\\z.nif"), &lookup).unwrap_err();
    assert!(e.contains("Data folder"), "{e}");
}

#[test]
fn a_game_path_without_a_load_order_says_what_is_missing() {
    for arg in ["meshes\\gone\\a.nif", "Meshes/gone/*.nif"] {
        let e = alone(Path::new(arg)).unwrap_err();
        assert!(e.contains("--mo2") && e.contains("--data"), "{e}");
    }
    let profile = Lookup {
        profile: Some("Default".into()),
        ..Lookup::default()
    };
    let e = rows(Path::new("meshes\\a.nif"), &profile).unwrap_err();
    assert!(e.contains("--mo2"), "{e}");
}

/// One bad name is one row, and the others go on.
#[test]
fn a_bad_stored_name_in_the_load_order_is_a_failed_row() {
    let (m, lookup) = order();
    let b = mesh(1.0);
    let bad = [("meshes\\x\\con.nif", &b[..]), ("meshes\\x\\a.nif", &b)];
    let last = "Game/Data/Skyrim - Textures2.bsa";
    put(m.path(), last, &archive(&bad));
    let r = rows(Path::new("meshes\\x\\*"), &lookup).unwrap();
    assert_eq!(
        names(&r),
        ["con.nif", "a.nif", "new.nif", "old.nif", "one.nif"]
    );
    let Row::Failed { path, .. } = &r[0] else {
        panic!("{r:?}")
    };
    assert!(path.contains("Textures2.bsa"), "{path}");
    let e = rows(Path::new("meshes\\x\\con.nif"), &lookup).unwrap_err();
    assert!(e.contains("Textures2.bsa"), "{e}");
}

/// It may hold the file.
#[test]
fn an_archive_of_the_load_order_that_cannot_be_read_is_an_error() {
    let (m, lookup) = order();
    put(m.path(), "mods/B/meshes/x/loose.nif", &mesh(3.0));
    put(m.path(), "Game/Data/Skyrim - Textures2.bsa", b"BSA\0 cut");
    for arg in ["meshes\\x\\one.nif", "meshes\\x\\*.nif"] {
        let e = rows(Path::new(arg), &lookup).unwrap_err();
        assert!(e.contains("Textures2.bsa"), "{e}");
    }
    let loose = rows(Path::new("meshes\\x\\loose.nif"), &lookup).unwrap();
    assert_eq!(gloss(&loose[0]), "3", "a loose file wins without it");
}

/// As copied out of a JSON file or made by a program.
#[test]
fn other_spellings_of_a_path_name_the_same_file() {
    let (m, lookup) = order();
    for arg in [
        "meshes\\\\x\\\\old.nif",
        "meshes\\.\\x\\old.nif",
        "meshes//x/./old.nif",
        "meshes\\\\x\\\\ol?.nif",
    ] {
        let r = rows(Path::new(arg), &lookup).unwrap();
        assert_eq!(names(&r), ["old.nif"], "{arg}");
    }
    let bsa = m.path().join("Game/Data/Skyrim - Textures0.bsa");
    let r = alone(&bsa.join("meshes\\\\x\\.\\old.nif")).unwrap();
    assert_eq!(names(&r), ["old.nif"]);
    let whole = PathBuf::from(format!("{}\\", bsa.display()));
    assert_eq!(alone(&whole).unwrap().len(), 2);
    // `canonicalize` gives a path with a `?` of its own.
    let loose = std::fs::canonicalize(put_at(m.path(), "own/a.nif", &mesh(1.0))).unwrap();
    assert!(loose.to_string_lossy().starts_with("\\\\?\\"));
    let (none, cancel) = (Lookup::default(), CancelToken::default());
    let done = dump(&loose, None, false, &none, &cancel, &mut |_| ());
    assert_eq!(done.unwrap().failed, 0);
}

#[test]
fn a_slip_in_a_path_is_told() {
    let (m, lookup) = order();
    let e = rows(Path::new("meshes\\x"), &lookup).unwrap_err();
    assert!(e.contains("meshes\\x\\**"), "{e}");
    let e = rows(&m.path().join("mods\\*.nif"), &lookup).unwrap_err();
    assert!(e.contains("wildcard") && e.contains("--recursive"), "{e}");
    // What is missing isn't called a wildcard.
    let (none, cancel) = (Lookup::default(), CancelToken::default());
    for gone in ["gone\\", "gone\\a.nif", "Gone.bsa\\meshes\\*.nif"] {
        let gone = m.path().join(gone);
        let e = alone(&gone).unwrap_err();
        assert!(!e.contains("wildcard") || e.contains("not found"), "{e}");
        let verbatim = PathBuf::from(format!("\\\\?\\{}", gone.display()));
        let e = dump(&verbatim, None, false, &none, &cancel, &mut |_| ());
        let e = e.unwrap_err().text;
        assert!(!e.contains("one file, not"), "{e}");
    }
    // Windows would find `x` under these names.
    for dotted in ["meshes\\x.\\*.nif", "meshes\\x \\old.nif"] {
        let e = rows(Path::new(dotted), &lookup).unwrap_err();
        assert!(e.contains("Data folder"), "{e}");
    }
}

/// The next run would read what this one wrote.
#[test]
fn an_output_in_a_mod_of_the_load_order_is_refused() {
    let (m, lookup) = order();
    let found = [PathBuf::from("meshes\\x\\one.nif")];
    for out in ["mods/A", "mods/A/new/deep", "Game/Data", "overwrite"] {
        let r = run_set(&setting(&found, &lookup, &m.path().join(out)));
        let e = r.unwrap_err();
        assert!(e.contains("load order"), "{out}: {e}");
    }
    let to = WriteTo {
        out: m.path().join("mods/A"),
        ..WriteTo::default()
    };
    assert!(remove(&found[0], 1, &lookup, &to, &mut |_| ()).is_err());
    // A folder that isn't there yet, and one that a mod only links to.
    std::fs::remove_dir_all(m.path().join("overwrite")).ok();
    let over = m.path().join("overwrite");
    assert!(run_set(&setting(&found, &lookup, &over)).is_err());
    let repo = m.path().join("repo");
    std::fs::create_dir_all(repo.join("meshes")).unwrap();
    junction(
        &m.path().join("mods").join("B").join("meshes"),
        &repo.join("meshes"),
    );
    assert!(run_set(&setting(&found, &lookup, &repo)).is_err());
    // A new mod beside them, and a file that wasn't looked up.
    assert!(run_set(&setting(&found, &lookup, &m.path().join("mods/New"))).is_ok());
    let own = put_at(m.path(), "own/a.nif", &mesh(1.0));
    let r = run_set(&setting(&[own], &lookup, &m.path().join("mods/A")));
    assert!(r.is_ok(), "{r:?}");
}

fn junction(link: &Path, target: &Path) {
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output();
    assert!(
        made.as_ref().is_ok_and(|o| o.status.success()),
        "mklink /J failed: {made:?}"
    );
}

/// Mod managers deploy with links; one that leads back up ends.
#[test]
fn a_linked_meshes_folder_is_walked() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "real/a.nif", &mesh(1.0));
    put(d.path(), "real/sub/b.nif", &mesh(1.0));
    std::fs::create_dir_all(d.path().join("Data")).unwrap();
    put(d.path(), "other/c.nif", &mesh(1.0));
    put(d.path(), "third/d.nif", &mesh(1.0));
    // `mklink` takes no `/`.
    let at = |parts: &[&str]| d.path().join(parts.iter().collect::<PathBuf>());
    junction(&at(&["Data", "meshes"]), &at(&["real"]));
    junction(&at(&["real", "sub", "up"]), &at(&["real"]));
    junction(&at(&["real", "more"]), &at(&["other"]));
    junction(&at(&["other", "back"]), &at(&["third"]));
    junction(&at(&["third", "on"]), &at(&["other"]));
    junction(&at(&["other", "home"]), &at(&["real"]));
    let lookup = Lookup {
        data: vec![d.path().join("Data")],
        ..Lookup::default()
    };
    let r = rows(Path::new("meshes\\**"), &lookup).unwrap();
    assert_eq!(names(&r), ["a.nif", "d.nif", "c.nif", "b.nif"]);
    // Also when the walk starts below the link that something leads back to.
    let r = rows(Path::new("meshes\\more\\**"), &lookup).unwrap();
    assert_eq!(names(&r), ["d.nif", "c.nif"]);
}

/// The same rows from the archives as from their extracted folder: `SDC_BSAS` names the archives, `;` between them,
/// and `SDC_MESHES` the folder that holds `meshes`.
#[test]
#[ignore = "needs SDC_BSAS and SDC_MESHES"]
fn real_archives_give_the_rows_of_the_extracted_files() {
    let env = |n: &str| std::env::var(n).unwrap();
    let bsas = env("SDC_BSAS");
    let lookup = Lookup {
        data: vec![env("SDC_MESHES").into()],
        ..Lookup::default()
    };
    let start = std::time::Instant::now();
    let all = |inputs: &[PathBuf], lookup: &Lookup, from: usize| {
        let mut map = std::collections::BTreeMap::new();
        let cancel = CancelToken::default();
        let mut take = |r: Row| {
            let mut v = serde_json::to_value(&r).unwrap();
            let path = v["path"].take();
            let path = path.as_str().unwrap().to_ascii_lowercase();
            let at = path[from..].find("meshes\\").unwrap() + from;
            let key = format!("{} {}", v["row"], &path[at..]);
            map.insert(key, v.to_string());
        };
        info(inputs, true, lookup, &cancel, &mut take).unwrap();
        check(inputs, true, lookup, &cancel, &mut take).unwrap();
        map
    };
    let packed: Vec<PathBuf> = bsas.split(';').map(PathBuf::from).collect();
    let folder = packed[0].parent().unwrap().to_string_lossy().len();
    let packed = all(&packed, &Lookup::default(), folder);
    let loose = all(&["meshes\\**".into()], &lookup, env("SDC_MESHES").len());
    println!(
        "{} and {} rows in {:?}",
        packed.len(),
        loose.len(),
        start.elapsed()
    );
    assert!(packed.len() > 1000);
    for (key, row) in &loose {
        assert!(packed.get(key) == Some(row), "{key}");
    }
    assert_eq!(packed.len(), loose.len());
}
