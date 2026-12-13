use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

/// Every file under `root`, hidden ones included, as a `/`-separated relative path, except the root `SHA256SUMS`.
/// `tools/hash-vendor.ps1` walks the same set (`Get-ChildItem -Force -Recurse -File`).
fn inventory(root: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = e.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .replace('\\', "/");
                if rel != "SHA256SUMS" {
                    out.push(rel);
                }
            }
        }
    }
    let mut out = vec![];
    walk(root, root, &mut out);
    out
}

/// The paths the fork retired (README-VENDOR.md): the live patch series and the pristine bc7e source. The fork's
/// sources are the only kernel inputs, and the frozen manifest tags no longer read a patch file.
fn retired(rel: &str) -> bool {
    rel.split('/').any(|part| part == "patches")
        || rel.ends_with(".patch")
        || rel == "bc7enc_rdo/bc7e.ispc"
}

/// The spelling the walk produces: `/`-separated, no empty, `.` or `..` segment, not absolute. Another spelling of a
/// listed file reads the same bytes, so the exact path sets of the list and the walk must agree.
fn is_normal(rel: &str) -> bool {
    !rel.contains('\\')
        && !rel.contains(':')
        && rel
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Every problem with `root` against its `SHA256SUMS`: a listed file missing or with other bytes, a file on disk not
/// listed, a path listed twice, a retired path.
fn problems(root: &Path) -> Vec<String> {
    let sums = std::fs::read_to_string(root.join("SHA256SUMS")).expect("vendor/SHA256SUMS missing");
    let mut out = vec![];
    let mut listed = BTreeMap::new();
    for line in sums.lines().filter(|l| !l.trim().is_empty()) {
        let (hash, rel) = line
            .split_once("  ")
            .expect("format: <sha256>  <relative path>");
        if listed.insert(rel.to_string(), hash.to_string()).is_some() {
            out.push(format!("{rel} is listed twice"));
        }
    }
    let on_disk = inventory(root);
    for (rel, hash) in &listed {
        if !is_normal(rel) {
            out.push(format!("{rel} is not a normal path"));
            continue;
        }
        match std::fs::read(root.join(rel)) {
            Ok(_) if !on_disk.contains(rel) => out.push(format!("{rel} is not in the walk")),
            Ok(bytes) if hex::encode(Sha256::digest(&bytes)) == *hash => {}
            Ok(_) => out.push(format!("hash mismatch: {rel}")),
            Err(e) => out.push(format!("{rel}: {e}")),
        }
    }
    for rel in &on_disk {
        if !listed.contains_key(rel) {
            out.push(format!("{rel} is not in SHA256SUMS"));
        }
    }
    for rel in listed.keys().chain(&on_disk) {
        if retired(rel) {
            out.push(format!("{rel} is a retired path"));
        }
    }
    out
}

/// A fresh folder under the system temp folder, removed on drop.
struct TempTree(std::path::PathBuf);

impl TempTree {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("sdc-vendor-manifest-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempTree(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempTree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_vendor_tree_and_sha256sums_match_both_ways() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor");
    assert_eq!(problems(&root), Vec::<String>::new());
}

/// bc7e and the Intel BC6H kernel are one ISPC compile unit: `ispc-objs` holds exactly the five files
/// `tools/regen-ispc.ps1` writes and `build.rs` links, so a per-kernel object left behind fails here too.
#[test]
fn the_ispc_objects_are_the_five_combined_artifacts() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor");
    let mut found = inventory(&root);
    found.retain(|rel| rel.starts_with("ispc-objs/"));
    found.sort();
    assert_eq!(
        found,
        [
            "ispc-objs/combined/encoders.obj",
            "ispc-objs/combined/encoders_avx2.obj",
            "ispc-objs/combined/encoders_avx512skx.obj",
            "ispc-objs/combined/encoders_ispc.h",
            "ispc-objs/combined/encoders_sse2.obj",
        ]
    );
}

