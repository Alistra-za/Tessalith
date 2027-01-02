//! The bottom panel's state (layout v2 A1, A9; R7, R8): which tab shows, and whether the panel is open.
use super::code_text::{note_sentence, row_class, RowClass};
use super::cs_pbr::{set_key, statics_text, Kind, StaticsStatus, NO_TXST_USES};
use super::helpers::packed_flow;
use super::items::{self, Decision};
use super::meshes::{NifLevel, NifTab};
use super::nav::SlotTarget;
use super::panel_groups::{problem_field, setting_label};
use super::{
    checks, code_text, counts_toward_badge, makes_a_row, pbr_export, sets, AppModel, ItemStatus,
};
use crate::pgp::settings::Feature;
use crate::sets_doc::{normalise_sentence, slot_path_mark, IntendedKey};
use engine::codes::Code;
use engine::config_clean::{ChoiceId, Origin, Skipped};
use engine::presets::Provenance;
use nif::fields::Field;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BottomTab {
    Problems,
    Review,
    Messages,
    #[default]
    Files,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BottomPanel {
    pub open: bool,
    pub tab: BottomTab,
    pub filter: Option<ProblemsFilter>,
    /// How the open set filter names its card, retained when switching between its checks and notes.
    pub(crate) name_kind: NameKind,
}

/// Note HC4: a row its kind can hide. A block or a question never hides, and hiding never touches the Review gate,
/// which reads `export_blocks`, never `problems`.
pub fn can_hide(p: &Problem) -> bool {
    p.code.is_some() && matches!(p.level, Level::Warning | Level::Info)
}

/// Note HC4: each kind the project's rows can hide and its row count, by code name.
pub fn kinds(m: &AppModel) -> Vec<(engine::codes::Code, usize)> {
    let mut out = std::collections::BTreeMap::new();
    for p in problems(m).iter().filter(|p| can_hide(p)) {
        if let Some(c) = p.code {
            out.entry(c.as_str()).or_insert((c, 0)).1 += 1;
        }
    }
    out.into_values().collect()
}

impl AppModel {
    /// The `gui.toml` key of this project's hidden kinds (Note HC4).
    fn problems_key(&self) -> Option<String> {
        let root = self.root.as_ref()?;
        Some(root.to_string_lossy().replace('\\', "/").to_lowercase())
    }

    /// The kinds of row hidden in this project (Note HC4); empty without a project.
    pub fn hidden_kinds(&self) -> Vec<engine::codes::Code> {
        let names = self
            .problems_key()
            .and_then(|k| self.settings.problems_hidden.get(&k));
        let Some(names) = names else {
            return vec![];
        };
        engine::codes::Code::ALL
            .iter()
            .copied()
            .filter(|c| names.contains(c.as_str()))
            .collect()
    }

    /// Hide or show one kind of row in this project; `gui.toml` keeps it.
    pub fn set_kind_hidden(&mut self, code: engine::codes::Code, hidden: bool) {
        let Some(key) = self.problems_key() else {
            return;
        };
        let names = self
            .settings
            .problems_hidden
            .entry(key.clone())
            .or_default();
        if hidden {
            names.insert(code.as_str().to_string());
        } else {
            names.remove(code.as_str());
        }
        if names.is_empty() {
            self.settings.problems_hidden.remove(&key);
        }
        self.save_settings();
    }

    /// Open the panel on `tab`.
    pub fn show_tab(&mut self, tab: BottomTab) {
        self.bottom = BottomPanel {
            open: true,
            tab,
            filter: None,
            name_kind: NameKind::Filter,
        };
        self.sync_messages_open();
    }

    /// Open on `tab`, or collapse when the panel already shows it.
    pub fn toggle_tab(&mut self, tab: BottomTab) {
        if self.bottom.open && self.bottom.tab == tab {
            self.bottom.open = false;
        } else {
            self.bottom = BottomPanel {
                open: true,
                tab,
                filter: None,
                name_kind: NameKind::Filter,
            };
        }
        self.sync_messages_open();
    }

    pub fn collapse_bottom(&mut self) {
        self.bottom.open = false;
        self.sync_messages_open();
    }

    /// R8: `Messages::is_open` means "the Messages tab is showing".
    fn sync_messages_open(&mut self) {
        let showing = self.bottom.open && self.bottom.tab == BottomTab::Messages;
        self.messages.set_open(showing);
    }
}

/// Red blocks the export; Decide and Warning are amber (A12). `Check` rows (artist checks, DECISIONS Note CL) and
/// `Info` rows are drawn weak and never change "ready" (`counts_as_ready_problem`, Note FC3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    Blocks,
    Decide,
    Warning,
    Check,
    /// Note FC3: a result with an action and no consequence for the export (a dropped fill, a cleared format).
    Info,
    /// Review E2: a note whose fix is already queued for the next export.
    Queued,
}

/// Whether a row takes "ready" away: every row but an artist check's (owner answer 1), a note (Note FC3, review E2)
/// and a row the user marked as intended.
pub fn counts_as_ready_problem(p: &Problem) -> bool {
    !matches!(p.level, Level::Check | Level::Info | Level::Queued) && !p.intended
}

/// Review E2: the mark of a row at `at` of code (or kind) `kind` that shows `shown`. The subject names where the row
/// is; the sentence is `normalise_sentence`'s, so a set row's own id in front is left out.
pub fn intended_key(at: &At, kind: &str, shown: &str) -> IntendedKey {
    let subject = match at {
        At::Texture(k) => format!("texture:{k}"),
        At::Set { id, .. } => format!("set:{id}"),
        At::File(k) => format!("file:{k}"),
        At::AlsoFile(k) => format!("also-file:{k}"),
        At::Project => "project".into(),
        At::Nif(p) => format!("nif:{p}"),
    };
    IntendedKey {
        code: kind.into(),
        sentence: normalise_sentence(&subject, shown),
        subject,
    }
}

/// Review E2 (controller ruling 7): a row that gets **Mark as intended**: a warning or check row whose code, if any,
/// is a warning or an Info result. A file that fails validation (Error, Blocking) is exported again, not marked.
pub fn markable(level: Level, code: Option<Code>) -> bool {
    use engine::codes::Severity;
    matches!(level, Level::Warning | Level::Check)
        && code.is_none_or(|c| matches!(c.severity(), Severity::Warning | Severity::Info))
}

/// Note NS6: the keys **Mark {n} shown as intended** writes: those of the shown rows that are `markable` and not
/// marked. A row with no key (an Error code, a block) is never in it.
pub fn bulk_markable(rows: &[Problem]) -> Vec<IntendedKey> {
    rows.iter()
        .filter(|p| !p.intended && markable(p.level, p.code))
        .filter_map(|p| p.mark.clone())
        .collect()
}

/// Review E2: whether warning `w` at `at` takes "ready" away: it counts toward the badge, is no artist check (they
/// count in the tab only, Note CL), is a Problem for its job (`class_at`, Note JP6), and has no mark on the sentence
/// its row shows, so a tile and its row agree.
pub fn counts_for(m: &AppModel, at: &At, w: &engine::codes::Warning) -> bool {
    if !counts_toward_badge(w)
        || checks::check_of(w.code).is_some()
        || class_at(m, at, w) == RowClass::Note
    {
        return false;
    }
    !marked(m, at, w)
}

/// The text a row of the item warning `w` is built from, `job` being the item's: the engine's message, but for
/// GRASS-DETECT-SOURCE under `mips.normal_base = keep` its own sentence (`code_text::GRASS_SOURCE_KEPT`; the written
/// file is not renormalised then). The row, its mark and `marked` read it, so a tile and its row agree.
pub fn warning_text<'a>(
    job: Option<&engine::policy::ResolvedJob>,
    w: &'a engine::codes::Warning,
) -> std::borrow::Cow<'a, str> {
    if follows_job(w.code) && normal_base_kept(job) {
        code_text::GRASS_SOURCE_KEPT.into()
    } else {
        w.message.as_str().into()
    }
}

/// The job keeps its normal base as authored (`mips.normal_base = keep`), so the written file is not renormalised.
fn normal_base_kept(job: Option<&engine::policy::ResolvedJob>) -> bool {
    job.is_some_and(|j| j.profile.mips.normal_base == engine::config::NormalBase::Keep)
}

/// Note JP6: the codes whose class (`warning_class`) and text (`warning_text`) follow the item's job.
fn follows_job(code: Code) -> bool {
    code == Code::GrassDetectSource
}

/// Note JP6 (B3-18): whether warning `w` makes a Problem or a Note, given its item's `job`. GRASS-DETECT-SOURCE is a
/// Problem only when the job keeps the normal base as authored (Community Shaders won't read the written file as
/// grass); renormalised, it is a Note; with no job it is a Note too (B3-25), as `warning_text` reads it. Every other
/// code is `row_class`'s.
pub fn warning_class(
    job: Option<&engine::policy::ResolvedJob>,
    w: &engine::codes::Warning,
) -> RowClass {
    match w.code {
        c if follows_job(c) && normal_base_kept(job) => RowClass::Problem,
        c if follows_job(c) => RowClass::Note,
        c => row_class(c),
    }
}

/// `warning_class` of the warning `w` of a row at `at`; the job is looked up only for a code whose class follows it.
pub fn class_at(m: &AppModel, at: &At, w: &engine::codes::Warning) -> RowClass {
    if follows_job(w.code) {
        warning_class(job_at(m, at), w)
    } else {
        row_class(w.code)
    }
}

/// The job of the item a row at `at` is about: a texture's, or a last-export file's when exactly one item maps to it
/// (as the File rows' `live`, Note DP4).
fn job_at<'m>(m: &'m AppModel, at: &At) -> Option<&'m engine::policy::ResolvedJob> {
    match at {
        At::Texture(k) => m.item(k)?.job.as_ref(),
        At::File(jk) => {
            let mut of = m.items.iter().filter(|i| i.job_key == *jk);
            let one = of.next()?;
            of.next().is_none().then_some(one)?.job.as_ref()
        }
        _ => None,
    }
}

/// Review E25: the queued note of an exported short normal with Rebuild Z now on, and the Rebuild Z button's hover
/// once it is on (final fix wave C3: one string for both).
pub const QUEUED_REBUILD_Z: &str = "Rebuild Z is on for this file: export again to rewrite it";

/// Final fix wave B3: the kinds a row with no code of its own is marked under (`[project] intended`'s `code` in
/// `sdc-project.toml`). They are stored in users' project files: a changed string orphans their marks.
pub mod kind {
    pub const NIF_WARNING: &str = "NIF-WARNING";
    pub const PGP_PITFALL: &str = "PGP-PITFALL";
    pub const SET_MISSING_ENTRY: &str = "SET-MISSING-ENTRY";
    pub const RECORD_CHANGED: &str = "RECORD-CHANGED";
    pub const XPMF_SKIP: &str = "XPMF-SKIP";
    pub const SKIN_SKIP: &str = "SKIN-SKIP";
    /// Note RG2: a slot follows a texture the export does not write.
    pub const SLOT_LINK_GONE: &str = "SLOT-LINK-GONE";
    /// Notes RG6, RL5: a slot path that may have no file, while the project writes one of that name.
    pub const SLOT_PATH_MISSING: &str = "SLOT-PATH-MISSING";
    pub const SHARE_DRIFT: &str = "SHARE-DRIFT";
    pub const READ_ONLY_FLAG: &str = "READ-ONLY-FLAG";
    /// A skipped user preset's rows; the same string as the engine's `Code::CfgPresetSkipped`.
    pub const CFG_PRESET_SKIPPED: &str = "CFG-PRESET-SKIPPED";
    /// A skipped setting's row (Note PV); the same string as the engine's `Code::CfgSkipped`.
    pub const CFG_SKIPPED: &str = "CFG-SKIPPED";
    /// Every kind above.
    pub const ALL: [&str; 12] = [
        NIF_WARNING,
        PGP_PITFALL,
        SET_MISSING_ENTRY,
        RECORD_CHANGED,
        XPMF_SKIP,
        SKIN_SKIP,
        READ_ONLY_FLAG,
        CFG_PRESET_SKIPPED,
        CFG_SKIPPED,
        SLOT_LINK_GONE,
        SLOT_PATH_MISSING,
        SHARE_DRIFT,
    ];
}

/// Final fix wave A6: the line a hover puts before the warnings and check results marked as intended, which it lists
/// after the others (the tile, the Files row and the card's ⓘ).
pub const MARKED_LINE: &str = "Marked as intended:";

/// A hover's lines: `open`, then `MARKED_LINE` and `marked` when there are any.
pub fn with_marked(mut open: Vec<String>, marked: Vec<String>) -> Vec<String> {
    if !marked.is_empty() {
        open.push(MARKED_LINE.to_string());
        open.extend(marked);
    }
    open
}

// A mark stores its code verbatim; sets_doc::folded folds only the subject.
fn has_mark_of(m: &AppModel, code: Code) -> bool {
    use engine::codes::Severity;
    matches!(code.severity(), Severity::Warning | Severity::Info)
        && m.sets_doc
            .as_ref()
            .is_some_and(|doc| doc.intended_keys().iter().any(|k| k.code == code.as_str()))
}

/// Review E4: the project holds the mark of the row warning `w` at `at` makes (`intended_key` of its shown sentence).
/// Final fix wave A6: only a code that can be marked (Warning or Info, as `markable`) reads one; a hand-written mark on
/// an Error code is not one. A Note's warning reads no mark (Note JP6): its row has no Mark, so a mark stored while it
/// was a Problem shows nowhere.
pub fn marked(m: &AppModel, at: &At, w: &engine::codes::Warning) -> bool {
    has_mark_of(m, w.code) && marked_code(m, at, w)
}

fn borrowed_mark_key(at: &At, w: &engine::codes::Warning) -> IntendedKey {
    intended_key(at, w.code.as_str(), &format!("slot {}", w.data["slot"]))
}

fn marked_code(m: &AppModel, at: &At, w: &engine::codes::Warning) -> bool {
    let Some(doc) = m.sets_doc.as_ref() else {
        return false;
    };
    if w.code == Code::SetSlotBorrowedUnused {
        return doc.is_intended(&borrowed_mark_key(at, w));
    }
    let job = if follows_job(w.code) {
        job_at(m, at)
    } else {
        None
    };
    warning_class(job, w) == RowClass::Problem && {
        let text = warning_text(job, w);
        let shown = code_text::shown_for(Some(w.code), &text);
        doc.is_intended(&intended_key(at, w.code.as_str(), &shown))
    }
}

fn file_at(r: &super::export::Row) -> At {
    if r.also {
        At::AlsoFile(r.job_key.clone())
    } else {
        At::File(r.job_key.clone())
    }
}

/// Note DP4: only a primary file with a single owner can share the live texture's warning.
fn live_items<'a>(
    m: &'a AppModel,
) -> impl Fn(&super::export::Row) -> Option<&'a items::TextureItem> {
    let live = std::cell::OnceCell::new();
    move |r| {
        if r.also {
            return None;
        }
        let index = live.get_or_init(|| {
            let mut by: HashMap<&str, Option<&items::TextureItem>> = HashMap::new();
            for i in &m.items {
                #[cfg(feature = "test-hooks")]
                super::hot(super::Hot::WarningVisits);
                by.entry(&i.job_key)
                    .and_modify(|e| *e = None)
                    .or_insert(Some(i));
            }
            by
        });
        index.get(r.job_key.as_str()).copied().flatten()
    }
}

