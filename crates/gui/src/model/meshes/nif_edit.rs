//! The NIF edit session (spec §3.4, §7, §8.1; plan A16): the source copy an edit applies to, its edit document and
//! undo stack, the patched bytes and their model, and the live `Parsed` preview in the Meshes 3D panel. No egui types.
use super::edit_doc::{self, DocOp, EditDoc, ExportRec, NifHistory, OpStatus, SourceId};
use super::export::{placement, read_back, DocBadge, ExportOutcome, GuardChoice, Placement};
use super::pg_entries::{
    candidates, crash_lines, pg_ignore, pg_stock, simulate_shape, PgFile, PGP_ENV_SCALE,
    PG_IGNORED, PG_STOCK_REVERT,
};
use super::worklist::{NifProblem, NifTab};
use super::{db_err, texture_sources, MeshesModel, ScanTarget};
use crate::model::review::ReviewedNif;
use crate::model::sets::{slot_name, SlotNames};
use crate::model::viewport3d::{read_file, Clock, Content, FileSource};
use crate::model::{approved_hash, Approvals};
use modscan::mo2::Instance;
use modscan::store::{PathCopy, ShapeView, KIND_BSA};
use nif::anim::{apply_anim, clip_tracks_in, cycle_end, free_tracks_in, Track};
use nif::edit::validate::{
    demote_source, new_errors, validate, validate_ops, Level, Target, Warning,
};
use nif::edit::{anchor_mut, Op, Outcome};
use nif::fields::{Field, Value};
use nif::keys::KeyData;
use nif::material::{MaterialState, SLSF2_TRUE_PBR};
use nif::model::{read_model, NifModel, ShapeModel};
use nif::motion::Motion;
use nif::props::LightingTrailer;
use render3d::places::Rig;
use render3d::{ParsedNif, ParsedShape, ShapeId};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What the edit panel shows: the root's extra data or one shape (by block).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    Root,
    Shape(u32),
}

/// The panel line when a controller's times are not finite (B-P33): no clock, no Time slider.
pub const ANIM_INVALID: &str = "This animation has invalid times: playback is off.";

/// What the preview animates (v2 B3): the free controller chains, or one manager clip by its sequence block (the
/// Controllers tab's Preview selector, B7). A clip pauses the free chains: they show the file value (E6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Playing {
    #[default]
    Free,
    Clip(u32),
}

/// Origin-name hints of tool-generated output (OD3): editable, with a warning.
pub const GENERATED_HINTS: [&str; 7] = [
    "dyndolod",
    "texgen",
    "xlodgen",
    "bodyslide",
    "grass",
    "synthesis",
    "nemesis",
];

pub struct NifEdit {
    pub doc: EditDoc,
    pub history: NifHistory,
    /// Where the working document (the draft) is saved: under the project (`edit_doc::draft_path`), else `autosave`.
    /// Empty with neither (a test's read-only session): nothing is saved.
    pub draft_path: PathBuf,
    /// The ownerless, never-exported document adopted at open, and the bytes we may remove.
    legacy: Option<PathBuf>,
    legacy_fp: Option<String>,
    draft_backup: Option<PathBuf>,
    record_needs_backup: bool,
    id_on_disk: bool,
    /// The draft's own state, used when the chosen folder's record belongs to another draft.
    draft_export: ExportRec,
    record_owner: Option<String>,
    /// The installed hash named by a completed record in this folder, independent of the draft's owner.
    record_sha: Option<String>,
    legacy_transfer: Option<LegacyTransfer>,
    /// The project the draft belongs to; None: the draft is the autosave.
    project: Option<PathBuf>,
    /// The record an export leaves in the export folder (`edit_doc::doc_path`), when a folder is chosen.
    pub record_path: Option<PathBuf>,
    /// The ops of the record at `record_path` when the session does not know it as its own (`record_fp` None) and it
    /// holds any; the export does not replace it unless they begin the session's ops (rulings E6-A, E6-F).
    foreign_record: Option<Vec<DocOp>>,
    /// Rulings E6-F, E6-Q: the record this session knows as its own, as (the pathname, the fingerprint of its bytes):
    /// adopted there (its ops are the session's) or written there by this session's export. It is compared only with
    /// the file at that pathname: a fingerprint taken in one export folder says nothing in another. An equal draft id
    /// is not ownership.
    record_fp: Option<(PathBuf, String)>,
    /// The record's (length, modified time) when last read.
    record_meta: Option<(u64, Option<std::time::SystemTime>)>,
    /// Both empty without an export folder: export is blocked with `NO_EXPORT_FOLDER`.
    pub export_path: PathBuf,
    /// The export folder (empty without one).
    pub edit_mod: PathBuf,
    /// Note GD5 (c): the app-folder document of this NIF used while no project is open; removed by the first save
    /// into a project, but only while it holds the bytes this session loaded or wrote there (`plain_fp`, Note GD11).
    pub autosave: Option<PathBuf>,
    /// Ruling E6-F: the fingerprint of the draft at `draft_path` as this session last loaded or wrote it; None when it
    /// knows none of its own there (absent at open, or another document it never showed: a recovered autosave won
    /// over it, or a carry-over came in). The draft is replaced only while it holds these bytes (or is absent);
    /// otherwise it is moved aside first (`free_unseen`, Notes GD19, GD25).
    draft_fp: Option<String>,
    /// Ruling E6-F: with a project, the plain autosave's bytes this session recovered or carried in (it removes that
    /// file after its first project save only while it still holds them).
    plain_fp: Option<String>,
    /// The kept autosave (`edit_doc::kept_autosave_path`) this session wrote or loaded, with the fingerprint of those
    /// bytes (`kept_fp`); it is replaced or deleted (after the first project save) only while it holds them.
    kept_autosave: Option<PathBuf>,
    kept_fp: Option<String>,
    /// The last "kept in" line `save_kept` put in Messages, so a waiting switch does not repeat it on every change.
    kept_line: Option<String>,
    /// Ruling E6-D: the kept autosave of the draft's id that lost to the newer draft at open; the first draft save
    /// moves it to `<sha>.<id>.<secs>.toml` (`keep_aside`, as `free_unseen` does), so its name is free and its bytes
    /// are kept.
    kept_older: Option<KeptLoser>,
    /// Ruling E6-Y1: the file known to hold this session's ops: the draft, the plain autosave or the kept autosave,
    /// whichever the session was opened from or last wrote successfully (the footer's line and Show in Explorer).
    /// A failed write of ops the file does not hold clears it; a save not yet tried keeps it.
    held_at: Option<PathBuf>,
    /// Ruling E6-Y5: the ops `held_at` holds (as last written or read there).
    held_ops: Vec<DocOp>,
    /// A write failed while the session's ops differed from `held_ops`: `held_at` is not named until the ops equal
    /// `held_ops` again (an undo back to what the file holds) or a write works.
    held_stale: bool,
    /// The last write of the session's ops failed (the disabled button's hover says so); a write that works clears it.
    save_failed: bool,
    /// `retarget_error` says no save worked when the session was to end (a project switch, or ruling E6-C's other
    /// ways out), not a record folder's; `switch_wording`: it was a project switch.
    switch_failed: bool,
    switch_wording: bool,
    /// A retry of the two saves succeeded: the model ends the session and opens the wanted project's.
    switch_saved: bool,
    /// Attempts of the project switch's two saves (the test of ruling r4-2).
    #[cfg(feature = "test-hooks")]
    switch_save_attempts: u32,
    /// Note GD11: lines for Messages from `open` (an autosave recovered, or left because the folder's is newer) and,
    /// Note GD19, from a save that moved an autosave aside; `MeshesModel` moves them to its `messages`.
    pub open_lines: Vec<String>,
    pub source: Arc<Vec<u8>>,
    pub source_copy: PathCopy,
    pub data_path: String,
    /// The source with the ops applied. Written only by `reapply` (and the test seam `set_patched`), which keep
    /// `read_err` and `cards` in step with it (Note GP8): never assign it elsewhere.
    pub patched: Arc<Vec<u8>>,
    /// Note GD2 (CQ1-CQ4): what the export writes, `patched` without its orphan blocks; rebuilt by `reapply`.
    pub out: Arc<Vec<u8>>,
    output_hash: std::cell::OnceCell<[u8; 32]>,
    /// How many blocks `out` dropped; None when the cleanup could not run (`cleanup_skip` says why).
    pub compaction: Option<usize>,
    pub cleanup_skip: Option<String>,
    /// The source's block count: blocks past it are ones the edits appended.
    source_blocks: u32,
    /// A process-unique id of the current edit state, new on every apply, undo, redo, revert and reload (Note CU2):
    /// the refusal lines key on it, not on the `Arc` address, which an allocation can reuse.
    pub rev: u64,
    pub model: NifModel,
    pub outcomes: Vec<Outcome>,
    /// Note GD16: per op, the shader type in effect when it applies, for a trailer op (`Field::Trailer`); made by
    /// `reapply`, so its row keeps naming the field it changed after a later type change.
    trailer_types: Vec<Option<u32>>,
    pub warnings: Vec<Warning>,
    /// validate_ops over the document's ops (B4/B5 key errors), recomputed with the ops in `reapply`.
    pub op_warnings: Vec<Warning>,
    /// B-P41: `PGP_ENV_SCALE` Warnings from the cached In game simulation (never blocking, never a new simulation).
    pub pg_warnings: Vec<Warning>,
    /// Every controller's editable keys by (controller, clip), `nif::edit::keys_of`; rebuilt in `reapply`, never
    /// per frame (F23). B7 adds the clip entries.
    pub keys: BTreeMap<(u32, Option<u32>), Result<KeyData, String>>,
    pub source_warnings: Vec<Warning>,
    pub selection: Selection,
    pub solo: bool,
    pub check_exists: bool,
    /// (applied, conflicts) when the source hash differed from the document's.
    pub source_changed: Option<(usize, usize)>,
    /// OD3 warning text.
    pub generated: Option<String>,
    pub le_mesh: bool,
    /// The last failure (apply, save, undo text); `MeshesModel` moves it to its own `error`.
    pub error: Option<String>,
    /// Every enabled copy of the NIF (the store's order), for the placement check and the PGPatcher re-run note.
    pub copies: Vec<PathCopy>,
    /// The shape cards of the edited bytes (`shape_views` of `reapply`'s one scan of `patched`, Note GP8), rebuilt by
    /// every `reapply` (Note CZ1; was the scan's cards of `source_copy`, final review I1).
    pub cards: Vec<ShapeView>,
    /// Note GP8: `read_back`'s text for `patched` from the same scan; `export_block` reads it, never scans.
    read_err: Option<String>,
    /// Meshes UI T2: each shape's controllers line ("2: Emissive multiple, Alpha (clip)"), by shape block; rebuilt with
    /// `cards`.
    pub card_ctrls: HashMap<u32, String>,
    /// The placement check (spec §8.2); None without an MO2 instance.
    pub placement: Option<Placement>,
    /// Why "Export NIF" is disabled, from the in-memory state (`export_block`), kept current by every change.
    pub blocked: Option<String>,
    /// Note GP8: the `rev` `refresh_blocked` last ran for; `edit_checks` skips a check it already made.
    blocked_rev: u64,
    /// Note GD1: this edit's worklist rows, rebuilt with `blocked` (a new `Arc` only when they change, rule 9.1).
    pub problems: Arc<Vec<NifProblem>>,
    /// Note CS: what a shader type change also did to the flags, until the next change.
    pub notice: Option<(u32, String)>,
    /// The last export's result line, and whether it is an error. While `partial` holds, an op change keeps it: it is
    /// the reason the session stays pending.
    pub export_note: Option<(String, bool)>,
    /// Rulings E6-I, E6-N: an export wrote its NIF (the SHA-256 hex of those bytes) and not its record. Its one use:
    /// the next Export may replace that NIF without the Overwrite question (`foreign_hash`), and with no record and no
    /// ops it names the undone edit (`undone_export`). Pending is worked out from disk (`nif_drift`). In memory only.
    partial: Option<String>,
    #[cfg(feature = "test-hooks")]
    fail_record_write_after_nif: bool,
    /// Ruling E6-N: the installed NIF is not the one the record names (`derive_export`, read from disk).
    nif_drift: bool,
    /// Ruling E6-O: a record that blocked was replaced by one that does not load: why the export may not replace it.
    record_err: Option<String>,
    /// Ruling E6-J: the SHA-256 of the source the export record was built from (taken from the record, or set by an
    /// export); None without a record. A source change forces a re-export only when the source differs from it.
    record_source: Option<String>,
    /// Export is blocked with this reason: the export folder's record did not load (Note GD12), or (`switch_failed`)
    /// a project switch could not save the edits anywhere and they are still open here.
    pub retarget_error: Option<String>,
    /// Note GD20: the failed export folder change behind `retarget_error`: (root, its record, that file's length and
    /// time). The same key is not tried again, so a bad folder is read once, not each frame.
    retarget_fail: Option<RetargetKey>,
    /// Note GD23: `doc.pending()` (it serialises and hashes the ops) keyed on (rev, op count, export record's hash).
    pending_cache: std::cell::RefCell<Option<PendingKey>>,
    /// Meshes UI T5b: the other weight file (`x_0.nif` ↔ `x_1.nif`) when the scan has it, set when the session opens.
    /// The game uses `_1` only at weight 100, so a heel height belongs in both; the editor edits one file at a time.
    pub weight_sibling: Option<String>,
    /// A process-unique id of this session (T5b review Important 1): UI state that belongs to one session keys on it.
    pub session: u64,
    /// `nif::edit::apply` failed: the patched bytes are stale.
    apply_err: Option<String>,
    /// `render3d::parse(&patched)`, once per change.
    parsed: Arc<ParsedNif>,
    /// What the preview animates.
    pub playing: Playing,
    /// The picked clip's name (Note CU1): a revert can move another clip onto its block.
    playing_name: Option<String>,
    /// Per animated shape: its parsed material and its tracks for `playing`. Rebuilt by `reapply` and
    /// `set_playing`, never per frame (F22, F23).
    anim: Vec<(ShapeId, MaterialState, Vec<Track>)>,
    /// What `playing` does to the nodes, and what a pose needs of the file; `None` when nothing moves. As `anim`.
    pub motion: Motion,
    rig: Option<Rig>,
    /// The viewport has places from here.
    placed: bool,
    /// The clock time whose materials and places the viewport shows; None after anything sent un-animated materials.
    anim_shown: Option<f32>,
    /// The last `edit_changed` store lookup failed: the next change looks every shape up again (Note GP9).
    lookup_failed: bool,
    /// The shapes the last `tick_anim` animated (D15: one that leaves gets its file material back).
    anim_last: Vec<ShapeId>,
    /// v2 B8 fix F1: per shape, the files that can patch it (keyed on its slots and the JSON generation) and its
    /// last simulation (keyed on its parsed material, the JSON generation and the presence epoch). The NIF path is the
    /// session's own, so it needs no key.
    sim_cache: BTreeMap<ShapeId, SimCache>,
    /// `simulate_shape` calls so far (the cache's misses).
    #[cfg(feature = "test-hooks")]
    pub sim_runs: usize,
    /// Entries `shape_matches` tested to find candidates (fix round 2: the index keeps this far below a full scan).
    #[cfg(feature = "test-hooks")]
    pub match_tests: usize,
    /// v2 B8: In game (simulated) is showing: each shape's simulated material and its lines. None on Edited source.
    /// `preview_nif` draws these materials, so `materials()` and every `before` follow the shown side.
    pub in_game: Option<Vec<(ShapeId, MaterialState, Vec<String>)>>,
    /// Note GH1: on Edited source, the slot paths the simulation replaces on every shape naming them (empty In game
    /// and before the JSON lands). `MeshesModel::poll` lists the missing ones apart.
    pub pg_supplied: Vec<String>,
    /// A merged (drag) push not saved yet.
    unsaved: bool,
    /// The merge key of the drag whose ops are the last ones, and how many; a push with the same key and count
    /// replaces those ops.
    drag: Option<(String, usize)>,
}

/// One shape's cached In game work (fix F1): the candidate files for (slots, JSON generation) and the simulation
/// for (parsed material, JSON generation, presence epoch: `pg_entries::Presence`, moved by every scan and store
/// change; `u64::MAX` marks a result that met an errored lookup and is never reused).
#[derive(Default)]
struct SimCache {
    #[allow(
        clippy::type_complexity,
        reason = "a cache entry: the key fields (slots, JSON generation) then the cached value, matched by position where the cache is read and filled; a named struct would only rename the tuple fields"
    )]
    cands: Option<(Vec<nif::path::TexPath>, u64, Vec<(usize, Vec<usize>)>)>,
    #[allow(
        clippy::type_complexity,
        reason = "a cache entry: the key fields (material, JSON generation, presence epoch) then the cached value, matched by position where the cache is read and filled; a named struct would only rename the tuple fields"
    )]
    out: Option<(MaterialState, u64, u64, (MaterialState, Vec<String>))>,
}

/// Under the toggle when `show_edit_preview` failed and a plain copy shows (fix F8).
pub const EDIT_HIDDEN: &str = "Your edit could not be shown. Switch to In game or Source to retry.";

/// The idle reason Export NIF is off: drawn neutral, not as a block (review Minor 5).
pub const NO_EDITS: &str = "No edits to export.";
pub const RERUN_PGPATCHER: &str = "Re-run PGPatcher so its output includes this edit.";
/// No export folder chosen: the edit works and autosaves, its export waits (Note GD5); FB1's reason, word for word.
pub const NO_EXPORT_FOLDER: &str = crate::model::review::NO_EXPORT_FOLDER;
/// Note GD2: why the export skips a row with a file Tessalith did not write.
pub const NIF_UNANSWERED: &str =
    "the file on disk was not written by Tessalith: answer Keep or Overwrite on its row";
pub const NIF_KEPT: &str = "you kept the file on disk";
pub const NIF_CHANGED_SINCE: &str = "changed on disk since you answered";
/// Note IV2: the edit is not the one Review showed when its Export was pressed.
pub const NIF_EDITED_SINCE: &str =
    "the edit changed after you pressed Export. Open Review again to export it.";
/// Note IV2: the edit Review showed is no longer there to write.
pub const NIF_GONE_SINCE: &str =
    "the edit was undone after you pressed Export, so it was not exported.";
/// Ruling E6-N: the installed NIF is not the one the export record names (a partial export, or a NIF replaced since);
/// Export this NIF repairs it, so this is its hover while it is on.
pub const NIF_NOT_RECORDED: &str =
    "The exported NIF is not the one last recorded: Export this NIF writes these edits and their record again";
/// Ruling E6-N: no ops, and the installed NIF holds an edit since undone; nothing is written for it.
pub const NIF_UNDONE: &str =
    "The exported NIF holds an edit that was undone. Restore the edit before exporting again.";
/// Ruling E6-S3: no ops (after edits), and an export of this NIF is installed with no record: nothing is written, and
/// the words do not claim to know who wrote it.
pub const NIF_INSTALLED_UNRECORDED: &str =
    "an export of this NIF is in the export folder and Tessalith holds no \
     record of it; with no edits, nothing is written";
/// Note GP10: the write found a file Tessalith did not write that the row had not (it changed in between).
pub const NIF_FOREIGN_AT_WRITE: &str =
    "the file on disk changed before the write: answer Keep or Overwrite on its row";
/// FS-C79 (FS-C122 F2): the file an Overwrite answer was given for is gone by the write; nothing is created there.
pub const NIF_GONE_SINCE_ANSWER: &str =
    "the file you chose to overwrite is gone, so nothing was written; export again to write it as new";

/// Why an `ExportOutcome::Foreign` was not written: a file is there (`seen`, its hash read), or the answered one is gone.
fn foreign_text(seen: bool) -> &'static str {
    match seen {
        true => NIF_FOREIGN_AT_WRITE,
        false => NIF_GONE_SINCE_ANSWER,
    }
}
/// Note GD2 (was CQ5's under-button line): the export will write the patch without dropping orphan blocks.
pub const NO_CLEANUP: &str =
    "Exports without cleanup: the file has a block Tessalith does not understand";

/// Note GD2: one NIF with pending edits, as the Review lists it. `foreign`: SHA-256 of the file at the export path
/// when Tessalith did not write it (the row waits for an answer); `answer`: the user's, while that file still has
/// the hash it was given for; `compaction`: the orphan blocks the export drops (None when it cannot clean up).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NifReviewRow {
    pub export_note: Option<String>,
    pub draft_removals: Vec<PathBuf>,
    pub nif_matches: bool,
    pub record: PathBuf,
    pub record_move_aside: Option<PathBuf>,
    pub draft_backup: Option<PathBuf>,
    pub draft: PathBuf,
    pub draft_unsaved: bool,
    pub kept_backup: Option<KeptBackup>,
    pub path: String,
    pub mod_name: String,
    pub blocked: Option<String>,
    pub foreign: Option<[u8; 32]>,
    pub answer: Option<GuardChoice>,
    pub compaction: Option<usize>,
}

/// An older transfer record kept the previous draft ID. Its snapshot is incomplete when the ops match.
struct LegacyTransfer {
    ops: Vec<DocOp>,
    hash: Option<String>,
    installed: bool,
}

/// What the installed NIF at an export path was when it was last read. A completed edit also refreshes a
/// timestamp-preserving replacement. Drag ticks reuse the installed digest.
pub(super) struct SeenNif {
    meta: Option<(u64, Option<std::time::SystemTime>)>,
    rev: Option<u64>,
    at: Instant,
    hash: Result<Option<[u8; 32]>, String>,
}

/// How long, at least, a closed edit's row stands before its installed file is looked at again; up to twice that, so
/// many edits are not all looked at in one frame. The write always looks.
const CLOSED_LOOK: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Default)]
pub(super) struct InstalledNif {
    foreign: Option<[u8; 32]>,
    matches_output: bool,
}

pub(super) type ForeignCache = HashMap<PathBuf, SeenNif>;

/// Note KG: a saved, closed edit with something to export. Its session is the one that was closed, or one read from
/// its draft.
// shortcut: each holds its NIF in memory (a few MB); keep only what the row needs if users edit hundreds of meshes
#[derive(Default)]
pub(super) struct ClosedEdit {
    session: Option<NifEdit>,
    /// `NifEdit::saved_meta` when the session was closed or read.
    draft: SavedMeta,
    /// The draft is to be read (again): `load_closed`.
    stale: bool,
    /// Why the draft could not be opened.
    failed: Option<String>,
}

/// `MeshesModel::mo2_look`: the scanned MO2 instance (None: a plain folder is scanned), and whether its modlist names the
/// export mod.
pub(super) struct Mo2Look {
    instance: Option<Option<Instance>>,
    listed: std::cell::OnceCell<bool>,
}

/// The hashes of the draft and of the file the session was opened from, `None` for one that is not there.
type SavedMeta = [Option<String>; 2];

/// Note KG: a closed edit while the last scan was cancelled or failed.
pub const CLOSED_UNSCANNED: &str =
    "The last Meshes scan did not finish. Scan again to export this edit.";
/// Note KG: a closed edit while the open one can't take the chosen export folder.
pub const CLOSED_FOLDER: &str =
    "The open NIF edit can't use the chosen export folder. Close that edit or choose another folder.";
/// Note KG: a closed edit whose draft is not read yet.
pub const CLOSED_WAITS: &str = "Waits for the Meshes scan to finish.";
/// Note KG: a closed edit while no scan is open to find its source mesh in.
pub const CLOSED_NO_SCAN: &str = "Open the Meshes view and scan once, so this mesh can be found.";

/// H23 (Note IX): whether a pass of the egui context the edit panel draws in is running, and which one. The panel
/// registers it through `on_begin_pass` / `on_end_pass`; the model holds it with no egui type.
#[derive(Default)]
pub struct PassMarker {
    active: std::sync::atomic::AtomicBool,
    generation: AtomicU64,
}

impl PassMarker {
    /// A pass begins: a new generation.
    pub fn begin(&self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.active.store(true, Ordering::Relaxed);
    }

    /// The pass ends: nothing is published until the next one.
    pub fn end(&self) {
        self.active.store(false, Ordering::Relaxed);
    }

    fn now(&self) -> Option<u64> {
        self.active
            .load(Ordering::Relaxed)
            .then(|| self.generation.load(Ordering::Relaxed))
    }
}

/// What one pass's review row said about the file at the export path, for the edit panel's Diff… button: `key` is
/// `review_key` of the edit it was read from, `generation` the pass.
pub(super) struct ReviewFact {
    generation: u64,
    key: u64,
    foreign: bool,
}

/// Everything `nif_review_rows` reads for `foreign` besides the file: the revision, a drag in progress (its digest
/// expires at release), the export path, the expected hashes and the ownership. 64-bit SipHash: a clash needs a
/// second change landing on the same value between two uses in one frame.
fn review_key(e: &NifEdit) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (
        e.rev,
        e.drag.is_none(),
        &e.export_path,
        &e.data_path,
        &e.record_sha,
        &e.partial,
        e.other_owner(),
    )
        .hash(&mut h);
    h.finish()
}

/// `NifEdit::pending_cache`: (rev, op count, the export record's ops hash) and the pending state for them.
type PendingKey = (u64, usize, Option<String>, bool);

/// `NifEdit::retarget_fail`'s key: the root, its edit document and the document's (length, modified time).
type RetargetKey = (
    PathBuf,
    PathBuf,
    Option<(u64, Option<std::time::SystemTime>)>,
);

/// The copy an edit applies to: the first that is neither PGPatcher output, our chosen edit mod, the 1.x default
/// edit mod (spec §8.1; Note GD28: `mods\sdc NIF Edits` holds Tessalith's own earlier output), nor a folder holding
/// our edit document for this NIF (Note GQ3).
pub fn pick_source<'a>(
    copies: &'a [PathCopy],
    edit_mod: &Path,
    data_path: &str,
) -> Option<&'a PathCopy> {
    let legacy = |root: &str| {
        Path::new(&root.replace('/', "\\"))
            .file_name()
            .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(edit_doc::EDIT_MOD))
    };
    // Note GQ3: a folder holding our edit document for this NIF is one of our own exports.
    // shortcut: a folder whose .sdc\nif-edits was deleted is not recognised as ours, upgrade if users report it
    let ours =
        |root: &str| edit_doc::doc_path(Path::new(root), data_path).is_ok_and(|p| p.exists());
    copies.iter().find(|c| {
        !c.derived && !same_dir(Path::new(&c.root), edit_mod) && !legacy(&c.root) && !ours(&c.root)
    })
}

pub fn generated_warning(origin: &str) -> Option<String> {
    let o = origin.to_ascii_lowercase();
    GENERATED_HINTS
        .iter()
        .any(|h| o.contains(h))
        .then(|| format!("{origin} is generated by a tool: its next run will overwrite this edit."))
}

const SLSF1_ENVIRONMENT_MAPPING: u32 = 1 << 7;
const SLSF1_MODEL_SPACE_NORMALS: u32 = 1 << 12;
const SLSF2_GLOW_MAP: u32 = 1 << 6;
const SLSF2_BACK_LIGHTING: u32 = 1 << 27;
/// The CS/PGPatcher TruePBR slot meanings, as the set editor's slot kinds name them.
const PBR_SLOTS: [&str; 9] = [
    "Diffuse",
    "Normal",
    "Emissive",
    "Height",
    "Unused",
    "RMAOS",
    "Coat / Fuzz",
    "Subsurface",
    "Unused",
];

/// The Shader tab's name of texture-set slot `slot` (spec §7, F§1.3).
pub fn edit_slot_label(shader_type: u32, slsf1: u32, slsf2: u32, slot: usize) -> &'static str {
    if slsf2 & SLSF2_TRUE_PBR != 0 {
        return PBR_SLOTS.get(slot).copied().unwrap_or("Unused");
    }
    match (slot, shader_type) {
        (0, _) => "Diffuse",
        (1, _) => "Normal",
        (2, 5) => "Skin",
        (2, 6) => "Hair",
        (2, 2) => "Glow",
        (2, _) if slsf2 & SLSF2_GLOW_MAP != 0 => "Glow",
        (2, _) => "Rim / back-light",
        (3, 4) => "Detail",
        (3, _) => "Height",
        (4, 16) => "Eye env cube",
        (5, 16) => "Eye env mask",
        (4, 1) => "Env cube",
        (5, 1) => "Env mask",
        (4, _) if slsf1 & SLSF1_ENVIRONMENT_MAPPING != 0 => "Env cube",
        (5, _) if slsf1 & SLSF1_ENVIRONMENT_MAPPING != 0 => "Env mask",
        (4, _) => "Env cube",
        (5, _) => "Env mask",
        (6, 11) => "Inner layer",
        (6, 4) => "Face tint",
        (6, _) => "Inner layer / tint",
        (7, _) if slsf2 & SLSF2_BACK_LIGHTING != 0 => "Back-light",
        (7, _) if slsf1 & SLSF1_MODEL_SPACE_NORMALS != 0 => "Model-space specular",
        (7, _) => "Back-light / specular",
        _ => "Unused",
    }
}

