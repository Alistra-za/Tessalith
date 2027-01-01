//! The Meshes view (plan A Task 12): per-mod NIF list with PGPatcher-aware badges and texture slots, read from the
//! `modscan` store. No egui types: `ui::meshes` draws this model; scans run on a worker (`worker::start_scan`).
//!
//! The model owns its own worker channel, so the Textures view's model is untouched. Reads go through its own
//! read-only `Store` connection and happen only on a selection change or when a scan ends, never per frame.
use crate::model::code_text::counted;
use crate::model::picker::PickerPurpose;
use crate::model::viewport3d::{Content, FileSource, MeshSpec, Viewport3d};
use crate::settings::MeshesSettings;
use crate::worker::{start_scan, WorkerMsg};
use engine::edge_evidence::{recordable, EdgeEvidence};
use engine::shader::{MeshAlpha, Shader};
use modscan::mo2::Instance;
use modscan::plugin_store::MeshUse;
use modscan::plugins::PluginStats;
use modscan::scan::{Report, Source};
use modscan::store::{DerivedState, ModRow, NifRow, ShapeView, Store, TexResolution};
use modscan::ScanError;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
#[cfg(feature = "test-hooks")]
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub mod edit_doc;
pub mod export;
pub mod nif_edit;
pub mod pg_entries;
#[cfg(feature = "physics")]
pub mod physics;
pub mod skin_preview;
pub mod txst_preview;
pub mod worklist;
pub use nif::material::SHADER_TYPES;
pub use nif_edit::NifReviewRow;
pub use worklist::{NifLevel, NifProblem, NifTab};

/// `Environment Map`, without its number (the hover says it); an unknown number shows as `type N`.
pub fn shader_type_name(t: u32) -> String {
    match SHADER_TYPES.get(t as usize) {
        Some(n) => (*n).to_string(),
        None => format!("type {t}"),
    }
}

/// What a slot holds: lighting slots are texture-set slots (§8 slot table); effect slots are source and greyscale.
pub fn slot_name(shader_kind: i32, slot: usize) -> &'static str {
    match (shader_kind, slot) {
        (2, 0) => "source",
        (2, 1) => "greyscale",
        (2, _) => "",
        (_, 0) => "diffuse",
        (_, 1) => "normal",
        (_, 2) => "glow/skin",
        (_, 3) => "height/detail",
        (_, 4) => "cubemap",
        (_, 5) => "env mask",
        (_, 6) => "inner/tint",
        (_, 7) => "backlight/specular",
        _ => "",
    }
}

/// Per-NIF warning for an LE (BSVER 83) mesh (05 §5.3).
pub const LE_WARNING: &str = "LE mesh: optimise it for SSE, e.g. with Cathedral Assets Optimizer.";

/// The PGPatcher banner above the columns (05 §5.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Banner {
    PgpRunning,
    PgpIncomplete(String),
}

impl Banner {
    pub fn text(&self) -> String {
        match self {
            Banner::PgpRunning => {
                "PGPatcher is running, so the scan is paused. Close PGPatcher and press Retry to scan."
                    .into()
            }
            Banner::PgpIncomplete(name) => format!(
                "PGPatcher output '{name}' looks incomplete (no ParallaxGen_Diff.json). Re-run PGPatcher."
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NifFilter {
    #[default]
    All,
    Wins,
    Overridden,
    Conflicted,
    Problems,
}

impl NifFilter {
    pub const ALL: [NifFilter; 5] = [
        NifFilter::All,
        NifFilter::Wins,
        NifFilter::Overridden,
        NifFilter::Conflicted,
        NifFilter::Problems,
    ];
    pub fn label(self) -> &'static str {
        match self {
            NifFilter::All => "All",
            NifFilter::Wins => "Winning",
            NifFilter::Overridden => "Overridden",
            NifFilter::Conflicted => "Conflicted",
            NifFilter::Problems => "Problems",
        }
    }
    pub fn matches(self, n: &NifRow) -> bool {
        match self {
            NifFilter::All => true,
            NifFilter::Wins => n.wins,
            NifFilter::Overridden => !n.wins,
            NifFilter::Conflicted => n.n_copies > 1,
            // Note GC: an LE mesh is a problem too (it needs optimising for SSE).
            NifFilter::Problems => n.problem.is_some() || n.le_mesh,
        }
    }
}

/// `p` without a leading `meshes/` or `meshes\` (any case): how mesh paths are shown. Display only.
pub fn display_path(p: &str) -> &str {
    let b = p.as_bytes();
    if b.len() >= 7 && b[..6].eq_ignore_ascii_case(b"meshes") && matches!(b[6], b'/' | b'\\') {
        &p[7..]
    } else {
        p
    }
}

/// `s` in lower case for the search. A dotted capital I (U+0130) becomes `i` and a separate dot, which is left out.
fn fold(s: &str) -> String {
    s.to_lowercase().replace('\u{307}', "")
}

/// The search `needle` (as `MeshesModel::needle` makes it) is in the row's shown path or its mod name, whatever
/// the case; an empty search keeps every row.
fn searched(row: &NifRow, origin: &str, needle: &str) -> bool {
    // Letters outside ASCII need the slower comparison; most rows have none, and a list can hold 100,000.
    let ascii = needle.is_ascii();
    let bytes = needle.as_bytes();
    let has = |hay: &str| {
        if !(ascii && hay.is_ascii()) {
            return fold(hay).contains(needle);
        }
        bytes.is_empty()
            || hay
                .as_bytes()
                .windows(bytes.len())
                .any(|w| w.eq_ignore_ascii_case(bytes))
    };
    has(display_path(&row.path)) || has(origin)
}

/// Note GH3: the This project pill keeps the row. A project mod keeps its own copies and the winning copy of every
/// path it has a copy of; without one the pill keeps the listed NIF paths; no pill keeps every row.
fn in_project(
    row: &NifRow,
    origin: &str,
    project: Option<&HashSet<String>>,
    project_mod: Option<&str>,
) -> bool {
    match (project, project_mod) {
        (None, _) => true,
        (Some(p), Some(m)) => origin == m || (row.wins && p.contains(&row.path)),
        (Some(p), None) => p.contains(&row.path),
    }
}

/// A list row as the store reads it: the copy and the name of the mod that holds it.
pub type NifEntry = (NifRow, String);
/// What the worker reads for the list (Note GC): every winner, and every losing copy.
pub type RowsRead = Result<(Vec<NifEntry>, Vec<NifEntry>), String>;

/// The row lists the visible list reads: the picked mod's copies, the winners, the losers, the texture's users, the
/// This project pill's NIF paths while it is on (Note GH3).
type RowLists = (
    Arc<Vec<NifRow>>,
    Arc<Vec<NifEntry>>,
    Arc<Vec<NifEntry>>,
    Option<Arc<HashSet<String>>>,
    Option<Arc<HashSet<String>>>,
);

/// Note GH3: the This project pill's NIF paths and the project mod (`None`: the NIFs that use the opened folder's
/// textures), with every input read: the root, the scan target (its `mods\`), the textures' rev and the rows read.
struct ProjectCache {
    key: ProjectKey,
    rows: (Arc<Vec<NifEntry>>, Arc<Vec<NifEntry>>),
    project_mod: Option<String>,
    /// Empty until the read lands (in `project_read`).
    nifs: Arc<HashSet<String>>,
}

type ProjectKey = (PathBuf, Option<ScanTarget>, Option<u64>);
/// The pill read's answer: the NIF paths, or the store error.
type ProjectAnswer = Result<HashSet<String>, String>;
type KeptLook = (
    Option<PathBuf>,
    Option<ScanTarget>,
    Option<super::ModeKey>,
    nif_edit::Mo2Look,
);

/// What the pill's worker reads: the project mod's NIF copies, or the users of the folder's textures.
enum ProjectJob {
    Mod(i64),
    Textures(Arc<HashSet<String>>),
}

/// Note GH3: the pill's store read, off the UI thread, from a read-only connection.
fn read_project(db: &Path, job: ProjectJob) -> ProjectAnswer {
    let store = Store::open_read_only(db).map_err(db_err)?;
    match job {
        ProjectJob::Mod(id) => {
            let v = store.nifs_of(id).map_err(db_err)?;
            Ok(v.into_iter().map(|n| n.path).collect())
        }
        ProjectJob::Textures(tex) => {
            let mut nifs = HashSet::new();
            for p in tex.iter() {
                let u = store.users_of_texture(p).map_err(db_err)?;
                nifs.extend(u.into_iter().map(|(n, ..)| n));
            }
            Ok(nifs)
        }
    }
}

/// The visible list and every input it was built from (rule 9.1). The row lists are held, so a dropped list's address
/// is never reused under the cache's nose.
struct RowsCache {
    lists: RowLists,
    /// The picked mod's name (rows show it), the chip, the search needle and the project mod (Note GH3).
    key: (Option<String>, NifFilter, String, Option<String>),
    list: Arc<Vec<usize>>,
    /// `selection_hidden` for this list: the selected copy and whether the filters hide it.
    hidden: Option<(i64, bool)>,
}

/// The MO2 first-run question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MeshesDialog {
    Mo2 { root: PathBuf, profile: String },
}

impl MeshesDialog {
    pub fn text(&self) -> String {
        match self {
            MeshesDialog::Mo2 { root, profile } => format!(
                "Opened from Mod Organizer 2 instance '{}', profile '{profile}'. Use it?",
                root.display()
            ),
        }
    }
}

/// What a scan reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanTarget {
    Mo2 { root: PathBuf, profile: String },
    Folder(PathBuf),
}

/// A NIF with a PGPatcher-derived copy: the copy the game loads and the copy PGPatcher started from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyPair {
    pub game: i64,
    pub source: i64,
}

/// A NIF slot that uses a texture: (NIF path, slot, shader kind), as `Store::users_of_texture` returns it.
pub type TexUser = (String, u32, i32);

/// `%LOCALAPPDATA%\sdc\scan.db`.
pub fn default_store_path() -> Option<PathBuf> {
    modscan::store::default_path()
}

/// A process lister that sees nothing: what tests give a model so the host's PGPatcher cannot pause their scan.
pub fn no_procs() -> Vec<String> {
    vec![]
}

/// Running process names (lowercase) for the PGPatcher gate.
#[cfg(windows)]
fn system_procs() -> Vec<String> {
    modscan::win::process_names()
}
#[cfg(not(windows))]
fn system_procs() -> Vec<String> {
    vec![]
}

fn db_err(e: impl std::fmt::Display) -> String {
    format!("Scan database: {e}")
}

/// NiAlphaProperty flag bits (nif.xml): alpha blending enable, alpha testing enable.
const ALPHA_BLEND: i64 = 1;
const ALPHA_TEST: i64 = 1 << 9;

/// SLSF2 bit 29, Tree_Anim: the shader flag that makes Community Shaders take the foliage subsurface term.
const TREE_ANIM: i64 = 1 << 29;

/// The three maps of mesh_evidence: shader votes, alpha properties, Tree_Anim.
type MeshFacts = (
    BTreeMap<String, Vec<Shader>>,
    BTreeMap<String, Vec<MeshAlpha>>,
    BTreeMap<String, bool>,
);

/// One read of the scan's mesh evidence for each key (`engine::shader::mesh_key`), over the shapes that use
/// `<key>.dds` in slot 0 of non-derived copies of enabled origins (DECISIONS S-shader-10, Note U5): PGPatcher's output
/// copies and TruePBR shapes (SLSF2 bit 23) do not count. Returns (votes, alpha, Tree_Anim), each without the keys it
/// has no evidence for:
/// - votes (M6 Track A): the shader of each lighting shape; types outside the 12 shaders do not vote
///   (`Shader::from_lighting_type`). The same mesh in two mods votes once (per NIF path and block).
/// - alpha (M6 Track E, spec §4.1): the NiAlphaProperty of each shape whatever its shader type; a shape without the
///   property is no alpha. Counted once per NIF path, block and alpha property.
/// - Tree_Anim (DECISIONS AG102): whether any shape is Tree_Anim (SLSF2 bit 29).
pub fn mesh_evidence(db: &Path, keys: &BTreeSet<String>) -> Result<MeshFacts, String> {
    let store = Store::open_read_only(db).map_err(db_err)?;
    let (mut votes, mut alpha, mut tree_anim) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
    for k in keys {
        let rows = store
            .slot0_source_shapes(&format!("{k}.dds"))
            .map_err(db_err)?;
        let (mut v, mut a, mut t) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        for s in rows {
            let path = s.nif_path_id;
            v.insert((path, s.block, s.shader_type));
            a.insert((path, s.block, s.alpha_flags, s.alpha_threshold));
            t.insert((path, s.block, s.slsf2));
        }
        let v: Vec<Shader> = v
            .into_iter()
            .filter_map(|(_, _, ty)| ty)
            .filter_map(|ty| u32::try_from(ty).ok().and_then(Shader::from_lighting_type))
            .collect();
        if !v.is_empty() {
            votes.insert(k.clone(), v);
        }
        if !a.is_empty() {
            let a = a.into_iter().map(|(_, _, flags, threshold)| {
                let f = flags.unwrap_or(0);
                MeshAlpha {
                    blend: f & ALPHA_BLEND != 0,
                    test: f & ALPHA_TEST != 0,
                    threshold: threshold.unwrap_or(0).clamp(0, 255) as u8,
                }
            });
            alpha.insert(k.clone(), a.collect());
        }
        if !t.is_empty() {
            tree_anim.insert(k.clone(), t.iter().any(|(_, _, f)| f & TREE_ANIM != 0));
        }
    }
    Ok((votes, alpha, tree_anim))
}

