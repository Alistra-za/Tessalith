// crates/modscan/tests/scan.rs
mod common;
use common::instance_fixture;
use modscan::mo2::Instance;
use modscan::scan::{run, Source};
use modscan::store::Store;
use std::sync::atomic::AtomicBool;

fn put(root: &std::path::Path, rel: &str, bytes: Option<&[u8]>) {
    let fixture = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../nif/tests/fixtures/TestNifFile_Skinned_SE.nif"
    ))
    .unwrap();
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes.unwrap_or(&fixture)).unwrap();
}

fn go(d: &tempfile::TempDir, procs: Vec<String>) -> (Store, modscan::scan::Report) {
    let inst = Instance::load(d.path(), None).unwrap();
    let mut store = Store::open(&d.path().join("scan.db")).unwrap();
    let r = run(
        &Source::Mo2(inst),
        &mut store,
        &AtomicBool::new(false),
        &|_| {},
        &move || procs.clone(),
    )
    .unwrap();
    (store, r)
}

#[test]
fn winner_and_source_with_pgpatcher_output() {
    let d = instance_fixture("+PGP\n+A\n");
    std::fs::create_dir_all(d.path().join("mods/PGP")).unwrap();
    put(d.path(), "mods/A/meshes/x.nif", None);
    put(d.path(), "mods/PGP/meshes/x.nif", None);
    put(d.path(), "mods/PGP/PGPatcher.esp", Some(b"e"));
    put(
        d.path(),
        "mods/PGP/ParallaxGen_Diff.json",
        Some(br#"{"meshes\\x.nif":{"crc32original":1,"crc32patched":1}}"#),
    );
    let (store, r) = go(&d, vec![]);
    assert!(!r.tainted);
    assert_eq!(r.pgp.len(), 1);
    let mods = store.mods().unwrap();
    let a = mods.iter().find(|m| m.name == "A").unwrap();
    let nifs = store.nifs_of(a.id).unwrap();
    assert_eq!(nifs[0].status_label(), "Patched by PGPatcher (in game)");
}

/// Another window keeps its answers while the database file's date and size stay, and a commit alone goes to the
/// `-wal` beside it.
#[test]
fn a_scan_beside_an_open_reader_writes_the_database_file() {
    let d = instance_fixture("+A\n");
    put(d.path(), "mods/A/meshes/x.nif", None);
    drop(go(&d, vec![]));
    let db = d.path().join("scan.db");
    let reader = Store::open_read_only(&db).unwrap();
    assert_eq!(reader.winners().unwrap().len(), 1);
    let old = std::time::SystemTime::UNIX_EPOCH;
    let file = std::fs::File::options().write(true).open(&db).unwrap();
    file.set_modified(old).unwrap();
    drop(file);
    drop(go(&d, vec![]));
    assert_ne!(std::fs::metadata(&db).unwrap().modified().unwrap(), old);
}

/// A scan that didn't complete leaves the store with nothing to read, so no window must take it for news.
#[test]
fn an_unfinished_scan_leaves_the_database_file_alone() {
    let d = instance_fixture("+A\n");
    put(d.path(), "mods/A/meshes/x.nif", None);
    drop(go(&d, vec![]));
    let db = d.path().join("scan.db");
    let reader = Store::open_read_only(&db).unwrap();
    assert_eq!(reader.winners().unwrap().len(), 1);
    let old = std::time::SystemTime::UNIX_EPOCH;
    // A run with `cancel`, with PGPatcher starting after the first look when `late`; did it write the file?
    let writes = |store: &mut Store, cancel: bool, late: bool| {
        let file = std::fs::File::options().write(true).open(&db).unwrap();
        file.set_modified(old).unwrap();
        drop(file);
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let r = run(
            &Source::Mo2(Instance::load(d.path(), None).unwrap()),
            store,
            &AtomicBool::new(cancel),
            &|_| {},
            &|| match calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
                0 => vec![],
                _ if late => vec!["pgtools.exe".into()],
                _ => vec![],
            },
        );
        (
            std::fs::metadata(&db).unwrap().modified().unwrap() != old,
            r,
        )
    };
    let mut store = Store::open(&db).unwrap();
    let (cancelled, r) = writes(&mut store, true, false);
    assert!(matches!(r, Err(modscan::ScanError::Cancelled)));
    store
        .conn()
        .execute_batch("CREATE TRIGGER boom BEFORE INSERT ON nif_winner BEGIN SELECT RAISE(ABORT, 'boom'); END")
        .unwrap();
    let (failed, r) = writes(&mut store, false, false);
    assert!(matches!(r, Err(modscan::ScanError::Db(_))));
    store.conn().execute_batch("DROP TRIGGER boom").unwrap();
    let (tainted, r) = writes(&mut store, false, true);
    assert!(r.unwrap().tainted);
    assert_eq!((cancelled, failed, tainted), (false, false, false));
    let (completed, r) = writes(&mut store, false, false);
    assert!(completed && !r.unwrap().tainted);
}