/// Note GH7: the name the form shows for texture-set slot `slot` (0-based, the NIF's index). A True PBR set uses the
/// set editor's card names for PGPatcher slots 3, 7 and 8 (Notes NZ5, NZ6); every other slot keeps
/// [`edit_slot_label`]'s own name (the set editor names only the True PBR slots).
pub fn edit_slot_shown(shader_type: u32, slsf1: u32, slsf2: u32, slot: usize) -> &'static str {
    match slot {
        2 | 6 | 7 if slsf2 & SLSF2_TRUE_PBR != 0 => slot_name(Some(SlotNames::Pbr), slot as u8 + 1),
        _ => edit_slot_label(shader_type, slsf1, slsf2, slot),
    }
}

/// The four texture clamp modes in nif.xml's `TexClampMode` order (S is U, T is V).
pub const CLAMP_MODE_LABELS: [&str; 4] = [
    "Clamp both",
    "Clamp U, wrap V",
    "Wrap U, clamp V",
    "Wrap both",
];

/// A clamp mode in words; a value outside 0-3 reads "Other (n)".
pub fn clamp_mode_label(n: u32) -> String {
    match CLAMP_MODE_LABELS.get(n as usize) {
        Some(l) => (*l).to_string(),
        None => format!("Other ({n})"),
    }
}

/// A field in words, as the tabs name it (Meshes UI T3: no `Slsf1` or `UvOffset(0)` in the pending list).
pub fn field_label(f: Field) -> String {
    let axis = |n: u8| ["U", "V"].get(n as usize).copied().unwrap_or("?");
    let rgb = |n: u8| ["R", "G", "B"].get(n as usize).copied().unwrap_or("?");
    match f {
        Field::ShaderType => "Shader type".into(),
        Field::Slsf1 => "Shader flags 1".into(),
        Field::Slsf2 => "Shader flags 2".into(),
        Field::UvOffset(n) => format!("UV offset {}", axis(n)),
        Field::UvScale(n) => format!("UV scale {}", axis(n)),
        Field::EmissiveColor(n) => format!("Emissive colour {}", rgb(n)),
        Field::EmissiveMultiple => "Emissive multiple".into(),
        Field::ClampMode => "Texture wrap".into(),
        Field::Alpha => "Shader alpha".into(),
        Field::Refraction => "Refraction strength".into(),
        Field::Glossiness => "Glossiness".into(),
        Field::SpecularColor(n) => format!("Specular colour {}", rgb(n)),
        Field::SpecularStrength => "Specular strength".into(),
        Field::LightingEffect1 => "Lighting effect 1".into(),
        Field::LightingEffect2 => "Lighting effect 2".into(),
        // `field_name` names it from the shader type (Note GD1); this is the fallback for a type without names.
        Field::Trailer(n) => format!("Shader type value {}", n + 1),
        Field::AlphaFlags => "Alpha flags".into(),
        Field::AlphaThreshold => "Alpha threshold".into(),
        Field::CtrlFlags => "Controller flags".into(),
        Field::Frequency => "Frequency".into(),
        Field::Phase => "Phase".into(),
        Field::StartTime => "Start".into(),
        Field::StopTime => "Stop".into(),
        Field::Variable => "Controlled variable".into(),
        Field::InterpValue(n) => format!("Interpolator value {}", n + 1),
    }
}

/// Field `f` of block `block` in words: a trailer value by its name for the block's shader type (Note GD1).
pub fn field_name(m: &NifModel, block: u32, f: Field) -> String {
    let trailer = |n: u8| {
        let l = m.lighting.get(&block)?;
        l.lighting.params.trailer.names().get(n as usize).copied()
    };
    match f {
        Field::Trailer(n) => trailer(n).map_or_else(|| field_label(f), str::to_string),
        _ => field_label(f),
    }
}

/// A short name of what an op changes, for the pending list's and the worklist's rows. `m` is the model the op
/// applied to (its anchor's block is current after `reapply`).
pub fn op_label(op: &Op, m: &NifModel) -> String {
    let (what, at) = match op {
        Op::SetField { at, field, .. } | Op::SetBits { at, field, .. } => {
            (field_name(m, at.block, *field), at)
        }
        // Note GH7: slots count from 1 like the set editor.
        Op::SetTexturePath { at, slot, .. } => (format!("Texture slot {}", slot + 1), at),
        Op::SplitAlpha { at } => ("Split alpha".into(), at),
        Op::AddAlpha { at, .. } => ("Add alpha".into(), at),
        Op::RemoveAlpha { at } => ("Remove alpha".into(), at),
        Op::AddExtra { at, name, .. } => (format!("Add extra data {name}"), at),
        Op::EditExtra { at, .. } => ("Edit extra data".into(), at),
        Op::RemoveExtra { at } => ("Remove extra data".into(), at),
        Op::SetKeys { at, .. } => ("Edit keys".into(), at),
        Op::AddController { at, .. } => ("Add controller".into(), at),
        Op::RemoveController { at } => ("Remove controller".into(), at),
    };
    match &at.shape {
        Some(s) => format!("{s}: {what}"),
        None => what,
    }
}

/// Note GD16: for each trailer op, the shader type of its block when it applies: the last type change before it on
/// that block, else the type the first later change started from, else the block's type now. Note GD22: only changes
/// that applied count (one applies only from its `base`), so a change that conflicted names nothing.
fn trailer_types(ops: &[Op], outcomes: &[Outcome], m: &NifModel) -> Vec<Option<u32>> {
    let type_change = |block: u32, (o, out): (&Op, &Outcome)| match (o, out) {
        (_, Outcome::Conflict(_) | Outcome::Refused(_)) => None,
        (
            Op::SetField {
                at,
                field: Field::ShaderType,
                value: Value::U32(v),
                base: Value::U32(b),
            },
            _,
        ) if at.block == block => Some((*v, *b)),
        _ => None,
    };
    ops.iter()
        .enumerate()
        .map(|(i, op)| {
            let Op::SetField {
                at,
                field: Field::Trailer(_),
                ..
            } = op
            else {
                return None;
            };
            let b = at.block;
            ops[..i]
                .iter()
                .zip(outcomes)
                .rev()
                .find_map(|o| type_change(b, o).map(|(v, _)| v))
                .or_else(|| {
                    ops.iter()
                        .zip(outcomes)
                        .skip(i + 1)
                        .find_map(|o| type_change(b, o).map(|(_, base)| base))
                })
                .or_else(|| m.lighting.get(&b).map(|l| l.lighting.shader_type))
        })
        .collect()
}

impl NifEdit {
    /// [`op_label`] of op `i`, a trailer field named by the shader type in effect when it applied (Note GD16).
    pub fn op_label_at(&self, i: usize) -> String {
        let Some(d) = self.doc.ops.get(i) else {
            return String::new();
        };
        match (&d.op, self.trailer_types.get(i).copied().flatten()) {
            (
                Op::SetField {
                    at,
                    field: Field::Trailer(n),
                    ..
                },
                Some(t),
            ) => {
                let name = LightingTrailer::names_of_type(t)
                    .get(*n as usize)
                    .map_or_else(|| field_label(Field::Trailer(*n)), |s| s.to_string());
                match &at.shape {
                    Some(s) => format!("{s}: {name}"),
                    None => name,
                }
            }
            (op, _) => op_label(op, &self.model),
        }
    }
}

/// The undo step's name for an op (Note GD4): "Set shader type", "Remove controller".
pub fn op_name(op: &Op) -> String {
    match op {
        Op::SetField { field, .. } | Op::SetBits { field, .. } => {
            let f = field_label(*field);
            // "Shader type" reads "Set shader type"; an initialism ("UV offset U") keeps its case.
            let mut c = f.chars();
            match (c.next(), c.next()) {
                (Some(a), Some(b)) if b.is_lowercase() => {
                    format!("Set {}{}", a.to_lowercase(), &f[a.len_utf8()..])
                }
                _ => format!("Set {f}"),
            }
        }
        Op::SetTexturePath { .. } => "Set texture path".into(),
        Op::SplitAlpha { .. } => "Split alpha".into(),
        Op::AddAlpha { .. } => "Add alpha".into(),
        Op::RemoveAlpha { .. } => "Remove alpha".into(),
        Op::AddExtra { .. } => "Add extra data".into(),
        Op::EditExtra { .. } => "Edit extra data".into(),
        Op::RemoveExtra { .. } => "Remove extra data".into(),
        Op::SetKeys { .. } => "Edit keys".into(),
        Op::AddController { .. } => "Add controller".into(),
        Op::RemoveController { .. } => "Remove controller".into(),
    }
}

/// The shape's lighting shader's LSCF var-8 (Env map scale) controller, if its chain has one.
fn env_scale_ctrl(m: &NifModel, sm: &ShapeModel) -> Option<u32> {
    let l = m.lighting.get(&sm.shader?)?;
    l.prop.ctrls.iter().copied().find(|c| {
        m.ctrls.get(c).is_some_and(|c| {
            &*c.class == "BSLightingShaderPropertyFloatController" && c.var == Some(8)
        })
    })
}

/// `op` (a later tick of the same drag as `old`) takes `old`'s base: the value the drag started from.
fn keep_base(op: &mut Op, old: &Op) {
    match (op, old) {
        (Op::SetField { base, .. }, Op::SetField { base: b, .. }) => *base = *b,
        (Op::SetBits { base, .. }, Op::SetBits { base: b, .. }) => *base = *b,
        (Op::SetTexturePath { base, .. }, Op::SetTexturePath { base: b, .. }) => base.clone_from(b),
        (Op::EditExtra { base, .. }, Op::EditExtra { base: b, .. }) => base.clone_from(b),
        (Op::SetKeys { base, .. }, Op::SetKeys { base: b, .. }) => base.clone_from(b),
        _ => {}
    }
}

/// What `pick_draft` decided.
struct Picked {
    /// The document that opens (None: the project has none and no autosave won).
    doc: Option<EditDoc>,
    /// GD11's lines for Messages.
    lines: Vec<String>,
    /// The project's draft as read (id checked) and the fingerprint of its bytes; None when there is none.
    draft: Option<(EditDoc, String)>,
    /// The draft is the document (it won, or nothing else did).
    draft_won: bool,
    /// The kept autosave of the draft's id won, with the fingerprint of the bytes read: the session holds it.
    kept: Option<(PathBuf, String)>,
    /// The kept autosave of the draft's id lost: the next save moves it aside (ruling E6-D).
    kept_older: Option<(PathBuf, String)>,
    /// The plain autosave won: the fingerprint of the bytes read.
    plain: Option<String>,
    /// Ruling E6-K: a candidate newer than the winner so far could not be read (the reason): `open` shows the winner,
    /// but nobody can say the next open would.
    unreadable: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KeptBackup {
    pub path: PathBuf,
    pub last_error: Option<String>,
}

struct KeptLoser {
    path: PathBuf,
    fp: String,
    backup: KeptBackup,
}

impl KeptLoser {
    fn new((path, fp): (PathBuf, String)) -> Self {
        let backup = KeptBackup {
            path: backup_name(&path),
            last_error: None,
        };
        Self { path, fp, backup }
    }
}

fn backup_names(path: &Path) -> impl Iterator<Item = PathBuf> + '_ {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    (secs..).map(move |s| {
        #[cfg(feature = "test-hooks")]
        BACKUP_PROBES.with(|n| n.set(n.get() + 1));
        path.with_file_name(format!("{stem}.{s}.toml"))
    })
}

fn backup_name(path: &Path) -> PathBuf {
    backup_names(path)
        .find(|p| !p.exists())
        .expect("free timestamp")
}