pub fn export_warning_marked(
    m: &AppModel,
    r: &super::export::Row,
    w: &engine::codes::Warning,
) -> bool {
    has_mark_of(m, w.code) && {
        let live = if r.also {
            None
        } else {
            let mut of = m.items.iter().filter(|i| i.job_key == r.job_key);
            of.next().filter(|_| of.next().is_none())
        };
        marked_on(m, live, r, w)
    }
}

fn marked_on(
    m: &AppModel,
    live: Option<&items::TextureItem>,
    r: &super::export::Row,
    w: &engine::codes::Warning,
) -> bool {
    let on_texture = live
        .filter(|i| i.status != ItemStatus::NeedsDecision)
        .and_then(|i| i.warnings.iter().find(|x| x.code == w.code).map(|x| (i, x)));
    match on_texture {
        Some((i, x)) => marked_code(m, &At::Texture(i.key.clone()), x),
        None => marked_code(m, &file_at(r), w),
    }
}

/// Plan 3c Task 17a (F3): how many of a last-export row's warnings are not marked as intended
/// (`export_warning_marked`): the Files row's "n warnings".
pub fn open_export_warnings(m: &AppModel, r: &crate::model::export::Row) -> usize {
    r.warnings
        .iter()
        .filter(|w| !export_warning_marked(m, r, w))
        .count()
}

pub(super) fn has_open_warning(m: &AppModel) -> impl Fn(&super::export::Row) -> bool + '_ {
    let live_of = live_items(m);
    move |r| {
        r.warnings
            .iter()
            .any(|w| !(has_mark_of(m, w.code) && marked_on(m, live_of(r), r, w)))
    }
}

/// Note RJ2: how many last-export rows have an open warning, and how many of them failed.
pub(super) fn rows_with_open_warnings(m: &AppModel) -> (usize, usize) {
    let open = has_open_warning(m);
    let mut n = (0, 0);
    for r in m.export.rows.iter().filter(|r| open(r)) {
        n.0 += 1;
        n.1 += usize::from(r.state.is_failed());
    }
    n
}

/// Review E4: a row the Checks pill counts and its filter lists: a check row not marked as intended (a marked one is
/// a note, listed under Notes).
pub fn counts_as_check(p: &Problem) -> bool {
    p.level == Level::Check && !p.intended
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum At {
    /// An item key.
    Texture(String),
    Set {
        key: String,
        id: String,
    },
    /// A primary job key.
    File(String),
    /// An Also folder and its job key. The same string can name a primary file.
    AlsoFile(String),
    Project,
    /// Note FC3: a NIF, by its data-relative path.
    Nif(String),
}

/// The hover of a NIF row, and of its mark button, when more than one shape has its warning.
pub const ONE_MARK_EVERY_SHAPE: &str = "One mark covers this warning on every shape of this mesh.";

/// Note FC3: a row's action, drawn as its button. Each arm is built by the row kind that needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fix {
    /// Note DU3: remove the set entry that matches no file.
    RemoveMissing(sets::Missing),
    /// CHAN-NORMAL-LENGTH (Note DP): set `channels.reconstruct_z` on this item.
    RebuildZ(String),
    /// IN-UNREADABLE (Y4): open the folder that holds the skipped entry.
    OpenFolder(PathBuf),
    /// CHK-GREEN-GUESS (CL5): answer this item's green convention as OpenGL.
    TreatAsOpenGl(String),
    /// P26: turn one of two exclusive features of a set (by id) off; what a `FeatureClash` button asks for.
    TurnFeatureOff(String, Feature),
    /// P26, owner 2026-11-04: two exclusive features of a set (by id) are both on. The row offers one
    /// `TurnFeatureOff` button per feature, neither a default; the modder picks which one goes.
    FeatureClash(String, Feature, Feature),
    /// P13: open the blocker's set by engine key or document id and focus its path field (a settings key).
    FixPath(super::SetTarget, String),
    /// R-fills-2, Z11: undo the step that caused the row; only built while that step is the top of the history.
    UndoLast,
    /// Note GD1: open the NIF on this tab and field, on the shape of the target.
    ShowNifTab(
        String,
        NifTab,
        Option<Field>,
        Option<nif::edit::validate::Target>,
    ),
    /// Note FC1 (AM14): open the header's Preset menu.
    ChoosePreset,
    /// Note PV: open the Settings tab, where the Mode is.
    ChooseMode,
    /// Note PV: open Review with its Also options.
    ShowAlsoOptions,
    /// Note PV: take the text at this path out of `sdc.toml`.
    UseDefault(Vec<String>),
    /// Notes FC10 (P8), PV: open a settings file only its user can repair with the OS default program; the row also
    /// has `Reload`.
    OpenInEditor(PathBuf),
    TargetFile {
        keys: std::sync::Arc<[String]>,
        file: String,
        path: PathBuf,
        folder: bool,
        used: bool,
    },
    ReloadTargets,
    /// Note FC10 (P8): reload both documents (asks first when something is unsaved), as the banner's Reload.
    Reload,
    /// Note FC10 (item 27): clear the read-only flag of this project file.
    ClearReadOnly(PathBuf),
    /// Note FC10 (X10, X3): write `subtype = "complex_grass"` for this item.
    TagAsGrass(String),
    /// Note FC10 (BQ15): write `alpha.exr_straight = true` for this item.
    StraightAlpha(String),
    /// Note JS7 (N-10): write `alpha.policy = "data"` for this shared normal.
    KeepAlpha {
        table: Result<String, String>,
        name: String,
    },
    /// Note FC10 (CV8): remove the stored empty `match{n}` of the set (by id).
    RemoveMatch(String, u8),
    /// Note FC10 (T8): drop the `suffix_aliases` table of a skipped user preset file (the file, the preset's id).
    RemoveAliases(PathBuf, String),
    /// Note RG2: take the stored `slotN` of the set (by id) away. The last field: the slot is pinned, so the button is
    /// off.
    Unlink(String, u8, bool),
    /// Note RG6: **Use {path}** on a slot of the set (by id), with `Unlink`'s last field.
    UsePath(String, u8, super::slot_paths::PathHint, bool),
    /// Note VQ1: the lending set and its id.
    GoToLender(super::SetTarget, String),
    ShareInstead {
        item: String,
        from: String,
        kind: sets::SlotKind,
        existing: sets::BorrowOccupant,
        file: String,
    },
    /// Note HG: copy the winning record's current paths into the set's (by id) mapping.
    UseRecordPaths(String),
    /// Note JI6: remove these unmatched `[files]` entries, one undo step. The row carries every entry; its
    /// `Entries ▾` menu asks for one at a time.
    RemoveUnmatched(Vec<String>),
    /// Review E10 (ALPHA-PARALLAX-NO-ALPHA): write `alpha.parallax = false` for this item.
    ParallaxOff(String),
    /// Review E10 (SHADER-EXTRA-MAP): take the member `item` (an item key) out of the set `set_id`.
    RemoveMember {
        set_id: String,
        item: String,
    },
    /// Note PW (SHADER-EXTRA-MAP): give `item` the type the set's shader reads in its slot. The button's text and its
    /// accessible name, and why this item can't take the type, are read once for the list.
    ChangeType {
        item: String,
        to: engine::config::Subtype,
        text: String,
        name: String,
        off: Option<String>,
    },
    /// Review E10 (SHADER-UNAVAILABLE, SHADER-MISSING-MAP, SHADER-EXTRA-MAP): pick another shader for the set (by id).
    ChangeShader(String),
    /// Review E10 (SUG-CONTRADICTION): the undecided rows' type picker, for this item.
    SetType(String),
    /// Owner A1 (PACK-RECIPE-CONFLICT, PACK-RECIPE-UNBUILDABLE, SHADER-EXTRA-MAP on a packed output): remove
    /// `packing.recipe` from both packed keys of the set; the planned packed key names it.
    ClearRecipe(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub level: Level,
    pub at: At,
    pub text: String,
    pub code: Option<engine::codes::Code>,
    /// Codes the text names in words (a failed texture's, a question's); only the row's hover prints them (Note FB8).
    pub also: Vec<engine::codes::Code>,
    /// Note FC3: the row's action button (the Decide rows' buttons and `Go to set` are drawn from the level and `at`).
    pub fix: Option<Fix>,
    /// Review E10 (controller ruling 2): a second button, drawn after `fix`; `Some` only when `fix` is.
    pub second_fix: Option<Fix>,
    /// Note FB9: a Decide row's suggested sub-type, which its ✓ button, Enter and Space accept.
    pub suggested: Option<engine::config::Subtype>,
    /// Note FC1: more for the row's hover (the combined row lists what it covers), one line each.
    pub detail: Option<String>,
    /// Note FL: a block or ask row, checked on the last full plan (`AppModel::fix_off_for`).
    pub carried: bool,
    /// Review E2: the user marked this row as intended, so it is a note.
    pub intended: bool,
    /// Review E2: the key **Mark as intended** and **Undo mark** write; `Some` exactly on a `markable` row.
    pub mark: Option<IntendedKey>,
    /// Review E10: the slot or file a set row's Go to set outlines; `None` lands on the set alone.
    pub target: Option<SlotTarget>,
    /// Note RL6: the export waits until the row is fixed or marked as intended.
    pub question: bool,
}

impl Problem {
    /// The codes behind the row, for its hover and nowhere else: `CODE, CODE`.
    pub fn codes_text(&self) -> Option<String> {
        let all: Vec<_> = self
            .code
            .iter()
            .chain(&self.also)
            .map(|c| c.as_str())
            .collect();
        (!all.is_empty()).then(|| all.join(", "))
    }

    /// What the row shows (Note FB8): the code's action sentence, else the engine's text with any code taken out. A
    /// queued row (review E25) says what is queued, not the code's action.
    pub fn shown(&self) -> std::borrow::Cow<'_, str> {
        if self.level == Level::Queued {
            return self.text.as_str().into();
        }
        let shown = code_text::shown_for(self.code, &self.text);
        let code = self.code.filter(|c| *c == Code::CfgInvalid);
        match code.and_then(|c| problem_field(c.as_str(), &self.text)) {
            Some(f) => format!("{}: {shown}", setting_label(f)).into(),
            None => shown,
        }
    }

    /// Review E2: a row that needs nothing from the user: an Info or queued row, or one marked as intended.
    pub fn is_note(&self) -> bool {
        matches!(self.level, Level::Info | Level::Queued) || self.intended
    }

    /// Review E12: the NIF edit's contribution to the default Problems list, excluding its actionable notes.
    pub(crate) fn is_nif_problem(&self) -> bool {
        matches!(self.at, At::Nif(_)) && counts_as_ready_problem(self)
    }

    /// Review E2 (controller ruling 5): a row of the default list. A note with a button stays; a row the user marked
    /// leaves it, fix or not.
    pub fn in_worklist(&self) -> bool {
        !self.is_note() || (self.fix.is_some() && !self.intended)
    }
}

/// Review E2: what the Problems tab's label counts. A hidden note counts nowhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TabCounts {
    pub problems: usize,
    pub hidden: usize,
    pub notes: usize,
    /// Review E18: the hidden kinds that hide at least one of the `hidden` problem rows.
    pub hidden_kinds: usize,
}

/// Note HC4: a row that one of the `hidden` kinds takes out of the list; the tab counts and the list share it.
pub fn is_hidden(p: &Problem, hidden: &[Code]) -> bool {
    can_hide(p) && p.code.is_some_and(|k| hidden.contains(&k))
}

/// The tab counts of `all` with the kinds in `hidden` hidden (`is_hidden`, as the list).
pub fn tab_counts(all: &[Problem], hidden: &[Code]) -> TabCounts {
    let mut c = TabCounts::default();
    // The few hidden kinds seen on a problem row, in the same pass.
    let mut kinds: Vec<Code> = vec![];
    for p in all {
        match (p.is_note(), is_hidden(p, hidden)) {
            (true, true) => {}
            (true, false) => c.notes += 1,
            (false, true) => {
                c.hidden += 1;
                if let Some(k) = p.code.filter(|k| !kinds.contains(k)) {
                    kinds.push(k);
                }
            }
            (false, false) => c.problems += 1,
        }
    }
    c.hidden_kinds = kinds.len();
    c
}

/// `tab_counts`, scanned once per new `problems()` build or hidden-kinds change (review E2; ui-rules §9.1). The cache
/// holds the counted `Arc`, so `Arc::ptr_eq` can't match a new list at a freed address.
pub fn cached_tab_counts(m: &AppModel) -> TabCounts {
    // Both before the borrow: `problems` writes the same cell.
    let all = problems(m);
    let hidden = m.hidden_kinds();
    if let Some((_, _, c)) = m
        .view_cache()
        .borrow()
        .tab_counts
        .as_ref()
        .filter(|(p, h, _)| Arc::ptr_eq(p, &all) && *h == hidden)
    {
        return *c;
    }
    #[cfg(feature = "test-hooks")]
    m.tab_count_scans.set(m.tab_count_scans.get() + 1);
    let c = tab_counts(&all, &hidden);
    m.view_cache().borrow_mut().tab_counts = Some((all, hidden, c));
    c
}