/// Complex grass design §5 condition 1: the GRAS diffuses of the scan, as `engine::grass::path_key` keys (sent as
/// `BatchRequest::gras_diffuses`).
pub fn gras_diffuses(db: &Path) -> Result<BTreeSet<String>, String> {
    let store = Store::open_read_only(db).map_err(db_err)?;
    let paths = store.gras_diffuse_textures().map_err(db_err)?;
    Ok(paths.iter().map(|p| engine::grass::path_key(p)).collect())
}

/// PBR grass design §4.2 (ruling R5): every GRAS slot-0 diffuse of the scan, TruePBR shapes kept, as
/// `engine::grass::path_key` keys (sent as `BatchRequest::gras_all_diffuses`).
pub fn gras_all_diffuses(db: &Path) -> Result<BTreeSet<String>, String> {
    let store = Store::open_read_only(db).map_err(db_err)?;
    let paths = store.gras_all_diffuse_textures().map_err(db_err)?;
    Ok(paths.iter().map(|p| engine::grass::path_key(p)).collect())
}

/// Note NR9: the clamp mode the scanned meshes agree on for both axes, for each key (`edge_evidence::edge_key`), in one
/// `Store::clamp_evidence_many` call. Only evidence `edge_evidence::recordable` can write into `[files]` is returned,
/// so the request carries nothing the project could not say. No keys means no database read.
pub fn clamp_evidence(
    db: &Path,
    keys: &BTreeSet<String>,
) -> Result<BTreeMap<String, EdgeEvidence>, String> {
    if keys.is_empty() {
        return Ok(BTreeMap::new());
    }
    #[cfg(feature = "test-hooks")]
    clamp_reads::note(db, keys.len());
    let store = Store::open_read_only(db).map_err(db_err)?;
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    let found = store.clamp_evidence_many(&keys).map_err(db_err)?;
    Ok(found
        .into_iter()
        .map(|(k, e)| {
            (
                k,
                EdgeEvidence {
                    u_wrap: e.u_wrap,
                    v_wrap: e.v_wrap,
                },
            )
        })
        .filter(|(_, e)| recordable(e).is_some())
        .collect())
}

/// Tests: the key count of each `clamp_evidence` call per database, so a test can say how many calls a read made.
#[cfg(feature = "test-hooks")]
mod clamp_reads {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    static CALLS: Mutex<Vec<(PathBuf, usize)>> = Mutex::new(Vec::new());

    pub(super) fn note(db: &Path, keys: usize) {
        CALLS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((db.to_path_buf(), keys));
    }

    pub fn of(db: &Path) -> Vec<usize> {
        CALLS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(p, _)| p == db)
            .map(|(_, n)| *n)
            .collect()
    }
}

/// Tests: the key count of every `clamp_evidence` call made on `db` so far.
#[cfg(feature = "test-hooks")]
pub fn clamp_evidence_calls(db: &Path) -> Vec<usize> {
    clamp_reads::of(db)
}

/// The scan details line of the plugin pass (esp spec §4.3).
pub fn plugins_line(p: &PluginStats) -> String {
    format!(
        "Plugins: {} ({} cached), {}",
        p.n,
        p.cached,
        counted(p.records, "record", "records")
    )
}

/// " · overridden N×" after a record that later plugins override; empty otherwise.
pub fn overridden_text(n: u32) -> String {
    if n == 0 {
        String::new()
    } else {
        format!(" · overridden {n}×")
    }
}

/// Where the list on screen comes from (review E16): the folder the scan read and when `scan.db` was last written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanSource {
    pub root: Option<String>,
    pub written: Option<String>,
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static SOURCE_LINE_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(feature = "test-hooks")]
pub fn source_line_builds() -> usize {
    SOURCE_LINE_BUILDS.with(std::cell::Cell::get)
}