pub fn record_move_aside(record: &Path) -> Result<PathBuf, String> {
    let secs = file_meta(record)
        .and_then(|(_, time)| time)
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    let stem = record.file_stem().unwrap_or_default().to_string_lossy();
    for n in 1u64.. {
        #[cfg(feature = "test-hooks")]
        BACKUP_PROBES.with(|n| n.set(n.get() + 1));
        let suffix = if n == 1 {
            String::new()
        } else {
            format!("-{n}")
        };
        let path = record.with_file_name(format!("{stem}.{secs}{suffix}.toml"));
        match std::fs::symlink_metadata(&path) {
            Ok(_) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(path),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
    Err(format!("No free backup name for {}", record.display()))
}

#[cfg(windows)]
fn check_removable(path: &Path) -> std::io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt as _;
    const DELETE: u32 = 0x0001_0000;
    let file = std::fs::File::options().access_mode(DELETE).open(path)?;
    if file.metadata()?.permissions().readonly() {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

/// Note GD11, rulings E6-D and E6-H: the one recovery decision, for `open` in a project, for the live carry-over into
/// one (`NifEdit::retarget`) and for what is durable (`NifEdit::durable`, ruling E6-G). It reads the project's draft
/// at `draft_path` (Err when it does not load: it is never overwritten), then weighs the kept autosave of its id, then
/// the plain autosave `autosave`, each against the winner so far: the newest of the three wins, the earlier file at
/// equal times (the draft first, GD24). Reads only.
fn pick_draft(
    draft_path: &Path,
    autosave: Option<&Path>,
    data_path: &str,
) -> Result<Picked, String> {
    pick_from(draft_path, autosave, data_path, true, None)
}

/// `pick_draft`; `with_plain` false: the plain autosave is not a candidate (only the project's own files count; the
/// kept autosaves are still found beside `autosave`).
fn pick_from(
    draft_path: &Path,
    autosave: Option<&Path>,
    data_path: &str,
    with_plain: bool,
    carry_id: Option<&str>,
) -> Result<Picked, String> {
    let draft = edit_doc::load_fp(draft_path)?.map(|(d, fp)| (checked_id(d), fp));
    let mut p = Picked {
        doc: draft.as_ref().map(|(d, _)| d.clone()),
        lines: vec![],
        draft_won: draft.is_some(),
        draft,
        kept: None,
        kept_older: None,
        plain: None,
        unreadable: None,
    };
    // ruling E6-P: a candidate whose presence cannot be told is not absent: no one can say what the next open loads
    let mut unknown = None;
    let mut there = |f: &Path| {
        let (is, why) = present(f);
        unknown = unknown.take().or(why);
        is
    };
    let k = p
        .doc
        .as_ref()
        .and_then(|d| d.id.as_deref())
        .or(carry_id)
        .zip(autosave.and_then(autosave_dir))
        .map(|(i, dir)| edit_doc::kept_autosave_path(dir, data_path, i))
        .filter(|k| there(k));
    let a = autosave.filter(|a| with_plain && there(a));
    p.unreadable = unknown;
    // ruling E6-H: the file whose document is the current winner; each next candidate is weighed against it
    let mut winner = draft_path.to_path_buf();
    if let Some(k) = k {
        let (s, l, r) = recover_from(p.doc.take(), &winner, &k, data_path);
        p.doc = s;
        p.lines.extend(l);
        match r {
            Recovery::Won(fp) => {
                p.kept = Some((k.clone(), fp));
                p.draft_won = false;
                winner = k;
            }
            // ruling E6-L: remembered with the bytes it holds now; other bytes there later are left alone
            Recovery::Older(fp) => p.kept_older = Some((k, fp)),
            Recovery::Stays => {}
            Recovery::Unreadable(why) => p.unreadable = Some(why),
        }
    }
    if let Some(a) = a {
        let (s, l, r) = recover_from(p.doc.take(), &winner, a, data_path);
        p.doc = s;
        p.lines.extend(l);
        match r {
            Recovery::Won(fp) => {
                p.plain = Some(fp);
                p.draft_won = false;
                // a kept autosave the plain one beat is moved aside at the next save, like one the draft beat; ruling
                // E6-Q: a loser the draft already beat stays remembered (never overwritten with None)
                if let Some(k) = p.kept.take() {
                    p.kept_older = Some(k);
                }
            }
            Recovery::Unreadable(why) => p.unreadable = Some(why),
            Recovery::Older(_) | Recovery::Stays => {}
        }
    }
    Ok(p)
}

/// What `recover_from` did with an autosave.
#[derive(PartialEq)]
enum Recovery {
    /// It is the document: the fingerprint of the bytes read.
    Won(String),
    /// The draft is newer (or as new): the autosave stays as it is (the fingerprint of its bytes, read: ruling E6-P3).
    Older(String),
    /// It is gone: nothing to offer.
    Stays,
    /// It is newer but does not load (the reason): it stays for the user, and no one can say what the next open loads.
    Unreadable(String),
}

/// Note GD11: with a project open, an autosave `a` of the NIF (the plain one, or the kept one of the draft's id) that
/// is newer than `winner`, the file the current document `saved` came from (the project's draft, or a kept autosave
/// that beat it; ruling E6-H), or there is no document, is offered: it is the document, and the session owns it (its
/// first save in the project removes it). An older one stays, named in Messages. The draft's id stays the
/// document's. Returns (document, Messages lines, what happened to `a`).
fn recover_from(
    saved: Option<EditDoc>,
    winner: &Path,
    a: &Path,
    data_path: &str,
) -> (Option<EditDoc>, Vec<String>, Recovery) {
    let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified());
    if saved.is_some() {
        match (mtime(a), mtime(winner)) {
            (Ok(t), Ok(w)) if t <= w => {
                // ruling E6-P3: an older file is still read: contents that cannot be read are "cannot tell"
                return match edit_doc::fingerprint(a) {
                    Ok(Some(fp)) => {
                        let line = format!(
                            "Older edits of {data_path} stay autosaved in {}.",
                            a.display()
                        );
                        (saved, vec![line], Recovery::Older(fp))
                    }
                    Ok(None) => (saved, vec![], Recovery::Stays),
                    Err(e) => {
                        let line =
                            format!("The autosave {} cannot be read and stays: {e}", a.display());
                        (saved, vec![line.clone()], Recovery::Unreadable(line))
                    }
                };
            }
            (Ok(_), Ok(_)) => {}
            // ruling E6-P: an order that cannot be told is not "older": no one can say which the next open loads
            (Err(e), _) | (_, Err(e)) => {
                let line = format!(
                    "The autosave {} cannot be weighed against {} and stays: {e}",
                    a.display(),
                    winner.display()
                );
                return (saved, vec![line.clone()], Recovery::Unreadable(line));
            }
        }
    }
    match edit_doc::load_fp(a) {
        Ok(Some((mine, fp))) => {
            let mut mine = checked_id(mine);
            let line = match &saved {
                None => format!(
                    "Recovered the edits of {data_path} autosaved in {}.",
                    a.display()
                ),
                Some(_) => format!(
                    "The newer edits of {data_path} autosaved in {} opened instead of {}'s saved edits; those are \
                     kept aside at the next save.",
                    a.display(),
                    winner.display()
                ),
            };
            if let Some(id) = saved.and_then(|s| s.id) {
                mine.id = Some(id);
            }
            (Some(mine), vec![line], Recovery::Won(fp))
        }
        Ok(None) => (saved, vec![], Recovery::Stays),
        // never deleted or overwritten: it stays for the user, and the project's draft opens
        Err(e) => {
            let line = format!("The autosave {} does not load and stays: {e}", a.display());
            (saved, vec![line.clone()], Recovery::Unreadable(line))
        }
    }
}

/// Ruling E6-E: a document read from disk keeps its id only when it has `new_id`'s form (`edit_doc::valid_id`);
/// otherwise it has none (a new one is made in memory), so a crafted id never reaches `kept_autosave_path`.
fn checked_id(mut d: EditDoc) -> EditDoc {
    d.id = d.id.filter(|i| edit_doc::valid_id(i));
    d
}

/// Ruling E6-P: whether the candidate `f` is a file: (false, None) when it is not there (or not a file), (false,
/// Some(why)) when that cannot be told (any metadata error other than "not found"): unknown is not absent.
fn present(f: &Path) -> (bool, Option<String>) {
    match std::fs::metadata(f) {
        Ok(m) => (m.is_file(), None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (false, None),
        Err(e) => (
            false,
            Some(format!("{} cannot be checked: {e}", f.display())),
        ),
    }
}

/// Delete only the bytes this session adopted or backed up (`fp`), hashed and deleted through one handle
/// (`publish::remove_if`, Note LY): other bytes stay where they are. Ok(true) when it deleted the file, Ok(false) when
/// none was there or it held other bytes; Err names a file that was not deleted and had to be kept under another name
/// (its own was taken meanwhile, or it could not be read), and any other failure.
fn remove_known(path: &Path, fp: &str) -> Result<bool, String> {
    use engine::publish::Removed;
    match engine::publish::remove_if(path, fp) {
        Ok(Removed::Removed) => Ok(true),
        Ok(Removed::Absent | Removed::Different) => Ok(false),
        Ok(Removed::KeptAs(kept)) => Err(format!(
            "{} changed, so it was not deleted; it is kept as {}",
            path.display(),
            kept.display()
        )),
        Ok(Removed::Unreadable { kept_at, error }) => Err(format!(
            "{} could not be read ({error}), so it was not deleted; it is kept as {}",
            path.display(),
            kept_at.display()
        )),
        // `remove_if` names the path in its errors
        Err(e) => Err(e.to_string()),
    }
}

/// `keep_aside`'s copy: `from`'s bytes written and synced through `file`, the handle whose `create_new` reserved `to`,
/// open until then. Ok(their fingerprint) once the name `to` holds them; a name another program took or emptied
/// meanwhile is never written, and the copy fails. A failed read or write removes the reservation only while it is
/// still empty (`publish::remove_if` of the empty file's hash).
fn copy_into(from: &Path, mut file: std::fs::File, to: &Path) -> Result<String, String> {
    use std::io::Write as _;
    let copied = std::fs::read(from).and_then(|bytes| {
        file.write_all(&bytes)?;
        file.sync_all()?;
        Ok(edit_doc::sha256_hex(&bytes))
    });
    drop(file);
    match copied {
        Ok(fp) if edit_doc::fingerprint(to).ok().flatten().as_deref() == Some(fp.as_str()) => {
            Ok(fp)
        }
        Ok(_) => Err(format!(
            "{} changed before the copy of {} reached it; nothing was written there",
            to.display(),
            from.display()
        )),
        Err(e) => {
            use std::fmt::Write as _;
            let mut why = format!("{}: {e}", from.display());
            let _ = match engine::publish::remove_if(to, &edit_doc::sha256_hex(b"")) {
                Ok(r) => match r.retained() {
                    Some(kept) => write!(why, "; {} is kept as {}", to.display(), kept.display()),
                    None => Ok(()),
                },
                Err(e) => write!(why, "; the empty {} was not removed: {e}", to.display()),
            };
            Err(why)
        }
    }
}

pub(crate) fn badge_key(path: &str) -> String {
    path.replace('\\', "/").to_ascii_lowercase()
}

fn disk_badge(draft: Option<EditDoc>, record: Option<EditDoc>) -> Option<DocBadge> {
    match draft {
        Some(mut d) => {
            match record {
                Some(r) if r.export.owner.is_none() || r.export.owner == d.id => {
                    d.export = r.export
                }
                None => d.export = ExportRec::default(),
                _ => {}
            }
            DocBadge::of(&d)
        }
        None => record.as_ref().and_then(DocBadge::of),
    }
}

fn is_legacy_draft(doc: &EditDoc) -> bool {
    doc.export.owner.is_none()
        && match doc.export.sha256 {
            Some(_) => doc.pending(),
            None => !doc.ops.is_empty(),
        }
}

/// The same ops in the same order; their statuses are worked out again on every apply, so they are not compared.
fn same_ops(a: &[DocOp], b: &[DocOp]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.op == y.op)
}

/// `theirs` are the first ops of `ours` (empty included): replacing `theirs` with `ours` erases no op.
fn starts(theirs: &[DocOp], ours: &[DocOp]) -> bool {
    theirs.len() <= ours.len() && same_ops(theirs, &ours[..theirs.len()])
}

/// A file's (length, modified time); None when it cannot be read.
fn file_meta(p: &Path) -> Option<(u64, Option<std::time::SystemTime>)> {
    std::fs::metadata(p)
        .ok()
        .map(|m| (m.len(), m.modified().ok()))
}

/// The folder the plain autosave lives in (`<dir>\nif-edits\<sha>.toml`), where kept autosaves go too.
fn autosave_dir(autosave: &Path) -> Option<&Path> {
    autosave.parent()?.parent()
}

impl NifEdit {
    /// Opens `source`, the bytes of `source_copy`, at `data_path`. The draft is read from the project's
    /// (`edit_doc::draft_path`), or from `autosave` with no project; neither: read-only with an in-memory document.
    /// With an export folder, the record supplies the export state unless another draft owns it. A saved
    /// document is loaded (Err when it is malformed or newer: it is never overwritten); when its source hash differs,
    /// its ops are re-anchored on the new source and `source_changed` counts the outcomes.
    pub fn open(
        source: Vec<u8>,
        source_copy: PathCopy,
        data_path: &str,
        project: Option<&Path>,
        export_root: Option<&Path>,
        autosave: Option<&Path>,
    ) -> Result<NifEdit, String> {
        edit_doc::win(data_path)?; // read-only too: the session never opens on such a path
        let (scan, model) = read_source(&source)?;
        let id = source_id(&source_copy, data_path, &source);
        let (edit_mod, record_path, export_path) = match export_root {
            Some(m) => (
                m.to_path_buf(),
                Some(edit_doc::doc_path(m, data_path)?),
                edit_doc::export_path(m, data_path)?,
            ),
            None => (PathBuf::new(), None, PathBuf::new()),
        };
        let draft_path = match project {
            Some(p) => edit_doc::draft_path(p, data_path)?,
            None => autosave.map(Path::to_path_buf).unwrap_or_default(),
        };
        // Note GD11: with a project, a newer kept autosave of the draft's id (a switch that could not save into the
        // project) or else a newer plain autosave is offered (`pick_draft`); with none the draft is the autosave.
        // Ruling E6-F: the fingerprints of what the session took as its own.
        let mut open_lines = vec![];
        let (mut kept_autosave, mut kept_fp, mut kept_older, mut plain_fp) =
            (None, None, None, None);
        let (saved, draft_fp) = match (project, draft_path.as_os_str().is_empty()) {
            (_, true) => (None, None),
            (None, false) => match edit_doc::load_fp(&draft_path)? {
                Some((d, fp)) => (Some(checked_id(d)), Some(fp)),
                None => (None, None),
            },
            (Some(_), false) => {
                let p = pick_draft(&draft_path, autosave, data_path)?;
                open_lines = p.lines;
                if let Some((k, fp)) = p.kept {
                    (kept_autosave, kept_fp) = (Some(k), Some(fp));
                }
                kept_older = p.kept_older;
                plain_fp = p.plain;
                // a draft the session does not show is not its own: the next save moves it aside (GD25)
                let draft_fp = p.draft.filter(|_| p.draft_won).map(|(_, fp)| fp);
                (p.doc, draft_fp)
            }
        };
        let record = match &record_path {
            Some(p) => edit_doc::load_fp(p)?,
            None => None,
        };
        let old = record
            .as_ref()
            .filter(|(r, _)| saved.is_none() && is_legacy_draft(r));
        let legacy = old.filter(|(r, _)| r.export.sha256.is_none());
        let legacy_fp = legacy.map(|(_, fp)| fp.clone());
        let legacy = legacy.and(record_path.clone());
        let recovered = kept_autosave.is_some() || plain_fp.is_some() || old.is_some();
        let draft_backup = (recovered && draft_fp.is_none() && draft_path.is_file())
            .then(|| record_move_aside(&draft_path))
            .transpose()?;
        // ruling E6-Y1: the file the session was opened from holds its ops until a later write elsewhere succeeds
        let held_at = match (&draft_fp, &kept_autosave, &plain_fp) {
            (Some(_), _, _) => Some(draft_path.clone()),
            (None, Some(k), _) => Some(k.clone()),
            (None, None, Some(_)) => autosave.map(Path::to_path_buf),
            _ => old.and(record_path.clone()),
        };
        let mut doc = saved
            .or_else(|| old.map(|(d, _)| checked_id(d.clone())))
            .unwrap_or_else(|| EditDoc::new(id.clone()));
        // the id every draft save writes (`write_draft` writes `doc`); a draft without one gets it with its next edit
        let id_on_disk = doc.id.is_some();
        if !id_on_disk {
            doc.id = Some(edit_doc::new_id(data_path));
        }
        if doc.dropped_clip_ops > 0 {
            open_lines.push(format!(
                "{data_path}: {} clip edit(s) dropped: NIF Edit no longer edits clips.",
                doc.dropped_clip_ops
            ));
        }
        let changed = doc.source.sha256 != id.sha256;
        if changed {
            doc.source = id; // saved with the next change; the statuses carry the conflicts
        }
        // The draft remembers its own record, also after a revert, Keep mine or a re-anchor made the two differ.
        let record_fp = doc.known_record.clone();
        let mut e = NifEdit {
            legacy,
            legacy_fp,
            draft_backup,
            record_needs_backup: false,
            id_on_disk,
            draft_export: doc.export.clone(),
            record_owner: None,
            record_sha: None,
            legacy_transfer: None,
            doc,
            history: NifHistory::default(),
            draft_path,
            project: project.map(Path::to_path_buf),
            record_path,
            foreign_record: None,
            record_fp,
            record_meta: None,
            export_path,
            edit_mod,
            autosave: autosave.map(Path::to_path_buf),
            draft_fp,
            plain_fp,
            kept_autosave,
            kept_fp,
            kept_line: None,
            kept_older: kept_older.map(KeptLoser::new),
            held_at,
            held_ops: vec![],
            held_stale: false,
            save_failed: false,
            switch_failed: false,
            switch_wording: false,
            switch_saved: false,
            #[cfg(feature = "test-hooks")]
            switch_save_attempts: 0,
            open_lines,
            source_blocks: block_count(&source),
            source: Arc::new(source),
            data_path: data_path.into(),
            patched: Arc::new(vec![]),
            out: Arc::new(vec![]),
            output_hash: Default::default(),
            compaction: None,
            cleanup_skip: None,
            rev: 0,
            source_warnings: validate(&model, None),
            model,
            outcomes: vec![],
            trailer_types: vec![],
            warnings: vec![],
            op_warnings: vec![],
            pg_warnings: vec![],
            keys: BTreeMap::new(),
            selection: Selection::Root,
            solo: false,
            check_exists: false,
            source_changed: None,
            generated: generated_warning(&source_copy.origin),
            source_copy,
            le_mesh: scan.le_mesh,
            error: None,
            copies: vec![],
            cards: vec![],
            read_err: None,
            card_ctrls: HashMap::new(),
            placement: None,
            blocked: None,
            blocked_rev: 0,
            problems: Arc::default(),
            notice: None,
            export_note: None,
            partial: None,
            #[cfg(feature = "test-hooks")]
            fail_record_write_after_nif: false,
            nif_drift: false,
            record_err: None,
            record_source: None,
            retarget_error: None,
            retarget_fail: None,
            pending_cache: Default::default(),
            weight_sibling: None,
            session: next_key(),
            apply_err: None,
            parsed: Arc::default(),
            playing: Playing::Free,
            playing_name: None,
            anim: vec![],
            motion: Motion::default(),
            rig: None,
            placed: false,
            anim_shown: None,
            lookup_failed: false,
            anim_last: vec![],
            sim_cache: BTreeMap::new(),
            #[cfg(feature = "test-hooks")]
            sim_runs: 0,
            #[cfg(feature = "test-hooks")]
            match_tests: 0,
            in_game: None,
            pg_supplied: vec![],
            // a recovered autosave is saved into the folder with the next save or close; an op re-anchored at open
            // makes the session unsaved too (below, ruling E6-J), so Export saves the draft first
            unsaved: recovered,
            drag: None,
        };
        if e.record_path.is_some() {
            e.take_record(record);
        }
        // Applying re-anchors each op on the current source: their new blocks and the patched bytes in one pass.
        let read = e.doc.ops.clone();
        e.reapply();
        if e.held_at.is_some() {
            e.held_ops.clone_from(&read); // what the file this session opened from holds
        }
        if !same_ops(&read, &e.doc.ops) {
            e.unsaved = true;
        }
        if changed {
            e.count_changed();
        }
        // Ruling E6-A: open writes nothing; a forced re-export (GQ1) is worked out again at each open
        Ok(e)
    }

    /// Takes the export folder's record (`edit_doc::load_fp` of `record_path`; None: never exported there): its export
    /// entry becomes the session's unless another draft owns it (ruling r4-1). A record exported from another source than the
    /// current one makes the edit pending (Note GQ1). Rulings E6-F, E6-L: a record with the session's ops,
    /// or the bytes it wrote there, is known as its own by its fingerprint; one holding nothing the session lacks (its
    /// ops empty or the first of the session's) may be replaced; any other is remembered (`foreign_record`) so the
    /// export never replaces it. An equal draft id is not ownership.
    fn take_record(&mut self, record: Option<(EditDoc, String)>) {
        self.record_meta = self.record_path.as_deref().and_then(file_meta);
        self.record_err = None;
        self.record_needs_backup = false;
        self.record_owner = record.as_ref().and_then(|(r, _)| r.export.owner.clone());
        self.legacy_transfer = record
            .as_ref()
            .filter(|(r, _)| r.id.is_some() && r.export.owner.is_some() && r.id != r.export.owner)
            .map(|(r, _)| LegacyTransfer {
                ops: r.ops.clone(),
                hash: r.export.sha256.clone(),
                installed: false,
            });
        self.record_sha = record
            .as_ref()
            .and_then(|(r, _)| completed_nif_hash(r, &self.doc.ops).map(str::to_owned));
        let Some((r, fp)) = record else {
            self.doc.export = ExportRec::default();
            self.foreign_record = None;
            self.record_fp = None;
            self.record_source = None;
            // ruling E6-S: derived export state is the present folder's alone; with no record nothing drifts
            self.nif_drift = false;
            return;
        };
        let other = self.other_owner();
        self.record_source = (!other).then(|| r.source.sha256.clone());
        // rulings E6-L, E6-Q: the fingerprint is the session's when these are its ops (it takes the record's export
        // state as its own) or the bytes it wrote at this very pathname; a record that only begins the session's ops
        // loses nothing (not foreign, the Export running now may replace it) but gives no ownership
        let path = self.record_path.clone().unwrap_or_default();
        let ours = self.owns_record(&path, &fp, &r);
        self.record_fp = ours.then_some((path, fp));
        if ours {
            self.doc.known_record.clone_from(&self.record_fp);
        }
        self.record_needs_backup = !ours && r.pending();
        self.foreign_record = (!self.record_needs_backup
            && !ours
            && !starts(&r.ops, &self.doc.ops)
            && !self.other_export(&r))
        .then(|| r.ops.clone());
        self.doc.export = if other {
            self.draft_export.clone()
        } else {
            r.export
        };
        self.derive_export();
    }

    fn other_owner(&self) -> bool {
        self.record_owner.is_some() && self.record_owner != self.doc.id
    }

    fn owns_record(&self, path: &Path, fp: &str, record: &EditDoc) -> bool {
        self.record_fp
            .as_ref()
            .is_some_and(|(at, known)| at == path && known == fp)
            || same_ops(&record.ops, &self.doc.ops)
    }

    /// Another draft's completed export, including its ops preserved in our pre-record after a failed final write.
    /// A divergent copy with the same ID or a record with unexported ops still needs the record guard.
    fn other_export(&self, r: &EditDoc) -> bool {
        r.export.owner.is_some()
            && (r.export.owner != self.doc.id || r.id != r.export.owner)
            && r.export
                .ops_hash
                .as_ref()
                .is_some_and(|h| *h == r.ops_hash())
    }

    /// The hash retained from the previous export while this draft's ownership transfer is incomplete.
    fn transfer_hash(&self) -> Option<&str> {
        if self.record_sha.is_none() && self.record_owner.is_some() && !self.other_owner() {
            self.doc.export.sha256.as_deref()
        } else {
            None
        }
    }

    /// Ruling E6-N: whether the installed NIF is the one the record names (`nif_drift`), read from disk (one read and
    /// hash of the NIF) when the session meets a folder: open, a folder change, a record read again, a source reload,
    /// an Export. Never per frame. A NIF that cannot be read is not known to be the recorded one.
    fn derive_export(&mut self) {
        if let Some(old) = &mut self.legacy_transfer {
            old.installed = !matches!(present(&self.export_path), (false, None));
        }
        let recorded = self
            .legacy_transfer
            .as_ref()
            .and_then(|old| old.hash.as_deref())
            .or(self.record_sha.as_deref())
            .or_else(|| self.transfer_hash());
        self.nif_drift = match (recorded, self.export_path.as_os_str().is_empty()) {
            (Some(rec), false) => match read_installed(&self.export_path) {
                Ok(b) => edit_doc::sha256_hex(&b) != rec,
                Err(e) => e.kind() != std::io::ErrorKind::NotFound,
            },
            // A first pre-record identifies the folder after a restart, but names no completed NIF.
            (None, false) if self.record_owner.is_some() => {
                !matches!(present(&self.export_path), (false, None))
            }
            _ => false,
        };
    }

    /// Ruling E6-N (E6-J): the record was exported from another source than the current one, computed from the
    /// record's source hash each time (the loaded export state is never overwritten).
    fn stale_source(&self) -> bool {
        self.doc.export.ops_hash.is_some()
            && self
                .record_source
                .as_deref()
                .is_some_and(|s| s != self.doc.source.sha256)
    }

    /// Ruling E6-N: the session has no ops and the installed NIF holds an export of an edit since undone (the record
    /// names another NIF, or a first export left no record while this session knows the NIF it wrote).
    fn undone_export(&self) -> bool {
        self.doc.ops.is_empty()
            && (self.needs_nif_repair()
                || (self.doc.export.sha256.is_none() && self.partial.is_some()))
    }

    pub(crate) fn repair_note(&self) -> Option<&'static str> {
        if self.undone_export() {
            Some(if self.history.can_redo() {
                "Redo the NIF edit, then export again to save its record."
            } else {
                "Reapply the NIF edit, then export again to save its record."
            })
        } else if self.partial.is_some() {
            Some("The NIF is in place, but its record still needs to be saved. Export again to finish.")
        } else {
            self.needs_nif_repair().then_some(
                "The installed NIF differs from its record. Export again to update both.",
            )
        }
    }

    fn needs_nif_repair(&self) -> bool {
        let drift = if self.record_sha.is_none() && self.other_owner() {
            self.legacy_transfer
                .as_ref()
                .map_or(self.nif_drift, |old| old.installed)
        } else {
            self.nif_drift
        };
        drift
            && (!self.other_owner()
                || !self.doc.ops.is_empty()
                || self.doc.export.sha256.is_some()
                || self.history.can_redo()
                || self.unsaved)
    }

    /// Refresh the folder's ownership and blockers when its record changes. Export always reads it.
    pub(super) fn recheck_record(&mut self, force: bool) -> bool {
        let Some(p) = self.record_path.as_deref() else {
            return false;
        };
        let meta = file_meta(p);
        if !force && meta == self.record_meta {
            return false;
        }
        match edit_doc::load_fp(p) {
            Ok(r) => self.take_record(r),
            Err(e) => {
                self.record_meta = meta;
                self.record_err = Some(format!(
                    "The export record cannot be read ({e}); an export would replace it. Move that file out of the \
                     folder, or choose another export folder."
                ));
            }
        }
        self.refresh_blocked();
        true
    }

    /// Preserve the last export in the pre-record. An absent record starts with no ops or export state.
    fn pre_record(&self, path: &Path) -> Result<(EditDoc, Option<String>), String> {
        match edit_doc::load_fp(path)? {
            None => Ok((EditDoc::new(self.doc.source.clone()), None)),
            Some((r, fp)) => {
                if !self.owns_record(path, &fp, &r) && !r.pending() && !self.other_export(&r) {
                    if let Some(why) = self.record_block(Some(&r.ops)) {
                        return Err(why);
                    }
                }
                Ok((r, Some(fp)))
            }
        }
    }

    /// Ruling E6-A: why the export may not replace the record in the export folder: it holds edits that are not this
    /// session's (`foreign_record`) and that the session's ops do not start with, so the export would lose them. A
    /// record whose ops begin the session's (an export of this edit before a carry-over, then reopened) loses nothing.
    /// Pending edits get a reviewed backup. This guard protects a divergent completed snapshot of the same draft.
    fn record_block(&self, foreign: Option<&[DocOp]>) -> Option<String> {
        let theirs = foreign?;
        (!starts(theirs, &self.doc.ops)).then(|| {
            format!(
                "{} holds other edits of this NIF (from another project or an earlier Tessalith); an export would \
                 replace them. Move that file out of the folder to keep them, or choose another export folder.",
                self.record_path.as_deref().unwrap_or(Path::new("")).display()
            )
        })
    }

    fn count_changed(&mut self) {
        let n = self
            .doc
            .ops
            .iter()
            .filter(|d| d.status == OpStatus::Conflict)
            .count();
        self.source_changed = Some((self.doc.ops.len() - n, n));
        // a source other than the record's makes the edit pending (`stale_source`, computed, ruling E6-N)
    }

    fn draft_unsaved(&self) -> bool {
        self.unsaved || !self.id_on_disk
    }

    /// The source copy's bytes changed on disk (export step 1): the ops are re-anchored on them and the statuses
    /// updated and saved in the draft. The export folder is not written (ruling E6-A): the forced re-export (GQ1) is
    /// in memory, and the next open works it out again from the record's source.
    #[cfg(feature = "test-hooks")]
    pub fn reload_source(&mut self, source: Vec<u8>) -> Result<(), String> {
        self.reload_source_for_save(source, true)
    }

    fn reload_source_for_save(&mut self, source: Vec<u8>, save_now: bool) -> Result<(), String> {
        let (scan, model) = read_source(&source)?;
        self.doc.source = source_id(&self.source_copy, &self.data_path, &source);
        self.source_warnings = validate(&model, None);
        self.le_mesh = scan.le_mesh;
        self.source_blocks = block_count(&source);
        self.source = Arc::new(source);
        self.reapply();
        self.count_changed();
        self.derive_export();
        self.ops_changed(save_now);
        Ok(())
    }

    /// Ruling E6-Y1: the file that holds this session's ops now, from any route: the project draft, the plain autosave
    /// (also after a failed carry), the kept autosave (a fallback write, or a winning one at open). None before the
    /// first save, and after a failed write of ops the file did not hold. Never a project the edit has not reached.
    pub fn draft_on_disk(&self) -> Option<&Path> {
        self.held_at.as_deref().filter(|_| !self.held_stale)
    }

    /// Ruling E6-Y8: why Show in Explorer is off, for the state the session is in (None while a file is named).
    pub fn draft_off_reason(&self) -> Option<&'static str> {
        if self.draft_on_disk().is_some() {
            return None;
        }
        Some(if self.draft_path.as_os_str().is_empty() {
            "This edit has no draft location."
        } else if self.drag.is_some() {
            "Finish the edit to save the draft."
        } else if self.save_failed {
            "The last save failed. Make another edit to try again."
        } else {
            "The draft is saved with your first edit."
        })
    }

    /// A write of the session's ops worked at `at`.
    fn held(&mut self, at: &Path) {
        self.held_ops = self.doc.ops.clone();
        self.held_stale = false;
        self.save_failed = false;
        if self.held_at.as_deref() != Some(at) {
            self.held_at = Some(at.to_path_buf());
        }
    }

    /// A write of the session's ops failed (ruling E6-Y5): the file is named only while it holds the current ops (an
    /// undo back to them names it again with no write), and one that holds these only while it is still there (the
    /// check runs on the failure, never per frame).
    fn held_failed(&mut self) {
        self.save_failed = true;
        if self.held_at.as_deref().is_some_and(|p| !p.is_file()) {
            self.held_at = None;
        }
        self.held_stale = self.held_at.is_some() && !same_ops(&self.held_ops, &self.doc.ops);
    }

    /// Why the current state cannot be exported, from memory alone (export steps 2-4): refused ops first (A16 keeps
    /// them as conflicts), then conflicts, new validation errors and bytes that do not read back.
    /// Note GD13: the session holds live work: ops, an undo or redo step, or an export to put back (every edit undone
    /// after an export) or, Note GD21, an unsaved state (a recovered autosave, even one with no ops). Only an
    /// untouched session may be replaced by a folder's saved document.
    pub fn touched(&self) -> bool {
        self.unsaved
            || !self.doc.ops.is_empty()
            || self.history.can_undo()
            || self.history.can_redo()
            || self.pending()
    }

    /// `doc.pending()`, computed once per change (Note GD23): every op change makes a new `rev`, and an export or a
    /// folder change a new export record. Ruling E6-N: also pending when the record names another source, the
    /// installed NIF is not the one the record names, or a NIF of an undone edit is installed (all from disk).
    pub fn pending(&self) -> bool {
        if self.stale_source()
            || self.needs_nif_repair()
            || self.undone_export()
            || self.transfer_hash().is_some()
        {
            return true;
        }
        let key = (self.rev, self.doc.ops.len());
        let mut c = self.pending_cache.borrow_mut();
        if let Some((rev, n, h, p)) = &*c {
            if (*rev, *n) == key && *h == self.doc.export.ops_hash {
                return *p;
            }
        }
        let p = self.doc.pending();
        *c = Some((key.0, key.1, self.doc.export.ops_hash.clone(), p));
        p
    }

    /// Its chip follows it: not one with neither a draft nor a record to read it from.
    fn has_badge(&self) -> bool {
        !self.draft_path.as_os_str().is_empty() || !self.edit_mod.as_os_str().is_empty()
    }

    fn saved_meta(&self) -> SavedMeta {
        let hash = |p: &Path| edit_doc::fingerprint(p).ok().flatten();
        [
            hash(&self.draft_path),
            self.held_at.as_deref().and_then(hash),
        ]
    }

    /// Note KG: this session was just read from disk; `old` is the one it replaces. The same edit keeps what only the
    /// session knew: its revision (an approval given for it still counts), and the backup name Review showed. False when the edit changed.
    /// `review_open`: Review shows that name.
    fn take_over(&mut self, old: &NifEdit, review_open: bool) -> bool {
        let same = same_ops(&old.doc.ops, &self.doc.ops)
            && old.doc.source.sha256 == self.doc.source.sha256
            && old.source_copy.root == self.source_copy.root
            && old.export_path == self.export_path
            && old.draft_path == self.draft_path;
        if same {
            self.rev = old.rev;
            if review_open {
                self.draft_backup.clone_from(&old.draft_backup);
            }
        }
        self.refresh_blocked();
        same
    }

    /// Whether shape `s` has what `t` is about: its texture set, its extra data or a block it owns.
    pub(super) fn shows(&self, s: &nif::model::ShapeModel, t: &Target) -> bool {
        let lit = s.shader.and_then(|b| self.model.lighting.get(&b));
        let alpha = s.alpha.and_then(|b| self.model.alphas.get(&b));
        let ctrls = [lit.map(|l| &l.prop.ctrls), alpha.map(|a| &a.prop.ctrls)];
        match t {
            Target::Slot { set, .. } => lit.and_then(|l| l.texture_set) == Some(*set),
            Target::Extra { block } => (self.model.extras_of(&s.net))
                .iter()
                .any(|x| x.block == *block),
            Target::Field { block, .. } | Target::Block { block } => {
                s.block == *block
                    || [s.shader, s.alpha].contains(&Some(*block))
                    || ctrls.iter().flatten().any(|c| c.contains(block))
            }
        }
    }

    /// The shape to select so that a worklist row's `target` is on screen; None when the selected one has it already,
    /// or no shape does (one that is gone since the row was made).
    fn shape_to_show(&self, target: &Target) -> Option<u32> {
        if let Selection::Shape(b) = self.selection {
            if self.model.shape(b).is_some_and(|s| self.shows(s, target)) {
                return None;
            }
        }
        let mut shapes = self.model.shapes.iter();
        shapes.find(|s| self.shows(s, target)).map(|s| s.block)
    }

    pub fn export_block(&self) -> Option<String> {
        // the project switch's block (`switch_failed`) and an export folder's bad record share this field
        if let Some(why) = &self.retarget_error {
            return Some(why.clone());
        }
        // ruling E6-N: an installed NIF of an edit since undone is not idle; no write repairs it from no ops
        if self.undone_export() {
            return Some(NIF_UNDONE.into());
        }
        // Note GH5: nothing edited is the idle state with or without a folder, and wins over `apply_err` too (a reloaded
        // source that stops parsing with no ops reads idle; `error` still says why).
        if self.doc.ops.is_empty() && self.doc.export.sha256.is_none() {
            return Some(NO_EDITS.into());
        }
        if self.edit_mod.as_os_str().is_empty() {
            return Some(NO_EXPORT_FOLDER.into());
        }
        if let Some(why) = self
            .record_err
            .clone()
            .or_else(|| self.record_block(self.foreign_record.as_deref()))
        {
            return Some(why);
        }
        if let Some(e) = &self.apply_err {
            return Some(e.clone());
        }
        let refused = self
            .outcomes
            .iter()
            .filter(|o| matches!(o, Outcome::Refused(_)))
            .count();
        if refused > 0 {
            let s = if refused == 1 { "edit" } else { "edits" };
            return Some(format!("{refused} {s} cannot be applied."));
        }
        if self.doc.has_conflicts()
            || self
                .outcomes
                .iter()
                .any(|o| matches!(o, Outcome::Conflict(_)))
        {
            return Some("Resolve the conflicts first.".into());
        }
        if let Some(w) = new_errors(&self.source_warnings, &self.warnings).first() {
            return Some(w.text.clone());
        }
        // Note GD8: a Warn (bad clip timing) holds back only what it names
        if let Some(w) = self.op_warnings.iter().find(|w| w.level == Level::Error) {
            return Some(w.text.clone());
        }
        self.read_err.clone()
    }

    /// Note GD33: a reason the export is blocked that no worklist row says: a failed folder change, an apply error, or
    /// bytes that do not read back. Refused ops, conflicts and errors have their own rows, so `export_block`'s
    /// summaries of them are never a row.
    pub fn uncovered_block(&self) -> Option<String> {
        self.retarget_error
            .clone()
            .or_else(|| self.record_err.clone())
            .or_else(|| self.record_block(self.foreign_record.as_deref()))
            .or_else(|| self.apply_err.clone())
            .or_else(|| self.read_err.clone())
    }

    /// Recomputes `blocked` after the ops or the warnings changed.
    pub fn refresh_blocked(&mut self) {
        #[cfg(feature = "test-hooks")]
        CHECKS.with(|n| n.set(n.get() + 1));
        self.blocked_rev = self.rev;
        self.blocked = self.export_block();
        self.refresh_problems();
    }

    /// The worklist rows (Note GD1), replaced only when they differ, so a cache keyed on the `Arc` holds.
    fn refresh_problems(&mut self) {
        let p = super::worklist::problems(self);
        if *self.problems != p {
            self.problems = Arc::new(p);
        }
    }

    /// Export steps 1-6 (spec §8.3) for Review's Export (Note GD2). Nothing is written when a check fails; a file
    /// Tessalith did not write is replaced only when `overwrite`, the SHA-256 its Overwrite answer was given for, is
    /// the hash of the bytes on disk now. The NIF and its records are published through `engine::publish` (Note LY):
    /// a NIF that is not as read, or changed before its swap, is kept and returned as `Foreign` with the hash seen,
    /// and one gone while an Overwrite answer was given for it is not created (FS-C79), returned as `Foreign` with none.
    /// Why `guard` refuses one of the folders `write_out` changes. The draft and its recovery files only when the
    /// draft is to be saved.
    fn refused_folder(
        &self,
        guard: &engine::api::FolderGuard,
        record: &Path,
        move_aside: Option<&Path>,
    ) -> Option<String> {
        let mut files = vec![self.export_path.as_path(), record];
        files.extend(move_aside);
        if self.draft_unsaved() {
            files.push(&self.draft_path);
            files.extend(self.draft_backup.as_deref());
            files.extend(self.draft_removals().map(PathBuf::as_path));
            if let Some(k) = &self.kept_older {
                files.extend([k.path.as_path(), k.backup.path.as_path()]);
            }
        }
        let folders: std::collections::BTreeSet<&Path> =
            files.into_iter().filter_map(Path::parent).collect();
        // A read-only session has no draft path.
        let mut named = folders.into_iter().filter(|f| !f.as_os_str().is_empty());
        named.find_map(|f| guard.ask(f).err())
    }

    fn write_out(
        &mut self,
        overwrite: Option<[u8; 32]>,
        approved: Option<&ReviewedNif>,
        reviewed_backups: &mut HashMap<String, PathBuf>,
        guard: Option<&engine::api::FolderGuard>,
    ) -> ExportOutcome {
        let Some(record_path) = self.record_path.clone() else {
            return ExportOutcome::Blocked(NO_EXPORT_FOLDER.into());
        };
        let c = &self.source_copy;
        let now = match read_file(&FileSource::from_store(c.kind, &c.root, &self.data_path)) {
            Ok(b) => b,
            Err(e) => return ExportOutcome::Blocked(e),
        };
        let needed_save = self.draft_unsaved();
        if edit_doc::sha256_hex(&now) != self.doc.source.sha256 {
            if let Err(e) = self.reload_source_for_save(now, false) {
                return ExportOutcome::Blocked(e);
            }
        }
        self.refresh_blocked();
        if let Some(why) = self.blocked.clone() {
            return ExportOutcome::Blocked(why);
        }
        let move_aside = reviewed_backups.get(&self.data_path).map(PathBuf::as_path);
        // Note SJ: every folder this export writes in, moves aside or removes from.
        if let Some(why) = guard.and_then(|g| self.refused_folder(g, &record_path, move_aside)) {
            return ExportOutcome::Blocked(why);
        }
        if approved.is_some_and(|ReviewedNif { paths: files, .. }| {
            !files.contains(&self.export_path)
                || !files.contains(&record_path)
                || move_aside.is_some_and(|p| !files.iter().any(|f| f == p))
                || (self.draft_unsaved()
                    && (!files.contains(&self.draft_path)
                        || self.draft_removals().any(|p| !files.contains(p))
                        || self
                            .draft_backup
                            .as_ref()
                            .is_some_and(|p| !files.contains(p))
                        || self
                            .kept_older
                            .as_ref()
                            .is_some_and(|k| !files.contains(&k.backup.path))))
        }) {
            return ExportOutcome::Blocked("Export would write files that Review did not list for this NIF. Open Review again.".into());
        }
        // Note IV2: after the source was read again above, which moves `rev` too.
        let nifs = approved.map(|a| &a.nifs);
        if nifs.is_some_and(|n| {
            !n.iter()
                .any(|(p, rev)| *p == self.data_path && *rev == self.rev)
        }) {
            return ExportOutcome::Blocked(NIF_EDITED_SINCE.into());
        }
        if approved.is_none() && !needed_save && self.draft_unsaved() {
            return ExportOutcome::Blocked(
                "The source NIF changed. Review the updated draft and export again.".into(),
            );
        }
        if self.draft_unsaved() {
            match self.needed_draft_backup() {
                Err(why) => return ExportOutcome::Blocked(why),
                Ok(path) if self.draft_backup != path => {
                    return ExportOutcome::Blocked(
                        "The draft changed since Review opened. Open Review again.".into(),
                    )
                }
                Ok(_) => {}
            }
        }
        // Note CQ: the file drops the blocks our edits appended that nothing reaches; on any doubt it is the patch
        // (`reapply` made both, Note GD2)
        let out = self.out.to_vec();
        let path = self.export_path.clone();
        let (mut pre, previous_fp) = match self.pre_record(&record_path) {
            Ok(r) => r,
            Err(why) => return ExportOutcome::Blocked(why),
        };
        let backup_needed = previous_fp
            .as_ref()
            .is_some_and(|fp| !self.owns_record(&record_path, fp, &pre) && pre.pending());
        match backup_needed
            .then(|| record_move_aside(&record_path))
            .transpose()
        {
            Err(why) => return ExportOutcome::Blocked(why),
            Ok(path) if path.as_deref() != move_aside => {
                return ExportOutcome::Blocked(self.record_changed_since_review())
            }
            Ok(_) => {}
        }
        // E6-S2: the one read of the installed NIF before the write. Its hash decides ownership here (equal bytes
        // included), and it is the first observation `publish` checks again right before the swap.
        let disk = match installed_hash(&path) {
            Ok(hash) => hash,
            Err(e) => return ExportOutcome::Blocked(e),
        };
        let installed = classify_installed(
            disk,
            completed_nif_hash(&pre, &self.doc.ops),
            self.partial.as_deref(),
            pre.export.owner.is_some() && pre.export.owner != self.doc.id,
            || Sha256::digest(&out).into(),
        );
        if installed.foreign.is_some() && installed.foreign != overwrite {
            return ExportOutcome::Foreign {
                path,
                disk_sha256: installed.foreign.map(hex::encode),
                reason: engine::publish::NotWrittenReason::ChangedDuringExport,
            };
        }
        // FS-C79, FS-C82: an Overwrite answer is for the file that was shown; gone now, nothing is created in its place
        // (the next export, with no answer, writes it as new).
        if disk.is_none() && overwrite.is_some() {
            return ExportOutcome::Foreign {
                path,
                disk_sha256: None,
                reason: engine::publish::NotWrittenReason::ChangedSinceApproved,
            };
        }
        let disk = disk.map(hex::encode);
        let backup_notice = match move_aside {
            Some(to) => match self.keep_aside(&record_path, "The edit document", Some(to)) {
                Ok((notice, _)) => Some(notice),
                Err(why) => return ExportOutcome::Blocked(why),
            },
            None => None,
        };
        let abort_before_record = |mut why: String| {
            use std::fmt::Write as _;
            if let Some((to, fp)) = move_aside.zip(previous_fp.as_deref()) {
                if let Err(err) = remove_known(to, fp) {
                    let _ = write!(why, ". Could not remove the record backup: {err}");
                }
            }
            ExportOutcome::Blocked(why)
        };
        let removes_record = self.draft_unsaved()
            && self.legacy.as_ref() == Some(&record_path)
            && self.legacy_fp == previous_fp;
        // the draft first, when a drag was not flushed: the NIF is written from what the draft holds, and not at all
        // when the draft cannot be saved (ruling E6-E)
        if self.draft_unsaved() {
            self.unsaved = true;
            self.save();
            if self.draft_unsaved() {
                let why = self.error.take().unwrap_or_default();
                return abort_before_record(if self.save_failed {
                    format!("the edits could not be saved, so nothing was exported: {why}")
                } else {
                    why
                });
            }
        }
        // The final record supplies the new owner's document ID. Until then its hash belongs to the previous owner.
        if pre.export.owner != self.doc.id {
            pre.id = None;
        }
        pre.export.owner.clone_from(&self.doc.id);
        if !edit_doc::is_known(
            &record_path,
            previous_fp.as_deref().filter(|_| !removes_record),
        ) {
            return abort_before_record(format!("{} changed during export", record_path.display()));
        }
        let known = previous_fp.as_deref().filter(|_| !removes_record);
        edit_doc::write_hook("record checked");
        let pre_fp = match edit_doc::save_known(&record_path, &pre, known) {
            Ok(fp) => fp,
            Err(e) => return abort_before_record(e),
        };
        self.open_lines.extend(backup_notice);
        // The pre-record is ours. A retry no longer needs the backup Review listed for its predecessor.
        reviewed_backups.remove(&self.data_path);
        self.record_fp = Some((record_path.clone(), pre_fp.clone()));
        // Note LY: published against the read above: a file Tessalith did not write under the approval of the hash
        // Review's answer was given for, one it wrote under that hash as recorded (the record's, or the partial
        // export's, ruling E6-I), and none there no-clobber.
        let first = match &disk {
            Some(sha256) => engine::publish::Observation::Present {
                sha256: sha256.clone(),
            },
            None => engine::publish::Observation::Absent,
        };
        let foreign = installed.foreign.is_some();
        let claim = engine::publish::Claim {
            approved_sha256: disk.as_deref().filter(|_| foreign),
            recorded_sha256: disk.as_deref().filter(|_| !foreign),
            ..Default::default()
        };
        // shortcut: FS-T1 R1 - a write to the NIF after publish's re-check and before its move is replaced (spec
        // §3.7 R1); Windows has no replace-if-unchanged.
        match engine::publish::publish(&path, &out, &claim, Some(first)) {
            Ok(engine::publish::Outcome::Done { .. }) => {}
            Ok(engine::publish::Outcome::NotWritten(kept)) => {
                self.recheck_record(true);
                if kept.staged_left.is_some() {
                    self.open_lines.push(kept.to_string());
                }
                use engine::publish::NotWrittenReason as R;
                return match kept.disk_sha256 {
                    Some(seen) => ExportOutcome::Foreign {
                        path,
                        disk_sha256: Some(seen),
                        reason: kept.reason,
                    },
                    // FS-C79: the approved file went away before the swap; listed, with no hash to approve
                    None if foreign
                        && matches!(
                            kept.reason,
                            R::ChangedDuringExport | R::ChangedSinceApproved
                        ) =>
                    {
                        ExportOutcome::Foreign {
                            path,
                            disk_sha256: None,
                            reason: R::ChangedSinceApproved,
                        }
                    }
                    // unreadable, a link, or a file of ours gone: nothing to approve
                    None => ExportOutcome::Blocked(format!("Cannot write {kept}")),
                };
            }
            // `publish` names the path in its errors
            Err(e) => {
                self.recheck_record(true);
                return ExportOutcome::Blocked(format!("Cannot write {e}"));
            }
        }
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let export = ExportRec {
            owner: self.doc.id.clone(),
            sha256: Some(edit_doc::sha256_hex(&out)),
            at: Some(at),
            ops_hash: Some(self.doc.ops_hash()),
        };
        // Ruling E6-E: the export counts once its record is saved; until then the state stays (the row pending)
        let record = EditDoc {
            export: export.clone(),
            known_record: None,
            ..self.doc.clone()
        };
        #[cfg(feature = "test-hooks")]
        let fail = std::mem::take(&mut self.fail_record_write_after_nif);
        #[cfg(not(feature = "test-hooks"))]
        let fail = false;
        let result = if fail {
            Err("simulated final record write failure".into())
        } else if edit_doc::is_known(&record_path, Some(&pre_fp)) {
            edit_doc::write_hook("record checked");
            edit_doc::save_known(&record_path, &record, Some(&pre_fp))
        } else {
            Err(format!("{} changed during export", record_path.display()))
        };
        let fp = match result {
            Ok(fp) => fp,
            Err(e) => {
                // ruling E6-I: the NIF in place is this session's and not recorded: pending until repaired
                self.partial = export.sha256.clone();
                self.recheck_record(true);
                return ExportOutcome::Blocked(format!(
                    "{} is in place, but its record could not be saved ({e}); the edit stays pending: export it again.",
                    path.display()
                ));
            }
        };
        self.legacy_transfer = None;
        self.record_sha.clone_from(&export.sha256);
        self.doc.export = export;
        self.record_owner.clone_from(&self.doc.id);
        self.record_source = Some(self.doc.source.sha256.clone());
        self.partial = None;
        self.nif_drift = false; // the NIF just written is the one the record now names
        self.foreign_record = None;
        self.record_fp = Some((record_path, fp));
        self.doc.known_record.clone_from(&self.record_fp);
        self.record_meta = self.record_path.as_deref().and_then(file_meta);
        ExportOutcome::Written {
            rerun_pgpatcher: self.copies.iter().any(|c| c.derived),
        }
    }

    /// Applies the ops to the source: patched bytes, outcomes (each `ReAnchored` block written back into its op),
    /// statuses (a conflict or a refusal blocks export), the model, the warnings and the parsed preview.
    fn reapply(&mut self) {
        self.output_hash.take();
        self.rev = next_key();
        self.notice = None;
        let a = match nif::edit::apply(&self.source, &self.doc.ops()) {
            Ok(a) => a,
            Err(e) => {
                self.error = Some(e.to_string());
                self.apply_err = Some(e.to_string());
                self.read_err = None; // `apply_err` says why
                self.refresh_blocked();
                return;
            }
        };
        self.apply_err = None;
        self.export_note = None; // the last export's line no longer describes these edits
        for (d, o) in self.doc.ops.iter_mut().zip(&a.outcomes) {
            if let Outcome::ReAnchored { block } = o {
                anchor_mut(&mut d.op).block = *block;
            }
            d.status = match o {
                Outcome::Conflict(_) | Outcome::Refused(_) => OpStatus::Conflict,
                Outcome::Applied | Outcome::ReAnchored { .. } => OpStatus::Applied,
            };
        }
        self.patched = Arc::new(a.bytes);
        // Note GD2: the export's bytes once per change, so the Review row can count what the cleanup drops
        match nif::edit::compact(&self.patched, self.source_blocks) {
            Ok(out) => {
                let n = block_count(&self.patched).saturating_sub(block_count(&out));
                self.compaction = Some(n as usize);
                self.out = Arc::new(out);
                self.cleanup_skip = None;
            }
            Err(why) => {
                self.out = self.patched.clone();
                self.compaction = None;
                self.cleanup_skip = Some(why);
            }
        }
        self.outcomes = a.outcomes;
        if let Some(old) = &self.legacy_transfer {
            if same_ops(&old.ops, &self.doc.ops) {
                self.record_sha = None;
            } else {
                self.record_sha.clone_from(&old.hash);
            }
        }
        match read_model(&self.patched) {
            Ok(m) => self.model = m,
            Err(e) => self.error = Some(e.to_string()),
        }
        // After the ReAnchored write-back: each op's `at.block` is the block its warning targets.
        let ops = self.doc.ops();
        self.trailer_types = trailer_types(&ops, &self.outcomes, &self.model);
        self.scan_patched(); // once per change, never per frame (rule 9.1)
        self.card_ctrls = card_ctrls(&self.model);
        self.warnings = validate(&self.model, None);
        demote_source(&self.source_warnings, &mut self.warnings);
        self.op_warnings = validate_ops(&ops);
        // B-P41: one header parse per change; one per controller cost 266 ms a drag tick on a 608-controller NIF.
        let header = nif::header::Header::parse(&self.patched).map_err(|e| e.to_string());
        self.keys =
            self.model
                .ctrls
                .keys()
                .map(|&c| {
                    let k = header.as_ref().map_err(Clone::clone).and_then(|h| {
                        nif::edit::keys_of_in(h, &self.patched, &self.model, c, None)
                    });
                    ((c, None), k)
                })
                .collect();
        // v2 B7: the keys of each clip a managed controller is driven by (once per change, one bound map per sequence).
        if let Ok(h) = &header {
            for (c, seqs) in nif::anim::clips_by_ctrl(&self.model, h) {
                if !self.model.ctrls.contains_key(&c) || !self.model.managed(c) {
                    continue;
                }
                for seq in seqs {
                    let k = nif::edit::keys_of_in(h, &self.patched, &self.model, c, Some(seq));
                    self.keys.insert((c, Some(seq)), k);
                }
            }
        }
        self.parsed = Arc::new(render3d::parse_again(&self.patched, &self.parsed));
        // A clip the edits or a source reload removed: back to the free chains (with the last sequence gone, the
        // Preview selector is gone too). Another name at its block is another clip a revert moved there (Note CU1).
        if let Playing::Clip(seq) = self.playing {
            let name = &self.playing_name;
            if !self
                .model
                .sequences
                .iter()
                .any(|s| s.block == seq && s.name.as_deref() == name.as_deref())
            {
                self.playing = Playing::Free;
            }
        }
        self.read_anim();
        self.refresh_pg_warnings();
        self.refresh_blocked();
    }

    /// Note GP8: the one scan of `patched`: its shape cards, as the scan store would give them for these bytes
    /// (`modscan::store::shape_views`, Note CZ1), and whether it reads back.
    fn scan_patched(&mut self) {
        // Silent cards on purpose (review Minor 4): they fall back to titles, and `read_err` blocks Export NIF.
        (self.cards, self.read_err) = match read_back(&self.patched) {
            Ok(s) => (modscan::store::shape_views(&s), None),
            Err(e) => (vec![], Some(e)),
        };
    }

    /// Test seam: `patched` replaced as `reapply` would leave it, for bytes no edit can make (Note GP8).
    #[cfg(feature = "test-hooks")]
    pub fn set_patched(&mut self, bytes: Vec<u8>) {
        self.patched = Arc::new(bytes);
        self.scan_patched();
        self.refresh_blocked();
    }

    /// B-P41: a Warning under each LSCF var-8 controller of a non-PBR shape that the last cached In game simulation
    /// (for the shape's current slots) made PBR. PG_IGNORE shapes are skipped, as the simulation skips them.
    fn refresh_pg_warnings(&mut self) {
        let m = &self.model;
        self.pg_warnings = self
            .parsed
            .shapes
            .iter()
            .filter(|s| s.material.slsf2 & SLSF2_TRUE_PBR == 0)
            .filter_map(|s| {
                let sm = m.shape(s.id.0).filter(|sm| !pg_ignore(m, sm))?;
                let block = env_scale_ctrl(m, sm)?;
                let (input, _, _, (out, _)) = self.sim_cache.get(&s.id)?.out.as_ref()?;
                (input.slots == s.material.slots && out.slsf2 & SLSF2_TRUE_PBR != 0).then(|| {
                    Warning {
                        level: Level::Warn,
                        target: Target::Block { block },
                        text: PGP_ENV_SCALE.into(),
                        fix: None,
                    }
                })
            })
            .collect();
    }

    fn save(&mut self) {
        // The session could not be saved when it was to end (`MeshesModel::may_end_edit`): each save tries the same
        // two again (the draft, then the kept autosave); a success tells the model (`switch_saved`), which finishes a
        // waiting project switch.
        if self.switch_failed {
            self.unsaved = true;
            match self.save_for_switch() {
                Ok(()) => {
                    self.switch_saved = true;
                    // ruling E6-R: the failure, its reason and the Export block clear only once the next open here
                    // loads these ops; a save that reached only the kept autosave keeps them (and stays unsaved, so
                    // the next change tries the draft again)
                    match self.durable() {
                        true => {
                            self.switch_failed = false;
                            self.retarget_error = None;
                            self.retarget_fail = None;
                            self.refresh_blocked();
                        }
                        false => self.unsaved = true,
                    }
                }
                Err(why) => self.set_switch_failed(&why, self.switch_wording),
            }
            return;
        }
        if self.draft_path.as_os_str().is_empty() {
            self.unsaved = false;
            return;
        }
        // Note GD27: unsaved until the write succeeds, so a failed save keeps the session touched
        if let Err(e) = self.save_draft(false) {
            self.error = Some(e);
        }
    }

    /// E6-X: a kept autosave can appear or change after the carry was chosen, including before a retry.
    fn prepare_kept_for_save(&mut self) -> Result<(), String> {
        if !self.project.as_deref().is_some_and(Path::is_dir) {
            return Ok(());
        }
        let Some((dir, id)) = self
            .autosave
            .as_deref()
            .and_then(autosave_dir)
            .zip(self.doc.id.as_deref())
        else {
            return Ok(());
        };
        let path = edit_doc::kept_autosave_path(dir, &self.data_path, id);
        let meta = match std::fs::metadata(&path) {
            Ok(m) if m.is_file() => m,
            Ok(_) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let modified = meta
            .modified()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let Some(fp) = edit_doc::fingerprint(&path)? else {
            return Ok(());
        };
        let loser = self
            .kept_older
            .as_ref()
            .is_some_and(|k| k.path == path && k.fp == fp);
        if modified <= std::time::SystemTime::now() && !(loser && self.plain_fp.is_some()) {
            return Ok(());
        }
        let ours = self.kept_autosave.as_ref() == Some(&path) && self.kept_fp.as_ref() == Some(&fp);
        if ours {
            // The draft's ID is how reopen finds this winner. Keep it at that name until the draft is durable.
            #[cfg(windows)]
            check_removable(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            return Ok(());
        }
        if !loser {
            return Err(format!(
                "A newer kept autosave is at {}. Move it aside before saving these edits.",
                path.display()
            ));
        }
        self.move_kept_older()
    }

    /// Ruling E6-F: the draft's write, never over bytes this session does not know as its own there (`draft_fp`):
    /// those are moved aside first (`free_unseen`), and nothing is written when that fails.
    fn save_draft(&mut self, allow_kept_fallback: bool) -> Result<(), String> {
        self.prepare_draft().inspect_err(|_| self.held_failed())?;
        let Err(why) = self.write_draft() else {
            return self.draft_saved().map_err(|why| {
                self.unsaved = true;
                format!(
                    "The draft was saved, but its recovery files could not be cleaned up: {why}"
                )
            });
        };
        self.held_failed();
        if !allow_kept_fallback || self.project.is_none() {
            return Err(why);
        }
        self.save_kept(&why)
            .map_err(|e| format!("{why}; the autosave failed too: {e}"))?;
        self.unsaved = false;
        Ok(())
    }

    fn prepare_draft(&mut self) -> Result<(), String> {
        if let (Some(_), Some(plain)) = (&self.project, &self.autosave) {
            let at_path = |e| format!("{}: {e}", plain.display());
            match std::fs::metadata(plain) {
                Ok(m)
                    if m.is_file()
                        && m.modified().map_err(at_path)? > std::time::SystemTime::now() =>
                {
                    if !edit_doc::is_known(plain, self.plain_fp.as_deref()) {
                        return Err(format!(
                            "A newer autosave is at {}. Move it aside before saving these edits.",
                            plain.display()
                        ));
                    }
                    #[cfg(windows)]
                    check_removable(plain).map_err(at_path)?;
                }
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(at_path(e)),
                _ => {}
            }
        }
        self.prepare_kept_for_save()
    }

    fn write_draft(&mut self) -> Result<(), String> {
        let path = self.draft_path.clone();
        let what = match self.project {
            Some(_) => "The edit document",
            None => "The autosave",
        };
        let backup = self.draft_backup.clone();
        let known = match self.free_unseen(&path, self.draft_fp.clone(), what, backup.as_deref()) {
            Ok(known) => known,
            Err(why) => {
                self.draft_backup = self.needed_draft_backup()?;
                return Err(why);
            }
        };
        let fp = match &self.project {
            Some(p) => edit_doc::save_in(p, &path, &self.doc, known.as_deref()),
            None => edit_doc::save_known(&path, &self.doc, known.as_deref()),
        }?;
        self.draft_fp = Some(fp);
        self.draft_backup = None;
        Ok(())
    }

    /// After the draft was written: the session is saved, the draft carries its id, and what the project draft makes
    /// redundant is removed: the plain autosave this session recovered or carried in (Note GD5 (c), GD11) and the
    /// kept autosave it wrote or loaded, each only while it holds the bytes the session knows (ruling E6-F): a file
    /// replaced since is not the session's to delete.
    fn draft_saved(&mut self) -> Result<(), String> {
        self.id_on_disk = true;
        self.draft_export.clone_from(&self.doc.export);
        self.unsaved = false;
        let at = self.draft_path.clone();
        self.held(&at);
        if let Some(old) = &self.legacy {
            let fp = self.legacy_fp.as_deref();
            if fp.map(|fp| remove_known(old, fp)).transpose()? == Some(true) {
                self.open_lines.push(format!(
                    "Moved the edits of {} from {} to {}.",
                    self.data_path.replace('/', "\\"),
                    old.display(),
                    at.display()
                ));
            }
            self.legacy = None;
            self.legacy_fp = None;
        }
        if self.project.is_none() {
            return Ok(());
        }
        // ruling E6-D: the older kept autosave goes to `<sha>.<id>.<secs>.toml`; a failed move is tried by the next save
        // ruling E6-L: only while it still holds the bytes it lost with; other bytes there are not the session's. Ruling
        // E6-Q: those stay where they are and stay remembered, so the kept fallback never writes over them either
        if let Some(k) = &self.kept_older {
            if edit_doc::is_known(&k.path, Some(&k.fp)) {
                if !k.path.is_file() {
                    self.kept_older = None;
                } else {
                    self.move_kept_older()?;
                }
            }
        }
        for (path, known) in [
            (self.autosave.as_ref(), &mut self.plain_fp),
            (self.kept_autosave.as_ref(), &mut self.kept_fp),
        ] {
            if let (Some(f), Some(fp)) = (path, known.as_deref()) {
                remove_known(f, fp)?;
                *known = None;
            }
        }
        self.kept_autosave = None;
        Ok(())
    }

    /// The save before the session ends (a project switch, another NIF, Close edit): the draft in its own project,
    /// and when that fails (the folder is gone, renamed or not writable) the kept autosave keyed on the draft's id;
    /// with no project, the plain autosave (its draft) alone. Err(reason) when no save worked. Counted by
    /// `switch_save_attempts`.
    fn save_for_switch(&mut self) -> Result<(), String> {
        #[cfg(feature = "test-hooks")]
        {
            self.switch_save_attempts += 1;
        }
        self.save_draft(true)
    }

    /// Writes the kept autosave `<sha>.<id>.toml` beside the plain autosave, never over bytes this session did not
    /// write or load there (`kept_fp`; another file is moved aside first, Note GD19, ruling E6-F), and says so in
    /// Messages.
    fn save_kept(&mut self, draft_err: &str) -> Result<(), String> {
        let (Some(dir), Some(id)) = (
            self.autosave.as_deref().and_then(autosave_dir),
            self.doc.id.as_deref(),
        ) else {
            return Err("there is no autosave folder".into());
        };
        let k = edit_doc::kept_autosave_path(dir, &self.data_path, id);
        // ruling E6-Q: the loser this session remembers at this name, as the cleanup does: replaced since, it is not
        // the session's to move or write over, and the write is refused
        if let Some(loser) = self.kept_older.as_ref().filter(|l| l.path == k) {
            if !edit_doc::is_known(&k, Some(&loser.fp)) {
                return Err(format!(
                    "{} holds edits of this NIF that this session did not open; they are left where they are",
                    k.display()
                ));
            }
        }
        let known = self
            .kept_fp
            .clone()
            .filter(|_| self.kept_autosave.as_deref() == Some(k.as_path()));
        let known = self.free_unseen(&k, known, "The kept autosave", None)?;
        // what is left at the name is this session's own bytes (replaced while they still are), or nothing (staged and
        // published, never replacing)
        let fp = match k.is_file() {
            true => edit_doc::save_known(&k, &self.doc, known.as_deref())?,
            false => edit_doc::save_new(&k, &self.doc)?,
        };
        // ruling E6-Q2: the loser this write displaced (moved aside, or found unchanged and replaced) is retired; the
        // session's own (path, fingerprint) is what a later write here is checked against
        if self.kept_older.as_ref().is_some_and(|l| l.path == k) {
            self.kept_older = None;
        }
        self.held(&k);
        self.kept_autosave = Some(k.clone());
        self.kept_fp = Some(fp);
        let project = self.project.as_deref().unwrap_or(Path::new(""));
        let line = format!(
            "Could not save the edits of {} to {}: {draft_err}. They are kept in {}.",
            edit_doc::win(&self.data_path).unwrap_or_else(|_| self.data_path.clone()),
            project.display(),
            k.display()
        );
        // a switch that waits (ruling E6-K) saves here on every change: Messages name the file once per reason
        if self.kept_line.as_ref() != Some(&line) {
            self.open_lines.push(line.clone());
            self.kept_line = Some(line);
        }
        Ok(())
    }

    /// The session was to end but no save worked: the edits stay open here, export is blocked with the reason and the
    /// footer shows it (ruling r3-3 for a project switch, E6-C for another NIF, Close edit or the Edit toggle).
    pub(super) fn set_switch_failed(&mut self, why: &str, switching: bool) {
        let path = edit_doc::win(&self.data_path).unwrap_or_else(|_| self.data_path.clone());
        let line = match switching {
            true => format!(
                "Could not save the edits of {path} while changing the project: {why}. They are still open here. \
                 Make a change to try again, or open the project again."
            ),
            false => format!(
                "Could not save the edits of {path}: {why}. They are still open here. Make a change to try again, or \
                 undo back to what was last saved to close this NIF."
            ),
        };
        self.switch_failed = true;
        self.switch_wording = switching;
        self.unsaved = true;
        if self.retarget_error.as_ref() != Some(&line) {
            self.retarget_error = Some(line);
            self.refresh_blocked();
        }
    }

    /// Back in the session's own project after a failed switch (ruling r4-5): the draft is saved there and the
    /// session goes on as it was. False (the failed state stays) when that save fails too.
    pub(super) fn save_back_into_own_project(&mut self) -> bool {
        if self.save_draft(false).is_err() {
            return false;
        }
        // ruling E6-R4: the failure clears only when the next open here loads these ops (a newer plain autosave with
        // other edits can still win), not because a write worked
        if let Err(w) = self.durable_why() {
            let why =
                format!("they were saved, but opening this NIF again would not load them ({w})");
            let switching = self.switch_wording;
            self.set_switch_failed(&why, switching);
            return false;
        }
        self.switch_failed = false;
        self.retarget_error = None;
        self.retarget_fail = None; // the export folder's record is read again
        self.refresh_blocked();
        true
    }

    /// Ruling E6-G (E6-C1 made exact): the session may end with nothing written, because its current ops are what the
    /// next open would load: with a project, `pick_draft`'s decision over the project's own draft and the kept autosave
    /// of its id (ruling E6-H1; the plain autosave must not win with other ops either); with none, the plain
    /// autosave. An unreadable candidate the next open could pick is not durable (E6-K). No winner and no ops count as equal; a
    /// winner that does not read or parse does not. Undo and redo history are not ops, so they never hold a session
    /// back, and a draft is never written only for its id (E6-B). An untouched session is equal without a read; a
    /// read-only one (no draft path) has nowhere to save. Reads only.
    pub(super) fn durable(&self) -> bool {
        self.durable_why().is_ok()
    }

    /// `durable`, with the reason when not. Ruling E6-K: a candidate the next open could pick that cannot be read
    /// makes the answer "not durable", as does any winner with other ops.
    pub(super) fn durable_why(&self) -> Result<(), String> {
        if !self.touched() || self.draft_path.as_os_str().is_empty() {
            return Ok(());
        }
        match &self.project {
            // ruling E6-P2: a home that is gone is "cannot tell", never "no document and no ops" (a renamed project's
            // same-id draft elsewhere may hold other ops): only `durable_leaving`'s destination clause can allow a leave
            Some(p) if !p.is_dir() => Err(format!(
                "the project folder {} is not there, so what it holds cannot be told",
                p.display()
            )),
            Some(_) => self.durable_at(&self.draft_path),
            None => self.durable_in(false, &self.draft_path, false),
        }
    }

    /// Ruling E6-H1, the home check of a project session whose draft is at `draft`: the project's own files (the draft
    /// and the kept autosave of its id) load the ops, because the plain autosave, shared by every project and by
    /// no-project use, never makes a project session durable; and, because the next open there still weighs that file
    /// (Note GD11), the full selection with it loads them too.
    fn durable_at(&self, draft: &Path) -> Result<(), String> {
        self.durable_in(true, draft, false)?;
        self.durable_in(true, draft, true)
    }

    /// Ruling E6-P (narrows E6-K) for a leave: `durable_why` for one place, nothing else. The place is the session's
    /// home; the only other one is a project switch's destination `dest` (Some(the new root)), away from a project
    /// folder that is gone, whose draft of this NIF carries this session's draft id (the same project renamed or
    /// moved): there the home check runs on that project's files (`durable_at`, the plain autosave included, as the
    /// open there will run a moment later). A destination with no project, or whose draft has another id, no id or is
    /// absent, is never such a place: the home's answer stands.
    pub(super) fn durable_leaving(&self, dest: Option<&Option<PathBuf>>) -> Result<(), String> {
        let own = self.durable_why();
        // only when the session's project folder is gone (renamed or removed): otherwise its own place decides
        let gone = self.project.as_deref().is_some_and(|p| !p.is_dir());
        let Some(Some(to)) = dest.filter(|to| own.is_err() && gone && **to != self.project) else {
            return own;
        };
        let Ok(d) = edit_doc::draft_path(to, &self.data_path) else {
            return own;
        };
        let ours = match edit_doc::load(&d) {
            Ok(Some(t)) => checked_id(t)
                .id
                .is_some_and(|i| self.doc.id.as_ref() == Some(&i)),
            _ => false,
        };
        match ours && self.durable_at(&d).is_ok() {
            true => Ok(()),
            false => own,
        }
    }

    /// What an open of the draft at `draft` (in a project when `project`, else the plain autosave) would load, against
    /// the session's ops.
    fn durable_in(&self, project: bool, draft: &Path, with_plain: bool) -> Result<(), String> {
        let next = match project {
            true => pick_from(
                draft,
                self.autosave.as_deref(),
                &self.data_path,
                with_plain,
                None,
            )
            .and_then(|p| match p.unreadable {
                Some(why) => Err(why),
                None => Ok(p.doc),
            }),
            false => edit_doc::load(draft),
        }?;
        let next = match (next, &self.record_path) {
            // Only a reopen can fall back to the export record. It cannot supply the project's own draft.
            (None, Some(record)) if !project || with_plain => {
                edit_doc::load(record)?.filter(is_legacy_draft)
            }
            (next, _) => next,
        };
        if same_ops(
            next.as_ref().map_or(&[], |d| d.ops.as_slice()),
            &self.doc.ops,
        ) {
            Ok(())
        } else {
            Err("it would load other edits".into())
        }
    }

    /// Ends a drag without saving it: what is left to save is `MeshesModel::may_end_edit`'s to decide.
    pub(super) fn end_drag(&mut self) {
        self.drag = None;
        self.history.break_merge();
    }

    /// After `switch_saved`: the draft (not a kept autosave) holds the edits, so the session can go on in its project.
    pub(super) fn saved_in_draft(&self) -> bool {
        !self.unsaved && self.kept_autosave.is_none()
    }

    /// Notes GD19, GD25, ruling E6-F: before this session writes `path`, a file there that is not as it knows it
    /// (`known`: the fingerprint of the bytes it last loaded or wrote there; other bytes, an unreadable file, or a
    /// file where it knew none) is moved aside to `<stem>.<unix seconds>.toml` (named in Messages), never overwritten.
    /// A draft that identifies the winning kept autosave stays in place until the atomic replacement. Ok(the
    /// fingerprint the write may then replace at `path`: `known`, the bytes copied aside, or None once moved away).
    fn free_unseen(
        &mut self,
        path: &Path,
        known: Option<String>,
        what: &str,
        exact: Option<&Path>,
    ) -> Result<Option<String>, String> {
        // a folder at the name is not moved: the write fails on it and destroys nothing
        if path.is_dir() || edit_doc::is_known(path, known.as_deref()) {
            return Ok(known);
        }
        let (notice, copied) = self.keep_aside(path, what, exact)?;
        self.open_lines.push(notice);
        Ok(copied)
    }

    fn record_changed_since_review(&self) -> String {
        format!(
            "The edit file beside {} changed since Review opened. Open Review again.",
            self.data_path.replace('/', "\\")
        )
    }

    fn needed_draft_backup(&self) -> Result<Option<PathBuf>, String> {
        (self.draft_unsaved()
            && self.draft_path.is_file()
            && !edit_doc::is_known(&self.draft_path, self.draft_fp.as_deref()))
        .then(|| record_move_aside(&self.draft_path))
        .transpose()
    }

    fn draft_removals(&self) -> impl Iterator<Item = &PathBuf> {
        self.legacy
            .as_ref()
            .filter(|path| self.record_path.as_ref() != Some(path))
            .into_iter()
            .chain(
                self.autosave
                    .as_ref()
                    .filter(|_| self.project.is_some() && self.plain_fp.is_some()),
            )
            .chain(
                self.kept_autosave
                    .as_ref()
                    .filter(|_| self.kept_fp.is_some()),
            )
    }

    fn move_kept_older(&mut self) -> Result<(), String> {
        let mut k = self.kept_older.take().expect("a known kept loser");
        match self.keep_aside(&k.path, "The kept autosave", Some(&k.backup.path)) {
            Ok((notice, _)) => self.open_lines.push(notice),
            Err(e) => {
                if k.backup.path.exists() {
                    k.backup.path = backup_name(&k.path); // the next Review can approve the new name
                }
                k.backup.last_error = Some(e.clone());
                self.kept_older = Some(k);
                return Err(e);
            }
        }
        Ok(())
    }

    /// Preserve the bytes at `path` under a sibling name: `exact` (a kept loser's, as Review offered it), else the
    /// first free `<stem>.<unix seconds>.toml`. The record, and a draft that identifies the winning kept autosave, are
    /// copied and stay at `path` for the caller's write to replace; anything else is moved there with one no-clobber
    /// move (Note LY). A copy goes through the handle whose `create_new` reserved the name, open until the bytes are
    /// synced, and the name must hold them afterwards: a name another program took meanwhile is never written, and the
    /// keep fails. A failed copy removes its reservation only while it is still empty (`publish::remove_if`).
    /// Ok((the Messages line, the fingerprint now at `path`: the copied bytes', None when they were moved away)).
    fn keep_aside(
        &self,
        path: &Path,
        what: &str,
        exact: Option<&Path>,
    ) -> Result<(String, Option<String>), String> {
        let keep_draft = self.kept_autosave.is_some() && path == self.draft_path;
        let keep_record = self.record_path.as_deref() == Some(path);
        let at_path = |e: std::io::Error| format!("{}: {e}", path.display());
        #[cfg(windows)]
        if keep_draft {
            check_removable(path).map_err(at_path)?;
        }
        let mut names = backup_names(path);
        let mut next =
            || exact.map_or_else(|| names.next().expect("free timestamp"), Path::to_path_buf);
        let (to, copied) = if keep_draft || keep_record {
            let (to, file) = loop {
                let to = next();
                match std::fs::File::create_new(&to) {
                    Ok(file) => break (to, file),
                    Err(e) if exact.is_none() && e.kind() == std::io::ErrorKind::AlreadyExists => {
                        continue
                    }
                    Err(e) if keep_record && e.kind() == std::io::ErrorKind::AlreadyExists => {
                        return Err(self.record_changed_since_review())
                    }
                    Err(e) => return Err(format!("{}: {e}", to.display())),
                }
            };
            run_after_reserve(&to);
            let copied = copy_into(path, file, &to)?;
            (to, Some(copied))
        } else {
            let to = loop {
                let to = next();
                match engine::publish::rename_noclobber(path, &to) {
                    Ok(true) => break to,
                    Ok(false) if exact.is_none() => continue,
                    Ok(false) => {
                        let e = std::io::Error::from(std::io::ErrorKind::AlreadyExists);
                        return Err(format!("{}: {e}", to.display()));
                    }
                    Err(e) => return Err(at_path(e)),
                }
            };
            (to, None)
        };
        if copied
            .as_deref()
            .is_some_and(|fp| !edit_doc::is_known(path, Some(fp)))
        {
            return Err(format!("{} changed during save", path.display()));
        }
        let line = format!(
            "{what} {} held edits of {} that this session did not open: kept as {}.",
            path.display(),
            self.data_path,
            to.display()
        );
        Ok((line, copied))
    }

    /// Note GD5 (c), GD11: a project is opened while this edit is touched and its draft is still the autosave, which
    /// the caller has made durable (`MeshesModel::may_end_edit`), so its time is the live edit's. Ruling E6-D: the
    /// decision `open` makes (`pick_draft`) runs against the project's draft and the kept autosave of its id. When the
    /// autosave wins, the document stays in memory and moves to the project's draft (`edit_doc::draft_path`), taking
    /// the project draft's id if it has one. The caller saves the edit there, keeping a displaced draft aside
    /// (Notes GD19, GD25). Ok(None) when the project's draft or kept autosave
    /// wins: nothing moved, and the caller opens the NIF in the project, where `open` makes the same decision (the
    /// live edit stays in the autosave). Err (nothing moved, the reason) when the project is not a folder or its
    /// draft does not load, so it is never overwritten.
    pub fn retarget(&mut self, project: &Path) -> Result<Option<Vec<String>>, String> {
        if !project.is_dir() {
            return Err(format!("{} no longer exists", project.display()));
        }
        let draft = edit_doc::draft_path(project, &self.data_path)?;
        let picked = pick_from(
            &draft,
            self.autosave.as_deref(),
            &self.data_path,
            true,
            self.doc.id.as_deref(),
        )?;
        if let Some(why) = picked.unreadable {
            return Err(why);
        }
        // Without a destination ID, reopening can only discover this kept file after the draft has been written.
        if picked
            .draft
            .as_ref()
            .and_then(|(d, _)| d.id.as_ref())
            .is_none()
        {
            if let Some((path, _)) = &picked.kept {
                return Err(format!(
                    "A newer kept autosave is at {}. Move it aside before opening this project.",
                    path.display()
                ));
            }
        }
        let Some(plain_fp) = picked.plain else {
            return Ok(None);
        };
        let theirs = picked.draft.map(|(d, _)| d);
        self.kept_older = picked.kept_older.map(KeptLoser::new);
        let dest_id = theirs.as_ref().and_then(|d| d.id.as_ref());
        self.id_on_disk = dest_id.is_some();
        if let Some(id) = dest_id.filter(|id| self.doc.id.as_ref() != Some(*id)) {
            self.doc.id = Some(id.clone());
            // The destination draft may own a record that changed since the plain autosave opened.
            self.recheck_record(true);
        }
        let mut lines = vec![];
        if theirs.is_some() {
            lines.push(format!(
                "Project opened: the open edit of {} goes to {}; the edits saved there are kept aside at the next \
                 save.",
                self.data_path,
                draft.display()
            ));
        }
        // Note GD25, rulings E6-F, E6-L: the destination's edits were never loaded, so none of the draft's bytes are
        // the session's (the first save moves them aside). The plain autosave is the session's only while it holds
        // the bytes the session itself last loaded or wrote there (its `draft_fp`): the fingerprint `pick_draft` read
        // belongs to a document the session does not adopt (it keeps its own ops)
        let own = self.draft_fp.take();
        self.plain_fp = own.filter(|fp| *fp == plain_fp);
        (self.project, self.draft_path) = (Some(project.to_path_buf()), draft);
        self.draft_backup = None;
        self.drag = None;
        self.history.break_merge();
        self.unsaved = true;
        Ok(Some(lines))
    }

    /// The export folder changed: the session keeps its draft and takes the new folder's record (`export`); nothing
    /// is written. Err (nothing moved, the reason as the row shows it) when the record does not load, so it is never
    /// overwritten, or when `root` holds the source copy (Note HS12).
    pub fn set_record_root(&mut self, root: Option<&Path>) -> Result<(), String> {
        // Note HS12: an export there would replace the source copy (pick_source skips that folder as well)
        if let Some(r) = root.filter(|r| same_dir(Path::new(&self.source_copy.root), r)) {
            return Err(format!(
                "{} holds the mesh this edit applies to ({}); an export there would replace it. Choose another \
                 export folder.",
                r.display(),
                self.source_copy.origin
            ));
        }
        let cannot = |r: &Path, e: String| {
            format!("could not open the edit document in {}: {e}", r.display())
        };
        let (edit_mod, record_path, export_path, record) = match root {
            Some(r) => {
                let p = edit_doc::doc_path(r, &self.data_path).map_err(|e| cannot(r, e))?;
                let export_path =
                    edit_doc::export_path(r, &self.data_path).map_err(|e| cannot(r, e))?;
                let record = edit_doc::load_fp(&p).map_err(|e| cannot(r, e))?;
                (r.to_path_buf(), Some(p), export_path, record)
            }
            None => (PathBuf::new(), None, PathBuf::new(), None),
        };
        (self.edit_mod, self.record_path, self.export_path) = (edit_mod, record_path, export_path);
        // the folder's export state, a forced re-export when its record names another source (in memory, E6-A)
        // ruling E6-I: a partial export belongs to the folder it was made in; another folder has its own record
        self.partial = None;
        self.take_record(record);
        self.export_note = None;
        self.refresh_blocked();
        Ok(())
    }
    /// Appends `ops` as one undo step. A push with the same merge key as the previous one (the next tick of a
    /// drag) replaces the drag's ops instead, each keeping the `base` of the drag's op with its merge key: a drag
    /// is one op (or one op per colour channel), plus the controller's start / stop while they follow the keys
    /// (B-P44), which come and go during the drag, and the SplitAlpha that started it (Note FA10).
    pub fn push(&mut self, ops: Vec<Op>, merge: Option<String>) {
        let merging = merge.is_some();
        let n = ops.len();
        let tail = self.drag_ops(merge.as_deref().unwrap_or_default()).len();
        let same_drag = merging && tail > 0;
        // Note FA10: a drag that started with a SplitAlpha (a shared alpha) keeps it; later ticks no longer see the
        // alpha as shared and push only the field op.
        let lead = same_drag
            && matches!(
                self.doc.ops[self.doc.ops.len() - tail].op,
                Op::SplitAlpha { .. }
            )
            && !matches!(ops.first(), Some(Op::SplitAlpha { .. }));
        self.drag = merge.clone().map(|k| (k, n + usize::from(lead)));
        let label = ops.first().map(op_name).unwrap_or_default();
        self.history.record(|| self.doc.to_text(), &label, merge);
        let mut old: Vec<DocOp> = match same_drag {
            true => self.doc.ops.split_off(self.doc.ops.len() - tail),
            false => vec![],
        };
        if lead {
            self.doc.ops.push(old.remove(0));
        }
        let key = |op: &Op| nif::edit::merge_key(op);
        for (i, mut op) in ops.into_iter().enumerate() {
            let same = old.get(i).filter(|d| key(&d.op) == key(&op));
            if let Some(d) = same.or_else(|| old.iter().find(|d| key(&d.op) == key(&op))) {
                keep_base(&mut op, &d.op);
            }
            self.doc.ops.push(DocOp {
                op,
                status: OpStatus::Applied,
            });
        }
        self.reapply();
        self.ops_changed(!merging); // a drag is saved when it ends (`flush`)
    }

    /// Ruling E6-B, the one way a change of the ops reaches disk (push, undo, redo, revert, a resolved conflict, a
    /// source reload): the session is unsaved BEFORE the save is tried, and only a successful write of the draft (or
    /// of a kept autosave in a failed switch) clears it, so a failed save never looks saved. `now` false (a drag
    /// tick) leaves the save to `flush`, except after a failed switch, where every change is the next try.
    fn ops_changed(&mut self, now: bool) {
        self.unsaved = true;
        // ruling E6-Y10: a change starts a save that has not failed: the line keeps naming the file until that save
        // fails (`held_failed` compares the ops again, so an undo back to what the file holds names it) or works
        self.held_stale = false;
        self.save_failed = false;
        if now || self.switch_failed {
            self.save();
        }
    }

    /// The ops of the drag with merge key `merge` while it runs (empty otherwise): their bases are the values from
    /// before the drag.
    pub fn drag_ops(&self, merge: &str) -> &[DocOp] {
        match &self.drag {
            Some((k, n)) if k == merge && self.doc.ops.len() >= *n => {
                &self.doc.ops[self.doc.ops.len() - n..]
            }
            _ => &[],
        }
    }

    /// Ends a drag: the next merged push is a new undo step, and an unsaved drag is saved.
    pub fn flush(&mut self) {
        self.drag = None;
        self.history.break_merge();
        if self.unsaved {
            self.save();
        }
    }

    fn restore(&mut self, text: Option<String>) -> bool {
        self.drag = None;
        let Some(t) = text else { return false };
        match EditDoc::from_text(&t) {
            // Undo changes the ops, not what is on disk: the export record and the source identity stay current.
            Ok(mut d) => {
                d.export = std::mem::take(&mut self.doc.export);
                d.source = self.doc.source.clone();
                d.id.clone_from(&self.doc.id);
                d.known_record = self.doc.known_record.take();
                self.doc = d;
            }
            Err(e) => {
                self.error = Some(e);
                return false;
            }
        }
        self.reapply();
        self.ops_changed(true);
        true
    }

    pub fn undo(&mut self) -> bool {
        let t = self.history.undo(self.doc.to_text());
        self.restore(t)
    }

    pub fn redo(&mut self) -> bool {
        let t = self.history.redo(self.doc.to_text());
        self.restore(t)
    }

    /// Drops op `i` (one undo step).
    pub fn revert(&mut self, i: usize) {
        if i >= self.doc.ops.len() {
            return;
        }
        self.drag = None;
        let label = format!("Revert: {}", op_name(&self.doc.ops[i].op));
        self.history.record(|| self.doc.to_text(), &label, None);
        self.doc.ops.remove(i);
        self.reapply();
        self.ops_changed(true);
    }

    /// A conflict resolved for my value: its base becomes the value the source has now.
    pub fn keep_mine(&mut self, i: usize) {
        let ops = match nif::edit::keep_mine(&self.source, &self.doc.ops(), i) {
            Ok(o) => o,
            Err(e) => {
                self.error = Some(e.to_string());
                return;
            }
        };
        self.drag = None;
        self.history
            .record(|| self.doc.to_text(), "Keep mine", None);
        for (d, op) in self.doc.ops.iter_mut().zip(ops) {
            d.op = op;
        }
        self.reapply();
        self.ops_changed(true);
    }

    /// The parsed patched NIF as the preview draws it: In game, each shape's simulated material (v2 B8); with Solo,
    /// every shape but the selected one is hidden.
    fn preview_nif(&self) -> ParsedNif {
        let mut p = (*self.parsed).clone();
        if let Some(rows) = &self.in_game {
            for (i, s) in p.shapes.iter_mut().enumerate() {
                if let Some((_, m, _)) = row_of(rows, i, s.id, |r| r.0) {
                    s.material = m.clone();
                }
            }
        }
        if self.solo {
            for (s, own) in p.shapes.iter_mut().zip(&self.parsed.shapes) {
                // Asked for by name, a shape is shown when only the file hides it (Note KU).
                let hidden = s.material.hidden && !own.material.hidden;
                s.material.hidden = hidden || self.selection != Selection::Shape(s.id.0);
            }
        }
        p
    }

    /// v2 B8 (closes R11): each shape's material as PGPatcher would leave the edited NIF (`pg_entries::simulate_shape`
    /// over `files`, the JSON of read `gen`), with its lines. Shapes without a texture set keep their material and get no
    /// line; PG_IGNORE ones keep it with `PG_IGNORED`; with a crashing JSON loaded both get its lines first (GE15). Those two checks run every time; only the simulation is cached
    /// (fix F1, keyed on the parsed material, `gen` and the presence `epoch`, which every scan and store change moves).
    /// `unknown` is set by `exists` when a store lookup erred: that shape's result still shows (the var-8 warning reads
    /// it) but is not reused, so the next request asks the store again. From the parsed edit (not `preview_nif`).
    pub fn in_game_materials(
        &mut self,
        files: &[PgFile],
        gen: u64,
        epoch: u64,
        exists: &dyn Fn(&str) -> bool,
        unknown: &std::cell::Cell<bool>,
    ) -> Vec<(ShapeId, MaterialState, Vec<String>)> {
        let nif_path = self.data_path.replace('/', "\\");
        let parsed = self.parsed.clone();
        let mut rows = Vec::with_capacity(parsed.shapes.len());
        // GE15: the whole run stops, so every shape gets the crash lines, ahead of the eligibility exits below.
        let crashes = crash_lines(files);
        for s in &parsed.shapes {
            let shape = self.model.shape(s.id.0);
            let lit = shape
                .and_then(|sm| sm.shader)
                .and_then(|b| self.model.lighting.get(&b))
                .is_some_and(|l| l.texture_set.is_some());
            if !lit {
                rows.push((s.id, s.material.clone(), crashes.clone()));
                continue;
            }
            if shape.is_some_and(|sm| pg_ignore(&self.model, sm)) {
                let mut notes = crashes.clone();
                notes.push(PG_IGNORED.to_string());
                rows.push((s.id, s.material.clone(), notes));
                continue;
            }
            // B-P41: outside the cache, whose key (the material) does not change when a controller is added.
            let env = shape
                .and_then(|sm| env_scale_ctrl(&self.model, sm))
                .is_some()
                && s.material.slsf2 & SLSF2_TRUE_PBR == 0;
            let c = self.sim_cache.entry(s.id).or_default();
            let hit = c
                .out
                .as_ref()
                .filter(|(m, g, r, _)| *m == s.material && *g == gen && *r == epoch);
            let (m, mut notes) = match hit {
                Some((_, _, _, out)) => out.clone(),
                None => {
                    let cands = match &c.cands {
                        Some((slots, g, v)) if *slots == s.material.slots && *g == gen => v.clone(),
                        _ => {
                            #[cfg_attr(
                                not(feature = "test-hooks"),
                                allow(
                                    unused_variables,
                                    reason = "`tested` is read only by the test hook below, which adds it to `match_tests`; without test-hooks nothing reads it"
                                )
                            )]
                            let (v, tested) = candidates(files, &nif_path, &s.material.slots);
                            #[cfg(feature = "test-hooks")]
                            {
                                self.match_tests += tested;
                            }
                            c.cands = Some((s.material.slots.clone(), gen, v.clone()));
                            v
                        }
                    };
                    unknown.set(false);
                    let out = simulate_shape(files, &cands, &nif_path, &s.material, exists);
                    // u64::MAX is no epoch: an errored lookup's result is never a hit
                    let epoch = if unknown.get() { u64::MAX } else { epoch };
                    c.out = Some((s.material.clone(), gen, epoch, out.clone()));
                    #[cfg(feature = "test-hooks")]
                    {
                        self.sim_runs += 1;
                    }
                    out
                }
            };
            if env && m.slsf2 & SLSF2_TRUE_PBR != 0 {
                notes.push(PGP_ENV_SCALE.to_string());
            }
            // GE6 (R3): badge only, outside the cache like the env check; the revert is not simulated.
            // GE16: a crashing run never reverts.
            if crashes.is_empty() && shape.is_some_and(|sm| pg_stock(&self.model, sm)) {
                notes.insert(0, PG_STOCK_REVERT.to_string());
            }
            rows.push((s.id, m, notes));
        }
        self.refresh_pg_warnings();
        self.refresh_problems();
        rows
    }

    /// Note GH1: the edited slot paths that `rows` (the simulation) replaces with another path, minus any path a
    /// shape or slot keeps as it is (that one is still loaded as named).
    pub(super) fn supplied_by(
        &self,
        rows: &[(ShapeId, MaterialState, Vec<String>)],
    ) -> Vec<String> {
        let (mut replaced, mut kept) = (BTreeSet::new(), BTreeSet::new());
        for (i, s) in self.parsed.shapes.iter().enumerate() {
            let sim = row_of(rows, i, s.id, |r| r.0).map(|(_, m, _)| m);
            for (i, t) in s.material.slots.iter().enumerate() {
                if t.norm.is_empty() {
                    continue;
                }
                let by = sim
                    .and_then(|m| m.slots.get(i))
                    .map_or("", |q| q.norm.as_str());
                if by.is_empty() || by == t.norm {
                    kept.insert(t.norm.as_str());
                } else {
                    replaced.insert(t.norm.as_str());
                }
            }
        }
        replaced.difference(&kept).map(|p| p.to_string()).collect()
    }

    /// In game before the JSON lands, or when it could not be read: every shape as edited, no line.
    pub fn plain_rows(&self) -> Vec<(ShapeId, MaterialState, Vec<String>)> {
        self.parsed
            .shapes
            .iter()
            .map(|s| (s.id, s.material.clone(), vec![]))
            .collect()
    }

    pub fn materials(&self) -> Vec<(ShapeId, MaterialState)> {
        self.preview_nif()
            .shapes
            .into_iter()
            .map(|s| (s.id, s.material))
            .collect()
    }

    /// Switches what the preview animates (B7's clip selector) and rebuilds the track cache.
    pub fn set_playing(&mut self, p: Playing) {
        self.playing = p;
        self.playing_name = match p {
            Playing::Clip(b) => self
                .model
                .sequences
                .iter()
                .find(|s| s.block == b)
                .and_then(|s| s.name.as_deref().map(str::to_string)),
            Playing::Free => None,
        };
        self.read_anim();
    }

    fn read_anim(&mut self) {
        let (m, b, p) = (&self.model, &self.patched, &self.parsed);
        self.anim = anim_tracks(m, b, p, self.playing);
        self.anim_shown = None;
        (self.motion, self.rig) = Default::default();
        let Ok(h) = nif::header::Header::parse(b) else {
            return;
        };
        self.motion = match self.playing {
            Playing::Free => nif::motion::free(&h, b, m),
            Playing::Clip(seq) => nif::motion::clip(&h, b, m, seq),
        };
        if !self.motion.is_empty() {
            let mut rig = Rig::new(&h, b, p);
            self.motion.left_out.append(&mut rig.notes);
            self.rig = Some(rig);
        }
    }

    /// The Time slider's span in scene time (B-P33): from 0 to the end of the longest controller (`cycle_end`). `ctrl_time` still does each controller's own wrapping, phase included. A clip uses
    /// its sequence's timing. None when nothing is animated, a controller's times are not finite, or the span is zero
    /// (C-P34 (b): only held values, no clock; `tick_anim` still shows them).
    pub fn anim_range(&self) -> Option<(f32, f32)> {
        self.anim_end()
            .filter(|e| e.is_finite() && *e > 0.0)
            .map(|e| (0.0, e))
    }

    fn has_particles(&self) -> bool {
        self.parsed.effects.iter().any(|e| e.particles.is_some())
    }

    /// A controller's times are not finite (+inf, NaN): playback is off and the panel says so.
    pub fn anim_invalid(&self) -> bool {
        self.anim_end().is_some_and(|e| !e.is_finite())
    }

    /// The shapes whose materials play: none while playback is off.
    fn animated(&self) -> impl Iterator<Item = ShapeId> + '_ {
        let on = !self.anim_invalid();
        self.anim.iter().filter(move |_| on).map(|(id, _, _)| *id)
    }

    /// The longest cycle in scene time, NaN or inf when a contributing controller's times are not finite.
    fn anim_end(&self) -> Option<f32> {
        if self.anim.is_empty() && self.motion.is_empty() {
            return None;
        }
        // f32::max would drop a NaN: keep it, so the range is rejected.
        let mut end = 0.0_f32;
        let mut fold = |e: f32| {
            end = if end.is_nan() || e.is_nan() {
                f32::NAN
            } else {
                end.max(e)
            };
        };
        match self.playing {
            Playing::Clip(seq) => {
                let s = self.model.sequences.iter().find(|s| s.block == seq)?;
                let flags = (s.cycle.min(3) as u16) << 1;
                fold(cycle_end(s.frequency, 0.0, s.start, s.stop, flags));
            }
            Playing::Free => {
                fold(self.motion.stop);
                self.anim
                    .iter()
                    .flat_map(|(_, _, t)| t)
                    .for_each(|t| fold(cycle_end(t.freq, t.phase, t.start, t.stop, t.flags)));
            }
        }
        Some(end)
    }

    /// Each animated shape's material at clock time `t`: `apply_anim` over the cached tracks, nothing parsed.
    pub fn frame_materials(&self, t: f32) -> Vec<(ShapeId, MaterialState)> {
        self.anim
            .iter()
            .map(|(id, base, tracks)| {
                let mut m = apply_anim(base, tracks, t);
                // Solo hides every other shape (preview_nif): a tick must not show it again.
                if self.solo {
                    m.hidden = self.selection != Selection::Shape(id.0);
                }
                (*id, m)
            })
            .collect()
    }
}

