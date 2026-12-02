//! Note LY18: `Store::open` never initialises, rebuilds or deletes a database it cannot prove is Tessalith's, and
//! moves a file it cannot read aside instead of deleting it.
use modscan::store::{test_hooks, Store, SCAN_APP_ID, SCHEMA_VERSION};
use modscan::ScanError;
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};

/// The tables of schema 8 as 1.x (Alpha to 1.1.0) created them, without the indexes.
const SCHEMA_8_TABLES: &str = r#"
CREATE TABLE path   (id INTEGER PRIMARY KEY, p TEXT NOT NULL UNIQUE);
CREATE TABLE origin (id INTEGER PRIMARY KEY, kind INTEGER NOT NULL, name TEXT NOT NULL, root TEXT NOT NULL,
                     parent_origin INTEGER, priority INTEGER NOT NULL, enabled INTEGER NOT NULL,
                     derived_by INTEGER, derived_state INTEGER, UNIQUE(kind, root));
CREATE TABLE nif_copy (id INTEGER PRIMARY KEY, path_id INTEGER NOT NULL, origin_id INTEGER NOT NULL,
                     size INTEGER, mtime INTEGER, crc32 INTEGER, parse_status INTEGER NOT NULL,
                     bsver INTEGER, le_mesh INTEGER NOT NULL DEFAULT 0, is_derived INTEGER NOT NULL DEFAULT 0,
                     source_copy_id INTEGER, derive_check INTEGER, problem TEXT,
                     UNIQUE(path_id, origin_id));
CREATE TABLE shape (copy_id INTEGER NOT NULL, block INTEGER NOT NULL, name TEXT, kind TEXT NOT NULL,
                     shader_kind INTEGER NOT NULL, shader_type INTEGER, slsf1 INTEGER, slsf2 INTEGER,
                     texset_id INTEGER, alpha_flags INTEGER, alpha_threshold INTEGER, params TEXT,
                     skinned INTEGER NOT NULL DEFAULT 0, vertex_desc INTEGER, num_vertices INTEGER,
                     num_triangles INTEGER, index3d INTEGER,
                     PRIMARY KEY(copy_id, block)) WITHOUT ROWID;
CREATE TABLE tex_raw (copy_id INTEGER NOT NULL, block INTEGER NOT NULL, slot INTEGER NOT NULL, raw TEXT NOT NULL,
                     flags INTEGER NOT NULL, PRIMARY KEY(copy_id, block, slot)) WITHOUT ROWID;
CREATE TABLE texset (id INTEGER PRIMARY KEY, n INTEGER NOT NULL,
                     t0 INTEGER, t1 INTEGER, t2 INTEGER, t3 INTEGER, t4 INTEGER, t5 INTEGER, t6 INTEGER,
                     t7 INTEGER, t8 INTEGER);
CREATE TABLE tex_use (tex_path_id INTEGER, texset_id INTEGER, slot INTEGER,
                     PRIMARY KEY(tex_path_id, texset_id, slot)) WITHOUT ROWID;
CREATE TABLE nif_winner     (path_id INTEGER PRIMARY KEY, copy_id INTEGER NOT NULL, n_copies INTEGER NOT NULL);
CREATE TABLE nif_winner_src (path_id INTEGER PRIMARY KEY, copy_id INTEGER NOT NULL);
CREATE TABLE pgp_diff (path_id INTEGER PRIMARY KEY, crc_orig INTEGER NOT NULL, crc_patched INTEGER NOT NULL);
CREATE TABLE tex_copy   (path_id INTEGER NOT NULL, origin_id INTEGER NOT NULL, size INTEGER, mtime INTEGER,
                     PRIMARY KEY(path_id, origin_id)) WITHOUT ROWID;
CREATE TABLE tex_winner (path_id INTEGER PRIMARY KEY, origin_id INTEGER NOT NULL, n_copies INTEGER NOT NULL);
CREATE TABLE plugin (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE, path TEXT NOT NULL,
                     size INTEGER, mtime INTEGER NOT NULL, lo_index INTEGER, light INTEGER NOT NULL,
                     flags INTEGER NOT NULL, masters_json TEXT NOT NULL, error_text TEXT);