/// The line over the list: "Scan data last written {written}. From the scan of {root}." The date is first, as a long
/// folder is cut off. A missing part leaves its sentence out; with neither, no line.
pub fn source_line(s: &ScanSource) -> String {
    #[cfg(feature = "test-hooks")]
    SOURCE_LINE_BUILDS.with(|n| n.set(n.get() + 1));
    let from = s.root.as_ref().map(|r| format!("From the scan of {r}."));
    let at = s
        .written
        .as_ref()
        .map(|w| format!("Scan data last written {w}."));
    [at, from]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The store's last write as `YYYY-MM-DD` (UTC): the later modified time of `scan.db` and its `-wal` file (under
/// WAL a small scan's writes can stay in the `-wal`); `scan.db`'s alone with no `-wal`.
pub fn scan_written(db: &Path) -> Option<String> {
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    let t = std::fs::metadata(db).and_then(|m| m.modified()).ok()?;
    let t = match std::fs::metadata(&wal).and_then(|m| m.modified()) {
        Ok(w) => t.max(w),
        Err(_) => t,
    };
    let secs = t.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some(crate::crash_log::date(secs))
}

/// The folder the scan in `store` read: for an MO2 scan (it always adds an Overwrite origin, `modscan/src/mo2.rs`) the
/// parent of that origin's root, when a mod's folder is in a folder beside it, as in MO2's own layout; an
/// `overwrite_directory` moved elsewhere says nothing about where the rest was. Else the root of the only mod origin (a
/// folder scan), else `None`. Only enabled origins count: earlier scans stay as disabled rows.
// shortcut: an MO2 scan with `mod_directory` or `overwrite_directory` moved, or with no mod enabled, names no folder,
// and the file time is the store's last write (either file), which any later write moves (a migration, a later NIF-team
// table); record the instance and the scan time in modscan if a user asks why the line names no folder, or takes the
// date for the scan's.
fn scan_root(store: &Store) -> Option<String> {
    let rows = store.enabled_scan_roots().ok()?;
    if let Some((_, overwrite)) = rows
        .iter()
        .find(|(k, _)| *k == modscan::store::KIND_OVERWRITE)
    {
        let base = Path::new(overwrite).parent()?;
        // as Windows compares: `ModOrganizer.ini` may spell the mods folder in another case
        let key = engine::publish::path_key(base);
        let beside = |(k, root): &(i32, String)| {
            let above = Path::new(root).parent().and_then(Path::parent);
            *k == modscan::store::KIND_MOD
                && above.is_some_and(|a| engine::publish::path_key(a) == key)
        };
        return rows.iter().any(beside).then(|| base.display().to_string());
    }
    match rows.as_slice() {
        [(_, root)] => Some(root.clone()),
        _ => None,
    }
}

/// Review E (Task 17): a shape link to open (`MeshesModel::show_shape`), bound to the store it was asked on: a copy
/// id is local to its store.
struct ShapeRequest {
    store: Option<PathBuf>,
    copy_id: i64,
    block: u32,
    shape: Option<String>,
}

/// A shape link's copy, block or name is not in the current rows and shapes (ruling 3d-R4).
const SHAPE_GONE: &str = "That shape is no longer in the scan";
/// A shape link from another scan database than Meshes reads (ruling 3d-T17-3).
pub(crate) const OTHER_STORE_LINK: &str =
    "That mesh link came from another scan database than Meshes shows, so it opened nothing.";
/// A shape link while Meshes has no scan database (ruling 3d-T17-5).
pub(crate) const NO_STORE_LINK: &str =
    "Meshes has no scan database open, so that mesh link opened nothing.";
/// A shape link while the scan database could not be read: a failed open, reload or row read (ruling 3d-T17-1).
const UNREAD_LINK: &str = "The scan database could not be read, so that mesh link opened nothing.";
/// Every status line a shape link writes: a link that opens clears it.
const LINK_LINES: [&str; 4] = [SHAPE_GONE, OTHER_STORE_LINK, NO_STORE_LINK, UNREAD_LINK];

pub struct MeshesModel {
    pub picker: super::picker::Picker,
    pub store_path: Option<PathBuf>,
    pub target: Option<ScanTarget>,
    /// The folders and archives that the list on screen was scanned from, each with the one that wins first.
    #[cfg(feature = "physics")]
    scanned: (Vec<PathBuf>, Vec<PathBuf>),
    pub mods: Vec<ModRow>,
    /// What the list names as its scan; filled by `reload`, `None` while `mods` is empty.
    scan_source: Option<(ScanSource, String)>,
    /// The mod picker (Note GC): `None` is "Any mod" (the winners); `Some` lists that mod's copies (`nifs`).
    pub selected_mod: Option<i64>,
    /// The picked mod's NIF copies, winning or not.
    pub nifs: Arc<Vec<NifRow>>,
    pub filter: NifFilter,
    /// The search box: ASCII case-insensitive substring of the shown path (`\` or `/`) or of the mod name.
    pub search: String,
    /// Every path's game-winning copy with its mod, read off the UI thread after each scan or reload (Note GC).
    pub winners: Arc<Vec<NifEntry>>,
    /// Every copy that loses its path, with its own mod, read with `winners`.
    pub losers: Arc<Vec<NifEntry>>,
    /// The read of `winners` and `losers` in flight.
    rows_rx: Option<Receiver<RowsRead>>,
    /// `winners` and `losers` came from the latest reload's read, which succeeded (false while it is out).
    rows_current: bool,
    /// A NIF to select again once the rows a reload asked for land (it was selected in "Any mod").
    reselect: Option<i64>,
    /// Review E (Task 17): the latest shape link (`show_shape`) still waiting for current rows.
    shape_request: Option<ShapeRequest>,
    /// The texture chip: a texture path and the NIF paths whose shapes use it (`Store::users_of_texture`). The users
    /// are `None` while the store is unsettled (Note GC15): the chip waits for a completed scan and cuts nothing.
    pub tex_filter: Option<(String, Option<Arc<HashSet<String>>>)>,
    /// A scan runs, or the last one ended without completing: the store's origins may be disabled, so it reads empty
    /// (as `AppModel::scan_store_unsettled`; Note GC15). `unsettled_before` is the value before the running scan.
    store_unsettled: bool,
    unsettled_before: bool,
    /// How often the visible list was built (tests pin the cache with it, rule 9.2).
    #[cfg(feature = "test-hooks")]
    pub row_builds: u64,
    rows_cache: Option<RowsCache>,
    /// Note GH3: the opened texture folder (`AppModel.root`), set by the app each frame (`set_project_root`).
    project_root: Option<PathBuf>,
    /// Review E6: the root a project switch wanted while its session could not be saved (both saves failed); the
    /// session stays open until an edit or a call with another root tries again. None: no switch waits.
    pending_root: Option<Option<PathBuf>>,
    /// Attempts of the switch's two saves by sessions that ended (`switch_save_attempts_for_test` adds the open one).
    #[cfg(feature = "test-hooks")]
    switch_attempts_done: u32,
    /// Roots opened this session, each with its pill's on/off as it was left (the current root's is `project_on`).
    project_seen: HashMap<PathBuf, bool>,
    /// The This project pill is on.
    pub project_on: bool,
    /// The opened folder's output game paths with their PBR twins (`set_project_textures`), and their rev.
    project_tex: Option<(u64, Arc<HashSet<String>>)>,
    project_cache: Option<ProjectCache>,
    /// The one pill read running (Note GH3 fix round 2) and the inputs it reads for.
    project_read: Option<(ProjectCache, Receiver<ProjectAnswer>)>,
    /// How often the textures' match set or the pill's NIF set was built (tests pin the cache with it).
    #[cfg(feature = "test-hooks")]
    pub project_builds: u64,
    /// Tests: when set, each pill read waits on this lock before it reads (a held read).
    #[cfg(feature = "test-hooks")]
    pub project_gate: Option<Arc<std::sync::Mutex<()>>>,
    /// Tests: the pill reads alive now, and the textures rev of each read started.
    #[cfg(feature = "test-hooks")]
    pub project_alive: Arc<AtomicUsize>,
    #[cfg(feature = "test-hooks")]
    pub project_started: Vec<Option<u64>>,
    /// Copy id of the selected NIF row.
    pub selected_nif: Option<i64>,
    /// The selected row itself, kept apart from the lists (a new search replaces them).
    selected_info: Option<NifRow>,
    /// Shapes of the shown copy (`shown_copy`).
    pub shapes: Vec<ShapeView>,
    /// Game resolution of every texture path in `shapes`.
    pub resolved: HashMap<String, TexResolution>,
    /// Set when the selected NIF has a derived copy: the "In game | Source" toggle.
    pub pair: Option<CopyPair>,
    /// The selected NIF's copies the scan could not read, and why Edit's copy is one (`refresh_unreadable`).
    unreadable: Vec<i64>,
    edit_unreadable: Option<String>,
    /// The `error` that `choose_instance` set, which a valid choice takes away.
    source_error: Option<String>,
    pub view_source: bool,
    pub banner: Option<Banner>,
    /// A texture path and its users (NIF path, slot, shader kind), after a click on the path.
    pub tex_users: Option<(String, Vec<TexUser>)>,
    /// Winning plugin records that use the shown mesh (esp spec §4.2).
    pub plugin_uses: Vec<MeshUse>,
    /// The store's [`Store::plugins_unread`] as `plugin_uses` was read.
    pub plugins_unread: bool,
    /// A scan failed, so the records still stored may not fit what is on screen: not read until one completes.
    records_dropped: bool,
    /// The running scan's open replaced the store that the results on screen came from.
    store_replaced: bool,
    /// Note GO: each shape card's texture set pick (NIF block → TXST FormID); the slots are in the 3D view's spec.
    txst_picks: BTreeMap<u32, u32>,
    /// Database or scan errors; shown, never swallowed.
    pub error: Option<String>,
    pub dialog: Option<MeshesDialog>,
    /// The latest finished scan's report (this session only).
    pub report: Option<Report>,
    /// The latest scan to end returned a result (`report`). False after a pause, cancel, failure or panic: the
    /// store's origins may be outside the readable run, so the app does not re-read its mesh evidence.
    pub scan_completed: bool,
    /// The latest scan stopped before `begin_scan` (PGPatcher running, say): the store is as it was. Not for Busy:
    /// another scan is mid-flight.
    pub store_untouched: bool,
    /// (phase, done, total) of the running scan.
    pub progress: Option<(&'static str, usize, usize)>,
    /// The running scan phase's rate (Task 5's `Pace`); a new phase starts a new one.
    scan_pace: Option<crate::model::export::Pace>,
    pub status: String,
    /// The left column lists the selected NIF's shapes instead of the mods and meshes (owner, 2026-10-14).
    pub shapes_col: bool,
    /// Meshes UI T2: the shape card picked outside edit mode (block, name in the shown copy); Edit opens on it.
    pub card_sel: Option<(u32, Option<String>)>,
    /// Final review Minor 8: `shapes_col` before Edit locked it on Shapes; restored when the edit ends.
    pub shapes_col_before: Option<bool>,
    /// Meshes UI T8 (Note CZ25): each read NIF copy's per-shape Controllers lines (`nif_edit::card_ctrls` of its
    /// bytes), by copy id; empty when the file did not read or parse. Cleared by `reload` (after a scan).
    pub scan_ctrls: HashMap<i64, Arc<HashMap<u32, String>>>,
    /// The copy whose lines a worker thread is reading, and where it answers.
    ctrls_rx: Option<(i64, Receiver<HashMap<u32, String>>)>,
    /// Item 9: the texture paths listed here that are items of the open folder (path → item key); `SdcApp::route_3d`
    /// fills it each frame.
    pub folder_items: HashMap<String, String>,
    /// An "Open in Textures" click (an item key), taken by `SdcApp::route_3d`.
    pub open_in_textures: Option<String>,
    /// What `folder_items` was built from: the listed paths and the items revision.
    pub folder_items_for: (Vec<String>, u64),
    /// The 3D panel.
    pub v3: Viewport3d,
    /// The physics of the shown mesh, while its controls are open (Note QF).
    #[cfg(feature = "physics")]
    pub physics: Option<physics::Physics>,
    #[cfg(feature = "physics")]
    pub physics_setup: physics::Setup,
    /// The open NIF edit session (v2 A16), for the selected NIF.
    pub edit: Option<nif_edit::NifEdit>,
    /// The NIF list's edit chips, by data path: read from the edit mod after a scan, then kept current by the session.
    pub doc_badges: HashMap<String, export::DocBadge>,
    /// The Textures export folder (`AppModel::export_root`) when the Textures side has one, set by the app each frame
    /// through `set_nif_export_root`; the NIF export goes there. None: an edit autosaves to the app's folder and its
    /// export is blocked (Note GD5; CI29's `<mods>\sdc NIF Edits` default is gone).
    pub nif_export_root: Option<PathBuf>,
    /// The project files the skin card has picked, by path: each state a path was seen in (folder, size, time).
    skin_files: HashMap<String, Vec<(PathBuf, u64, Option<std::time::SystemTime>)>>,
    /// Note SJ: the export's folder guard, set by the app right before a NIF export.
    pub export_guard: Option<engine::api::FolderGuard>,
    /// Note GD5: lines for the app's Messages (an export folder change); the app moves them there each frame.
    pub messages: Vec<String>,
    /// Note GD2: the edit panel's Review… was clicked; the app opens Review (`SdcApp::update`).
    pub open_review_request: bool,
    /// Note GH9: the 3D view's `Export this NIF` wrote (or skipped) the open edit; the app moves it to
    /// `AppModel::nif_export_result` (Messages, toast, export notes).
    pub quick_export_result: Option<Result<usize, String>>,
    /// Note PV: `Export this NIF` was clicked on the edit of this data path; the app checks the project, then carries it
    /// out (`take_quick_export_request`).
    pub(super) quick_export_request: Option<String>,
    /// Note GH9: the 3D menu's `Choose export folder…` was clicked; the app opens the header's picker.
    pub pick_export_folder_request: bool,
    /// The edit footer's Show in Explorer: the draft to select; the app reveals it (`AppModel::reveal`).
    pub reveal_request: Option<PathBuf>,
    /// Note GH9: a texture export runs (set by the app each frame); `Export this NIF` waits for it.
    pub export_running: bool,
    /// Note PV: `AppModel::nif_export_hold` (set by the app each frame).
    pub export_hold: Option<String>,
    /// Why no export folder can be chosen now (set by the app each frame).
    pub export_folder_off: Option<&'static str>,
    /// Note GD18: the edit panel's Diff view, set by `show_nif_diff`: the NIF's data path and `nif_diff`'s lines.
    pub nif_diff_view: Option<(String, Vec<String>)>,
    /// Note GD2: Review's Keep / Overwrite answers by lowercase data path, with the hash each was given for.
    nif_answers: HashMap<String, (export::GuardChoice, [u8; 32])>,
    /// Note LY: the NIF exports refused since the app last took them (`take_nif_refused`), each an
    /// `ExportOutcome::Foreign`, for the not-written list.
    nif_refused: Vec<export::ExportOutcome>,
    /// FS-C122 F4: the export paths of the NIFs written since the app last took them (`take_nif_written`), so the
    /// not-written list drops their rows by exact path.
    nif_written: Vec<PathBuf>,
    /// Note OS: (data path, export path) of each listed NIF that another program made during a run.
    nif_made_in_run: Vec<(String, PathBuf)>,
    /// Record backups named when Review opened, consumed when their pre-record succeeds.
    move_aside_shown: HashMap<String, PathBuf>,
    /// A Review or immediate export has captured its names. Closing Review clears them.
    move_asides_frozen: bool,
    /// Note KG: the edits that are saved and closed with something to export, by `badge_key`. Never the open one.
    closed: std::collections::BTreeMap<String, nif_edit::ClosedEdit>,
    /// Note GD2: each export path's state for its Review row (it reads the disk).
    foreign_cache: std::cell::RefCell<nif_edit::ForeignCache>,
    /// H23: the edit panel's pass marker, and the review fact the running pass's row published for it (Note IX).
    review_pass: Option<Arc<nif_edit::PassMarker>>,
    review_fact: std::cell::RefCell<Option<nif_edit::ReviewFact>>,
    /// Note GD1: a worklist fix's tab and field for the edit panel, taken when it draws.
    pub nif_tab: Option<(NifTab, Option<nif::fields::Field>)>,
    /// `nif_problems` without an edit: one `Arc`, so a cache keyed on it holds.
    no_problems: Arc<Vec<NifProblem>>,
    /// Process lister for the PGPatcher gate; tests replace it.
    pub procs: fn() -> Vec<String>,
    settings: MeshesSettings,
    settings_changed: bool,
    activated: bool,
    /// The profiles of the chosen MO2 instance (Note AM), read when the instance is set.
    profiles: Vec<String>,
    store: Option<Store>,
    /// A scan the UI asked for; `app.rs` drains it with `take_request` and starts it.
    request: bool,
    cancel: Option<Arc<AtomicBool>>,
    tx: Sender<WorkerMsg>,
    rx: Receiver<WorkerMsg>,
    /// v2 B8 fix F2: the PGPatcher JSON In game reads, for one scan target and scan; it outlives edit sessions.
    pub pg: Option<pg_entries::PgJson>,
    /// JSON reads started so far (each is a new generation of the cached In game rows).
    pub pg_reads: u64,
    /// Completed scans so far: a rescan reads the JSON again and drops the cached In game rows (fix F5).
    pub(crate) mods_rev: u64,
    /// Origin name to the kind of its first exact entry in `mods` (what a row's BSA or game Data chip reads), derived
    /// and empty origins included. Filled by `set_mods` with `mods_rev` (Note IX); first exact name wins, as the scan
    /// it replaces did.
    mod_kinds: HashMap<String, i32>,
    scan_rev: u64,
    /// H19: the store's presence answers for the simulation and the missing-file check (`pg_entries::Presence`).
    presence: pg_entries::Presence,
    /// Where `mod_name` found its last answer.
    mod_at: std::cell::Cell<usize>,
    pub(crate) texture_mode: Option<super::ModeKey>,
    /// The MO2 look kept while drafts wait, with its folder, scan target and texture mode.
    mo2_kept: Option<KeptLook>,
    #[cfg(feature = "test-hooks")]
    mo2_reads: std::cell::Cell<usize>,
}

impl MeshesModel {
    /// Completed scans so far.
    pub fn scan_rev(&self) -> u64 {
        self.scan_rev
    }

    /// No store, no source, nothing detected: for tests and before the view is first opened.
    pub fn empty() -> MeshesModel {
        let mut m = MeshesModel::new(None, MeshesSettings::default());
        m.procs = no_procs;
        m
    }

    pub fn new(store_path: Option<PathBuf>, settings: MeshesSettings) -> MeshesModel {
        let (tx, rx) = channel();
        MeshesModel {
            picker: super::picker::Picker::default(),
            store_path,
            target: None,
            mods: vec![],
            scan_source: None,
            #[cfg(feature = "physics")]
            scanned: Default::default(),
            selected_mod: None,
            nifs: Arc::default(),
            filter: NifFilter::All,
            search: String::new(),
            winners: Arc::default(),
            losers: Arc::default(),
            rows_rx: None,
            rows_current: false,
            reselect: None,
            shape_request: None,
            tex_filter: None,
            store_unsettled: false,
            unsettled_before: false,
            #[cfg(feature = "test-hooks")]
            row_builds: 0,
            rows_cache: None,
            project_root: None,
            pending_root: None,
            #[cfg(feature = "test-hooks")]
            switch_attempts_done: 0,
            project_seen: HashMap::new(),
            project_on: false,
            project_tex: None,
            project_cache: None,
            project_read: None,
            #[cfg(feature = "test-hooks")]
            project_builds: 0,
            #[cfg(feature = "test-hooks")]
            project_gate: None,
            #[cfg(feature = "test-hooks")]
            project_alive: Arc::default(),
            #[cfg(feature = "test-hooks")]
            project_started: vec![],
            selected_nif: None,
            selected_info: None,
            shapes: vec![],
            resolved: HashMap::new(),
            pair: None,
            unreadable: vec![],
            edit_unreadable: None,
            source_error: None,
            view_source: false,
            banner: None,
            tex_users: None,
            plugin_uses: vec![],
            plugins_unread: false,
            records_dropped: false,
            store_replaced: false,
            txst_picks: BTreeMap::new(),
            error: None,
            dialog: None,
            report: None,
            scan_completed: false,
            store_untouched: false,
            progress: None,
            scan_pace: None,
            status: String::new(),
            shapes_col: false,
            card_sel: None,
            shapes_col_before: None,
            scan_ctrls: HashMap::new(),
            ctrls_rx: None,
            folder_items: HashMap::new(),
            open_in_textures: None,
            folder_items_for: (vec![], u64::MAX),
            v3: Viewport3d::new(),
            #[cfg(feature = "physics")]
            physics: None,
            #[cfg(feature = "physics")]
            physics_setup: physics::Setup::default(),
            edit: None,
            doc_badges: HashMap::new(),
            nif_export_root: None,
            skin_files: HashMap::new(),
            export_guard: None,
            messages: vec![],
            open_review_request: false,
            quick_export_result: None,
            quick_export_request: None,
            pick_export_folder_request: false,
            export_folder_off: None,
            reveal_request: None,
            export_running: false,
            export_hold: None,
            nif_diff_view: None,
            nif_answers: HashMap::new(),
            nif_refused: vec![],
            nif_written: vec![],
            nif_made_in_run: vec![],
            move_aside_shown: HashMap::new(),
            move_asides_frozen: false,
            closed: Default::default(),
            foreign_cache: Default::default(),
            review_pass: None,
            review_fact: Default::default(),
            nif_tab: None,
            no_problems: Arc::default(),
            procs: system_procs,
            settings,
            settings_changed: false,
            activated: false,
            profiles: vec![],
            store: None,
            request: false,
            cancel: None,
            tx,
            rx,
            pg: None,
            pg_reads: 0,
            mods_rev: 0,
            mod_kinds: HashMap::new(),
            scan_rev: 0,
            presence: Default::default(),
            texture_mode: None,
            mo2_kept: None,
            mod_at: Default::default(),
            #[cfg(feature = "test-hooks")]
            mo2_reads: Default::default(),
        }
    }

    /// First time the view is shown: detect an MO2 launch (plan 02 §1.2) and open the store.
    pub fn activate(&mut self) {
        if self.activated {
            return;
        }
        self.activate_with(detect_mo2());
    }

    /// `activate` with the MO2 detection result given: `(instance root, its selected profile)`.
    pub fn activate_with(&mut self, detected: Option<(PathBuf, String)>) {
        if self.activated {
            return;
        }
        self.activated = true;
        let s = &self.settings;
        self.target = match (&s.instance, &s.profile, &s.folder) {
            (Some(root), Some(profile), _) => Some(ScanTarget::Mo2 {
                root: root.clone(),
                profile: profile.clone(),
            }),
            (_, _, Some(f)) => Some(ScanTarget::Folder(f.clone())),
            _ => None,
        };
        if let Some((root, profile)) = detected {
            if s.instance.as_ref() != Some(&root) && s.folder.is_none() {
                self.dialog = Some(MeshesDialog::Mo2 { root, profile });
            }
        }
        self.read_profiles();
        if let Some(p) = self.store_path.clone() {
            match Store::open(&p) {
                Ok(store) => {
                    self.store = Some(store);
                    self.presence.clear();
                    self.reload();
                }
                Err(e) => self.error = Some(db_err(format!("{}: {e}", p.display()))),
            }
        }
    }

    /// "Use this instance" in the MO2 dialog.
    pub fn dialog_use(&mut self) {
        if let Some(MeshesDialog::Mo2 { root, profile }) = self.dialog.take() {
            self.use_instance(root, profile);
        }
    }

    pub fn use_instance(&mut self, root: PathBuf, profile: String) {
        self.dialog = None;
        self.clear_source_error();
        self.settings.instance = Some(root.clone());
        self.settings.profile = Some(profile.clone());
        self.settings.folder = None;
        self.settings_changed = true;
        self.target = Some(ScanTarget::Mo2 { root, profile });
        self.read_profiles();
        self.refresh_doc_badges();
    }

    /// The profiles of the chosen instance: folders under its profiles folder that hold a `modlist.txt`, by name.
    pub fn profiles(&self) -> &[String] {
        &self.profiles
    }

    fn read_profiles(&mut self) {
        let mut unread = None;
        let profiles = match &self.target {
            Some(ScanTarget::Mo2 { root, profile }) => Instance::load(root, Some(profile))
                .or_else(|_| Instance::load(root, None))
                .map_err(|e| unread = Some((root.clone(), e.to_string())))
                .ok()
                .and_then(|i| std::fs::read_dir(i.profiles).ok())
                .map(|rd| {
                    let mut v: Vec<String> = rd
                        .flatten()
                        .filter(|e| e.path().join("modlist.txt").is_file())
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect();
                    v.sort_by_key(|s| s.to_lowercase());
                    v
                })
                .unwrap_or_default(),
            _ => vec![],
        };
        self.profiles = profiles;
        if let Some((root, why)) = unread {
            self.instance_unreadable(&root, why);
        }
    }

    /// What the scan reads, in words (the MO2… button's hover text).
    pub fn source_text(&self) -> String {
        match &self.target {
            Some(ScanTarget::Mo2 { root, profile }) => {
                format!("MO2 instance {}, profile {profile}", root.display())
            }
            Some(ScanTarget::Folder(f)) => format!("Folder {}", f.display()),
            None => "No source chosen".into(),
        }
    }

    /// "Choose instance…": an MO2 instance folder (with `ModOrganizer.ini`), its selected profile.
    pub fn choose_instance(&mut self, root: PathBuf) {
        let why = match Instance::load(&root, None) {
            Ok(inst) => return self.use_instance(root, inst.profile),
            Err(e) => e.to_string(),
        };
        self.instance_unreadable(&root, why);
    }

    fn instance_unreadable(&mut self, root: &Path, why: String) {
        let ini = root.join("ModOrganizer.ini").is_file();
        let root = root.display().to_string();
        let text = match ini {
            false => format!("{root} has no ModOrganizer.ini. Choose the folder of the MO2 instance: the one that holds that file."),
            true if why.contains(&root) => why,
            true => format!("{root}: {why}"),
        };
        self.source_error = Some(text.clone());
        self.error = Some(text);
    }

    /// Takes the message about a wrong folder away; any other error stays.
    fn clear_source_error(&mut self) {
        let old = self.source_error.take();
        if old.is_some() && self.error == old {
            self.error = None;
        }
    }

    /// "Open a folder instead": one folder scanned as a single mod.
    pub fn use_folder(&mut self, folder: PathBuf) {
        self.dialog = None;
        self.clear_source_error();
        self.settings.instance = None;
        self.settings.profile = None;
        self.settings.folder = Some(folder.clone());
        self.settings_changed = true;
        self.target = Some(ScanTarget::Folder(folder));
        self.profiles.clear();
    }

    /// The `[meshes]` settings when they changed since the last call (`app.rs` saves them in `gui.toml`).
    pub fn take_settings(&mut self) -> Option<MeshesSettings> {
        std::mem::take(&mut self.settings_changed).then(|| self.settings.clone())
    }

    pub fn request_scan(&mut self) {
        self.request = true;
    }

    pub fn take_request(&mut self) -> bool {
        std::mem::take(&mut self.request)
    }

    /// List caption formatted when the scan store is reloaded.
    pub(crate) fn scan_source_line(&self) -> &str {
        self.scan_source.as_ref().map_or("", |(_, text)| text)
    }

    /// The scan the list comes from, if one has been loaded.
    pub fn scan_source(&self) -> Option<&ScanSource> {
        self.scan_source.as_ref().map(|(source, _)| source)
    }

    pub fn scanning(&self) -> bool {
        self.cancel.is_some()
    }

    /// Tests: a scan ends with `r`, for the failures no fixture can bring about.
    #[cfg(feature = "test-hooks")]
    pub fn finish_scan_for_test(&mut self, r: Result<Report, ScanError>) {
        self.finished(r);
    }

    /// Tests: the next `poll` takes `msg` as a worker's.
    #[cfg(feature = "test-hooks")]
    pub fn send_for_test(&self, msg: WorkerMsg) {
        let _ = self.tx.send(msg);
    }

    /// Tests: show or hide the running-scan state without a scan thread racing the frame.
    #[cfg(feature = "test-hooks")]
    pub fn set_scanning_for_test(&mut self, on: bool) {
        self.cancel = on.then(|| Arc::new(AtomicBool::new(false)));
    }

    /// No scan runs and the store is not unsettled (a cancelled or failed scan left origins disabled): reads that
    /// click-handlers start are meaningful only then (Notes GC14, GC15, GC19, GQ4).
    pub fn store_settled(&self) -> bool {
        !self.scanning() && !self.store_unsettled
    }

    /// A scan phase reported `done` of `total` at `now`. Each newly done item is one finish for the phase's `Pace`;
    /// a new phase (or a count that went back) starts a fresh one, so its ETA waits for the `Pace` minimums again.
    pub fn scan_progressed(
        &mut self,
        phase: &'static str,
        done: usize,
        total: usize,
        now: Instant,
    ) {
        let prev = match self.progress {
            Some((p, d, _)) if p == phase && d <= done && self.scan_pace.is_some() => d,
            _ => {
                self.scan_pace = Some(crate::model::export::Pace::new(now));
                0
            }
        };
        if let Some(pace) = &mut self.scan_pace {
            for _ in prev..done {
                pace.finished(now);
            }
        }
        self.progress = Some((phase, done, total));
    }

    /// The running phase's ETA, by Task 5's `Pace` rules (`None` until enough samples exist).
    pub fn scan_eta(&self, now: Instant) -> Option<Duration> {
        let (_, done, total) = self.progress?;
        self.scan_pace.as_ref()?.eta(done, total, now)
    }

    /// The scan row's bar text: `phase done/total`, then ` · ETA m:ss` once there is one.
    pub fn scan_line(&self, now: Instant) -> Option<String> {
        let (phase, done, total) = self.progress?;
        use std::fmt::Write as _;
        let mut s = format!("{phase} {done}/{total}");
        if let Some(eta) = self.scan_eta(now) {
            let _ = write!(s, " · ETA {}", crate::model::export::fmt_duration(eta));
        }
        Some(s)
    }

    /// Start the scan on a worker. Nothing is read from the store until it ends (`begin_scan` disables every origin).
    pub fn start(&mut self) {
        if self.scanning() {
            return;
        }
        let Some(db) = self.store_path.clone() else {
            self.error = Some("No scan database location (%LOCALAPPDATA% is not set).".into());
            return;
        };
        let source = match &self.target {
            None => {
                self.error = Some("Choose an MO2 instance or a folder first.".into());
                return;
            }
            // The scan refuses it too; asked here, no list is held back while a worker finds that out.
            Some(ScanTarget::Folder(f)) if !f.is_dir() => {
                self.error = Some(format!("Scan failed: {} is not there", f.display()));
                return;
            }
            Some(ScanTarget::Folder(f)) => Source::Folder(f.clone()),
            Some(ScanTarget::Mo2 { root, profile }) => match Instance::load(root, Some(profile)) {
                Ok(inst) => Source::Mo2(inst),
                Err(e) => {
                    self.error = Some(format!("{}: {e}", root.display()));
                    return;
                }
            },
        };
        self.error = None;
        self.store_replaced = false;
        // A retry says nothing about PGPatcher until it knows: the pause's banner and its Retry go.
        if self.banner == Some(Banner::PgpRunning) {
            self.banner = None;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        (self.unsettled_before, self.store_unsettled) = (self.store_unsettled, true);
        self.presence.clear(); // the scan disables every origin
                               // Note GC14: a row read still out may read the origins this scan disables; its answer is dropped, and the
                               // lists on screen stay until the scan ends.
        self.rows_rx = None;
        self.v3.set_profiles_paused(true);
        // Note GQ4: so is a pill read still out (its answer would be the disabled store's).
        self.project_read = None;
        self.progress = Some(("starting", 0, 0));
        self.status = "Scanning…".into();
        start_scan(source, db, self.procs, self.tx.clone(), cancel);
    }

    pub fn cancel_scan(&self) {
        if let Some(c) = &self.cancel {
            c.store(true, Ordering::Relaxed);
        }
    }

    /// Drain worker messages. True when anything changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = self.v3.poll();
        changed |= self.poll_pg();
        changed |= self.poll_project();
        if self.rows_loading() {
            changed |= !self.poll_rows();
        }
        for d in self.picker.take() {
            changed = true;
            if let Some(p) = d.path {
                match d.purpose {
                    PickerPurpose::ChooseMo2 => {
                        self.dialog = None;
                        self.choose_instance(p);
                    }
                    _ => self.use_folder(p),
                }
            }
        }
        while let Ok(msg) = self.rx.try_recv() {
            changed = true;
            match msg {
                WorkerMsg::ScanProgress { done, total, phase } => {
                    self.scan_progressed(phase, done, total, Instant::now())
                }
                WorkerMsg::StoreReplaced => {
                    self.store_replaced = true;
                    self.drop_plugin_results();
                }
                WorkerMsg::Scanned(r) => self.finished(r),
                WorkerMsg::Panicked { message, .. } => {
                    self.presence.clear();
                    self.store_unsettled = true;
                    self.scan_completed = false;
                    self.store_untouched = false;
                    self.cancel = None;
                    self.progress = None;
                    self.status.clear();
                    self.error = Some(format!("internal error in the scan: {message}"));
                    self.drop_plugin_results();
                }
                _ => {}
            }
        }
        self.split_supplied();
        changed |= self.load_closed(Some(std::time::Duration::from_millis(4)), true);
        changed
    }

    /// Note GH1: on Edited source, the report's missing paths PGPatcher supplies move to `supplied_textures` (one
    /// weak line), and back when they no longer are. Before `app.rs`'s `route_3d`, which indexes `missing_textures`.
    fn split_supplied(&mut self) {
        let set = match &self.edit {
            Some(e) if self.view_source => &e.pg_supplied[..],
            _ => &[],
        };
        let Some(r) = self.v3.report.as_mut() else {
            return;
        };
        if r.missing_textures.iter().all(|t| !set.contains(t))
            && r.supplied_textures.iter().all(|t| set.contains(t))
        {
            return; // already split (the usual frame)
        }
        let all = std::mem::take(&mut r.missing_textures)
            .into_iter()
            .chain(std::mem::take(&mut r.supplied_textures));
        (r.supplied_textures, r.missing_textures) = all.partition(|t| set.contains(t));
    }

    fn finished(&mut self, r: Result<Report, ScanError>) {
        self.presence.clear(); // success, failure, cancel or a pause: the scan may have changed the store
                               // A scan that stopped before `begin_scan` (PGPatcher running, say) left the store as it was (Note CW2).
        self.store_unsettled = match &r {
            Ok(_) => false,
            Err(ScanError::PgpRunning | ScanError::NotStarted(_)) => {
                self.unsettled_before || self.store_replaced
            }
            Err(_) => true,
        };
        self.cancel = None;
        self.progress = None;
        self.v3.set_profiles_paused(self.store_unsettled);
        self.scan_completed = r.is_ok();
        self.store_untouched = false;
        match r {
            Ok(report) => {
                self.records_dropped = false;
                self.scan_rev += 1;
                self.status = report_summary(&report);
                let incomplete = report
                    .pgp
                    .iter()
                    .find(|p| p.state == DerivedState::Incomplete)
                    .map(|p| p.name.clone());
                self.report = Some(report);
                // The open at start may have failed: the scan that just ran made the database readable.
                if self.store.is_none() {
                    if let Some(p) = &self.store_path {
                        match Store::open(p) {
                            Ok(store) => self.store = Some(store),
                            Err(e) => self.error = Some(db_err(format!("{}: {e}", p.display()))),
                        }
                    }
                }
                self.reload();
                let tainted = self.report.as_ref().is_some_and(|r| r.tainted);
                self.banner = if tainted {
                    Some(Banner::PgpRunning)
                } else {
                    incomplete.map(Banner::PgpIncomplete)
                };
            }
            Err(ScanError::PgpRunning) => {
                self.store_untouched = !self.store_replaced;
                self.status = "Scan paused: PGPatcher is running.".into();
                self.banner = Some(Banner::PgpRunning);
            }
            Err(ScanError::Cancelled) => {
                // The store keeps every origin outside the readable run until a scan completes: lists read now
                // would be empty, so the ones on screen stay until the next scan.
                self.status =
                    "Scan cancelled. The lists are from before; scan again to refresh them.".into();
            }
            Err(e) => {
                self.store_untouched = matches!(e, ScanError::NotStarted(_));
                // Else the scan may have replaced the meshes and taken the records with them. Busy says nothing of what
                // the other scan will leave, and this one changed nothing.
                if !self.store_untouched && !matches!(e, ScanError::Busy) {
                    self.drop_plugin_results();
                }
                self.status.clear();
                self.error = Some(format!("Scan failed: {e}"));
            }
        }
        // A settled store again without a completed scan (a PGPatcher pause): a chip that went pending reads its
        // users now (Note GC20). After a completed scan the reload has read them.
        if !self.store_unsettled {
            if self.store_untouched {
                self.v3
                    .read_profiles(self.store_path.as_deref(), &self.shapes);
            }
            self.refresh_unreadable(); // the export folder may have changed meanwhile
            if let Some((t, None)) = &self.tex_filter {
                let t = t.clone();
                self.set_tex_filter(Some(t));
            }
        }
        // A pause after `start` dropped a row read: the rows on screen are older than the store's, so read them again
        // before anything is selected from them.
        if !self.store_unsettled
            && !self.rows_current
            && !self.rows_loading()
            && self.store.is_some()
        {
            self.read_rows();
        }
        // No new read (the scan did not complete): the NIF a reload held is looked for in the lists on screen, if the
        // store is settled again (a PGPatcher pause); else it stays held. So is a shape link, on rows still current.
        if !self.rows_loading() {
            self.apply_reselect();
            self.take_shape_request();
        }
    }

    /// Drops what came from the plugin records, for a scan that did not finish: what is on screen may not be its own.
    fn drop_plugin_results(&mut self) {
        self.records_dropped = true;
        self.plugin_uses.clear();
        self.plugins_unread = true;
        if let Some(r) = &mut self.report {
            r.plugins = None;
        }
        // A picked texture set has no list to change it from any more.
        self.drop_txst_picks();
    }

    /// Takes every picked texture set off the cards and out of the picture, at rest or in motion.
    fn drop_txst_picks(&mut self) {
        self.txst_picks.clear();
        // The picture itself is asked: a failed shape read leaves it with a set that no pick names.
        let worn = match self.v3.content() {
            Some(Content::Mesh(spec)) => !spec.txst.is_empty(),
            #[cfg(feature = "physics")]
            _ => self.moving_mesh().is_some_and(|s| !s.txst.is_empty()),
            #[cfg(not(feature = "physics"))]
            _ => false,
        };
        if !worn {
            return;
        }
        #[cfg(feature = "physics")]
        self.close_physics();
        if let Some(Content::Mesh(spec)) = self.v3.content() {
            let mut spec = (**spec).clone();
            spec.txst.clear();
            self.v3
                .set_content(Some(Content::Mesh(Arc::new(spec))), true);
            self.v3
                .read_profiles(self.store_path.as_deref(), &self.shapes);
        }
    }

    /// Takes `mods` as the list (what `reload` does with the store's): the one place `mods_rev` advances and the
    /// origin index is rebuilt. Assigning `mods` directly leaves both as they were.
    pub fn set_mods(&mut self, mods: Vec<ModRow>) {
        let mut kinds = HashMap::with_capacity(mods.len());
        for r in &mods {
            kinds.entry(r.name.clone()).or_insert(r.kind);
        }
        self.mod_kinds = kinds;
        self.mods = mods;
        self.mods_rev += 1;
    }

    /// The kind of the first origin named exactly `name` (any origin, as `Store::mods` lists them), for a row's chip.
    pub fn mod_kind(&self, name: &str) -> Option<i32> {
        #[cfg(feature = "test-hooks")]
        MOD_KIND_PROBES.with(|n| n.set(n.get() + 1));
        self.mod_kinds.get(name).copied()
    }

    /// Reads the mod list again and the list's rows (on a worker), and keeps the picked mod when it is still there,
    /// holds NIFs and is not PGPatcher-derived. The selected NIF is selected again when it is still listed.
    pub fn reload(&mut self) {
        self.v3.refresh_profiles();
        self.rows_current = false; // the store changed under the rows on hand
        self.presence.clear();
        self.drop_foreign_request();
        let Some(read) = self.store.as_ref().map(Store::mods) else {
            return;
        };
        #[cfg(feature = "physics")]
        let read = read.and_then(|mods| {
            if let Some(store) = &self.store {
                self.scanned = store.load_order()?;
            }
            Ok(mods)
        });
        match read {
            Ok(mods) => self.set_mods(mods),
            Err(e) => {
                self.error = Some(db_err(e));
                self.take_shape_request(); // no rows will be read: a waiting link says so
                return;
            }
        }
        let Some(store) = &self.store else {
            return;
        };
        self.scan_source = (!self.mods.is_empty())
            .then(|| ScanSource {
                root: scan_root(store),
                written: self.store_path.as_deref().and_then(scan_written),
            })
            .map(|source| {
                let text = source_line(&source);
                (source, text)
            });
        self.refresh_doc_badges();
        self.refresh_placement();
        self.scan_ctrls.clear(); // the files may have changed too (T8)
        self.ctrls_rx = None; // a read of the old file would land its lines (Note GQ4)
        self.read_rows();
        // The texture's users may have changed too.
        let tex = self.tex_filter.as_ref().map(|(t, _)| t.clone());
        if tex.is_some() {
            self.set_tex_filter(tex);
        }
        let keep = self.selected_mod.filter(|id| {
            self.mods
                .iter()
                .any(|m| m.id == *id && !m.derived && m.nifs > 0)
        });
        // A NIF an earlier reload still holds (its rows never landed) counts as the selection.
        let nif = self.selected_nif.or(self.reselect.take());
        // Ruling E6-C: an open edit that may not end keeps its NIF selected; the mod list and rows are read again
        let had_edit = self.edit.is_some();
        let ended = self.clear_nif();
        if !ended {
            // The mesh stays, but its records are the new scan's.
            // Its own path: the rows may not list the mesh just now.
            if let Some(path) = self.edit.as_ref().map(|e| e.data_path.clone()) {
                self.read_plugin_uses(Some(&path));
            }
            self.v3
                .read_profiles(self.store_path.as_deref(), &self.shapes);
        } else if had_edit {
            self.refresh_doc_badges(); // Note KG: the edit just closed is judged by the new scan too
        }
        match keep {
            Some(id) => {
                self.select_mod(id);
                if !ended {
                    return;
                }
                // Note IW5: the picker only hides rows, so the NIF stays selected even when this mod does not hold it.
                // The mod's fresh list holding it selects now (the Shapes column stays open); else it waits for the rows
                // (`apply_reselect`, Note GQ4 while the store is unsettled).
                match nif {
                    Some(c) if self.store_settled() && self.nifs.iter().any(|n| n.copy_id == c) => {
                        self.select_row(c, false); // a reselect: a waiting shape link stays
                    }
                    _ => self.reselect = nif,
                }
            }
            // Any mod, or a picked mod that is gone: the picker's own path back, then the NIF waits for the rows.
            None => {
                self.any_mod();
                if ended {
                    self.reselect = nif;
                }
            }
        }
    }

    /// Reads every winner and losing copy on a worker thread, from a read-only connection (Note GC: about 100 ms
    /// for 100k paths, too long for a frame). `poll_rows` takes the answer.
    fn read_rows(&mut self) {
        let Some(db) = self.store_path.clone() else {
            return;
        };
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let r = Store::open_read_only(&db)
                .and_then(|s| Ok((s.winners()?, s.losers()?)))
                .map_err(db_err);
            let _ = tx.send(r); // a newer read replaced this one: nobody listens
        });
        self.rows_rx = Some(rx);
    }

    /// Takes a finished row read. True while one is still running, so the caller repaints. A shape link waiting for
    /// rows is opened after a read that succeeded, and dropped with a status line after one that failed or stopped
    /// (the database error stays).
    pub fn poll_rows(&mut self) -> bool {
        let Some(rx) = &self.rows_rx else {
            return false;
        };
        match rx.try_recv() {
            Ok(Ok((winners, losers))) => {
                self.winners = Arc::new(winners);
                self.losers = Arc::new(losers);
                self.rows_current = true;
                // A failed leave keeps the live edit and its preview (the edit may have closed since). Its scan details
                // still follow the new rows.
                if let Some(copy) = self.selected_nif.filter(|_| self.store_settled()) {
                    self.selected_info = self.find_row(copy).cloned();
                    match self.find_pair(copy) {
                        Ok(pair) => self.pair = pair,
                        Err(e) => self.error = Some(e),
                    }
                    self.refresh_unreadable();
                }
            }
            Ok(Err(e)) => {
                self.error = Some(e);
                self.reselect = None; // Note IW5: the rows on hand are from before the scan, not a list to select from
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return true,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.error = Some(db_err("reading the mesh list stopped"));
                self.reselect = None;
            }
        }
        self.rows_rx = None;
        self.apply_reselect();
        self.take_shape_request();
        false
    }

    /// Selects again the NIF a reload held, once it is listed; never while a scan runs or the store is unsettled,
    /// where its details would read disabled origins (Note GC14, GC19). The next completed scan's reload takes it.
    fn apply_reselect(&mut self) {
        if self.scanning() || self.store_unsettled {
            return;
        }
        if let Some(c) = self.reselect.take() {
            if self.selected_nif.is_none() && self.find_row(c).is_some() {
                self.select_row(c, false); // not `select_nif`: a waiting shape link is no older pick than this
            }
        }
    }

    /// The rows a reload asked for have not landed yet ("Reading the scan…").
    pub fn rows_loading(&self) -> bool {
        self.rows_rx.is_some()
    }

    /// Tests: a row read in flight that answers when the test sends on the returned channel.
    #[cfg(feature = "test-hooks")]
    pub fn hold_rows_read(&mut self) -> Sender<RowsRead> {
        let (tx, rx) = channel();
        self.rows_rx = Some(rx);
        self.rows_current = false;
        tx
    }

    /// Clears the selected NIF and its details; false (nothing cleared) when its open edit may not end (ruling E6-C).
    fn clear_nif(&mut self) -> bool {
        if !self.drop_edit() {
            return false;
        }
        #[cfg(feature = "physics")]
        {
            self.physics = None;
        }
        self.selected_nif = None;
        self.selected_info = None;
        self.card_sel = None;
        self.shapes.clear();
        self.resolved.clear();
        self.pair = None;
        self.unreadable.clear();
        self.edit_unreadable = None;
        self.view_source = false;
        self.tex_users = None;
        self.plugin_uses.clear();
        self.v3.set_mesh(None);
        true
    }

    /// Picks a mod: the list shows its NIF copies, winning or not. A PGPatcher-derived mod is never picked: its
    /// meshes show through their source mods. The selected NIF stays (rule 6.1: the picker only hides rows).
    pub fn select_mod(&mut self, id: i64) {
        if self.mods.iter().any(|r| r.id == id && r.derived) {
            return;
        }
        self.selected_mod = Some(id);
        if let Some(store) = &self.store {
            match store.nifs_of(id) {
                Ok(n) => self.nifs = Arc::new(n),
                Err(e) => {
                    self.nifs = Arc::default();
                    self.error = Some(db_err(e));
                }
            }
        }
    }

    /// "Any mod": the list shows every path's winner again (the selected NIF's details stay).
    pub fn any_mod(&mut self) {
        self.selected_mod = None;
        self.nifs = Arc::default();
        // Every row wins here, so the Wins chip is hidden: a hidden chip left on would only confuse.
        if self.filter == NifFilter::Wins {
            self.filter = NifFilter::All;
        }
    }

    /// The texture chip: `Some(texture path)` cuts the list to the meshes whose shapes use it (one store read, on the
    /// path index); `None` (its ✕) clears it. Hides rows only: the selection stays (rule 6.1). While the store is
    /// unsettled the users are not read (they would read empty): the chip waits, and the reload of the next completed
    /// scan reads them (Note GC15).
    pub fn set_tex_filter(&mut self, tex: Option<String>) {
        let Some(t) = tex else {
            self.tex_filter = None;
            return;
        };
        if self.store_unsettled {
            self.tex_filter = Some((t, None));
            return;
        }
        let users = match self.store.as_ref().map(|s| s.users_of_texture(&t)) {
            Some(Ok(u)) => u.into_iter().map(|(nif, ..)| nif).collect(),
            Some(Err(e)) => {
                self.error = Some(db_err(e));
                HashSet::new()
            }
            None => HashSet::new(),
        };
        self.tex_filter = Some((t, Some(Arc::new(users))));
    }

    /// "Show in Meshes" (texture settings panel): the list shows exactly the meshes that use `tex`. The picker goes back
    /// to "Any mod", the search and the chips are cleared, and the list replaces the shapes unless Edit holds them.
    /// The selection stays (rule 6.1).
    pub fn show_texture(&mut self, tex: String) {
        self.any_mod();
        self.search.clear();
        self.filter = NifFilter::All;
        self.shapes_col &= self.edit.is_some();
        self.project_on = false; // the This project pill would hide the users in other mods
        self.set_tex_filter(Some(tex));
    }

    /// The rows of "Any mod": the losing copies under Overridden, else every path's winner.
    fn any_rows(&self) -> &[NifEntry] {
        match self.filter {
            NifFilter::Overridden => &self.losers,
            _ => &self.winners,
        }
    }

    fn find_row(&self, id: i64) -> Option<&NifRow> {
        self.nifs
            .iter()
            .chain(
                self.winners
                    .iter()
                    .chain(self.losers.iter())
                    .map(|(n, _)| n),
            )
            .find(|n| n.copy_id == id)
    }

    pub fn selected_row(&self) -> Option<&NifRow> {
        let id = self.selected_nif?;
        // The kept copy first: a search through 100k rows every frame is what it saves.
        self.selected_info
            .as_ref()
            .filter(|n| n.copy_id == id)
            .or_else(|| self.find_row(id))
    }

    /// The mod picker's entries after "Any mod", as indices into `mods`: the mods that hold NIFs, in `Store::mods`
    /// order. PGPatcher-derived mods are left out (their meshes show through their source mods).
    pub fn picker_indices(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.mods.len()).filter(|&i| picker_lists(&self.mods[i]))
    }

    /// A mod's name, or "" for an id not in `mods`.
    pub fn mod_name(&self, id: i64) -> &str {
        // Each row of a picked mod asks, so the last place is tried first (`mods` is pub: it is checked, not trusted).
        let at = self.mod_at.get();
        let row = match self.mods.get(at).filter(|r| r.id == id) {
            Some(r) => Some(r),
            None => self.mods.iter().position(|r| r.id == id).map(|i| {
                self.mod_at.set(i);
                &self.mods[i]
            }),
        };
        row.map_or("", |r| r.name.as_str())
    }

    /// The search as compared with stored paths: `/` slashes, lower case, no `meshes/` prefix.
    fn needle(&self) -> String {
        let t = fold(&self.search.trim().replace('\\', "/"));
        display_path(&t).to_string()
    }

    /// Rows the list draws from, before the search and the chips: the picked mod's copies, else `any_rows`.
    pub fn listed(&self) -> usize {
        match self.selected_mod {
            Some(_) => self.nifs.len(),
            None => self.any_rows().len(),
        }
    }

    /// Row `i` of the list (an index from `visible_nifs`) and the mod that holds it.
    pub fn nif_at(&self, i: usize) -> (&NifRow, &str) {
        match self.selected_mod {
            Some(id) => (&self.nifs[i], self.mod_name(id)),
            None => {
                let (n, o) = &self.any_rows()[i];
                (n, o.as_str())
            }
        }
    }

    /// Indices into the list (`nif_at`) that pass the chips and the search: the path or the mod name holds the text.
    /// Built again only when an input changes (rule 9.1): the row lists (by `Arc::ptr_eq`), the texture's users, the
    /// picked mod and its name, the chip and the search.
    pub fn visible_nifs(&mut self) -> Arc<Vec<usize>> {
        let tex = self.tex_filter.as_ref().and_then(|(_, u)| u.clone());
        let (project_mod, project) = self.project_filter().unzip();
        let lists = (
            self.nifs.clone(),
            self.winners.clone(),
            self.losers.clone(),
            tex,
            project,
        );
        let picked = self.selected_mod.map(|id| self.mod_name(id).to_string());
        let key = (picked, self.filter, self.needle(), project_mod.flatten());
        let same_set =
            |x: &Option<Arc<HashSet<String>>>, y: &Option<Arc<HashSet<String>>>| match (x, y) {
                (Some(x), Some(y)) => Arc::ptr_eq(x, y),
                (x, y) => x.is_none() && y.is_none(),
            };
        if let Some(c) = &self.rows_cache {
            let (a, b) = (&c.lists, &lists);
            let same = Arc::ptr_eq(&a.0, &b.0)
                && Arc::ptr_eq(&a.1, &b.1)
                && Arc::ptr_eq(&a.2, &b.2)
                && same_set(&a.3, &b.3)
                && same_set(&a.4, &b.4);
            if same && c.key == key {
                return c.list.clone();
            }
        }
        let list = Arc::new(self.build_visible(key.3.as_deref(), lists.4.as_deref()));
        self.rows_cache = Some(RowsCache {
            lists,
            key,
            list: list.clone(),
            hidden: None,
        });
        list
    }

    /// Whether the selected NIF is one the filters hide (rule 6.2), from the cached list; call after `visible_nifs`.
    pub fn selection_hidden(&mut self) -> bool {
        let Some(sel) = self.selected_nif else {
            return false;
        };
        let Some(c) = &self.rows_cache else {
            return false;
        };
        if let Some((s, h)) = c.hidden {
            if s == sel {
                return h;
            }
        }
        let list = c.list.clone();
        let h = !list.iter().any(|&i| self.nif_at(i).0.copy_id == sel);
        if let Some(c) = &mut self.rows_cache {
            c.hidden = Some((sel, h));
        }
        h
    }

    /// Note GH3: the opened texture folder (`AppModel.root`); the app calls this each frame. The pill's on/off is kept
    /// per root for the session: a root not opened before starts on. Review E6: the open NIF edit's draft lives with
    /// the project, so a change saves it into the old project (or a kept autosave), ends the session and opens the
    /// NIF again from the new place (`switch_project`); the same root again does no I/O.
    pub fn set_project_root(&mut self, root: Option<&Path>) {
        self.finish_switch(); // a retry that saved since the last call
        if self.project_root.as_deref() == root {
            return;
        }
        self.quick_export_request = None;
        if let Some(old) = self.project_root.take() {
            self.project_seen.insert(old, self.project_on);
        }
        self.project_root = root.map(Path::to_path_buf);
        if let Some(r) = root {
            self.project_on = self.project_seen.get(r).copied().unwrap_or(true);
        }
        self.closed.clear(); // the old project's
        self.switch_project(root);
        self.refresh_doc_badges();
    }

    /// Note GH3 (owner O11 (a)): the opened folder's output game paths (`textures/…`, lower case, `/`), `rev` bumped
    /// only when they change; the app calls this each frame. Each path is kept with its PBR twin, so a NIF naming
    /// `textures/x` matches an output `textures/pbr/x` and back (a leading `textures/pbr/` folded on both sides).
    pub fn set_project_textures(&mut self, rev: u64, paths: &[String]) {
        if self.project_tex.as_ref().is_some_and(|(r, _)| *r == rev) {
            return;
        }
        #[cfg(feature = "test-hooks")]
        {
            self.project_builds += 1;
        }
        let mut set = HashSet::new();
        for p in paths {
            let n = nif::path::canon_texture_str(p).norm;
            if n.is_empty() {
                continue;
            }
            let folded = match n.strip_prefix("textures/pbr/") {
                Some(rest) => format!("textures/{rest}"),
                None => n.clone(),
            };
            set.insert(format!("textures/pbr/{}", &folded["textures/".len()..]));
            if !folded.starts_with("textures/pbr/") {
                set.insert(folded);
            }
            set.insert(n);
        }
        self.project_tex = Some((rev, Arc::new(set)));
    }

    /// Note GH3: the This project pill: the project mod (`None`: the NIFs that use the opened folder's textures) and
    /// the NIF paths it lists. `None` when there is no pill: no folder open, no NIF in it, or the store read for the
    /// current inputs not landed yet (no partial count). A changed input starts a read on a worker (rule 9.1), but at
    /// most one runs: a change while one runs waits, and when it ends (`poll`) its answer is dropped unless its inputs
    /// are still the current ones, and the current inputs' read starts then (inputs in between never start). While the
    /// store is unsettled (Note GC15) a changed input waits for the next completed scan.
    pub fn project_nifs(&mut self) -> Option<(Option<String>, Arc<HashSet<String>>)> {
        let key = self.project_key()?;
        if !self
            .project_cache
            .as_ref()
            .is_some_and(|c| self.project_current(c, &key))
        {
            if self.project_read.is_some() || self.store_unsettled {
                return None;
            }
            self.start_project_read(key.clone());
            if !self
                .project_cache
                .as_ref()
                .is_some_and(|c| self.project_current(c, &key))
            {
                return None;
            }
        }
        let c = self.project_cache.as_ref()?;
        (!c.nifs.is_empty()).then(|| (c.project_mod.clone(), c.nifs.clone()))
    }

    /// The pill's inputs now; `None` with no folder open.
    fn project_key(&self) -> Option<ProjectKey> {
        let root = self.project_root.clone()?;
        Some((
            root,
            self.target.clone(),
            self.project_tex.as_ref().map(|(r, _)| *r),
        ))
    }

    /// `c` was read for `key` and the rows on hand.
    fn project_current(&self, c: &ProjectCache, key: &ProjectKey) -> bool {
        c.key == *key
            && Arc::ptr_eq(&c.rows.0, &self.winners)
            && Arc::ptr_eq(&c.rows.1, &self.losers)
    }

    /// A pill read is running.
    pub fn project_reading(&self) -> bool {
        self.project_read.is_some()
    }

    /// `project_nifs` while the pill is on: what the list is cut to.
    fn project_filter(&mut self) -> Option<(Option<String>, Arc<HashSet<String>>)> {
        if self.project_on {
            self.project_nifs()
        } else {
            None
        }
    }

    /// The project mod is the folder `root` when it sits directly in the MO2 instance's `mods\`: the read lists its
    /// NIF copies' paths. Else it lists the NIFs any copy of which names one of `project_tex` in a slot. With nothing
    /// to read the (empty) answer is on hand at once.
    fn start_project_read(&mut self, key: ProjectKey) {
        #[cfg(feature = "test-hooks")]
        {
            self.project_builds += 1;
        }
        let root = &key.0;
        let mods_dir = match &self.target {
            Some(ScanTarget::Mo2 { root, profile }) => {
                Instance::load(root, Some(profile)).ok().map(|i| i.mods)
            }
            _ => None,
        };
        let in_mods =
            mods_dir.is_some_and(|d| root.parent().is_some_and(|p| nif_edit::same_dir(p, &d)));
        let (project_mod, job) = if in_mods {
            let name = root.file_name().map(|n| n.to_string_lossy().into_owned());
            let row = self.mods.iter().find(|r| {
                name.as_deref()
                    .is_some_and(|n| r.name.eq_ignore_ascii_case(n))
            });
            // A mod the scan holds no NIF copy of: no pill (the mod rule applies alone).
            match row {
                Some(r) => (Some(r.name.clone()), Some(ProjectJob::Mod(r.id))),
                None => (name, None),
            }
        } else {
            let tex = self.project_tex.as_ref().map(|(_, t)| t.clone());
            (None, tex.map(ProjectJob::Textures))
        };
        #[cfg(feature = "test-hooks")]
        let rev = key.2;
        let c = ProjectCache {
            key,
            rows: (self.winners.clone(), self.losers.clone()),
            project_mod,
            nifs: Arc::default(),
        };
        let db = self.store.as_ref().and(self.store_path.clone());
        let (Some(job), Some(db)) = (job, db) else {
            self.project_cache = Some(c);
            return;
        };
        let (tx, rx) = channel();
        #[cfg(feature = "test-hooks")]
        let (gate, alive) = (self.project_gate.clone(), self.project_alive.clone());
        // Test hooks: the gate holds a read, `alive` counts the reads running, and only a gated read is recorded.
        #[cfg(feature = "test-hooks")]
        {
            alive.fetch_add(1, Ordering::SeqCst);
            if self.project_gate.is_some() {
                self.project_started.push(rev);
            }
        }
        std::thread::spawn(move || {
            let r = {
                #[cfg(feature = "test-hooks")]
                let _held = gate.as_ref().map(|g| g.lock());
                read_project(&db, job)
            };
            #[cfg(feature = "test-hooks")]
            alive.fetch_sub(1, Ordering::SeqCst);
            let _ = tx.send(r);
        });
        self.project_read = Some((c, rx));
    }

    /// Takes the pill's finished read: kept when its inputs are still the current ones, else dropped; then the
    /// current inputs' read starts if they have none. True when the pill's answer changed.
    fn poll_project(&mut self) -> bool {
        let Some((_, rx)) = &self.project_read else {
            return false;
        };
        let r = match rx.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Err(db_err("reading the project's meshes stopped"))
            }
        };
        let Some((mut c, _)) = self.project_read.take() else {
            return false;
        };
        let current = self
            .project_key()
            .is_some_and(|k| self.project_current(&c, &k));
        if current {
            c.nifs = Arc::new(r.unwrap_or_else(|e| {
                self.error = Some(e);
                HashSet::new()
            }));
            self.project_cache = Some(c);
        }
        self.project_nifs();
        current
    }
    fn build_visible(
        &mut self,
        project_mod: Option<&str>,
        project: Option<&HashSet<String>>,
    ) -> Vec<usize> {
        #[cfg(feature = "test-hooks")]
        {
            self.row_builds += 1;
        }
        let needle = self.needle();
        let tex = self
            .tex_filter
            .as_ref()
            .and_then(|(_, users)| users.as_ref());
        let keep = |row: &NifRow, origin: &str| {
            self.filter.matches(row)
                && tex.is_none_or(|u| u.contains(&row.path))
                && in_project(row, origin, project, project_mod)
                && searched(row, origin, &needle)
        };
        match self.selected_mod {
            Some(id) => {
                let origin = self.mod_name(id);
                (self.nifs.iter().enumerate())
                    .filter(|(_, row)| keep(row, origin))
                    .map(|(i, _)| i)
                    .collect()
            }
            None => (self.any_rows().iter().enumerate())
                .filter(|(_, (row, origin))| keep(row, origin))
                .map(|(i, _)| i)
                .collect(),
        }
    }

    /// A pick of a NIF row. It is the latest pick: a shape link still waiting for its rows is dropped.
    pub fn select_nif(&mut self, copy_id: i64) {
        self.shape_request = None;
        self.select_row(copy_id, false);
    }

    /// `select_nif`, showing the source side of a pair when `source` (the game side otherwise). False when nothing
    /// changed: a scan runs or did not finish, or an open edit may not end.
    fn select_row(&mut self, copy_id: i64, source: bool) -> bool {
        // Note GQ4: a scan running or left unfinished leaves the details unread (they would read disabled origins).
        if !self.store_settled() {
            return false;
        }
        // Ruling E6-C: an open edit whose ops are not durable and cannot be saved keeps the NIF selected
        if !self.clear_nif() {
            return false;
        }
        self.selected_nif = Some(copy_id);
        self.selected_info = self.find_row(copy_id).cloned();
        match self.find_pair(copy_id) {
            Ok(p) => self.pair = p,
            Err(e) => self.error = Some(e),
        }
        self.refresh_unreadable();
        self.view_source = source;
        self.load_shapes();
        true
    }

    /// Review E (Task 17): a Used-by link asks for copy `copy_id`'s shape at `block`, named `shape` in the scan. The
    /// request is bound to the store Meshes reads now and replaces any earlier one; a later `select_nif` or a store
    /// change drops it. It opens once no scan runs or is unfinished and the rows on hand came from a read that
    /// succeeded: at once, else after the next such read lands. When no read is out and the rows could not be read
    /// (a failed open, reload or read) it is dropped (ruling 3d-T17-1). A copy, block or name the rows and shapes no
    /// longer hold, or a dropped link, is said in `status`, with nothing changed; a link that opens clears that line.
    /// An open edit of another NIF, or of another copy of this one, ends only as ruling E6-C allows (a refusal keeps
    /// everything); an edit of the selected row or its PGPatcher pair stays open when the shape has a counterpart in it.
    pub fn show_shape(&mut self, copy_id: i64, block: u32, shape: Option<String>) {
        self.shape_request = Some(ShapeRequest {
            store: self.store_path.clone(),
            copy_id,
            block,
            shape,
        });
        self.take_shape_request();
    }

    /// Opens the waiting shape request when the rows are current (`show_shape`), or drops it with a status line when
    /// it was asked on another store or no read will make the rows current.
    fn take_shape_request(&mut self) {
        self.drop_foreign_request();
        // A scan running or unfinished, or a read in flight (the panel's state is a frame old): it waits.
        if self.shape_request.is_none() || !self.store_settled() || self.rows_loading() {
            return;
        }
        // Ruling 3d-T17-1: settled, no read out, rows not current: the open, the reload or the last read failed, and
        // nothing reads them again before the next scan. Waiting would be a silent no-op.
        if !self.rows_current {
            self.shape_request = None;
            self.status = UNREAD_LINK.into();
            return;
        }
        if let Some(r) = self.shape_request.take() {
            self.open_shape(r);
        }
    }

    /// Drops a waiting shape link asked on another store than `store_path` names now (a copy id is local to its
    /// store), and says so. `reload` and `take_shape_request` call it: `store_path` is a plain field.
    fn drop_foreign_request(&mut self) {
        if (self.shape_request.as_ref()).is_some_and(|r| r.store != self.store_path) {
            self.shape_request = None;
            self.status = OTHER_STORE_LINK.into();
        }
    }

    /// `show_shape` on current rows. Everything it needs is read before anything changes.
    fn open_shape(&mut self, r: ShapeRequest) {
        // Current rows come from a reload, which needs the store; only the `hold_rows_read` test hook gets here
        // without one.
        let Some(store) = &self.store else {
            self.status = UNREAD_LINK.into();
            return;
        };
        let winners = self.winners.iter().map(|e| (e, true));
        let target = winners
            .chain(self.losers.iter().map(|e| (e, false)))
            .find(|((row, _), _)| row.copy_id == r.copy_id)
            .map(|((row, origin), wins)| (row.clone(), origin.clone(), wins));
        let Some((row, origin, wins)) = target else {
            self.status = SHAPE_GONE.into();
            return;
        };
        let read = match read_shapes(store, r.copy_id) {
            Ok(read) => read,
            Err(e) => {
                self.error = Some(db_err(e));
                self.status = UNREAD_LINK.into();
                return;
            }
        };
        let name = read
            .0
            .iter()
            .find(|s| s.block == r.block)
            .map(|s| s.name.as_deref().map(str::to_owned));
        let Some(name) = name.filter(|n| *n == r.shape) else {
            self.status = SHAPE_GONE.into();
            return;
        };
        let pair = match self.pair_of(r.copy_id, &row) {
            Ok(pair) => pair,
            Err(e) => {
                self.error = Some(e);
                self.status = UNREAD_LINK.into();
                return;
            }
        };
        let source = pair.is_some_and(|p| p.source == r.copy_id);
        // The edit's own row or its PGPatcher partner; another mod's copy of the same path is another row.
        let own_row = self.selected_nif == Some(r.copy_id)
            || (self.pair).is_some_and(|p| p.game == r.copy_id || p.source == r.copy_id);
        let kept = (self.edit.as_ref())
            .filter(|e| own_row && e.data_path == row.path)
            .and_then(|e| edit_counterpart(&e.model, r.block, name.as_deref()));
        match kept {
            // This NIF's edit stays, with its preview: only the row, the side and the cards follow the link.
            Some(edit_block) => {
                self.reveal_row(&row, &origin, wins);
                self.selected_nif = Some(r.copy_id);
                self.selected_info = Some(row);
                self.pair = pair;
                self.refresh_unreadable();
                if pair.is_some() {
                    self.set_view_source(source);
                }
                self.install_shapes(r.copy_id, read, false);
                self.select_edit(nif_edit::Selection::Shape(edit_block));
            }
            None => {
                // Ruling E6-C: a refused leave keeps the row, the side, the filters, the edit and its error
                if !self.select_row(r.copy_id, source) {
                    return;
                }
                self.reveal_row(&row, &origin, wins);
            }
        }
        let shown = self.shown_copy() == Some(r.copy_id)
            && (self.shapes.iter())
                .any(|s| s.block == r.block && s.name.as_deref() == name.as_deref());
        // Not shown only when the selection's own shape read failed after the preflight read worked (`load_shapes`
        // has put the database error up); no test can make one read fail and the next succeed.
        if !shown {
            self.status = UNREAD_LINK.into();
            return;
        }
        self.card_sel = Some((r.block, name));
        self.shapes_col = true;
        if LINK_LINES.contains(&self.status.as_str()) {
            self.status.clear();
        }
    }

    /// Makes the list show `row` (held by `origin`; `wins`: it wins its path): Any mod, with All for a winner and
    /// Overridden for a losing copy; a search or texture chip that hides it is cleared and a This project pill that
    /// hides it turned off.
    fn reveal_row(&mut self, row: &NifRow, origin: &str, wins: bool) {
        self.any_mod();
        self.filter = if wins {
            NifFilter::All
        } else {
            NifFilter::Overridden
        };
        if !searched(row, origin, &self.needle()) {
            self.search.clear();
        }
        let tex = self.tex_filter.as_ref().and_then(|(_, u)| u.as_ref());
        if tex.is_some_and(|u| !u.contains(&row.path)) {
            self.tex_filter = None;
        }
        let project = self.project_filter();
        if project.is_some_and(|(m, p)| !in_project(row, origin, Some(&p), m.as_deref())) {
            self.project_on = false;
        }
    }

    /// The other side of a NIF with a derived copy: for a source patched in game, the derived game winner; for a
    /// derived copy, its source copy.
    fn find_pair(&self, copy_id: i64) -> Result<Option<CopyPair>, String> {
        match self.selected_row() {
            Some(row) => self.pair_of(copy_id, row),
            None => Ok(None),
        }
    }

    /// `find_pair` for copy `copy_id`, whose list row is `row`.
    fn pair_of(&self, copy_id: i64, row: &NifRow) -> Result<Option<CopyPair>, String> {
        let Some(store) = &self.store else {
            return Ok(None);
        };
        if row.patched_in_game {
            let game = store.winner_copy_of(copy_id).map_err(db_err)?;
            return Ok(game.map(|game| CopyPair {
                game,
                source: copy_id,
            }));
        }
        if row.derived {
            let source = store.source_copy_of(copy_id).map_err(db_err)?;
            return Ok(source.map(|source| CopyPair {
                game: copy_id,
                source,
            }));
        }
        Ok(None)
    }

    /// Asks the store which copies of the selected NIF the scan could not read (Note KF); on a change of selection or of
    /// the export folder, whose copy is never the source of an edit. An unsettled store has its origins disabled: the
    /// last answer stands until a scan completes.
    pub(super) fn refresh_unreadable(&mut self) {
        if !self.store_settled() {
            return;
        }
        self.unreadable.clear();
        self.edit_unreadable = None;
        let (Some(store), Some(row)) = (&self.store, self.selected_row()) else {
            return;
        };
        let why = |id: i64| store.unreadable(id).ok().flatten();
        let shown = [
            self.selected_nif,
            self.pair.map(|p| p.game),
            self.pair.map(|p| p.source),
        ];
        let unreadable = shown.into_iter().flatten().filter(|&id| why(id).is_some());
        let unreadable = unreadable.collect();
        let folder = self.edit_mod().unwrap_or_default();
        let copies = store.copies_of_path(&row.path).unwrap_or_default();
        self.edit_unreadable = nif_edit::pick_source(&copies, &folder, &row.path).and_then(|c| {
            let (origin, why) = (&c.origin, why(c.copy_id)?);
            Some(format!(
                "The copy in {origin} could not be read, so it can't be edited: {why}"
            ))
        });
        self.unreadable = unreadable;
    }

    /// The scan could not read the copy on show: there is nothing to draw in 3D.
    pub fn shown_unreadable(&self) -> bool {
        self.shown_copy()
            .is_some_and(|id| self.unreadable.contains(&id))
    }

    /// Why Edit is off: the scan could not read the copy it would open.
    pub fn edit_unreadable(&self) -> Option<&str> {
        self.edit_unreadable.as_deref()
    }

    /// Whether the list has rows to filter: the picked mod's copies, else any copy.
    pub fn has_rows(&self) -> bool {
        match self.selected_mod {
            Some(_) => !self.nifs.is_empty(),
            None => !self.winners.is_empty(),
        }
    }

    /// The copy whose shapes are shown: the chosen side of the pair, else the selected copy.
    pub fn shown_copy(&self) -> Option<i64> {
        match self.pair {
            Some(p) if self.view_source => Some(p.source),
            Some(p) => Some(p.game),
            None => self.selected_nif,
        }
    }

    pub fn set_view_source(&mut self, source: bool) {
        // Outside Edit the other side is read from the store, which a scan leaves without origins until it completes.
        if self.view_source != source && (self.edit.is_some() || self.store_settled()) {
            self.view_source = source;
            // While editing (v2 B8): Source is the edit preview, In game is pgpsim over it (the JSON is kept, fix F2).
            if !self.show_edit_preview() {
                self.v3.nif_view = false;
                self.load_shapes();
            }
        }
    }

    /// Meshes UI T8: reads copy `copy`'s Controllers lines on a worker thread, once per copy (cached); the cards
    /// show them when `poll_card_ctrls` takes the answer. A failure leaves an empty entry: no line, no error.
    fn read_card_ctrls(&mut self, copy: i64, src: FileSource) {
        if self.scan_ctrls.contains_key(&copy)
            || self.ctrls_rx.as_ref().is_some_and(|(c, _)| *c == copy)
        {
            return;
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let lines = crate::model::viewport3d::read_file(&src)
                .ok()
                .and_then(|b| nif::model::read_model(&b).ok())
                .map(|m| nif_edit::card_ctrls(&m))
                .unwrap_or_default();
            let _ = tx.send(lines); // the page may have moved on: nobody listens
        });
        self.ctrls_rx = Some((copy, rx));
    }

    /// Tests: a Controllers read of `copy` in flight that answers when the test sends on the returned channel.
    #[cfg(feature = "test-hooks")]
    pub fn hold_ctrls_read(&mut self, copy: i64) -> Sender<HashMap<u32, String>> {
        let (tx, rx) = channel();
        self.ctrls_rx = Some((copy, rx));
        tx
    }

    /// Takes a finished Controllers read (T8). True while one is still running, so the caller repaints.
    pub fn poll_card_ctrls(&mut self) -> bool {
        let Some((copy, rx)) = &self.ctrls_rx else {
            return false;
        };
        match rx.try_recv() {
            Ok(lines) => {
                self.scan_ctrls.insert(*copy, Arc::new(lines));
                self.ctrls_rx = None;
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.ctrls_rx = None;
                false
            }
        }
    }

    fn load_shapes(&mut self) {
        // Note GO: the picks belong to the shapes shown before; a failed read or no shown copy must not keep them.
        self.txst_picks.clear();
        let (Some(store), Some(copy)) = (&self.store, self.shown_copy()) else {
            return;
        };
        match read_shapes(store, copy) {
            Ok(read) => self.install_shapes(copy, read, true),
            Err(e) => {
                self.shapes.clear();
                self.resolved.clear();
                self.plugin_uses.clear();
                self.plugins_unread = true;
                self.drop_txst_picks();
                self.error = Some(db_err(e));
            }
        }
    }

    /// Reads the plugin records that use mesh `path`, and whether the scan read the plugins. Unread, and none listed,
    /// when the path is not known, a read fails or the results were dropped: that is not "no record".
    fn read_plugin_uses(&mut self, path: Option<&str>) {
        let Some(store) = &self.store else {
            return;
        };
        let read = path.filter(|_| !self.records_dropped).map(|p| {
            let unread = store.plugins_unread()?;
            Ok::<_, ScanError>((unread, store.plugin_uses_of_mesh(p)?))
        });
        (self.plugins_unread, self.plugin_uses) = match read {
            Some(Ok(read)) => read,
            Some(Err(e)) => {
                self.error = Some(db_err(e));
                (true, vec![])
            }
            None => (true, vec![]),
        };
    }

    /// Puts copy `copy`'s read shapes on the cards, with its plugin uses and its Controllers lines. `mesh`: the 3D
    /// view shows the copy too; without it the view keeps what it shows (an edit's preview).
    fn install_shapes(&mut self, copy: i64, (s, resolved): ShapesRead, mesh: bool) {
        // Note GO: the cards are numbered as this copy is, and the spec below has no texture set picks.
        self.txst_picks.clear();
        let Some(store) = &self.store else {
            return;
        };
        let location = store.copy_location(copy).unwrap_or_else(|e| {
            self.error = Some(db_err(e));
            None
        });
        self.read_plugin_uses(location.as_ref().map(|l| l.0.as_str()));
        let Some(store) = &self.store else {
            return;
        };
        let spec = mesh.then(|| mesh_spec(store, copy, &s));
        self.shapes = s;
        self.resolved = resolved;
        if let Some((path, kind, root, _)) = location {
            self.read_card_ctrls(copy, FileSource::from_store(kind, &root, &path));
        }
        match spec {
            Some(Ok(spec)) => {
                self.v3.set_mesh(spec);
                self.v3
                    .read_profiles(self.store_path.as_deref(), &self.shapes);
            }
            Some(Err(e)) => {
                self.v3.set_mesh(None);
                self.error = Some(db_err(e));
            }
            None => {}
        }
    }

    /// Item 9: every texture path the shape cards and the users list show (each may get "Open in Textures"), with
    /// repeats; asked every frame, so it gathers nothing.
    pub fn listed_textures(&self) -> impl Iterator<Item = Cow<'_, str>> {
        self.shapes
            .iter()
            .flat_map(|s| s.textures.iter().flatten())
            .chain(self.tex_users.as_ref().map(|(p, _)| p))
            .map(|p| Cow::from(p.as_str()))
            // The edit panel's slots (an edited path is not on the cards).
            .chain(self.edit.iter().flat_map(|e| {
                e.model.texsets.values().flat_map(|t| {
                    t.raw
                        .slots
                        .iter()
                        .map(|s| Cow::from(nif::path::canon_texture(s).norm))
                        .filter(|p| !p.is_empty())
                })
            }))
    }

    /// Click on a texture path: every NIF slot of the latest run that uses it.
    pub fn show_users(&mut self, path: &str) {
        let users = match &self.store {
            Some(store) => match store.users_of_texture(path) {
                Ok(u) => u,
                Err(e) => {
                    self.error = Some(db_err(e));
                    vec![]
                }
            },
            None => vec![],
        };
        self.tex_users = Some((path.to_string(), users));
    }
}