/// The row of shape `id` among rows kept in the shapes' order: the one at the shape's own index `i` when it is that
/// shape's, else the first with its id (as before, so a reordered or short list gives the same row). Ids are block
/// numbers, so they are unique.
fn row_of<T>(rows: &[T], i: usize, id: ShapeId, id_of: impl Fn(&T) -> ShapeId) -> Option<&T> {
    rows.get(i)
        .filter(|r| id_of(r) == id)
        .or_else(|| rows.iter().find(|r| id_of(r) == id))
}

/// The tracks of every shape in `p` (its shader's and its alpha property's), for `playing`; shapes with none are
/// left out.
fn anim_tracks(
    m: &NifModel,
    b: &[u8],
    p: &ParsedNif,
    playing: Playing,
) -> Vec<(ShapeId, MaterialState, Vec<Track>)> {
    // B-P41: one header parse, not one per property.
    let Ok(h) = nif::header::Header::parse(b) else {
        return vec![];
    };
    p.shapes
        .iter()
        .filter_map(|s| {
            let sm = m.shape(s.id.0)?;
            let tracks: Vec<Track> = [sm.shader, sm.alpha]
                .into_iter()
                .flatten()
                .flat_map(|prop| match playing {
                    Playing::Free => free_tracks_in(m, &h, b, prop),
                    Playing::Clip(seq) => clip_tracks_in(m, &h, b, seq, prop),
                })
                .collect();
            (!tracks.is_empty()).then(|| (s.id, s.material.clone(), tracks))
        })
        .collect()
}

