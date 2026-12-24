//! The NIF commands over the owner's meshes, read-only (Note KB).
//!
//! `SDC_NIF_CORPUS=<folder> cargo test -p sdc-gui -p sdc --test it nif_cmd_corpus:: -- --ignored --nocapture`.
//! `SDC_NIF_CORPUS_SECS` (60) bounds the run; a third of it goes to listing files. The report's path is printed.
use engine::api::CancelToken;
use nif::edit::assign;
use sdc_gui::nif_cmd::rows::{BlockChange, Row, SetState};
use sdc_gui::nif_cmd::{check, info, set, SetRequest};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// How often something was seen, and one file with it.
type Counts = BTreeMap<String, (usize, String)>;

fn count(c: &mut Counts, what: String, file: &Path) {
    let e = c.entry(what);
    e.or_insert_with(|| (0, file.display().to_string())).0 += 1;
}

/// Digits as `#`, so that one message counts as one.
fn folded(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars().take(160) {
        match c.is_ascii_digit() {
            true if out.ends_with('#') => {}
            true => out.push('#'),
            false => out.push(c),
        }
    }
    out
}

/// Every value `info` shows reads back to no change; one `set` refuses is counted.
fn reads_back(b: &[u8], file: &Path, c: &mut Counts) {
    let (Ok(h), Ok(m)) = (nif::header::Header::parse(b), nif::model::read_model(b)) else {
        return;
    };
    for s in &m.shapes {
        for (name, value) in assign::shape_fields(&h, b, &m, s.block) {
            match assign::parse(&format!("{name}={value}")) {
                Err(_) => count(c, format!("shown, refused by set: {name}={value}"), file),
                Ok(a) => match assign::ops(&h, b, &m, s.block, &a) {
                    Ok(v) if v.is_empty() => count(c, "value reads back".into(), file),
                    r => count(c, format!("FAIL {name}={value}: {r:?}"), file),
                },
            }
        }
    }
}

/// A dry run: only glossiness, and only in lighting shaders, would change.
fn would_set(file: &Path, out: &Path, c: &mut Counts) {
    let req = SetRequest {
        inputs: vec![file.to_path_buf()],
        out: out.to_path_buf(),
        assignments: vec!["glossiness=77.5".into()],
        dry_run: true,
        ..SetRequest::default()
    };
    let r = set(&req, &CancelToken::default(), &mut |r| match r {
        Row::Set { state, changes, .. } => {
            let own = changes.iter().all(|b| {
                b.kind == "BSLightingShaderProperty"
                    && matches!(&b.change, BlockChange::Fields(f) if f.len() == 1 && f[0].name == "glossiness")
            });
            match (own && !changes.is_empty(), state) {
                (true, SetState::WouldWrite) => count(c, "set would write".into(), file),
                other => count(c, format!("FAIL set: {other:?}"), file),
            }
        }
        Row::Failed { why, .. } => count(c, format!("set failed: {}", folded(&why)), file),
        r => panic!("{r:?}"),
    });
    if let Err(e) = r {
        count(c, format!("FAIL set: {}", e.text), file);
    }
}

fn one(file: &Path, out: &Path, c: &mut Counts) {
    let inputs = [file.to_path_buf()];
    let cancel = CancelToken::default();
    let mut rows = vec![];
    let _ = info(&inputs, false, &cancel, &mut |r| rows.push(r));
    let _ = check(&inputs, false, &cancel, &mut |r| rows.push(r));
    for r in rows {
        match r {
            Row::Info(i) => {
                count(c, format!("info, le {}", i.le), file);
                for p in &i.problems {
                    count(c, format!("problem: {}", folded(p)), file);
                }
            }
            Row::Check { findings, .. } => {
                for f in findings {
                    let level = if f.error { "error" } else { "warning" };
                    count(c, format!("{level}: {}", folded(&f.text)), file);
                }
            }
            Row::Failed { why, .. } if why.contains("reader failed") => {
                count(c, format!("FAIL panic: {why}"), file)
            }
            Row::Failed { why, .. } => count(c, format!("failed: {}", folded(&why)), file),
            r => panic!("{r:?}"),
        }
    }
    if let Ok(b) = std::fs::read(file) {
        reads_back(&b, file, c);
    }
    would_set(file, out, c);
}