CREATE TABLE rec (formid INTEGER, local INTEGER NOT NULL, plugin_id INTEGER NOT NULL, sig TEXT NOT NULL, edid TEXT,
                     owner_ok INTEGER NOT NULL DEFAULT 0, txst_flags INTEGER, decal INTEGER, hdpt_flags INTEGER,
                     mato_flags INTEGER);
CREATE TABLE rec_winner (formid INTEGER PRIMARY KEY, plugin_id INTEGER NOT NULL, n_overrides INTEGER NOT NULL);
CREATE TABLE txst_slot (formid INTEGER, local INTEGER NOT NULL, plugin_id INTEGER NOT NULL, slot INTEGER NOT NULL,
                     path_id INTEGER NOT NULL);
CREATE TABLE model_ref (formid INTEGER, local INTEGER NOT NULL, plugin_id INTEGER NOT NULL, slot INTEGER NOT NULL,
                     path_id INTEGER NOT NULL);
CREATE TABLE alt_tex (formid INTEGER, local INTEGER NOT NULL, plugin_id INTEGER NOT NULL, model_slot INTEGER NOT NULL,
                     shape_name TEXT NOT NULL, txst_formid INTEGER, txst_local INTEGER NOT NULL, idx INTEGER NOT NULL);
CREATE TABLE txst_ref (formid INTEGER, local INTEGER NOT NULL, plugin_id INTEGER NOT NULL, role TEXT NOT NULL,
                     txst_formid INTEGER, txst_local INTEGER NOT NULL);
CREATE TABLE tex_ref (formid INTEGER, local INTEGER NOT NULL, plugin_id INTEGER NOT NULL, role TEXT NOT NULL,
                     path_id INTEGER NOT NULL);
CREATE TABLE placed (plugin_id INTEGER NOT NULL, base_local INTEGER NOT NULL, base_formid INTEGER);
CREATE TABLE rec_inert (formid INTEGER PRIMARY KEY, reason INTEGER NOT NULL);
"#;

fn read_only(p: &Path) -> Connection {
    Connection::open_with_flags(p, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap()
}

fn pragma(c: &Connection, name: &str) -> i64 {
    c.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
        .unwrap()
}

fn tables(c: &Connection) -> Vec<String> {
    let mut st = c
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// Names in `dir` that start with `prefix`, sorted.
fn names(dir: &Path, prefix: &str) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(prefix))
        .collect();
    v.sort();
    v
}

fn open_err(p: &Path) -> ScanError {
    match Store::open(p) {
        Ok(_) => panic!("{} opened", p.display()),
        Err(e) => e,
    }
}

#[test]
fn a_foreign_database_with_a_known_table_name_keeps_its_data() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("scan.db");
    {
        let c = Connection::open(&p).unwrap();
        c.execute_batch(
            "CREATE TABLE path (name TEXT, note TEXT); INSERT INTO path VALUES ('a', 'keep me');
             PRAGMA user_version = 7;",
        )
        .unwrap();
    }
    let e = open_err(&p);
    assert!(matches!(&e, ScanError::Foreign(f) if f == &p), "{e}");
    assert!(
        !d.path().join("scan.db-wal").exists(),
        "no WAL before ownership"
    );
    let c = read_only(&p);
    let note: String = c
        .query_row("SELECT note FROM path WHERE name = 'a'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(note, "keep me");
    assert_eq!(pragma(&c, "user_version"), 7);
    assert_eq!(tables(&c), ["path"]);
}

#[test]
fn a_non_database_file_is_moved_aside_not_deleted() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("scan.db");
    let junk: Vec<u8> = b"my notes, not SQLite\n".repeat(400);
    std::fs::write(&p, &junk).unwrap();
    let s = Store::open(&p).unwrap();
    let bad = names(d.path(), "scan.db.bad-");
    assert_eq!(bad.len(), 1, "{bad:?}");
    assert!(bad[0].ends_with("-1"), "{bad:?}");
    assert_eq!(std::fs::read(d.path().join(&bad[0])).unwrap(), junk);
    assert_eq!(pragma(s.conn(), "application_id"), i64::from(SCAN_APP_ID));
}