#[test]
fn pgp_running_blocks_scan() {
    let d = instance_fixture("+A\n");
    put(d.path(), "mods/A/meshes/x.nif", None);
    let inst = Instance::load(d.path(), None).unwrap();
    let mut store = Store::open(&d.path().join("scan.db")).unwrap();
    let r = run(
        &Source::Mo2(inst),
        &mut store,
        &AtomicBool::new(false),
        &|_| {},
        &|| vec!["pgpatcher.exe".into()],
    );
    assert!(matches!(r, Err(modscan::ScanError::PgpRunning)));
}

#[test]
fn pgp_started_mid_scan_taints_result() {
    let d = instance_fixture("+PGP\n+A\n");
    put(d.path(), "mods/A/meshes/x.nif", None);
    put(d.path(), "mods/PGP/meshes/x.nif", None);
    put(d.path(), "mods/PGP/PGPatcher.esp", Some(b"e"));
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let inst = Instance::load(d.path(), None).unwrap();
    let mut store = Store::open(&d.path().join("scan.db")).unwrap();
    let r = run(
        &Source::Mo2(inst),
        &mut store,
        &AtomicBool::new(false),
        &|_| {},
        &|| {
            if calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                vec![]
            } else {
                vec!["pgtools.exe".into()]
            }
        },
    )
    .unwrap();
    assert!(r.tainted);
    let pgp = store
        .mods()
        .unwrap()
        .into_iter()
        .find(|m| m.name == "PGP")
        .unwrap();
    assert!(
        store.nifs_of(pgp.id).unwrap().is_empty(),
        "derived rows from a tainted run must not be committed"
    );
}

#[test]
fn not_skyrim_and_le_are_counted_not_fatal() {
    let d = instance_fixture("+A\n");
    put(
        d.path(),
        "mods/A/meshes/fo4.nif",
        Some(
            &std::fs::read(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../nif/tests/fixtures/TestNifFile_Skinned_FO4.nif"
            ))
            .unwrap(),
        ),
    );
    put(
        d.path(),
        "mods/A/meshes/le.nif",
        Some(
            &std::fs::read(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../nif/tests/fixtures/TestNifFile_Animated_LE.nif"
            ))
            .unwrap(),
        ),
    );
    put(d.path(), "mods/A/meshes/empty.nif", Some(b""));
    let (_, r) = go(&d, vec![]);
    assert_eq!(r.not_skyrim, 1);
    assert_eq!(r.le_meshes, 1);
    assert_eq!(r.problems.len(), 1);
}

#[test]
fn rescan_reuses_unchanged_copies() {
    let d = instance_fixture("+A\n");
    put(d.path(), "mods/A/meshes/x.nif", None);
    let (_, r1) = go(&d, vec![]);
    let (_, r2) = go(&d, vec![]);
    assert_eq!((r1.parsed, r2.parsed, r2.reused), (1, 0, 1));
}

// ---- additional coverage (beyond the brief) ----

fn mod_id(store: &Store, name: &str) -> i64 {
    store
        .mods()
        .unwrap()
        .into_iter()
        .find(|m| m.name == name)
        .unwrap()
        .id
}

