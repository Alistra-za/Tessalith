mod common;
use common::instance_fixture;
use modscan::archives::{active_bsas_with, ActiveBsa};
use modscan::mo2::{loose_origins, Instance, LooseOrigin, OriginKind};
use modscan::resolve::{winners, Copy, OriginRef};
use std::path::PathBuf;

fn lo(name: &str, prio: i32) -> LooseOrigin {
    LooseOrigin {
        kind: OriginKind::Mod,
        name: name.into(),
        root: PathBuf::from(name),
        priority: prio,
    }
}
fn c(path: &str, o: OriginRef) -> Copy {
    Copy {
        path: path.into(),
        origin: o,
        size: 1,
        mtime: 0,
    }
}

#[test]
fn loose_beats_bsa_and_priority_orders_loose() {
    let loose = vec![
        lo("Data", -1),
        lo("A", 0),
        lo("B", 1),
        lo("overwrite", i32::MAX),
    ];
    let bsas = vec![
        ActiveBsa {
            path: "Skyrim - Meshes0.bsa".into(),
            providing_mod: None,
            rank: 0,
        },
        ActiveBsa {
            path: "B.bsa".into(),
            providing_mod: Some("B".into()),
            rank: 10,
        },
    ];
    let copies = vec![
        c("meshes/x.nif", OriginRef::Bsa(1)),
        c("meshes/x.nif", OriginRef::Loose(1)),
        c("meshes/y.nif", OriginRef::Bsa(0)),
        c("meshes/y.nif", OriginRef::Bsa(1)),
        c("meshes/z.nif", OriginRef::Loose(1)),
        c("meshes/z.nif", OriginRef::Loose(2)),
        c("meshes/z.nif", OriginRef::Loose(3)),
    ];
    let w = winners(&copies, &loose, &bsas);
    assert_eq!(w["meshes/x.nif"], (1, 2));
    assert_eq!(w["meshes/y.nif"], (3, 2));
    assert_eq!(w["meshes/z.nif"], (6, 3));
}

#[test]
fn non_derived_copies_give_source_view() {
    let loose = vec![lo("A", 0), lo("PGP", 5), lo("C", 9)];
    let copies = vec![
        c("meshes/x.nif", OriginRef::Loose(0)),
        c("meshes/x.nif", OriginRef::Loose(1)),
    ];
    let game = winners(&copies, &loose, &[]);
    let nd_copies: Vec<Copy> = copies[..1].to_vec();
    let source = winners(&nd_copies, &loose, &[]);
    assert_eq!(game["meshes/x.nif"].0, 1);
    assert_eq!(source["meshes/x.nif"].0, 0);
}

/// Equal keys keep the first copy seen (strict `>`), wherever the tie sits in the list: a `>=` takes the last one.
#[test]
fn equal_priority_ties_keep_the_first_winner() {
    let loose = vec![lo("A", 4), lo("B", 4), lo("C", 1)];
    let bsas = vec![
        ActiveBsa {
            path: "1.bsa".into(),
            providing_mod: None,
            rank: 3,
        },
        ActiveBsa {
            path: "2.bsa".into(),
            providing_mod: None,
            rank: 3,
        },
    ];
    let copies = vec![
        c("a", OriginRef::Loose(1)),
        c("a", OriginRef::Loose(0)),
        c("a", OriginRef::Loose(2)),
        c("b", OriginRef::Loose(2)),
        c("b", OriginRef::Loose(0)),
        c("b", OriginRef::Loose(1)),
        c("c", OriginRef::Bsa(1)),
        c("c", OriginRef::Bsa(0)),
        c("d", OriginRef::Loose(0)),
        c("d", OriginRef::Loose(0)),
    ];
    let w = winners(&copies, &loose, &bsas);
    assert_eq!(w["a"], (0, 3));
    assert_eq!(w["b"], (4, 3));
    assert_eq!(w["c"], (6, 2));
    assert_eq!(w["d"], (8, 2));
}

// ---- active BSAs (hermetic: the INI folder is a fixture dir, never the real Documents) ----

