//! Pack (Note IK): layouts, the record, publishing and its failure cases. Fixtures are generated payloads under a temp
//! `Mod\textures\...` (bytes, not real DDS; Pack never parses them).
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use vfs::bsa::Bsa;
use vfs::bsa_write::NameError;
use vfs::pack::{
    check_pack_name, default_name, pack, pack_with_hooks, parse_size, parse_size_in, slot,
    ArchiveSummary, Fault, Loose, LooseReason, Op, PackError, PackOptions, PackReport, SizeError,
    SizeUnit, Step, TestHooks, BLANK_PLUGIN, DEFAULT_MAX_SIZE,
};

/// 100 KiB noise files: 12 fit 1 242 112 bytes, 6 fit 621 568, 4 fit 414 720 (72 + n x 102 464 bytes each).
const CAP1: u64 = 1_242_112;
const CAP2: u64 = 621_568;
const CAP3: u64 = 414_720;
const T0: &str = "X - Textures.bsa";

fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut v = Vec::with_capacity(len + 8);
    while v.len() < len {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        v.extend_from_slice(&s.to_le_bytes());
    }
    v.truncate(len);
    v
}

fn sha(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

/// `p` canonicalised, with the `\\?\` prefix dropped the way Pack prints paths.
fn plain_canonical(p: &Path) -> PathBuf {
    let c = std::fs::canonicalize(p).unwrap();
    match c.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => c,
    }
}

struct Fx {
    _dir: tempfile::TempDir,
    root: PathBuf,
    input: PathBuf,
    dest: PathBuf,
}

impl Fx {
    fn new() -> Fx {
        let dir = tempfile::tempdir().unwrap();
        // Pack reports canonical paths (a TEMP given as an 8.3 short path comes back long), so the expected side starts
        // from the canonical root too.
        let root = plain_canonical(dir.path());
        let input = root.join("Mod");
        std::fs::create_dir_all(&input).unwrap();
        Fx {
            input,
            dest: root.join("out"),
            root,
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

    /// Layout 3 to layout 1: eight inputs gone and `00` changed, so slot 0 changes and the rest goes stale.
    fn shrink(&self) {
        for i in 4..12 {
            std::fs::remove_file(self.input.join(format!(r"textures\l\{i:02}.dds"))).unwrap();
        }
        self.add(r"textures\l\00.dds", &noise(102_400, 100));
    }

    fn opts(&self, max_size: u64) -> PackOptions {
        opts_for(&self.input, &self.dest, max_size)
    }

    fn sdc(&self) -> PathBuf {
        self.dest.join("_sdc")
    }

    fn record_path(&self) -> PathBuf {
        self.sdc().join("pack-x.json")
    }

    fn record(&self) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(self.record_path()).unwrap()).unwrap()
    }

    fn read(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.dest.join(name)).unwrap()
    }
}

fn opts_for(input: &Path, dest: &Path, max_size: u64) -> PackOptions {
    PackOptions {
        input: input.to_path_buf(),
        name: "X".into(),
        dest: dest.to_path_buf(),
        max_size,
        keep_main_free: false,
        loader_plugin: false,
    }
}

fn run(o: &PackOptions) -> Result<PackReport, PackError> {
    pack(o, &|| false, &mut |_| {})
}

fn hooked(o: &PackOptions, fault: Fault) -> Result<PackReport, PackError> {
    pack_with_hooks(
        o,
        &|| false,
        &mut |_| {},
        TestHooks {
            fault,
            ..TestHooks::default()
        },
    )
}

/// Every file under `dir` apart from `_sdc\`, by relative path, with its bytes.
fn listing(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    if !dir.exists() {
        return out;
    }
    for e in walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_entry(|e| !(e.depth() == 1 && e.file_name() == "_sdc"))
    {
        let e = e.unwrap();
        if e.file_type().is_file() {
            let rel = e.path().strip_prefix(dir).unwrap().display().to_string();
            out.insert(rel, std::fs::read(e.path()).unwrap());
        }
    }
    out
}

/// File names at the top of `dir` (spelling as stored), sorted, without `_sdc`.
fn root_names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n != "_sdc")
        .collect();
    v.sort();
    v
}

fn names(list: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = list.iter().map(|s| s.to_string()).collect();
    v.sort();
    v
}

/// The entries of `dir`; a folder that does not exist is empty, any other error fails the test.
fn files_in(dir: &Path) -> Vec<PathBuf> {
    match std::fs::read_dir(dir) {
        Ok(rd) => rd.map(|e| e.unwrap().path()).collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => panic!("{}: {e}", dir.display()),
    }
}

fn temps(dest: &Path) -> Vec<PathBuf> {
    files_in(&dest.join("_sdc").join("tmp"))
}

/// Every file under `_sdc\displaced\` (the run folders included), sorted.
fn displaced(dest: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for p in files_in(&dest.join("_sdc").join("displaced")) {
        if p.is_dir() {
            out.extend(files_in(&p));
        } else {
            out.push(p);
        }
    }
    out.sort();
    out
}

/// An archive's files by stored name (`/`-separated, as `Bsa` lists them) with their decoded bytes.
fn contents(path: &Path) -> BTreeMap<String, Vec<u8>> {
    let bsa = Bsa::open(path).unwrap();
    bsa.entries
        .iter()
        .map(|e| (e.norm.clone(), bsa.read(e).unwrap()))
        .collect()
}

fn input_files(fx: &Fx) -> BTreeMap<String, Vec<u8>> {
    listing(&fx.input)
        .into_iter()
        .map(|(k, v)| (k.replace('\\', "/").to_ascii_lowercase(), v))
        .collect()
}

/// The record's files as (file, accepted count, pending_removal).
fn record_files(v: &serde_json::Value) -> Vec<(String, usize, bool)> {
    v["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["file"].as_str().unwrap().to_string(),
                f["accepted"].as_array().unwrap().len(),
                f["pending_removal"].as_bool().unwrap(),
            )
        })
        .collect()
}

fn accepted(v: &serde_json::Value, file: &str) -> Vec<(String, u64)> {
    v["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["file"] == file)
        .unwrap_or_else(|| panic!("{file} not in the record: {v}"))["accepted"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["sha256"].as_str().unwrap().to_string(),
                t["size"].as_u64().unwrap(),
            )
        })
        .collect()
}

#[test]
fn blank_plugin_bytes() {
    let want: [u8; 42] = [
        b'T', b'E', b'S', b'4', 18, 0, 0, 0, 0x00, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 44, 0, 0, 0,
        b'H', b'E', b'D', b'R', 12, 0, 0x9A, 0x99, 0xD9, 0x3F, 0, 0, 0, 0, 0x00, 0x08, 0, 0,
    ];
    assert_eq!(BLANK_PLUGIN, want);
    assert_eq!(f32::from_le_bytes([0x9A, 0x99, 0xD9, 0x3F]), 1.7);
    let facts = esp::parse("X.esp", &BLANK_PLUGIN);
    assert_eq!(facts.flags, 0x200);
    assert!(facts.masters.is_empty());
    assert!(facts.records.is_empty());
    assert!(facts.errors.is_empty(), "{:?}", facts.errors);
}

#[test]
fn slots_default_and_keep_main_free() {
    let s = |i, k| slot("Mod", i, k);
    let o = |a: &str, p: Option<&str>| (a.to_string(), p.map(str::to_string));
    assert_eq!(s(0, false), o("Mod - Textures.bsa", None));
    assert_eq!(s(1, false), o("Mod.bsa", None));
    assert_eq!(s(2, false), o("Mod1 - Textures.bsa", Some("Mod1.esp")));
    assert_eq!(s(3, false), o("Mod1.bsa", Some("Mod1.esp")));
    assert_eq!(s(4, false), o("Mod2 - Textures.bsa", Some("Mod2.esp")));
    assert_eq!(s(5, false), o("Mod2.bsa", Some("Mod2.esp")));
    assert_eq!(s(0, true), o("Mod - Textures.bsa", None));
    assert_eq!(s(1, true), o("Mod1 - Textures.bsa", Some("Mod1.esp")));
    assert_eq!(s(2, true), o("Mod1.bsa", Some("Mod1.esp")));
    assert_eq!(s(3, true), o("Mod2 - Textures.bsa", Some("Mod2.esp")));
    assert_eq!(s(4, true), o("Mod2.bsa", Some("Mod2.esp")));
    assert_eq!(s(5, true), o("Mod3 - Textures.bsa", Some("Mod3.esp")));
}

