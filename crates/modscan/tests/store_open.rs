//! Note KA: `Store::open` treats whatever is at its path as its own cache. Another version is rebuilt, a file SQLite
//! cannot read is moved aside instead of deleted, and a `-wal` that may hold committed frames is never lost.
use modscan::store::{test_hooks, Store, SCHEMA_VERSION};
use modscan::ScanError;
use rusqlite::Connection;
use std::path::Path;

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
    assert_eq!(pragma(s.conn(), "user_version"), SCHEMA_VERSION);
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

/// A 1.x scan database (schema 8) is rebuilt empty.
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

/// A scan database 2.0 to 3.6.0 wrote: the current schema, without an application id (to 3.2.0) or with "SDCS".
#[test]
fn a_current_database_keeps_its_rows_with_or_without_an_application_id() {
    for id in [0, 0x5344_4353] {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("scan.db");
        drop(Store::open(&p).unwrap());
        {
            let c = Connection::open(&p).unwrap();
            c.pragma_update(None, "application_id", id).unwrap();
            c.execute_batch(
                "INSERT INTO origin(kind, name, root, priority, enabled) VALUES (1, 'A', 'C:/mods/A', 1, 1);",
            )
            .unwrap();
        }
        let s = Store::open(&p).unwrap();
        let origins: i64 = s
            .conn()
            .query_row("SELECT count(*) FROM origin", [], |r| r.get(0))
            .unwrap();
        assert_eq!(origins, 1, "application id {id}");
    }
}

/// No table list has to match: the version alone decides (Note KA).
#[test]
fn a_database_at_another_version_is_rebuilt_whatever_its_tables() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("scan.db");
    {
        let c = Connection::open(&p).unwrap();
        c.execute_batch(
            "CREATE TABLE path (name TEXT, note TEXT); INSERT INTO path VALUES ('a', 'b'); PRAGMA user_version = 7;",
        )
        .unwrap();
    }
    let s = Store::open(&p).unwrap();
    assert_eq!(pragma(s.conn(), "user_version"), SCHEMA_VERSION);
    let paths: i64 = s
        .conn()
        .query_row("SELECT count(*) FROM path", [], |r| r.get(0))
        .unwrap();
    assert_eq!(paths, 0);
}

/// A zero-byte `scan.db`, alone or beside sidecars that hold no committed frames, becomes a store.
#[test]
fn a_zero_byte_database_without_frames_becomes_a_store() {
    for sidecars in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("scan.db");
        std::fs::write(&p, b"").unwrap();
        if sidecars {
            std::fs::write(d.path().join("scan.db-wal"), b"").unwrap();
            std::fs::write(d.path().join("scan.db-shm"), b"index bytes".repeat(50)).unwrap();
        }
        let s = Store::open(&p).unwrap_or_else(|e| panic!("sidecars {sidecars}: {e}"));
        assert_eq!(pragma(s.conn(), "user_version"), SCHEMA_VERSION);
        assert!(tables(s.conn()).contains(&"nif_copy".to_string()));
    }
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
    assert_eq!(pragma(s.conn(), "user_version"), SCHEMA_VERSION);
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
    assert_eq!(pragma(s.conn(), "user_version"), SCHEMA_VERSION);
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
/// its lock. Decided again under the lock, that store is readable, so it is opened, not moved aside.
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
fn an_absent_database_is_created() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sub").join("scan.db");
    let s = Store::open(&p).unwrap();
    assert_eq!(pragma(s.conn(), "user_version"), SCHEMA_VERSION);
}

/// Opens at the same moment, of an absent, a zero-byte and an outdated database, all end with the one built store.
#[test]
fn opens_at_the_same_moment_share_one_store() {
    for round in 0..6 {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("scan.db");
        match round % 3 {
            0 => {}
            1 => std::fs::write(&p, b"").unwrap(),
            _ => Connection::open(&p)
                .unwrap()
                .execute_batch("CREATE TABLE path (a INTEGER); PRAGMA user_version = 8;")
                .unwrap(),
        }
        let go = std::sync::Barrier::new(6);
        std::thread::scope(|s| {
            for _ in 0..6 {
                s.spawn(|| {
                    go.wait();
                    let s = Store::open(&p).unwrap_or_else(|e| panic!("round {round}: {e}"));
                    assert_eq!(pragma(s.conn(), "user_version"), SCHEMA_VERSION);
                    assert!(tables(s.conn()).contains(&"nif_copy".to_string()));
                });
            }
        });
        assert_eq!(names(d.path(), "scan.db.bad-"), Vec::<String>::new());
    }
}

/// bug-261: what a scan's open says about the store: `NotStarted` only while nothing was moved.
#[cfg(windows)]
#[test]
fn an_open_to_scan_says_whether_the_store_is_as_it_was() {
    use modscan::{store::Store, ScanError};
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    // A folder where the database belongs.
    let r = Store::open_to_scan(d.path()).err();
    assert!(matches!(r, Some(ScanError::NotStarted(_))), "{r:?}");
    // No database and another's lock.
    let db = d.path().join("scan.db");
    let held = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(d.path().join("scan.lock"))
        .unwrap();
    let r = Store::open_to_scan(&db).err();
    assert!(matches!(r, Some(ScanError::Busy)), "{r:?}");
    drop(held);
    // No database, and a lock file that can't be opened.
    std::fs::remove_file(d.path().join("scan.lock")).unwrap();
    std::fs::create_dir(d.path().join("scan.lock")).unwrap();
    let r = Store::open_to_scan(&db).err();
    assert!(matches!(r, Some(ScanError::NotStarted(_))), "{r:?}");
    std::fs::remove_dir(d.path().join("scan.lock")).unwrap();
    // An unreadable database that another program won't let go: the move aside began.
    std::fs::write(&db, [7u8; 4096]).unwrap();
    let _held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1 | 2)
        .open(&db)
        .unwrap();
    let r = Store::open_to_scan(&db).err();
    assert!(matches!(r, Some(ScanError::Io(_))), "{r:?}");
}

/// bug-261: a scan's open says when the store that was there is gone.
#[test]
fn an_open_to_scan_says_when_it_replaced_a_store() {
    use modscan::store::Store;
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("scan.db");
    let replaced = || Store::open_to_scan(&db).unwrap().replaced();
    assert!(!replaced(), "no file was there");
    assert!(!replaced(), "this version's");
    Store::open(&db)
        .unwrap()
        .conn()
        .execute_batch("PRAGMA user_version = 1")
        .unwrap();
    assert!(replaced(), "another version's");
    std::fs::write(&db, [7u8; 4096]).unwrap();
    assert!(replaced(), "unreadable");
}
