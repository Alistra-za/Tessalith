//! `sdc pack`: the CLI front end of the texture BSA pack (Note IK). Fixtures are generated payloads in temp folders
//! (bytes, not real DDS; Pack never parses them).
mod common;

use std::path::{Path, PathBuf};
use vfs::bsa::Bsa;

/// 100 KiB noise files: 4 fit 414 720 bytes (72 + n x 102 464 bytes each).
const CAP3: &str = "414720";
const T0: &str = "X - Textures.bsa";

fn run(args: &[&str]) -> (i32, String, String) {
    let o = common::sdc().arg("pack").args(args).output().unwrap();
    (
        o.status.code().unwrap(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut v = Vec::with_capacity(len + 8);
    while v.len() < len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.extend_from_slice(&x.to_le_bytes());
    }
    v.truncate(len);
    v
}

struct Fx {
    _dir: tempfile::TempDir,
    input: PathBuf,
    out: PathBuf,
}

impl Fx {
    /// A mod folder named `folder` under a temp root, and an `out` folder beside it.
    fn new(folder: &str) -> Fx {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join(folder);
        std::fs::create_dir_all(&input).unwrap();
        Fx {
            out: dir.path().join("out"),
            input,
            _dir: dir,
        }
    }

    fn add(&self, rel: &str, bytes: &[u8]) {
        let p = self.input.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }

    fn twelve(&self) {
        for i in 0..12 {
            self.add(&format!(r"textures\l\{i:02}.dds"), &noise(102_400, i));
        }
    }

    fn args<'a>(&'a self, name: &'a str, extra: &[&'a str]) -> Vec<String> {
        let mut a = vec![
            s(&self.input),
            "--name".into(),
            name.into(),
            "--out".into(),
            s(&self.out),
        ];
        a.extend(extra.iter().map(|e| e.to_string()));
        a
    }

    fn run(&self, name: &str, extra: &[&str]) -> (i32, String, String) {
        let a = self.args(name, extra);
        run(&a.iter().map(String::as_str).collect::<Vec<_>>())
    }

    /// The archive and plugin names in the output folder (not `_sdc`), sorted.
    fn names(&self) -> Vec<String> {
        let Ok(rd) = std::fs::read_dir(&self.out) else {
            return vec![];
        };
        let mut v: Vec<String> = rd
            .flatten()
            .filter(|e| e.path().is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }
}

#[test]
fn packs_and_prints_summary() {
    let fx = Fx::new("Mod");
    for i in 0..3 {
        fx.add(&format!(r"textures\a\{i}.dds"), &noise(5_000, i));
    }
    let (code, out, err) = fx.run("X", &[]);
    assert_eq!(code, 0, "{err}");
    let line = out
        .lines()
        .find(|l| l.starts_with(T0))
        .unwrap_or_else(|| panic!("no archive line: {out}"));
    assert_eq!(line, "X - Textures.bsa  14.9 KiB  3 files");
    assert!(out.lines().any(|l| l == "loose: 0 files"), "{out}");
    assert!(out.lines().any(|l| l.contains("packed ")), "{out}");
    let bsa = Bsa::open(&fx.out.join(T0)).unwrap();
    assert_eq!(bsa.entries.len(), 3);
}

