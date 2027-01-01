//! Review (layout v2 B2, C2, C5; rulings R1–R4): the pre-export gate as a bottom-panel tab, not a modal. It holds
//! only what the user answered; blockers and undecided textures are read live from the model.
use super::code_text::counted;
use super::history::{normalized_records, put_record, record_for, recorded_keys};
use super::meshes::export::GuardChoice;
use super::slot_paths::{answers_due, LOOKING};
use super::{
    bottom::BottomTab, cm_json, cs_pbr_export, cs_skin_json, hair_json, pbr_export, xpmf_json,
    AppModel, Continue, ExportPress, ItemStatus,
};
use engine::also::Phase;
use engine::api::{CancelToken, PreviewVerdict};
use engine::inventory::{OutputState, PlannedOutput};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long `review_json_shared` reuses its read of the JSON files. Tests expire it with `expire_review_json` instead of
/// sleeping past it.
pub const REVIEW_JSON_TTL: Duration = Duration::from_secs(1);

/// E3 (rulings 3c-24, 3c-28): the whole project's keyed terms, held while a scope is set: the export file count, the
/// export blocker count, the undecided count and the counted Problems rows (see `AppModel::whole_terms`).
#[derive(Debug, Clone, Copy)]
pub(super) struct WholeTerms {
    files: usize,
    blocks: usize,
    undecided: usize,
    problem_rows: usize,
    questions: usize,
}

/// E3 (ruling 3c-28): the whole project's filesystem-derived display terms while a scope is set, in one drawing cache:
/// re-read once per `REVIEW_JSON_TTL` and whenever the view key moves. The write decision never reads it.
pub(super) struct WholeDisk {
    key: super::ViewKey,
    at: Instant,
    /// Why `sdc.toml` cannot be saved (`None`: writable), read whatever the scope: a tick runs on a whole-project
    /// export.
    toml_unwritable: Option<String>,
}

/// E3 (ruling 3c-28): what the header's Export button shows this frame, computed once (`AppModel::header_answer`):
/// whether a click writes at once, the file count its label names, and whether it draws the accent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeaderAnswer {
    pub now: bool,
    pub files: usize,
    pub accent: bool,
}

/// Note FB1: the gate's reason, and the Blockers row's text, while no export folder is chosen.
pub const NO_EXPORT_FOLDER: &str = "No export folder chosen";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Review {
    /// Without a Meshes model, each opening record keeps the first backup name its row supplies.
    pub(crate) nif_backup_names: Option<BTreeMap<PathBuf, Option<PathBuf>>>,
    pub options_open: bool,
    /// Open Options when an Also blocker appears, while allowing the user to close it afterward.
    pub(crate) also_blocked: bool,
    /// Note CN (Review Focus 5, P9): with a tick on, why `sdc.toml` cannot be saved; taken when Review opens and
    /// again on its Export, never per frame. `None`: writable (or no tick).
    pub toml_unwritable: Option<String>,
    /// Note LY: the overwrite this Review was opened for. Review's Export moves it into its click (`Continue::Review`);
    /// closing Review drops it, and so do opening it again for any other reason and another Export click.
    pub(crate) intent: Option<super::ExportIntent>,
    /// Note NW8: the rows Export was last drawn enabled over.
    pub(crate) presented: Option<super::RowsRev>,
    /// Note NW8: `presented` as it was before the frame the primary button went down on Export, until its release.
    pub(crate) pressed: Option<super::RowsRev>,
}

/// Note NW8: the gate's reason while a plan runs.
pub const REVIEW_PLANNING: &str = "Planning…";
/// Note RJ7: the gate's reason for a folder with no texture and no JSON to write.
pub const REVIEW_NOTHING: &str = "Nothing to export";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonKind {
    PgPatcher,
    CsPbr,
    ComplexMaterial,
    /// Note GI: an XPMF profile (`SKSE/Plugins/XPMF/tessalith_<set>.json`).
    Xpmf,
    /// A CS Advanced skin material (`<diffuse>.csskin.json`).
    CsSkin,
    /// Note PP: a hair normal's JSON for PGPatcher (`<normal>.json`).
    Hair,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskState {
    New,
    Ours,
    Edited,
    Unreadable,
    /// FS-C50: the entry is a link (a symbolic link or junction, live or dangling), which `publish` never replaces:
    /// nothing is written or replaced there, whatever its target holds.
    Link,
}

/// One JSON file the export would write, and what is on disk there now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonLine {
    pub kind: JsonKind,
    pub path: PathBuf,
    pub state: DiskState,
    /// The file is `Edited` and the export's approval names exactly the bytes on disk, so the export replaces it.
    pub approved: bool,
}

/// What is at `path` against the hash recorded for Tessalith's last write there.
pub fn disk_state(path: &Path, recorded: Option<&str>) -> DiskState {
    look_at(path, recorded, false).0
}

/// The state Review shows for a JSON row (FS-C50): `Link` when `link` (the entry itself, `engine::publish::link_at`,
/// asked by the caller), else `disk_state`. The link check comes first, so a dangling link is never `New`.
pub fn row_state(path: &Path, recorded: Option<&str>, link: bool) -> DiskState {
    look_at(path, recorded, link).0
}

/// `row_state` with the hash of the bytes it judged, from the same read: an approval names them (Note PX). `Err`: why they
/// could not be read.
pub(super) fn look_at(
    path: &Path,
    recorded: Option<&str>,
    link: bool,
) -> (DiskState, Result<Option<String>, String>) {
    if link {
        return (DiskState::Link, Ok(None));
    }
    match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (DiskState::New, Ok(None)),
        Err(e) => (DiskState::Unreadable, Err(e.to_string())),
        Ok(b) => {
            let sha = engine::publish::sha256_hex(&b);
            let state = match recorded == Some(sha.as_str()) {
                true => DiskState::Ours,
                false => DiskState::Edited,
            };
            (state, Ok(Some(sha)))
        }
    }
}

/// Whether the export replaces an `Edited` file: its approval names the bytes on disk now (the finishers' own test).
fn approved_edit(approvals: &super::json_finish::Approvals, path: &Path, state: DiskState) -> bool {
    state == DiskState::Edited
        && super::json_finish::approved_for(approvals, path)
            .is_some_and(|h| disk_state(path, Some(h)) == DiskState::Ours)
}

/// `engine::publish::link_at`: whether the entry at `path` is a link; an entry that cannot be asked is not one here.
pub(super) fn is_link(path: &Path) -> bool {
    matches!(engine::publish::link_at(path), Ok(true))
}

/// FS-C63: Review's copy of a finisher's `record_run`: `changes` (the delta `table_changes` gives the finisher) applied
/// by `RecordPreview::record`, the same appliers `record_changes` uses. Returns whether a record save runs: the run
/// changed a record (`changed`), or the delta changes the document's text.
fn preview_record(
    r: &mut crate::sets_doc::RecordPreview,
    changes: &crate::sets_doc::SideChanges,
    changed: bool,
) -> bool {
    if changes.is_empty() {
        return changed;
    }
    r.record(changes) || changed
}

/// E3 (ruling 3c-28): how many times the write-now rule has been evaluated (a frame of the header evaluates it once).
#[cfg(feature = "test-hooks")]
pub fn rule_reads(m: &AppModel) -> u64 {
    m.rule_reads.get()
}

/// E3 (ruling 3c-36): how many times the header's whole-project drawing cache was read from disk (`WholeDisk`).
#[cfg(feature = "test-hooks")]
pub fn whole_disk_reads(m: &AppModel) -> u64 {
    m.whole_disk_reads.get()
}

/// E7: hovers of the files Review's footer lists besides the outputs.
pub const HOVER_SDC_TOML: &str = "Your texture settings. Export saves them first.";
pub const HOVER_PROJECT_TOML: &str =
    "Sets and export choices. Export saves them first, and records the hash of each JSON it writes.";
pub const HOVER_GENERATED: &str =
    "Tessalith's record of the JSON files it wrote, so the next export does not ask about them.";
pub const HOVER_MANIFEST: &str =
    "Tessalith's record of what it wrote. The next export reads it to skip files that did not change.";
pub const HOVER_COPY: &str = "A vanilla file a set borrows, copied so PGPatcher finds it.";
pub const HOVER_NIF: &str = "The NIF with your edits.";
pub const HOVER_NIF_RECORD: &str = "Tessalith's record of this NIF edit.";
pub const NIF_DRAFT_HOVER: &str = "Your NIF edit's draft. Export saves it first.";
pub const NIF_BACKUP_HOVER: &str = "The older autosaved NIF edits are kept here.";
const NIF_LEGACY_HOVER: &str =
    "Tessalith removes this file after saving its edits in the project draft.";
pub const NIF_MOVE_ASIDE_HOVER: &str = "Edits not yet exported that were saved in this folder. They are kept under this name, not overwritten.";
pub const HOVER_ALSO_FOLDER: &str = "Every file in this folder is written or checked again.";
/// Ruling 3c-50: the sentence a run-dependent entry's hover adds after its own (proposed to the owner).
pub const HOVER_MARKED: &str = "It changes only if this export's new files change it.";

/// FS-C52: what Review says after the path of a JSON file that is a link.
pub const LINK_TEXT: &str = "is a link; Tessalith never replaces it";
/// FS-C58, FS-C71: what Review and the drawer say after the path of a linked `_sdc/generated.json`, which is never read
/// either (FS-C56).
pub const SIDECAR_LINK_TEXT: &str = "is a link; Tessalith neither reads nor replaces it";

/// Which writer can act on this path after Review. Display text is independent of this permission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteKind {
    Nif,
    Other,
}

/// E7: one file (or, with an Also tick, one folder) the export changes besides its outputs, and what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewWrite {
    pub kind: WriteKind,
    pub path: PathBuf,
    pub hover: &'static str,
    /// Ruling 3c-50: whether the file changes is decided by what this run writes, so it may stay as it is.
    pub marked: bool,
}

/// E7: one DDS or JSON file the export writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub path: PathBuf,
    /// Whether the write still depends on the run or on a pending currency check.
    pub marked: bool,
}

/// E7: every path the export touches. `outputs` are the DDS and JSON files; `also_updated` the rest, in the order
/// the footer names them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReviewWrites {
    pub outputs: Vec<Output>,
    pub current: Vec<PathBuf>,
    pub kept: Vec<PathBuf>,
    pub protected: Vec<PathBuf>,
    /// FS-C58, FS-C65: the record files the last read saw as links (`_sdc/generated.json`), listed after `protected`
    /// with `SIDECAR_LINK_TEXT`: Tessalith never replaces them, so they are never among the files it updates.
    pub links: Vec<PathBuf>,
    /// The DDS files among `outputs`, and those of them that are certain to be written (not `marked`; Note JY8).
    pub dds_writes: usize,
    pub known_writes: usize,
    pub also_updated: Vec<ReviewWrite>,
    /// Ruling 3c-49: the footer's text for each entry of `also_updated`, built with the list, so a frame formats none.
    pub labels: Vec<AlsoLabel>,
    /// The whole "Also updated:" line, for the accessible name and hover of a line cut in the middle.
    pub whole: String,
}

/// Note FI5: what a path under the export folder reads as while no folder is chosen (the fallback is never shown).
pub const NOT_CHOSEN_ROOT: &str = "‹export folder›";

/// E7: how the footer draws one entry of the "Also updated:" line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AlsoLabel {
    /// The file's name (a folder adds ", all its files": `n` is unknown before the engine plans it, JF1), followed by a
    /// comma unless it is the last entry.
    pub text: String,
    /// The path as shown: under `‹export folder›` while no folder is chosen.
    pub shown: String,
    /// The accessible name: "{name} ({shown})".
    pub name: String,
    /// The hover's text: what the file is, and for a marked entry `HOVER_MARKED` after it (ruling 3c-50).
    pub hover: String,
}

/// What a Review Export press approved of the NIF edit, carried to the write after the texture run.
#[derive(Debug, Clone, Default)]
pub(crate) struct ReviewedNif {
    /// Every file the write may touch.
    pub(crate) paths: Vec<PathBuf>,
    /// Notes IV2, KG: each NIF it writes: its data path, and its edit's revision at the press. The write refuses one
    /// changed since.
    pub(crate) nifs: Vec<(String, u64)>,
    /// Note RD: the overwrite approvals the press carried; they answer for this one export.
    pub(crate) approvals: Option<super::Approvals>,
    /// Note OS: those of `paths` with no file at the press.
    pub(crate) absent: Vec<PathBuf>,
}