#[test]
fn patched_in_game_follows_the_source_winner_even_when_the_diff_names_a_deeper_copy() {
    // B sits between PGP and A, so B is the source winner whatever hash the diff holds (no stale check).
    let d = instance_fixture("+PGP\n+B\n+A\n");
    put(d.path(), "mods/A/meshes/x.nif", None);
    let mut b = std::fs::read(d.path().join("mods/A/meshes/x.nif")).unwrap();
    b.push(0); // different bytes (a file-length failure, still a copy)
    put(d.path(), "mods/B/meshes/x.nif", Some(&b));
    put(d.path(), "mods/PGP/meshes/x.nif", None);
    put(d.path(), "mods/PGP/PGPatcher.esp", Some(b"e"));
    put(
        d.path(),
        "mods/PGP/ParallaxGen_Diff.json",
        Some(br#"{"meshes\\x.nif":{"crc32original":1,"crc32patched":1}}"#),
    );
    let (store, _) = go(&d, vec![]);
    let bn = &store.nifs_of(mod_id(&store, "B")).unwrap()[0];
    assert!(bn.patched_in_game);
    let an = &store.nifs_of(mod_id(&store, "A")).unwrap()[0];
    assert_eq!(an.status_label(), "Overridden");
    assert_eq!(an.overridden_by.as_deref(), Some("B"));
    let pn = &store.nifs_of(mod_id(&store, "PGP")).unwrap()[0];
    assert!(pn.wins && pn.derived);
    assert_eq!(pn.n_copies, 3);
}

#[test]
fn dups_are_derived_and_overwrite_only_derives_listed_paths() {
    let d = instance_fixture("+A\n");
    put(d.path(), "mods/A/meshes/x.nif", None);
    put(d.path(), "mods/A/meshes/y.nif", None);
    put(d.path(), "overwrite/meshes/_pgpatcher_dups/1/x.nif", None);
    put(d.path(), "overwrite/meshes/y.nif", None); // ordinary overwrite file
    put(d.path(), "overwrite/PGPatcher.esp", Some(b"e"));
    let (store, r) = go(&d, vec![]);
    assert_eq!(r.pgp.len(), 1);
    assert_eq!(r.pgp[0].state, modscan::store::DerivedState::InOverwrite);
    let ow = store
        .mods()
        .unwrap()
        .into_iter()
        .find(|m| m.name == "overwrite")
        .unwrap();
    assert!(!ow.derived);
    let rows = store.nifs_of(ow.id).unwrap();
    let dup = rows
        .iter()
        .find(|n| n.path.contains("_pgpatcher_dups"))
        .unwrap();
    assert!(dup.derived);
    let y = rows.iter().find(|n| n.path == "meshes/y.nif").unwrap();
    assert!(!y.derived && y.wins);
    let ay = store
        .nifs_of(mod_id(&store, "A"))
        .unwrap()
        .into_iter()
        .find(|n| n.path == "meshes/y.nif")
        .unwrap();
    assert_eq!(ay.overridden_by.as_deref(), Some("overwrite"));
}

/// Trace 2026-10-22 #3: a PGPatcher-listed mesh in overwrite is a derived copy for `copies_of_path` too (the copy
/// flag, not the origin's, which overwrite never has).
#[test]
fn copies_of_path_marks_pgpatcher_output_in_overwrite_derived() {
    let d = instance_fixture("+A\n");
    put(d.path(), "mods/A/meshes/x.nif", None);
    put(d.path(), "overwrite/meshes/x.nif", None);
    put(d.path(), "overwrite/PGPatcher.esp", Some(b"e"));
    put(
        d.path(),
        "overwrite/ParallaxGen_Diff.json",
        Some(br#"{"meshes\\x.nif":{"crc32original":1,"crc32patched":2}}"#),
    );
    let (store, _) = go(&d, vec![]);
    let ow = mod_id(&store, "overwrite");
    let row = &store.nifs_of(ow).unwrap()[0];
    assert!(row.derived, "the scan marks the copy derived");
    let c = store.copies_of_path("meshes/x.nif").unwrap();
    let names: Vec<(&str, bool)> = c.iter().map(|c| (c.origin.as_str(), c.derived)).collect();
    assert_eq!(names, [("overwrite", true), ("A", false)]);
}

/// 2.0 debloat (Note GJ7): MO2 separators are not stored (nothing showed them since Note GC1).
#[test]
fn separators_are_not_origins() {
    let d = instance_fixture("+B\n-Sep_separator\n+A\n");
    let (store, _) = go(&d, vec![]);
    let mods = store.mods().unwrap();
    assert!(mods.iter().any(|m| m.name == "A"), "{mods:?}");
    assert!(
        !mods.iter().any(|m| m.name.ends_with("_separator")),
        "{mods:?}"
    );
}

#[test]
fn shapes_textures_and_texset_dedup() {
    let d = instance_fixture("+B\n+A\n");
    put(d.path(), "mods/A/meshes/x.nif", None);
    put(d.path(), "mods/B/meshes/x.nif", None);
    let (store, _) = go(&d, vec![]);
    let a = &store.nifs_of(mod_id(&store, "A")).unwrap()[0];
    let shapes = store.shapes_of(a.copy_id).unwrap();
    assert!(!shapes.is_empty());
    let lit = shapes
        .iter()
        .find(|s| s.shader_kind == 1)
        .expect("a lighting shape");
    assert!(lit
        .params
        .as_deref()
        .is_some_and(|p| p.contains("uv_scale")));
    let tex = lit
        .textures
        .iter()
        .flatten()
        .next()
        .expect("a texture slot")
        .clone();
    let users = store.users_of_texture(&tex).unwrap();
    assert!(users.iter().any(|(n, _, k)| n == "meshes/x.nif" && *k == 1));
    // Two identical copies share texture sets, including sets with empty slots.
    let sets: i64 = store
        .conn()
        .query_row("SELECT count(*) FROM texset", [], |r| r.get(0))
        .unwrap();
    let used: i64 = store
        .conn()
        .query_row("SELECT count(DISTINCT texset_id) FROM shape", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(sets, used);
}

#[test]
fn removed_files_are_deleted_and_cancel_stops() {
    let d = instance_fixture("+A\n");
    put(d.path(), "mods/A/meshes/x.nif", None);
    put(d.path(), "mods/A/meshes/y.nif", None);
    go(&d, vec![]);
    std::fs::remove_file(d.path().join("mods/A/meshes/y.nif")).unwrap();
    let (store, r) = go(&d, vec![]);
    assert_eq!((r.nifs, r.reused), (1, 1));
    assert_eq!(store.nifs_of(mod_id(&store, "A")).unwrap().len(), 1);
    put(d.path(), "mods/A/meshes/z.nif", None);
    let inst = Instance::load(d.path(), None).unwrap();
    let mut store = Store::open(&d.path().join("scan.db")).unwrap();
    let r = run(
        &Source::Mo2(inst),
        &mut store,
        &AtomicBool::new(true),
        &|_| {},
        &|| vec![],
    );
    assert!(matches!(r, Err(modscan::ScanError::Cancelled)));
}

/// A read failure (here: the file held open with no sharing) is not cached; the next scan re-reads it.
#[cfg(windows)]
#[test]
fn read_failure_is_retried_next_scan() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = instance_fixture("+A\n");
    put(d.path(), "mods/A/meshes/x.nif", None);
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(d.path().join("mods/A/meshes/x.nif"))
        .unwrap();
    let (_, r1) = go(&d, vec![]);
    assert_eq!((r1.parsed, r1.problems.len()), (1, 1), "{:?}", r1.problems);
    drop(lock);
    let (store, r2) = go(&d, vec![]);
    assert_eq!((r2.parsed, r2.reused, r2.problems.len()), (1, 0, 0));
    let a = &store.nifs_of(mod_id(&store, "A")).unwrap()[0];
    assert!(a.problem.is_none());
    assert!(!store.shapes_of(a.copy_id).unwrap().is_empty());
}

#[test]
fn folder_source_scans_one_origin() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "Loose/meshes/x.nif", None);
    let mut store = Store::open(&d.path().join("scan.db")).unwrap();
    let r = run(
        &Source::Folder(d.path().join("Loose")),
        &mut store,
        &AtomicBool::new(false),
        &|_| {},
        &|| vec![],
    )
    .unwrap();
    assert_eq!((r.nifs, r.parsed), (1, 1));
    let m = store.mods().unwrap();
    assert_eq!(m.len(), 1);
    assert_eq!(store.nifs_of(m[0].id).unwrap()[0].status_label(), "Wins");
}

