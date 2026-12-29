//! A BSA that fails to open in one run (locked, mid-redeploy) keeps its cached rows (audit 2026-10-16 RS-4).
#[path = "../../esp/tests/common/mod.rs"]
mod b;
mod common;
use modscan::mo2::Instance;
use modscan::scan::{run, Source};
use modscan::store::Store;
use std::sync::atomic::AtomicBool;

#[test]
fn unopenable_bsa_keeps_its_cache_until_it_reads_again() {
    let d = common::instance_fixture("+A\n");
    let r = d.path();
    let n = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../nif/tests/fixtures/TestNifFile_Skinned_SE.nif"
    ))
    .unwrap();
    let good = common::bsa(&[("meshes", "x.nif", &n)]);
    common::put(r, "mods/A/A.bsa", &good);
    common::put(r, "mods/A/A.esp", &b::plugin(0, &[], &[]));
    common::put(r, "profiles/Default/plugins.txt", b"*A.esp\n");
    let scan = || {
        let mut s = Store::open(&r.join("scan.db")).unwrap();
        let src = Source::Mo2(Instance::load(r, None).unwrap());
        let rep = run(&src, &mut s, &AtomicBool::new(false), &|_| {}, &|| vec![]).unwrap();
        (s, rep)
    };
    let copies = |s: &Store| -> i64 {
        s.conn()
            .query_row("SELECT count(*) FROM nif_copy", [], |r| r.get(0))
            .unwrap()
    };
    let (s, _) = scan();
    assert_eq!(copies(&s), 1);
    drop(s);
    common::put(r, "mods/A/A.bsa", b"not a bsa");
    let (s, rep) = scan();
    assert_eq!(rep.problems.len(), 1, "the open failure is reported");
    assert_eq!(copies(&s), 1, "the failed archive's rows stay as cache");
    drop(s);
    common::put(r, "mods/A/A.bsa", &good);
    let (s, _) = scan();
    assert_eq!(copies(&s), 1);
}

/// A loose folder that cannot be walked is a problem line, not a silent zero files (trace-debug #28).
#[test]
#[cfg(windows)]
fn unwalkable_loose_folder_is_reported() {
    let d = common::instance_fixture("+A\n");
    let r = d.path();
    common::put(r, "mods/A/meshes/x.nif", b"x");
    common::put(r, "mods/A/A.esp", &b::plugin(0, &[], &[]));
    common::put(r, "profiles/Default/plugins.txt", b"*A.esp\n");
    // Junction (no admin needed) whose target is removed again: walkdir cannot follow it.
    let target = r.join("gone");
    std::fs::create_dir_all(&target).unwrap();
    let link = r.join("mods/A/meshes/sub");
    let st = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link.to_string_lossy().replace('/', "\\"))
        .arg(target.to_string_lossy().replace('/', "\\"))
        .output()
        .unwrap();
    assert!(st.status.success(), "{st:?}");
    std::fs::remove_dir(&target).unwrap();
    let mut s = Store::open(&r.join("scan.db")).unwrap();
    let src = Source::Mo2(Instance::load(r, None).unwrap());
    let rep = run(&src, &mut s, &AtomicBool::new(false), &|_| {}, &|| vec![]).unwrap();
    assert!(
        rep.problems.iter().any(|(p, _)| p.contains("sub")),
        "{:?}",
        rep.problems
    );
}

/// Removes the read-deny from the mod folder when dropped, so a panic cannot leave an undeletable temp dir.
#[cfg(windows)]
struct Undeny(std::path::PathBuf, String);
#[cfg(windows)]
impl Undeny {
    fn run(&self) -> bool {
        std::process::Command::new("icacls")
            .arg(&self.0)
            .args(["/remove:d", &self.1])
            .output()
            .is_ok_and(|o| o.status.success())
    }
}
#[cfg(windows)]
impl Drop for Undeny {
    fn drop(&mut self) {
        self.run(); // idempotent; never panics
    }
}

