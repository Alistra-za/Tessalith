mod common;

use common::{build, compressible, noise, Rec};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use vfs::archive::{
    extract, extract_with_hooks, Archive, ExtractError, ExtractHooks, ExtractOptions,
    ExtractReport, NotWritten, Overwrite, Progress, Scope, Seen, UnsafeName, Why,
};

/// One fixture file: raw stored names, its bytes and whether it is stored as LZ4.
struct E {
    folder: Vec<u8>,
    file: Vec<u8>,
    data: Vec<u8>,
    lz4: bool,
}

fn e(folder: &str, file: &str, data: Vec<u8>, lz4: bool) -> E {
    E {
        folder: folder.as_bytes().to_vec(),
        file: file.as_bytes().to_vec(),
        data,
        lz4,
    }
}

fn archive_bytes(es: &[E]) -> Vec<u8> {
    let recs: Vec<Rec> = es
        .iter()
        .map(|e| Rec {
            folder: &e.folder,
            file: &e.file,
            data: &e.data,
            lz4: e.lz4,
        })
        .collect();
    build(&recs, false, false, 0)
}

/// An archive in its own temp folder and an extract destination `<root>\dest` (not created) in another.
struct Fx {
    _src: tempfile::TempDir,
    _out: tempfile::TempDir,
    root: PathBuf,
    dest: PathBuf,
    archive: Archive,
    es: Vec<E>,
}

impl Fx {
    fn new(es: Vec<E>) -> Fx {
        let bytes = archive_bytes(&es);
        Fx::with_bytes(es, bytes)
    }

    fn with_bytes(es: Vec<E>, bytes: Vec<u8>) -> Fx {
        let src = tempfile::tempdir().unwrap();
        let p = src.path().join("t.bsa");
        std::fs::write(&p, bytes).unwrap();
        let out = tempfile::tempdir().unwrap();
        let root = out.path().to_path_buf();
        Fx {
            archive: Archive::open(&p).unwrap(),
            _src: src,
            _out: out,
            dest: root.join("dest"),
            root,
            es,
        }
    }

    fn rel(&self, i: usize) -> PathBuf {
        let folder = String::from_utf8(self.es[i].folder.clone()).unwrap();
        let mut p: PathBuf = folder.split('\\').collect();
        p.push(String::from_utf8(self.es[i].file.clone()).unwrap());
        p
    }

    fn target(&self, i: usize) -> PathBuf {
        self.dest.join(self.rel(i))
    }

    fn opts(&self, scope: Scope, overwrite: Overwrite) -> ExtractOptions {
        ExtractOptions {
            dest: self.dest.clone(),
            scope,
            overwrite,
        }
    }

    fn run(&self, scope: Scope, overwrite: Overwrite) -> Result<ExtractReport, ExtractError> {
        extract(
            &self.archive,
            &self.opts(scope, overwrite),
            &|| false,
            &mut |_| {},
        )
    }

    fn hooked(
        &self,
        scope: Scope,
        overwrite: Overwrite,
        hooks: ExtractHooks,
    ) -> Result<ExtractReport, ExtractError> {
        extract_with_hooks(
            &self.archive,
            &self.opts(scope, overwrite),
            &|| false,
            &mut |_| {},
            hooks,
        )
    }
}

/// Five files in three folders, two of them LZ4, all of different lengths.
fn five() -> Vec<E> {
    vec![
        e("meshes\\armor", "a.nif", noise(1000, 1), false),
        e("meshes\\armor", "b.nif", compressible(3000, 2), true),
        e("textures", "c.dds", noise(700, 3), false),
        e("textures", "d.dds", compressible(5000, 4), true),
        e("sound", "e.wav", noise(300, 5), false),
    ]
}

fn row(r: &ExtractReport, item: usize) -> &NotWritten {
    r.not_written
        .iter()
        .find(|n| n.item == item)
        .unwrap_or_else(|| panic!("no row for item {item}: {:?}", r.not_written))
}

fn mtime(p: &Path) -> SystemTime {
    std::fs::metadata(p).unwrap().modified().unwrap()
}

fn set_mtime(p: &Path, t: SystemTime) {
    std::fs::OpenOptions::new()
        .write(true)
        .open(p)
        .unwrap()
        .set_modified(t)
        .unwrap();
}

fn seen(p: &Path) -> Seen {
    let m = std::fs::metadata(p).unwrap();
    Seen {
        len: m.len(),
        modified: Some(m.modified().unwrap()),
    }
}

/// Every file below `dir`, relative to it.
fn files(dir: &Path) -> BTreeSet<PathBuf> {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .map(Result::unwrap)
        .filter(|e| e.file_type().is_file())
        .map(|e| e.path().strip_prefix(dir).unwrap().to_path_buf())
        .collect()
}

/// The extract staging files below `dir`.
fn temps(dir: &Path) -> Vec<PathBuf> {
    files(dir)
        .into_iter()
        .filter(|p| {
            let n = p.file_name().unwrap().to_string_lossy();
            n.starts_with(".sdc-extract-") && n.ends_with(".tmp")
        })
        .collect()
}

fn day_ago() -> SystemTime {
    SystemTime::now() - Duration::from_secs(86_400)
}

type Log = Arc<Mutex<Vec<usize>>>;

/// Records the claim indices `after_staging` was called with.
fn staged_log() -> (Log, Box<dyn FnMut(usize) + Send>) {
    let log = Arc::new(Mutex::new(vec![]));
    let l = log.clone();
    (log, Box::new(move |k| l.lock().unwrap().push(k)))
}

#[test]
fn extracts_all_and_reads_back() {
    let f = Fx::new(five());
    let r = f.run(Scope::All, Overwrite::No).unwrap();
    for i in 0..5 {
        assert_eq!(std::fs::read(f.target(i)).unwrap(), f.es[i].data, "{i}");
    }
    // decoded bytes, not the LZ4 frames' lengths
    let total: u64 = f.es.iter().map(|e| e.data.len() as u64).sum();
    assert_eq!(
        (r.written, r.replaced, r.unchanged, r.bytes),
        (5, 0, 0, total)
    );
    assert_eq!(r.not_written, []);
    assert_eq!(temps(&f.dest), Vec::<PathBuf>::new());

    // `meshes` already there: `armor` is made inside it, not beside it.
    let f = Fx::new(five());
    std::fs::create_dir_all(f.dest.join("meshes")).unwrap();
    let r = f.run(Scope::All, Overwrite::No).unwrap();
    assert_eq!((r.written, r.not_written.len()), (5, 0), "{r:?}");
    let made: BTreeSet<PathBuf> = (0..5).map(|i| f.rel(i)).collect();
    assert_eq!(files(&f.dest), made);
}

#[test]
fn rerun_is_all_unchanged() {
    let f = Fx::new(five());
    f.run(Scope::All, Overwrite::No).unwrap();
    // an old time, so a rewrite in the same clock tick still moves it
    let old = day_ago();
    for i in 0..5 {
        set_mtime(&f.target(i), old);
    }
    let r = f.run(Scope::All, Overwrite::No).unwrap();
    assert_eq!((r.written, r.replaced, r.unchanged, r.bytes), (0, 0, 5, 0));
    assert_eq!(r.not_written, []);
    for i in 0..5 {
        assert_eq!(mtime(&f.target(i)), old, "{i}");
    }
}

/// `five()` with `textures\c.dds` already there, holding other bytes of the same length.
fn with_other_c() -> (Fx, Vec<u8>) {
    let f = Fx::new(five());
    let other = noise(700, 99);
    assert_eq!(other.len(), f.es[2].data.len());
    std::fs::create_dir_all(f.target(2).parent().unwrap()).unwrap();
    std::fs::write(f.target(2), &other).unwrap();
    set_mtime(&f.target(2), day_ago());
    (f, other)
}

