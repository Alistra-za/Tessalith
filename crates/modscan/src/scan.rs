//! Scan orchestrator (plan 02 §2/§6, 05 §5): walk origins, parse NIFs, store shapes, resolve game and source
//! winners, link PGPatcher-derived copies to their sources.
use crate::archives::{active_bsas, ActiveBsa, ActivePlugin};
use crate::facts::MissingKind;
use crate::mo2::{loose_origins, Instance, LooseOrigin, OriginKind};
use crate::pgp::{self, Diff, Signature};
use crate::resolve::{winner_indices, Copy, OriginRef};
use crate::store::{
    ChunkItem, CopyResult, DeriveRow, DerivedState, OriginSpec, ScanLock, Store, KIND_BSA,
    KIND_DATA, KIND_MOD, KIND_OVERWRITE, PARSE_FAILED, PARSE_NOT_SKYRIM,
};
use crate::ScanError;
use nif::path::{is_facegen, is_lod_path, CS_SKIN_DETAIL};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use vfs::bsa::Bsa;

const CHUNK: usize = 512;

/// Note of a run cancelled during the plugin pass (ruling R13): the NIF results are complete.
pub const PLUGINS_CANCELLED: &str =
    "Plugin scan cancelled: plugin results are incomplete until the next scan.";

#[derive(Debug, Clone)]
pub enum Source {
    Mo2(Instance),
    Folder(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub phase: &'static str,
    pub done: usize,
    pub total: usize,
}

/// An origin carrying the PGPatcher signature (05 §5.1).
#[derive(Debug, Clone, PartialEq)]
pub struct PgpOrigin {
    pub origin_id: i64,
    pub name: String,
    pub signature: Signature,
    pub state: DerivedState,
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    /// NIF copies seen in this walk (FaceGen excluded).
    pub nifs: usize,
    pub parsed: usize,
    pub reused: usize,
    /// (location, message): parse failures (status 3) of all seen copies, plus unreadable BSAs.
    pub problems: Vec<(String, String)>,
    pub not_skyrim: usize,
    pub le_meshes: usize,
    pub pgp: Vec<PgpOrigin>,
    pub tainted: bool,
    pub missing_mods: Vec<String>,
    /// Informational notes (e.g. no INI archive list found).
    pub notes: Vec<String>,
    /// Wall time per phase in milliseconds, in run order: origins, walk, parse, write, resolve, textures, plugins.
    pub phase_ms: Vec<(&'static str, u64)>,
    /// The plugin pass (esp spec §2.2): `Some` after an MO2 run whose plugin pass finished.
    pub plugins: Option<crate::plugins::PluginStats>,
}

/// Elapsed milliseconds since `t`, and restarts `t`.
fn lap(t: &mut Instant) -> u64 {
    let ms = t.elapsed().as_millis() as u64;
    *t = Instant::now();
    ms
}

/// Scans one file's bytes; a parser panic becomes a `Failed` copy instead of aborting the scan.
pub fn scan_guarded(b: &[u8]) -> CopyResult {
    guarded(|| nif::scan::scan(b))
}

fn guarded(f: impl FnOnce() -> Result<nif::scan::NifScan, nif::NifError>) -> CopyResult {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(r) => CopyResult::from(r),
        Err(p) => {
            let msg = p
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| p.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".into());
            CopyResult::Failed(format!("parser panic: {msg}"))
        }
    }
}

enum Loc {
    Loose(PathBuf),
    Bsa(usize, usize),
}

/// Whole seconds since 1970 of an already-read metadata; 0 when the platform gives none.
pub(crate) fn md_mtime(m: &std::fs::Metadata) -> i64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64)
}

pub(crate) fn file_mtime(p: &std::path::Path) -> i64 {
    std::fs::metadata(p).map_or(0, |m| md_mtime(&m))
}

fn kind_code(k: OriginKind) -> i32 {
    match k {
        OriginKind::GameData => KIND_DATA,
        OriginKind::Mod => KIND_MOD,
        OriginKind::Overwrite => KIND_OVERWRITE,
    }
}