/// Owner-instance smoke run (plan step 5). Read-only on the instance; writes only %TEMP%\sdc-scan-smoke.db.
#[cfg(windows)]
#[test]
#[ignore = "needs SDC_ACHERUS (the owner's MO2 instance)"]
fn owner_smoke() {
    let Some(root) = std::env::var_os("SDC_ACHERUS").map(std::path::PathBuf::from) else {
        println!("skipped: set SDC_ACHERUS");
        return;
    };
    let root = root.as_path();
    if !root.join("ModOrganizer.ini").is_file() {
        println!("owner_smoke: {} not found, skipping", root.display());
        return;
    }
    let db = std::env::temp_dir().join("sdc-scan-smoke.db");
    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", db.display()));
    }
    let inst = Instance::load(root, None).unwrap();
    let mut store = Store::open(&db).unwrap();
    let t = std::time::Instant::now();
    let r = run(
        &Source::Mo2(inst),
        &mut store,
        &AtomicBool::new(false),
        &|_| {},
        &modscan::win::process_names,
    )
    .unwrap();
    let el = t.elapsed();
    println!(
        "report: nifs={} parsed={} reused={} problems={} not_skyrim={} le_meshes={} tainted={} missing_mods={:?}",
        r.nifs,
        r.parsed,
        r.reused,
        r.problems.len(),
        r.not_skyrim,
        r.le_meshes,
        r.tainted,
        r.missing_mods
    );
    println!("pgp: {:?}", r.pgp);
    for p in r.problems.iter().take(10) {
        println!("problem: {p:?}");
    }
    println!("elapsed: {:.1}s", el.as_secs_f64());
    println!("phase_ms: {:?}", r.phase_ms);
    println!("notes: {:?}", r.notes);
    let c = store.conn();
    let q = |sql: &str| -> i64 { c.query_row(sql, [], |r| r.get(0)).unwrap() };
    let w = q("SELECT count(*) FROM nif_winner");
    let from =
        "FROM nif_winner w JOIN nif_copy n ON n.id = w.copy_id JOIN origin o ON o.id = n.origin_id";
    let pg = q(&format!(
        "SELECT count(*) {from} WHERE o.name = 'ParallaxGen_Output'"
    ));
    let loose_w = q(&format!("SELECT count(*) {from} WHERE o.kind IN (0, 1, 2)"));
    println!(
        "game winners: {w} (loose {loose_w}); ParallaxGen_Output: {pg} = {:.1}% of all, {:.1}% of loose",
        100.0 * pg as f64 / w.max(1) as f64,
        100.0 * pg as f64 / loose_w.max(1) as f64
    );
    println!(
        "bsa origins: {}; tex_raw rows: {}; shapes: {}; tex winners: {}",
        q("SELECT count(*) FROM origin WHERE kind = 4 AND enabled = 1"),
        q("SELECT count(*) FROM tex_raw"),
        q("SELECT count(*) FROM shape"),
        q("SELECT count(*) FROM tex_winner")
    );
}