impl ReviewWrites {
    pub(crate) fn nif_paths(&self) -> Vec<PathBuf> {
        self.also_updated
            .iter()
            .filter(|w| w.kind == WriteKind::Nif)
            .map(|w| w.path.clone())
            .collect()
    }

    /// The Also folder entries of `also_updated`: their files exist only after the engine plans them (JF1), so a
    /// changed path under one counts as listed.
    pub fn also_folders(&self) -> Vec<PathBuf> {
        self.also_updated
            .iter()
            .filter(|w| w.hover == HOVER_ALSO_FOLDER)
            .map(|w| w.path.clone())
            .collect()
    }
}

/// What `AppModel::review_writes` reads besides the disk (see `writes_key`), as revisions and small values the model
/// already holds (ruling 3c-49): a lookup builds one over borrows and compares it with the cached one, so a hit clones
/// and allocates nothing.
#[derive(PartialEq)]
pub(super) struct WritesKey<'a> {
    currency: u64,
    items: u64,
    inputs: u64,
    /// `sdc-project.toml`'s revision: the sets, the hash records, the export folder and the Also location.
    doc: u64,
    /// `sdc.toml`'s revision: the decisions and the Also ticks.
    project: u64,
    target: engine::config::Target,
    scan: super::cs_pbr::Stamp,
    scan_db: Option<Cow<'a, Path>>,
    known: u64,
    target_mod: u64,
    scope: u64,
    /// The opened folder (the project name of the Also folders and the fallback export folder).
    root: Option<Cow<'a, Path>>,
    /// `gui.toml`'s export folder, used with no project document.
    settings_export: Option<Cow<'a, Path>>,
    project_unsaved: bool,
    doc_dirty: bool,
    /// FS-C58: a read under the lock can see a link without moving `doc` (the empty map it leaves may be unchanged).
    side_link: bool,
    reencode_all: bool,
    nif_rows: u64,
    /// Ruling 3c-51 (c): the Tree Anim evidence the PGPatcher JSON's auto flags read (as the JSON editor's key).
    evidence: u64,
}

impl WritesKey<'_> {
    fn into_owned(self) -> WritesKey<'static> {
        let own = |p: Option<Cow<'_, Path>>| p.map(|p| Cow::Owned(p.into_owned()));
        WritesKey {
            scan_db: own(self.scan_db),
            root: own(self.root),
            settings_export: own(self.settings_export),
            ..self
        }
    }
}

pub(super) struct WritesCache {
    key: WritesKey<'static>,
    at: Instant,
    value: Arc<ReviewWrites>,
}

/// The exports `review_json_shared` prepared, kept beside its lines so `review_writes` reads the texts they would write
/// without preparing them again (ruling 3c-46).
pub(super) struct Prepared {
    pgp: Option<pbr_export::PendingJson>,
    cs: Option<cs_pbr_export::PendingCs>,
    cm: Option<cm_json::PendingCm>,
    xpmf: Option<xpmf_json::PendingXpmf>,
    skin: Option<cs_skin_json::PendingCsSkin>,
    hair: Option<hair_json::PendingHair>,
}

impl Prepared {
    fn read(m: &AppModel) -> Self {
        Prepared {
            pgp: pbr_export::prepare(m),
            cs: cs_pbr_export::prepare(m),
            cm: cm_json::prepare(m),
            xpmf: xpmf_json::prepare(m),
            skin: cs_skin_json::prepare(m),
            hair: hair_json::prepare(m, false),
        }
    }

    /// Whether the export writes one of these files.
    fn any(&self) -> bool {
        (self.pgp.as_ref()).is_some_and(|p| !p.entries.is_empty())
            || self.cs.as_ref().is_some_and(|p| !p.files.is_empty())
            || self.cm.as_ref().is_some_and(|p| !p.files.is_empty())
            || (self.xpmf.as_ref()).is_some_and(|p| p.folders().any(|f| !f.files.is_empty()))
            || self.skin.as_ref().is_some_and(|p| !p.files.is_empty())
            || self.hair.as_ref().is_some_and(|p| !p.expected().is_empty())
    }
}

/// `review_json_shared`'s cache: its view key and the Tree Anim evidence's revision (ruling 3c-51 (c), as the JSON editor's
/// key) and the project revision its approvals were made for, when it was read, its lines and what it prepared.
pub(super) type JsonCache = (
    super::ViewKey,
    (u64, u64),
    Instant,
    Arc<Vec<JsonLine>>,
    Arc<Prepared>,
);

/// Ruling 3c-46: the NIF export writes this row (and saves its record): not blocked, and, when the file at its export
/// path is not Tessalith's, answered Overwrite.
// shortcut: this is `MeshesModel::export_reviewed_nif_edits`' own test, its three skip arms over the same row fields; it is a match
// inside that loop in a NIF-team file, with nothing callable. Upgrade to calling it when nif_edit exposes one.
fn nif_row_written(r: &super::meshes::NifReviewRow) -> bool {
    !matches!(
        (&r.blocked, r.foreign, r.answer),
        (Some(_), _, _) | (None, Some(_), None) | (None, Some(_), Some(GuardChoice::KeepTheirs))
    )
}

/// What Review's button says its Export leaves out: " (skip 2 undecided, 1 NIF edit)", or nothing.
fn skip_text(undecided: usize, nifs: usize) -> String {
    let mut skip = vec![];
    if undecided > 0 {
        skip.push(format!("{undecided} undecided"));
    }
    if nifs > 0 {
        skip.push(nif_edits(nifs));
    }
    match skip.is_empty() {
        true => String::new(),
        false => format!(" (skip {})", skip.join(", ")),
    }
}

/// Review lists and counts this row as one its Export writes (Note RH1): `nif_row_written`, or one whose question is
/// still open, as Export waits for the answer.
pub(crate) fn nif_row_due(r: &super::meshes::NifReviewRow) -> bool {
    nif_row_written(r) || (r.blocked.is_none() && r.answer.is_none())
}

/// What Review shows and its Export writes of a row (Note QG2): all of one that is written or asked about, and of one
/// that is left out its path and reason, with the question and its answer while it has them.
fn shown_and_written(r: &super::meshes::NifReviewRow) -> super::meshes::NifReviewRow {
    if nif_row_due(r) {
        return r.clone();
    }
    let asked = r.blocked.is_none();
    super::meshes::NifReviewRow {
        path: r.path.clone(),
        blocked: r.blocked.clone(),
        foreign: r.foreign.filter(|_| asked),
        answer: r.answer.filter(|_| asked),
        ..Default::default()
    }
}

/// Ruling 3c-50: a write whose bytes this run decides can change the file at `path` only when the file is absent or
/// Tessalith's (its recorded hash is `last`). `may_replace` lets a file edited outside Tessalith be replaced only by
/// the same bytes, and keeps one it cannot read; the hash records may still change, so they are listed either way.
pub(super) fn may_change(path: &Path, last: Option<&str>) -> bool {
    matches!(disk_state(path, last), DiskState::New | DiskState::Ours)
}

/// Ruling 3c-55: the files this run may produce, which every decision of `build_review_writes` reads: the outputs of
/// the run's jobs, every file under a listed Also folder, and each borrower copy the run may write, added in
/// `copy_files`' order so an earlier copy is an input to every later copy and to every finisher.
#[derive(Default)]
struct Produced {
    keys: std::collections::HashSet<PathBuf>,
    unresolved_names: std::collections::HashSet<std::ffi::OsString>,
    folders: Vec<(PathBuf, bool)>,
    directories: std::cell::RefCell<std::collections::HashMap<PathBuf, (PathBuf, bool)>>,
    file_links: std::cell::RefCell<std::collections::HashMap<PathBuf, bool>>,
}

impl Produced {
    // Keep the lexical directory on failure. The flag distinguishes it from a resolved directory.
    fn directory_key(&self, dir: &Path) -> (PathBuf, bool) {
        self.directories
            .borrow_mut()
            .entry(dir.to_path_buf())
            .or_insert_with(|| {
                let resolved = super::target_mod::resolve_review_directory(dir);
                let key = engine::publish::path_key(resolved.as_deref().unwrap_or(dir));
                (PathBuf::from(key), resolved.is_some())
            })
            .clone()
    }

    fn file_key(&self, p: &Path) -> (PathBuf, bool) {
        match (p.parent(), p.file_name()) {
            (Some(parent), Some(name)) => {
                let (dir, resolved) = self.directory_key(parent);
                (dir.join(name.to_string_lossy().to_lowercase()), resolved)
            }
            _ => self.directory_key(p),
        }
    }

    fn has(&self, p: &Path) -> bool {
        let (key, resolved) = self.file_key(p);
        if self.keys.contains(&key)
            || self
                .folders
                .iter()
                .any(|(folder, known)| !resolved || !known || key.starts_with(folder))
        {
            return true;
        }
        // An unknown parent may alias another output's parent, but the file names must still match.
        if resolved {
            key.file_name()
                .is_some_and(|n| self.unresolved_names.contains(n))
        } else {
            self.keys.iter().any(|k| k.file_name() == key.file_name())
        }
    }

    fn may_read_output(&self, path: &Path) -> bool {
        if self.has(path) {
            return true;
        }
        // A file link may read any job or copy, even one with a different basename that is still missing.
        if self.keys.is_empty() && self.folders.is_empty() {
            return false;
        }
        let mut links = self.file_links.borrow_mut();
        *links
            .entry(path.to_owned())
            .or_insert_with(|| path.is_symlink())
    }

    fn add(&mut self, p: &Path) {
        let (key, resolved) = self.file_key(p);
        if !resolved {
            self.unresolved_names
                .extend(key.file_name().map(ToOwned::to_owned));
        }
        self.keys.insert(key);
    }
}

/// Rulings 3c-58/61: one fingerprint per owner path for this build.
type SourceReads = std::collections::HashMap<PathBuf, CopyFingerprint>;

#[derive(Clone, Copy, PartialEq, Eq)]
struct CopyFingerprint {
    len: usize,
    sha: [u8; 32],
}

impl CopyFingerprint {
    fn read(path: &Path) -> std::io::Result<Self> {
        use sha2::{Digest, Sha256};
        let bytes = std::fs::read(path)?;
        Ok(Self {
            len: bytes.len(),
            sha: Sha256::digest(&bytes).into(),
        })
    }
}

/// Test hook: `AppModel::review_writes_probe` is on while this lives.
#[cfg(feature = "test-hooks")]
struct WritesProbe<'a>(&'a std::cell::Cell<bool>);

#[cfg(feature = "test-hooks")]
impl<'a> WritesProbe<'a> {
    fn on(c: &'a std::cell::Cell<bool>) -> Self {
        c.set(true);
        WritesProbe(c)
    }
}

#[cfg(feature = "test-hooks")]
impl Drop for WritesProbe<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

/// E7 (ruling 3c-49): the footer's text for each entry, built with the list. `unchosen`: the fallback export folder
/// while none is chosen, whose paths read under `‹export folder›` (Note FI5).
fn also_labels(also: &[ReviewWrite], unchosen: Option<&Path>) -> Vec<AlsoLabel> {
    let n = also.len();
    also.iter()
        .enumerate()
        .map(|(i, w)| {
            let file = w.path.file_name().map_or_else(
                || w.path.display().to_string(),
                |f| f.to_string_lossy().into_owned(),
            );
            let label = if w.hover == HOVER_ALSO_FOLDER {
                format!("{file}, all its files")
            } else {
                file
            };
            let shown = match unchosen.and_then(|r| w.path.strip_prefix(r).ok()) {
                Some(rel) => format!("{NOT_CHOSEN_ROOT}\\{}", rel.display()),
                None => w.path.display().to_string(),
            };
            AlsoLabel {
                name: format!("{label} ({shown})"),
                text: if i + 1 < n {
                    format!("{label},")
                } else {
                    label
                },
                shown,
                hover: if w.marked {
                    format!("{} {HOVER_MARKED}", w.hover)
                } else {
                    w.hover.to_string()
                },
            }
        })
        .collect()
}

/// Which of the NIF rows an export would write or waits for, by why a row is blocked.
#[derive(Debug, Default)]
pub(super) struct NifDue {
    /// One is written.
    written: bool,
    /// One is not blocked: written, or its file on disk was kept or is still asked about.
    open: bool,
    /// One waits for an export folder.
    no_folder: bool,
    /// Why one can't be read yet (Note KG).
    unread: Option<&'static str>,
}

