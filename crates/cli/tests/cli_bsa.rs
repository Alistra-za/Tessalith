//! `sdc bsa list` and `sdc bsa extract` (Note IL3). Archives come from the vfs fixture builder, in temp folders.
#[path = "../../vfs/tests/common/mod.rs"]
mod bsa_fixture;
mod common;

use bsa_fixture::{build, compressible, noise, Rec};
use std::path::{Path, PathBuf};
use std::process::Stdio;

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

/// The temp folder with its long names: `sdc` prints resolved paths, and a CI runner's `TEMP` can be an 8.3 short
/// path (a `RUNNER~1` folder), which expected strings built from it would not match.
fn long_temp() -> PathBuf {
    let p = std::fs::canonicalize(std::env::temp_dir()).unwrap();
    match p.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => p,
    }
}

struct Fx {
    dir: tempfile::TempDir,
}

impl Fx {
    fn new() -> Fx {
        Fx {
            dir: tempfile::tempdir_in(long_temp()).unwrap(),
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
    // Record order is B, a, c. The raw names sort B first; the listing ignores ASCII case.
    let a = fx.archive(&[
        rec(b"meshes", b"B.nif", &raw, false),
        rec(b"meshes", b"a.nif", &big, true),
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
    // B12: a small archive prints bytes or KiB, not `0.0 MiB`.
    let size = std::fs::metadata(&a).unwrap().len();
    assert!(
        first.ends_with(&format!("  {}", vfs::fmt::human(size))),
        "{first}"
    );
    assert!(first.ends_with("  458 B"), "{first}");
    let r = rows(&out);
    assert_eq!(r.len(), 3, "{out}");
    assert!(r.iter().all(|c| c.len() == 4), "{out}");
    let names: Vec<&str> = r.iter().map(|c| c[3]).collect();
    assert_eq!(names, [r"meshes\a.nif", r"meshes\B.nif", r"textures\c.dds"]);
    // A stored file: equal sizes.
    assert_eq!(r[1][..3], ["100", "100", "stored"]);
    // An LZ4 file: decoded size 500, a smaller stored size.
    assert_eq!(r[0][0], "500");
    assert_eq!(r[0][2], "lz4");
    assert!(r[0][1].parse::<u64>().unwrap() < 500, "{out}");
}

/// B12 guard: from 1 MiB up the unit is MiB.
#[test]
fn list_header_says_mib_from_one_mib() {
    let fx = Fx::new();
    let a = fx.archive(&[rec(b"meshes", b"big.nif", &noise(1 << 21, 5), false)]);
    let (code, out, err) = run(&["list", &s(&a)]);
    assert_eq!(code, 0, "{err}");
    let first = out.lines().next().unwrap();
    assert!(first.ends_with("  2.0 MiB"), "{first}");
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
    // B12: 12 + 300 + 70 bytes.
    assert!(so.starts_with("extracted 3 files (382 B) to "), "{so}");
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
    // B21's CLI guard: the CLI keeps `unchanged`, where the GUI says "already there".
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
    assert!(so.starts_with("extracted 1 file ("), "{so}");
    assert!(so.contains("replaced: 1"), "{so}");
    // B21's CLI guard, as above.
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
    assert!(so.starts_with("extracted 1 file ("), "{so}");
    assert!(err.contains("Not written (1):"), "{err}");
    assert!(
        err.contains(r"  ..\x: the name in the archive is not safe to write"),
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

/// A lone separator names no folder, even in an archive with a file at the root (Note IW1): exit 2, the argument as
/// typed, nothing created.
#[test]
fn extract_folder_lone_separator_is_a_usage_error() {
    let fx = Fx::new();
    let a = fx.archive(&[
        rec(b"", b"r.nif", b"root", false),
        rec(b"meshes", b"a.nif", b"a", false),
    ]);
    for bad in ["/", r"\"] {
        let out = fx.dir.path().join("out_sep");
        let (code, so, err) = run(&["extract", &s(&a), "--out", &s(&out), "--folder", bad]);
        assert_eq!(code, 2, "{bad:?}: {so}\n{err}");
        assert!(err.contains(&format!("no files under {bad}")), "{err}");
        assert!(!out.exists(), "the destination was created");
    }
}

#[test]
fn extract_folder_and_file_scopes() {
    let fx = Fx::new();
    let a = scoped(&fx);
    let out = fx.out();
    let (code, _, err) = run(&["extract", &s(&a), "--out", &s(&out), "--folder", "MESHES"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(written(&out), ["meshes/A.NIF", "meshes/sub/b.nif"]);

    // Note IW1: a trailing separator names the same folder.
    let out_slash = fx.dir.path().join("out_slash");
    let (code, _, err) = run(&[
        "extract",
        &s(&a),
        "--out",
        &s(&out_slash),
        "--folder",
        "MESHES/",
    ]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(written(&out_slash), ["meshes/A.NIF", "meshes/sub/b.nif"]);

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

/// B14 (Note IY3): a folder is a usage error, not an I/O error.
#[test]
fn list_of_a_folder_is_a_usage_error() {
    let fx = Fx::new();
    let folder = fx.dir.path().to_path_buf();
    let (code, _, err) = run(&["list", &s(&folder)]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("is a folder, not an archive"), "{err}");
    let other = tempfile::tempdir().unwrap();
    let (code, _, err) = run(&["extract", &s(&folder), "--out", &s(other.path())]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("is a folder, not an archive"), "{err}");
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

/// A stdout whose reader is already gone: every write fails with a broken pipe, with no timing involved.
fn closed_pipe() -> Stdio {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    Stdio::from(writer)
}

/// A closed pipe is the reader going away, not a failed write: the listing stops quietly and the exit stays 0.
#[test]
fn a_listing_into_a_closed_pipe_is_exit_0() {
    let fx = Fx::new();
    let a = three(&fx);
    let o = common::sdc()
        .args(["bsa", "list", &s(&a)])
        .stdout(closed_pipe())
        .output()
        .unwrap();
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}

#[test]
fn an_extract_summary_into_a_closed_pipe_is_exit_0() {
    let fx = Fx::new();
    let a = three(&fx);
    let out = fx.out();
    let o = common::sdc()
        .args(["bsa", "extract", &s(&a), "--out", &s(&out)])
        .stdout(closed_pipe())
        .output()
        .unwrap();
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert_eq!(
        std::fs::read(out.join("textures").join("a.dds")).unwrap(),
        noise(70, 4)
    );
}

#[test]
fn a_failed_write_of_the_extract_summary_is_exit_3_and_keeps_the_not_written_rows() {
    let fx = Fx::new();
    let a = three(&fx);
    let out = fx.out();
    let mine = out.join("meshes").join("A.NIF");
    std::fs::create_dir_all(mine.parent().unwrap()).unwrap();
    std::fs::write(&mine, b"my own edit").unwrap();
    // A read-only handle as stdout: every write to it fails.
    let ro = std::fs::File::open(fx.put("ro.txt", b"x")).unwrap();
    let o = common::sdc()
        .args(["bsa", "extract", &s(&a), "--out", &s(&out)])
        .stdout(ro)
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(3), "{err}");
    assert!(err.contains("cannot write the summary"), "{err}");
    assert!(err.contains("Not written (1):"), "{err}");
    assert_eq!(std::fs::read(&mine).unwrap(), b"my own edit");
    assert_eq!(
        std::fs::read(out.join("textures").join("a.dds")).unwrap(),
        noise(70, 4),
        "the files are written before the summary"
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

/// `Fx`'s `MyMod` folder filled with the shared seven-file mod plus an unpackable `readme.txt` at its root.
fn mod_input(fx: &Fx) -> (PathBuf, Vec<(String, Vec<u8>)>) {
    let input = fx.dir.path().join("MyMod");
    std::fs::create_dir(&input).unwrap();
    let files = bsa_fixture::mod_folder(&input);
    (input, files)
}

fn names_listed(archive: &Path) -> Vec<String> {
    let (code, so, err) = run(&["list", &s(archive)]);
    assert_eq!(code, 0, "{err}");
    so.lines()
        .skip(1)
        .map(|l| l.rsplit('\t').next().unwrap().to_string())
        .collect()
}

#[test]
fn create_writes_one_archive_and_prints_the_summary() {
    let fx = Fx::new();
    let (input, _) = mod_input(&fx);
    let (code, so, err) = run(&["create", &s(&input), "--out", &s(&fx.out())]);
    assert_eq!(code, 0, "{so}\n{err}");
    let line = so.lines().find(|l| l.starts_with("MyMod.bsa")).expect(&so);
    assert!(line.contains("7 files (3 LZ4, 4 stored)"), "{line}");
    assert!(line.contains("flags 0x7"), "{line}");
    assert!(line.contains("file flags 0x1B"), "{line}");
    assert!(so.contains("loose: 1 file\n"), "{so}");
    assert!(so.contains("  readme.txt (not in a folder)"), "{so}");
    let archive = fx.out().join("MyMod.bsa");
    assert_eq!(names_listed(&archive).len(), 7);
}

/// B5: a count of one reads "1 file". The CLI keeps `stored` (its reference defines it), `unchanged: N` and
/// `Not written (N):`, which B21 leaves to the CLI alone (see `extract_writes_the_files`).
#[test]
fn one_file_reads_singular() {
    let fx = Fx::new();
    let input = fx.dir.path().join("MyMod");
    let mesh = input.join("meshes");
    std::fs::create_dir_all(&mesh).unwrap();
    std::fs::write(mesh.join("a.nif"), compressible(300, 1)).unwrap();
    std::fs::write(input.join("readme.txt"), b"notes").unwrap();
    let (code, so, err) = run(&["create", &s(&input), "--out", &s(&fx.out())]);
    assert_eq!(code, 0, "{so}\n{err}");
    let line = so.lines().find(|l| l.starts_with("MyMod.bsa")).expect(&so);
    assert!(line.contains("  1 file (1 LZ4, 0 stored)  "), "{line}");
    assert!(so.contains("loose: 1 file\n"), "{so}");

    let a = fx.archive(&[rec(b"meshes", b"only.nif", b"one", false)]);
    let (code, so, err) = run(&["extract", &s(&a), "--out", &s(&fx.dir.path().join("x"))]);
    assert_eq!(code, 0, "{err}");
    assert!(so.starts_with("extracted 1 file ("), "{so}");
}

#[test]
fn create_uncompressed() {
    let fx = Fx::new();
    let (input, _) = mod_input(&fx);
    let (code, so, err) = run(&[
        "create",
        &s(&input),
        "--out",
        &s(&fx.out()),
        "--uncompressed",
    ]);
    assert_eq!(code, 0, "{so}\n{err}");
    let line = so.lines().find(|l| l.starts_with("MyMod.bsa")).expect(&so);
    assert!(line.contains("(0 LZ4, 7 stored)"), "{line}");
    assert!(line.contains("flags 0x3"), "{line}");
}

#[test]
fn create_splits_and_writes_plugins() {
    let fx = Fx::new();
    let (input, _) = mod_input(&fx);
    // Stored files fill X.bsa; a texture then misses it and opens the textures archive; the last one misses that too.
    for (i, n) in ["two", "three", "four"].iter().enumerate() {
        std::fs::write(
            input.join(format!(r"textures\a\{n}.dds")),
            noise(9000, 7 + i as u64),
        )
        .unwrap();
    }
    let (code, so, err) = run(&[
        "create",
        &s(&input),
        "--name",
        "X",
        "--out",
        &s(&fx.out()),
        "--max-size",
        "20000",
    ]);
    assert_eq!(code, 0, "{so}\n{err}");
    for want in ["X.bsa", "X - Textures.bsa", "X1.bsa", "wrote X1.esp"] {
        assert!(
            so.lines().any(|l| l.starts_with(want)),
            "no line starting {want}:\n{so}"
        );
    }
    assert!(fx.out().join("X1.esp").is_file());
}

/// Note IW3: a decimal and the 2 GiB limit are accepted; a bad value names itself and exits 2.
#[test]
fn max_size_takes_decimals_and_two_gib() {
    for size in ["1.5G", "2G"] {
        let fx = Fx::new();
        let (input, _) = mod_input(&fx);
        let (code, so, err) = run(&[
            "create",
            &s(&input),
            "--name",
            "X",
            "--out",
            &s(&fx.out()),
            "--max-size",
            size,
        ]);
        assert_eq!(code, 0, "{size}: {so}\n{err}");
        assert!(fx.out().join("X.bsa").is_file(), "{size}");
    }
    let fx = Fx::new();
    let (input, _) = mod_input(&fx);
    let (code, _, err) = run(&[
        "create",
        &s(&input),
        "--out",
        &s(&fx.out()),
        "--max-size",
        "2.5G",
    ]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("\"2.5G\" is over the 2 GiB limit"), "{err}");
}

#[test]
fn the_suggested_max_size_fits() {
    let fx = Fx::new();
    let input = fx.dir.path().join("Big");
    std::fs::create_dir_all(input.join(r"textures\a")).unwrap();
    std::fs::write(input.join(r"textures\a\big.dds"), noise(300_000, 3)).unwrap();
    let create = |size: String| {
        run(&[
            "create",
            &s(&input),
            "--out",
            &s(&fx.out()),
            "--overwrite",
            "--max-size",
            &size,
        ])
    };
    let (code, _, err) = create("100K".into());
    assert_eq!(code, 2, "{err}");
    assert!(
        err.contains(r"textures\a\big.dds needs ")
            && err.contains("more than the largest archive allowed (100.0 KiB)"),
        "{err}"
    );
    let k: u64 = err
        .split("use --max-size ")
        .nth(1)
        .and_then(|t| t.split("K or more, or --exclude ").next())
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("no suggestion in {err}"));
    assert!(err.contains(r"or --exclude textures\a\big.dds"), "{err}");
    let (code, _, err) = create(format!("{}K", k - 1));
    assert_eq!(code, 2, "{err}");
    let (code, so, err) = create(format!("{k}K"));
    assert_eq!(code, 0, "{so}\n{err}");
}

/// `c.dds` fails at 315K in the main layout, and at the size that layout needs it fails again in a textures archive.
#[test]
fn the_suggested_max_size_holds_a_texture_that_moves() {
    let fx = Fx::new();
    let input = fx.dir.path().join("Three");
    std::fs::create_dir_all(input.join("textures")).unwrap();
    for (n, len, seed) in [("a", 240_000, 1), ("b", 240_000, 2), ("c", 751_461, 3)] {
        std::fs::write(input.join(format!(r"textures\{n}.dds")), noise(len, seed)).unwrap();
    }
    let create = |size: &str| {
        run(&[
            "create",
            &s(&input),
            "--out",
            &s(&fx.out()),
            "--max-size",
            size,
        ])
    };
    let (code, _, err) = create("315K");
    assert_eq!(code, 2, "{err}");
    let k: u64 = err
        .split("use --max-size ")
        .nth(1)
        .and_then(|t| t.split("K or more").next())
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("no suggestion in {err}"));
    let (code, so, err) = create(&format!("{k}K"));
    assert_eq!(code, 0, "{k}K: {so}\n{err}");
}

#[test]
fn the_exclude_hint_quotes_a_name_with_a_space() {
    let fx = Fx::new();
    let input = fx.dir.path().join("Spaced");
    std::fs::create_dir_all(input.join("textures")).unwrap();
    std::fs::write(input.join(r"textures\rock wall.dds"), noise(5_000, 4)).unwrap();
    let (code, _, err) = run(&[
        "create",
        &s(&input),
        "--out",
        &s(&fx.out()),
        "--max-size",
        "1K",
    ]);
    assert_eq!(code, 2, "{err}");
    assert!(
        err.contains(r#"--exclude "textures\rock wall.dds""#),
        "{err}"
    );
}

#[test]
fn the_exclude_hint_never_inlines_a_name_a_shell_would_evaluate() {
    for (i, name) in ["wall$(1+1).dds", "wall`x.dds", "wall%PATH%.dds", "it's.dds"]
        .into_iter()
        .enumerate()
    {
        let fx = Fx::new();
        let input = fx.dir.path().join(format!("Shell{i}"));
        std::fs::create_dir_all(input.join("textures")).unwrap();
        std::fs::write(input.join("textures").join(name), noise(5_000, 4)).unwrap();
        let (code, _, err) = run(&[
            "create",
            &s(&input),
            "--out",
            &s(&fx.out()),
            "--max-size",
            "1K",
        ]);
        assert_eq!(code, 2, "{name}: {err}");
        // Stored names are lower case.
        let name = name.to_ascii_lowercase();
        assert!(err.contains(&name), "the message names the file: {err}");
        let hint = err.rsplit("use --max-size ").next().unwrap().trim_end();
        assert!(
            hint.ends_with("K or more, or exclude that file with --exclude"),
            "{name}: {err}"
        );
        assert!(!hint.contains(&name), "{name}: {err}");
    }
}

#[test]
fn create_then_extract_gives_the_files_back() {
    let fx = Fx::new();
    let (input, files) = mod_input(&fx);
    let (code, so, err) = run(&["create", &s(&input), "--out", &s(&fx.out())]);
    assert_eq!(code, 0, "{so}\n{err}");
    let back = fx.dir.path().join("back");
    let (code, so, err) = run(&[
        "extract",
        &s(&fx.out().join("MyMod.bsa")),
        "--out",
        &s(&back),
    ]);
    assert_eq!(code, 0, "{so}\n{err}");
    for (name, data) in &files {
        assert_eq!(&std::fs::read(back.join(name)).unwrap(), data, "{name}");
    }
    assert!(!back.join("readme.txt").exists());
}

#[test]
fn a_foreign_archive_is_exit_2_and_untouched() {
    let fx = Fx::new();
    let (input, _) = mod_input(&fx);
    std::fs::create_dir(fx.out()).unwrap();
    let theirs = fx.out().join("MyMod.bsa");
    let bytes = b"someone else's archive".to_vec();
    std::fs::write(&theirs, &bytes).unwrap();
    let (code, so, err) = run(&["create", &s(&input), "--out", &s(&fx.out())]);
    assert_eq!(code, 2, "{so}\n{err}");
    let lines: Vec<_> = err.lines().collect();
    assert_eq!(lines.len(), 3, "{err}");
    assert_eq!(lines[0], "Not written: these archives are already there:");
    let prefix = format!(
        "  {} (will be replaced, {} B, ",
        theirs.display(),
        bytes.len()
    );
    let time = lines[1]
        .strip_prefix(&prefix)
        .and_then(|line| line.strip_suffix(", not written by Tessalith)"))
        .expect(&err);
    assert!(!time.is_empty() && time != "-", "{err}");
    assert_eq!(
        lines[2],
        "run again with --overwrite to replace or remove them"
    );
    assert_eq!(std::fs::read(&theirs).unwrap(), bytes);
}

/// B9: the foreign file's time reads like the GUI's, not as seconds since the epoch.
#[test]
fn a_foreign_archive_shows_its_time_as_local_date_and_minute() {
    let fx = Fx::new();
    let (input, _) = mod_input(&fx);
    std::fs::create_dir(fx.out()).unwrap();
    let theirs = fx.out().join("MyMod.bsa");
    std::fs::write(&theirs, b"someone else's archive").unwrap();
    // 2001-09-09 01:46:40 UTC: the date shifts with the zone, so the expected text comes from the shared helper.
    let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    std::fs::File::options()
        .write(true)
        .open(&theirs)
        .unwrap()
        .set_modified(when)
        .unwrap();
    let want = sdc_gui::model::archives::local_date_time(when).unwrap();
    let (code, so, err) = run(&["create", &s(&input), "--out", &s(&fx.out())]);
    assert_eq!(code, 2, "{so}\n{err}");
    assert!(
        err.contains(&format!(" B, {want}, not written by")),
        "{err}"
    );
    assert!(!err.contains("since Unix epoch"), "{err}");
}

#[test]
fn a_folder_in_the_way_gets_the_move_hint_with_or_without_the_flag() {
    let fx = Fx::new();
    let (input, _) = mod_input(&fx);
    let blocked = fx.out().join("MyMod.bsa");
    std::fs::create_dir_all(&blocked).unwrap();
    let marker = blocked.join("keep.txt");
    std::fs::write(&marker, b"keep").unwrap();
    let (input, dest) = (s(&input), s(&fx.out()));
    let mut args = vec!["create", &input, "--out", &dest];
    let want = [
        "Not written: these files are in the way:".to_string(),
        format!("  {}: a link or a folder, not a file", blocked.display()),
        "move them out of the way and run again".to_string(),
    ];
    for extra in [None, Some("--overwrite")] {
        args.extend(extra);
        let (code, so, err) = run(&args);
        assert_eq!(code, 2, "{so}\n{err}");
        assert!(so.is_empty(), "{so}");
        assert_eq!(err.lines().collect::<Vec<_>>(), want);
        assert_eq!(std::fs::read(&marker).unwrap(), b"keep");
    }
}

fn split_input(fx: &Fx) -> PathBuf {
    let input = fx.dir.path().join("mod");
    std::fs::create_dir_all(input.join("meshes")).unwrap();
    for name in ["a.nif", "b.nif", "c.nif"] {
        std::fs::write(input.join("meshes").join(name), vec![0; 9000]).unwrap();
    }
    input
}

#[test]
fn a_rerun_needs_overwrite() {
    let fx = Fx::new();
    let input = split_input(&fx);
    let dest = fx.out();
    let args = [
        "create",
        &s(&input),
        "--out",
        &s(&dest),
        "--name",
        "x",
        "--max-size",
        "20000",
        "--uncompressed",
    ];
    let (code, so, err) = run(&args);
    assert_eq!(code, 0, "{so}\n{err}");
    let (main, stale) = (dest.join("x.bsa"), dest.join("x1.bsa"));
    let record = dest.join("_sdc").join("pack-x.json");
    let before = [&main, &stale, &record].map(|p| std::fs::read(p).unwrap());
    std::fs::remove_file(input.join("meshes").join("c.nif")).unwrap();
    std::fs::remove_file(input.join("meshes").join("b.nif")).unwrap();

    let (code, so, decline) = run(&args);
    assert_eq!(code, 2, "{so}\n{decline}");
    assert!(so.is_empty(), "{so}");
    assert_eq!(
        [&main, &stale, &record].map(|p| std::fs::read(p).unwrap()),
        before
    );

    let mut args = args.to_vec();
    args.push("--overwrite");
    let (code, so, err) = run(&args);
    assert_eq!(code, 0, "{so}\n{err}");
    let lines: Vec<_> = so.lines().collect();
    let replaced = lines.iter().position(|l| *l == "replaced x.bsa");
    let removed = lines.iter().position(|l| *l == "removed x1.bsa");
    assert!(
        matches!((replaced, removed), (Some(r), Some(d)) if r < d),
        "{so}"
    );
    assert_eq!(names_listed(&main), [r"meshes\a.nif"]);
    assert!(!stale.exists());

    let rows: Vec<_> = decline.lines().collect();
    assert_eq!(rows.len(), 4, "{decline}");
    assert_eq!(rows[0], "Not written: these archives are already there:");
    for (row, (path, fate)) in rows[1..3].iter().zip([
        (&main, "will be replaced, "),
        (&stale, "will be replaced or removed, "),
    ]) {
        assert!(
            row.starts_with(&format!("  {} ({fate}", path.display())),
            "{row}"
        );
        assert!(row.ends_with(", Tessalith wrote it)"), "{row}");
    }
    assert_eq!(
        rows[3],
        "run again with --overwrite to replace or remove them"
    );
    assert_eq!(
        err.lines()
            .filter_map(|line| line.strip_prefix("planned to replace or remove: "))
            .collect::<Vec<_>>(),
        [rows[1].trim_start(), rows[2].trim_start()]
    );
}

#[test]
fn overwrite_prints_both_questions_before_the_results() {
    let fx = Fx::new();
    let input = split_input(&fx);
    let peer = fx.dir.path().join("peer");
    std::fs::create_dir_all(peer.join("meshes")).unwrap();
    std::fs::write(peer.join("meshes").join("peer.nif"), b"peer").unwrap();
    let dest = fx.out();
    let (code, so, err) = run(&["create", &s(&peer), "--out", &s(&dest), "--name", "x1"]);
    assert_eq!(code, 0, "{so}\n{err}");
    let main = dest.join("x.bsa");
    let numbered = dest.join("x1.bsa");
    let args = [
        "create",
        &s(&input),
        "--out",
        &s(&dest),
        "--name",
        "x",
        "--max-size",
        "20000",
        "--uncompressed",
    ];
    let (code, so, err) = run(&args);
    assert_eq!(code, 2, "{so}\n{err}");
    assert!(err.contains(&s(&numbered)), "{err}");
    assert!(!main.exists());
    assert_eq!(names_listed(&numbered), [r"meshes\peer.nif"]);
    std::fs::write(&main, b"early foreign archive").unwrap();

    // A shared file records the child's writes in order across stdout and stderr.
    let log = fx.dir.path().join("output.txt");
    let output = std::fs::File::create(&log).unwrap();
    let status = common::sdc()
        .arg("bsa")
        .args(args)
        .arg("--overwrite")
        .stdout(Stdio::from(output.try_clone().unwrap()))
        .stderr(Stdio::from(output))
        .status()
        .unwrap();
    let output = std::fs::read_to_string(log).unwrap();
    assert_eq!(status.code(), Some(0), "{output}");
    let lines: Vec<_> = output.lines().collect();
    let rows: Vec<_> = lines
        .iter()
        .filter(|l| l.starts_with("planned to replace or remove: "))
        .copied()
        .collect();
    assert_eq!(rows.len(), 2, "{output}");
    assert!(
        rows[0].starts_with(&format!(
            "planned to replace or remove: {} (will be replaced, ",
            main.display()
        )),
        "{output}"
    );
    assert!(rows[0].ends_with(", not written by Tessalith)"), "{output}");
    assert!(
        rows[1].starts_with(&format!(
            "planned to replace or remove: {} (will be replaced, ",
            numbered.display()
        )),
        "{output}"
    );
    assert!(
        rows[1].ends_with(", not written by Tessalith; also listed by pack-x1.json)"),
        "{output}"
    );
    assert_eq!(lines[..2], rows);
    assert!(lines[2].starts_with("x.bsa  "), "{output}");
    assert!(lines.contains(&"replaced x1.bsa"), "{output}");
    assert_eq!(names_listed(&numbered), [r"meshes\c.nif"]);
}

#[test]
fn foreign_refusal_prints_one_line_per_file() {
    let fx = Fx::new();
    let (input, _) = mod_input(&fx);
    for (i, n) in ["two", "three", "four"].iter().enumerate() {
        std::fs::write(
            input.join(format!(r"textures\a\{n}.dds")),
            noise(9000, 7 + i as u64),
        )
        .unwrap();
    }
    std::fs::create_dir(fx.out()).unwrap();
    let a = fx.out().join("X.bsa");
    let b = fx.out().join("X - Textures.bsa");
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    let (code, so, err) = run(&[
        "create",
        &s(&input),
        "--name",
        "X",
        "--out",
        &s(&fx.out()),
        "--max-size",
        "20000",
    ]);
    assert_eq!(code, 2, "{so}\n{err}");
    let want = vec![
        "Not written: these files are in the way:".to_string(),
        format!("  {}: a link or a folder, not a file", a.display()),
        format!("  {}: a link or a folder, not a file", b.display()),
        "move them out of the way and run again".to_string(),
    ];
    assert_eq!(err.lines().map(str::to_string).collect::<Vec<_>>(), want);
}

#[test]
fn nothing_to_pack_prints_one_line_per_reason() {
    let fx = Fx::new();
    let input = fx.dir.path().join("MyMod");
    std::fs::create_dir(&input).unwrap();
    std::fs::write(input.join("readme.txt"), b"hi").unwrap();
    // Another reason than the root file's, so a printer that repeats the first one fails.
    std::fs::create_dir(input.join("meshes")).unwrap();
    std::fs::write(input.join("meshes").join("caf\u{e9}.nif"), b"hi").unwrap();
    let (code, so, err) = run(&["create", &s(&input), "--out", &s(&fx.out())]);
    assert_eq!(code, 2, "{so}\n{err}");
    let want = vec![
        format!(
            "sdc: nothing to pack: no file in a sub-folder of {} can be packed",
            input.display()
        ),
        "  meshes\\caf\u{e9}.nif (not ASCII)".to_string(),
        "  readme.txt (not in a folder)".to_string(),
    ];
    assert_eq!(err.lines().map(str::to_string).collect::<Vec<_>>(), want);
}

#[test]
fn nothing_to_pack_is_exit_2_and_lists_reasons() {
    let fx = Fx::new();
    let input = fx.dir.path().join("MyMod");
    std::fs::create_dir(&input).unwrap();
    std::fs::write(input.join("readme.txt"), b"hi").unwrap();
    let (code, so, err) = run(&["create", &s(&input), "--out", &s(&fx.out())]);
    assert_eq!(code, 2, "{so}\n{err}");
    assert!(err.contains("nothing to pack"), "{err}");
    assert!(err.contains("  readme.txt (not in a folder)"), "{err}");
}

#[test]
fn create_exclude_leaves_files_loose() {
    let fx = Fx::new();
    let (input, _) = mod_input(&fx);
    let (code, so, err) = run(&[
        "create",
        &s(&input),
        "--out",
        &s(&fx.out()),
        "--exclude",
        "*.pex",
        "--exclude",
        r"sound\voice\**",
    ]);
    assert_eq!(code, 0, "{so}\n{err}");
    let line = so.lines().find(|l| l.starts_with("MyMod.bsa")).expect(&so);
    assert!(line.contains("5 files (3 LZ4, 2 stored)"), "{line}");
    assert!(so.contains("loose: 3 files"), "{so}");
    assert!(so.contains(r"  scripts\thing.pex (excluded)"), "{so}");
    assert!(so.contains(r"  sound\voice\x\line.fuz (excluded)"), "{so}");
    let listed = names_listed(&fx.out().join("MyMod.bsa"));
    assert_eq!(listed.len(), 5, "{listed:?}");
    assert!(listed
        .iter()
        .all(|n| !n.ends_with(".pex") && !n.ends_with(".fuz")));
}

/// B26 / Note IW4: a file Create could not store warns on stderr and the exit stays 0; an excluded or at-root file never does.
#[test]
fn create_warns_about_a_file_it_could_not_store() {
    let fx = Fx::new();
    let (input, _) = mod_input(&fx);
    std::fs::write(input.join("scripts").join("caf\u{e9}.pex"), b"pex").unwrap();
    let (code, so, err) = run(&["create", &s(&input), "--out", &s(&fx.out())]);
    assert_eq!(code, 0, "{so}\n{err}");
    assert!(so.contains("loose: 2 files\n"), "{so}");
    assert!(
        so.contains("  scripts\\caf\u{e9}.pex (not ASCII)\n"),
        "{so}"
    );
    let warnings: Vec<&str> = err
        .lines()
        .filter(|l| l.contains("could not be stored"))
        .collect();
    assert_eq!(
        warnings,
        ["sdc: warning: 1 file could not be stored and was left loose (see the loose: list)"],
        "{err}"
    );

    // Two unstorable files and an exclusion: one line, counting only the two.
    let fx = Fx::new();
    let (input, _) = mod_input(&fx);
    for n in ["a", "b"] {
        std::fs::write(input.join("scripts").join(format!("{n}\u{e9}.pex")), b"pex").unwrap();
    }
    let (code, so, err) = run(&[
        "create",
        &s(&input),
        "--out",
        &s(&fx.out()),
        "--exclude",
        r"sound\voice\**",
    ]);
    assert_eq!(code, 0, "{so}\n{err}");
    assert!(so.contains("(excluded)"), "{so}");
    let warnings: Vec<&str> = err
        .lines()
        .filter(|l| l.contains("could not be stored"))
        .collect();
    assert_eq!(
        warnings,
        ["sdc: warning: 2 files could not be stored and were left loose (see the loose: list)"],
        "{err}"
    );

    // Only an excluded file (no at-root file) left loose: no warning.
    let fx = Fx::new();
    let (input, _) = mod_input(&fx);
    std::fs::remove_file(input.join("readme.txt")).unwrap();
    let (code, so, err) = run(&[
        "create",
        &s(&input),
        "--out",
        &s(&fx.out()),
        "--exclude",
        "*.pex",
    ]);
    assert_eq!(code, 0, "{so}\n{err}");
    assert!(so.contains("(excluded)"), "{so}");
    assert!(!err.contains("could not be stored"), "{err}");
}

/// Note IW1: `--exclude scripts/` is the folder `scripts\**`.
#[test]
fn create_exclude_with_a_trailing_separator_names_the_folder() {
    let fx = Fx::new();
    let (input, _) = mod_input(&fx);
    let (code, so, err) = run(&[
        "create",
        &s(&input),
        "--out",
        &s(&fx.out()),
        "--exclude",
        "scripts/",
    ]);
    assert_eq!(code, 0, "{so}\n{err}");
    assert!(so.contains("loose:"), "{so}");
    assert!(so.contains(r"  scripts\thing.pex (excluded)"), "{so}");
    let listed = names_listed(&fx.out().join("MyMod.bsa"));
    assert!(
        listed.iter().all(|n| !n.starts_with("scripts")),
        "{listed:?}"
    );
}

/// A folder shaped like the `archives` driver fixture's `pack\mixed`: files in `textures`, `source` and four other
/// folders, and `readme.txt` at the root.
fn mixed_input(fx: &Fx) -> PathBuf {
    let input = fx.dir.path().join("mixed");
    for n in [
        r"meshes\arch\wall.nif",
        r"textures\arch\wall.dds",
        r"textures\notes.psd",
        r"sound\fx\hit.wav",
        r"scripts\a.pex",
        r"interface\thismodsupports.json",
        r"source\art.psd",
        r"source\keep.txt",
        "readme.txt",
    ] {
        let p = input.join(n);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, noise(200, 7)).unwrap();
    }
    input
}

#[test]
fn a_rule_that_matches_nothing_warns_and_exits_0() {
    let fx = Fx::new();
    let input = mixed_input(&fx);
    let want = r#"sdc: warning: Exclude rule "textures" matched no file in a sub-folder; for a folder, write textures\**"#;
    let (code, so, err) = run(&[
        "create",
        &s(&input),
        "--out",
        &s(&fx.out()),
        "--exclude",
        "textures",
    ]);
    assert_eq!(code, 0, "{so}\n{err}");
    assert!(err.lines().any(|l| l == want), "{err}");

    let out2 = fx.dir.path().join("out2");
    let (code, so, err) = run(&[
        "create",
        &s(&input),
        "--out",
        &s(&out2),
        "--exclude",
        "**",
        "--exclude",
        "zzz",
    ]);
    assert_eq!(code, 2, "{so}\n{err}");
    assert!(err.contains("nothing to pack"), "{err}");
    let zzz = r#"sdc: warning: Exclude rule "zzz" matched no file in a sub-folder"#;
    assert!(err.lines().any(|l| l == zzz), "{err}");
}

#[test]
fn create_except_packs_the_named_file() {
    let fx = Fx::new();
    let (input, _) = mod_input(&fx);
    std::fs::write(input.join(r"interface\keep.swf"), noise(300, 9)).unwrap();
    let (code, so, err) = run(&[
        "create",
        &s(&input),
        "--out",
        &s(&fx.out()),
        "--exclude",
        "*.swf",
        "--except",
        r"interface\keep.swf",
    ]);
    assert_eq!(code, 0, "{so}\n{err}");
    assert!(so.contains(r"  interface\menu.swf (excluded)"), "{so}");
    assert!(!so.contains("keep.swf"), "{so}");
    let listed = names_listed(&fx.out().join("MyMod.bsa"));
    assert!(
        listed.iter().any(|n| n == r"interface\keep.swf"),
        "{listed:?}"
    );
    assert!(
        !listed.iter().any(|n| n.ends_with("menu.swf")),
        "{listed:?}"
    );
}

/// bug-61: an archive cut anywhere in its header or tables is exit 2, not 3.
#[test]
fn a_cut_archive_is_exit_2_at_every_length() {
    let fx = Fx::new();
    let a = fx.archive(&[rec(b"meshes", b"a.nif", b"x", false)]);
    let full = std::fs::read(&a).unwrap();
    // The one entry's single byte of data follows the tables.
    for len in 0..full.len() - 1 {
        let cut = fx.put("cut.bsa", &full[..len]);
        for args in [
            vec!["list".to_owned(), s(&cut)],
            vec![
                "extract".to_owned(),
                s(&cut),
                "--out".to_owned(),
                s(&fx.out()),
            ],
        ] {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let (code, _, err) = run(&args);
            assert_eq!(code, 2, "length {len}: {err}");
        }
        assert!(!fx.out().exists(), "length {len}");
    }
}

/// bug-50: a read-only archive is refused before anything is said or moved.
#[test]
fn overwrite_refuses_a_read_only_archive_up_front() {
    let fx = Fx::new();
    let input = split_input(&fx);
    let dest = fx.out();
    let args = ["create", &s(&input), "--out", &s(&dest), "--name", "x"];
    let (code, so, err) = run(&args);
    assert_eq!(code, 0, "{so}\n{err}");
    let main = dest.join("x.bsa");
    let before = std::fs::read(&main).unwrap();
    let writable = std::fs::metadata(&main).unwrap().permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);
    std::fs::set_permissions(&main, read_only).unwrap();

    let (code, so, err) = run(&[&args[..], &["--overwrite"]].concat());
    let after = std::fs::read(&main).unwrap();
    std::fs::set_permissions(&main, writable).unwrap();
    assert_eq!(code, 2, "{so}\n{err}");
    assert!(
        err.contains(&format!("{} is read-only", main.display())),
        "{err}"
    );
    assert!(!err.contains("replace or remove:"), "{err}");
    assert!(!err.contains("replacing"), "{err}");
    assert_eq!(after, before);
    let displaced = dest.join("_sdc").join("displaced");
    assert_eq!(std::fs::read_dir(displaced).unwrap().count(), 0);
}

/// bug-50: a run that fails after `--overwrite` answered never says it replaced.
#[test]
fn overwrite_words_a_plan_when_the_cap_fails_the_run() {
    let fx = Fx::new();
    let input = split_input(&fx);
    let dest = fx.out();
    let args = [
        "create",
        &s(&input),
        "--out",
        &s(&dest),
        "--name",
        "x",
        "--max-size",
        "20000",
        "--uncompressed",
    ];
    let (code, so, err) = run(&args);
    assert_eq!(code, 0, "{so}\n{err}");
    let old = [dest.join("x.bsa"), dest.join("x1.bsa")];
    let before = old.each_ref().map(|p| std::fs::read(p).unwrap());
    std::fs::write(input.join("meshes").join("big.nif"), vec![0; 30000]).unwrap();
    let (code, so, err) = run(&[&args[..], &["--overwrite"]].concat());
    assert_eq!(code, 2, "{so}\n{err}");
    assert!(err.contains("planned to replace or remove: "), "{err}");
    assert!(!err.contains("replacing"), "{err}");
    assert_eq!(old.each_ref().map(|p| std::fs::read(p).unwrap()), before);
    let displaced = dest.join("_sdc").join("displaced");
    assert_eq!(std::fs::read_dir(displaced).unwrap().count(), 0);
}

/// bug-61: a locked archive is an I/O error, exit 3, whether the lock is met at the signature or among the tables.
#[cfg(windows)]
#[test]
fn a_locked_archive_is_exit_3() {
    use std::os::windows::io::AsRawHandle;
    let fx = Fx::new();
    let names: Vec<String> = (0..600).map(|i| format!("{i:04}.nif")).collect();
    let recs: Vec<Rec> = names
        .iter()
        .map(|n| rec(b"meshes", n.as_bytes(), b"x", false))
        .collect();
    let a = fx.archive(&recs);
    let lock = std::fs::File::open(&a).unwrap();
    for from in [0, 8192] {
        // SAFETY: the handle is open for both calls, which take no pointer.
        let locked = unsafe {
            windows_sys::Win32::Storage::FileSystem::LockFile(
                lock.as_raw_handle(),
                from,
                0,
                1 << 20,
                0,
            )
        };
        assert_ne!(locked, 0);
        let (code, _, err) = run(&["list", &s(&a)]);
        assert_eq!(code, 3, "locked from {from}: {err}");
        let (code, _, err) = run(&["extract", &s(&a), "--out", &s(&fx.out())]);
        assert_eq!(code, 3, "locked from {from}: {err}");
        // SAFETY: as above.
        let unlocked = unsafe {
            windows_sys::Win32::Storage::FileSystem::UnlockFile(
                lock.as_raw_handle(),
                from,
                0,
                1 << 20,
                0,
            )
        };
        assert_ne!(unlocked, 0);
    }
}