/// Every float literal in `src` (comments already removed) that is above `f32::MAX`: ISPC folds `1e99` to +inf in a
/// float context, which a sentinel must never be (Note NR7). A literal starts at a digit that does not continue an
/// identifier or number, so `0x1e5` and `x1e99` never match.
fn oversized_literals(src: &str) -> Vec<String> {
    let b = src.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if !b[i].is_ascii_digit() || (i > 0 && word(b[i - 1])) {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
            i += 1;
        }
        if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
            i += 1;
            if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
                i += 1;
            }
            let digits = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            if i > digits {
                let lit = &src[start..i];
                if lit.parse::<f64>().is_ok_and(|v| v > f32::MAX as f64) {
                    out.push(lit.to_string());
                }
            }
        }
        // An identifier or hex tail (`0x1e5`) is skipped whole.
        while i < b.len() && word(b[i]) {
            i += 1;
        }
    }
    out
}

#[test]
fn kernel_sources_hold_no_infinite_float_literal() {
    let vendor = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor");
    let mut hits = vec![];
    for rel in ["ispctc/kernel.ispc", "bc7e/bc7e.ispc"] {
        let text = std::fs::read_to_string(vendor.join(rel)).unwrap();
        for (n, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap();
            for lit in oversized_literals(code) {
                hits.push(format!("{rel}:{}: {lit}", n + 1));
            }
        }
    }
    assert_eq!(hits, Vec::<String>::new());
    assert_eq!(
        oversized_literals("a = 1e99; b = 0x1e99; c = x1e99; d = 1e30f; e = 3.5E+40f;"),
        ["1e99", "3.5E+40"]
    );
}

/// Each kind of drift `problems` must report, on a temp tree with two listed files.
#[test]
fn every_kind_of_vendor_drift_is_reported() {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    let line = |rel: &str, bytes: &[u8]| format!("{}  {rel}\n", hex::encode(Sha256::digest(bytes)));
    let tree = |extra_sums: &str| {
        let d = TempTree::new();
        std::fs::create_dir_all(d.path().join("k")).unwrap();
        std::fs::write(d.path().join("a.txt"), b"a").unwrap();
        std::fs::write(d.path().join("k/b.obj"), b"b").unwrap();
        let sums = line("a.txt", b"a") + &line("k/b.obj", b"b") + extra_sums;
        std::fs::write(d.path().join("SHA256SUMS"), sums).unwrap();
        d
    };
    let clean = tree("");
    assert_eq!(problems(clean.path()), Vec::<String>::new());

    let hidden = tree("");
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .attributes(FILE_ATTRIBUTE_HIDDEN)
        .open(hidden.path().join("k/.stray"))
        .unwrap();
    assert_eq!(problems(hidden.path()), ["k/.stray is not in SHA256SUMS"]);

    let missing = tree("");
    std::fs::remove_file(missing.path().join("k/b.obj")).unwrap();
    let found = problems(missing.path());
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("k/b.obj: "), "{found:?}");

    let altered = tree("");
    std::fs::write(altered.path().join("k/b.obj"), b"c").unwrap();
    assert_eq!(problems(altered.path()), ["hash mismatch: k/b.obj"]);

    let twice = tree(&line("a.txt", b"a"));
    assert_eq!(problems(twice.path()), ["a.txt is listed twice"]);

    // The same file under another spelling reads the same bytes but the walk names it once.
    for spelled in ["k/./b.obj", "k/../a.txt", "k\\b.obj", "k//b.obj", "./a.txt"] {
        let bytes: &[u8] = if spelled.contains("a.txt") {
            b"a"
        } else {
            b"b"
        };
        let d = tree(&line(spelled, bytes));
        assert_eq!(
            problems(d.path()),
            [format!("{spelled} is not a normal path")],
            "{spelled}"
        );
    }

    for retired in ["bc7e/patches/0001-x.patch", "bc7enc_rdo/bc7e.ispc"] {
        let d = tree(&line(retired, b"p"));
        let path = d.path().join(retired);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"p").unwrap();
        assert_eq!(
            problems(d.path()),
            [
                format!("{retired} is a retired path"),
                format!("{retired} is a retired path")
            ],
            "listed and on disk"
        );
    }
}