/// The Problems tab's label: `Problems (n)`, `Problems (n · h hidden)`, then ` · Notes (m)` when there are notes.
pub fn tab_label(c: TabCounts) -> String {
    let problems = match (c.problems, c.hidden, c.notes) {
        (0, 0, 0) => "Problems".to_string(),
        (n, 0, _) => format!("Problems ({n})"),
        (n, h, _) => format!("Problems ({n} · {h} hidden)"),
    };
    match c.notes {
        0 => problems,
        m => format!("{problems} · Notes ({m})"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProblemsFilter {
    /// A set's scope key (`scope_key`: its key, or a key-less set's id).
    Set(String),
    Undecided,
    /// Only the artist checks' rows.
    Checks,
    /// Only the artist checks' rows of one set, named by its scope key as `Set` is: "Checks {n}" pressed while `Set`
    /// is on.
    SetChecks(String),
    /// Review E2: every note row.
    Notes,
    /// Review E2: every note row of one set, named by its scope key as `Set` is: the Notes pill pressed while `Set` is
    /// on.
    SetNotes(String),
}

impl AppModel {
    /// Open the Problems tab, narrowed to `f`.
    pub fn open_problems(&mut self, f: Option<ProblemsFilter>) {
        self.show_tab(BottomTab::Problems);
        self.bottom.filter = f;
    }

    pub(crate) fn open_set_problems(&mut self, target: super::SetTarget) {
        let (name, kind) = match target {
            super::SetTarget::Key(k) => (k, NameKind::Key),
            super::SetTarget::Id(id) => (id, NameKind::Id),
        };
        self.open_problems(Some(ProblemsFilter::Set(name)));
        self.bottom.name_kind = kind;
    }

    /// Note FC3: the NIF edit's problems, handed over by `app.rs` each frame. Only a new snapshot rebuilds Problems.
    pub fn set_nif_problems(&mut self, p: Arc<Vec<super::meshes::NifProblem>>) {
        if !Arc::ptr_eq(&self.nif_problems, &p) {
            self.nif_problems = p;
            self.invalidate_views();
        }
    }
}

/// Every problem of the project: blocks, then decisions, then warnings, then checks, then the last export's File rows
/// (warnings, or checks for an engine `CHK-*` code). Cached (K9) under the views key plus
/// what the asks and the File rows read; the build holds no `RefCell` borrow.
pub fn problems(m: &AppModel) -> Arc<Vec<Problem>> {
    #[cfg(feature = "test-hooks")]
    m.problem_lookups.set(m.problem_lookups.get() + 1);
    let inner = problems_inner(m);
    let pending = m.full_plan_pending();
    super::cached(
        m,
        |c| {
            c.problems
                .as_ref()
                .filter(|(k, wait, _)| *k == inner && *wait == pending)
                .map(|(_, _, p)| p.clone())
        },
        |c, p| {
            c.problems = Some((inner, pending, p));
            c.flagged = None;
        },
        || {
            #[cfg(feature = "test-hooks")]
            m.problem_builds.set(m.problem_builds.get() + 1);
            Arc::new(build_problems(m))
        },
    )
}

/// What `problems` is keyed on inside the view-key cell; `export_files` shares it.
pub(super) fn problems_inner(m: &AppModel) -> super::ProblemsKey {
    (
        m.evidence_rev,
        m.project
            .as_ref()
            .map_or(0, crate::project::ProjectDoc::rev),
        // File rows count only once the export has ended.
        if m.export.running.is_some() {
            0
        } else {
            m.export.revision
        },
        m.export.running.is_some(),
        // Note FC3: an `Undo` fix is built only while its step is the top one.
        m.history.pushes,
        // Note HL6: the statics and texture-set rows read the scan database.
        m.scan_stamp,
        // Note RG6: a scan that runs proves nothing.
        m.scan_store_unsettled,
        // Note OR1: its row.
        m.scan_running,
        m.records_unknown(),
        m.slot_look.rev,
    )
}

/// The set keys and texture keys that carry a problem that takes "ready" away, and the row counts by that test.
#[derive(Debug, Default)]
pub struct Flagged {
    pub sets: HashSet<String>,
    /// Note JP5: the ids of key-less sets with a counted set row (`sets` holds keys only, so an id never meets a key).
    pub keyless: HashSet<String>,
    /// The ids of key-less sets the user marked as left out of the PGPatcher JSON.
    pub left_out: HashSet<String>,
    pub textures: HashSet<String>,
    /// Rows passing `counts_as_ready_problem` (the Export dot and its hover, K6).
    pub ready_rows: usize,
    /// `Level::Check` rows (whether the Problems tab shows its `Checks` pill).
    pub check_rows: usize,
    /// Rows the export waits for an answer to (`Problem::question`).
    pub questions: usize,
}

/// The rows of `all` the export waits for an answer to (Note RL6).
pub fn questions(all: &[Problem]) -> impl Iterator<Item = &Problem> {
    all.iter().filter(|p| p.question && !p.intended)
}

/// `Flagged`, built once per `problems` build (R-a: a set card asks every frame). Fetch it once per frame and ask
/// `set_ready_in` per card (Task 6).
pub fn flagged(m: &AppModel) -> Arc<Flagged> {
    let all = problems(m);
    if let Some(f) = &m.view_cache().borrow().flagged {
        return f.clone();
    }
    let mut f = Flagged::default();
    for p in all.iter() {
        if !counts_as_ready_problem(p) {
            f.check_rows += usize::from(counts_as_check(p));
            if let At::Set { key, id } = &p.at {
                if key.is_empty() && p.intended && matches_nothing(p) {
                    f.left_out.insert(id.clone());
                }
            }
            continue;
        }
        f.ready_rows += 1;
        f.questions += usize::from(p.question);
        match &p.at {
            At::Set { key, id } if key.is_empty() => f.keyless.insert(id.clone()),
            At::Set { key, .. } => f.sets.insert(key.clone()),
            At::Texture(t) => f.textures.insert(t.clone()),
            _ => false,
        };
    }
    let f = Arc::new(f);
    m.view_cache().borrow_mut().flagged = Some(f.clone());
    f
}

/// A set card shows a green dot: a real set, or one without files that is left out on purpose, whose own rows and
/// members' rows are all absent from Problems.
pub fn set_ready_in(f: &Flagged, v: &sets::SetView) -> bool {
    let open = if v.key.is_empty() {
        !f.left_out.contains(&v.id) || f.keyless.contains(&v.id)
    } else {
        f.sets.contains(&v.key)
    };
    !open && !v.members.iter().any(|t| f.textures.contains(t))
}

/// Note JP5: an ordinary Problems filter names a set by its engine key or, for a key-less set, its document id.
pub fn scope_key(v: &sets::SetView) -> &str {
    if v.key.is_empty() {
        &v.id
    } else {
        &v.key
    }
}

/// Note JP5 (B3-17): a set with no key and no counted row of its own, whose status line and card hover say it has no
/// files yet. One that is left out on purpose needs none.
pub fn no_files_yet(f: &Flagged, v: &sets::SetView) -> bool {
    v.key.is_empty() && !f.keyless.contains(&v.id) && !f.left_out.contains(&v.id)
}

/// `set_ready_in` with its own `flagged` fetch; a loop over sets fetches once and calls `set_ready_in`.
#[cfg(feature = "test-hooks")]
pub fn set_ready(m: &AppModel, v: &sets::SetView) -> bool {
    set_ready_in(&flagged(m), v)
}

/// A tile shows a green dot: ready, with no warning that `counts_for` it (review E4: a note or a marked row never
/// keeps it from Ready).
pub fn tile_ready(m: &AppModel, item: &super::items::TextureItem) -> bool {
    item.status == ItemStatus::Ready && !item_warned(m, item)
}

/// Review E4: `item` has a warning that takes "ready" away (`counts_for`): the tile's ⚠, the "Has warnings" pill and
/// filter, and the Status sort. Its `At` is built only when a warning could count.
pub fn item_warned(m: &AppModel, item: &super::items::TextureItem) -> bool {
    item.warnings.iter().any(counts_toward_badge) && {
        let at = At::Texture(item.key.clone());
        item.warnings.iter().any(|w| counts_for(m, &at, w))
    }
}

/// Review E4: artist-check result `w` at `at` is on its set card's ⓘ badge: not marked as intended, as its row
/// (`counts_as_check`). The mark test is `counts_for`'s, with its code prefilter (`marked`: a key's code is compared
/// verbatim, `sets_doc::folded` folds only the subject), so a project with no mark on a check code builds no key.
pub fn check_listed(m: &AppModel, at: &At, w: &engine::codes::Warning) -> bool {
    !marked(m, at, w)
}

#[cfg(feature = "test-hooks")]
pub fn filtered_builds(m: &AppModel) -> u64 {
    m.filter_builds.get()
}

#[cfg(feature = "test-hooks")]
pub fn problems_builds(m: &AppModel) -> u64 {
    m.problem_builds.get()
}

/// Every call to `problems()`, cached or not (A6).
#[cfg(feature = "test-hooks")]
pub fn problem_lookups(m: &AppModel) -> u64 {
    m.problem_lookups.get()
}

/// Every `tab_counts` scan `cached_tab_counts` ran (review E2), not its cached answers.
#[cfg(feature = "test-hooks")]
pub fn tab_count_scans(m: &AppModel) -> u64 {
    m.tab_count_scans.get()
}

/// Every `set_reasons` scan `cached_set_reasons` ran (final fix wave R2), not its cached answers.
#[cfg(feature = "test-hooks")]
pub fn reason_scans(m: &AppModel) -> u64 {
    m.reason_scans.get()
}

/// Every set lookup `scope_label` ran (final wave Group 7), not `cached_scope_label`'s cached answers.
#[cfg(feature = "test-hooks")]
pub fn scope_label_lookups(m: &AppModel) -> u64 {
    m.scope_label_lookups.get()
}

/// `AppModel::export_files` counts that were not served from the cache.
#[cfg(feature = "test-hooks")]
pub fn export_files_builds(m: &AppModel) -> u64 {
    m.export_files_builds.get()
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static NOT_WRITTEN_ROWS_BUILT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Note LY: the Not written rows built on this thread, each the first time it is on screen after its list changed
/// (`export::NotWrittenTexts`). Per thread, so tests running side by side never see each other's rows.
#[cfg(feature = "test-hooks")]
pub fn not_written_rows_built() -> u64 {
    NOT_WRITTEN_ROWS_BUILT.with(std::cell::Cell::get)
}

#[cfg(feature = "test-hooks")]
pub(crate) fn count_not_written_row() {
    NOT_WRITTEN_ROWS_BUILT.with(|n| n.set(n.get() + 1));
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static NOT_WRITTEN_LIST_WALKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// FS-C72: the walks over the whole Not written list on this thread (to count its approvable and ticked rows), so a
/// test can show an idle drawer makes none.
#[cfg(feature = "test-hooks")]
pub fn not_written_list_walks() -> u64 {
    NOT_WRITTEN_LIST_WALKS.with(std::cell::Cell::get)
}

#[cfg(feature = "test-hooks")]
pub(crate) fn count_not_written_walk() {
    NOT_WRITTEN_LIST_WALKS.with(|n| n.set(n.get() + 1));
}

fn row(level: Level, at: At, text: String, code: Option<Code>) -> Problem {
    Problem {
        level,
        at,
        text,
        code,
        also: vec![],
        fix: None,
        second_fix: None,
        suggested: None,
        detail: None,
        carried: false,
        intended: false,
        mark: None,
        target: None,
        question: false,
    }
}

/// The declared id of the preset that `s` was taken out of; `None` for another file, and for a preset not loaded.
fn preset_of<'a>(m: &'a AppModel, s: &Skipped) -> Option<&'a str> {
    let mut loaded = m.loaded_user_presets.iter();
    let (id, _) = loaded.find(|(_, file)| s.origin == Origin::Preset && *file == s.file)?;
    Some(id)
}

fn file_name(s: &Skipped) -> String {
    let name = Path::new(&s.file).file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// Note PV: the file of `s` as a row names it. The whole path is the row's hover (`full_path`).
fn short_name(m: &AppModel, s: &Skipped) -> String {
    match s.origin {
        Origin::User => "User config".into(),
        Origin::Project => "sdc.toml".into(),
        Origin::Preset => match preset_of(m, s) {
            Some(id) => format!("Preset {id}"),
            None => format!("Preset file {}", file_name(s)),
        },
    }
}

fn full_path(m: &AppModel, s: &Skipped) -> PathBuf {
    match m.project.as_ref().filter(|_| s.origin == Origin::Project) {
        Some(p) => p.path().to_path_buf(),
        None => PathBuf::from(&s.file),
    }
}

/// The table that only a project may hold, taken whole out of the user config: its own name, not a misspelt one.
fn project_table(s: &Skipped) -> Option<&str> {
    let [table] = &s.path[..] else { return None };
    let known = matches!(table.as_str(), "export" | "inputs" | "files");
    (known && s.origin == Origin::User).then_some(table)
}

/// Note PV: what the export's gate says of the open choice `s`.
pub(super) fn first_do(s: &Skipped) -> String {
    let file = match s.origin {
        Origin::User => "the user config",
        Origin::Project => "sdc.toml",
        Origin::Preset => "the preset file",
    };
    if let Some(table) = project_table(s) {
        return format!("Remove [{table}] from {file} first");
    }
    let place = s.path.join(".");
    match s.choice {
        Some(ChoiceId::Target) => "Pick a mode first".into(),
        Some(ChoiceId::Preset) => {
            missing_preset(s).unwrap_or_else(|| "Pick a preset first".to_string())
        }
        Some(ChoiceId::UserExport) => format!("Remove \"{place}\" from {file} first"),
        _ => format!("Fix {place} in {file} first"),
    }
}

/// Note PV: the row of the open choice `s`: what is wrong, what is used meanwhile and what to do.
fn choice_text(m: &AppModel, s: &Skipped, id: ChoiceId) -> String {
    let name = short_name(m, s);
    const REMOVE: &str = "Remove it from the user config, then click Reload.";
    if let Some(table) = project_table(s) {
        return format!("{name}: [{table}] works only in a project's sdc.toml. {REMOVE}");
    }
    let what = missing_preset(s).unwrap_or_else(|| match s.written.as_str() {
        "" => format!("{name}: {}", s.reason),
        written => format!("{name}: \"{written}\" can't be used"),
    });
    let meanwhile = match id {
        ChoiceId::UserExport => {
            let place = s.path.join(".");
            return format!("{name}: \"{place}\" is an unknown setting. {REMOVE}");
        }
        ChoiceId::Target => {
            let label = m.mode_label();
            let mode = label.split_once(" (").map_or(label, |(name, _)| name);
            format!("pick a mode, Tessalith uses {mode}")
        }
        ChoiceId::Preset => {
            // The first plan of a folder has not landed: it names none yet.
            match m.batch_preset.as_str() {
                "" => "pick a preset, Tessalith uses the user config's or the mode's default".into(),
                used => format!("pick a preset, Tessalith uses {used}"),
            }
        }
        // The rest of [export] can hold a list that works.
        ChoiceId::Also => match m.also_summary() {
            ((false, false), _) => "fix it, Tessalith plans without Also export".into(),
            _ => "fix or remove it, Tessalith ignores it".into(),
        },
        ChoiceId::Skip => "fix it, Tessalith leaves out no set".into(),
        ChoiceId::Names => "fix it, Tessalith uses the default folder names".into(),
        ChoiceId::Alias => "fix it, Tessalith uses the file's own name".into(),
        ChoiceId::Checks => {
            "fix it, Tessalith uses the value set elsewhere, or the default".into()
        }
        ChoiceId::Fills => "fix it, Tessalith fills the channels set elsewhere, or the suggested ones where none are set".into(),
        ChoiceId::PresetBase => "fix it, Tessalith doesn't load this preset".into(),
        ChoiceId::Quoted => "remove the quotes, Tessalith ignores it".to_string(),
    };
    format!("{what}. Until you {meanwhile}.")
}

/// Rulings FR-b, PV: what the row and the export's gate say of a chosen preset that isn't loaded; `None` for any other
/// entry, a `preset` that is no text among them.
fn missing_preset(s: &Skipped) -> Option<String> {
    let id =
        (s.choice == Some(ChoiceId::Preset)).then(|| s.written.strip_prefix("preset = "))??;
    if s.reason == "the preset is not installed" {
        return Some(format!("Preset {id} is not installed"));
    }
    let (_, why) = s.reason.split_once(" was skipped: ")?;
    Some(format!("Preset {id} was skipped: {why}"))
}

/// What `choice_rows` reads: the list by its place, the items by their revision, the mode, the last plan's preset and
/// whether an Also export is ticked (a change of the project's text is a new list, unless it has none).
type ChoiceKey = (usize, u64, super::ModeKey, String, (bool, bool));

/// `choice_rows` as last built, with the list it keeps in place.
pub(super) type ChoiceRows = Option<(
    ChoiceKey,
    std::sync::Arc<[Skipped]>,
    std::sync::Arc<[Problem]>,
)>;

/// Note PV: the blocker rows of the settings that need a choice, in Problems and in Review, which asks every frame.
pub fn choice_rows(m: &AppModel) -> std::sync::Arc<[Problem]> {
    let skipped = m.skipped_settings();
    let place = std::sync::Arc::as_ptr(&skipped).cast::<()>() as usize;
    let preset = m.batch_preset.clone();
    let key = (
        place,
        m.items_rev(),
        m.mode_key(),
        preset,
        m.also_summary().0,
    );
    let mut kept = m.choice_rows.borrow_mut();
    if let Some((k, _, rows)) = &*kept {
        if *k == key {
            return rows.clone();
        }
    }
    let by_name = std::cell::OnceCell::new();
    let find = |key: &str| by_name.get_or_init(|| names(m)).get(key).copied();
    let rows: std::sync::Arc<[Problem]> = skipped
        .iter()
        .filter(|s| s.is_open())
        .filter_map(|s| choice_row(m, s, &find))
        .collect();
    *kept = Some((key, skipped, rows.clone()));
    rows
}

/// The textures by each name a `[files]` or `[inputs]` entry can have for them: the full one, else the first without its
/// extension.
fn names(m: &AppModel) -> HashMap<String, &str> {
    #[cfg(feature = "test-hooks")]
    super::hot(super::Hot::NameIndexes);
    let mut by_name = HashMap::new();
    for i in &m.items {
        let lower = i.key.to_lowercase();
        if let Some(stem) = crate::project::without_ext(&lower) {
            by_name.entry(stem.to_string()).or_insert(i.key.as_str());
        }
    }
    for i in &m.items {
        by_name.insert(i.key.to_lowercase(), &i.key);
    }
    by_name
}

fn choice_row<'m>(
    m: &'m AppModel,
    s: &Skipped,
    find: &dyn Fn(&str) -> Option<&'m str>,
) -> Option<Problem> {
    let id = s.choice?;
    let project = s.origin == Origin::Project;
    let file = full_path(m, s);
    let detail = s.text_in(&file.display().to_string());
    let edit = Some(Fix::OpenInEditor(file));
    let path: Vec<&str> = s.path.iter().map(String::as_str).collect();
    let texture = || {
        let ["files" | "inputs", key, ..] = path[..] else {
            return None;
        };
        let found = m.item(key).map(|i| i.key.as_str());
        let item = found.or_else(|| find(&key.to_lowercase()))?;
        Some(At::Texture(item.to_string()))
    };
    let (at, fix) = match id {
        ChoiceId::Preset => (None, Some(Fix::ChoosePreset)),
        ChoiceId::Target => (None, Some(Fix::ChooseMode)),
        ChoiceId::Also | ChoiceId::Skip | ChoiceId::Names => {
            // The options write these places only: a misspelt key stays until the user edits the file.
            let has_control = matches!(
                path[..],
                ["export"]
                    | ["export", "also" | "skip" | "names"]
                    | ["export", "names", "pbr" | "vanilla" | "cm"]
            );
            (None, has_control.then_some(Fix::ShowAlsoOptions).or(edit))
        }
        ChoiceId::Alias | ChoiceId::Fills => match texture() {
            Some(at) => (Some(at), None),
            None => (None, edit),
        },
        ChoiceId::UserExport | ChoiceId::Checks | ChoiceId::PresetBase | ChoiceId::Quoted => {
            (None, edit)
        }
    };
    let text = choice_text(m, s, id);
    let reset = project.then(|| Fix::UseDefault(s.path.clone()));
    // `second_fix` only beside a `fix`.
    let (fix, second_fix) = match fix {
        Some(fix) => (Some(fix), reset),
        None => (reset, None),
    };
    Some(Problem {
        fix,
        second_fix,
        detail: Some(detail),
        ..row(Level::Blocks, at.unwrap_or(At::Project), text, None)
    })
}

/// Review E2: a row with no code is marked by its kind, named where it is built.
fn kinded(p: Problem, kind: &str) -> Problem {
    Problem {
        mark: Some(intended_key(&p.at, kind, &p.shown())),
        ..p
    }
}

/// The row of a PGPatcher pitfall. What the export asks of it goes by this row's mark (`pbr_export::export_asks`).
pub(super) fn pitfall_row(a: pbr_export::ExportIssue) -> Problem {
    // A project-wide ask belongs to no set.
    let at = if a.set_id.is_empty() {
        At::Project
    } else {
        At::Set {
            key: a.set_key,
            id: a.set_id,
        }
    };
    let p = Problem {
        carried: true,
        ..row(Level::Warning, at, a.text, None)
    };
    kinded(p, kind::PGP_PITFALL)
}

fn share_drift(m: &AppModel, views: &[sets::SetView]) -> Vec<Problem> {
    use super::slot_paths::file_name;
    use super::txst_map::{first_by_id, slot_path_key};
    use crate::pgp::prefix::pgp_locked;
    use engine::policy::JobStatus;
    use engine::sets::{fold_id, same_id};
    use sets::{SlotFill::Borrowed, SlotKind};

    let mut out = Vec::new();
    let lines = m.active_entries();
    if !lines.iter().any(|e| !e.borrow.is_empty())
        || !views.iter().any(|v| {
            v.json
                && (!v.linked.is_empty()
                    || sets::has_slot_clear(&v.settings)
                    || (1..=sets::LAST_GAME_SLOT).any(|n| pgp_locked(&v.settings, n)))
        })
    {
        return out;
    }
    let entries = pbr_export::entries_by_set(m);
    let held = pbr_export::held_entries(m);
    let participates = |v: &sets::SetView| m.view_in_run(v) && !held(v);
    let by_id = first_by_id(views.iter().map(|v| (m.doc_id(&v.id), v)));
    let lines = first_by_id(lines.iter().map(|e| (e.id.as_str(), &e.borrow)));
    let next = |v: &sets::SetView, n| {
        let id = lines.get(&fold_id(m.doc_id(&v.id)))?.get(&n)?;
        by_id.get(&fold_id(id)).copied()
    };
    let mut nearest = HashMap::new();
    let mut walk = Vec::new();
    for a in views {
        let Some(entry) = entries.get(scope_key(a)) else {
            continue;
        };
        for (&n, &kind) in &entry.winners {
            let Some(Borrowed { from, .. }) = a.slots.get(&kind) else {
                continue;
            };
            if a.filled.contains_key(&n)
                || sets::slot_string(&a.settings, n).is_some()
                || !participates(a)
            {
                continue;
            }
            let Some(path) = entry.input.written_slot(n) else {
                continue;
            };

            // NS15 already chose the file. Stop at its owner even on a loop or a failed onward share.
            let mut lender = next(a, n);
            let mut found = None;
            while let Some(b) = lender {
                let key = (&b.id, n, from, path);
                if let Some(&known) = nearest.get(&key) {
                    found = known;
                    break;
                }
                walk.push(key);
                if let Some(other) = entries.get(scope_key(b)).filter(|_| participates(b)) {
                    let answer = other.input.written_slot(n);
                    if sets::slot_string(&b.settings, n)
                        .is_some_and(|p| slot_path_key(p) != slot_path_key(path))
                        || (answer.is_none() && pgp_locked(&b.settings, n))
                    {
                        found = Some((b, answer));
                        break;
                    }
                }
                if same_id(m.doc_id(&b.id), from) || walk.len() >= views.len() {
                    break;
                }
                lender = next(b, n);
            }
            nearest.extend(walk.drain(..).map(|key| (key, found)));
            let Some((b, answer)) = found else { continue };
            let name = &b.id;
            let short = answer.is_none_or(|p| !file_name(path).eq_ignore_ascii_case(file_name(p)));
            let display = |p| if short { file_name(p) } else { p };
            let uses = match answer {
                None => "keeps the mesh's original texture".into(),
                Some("") => "uses no texture".into(),
                Some(file) => format!("now uses {}", display(file)),
            };
            let map = a.slot_text(kind);
            let map = match kind {
                SlotKind::Rmaos => map.to_owned(),
                _ => map.to_ascii_lowercase(),
            };
            let text = format!(
                "Shares the {map} of {name} ({}), but {name} {uses}.",
                display(path)
            );
            let mark = IntendedKey {
                code: kind::SHARE_DRIFT.into(),
                subject: format!("set:{}", a.id),
                sentence: format!(
                    "slot {n}: {:?} {:?} {:?}",
                    fold_id(name),
                    slot_path_key(path),
                    answer.map(slot_path_key)
                ),
            };
            let share = b.linked.get(&n).and_then(|l| {
                let source = l.item.as_deref()?;
                let owner = by_id.get(&fold_id(l.from.as_deref()?))?;
                if l.kind != Some(kind)
                    || same_id(&owner.id, &a.id)
                    || !m.view_in_run(owner)
                    || owner.borrows_slot(n)
                    || sets::own_in_slot(&owner.slots, n)?.1 != source
                    || !matches!(m.item(source)?.job.as_ref()?.status, JobStatus::Ready)
                {
                    return None;
                }
                Some(Fix::ShareInstead {
                    item: source.into(),
                    from: owner.id.clone(),
                    kind,
                    existing: sets::BorrowOccupant::from_shown(sets::slot_shown(a, kind))?,
                    file: file_name(&l.path).into(),
                })
            });
            let at = At::Set {
                key: a.key.clone(),
                id: a.id.clone(),
            };
            out.push(Problem {
                mark: Some(mark),
                fix: Some(
                    share.unwrap_or_else(|| {
                        Fix::GoToLender(super::SetTarget::view(b), b.id.clone())
                    }),
                ),
                target: Some(SlotTarget::Slot(kind)),
                ..row(Level::Warning, at, text, None)
            });
        }
    }
    out
}

fn build_problems(m: &AppModel) -> Vec<Problem> {
    let views = sets::views(m);
    let set_at = |key: &str, id: &str| At::Set {
        key: key.into(),
        id: id.into(),
    };
    // Review E2: the Info row of a warning that is a note, for the item, set and File loops alike; `None` for a
    // problem. FC7 (CN3), controller ruling 4: a `_curves`/cavity map no recipe reads is Also export's input, not a
    // mistake, so it keeps its own row with no code and no button, ahead of the general note.
    // The class follows the job (Note JP6): GRASS-DETECT-SOURCE is a note while the written file is renormalised.
    // shortcut: matched on the shared `ALSO_ONLY` text; give the warning a reason flag if a second row needs one.
    let note_row =
        |at: &At, job: Option<&engine::policy::ResolvedJob>, w: &engine::codes::Warning| {
            if w.code == Code::PackUnusedInput && w.message.contains(engine::pack::ALSO_ONLY) {
                let text = "Read only by Also export; not written on its own".to_string();
                return Some(row(Level::Info, at.clone(), text, None));
            }
            // The code stays, so Kinds can still hide the row.
            (warning_class(job, w) == RowClass::Note)
                .then(|| row(Level::Info, at.clone(), note_sentence(w), Some(w.code)))
        };
    let mut out = vec![];
    let mut target_block = false;
    for (problem, used) in m.target_problems() {
        use engine::target_file::TargetProblem;
        target_block |= used;
        let (path, folder) = match &problem {
            TargetProblem::Broken(e) => (e.file.clone(), e.id.is_empty()),
            TargetProblem::Missing(e) => (e.file.parent().unwrap_or(&e.file).to_owned(), true),
        };
        let (TargetProblem::Broken(e) | TargetProblem::Missing(e)) = &problem;
        let file = e
            .file
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let is_type = e
            .file
            .parent()
            .and_then(|p| p.file_name())
            .is_some_and(|s| s == "types");
        let keys = if used {
            m.items
                .iter()
                .filter(|item| {
                    if !is_type {
                        return item.job.is_some();
                    }
                    let own = m
                        .project
                        .as_ref()
                        .and_then(|p| p.file_value(&item.key, "subtype"));
                    own.as_ref()
                        .and_then(|v| v.as_str())
                        .or_else(|| item.job.as_ref().map(|j| j.profile.subtype.id()))
                        == Some(e.id.as_str())
                })
                .map(|item| item.key.clone())
                .collect()
        } else {
            std::sync::Arc::default()
        };
        out.push(Problem {
            fix: Some(Fix::TargetFile {
                keys,
                file,
                path,
                folder,
                used: used && !is_type,
            }),
            ..row(
                if used { Level::Blocks } else { Level::Info },
                At::Project,
                problem.to_string(),
                None,
            )
        });
    }
    if let Some(why) = m.plan_failure.as_ref().filter(|_| !target_block) {
        out.push(Problem {
            fix: Some(Fix::ReloadTargets),
            ..row(Level::Blocks, At::Project, why.clone(), None)
        });
    }
    out.extend(choice_rows(m).iter().cloned());
    // Note FC10 (P8): an unreadable `sdc-project.toml` is a red row with Open in editor and Reload; sets stay
    // read-only until it is fixed. The row names the parser's first line; the hover has all of it.
    if let Some((path, e)) = m
        .sets_doc
        .as_ref()
        .filter(|s| s.read_only())
        .and_then(|s| Some((s.path(), s.error()?)))
    {
        let e = e
            .strip_prefix(&format!("{}: ", path.display()))
            .unwrap_or(e);
        let first = e.lines().next().unwrap_or(e);
        out.push(Problem {
            fix: Some(Fix::OpenInEditor(path.to_path_buf())),
            detail: Some(e.to_string()),
            ..row(
                Level::Blocks,
                At::Project,
                format!("sdc-project.toml cannot be read: {first}"),
                None,
            )
        });
    }
    // The block of an unusable `sdc-project.toml` is the row above.
    let told = m.sets_doc.as_ref().is_some_and(|d| d.read_only());
    let blocks = pbr_export::export_blocks(m);
    for b in blocks.iter().filter(|_| !told).cloned() {
        // A set with no files has an id and no key: the block is still its own.
        let at = if b.set_key.is_empty() && b.set_id.is_empty() {
            At::Project
        } else {
            set_at(&b.set_key, &b.set_id)
        };
        out.push(Problem {
            fix: b.fix,
            carried: true,
            ..row(Level::Blocks, at, b.text, None)
        });
    }
    // Note FC3 (GD1): the NIF edit's rows, each with its level's group. A NIF Info is a row too: it has an action.
    let nif_rows = |want: NifLevel, level: Level| {
        m.nif_problems
            .iter()
            .filter(move |n| n.level == want)
            .map(move |n| {
                let fix = Fix::ShowNifTab(n.path.clone(), n.tab, n.field, n.target.clone());
                let p = Problem {
                    fix: Some(fix),
                    ..row(level, At::Nif(n.path.clone()), n.text.clone(), None)
                };
                // the mark is of the bare text; the shape is told after it
                let mut p = kinded(p, kind::NIF_WARNING);
                if let Some(shape) = &n.shape {
                    p.text = format!("{shape}: {}", p.text);
                }
                let covers = n.several && markable(level, None);
                p.detail = covers.then(|| ONE_MARK_EVERY_SHAPE.into());
                p
            })
    };
    out.extend(nif_rows(NifLevel::Blocks, Level::Blocks));
    // A failed or refused recipe belongs to the set that makes it: its first source may be another's helper, in no set.
    let of_recipe = |i: &items::TextureItem| {
        let recipe = (i.job.as_ref())
            .is_some_and(|j| matches!(j.provenance.get("subtype"), Some(Provenance::Recipe(_))));
        let found = || m.item(&i.key).filter(|f| f.helper.is_some());
        recipe || found().is_some_and(|f| f.set_key != i.set_key)
    };
    let counts = |i: &&items::TextureItem| match &i.set_key {
        Some(set) if of_recipe(i) => m.in_run(set),
        _ => m.item_in_run(i),
    };
    let failed =
        |i: &&items::TextureItem| matches!(i.status, ItemStatus::Failed(_) | ItemStatus::Error(_));
    for i in m.items.iter().filter(failed).filter(counts) {
        let (text, also) = match &i.status {
            ItemStatus::Failed(r) => (format!("Failed: {r}"), vec![]),
            ItemStatus::Error(cs0) => {
                // Note PY7: the engine's text names the two files of an IN-DUPLICATE.
                let own = |c: Code| {
                    let mut ws = i.warnings.iter().filter(|_| c == Code::InDuplicate);
                    ws.find(|w| w.code == c).map(|w| w.message.as_str())
                };
                let cs: Vec<_> = (cs0.iter())
                    .map(|c| own(*c).unwrap_or(code_text::code_line(*c)))
                    .collect();
                (format!("Failed: {}", cs.join("; ")), cs0.clone())
            }
            _ => continue,
        };
        // Note NW5: a failed recipe and another set's helper can share one key, and the key index holds the helper, so a
        // click on the texture would open that one. The row then points at the recipe's own set and names the file.
        let shadowed = i.set_key.as_ref().filter(|s| {
            m.item(&i.key)
                .is_some_and(|found| found.set_key.as_ref() != Some(*s))
        });
        let (at, text) = match shadowed.and_then(|s| views.iter().find(|v| v.key == **s)) {
            Some(v) => (set_at(&v.key, &v.id), format!("{}: {text}", i.key)),
            None => (At::Texture(i.key.clone()), text),
        };
        out.push(Problem {
            also,
            ..row(Level::Blocks, at, text, None)
        });
    }
    for i in m
        .items
        .iter()
        .filter(|i| i.status == ItemStatus::NeedsDecision && m.item_in_run(i))
    {
        // Note FM35: the alpha question is one line on the type it opens on.
        let alpha = items::alpha_asked(i).map(code_text::alpha_confirm_text);
        // Note NC5: FMT-BC6H-SOURCE's own message names the source's depth or alpha, which its sentence cannot; the row
        // shows it and carries the code, so its Go to opens the Format row (`FIX_FIELDS`).
        let own = |c: Code| {
            (c == Code::FmtBc6hSource)
                .then(|| i.warnings.iter().find(|w| w.code == c))
                .flatten()
                .map(|w| w.message.clone())
        };
        let parts: Vec<String> = i
            .decisions
            .iter()
            .map(|d| match d {
                Decision::Subtype { .. } => "type".into(),
                Decision::AlphaMeaning => alpha.clone().unwrap_or_else(|| "alpha".into()),
                Decision::NotACubeSource => {
                    format!("not a cube source ({})", engine::cube::plan::CUBE_SOURCES)
                }
                // Note FB8: the sentence names the action; the code is on the hover.
                Decision::Acknowledge(c) => {
                    own(*c).unwrap_or_else(|| code_text::code_line(*c).into())
                }
                Decision::Change(c) => own(*c).unwrap_or_else(|| code_text::change_line(*c).into()),
            })
            .collect();
        let code = i.decisions.iter().find_map(|d| match d {
            Decision::Acknowledge(c) | Decision::Change(c) if own(*c).is_some() => Some(*c),
            _ => None,
        });
        let mut also: Vec<Code> = i
            .decisions
            .iter()
            .filter_map(|d| match d {
                Decision::Acknowledge(c) | Decision::Change(c) => Some(*c),
                _ => None,
            })
            .filter(|c| Some(*c) != code)
            .collect();
        // The alpha line answers LOSS-ALPHA-DATA too; the hover still names it.
        if alpha.is_some() && i.warnings.iter().any(|w| w.code == Code::LossAlphaData) {
            also.push(Code::LossAlphaData);
        }
        let text = match (&alpha, parts.len()) {
            (Some(line), 1) => line.clone(),
            _ => format!("Undecided: {}", parts.join(". ")),
        };
        let suggested = i.decisions.iter().find_map(|d| match d {
            Decision::Subtype { suggested } => *suggested,
            _ => None,
        });
        out.push(Problem {
            also,
            suggested,
            ..row(Level::Decide, At::Texture(i.key.clone()), text, code)
        });
    }
    out.extend((pbr_export::pitfall_asks(m).iter().cloned()).map(pitfall_row));
    for i in m
        .items
        .iter()
        .filter(|i| i.status != ItemStatus::NeedsDecision && m.item_in_run(i))
    {
        // A refused output's IN-DUPLICATE is its Failed row above.
        let refused = matches!(i.status, ItemStatus::Error(_));
        for w in (i.warnings.iter())
            .filter(|w| makes_a_row(w) && !(refused && w.code == Code::InDuplicate))
        {
            let at = At::Texture(i.key.clone());
            if let Some(p) = note_row(&at, i.job.as_ref(), w) {
                out.push(p);
                continue;
            }
            // Note DP: a short normal's row rebuilds Z in place. Review E10: the table's other item fixes.
            let k = || i.key.clone();
            let fix = match w.code {
                Code::ChanNormalLength => Some(Fix::RebuildZ(k())),
                Code::AlphaParallaxNoAlpha => Some(Fix::ParallaxOff(k())),
                // Note PP: a packed normal's type is not its entry's to set.
                Code::SugContradiction
                    if (i.job.as_ref()).is_none_or(|j| packed_flow(j).is_none()) =>
                {
                    Some(Fix::SetType(k()))
                }
                // Owner A1-4: both rows sit on the planned packed key.
                // Only where a recipe is written on the entries: a project or preset value is out of its reach.
                Code::PackRecipeConflict | Code::PackRecipeUnbuildable
                    if m.recipe_written(&i.key) =>
                {
                    Some(Fix::ClearRecipe(k()))
                }
                _ => None,
            };
            // A job-dependent sentence (A3) keeps the engine's message on the hover.
            let text = warning_text(i.job.as_ref(), w);
            let detail = (text != w.message).then(|| w.message.clone());
            out.push(Problem {
                fix,
                detail,
                ..row(Level::Warning, at, text.into_owned(), Some(w.code))
            });
        }
    }
    let unused = sets::borrowed_unused(m);
    let index = std::cell::OnceCell::new();
    let index = || index.get_or_init(|| m.view_index()).clone();
    // Note HF10: rows of the sets the export writes, and of no other.
    let in_run: Vec<&sets::SetView> = views.iter().filter(|v| m.view_in_run(v)).collect();
    for &v in &in_run {
        for w in sets::all_set_warnings(v, &unused).filter(|w| makes_a_row(w)) {
            let at = set_at(&v.key, &v.id);
            if w.code == Code::SetSlotBorrowedUnused {
                let target = sets::SlotKind::ALL
                    .into_iter()
                    .find(|k| Some(k.suffix()) == w.data["kind"].as_str())
                    .map(SlotTarget::Slot);
                out.push(Problem {
                    target,
                    mark: Some(borrowed_mark_key(&at, w)),
                    detail: Some(code_text::borrowed_detail(w)),
                    ..row(Level::Warning, at, w.message.clone(), Some(w.code))
                });
                continue;
            }
            let shader = || Some(Fix::ChangeShader(v.id.clone()));
            // Review E2: SHADER-EXTRA-MAP arrives here. Note PW: for the member the warning names, the type the shader
            // reads there, or Remove from set where it names none, then Change shader…; with no such member, Change
            // shader… alone.
            if let Some(p) = note_row(&at, None, w) {
                // Go to set outlines the member's row (review E10).
                let (fix, second_fix, target) = match w.code {
                    Code::ShaderExtraMap => {
                        let member = w.data.get("member").and_then(|x| x.as_str()).unwrap_or("");
                        // Owner A1-7: a packed output with a written recipe offers Clear recipe, then Change shader….
                        if let Some(k) = extra_map_recipe_key(m, v, member) {
                            (
                                Some(Fix::ClearRecipe(k.clone())),
                                shader(),
                                Some(SlotTarget::Item(k)),
                            )
                        } else {
                            match extra_member(m, v, w) {
                                Some(item) => (
                                    Some(match sets::expected_type(m, v, &item) {
                                        Some(st) => change_type(m, &item, st, &index),
                                        None => Fix::RemoveMember {
                                            set_id: v.id.clone(),
                                            item: item.clone(),
                                        },
                                    }),
                                    shader(),
                                    Some(SlotTarget::Item(item)),
                                ),
                                // A packed output is skipped by `extra_member`: Change shader… alone, and Go to
                                // set still outlines its row, whichever packed output it is (final wave Group 3).
                                None => (
                                    shader(),
                                    None,
                                    packed_member_key(m, v, member).map(SlotTarget::Item),
                                ),
                            }
                        }
                    }
                    _ => (None, None, None),
                };
                out.push(Problem {
                    fix,
                    second_fix,
                    target,
                    ..p
                });
                continue;
            }
            let fix = match w.code {
                Code::ShaderUnavailable | Code::ShaderMissingMap => shader(),
                _ => None,
            };
            // Review E10: Go to set outlines the slot the missing map goes in.
            let target = match w.code {
                Code::ShaderMissingMap if v.is_group() => w.data["group_slot"]
                    .as_u64()
                    .and_then(|i| usize::try_from(i).ok())
                    .and_then(|i| v.group_kind(i))
                    .map(SlotTarget::Slot),
                Code::ShaderMissingMap => w.data["map"]
                    .as_str()
                    .and_then(sets::slot_for_shader_map)
                    .map(SlotTarget::Slot),
                // No producer reaches this today: the engine raises the code only from the Also export planner, and set
                // rows come only from the main plan's set warnings. Kept so such a row lands on the Diffuse slot.
                Code::DeriveNoAlbedo => Some(SlotTarget::Slot(sets::SlotKind::Diffuse)),
                _ => None,
            };
            out.push(Problem {
                fix,
                target,
                ..row(Level::Warning, at, w.message.clone(), Some(w.code))
            });
        }
    }
    // Note DU3: a set entry that matches no file, with its removal as the fix.
    for v in &in_run {
        for miss in &v.missing {
            let text = match miss {
                sets::Missing::NoFilesLeft => "No texture of this set is left in the folder".into(),
                _ => format!("No file matches {}", miss.text()),
            };
            let p = Problem {
                fix: Some(Fix::RemoveMissing(miss.clone())),
                ..row(Level::Warning, set_at(&v.key, &v.id), text, None)
            };
            out.push(kinded(p, kind::SET_MISSING_ENTRY));
        }
    }
    for v in &in_run {
        for (n, l) in &v.linked {
            let Some(why) = &l.broken else { continue };
            let p = Problem {
                fix: Some(Fix::Unlink(v.id.clone(), *n, v.locks.contains(n))),
                target: l.row.map(SlotTarget::Slot),
                ..row(
                    Level::Warning,
                    set_at(&v.key, &v.id),
                    format!(
                        "Slot {n} is linked to a texture that is not written: {why}. The set is left out of the PGPatcher JSON."
                    ),
                    None,
                )
            };
            out.push(kinded(p, kind::SLOT_LINK_GONE));
        }
    }
    let drift = super::cached(
        m,
        |c| {
            c.share_drift
                .as_ref()
                .filter(|(r, _)| *r == m.evidence_rev)
                .map(|(_, p)| p.clone())
        },
        |c, p| c.share_drift = Some((m.evidence_rev, p)),
        || Arc::new(share_drift(m, &views)),
    );
    out.extend(drift.iter().cloned());
    let hints = super::slot_paths::path_hints(m);
    // A set the export leaves out keeps these rows: they say what the game will miss, and only their question goes.
    for v in views.iter() {
        let of_set = hints.get(&v.id).into_iter().flatten();
        for (n, h) in of_set {
            let (Some(l), Some(text)) = (v.linked.get(n), h.problem(*n)) else {
                continue;
            };
            let at = set_at(&v.key, &v.id);
            // By the slot and its path: another scan, or none, changes the sentence and not what was answered.
            let mark = slot_path_mark(&v.id, *n, &h.stored);
            let missing = matches!(h.state, super::slot_paths::PathState::Missing(_));
            out.push(Problem {
                mark: Some(mark),
                question: missing && m.view_in_run(v) && super::slot_paths::asks(m, &v.id, *n),
                fix: Some(Fix::UsePath(
                    v.id.clone(),
                    *n,
                    h.clone(),
                    v.locks.contains(n),
                )),
                target: l.row.map(SlotTarget::Slot),
                ..row(Level::Warning, at, text, None)
            });
        }
    }
    // Note HG: a mapped set whose record's winning copy now names other paths than the stored ones.
    for v in in_run.iter().filter(|v| !m.record_ignored(v)) {
        let Some(map) = v.txst.as_ref().filter(|t| !t.is_base()) else {
            continue;
        };
        if m.record_of(map).is_some_and(|r| r.slots != map.slots) {
            let p = Problem {
                fix: Some(Fix::UseRecordPaths(v.id.clone())),
                ..row(
                    Level::Warning,
                    set_at(&v.key, &v.id),
                    format!("Record {} changed", map.edid),
                    None,
                )
            };
            out.push(kinded(p, kind::RECORD_CHANGED));
        }
    }
    // Note GI (X4): an XPMF pbr profile's exact EDID with no PBRMaterialObjects JSON from this project.
    for (key, id, edid) in super::xpmf_json::skipped_edids(m) {
        let p = Problem {
            detail: Some(super::xpmf_json::SKIP_HOVER.into()),
            ..row(
                Level::Warning,
                set_at(&key, &id),
                format!("XPMF skips {edid}: no PBRMaterialObjects JSON from this project"),
                None,
            )
        };
        out.push(kinded(p, kind::XPMF_SKIP));
    }
    // Advanced skin: a set that writes no `.csskin.json`, or leaves a texture out of it.
    for (id, key, why) in super::cs_skin_json::skin_json_plan(m).1 {
        use super::cs_skin_json::SkinSkip;
        let text = match why {
            SkinSkip::NoDiffuse => {
                "Advanced skin needs a diffuse in its set; no .csskin.json is written.".into()
            }
            SkinSkip::BorrowedDiffuse { host } => format!(
                "Uses {host}'s diffuse, so its material comes from {host}'s skin card; no .csskin.json is written for this set."
            ),
            SkinSkip::HostNotSkin { host } => format!(
                "{host} owns this diffuse but is not an Advanced skin set; no .csskin.json is written."
            ),
            SkinSkip::HostMissing { slot, host } => format!(
                "The {slot} texture borrowed from {host} is not exported by {host}; it is left out of the .csskin.json."
            ),
        };
        out.push(kinded(
            row(Level::Warning, set_at(&key, &id), text, None),
            kind::SKIN_SKIP,
        ));
    }
    // Note OR1: also after a scan that did not finish, since picks come from the evidence it left.
    if !views.is_empty() && !m.scan_running && m.records_unknown() {
        let text = SCAN_INCOMPLETE_ROW.into();
        out.push(row(Level::Warning, At::Project, text, None));
    }
    if let Some(w) = &m.layout_warning {
        out.push(row(
            Level::Warning,
            At::Project,
            w.message.clone(),
            Some(w.code),
        ));
    }
    // Note FC3 (Y4): an entry of the folder the plan could not read, with its folder to open.
    for w in &m.unreadable {
        // The row shows one fixed sentence, so the mark names the entry: below the project, since sdc-project.toml
        // travels with the mod, and without the error, whose text follows the Windows language.
        let path = unreadable_path(&w.message).unwrap_or(&w.message);
        let path = match &m.root {
            Some(r) => path.replace(&*r.to_string_lossy(), ""),
            None => path.to_string(),
        };
        let mark = IntendedKey {
            code: w.code.as_str().into(),
            subject: "project".into(),
            sentence: path.replace('\\', "/"),
        };
        out.push(Problem {
            mark: Some(mark),
            fix: unreadable_folder(&w.message).map(Fix::OpenFolder),
            ..row(Level::Warning, At::Project, w.message.clone(), Some(w.code))
        });
    }
    // Note FC10 (item 27): a project file with the read-only flag, which a save cannot replace.
    for p in &m.read_only_flags {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        let flag = Problem {
            fix: Some(Fix::ClearReadOnly(p.clone())),
            ..row(
                Level::Warning,
                At::Project,
                format!("{name} is read-only: changes cannot be saved"),
                None,
            )
        };
        out.push(kinded(flag, kind::READ_ONLY_FLAG));
    }
    // Note FC10 (T8): a user preset skipped because another preset already declares its suffix aliases. Note FC14:
    // the skipped one is whichever loads second, the original or its copy, so the row names both. Ruling FR-b: any
    // other skipped file gets a row with its reason and Open folder.
    for (file, reason) in &m.skipped_user_presets {
        // Review E2 (planner's table): marked under the engine code these rows stand for.
        let skipped = kind::CFG_PRESET_SKIPPED;
        if let Some((id, other)) = alias_clash(reason) {
            let p = Problem {
                fix: Some(Fix::RemoveAliases(PathBuf::from(file), id.to_string())),
                detail: Some(format!("{file}: {reason}")),
                ..row(
                    Level::Warning,
                    At::Project,
                    format!("Preset {id} was skipped: it clashes with {other} on aliases"),
                    None,
                )
            };
            out.push(kinded(p, skipped));
            continue;
        }
        let path = Path::new(file);
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let p = Problem {
            fix: path.parent().map(|p| Fix::OpenFolder(p.to_path_buf())),
            detail: Some(format!("{file}: {reason}")),
            ..row(
                Level::Warning,
                At::Project,
                format!("Preset file {name} was skipped: {}", first_line(reason)),
                None,
            )
        };
        out.push(kinded(p, skipped));
    }
    // Note PV: no code, since a coded row shows the code's sentence. Two of them can read alike, so the mark names the
    // place, not the sentence, and by the kind of file, not its path: sdc-project.toml travels with the mod.
    for s in m.skipped_settings().iter().filter(|s| !s.is_open()) {
        let place = match s.origin {
            Origin::User => serde_json::json!(["user config", s.path]),
            Origin::Project => serde_json::json!(["project", s.path]),
            Origin::Preset => match preset_of(m, s) {
                Some(id) => serde_json::json!(["preset", id, s.path]),
                None => serde_json::json!(["preset file", file_name(s), s.path]),
            },
        };
        // Exact, not `intended_key`'s sentence: two preset ids can differ only in spaces.
        let mark = IntendedKey {
            code: kind::CFG_SKIPPED.into(),
            subject: "project".into(),
            sentence: place.to_string(),
        };
        let text = s.text_in(&short_name(m, s));
        out.push(Problem {
            mark: Some(mark),
            detail: Some(full_path(m, s).display().to_string()),
            ..row(Level::Warning, At::Project, text, None)
        });
    }
    out.extend(nif_rows(NifLevel::Warning, Level::Warning));
    // Artist checks (DECISIONS Note CL): listed, never "ready"-changing. CHK-GREEN-GUESS, the one Info result, is a
    // row too, since it has an action (Note FC3, CL5).
    let check_row = |w: &engine::codes::Warning| makes_a_row(w) || w.code == Code::ChkGreenGuess;
    for i in m
        .items
        .iter()
        .filter(|i| i.status != ItemStatus::NeedsDecision && m.item_in_run(i))
    {
        for w in m.check_warnings(&i.key).iter().filter(|w| check_row(w)) {
            let at = At::Texture(i.key.clone());
            // Review E10: CHK-Z-SIGN's sentence names Rebuild Z.
            let fix = match w.code {
                Code::ChkGreenGuess => Some(Fix::TreatAsOpenGl(i.key.clone())),
                Code::ChkZSign => Some(Fix::RebuildZ(i.key.clone())),
                _ => None,
            };
            out.push(Problem {
                fix,
                ..row(Level::Check, at, w.message.clone(), Some(w.code))
            });
        }
    }
    for v in &in_run {
        for w in m
            .set_check_warnings(&v.key)
            .iter()
            .filter(|w| makes_a_row(w))
        {
            let at = set_at(&v.key, &v.id);
            out.push(row(Level::Check, at, w.message.clone(), Some(w.code)));
        }
    }
    // Rows only count once the export has ended: `revision` bumps on every engine event (R9).
    if m.export.running.is_none() {
        // K2: an engine CHK-* row is a check row and follows its switch. The switches are not in `ProblemsKey`:
        // a switch change reaches this build through `refresh_checks`' `rows_changed()`.
        let on = &m.settings.checks;
        // Note FC3 (CN67): the DERIVE result the user acts on is a Warning row that opens the report; the other
        // Info results stay on the row's hover (P11).
        let file_row =
            |w: &engine::codes::Warning| makes_a_row(w) || w.code == Code::DeriveNifSuggest;
        // Note DP4: the live item row is the current truth and carries the fix, so a same-code copy of it from
        // the last export is dropped. Only when the job maps to exactly one item (None = several share a job_key).
        // Built once, and only when some export row has a listed warning (no per-row scan of all items).
        let live_of = live_items(m);
        for r in &m.export.rows {
            if !r.warnings.iter().any(file_row) {
                continue;
            }
            let live = live_of(r);
            for w in r.warnings.iter().filter(|w| file_row(w)) {
                if live.is_some_and(|i| {
                    i.status != ItemStatus::NeedsDecision
                        && i.warnings.iter().any(|x| x.code == w.code)
                }) {
                    continue;
                }
                let level = match checks::check_of(w.code) {
                    Some(c) if !checks::switch_on(on, c) => continue,
                    Some(_) => Level::Check,
                    None => Level::Warning,
                };
                let at = file_at(r);
                // Review E25: with Rebuild Z now on, the file on disk is still short until the next export rewrites
                // it, so the row is a queued note with no button (the engine never raises it with Rebuild Z on).
                let rebuilt = live
                    .and_then(|i| i.job.as_ref())
                    .is_some_and(|j| j.profile.channels.reconstruct_z);
                if w.code == Code::ChanNormalLength && rebuilt {
                    let text = QUEUED_REBUILD_Z.to_string();
                    out.push(row(Level::Queued, at, text, Some(w.code)));
                    continue;
                }
                let fix = match w.code {
                    Code::ChanNormalLength => live.map(|i| Fix::RebuildZ(i.key.clone())),
                    _ => None,
                };
                // Review E2: a note from the last export gets the same row as a live one.
                if let Some(p) = note_row(&at, live.and_then(|i| i.job.as_ref()), w) {
                    out.push(p);
                    continue;
                }
                // The suggested NIF values are the engine message; the row shows the sentence, the hover the values.
                // A job-dependent sentence (A3) keeps the engine's message on the hover too.
                let text = warning_text(live.and_then(|i| i.job.as_ref()), w);
                let detail = (w.code == Code::DeriveNifSuggest || text != w.message)
                    .then(|| w.message.clone());
                out.push(Problem {
                    fix,
                    detail,
                    ..row(level, at, text.into_owned(), Some(w.code))
                });
            }
        }
    }
    // Note FC3 (R-fills-2, Z11): what an edit removed is an Info row, with Undo while that edit is the last step.
    let undo = |step: u64| (step == m.history.pushes && m.can_undo()).then_some(Fix::UndoLast);
    for (k, note) in &m.dropped_fills {
        out.push(Problem {
            fix: undo(m.dropped_fills_step),
            ..row(Level::Info, At::Texture(k.clone()), note.clone(), None)
        });
    }
    // One row per texture the cleanup touched (the note's hover list before FC3).
    for line in m.encoding_note.iter().flat_map(|(_, all)| all.lines()) {
        out.push(Problem {
            fix: undo(m.encoding_note_step),
            ..row(Level::Info, At::Project, line.to_string(), None)
        });
    }
    // Note NC5 (P1): one row per texture a preset switch kept on its format, with Undo while that step is on top. Note
    // NC13: only while the file's own format and tag are still the pinned pair, so a hand change drops its row (the
    // cache keys on the project document's revision).
    for (k, line, pinned) in m.pin_note.iter().flat_map(|(lines, _)| lines) {
        if !m
            .project
            .as_ref()
            .is_some_and(|p| still_pinned(p, k, *pinned))
        {
            continue;
        }
        out.push(Problem {
            fix: m.pin_note.as_ref().and_then(|n| undo(n.1)),
            ..row(Level::Info, At::Texture(k.clone()), line.clone(), None)
        });
    }
    // Note FC1: what the plan decided on its own and the project now records, one row with every texture on hover.
    if let Some(a) = &m.auto_note {
        out.push(Problem {
            fix: a.step.and_then(undo),
            detail: Some(a.lines.join("\n")),
            ..row(Level::Info, At::Project, a.text.clone(), None)
        });
    }
    // Fuzz-8: the sets the open switched off Advanced Skin, one row with each file on hover; its step is a real undo
    // step, so the row keeps Undo while the step is on top.
    if let Some(a) = &m.fuzz_note {
        out.push(Problem {
            fix: undo(a.step),
            detail: Some(a.lines.join("\n")),
            ..row(Level::Info, At::Project, a.text.clone(), None)
        });
    }
    if let Some(text) = &m.skipped_sources {
        out.push(row(Level::Info, At::Project, text.clone(), None));
    }
    // Note JI6: the `[files]` entries that name no file, checked by the last full plan in its mode (`m.target`); one
    // row with every entry on hover.
    if !m.unmatched_keys.is_empty() {
        let keys = m.unmatched_keys.clone();
        let mode = m.planned_mode_name();
        let text = match keys.len() {
            1 => format!("1 saved setting names no file in this mode ({mode})"),
            n => format!("{n} saved settings name no file in this mode ({mode})"),
        };
        out.push(Problem {
            detail: Some(keys.join("\n")),
            fix: Some(Fix::RemoveUnmatched(keys)),
            ..row(Level::Info, At::Project, text, Some(Code::CfgFileUnmatched))
        });
    }
    // Note FC10: hand remedies with a button. X10/X3: a diffuse shaped like complex grass that nothing tags as grass
    // (no GRAS record names it). BQ15: an OpenEXR whose varying alpha divided its colour on load.
    for i in &m.items {
        let (Some(j), Some(a)) = (&i.job, &i.analysis) else {
            continue;
        };
        let at = || At::Texture(i.key.clone());
        if j.profile.subtype == engine::config::Subtype::Diffuse
            && engine::grass::looks_like_grass(a)
            && m.type_mode()
                .lock(engine::config::Subtype::ComplexGrass)
                .is_none()
        {
            out.push(Problem {
                fix: Some(Fix::TagAsGrass(i.key.clone())),
                detail: Some(
                    match m.records_unknown() || m.known.plugins_unread || m.full_plan_pending() {
                        false => TAG_AS_GRASS_HOVER.into(),
                        true => TAG_AS_GRASS_HOVER_UNREAD.into(),
                    },
                ),
                ..row(
                    Level::Info,
                    at(),
                    "Looks like complex grass, but is not tagged as grass".into(),
                    None,
                )
            });
        }
        let exr = i
            .input
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exr"));
        if exr && a.alpha == engine::presets::AlphaContent::Varying && !j.profile.alpha.exr_straight
        {
            out.push(Problem {
                fix: Some(Fix::StraightAlpha(i.key.clone())),
                detail: Some(STRAIGHT_ALPHA_HOVER.into()),
                ..row(
                    Level::Info,
                    at(),
                    "Colour divided by alpha on load (premultiplied EXR)".into(),
                    None,
                )
            });
        }
    }
    for (k, table) in super::shared_alpha::rows(m, &views) {
        let Some(i) = m.item(&k) else { continue };
        out.push(Problem {
            fix: Some(Fix::KeepAlpha {
                table,
                name: keep_alpha_name(&k),
            }),
            detail: Some(KEEP_ALPHA_HOVER.into()),
            ..row(
                Level::Info,
                At::Texture(k),
                format!(
                    "{} is shared with a regular set, which reads its alpha as specular; its alpha is not kept",
                    i.name
                ),
                None,
            )
        });
    }
    // Note FC10 (CV8): a stored empty `match{n}` (n >= 2; `match1 = ""` turns the diffuse match off) matches nothing.
    for v in views.iter() {
        for n in 2..=8u8 {
            if v.settings.get(&format!("match{n}"))
                == Some(&serde_json::Value::String(String::new()))
            {
                out.push(Problem {
                    fix: Some(Fix::RemoveMatch(v.id.clone(), n)),
                    ..row(
                        Level::Info,
                        set_at(&v.key, &v.id),
                        format!("match{n} is empty and matches nothing"),
                        None,
                    )
                });
            }
        }
    }
    // Note HG: a mapped set whose record is in no winning copy of a non-empty scan; the mapping and paths stay. An
    // empty scan says nothing (a scan that has not run is not a record that went away).
    if !m.known.records.is_empty() {
        for v in in_run.iter().filter(|v| !m.record_ignored(v)) {
            let Some(map) = v
                .txst
                .as_ref()
                .filter(|t| !t.is_base() && m.record_of(t).is_none())
            else {
                continue;
            };
            out.push(row(
                Level::Info,
                set_at(&v.key, &v.id),
                format!(
                    "Record {} isn't in the latest scan; its stored paths stay",
                    map.edid
                ),
                None,
            ));
        }
    }
    // Note HL6: missing links are Info rows and still export; conflicts stay Warning.
    for (v, replaced) in views.iter().zip(m.target_replaces(&views)) {
        let at = || set_at(&v.key, &v.id);
        // `v.json` ignores the target (a PBR pick with a filled slot); `pgp_written` is the export's own test.
        if m.pgp_written(v) {
            // Ruling 3b-F9: the row promises what the written entry does, so it reads `writes_entry` (a typed match
            // that matches nothing writes no entry, and the mesh keeps nothing).
            if let Some(path) =
                pbr_export::no_albedo_slot1(v).filter(|_| pbr_export::writes_entry(m, v))
            {
                out.push(row(
                    Level::Info,
                    at(),
                    NO_ALBEDO_KEEPS.replace("{path}", &path),
                    None,
                ));
            }
            if let Some(s @ StaticsStatus::Unused) = m.statics_status(v) {
                out.push(row(Level::Info, at(), statics_text(&s), None));
            }
        }
        if v.cs_block(Kind::Txst).is_some()
            && !m.records_unknown()
            && set_key(v)
                .and_then(|k| m.scan_facts(&k).ok())
                .is_some_and(|f| !f.plugins_unread && f.txst_edids.is_empty())
        {
            out.push(row(Level::Info, at(), NO_TXST_USES.into(), None));
        }
        for f in replaced {
            out.push(row(
                Level::Info,
                at(),
                REPLACES_TARGET.replace("{file}", &f),
                None,
            ));
        }
    }
    out.extend(nif_rows(NifLevel::Info, Level::Info));
    // Review E2 (controller ruling 7): each markable row's mark, by code or by the kind named above, and whether the
    // project holds it. A row that is not markable keeps none, so a stale mark never takes it out of Ready.
    let doc = m.sets_doc.as_ref();
    for p in &mut out {
        // Note OR1: one mark would cover every later scan.
        if !markable(p.level, p.code) || p.text == SCAN_INCOMPLETE_ROW {
            p.mark = None;
            continue;
        }
        if let (None, Some(c)) = (&p.mark, p.code) {
            p.mark = Some(intended_key(&p.at, c.as_str(), &p.shown()));
        }
        // A codeless row gets its kind where it is built (`kinded`); one without is a row with no Mark button.
        debug_assert!(
            p.mark.is_some(),
            "a markable row with no kind: {:?}",
            p.text
        );
        p.intended = doc
            .zip(p.mark.as_ref())
            .is_some_and(|(d, k)| d.is_intended(k));
    }
    out
}

/// Note NC13: `key`'s own `[files]` format and tag are still `pinned`, the pair a preset switch wrote there.
fn still_pinned(
    p: &crate::project::ProjectDoc,
    key: &str,
    (format, tag): (engine::config::Format, engine::config::ColorTag),
) -> bool {
    let own = |field| p.effective_value(key, field);
    own("format").and_then(|v| serde_json::from_value(v).ok()) == Some(format)
        && own("color.tag").and_then(|v| serde_json::from_value(v).ok()) == Some(tag)
}

/// Note PW: the `Fix::ChangeType` of `item`, named by its key: two sets can hold a file of the same name.
fn change_type(
    m: &AppModel,
    item: &str,
    to: engine::config::Subtype,
    index: &dyn Fn() -> Arc<super::pbr_follow::ViewIndex>,
) -> Fix {
    let text = format!("Change type to {}", super::labels::subtype_name(to));
    Fix::ChangeType {
        name: format!("{text}: {item}"),
        off: m.type_change_off(item, Some(to), index),
        item: item.to_string(),
        to,
        text,
    }
}

/// Review E10: the key of `v`'s member that a SHADER-EXTRA-MAP's `data.member` names.
/// The engine writes the member's output file name (`engine::api` `shader_members`); a source file name is matched too.
/// Of several members with that name, the one the shader doesn't read; `None` where that still leaves more than one.
/// A packed output is skipped: it cannot leave its set (controller ruling, 2026-11-18).
fn extra_member(m: &AppModel, v: &sets::SetView, w: &engine::codes::Warning) -> Option<String> {
    let name = w.data.get("member")?.as_str()?;
    let output = |i: &items::TextureItem| {
        let job = i.job.as_ref();
        job.is_some_and(|j| j.output.file_name().is_some_and(|f| f == name))
    };
    let named = || {
        let items = v.members.iter().filter_map(|k| m.item(k));
        items.filter(|i| {
            i.kind != items::ItemKind::Packed
                && (i.name == name
                    || output(i)
                    || i.kept_map.as_ref().is_some_and(|map| map.name == name))
        })
    };
    only(named()).or_else(|| {
        let spec = v.shader.as_ref()?.shader.builtin()?.spec_for(m.target);
        only(named().filter(|i| {
            let job;
            let map = if let Some(kept) = &i.kept_map {
                kept
            } else {
                if i.kept_dds() {
                    return false;
                }
                job = engine::shader::MemberMap {
                    name: String::new(),
                    subtype: i.job.as_ref().map(|j| j.profile.subtype),
                    suffix: sets::read_suffix(m, &i.key),
                };
                &job
            };
            engine::shader::assign(spec, std::slice::from_ref(map))[0].is_none()
        }))
    })
}

/// The key of the one item `found` gives.
fn only<'a>(mut found: impl Iterator<Item = &'a items::TextureItem>) -> Option<String> {
    let first = found.next()?;
    found.next().is_none().then(|| first.key.clone())
}

/// Owner A1-7: the key of `v`'s packed output (the Rmaos slot's own item) whose output file name is `member`, with
/// no condition on the recipe.
fn packed_output_key(m: &AppModel, v: &sets::SetView, member: &str) -> Option<String> {
    let Some(sets::SlotFill::Own { item: k }) = v.slots.get(&sets::SlotKind::Rmaos) else {
        return None;
    };
    let named = m
        .item(k)?
        .job
        .as_ref()?
        .output
        .file_name()
        .is_some_and(|f| f == member);
    named.then(|| k.clone())
}

/// The key of `v`'s packed member (any recipe: the RMAOS slot's, a complex `_m`, a parallax pack) whose output file
/// name is `member`: the Go to set target of a SHADER-EXTRA-MAP row that `extra_member` skips (final wave Group 3).
fn packed_member_key(m: &AppModel, v: &sets::SetView, member: &str) -> Option<String> {
    v.members
        .iter()
        .find(|k| {
            m.item(k).is_some_and(|i| {
                i.kind == items::ItemKind::Packed
                    && i.job
                        .as_ref()
                        .is_some_and(|j| j.output.file_name().is_some_and(|f| f == member))
            })
        })
        .cloned()
}

/// Owner A1-7: [`packed_output_key`] when a recipe is written on either packed key of that set
/// (`AppModel::recipe_written`, which is false off cs, so this is `None` there).
fn extra_map_recipe_key(m: &AppModel, v: &sets::SetView, member: &str) -> Option<String> {
    let k = packed_output_key(m, v, member)?;
    m.recipe_written(&k).then_some(k)
}

/// Note HL6: a PBR set with no albedo keeps the mesh's own diffuse at `{path}`.
pub const NO_ALBEDO_KEEPS: &str = "No albedo in this set; the mesh keeps {path}. A vanilla diffuse isn't sRGB, so it can look washed out";
/// Note HL6: an output the target mod already ships (it wins or loses by load order).
pub const REPLACES_TARGET: &str = "Replaces {file} of the target mod in the load order";

/// The hover of a `Tag as grass` row (Note FC10).
pub const TAG_AS_GRASS_HOVER: &str = "A 1:2 image whose bottom half is a normal map, as complex grass is. No grass record \
     (GRAS) of a scan names it, so it is converted as a diffuse until it is tagged. Tag as grass writes subtype = \
     \"complex_grass\" for it in sdc.toml.";
/// [`TAG_AS_GRASS_HOVER`] when the scan did not read the plugins: no grass record was looked at.
pub const TAG_AS_GRASS_HOVER_UNREAD: &str = "A 1:2 image whose bottom half is a normal map, as complex grass is. It \
     is converted as a diffuse until it is tagged. Tag as grass writes subtype = \"complex_grass\" for it in sdc.toml.";
/// The row while the latest scan has no complete results (Note OR1).
pub const SCAN_INCOMPLETE_ROW: &str = "The latest mod scan has no complete results: automatic grass, shader and alpha \
     picks and maps from texture sets can be wrong. Let the scan finish, or scan your mods again, before you export";
/// The hover of a `Straight alpha` row (Note FC10, BQ15).
pub const STRAIGHT_ALPHA_HOVER: &str = "OpenEXR stores colour multiplied by alpha, so Tessalith divides it back on \
     load. If this file's colour is not premultiplied (straight alpha), Straight alpha reads it as stored \
     (alpha.exr_straight = true).";
#[cfg(feature = "test-hooks")]
thread_local! {
    pub static KEEP_ALPHA_NAMES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn keep_alpha_name(key: &str) -> String {
    #[cfg(feature = "test-hooks")]
    KEEP_ALPHA_NAMES.set(KEEP_ALPHA_NAMES.get() + 1);
    format!("Keep alpha for {key}")
}

/// Note JS7: the hover of a Keep alpha row.
pub const KEEP_ALPHA_HOVER: &str =
    "Write alpha.policy = \"data\" for this normal in sdc.toml, so the regular set's specular stays.";

/// Note FC10 (T8): `(id, other)` of a CFG-PRESET-SKIPPED reason that is an alias clash.
/// shortcut: parses the engine's alias-clash text in `data.reason`; give the warning typed `data` fields (the
/// clashing preset id and the other) when a second reader needs them (Note NU3).
fn alias_clash(reason: &str) -> Option<(&str, &str)> {
    let (id, rest) = reason
        .split_once("preset '")?
        .1
        .split_once("': suffix alias '")?;
    let other = rest
        .split_once("is already declared by preset '")?
        .1
        .strip_suffix('\'')?;
    Some((id, other))
}

/// The first line of a message; a removed-key list has one key per line (ruling FR-a).
pub(crate) fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or(s)
}

/// The folder that holds an IN-UNREADABLE entry: the engine writes `skipped: <path>: <error>` (engine `api/prepare.rs`,
/// `discover.rs`), with no `data` field.
/// shortcut: parses the IN-UNREADABLE message; switch to `w.data` once the engine puts the path there (Note NU3).
fn unreadable_folder(message: &str) -> Option<PathBuf> {
    Path::new(unreadable_path(message)?)
        .parent()
        .map(PathBuf::from)
}

fn unreadable_path(message: &str) -> Option<&str> {
    let rest = message.strip_prefix("skipped: ")?;
    // A drive's `C:\` has no space after its colon; the error's separator does.
    Some(rest.split_once(": ").map_or(rest, |(p, _)| p))
}

/// The list narrowed by `f`: a set keeps its own rows and its members' rows; `Undecided` keeps the Decide rows.
/// `None` and `Set` list the worklist (`Problem::in_worklist`); `Notes` and `SetNotes` list every note.
#[cfg(feature = "test-hooks")]
pub fn filtered(m: &AppModel, f: Option<&ProblemsFilter>) -> Arc<Vec<Problem>> {
    filtered_by(m, f, NameKind::Filter)
}

pub(crate) fn filtered_by(
    m: &AppModel,
    f: Option<&ProblemsFilter>,
    kind: NameKind,
) -> Arc<Vec<Problem>> {
    #[cfg(feature = "test-hooks")]
    m.filter_builds.set(m.filter_builds.get() + 1);
    let all = problems(m);
    Arc::new(match f {
        None => worklist(&all, &|_| true),
        Some(ProblemsFilter::Notes) => all.iter().filter(|p| p.is_note()).cloned().collect(),
        Some(ProblemsFilter::SetNotes(k)) => {
            let s = scope(m, k, kind);
            all.iter()
                .filter(|p| p.is_note() && in_set(p, &s))
                .cloned()
                .collect()
        }
        Some(ProblemsFilter::Undecided) => all
            .iter()
            .filter(|p| p.level == Level::Decide)
            .cloned()
            .collect(),
        Some(ProblemsFilter::Checks) => {
            all.iter().filter(|p| counts_as_check(p)).cloned().collect()
        }
        Some(ProblemsFilter::Set(k)) => {
            let s = scope(m, k, kind);
            worklist(&all, &|p| in_set(p, &s))
        }
        Some(ProblemsFilter::SetChecks(k)) => {
            let s = scope(m, k, kind);
            all.iter()
                .filter(|p| counts_as_check(p) && in_set(p, &s))
                .cloned()
                .collect()
        }
    })
}

/// Review E2 (rule 1.2, controller ruling 5): one worklist of the `keep` rows, the problem rows, then the notes with a
/// button, each group in build order.
fn worklist(all: &[Problem], keep: &dyn Fn(&Problem) -> bool) -> Vec<Problem> {
    let (notes, rows): (Vec<&Problem>, Vec<&Problem>) = all
        .iter()
        .filter(|p| p.in_worklist() && keep(p))
        .partition(|p| p.is_note());
    rows.into_iter().chain(notes).cloned().collect()
}

/// How many of the set's own rows and members' rows pass `keep`, without cloning them. `key` is a set's scope key
/// (`scope_key`: its key, or a key-less set's id).
pub(crate) fn count_in_set(
    m: &AppModel,
    key: &str,
    kind: NameKind,
    keep: impl Fn(&Problem) -> bool,
) -> usize {
    let s = scope(m, key, kind);
    problems(m)
        .iter()
        .filter(|p| in_set(p, &s) && keep(p))
        .count()
}

/// Note JP5 (B3-16): the rows a set filter or reason list names: by key, or for a key-less set by its id; and the
/// set's member items.
struct Scope {
    key: String,
    id: Option<String>,
    members: HashSet<String>,
}

impl Scope {
    fn of(v: &sets::SetView) -> Self {
        Scope {
            key: v.key.clone(),
            id: Some(v.id.clone()),
            members: v.members.iter().cloned().collect(),
        }
    }
}

/// The view `s` names: the set with that key, else the key-less set with that id, else the set whose id matches it by
/// fold (Note BF: a keyed set's id is folded, a key-less one keeps its typed case), so a filter opened on a key-less
/// set follows it once it has a key (Note JP5), and last the key-less set whose key would be `s` (`set_key` of `root`
/// and its id, which folds the id), so a filter opened by a keyed set's key follows the set once it loses every file
/// and has no key. The key wins. `None` for the empty string.
fn view_of<'a>(
    views: &'a [sets::SetView],
    root: &Path,
    s: &str,
    kind: NameKind,
) -> Option<&'a sets::SetView> {
    view_lookup(views, root, s, kind).map(|(i, _)| &views[i])
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NameKind {
    #[default]
    Filter,
    Key,
    Id,
}

/// Returns the view index and whether the name matched a document id.
fn view_lookup(
    views: &[sets::SetView],
    root: &Path,
    s: &str,
    kind: NameKind,
) -> Option<(usize, bool)> {
    if kind != NameKind::Id && s.is_empty() {
        return None;
    }
    if kind != NameKind::Id {
        if let Some(i) = views.iter().position(|v| v.key == s) {
            return Some((i, false));
        }
    }
    if kind != NameKind::Key {
        let by_id = views
            .iter()
            .position(|v| v.key.is_empty() && v.id == s)
            .or_else(|| views.iter().position(|v| engine::sets::same_id(&v.id, s)));
        if let Some(i) = by_id {
            return Some((i, true));
        }
    }
    if kind == NameKind::Id {
        return None;
    }
    views
        .iter()
        .position(|v| v.key.is_empty() && engine::sets::set_key(root, &v.id) == s)
        .map(|i| (i, false))
}

pub(super) fn landed_index(
    views: &[sets::SetView],
    root: &Path,
    selected: &super::Selection,
) -> Option<usize> {
    use super::Selection;
    let (s, kind) = match selected {
        Selection::Set(k) => (k, NameKind::Key),
        Selection::SetId(id) => (id, NameKind::Id),
        _ => return None,
    };
    view_lookup(views, root, s, kind).map(|(i, _)| i)
}

impl AppModel {
    /// Whether the open set filter's stored value names its set by id under the plan now in place (a key-less set's
    /// id is typed by the user and may look like a key). Asked before a landing plan replaces the sets and the root,
    /// so a root change leaves such a value alone. `false` with no set filter open.
    pub(super) fn set_filter_names_an_id(&self) -> bool {
        let Some(
            ProblemsFilter::Set(k) | ProblemsFilter::SetNotes(k) | ProblemsFilter::SetChecks(k),
        ) = &self.bottom.filter
        else {
            return false;
        };
        match self.bottom.name_kind {
            NameKind::Id => true,
            NameKind::Key => false,
            NameKind::Filter => {
                view_lookup(&sets::views(self), &self.sets_root(), k, NameKind::Filter)
                    .is_some_and(|(_, by_id)| by_id)
            }
        }
    }
}

/// The set id a filter's stored scope key names, resolved as the list resolves it (`view_of`), for the filter's chip
/// (read through `cached_scope_label`); `s` itself when no set matches.
fn scope_label(m: &AppModel, s: &str, kind: NameKind) -> String {
    #[cfg(feature = "test-hooks")]
    m.scope_label_lookups.set(m.scope_label_lookups.get() + 1);
    let views = sets::views(m);
    view_of(&views, &m.sets_root(), s, kind).map_or_else(|| s.to_string(), |v| v.id.clone())
}

/// `scope_label` for the Problems chip, which is drawn every frame (final wave Group 7, ledger 253): looked up once
/// per set views build and stored key `s`. The views live in the same cache cell, which is emptied when they change.
pub(crate) fn cached_scope_label(m: &AppModel, s: &str, kind: NameKind) -> String {
    // Before the borrow: `views` writes the same cell.
    let views = sets::views(m);
    if let Some((.., l)) = m
        .view_cache()
        .borrow()
        .scope_label
        .as_ref()
        .filter(|(v, k, n, _)| Arc::ptr_eq(v, &views) && k == s && *n == kind)
    {
        return l.clone();
    }
    let l = scope_label(m, s, kind);
    m.view_cache().borrow_mut().scope_label = Some((views, s.to_string(), kind, l.clone()));
    l
}

/// `s`'s scope. A key no view holds still names its key's rows, as before; the empty string names no row.
fn scope(m: &AppModel, s: &str, kind: NameKind) -> Scope {
    let views = sets::views(m);
    match view_of(&views, &m.sets_root(), s, kind) {
        Some(v) => Scope::of(v),
        None => Scope {
            key: if kind == NameKind::Id {
                String::new()
            } else {
                s.to_string()
            },
            id: None,
            members: HashSet::new(),
        },
    }
}

/// A row of the scope: a set row by key, or for a key-less set by id (another key-less set's rows never match); a
/// texture row of a member.
fn in_set(p: &Problem, s: &Scope) -> bool {
    match &p.at {
        At::Set { key, id } if s.key.is_empty() => {
            key.is_empty() && s.id.as_deref() == Some(id.as_str())
        }
        At::Set { key, .. } => *key == s.key,
        At::Texture(t) => s.members.contains(t),
        _ => false,
    }
}

/// Review E4: one reason a set is not ready, as the set editor's first line names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason {
    /// The whole sentence: the line that draws it cuts it to its room (Note RJ14).
    pub text: String,
    pub go: ReasonGo,
}