/// A copy's shapes and the game's resolution of every texture path they name.
type ShapesRead = (Vec<ShapeView>, HashMap<String, TexResolution>);

/// Reads copy `copy`'s shapes and resolves their texture paths; nothing is kept.
fn read_shapes(store: &Store, copy: i64) -> Result<ShapesRead, ScanError> {
    let shapes = store.shapes_of(copy)?;
    let mut resolved = HashMap::new();
    for t in shapes.iter().flat_map(|s| s.textures.iter().flatten()) {
        if !resolved.contains_key(t) {
            resolved.insert(t.clone(), store.resolve_texture(t)?);
        }
    }
    Ok((shapes, resolved))
}

/// The edit's shape for the scan's shape at `block` named `name`: the same block and name, else the only shape with
/// that name (the shown copy may be PGPatcher's, numbered differently). None when neither holds: unlike
/// `nif_edit::first_selection`, which calls this and then falls back to the only shape or Root, there is no fallback.
fn edit_counterpart(m: &nif::model::NifModel, block: u32, name: Option<&str>) -> Option<u32> {
    let same = m
        .shapes
        .iter()
        .find(|s| s.block == block && s.name.as_deref() == name);
    let mut named = m
        .shapes
        .iter()
        .filter(|s| name.is_some() && s.name.as_deref() == name);
    let by_name = match (named.next(), named.next()) {
        (Some(s), None) => Some(s),
        _ => None,
    };
    same.or(by_name).map(|s| s.block)
}