#[test]
fn a_bad_set_never_overwrites_an_earlier_bad_set() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("scan.db");
    test_hooks::set_bad_stamp("20261202T101500");
    let earlier = |ext: &str| d.path().join(format!("scan.db.bad-20261202T101500-1{ext}"));
    std::fs::write(earlier(""), b"the earlier database").unwrap();
    std::fs::write(earlier("-wal"), b"the earlier wal").unwrap();
    std::fs::write(&p, b"unreadable now".repeat(300)).unwrap();
    Store::open(&p).unwrap();
    assert_eq!(std::fs::read(earlier("")).unwrap(), b"the earlier database");
    assert_eq!(std::fs::read(earlier("-wal")).unwrap(), b"the earlier wal");
    assert_eq!(
        std::fs::read(d.path().join("scan.db.bad-20261202T101500-2")).unwrap(),
        b"unreadable now".repeat(300)
    );
    assert_eq!(
        names(d.path(), "scan.db.bad-"),
        [
            "scan.db.bad-20261202T101500-1",
            "scan.db.bad-20261202T101500-1-wal",
            "scan.db.bad-20261202T101500-2"
        ]
    );
}

/// Pins the behaviour before Note LY18: a 1.x scan database (schema 8, no application id) is rebuilt empty.
#[test]
fn a_tessalith_database_of_another_version_is_rebuilt() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("scan.db");
    {
        let c = Connection::open(&p).unwrap();
        c.execute_batch(SCHEMA_8_TABLES).unwrap();
        c.execute_batch(
            "INSERT INTO origin(kind, name, root, priority, enabled) VALUES (1, 'A', 'C:/mods/A', 1, 1);
             PRAGMA user_version = 8;",
        )
        .unwrap();
    }
    let s = Store::open(&p).unwrap();
    let c = s.conn();
    assert_eq!(pragma(c, "user_version"), SCHEMA_VERSION);
    let origins: i64 = c
        .query_row("SELECT count(*) FROM origin", [], |r| r.get(0))
        .unwrap();
    assert_eq!(origins, 0);
    assert!(!tables(c).contains(&"tex_ref".to_string()));
}

/// A scan database 3.2.0 or earlier wrote (the current schema, no application id) keeps its rows and gets the id.
#[test]
fn a_current_database_without_the_id_keeps_its_rows_and_gets_the_id() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("scan.db");
    drop(Store::open(&p).unwrap());
    {
        let c = Connection::open(&p).unwrap();
        c.execute_batch(
            "PRAGMA application_id = 0;
             INSERT INTO origin(kind, name, root, priority, enabled) VALUES (1, 'A', 'C:/mods/A', 1, 1);",
        )
        .unwrap();
    }
    let s = Store::open(&p).unwrap();
    let origins: i64 = s
        .conn()
        .query_row("SELECT count(*) FROM origin", [], |r| r.get(0))
        .unwrap();
    assert_eq!(origins, 1);
    assert_eq!(pragma(s.conn(), "application_id"), i64::from(SCAN_APP_ID));
}

#[test]
fn the_writable_connection_is_rechecked_before_any_pragma() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("scan.db");
    drop(Store::open(&p).unwrap());
    test_hooks::take_open_trace();
    let _s = Store::open(&p).unwrap();
    assert_eq!(
        test_hooks::take_open_trace(),
        [
            "read-only probe",
            "writable open",
            "ownership re-check",
            "first pragma"
        ]
    );
}

/// FS-T1 R5: a database swapped in after the probe is refused by the writable re-check, before any pragma or rebuild.
#[test]
fn a_database_swapped_in_after_the_probe_is_refused_by_the_recheck() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("scan.db");
    drop(Store::open(&p).unwrap());
    test_hooks::set_after_probe(|db: &Path| {
        std::fs::remove_file(db).unwrap();
        let c = Connection::open(db).unwrap();
        c.execute_batch(
            "CREATE TABLE notes (t TEXT); INSERT INTO notes VALUES ('mine'); PRAGMA user_version = 3;",
        )
        .unwrap();
    });
    let e = open_err(&p);
    assert!(matches!(&e, ScanError::Foreign(f) if f == &p), "{e}");
    let c = read_only(&p);
    assert_eq!(tables(&c), ["notes"]);
    assert_eq!(pragma(&c, "user_version"), 3);
    let mode: String = c
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "delete", "no WAL switch on the swapped-in file");
}