fn folder_run(store: &mut Store, dir: &std::path::Path) -> modscan::scan::Report {
    run(
        &Source::Folder(dir.to_path_buf()),
        store,
        &AtomicBool::new(false),
        &|_| {},
        &|| vec![],
    )
    .unwrap()
}

/// I5 (a): a Folder scan between two MO2 scans neither deletes nor re-parses the MO2 cache.
#[test]
fn folder_scan_does_not_wipe_mo2_cache() {
    let d = instance_fixture("+B\n+A\n");
    put(d.path(), "mods/A/meshes/x.nif", None);
    put(d.path(), "mods/B/meshes/y.nif", None);
    let (store, r1) = go(&d, vec![]);
    assert_eq!(r1.parsed, 2);
    drop(store);
    let other = tempfile::tempdir().unwrap();
    put(other.path(), "Loose/meshes/z.nif", None);
    let mut store = Store::open(&d.path().join("scan.db")).unwrap();
    let rf = folder_run(&mut store, &other.path().join("Loose"));
    assert_eq!(rf.parsed, 1);
    // the view is the last run: only the folder origin is listed
    let names: Vec<String> = store.mods().unwrap().into_iter().map(|m| m.name).collect();
    assert_eq!(names, ["Loose"]);
    drop(store);
    let (store, r2) = go(&d, vec![]);
    assert_eq!((r2.parsed, r2.reused), (0, 2));
    assert!(store.mods().unwrap().iter().all(|m| m.name != "Loose"));
    assert_eq!(store.nifs_of(mod_id(&store, "A")).unwrap().len(), 1);
}

/// I5 (b): a mod disabled in modlist.txt is hidden, and its copies are reused when it is re-enabled.
#[test]
fn disabled_mod_is_hidden_and_reused_when_reenabled() {
    let d = instance_fixture("+B\n+A\n");
    put(d.path(), "mods/A/meshes/x.nif", None);
    put(d.path(), "mods/B/meshes/x.nif", None);
    let (store, _) = go(&d, vec![]);
    let b_id = mod_id(&store, "B");
    drop(store);
    let modlist = d.path().join("profiles/Default/modlist.txt");
    std::fs::write(&modlist, "-B\n+A\n").unwrap();
    let (store, r) = go(&d, vec![]);
    assert_eq!((r.nifs, r.parsed, r.reused), (1, 0, 1));
    assert!(store.mods().unwrap().iter().all(|m| m.name != "B"));
    assert!(store.nifs_of(b_id).unwrap().is_empty(), "hidden origin");
    let a = &store.nifs_of(mod_id(&store, "A")).unwrap()[0];
    assert!(a.wins);
    drop(store);
    std::fs::write(&modlist, "+B\n+A\n").unwrap();
    let (store, r) = go(&d, vec![]);
    assert_eq!((r.parsed, r.reused), (0, 2));
    assert!(store.nifs_of(mod_id(&store, "B")).unwrap()[0].wins);
}

#[test]
fn report_has_phase_timings() {
    let d = instance_fixture(
        "+A
",
    );
    put(d.path(), "mods/A/meshes/x.nif", None);
    let (_, r) = go(&d, vec![]);
    let names: Vec<&str> = r.phase_ms.iter().map(|p| p.0).collect();
    assert_eq!(
        names,
        ["origins", "walk", "parse", "write", "resolve", "textures", "plugins"]
    );
    // the fixture profile has no INI and the game folder no Skyrim_Default.ini: a note, not a problem
    assert_eq!(r.notes.len(), 1, "{:?}", r.notes);
    assert!(r.problems.is_empty(), "{:?}", r.problems);
}

/// Manual check of the shell Documents lookup (prints the folder; reads nothing in it).
#[cfg(windows)]
#[test]
#[ignore = "manual check: needs a Windows user session with a Documents folder, and prints it"]
fn documents_dir_resolves() {
    let d = modscan::win::documents_dir().expect("FOLDERID_Documents");
    println!("documents: {}", d.display());
    assert!(d.is_dir());
}