fn names(b: &[ActiveBsa]) -> Vec<String> {
    b.iter()
        .map(|x| x.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect()
}

/// The plugin files that make the game attach their archives.
fn plugins(dir: &std::path::Path, names: &[&str]) {
    for n in names {
        std::fs::write(dir.join(n), b"").unwrap();
    }
}

/// The game attaches an archive only with a plugin it loads, so one left behind by a hidden or deleted plugin is not
/// active (T86).
#[test]
fn an_archive_without_its_plugin_on_disk_is_not_active() {
    let d = instance_fixture("+A\n");
    let r = d.path();
    std::fs::write(r.join("Game/Skyrim.ccc"), "Fish.esm\n").unwrap();
    std::fs::write(
        r.join("profiles/Default/plugins.txt"),
        "*Gone.esp\n*Here.esp\n",
    )
    .unwrap();
    for f in ["Fish.bsa", "Gone.bsa", "Here.bsa"] {
        std::fs::write(r.join("mods/A").join(f), b"").unwrap();
    }
    plugins(&r.join("mods/A"), &["HERE.ESP"]);
    let (b, _) = bsas(r, None);
    assert_eq!(names(&b), ["Here.bsa"]);
}

fn bsas(r: &std::path::Path, ini_dir: Option<&std::path::Path>) -> (Vec<ActiveBsa>, Vec<String>) {
    let inst = Instance::load(r, None).unwrap();
    let (loose, _) = loose_origins(&inst).unwrap();
    let (bsas, notes, _) = active_bsas_with(&inst, &loose, ini_dir).unwrap();
    (bsas, notes)
}

#[test]
fn plugin_bsas_follow_load_order_and_keep_disk_case() {
    let d = instance_fixture("+B\n+A\n");
    let r = d.path();
    std::fs::write(
        r.join("profiles/Default/plugins.txt"),
        "# comment\n*Foo.esp\nBar.esp\n*Baz.esp\n",
    )
    .unwrap();
    std::fs::write(r.join("mods/A/Foo.bsa"), b"").unwrap();
    std::fs::write(r.join("mods/A/Bar.bsa"), b"").unwrap();
    std::fs::write(r.join("mods/B/Baz - Textures.bsa"), b"").unwrap();
    plugins(&r.join("mods/A"), &["Foo.esp", "Bar.esp", "Baz.esp"]);
    let ini = tempfile::tempdir().unwrap();
    let (b, _) = bsas(r, Some(ini.path()));
    assert_eq!(names(&b), ["Foo.bsa", "Baz - Textures.bsa"]);
    assert_eq!(b[0].providing_mod.as_deref(), Some("A"));
    assert_eq!(b[1].providing_mod.as_deref(), Some("B"));
    assert!(b[0].rank < b[1].rank);
}

#[test]
fn higher_priority_origin_provides_the_bsa() {
    let d = instance_fixture("+B\n+A\n");
    let r = d.path();
    std::fs::write(r.join("profiles/Default/plugins.txt"), "*Foo.esp\n").unwrap();
    std::fs::write(r.join("mods/A/foo.bsa"), b"").unwrap();
    std::fs::write(r.join("mods/B/FOO.BSA"), b"").unwrap();
    plugins(&r.join("mods/A"), &["Foo.esp"]);
    let (b, _) = bsas(r, None);
    assert_eq!(names(&b), ["FOO.BSA"]);
    assert_eq!(b[0].providing_mod.as_deref(), Some("B"));
}

/// A linked archive in a mod folder counts like the file it points to; a link to a folder and a broken link do not
/// (Note IW).
#[test]
fn a_symlinked_bsa_in_a_loose_origin_is_indexed() {
    let d = instance_fixture("+A\n");
    let r = d.path();
    std::fs::write(
        r.join("profiles/Default/plugins.txt"),
        "*A.esp\n*Dir.esp\n*Gone.esp\n",
    )
    .unwrap();
    std::fs::create_dir_all(r.join("Real/Dir")).unwrap();
    std::fs::write(r.join("Real/a.bsa"), b"").unwrap();
    let a = r.join("mods/A");
    plugins(&a, &["A.esp", "Dir.esp", "Gone.esp"]);
    if !common::symlink(&r.join("Real/a.bsa"), &a.join("A.bsa"), false) {
        return;
    }
    assert!(common::symlink(
        &r.join("Real/Dir"),
        &a.join("Dir.bsa"),
        true
    ));
    assert!(common::symlink(
        &r.join("Real/gone"),
        &a.join("Gone.bsa"),
        false
    ));
    let (b, _) = bsas(r, None);
    assert_eq!(names(&b), ["A.bsa"]);
}

/// Owner rule: vanilla `Skyrim - *.bsa` in the game Data folder are always active, first, in SSE order,
/// with no INI anywhere; a missing archive list is only a note.
#[test]
fn vanilla_bsas_are_active_without_any_ini() {
    let d = instance_fixture("+A\n");
    let r = d.path();
    let data = r.join("Game/Data");
    for f in [
        "Skyrim - Textures0.bsa",
        "Skyrim - Meshes0.bsa",
        "Skyrim - Zzz.bsa",
        "Skyrim - Aaa.bsa",
        "Other.bsa",
    ] {
        std::fs::write(data.join(f), b"").unwrap();
    }
    std::fs::write(r.join("profiles/Default/plugins.txt"), "*Foo.esp\n").unwrap();
    std::fs::write(r.join("mods/A/Foo.bsa"), b"").unwrap();
    plugins(&r.join("mods/A"), &["Foo.esp"]);
    let empty = tempfile::tempdir().unwrap();
    let (b, notes) = bsas(r, Some(empty.path()));
    assert_eq!(
        names(&b),
        [
            "Skyrim - Meshes0.bsa",
            "Skyrim - Textures0.bsa",
            "Skyrim - Aaa.bsa",
            "Skyrim - Zzz.bsa",
            "Foo.bsa"
        ]
    );
    assert!(b.windows(2).all(|w| w[0].rank < w[1].rank));
    assert!(b[0].providing_mod.is_none());
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("sResourceArchiveList"), "{notes:?}");
}