/// Meshes UI T5b (Note CZ19): the heel height shape `shape` needs, Z = −(lowest bind-pose vertex Z) in root space,
/// rounded to 0.1. A skinned shape's vertices go through the inverse of its NiSkinData skin transform; an unskinned
/// one through its node chain. None when the shape has no drawable geometry (a non-lighting shape, an LE file).
pub fn heel_z_of(bytes: &[u8], shape: u32) -> Option<f32> {
    let parsed = render3d::parse(bytes);
    let s = parsed.shapes.iter().find(|s| s.id.0 == shape)?;
    let h = nif::header::Header::parse(bytes).ok()?;
    let m = nif::geom::skin_to_root(&h, bytes, shape as usize)
        .ok()?
        .unwrap_or(s.world);
    let low = s
        .mesh
        .positions
        .iter()
        .map(|p| m[2][0] * p[0] + m[2][1] * p[1] + m[2][2] * p[2] + m[2][3])
        .fold(f32::INFINITY, f32::min);
    let z = (-low * 10.0).round() / 10.0;
    z.is_finite().then_some(z + 0.0) // + 0.0: never "-0"
}

/// The other weight file of `data_path`: `…_0.nif` ↔ `…_1.nif` (any case, the case kept). None for other names.
pub fn weight_sibling_of(data_path: &str) -> Option<String> {
    let dot = data_path.len().checked_sub(4)?;
    if !data_path.get(dot..)?.eq_ignore_ascii_case(".nif") {
        return None;
    }
    let (stem, ext) = data_path.split_at(dot);
    let other = match stem.get(stem.len().checked_sub(2)?..)? {
        "_0" => "_1",
        "_1" => "_0",
        _ => return None,
    };
    Some(format!("{}{other}{ext}", &stem[..stem.len() - 2]))
}