#[test]
fn name_defaults_to_folder() {
    let fx = Fx::new("MyMod");
    fx.add(r"textures\a\b.dds", &noise(2_000, 1));
    let (code, _, err) = run(&[&s(&fx.input), "--out", &s(&fx.out)]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(fx.names(), ["MyMod - Textures.bsa"]);
}

/// B3 (Note IY1): the default name goes through the same check, so the folder's own name can be refused.
#[test]
fn a_folder_named_like_a_textures_archive_needs_a_name() {
    let fx = Fx::new("Foo - Textures");
    fx.add(r"textures\a\b.dds", &noise(2_000, 1));
    let (code, _, err) = run(&[&s(&fx.input), "--out", &s(&fx.out)]);
    assert_eq!(code, 2, "{err}");
    assert!(
        err.contains("Tessalith adds to the textures archive's name"),
        "{err}"
    );
}

#[test]
fn max_size_flag_and_layout() {
    let fx = Fx::new("Mod");
    fx.twelve();
    let (code, out, err) = fx.run("X", &["--max-size", CAP3]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(fx.names(), [T0, "X.bsa", "X1 - Textures.bsa", "X1.esp"]);
    // 4 files of 100 KiB noise: 409 928 bytes = 400.3 KiB (B12: not 0.4 MiB; bytes printed instead would not match)
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "X - Textures.bsa  400.3 KiB  4 files", "{out}");
    assert_eq!(lines[1], "X.bsa  400.3 KiB  4 files", "{out}");
    assert_eq!(lines[2], "X1 - Textures.bsa  400.3 KiB  4 files", "{out}");
    assert!(lines.contains(&"wrote X1.esp"), "plugin line: {out}");

    let again = Fx::new("Mod");
    again.twelve();
    let (code, _, err) = again.run("X", &["--max-size", CAP3, "--keep-main-bsa-free"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(again.names(), [T0, "X1 - Textures.bsa", "X1.bsa", "X1.esp"]);
}

#[test]
fn bad_size_is_usage() {
    let fx = Fx::new("Mod");
    fx.add(r"textures\a\b.dds", &noise(2_000, 1));
    let (code, _, err) = fx.run("X", &["--max-size", "0"]);
    assert_eq!(code, 2);
    assert!(err.contains("--max-size"), "{err}");
    assert!(fx.names().is_empty());
}

#[test]
fn foreign_file_is_exit_2_and_untouched() {
    let fx = Fx::new("Mod");
    fx.add(r"textures\a\b.dds", &noise(2_000, 1));
    std::fs::create_dir_all(&fx.out).unwrap();
    std::fs::write(fx.out.join(T0), b"not ours").unwrap();
    let (code, _, err) = fx.run("X", &[]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("not a file Pack wrote"), "{err}");
    assert_eq!(std::fs::read(fx.out.join(T0)).unwrap(), b"not ours");
}

#[test]
fn no_textures_is_exit_2() {
    let fx = Fx::new("Mod");
    fx.add(r"meshes\a.nif", b"nif");
    let (code, _, err) = fx.run("X", &[]);
    assert_eq!(code, 2, "{err}");
    assert!(fx.names().is_empty());
}

#[test]
fn loose_files_all_listed() {
    let fx = Fx::new("Mod");
    fx.add(r"textures\a\b.dds", &noise(2_000, 1));
    for i in 0..25 {
        fx.add(&format!(r"meshes\m{i:02}.nif"), b"nif");
    }
    let (code, out, err) = fx.run("X", &[]);
    assert_eq!(code, 0, "{err}");
    let lines: Vec<&str> = out.lines().collect();
    let at = lines.iter().position(|l| *l == "loose: 25 files").unwrap();
    let listed: Vec<&&str> = lines[at + 1..]
        .iter()
        .take_while(|l| l.starts_with("  "))
        .collect();
    assert_eq!(listed.len(), 25, "{out}");
    let want: std::collections::BTreeSet<String> = (0..25)
        .map(|i| format!("  meshes\\m{i:02}.nif (not a .dds under textures\\)"))
        .collect();
    let got: std::collections::BTreeSet<String> = listed.iter().map(|l| l.to_string()).collect();
    assert_eq!(got, want, "{out}");
}

#[test]
fn rerun_with_fewer_outputs_prints_removed() {
    let fx = Fx::new("Mod");
    fx.twelve();
    let (code, _, err) = fx.run("X", &["--max-size", CAP3]);
    assert_eq!(code, 0, "{err}");
    for i in 4..12 {
        std::fs::remove_file(fx.input.join(format!(r"textures\l\{i:02}.dds"))).unwrap();
    }
    let (code, out, err) = fx.run("X", &["--max-size", CAP3]);
    assert_eq!(code, 0, "{err}");
    for gone in ["X.bsa", "X1 - Textures.bsa", "X1.esp"] {
        assert!(out.lines().any(|l| l == format!("removed {gone}")), "{out}");
    }
    assert_eq!(fx.names(), [T0]);
}

/// Two owned archives (`X - Textures.bsa`, `X.bsa`), then both inputs change so a repack replaces both; the second is
/// held open by this process. Pack installs the first, then stops on the second: exit 1, and stderr names both.
#[cfg(windows)]
fn publish_stopped_by_a_held_file(share: u32, stopped: bool) {
    // only `PublishStopped` says this; both variants say "Pack again to finish"
    const STOPPED: &str = "changed while Pack was publishing";
    use std::os::windows::fs::OpenOptionsExt;
    let fx = Fx::new("Mod");
    for i in 0..8 {
        fx.add(&format!(r"textures\l\{i:02}.dds"), &noise(102_400, i));
    }
    let (code, _, err) = fx.run("X", &["--max-size", CAP3]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(fx.names(), [T0, "X.bsa"]);
    let before = std::fs::read(fx.out.join(T0)).unwrap();
    fx.add(r"textures\l\00.dds", &noise(102_400, 100));
    fx.add(r"textures\l\07.dds", &noise(102_400, 107));
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(share)
        .open(fx.out.join("X.bsa"))
        .unwrap();
    let (code, _, err) = fx.run("X", &["--max-size", CAP3]);
    drop(held);
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("X.bsa"), "{err}");
    assert!(err.contains("Pack again to finish"), "{err}");
    assert_eq!(err.contains(STOPPED), stopped, "{err}");
    assert!(
        err.contains("Already replaced: [\"X - Textures.bsa\"]"),
        "{err}"
    );
    assert_ne!(std::fs::read(fx.out.join(T0)).unwrap(), before);
}

/// Read sharing only: preflight reads the file, moving it aside is refused, and Pack stops on an I/O error.
#[cfg(windows)]
#[test]
fn held_without_delete_sharing_is_exit_1_publish_failed() {
    publish_stopped_by_a_held_file(1, false);
}

/// Read and delete sharing: the move succeeds, then Pack's exclusive open finds the handle and stops on the file.
#[cfg(windows)]
#[test]
fn held_with_delete_sharing_is_exit_1_publish_stopped() {
    publish_stopped_by_a_held_file(1 | 4, true);
}

#[test]
fn nothing_to_pack_lists_reasons() {
    let fx = Fx::new("Mod");
    fx.add("textures\\\u{e9}.dds", &noise(2_000, 1));
    let (code, _, err) = fx.run("X", &[]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("textures\\"), "{err}");
    let line = err
        .lines()
        .find(|l| l.contains("\u{e9}.dds"))
        .unwrap_or_else(|| panic!("the file is not listed: {err}"));
    assert!(line.starts_with("  "), "{line}");
    assert!(line.contains("not ASCII"), "{line}");
}

/// B26 / Note IW4: a texture Pack could not store warns on stderr and the exit stays 0; a non-texture never does.
#[test]
fn a_file_pack_could_not_store_warns() {
    let fx = Fx::new("Mod");
    fx.add(r"textures\a\b.dds", &noise(2_000, 1));
    fx.add("textures\\\u{e9}.dds", &noise(2_000, 2));
    let (code, out, err) = fx.run("X", &[]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("loose: 1 file"), "{out}");
    let warnings: Vec<&str> = err
        .lines()
        .filter(|l| l.contains("could not be stored"))
        .collect();
    assert_eq!(
        warnings,
        ["sdc: warning: 1 file could not be stored and was left loose (see the loose: list)"],
        "{err}"
    );

    // Two unstorable textures beside a non-texture: one line, counting only the two.
    let fx = Fx::new("Mod");
    fx.add(r"textures\a\b.dds", &noise(2_000, 1));
    fx.add("textures\\\u{e9}.dds", &noise(2_000, 2));
    fx.add("textures\\\u{e8}.dds", &noise(2_000, 3));
    fx.add(r"meshes\a.nif", &noise(2_000, 4));
    let (code, out, err) = fx.run("X", &[]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("loose: 3 files"), "{out}");
    let warnings: Vec<&str> = err
        .lines()
        .filter(|l| l.contains("could not be stored"))
        .collect();
    assert_eq!(
        warnings,
        ["sdc: warning: 2 files could not be stored and were left loose (see the loose: list)"],
        "{err}"
    );

    let fx = Fx::new("Mod");
    fx.add(r"textures\a\b.dds", &noise(2_000, 1));
    fx.add(r"meshes\a.nif", &noise(2_000, 2));
    let (code, out, err) = fx.run("X", &[]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("(not a .dds under textures\\)"), "{out}");
    assert!(!err.contains("could not be stored"), "{err}");
}

#[test]
fn warning_goes_to_stderr() {
    let fx = Fx::new("Mod");
    fx.add(r"textures\a\b.dds", &noise(2_000, 1));
    let (code, out, err) = fx.run("X", &[]);
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("sdc: warning:"), "{err}");
    assert!(!out.contains("warning:"), "{out}");
}

/// A count of one reads "1 file", as in `sdc bsa create`.
#[test]
fn one_file_is_counted_in_the_singular() {
    let fx = Fx::new("X");
    fx.add(r"textures\l\a.dds", &noise(1024, 1));
    fx.add("readme.txt", b"loose");
    let (code, out, err) = fx.run("X", &[]);
    assert_eq!(code, 0, "{err}");
    assert!(out.lines().any(|l| l.ends_with("  1 file")), "{out}");
    assert!(out.lines().any(|l| l == "loose: 1 file"), "{out}");
}