#[test]
fn a_different_existing_file_is_kept_and_listed() {
    let (f, other) = with_other_c();
    let before = seen(&f.target(2));
    let r = f.run(Scope::All, Overwrite::No).unwrap();
    assert_eq!(std::fs::read(f.target(2)).unwrap(), other);
    assert_eq!(
        r.not_written,
        [NotWritten {
            item: 2,
            stored: "textures\\c.dds".into(),
            rel: Some(f.rel(2)),
            why: Why::Exists(before),
        }]
    );
    assert_eq!((r.written, r.replaced, r.unchanged), (4, 0, 0));
    for i in [0, 1, 3, 4] {
        assert_eq!(std::fs::read(f.target(i)).unwrap(), f.es[i].data, "{i}");
    }
}

#[test]
fn overwrite_listed_replaces_only_what_was_seen() {
    let (f, _) = with_other_c();
    let r1 = f.run(Scope::All, Overwrite::No).unwrap();
    let (items, map) = r1.approvals();
    assert_eq!(items, [2]);
    let old = day_ago() - Duration::from_secs(3600);
    for i in [0, 1, 3, 4] {
        set_mtime(&f.target(i), old);
    }
    let r2 = f.run(Scope::Items(items), Overwrite::Listed(map)).unwrap();
    assert_eq!(
        (r2.written, r2.replaced, r2.unchanged, r2.bytes),
        (0, 1, 0, 700)
    );
    assert_eq!(r2.not_written, []);
    assert_eq!(std::fs::read(f.target(2)).unwrap(), f.es[2].data);
    for i in [0, 1, 3, 4] {
        assert_eq!(mtime(&f.target(i)), old, "{i}");
    }
    assert_eq!(temps(&f.dest), Vec::<PathBuf>::new());

    // Rewritten between the runs (same length, later time): not the file the list showed.
    let (f, _) = with_other_c();
    let r1 = f.run(Scope::All, Overwrite::No).unwrap();
    let (items, map) = r1.approvals();
    let newest = noise(700, 77);
    let later = mtime(&f.target(2)) + Duration::from_secs(10);
    std::fs::write(f.target(2), &newest).unwrap();
    set_mtime(&f.target(2), later);
    let r2 = f.run(Scope::Items(items), Overwrite::Listed(map)).unwrap();
    assert_eq!((r2.written, r2.replaced), (0, 0));
    assert_eq!(row(&r2, 2).why, Why::Exists(seen(&f.target(2))));
    assert_eq!(std::fs::read(f.target(2)).unwrap(), newest);
}

#[test]
fn overwrite_any_replaces() {
    let (f, _) = with_other_c();
    let r = f.run(Scope::All, Overwrite::Any).unwrap();
    assert_eq!((r.written, r.replaced, r.unchanged), (4, 1, 0));
    let total: u64 = f.es.iter().map(|e| e.data.len() as u64).sum();
    assert_eq!(r.bytes, total);
    assert_eq!(r.not_written, []);
    for i in 0..5 {
        assert_eq!(std::fs::read(f.target(i)).unwrap(), f.es[i].data, "{i}");
    }
    assert_eq!(temps(&f.dest), Vec::<PathBuf>::new());
}

/// A target that is the archive being read is never written, in any overwrite mode.
#[test]
fn a_target_that_is_the_archive_itself_is_blocked() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("arc")).unwrap();
    let p = d.path().join("arc").join("t.bsa");
    let es = vec![
        e("arc", "other.nif", noise(50, 7), false),
        e("arc", "t.bsa", noise(60, 8), false),
    ];
    let bytes = archive_bytes(&es);
    std::fs::write(&p, &bytes).unwrap();
    let archive = Archive::open(&p).unwrap();
    for mode in [Overwrite::No, Overwrite::Any] {
        let opts = ExtractOptions {
            dest: d.path().to_path_buf(),
            scope: Scope::All,
            overwrite: mode,
        };
        let r = extract(&archive, &opts, &|| false, &mut |_| {}).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), bytes, "the archive was changed");
        match &row(&r, 1).why {
            Why::Blocked(t) => assert!(t.ends_with("is the archive being read"), "{t}"),
            w => panic!("{w:?}"),
        }
        assert_eq!(
            std::fs::read(d.path().join("arc").join("other.nif")).unwrap(),
            es[0].data
        );
        assert_eq!(temps(&d.path().join("arc")), Vec::<PathBuf>::new());
    }
}

/// Two entries: `arc\other.nif` and `arc\t.bsa`, the second of which lands on the archive when `arc` holds it.
fn self_archive() -> (Vec<E>, Vec<u8>) {
    let es = vec![
        e("arc", "other.nif", noise(50, 7), false),
        e("arc", "t.bsa", noise(60, 8), false),
    ];
    let bytes = archive_bytes(&es);
    (es, bytes)
}

fn assert_blocked_as_the_archive(r: &ExtractReport) {
    match &row(r, 1).why {
        Why::Blocked(t) => assert!(t.ends_with("is the archive being read"), "{t}"),
        w => panic!("{w:?}"),
    }
}

/// The archive is known by the handle it was opened with, so a link to it does not hide it from the guard.
#[cfg(windows)]
#[test]
fn a_target_that_is_the_archive_reached_through_a_link_is_blocked() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("arc")).unwrap();
    let real = d.path().join("arc").join("t.bsa");
    let (_, bytes) = self_archive();
    std::fs::write(&real, &bytes).unwrap();
    let link = d.path().join("link.bsa");
    match std::os::windows::fs::symlink_file(&real, &link) {
        Ok(()) => {}
        // ERROR_PRIVILEGE_NOT_HELD: neither developer mode nor elevation
        Err(e) if e.raw_os_error() == Some(1314) => {
            eprintln!("skipped: no privilege to make a file symlink");
            return;
        }
        Err(e) => panic!("making the file symlink: {e}"),
    }
    let archive = Archive::open(&link).unwrap();
    let opts = ExtractOptions {
        dest: d.path().to_path_buf(),
        scope: Scope::All,
        overwrite: Overwrite::Any,
    };
    let r = extract(&archive, &opts, &|| false, &mut |_| {}).unwrap();
    assert_eq!(
        std::fs::read(&real).unwrap(),
        bytes,
        "the archive was changed"
    );
    assert_blocked_as_the_archive(&r);
}

/// Run by `an_archive_opened_by_a_relative_path_is_still_guarded` in a child process (it changes the working
/// directory): opens `arc\t.bsa` relative to `EXTRACT_CWD_DIR`, moves away, then extracts into the absolute
/// `EXTRACT_CWD_DIR` with `Overwrite::Any`.
#[test]
#[ignore = "child process of an_archive_opened_by_a_relative_path_is_still_guarded; needs EXTRACT_CWD_DIR"]
fn extract_relative_archive_child() {
    let Ok(dir) = std::env::var("EXTRACT_CWD_DIR") else {
        eprintln!(
            "skipped: EXTRACT_CWD_DIR is set only by an_archive_opened_by_a_relative_path_is_still_guarded"
        );
        return;
    };
    let dir = PathBuf::from(dir);
    std::env::set_current_dir(&dir).unwrap();
    let archive = Archive::open(Path::new("arc/t.bsa")).unwrap();
    std::env::set_current_dir(dir.join("elsewhere")).unwrap();
    let opts = ExtractOptions {
        dest: dir.clone(),
        scope: Scope::All,
        overwrite: Overwrite::Any,
    };
    let r = extract(&archive, &opts, &|| false, &mut |_| {}).unwrap();
    assert_blocked_as_the_archive(&r);
}