pub fn run(
    src: &Source,
    store: &mut Store,
    cancel: &AtomicBool,
    progress: &dyn Fn(Progress),
    procs: &dyn Fn() -> Vec<String>,
) -> Result<Report, ScanError> {
    // Declared first so it drops last, after end_scan, on every path including a panic.
    let _lock = ScanLock::take(store.conn.path(), Duration::ZERO).map_err(ScanError::untouched)?;
    let r = scan_body(src, store, cancel, progress, procs);
    if let Err(e) = &r {
        // Pending rows must not outlive a failed run (first error wins). A crash after a cold direct write keeps
        // the derived copies; their size/mtime re-parse guards them.
        let _ = store.discard_pending();
        reset_if_corrupt(store, e);
    }
    // Every outcome, cancel and errors included, ends the scan (resets the store's per-scan state).
    let end = store.end_scan();
    let report = r?;
    end?;
    // Another window sees a scan by the database file's date and size, and while a reader is open the commits stay in
    // the `-wal`. Only a completed run: any other leaves nothing to read, and the answers that window holds are better.
    // Passive: it waits for nobody, and what a reader mid-read holds back waits for the next checkpoint.
    if !report.tainted {
        let _ = store
            .conn
            .query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()));
    }
    Ok(report)
}

/// A corrupt database is a cache: zero the version so the next `Store::open` rebuilds it.
fn reset_if_corrupt(store: &Store, e: &ScanError) {
    if let ScanError::Db(rusqlite::Error::SqliteFailure(f, _)) = e {
        if f.code == rusqlite::ErrorCode::DatabaseCorrupt {
            let _ = store.conn.execute_batch("PRAGMA user_version = 0");
        }
    }
}

#[cfg(test)]
mod corrupt_tests {
    use super::*;

    #[test]
    fn a_corrupt_database_error_zeroes_the_schema_version() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::open(&d.path().join("s.db")).unwrap();
        let ver = |s: &Store| {
            s.conn
                .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap()
        };
        let err = |code| {
            ScanError::Db(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(code),
                None,
            ))
        };
        reset_if_corrupt(&store, &err(rusqlite::ffi::SQLITE_CONSTRAINT));
        assert_ne!(ver(&store), 0, "other errors keep the cache");
        reset_if_corrupt(&store, &err(rusqlite::ffi::SQLITE_CORRUPT));
        assert_eq!(ver(&store), 0);
    }
}

/// (name in the load order, note) per plugin of the left-out folder that the profile has active.
fn left_out_plugins(dir: &std::path::Path, order: &[ActivePlugin]) -> Vec<(String, String)> {
    let folder = LooseOrigin {
        kind: OriginKind::Mod,
        name: String::new(),
        root: dir.to_path_buf(),
        priority: 0,
    };
    let there = crate::plugins::plugin_files(&[folder]);
    order
        .iter()
        .filter_map(|p| there.get(&p.name).map(|(_, name)| (p, name)))
        .map(|(p, name)| {
            let dir = dir.display();
            let note =
                format!("{name} is active in the profile, but {dir} is left out of this scan");
            (p.name.clone(), note)
        })
        .collect()
}