/// `one` on the meshes, on 8 threads until the time is up. None without a folder.
fn census(one: impl Fn(&Path, &Path, &mut Counts) + Sync) -> Option<Counts> {
    let Some(root) = std::env::var_os("SDC_NIF_CORPUS").map(PathBuf::from) else {
        eprintln!("skipped: SDC_NIF_CORPUS is not set");
        return None;
    };
    let secs = std::env::var("SDC_NIF_CORPUS_SECS").ok();
    let secs: u64 = secs.and_then(|s| s.parse().ok()).unwrap_or(60);
    let start = Instant::now();
    let mut files: Vec<PathBuf> = walkdir::WalkDir::new(&root)
        .into_iter()
        .take_while(|_| start.elapsed() < Duration::from_secs(secs / 3))
        .filter_map(Result::ok)
        .map(walkdir::DirEntry::into_path)
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("nif")))
        .collect();
    // Spread over the mods, the same way each time.
    files.sort_by_cached_key(|p| engine::publish::sha256_hex(p.to_string_lossy().as_bytes()));
    let next = AtomicUsize::new(0);
    let dir = tempfile::tempdir().unwrap().keep();
    let out = dir.join("out");
    let work = || {
        let mut c = Counts::new();
        while start.elapsed() < Duration::from_secs(secs) {
            let Some(f) = files.get(next.fetch_add(1, Ordering::Relaxed)) else {
                break;
            };
            one(f, &out, &mut c);
        }
        c
    };
    let mut all = Counts::new();
    std::thread::scope(|s| {
        let threads: Vec<_> = (0..8).map(|_| s.spawn(work)).collect();
        for t in threads {
            for (k, (n, file)) in t.join().unwrap() {
                all.entry(k).or_insert((0, file)).0 += n;
            }
        }
    });
    let done = next.into_inner().min(files.len());
    let mut text = format!("{done} of {} files listed\n", files.len());
    let mut rows: Vec<_> = all.iter().collect();
    rows.sort_by_key(|(_, (n, _))| std::cmp::Reverse(*n));
    for (what, (n, file)) in rows {
        writeln!(text, "{n}\t{what}\t{file}").unwrap();
    }
    std::fs::write(dir.join("nif-corpus.txt"), &text).unwrap();
    println!("report: {}", dir.join("nif-corpus.txt").display());
    assert!(done > 0, "no file was read");
    assert!(!out.exists(), "a dry run wrote");
    Some(all)
}

fn failures(all: &Counts) -> Vec<&String> {
    all.keys().filter(|k| k.starts_with("FAIL")).collect()
}

#[test]
#[ignore = "reads the owner's meshes: set SDC_NIF_CORPUS to a folder"]
fn every_mesh_is_read_without_a_panic_and_its_values_read_back() {
    if let Some(all) = census(one) {
        assert_eq!(failures(&all), Vec::<&String>::new());
    }
}

/// Note KC: which block types the layout table reads to the last byte.
#[test]
#[ignore = "reads the owner's meshes: set SDC_NIF_CORPUS to a folder"]
fn every_block_is_read_by_the_table() {
    let Some(all) = census(|file, _, c| {
        let Ok(b) = std::fs::read(file) else {
            return count(c, "no file".into(), file);
        };
        let h = match nif::header::Header::parse(&b)
            .and_then(|h| h.check_file_length(&b).map(|()| h))
        {
            Ok(h) => h,
            Err(e) => return count(c, format!("no NIF: {}", folded(&e.to_string())), file),
        };
        for i in 0..h.sizes.len() {
            let kind = nif::text::lossy(h.kind(i));
            let links = nif::schema::links(&h, &b, i);
            let nodes = nif::schema::read(&h, &b, i, 4);
            if links.is_ok() != nodes.is_ok() {
                count(
                    c,
                    format!("FAIL {kind}: {nodes:?}, links {:?}", links.is_ok()),
                    file,
                );
            }
            match links {
                Ok(_) => count(c, format!("read\t{kind}"), file),
                Err(e) => count(c, format!("raw\t{kind}\t{}", folded(&e.to_string())), file),
            }
        }
    }) else {
        return println!("skipped: no folder");
    };
    assert_eq!(failures(&all), Vec::<&String>::new());
    let mut kinds: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for (k, (n, _)) in &all {
        let mut p = k.split('\t');
        if let (Some(what @ ("read" | "raw")), Some(kind)) = (p.next(), p.next()) {
            let e = kinds.entry(kind).or_default();
            e.0 += if what == "read" { *n } else { 0 };
            e.1 += n;
        }
    }
    let (read, blocks) = kinds.values().fold((0, 0), |a, k| (a.0 + k.0, a.1 + k.1));
    println!("{read} of {blocks} blocks, {} types", kinds.len());
    let poor = kinds
        .iter()
        .filter(|(_, (r, n))| *n >= 100 && r * 100 < n * 99);
    assert_eq!(poor.collect::<Vec<_>>(), []);
}