impl NifDue {
    fn of(rows: &[super::meshes::NifReviewRow]) -> Self {
        use super::meshes::nif_edit::{CLOSED_UNSCANNED, CLOSED_WAITS};
        let any = |why: Option<&str>| rows.iter().any(|r| r.blocked.as_deref() == why);
        NifDue {
            written: rows.iter().any(nif_row_written),
            open: any(None),
            no_folder: any(Some(NO_EXPORT_FOLDER)),
            unread: [CLOSED_UNSCANNED, CLOSED_WAITS]
                .into_iter()
                .find(|why| any(Some(why))),
        }
    }
}

fn nif_edits(n: usize) -> String {
    counted(n, "NIF edit", "NIF edits")
}

#[derive(Default)]
pub(super) struct Currency {
    pub(super) workers: BTreeSet<u64>,
    pub(super) revision: u64,
    pub(super) pending: Option<CancelToken>,
    pub(super) verdicts: Option<crate::worker::CurrencyVerdicts>,
    /// The current Review opening already replanned for a preview membership change.
    pub(super) reconciled: bool,
    due: bool,
}

impl AppModel {
    pub(super) fn invalidate_currency(&mut self) {
        // The JSON lines carry the approvals the currency check dropped with it.
        self.review_json_cache.take();
        if let Some(token) = self.currency.pending.take() {
            token.cancel();
        }
        self.currency.revision += 1;
        self.currency.verdicts = None;
        self.currency.due = self.review.is_some() && self.root.is_some();
    }

    pub(super) fn request_currency(&mut self) {
        if !self.currency.due || self.review.is_none() || self.full_plan_pending() {
            return;
        }
        self.expand_scope_hosts();
        self.currency.due = false;
        // Note PV: the engine refuses the export's request while a choice is open.
        if self.plan_failed || self.export_hold().is_some() {
            return;
        }
        if let (Some(session), Some(req)) = (self.session.clone(), self.export_request()) {
            let token = CancelToken::default();
            self.currency.pending = Some(token.clone());
            self.currency.workers.insert(self.currency.revision);
            crate::worker::spawn_currency(
                self.tx.clone(),
                session,
                req,
                token,
                self.generation,
                self.currency.revision,
            );
        }
    }

    pub fn set_reencode_all(&mut self, on: bool) {
        if self.reencode_all != on {
            self.reencode_all = on;
            self.reencode_touched = true;
            self.invalidate_currency();
            self.request_currency();
        }
    }

    /// Open Review (its answers are kept when it is already open) and show its tab.
    pub fn open_review(&mut self) {
        self.look_at_profiles();
        self.open_review_with(None);
    }

    /// Review with its Also options open. They are there for the whole project only.
    pub(crate) fn show_also_options(&mut self) {
        self.set_scope(None);
        self.open_review();
        if let Some(review) = &mut self.review {
            review.options_open = true;
        }
    }

    /// The caller has already asked for the readers (TR3). Review holds `intent` (Note LY) and
    /// previews what its approvals do. While it waits here, a NIF row it approves reads as answered (`take_nif_review`),
    /// so Review's gate does not ask it again.
    pub(crate) fn open_review_with(&mut self, intent: Option<super::ExportIntent>) {
        let unwritable = self.also_toml_unwritable();
        if self.review.is_none() {
            self.currency.reconciled = false;
        }
        let review = self.review.get_or_insert_with(Review::default);
        review.toml_unwritable = unwritable;
        review.intent = intent;
        self.show_tab(BottomTab::Review);
        self.invalidate_currency();
        self.request_currency();
        // E7: the list Review opens with reads the disk as it is now, not a second-old answer.
        self.review_writes_cache.take();
        // The cached lines were made under the earlier intent's approvals.
        self.review_json_cache.take();
        // A command shows no Review. In it this would read the hair records while the currency worker does, which a build
        // without test-hooks never does.
        #[cfg(feature = "test-hooks")]
        if self.export_mode.is_none() {
            self.capture_opening_writes();
        }
    }

    /// Model-only opens capture here too. The app completes its opening frame after freezing the NIF rows.
    #[cfg(feature = "test-hooks")]
    pub(crate) fn capture_opening_writes(&self) {
        *self.review_writes_open.borrow_mut() = Some(self.review_writes());
    }

    /// Tests: the list of files Review showed when it opened (E7), kept after Review's Export takes `review`.
    #[cfg(feature = "test-hooks")]
    pub fn review_writes_at_open(&self) -> ReviewWrites {
        self.review_writes_open
            .borrow()
            .as_deref()
            .cloned()
            .unwrap_or_default()
    }

    /// Tests: how many times `review_writes` built its list (a cache hit builds nothing).
    #[cfg(feature = "test-hooks")]
    pub fn review_writes_builds(&self) -> u64 {
        self.review_writes_builds.get()
    }

    /// Tests: end `review_json_shared`'s cache and the header's drawing cache now, as `REVIEW_JSON_TTL` passing would.
    #[cfg(feature = "test-hooks")]
    pub fn expire_review_json(&self) {
        self.review_json_cache.take();
        self.whole_disk.take();
        self.review_writes_cache.take();
    }

    /// Tests (ruling 3c-49): how many file-system queries `review_writes` made, building its list or checking its key:
    /// every `output_root()` call made while it runs (`view_key()` makes one), the copies' reads, and its reads of the
    /// PGPatcher JSON and `sdc-project.toml`.
    #[cfg(feature = "test-hooks")]
    pub fn review_writes_fs_queries(&self) -> u64 {
        self.review_writes_fs.get()
    }

    /// Tests (ruling 3c-58): how many times `review_writes` read a borrowed copy's source.
    #[cfg(feature = "test-hooks")]
    pub fn review_writes_source_reads(&self) -> u64 {
        self.review_writes_src_reads.get()
    }

    /// Counts one file-system query of `review_writes` (test hook).
    fn writes_fs_query(&self) {
        #[cfg(feature = "test-hooks")]
        self.review_writes_fs.set(self.review_writes_fs.get() + 1);
    }

    /// E7: every file the export touches (the DDS and JSON outputs, and the files saved and recorded around them),
    /// for Review's footer. Cached like `review_json_shared`: the `Arc` is rebuilt when the key moves or `REVIEW_JSON_TTL`
    /// passes (disk state). Ruling 3c-49: a hit compares revisions and small values in place, so a frame whose key is
    /// unchanged asks the disk nothing, hashes nothing and builds no path.
    pub fn review_writes(&self) -> Arc<ReviewWrites> {
        // Test hook: `output_root()` counts its calls while this runs, the lookup included.
        #[cfg(feature = "test-hooks")]
        let _probe = WritesProbe::on(&self.review_writes_probe);
        if let Some(c) = &*self.review_writes_cache.borrow() {
            if c.at.elapsed() < REVIEW_JSON_TTL && self.writes_key() == c.key {
                return c.value.clone();
            }
        }
        #[cfg(feature = "test-hooks")]
        self.review_writes_builds
            .set(self.review_writes_builds.get() + 1);
        let key = self.writes_key().into_owned();
        let value = Arc::new(self.build_review_writes(&self.review_json_parts().1));
        *self.review_writes_cache.borrow_mut() = Some(WritesCache {
            key,
            at: Instant::now(),
            value: value.clone(),
        });
        value
    }

    /// The scope `view_key` carries: the whole-project header reads with the scope off, in caches of its own.
    pub(super) fn view_scope_rev(&self) -> u64 {
        if self.whole_view.get() {
            u64::MAX
        } else {
            self.scope_rev
        }
    }