/// The Z of the last "NPC" entry of an SDTA string (`[{"name":"NPC","pos":[x,y,Z]}, …]`): the entry RaceMenu uses.
pub fn sdta_npc_z(sdta: &str) -> Option<f32> {
    let v: serde_json::Value = serde_json::from_str(sdta).ok()?;
    let npc = v
        .as_array()?
        .iter()
        .rev()
        .find(|e| e.get("name").and_then(|n| n.as_str()) == Some("NPC"))?;
    npc.get("pos")?.get(2)?.as_f64().map(|z| z as f32)
}

/// `sdta` with its last "NPC" entry's Z set to `z`, other entries kept; an "NPC" entry is appended when there is
/// none. None when the string is not a JSON array.
pub fn sdta_with_npc_z(sdta: &str, z: f32) -> Option<String> {
    let mut v: serde_json::Value = serde_json::from_str(sdta).ok()?;
    let list = v.as_array_mut()?;
    // T5b review Important 2: `z` as given, in its shortest f32 form ("2.25", "7.3"), so it reads back as the same
    // f32 that HH_OFFSET holds.
    let zv: serde_json::Value = serde_json::from_str(&z.to_string()).ok()?;
    let npc = list
        .iter_mut()
        .rev()
        .find(|e| e.get("name").and_then(|n| n.as_str()) == Some("NPC"));
    match npc {
        Some(e) => {
            let pos = e
                .as_object_mut()?
                .entry("pos")
                .or_insert(serde_json::json!([0, 0, 0]));
            match pos.as_array_mut() {
                Some(p) if p.len() >= 3 => p[2] = zv,
                _ => *pos = serde_json::json!([0, 0, zv]),
            }
        }
        None => list.push(serde_json::json!({"name": "NPC", "pos": [0, 0, zv]})),
    }
    serde_json::to_string(&v).ok()
}

/// Meshes UI T2: per shape, "N: title, title (clip)" over its shader's and its alpha's controllers; "none" without.
/// A shader that is not a BSLightingShaderProperty has controllers the editor does not read: its shape lists only its
/// alpha controllers, and gets no line (rather than a wrong "none") when it has none.
pub(crate) fn card_ctrls(m: &NifModel) -> HashMap<u32, String> {
    m.shapes
        .iter()
        .filter_map(|s| {
            let other = s.shader.is_some_and(|b| !m.lighting.contains_key(&b));
            let lit = s.shader.and_then(|b| m.lighting.get(&b));
            let slsf2 = lit.map_or(0, |l| l.lighting.slsf2);
            let props = [
                lit.map(|l| &l.prop),
                s.alpha.and_then(|b| m.alphas.get(&b)).map(|a| &a.prop),
            ];
            let titles: Vec<String> = props
                .into_iter()
                .flatten()
                .flat_map(|p| &p.ctrls)
                .filter_map(|c| m.ctrls.get(c).map(|t| (c, t)))
                .map(|(c, t)| {
                    let title = nif::edit::validate::ctrl_title(t, slsf2);
                    match m.managed(*c) {
                        true => format!("{title} (clip)"),
                        false => title,
                    }
                })
                .collect();
            let line = match titles.len() {
                0 if other => return None,
                0 => "none".to_string(),
                n => format!("{n}: {}", titles.join(", ")),
            };
            Some((s.block, line))
        })
        .collect()
}

/// Meshes UI T2: where Edit opens. The card picked outside edit mode (same block and name, else the only shape with
/// that name, since the shown copy may be PGPatcher's and numbered differently), else the only shape, else Root.
pub fn first_selection(m: &NifModel, picked: Option<&(u32, Option<String>)>) -> Selection {
    if let Some(block) = picked.and_then(|(b, n)| super::edit_counterpart(m, *b, n.as_deref())) {
        return Selection::Shape(block);
    }
    match m.shapes.as_slice() {
        [only] => Selection::Shape(only.block),
        _ => Selection::Root,
    }
}

fn read_source(source: &[u8]) -> Result<(nif::scan::NifScan, NifModel), String> {
    let cannot = |e: nif::NifError| format!("This NIF cannot be edited: {e}");
    let scan = nif::scan::scan(source).map_err(cannot)?;
    Ok((scan, read_model(source).map_err(cannot)?))
}

fn source_id(copy: &PathCopy, data_path: &str, source: &[u8]) -> SourceId {
    SourceId {
        origin: copy.origin.clone(),
        data_path: data_path.into(),
        archive: (copy.kind == KIND_BSA).then(|| copy.root.clone()),
        size: source.len() as u64,
        sha256: edit_doc::sha256_hex(source),
    }
}

/// Each shape's (shader type, slot paths) for [`texture_sources`].
fn slot_paths<'a>(shapes: impl IntoIterator<Item = &'a ParsedShape>) -> Vec<(u32, Vec<String>)> {
    shapes
        .into_iter()
        .map(|s| {
            let (ty, slots) = lookup_key(&s.material);
            (ty, slots.map(str::to_owned).collect())
        })
        .collect()
}

/// What [`texture_sources`] reads of a material: its shader type and slot paths. [`slot_paths`] and
/// [`same_lookup`] both go through it, so the store lookup and its trigger cannot drift apart.
fn lookup_key(m: &MaterialState) -> (u32, impl Iterator<Item = &str>) {
    (m.shader_type, m.slots.iter().map(|t| t.norm.as_str()))
}

/// Whether `a` and `b` name the same textures to [`texture_sources`].
fn same_lookup(a: &MaterialState, b: &MaterialState) -> bool {
    let ((ta, sa), (tb, sb)) = (lookup_key(a), lookup_key(b));
    ta == tb && sa.eq(sb)
}

/// The same folder, ignoring ASCII case, `/` versus `\` and a trailing separator (MO2 paths on Windows).
pub(crate) fn same_dir(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        let s = p.to_string_lossy().replace('/', "\\");
        s.trim_end_matches('\\').to_ascii_lowercase()
    };
    norm(a) == norm(b)
}

/// A transfer's pre-record has no document ID. Older pre-records kept the prior ID, so an identical snapshot
/// with mismatched IDs cannot prove the final write succeeded either.
fn completed_nif_hash<'a>(record: &'a EditDoc, ops: &[DocOp]) -> Option<&'a str> {
    if record.export.owner.is_some()
        && record.id != record.export.owner
        && (record.id.is_none() || same_ops(&record.ops, ops))
    {
        return None;
    }
    record.export.sha256.as_deref()
}

fn read_installed(path: &Path) -> std::io::Result<Vec<u8>> {
    #[cfg(feature = "test-hooks")]
    INSTALLED_READS.with(|n| n.set(n.get() + 1));
    std::fs::read(path)
}

fn installed_hash(path: &Path) -> Result<Option<[u8; 32]>, String> {
    match read_installed(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Cannot read {}: {e}", path.display())),
        Ok(bytes) => Ok(Some(Sha256::digest(bytes).into())),
    }
}

fn classify_installed(
    hash: Option<[u8; 32]>,
    last: Option<&str>,
    partial: Option<&str>,
    other_owner: bool,
    output: impl FnOnce() -> [u8; 32],
) -> InstalledNif {
    let Some(hash) = hash else {
        return InstalledNif::default();
    };
    let mut hex = [0; 64];
    hex::encode_to_slice(hash, &mut hex).expect("two hex digits per hash byte");
    let ours = !other_owner
        && [last, partial]
            .into_iter()
            .flatten()
            .any(|expected| expected.as_bytes() == hex);
    InstalledNif {
        foreign: (!ours).then_some(hash),
        matches_output: hash == output(),
    }
}

/// The header's block count; 0 when it does not parse.
fn block_count(b: &[u8]) -> u32 {
    nif::header::Header::parse(b).map_or(0, |h| h.sizes.len() as u32)
}

/// A new `Content::Parsed` key: every load of edited bytes is a new load (R10).
pub(super) fn next_key() -> u64 {
    static KEY: AtomicU64 = AtomicU64::new(1);
    KEY.fetch_add(1, Ordering::Relaxed)
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static INSTALLED_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static OBSERVATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static ROW_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static ANIM_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static BACKUP_PROBES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static AFTER_RESERVE: std::cell::RefCell<Option<ReserveHook>> = const { std::cell::RefCell::new(None) };
}

/// A test's stand-in for another program acting on a backup name `keep_aside` has just reserved.
#[cfg(feature = "test-hooks")]
pub type ReserveHook = Box<dyn FnMut(&Path)>;

/// Runs `f` on this thread with the reserved name each time `keep_aside`'s `create_new` reservation succeeds, before
/// anything is copied into it. None removes it.
#[cfg(feature = "test-hooks")]
pub fn after_reserve(f: Option<ReserveHook>) {
    AFTER_RESERVE.with(|h| *h.borrow_mut() = f);
}

fn run_after_reserve(reserved: &Path) {
    #[cfg(feature = "test-hooks")]
    AFTER_RESERVE.with(|h| {
        if let Some(f) = h.borrow_mut().as_mut() {
            f(reserved);
        }
    });
    #[cfg(not(feature = "test-hooks"))]
    let _ = reserved;
}

#[cfg(feature = "test-hooks")]
pub fn installed_reads() -> usize {
    INSTALLED_READS.with(std::cell::Cell::get)
}

/// How many times a review row read the export path's metadata on this thread (H23's test: one per frame).
#[cfg(feature = "test-hooks")]
pub fn review_observations() -> usize {
    OBSERVATIONS.with(std::cell::Cell::get)
}

/// How many review rows `nif_review_rows` built on this thread (H23's test: one per frame).
#[cfg(feature = "test-hooks")]
pub fn review_row_builds() -> usize {
    ROW_BUILDS.with(std::cell::Cell::get)
}

#[cfg(feature = "test-hooks")]
pub fn backup_probes() -> usize {
    BACKUP_PROBES.with(std::cell::Cell::get)
}

/// How many `refresh_blocked` calls this thread made (Note GP8's test: one per change).
#[cfg(feature = "test-hooks")]
pub fn block_check_count() -> usize {
    CHECKS.with(std::cell::Cell::get)
}

/// The Time slider of a mesh that moves nothing but particles, in seconds.
const PARTICLES_RANGE: (f32, f32) = (0.0, 10.0);

/// How many times `tick_anim` ran its departure and restoration pass on this thread (H14's test: a settled
/// animation runs none).
#[cfg(feature = "test-hooks")]
pub fn anim_scans() -> usize {
    ANIM_SCANS.with(std::cell::Cell::get)
}

#[cfg(feature = "test-hooks")]
impl NifEdit {
    /// The animated shapes' materials are on screen for the clock's time (`anim_shown` is set).
    pub fn anim_settled(&self) -> bool {
        self.anim_shown.is_some()
    }

    /// The state after a failed texture lookup: the next `edit_changed` asks the store for every shape (a retry).
    pub fn fail_lookup_for_test(&mut self) {
        self.lookup_failed = true;
    }

    /// Changes what the installed NIF is judged against with no new revision (H23's test): the expected hash and the
    /// record's owner.
    pub fn set_expectation_for_test(&mut self, sha: Option<String>, owner: Option<String>) {
        (self.record_sha, self.record_owner) = (sha, owner);
    }

    /// `supplied_by` over injected simulation rows.
    pub fn supplied_by_for_test(
        &self,
        rows: &[(ShapeId, MaterialState, Vec<String>)],
    ) -> Vec<String> {
        self.supplied_by(rows)
    }
}

impl MeshesModel {
    #[cfg(feature = "test-hooks")]
    pub fn show_edit_preview_for_test(&mut self) -> bool {
        self.show_edit_preview()
    }

    /// `edit_changed` with `before` as the materials from before the change.
    #[cfg(feature = "test-hooks")]
    pub fn edit_changed_for_test(&mut self, before: Vec<(ShapeId, MaterialState)>) {
        self.edit_changed(before);
    }

    /// Attempts of the project switch's two saves so far, by the open session and the ones before it (ruling r4-2).
    #[cfg(feature = "test-hooks")]
    pub fn switch_save_attempts_for_test(&self) -> u32 {
        self.switch_attempts_done + self.edit.as_ref().map_or(0, |e| e.switch_save_attempts)
    }

    /// Ends the session and opens the same NIF again in `project`, keeping the selection (what a project switch does
    /// once the edits are saved). Nothing when the session may not end (`may_end_edit`).
    fn reopen_keeping_selection(&mut self, project: Option<&Path>) -> bool {
        let Some(selection) = self.edit.as_ref().map(|e| e.selection) else {
            return true;
        };
        if !self.drop_edit_for(true) {
            return false;
        }
        self.open_edit_in(project.map(Path::to_path_buf));
        let keep = self.edit.as_ref().is_some_and(|e| match selection {
            Selection::Root => true,
            Selection::Shape(id) => e.parsed.shapes.iter().any(|s| s.id.0 == id),
        });
        if keep {
            self.select_edit(selection);
        }
        true
    }

    /// A retry of a session that could not be saved worked (`NifEdit::save`). With a project switch waiting
    /// (`pending_root`, the root last asked for), the session ends and the NIF opens in that project; when that is the
    /// session's own project and its draft took the edits, the session simply goes on there. With none waiting (a
    /// refused Close edit or another NIF), the session goes on, saved.
    pub(super) fn finish_switch(&mut self) {
        let Some(e) = self.edit.as_mut().filter(|e| e.switch_saved) else {
            return;
        };
        e.switch_saved = false;
        let Some(to) = self.pending_root.take() else {
            return;
        };
        // ruling E6-R3: a retry finishes only the switch to the project the app has open now
        if to != self.project_root {
            self.error = Some(format!(
                "The edits of {} were saved, but the project switch they waited for ({}) is no longer the open \
                 project; the edit stays open here.",
                e.data_path,
                to.as_deref().map_or("no project".into(), |p| p.display().to_string())
            ));
            return;
        }
        if e.project == to && e.saved_in_draft() {
            return;
        }
        // ruling E6-R: a no-project edit enters a project only through the one carry (`switch_project`), never through
        // the ordinary open, which would leave the edit in the shared plain autosave
        if e.project.is_none() && to.is_some() {
            self.switch_project(to.as_deref());
            return;
        }
        // ruling E6-K: the retry just saved; when the next open still would not load the edits the switch keeps
        // waiting, in the failed state, without saving the same edits a second time
        if let Err(w) = e.durable_leaving(Some(&to)) {
            let why =
                format!("they were saved, but opening this NIF again would not load them ({w})");
            let switching = e.switch_wording;
            e.set_switch_failed(&why, switching);
            self.pending_root = Some(to);
            return;
        }
        if !self.reopen_keeping_selection(to.as_deref()) {
            self.pending_root = Some(to);
        }
    }

    /// Note KO: the window may close: the open edit is saved, or would be found again, or is `lose`, the one that may
    /// be lost. Otherwise the reason and the edit's `rev`.
    pub fn may_close(&mut self, lose: Option<u64>) -> Result<(), (String, u64)> {
        let may_go = lose.is_some() && lose == self.edit.as_ref().map(|e| e.rev);
        if may_go || self.may_end_edit(self.pending_root.is_some()) {
            return Ok(());
        }
        // Read now: the check above ends an open drag.
        let edit = self.edit.as_ref().map_or(0, |e| e.rev);
        let why = self.error.as_deref().unwrap_or_default();
        // The rest of the line is advice for a session that goes on.
        let why = why.split(" They are still open here.").next();
        Err((why.unwrap_or_default().to_string(), edit))
    }

    /// Ruling E6-C, the one check before any session ends (another NIF, Close edit, the Edit toggle, a project
    /// switch, a scan's reload): true only when the next open would load its ops (`NifEdit::durable_leaving`, rulings
    /// E6-G, E6-K), asked before and again after the saves (the draft, then the kept autosave; with no project the
    /// plain autosave; each never over a file that is not the session's, E6-F). A save that worked is no permission by
    /// itself. Otherwise the session stays as it is, its footer and export say
    /// why (`retarget_error`), and so does `error` for the refused action. `switching`: the action is a project switch
    /// (its own wording, ruling r3-3).
    fn may_end_edit(&mut self, switching: bool) -> bool {
        // a project switch opens the NIF in the new root next: its open is the one that must find the edits when the
        // session's own place cannot (a renamed project, ruling r3-2)
        let dest = switching.then(|| self.project_root.clone());
        let Some(e) = self.edit.as_mut() else {
            return true;
        };
        e.end_drag();
        if e.durable_leaving(dest.as_ref()).is_ok() {
            return true;
        }
        // ruling E6-K: the one permission is `durable()`, asked again after the saves; a save that worked is not one
        let why = match e.save_for_switch() {
            Ok(()) => match e.durable_leaving(dest.as_ref()) {
                Ok(()) => return true,
                Err(w) => {
                    format!("they were saved, but opening this NIF again would not load them ({w})")
                }
            },
            Err(why) => why,
        };
        e.set_switch_failed(&why, switching);
        self.error = e.retarget_error.clone();
        false
    }

    /// The opened project changed (`MeshesModel::set_project_root`): what the open edit does (review E6).
    /// - back in its own project while a switch is waiting (ruling r4-5): the draft is saved there and the session
    ///   goes on; when that save fails too, the switch waits as before;
    /// - none to a project with a touched session: it moves to the project's draft (Note GD5 (c)), the one carry-over;
    /// - otherwise the session ends once its edits are durable (`may_end_edit`: the old project's draft, or a kept
    ///   autosave) and the NIF opens again from the new place. When no save works the session stays open, blocked,
    ///   the wanted root waits in `pending_root`, and nothing is retried until the next edit (ruling r3-3).
    pub(super) fn switch_project(&mut self, to: Option<&Path>) {
        // ruling E6-R3: one waiting target, the latest request: each request replaces it (each branch that waits sets
        // it again), and a carry that succeeds leaves none
        self.pending_root = None;
        let Some(e) = self.edit.as_mut() else {
            return;
        };
        if e.switch_failed && e.project.as_deref() == to {
            // the wanted root is A now; it stays wanted until a save into A works (Important 8)
            self.pending_root = Some(to.map(Path::to_path_buf));
            if e.save_back_into_own_project() {
                self.pending_root = None;
            }
            return;
        }
        if let (None, Some(p), true) = (&e.project, to, e.touched()) {
            // ruling E6-D: the live edit is durable in its autosave first, so the decision reads its time
            if !self.may_end_edit(true) {
                self.pending_root = Some(to.map(Path::to_path_buf));
                return;
            }
            let Some(e) = self.edit.as_mut() else { return };
            match e.retarget(p) {
                Ok(Some(lines)) => {
                    self.messages.extend(lines);
                    // ruling E6-H1: ops the project's own files already hold write nothing (a history-only carry);
                    // other ops are written into its draft now, the plain autosave removed only after that save
                    // (and only while it holds the adopted bytes, E6-L). A failed save leaves the session unsaved,
                    // with its reason, and the plain autosave where it is.
                    if e.durable() {
                        e.unsaved = false;
                    } else {
                        e.save();
                        // ruling E6-R2: the carry succeeded only when P's next open loads these ops (`durable`), not
                        // when a write did
                        if let Err(w) = e.durable_why() {
                            // ruling E6-R: the reason stays on the footer and the export, and the switch waits, so each
                            // later save tries P's draft again, until P's own files load these ops
                            let why = e.error.take().unwrap_or(w);
                            e.set_switch_failed(&why, true);
                            self.error = e.retarget_error.clone();
                            self.pending_root = Some(Some(p.to_path_buf()));
                        }
                    }
                    return;
                }
                Ok(None) => {} // the project's own edits are newer: the NIF opens there, below
                // never overwritten: the edits stay in the autosave, and the draft is not opened over them
                // ruling E6-R4: the carry is not done: the switch waits for P, failed, with this reason (and the Export
                // block) until a carry succeeds
                Err(why) => {
                    let why = format!(
                        "could not move them into the project: {why}; they stay in the autosave"
                    );
                    e.set_switch_failed(&why, true);
                    self.error = e.retarget_error.clone();
                    self.pending_root = Some(Some(p.to_path_buf()));
                    return;
                }
            }
        }
        if !self.may_end_edit(true) {
            self.pending_root = Some(to.map(Path::to_path_buf));
            return;
        }
        self.pending_root = None;
        self.reopen_keeping_selection(to);
    }

    /// Where NIF edits go: the chosen export folder, and nowhere without one (Note GD5 supersedes CI29's
    /// `<instance>\mods\sdc NIF Edits` default).
    pub fn edit_mod(&self) -> Option<PathBuf> {
        self.nif_export_root.clone()
    }

    /// Note GD5 (c), Review E6: the plain autosave of `path` (beside the scan store), the draft while no project is
    /// open; with a project, the folder its kept autosaves go to. The export folder plays no part.
    fn autosave_of(&self, path: &str) -> Option<PathBuf> {
        let dir = self.store_path.as_ref()?.parent()?;
        edit_doc::autosave_path(dir, path).ok()
    }

    /// Opens an edit session for the selected NIF and shows its patched bytes as `Content::Parsed` (an LE NIF
    /// opens with no preview). An open session that may not end (ruling E6-C) stays, and nothing opens.
    pub fn open_edit(&mut self) {
        self.open_edit_in(self.project_root.clone());
    }

    /// `open_edit` with the draft read from `project` (a project switch names the root it waited for).
    fn open_edit_in(&mut self, project: Option<PathBuf>) {
        if !self.drop_edit() {
            return;
        }
        // Final review Minor 8: the column before Edit (Edit locks it on Shapes); `drop_edit` puts it back.
        let column = self.shapes_col;
        let Some(row) = self.selected_row().cloned() else {
            return;
        };
        let edit_mod = self.edit_mod();
        match self.start_edit(&row.path, edit_mod.as_deref(), project.as_deref()) {
            Ok((mut e, content)) => {
                e.selection = first_selection(&e.model, self.card_sel.as_ref());
                self.messages.append(&mut e.open_lines);
                let old = self.closed.remove(&badge_key(&e.data_path));
                let same = old
                    .and_then(|c| c.session)
                    .is_some_and(|old| e.take_over(&old, self.move_asides_frozen));
                self.edit = Some(e);
                // An LE edit puts nothing else in the view.
                #[cfg(feature = "physics")]
                self.close_physics();
                if self.move_asides_frozen && !same {
                    self.freeze_session(&row.path); // Review is open: its row names the backups at once
                }
                self.shapes_col_before = Some(column);
                // The edit opens on Edited source (v2 B8: In game is pgpsim over it).
                self.view_source = true;
                self.refresh_in_game(); // Note GH1: starts the JSON read for the paths PGPatcher supplies
                if let Some(c) = content {
                    self.v3.set_content(Some(c), false);
                    self.v3.read_profiles(self.store_path.as_deref(), &[]);
                    self.v3.nif_view = true;
                }
                self.refresh_placement();
                self.edit_checks();
            }
            Err(e) => {
                #[cfg(feature = "physics")]
                self.close_physics();
                // A previous session's Parsed preview would no longer match the error.
                if !self.v3.is_mesh() {
                    self.load_shapes();
                }
                self.error = Some(e);
            }
        }
    }

    fn start_edit(
        &self,
        path: &str,
        edit_mod: Option<&Path>,
        project: Option<&Path>,
    ) -> Result<(NifEdit, Option<Content>), String> {
        let e = self.start_session(path, edit_mod, project)?;
        let c = self.edit_content(&e)?;
        Ok((e, c))
    }

    /// `start_edit` without the 3D preview.
    fn start_session(
        &self,
        path: &str,
        edit_mod: Option<&Path>,
        project: Option<&Path>,
    ) -> Result<NifEdit, String> {
        let store = self.store.as_ref().ok_or("No scan store.")?;
        edit_doc::win(path)?; // before the read: a loose copy's root joined with `..` would read outside its mod
        let copies = store.copies_of_path(path).map_err(db_err)?;
        let src = pick_source(&copies, edit_mod.unwrap_or(Path::new("")), path)
            .ok_or_else(|| format!("No source copy of {path} to edit."))?
            .clone();
        let bytes = read_file(&FileSource::from_store(src.kind, &src.root, path))?;
        let autosave = self.autosave_of(path);
        let mut e = NifEdit::open(bytes, src, path, project, edit_mod, autosave.as_deref())?;
        e.copies = copies;
        e.weight_sibling = weight_sibling_of(path)
            .filter(|s| store.copies_of_path(s).is_ok_and(|c| !c.is_empty()));
        Ok(e)
    }

    /// The session's patched bytes as a new `Content::Parsed` (None for an LE NIF).
    fn edit_content(&self, e: &NifEdit) -> Result<Option<Content>, String> {
        let store = self.store.as_ref().ok_or("No scan store.")?;
        if e.le_mesh {
            return Ok(None);
        }
        let mut nif = e.preview_nif();
        nif.head_part = store.is_head_part_mesh(&e.data_path).unwrap_or(false); // shading only, as mesh_spec
        let mut paths = slot_paths(&nif.shapes);
        let fx = nif.effects.iter().map(|e| &e.effect);
        paths.extend(fx.map(|e| (0, vec![e.source.norm.clone(), e.greyscale.norm.clone()])));
        let textures = texture_sources(store, &paths).map_err(db_err)?;
        Ok(Some(Content::Parsed {
            key: next_key(),
            nif: Arc::new(nif),
            textures: Arc::new(textures),
        }))
    }

    /// Shows the open session's edit preview, rebuilt from its current edits, on the toggle's side (v2 B8: In game
    /// overlays the simulated materials).
    /// False when there is none to show (no session, an LE NIF, or an error, which goes to `error`).
    pub(super) fn show_edit_preview(&mut self) -> bool {
        self.refresh_in_game();
        let Some(e) = &self.edit else { return false };
        match self.edit_content(e) {
            Ok(Some(c)) => {
                self.v3.set_content(Some(c), false);
                self.v3.read_profiles(self.store_path.as_deref(), &[]);
                self.v3.nif_view = true;
                if let Some(e) = &mut self.edit {
                    e.anim_shown = None;
                }
                true
            }
            Ok(None) => false,
            Err(err) => {
                self.error = Some(err);
                false
            }
        }
    }

    /// An edit is open but the 3D view shows a plain copy (`show_edit_preview` failed): the edits are not on screen.
    pub fn edit_preview_hidden(&self) -> bool {
        self.edit.as_ref().is_some_and(|e| !e.le_mesh) && !self.v3.nif_view
    }

    /// Ends the session (what is not durable is saved first) and shows the NIF as a mesh again. A session that may not
    /// end stays (ruling E6-C).
    pub fn close_edit(&mut self) {
        if self.edit.is_none() {
            return;
        }
        if self.drop_edit() {
            self.load_shapes();
        }
    }