#[test]
fn default_name_is_the_input_folder_name() {
    assert_eq!(default_name(Path::new(r"C:\Mods\My Mod")), "My Mod");
    assert_eq!(default_name(Path::new(r"C:\Mods\My Mod\")), "My Mod");
    let fx = Fx::new();
    assert_eq!(default_name(&fx.input.join(r"textures\..")), "Mod");
}

#[test]
fn parse_size_cases() {
    assert_eq!(parse_size("2115271393"), Ok(2_115_271_393));
    assert_eq!(parse_size("1G"), Ok(1 << 30));
    assert_eq!(parse_size("512m"), Ok(1 << 29));
    assert_eq!(parse_size("4k"), Ok(4096));
    // Note IW3: one reader for the CLI, the Pack dialog and the Create field; integer arithmetic on the decimal.
    const CAP: u64 = 2_115_271_393;
    let bytes = |s: &str| parse_size_in(s, SizeUnit::Bytes);
    for text in ["1.5G", "1,5G", "1.5 GiB", " 1.5 g ", "1.5gb"] {
        assert_eq!(bytes(text), Ok(1_610_612_736), "{text:?}");
    }
    assert_eq!(bytes("1900M"), Ok(1_992_294_400));
    assert_eq!(bytes("1900 MB"), Ok(1_992_294_400));
    // Unicode spaces before the suffix (a pasted NBSP or thin space) read as spaces.
    assert_eq!(bytes("1.5\u{00A0}GiB"), bytes("1.5G"));
    assert_eq!(bytes("1900\u{2009}M"), bytes("1900M"));
    assert_eq!(bytes("1.5\u{00A0}GiB"), Ok(1_610_612_736));
    // Over the default cap and at most 2 GiB: the default cap, so `2G` here and `2` in the Create field agree.
    assert_eq!(bytes("2G"), Ok(CAP));
    assert_eq!(bytes("2147483648"), Ok(CAP));
    assert_eq!(bytes("2147483647"), Ok(CAP));
    assert_eq!(bytes("2.0000000001G"), Ok(CAP));
    assert_eq!(bytes("2147483649"), Err(SizeError::TooBig));
    assert_eq!(bytes("2.5G"), Err(SizeError::TooBig));
    // Rounding looks at every digit: 2^31 + 0.4999999062540288 bytes still clamps, 2^31 + 0.5000000136 is 2^31 + 1.
    assert_eq!(bytes("2.0000000004656612G"), Ok(CAP));
    assert_eq!(bytes("2.0000000004656613G"), Err(SizeError::TooBig));
    // Thirty decimals are read, more are not a size; a separator with nothing after it is not one either.
    assert_eq!(bytes(&format!("1.{}G", "0".repeat(30))), Ok(1 << 30));
    assert_eq!(
        bytes(&format!("1.{}G", "0".repeat(31))),
        Err(SizeError::NotANumber)
    );
    for text in ["1.", "1,", "1.G", "1, G"] {
        assert_eq!(bytes(text), Err(SizeError::NotANumber), "{text:?}");
    }
    assert_eq!(bytes("99999999999999999999999G"), Err(SizeError::TooBig));
    assert_eq!(bytes("1.5"), Err(SizeError::FractionalBytes));
    assert_eq!(bytes("1.0"), Ok(1));
    assert_eq!(bytes("1.0001K"), Ok(1024));
    for text in ["0", "-1", "-1G", "0.0000000001G", "0.0G"] {
        assert_eq!(bytes(text), Err(SizeError::NotPositive), "{text:?}");
    }
    assert_eq!(bytes(""), Err(SizeError::Empty));
    assert_eq!(bytes("  "), Err(SizeError::Empty));
    for text in [
        "abc", "1.2.3", "1,5,0", "1e9", "G", "1 5", "NaN", "inf", "1.5B", "+1",
    ] {
        assert_eq!(bytes(text), Err(SizeError::NotANumber), "{text:?}");
    }
    let gib = |s: &str| parse_size_in(s, SizeUnit::GiB);
    assert_eq!(gib("2"), Ok(CAP));
    assert_eq!(gib("1.5"), Ok(1_610_612_736));
    assert_eq!(gib("1,5"), Ok(1_610_612_736));
    assert_eq!(gib("1900M"), Ok(1_992_294_400));
    assert_eq!(gib("0.5"), Ok(536_870_912));
    assert_eq!(gib("2.5"), Err(SizeError::TooBig));
    // The CLI wording: the input quoted.
    assert_eq!(
        parse_size("2.5G").unwrap_err(),
        "\"2.5G\" is over the 2 GiB limit of an archive"
    );
    let why = parse_size("1.5").unwrap_err();
    assert!(why.contains("\"1.5\"") && why.contains("fraction"), "{why}");
    // Every message quotes the input as typed, a backslash once (not the doubled Debug form).
    for (text, want) in [
        ("", "\"\" is empty: give bytes, or a number with K, M or G"),
        ("0", "\"0\" is not a size: it must be more than 0"),
        ("-1", "\"-1\" is not a size: it must be more than 0"),
        (
            r"C:\x",
            "\"C:\\x\" is not a size: give bytes, or a number with K, M or G",
        ),
    ] {
        assert_eq!(parse_size(text).unwrap_err(), want, "{text:?}");
    }
}

#[test]
fn pack_names_checked() {
    assert_eq!(check_pack_name("MyMod"), Ok(()));
    assert_eq!(check_pack_name("My Mod-2_x"), Ok(()));
    assert_eq!(check_pack_name("COM0"), Ok(()));
    for bad in [
        "", "a/b", "a\\b", "NUL", "com1.x", "COM", "lpt", "x.", "x ", "\u{e9}", "a:b", "a?",
        "a\tb", "Lpt9", "aux.esp",
    ] {
        assert!(check_pack_name(bad).is_err(), "{bad:?} accepted");
    }
}

/// B3 (Note IY1): a name is the base Tessalith adds `.bsa`, ` - Textures.bsa` and `1.esp` to.
#[test]
fn pack_name_refuses_an_archive_extension_or_the_textures_suffix() {
    for bad in [
        "x.bsa",
        "X.BSA",
        "x.ba2",
        "My Mod - Textures",
        "my mod - textures",
    ] {
        assert!(check_pack_name(bad).is_err(), "{bad:?} accepted");
    }
    for good in ["Textures", "My Mod - Textures2", "x.bsax", "My Mod"] {
        assert_eq!(check_pack_name(good), Ok(()), "{good:?} refused");
    }
    let e = check_pack_name("X.BSA").unwrap_err();
    assert!(
        e.contains(r#"ends in ".BSA": leave the extension out"#),
        "{e}"
    );
    assert!(check_pack_name("a - Textures")
        .unwrap_err()
        .contains(r#"ends in " - Textures", which Tessalith adds"#));
}

/// B1: the name is quoted as typed; Debug quoting printed the backslash twice.
#[test]
fn a_name_error_prints_one_backslash() {
    assert_eq!(
        check_pack_name(r"sub\name").unwrap_err(),
        r#"the name "sub\name" contains a character Windows does not allow in names"#
    );
}

#[test]
fn a_name_error_escapes_control_characters() {
    assert_eq!(
        check_pack_name("a\tb\nc").unwrap_err(),
        r#"the name "a\tb\nc" contains a character Windows does not allow in names"#
    );
}

/// Packs `fx` with `o` into a fresh dest and checks names, caps and that every input file is in exactly one archive.
fn check_layout(fx: &Fx, o: &PackOptions, want: &[&str], per_archive: &[usize]) {
    let r = run(o).unwrap_or_else(|e| panic!("{want:?}: {e}"));
    assert_eq!(root_names(&o.dest), names(want), "cap {}", o.max_size);
    let sizes: Vec<usize> = r.archives.iter().map(|a| a.files).collect();
    assert_eq!(sizes, per_archive, "cap {}", o.max_size);
    let mut seen = BTreeMap::new();
    for ArchiveSummary {
        file_name, bytes, ..
    } in &r.archives
    {
        let p = o.dest.join(file_name);
        let len = std::fs::metadata(&p).unwrap().len();
        assert_eq!(len, *bytes);
        assert!(len <= o.max_size, "{file_name}: {len} > {}", o.max_size);
        for (k, v) in contents(&p) {
            assert!(seen.insert(k.clone(), v).is_none(), "{k} in two archives");
        }
    }
    assert_eq!(seen, input_files(fx));
    for p in want.iter().filter(|n| n.ends_with(".esp")) {
        assert_eq!(std::fs::read(o.dest.join(p)).unwrap(), BLANK_PLUGIN, "{p}");
    }
}

#[test]
fn layout_1_2_3_and_switches() {
    let fx = Fx::new();
    fx.twelve();
    let cases: [(bool, bool, [&[&str]; 3]); 3] = [
        (
            false,
            false,
            [
                &[T0],
                &[T0, "X.bsa"],
                &[T0, "X.bsa", "X1 - Textures.bsa", "X1.esp"],
            ],
        ),
        (
            true,
            false,
            [
                &[T0],
                &[T0, "X1 - Textures.bsa", "X1.esp"],
                &[T0, "X1 - Textures.bsa", "X1.bsa", "X1.esp"],
            ],
        ),
        (
            false,
            true,
            [
                &[T0, "X.esp"],
                &[T0, "X.bsa", "X.esp"],
                &[T0, "X.bsa", "X1 - Textures.bsa", "X1.esp", "X.esp"],
            ],
        ),
    ];
    for (n, (kmf, loader, wants)) in cases.iter().enumerate() {
        for (j, (cap, per)) in [(CAP1, &[12][..]), (CAP2, &[6, 6]), (CAP3, &[4, 4, 4])]
            .iter()
            .enumerate()
        {
            let mut o = fx.opts(*cap);
            o.dest = fx.root.join(format!("out{n}{j}"));
            o.keep_main_free = *kmf;
            o.loader_plugin = *loader;
            check_layout(&fx, &o, wants[j], per);
        }
    }
}

#[test]
fn cap_counts_archive_bytes() {
    let fx = Fx::new();
    for i in 0..40 {
        fx.add(&format!(r"textures\z\{i:02}.dds"), &vec![0u8; 1 << 20]);
    }
    let r = run(&fx.opts(4 << 20)).unwrap();
    assert_eq!(
        root_names(&fx.dest),
        [T0],
        "40 MiB loose fits 4 MiB of archive"
    );
    assert_eq!(r.archives[0].files, 40);
    assert_eq!(r.packed_loose_bytes, 40 << 20);

    // The last file in fill order opens a new folder, so the boundary includes its folder record and name.
    let fx = Fx::new();
    for i in 0..5 {
        fx.add(&format!(r"textures\a\{i}.dds"), &noise(1000, i));
    }
    fx.add(r"textures\b\z.dds", &noise(1000, 9));
    let big = run(&fx.opts(DEFAULT_MAX_SIZE)).unwrap();
    let l = big.archives[0].bytes;
    let mut o = fx.opts(l);
    o.dest = fx.root.join("at");
    run(&o).unwrap();
    assert_eq!(root_names(&o.dest), [T0], "cap L");
    o.max_size = l - 1;
    o.dest = fx.root.join("below");
    let r = run(&o).unwrap();
    assert_eq!(root_names(&o.dest), names(&[T0, "X.bsa"]), "cap L - 1");
    assert_eq!(r.archives[1].files, 1);
    let second = contents(&o.dest.join("X.bsa"));
    assert_eq!(
        second.keys().collect::<Vec<_>>(),
        ["textures/b/z.dds"],
        "the second archive holds only the last file"
    );
}

#[test]
fn fill_order_is_backslash_name_order() {
    let fx = Fx::new();
    fx.add(r"textures\a\x.dds", &noise(1000, 1));
    fx.add(r"textures\a0.dds", &noise(1000, 2));
    run(&fx.opts(1500)).unwrap();
    let first = contents(&fx.dest.join(T0));
    let second = contents(&fx.dest.join("X.bsa"));
    assert_eq!(first.keys().collect::<Vec<_>>(), ["textures/a0.dds"]);
    assert_eq!(second.keys().collect::<Vec<_>>(), ["textures/a/x.dds"]);
}

#[test]
fn files_past_one_batch_all_pack() {
    // 130 files: three compress batches of at most 64.
    let fx = Fx::new();
    for i in 0..130u64 {
        fx.add(&format!(r"textures\m\{i:03}.dds"), &noise(200, i));
    }
    let mut calls = 0;
    let r = pack(&fx.opts(DEFAULT_MAX_SIZE), &|| false, &mut |_| calls += 1).unwrap();
    assert_eq!(calls, 130);
    assert_eq!(r.archives.len(), 1);
    assert_eq!(contents(&fx.dest.join(T0)), input_files(&fx));
}

#[test]
fn deterministic_across_runs() {
    let fx = Fx::new();
    fx.twelve();
    let mut a = fx.opts(CAP3);
    a.dest = fx.root.join("a");
    let mut b = fx.opts(CAP3);
    b.dest = fx.root.join("b");
    run(&a).unwrap();
    run(&b).unwrap();
    assert_eq!(listing(&a.dest), listing(&b.dest));
    assert_eq!(listing(&a.dest).len(), 4);
    assert_eq!(
        std::fs::read(a.dest.join(r"_sdc\pack-x.json")).unwrap(),
        std::fs::read(b.dest.join(r"_sdc\pack-x.json")).unwrap()
    );
}

#[test]
fn rerun_replaces_own_files_and_removes_stale() {
    let fx = Fx::new();
    fx.twelve();
    run(&fx.opts(CAP3)).unwrap();
    let old = fx.read(T0);
    fx.shrink();
    let r = run(&fx.opts(CAP3)).unwrap();
    assert_eq!(root_names(&fx.dest), [T0]);
    let new = fx.read(T0);
    assert_ne!(new, old);
    assert_eq!(
        names(&r.removed.iter().map(String::as_str).collect::<Vec<_>>()),
        names(&["X.bsa", "X1 - Textures.bsa", "X1.esp"])
    );
    assert_eq!(contents(&fx.dest.join(T0)), input_files(&fx));
    let rec = fx.record();
    assert_eq!(record_files(&rec), [(T0.to_string(), 1, false)]);
    assert_eq!(accepted(&rec, T0), [(sha(&new), new.len() as u64)]);
    assert!(temps(&fx.dest).is_empty());
}

#[test]
fn foreign_file_blocks_and_nothing_changes() {
    let fx = Fx::new();
    fx.twelve();
    std::fs::create_dir_all(&fx.dest).unwrap();
    std::fs::write(fx.dest.join(T0), b"made by hand").unwrap();
    let before = listing(&fx.dest);
    match run(&fx.opts(CAP3)) {
        Err(PackError::Foreign(p)) => assert!(p.ends_with(T0), "{}", p.display()),
        other => panic!("want Foreign, got {other:?}"),
    }
    assert_eq!(listing(&fx.dest), before);
    assert!(temps(&fx.dest).is_empty());
    assert!(!fx.record_path().exists());

    // A recorded archive edited after the pack.
    let fx = Fx::new();
    fx.twelve();
    run(&fx.opts(CAP3)).unwrap();
    let mut edited = fx.read("X.bsa");
    edited.push(0);
    std::fs::write(fx.dest.join("X.bsa"), &edited).unwrap();
    fx.shrink();
    let before = listing(&fx.dest);
    let rec = std::fs::read(fx.record_path()).unwrap();
    match run(&fx.opts(CAP3)) {
        Err(PackError::Foreign(p)) => assert!(p.ends_with("X.bsa"), "{}", p.display()),
        other => panic!("want Foreign, got {other:?}"),
    }
    assert_eq!(listing(&fx.dest), before);
    assert_eq!(std::fs::read(fx.record_path()).unwrap(), rec);
    assert!(temps(&fx.dest).is_empty());

    // Same length, one byte changed: the hash alone tells it apart.
    let fx = Fx::new();
    fx.twelve();
    run(&fx.opts(CAP3)).unwrap();
    let mut edited = fx.read("X.bsa");
    let last = edited.len() - 1;
    edited[last] ^= 0xFF;
    std::fs::write(fx.dest.join("X.bsa"), &edited).unwrap();
    fx.shrink();
    let before = listing(&fx.dest);
    match run(&fx.opts(CAP3)) {
        Err(PackError::Foreign(p)) => assert!(p.ends_with("X.bsa"), "{}", p.display()),
        other => panic!("want Foreign, got {other:?}"),
    }
    assert_eq!(listing(&fx.dest), before);

    // The right digest with the wrong size: the size alone tells it apart.
    let fx = Fx::new();
    fx.add(r"textures\a\b.dds", &noise(1000, 1));
    run(&fx.opts(CAP3)).unwrap();
    let t0 = fx.read(T0);
    let wrong = format!(
        r#"{{"version": 1, "name": "X", "files": [{{"file": "{T0}", "accepted": [{{"sha256": "{}", "size": {}}}], "pending_removal": false}}]}}"#,
        sha(&t0),
        t0.len() + 1
    );
    std::fs::write(fx.record_path(), &wrong).unwrap();
    fx.add(r"textures\a\b.dds", &noise(1000, 2));
    let before = listing(&fx.dest);
    match run(&fx.opts(CAP3)) {
        Err(PackError::Foreign(p)) => assert!(p.ends_with(T0), "{}", p.display()),
        other => panic!("want Foreign, got {other:?}"),
    }
    assert_eq!(listing(&fx.dest), before);
    assert_eq!(std::fs::read_to_string(fx.record_path()).unwrap(), wrong);
}

#[test]
fn second_pack_into_same_dest_is_refused() {
    let fx = Fx::new();
    fx.twelve();
    let other = |fx: &Fx| {
        let mut o = fx.opts(CAP3);
        o.name = "Y".into();
        o
    };

    // Held while compressing (in its progress callback).
    let (ready_tx, ready_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel::<()>();
    let o = fx.opts(CAP3);
    let first = std::thread::spawn(move || {
        let mut once = Some((ready_tx, go_rx));
        pack(&o, &|| false, &mut |_| {
            if let Some((ready, go)) = once.take() {
                ready.send(()).unwrap();
                go.recv().unwrap();
            }
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
    });
    ready_rx.recv().unwrap();
    assert!(
        matches!(run(&other(&fx)), Err(PackError::Busy(_))),
        "second pack while the first compresses"
    );
    go_tx.send(()).unwrap();
    first.join().unwrap().unwrap();

    // Held while publishing (after the provisional record): the lock must still be held.
    fx.shrink();
    let (ready_tx, ready_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel::<()>();
    let o = fx.opts(CAP3);
    let first = std::thread::spawn(move || {
        let pause = move || {
            ready_tx.send(()).unwrap();
            go_rx.recv().unwrap();
        };
        hooked(&o, Fault::Pause(Step::A, Box::new(pause)))
            .map(|_| ())
            .map_err(|e| e.to_string())
    });
    ready_rx.recv().unwrap();
    assert!(
        matches!(run(&other(&fx)), Err(PackError::Busy(_))),
        "second pack while the first publishes"
    );
    go_tx.send(()).unwrap();
    first.join().unwrap().unwrap();
    run(&other(&fx)).unwrap();
    assert!(root_names(&fx.dest).contains(&"Y - Textures.bsa".to_string()));
}

#[test]
fn invalid_record_is_refused_and_kept() {
    let h = "a".repeat(64);
    let rec = |version: &str, name: &str, files: &str| {
        format!(r#"{{"version": {version}, "name": "{name}", "files": [{files}]}}"#)
    };
    let file = |f: &str, acc: &str| {
        format!(r#"{{"file": "{f}", "accepted": [{acc}], "pending_removal": false}}"#)
    };
    let t = |hash: &str, size: u64| format!(r#"{{"sha256": "{hash}", "size": {size}}}"#);
    let one = t(&h, 1);
    let cases = [
        ("version 2", rec("2", "X", &file(T0, &one))),
        ("other name", rec("1", "Y", &file(T0, &one))),
        ("not owned", rec("1", "X", &file(r"..\\other.txt", &one))),
        ("broken JSON", "{\"version\": 1, ".to_string()),
        ("empty accepted", rec("1", "X", &file(T0, ""))),
        (
            "three accepted",
            rec(
                "1",
                "X",
                &file(T0, &[t(&h, 1), t(&h, 2), t(&h, 3)].join(",")),
            ),
        ),
        (
            "same tuple twice",
            rec("1", "X", &file(T0, &[t(&h, 1), t(&h, 1)].join(","))),
        ),
        ("63 digits", rec("1", "X", &file(T0, &t(&h[1..], 1)))),
        (
            "uppercase",
            rec("1", "X", &file(T0, &t(&"A".repeat(64), 1))),
        ),
        (
            "case twins",
            rec(
                "1",
                "X",
                &[file("X.bsa", &one), file("x.bsa", &one)].join(","),
            ),
        ),
    ];
    for (what, text) in cases {
        let fx = Fx::new();
        fx.add(r"textures\a\b.dds", &noise(1000, 1));
        std::fs::create_dir_all(fx.sdc()).unwrap();
        std::fs::write(fx.record_path(), &text).unwrap();
        let before = listing(&fx.dest);
        match run(&fx.opts(CAP3)) {
            Err(PackError::BadRecord(p, _)) => assert_eq!(p.file_name().unwrap(), "pack-x.json"),
            other => panic!("{what}: want BadRecord, got {other:?}"),
        }
        assert_eq!(
            std::fs::read_to_string(fx.record_path()).unwrap(),
            text,
            "{what}"
        );
        assert_eq!(listing(&fx.dest), before, "{what}");
    }
}

#[test]
fn staging_cleanup_waits_for_a_valid_record() {
    // A killed run leaves its staging; beside it, files Pack did not stage, one with a matching name.
    let fx = Fx::new();
    fx.add(r"textures\a\b.dds", &noise(1000, 1));
    crash(&fx, Step::A);
    let staged = temps(&fx.dest);
    assert!(!staged.is_empty(), "the killed run's staged files");
    let tmp = fx.sdc().join("tmp");
    std::fs::write(tmp.join(".sdc-pack-left.tmp"), b"not Pack's").unwrap();
    std::fs::write(tmp.join("notes.txt"), b"mine").unwrap();

    // A bad record stops the run before Pack touches its staging.
    std::fs::write(fx.record_path(), b"{").unwrap();
    assert!(matches!(run(&fx.opts(CAP3)), Err(PackError::BadRecord(..))));
    for p in &staged {
        assert!(p.is_file(), "{}", p.display());
    }

    // A good run deletes only what the killed run staged.
    std::fs::remove_file(fx.record_path()).unwrap();
    run(&fx.opts(CAP3)).unwrap();
    for p in &staged {
        assert!(!p.exists(), "{}", p.display());
    }
    assert_eq!(
        std::fs::read(tmp.join(".sdc-pack-left.tmp")).unwrap(),
        b"not Pack's"
    );
    assert_eq!(std::fs::read(tmp.join("notes.txt")).unwrap(), b"mine");
    assert_eq!(temps(&fx.dest).len(), 2);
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
fn linked_pack_folders_are_refused() {
    for part in [r"_sdc", r"_sdc\tmp", r"_sdc\displaced"] {
        let fx = Fx::new();
        fx.add(r"textures\a\b.dds", &noise(1000, 1));
        let elsewhere = fx.root.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(elsewhere.join(".sdc-pack-x.tmp"), b"keep").unwrap();
        let link = fx.dest.join(part);
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        if !junction(&link, &elsewhere) {
            eprintln!(
                "skipped: this system refused to make a junction at {}",
                link.display()
            );
            return;
        }
        match run(&fx.opts(CAP3)) {
            Err(PackError::Usage(m)) => assert!(m.contains("link"), "{part}: {m}"),
            other => panic!("{part}: want Usage, got {other:?}"),
        }
        assert_eq!(
            files_in(&elsewhere),
            [elsewhere.join(".sdc-pack-x.tmp")],
            "{part}"
        );
        assert!(!fx.dest.join(T0).exists(), "{part}");
    }
}

#[test]
fn record_changed_during_the_run_stops_publishing() {
    // An existing record edited after Pack read it.
    let fx = Fx::new();
    fx.twelve();
    run(&fx.opts(CAP3)).unwrap();
    fx.shrink();
    let before = listing(&fx.dest);
    let path = fx.record_path();
    let edit = {
        let path = path.clone();
        move || {
            let mut b = std::fs::read(&path).unwrap();
            b.extend_from_slice(b"\n\n");
            std::fs::write(&path, b).unwrap();
        }
    };
    let edited = {
        let mut b = std::fs::read(&path).unwrap();
        b.extend_from_slice(b"\n\n");
        b
    };
    match hooked(
        &fx.opts(CAP3),
        Fault::Pause(Step::AfterWalk, Box::new(edit)),
    ) {
        Err(PackError::PublishStopped {
            path: p, written, ..
        }) => {
            assert_eq!(p.file_name().unwrap(), "pack-x.json");
            assert!(written.is_empty(), "{written:?}");
        }
        other => panic!("want PublishStopped, got {other:?}"),
    }
    assert_eq!(std::fs::read(&path).unwrap(), edited);
    assert_eq!(listing(&fx.dest), before);
    assert!(temps(&fx.dest).is_empty());

    // A record that appears where there was none is not replaced.
    let fx = Fx::new();
    fx.add(r"textures\a\b.dds", &noise(1000, 1));
    let path = fx.record_path();
    let plant = {
        let path = path.clone();
        move || std::fs::write(&path, b"planted").unwrap()
    };
    match hooked(
        &fx.opts(CAP3),
        Fault::Pause(Step::AfterWalk, Box::new(plant)),
    ) {
        Err(PackError::PublishStopped { path: p, .. }) => {
            assert_eq!(p.file_name().unwrap(), "pack-x.json")
        }
        other => panic!("want PublishStopped, got {other:?}"),
    }
    assert_eq!(std::fs::read(&path).unwrap(), b"planted");
    assert!(listing(&fx.dest).is_empty());
}

#[test]
fn dest_fresh_same_and_nested_through_two_runs() {
    // A destination that does not exist yet, two folders deep.
    let fx = Fx::new();
    fx.twelve();
    let mut o = fx.opts(CAP3);
    o.dest = fx.root.join("new").join("deeper");
    run(&o).unwrap();
    let first = listing(&o.dest);
    let r = run(&o).unwrap();
    assert_eq!(listing(&o.dest), first);
    assert!(r.removed.is_empty());
    assert_eq!(first.len(), 4);

    // dest == input, with the author's own X.esp and X.bsa.
    let fx = Fx::new();
    fx.twelve();
    fx.add("X.esp", b"");
    fx.add("X.bsa", b"author's archive");
    let mut o = fx.opts(CAP3);
    o.dest = fx.input.clone();
    o.keep_main_free = true;
    for pass in 0..2 {
        let r = run(&o).unwrap_or_else(|e| panic!("pass {pass}: {e}"));
        let mut loose: Vec<String> = r
            .loose
            .iter()
            .map(|l| l.rel.display().to_string())
            .collect();
        loose.sort();
        assert_eq!(loose, ["X.bsa", "X.esp"], "pass {pass}");
        assert!(r.loose.iter().all(|l| l.reason == LooseReason::NotTexture));
        assert_eq!(
            std::fs::read(fx.input.join("X.esp")).unwrap(),
            b"",
            "pass {pass}"
        );
        assert_eq!(
            std::fs::read(fx.input.join("X.bsa")).unwrap(),
            b"author's archive",
            "pass {pass}"
        );
        assert!(
            r.warnings
                .iter()
                .any(|w| w.contains("override the archives")),
            "pass {pass}: {:?}",
            r.warnings
        );
        assert!(
            !r.warnings.iter().any(|w| w.contains("load only beside")),
            "the author's X.esp loads them: {:?}",
            r.warnings
        );
        assert_eq!(
            root_names(&fx.input),
            names(&[
                T0,
                "X1 - Textures.bsa",
                "X1.bsa",
                "X1.esp",
                "X.bsa",
                "X.esp",
                "textures"
            ])
        );
    }

    // dest inside input: never read or listed.
    let fx = Fx::new();
    fx.twelve();
    fx.add(r"packed\textures\old.dds", b"inside dest");
    let mut o = fx.opts(CAP3);
    o.dest = fx.input.join("packed");
    for pass in 0..2 {
        let r = run(&o).unwrap();
        assert!(r.loose.is_empty(), "pass {pass}: {:?}", r.loose);
        let all: usize = r.archives.iter().map(|a| a.files).sum();
        assert_eq!(all, 12, "pass {pass}");
    }

    // dest inside the textures being packed: refused, nothing written.
    for (input_is_root, existing) in [(false, true), (false, false), (true, true)] {
        let fx = Fx::new();
        fx.twelve();
        fx.add(r"textures\armor\a.dds", b"x");
        let input = if input_is_root {
            fx.input.join("textures")
        } else {
            fx.input.clone()
        };
        let dest = if existing {
            fx.input.join(r"textures\armor")
        } else {
            fx.input.join(r"textures\armor\new")
        };
        let before = listing(&fx.input);
        match run(&opts_for(&input, &dest, CAP3)) {
            Err(PackError::Usage(m)) => assert!(m.contains("inside the textures"), "{m}"),
            other => panic!("want Usage, got {other:?}"),
        }
        assert_eq!(listing(&fx.input), before);
        assert!(!fx.input.join(r"textures\armor\_sdc").exists());
        assert!(!fx.input.join(r"textures\armor\new").exists());
    }
}

#[test]
fn pack_with_no_textures_writes_nothing() {
    let fx = Fx::new();
    fx.add(r"meshes\a.nif", b"nif");
    fx.add("a.dds", b"dds");
    match run(&fx.opts(CAP3)) {
        Err(PackError::NothingToPack { loose, .. }) => {
            let mut got: Vec<(String, LooseReason)> = loose
                .into_iter()
                .map(|Loose { rel, reason }| (rel.display().to_string(), reason))
                .collect();
            got.sort_by(|a, b| a.0.cmp(&b.0));
            assert_eq!(
                got,
                [
                    ("a.dds".to_string(), LooseReason::NotTexture),
                    (r"meshes\a.nif".to_string(), LooseReason::NotTexture)
                ]
            );
        }
        other => panic!("want NothingToPack, got {other:?}"),
    }
    assert!(listing(&fx.dest).is_empty());

    let fx = Fx::new();
    fx.add("textures\\\u{e9}.dds", b"dds");
    match run(&fx.opts(CAP3)) {
        Err(PackError::NothingToPack { loose, .. }) => assert_eq!(
            loose,
            [Loose {
                rel: PathBuf::from("textures\\\u{e9}.dds"),
                reason: LooseReason::Name(NameError::NotAscii)
            }]
        ),
        other => panic!("want NothingToPack, got {other:?}"),
    }
    assert!(listing(&fx.dest).is_empty());
}

/// B7 (Note IY2): a run with nothing to pack makes no destination on a fresh path.
#[test]
fn a_pack_with_nothing_to_pack_makes_no_destination() {
    let fx = Fx::new();
    fx.add("a.dds", b"dds");
    assert!(matches!(
        run(&fx.opts(CAP3)),
        Err(PackError::NothingToPack { .. })
    ));
    assert!(!fx.dest.exists());
}

#[test]
fn a_pack_with_nothing_to_pack_makes_no_sdc_in_an_existing_destination() {
    let fx = Fx::new();
    fx.add("a.dds", b"dds");
    std::fs::create_dir_all(&fx.dest).unwrap();
    std::fs::write(fx.dest.join("keep.txt"), b"k").unwrap();
    assert!(matches!(
        run(&fx.opts(CAP3)),
        Err(PackError::NothingToPack { .. })
    ));
    assert!(fx.dest.join("keep.txt").is_file());
    assert!(!fx.sdc().exists());
}

#[test]
fn a_run_with_nothing_to_pack_keeps_an_earlier_sdc_folder() {
    let fx = Fx::new();
    fx.add("a.dds", b"dds");
    std::fs::create_dir_all(fx.sdc()).unwrap();
    std::fs::write(fx.sdc().join("pack.lock"), b"L").unwrap();
    std::fs::write(fx.sdc().join("note.txt"), b"n").unwrap();
    assert!(matches!(
        run(&fx.opts(CAP3)),
        Err(PackError::NothingToPack { .. })
    ));
    assert_eq!(std::fs::read(fx.sdc().join("pack.lock")).unwrap(), b"L");
    assert_eq!(std::fs::read(fx.sdc().join("note.txt")).unwrap(), b"n");
}

#[test]
fn a_run_with_nothing_to_pack_and_an_empty_sdc_behaves_as_today() {
    let fx = Fx::new();
    fx.add("a.dds", b"dds");
    std::fs::create_dir_all(fx.sdc()).unwrap();
    assert!(matches!(
        run(&fx.opts(CAP3)),
        Err(PackError::NothingToPack { .. })
    ));
    assert!(fx.sdc().join("pack.lock").is_file());
}

/// The length of an archive holding only `rel` (packed alone into a scratch folder).
fn alone_len(rel: &str, bytes: &[u8]) -> u64 {
    let fx = Fx::new();
    fx.add(rel, bytes);
    run(&fx.opts(DEFAULT_MAX_SIZE)).unwrap().archives[0].bytes
}

#[test]
fn single_file_over_cap_is_an_error_naming_it() {
    let big = noise(5000, 7);
    let big_len = alone_len(r"textures\a\big.dds", &big);
    let small_len = alone_len(r"textures\a\a.dds", &noise(100, 8));

    // (a) the only file; (b) after a smaller file that filled the first archive (rollover).
    for with_small in [false, true] {
        let fx = Fx::new();
        fx.add(r"textures\a\big.dds", &big);
        if with_small {
            fx.add(r"textures\a\a.dds", &noise(100, 8));
        }
        let cap = small_len + 10;
        assert!(cap < big_len);
        match run(&fx.opts(cap)) {
            Err(PackError::TooBig {
                name,
                packed,
                cap: c,
            }) => {
                assert_eq!(name, r"textures\a\big.dds");
                assert_eq!(packed, big_len);
                assert_eq!(c, cap);
            }
            other => panic!("want TooBig, got {other:?}"),
        }
        assert!(listing(&fx.dest).is_empty());
        assert!(temps(&fx.dest).is_empty());
    }
}

#[test]
fn unpackable_files_stay_loose_with_reasons() {
    let fx = Fx::new();
    fx.add("textures\\\u{e9}.dds", b"a");
    let long = format!(r"textures\{}.dds", "x".repeat(243));
    assert_eq!(long.len(), 256);
    fx.add(&long, b"b");
    fx.add(r"textures\c\apmplvkomzz.dds", b"c");
    fx.add(r"textures\c\accugnhsszz.dds", b"d");
    let r = run(&fx.opts(DEFAULT_MAX_SIZE)).unwrap();
    let mut got: Vec<(String, LooseReason)> = r
        .loose
        .iter()
        .map(|l| (l.rel.display().to_string(), l.reason.clone()))
        .collect();
    got.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        got,
        [
            (
                r"textures\c\apmplvkomzz.dds".to_string(),
                LooseReason::Name(NameError::Collision(r"textures\c\accugnhsszz.dds".into()))
            ),
            (long.clone(), LooseReason::Name(NameError::TooLong)),
            (
                "textures\\\u{e9}.dds".to_string(),
                LooseReason::Name(NameError::NotAscii)
            ),
        ]
    );
    let packed = contents(&fx.dest.join(T0));
    assert_eq!(
        packed.keys().collect::<Vec<_>>(),
        ["textures/c/accugnhsszz.dds"]
    );
    assert_eq!(
        LooseReason::Name(NameError::Collision(r"textures\c\accugnhsszz.dds".into())).to_string(),
        r"same name hash as textures\c\accugnhsszz.dds"
    );
    assert_eq!(
        LooseReason::NotTexture.to_string(),
        r"not a .dds under textures\"
    );
    assert_eq!(LooseReason::OverReaderLimit.to_string(), "over 512 MiB");
}

#[test]
fn warning_without_author_plugin() {
    let fx = Fx::new();
    fx.add(r"textures\a\b.dds", &noise(1000, 1));
    let r = run(&fx.opts(CAP3)).unwrap();
    assert!(
        r.warnings
            .iter()
            .any(|w| w.contains("load only beside a plugin named X.esp, .esm or .esl")),
        "{:?}",
        r.warnings
    );

    let fx = Fx::new();
    fx.add(r"textures\a\b.dds", &noise(1000, 1));
    fx.add("X.esp", b"");
    let r = run(&fx.opts(CAP3)).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);

    // Pack's own loader plugin, removed by this run, does not count.
    let fx = Fx::new();
    fx.add(r"textures\a\b.dds", &noise(1000, 1));
    let mut o = fx.opts(CAP3);
    o.loader_plugin = true;
    let r = run(&o).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(r.plugins, ["X.esp"]);
    o.loader_plugin = false;
    let r = run(&o).unwrap();
    assert_eq!(r.removed, ["X.esp"]);
    assert!(
        r.warnings.iter().any(|w| w.contains("load only beside")),
        "{:?}",
        r.warnings
    );
}

#[test]
fn cancel_leaves_no_trace() {
    let fx = Fx::new();
    fx.twelve();
    let calls = AtomicUsize::new(0);
    let r = pack(
        &fx.opts(CAP3),
        &|| calls.load(Ordering::SeqCst) >= 3,
        &mut |_| {
            calls.fetch_add(1, Ordering::SeqCst);
        },
    );
    assert!(matches!(r, Err(PackError::Cancelled)), "{r:?}");
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert!(listing(&fx.dest).is_empty());
    assert!(temps(&fx.dest).is_empty());
    assert!(!fx.record_path().exists());
}

/// `dir` extended with nested folders to exactly `len` characters.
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
fn long_destination_path() {
    // 270: every path is past MAX_PATH. 236: `<dest>\X - Textures.bsa` (253) fits, `<dest>\_sdc\tmp\.sdc-pack-*.tmp`
    // (266) does not, so the long form is decided per path, not from the final path.
    for len in [270usize, 236] {
        let fx = Fx::new();
        fx.add(r"textures\a\b.dds", &noise(1000, 1));
        let dest = path_of_len(&fx.root, len);
        assert!(dest.join(T0).as_os_str().len() < 260 || len == 270);
        let o = opts_for(&fx.input, &dest, CAP3);
        run(&o).unwrap_or_else(|e| panic!("{len}: first pack: {e}"));
        let first = std::fs::read(dest.join(T0)).unwrap();
        fx.add(r"textures\a\b.dds", &noise(1000, 2));
        run(&o).unwrap_or_else(|e| panic!("{len}: second pack: {e}"));
        let second = std::fs::read(dest.join(T0)).unwrap();
        assert_ne!(first, second);
        let rec: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dest.join(r"_sdc\pack-x.json")).unwrap())
                .unwrap();
        assert_eq!(accepted(&rec, T0), [(sha(&second), second.len() as u64)]);
        assert!(temps(&dest).is_empty());
    }
}

#[test]
fn progress_reaches_total() {
    let fx = Fx::new();
    fx.twelve();
    fx.add(r"textures\l\small.dds", b"tiny");
    let mut seen: Vec<vfs::pack::Progress> = Vec::new();
    pack(&fx.opts(CAP3), &|| false, &mut |p| seen.push(p)).unwrap();
    assert_eq!(seen.len(), 13);
    let last = seen.last().unwrap();
    assert_eq!((last.files_done, last.files_total), (13, 13));
    assert_eq!(last.bytes_total, 12 * 102_400 + 4);
    assert_eq!(last.bytes_done, last.bytes_total);
    for w in seen.windows(2) {
        assert!(w[1].files_done == w[0].files_done + 1 && w[1].bytes_done > w[0].bytes_done);
    }
}

#[test]
fn saving_line_cases() {
    assert_eq!(PackReport::default().saving_line(), None);
    let r = PackReport {
        packed_loose_bytes: 100 << 20,
        packed_archive_bytes: 150 << 20,
        ..PackReport::default()
    };
    let line = r.saving_line().unwrap();
    assert!(line.contains("larger") && line.contains("50%"), "{line}");
    let r = PackReport {
        packed_loose_bytes: 100 << 20,
        packed_archive_bytes: 25 << 20,
        ..PackReport::default()
    };
    let line = r.saving_line().unwrap();
    assert!(line.contains("smaller") && line.contains("75%"), "{line}");
}

#[test]
fn edit_between_check_and_publish_is_kept() {
    // T is replaced by someone else after Pack's last check: the edited file stays at T.
    let fx = Fx::new();
    fx.twelve();
    run(&fx.opts(CAP3)).unwrap();
    fx.shrink();
    let t = fx.dest.join(T0);
    let edit = {
        let t = t.clone();
        move || std::fs::write(&t, b"edited by the author").unwrap()
    };
    match hooked(
        &fx.opts(CAP3),
        Fault::Pause(Step::BeforeTarget(0), Box::new(edit)),
    ) {
        Err(PackError::PublishStopped {
            path,
            kept_at: Some(k),
            restored: true,
            not_back: None,
            written,
        }) => {
            assert_eq!(path, t);
            assert!(written.is_empty());
            // Put back, and its moved-aside name is kept too (never deleted after a restore).
            assert_eq!(displaced(&fx.dest), std::slice::from_ref(&k));
            assert_eq!(std::fs::read(&k).unwrap(), b"edited by the author");
        }
        other => panic!("want PublishStopped with kept_at, got {other:?}"),
    }
    assert_eq!(std::fs::read(&t).unwrap(), b"edited by the author");
    assert!(temps(&fx.dest).is_empty());

    // The same for a stale file (plugins go first).
    let fx = Fx::new();
    fx.twelve();
    run(&fx.opts(CAP3)).unwrap();
    fx.shrink();
    let s = fx.dest.join("X1.esp");
    let edit = {
        let s = s.clone();
        move || std::fs::write(&s, b"author's plugin").unwrap()
    };
    match hooked(
        &fx.opts(CAP3),
        Fault::Pause(Step::BeforeStale(0), Box::new(edit)),
    ) {
        Err(PackError::PublishStopped {
            path,
            kept_at: Some(k),
            restored: true,
            not_back: None,
            written,
        }) => {
            assert_eq!(path, s);
            assert_eq!(written, [(T0.to_string(), Op::Replaced)]);
            assert_eq!(displaced(&fx.dest), std::slice::from_ref(&k));
        }
        other => panic!("want PublishStopped with kept_at, got {other:?}"),
    }
    assert_eq!(std::fs::read(&s).unwrap(), b"author's plugin");

    // The moved-aside copy is edited and a new file appears at T: both survive, attributes included.
    let fx = Fx::new();
    fx.twelve();
    run(&fx.opts(CAP3)).unwrap();
    fx.shrink();
    let (dest, t2) = (fx.dest.clone(), fx.dest.join(T0));
    let race = move || {
        let d = displaced(&dest);
        assert_eq!(d.len(), 1, "{d:?}");
        std::fs::write(&d[0], b"edited aside").unwrap();
        set_readonly(&d[0], true);
        // Writable, so a restore that renames over it (instead of failing) would replace it.
        std::fs::write(&t2, b"new at T").unwrap();
    };
    let kept = match hooked(
        &fx.opts(CAP3),
        Fault::Pause(Step::AfterDisplaceTarget(0), Box::new(race)),
    ) {
        Err(PackError::PublishStopped {
            path,
            kept_at: Some(k),
            ..
        }) => {
            assert!(path.ends_with(T0));
            k
        }
        other => panic!("want PublishStopped with kept_at, got {other:?}"),
    };
    let t = fx.dest.join(T0);
    assert_eq!(displaced(&fx.dest), std::slice::from_ref(&kept));
    // Kept under its own name, in this run's folder.
    assert_eq!(kept.file_name().unwrap(), T0);
    assert_eq!(
        kept.parent().unwrap().parent().unwrap(),
        fx.sdc().join("displaced")
    );
    assert_eq!(std::fs::read(&kept).unwrap(), b"edited aside");
    assert_eq!(std::fs::read(&t).unwrap(), b"new at T");
    assert!(std::fs::metadata(&kept).unwrap().permissions().readonly());
    assert!(!std::fs::metadata(&t).unwrap().permissions().readonly());
    set_readonly(&kept, false);
}

fn set_readonly(p: &Path, on: bool) {
    let mut perm = std::fs::metadata(p).unwrap().permissions();
    perm.set_readonly(on);
    std::fs::set_permissions(p, perm).unwrap();
}

/// T78: a read-only file Pack would remove or replace can be moved but not deleted, so the run stopped part way, and
/// a stale one stopped every later run too. It is refused before anything changes.
#[test]
fn a_read_only_recorded_file_is_refused_before_anything_changes() {
    for name in ["X1.esp", T0] {
        let fx = Fx::new();
        fx.twelve();
        run(&fx.opts(CAP3)).unwrap();
        fx.shrink();
        let locked = fx.dest.join(name);
        set_readonly(&locked, true);
        let files = |fx: &Fx| -> BTreeMap<PathBuf, Vec<u8>> {
            std::fs::read_dir(&fx.dest)
                .unwrap()
                .map(|e| e.unwrap().path())
                .filter(|p| p.is_file())
                .chain([fx.record_path()])
                .map(|p| (p.clone(), std::fs::read(p).unwrap()))
                .collect()
        };
        let before = files(&fx);
        let e = run(&fx.opts(CAP3)).unwrap_err().to_string();
        assert!(e.contains(name) && e.contains("read-only"), "{e}");
        assert_eq!(files(&fx), before, "{name}");
        assert!(displaced(&fx.dest).is_empty(), "{name}");
        set_readonly(&locked, false);
        run(&fx.opts(CAP3)).unwrap();
    }
}

/// F36: loose files beside the archives win in game, also when the input is the `textures` folder itself.
#[test]
fn a_textures_input_packed_beside_itself_warns_of_the_loose_copies() {
    let fx = Fx::new();
    fx.add(r"textures\a\b.dds", &noise(1000, 1));
    let warned = |dest: &Path| {
        let o = opts_for(&fx.input.join("textures"), dest, CAP3);
        let r = run(&o).unwrap();
        r.warnings.iter().any(|w| w.contains("loose copies"))
    };
    assert!(warned(&fx.input));
    assert!(!warned(&fx.dest));
}

/// L156: the longest file name a run makes must fit Windows' 255.
#[test]
fn a_name_too_long_for_its_archives_is_refused() {
    let ok = "a".repeat(240);
    assert_eq!(check_pack_name(&ok), Ok(()));
    let e = check_pack_name(&"a".repeat(241)).unwrap_err();
    assert!(e.contains("240"), "{e}");
}

#[test]
fn displacement_never_lands_on_an_existing_file() {
    // Leftovers of earlier runs, one in the folder this run tries first: all survive and are named.
    let fx = Fx::new();
    fx.twelve();
    run(&fx.opts(CAP3)).unwrap();
    fx.shrink();
    let d = fx.sdc().join("displaced");
    std::fs::create_dir_all(d.join("first")).unwrap();
    let planted = [
        d.join(T0),
        d.join("first").join(T0),
        d.join("1-X - Textures.bsa"),
    ];
    for (i, p) in planted.iter().enumerate() {
        std::fs::write(p, format!("leftover {i}")).unwrap();
    }
    let r = pack_with_hooks(
        &fx.opts(CAP3),
        &|| false,
        &mut |_| {},
        TestHooks {
            run_id: Some("first".into()),
            ..TestHooks::default()
        },
    )
    .unwrap();
    for (i, p) in planted.iter().enumerate() {
        assert_eq!(
            std::fs::read(p).unwrap(),
            format!("leftover {i}").as_bytes()
        );
        assert!(
            r.warnings
                .iter()
                .any(|w| w.contains(&p.display().to_string())),
            "{} not in {:?}",
            p.display(),
            r.warnings
        );
    }
    assert_eq!(displaced(&fx.dest).len(), 3, "this run left nothing aside");
    assert_eq!(root_names(&fx.dest), [T0]);
}

#[test]
fn only_verified_run_folders_in_displaced_are_cleaned() {
    // An author's empty folder and a folder with a note in `displaced\`, with no run marker: both stay, and the note is
    // reported as unknown content, not as left by an interrupted Pack.
    let fx = Fx::new();
    fx.add(r"textures\a\b.dds", &noise(1000, 1));
    let d = fx.sdc().join("displaced");
    let backup = d.join("backup");
    std::fs::create_dir_all(&backup).unwrap();
    let notes = d.join("notes");
    std::fs::create_dir_all(&notes).unwrap();
    std::fs::write(notes.join("n.txt"), b"mine").unwrap();
    // A folder with Pack's id form but no marker is not a run's either.
    let unmarked = d.join("1-abc");
    std::fs::create_dir_all(&unmarked).unwrap();
    let r = run(&fx.opts(CAP3)).unwrap();
    assert!(backup.is_dir(), "the author's empty folder stays");
    assert!(unmarked.is_dir(), "an unmarked run folder stays");
    assert_eq!(std::fs::read(notes.join("n.txt")).unwrap(), b"mine");
    let n = notes.display().to_string();
    assert!(
        !r.warnings
            .iter()
            .any(|w| w.contains("interrupted Pack") && w.contains(&n)),
        "{:?}",
        r.warnings
    );
    assert!(
        r.warnings
            .iter()
            .any(|w| w.contains("not Pack's") && w.contains(&n)),
        "{:?}",
        r.warnings
    );
}

#[test]
fn a_stopped_run_keeps_its_marker_while_it_has_files_aside() {
    // A stop leaves the moved-aside copy in the run folder: the next runs still name it as Pack's, and once the user
    // deletes it the folder and the marker go.
    let fx = Fx::new();
    fx.twelve();
    run(&fx.opts(CAP3)).unwrap();
    fx.shrink();
    let dest = fx.dest.clone();
    let edit = move || {
        let d = displaced(&dest);
        std::fs::write(&d[0], b"edited aside").unwrap();
    };
    let k = match hooked(
        &fx.opts(CAP3),
        Fault::Pause(Step::AfterDisplaceTarget(0), Box::new(edit)),
    ) {
        Err(PackError::PublishStopped {
            kept_at: Some(k), ..
        }) => k,
        other => panic!("want PublishStopped with kept_at, got {other:?}"),
    };
    let markers = || {
        files_in(&fx.sdc())
            .into_iter()
            .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("run-"))
            .count()
    };
    assert_eq!(
        markers(),
        1,
        "the stopped run's marker stays with its files"
    );
    // The author moves the restored copy away; the next pack names the copy still aside as an interrupted Pack's.
    std::fs::remove_file(fx.dest.join(T0)).unwrap();
    let r = run(&fx.opts(CAP3)).unwrap();
    assert!(names_kept_copy(&r.warnings, &k), "{:?}", r.warnings);
    assert_eq!(markers(), 1);
    std::fs::remove_file(&k).unwrap();
    run(&fx.opts(CAP3)).unwrap();
    assert_eq!(markers(), 0, "an empty run folder and its marker go");
    assert!(files_in(&fx.sdc().join("displaced")).is_empty());
}

/// Whether a warning names `kept` as a copy an interrupted Pack kept: its folder, then its name.
fn names_kept_copy(warnings: &[String], kept: &Path) -> bool {
    let folder = kept.parent().unwrap().display().to_string();
    let name = kept.file_name().unwrap().to_string_lossy().into_owned();
    warnings.iter().any(|w| {
        w.strip_prefix("kept by an interrupted Pack in ")
            .and_then(|rest| rest.strip_prefix(&folder))
            .is_some_and(|rest| rest.contains(&name))
    })
}

#[test]
fn a_note_beside_a_kept_copy_is_not_called_packs() {
    // A stop keeps Pack's copy in its run folder; the author adds a note there before the next pack.
    let fx = Fx::new();
    fx.twelve();
    run(&fx.opts(CAP3)).unwrap();
    fx.shrink();
    let dest = fx.dest.clone();
    let edit = move || {
        let d = displaced(&dest);
        std::fs::write(&d[0], b"edited aside").unwrap();
    };
    let k = match hooked(
        &fx.opts(CAP3),
        Fault::Pause(Step::AfterDisplaceTarget(0), Box::new(edit)),
    ) {
        Err(PackError::PublishStopped {
            kept_at: Some(k), ..
        }) => k,
        other => panic!("want PublishStopped with kept_at, got {other:?}"),
    };
    let note = k.parent().unwrap().join("recovery-notes.txt");
    std::fs::write(&note, b"mine").unwrap();
    std::fs::remove_file(fx.dest.join(T0)).unwrap();
    let r = run(&fx.opts(CAP3)).unwrap();
    assert!(names_kept_copy(&r.warnings, &k), "{:?}", r.warnings);
    assert!(
        !r.warnings
            .iter()
            .any(|w| w.contains("interrupted Pack") && w.contains("recovery-notes.txt")),
        "{:?}",
        r.warnings
    );
    let n = note.display().to_string();
    assert!(
        r.warnings
            .iter()
            .any(|w| w.contains("not Pack's") && w.contains(&n)),
        "{:?}",
        r.warnings
    );
    assert_eq!(std::fs::read(&note).unwrap(), b"mine");
    assert_eq!(std::fs::read(&k).unwrap(), b"edited aside");
}

#[test]
fn a_failure_after_a_removal_lists_it_as_removed() {
    // X1.esp (stale plugins go first) is removed, then the author edits X.bsa before Pack moves it.
    let fx = Fx::new();
    fx.twelve();
    run(&fx.opts(CAP3)).unwrap();
    fx.shrink();
    let bsa = fx.dest.join("X.bsa");
    let edit = {
        let bsa = bsa.clone();
        move || std::fs::write(&bsa, b"author's").unwrap()
    };
    let r = hooked(
        &fx.opts(CAP3),
        Fault::Pause(Step::BeforeStale(1), Box::new(edit)),
    );
    let msg = match &r {
        Err(e @ PackError::PublishStopped { path, .. }) => {
            assert_eq!(path, &bsa);
            e.to_string()
        }
        other => panic!("want PublishStopped, got {other:?}"),
    };
    assert!(!fx.dest.join("X1.esp").exists());
    assert!(msg.contains(r#"Already removed: ["X1.esp"]"#), "{msg}");
    assert!(
        msg.contains(&format!(r#"Already replaced: ["{T0}"]"#)),
        "{msg}"
    );
    match r {
        Err(PackError::PublishStopped { written, .. }) => assert_eq!(
            written,
            [
                (T0.to_string(), Op::Replaced),
                ("X1.esp".to_string(), Op::Removed)
            ]
        ),
        other => panic!("want PublishStopped, got {other:?}"),
    }
}

#[test]
#[cfg(windows)]
fn a_linked_record_is_refused_and_kept() {
    // The record is a file symlink to a valid record elsewhere.
    let fx = Fx::new();
    fx.add(r"textures\a\b.dds", &noise(1000, 1));
    run(&fx.opts(CAP3)).unwrap();
    let rec = fx.record_path();
    let elsewhere = fx.root.join("record.json");
    std::fs::rename(&rec, &elsewhere).unwrap();
    let bytes = std::fs::read(&elsewhere).unwrap();
    if let Err(e) = std::os::windows::fs::symlink_file(&elsewhere, &rec) {
        // Only the missing symlink privilege (ERROR_PRIVILEGE_NOT_HELD) skips; any other failure is the fixture's.
        assert_eq!(e.raw_os_error(), Some(1314), "making the symlink: {e}");
        eprintln!("skipped: this system refused to make a file symlink ({e})");
        return;
    }
    let before = listing(&fx.dest);
    fx.add(r"textures\a\b.dds", &noise(1000, 2));
    match run(&fx.opts(CAP3)) {
        Err(PackError::BadRecord(p, why)) => {
            assert_eq!(p, rec);
            assert!(why.contains("link"), "{why}");
        }
        other => panic!("want BadRecord, got {other:?}"),
    }
    assert!(std::fs::symlink_metadata(&rec).is_ok_and(|m| m.file_type().is_symlink()));
    assert_eq!(std::fs::read(&elsewhere).unwrap(), bytes);
    assert_eq!(listing(&fx.dest), before);
}

#[test]
#[cfg(windows)]
fn a_junction_at_the_record_is_refused_and_kept() {
    // A junction needs no privilege: the record path is a reparse point to a folder.
    let fx = Fx::new();
    fx.add(r"textures\a\b.dds", &noise(1000, 1));
    let rec = fx.record_path();
    std::fs::create_dir_all(rec.parent().unwrap()).unwrap();
    let elsewhere = fx.root.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("keep.txt"), b"keep").unwrap();
    // A junction needs no privilege, so this test always runs: a setup failure fails it.
    assert!(junction(&rec, &elsewhere), "could not make the junction");
    match run(&fx.opts(CAP3)) {
        Err(PackError::BadRecord(p, why)) => {
            assert_eq!(p, rec);
            assert!(why.contains("link"), "{why}");
        }
        other => panic!("want BadRecord, got {other:?}"),
    }
    assert!(std::fs::symlink_metadata(&rec).is_ok());
    assert_eq!(files_in(&elsewhere), [elsewhere.join("keep.txt")]);
    assert!(!fx.dest.join(T0).exists());
}

#[test]
fn long_archive_names_repack() {
    // `<N> - Textures.bsa` of 255 characters, the longest a file name can be.
    let fx = Fx::new();
    fx.add(r"textures\a\b.dds", &noise(1000, 1));
    let mut o = fx.opts(CAP3);
    o.name = "n".repeat(255 - " - Textures.bsa".len());
    let t0 = format!("{} - Textures.bsa", o.name);
    assert_eq!(t0.len(), 255);
    run(&o).unwrap();
    fx.add(r"textures\a\b.dds", &noise(1000, 2));
    let r = run(&o).unwrap_or_else(|e| panic!("repack: {e}"));
    assert_eq!(r.archives[0].file_name, t0);
    assert_eq!(root_names(&fx.dest), [t0]);
    assert!(displaced(&fx.dest).is_empty());
}

/// Opens `p` with the given Windows share mode (FILE_SHARE_READ 1, WRITE 2, DELETE 4) and keeps it open.
#[cfg(windows)]
fn hold(p: &Path, share: u32) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(share)
        .open(p)
        .unwrap()
}

#[test]
#[cfg(windows)]
fn a_moved_copy_held_open_by_another_program_is_kept() {
    // A handle opened on the moved-aside copy before Pack checks it, with and without delete sharing, or none.
    for (step, share) in [
        (Step::AfterDisplaceTarget(0), 7),
        (Step::AfterDisplaceTarget(0), 3),
        (Step::AfterDisplaceTarget(0), 0),
        (Step::AfterDisplaceStale(0), 7),
    ] {
        let ctx = format!("{step:?} share {share}");
        let fx = Fx::new();
        fx.twelve();
        run(&fx.opts(CAP3)).unwrap();
        fx.shrink();
        let (name, old) = match step {
            Step::AfterDisplaceStale(_) => ("X1.esp", fx.read("X1.esp")),
            _ => (T0, fx.read(T0)),
        };
        let held = Arc::new(Mutex::new(None));
        let (dest, h) = (fx.dest.clone(), held.clone());
        let grab = move || {
            let d = displaced(&dest);
            assert_eq!(d.len(), 1, "{d:?}");
            *h.lock().unwrap() = Some(hold(&d[0], share));
        };
        let r = hooked(&fx.opts(CAP3), Fault::Pause(step, Box::new(grab)));
        drop(held.lock().unwrap().take());
        let kept_at = match r {
            Err(PackError::PublishStopped { path, kept_at, .. }) => {
                assert!(path.ends_with(name), "{ctx}: {}", path.display());
                kept_at
            }
            other => panic!("{ctx}: want PublishStopped, got {other:?}"),
        };
        // The copy survives: back at its path, or kept aside.
        let at_path = std::fs::read(fx.dest.join(name)).ok();
        let aside = kept_at.as_ref().map(|k| std::fs::read(k).unwrap());
        assert!(
            at_path.as_ref() == Some(&old) || aside.as_ref() == Some(&old),
            "{ctx}: the copy is gone (kept_at {kept_at:?})"
        );
    }
}

#[test]
#[cfg(windows)]
fn the_moved_copy_is_held_from_check_to_delete() {
    // Once Pack has checked the moved-aside copy, nothing can rename it or put another file in its place.
    let fx = Fx::new();
    fx.twelve();
    run(&fx.opts(CAP3)).unwrap();
    fx.shrink();
    let swapped = Arc::new(Mutex::new(None));
    let (dest, s) = (fx.dest.clone(), swapped.clone());
    let swap = move || {
        let d = displaced(&dest);
        let moved = d[0].with_extension("moved");
        let r = std::fs::rename(&d[0], &moved);
        if r.is_ok() {
            std::fs::write(&d[0], b"another file").unwrap();
        }
        *s.lock().unwrap() = Some((r.is_ok(), d[0].clone()));
    };
    hooked(
        &fx.opts(CAP3),
        Fault::Pause(Step::AfterInstallTarget(0), Box::new(swap)),
    )
    .unwrap();
    let (renamed, path) = swapped.lock().unwrap().take().unwrap();
    assert!(
        !renamed,
        "the checked copy could be renamed before its delete"
    );
    assert!(!path.exists());
}

#[test]
fn an_identical_file_at_an_empty_slot_is_not_taken() {
    // No X.esp at the final check; the author's own blank X.esp appears before Pack installs one.
    let fx = Fx::new();
    fx.add(r"textures\a\b.dds", &noise(1000, 1));
    run(&fx.opts(CAP3)).unwrap();
    let mut o = fx.opts(CAP3);
    o.loader_plugin = true;
    let esp = fx.dest.join("X.esp");
    let author = {
        let esp = esp.clone();
        move || {
            std::fs::write(&esp, BLANK_PLUGIN).unwrap();
            set_readonly(&esp, true);
        }
    };
    match hooked(&o, Fault::Pause(Step::BeforeTarget(1), Box::new(author))) {
        Err(PackError::PublishStopped {
            path,
            kept_at: None,
            ..
        }) => assert_eq!(path, esp),
        other => panic!("want PublishStopped, got {other:?}"),
    }
    // Still the author's file (Pack's copy would not be read-only).
    assert!(std::fs::metadata(&esp).unwrap().permissions().readonly());
    assert!(displaced(&fx.dest).is_empty());
    set_readonly(&esp, false);
    // The record no longer accepts Pack's tuple for X.esp, so a run with the loader plugin off leaves it alone.
    assert!(!record_files(&fx.record())
        .iter()
        .any(|(f, _, _)| f == "X.esp"));
    let r = run(&fx.opts(CAP3)).unwrap();
    assert!(r.removed.is_empty(), "{:?}", r.removed);
    assert_eq!(std::fs::read(&esp).unwrap(), BLANK_PLUGIN);
}

#[test]
fn a_stale_path_empty_at_the_check_is_left_alone() {
    // X1.esp is already gone at the final check; the author's own blank X1.esp appears before stale removal.
    let fx = Fx::new();
    fx.twelve();
    run(&fx.opts(CAP3)).unwrap();
    fx.shrink();
    let esp = fx.dest.join("X1.esp");
    std::fs::remove_file(&esp).unwrap();
    let author = {
        let esp = esp.clone();
        move || std::fs::write(&esp, BLANK_PLUGIN).unwrap()
    };
    let r = hooked(
        &fx.opts(CAP3),
        Fault::Pause(Step::BeforeStale(0), Box::new(author)),
    )
    .unwrap();
    assert!(
        !r.removed.contains(&"X1.esp".to_string()),
        "{:?}",
        r.removed
    );
    assert_eq!(std::fs::read(&esp).unwrap(), BLANK_PLUGIN);
    assert!(displaced(&fx.dest).is_empty());
    assert!(!record_files(&fx.record())
        .iter()
        .any(|(f, _, _)| f == "X1.esp"));
}

#[test]
fn a_restored_copy_keeps_its_moved_aside_name() {
    // The moved-aside copy is edited: it goes back to its path, and its name in the run folder stays (no reopen and
    // delete by name after a restore).
    let fx = Fx::new();
    fx.twelve();
    run(&fx.opts(CAP3)).unwrap();
    fx.shrink();
    let dest = fx.dest.clone();
    let edit = move || {
        let d = displaced(&dest);
        std::fs::write(&d[0], b"edited aside").unwrap();
    };
    let kept = match hooked(
        &fx.opts(CAP3),
        Fault::Pause(Step::AfterDisplaceTarget(0), Box::new(edit)),
    ) {
        Err(PackError::PublishStopped {
            path,
            kept_at: Some(k),
            ..
        }) => {
            assert!(path.ends_with(T0));
            k
        }
        other => panic!("want PublishStopped with kept_at, got {other:?}"),
    };
    let t = fx.dest.join(T0);
    assert_eq!(std::fs::read(&t).unwrap(), b"edited aside");
    assert_eq!(std::fs::read(&kept).unwrap(), b"edited aside");
}

#[test]
fn a_file_at_the_move_destination_stops_the_run() {
    // A file appears under the target's own name inside this run's fresh folder: the move must not replace it.
    let fx = Fx::new();
    fx.twelve();
    run(&fx.opts(CAP3)).unwrap();
    let old = fx.read(T0);
    fx.shrink();
    let planted = fx.sdc().join("displaced").join("1-a1").join(T0);
    let plant = {
        let planted = planted.clone();
        move || std::fs::write(&planted, b"planted").unwrap()
    };
    let r = pack_with_hooks(
        &fx.opts(CAP3),
        &|| false,
        &mut |_| {},
        TestHooks {
            fault: Fault::Pause(Step::BeforeTarget(0), Box::new(plant)),
            run_id: Some("1-a1".into()),
            ..TestHooks::default()
        },
    );
    match r {
        Err(PackError::PublishStopped { path, kept_at, .. }) => {
            assert!(path.ends_with(T0));
            assert_eq!(kept_at, None, "the target was not moved");
        }
        other => panic!("want PublishStopped, got {other:?}"),
    }
    assert_eq!(std::fs::read(&planted).unwrap(), b"planted");
    assert_eq!(fx.read(T0), old);
}

#[test]
fn a_copy_planted_after_the_move_drops_the_path_from_the_record() {
    // Pack moves archive A aside to install B; a copy of A appears at the target before the install.
    let fx = Fx::new();
    fx.twelve();
    run(&fx.opts(CAP3)).unwrap();
    let a = fx.read(T0);
    fx.shrink();
    let t = fx.dest.join(T0);
    let plant = {
        let (t, a) = (t.clone(), a.clone());
        move || std::fs::write(&t, &a).unwrap()
    };
    match hooked(
        &fx.opts(CAP3),
        Fault::Pause(Step::AfterDisplaceTarget(0), Box::new(plant)),
    ) {
        Err(PackError::PublishStopped {
            path,
            kept_at: Some(_),
            ..
        }) => assert_eq!(path, t),
        other => panic!("want PublishStopped with kept_at, got {other:?}"),
    }
    // Neither A nor B is accepted for that path any more.
    assert!(
        !record_files(&fx.record()).iter().any(|(f, _, _)| f == T0),
        "{}",
        fx.record()
    );
    // So a retry never takes the planted copy for Pack's.
    match run(&fx.opts(CAP3)) {
        Err(PackError::Foreign(p)) => assert_eq!(p, t),
        other => panic!("want Foreign, got {other:?}"),
    }
    assert_eq!(fx.read(T0), a);
}

#[test]
fn a_copy_planted_before_the_restore_drops_the_path_from_the_record() {
    // The author's edit of A is in the file Pack moved aside (so the check fails and Pack puts it back), and the
    // author's saved copy of A is planted at the free target first: the restore meets it.
    let fx = Fx::new();
    fx.twelve();
    run(&fx.opts(CAP3)).unwrap();
    let a = fx.read(T0);
    fx.shrink();
    let t = fx.dest.join(T0);
    let act = {
        let (dest, t, a) = (fx.dest.clone(), t.clone(), a.clone());
        move || {
            let d = displaced(&dest);
            assert_eq!(d.len(), 1, "{d:?}");
            std::fs::write(&d[0], b"edited by the author").unwrap();
            std::fs::write(&t, &a).unwrap();
        }
    };
    let k = match hooked(
        &fx.opts(CAP3),
        Fault::Pause(Step::AfterDisplaceTarget(0), Box::new(act)),
    ) {
        Err(PackError::PublishStopped {
            path,
            kept_at: Some(k),
            ..
        }) => {
            assert_eq!(path, t);
            k
        }
        other => panic!("want PublishStopped with kept_at, got {other:?}"),
    };
    assert!(
        !record_files(&fx.record()).iter().any(|(f, _, _)| f == T0),
        "{}",
        fx.record()
    );
    match run(&fx.opts(CAP3)) {
        Err(PackError::Foreign(p)) => assert_eq!(p, t),
        other => panic!("want Foreign, got {other:?}"),
    }
    assert_eq!(fx.read(T0), a, "the planted copy");
    assert_eq!(
        std::fs::read(&k).unwrap(),
        b"edited by the author",
        "the moved-aside copy"
    );
}

#[test]
#[cfg(windows)]
fn a_stop_says_whether_the_moved_file_went_back() {
    // The moved-aside copy is edited (its path stays free), another file takes its path, or another program holds it
    // with no sharing: the message names the moved-aside copy and says it is back only when it is.
    for case in ["edited", "path taken", "held"] {
        let fx = Fx::new();
        fx.twelve();
        run(&fx.opts(CAP3)).unwrap();
        fx.shrink();
        let t = fx.dest.join(T0);
        let held = Arc::new(Mutex::new(None));
        let (dest, t2, h) = (fx.dest.clone(), t.clone(), held.clone());
        let act = move || {
            let d = displaced(&dest);
            match case {
                "edited" => std::fs::write(&d[0], b"edited aside").unwrap(),
                "path taken" => std::fs::write(&t2, b"new at T").unwrap(),
                _ => *h.lock().unwrap() = Some(hold(&d[0], 0)),
            }
        };
        let r = hooked(
            &fx.opts(CAP3),
            Fault::Pause(Step::AfterDisplaceTarget(0), Box::new(act)),
        );
        drop(held.lock().unwrap().take());
        let (msg, k) = match &r {
            Err(
                e @ PackError::PublishStopped {
                    kept_at: Some(k), ..
                },
            ) => (e.to_string(), k.clone()),
            other => panic!("{case}: want PublishStopped with kept_at, got {other:?}"),
        };
        assert!(msg.contains(&k.display().to_string()), "{case}: {msg}");
        let back = format!("Pack also put it back at {}", t.display());
        let not_back = format!("It was not put back at {}", t.display());
        // Back at its path only when the path holds the moved file (the planted file is not it).
        let is_back = case != "path taken" && t.exists();
        if is_back {
            assert!(
                msg.contains(&back) && !msg.contains(&not_back),
                "{case}: {msg}"
            );
        } else {
            assert!(
                msg.contains(&not_back) && !msg.contains(&back),
                "{case}: {msg}"
            );
        }
        if case == "path taken" {
            assert_eq!(std::fs::read(&t).unwrap(), b"new at T", "{case}");
        }
    }
}

#[test]
fn staging_belongs_to_its_whole_run_id() {
    // A valid marker for `1-abc`; staging of `1-abc-1`, which has no marker, and of `1-abc` itself; beside them, names
    // under `1-abc` that Pack never makes (a 6-character alphanumeric random part, nothing else).
    let fx = Fx::new();
    fx.add(r"textures\a\b.dds", &noise(1000, 1));
    let sdc = fx.sdc();
    let tmp = sdc.join("tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(sdc.join("run-1-abc"), "Tessalith Pack run 1-abc\n").unwrap();
    let other = tmp.join(".sdc-pack-1-abc-1.x7Yq2z.tmp");
    let own = tmp.join(".sdc-pack-1-abc.x7Yq2z.tmp");
    std::fs::write(&other, b"run 1-abc-1").unwrap();
    std::fs::write(&own, b"run 1-abc").unwrap();
    let foreign = [
        ".sdc-pack-1-abc.x7Yq2z.backup.tmp",
        ".sdc-pack-1-abc.x7Yq2.tmp",
        ".sdc-pack-1-abc.x7Yq2z9.tmp",
        ".sdc-pack-1-abc.x7Yq2-.tmp",
    ]
    .map(|n| tmp.join(n));
    for p in &foreign {
        std::fs::write(p, b"author's").unwrap();
    }
    run(&fx.opts(CAP3)).unwrap();
    assert_eq!(
        std::fs::read(&other).unwrap(),
        b"run 1-abc-1",
        "staging of a run with no marker stays"
    );
    for p in &foreign {
        assert_eq!(
            std::fs::read(p).ok().as_deref(),
            Some(&b"author's"[..]),
            "a name Pack never makes stays: {}",
            p.display()
        );
    }
    assert!(!own.exists(), "the marked run's staging goes");
    assert!(!sdc.join("run-1-abc").exists(), "and then its marker");
}

#[test]
#[cfg(windows)]
fn a_symlink_at_a_target_is_kept_with_what_it_points_to() {
    // T is a file symlink to a byte-identical archive outside the destination.
    let fx = Fx::new();
    fx.add(r"textures\a\b.dds", &noise(1000, 1));
    run(&fx.opts(CAP3)).unwrap();
    let t = fx.dest.join(T0);
    let outside = fx.root.join("outside.bsa");
    std::fs::copy(&t, &outside).unwrap();
    std::fs::remove_file(&t).unwrap();
    if let Err(e) = std::os::windows::fs::symlink_file(&outside, &t) {
        // Only the missing symlink privilege (ERROR_PRIVILEGE_NOT_HELD) skips; any other failure is the fixture's.
        assert_eq!(e.raw_os_error(), Some(1314), "making the symlink: {e}");
        eprintln!("skipped: this system refused to make a file symlink ({e})");
        return;
    }
    let bytes = std::fs::read(&outside).unwrap();
    fx.add(r"textures\a\b.dds", &noise(1000, 2));
    let kept_at = match run(&fx.opts(CAP3)) {
        Err(PackError::PublishStopped { path, kept_at, .. }) => {
            assert_eq!(path, t);
            kept_at
        }
        other => panic!("want PublishStopped, got {other:?}"),
    };
    assert_eq!(std::fs::read(&outside).unwrap(), bytes, "the referent");
    let link_at = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink());
    let k = kept_at.expect("the moved link is named");
    assert!(link_at(&k) || link_at(&t), "the link survives");
}

#[test]
fn only_pack_run_markers_are_cleaned() {
    let fx = Fx::new();
    fx.add(r"textures\a\b.dds", &noise(1000, 1));
    let sdc = fx.sdc();
    std::fs::create_dir_all(sdc.join("tmp")).unwrap();
    std::fs::write(sdc.join("run-notes"), b"my notes").unwrap();
    // A well-formed name with contents Pack never writes, and staging under its id.
    std::fs::write(sdc.join("run-1-abc"), b"not a marker").unwrap();
    let staged = sdc.join("tmp").join(".sdc-pack-1-abc.x7Yq2z.tmp");
    std::fs::write(&staged, b"keep").unwrap();
    run(&fx.opts(CAP3)).unwrap();
    assert_eq!(std::fs::read(sdc.join("run-notes")).unwrap(), b"my notes");
    assert_eq!(
        std::fs::read(sdc.join("run-1-abc")).unwrap(),
        b"not a marker"
    );
    assert_eq!(std::fs::read(&staged).unwrap(), b"keep");
}

#[test]
#[cfg(windows)]
fn a_run_keeps_its_marker_while_its_staging_survives() {
    // Cancel after the first archive is staged, while another program holds every staged file without delete
    // sharing: the files cannot go, so the marker stays and the next run removes them.
    let fx = Fx::new();
    fx.twelve();
    let calls = AtomicUsize::new(0);
    let held = Mutex::new(Vec::new());
    let tmp = fx.sdc().join("tmp");
    let r = pack(
        &fx.opts(CAP3),
        &|| calls.load(Ordering::SeqCst) >= 6,
        &mut |_| {
            if calls.fetch_add(1, Ordering::SeqCst) + 1 == 6 {
                let mut h = held.lock().unwrap();
                for p in files_in(&tmp) {
                    h.push(hold(&p, 3));
                }
            }
        },
    );
    assert!(matches!(r, Err(PackError::Cancelled)), "{r:?}");
    let left = temps(&fx.dest);
    assert!(!left.is_empty(), "held staging stays");
    let markers = || {
        files_in(&fx.sdc())
            .into_iter()
            .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("run-"))
            .count()
    };
    assert_eq!(markers(), 1, "the marker stays while its staging does");
    held.lock().unwrap().clear();
    run(&fx.opts(CAP3)).unwrap();
    assert!(temps(&fx.dest).is_empty(), "the next run removed it");
    assert_eq!(markers(), 0);
}

#[test]
fn publish_errors_state_each_fact() {
    let e = PackError::PublishFailed {
        path: PathBuf::from(r"D:\out\X - Textures.bsa"),
        kept_at: Some(PathBuf::from(r"D:\out\_sdc\displaced\1-a\X - Textures.bsa")),
        written: vec![
            (T0.into(), Op::Replaced),
            ("X1 - Textures.bsa".into(), Op::Installed),
            ("X1.esp".into(), Op::Removed),
        ],
        source: std::io::Error::other("access denied"),
    }
    .to_string();
    assert!(!e.contains("left as found"), "{e}");
    assert!(
        e.contains(&format!(r#"Already replaced: ["{T0}"]."#)),
        "{e}"
    );
    assert!(
        e.contains(r#"Already installed: ["X1 - Textures.bsa"]."#),
        "{e}"
    );
    assert!(e.contains(r#"Already removed: ["X1.esp"]."#), "{e}");
    assert!(!e.contains("Already written"), "{e}");
    assert!(e.contains(r"_sdc\displaced\1-a\X - Textures.bsa"), "{e}");
    for restored in [false, true] {
        let s = PackError::PublishStopped {
            path: PathBuf::from(r"D:\out\X.esp"),
            kept_at: Some(PathBuf::from(r"D:\out\_sdc\displaced\1-a\X.esp")),
            restored,
            not_back: None,
            written: vec![],
        }
        .to_string();
        assert!(
            s.contains("did not replace") && s.contains(r"displaced\1-a\X.esp"),
            "{s}"
        );
        let claim = s.contains(r"Pack also put it back at D:\out\X.esp");
        assert_eq!(claim, restored, "{s}");
        assert_eq!(s.contains("was not put back"), !restored, "{s}");
        assert!(
            s.contains("Nothing was replaced, installed or removed yet."),
            "{s}"
        );
    }
}

#[test]
#[cfg(windows)]
fn a_verbatim_destination_inside_the_textures_is_refused() {
    // `x.` (a trailing dot) only exists in the verbatim form, which canonicalising keeps.
    let fx = Fx::new();
    fx.twelve();
    let abs = std::path::absolute(fx.input.join("textures")).unwrap();
    let mut verbatim = std::ffi::OsString::from(r"\\?\");
    verbatim.push(abs.as_os_str());
    verbatim.push(r"\x.");
    let dest = PathBuf::from(verbatim);
    std::fs::create_dir(&dest).unwrap();
    match run(&opts_for(&fx.input, &dest, CAP3)) {
        Err(PackError::Usage(m)) => assert!(m.contains("inside the textures"), "{m}"),
        other => panic!("want Usage, got {other:?}"),
    }
    assert!(files_in(&dest).is_empty(), "nothing written into it");
}

#[test]
fn a_recorded_spelling_of_a_file_is_kept() {
    // The record names the archive `x - textures.bsa` under the pack name `X`.
    let fx = Fx::new();
    fx.add(r"textures\a\b.dds", &noise(1000, 1));
    run(&fx.opts(CAP3)).unwrap();
    let lower = "x - textures.bsa";
    std::fs::rename(fx.dest.join(T0), fx.dest.join("tmp-name")).unwrap();
    std::fs::rename(fx.dest.join("tmp-name"), fx.dest.join(lower)).unwrap();
    let text = std::fs::read_to_string(fx.record_path()).unwrap();
    std::fs::write(fx.record_path(), text.replace(T0, lower)).unwrap();
    fx.add(r"textures\a\b.dds", &noise(1000, 2));
    let r = run(&fx.opts(CAP3)).unwrap();
    assert_eq!(root_names(&fx.dest), [lower]);
    assert_eq!(r.archives[0].file_name, lower);
    assert_eq!(record_files(&fx.record()), [(lower.to_string(), 1, false)]);
}

const STEPS: [Step; 10] = [
    Step::AfterWalk,
    Step::A,
    Step::BeforeTarget(0),
    Step::AfterDisplaceTarget(0),
    Step::AfterInstallTarget(0),
    Step::AfterTarget(0),
    Step::BeforeStale(0),
    Step::AfterDisplaceStale(0),
    Step::AfterStale(0),
    Step::D,
];

/// Run by `crash` in a child process: packs `PACK_CRASH_DIR\Mod` into `PACK_CRASH_DIR\out` (cap `CAP3`) and aborts
/// at `PACK_CRASH_STEP`.
#[test]
#[ignore = "child process of the crash tests; needs PACK_CRASH_DIR and PACK_CRASH_STEP"]
fn pack_crash_child() {
    let (Ok(dir), Ok(label)) = (
        std::env::var("PACK_CRASH_DIR"),
        std::env::var("PACK_CRASH_STEP"),
    ) else {
        eprintln!("skipped: PACK_CRASH_DIR and PACK_CRASH_STEP are set only by the crash tests");
        return;
    };
    let step = *STEPS
        .iter()
        .find(|s| format!("{s:?}") == label)
        .unwrap_or_else(|| panic!("unknown step {label}"));
    let dir = PathBuf::from(dir);
    let o = opts_for(&dir.join("Mod"), &dir.join("out"), CAP3);
    let r = hooked(&o, Fault::Abort(step));
    panic!(
        "pack returned instead of aborting at {label}: {:?}",
        r.map(|_| ())
    );
}

/// Whether a process ended by `std::process::abort()`: on Windows its fast-fail status 0xC0000409 (observed for this
/// test binary), elsewhere SIGABRT. A panic ends a test binary with exit code 101 instead.
fn aborted(status: &std::process::ExitStatus) -> bool {
    #[cfg(windows)]
    return status.code() == Some(0xC000_0409_u32 as i32);
    #[cfg(unix)]
    return std::os::unix::process::ExitStatusExt::signal(status) == Some(6);
}

/// Runs `pack_crash_child` for `fx` and `step`; asserts it aborted there.
fn crash(fx: &Fx, step: Step) {
    let label = format!("{step:?}");
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "pack_crash_child", "--ignored", "--nocapture"])
        .args(["--test-threads", "1"])
        .env("PACK_CRASH_DIR", &fx.root)
        .env("PACK_CRASH_STEP", &label)
        .output()
        .unwrap();
    let log = format!(
        "{label}: {:?}\n{}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(aborted(&out.status), "the child did not abort: {log}");
    assert!(
        log.contains("running 1 test"),
        "the filter ran no test: {log}"
    );
    let ack = fx.sdc().join(format!("reached-{label}"));
    assert!(ack.is_file(), "no {}: {log}", ack.display());
    std::fs::remove_file(ack).unwrap();
}

/// A Pack of `fx.twelve()` stopped at `Step::A` (its record names `X1.esp`; nothing is installed), then a peer Pack `Y`
/// with a loader in the same destination, whose record names `Y - Textures.bsa` and `Y.esp`.
fn interrupted_beside_a_peer(fx: &Fx) {
    fx.twelve();
    crash(fx, Step::A);
    assert!(record_files(&fx.record()).contains(&("X1.esp".into(), 1, false)));
    let peer = fx.root.join("Peer");
    std::fs::create_dir_all(peer.join(r"textures\p")).unwrap();
    std::fs::write(peer.join(r"textures\p\p.dds"), noise(1000, 7)).unwrap();
    let mut o = opts_for(&peer, &fx.dest, CAP3);
    o.name = "Y".into();
    o.loader_plugin = true;
    run(&o).unwrap();
    assert_eq!(fx.read("Y.esp"), BLANK_PLUGIN);
}

/// The Pack rerun after `interrupted_beside_a_peer`, with `X1.esp` live as `BLANK_PLUGIN`: the shrunk input leaves it
/// stale, and its bytes match the record.
fn rerun_beside_a_peer(fx: &Fx, identity_as: Vec<(PathBuf, Option<PathBuf>)>) -> PackReport {
    assert_eq!(fx.read("X1.esp"), BLANK_PLUGIN);
    fx.shrink();
    pack_with_hooks(
        &fx.opts(CAP3),
        &|| false,
        &mut |_| {},
        TestHooks {
            identity_as,
            ..TestHooks::default()
        },
    )
    .unwrap()
}

fn assert_loader_kept(fx: &Fx, r: &PackReport) {
    assert_eq!(fx.read("X1.esp"), BLANK_PLUGIN, "the peer's loader stays");
    assert!(!r.removed.iter().any(|n| n == "X1.esp"), "{:?}", r.removed);
    assert!(
        r.warnings.iter().all(|w| !w.contains("X1.esp")),
        "Pack says nothing new: {:?}",
        r.warnings
    );
    assert_eq!(record_files(&fx.record()), [(T0.to_string(), 1, false)]);
}

#[test]
fn a_stale_loader_a_peer_records_under_another_name_is_kept() {
    // The seam stands for a Windows short name: the peer's `Y.esp` opens the one file, which lists as `X1.esp`.
    let fx = Fx::new();
    interrupted_beside_a_peer(&fx);
    std::fs::rename(fx.dest.join("Y.esp"), fx.dest.join("X1.esp")).unwrap();
    let alias = vec![(fx.dest.join("Y.esp"), Some(fx.dest.join("X1.esp")))];
    let r = rerun_beside_a_peer(&fx, alias);
    assert_loader_kept(&fx, &r);
}

#[test]
fn a_stale_loader_hard_linked_to_a_peers_loader_is_kept() {
    let fx = Fx::new();
    interrupted_beside_a_peer(&fx);
    if let Err(e) = std::fs::hard_link(fx.dest.join("Y.esp"), fx.dest.join("X1.esp")) {
        eprintln!("skipped: this volume makes no hard link ({e})");
        return;
    }
    let r = rerun_beside_a_peer(&fx, Vec::new());
    assert_loader_kept(&fx, &r);
    assert_eq!(fx.read("Y.esp"), BLANK_PLUGIN);
}

#[test]
fn a_stale_loader_is_kept_when_a_peer_output_cannot_be_identified() {
    let fx = Fx::new();
    interrupted_beside_a_peer(&fx);
    std::fs::write(fx.dest.join("X1.esp"), BLANK_PLUGIN).unwrap();
    let r = rerun_beside_a_peer(&fx, vec![(fx.dest.join("Y.esp"), None)]);
    assert_loader_kept(&fx, &r);
}

#[test]
fn a_stale_loader_is_kept_when_its_own_lookup_fails() {
    let fx = Fx::new();
    interrupted_beside_a_peer(&fx);
    std::fs::write(fx.dest.join("X1.esp"), BLANK_PLUGIN).unwrap();
    let r = rerun_beside_a_peer(&fx, vec![(fx.dest.join("X1.esp"), None)]);
    assert_loader_kept(&fx, &r);
}

#[test]
fn a_stale_loader_beside_a_peers_own_loader_is_removed() {
    // Two live files with two identities, and a peer output that is gone: neither keeps the stale loader.
    let fx = Fx::new();
    interrupted_beside_a_peer(&fx);
    std::fs::remove_file(fx.dest.join("Y - Textures.bsa")).unwrap();
    std::fs::write(fx.dest.join("X1.esp"), BLANK_PLUGIN).unwrap();
    let r = rerun_beside_a_peer(&fx, Vec::new());
    assert!(!fx.dest.join("X1.esp").exists());
    assert!(r.removed.iter().any(|n| n == "X1.esp"), "{:?}", r.removed);
    assert_eq!(fx.read("Y.esp"), BLANK_PLUGIN);
    assert_eq!(record_files(&fx.record()), [(T0.to_string(), 1, false)]);
}

/// What a clean pack of `fx`'s current input writes for slot 0.
fn reference_slot0(fx: &Fx) -> Vec<u8> {
    let mut o = fx.opts(CAP3);
    o.dest = fx.root.join("reference");
    let _ = std::fs::remove_dir_all(&o.dest);
    run(&o).unwrap();
    std::fs::read(o.dest.join(T0)).unwrap()
}

#[test]
fn publish_killed_at_each_step_then_rerun() {
    for step in &STEPS[1..] {
        let step = *step;
        let fx = Fx::new();
        fx.twelve();
        run(&fx.opts(CAP3)).unwrap();
        let old = fx.read(T0);
        fx.shrink();
        let new = reference_slot0(&fx);
        assert_ne!(old, new);
        crash(&fx, step);

        let here = |n: &str| fx.dest.join(n).exists();
        let aside_paths = displaced(&fx.dest);
        let aside: Vec<Vec<u8>> = aside_paths
            .iter()
            .map(|p| std::fs::read(p).unwrap())
            .collect();
        let ctx = format!("{step:?}");
        // A moved-aside file keeps its name, inside this run's own folder in `displaced\`.
        for p in &aside_paths {
            let run_dir = p.parent().unwrap();
            assert_eq!(
                run_dir.parent().unwrap(),
                fx.sdc().join("displaced"),
                "{ctx}"
            );
            let want = if matches!(step, Step::AfterDisplaceStale(_)) {
                "X1.esp"
            } else {
                T0
            };
            assert_eq!(p.file_name().unwrap(), want, "{ctx}");
        }
        let rec = fx.record();
        match step {
            Step::A | Step::BeforeTarget(_) => {
                assert_eq!(fx.read(T0), old, "{ctx}");
                assert!(aside.is_empty(), "{ctx}");
                // The staged archive outlived the killed process (no destructor ran).
                assert!(!temps(&fx.dest).is_empty(), "{ctx}: staged files");
                assert_eq!(accepted(&rec, T0).len(), 2, "{ctx}: old and new");
                assert!(
                    record_files(&rec).iter().all(|(f, _, p)| *p == (f != T0)),
                    "{ctx}: stale files pending removal: {rec}"
                );
            }
            Step::AfterDisplaceTarget(_) => {
                assert!(!here(T0), "{ctx}");
                assert_eq!(aside, std::slice::from_ref(&old), "{ctx}");
            }
            Step::AfterInstallTarget(_) => {
                assert_eq!(fx.read(T0), new, "{ctx}");
                assert_eq!(aside, std::slice::from_ref(&old), "{ctx}");
            }
            Step::AfterTarget(_) | Step::BeforeStale(_) => {
                assert_eq!(fx.read(T0), new, "{ctx}");
                assert!(aside.is_empty(), "{ctx}");
                assert!(here("X1.esp") && here("X.bsa"), "{ctx}");
            }
            Step::AfterDisplaceStale(_) => {
                assert!(!here("X1.esp"), "{ctx}");
                assert_eq!(aside, [BLANK_PLUGIN.to_vec()], "{ctx}");
                assert!(here("X.bsa"), "{ctx}");
            }
            Step::AfterStale(_) => {
                assert!(!here("X1.esp") && here("X.bsa"), "{ctx}");
                assert!(aside.is_empty(), "{ctx}");
            }
            Step::D => {
                assert_eq!(root_names(&fx.dest), [T0], "{ctx}");
                assert_eq!(record_files(&rec), [(T0.to_string(), 1, false)], "{ctx}");
            }
            Step::AfterWalk => unreachable!(),
        }

        let r = run(&fx.opts(CAP3)).unwrap_or_else(|e| panic!("{ctx}: rerun: {e}"));
        assert_eq!(fx.read(T0), new, "{ctx}");
        assert_eq!(root_names(&fx.dest), [T0], "{ctx}");
        assert!(temps(&fx.dest).is_empty(), "{ctx}");
        assert_eq!(
            record_files(&fx.record()),
            [(T0.to_string(), 1, false)],
            "{ctx}"
        );
        let left = displaced(&fx.dest);
        assert_eq!(left, aside_paths, "{ctx}");
        for p in &left {
            assert!(
                names_kept_copy(&r.warnings, p),
                "{ctx}: {} not in {:?}",
                p.display(),
                r.warnings
            );
        }
    }
}

#[test]
fn retry_from_a_provisional_record() {
    let fx = Fx::new();
    fx.twelve();
    run(&fx.opts(CAP3)).unwrap();
    let a = fx.read(T0);
    fx.shrink();
    let b = reference_slot0(&fx);
    crash(&fx, Step::AfterTarget(0));
    assert_eq!(fx.read(T0), b);
    let rec = fx.record();
    assert_eq!(
        names(
            &accepted(&rec, T0)
                .iter()
                .map(|t| t.0.as_str())
                .collect::<Vec<_>>()
        ),
        names(&[&sha(&a), &sha(&b)])
    );

    fx.add(r"textures\l\01.dds", &noise(102_400, 101));
    let c = reference_slot0(&fx);
    crash(&fx, Step::A);
    let rec = fx.record();
    assert_eq!(
        names(
            &accepted(&rec, T0)
                .iter()
                .map(|t| t.0.as_str())
                .collect::<Vec<_>>()
        ),
        names(&[&sha(&b), &sha(&c)]),
        "the tuple on disk plus the new one, never three"
    );
    assert!(record_files(&rec)
        .iter()
        .all(|(_, n, _)| (1..=2).contains(n)));

    run(&fx.opts(CAP3)).unwrap();
    assert_eq!(fx.read(T0), c);
    assert_eq!(accepted(&fx.record(), T0), [(sha(&c), c.len() as u64)]);

    // An unchanged re-pack: old tuple == new tuple, so the provisional record holds one.
    let seen = Arc::new(Mutex::new(None));
    let path = fx.record_path();
    let probe = {
        let seen = seen.clone();
        move || {
            let v: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            *seen.lock().unwrap() = Some(accepted(&v, T0).len());
        }
    };
    hooked(&fx.opts(CAP3), Fault::Pause(Step::A, Box::new(probe))).unwrap();
    assert_eq!(*seen.lock().unwrap(), Some(1));
    assert_eq!(fx.read(T0), c);
}

#[test]
fn grown_last_input_keeps_previous_pack() {
    let fx = Fx::new();
    fx.add(r"textures\a\b.dds", &noise(1024, 1));
    run(&fx.opts(CAP3)).unwrap();
    let before = listing(&fx.dest);
    let rec = std::fs::read(fx.record_path()).unwrap();
    let file = fx.input.join(r"textures\a\b.dds");
    let grow = move || {
        let mut b = std::fs::read(&file).unwrap();
        b.extend(noise(8192, 2));
        std::fs::write(&file, b).unwrap();
    };
    let r = pack_with_hooks(
        &fx.opts(CAP3),
        &|| false,
        &mut |_| {},
        TestHooks {
            fault: Fault::Pause(Step::AfterWalk, Box::new(grow)),
            max_entry: Some(4096),
            ..TestHooks::default()
        },
    );
    match r {
        Err(PackError::NothingToPack { loose, .. }) => assert_eq!(
            loose,
            [Loose {
                rel: PathBuf::from(r"textures\a\b.dds"),
                reason: LooseReason::OverReaderLimit
            }]
        ),
        other => panic!("want NothingToPack, got {other:?}"),
    }
    assert_eq!(listing(&fx.dest), before);
    assert_eq!(std::fs::read(fx.record_path()).unwrap(), rec);
    assert!(temps(&fx.dest).is_empty());
}

#[test]
fn name_case_keeps_recorded_spelling() {
    let fx = Fx::new();
    fx.add(r"textures\a\b.dds", &noise(1000, 1));
    run(&fx.opts(CAP3)).unwrap();
    fx.add(r"textures\a\b.dds", &noise(1000, 2));
    let mut o = fx.opts(CAP3);
    o.name = "x".into();
    let r = run(&o).unwrap();
    assert_eq!(root_names(&fx.dest), [T0]);
    assert_eq!(r.archives[0].file_name, T0);
    let rec = fx.record();
    assert_eq!(rec["name"], "X");
    assert_eq!(record_files(&rec), [(T0.to_string(), 1, false)]);
    assert_eq!(
        files_in(&fx.sdc())
            .iter()
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .count(),
        1
    );
}

/// Each stored entry of the archive at `path`, by name: its declared decoded length and its LZ4 frame as stored (after
/// the embedded name and the length word).
fn stored_frames(path: &Path) -> BTreeMap<String, (u32, Vec<u8>)> {
    let bsa = Bsa::open(path).unwrap();
    let raw = std::fs::read(path).unwrap();
    bsa.entries
        .iter()
        .map(|e| {
            assert!(e.compressed, "{}", e.norm);
            let rec = &raw[e.offset as usize..(e.offset + e.size) as usize];
            let p = 1 + rec[0] as usize;
            let orig = u32::from_le_bytes(rec[p..p + 4].try_into().unwrap());
            (e.norm.clone(), (orig, rec[p + 4..].to_vec()))
        })
        .collect()
}

/// The frame descriptor's FLG byte has the block-independence bit (0x20).
fn independent(frame: &[u8]) -> bool {
    assert_eq!(frame[0..4], [0x04, 0x22, 0x4D, 0x18], "LZ4 frame magic");
    frame[4] & 0x20 != 0
}

/// `n` bytes that compress far below their length: a 1000-byte noise run repeated.
fn compressible(n: usize, seed: u64) -> Vec<u8> {
    noise(1000, seed).into_iter().cycle().take(n).collect()
}

#[test]
fn large_entries_use_independent_blocks() {
    // 300 KiB is over the 256 KiB line; 100 KiB is under it and over one 64 KiB block, so its frame is linked.
    let fx = Fx::new();
    let big = noise(300 * 1024, 1);
    let small = noise(100 * 1024, 2);
    fx.add(r"textures\a\big.dds", &big);
    fx.add(r"textures\a\small.dds", &small);
    run(&fx.opts(DEFAULT_MAX_SIZE)).unwrap();
    let frames = stored_frames(&fx.dest.join(T0));
    let (orig, f) = &frames["textures/a/big.dds"];
    assert_eq!(*orig as usize, big.len());
    assert!(independent(f), "FLG {:#04x}", f[4]);
    assert_eq!(f[5], 0x40, "64 KiB blocks");
    let (_, f) = &frames["textures/a/small.dds"];
    assert!(!independent(f), "FLG {:#04x}", f[4]);
    assert_eq!(f[5], 0x40);
    assert_eq!(contents(&fx.dest.join(T0)), input_files(&fx));
}

#[test]
fn the_independent_line_is_the_decoded_length() {
    // Exactly 256 KiB keeps the existing compressor, byte for byte; one byte more is independent, though it stores in
    // far less than 256 KiB.
    let fx = Fx::new();
    let at = compressible(262_144, 3);
    let over = compressible(262_145, 4);
    fx.add(r"textures\a\at.dds", &at);
    fx.add(r"textures\a\over.dds", &over);
    run(&fx.opts(DEFAULT_MAX_SIZE)).unwrap();
    let frames = stored_frames(&fx.dest.join(T0));
    let (_, f) = &frames["textures/a/at.dds"];
    let mut want = Vec::new();
    lz4f::compress_frame(&at, &mut want).unwrap();
    assert_eq!(f, &want, "the 262 144-byte entry is compress_frame's frame");
    assert!(!independent(f), "FLG {:#04x}", f[4]);
    let (orig, f) = &frames["textures/a/over.dds"];
    assert_eq!(*orig, 262_145);
    assert!(f.len() < 64 * 1024, "stored {} bytes", f.len());
    assert!(independent(f), "FLG {:#04x}", f[4]);
    assert_eq!(f[5], 0x40);
    assert_eq!(contents(&fx.dest.join(T0)), input_files(&fx));
}

#[test]
fn the_independent_line_uses_the_length_read() {
    // Found at exactly 256 KiB, grown by one byte after the walk: the entry is what was read, so it is independent.
    let fx = Fx::new();
    let found = compressible(262_144, 5);
    fx.add(r"textures\a\grown.dds", &found);
    let file = fx.input.join(r"textures\a\grown.dds");
    let grow = move || {
        let mut b = std::fs::read(&file).unwrap();
        b.push(0x5A);
        std::fs::write(&file, b).unwrap();
    };
    hooked(
        &fx.opts(DEFAULT_MAX_SIZE),
        Fault::Pause(Step::AfterWalk, Box::new(grow)),
    )
    .unwrap();
    let frames = stored_frames(&fx.dest.join(T0));
    let (orig, f) = &frames["textures/a/grown.dds"];
    assert_eq!(*orig, 262_145);
    assert_eq!(f[4], 0x60, "FLG {:#04x}", f[4]);
    assert_eq!(f[5], 0x40);
    let mut want = found;
    want.push(0x5A);
    assert_eq!(contents(&fx.dest.join(T0))["textures/a/grown.dds"], want);
}

/// Each archive of a run with `o`, in slot order: (file name, length, SHA-256), checked against the report; the
/// destination's top-level `.bsa` files are exactly the reported ones, so an archive the report leaves out is caught.
fn archive_pins(o: &PackOptions) -> Vec<(String, u64, String)> {
    let r = run(o).unwrap();
    let mut on_disk: Vec<String> = root_names(&o.dest)
        .into_iter()
        .filter(|n| n.to_ascii_lowercase().ends_with(".bsa"))
        .collect();
    on_disk.sort();
    let mut reported: Vec<String> = r.archives.iter().map(|a| a.file_name.clone()).collect();
    reported.sort();
    assert_eq!(on_disk, reported, "the .bsa files in the destination");
    r.archives
        .iter()
        .map(|a| {
            let b = std::fs::read(o.dest.join(&a.file_name)).unwrap();
            assert_eq!(b.len() as u64, a.bytes, "{}", a.file_name);
            (a.file_name.clone(), a.bytes, sha(&b))
        })
        .collect()
}

fn pins(want: &[(&str, u64, &str)]) -> Vec<(String, u64, String)> {
    want.iter()
        .map(|(n, l, h)| (n.to_string(), *l, h.to_string()))
        .collect()
}

#[test]
fn pack_bytes_are_pinned() {
    // Taken from Pack at 6c56b0cc, before the writer learned other layouts: the bytes must never change.
    let fx = Fx::new();
    fx.twelve();
    assert_eq!(
        archive_pins(&fx.opts(CAP3)),
        pins(&[
            (
                T0,
                409928,
                "a5ab90bc27fc589f65665c7fb915d13453cbd0edeeb9d1041255992d113acf9f"
            ),
            (
                "X.bsa",
                409928,
                "d0b47ed7a513669f4bdc3c5f77f0bbffeb59a1fc120914735d7c1ec765284fad"
            ),
            (
                "X1 - Textures.bsa",
                409928,
                "6f6b1611aa8820b90098b43b4ee69e5d9ff862173e94c92af926d021dced9841"
            ),
        ])
    );
}

#[test]
fn pack_bytes_are_pinned_for_mixed_sizes() {
    // Four folders whose hash order differs from their name order; both sides of the 256 KiB independent-block line,
    // one byte, one file of several blocks, and two that do not compress.
    let fx = Fx::new();
    let files: [(&str, Vec<u8>); 6] = [
        (r"textures\actors\dog\a.dds", compressible(1, 11)),
        (r"textures\armor\iron\b.dds", compressible(262_144, 12)),
        (r"textures\armor\iron\e.dds", noise(30_000, 13)),
        (r"textures\clutter\c.dds", compressible(262_145, 14)),
        (r"textures\landscape\d.dds", compressible(600_000, 15)),
        (r"textures\landscape\f.dds", noise(40_000, 16)),
    ];
    for (rel, b) in &files {
        fx.add(rel, b);
    }
    let folders = [
        r"textures\actors\dog",
        r"textures\armor\iron",
        r"textures\clutter",
        r"textures\landscape",
    ];
    let mut by_hash = folders;
    by_hash.sort_by_key(|f| vfs::bsa_hash::folder_hash(f.as_bytes()));
    assert_ne!(by_hash, folders, "hash order must differ from name order");

    let mut one = fx.opts(DEFAULT_MAX_SIZE);
    one.dest = fx.root.join("one");
    assert_eq!(
        archive_pins(&one),
        pins(&[(
            T0,
            90246,
            "1e23f0b296b58c329aadcee93ec47d3e248baa155fb79cf061c450bbed714ee5"
        )])
    );
    let mut three = fx.opts(DEFAULT_MAX_SIZE);
    three.dest = fx.root.join("three");
    three.max_size = 45_000;
    assert_eq!(
        archive_pins(&three),
        pins(&[
            (
                T0,
                37591,
                "12acbb5fdf1cd1df3055cd805eb4d23d7c16e9e85245b07381e55cfa37ea01fa"
            ),
            (
                "X.bsa",
                12625,
                "fbbeedd1c36089b879308d2930c9a10d21dbe97a81731af99aec614b8ffffe4c"
            ),
            (
                "X1 - Textures.bsa",
                40146,
                "5c337b6b5c5068397d16bc44443460e5651dee6dac064e632799256cacf74080"
            ),
        ])
    );
}

#[test]
#[ignore = "needs SDC_RDO_RESEARCH (the RDO study's Q1 textures and ba2_q1.csv)"]
fn q1_frames_have_packs_layout() {
    let Ok(root) = std::env::var("SDC_RDO_RESEARCH") else {
        eprintln!("skipped: SDC_RDO_RESEARCH is not set");
        return;
    };
    let root = PathBuf::from(root);
    let src = root.join(r"work\q1\data\textures\rdotest");
    let csv = root.join(r"data\probe\ba2_q1.csv");
    if !src.is_dir() || !csv.is_file() {
        eprintln!("skipped: {} or {} is missing", src.display(), csv.display());
        return;
    }
    let fx = Fx::new();
    for e in std::fs::read_dir(&src).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dds")) {
            let rel = format!(
                r"textures\rdotest\{}",
                p.file_name().unwrap().to_string_lossy()
            );
            fx.add(&rel, &std::fs::read(&p).unwrap());
        }
    }
    run(&fx.opts(DEFAULT_MAX_SIZE)).unwrap();
    let text = std::fs::read_to_string(&csv).unwrap();
    let mut lines = text.lines();
    let head: Vec<&str> = lines.next().unwrap().split(',').collect();
    let col = |n: &str| head.iter().position(|h| *h == n).unwrap();
    let ci = col("entry");
    let mut want: std::collections::BTreeSet<String> = lines
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.split(',').nth(ci).unwrap().replace('\\', "/"))
        .collect();
    assert_eq!(want.len(), 12);
    let archive = fx.dest.join(T0);
    let bsa = Bsa::open(&archive).unwrap();
    let frames = stored_frames(&archive);
    let inputs = input_files(&fx);
    // Frame layout only: equal frame sizes with ba2 are not required (Note PO).
    for e in &bsa.entries {
        assert!(
            want.remove(&e.norm),
            "{} not in the csv, or seen twice",
            e.norm
        );
        let (orig, f) = &frames[&e.norm];
        let source = &inputs[&e.norm];
        assert_eq!(*orig as usize, source.len(), "{}", e.norm);
        // Every Q1 texture is over 256 KiB, so each frame has independent 64 KiB blocks.
        assert!(source.len() > 262_144, "{}", e.norm);
        assert_eq!(f[4..6], [0x60, 0x40], "{}: FLG and BD", e.norm);
        assert_eq!(f[f.len() - 4..], [0, 0, 0, 0], "{}: end mark", e.norm);
        assert_eq!(&bsa.read(e).unwrap(), source, "{}", e.norm);
    }
    assert!(want.is_empty(), "csv rows with no entry: {want:?}");
    assert_eq!(bsa.entries.len(), 12);
    eprintln!("12 independent descriptors and byte-exact round trips");
}

/// Literal runs and 19- to 40-byte copies of earlier bytes: liblz4 level 9 and level 10 with favorDecSpeed store
/// these differently.
fn copies(n: usize, seed: u64) -> Vec<u8> {
    let mut v = noise(512, seed);
    let mut s = seed | 1;
    let mut next = |m: u64| {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 11) % m
    };
    while v.len() < n {
        for _ in 0..1 + next(8) {
            v.push(next(256) as u8);
        }
        let len = 19 + next(22) as usize;
        let from = next((v.len() - len) as u64) as usize;
        for i in 0..len {
            v.push(v[from + i]);
        }
    }
    v.truncate(n);
    v
}

/// `X - Textures.bsa` as Pack 3.6.0 (liblz4 level 9) wrote it for `textures\a\a.dds` = `copies(3000, 21)`.
const PACK_3_6_ARCHIVE: &str = "\
    4253410069000000240000000701000001000000010000000b0000000600000002000000615c0a74ec22fe2601000000\
    0000000042000000000000000b74657874757265735c6100e1800161c5a9db8dba0400005e000000612e646473001074\
    657874757265735c615c612e646473b80b000004224d1860408296040000fffff7a25b066ab4bca16995ff1ab7f6cfa5\
    e12a8f6ddd5429a406b4de39233f93b0dd0980cca80b88257d493b2e6a908d6ca47f95e32cef311d4e95edda633ae447\
    c20e9d088638519e6cb40fea797efe00c1abb63ad3f8d331810609e8a8c42121129458b3ab86b21539259b6a177eaf25\
    545327202c443c9912ddd3210f84cb1c003ac7447b9578b7bd34c00c989baca46ab454629d31d8839e1d3d6196fc38db\
    242718efe026828a05d72f422a5f296bd048bef73d40cf342f34c3c2b13a1e6f55b20b13fb7cc0e08625811ba503cf93\
    9c675f5b2afd75165d19d0068d7ed9a094f9fb591c98c10fa34e96fc2956b1a42ce23c871107b8f96a1b4ac10d6d9b45\
    0c4f2e55d23677176bd3f7d560c150b718fcc86bf805f10eb76da0acd07932d54c6d42f2182c04b693a99d4c0f0188ed\
    93d24e64d03be9dec7cf7293d20b0eeedaea076700d7357b4e657391b1c6f87084c32844272d130c6752f0bcc99b36f7\
    2d32dd7db50019d4c4082ad6043c461b885c04ac8403674a1f54cb87bee6137fd4c291e6087b9513b1616ca9cd59a725\
    d9f90617341b70b76ab4b6098a77b0d478d98814c0f9566e0488b7bdc87d4361d7e72e7ef7feb2cd317a8b330646690f\
    17ec726a92b7097536099d9d13122f776e73c49aeb4281f4053b8d04ca6cc5e45fe1aad656bdc8ef5bf49f6573b80bfb\
    86cb298c3aebcffddd58237a8c7f3c1f370036cc22898201063fcf59455d01051f2333000e7f4c3eaeae29caeea40001\
    5f37b22b523cf200078fa02c8389a66f7e10a5000b6ffa43bc07710abd00154f347838a04900032ff914f401007f454d\
    130f74c6a9a3000d1f8edb020a8fce8203708c0fddfd5a03118f855aca9c136f98d54803021f802d030d5f2661354b21\
    ca010a5f19b66e5a799d00151fd8b301014fd640f4831e04105f0f600088431e03096f1defa4e84e058101137f405a80\
    7eb5beaf1e00013f82fad33a00038f9481360e71f102ec2d010a2f8e9f2e04157f967266ffaedc93ec00122fb3b64600\
    123f93691dac00156fd2edb9b11fb6ce00136fcbbc2a0339082a040f6fc31ddf3adb54c103076f10b739176918fd040d\
    7fefae6450e663181f00082f15d9e4010c4f27925306ef00026f19e0c6f483428f03137ff61866acfac01b0a01032f59\
    d1f502064fa8f65cfec702036fafd948c61384b806077f9073678e09786d1c04062f038d0f01051f6a96010a7fa03879\
    ba46361dba000f6f99574a66a706a100152f43554403007fbf89941b41aea8c100057f428ed67130316406080f8f3212\
    d960b281c3ebed01101f853d01066f556ca1ed195e8b00076f7afa3cf0cf2ea307032f6a131001098fa1134eccb42e2f\
    2b24000a6f50376636abc81702143f63f1e91009095fcfa85a9be82908146f1a30457223e172070b3f3ba6b54305012f\
    e5bff4050d4fe349abead108087fe3215d8916b6bc08050f3ff8b9428f04025ff8bcaee6938708058fe8ea56d45a6b41\
    9278090e3f9bbbfec100127f98060999e6f5db0d04054fb499c42331030b8fdedf0bb5d98f437b430a024fdfa1ce0b79\
    04002fa5c4a503078f7af7a6a889629c2868050b5f898d2f84f30a0a0c8f74f01bf9a149b0dca60708283a80d40550b2\
    cd317a8b00000000";

#[test]
fn an_archive_from_3_6_is_replaced_and_an_edited_one_is_kept() {
    // Note PO: ownership is the recorded SHA-256 and size, so a 3.6 archive stays Pack's under the level 10 compressor.
    let input = copies(3000, 21);
    let old = hex::decode(PACK_3_6_ARCHIVE).unwrap();
    for (edited, changed_input) in [(false, false), (false, true), (true, false)] {
        let fx = Fx::new();
        fx.add(r"textures\a\a.dds", &input);
        run(&fx.opts(DEFAULT_MAX_SIZE)).unwrap();
        let new = fx.read(T0);
        assert_ne!(new, old, "level 10 stores other bytes than 3.6");
        // The state a 3.6 Pack left: its archive, recorded by hash and size.
        let mut rec = fx.record();
        let entry = rec["files"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|f| f["file"] == T0)
            .unwrap();
        entry["accepted"] = serde_json::json!([{"sha256": sha(&old), "size": old.len()}]);
        std::fs::write(fx.record_path(), serde_json::to_vec_pretty(&rec).unwrap()).unwrap();
        std::fs::write(fx.dest.join(T0), &old).unwrap();
        assert_eq!(
            contents(&fx.dest.join(T0)),
            input_files(&fx),
            "the 3.6 archive"
        );
        if edited {
            let mut bytes = old.clone();
            let last = bytes.len() - 1;
            bytes[last] ^= 0xFF;
            std::fs::write(fx.dest.join(T0), &bytes).unwrap();
            let before = listing(&fx.dest);
            let rec = std::fs::read(fx.record_path()).unwrap();
            match run(&fx.opts(DEFAULT_MAX_SIZE)) {
                Err(PackError::Foreign(p)) => assert!(p.ends_with(T0), "{}", p.display()),
                other => panic!("want Foreign, got {other:?}"),
            }
            assert_eq!(listing(&fx.dest), before);
            assert_eq!(std::fs::read(fx.record_path()).unwrap(), rec);
        } else {
            if changed_input {
                fx.add(r"textures\a\a.dds", &copies(3000, 22));
            }
            run(&fx.opts(DEFAULT_MAX_SIZE)).unwrap();
            let now = fx.read(T0);
            assert_eq!(now == new, !changed_input);
            assert_eq!(contents(&fx.dest.join(T0)), input_files(&fx));
            assert_eq!(accepted(&fx.record(), T0), [(sha(&now), now.len() as u64)]);
        }
    }
}

/// Q185: a file Pack moved and cannot put back says why.
#[test]
#[cfg(windows)]
fn a_file_that_cannot_be_put_back_says_why() {
    let fx = Fx::new();
    fx.twelve();
    let opts = fx.opts(CAP1);
    run(&opts).unwrap();
    fx.add(r"textures\l\00.dds", &noise(102_400, 100));
    let sdc = fx.sdc();
    let edit = move || {
        let aside = std::fs::read_dir(sdc.join("displaced"))
            .unwrap()
            .map(|run| run.unwrap().path().join(T0))
            .find(|p| p.is_file())
            .expect("the old archive is aside");
        std::fs::write(&aside, b"edited").unwrap();
        // NTFS allows 1024 names for a file, so no link back can be made.
        for i in 0..1023 {
            std::fs::hard_link(&aside, aside.with_extension(i.to_string())).unwrap();
        }
    };
    let fault = Fault::Pause(Step::AfterDisplaceTarget(0), Box::new(edit));
    let error = hooked(&opts, fault).unwrap_err();
    let text = error.to_string();
    let want = format!("It was not put back at {} (", fx.dest.join(T0).display());
    assert!(text.contains(&want), "{text}");
    assert!(text.contains("os error 1142"), "{text}");
}