/// Scan speed spec §2 step 1: cold then warm scan of the owner instance, with phase and sub-timers. Read-only on the
/// instance; the store is a temp file, never the real scan.db.
/// `SDC_ACHERUS='<your MO2 instance>' cargo test -p modscan --release --test scan owner_timing -- --ignored --nocapture`
#[test]
#[ignore = "needs SDC_ACHERUS (the owner's MO2 instance)"]
fn owner_timing() {
    let root = std::path::PathBuf::from(
        std::env::var("SDC_ACHERUS").expect("set SDC_ACHERUS to the MO2 instance root"),
    );
    let db = tempfile::tempdir().unwrap();
    let path = db.path().join("scan.db");
    let mut store = Store::open(&path).unwrap();
    #[cfg(windows)]
    let procs = modscan::win::process_names;
    #[cfg(not(windows))]
    let procs = || -> Vec<String> { vec![] };
    for pass in ["cold", "warm"] {
        let inst = Instance::load(&root, None).unwrap();
        let t = std::time::Instant::now();
        let r = run(
            &Source::Mo2(inst),
            &mut store,
            &AtomicBool::new(false),
            &|_| {},
            &procs,
        )
        .unwrap();
        // A tainted run skipped resolve: its numbers are not comparable; rerun when PGPatcher is closed.
        println!(
            "{pass}: nifs={} parsed={} reused={} tainted={} elapsed {:.1} s",
            r.nifs,
            r.parsed,
            r.reused,
            r.tainted,
            t.elapsed().as_secs_f64()
        );
        println!("{pass}: phase_ms {:?}", r.phase_ms);
    }
    let q = |sql: &str| -> i64 { store.conn().query_row(sql, [], |r| r.get(0)).unwrap() };
    println!(
        "derived copies {}, BSA copies {}, shapes {}, paths {}, texsets {}",
        q("SELECT count(*) FROM nif_copy WHERE is_derived = 1"),
        q("SELECT count(*) FROM nif_copy c JOIN origin o ON o.id = c.origin_id WHERE o.kind = 4"),
        q("SELECT count(*) FROM shape"),
        q("SELECT count(*) FROM path"),
        q("SELECT count(*) FROM texset")
    );
    let wal = std::fs::metadata(format!("{}-wal", path.display())).map_or(0, |m| m.len());
    let t = std::time::Instant::now();
    store
        .conn()
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .unwrap();
    println!(
        "wal before checkpoint {} MB; checkpoint {} ms",
        wal >> 20,
        t.elapsed().as_millis()
    );
}

/// A3 (audit 1): a run cancelled mid-parse leaves the read lists empty, not the previous run's winners.
#[test]
fn cancelled_run_leaves_read_lists_empty_until_a_scan_completes() {
    let d = instance_fixture("+B\n+A\n");
    put(d.path(), "mods/A/meshes/x.nif", None);
    put(d.path(), "mods/B/meshes/x.nif", None);
    go(&d, vec![]);
    // Mod list changes (B off, C on) and the scan is cancelled when parsing starts.
    // More new files than one parse chunk, so the cancel (set on the first "parse" report) lands before the end.
    for i in 0..600 {
        put(d.path(), &format!("mods/C/meshes/c{i}.nif"), None);
    }
    std::fs::write(
        d.path().join("profiles/Default/modlist.txt"),
        "-B\n+C\n+A\n",
    )
    .unwrap();
    let inst = Instance::load(d.path(), None).unwrap();
    let mut store = Store::open(&d.path().join("scan.db")).unwrap();
    let cancel = AtomicBool::new(false);
    let r = run(
        &Source::Mo2(inst),
        &mut store,
        &cancel,
        &|p| {
            if p.phase == "parse" {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        },
        &|| vec![],
    );
    assert!(matches!(r, Err(modscan::ScanError::Cancelled)));
    assert!(
        store.mods().unwrap().is_empty(),
        "no origin is part of a cancelled run"
    );
    for id in 1..=4 {
        assert!(store.nifs_of(id).unwrap().is_empty());
    }
    drop(store);
    let (store, _) = go(&d, vec![]);
    let names: Vec<_> = store.mods().unwrap().into_iter().map(|m| m.name).collect();
    assert!(names.contains(&"C".to_string()) && !names.contains(&"B".to_string()));
    assert!(store.nifs_of(mod_id(&store, "A")).unwrap()[0].wins);
}

/// Review focus 1: a store error on the writer thread ends the scan with that error instead of hanging the parser.
/// 2,561 one-byte files span 6 chunks, so the parser is still sending when the writer dies.
#[test]
fn a_writer_failure_ends_the_scan_with_its_error() {
    let d = instance_fixture("+A\n");
    for i in 0..2561 {
        put(d.path(), &format!("mods/A/meshes/x{i}.nif"), Some(&[0]));
    }
    let root = d.path().to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let inst = Instance::load(&root, None).unwrap();
        let mut store = Store::open(&root.join("scan.db")).unwrap();
        store
            .conn()
            .execute_batch("CREATE TRIGGER boom BEFORE INSERT ON nif_copy BEGIN SELECT RAISE(ABORT, 'boom'); END")
            .unwrap();
        let r = run(
            &Source::Mo2(inst),
            &mut store,
            &AtomicBool::new(false),
            &|_| {},
            &|| vec![],
        );
        let _ = tx.send(r.map(|_| ()).map_err(|e| format!("{e:?}")));
    });
    let r = rx
        .recv_timeout(std::time::Duration::from_secs(120))
        .expect("run hung after a writer error");
    assert!(
        r.as_ref()
            .is_err_and(|e| e.contains("Db") && e.contains("boom")),
        "{r:?}"
    );
}

