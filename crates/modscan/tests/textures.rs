#[path = "../../esp/tests/common/mod.rs"]
mod b;
mod common;
use common::{bsa, instance_fixture};
use modscan::store::TexResolution::*;

fn put(d: &tempfile::TempDir, m: &str, f: &str) {
    let p = d.path().join("mods").join(m).join(f);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, b"DDS ").unwrap();
}

fn scan(d: &tempfile::TempDir) -> modscan::store::Store {
    let inst = modscan::mo2::Instance::load(d.path(), None).unwrap();
    let mut store = modscan::store::Store::open(&d.path().join("scan.db")).unwrap();
    modscan::scan::run(
        &modscan::scan::Source::Mo2(inst),
        &mut store,
        &Default::default(),
        &|_| {},
        &|| vec![],
    )
    .unwrap();
    store
}

#[test]
fn slot_textures_resolve_to_winning_origin_or_missing() {
    let d = instance_fixture("+B\n+A\n");
    for (m, f) in [
        ("A", "textures/a_d.dds"),
        ("B", "textures/a_d.dds"),
        ("A", "textures/only_a.dds"),
        (
            "A",
            "textures/actors/character/facegendata/facegeom/x/y.dds",
        ),
    ] {
        put(&d, m, f);
    }
    let store = scan(&d);
    assert_eq!(
        store.resolve_texture("textures/a_d.dds").unwrap(),
        Found {
            origin: "B".into(),
            n_copies: 2
        }
    );
    assert_eq!(
        store.resolve_texture("textures/only_a.dds").unwrap(),
        Found {
            origin: "A".into(),
            n_copies: 1
        }
    );
    assert_eq!(store.resolve_texture("textures/nope.dds").unwrap(), Missing);
    assert_eq!(
        store
            .resolve_texture("textures/actors/character/facegendata/facegeom/x/y.dds")
            .unwrap(),
        Missing
    );
}

/// Note ON: a `.csskin.json` wins as a texture does; it is no texture for the picker, and other JSON is not indexed.
#[test]
fn a_skin_material_file_resolves_by_the_texture_winner_rules() {
    let d = instance_fixture("+B\n+A\n");
    for (m, f) in [
        ("A", "textures/a.csskin.json"),
        ("B", "textures/a.csskin.json"),
        ("A", "textures/other.json"),
        ("A", "textures/a.dds"),
    ] {
        put(&d, m, f);
    }
    let store = scan(&d);
    let (_, root) = store
        .texture_location("textures/a.csskin.json")
        .unwrap()
        .expect("indexed");
    assert_eq!(std::path::Path::new(&root), d.path().join("mods").join("B"));
    assert!(store
        .texture_location("textures/other.json")
        .unwrap()
        .is_none());
    assert_eq!(store.texture_paths("", 10).unwrap(), ["textures/a.dds"]);
}

/// Note ON: an archive's `.csskin.json` is indexed, and a loose copy in a lower mod beats it, as with a texture.
#[test]
fn a_skin_material_file_in_a_bsa_is_found_and_loses_to_a_loose_one() {
    let d = instance_fixture("+A\n+B\n");
    let r = d.path();
    common::put(
        r,
        "mods/A/A.bsa",
        &bsa(&[
            ("textures\\s", "both.csskin.json", b"{}"),
            ("textures\\s", "packed.csskin.json", b"{}"),
        ]),
    );
    common::put(r, "mods/A/A.esp", &b::plugin(0, &[], &[]));
    common::put(r, "profiles/Default/plugins.txt", b"*A.esp\n");
    put(&d, "B", "textures/s/both.csskin.json");
    let store = scan(&d);
    let kind = |p| store.texture_location(p).unwrap().expect(p).0;
    assert_eq!(
        kind("textures/s/packed.csskin.json"),
        modscan::store::KIND_BSA
    );
    assert_eq!(
        kind("textures/s/both.csskin.json"),
        modscan::store::KIND_MOD
    );
}

const DETAIL: &str = "shaders/skin/skin_detail_n.dds";

/// Note OT: Community Shaders' skin detail map wins as a texture does and is no texture for the picker.
#[test]
fn the_skin_detail_map_of_community_shaders_wins_by_the_mod_order() {
    let d = instance_fixture("+B\n+A\n");
    let root = |store: &modscan::store::Store| {
        store
            .texture_location(DETAIL)
            .unwrap()
            .map(|(_, r)| std::path::PathBuf::from(r))
    };
    put(&d, "A", "Shaders/Skin/skin_detail_n.dds");
    put(&d, "B", "shaders/skin/Skin_Detail_N.dds");
    // Nothing else below Shaders is indexed.
    put(&d, "B", "Shaders/Skin/other.dds");
    let store = scan(&d);
    assert_eq!(root(&store), Some(d.path().join("mods").join("B")));
    assert!(store
        .texture_location("shaders/skin/other.dds")
        .unwrap()
        .is_none());
    assert!(store.texture_paths("", 10).unwrap().is_empty());
    drop(store);
    std::fs::remove_dir_all(d.path().join("mods/B/shaders")).unwrap();
    assert_eq!(root(&scan(&d)), Some(d.path().join("mods").join("A")));
}

#[test]
fn a_skin_detail_map_in_a_bsa_is_found() {
    let d = instance_fixture("+A\n");
    let r = d.path();
    common::put(
        r,
        "mods/A/A.bsa",
        &bsa(&[("shaders\\skin", "skin_detail_n.dds", b"DDS ")]),
    );
    common::put(r, "mods/A/A.esp", &b::plugin(0, &[], &[]));
    common::put(r, "profiles/Default/plugins.txt", b"*A.esp\n");
    let store = scan(&d);
    assert_eq!(
        store.texture_location(DETAIL).unwrap().expect("indexed").0,
        modscan::store::KIND_BSA
    );
}

#[test]
fn rescan_drops_removed_textures() {
    let d = instance_fixture("+B\n+A\n");
    put(&d, "A", "textures/gone.dds");
    let store = scan(&d);
    assert!(matches!(
        store.resolve_texture("textures/gone.dds").unwrap(),
        Found { .. }
    ));
    drop(store);
    std::fs::remove_file(d.path().join("mods/A/textures/gone.dds")).unwrap();
    let store = scan(&d);
    assert_eq!(store.resolve_texture("textures/gone.dds").unwrap(), Missing);
}

#[test]
fn v1_database_is_rebuilt_at_current_schema() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("old.db");
    {
        let c = rusqlite::Connection::open(&p).unwrap();
        c.execute_batch("CREATE TABLE path (id INTEGER PRIMARY KEY, p TEXT NOT NULL UNIQUE); PRAGMA user_version = 1;")
            .unwrap();
    }
    let store = modscan::store::Store::open(&p).unwrap();
    let n: i64 = store
        .conn()
        .query_row("SELECT count(*) FROM tex_winner", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
    let v: i64 = store
        .conn()
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(v, modscan::store::SCHEMA_VERSION);
}

#[test]
fn texture_and_copy_locations_name_the_winning_origin_root() {
    let d = instance_fixture("+B\n+A\n");
    put(&d, "A", "textures/a_d.dds");
    put(&d, "B", "textures/a_d.dds");
    let store = scan(&d);
    let (kind, root) = store.texture_location("textures/a_d.dds").unwrap().unwrap();
    assert_eq!(kind, modscan::store::KIND_MOD);
    assert_eq!(std::path::Path::new(&root), d.path().join("mods").join("B"));
    assert!(store
        .texture_location("textures/nope.dds")
        .unwrap()
        .is_none());
    assert!(store.copy_location(987_654).unwrap().is_none());
}