/// The read-only probe's `file:` URI escapes what SQLite would read as a query or fragment.
#[test]
fn a_store_under_a_folder_with_uri_characters_opens_again() {
    let d = tempfile::tempdir().unwrap();
    // `?` cannot be in a Windows name; `%41` would read as `A` unescaped, and `#` would end the path.
    let p = d.path().join("a b%41#c&d=ü").join("scan.db");
    drop(Store::open(&p).unwrap());
    let s = Store::open(&p).unwrap();
    assert_eq!(pragma(s.conn(), "application_id"), i64::from(SCAN_APP_ID));
}

#[test]
fn a_leftover_wal_is_reported_not_moved() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("scan.db");
    let wal = d.path().join("scan.db-wal");
    std::fs::write(&wal, b"committed frames".repeat(100)).unwrap();
    let e = open_err(&p);
    assert!(
        matches!(&e, ScanError::Interrupted(v) if v.as_slice() == std::slice::from_ref(&wal)),
        "{e}"
    );
    assert_eq!(
        std::fs::read(&wal).unwrap(),
        b"committed frames".repeat(100)
    );
    assert_eq!(names(d.path(), "scan.db"), ["scan.db-wal"]);
}

/// FS-C124 F1: SQLite deletes the WAL of a database with no pages on its first read, so a zero-byte `scan.db` beside
/// a nonempty `-wal` is reported without being opened, and the WAL keeps its bytes.
#[test]
fn a_zero_byte_database_beside_a_wal_is_reported_without_opening_it() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("scan.db");
    let wal = d.path().join("scan.db-wal");
    std::fs::write(&p, b"").unwrap();
    let frames = b"committed frames".repeat(100);
    std::fs::write(&wal, &frames).unwrap();
    test_hooks::take_open_trace();
    let e = Store::open(&p).err();
    let now = std::fs::read(&wal).ok();
    assert!(
        now.as_deref() == Some(frames.as_slice()),
        "the WAL kept its bytes: {:?} bytes now",
        now.map(|b| b.len())
    );
    assert!(
        matches!(&e, Some(ScanError::Interrupted(v)) if v.as_slice() == std::slice::from_ref(&wal)),
        "{e:?}"
    );
    assert!(
        !test_hooks::take_open_trace().contains(&"read-only probe"),
        "never opened through SQLite"
    );
    assert_eq!(std::fs::read(&p).unwrap(), b"");
    assert_eq!(names(d.path(), "scan.db"), ["scan.db", "scan.db-wal"]);
}

/// FS-C124 F1 for `sdc uv`'s opener: a zero-byte `scan.db` beside a nonempty `-wal` is reported without being
/// opened, and the WAL keeps its bytes.
#[test]
fn open_read_only_reports_a_zero_byte_database_beside_a_wal_without_opening_it() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("scan.db");
    let wal = d.path().join("scan.db-wal");
    std::fs::write(&p, b"").unwrap();
    let frames = b"committed frames".repeat(100);
    std::fs::write(&wal, &frames).unwrap();
    let e = Store::open_read_only(&p).err();
    let now = std::fs::read(&wal).ok();
    assert!(
        now.as_deref() == Some(frames.as_slice()),
        "the WAL kept its bytes: {:?} bytes now",
        now.map(|b| b.len())
    );
    assert!(
        matches!(&e, Some(ScanError::Interrupted(v)) if v.as_slice() == std::slice::from_ref(&wal)),
        "{e:?}"
    );
    assert_eq!(std::fs::read(&p).unwrap(), b"");
    assert_eq!(names(d.path(), "scan.db"), ["scan.db", "scan.db-wal"]);
}

/// FS-C124 F6, the "`-wal` absent" half: a lone `-shm` beside an absent `scan.db` is kept under a new bad set and a
/// store is built.
#[test]
fn a_lone_shm_beside_an_absent_database_is_kept_and_a_store_built() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("scan.db");
    std::fs::write(d.path().join("scan.db-shm"), b"index bytes".repeat(50)).unwrap();
    test_hooks::set_bad_stamp("20261202T130000");
    let s = Store::open(&p).unwrap();
    assert_eq!(pragma(s.conn(), "application_id"), i64::from(SCAN_APP_ID));
    assert_eq!(
        std::fs::read(d.path().join("scan.db.bad-20261202T130000-1-shm")).unwrap(),
        b"index bytes".repeat(50)
    );
    assert_eq!(
        names(d.path(), "scan.db.bad-"),
        ["scan.db.bad-20261202T130000-1-shm"]
    );
}