/// Where a reason's button goes: the empty slot's **Assign…**, or the row in Problems (boxed: a `Problem` is large).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReasonGo {
    Slot(sets::SlotKind),
    Row(Box<Problem>),
}

/// Review E4: the rows of the set `key` (a set's scope key, `scope_key`: its key, or a key-less set's id) and of its
/// members that take "ready" away (the rows `set_ready` reads), hidden kinds included, in list order. A missing map
/// whose slot the set editor draws a row for goes to that slot's **Assign…**; every other row goes to itself in
/// Problems.
#[cfg(feature = "test-hooks")]
pub fn set_reasons(m: &AppModel, key: &str) -> Vec<Reason> {
    with_counted_rows(m, key, reasons_for_view).unwrap_or_default()
}

fn reasons_for_view(v: &sets::SetView, rows: Vec<&Problem>) -> Vec<Reason> {
    let drawn: Vec<_> = sets::editor_cells(v).iter().map(|c| c.kind).collect();
    rows.into_iter().map(|p| reason(v, p, &drawn)).collect()
}

/// The status line's reasons, cached by problems, resolved view id and hidden kinds. Rebuilding the views clears it.
pub fn cached_set_reasons(m: &AppModel, v: &sets::SetView) -> Arc<Vec<Reason>> {
    status_rows(m, v).0
}