    /// Ends the session without touching the view's content, once `may_end_edit` allows it; false (nothing changed)
    /// when it does not.
    pub(super) fn drop_edit(&mut self) -> bool {
        self.drop_edit_for(false)
    }

    /// `drop_edit`; `switching`: for a project switch (the refusal's wording).
    fn drop_edit_for(&mut self, switching: bool) -> bool {
        if !self.may_end_edit(switching) {
            return false;
        }
        self.quick_export_request = None;
        if let Some(column) = self.shapes_col_before.take() {
            self.shapes_col = column;
        }
        if let Some(mut e) = self.edit.take() {
            // Note GD29: its answer ends here; the other rows keep theirs (Note KG).
            self.nif_answers.remove(&e.data_path.to_ascii_lowercase());
            #[cfg(feature = "test-hooks")]
            {
                self.switch_attempts_done += e.switch_save_attempts;
            }
            // Not after a refused project switch: the open project has its own edit of this mesh, or none (Note KG).
            let ours = e.project == self.project_root;
            if ours && e.has_badge() {
                let draft = edit_doc::load(&e.draft_path).ok().flatten();
                let record = e
                    .record_path
                    .as_ref()
                    .and_then(|p| edit_doc::load(p).ok().flatten());
                match disk_badge(draft, record) {
                    Some(badge) => self.doc_badges.insert(badge_key(&e.data_path), badge),
                    None => self.doc_badges.remove(&badge_key(&e.data_path)),
                };
            }
            self.messages.append(&mut e.open_lines);
            if let Some(err) = e.error.take() {
                self.error = Some(err);
            }
            self.pending_root = None; // a switch waiting on this session waits no more
            match !switching && ours && e.pending() {
                true => self.keep_closed(e),
                false => {
                    self.move_aside_shown.remove(&e.data_path);
                }
            }
            if !switching && !ours {
                self.refresh_doc_badges();
            }
        }
        self.v3.nif_view = false;
        self.v3.clock = None;
        true
    }

    /// Note KG: `e` is closed with something to export: it keeps its Review row.
    fn keep_closed(&mut self, e: NifEdit) {
        let key = badge_key(&e.data_path);
        if self.doc_badges.get(&key) != Some(&DocBadge::Conflict) {
            self.doc_badges.insert(key.clone(), DocBadge::Pending);
        }
        let closed = ClosedEdit {
            draft: e.saved_meta(),
            session: Some(e),
            ..Default::default()
        };
        self.closed.insert(key, closed);
    }

    /// Note KG: after `doc_badges` were read from disk: every pending NIF but the open one has its entry in `closed`, and
    /// each draft is read again (`load_closed`). A session still pending for a reason no badge knows (its exported file
    /// or its source changed) stays; one with no draft here any more goes. `bad`: the drafts that do not read.
    fn sync_closed(&mut self, bad: Vec<String>) {
        self.mo2_kept = None; // the modlist may have changed with what made it run
        let open = self.edit.as_ref().map(|e| badge_key(&e.data_path));
        let waits =
            |b: Option<&DocBadge>| matches!(b, Some(DocBadge::Pending | DocBadge::Conflict));
        // With no project the record alone may be another instance's, with the same export folder.
        let mut here: Vec<String> = self.closed.keys().cloned().collect();
        here.retain(|key| self.project_root.is_some() || self.scan_holds(key));
        let badges = &mut self.doc_badges;
        self.closed.retain(|key, c| {
            let pending = c.session.as_ref().is_some_and(NifEdit::pending);
            if pending && here.contains(key) && badges.get(key) == Some(&DocBadge::Exported) {
                badges.insert(key.clone(), DocBadge::Pending);
            }
            waits(badges.get(key))
        });
        let pending = badges.iter().filter(|(_, b)| waits(Some(b)));
        for key in pending.map(|(key, _)| key.clone()).chain(bad) {
            if open.as_ref() != Some(&key) {
                self.closed.entry(key).or_default().stale = true;
            }
        }
    }

    /// Note KG: whether drafts of closed edits still wait to be read, and can be.
    pub fn closed_loading(&self) -> bool {
        self.store_settled() && self.closed.values().any(|c| c.stale)
    }

    /// Note KG: reads the drafts of the closed edits that wait for it, for about `budget` (None: all of them). True when
    /// one was read. `freeze`: while Review is open, a changed edit gets its backup names; an export passes false, as it
    /// may only use names Review showed.
    pub(super) fn load_closed(&mut self, budget: Option<Duration>, freeze: bool) -> bool {
        if !self.closed_loading() {
            return false;
        }
        let start = Instant::now();
        let (edit_mod, project) = (self.edit_mod(), self.project_root.clone());
        let mo2 = match self.mo2_kept.take() {
            Some((m, t, mode, look))
                if m == edit_mod && t == self.target && mode == self.texture_mode =>
            {
                look
            }
            _ => self.mo2_look(),
        };
        loop {
            let next = self.closed.iter().find(|(_, c)| c.stale);
            let Some(key) = next.map(|(key, _)| key.clone()) else {
                break;
            };
            let read = self.start_session(&key, edit_mod.as_deref(), project.as_deref());
            let old = self.closed.remove(&key).and_then(|c| c.session);
            match read {
                Ok(mut e) => {
                    let same = old
                        .as_ref()
                        .is_some_and(|old| e.take_over(old, self.move_asides_frozen));
                    if let Some(old) = old.filter(|_| same) {
                        // Still closed: its last result stands, and its own unfinished export asks nothing (E6-N).
                        (e.partial, e.export_note) = (old.partial, old.export_note);
                        e.refresh_blocked();
                    }
                    e.placement = self.placement_of(&e, &mo2);
                    self.messages.append(&mut e.open_lines);
                    self.messages.extend(e.error.take());
                    if e.pending() {
                        self.keep_closed(e);
                        if self.move_asides_frozen && freeze && !same {
                            self.freeze_session(&key);
                        }
                    } else {
                        self.set_badge(&e);
                    }
                }
                Err(why) => {
                    let failed = match self.mods.is_empty() {
                        true => CLOSED_NO_SCAN.into(),
                        false => why,
                    };
                    let closed = ClosedEdit {
                        failed: Some(failed),
                        ..Default::default()
                    };
                    self.closed.insert(key, closed);
                }
            }
            if budget.is_some_and(|b| start.elapsed() >= b) {
                break;
            }
        }
        let waiting = self.closed_loading();
        self.mo2_kept = waiting.then(|| {
            (
                edit_mod,
                self.target.clone(),
                self.texture_mode.clone(),
                mo2,
            )
        });
        true
    }

    #[cfg(feature = "test-hooks")]
    pub fn mo2_reads_for_test(&self) -> usize {
        self.mo2_reads.get()
    }

    /// Marks the drafts of `paths` as waiting to be read.
    #[cfg(feature = "test-hooks")]
    pub fn stale_drafts_for_test(&mut self, paths: &[&str]) {
        for p in paths {
            self.closed.entry(badge_key(p)).or_default().stale = true;
        }
    }

    /// Reads one waiting draft, as a frame whose time is used up does.
    #[cfg(feature = "test-hooks")]
    pub fn read_a_draft_for_test(&mut self) {
        self.load_closed(Some(Duration::ZERO), true);
    }

    /// Note KG: every closed edit as its draft is on disk now, before Review opens or an export writes.
    pub(crate) fn load_closed_now(&mut self, freeze: bool) {
        for c in self.closed.values_mut() {
            c.stale |= (c.session.as_ref()).is_none_or(|e| e.saved_meta() != c.draft);
        }
        self.load_closed(None, freeze);
    }

    /// The open session, then the closed ones by path. One whose draft is to be read again does not count.
    fn sessions(&self) -> impl Iterator<Item = &NifEdit> {
        let closed = self.closed.values().filter(|c| !c.stale);
        let closed = closed.filter_map(|c| c.session.as_ref());
        self.edit.iter().chain(closed)
    }

    fn sessions_mut(&mut self) -> impl Iterator<Item = &mut NifEdit> {
        let closed = self.closed.values_mut().filter(|c| !c.stale);
        let closed = closed.filter_map(|c| c.session.as_mut());
        self.edit.iter_mut().chain(closed)
    }

    fn session(&self, path: &str) -> Option<&NifEdit> {
        self.sessions()
            .find(|e| e.data_path.eq_ignore_ascii_case(path))
    }

    /// One drawn frame of the animation (v2 B3). Call once per frame the Meshes 3D view is drawn, before
    /// `ui::viewport3d::show`, so that frame's Render carries the new time. Keeps the clock in step with the
    /// session's tracks, advances it, and sends each animated shape's material (cbuffer only) when the time moved.
    pub fn tick_anim(&mut self, dt: f32) {
        // A shape animated last frame that no longer is (a removed controller, B7's clip switch) shows its file
        // material again: nothing else resends it, its static material did not change.
        // The pass runs only when the animated set changed since last frame (the ordered ids are compared first).
        let changed = |e: &NifEdit| !e.animated().eq(e.anim_last.iter().copied());
        if let Some(e) = self.edit.as_mut().filter(|e| changed(e)) {
            #[cfg(feature = "test-hooks")]
            ANIM_SCANS.with(|n| n.set(n.get() + 1));
            let now: Vec<ShapeId> = e.animated().collect();
            if e.anim_last.iter().any(|id| !now.contains(id)) {
                let gone: Vec<_> = e
                    .materials() // clones the parse (F22): only on the frame a shape leaves the set
                    .into_iter()
                    .filter(|(id, _)| e.anim_last.contains(id) && !now.contains(id))
                    .collect();
                for (id, m) in gone {
                    // false: no load sent yet; the next load carries the file material
                    self.v3.set_material(id, m);
                }
            }
            e.anim_last = now;
        }
        let in_game = self.edit.as_ref().is_some_and(|e| e.in_game.is_some());
        let shown = self.v3.draws_effects();
        let range = match self.edit.as_ref() {
            Some(e) if shown && !e.solo && e.has_particles() && !e.anim_invalid() => {
                Some(e.anim_range().unwrap_or(PARTICLES_RANGE))
            }
            Some(e) => e.anim_range(),
            None => None,
        };
        let Some(range) = range else {
            self.v3.clock = None;
            // C-P34 (b): a zero-length range (held values only) has no clock, but its values still show.
            let held = self
                .edit
                .as_ref()
                .is_some_and(|e| e.placed || (e.anim_end().is_some() && !e.anim_invalid()));
            if held && self.v3.nif_view && !in_game {
                self.show_anim_frame(0.0);
            }
            return;
        };
        let c = self.v3.clock.get_or_insert(Clock::new(range));
        if c.range != range {
            c.range = range;
            c.t = c.t.clamp(range.0, range.1);
        }
        // In game (simulated) shows static PGPatcher materials (F21): the clock pauses there.
        if !self.v3.nif_view || !self.view_source || in_game {
            c.playing = false;
            return;
        }
        self.v3.tick(dt);
        if let Some(c) = self.v3.clock {
            self.show_anim_frame(c.t);
        }
    }

    /// Sends each animated shape's material, and where the shapes are, at time `t`: once per new `t`. In the free chains
    /// nothing moves until the user plays them (Note KU): a mesh opens as it is stored.
    fn show_anim_frame(&mut self, t: f32) {
        let Some(e) = self.edit.as_mut() else {
            return;
        };
        if e.anim_shown == Some(t) {
            return;
        }
        // Playback is off for an invalid clip: what an earlier one moved goes back.
        let valid = !e.anim_invalid();
        let materials = if valid { e.frame_materials(t) } else { vec![] };
        for (id, m) in materials {
            // false: no load of this content sent yet (a reload); the next frame tries again.
            if !self.v3.set_material(id, m) {
                return;
            }
        }
        let clip = matches!(e.playing, Playing::Clip(_));
        let on = self.v3.clock.is_some_and(|c| c.playing || c.t > c.range.0);
        let places = match e.rig.as_ref().filter(|_| valid && (clip || on)) {
            Some(rig) => rig.places(&e.motion.pose(&rig.graph, t)),
            None => vec![],
        };
        let some = !places.is_empty();
        if (some || e.placed) && !self.v3.set_places(places) {
            return;
        }
        e.placed = some;
        e.anim_shown = Some(t);
    }

    #[cfg(feature = "test-hooks")]
    pub fn edit_push(&mut self, ops: Vec<Op>, merge: Option<String>) {
        let Some(e) = &mut self.edit else { return };
        let before = e.materials();
        e.push(ops, merge);
        self.edit_changed(before);
        self.finish_switch();
    }

    pub fn undo_edit(&mut self) -> bool {
        let Some(e) = &mut self.edit else {
            return false;
        };
        let before = e.materials();
        let done = e.undo();
        self.edit_changed(before);
        self.finish_switch();
        done
    }

    pub fn redo_edit(&mut self) -> bool {
        let Some(e) = &mut self.edit else {
            return false;
        };
        let before = e.materials();
        let done = e.redo();
        self.edit_changed(before);
        self.finish_switch();
        done
    }

    pub fn select_edit(&mut self, s: Selection) {
        let Some(e) = &mut self.edit else { return };
        let before = e.materials();
        e.selection = s;
        self.edit_changed(before);
    }

    /// Runs `f` on the session (Solo, Keep mine, Take source, Revert) and updates the preview.
    pub fn edit_with(&mut self, f: impl FnOnce(&mut NifEdit)) {
        let Some(e) = &mut self.edit else { return };
        let before = e.materials();
        f(e);
        self.edit_changed(before);
        self.finish_switch();
    }

    /// "Check that files exist": on, the slot warnings include missing files; off, they are dropped again.
    pub fn set_edit_check_exists(&mut self, on: bool) {
        let Some(e) = &mut self.edit else { return };
        e.check_exists = on;
        e.warnings = validate(&e.model, None);
        demote_source(&e.source_warnings, &mut e.warnings);
        if !on || self.store.is_none() {
            e.refresh_blocked(); // the warnings changed without a new `rev`, and `edit_checks` does not validate (GP8)
        }
        self.edit_checks();
    }

    /// The Browse list: scanned winning texture paths that contain every word of `filter` (at most `limit`).
    pub fn texture_paths(&self, filter: &str, limit: usize) -> Vec<String> {
        self.store
            .as_ref()
            .and_then(|s| s.texture_paths(filter, limit).ok())
            .unwrap_or_default()
    }

    /// The session's error, the missing-file check when it is on, the export block and the session's NIF badge.
    fn edit_checks(&mut self) {
        let settled = self.store_settled();
        let Some(e) = &mut self.edit else { return };
        self.messages.append(&mut e.open_lines);
        if let Some(err) = e.error.take() {
            self.error = Some(err);
        }
        let mut validated = false;
        if let (true, Some(store)) = (e.check_exists, &self.store) {
            // Note IX: the answers are the simulation's too (`Presence`); an error is missing here, as before.
            self.presence.sync(store, settled);
            let exists = |n: &str| self.presence.lookup(store, n).unwrap_or(false);
            e.warnings = validate(&e.model, Some(&exists));
            demote_source(&e.source_warnings, &mut e.warnings);
            validated = true;
        }
        // Note GP8: a change already checked in `reapply` is not checked again; what changes the block's inputs
        // without a new `rev` refreshes it itself (`after_export`, `set_edit_check_exists`, the folder change)
        if validated || e.blocked_rev != e.rev {
            e.refresh_blocked();
        } else {
            debug_assert_eq!(
                e.blocked,
                e.export_block(),
                "stale export block at rev {}",
                e.rev
            );
            debug_assert_eq!(
                *e.problems,
                super::worklist::problems(e),
                "stale worklist rows at rev {}",
                e.rev
            );
        }
        self.refresh_edit_badge();
    }

    fn refresh_edit_badge(&mut self) {
        if let Some(e) = self.edit.take() {
            self.set_badge(&e);
            self.edit = Some(e);
        }
    }

    /// `e`'s chip in the mesh list, from the session.
    fn set_badge(&mut self, e: &NifEdit) {
        if !e.has_badge() {
            return;
        }
        let badge = match e.doc.has_conflicts() || !e.pending() {
            true => DocBadge::of(&e.doc),
            false => Some(DocBadge::Pending),
        };
        match badge {
            Some(b) => self.doc_badges.insert(badge_key(&e.data_path), b),
            None => self.doc_badges.remove(&badge_key(&e.data_path)),
        };
    }

    /// The result line of the session of `path` after an export. The open one's preview follows too (a changed source
    /// re-applied the ops); `before`: its materials from before. A closed one with nothing left to export is done.
    fn after_export(
        &mut self,
        path: &str,
        before: Option<Vec<(ShapeId, MaterialState)>>,
        out: &ExportOutcome,
    ) {
        self.review_fact.take();
        let written = self.session(path).map(|e| e.export_path.clone());
        self.foreign_cache
            .get_mut()
            .retain(|p, _| Some(p) != written.as_ref());
        let Some(e) = self.sessions_mut().find(|e| e.data_path == path) else {
            return;
        };
        e.export_note = match out {
            ExportOutcome::Written { rerun_pgpatcher } => Some((
                match rerun_pgpatcher {
                    true => RERUN_PGPATCHER.into(),
                    false => "Exported.".into(),
                },
                false,
            )),
            ExportOutcome::Blocked(s) => Some((s.clone(), true)),
            ExportOutcome::Foreign { disk_sha256, .. } => Some((
                format!("Not exported: {}.", foreign_text(disk_sha256.is_some())),
                true,
            )),
        };
        // the re-run row follows `export_note`, which has no `rev` of its own (Note GP8)
        e.refresh_blocked();
        if let Some(before) = before {
            self.edit_changed(before);
            return;
        }
        let key = badge_key(path);
        if let Some(mut c) = self.closed.remove(&key) {
            if let Some(mut e) = c.session.take() {
                self.messages.append(&mut e.open_lines);
                self.set_badge(&e);
                if e.pending() {
                    c.draft = e.saved_meta();
                    c.session = Some(e);
                    self.closed.insert(key, c);
                }
            }
        }
    }

    /// The open edit, when Review lists it.
    fn reviewed_edit(&self) -> Option<&NifEdit> {
        // a session no save works for has its row too, with that reason, even when it equals the last export (E6-C)
        self.edit
            .as_ref()
            .filter(|e| e.switch_failed || e.pending())
    }

    /// Note IV2, KG: each NIF edit Review lists and its revision, the open one first.
    pub(crate) fn nif_edit_revs(&self) -> impl Iterator<Item = (&str, u64)> {
        let open = self.edit.as_ref().map(|e| e.data_path.as_str());
        let listed = move |e: &&NifEdit| {
            e.pending() || (e.switch_failed && open == Some(e.data_path.as_str()))
        };
        (self.sessions().filter(listed)).map(|e| (e.data_path.as_str(), e.rev))
    }