/// FS-C124 F6: a `-wal` that is not provably an empty file (here a folder) may hold frames, so an absent `scan.db`
/// beside it stays `Interrupted` and the folder stays where it is.
#[test]
fn a_wal_that_is_a_folder_is_reported_not_moved() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("scan.db");
    let wal = d.path().join("scan.db-wal");
    std::fs::create_dir(&wal).unwrap();
    let e = open_err(&p);
    assert!(
        matches!(&e, ScanError::Interrupted(v) if v.as_slice() == std::slice::from_ref(&wal)),
        "{e}"
    );
    assert!(wal.is_dir());
    assert_eq!(names(d.path(), "scan.db"), ["scan.db-wal"]);
}

/// FS-C124 F1: a zero-byte `scan.db` beside sidecars with no committed frames is still never opened through SQLite; it
/// is `Foreign` (the probe's verdict on an empty file), and the sidecars are left as they are.
#[test]
fn a_zero_byte_database_beside_an_empty_wal_is_foreign_without_opening_it() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("scan.db");
    let (wal, shm) = (d.path().join("scan.db-wal"), d.path().join("scan.db-shm"));
    std::fs::write(&p, b"").unwrap();
    std::fs::write(&wal, b"").unwrap();
    std::fs::write(&shm, b"index bytes".repeat(50)).unwrap();
    test_hooks::take_open_trace();
    let e = open_err(&p);
    assert!(matches!(&e, ScanError::Foreign(f) if f == &p), "{e}");
    assert!(
        !test_hooks::take_open_trace().contains(&"read-only probe"),
        "never opened through SQLite"
    );
    assert_eq!(std::fs::read(&wal).unwrap(), b"");
    assert_eq!(std::fs::read(&shm).unwrap(), b"index bytes".repeat(50));
    assert_eq!(
        names(d.path(), "scan.db"),
        ["scan.db", "scan.db-shm", "scan.db-wal"]
    );
}

/// FS-C124 F6: `sdc uv`'s read-only open leaves an empty `-wal` and a `-shm` on close. After the user deletes only
/// `scan.db` (the reset Installation.md describes), the next open keeps those two under a new backup set and builds
/// a fresh store.
#[test]
fn the_reset_after_a_read_only_open_keeps_the_leftovers_and_builds_a_store() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("scan.db");
    {
        let s = Store::open(&p).unwrap();
        s.conn()
            .execute(
                "INSERT INTO origin(kind, name, root, priority, enabled) VALUES (1, 'A', 'C:/mods/A', 1, 1)",
                [],
            )
            .unwrap();
    }
    // As `sdc uv` does (crates/cli/src/uv.rs): a read-only open, then its close.
    drop(Store::open_read_only(&p).unwrap());
    let (wal, shm) = (d.path().join("scan.db-wal"), d.path().join("scan.db-shm"));
    assert_eq!(std::fs::metadata(&wal).unwrap().len(), 0, "an empty WAL");
    let shm_bytes = std::fs::read(&shm).unwrap();
    assert!(!shm_bytes.is_empty());
    std::fs::remove_file(&p).unwrap();
    test_hooks::set_bad_stamp("20261202T120000");
    let set = |n: u32, ext: &str| {
        d.path()
            .join(format!("scan.db.bad-20261202T120000-{n}{ext}"))
    };
    std::fs::write(set(1, ""), b"an earlier set").unwrap();
    let s = Store::open(&p).unwrap();
    assert_eq!(pragma(s.conn(), "application_id"), i64::from(SCAN_APP_ID));
    let origins: i64 = s
        .conn()
        .query_row("SELECT count(*) FROM origin", [], |r| r.get(0))
        .unwrap();
    assert_eq!(origins, 0, "a fresh store");
    assert_eq!(std::fs::read(set(1, "")).unwrap(), b"an earlier set");
    assert_eq!(std::fs::read(set(2, "-wal")).unwrap(), b"");
    assert_eq!(std::fs::read(set(2, "-shm")).unwrap(), shm_bytes);
    assert_eq!(
        names(d.path(), "scan.db.bad-"),
        [
            "scan.db.bad-20261202T120000-1",
            "scan.db.bad-20261202T120000-2-shm",
            "scan.db.bad-20261202T120000-2-wal"
        ]
    );
}