/// A changed file must read as well as its source: every block by the table, no new problem in the model.
fn changed(
    what: &str,
    source: &[u8],
    r: Result<nif::blocks::Changed, nif::blocks::Refused>,
    file: &Path,
    c: &mut Counts,
) {
    let bytes = match r {
        Ok(r) => r.bytes,
        Err(e) => {
            return count(
                c,
                format!("{what} refused: {}", folded(&unquoted(&e))),
                file,
            )
        }
    };
    let problems = |b: &[u8]| nif::model::read_model(b).map(|m| m.problems.len());
    let h = nif::header::Header::parse(&bytes).unwrap();
    let raw = (0..h.sizes.len()).find_map(|i| nif::schema::links(&h, &bytes, i).err());
    match (raw, problems(source), problems(&bytes)) {
        (None, Ok(a), Ok(b)) if b <= a => count(c, format!("{what} done"), file),
        (raw, a, b) => count(c, format!("FAIL {what}: {raw:?} {a:?} {b:?}"), file),
    }
}

/// The message without the names in it, so that equal reasons count as one.
fn unquoted(e: &nif::blocks::Refused) -> String {
    match e {
        nif::blocks::Refused::Target { path, found, .. } => format!("{path}: {found} fit"),
        e => e.to_string(),
    }
}

/// Note KC: a shape, a node and a controller removed from each mesh, and a shape copied into the mesh before, in
/// memory.
#[test]
#[ignore = "reads the owner's meshes: set SDC_NIF_CORPUS to a folder"]
fn blocks_are_removed_and_copied_on_real_meshes() {
    let last = std::sync::Mutex::new(None::<Vec<u8>>);
    let all = census(|file, _, c| {
        let Ok(b) = std::fs::read(file) else {
            return;
        };
        let Ok(h) = nif::header::Header::parse(&b) else {
            return;
        };
        let find = |base: &str, from: usize| {
            (from..h.sizes.len()).find(|&i| nif::schema::is_a(h.kind(i), base))
        };
        let shape = find("BSTriShape", 1).or_else(|| find("NiTriBasedGeom", 1));
        for (what, block) in [
            ("remove shape", shape),
            ("remove node", find("NiNode", 1)),
            ("remove controller", find("NiTimeController", 1)),
            ("remove collision", find("NiCollisionObject", 1)),
            ("remove extra data", find("NiExtraData", 1)),
        ] {
            if let Some(i) = block {
                changed(what, &b, nif::blocks::remove(&b, i as u32), file, c);
            }
        }
        if let Some(i) = shape {
            let into = last.lock().unwrap().clone().unwrap_or_else(|| b.clone());
            changed(
                "copy into another",
                &into,
                nif::blocks::copy(&b, i as u32, &into, b"#0"),
                file,
                c,
            );
            changed(
                "copy into itself",
                &b,
                nif::blocks::copy(&b, i as u32, &b, b"#0"),
                file,
                c,
            );
        }
        *last.lock().unwrap() = Some(b);
    });
    if let Some(all) = all {
        assert_eq!(failures(&all), Vec::<&String>::new());
    }
}