/// The row of `v` that says it matches nothing: `mark` is its key and `intended` its state. Cached with
/// `cached_set_reasons`.
pub fn matches_nothing_row(m: &AppModel, v: &sets::SetView) -> Option<Arc<Problem>> {
    status_rows(m, v).1
}

/// `p` says that its set's entry matches nothing ([`crate::pgp::prefix::NO_MATCH`]).
fn matches_nothing(p: &Problem) -> bool {
    let kind = p.mark.as_ref().map(|k| k.code.as_str());
    kind == Some(kind::PGP_PITFALL) && p.text.contains(crate::pgp::prefix::NO_MATCH)
}

fn status_rows(m: &AppModel, v: &sets::SetView) -> (Arc<Vec<Reason>>, Option<Arc<Problem>>) {
    // Both before the borrow: `problems` writes the same cell.
    let all = problems(m);
    let hidden = m.hidden_kinds();
    if let Some((.., r, row)) = m
        .view_cache()
        .borrow()
        .set_reasons
        .as_ref()
        .filter(|(p, k, h, ..)| Arc::ptr_eq(p, &all) && k == &v.id && *h == hidden)
    {
        return (r.clone(), row.clone());
    }
    #[cfg(feature = "test-hooks")]
    m.reason_scans.set(m.reason_scans.get() + 1);
    let r = Arc::new(with_view_rows(m, v, reasons_for_view).unwrap_or_default());
    let s = Scope::of(v);
    let own = |p: &&Problem| matches!(p.at, At::Set { .. }) && in_set(p, &s) && matches_nothing(p);
    let row = all.iter().find(own).cloned().map(Arc::new);
    let cached = (all, v.id.clone(), hidden, r.clone(), row.clone());
    m.view_cache().borrow_mut().set_reasons = Some(cached);
    (r, row)
}