/// What the 3D panel draws for `copy`: where its bytes are and where the game's copy of each texture is.
fn mesh_spec(
    store: &Store,
    copy: i64,
    shapes: &[ShapeView],
) -> Result<Option<MeshSpec>, ScanError> {
    let Some((path, kind, root, le_mesh)) = store.copy_location(copy)? else {
        return Ok(None);
    };
    let paths: Vec<(u32, Vec<String>)> = shapes
        .iter()
        .map(|s| {
            let ty = s.shader_type.filter(|_| s.shader_kind == 1).unwrap_or(0);
            let slots = s.textures.iter().map(|t| t.clone().unwrap_or_default());
            (ty, slots.collect())
        })
        .collect();
    let textures = texture_sources(store, &paths)?;
    Ok(Some(MeshSpec {
        key: copy,
        nif: FileSource::from_store(kind, &root, &path),
        textures,
        le_mesh,
        head_part: store.is_head_part_mesh(&path).unwrap_or(false), // shading only: a failed lookup is body
        txst: BTreeMap::new(),
    }))
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static TEXTURE_SOURCE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static MOD_KIND_PROBES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Entries `mod_kind` looked at on this thread: one per call (a hash probe); a scan would add one per name compared.
#[cfg(feature = "test-hooks")]
pub fn mod_kind_probes() -> usize {
    MOD_KIND_PROBES.with(std::cell::Cell::get)
}

#[cfg(feature = "test-hooks")]
pub use pg_entries::presence_queries;

/// How many `texture_sources` store lookups this thread made (Note GP9's test: none for a float edit).
#[cfg(feature = "test-hooks")]
pub fn texture_source_calls() -> usize {
    TEXTURE_SOURCE_CALLS.with(std::cell::Cell::get)
}

/// `texture_sources` for the tests (Note FO8: the Auto skin guesses are in the map).
#[cfg(feature = "test-hooks")]
pub fn texture_sources_for_test(
    store: &Store,
    paths: &[(u32, Vec<String>)],
) -> Result<HashMap<String, FileSource>, ScanError> {
    texture_sources(store, paths)
}

/// Whether the mod picker offers `r`: it holds NIFs and is not PGPatcher-derived.
fn picker_lists(r: &ModRow) -> bool {
    r.nifs > 0 && !r.derived
}

/// The skin shape's Auto texture guesses the resolver must be able to find: the RFAOS candidates and the wetness
/// ones (Note GN1; render3d resolves them only through the texture map). Empty for a shape that is not skin.
pub(crate) fn skin_map_guesses(ty: u32, normal: &str, specular: &str) -> Vec<String> {
    let mut v = render3d::textures::rfaos_candidates(ty, normal, specular);
    v.extend(render3d::textures::wet_candidates(ty, normal, specular));
    v
}

/// Where the game's copy of each texture is, for shapes given as (shader type, slot paths; "" = empty): every slot
/// path the store has, then the skin RFAOS and wetness guesses ([`skin_map_guesses`]), those optional: a failed read
/// is quiet. The first entry for a path wins.
fn texture_sources(
    store: &Store,
    paths: &[(u32, Vec<String>)],
) -> Result<HashMap<String, FileSource>, ScanError> {
    #[cfg(feature = "test-hooks")]
    TEXTURE_SOURCE_CALLS.with(|n| n.set(n.get() + 1));
    let mut textures = HashMap::new();
    for t in paths.iter().flat_map(|(_, s)| s).filter(|t| !t.is_empty()) {
        if textures.contains_key(t) {
            continue;
        }
        if let Some((k, r)) = store.texture_location(t)? {
            textures.insert(t.clone(), FileSource::from_store(k, &r, t));
        }
    }
    // Note OT: render3d asks for it for a skin shape, also one a later edit makes. Optional: a failed read is quiet.
    let detail = nif::path::CS_SKIN_DETAIL;
    if let Some((k, r)) = store.texture_location(detail)? {
        let src = FileSource::from_store(k, &r, detail);
        textures.insert(detail.into(), FileSource::Optional(Box::new(src)));
    }
    for (ty, s) in paths {
        let slot = |i: usize| s.get(i).map_or("", String::as_str);
        for c in skin_map_guesses(*ty, slot(1), slot(7)) {
            if textures.contains_key(&c) {
                continue;
            }
            if let Some((k, r)) = store.texture_location(&c)? {
                let src = FileSource::from_store(k, &r, &c);
                textures.insert(c, FileSource::Optional(Box::new(src)));
            }
        }
    }
    Ok(textures)
}

/// One line about a finished scan.
pub fn report_summary(r: &Report) -> String {
    let ms: u64 = r.phase_ms.iter().map(|(_, ms)| ms).sum();
    format!(
        "Scanned {} ({} parsed, {} reused) in {:.1} s · {} LE · {} not Skyrim · {} · {}{}",
        counted(r.nifs, "NIF", "NIFs"),
        super::thousands(r.parsed),
        super::thousands(r.reused),
        ms as f64 / 1000.0,
        super::thousands(r.le_meshes),
        super::thousands(r.not_skyrim),
        counted(r.problems.len(), "problem", "problems"),
        counted(r.missing_mods.len(), "missing mod", "missing mods"),
        if r.tainted {
            " · PGPatcher started during the scan"
        } else {
            ""
        }
    )
}

/// The MO2 instance this process was launched from, with its selected profile (plan 02 §1.2).
#[cfg(windows)]
fn detect_mo2() -> Option<(PathBuf, String)> {
    let exe_dir = modscan::mo2::detect_launch()?;
    let root = modscan::mo2::find_instance(&exe_dir)?;
    let inst = Instance::load(&root, None).ok()?;
    Some((root, inst.profile))
}
#[cfg(not(windows))]
fn detect_mo2() -> Option<(PathBuf, String)> {
    None
}

/// The NiAlphaProperty in plain words: `Alpha: blend Src Alpha → Inv Src Alpha · test Greater, threshold 5`.
pub fn alpha_line(flags: u16, threshold: u8) -> String {
    use crate::pgp::alpha::{AlphaFlags, BLEND_MODES, TEST_FUNCS};
    let a = AlphaFlags::from_raw(flags);
    let mut parts = vec![];
    if a.blend {
        let m = |i: u8| BLEND_MODES.get(i as usize).map_or("?", |s| s);
        parts.push(format!("blend {} → {}", m(a.src), m(a.dst)));
    }
    if a.test {
        let f = TEST_FUNCS.get(a.func as usize).map_or("?", |s| s);
        parts.push(format!("test {f}, threshold {threshold}"));
    }
    if parts.is_empty() {
        "Alpha: none".into()
    } else {
        format!("Alpha: {}", parts.join(" · "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_scan_keeps_the_previous_store_state() {
        let d = tempfile::tempdir().unwrap();
        for unsettled in [false, true] {
            let mut m = MeshesModel::new(Some(d.path().join("scan.db")), Default::default());
            m.target = Some(ScanTarget::Folder(d.path().to_owned()));
            m.store_unsettled = unsettled;
            crate::worker::NO_THREAD.set(Some("scan"));
            m.start();
            crate::worker::NO_THREAD.set(None);
            m.poll();
            assert!(!m.scanning() && m.error.is_some());
            assert!(m.store_untouched);
            assert_eq!(m.store_unsettled, unsettled);
            m.set_tex_filter(Some("textures/x.dds".into()));
            assert_eq!(m.tex_filter.unwrap().1.is_some(), !unsettled);
        }
    }

    /// Handoff 2026-11-17 (Note JO): the scan lines say "1 NIF", "1 problem", "1 missing mod" and "1 record".
    #[test]
    fn scan_lines_use_the_singular_for_one() {
        let one = Report {
            nifs: 1,
            problems: vec![("a.nif".into(), "bad".into())],
            missing_mods: vec!["m".into()],
            ..Report::default()
        };
        let line = report_summary(&one);
        assert!(line.starts_with("Scanned 1 NIF ("), "{line}");
        assert!(line.contains(" · 1 problem · 1 missing mod"), "{line}");
        let many = Report {
            nifs: 2,
            ..Report::default()
        };
        let line = report_summary(&many);
        assert!(line.starts_with("Scanned 2 NIFs ("), "{line}");
        assert!(line.contains(" · 0 problems · 0 missing mods"), "{line}");
        let p = |records| PluginStats {
            n: 3,
            cached: 1,
            records,
            ..PluginStats::default()
        };
        assert_eq!(plugins_line(&p(1)), "Plugins: 3 (1 cached), 1 record");
        assert_eq!(plugins_line(&p(5)), "Plugins: 3 (1 cached), 5 records");
    }
}