/// One unwalkable root is one problem line, though the mesh and texture walks both see it.
#[test]
#[cfg(windows)]
fn failed_loose_root_is_reported_once() {
    let d = common::instance_fixture("+A\n");
    let r = d.path();
    common::put(r, "mods/A/A.esp", &b::plugin(0, &[], &[]));
    common::put(r, "profiles/Default/plugins.txt", b"*A.esp\n");
    // Deny list-directory on the mod folder: is_dir still works, read_dir fails (not NotFound).
    let a = r.join("mods/A");
    let me = std::env::var("USERNAME").unwrap();
    let st = std::process::Command::new("icacls")
        .arg(&a)
        .args(["/deny", &format!("{me}:(RD)")])
        .output()
        .unwrap();
    assert!(st.status.success(), "{st:?}");
    let undeny = Undeny(a, me);
    let mut s = Store::open(&r.join("scan.db")).unwrap();
    let src = Source::Mo2(Instance::load(r, None).unwrap());
    let rep = run(&src, &mut s, &AtomicBool::new(false), &|_| {}, &|| vec![]).unwrap();
    assert!(undeny.run(), "restoring the folder's ACL failed");
    let n = rep
        .problems
        .iter()
        .filter(|(p, _)| p.ends_with("A"))
        .count();
    assert_eq!(n, 1, "{:?}", rep.problems);
}

/// F30: a folder that cannot be walked for one scan keeps its parsed rows, as an archive that cannot be opened does.
/// Files that are gone from the folders that were walked still leave.
#[test]
#[cfg(windows)]
fn an_unwalkable_folder_keeps_its_cache() {
    let d = common::instance_fixture("+A\n");
    let r = d.path();
    let n = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../nif/tests/fixtures/TestNifFile_Skinned_SE.nif"
    ))
    .unwrap();
    // The folder is a junction, so its target can be taken away and brought back (an unplugged drive).
    let target = r.join("drive");
    common::put(r, "drive/x.nif", &n);
    common::put(r, "mods/A/meshes/y.nif", &n);
    let st = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(
            r.join("mods/A/meshes/Sub")
                .to_string_lossy()
                .replace('/', "\\"),
        )
        .arg(target.to_string_lossy().replace('/', "\\"))
        .output()
        .unwrap();
    assert!(st.status.success(), "{st:?}");
    let scan = || {
        let mut s = Store::open(&r.join("scan.db")).unwrap();
        let src = Source::Mo2(Instance::load(r, None).unwrap());
        let rep = run(&src, &mut s, &AtomicBool::new(false), &|_| {}, &|| vec![]).unwrap();
        let mut st = s
            .conn()
            .prepare("SELECT p.p FROM nif_copy c JOIN path p ON p.id = c.path_id ORDER BY p.p")
            .unwrap();
        let rows: Vec<String> = st
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        (rows, rep)
    };
    assert_eq!(scan().0, ["meshes/sub/x.nif", "meshes/y.nif"]);
    std::fs::rename(&target, r.join("unplugged")).unwrap();
    std::fs::remove_file(r.join("mods/A/meshes/y.nif")).unwrap();
    let (rows, rep) = scan();
    assert_eq!(rep.problems.len(), 1, "{:?}", rep.problems);
    assert_eq!(rows, ["meshes/sub/x.nif"]);
    std::fs::rename(r.join("unplugged"), &target).unwrap();
    let (rows, rep) = scan();
    assert_eq!((rows.len(), rep.parsed), (1, 0), "read from the cache");
}

/// bug-61: a cut-off archive is reported as a broken archive, not as a failed read.
#[test]
fn a_cut_bsa_is_reported_as_corrupt() {
    let d = common::instance_fixture("+A\n");
    let r = d.path();
    let good = common::bsa(&[("meshes", "x.nif", b"x")]);
    common::put(r, "mods/A/A.bsa", &good[..20]);
    common::put(r, "mods/A/A.esp", &b::plugin(0, &[], &[]));
    common::put(r, "profiles/Default/plugins.txt", b"*A.esp\n");
    let mut s = Store::open(&r.join("scan.db")).unwrap();
    let src = Source::Mo2(Instance::load(r, None).unwrap());
    let rep = run(&src, &mut s, &AtomicBool::new(false), &|_| {}, &|| vec![]).unwrap();
    assert_eq!(rep.problems.len(), 1, "{:?}", rep.problems);
    assert!(
        rep.problems[0].1.starts_with("corrupt archive"),
        "{:?}",
        rep.problems
    );
}