/// The hidden kinds among the resolved editor view's counted rows, including slot reasons.
pub fn hidden_reason_kinds(m: &AppModel, v: &sets::SetView) -> Vec<Code> {
    let hidden = m.hidden_kinds();
    with_view_rows(m, v, |_, rows| {
        rows.into_iter()
            .filter(|p| is_hidden(p, &hidden))
            .filter_map(|p| p.code)
            .collect()
    })
    .unwrap_or_default()
}

/// `f` on the view of the set `key` names and the rows that take its "ready" away, in list order. `key` is a set's
/// scope key: see `scope_key`. `None` for a name no set has, the empty string among them, or for a ready set: the
/// cached answer the cards read, so a ready set never scans the rows.
#[cfg(feature = "test-hooks")]
fn with_counted_rows<T>(
    m: &AppModel,
    key: &str,
    f: impl FnOnce(&sets::SetView, Vec<&Problem>) -> T,
) -> Option<T> {
    let views = sets::views(m);
    let v = view_of(&views, &m.sets_root(), key, NameKind::Filter)?;
    with_view_rows(m, v, f)
}

fn with_view_rows<T>(
    m: &AppModel,
    v: &sets::SetView,
    f: impl FnOnce(&sets::SetView, Vec<&Problem>) -> T,
) -> Option<T> {
    if set_ready_in(&flagged(m), v) {
        return None;
    }
    let s = Scope::of(v);
    let all = problems(m);
    let rows = all
        .iter()
        .filter(|p| counts_as_ready_problem(p) && in_set(p, &s))
        .collect();
    Some(f(v, rows))
}