/// F-4: a run that fails after derived copies were staged leaves no pending rows, and the next run on the same store
/// does not commit the vanished derived copy.
#[test]
fn a_failed_run_discards_staged_derived_copies() {
    let d = instance_fixture(
        "+PGP
+A
",
    );
    put(d.path(), "mods/A/meshes/x.nif", None);
    put(d.path(), "mods/PGP/meshes/x.nif", None);
    put(d.path(), "mods/PGP/PGPatcher.esp", Some(b"e"));
    put(
        d.path(),
        "mods/PGP/ParallaxGen_Diff.json",
        Some(br#"{"meshes\x.nif":{"crc32original":1,"crc32patched":1}}"#),
    );
    let mut store = Store::open(&d.path().join("scan.db")).unwrap();
    let scan = |store: &mut Store| {
        let inst = Instance::load(d.path(), None).unwrap();
        run(
            &Source::Mo2(inst),
            store,
            &AtomicBool::new(false),
            &|_| {},
            &|| vec![],
        )
    };
    let count = |store: &Store, sql: &str| -> i64 {
        store.conn().query_row(sql, [], |r| r.get(0)).unwrap()
    };
    store
        .conn()
        .execute_batch(
            "CREATE TRIGGER boom BEFORE INSERT ON nif_copy WHEN NEW.is_derived = 1 BEGIN SELECT RAISE(ABORT, 'boom'); END",
        )
        .unwrap();
    let r = scan(&mut store);
    assert!(
        r.as_ref().is_err_and(|e| format!("{e:?}").contains("boom")),
        "{r:?}"
    );
    assert_eq!(count(&store, "SELECT count(*) FROM pending_derived"), 0);
    store.conn().execute_batch("DROP TRIGGER boom").unwrap();
    std::fs::remove_file(d.path().join("mods/PGP/meshes/x.nif")).unwrap();
    scan(&mut store).unwrap();
    assert_eq!(
        count(&store, "SELECT count(*) FROM nif_copy WHERE is_derived = 1"),
        0
    );
}

/// Audit 17: a second scan on the same store is refused while the first runs; the lock is gone after any outcome.
#[cfg(windows)]
#[test]
fn second_scan_on_the_same_store_is_busy_and_the_lock_is_released() {
    let d = instance_fixture("+A\n");
    put(d.path(), "mods/A/meshes/x.nif", None);
    let db = d.path().join("scan.db");
    let attempt = |cancel: bool, progress: &dyn Fn(modscan::scan::Progress)| {
        let inst = Instance::load(d.path(), None).unwrap();
        let mut store = Store::open(&db).unwrap();
        run(
            &Source::Mo2(inst),
            &mut store,
            &AtomicBool::new(cancel),
            progress,
            &|| vec![],
        )
    };
    let inner = std::cell::RefCell::new(Vec::new());
    let r = attempt(false, &|_| {
        let r = attempt(false, &|_| {});
        inner
            .borrow_mut()
            .push(matches!(r, Err(modscan::ScanError::Busy)));
    });
    assert!(r.is_ok(), "{r:?}");
    let inner = inner.into_inner();
    assert!(!inner.is_empty() && inner.iter().all(|b| *b), "{inner:?}");
    let store = Store::open(&db).unwrap();
    assert_eq!(store.nifs_of(mod_id(&store, "A")).unwrap().len(), 1);
    // Released after a cancel (a new file forces real work) and after an error.
    put(d.path(), "mods/A/meshes/z.nif", None);
    assert!(matches!(
        attempt(true, &|_| {}),
        Err(modscan::ScanError::Cancelled)
    ));
    let inst = Instance::load(d.path(), None).unwrap();
    let mut s = Store::open(&db).unwrap();
    let r = run(
        &Source::Mo2(inst),
        &mut s,
        &AtomicBool::new(false),
        &|_| {},
        &|| vec!["pgpatcher.exe".into()],
    );
    assert!(matches!(r, Err(modscan::ScanError::PgpRunning)));
    assert!(attempt(false, &|_| {}).is_ok());
}

/// Trace-debug #36: a tainted run (PGPatcher started mid-scan) must not read the previous run's winners.
#[test]
fn tainted_run_does_not_keep_previous_winners() {
    let d = instance_fixture("+A\n");
    put(d.path(), "mods/A/meshes/x.nif", None);
    let (_, r) = go(&d, vec![]);
    assert!(!r.tainted);
    std::fs::write(d.path().join("profiles/Default/modlist.txt"), "+B\n-A\n").unwrap();
    put(d.path(), "mods/B/meshes/x.nif", None);
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let inst = Instance::load(d.path(), None).unwrap();
    let mut store = Store::open(&d.path().join("scan.db")).unwrap();
    let r = run(
        &Source::Mo2(inst),
        &mut store,
        &AtomicBool::new(false),
        &|_| {},
        &|| {
            if calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                vec![]
            } else {
                vec!["pgtools.exe".into()]
            }
        },
    )
    .unwrap();
    assert!(r.tainted);
    let b = store
        .mods()
        .unwrap()
        .into_iter()
        .find(|m| m.name == "B")
        .unwrap();
    let nifs = store.nifs_of(b.id).unwrap();
    assert_eq!(nifs.len(), 1);
    assert_eq!(nifs[0].overridden_by, None, "{:?}", nifs[0]);
}