#[test]
fn ini_lists_add_archives_after_vanilla_and_before_plugins() {
    let d = instance_fixture("+A\n");
    let r = d.path();
    std::fs::write(r.join("Game/Data/Skyrim - Meshes0.bsa"), b"").unwrap();
    std::fs::write(r.join("mods/A/Extra.bsa"), b"").unwrap();
    std::fs::write(r.join("mods/A/Foo.bsa"), b"").unwrap();
    std::fs::write(r.join("profiles/Default/plugins.txt"), "*Foo.esp\n").unwrap();
    plugins(&r.join("mods/A"), &["Foo.esp"]);
    let ini = tempfile::tempdir().unwrap();
    std::fs::write(
        ini.path().join("skyrim.ini"),
        "[Archive]\nsResourceArchiveList=Skyrim - Meshes0.bsa, Extra.bsa\n",
    )
    .unwrap();
    let (b, notes) = bsas(r, Some(ini.path()));
    assert_eq!(names(&b), ["Skyrim - Meshes0.bsa", "Extra.bsa", "Foo.bsa"]);
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn skyrim_default_ini_is_the_fallback_list() {
    let d = instance_fixture("+A\n");
    let r = d.path();
    std::fs::write(r.join("mods/A/Extra.bsa"), b"").unwrap();
    std::fs::write(
        r.join("Game/Skyrim_Default.ini"),
        "[Archive]\nsResourceArchiveList2=Extra.bsa\n",
    )
    .unwrap();
    let ini = tempfile::tempdir().unwrap();
    std::fs::write(ini.path().join("skyrim.ini"), "[Display]\nx=1\n").unwrap();
    let (b, notes) = bsas(r, Some(ini.path()));
    assert_eq!(names(&b), ["Extra.bsa"]);
    assert!(notes.is_empty(), "{notes:?}");
}

/// F8: Creation Club plugins named in `<game>\Skyrim.ccc` but absent from plugins.txt load right after the
/// five base masters (MO2 treats them as primary plugins and leaves them out of plugins.txt).
#[test]
fn skyrim_ccc_plugins_follow_the_base_masters() {
    let d = instance_fixture("+A\n");
    let r = d.path();
    std::fs::write(
        r.join("Game/Skyrim.ccc"),
        "ccBGSSSE001-Fish.esm\r\nccQDRSSE001-SurvivalMode.esl\r\n",
    )
    .unwrap();
    std::fs::write(r.join("Game/Data/Dawnguard.bsa"), b"").unwrap();
    std::fs::write(r.join("mods/A/ccBGSSSE001-Fish.bsa"), b"").unwrap();
    std::fs::write(r.join("mods/A/ccQDRSSE001-SurvivalMode.bsa"), b"").unwrap();
    std::fs::write(r.join("mods/A/Foo.bsa"), b"").unwrap();
    std::fs::write(
        r.join("profiles/Default/plugins.txt"),
        "*Foo.esp\n*ccQDRSSE001-SurvivalMode.esl\n",
    )
    .unwrap();
    plugins(
        &r.join("mods/A"),
        &[
            "ccBGSSSE001-Fish.esm",
            "ccQDRSSE001-SurvivalMode.esl",
            "Foo.esp",
        ],
    );
    plugins(&r.join("Game/Data"), &["Dawnguard.esm"]);
    let (b, _) = bsas(r, None);
    // SurvivalMode is listed in plugins.txt, so it keeps its plugins.txt place (after Foo).
    assert_eq!(
        names(&b),
        [
            "Dawnguard.bsa",
            "ccBGSSSE001-Fish.bsa",
            "Foo.bsa",
            "ccQDRSSE001-SurvivalMode.bsa"
        ]
    );
}