/// One counted row as a reason: a missing map whose slot the editor draws goes to the slot.
fn reason(v: &sets::SetView, p: &Problem, drawn: &[sets::SlotKind]) -> Reason {
    match (p.code, &p.target) {
        // The DERIVE-NO-ALBEDO arm has no producer today: the engine raises it only from the Also export planner,
        // whose rows are not set rows.
        (Some(Code::ShaderMissingMap | Code::DeriveNoAlbedo), Some(SlotTarget::Slot(kind)))
            if drawn.contains(kind) =>
        {
            Reason {
                text: match v.group_suffix(*kind) {
                    Some("") => "Assign the bare file".into(),
                    Some(end) => format!("Assign the missing {end} map"),
                    None => format!("no {} (Assign…)", unnested(v.slot_label(*kind))),
                },
                go: ReasonGo::Slot(*kind),
            }
        }
        _ => Reason {
            text: reason_text(p).to_string(),
            go: ReasonGo::Row(Box::new(p.clone())),
        },
    }
}

/// A slot label without its own closing parentheses, so the reason's "(Assign…)" is not nested: "Emissive
/// (slot 3)" reads "Emissive, slot 3" (final fix wave A11).
fn unnested(label: &str) -> std::borrow::Cow<'_, str> {
    match label.strip_suffix(')').and_then(|l| l.rsplit_once(" (")) {
        Some((name, inner)) => format!("{name}, {inner}").into(),
        None => label.into(),
    }
}