/// The scan itself; `run` adds `Store::end_scan` on every outcome.
fn scan_body(
    src: &Source,
    store: &mut Store,
    cancel: &AtomicBool,
    progress: &dyn Fn(Progress),
    procs: &dyn Fn() -> Vec<String>,
) -> Result<Report, ScanError> {
    // 1. Process gate.
    if pgp::running(&procs()) {
        return Err(ScanError::PgpRunning);
    }
    let mut report = Report::default();
    let mut t = Instant::now();
    let not_started = |e| ScanError::NotStarted(Box::new(e));

    let mut left_out = vec![];
    // Listed mods whose folder can't be looked at (a folder that is not there is MO2's business).
    let mut unlisted = vec![];

    // 2. Origins.
    // The load order is read here alone, so archives and records can't come from two.
    let (loose, bsas, order) = match src {
        Source::Mo2(inst) => {
            let (l, missing) = loose_origins(inst).map_err(not_started)?;
            for name in &missing {
                let path = inst.mods.join(name);
                if let Err(e) = std::fs::metadata(&path) {
                    if e.kind() != std::io::ErrorKind::NotFound {
                        unlisted.push((path.display().to_string(), e.to_string()));
                    }
                }
            }
            report.missing_mods = missing;
            let (b, notes, order) = active_bsas(inst, &l).map_err(|e| not_started(e.into()))?;
            report.notes = notes;
            if let Some(dir) = &inst.leave_out {
                for (name, note) in left_out_plugins(dir, &order) {
                    left_out.push(name);
                    report.notes.push(note);
                }
            }
            (l, b, order)
        }
        // An unplugged drive must not read as an empty folder, which would drop its cached rows.
        Source::Folder(p) if !p.is_dir() => {
            return Err(not_started(ScanError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("{} is not there", p.display()),
            ))));
        }
        Source::Folder(p) => (
            vec![LooseOrigin {
                kind: OriginKind::Mod,
                name: p.file_name().map_or_else(
                    || p.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                ),
                root: p.clone(),
                priority: 0,
            }],
            vec![],
            vec![],
        ),
    };
    store.begin_scan()?;
    let mut loose_ids = Vec::with_capacity(loose.len());
    // Whole-origin derived flag (Mod with a signature) and the parsed diff, per loose origin.
    let mut whole_derived = vec![false; loose.len()];
    let mut sig_any = vec![false; loose.len()];
    let mut diffs: Vec<Option<Diff>> = Vec::with_capacity(loose.len());
    for (i, o) in loose.iter().enumerate() {
        let sig = pgp::signature(&o.root);
        let state = match (o.kind, sig) {
            (_, Signature::None) => None,
            (OriginKind::Mod, Signature::Incomplete) => Some(DerivedState::Incomplete),
            (OriginKind::Mod, _) => Some(DerivedState::Ok),
            _ => Some(DerivedState::InOverwrite),
        };
        whole_derived[i] = o.kind == OriginKind::Mod && sig != Signature::None;
        sig_any[i] = sig != Signature::None;
        let id = store.upsert_origin_staged(&OriginSpec {
            kind: kind_code(o.kind),
            name: o.name.clone(),
            root: o.root.display().to_string(),
            parent: None,
            priority: o.priority,
            derived_by: whole_derived[i].then_some(1),
            derived_state: state,
        })?;
        loose_ids.push(id);
        let diff = sig_any[i].then(|| pgp::read_diff(&o.root)).flatten();
        // Where the whole origin is not derived, only the Diff tells PGPatcher's meshes from the others.
        if diff.is_none() && !whole_derived[i] && o.root.join("ParallaxGen_Diff.json").exists() {
            report.notes.push(format!(
                "{}: ParallaxGen_Diff.json cannot be read, so the meshes PGPatcher wrote there count as ordinary ones",
                o.name
            ));
        }
        diffs.push(diff);
        if let Some(state) = state {
            report.pgp.push(PgpOrigin {
                origin_id: id,
                name: o.name.clone(),
                signature: sig,
                state,
            });
        }
    }
    // Origins stay disabled while the run is in progress; `enable_run` is the commit point (before `delete_unseen`).
    let mut bsa_ids = Vec::with_capacity(bsas.len());
    for b in &bsas {
        let parent = b.providing_mod.as_ref().and_then(|m| {
            loose
                .iter()
                .position(|o| o.kind == OriginKind::Mod && &o.name == m)
                .map(|i| loose_ids[i])
        });
        let name = b
            .path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        bsa_ids.push(store.upsert_origin_staged(&OriginSpec {
            kind: KIND_BSA,
            name,
            root: b.path.display().to_string(),
            parent,
            priority: b.rank,
            derived_by: None,
            derived_state: None,
        })?);
    }
    report.phase_ms.push(("origins", lap(&mut t)));

    // 3. Walk.
    let mut failed_bsas = HashSet::new();
    let mut unwalked = vec![];
    let (copies, locs, opened, tex) = walk(
        &loose,
        &bsas,
        &mut report,
        &mut failed_bsas,
        &mut unwalked,
        cancel,
        progress,
    )?;
    report.phase_ms.push(("walk", lap(&mut t)));
    // So far the problems are what the walk could not open.
    for (path, error) in unlisted.iter().chain(&report.problems) {
        let archive = failed_bsas
            .iter()
            .any(|&i| bsas[i].path.display().to_string() == *path);
        let kind = match archive {
            true => MissingKind::Archive,
            false => MissingKind::Folder,
        };
        store.add_missing(kind, path, error)?;
    }
    // A BSA that failed to open (locked, being redeployed) is not enabled, so delete_unseen keeps its cached rows.
    let enable_bsa_ids: Vec<i64> = bsa_ids
        .iter()
        .copied()
        .enumerate()
        .filter(|(i, _)| !failed_bsas.contains(i))
        .map(|(_, id)| id)
        .collect();
    let (mut parse_ms, mut write_ms) = (0u64, 0u64);
    let derived: Vec<bool> = copies
        .iter()
        .map(|c| match c.origin {
            OriginRef::Loose(i) => {
                whole_derived[i] || (sig_any[i] && pgp::is_derived_path(&c.path, diffs[i].as_ref()))
            }
            OriginRef::Bsa(_) => false,
        })
        .collect();
    let origin_id = |o: OriginRef| match o {
        OriginRef::Loose(i) => loose_ids[i],
        OriginRef::Bsa(i) => bsa_ids[i],
    };
    let origin_name = |o: OriginRef| match o {
        OriginRef::Loose(i) => loose[i].name.clone(),
        OriginRef::Bsa(i) => bsas[i].path.display().to_string(),
    };
    report.nifs = copies.len();

    // 4. Parse or reuse.
    let path_ids = store.path_ids(&copies.iter().map(|c| c.path.as_str()).collect::<Vec<_>>())?;
    let existing = store.existing_copies()?;
    let mut work = vec![];
    for (i, c) in copies.iter().enumerate() {
        match existing.get(&(path_ids[i], origin_id(c.origin))) {
            Some(m) if m.size == Some(c.size) && m.mtime == Some(c.mtime) => {
                report.reused += 1;
                if m.le_mesh {
                    report.le_meshes += 1;
                }
                match m.parse_status {
                    PARSE_NOT_SKYRIM => report.not_skyrim += 1,
                    PARSE_FAILED => report.problems.push((
                        format!("{} ({})", c.path, origin_name(c.origin)),
                        m.problem.clone().unwrap_or_default(),
                    )),
                    _ => {}
                }
            }
            _ => work.push(i),
        }
    }
    let total = work.len();
    // Spec §2 step 3: a writer thread stores chunk N while chunk N+1 is parsed; the Store stays on that one thread.
    let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<ChunkItem>>(2);
    let writer_store = &mut *store;
    let looped: Result<(), ScanError> = std::thread::scope(|s| {
        let writer = s.spawn(move || -> Result<(), ScanError> {
            for items in rx {
                writer_store.write_chunk(&items)?;
            }
            Ok(())
        });
        let mut out = Ok(());
        for (n, chunk) in work.chunks(CHUNK).enumerate() {
            if cancel.load(Ordering::Relaxed) {
                out = Err(ScanError::Cancelled);
                break;
            }
            progress(Progress {
                phase: "parse",
                done: n * CHUNK,
                total,
            });
            let results: Vec<(usize, CopyResult)> = chunk
                .par_iter()
                .map(|&i| {
                    let bytes = match &locs[i] {
                        Loc::Loose(p) => std::fs::read(p).map_err(|e| e.to_string()),
                        Loc::Bsa(b, e) => {
                            let bsa = &opened[*b];
                            bsa.read(&bsa.entries[*e]).map_err(|e| e.to_string())
                        }
                    };
                    match bytes {
                        Ok(b) => (i, scan_guarded(&b)),
                        Err(e) => (i, CopyResult::ReadFailed(e)),
                    }
                })
                .collect();
            let mut items = Vec::with_capacity(results.len());
            for (i, res) in results {
                let c = &copies[i];
                report.parsed += 1;
                match &res {
                    CopyResult::Scanned(s) if s.le_mesh => report.le_meshes += 1,
                    CopyResult::NotSkyrim { .. } => report.not_skyrim += 1,
                    CopyResult::Failed(m) | CopyResult::ReadFailed(m) => report
                        .problems
                        .push((format!("{} ({})", c.path, origin_name(c.origin)), m.clone())),
                    _ => {}
                }
                items.push(ChunkItem {
                    path_id: path_ids[i],
                    origin_id: origin_id(c.origin),
                    size: c.size,
                    mtime: c.mtime,
                    derived: derived[i],
                    result: res,
                });
            }
            // A closed channel means the writer stopped on an error; `join` returns it.
            if tx.send(items).is_err() {
                break;
            }
        }
        drop(tx);
        parse_ms = lap(&mut t);
        let w = writer
            .join()
            .unwrap_or_else(|p| std::panic::resume_unwind(p));
        w.and(out)
    });
    if let Err(e) = looped {
        if matches!(e, ScanError::Cancelled) {
            store.discard_pending()?;
        }
        return Err(e);
    }
    progress(Progress {
        phase: "parse",
        done: total,
        total,
    });

    // 5. Re-check the process gate: a run that overlapped PGPatcher keeps the previous derived rows.
    if pgp::running(&procs()) {
        report.tainted = true;
        store.discard_pending()?;
        // No resolve ran: the old winners would name origins of the previous run, so the lists stay empty until a
        // clean rescan (begin_scan: reads never mix old winners in).
        store.set_winners(&HashMap::new(), &HashMap::new())?;
        store.set_textures(&HashMap::new())?;
        // Old rec_winner rows would name winners of the previous run; record uses stay empty until a clean rescan.
        store.unload_plugins()?;
        // A tainted run still returns a (flagged) result: its origins are listed, as before.
        enable_run(store, &loose_ids, &enable_bsa_ids)?;
        for p in &mut report.pgp {
            p.state = DerivedState::RunningAtScan;
            store.set_derived_state(p.origin_id, DerivedState::RunningAtScan)?;
        }
        return Ok(report);
    }
    store.commit_pending()?;
    write_ms += lap(&mut t);
    report.phase_ms.push(("parse", parse_ms));
    report.phase_ms.push(("write", write_ms));

    // 6. Winners and the derived layer.
    progress(Progress {
        phase: "resolve",
        done: 0,
        total: 1,
    });
    let ids_by_key = store.copy_ids()?;
    let ids: Vec<i64> = copies
        .iter()
        .enumerate()
        .map(|(i, c)| {
            ids_by_key
                .get(&(path_ids[i], origin_id(c.origin)))
                .copied()
                .ok_or_else(|| ScanError::Io(std::io::Error::other("copy row missing after scan")))
        })
        .collect::<Result<_, _>>()?;
    // A winner's own index reads its path id: every copy of a path shares one.
    let game = winner_indices(&copies, |_| true, &loose, &bsas);
    let source: HashMap<&str, usize> = winner_indices(&copies, |i| !derived[i], &loose, &bsas)
        .into_iter()
        .map(|(p, (i, _))| (p, i))
        .collect();
    let game_rows: HashMap<i64, (i64, u32)> = game
        .values()
        .map(|&(i, n)| (path_ids[i], (ids[i], n)))
        .collect();
    let src_rows: HashMap<i64, i64> = source.values().map(|&i| (path_ids[i], ids[i])).collect();
    store.set_winners(&game_rows, &src_rows)?;
    let mut resolve_ms = lap(&mut t);

    // Texture winners (game view only; stat-only data from the walk).
    let tex_pids = store.path_ids(&tex.iter().map(|c| c.path.as_str()).collect::<Vec<_>>())?;
    let tex_win_rows: HashMap<i64, (i64, u32)> = winner_indices(&tex, |_| true, &loose, &bsas)
        .values()
        .map(|&(i, n)| (tex_pids[i], (origin_id(tex[i].origin), n)))
        .collect();
    store.set_textures(&tex_win_rows)?;
    let textures_ms = lap(&mut t);

    let mut rows = Vec::with_capacity(copies.len());
    for (i, c) in copies.iter().enumerate() {
        let source_copy_id = derived[i]
            .then(|| {
                let sp = pgp::dup_source(&c.path).unwrap_or_else(|| c.path.clone());
                source.get(sp.as_str()).map(|&s| ids[s])
            })
            .flatten();
        rows.push(DeriveRow {
            copy_id: ids[i],
            is_derived: derived[i],
            source_copy_id,
        });
    }
    store.set_derived(&rows)?;

    // 7. Drop copies not seen in this walk.
    let mut seen: HashSet<i64> = ids.iter().copied().collect();
    // A loose folder that could not be walked keeps its cached rows, as a BSA that could not be opened does.
    for (i, under) in &unwalked {
        for (id, path) in store.copy_paths(loose_ids[*i])? {
            let below = path.strip_prefix(under.as_str());
            if under.is_empty() || below.is_some_and(|r| r.is_empty() || r.starts_with('/')) {
                seen.insert(id);
            }
        }
    }
    // The NIF winners are new by now: the old record winners go before any reader can see the new origins, so the
    // store reads as unread until the plugin pass has finished.
    store.unload_plugins()?;
    // Commit point: only a run that got here makes its origins readable (the plugin pass below needs them enabled).
    enable_run(store, &loose_ids, &enable_bsa_ids)?;
    store.delete_unseen(&seen)?;
    resolve_ms += lap(&mut t);
    report.phase_ms.push(("resolve", resolve_ms));
    report.phase_ms.push(("textures", textures_ms));
    progress(Progress {
        phase: "resolve",
        done: 1,
        total: 1,
    });

    // 8. Plugins (esp spec §2.2), after the NIF/texture pass, same cancel and progress. A Folder has no load order.
    match src {
        Source::Mo2(_) => {
            match crate::plugins::scan_plugins(&order, &loose, store, cancel, progress) {
                Ok(p) => {
                    for name in &left_out {
                        store.forget_missing_plugin(name)?;
                    }
                    store.finish_scan(false)?;
                    report.phase_ms.push(("plugins", p.ms));
                    report.plugins = Some(p);
                }
                // A cancel comes before the pass resolves anything, so no record winners exist.
                Err(ScanError::Cancelled) => report.notes.push(PLUGINS_CANCELLED.into()),
                Err(e) => {
                    // The pass can fail after it resolved; the first error wins.
                    let _ = store.unload_plugins();
                    return Err(e);
                }
            }
        }
        Source::Folder(_) => store.finish_scan(true)?,
    }
    Ok(report)
}