    /// Everything `build_review_writes` reads besides the disk, over borrows (`into_owned` for the cache).
    /// `output_root()` follows from these: the Also ticks are `sdc.toml` text (`project`), the Also location and the
    /// export folder `sdc-project.toml` text (`doc`), the folder names the opened folder (`root`) and, with no
    /// document, `gui.toml`'s folder.
    fn writes_key(&self) -> WritesKey<'_> {
        WritesKey {
            currency: self.currency.revision,
            items: self.items_rev,
            inputs: self.inputs_rev,
            doc: self
                .sets_doc
                .as_ref()
                .map_or(0, crate::sets_doc::SetsDoc::rev),
            project: self
                .project
                .as_ref()
                .map_or(0, crate::project::ProjectDoc::rev),
            target: self.target,
            scan: self.scan_stamp,
            scan_db: self.scan_db.as_deref().map(Cow::Borrowed),
            known: self.known_rev,
            target_mod: self.target_mod_rev,
            scope: self.view_scope_rev(),
            root: self.root.as_deref().map(Cow::Borrowed),
            settings_export: self.settings.export_folder.as_deref().map(Cow::Borrowed),
            project_unsaved: self.project.as_ref().is_some_and(|p| p.needs_save()),
            doc_dirty: self.sets_doc.as_ref().is_some_and(|s| s.is_dirty()),
            side_link: self
                .sets_doc
                .as_ref()
                .is_some_and(crate::sets_doc::SetsDoc::sidecar_is_link),
            reencode_all: self.reencode_all,
            nif_rows: self.nif_rows_rev,
            evidence: self.evidence_rev,
        }
    }

    /// Ruling 3c-50: a write decided only from what exists before the run (the documents, a destination and its recorded
    /// hash, an answer, a file outside this run's outputs read now) is decided by the writer's own function on those
    /// inputs, and listed exactly. A write whose decision depends on what the run produces (a DDS it may write, the rows
    /// a JSON's text is built from) is listed and marked, with the record files its hash goes to; nothing stands in for
    /// the run's bytes. The finishers run in `finish_export`'s order (copies, the PGPatcher JSON, CS PBR, complex
    /// material, XPMF, CS skin, hair), each exact one against Review's copy of the hash records.
    fn build_review_writes(&self, prep: &Prepared) -> ReviewWrites {
        use super::history::renamed_twin;
        use super::json_finish::{self, plan_guarded, Guarded};
        // FS-C17: the JSON finishers run under the approvals the DDS preview shows (`export_request`).
        let approvals = self.review_approvals();
        let written_items = || {
            self.primary_items()
                .filter_map(|i| i.job.as_ref().map(|j| (i, j)))
        };
        let also_folders = self.derived_folders();
        // A row for every job in the run, whatever its state (the engine reports each one). A dependency outside these
        // is decided now.
        let run_keys: std::collections::HashSet<String> = self
            .items
            .iter()
            .filter(|i| self.item_in_run(i) && !i.job_key.is_empty())
            .map(|i| i.job_key.to_ascii_lowercase())
            .collect();
        let touched = |key: &str| run_keys.contains(&key.to_ascii_lowercase());
        // Ruling 3c-55: the files this run may produce; the copies add theirs below, in the writer's order.
        let mut produced = self.produced(&also_folders);
        let doc = self.sets_doc.as_ref();
        let mut preview = doc.map(crate::sets_doc::SetsDoc::record_preview);
        // A record save (`save_record`) runs: some exact finisher recorded a hash.
        let mut saves = false;
        // Some finisher whose write the run decides may record a hash (ruling 3c-50).
        let mut run_records = false;
        // (path, marked): the JSON files and copies the export may change.
        let mut json: Vec<(PathBuf, bool)> = vec![];
        let mut copies = std::collections::BTreeMap::new();
        let mut run_copy_destination = false;
        if let Some(p) = &prep.pgp {
            // `finish_json`: `copy_files` first, against the copy record, normalized as there (FS-C60).
            let dsts = p.copies.iter().map(|(_, dst, ..)| dst.as_path());
            let old = doc
                .map(|d| normalized_records(&d.copy_shas()))
                .unwrap_or_default();
            // As in `copy_files`: the manifest's word is a claim, never a record to save.
            let claims = self.copy_records(old.clone(), dsts);
            let mut shas = old.clone();
            // FS-C63: the copies decided before the run that `copy_files` writes or adopts (its `done`).
            let mut settled: Vec<PathBuf> = vec![];
            let mut sources = SourceReads::new();
            for (src, dst, owner_key, _) in &p.copies {
                // The writer checks ownership after jobs and earlier copies have written this destination.
                // FS-C52: a link at the destination is asked before the produced shortcut.
                let link = is_link(dst);
                match pbr_export::copy_route(produced.has(dst), link) {
                    pbr_export::CopyRoute::Refused => continue,
                    pbr_export::CopyRoute::Produced => {
                        run_copy_destination = true;
                        run_records = true;
                        copies.insert(dst.clone(), true);
                        produced.add(dst);
                        continue;
                    }
                    pbr_export::CopyRoute::Asked => {}
                }
                let by_run =
                    (!owner_key.is_empty() && touched(owner_key)) || produced.may_read_output(src);
                if by_run {
                    // The owner's DDS comes from this run (its job, or an earlier copy): whether it is copied, and
                    // its bytes, are the run's.
                    // FS-C51: the writer's claim (`copy_claim`); a link is never replaced, so it only may adopt.
                    let claim = pbr_export::copy_claim(
                        json_finish::approved_for(&approvals, dst),
                        record_for(&claims, dst),
                    );
                    self.writes_fs_query();
                    let state = if link {
                        DiskState::Edited
                    } else {
                        disk_state(dst, claim)
                    };
                    match state {
                        DiskState::Unreadable => continue,
                        DiskState::New | DiskState::Ours => {
                            copies.insert(dst.clone(), true);
                        }
                        // The writer can adopt a readable copy with identical bytes.
                        DiskState::Edited | DiskState::Link => {}
                    }
                    run_records = true;
                    produced.add(dst);
                    continue;
                }
                // No row of this run can name the owner, so `dep_ok` with none is the writer's answer.
                if !owner_key.is_empty()
                    && pbr_export::dep_ok(p, &[], owner_key, src, None).is_err()
                {
                    continue;
                }
                let claim = pbr_export::copy_claim(
                    json_finish::approved_for(&approvals, dst),
                    record_for(&claims, dst),
                )
                .map(str::to_owned);
                let Some((sha, changes)) =
                    self.copy_exact(src, dst, claim.as_deref(), &mut sources)
                else {
                    continue;
                };
                put_record(&mut shas, dst, sha);
                settled.push(dst.clone());
                if changes {
                    copies.insert(dst.clone(), false);
                }
                produced.add(dst);
            }
            if let (Some(r), Some(d)) = (preview.as_mut(), doc) {
                let touched = recorded_keys(&shas, &settled);
                let changes = d.table_changes(crate::sets_doc::HashTable::Copy, &shas, &touched);
                saves |= preview_record(r, &changes, shas != old);
            }
            // Then `pbr_export::finish` and `record_json_sha`. Its text is built from this run's rows when an entry
            // depends on a job of the run, or on a file the run may produce (`dep_ok` reads it on disk).
            let run_dep = p.entries.iter().any(|(_, deps, _)| {
                deps.iter().any(|d| {
                    touched(&d.job_key)
                        || (p.leaves_sets_out
                            && (produced.may_read_output(&d.output)
                                || d.slot_file
                                    .as_ref()
                                    .is_some_and(|f| produced.may_read_output(f))))
                })
            });
            let approved = json_finish::approved_for(&approvals, &p.path);
            // FS-C45: `publish` asks the entry itself and never replaces a link, whatever its target holds.
            self.writes_fs_query();
            let link = matches!(engine::publish::link_at(&p.path), Ok(true));
            if run_dep {
                // Publish refuses a link before it hashes, so a link forecasts no record write (FS-C99).
                run_records |= !link;
                let last = self.pgp_record(&p.path);
                // A file edited outside Tessalith changes only under the export's approval of its bytes, which alone
                // decides, as in `finish_json` (FS-C35; otherwise only the same bytes are written over it, which can
                // still rename its old spelling). A link is not changed.
                let changes = !link
                    && match disk_state(&p.path, approved.or(last.as_deref())) {
                        DiskState::New | DiskState::Ours => true,
                        DiskState::Edited => renamed_twin(&p.path).is_some(),
                        DiskState::Unreadable | DiskState::Link => false,
                    };
                if changes {
                    json.push((p.path.clone(), true));
                }
            } else if let Ok((text, _)) = pbr_export::json_text(
                p,
                &pbr_export::entries_ok(p, &pbr_export::Ran::new(&[]), &|f| f.is_file()),
                &mut vec![],
                None,
            ) {
                if self.pgp_writes(p, &text, approved, link) {
                    self.writes_fs_query();
                    // `finish` gives an old spelling that is the same file the new name (C14).
                    let renamed = renamed_twin(&p.path).is_some();
                    if renamed || std::fs::read(&p.path).map_or(true, |b| b != text.as_bytes()) {
                        json.push((p.path.clone(), false));
                    }
                    // `record_json_sha`'s delta, which always ends in a record save.
                    if let (Some(r), Some(d)) = (preview.as_mut(), doc) {
                        let sha = engine::publish::sha256_hex(text.as_bytes());
                        let mut shas = normalized_records(&d.pgp_json_shas());
                        put_record(&mut shas, &p.path, sha.clone());
                        let touched = recorded_keys(&shas, [&p.path]);
                        r.record(&d.pgp_changes(&shas, &touched, &sha));
                        saves = true;
                    }
                }
            }
        }
        let written = |p: &Path| produced.may_read_output(p);
        // `finish_guarded` for each kind: written only with a project document, and recorded when the record moves.
        struct Guards<'a> {
            doc: Option<&'a crate::sets_doc::SetsDoc>,
            preview: Option<&'a mut crate::sets_doc::RecordPreview>,
            approvals: &'a json_finish::Approvals,
            written: &'a dyn Fn(&Path) -> bool,
            json: &'a mut Vec<(PathBuf, bool)>,
            saves: &'a mut bool,
            run_records: &'a mut bool,
        }
        impl Guards<'_> {
            fn run<P: Guarded>(&mut self, p: Option<&P>) {
                let (Some(p), Some(d), Some(r)) = (p, self.doc, self.preview.as_deref_mut()) else {
                    return;
                };
                let recorded = d.recorded_shas(P::TABLE);
                let mut settled = vec![];
                let (out, run) = plan_guarded(
                    p,
                    &recorded,
                    self.approvals,
                    self.written,
                    self.json,
                    &mut settled,
                );
                *self.run_records |= run;
                // `finish_guarded`'s delta: the files written or adopted name their records (FS-C54, FS-C63).
                let touched = recorded_keys(&out, &settled);
                let changes = d.table_changes(P::TABLE, &out, &touched);
                *self.saves |= preview_record(r, &changes, out != recorded);
            }
        }
        let mut g = Guards {
            doc,
            preview: preview.as_mut(),
            approvals: &approvals,
            written: &written,
            json: &mut json,
            saves: &mut saves,
            run_records: &mut run_records,
        };
        g.run(prep.cs.as_ref());
        g.run(prep.cm.as_ref());
        g.run(prep.xpmf.as_ref());
        g.run(prep.skin.as_ref());
        g.run(prep.hair.as_ref());
        let mut writes = ReviewWrites::default();
        let mut outputs: Vec<Output> = written_items()
            .filter_map(|(item, job)| {
                let path: PathBuf = job.output.components().collect();
                match self
                    .currency
                    .verdicts
                    .as_ref()
                    .and_then(|v| v.get(&item.job_key)?.as_ref())
                {
                    Some(PreviewVerdict::Current) => writes.current.push(path),
                    Some(PreviewVerdict::Kept { .. } | PreviewVerdict::OnExistingSkip) => {
                        writes.kept.push(path)
                    }
                    Some(
                        PreviewVerdict::UnknownExisting
                        | PreviewVerdict::ChangedExisting
                        | PreviewVerdict::ChangedSinceApproved,
                    ) => writes.protected.push(path),
                    // An approved file the preview did not read: a write the hash check may still refuse.
                    Some(PreviewVerdict::WillWriteIfUnchanged) => return Some((path, true)),
                    Some(PreviewVerdict::WillWrite) => return Some((path, false)),
                    None => return Some((path, true)),
                }
                None
            })
            .chain(json)
            // A plan's output path can mix `/` and `\`; one path, one spelling.
            .map(|(p, marked)| Output {
                path: p.components().collect(),
                marked,
            })
            // A file in a listed Also folder is counted by the folder's entry.
            .filter(|o| !also_folders.iter().any(|f| o.path.starts_with(f)))
            .collect();
        // One entry per path, unmarked when any finisher decides it exactly.
        outputs.sort_by(|a, b| (&a.path, a.marked).cmp(&(&b.path, b.marked)));
        outputs.dedup_by(|a, b| a.path == b.path);
        // Counted from the list itself, so the count never differs from it (Note RH1).
        for o in outputs.iter().filter(|o| {
            o.path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("dds"))
        }) {
            writes.dds_writes += 1;
            writes.known_writes += usize::from(!o.marked);
        }
        let mut also: Vec<ReviewWrite> = vec![];
        let mut put = |kind, path: PathBuf, hover: &'static str, marked: bool| {
            also.push(ReviewWrite {
                kind,
                path,
                hover,
                marked,
            })
        };
        // `save()` first: `sdc.toml` when it holds unsaved edits whose text differs from the file's. FS-C88, FS-C89:
        // Save adopts equal bytes without a write, so an unchanged file is not listed, unless Save still removes its
        // crash recovery files, which count under it (3c-48, FS-C95). Note LY: Save removes only indexed plain files,
        // and `removed_on_save` asks the same question; a link at `.recovery` is never one, so it no longer keeps the
        // row (amends FS-C101). It asks about the recoveries Save would remove, not every indexed one (Note SH3).
        if let Some(p) = self.project.as_ref().filter(|p| p.needs_save()) {
            self.writes_fs_query();
            let unchanged = std::fs::read(p.path()).ok().as_deref() == Some(p.text().as_bytes())
                && {
                    self.writes_fs_query();
                    !crate::crash_log::removed_on_save(p.path(), &self.offered_recovery)
                };
            if !unchanged {
                put(
                    WriteKind::Other,
                    p.path().to_path_buf(),
                    HOVER_SDC_TOML,
                    false,
                );
            }
        }
        if let (Some(d), Some(r)) = (doc, &preview) {
            // `save()` writes unsaved edits; `save_record` writes the document's text after a record, which changes the
            // file when that text differs from the file's. A record the run decides may change it too.
            let recorded = saves && !d.read_only() && {
                self.writes_fs_query();
                std::fs::read(d.path()).ok().as_deref() != Some(r.text().as_bytes())
            };
            if d.needs_save() || recorded {
                put(
                    WriteKind::Other,
                    d.path().to_path_buf(),
                    HOVER_PROJECT_TOML,
                    run_copy_destination,
                );
            } else if run_records && !d.read_only() {
                put(
                    WriteKind::Other,
                    d.path().to_path_buf(),
                    HOVER_PROJECT_TOML,
                    true,
                );
            }
            // `record_changes` writes the sidecar only for a value it does not hold (here: as this instance holds it).
            // FS-C58, FS-C65: a sidecar the last read saw as a link is never written; it is listed as one instead.
            if d.sidecar_is_link() {
                writes.links.push(d.sidecar_path());
            } else if r.side_changed() || run_records {
                put(
                    WriteKind::Other,
                    d.sidecar_path(),
                    HOVER_GENERATED,
                    run_copy_destination || !r.side_changed(),
                );
            }
        }
        let out = self.output_root();
        // The engine plans into `export/<root prefix>` (Note HQ1), and its manifest lives there. It is written whenever
        // the export runs, but may come out as it was: marked.
        if let Some(planned) = self.planned_root(&out) {
            put(
                WriteKind::Other,
                planned.join("_sdc").join("manifest.jsonl"),
                HOVER_MANIFEST,
                true,
            );
        }
        for (c, marked) in copies {
            put(
                WriteKind::Other,
                c.components().collect(),
                HOVER_COPY,
                marked,
            );
        }
        // One loop per NIF row, so Plan 3e changes the record path in one place (its `row.record`).
        for r in self.nif_rows.iter().filter(|r| nif_row_written(r)) {
            if let Ok(p) = super::meshes::edit_doc::export_path(&out, &r.path) {
                put(WriteKind::Nif, p, HOVER_NIF, r.nif_matches);
            }
            put(WriteKind::Nif, r.record.clone(), HOVER_NIF_RECORD, false);
            let frozen_backup = self
                .review
                .as_ref()
                .and_then(|review| review.nif_backup_names.as_ref())
                .and_then(|names| names.get(&r.record)?.as_ref());
            if let Some(path) = frozen_backup.or(r.record_move_aside.as_ref()) {
                put(WriteKind::Nif, path.clone(), NIF_MOVE_ASIDE_HOVER, false);
            }
            if r.draft_unsaved {
                put(WriteKind::Nif, r.draft.clone(), NIF_DRAFT_HOVER, false);
                for path in &r.draft_removals {
                    put(WriteKind::Nif, path.clone(), NIF_LEGACY_HOVER, true);
                }
                if let Some(path) = &r.draft_backup {
                    put(WriteKind::Nif, path.clone(), NIF_BACKUP_HOVER, false);
                }
                if let Some(backup) = &r.kept_backup {
                    put(WriteKind::Nif, backup.path.clone(), NIF_BACKUP_HOVER, true);
                }
            }
        }
        // `n` is unknown before the engine plans a folder (JF1), so the entry says "all its files".
        for f in also_folders {
            put(WriteKind::Other, f, HOVER_ALSO_FOLDER, true);
        }
        let unchosen = self
            .export_folder_chosen()
            .is_none()
            .then(|| self.export_root());
        let labels = also_labels(&also, unchosen.as_deref());
        let names: Vec<&str> = labels.iter().map(|l| l.name.as_str()).collect();
        let whole = format!("Also updated: {}", names.join(", "));
        ReviewWrites {
            outputs,
            also_updated: also,
            labels,
            whole,
            ..writes
        }
    }

    /// `finish_json`'s decision for the PGPatcher JSON `text` (ruling 3c-46): `pbr_export::finish` writes a file that is
    /// absent, holds these bytes or hashes to the export's approval for this exact path (`approved`, which alone
    /// decides, FS-C35) or else to Tessalith's record (`may_replace`). `link`: the entry is a link, which `publish`
    /// never replaces and the preview never lists as written (FS-C99, Note NS1).
    fn pgp_writes(
        &self,
        p: &pbr_export::PendingJson,
        text: &str,
        approved: Option<&str>,
        link: bool,
    ) -> bool {
        let last = self.pgp_record(&p.path);
        let ours = super::history::recorded(approved.or(last.as_deref()));
        super::json_finish::preview_writes(&p.path, text.as_bytes(), link, ours)
    }

    /// The Vanilla and CM folders of a whole-project Also run: the engine plans and writes their files.
    fn derived_folders(&self) -> Vec<PathBuf> {
        if !self.also_runs() {
            return vec![];
        }
        let folders = self.also_folders();
        let cm = self.also_ticks().1;
        [Some(folders[1].clone()), cm.then(|| folders[2].clone())]
            .into_iter()
            .flatten()
            .collect()
    }

    /// Whether the run may write the file at a path (`Produced`). `listed`: every output of the run as the inventory has it.
    /// Its rows say which files of the Vanilla and CM folders there will be; without them each path there may be one.
    pub(super) fn run_writes(&self, listed: Option<&[PlannedOutput]>) -> impl Fn(&Path) -> bool {
        let folders = match listed {
            Some(_) => vec![],
            None => self.derived_folders(),
        };
        let mut produced = self.produced(&folders);
        let there = |o: &&PlannedOutput| {
            use OutputState::{Current, DecidedByRun, WillWrite};
            let made = matches!(o.state, WillWrite { .. } | Current | DecidedByRun(_));
            o.phase != Phase::Pbr && made
        };
        for o in listed.into_iter().flatten().filter(there) {
            produced.add(&o.output);
        }
        move |p| produced.has(p)
    }

    /// Ruling 3c-55: `Produced` before the copies: the output of every job in the run, whatever its state, and the
    /// listed Also folders.
    fn produced(&self, also_folders: &[PathBuf]) -> Produced {
        let mut produced = Produced::default();
        for job in self
            .items
            .iter()
            .filter(|i| self.item_in_run(i))
            .filter_map(|i| i.job.as_ref())
        {
            produced.add(&job.output);
        }
        produced.folders = also_folders
            .iter()
            .map(|f| produced.directory_key(f))
            .collect();
        produced
    }

    /// Preview `copy_files` for an owner outside this run. Each borrower checks its destination against the owner's
    /// fingerprint and its own recorded hash. A failed source read is retried by the next borrower.
    fn copy_exact(
        &self,
        src: &Path,
        dst: &Path,
        claim: Option<&str>,
        sources: &mut SourceReads,
    ) -> Option<(String, bool)> {
        let owner = match sources.get(src) {
            Some(&owner) => owner,
            None => {
                self.writes_fs_query();
                #[cfg(feature = "test-hooks")]
                self.review_writes_src_reads
                    .set(self.review_writes_src_reads.get() + 1);
                let owner = CopyFingerprint::read(src).ok()?;
                sources.insert(src.to_path_buf(), owner);
                owner
            }
        };
        // FS-C51: `copy_files`' rule, asked of the destination's entry first (a dangling link reads as absent).
        let link = is_link(dst);
        let current = match CopyFingerprint::read(dst) {
            Ok(current) => Some(current),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            _ => return None,
        };
        let same = current == Some(owner);
        let current_sha = current.map(|c| hex::encode(c.sha));
        let owner_sha = hex::encode(owner.sha);
        if !pbr_export::copy_may_write(link, current_sha.as_deref(), &owner_sha, claim) {
            return None;
        }
        Some((owner_sha, !link && !same))
    }

    /// What the JSON lines' states and approvals were read under besides the view key (an approval is void once the project changes).
    fn json_cache_revs(&self) -> (u64, u64) {
        (self.evidence_rev, self.project_revision())
    }

    /// The overwrite approvals Review previews (`export_request`'s): the JSON finishers and the lines read the same.
    fn review_approvals(&self) -> super::json_finish::Approvals {
        if let Some(mode) = &self.export_mode {
            return mode.approvals.clone();
        }
        match self.approved_scope(self.review_intent()) {
            engine::api::OverwriteScope::Approved(map) => map,
            _ => super::json_finish::Approvals::new(),
        }
    }

    /// An owned copy of the Review lines for tests (PJ2).
    #[cfg(feature = "test-hooks")]
    pub fn review_json(&self) -> Vec<JsonLine> {
        super::hot(super::Hot::JsonCopies);
        self.review_json_parts().0.to_vec()
    }

    /// JSON files the export would write and their state on disk. Review draws them every frame,
    /// so a cache hit within `REVIEW_JSON_TTL` copies none of the lines (PJ2).
    pub fn review_json_shared(&self) -> Arc<Vec<JsonLine>> {
        self.review_json_parts().0
    }

    /// `review_json_shared`'s lines and the exports it prepared for them (`review_writes` reads their texts, ruling 3c-46).
    fn review_json_parts(&self) -> (Arc<Vec<JsonLine>>, Arc<Prepared>) {
        let key = self.view_key();
        if let Some((k, ev, at, lines, prep)) = &*self.review_json_cache.borrow() {
            if *k == key && *ev == self.json_cache_revs() && at.elapsed() < REVIEW_JSON_TTL {
                return (lines.clone(), prep.clone());
            }
        }
        let prep = Arc::new(Prepared::read(self));
        let approvals = self.review_approvals();
        let mut lines = vec![];
        // K13: vanilla (and a project without a PBR set) writes no PGPatcher JSON.
        lines.extend(
            prep.pgp
                .as_ref()
                .filter(|p| !p.entries.is_empty())
                .map(|p| self.pgp_line(p, &approvals)),
        );
        let doc = self.sets_doc.as_ref();
        let mut files = |kind, root: &Path, rels: Vec<&String>, shas| {
            // As the finishers read them: a relative record grants nothing (FS-C38).
            let shas = normalized_records(&shas);
            for rel in rels {
                let path = root.join(rel);
                let state = row_state(&path, record_for(&shas, &path), is_link(&path));
                let approved = approved_edit(&approvals, &path, state);
                lines.push(JsonLine {
                    kind,
                    path,
                    state,
                    approved,
                });
            }
        };
        if let (Some(p), Some(d)) = (&prep.cs, doc) {
            let rels = p.files.iter().map(|(r, _)| r).collect();
            files(JsonKind::CsPbr, &p.root, rels, d.cs_pbr_shas());
        }
        if let (Some(p), Some(d)) = (&prep.cm, doc) {
            let rels = p.files.iter().map(|(r, _)| r).collect();
            files(JsonKind::ComplexMaterial, &p.root, rels, d.cm_json_shas());
        }
        if let (Some(p), Some(d)) = (&prep.xpmf, doc) {
            for f in p.folders() {
                let rels = f.files.iter().map(|(r, _)| r).collect();
                files(JsonKind::Xpmf, &f.root, rels, d.xpmf_shas());
            }
        }
        if let (Some(p), Some(d)) = (&prep.skin, doc) {
            let rels = p.files.iter().map(|f| &f.rel).collect();
            files(JsonKind::CsSkin, &p.root, rels, d.cs_skin_shas());
        }
        if let (Some(p), Some(d)) = (&prep.hair, doc) {
            let rels = p.expected();
            files(
                JsonKind::Hair,
                &p.root,
                rels.iter().collect(),
                d.hair_shas(),
            );
        }
        let lines = Arc::new(lines);
        *self.review_json_cache.borrow_mut() = Some((
            key,
            self.json_cache_revs(),
            Instant::now(),
            lines.clone(),
            prep.clone(),
        ));
        (lines, prep)
    }

    /// The line of the PGPatcher JSON `p` would write: its state on disk.
    fn pgp_line(
        &self,
        p: &pbr_export::PendingJson,
        approvals: &super::json_finish::Approvals,
    ) -> JsonLine {
        let state = row_state(
            &p.path,
            self.pgp_record(&p.path).as_deref(),
            is_link(&p.path),
        );
        JsonLine {
            kind: JsonKind::PgPatcher,
            path: p.path.clone(),
            state,
            approved: approved_edit(approvals, &p.path, state),
        }
    }

    /// The PGPatcher JSON this export would write exists and is not Tessalith's (uncached: one read). A query only:
    /// such a file is no Review trigger (spec C9); the export keeps it and lists it as not written.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn pgp_json_edited(&self) -> bool {
        pbr_export::prepare(self)
            .filter(|p| !p.entries.is_empty())
            .is_some_and(|p| {
                disk_state(&p.path, self.pgp_record(&p.path).as_deref()) == DiskState::Edited
            })
    }

    /// Close Review and its answers; the panel collapses when it showed Review (R7: the tab is listed only while open).
    pub fn close_review(&mut self) {
        self.review = None;
        self.invalidate_currency();
        // Note HF9: closing Review ends an Export set / group; the next Export is the whole project.
        self.set_scope(None);
        // Note FC5 (GD29): the NIF answers go with Review; each foreign row asks again. Not while a run Review started
        // still owes the NIF export (a Reload mid-export): those answers are its own (rule 7.4).
        self.nif_clear_answers_request |= self.nif_export_queued.is_none();
        self.nif_answer_request = None;
        self.nif_approvals = None;
        self.review_json_cache.take();
        // Its queued export goes with it (Task 1.4's Close).
        self.continue_after_plan = None;
        self.drop_plan_changed_note();
        if self.bottom.tab == BottomTab::Review {
            self.collapse_bottom();
        }
    }

    /// The files an export writes: items with a job that is neither undecided, packed into another, skipped nor in
    /// error (an `Error` job runs and fails, so it writes nothing).
    /// Cached like `bottom::problems` (Review and the header read it every frame): `items` is only replaced
    /// together with `invalidate_views`, which changes the view key.
    pub fn export_files(&self) -> usize {
        let inner = super::bottom::problems_inner(self);
        super::cached(
            self,
            |c| c.export_files.filter(|(k, _)| *k == inner).map(|(_, n)| n),
            |c, n| c.export_files = Some((inner, n)),
            || {
                #[cfg(feature = "test-hooks")]
                self.export_files_builds
                    .set(self.export_files_builds.get() + 1);
                self.count_export_files()
            },
        )
    }

    fn count_export_files(&self) -> usize {
        self.primary_items()
            .map(|i| &i.job_key)
            .collect::<std::collections::HashSet<_>>()
            .len()
    }

    pub(super) fn primary_items(&self) -> impl Iterator<Item = &super::TextureItem> {
        self.items.iter().filter(|i| self.writes_a_file(i))
    }

    /// `i` is one of the files `export_files` counts.
    fn writes_a_file(&self, i: &super::TextureItem) -> bool {
        i.job.is_some()
            && self.item_in_run(i)
            && !matches!(
                i.status,
                ItemStatus::NeedsDecision
                    | ItemStatus::PackedInto(_)
                    | ItemStatus::Skipped(_)
                    | ItemStatus::Error(_)
            )
    }

    /// Export can start with a folder open.
    #[cfg(feature = "test-hooks")]
    pub fn can_export(&self) -> bool {
        self.root.is_some() && self.export_off().is_none()
    }

    /// Why Export is off, in the header and the palette (Note RH2), or `None` when a click does something: no export
    /// runs, `sdc.toml` can be used (M3a spec §7.4: an export would not be the project's settings), and a folder is open
    /// or, without one, a NIF edit waits for Review (Note KG).
    pub fn export_off(&self) -> Option<std::borrow::Cow<'static, str>> {
        if self.export.running.is_some() {
            return Some("an export is running".into());
        }
        if self.root.is_none() {
            return (self.nif_rows.is_empty()).then(|| "open a folder first".into());
        }
        self.toml_read_only_reason()
            .or_else(|| self.refused_plan().map(str::to_owned))
            .map(Into::into)
    }

    /// Note RJ7: the open folder's plan has landed and it holds no file Tessalith reads.
    pub fn folder_empty(&self) -> bool {
        self.items.is_empty() && self.landed_sig.is_some() && !self.full_plan_pending()
    }

    /// Note RJ7: this export has a JSON file to write. The header asks each frame, so the answer is kept until the view,
    /// the project or the evidence moves; unlike `review_json_shared` no time ends it, as a preparation can read the disk.
    fn json_due(&self) -> bool {
        let revs = self.json_cache_revs();
        super::cached(
            self,
            |c| c.json_due.filter(|(k, _)| *k == revs).map(|(_, due)| due),
            |c, due| c.json_due = Some((revs, due)),
            || {
                #[cfg(feature = "test-hooks")]
                self.json_due_builds.set(self.json_due_builds.get() + 1);
                Prepared::read(self).any()
            },
        )
    }

    /// Tests: how many times `json_due` prepared the files.
    #[cfg(feature = "test-hooks")]
    pub fn json_due_builds(&self) -> u64 {
        self.json_due_builds.get()
    }

    /// K11: why Problems' and Review's fix buttons (and the texture panel's edit controls, Note FK) are off, or `None`
    /// when they work.
    pub fn fix_off(&self) -> Option<String> {
        self.toml_read_only_reason().or_else(|| {
            self.plan_wait()
                .then(|| super::fields::PLAN_WAIT.to_string())
        })
    }

    /// Note FL: `fix_off` for one Problems row. A block or ask row comes from the last full plan, so a partial plan
    /// may have made it stale: its fix stays off until the full plan lands.
    pub fn fix_off_for(&self, p: &super::bottom::Problem) -> Option<String> {
        self.fix_off().or_else(|| {
            (p.carried && self.full_plan_pending())
                .then(|| "Being rechecked: wait for the plan to finish".to_string())
        })
    }

    /// Ok((files, skipped_undecided)) or Err(the reason the button shows), in A9's order.
    pub fn review_gate(&self) -> Result<(usize, usize), String> {
        self.review_checks(true)?;
        Ok(if self.root.is_none() {
            (0, 0)
        } else {
            (self.export_files(), self.undecided())
        })
    }

    /// Status checks the project even before the user chooses an export folder.
    pub(super) fn review_checks(&self, destination: bool) -> Result<(), String> {
        if self.planning.is_some() {
            return Err(REVIEW_PLANNING.into());
        }
        self.live_gate(destination)
    }

    /// `review_gate` without the running plan (Note NW8): the header's button stays live then (ruling 3c-21).
    fn live_gate(&self, destination: bool) -> Result<(), String> {
        self.gate_check(
            destination,
            || pbr_export::export_blocks(self).len(),
            || {
                self.slot_paths_wait(self.export_scope(), || {
                    super::bottom::flagged(self).questions
                })
            },
            || {
                if self.also_runs() {
                    self.also_gate()
                } else {
                    Ok(())
                }
            },
        )
    }

    /// The gate's checks in A9's order. The caller says where its keyed terms (the export blockers and why the slot paths
    /// wait) come from and what the Also check answers (`Ok` when no Also export runs): the whole-project header reads the same checks with its
    /// own sources (`whole_gate`), everything else live.
    fn gate_check(
        &self,
        destination: bool,
        blocks: impl FnOnce() -> usize,
        slot_paths: impl FnOnce() -> Option<String>,
        also: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let unanswered = || self.unanswered_overwrites();
        if self.root.is_none() {
            // Note GH8: with no project Review exports NIF edits only, to the gui.toml folder (never a `sdc-out` guess).
            // No NIF row at all is the fresh-start state, which keeps its old reason; a blocked row (no folder) says why.
            if self.nif_rows.is_empty() {
                return Err("Open a folder first".into());
            }
            if self.export_folder_chosen().is_none() {
                return Err(NO_EXPORT_FOLDER.into());
            }
            if self.export.running.is_some() {
                return Err("An export is running".into());
            }
            if let Some(name) = unanswered().first() {
                return Err(format!("Answer Keep or Overwrite for {name}"));
            }
            if !self.nif_rows_written() {
                let none = match self.nif_due.open {
                    true => REVIEW_NOTHING,
                    false => "Open a folder first",
                };
                return Err(self.nif_due.unread.unwrap_or(none).into());
            }
            return Ok(());
        }
        // `toml_read_only_reason` is `Some` exactly when `project.read_only()` (both read its error).
        if let Some(why) = self.toml_read_only_reason() {
            return Err(why);
        }
        // A refused configuration must not leave the previous plan available to export.
        if let Some(reason) = self.refused_plan() {
            return Err(reason.into());
        }
        // Note RJ7: an edit that only waits for an export folder gets that reason below; one that can't be read (Note
        // KG) would leave the export with nothing to write.
        let nif = &self.nif_due;
        if self.folder_empty()
            && !nif.written
            && !nif.no_folder
            && unanswered().is_empty()
            && !self.json_due()
        {
            return Err(nif.unread.unwrap_or(REVIEW_NOTHING).into());
        }
        // Note FB1: never write to a folder nobody chose (the `sdc-out` fallback is only a name).
        if destination && self.export_folder_chosen().is_none() {
            return Err(NO_EXPORT_FOLDER.into());
        }
        if self.export.running.is_some() {
            return Err("An export is running".into());
        }
        // Notes FC1, PV: the plan ran with what is used meanwhile; exporting it would not be what the files ask for
        // (the CLI exits 2 on the same files).
        if let Some(why) = self.export_hold() {
            return Err(why);
        }
        let n = blocks();
        if n > 0 {
            return Err(format!("Fix {} first", counted(n, "blocker", "blockers")));
        }
        // Note CN: the Also rows, after the blocks and before the overwrite questions (A9); nothing writes (7.1, 7.2).
        if destination {
            also()?;
        }
        // Note FC5: then every overwrite question (supersedes CA7's "no choice made: asked after the export").
        if let Some(name) = unanswered().first() {
            return Err(format!("Answer Keep or Overwrite for {name}"));
        }
        slot_paths().map_or(Ok(()), Err)
    }

    /// Notes RL6, RL11: why an export of `scope` (`None`: the whole project) with `questions` open slot path questions
    /// waits. The questions are counted only once the look on disk has its answer.
    pub(super) fn slot_paths_wait(
        &self,
        scope: Option<&super::export_scope::ExportScope>,
        questions: impl FnOnce() -> usize,
    ) -> Option<String> {
        // The command has waited for the look (`settled`), and lists the questions itself (Note PX48).
        if self.export_mode.is_some() {
            return None;
        }
        if answers_due(self, scope) {
            return Some(LOOKING.into());
        }
        let n = Some(questions()).filter(|n| *n > 0)?;
        let n = counted(n, "slot path question", "slot path questions");
        Some(format!("Answer {n} first"))
    }

    /// Note FC5: the file names of the overwrite questions Review has no answer for: each NIF whose export path holds
    /// a file Tessalith did not write (a blocked NIF row is skipped, never asked). An edited PGPatcher JSON asks
    /// nothing: the export keeps it and lists it as not written (spec C9).
    pub fn unanswered_overwrites(&self) -> Vec<String> {
        let name = |p: &Path| {
            p.file_name().map_or_else(
                || p.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        };
        self.nif_rows
            .iter()
            .filter(|r| r.blocked.is_none() && r.foreign.is_some() && r.answer.is_none())
            .map(|r| name(Path::new(&r.path)))
            .collect()
    }

    /// Note IV: the NIF rows and the revision of the edit they list, always together.
    pub(crate) fn take_nif_review(&mut self, meshes: &super::meshes::MeshesModel) {
        let approvals = self.nif_approvals_of(self.review_intent());
        let rows = meshes.nif_review_rows_with(approvals);
        let approved = (meshes.approved_nifs(approvals).into_iter())
            .map(|(path, _)| path)
            .collect();
        self.set_nif_review_rows(rows);
        self.nif_rows_approved = approved;
        self.nif_edit_rev = meshes.nif_edit_rev();
        self.nif_row_revs = (meshes.nif_edit_revs())
            .map(|(path, rev)| (path.to_owned(), rev))
            .collect();
    }

    /// Note FC5: the NIF edits Review lists, handed over by `app.rs` each frame.
    pub fn set_nif_review_rows(&mut self, rows: Vec<super::meshes::NifReviewRow>) {
        // Ruling 3c-49: `review_writes`' key reads this revision, not the rows.
        if self.nif_rows != rows {
            if let Some(names) = self
                .review
                .as_mut()
                .and_then(|r| r.nif_backup_names.as_mut())
            {
                for row in &rows {
                    if let Some(slot @ None) = names.get_mut(&row.record) {
                        slot.clone_from(&row.record_move_aside);
                    }
                }
            }
            self.nif_rows_rev += 1;
            if (self.nif_rows.iter().map(shown_and_written)).ne(rows.iter().map(shown_and_written))
            {
                self.nif_shown_rev += 1;
            }
            self.nif_due = NifDue::of(&rows);
        }
        self.nif_rows = rows;
        self.nif_rows_approved.clear();
    }

    pub fn nif_review_rows(&self) -> &[super::meshes::NifReviewRow] {
        &self.nif_rows
    }

    /// Note FC14: a NIF edit Review's Export would write (`nif_row_written`; the others are skipped).
    pub(crate) fn nif_rows_written(&self) -> bool {
        self.nif_due.written
    }

    /// A NIF edit that is not blocked, or one that is not read yet (Note KG), which only Review can tell.
    pub(super) fn nif_rows_wait(&self) -> bool {
        self.nif_due.open || self.nif_due.unread.is_some()
    }

    /// Note FC5: Review's Keep (false) or Overwrite (true) for the NIF at `path`, for the file with hash `sha256`;
    /// `app.rs` passes it to `MeshesModel::set_nif_answer`. No-op while Review is closed.
    pub fn answer_review_nif(&mut self, path: &str, overwrite: bool, sha256: [u8; 32]) {
        if self.review.is_none() {
            return;
        }
        let choice = if overwrite {
            GuardChoice::Overwrite
        } else {
            GuardChoice::KeepTheirs
        };
        self.nif_answer_request = Some((path.to_string(), choice, sha256));
        self.nif_answered_in_review(path);
    }

    /// Note IV2: the NIF edits Review's rows show now, approved for the files `paths`, with the press's `approvals`.
    pub(super) fn reviewed_nif(
        &self,
        paths: Vec<PathBuf>,
        approvals: Option<super::Approvals>,
    ) -> ReviewedNif {
        let gone = |p: &&PathBuf| {
            std::fs::symlink_metadata(p).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        };
        ReviewedNif {
            absent: paths.iter().filter(gone).cloned().collect(),
            paths,
            approvals,
            nifs: (self.nif_rows.iter().filter(|r| nif_row_written(r)))
                .filter_map(|r| self.nif_row_revs.iter().find(|(path, _)| *path == r.path))
                .cloned()
                .collect(),
        }
    }

    /// After Review's texture run and its zips, hand the app the NIF edits approved at the press.
    pub(crate) fn take_reviewed_nif_export(&mut self) -> Option<ReviewedNif> {
        self.nif_export_due.take()
    }

    /// Whether the export still owes NIF writes, which only a drawn frame does.
    pub(crate) fn nif_writes_owed(&self) -> bool {
        self.nif_export_due
            .as_ref()
            .is_some_and(|due| !due.paths.is_empty())
            || self.nif_approvals.as_ref().is_some_and(|a| !a.is_empty())
    }

    /// Test seam: the export has a NIF write left for a drawn frame.
    #[cfg(feature = "test-hooks")]
    pub fn owe_nif_writes(&mut self) {
        self.nif_export_due = Some(ReviewedNif {
            paths: vec!["owed.nif".into()],
            ..Default::default()
        });
    }

    /// Test seam: an Overwrite with no project has a NIF write left for a drawn frame.
    #[cfg(feature = "test-hooks")]
    pub fn owe_nif_overwrite(&mut self) {
        let approved = (std::path::PathBuf::from("owed.nif"), String::new());
        self.nif_approvals = Some([("owed.nif".to_string(), approved)].into());
    }

    #[cfg(feature = "test-hooks")]
    pub fn owes_nif_writes(&self) -> bool {
        self.nif_writes_owed()
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn take_nif_export_due(&mut self) -> bool {
        self.take_reviewed_nif_export().is_some()
    }

    /// Note FC5: the NIF export's result, in Messages and in the export's notes (Review is closed by then; the notes
    /// are the Files tab's lines). Note LY: when they were the last producer of the texture export Review started,
    /// that export's result is made final here, their refusals included. Otherwise (no project, or a NIF export of
    /// its own) the list as it stands is settled by exact path (FS-C122 F4): a written NIF's row leaves it, and a
    /// refused one's row is replaced by the refusal.
    pub fn nif_export_result(&mut self, result: super::NifExportResult) {
        let text = match (result.error, result.written) {
            (None, 0) => None,
            (None, n) => Some((
                super::messages::Severity::Info,
                format!("NIF edits written: {}", counted(n, "file", "files")),
            )),
            (Some(why), _) => Some((
                super::messages::Severity::Warning,
                format!("NIF edits skipped: {why}"),
            )),
        };
        if let Some((sev, text)) = text {
            self.export.notes.push(text.clone());
            self.messages.notify(sev, text);
        }
        if std::mem::take(&mut self.export.finish_after_nif) {
            self.export.not_written.extend(result.refused);
            self.finish_export_result();
        } else if !result.refused.is_empty() || !result.written_paths.is_empty() {
            let settled = |r: &super::export::NotWrittenRow| {
                r.kind == super::export::RowKind::Nif
                    && (result.written_paths.contains(&r.entry.path)
                        || result.refused.iter().any(|n| n.entry.path == r.entry.path))
            };
            let mut rows = std::mem::take(&mut self.export.not_written);
            rows.retain(|r| !settled(r));
            rows.extend(result.refused);
            self.export.replace_not_written(rows);
        }
    }

    /// Note OS: the NIF rows of `paths` are stale; they leave the not-written list.
    pub(crate) fn drop_nif_rows(&mut self, paths: &[PathBuf]) {
        let stale = |r: &super::export::NotWrittenRow| {
            r.kind == super::export::RowKind::Nif && paths.contains(&r.entry.path)
        };
        // Every frame asks, and no frame walks the list (FS-C72).
        if !paths.is_empty() && self.export.not_written.iter().any(stale) {
            let mut rows = std::mem::take(&mut self.export.not_written);
            rows.retain(|r| !stale(r));
            self.export.replace_not_written(rows);
        }
    }

    /// Note FB1: Review would write without skipping anything: a finished plan with files to write, the gate open and
    /// nothing undecided (A12 withheld "ready" from an empty or still-planning project too).
    #[cfg(feature = "test-hooks")]
    pub fn export_is_clean(&self) -> bool {
        self.planning.is_none()
            && self.votes_pending.is_none()
            && self.export_files() > 0
            && self.review_gate().is_ok()
            && self.undecided() == 0
            // Note FC5: NIF edits are written by Review's Export only. Note FC14: a blocked one is never written.
            && !self.nif_rows_wait()
            // Note FP1 (T29): a tick sends the click to Review (`export_checks`), so the button says Review.
            && !self.also_on()
    }

    /// E3: some Problems row counts (Plan 3a's `counts_as_ready_problem`: not a Check, Note, queued or intended
    /// row). Hidden rows count (hiding is a list filter, E18); only the scope's rows exist (HF10).
    pub fn has_problem_rows(&self) -> bool {
        super::bottom::problems(self)
            .iter()
            .any(super::bottom::counts_as_ready_problem)
    }

    /// E3, the one rule (under the current scope): the project opted out of Review and nothing needs the user's
    /// eyes, so Export writes at once. `unanswered_overwrites` is left out: it needs a NIF row that is not blocked
    /// (`nif_rows_wait`), refused here. An edited PGPatcher JSON is no term (spec C9, FS-C41): the export keeps it
    /// and lists it as not written.
    pub fn writes_without_review(&self) -> bool {
        self.whole_rule(None, || self.review_gate().is_ok())
    }

    /// The one rule's terms, in its order, each read only when the ones before it allow the write. The caller says
    /// where the expensive terms come from (live under the scope, or held for the whole project under one); the
    /// cheap, volatile ones (opt-out, pending plan, NIF rows, Also tick) are always read here, live.
    fn writes_rule(
        &self,
        files: impl FnOnce() -> usize,
        gate_ok: impl FnOnce() -> bool,
        undecided: impl FnOnce() -> usize,
        also: bool,
        problem_rows: impl FnOnce() -> bool,
    ) -> bool {
        #[cfg(feature = "test-hooks")]
        self.rule_reads.set(self.rule_reads.get() + 1);
        self.export_without_review()
            && !self.full_plan_pending()
            && files() > 0
            && gate_ok()
            && undecided() == 0
            && !self.nif_rows_wait()
            && !also
            && !problem_rows()
    }

    /// E3 (rulings 3c-18, 3c-27): `writes_without_review` for a write about to start, reading no cache whose value
    /// depends on the filesystem: the export blocker list is read fresh (its target-mod overlap check resolves both
    /// folders on disk; a retargeted junction moves no key). Once per dispatch, never per frame.
    pub(super) fn writes_without_review_fresh(&self) -> bool {
        // Not read by the decision; dropped so the next frame draws what the click saw.
        self.review_json_cache.take();
        self.whole_disk.take();
        pbr_export::drop_blocks(self);
        self.writes_without_review()
    }

    /// E3 (rulings 3c-24, 3c-28): the whole project's keyed terms while a scope is set, read through `with_whole_view`
    /// once per change of the view key or the Problems key, so a stable frame pays a key compare: the export file
    /// count, the undecided count, the counted Problems rows and the export blocker count.
    /// The blocker count is as fresh as `export_blocks`' own cache, which the header has always read with no scope set:
    /// its target-mod overlap part resolves the folders on disk, so after a junction is retargeted with no project
    /// change it can be stale, with a scope or without. That is display only: the write decision drops that cache
    /// (ruling 3c-27).
    fn whole_terms(&self, view: &super::ViewKey) -> WholeTerms {
        let problems = super::bottom::problems_inner(self);
        if let Some((v, p, t)) = &*self.whole_cache.borrow() {
            if (v, p) == (view, &problems) {
                return *t;
            }
        }
        let t = self.with_whole_view(|| WholeTerms {
            files: self.export_files(),
            blocks: pbr_export::export_blocks(self).len(),
            undecided: self.undecided(),
            problem_rows: super::bottom::flagged(self).ready_rows,
            questions: super::bottom::flagged(self).questions,
        });
        *self.whole_cache.borrow_mut() = Some((view.clone(), problems, t));
        t
    }

    /// E3 (ruling 3c-28): `f` over the whole project's filesystem-derived display terms (`WholeDisk`), re-read when
    /// `REVIEW_JSON_TTL` has passed or the view key moved: one `sdc.toml` stat per second at most while a scope is set.
    /// For drawing only; the write decision does not read it.
    fn with_whole_disk<T>(&self, view: &super::ViewKey, f: impl FnOnce(&WholeDisk) -> T) -> T {
        let fresh = self
            .whole_disk
            .borrow()
            .as_ref()
            .is_some_and(|w| w.key == *view && w.at.elapsed() < REVIEW_JSON_TTL);
        if !fresh {
            #[cfg(feature = "test-hooks")]
            self.whole_disk_reads.set(self.whole_disk_reads.get() + 1);
            let toml_unwritable = self.toml_unwritable_now();
            *self.whole_disk.borrow_mut() = Some(WholeDisk {
                key: view.clone(),
                at: Instant::now(),
                toml_unwritable,
            });
        }
        f(self.whole_disk.borrow().as_ref().expect("filled above"))
    }

    /// The whole project's gate as the header draws it (rulings 3c-21, 3c-28). With no scope it is `live_gate`.
    /// Under one: the same checks, with the keyed blocker count, and the whole project's Also check (a tick runs on a
    /// whole-project export) from the drawing cache; every other part live. The drawing cache
    /// is read only once the cheap checks before it pass (ruling 3c-36): a missing folder or a known blocker pays no
    /// whole-project preparation.
    fn whole_gate(&self, whole: Option<&(super::ViewKey, WholeTerms)>) -> Result<(), String> {
        let Some((view, t)) = whole else {
            return self.live_gate(true);
        };
        self.gate_check(
            true,
            || t.blocks,
            || self.slot_paths_wait(None, || t.questions),
            || {
                if self.also_on() {
                    let toml = self.with_whole_disk(view, |w| w.toml_unwritable.clone());
                    self.also_gate_with(toml.as_deref())
                } else {
                    Ok(())
                }
            },
        )
    }

    /// E3 (ruling 3c-14): `writes_without_review` of the whole project, whatever scope an open Review was made for (a
    /// header click clears the scope first). With no scope it is the live rule. With one, the expensive terms are the
    /// keyed `whole_terms`; everything volatile (opt-out, pending plan or read, NIF rows, Also tick) is read live by
    /// `writes_rule`. `gate_ok` is the caller's, so a frame reads the gate once for the rule and the accent.
    fn whole_rule(
        &self,
        whole: Option<&(super::ViewKey, WholeTerms)>,
        gate_ok: impl FnOnce() -> bool,
    ) -> bool {
        let Some((_, t)) = whole else {
            return self.writes_rule(
                || self.export_files(),
                gate_ok,
                || self.undecided(),
                self.also_runs(),
                || self.has_problem_rows(),
            );
        };
        self.writes_rule(
            || t.files,
            gate_ok,
            || t.undecided,
            self.also_on(),
            || t.problem_rows > 0,
        )
    }

    /// The whole project's view key and keyed terms while a scope is set; `None` without one (everything is live).
    fn whole(&self) -> Option<(super::ViewKey, WholeTerms)> {
        self.export_scope().is_some().then(|| {
            let view = self.view_key();
            let t = self.whole_terms(&view);
            (view, t)
        })
    }

    /// E3: what `hold_settled` keeps: the whole project's write-now answer and, only when it is true, its file count
    /// (the default project, which never writes at once, counts nothing per plan).
    pub(super) fn whole_writes_now(&self) -> (bool, usize) {
        let whole = self.whole();
        let whole = whole.as_ref();
        let writes = self.whole_rule(whole, || self.whole_gate(whole).is_ok());
        let files = match (writes, whole) {
            (false, _) => 0,
            (true, Some((_, t))) => t.files,
            (true, None) => self.export_files(),
        };
        (writes, files)
    }

    /// E3 (rulings 3c-14, 3c-17, 3c-21, 3c-28): the header's Export button for this frame, computed once and passed
    /// down. While a plan, or the look on disk after it (Note RL11), is pending the label is the last settled answer and
    /// count, so it never flips mid-plan (a partial plan lands without settling); else the live rule of the whole
    /// project. The accent shows when a click
    /// has something to write or review: the write-now answer or an open whole-project gate, and a count above zero
    /// (the label's files plus NIF edits). The rule and the gate are each read at most once.
    pub fn header_answer(&self) -> HeaderAnswer {
        let nifs = self.nif_rows.len();
        let pending = self.full_plan_pending() || answers_due(self, None);
        if pending && self.settled_writes_now {
            let files = self.settled_export_files;
            return HeaderAnswer {
                now: true,
                files,
                accent: files + nifs > 0,
            };
        }
        let whole = self.whole();
        let whole = whole.as_ref();
        let gate = std::cell::OnceCell::new();
        let gate = || gate.get_or_init(|| self.whole_gate(whole).err());
        let gate_ok = || gate().is_none();
        // The last check alone is still out: the button would only blink.
        let looks = || gate().as_deref() == Some(LOOKING);
        // Pending with a held Review answer: the rule would read false (pending) too, so it is not read.
        let now = !pending && self.whole_rule(whole, gate_ok);
        let files = whole.map_or_else(|| self.export_files(), |(_, t)| t.files);
        HeaderAnswer {
            now,
            files,
            accent: (now || gate_ok() || looks()) && files + nifs > 0,
        }
    }

    pub(crate) fn header_problem_count(&self) -> usize {
        self.whole().map_or_else(
            || super::bottom::flagged(self).ready_rows,
            |(_, t)| t.problem_rows,
        )
    }

    pub(crate) fn header_review_reason(&self) -> Option<String> {
        let whole = self.whole();
        if let Err(why) = self.whole_gate(whole.as_ref()) {
            return Some(why);
        }
        let undecided = whole.map_or_else(|| self.undecided(), |(_, t)| t.undecided);
        if undecided > 0 {
            Some(format!("{undecided} undecided"))
        } else {
            let nifs = self.nif_review_rows().len();
            (nifs > 0).then(|| format!("NIF edits ({nifs})"))
        }
    }

    /// `header_answer().accent`.
    #[cfg(feature = "test-hooks")]
    pub fn header_accent(&self) -> bool {
        self.header_answer().accent
    }

    /// E3: the header's Export button: `Review {n} files…`, or `Export {n} files now` when a click writes.
    #[cfg(feature = "test-hooks")]
    pub fn header_export_text(&self) -> String {
        self.export_text(&self.header_answer())
    }

    /// The Export button's text for the answer the header already has (it asks once per frame).
    pub fn export_text(&self, a: &HeaderAnswer) -> String {
        // Final review M5: with no folder open there is no count to give ("Review 0 files" greeted a new user).
        if self.root.is_none() {
            // Note FI18 (GH handoff item 3): pending NIF edits are counted as in FI7; there are no files to name.
            return match self.nif_rows.len() {
                0 => "Export".into(),
                rows => format!("Review {}…", nif_edits(rows)),
            };
        }
        // Only the held write-now label keeps the settled count; the Review label reads the decisions live.
        if a.now {
            return format!("Export {} now", counted(a.files, "file", "files"));
        }
        let rows = self.nif_rows.len();
        let mut t = format!("Review {}", counted(a.files, "file", "files"));
        // Note FI7: `Review` writes nothing, so it counts every pending NIF edit.
        if rows > 0 {
            let _ = write!(t, " + {}", nif_edits(rows));
        }
        t.push('…');
        t
    }

    /// Review's count under What will be written: "20 DDS files", or once the preview has settled a count per group of
    /// the list. Note RH1: "up to" where some of the listed writes may still turn out up to date; with every file listed
    /// there is no such group beside them, so the plain count stands. Note JF1: with an Also tick the count is the PBR
    /// folder's and the other folders are named without one, "20 DDS files in the PBR folder, plus the Vanilla folder".
    pub fn written_text(&self) -> String {
        let n = self.export_files();
        let dds = if self.currency.due || self.currency.pending.is_some() {
            format!("{} · checking which changed…", counted(n, "file", "files"))
        } else if self.currency.verdicts.is_some() {
            let w = self.review_writes();
            let settled = w.current.len() + w.kept.len() + w.protected.len();
            let up_to = if w.known_writes < w.dds_writes && settled > 0 {
                "up to "
            } else {
                ""
            };
            let mut line = format!("Will be written ({up_to}{})", w.dds_writes);
            // FS-C71: the group counts every row it lists, a linked sidecar included.
            for (name, count) in [
                ("Up to date", w.current.len()),
                ("Kept", w.kept.len()),
                ("Not Tessalith's", w.protected.len() + w.links.len()),
            ] {
                if count > 0 {
                    let _ = write!(line, " · {name} ({count})");
                }
            }
            line
        } else {
            counted(n, "DDS file", "DDS files")
        };
        if self.also_runs() {
            format!(
                "{dds} in the PBR folder, plus the {}",
                self.also_extra_folders()
            )
        } else {
            dds
        }
    }

    /// "Export 20 files (skip 2 undecided)"; with an Also tick, "Export 20 files + Vanilla folder".
    pub fn review_button_text(&self) -> String {
        // Note FI7 (rule 7.1): only the NIF edits this Export writes; the others are skipped.
        let nifs = self.nif_rows.iter().filter(|r| nif_row_due(r)).count();
        let nifs_skipped = self.nif_rows.len() - nifs;
        // Note GH8: no project, no texture run: the button writes the NIF edits alone.
        if self.root.is_none() {
            return format!("Export {}{}", nif_edits(nifs), skip_text(0, nifs_skipped));
        }
        let files = self.export_files();
        // Note RH1: an export without a texture names the files it does write.
        let json = match files {
            0 => {
                let w = self.review_writes();
                w.outputs.len() - w.dds_writes
            }
            _ => 0,
        };
        let lead_nifs = files == 0 && json == 0 && nifs > 0;
        // Note HF9: a scoped export's button says what Review is for (`Export group Armor`).
        let mut t = match self.export_scope() {
            Some(s) => s.label.clone(),
            None if json > 0 => format!("Export {}", counted(json, "JSON file", "JSON files")),
            None if lead_nifs => format!("Export {}", nif_edits(nifs)),
            None => format!("Export {}", counted(files, "file", "files")),
        };
        // Note JF1: the count is the PBR folder's; the folders copied or derived from it are named, not counted.
        if self.also_runs() {
            let _ = write!(t, " + {}", self.also_extra_folders());
        }
        if nifs > 0 && !(lead_nifs && self.export_scope().is_none()) {
            let _ = write!(t, " + {}", nif_edits(nifs));
        }
        t.push_str(&skip_text(self.undecided(), nifs_skipped));
        t
    }

    /// Note NW8: Review's button turned off under a held press, so no press will reach `continue_review` to say so.
    pub(crate) fn review_press_lost(&mut self) {
        self.plan_changed_dropped();
    }

    /// A press wrote nothing because the plan changed, and no press or Close came since.
    pub(crate) fn plan_changed_noted(&self) -> bool {
        self.status_note.as_deref() == Some(super::PLAN_CHANGED)
    }

    /// Review's Export (R3): `continue_review`'s checks, then `Continue::Review`: the guards and the gate again before
    /// the export. A click run at once.
    pub fn export_from_review(&mut self) {
        self.review_export_pressed(self.export_press(), self.review_writes().nif_paths());
    }

    /// `export_from_review` for the press `press` (ruling 3c-38: Review's button can wait a frame).
    pub(crate) fn review_export_pressed(&mut self, press: ExportPress, nif_paths: Vec<PathBuf>) {
        // Note LY, FS-C30: the overwrite Review holds moves into this press before anything can drop it (a dialog that
        // opened before this deferred handler ran), so a dropped press drops it too; a later Export carries one only
        // after a new Overwrite.
        let intent = self.review.as_mut().and_then(|r| r.intent.take());
        // FS-C33: any Review press cancels a continuation still queued (an earlier press's) and an overwrite that
        // waits, before any early return, so a dropped press never leaves an older one to run.
        self.export_click_ends_overwrite();
        self.continue_after_plan = None;
        // Rulings 3c-37, 3c-38: before anything is queued or started.
        if self.press_refused(press) {
            self.intent_dropped(intent.is_some());
            return;
        }
        // Note GH8: Review's Export also works with no project (it writes the NIF edits alone).
        if self.review.is_none() {
            return;
        }
        self.status_note = None;
        // Ruling 3c-35: confirmed for the scope Review showed at the press (`press_refused`: the same as now).
        self.look_at_profiles();
        self.continue_review(Continue::Review {
            scope_rev: press.scope_rev,
            rows: press.rows,
            write_only: self.write_only(),
            reencode_all: self.reencode_all,
            nif_paths,
            intent,
        });
    }

    /// The front half of Review's Export (`how` keeps the scope and the plan it was confirmed for), also run when a
    /// mesh read it waited for lands. Note NW8: it writes only the plan whose rows Review showed at the press; a press
    /// during a plan, or one that meets a newer plan, writes nothing and the user presses again over the new rows.
    /// After a mesh read (AF4) or a reader check (TR3), check the press again, including the edits in `run_continue`.
    pub(super) fn continue_review(&mut self, how: Continue) {
        if self.refuse_failed_export_plan() {
            self.intent_dropped(how.carries_intent());
            return;
        }
        let Continue::Review { rows, .. } = &how;
        if rows.map(|r| r.plan) != Some(self.generation) || self.planning.is_some() {
            self.plan_changed_dropped();
            self.intent_dropped(how.carries_intent());
            return;
        }
        if self.votes_pending.is_some() || self.profile_look.is_some() {
            self.delivery_due = self.profile_look.is_some();
            self.queue_continue(how);
            return;
        }
        // Note SQ: a source added on disk or a preset edited there starts no plan here; the run compares its own plan
        // with the shown one.
        let (n, hand_edited) = self.read_sources();
        if (n > 0 || hand_edited) && self.session.is_some() {
            // Note NW8: the plan this starts may change the rows the press was made over.
            self.plan_changed_dropped();
            self.intent_dropped(how.carries_intent());
            self.replan();
            return;
        }
        self.run_continue(how);
    }

    /// `how` waits for the scan read in flight. FS-C30: it replaces an earlier queued Review Export, whose
    /// approval Review's preview may show, so the preview is made again (a press has cancelled one already, FS-C33).
    fn queue_continue(&mut self, how: Continue) {
        let replaced = self.continue_after_plan.replace(how).is_some();
        self.intent_dropped(replaced);
    }
}

#[cfg(test)]
mod tests {
    use super::super::history::sha256_of;
    use super::*;

    #[test]
    fn an_unresolved_parent_on_either_side_is_a_possible_produced_file() {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("leaf_n.dds");
        let unknown = dir.path().join("bad\0parent").join("leaf_n.dds");
        let m = AppModel::placeholder(Default::default());
        for (output, lookup) in [(&good, &unknown), (&unknown, &good)] {
            let mut produced = m.produced(&[]);
            produced.add(output);
            assert!(produced.has(lookup), "{output:?} may be {lookup:?}");
            assert!(!produced.has(&lookup.with_file_name("other.dds")));
        }
        let produced = m.produced(&[dir.path().join("new/also")]);
        assert!(produced.has(&dir.path().join("new/also/nested/leaf_n.dds")));
        assert!(!produced.has(&dir.path().join("new/also-other/leaf_n.dds")));
        assert!(produced.has(&unknown));
    }

    #[test]
    fn a_final_file_link_can_read_an_output_with_a_different_name() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("alias/rock_n.dds");
        let mut produced = Produced::default();
        produced.add(&dir.path().join("real/stone_n.dds"));
        assert!(
            !produced.may_read_output(&source),
            "an ordinary absent file is unrelated"
        );
        produced.file_links.get_mut().insert(source.clone(), true);
        assert!(produced.may_read_output(&source));
    }

    #[test]
    fn copy_cache_keeps_only_an_inline_fingerprint_per_owner() {
        fn check_values<T>(cache: &std::collections::HashMap<PathBuf, T>) {
            assert_eq!(cache.len(), 2);
            assert!(!std::mem::needs_drop::<T>(), "cache values own heap data");
            assert!(size_of::<T>() <= 32 + size_of::<usize>());
        }

        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.dds");
        let b = dir.path().join("b.dds");
        let dst = dir.path().join("copy.dds");
        std::fs::write(&a, vec![1; 64 * 1024]).unwrap();
        std::fs::write(&b, vec![2; 64 * 1024]).unwrap();
        std::fs::copy(&a, &dst).unwrap();
        let a_sha = sha256_of(&a).unwrap();
        let b_sha = sha256_of(&b).unwrap();
        let m = AppModel::placeholder(Default::default());
        let mut cache = SourceReads::new();
        assert_eq!(
            m.copy_exact(&a, &dst, None, &mut cache),
            Some((a_sha.clone(), false))
        );
        assert_eq!(m.copy_exact(&b, &dst, None, &mut cache), None);
        assert_eq!(
            m.copy_exact(&b, &dst, Some(&a_sha), &mut cache),
            Some((b_sha, true))
        );
        check_values(&cache);
    }
}