/// A row reason's words: its code's sentence up to " — ", or a code-less row's text.
fn reason_text(p: &Problem) -> &str {
    match p.code {
        Some(c) => code_text::code_line(c)
            .split(" — ")
            .next()
            .unwrap_or_default(),
        None => &p.text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Note PV: a project's own choices, whose list the model does not hold yet. Catches a button that leads to a
    /// control which can't settle the row (a misspelt key), a texture's row left on the project, and a `second_fix` with
    /// no `fix` beside it.
    #[test]
    fn a_project_choice_leads_to_the_control_that_settles_it() {
        let mut m = AppModel::placeholder(Default::default());
        m.items.push(items::TextureItem::inert(
            "a/rock_n.png".into(),
            "rock_n.png".into(),
            "rock_n.png".into(),
            items::ItemKind::Image,
            ItemStatus::Failed(String::new()),
        ));
        let edit = || Some(Fix::OpenInEditor("sdc.toml".into()));
        let options = || Some(Fix::ShowAlsoOptions);
        let rock = || At::Texture("a/rock_n.png".into());
        let cases = [
            (
                "target",
                ChoiceId::Target,
                At::Project,
                Some(Fix::ChooseMode),
            ),
            ("export/also", ChoiceId::Also, At::Project, options()),
            ("export/alos", ChoiceId::Also, At::Project, edit()),
            ("exprt", ChoiceId::Also, At::Project, edit()),
            ("export/skip", ChoiceId::Skip, At::Project, options()),
            ("export/names/cm", ChoiceId::Names, At::Project, options()),
            ("export/names/pbrr", ChoiceId::Names, At::Project, edit()),
            ("inputs/A|Rock_N.png", ChoiceId::Alias, rock(), None),
            ("inputs/gone.png", ChoiceId::Alias, At::Project, edit()),
            ("files/a|rock_n/helper/fills", ChoiceId::Fills, rock(), None),
            (
                "defaults/validation/mips",
                ChoiceId::Checks,
                At::Project,
                edit(),
            ),
            ("export.skip", ChoiceId::Quoted, At::Project, edit()),
        ];
        for (path, id, at, fix) in cases {
            let path: Vec<String> = path.split('/').map(|s| s.replace('|', "/")).collect();
            let s = Skipped {
                origin: Origin::Project,
                file: "sdc.toml".into(),
                cause: path.clone(),
                path: path.clone(),
                written: "x = 1".into(),
                reason: "not a value for this setting".into(),
                choice: Some(id),
                settled: false,
            };
            let row = choice_row(&m, &s, &|k| names(&m).get(k).copied()).unwrap();
            let reset = Some(Fix::UseDefault(path.clone()));
            let want = match fix {
                Some(_) => (fix, reset),
                None => (reset, None),
            };
            assert_eq!((row.fix, row.second_fix), want, "{path:?}");
            assert_eq!((row.level, row.at), (Level::Blocks, at), "{path:?}");
            let start = "sdc.toml: \"x = 1\" can't be used. Until you ";
            assert!(row.text.starts_with(start), "{}", row.text);
        }
    }

    /// Review E2 (controller ruling 5): a note with a button built before a problem row is listed after it. No row
    /// `build_problems` makes today comes in that order, so the rows are written out here.
    #[test]
    fn the_worklist_lists_the_problems_before_the_notes_with_a_button() {
        let row = |level, text: &str, fix| Problem {
            level,
            at: At::Project,
            text: text.into(),
            code: None,
            also: vec![],
            fix,
            second_fix: None,
            suggested: None,
            detail: None,
            carried: false,
            intended: false,
            mark: None,
            target: None,
            question: false,
        };
        let all = [
            row(Level::Info, "note", Some(Fix::UndoLast)),
            row(Level::Info, "bare note", None),
            row(Level::Warning, "problem", None),
        ];
        let texts: Vec<_> = worklist(&all, &|_| true)
            .into_iter()
            .map(|p| p.text)
            .collect();
        assert_eq!(texts, ["problem", "note"]);
    }

    /// Review E4: a reason names a code's row by its sentence up to " — ", and a code-less row by its whole text (Note
    /// RJ14).
    #[test]
    fn a_reason_is_the_sentence_before_its_dash_or_the_whole_text() {
        let row = |text: &str, code| Problem {
            level: Level::Warning,
            at: At::Project,
            text: text.into(),
            code,
            also: vec![],
            fix: None,
            second_fix: None,
            suggested: None,
            detail: None,
            carried: false,
            intended: false,
            mark: None,
            target: None,
            question: false,
        };
        assert_eq!(
            reason_text(&row("mip 3", Some(Code::ValMipError))),
            "A mip level strays from its source"
        );
        let long = format!("{} — do this", "é".repeat(61));
        assert_eq!(reason_text(&row(&long, None)), long);
    }

    /// Pins the engine's IN-UNREADABLE message shape (`skipped: <path>: <error>`) that `unreadable_folder` parses.
    #[test]
    fn unreadable_folder_reads_the_engine_message() {
        let m = r"skipped: C:\mods\a\locked: Access is denied. (os error 5)";
        assert_eq!(unreadable_folder(m), Some(PathBuf::from(r"C:\mods\a")));
        assert_eq!(unreadable_folder("not the shape"), None);
        // The shapes the engine writes for a dangling link and for a link loop (Note FM5).
        let dead =
            r"skipped: C:\mods\a\link: The system cannot find the file specified. (os error 2)";
        assert_eq!(unreadable_folder(dead), Some(PathBuf::from(r"C:\mods\a")));
        let looped = r"skipped: C:\mods\a\loop: file system loop to C:\mods\a";
        assert_eq!(unreadable_folder(looped), Some(PathBuf::from(r"C:\mods\a")));
    }

    /// Pins the engine's alias-clash refusal (`presets::check_aliases`) that `alias_clash` parses.
    #[test]
    fn alias_clash_reads_the_engine_reason() {
        let mut r = engine::presets::PresetRegistry::builtin().unwrap();
        let t = |id: &str| {
            format!("schema_version = 1\nid = \"{id}\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n[suffix_aliases]\nzz9 = \"n\"\n")
        };
        r.add_toml(&t("a")).unwrap();
        let e = r.add_toml(&t("b-export")).unwrap_err().to_string();
        assert_eq!(alias_clash(&e), Some(("b-export", "a")), "{e}");
        assert_eq!(
            alias_clash("CFG-INVALID: preset 'x': unknown preset 'nope'"),
            None
        );
    }
}