/// FS-C124 F2: another process moved the unreadable file away and built a store between this open's diagnosis and
/// its lock. Decided again under the lock, that store is Tessalith's and readable, so it is opened, not moved aside.
#[test]
fn a_store_rebuilt_by_another_process_meanwhile_is_not_moved_aside() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("scan.db");
    std::fs::write(&p, b"unreadable now".repeat(300)).unwrap();
    let away = d.path().join("moved-by-the-other.db");
    let away2 = away.clone();
    test_hooks::set_before_recovery_lock(move |db: &Path| {
        std::fs::rename(db, &away2).unwrap();
        let s = Store::open(db).unwrap();
        s.conn()
            .execute(
                "INSERT INTO origin(kind, name, root, priority, enabled) VALUES (1, 'A', 'C:/mods/A', 1, 1)",
                [],
            )
            .unwrap();
    });
    let s = Store::open(&p).unwrap();
    assert_eq!(names(d.path(), "scan.db.bad-"), Vec::<String>::new());
    let origins: i64 = s
        .conn()
        .query_row("SELECT count(*) FROM origin", [], |r| r.get(0))
        .unwrap();
    assert_eq!(origins, 1, "the other process's store is the one opened");
    assert_eq!(std::fs::read(&away).unwrap(), b"unreadable now".repeat(300));
}

#[test]
fn an_absent_database_is_created_with_its_id() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sub").join("scan.db");
    let s = Store::open(&p).unwrap();
    assert_eq!(pragma(s.conn(), "application_id"), i64::from(SCAN_APP_ID));
    assert_eq!(pragma(s.conn(), "user_version"), SCHEMA_VERSION);
    assert!(names(&d.path().join("sub"), "scan.db.new-").is_empty());
}

#[test]
fn a_valid_foreign_database_arriving_during_creation_is_never_initialised() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("scan.db");
    test_hooks::set_before_publish(|db: &Path| {
        let c = Connection::open(db).unwrap();
        c.execute_batch("CREATE TABLE notes (t TEXT); INSERT INTO notes VALUES ('mine');")
            .unwrap();
    });
    let s = Store::open(&p).unwrap();
    let bad: Vec<PathBuf> = names(d.path(), "scan.db.bad-")
        .iter()
        .map(|n| d.path().join(n))
        .collect();
    assert_eq!(bad.len(), 1, "{bad:?}");
    let c = read_only(&bad[0]);
    assert_eq!(tables(&c), ["notes"]);
    let t: String = c
        .query_row("SELECT t FROM notes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(t, "mine");
    assert_eq!(pragma(&c, "application_id"), 0);
    assert_eq!(pragma(s.conn(), "application_id"), i64::from(SCAN_APP_ID));
}

#[test]
fn the_probe_leaves_a_foreign_wal_in_place() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("src");
    std::fs::create_dir(&src).unwrap();
    let p = d.path().join("scan.db");
    {
        // The writer stays open while its files are copied, so its uncheckpointed WAL is what the copy holds.
        let w = Connection::open(src.join("f.db")).unwrap();
        let _: String = w
            .query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))
            .unwrap();
        w.execute_batch(
            "PRAGMA wal_autocheckpoint = 0; CREATE TABLE notes (t TEXT);
             INSERT INTO notes VALUES ('one'); INSERT INTO notes VALUES ('two');",
        )
        .unwrap();
        std::fs::copy(src.join("f.db"), &p).unwrap();
        std::fs::copy(src.join("f.db-wal"), d.path().join("scan.db-wal")).unwrap();
    }
    let wal = std::fs::read(d.path().join("scan.db-wal")).unwrap();
    assert!(!wal.is_empty());
    let e = open_err(&p);
    assert!(matches!(&e, ScanError::Foreign(f) if f == &p), "{e}");
    assert_eq!(
        std::fs::read(d.path().join("scan.db-wal")).unwrap(),
        wal,
        "the WAL is neither checkpointed nor deleted"
    );
}