#[test]
fn an_archive_opened_by_a_relative_path_is_still_guarded() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().to_path_buf();
    std::fs::create_dir(dir.join("arc")).unwrap();
    std::fs::create_dir(dir.join("elsewhere")).unwrap();
    let (_, bytes) = self_archive();
    std::fs::write(dir.join("arc").join("t.bsa"), &bytes).unwrap();
    let (status, out) = run_child(
        "extract_relative_archive_child",
        &[("EXTRACT_CWD_DIR", &dir)],
        &dir,
    );
    assert!(status.success(), "{out}");
    assert_eq!(
        std::fs::read(dir.join("arc").join("t.bsa")).unwrap(),
        bytes,
        "the archive was changed\n{out}"
    );
}

#[test]
fn a_target_changed_after_staging_is_kept() {
    // Listed: rewritten (same length, later time) after the temp file was written.
    let (f, _) = with_other_c();
    let (items, map) = f.run(Scope::All, Overwrite::No).unwrap().approvals();
    let target = f.target(2);
    let newest = noise(700, 55);
    let (t, n) = (target.clone(), newest.clone());
    let hooks = ExtractHooks {
        after_staging: Some(Box::new(move |_| {
            let later = mtime(&t) + Duration::from_secs(10);
            std::fs::write(&t, &n).unwrap();
            set_mtime(&t, later);
        })),
        ..Default::default()
    };
    let r = f
        .hooked(Scope::Items(items), Overwrite::Listed(map), hooks)
        .unwrap();
    assert_eq!((r.written, r.replaced, r.bytes), (0, 0, 0));
    assert_eq!(row(&r, 2).why, Why::Exists(seen(&target)));
    assert_eq!(std::fs::read(&target).unwrap(), newest);
    assert_eq!(temps(&f.dest), Vec::<PathBuf>::new());

    // Any: the target became a folder.
    let (f, _) = with_other_c();
    let t = f.target(2);
    let hooks = ExtractHooks {
        after_staging: Some(Box::new(move |_| {
            std::fs::remove_file(&t).unwrap();
            std::fs::create_dir(&t).unwrap();
            std::fs::write(t.join("inside.txt"), b"keep").unwrap();
        })),
        ..Default::default()
    };
    let r = f
        .hooked(Scope::Items(vec![2]), Overwrite::Any, hooks)
        .unwrap();
    assert_eq!((r.written, r.replaced), (0, 0));
    assert_eq!(
        row(&r, 2).why,
        Why::Blocked(format!("{} is a link or a folder", f.target(2).display()))
    );
    assert_eq!(
        std::fs::read(f.target(2).join("inside.txt")).unwrap(),
        b"keep"
    );
    assert_eq!(temps(&f.dest), Vec::<PathBuf>::new());

    // Absent at the first look, a folder by the time it is published.
    let f = Fx::new(five());
    let t = f.target(2);
    let hooks = ExtractHooks {
        after_staging: Some(Box::new(move |k| {
            if k == 2 {
                std::fs::create_dir(&t).unwrap();
            }
        })),
        ..Default::default()
    };
    let r = f.hooked(Scope::All, Overwrite::Any, hooks).unwrap();
    assert_eq!(r.written, 4);
    assert_eq!(
        row(&r, 2).why,
        Why::Blocked(format!("{} is a link or a folder", f.target(2).display()))
    );
    assert!(f.target(2).is_dir());
    assert_eq!(temps(&f.dest), Vec::<PathBuf>::new());
}

#[test]
fn a_file_that_appears_during_the_run_is_never_replaced() {
    let f = Fx::new(five());
    let t = f.target(2);
    // the same length as the entry
    let mine = noise(700, 66);
    let m = mine.clone();
    let hooks = ExtractHooks {
        after_staging: Some(Box::new(move |k| {
            if k == 2 {
                std::fs::write(&t, &m).unwrap();
            }
        })),
        ..Default::default()
    };
    let r = f.hooked(Scope::All, Overwrite::Any, hooks).unwrap();
    assert_eq!((r.written, r.replaced), (4, 0));
    assert_eq!(row(&r, 2).why, Why::Appeared);
    assert_eq!(std::fs::read(f.target(2)).unwrap(), mine);
    assert_eq!(temps(&f.dest), Vec::<PathBuf>::new());
}

#[test]
fn a_later_entry_never_replaces_an_earlier_one() {
    for (first, second) in [
        (("Textures", "A.dds"), ("textures", "a.dds")),
        (("textures", "a.dds"), ("Textures", "A.dds")),
    ] {
        let f = Fx::new(vec![
            e(first.0, first.1, noise(100, 1), false),
            e(second.0, second.1, noise(100, 2), false),
        ]);
        let r = f.run(Scope::All, Overwrite::Any).unwrap();
        assert_eq!((r.written, r.replaced), (1, 0));
        assert_eq!(std::fs::read(f.target(0)).unwrap(), f.es[0].data);
        assert_eq!(
            row(&r, 1).why,
            Why::SamePath(format!("{}\\{}", first.0, first.1))
        );
    }
}

/// An entry that loses its place at the first look claims nothing, so a later entry that needs that place as a
/// folder is written when the folder is already there.
#[test]
fn a_losing_first_claim_does_not_block_a_later_entry_that_fits() {
    let f = Fx::new(vec![
        e("m", "a", noise(40, 1), false),
        e("m\\a", "x.nif", noise(60, 2), false),
    ]);
    std::fs::create_dir_all(f.dest.join("m").join("a")).unwrap();
    let r = f.run(Scope::All, Overwrite::No).unwrap();
    assert!(r.not_written.iter().all(|n| n.item != 1), "{r:?}");
    assert_eq!(
        row(&r, 0).why,
        Why::Blocked(format!(
            "{} is a link or a folder",
            f.dest.join("m").join("a").display()
        ))
    );
    assert_eq!(std::fs::read(f.target(1)).unwrap(), f.es[1].data);
    assert_eq!(r.written, 1, "{r:?}");
}

