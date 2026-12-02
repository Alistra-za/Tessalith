//! `sdc bsa list` and `sdc bsa extract` (Note IL3). Archives come from the vfs fixture builder, in temp folders.
#[path = "../../vfs/tests/common/mod.rs"]
mod bsa_fixture;
mod common;

use bsa_fixture::{build, compressible, noise, Rec};
use std::path::{Path, PathBuf};

fn run(args: &[&str]) -> (i32, String, String) {
    let o = common::sdc().arg("bsa").args(args).output().unwrap();
    (
        o.status.code().unwrap(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn rec<'a>(folder: &'a [u8], file: &'a [u8], data: &'a [u8], lz4: bool) -> Rec<'a> {
    Rec {
        folder,
        file,
        data,
        lz4,
    }
}

struct Fx {
    dir: tempfile::TempDir,
}

impl Fx {
    fn new() -> Fx {
        Fx {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn put(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.dir.path().join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn out(&self) -> PathBuf {
        self.dir.path().join("out")
    }

    /// Flags 0x7 (compressed by default), file flags 0x1.
    fn archive(&self, recs: &[Rec]) -> PathBuf {
        self.put("t.bsa", &build(recs, true, false, 0x1))
    }
}

/// The columns of every line after the first.
fn rows(stdout: &str) -> Vec<Vec<&str>> {
    stdout
        .lines()
        .skip(1)
        .map(|l| l.split('\t').collect())
        .collect()
}

#[test]
fn list_prints_the_header_and_every_file() {
    let fx = Fx::new();
    let big = compressible(500, 1);
    let raw = noise(100, 2);
    // Record order is b, A, c: the listing sorts by lowercased name instead.
    let a = fx.archive(&[
        rec(b"meshes", b"b.nif", &raw, false),
        rec(b"meshes", b"A.nif", &big, true),
        rec(b"textures", b"c.dds", &big, true),
    ]);
    let (code, out, err) = run(&["list", &s(&a)]);
    assert_eq!(code, 0, "{err}");
    let first = out.lines().next().unwrap();
    assert!(
        first.starts_with(
            "t.bsa  v105  flags 0x7 (folder names, file names, compressed)  file flags 0x1 (meshes)  3 files  2 folders  "
        ),
        "{first}"
    );
    assert!(first.ends_with(" MiB"), "{first}");
    let r = rows(&out);
    assert_eq!(r.len(), 3, "{out}");
    assert!(r.iter().all(|c| c.len() == 4), "{out}");
    let names: Vec<&str> = r.iter().map(|c| c[3]).collect();
    assert_eq!(names, [r"meshes\A.nif", r"meshes\b.nif", r"textures\c.dds"]);
    // A stored file: equal sizes.
    assert_eq!(r[1][..3], ["100", "100", "stored"]);
    // An LZ4 file: decoded size 500, a smaller stored size.
    assert_eq!(r[0][0], "500");
    assert_eq!(r[0][2], "lz4");
    assert!(r[0][1].parse::<u64>().unwrap() < 500, "{out}");
}

#[test]
fn list_sha256_matches_the_bytes() {
    let fx = Fx::new();
    let a = fx.archive(&[
        rec(b"meshes", b"a.nif", b"abc", true),
        rec(b"meshes", b"e.nif", b"", false),
    ]);
    let (code, out, err) = run(&["list", &s(&a), "--sha256"]);
    assert_eq!(code, 0, "{err}");
    let r = rows(&out);
    assert_eq!(
        r[0][0],
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        r[1][0],
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(r[0].len(), 5, "{out}");
    assert_eq!(r[0][4], r"meshes\a.nif");
}

#[test]
fn list_goes_on_past_a_bad_entry() {
    let fx = Fx::new();
    let mut bytes = build(
        &[
            rec(b"meshes", b"z.nif", b"good bytes", false),
            rec(b"meshes", b"bad\n\t.nif", b"never read", false),
        ],
        false,
        false,
        0x1,
    );
    // One folder: header 36, folder record 24, folder name 8, so the file records start at 68 and the second one's
    // offset field is the last 4 bytes of its 16.
    let at = 68 + 16 + 12;
    bytes[at..at + 4].copy_from_slice(&0x7FFF_FFF0u32.to_le_bytes());
    let a = fx.put("t.bsa", &bytes);
    let (code, out, err) = run(&["list", &s(&a)]);
    assert_eq!(code, 1, "{out}\n{err}");
    let r = rows(&out);
    assert_eq!(r.len(), 2, "{out}");
    // The bad row sorts first; the good one after it proves the listing went on.
    assert_eq!(r[0], ["-", "-", "stored", r"meshes\bad\x0A\x09.nif"]);
    assert_eq!(r[1], ["10", "10", "stored", r"meshes\z.nif"]);
    assert_eq!(
        err.trim_end(),
        r"sdc: warning: meshes\bad\x0A\x09.nif: corrupt archive: meshes/bad\x0A\x09.nif: data past end of file"
    );
}

#[test]
fn list_escapes_control_bytes() {
    let fx = Fx::new();
    let a = fx.archive(&[
        rec(b"meshes", b"x\ty.nif", b"one", false),
        rec(b"meshes", b"z\x7f.nif", b"two", false),
        rec(b"meshes", b"plain.nif", b"three", false),
    ]);
    let (code, out, err) = run(&["list", &s(&a)]);
    assert_eq!(code, 0, "{err}");
    let r = rows(&out);
    assert_eq!(r.len(), 3, "{out}");
    assert!(r.iter().all(|c| c.len() == 4), "{out}");
    assert!(out.contains(r"x\x09y.nif"), "{out}");
    assert!(out.contains(r"z\x7F.nif"), "{out}");
}

fn three(fx: &Fx) -> PathBuf {
    fx.archive(&[
        rec(b"meshes", b"A.NIF", b"mesh bytes a", false),
        rec(b"meshes", b"b.nif", &compressible(300, 3), true),
        rec(b"textures", b"a.dds", &noise(70, 4), false),
    ])
}

#[test]
fn extract_writes_the_files() {
    let fx = Fx::new();
    let a = three(&fx);
    let out = fx.out();
    let (code, so, err) = run(&["extract", &s(&a), "--out", &s(&out)]);
    assert_eq!(code, 0, "{err}");
    assert!(so.starts_with("extracted 3 files (0.0 MiB) to "), "{so}");
    assert!(so.contains(&s(&out)), "{so}");
    assert_eq!(
        std::fs::read(out.join("meshes").join("A.NIF")).unwrap(),
        b"mesh bytes a"
    );
    assert_eq!(
        std::fs::read(out.join("meshes").join("b.nif")).unwrap(),
        compressible(300, 3)
    );
    assert_eq!(
        std::fs::read(out.join("textures").join("a.dds")).unwrap(),
        noise(70, 4)
    );
    // The same run again changes nothing.
    let (code, so, err) = run(&["extract", &s(&a), "--out", &s(&out)]);
    assert_eq!(code, 0, "{err}");
    assert!(so.starts_with("extracted 0 files"), "{so}");
    assert!(so.contains("unchanged: 3"), "{so}");
    assert!(!so.contains("replaced"), "{so}");
}

#[test]
fn extract_keeps_a_different_file_and_exits_1() {
    let fx = Fx::new();
    let a = three(&fx);
    let out = fx.out();
    let mine = out.join("meshes").join("A.NIF");
    std::fs::create_dir_all(mine.parent().unwrap()).unwrap();
    std::fs::write(&mine, b"my own edit").unwrap();
    let (code, so, err) = run(&["extract", &s(&a), "--out", &s(&out)]);
    assert_eq!(code, 1, "{so}\n{err}");
    assert!(so.starts_with("extracted 2 files"), "{so}");
    assert!(err.contains("Not written (1):"), "{err}");
    assert!(
        err.contains(&format!("  {}: a different file is there", mine.display())),
        "{err}"
    );
    assert!(err.contains("run again with --overwrite"), "{err}");
    assert_eq!(std::fs::read(&mine).unwrap(), b"my own edit");

    let (code, so, err) = run(&["extract", &s(&a), "--out", &s(&out), "--overwrite"]);
    assert_eq!(code, 0, "{so}\n{err}");
    assert!(so.starts_with("extracted 1 files"), "{so}");
    assert!(so.contains("replaced: 1"), "{so}");
    assert!(so.contains("unchanged: 2"), "{so}");
    assert!(err.is_empty(), "{err}");
    assert_eq!(std::fs::read(&mine).unwrap(), b"mesh bytes a");
}

#[test]
fn extract_lists_an_unsafe_name() {
    let fx = Fx::new();
    let a = fx.archive(&[
        rec(b"..", b"x", b"escape", false),
        rec(b"meshes", b"ok.nif", b"fine", false),
    ]);
    let out = fx.out();
    let (code, so, err) = run(&["extract", &s(&a), "--out", &s(&out)]);
    assert_eq!(code, 1, "{so}\n{err}");
    assert!(so.starts_with("extracted 1 files"), "{so}");
    assert!(err.contains("Not written (1):"), "{err}");
    assert!(
        err.contains(r"  ..\x: the stored name is not safe to write"),
        "{err}"
    );
    assert!(!err.contains("--overwrite"), "{err}");
    assert!(!fx.dir.path().join("x").exists());
    assert!(out.join("meshes").join("ok.nif").is_file());
    let beside = std::fs::read_dir(fx.dir.path()).unwrap().count();
    assert_eq!(beside, 2, "only t.bsa and out");
}

fn scoped(fx: &Fx) -> PathBuf {
    fx.archive(&[
        rec(b"meshes", b"A.NIF", b"a", false),
        rec(b"meshes\\sub", b"b.nif", b"b", false),
        rec(b"textures", b"a.dds", b"c", false),
        rec(b"textures", b"z.dds", b"d", false),
    ])
}

fn written(out: &Path) -> Vec<String> {
    let mut v = vec![];
    let mut stack = vec![out.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                v.push(
                    p.strip_prefix(out)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    v.sort();
    v
}

#[test]
fn extract_folder_and_file_scopes() {
    let fx = Fx::new();
    let a = scoped(&fx);
    let out = fx.out();
    let (code, _, err) = run(&["extract", &s(&a), "--out", &s(&out), "--folder", "MESHES"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(written(&out), ["meshes/A.NIF", "meshes/sub/b.nif"]);

    let out2 = fx.dir.path().join("out2");
    let (code, so, err) = run(&[
        "extract",
        &s(&a),
        "--out",
        &s(&out2),
        "--file",
        r"MESHES\A.NIF",
        "--file",
        "textures/a.dds",
    ]);
    assert_eq!(code, 0, "{err}");
    assert!(so.starts_with("extracted 2 files"), "{so}");
    assert_eq!(written(&out2), ["meshes/A.NIF", "textures/a.dds"]);

    for bad in [["--folder", "nope"], ["--file", "nope.nif"]] {
        let out3 = fx.dir.path().join("out3");
        let (code, so, err) = run(&["extract", &s(&a), "--out", &s(&out3), bad[0], bad[1]]);
        assert_eq!(code, 2, "{so}\n{err}");
        assert!(err.contains("nope"), "{err}");
        assert!(!out3.exists(), "the destination was created");
    }
    // One name that exists beside one that does not is still a usage error, and nothing is written.
    let out4 = fx.dir.path().join("out4");
    let (code, _, err) = run(&[
        "extract",
        &s(&a),
        "--out",
        &s(&out4),
        "--file",
        r"meshes\a.nif",
        "--file",
        "nope.nif",
    ]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("nope.nif"), "{err}");
    assert!(!out4.exists());
}

#[test]
fn a_destination_that_is_a_file_is_exit_2() {
    let fx = Fx::new();
    let a = three(&fx);
    let f = fx.put("out", b"not a folder");
    let (code, _, err) = run(&["extract", &s(&a), "--out", &s(&f)]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("is a file, not a folder"), "{err}");
}

#[test]
fn not_an_archive_is_exit_2() {
    let fx = Fx::new();
    let f = fx.put(
        "t.bsa",
        b"this is only text, long enough to be read as a header and then some",
    );
    let (code, _, err) = run(&["list", &s(&f)]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("not a BSA archive"), "{err}");
    let (code, _, err) = run(&["extract", &s(&f), "--out", &s(&fx.out())]);
    assert_eq!(code, 2, "{err}");
}

#[test]
fn a_missing_archive_is_exit_3() {
    let fx = Fx::new();
    let gone = fx.dir.path().join("gone.bsa");
    let (code, _, err) = run(&["list", &s(&gone)]);
    assert_eq!(code, 3, "{err}");
    let (code, _, err) = run(&["extract", &s(&gone), "--out", &s(&fx.out())]);
    assert_eq!(code, 3, "{err}");
    assert!(!fx.out().exists());
}

#[test]
fn a_failed_write_of_the_listing_is_exit_3() {
    let fx = Fx::new();
    let a = three(&fx);
    // A read-only handle as stdout: every write to it fails.
    let ro = std::fs::File::open(fx.put("ro.txt", b"x")).unwrap();
    let o = common::sdc()
        .args(["bsa", "list", &s(&a)])
        .stdout(ro)
        .output()
        .unwrap();
    assert_eq!(
        o.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}

#[test]
fn a_closed_pipe_ends_the_listing_quietly() {
    let fx = Fx::new();
    let a = three(&fx);
    let mut c = common::sdc()
        .args(["bsa", "list", &s(&a)])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(c.stdout.take());
    let o = c.wait_with_output().unwrap();
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(
        o.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}

#[test]
fn not_written_rows_sort_by_path_before_the_reason() {
    let fx = Fx::new();
    let a = fx.archive(&[
        rec(b"m", b"a.dds", b"two", false),
        rec(b"m", b"a", b"one", false),
    ]);
    let out = fx.out();
    std::fs::create_dir_all(out.join("m")).unwrap();
    std::fs::write(out.join("m").join("a"), b"mine").unwrap();
    std::fs::write(out.join("m").join("a.dds"), b"mine").unwrap();
    let (code, _, err) = run(&["extract", &s(&a), "--out", &s(&out)]);
    assert_eq!(code, 1, "{err}");
    let rows: Vec<&str> = err.lines().filter(|l| l.starts_with("  ")).collect();
    let (first, second) = (out.join("m").join("a"), out.join("m").join("a.dds"));
    assert_eq!(
        rows,
        [
            format!("  {}: a different file is there", first.display()),
            format!("  {}: a different file is there", second.display())
        ]
    );
}

#[test]
fn a_relative_out_is_shown_as_an_absolute_path_everywhere() {
    let fx = Fx::new();
    let a = fx.archive(&[rec(b"m", b"a", b"one", false)]);
    // A folder where the file belongs: its reason names the path too.
    std::fs::create_dir_all(fx.out().join("m").join("a")).unwrap();
    let o = common::sdc()
        .current_dir(fx.dir.path())
        .args(["bsa", "extract", &s(&a), "--out", "out"])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(1), "{err}");
    let abs = s(&fx.out().join("m").join("a"));
    assert!(
        err.contains(&format!("  {abs}: {abs} is a link or a folder")),
        "{err}"
    );
    let so = String::from_utf8_lossy(&o.stdout);
    assert!(so.contains(&format!("to {}", s(&fx.out()))), "{so}");
}

#[test]
fn extract_never_writes_over_the_archive_it_reads() {
    let fx = Fx::new();
    std::fs::create_dir(fx.dir.path().join("arc")).unwrap();
    let bytes = build(
        &[
            rec(b"arc", b"t.bsa", b"would replace the archive", false),
            rec(b"arc", b"other.nif", b"fine", false),
        ],
        false,
        false,
        0x1,
    );
    let a = fx.dir.path().join("arc").join("t.bsa");
    std::fs::write(&a, &bytes).unwrap();
    let (code, so, err) = run(&["extract", &s(&a), "--out", &s(fx.dir.path()), "--overwrite"]);
    assert_eq!(code, 1, "{so}\n{err}");
    assert_eq!(std::fs::read(&a).unwrap(), bytes);
    assert!(err.contains("is the archive being read"), "{err}");
    assert!(!err.contains("run again with --overwrite"), "{err}");
    assert_eq!(
        std::fs::read(a.with_file_name("other.nif")).unwrap(),
        b"fine"
    );
}

#[test]
fn an_old_version_is_exit_2() {
    let fx = Fx::new();
    let mut bytes = build(&[rec(b"meshes", b"a.nif", b"x", false)], false, false, 1);
    bytes[4..8].copy_from_slice(&104u32.to_le_bytes());
    let a = fx.put("t.bsa", &bytes);
    let (code, _, err) = run(&["list", &s(&a)]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("105"), "{err}");
}