/// Trace 2026-11-04 #52: an SSE file with an implausible block count is a failed parse, not a non-Skyrim file.
#[test]
fn too_many_blocks_on_an_sse_file_is_a_failure_not_not_skyrim() {
    let d = instance_fixture("+A\n");
    let mut b = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../nif/tests/fixtures/TestNifFile_Skinned_SE.nif"
    ))
    .unwrap();
    let at = nif::header::Header::parse(&b).unwrap().nblocks_at;
    b[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    put(d.path(), "mods/A/meshes/huge.nif", Some(&b));
    let (_, r) = go(&d, vec![]);
    assert_eq!(r.not_skyrim, 0);
    assert_eq!(r.problems.len(), 1, "{:?}", r.problems);
    assert!(r.problems[0].1.contains("block count"), "{:?}", r.problems);
}

/// Q144: Cancel is noticed during the walk, not only when there is something to parse.
#[test]
fn a_cancel_during_the_walk_stops_an_unchanged_rescan() {
    let d = instance_fixture("+A\n");
    put(d.path(), "mods/A/meshes/x.nif", None);
    let (mut store, _) = go(&d, vec![]);
    let src = Source::Mo2(Instance::load(d.path(), None).unwrap());
    let cancel = AtomicBool::new(false);
    let after = std::cell::RefCell::new(vec![]);
    let r = run(
        &src,
        &mut store,
        &cancel,
        &|p| {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                after.borrow_mut().push(p.phase);
            }
            if p.phase == "walk" {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        },
        &|| vec![],
    );
    assert!(matches!(r, Err(modscan::ScanError::Cancelled)), "{r:?}");
    assert!(after.borrow().is_empty(), "{:?}", after.borrow());
}

/// P75: an unreadable Diff in overwrite means PGPatcher's meshes there pass for ordinary ones, so it is said.
#[test]
fn an_unreadable_diff_in_overwrite_is_noted() {
    let d = instance_fixture("+A\n");
    put(
        d.path(),
        "overwrite/ParallaxGen_Diff.json",
        Some(b"not json"),
    );
    let (_, r) = go(&d, vec![]);
    let said = |n: &String| n.contains("overwrite") && n.contains("ParallaxGen_Diff.json");
    assert!(r.notes.iter().any(said), "{:?}", r.notes);
}

/// F30: a scanned folder that is not there (an unplugged drive) is an error, not an empty folder.
#[test]
fn a_missing_scan_folder_is_an_error_and_keeps_the_cache() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("Loose");
    put(&dir, "meshes/x.nif", None);
    let mut store = Store::open(&d.path().join("scan.db")).unwrap();
    folder_run(&mut store, &dir);
    let copies = |s: &Store| -> i64 {
        s.conn()
            .query_row("SELECT count(*) FROM nif_copy", [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(copies(&store), 1);
    std::fs::rename(&dir, d.path().join("away")).unwrap();
    let r = run(
        &Source::Folder(dir),
        &mut store,
        &AtomicBool::new(false),
        &|_| {},
        &|| vec![],
    );
    let e = r.expect_err("refused");
    assert!(matches!(e, modscan::ScanError::NotStarted(_)), "{e:?}");
    let e = e.to_string();
    assert!(e.contains("Loose"), "{e}");
    assert_eq!(copies(&store), 1);
}