/// The short name Windows gave the last part of `path`; `None` where the volume makes none.
#[cfg(windows)]
fn short_name(path: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;
    let long: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut buf = vec![0u16; 1024];
    // SAFETY: `long` is NUL-terminated and `buf` is writable for the length passed.
    let n = unsafe { GetShortPathNameW(long.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    assert!(
        n > 0 && (n as usize) < buf.len(),
        "{}: {}",
        path.display(),
        std::io::Error::last_os_error()
    );
    let short = PathBuf::from(String::from_utf16(&buf[..n as usize]).unwrap());
    let short = short.file_name().unwrap().to_str().unwrap().to_owned();
    (path.file_name().unwrap().to_str() != Some(short.as_str())).then_some(short)
}

/// The short name a new folder's `longfoldername`, or a new file `file` in it, gets. It depends on the name and on
/// what else is in the folder, so another new folder gives the same one.
#[cfg(windows)]
fn alias_of(file: Option<&str>) -> Option<String> {
    let probe = tempfile::tempdir().unwrap();
    let mut at = probe.path().join("longfoldername");
    std::fs::create_dir(&at).unwrap();
    if let Some(file) = file {
        at.push(file);
        std::fs::write(&at, b"").unwrap();
    }
    short_name(&at)
}

/// The same through a short name: `LONGFO~1\b` loses to `longfoldername\b\one.nif` on disk, so it does not stop
/// `LONGFO~1\b\two.nif`, which lands in the same folder as `one.nif`.
#[test]
#[cfg(windows)]
fn a_short_name_that_loses_on_disk_does_not_block_a_later_entry() {
    let Some(alias) = alias_of(None) else {
        eprintln!("skipped: no short names on this volume");
        return;
    };
    let f = Fx::new(vec![
        e("longfoldername\\b", "one.nif", noise(64, 1), false),
        e(&alias, "b", noise(64, 2), false),
        e(&format!("{alias}\\b"), "two.nif", noise(64, 3), false),
    ]);
    std::fs::create_dir_all(f.dest.join("longfoldername")).unwrap();
    assert!(f.dest.join(&alias).is_dir(), "{alias}");
    let r = f.run(Scope::All, Overwrite::No).unwrap();
    assert_eq!(r.not_written.len(), 1, "{r:?}");
    assert_eq!(
        row(&r, 1).why,
        Why::Blocked("longfoldername\\b\\one.nif needs a folder where this entry is a file".into())
    );
    let b = f.dest.join("longfoldername").join("b");
    assert_eq!(std::fs::read(b.join("one.nif")).unwrap(), f.es[0].data);
    assert_eq!(std::fs::read(b.join("two.nif")).unwrap(), f.es[2].data);
    assert_eq!(r.written, 2, "{r:?}");
}

#[test]
#[cfg(windows)]
fn two_names_for_one_file_write_the_first() {
    let Some(alias) = alias_of(None) else {
        eprintln!("skipped: no short names on this volume");
        return;
    };
    let alias_b = format!("{alias}\\b");
    let with_folder = |es: Vec<E>| {
        let f = Fx::new(es);
        std::fs::create_dir_all(f.dest.join("longfoldername")).unwrap();
        assert!(f.dest.join(&alias).is_dir(), "{alias}");
        f
    };
    let pair = || {
        vec![
            e("longfoldername", "x.nif", noise(64, 1), false),
            e(&alias, "x.nif", noise(64, 2), false),
        ]
    };
    // The leaf absent, then the leaf there and `Any`.
    for pre in [false, true] {
        let f = with_folder(pair());
        let leaf = f.dest.join("longfoldername").join("x.nif");
        if pre {
            std::fs::write(&leaf, noise(64, 3)).unwrap();
        }
        let (log, cb) = staged_log();
        let hooks = ExtractHooks {
            after_staging: Some(cb),
            ..Default::default()
        };
        let mode = if pre { Overwrite::Any } else { Overwrite::No };
        let r = f.hooked(Scope::All, mode, hooks).unwrap();
        assert_eq!(std::fs::read(&leaf).unwrap(), f.es[0].data, "pre {pre}");
        assert_eq!(
            row(&r, 1).why,
            Why::Blocked("another entry writes to the same destination".into()),
            "pre {pre}"
        );
        assert_eq!(r.written + r.replaced, 1, "pre {pre}");
        assert_eq!(*log.lock().unwrap(), [0], "pre {pre}");
    }
    // A file under one spelling, a folder of the same name under the other, both orders.
    // The losing claim is refused before it is staged.
    let logged = |f: &Fx| {
        let (log, cb) = staged_log();
        let hooks = ExtractHooks {
            after_staging: Some(cb),
            ..Default::default()
        };
        let r = f.hooked(Scope::All, Overwrite::Any, hooks).unwrap();
        let staged = log.lock().unwrap().clone();
        (r, staged)
    };
    let f = with_folder(vec![
        e("longfoldername", "b", noise(64, 4), false),
        e(&alias_b, "c.nif", noise(64, 5), false),
    ]);
    let (r, staged) = logged(&f);
    assert_eq!(r.written, 1);
    assert_eq!(staged, [0]);
    assert_eq!(
        std::fs::read(f.dest.join("longfoldername").join("b")).unwrap(),
        f.es[0].data
    );
    assert_eq!(
        row(&r, 1).why,
        Why::Blocked("longfoldername\\b is a file where this entry needs a folder".into())
    );
    let f = with_folder(vec![
        e(&alias_b, "c.nif", noise(64, 5), false),
        e("longfoldername", "b", noise(64, 4), false),
    ]);
    let (r, staged) = logged(&f);
    assert_eq!(r.written, 1, "{r:?}");
    assert_eq!(staged, [0]);
    assert_eq!(
        std::fs::read(f.dest.join("longfoldername").join("b").join("c.nif")).unwrap(),
        f.es[0].data
    );
    assert_eq!(
        row(&r, 1).why,
        Why::Blocked(format!(
            "{alias_b}\\c.nif needs a folder where this entry is a file"
        ))
    );

    // An existing file addressed through its own short name: the leaf's alias, not a folder's.
    let Some(file_alias) = alias_of(Some("longfilename.nif")) else {
        eprintln!("skipped: no short name for the file");
        return;
    };
    let f = Fx::new(vec![
        e("d", "longfilename.nif", noise(64, 6), false),
        e("d", &file_alias, noise(64, 7), false),
    ]);
    std::fs::create_dir_all(f.dest.join("d")).unwrap();
    std::fs::write(f.target(0), noise(64, 8)).unwrap();
    assert!(f.dest.join("d").join(&file_alias).is_file(), "{file_alias}");
    let (r, staged) = logged(&f);
    assert_eq!((r.written, r.replaced), (0, 1), "{r:?}");
    assert_eq!(staged, [0]);
    assert_eq!(std::fs::read(f.target(0)).unwrap(), f.es[0].data);
    assert_eq!(
        row(&r, 1).why,
        Why::Blocked("another entry writes to the same destination".into())
    );
}

#[test]
fn an_exists_row_without_a_time_is_not_in_approvals() {
    let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let nw = |item: usize, rel: &str, why: Why| NotWritten {
        item,
        stored: rel.into(),
        rel: Some(PathBuf::from(rel)),
        why,
    };
    let timed = Seen {
        len: 6,
        modified: Some(t),
    };
    let r = ExtractReport {
        not_written: vec![
            nw(
                3,
                "a",
                Why::Exists(Seen {
                    len: 5,
                    modified: None,
                }),
            ),
            nw(4, "b", Why::Exists(timed.clone())),
            nw(5, "c", Why::Appeared),
        ],
        ..Default::default()
    };
    let (items, map) = r.approvals();
    assert_eq!(items, [4]);
    assert_eq!(map, BTreeMap::from([(PathBuf::from("b"), timed)]));
}

#[test]
fn unsafe_names_are_never_written() {
    let f = Fx::new(vec![
        e("..\\evil", "a.nif", noise(10, 1), false),
        e("meshes", "..\\b.nif", noise(10, 2), false),
        e("C:\\x", "a.nif", noise(10, 3), false),
        e("good", "g.nif", noise(10, 4), false),
    ]);
    let sentinel = f.root.join("sentinel.txt");
    std::fs::write(&sentinel, b"keep").unwrap();
    let r = f.run(Scope::All, Overwrite::Any).unwrap();
    assert_eq!(r.written, 1);
    assert_eq!(std::fs::read(f.target(3)).unwrap(), f.es[3].data);
    let whys: Vec<(usize, &Why)> = r.not_written.iter().map(|n| (n.item, &n.why)).collect();
    assert_eq!(
        whys,
        [
            (0, &Why::Unsafe(UnsafeName::Dots)),
            (1, &Why::Unsafe(UnsafeName::Separator)),
            (2, &Why::Unsafe(UnsafeName::Reserved)),
        ]
    );
    assert_eq!(std::fs::read(&sentinel).unwrap(), b"keep");
    let top: BTreeSet<String> = std::fs::read_dir(&f.root)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(top, BTreeSet::from(["dest".into(), "sentinel.txt".into()]));
    assert_eq!(files(&f.dest), BTreeSet::from([f.rel(3)]));
}

/// Makes `link` a junction to `target` (no privilege needed); `false` when the system refuses.
#[cfg(windows)]
fn junction(link: &Path, target: &Path) -> bool {
    std::process::Command::new("cmd")
        .arg("/c")
        .arg("mklink")
        .arg("/J")
        .arg(link)
        .arg(target)
        .output()
        .is_ok_and(|o| o.status.success())
}

#[test]
#[cfg(windows)]
fn a_link_below_the_destination_is_not_followed() {
    let f = Fx::new(vec![
        e("meshes", "a.nif", noise(10, 1), false),
        e("meshes\\sub", "b.nif", noise(10, 2), false),
        e("textures", "c.dds", noise(10, 3), false),
    ]);
    let outside = f.root.join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::create_dir(&f.dest).unwrap();
    if !junction(&f.dest.join("meshes"), &outside) {
        eprintln!("skipped: this system refused to make a junction");
        return;
    }
    let r = f.run(Scope::All, Overwrite::Any).unwrap();
    let blocked = Why::Blocked(format!(
        "{} is not a folder",
        f.dest.join("meshes").display()
    ));
    assert_eq!(row(&r, 0).why, blocked);
    assert_eq!(row(&r, 1).why, blocked);
    assert_eq!(r.written, 1);
    assert_eq!(std::fs::read(f.target(2)).unwrap(), f.es[2].data);
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
}

/// A junction at a target (no privilege needed) is kept as it is.
#[test]
#[cfg(windows)]
fn a_junction_at_a_target_is_kept() {
    let f = Fx::new(vec![e("textures", "c.dds", noise(10, 3), false)]);
    let outside = f.root.join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::create_dir_all(f.target(0).parent().unwrap()).unwrap();
    if !junction(&f.target(0), &outside) {
        eprintln!("skipped: this system refused to make a junction");
        return;
    }
    let (log, cb) = staged_log();
    let hooks = ExtractHooks {
        after_staging: Some(cb),
        ..Default::default()
    };
    let r = f.hooked(Scope::All, Overwrite::Any, hooks).unwrap();
    assert_eq!(
        row(&r, 0).why,
        Why::Blocked(format!("{} is a link or a folder", f.target(0).display()))
    );
    assert_eq!(r.written, 0);
    // refused at the first look, so nothing was staged for it
    assert_eq!(*log.lock().unwrap(), Vec::<usize>::new());
    assert!(f.target(0).is_dir());
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
}

/// A file symlink at a target, where this system lets the test make one.
#[test]
#[cfg(windows)]
fn a_file_symlink_at_a_target_is_kept() {
    let f = Fx::new(vec![
        e("textures", "c.dds", noise(10, 3), false),
        e("textures", "d.dds", noise(10, 4), false),
    ]);
    let real = f.root.join("real.txt");
    std::fs::write(&real, b"real").unwrap();
    std::fs::create_dir_all(f.target(0).parent().unwrap()).unwrap();
    match std::os::windows::fs::symlink_file(&real, f.target(0)) {
        Ok(()) => {}
        // ERROR_PRIVILEGE_NOT_HELD: neither developer mode nor elevation
        Err(e) if e.raw_os_error() == Some(1314) => {
            eprintln!("skipped: no privilege to make a file symlink");
            return;
        }
        Err(e) => panic!("making the file symlink: {e}"),
    }
    let r = f.run(Scope::All, Overwrite::Any).unwrap();
    assert_eq!(
        row(&r, 0).why,
        Why::Blocked(format!("{} is a link or a folder", f.target(0).display()))
    );
    assert_eq!(r.written, 1);
    assert!(std::fs::symlink_metadata(f.target(0))
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(std::fs::read(&real).unwrap(), b"real");
}

#[test]
fn non_ascii_name_extracts() {
    let data = noise(50, 1);
    let es = vec![E {
        folder: b"sound\\voice".to_vec(),
        file: b"caf\xE9.fuz".to_vec(),
        data: data.clone(),
        lz4: false,
    }];
    let bytes = archive_bytes(&es);
    let f = Fx::with_bytes(es, bytes);
    let r = f.run(Scope::All, Overwrite::No).unwrap();
    assert_eq!(r.written, 1);
    assert_eq!(
        std::fs::read(f.dest.join("sound").join("voice").join("caf\u{e9}.fuz")).unwrap(),
        data
    );
}

#[test]
fn scope_folder_and_items_extract_only_their_files() {
    let f = Fx::new(five());
    let r = f
        .run(Scope::Folder("MESHES/Armor".into()), Overwrite::No)
        .unwrap();
    assert_eq!(r.written, 2);
    assert_eq!(files(&f.dest), BTreeSet::from([f.rel(0), f.rel(1)]));
    std::fs::remove_dir_all(&f.dest).unwrap();
    let r = f.run(Scope::Items(vec![4, 2]), Overwrite::No).unwrap();
    assert_eq!(r.written, 2);
    assert_eq!(files(&f.dest), BTreeSet::from([f.rel(2), f.rel(4)]));
    for i in [2, 4] {
        assert_eq!(std::fs::read(f.target(i)).unwrap(), f.es[i].data);
    }
}

/// Runs `f` with `hooks` and returns the progress count seen at each cancel poll.
fn polls(f: &Fx, hooks: ExtractHooks) -> (ExtractReport, Vec<usize>) {
    let done = AtomicUsize::new(0);
    let seen = Mutex::new(vec![]);
    let r = extract_with_hooks(
        &f.archive,
        &f.opts(Scope::All, Overwrite::No),
        &|| {
            seen.lock().unwrap().push(done.load(Ordering::SeqCst));
            false
        },
        &mut |p| done.store(p.files_done, Ordering::SeqCst),
        hooks,
    )
    .unwrap();
    (r, seen.into_inner().unwrap())
}

/// An LZ4 frame of `data` followed by `empties` frames of nothing: a large stored size for a small decoded one.
fn padded_lz4(data: &[u8], empties: usize) -> Vec<u8> {
    let mut blob = (data.len() as u32).to_le_bytes().to_vec();
    lz4f::compress_frame(data, &mut blob).unwrap();
    for _ in 0..empties {
        lz4f::compress_frame(&[], &mut blob).unwrap();
    }
    blob
}

#[test]
fn batches_respect_both_limits() {
    let f = Fx::new(five());
    let (r, seen) = polls(
        &f,
        ExtractHooks {
            batch_files: Some(2),
            ..Default::default()
        },
    );
    assert_eq!(r.written, 5);
    assert_eq!(seen, [0, 2, 4]);

    // File 0: a large stored size, a small decoded one (a frame and 45 empty frames, written as a stored file and
    // then flagged LZ4 through bit 30). File 1: the reverse. File 2: 5,000 bytes. Counted by decoded size alone, or
    // by stored size alone, files 0 and 1 would share a batch.
    let small = noise(40, 1);
    let blob = padded_lz4(&small, 45);
    let es = vec![
        e("a", "x.bin", blob, false),
        e("a", "y.bin", compressible(510, 2), true),
        e("a", "z.bin", noise(2500, 3), false),
    ];
    let mut bytes = archive_bytes(&es);
    // the size field of record 0: header, one folder record, the folder's name, the file's hash
    let at = 36 + 24 + 1 + "a".len() + 1 + 8;
    let size = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    bytes[at..at + 4].copy_from_slice(&(size | 0x4000_0000).to_le_bytes());
    let mut es = es;
    es[0].data = small;
    let f = Fx::with_bytes(es, bytes);
    let weight = |i: usize| {
        let s = f.archive.sizes(i).unwrap();
        let record = s.stored
            + if f.archive.items()[i].compressed {
                4
            } else {
                0
            };
        (record, s.decoded)
    };
    let (w0, w1, w2) = (weight(0), weight(1), weight(2));
    assert!(w0.0 > 500 && w0.1 == 40, "{w0:?}");
    assert!(w0.0 + w0.1 + w1.0 + w1.1 > 1000, "{w0:?} {w1:?}");
    assert!(w0.0 + w1.0 <= 1000 && w0.1 + w1.1 <= 1000, "{w0:?} {w1:?}");
    assert_eq!(w2.0 + w2.1, 5000);
    let (r, seen) = polls(
        &f,
        ExtractHooks {
            batch_bytes: Some(1000),
            ..Default::default()
        },
    );
    assert_eq!(r.written, 3);
    for i in 0..3 {
        assert_eq!(std::fs::read(f.target(i)).unwrap(), f.es[i].data, "{i}");
    }
    assert_eq!(seen, [0, 1, 2]);
}

#[test]
fn cancel_before_the_second_batch() {
    let f = Fx::new(
        (0..10)
            .map(|i| e("m", &format!("f{i}.nif"), noise(100 + i, i as u64), false))
            .collect(),
    );
    let done = AtomicUsize::new(0);
    let r = extract_with_hooks(
        &f.archive,
        &f.opts(Scope::All, Overwrite::No),
        &|| done.load(Ordering::SeqCst) >= 1,
        &mut |p| done.store(p.files_done, Ordering::SeqCst),
        ExtractHooks {
            batch_files: Some(4),
            ..Default::default()
        },
    );
    let r = match r {
        Err(ExtractError::Cancelled(r)) => r,
        r => panic!("not cancelled: {r:?}"),
    };
    assert_eq!(r.written, 4);
    let first4: BTreeSet<PathBuf> = (0..4).map(|i| f.rel(i)).collect();
    assert_eq!(files(&f.dest), first4);
    for i in 0..4 {
        assert_eq!(std::fs::read(f.target(i)).unwrap(), f.es[i].data);
    }

    // A cancel that arrives during the last batch changes nothing.
    let f = Fx::new(
        (0..4)
            .map(|i| e("m", &format!("f{i}.nif"), noise(100 + i, i as u64), false))
            .collect(),
    );
    let done = AtomicUsize::new(0);
    let r = extract_with_hooks(
        &f.archive,
        &f.opts(Scope::All, Overwrite::No),
        &|| done.load(Ordering::SeqCst) >= 1,
        &mut |p| done.store(p.files_done, Ordering::SeqCst),
        ExtractHooks {
            batch_files: Some(4),
            ..Default::default()
        },
    );
    let r = r.unwrap_or_else(|e| panic!("a cancel during the last batch: {e:?}"));
    assert_eq!((r.written, r.not_written.len()), (4, 0));
}

#[test]
fn a_corrupt_entry_is_listed_and_the_rest_extract() {
    let es = vec![
        e("m", "a.nif", noise(300, 1), false),
        e("m", "b.nif", compressible(2000, 2), true),
        e("m", "c.nif", noise(300, 3), false),
    ];
    let mut bytes = archive_bytes(&es);
    let magic = [0x04, 0x22, 0x4D, 0x18];
    let hits: Vec<usize> = (0..bytes.len() - 3)
        .filter(|&i| bytes[i..i + 4] == magic)
        .collect();
    assert_eq!(hits.len(), 1);
    bytes[hits[0]..hits[0] + 4].copy_from_slice(b"XXXX");
    let f = Fx::with_bytes(es, bytes);
    let r = f.run(Scope::All, Overwrite::No).unwrap();
    assert!(matches!(row(&r, 1).why, Why::Corrupt(_)), "{r:?}");
    assert_eq!(r.written, 2);
    assert!(!f.target(1).exists());
    for i in [0, 2] {
        assert_eq!(std::fs::read(f.target(i)).unwrap(), f.es[i].data);
    }
    assert_eq!(temps(&f.dest), Vec::<PathBuf>::new());
}

/// Every `progress` call of one run, in order.
fn progress_log(f: &Fx, batch_files: usize) -> (ExtractReport, Vec<Progress>) {
    let mut seen = vec![];
    let r = extract_with_hooks(
        &f.archive,
        &f.opts(Scope::All, Overwrite::No),
        &|| false,
        &mut |p| seen.push(p),
        ExtractHooks {
            batch_files: Some(batch_files),
            ..Default::default()
        },
    )
    .unwrap();
    (r, seen)
}

/// The `progress` contract the GUI's Extracting line reads (pA-m2; a pin of `extract`'s behaviour): one call per file
/// that passed the first look, a Corrupt one included, in record order after its batch; the counts only grow; the
/// totals are known from the first call; the last call has every file and every decoded byte. Its `bytes_done` is the
/// run's `bytes` only when every file was written: a Corrupt file's decoded size is counted though nothing is written.
#[test]
fn progress_counts_each_file_once() {
    let f = Fx::new(five());
    let (r, seen) = progress_log(&f, 2);
    let sizes: Vec<u64> = f.es.iter().map(|e| e.data.len() as u64).collect();
    let total: u64 = sizes.iter().sum();
    let got: Vec<(usize, usize, u64, u64)> = seen
        .iter()
        .map(|p| (p.files_done, p.files_total, p.bytes_done, p.bytes_total))
        .collect();
    let want: Vec<(usize, usize, u64, u64)> = (0..5)
        .map(|k| (k + 1, 5, sizes[..=k].iter().sum(), total))
        .collect();
    assert_eq!(got, want);
    assert_eq!((r.written, r.bytes), (5, total));

    let es = vec![
        e("m", "a.nif", noise(300, 1), false),
        e("m", "b.nif", compressible(2000, 2), true),
        e("m", "c.nif", noise(300, 3), false),
    ];
    let mut bytes = archive_bytes(&es);
    let magic = [0x04, 0x22, 0x4D, 0x18];
    let at = (0..bytes.len() - 3)
        .find(|&i| bytes[i..i + 4] == magic)
        .unwrap();
    bytes[at..at + 4].copy_from_slice(b"XXXX");
    let f = Fx::with_bytes(es, bytes);
    let (r, seen) = progress_log(&f, 64);
    assert!(matches!(row(&r, 1).why, Why::Corrupt(_)), "{r:?}");
    let got: Vec<(usize, usize, u64, u64)> = seen
        .iter()
        .map(|p| (p.files_done, p.files_total, p.bytes_done, p.bytes_total))
        .collect();
    assert_eq!(
        got,
        [(1, 3, 300, 2600), (2, 3, 2300, 2600), (3, 3, 2600, 2600)]
    );
    assert_eq!((r.written, r.bytes), (2, 600));

    // An unsafe name and a blocked target are refused before anything is read: no call, and in neither total.
    let f = Fx::new(vec![
        e("..\\evil", "a.nif", noise(100, 1), false),
        e("m", "b.nif", noise(200, 2), false),
        e("m", "c.nif", noise(300, 3), false),
    ]);
    std::fs::create_dir_all(f.target(1)).unwrap();
    let (r, seen) = progress_log(&f, 64);
    assert_eq!(r.not_written.len(), 2, "{r:?}");
    let got: Vec<(usize, usize, u64, u64)> = seen
        .iter()
        .map(|p| (p.files_done, p.files_total, p.bytes_done, p.bytes_total))
        .collect();
    assert_eq!(got, [(1, 1, 300, 300)]);
}

#[test]
fn a_destination_that_is_a_file_is_usage() {
    let f = Fx::new(five());
    std::fs::write(&f.dest, b"a file").unwrap();
    let r = f.run(Scope::All, Overwrite::No);
    assert!(matches!(r, Err(ExtractError::Usage(_))), "{r:?}");
    assert_eq!(std::fs::read(&f.dest).unwrap(), b"a file");

    // A plan that is refused creates no destination folder.
    let f = Fx::new(five());
    let r = f.run(Scope::Folder("nope".into()), Overwrite::No);
    assert!(matches!(r, Err(ExtractError::Usage(_))), "{r:?}");
    assert!(!f.dest.exists());
}

/// `dir` extended with nested folders to exactly `len` characters.
#[cfg(windows)]
fn path_of_len(dir: &Path, len: usize) -> PathBuf {
    let mut p = dir.to_path_buf();
    let mut i = 0;
    while p.as_os_str().len() + 1 + 40 < len {
        p.push(format!("{i:0>40}"));
        i += 1;
    }
    let rest = len - p.as_os_str().len() - 1;
    p.push("d".repeat(rest));
    assert_eq!(p.as_os_str().len(), len);
    p
}

#[test]
#[cfg(windows)]
fn long_paths_extract() {
    // 270: every path is past MAX_PATH. 240: `<dest>\m\a.nif` (248) fits, `<dest>\m\.sdc-extract-XXXXXX.tmp` (266)
    // does not.
    for len in [270usize, 240] {
        let mut f = Fx::new(vec![
            e("m", "a.nif", noise(500, 1), false),
            e("m", "b.nif", compressible(900, 2), true),
        ]);
        f.dest = path_of_len(&f.root, len);
        if len == 240 {
            assert!(f.target(0).as_os_str().len() < 260);
            assert!(
                f.dest
                    .join("m")
                    .join(".sdc-extract-XXXXXX.tmp")
                    .as_os_str()
                    .len()
                    > 260
            );
        }
        let r = f
            .run(Scope::All, Overwrite::No)
            .unwrap_or_else(|e| panic!("{len}: {e}"));
        assert_eq!((r.written, r.not_written.len()), (2, 0), "{len}: {r:?}");
        for i in 0..2 {
            assert_eq!(std::fs::read(f.target(i)).unwrap(), f.es[i].data, "{len}");
        }
        // the compare, and a replace, past the limit too
        std::fs::write(f.target(1), compressible(900, 3)).unwrap();
        let r = f.run(Scope::All, Overwrite::Any).unwrap();
        assert_eq!((r.unchanged, r.replaced), (1, 1), "{len}: {r:?}");
        assert_eq!(std::fs::read(f.target(1)).unwrap(), f.es[1].data, "{len}");
        assert_eq!(temps(&f.dest), Vec::<PathBuf>::new(), "{len}");
    }
}

/// The six files of the kill test, one per batch.
fn six() -> Vec<E> {
    (0..6)
        .map(|i| {
            let folder = if i < 3 { "m" } else { "t" };
            e(
                folder,
                &format!("f{i}.bin"),
                noise(300 + i, i as u64),
                i % 2 == 1,
            )
        })
        .collect()
}

/// Run by `killed_extract_then_rerun` in a child process: extracts `EXTRACT_CRASH_DIR\t.bsa` into
/// `EXTRACT_CRASH_DIR\out`, one file per batch, and aborts at claim 2: once its temp file is written (`after`), or
/// half way through writing it (`mid`).
#[test]
#[ignore = "child process of killed_extract_then_rerun; needs EXTRACT_CRASH_DIR and EXTRACT_CRASH_MODE"]
fn extract_crash_child() {
    let (Ok(dir), Ok(mode)) = (
        std::env::var("EXTRACT_CRASH_DIR"),
        std::env::var("EXTRACT_CRASH_MODE"),
    ) else {
        eprintln!(
            "skipped: EXTRACT_CRASH_DIR and EXTRACT_CRASH_MODE are set only by the kill test"
        );
        return;
    };
    let dir = PathBuf::from(dir);
    let archive = Archive::open(&dir.join("t.bsa")).unwrap();
    let mut hooks = ExtractHooks {
        batch_files: Some(1),
        ..Default::default()
    };
    match mode.as_str() {
        "after" => hooks.abort_after_staging = Some(2),
        "mid" => hooks.abort_mid_staging = Some(2),
        m => panic!("unknown mode {m}"),
    }
    let opts = ExtractOptions {
        dest: dir.join("out"),
        scope: Scope::All,
        overwrite: Overwrite::No,
    };
    let r = extract_with_hooks(&archive, &opts, &|| false, &mut |_| {}, hooks);
    panic!("extract returned instead of aborting: {r:?}");
}

/// Runs the ignored test `name` of this binary in a child process with `envs`, its output kept in `dir`; fails when
/// the filter ran no test or the child does not end within 120 s.
fn run_child(name: &str, envs: &[(&str, &Path)], dir: &Path) -> (std::process::ExitStatus, String) {
    let log = dir.join("child.log");
    let err = dir.join("child.err");
    let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", name, "--ignored", "--nocapture"])
        .args(["--test-threads", "1"])
        .stdout(std::fs::File::create(&log).unwrap())
        .stderr(std::fs::File::create(&err).unwrap());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().unwrap();
    // a hung child fails the test instead of hanging it
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            panic!("{name}: the child did not end within 120 s");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let out = format!(
        "{name}: {status:?}\n{}\n{}",
        std::fs::read_to_string(&log).unwrap_or_default(),
        std::fs::read_to_string(&err).unwrap_or_default()
    );
    assert!(
        out.contains("running 1 test"),
        "the filter ran no test: {out}"
    );
    (status, out)
}

/// Whether a process ended by `std::process::abort()`: on Windows its fast-fail status 0xC0000409, elsewhere
/// SIGABRT. A panic ends a test binary with exit code 101 instead.
fn aborted(status: &std::process::ExitStatus) -> bool {
    #[cfg(windows)]
    return status.code() == Some(0xC000_0409_u32 as i32);
    #[cfg(unix)]
    return std::os::unix::process::ExitStatusExt::signal(status) == Some(6);
}

#[test]
fn killed_extract_then_rerun() {
    for mode in ["after", "mid"] {
        let es = six();
        let bytes = archive_bytes(&es);
        let src = tempfile::tempdir().unwrap();
        let dir = src.path().to_path_buf();
        std::fs::write(dir.join("t.bsa"), &bytes).unwrap();
        let (status, out) = run_child(
            "extract_crash_child",
            &[
                ("EXTRACT_CRASH_DIR", &dir),
                ("EXTRACT_CRASH_MODE", Path::new(mode)),
            ],
            &dir,
        );
        assert!(aborted(&status), "the child did not abort: {out}");
        let dest = dir.join("out");
        assert!(dest.join("reached").is_file(), "no reached marker: {out}");

        // Before any rerun: the first two final files are complete, the third final name is absent.
        let target = |i: usize| {
            let folder = if i < 3 { "m" } else { "t" };
            dest.join(folder).join(format!("f{i}.bin"))
        };
        for (i, en) in es.iter().enumerate().take(2) {
            assert_eq!(std::fs::read(target(i)).unwrap(), en.data, "{mode} {i}");
        }
        for i in 2..6 {
            assert!(!target(i).exists(), "{mode} {i}");
        }
        let staged = temps(&dest);
        assert_eq!(staged.len(), 1, "{mode}: {staged:?}");
        assert_eq!(staged[0].parent(), Some(Path::new("m")), "{mode}");
        let staged_len = std::fs::metadata(dest.join(&staged[0])).unwrap().len();
        let want = if mode == "mid" {
            es[2].data.len() as u64 / 2
        } else {
            es[2].data.len() as u64
        };
        assert_eq!(staged_len, want, "{mode}");

        let archive = Archive::open(&dir.join("t.bsa")).unwrap();
        let opts = ExtractOptions {
            dest: dest.clone(),
            scope: Scope::All,
            overwrite: Overwrite::No,
        };
        let r = extract(&archive, &opts, &|| false, &mut |_| {}).unwrap();
        assert_eq!((r.written, r.unchanged), (4, 2), "{mode}: {r:?}");
        assert_eq!(r.not_written, [], "{mode}");
        for (i, en) in es.iter().enumerate() {
            assert_eq!(std::fs::read(target(i)).unwrap(), en.data, "{mode} {i}");
        }
        // accepted limit: a killed run's staging file stays
        assert_eq!(temps(&dest), staged, "{mode}");
    }
}

#[test]
fn an_existing_reached_marker_is_never_overwritten() {
    let src = tempfile::tempdir().unwrap();
    let dir = src.path().to_path_buf();
    std::fs::write(dir.join("t.bsa"), archive_bytes(&six())).unwrap();
    std::fs::create_dir(dir.join("out")).unwrap();
    std::fs::write(dir.join("out").join("reached"), b"keep").unwrap();
    let (status, out) = run_child(
        "extract_crash_child",
        &[
            ("EXTRACT_CRASH_DIR", &dir),
            ("EXTRACT_CRASH_MODE", Path::new("after")),
        ],
        &dir,
    );
    // a marker that cannot be made new is a setup failure: a panic (exit code 101), not the abort the test waits for
    assert!(!aborted(&status), "{out}");
    assert_eq!(status.code(), Some(101), "{out}");
    assert!(out.contains("could not be made new"), "{out}");
    assert_eq!(
        std::fs::read(dir.join("out").join("reached")).unwrap(),
        b"keep"
    );
}

/// Run by `a_relative_destination_is_resolved_once` in a child process (it changes the working directory): from
/// `EXTRACT_CWD_DIR\a`, extracts `EXTRACT_CWD_DIR\t.bsa` into the relative `out` with `Overwrite::Any`, and moves to
/// `EXTRACT_CWD_DIR\b` once the new bytes are staged.
#[test]
#[ignore = "child process of a_relative_destination_is_resolved_once; needs EXTRACT_CWD_DIR"]
fn extract_cwd_child() {
    let Ok(dir) = std::env::var("EXTRACT_CWD_DIR") else {
        eprintln!(
            "skipped: EXTRACT_CWD_DIR is set only by a_relative_destination_is_resolved_once"
        );
        return;
    };
    let dir = PathBuf::from(dir);
    std::env::set_current_dir(dir.join("a")).unwrap();
    let archive = Archive::open(&dir.join("t.bsa")).unwrap();
    let b = dir.join("b");
    let hooks = ExtractHooks {
        after_staging: Some(Box::new(move |_| std::env::set_current_dir(&b).unwrap())),
        ..Default::default()
    };
    let opts = ExtractOptions {
        dest: PathBuf::from("out"),
        scope: Scope::All,
        overwrite: Overwrite::Any,
    };
    let r = extract_with_hooks(&archive, &opts, &|| false, &mut |_| {}, hooks).unwrap();
    println!("report: {r:?}");
}

#[test]
fn a_relative_destination_is_resolved_once() {
    let src = tempfile::tempdir().unwrap();
    let dir = src.path().to_path_buf();
    let entry = noise(300, 1);
    let es = vec![e("t", "f.bin", entry.clone(), false)];
    std::fs::write(dir.join("t.bsa"), archive_bytes(&es)).unwrap();
    let file = |side: &str| dir.join(side).join("out").join("t").join("f.bin");
    for (side, seed) in [("a", 50), ("b", 51)] {
        std::fs::create_dir_all(file(side).parent().unwrap()).unwrap();
        std::fs::write(file(side), noise(300, seed)).unwrap();
    }
    let (status, out) = run_child("extract_cwd_child", &[("EXTRACT_CWD_DIR", &dir)], &dir);
    assert!(status.success(), "{out}");
    // the file looked at is the file replaced; the other folder's file stays
    assert_eq!(std::fs::read(file("a")).unwrap(), entry, "{out}");
    assert_eq!(std::fs::read(file("b")).unwrap(), noise(300, 51), "{out}");
}

/// Run by `a_relative_destination_is_resolved_before_the_first_filesystem_call` in a child process: from
/// `EXTRACT_CWD_DIR\a`, extracts `EXTRACT_CWD_DIR\t.bsa` into the relative `out`, which does not exist yet, and moves
/// to `EXTRACT_CWD_DIR\b` right after the plan, before the destination is looked at.
#[test]
#[ignore = "child process of a_relative_destination_is_resolved_before_the_first_filesystem_call; needs EXTRACT_CWD_DIR"]
fn extract_cwd_plan_child() {
    let Ok(dir) = std::env::var("EXTRACT_CWD_DIR") else {
        eprintln!(
            "skipped: EXTRACT_CWD_DIR is set only by a_relative_destination_is_resolved_before_the_first_filesystem_call"
        );
        return;
    };
    let dir = PathBuf::from(dir);
    std::env::set_current_dir(dir.join("a")).unwrap();
    let archive = Archive::open(&dir.join("t.bsa")).unwrap();
    let b = dir.join("b");
    let hooks = ExtractHooks {
        after_plan: Some(Box::new(move || std::env::set_current_dir(&b).unwrap())),
        ..Default::default()
    };
    let opts = ExtractOptions {
        dest: PathBuf::from("out"),
        scope: Scope::All,
        overwrite: Overwrite::No,
    };
    let r = extract_with_hooks(&archive, &opts, &|| false, &mut |_| {}, hooks).unwrap();
    println!("report: {r:?}");
}

#[test]
fn a_relative_destination_is_resolved_before_the_first_filesystem_call() {
    let src = tempfile::tempdir().unwrap();
    let dir = src.path().to_path_buf();
    let entry = noise(300, 1);
    let es = vec![e("t", "f.bin", entry.clone(), false)];
    std::fs::write(dir.join("t.bsa"), archive_bytes(&es)).unwrap();
    std::fs::create_dir_all(dir.join("a")).unwrap();
    std::fs::create_dir_all(dir.join("b")).unwrap();
    let (status, out) = run_child("extract_cwd_plan_child", &[("EXTRACT_CWD_DIR", &dir)], &dir);
    assert!(status.success(), "{out}");
    assert_eq!(
        std::fs::read(dir.join("a").join("out").join("t").join("f.bin")).unwrap(),
        entry,
        "{out}"
    );
    assert!(!dir.join("b").join("out").exists(), "{out}");
}

#[test]
fn an_entry_that_grows_after_sizing_is_corrupt() {
    // File 1 is rewritten in place inside the open archive after file 0's batch: the same record length, now
    // declaring and decoding 5,000 bytes instead of the 200 it was sized (and charged) at.
    let es = vec![
        e("m", "a.bin", noise(100, 1), false),
        e("m", "b.bin", noise(200, 2), true),
    ];
    let f = Fx::new(es);
    let bytes = std::fs::read(f.archive.path()).unwrap();
    let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    // record 1: header, one folder record, the folder's name, record 0, then its hash
    let rec = 36 + 24 + 3 + 16 + 8;
    let len = (u32_at(rec) & 0x3FFF_FFFF) as usize;
    let off = u32_at(rec + 4) as u64;
    let grown = compressible(5000, 3);
    let mut blob = (grown.len() as u32).to_le_bytes().to_vec();
    lz4f::compress_frame(&grown, &mut blob).unwrap();
    // pad to the record's length with a skippable frame (magic 0x184D2A50, its length, then that many bytes)
    let pad = len - blob.len() - 8;
    blob.extend(0x184D_2A50_u32.to_le_bytes());
    blob.extend((pad as u32).to_le_bytes());
    blob.resize(len, 0);
    assert_eq!(
        lz4f::decompress_frame(&blob[4..], grown.len()).unwrap(),
        grown
    );
    let path = f.archive.path().to_path_buf();
    let hooks = ExtractHooks {
        batch_files: Some(1),
        after_staging: Some(Box::new(move |k| {
            if k == 0 {
                use std::io::{Seek, SeekFrom, Write};
                let mut w = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
                w.seek(SeekFrom::Start(off)).unwrap();
                w.write_all(&blob).unwrap();
            }
        })),
        ..Default::default()
    };
    let r = f.hooked(Scope::All, Overwrite::No, hooks).unwrap();
    assert_eq!(r.written, 1, "{r:?}");
    assert!(matches!(row(&r, 1).why, Why::Corrupt(_)), "{r:?}");
    assert!(!f.target(1).exists());
}