    /// Note IV: a hash over the revisions of the edits Review lists, `None` for none. A row names only the files, so a
    /// changed op leaves it equal.
    pub(crate) fn nif_edit_rev(&self) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let listed = self.nif_edit_revs().map(|(_, rev)| rev.hash(&mut h));
        (listed.count() > 0).then(|| h.finish())
    }

    /// Notes GD2, KG: one row per NIF with pending edits for the Review, the open one first, then the closed ones by
    /// path. Reads an export path's state from disk when the edit revision or the file's metadata change.
    pub fn nif_review_rows(&self) -> Vec<NifReviewRow> {
        self.nif_review_rows_with(None)
    }

    /// `nif_review_rows` as an export that carries `approvals` judges them (Note RD).
    pub(crate) fn nif_review_rows_with(&self, approvals: Option<&Approvals>) -> Vec<NifReviewRow> {
        let open = self.reviewed_edit().map(|e| self.review_row(e, approvals));
        let waits = match self.store_unsettled && !self.scanning() {
            true => CLOSED_UNSCANNED,
            false => CLOSED_WAITS,
        };
        let closed = self.closed.iter().filter_map(|(path, c)| {
            if let Some(e) = c.session.as_ref().filter(|_| !c.stale) {
                return e.pending().then(|| self.review_row(e, approvals));
            }
            let root = self.nif_export_root.as_deref();
            let name = root.and_then(Path::file_name);
            Some(NifReviewRow {
                path: path.clone(),
                mod_name: name.map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                blocked: Some(c.failed.as_deref().unwrap_or(waits).into()),
                ..Default::default()
            })
        });
        open.into_iter().chain(closed).collect()
    }

    fn review_row(&self, e: &NifEdit, approvals: Option<&Approvals>) -> NifReviewRow {
        let is_open = (self.edit.as_ref()).is_some_and(|o| std::ptr::eq(o, e));
        #[cfg(feature = "test-hooks")]
        ROW_BUILDS.with(|n| n.set(n.get() + 1));
        let refused = |o: &NifEdit| o.retarget_fail.is_some();
        let mut blocked = match !is_open && self.edit.as_ref().is_some_and(refused) {
            true => Some(CLOSED_FOLDER.into()),
            false => e.blocked.clone(),
        };
        let installed = match e.export_path.as_os_str().is_empty() {
            true => InstalledNif::default(),
            false => self.disk_state(e, is_open).unwrap_or_else(|why| {
                blocked.get_or_insert(why);
                InstalledNif::default()
            }),
        };
        let foreign = installed.foreign;
        // H23: a pass of the edit panel's context is running: the panel reads this instead of observing again.
        let pass = self.review_pass.as_ref().filter(|_| is_open);
        if let Some(generation) = pass.and_then(|p| p.now()) {
            *self.review_fact.borrow_mut() = Some(ReviewFact {
                generation,
                key: review_key(e),
                foreign: foreign.is_some(),
            });
        }
        let mut answer = None;
        let given = match approved_hash(approvals, &e.export_path) {
            Some(h) => Some((GuardChoice::Overwrite, h)),
            None => (self.nif_answers.get(&e.data_path.to_ascii_lowercase())).copied(),
        };
        if let (Some(f), Some((c, h))) = (foreign, given) {
            match h == f {
                true => answer = Some(c),
                false => {
                    blocked.get_or_insert(NIF_CHANGED_SINCE.into());
                }
            }
        }
        NifReviewRow {
            export_note: e
                .export_note
                .as_ref()
                .filter(|(_, failed)| *failed)
                .map(|(note, _)| note.clone())
                .or_else(|| e.needs_nif_repair().then(|| NIF_NOT_RECORDED.to_owned())),
            draft_removals: e.draft_removals().cloned().collect(),
            nif_matches: installed.matches_output,
            record: e.record_path.clone().unwrap_or_default(),
            record_move_aside: self.move_aside_shown.get(&e.data_path).cloned(),
            draft_backup: e.draft_backup.clone(),
            draft: e.draft_path.clone(),
            draft_unsaved: e.draft_unsaved(),
            kept_backup: e.kept_older.as_ref().map(|k| k.backup.clone()),
            path: e.data_path.clone(),
            mod_name: e
                .edit_mod
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            blocked,
            foreign,
            answer,
            compaction: e.compaction,
        }
    }

    /// H23 (Note IX): whether the open edit's review row has a foreign file, for the edit panel. The fact this pass's
    /// `nif_review_rows` published stands while the edit still hashes to its key; with no marker, another pass's
    /// fact, or a change in between, the row is read again.
    pub fn review_foreign(&self) -> bool {
        let Some(e) = self.reviewed_edit() else {
            return false; // the row is gone: nothing to read
        };
        let now = self.review_pass.as_ref().and_then(|p| p.now());
        let fact = match &*self.review_fact.borrow() {
            Some(f) if Some(f.generation) == now && f.key == review_key(e) => Some(f.foreign),
            _ => None,
        };
        fact.unwrap_or_else(|| self.review_row(e, None).foreign.is_some())
    }

    /// The edit panel's marker for the egui context it draws in (registered once).
    pub fn set_review_pass(&mut self, marker: Arc<PassMarker>) {
        self.review_pass = Some(marker);
    }

    pub fn has_review_pass(&self) -> bool {
        self.review_pass.is_some()
    }

    /// Cache ownership and byte equality from the same read of the installed NIF.
    /// A closed edit's file is looked at once per `CLOSED_LOOK`: there can be many, and they are asked for each frame.
    fn disk_state(&self, e: &NifEdit, is_open: bool) -> Result<InstalledNif, String> {
        #[cfg(feature = "test-hooks")]
        OBSERVATIONS.with(|n| n.set(n.get() + 1));
        // A digest read on the last drag tick expires at release even if the edit revision stays the same.
        let committed_rev = e.drag.is_none().then_some(e.rev);
        let mut cache = self.foreign_cache.borrow_mut();
        let seen = cache.get_mut(&e.export_path);
        let recent = seen.is_some_and(|c| {
            if committed_rev.is_some() && c.rev != committed_rev {
                return false;
            }
            if is_open || c.at.elapsed() >= CLOSED_LOOK + Duration::from_millis(e.rev % 1000) {
                c.at = Instant::now();
                return c.meta == file_meta(&e.export_path);
            }
            true
        });
        if !recent {
            let seen = SeenNif {
                meta: file_meta(&e.export_path),
                rev: committed_rev,
                at: Instant::now(),
                hash: installed_hash(&e.export_path),
            };
            cache.insert(e.export_path.clone(), seen);
        }
        let hash = cache[&e.export_path].hash.clone()?;
        Ok(classify_installed(
            hash,
            e.record_sha.as_deref(),
            e.partial.as_deref(),
            e.other_owner(),
            || *e.output_hash.get_or_init(|| Sha256::digest(&*e.out).into()),
        ))
    }

    #[cfg(feature = "test-hooks")]
    pub fn fail_record_write_after_nif_for_test(&mut self) {
        self.edit
            .as_mut()
            .expect("open edit")
            .fail_record_write_after_nif = true;
    }

    /// Note GD2: Review's answer for the file at `path`'s export path, given for the file with hash `sha256`. It
    /// counts only while the file still has that hash, and for one export.
    pub fn set_nif_answer(&mut self, path: &str, choice: GuardChoice, sha256: [u8; 32]) {
        self.nif_answers
            .insert(path.to_ascii_lowercase(), (choice, sha256));
    }

    /// Notes LY, RD: each NIF edit whose export path `approvals` name: its data path and the hash they allow it to
    /// replace. Never stored as an answer: it counts for the export that carries `approvals`, over an older answer
    /// given in Review.
    pub(crate) fn approved_nifs(&self, approvals: Option<&Approvals>) -> Vec<(String, [u8; 32])> {
        if approvals.is_none() {
            return vec![]; // asked each frame
        }
        self.sessions()
            .filter_map(|e| {
                let hash = approved_hash(approvals, &e.export_path)?;
                Some((e.data_path.clone(), hash))
            })
            .collect()
    }

    /// Note LY: the NIF exports refused since the last call, each an `ExportOutcome::Foreign` (its export path, the
    /// hash seen there and why), for the app's not-written list.
    pub fn take_nif_refused(&mut self) -> Vec<ExportOutcome> {
        std::mem::take(&mut self.nif_refused)
    }

    /// FS-C122 F4: the export paths of the NIFs written since the last call, whose rows leave the not-written list.
    pub fn take_nif_written(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.nif_written)
    }

    /// Note OS: the listed NIFs made during a run that have no row to show any more: the file is gone (or is
    /// Tessalith's now), or no edit would write it.
    pub fn take_nif_stale(&mut self) -> Vec<PathBuf> {
        let mut listed = std::mem::take(&mut self.nif_made_in_run);
        let mut stale = vec![]; // asked every frame: nothing is allocated while all rows hold
        listed.retain(|(data, path)| {
            let holds = (|| {
                let Some(e) = self.session(data) else {
                    // a closed edit whose draft is still to be read
                    let unread =
                        |c: &ClosedEdit| c.stale || c.session.is_none() && c.failed.is_none();
                    return self.closed.get(&badge_key(data)).is_some_and(unread);
                };
                let is_open = (self.edit.as_ref()).is_some_and(|o| std::ptr::eq(o, e));
                e.export_path == *path
                    && e.pending()
                    && self
                        .disk_state(e, is_open)
                        .map_or(true, |s| s.foreign.is_some())
            })();
            if !holds {
                stale.push(path.clone());
            }
            holds
        });
        self.nif_made_in_run = listed;
        stale
    }

    /// Note GH9 (Q2, Q4): why the 3D view's `Export this NIF` is off, which is its hover; None = on. The row is the
    /// same one Review lists, so its `blocked` text is the reason.
    pub fn quick_export_block(&self) -> Option<String> {
        if self.export_running {
            return Some("An export is running".into());
        }
        // ruling E6-J: a failed switch's reason comes before the missing folder (it says the edits are not saved)
        if let Some(why) = self
            .edit
            .as_ref()
            .filter(|e| e.switch_failed)
            .and_then(|e| e.retarget_error.clone())
        {
            return Some(why);
        }
        if self.export_hold.is_some() {
            return self.export_hold.clone();
        }
        if self.nif_export_root.is_none() {
            return Some(NO_EXPORT_FOLDER.into());
        }
        match self.reviewed_edit() {
            Some(e) => self.review_row(e, None).blocked,
            None => Some(NO_EDITS.into()),
        }
    }

    /// Ruling E6-N: while `Export this NIF` is on, why it matters now: the installed NIF is not the one the record
    /// names, and this export repairs that. None otherwise.
    pub fn quick_export_note(&self) -> Option<&'static str> {
        self.edit
            .as_ref()
            .is_some_and(NifEdit::needs_nif_repair)
            .then_some(NIF_NOT_RECORDED)
    }

    /// Final review Minor 2: the click on `Export this NIF` opens Review instead of writing, because the file at the
    /// export path is foreign and has no answer yet.
    pub fn quick_export_asks(&self) -> bool {
        self.reviewed_edit().is_some_and(|e| {
            let r = self.review_row(e, None);
            r.foreign.is_some() && r.answer.is_none()
        })
    }

    /// Every listed edit's record, read again.
    fn refresh_export_records(&mut self) {
        self.refresh_export_record();
        for e in self.closed.values_mut().filter_map(|c| c.session.as_mut()) {
            e.recheck_record(true);
        }
    }

    /// Refresh on a user action even when an unchanged timestamp keeps a cached error on the row.
    pub fn refresh_export_record(&mut self) {
        if let Some(e) = &mut self.edit {
            e.recheck_record(true);
            self.refresh_edit_badge();
        }
    }

    /// The click on `Export this NIF`. It checks nothing: `app.rs` asks the project first (Note PV).
    pub fn request_quick_export(&mut self) {
        self.quick_export_request = self.edit.as_ref().map(|e| e.data_path.clone());
    }

    /// Whether the click waits for the edit that is open now.
    pub(crate) fn quick_export_requested(&self) -> bool {
        let asked = self.quick_export_request.as_ref();
        asked.is_some_and(|path| self.edit.as_ref().is_some_and(|e| e.data_path == *path))
    }

    /// `quick_export_requested`, asked once per click.
    pub(crate) fn take_quick_export_request(&mut self) -> bool {
        let asked = self.quick_export_requested();
        self.quick_export_request = None;
        asked
    }

    /// Export the open NIF, or open Review if the installed file needs a hash-bound answer.
    pub fn quick_export(&mut self) {
        self.refresh_export_record();
        if self.quick_export_block().is_some() {
            return;
        }
        if self.quick_export_asks() {
            self.open_review_request = true;
            return;
        }
        let Some(path) = self.edit.as_ref().map(|e| e.data_path.clone()) else {
            return;
        };
        let keep_snapshot = self.move_asides_frozen;
        if !keep_snapshot {
            self.move_asides_frozen = true;
            self.move_aside_shown.clear();
            self.freeze_session(&path);
        }
        let result = self.write_reviewed_nif_edits(None, None, Some(&[path]), keep_snapshot);
        self.quick_export_result = Some(result);
    }

    /// Note GD29: drops every Review answer, so each foreign row asks again. Review calls it when it closes and when
    /// the project changes (FC5); the edit's close and a folder change call it too.
    pub fn clear_nif_answers(&mut self) {
        self.drop_nif_answers();
        self.move_aside_shown.clear();
        self.move_asides_frozen = false;
    }

    /// The answers alone: an open Review keeps the backup names it shows.
    pub fn drop_nif_answers(&mut self) {
        self.nif_answers.clear();
    }

    /// Note GD2: the block diff for the Review row's Diff…: the file on disk against what the
    /// export writes. None unless `path`'s row has a foreign file. Reads the disk: call it on a click, not per frame.
    pub fn nif_diff(&self, path: &str) -> Option<Vec<String>> {
        let row = self
            .nif_review_rows()
            .into_iter()
            .find(|r| r.path.eq_ignore_ascii_case(path))?;
        row.foreign?;
        let e = self.session(path)?;
        let on_disk = std::fs::read(&e.export_path).ok()?;
        Some(
            nif::write::block_diff(&on_disk, &e.out).unwrap_or_else(|err| {
                vec![format!("The file on disk does not read as a NIF: {err}")]
            }),
        )
    }

    /// Note GD18: opens the edit panel's Diff view of `path` (Review's Diff…, FC5, and the panel's own Diff… call
    /// this). The lines are read here, once; None (no foreign file) closes the view.
    pub fn show_nif_diff(&mut self, path: &str) {
        if self.nif_diff(path).is_some() && !self.open_nif(path) {
            return; // the panel shows the open NIF's: `error` says why this one did not open
        }
        self.nif_diff_view = self.nif_diff(path).map(|l| (path.to_string(), l));
    }

    /// Note GD2: writes every Review row that is not blocked and, when Tessalith did not write its file, is answered
    /// Overwrite for the bytes on disk now (read again here). The answers are used up. Ok(written) when nothing was
    /// skipped, else Err listing each skipped NIF and why. Each write is a line in Messages, with its placement.
    #[cfg(feature = "test-hooks")]
    pub fn export_nif_edits(&mut self) -> Result<usize, String> {
        self.export_reviewed_nif_edits(None, None)
    }

    /// The part of `reload` that reads the drafts and the export folder again.
    #[cfg(feature = "test-hooks")]
    pub fn refresh_docs_for_test(&mut self) {
        self.refresh_doc_badges();
    }

    /// What Overwrite on the not-written list runs, for the file at `path` with the hash `sha256`.
    #[cfg(feature = "test-hooks")]
    pub fn export_approved_for_test(
        &mut self,
        path: &Path,
        sha256: [u8; 32],
    ) -> Result<usize, String> {
        let key = engine::publish::path_key(path);
        let approvals = Approvals::from([(key, (path.to_path_buf(), hex::encode(sha256)))]);
        self.export_reviewed_nif_edits(None, Some(&approvals))
    }

    /// Review opens: every edit as it is on disk now, and the backup names its export will use.
    pub fn freeze_move_asides(&mut self) {
        self.load_closed_now(false); // every name is worked out below
                                     // One that waits for a scan gets its names once it is read, so it is read as a new one.
        for c in self.closed.values_mut().filter(|c| c.stale) {
            c.session = None;
        }
        self.refresh_export_records();
        self.move_asides_frozen = true;
        self.move_aside_shown.clear();
        let paths: Vec<String> = self.sessions().map(|e| e.data_path.clone()).collect();
        for path in paths {
            self.freeze_session(&path);
        }
    }

    /// The backup names of the edit of `path`.
    fn freeze_session(&mut self, path: &str) {
        let mut shown = None;
        let Some(e) = self.sessions_mut().find(|e| e.data_path == path) else {
            return;
        };
        if let Some(path) = e.record_path.as_deref().filter(|_| e.record_needs_backup) {
            match record_move_aside(path) {
                Ok(to) => shown = Some(to),
                Err(why) => e.record_err = Some(why),
            }
        }
        match e.needed_draft_backup() {
            Ok(path) => e.draft_backup = path,
            Err(why) => e.record_err = Some(why),
        }
        e.refresh_blocked();
        match shown {
            Some(to) => self.move_aside_shown.insert(path.to_owned(), to),
            None => self.move_aside_shown.remove(path),
        };
    }

    /// Writes what Review approved (`approved`). `approvals`: the overwrite approvals this one export
    /// carries (Note RD).
    pub(crate) fn export_reviewed_nif_edits(
        &mut self,
        approved: Option<&ReviewedNif>,
        approvals: Option<&Approvals>,
    ) -> Result<usize, String> {
        let keep_snapshot = self.move_asides_frozen && approved.is_none();
        if self.move_asides_frozen {
            self.load_closed_now(false);
            self.refresh_export_records();
        } else {
            self.freeze_move_asides();
        }
        // An overwrite from the not-written list writes the NIFs it names, and no other.
        let named: Option<Vec<String>> = (approved.is_none() && approvals.is_some()).then(|| {
            let named = self.approved_nifs(approvals).into_iter();
            named.map(|(path, _)| path).collect()
        });
        self.write_reviewed_nif_edits(approved, approvals, named.as_deref(), keep_snapshot)
    }

    /// Ruling E6-S3: why the edit `e` is not exported whatever its row says: a record that cannot be read, or (with no
    /// ops, after edits) an installed NIF with no record.
    fn refusal(&self, e: &NifEdit) -> Option<String> {
        if let Some(why) = &e.record_err {
            return Some(why.clone());
        }
        if self.move_aside_shown.contains_key(&e.data_path) && !e.record_needs_backup {
            return Some(e.record_changed_since_review());
        }
        let unrecorded = e.doc.ops.is_empty()
            && e.doc.export.sha256.is_none()
            && e.record_owner.is_none()
            && !e.export_path.as_os_str().is_empty();
        if !unrecorded {
            return None;
        }
        match edit_doc::fingerprint(&e.export_path) {
            Err(why) => Some(why),
            Ok(Some(hash)) if Some(&hash) != e.partial.as_ref() => {
                Some(NIF_INSTALLED_UNRECORDED.into())
            }
            _ => None,
        }
    }

    /// `only`: the data paths to write; None: every listed one.
    fn write_reviewed_nif_edits(
        &mut self,
        approved: Option<&ReviewedNif>,
        approvals: Option<&Approvals>,
        only: Option<&[String]>,
        keep_snapshot: bool,
    ) -> Result<usize, String> {
        self.foreign_cache.take(); // check again at write time
        self.review_fact.take();
        let wanted =
            |path: &str| only.is_none_or(|o| o.iter().any(|p| p.eq_ignore_ascii_case(path)));
        // ruling E6-S3: what the Export read then is said before the rows are filtered on pending edits. Nothing is
        // written for it.
        let refused: Vec<(String, String)> = self
            .sessions()
            .filter(|e| wanted(&e.data_path))
            .filter_map(|e| Some((e.data_path.clone(), self.refusal(e)?)))
            .collect();
        let is_refused = |path: &str| refused.iter().any(|(p, _)| p == path);
        let mut rows = self.nif_review_rows_with(approvals);
        rows.retain(|r| wanted(&r.path));
        // Used up, but for the rows this export leaves alone.
        let (mut answers, left): (HashMap<_, _>, HashMap<_, _>) =
            (self.nif_answers.drain()).partition(|(path, _)| wanted(path));
        self.nif_answers = left;
        for (path, hash) in self.approved_nifs(approvals) {
            answers.insert(path.to_ascii_lowercase(), (GuardChoice::Overwrite, hash));
        }
        let (mut written, mut skipped, mut rerun) = (0, vec![], false);
        for (path, why) in &refused {
            skipped.push(format!("{path}: {why}"));
        }
        // Note IV2: an approved edit that has no row any more would be passed over in silence by the loop below. One
        // still as approved has nothing left to write (its file was put back on disk).
        for (nif, rev) in approved.iter().flat_map(|a| &a.nifs) {
            let as_approved = self.session(nif).is_some_and(|e| e.rev == *rev);
            if !is_refused(nif) && !as_approved && rows.iter().all(|r| r.path != *nif) {
                skipped.push(format!("{nif}: {NIF_GONE_SINCE}"));
            }
        }
        let guard = self.export_guard.clone();
        for r in rows {
            if is_refused(&r.path) {
                continue; // said above
            }
            // The hash an Overwrite answer was given for, also when its file is gone now (FS-C79).
            let overwrite = answers
                .get(&r.path.to_ascii_lowercase())
                .filter(|(c, _)| *c == GuardChoice::Overwrite)
                .map(|(_, h)| *h);
            // FS-C122 F3: a file changed since its Overwrite answer is listed again with the hash seen now, as a
            // refusal at the write is, so the list can approve what is there.
            if let (Some(f), Some(h)) = (r.foreign, overwrite) {
                if f != h {
                    if let Some(path) = self.session(&r.path).map(|e| e.export_path.clone()) {
                        self.nif_refused.push(ExportOutcome::Foreign {
                            path,
                            disk_sha256: Some(hex::encode(f)),
                            reason: engine::publish::NotWrittenReason::ChangedSinceApproved,
                        });
                    }
                }
            }
            let why = match (&r.blocked, r.foreign, r.answer) {
                (Some(b), _, _) => Some(b.clone()),
                (None, Some(_), None) => Some(NIF_UNANSWERED.to_string()),
                (None, Some(_), Some(GuardChoice::KeepTheirs)) => Some(NIF_KEPT.to_string()),
                _ => None,
            };
            if let Some(why) = why {
                // Note OS: no file at the press, one there now, no answer for it and no other block: listed too.
                if let (None, Some(f), None, Some(a)) = (&r.blocked, r.foreign, r.answer, approved)
                {
                    let path = self.session(&r.path).map(|e| e.export_path.clone());
                    if let Some(path) = path.filter(|p| a.absent.contains(p)) {
                        // kept until `take_nif_stale`, so a row listed again keeps being watched
                        self.nif_made_in_run.retain(|(data, _)| *data != r.path);
                        self.nif_made_in_run.push((r.path.clone(), path.clone()));
                        self.nif_refused.push(ExportOutcome::Foreign {
                            path,
                            disk_sha256: Some(hex::encode(f)),
                            reason: engine::publish::NotWrittenReason::ChangedDuringExport,
                        });
                    }
                }
                skipped.push(format!("{}: {why}", r.path));
                continue;
            }
            let is_open = (self.edit.as_ref()).is_some_and(|e| e.data_path == r.path);
            let mut backups = std::mem::take(&mut self.move_aside_shown);
            let done = (self.sessions_mut().find(|e| e.data_path == r.path)).map(|e| {
                let before = is_open.then(|| e.materials());
                let out = e.write_out(overwrite, approved, &mut backups, guard.as_ref());
                (before, out, e.placement.clone(), e.export_path.clone())
            });
            self.move_aside_shown = backups;
            let Some((before, out, placement, export_path)) = done else {
                continue;
            };
            self.after_export(&r.path, before, &out);
            // The open edit's worklist says it too; a closed one has no other place.
            rerun |= !is_open
                && matches!(
                    out,
                    ExportOutcome::Written {
                        rerun_pgpatcher: true
                    }
                );
            match out {
                ExportOutcome::Written { .. } => {
                    written += 1;
                    self.nif_written.push(export_path);
                    self.messages
                        .push(format!("Exported {} to {}.", r.path, r.mod_name));
                    if let Some(p) = placement.filter(|p| *p != Placement::Ok) {
                        self.messages.push(p.text(&r.mod_name));
                    }
                }
                ExportOutcome::Blocked(why) => {
                    // The NIF was published and only its record failed: it is written, so its not-written row goes.
                    let published = self.session(&r.path).is_some_and(|e| {
                        let now = edit_doc::fingerprint(&export_path).ok().flatten();
                        e.partial.is_some() && e.partial == now
                    });
                    if published {
                        self.nif_written.push(export_path);
                    }
                    skipped.push(format!("{}: {why}", r.path));
                }
                // Note LY: the file is listed as not written too, and the list's Overwrite approves its hash
                refused @ ExportOutcome::Foreign { .. } => {
                    let seen = matches!(
                        &refused,
                        ExportOutcome::Foreign {
                            disk_sha256: Some(_),
                            ..
                        }
                    );
                    skipped.push(format!("{}: {}", r.path, foreign_text(seen)));
                    self.nif_refused.push(refused);
                }
            }
        }
        if rerun {
            self.messages.push(RERUN_PGPATCHER.into());
        }
        if !keep_snapshot {
            self.move_asides_frozen = false;
            self.move_aside_shown.clear();
        }
        self.finish_switch();
        match skipped.is_empty() {
            true => Ok(written),
            false => Err(format!("NIF edits skipped: {}", skipped.join("; "))),
        }
    }

    /// Note GD1: the open edit's worklist rows; the same `Arc` until they change (an empty one without an edit).
    pub fn nif_problems(&self) -> Arc<Vec<NifProblem>> {
        match &self.edit {
            Some(e) => e.problems.clone(),
            None => self.no_problems.clone(),
        }
    }

    /// A worklist row's fix (Note GD1): opens the NIF at `path` when another one (or none) is open, then asks the edit
    /// panel for `tab` and, when it draws it, focus on `field`; selects the shape of the row's `target`.
    pub fn show_nif_tab(
        &mut self,
        path: &str,
        tab: NifTab,
        field: Option<Field>,
        target: Option<&Target>,
    ) {
        if self.open_nif(path) {
            self.nif_tab = Some((tab, field));
            let shape = |e: &NifEdit| target.and_then(|t| e.shape_to_show(t));
            if let Some(b) = self.edit.as_ref().and_then(shape) {
                self.select_edit(Selection::Shape(b));
            }
        }
    }

    /// Opens the edit of the NIF at `path` unless it is open. False: it did not open, and `error` says why.
    fn open_nif(&mut self, path: &str) -> bool {
        let is_open = |m: &Self| {
            let e = m.edit.as_ref();
            e.is_some_and(|e| e.data_path.eq_ignore_ascii_case(path))
        };
        if is_open(self) {
            return true;
        }
        let row = self
            .winners
            .iter()
            .map(|(n, _)| n)
            .find(|n| n.path.eq_ignore_ascii_case(path))
            .map(|n| n.copy_id);
        let Some(id) = row else {
            self.error = Some(format!("{path} is not in the scanned meshes."));
            return false;
        };
        // Note GQ4: select_nif refuses then, and open_edit would open whatever is still selected
        if !self.store_settled() {
            self.error = Some(format!(
                "{path} opens once the Meshes scan finishes: wait for it, or scan again."
            ));
            return false;
        }
        self.select_nif(id);
        if self.selected_nif != Some(id) {
            return false; // the open session could not end (ruling E6-C): `error` says why
        }
        self.open_edit();
        is_open(self)
    }

    /// Whether the scan holds a copy of the NIF `key` that an edit could apply to.
    fn scan_holds(&self, key: &str) -> bool {
        match (&self.store, self.store_settled()) {
            (Some(store), true) => {
                let folder = self.edit_mod().unwrap_or_default();
                let copies = store.copies_of_path(key).unwrap_or_default();
                pick_source(&copies, &folder, key).is_some()
            }
            // An unfinished scan left the store's mods disabled: the rows on hand are from before it.
            _ => self.winners.iter().any(|(n, _)| n.path == key),
        }
    }

    /// Note KG: with no project open, the plain autosaves of the meshes the scan holds. Another instance's stay out.
    fn autosaves(&self) -> Vec<EditDoc> {
        let (Some(_), Some(dir)) = (&self.store, self.store_path.as_deref()) else {
            return vec![];
        };
        let dir = dir.with_file_name("nif-edits");
        // `<SHA-256>.toml`; a kept autosave has its draft's id before the ending.
        let plain = |p: &PathBuf| {
            p.extension().is_some_and(|x| x == "toml")
                && p.file_stem().is_some_and(|s| s.len() == 64)
        };
        let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
        files
            .filter(|f| f.file_type().is_ok_and(|t| t.is_file()))
            .map(|f| f.path())
            .filter(plain)
            .filter_map(|p| edit_doc::load(&p).ok().flatten())
            .filter(|d| self.scan_holds(&badge_key(&d.source.data_path)))
            .collect()
    }

    /// The chosen folder's export state, with each draft (the project's, or with none the autosaves) supplying the
    /// current ops (`read_badges`, for tests).
    #[cfg(feature = "test-hooks")]
    pub fn pending_docs(&self) -> HashMap<String, DocBadge> {
        self.read_badges().0
    }

    /// The export folder's state per NIF, and the data paths of the project's drafts that do not read.
    fn read_badges(&self) -> (HashMap<String, DocBadge>, Vec<String>) {
        let docs = super::export::pending_docs;
        let mut records: HashMap<_, _> = self
            .nif_export_root
            .iter()
            .flat_map(|r| docs(r, ".sdc"))
            .map(|r| (badge_key(&r.source.data_path), r))
            .collect();
        let mut badges = HashMap::new();
        let (drafts, bad) = match &self.project_root {
            Some(p) => super::export::read_docs(p, "_sdc"),
            None => (self.autosaves(), vec![]),
        };
        for draft in drafts {
            let key = badge_key(&draft.source.data_path);
            if let Some(badge) = disk_badge(Some(draft), records.remove(&key)) {
                badges.insert(key, badge);
            }
        }
        for (key, record) in records {
            if let Some(badge) = DocBadge::of(&record) {
                badges.insert(key, badge);
            }
        }
        (badges, bad)
    }

    /// `doc_badges` from disk; after a scan, or a change of instance.
    pub(super) fn refresh_doc_badges(&mut self) {
        let bad;
        (self.doc_badges, bad) = self.read_badges();
        self.refresh_edit_badge();
        self.sync_closed(bad);
    }

    /// The session's placement line: from the store's copies and mod rows, and the modlist to tell a mod that is not
    /// scanned yet from one that is not enabled.
    pub(super) fn refresh_placement(&mut self) {
        let mo2 = self.mo2_look();
        let placement = (self.edit.as_ref()).and_then(|e| self.placement_of(e, &mo2));
        if let Some(e) = &mut self.edit {
            e.placement = placement;
        }
    }

    /// The MO2 instance that is scanned; read once for many NIFs.
    fn mo2_look(&self) -> Mo2Look {
        #[cfg(feature = "test-hooks")]
        self.mo2_reads.set(self.mo2_reads.get() + 1);
        let instance = match &self.target {
            Some(ScanTarget::Mo2 { root, profile }) => {
                Some(Instance::load(root, Some(profile)).ok())
            }
            _ => None,
        };
        Mo2Look {
            instance,
            listed: Default::default(),
        }
    }

    fn placement_of(&self, e: &NifEdit, mo2: &Mo2Look) -> Option<Placement> {
        let inst = mo2.instance.as_ref()?;
        if e.edit_mod.as_os_str().is_empty() {
            return None;
        }
        let Some(inst) = inst else {
            return Some(Placement::Unread);
        };
        // Only a folder directly in the instance's `mods` is an MO2 mod (Note CI29); its folder name is the mod name.
        let name = match (e.edit_mod.parent(), e.edit_mod.file_name()) {
            (Some(parent), Some(name)) if same_dir(parent, &inst.mods) => {
                name.to_string_lossy().into_owned()
            }
            _ => return Some(Placement::NotInMo2),
        };
        let p = placement(&e.copies, &self.mods, &name);
        if p != Placement::NotEnabled {
            return Some(p);
        }
        // Every NIF of one export goes to the one mod.
        let listed = mo2.listed.get_or_init(|| {
            modscan::mo2::loose_origins(inst)
                .ok()
                .is_some_and(|(on, missing)| {
                    on.iter().any(|o| o.name.eq_ignore_ascii_case(&name))
                        || missing.iter().any(|n| n.eq_ignore_ascii_case(&name))
                })
        });
        Some(match listed {
            true => Placement::NotScanned,
            false => p,
        })
    }

    /// The app sets the Textures export folder each frame (Note CI29). A change re-reads the chips and is a light
    /// switch for an open session: it keeps its draft and takes the new folder's record (`NifEdit::set_record_root`),
    /// writes nothing, and drops the Review answers given for the old folder's files. A folder that cannot be taken
    /// (its record does not load, or it holds the source copy) blocks the session's export with the reason and is
    /// not taken. The selected shape is kept.
    pub fn set_nif_export_root(&mut self, root: Option<PathBuf>) {
        // Note GD19: the session's lines (an autosave moved aside by a save) reach Messages on the next frame
        if let Some(e) = &mut self.edit {
            self.messages.append(&mut e.open_lines);
        }
        if self.nif_export_root == root {
            // Another open project may have replaced the record since the last frame.
            if self.edit.as_mut().is_some_and(|e| e.recheck_record(false)) {
                self.refresh_edit_badge();
            }
            // Note GD12: back to the folder the session never left: its record is current again
            if let Some(e) = self
                .edit
                .as_mut()
                .filter(|e| e.retarget_error.is_some() && !e.switch_failed)
            {
                e.retarget_error = None;
                e.retarget_fail = None;
                e.refresh_blocked();
            }
            return;
        }
        if let Some(e) = self.edit.as_mut() {
            // Note GD20: a failure is tried again only when the root or its record's length or time changed (a
            // stat per frame, never a read)
            let key = root.as_deref().map(|r| {
                let p = edit_doc::doc_path(r, &e.data_path).unwrap_or_default();
                let meta = std::fs::metadata(&p)
                    .ok()
                    .map(|m| (m.len(), m.modified().ok()));
                (r.to_path_buf(), p, meta)
            });
            if key.is_some() && e.retarget_fail == key {
                return;
            }
            match e.set_record_root(root.as_deref()) {
                Ok(()) => {
                    e.retarget_fail = None;
                    if !e.switch_failed {
                        e.retarget_error = None;
                    }
                    e.refresh_blocked();
                }
                Err(why) => {
                    e.retarget_fail = key;
                    if !e.switch_failed && e.retarget_error.as_ref() != Some(&why) {
                        e.retarget_error = Some(why);
                        e.refresh_blocked();
                    }
                    return;
                }
            }
        }
        self.nif_export_root = root;
        self.clear_nif_answers(); // Note GD29: they were given for the old folder's files
        self.closed.clear(); // they hold the old folder's records
        self.refresh_doc_badges();
        self.refresh_unreadable();
        self.refresh_placement();
        if self.edit.is_some() {
            self.edit_checks();
        }
    }
    /// The preview after a change (R10): each changed shape's material goes to the loaded content; a texture path
    /// the content's map lacks (and the store has), or a material the viewport refuses, reloads the same view with
    /// the map extended.
    pub(super) fn edit_changed(&mut self, before: Vec<(ShapeId, MaterialState)>) {
        // It sends static materials: the next tick_anim resends the animated ones.
        if let Some(e) = &mut self.edit {
            e.anim_shown = None;
        }
        self.edit_checks();
        self.refresh_in_game();
        let (Some(e), Some(store)) = (&self.edit, &self.store) else {
            return;
        };
        if e.le_mesh {
            return;
        }
        // A failed show_edit_preview left a plain copy on screen: the session is current, and the next switch
        // rebuilds the preview from it.
        let Some(Content::Parsed { nif, textures, .. }) = self.v3.content() else {
            return;
        };
        let (head_part, textures, retry) = (nif.head_part, textures.clone(), e.lookup_failed);
        let mut next = e.preview_nif();
        next.head_part = head_part;
        let pairs: Vec<(&ParsedShape, Option<&MaterialState>)> = next
            .shapes
            .iter()
            .enumerate()
            .map(|(i, s)| (s, row_of(&before, i, s.id, |r| r.0).map(|(_, m)| m)))
            .collect();
        // The store is asked only for shapes whose shader type or slot paths changed (the only inputs of
        // `texture_sources`): a drag tick on a float field changes a material but names no new texture.
        let named: Vec<&ParsedShape> = pairs
            .iter()
            .filter(|(s, old)| retry || old.is_none_or(|m| !same_lookup(m, &s.material)))
            .map(|(s, _)| *s)
            .collect();
        let fresh = if named.is_empty() {
            HashMap::new()
        } else {
            match texture_sources(store, &slot_paths(named)) {
                Ok(f) => f,
                Err(err) => {
                    self.error = Some(db_err(err));
                    if let Some(e) = &mut self.edit {
                        e.lookup_failed = true;
                    }
                    return;
                }
            }
        };
        if let Some(e) = &mut self.edit {
            e.lookup_failed = false;
        }
        let mut reload = fresh.keys().any(|k| !textures.contains_key(k))
            || pairs.iter().any(|(s, old)| {
                old.is_some_and(|m| crate::model::viewport3d::profile_changed(m, &s.material))
            });
        if !reload {
            // The render thread keeps these edits and re-applies them on a reload it starts itself.
            for (s, old) in &pairs {
                if *old != Some(&s.material) && !self.v3.set_material(s.id, s.material.clone()) {
                    reload = true;
                    break;
                }
            }
        }
        if reload {
            let mut map = (*textures).clone();
            for (k, v) in fresh {
                map.entry(k).or_insert(v);
            }
            let c = Content::Parsed {
                key: next_key(),
                nif: Arc::new(next),
                textures: Arc::new(map),
            };
            self.v3.set_content(Some(c), true);
            self.v3.read_profiles(self.store_path.as_deref(), &[]);
        }
    }
}