fn enable_run(store: &mut Store, loose: &[i64], bsa: &[i64]) -> Result<(), ScanError> {
    let all: Vec<i64> = loose.iter().chain(bsa).copied().collect();
    store.enable_origins(&all)
}

/// NIF copies, where each one's bytes are, the opened archives, and the texture copies.
type Walked = (Vec<Copy>, Vec<Loc>, Vec<Bsa>, Vec<Copy>);

/// Textures, and the Advanced Skin material files that lie beside them and win by the same rules (Note ON).
fn in_tex_winner(norm: &str) -> bool {
    norm.ends_with(".dds") || norm.ends_with(".csskin.json")
}

/// Step 3: loose NIFs per origin and NIF entries per BSA (FaceGen excluded), one copy per (path, origin).
fn walk(
    loose: &[LooseOrigin],
    bsas: &[ActiveBsa],
    report: &mut Report,
    failed_bsas: &mut HashSet<usize>,
    // (loose origin, lowercase `/` path below its root) that the mesh walk could not read; empty: the whole root.
    unwalked: &mut Vec<(usize, String)>,
    cancel: &AtomicBool,
    progress: &dyn Fn(Progress),
) -> Result<Walked, ScanError> {
    let go_on = || match cancel.load(Ordering::Relaxed) {
        true => Err(ScanError::Cancelled),
        false => Ok(()),
    };
    let total = loose.len() + bsas.len();
    let mut copies = vec![];
    let mut locs = vec![];
    let mut tex: Vec<Copy> = vec![];
    let mut seen: HashSet<(String, OriginRef)> = HashSet::new();
    for (i, o) in loose.iter().enumerate() {
        go_on()?;
        progress(Progress {
            phase: "walk",
            done: i,
            total,
        });
        let (files, errs) = vfs::loose::walk(&o.root, &["meshes"], &["nif"]);
        for e in errs {
            if let Ok(rel) = std::path::Path::new(&e.0).strip_prefix(&o.root) {
                let rel = rel.to_string_lossy().to_ascii_lowercase();
                unwalked.push((i, rel.replace('\\', "/")));
            }
            // the mesh and texture walks of one root report the same root failure
            if !report.problems.contains(&e) {
                report.problems.push(e);
            }
        }
        for f in files {
            let origin = OriginRef::Loose(i);
            if is_lod_path(&f.norm) || !seen.insert((f.norm.clone(), origin)) {
                continue;
            }
            copies.push(Copy {
                path: f.norm,
                origin,
                size: f.size,
                mtime: f.mtime,
            });
            locs.push(Loc::Loose(f.abs));
        }
        // Textures: directory-entry stat only, never the bytes. Distinct paths per origin by construction.
        let (files, errs) = vfs::loose::walk(&o.root, &["textures"], &["dds", "json"]);
        for e in errs {
            // the mesh and texture walks of one root report the same root failure
            if !report.problems.contains(&e) {
                report.problems.push(e);
            }
        }
        for f in files.into_iter().filter(|f| in_tex_winner(&f.norm)) {
            tex.push(Copy {
                path: f.norm,
                origin: OriginRef::Loose(i),
                size: f.size,
                mtime: f.mtime,
            });
        }
        // Note OT: the one file outside `textures`, so it is asked for by name and not walked.
        let detail = std::fs::metadata(o.root.join(CS_SKIN_DETAIL));
        if let Some(m) = detail.ok().filter(std::fs::Metadata::is_file) {
            tex.push(Copy {
                path: CS_SKIN_DETAIL.into(),
                origin: OriginRef::Loose(i),
                size: m.len(),
                mtime: md_mtime(&m),
            });
        }
    }
    let mut opened = vec![];
    for (i, b) in bsas.iter().enumerate() {
        go_on()?;
        progress(Progress {
            phase: "walk",
            done: loose.len() + i,
            total,
        });
        let bsa = match Bsa::open(&b.path) {
            Ok(x) => x,
            Err(e) => {
                report
                    .problems
                    .push((b.path.display().to_string(), e.to_string()));
                failed_bsas.insert(i);
                continue;
            }
        };
        let mtime = file_mtime(&b.path);
        let bi = opened.len();
        for e in &bsa.entries {
            if e.norm.starts_with("textures/") && in_tex_winner(&e.norm) && !is_facegen(&e.norm)
                || e.norm == CS_SKIN_DETAIL
            {
                tex.push(Copy {
                    path: e.norm.clone(),
                    origin: OriginRef::Bsa(i),
                    size: e.size as u64,
                    mtime,
                });
            }
        }
        for (ei, e) in bsa.entries.iter().enumerate() {
            if !e.norm.starts_with("meshes/")
                || !e.norm.ends_with(".nif")
                || is_facegen(&e.norm)
                || is_lod_path(&e.norm)
            {
                continue;
            }
            let origin = OriginRef::Bsa(i);
            if !seen.insert((e.norm.clone(), origin)) {
                continue;
            }
            copies.push(Copy {
                path: e.norm.clone(),
                origin,
                size: e.size as u64,
                mtime,
            });
            locs.push(Loc::Bsa(bi, ei));
        }
        opened.push(bsa);
    }
    go_on()?;
    progress(Progress {
        phase: "walk",
        done: total,
        total,
    });
    Ok((copies, locs, opened, tex))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parser_panic_becomes_a_failed_copy() {
        let r = guarded(|| panic!("boom"));
        assert!(
            matches!(&r, CopyResult::Failed(m) if m.contains("parser panic") && m.contains("boom")),
            "{r:?}"
        );
        let r = guarded(|| panic!("{}", String::from("owned")));
        assert!(
            matches!(&r, CopyResult::Failed(m) if m.contains("owned")),
            "{r:?}"
        );
    }
}
