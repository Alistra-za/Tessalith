//! The view-model is testable without a window. Some workers use an egui context to request repaints.
pub mod also;
pub mod archives;
pub mod auto_flags;
mod auto_record;
mod borrowed_unused;
pub mod bottom;
pub mod bulk;
pub mod checks;
pub mod cm_json;
pub mod code_text;
pub mod command;
pub mod cs_pbr;
pub mod cs_pbr_export;
pub mod cs_skin_json;
pub mod cube_cross;
pub mod encoding_follow;
pub mod export;
pub mod export_mode;
pub mod export_scope;
pub mod fields;
mod file_tables;
use file_tables::RowTables;
pub(crate) use file_tables::{clear_own, deciding, resets_by_table, uses_applied};
pub mod format_rule;
pub mod hair_json;
pub mod heatmap;
pub mod helpers;
pub mod history;
pub mod input_name;
pub mod inspector;
pub mod items;
mod json_finish;
pub mod known_paths;
pub mod labels;
pub mod likely;
pub mod looks;
pub mod marker;
pub mod meshes;
pub mod messages;
pub mod nav;
pub mod new_set_note;
mod normal_follow;
pub mod old_names;
pub mod out_size;
mod pack;
pub mod pack_fills;
pub mod panel_groups;
pub mod pbr_export;
mod pbr_follow;
pub(crate) use pbr_follow::recipes_written;
pub mod picker;
pub mod presets;
pub mod preview;
pub mod readout;
pub mod recent;
mod reencode;
pub mod rename;
pub mod review;
pub mod sections;
pub mod set_groups;
pub mod set_json_copy;
pub mod set_preview;
pub mod sets;
pub mod sets_filter;
mod shared_alpha;
pub mod shell;
pub mod skin;
pub mod slot_paths;
pub mod target_mod;
mod targets;
pub use targets::Mode;
pub(crate) use targets::ModeKey;
pub mod texture_view;
pub mod txst_map;
pub mod used_by;
pub mod view;
pub mod viewport3d;
pub mod xpmf_json;

use crate::project::{ProjectDoc, SaveError};
use crate::settings::GuiSettings;
use crate::worker::{
    spawn_dds_thumbs, spawn_export, spawn_or_send, spawn_partial, spawn_plan, MeshEvidence,
    PartialEdit, PlanFailure, WorkerMsg,
};
use engine::api::{BatchRequest, CancelToken};
use engine::codes::Code;
use engine::config::{
    AlphaPolicy, GreenConvention, RdoLevel, ResizeMode, ResizeRelativeTo, Subtype, Target,
};
use engine::config_clean::{ChoiceId, Origin, Skipped};
use engine::outcome::{FileKind, Omission};
use engine::policy::{AcceptSuggestions, SourceStamp};
use engine::presets::{default_preset_for, ConfigFile, PresetRegistry};
use engine::session::{Session, Thumbnail};
use items::*;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Note SH8.
const SAVED_LATER: &str =
    "sdc-project.toml changed on disk, so nothing was written; the change is saved with the next Save.";

/// Ruling 3c-13: why "Export without review" changes nothing while a folder's open can be cancelled; the status note
/// of `set_export_without_review` and the hover of the two controls that draw it.
pub const EXPORT_WITHOUT_REVIEW_WAIT: &str =
    "Export without review can be set once the folder has finished opening.";

/// Note FC11 (supersedes P21's note): a hash recorded while `sdc-project.toml` is read-only.
pub const SIDECAR_ONLY: &str =
    "hash recorded in _sdc/generated.json only: sdc-project.toml is read-only";

/// Task 13: another Tessalith held `_sdc/generated.lock` for the whole wait.
pub const SIDECAR_LOCKED: &str =
    "hash not recorded: another Tessalith is writing _sdc/generated.json";
/// Task 13: `_sdc/generated.json` was kept (not readable as JSON, changed meanwhile, a link), and `sdc-project.toml`
/// holds the hashes.
pub const SIDECAR_KEPT: &str =
    "_sdc/generated.json could not be read; hashes recorded in sdc-project.toml only";
/// Task 13: the same while `sdc-project.toml` is read-only, so no hash is recorded anywhere.
pub const SIDECAR_KEPT_READ_ONLY: &str =
    "hash not recorded: _sdc/generated.json could not be read and sdc-project.toml is read-only";

/// How long the "Undid/Redid" note stays in the status line (AG15).
const UNDO_NOTE_FOR: Duration = Duration::from_secs(5);

/// Whether a warning has a Problems row. The BC3 storage notice is visible as a Note because it explains the
/// difference between the saved request and the written DDS (Note NH).
pub fn makes_a_row(w: &engine::codes::Warning) -> bool {
    use engine::codes::Severity;
    matches!(
        w.severity,
        Severity::Warning | Severity::Error | Severity::Blocking
    ) || w.code == Code::FmtBc3AsBc1
}

/// Whether a warning counts toward the amber ⚠ badge and the "Has warnings" filter: a row that is a problem, not a
/// note (review E2). One predicate for the pill, the tile and the filter. By code: a superset of what counts.
/// `bottom::counts_for` also asks the warning's class given its job (`class_at`, Note JP6).
pub fn counts_toward_badge(w: &engine::codes::Warning) -> bool {
    use code_text::{row_class, RowClass};
    makes_a_row(w) && row_class(w.code) == RowClass::Problem
}

/// What `AppModel::export_hold` reads.
struct HoldKey {
    skipped: Arc<[Skipped]>,
    revision: u64,
    target: ModeKey,
}

impl PartialEq for HoldKey {
    fn eq(&self, o: &Self) -> bool {
        // The list by its place: it can be long, and this is asked every frame.
        Arc::ptr_eq(&self.skipped, &o.skipped)
            && self.revision == o.revision
            && self.target == o.target
    }
}

/// `AppModel::skipped_settings`, beside the plan's list and the document's that it joins.
type JoinedSkips = [Arc<[Skipped]>; 3];

/// `AppModel::open_project_presets`, beside the list it is of.
type OpenPresets = (Arc<[Skipped]>, Arc<[Skipped]>);

/// Why a plan runs. An open starts with "Planning…" and then counts "Analysing n / m files…"; a re-plan after the
/// user's edit says "Re-checking after your change"; every other re-plan, Undo and Redo included, says "Re-checking".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PlanCause {
    #[default]
    Open,
    Edit,
    Other,
}

impl PlanCause {
    /// The status line before the first progress event.
    fn waiting_line(self) -> &'static str {
        match self {
            PlanCause::Open => "Planning…",
            PlanCause::Edit => "Re-checking after your change…",
            PlanCause::Other => "Re-checking…",
        }
    }

    /// The words ahead of "n / m files…".
    fn lead(self) -> &'static str {
        match self {
            PlanCause::Open => "Analysing",
            PlanCause::Edit => "Re-checking after your change:",
            PlanCause::Other => "Re-checking",
        }
    }
}

/// Note NC5 (P1): the undo step of a preset switch's pins when they land after another edit (else they fold into the
/// switch's step).
const PIN_STEP: &str = "Keep format";

/// Note NC5: one texture a preset switch kept on its format (`AppModel::pin_note`): its key, its Problems line and
/// the (format, tag) written into its `[files]` entry.
pub type PinLine = (
    String,
    String,
    (engine::config::Format, engine::config::ColorTag),
);

/// Note JI4: an undo step's label for a field write: every field the Effort row writes reads "Effort", as the bulk
/// panel's step does (`bulk.rs`), not the raw config key.
fn field_step_label(verb: &str, field: &str) -> String {
    if fields::EFFORT_FIELDS.contains(&field) {
        format!("{verb} Effort")
    } else {
        format!("{verb} {field}")
    }
}

/// Item 13: the plan bar's text, "Analysing 1,234 / 5,000 files…"; "Analysing 0 / 1 file…" for one (final fix wave
/// A7). A re-plan reads "Re-checking …" (`PlanCause`).
pub fn plan_bar_text(cause: PlanCause, done: usize, total: usize) -> String {
    let lead = cause.lead();
    format!(
        "{lead} {} / {} {}…",
        thousands(done),
        thousands(total),
        if total == 1 { "file" } else { "files" }
    )
}

/// The status line while the engine can't use `sdc.toml`.
const NOT_PLANNED: &str = "Not planned: sdc.toml can't be used";

/// `AppModel::opening`: the folder, Recent, the history, the selection, `disk_hashes`.
type Opening = (
    Option<PathBuf>,
    Vec<PathBuf>,
    history::History,
    Selection,
    [Option<String>; 2],
);

/// `n` with a comma between each group of three digits.
pub(crate) fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Note FB7: what the centre column shows: the selection (a texture, a set, the preview, the start screen), or the
/// docked Presets, TruePBR JSON or Settings view (Note JI1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CentreTab {
    #[default]
    Selection,
    Presets,
    Json,
    Settings,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Selection {
    #[default]
    None,
    Item(String),
    Set(String),
    SetId(String),
}

/// The groups of the texture panel held open for `item`: by a problem it has (filled once per selection) or by a Go to.
/// `settings_panel::draw` resets and fills it; `Action::SetGroupOpen(g, false)` takes a group out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ForcedOpen {
    /// The selection this latch was started for: any change of `AppModel::selection` (a set, nothing, another item,
    /// the same item again) starts a new latch, whether or not a panel was drawn in between
    /// (`AppModel::observe_panel_selection`). A writer that sets the latch after a `select_item` (Go to) sets this too.
    pub seen: Selection,
    pub item: String,
    /// The problems' groups were added: the fill runs once per selection.
    pub filled: bool,
    pub groups: BTreeSet<panel_groups::PanelGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SetTarget {
    Key(String),
    Id(String),
}

impl From<&str> for SetTarget {
    fn from(k: &str) -> Self {
        Self::Key(k.to_owned())
    }
}
impl From<&String> for SetTarget {
    fn from(k: &String) -> Self {
        Self::from(k.as_str())
    }
}

impl SetTarget {
    pub fn of(key: &str, id: &str) -> Self {
        #[cfg(feature = "test-hooks")]
        count_identity_work();
        if key.is_empty() {
            Self::Id(id.into())
        } else {
            Self::Key(key.into())
        }
    }

    pub fn view(v: &sets::SetView) -> Self {
        Self::of(&v.key, &v.id)
    }

    pub fn selection(self) -> Selection {
        match self {
            Self::Key(k) => Selection::Set(k),
            Self::Id(id) => Selection::SetId(id),
        }
    }

    pub fn matches(&self, v: &sets::SetView) -> bool {
        match self {
            Self::Key(k) => !k.is_empty() && v.key == *k,
            Self::Id(id) => engine::sets::same_id(&v.id, id),
        }
    }
}

impl Selection {
    // Owned snapshot for a resolution miss or an action that outlives the frame.
    pub fn set_target(&self) -> Option<SetTarget> {
        #[cfg(feature = "test-hooks")]
        count_identity_work();
        match self {
            Self::Set(k) => Some(SetTarget::Key(k.clone())),
            Self::SetId(id) => Some(SetTarget::Id(id.clone())),
            Self::None | Self::Item(_) => None,
        }
    }

    /// Where the set this names is in `views`; for a texture, the set it is a member of.
    pub(crate) fn set_index(&self, views: &[sets::SetView]) -> Option<usize> {
        match self {
            Self::Set(k) => views.iter().position(|v| !k.is_empty() && v.key == *k),
            Self::SetId(id) => views.iter().position(|v| engine::sets::same_id(&v.id, id)),
            Self::Item(k) => views.iter().position(|v| v.members.iter().any(|m| m == k)),
            Self::None => None,
        }
    }
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static IDENTITY_WORK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(feature = "test-hooks")]
pub(crate) fn count_identity_work() {
    IDENTITY_WORK.with(|c| c.set(c.get() + 1));
}

#[cfg(feature = "test-hooks")]
pub fn identity_work() -> u64 {
    IDENTITY_WORK.with(std::cell::Cell::get)
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static ITEM_SCANS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Tests (Note PJ): items a frame's whole-list counts visited on this thread, one per item per scan.
#[cfg(feature = "test-hooks")]
pub(crate) fn count_item_scans(n: usize) {
    ITEM_SCANS.with(|c| c.set(c.get() + n as u64));
}

#[cfg(feature = "test-hooks")]
pub fn item_scans() -> u64 {
    ITEM_SCANS.with(std::cell::Cell::get)
}

/// Tests (Note PJ): the costly calls a settled frame must not make, counted where each is made.
#[cfg(feature = "test-hooks")]
#[derive(Clone, Copy)]
pub enum Hot {
    /// Ownership and lender candidates examined when building set views.
    ShareProbes,
    /// Scans to collect Review's undecided textures.
    UndecidedBuilds,
    /// Keyed item lookups.
    ItemLookups,
    /// `AppModel::recipe_set`, which searches the skip list.
    RecipeSearches,
    /// `AppModel::review_json`, which copies every line.
    JsonCopies,
    /// `AppModel::row_reveal_with`, which owns the path it chooses.
    RevealCopies,
    /// `PlanView::build`'s sort key, one lowercased key per call.
    SortKeys,
    /// The items `PlanView::build` visits to find a resolved set's packed outputs.
    PackedJoinVisits,
    /// The sets has_card visits while it looks for a set by key.
    SetKeyScans,
    /// The membership probes a bulk Apply makes against the selection: one per supplied key it asks about.
    KeyTests,
    /// `AppModel::takes_hair_flow`, which searches the set views.
    HairFlowAsks,
    /// The files a hair JSON finish reads and hashes.
    HairFileReads,
    /// The sets visited to name the set of a recorded hair JSON.
    HairOwnerVisits,
    /// `AppModel::in_run`.
    RunAsks,
    /// The earlier outcomes `ExportModel::take_in` indexes.
    OutcomesIndexed,
    /// The sets a type change looks at to find the one its texture leads.
    LeadVisits,
    /// The set views indexed by member, once for a bulk edit.
    ViewIndexes,
    /// The refusals of a batch compared with, or looked up for, a planned write.
    RefusalTests,
    /// The index of every texture by its names, for the rows of settings that can't be used.
    NameIndexes,
    /// The settings looked through for the project's preset choice.
    PresetScans,
    /// The records of shader picks looked through for the one behind a record that goes.
    RecordVisits,
    /// The values `project_clean` looks at.
    CleanedValues,
    /// `AppModel::look_at_old_names`, which goes through every old file.
    OldNameChecks,
    /// The Archives page asking the disk for the export folder it holds.
    ExportDirChecks,
    /// `AppModel::slot_command_off`, for which the caller has to find the set's view.
    SlotOffAsks,
    /// The files a look for a slot's path asks the disk for.
    SlotFileStats,
    /// `SetView::tails`, which can walk every member.
    TailWalks,
    /// The JSON files read again for an Also export's walk.
    WalkListReads,
    /// Full builds of the complex material JSON targets.
    CmTargets,
    /// Vanilla texture path requests for XPMF profiles.
    VanillaPaths,
    /// Recorded-reader checks sent to a worker.
    ProfileChecks,
    /// Builds of the project's default output names.
    DefaultBuilds,
    /// Files visited to find the live owner of an export warning.
    WarningVisits,
    /// Set views visited for the texture menu's selection count.
    SetTotalVisits,
    /// Builds of the Outputs list for Rename.
    OutputKeyBuilds,
    /// Not a counter: how many there are. Keep it last.
    Count,
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static HOT: [std::cell::Cell<u64>; Hot::Count as usize] =
        const { [const { std::cell::Cell::new(0) }; Hot::Count as usize] };
}

#[cfg(feature = "test-hooks")]
pub(crate) fn hot(h: Hot) {
    HOT.with(|c| c[h as usize].set(c[h as usize].get() + 1));
}

/// Calls of `h` made on this thread so far.
#[cfg(feature = "test-hooks")]
pub fn hot_calls(h: Hot) -> u64 {
    HOT.with(|c| c[h as usize].get())
}

/// One project file in [`AppModel::apply_recovery`].
#[derive(Default)]
struct Half {
    path: PathBuf,
    doc_text: String,
    read_only: bool,
    /// The recovery to restore, and its text.
    found: Option<(String, crate::crash_log::RecoveryFound)>,
    /// The hashes of recoveries with nothing to restore that the load looked at before the one it chose, of every
    /// recorded one with nothing to restore, and of those no document takes.
    held: Vec<String>,
    nothing: Vec<String>,
    unrestorable: Vec<String>,
    missed: Vec<PathBuf>,
    /// `Discovery::seen`.
    seen: Vec<crate::crash_log::Seen>,
    /// A refusal already named in Messages that may be lifted on a later load.
    waits: Option<String>,
}

impl Half {
    /// A later load can still offer it. One no document takes is released on this load.
    fn may_restore(&self, s: &crate::crash_log::Seen) -> bool {
        s.eligible && !self.unrestorable.contains(&s.sha256)
    }
}

/// SY2: a saved partner counts only if that document stays as it is. A matching
/// recovery skipped before reaching an older edit (held) takes precedence over that edit.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Partner {
    Missing,
    Saved,
    Alone,
    Held,
    Beside,
}

fn partner(partners: &[String], other: &Half, beside: Option<&str>) -> Partner {
    if partners.is_empty() || partners.iter().any(String::is_empty) {
        return Partner::Alone;
    }
    if other.read_only {
        return Partner::Missing;
    }
    if let Some(chosen) = beside {
        return if partners.iter().any(|p| p == chosen) {
            Partner::Beside
        } else {
            Partner::Missing
        };
    }
    if partners.iter().any(|p| other.held.contains(p)) {
        return Partner::Held;
    }
    let saved = engine::publish::sha256_hex(other.doc_text.as_bytes());
    if partners
        .iter()
        .any(|p| *p == saved || other.nothing.contains(p))
    {
        Partner::Saved
    } else {
        Partner::Missing
    }
}

/// Judge the two possible singles against the original documents, before dropping
/// either candidate. Two edits relying on different saved texts cannot be combined.
fn offers(a: &Half, b: &Half) -> [bool; 2] {
    let first = a.found.as_ref().map(|(_, r)| r);
    let second = b.found.as_ref().map(|(_, r)| r);
    if let (Some(left), Some(right)) = (first, second) {
        if partner(&left.partners, b, Some(right.chosen_sha256())) != Partner::Missing
            && partner(&right.partners, a, Some(left.chosen_sha256())) != Partner::Missing
        {
            return [true, true];
        }
    }
    let alone = |r: Option<&crate::crash_log::RecoveryFound>, other: &Half| {
        r.map_or(Partner::Missing, |r| partner(&r.partners, other, None))
    };
    let (left, right) = (alone(first, b), alone(second, a));
    if left == Partner::Missing && right == Partner::Missing {
        return [false, false];
    }
    let time = |h: &Half| {
        let chosen = &h.found.as_ref()?.1.chosen;
        h.seen.iter().find(|s| s.path == *chosen)?.modified
    };
    let take_left = left > right || (left == right && time(a) >= time(b));
    [take_left, !take_left]
}

/// Fallback is only for two candidates that cannot be offered, together or separately.
fn choose_complete_pair(
    halves: &mut [Option<Half>; 2],
    sets: Option<&crate::sets_doc::SetsDoc>,
    recovered_keys: &mut Vec<&'static str>,
) {
    use crate::crash_log::{Recovery, Seen};
    let [Some(a), Some(b)] = halves else { return };
    let (Some((_, first)), Some((_, second))) = (&a.found, &b.found) else {
        return;
    };
    if !a.missed.is_empty() || !b.missed.is_empty() || offers(a, b) != [false, false] {
        return;
    }

    // Discovery's candidates are newest first and have already passed the age and hold checks.
    // The partner list and the bytes must still belong to that very candidate.
    fn eligible<'a>(
        half: &'a Half,
        rec: &'a crate::crash_log::RecoveryFound,
    ) -> impl Iterator<Item = &'a Seen> {
        rec.candidates.iter().filter_map(move |(path, sha)| {
            half.seen
                .iter()
                .find(|s| s.path == *path && s.sha256 == *sha)
        })
    }
    let pending = |half: &Half, candidate: &Seen, doc: Option<&crate::sets_doc::SetsDoc>| {
        let raw = candidate.text.as_deref()?;
        let (Recovery::Pending(text), keys) = recovery_kind(doc, raw, &half.path, &half.doc_text)
        else {
            return None;
        };
        let refused = if doc.is_some() {
            crate::sets_doc::unrestorable(&text)
        } else {
            crate::project::not_toml(&text)
        };
        if refused.is_some() {
            return None;
        }
        let mut rec = half.found.as_ref()?.1.clone();
        raw.clone_into(&mut rec.text);
        rec.chosen.clone_from(&candidate.path);
        rec.partners.clone_from(&candidate.partners);
        Some(((text, rec), keys))
    };
    let mut chosen = None;
    'pairs: for left in eligible(a, first) {
        for partner in eligible(b, second) {
            if !left.partners.contains(&partner.sha256) || !partner.partners.contains(&left.sha256)
            {
                continue;
            }
            if let (Some((project, _)), Some((side, keys))) =
                (pending(a, left, None), pending(b, partner, sets))
            {
                chosen = Some((project, side, keys));
                break 'pairs;
            }
        }
    }
    if let Some((project, side, keys)) = chosen {
        a.found = Some(project);
        b.found = Some(side);
        *recovered_keys = keys;
    }
}

/// Only the chosen combination grants Save or Undo rights. A competing recovery
/// may be half of another complete pair, even when the newest two are unrelated.
fn refuse_parted(halves: &mut [Option<Half>; 2], said: &mut Vec<String>, notes: &mut Vec<String>) {
    use crate::crash_log::{self, Apart};
    let [Some(a), Some(b)] = halves else { return };
    let offer = offers(a, b);
    for (i, take) in offer.into_iter().enumerate() {
        if take {
            continue;
        }
        let (mine, other) = if i == 0 {
            (&mut *a, &*b)
        } else {
            (&mut *b, &*a)
        };
        let Some((_, rec)) = mine.found.take() else {
            continue;
        };
        if partner(&rec.partners, other, None) != Partner::Missing {
            continue;
        }
        let Some(partner) = rec.partners.last() else {
            continue;
        };
        let file = other.seen.iter().find(|s| s.sha256 == *partner);
        let why = if other.read_only {
            Apart::ReadOnly
        } else if !other.missed.is_empty() {
            Apart::Unread
        } else if other.unrestorable.contains(partner) {
            Apart::Unrestorable
        } else {
            match file {
                Some(s) if s.older => Apart::Older,
                Some(_) => Apart::Newer,
                None => Apart::Missing,
            }
        };
        said.push(crash_log::apart_note(
            &mine.path,
            &rec.chosen,
            &other.path,
            file.map(|s| s.path.as_path()),
            &why,
        ));
        let sha = rec.chosen_sha256();
        if other.read_only
            || !other.missed.is_empty()
            || !mine.missed.is_empty()
            || other
                .seen
                .iter()
                .any(|s| other.may_restore(s) && rec.partners.contains(&s.sha256))
        {
            mine.waits = Some(sha.to_owned());
        } else {
            // Only this text is known to have no usable partner. The reverse
            // does not follow, since a hash may name several partners (SY2).
            crash_log::release(&mine.path, sha, notes);
        }
    }
}

/// Note SY1: the recoveries of `mine` with nothing to restore that stay all the same, because a partner of theirs in
/// `other` waits, is about to be restored, or could not be read.
fn kept_for_a_partner(mine: &Half, other: Option<&Half>) -> Vec<String> {
    let Some(other) = other else {
        return vec![];
    };
    let live: Vec<_> = other
        .seen
        .iter()
        .filter(|s| {
            other.read_only
                || (other.may_restore(s) && !other.nothing.contains(&s.sha256))
                || other.waits.as_ref() == Some(&s.sha256)
        })
        .collect();
    let unread = !other.missed.is_empty();
    mine.seen
        .iter()
        .filter(|c| mine.nothing.contains(&c.sha256))
        .filter(|c| {
            (unread && c.partners.iter().any(|p| !p.is_empty()))
                || live
                    .iter()
                    .any(|s| c.partners.contains(&s.sha256) || s.partners.contains(&c.sha256))
        })
        .map(|c| c.sha256.clone())
        .collect()
}

/// What the recovery text `rec` of the document `path` holds that `text`, the document as it was read, lacks, and the retired
/// keys it held (Note IO1). `sets`: it is the sets document's, which compares by value, without those keys and the
/// sidecar's hash records (Note PX).
pub(crate) fn recovery_kind(
    sets: Option<&crate::sets_doc::SetsDoc>,
    rec: &str,
    path: &Path,
    text: &str,
) -> (crate::crash_log::Recovery, Vec<&'static str>) {
    use crate::crash_log::Recovery;
    match sets.and_then(|s| s.recovered_text(text, rec)) {
        Some((Some(clean), keys)) => (Recovery::Pending(clean), keys),
        Some((None, keys)) => (Recovery::Empty, keys),
        None => (crate::crash_log::kind_of(path, rec, Some(text)), vec![]),
    }
}

pub struct ResolvedSelection {
    pub selection: Selection,
    pub target: Option<SetTarget>,
    pub views: Arc<Vec<sets::SetView>>,
    pub index: Option<usize>,
}

impl ResolvedSelection {
    pub fn view(&self) -> Option<&sets::SetView> {
        self.index.map(|i| &self.views[i])
    }
}

impl AppModel {
    fn build_resolution(
        &self,
        views: Arc<Vec<sets::SetView>>,
        index: Option<usize>,
    ) -> Arc<ResolvedSelection> {
        #[cfg(feature = "test-hooks")]
        self.selection_builds.set(self.selection_builds.get() + 1);
        let v = index.map(|i| &views[i]);
        let target = match &self.selection {
            Selection::Item(_) => v.map(SetTarget::view),
            selected => selected.set_target(),
        };
        Arc::new(ResolvedSelection {
            selection: self.selection.clone(),
            target,
            views,
            index,
        })
    }

    pub fn resolved_selection(&self) -> Arc<ResolvedSelection> {
        let views = sets::views(self);
        if let Some(hit) = self
            .view_cache()
            .borrow()
            .active
            .as_ref()
            .filter(|hit| Arc::ptr_eq(&hit.views, &views) && hit.selection == self.selection)
        {
            return Arc::clone(hit);
        }
        #[cfg(feature = "test-hooks")]
        count_identity_work();
        let index = self.selection.set_index(&views);
        let hit = self.build_resolution(views, index);
        self.view_cache().borrow_mut().active = Some(hit.clone());
        hit
    }

    /// Where the set that has texture `key` as a member is in `sets::views`: looked up once per texture and view
    /// revision, for the panel that shows it, whatever is selected (Note RA3). A no-set texture has none (Note HF1).
    pub(crate) fn owner_index(&self, key: &str) -> Option<usize> {
        let active = self.resolved_selection();
        if matches!(&active.selection, Selection::Item(k) if k == key) {
            return active.index;
        }
        let mut cache = self.view_cache().borrow_mut();
        if let Some((_, index)) = cache.owner.as_ref().filter(|(k, _)| k == key) {
            return *index;
        }
        #[cfg(feature = "test-hooks")]
        count_identity_work();
        let has = |v: &sets::SetView| v.members.iter().any(|m| m == key);
        let index = active.views.iter().position(has);
        cache.owner = Some((key.to_string(), index));
        index
    }
}

impl AppModel {
    fn view_cache(&self) -> &std::cell::RefCell<ViewCache> {
        if self.whole_view.get() {
            &self.whole_views
        } else {
            &self.views
        }
    }
}

pub use auto_record::FUZZ_SWITCH_HOVER;
pub use pack::{PackFailure, PackState};
pub use texture_view::Filter;

/// (sdc.toml rev, dirty, only automatic types unsaved), (sdc-project.toml rev, dirty, read-only).
type RecoveryKey = (Option<(u64, bool, bool)>, Option<(u64, bool, bool)>);

/// Which of the two project files a dialog or save error is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocKind {
    SdcToml,
    Project,
}

impl DocKind {
    pub fn file(self) -> &'static str {
        match self {
            DocKind::SdcToml => "sdc.toml",
            DocKind::Project => "sdc-project.toml",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dialog {
    ExternalChange(DocKind),
    /// [`Self::ExternalChange`] of either project file while an unsaved rename is in both (Note PZ9).
    RenameConflict,
    CloseUnsaved,
    /// Note RN3: a close would drop the preset draft.
    PresetUnsaved,
    /// Closing would lose the open NIF edit, which could not be saved (Note KO). `edit` is its `rev`.
    NifUnsaved {
        why: String,
        edit: u64,
    },
    /// Opening this folder would drop unsaved edits to the current `sdc.toml`.
    OpenUnsaved(PathBuf),
    /// The banner's Reload would drop unsaved edits and undo (trace-debug #10).
    ReloadUnsaved,
    /// An export is running; closing or opening would have to cancel it first (M3a spec §2.6).
    ExportRunning(AfterExport),
    /// F3a D4: copy the ticked `[files]` fields of texture `from` to `to` (the other selected textures).
    CopySettings {
        from: String,
        to: Vec<String>,
        fields: Vec<(String, bool)>,
    },
    /// Copy (or paste) the ticked JSON settings of set `source` (its card name) to the sets `to` (document ids).
    CopySetJson {
        source: String,
        paste: bool,
        to: Vec<String>,
        rows: Vec<(set_json_copy::JsonRow, bool)>,
    },
    /// F3a D4: remove the `[files]` settings of these textures, once confirmed.
    ConfirmResetAll(Vec<String>),
    /// F3b: the rename dialog (input aliases or output names).
    Rename(rename::RenameDialog),
    /// Make marker cube… (cubemap GUI, Task 6); the draft is AppModel::marker.
    MakeMarker,
    /// About Tessalith…: the licence, the third-party notices and the source link; it holds no state.
    About,
    /// Pack… (Note IK9); the draft and the job are AppModel::pack.
    Pack,
    /// Pack is running; closing the window would have to stop it first (Note IK9, as `ExportRunning`).
    PackRunning,
    /// This folder can't be opened, so nothing was (Note RJ6).
    FolderFault(PathBuf, recent::Fault),
    Error(String),
}

/// Note LY: an overwrite's approvals: `publish::path_key` of each file to the exact path its row named and the hash
/// the row showed (FS-C18).
pub type Approvals = BTreeMap<String, (PathBuf, String)>;

/// Note LY: the NIF-only Overwrite (no project) found no ticked NIF at the open NIF edit's export path.
pub const NIF_NOT_OPEN: &str =
    "Nothing was overwritten: no pending NIF edit writes the ticked NIF. \
     Open that NIF, make its edit again and press Overwrite again.";

/// Note LY: Overwrite on the not-written list. It is passed as a value through the one export it starts and is never
/// read by a later one. `approvals` is `OverwriteScope::Approved`'s map: `publish::path_key` of each output to the
/// exact path the row named and the hash the row showed (FS-C18). `revision` is `project_revision()` at the click.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportIntent {
    pub approvals: Approvals,
    pub scope: Option<export_scope::ExportScope>,
    pub revision: u64,
    /// Note RD: the entries of `approvals` for NIF rows. One goes when Review answers its NIF after the click: that
    /// answer decides then.
    pub nif_approvals: Approvals,
}

/// The hash `approvals` allow an export to replace at `path`: an entry under its key that names exactly this path
/// (FS-C18).
pub(crate) fn approved_hash(approvals: Option<&Approvals>, path: &Path) -> Option<[u8; 32]> {
    let (exact, sha) = approvals?.get(&engine::publish::path_key(path))?;
    let mut hash = [0; 32];
    (exact == path && hex::decode_to_slice(sha, &mut hash).is_ok()).then_some(hash)
}

/// Note LY: what the NIF edits written after an export report. `refused` holds the NIF files they did not write,
/// `written_paths` the export paths of those they wrote (FS-C122 F4).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NifExportResult {
    pub written: usize,
    pub refused: Vec<export::NotWrittenRow>,
    pub written_paths: Vec<PathBuf>,
    pub error: Option<String>,
}

/// Note LY (C8): the not-written list's line once the project changed since the export (rule 7.2).
const LIST_STALE: &str = "The project changed since this export; export again to choose";
/// Note RD: the same while the export still runs. Its end makes the list over the project as it is then.
const RUN_STALE: &str = "The project changed since this export started; choose when it has ended";

/// Note RD: why a waiting Overwrite was dropped, as `AppModel::drop_queued_overwrite` says it.
mod dropped {
    pub(super) const CANCELLED: &str = "the export was cancelled";
    pub(super) const FAILED: &str = "the export failed";
    pub(super) const ALSO_FAILED: &str = "part of the export failed";
    pub(super) const PROJECT: &str = "the project changed";
    pub(super) const RELOADED: &str = "the project was reloaded";
    pub(super) const FOLDER: &str = "another folder was opened";
    pub(super) const EXPORT: &str = "another export was asked for";
    pub(super) const CLOSING: &str =
        "the window was asked to close; if you keep exporting, click Overwrite again";
    pub(super) const QUESTION: &str = "a question was still open";
    pub(super) const PLAN: &str = "a new plan is needed first";
    pub(super) const STOPPED: &str = "the export could not start";
}

/// Note NW8: Review's Export was pressed over rows that have changed since.
const PLAN_CHANGED: &str = "The plan changed. Check the list and press Export again.";

/// How the export continues once the plan in flight has landed.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Continue {
    /// R3: Review's Export: the guards and the Review gate again, then the export (undecided textures skipped).
    /// Ruling 3c-35: `scope_rev` is the scope the user confirmed it for; a different one when it runs drops it.
    /// Note LY: `intent` is the overwrite Review held at the press, moved into this click, so dropping the click
    /// drops its approvals. Note NW8: `rows` is `ExportPress::rows`; `write_only` and `reencode_all` are the model's
    /// at the press.
    Review {
        scope_rev: u64,
        rows: Option<RowsRev>,
        write_only: Option<BTreeSet<String>>,
        reencode_all: bool,
        nif_paths: Vec<PathBuf>,
        intent: Option<ExportIntent>,
    },
}

impl Continue {
    fn carries_intent(&self) -> bool {
        match self {
            Continue::Review { intent, .. } => intent.is_some(),
        }
    }
}

/// What was asked while an export ran: it happens when the export has ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AfterExport {
    Close,
    Open(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Subtype(Subtype),
    Alpha(AlphaPolicy),
    Green(GreenConvention),
    Acknowledge(Code),
}

/// Inputs compared between planning passes, including roughness slot groups and their resolved normals (Note LE).
#[derive(Debug, Clone, PartialEq)]
struct EngineInputs {
    also_layout: bool,
    set_edits: Vec<engine::sets::SetEdit>,
    output_paths: std::collections::BTreeMap<engine::sets::OutputKey, PathBuf>,
    prefixed_outputs: std::collections::BTreeSet<engine::sets::OutputKey>,
    shared_roughness: Vec<engine::api::SharedRoughness>,
    borrowed_normal: std::collections::BTreeMap<String, String>,
    // Note NP3: a plan that changes a type can move the borrow to another file, and the settled plan must block that
    // file. Today `output_paths` changes with it (a PBR lender names outputs by slot); this key does not rely on that.
    borrowed_normal_input: std::collections::BTreeMap<String, PathBuf>,
    blue_read_normals: std::collections::BTreeMap<PathBuf, Option<String>>,
    set_shaders: std::collections::BTreeMap<String, engine::shader::SetShader>,
    pinned_files: std::collections::BTreeSet<String>,
    mesh_votes: std::collections::BTreeMap<String, Vec<engine::shader::Shader>>,
    mesh_alpha: std::collections::BTreeMap<String, Vec<engine::shader::MeshAlpha>>,
    edge_evidence: std::collections::BTreeMap<String, engine::edge_evidence::EdgeEvidence>,
    gras_diffuses: std::collections::BTreeSet<String>,
    gras_all_diffuses: std::collections::BTreeSet<String>,
    cs_txst_sets: std::collections::BTreeSet<String>,
}

impl EngineInputs {
    fn of(m: &AppModel) -> Self {
        let mut prefixed_outputs = Default::default();
        let own = Some(&mut prefixed_outputs);
        let (set_edits, output_paths) = sets::plan_outputs(m, &sets::views(m), None, own);
        let (borrowed_normal, borrowed_normal_input) = sets::borrowed_normals(m);
        EngineInputs {
            also_layout: m.target == Target::Cs && m.also_on(),
            set_edits,
            output_paths,
            prefixed_outputs,
            shared_roughness: sets::shared_roughness(m),
            borrowed_normal,
            borrowed_normal_input,
            blue_read_normals: txst_map::blue_read_normals(m),
            set_shaders: sets::set_shaders(m),
            pinned_files: sets::pinned_files(m),
            mesh_votes: m.mesh_votes.clone(),
            mesh_alpha: m.sent_mesh_alpha(),
            edge_evidence: m.sent_edge_evidence(),
            gras_diffuses: m.gras_diffuses.clone(),
            gras_all_diffuses: m.gras_all_diffuses.clone(),
            cs_txst_sets: sets::cs_txst_sets(m),
        }
    }
}

/// `AppModel::export_rel` under `prefix` (`plan_prefix`), read once by a caller that loops over items, so the
/// folders are not read per item (ruling 3b-F21).
pub(crate) fn export_rel_in(prefix: &Path, rel: &Path) -> PathBuf {
    // `/`-separated, as the explicit paths it joins.
    PathBuf::from(prefix.join(rel).to_string_lossy().replace('\\', "/"))
}

/// `AppModel::export_key` under `prefix` (`export_rel_in`).
pub(crate) fn export_key_in(prefix: &Path, rel: &str) -> String {
    export_rel_in(prefix, Path::new(rel))
        .to_string_lossy()
        .to_lowercase()
}

fn read_only_banner(project: &ProjectDoc, planned: bool) -> Option<String> {
    let error = project.error()?;
    // A TOML error draws the line it is about, so the sentence goes under it.
    let sep = if error.contains('\n') { "\n" } else { " — " };
    // A file that is unusable on disk takes no edit, so with unsaved ones the fault is theirs.
    let then = match (project.is_dirty(), planned) {
        (true, _) => "sdc.toml can't be used with the unsaved edits, so nothing is planned, saved or exported. Undo takes them back",
        (false, false) => "sdc.toml can't be used: the textures appear once it is fixed and reloaded",
        (false, true) => "sdc.toml can't be used: the textures keep their last plan, and nothing can be edited or exported, until it is fixed and reloaded",
    };
    Some(format!("{error}{sep}{then}"))
}

/// `(evidence_rev, project.rev(), export.revision (zero during export), export running, history.pushes, scan_stamp, scan_store_unsettled,
/// scan_running, records_unknown, slot_look.rev)`.
type ProblemsKey = (
    u64,
    u64,
    u64,
    bool,
    u64,
    cs_pbr::Stamp,
    bool,
    bool,
    bool,
    u64,
);

/// `ViewCache::set_reasons`: (the `problems` build, the set id, the hidden kinds, the reasons, the row that says the set
/// matches nothing).
pub(crate) type CachedReasons = (
    Arc<Vec<bottom::Problem>>,
    String,
    Vec<engine::codes::Code>,
    Arc<Vec<bottom::Reason>>,
    Option<Arc<bottom::Problem>>,
);

/// Item indices are valid only for this plan and run (VA4).
#[derive(Default)]
pub(crate) struct UndecidedSummary {
    pub indices: Vec<usize>,
    pub any_suggestion: bool,
    pub suggestion_lock: Option<&'static str>,
    pub any_alpha: bool,
}

/// The cached set views, export blocks and delete-section hits, valid for `key` only.
#[derive(Default)]
pub(crate) struct ViewCache {
    pub key: Option<ViewKey>,
    pub views: Option<Arc<Vec<sets::SetView>>>,
    active_sets: Option<((u64, u64, u64, ModeKey), sets::ActiveSets)>,
    pub edids: Option<Arc<cs_pbr_export::Refusals>>,
    undecided: Option<Arc<UndecidedSummary>>,
    active: Option<Arc<ResolvedSelection>>,
    /// The texture [`AppModel::owner_index`] was last asked for that is not the selection, and its answer.
    owner: Option<(String, Option<usize>)>,
    /// Note HF1: the set keys whose files are all in no set.
    pub no_set_sets: Option<Arc<std::collections::HashSet<String>>>,
    /// Note HF9: the set keys of the excluded groups.
    pub excluded_sets: Option<Arc<std::collections::HashSet<String>>>,
    pub blocks: Option<Arc<Vec<pbr_export::ExportIssue>>>,
    pub hits: Option<Arc<Vec<sections::DeleteHit>>>,
    /// Only the grass hint needs the pending flag. File counts still use `ProblemsKey` alone.
    pub problems: Option<(ProblemsKey, bool, Arc<Vec<bottom::Problem>>)>,
    /// Note RG7: `AppModel::slot_link_rows` of one set (by id) and game slot, and what else than the view key they read.
    slot_link_rows: Option<(
        String,
        sets::SlotKind,
        bulk::LinkRowsKey,
        Arc<bulk::LinkRows>,
    )>,
    /// Note RG6: `slot_paths::path_hints` and what they look for, under the same key.
    path_hints: Option<(ProblemsKey, slot_paths::Built)>,
    /// `txst_map::record_fill_blocked` of one set (by id): the slots.
    fill_blocked: Option<(String, Arc<[u8]>)>,
    /// Review E2: `bottom::cached_tab_counts`, keyed on the `problems` build it counted (held, so its address is never
    /// reused) and the hidden kinds.
    pub tab_counts: Option<(
        Arc<Vec<bottom::Problem>>,
        Vec<engine::codes::Code>,
        bottom::TabCounts,
    )>,
    /// Final fix wave R2: `bottom::cached_set_reasons`, keyed on the `problems` build it read (held), the set key and
    /// the hidden kinds.
    pub set_reasons: Option<CachedReasons>,
    /// Final wave Group 7: `bottom::cached_scope_label`, keyed on the views it read (held) and the filter's stored key.
    pub scope_label: Option<(Arc<Vec<sets::SetView>>, String, bottom::NameKind, String)>,
    /// `export_asks`, keyed by `evidence_rev` inside the view_key cell (R-b: Review reads them every frame).
    pub asks: Option<(u64, Arc<Vec<pbr_export::ExportIssue>>)>,
    /// `AppModel::export_files`, under the same key and `inner` tuple as `problems` (Task 6; ui-rules §9.1, §7.7).
    pub export_files: Option<(ProblemsKey, usize)>,
    /// `AppModel::json_due`, under its `json_cache_revs`.
    pub json_due: Option<((u64, u64), bool)>,
    /// The keys `bottom::set_ready` looks up; reset with every `problems` build.
    pub flagged: Option<Arc<bottom::Flagged>>,
    cm_targets: Option<(String, Arc<Vec<cm_json::CmTarget>>)>,
    /// Note GI: the XPMF card's values of one set (by id), `xpmf_json::card_values`.
    pub xpmf_card: Option<(String, Arc<xpmf_json::CardValues>)>,
    pub inspector: Option<(String, Arc<Vec<inspector::InspectorRow>>)>,
    /// `cs_skin_json::skin_json_plan`'s plan.
    pub cs_skin: Option<Arc<cs_skin_json::Plan>>,
    /// `hair_json::plan`.
    pub hair_json: Option<Arc<Vec<hair_json::HairRow>>>,
    written_entries: Option<(u64, Arc<BTreeMap<String, pbr_export::WrittenEntry>>)>,
    borrowed_unused: Option<(u64, Arc<sets::WarningsBySet>)>,
    share_drift: Option<(u64, Arc<Vec<bottom::Problem>>)>,
}

/// The replies `poll` drops as stale, counted for tests (backlog L54).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StaleKind {
    Plan,
    Source,
    Encode,
    Currency,
}

/// Get-or-build one slot of the view cache under the current view key (backlog L9). `get` reads the slot from a cache
/// of this key (`None`: absent or stale), `put` stores a built value, and `build` runs with no `RefCell` borrow held
/// (K9: it reads the same cell). A cache of another key is replaced whole before `put`.
pub(crate) fn cached<T: Clone>(
    m: &AppModel,
    get: impl FnOnce(&ViewCache) -> Option<T>,
    put: impl FnOnce(&mut ViewCache, T),
    build: impl FnOnce() -> T,
) -> T {
    {
        // A hit compares the stored key with the model in place (`view_key_matches`): no clone, so no allocation.
        let c = m.view_cache().borrow();
        if c.key.as_ref().is_some_and(|k| m.view_key_matches(k)) {
            if let Some(v) = get(&c) {
                return v;
            }
        }
    }
    let key = m.view_key();
    let v = build();
    let mut c = m.view_cache().borrow_mut();
    if c.key.as_ref() != Some(&key) {
        *c = ViewCache {
            key: Some(key),
            ..Default::default()
        };
    }
    put(&mut c, v.clone());
    v
}

#[derive(Clone, PartialEq)]
pub(crate) struct ViewKey {
    items: u64,
    inputs: u64,
    doc: u64,
    root: Option<PathBuf>,
    export_root: PathBuf,
    /// Note PX: `AppModel::also_outputs`, which the target mod's overlap block reads: a rename of the Vanilla or CM
    /// folder, or a second tick, moves nothing else here.
    also_folders: Arc<[PathBuf]>,
    target: ModeKey,
    /// The scan database the statics rule read (design §5.1): a new scan changes the export blocks.
    scan_db: Option<PathBuf>,
    /// Its stamp as of the last `poll` (an external CLI scan shows on the next frame).
    scan: cs_pbr::Stamp,
    /// `AppModel::known_rev`: the scan's `supplies` decide which missing-map warnings a view keeps.
    known_rev: u64,
    /// Note HL: the target mod's read; the export-overlap block reads the stored path.
    target_mod_rev: u64,
    /// Note HF9: the export scope (`AppModel::scope_rev`): what `in_run` answers, so every cache here.
    scope: u64,
}

/// `AppModel::output_root()` and `also_outputs()` kept with what they are worked out from, so `view_key_matches` can read
/// them without building a path again. The inputs are the ones `review::writes_key` names for the root: the Also ticks (`sdc.toml`, `project`),
/// the Also location and the export folder (`sdc-project.toml`, `doc`), the folder names (`root`), `gui.toml`'s folder
/// when there is no document (`settings_export`), the target, and whether either document is read-only.
pub(crate) struct OutputMemo {
    project: u64,
    project_ro: bool,
    doc: u64,
    doc_ro: bool,
    target: ModeKey,
    root: Option<PathBuf>,
    settings_export: Option<PathBuf>,
    path: PathBuf,
    also: Arc<[PathBuf]>,
}

impl OutputMemo {
    fn new(m: &AppModel) -> Self {
        OutputMemo {
            project: m
                .project
                .as_ref()
                .map_or(0, crate::project::ProjectDoc::rev),
            project_ro: m.project.as_ref().is_some_and(|p| p.read_only()),
            doc: m.sets_doc.as_ref().map_or(0, crate::sets_doc::SetsDoc::rev),
            doc_ro: m.sets_doc.as_ref().is_some_and(|d| d.read_only()),
            target: m.mode_key(),
            root: m.root.clone(),
            settings_export: m.settings.export_folder.clone(),
            path: m.output_root(),
            also: m.also_outputs().into(),
        }
    }

    /// Whether the folders were worked out from what the model holds now. No allocation.
    fn current(&self, m: &AppModel) -> bool {
        self.project
            == m.project
                .as_ref()
                .map_or(0, crate::project::ProjectDoc::rev)
            && self.project_ro == m.project.as_ref().is_some_and(|p| p.read_only())
            && self.doc == m.sets_doc.as_ref().map_or(0, crate::sets_doc::SetsDoc::rev)
            && self.doc_ro == m.sets_doc.as_ref().is_some_and(|d| d.read_only())
            && self.target == m.mode_key()
            && self.root == m.root
            && self.settings_export == m.settings.export_folder
    }
}

/// What a texture's own `[files]` entry holds, of the fields the set editor's rows can reset (`AppModel::row_owns`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RowOwn {
    /// `resize` or `resize_relative_to`: the size reset clears both (`AppModel::clear_own_size`).
    pub resize: bool,
    /// Why a size pick is off (`out_size::size_write`).
    pub size_off: Option<&'static str>,
    pub alpha: bool,
    /// After a failed plan the switch must toggle the document's pick even if the job still shows its opposite.
    pub parallax_pick: Option<bool>,
    pub parallax: TableState,
    /// The rows below are answered for a packed output alone.
    pub format_off: Option<&'static str>,
    /// Why an acknowledgement has no table to go to.
    pub ack_off: Option<&'static str>,
    /// Its fill values, by channel (R to A).
    pub fills: [TableState; 4],
}

/// Whether a row's reset has something to clear, and why its edit is off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TableState {
    pub own: bool,
    pub off: Option<&'static str>,
}

/// Ruling 3b-F24: everything the From another set rows' settled check (`AppModel::settled_wait`) reads, so a cached
/// answer is reused only while none of it changed. `ViewKey` alone misses the mesh evidence and `sdc.toml`.
#[derive(Clone, PartialEq)]
pub(crate) struct PickKey {
    /// The views and what they read: the items (a landed plan), `inputs_rev` (the stored last inputs), the
    /// sets-document revision, the root, the output folder, the target, the scan and the export scope.
    view: ViewKey,
    /// The plan generation, bumped by every `replan`.
    generation: u64,
    /// `sdc.toml`'s revision (`ProjectDoc::rev`; a new project has another): `[files]` pins and aliases, `[export]`.
    project: Option<u64>,
    /// `evidence_rev`: the Tree_Anim and known-path scan evidence.
    evidence: u64,
    /// `mesh_rev`: the mesh votes, mesh alpha, clamp evidence and grass diffuses the plan request carries.
    mesh: u64,
    /// `plan_failed`.
    plan_failed: bool,
}

/// A click or key's action that waits a frame for a text field to commit (Note FC8).
pub type AfterCommit = Box<dyn FnOnce(&mut AppModel)>;

/// Note NW8: what Review's rows describe: the plan they came from, and the project edits made so far, since an edit
/// that starts no plan can still change what the export writes (the PGPatcher JSON's file name). Note IV: and the NIF
/// edit, which no plan or project edit follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowsRev {
    /// `AppModel::generation`.
    plan: u64,
    /// `AppModel::doc_edits`.
    edits: u64,
    /// `AppModel::nif_edit_rev`.
    nif: Option<u64>,
    /// `AppModel::nif_shown_rev`: the answer or the file on disk changed, which moves no edit.
    nif_shown: u64,
}

/// Ruling 3c-38: what an Export button saw when it fired (`AppModel::export_press`). A click the UI defers a frame
/// (`ui::after_commit`) carries it into the model call, which drops the click when the scope moved meanwhile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportPress {
    /// `AppModel::scope_rev` at the press.
    scope_rev: u64,
    /// Note NW8: the `AppModel::rows_rev` of the rows the press was made over; Review's Export writes only while it is
    /// still the model's, and never for `None` (a click whose press was not on an enabled Export).
    pub(crate) rows: Option<RowsRev>,
}

/// Note SQ: what the start of a Review export takes, for a run that writes nothing and hands it back.
struct HeldExport {
    export: export::ExportModel,
    review: Option<review::Review>,
    reencode_all: bool,
    /// What the export's Files rows need of the Also export they came from (`also_file`, the folder errors).
    also_error: Option<String>,
    also_phases: Vec<(engine::also::Phase, bool)>,
    also_written: Option<[PathBuf; 3]>,
}

/// E3: the whole project's keyed header terms and the keys they were read under.
type WholeAnswer = (ViewKey, ProblemsKey, review::WholeTerms);

/// E3 (rulings 3c-26, 3c-30): what a waiting click was made against. When its plan lands, any of these
/// that moved sends it to Review instead of writing: a safe answer for a change no clear site knows about. An input
/// that moves none of these starts a plan the click waits for, or is read fresh by the gate.
#[derive(Debug, Clone, PartialEq)]
struct ArmedWrite {
    /// Every change of scope bumps it (`set_scope`), Export set then Close included.
    scope_rev: u64,
    /// Where the write would go: `output_root()` and the chosen export folder.
    destination: (PathBuf, Option<PathBuf>),
    /// Rulings 3c-33 and 3c-40: where `output_root()` resolves on disk. The same path through a retargeted junction is
    /// another destination. Read once at the click, once at landing.
    resolved: Option<PathBuf>,
    /// The target mod's revision: its path is what the overlap blocker reads.
    target_mod_rev: u64,
    /// Re-encode all (`reencode_all`, the header's tick): it changes what the write does with existing outputs and
    /// moves nothing else.
    reencode_all: bool,
    /// The click already waited through its own source replan (`write_gate`): it never plans again.
    replanned: bool,
}

impl ArmedWrite {
    /// Two failed resolutions cannot confirm the destination, even when all recorded fields agree.
    fn matches_click(&self, other: &Self) -> bool {
        self.resolved.is_some() && self == other
    }
}

/// What a scan-database read reads: the mesh keys, the clamp-evidence keys, the database and its stamp.
type VoteInputs = (
    BTreeSet<String>,
    BTreeSet<String>,
    Option<PathBuf>,
    cs_pbr::Stamp,
);

/// Six-file cube items, each with the `[files]` keys of its other five faces (`cube_face_keys`).
type CubeFaces = Vec<(String, Vec<String>)>;

/// What a batch reads of the whole project once (`AppModel::begin_batch`).
struct BatchOnce {
    cubes: CubeFaces,
    /// Each cube item's own entry as the batch found it, in `cubes` order.
    entries: Vec<BTreeMap<String, serde_json::Value>>,
    /// Set by the batch's first Data pick.
    claims: Option<shared_alpha::DataClaims>,
    /// Set by the first type change that asks whether a write is safe.
    landed: std::cell::OnceCell<Arc<shared_alpha::Landed>>,
    /// The set views as a type change last read them.
    views: std::cell::RefCell<Option<Arc<pbr_follow::ViewIndex>>>,
    /// A settings batch writes many values, but its shader picks stay the same.
    group_ids: std::cell::OnceCell<Option<Arc<HashSet<String>>>>,
    /// The recorded PBR members whose file is gone have left `auto_pbr`.
    gone_dropped: bool,
    recipe_writable: std::cell::OnceCell<bool>,
    /// Members taking the same explicit type in this batch. The landed slots still hold their old types.
    type_picks: HashSet<String>,
    released_normals: Vec<String>,
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static SOURCE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static SHARED_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Tests (Note SH6): how many key comparisons the shared-pack guard of a partial plan has made on this thread.
#[cfg(feature = "test-hooks")]
pub fn shared_visits() -> usize {
    SHARED_VISITS.with(std::cell::Cell::get)
}

/// Tests (Note PB7): how many files' metadata the source check has read on this thread.
#[cfg(feature = "test-hooks")]
pub fn source_reads() -> usize {
    SOURCE_READS.with(std::cell::Cell::get)
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static FOLLOW_FOLDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Tests: how many keys of waiting edits `dirty_folded` has lower-cased on this thread.
#[cfg(feature = "test-hooks")]
pub fn follow_folds() -> usize {
    FOLLOW_FOLDS.with(std::cell::Cell::get)
}

/// Every file the plan reads for `item`, with the stamp it took: its job's, and those of the jobs it stands for.
fn planned_sources(item: &TextureItem) -> impl Iterator<Item = (&Path, Option<SourceStamp>)> {
    let others = item.other_sources.iter().map(|(p, s)| (p.as_path(), *s));
    job_sources(item).chain(others)
}

/// Every file the job reads, including the helpers of both the item and its bake normal.
fn job_sources(item: &TextureItem) -> impl Iterator<Item = (&Path, Option<SourceStamp>)> {
    item.job.iter().flat_map(|job| {
        let pack = job.pack.iter().flat_map(|pk| &pk.sources);
        let input = job
            .pack
            .is_none()
            .then_some((job.input.as_path(), job.source));
        let faces = job.cube.iter().flat_map(|c| &c.sources);
        let fills = job.fill.iter().chain(job.bake.iter().flat_map(|b| &b.fill));
        input
            .into_iter()
            .chain(
                pack.chain(fills.map(|f| &f.source))
                    .map(|s| (s.path.as_path(), s.stamp)),
            )
            .chain(faces.map(|s| (s.path.as_path(), s.stamp)))
            .chain(job.bake.iter().map(|b| (b.normal.as_path(), b.stamp)))
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AutomaticStep {
    FuzzSwitch,
    Recovery,
}

/// The Settings default below the project. A missing level means it varies by texture type.
pub(crate) struct InheritedRdo {
    pub(crate) level: Option<RdoLevel>,
    pub(crate) source: &'static str,
}

pub struct AppModel {
    pub recent: recent::RecentFolders,
    /// The looks at the Archives page's recent archives.
    pub recent_archives: recent::RecentFolders,
    /// The file pickers (Task 6); one dialog at a time, shared with the sub-models.
    pub picker: picker::Picker,
    pub settings: GuiSettings,
    pub settings_path: Option<PathBuf>,
    /// gui.toml as last loaded or written, and the hash of its bytes then (audit item 15, spec C12); `None`:
    /// no merge on the next save.
    settings_base: Option<crate::settings::MergeBase>,
    /// The last gui.toml write error shown (audit item 9: each distinct error is toasted once).
    settings_error: Option<String>,
    /// What the last recovery snapshot was taken at (audit item 11).
    recovery_key: Option<RecoveryKey>,
    /// Note FB5: the depth and push count that identify the toast's Undo step.
    crash_restore: Option<(usize, u64)>,
    /// A single-document reload drops Undo, but Save still needs the other document's candidates.
    restored_files: Vec<crate::crash_log::RecoveryFound>,
    /// Note NP2: a read-only document → the hash of the recovery its banner named. Only `refresh_banner` records it,
    /// from the discovery that draws the line, so a later crash's file moves the hold with the banner. Once the
    /// document is fixed and reloaded, that file alone skips the age test (fixing the document made it newer). An
    /// editable load drops it only when its discovery read everything.
    // shortcut: the hash is kept in memory only (owner, Note NP2). Quit, fix the file by hand and relaunch, and the
    // named recovery, now older than the document, is not offered, and the load names it as kept; persist the hash
    // beside the document if users ask for it back.
    held_recovery: std::collections::BTreeMap<PathBuf, String>,
    /// Note SH3: only the recoveries shown by this load or written by this process may go on Save.
    offered_recovery: crate::crash_log::Offered,
    /// VH8: a saved document's hash may retire a dated record but never authorizes deletion.
    recovery_release: std::collections::BTreeMap<PathBuf, String>,
    /// Bumped by `open_folder` and a new export: the drawer then forgets its cached file checks.
    pub drawer_epoch: u64,
    /// Bumped by `open_folder`: the UI then drops its Sets column modal and Slot commands (trace-debug #52).
    pub folder_epoch: u64,
    /// `%APPDATA%\sdc\config.toml`, set by `main`; `None` in tests so a developer's own config cannot leak in.
    pub user_config: Option<PathBuf>,
    /// `%APPDATA%\sdc\presets`, set by `main`; `None` in tests so a developer's own presets cannot leak in.
    pub user_presets: Option<PathBuf>,
    /// `(id, file)` of the user presets the last plan loaded (the preset inspector lists them).
    pub loaded_user_presets: Vec<(String, String)>,
    /// The last plan's suffix aliases (`PlanView::suffix_aliases`).
    pub suffix_aliases: std::collections::BTreeMap<String, String>,
    /// `(file, reason)` of the user preset files the last plan skipped (CFG-PRESET-SKIPPED; the inspector lists them).
    pub skipped_user_presets: Vec<(String, String)>,
    /// Note FC3 (Y4): the last plan's IN-UNREADABLE warnings, one Problems row each.
    pub unreadable: Vec<engine::codes::Warning>,
    pub layout_warning: Option<engine::codes::Warning>,
    pub skipped_sources: Option<String>,
    /// Note FC10 (item 27): the project files with the read-only flag, as of the last open, reload or save.
    pub read_only_flags: Vec<PathBuf>,
    /// Note FC3: the NIF edit's problems, handed over by `app.rs` each frame (`set_nif_problems`).
    pub nif_problems: Arc<Vec<meshes::NifProblem>>,
    /// The scan database the mesh votes read (`meshes::default_store_path()`), set by `main`; `None` in tests so a
    /// developer's scan cannot leak in.
    pub scan_db: Option<PathBuf>,
    /// The 3D previews' shader cache (`viewport3d::default_cache_dir()`), set by `main`; `None` in tests so no test
    /// compiles into or prunes the real cache.
    pub shader_cache: Option<PathBuf>,
    /// A running or stopped scan can leave origins disabled. Keep mesh evidence and "Used by meshes"
    /// until the next readable scan (TW1).
    pub scan_store_unsettled: bool,
    /// What `scan_store_unsettled` was when the running scan started (Note CW2: an error raised before `begin_scan` restores it).
    unsettled_before_scan: bool,
    /// Note FC13: a Meshes scan is running now, between `scan_started` and `scan_finished`; with
    /// `scan_store_unsettled` and no run, the last scan was stopped.
    pub scan_running: bool,
    /// `scan_db`'s stamp, taken once per frame in `poll` (REPORT #9: `view_key` does not stat it per call).
    scan_stamp: cs_pbr::Stamp,
    scans_finished: u64,
    /// The last scan-database read error logged (audit GM-5: each distinct error once).
    scan_db_error: Option<String>,
    /// S-shader-10: `shader::mesh_key` → what the scanned meshes report; sent as `BatchRequest::mesh_shaders`.
    pub mesh_votes: std::collections::BTreeMap<String, Vec<engine::shader::Shader>>,
    /// M6 Track E (DECISIONS Note U5): `shader::colour_mesh_key` → the alpha property of each scanned shape that uses
    /// the colour member; sent as `BatchRequest::mesh_alpha`.
    pub mesh_alpha: std::collections::BTreeMap<String, Vec<engine::shader::MeshAlpha>>,
    /// Note NR9: `edge_evidence::edge_key` → the clamp mode the scanned meshes agree on for both axes (only what
    /// `edge_evidence::recordable` can write into `[files]`), for the `mips.edge = auto` outputs of the last plan; sent
    /// as `BatchRequest::edge_evidence`.
    pub edge_evidence: std::collections::BTreeMap<String, engine::edge_evidence::EdgeEvidence>,
    /// Scan evidence for the Subsurface auto mode (DECISIONS AG102): `shader::colour_mesh_key` → whether any scanned
    /// source shape that uses the colour member is Tree_Anim (SLSF2 bit 29). Not sent to the engine. Written only
    /// through `set_tree_anim`: the cached `export_asks` is keyed on the `evidence_rev` it bumps.
    pub mesh_tree_anim: std::collections::BTreeMap<String, bool>,
    /// Bumped whenever `mesh_tree_anim` or `known` is replaced (DECISIONS AG109); part of `json_key`.
    pub evidence_rev: u64,
    /// Advanced when the export blocker list is dropped to be read again from the disk (`drop_blocks`); part of
    /// `json_key`, since the JSON editor's issues come from that list.
    pub(crate) blocks_rev: std::cell::Cell<u64>,
    /// Counts the new selections (set_selection: select all, clear, a click); a plan that prunes the selection is not one.
    /// The bulk type picker's pick belongs to the count it was made under.
    pub(crate) new_selections: u64,
    /// Ruling 3b-F24: bumped when a scan-database read replaces `mesh_votes`, `mesh_alpha`, `edge_evidence`,
    /// `gras_diffuses` or `gras_all_diffuses` with other values (`put_mesh_evidence`); part of `PickKey`.
    mesh_rev: u64,
    /// Complex grass design §5: the GRAS diffuses of the scan (`engine::grass::path_key` keys), read with the mesh
    /// evidence; sent as `BatchRequest::gras_diffuses`.
    pub gras_diffuses: std::collections::BTreeSet<String>,
    /// PBR grass design §4.2: every GRAS diffuse of the scan, TruePBR shapes kept, read with the mesh evidence; sent
    /// as `BatchRequest::gras_all_diffuses`.
    pub gras_all_diffuses: std::collections::BTreeSet<String>,
    /// GUI tweaks G1/G5: the texture and mesh paths of the last scan, for the path pickers. Written only through
    /// `set_known`: the cached `export_asks` is keyed on the `evidence_rev` it bumps.
    pub known: Arc<known_paths::KnownPaths>,
    /// Bumped by `set_known` when `known` changes; part of `ViewKey`, so a scan landing after the plan updates the
    /// set views (their missing-map warnings read `known.supplies`) without a new plan (Note HE4).
    known_rev: u64,
    /// Note HL: what the last read of the project's target mod found (`None` until it lands or with no target).
    pub(crate) target_mod: Option<Arc<target_mod::TargetMod>>,
    /// Why the last Choose… in the Map to target… dialog was refused; the dialog shows it in red.
    pub target_pick_error: Option<&'static str>,
    /// The newest `refresh_target_mod`; a read of an older one is dropped.
    pub(crate) target_mod_gen: u64,
    /// Part of `ViewKey`: the export-overlap block follows a new target at once.
    target_mod_rev: u64,
    /// Item 9: the selected texture's "Used by meshes" read (`used_by_for`).
    pub used_by: used_by::UsedByState,
    /// Note AN: the hover lists of PGPatcher-locked slots.
    pub original: used_by::OriginalState,
    /// G3: the TruePBR JSON editor is open (Note FB7: a centre tab, or its own window when popped out).
    pub json_editor_open: bool,
    /// Note AM: the preset creator is open (Note FB7: a centre tab, or its own window when popped out).
    pub presets_open: bool,
    /// Note FB7: the view the centre column shows in front (`centre_front` checks it is open and docked).
    pub centre_tab: CentreTab,
    /// Note FB7: Pop out shows the view in an OS window of its own; Dock brings it back to the centre.
    pub presets_popped: bool,
    pub json_editor_popped: bool,
    /// Note JI1: the Settings tab is open (a centre tab, or its own window when popped out, as Presets).
    pub settings_tab_open: bool,
    /// Refreshed when Settings opens and when a full plan lands while it is open.
    pub(crate) inherited_rdo: Option<InheritedRdo>,
    pub settings_tab_popped: bool,
    /// Reveal the front centre tab in the main window, including a Selection requested by a popped tool.
    pub reveal_centre: bool,
    /// A docked tool currently covers the Meshes list.
    pub centre_over_meshes: bool,
    /// Note AM: the presets folder as last scanned, and the creator's draft; made on first use (`presets_model`).
    pub presets: Option<presets::PresetsModel>,
    /// What the plan accepts (M6 Track E spec §2, DECISIONS Note U3): High suggestions, as the app runs. The M3-era test
    /// fixtures set `None` to keep their High members undecided, as the CLI does without the flag.
    pub accept: AcceptSuggestions,
    pub session: Option<Arc<Session>>,
    pub root: Option<PathBuf>,
    /// Neither document existed at open, and the project has yet to complete a Save.
    pub never_saved: bool,
    pub project: Option<ProjectDoc>,
    pub sets_doc: Option<crate::sets_doc::SetsDoc>,
    pub history: history::History,
    pub target: Target,
    pub targets_dir: Option<PathBuf>,
    pub(crate) targets: targets::WindowTargets,
    pub(crate) target_rules: Option<std::sync::Arc<engine::target_file::TargetRules>>,
    pub items: Vec<TextureItem>,
    /// How many of items are flagged changed_on_disk: set by the source check and by every landing that replaces items,
    /// so the Textures column reads it without a pass over the items.
    changed_count: usize,
    input_count: usize,
    pub sets: Vec<SetItem>,
    pub producers: BTreeMap<String, Vec<items::Producer>>,
    /// The export folder `sets` were planned with (audit 08c-3): set ids strip it, also while a re-plan for a new
    /// export folder runs. `None` before the first plan.
    sets_root: Option<PathBuf>,
    /// Game paths selected by PBR prefixes and TXST mappings. Only a successful full plan installs its paths.
    slot_paths: BTreeMap<engine::sets::OutputKey, PathBuf>,
    pending_slot_paths: BTreeMap<engine::sets::OutputKey, PathBuf>,
    /// Advances on item changes, check results and DDS tile images.
    items_rev: u64,
    /// The last `items_rev` from an item or set invalidation.
    item_content_rev: u64,
    /// Note FI15: the opened folder's output game paths and their revision (see `output_game_paths`).
    game_paths: (u64, Vec<String>),
    /// Note FI1: skipped DDS inputs' tile images by path, with the stamp they were decoded at; cleared on open and
    /// reload.
    dds_thumbs: std::collections::HashMap<PathBuf, (SourceStamp, Arc<Thumbnail>)>,
    /// The DDS tile images asked for and not landed yet (no second request while one is out; the repaint gate).
    dds_thumbs_asked: std::collections::HashMap<PathBuf, SourceStamp>,
    /// DDS tile images the decoder refused, with the stamp it refused (not read again until the file changes).
    dds_thumbs_failed: std::collections::HashMap<PathBuf, SourceStamp>,
    /// Shared by all DDS tile workers since the last open or reload.
    dds_thumbs_cancel: CancelToken,
    /// Paths sent to `spawn_dds_thumbs` so far (tests: a re-plan reuses the cache).
    #[cfg(feature = "test-hooks")]
    pub dds_thumb_requests: usize,
    /// The artist check results and what they were computed from (DECISIONS Note CL).
    pub(crate) check_state: checks::CheckState,
    /// Bumped whenever `last_inputs` changes: `engine_inputs` (so the export blocks) reads it.
    inputs_rev: u64,
    /// `TextureItem::key` to its index in `items` (audit 7).
    item_index: std::collections::HashMap<String, usize>,
    /// The cached set views and export blocks (DECISIONS Note Y7).
    views: std::cell::RefCell<ViewCache>,
    whole_views: std::cell::RefCell<ViewCache>,
    /// Ruling 3b-F24: the From another set rows' settled check (`settled_wait`) and the key it was computed under.
    pick_cache: std::cell::RefCell<Option<(PickKey, Option<&'static str>)>>,
    /// Note RL5: what is on disk at the slot paths no output is written to.
    slot_look: slot_paths::SlotLook,
    /// Note RL11: `deliver_queued` waits for `slot_look` (`deliver_looked`).
    delivery_due: bool,
    /// Since when the export that waits for it does, and whether the user was told (`tell_look_wait`).
    look_wait: Option<(Instant, bool)>,
    /// Tests: a look that has started gives no answer while this is on.
    #[cfg(feature = "test-hooks")]
    pub hold_slot_look: bool,
    retype_cache: std::cell::RefCell<Option<format_rule::TableAnswer>>,
    own_cache: std::cell::RefCell<file_tables::OwnCache>,
    /// K3: `review_json` for a view key, and when it was read; cleared with `review`.
    review_json_cache: std::cell::RefCell<Option<review::JsonCache>>,
    hair_records: std::cell::RefCell<Option<hair_json::RecordsSeen>>,
    /// E7: `review_writes` for its key, and when it was built; the footer draws from the `Arc`.
    review_writes_cache: std::cell::RefCell<Option<review::WritesCache>>,
    currency: review::Currency,
    /// E7 (test hook): the list Review showed when it opened (`open_review` takes it; `start_export_pass_with` takes
    /// `review`, so it cannot live there).
    #[cfg(feature = "test-hooks")]
    review_writes_open: std::cell::RefCell<Option<Arc<review::ReviewWrites>>>,
    /// E7 (test hook): how many times `review_writes` built its list.
    #[cfg(feature = "test-hooks")]
    pub(crate) review_writes_builds: std::cell::Cell<u64>,
    /// E7 (test hook, ruling 3c-49): how many file-system queries `review_writes` made (a cache hit makes none).
    #[cfg(feature = "test-hooks")]
    pub(crate) review_writes_fs: std::cell::Cell<u64>,
    /// E7 (test hook, ruling 3c-58): how many times `review_writes` read a borrowed copy's source.
    #[cfg(feature = "test-hooks")]
    pub(crate) review_writes_src_reads: std::cell::Cell<u64>,
    /// E7 (test hook): set while `review_writes` runs, so `output_root()` (which `view_key()` calls) counts itself in
    /// `review_writes_fs` wherever it is called from.
    #[cfg(feature = "test-hooks")]
    pub(crate) review_writes_probe: std::cell::Cell<bool>,
    /// E7 (ruling 3c-49): moves whenever `set_nif_review_rows` hands over rows that differ (a path, a block, a foreign
    /// file or an answer), so `review_writes`' key compares a number, not the rows.
    nif_rows_rev: u64,
    /// Note QG2: as `nif_rows_rev`, but only for what Review shows and would write; a press holds it.
    nif_shown_rev: u64,
    /// What the gates ask of `nif_rows` each frame, taken when the rows change.
    nif_due: review::NifDue,
    /// Note IV: `MeshesModel::nif_edit_rev`, handed over with the rows (`take_nif_review`) and before each poll.
    pub(crate) nif_edit_rev: Option<u64>,
    /// `MeshesModel::nif_edit_revs`, handed over with the rows.
    nif_row_revs: Vec<(String, u64)>,
    /// The rename dialog's last plan, for drawing only (Note FA).
    rename_cache: std::cell::RefCell<Option<rename::PlanCache>>,
    pub unmatched_keys: Vec<String>,
    /// The last full plan's CFG-KEY-IGNORED warnings (Note NQ9); a Messages row is logged when they change.
    pub ignored_keys: Vec<engine::codes::Warning>,
    /// The preset id the last plan resolved (empty before the first plan).
    pub batch_preset: String,
    /// The preset of the last plan where the project names none and it isn't the mode's default: the user config's.
    pub inherited_preset: Option<String>,
    /// While set, `edit_docs` changes the documents but neither records a step nor re-plans.
    batch: bool,
    /// What the batch read of the whole project at its start (Note PB5), from `begin_batch` to `release_batch`: longer
    /// than `batch`, as the shared-alpha step after the writes reads the cubes too.
    batch_once: Option<BatchOnce>,
    /// Note NF4: the history merge key of the step a batch records, when a write inside it queued a follow-up
    /// (`follow_key`); every follow-up of the batch carries it, so each joins the batch's one step.
    batch_merge: Option<String>,
    /// (texture, field) of each format or tag write the write guard refused inside a batch, so a bulk or copy report
    /// counts what landed (Note IP3).
    batch_refused: Vec<(String, String)>,
    /// What `dropped_fills` becomes with the step a batch records: `None` when no recipe was switched in it.
    batch_dropped: Option<std::collections::BTreeMap<String, String>>,
    /// Note PB5 (test hook): how many times the plan's items were scanned for six-file cubes.
    #[cfg(feature = "test-hooks")]
    cube_scans: std::cell::Cell<usize>,
    /// Note JS7 (N-33, N-37, N8-h): the fuzz switch and crash restore skip the shared-alpha follow-on
    /// and unlisting. History distinguishes the automatic subtype switch from a recovery of other fields.
    automatic_step: Option<AutomaticStep>,
    pub selection: Selection,
    /// F3a D1: the multi-selection; `selection` stays the active entry.
    pub multi: bulk::MultiSelection,
    /// F3a: the bulk panel's chip and last report.
    pub bulk: bulk::BulkState,
    pub filter: Filter,
    /// The Textures column's sort and tile size (item 8).
    pub prefs: texture_view::ColumnPrefs,
    pub(crate) texture_cache: std::cell::RefCell<texture_view::TextureViewCache>,
    pub search: String,
    /// The Sets column's search and filters (layout v2, R17).
    pub sets_filter: sets_filter::SetsFilter,
    /// Note FC13 (CD16): the filter that was on when sets were created, and their ids; shown until it changes.
    pub(crate) new_sets: Option<(sets_filter::SetsFilter, Vec<String>)>,
    pub(crate) sets_filter_cache: std::cell::RefCell<sets_filter::SetsFilterCache>,
    pub status_line: String,
    /// Item 20: the toasts and the Messages log (DECISIONS AG112-AG114); every status-line note also lands here.
    pub messages: messages::Messages,
    /// The bottom panel: open or collapsed, and its tab (layout v2 A1).
    pub bottom: bottom::BottomPanel,
    /// Review (R1): open while `Some`; it holds only what the user answered.
    pub review: Option<review::Review>,
    #[cfg(feature = "test-hooks")]
    pub(crate) problem_builds: std::cell::Cell<u64>,
    /// Final fix I2: whole `sets::build_views` builds (a splice is not one; see `sets::view_builds`).
    #[cfg(feature = "test-hooks")]
    pub(crate) view_builds: std::cell::Cell<u64>,
    #[cfg(feature = "test-hooks")]
    pub(crate) filter_builds: std::cell::Cell<u64>,
    /// Task 6: `bottom::problems` calls and `export_files` builds (see `bottom::problem_lookups`).
    #[cfg(feature = "test-hooks")]
    pub(crate) problem_lookups: std::cell::Cell<u64>,
    /// Review E2: the row scans `bottom::cached_tab_counts` ran (see `bottom::tab_count_scans`).
    #[cfg(feature = "test-hooks")]
    pub(crate) tab_count_scans: std::cell::Cell<u64>,
    /// Final fix wave R2: the reason scans `bottom::cached_set_reasons` ran (see `bottom::reason_scans`).
    #[cfg(feature = "test-hooks")]
    pub(crate) reason_scans: std::cell::Cell<u64>,
    #[cfg(feature = "test-hooks")]
    pub selection_builds: std::cell::Cell<u64>,
    #[cfg(feature = "test-hooks")]
    pub doc_block_reads: std::cell::Cell<u64>,
    #[cfg(feature = "test-hooks")]
    pub bulk_membership_scans: std::cell::Cell<u64>,
    /// Final wave Group 7: the set lookups `bottom::scope_label` ran (see `bottom::scope_label_lookups`).
    #[cfg(feature = "test-hooks")]
    pub(crate) scope_label_lookups: std::cell::Cell<u64>,
    #[cfg(feature = "test-hooks")]
    pub(crate) export_files_builds: std::cell::Cell<u64>,
    #[cfg(feature = "test-hooks")]
    pub(crate) json_due_builds: std::cell::Cell<u64>,
    /// E3 (ruling 3c-28): evaluations of the write-now rule (`writes_rule`); see `review::rule_reads`.
    #[cfg(feature = "test-hooks")]
    pub(crate) rule_reads: std::cell::Cell<u64>,
    /// E3 (ruling 3c-36): refreshes of the header's whole-project drawing cache; see `review::whole_disk_reads`.
    #[cfg(feature = "test-hooks")]
    pub(crate) whole_disk_reads: std::cell::Cell<u64>,
    /// Backlog L54: worker replies `poll` dropped for an old generation or token, by `StaleKind` (see `stale_replies_dropped`).
    #[cfg(feature = "test-hooks")]
    pub(crate) stale_drops: std::cell::Cell<[u32; 4]>,
    /// Task 5: set cards laid out (`sets_column::pill` calls); see `sets_filter::set_cards_drawn`.
    #[cfg(feature = "test-hooks")]
    pub(crate) set_cards_drawn: std::cell::Cell<u64>,
    /// Item 22: per-item DDS sizes by plan revision.
    pub sizes: out_size::SizeCache,
    /// A note in front of the counts: the step after open, or an Export cancelled by an edit (AF4).
    pub status_note: Option<String>,
    next_step_pending: bool,
    /// The sentence to retire on a replan or a change to Export without review.
    shown_next_step: Option<String>,
    /// "Undid: <label>" / "Redid: <label>" in front of the status line until the next edit (item 2).
    undo_note: Option<String>,
    /// When the note was set, and whether a plan has shown it: it goes with the next plan after that, or after 5 s.
    undo_note_at: Option<(Instant, bool)>,
    /// AM17: a banner `refresh_banner` does not build (the startup "Settings were not read"): kept on every rebuild
    /// until dismissed.
    pub kept_banner: Option<String>,
    pub banner: Option<String>,
    /// The lines of the last banner, so a rebuild logs only a line that is new (Note FB8).
    banner_logged: Vec<String>,
    /// Task 9 (Z11): the last "encoding follows type" cleanup, as (status-line text, hover listing every texture).
    pub encoding_note: Option<(String, String)>,
    /// Per packed output key: fills a recipe switch removed because the new recipe has no such channel.
    pub dropped_fills: std::collections::BTreeMap<String, String>,
    /// Note FC3: `history.pushes` when `dropped_fills` and `encoding_note` were written: their rows offer Undo
    /// while it still is.
    pub(crate) dropped_fills_step: u64,
    /// What the plans that gave the packed items were asked about their recipes (Note SN2).
    recipes_landed: items::Recipes,
    pub(crate) encoding_note_step: u64,
    /// Note NC5 (P1): the textures a preset switch kept on their format, as (key, "{name} stays on {format}: {reason}",
    /// pinned (format, tag)) lines, and `history.pushes` when they were written (their Problems rows offer Undo while it
    /// still is). Note NC13: a row shows only while the file's own pair is still the pinned one.
    pub pin_note: Option<(Vec<PinLine>, u64)>,
    pub dialog: Option<Dialog>,
    /// The answer to [`Dialog::NifUnsaved`]: a close may lose this edit, as long as it is not changed.
    pub lose_nif_edit: Option<u64>,
    /// Note RN3: the draft **Close without saving** was said for, until the next close check takes it.
    pub(crate) preset_close_yes: Option<presets::DraftContent>,
    /// Note RN3: the Rename or Pack form a close question covers, for the answer that keeps the window.
    displaced: Option<Dialog>,
    /// Note RN3: **Save** in the close question failed, so `displaced` comes back once no question is left.
    pub(crate) save_failed_at_close: bool,
    /// The Make marker cube dialog's colour and roughness.
    pub marker: marker::MarkerDraft,
    /// Which opening of Make marker cube owns a pending Save.
    marker_generation: u64,
    /// The last kept or failed marker write's note, shown inside the dialog (DT34); cleared when it opens.
    pub marker_note: Option<(messages::Severity, String)>,
    /// The Pack dialog's draft, its job and the result (Note IK9).
    pub pack: pack::PackModel,
    /// Note RF: the Files tab's **Old names**; it outlives the export (`ExportModel`).
    pub old_names: old_names::OldNames,
    /// F3b D4: the rename dialog's last applied recipe, offered again on the next open (this session only).
    pub last_recipe: rename::Recipe,
    /// The Copy JSON settings clipboard (SM-R1): kept across opening another project, never saved.
    pub json_clip: Option<set_json_copy::JsonClip>,
    /// The texture whose picture the centre shows. Never saved; it follows the selection (`follow_preview`).
    pub expanded: Option<String>,
    pub(crate) before_click: Option<bulk::BeforeClick>,
    /// Where `multi_in_effect` last found the active entry in `multi.keys`.
    multi_active_at: std::cell::Cell<usize>,
    /// Note RA3: the picture picked on the selected set's card: the texture whose settings the 3D view's settings window
    /// shows above the set's. Never saved. Every other selection clears it, as does its picture leaving the card.
    pub card_item: Option<String>,
    /// The slot each set's Match menu shows, by set id. Never saved: a slot the user chose is in
    /// `GuiSettings::match_slots` too (Note FC12).
    pub match_menu: BTreeMap<String, u8>,
    /// The ids of the sets whose Diffuse match row has no path yet. Never saved: with no derived path no `match1` key
    /// means "derived" and `match1 = ""` means off, so the documents can't hold that row.
    pub pending_diffuse: BTreeSet<String>,
    /// The ids of the sets whose **All slots** tick is on.
    pub all_slots: BTreeSet<String>,
    /// The sets whose ids the documents changed since the last landed plan: the folded id on screen, and the
    /// documents' own (`doc_id`).
    set_moves: HashMap<String, String>,
    /// A set's new id waits for the plan (`renaming`). It outlives `set_moves` when the documents are read again.
    ids_wait: bool,
    /// Moves when the sets on screen change ids: what holds one is dropped.
    pub ids_epoch: u64,
    /// Note RG4: moves when what waits for a plan no longer applies: the documents were read again, a step was undone or
    /// redone, or the plan failed.
    pub waits_epoch: u64,
    pub export: export::ExportModel,
    /// Note JA11: **Re-encode every output** in the Tools menu. Off at start and never saved: the next export
    /// encodes every output that has a record again (`OnExisting::Reencode`), and clears it as it starts (JA12).
    pub reencode_all: bool,
    /// Note SQ: the tick was moved since the running export started.
    reencode_touched: bool,
    pub preview: preview::PreviewModel,
    pub view: view::ViewState,
    /// The largest texture side the GPU takes; set from the renderer at start-up (M3a spec §6.5).
    pub gpu_max_dim: u32,
    /// False when eframe found no usable GPU adapter: the preview is off, everything else works (M3a spec §7).
    pub gpu_available: bool,
    /// Design §5.1, §6: the CS PBR scan reads (statics, EDID checks, the material-object picker).
    pub cs_pbr: cs_pbr::CsPbrScan,
    /// Keyboard navigation, the shortcut sheet and the command palette (items 5 and 19).
    pub nav: nav::Nav,
    /// The texture panel's groups a problem (or a Go to) holds open for the selected item; never saved.
    pub panel_forced: ForcedOpen,
    /// `output_root()` with its inputs (`view_key_matches`).
    output_root_memo: std::cell::RefCell<Option<OutputMemo>>,
    /// Explorer requests the app has not started yet (Task 5, `model::shell`).
    pub shell: Vec<shell::ShellRequest>,
    /// File-exists answers asked while drawing (the scan DB, Show in Explorer), re-checked at most once a second
    /// (AG128).
    pub stats: std::cell::RefCell<shell::StatCache>,
    /// Note ST1: the export folder as drawing reads it, and the looks at the sources on a return to the window.
    pub folder_looks: std::cell::RefCell<looks::FolderLooks>,
    pub source_looks: looks::SourceLooks,
    /// The project and export folder of a return to the window whose rechecks have not run (`take_due_rechecks`).
    rechecks_due: Option<(Option<PathBuf>, Option<PathBuf>)>,
    /// Note FC8: clicks and keys that waited one frame for a focused text field to commit (`ui::after_commit`); run
    /// first thing next frame, by `ui::run_deferred`.
    pub after_commit: Vec<AfterCommit>,
    /// Note NF4: the follow-ups queued for the settled plan, each with the history merge key of the step that queued it
    /// (`history::Follow`): a Format reset over an own BC1/BC3 weights pick, a preset switch's pins (Note NC5). The
    /// settled plan completes them in that step (`run_follow_ups`).
    follow: Vec<(history::Follow, String)>,
    /// Note NC5: an earlier switch's unsettled pins, set aside by a later switch (`set_preset`) as `follow` holds them;
    /// an Undo back to that switch queues them again (`requeue_pins`).
    held_pins: Vec<(history::Follow, String)>,
    /// Note NF4 (final re-review R4): the follow-up merge keys handed out so far (`follow_id`), never reset.
    follow_ids: u64,
    /// Note FI3: a re-encode step's history merge key; the FC1 recording its settled plan makes joins that step.
    reencode_follow: Option<String>,
    /// Note NW8: the edits that changed a project document so far (`record_step`). Not the documents' revisions, which
    /// an equal write moves too.
    doc_edits: u64,
    /// A Save report write is on a worker (AG130); the app keeps frames coming until it lands.
    pub report_saving: bool,
    /// "Show all in Meshes" asked for this texture (normalised scan path); app.rs switches the view (Note GC).
    pub show_in_meshes: Option<String>,
    /// A shape link in "Used by N meshes" was clicked; `SdcApp::route_3d` takes it and brings Meshes forward.
    pub show_mesh: Option<used_by::MeshPick>,
    /// The scan database the Meshes view reads and whether it is reading its rows, copied by `SdcApp::route_3d` each
    /// frame; the Used-by links stay off while either disagrees with the answer they would act on.
    pub meshes_store: Option<std::path::PathBuf>,
    pub meshes_rows_loading: bool,
    /// A NIF worklist row's fix: (NIF path, tab, field); app.rs switches to the Meshes view (NIF team, Note GD1).
    pub nif_tab_request: Option<(
        String,
        meshes::NifTab,
        Option<nif::fields::Field>,
        Option<nif::edit::validate::Target>,
    )>,
    /// Note FC1 (AM14): `Choose preset…` was clicked on this pass (`ctx.cumulative_pass_nr`); the header opens its
    /// Preset menu if it draws within two passes, and drops a stale request.
    pub choose_preset: Option<u64>,
    /// Note RH2: the palette asked for the header's MO2… menu, at this `Context::cumulative_pass_nr`.
    pub open_mo2: Option<u64>,
    /// Note RJ15: F2 asked for the Rename dialog of the set with this id; the next frame opens it.
    pub rename_set: Option<String>,
    /// The most recent automatic recording, shown under Notes.
    pub(crate) auto_note: Option<auto_record::AutoNote>,
    /// Fuzz-8: the settled plan after an open clears a `skin_albedo` recorded only because of a fuzz map. On by
    /// default; tests of `fuzz_recorded_skin` alone turn it off.
    pub switch_fuzz_on_open: bool,
    /// Fuzz-8: the switch's step while the recording that joins it is still to come.
    fuzz_switch: Option<auto_record::FuzzSwitch>,
    /// Fuzz-8: the switch was tried in this open (it runs once per open).
    fuzz_switch_checked: bool,
    /// Fuzz-8: the switch's Problems row, with Undo while its step is on top.
    pub(crate) fuzz_note: Option<auto_record::FuzzNote>,
    /// Note PV: `PlanView::skipped` of the last full plan.
    plan_skipped: Arc<[Skipped]>,
    joined_skips: std::cell::RefCell<Option<JoinedSkips>>,
    open_presets: std::cell::RefCell<Option<OpenPresets>>,
    choice_rows: std::cell::RefCell<bottom::ChoiceRows>,
    hold_cache: std::cell::RefCell<Option<(HoldKey, Option<String>)>>,
    /// Export was clicked while sources had changed: it starts when the fresh plan arrives.
    export_after_plan: bool,
    /// Note LY: the overwrite intent of the export `export_after_plan` waits with, taken at delivery. It is set and
    /// cleared with `export_after_plan`, so no later export can read it.
    queued_intent: Option<ExportIntent>,
    /// A click and its file count. Only a whole-project click may wait for an existing plan
    /// (3c-25). A settled scoped click may wait for its own reader check (TR3).
    armed: Option<(ArmedWrite, usize)>,
    /// E3: `writes_without_review()` as the last settled plan answered it, held while a plan is pending.
    settled_writes_now: bool,
    /// E3: `export_files()` as the last settled plan counted it; the held write-now label shows it.
    settled_export_files: usize,
    /// E3: depth of the worker-result handlers that can start the next plan of a chain (a landed plan's tail
    /// re-plans): inside one the pending state is continuous, so the held pair is not taken again.
    landing: u8,
    /// E3 (ruling 3c-14): set while the whole-project header answer is computed, so `export_scope()` reads `None` and
    /// view lookups use the separate whole-project cache.
    whole_view: std::cell::Cell<bool>,
    /// E3: the whole project's keyed header terms while a scope is set (`review::WholeTerms`).
    whole_cache: std::cell::RefCell<Option<WholeAnswer>>,
    /// E3 (ruling 3c-28): the whole project's filesystem-derived header terms while a scope is set, re-read once per
    /// `REVIEW_JSON_TTL` (`review::WholeDisk`). Drawing only.
    whole_disk: std::cell::RefCell<Option<review::WholeDisk>>,
    /// Review's Export was clicked while a plan or scan read was in flight: the export continues when it lands.
    continue_after_plan: Option<Continue>,
    /// The user chose to cancel the running export and then close or open: done when the export has ended.
    after_export: Option<AfterExport>,
    /// A folder to open once every focused field has committed (`ui::actions::keys`); a newer one replaces it.
    wanted_folder: Option<PathBuf>,
    /// A close or question owned by the shell, outside this model (Note TS6).
    pub(crate) shell_blocks_open: bool,
    /// What the running export writes afterwards (the JSON and the vanilla copies).
    pending_json: Option<pbr_export::PendingJson>,
    /// Design §5: the CS PBR files the running export writes afterwards.
    pending_cs: Option<cs_pbr_export::PendingCs>,
    /// Complex material design §6: the `<texture>.json` files the running export writes afterwards.
    pending_cm: Option<cm_json::PendingCm>,
    /// Note GI: the XPMF profiles the running export writes afterwards.
    pending_xpmf: Option<xpmf_json::PendingXpmf>,
    /// Note SG: the recorded XPMF profiles on disk (`refresh_left_profiles`).
    left_profiles: std::collections::BTreeMap<PathBuf, xpmf_json::LeftProfile>,
    /// The same for the recorded PGPatcher JSONs.
    left_jsons: std::collections::BTreeMap<PathBuf, xpmf_json::LeftProfile>,
    profile_look: Option<xpmf_json::ProfileLook>,
    /// Tests that exercise queued delivery take the answer on poll, as the window does (ST1).
    #[cfg(feature = "test-hooks")]
    pub defer_profile_answers: bool,
    /// The `.csskin.json` files the running export writes afterwards.
    pending_cs_skin: Option<cs_skin_json::PendingCsSkin>,
    /// Note PP: the hair JSON files the running export writes or corrects afterwards.
    pending_hair: Option<hair_json::PendingHair>,
    /// Note FC5: the NIF edits Review lists, as `app.rs` hands them over each frame (`MeshesModel::nif_review_rows`).
    pub(crate) nif_rows: Vec<meshes::NifReviewRow>,
    /// Note RD: the data paths of the `nif_rows` an approval that waits in Review answered at the hand-over.
    nif_rows_approved: Vec<String>,
    /// Note FC5: Review's Keep/Overwrite for a foreign NIF, for `app.rs` to pass to `MeshesModel::set_nif_answer`.
    pub nif_answer_request: Option<(String, meshes::export::GuardChoice, [u8; 32])>,
    /// Note FC5 (GD29): Review closed or the project changed; `app.rs` calls `MeshesModel::clear_nif_answers`.
    pub nif_clear_answers_request: bool,
    /// Note FC5 (GD2): the NIF footer's `Review…`; `app.rs` sets it and `poll` opens Review, in the view on show (GF1).
    pub open_review_request: bool,
    /// Note GF2: a foreign NIF row's `Diff…` in Review (its data path); `app.rs` calls `MeshesModel::show_nif_diff`.
    pub nif_diff_request: Option<String>,
    /// Note FC5: the running export was started by Review's Export and not cancelled: the NIF edits export after it.
    nif_export_queued: Option<review::ReviewedNif>,
    /// Note SQ: the print of the last full plan that landed, and what the running Review export's start took.
    plan_print: Option<Arc<engine::print::PlanPrint>>,
    held_export: Option<Box<HeldExport>>,
    /// The finished run's approved NIF edit, handed to the app once. An empty path list authorizes no files.
    nif_export_due: Option<review::ReviewedNif>,
    /// Note LY: the approvals of an overwrite with no project, for `app.rs` to run the one NIF export they belong to.
    nif_approvals: Option<Approvals>,
    /// Note CN: the last Also export's phase error (CN56), so its end is logged as an error, not a success.
    also_error: Option<String>,
    /// Note FW1: the phases the last Also export ran, each with whether it had failed files or an error. Empty for a
    /// plain export. The CM and XPMF JSON read their own phase here.
    also_phases: Vec<(engine::also::Phase, bool)>,
    /// Note CN: the three folders the last Also export wrote (`also_file`).
    also_written: Option<[PathBuf; 3]>,
    /// Final review I2: the Also worker waits on this for the files the JSON finishers wrote into the PBR folder.
    also_reply: Option<Sender<Vec<PathBuf>>>,
    /// Final review I2: the files the JSON finishers wrote (or found current) in this export.
    also_json: Vec<PathBuf>,
    /// Final review I2: the token `export_ended` took, re-armed while the walk runs.
    also_cancel: Option<CancelToken>,
    /// Final review I2: `Some` while the walk runs: the export's failure, shown when they end.
    also_tail: Option<Option<String>>,
    /// Note HF9: Export set / group / N sets, from the click until Review closes or the export ends.
    export_scope: Option<export_scope::ExportScope>,
    /// Bumped with every scope change; part of the view key, so every count and list cached there follows it.
    scope_rev: u64,
    /// The export that was in the way of a close has ended; the window may close now (see `take_close_ready`).
    close_ready: bool,
    /// The engine inputs the latest plan was requested with (DECISIONS P1: two-pass planning).
    last_inputs: Option<EngineInputs>,
    /// Membership edits applied to the sets on screen. A newer request can still be in flight.
    landed_membership: Vec<engine::sets::SetEdit>,
    /// Only a successful landing can establish that a share read a file (VA2).
    landed_shares: Option<sets::ShareSnapshot>,
    /// Last resolved shares whose source could not be read on the latest landing (TE4).
    uncertain_shares: Vec<sets::SharedNow>,
    /// Automatic re-plans in a row because the inputs changed; bounded so a bug can never loop.
    auto_replans: u8,
    /// A cleanup waiting for the plan that shows its new defaults (the note is written then).
    type_pending: Option<encoding_follow::Pending>,
    /// The sub-types before the plan chain in flight (`settle_types` compares them with the final pass).
    type_base: Option<std::collections::HashMap<String, Subtype>>,
    /// Type choices waiting for the plan that settles them: the settled plan says which made a new set (E8).
    /// Each item's place in the order they were made.
    pending_new_sets: std::collections::HashMap<String, usize>,
    /// The folder the pending choices were made in and every card ID listed before the first of them.
    carded_before: Option<(PathBuf, Vec<String>)>,
    /// The user step that started the chain in flight (`History::pushes` as it left it): its cleanup folds into that
    /// step while it is the last one (Note PB6).
    type_cause: Option<u64>,
    /// One-shot guard: the chain in flight is a cleanup's own replan.
    type_cleaned: bool,
    /// Generation of the latest scan-database read, and (generation, continues `apply_plan`) while it is pending.
    votes_gen: u64,
    votes_pending: Option<(u64, bool)>,
    /// Generation of the latest known-paths read; a scan start or a newer read makes an older answer stale (NW10).
    known_gen: u64,
    /// A known-paths read of `known_gen` is in flight; a scan start that drops it sets `known_reread` (NW10).
    known_pending: bool,
    known_reread: bool,
    /// A mesh-evidence read was answered with what is kept, because a scan had the store unsettled.
    votes_reread: bool,
    /// Note FL6: the inputs (mesh keys, database, its stamp) of the pending read, and of the last read that landed
    /// from the database. A post-plan read with the landed read's inputs lands at once (`refresh_mesh_votes`).
    votes_inputs: Option<VoteInputs>,
    votes_read: Option<VoteInputs>,
    generation: u64,
    planning: Option<CancelToken>,
    /// See `drop_edits_to_close`.
    plan_if_kept: bool,
    /// A focus check saw another window's save during an export. Recheck after the last writer (TX3).
    hand_edit_waiting: bool,
    definitions_waiting: bool,
    /// Ruling 3b-F21: the last full plan failed, or `sdc.toml` can't be used, so the items are still the plan before it;
    /// set by `no_plan_lands`, cleared by a successful full plan. A From another set pick waits (`pick_waits`).
    plan_failed: bool,
    /// Note PX: that failure's exit code, until a full plan succeeds. An `sdc.toml` that can't be used starts no plan, so
    /// its code is the project's load error (`ProjectDoc::read_only`), not this.
    pub plan_exit_code: Option<i32>,
    /// The reason still applies after another action changes the status line.
    plan_failure: Option<String>,
    /// Fast re-plan (R2 §5): bumped by every `replan`; its partial and its full plan carry this value.
    pub edit_seq: u64,
    /// The `edit_seq` of the newest partial or full plan that landed: an older partial is dropped.
    pub applied_seq: u64,
    /// The `[files]` keys changed since the last landed full plan (`apply_plan` clears it). A partial is sent the
    /// current entries of all of them, so it is idempotent.
    pub dirty_keys: BTreeSet<String>,
    /// A partial of the current `edit_seq` is in flight.
    pub partial_pending: bool,
    /// The newest partial `seq` issued, shared with the partial workers: an older one skips its work.
    partial_latest: Arc<std::sync::atomic::AtomicU64>,
    /// `[files]` of the latest plan's request (`dirty_keys` grows by what differs from the next one).
    plan_files: BTreeMap<String, serde_json::Value>,
    /// `(edit_seq, request signature without [files])` of the full plan in flight.
    plan_sig: (u64, u64),
    /// The request signature of the last landed full plan: a partial is sent only while the request still has it.
    landed_sig: Option<u64>,
    /// TJ4 also needs [files] and edits to the sets document outside the plan request.
    plan_docs: [u64; 2],
    landed_docs: Option<[u64; 2]>,
    /// Tests: `Partial` and `Planned` messages are parked (`take_held`) instead of handled, so a test can deliver
    /// them in the order it wants.
    #[cfg(feature = "test-hooks")]
    pub hold_plan_results: bool,
    #[cfg(feature = "test-hooks")]
    pub before_export_worker: Option<fn(&AppModel)>,
    /// Tests: runs before each file `command::inventory::inspect` reads itself.
    #[cfg(feature = "test-hooks")]
    pub before_look: Option<fn(&AppModel)>,
    /// Tests: runs once, when the engine is done and before the first JSON or copy.
    #[cfg(feature = "test-hooks")]
    pub before_finishers: Option<export_mode::TestHook>,
    /// Tests: how often `dds_sources` went through the items.
    #[cfg(feature = "test-hooks")]
    pub dds_indexes: std::cell::Cell<u32>,
    /// Tests: runs once, when an Also export's JSON is written and before its folders are walked.
    #[cfg(feature = "test-hooks")]
    pub before_walk: Option<export_mode::TestHook>,
    /// Tests: runs once, right after the write gate's source walk and before its eligibility read (`set_after_walk`).
    #[cfg(feature = "test-hooks")]
    after_walk: Option<Box<dyn FnOnce()>>,
    /// Tests (Note JS7, N8-i): the shared-alpha follow-on's file writes fail, as a `[files]` entry that is not a table
    /// would make them.
    #[cfg(feature = "test-hooks")]
    pub fail_shared_alpha_write: bool,
    #[cfg(feature = "test-hooks")]
    held: Vec<WorkerMsg>,
    /// Item 13: (done, total) of the plan in flight, from `PlanProgress`; `None` once it lands.
    pub plan_progress: Option<(usize, usize)>,
    /// The cause of the latest plan started (it stays after the plan lands); words its status line and progress text.
    pub plan_cause: PlanCause,
    /// While a folder's first plan is in flight: the folder open before it (`None`: none), Recent as it was, and that
    /// folder's undo history, selection and saved texts (Note FC12). Cancel goes back to all of them.
    opening: Option<Opening>,
    /// The last open was cancelled with no folder to go back to (the empty state says so).
    open_cancelled: bool,
    /// Note PX: `sdc export` runs this model; `None` in the window.
    pub export_mode: Option<export_mode::ExportMode>,
    /// Note PX27: what the last open in export mode found in `sdc-project.toml` that can't be used. Empty in the window.
    pub project_cleaned: crate::project_clean::Cleaned,
    tx: Sender<WorkerMsg>,
    rx: Receiver<WorkerMsg>,
}

impl AppModel {
    pub fn new(
        settings: GuiSettings,
        settings_path: Option<PathBuf>,
        session: Arc<Session>,
    ) -> AppModel {
        AppModel::with_loaded_settings(settings, settings_path, None, session)
    }

    /// [`AppModel::new`] with the hash of the gui.toml bytes `settings` were loaded from
    /// ([`GuiSettings::load_hashed`]), which the first merging save starts from (FS-C97). `new` passes none, so its
    /// first save merges.
    pub fn with_loaded_settings(
        settings: GuiSettings,
        settings_path: Option<PathBuf>,
        loaded_sha256: Option<String>,
        session: Arc<Session>,
    ) -> AppModel {
        let mut m = AppModel::placeholder(settings);
        // FS-C97: the base is the read that supplied `settings`, never a later one. Without its hash (a file that was
        // absent, locked at launch (#45) or not read here) the first save merges what the file holds then.
        m.settings_base = settings_path
            .as_ref()
            .map(|_| (m.settings.clone(), loaded_sha256));
        m.settings_path = settings_path;
        m.session = Some(session);
        m
    }

    /// A model with no session: it draws, it never plans.
    pub fn placeholder(settings: GuiSettings) -> AppModel {
        let (tx, rx) = channel();
        let preview = preview::PreviewModel::new(settings.live_encode);
        AppModel {
            recent: Default::default(),
            recent_archives: recent::RecentFolders::archives(),
            picker: picker::Picker::default(),
            settings,
            settings_path: None,
            settings_base: None,
            settings_error: None,
            recovery_key: None,
            crash_restore: None,
            restored_files: Vec::new(),
            held_recovery: Default::default(),
            offered_recovery: Default::default(),
            recovery_release: Default::default(),
            drawer_epoch: 0,
            folder_epoch: 0,
            user_config: None,
            user_presets: None,
            loaded_user_presets: vec![],
            suffix_aliases: Default::default(),
            skipped_user_presets: vec![],
            unreadable: vec![],
            layout_warning: None,
            skipped_sources: None,
            read_only_flags: vec![],
            nif_problems: Default::default(),
            scan_db: None,
            shader_cache: None,
            scan_store_unsettled: false,
            unsettled_before_scan: false,
            scan_running: false,
            scan_stamp: None,
            scans_finished: 0,
            scan_db_error: None,
            mesh_votes: Default::default(),
            mesh_alpha: Default::default(),
            edge_evidence: Default::default(),
            mesh_tree_anim: Default::default(),
            evidence_rev: 0,
            blocks_rev: std::cell::Cell::new(0),
            new_selections: 0,
            mesh_rev: 0,
            gras_diffuses: Default::default(),
            gras_all_diffuses: Default::default(),
            known: Default::default(),
            known_rev: 0,
            target_mod: None,
            target_mod_gen: 0,
            target_pick_error: None,
            target_mod_rev: 0,
            used_by: Default::default(),
            original: Default::default(),
            json_editor_open: false,
            presets_open: false,
            centre_tab: CentreTab::Selection,
            presets_popped: false,
            json_editor_popped: false,
            settings_tab_open: false,
            inherited_rdo: None,
            settings_tab_popped: false,
            reveal_centre: false,
            centre_over_meshes: false,
            presets: None,
            accept: AcceptSuggestions::High,
            session: None,
            root: None,
            never_saved: false,
            project: None,
            sets_doc: None,
            history: history::History::default(),
            target: Target::Cs,
            target_rules: None,
            targets_dir: crate::targets_dir().ok(),
            targets: Default::default(),
            items: vec![],
            changed_count: 0,
            input_count: 0,
            items_rev: 0,
            item_content_rev: 0,
            game_paths: (0, vec![]),
            dds_thumbs: Default::default(),
            dds_thumbs_asked: Default::default(),
            dds_thumbs_failed: Default::default(),
            dds_thumbs_cancel: CancelToken::default(),
            #[cfg(feature = "test-hooks")]
            dds_thumb_requests: 0,
            check_state: Default::default(),
            inputs_rev: 0,
            item_index: Default::default(),
            views: Default::default(),
            whole_views: Default::default(),
            pick_cache: Default::default(),
            slot_look: Default::default(),
            delivery_due: false,
            look_wait: None,
            #[cfg(feature = "test-hooks")]
            hold_slot_look: false,
            retype_cache: Default::default(),
            own_cache: Default::default(),
            review_json_cache: Default::default(),
            hair_records: Default::default(),
            review_writes_cache: Default::default(),
            currency: Default::default(),
            #[cfg(feature = "test-hooks")]
            review_writes_open: Default::default(),
            #[cfg(feature = "test-hooks")]
            review_writes_builds: Default::default(),
            #[cfg(feature = "test-hooks")]
            review_writes_fs: Default::default(),
            #[cfg(feature = "test-hooks")]
            review_writes_src_reads: Default::default(),
            #[cfg(feature = "test-hooks")]
            review_writes_probe: Default::default(),
            nif_rows_rev: 0,
            nif_shown_rev: 0,
            nif_due: Default::default(),
            nif_edit_rev: None,
            nif_row_revs: vec![],
            rename_cache: Default::default(),
            sets: vec![],
            producers: BTreeMap::new(),
            sets_root: None,
            slot_paths: BTreeMap::new(),
            pending_slot_paths: BTreeMap::new(),
            unmatched_keys: vec![],
            ignored_keys: vec![],
            batch_preset: String::new(),
            inherited_preset: None,
            batch: false,
            batch_once: None,
            batch_merge: None,
            batch_refused: vec![],
            batch_dropped: None,
            #[cfg(feature = "test-hooks")]
            cube_scans: Default::default(),
            automatic_step: None,
            selection: Selection::None,
            multi: Default::default(),
            bulk: Default::default(),
            filter: Filter::default(),
            prefs: Default::default(),
            texture_cache: Default::default(),
            search: String::new(),
            sets_filter: Default::default(),
            new_sets: None,
            sets_filter_cache: Default::default(),
            status_line: String::new(),
            messages: Default::default(),
            bottom: Default::default(),
            review: None,
            #[cfg(feature = "test-hooks")]
            problem_builds: Default::default(),
            #[cfg(feature = "test-hooks")]
            view_builds: Default::default(),
            #[cfg(feature = "test-hooks")]
            filter_builds: Default::default(),
            #[cfg(feature = "test-hooks")]
            problem_lookups: Default::default(),
            #[cfg(feature = "test-hooks")]
            tab_count_scans: Default::default(),
            #[cfg(feature = "test-hooks")]
            reason_scans: Default::default(),
            #[cfg(feature = "test-hooks")]
            selection_builds: Default::default(),
            #[cfg(feature = "test-hooks")]
            doc_block_reads: Default::default(),
            #[cfg(feature = "test-hooks")]
            bulk_membership_scans: Default::default(),
            #[cfg(feature = "test-hooks")]
            scope_label_lookups: Default::default(),
            #[cfg(feature = "test-hooks")]
            export_files_builds: Default::default(),
            #[cfg(feature = "test-hooks")]
            json_due_builds: Default::default(),
            #[cfg(feature = "test-hooks")]
            rule_reads: Default::default(),
            #[cfg(feature = "test-hooks")]
            whole_disk_reads: Default::default(),
            #[cfg(feature = "test-hooks")]
            stale_drops: Default::default(),
            #[cfg(feature = "test-hooks")]
            set_cards_drawn: Default::default(),
            sizes: Default::default(),
            status_note: None,
            next_step_pending: false,
            shown_next_step: None,
            undo_note: None,
            undo_note_at: None,
            dropped_fills: Default::default(),
            dropped_fills_step: 0,
            recipes_landed: Default::default(),
            encoding_note_step: 0,
            pin_note: None,
            kept_banner: None,
            banner: None,
            banner_logged: vec![],
            encoding_note: None,
            dialog: None,
            lose_nif_edit: None,
            preset_close_yes: None,
            displaced: None,
            save_failed_at_close: false,
            marker: Default::default(),
            marker_generation: 0,
            marker_note: None,
            pack: Default::default(),
            old_names: Default::default(),
            last_recipe: Default::default(),
            json_clip: None,
            expanded: None,
            before_click: None,
            multi_active_at: Default::default(),
            card_item: None,
            match_menu: Default::default(),
            pending_diffuse: Default::default(),
            all_slots: Default::default(),
            set_moves: Default::default(),
            ids_wait: false,
            ids_epoch: 0,
            waits_epoch: 0,
            export: export::ExportModel::default(),
            reencode_all: false,
            preview,
            view: view::ViewState::default(),
            gpu_max_dim: 16384,
            gpu_available: true,
            export_after_plan: false,
            queued_intent: None,
            armed: None,
            settled_writes_now: false,
            settled_export_files: 0,
            landing: 0,
            whole_view: std::cell::Cell::new(false),
            whole_cache: std::cell::RefCell::new(None),
            whole_disk: std::cell::RefCell::new(None),
            continue_after_plan: None,
            after_export: None,
            wanted_folder: None,
            shell_blocks_open: false,
            pending_json: None,
            pending_cs: None,
            pending_cm: None,
            pending_xpmf: None,
            left_profiles: Default::default(),
            left_jsons: Default::default(),
            profile_look: None,
            #[cfg(feature = "test-hooks")]
            defer_profile_answers: false,
            pending_cs_skin: None,
            pending_hair: None,
            nif_rows: vec![],
            nif_rows_approved: vec![],
            nif_answer_request: None,
            nif_clear_answers_request: false,
            open_review_request: false,
            nif_diff_request: None,
            nif_export_queued: None,
            plan_print: None,
            reencode_touched: false,
            held_export: None,
            nif_export_due: None,
            nif_approvals: None,
            also_error: None,
            also_phases: Vec::new(),
            also_written: None,
            also_reply: None,
            also_json: Vec::new(),
            also_cancel: None,
            also_tail: None,
            export_scope: None,
            scope_rev: 0,
            close_ready: false,
            cs_pbr: Default::default(),
            nav: Default::default(),
            panel_forced: ForcedOpen::default(),
            output_root_memo: Default::default(),
            shell: Vec::new(),
            stats: Default::default(),
            folder_looks: Default::default(),
            source_looks: Default::default(),
            rechecks_due: None,
            after_commit: Vec::new(),
            follow: Vec::new(),
            held_pins: Vec::new(),
            follow_ids: 0,
            reencode_follow: None,
            doc_edits: 0,
            report_saving: false,
            show_in_meshes: None,
            show_mesh: None,
            meshes_store: None,
            meshes_rows_loading: false,
            nif_tab_request: None,
            choose_preset: None,
            open_mo2: None,
            rename_set: None,
            auto_note: None,
            switch_fuzz_on_open: true,
            fuzz_switch: None,
            fuzz_switch_checked: false,
            fuzz_note: None,
            plan_skipped: Default::default(),
            joined_skips: Default::default(),
            open_presets: Default::default(),
            choice_rows: Default::default(),
            hold_cache: Default::default(),
            last_inputs: None,
            landed_membership: Vec::new(),
            landed_shares: None,
            uncertain_shares: vec![],
            auto_replans: 0,
            type_pending: None,
            type_base: None,
            pending_new_sets: Default::default(),
            carded_before: None,
            type_cause: None,
            type_cleaned: false,
            votes_gen: 0,
            votes_pending: None,
            known_gen: 0,
            known_pending: false,
            known_reread: false,
            votes_reread: false,
            votes_inputs: None,
            votes_read: None,
            generation: 0,
            planning: None,
            plan_if_kept: false,
            hand_edit_waiting: false,
            definitions_waiting: false,
            plan_failed: false,
            plan_exit_code: None,
            plan_failure: None,
            edit_seq: 0,
            applied_seq: 0,
            dirty_keys: Default::default(),
            partial_pending: false,
            partial_latest: Default::default(),
            plan_files: Default::default(),
            plan_sig: (0, 0),
            landed_sig: None,
            plan_docs: [0; 2],
            landed_docs: None,
            #[cfg(feature = "test-hooks")]
            hold_plan_results: false,
            #[cfg(feature = "test-hooks")]
            before_export_worker: None,
            #[cfg(feature = "test-hooks")]
            before_look: None,
            #[cfg(feature = "test-hooks")]
            before_finishers: None,
            #[cfg(feature = "test-hooks")]
            dds_indexes: Default::default(),
            #[cfg(feature = "test-hooks")]
            before_walk: None,
            #[cfg(feature = "test-hooks")]
            after_walk: None,
            #[cfg(feature = "test-hooks")]
            fail_shared_alpha_write: false,
            #[cfg(feature = "test-hooks")]
            held: vec![],
            plan_progress: None,
            plan_cause: PlanCause::Open,
            opening: None,
            open_cancelled: false,
            export_mode: None,
            project_cleaned: Default::default(),
            tx,
            rx,
        }
    }

    pub fn open_folder(&mut self, root: PathBuf) {
        self.open_folder_listed(root, true);
    }

    /// `open_folder`; `list` puts `root` first in Recent. Cancel goes back without it: it has put Recent back itself,
    /// and the user may have removed that folder since (Note RJ6).
    fn open_folder_listed(&mut self, root: PathBuf, list: bool) {
        self.open_with_documents(root, list, None);
    }

    /// A dry run of --save opens the same documents it would have written.
    fn open_with_documents(
        &mut self,
        root: PathBuf,
        list: bool,
        documents: Option<(ProjectDoc, crate::sets_doc::SetsDoc)>,
    ) {
        self.cancel_opens("another folder opened");
        self.hand_edit_waiting = false;
        self.definitions_waiting = false;
        self.recent.opened(&root);
        self.drop_queued_overwrite(dropped::FOLDER);
        self.next_step_pending = true;
        self.open_cancelled = false;
        // Whatever was pending for the previous folder no longer applies (spec §8).
        self.displaced = None;
        self.after_export = None;
        self.pending_json = None;
        self.pending_cs = None;
        self.pending_cm = None;
        self.pending_xpmf = None;
        self.pending_cs_skin = None;
        self.pending_hair = None;
        self.nif_export_queued = None;
        // Note LY: an export whose NIF edits are dropped here ends now.
        if std::mem::take(&mut self.export.finish_after_nif) {
            self.finish_export_result();
        }
        self.nif_export_due = None;
        self.nif_approvals = None;
        self.follow.clear();
        self.held_pins.clear();
        self.reencode_follow = None;
        self.after_commit.clear();
        // Every dialog that can be open here belongs to the previous folder (`OpenUnsaved` and `ExportRunning`
        // were answered to get here).
        self.dialog = None;
        // Audit 2026-10-14 finding 2, Review Focus 2: Review and its ticks belong to the previous folder; a queued
        // Review export (cleared below) must not continue into an export of this one.
        self.close_review();
        // An export waiting for a plan of the previous folder no longer applies.
        self.export_after_plan = false;
        self.queued_intent = None;
        self.disarm_write();
        self.continue_after_plan = None;
        self.last_inputs = None;
        self.landed_membership.clear();
        self.slot_paths.clear();
        self.pending_slot_paths.clear();
        self.inputs_rev += 1;
        self.auto_replans = 0;
        self.reset_type_follow();
        self.drop_pending_votes();
        // Fast re-plan: a partial of the previous folder in flight is dropped, and this folder starts unplanned.
        self.applied_seq = self.edit_seq;
        self.dirty_keys.clear();
        self.plan_files.clear();
        self.landed_sig = None;
        self.landed_docs = None;
        self.partial_pending = false;
        // Another folder's item keys can be the same strings: its list must not show here.
        self.used_by.current = None;
        self.used_by.wanted = None;
        self.used_by_scan_changed();
        // The source sizes read for the previous folder (AG129: the cache would grow for the whole session).
        self.sizes.clear_folder();
        // Audit item 22: the previous folder's file checks would stay for the session.
        self.stats.borrow_mut().clear();
        self.folder_looks.get_mut().stale();
        // Note FI1: the previous folder's DDS tile images.
        self.clear_dds_thumbs();
        self.drawer_epoch += 1;
        self.folder_epoch += 1;
        self.dropped_fills.clear();
        self.scan_db_error = None;
        let same_folder = self.root.as_ref() == Some(&root);
        // A Problems filter on a set names a set of this folder: another folder's sets are other sets (final wave
        // Group 3). A cancelled open goes back to the previous folder without it.
        if !same_folder {
            use bottom::ProblemsFilter::{Set, SetChecks, SetNotes};
            if matches!(
                self.bottom.filter,
                Some(Set(_) | SetNotes(_) | SetChecks(_))
            ) {
                self.bottom.filter = None;
            }
        }
        let config = self
            .export_mode
            .as_ref()
            .and_then(|mode| mode.flags.config.as_deref());
        self.never_saved = config.is_none()
            && !root.join("sdc.toml").exists()
            && !root.join("sdc-project.toml").exists();
        let on_disk = self.disk_hashes();
        self.reset_plan_state();
        let (mut project, mut sets) = documents.unwrap_or_else(|| {
            (
                ProjectDoc::open(&root),
                crate::sets_doc::SetsDoc::open(&root),
            )
        });
        if let Some(mode) = &self.export_mode {
            if let Some(id) = &mode.settings.preset {
                project.set_preset(Some(id));
            }
        }
        self.project = Some(project);
        // Before anything reads the sets: a plan can rename one (Note PZ).
        self.project_cleaned = match self.export_mode {
            Some(_) => sets.clean(),
            None => Default::default(),
        };
        self.sets_doc = Some(sets);
        self.drop_undo_note();
        // Note FC12: the previous folder's history and selection are kept until this open completes (Cancel).
        let kept = (std::mem::take(&mut self.history), self.selection.clone());
        // `pushes` never goes back (FC3's rows compare it).
        self.history.pushes = kept.0.pushes;
        self.auto_note = None;
        self.reset_fuzz_switch();
        self.refresh_banner();
        let recent = self.settings.recent.clone();
        if list && !self.saves_nothing() {
            self.settings.push_recent(root.clone());
            self.save_settings();
        }
        let previous = self.root.replace(root);
        // A second open while the first is still planning goes back to the folder before both.
        if !(self.opening.is_some() && self.planning.is_some()) {
            self.opening = Some((previous, recent, kept.0, kept.1, on_disk));
        }
        self.items.clear();
        self.changed_count = 0;
        self.input_count = 0;
        self.check_state.plans_applied += 1;
        self.invalidate_views();
        self.sets.clear();
        self.producers.clear();
        self.sets_root = None;
        self.also_written = None;
        self.unmatched_keys.clear();
        self.landed_shares = None;
        self.uncertain_shares.clear();
        self.ignored_keys.clear();
        self.plan_skipped = Default::default();
        self.unreadable.clear();
        self.layout_warning = None;
        self.skipped_sources = None;
        self.batch_preset.clear();
        self.inherited_preset = None;
        self.refresh_game_paths();
        self.inherited_rdo = None;
        self.selection = Selection::None;
        self.reset_multi();
        self.bulk = Default::default();
        self.expanded = None;
        self.card_item = None;
        self.match_menu.clear();
        self.pending_diffuse.clear();
        self.set_moves.clear();
        self.ids_wait = false;
        self.all_slots.clear();
        self.preview_close();
        // The drawer shows the folder it ran on; another folder starts with an empty one.
        if !same_folder && self.export.running.is_none() {
            self.export = export::ExportModel::default();
        }
        self.apply_recovery();
        self.prune_recipe_marks();
        let cut = self.root.as_deref().filter(|_| !self.saves_nothing());
        if let Some(said) = cut.and_then(crate::crash_log::take_cut) {
            self.messages.notify(messages::Severity::Warning, said);
        }
        self.say_dropped_pgp_keys();
        self.refresh_banner(); // a read-only document's held recovery file
        self.refresh_target_mod();
        self.load_profile_readers();
        self.replan();
        // E3: a new folder has no settled answer; the label reads Review until its plan settles.
        (self.settled_writes_now, self.settled_export_files) = (false, 0);
    }

    /// Note LG: the Validate exported DDS setting. Saved at once; the plan does not read it, so nothing re-plans.
    pub fn set_validate_exports(&mut self, on: bool) {
        self.settings.validate_exports = on;
        self.save_settings();
    }

    pub fn save_settings(&mut self) {
        self.save_settings_promoting(None);
    }

    /// [`Self::save_settings`] for the save an archive open triggers: `promote` is the archive just opened (Note IN14).
    /// Export mode saves none (Note PX).
    pub fn save_settings_promoting(&mut self, promote: Option<&Path>) {
        let path = self.settings_path.clone();
        let Some(p) = path.filter(|_| !self.saves_nothing()) else {
            return;
        };
        match self
            .settings
            .save_merged_promoting(&p, &mut self.settings_base, promote)
        {
            Ok(saved) => {
                self.settings_error = None;
                for note in saved.notes() {
                    self.messages.notify(messages::Severity::Warning, note);
                }
            }
            Err(e) => {
                let text = format!("gui.toml: could not save: {e}");
                if self.settings_error.as_ref() != Some(&text) {
                    self.messages
                        .notify(messages::Severity::Warning, text.clone());
                    self.settings_error = Some(text);
                }
            }
        }
    }

    /// Note HV2: the analysis disk cache's limit, saved now and applied when the app next starts.
    pub fn set_analysis_cache_mb(&mut self, mb: u32) {
        self.settings.analysis_cache_mb = Some(mb);
        self.save_settings();
    }

    /// The output root the current sets were planned with (their keys are under it), else `export_root`'s (Note HQ1:
    /// inside the export folder, below the root's own `textures` folders).
    pub fn sets_root(&self) -> PathBuf {
        self.sets_root.clone().unwrap_or_else(|| {
            let export = self.export_root();
            self.planned_root(&export).unwrap_or(export)
        })
    }

    /// Note HQ1: `rel`, a path under the output root the sets were planned with, as a path under the export folder
    /// (a game path once it starts at `textures`).
    pub fn export_rel(&self, rel: &Path) -> PathBuf {
        export_rel_in(&self.plan_prefix(), rel)
    }

    /// The folders between the export folder and the plan's output root (Note HQ1); empty while the export folder
    /// changes and the new plan has not landed.
    fn plan_prefix(&self) -> PathBuf {
        let (out, root) = (self.output_root(), self.sets_root());
        root.strip_prefix(&out)
            .map(Path::to_path_buf)
            .unwrap_or_default()
    }

    /// A plan path (a `job_key`) as an explicit-path key: under the export folder, `/`, lower case (Note HQ6).
    pub fn export_key(&self, rel: &str) -> String {
        export_key_in(&self.plan_prefix(), rel)
    }

    /// The export folder the user chose for this project (Note FB1): with a usable project document (loaded, not
    /// read-only) its `[project] export_folder`, and nothing else, so a folder picked for another mod is never
    /// inherited. Without one (no folder open, or an `sdc-project.toml` that does not parse) the pick lives in
    /// `gui.toml` (Note BV6), so that is the choice.
    pub fn export_folder_chosen(&self) -> Option<PathBuf> {
        self.export_folder_ref().map(Path::to_owned)
    }

    /// The open project's own export folder: nothing without a usable project document, whose `gui.toml` fallback
    /// belongs to no mod.
    pub(crate) fn project_export_ref(&self) -> Option<&Path> {
        self.sets_doc
            .as_ref()
            .filter(|d| !d.read_only())
            .and_then(|d| d.export_folder_ref())
    }

    /// The folder this project exports to. Export mode reads `-o`, else the project's own folder, and never the app-wide
    /// default (Note PX20).
    pub(crate) fn export_folder_ref(&self) -> Option<&Path> {
        if let Some(mode) = &self.export_mode {
            return mode.out.as_deref().or_else(|| self.project_export_ref());
        }
        match self.sets_doc.as_ref().filter(|d| !d.read_only()) {
            Some(d) => d.export_folder_ref(),
            None => self.settings.export_folder.as_deref(),
        }
    }

    /// This project's "Export without review" choice (`[project] export_without_review`); off without a usable project.
    pub fn export_without_review(&self) -> bool {
        self.sets_doc
            .as_ref()
            .filter(|d| !d.read_only())
            .is_some_and(|d| d.export_without_review())
    }

    /// Saved in `sdc-project.toml` at once, or with the next Save when it holds unsaved edits (those are the user's to
    /// save, Note BD2), as `set_export_folder` does. Not an undo step: it is a preference.
    /// While the folder's open can still be cancelled it changes nothing: Cancel goes back to the previous folder
    /// without a question (AG92, FC12), so a tick taken now could vanish unasked (ruling 3c-13).
    pub fn set_export_without_review(&mut self, on: bool) {
        if self.saves_nothing() {
            return;
        }
        if self.can_cancel_open() {
            self.status_line = EXPORT_WITHOUT_REVIEW_WAIT.into();
            return;
        }
        if !self.project_editable() {
            return;
        }
        let Some(d) = self.sets_doc.as_mut() else {
            return;
        };
        if let Some((_, prefs)) = &mut self.history.crash_step {
            prefs.review = None;
        }
        if d.export_without_review() == on {
            return;
        }
        let was_dirty = d.defer_record_save();
        d.set_export_without_review(on);
        if was_dirty {
            self.status_line = "Export without review is set; it is saved with your other changes at the next Save."
                .into();
        } else if let Err(e) = d.save(false) {
            self.auto_save_failed(&e);
        }
        if self
            .take_shown_next_step()
            .is_some_and(|step| self.status_line.contains(&step))
        {
            self.counts_status();
        }
    }

    /// Where an export would write: the chosen folder, else `<root>/sdc-out` (only a place to name; Review blocks the
    /// export until a folder is chosen, Note FB1).
    pub fn export_root(&self) -> PathBuf {
        #[cfg(feature = "test-hooks")]
        sets::count_root_read(false);
        self.export_folder_chosen()
            .unwrap_or_else(|| self.root.clone().unwrap_or_default().join("sdc-out"))
    }

    /// What the next plan uses: the folder, recursive, High suggestions accepted (Note U3), the in-memory `sdc.toml` (DECISIONS N4).
    /// `None` with no folder, or while the engine can't use `sdc.toml`.
    pub fn request(&self) -> Option<BatchRequest> {
        self.request_with_paths(None)
    }

    fn request_with_paths(
        &self,
        game: Option<&mut BTreeMap<engine::sets::OutputKey, PathBuf>>,
    ) -> Option<BatchRequest> {
        let root = self.root.clone()?;
        let project = self.project.as_ref()?;
        // The inputs come after `new`, so the output root is worked out once.
        let mut req = BatchRequest::with_target(vec![], PathBuf::new(), None);
        req.inputs = vec![root];
        req.own_exports = self.own_exports();
        if let Some(mode) = &self.export_mode {
            req.target.clone_from(&mode.settings.target);
            req.targets_dir.clone_from(&mode.settings.targets_dir);
            req.command_targets = Some(mode.settings.command_targets.clone());
            req.jobs = mode.flags.jobs;
            req.allow.clone_from(&mode.flags.allow);
            req.project_config.clone_from(&mode.flags.config);
            req.mem_budget = mode.flags.mem_budget;
            req.preset_files.extend(
                mode.settings
                    .preset_file
                    .iter()
                    .chain(&mode.flags.preset_files)
                    .cloned(),
            );
            req.overrides.clone_from(&mode.settings.set);
            if !req.overrides.is_empty() {
                req.override_files.clone_from(&mode.settings.files);
            }
        } else {
            req.targets_dir.clone_from(&self.targets_dir);
            req.command_targets = Some(self.targets.snapshot());
        }
        req.own_layout_only = self.export_mode.is_none();
        req.set_export(self.output_root());
        // TA10, P15: while a tick is on the plan is the PBR phase's (its folder, the whole location skipped).
        if self.also_root().is_some() {
            req.skip_root = Some(self.also_location());
        }
        req.recursive = true;
        req.accept = self.accept;
        req.project_config_inline = Some(project.config().ok()?);
        req.project_skips = project.skipped().to_vec();
        req.user_config.clone_from(&self.user_config);
        req.user_presets.clone_from(&self.user_presets);
        let own = Some(&mut req.prefixed_outputs);
        let (edits, paths) = sets::plan_outputs(self, &sets::views(self), game, own);
        req.set_edits = edits;
        req.output_paths = paths;
        req.shared_roughness_groups = sets::shared_roughness(self);
        (req.borrowed_normal, req.borrowed_normal_input) = sets::borrowed_normals(self);
        req.blue_read_normals = txst_map::blue_read_normals(self);
        req.set_shaders = sets::set_shaders(self);
        req.pinned_files = sets::pinned_files(self);
        req.mesh_shaders = self.mesh_votes.clone();
        req.mesh_alpha = self.sent_mesh_alpha();
        req.edge_evidence = self.sent_edge_evidence();
        req.gras_diffuses.clone_from(&self.gras_diffuses);
        req.gras_all_diffuses.clone_from(&self.gras_all_diffuses);
        req.cs_txst_sets = sets::cs_txst_sets(self);
        Some(req)
    }

    /// S-shader-10, M6 Track E: read the mesh votes, the mesh alpha (keys from the colour-member jobs only, by
    /// `shader::colour_mesh_key`, the engine's rule) and the GRAS diffuses (complex grass design §5 condition 1) from
    /// the scan database on one worker thread, tagged with a generation; `votes_landed` applies the newest result.
    /// No database means no evidence (applied at once): the suffix rules decide and the alpha is asked. A read
    /// error keeps the previous values (a Messages warning). `after_plan`: the result continues `apply_plan`'s tail.
    pub fn refresh_mesh_votes(&mut self, after_plan: bool) {
        let keys = self.mesh_vote_keys();
        let edge_keys = self.recordable_edge_keys();
        if !after_plan {
            self.used_by_scan_changed();
        }
        // Note FL6: a post-plan read of the inputs (mesh keys, database, stamp) the last landed read had would return
        // the same evidence, so the kept evidence lands at once and the plan's tail runs now: no read is pending, so
        // the panel never greys for it and no edit can drop that tail. Any other read goes to the worker.
        let inputs: VoteInputs = (
            keys.clone(),
            edge_keys.clone(),
            self.scan_db.clone(),
            self.scan_stamp,
        );
        let same =
            after_plan && self.votes_pending.is_none() && self.votes_read.as_ref() == Some(&inputs);
        self.votes_inputs = Some(inputs);
        // A scan-finished refresh must not drop the continuation of a pending post-plan read.
        let after_plan = after_plan || self.votes_pending.is_some_and(|(_, a)| a);
        self.hold_on_pending();
        self.votes_gen += 1;
        let generation = self.votes_gen;
        self.votes_pending = Some((generation, after_plan));
        // The store can read empty while origins are disabled.
        if self.scan_store_unsettled || same {
            if !same {
                self.votes_inputs = None;
                self.votes_reread = true;
            }
            let kept = MeshEvidence {
                votes: self.mesh_votes.clone(),
                alpha: self.mesh_alpha.clone(),
                edge: self.edge_evidence.clone(),
                tree_anim: self.mesh_tree_anim.clone(),
                gras: self.gras_diffuses.clone(),
                gras_all: self.gras_all_diffuses.clone(),
            };
            return self.votes_landed(generation, Ok(kept));
        }
        let Some(db) = self
            .scan_db
            .clone()
            .filter(|d| !matches!(d.try_exists(), Ok(false)))
        else {
            return self.votes_landed(generation, Ok(Default::default()));
        };
        let refused = move |e| WorkerMsg::MeshVotes {
            generation,
            result: Err(e),
        };
        spawn_or_send(self.tx.clone(), "mesh-votes", refused, move |tx| {
            let read = || -> Result<MeshEvidence, String> {
                let (votes, alpha, tree_anim) = meshes::mesh_evidence(&db, &keys)?;
                Ok(MeshEvidence {
                    votes,
                    alpha,
                    edge: meshes::clamp_evidence(&db, &edge_keys)?,
                    tree_anim,
                    gras: meshes::gras_diffuses(&db)?,
                    gras_all: meshes::gras_all_diffuses(&db)?,
                })
            };
            // A panic is an error of this generation (kept values, a warning), not a dialog for a stale read.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read))
                .unwrap_or_else(|p| Err(format!("panic: {}", crate::worker::panic_text(&*p))));
            let _ = tx.send(WorkerMsg::MeshVotes { generation, result });
        });
    }

    /// A Meshes scan started: `begin_scan` disables every origin, so the store reads empty until it ends.
    pub fn scan_started(&mut self) {
        self.unsettled_before_scan = self.scan_store_unsettled;
        self.scan_store_unsettled = true;
        self.scan_running = true;
        // A read in flight may see the disabled origins: the same read again lands the kept evidence at once and
        // makes the worker's answer stale (it keeps its `after_plan` tail).
        if let Some((_, after_plan)) = self.votes_pending {
            self.refresh_mesh_votes(after_plan);
        }
        self.known_gen += 1;
        self.known_reread |= std::mem::take(&mut self.known_pending);
    }

    /// The scan ended. `completed`: it finished; `store_untouched`: it stopped before `begin_scan` (PGPatcher running,
    /// say), so the store still holds what it held before (not Busy: another scan is mid-flight; Note CW2).
    pub fn scan_finished(&mut self, completed: bool, store_untouched: bool) {
        self.scan_running = false;
        self.scan_store_unsettled = if store_untouched {
            self.unsettled_before_scan
        } else {
            !completed
        };
        if completed {
            self.scans_finished += 1;
            self.scan_stamp = cs_pbr::stamp(self.scan_db.as_deref(), self.scans_finished);
            self.cs_pbr.scan_ended(self.scan_stamp, true);
            self.refresh_scan_evidence();
            self.refresh_target_mod();
        } else if self.scan_store_unsettled {
            self.cs_pbr.scan_ended(self.scan_stamp, false);
        } else {
            // A cancelled or paused scan left the database intact: the reads its start dropped are made again. An
            // unsettled store keeps what is known as it is until the next settled scan reads it (NW10).
            if self.known_reread {
                self.refresh_known_paths();
            }
            if self.votes_reread {
                self.refresh_mesh_votes(false);
            }
        }
        self.known_reread = false;
        self.votes_reread = false;
    }

    /// `scan_finished` for the Meshes view's scan that just ended.
    pub fn mesh_scan_finished(&mut self, scan: &meshes::MeshesModel) {
        self.scan_finished(scan.scan_completed, scan.store_untouched);
    }

    /// The mesh keys `refresh_mesh_votes` reads: each colour member's (by `shader::colour_mesh_key`); while a tick
    /// is on also that of the file the Vanilla folder gets for it (TA13), the one the env-map gate looks up.
    pub fn mesh_vote_keys(&self) -> std::collections::BTreeSet<String> {
        let places = (self.also_on()).then(|| self.vanilla_places(&sets::views(self)));
        let root = self.output_root();
        self.items
            .iter()
            .filter_map(|i| i.shader_job())
            .filter(|j| j.pack.is_none())
            .flat_map(|j| {
                let key = |g: &str, file: &Path| {
                    engine::shader::colour_mesh_key(g, file, Some(j.profile.subtype))
                };
                let vanilla = places.as_ref().and_then(|places| {
                    let file = xpmf_json::texture_rel(&root, j, Some(places));
                    let file = file.map_or_else(|| j.output.clone(), PathBuf::from);
                    let game = engine::derive::vanilla_file_path(&file, &j.game_path);
                    key(&game, &file)
                });
                key(&j.game_path, &j.output).into_iter().chain(vanilla)
            })
            .collect()
    }

    /// The mesh alpha the request carries: none while the recorder is held (`recording_held`, Note FB5). `EngineInputs`
    /// takes the same value, so the settled check compares what was sent.
    fn sent_mesh_alpha(
        &self,
    ) -> std::collections::BTreeMap<String, Vec<engine::shader::MeshAlpha>> {
        if self.recording_held() {
            return Default::default();
        }
        let mut sent = self.mesh_alpha.clone();
        // Notes PV, RO: nor a verdict on a file whose entry the recorder leaves alone, or one it shares with another file.
        if let Some(p) = self.project.as_ref().filter(|_| !sent.is_empty()) {
            let safe = shared_alpha::subtype_write_guard(self, shared_alpha::Tables::of(p));
            for i in self.items.iter().filter(|i| !safe(&i.key)) {
                // As a diffuse, whatever its type is now: the key must not come and go with what it decides.
                let key = i.job.as_ref().and_then(|j| {
                    engine::shader::colour_mesh_key(&j.game_path, &j.output, Some(Subtype::Diffuse))
                });
                if let Some(k) = key {
                    sent.remove(&k);
                }
            }
        }
        sent
    }

    /// Note NR9: the read evidence the request carries: only for keys the recorder could write, so the plan, like
    /// `sdc convert`, uses the seam ratio everywhere else.
    fn sent_edge_evidence(
        &self,
    ) -> std::collections::BTreeMap<String, engine::edge_evidence::EdgeEvidence> {
        let mut sent = self.edge_evidence.clone();
        if !sent.is_empty() {
            let keep = self.recordable_edge_keys();
            sent.retain(|k, _| keep.contains(k));
        }
        sent
    }

    /// A newer plan or another folder makes the pending scan-database read stale: its result is dropped.
    fn drop_pending_votes(&mut self) {
        self.votes_gen += 1;
        self.votes_pending = None;
    }

    /// The scan-database read of generation `generation` ended; a stale one is dropped.
    fn votes_landed(&mut self, generation: u64, result: Result<MeshEvidence, String>) {
        if generation != self.votes_gen {
            return;
        }
        let Some((_, after_plan)) = self.votes_pending.take() else {
            return;
        };
        // Note OR1: the answer must be about the store this evidence came from, which may not move the stamp.
        self.cs_pbr.forget_unread();
        let inputs = self.votes_inputs.take();
        // Keeping the previous values while a scan runs does not repair a failed read.
        if inputs.is_some() {
            self.cs_pbr.votes_stale = result.is_err();
        }
        self.votes_read = result.is_ok().then_some(inputs).flatten();
        let changed = match result {
            Ok(e) => {
                self.scan_db_error = None;
                self.set_tree_anim(e.tree_anim);
                self.put_mesh_evidence(e.votes, e.alpha, e.edge, e.gras, e.gras_all)
            }
            Err(e) => {
                self.scan_db_warning(format!(
                    "Scan database: {e}; keeping the previous mesh evidence"
                ));
                false
            }
        };
        if after_plan {
            // A newer plan in flight finishes (and reads again) itself.
            if self.planning.is_none() {
                self.finish_plan();
            }
        } else if changed {
            // The plan this starts carries a queued export to its end (`finish_plan`).
            self.replan();
        } else {
            // DECISIONS AF4: an Export (the header's or Review's) clicked during this scan-finished read starts now,
            // never on a later plan. E3: this branch re-planned nothing and handed nothing over, so the read it ends
            // is the settle.
            self.deliver_queued();
        }
    }

    /// What waited for a landing (`export_after_plan`, Review's `Continue`, the armed write) is delivered here, from
    /// the plan that really settles (`finish_plan`) or the scan-finished read that changed nothing (`votes_landed`).
    /// All three are taken together, so a leftover one cannot fire on a later, unrelated plan. Ruling 3c-37
    /// (audit 08f-1): an open dialog drops them all with one warning. Otherwise the export the user clicked wins, then
    /// Review's, and the armed write goes through `write_gate` (`settle_queued`) once nothing is pending.
    fn deliver_queued(&mut self) {
        if !self.full_plan_pending() && !self.plan_failed {
            self.expand_scope_hosts();
        }
        if self.export_queued() && !self.full_plan_pending() && self.queued_looks() {
            self.delivery_due = true;
            return;
        }
        let (clicked, continued) = (
            std::mem::take(&mut self.export_after_plan),
            self.continue_after_plan.take(),
        );
        // Note LY: taken with `export_after_plan`; a dropped click drops it.
        let intent = self.queued_intent.take();
        let queued = clicked || continued.is_some() || self.armed.is_some();
        if queued && self.dialog_drops_click() {
            self.disarm_write();
            self.intent_dropped(continued.is_some_and(|c| c.carries_intent()));
        } else if clicked {
            // A Review Export that waited beside the click is dropped with its approvals.
            self.intent_dropped(continued.is_some_and(|c| c.carries_intent()));
            // Note HF10: through `export_go_with`; the scope stays (an overwrite's is its own).
            self.export_go_with(intent);
        } else if let Some(how) = continued {
            // A plan may still be in flight, or sources changed during the wait: the same front half as Review's
            // Export, whichever read it waited for (Note NW8).
            self.continue_review(how);
        }
        if !self.full_plan_pending() {
            self.settle_queued();
        }
    }

    /// Notes RL11, TR3: the export waits for recorded readers or a slot path of its own sets. An open dialog drops the export at once, whatever it needs.
    fn queued_looks(&self) -> bool {
        self.dialog.is_none()
            && (self.profile_look.is_some()
                || slot_paths::answers_due(self, self.queued_scope().as_ref()))
    }

    /// The sets of the export that waits.
    fn queued_scope(&self) -> Option<export_scope::ExportScope> {
        match &self.queued_intent {
            Some(i) => i.scope.as_ref().map(|s| self.hosted(s)),
            None => self.export_scope().cloned(),
        }
    }

    /// Note RL11: `deliver_queued` for what waited for the look on disk, once it has answered.
    fn deliver_looked(&mut self) -> bool {
        let due = self.delivery_due && !self.full_plan_pending() && self.export.running.is_none();
        let waits = || match self.export_queued() {
            true => self.queued_looks(),
            false => slot_paths::answers_due(self, None),
        };
        if !due {
            return false;
        }
        if waits() {
            return self.tell_look_wait();
        }
        (self.delivery_due, self.look_wait) = (false, None);
        self.deliver_queued();
        true
    }

    /// Note RL11: one message for each Export click that waits long enough to look like nothing happened.
    fn tell_look_wait(&mut self) -> bool {
        const SILENT: Duration = Duration::from_millis(500);
        if !self.export_queued() {
            self.look_wait = None;
            return false;
        }
        let (since, told) = self.look_wait.get_or_insert((Instant::now(), false));
        if *told || since.elapsed() < SILENT {
            return false;
        }
        *told = true;
        let what = if self.profile_look.is_some() {
            "recorded profiles".into()
        } else {
            slot_paths::looked_for(self, self.queued_scope().as_ref())
        };
        let text = format!("Looking for {what} first; the export goes on after that");
        self.messages.notify(messages::Severity::Info, text);
        true
    }

    /// Plan again on a worker; a newer plan supersedes (cancels) an older one. Sends no partial plan.
    pub fn replan(&mut self) {
        self.replan_with(false, PlanCause::Other);
    }

    /// `replan`; `files_edit`: the edit being planned left the sets document as it was, so it may also send a
    /// partial plan first (`send_partial`). `cause` words the status line; an open in progress always wins.
    fn replan_with(&mut self, files_edit: bool, cause: PlanCause) {
        self.end_match_state();
        self.take_shown_next_step();
        if let Some(p) = self.project.as_mut() {
            p.check();
        }
        self.refresh_banner();
        if self.toml_unusable() {
            return self.stop_planning();
        }
        // After Don't save nothing is planned until the window stays, which `window_kept` then does.
        if self.plan_if_kept {
            return;
        }
        self.begin_mode();
        let mut slot_paths = BTreeMap::new();
        let (Some(session), Some(mut req), Some(root)) = (
            self.session.clone(),
            self.request_with_paths(Some(&mut slot_paths)),
            self.root.clone(),
        ) else {
            return;
        };
        // Note PV: an open choice is a row, not a failed plan. Only the export's own request refuses it.
        req.plan_only = true;
        if self.export_mode.is_none() {
            self.targets.pending = Some(Arc::new(engine::target_file::CommandTargets::window()));
            req.command_targets.clone_from(&self.targets.pending);
        }
        self.hold_on_pending();
        if let Some(c) = self.planning.take() {
            c.cancel();
        }
        self.pending_slot_paths = slot_paths;
        self.generation += 1;
        self.invalidate_currency();
        self.send_partial(files_edit, &session, &req, &root);
        self.drop_pending_votes();
        let cancel = CancelToken::default();
        self.planning = Some(cancel.clone());
        self.plan_progress = None;
        self.plan_cause = if self.opening.is_some() {
            PlanCause::Open
        } else {
            cause
        };
        self.status_line = self.plan_cause.waiting_line().into();
        let inputs = Some(EngineInputs {
            also_layout: self.target == Target::Cs && self.also_on(),
            set_edits: req.set_edits.clone(),
            output_paths: req.output_paths.clone(),
            prefixed_outputs: req.prefixed_outputs.clone(),
            shared_roughness: req.shared_roughness_groups.clone(),
            borrowed_normal: req.borrowed_normal.clone(),
            borrowed_normal_input: req.borrowed_normal_input.clone(),
            blue_read_normals: req.blue_read_normals.clone(),
            set_shaders: req.set_shaders.clone(),
            pinned_files: req.pinned_files.clone(),
            mesh_votes: req.mesh_shaders.clone(),
            mesh_alpha: req.mesh_alpha.clone(),
            edge_evidence: req.edge_evidence.clone(),
            gras_diffuses: req.gras_diffuses.clone(),
            gras_all_diffuses: req.gras_all_diffuses.clone(),
            cs_txst_sets: req.cs_txst_sets.clone(),
        });
        // Note FL7: only a changed value moves the views key, so a `[files]` edit keeps the views cache a partial
        // splices. The compare is O(size of these request maps), the same order as the clones above.
        if self.last_inputs != inputs {
            self.inputs_rev += 1;
            self.last_inputs = inputs;
        }
        spawn_plan(self.tx.clone(), session, req, cancel, self.generation, root);
    }

    /// The engine can't use `sdc.toml`, and nothing is planned in its place: the running plan is given up, and the items
    /// stay those of the plan before it (none in a folder that was opening).
    fn stop_planning(&mut self) {
        // The unreadable document supersedes the old plan's refusal, including its target problem.
        self.clear_plan_failure();
        self.targets = Default::default();
        if let Some(c) = self.planning.take() {
            c.cancel();
        }
        self.generation += 1;
        self.invalidate_currency();
        self.plan_progress = None;
        self.preview.stop_encodes();
        if self.opening.take().is_some() {
            // The last folder's mode; a plan would have set this one's.
            let own = self.project.as_ref().and_then(ProjectDoc::target);
            self.target_rules = None;
            if let Some(t) = own {
                self.target = t;
            } else if self
                .project
                .as_ref()
                .and_then(ProjectDoc::target_text)
                .is_none()
            {
                self.target = Target::Cs;
            }
        }
        // A partial in flight is one of an older text.
        self.edit_seq += 1;
        self.applied_seq = self.edit_seq;
        self.partial_latest
            .store(self.edit_seq, std::sync::atomic::Ordering::SeqCst);
        self.partial_pending = false;
        self.plan_skipped = Default::default();
        self.drop_pending_votes();
        self.no_plan_lands();
        self.status_line = NOT_PLANNED.into();
    }

    /// Every export that waits for a plan is dropped, with its overwrite approval.
    fn drop_waiting_export(&mut self) {
        self.export_after_plan = false;
        let approval = self.queued_intent.take().is_some();
        self.disarm_write();
        let carried = self
            .continue_after_plan
            .take()
            .is_some_and(|c| c.carries_intent());
        // Review's preview shows the approval a waiting press carries; it is gone with the press.
        self.intent_dropped(carried || approval);
    }

    /// Whatever waited for the plan that failed or was given up goes with it.
    fn no_plan_lands(&mut self) {
        self.follow
            .retain(|(f, _)| !matches!(f, history::Follow::Recipe(_)));
        self.next_step_pending = false;
        self.drop_waiting_export();
        self.plan_failed = true;
        self.settled_writes_now = false;
        self.settled_export_files = 0;
        self.waits_epoch += 1;
        self.forget_new_sets();
    }

    /// Fast re-plan (R2 §5), the front of `replan`: bump `edit_seq`, add the `[files]` keys `req` changed to
    /// `dirty_keys`, and send a partial of their current entries when `files_edit` (an edit that left the sets
    /// document alone) and `req` equals the last landed full plan's request outside `[files]`. Any other edit (a
    /// set edit, a preset, the target, a setting, mesh evidence, an undo of those) sends none.
    fn send_partial(
        &mut self,
        files_edit: bool,
        session: &Arc<Session>,
        req: &BatchRequest,
        root: &std::path::Path,
    ) {
        self.edit_seq += 1;
        self.partial_pending = false;
        // Final fix (Minor 2): every edit, with a partial or not, makes a queued older partial stale before it runs.
        self.partial_latest
            .store(self.edit_seq, std::sync::atomic::Ordering::SeqCst);
        let files = req
            .project_config_inline
            .as_ref()
            .map(|c| c.files.clone())
            .unwrap_or_default();
        for k in self.plan_files.keys().chain(files.keys()) {
            if self.plan_files.get(k) != files.get(k) {
                self.dirty_keys.insert(k.clone());
            }
        }
        self.plan_files = files;
        let sig = req.sig_without_files();
        self.plan_sig = (self.edit_seq, sig);
        self.plan_docs = self.document_signatures();
        if !files_edit || self.landed_sig != Some(sig) || self.dirty_keys.is_empty() {
            return;
        }
        // An entry that is not a table cannot be patched: the full plan reports it.
        let changed: Option<Vec<_>> = self
            .dirty_keys
            .iter()
            .map(|k| match self.plan_files.get(k) {
                None => Some((k.clone(), None)),
                Some(v) => serde_json::from_value::<toml::Table>(v.clone())
                    .ok()
                    .map(|t| (k.clone(), Some(t))),
            })
            .collect();
        let Some(changed) = changed else { return };
        self.partial_pending = true;
        let edit = PartialEdit {
            skeleton: session.skeleton(),
            req: req.clone(),
            changed,
            seq: self.edit_seq,
        };
        spawn_partial(
            self.tx.clone(),
            session.clone(),
            edit,
            self.partial_latest.clone(),
            root.to_path_buf(),
        );
    }

    /// Fast re-plan (R2 §5): a partial landed. It applies only when no newer partial or full plan has; any `Err`
    /// (`NeedsFull`, an engine error) changes nothing and the full plan lands behind it.
    fn partial_landed(&mut self, seq: u64, result: Result<(PlanView, BTreeSet<String>), String>) {
        if seq == self.edit_seq {
            self.partial_pending = false;
        }
        match result {
            Ok((view, scope)) if seq > self.applied_seq => {
                // Final fix (Minor 7): the engine refuses a membership change, so the partial holds exactly the scope's
                // sets and each is a set of the landed plan. A partial on the skeleton of a full plan that has not
                // landed here yet may not be: it is dropped, and that full plan lands behind it.
                let landed = |k: &String| self.sets.iter().any(|s| &s.key == k);
                let keys: BTreeSet<&String> = view.sets.iter().map(|s| &s.key).collect();
                // An item that stands for a job of another set too: the partial has the one of its own sets alone.
                let new: BTreeSet<String> = view.items.iter().map(|i| i.key.clone()).collect();
                // Sorted, as the set iterates: each pack is looked up, not scanned for.
                let sorted: Vec<&String> = new.iter().collect();
                let shared = self.items.iter().any(|i| {
                    !i.other_sources.is_empty()
                        && sorted
                            .binary_search_by(|k| {
                                #[cfg(feature = "test-hooks")]
                                SHARED_VISITS.with(|c| c.set(c.get() + 1));
                                (**k).cmp(&i.key)
                            })
                            .is_ok()
                });
                if view.target == self.target
                    && view.rules == self.target_rules
                    && scope.iter().all(|k| keys.contains(k))
                    && keys.iter().all(|k| landed(k))
                    && !shared
                {
                    self.applied_seq = seq;
                    self.landed_docs = (seq == self.plan_sig.0).then_some(self.plan_docs);
                    self.land_recipes_of(&view.items, &view.recipes);
                    self.apply_partial(view, &scope, &new);
                    // An older partial can land under a newer document's share lines (VA2).
                    if self.landed_docs.is_some() {
                        self.shares_landed();
                    }
                }
            }
            _ => {}
        }
    }

    /// Tests: the `Partial` and `Planned` messages parked while `hold_plan_results` is on, in arrival order.
    #[cfg(feature = "test-hooks")]
    pub fn take_held(&mut self) -> Vec<WorkerMsg> {
        std::mem::take(&mut self.held)
    }

    /// Tests: whether a full plan's result is parked.
    #[cfg(feature = "test-hooks")]
    pub fn holds_plan(&self) -> bool {
        self.held
            .iter()
            .any(|m| matches!(m, WorkerMsg::Planned { .. }))
    }

    /// Tests: the parked results land at the next poll.
    #[cfg(feature = "test-hooks")]
    pub fn release_held(&mut self) {
        self.hold_plan_results = false;
        for m in std::mem::take(&mut self.held) {
            let _ = self.tx.send(m);
        }
    }

    /// Tests: run `f` once, between the write gate's source walk and its eligibility read (a slow walk during which
    /// the world changes, made certain).
    #[cfg(feature = "test-hooks")]
    pub fn set_after_walk(&mut self, f: impl FnOnce() + 'static) {
        self.after_walk = Some(Box::new(f));
    }

    /// The write gate's test seam: see `set_after_walk`.
    fn walked(&mut self) {
        #[cfg(feature = "test-hooks")]
        if let Some(f) = self.after_walk.take() {
            f();
        }
    }

    /// Tests: handle one parked message now, without opening the channel (a message arriving meanwhile stays parked).
    #[cfg(feature = "test-hooks")]
    pub fn handle_held(&mut self, msg: WorkerMsg) {
        self.handle(msg);
    }

    /// Item 13: the header offers Cancel while a folder's first plan is in flight (not for a re-plan, AG93).
    pub fn can_cancel_open(&self) -> bool {
        self.opening.is_some() && self.planning.is_some()
    }

    /// Cancel the open in flight (AG92): its plan is cancelled and, by the generation bump, dropped when it reports.
    /// The previous folder opens again (its analyses are still cached), else the window is empty with a note.
    pub fn cancel_open(&mut self) {
        if !self.can_cancel_open() {
            return;
        }
        if let Some(c) = self.planning.take() {
            c.cancel();
        }
        self.generation += 1;
        self.plan_progress = None;
        let Some((previous, recent, mut history, selection, on_disk)) = self.opening.take() else {
            return;
        };
        self.hand_edit_waiting = false;
        self.definitions_waiting = false;
        // AG93: Recent is as it was before the open, so a cancelled folder new to it is not listed.
        self.settings.recent = recent;
        self.save_settings();
        match previous {
            Some(previous) => {
                self.open_folder_listed(previous, false);
                // Going back is not an open the user can cancel.
                self.opening = None;
                // Note FC12 (supersedes AG92's reset): the folder comes back with its undo history and selection. Its
                // documents were clean when the open started (saved, or their edits dropped and the history cleared),
                // so the re-read files are where the history left them. Note FC14: unless the re-open restored crash
                // edits as a step; then its history is the one that matches the documents (and the toast's Undo).
                // Note PV: nor when a file changed meanwhile or can't be used; an old step would write over it.
                if self.history.undo.is_empty()
                    && !self.toml_unusable()
                    && self.disk_hashes() == on_disk
                {
                    history.pushes = history.pushes.max(self.history.pushes);
                    self.history = history;
                }
                self.selection = selection;
            }
            None => {
                self.root = None;
                self.reset_plan_state();
                self.clear_profile_readers();
                self.project = None;
                self.sets_doc = None;
                self.landed_shares = None;
                self.uncertain_shares.clear();
                self.forget_new_sets();
                self.last_inputs = None;
                // The crash edits the open restored (Note FB5): their files stay for the next open of the folder.
                self.clear_history();
                self.restored_files.clear();
                // An export queued behind the cancelled plan has no folder to run on (AG129).
                self.export_after_plan = false;
                self.queued_intent = None;
                self.disarm_write();
                self.continue_after_plan = None;
                self.close_review();
                self.refresh_banner();
                self.status_line.clear();
                self.open_cancelled = true;
            }
        }
        self.next_step_pending = false;
        // E3: the previous project's plan state is back; its answer is the settled one.
        if !self.full_plan_pending() {
            self.hold_settled();
        }
    }

    /// The hashes of both project files as last read or written. Not their texts: the sets' one takes the sidecar's
    /// records, which no step holds.
    fn disk_hashes(&self) -> [Option<String>; 2] {
        let project = self.project.as_ref().and_then(ProjectDoc::disk_sha256);
        let sets = self.sets_doc.as_ref().and_then(|s| s.disk_sha256());
        [project, sets].map(|h| h.map(str::to_owned))
    }

    /// The hover of the header's Cancel while a folder opens.
    pub fn cancel_open_hover(&self) -> &'static str {
        match &self.opening {
            Some((Some(_), ..)) => {
                "Stops opening and goes back to the previous folder, with its selection and undo history. The undo history goes if a project file changed meanwhile."
            }
            _ => "Stops opening; no folder stays open",
        }
    }

    /// The centre's text with no folder open.
    pub fn empty_hint(&self) -> &'static str {
        if self.open_cancelled {
            "Opening cancelled"
        } else {
            "Open a folder of source textures to begin."
        }
    }

    /// A sender into the model's own channel (tests inject worker messages with it).
    pub fn sender(&self) -> Sender<WorkerMsg> {
        self.tx.clone()
    }

    pub fn busy(&self) -> bool {
        self.working() || self.slot_look.out() || (self.known_pending && self.cs_pbr.paths_stale)
    }

    /// `busy`, apart from a look at the slot paths: a disk that hangs may never let that one end.
    fn working(&self) -> bool {
        self.full_plan_pending()
            || self.non_plan_busy()
            || !self.currency.workers.is_empty()
            || self.currency.pending.is_some()
            || self.old_names_looking()
            || self.profile_look.is_some()
    }

    /// The NIF result can land after the frame's poll. Work waiting on it needs another frame.
    fn non_plan_busy(&self) -> bool {
        let poll_due =
            (self.export.queued.is_some() || self.hand_edit_waiting || self.definitions_waiting)
                && !self.export.in_flight();
        self.export.running.is_some() || poll_due || self.preview.working()
    }

    /// Note FL: a full plan runs behind a partial of the current edit, which the items show.
    fn partial_shown(&self) -> bool {
        self.planning.is_some() && self.applied_seq >= self.edit_seq
    }

    /// Note FL: an edit waits for the plan. That is this edit's partial while it is out, or the full plan when this
    /// edit has no partial shown (a global edit, a `NeedsFull`, a folder open); also a scan-database read in flight
    /// (one of unchanged inputs never is: `refresh_mesh_votes`).
    pub fn plan_wait(&self) -> bool {
        self.partial_pending
            || (self.planning.is_some() && !self.partial_shown())
            || self.votes_pending.is_some()
    }

    /// The editor still shows the previous plan after a failure.
    pub(crate) fn last_plan_failed(&self) -> bool {
        self.plan_failed
    }

    /// Note NF4: texture `key`'s landed plan is behind its documents. A follow-up is still queued for it (FC8: the
    /// full plan's settle writes it), or an edit since the last plan that landed (partial or full) is still planning
    /// and its partial either is out with `key`'s own `[files]` entry among the changed ones, or is not coming (a
    /// global edit, a `NeedsFull`), so every texture waits for the full plan. Otherwise a landed partial is current: it
    /// planned every `[files]` entry changed since the last full plan. `behind` is `dirty_folded()`, taken once for all
    /// the textures asked about.
    pub(crate) fn plan_behind(&self, behind: &HashSet<String>, key: &str) -> bool {
        if self.applied_seq < self.edit_seq && !self.partial_pending {
            return true;
        }
        // An entry names its texture as `engine::overrides::path_key_matches` tells: any case (Note BF), and also
        // without the extension. A packed output's is in its virtual name alone.
        let full = match self.packed_job(key) {
            Some(j) => items::virtual_key(key, j).to_lowercase(),
            None => key.to_lowercase(),
        };
        let stem = crate::project::without_ext(&full);
        behind.contains(&full) || stem.is_some_and(|s| behind.contains(s))
    }

    /// The keys whose entries wait, in lower case, for `plan_behind`: the follow-ups', and the changed ones while an
    /// edit's partial is out.
    pub(crate) fn dirty_folded(&self) -> HashSet<String> {
        let queued = self.follow.iter().flat_map(|(f, _)| f.keys());
        let edited = (self.applied_seq < self.edit_seq).then_some(&self.dirty_keys);
        queued
            .chain(edited.into_iter().flatten().map(String::as_str))
            .map(|d| {
                #[cfg(feature = "test-hooks")]
                FOLLOW_FOLDS.with(|c| c.set(c.get() + 1));
                d.to_lowercase()
            })
            .collect()
    }

    /// Note FL: a full plan (or the scan-database votes) is still out; Review says "Planning…" and an Export click
    /// queues behind it.
    pub fn full_plan_pending(&self) -> bool {
        self.planning.is_some() || self.votes_pending.is_some()
    }

    /// `busy()` with `plan_wait` for the plan: what the texture panel's fields wait on. `busy()` itself stays true
    /// until the full plan lands, as the frame loop and `wait_idle` need.
    pub fn edit_busy(&self) -> bool {
        self.plan_wait() || self.non_plan_busy()
    }

    /// Drain worker messages. True when anything changed (the UI repaints).
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        self.sources_landed();
        self.open_click_landed();
        // Note FC13 (CD16): a changed filter ends the "new set stays shown" record for good.
        if self
            .new_sets
            .as_ref()
            .is_some_and(|(f, _)| *f != self.sets_filter)
        {
            self.new_sets = None;
        }
        // Note FC5 (GD2): the NIF footer's `Review…` only sets the flag; the next poll opens Review.
        if std::mem::take(&mut self.open_review_request) {
            self.open_review();
            changed = true;
        }
        self.scan_stamp = cs_pbr::stamp(self.scan_db.as_deref(), self.scans_finished);
        self.cs_pbr.new_frame();
        self.reread_once_the_scan_is_whole();
        for d in self.picker.take() {
            changed = true;
            self.picked(d);
        }
        self.pack_poll();
        let mut thumbs_landed = false;
        while let Ok(msg) = self.rx.try_recv() {
            changed = true;
            if let WorkerMsg::Currency { request, .. } = &msg {
                self.currency.workers.remove(request);
            }
            match msg {
                WorkerMsg::DdsThumb {
                    cancel,
                    path,
                    stamp,
                    thumb,
                } => thumbs_landed |= self.dds_thumb_landed(&cancel, path, stamp, thumb),
                #[cfg(feature = "test-hooks")]
                msg @ (WorkerMsg::Partial { .. }
                | WorkerMsg::Planned { .. }
                | WorkerMsg::Currency { .. })
                    if self.hold_plan_results =>
                {
                    self.held.push(msg)
                }
                msg => self.handle(msg),
            }
        }
        // Note FI1: the tile cache keys on the revision. Set views read no tile images.
        if thumbs_landed {
            self.rows_changed();
        }
        if (self.hand_edit_waiting || self.definitions_waiting) && !self.export.in_flight() {
            let definitions = std::mem::take(&mut self.definitions_waiting);
            if std::mem::take(&mut self.hand_edit_waiting) && self.take_hand_edit() || definitions {
                self.replan_hand_edit();
                changed = true;
            }
        }
        self.start_queued_overwrite();
        // Note HF10: a queued scoped export that was dropped or cancelled above takes its scope with it.
        self.end_idle_scope();
        self.request_currency();
        // Last, so a plan that landed above is checked in this poll (K1).
        changed |= self.refresh_checks();
        changed |= self.poll_old_names();
        changed |= self.poll_slot_look();
        changed |= self.profiles_landed();
        changed |= self.deliver_looked();
        self.recheck_after_plan();
        changed
    }

    /// A plan, source or encode reply for an older generation or token was dropped (tests count these, L54).
    pub(super) fn note_stale_drop(&self, kind: StaleKind) {
        #[cfg(feature = "test-hooks")]
        {
            let mut d = self.stale_drops.get();
            d[kind as usize] += 1;
            self.stale_drops.set(d);
        }
        #[cfg(not(feature = "test-hooks"))]
        let _ = kind;
    }

    /// Tests: how many stale replies of `kind` `poll` has dropped.
    #[cfg(feature = "test-hooks")]
    pub fn stale_replies_dropped(&self, kind: StaleKind) -> u32 {
        self.stale_drops.get()[kind as usize]
    }

    /// Tests: poll until one more stale reply of `kind` has been dropped, or `timeout` passes. False on a timeout.
    #[cfg(feature = "test-hooks")]
    pub fn poll_until_stale_drop(&mut self, kind: StaleKind, timeout: Duration) -> bool {
        let base = self.stale_replies_dropped(kind);
        let end = Instant::now() + timeout;
        while self.stale_replies_dropped(kind) == base {
            if Instant::now() >= end {
                return false;
            }
            self.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }

    fn handle(&mut self, msg: WorkerMsg) {
        match msg {
            WorkerMsg::Currency {
                generation,
                request,
                result,
            } => {
                if generation == self.generation
                    && request == self.currency.revision
                    && self.review.is_some()
                    && self.currency.pending.take().is_some()
                {
                    if let (false, Ok(verdicts)) = (self.currency.reconciled, &result) {
                        let reviewed: BTreeSet<_> =
                            self.primary_items().map(|i| &i.job_key).collect();
                        if !reviewed.into_iter().eq(verdicts.keys()) {
                            self.replan();
                            self.currency.reconciled = true;
                            return;
                        }
                    }
                    self.currency.verdicts = result.ok();
                    self.currency.revision += 1;
                } else {
                    self.note_stale_drop(StaleKind::Currency);
                }
            }
            WorkerMsg::PlanProgress {
                generation,
                done,
                total,
            } if generation == self.generation => {
                self.plan_progress = Some((done, total));
                // Note FL: a partial's "<counts> · planning…" stays until the full plan lands.
                if !self.partial_shown() {
                    self.status_line = plan_bar_text(self.plan_cause, done, total);
                }
            }
            WorkerMsg::PlanProgress { .. } => {}
            WorkerMsg::Planned { generation, result } if generation == self.generation => {
                self.planning = None;
                self.plan_progress = None;
                self.opening = None;
                // The full plan always wins: no partial of its edit or an older one applies after it.
                self.applied_seq = self.plan_sig.0;
                self.partial_pending = false;
                self.landing += 1;
                match result.and_then(|view| {
                    self.apply_run_shaders(&view)?;
                    Ok(view)
                }) {
                    Ok(view) => {
                        self.preview.resume_encodes();
                        self.landed_sig = Some(self.plan_sig.1);
                        self.landed_docs = Some(self.plan_docs);
                        if let Some(inputs) = &self.last_inputs {
                            self.landed_membership.clone_from(&inputs.set_edits);
                        }
                        self.apply_plan(view);
                        self.shares_landed();
                    }
                    Err(f) => self.plan_failed(f),
                }
                self.landing -= 1;
            }
            WorkerMsg::Planned { .. } => self.note_stale_drop(StaleKind::Plan),
            WorkerMsg::Partial { seq, result } => self.partial_landed(seq, result),
            WorkerMsg::MeshVotes { generation, result } => {
                self.landing += 1;
                self.votes_landed(generation, result);
                self.landing -= 1;
            }
            WorkerMsg::UsedBy { generation, result } => self.used_by_landed(generation, result),
            WorkerMsg::OriginalTextures {
                generation,
                key,
                result,
            } => self.original_landed(generation, key, result),
            WorkerMsg::KnownPaths { generation, result } => {
                self.known_paths_landed(generation, result)
            }
            WorkerMsg::TargetMod { gen, target } => self.target_mod_landed(gen, target),
            WorkerMsg::Panicked { what, message } => {
                match what {
                    // Audit 08f-9: one error dialog. `export_ended` shows it unless the user was leaving (then the
                    // panic arm shows its own, Note BI6) or a dialog is open, which stays (review m1, 08f-6).
                    "export" => {
                        // Final review I2: the worker is gone; nothing waits for the JSON and no `AlsoWalked` comes.
                        self.also_reply = None;
                        self.also_tail = None;
                        let error = format!("internal error: {message}");
                        // The summary of an Also export whose walk panicked stays beside it.
                        self.export
                            .detail
                            .get_or_insert_with(Default::default)
                            .failed = Some(export::RunFailure {
                            exit_code: 3,
                            message: error.clone(),
                            unmade: vec![],
                            lines: vec![],
                        });
                        self.export_ended(Err(error));
                        if self.dialog.is_some() {
                            return;
                        }
                    }
                    "dims" => self.dims_panicked(),
                    "used-by" => self.used_by_panicked(&message),
                    "original-textures" => self.original_panicked(&message),
                    "save-report" => self.report_saving = false,
                    "dds thumbnails" => self.dds_thumbs_asked.clear(),
                    _ => {}
                }
                self.raise_error(format!("internal error in {what}: {message}"));
            }
            other => self.handle_more(other),
        }
    }

    fn reset_plan_state(&mut self) {
        self.targets = Default::default();
        self.target_rules = None;
        self.clear_plan_failure();
    }

    fn clear_plan_failure(&mut self) {
        self.plan_failed = false;
        self.plan_exit_code = None;
        self.plan_failure = None;
    }

    /// Planning can fail after parsing, for example when the selected target is missing.
    fn plan_failed(&mut self, f: PlanFailure) {
        self.land_targets(false);
        self.name_sets_as_documents();
        self.no_plan_lands();
        self.plan_exit_code = Some(f.exit_code);
        self.status_line = format!("Planning failed: {}", f.message);
        self.plan_failure = Some(self.status_line.clone());
        if self.dialog.is_none() {
            self.raise_error(f.message);
        }
    }

    /// An error dialog. (#48's "unless the overwrite question is open" ended with that question, Note FC5.)
    fn raise_error(&mut self, msg: String) {
        self.dialog = Some(Dialog::Error(msg));
    }

    /// Messages the export and the preview handle.
    fn handle_more(&mut self, msg: WorkerMsg) {
        match msg {
            WorkerMsg::ReportSaved { path, result } => self.report_saved(&path, result),
            WorkerMsg::Event(e) => {
                if let Some(tx) = self.export_mode.as_ref().and_then(|m| m.events.as_ref()) {
                    let _ = tx.send(e.clone());
                }
                self.export.on_event(e)
            }
            WorkerMsg::AlsoFinished(s, reply) => {
                self.also_reply = Some(reply);
                self.also_finished(*s)
            }
            WorkerMsg::AlsoWalked(s) => self.also_walked(*s),
            WorkerMsg::ExportDetail(d) => self.export.detail = Some(*d),
            WorkerMsg::ExportDone(result) => self.export_ended(result),
            WorkerMsg::PlanChanged(changed) => self.export_refused(&changed),
            WorkerMsg::Source { token, result } => self.on_source(token, result),
            WorkerMsg::Encoded { token, result } => self.on_encoded(token, result),
            WorkerMsg::Heatmap { id, image } => self.heatmap_landed(id, image),
            WorkerMsg::Dims(dims) => self.dims_landed(dims),
            _ => {}
        }
    }

    /// The export ended: its result, or a worker panic as an error (audit GM-4: one path for both). The pace clock
    /// stops, the JSON/CS/CM files are written or noted, and an error is always logged.
    fn export_ended(&mut self, result: Result<engine::api::BatchSummary, String>) {
        let token = self.export.running.take();
        self.held_export = None;
        // The export can have made the export folder.
        self.folder_looks.get_mut().stale();
        // Note LY: this end's result is made final once, after its last producer.
        self.export.finished = false;
        let cancelled = token.as_ref().is_some_and(|c| c.is_cancelled());
        // Note FC5: a cancelled export writes no NIF edits either (as `finish_json` writes no JSON).
        if cancelled || result.as_ref().is_ok_and(|s| !s.cancelled.is_empty()) {
            self.abandon_nif_export();
        }
        if self.also_reply.is_some() {
            self.also_cancel = token;
        }
        // Note CN: every row ends, whatever ended the export (a refusal or plan error leaves planned rows with no
        // `BatchDone`; a cancelled copy has no event). Note FP2 (T25): a plain export too (`also_error` is None).
        let why = match &result {
            Err(e) => Some(e.clone()),
            Ok(s) => (!cancelled && s.cancelled.is_empty())
                .then(|| self.also_error.clone())
                .flatten(),
        };
        let cancelled = cancelled || result.as_ref().is_ok_and(|s| !s.cancelled.is_empty());
        self.export.cancelled |= cancelled;
        // Note HF9: on a partial or excluding run that ended cleanly, a row still queued is a texture the run left
        // out (an Also phase's own rows have keys of their own folder), not a failure.
        if !cancelled && why.is_none() && !self.export.outside_run.is_empty() {
            self.export.drop_unstarted();
        }
        self.export.end_unfinished(cancelled, why.as_deref());
        let primary = self.export.primary_outcomes(cancelled);
        self.export
            .result
            .get_or_insert_with(Default::default)
            .primary = primary;
        if let Some(p) = self.export.pace.as_mut() {
            p.stop(Instant::now());
        }
        // Note PV: the engine refused the configuration (exit 2): it changed since the plan on screen, so what was
        // approved over that plan goes, and a new plan shows why.
        // A later folder of an Also export can be refused too (Ruling Z): the PBR folder is made, so its JSON stays due.
        let refused = (self.export.detail.as_ref()).is_some_and(|d| d.exit_code() == 2);
        if refused {
            self.abandon_nif_export();
            if result.is_err() {
                self.pending_hair = None;
            }
        }
        let mut failure = None;
        let mut completed = false;
        match result {
            Ok(summary) => {
                // Note LY: the toast waits for the last producer (`finish_export_result`); an Also export's summary
                // holds every phase's refusals.
                self.export.add_engine_rows(&summary.not_written);
                self.export.notes.extend(export::kept_note(&summary));
                completed = !cancelled;
                self.export.summary = Some(summary);
            }
            Err(e) => {
                if let Some(result) = &self.export.result {
                    self.messages
                        .log(messages::Severity::Error, export::result_line(result));
                }
                self.messages
                    .log(messages::Severity::Error, format!("Export failed: {e}"));
                self.export.error = Some(e.clone());
                failure = Some(e);
            }
        }
        self.finish_export(completed, failure);
        // Another folder that waited for this end is planning already.
        if refused && self.planning.is_none() {
            self.replan();
        }
    }

    /// Note SQ: the run stopped before its first file, because it would not write what Review showed. Everything its
    /// start took is put back, the JSON and NIF files it queued are dropped unwritten, and the window plans again for
    /// another press.
    fn export_refused(&mut self, changed: &[String]) {
        self.export.running = None;
        let Some(held) = self.held_export.take() else {
            return;
        };
        self.pending_json = None;
        self.pending_cs = None;
        self.pending_cm = None;
        self.pending_xpmf = None;
        self.pending_cs_skin = None;
        self.pending_hair = None;
        self.nif_export_queued = None;
        self.export = held.export;
        // The user's last action wins: a tick they moved during the run stays as they left it.
        if !self.reencode_touched {
            self.reencode_all = held.reencode_all;
        }
        self.also_error = held.also_error;
        self.also_phases = held.also_phases;
        self.also_written = held.also_written;
        if self.review.is_none() {
            self.review = held.review;
        }
        self.review_json_cache.take();
        self.drawer_epoch += 1;
        if self.review.is_some() {
            self.show_tab(bottom::BottomTab::Review);
        }
        // Not `intent_dropped`: the plan below asks for the currency, and one asked now would be cancelled by it.
        self.invalidate_currency();
        self.plan_changed_dropped();
        let more = match changed.len().saturating_sub(3) {
            0 => String::new(),
            n => format!(" and {n} more"),
        };
        let named = changed[..changed.len().min(3)].join(", ");
        self.messages.notify(
            messages::Severity::Warning,
            format!(
                "No output was written (no DDS, JSON or mesh). Changed since Review: {named}{more}."
            ),
        );
        // A close or another folder asked for while the run started still happens.
        if !self.run_after_export() {
            self.replan();
        }
    }

    /// After the export: the JSON/CS/CM/XPMF files, the checks summary once, then what was asked while the export ran
    /// (close, or open another folder), else its error as a dialog. The export's result is made final at its end
    /// (`after_export`).
    fn finish_export(&mut self, completed: bool, failure: Option<String>) {
        // CL19: only a completed export gets the checks line; a cancel logs just "Export finished".
        if let Some(t) = checks::checks_summary(self).filter(|_| completed) {
            self.messages.notify(messages::Severity::Info, t);
        }
        // Note RD: the records made below are the export's own; an edit made before them still counts.
        let unchanged = !self.project_changed_in_run();
        #[cfg(feature = "test-hooks")]
        if let Some(before) = self.before_finishers.take() {
            before(self);
        }
        self.finish_json();
        let cs = self.pending_cs.take();
        self.finish_cs_pbr(cs);
        let cm = self.pending_cm.take();
        self.finish_cm_json(cm);
        let xpmf = self.pending_xpmf.take();
        self.finish_xpmf(xpmf);
        // The end check can serve the Overwrite only if it can start in this poll.
        self.export.queued_readers =
            (self.export.queued.is_some() && !self.full_plan_pending()).then_some(self.generation);
        self.refresh_left_profiles();
        let skin = self.pending_cs_skin.take();
        self.finish_guarded(skin);
        let hair = self.pending_hair.take().map(|p| p.after_run(&self.export));
        self.finish_guarded(hair);
        if unchanged {
            self.export.run_revision = Some(self.project_revision());
        }
        // Final review I2: an Also export's walk of the folders runs now, on its worker, so it counts the JSON above as
        // this export's. The export stays running (Cancel reaches the walk); `also_walked` does the rest.
        let json = std::mem::take(&mut self.also_json);
        if let Some(tx) = self.also_reply.take() {
            #[cfg(feature = "test-hooks")]
            if let Some(before) = self.before_walk.take() {
                before(self);
            }
            if tx.send(json).is_ok() {
                self.export.running = Some(self.also_cancel.take().unwrap_or_default());
                self.also_tail = Some(failure);
                return;
            }
        }
        self.after_export(failure);
    }

    /// Note GF9: a cancelled run drops the NIF export it queued and the Review answers given for it (GD29), so the
    /// next Review asks again; `app.rs` calls `clear_nif_answers`.
    pub(super) fn abandon_nif_export(&mut self) {
        if self.nif_export_queued.take().is_some() {
            self.nif_clear_answers_request = true;
        }
    }

    /// The end of an export: what was asked while it ran (close, or open another folder), else its error as a dialog.
    fn after_export(&mut self, failure: Option<String>) {
        // `run_after_export` takes an unanswered close or open question away.
        if self.dialog.is_some() {
            self.drop_queued_overwrite(dropped::QUESTION);
        }
        // Note HF9: an Export set / group ends with its run.
        self.set_scope(None);
        // Note SG: a profile this run replaced reads other normals now.
        self.replan_if_unsettled();
        // Note FC5: the run has fully ended (with Also on, after its walk). Opening another folder below clears it.
        // Note LY: the result is final now, or, when NIF edits are due, once they report (`nif_export_result`).
        match self.nif_export_queued.take() {
            Some(approved) => {
                self.export.finish_after_nif = !approved.paths.is_empty();
                self.nif_export_due = Some(approved);
            }
            None => self.export.finish_after_nif = false,
        }
        if !self.export.finish_after_nif {
            self.finish_export_result();
        }
        // A user who cancelled the export to leave does not need its error as a dialog.
        if !self.run_after_export() {
            // Audit 08f-6: an open dialog stays; the error is in the Files tab and the Messages log.
            if let Some(e) = failure.filter(|_| self.dialog.is_none()) {
                self.dialog = Some(Dialog::Error(e));
            }
        }
    }

    /// Whether `sdc.toml` can be saved: `Err(reason)` with no project, a load error, or the read-only flag. A missing
    /// file is fine: the save creates it. Stats the file: call it once. The Also rows show their own text.
    pub fn sdc_toml_writable(&self) -> Result<(), String> {
        let Some(p) = self.project.as_ref() else {
            return Err("No project is open.".into());
        };
        if p.read_only() {
            return Err("sdc.toml could not be loaded, so it is read-only here.".into());
        }
        match std::fs::metadata(p.path()) {
            Ok(m) if m.permissions().readonly() => Err(format!(
                "{} is marked read-only, so changes cannot be saved.",
                p.path().display()
            )),
            _ => Ok(()),
        }
    }

    /// Tests: end the export with a made-up result (`WorkerMsg` is private), as the worker's `ExportDone` would.
    #[cfg(feature = "test-hooks")]
    pub fn end_export_with(&mut self, result: Result<engine::api::BatchSummary, String>) {
        self.export_ended(result);
    }

    /// Tests: hand the model an Also export's summary, as the worker's `AlsoFinished` does.
    #[cfg(feature = "test-hooks")]
    pub fn also_finished_with(&mut self, s: engine::also::AlsoSummary) {
        self.also_finished(s);
    }

    /// Note LY: the documents' revisions summed. Each revision comes from one rising counter, so any change to either
    /// document raises the sum.
    pub(super) fn project_revision(&self) -> u64 {
        let p = self.project.as_ref().map_or(0, ProjectDoc::rev);
        let s = self
            .sets_doc
            .as_ref()
            .map_or(0, crate::sets_doc::SetsDoc::rev);
        p.wrapping_add(s)
    }

    /// Note RD: something other than the running (or just ended) export's own records changed the project since it
    /// started.
    fn project_changed_in_run(&self) -> bool {
        self.export
            .run_revision
            .is_some_and(|r| r != self.project_revision())
    }

    /// Note LY: the project changed since the not-written list was made, so its rows no longer describe what an
    /// export would do.
    pub fn not_written_stale(&self) -> bool {
        self.not_written_stale_text().is_some()
    }

    /// `not_written_stale` in the words of the section, which differ while the export runs (Note RD).
    pub(crate) fn not_written_stale_text(&self) -> Option<&'static str> {
        if self.export.in_flight() {
            return self.project_changed_in_run().then_some(RUN_STALE);
        }
        let made = self.export.revision_at_end?;
        (made != self.project_revision()).then_some(LIST_STALE)
    }

    /// Note LY: Overwrite on the not-written list: the same export again (its scope), approving each ticked row's file
    /// while it still has the hash the row showed. Refused when no ticked row has a hash, and when the project changed
    /// since the list was made. The export's own checks and Review run as for any export. Note RD: while the export
    /// runs, the approvals wait for its end (`start_queued_overwrite`). A click taken here replaces any approval that
    /// waits already (`end_overwrite`).
    pub fn overwrite_not_written(&mut self) -> Result<(), String> {
        let in_flight = self.export.in_flight();
        let stopping = |c: &CancelToken| c.is_cancelled();
        if self.export.running.as_ref().is_some_and(stopping) {
            return Err("The export is being cancelled; choose again when it has ended.".into());
        }
        let selected = |r: &&export::NotWrittenRow| r.selected && r.tickable(in_flight);
        let sidecar = |r: &export::NotWrittenRow| matches!(r.kind, export::RowKind::Sidecar { .. });
        let mut approvals = Approvals::new();
        let mut nif_approvals = Approvals::new();
        let mut same_name = HashSet::new();
        for r in self.export.not_written.iter().filter(selected) {
            let Some(sha) = r.entry.disk_sha256.clone().filter(|_| !sidecar(r)) else {
                continue;
            };
            let path = &r.entry.path;
            let key = engine::publish::path_key(path);
            let taken = approvals
                .entry(key.clone())
                .or_insert_with(|| (path.clone(), sha));
            if taken.0 != *path {
                same_name.insert(path.clone());
            } else if r.kind == export::RowKind::Nif {
                nif_approvals.insert(key, taken.clone());
            }
        }
        let sidecar_rows = self
            .export
            .not_written
            .iter()
            .filter(selected)
            .filter(|r| sidecar(r))
            .count();
        if approvals.is_empty() && sidecar_rows == 0 {
            return Err("Nothing that can be overwritten is selected.".into());
        }
        if let Some(why) = self.not_written_stale_text() {
            return Err(why.into());
        }
        let intent = ExportIntent {
            approvals,
            scope: self.export.scope.clone(),
            revision: self.project_revision(),
            nif_approvals,
        };
        // The other rows go through an export, which asks for itself.
        if let Some(why) = (sidecar_rows > 0).then(|| self.write_refused()).flatten() {
            return Err(why);
        }
        self.end_overwrite();
        if !same_name.is_empty() {
            let files = code_text::counted(same_name.len(), "file", "files");
            self.messages.notify(
                messages::Severity::Warning,
                format!(
                    "Not ticked ({files}): Tessalith can't tell the name from another ticked file's; \
                     overwrite them one at a time"
                ),
            );
        }
        self.export.leave_out(same_name);
        if in_flight {
            self.export.queued_readers = None;
            self.export.queued = Some(intent);
            return Ok(());
        }
        if sidecar_rows > 0 {
            self.overwrite_sidecar_rows()?;
        }
        if intent.approvals.is_empty() {
            return Ok(());
        }
        // This click replaces an export click that still waits, or the older one would open Review over it (TR3).
        self.disarm_write();
        // A `Sidecar` row still on the list reaches the export's new list when it starts (`start_export_pass_with`).
        self.look_at_profiles();
        self.export_go_with(Some(ExportIntent {
            // The sidecar's write moved it.
            revision: self.project_revision(),
            ..intent
        }));
        Ok(())
    }

    /// Note RD: Undo beside the waiting Overwrite. The rows keep their ticks.
    pub(crate) fn undo_queued_overwrite(&mut self) {
        self.end_overwrite();
    }

    /// Note RD: the one way the user takes an Overwrite back (Keep, Undo, a new Overwrite, another Export click, a
    /// cancel in flight): its approval ends in every place it can wait, so an older one never outlives the last click.
    /// It waits on the running export, in a click that waits for a plan or a read, in an open Review and in Review's
    /// pressed Export. An export that waited with it goes too: a void approval never leaves an ordinary export. Review
    /// stays open with the user's own answers, and an export asked for without an approval stays. So does what a run
    /// that still owes its NIF edits was pressed with (rule 7.4). Returns how many files the running export's one held,
    /// for a message.
    fn end_overwrite(&mut self) -> Option<usize> {
        let queued = self.export.queued.take();
        if self.queued_intent.take().is_some() {
            self.export_after_plan = false;
        }
        let held = (self.review.as_mut()).is_some_and(|r| r.intent.take().is_some());
        let pressed = (self.continue_after_plan).take_if(|c| c.carries_intent());
        self.nif_approvals = None;
        self.intent_dropped(held || pressed.is_some());
        queued.map(|i| i.approvals.len())
    }

    /// Note RD: the waiting Overwrite is void: it never starts, not as an ordinary export either, and Messages say why.
    pub(crate) fn drop_queued_overwrite(&mut self, why: &str) {
        if let Some(intent) = self.export.queued.take() {
            self.say_overwrite_dropped(intent.approvals.len(), why);
        }
    }

    fn say_overwrite_dropped(&mut self, files: usize, why: &str) {
        let files = code_text::counted(files, "file", "files");
        self.messages.notify(
            messages::Severity::Warning,
            format!("Not overwritten ({files}): {why}"),
        );
    }

    /// RD3: after the last producer, wait for the reader check and any plan it starts.
    /// Check the approval again on each poll. A void approval must never start an ordinary export.
    fn start_queued_overwrite(&mut self) {
        if self.export.queued.is_none() {
            return;
        }
        if self.project_changed_in_run() {
            return self.drop_queued_overwrite(dropped::PROJECT);
        }
        if self.export.in_flight() {
            self.export.queued_readers = None;
            return;
        }
        let void = if self.export.cancelled {
            Some(dropped::CANCELLED)
        } else if self.export.error.is_some() {
            Some(dropped::FAILED)
        } else if self.also_error.is_some() {
            Some(dropped::ALSO_FAILED)
        } else if self.dialog.is_some() {
            Some(dropped::QUESTION)
        } else if self.export_queued()
            || self
                .export
                .queued_readers
                .is_some_and(|g| g != self.generation)
            || self
                .votes_pending
                .is_some_and(|(_, after_plan)| !after_plan)
        {
            // The user's own export waits for a plan; it stays.
            Some(dropped::PLAN)
        } else {
            None
        };
        if let Some(why) = void {
            return self.drop_queued_overwrite(why);
        }
        if self.full_plan_pending() {
            if self.export.queued_readers.is_none() {
                self.drop_queued_overwrite(dropped::PLAN);
            }
            return;
        }
        let scope = self.export.queued.as_ref().and_then(|i| i.scope.as_ref());
        let scope = scope.map(|s| self.hosted(s));
        if slot_paths::answers_due(self, scope.as_ref()) {
            self.export.queued_readers = None;
            return;
        }
        if self.export.queued_readers.is_none() {
            self.export.queued_readers = Some(self.generation);
            self.look_at_profiles();
        }
        if self.profile_look.is_some() || self.full_plan_pending() {
            return;
        }
        let Some(mut intent) = self.export.queued.take() else {
            return;
        };
        let files = intent.approvals.len();
        intent.revision = self.export.run_revision.unwrap_or(intent.revision);
        self.export_go_with(Some(intent));
        let in_review = (self.review.as_ref()).is_some_and(|r| r.intent.is_some());
        if self.export.running.is_some() || in_review {
            return;
        }
        // It was stopped, or it would wait: a plan is in flight, or a source or `sdc.toml` had changed.
        let waits = std::mem::take(&mut self.export_after_plan);
        self.queued_intent = None;
        let why = if waits {
            dropped::PLAN
        } else {
            dropped::STOPPED
        };
        self.say_overwrite_dropped(files, why);
    }

    /// Task 13: Overwrite on the selected `Sidecar` rows, each straight from its row (no export carries it). A row that
    /// is written leaves the list; one that is refused again keeps its place with the new reason, hash and staged file;
    /// one that met the lock or an error keeps its place as it was (FS-C57). The project's own revision moves with the
    /// write, so the list's is brought along: nothing the user edited changed.
    fn overwrite_sidecar_rows(&mut self) -> Result<(), String> {
        use crate::sets_doc::SideWrite;
        // Note SJ: its own guard: the last export's holds that export's folders and its first answer.
        let guard = command::check::folder_guard(self, Vec::new).zip(self.sets_doc.as_ref());
        let why = guard.and_then(|(g, d)| g.ask(d.sidecar_path().parent()?).err());
        if let Some(why) = why {
            return Err(why);
        }
        let rows = std::mem::take(&mut self.export.not_written);
        let mut list = Vec::with_capacity(rows.len());
        for mut row in rows {
            let (export::RowKind::Sidecar { pending }, true, Some(sha)) =
                (&row.kind, row.selected, row.entry.disk_sha256.clone())
            else {
                list.push(row);
                continue;
            };
            let pending = pending.clone();
            let Some(d) = self.sets_doc.as_mut() else {
                list.push(row);
                continue;
            };
            match d.overwrite_sidecar(&sha, &pending) {
                Ok(SideWrite::Written | SideWrite::Unchanged) => {}
                Ok(SideWrite::Refused {
                    reason,
                    observation,
                    pending,
                    staged_left,
                }) => {
                    row.entry.reason = reason;
                    row.entry.disk_sha256 = match observation {
                        engine::publish::Observation::Present { sha256 } => Some(sha256),
                        _ => None,
                    };
                    row.entry.staged_left = staged_left;
                    row.kind = export::RowKind::Sidecar { pending };
                    row.selected = false;
                    list.push(row);
                }
                Ok(SideWrite::Locked) => {
                    self.messages
                        .notify(messages::Severity::Warning, SIDECAR_LOCKED);
                    list.push(row);
                }
                // The answer to the dialog, Reload or Overwrite, moves the revision, so the row asks for a new export.
                Err(_) if d.changed_on_disk() => {
                    self.auto_save_failed(&SaveError::ChangedOnDisk);
                    list.push(row);
                }
                Err(e) => {
                    self.messages.notify(
                        messages::Severity::Warning,
                        format!("_sdc/generated.json not written: {e}"),
                    );
                    list.push(row);
                }
            }
        }
        self.export.replace_not_written(list);
        self.export.revision_at_end = Some(self.project_revision());
        Ok(())
    }

    /// Note LY: Keep on the not-written list: the files stay as they are and the list is cleared, with a note. Note RD:
    /// an Overwrite clicked before it ends too.
    pub fn keep_not_written(&mut self) {
        self.end_overwrite();
        let n = self.export.keep_not_written();
        if n > 0 {
            let note = format!(
                "Kept {} Tessalith did not write",
                code_text::counted(n, "file", "files")
            );
            self.messages.log(messages::Severity::Info, note.clone());
            self.export.notes.push(note);
        }
    }

    /// Note LY: an intent's approvals as the run's overwrite scope, while the project is still the one the list was
    /// made for (a project edit since makes them void). In export mode the command says it (Note PX).
    fn approved_scope(&self, intent: Option<&ExportIntent>) -> engine::api::OverwriteScope {
        if self.export_mode.as_ref().is_some_and(|mode| mode.foreign) {
            return engine::api::OverwriteScope::Foreign;
        }
        match intent.filter(|i| i.revision == self.project_revision()) {
            Some(i) => engine::api::OverwriteScope::Approved(i.approvals.clone()),
            None => engine::api::OverwriteScope::None,
        }
    }

    /// Note RD: the approvals `intent` holds for the NIF edits of its own press: none once the project changed, as in
    /// `approved_scope`.
    fn nif_approvals_of<'a>(&self, intent: Option<&'a ExportIntent>) -> Option<&'a Approvals> {
        intent
            .filter(|i| i.revision == self.project_revision())
            .map(|i| &i.nif_approvals)
    }

    /// Note RD: Review answered the NIF at `data_path`: the answer is newer than every Overwrite clicked so far, so it
    /// ends their approvals of that NIF, wherever they wait and in the run pressed with one.
    fn nif_answered_in_review(&mut self, data_path: &str) {
        let Ok(path) = meshes::edit_doc::export_path(&self.output_root(), data_path) else {
            return;
        };
        let key = engine::publish::path_key(&path);
        // The key may be another file's (RD8).
        let end = |approvals: &mut Approvals| {
            if approvals.get(&key).is_some_and(|(exact, _)| *exact == path) {
                approvals.remove(&key);
            }
        };
        let pressed = match &mut self.continue_after_plan {
            Some(Continue::Review { intent, .. }) => intent.as_mut(),
            None => None,
        };
        let held = self.review.as_mut().and_then(|r| r.intent.as_mut());
        let queued = [self.export.queued.as_mut(), self.queued_intent.as_mut()];
        for i in queued.into_iter().chain([held, pressed]).flatten() {
            end(&mut i.nif_approvals);
        }
        let run = [&mut self.nif_export_queued, &mut self.nif_export_due];
        for approvals in run.into_iter().flatten().flat_map(|n| &mut n.approvals) {
            end(approvals);
        }
    }

    /// Note RD: the rows are the last frame's. One that an approval answered then, and that this press's `carried` do
    /// not approve, asks.
    fn ask_uncarried_nifs(&mut self, carried: Option<&Approvals>) {
        let shown = std::mem::take(&mut self.nif_rows_approved);
        if shown.is_empty() {
            return;
        }
        let out = self.output_root();
        for r in self.nif_rows.iter_mut().filter(|r| shown.contains(&r.path)) {
            let path = meshes::edit_doc::export_path(&out, &r.path);
            if !path.is_ok_and(|p| approved_hash(carried, &p).is_some()) {
                r.answer = None;
            }
        }
        self.nif_rows_rev += 1;
        self.nif_shown_rev += 1;
    }

    /// Note RD: the one step every Export click starts with, whatever happens to the click after it: Export and Export
    /// set or group (`drop_intents`), Review's Export, and Export this NIF.
    pub(crate) fn export_click_ends_overwrite(&mut self) {
        if let Some(files) = self.end_overwrite() {
            self.say_overwrite_dropped(files, dropped::EXPORT);
        }
    }

    /// Note LY, FS-C30: another Export click supersedes every export still waiting for a plan: the queued click and
    /// Review's queued Export are cancelled with their overwrites, so neither runs under the newer click's scope (an
    /// unchanged scope included), and the overwrite held by Review is dropped.
    fn drop_intents(&mut self) {
        self.export_click_ends_overwrite();
        self.disarm_write();
        self.export_after_plan = false;
        self.continue_after_plan = None;
        self.look_wait = None;
    }

    /// Note LY: the overwrite Review's preview shows: the one Review holds, or the one its pressed Export carries
    /// while it waits for a plan.
    fn review_intent(&self) -> Option<&ExportIntent> {
        let pressed = match &self.continue_after_plan {
            Some(Continue::Review { intent, .. }) => intent.as_ref(),
            None => None,
        };
        self.review
            .as_ref()
            .and_then(|r| r.intent.as_ref())
            .or(pressed)
    }

    /// Note LY: an overwrite was dropped (`dropped`) while Review may be open: its preview is made again without the
    /// approvals.
    fn intent_dropped(&mut self, dropped: bool) {
        if dropped && self.review.is_some() {
            self.invalidate_currency();
            self.request_currency();
        }
    }

    /// Note LY: the export's not-written list, the project revision and the toast, once per export, after its last
    /// producer (the engine, the JSON finishers and the Also walk, or the NIF edits Review queued).
    fn finish_export_result(&mut self) {
        if std::mem::replace(&mut self.export.finished, true) {
            return;
        }
        // The engine's rows are counted from its events already; the producers after it (the JSON finishers, the NIF
        // edits) count here, so the result line and the toast hold every refusal.
        let later = self
            .export
            .not_written
            .iter()
            .filter(|r| r.kind != export::RowKind::Dds)
            .count();
        if let Some(result) = self.export.result.as_mut() {
            result.primary.not_written += later;
        }
        self.export.set_not_written();
        self.export.revision_at_end = Some(self.project_revision());
        self.old_names_exported();
        if self.export.error.is_some() {
            return;
        }
        let failed = self.export.summary.as_ref().is_some_and(|s| s.failed > 0);
        let sev = if self.also_error.is_some() {
            // Note CN: a Vanilla or CM phase failed; the PBR folder is complete, its JSON is still written.
            messages::Severity::Error
        } else if failed {
            messages::Severity::Warning
        } else {
            messages::Severity::Info
        };
        if let (Some(result), Some(_)) = (&self.export.result, &self.export.summary) {
            self.messages.notify(sev, export_finished_text(result));
        }
    }

    /// An export waits for a plan or a check on disk.
    pub fn export_queued(&self) -> bool {
        self.export_after_plan || self.armed.is_some() || self.continue_after_plan.is_some()
    }

    /// Export the folder; first the checks that need an answer (M3a spec §2.5). Sources that changed since the plan
    /// are flagged and the plan is made again first, so the export starts from fresh plans (M3a spec §7).
    pub fn export_clicked(&mut self) {
        // Note LY: another export drops an overwrite still waiting, whatever happens to this click.
        self.drop_intents();
        // Ruling 3c-37: before the scope is cleared.
        if self.dialog_drops_click() {
            return;
        }
        // Note HF9: a plain Export is the whole project, whatever Review was opened for.
        self.set_scope(None);
        self.look_at_profiles();
        self.export_go_with(None);
    }

    /// E3: the header's Export (and the palette's): the whole project, then `export_decided`. A click run at once.
    pub fn header_export_clicked(&mut self) {
        self.header_export_pressed(self.export_press());
    }

    /// `header_export_clicked` for the press `press` (ruling 3c-38: the header's button can wait a frame).
    pub fn header_export_pressed(&mut self, press: ExportPress) {
        // Note LY: another export drops an overwrite still waiting, whatever happens to this click.
        self.drop_intents();
        // Rulings 3c-32, 3c-37, 3c-38: before the scope of an open scoped Review is cleared.
        if self.press_refused(press) {
            return;
        }
        self.set_scope(None);
        self.export_decided();
    }

    /// Ruling 3c-38: what an Export button saw when it fired, read by the UI at the press.
    pub fn export_press(&self) -> ExportPress {
        ExportPress {
            scope_rev: self.scope_rev,
            rows: Some(self.rows_rev()),
        }
    }

    /// What Review's rows describe now (Note NW8).
    pub(crate) fn rows_rev(&self) -> RowsRev {
        RowsRev {
            plan: self.generation,
            edits: self.doc_edits,
            nif: self.nif_edit_rev,
            nif_shown: self.nif_shown_rev,
        }
    }

    /// Rulings 3c-37 and 3c-38, the entry check of a press: an open dialog drops it (`dialog_drops_click`), and so does
    /// a scope that moved since the button fired (a click the UI deferred a frame, Note FC8, while a plan landed and
    /// re-keyed it): a confirmation is for what was on screen at the press. True when it dropped the click.
    fn press_refused(&mut self, press: ExportPress) -> bool {
        if self.dialog_drops_click() {
            return true;
        }
        if press.scope_rev != self.scope_rev {
            self.scope_moved_dropped();
            return true;
        }
        false
    }

    /// A failed replan leaves the previous jobs on screen. Both Export buttons need a successful plan.
    fn refuse_failed_export_plan(&mut self) -> bool {
        if self.root.is_some() && self.plan_failed {
            let why = self
                .toml_read_only_reason()
                .or_else(|| self.refused_plan().map(str::to_owned))
                .unwrap_or_else(|| {
                    "The last plan failed. Reopen the folder to plan it again before exporting."
                        .into()
                });
            self.dialog = Some(Dialog::Error(why));
            return true;
        }
        false
    }

    /// Note NW8: a Review Export press meets other rows than the ones it was made over; nothing starts. The note stays
    /// in the status line while Review shows the new rows (`status_note`), until the next press or Review closes.
    pub(super) fn plan_changed_dropped(&mut self) {
        self.status_note = Some(PLAN_CHANGED.into());
        self.status_line = PLAN_CHANGED.into();
        self.messages
            .notify(messages::Severity::Warning, PLAN_CHANGED);
    }

    /// Note NW8: takes the `PLAN_CHANGED` notice out of `status_note` and the status line; its Messages entry stays.
    pub(super) fn drop_plan_changed_note(&mut self) {
        self.status_note.take_if(|n| *n == PLAN_CHANGED);
        if self.status_line == PLAN_CHANGED {
            self.counts_status();
        } else {
            self.status_line = self
                .status_line
                .replacen(&format!("{PLAN_CHANGED} "), "", 1);
        }
    }

    /// Rulings 3c-35 and 3c-38: an Export confirmed for one scope meets another; nothing starts.
    fn scope_moved_dropped(&mut self) {
        let note = "Export not started: what Review exports changed while the plan was running. \
                    Check Review and press Export again.";
        self.status_line = note.into();
        self.messages.notify(messages::Severity::Warning, note);
    }

    /// E3 (rulings 3c-27, 3c-32, 3c-37): an Export click that meets an open dialog (a click deferred a frame for a
    /// focused field, Note FC8, runs before `actions::keys`' modal guard) is dropped with the warning, before anything
    /// is armed, queued or opened and before any scope changes. True when it dropped the click. The first step of
    /// every function that can arm, queue or start a texture export: `header_export_clicked`, `export_sets`,
    /// `export_from_review`, `export_clicked` and `export_go_with`, `export_decided`, `write_gate`, and `deliver_queued`
    /// for what waited for a landing.
    pub(super) fn dialog_drops_click(&mut self) -> bool {
        if self.dialog.is_none() {
            return false;
        }
        self.queued_export_dropped();
        true
    }

    /// E3, the one rule: nothing is written that the user was not shown. While a plan is in flight a whole-project
    /// click that the label showed as "now" (`settled_writes_now`) waits for the plan; every other click opens Review
    /// at once (a scoped click always, and its Export queues as usual). With no plan in flight the click goes through
    /// `write_gate`. Runs under the scope as it is (Export set / group keeps theirs).
    pub(super) fn export_decided(&mut self) {
        // Ruling 3c-32: the first step of every dispatch, pending or settled.
        if self.dialog_drops_click() {
            return;
        }
        self.status_note = None;
        // Note KG: no project, only NIF edits: Review is where they export.
        if self.root.is_none() && !self.nif_rows.is_empty() {
            self.open_review();
            return;
        }
        if self.root.is_none() || self.refuse_failed_export_plan() {
            return;
        }
        let whole = self.export_scope().is_none();
        if !self.full_plan_pending() {
            self.expand_scope_hosts();
        }
        let pending =
            self.full_plan_pending() || slot_paths::answers_due(self, self.export_scope());
        if !self.export_without_review() || (pending && !(whole && self.settled_writes_now)) {
            self.open_review();
            return;
        }
        self.look_at_profiles();
        if self.full_plan_pending() || self.queued_looks() {
            let files = if pending {
                self.settled_export_files
            } else {
                self.export_files()
            };
            self.armed = Some((self.armed_now(false), files));
            self.delivery_due = !self.full_plan_pending();
            return;
        }
        self.write_gate(false);
    }

    /// E3, rulings 3c-23, 3c-26, 3c-27 and 3c-29: the one gate to a write that skips Review, for the click that
    /// settled at once (`export_decided`) and for the click that waited (`settle_queued`, `waited`). Nothing earlier is
    /// passed in, and the armed click is taken on entry; only the source walk below arms it again. The order is fixed:
    /// - an open dialog drops the click, waiting or not;
    /// - a waiting click compares what it was made against (`ArmedWrite`), and finds the same scope and no Review open,
    ///   or opens Review;
    /// - the source walk: a changed source plans again with a whole-project click armed (with what it was made
    ///   against at the click, ruling 3c-39), or opens the scoped Review. A hand edit of `sdc.toml`, with a session
    ///   open, always plans and arms the click again, under a scope too, so the write or Review follows the new plan;
    ///   Review shows no Export while a plan runs (Note NW8). A click that already waited through its own replan
    ///   never writes on a second change and arms no further plan for it: it opens Review;
    /// - ONE fresh eligibility read (and, for a waiting click, the label's count), then the write or Review.
    fn write_gate(&mut self, waited: bool) {
        let armed = self.armed.take();
        // Ruling 3c-27: first for every click, the waiting one included.
        if self.dialog_drops_click() {
            return;
        }
        if waited {
            let made_for = armed.as_ref().is_some_and(|(a, _)| {
                let now = self.armed_now(a.replanned);
                a.matches_click(&now) && !(a.replanned && self.export_scope().is_some())
            });
            if !made_for || self.review.is_some() {
                self.open_review_with(None);
                return;
            }
        }
        if !self.export_without_review() {
            self.open_review_with(None);
            return;
        }
        // Ruling 3c-39: what the click was made against is read once, at the click: the armed value of a click that
        // waited, or, for one settled at once, now, before the walk. A re-arm keeps it and sets only `replanned`, so
        // the destination confirmed at the click is the only one a later landing can match.
        let (made_for, files) = match armed {
            Some(a) if waited => a,
            // The count held at the last landing can be older than this click.
            _ => (self.armed_now(false), self.export_files()),
        };
        let replanned = made_for.replanned;
        let (n, hand_edited) = self.read_sources();
        let changed = (n > 0 || hand_edited) && self.session.is_some();
        self.walked();
        if changed {
            // A hand edit always plans (Note NW8): Review and the write must come from the plan made after the reload.
            // A click that already waited through its own replan never arms a second one (ruling 3c-29): Review
            // opens and takes the plan.
            if replanned {
                if hand_edited {
                    self.replan();
                }
                self.open_review_with(None);
            } else if !hand_edited && self.export_scope().is_some() {
                self.open_review_with(None);
            } else {
                self.armed = Some((
                    ArmedWrite {
                        replanned: true,
                        ..made_for
                    },
                    files,
                ));
                self.replan();
            }
            return;
        }
        // Ruling 3c-18: the filesystem-derived terms are read fresh, here and nowhere before.
        if self.writes_without_review_fresh() && (!waited || self.export_files() == files) {
            self.write_now();
        } else {
            self.open_review_with(None);
        }
    }

    /// E3 (ruling 3c-26): what a click made now is made against.
    fn armed_now(&self, replanned: bool) -> ArmedWrite {
        let output = self.output_root();
        ArmedWrite {
            scope_rev: self.scope_rev,
            resolved: target_mod::resolve_destination(&output),
            destination: (output, self.export_folder_chosen()),
            target_mod_rev: self.target_mod_rev,
            reencode_all: self.reencode_all,
            replanned,
        }
    }

    /// A waiting write is cancelled where the user is told (a project change, a failed plan, a closed
    /// folder, AF4). Safety does not rest on these sites: `write_gate` compares the armed click when it lands.
    fn disarm_write(&mut self) {
        self.armed = None;
    }

    /// E3: the guards that stop any export (an error dialog, blocks listed in Review), then the write.
    fn write_now(&mut self) {
        if self.export_stopped() {
            return;
        }
        self.start_export_pass_with(None, false);
    }

    /// E3: the answer of the last settled plan, kept while a plan is pending so the header label never flips
    /// under the user's eyes. Written together: the label's count belongs to the answer.
    fn hold_settled(&mut self) {
        // Note RL11: with an answer still out this would hold "no"; `deliver_looked` comes back for it.
        if slot_paths::answers_due(self, None) {
            self.delivery_due = true;
            return;
        }
        // The count is read only when the label can use it (a write-now answer): the default, opted-in-never project
        // pays nothing per plan.
        // Whole-project, whatever scope an open Review has (ruling 3c-14: the header's answer is never a scope's).
        (self.settled_writes_now, self.settled_export_files) = self.whole_writes_now();
    }

    /// E3: `hold_settled` at a settled-to-pending transition, never inside a landing worker result (a landed
    /// plan's tail starts the next plan of the same chain: the pending state never ended).
    fn hold_on_pending(&mut self) {
        if !self.full_plan_pending() && self.landing == 0 {
            self.hold_settled();
        }
    }

    /// E3, TR3: a waiting click settles with the plan that really settles, through the one gate
    /// (`write_gate`); then the settled answer is held again, unless the gate started the next plan.
    fn settle_queued(&mut self) {
        if self.armed.is_some() {
            self.write_gate(true);
        }
        if !self.full_plan_pending() {
            self.hold_settled();
        }
    }
    /// `export_clicked` for the scope as it is (Export set / group keeps theirs), carrying an overwrite intent (Note LY)
    /// when there is one: its scope is applied first, then the intent goes as a value
    /// into the continuation that runs: the queued delivery, Review, the export's start, or with no project the NIF
    /// edits alone (`overwrite_nifs_only`). Every other return drops it.
    fn export_go_with(&mut self, intent: Option<ExportIntent>) {
        // Ruling 3c-37: before the scope changes.
        if self.dialog_drops_click() {
            return;
        }
        if let Some(i) = &intent {
            self.set_scope(i.scope.clone());
        }
        self.status_note = None;
        // Review r2 I4: no project, no export but the NIF edits', which an overwrite reaches here.
        if self.root.is_none() {
            if let Some(i) = intent {
                self.overwrite_nifs_only(i.approvals);
            }
            return;
        }
        if self.refuse_failed_export_plan() {
            return;
        }
        if self.profile_look.is_some() || self.full_plan_pending() {
            self.delivery_due = self.profile_look.is_some();
            self.export_after_plan = true;
            self.queued_intent = intent;
            return;
        }
        let (n, hand_edited) = self.read_sources();
        if (n > 0 || hand_edited) && self.session.is_some() {
            self.export_after_plan = true;
            self.queued_intent = intent;
            self.replan();
            return;
        }
        self.expand_scope_hosts();
        if slot_paths::answers_due(self, self.export_scope()) {
            self.export_after_plan = true;
            self.queued_intent = intent;
            self.delivery_due = true;
            return;
        }
        self.export_checks_with(intent);
    }

    /// Note LY, Note GH8: an overwrite with no project open. There is no texture run (`start_export_pass_with` needs a
    /// project), so it goes to the NIF edits alone, as Review's Export does there (`run_continue`): `app.rs` exports the
    /// open NIF edit at once with these approvals, only when one names its export path (`nif_overwrite_started`).
    fn overwrite_nifs_only(&mut self, approvals: Approvals) {
        self.nif_approvals = Some(approvals);
    }

    /// Note LY: `app.rs` took the NIF-only route's approvals; `answered` when one named a pending NIF edit's export
    /// path, and the NIF export runs now (its result settles the rows, `nif_export_result`); otherwise nothing is
    /// written, the rows stay, and Messages say why.
    pub(crate) fn nif_overwrite_started(&mut self, answered: bool) {
        if !answered {
            self.messages
                .notify(messages::Severity::Warning, NIF_NOT_OPEN);
        }
    }

    /// `nif_approvals`, handed to `app.rs` once.
    pub(crate) fn take_nif_approvals(&mut self) -> Option<Approvals> {
        self.nif_approvals.take()
    }

    /// The guards that stop an export outright, in order: the plan on screen is not the one for these sets, the
    /// export folder is unusable, an `export_blocks` entry. True (with the error dialog, or Review listing the
    /// blocks) when one fired. Shared by `export_checks` and `Continue::Review`, whose decisions can change them.
    fn export_stopped(&mut self) -> bool {
        let Some(root) = self.root.clone() else {
            return true;
        };
        if self.plan_unsettled() {
            return true;
        }
        // With a tick on, Review's gate checks the location and the three folders instead (TA19). A run that skips
        // that gate (a scoped export) writes under `output_root()`, the PBR folder, so that is the one checked
        // (Note HS7).
        if let Some(problem) = (!self.also_runs())
            .then(|| export::export_folder_problem(&root, &self.output_root()))
            .flatten()
        {
            self.dialog = Some(Dialog::Error(problem));
            return true;
        }
        let blocks = pbr_export::export_blocks(self);
        // Notes FO2, PV: the export would run with what is used meanwhile; Review lists the choice and keeps Export off.
        if !blocks.is_empty() || self.export_hold().is_some() {
            self.open_review_with(None);
            return true;
        }
        false
    }

    /// The export checks, then the export itself. C2: a clean project exports without Review; blocks, an open slot
    /// path question or undecided textures open Review instead (R1).
    /// Note LY: an overwrite intent goes to Review or to the export's start; a stop drops it.
    fn export_checks_with(&mut self, intent: Option<ExportIntent>) {
        // Error dialog, or blocks: Review.
        if self.export_stopped() {
            return;
        }
        // Note CN (C1, owner answer 5): a tick opens Review; its Export is the only way to an Also export.
        // Note FB1: no chosen folder is a Review blocker, so the click lists it there instead of writing to `sdc-out`.
        // Note FC5: NIF edits are Review rows; its Export is the only way they are written.
        // Spec C9: an edited PGPatcher JSON is not a trigger; the export keeps it and lists it as not written.
        if self.nif_rows_wait()
            || self.undecided() > 0
            || self.also_runs()
            || self.export_folder_chosen().is_none()
            || self
                .slot_paths_wait(self.export_scope(), || bottom::flagged(self).questions)
                .is_some()
        {
            self.open_review_with(intent);
            return;
        }
        self.start_export_pass_with(intent, false);
    }

    /// The plan on screen is not the one for these sets: the inputs the latest plan was requested with differ from
    /// the ones the model would send now. Export refuses then (`plan_unsettled`) and a member pick waits
    /// (`pick_waits`).
    fn inputs_unsettled(&self) -> bool {
        self.last_inputs
            .as_ref()
            .is_some_and(|l| *l != EngineInputs::of(self))
    }

    /// Plan again after an edit that asked for no plan and still changed what one reads (Note RG): a slot path over a
    /// record's normal, a group that puts another set first.
    pub(super) fn replan_if_unsettled(&mut self) {
        if !self.batch && self.inputs_unsettled() {
            self.replan();
        }
    }

    /// Ruling 3b-F21: why a From another set pick may not store a member's path now, or `None`. It waits on what Export
    /// waits on before it checks anything: a full plan or a scan-database read out (`full_plan_pending`, `export_go_with`)
    /// and a plan that is not the one for these sets (`inputs_unsettled`, `export_stopped`). It also waits after a
    /// plan failed for good (`plan_failed`), as Export does: the items are then the plan before it. A running
    /// plan or read reads "Planning…" (`PICK_PLANNING`); the other two say the plan must run again (`PICK_PLAN_AGAIN`,
    /// ruling 3b-F25). Uncached: the click re-checks with it (`member_game_path`); the menu rows read
    /// `pick_waits_cached`.
    pub fn pick_waits(&self) -> Option<&'static str> {
        if self.full_plan_pending() {
            return Some(sets::PICK_PLANNING);
        }
        self.settled_wait()
    }

    /// `pick_waits` once no plan or scan read is out: a failed plan, or the inputs comparison (it builds
    /// `EngineInputs`). Ruling 3b-F25: both say the plan must run again, as no plan is running to wait for.
    fn settled_wait(&self) -> Option<&'static str> {
        #[cfg(feature = "test-hooks")]
        sets::count_settled_check();
        (self.plan_failed || self.inputs_unsettled()).then_some(sets::PICK_PLAN_AGAIN)
    }

    /// Ruling 3b-F24: `pick_waits` for the From another set rows, drawn every frame a slot menu is open. A running plan
    /// or scan read is checked live; the rest (`settled_wait`) is computed once per `PickKey`, so a frame where nothing
    /// changed builds no `EngineInputs`, scans no set and clones no evidence.
    pub fn pick_waits_cached(&self) -> Option<&'static str> {
        if self.full_plan_pending() {
            return Some(sets::PICK_PLANNING);
        }
        let key = self.pick_key();
        if let Some((k, wait)) = &*self.pick_cache.borrow() {
            if *k == key {
                return *wait;
            }
        }
        let wait = self.settled_wait();
        *self.pick_cache.borrow_mut() = Some((key, wait));
        wait
    }

    /// Ruling 3b-F24: the key of `pick_waits_cached` (`PickKey` lists what each field covers).
    fn pick_key(&self) -> PickKey {
        PickKey {
            view: self.view_key(),
            generation: self.generation,
            project: self.project.as_ref().map(ProjectDoc::rev),
            evidence: self.evidence_rev,
            mesh: self.mesh_rev,
            plan_failed: self.plan_failed,
        }
    }

    /// True (with an error dialog) when the plan on screen is not the one for these sets.
    fn plan_unsettled(&mut self) -> bool {
        if !self.inputs_unsettled() {
            return false;
        }
        let mut msg = String::from(
            "The sets changed while planning (two outputs may share one path), so nothing was exported. \
             Check set names and the match/rename fields, then export again.",
        );
        for c in pbr_export::path_collisions(self) {
            msg.push('\n');
            msg.push_str(&c.text);
        }
        self.dialog = Some(Dialog::Error(msg));
        true
    }

    pub(crate) fn undecided_summary(&self) -> Arc<UndecidedSummary> {
        cached(
            self,
            |c| c.undecided.clone(),
            |c, v| c.undecided = Some(v),
            || {
                #[cfg(feature = "test-hooks")]
                {
                    hot(Hot::UndecidedBuilds);
                    count_item_scans(self.items.len());
                }
                let mut summary = UndecidedSummary::default();
                for (index, item) in self.items.iter().enumerate() {
                    if item.status != ItemStatus::NeedsDecision || !self.item_in_run(item) {
                        continue;
                    }
                    summary.indices.push(index);
                    // FI11: Accept all takes type suggestions only. Alpha needs the user's answer.
                    for d in &item.decisions {
                        match d {
                            Decision::Subtype {
                                suggested: Some(st),
                            } => {
                                if let Some(why) = self.type_mode().lock(*st) {
                                    summary.suggestion_lock = Some(why);
                                } else {
                                    summary.any_suggestion = true;
                                }
                            }
                            Decision::AlphaMeaning => summary.any_alpha = true,
                            _ => {}
                        }
                    }
                }
                Arc::new(summary)
            },
        )
    }

    /// Keys of the undecided textures, in list order.
    pub fn undecided_keys(&self) -> Vec<String> {
        self.undecided_summary()
            .indices
            .iter()
            .map(|&i| self.items[i].key.clone())
            .collect()
    }

    /// Whether the texture asks for its sub-type, and the engine's suggestion for it (the one the confirm-subtype
    /// box preselects). `None`: the sub-type is not what it waits for (an alpha question).
    pub fn subtype_question(&self, key: &str) -> Option<Option<Subtype>> {
        self.item(key)?.decisions.iter().find_map(|d| match d {
            Decision::Subtype { suggested } => Some(*suggested),
            _ => None,
        })
    }

    /// "Accept all suggestions": decide every listed texture that has a suggestion as that suggestion, as one undo
    /// step. A texture without a suggestion stays listed and undecided; alpha and acknowledgements are
    /// never answered here.
    pub fn accept_all_suggestions(&mut self) {
        use std::fmt::Write as _;
        let keys = self.undecided_keys();
        let mut picks: Vec<(String, Subtype)> = keys
            .into_iter()
            .filter_map(|k| {
                let st = self.subtype_question(&k)??;
                Some((k, st))
            })
            .collect();
        if picks.is_empty() {
            return;
        }
        // PBR colour picks lead: deciding a set's diffuse as `pbr_albedo` or `skin_albedo` switches its inferred
        // members (PBR follow), so those members must be looked at afterwards, not decided from the plan's older
        // suggestions.
        picks.sort_by_key(|(_, st)| !(st.is_pbr_color() || sets::is_pbr_diffuse(*st)));
        // Audit 11 (Note Y8): one snapshot, every pick, one step, one plan (not one plan thread per pick).
        self.batch_edit("Accept all suggestions", |m| {
            for (k, st) in &picks {
                let written = m
                    .project
                    .as_ref()
                    .is_some_and(|p| p.effective_value(k, "subtype").is_some());
                if !written {
                    m.decide(k, Answer::Subtype(*st));
                }
            }
        });
        let refused = std::mem::take(&mut self.batch_refused);
        if refused.is_empty() {
            return;
        }
        let reasons: Vec<String> = refused
            .iter()
            .filter_map(|(k, f)| self.row_off(k, f))
            .collect();
        let (n, of) = (refused.len(), picks.len());
        let mut text = format!("{n} of {of} suggestions not accepted.");
        if let Some(why) = reasons.first() {
            let _ = write!(text, " {why}");
        }
        if reasons.len() < n {
            text.push_str(" Pick a type on each texture still listed to see why.");
        }
        self.messages.notify(messages::Severity::Warning, text);
    }

    /// A user edit recorded a step: re-plan as a change (`replan_changed`).
    fn replan_after_edit(&mut self, files_edit: bool) {
        self.type_edit_recorded();
        self.replan_changed(files_edit, PlanCause::Edit);
    }

    /// `replan` for a change the user made to the project (an edit, an undo or a redo): an Export queued behind a
    /// scan-finished read is cancelled with a note (DECISIONS AF4, AF10, AF11). `files_edit`: see `replan_with`.
    fn replan_changed(&mut self, files_edit: bool, cause: PlanCause) {
        let cancel = (self.export_after_plan || self.armed.is_some())
            && self.planning.is_none()
            && matches!(self.votes_pending, Some((_, false)));
        self.replan_with(files_edit, cause);
        if cancel {
            self.export_after_plan = false;
            self.queued_intent = None;
            self.disarm_write();
            self.status_note = Some(
                "Export cancelled: the project changed while scan results were loading — click Export again."
                    .into(),
            );
            self.status_line = self.status_note.clone().unwrap_or_default();
            self.messages
                .log(messages::Severity::Warning, self.status_line.clone());
        }
    }

    /// Run `f`'s edits as one undo step and one plan (audit 11, F3a D5, Note Z3): one snapshot before, `edit_docs`
    /// writes without steps or plans meanwhile, then one step and one `replan` when the text changed. True when it did.
    fn batch_edit(&mut self, label: &str, f: impl FnOnce(&mut AppModel)) -> bool {
        // Note DU6: a batch inside a batch (a sub-type edit with its recipe follow) joins the outer step.
        if self.batch {
            f(self);
            return true;
        }
        let before = Self::snapshot_of(self.project.as_ref(), self.sets_doc.as_ref());
        let previous_type_alpha = self.project.as_ref().and_then(|p| p.type_alpha_edit);
        let dirty = (
            self.project.as_ref().is_some_and(ProjectDoc::is_dirty),
            self.sets_doc
                .as_ref()
                .is_some_and(crate::sets_doc::SetsDoc::is_dirty),
        );
        // JS7: the outer user batch owns the follow-on. Its starting facts and listed values share one index (N8-o).
        let (start, held) = self
            .project
            .as_ref()
            .zip(self.sets_doc.as_ref())
            .filter(|_| self.automatic_step.is_none())
            .map(|(p, s)| {
                let listed = !s.auto_data().is_empty();
                if self.target != engine::config::Target::Cs && !listed {
                    return (None, None);
                }
                let pre = shared_alpha::Tables::of(p);
                (
                    shared_alpha::before(self, &pre),
                    listed.then(|| shared_alpha::listed_without_data(&pre, s)),
                )
            })
            .unwrap_or_default();
        self.begin_batch();
        self.batch_merge = None;
        self.batch_refused.clear();
        self.batch_dropped = None;
        f(self);
        let dropped = self.batch_dropped.take();
        let merge = self.batch_merge.take();
        let post = self.end_writes(held.as_deref().unwrap_or_default());
        let after = Self::snapshot_of(self.project.as_ref(), self.sets_doc.as_ref());
        // N8-d: equal text leaves any leftover data for the next user edit, even if a setter moved a revision.
        if let (Some(b), Some(p)) = (
            start.as_ref().filter(|_| after != before),
            self.project.as_ref(),
        ) {
            let post = post.unwrap_or_else(|| shared_alpha::Tables::of(p));
            self.follow_shared(b, &post);
        }
        self.release_batch();
        let Some(files_edit) =
            self.record_step(label, merge.clone(), before, dirty, previous_type_alpha)
        else {
            // Final re-review R3 (controller ruling): a batch that changes nothing starts no plan, so the follow-ups
            // it queued (under its one key) must not wait for one.
            if let Some(merge) = merge {
                self.follow.retain(|(_, k)| *k != merge);
            }
            return false;
        };
        if let Some(dropped) = dropped {
            self.dropped_fills = dropped;
            self.dropped_fills_step = self.history.pushes;
        }
        self.replan_after_edit(files_edit);
        true
    }

    /// The start of every batch (Note PB5): the cube list and the cubes' own entries are read once, and the documents
    /// hold their text comparison. The caller keeps its own merge key, refusals and dirty handling, and calls
    /// `end_writes` and `release_batch` on every way out.
    fn begin_batch(&mut self) {
        let cubes = self.cube_face_keys();
        let entries = self.project.as_ref().map_or_else(Vec::new, |p| {
            cubes.iter().map(|(k, _)| p.applied_fields(k)).collect()
        });
        self.batch_once = Some(BatchOnce {
            cubes,
            entries,
            claims: None,
            landed: Default::default(),
            views: Default::default(),
            group_ids: Default::default(),
            gone_dropped: false,
            recipe_writable: Default::default(),
            type_picks: HashSet::new(),
            released_normals: Vec::new(),
        });
        if let Some(p) = self.project.as_mut() {
            p.hold();
        }
        if let Some(s) = self.sets_doc.as_mut() {
            s.hold();
        }
        self.batch = true;
    }

    /// After a batch's last write: each cube's changes go to its other five faces (DT31), and the user's Data leaves
    /// `auto_data` (`without_data`: the listed tables without it before the batch). Returns the index of the project
    /// document when that needed one.
    fn end_writes(&mut self, without_data: &[String]) -> Option<shared_alpha::Tables> {
        self.batch = false;
        let (Some(once), Some(p), Some(s)) = (
            self.batch_once.as_mut(),
            self.project.as_mut(),
            self.sets_doc.as_mut(),
        ) else {
            return None;
        };
        for ((k, others), b) in once.cubes.iter().zip(&once.entries) {
            p.copy_entry_changes(k, b, others);
        }
        s.flush_lists(p);
        let picked = once.claims.take().map(|c| c.picked).unwrap_or_default();
        if without_data.is_empty() && picked.is_empty() {
            return None;
        }
        let post = shared_alpha::Tables::of(p);
        shared_alpha::unlist_user_data(without_data, &picked, &post, s);
        Some(post)
    }

    fn release_batch(&mut self) {
        self.batch_once = None;
        if let Some(p) = self.project.as_mut() {
            p.release();
        }
        if let Some(s) = self.sets_doc.as_mut() {
            s.release();
        }
    }

    fn run_continue(&mut self, how: Continue) {
        match how {
            Continue::Review {
                scope_rev,
                rows,
                write_only,
                reencode_all,
                nif_paths,
                intent,
            } => {
                // Note LY: every return below that starts no run drops the click's overwrite with it.
                let carried = intent.is_some();
                // K4: Review closed (another folder, Reload) drops its queued export.
                if self.review.is_none() {
                    return;
                }
                // Ruling 3c-35: confirmed for one scope; the header's Review (or Export set) changed it meanwhile.
                if scope_rev != self.scope_rev {
                    self.scope_moved_dropped();
                    self.intent_dropped(carried);
                    return;
                }
                // Note NW8: any plan or edit since the press may have changed what it was made over, and so may
                // Include in export or Re-encode every output during the wait. Not the live preview: currency moves it
                // alone.
                if rows != Some(self.rows_rev())
                    || reencode_all != self.reencode_all
                    || write_only != self.write_only()
                {
                    self.plan_changed_dropped();
                    self.intent_dropped(carried);
                    return;
                }
                // Note RD: read here, because the save that starts the run moves the revision.
                let approvals = self.nif_approvals_of(intent.as_ref()).cloned();
                self.ask_uncarried_nifs(approvals.as_ref());
                // Note GH8: no project means no texture run (`start_export_pass_with` needs one): the NIF export is due now,
                // and Review closes as `start_export_pass_with` closes it, keeping its NIF answers for that export.
                if self.root.is_none() {
                    match self.review_gate() {
                        Ok(_) => {
                            self.review = None;
                            self.show_tab(bottom::BottomTab::Files);
                            self.nif_export_due = Some(self.reviewed_nif(nif_paths, approvals));
                        }
                        Err(why) => {
                            self.status_line = format!("Export not started: {why}");
                            self.messages
                                .log(messages::Severity::Info, self.status_line.clone());
                            self.intent_dropped(carried);
                        }
                    }
                    return;
                }
                // AF4: a scan-finished read in flight may still start a plan, whoever calls.
                if self.votes_pending.is_some() {
                    self.continue_after_plan = Some(Continue::Review {
                        scope_rev,
                        rows,
                        write_only,
                        reencode_all,
                        nif_paths,
                        intent,
                    });
                    return;
                }
                // The decisions made in Review can change the blocks (a diffuse decided as PBR switches the set's
                // checks on), and an edit after the click can add a pitfall, so the guards and the gate run again
                // on the settled plan (audit 08f-2, Review Focus 1). The target-mod check resolves the folders on
                // disk, which move no key of the cached blockers (Note PX).
                pbr_export::drop_blocks(self);
                if self.export_stopped() {
                    self.intent_dropped(carried);
                    return;
                }
                // P9: `sdc.toml`'s writability again, once per Export click.
                let unwritable = self.also_toml_unwritable();
                if let Some(r) = self.review.as_mut() {
                    r.toml_unwritable = unwritable;
                }
                match self.review_gate() {
                    Ok(_) => {
                        // Note LY: the overwrite this click carries goes to this run, and only to it.
                        self.start_export_pass_with(intent, true);
                        // Note FC5: Review's Export also writes the NIF edits, once the run has ended.
                        self.nif_export_queued = (self.export.running.is_some())
                            .then(|| self.reviewed_nif(nif_paths, approvals));
                        if self.export.running.is_none() {
                            self.intent_dropped(carried);
                        }
                    }
                    Err(why) => {
                        self.status_line = format!("Export not started: {why}");
                        self.messages
                            .log(messages::Severity::Info, self.status_line.clone());
                        self.intent_dropped(carried);
                    }
                }
            }
        }
    }

    /// Mark every item with a source file that differs from the stamp the plan took (`planned_sources`; for a DDS input,
    /// from the stamp taken when it was listed). A raw source feeding such an item is flagged with it.
    /// Returns the number of items flagged.
    pub fn check_sources(&mut self) -> usize {
        let (n, hand_edited) = self.read_sources();
        if hand_edited {
            self.replan_hand_edit();
        }
        n + usize::from(hand_edited)
    }

    fn replan_hand_edit(&mut self) {
        self.replan();
        // Note NW8, ruling 3c-29: the click waiting for the plan this supersedes was made for other rows, so it
        // goes to Review, which asks again over the new plan.
        if self.armed.take().is_some() && self.session.is_some() {
            self.open_review();
        }
    }

    /// `check_sources` without the replan: the number of changed items and whether a hand edit of `sdc.toml` was
    /// reloaded. The export path calls it so the one replan it makes is its own (Note NW8).
    fn read_sources(&mut self) -> (usize, bool) {
        let hand_edited = self.take_hand_edit();
        self.flag_changed(|path| {
            #[cfg(feature = "test-hooks")]
            SOURCE_READS.with(|c| c.set(c.get() + 1));
            Some(SourceStamp::of(path))
        });
        (self.changed_count, hand_edited)
    }

    /// Reloads a hand edit of `sdc.toml`; true when it did.
    fn take_hand_edit(&mut self) -> bool {
        // A hand edit of an `sdc.toml` with nothing to save is simply taken: the next plan reads it. Unsaved edits of
        // `sdc-project.toml` stay beside it (Note PV). With unsaved edits in `sdc.toml` itself the save dialog still asks
        // (audit 2026-10-14 finding 3). Automatic types alone are recorded again (Note FI4).
        let hand_edited = self
            .project
            .as_ref()
            .is_some_and(|p| (!self.unsaved() || !p.needs_save()) && p.changed_on_disk());
        if hand_edited {
            if self.export.in_flight() {
                self.hand_edit_waiting = true;
                self.export.approvals.clear();
                self.drop_queued_overwrite(dropped::PLAN);
                return false;
            }
            let was_unusable = self.toml_unusable();
            self.reread_toml();
            self.prune_recipe_marks();
            match &self.project {
                Some(p) if was_unusable => self.history.clear_onto(&p.text(), &p.skip_paths()),
                _ => self.clear_history(),
            }
            self.refresh_banner();
        }
        hand_edited
    }

    /// Marks the textures whose sources differ from the plan's stamps. `look` answers what is at a path now, or
    /// `None` when it wasn't looked at, which marks nothing.
    fn flag_changed(&mut self, mut look: impl FnMut(&Path) -> Option<Option<SourceStamp>>) {
        // Many jobs can name one file (a set's normal): its stamp is read once.
        let mut on_disk: HashMap<&Path, Option<Option<SourceStamp>>> = HashMap::new();
        let mut differs = |path, planned: SourceStamp| {
            let now = on_disk.entry(path).or_insert_with(|| look(path));
            now.is_some_and(|now| now != Some(planned))
        };
        let mut changed: HashSet<&Path> = HashSet::new();
        for (path, planned) in self.items.iter().flat_map(planned_sources) {
            if planned.is_some_and(|p| differs(path, p)) {
                changed.insert(path);
            }
        }
        let flags: Vec<bool> = self
            .items
            .iter()
            .map(|i| {
                i.stamp.is_some_and(|s| differs(&i.input, s))
                    || changed.contains(i.input.as_path())
                    || planned_sources(i).any(|(path, _)| changed.contains(path))
            })
            .collect();
        for (item, flag) in self.items.iter_mut().zip(&flags) {
            item.changed_on_disk = *flag;
        }
        self.changed_count = flags.iter().filter(|f| **f).count();
    }

    /// Plan again after sources changed on disk; the session cache reloads only the changed files.
    pub fn reload_changed(&mut self) {
        // Note FI1: the DDS tile images are read again with the reload.
        self.clear_dds_thumbs();
        self.replan();
    }

    /// The export's request. Note LY, FS-C19: its overwrite scope is the approvals of Review's intent
    /// (`review_intent`), so Review's preview shows what they do; the run sets its own (`start_export_pass_with`).
    fn export_request(&self) -> Option<BatchRequest> {
        let mut req = self.request()?;
        req.overwrite = self.approved_scope(self.review_intent());
        req.on_existing = if self.reencode_all {
            engine::api::OnExisting::Reencode
        } else {
            engine::api::OnExisting::IfChanged
        };
        req.low_detail = if self.settings.checks.low_detail {
            engine::api::LowDetailMode::Warn
        } else {
            engine::api::LowDetailMode::Off
        };
        req.write_only = self.write_only();
        req.validate = self.settings.validate_exports;
        if let Some(mode) = &self.export_mode {
            req.on_existing = mode.flags.on_existing;
            req.ev.clone_from(&mode.ev);
            req.validate |= mode.flags.validate;
        }
        Some(req)
    }

    /// Save first, then consume Re-encode once the pass has its request. The overwrite intent of this export (Note
    /// LY) is `intent`: its approvals are used only while the
    /// project is the one the list was made for, read before the save (a save moves the documents' revisions).
    /// `reviewed`: Review's Export, which writes only what Review showed (Note SQ).
    fn start_export_pass_with(&mut self, intent: Option<ExportIntent>, reviewed: bool) {
        let overwrite = self.approved_scope(intent.as_ref());
        if self.export.running.is_some() {
            return;
        }
        self.expand_scope_hosts();
        let (Some(session), Some(mut req)) = (self.session.clone(), self.export_request()) else {
            return;
        };
        if let Err(why) = self.check_write_target(&mut req) {
            self.raise_error(why);
            return;
        }
        if self.save().is_err() {
            return;
        }
        // Note LY: the JSON finishers publish under the same approvals, after the engine.
        let approvals = match (&self.export_mode, &overwrite) {
            (Some(mode), _) => mode.approvals.clone(),
            (None, engine::api::OverwriteScope::Approved(map)) => map.clone(),
            (None, _) => BTreeMap::new(),
        };
        req.overwrite = overwrite;
        // `sdc export` presses Review's Export too, over its own plan (Note SQ).
        if reviewed && self.export_mode.is_none() {
            req.shown.clone_from(&self.plan_print);
        }
        let reencode_all = std::mem::take(&mut self.reencode_all);
        self.reencode_touched = false;
        self.nif_export_queued = None;
        let also = self.also_runs();
        let also_error = self.also_error.take();
        let also_phases = std::mem::take(&mut self.also_phases);
        let also_written = self.also_written.take();
        // Final review I2: dropping an earlier export's sender releases its worker (no extra file).
        self.also_reply = None;
        self.also_json.clear();
        self.also_cancel = None;
        self.also_tail = None;
        self.pending_json = pbr_export::prepare_for(self, true);
        self.pending_cs = cs_pbr_export::prepare_for(self, true);
        self.pending_cm = cm_json::prepare_for(self, true);
        self.pending_xpmf = xpmf_json::prepare_for(self, true);
        self.pending_cs_skin = cs_skin_json::prepare_for(self, true);
        self.pending_hair = hair_json::prepare_export(self);
        req.folder_guard = command::check::folder_guard(self, || self.files_after_run());
        let mut omissions = json_finish::left_out(self);
        let refused = [
            self.pending_cs.as_ref().map(|p| &p.omissions),
            self.pending_cm.as_ref().map(|p| &p.omissions),
            self.pending_xpmf.as_ref().map(|p| &p.omissions),
            self.pending_cs_skin.as_ref().map(|p| &p.omissions),
        ];
        omissions.extend(refused.into_iter().flatten().flatten().cloned());
        let held = self.pending_json.iter().flat_map(|p| &p.held);
        omissions.extend(held.map(|(set, why)| Omission {
            kind: FileKind::PgPatcher,
            set: set.clone(),
            why: why.clone(),
            failure: false,
        }));
        // R4: the ticks are for this export only.
        let review = self.review.take();
        self.invalidate_currency();
        self.review_json_cache.take();
        // Note HF9: the textures a partial or excluding run leaves out get no Files row.
        let outside_run = match req.write_only {
            Some(_) => self
                .items
                .iter()
                .filter(|i| !i.job_key.is_empty() && !self.item_in_run(i))
                .map(|i| i.job_key.to_lowercase())
                .collect(),
            None => Default::default(),
        };
        // FS-C57: a `Sidecar` row stays until it is resolved (written, or Keep), however this export started (at once,
        // through Review or after a plan): it goes onto the new list, where a later refusal adds to it.
        let sidecar_rows = self
            .export
            .not_written
            .iter()
            .filter(|r| matches!(r.kind, export::RowKind::Sidecar { .. }))
            .map(|r| export::NotWrittenRow {
                selected: false,
                ..r.clone()
            })
            .collect();
        // One still waits only when this export was asked for before it.
        self.drop_queued_overwrite(dropped::EXPORT);
        self.old_names_for_export();
        let export = export::ExportModel {
            primary_keys: self
                .primary_items()
                .map(|i| (i.job_key.clone(), None))
                .collect(),
            pace: Some(export::Pace::new(Instant::now())),
            validated: req.validate,
            outside_run,
            also_prefixes: match also {
                true => (self.also_folders()[1..].iter())
                    .filter_map(|f| Some(f.file_name()?.to_string_lossy().to_lowercase()))
                    .collect(),
                false => vec![],
            },
            scope: self.export_scope.clone(),
            guard: req.folder_guard.clone(),
            approvals,
            not_written: sidecar_rows,
            run_revision: Some(self.project_revision()),
            ..Default::default()
        };
        let export = std::mem::replace(&mut self.export, export);
        self.held_export = req.shown.is_some().then(|| {
            Box::new(HeldExport {
                export,
                review,
                reencode_all,
                also_error,
                also_phases,
                also_written,
            })
        });
        self.export.take_in(export::Finishing {
            omissions,
            ..Default::default()
        });
        self.show_tab(bottom::BottomTab::Files);
        self.drawer_epoch += 1;
        // The last moment before the run: from here on a cancel ends a run, and the hair JSON is written after any end.
        if self.command_cancelled() {
            return;
        }
        let command = self.export_mode.as_ref().map(|mode| mode.cancel.clone());
        let cancel = command.unwrap_or_default();
        self.export.running = Some(cancel.clone());
        #[cfg(feature = "test-hooks")]
        if let Some(before) = self.before_export_worker.take() {
            before(self);
        }
        if also {
            // One Files tab for the three phases, with progress measured against the PBR folder.
            let spec = self.also_spec();
            crate::worker::spawn_export_also(self.tx.clone(), session, req, spec, cancel);
        } else {
            spawn_export(self.tx.clone(), session, req, cancel);
        }
    }

    /// Note SJ: what the finishers of this export may write.
    fn files_after_run(&self) -> Vec<PathBuf> {
        use json_finish::files;
        let mut out = vec![];
        if let Some(p) = &self.pending_json {
            out.extend((!p.entries.is_empty()).then(|| p.path.clone()));
            out.extend(p.copies.iter().map(|c| c.1.clone()));
        }
        out.extend(files(&self.pending_cs));
        out.extend(files(&self.pending_cm));
        out.extend(files(&self.pending_xpmf));
        out.extend(files(&self.pending_cs_skin));
        // Hair has no targets before the run.
        if let Some(p) = &self.pending_hair {
            out.extend(p.rows_due().map(Path::to_path_buf));
        }
        out
    }

    /// `record_changes` of the sets document. Note SJ: a records folder the guard bars is not opened, and the refusal
    /// goes the way of a sidecar that could not be written.
    fn record_guarded(
        &mut self,
        changes: &crate::sets_doc::SideChanges,
    ) -> std::io::Result<crate::sets_doc::SideWrite> {
        use crate::sets_doc::SideWrite;
        let why = self.export.guard.as_ref().zip(self.sets_doc.as_ref());
        let why = why.and_then(|(g, d)| g.ask(d.sidecar_path().parent()?).err());
        let Some(d) = self.sets_doc.as_mut() else {
            return Ok(SideWrite::Unchanged);
        };
        let Some(why) = why else {
            return d.record_changes(changes);
        };
        let note = format!("_sdc/generated.json not written: {why}");
        if !self.export.notes.contains(&note) {
            self.export.notes.push(note);
        }
        // Refused, not an error: it waits in a row whether or not `sdc-project.toml` can take the hash.
        let refused = SideWrite::Refused {
            reason: engine::publish::NotWrittenReason::Unreadable(why.clone()),
            observation: engine::publish::Observation::Unreadable(why),
            pending: changes.clone(),
            staged_left: None,
        };
        d.record_beside(changes, Ok(refused))
    }

    /// The export ended: write the copies and the JSON of the sets that exported (spec §6.1). Nothing is written
    /// after a cancelled or failed export.
    fn finish_json(&mut self) {
        let Some(p) = self.pending_json.take() else {
            return;
        };
        if let Err((state, why)) = self.json_gate(None) {
            let failed = self.export.error.is_some();
            if let Some(n) = pbr_export::unfinished_note(&p, failed) {
                self.export.notes.push(n);
            }
            let held = pbr_export::held_back(&p, state, &why);
            self.export.take_in(export::Finishing {
                files: held,
                ..Default::default()
            });
            return;
        }
        self.copy_files(&p);
        let root = p.root.clone();
        let shas = self
            .sets_doc
            .as_ref()
            .map(|d| history::normalized_records(&d.pgp_json_shas()))
            .unwrap_or_default();
        // Spec C1, FS-C31: the claim is the record written for this very file; the legacy single hash names no path,
        // so it proves nothing here.
        let recorded = history::record_for(&shas, &p.path).map(str::to_owned);
        // Note LY, spec C9: the export's approval for this exact path is the only approval, and it alone decides, as in
        // Review's preview (FS-C35).
        let approved = json_finish::approved_for(&self.export.approvals, &p.path);
        let named: Vec<String> = vec![p
            .path
            .strip_prefix(&root)
            .unwrap_or(&p.path)
            .to_string_lossy()
            .into_owned()];
        // Note FP6 (T23): these say where the JSON went, so they are kept only when this export writes one.
        let orphans: Vec<String> = history::orphans(&shas, &root, named.iter())
            .into_iter()
            .map(|old| {
                format!(
                    "{}: the PGPatcher JSON is now {}; the old file was left in place and PGPatcher still reads it",
                    old.display(),
                    p.path.display()
                )
            })
            .collect();
        let mut fin = export::Finishing {
            guard: self.export.guard.clone(),
            ..Default::default()
        };
        let finish = pbr_export::finish(
            &p,
            &self.export.rows,
            recorded.as_deref(),
            approved,
            &mut fin,
        );
        fin.files.extend(finish.outcome(&p.path));
        if matches!(finish, pbr_export::Finish::Written(..)) {
            self.export.notes.extend(orphans);
        }
        self.export.take_in(fin);
        match finish {
            pbr_export::Finish::Written(sha, _) => {
                self.also_json.push(p.path.clone());
                self.record_json_sha(&p.path, &sha)
            }
            // Note LY: a file kept is a not-written row, which the drawer's Overwrite approves; nothing asks before or
            // after the export (Note FC5, spec C9).
            pbr_export::Finish::Refused(entry) => {
                let t = format!(
                    "PGPatcher JSON not written: {}; see Not written in the Files tab",
                    p.path.display()
                );
                self.messages.notify(messages::Severity::Warning, t);
                self.export.not_written.push(export::NotWrittenRow {
                    kind: export::RowKind::Json {
                        kind: review::JsonKind::PgPatcher,
                    },
                    entry,
                    selected: false,
                });
            }
            pbr_export::Finish::Failed(_) | pbr_export::Finish::Nothing => {}
        }
    }

    /// Note PX53: the project's DDS files, which no writer of the export may replace.
    pub(super) fn dds_sources(&self) -> engine::sources::Sources {
        #[cfg(feature = "test-hooks")]
        self.dds_indexes.set(self.dds_indexes.get() + 1);
        let dds = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dds"));
        let dds = self.items.iter().filter(|i| dds(&i.input));
        engine::sources::Sources::new(dds.map(|i| (i.input.as_path(), i.job.is_some())))
    }

    /// The hashes a borrowed copy at `dsts` may replace: the copy record's in `shas`, and the DDS manifest's where the
    /// file is the very one the export wrote there as the set's own (LY1). No claim where a job of the plan writes, in
    /// the run or not: the manifest would vouch for that set's file (Note SZ4).
    pub(super) fn copy_records<'a>(
        &self,
        mut shas: BTreeMap<String, String>,
        dsts: impl Iterator<Item = &'a Path>,
    ) -> BTreeMap<String, String> {
        let root = self.sets_root();
        let written = std::cell::OnceCell::new();
        // A path by the folder it resolves to, so that a junction names the file it reaches.
        let mut folders = HashMap::<PathBuf, PathBuf>::new();
        let mut key = |p: &Path| {
            let (Some(dir), Some(name)) = (p.parent(), p.file_name()) else {
                return engine::publish::path_key(p);
            };
            let dir = folders.entry(dir.to_path_buf()).or_insert_with(|| {
                target_mod::resolve_review_directory(dir).unwrap_or_else(|| dir.to_path_buf())
            });
            engine::publish::path_key(&dir.join(name))
        };
        let mut jobs = None;
        for dst in dsts {
            let Some(sha) = history::sha256_of(dst) else {
                continue;
            };
            if history::record_for(&shas, dst) == Some(sha.as_str()) {
                continue;
            }
            let jobs = jobs.get_or_insert_with(|| {
                let own = self.items.iter().filter(|i| !self.is_no_set(&i.key));
                let outputs = own.filter_map(|i| i.job.as_ref().map(|j| key(&j.output)));
                outputs.collect::<HashSet<_>>()
            });
            if jobs.contains(&key(dst)) {
                continue;
            }
            // shortcut: Review comes here again until the export records the copy; keep the manifest by stamp if a
            // large project's Review gets slow.
            let written = written.get_or_init(|| {
                engine::manifest::Manifest::at(&root)
                    .read()
                    .unwrap_or_default()
            });
            let ours = engine::manifest::written_subtype(written, &root, dst);
            if ours.is_ok_and(|s| s.is_some()) {
                history::put_record(&mut shas, dst, sha);
            }
        }
        shas
    }

    /// The vanilla borrowed-slot copies, and their hash records (Note BV3).
    fn copy_files(&mut self, p: &pbr_export::PendingJson) {
        if p.copies.is_empty() {
            return;
        }
        // The export planned for itself, so it knows files that the plan on screen doesn't.
        let sources = match self.export.detail.as_ref().and_then(|d| d.run.as_ref()) {
            Some(export::RunDetail::Plain { sources, .. }) => sources.clone(),
            _ => Arc::new(self.dds_sources()),
        };
        sources.look_again();
        let mut fin = export::Finishing {
            guard: self.export.guard.clone(),
            ..Default::default()
        };
        let Some(d) = self.sets_doc.as_ref() else {
            pbr_export::copy_files(
                p,
                &self.export.rows,
                &mut Default::default(),
                &self.export.approvals,
                &sources,
                &mut fin,
            );
            self.export.take_in(fin);
            return;
        };
        // FS-C60: the table is normalized before the copies change it, as the guarded finishers' (`normalized_records`),
        // so a legacy key the run left alone is no change and never puts back a hash another instance removed.
        let dsts = p.copies.iter().map(|(_, dst, ..)| dst.as_path());
        let old = history::normalized_records(&d.copy_shas());
        // What the DDS manifest vouches for counts for this publication alone: only what was written or adopted is
        // recorded.
        let mut claims = self.copy_records(old.clone(), dsts);
        let done = pbr_export::copy_files(
            p,
            &self.export.rows,
            &mut claims,
            &self.export.approvals,
            &sources,
            &mut fin,
        );
        self.export.take_in(fin);
        let mut shas = old.clone();
        for dst in &done {
            if let Some(sha) = history::record_for(&claims, dst) {
                history::put_record(&mut shas, dst, sha.to_string());
            }
        }
        self.report_unrecordable(&shas, done.iter().map(PathBuf::as_path));
        // FS-C54: as `finish_guarded`, the copies written or adopted are asked of the sidecar.
        let touched = history::recorded_keys(&shas, &done);
        let changed = shas != old;
        if !changed && touched.is_empty() {
            return;
        }
        self.record_run(crate::sets_doc::HashTable::Copy, &shas, &touched, changed);
    }

    /// A finisher's record (FS-C53, FS-C54): `shas` in `table`, naming the files the run wrote or adopted (`touched`),
    /// then its note and the save (`after_record`). `changed`: the run changed a record. A run that changed none can
    /// still change the document: a re-asserted record it lacked (another instance's, which a sidecar write took into
    /// memory) reaches it, and is saved as any record.
    pub(super) fn record_run(
        &mut self,
        table: crate::sets_doc::HashTable,
        shas: &BTreeMap<String, String>,
        touched: &std::collections::BTreeSet<String>,
        changed: bool,
    ) {
        let Some(d) = self.sets_doc.as_mut() else {
            return;
        };
        let was_dirty = d.defer_record_save();
        let before = (!changed).then(|| d.text());
        let changes = d.table_changes(table, shas, touched);
        let side = self.record_guarded(&changes);
        let text = self.sets_doc.as_ref().map(|d| d.text());
        let changed = changed || before.is_some_and(|t| Some(t) != text);
        self.report_unrecorded(&side, touched);
        self.settle_carried(&side, &changes);
        self.after_record(side, &changes, changed, was_dirty);
    }

    /// FS-C59: a record written to the sidecar resolves the carried `Sidecar` rows of this export path by path: each
    /// path it recorded or removed leaves every row, and a row left with nothing to record goes. An Overwrite of what
    /// stays then never merges an older hash over this one. FS-C62: so does one the sidecar already held under the
    /// lock (`Unchanged`), which verified that the changes are on disk.
    fn settle_carried(
        &mut self,
        side: &std::io::Result<crate::sets_doc::SideWrite>,
        changes: &crate::sets_doc::SideChanges,
    ) {
        use crate::sets_doc::SideWrite;
        // Empty changes return Unchanged without reading the sidecar.
        if changes.is_empty() || !matches!(side, Ok(SideWrite::Written | SideWrite::Unchanged)) {
            return;
        }
        let Some(doc) = self.sets_doc.as_ref() else {
            return;
        };
        self.export.list_changed();
        self.export
            .not_written
            .retain_mut(|row| match &mut row.kind {
                export::RowKind::Sidecar { pending } => {
                    pending.forget(changes);
                    pending.settle_removals(doc);
                    !pending.is_empty()
                }
                _ => true,
            });
    }

    /// After a hash record: its note, then the save of `sdc-project.toml` (`save_hash_record`). FS-C54: a run that
    /// changed no record (`changed` false) only asked the sidecar for the ones it wrote or adopted; the document is not
    /// saved then, and a sidecar that already held them adds no note.
    fn after_record(
        &mut self,
        side: std::io::Result<crate::sets_doc::SideWrite>,
        changes: &crate::sets_doc::SideChanges,
        changed: bool,
        was_dirty: bool,
    ) {
        if !changed {
            if !matches!(side, Ok(crate::sets_doc::SideWrite::Unchanged)) {
                self.note_side(side, changes);
            }
            return;
        }
        if self.note_side(side, changes) {
            return;
        }
        self.save_hash_record(changes, was_dirty);
    }

    /// What a write of `_sdc/generated.json` says to the user (Task 13): a note, and for a refusal one `Sidecar` row of
    /// the export's list, which carries what is still to be recorded (a second refusal of the same export adds its
    /// changes to that row). `changes` is what was to be recorded: with no file that took it, an error gets a row too (Note
    /// RS1). Returns whether there is no saved copy to make: `sdc-project.toml` is read-only, or the lock timed out, which
    /// recorded nothing in it (FS-C55).
    fn note_side(
        &mut self,
        side: std::io::Result<crate::sets_doc::SideWrite>,
        changes: &crate::sets_doc::SideChanges,
    ) -> bool {
        use crate::sets_doc::SideWrite;
        let Some(d) = self.sets_doc.as_ref() else {
            return false;
        };
        let read_only = d.read_only();
        let blocked = d.unrecorded(changes).filter(|_| !read_only);
        let side = match side {
            Err(e) if blocked.is_some() => Ok(SideWrite::Refused {
                reason: engine::publish::NotWrittenReason::Unreadable(e.to_string()),
                observation: engine::publish::Observation::Unreadable(e.to_string()),
                pending: changes.clone(),
                staged_left: None,
            }),
            side => side,
        };
        let locked = matches!(side, Ok(SideWrite::Locked));
        let path = d.sidecar_path();
        let note = |notes: &mut Vec<String>, text: String| {
            if !notes.contains(&text) {
                notes.push(text);
            }
        };
        match side {
            Ok(SideWrite::Written | SideWrite::Unchanged) if read_only => {
                note(&mut self.export.notes, SIDECAR_ONLY.into());
            }
            Ok(SideWrite::Written | SideWrite::Unchanged) => {}
            Ok(SideWrite::Locked) => note(&mut self.export.notes, SIDECAR_LOCKED.into()),
            Ok(SideWrite::Refused {
                reason,
                observation,
                pending,
                staged_left,
            }) => {
                // Export mode records nothing in `sdc-project.toml`, as these texts would say; `record_failures` says it.
                if self.export_mode.is_none() {
                    let text = match blocked {
                        Some(place) => {
                            let why = file_tables::unusable_in(&place, DocKind::Project.file());
                            format!("hash not recorded: _sdc/generated.json was not written. {why}")
                        }
                        None if read_only => SIDECAR_KEPT_READ_ONLY.into(),
                        None => SIDECAR_KEPT.into(),
                    };
                    note(&mut self.export.notes, text);
                }
                let entry = engine::publish::NotWritten {
                    path,
                    reason,
                    disk_sha256: match observation {
                        engine::publish::Observation::Present { sha256 } => Some(sha256),
                        _ => None,
                    },
                    staged_left,
                };
                self.export.list_changed();
                let rows = &mut self.export.not_written;
                let mut pending = Some(pending);
                for row in rows.iter_mut() {
                    if let export::RowKind::Sidecar { pending: held } = &mut row.kind {
                        held.merge(&pending.take().unwrap_or_default());
                        row.entry = entry.clone();
                    }
                }
                if let Some(pending) = pending {
                    rows.push(export::NotWrittenRow {
                        kind: export::RowKind::Sidecar { pending },
                        entry,
                        selected: false,
                    });
                }
            }
            Err(e) if read_only => note(&mut self.export.notes, format!("hash not recorded: {e}")),
            Err(_) => {}
        }
        read_only || locked
    }

    /// The hash recorded for Tessalith's last PGPatcher JSON at `path` (#43: per name), which Review's preview reads.
    /// Like `finish_json`'s claim it is the per-name record alone (spec C1, FS-C27): the legacy single hash of a
    /// project from before per-name records names no path, so it proves nothing.
    fn pgp_record(&self, path: &std::path::Path) -> Option<String> {
        let d = self.sets_doc.as_ref()?;
        history::record_for(&history::normalized_records(&d.pgp_json_shas()), path)
            .map(str::to_owned)
    }

    /// Record the hash of the JSON just written and save `sdc-project.toml`, so the record matches the disk. While
    /// the project file is read-only (a bad `sdc-project.toml`, ruling P8) the JSON is still written but no hash is
    /// recorded: the next export then asks before overwriting it.
    fn record_json_sha(&mut self, path: &std::path::Path, sha: &str) {
        let Some(d) = self.sets_doc.as_mut() else {
            return;
        };
        let was_dirty = d.defer_record_save();
        // #43: one record per name; audit 08c-1: keyed by `record_key`, and kept when its file is gone; FS-C31: under
        // the exact path written.
        let mut shas = history::normalized_records(&d.pgp_json_shas());
        history::put_record(&mut shas, path, sha.to_string());
        // FS-C54: the file written (or adopted) names its record even when the hash is the same.
        let touched = history::recorded_keys(&shas, [path]);
        let changes = d.pgp_changes(&shas, &touched, sha);
        let side = self.record_guarded(&changes);
        self.report_unrecordable(&shas, [path]);
        self.report_unrecorded(&side, &touched);
        self.settle_carried(&side, &changes);
        // Note FC11 (supersedes P21's next-export ask): a read-only document still gets the sidecar's record.
        if self.note_side(side, &changes) {
            return;
        }
        self.save_hash_record(&changes, was_dirty);
    }

    /// Saves `sdc-project.toml` after a hash was recorded, unless it already held unsaved edits (set edits and
    /// Undo stay live while an export runs; Note BD2): those are the user's to save or discard, so the record waits
    /// for the next Save. The hash is also recorded at write time, so the next export does not ask (Note FC11).
    fn save_hash_record(&mut self, changes: &crate::sets_doc::SideChanges, was_dirty: bool) {
        let doc = self.sets_doc.as_ref();
        let held = doc.is_some_and(|d| d.unrecorded(changes).is_none());
        if self.save_record(was_dirty) && held {
            const NOTE: &str = "hash recorded; written with the next Save";
            // One hash record per JSON kind and export: one note.
            if !self.export.notes.iter().any(|n| n == NOTE) {
                self.export.notes.push(NOTE.into());
            }
        }
    }

    /// The one save-if-clean rule for records kept outside the undo history (JSON hashes; P14): saves
    /// `sdc-project.toml` when it had no unsaved edits and `sdc.toml` can be used (Note PV), else leaves the record for
    /// the next Save. True when it deferred. Export mode has no next Save: it leaves the document alone (Note PX).
    pub(crate) fn save_record(&mut self, was_dirty: bool) -> bool {
        if self.saves_nothing() {
            return false;
        }
        if was_dirty || self.toml_unusable() {
            return true;
        }
        let Some(d) = self.sets_doc.as_mut() else {
            return false;
        };
        match d.save(false) {
            Ok(()) => false,
            Err(e) => self.hash_record_failed(&e),
        }
    }

    /// A JSON hash record that did not save (audit item 16): the save question (Overwrite / Reload for a file
    /// changed on disk), unless a dialog is open; an open question must stay, so the error goes to the notes then.
    /// True when the record was left for the next Save (Note SH8).
    fn hash_record_failed(&mut self, e: &SaveError) -> bool {
        if self.waits_for_save(e) {
            return self.auto_save_failed(e);
        }
        if self.dialog.is_some() {
            self.export
                .notes
                .push(format!("{}: {e}", DocKind::Project.file()));
        } else {
            self.save_failed(DocKind::Project, e);
        }
        false
    }

    /// Note SH8: a save that comes by itself has no question for both files to ask, as nobody pressed Save.
    fn waits_for_save(&self, e: &SaveError) -> bool {
        matches!(e, SaveError::ChangedOnDisk) && !matches!(self.rename_unsaved(), Ok(false))
    }

    fn drop_saved_later_note(&mut self) {
        if self.status_note.take_if(|n| *n == SAVED_LATER).is_some() {
            self.counts_status();
        }
    }

    /// A save that came by itself failed: the question for that one file, or, beside an unsaved rename, nothing: the
    /// value stays an unsaved change for the next Save. True then.
    pub(super) fn auto_save_failed(&mut self, e: &SaveError) -> bool {
        if !self.waits_for_save(e) {
            self.save_failed(DocKind::Project, e);
            return false;
        }
        if let Some(d) = self.sets_doc.as_mut() {
            d.keep_as_edit();
        }
        self.status_note = Some(SAVED_LATER.into());
        self.status_line = SAVED_LATER.into();
        true
    }

    /// The export ended: do what was asked while it ran (close, or open another folder). True when there was
    /// something to do (only an answered question counts).
    fn run_after_export(&mut self) -> bool {
        // A question still unanswered when the export ends by itself is dropped, not assumed to be a yes: the window
        // stays, and the user sees the report.
        if matches!(self.dialog, Some(Dialog::ExportRunning(_))) {
            if let Some(Dialog::ExportRunning(AfterExport::Open(root))) = self.dialog.take() {
                self.open_skipped(&root, "the export finished before you answered");
            }
            self.keep_open();
            // An answer to an earlier question goes too: left armed, it would act on the next export.
            if let Some(AfterExport::Open(root)) = self.after_export.take() {
                self.open_skipped(&root, "the export finished before you answered");
            }
            return false;
        }
        let action = self.after_export.take();
        match action {
            None => false,
            Some(AfterExport::Close) => {
                self.close_ready = true;
                true
            }
            Some(AfterExport::Open(root)) => {
                // Not opened here: text typed while the export stopped is still in a field.
                self.want_folder(root);
                true
            }
        }
    }

    /// True once, when the window may close because the export that was in its way has ended. The window then asks
    /// `request_close` again (unsaved edits still ask).
    pub fn take_close_ready(&mut self) -> bool {
        std::mem::take(&mut self.close_ready)
    }

    /// Shows `path` in Explorer, as Pack's Open folder does (the Archives view's Open folder, Note IL4).
    pub fn open_in_explorer(&mut self, path: PathBuf) {
        self.shell.push(shell::ShellRequest::Open(path));
    }

    /// The answer to `Dialog::ExportRunning`: cancel the export and do `action` when it has ended, or keep it running.
    pub fn resolve_export_running(&mut self, action: AfterExport, cancel_and_continue: bool) {
        self.dialog = None;
        if !cancel_and_continue {
            self.keep_open();
            // "Keep running" withdraws any earlier "cancel and …": the user now wants the export to finish and
            // nothing to happen after it (spec §8).
            self.after_export = None;
            return;
        }
        if let Some(AfterExport::Open(root)) = self.after_export.replace(action) {
            self.open_skipped(&root, "another request took priority");
        }
        // Note FC2 (supersedes CL27 M2): there is no held pass to wait for; Stop cancels at the next file.
        if self.export.running.is_some() {
            self.cancel_export();
        } else {
            // It ended while the dialog was up.
            self.run_after_export();
        }
    }

    pub fn cancel_export(&mut self) {
        if let Some(c) = &self.export.running {
            c.cancel();
        }
        // Note RD: also between the engine's end and the NIF result, when no worker is left to cancel.
        if self.export.in_flight() {
            if let Some(files) = self.end_overwrite() {
                self.say_overwrite_dropped(files, dropped::CANCELLED);
            }
        }
    }

    /// An Also output has no primary job. Prefer a texture over the helper that fed it (TW4).
    pub(crate) fn select_source(&mut self, path: &Path) -> bool {
        let Some(item) = self
            .items
            .iter()
            .filter(|i| i.input == path || planned_sources(i).any(|(p, _)| p == path))
            .min_by_key(|i| {
                (
                    i.kind == ItemKind::Helper,
                    i.input != path,
                    i.kind == ItemKind::Packed,
                )
            })
        else {
            return false;
        };
        // NW5: when the helper owns the recipe's very key, only the recipe's set can show its failure.
        if let Some(set) = item.set_key.as_ref().filter(|set| {
            self.item(&item.key)
                .is_some_and(|i| i.set_key.as_ref() != Some(*set))
                && sets::views(self).iter().any(|v| v.key == **set)
        }) {
            let set = set.clone();
            self.select_set(&set);
        } else {
            let key = item.key.clone();
            self.select_linked_item(&key);
        }
        true
    }

    /// A restore must leave Helpers collapsed. Only a click through to a helper opens it (FB12).
    pub(crate) fn select_linked_item(&mut self, key: &str) {
        if self.item(key).is_some_and(|i| i.kind == ItemKind::Helper) {
            self.filter.hide_helpers = false;
            self.nav.reveal_item = Some(key.to_owned());
        }
        self.select_item(key);
    }

    /// Select the texture whose output is `job_key`. False when no item has that output.
    pub fn select_job(&mut self, job_key: &str) -> bool {
        let Some(k) = self
            .items
            .iter()
            .find(|i| i.job_key == job_key)
            .map(|i| i.key.clone())
        else {
            return false;
        };
        self.select_item(&k);
        true
    }

    fn apply_plan(&mut self, mut view: PlanView) {
        self.recipes_landed = std::mem::take(&mut view.recipes);
        self.keep_type_base();
        // Look the expanded item's set up before the items are replaced: if the item vanishes, its set is the
        // fallback selection (Review Focus 1).
        let expanded_set = self
            .expanded
            .as_deref()
            .and_then(|k| self.item(k))
            .filter(|i| !self.is_no_set(&i.key))
            .and_then(|i| i.set_key.clone());
        // In a multi-selection the entries that are left take over (`prune_selection`).
        let selected_expanded = self.expanded.is_some()
            && !self.in_bulk()
            && self.selection == Selection::Item(self.expanded.clone().unwrap_or_default());
        // Resolve the filter under the old plan before moving its key to the new root.
        let filter_names_an_id = self.set_filter_names_an_id();
        // Final fix I2: the views of the plan before, to splice (`carry_views` below).
        let old_key = self.view_key();
        let carried = std::mem::take(&mut *self.views.borrow_mut());
        let paths_changed = self.slot_paths != self.pending_slot_paths;
        self.slot_paths = std::mem::take(&mut self.pending_slot_paths);
        // An export waiting for a source replan still belongs to the rules on screen at the click.
        if self.export_mode.is_none()
            && self.export_queued()
            && (self.target != view.target
                || self.target_rules != view.rules
                || self.changed_type_message().is_some())
        {
            let why = self
                .changed_type_message()
                .unwrap_or_else(|| self.changed_mode_message(view.rules.as_deref()));
            self.drop_waiting_export();
            self.raise_error(why);
        }
        self.clear_plan_failure();
        self.target = view.target;
        self.target_rules = view.rules;
        self.land_targets(true);
        if self.settings_tab_open {
            self.inherited_rdo = self.read_inherited_rdo();
        }
        self.input_count = view.input_count;
        let old_items = std::mem::replace(&mut self.items, view.items);
        self.changed_count = 0;
        self.request_dds_thumbs();
        // K1: the checks run on this plan's analyses at the end of the poll that lands it.
        self.check_state.plans_applied += 1;
        self.invalidate_views();
        let old_sets = std::mem::replace(&mut self.sets, view.sets);
        let old_root = self.sets_root.replace(view.output_root);
        self.producers = self.project_producers(view.producers);
        self.rekey_scope(old_root.as_deref());
        self.rekey_selected_and_filtered_sets(old_root.as_deref(), filter_names_an_id);
        // Before anything reads the views, which take the settings of a moving set from its new id.
        self.land_set_moves();
        // Note HQ6: after the output root lands, since the game paths are read under it.
        self.refresh_game_paths();
        self.unmatched_keys = view.unmatched;
        // Note NQ9: the log is append-only, so only a changed list adds rows.
        if view.ignored_keys != self.ignored_keys {
            for w in &view.ignored_keys {
                self.messages
                    .log(messages::Severity::Info, w.message.clone());
            }
        }
        self.ignored_keys = view.ignored_keys;
        self.batch_preset = view.preset_id;
        self.inherited_preset = Some(self.batch_preset.clone())
            .filter(|p| self.project_preset().is_none() && p != default_preset_for(self.target));
        self.loaded_user_presets = view.user_presets;
        self.suffix_aliases = view.suffix_aliases;
        self.skipped_user_presets = view.skipped_user_presets;
        self.plan_skipped = view.skipped.into();
        self.old_names.planned = view.planned;
        self.plan_print = view.print;
        if let Some(presets) = self.presets.as_mut() {
            presets.follow_folder();
        }
        self.unreadable = view.unreadable;
        self.layout_warning = view.layout_warning;
        self.skipped_sources = view.skipped_sources;
        // Final fix I2: only the sets whose views changed are built again (the frame after a full plan must not
        // rebuild 3k views). The export blocks and asks are built again: they are checked on each full plan (FL7).
        if let Some(scope) = self.full_plan_changes(&old_items, &old_sets, old_root.as_deref()) {
            if !paths_changed {
                self.carry_views(carried, &old_key, &scope, false);
            }
        }
        // A set of files goes with the plan, not with the edit.
        self.end_match_state();
        // Fast re-plan: this plan ran on every edit so far.
        self.dirty_keys.clear();
        // The undo note stays through the plan the undo started, and goes with the next one.
        if matches!(self.undo_note_at, Some((_, true))) {
            self.drop_undo_note();
        }
        if let Some((_, shown)) = self.undo_note_at.as_mut() {
            *shown = true;
        }
        self.counts_status();
        // If every selected key is pruned, the active set may still have a document card.
        let active_set =
            (self.multi.sets && !self.multi.keys.is_empty()).then(|| self.selection.clone());
        self.prune_selection();
        if let (Selection::None, Some(active)) = (&self.selection, active_set) {
            self.selection = active;
        }
        // Keep the selection when its item or set still exists; else nothing.
        match &self.selection {
            Selection::Item(k) if self.item(k).is_none() => self.selection = Selection::None,
            Selection::Set(k) if sets::has_card(self, k) => {}
            Selection::Set(_) | Selection::SetId(_) => {
                let views = sets::views(self);
                if let Some(i) = bottom::landed_index(&views, &self.sets_root(), &self.selection) {
                    self.selection = SetTarget::view(&views[i]).selection();
                    let active = self.build_resolution(views, Some(i));
                    self.views.borrow_mut().active = Some(active);
                } else {
                    self.selection = Selection::None;
                }
            }
            _ => {}
        }
        self.check_card_item();
        if let Some(k) = self.expanded.clone() {
            if self.item(&k).is_none() {
                self.expanded = None;
                self.preview_close();
                if selected_expanded {
                    if let Some(set) = expanded_set.filter(|s| sets::has_card(self, s)) {
                        self.selection = Selection::Set(set);
                    }
                }
            } else {
                self.preview_after_plan();
            }
        }
        // Output paths depend on this plan's sub-types (DECISIONS P1): plan once more when they changed. Bounded.
        // `export_after_plan` survives the return: export starts when the final plan lands.
        // Note HE2: before the votes, so an export queued behind this plan starts on the plan after the clear.
        self.clear_deleted_lines();
        self.refresh_mesh_votes(true);
    }

    /// What to do first when this folder's opening plans have settled.
    pub fn next_step_text(&self) -> Option<String> {
        self.root.as_ref()?;
        let undecided = self.with_whole_view(|| self.undecided());
        if undecided > 0 {
            let who = code_text::counted(undecided, "texture needs", "textures need");
            return Some(format!("{who} a type: start with Undecided."));
        }
        let problems = self.with_whole_view(|| {
            self.has_problem_rows()
                .then(|| bottom::flagged(self).ready_rows)
        });
        if let Some(rows) = problems {
            let rows = code_text::counted(rows, "problem", "problems");
            return Some(format!("{rows} to look at: open Problems."));
        }
        if self.export_folder_ref().is_none() {
            return Some("Next: choose where to export (Export to ▾).".into());
        }
        let answer = self.header_answer();
        let tail = if answer.now {
            "writes them."
        } else {
            "shows what will be written."
        };
        Some(format!("Ready: {} {tail}", self.export_text(&answer)))
    }

    fn take_shown_next_step(&mut self) -> Option<String> {
        let shown = self.shown_next_step.take()?;
        self.status_note.take_if(|note| *note == shown);
        Some(shown)
    }

    /// The counts (the undecided count is shown amber in the Textures column header), after any notes.
    fn counts_status(&mut self) {
        self.status_line = self.status_line_counts();
        for n in [&self.status_note, &self.undo_note].into_iter().flatten() {
            self.status_line = format!("{n} {}", self.status_line);
        }
    }

    /// Fast re-plan (R2 §5): splice a partial plan of the `scope` sets into the last full plan's items and sets.
    /// It writes nothing to the project and runs none of the full plan's tail (`finish_plan`, mesh votes, checks,
    /// `last_inputs`); the full plan lands behind it and replaces everything. It keeps the sub-types before the chain
    /// (`keep_type_base`), since the partial can be the first plan after an edit.
    /// `new`: the keys of `view`'s items.
    fn apply_partial(
        &mut self,
        mut view: PlanView,
        scope: &BTreeSet<String>,
        new: &BTreeSet<String>,
    ) {
        self.keep_type_base();
        self.producers.retain(|set, _| !scope.contains(set));
        view.producers.retain(|set, _| scope.contains(set));
        let producers = self.project_producers(view.producers);
        self.producers.extend(producers);
        let in_scope = |i: &TextureItem| i.set_key.as_ref().is_some_and(|s| scope.contains(s));
        let expanded_in_scope = self
            .expanded
            .as_deref()
            .and_then(|k| self.item(k))
            .is_some_and(in_scope);
        // A failed file has no set: the partial's own item for its key replaces it.
        let mut items = view.items;
        items.extend(
            std::mem::take(&mut self.items)
                .into_iter()
                .filter(|i| !in_scope(i) && !new.contains(&i.key)),
        );
        // Stable, as `PlanView::build`'s sort.
        items.sort_by_cached_key(|i| i.key.to_lowercase());
        self.items = items;
        self.changed_count = self.items.iter().filter(|i| i.changed_on_disk).count();
        // `partial_landed` checked that the view holds exactly the scope's sets, each a set of the landed plan.
        for s in view.sets {
            if let Some(x) = self.sets.iter_mut().find(|x| x.key == s.key) {
                *x = s;
            }
        }
        // Note FL7: the views cache moves to the new key with only the scope sets' views built again (the frame after
        // a partial must not rebuild 10k views); the export blocks and asks stay as of the last full plan.
        let old_key = self.view_key();
        let carried = std::mem::take(&mut *self.views.borrow_mut());
        self.invalidate_views();
        self.carry_views(carried, &old_key, scope, true);
        self.refresh_game_paths();
        self.request_dds_thumbs();
        self.counts_status();
        // Note FL: the full plan still runs behind the partial.
        if self.planning.is_some() {
            self.status_line.push_str(" · planning…");
        }
        self.prune_selection();
        self.check_card_item();
        if self
            .expanded
            .as_deref()
            .is_some_and(|k| self.item(k).is_none())
        {
            self.close_picture();
        }
        if expanded_in_scope {
            self.preview_after_plan();
        }
    }

    fn project_producers(
        &self,
        mut producers: BTreeMap<String, Vec<items::Producer>>,
    ) -> BTreeMap<String, Vec<items::Producer>> {
        let roots = sets::output_roots(self);
        for p in producers.values_mut().flatten() {
            p.project(self, &roots);
        }
        producers
    }

    fn clear_dds_thumbs(&mut self) {
        std::mem::take(&mut self.dds_thumbs_cancel).cancel();
        self.dds_thumbs.clear();
        self.dds_thumbs_asked.clear();
        self.dds_thumbs_failed.clear();
    }

    /// Note FI1: a DDS tile with no image takes the cached one when its stamp matches; the rest are decoded on one
    /// worker (none asked twice while out). In export mode nobody sees them.
    fn request_dds_thumbs(&mut self) {
        if self.export_mode.is_some() {
            return;
        }
        let mut ask = vec![];
        for item in self.items.iter_mut() {
            let Some(stamp) = item
                .stamp
                .filter(|_| item.kind == ItemKind::Dds && item.thumb.is_none())
            else {
                continue;
            };
            match self.dds_thumbs.get(&item.input) {
                Some((s, t)) if *s == stamp => item.thumb = Some(t.clone()),
                _ if self.dds_thumbs_asked.get(&item.input) == Some(&stamp)
                    || self.dds_thumbs_failed.get(&item.input) == Some(&stamp) => {}
                _ => ask.push((item.input.clone(), stamp)),
            }
        }
        if ask.is_empty() {
            return;
        }
        #[cfg(feature = "test-hooks")]
        {
            self.dds_thumb_requests += ask.len();
        }
        self.dds_thumbs_asked.extend(ask.iter().cloned());
        spawn_dds_thumbs(self.tx.clone(), ask, self.dds_thumbs_cancel.clone());
    }

    /// Note FI1: a DDS tile image landed. True when an item took it. An
    /// error keeps only the refused stamp (not read again until the file changes): the tile stays grey and the
    /// preview gives the reason.
    fn dds_thumb_landed(
        &mut self,
        cancel: &CancelToken,
        path: PathBuf,
        stamp: SourceStamp,
        thumb: Result<Arc<Thumbnail>, String>,
    ) -> bool {
        // A reply queued before Reload can match the new request's path and stamp.
        if cancel.is_cancelled() {
            return false;
        }
        if self.dds_thumbs_asked.get(&path) == Some(&stamp) {
            self.dds_thumbs_asked.remove(&path);
        }
        let Ok(thumb) = thumb else {
            self.dds_thumbs_failed.insert(path, stamp);
            return false;
        };
        let Some(root) = &self.root else {
            return false;
        };
        let Some(item) = self
            .indexed_item(&items::key_of(root, &path))
            .map(|(n, _)| n)
            .and_then(|n| self.items.get_mut(n))
            .filter(|i| i.kind == ItemKind::Dds && i.input == path && i.stamp == Some(stamp))
        else {
            return false;
        };
        item.thumb = Some(thumb.clone());
        self.dds_thumbs.insert(path, (stamp, thumb));
        true
    }

    /// Note FI1: DDS tile images are still being decoded (the window keeps polling).
    pub fn dds_thumbs_pending(&self) -> bool {
        !self.dds_thumbs_asked.is_empty()
    }

    /// The tail of `apply_plan`, once the scan-database evidence of this plan is in.
    fn finish_plan(&mut self) {
        let now = EngineInputs::of(self);
        if self.last_inputs.as_ref() != Some(&now) && self.auto_replans < 2 {
            self.auto_replans += 1;
            self.replan();
            return;
        }
        self.auto_replans = 0;
        // Only a selection that updates shared JSON needs the window's decisions on the other sets.
        if !self.has_run_settings()
            || !self.keep_shared_json()
                && self
                    .export_mode
                    .as_ref()
                    .is_some_and(|m| !m.settings.files.is_empty())
        {
            // Task 9 (Z11): the final pass; a cleanup re-plans once.
            if self.settle_types() {
                return;
            }
            if self.run_follow_ups() {
                return;
            }
            // Note FC1: the settled plan's own decisions go into the project; its re-plan finds nothing new to record. A
            // queued export waits for that plan (the flags below are taken then). Fuzz-8: the switch on open writes
            // first; its re-plan records and joins its step (FI3).
            if self.switch_fuzz_sets() || self.record_auto_decisions() {
                return;
            }
            self.finish_fuzz_switch();
        }
        // E8: the settled plan says which type choices made a set; the post-open next step below still wins the note.
        self.note_new_sets();
        if std::mem::take(&mut self.next_step_pending) {
            self.status_note = self.next_step_text();
            self.shown_next_step.clone_from(&self.status_note);
            self.counts_status();
        }
        // E3: this is the plan that really settles (every re-plan above returned early).
        self.deliver_queued();
    }

    /// Audit 08f-1: an export queued behind a plan never starts over an open question (its answer could open
    /// another folder mid-export); the user clicks Export again after answering.
    fn queued_export_dropped(&mut self) {
        let note = "Export not started: answer the open dialog, then click Export again";
        self.status_line = note.into();
        self.messages.notify(messages::Severity::Warning, note);
    }

    pub fn wait_idle(&mut self, timeout: Duration) -> bool {
        let end = Instant::now() + timeout;
        loop {
            self.poll();
            if !self.busy() {
                return true;
            }
            if Instant::now() > end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// True while a scan-database read is in flight (tests).
    #[cfg(feature = "test-hooks")]
    pub fn votes_pending(&self) -> bool {
        self.votes_pending.is_some()
    }

    /// Tests (Fuzz-8): the switch row's text and hover lines.
    #[cfg(feature = "test-hooks")]
    pub fn fuzz_note_for_test(&self) -> Option<(String, Vec<String>)> {
        self.fuzz_note
            .as_ref()
            .map(|n| (n.text.clone(), n.lines.clone()))
    }

    /// The plan generation, bumped once per `replan`.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn items_rev(&self) -> u64 {
        self.items_rev
    }

    pub(crate) fn set_content_revisions(&self) -> (u64, u64) {
        (self.item_content_rev, self.doc_rev())
    }

    /// Tests: bumped whenever `last_inputs` changes, and per landed full plan (the checks' count).
    #[cfg(feature = "test-hooks")]
    pub fn plan_marks(&self) -> (u64, u64) {
        (self.inputs_rev, self.check_state.plans_applied)
    }

    /// Tests (Note HG): whether the last plan was made from the inputs the model would send now.
    #[cfg(feature = "test-hooks")]
    pub fn inputs_settled(&self) -> bool {
        self.last_inputs.as_ref() == Some(&EngineInputs::of(self))
    }

    /// Note FI15: every item's output game path (a skipped DDS included), from its `textures/` component on, with
    /// `/`, lowercased by the engine's output-key fold (equal to the ASCII fold for ASCII paths), sorted and
    /// deduplicated; paths with no `textures/` component are left out. The `u64` changes only when the list does,
    /// so the Meshes view can key a cache on it.
    pub fn output_game_paths(&self) -> (u64, &[String]) {
        (self.game_paths.0, &self.game_paths.1)
    }

    /// Rebuilt once per landed plan. `job_key` is the engine's output key: root-relative, `/`, lowercased.
    // shortcut: the engine key folds Unicode, so a non-ASCII folder name may not match the NIF side's ASCII fold;
    // carry an ASCII-folded game path on TextureItem if a non-ASCII path is ever reported.
    fn refresh_game_paths(&mut self) {
        let mut paths: Vec<String> = self
            .items
            .iter()
            .filter(|i| !i.job_key.is_empty())
            .filter_map(|i| {
                // Note HQ1: under the export folder, so a root at or inside `textures` keeps that folder.
                let k = &self.export_key(&i.job_key);
                let at = if k.starts_with("textures/") {
                    0
                } else {
                    k.find("/textures/")? + 1
                };
                Some(k[at..].to_string())
            })
            .collect();
        paths.sort();
        paths.dedup();
        if paths != self.game_paths.1 {
            self.game_paths = (self.game_paths.0 + 1, paths);
        }
    }

    /// Call after writing `items` or `sets` in place (tests); a plan does it itself.
    pub fn invalidate_views(&mut self) {
        self.items_rev += 1;
        self.item_content_rev = self.items_rev;
        self.item_index = self
            .items
            .iter()
            .enumerate()
            .map(|(n, i)| (i.key.clone(), n))
            .rev()
            .collect();
    }

    /// Note FL7: after `invalidate_views`, keep the views cache that was built for `old_key` under the new key, with
    /// the views of the `scope` sets built again (`sets::splice_views`); `blocks` keeps the export blocks and asks too.
    /// Nothing is kept when the cache was built for another key, or when the key moved outside `items` (target,
    /// roots, sets document, engine inputs, scan): the next frame builds everything.
    fn carry_views(
        &mut self,
        carried: ViewCache,
        old_key: &ViewKey,
        scope: &BTreeSet<String>,
        blocks: bool,
    ) {
        let key = self.view_key();
        let same = ViewKey {
            items: key.items,
            ..old_key.clone()
        } == key;
        if !same || carried.key.as_ref() != Some(old_key) {
            return;
        }
        // Release the cache's other owners before moving the unchanged cards into the new plan.
        drop(carried.active);
        drop(carried.scope_label);
        let views = carried.views.map(|v| {
            let mut v = Arc::unwrap_or_clone(v);
            if !scope.is_empty() {
                sets::splice_views(self, &mut v, scope);
            }
            Arc::new(v)
        });
        let (blocks, asks) = if blocks {
            (carried.blocks, carried.asks)
        } else {
            (None, None)
        };
        *self.views.borrow_mut() = ViewCache {
            key: Some(key),
            views,
            // Only a tile or check refresh leaves the item indices and decisions intact.
            undecided: carried
                .undecided
                .filter(|_| self.item_content_rev != self.items_rev),
            blocks,
            asks,
            ..Default::default()
        };
    }

    /// `invalidate_views` for a change that leaves the items and sets as they are (check results or tile images):
    /// Problems builds again, the set views and the export blocks and asks are kept.
    pub(crate) fn rows_changed(&mut self) {
        let old_key = self.view_key();
        let carried = std::mem::take(&mut *self.views.borrow_mut());
        self.items_rev += 1;
        self.carry_views(carried, &old_key, &BTreeSet::new(), true);
    }

    /// Final fix I2: the sets whose views a landed full plan changed (a member's `sets::view_reads`, or the set's own
    /// plan), or `None` when something the splice assumes moved: an item's key or set, the set keys, the sets root.
    fn full_plan_changes(
        &self,
        old_items: &[TextureItem],
        old_sets: &[SetItem],
        old_root: Option<&std::path::Path>,
    ) -> Option<BTreeSet<String>> {
        if old_root != self.sets_root.as_deref()
            || old_items.len() != self.items.len()
            || old_sets.len() != self.sets.len()
        {
            return None;
        }
        let mut changed = BTreeSet::new();
        // Note HG: a record fill and a `slotN` link read other sets' output paths; `view_reads` holds the job key and
        // output, so a moved output is a change of its set (final wave Group 8, ledger 37 and 52).
        // Both lists are sorted the same way (`PlanView::build`), so a pairwise compare finds any key change.
        for (a, b) in old_items.iter().zip(&self.items) {
            if a.key != b.key || a.set_key != b.set_key {
                return None;
            }
            if sets::view_reads(a) != sets::view_reads(b) {
                changed.extend(b.set_key.clone());
            }
        }
        let old: std::collections::HashMap<&str, &SetItem> =
            old_sets.iter().map(|s| (s.key.as_str(), s)).collect();
        for s in &self.sets {
            match old.get(s.key.as_str()) {
                None => return None,
                Some(o) if *o != s => {
                    changed.insert(s.key.clone());
                }
                Some(_) => {}
            }
        }
        Some(changed)
    }

    /// Replace the mesh evidence the plan request carries (the votes, the mesh alpha, the clamp evidence and the two
    /// grass sets); true when any of it changed, which bumps `mesh_rev` (ruling 3b-F24: the From another set rows'
    /// cache key).
    fn put_mesh_evidence(
        &mut self,
        votes: std::collections::BTreeMap<String, Vec<engine::shader::Shader>>,
        alpha: std::collections::BTreeMap<String, Vec<engine::shader::MeshAlpha>>,
        edge: std::collections::BTreeMap<String, engine::edge_evidence::EdgeEvidence>,
        gras: std::collections::BTreeSet<String>,
        gras_all: std::collections::BTreeSet<String>,
    ) -> bool {
        let changed = votes != self.mesh_votes
            || alpha != self.mesh_alpha
            || edge != self.edge_evidence
            || gras != self.gras_diffuses
            || gras_all != self.gras_all_diffuses;
        (self.mesh_votes, self.mesh_alpha) = (votes, alpha);
        self.edge_evidence = edge;
        (self.gras_diffuses, self.gras_all_diffuses) = (gras, gras_all);
        if changed {
            self.mesh_rev += 1;
        }
        changed
    }

    /// Tests: replace the mesh votes as a scan-database read does (`put_mesh_evidence`), the rest kept.
    #[cfg(feature = "test-hooks")]
    pub fn put_mesh_votes(
        &mut self,
        votes: std::collections::BTreeMap<String, Vec<engine::shader::Shader>>,
    ) -> bool {
        let (alpha, edge, gras, all) = (
            self.mesh_alpha.clone(),
            self.edge_evidence.clone(),
            self.gras_diffuses.clone(),
            self.gras_all_diffuses.clone(),
        );
        self.put_mesh_evidence(votes, alpha, edge, gras, all)
    }

    /// Replace the Tree_Anim scan evidence; the JSON editor's cache sees it (DECISIONS AG109).
    pub fn set_tree_anim(&mut self, t: std::collections::BTreeMap<String, bool>) {
        if self.mesh_tree_anim != t {
            self.mesh_tree_anim = t;
            self.evidence_rev += 1;
        }
    }

    /// Replace the scan's known paths; the JSON editor's cache sees it (DECISIONS AG109).
    pub fn set_known(&mut self, k: known_paths::KnownPaths) {
        if *self.known != k {
            self.known = Arc::new(k);
            self.evidence_rev += 1;
            self.known_rev += 1;
        }
    }

    /// What the PGPatcher JSON editor's text and issues are built from (DECISIONS AG109): the set-view key, the
    /// mesh evidence the auto flags read, the export blocker list's drops, and the file name.
    pub(crate) fn json_key(&self) -> (ViewKey, u64, u64, String) {
        (
            self.view_key(),
            self.evidence_rev,
            self.blocks_rev.get(),
            crate::model::pbr_export::json_name(self),
        )
    }

    /// `view_key() == *k`, compared field by field in place: no clone and, once `output_root` is remembered, no path
    /// built. A frame's cached views and problems ask this on every hit. `ViewKey` is destructured with no `..`, so a
    /// field added to it does not compile until it is compared here.
    pub(crate) fn view_key_matches(&self, k: &ViewKey) -> bool {
        let ViewKey {
            items,
            inputs,
            doc,
            root,
            export_root,
            also_folders,
            target,
            scan_db,
            scan,
            known_rev,
            target_mod_rev,
            scope,
        } = k;
        *items == self.items_rev
            && *inputs == self.inputs_rev
            && *doc
                == self
                    .sets_doc
                    .as_ref()
                    .map_or(0, crate::sets_doc::SetsDoc::rev)
            && *root == self.root
            && *target == self.mode_key()
            && *scan_db == self.scan_db
            && *scan == self.scan_stamp
            && *known_rev == self.known_rev
            && *target_mod_rev == self.target_mod_rev
            && *scope == self.view_scope_rev()
            && {
                let memo = self.output_memo();
                memo.path == *export_root && memo.also == *also_folders
            }
    }

    /// The remembered output folders, worked out again once an input of theirs moved.
    fn output_memo(&self) -> std::cell::Ref<'_, OutputMemo> {
        let memo = &self.output_root_memo;
        if !memo.borrow().as_ref().is_some_and(|o| o.current(self)) {
            let new = OutputMemo::new(self);
            *memo.borrow_mut() = Some(new);
        }
        std::cell::Ref::map(memo.borrow(), |o| o.as_ref().expect("filled above"))
    }

    /// Everything `sets::views` and `pbr_export::export_blocks` read (DECISIONS Note Y7).
    pub(crate) fn view_key(&self) -> ViewKey {
        ViewKey {
            items: self.items_rev,
            inputs: self.inputs_rev,
            doc: self
                .sets_doc
                .as_ref()
                .map_or(0, crate::sets_doc::SetsDoc::rev),
            root: self.root.clone(),
            // Note CN: the PBR folder while a tick is on, so the JSON paths follow a tick at once.
            export_root: self.output_root(),
            also_folders: self.output_memo().also.clone(),
            target: self.mode_key(),
            scan_db: self.scan_db.clone(),
            scan: self.scan_stamp,
            known_rev: self.known_rev,
            target_mod_rev: self.target_mod_rev,
            // E3: the whole-project header answer reads with the scope off, in caches of its own.
            scope: self.view_scope_rev(),
        }
    }

    pub fn item(&self, key: &str) -> Option<&TextureItem> {
        self.indexed_item(key).map(|(_, item)| item)
    }

    /// The position in the Files list also gives cards its display order.
    pub(crate) fn indexed_item(&self, key: &str) -> Option<(usize, &TextureItem)> {
        #[cfg(feature = "test-hooks")]
        hot(Hot::ItemLookups);
        let &i = self.item_index.get(key)?;
        let item = self.items.get(i)?;
        (item.key == key).then_some((i, item))
    }

    /// How many textures changed on disk since the plan read them (the Textures column's Reload row).
    pub fn changed_on_disk_count(&self) -> usize {
        self.changed_count
    }

    pub fn undecided(&self) -> usize {
        self.undecided_summary().indices.len()
    }

    /// End the multi-selection; the revision keeps counting up.
    fn reset_multi(&mut self) {
        self.multi = bulk::MultiSelection {
            selection_rev: self.multi.selection_rev + 1,
            ..Default::default()
        };
    }

    /// `panel_forced` rule 1: a selection that differs from the one the latch was started for (through a set, through
    /// nothing, another item, or the same item again) starts a new, empty latch for the selected item. Runs every frame
    /// from `ui::draw_with_scan` and at the start of `settings_panel::draw`; a compare of two enums, and a clone only
    /// when the selection moved.
    pub fn observe_panel_selection(&mut self) {
        if self.panel_forced.seen != self.selection {
            self.panel_forced = ForcedOpen {
                seen: self.selection.clone(),
                item: match &self.selection {
                    Selection::Item(k) => k.clone(),
                    _ => String::new(),
                },
                ..ForcedOpen::default()
            };
        }
    }

    /// Select one texture; any multi-selection ends (F3a D1).
    pub fn select_item(&mut self, key: &str) {
        let next = Selection::Item(key.to_string());
        // `panel_forced` rule 1: coming from anything else (a set, nothing, another item) is a new selection, even when
        // no frame was drawn in between and the latch still holds this key. A click on the selected item is not.
        if self.selection != next {
            self.panel_forced = ForcedOpen::default();
        }
        self.selection = next;
        self.card_item = None;
        self.reset_multi();
        self.bulk = Default::default();
        // Note FB7: also a click on the texture already selected brings it to the front of the centre.
        self.centre_tab = CentreTab::Selection;
        // Review E10: a Go to set the set editor has not drawn yet ends here, so it never fires later.
        self.nav.reveal_slot = None;
        self.nav.reveal_field = None;
    }

    /// Go to on a Problems row (after `select_item(key)`): ask the centre to focus `field`, and force its group open
    /// (`panel_forced` rule 3). Preview goes off: the settings beside a picture don't hold every field (Note RA9). The latch's `seen` is set whenever it is rewritten, or `observe_panel_selection` would
    /// take the write for a new selection and reset it.
    pub fn go_to_field(&mut self, key: &str, field: &'static str, pass: u64) {
        // Note NF4: a weighting row stands for both; the texture's format says which one the panel shows.
        let field = match self.item(key).and_then(|i| i.job.as_ref()) {
            Some(j) if fields::is_weighting(field) => fields::weighting_row(&j.profile),
            _ => field,
        };
        self.set_preview_on(false);
        self.nav.reveal_field = Some(nav::RevealField {
            item: key.to_string(),
            field,
            pass,
        });
        // A first-screen field opens nothing.
        let Some(g) = panel_groups::panel_group(field) else {
            return;
        };
        if self.panel_forced.item == key {
            self.panel_forced.groups.insert(g);
        } else {
            self.panel_forced = ForcedOpen {
                seen: self.selection.clone(),
                item: key.to_string(),
                filled: false,
                groups: BTreeSet::from([g]),
            };
        }
    }

    /// Select one set; any multi-selection ends (F3a D1).
    pub fn select_set(&mut self, key: &str) {
        self.go_to_set(key, None);
    }

    pub fn go_to_set(&mut self, key: &str, slot: Option<nav::SlotTarget>) {
        self.go_to_target(SetTarget::Key(key.into()), slot);
    }

    pub fn select_target(&mut self, target: SetTarget) {
        self.go_to_target(target, None);
    }

    pub fn go_to_target(&mut self, target: SetTarget, slot: Option<nav::SlotTarget>) {
        if self.expanded.is_some() {
            self.close_picture();
        }
        self.nav.reveal_field = None;
        self.nav.reveal_slot = slot.map(|slot| nav::RevealSlot {
            set: target.clone(),
            target: slot,
        });
        self.selection = target.selection();
        self.card_item = None;
        self.reset_multi();
        self.bulk = Default::default();
        self.centre_tab = CentreTab::Selection;
        self.reveal_centre = true;
    }

    /// Note RA3: a click on the picture of `item` on the card of `target`, which shows on its mesh: that set stays or
    /// becomes the selection, and the settings window opens with the texture's own settings.
    pub fn pick_card_picture(&mut self, target: SetTarget, item: &str) {
        self.go_to_target(target, None);
        self.card_item = Some(item.to_string());
        if !self.settings.set_settings_open {
            self.settings.set_settings_open = true;
            self.save_settings();
        }
    }

    /// Drops `card_item` when the selected set's card has that picture no more, or the plan has no such texture.
    pub(crate) fn check_card_item(&mut self) {
        let Some(k) = &self.card_item else { return };
        let active = self.resolved_selection();
        if self.item(k).is_none() || !active.view().is_some_and(|v| sets::card_shows(v, k)) {
            self.card_item = None;
        }
    }

    /// The Preview button's state (Note RA7), saved when it changes. The picture follows at `follow_preview`.
    pub fn set_preview_on(&mut self, on: bool) {
        if self.settings.set_view_3d != on {
            self.settings.set_view_3d = on;
            self.save_settings();
        }
    }

    /// A press of the Preview button, and its command, decided now and run when it may act (Note RA12): a picture over
    /// several selected entries only closes, whatever a plan does to that selection meanwhile; else Preview turns on or
    /// off.
    pub fn preview_toggle(&self) -> impl FnOnce(&mut AppModel) + use<> {
        let look = self.expanded.clone().filter(|_| self.in_bulk());
        let on = self.settings.set_view_3d || self.expanded.is_some();
        move |m| match look {
            Some(k) if m.expanded.as_ref() == Some(&k) => m.close_picture(),
            Some(_) => {}
            None => {
                m.set_preview_on(!on);
                if on {
                    m.close_picture();
                }
            }
        }
    }

    /// The user opens the picture of `key`: it is selected and Preview goes on. Two or more selected entries stay
    /// selected instead and Preview stays as it is: a look, for `collapse` to come back from (Note RH5). A key can wait a
    /// frame (Note FC8), so a texture that is in the plan no more changes nothing.
    pub fn expand(&mut self, key: &str) {
        if self.item(key).is_none() {
            return;
        }
        if self.in_bulk() {
            self.centre_tab = CentreTab::Selection;
        } else {
            self.select_item(key);
            self.set_preview_on(true);
        }
        // An open picture keeps its mip, zoom, face and encode.
        if self.expanded.as_deref() != Some(key) {
            self.open_picture(key.to_string());
        }
    }

    /// The user turns Preview off; a look over several selected entries only ends (Note RH5).
    pub fn collapse(&mut self) {
        if !self.in_bulk() {
            self.set_preview_on(false);
        }
        self.close_picture();
    }

    fn open_picture(&mut self, key: String) {
        self.view.mip = 0;
        // Before `preview_open`: the reads it starts look the texture up there.
        self.expanded = Some(key.clone());
        self.preview_open(&key);
    }

    /// Closes the picture; Preview stays as it is.
    pub(crate) fn close_picture(&mut self) {
        self.expanded = None;
        self.preview_close();
    }

    /// Note RA7: the picture is the selected texture's while Preview is on, else none. Over several selected entries a
    /// picture is a look the user asked for, and stays; a click on its tile, which ends that selection, leaves it until
    /// no second click can follow. Runs three times a frame: it allocates only when the picture changes.
    pub fn follow_preview(&mut self) {
        let want = match &self.selection {
            Selection::Item(k) if self.settings.set_view_3d && self.root.is_some() => {
                Some(k.as_str())
            }
            _ => None,
        };
        if want == self.expanded.as_deref()
            || self.in_bulk()
            || want.is_none() && self.click_holds_the_picture()
        {
            return;
        }
        match want.filter(|k| self.item(k).is_some()).map(str::to_string) {
            Some(k) => self.open_picture(k),
            None if self.expanded.is_some() => self.close_picture(),
            None => {}
        }
    }

    fn snapshot_of(
        p: Option<&ProjectDoc>,
        s: Option<&crate::sets_doc::SetsDoc>,
    ) -> history::Snapshot {
        history::Snapshot {
            sdc_toml: p.map(ProjectDoc::text).unwrap_or_default(),
            project: s.map(crate::sets_doc::SetsDoc::text).unwrap_or_default(),
            skipped: p.map(ProjectDoc::skip_paths).unwrap_or_default(),
        }
    }

    /// Each six-file cube item's key with the `[files]` keys of its other five faces, from the plan's cube sources. In a
    /// batch, the list it read at its start: no write changes the landed plan.
    fn cube_face_keys(&self) -> CubeFaces {
        if let Some(once) = &self.batch_once {
            return once.cubes.clone();
        }
        let Some(root) = self.root.as_deref() else {
            return vec![];
        };
        #[cfg(feature = "test-hooks")]
        self.cube_scans.set(self.cube_scans.get() + 1);
        self.items
            .iter()
            .filter_map(|i| {
                let c = i.job.as_ref()?.cube.as_ref()?;
                (c.sources.len() == 6).then(|| {
                    let others = c.sources.iter().map(|s| items::key_of(root, &s.path));
                    (i.key.clone(), others.filter(|k| *k != i.key).collect())
                })
            })
            .collect()
    }

    /// Tests (Note PB5): how many times this model has scanned its items for six-file cubes.
    #[cfg(feature = "test-hooks")]
    pub fn cube_scans(&self) -> usize {
        self.cube_scans.get()
    }

    /// Every edit goes through here (spec §7.2): run `f` on both documents, record one undo step when anything
    /// changed, and plan again when `replan` (DECISIONS P7: JSON-only edits do not). A read-only document ignores
    /// its own edits (its text does not change, so it adds nothing to the step); the other document is unaffected
    /// (DECISIONS P8). While the engine can't use `sdc.toml` neither takes an edit (Note PV): nothing could be planned or
    /// saved with it. Only the crash restore still runs.
    pub fn edit_docs(
        &mut self,
        label: &str,
        merge: Option<String>,
        replan: bool,
        f: impl FnOnce(&mut ProjectDoc, &mut crate::sets_doc::SetsDoc),
    ) {
        // A batch copies the faces' changes once, at its end (`end_writes`).
        if self.batch {
            return self.record_doc_edit(label, merge, replan, f);
        }
        // DT31: a six-file cube's faces must resolve alike (CUBE-FACES), so whatever an edit does to the item's own
        // entry (its +X face) is repeated on the other five face entries, inside the same step.
        let cubes = self.cube_face_keys();
        self.record_doc_edit(label, merge, replan, move |p, s| {
            let before: Vec<_> = cubes.iter().map(|(k, _)| p.applied_fields(k)).collect();
            f(p, s);
            for ((k, others), b) in cubes.iter().zip(&before) {
                p.copy_entry_changes(k, b, others);
            }
        });
    }

    fn record_doc_edit(
        &mut self,
        label: &str,
        merge: Option<String>,
        replan: bool,
        f: impl FnOnce(&mut ProjectDoc, &mut crate::sets_doc::SetsDoc),
    ) {
        if self.project.is_none() || self.sets_doc.is_none() {
            return;
        }
        if self.toml_unusable() && self.automatic_step != Some(AutomaticStep::Recovery) {
            return;
        }
        // A batch records one step around all its writes (`batch_edit`): no snapshot per write, and the shared-alpha
        // follow-on runs once at its end (Note JS7, Task 8b).
        if self.batch {
            let (Some(p), Some(s)) = (self.project.as_mut(), self.sets_doc.as_mut()) else {
                return;
            };
            return f(p, s);
        }
        // Note JS7 (N-33, N-37): a user's step that plans again runs the shared-alpha follow-on; its starting point is
        // read before the step. An automatic step (the recorder, the fuzz switch) and a step that does not plan (JSON
        // hash records, set groups, the crash restore) do not.
        let user = self.automatic_step.is_none();
        // N8-o: the `[files]` keys are walked at most once per document state: `pre` indexes the project document
        // before the edit (for the starting point and the list reader), `post` after it (for the unlisting and the
        // follow-on). Neither is built when no reader needs it.
        let listed = user
            && self
                .sets_doc
                .as_ref()
                .is_some_and(|s| !s.auto_data().is_empty());
        let follows = user && replan && self.target == engine::config::Target::Cs;
        let pre = (listed || follows)
            .then(|| self.project.as_ref().map(shared_alpha::Tables::of))
            .flatten();
        let start = pre
            .as_ref()
            .filter(|_| follows)
            .and_then(|t| shared_alpha::before(self, t));
        // A document edit without a plan can still change the preview's group filter or linked lenders.
        let write_only = (!replan && self.review.is_some()).then(|| self.write_only());
        let (Some(p), Some(s)) = (self.project.as_mut(), self.sets_doc.as_mut()) else {
            return;
        };
        let before = Self::snapshot_of(Some(p), Some(s));
        let previous_type_alpha = p.type_alpha_edit;
        let dirty = (p.is_dirty(), s.is_dirty());
        // Note JS7 (N8-c, N-34): a user's `data` on a listed key leaves the list in the user's step.
        let held = pre
            .as_ref()
            .filter(|_| listed)
            .map(|t| shared_alpha::listed_without_data(t, s));
        p.freeze(true);
        f(p, s);
        let mut post = None;
        if let Some(h) = &held {
            let t = post.insert(shared_alpha::Tables::of(p));
            shared_alpha::unlist_user_data(h, &Default::default(), t, s);
        }
        // N8-d: the content, not the revision: a write of the value already held changes nothing to follow.
        let changed = start.is_some() && Self::snapshot_of(Some(p), Some(s)) != before;
        // Note JS7 (N-10, N-33): after a user's step that changed either document, the follow-on joins it.
        if let Some(b) = start.as_ref().filter(|_| changed) {
            let t = post.unwrap_or_else(|| shared_alpha::Tables::of(p));
            self.follow_shared(b, &t);
        }
        if let Some(p) = self.project.as_mut() {
            p.freeze(false);
        }
        if let Some(files_edit) = self.record_step(label, merge, before, dirty, previous_type_alpha)
        {
            // Note SG: an XPMF profile or a slot path asks for no plan, but can change who reads a normal.
            let replan = replan
                || self
                    .last_inputs
                    .as_ref()
                    .is_some_and(|l| l.blue_read_normals != txst_map::blue_read_normals(self));
            if replan {
                self.replan_after_edit(files_edit);
            } else if let Some(before) = write_only {
                if self.export_scope.is_some() {
                    self.expand_scope_hosts();
                } else if self.write_only() != before {
                    self.invalidate_currency();
                }
            }
        }
    }

    fn record_step(
        &mut self,
        label: &str,
        merge: Option<String>,
        before: history::Snapshot,
        dirty: (bool, bool),
        previous_type_alpha: Option<u64>,
    ) -> Option<bool> {
        let after = Self::snapshot_of(self.project.as_ref(), self.sets_doc.as_ref());
        let changed = before != after;
        if !changed {
            // An equal write is no edit: `touch` marked the document dirty, so undo that (trace #28).
            if let Some(p) = self.project.as_mut() {
                p.set_dirty(dirty.0);
            }
            if let Some(s) = self.sets_doc.as_mut() {
                s.set_dirty(dirty.1);
            }
        }
        if !changed {
            return None;
        }
        // The opening fuzz switch writes a subtype automatically. Replaying it is a user's write.
        let type_alpha = self.project.as_ref().and_then(|p| p.type_alpha_edit)
            != previous_type_alpha
            || (self.automatic_step == Some(AutomaticStep::FuzzSwitch)
                && before.sdc_toml != after.sdc_toml);
        self.drop_undo_note();
        let files_edit = before.project == after.project;
        let follow = self.follows_of(merge.as_deref());
        self.history.push(history::Command {
            label: label.into(),
            before,
            after,
            merge,
            created_file: None,
            type_alpha,
            normal_prunes: Default::default(),
            follow,
            auto_fixed: Vec::new(),
            set_moves: Vec::new(),
            set_left: Vec::new(),
            released_normals: Vec::new(),
            id: 0,
        });
        self.auto_replans = 0;
        self.doc_edits += 1;
        Some(files_edit)
    }

    /// Review E2: mark the row named `row` as intended (`on`) or take its mark off, as one undo step named for the
    /// row. No plan: a mark changes no output.
    pub fn mark_intended(&mut self, key: crate::sets_doc::IntendedKey, on: bool, row: &str) {
        if self.mark_off_reason().is_some() {
            return;
        }
        let label = if on {
            format!("Mark as intended: {row}")
        } else {
            format!("Undo mark: {row}")
        };
        self.edit_docs(&label, None, false, |_, s| s.set_intended(&key, on));
    }

    /// Note NS6: mark every row of `rows` that is not marked yet, as one undo step. A key already marked is not written
    /// again.
    pub fn mark_intended_many(&mut self, rows: &[crate::sets_doc::IntendedKey]) {
        if self.mark_off_reason().is_some() {
            return;
        }
        let Some(doc) = self.sets_doc.as_ref() else {
            return;
        };
        let todo: Vec<_> = rows
            .iter()
            .filter(|k| !doc.is_intended(k))
            .cloned()
            .collect();
        if todo.is_empty() {
            return;
        }
        let label = format!("Mark {} rows as intended", todo.len());
        self.edit_docs(&label, None, false, move |_, s| {
            s.set_intended_many(&todo);
        });
    }

    /// Review E2: why **Mark as intended** and **Undo mark** are off, when they are.
    pub fn mark_off_reason(&self) -> Option<String> {
        let Some(doc) = self.sets_doc.as_ref() else {
            return Some("Open a project folder first".into());
        };
        self.sets_read_only_reason().or_else(|| {
            (!doc.intended_editable()).then(|| {
                if doc.project_is_table() {
                    "sdc-project.toml's intended entry isn't a list: fix or delete it in the file first"
                } else {
                    "sdc-project.toml's project entry isn't a table: fix or delete it in the file first"
                }
                .into()
            })
        })
    }

    /// A weighting row's (`field`) pick on texture `item_key`, whole and in its own step: where the profile on screen does
    /// not prove what is inherited, both fields are written, so nothing has to complete the pick later (Note PB6).
    /// `changed`: the same step wrote another of the texture's settings, which the profile does not show yet.
    pub(super) fn pick_weighting(
        &mut self,
        item_key: &str,
        field: &str,
        value: &serde_json::Value,
        changed: bool,
    ) {
        let row = fields::weighting_row_id(field);
        let w = value.as_str().unwrap_or("").to_string();
        if !fields::weighting_options(row).iter().any(|o| o.0 == w) {
            return;
        }
        let Some(job) = self.item(item_key).and_then(|i| i.job.as_ref()) else {
            return;
        };
        let profile = job.profile.clone();
        // Data alpha switches an inherited Perceptual off in the resolved profile only; it returns when the alpha stops
        // being data. `perceptual = false` must then be written, so the pick sees the inherited value (Note PB6).
        let held = !profile.encoder.perceptual
            && profile.alpha.policy == engine::config::AlphaPolicy::Data
            && job
                .provenance
                .get("encoder.perceptual")
                .is_some_and(|p| !matches!(p, engine::policy::Provenance::Builtin));
        let current = !(changed || self.full_plan_pending() || self.plan_failed);
        if let Some(why) = self.row_off(item_key, row) {
            return self.refuse(item_key, row, &why);
        }
        let tables = self.row_tables(item_key);
        let label = format!("Change {}", bulk::field_label(row));
        self.edit(&label, move |p| {
            let own_p = tables.value(p, "encoder.perceptual");
            let own_w = tables.value(p, row);
            // The weighting the texture already has, with no Perceptual over it: an equal pick is no edit.
            if current
                && !profile.encoder.perceptual
                && own_w == Some(json!(w))
                && (!held || own_p == Some(json!(false)))
            {
                return;
            }
            let hides = own_p == Some(json!(true)) || own_w.as_ref().is_some_and(|v| v != "linear");
            let mut inherited = profile.clone();
            inherited.encoder.perceptual |= held;
            let shown = (current && !hides).then_some(&inherited);
            let writes = fields::weighting_writes(row, &w, shown, own_p.as_ref(), own_w.as_ref());
            match writes.0 {
                Some(v) => tables.set_beside(p, "encoder.perceptual", &v),
                None => tables.clear(p, &["encoder.perceptual"]),
            }
            match writes.1 {
                Some(v) => tables.set(p, row, &v),
                None => tables.reset(p, row, &["encoder.perceptual"]),
            }
        });
    }

    /// Note NF4: the history merge key a follow-up queued by this edit joins. Inside a batch that is the batch's one key
    /// (its step takes it, `batch_edit`; the first follow-up of the batch picks it, from `own`), else `own`, the key the
    /// edit records its own step with.
    fn follow_key(&mut self, own: String) -> String {
        if self.batch {
            self.batch_merge.get_or_insert(own).clone()
        } else {
            own
        }
    }

    /// Note NF4 (final re-review R4): a merge key for an edit that may queue a follow-up, never handed out twice. Not
    /// the push count: the automatic cleanup gives a step that had no key one without a push, and the next edit
    /// keyed by the count would then merge into that step.
    fn follow_id(&mut self, what: &str) -> String {
        self.follow_ids += 1;
        format!("{what}#{}", self.follow_ids)
    }

    /// The queued follow-ups of the step recorded under `merge` (`history::Command::follow`).
    fn follows_of(&self, merge: Option<&str>) -> Vec<history::Follow> {
        merge.map_or_else(Vec::new, |key| {
            self.follow
                .iter()
                .filter(|(_, k)| k == key)
                .map(|(f, _)| f.clone())
                .collect()
        })
    }

    /// What the settled plan completes. Note NF4: a Format reset whose inherited format is not BC1 or BC3 drops the own
    /// `encoder.bc1_weights`. Note NC5: a preset switch's pins are written where the new preset gave a source BC6H it
    /// cannot take (`preset_pin_line`). Each step's follow-ups share a snapshot. True when any wrote (a re-plan follows).
    fn run_follow_ups(&mut self) -> bool {
        // Ruling R-T5b: a pin is written only while the Redo stack is empty, so no step's snapshot ever needs it. With
        // Redo entries the pins wait in `held_pins` (the file stays Blocked with its reason); once the stack is empty
        // again (a Redo emptied it, or a new edit cleared it) the latest switch's are queued again by step id.
        if self.history.redo.is_empty() {
            if !self.held_pins.is_empty() {
                let pins = self.take_pins();
                self.requeue_pins(pins);
            }
        } else {
            let pins = self.take_pins();
            self.held_pins.extend(pins);
        }
        let queued = std::mem::take(&mut self.follow);
        let mut keys: Vec<&str> = vec![];
        for (_, k) in &queued {
            if !keys.contains(&k.as_str()) {
                keys.push(k);
            }
        }
        // VB2: let the newest type step claim its recipe before an older, equal wait can write it.
        if let Some(top) = self.history.undo.last() {
            if top
                .follow
                .iter()
                .any(|f| matches!(f, history::Follow::Recipe(_)))
            {
                keys.sort_by_key(|key| top.merge.as_deref() != Some(*key));
            }
        }
        let mut wrote = false;
        for key in keys {
            let group = queued.iter().filter(|(_, k)| k == key).map(|(f, _)| f);
            wrote |= self.follow_step(key, group);
        }
        // Note FO4: one plan for all the writes, not one per texture. Not `replan_after_edit`: the follow-ups finish
        // the edit's plan chain rather than start one, so the encoding cleanup's note of that chain stays.
        if wrote {
            self.replan_changed(false, PlanCause::Edit);
        }
        wrote
    }

    /// A delayed recipe may join only the newest step, with no Redo branch (TV2).
    /// Its fills come from the live document and can include edits made since that step.
    fn follow_step<'a>(
        &mut self,
        key: &str,
        follow: impl Iterator<Item = &'a history::Follow>,
    ) -> bool {
        let (Some(p), Some(s)) = (self.project.as_ref(), self.sets_doc.as_ref()) else {
            return false;
        };
        let before = Self::snapshot_of(Some(p), Some(s));
        let previous_type_alpha = p.type_alpha_edit;
        let dirty = (p.is_dirty(), s.is_dirty());
        let profile_of = |m: &Self, k: &str| {
            m.item(k)
                .and_then(|i| i.job.as_ref())
                .map(|j| j.profile.clone())
        };
        let mut label = None;
        let mut pins: Vec<PinLine> = vec![];
        let mut recipe_notes = vec![];
        let mut recipe = false;
        self.begin_batch();
        for f in follow {
            match f {
                history::Follow::Recipe(pending) => {
                    if let Some(switch) = self.landed_recipe(pending) {
                        self.edit_docs("Packing recipe", None, false, |p, s| switch.finish(p, s));
                        recipe = true;
                        recipe_notes.extend(switch.note());
                    }
                }
                history::Follow::FormatReset { key: k } => {
                    let left = profile_of(self, k)
                        .is_some_and(|p| fields::field_hidden(&p, fields::BC1_WEIGHTING))
                        && !file_tables::spared(self)(k);
                    if left {
                        let l = label
                            .get_or_insert_with(|| field_step_label("Reset", "format"))
                            .clone();
                        let tables = self.row_tables(k);
                        self.edit_docs(&l, None, false, move |p, _| {
                            tables.clear(p, &[fields::BC1_WEIGHTING])
                        });
                    }
                }
                history::Follow::PresetPin { pairs, .. } => {
                    for (k, f, t) in pairs {
                        let Some(line) = self
                            .preset_pin_line(k, *f)
                            .filter(|_| self.format_write_ok(k, "format", &json!([f, t])))
                            .filter(|_| !file_tables::spared(self)(k))
                        else {
                            continue;
                        };
                        label.get_or_insert_with(|| PIN_STEP.to_string());
                        // P1 pins the format and tag only: not `set_format`, whose weighting cleanup would drop
                        // other own fields of the entry.
                        let (key, f, t) = (k.clone(), *f, *t);
                        self.edit_docs(PIN_STEP, None, false, move |p, _| {
                            p.set_file_value(&key, "format", &json!(f));
                            p.set_file_value(&key, "color.tag", &json!(t));
                        });
                        pins.push((k.clone(), line, (f, t)));
                    }
                }
            }
        }
        self.end_writes(&[]);
        self.release_batch();
        let after = Self::snapshot_of(self.project.as_ref(), self.sets_doc.as_ref());
        let can_join = !recipe || self.history.redo.is_empty();
        let wrote = match self.history.undo.last_mut() {
            _ if after == before => {
                // `touch` marked the documents dirty for an equal write (as `record_step` undoes it).
                if let Some(p) = self.project.as_mut() {
                    p.set_dirty(dirty.0);
                }
                if let Some(s) = self.sets_doc.as_mut() {
                    s.set_dirty(dirty.1);
                }
                false
            }
            Some(last)
                if can_join && last.merge.as_deref() == Some(key) && last.after == before =>
            {
                last.after = after;
                true
            }
            _ if recipe => self
                .record_step("Packing recipe", None, before, dirty, previous_type_alpha)
                .is_some(),
            _ => {
                let label = label.unwrap_or_else(|| field_step_label("Reset", "format"));
                self.record_step(&label, Some(key.into()), before, dirty, previous_type_alpha)
                    .is_some()
            }
        };
        if wrote && recipe {
            let id = self.history.undo.last().expect("recorded step").id;
            if self.dropped_fills_step != id {
                self.dropped_fills.clear();
                self.dropped_fills_step = id;
            }
            self.dropped_fills.extend(recipe_notes);
        }
        if wrote && !pins.is_empty() {
            // Note FC3: the rows offer Undo while the step the pins landed in is the top one.
            let line = match pins.as_slice() {
                [(_, one, _)] => one.clone(),
                _ => format!("{}: {} textures kept their format", PIN_STEP, pins.len()),
            };
            self.messages.log(messages::Severity::Info, line);
            self.pin_note = Some((pins, self.history.pushes));
            self.invalidate_views();
        }
        wrote
    }

    /// Note NC5 (P1): the note line for texture `key` when its settled job needs the pin to `pinned`: the preset chose
    /// its format (`format_from_preset`), its source cannot take it (a blocking FMT-BC6H-SOURCE) and `pinned` is
    /// another format. `None` when it needs none.
    fn preset_pin_line(&self, key: &str, pinned: engine::config::Format) -> Option<String> {
        let i = self.item(key)?;
        let j = i.job.as_ref()?;
        let w = j.warnings.iter().find(|w| {
            w.code == engine::codes::Code::FmtBc6hSource
                && w.severity == engine::codes::Severity::Blocking
        })?;
        (j.format_from_preset && j.profile.format != pinned).then(|| {
            format!(
                "{} stays on {}: {}",
                i.name,
                fields::format_name(pinned),
                w.message
            )
        })
    }

    /// An `sdc.toml` edit (a read-only `sdc.toml` ignores it), re-planned. The sets document is not touched, so
    /// it works the same when `sdc-project.toml` is read-only.
    fn edit(&mut self, label: &str, f: impl FnOnce(&mut ProjectDoc)) {
        if self.project.as_ref().is_none_or(ProjectDoc::read_only) {
            return;
        }
        self.edit_docs(label, None, true, |p, _| f(p));
    }

    /// The preset switches' pins queued in `follow`, taken out of it.
    fn take_pins(&mut self) -> Vec<(history::Follow, String)> {
        let (pins, rest) = std::mem::take(&mut self.follow)
            .into_iter()
            .partition(|(f, _)| matches!(f, history::Follow::PresetPin { .. }));
        self.follow = rest;
        pins
    }

    /// Note NC5 (P1): after an Undo or Redo, or at a settled plan with the Redo stack empty again (`run_follow_ups`),
    /// `pins` (taken from `follow`) and `held_pins` sorted again by the switch step each names
    /// (`Follow::PresetPin::step`), as the undo stack now stands. The pins of the latest switch on the stack are queued
    /// for the settled plan; an earlier switch's are held until an Undo returns to it; a switch no longer on the stack
    /// (undone) drops its pins. Note NC12: with no switch on the stack, the last switch history evicted
    /// (`History::evicted_switch`) is the latest, so neither eviction nor a reload of `sdc-project.toml` alone (Note PB6)
    /// drops the active switch's pins; an older evicted switch's held pins are dropped. A pin that already ran is in
    /// neither list, so an undone pin step is never written again. A queued pin is written only with the Redo stack empty:
    /// into its switch's step when that step is on top and still takes merges, else as a step of its own (`follow_step`).
    fn requeue_pins(&mut self, mut pins: Vec<(history::Follow, String)>) {
        pins.append(&mut self.held_pins);
        let switches: Vec<String> = self
            .history
            .undo
            .iter()
            .filter_map(history::Command::switch_step)
            .map(str::to_string)
            .collect();
        let latest = switches
            .last()
            .cloned()
            .or_else(|| self.history.evicted_switch.clone());
        for (f, key) in pins {
            let history::Follow::PresetPin { step, .. } = &f else {
                continue;
            };
            if latest.as_ref() == Some(step) {
                if !self.follow.iter().any(|(g, _)| *g == f) {
                    self.follow.push((f, key));
                }
            } else if switches.contains(step) {
                self.held_pins.push((f, key));
            }
        }
    }

    fn apply_snapshot(&mut self, command: &history::Command, redo: bool) {
        let s = if redo {
            &command.after
        } else {
            &command.before
        };
        self.dropped_fills.clear();
        self.waits_epoch += 1;
        if self
            .auto_note
            .as_ref()
            .is_some_and(|note| note.step.is_some())
        {
            self.auto_note = None;
        }
        // Fuzz-8: likewise the switch's row, and a switch step still waiting for its recording no longer applies.
        self.fuzz_note = None;
        self.fuzz_switch = None;
        // Note FB3: the bulk result line describes the edit that is now taken back (or redone).
        self.bulk.report = None;
        // Task 9 (Z11): restoring a state as it was is no sub-type change to clean up after.
        self.reset_type_follow();
        // Note FC8 ledger minor: a follow-up queued for the plan of the step undone no longer applies (a Redo queues the
        // redone step's own again, `redo`). Note NC5: a switch's unsettled pins stay while its step does (`requeue_pins`).
        let pins = self.take_pins();
        // A later step's Undo leaves the type edit pending. Undo of the type edit cancels it even across Redo.
        self.follow.retain(|(f, key)| {
            matches!(f, history::Follow::Recipe(_)) && (redo || command.merge.as_ref() != Some(key))
        });
        self.requeue_pins(pins);
        self.reencode_follow = None;
        // Fast re-plan: a step that leaves the sets document as it is may send a partial (`replan` checks the rest).
        // Compared as the edit path compares its snapshots (Minor 3: no sets document on both sides is unchanged).
        let files_edit = Self::snapshot_of(None, self.sets_doc.as_ref()).project == s.project;
        if let Some(p) = self.project.as_mut() {
            p.restore_snapshot(&s.sdc_toml);
            if command.type_alpha && !p.read_only() {
                p.mark_type_alpha_edit();
            }
        }
        if let Some(d) = self.sets_doc.as_mut() {
            let side = usize::from(redo);
            if let Some(p) = &self.project {
                d.restore_normal_baseline(
                    p.saved_text(),
                    &command.normal_prunes[1 - side],
                    &command.normal_prunes[side],
                );
            }
            if let Some((_, expected)) = self
                .history
                .crash_step
                .as_mut()
                .filter(|(id, _)| *id == command.id)
            {
                d.restore_step(&s.project, expected);
                self.refresh_target_mod();
            } else {
                d.restore_keeping_json_sha(&s.project);
            }
        }
        for key in &command.released_normals {
            if redo {
                self.history.normal_followed.remove(key);
            } else {
                self.history.normal_followed.insert(key.clone());
            }
        }
        self.move_sets(if redo {
            command.set_moves.clone()
        } else {
            input_name::reversed(&command.set_moves)
        });
        // An undo or redo changes the project like an edit (AF11), without the edit's type-follow bookkeeping.
        self.replan_changed(files_edit, PlanCause::Other);
    }

    /// SJ4: neither direction may move the target or output folder under an export.
    fn restore_blocked(&self, redo: bool) -> bool {
        let steps = if redo {
            &self.history.redo
        } else {
            &self.history.undo
        };
        self.export.in_flight()
            && self
                .history
                .crash_step
                .as_ref()
                .is_some_and(|(id, _)| steps.last().is_some_and(|c| c.id == *id))
    }

    pub(crate) fn crash_notice_waits(&self) -> bool {
        self.crash_restore_on_top() && self.restore_blocked(false)
    }

    fn restore_held(&mut self, redo: bool) -> bool {
        let held = self.restore_blocked(redo);
        if held {
            self.status_line =
                "Wait for the export to end before undoing or redoing the crash restore".into();
        }
        held
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }
    /// The label of the step Undo would take back, for the button's hover text.
    pub fn undo_label(&self) -> Option<&str> {
        self.history.undo.last().map(|c| c.label.as_str())
    }
    /// The label of the step Redo would re-apply.
    pub fn redo_label(&self) -> Option<&str> {
        self.history.redo.last().map(|c| c.label.as_str())
    }

    /// Remove the "Undid/Redid" note from the status line (an edit, or a new history).
    fn drop_undo_note(&mut self) {
        self.undo_note_at = None;
        if let Some(n) = self.undo_note.take() {
            self.status_line = self.status_line.replacen(&format!("{n} "), "", 1);
            if self.status_line == n {
                self.status_line.clear();
            }
        }
    }

    /// The note is shown for at most [`UNDO_NOTE_FOR`] (the UI's per-frame `tick`).
    pub(crate) fn expire_undo_note(&mut self, now: Instant) {
        if let Some((at, _)) = self.undo_note_at {
            if now.saturating_duration_since(at) >= UNDO_NOTE_FOR {
                self.drop_undo_note();
            }
        }
    }

    /// How long the undo note has left at `now`: the app asks for a frame then, so an idle window drops it on time.
    pub fn undo_note_left(&self, now: Instant) -> Option<Duration> {
        let (at, _) = self.undo_note_at?;
        Some(UNDO_NOTE_FOR.saturating_sub(now.saturating_duration_since(at)))
    }

    pub fn export_summary(&self) -> export::ExportSummary {
        let views = sets::views(self);
        let mut outputs = BTreeMap::new();
        for (_, key, path) in views.iter().flat_map(sets::set_outputs) {
            let Some(job) = self.item(key).and_then(|i| i.job.as_ref()) else {
                continue;
            };
            if !matches!(job.status, engine::policy::JobStatus::PackingInput { .. }) {
                outputs.insert(path, job.pack.is_some() || job.derive.is_some());
            }
        }
        // An undecided single file can have a planned output before it gets its own set card.
        for item in self.items.iter().filter(|i| i.waiting) {
            if let Some(job) = &item.job {
                outputs.entry(&job.output).or_insert(false);
            }
        }
        export::ExportSummary {
            files: self.input_count,
            textures: outputs.len(),
            generated: outputs.values().filter(|&&g| g).count(),
            sets: sets::carded_sets(self),
        }
    }

    pub fn status_line_counts(&self) -> String {
        if self.toml_unusable() {
            return NOT_PLANNED.into();
        }
        let s = self.export_summary();
        let packed = if s.generated > 0 {
            format!(" ({} packed or generated)", s.generated)
        } else {
            String::new()
        };
        format!(
            "{} → {}{packed} · {}",
            code_text::counted(s.files, "file", "files"),
            code_text::counted(s.textures, "texture", "textures"),
            code_text::counted(s.sets, "set", "sets")
        )
    }

    /// Show "Undid: <label>" (or "Redid") in the status line until the next edit. It stands beside an Export-cancelled
    /// note (AF10, AF11), which stays; the encoding note went with the undo's `reset_type_follow`.
    fn undo_noted(&mut self, verb: &str, label: &str) {
        self.drop_undo_note();
        let n = format!("{verb}: {label}.");
        // In front of the normal status text, not in place of it; the plan the step started rewrites the counts.
        let counts = self.status_line_counts();
        self.status_line = match &self.status_note {
            Some(c) => format!("{n} {c} {counts}"),
            None => format!("{n} {counts}"),
        };
        self.messages.notify(messages::Severity::Info, n.clone());
        self.undo_note = Some(n);
        self.undo_note_at = Some((Instant::now(), false));
    }

    /// Undo one step. A step that created a file (Duplicate source) deletes it first, and only if it is unchanged
    /// (spec §3.4). Where it changed, or can't be checked or deleted, the undo is refused with the reason and the step
    /// stays.
    pub fn undo(&mut self) {
        if self.restore_held(false) {
            return;
        }
        let Some(c) = self.history.undo_step() else {
            return;
        };
        if let Some(cf) = &c.created_file {
            if let Some(why) = sets::discard_copy(&cf.path, &cf.sha256) {
                self.history.refuse_undo();
                self.dialog = Some(Dialog::Error(format!("Not undone: {why}")));
                return;
            }
            // Note RH3: before the snapshot, which is compared with the baseline.
            if let Some(p) = self.project.as_mut() {
                let auto = p.forget_auto(&cf.key, &auto_record::AUTO_FIELDS);
                let step = self.history.redo.last_mut();
                if let Some(f) = step.and_then(|s| s.created_file.as_mut()) {
                    f.auto = auto;
                }
            }
            let line = format!("{}: ", items::key_file_name(&cf.key));
            self.auto_note
                .take_if(|n| n.lines.iter().any(|l| l.starts_with(&line)));
        }
        self.apply_snapshot(&c, false);
        if let Some(step) = self.history.redo.last_mut() {
            step.follow
                .retain(|f| !matches!(f, history::Follow::Recipe(_)));
        }
        self.messages.delete_undone(c.id);
        self.history
            .follow_held
            .extend(c.auto_fixed.iter().cloned());
        // The result line of a JSON copy ("Copy JSON settings from X: 3 written, ...") describes the step just undone.
        self.status_note
            .take_if(|n| n.starts_with(&format!("{}:", c.label)));
        self.undo_noted(
            if self.centre_over_meshes {
                "Undone"
            } else {
                "Undid"
            },
            &c.label,
        );
    }

    fn clear_history(&mut self) {
        self.history.clear();
        self.dismiss_crash_restore();
    }

    fn dismiss_crash_restore(&mut self) {
        self.crash_restore = None;
        self.messages.crash_restore_gone();
    }

    /// Note FB5: after the documents load, each one's newest crash recovery (Note LY: found through its index, at
    /// `.recovery` or a fallback name) is loaded into it as one Undo step (`Restore crash edits`) and a toast says so.
    /// One with the document's text is discarded (FS-C105, Note SY1); a read-only document is left alone (the banner names its file). The files
    /// themselves go only when the user saves or takes the restore back, and only those (Note SH3).
    /// Export mode neither loads nor deletes one: the window still offers it (Note PX).
    pub fn apply_recovery(&mut self) {
        if self.saves_nothing() {
            return;
        }
        use crate::crash_log::{self, discover, Recovery};
        const LABEL: &str = "Restore crash edits";
        // Its notice names no folder: left on screen, its Undo would take back the restore made below.
        self.dismiss_crash_restore();
        self.restored_files.clear();
        // What an earlier load showed: a document this one opens read-only shows nothing, so its files stay.
        self.offered_recovery.clear();
        self.recovery_release.clear();
        let paths = [
            self.project.as_ref().map(|p| p.path().to_path_buf()),
            self.sets_doc.as_ref().map(|s| s.path().to_path_buf()),
        ];
        for doc in paths.iter().flatten() {
            crate::crash_log::forget_written(doc);
        }
        // Each unread path and the document it was looked for; the folder is named once for both documents.
        let mut unread: std::collections::BTreeMap<PathBuf, PathBuf> = Default::default();
        let docs = [
            self.project
                .as_ref()
                .map(|p| (p.path().to_path_buf(), p.text(), p.read_only())),
            self.sets_doc
                .as_ref()
                .map(|s| (s.path().to_path_buf(), s.text(), s.read_only())),
        ];
        let mut halves = docs.map(|doc| {
            doc.map(|(path, doc_text, read_only)| Half {
                path,
                doc_text,
                read_only,
                ..Half::default()
            })
        });
        let mut unrestored: Vec<String> = vec![];
        // Note IO1: the retired keys taken out of the recovered sets text, for the load's one Messages line.
        let mut recovered_keys: Vec<&'static str> = vec![];
        let mut notes = vec![];
        for (i, half) in halves.iter_mut().enumerate() {
            let Some(half) = half else {
                continue;
            };
            if half.read_only {
                // Note NP1: nothing is restored here. What is recorded beside it is still looked up (Note SY2). No warning: the banner names a waiting file. No hold is recorded
                // here: it must come from the discovery that draws the banner, or a later crash's file at the same
                // name would not move it (Note NP2).
                let there = discover(&half.path, None, &[]);
                (half.seen, half.missed) = (there.seen, there.unread);
                continue;
            }
            let path = half.path.clone();
            let held = self.held_recovery.get(&path).cloned();
            let mut examined = vec![];
            let first = discover(&path, held.as_deref(), &examined);
            half.missed = first.unread;
            half.seen = first.seen;
            let mut next = first.found;
            // An empty recovery goes alone (FS-C105) and one that can't be restored is let go of (Note RS3), and discovery
            // runs again so the next older one is offered in this load.
            while let Some(rec) = next.take() {
                let sets = self.sets_doc.as_ref().filter(|_| i == 1);
                let (kind, keys) = recovery_kind(sets, &rec.text, &path, &half.doc_text);
                if kind != Recovery::Empty {
                    // Not added to those of a newer one that was refused.
                    recovered_keys = keys;
                } else if let Some(s) = self.sets_doc.as_mut() {
                    s.add_dropped_keys(&keys);
                }
                match kind {
                    Recovery::Pending(t) => {
                        let refused = match i {
                            0 => crate::project::not_toml(&t),
                            _ => crate::sets_doc::unrestorable(&t),
                        };
                        let Some(why) = refused else {
                            half.found = Some((t, rec));
                            break;
                        };
                        unrestored.push(crash_log::unrestored_note(&path, &rec.chosen, &why));
                        half.unrestorable.push(rec.chosen_sha256().to_string());
                        crash_log::release(&path, rec.chosen_sha256(), &mut notes);
                    }
                    Recovery::Empty => {
                        // Removed only by `set_aside`, once the pairs are judged (Note SY1).
                        half.held.push(rec.chosen_sha256().to_string());
                    }
                    Recovery::None => break,
                }
                // A file that is still recorded is skipped, not found again. The held exemption names one file, so passing
                // it again exempts nothing more (Note NP2).
                examined.push(rec.chosen);
                let again = discover(&path, held.as_deref(), &examined);
                half.missed.extend(again.unread);
                next = again.found;
            }
        }
        // Note SY1: the recoveries with nothing to restore, however old, count as what the file holds.
        for (i, half) in halves.iter_mut().enumerate() {
            let Some(half) = half.as_mut().filter(|h| !h.read_only) else {
                continue;
            };
            let sets = self.sets_doc.as_ref().filter(|_| i == 1);
            let nothing = |s: &&crash_log::Seen| {
                s.text.as_deref().is_some_and(|t| {
                    recovery_kind(sets, t, &half.path, &half.doc_text).0 == Recovery::Empty
                })
            };
            half.nothing = half
                .seen
                .iter()
                .filter(nothing)
                .map(|s| s.sha256.clone())
                .collect();
        }
        choose_complete_pair(&mut halves, self.sets_doc.as_ref(), &mut recovered_keys);
        refuse_parted(&mut halves, &mut unrestored, &mut notes);
        let kept = [0, 1].map(|i| {
            halves[i]
                .as_ref()
                .map(|h| kept_for_a_partner(h, halves[1 - i].as_ref()))
                .unwrap_or_default()
        });
        let mut found: [Option<(String, crate::crash_log::RecoveryFound)>; 2] = [None, None];
        for (i, ((slot, half), mut waits)) in found.iter_mut().zip(halves).zip(kept).enumerate() {
            let Some(half) = half.filter(|h| !h.read_only) else {
                continue;
            };
            let path = half.path;
            let chosen = half
                .found
                .as_ref()
                .map(|(_, r)| (r.chosen.clone(), r.chosen_sha256().to_string()));
            if let Some(pair) = &chosen {
                self.offered_recovery
                    .insert(pair.clone(), engine::publish::entry_identity(&pair.0).ok());
            }
            // Note SH3: after the loop, which restores at most one.
            let offered = chosen.as_ref().map(|(p, s)| (p.as_path(), s.as_str()));
            waits.extend(half.waits.clone());
            let sets = self.sets_doc.as_ref().filter(|_| i == 1);
            let nothing =
                |t: &str| recovery_kind(sets, t, &path, &half.doc_text).0 == Recovery::Empty;
            let doc = path.file_name().unwrap_or_default().to_string_lossy();
            let seen = &half.seen;
            let named = crash_log::set_aside(&path, offered, &waits, seen, &nothing, &mut notes);
            for kept in &named {
                unrestored.push(crash_log::set_aside_note(&doc, kept));
            }
            // Owner 2026-12-08 ("Warn + keep"): a recovery this load could not read may be an edit nobody saw, so
            // it is kept and Messages names it.
            let read_all = half.missed.is_empty();
            for p in half.missed {
                // Not one a second look read and restored after all.
                if chosen.as_ref().is_none_or(|(c, _)| *c != p) {
                    unread.entry(p).or_insert_with(|| path.clone());
                }
            }
            // A recovery that waits for its partner keeps the hold that lets it past the age test.
            let displaced_hold = self.held_recovery.get(&path).is_some_and(|held| {
                !half.nothing.contains(held)
                    && !half.unrestorable.contains(held)
                    && chosen.as_ref().is_none_or(|(_, sha)| sha != held)
                    && seen.iter().any(|s| s.sha256 == *held)
            });
            if read_all && half.waits.is_none() && !displaced_hold {
                // Note NP2: the hold goes only after a discovery that read everything. A named file this load could not
                // read is older than the fixed document, so without the hold the reopen its warning asks for would
                // not offer it.
                self.held_recovery.remove(&path);
            }
            // Save may age out a named alternative. Undo still filters by the offered path and hash.
            *slot = half.found.map(|(text, mut rec)| {
                rec.candidates
                    .retain(|(p, _)| *p == rec.chosen || named.contains(p));
                (text, rec)
            });
        }
        for note in notes {
            self.messages.log(messages::Severity::Warning, note);
        }
        for (note, short) in crash_log::unread_notes(&unread) {
            let warning = messages::Severity::Warning;
            match short {
                Some(short) => self.messages.notify_summed(warning, note, short),
                None => self.messages.notify(warning, note),
            }
        }
        for note in unrestored {
            self.messages.notify(messages::Severity::Warning, note);
        }
        if found.iter().all(Option::is_none) {
            return;
        }
        // Discovery compares the files as read. Both sides of the restore must hold only live marks.
        self.prune_recipe_marks();
        let [project, sets] = found;
        let before = self.history.undo.len();
        // Only a document whose text really changed counts as restored for the toast's Undo.
        let mut restored = vec![];
        // Note JS7 (N8-h): the restore reinstates the list as the snapshot recorded it: no unlisting, no follow-on.
        self.automatic_step = Some(AutomaticStep::Recovery);
        let mut restored_sets = None;
        // Not `edit_docs`: the text comes back whole, so no face of a cube is copied to the others.
        self.record_doc_edit(LABEL, None, false, |p, s| {
            if let Some((t, rec)) = project {
                if p.restore_recovery(&t) {
                    restored.push(rec);
                }
            }
            if let Some((t, rec)) = sets {
                // `t` is `recovered_text`: a restore never puts back a retired key or an older hash record.
                let old = s.text();
                s.restore(&t);
                s.prune_auto_recipes(p, false);
                if s.text() != old {
                    restored_sets = Some(s.crash_preferences());
                    s.add_dropped_keys(&recovered_keys);
                    restored.push(rec);
                }
            } else {
                s.prune_auto_recipes(p, false);
            }
        });
        self.automatic_step = None;
        self.history.crash_step = restored_sets.map(|prefs| (self.history.pushes, prefs));
        if self.history.undo.len() > before {
            self.crash_restore = Some((self.history.undo.len(), self.history.pushes));
            self.restored_files = restored;
            self.messages.notify_with(
                messages::Severity::Info,
                "Restored unsaved edits from the crash",
                Some(messages::ToastAction::UndoCrashRestore),
            );
        }
    }

    /// Note FB5: the crash-restore step is the top of the undo stack: at its depth, with nothing pushed since (an
    /// undo and redo of it push nothing).
    pub(crate) fn crash_restore_on_top(&self) -> bool {
        self.crash_restore == Some((self.history.undo.len(), self.history.pushes))
    }

    /// The restore toast's Undo rejects the restored edits (FB5, VH8). Once another edit sits on
    /// top of the step it only says so and changes nothing. A plain Ctrl+Z keeps the files.
    pub fn undo_crash_restore(&mut self) {
        if self.crash_restore.is_none() {
            return;
        }
        if !self.crash_restore_on_top() {
            self.messages.notify(
                messages::Severity::Info,
                "The restored edits were already undone or edited since: press Ctrl+Z to undo or Ctrl+Y to redo",
            );
            return;
        }
        if self.restore_held(false) {
            return;
        }
        self.crash_restore = None;
        let files = std::mem::take(&mut self.restored_files);
        self.undo();
        for rec in files {
            for note in rec.discard_on_undo(&mut self.offered_recovery) {
                self.messages.log(messages::Severity::Warning, note);
            }
        }
        self.retire_gone_recoveries(None);
    }

    /// Redo one step. A step that created a file copies it again from its source.
    pub fn redo(&mut self) {
        if self.restore_held(true) {
            return;
        }
        let Some(c) = self.history.redo_step() else {
            return;
        };
        if let Some(cf) = &c.created_file {
            match copy_again(cf) {
                Ok(sha256) => {
                    // Undo deletes the copy only when it is still this one (audit item 8).
                    if let Some(f) = self
                        .history
                        .undo
                        .last_mut()
                        .and_then(|s| s.created_file.as_mut())
                    {
                        f.sha256 = sha256;
                    }
                }
                Err(why) => {
                    self.history.refuse_redo();
                    self.dialog = Some(Dialog::Error(why));
                    return;
                }
            }
            if let Some(p) = self.project.as_mut() {
                p.remember_auto(&cf.auto);
            }
        }
        self.apply_snapshot(&c, true);
        let h = &mut self.history;
        for j in &c.auto_fixed {
            h.follow_held.remove(j);
        }
        // Note NS12: a step still on Redo may have judged the same pair, and its Redo needs the hold.
        h.follow_held
            .extend(h.redo.iter().flat_map(|s| s.auto_fixed.iter().cloned()));
        // Note NF4: an Undo before the step's settled plan ran its follow-ups restored a state without them, so the
        // redone step's plan runs them again, folded into the redone step under its key (a follow-up that already ran
        // finds nothing left to do).
        if !c.follow.is_empty() {
            let key = c.merge.clone().unwrap_or_else(|| self.follow_id("redo"));
            if let Some(top) = self.history.undo.last_mut() {
                top.merge = Some(key.clone());
            }
            self.follow
                .extend(c.follow.iter().map(|f| (f.clone(), key.clone())));
            // Note NC5: a redone switch's pins are the queued ones; an earlier switch's wait again.
            let pins = self.take_pins();
            self.requeue_pins(pins);
        }
        self.undo_noted(
            if self.centre_over_meshes {
                "Redone"
            } else {
                "Redid"
            },
            &c.label,
        );
    }

    fn note_refused(&mut self, item: &str, field: &str) {
        if self.batch {
            self.batch_refused
                .push((item.to_string(), field.to_string()));
        }
    }

    /// An edit with no table to go to (`RowTables::off`): a bulk edit reports it, a single one says why at once.
    fn refuse(&mut self, item: &str, field: &str, why: &str) {
        self.note_refused(item, field);
        if !self.batch {
            self.messages.notify(messages::Severity::Info, why);
        }
    }

    /// The slot card's preset dropdown: format and tag together, one undo step (M3b §4.1).
    pub fn set_format(
        &mut self,
        item: &str,
        f: engine::config::Format,
        tag: engine::config::ColorTag,
    ) {
        // Note JG2: a pair the texture's sub-type does not allow is never written.
        if !self.format_write_ok(item, "format", &json!([f, tag])) {
            self.note_refused(item, "format");
            return;
        }
        if self.format_retypes(item, f) {
            // Note NZ1: the type first, so the guard of the write after it reads `pbr_normal`; one undo step.
            self.batch_edit("Format", |m| {
                m.edit_subtype("Format", item, Some(Subtype::PbrNormal));
                m.set_format(item, f, tag);
            });
            return;
        }
        if let Some(why) = self.row_off(item, "format") {
            return self.refuse(item, "format", &why);
        }
        let tables = self.row_tables(item);
        self.edit("Format", move |p| {
            tables.set(p, "format", &json!(f));
            tables.set_beside(p, "color.tag", &json!(tag));
            // Notes CP, NF4: a weighting row's weights mean nothing on a format it hides on, so they go with it.
            for row in [fields::WEIGHTING, fields::BC1_WEIGHTING] {
                if !fields::weighting_applies(row, f) {
                    tables.clear(p, &[row]);
                }
            }
        });
    }

    /// Which of the set editor's resets have something to remove from `item`'s own `[files]` entry. The rows ask on
    /// every frame and a lookup can walk every key, so each item is looked up once per plan and `sdc.toml` revision.
    pub fn row_owns(&self, item: &str) -> RowOwn {
        let Some(doc) = &self.project else {
            return RowOwn::default();
        };
        {
            let mut cache = self.own_cache.borrow_mut();
            cache.sync(self.items_rev(), doc.rev());
            if let Some(own) = cache.rows.get(item) {
                return *own;
            }
        }
        let tables = self.row_tables(item);
        let size = match &tables {
            RowTables::Own(t) => t,
            RowTables::Key(_) => &file_tables::FileTables::default(),
        };
        let mut own = RowOwn {
            resize: size.own.iter().any(|t| out_size::sizes(doc, t)),
            size_off: out_size::size_write(doc, size).err(),
            alpha: tables.owns(doc, "alpha.policy"),
            ..Default::default()
        };
        let state = |f: &str| TableState {
            own: tables.owns(doc, f),
            off: tables.off(doc, f),
        };
        if self
            .item(item)
            .and_then(|i| i.job.as_ref())
            .is_some_and(|j| j.profile.subtype.is_complex_material())
        {
            own.parallax = state("alpha.parallax");
            own.parallax_pick = tables
                .value(doc, "alpha.parallax")
                .and_then(|v| v.as_bool());
        }
        let job = self.packed_job(item);
        if let Some((job, pack)) = job.and_then(|j| Some((j, j.pack.as_ref()?))) {
            own.format_off = tables.off(doc, "format");
            own.ack_off = tables.acknowledge_off(doc);
            let fill = |r| {
                let mut names = pack_fills::fill_fields(r);
                let mut own = names.next().map_or_else(Default::default, |f| state(&f));
                own.own |=
                    !pack_fills::has_direct_fill(job, r) && names.any(|f| tables.owns(doc, &f));
                own
            };
            own.fills =
                pack_fills::channel_roles(pack.kind).map(|r| r.map_or_else(Default::default, fill));
        }
        let mut cache = self.own_cache.borrow_mut();
        cache.rows.insert(item.to_string(), own);
        own
    }

    /// Note PA4: the slot row's size, a step of the texture's own: `resize`, and `resize_relative_to = "self"` where the
    /// texture is measured from a slot, in one step. Nothing where `size_write` has no table to write.
    pub fn set_own_size(&mut self, item: &str, mode: ResizeMode) {
        let Some(doc) = &self.project else {
            return;
        };
        let Ok(k) = out_size::size_write(doc, &self.file_tables(item)) else {
            return;
        };
        let relative = self.plan_failed
            || self
                .item(item)
                .and_then(|i| i.job.as_ref())
                .is_some_and(|j| j.profile.resize_relative_to != ResizeRelativeTo::Own);
        self.edit(&field_step_label("Change", "resize"), move |d| {
            d.pick_exact_file_value(&k, "resize", &json!(mode));
            if relative {
                d.set_exact_file_value(&k, "resize_relative_to", &json!(ResizeRelativeTo::Own));
            }
        });
    }

    /// Note PA4: the slot row's size reset: the inherited size, and what it is measured from, apply again. It clears the
    /// texture's own tables alone.
    pub fn clear_own_size(&mut self, item: &str) {
        let own = self.file_tables(item).own;
        self.edit(&field_step_label("Reset", "resize"), move |d| {
            let [size, relative] = out_size::SIZE_FIELDS;
            own.iter().for_each(|t| d.clear_field_in(t, size));
            file_tables::clear_own(d, &own, &[relative])
        });
    }

    /// Note JI5: the diffuse slot row's alpha type, written to the item's own `alpha.policy` in one step.
    pub fn set_alpha(&mut self, item: &str, p: AlphaPolicy) {
        if let Some(why) = self.row_off(item, "alpha.policy") {
            return self.refuse(item, "alpha.policy", &why);
        }
        if p == AlphaPolicy::Data && self.data_pick_unlists("Alpha", item) {
            return;
        }
        let tables = self.row_tables(item);
        self.edit("Alpha", move |d| tables.set(d, "alpha.policy", &json!(p)));
    }

    /// Note JI5: the slot row's reset: drop the item's own `alpha.policy`, so the preset's or the proposal applies.
    pub fn clear_alpha(&mut self, item: &str) {
        let tables = self.row_tables(item);
        self.edit("Alpha", move |d| tables.reset(d, "alpha.policy", &[]));
    }

    /// Note PP: whether a flow packed into `item` decides `field`, so no edit of its own entry reaches it.
    fn packed_field(&self, item: &str, field: &str) -> bool {
        let job = self.item(item).and_then(|i| i.job.as_ref());
        job.is_some_and(|j| fields::packed_lock(j, field).is_some())
    }

    fn type_refused(&self, st: Subtype) -> bool {
        self.type_mode().lock(st).is_some()
    }

    /// The target a Texture type is judged by: the document's, which `target` follows only once the plan lands.
    // shortcut: a document that names no target (a Mode change undone, a preset that brings its own) is judged by the
    // landed one until its plan lands; resolve it as the engine does if a refused or misplaced type is reported there.
    pub(crate) fn type_target(&self) -> Target {
        self.type_mode().base
    }

    pub fn set_field(&mut self, item_key: &str, field: &str, value: serde_json::Value) {
        if self.packed_field(item_key, field) {
            return self.note_refused(item_key, field);
        }
        if field == "subtype" {
            if let Ok(st) = serde_json::from_value::<Subtype>(value.clone()) {
                // Check the pick here. A shader reset can restore the user's earlier type, even in Vanilla.
                let st = self.type_mode().bind(st);
                if self.type_refused(st) {
                    return self.note_refused(item_key, field);
                }
                return self.edit_subtype("Change type", item_key, Some(st));
            }
        }
        if let Some(why) = self.row_off(item_key, field) {
            return self.refuse(item_key, field, &why);
        }
        if !self.format_write_ok(item_key, field, &value) {
            self.note_refused(item_key, field);
            return;
        }
        if field == "format" {
            let pick = serde_json::from_value::<engine::config::Format>(value.clone());
            if let Some(f) = pick.ok().filter(|f| self.format_retypes(item_key, *f)) {
                return self.set_format(item_key, f, engine::config::ColorTag::Unorm);
            }
        }
        // Note JI4: the BC3 Effort row writes both search fields, as one step; Custom (or anything else) writes nothing.
        if field == fields::BC3_SEARCH {
            let Some(&(_, bc1, radius)) = fields::BC3_CHOICES
                .iter()
                .find(|c| value.as_str() == Some(c.0))
            else {
                return;
            };
            let tables = self.row_tables(item_key);
            return self.edit("Change Effort", move |p| {
                tables.set(p, "encoder.bc1_search", &json!(bc1));
                tables.set(p, "encoder.bc45_search_radius", &json!(radius));
            });
        }
        // Notes CP, NF4: a weighting row writes two fields.
        if fields::is_weighting(field) {
            return self.pick_weighting(item_key, field, &value, false);
        }
        // Note JS7 (N-34): the user's Data on a key the share step listed is the user's own value now.
        if field == "alpha.policy"
            && value == json!("data")
            && self.data_pick_unlists(&format!("Change {field}"), item_key)
        {
            return;
        }
        let tables = self.row_tables(item_key);
        self.edit(&field_step_label("Change", field), move |p| {
            tables.set(p, field, &value);
            // Task 6g: the guard's A is one setting under two names; the entry keeps the one the row writes, so a
            // hand-written `encoder.channel_guard.a` there can never disagree with it (the engine refuses that).
            if field == "alpha.exact_opaque" {
                tables.reset(p, fields::GUARD_A_ALIAS, &[]);
            }
        });
    }

    /// A pick in the cubemap section, written at the click (Note SI2). Nothing is written only where there is no own
    /// value and `value` is what applies now, which no pending plan may still change.
    pub fn set_cube_field(&mut self, item_key: &str, field: &str, value: serde_json::Value) {
        let tables = self.row_tables(item_key);
        let own = (self.project.as_ref()).is_some_and(|p| tables.own_value(p, field).is_some());
        let job = self.item(item_key).and_then(|i| i.job.as_ref());
        let applies = job
            .map(|j| &j.profile.cubemap)
            .is_some_and(|c| match field {
                "cubemap.mirror" => value == json!(c.mirror),
                "cubemap.vcross_negz_rotate" => value == json!(c.vcross_negz_rotate),
                "cubemap.face_rotate" => value == json!(c.face_rotate),
                "cubemap.face_flip" => value == json!(c.face_flip),
                _ => false,
            });
        if own || !applies || self.full_plan_pending() {
            self.set_field(item_key, field, value);
        }
    }

    pub fn clear_field(&mut self, item_key: &str, field: &str) {
        if self.packed_field(item_key, field) {
            return self.note_refused(item_key, field);
        }
        if field == "subtype" {
            return self.edit_subtype("Reset type", item_key, None);
        }
        let tables = self.row_tables(item_key);
        // Note JI4: the BC3 Effort row's ↺ clears both search fields, as one step.
        if field == fields::BC3_SEARCH {
            return self.edit("Reset Effort", move |p| {
                tables.reset(p, fields::BC3_SEARCH, &[])
            });
        }
        // As `edit`: a read-only `sdc.toml` ignores it.
        let Some(project) = self.project.as_ref().filter(|p| !p.read_only()) else {
            return;
        };
        // Note NF4: the inherited format is known once the reset's plan settles; off BC1 and BC3 the own channel pick
        // then goes, in this step or the batch's (`run_follow_ups`). Queued before the write, so the step records it.
        let own = |f| tables.own_value(project, f).is_some();
        let resets = field == "format" && own("format") && own(fields::BC1_WEIGHTING);
        let merge = resets.then(|| {
            let own = self.follow_id("format-reset");
            self.follow_key(own)
        });
        if let Some(merge) = &merge {
            let reset = history::Follow::FormatReset {
                key: item_key.to_string(),
            };
            self.follow.push((reset, merge.clone()));
        }
        let label = field_step_label("Reset", field);
        let guard_a = !self.packed_field(item_key, "alpha.exact_opaque");
        // Note PP: a packed flow decides the guard's A.
        const GUARD_A: [&str; 2] = ["alpha.exact_opaque", fields::GUARD_A_ALIAS];
        self.edit_docs(&label, merge, true, move |p, _| {
            tables.reset(p, field, if guard_a { &[] } else { &GUARD_A });
        });
    }

    /// A confirmation writes the value explicitly, or adds the code to the file's `allow` (M3a spec §5.2). From an
    /// undecided row in Review (a sub-type, an alpha meaning, an acknowledgement) the row leaves the list when the plan
    /// that follows shows the texture decided (it may ask something else next). R2: deciding the last row never exports.
    pub fn decide(&mut self, item_key: &str, answer: Answer) {
        if let Answer::Subtype(st) = answer {
            if self.type_refused(st) {
                return self.note_refused(item_key, "subtype");
            }
            return self.edit_subtype("Decide", item_key, Some(st));
        }
        let (field, value) = match answer {
            Answer::Alpha(a) => ("alpha.policy", json!(a)),
            Answer::Green(g) => ("channels.green_convention", json!(g)),
            Answer::Acknowledge(c) => {
                let tables = self.row_tables(item_key);
                let doc = self.project.as_ref();
                if let Some(why) = doc.and_then(|d| tables.acknowledge_off(d)) {
                    return self.refuse(item_key, "allow", why);
                }
                return self.edit("Decide", move |p| tables.acknowledge(p, c));
            }
            Answer::Subtype(_) => return,
        };
        if let Some(why) = self.row_off(item_key, field) {
            return self.refuse(item_key, field, &why);
        }
        let tables = self.row_tables(item_key);
        self.edit("Decide", move |p| tables.set(p, field, &value));
    }

    /// `decide`, then the selection moves to the next undecided texture in view (the single card's Confirm). The next
    /// key is read before the plan starts, from the current list; with none, the selection stays.
    pub fn decide_and_advance(&mut self, key: &str, a: Answer) {
        let next = self.next_undecided_after(key);
        self.decide(key, a);
        if let Some(next) = next {
            self.select_item(&next);
        }
    }

    /// The PGPatcher JSON file name (header field); empty restores the default (the folder's name). No re-plan (P7).
    pub fn set_json_name(&mut self, name: &str) {
        let n = name.trim().to_string();
        self.edit_docs("JSON name", Some("json_name".into()), false, move |_, s| {
            s.set_json_name(if n.is_empty() { None } else { Some(&n) })
        });
    }

    /// The preset creator's model over `user_presets` (`None` in tests: no folder, so nothing is ever written).
    pub fn presets_model(&mut self) -> &mut presets::PresetsModel {
        let (dir, target) = (self.user_presets.clone(), self.type_target());
        let mode = self.mode_key();
        let pm = self
            .presets
            .get_or_insert_with(|| presets::PresetsModel::new(dir, target));
        pm.fallback = target;
        pm.project_mode(mode, &self.targets.installed);
        pm
    }

    /// "Presets…": open the creator on a fresh scan of the presets folder.
    pub fn open_presets(&mut self) {
        // The preset creator also opens before the first project has supplied a plan.
        if self.root.is_none() && self.export_mode.is_none() {
            let files = std::sync::Arc::new(engine::target_file::CommandTargets::window());
            files.load(self.targets_dir.as_deref());
            self.targets.pending = Some(files);
            self.land_targets(true);
        }
        let preset = self.project_preset();
        let default = engine::presets::default_preset_for(self.type_target());
        let presets = self.presets_model();
        if presets.draft.is_none() {
            presets.select(preset.as_deref().unwrap_or(default));
        } else {
            presets.rescan();
        }
        self.presets_open = true;
        if !self.presets_popped {
            self.centre_tab = CentreTab::Presets;
            self.reveal_centre = true;
        }
    }

    /// Open the TruePBR JSON editor: in front of the centre, or in its own window when popped out (Note FB7).
    pub fn open_json_editor(&mut self) {
        self.json_editor_open = true;
        if !self.json_editor_popped {
            self.centre_tab = CentreTab::Json;
            self.reveal_centre = true;
        }
    }

    /// "Settings…" (Note JI1): open the Settings tab, in front of the centre or in its own window when popped out.
    pub fn open_settings_tab(&mut self) {
        self.inherited_rdo = self.read_inherited_rdo();
        self.settings_tab_open = true;
        if !self.settings_tab_popped {
            self.centre_tab = CentreTab::Settings;
            self.reveal_centre = true;
        }
    }

    /// The view in front of the centre column: `centre_tab` while that view is open and docked, else the selection.
    pub fn centre_front(&self) -> CentreTab {
        match self.centre_tab {
            CentreTab::Presets if self.presets_open && !self.presets_popped => CentreTab::Presets,
            CentreTab::Json if self.json_editor_open && !self.json_editor_popped => CentreTab::Json,
            CentreTab::Settings if self.settings_tab_open && !self.settings_tab_popped => {
                CentreTab::Settings
            }
            _ => CentreTab::Selection,
        }
    }

    /// The header's Preset menu (AM12): every selectable preset whose chain targets this target, or none.
    pub fn preset_choices(&mut self) -> Vec<String> {
        let t = self.type_target();
        let pm = self.presets_model();
        let r = pm.registry();
        pm.list()
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| {
                r.chain(id)
                    .ok()
                    .and_then(|c| c.iter().rev().find_map(|p| p.target))
                    .is_none_or(|pt| pt == t)
            })
            .collect()
    }

    /// `preset` in `sdc.toml`, if it names one.
    pub fn project_preset(&self) -> Option<String> {
        self.project.as_ref()?.preset()
    }

    /// Note PV: the preset Tessalith plans with, for every place that shows one: the project's, else the one the last plan
    /// took from the user config, else the mode's default. Where the project's can't be used, the last plan's, and `None`
    /// before the first. What a pick writes is told by `project_preset`.
    pub fn shown_preset(&self) -> Option<String> {
        let own = self.project_preset();
        // A plan's word on a preset the project no longer names is old.
        let named = |s: &Skipped| own.as_ref().is_none_or(|p| s.written.contains(p.as_str()));
        let unusable = self.open_project_presets().iter().any(named);
        if unusable {
            return Some(self.batch_preset.clone()).filter(|p| !p.is_empty());
        }
        own.or_else(|| self.inherited_preset.clone())
            .or_else(|| Some(default_preset_for(self.type_target()).to_string()))
    }

    /// The open choices of `skipped_settings` that are the project's preset, looked for once per list: the header asks on
    /// every frame.
    fn open_project_presets(&self) -> Arc<[Skipped]> {
        let list = self.skipped_settings();
        let mut kept = self.open_presets.borrow_mut();
        if let Some((of, open)) = &*kept {
            if Arc::ptr_eq(of, &list) {
                return open.clone();
            }
        }
        #[cfg(feature = "test-hooks")]
        hot(Hot::PresetScans);
        let preset = |s: &&Skipped| {
            s.origin == Origin::Project && s.choice == Some(ChoiceId::Preset) && s.is_open()
        };
        let open: Arc<[Skipped]> = list.iter().filter(preset).cloned().collect();
        *kept = Some((list, open.clone()));
        open
    }

    /// Note PV: every setting Tessalith left out, for the rows and the export's gate: the project's as the document is
    /// now, so a fixed one is gone at once, and the other files' of the last plan. Read every frame, joined once per change
    /// of either.
    pub fn skipped_settings(&self) -> Arc<[Skipped]> {
        let own = self
            .project
            .as_ref()
            .map(ProjectDoc::skipped)
            .unwrap_or_default();
        if own.is_empty() {
            return self.plan_skipped.clone();
        }
        let mut joined = self.joined_skips.borrow_mut();
        if let Some([plan, doc, all]) = &*joined {
            if Arc::ptr_eq(plan, &self.plan_skipped) && Arc::ptr_eq(doc, &own) {
                return all.clone();
            }
        }
        let mut all: Arc<[Skipped]> = (own.iter().chain(&*self.plan_skipped)).cloned().collect();
        if self
            .export_mode
            .as_ref()
            .is_some_and(|mode| mode.settings.target.is_some())
        {
            for s in Arc::make_mut(&mut all) {
                if s.choice == Some(ChoiceId::Target) {
                    s.settled = true;
                }
            }
        }
        *joined = Some([self.plan_skipped.clone(), own, all.clone()]);
        all
    }

    /// A choice of kind `id` waits for the user, so a pick of the value shown is a decision too (Note PV).
    pub(crate) fn choice_open(&self, id: ChoiceId) -> bool {
        self.skipped_settings()
            .iter()
            .any(|s| s.is_open() && s.choice == Some(id))
    }

    // A refusal holds every window write until a full plan succeeds.
    pub(crate) fn refused_plan(&self) -> Option<&str> {
        self.plan_failure.as_deref().filter(|_| {
            self.plan_failed && self.plan_exit_code == Some(2) && self.export_mode.is_none()
        })
    }

    /// Note PV: why no route may write an output now: the first setting that needs a choice, then a folder name of
    /// `[export.names]` that can't be used, which a scoped export and a NIF edit write under too. `None` with no
    /// project. Read every frame, built once per project revision, plan and mode.
    pub fn export_hold(&self) -> Option<String> {
        self.root.as_ref()?;
        if let Some(reason) = self.refused_plan() {
            return Some(reason.into());
        }
        let skipped = self.skipped_settings();
        let key = HoldKey {
            skipped: skipped.clone(),
            revision: self.project_revision(),
            target: self.mode_key(),
        };
        if let Some((k, hold)) = &*self.hold_cache.borrow() {
            if *k == key {
                return hold.clone();
            }
        }
        let hold = match skipped.iter().find(|s| s.is_open()) {
            Some(s) => Some(bottom::first_do(s)),
            None => self.check_also_names().err(),
        };
        *self.hold_cache.borrow_mut() = Some((key, hold.clone()));
        hold
    }

    /// `export_hold` for the open NIF edit, whose folder an `sdc.toml` or an `sdc-project.toml` that can't be used may
    /// name too.
    pub fn nif_export_hold(&self) -> Option<String> {
        self.root.as_ref()?;
        let sets = || {
            let why = self.sets_doc.as_ref()?.error()?.trim_end();
            Some(format!(
                "sdc-project.toml can't be used: {why}\nCorrect the file, then click Reload."
            ))
        };
        (self.export_hold().or_else(|| self.toml_read_only_reason())).or_else(sets)
    }

    /// Note PV: why a write that no texture run checks (the NIF edit, the generated sidecar) must not happen now, asked
    /// right before it: the user config may have changed since the plan. A refusal plans again, so its row shows. `None`
    /// with no project.
    pub(crate) fn write_refused(&mut self) -> Option<String> {
        self.root.as_ref()?;
        if let Some(why) = self.nif_export_hold() {
            return Some(why);
        }
        self.check_write_target(&mut self.export_request()?).err()
    }

    /// What a pick of the target's default preset writes: its id where removing `preset` would leave another one in
    /// charge (a user config that names one) or leave the choice open, else `None`, which removes it. Reads the user
    /// config: call it on a click.
    pub(crate) fn default_preset_pick(&self) -> Option<String> {
        let user_names_one = || {
            // Read raw: a user config that needs cleaning fails the engine's strict load.
            let text = std::fs::read_to_string(self.user_config.as_deref()?).ok()?;
            let table: toml::Table = text.trim_start_matches('\u{feff}').parse().ok()?;
            table.contains_key("preset").then_some(())
        };
        (self.choice_open(ChoiceId::Preset) || user_names_one().is_some())
            .then(|| default_preset_for(self.type_target()).to_string())
    }

    /// Note PV, **Use the default**: take the text at `path` out of `sdc.toml`, one undo step.
    pub fn use_default(&mut self, path: &[String]) {
        // Not `edit`: the other faces of a cube have text of their own, which nobody asked to remove.
        self.record_doc_edit("Use the default", None, true, |p, _| p.remove_written(path));
    }

    /// Pick the project's preset (`None`: the target's default), one undo step, re-planned. Note NC5 (P1): the step
    /// queues a `PresetPin` follow-up with each colour texture's landed requested pair, read at the click even while a
    /// plan is out (one with no pairs too: it marks the step as a switch, `requeue_pins`); an earlier switch's unsettled
    /// pins no longer apply and are held, for an Undo back to that switch.
    pub fn set_preset(&mut self, id: Option<String>) {
        if self.project.as_ref().is_none_or(ProjectDoc::read_only) {
            return;
        }
        let pairs: Vec<_> = self
            .items
            .iter()
            .filter_map(|i| {
                let p = &i.job.as_ref()?.profile;
                (p.subtype.category() == engine::config::Category::Color).then(|| {
                    let (format, tag) = fields::requested_pair(p);
                    (i.key.clone(), format, tag)
                })
            })
            .collect();
        let earlier = self.take_pins();
        self.pin_note = None;
        let key = self.follow_id("preset");
        let pin = history::Follow::PresetPin {
            step: key.clone(),
            preset: id.clone(),
            pairs,
        };
        self.follow.push((pin, key.clone()));
        let pushes = self.history.pushes;
        self.edit_docs("Preset", Some(key.clone()), true, move |p, _| {
            p.set_preset(id.as_deref())
        });
        if self.history.pushes == pushes {
            // No step (the same preset): no plan settles to write these pins, and the earlier switch still stands.
            self.follow.retain(|(_, k)| *k != key);
            self.follow.extend(earlier);
            // Its file can be back since the plan that missed it (Note PV).
            if self.choice_open(ChoiceId::Preset) {
                self.replan();
            }
        } else {
            self.held_pins.extend(earlier);
        }
    }

    pub fn set_target(&mut self, t: Target) {
        self.set_target_id(t.into());
    }

    /// Id of a successful plan, including a command's custom target.
    pub(crate) fn target_id(&self) -> engine::target_file::TargetId {
        self.target_rules
            .as_ref()
            .map_or_else(|| self.target.into(), |r| r.id.clone())
    }

    /// The Mode the documents give now (`engine::api::resolve_batch`): `target` is the landed plan's. Behind a plan that is
    /// out it reads the user config and the presets, so ask on a click. `None`: they can't be read just now.
    pub(crate) fn mode_now(&self) -> Option<engine::target_file::TargetId> {
        if let Some(doc) = self.project.as_ref().filter(|p| p.target_text().is_some()) {
            return doc.target_text()?.parse().ok();
        }
        let landed = !self.full_plan_pending() && !self.plan_failed;
        if landed {
            return Some(self.target_id());
        }
        let (registry, project, user) = (self.project.as_ref()).and_then(|p| self.rdo_layers(p))?;
        let preset = engine::api::usable_preset(&registry, None, Some(&project), user.as_ref());
        let chain = preset.and_then(|id| registry.chain(&id).ok());
        let of_preset = || chain?.iter().rev().find_map(|p| p.target);
        if let Some(id) = user.and_then(|u| u.target) {
            return Some(id);
        }
        Some(of_preset().unwrap_or(Target::Cs).into())
    }

    /// Pick the project's Archive size in one undo step.
    pub fn set_rdo(&mut self, level: RdoLevel) {
        let Some(project) = self.project.as_ref().filter(|p| !p.read_only()) else {
            return;
        };
        let value = if level.is_off() && self.rdo_set_below_project(project) == Some(false) {
            None
        } else {
            Some(level)
        };
        if project.blocked(&["defaults", "encoder", "rdo"]) {
            self.status_line = file_tables::BLOCKED.into();
            return;
        }
        self.edit("Archive size", move |p| p.set_rdo_default(value));
    }

    fn rdo_set_below_project(&self, project: &ProjectDoc) -> Option<bool> {
        let (registry, project, user) = self.rdo_layers(project)?;
        engine::rdo::set_below_project(&registry, self.target, Some(&project), user.as_ref()).ok()
    }

    fn rdo_layers(
        &self,
        project: &ProjectDoc,
    ) -> Option<(PresetRegistry, ConfigFile, Option<ConfigFile>)> {
        let user = match self.user_config.as_deref() {
            Some(path) if path.try_exists().ok()? => {
                let text = std::fs::read_to_string(path).ok()?;
                let file = path.display().to_string();
                Some(ConfigFile::read(&text, &file, Origin::User).ok()?.0)
            }
            _ => None,
        };
        let mut registry = PresetRegistry::builtin().ok()?;
        registry.add_user(self.user_presets.as_deref(), &[]).ok()?;
        Some((registry, project.config().ok()?, user))
    }

    fn read_inherited_rdo(&self) -> Option<InheritedRdo> {
        let (registry, project, user) = self.rdo_layers(self.project.as_ref()?)?;
        let preset = engine::api::usable_preset(&registry, None, Some(&project), user.as_ref());
        let chain = registry
            .chain(
                preset
                    .as_deref()
                    .unwrap_or_else(|| default_preset_for(self.target)),
            )
            .ok()?;
        let read_level = |patch: &serde_json::Value| {
            let key = patch.pointer("/encoder/rdo")?.as_str()?;
            fields::RDO_LEVELS
                .into_iter()
                .find_map(|(level, id, _)| (key == id).then_some(level))
        };

        let mut from_user = false;
        let mut from_preset = false;
        let mut levels = Subtype::ALL.iter().map(|subtype| {
            if let Some(level) = user.as_ref().and_then(|user| {
                user.subtypes
                    .get(subtype)
                    .and_then(read_level)
                    .or_else(|| read_level(&user.defaults))
            }) {
                from_user = true;
                return level;
            }
            if let Some(level) = PresetRegistry::layers_of(&chain, *subtype)
                .iter()
                .rev()
                .find_map(|(_, patch)| read_level(patch))
            {
                from_preset = true;
                return level;
            }
            RdoLevel::Off
        });
        let first = levels.next()?;
        let mut uniform = true;
        // Visit every subtype to collect sources, even after two levels differ.
        for level in levels {
            uniform &= level == first;
        }
        let source = match (from_user, from_preset) {
            (true, true) => "from user config and preset",
            (true, false) => "from user config",
            (false, true) => "from preset",
            (false, false) => return None,
        };
        Some(InheritedRdo {
            level: uniform.then_some(first),
            source,
        })
    }

    /// Note JI6: remove unmatched `[files]` entries (ones that name no file in the checked mode) in one undo step, and
    /// plan again.
    pub fn remove_unmatched_keys(&mut self, keys: &[String]) {
        let label = match keys.len() {
            0 => return,
            1 => "Remove entry".to_string(),
            n => format!("Remove {n} entries"),
        };
        let keys = keys.to_vec();
        self.edit_docs(&label, None, true, move |p, s| {
            for k in &keys {
                p.remove_file_entry(k);
            }
            s.prune_auto_recipes(p, false);
        });
    }

    /// The engine can't use `sdc.toml` (Note PV): nothing is planned, edited, saved or exported.
    pub fn toml_unusable(&self) -> bool {
        self.project.as_ref().is_some_and(ProjectDoc::read_only)
    }

    pub fn is_dirty(&self) -> bool {
        self.needs_write()
    }

    pub(crate) fn project_user_dirty(&self) -> bool {
        self.project.as_ref().is_some_and(ProjectDoc::user_dirty)
    }

    /// The user's changes since the last save, those that make `sdc.toml` unusable included.
    pub fn unsaved(&self) -> bool {
        self.project_user_dirty()
            || self
                .sets_doc
                .as_ref()
                .is_some_and(crate::sets_doc::SetsDoc::user_dirty)
    }

    /// Note IO1: the load dropped removed PGPatcher keys that no Save has written. Not the user's edit, so `unsaved`
    /// and the close prompt ignore it.
    pub fn migration_pending(&self) -> bool {
        self.sets_doc
            .as_ref()
            .is_some_and(crate::sets_doc::SetsDoc::migration_pending)
    }

    /// Whether Save has something to write for the user: their unsaved edits, or a pending migration.
    pub fn save_pending(&self) -> bool {
        self.unsaved() || self.migration_pending()
    }

    pub fn needs_write(&self) -> bool {
        self.project.as_ref().is_some_and(ProjectDoc::is_dirty)
            || self
                .sets_doc
                .as_ref()
                .is_some_and(crate::sets_doc::SetsDoc::is_dirty)
    }

    pub fn write_project_now(&mut self) {
        let _ = self.save();
    }

    /// The unsaved documents as `(file, text)`, for the panic hook's recovery files (Note AR).
    pub fn recovery_snapshot(&self) -> Vec<(std::path::PathBuf, String)> {
        let mut out = vec![];
        // Note FI4: automatic types alone are recorded again on the next plan, so a restore never offers them.
        if !self.unsaved() {
            return out;
        }
        if let Some(p) = self
            .project
            .as_ref()
            .filter(|p| p.is_dirty() || p.user_dirty())
        {
            out.push((p.path().to_path_buf(), p.text()));
        }
        // A files-only user edit needs the recorded types and their ownership listing together on restore.
        if let Some(s) = self
            .sets_doc
            .as_ref()
            .filter(|s| (s.is_dirty() || s.user_dirty()) && !s.read_only())
        {
            out.push((s.path().to_path_buf(), s.text()));
        }
        out
    }

    /// [`Self::recovery_snapshot`] when a document changed since the last call, else `None` (audit item 11: the
    /// app refreshes the panic hook's copy only then).
    pub fn recovery_changed(&mut self) -> Option<Vec<(std::path::PathBuf, String)>> {
        let key = (
            self.project
                .as_ref()
                .map(|p| (p.rev(), p.is_dirty(), self.unsaved())),
            self.sets_doc
                .as_ref()
                .map(|s| (s.rev(), s.is_dirty(), s.read_only())),
        );
        if self.recovery_key == Some(key) {
            return None;
        }
        self.recovery_key = Some(key);
        Some(self.recovery_snapshot())
    }

    /// Raise the dialog for a failed save of `kind`; the error text names the file.
    fn save_failed(&mut self, kind: DocKind, e: &SaveError) {
        self.dialog = Some(match e {
            SaveError::ChangedOnDisk if self.rename_unsaved().unwrap_or(true) => {
                Dialog::RenameConflict
            }
            SaveError::ChangedOnDisk => Dialog::ExternalChange(kind),
            // Note FC10 (item 27): a Problems row with `Clear read-only flag`, not a dead-end dialog.
            SaveError::ReadOnlyFlag => {
                self.refresh_read_only_flags();
                self.status_line = format!("{} is read-only: not saved", kind.file());
                self.open_problems(None);
                return;
            }
            SaveError::ReadOnly if kind == DocKind::SdcToml => {
                let p = self.project.as_ref();
                let why = p.and_then(|p| p.error()).unwrap_or_default();
                let then = if p.is_some_and(ProjectDoc::is_dirty) {
                    "Use Undo to take back the edit that caused it, then save."
                } else {
                    "Fix sdc.toml first: it is reloaded when you come back to this window, and your unsaved edits stay. Then save."
                };
                Dialog::Error(format!("Nothing was saved: {why}\n{then}"))
            }
            e => Dialog::Error(format!("{}: {e}", kind.file())),
        });
    }

    /// Note FC10 (item 27): which project files have the read-only flag; a change rebuilds Problems. Stats two files,
    /// so it runs with the banner (open, reload, save), never per frame (ui-rules 9.4).
    fn refresh_read_only_flags(&mut self) {
        let now: Vec<PathBuf> = [
            self.project.as_ref().map(|p| p.path()),
            self.sets_doc.as_ref().map(|s| s.path()),
        ]
        .into_iter()
        .flatten()
        .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.permissions().readonly()))
        .map(|p| p.to_path_buf())
        .collect();
        if now != self.read_only_flags {
            self.read_only_flags = now;
            self.invalidate_views();
            // Note FP5 (T31): Review's cached check follows the flag, or Export stays disabled after it is cleared.
            let unwritable = self.also_toml_unwritable();
            if let Some(r) = self.review.as_mut() {
                r.toml_unwritable = unwritable;
            }
        }
    }

    /// Clear the read-only flag on this project's settings or sets file (FC10). Reload only
    /// to retry a load error on this file while idle, with no unsaved changes (VD7).
    pub fn clear_read_only_flag(&mut self, path: &std::path::Path) -> Result<(), String> {
        if self.saves_nothing() {
            return Err(export_mode::SAVES_NOTHING.into());
        }
        let rejected = if let Some(p) = self.project.as_ref().filter(|p| p.path() == path) {
            p.read_only()
        } else if let Some(s) = self.sets_doc.as_ref().filter(|s| s.path() == path) {
            s.read_only()
        } else {
            return Err(format!("{} is not this project's file", path.display()));
        };
        let fail = |e: std::io::Error| format!("{}: {e}", path.display());
        let mut perm = std::fs::metadata(path).map_err(fail)?.permissions();
        #[allow(
            clippy::permissions_set_readonly_false,
            reason = "the Clear read-only flag command (Note FC10) clears the flag on this project's sdc.toml or sdc-project.toml so Save can write it again; the path was checked above to be one of the open project's documents"
        )]
        perm.set_readonly(false);
        std::fs::set_permissions(path, perm).map_err(fail)?;
        self.refresh_banner();
        if self.unsaved() {
            self.status_line = "Read-only flag cleared: Save to write your changes".into();
        } else if !rejected || self.busy() || self.export.in_flight() || self.export_queued() {
            // A permissions change is no request to reload or revoke the export's approvals (VD7).
            let cleared = "Read-only flag cleared";
            self.status_line = cleared.into();
            self.messages.notify(messages::Severity::Info, cleared);
        } else {
            self.reload_documents();
        }
        Ok(())
    }

    /// Note FC10 (T8): `Remove aliases from {id}`. Drops the `suffix_aliases` table of the user preset file `file`
    /// (comments and order kept), then plans again so the preset loads. Only a file in the user presets folder.
    pub fn remove_preset_aliases(&mut self, file: &std::path::Path) -> Result<(), String> {
        let inside = self
            .user_presets
            .as_deref()
            .is_some_and(|d| file.parent() == Some(d));
        if !inside {
            return Err(format!(
                "{} is not in the user presets folder",
                file.display()
            ));
        }
        if self.export.running.is_some() {
            return Err(also::EXPORT_RUNNING.into());
        }
        let fail = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
        // One read gives the text edited and the hash the write is bound to (spec C12).
        let bytes = std::fs::read(file).map_err(|e| fail(&e))?;
        let sha256 = engine::publish::sha256_hex(&bytes);
        let text = String::from_utf8(bytes).map_err(|e| fail(&e))?;
        let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| fail(&e))?;
        doc.remove("suffix_aliases");
        let claim = engine::publish::Claim {
            approved_sha256: Some(&sha256),
            ..Default::default()
        };
        let read = engine::publish::Observation::Present {
            sha256: sha256.clone(),
        };
        // shortcut: FS-T1 R1 - a write to the preset after publish's re-check and before its move is replaced (spec
        // §3.7 R1); Windows has no replace-if-unchanged.
        let out = presets::written_like(&text, &doc.to_string());
        match engine::publish::publish(file, out.as_bytes(), &claim, Some(read)) {
            Ok(engine::publish::Outcome::Done { .. }) => {}
            Ok(engine::publish::Outcome::NotWritten(nw)) => {
                return Err(crate::project::refusal_text(
                    &nw,
                    "changed on disk while its aliases were being removed; not written",
                ))
            }
            // `publish` names the file.
            Err(e) => return Err(e.to_string()),
        }
        self.replan();
        Ok(())
    }

    /// Show `text` as a banner that survives every rebuild until [`AppModel::dismiss_kept_banner`].
    pub fn keep_banner(&mut self, text: String) {
        self.kept_banner = Some(text);
        self.refresh_banner();
    }

    pub fn dismiss_kept_banner(&mut self) {
        self.kept_banner = None;
        self.refresh_banner();
    }

    /// Rebuild the banner from both files: `sdc.toml`'s read-only reason and `sdc-project.toml`'s (P8).
    pub fn refresh_banner(&mut self) {
        self.refresh_read_only_flags();
        let mut lines = Vec::new();
        lines.extend(self.kept_banner.clone());
        // Note FC1 (AM14): a missing preset is a Problems row that blocks the export, not a banner.
        // Note FB5: a crash's recovery file is restored on open and needs no banner, except beside a document that
        // is read-only (it cannot take the edits, so the file stays and the banner names it).
        let project = self.project.as_ref().filter(|p| p.read_only()).map(|p| {
            (
                read_only_banner(p, !self.items.is_empty()),
                p.path().to_path_buf(),
                p.text(),
            )
        });
        if let Some((error, path, text)) = project {
            lines.extend(error);
            lines.extend(self.held_recovery_note(path, &text, crate::project::not_toml));
        }
        let sets = self.sets_doc.as_ref().filter(|s| s.read_only()).map(|s| {
            (
                s.error().map(|e| {
                    format!("{e} — sets and PBR JSON settings are read-only until it is fixed and reloaded")
                }),
                s.path().to_path_buf(),
                s.text(),
            )
        });
        if let Some((error, path, text)) = sets {
            lines.extend(error);
            lines.extend(self.held_recovery_note(path, &text, crate::sets_doc::unrestorable));
        }
        // Note FB8: a line that names a code goes to the log as the engine wrote it, once per appearance; the banner
        // itself carries the words only.
        for l in lines.iter().filter(|l| !self.banner_logged.contains(l)) {
            if let Some(c) = code_text::first_code(l) {
                use engine::codes::Severity as S;
                let severity = match c.severity() {
                    S::Info => messages::Severity::Info,
                    S::Warning | S::Blocking => messages::Severity::Warning,
                    S::Error => messages::Severity::Error,
                };
                self.messages.log(severity, l.clone());
            }
        }
        self.banner = if lines.is_empty() {
            None
        } else {
            let shown: Vec<_> = lines.iter().map(|l| code_text::banner_line(l)).collect();
            Some(shown.join("\n"))
        };
        self.banner_logged = lines;
    }

    /// The banner line for the read-only document at `path`, whose text is `text`, recording the hash of the recovery
    /// it names as the document's hold (Note NP2). With no line the hold stays: a refresh that could not see the named
    /// file (another program holds it) must not drop it, or the reload after the fix skips it and the next Save deletes
    /// it.
    fn held_recovery_note(
        &mut self,
        path: PathBuf,
        text: &str,
        refused: fn(&str) -> Option<String>,
    ) -> Option<String> {
        let held = self.held_recovery.get(&path).map(String::as_str);
        let (line, sha256) = crate::crash_log::recovery_note(&path, text, held, refused)?;
        self.held_recovery.insert(path, sha256);
        Some(line)
    }

    /// Reload both documents from disk (the banner's Reload), then plan once.
    /// The banner's Reload: at once when nothing is unsaved, else ask first (`Dialog::ReloadUnsaved`).
    pub fn request_reload(&mut self) {
        if self.unsaved() {
            self.dialog = Some(Dialog::ReloadUnsaved);
        } else {
            self.reload_documents();
        }
    }

    pub fn reload_documents(&mut self) {
        self.reload_both(true);
    }

    /// **Don't save** on a close: the edits go, restored crash edits too, and nothing is planned while the window may
    /// still close. A plan can correct the project by itself (`settle_types`), and the close would ask about that.
    pub(crate) fn drop_edits_to_close(&mut self) {
        self.read_both_again(false);
        self.stop_planning();
        // Not its line about an `sdc.toml` that can't be used.
        self.status_line.clear();
        self.plan_if_kept = true;
    }

    /// Plans what `drop_edits_to_close` read once the window stays open after all (the NIF question, Note KO2). Called
    /// in each frame with no close under way.
    pub(crate) fn window_kept(&mut self) {
        if self.dialog.is_none() {
            // No question is left that could give the form back, and only a failed Save left without answering it.
            // While a close the user approved waits for the export, its later questions can still keep the window.
            if self.after_export != Some(AfterExport::Close) && !self.close_ready {
                let form = self.displaced.take();
                if std::mem::take(&mut self.save_failed_at_close) {
                    self.dialog = form;
                }
            }
            if std::mem::take(&mut self.plan_if_kept) {
                self.replan();
            }
        }
    }

    /// A rename or a copy checklist is about the documents being dropped.
    fn drop_covered_forms(&mut self) {
        if self.covered_form_of_documents().is_some() {
            self.displaced = None;
        }
    }

    /// The name of the covered form that goes when the documents are read again, for the close question to say.
    pub(crate) fn covered_form_of_documents(&self) -> Option<&'static str> {
        match self.displaced {
            Some(Dialog::Rename(_)) => Some("Rename"),
            Some(Dialog::CopySettings { .. }) => Some("Copy settings"),
            Some(Dialog::CopySetJson { .. }) => Some("JSON settings"),
            _ => None,
        }
    }

    /// The finishers still use the original documents. Checking the disk target alone
    /// misses both a crash restore and changes between that check and the reload (TX3).
    fn reload_held(&mut self, from_save: bool) -> bool {
        if !self.export.in_flight() {
            return false;
        }
        self.export.approvals.clear();
        self.drop_queued_overwrite("Reload was requested");
        let retry = if from_save {
            "Wait for the export to end, then save again"
        } else {
            "Reload after the export ends"
        };
        self.status_line = retry.into();
        self.messages.notify(messages::Severity::Info, retry);
        true
    }

    fn reload_both(&mut self, restore: bool) {
        if self.reload_held(!restore) {
            self.dialog = None;
            return;
        }
        self.read_both_again(restore);
        self.replan();
    }

    /// Reads both project files again, without a plan of them. `restore`: bring back crash edits, as an open does. Each
    /// file has its own, and one older than its file stays out.
    fn read_both_again(&mut self, restore: bool) {
        self.drop_queued_overwrite(dropped::RELOADED);
        self.dialog = None;
        // K4, K5: Review and an export queued behind a plan belong to the documents being dropped.
        self.close_review();
        self.export_after_plan = false;
        self.queued_intent = None;
        self.disarm_write();
        self.continue_after_plan = None;
        self.reread_toml();
        if let Some(s) = self.sets_doc.as_mut() {
            s.reload();
            let path = s.path().to_path_buf();
            self.end_recovery_rights(&path);
        }
        self.drop_saved_later_note();
        self.clear_history();
        if restore {
            self.apply_recovery();
        }
        self.prune_recipe_marks();
        self.refresh_target_mod();
        self.say_dropped_pgp_keys();
        self.refresh_banner();
        self.load_profile_readers();
    }

    fn prune_recipe_marks(&mut self) {
        if let (Some(p), Some(s)) = (&self.project, &mut self.sets_doc) {
            s.prune_auto_recipes(p, true);
        }
    }

    fn reread_toml(&mut self) {
        self.hand_edit_waiting = false;
        if let Some(p) = self.project.as_mut() {
            p.reload();
            let path = p.path().to_path_buf();
            self.end_recovery_rights(&path);
        }
        self.drop_covered_forms();
        // FS-C44: the JSON a running export holds was made from the text before (Note SH5).
        self.export.approvals.clear();
        self.reset_type_follow();
        self.drop_follow_ups();
        self.drop_undo_note();
        self.forget_set_moves();
        // Fuzz-8: a reload is a fresh read, as an open; the text read is switched again.
        self.reset_fuzz_switch();
    }

    /// Note NW8, after every reload of `sdc.toml`, which every follow-up writes and whose edits queue them (a project-only
    /// reload drops just recipes): what the dropped edits queued for the next plan must not write onto the
    /// document just read. A queued preset pin, held or not, outlives the reload when the switch it belongs to is the
    /// preset that document holds (the switch was saved).
    fn drop_follow_ups(&mut self) {
        let mut pins = self.take_pins();
        pins.append(&mut self.held_pins);
        self.follow.clear();
        self.reencode_follow = None;
        let saved = self.project.as_ref().and_then(|p| p.preset());
        self.follow.extend(pins.into_iter().filter(
            |(f, _)| matches!(f, history::Follow::PresetPin { preset, .. } if *preset == saved),
        ));
    }

    /// Note IO1: one Messages line for the removed PGPatcher keys the project's last load dropped from memory.
    fn say_dropped_pgp_keys(&mut self) {
        let keys = self
            .sets_doc
            .as_mut()
            .map(crate::sets_doc::SetsDoc::take_dropped_keys)
            .unwrap_or_default();
        if !keys.is_empty() {
            self.messages.notify(
                messages::Severity::Info,
                format!(
                    "sdc-project.toml: dropped {} (removed in PGPatcher 2.5.0)",
                    keys.join(", ")
                ),
            );
        }
    }

    /// Whether both project files hold a part of an unsaved rename: the input names and the Also export opt-outs are in
    /// `sdc.toml`, and the ids that go with them in `sdc-project.toml`.
    // shortcut: a change of the one beside any change of the sets counts, made by a rename or not; compare the ids if the
    // question for both files comes up too often.
    fn rename_unsaved(&self) -> Result<bool, SaveError> {
        let (Some(p), Some(s)) = (self.project.as_ref(), self.sets_doc.as_ref()) else {
            return Ok(false);
        };
        if !p.names_unsaved() {
            return Ok(false);
        }
        if s.sets_unsaved() {
            return Ok(true);
        }
        self.old_ids_on_disk(s)
    }

    /// Whether another program has put into `sdc-project.toml` what names a set by an id that an unsaved rename takes from
    /// it, also where the new id has an entry and what is there couldn't follow. The rename itself changed nothing in `s`
    /// then, since the set had nothing there. An error says why the file can't be read: then nobody knows.
    fn old_ids_on_disk(&self, s: &crate::sets_doc::SetsDoc) -> Result<bool, SaveError> {
        let Some(root) = self.root.as_ref().filter(|_| s.changed_on_disk()) else {
            return Ok(false);
        };
        let Some(ids) = self.ids_renamed_since_save() else {
            // Recovery may have restored aliases before this session has a plan to compare.
            return Ok(true);
        };
        if ids.is_empty() {
            return Ok(false);
        }
        let mut disk = crate::sets_doc::SetsDoc::open(root);
        if let Some(why) = disk.error() {
            return Err(SaveError::Io(why.into()));
        }
        let was = disk.text();
        // To names no set can have, so each move of something shows.
        let away = |(n, id)| (id, format!("<{n}>"));
        disk.retarget_autos(&ids.into_iter().enumerate().map(away).collect::<Vec<_>>());
        Ok(disk.text() != was)
    }

    /// The ids of the sets that have another one now than under the names `sdc.toml` was saved with.
    fn ids_renamed_since_save(&self) -> Option<Vec<String>> {
        use engine::sets::fold_id;
        let names = |text: &str| ProjectDoc::from_snapshot(text).map(|p| p.read_as_all());
        let project = self.project.as_ref()?;
        let saved = names(project.saved_text())?;
        if saved == project.read_as_all() {
            return Some(vec![]);
        }
        // Newest first: each step's state on the far side, and its moves towards the present.
        type Moves = crate::sets_doc::SetMoves;
        let since = |steps: &mut dyn Iterator<Item = (&history::Snapshot, (Moves, Moves))>| {
            let mut moves = vec![];
            for (state, m) in steps {
                moves.push(m);
                if names(&state.sdc_toml).as_ref() == Some(&saved) {
                    return Some(moves);
                }
            }
            None
        };
        let (undo, redo) = (
            self.history.undo.iter().rev(),
            self.history.redo.iter().rev(),
        );
        let steps =
            since(&mut undo.map(|c| (&c.before, (c.set_moves.clone(), c.set_left.clone()))))
                .or_else(|| {
                    let back = |c: &history::Command| {
                        // Saved after the step, a set that stayed has its old id, and the id it was merged into.
                        let mut left = input_name::reversed(&c.set_left);
                        left.extend(c.set_left.iter().cloned());
                        (input_name::reversed(&c.set_moves), left)
                    };
                    since(&mut redo.map(|c| (&c.after, back(c))))
                });
        // By the folded id a set has after each step, the one it was saved under.
        let mut saved_as: HashMap<String, String> = HashMap::new();
        // Those whose settings stayed: what another window adds under them is not to be left alone either.
        let mut left = vec![];
        for (moves, stayed) in steps.unwrap_or_default().into_iter().rev() {
            left.extend(
                stayed
                    .into_iter()
                    .map(|(from, _)| saved_as.get(&fold_id(&from)).cloned().unwrap_or(from)),
            );
            let step: Vec<_> = moves
                .into_iter()
                .map(|(from, to)| {
                    (
                        fold_id(&to),
                        saved_as.remove(&fold_id(&from)).unwrap_or(from),
                    )
                })
                .collect();
            saved_as.extend(step);
        }
        saved_as.retain(|now, was| *now != fold_id(was));
        // Also by the names alone: a restored rename's step carries no moves, and a reload drops the steps.
        let mut ids: Vec<String> = saved_as.into_values().chain(left).collect();
        ids.extend(self.ids_renamed_by_inputs()?);
        ids.sort_unstable();
        ids.dedup();
        Some(ids)
    }

    /// Note TE5. A split or merge can displace a saved id even when one part still uses it.
    fn ids_renamed_by_inputs(&self) -> Option<Vec<String>> {
        let saved = ProjectDoc::from_snapshot(self.project.as_ref()?.saved_text())?;
        let group = |p| self.regrouped(p, self.sets_doc.as_ref(), &[]).ok();
        let was = group(Some(&saved))?;
        let now = group(self.project.as_ref())?;
        let now: HashMap<&[usize], &str> = (now.auto.iter())
            .map(|(id, set)| (set.members.as_slice(), id.as_str()))
            .collect();
        Some(
            was.auto
                .iter()
                .filter(|(id, set)| {
                    now.get(set.members.as_slice())
                        .is_none_or(|to| !engine::sets::same_id(to, id))
                })
                .map(|(id, _)| id.clone())
                .collect(),
        )
    }

    /// What keeps a save of such a rename from writing both files, asked before it writes one (Note PZ9).
    fn rename_stopped(&self, overwrite: bool) -> Option<SaveError> {
        let (p, s) = (self.project.as_ref()?, self.sets_doc.as_ref()?);
        let changed = !overwrite && (p.changed_on_disk() || s.changed_on_disk());
        let e = match changed {
            true => SaveError::ChangedOnDisk,
            // `sdc.toml` is written first, so it stops the save itself. A file that broke under the question for both
            // takes no overwrite.
            false => s.write_off().or_else(|| {
                let root = self.root.as_ref().filter(|_| s.changed_on_disk())?;
                let disk = crate::sets_doc::SetsDoc::open(root);
                disk.error().map(|why| SaveError::Io(why.into()))
            })?,
        };
        match self.rename_unsaved() {
            Ok(unsaved) => unsaved.then_some(e),
            Err(why) => Some(why),
        }
    }

    /// Save pending edits to `sdc.toml`, then persist any pending sets text, including an automatic listing.
    /// Return the first write error and show its dialog. With an unusable `sdc.toml` neither is written, nor a crash
    /// recovery dropped (Note PV).
    pub fn save(&mut self) -> Result<(), SaveError> {
        self.save_over(false)
    }

    /// The answer to `Dialog::RenameConflict`, for both files.
    pub fn resolve_rename_conflict(&mut self, overwrite: bool) {
        if overwrite {
            self.dialog = None;
            let _ = self.save_over(true);
        } else {
            // The crash edits of one file alone would part the names and the ids again.
            self.reload_both(false);
        }
    }

    /// [`Self::save`]. `overwrite`: also over what another program wrote to the files. Export mode has nothing to save
    /// (Note PX).
    fn save_over(&mut self, overwrite: bool) -> Result<(), SaveError> {
        if self.saves_nothing() {
            return Ok(());
        }
        let pending = self.project.as_ref().is_some_and(ProjectDoc::needs_save)
            || self
                .sets_doc
                .as_ref()
                .is_some_and(crate::sets_doc::SetsDoc::needs_save);
        if pending {
            self.refuse_unusable_save()?;
            if let Some(e) = self.rename_stopped(overwrite) {
                self.save_failed(DocKind::Project, &e);
                return Err(e);
            }
        }
        let user_save = self.unsaved();
        let type_alpha = self.project.as_ref().and_then(|p| p.type_alpha_edit);
        let mut wrote = false;
        if let Some(p) = self.project.as_mut().filter(|p| p.needs_save()) {
            if let Err(e) = p.save(overwrite) {
                self.save_failed(DocKind::SdcToml, &e);
                return Err(e);
            }
            // Wave 2 #3: only a user's save holds the recovered edits, so only it drops the recovery files.
            let path = p.path().to_path_buf();
            self.discard_saved_recovery(&path);
            wrote = true;
        }
        if let Some(s) = self.sets_doc.as_mut().filter(|s| s.needs_save()) {
            if let Err(e) = s.save(overwrite) {
                if let Some(p) = self.project.as_mut() {
                    p.type_alpha_edit = type_alpha;
                }
                self.save_failed(DocKind::Project, &e);
                return Err(e);
            }
            let path = s.path().to_path_buf();
            self.discard_saved_recovery(&path);
            wrote = true;
        }
        if wrote {
            self.drop_saved_later_note();
            self.saved_set_moves();
            self.refresh_banner();
            if user_save {
                self.messages.notify(messages::Severity::Info, "Saved");
            }
        }
        if !self.needs_write() {
            self.never_saved = false;
        }
        Ok(())
    }

    /// `Err`, with its dialog, while the engine can't use `sdc.toml`.
    fn refuse_unusable_save(&mut self) -> Result<(), SaveError> {
        if let Some(p) = self.project.as_mut() {
            p.check();
        }
        if !self.toml_unusable() {
            return Ok(());
        }
        self.save_failed(DocKind::SdcToml, &SaveError::ReadOnly);
        Err(SaveError::ReadOnly)
    }

    /// Test seam: as `apply_recovery` after it has put the recovery at `at` before the user.
    #[cfg(feature = "test-hooks")]
    pub fn offer_recovery(&mut self, at: &Path, sha256: &str) {
        self.offered_recovery.insert(
            (at.to_path_buf(), sha256.to_string()),
            engine::publish::entry_identity(at).ok(),
        );
    }

    /// `crash_log::discard_on_save` for the document at `path`, with its notes logged.
    fn discard_saved_recovery(&mut self, path: &Path) {
        for rec in &self.restored_files {
            let held = self.held_recovery.get(path).map(String::as_str);
            for note in rec.retire_named(path, &self.offered_recovery, held) {
                self.messages.log(messages::Severity::Warning, note);
            }
        }
        let pending = self.recovery_release.remove(path);
        let (notes, retry) =
            crate::crash_log::discard_on_save(path, &self.offered_recovery, pending.as_ref());
        if let Some(sha) = retry {
            self.recovery_release.insert(path.to_owned(), sha);
        }
        for note in notes {
            self.messages.log(messages::Severity::Warning, note);
        }
        self.retire_gone_recoveries(Some(path));
    }

    /// Note SH3: the right to remove a recovery ends when it is gone.
    fn retire_gone_recoveries(&mut self, saved: Option<&Path>) {
        // The other document may still need its offer to recognize a rotation (TX2).
        let prefix = saved.map(crate::crash_log::recovery_path);
        self.offered_recovery.retain(|(at, sha256), id| {
            if prefix
                .as_ref()
                .is_some_and(|p| !at.to_string_lossy().starts_with(&*p.to_string_lossy()))
            {
                return true;
            }
            match crate::crash_log::check_text(at, sha256) {
                Ok(true) => !id.is_some_and(|id| {
                    engine::publish::entry_identity(at).is_ok_and(|now| now != id)
                }),
                Ok(false) => false,
                Err(e) => e.kind() != std::io::ErrorKind::NotFound,
            }
        });
    }

    /// Note SH3: the document at `doc` was read again without the recovered edits, so its recoveries are no longer
    /// this window's to remove.
    fn end_recovery_rights(&mut self, doc: &Path) {
        let prefix = crate::crash_log::recovery_path(doc);
        let prefix = prefix.to_string_lossy();
        self.offered_recovery
            .retain(|(at, _), _| !at.to_string_lossy().starts_with(&*prefix));
        self.recovery_release.remove(doc);
        crate::crash_log::forget_written(doc);
    }

    pub fn resolve_external_change(&mut self, which: DocKind, overwrite: bool) {
        self.dialog = None;
        if !overwrite && self.reload_held(true) {
            return;
        }
        if overwrite && (self.saves_nothing() || self.refuse_unusable_save().is_err()) {
            return;
        }
        match which {
            DocKind::SdcToml => {
                let Some(p) = self.project.as_mut() else {
                    return;
                };
                if overwrite {
                    let pending_claim = p.type_alpha_edit.filter(|_| {
                        self.sets_doc
                            .as_ref()
                            .is_some_and(crate::sets_doc::SetsDoc::needs_save)
                    });
                    match p.save(true) {
                        Ok(()) => {
                            // This confirmation writes only sdc.toml. Its ownership listing may still need Save.
                            p.type_alpha_edit = pending_claim;
                            let path = p.path().to_path_buf();
                            self.discard_saved_recovery(&path);
                        }
                        Err(e) => self.save_failed(which, &e),
                    }
                } else {
                    self.reread_toml();
                    self.prune_recipe_marks();
                    // K5: the click was for the edits being dropped.
                    self.drop_waiting_export();
                    self.clear_history();
                    self.refresh_banner();
                    self.replan();
                }
            }
            DocKind::Project => {
                let Some(s) = self.sets_doc.as_mut() else {
                    return;
                };
                if overwrite {
                    match s.save(true) {
                        Ok(()) => {
                            let path = s.path().to_path_buf();
                            self.discard_saved_recovery(&path);
                            self.saved_set_moves();
                        }
                        Err(e) => self.save_failed(which, &e),
                    }
                } else {
                    self.hand_edit_waiting = false;
                    s.reload();
                    let path = s.path().to_path_buf();
                    self.end_recovery_rights(&path);
                    self.drop_covered_forms();
                    self.export.approvals.clear();
                    self.drop_waiting_export();
                    self.reset_cleanup();
                    self.follow
                        .retain(|(f, _)| !matches!(f, history::Follow::Recipe(_)));
                    self.say_dropped_pgp_keys();
                    self.drop_undo_note();
                    self.forget_set_moves();
                    self.history.clear_keeping_switch();
                    self.dismiss_crash_restore();
                    self.prune_recipe_marks();
                    self.refresh_target_mod();
                    self.refresh_banner();
                    self.load_profile_readers();
                    self.replan();
                }
            }
        }
    }

    /// Open `root`, or ask first when unsaved edits would be lost. True when the folder was opened.
    pub fn request_open(&mut self, root: PathBuf) -> bool {
        if self.shell_blocks_open || self.close_ready || self.pack.stops_for_close() {
            self.open_skipped(&root, "the window is busy");
            false
        } else if self.dialog.is_some() || self.picker.busy() {
            self.open_skipped(&root, "a dialog is open");
            false
        } else if self.export.running.is_some() {
            self.dialog = Some(Dialog::ExportRunning(AfterExport::Open(root)));
            false
        } else if self.unsaved() {
            self.dialog = Some(Dialog::OpenUnsaved(root));
            false
        } else {
            self.open_folder(root);
            true
        }
    }

    /// The folder a dropped path stands for: a folder is itself, a file is the folder holding it (M3a spec §5.1).
    pub fn drop_folder(path: &std::path::Path) -> Option<PathBuf> {
        if path.is_dir() {
            Some(path.to_path_buf())
        } else if path.is_file() {
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(PathBuf::from)
        } else {
            None
        }
    }

    /// Files or folders dropped on the window: the first one that names a folder is opened through `request_open`,
    /// so unsaved edits and a running export still ask. True when a folder was opened.
    pub fn dropped(&mut self, paths: &[PathBuf]) -> bool {
        match paths.iter().find_map(|p| Self::drop_folder(p)) {
            Some(root) => self.request_open(root),
            None => false,
        }
    }

    /// `dropped` for a drop that the window has not committed its fields for.
    pub(crate) fn want_dropped(&mut self, paths: &[PathBuf]) {
        if let Some(root) = paths.iter().find_map(|p| Self::drop_folder(p)) {
            self.want_folder(root);
        } else if let Some(path) = paths.first() {
            self.open_skipped(path, "the dropped path could not be read");
        }
    }

    pub(crate) fn open_skipped(&mut self, path: &std::path::Path, why: &str) {
        self.messages.notify(
            messages::Severity::Warning,
            format!("Did not open {} because {why}.", path.display()),
        );
    }

    fn want_folder(&mut self, root: PathBuf) {
        self.cancel_wanted("another folder was requested");
        self.wanted_folder = Some(root);
    }

    pub(crate) fn cancel_wanted(&mut self, why: &str) {
        if let Some(root) = self.wanted_folder.take() {
            self.open_skipped(&root, why);
        }
    }

    fn cancel_opens(&mut self, why: &str) {
        self.cancel_wanted(why);
        self.cancel_recent_open(why);
        if let Some(AfterExport::Open(root)) = self
            .after_export
            .take_if(|a| matches!(a, AfterExport::Open(_)))
        {
            self.open_skipped(&root, why);
        }
    }

    /// Whether `open_wanted` has a folder to open.
    pub(crate) fn folder_wanted(&self) -> bool {
        self.wanted_folder.is_some()
    }

    /// Opens the wanted folder through `request_open`. The window calls it after its fields committed.
    pub fn open_wanted(&mut self) {
        if self.after_export == Some(AfterExport::Close) {
            self.cancel_wanted("the window was asked to close");
        } else if let Some(root) = self.wanted_folder.take() {
            self.request_open(root);
        }
    }

    /// The answer to `Dialog::OpenUnsaved`, once its folder has answered (`answer_open_unsaved`): save (opening only if that succeeded) or drop the edits, then open.
    pub fn resolve_open_unsaved(&mut self, root: PathBuf, save: bool) {
        self.dialog = None;
        // Audit 08f-1: an export started while the question was up; opening now would drop its JSON. Ask to stop
        // it first, as Open does; the question comes back once it has ended.
        if self.export.running.is_some() {
            self.dialog = Some(Dialog::ExportRunning(AfterExport::Open(root)));
            return;
        }
        if save {
            if self.save().is_err() {
                return;
            }
        } else {
            if let Some(p) = self.project.as_mut() {
                p.reload();
                self.drop_undo_note();
                self.clear_history();
            }
            if let Some(s) = self.sets_doc.as_mut() {
                s.reload();
                self.drop_undo_note();
                self.clear_history();
            }
        }
        self.open_folder(root);
    }

    /// Note RD: the window was asked to close: nothing starts after the running export. Called before anything takes
    /// that export's end.
    pub(crate) fn closing(&mut self) {
        self.picker.interrupt_folder_open();
        self.cancel_opens("the window was asked to close");
        self.drop_queued_overwrite(dropped::CLOSING);
    }

    /// Note SH7: before the poll that takes a job's result on a lost device: nothing waiting may open a folder or
    /// start an export in a window that is never drawn again.
    pub(crate) fn drop_for_lost_device(&mut self) {
        self.closing();
        drop(self.picker.take());
        self.drop_waiting_export();
        self.after_export = None;
    }

    pub fn request_close(&mut self) -> bool {
        self.closing();
        if self.export.running.is_some() {
            self.ask_close(Dialog::ExportRunning(AfterExport::Close));
            false
        } else if self.pack_blocks_close() {
            false
        } else if self.unsaved() {
            self.ask_close(Dialog::CloseUnsaved);
            false
        } else {
            true
        }
    }

    /// Note RN3: the last close question, true when it holds the close. Not part of `request_close`: the app asks about
    /// the NIF edit after that. `yes` is the answer taken at the start of this close check.
    pub(crate) fn preset_holds_close(&mut self, yes: Option<presets::DraftContent>) -> bool {
        let unsaved = self.unsaved_preset();
        // Not `==`: a `nan` in the draft never equals itself.
        let said = matches!((&unsaved, &yes), (Some(a), Some(b)) if a.0 == b.0 && presets::same_table(&a.1, &b.1));
        let held = unsaved.is_some() && !said;
        if held {
            self.ask_close(Dialog::PresetUnsaved);
        }
        held
    }

    /// Raises a close question; a form with typed or ticked input that it covers waits for [`Self::keep_open`].
    pub(crate) fn ask_close(&mut self, question: Dialog) {
        if matches!(
            self.dialog,
            Some(
                Dialog::Rename(_)
                    | Dialog::Pack
                    | Dialog::CopySettings { .. }
                    | Dialog::CopySetJson { .. }
                    | Dialog::MakeMarker
            )
        ) {
            self.displaced = self.dialog.take();
        }
        self.dialog = Some(question);
    }

    /// The answer to a close question that keeps the window.
    pub(crate) fn keep_open(&mut self) {
        self.dialog = self.displaced.take();
    }

    /// The answer **Close without saving** to `Dialog::PresetUnsaved`. The draft stays until the window is gone.
    pub(crate) fn approve_preset_close(&mut self) {
        self.dialog = None;
        self.preset_close_yes = self.unsaved_preset();
    }

    fn unsaved_preset(&self) -> Option<presets::DraftContent> {
        self.presets.as_ref()?.unsaved_content()
    }
}

/// Write and hash the image created by Duplicate.
///
/// The copy is staged beside `path` and published whole, so a failed read leaves nothing at `path`; a name taken
/// meanwhile is `AlreadyExists` and the file there is untouched.
fn write_copy(input: impl std::io::Read, path: &Path) -> std::io::Result<String> {
    engine::publish::publish_stream(path, input)?
        .ok_or_else(|| std::io::ErrorKind::AlreadyExists.into())
}

/// Redo Duplicate only while the original destination is free.
fn copy_again(cf: &history::CreatedFile) -> Result<String, String> {
    std::fs::File::open(&cf.source)
        .and_then(|input| write_copy(input, &cf.path))
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                format!("{} already exists, so redo does not copy over it. Move or delete it, then redo.", cf.path.display())
            } else {
                format!("could not copy {} again: {e}", cf.source.display())
            }
        })
}

pub fn export_finished_text(result: &export::ExportResult) -> String {
    format!("Export finished: {}", export::result_line(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sets_doc::HashTable;
    use engine::sets::OutputKey;
    use std::fmt::Write as _;
    use std::path::Path;

    pub(super) fn bare_model() -> AppModel {
        let session = Arc::new(Session::new().expect("an encoder session"));
        AppModel::new(GuiSettings::default(), None, session)
    }

    fn waiting_hand_edit(root: &Path) -> AppModel {
        let mut m = bare_model();
        let file = root.join("sdc.toml");
        std::fs::write(&file, "target = \"vanilla\"\n").unwrap();
        m.open_folder(root.to_owned());
        assert!(m.wait_idle(Duration::from_secs(30)));
        m.export.finish_after_nif = true;
        std::fs::write(&file, "target = \"cs\"\n# another window\n").unwrap();
        m.check_sources();
        assert!(m.hand_edit_waiting);
        m
    }

    #[test]
    fn clearing_a_flag_keeps_review_and_saved_undo() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("sdc.toml");
        std::fs::write(&file, "target = \"cs\"\n").unwrap();
        let mut m = bare_model();
        m.open_folder(root.path().to_owned());
        assert!(m.wait_idle(Duration::from_secs(30)));
        m.set_target(Target::Vanilla);
        assert!(m.wait_idle(Duration::from_secs(30)));
        m.save().unwrap();
        m.open_review();
        assert!(m.wait_idle(Duration::from_secs(30)));
        assert!(m.can_undo() && m.review.is_some() && !m.unsaved());
        for unrelated in [None, Some("Settings were not read".to_owned())] {
            m.kept_banner = unrelated;
            let mut permissions = std::fs::metadata(&file).unwrap().permissions();
            permissions.set_readonly(true);
            std::fs::set_permissions(&file, permissions).unwrap();
            m.refresh_banner();
            m.clear_read_only_flag(&file).unwrap();
            assert_eq!(
                (m.can_undo(), m.review.is_some(), m.full_plan_pending()),
                (true, true, false)
            );
            assert_eq!(m.status_line, "Read-only flag cleared");
        }
    }

    #[test]
    fn clearing_a_flag_retries_a_rejected_file_only_when_idle() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("sdc-project.toml");
        std::fs::write(&file, "[[broken\n").unwrap();
        let mut m = bare_model();
        m.open_folder(root.path().to_owned());
        assert!(m.wait_idle(Duration::from_secs(30)));
        assert!(m.banner.is_some() && !m.unsaved());
        std::fs::write(&file, "[project]\n").unwrap();
        let clear = |m: &mut AppModel| {
            let mut permissions = std::fs::metadata(&file).unwrap().permissions();
            permissions.set_readonly(true);
            std::fs::set_permissions(&file, permissions).unwrap();
            m.refresh_banner();
            m.clear_read_only_flag(&file).unwrap();
        };
        m.export_after_plan = true;
        m.queued_intent = Some(ExportIntent {
            approvals: [("b".into(), ("b.dds".into(), "cd".into()))].into(),
            scope: None,
            revision: 0,
            nif_approvals: Approvals::new(),
        });
        m.export.approvals = [("a".into(), ("a.json".into(), "ab".into()))].into();
        clear(&mut m);
        assert_eq!(
            (
                m.export_queued(),
                m.queued_intent.is_some(),
                m.export.approvals.len()
            ),
            (true, true, 1)
        );
        assert_eq!(m.status_line, "Read-only flag cleared");
        m.export_after_plan = false;
        m.queued_intent = None;
        m.export.approvals.clear();
        m.votes_pending = Some((m.votes_gen, false));
        clear(&mut m);
        assert!(m.sets_doc.as_ref().unwrap().read_only());
        m.votes_pending = None;
        clear(&mut m);
        assert!(m.wait_idle(Duration::from_secs(30)));
        assert!(m.banner.is_none() && !m.sets_doc.unwrap().read_only());
    }

    #[test]
    fn clearing_a_flag_preserves_a_running_exports_approvals() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("sdc.toml");
        std::fs::write(&file, "target = \"cs\"\n").unwrap();
        let mut m = bare_model();
        m.open_folder(root.path().to_owned());
        assert!(m.wait_idle(Duration::from_secs(30)));
        m.save().unwrap();
        let mut permissions = std::fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&file, permissions).unwrap();
        m.refresh_banner();
        assert!(m.banner.is_none() && !m.unsaved());
        m.export.running = Some(Default::default());
        m.export.approvals = [("a".into(), ("a.json".into(), "ab".into()))].into();
        m.export.queued = Some(ExportIntent {
            approvals: [("b".into(), ("b.dds".into(), "cd".into()))].into(),
            scope: None,
            revision: 0,
            nif_approvals: Approvals::new(),
        });
        m.clear_read_only_flag(&file).unwrap();
        assert!(!std::fs::metadata(&file).unwrap().permissions().readonly());
        assert_eq!(
            (
                m.status_line.as_str(),
                m.export.approvals.len(),
                m.export.queued_overwrite()
            ),
            ("Read-only flag cleared", 1, Some(1))
        );
    }

    #[test]
    fn a_waiting_hand_edit_keeps_polling_after_the_nif_result() {
        let root = tempfile::tempdir().unwrap();
        let mut m = waiting_hand_edit(root.path());
        assert!(!m.busy());
        m.nif_export_result(Default::default());
        assert!(m.busy(), "the app needs another poll");
        assert!(m.wait_idle(Duration::from_secs(30)));
        assert!(m.project.unwrap().text().contains("another window"));
    }

    #[test]
    fn a_waiting_hand_edit_stays_out_of_the_next_folder() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let mut m = waiting_hand_edit(root.path());
        let file = other.path().join("sdc.toml");
        std::fs::write(&file, "# opened\n").unwrap();
        let sets = other.path().join("sdc-project.toml");
        crate::crash_log::write_recovery_one(&sets, "[project]\njson_name = \"restored\"\n")
            .unwrap();
        m.open_folder(other.path().to_owned());
        assert!(m.can_undo());
        std::fs::write(file, "# changed after opening\n").unwrap();
        m.poll();
        assert_eq!(m.undo_label(), Some("Restore crash edits"));
    }

    #[test]
    fn a_waiting_hand_edit_ends_on_cancel_open() {
        let root = tempfile::tempdir().unwrap();
        let mut m = bare_model();
        let file = root.path().join("sdc.toml");
        std::fs::write(&file, "# opened\n").unwrap();
        m.open_folder(root.path().to_owned());
        m.export.finish_after_nif = true;
        std::fs::write(file, "# another window\n").unwrap();
        assert!(!m.take_hand_edit() && m.hand_edit_waiting);
        m.cancel_open();
        assert!(m.root.is_none() && !m.hand_edit_waiting);
    }

    #[test]
    fn a_waiting_hand_edit_ends_on_reload() {
        for which in [None, Some(DocKind::Project), Some(DocKind::SdcToml)] {
            let root = tempfile::tempdir().unwrap();
            let mut m = waiting_hand_edit(root.path());
            m.nif_export_result(Default::default());
            if let Some(doc) = which {
                m.resolve_external_change(doc, false);
            } else {
                m.reload_documents();
            }
            assert!(!m.hand_edit_waiting, "{which:?}");
        }
    }

    #[test]
    fn a_cancelled_first_open_leaves_no_recorded_readers() {
        let folder = reader_folder();
        let mut m = bare_model();
        m.hold_plan_results = true;
        m.defer_profile_answers = true;
        m.open_folder(folder.path().to_owned());
        let start = Instant::now();
        while !m.profiles_landed() {
            assert!(start.elapsed() < Duration::from_secs(30));
            std::thread::yield_now();
        }
        assert_eq!((m.left_profiles.len(), m.left_jsons.len()), (1, 1));
        m.cancel_open();
        assert!(m.root.is_none());
        assert!(m.left_profiles.is_empty() && m.left_jsons.is_empty());
    }

    fn reader_folder() -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("reader.json");
        std::fs::write(&path, "{}").unwrap();
        let path = history::record_key(&path);
        let text = format!(
            "[project.xpmf_sha256]\n'{path}' = 'a'\n[project.pgp_json_sha256]\n'{path}' = 'b'\n"
        );
        std::fs::write(folder.path().join("sdc-project.toml"), text).unwrap();
        folder
    }

    #[test]
    fn a_new_folder_waits_without_the_previous_recorded_readers() {
        let a = reader_folder();
        let b = reader_folder();
        let mut m = bare_model();
        m.defer_profile_answers = true;
        m.open_folder(a.path().to_owned());
        assert!(m.wait_idle(Duration::from_secs(60)));
        assert_eq!((m.left_profiles.len(), m.left_jsons.len()), (1, 1));
        m.open_folder(b.path().to_owned());
        assert!(m.profile_look.is_some());
        assert!(m.left_profiles.is_empty() && m.left_jsons.is_empty());
        assert!(m.wait_idle(Duration::from_secs(60)));
        assert_eq!((m.left_profiles.len(), m.left_jsons.len()), (1, 1));
        m.reload_documents();
        assert!(m.left_profiles.is_empty() && m.left_jsons.is_empty());
    }

    #[test]
    fn reloading_stops_the_dds_workers_and_leaves_a_fresh_token() {
        let mut m = bare_model();
        let old = m.dds_thumbs_cancel.clone();
        m.reload_changed();
        assert!(old.is_cancelled());
        assert!(!m.dds_thumbs_cancel.is_cancelled());
    }

    #[test]
    fn late_dds_error_after_reload() {
        check_late_dds_reply(false, false);
    }

    #[test]
    fn late_dds_image_after_reload() {
        check_late_dds_reply(false, true);
    }

    #[test]
    fn late_dds_error_after_folder_switch() {
        check_late_dds_reply(true, false);
    }

    #[test]
    fn late_dds_image_after_folder_switch() {
        check_late_dds_reply(true, true);
    }

    fn check_late_dds_reply(switch: bool, valid: bool) {
        use engine::config::Format;
        use engine::dds::{dds_bytes, DdsDesc, ResolvedHeader};

        let dir = tempfile::tempdir().unwrap();
        // Both roots see the same path and stamp.
        let folder = dir.path().join("nested");
        std::fs::create_dir(&folder).unwrap();
        let path = folder.join("tile.dds");
        let desc = DdsDesc {
            width: 4,
            height: 4,
            format: Format::Bc1,
            srgb: false,
            header: ResolvedHeader::Legacy,
        };
        let bytes = if valid {
            dds_bytes(&desc, &[vec![0; 8]]).unwrap()
        } else {
            b"invalid".to_vec()
        };
        std::fs::write(&path, bytes).unwrap();
        let stamp = SourceStamp::of(&path).unwrap();
        let mut m = bare_model();
        m.open_folder(dir.path().to_owned());
        assert!(m.wait_idle(Duration::from_secs(60)));
        let (tx, rx) = channel();
        spawn_dds_thumbs(tx, vec![(path.clone(), stamp)], m.dds_thumbs_cancel.clone());
        let reply = rx.recv().unwrap();
        assert!(matches!(&reply, WorkerMsg::DdsThumb { thumb, .. } if thumb.is_ok() == valid));

        if switch {
            m.open_folder(folder);
        } else {
            m.reload_changed();
        }
        assert!(m.wait_idle(Duration::from_secs(60)));
        // Hold back the current worker's replies so only the old one reaches poll.
        let (tx, rx) = channel();
        let _held = std::mem::replace(&mut m.rx, rx);
        m.dds_thumbs.clear();
        m.dds_thumbs_failed.clear();
        m.items.iter_mut().find(|i| i.input == path).unwrap().thumb = None;
        m.dds_thumbs_asked.clear();
        m.request_dds_thumbs();
        assert_eq!(m.dds_thumbs_asked.get(&path), Some(&stamp));
        tx.send(reply).unwrap();
        m.poll();
        assert!(m.dds_thumbs_failed.is_empty());
        assert!(m.dds_thumbs.is_empty());
        assert_eq!(m.dds_thumbs_asked.get(&path), Some(&stamp));
    }

    #[test]
    fn duplicate_preserves_a_file_created_after_the_name_was_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chosen.png");
        std::fs::write(&path, b"foreign").unwrap();
        let result = super::write_copy(&b"image"[..], &path);
        assert_eq!(std::fs::read(&path).unwrap(), b"foreign");
        assert_eq!(
            result.unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
    }

    #[test]
    fn undo_keeps_a_replacement_swapped_in_at_the_end_of_duplicate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("copy.png");
        let (from, to) = (path.clone(), path.with_extension("moved"));
        let _hook = engine::publish::on_after_publish(&path, move || {
            std::fs::rename(&from, &to).unwrap();
            std::fs::write(&from, b"foreign").unwrap();
        });
        let sha256 = write_copy(&b"image"[..], &path).unwrap();
        assert_eq!(
            Some(&sha256),
            history::sha256_of(&path.with_extension("moved")).as_ref()
        );
        let note = sets::discard_copy(&path, &sha256).unwrap();
        assert!(note.contains("kept"), "{note}");
        assert_eq!(std::fs::read(path).unwrap(), b"foreign");
    }

    /// The copy is staged beside its name and published whole: while it is read, and after a read fails, nothing is at
    /// the final name, and no staged file stays.
    #[test]
    fn a_failed_copy_leaves_nothing_at_the_final_name() {
        use std::io::{self, Read};
        struct SecondCallFails<'a>(&'a Path, u8);
        impl Read for SecondCallFails<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.1 += 1;
                if self.1 == 1 {
                    buf[..5].copy_from_slice(b"first");
                    return Ok(5);
                }
                assert!(!self.0.exists(), "a partial file is at the final name");
                Err(io::Error::other("read failed halfway"))
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("partial.png");
        assert!(super::write_copy(SecondCallFails(&path, 0), &path).is_err());
        assert!(!path.exists());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn duplicate_removes_its_partial_file_on_a_read_error() {
        use std::io::{self, Read};
        struct Failed;
        impl Read for Failed {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("read failed halfway"))
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("partial.png");
        let input = b"first bytes".as_slice().chain(Failed);
        assert!(super::write_copy(input, &path).is_err());
        assert!(
            !path.exists(),
            "a failed Duplicate must remove the partial file"
        );
    }

    /// An idle model has nothing in flight, and `wait_idle` returns at once.
    #[test]
    fn an_idle_model_is_idle() {
        let mut m = bare_model();
        assert!(m.wait_idle(Duration::from_secs(1)));
    }

    /// Ruling 3c-40: a missing destination resolves through its nearest existing parent; a read that fails for another
    /// reason than "not found" (here an invalid file name) is indeterminate, and an indeterminate resolution equals
    /// nothing, itself included.
    #[test]
    fn an_indeterminate_destination_never_compares_equal() {
        let d = tempfile::tempdir().unwrap();
        let missing = d.path().join("missing").join("deeper");
        assert_eq!(
            target_mod::resolve_destination(&missing),
            Some(
                d.path()
                    .canonicalize()
                    .unwrap()
                    .join("missing")
                    .join("deeper")
            )
        );
        #[cfg(windows)]
        assert_eq!(
            target_mod::resolve_destination(&d.path().join("bad?name").join("x")),
            None,
            "an invalid name is not \"not found\""
        );
        let unsure = ArmedWrite {
            resolved: None,
            ..bare_model().armed_now(false)
        };
        assert!(
            !unsure.matches_click(&unsure.clone()),
            "two failed reads are not equal"
        );
        let sure = ArmedWrite {
            resolved: Some(d.path().to_path_buf()),
            ..unsure.clone()
        };
        assert!(sure.matches_click(&sure.clone()));
        assert!(!sure.matches_click(&unsure) && !unsure.matches_click(&sure));
    }

    #[test]
    fn a_whole_view_restores_its_caller_on_return_and_unwind() {
        let m = AppModel::placeholder(Default::default());
        let nested = m.with_whole_view(|| {
            m.with_whole_view(|| ());
            m.whole_view.get()
        });
        assert!(nested, "nested read ended the outer whole view");
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            m.with_whole_view(|| panic!("interrupted read"));
        }));
        assert!(!m.whole_view.get(), "unwind left whole view active");
    }

    #[test]
    fn unreadable_normal_snapshots_protect_the_key() {
        let write = crate::project::AutoWrite {
            key: "a_n.png".into(),
            table: "a_n.png".into(),
            field: "subtype",
            value: serde_json::json!("normal"),
            only_if: None,
        };
        for (files, sets) in [("[", ""), ("", "[")] {
            let protected = std::panic::catch_unwind(|| {
                normal_follow::protected_normals(
                    files,
                    &Default::default(),
                    sets,
                    std::slice::from_ref(&write),
                    &Default::default(),
                    &[write.key.clone()].into(),
                    false,
                )
            });
            assert!(
                protected.is_ok_and(|keys| keys.contains(&write.key)),
                "invalid snapshot must protect {}",
                write.key
            );
        }
    }

    #[test]
    fn a_settled_recorder_builds_its_normal_facts_once() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("textures");
        std::fs::create_dir(&root).unwrap();
        let normal = image::RgbImage::from_pixel(16, 16, image::Rgb([128, 128, 255]));
        let mut files = String::new();
        let mut sets = String::from("[project.auto_normal]\n");
        for i in 0..2_048 {
            let key = format!("rock{i}_n.png");
            let _ = write!(files, "[files.'{key}']\nsubtype = 'pbr_normal'\n");
            let _ = writeln!(sets, "'{key}' = 'pbr_normal'");
            if i < 16 {
                normal.save(root.join(key)).unwrap();
            }
        }
        sets.push_str("\n[[sets]]\nid = 'rock0'\nshader = 'pbr'\n");
        std::fs::write(root.join("sdc.toml"), files).unwrap();
        std::fs::write(root.join("sdc-project.toml"), sets).unwrap();
        let mut m = bare_model();
        m.open_folder(root);
        assert!(m.wait_idle(Duration::from_secs(60)));
        assert_eq!(m.sets_doc.as_ref().unwrap().auto_normal().len(), 2_048);
        let candidates = sets::views(&m);
        assert_eq!(candidates.len(), 16);
        assert!(candidates.iter().all(|v| v
            .shader
            .as_ref()
            .is_some_and(|p| p.bakes_any_tangent())
            && matches!(
                v.slots.get(&sets::SlotKind::Normal),
                Some(sets::SlotFill::Own { .. })
            )));
        let counts = || {
            [
                crate::sets_doc::AUTO_NORMAL_READS.get(),
                crate::project::key_walks(),
                sets::LOCK_MAP_BUILDS.get(),
            ]
        };
        let before = counts();
        assert!(
            !m.record_auto_decisions(),
            "every normal already has its recorded type"
        );
        let after = counts();
        let builds: [usize; 3] = std::array::from_fn(|i| after[i] - before[i]);
        assert_eq!(
            builds,
            [1, 1, 1],
            "auto_normal reads, [files] walks and lock maps in one recorder pass"
        );

        // The next pass has a listed plain normal to promote under the same PBR pick.
        let key = "rock0_n.png";
        let sets = m.sets_doc.as_mut().unwrap();
        let mut listing = sets.auto_normal();
        listing.insert(key.into(), "normal".into());
        sets.set_auto_normal(&listing);
        m.project
            .as_mut()
            .unwrap()
            .set_file_value(key, "subtype", &serde_json::json!("normal"));
        let reads = crate::sets_doc::AUTO_NORMAL_READS.get();
        assert!(m.record_auto_decisions());
        assert_eq!(
            crate::sets_doc::AUTO_NORMAL_READS.get() - reads,
            1,
            "verifying the write reuses the listing"
        );
        assert_eq!(
            m.sets_doc.as_ref().unwrap().auto_normal_word(key),
            Some("pbr_normal")
        );
        assert_eq!(
            m.project.as_ref().unwrap().file_value(key, "subtype"),
            Some(serde_json::json!("pbr_normal"))
        );
        assert!(m.wait_idle(Duration::from_secs(60)));
    }

    /// An opened, planned project on `cs`: a PBR set whose `_rmaos` is packed (rock01, with a prefix, so its outputs
    /// are explicit), a plain set with an output name (leaf) and a plain set that mirrors its source (moss).
    fn packed_named_model(dir: &Path) -> AppModel {
        let r = dir.join("textures/landscape");
        std::fs::create_dir_all(&r).unwrap();
        let rgb = |x: u32, y: u32| image::Rgb([(x * 4) as u8, (y * 4) as u8, 90u8]);
        for n in ["rock01.png", "leaf.png", "moss.png"] {
            image::RgbImage::from_fn(64, 64, rgb)
                .save(r.join(n))
                .unwrap();
        }
        image::RgbImage::from_pixel(64, 64, image::Rgb([128, 128, 255]))
            .save(r.join("rock01_normal.png"))
            .unwrap();
        for (n, v) in [("rock01_roughness.png", 120u8), ("rock01_ao.png", 200)] {
            image::GrayImage::from_fn(64, 64, |x, _| image::Luma([v.wrapping_add(x as u8)]))
                .save(r.join(n))
                .unwrap();
        }
        let export = dir.join("export");
        let settings = GuiSettings {
            export_folder: Some(export.clone()),
            ..GuiSettings::default()
        };
        let mut m = AppModel::new(settings, None, Arc::new(Session::new().unwrap()));
        m.accept = AcceptSuggestions::None;
        m.open_folder(dir.join("textures"));
        assert!(m.wait_idle(Duration::from_secs(60)));
        m.set_export_folder(export);
        m.decide("landscape/rock01.png", Answer::Subtype(Subtype::PbrAlbedo));
        m.decide(
            "landscape/rock01_normal.png",
            Answer::Subtype(Subtype::PbrNormal),
        );
        // Note HJ2: `leaf` is vanilla, which `set_output_name` refuses now; an old project holds the name in its file.
        m.edit_docs("Seed output name", None, true, |_, d| {
            d.set_output_name("landscape/leaf", Some("maple"))
        });
        assert!(m.wait_idle(Duration::from_secs(60)));
        assert_eq!(m.target, Target::Cs);
        m
    }

    #[test]
    fn a_warm_assign_menu_copies_no_skipped_set_ids() {
        use crate::project::SKIPPED_IDS_COPIED;
        let d = tempfile::tempdir().unwrap();
        let mut m = packed_named_model(d.path());
        m.set_also_settings(|c| c.skip = (0..3000).map(|n| format!("sets/{n}")).collect());
        assert!(m.wait_idle(Duration::from_secs(60)));
        let menu = || m.slot_menu("landscape/rock01", sets::SlotKind::Diffuse);
        assert!(menu()
            .iter()
            .any(|e| matches!(e.action, bulk::MenuAction::SlotLink { .. })));
        SKIPPED_IDS_COPIED.set(0);
        assert_eq!(m.also_config().skip.len(), 3000);
        assert_eq!(
            SKIPPED_IDS_COPIED.get(),
            3000,
            "the probe observes a whole configuration copy"
        );
        menu();
        assert_eq!(
            SKIPPED_IDS_COPIED.get(),
            3000,
            "a cache hit copied skip entries"
        );
    }

    #[test]
    fn also_skipped_copies_no_skipped_set_ids() {
        use crate::project::SKIPPED_IDS_COPIED;
        let d = tempfile::tempdir().unwrap();
        let mut m = packed_named_model(d.path());
        m.set_also_settings(|c| c.skip = (0..3000).map(|n| format!("sets/{n}")).collect());
        assert!(m.wait_idle(Duration::from_secs(60)));
        SKIPPED_IDS_COPIED.set(0);
        assert!(m.also_skipped("sets/7"));
        assert!(!m.also_skipped("sets/9999"));
        assert_eq!(
            SKIPPED_IDS_COPIED.get(),
            0,
            "also_skipped copied the skip list"
        );
    }

    /// Catches folder names taken from a copy of the whole `[export]` configuration.
    #[test]
    fn working_out_the_also_folders_again_copies_no_skipped_set_ids() {
        use crate::project::SKIPPED_IDS_COPIED;
        let d = tempfile::tempdir().unwrap();
        let mut m = packed_named_model(d.path());
        m.set_also_settings(|c| c.skip = (0..3000).map(|n| format!("sets/{n}")).collect());
        m.set_also_tick(engine::presets::AlsoTarget::Vanilla, true);
        assert!(m.wait_idle(Duration::from_secs(60)));
        assert_eq!(m.output_memo().also.len(), 2, "guard: PBR and Vanilla");
        m.project.as_mut().unwrap().set_file_value(
            "landscape/leaf.png",
            "format",
            &serde_json::json!("bc7"),
        );
        let stale = !m.output_root_memo.borrow().as_ref().unwrap().current(&m);
        assert!(stale, "guard: the edit asks for the folders again");
        SKIPPED_IDS_COPIED.set(0);
        assert_eq!(m.output_memo().also.len(), 2);
        assert_eq!(SKIPPED_IDS_COPIED.get(), 0);
    }

    #[test]
    fn also_skipped_reads_the_default_for_a_read_only_project() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("sdc.toml"), "not [valid toml").unwrap();
        let mut m = bare_model();
        m.open_folder(d.path().to_path_buf());
        assert!(m.wait_idle(Duration::from_secs(60)));
        assert!(m.project.as_ref().is_some_and(|p| p.read_only()));
        assert!(!m.also_skipped("sets/7"));
        assert!(m.recipe_set().is_none());
        assert!(!m.has_recipe_set());
    }

    #[test]
    fn reselecting_the_same_folder_changes_the_pick_key() {
        let d = tempfile::tempdir().unwrap();
        let mut m = packed_named_model(d.path());
        let before = m.pick_key();
        m.set_export_folder(m.export_root());
        assert!(!m.inputs_unsettled());
        assert!(
            before != m.pick_key(),
            "reselecting the folder must invalidate the row cache"
        );
    }

    #[test]
    fn terminal_failure_with_equal_inputs_changes_the_pick_key() {
        let d = tempfile::tempdir().unwrap();
        let mut m = packed_named_model(d.path());
        m.set_export_folder(m.export_root());
        let pending = m.pick_key();
        m.handle(WorkerMsg::Planned {
            generation: m.generation,
            result: Err(PlanFailure {
                message: "failed".into(),
                exit_code: 3,
            }),
        });
        assert!(!m.inputs_unsettled() && !m.full_plan_pending());
        assert!(
            pending != m.pick_key(),
            "terminal failure must invalidate the row cache"
        );
        assert_eq!(m.pick_waits_cached(), Some(sets::PICK_PLAN_AGAIN));
    }

    #[test]
    fn packed_entry_owners_follow_display_order_without_scanning() {
        let d = tempfile::tempdir().unwrap();
        let m = packed_named_model(d.path());
        let mut views = (*sets::views(&m)).clone();
        let packed = m
            .items
            .iter()
            .find(|i| {
                matches!(
                    sets::item_output_key(&views, i),
                    Some(OutputKey::Packed { .. })
                )
            })
            .unwrap();
        let mut first = views
            .iter()
            .find(|v| v.members.contains(&packed.key))
            .unwrap()
            .clone();
        first.id = "first".into();
        views.insert(0, first);
        let owners = sets::packed_owners(&views);
        for item in &m.items {
            assert_eq!(
                sets::item_output_key_in(&owners, item),
                sets::item_output_key(&views, item)
            );
        }
        assert!(
            matches!(sets::item_output_key_in(&owners, packed), Some(OutputKey::Packed { set, .. }) if set == "first")
        );
        views.retain(|v| !v.members.contains(&packed.key));
        assert_eq!(
            sets::item_output_key_in(&sets::packed_owners(&views), packed),
            None
        );
        assert_eq!(sets::item_output_key(&views, packed), None);
        assert!(sets::OWNER_SCANS.get() > 0);
        sets::OWNER_SCANS.set(0);
        assert!(!pbr_export::json_entries(&m).is_empty());
        assert!(!pbr_export::prepare(&m).unwrap().entries.is_empty());
        assert_eq!(sets::OWNER_SCANS.get(), 0);
    }

    /// Final fix I1: the indexed `engine_inputs` and `output_candidates` equal the linear scans they replaced, on a
    /// project with a packed output, explicit (prefix) outputs, a named set and mirrored outputs.
    #[test]
    fn engine_inputs_equal_the_linear_scan() {
        let d = tempfile::tempdir().unwrap();
        let m = packed_named_model(d.path());
        let views = sets::views(&m);
        let candidates = sets::output_candidates(&m, &views);
        assert!(
            candidates
                .iter()
                .any(|(_, k, _)| matches!(k, OutputKey::Packed { .. })),
            "a packed candidate: {candidates:?}"
        );
        assert!(
            candidates
                .iter()
                .any(|(_, k, _)| matches!(k, OutputKey::File(_))),
            "a file candidate"
        );
        assert!(
            !sets::output_name_paths(&m, &views).is_empty(),
            "a named set"
        );
        assert_eq!(candidates, sets::linear::output_candidates(&m, &views));
        let inputs = sets::engine_inputs(&m);
        assert!(
            inputs.1.len() > candidates.len(),
            "named and explicit paths: {inputs:?}"
        );
        assert_eq!(inputs, sets::linear::engine_inputs(&m));
    }

    /// Note HG: the linear twin handles record paths as `engine_inputs` does: a mapped file and a mapped packed output.
    #[test]
    fn the_linear_twin_follows_records_too() {
        use crate::sets_doc::TxstMap;
        let d = tempfile::tempdir().unwrap();
        let mut m = packed_named_model(d.path());
        let r = d.path().join("textures/landscape");
        let rgb = |x: u32, y: u32| image::Rgb([(x * 4) as u8, (y * 4) as u8, 90u8]);
        image::RgbImage::from_fn(64, 64, rgb)
            .save(r.join("q.png"))
            .unwrap();
        image::GrayImage::from_fn(64, 64, |x, _| image::Luma([x as u8]))
            .save(r.join("q_roughness.png"))
            .unwrap();
        m.replan();
        assert!(m.wait_idle(Duration::from_secs(60)));
        m.set_shader(
            "landscape/q",
            Some(engine::shader::Shader::AdvancedSkin.into()),
        );
        assert!(m.wait_idle(Duration::from_secs(60)));
        let rec = |slots: &[(u8, &str)]| TxstMap {
            slots: slots.iter().map(|(n, p)| (*n, p.to_string())).collect(),
            ..TxstMap::default()
        };
        m.map_record(
            "landscape/moss",
            rec(&[(1, "textures/landscape/moss_new.dds")]),
        )
        .unwrap();
        m.map_record("landscape/q", rec(&[(6, "textures/landscape/z_rfaos.dds")]))
            .unwrap();
        assert!(m.wait_idle(Duration::from_secs(60)));
        let inputs = sets::engine_inputs(&m);
        assert_eq!(
            inputs.1.get(&OutputKey::File("landscape/moss.png".into())),
            Some(&PathBuf::from("textures/landscape/moss_new.dds")),
            "{inputs:?}"
        );
        assert_eq!(
            inputs.1.get(&OutputKey::Packed {
                set: "landscape/q".into(),
                suffix: "rfaos".into()
            }),
            Some(&PathBuf::from("textures/landscape/z_rfaos.dds")),
            "{inputs:?}"
        );
        assert_eq!(inputs, sets::linear::engine_inputs(&m));
    }

    /// A bulk edit must pay only for the full build, without indexing the sets for a discarded splice.
    #[test]
    fn a_splice_of_more_than_32_sets_builds_whole() {
        let d = tempfile::tempdir().unwrap();
        let mut m = packed_named_model(d.path());
        let first = m.sets[0].clone();
        m.sets = (0..40)
            .map(|i| SetItem {
                key: format!("{}{i:02}", first.key),
                ..first.clone()
            })
            .collect();
        m.invalidate_views();
        let start = hot_calls(Hot::ShareProbes);
        let fresh = sets::views(&m);
        let full = hot_calls(Hot::ShareProbes) - start;
        for (n, whole) in [(32, false), (33, true)] {
            let scope: BTreeSet<String> = m.sets.iter().take(n).map(|s| s.key.clone()).collect();
            let mut v = (*fresh).clone();
            let builds = m.view_builds.get();
            let start = hot_calls(Hot::ShareProbes);
            sets::splice_views(&m, &mut v, &scope);
            if whole {
                assert_eq!(hot_calls(Hot::ShareProbes) - start, full);
            }
            assert_eq!(m.view_builds.get() - builds, u64::from(whole), "{n} sets");
            assert_eq!(v, *fresh, "{n} sets");
        }
    }

    #[test]
    fn share_chain_view_work_scales_with_the_sets() {
        let work = |n: usize| {
            let d = tempfile::tempdir().unwrap();
            let id = |i| format!("s{i:02}");
            let rgb = image::RgbImage::from_fn(64, 64, |x, y| {
                image::Rgb([(x * 4) as u8, (y * 4) as u8, 90u8])
            });
            for i in 0..n {
                rgb.save(d.path().join(id(i) + ".png")).unwrap();
            }
            image::RgbImage::from_pixel(64, 64, image::Rgb([128u8, 128, 255]))
                .save(d.path().join(id(n - 1) + "_n.png"))
                .unwrap();
            let mut m = bare_model();
            m.open_folder(d.path().to_owned());
            assert!(m.wait_idle(Duration::from_secs(60)));
            let doc = m.sets_doc.as_mut().unwrap();
            for i in 1..n {
                doc.set_borrow(&id(i - 1), 2, Some(&id(i)));
            }
            m.invalidate_views();
            let count = || hot_calls(Hot::ShareProbes);
            let start = count();
            let mut views = (*sets::views(&m)).clone();
            let full = count() - start;
            assert_eq!(views.len(), n);
            let head = views.iter().find(|v| v.id == id(0)).unwrap();
            assert!(head.borrows_slot(2));
            let set = m.sets.iter_mut().find(|s| s.key == head.key).unwrap();
            set.rfaos_inherited = !set.rfaos_inherited;
            let scope = BTreeSet::from([set.key.clone()]);
            let builds = m.view_builds.get();
            let start = count();
            sets::splice_views(&m, &mut views, &scope);
            let splice = count() - start;
            assert_eq!(builds, m.view_builds.get());
            m.invalidate_views();
            assert_eq!(views, *sets::views(&m));
            (full, splice)
        };
        let (a, b) = work(16);
        let (c, d) = work(64);
        eprintln!("16 -> 64 sets: full {a} -> {c}, splice {b} -> {d}");
        assert!(a > 0 && b > 0 && c <= 5 * a && d <= 5 * b);
    }

    /// A partial over one set of a chain of shares rebuilds every borrower, so a long chain builds every view.
    #[test]
    fn a_splice_that_reaches_more_than_32_sets_builds_whole() {
        let d = tempfile::tempdir().unwrap();
        let mut m = packed_named_model(d.path());
        let first = m.sets[0].clone();
        m.sets = (0..40)
            .map(|i| SetItem {
                key: format!("{}{i:02}", first.key),
                ..first.clone()
            })
            .collect();
        m.invalidate_views();
        let ids: Vec<String> = sets::views(&m).iter().map(|v| v.id.clone()).collect();
        let s = m.sets_doc.as_mut().unwrap();
        for pair in ids.windows(2) {
            s.set_borrow(&pair[0], 2, Some(&pair[1]));
        }
        m.invalidate_views();
        let fresh = sets::views(&m);
        let far = fresh.iter().find(|v| v.id == ids[39]).unwrap().key.clone();
        let mut v = (*fresh).clone();
        let builds = m.view_builds.get();
        sets::splice_views(&m, &mut v, &BTreeSet::from([far]));
        assert_eq!(m.view_builds.get() - builds, 1);
        assert_eq!(v, *fresh);
    }

    /// Task 5: a plan request borrows the cached set views, so building it deep-clones none. On a planned `cs` project
    /// (Minor 9): with `engine_inputs` cloning the views again, it fails.
    #[test]
    fn building_the_plan_request_clones_no_set_views() {
        let d = tempfile::tempdir().unwrap();
        let m = packed_named_model(d.path());
        sets::SET_VIEWS_CLONES.with(|c| c.set(0));
        assert!(m.request().is_some_and(|r| !r.output_paths.is_empty()));
        let _ = EngineInputs::of(&m);
        assert_eq!(sets::SET_VIEWS_CLONES.with(|c| c.get()), 0);
    }

    /// Backlog L56: looking one set up borrows the cached views and clones only that set's view.
    #[test]
    fn looking_up_one_set_deep_clones_no_whole_view_list() {
        let d = tempfile::tempdir().unwrap();
        let m = packed_named_model(d.path());
        let v = sets::views(&m);
        let (id, item) = (v[0].id.clone(), v[0].members[0].clone());
        sets::SET_VIEWS_CLONES.with(|c| c.set(0));
        let _ = m.input_name_plan(&id, "textures/x/other");
        let _ = m.set_of_item_probe(&item);
        assert_eq!(sets::SET_VIEWS_CLONES.with(|c| c.get()), 0);
    }

    pub(super) fn panicked(what: &'static str) -> WorkerMsg {
        WorkerMsg::Panicked {
            what,
            message: "boom".into(),
        }
    }

    /// A job whose thread can't start ends its own wait, and the next plan and Export run.
    #[test]
    fn a_plan_whose_thread_cannot_start_ends_its_wait() {
        thread_cannot_start("plan");
    }

    #[test]
    fn a_mesh_read_whose_thread_cannot_start_ends_its_wait() {
        thread_cannot_start("mesh-votes");
    }

    #[test]
    fn a_review_whose_thread_cannot_start_ends_its_wait() {
        thread_cannot_start("currency");
    }

    fn thread_cannot_start(what: &'static str) {
        let wait = Duration::from_secs(60);
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("textures/landscape");
        std::fs::create_dir_all(&root).unwrap();
        image::RgbImage::from_pixel(16, 16, image::Rgb([90, 90, 90]))
            .save(root.join("rock01.png"))
            .unwrap();
        // Any file: the evidence is then read on a thread.
        let db = d.path().join("scan.db");
        std::fs::write(&db, "not a database").unwrap();
        let settings = GuiSettings {
            export_folder: Some(d.path().join("export")),
            ..GuiSettings::default()
        };
        let session = Arc::new(Session::new().expect("an encoder session"));
        let mut m = AppModel::new(settings, None, session);
        m.scan_db = Some(db);
        crate::worker::NO_THREAD.set(Some(what));
        m.open_folder(root);
        assert!(m.wait_idle(wait), "{what}: the plan");
        if what == "currency" {
            m.open_review();
            assert!(m.wait_idle(wait), "{what}: Review");
            m.close_review();
        }
        crate::worker::NO_THREAD.set(None);
        // The failed plan's error is closed, as a user would.
        m.dialog = None;
        m.replan();
        assert!(m.wait_idle(wait), "{what}: the next plan");
        m.set_export_folder(d.path().join("export"));
        assert!(m.wait_idle(wait), "{what}: the export folder");
        m.export_clicked();
        if m.review.is_some() {
            m.export_from_review();
        }
        assert!(m.wait_idle(wait), "{what}: Export");
        assert!(m.export_finished(), "{what}");
        assert!(!m.export.rows.is_empty(), "{what}");
    }

    /// Audit GM-10: mesh evidence that differs on every read never settles; `auto_replans` stops the re-plans
    /// after two rounds, and Export then refuses with "the sets changed while planning".
    #[test]
    fn alternating_mesh_votes_stop_replanning_after_two_rounds() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("textures/landscape");
        std::fs::create_dir_all(&root).unwrap();
        image::RgbImage::from_pixel(16, 16, image::Rgb([90, 90, 90]))
            .save(root.join("rock01.png"))
            .unwrap();
        // Any file: each plan's evidence read then comes as a worker message, which this test replaces.
        let db = d.path().join("scan.db");
        std::fs::write(&db, "not a database").unwrap();
        let settings = GuiSettings {
            export_folder: Some(d.path().join("export")),
            ..GuiSettings::default()
        };
        let session = Arc::new(Session::new().expect("an encoder session"));
        let mut m = AppModel::new(settings, None, session);
        // Note FC1: no High accept, so no recording adds its own plan to the count.
        m.accept = AcceptSuggestions::None;
        m.scan_db = Some(db);
        let start = m.generation;
        m.open_folder(root);
        let (mut flip, mut reads) = (false, 0);
        let end = Instant::now() + Duration::from_secs(120);
        while m.busy() {
            assert!(Instant::now() < end, "the plan never settled");
            let Ok(msg) = m.rx.recv_timeout(Duration::from_millis(50)) else {
                continue;
            };
            let msg = match msg {
                WorkerMsg::MeshVotes { generation, .. } => {
                    flip = !flip;
                    reads += 1;
                    let gras = [if flip { "a" } else { "b" }.to_string()].into();
                    WorkerMsg::MeshVotes {
                        generation,
                        result: Ok(MeshEvidence {
                            gras,
                            ..Default::default()
                        }),
                    }
                }
                other => other,
            };
            // Evidence that differs on every read means the database changed: the next plan reads it again.
            m.votes_read = None;
            m.handle(msg);
        }
        assert_eq!(reads, 3, "one read per plan");
        assert_eq!(m.generation - start, 3, "the first plan and two re-plans");
        m.export_clicked();
        assert!(
            matches!(&m.dialog, Some(Dialog::Error(e)) if e.contains("sets changed while planning")),
            "{:?}",
            m.dialog
        );
    }

    #[test]
    fn busy_after_another_window_finished_reads_the_same_checkpoint_once() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("scan.db");
        let mut m = bare_model();
        m.scan_db = Some(db.clone());
        m.scan_started();
        drop(modscan::store::Store::open(&db).unwrap());
        m.scan_finished(false, false);
        assert!(m.records_unknown());
        let before = (m.votes_gen, m.known_gen);
        for _ in 0..4 {
            m.poll();
        }
        assert!(m.wait_idle(Duration::from_secs(30)));
        assert!(!m.records_unknown());
        assert_eq!((m.votes_gen, m.known_gen), (before.0 + 1, before.1 + 1));
    }

    #[test]
    fn a_scan_warning_waits_for_both_reads_even_if_a_plan_drops_one() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("scan.db");
        let mut m = bare_model();
        m.scan_db = Some(db.clone());
        drop(modscan::store::Store::open(&db).unwrap());
        m.scan_stamp = cs_pbr::stamp(Some(&db), 0);
        m.refresh_mesh_votes(false);
        assert!(m.wait_idle(Duration::from_secs(30)));
        // Another window finished at the same checkpoint before this one reported Busy.
        m.scan_started();
        m.scan_finished(false, false);
        m.reread_once_the_scan_is_whole();
        assert!(m.known_pending && m.votes_pending.is_some());
        let pending = m.records_unknown();
        m.known_paths_landed(m.known_gen, Ok(Default::default()));
        m.drop_pending_votes();
        m.no_plan_lands();
        let dropped = m.records_unknown();
        m.refresh_mesh_votes(true);
        let retried = m.votes_pending.is_some();
        assert!(m.wait_idle(Duration::from_secs(30)));
        assert!(!m.records_unknown());

        m.scan_started();
        m.scan_finished(true, false);
        m.votes_landed(m.votes_gen, Ok(Default::default()));
        let paths_only = m.records_unknown();
        assert!(m.wait_idle(Duration::from_secs(30)));
        assert!(!m.records_unknown());
        assert_eq!([pending, dropped, retried, paths_only], [true; 4]);
    }

    #[test]
    fn removing_an_observed_database_leaves_no_incomplete_scan() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("scan.db");
        let mut m = bare_model();
        m.scan_db = Some(db.clone());
        drop(modscan::store::Store::open(&db).unwrap());
        m.poll();
        assert!(!m.records_unknown());
        std::fs::remove_file(db).unwrap();
        m.poll();
        assert!(!m.records_unknown());
    }

    fn failed_scan_read(table: &str) {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("scan.db");
        let mut m = bare_model();
        m.scan_db = Some(db.clone());
        m.poll();
        let store = modscan::store::Store::open(&db).unwrap();
        // The plugin probe and the other worker can still read the checkpoint.
        store
            .conn()
            .execute_batch(&format!("ALTER TABLE {table} RENAME TO missing"))
            .unwrap();
        drop(store);
        m.poll();
        let reads = (m.votes_gen, m.known_gen);
        let drain = |m: &mut AppModel| {
            while m.votes_pending.is_some() || m.known_pending {
                m.handle(m.rx.recv_timeout(Duration::from_secs(10)).unwrap());
            }
        };
        drain(&mut m);
        assert!(m.messages.entries().any(|e| e.text.contains(table)));
        for _ in 0..4 {
            m.poll();
            assert!(m.records_unknown(), "{table} failed");
        }
        assert_eq!((m.votes_gen, m.known_gen), reads);
        m.cs_pbr.refresh();
        m.poll();
        assert!(m.records_unknown(), "a retry is not a success");
        drain(&mut m);
        assert!(m.records_unknown());
        assert_eq!((m.votes_gen, m.known_gen), (reads.0 + 1, reads.1 + 1));
        let store = modscan::store::Store::open(&db).unwrap();
        store
            .conn()
            .execute_batch(&format!("ALTER TABLE missing RENAME TO {table}"))
            .unwrap();
        drop(store);
        m.poll();
        drain(&mut m);
        assert!(!m.records_unknown());
    }

    #[test]
    fn a_failed_mesh_read_outlasts_a_good_paths_read() {
        failed_scan_read("model_ref");
    }

    #[test]
    fn a_failed_paths_read_outlasts_a_good_mesh_read() {
        failed_scan_read("txst_slot");
    }

    #[test]
    fn our_finished_scan_starts_only_one_pair_of_reads() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("scan.db");
        let mut m = bare_model();
        m.scan_db = Some(db.clone());
        let store = modscan::store::Store::open(&db).unwrap();
        store.conn().execute("INSERT INTO origin(kind, name, root, priority, enabled) VALUES (1, 'a', 'a', 1, 0)", []).unwrap();
        m.poll();
        assert!(m.records_unknown());
        m.scan_started();
        store
            .conn()
            .execute("UPDATE origin SET enabled = 1", [])
            .unwrap();
        drop(store);
        m.scan_finished(true, false);
        let reads = (m.votes_gen, m.known_gen);
        m.poll();
        assert!(m.wait_idle(Duration::from_secs(30)));
        assert!(!m.records_unknown());
        assert_eq!((m.votes_gen, m.known_gen), reads);
    }

    /// Trace-debug 2026-10-22 #4 (Note CW1): a scan that starts while a mesh-evidence read is in flight must not let
    /// that read land the emptied store's votes, alpha and GRAS.
    #[test]
    fn a_scan_start_drops_the_evidence_read_in_flight() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("scan.db");
        std::fs::write(&db, "not a database").unwrap();
        let mut m = bare_model();
        m.scan_db = Some(db);
        m.gras_diffuses = ["keep".to_string()].into();
        m.refresh_mesh_votes(false);
        let read = m.votes_gen;
        assert!(m.votes_pending.is_some(), "a read is in flight");
        m.scan_started();
        // The read ends after `begin_scan`: the store reads empty.
        m.handle(WorkerMsg::MeshVotes {
            generation: read,
            result: Ok(Default::default()),
        });
        assert_eq!(
            m.gras_diffuses,
            ["keep".to_string()].into(),
            "the in-flight read landed empty evidence"
        );
        assert!(m.votes_pending.is_none(), "the pending read still settles");
    }

    /// Note FL6 (final fixes I5, round 2 A): the post-plan read of unchanged inputs lands at once, so the plan's tail
    /// (`finish_plan`, here its queued export) runs before any edit can drop it and nothing greys the panel; a changed
    /// database stamp, or a scan-finished read, goes to the worker and greys it.
    #[test]
    fn a_votes_read_of_unchanged_inputs_does_not_grey_the_panel() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("scan.db");
        std::fs::write(&db, "not a database").unwrap();
        let mut m = bare_model();
        m.scan_db = Some(db.clone());
        m.scan_stamp = cs_pbr::stamp(Some(&db), 0);
        m.refresh_mesh_votes(false);
        assert!(m.plan_wait(), "a scan-finished read greys");
        let read = m.votes_gen;
        m.handle(WorkerMsg::MeshVotes {
            generation: read,
            result: Ok(Default::default()),
        });
        assert!(!m.plan_wait());
        // The plan's own inputs, so `finish_plan` does not plan again first.
        m.last_inputs = Some(EngineInputs::of(&m));
        m.export_after_plan = true;
        m.refresh_mesh_votes(true);
        assert!(!m.export_after_plan, "the plan's tail ran at once");
        assert!(
            !m.votes_pending() && !m.plan_wait(),
            "nothing pends or greys"
        );
        m.export_after_plan = false;
        m.dialog = None;
        std::fs::write(&db, "another database, longer").unwrap();
        m.scan_stamp = cs_pbr::stamp(Some(&db), 0);
        m.refresh_mesh_votes(true);
        assert!(m.plan_wait(), "a changed stamp must grey");
    }

    /// A TruePBR rock set exported once, its PGPatcher JSON edited by hand, a setting changed and a second export run,
    /// which keeps the JSON and lists it; then its row is ticked and Overwrite starts the approved export. The returned
    /// model is mid-export; `run_export` drives it.
    fn hand_edited_json_and_a_second_export(d: &std::path::Path) -> (AppModel, PathBuf) {
        let root = d.join("textures/landscape");
        std::fs::create_dir_all(&root).unwrap();
        image::RgbImage::from_fn(64, 64, |x, y| {
            image::Rgb([(x * 4) as u8, (y * 4) as u8, 90])
        })
        .save(root.join("rock01.png"))
        .unwrap();
        image::RgbImage::from_pixel(64, 64, image::Rgb([128, 128, 255]))
            .save(root.join("rock01_normal.png"))
            .unwrap();
        let settings = GuiSettings {
            export_folder: Some(d.join("export")),
            ..GuiSettings::default()
        };
        let session = Arc::new(Session::new().expect("an encoder session"));
        let mut m = AppModel::new(settings, None, session);
        m.accept = AcceptSuggestions::None;
        m.open_folder(d.join("textures"));
        assert!(m.wait_idle(Duration::from_secs(60)));
        m.set_export_folder(d.join("export"));
        assert!(m.wait_idle(Duration::from_secs(60)));
        m.decide("landscape/rock01.png", Answer::Subtype(Subtype::PbrAlbedo));
        m.decide(
            "landscape/rock01_normal.png",
            Answer::Subtype(Subtype::PbrNormal),
        );
        m.decide(
            "landscape/rock01_normal.png",
            Answer::Green(GreenConvention::Directx),
        );
        assert!(m.wait_idle(Duration::from_secs(60)));
        let export = |m: &mut AppModel| {
            m.export_clicked();
            if m.review.is_some() {
                m.export_from_review();
            }
        };
        export(&mut m);
        assert!(m.wait_idle(Duration::from_secs(120)));
        let p = m
            .export_root()
            .join("PBRNIFPatcher")
            .join(format!("{}.json", pbr_export::json_name(&m)));
        assert!(p.exists(), "{p:?}: {:?}", m.export.notes);
        std::fs::write(&p, "{ \"edited\": true }\n").unwrap();
        m.set_json_value("landscape/rock01", "specular_level", Some(json!(0.06)));
        assert!(m.wait_idle(Duration::from_secs(60)));
        // Spec C9: no Review question; the export keeps the edited JSON and lists it, and the drawer's Overwrite
        // approves it for the hash its row shows.
        export(&mut m);
        assert!(m.wait_idle(Duration::from_secs(120)));
        assert_eq!(m.export.not_written.len(), 1, "{:?}", m.export.not_written);
        m.export.not_written[0].selected = true;
        m.overwrite_not_written().unwrap();
        if m.review.is_some() {
            m.export_from_review();
        }
        assert!(m.export.running.is_some(), "{:?}", m.status_line);
        (m, p)
    }

    /// Handle worker messages until the export has ended; `before_done` runs just before `ExportDone` is handled.
    fn run_export(m: &mut AppModel, before_done: impl FnOnce(&mut AppModel)) {
        let end = Instant::now() + Duration::from_secs(120);
        let mut before_done = Some(before_done);
        while m.export.running.is_some() {
            assert!(Instant::now() < end, "the export never ended");
            let Ok(msg) = m.rx.recv_timeout(Duration::from_millis(50)) else {
                continue;
            };
            if matches!(msg, WorkerMsg::ExportDone(_)) {
                if let Some(f) = before_done.take() {
                    f(m);
                }
            }
            m.handle(msg);
        }
    }

    /// Note FC5 (supersedes N1, #44 and #48's overwrite question), Note LY: a JSON edited again during the approved
    /// export no longer holds the approved bytes at the end: it is kept, listed as not written with a message, and
    /// nothing asks after the export.
    #[test]
    fn a_json_edited_during_the_export_is_kept_and_listed_with_no_dialog() {
        let d = tempfile::tempdir().unwrap();
        let (mut m, p) = hand_edited_json_and_a_second_export(d.path());
        let again = p.clone();
        run_export(&mut m, move |_| {
            std::fs::write(&again, "{ \"edited\": 2 }\n").unwrap();
        });
        assert!(m.dialog.is_none(), "{:?}", m.dialog);
        assert!(std::fs::read_to_string(&p).unwrap().contains("edited"));
        let rows: Vec<_> = m
            .export
            .not_written
            .iter()
            .map(|r| (r.kind.clone(), r.entry.path.clone(), r.entry.reason.clone()))
            .collect();
        let pgp = export::RowKind::Json {
            kind: review::JsonKind::PgPatcher,
        };
        let changed = engine::publish::NotWrittenReason::ChangedSinceApproved;
        assert_eq!(rows, [(pgp, p.clone(), changed)]);
        let toast = format!(
            "PGPatcher JSON not written: {}; see Not written in the Files tab",
            p.display()
        );
        assert!(m.messages.entries().any(|e| e.text == toast));
    }

    /// Task 13: a read-only `sdc-project.toml` and a sidecar that is not JSON say the hash was not recorded (nothing
    /// holds it), and Overwrite from the row still writes the pending hashes: it needs no document. Catches the
    /// writable-document note on a read-only one, and an overwrite that waits for a document it cannot save.
    #[test]
    fn the_read_only_note_says_hash_not_recorded() {
        use crate::sets_doc::{SetsDoc, SideChanges};
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(crate::sets_doc::FILE_NAME), "[[sets]\nbroken").unwrap();
        let mut m = bare_model();
        m.sets_doc = Some(SetsDoc::open(d.path()));
        let doc = m.sets_doc.as_mut().unwrap();
        assert!(doc.read_only(), "guard: the document is read-only");
        let side = doc.sidecar_path();
        std::fs::create_dir_all(side.parent().unwrap()).unwrap();
        std::fs::write(&side, b"{not json").unwrap();
        let written = doc.record_table(
            HashTable::CsPbr,
            &[("a.json".to_string(), "1".to_string())].into(),
            &BTreeSet::new(),
        );
        assert!(
            m.note_side(written, &SideChanges::default()),
            "the document is read-only"
        );
        assert_eq!(
            m.export.notes,
            [SIDECAR_KEPT_READ_ONLY],
            "the exact read-only note"
        );
        assert_eq!(
            SIDECAR_KEPT_READ_ONLY,
            "hash not recorded: _sdc/generated.json could not be read and sdc-project.toml is read-only"
        );
        assert_eq!(std::fs::read(&side).unwrap(), b"{not json");
        m.finish_export_result();
        let [row] = &mut m.export.not_written[..] else {
            panic!("one row: {:?}", m.export.not_written);
        };
        let export::RowKind::Sidecar { pending } = &row.kind else {
            panic!("a sidecar row: {:?}", row.kind);
        };
        assert_eq!(
            pending.tables["cs_pbr_sha256"]["a.json"].as_deref(),
            Some("1")
        );
        row.selected = true;
        m.overwrite_not_written().unwrap();
        let now: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&side).unwrap()).unwrap();
        assert_eq!(now["cs_pbr_sha256"]["a.json"], "1");
    }

    /// A model on a writable project in a temp folder whose `_sdc/generated.json` holds `{}`, with a `Sidecar` row
    /// carried from an earlier export (FS-C57) that lists those bytes and holds the CS PBR records `pending`.
    fn with_carried_row(d: &std::path::Path, pending: &[(&str, &str)]) -> AppModel {
        use crate::sets_doc::{SetsDoc, SideChanges};
        std::fs::write(d.join(crate::sets_doc::FILE_NAME), "[project]\n").unwrap();
        let mut m = bare_model();
        m.sets_doc = Some(SetsDoc::open(d));
        let side = m.sets_doc.as_ref().unwrap().sidecar_path();
        std::fs::create_dir_all(side.parent().unwrap()).unwrap();
        std::fs::write(&side, b"{}").unwrap();
        let table = pending
            .iter()
            .map(|(p, h)| (p.to_string(), Some(h.to_string())))
            .collect();
        m.export.not_written.push(export::NotWrittenRow {
            kind: export::RowKind::Sidecar {
                pending: SideChanges {
                    tables: [("cs_pbr_sha256".to_string(), table)].into(),
                    last_json_sha256: None,
                },
            },
            entry: engine::publish::NotWritten {
                path: side,
                reason: engine::publish::NotWrittenReason::ChangedDuringExport,
                disk_sha256: Some(engine::publish::sha256_hex(b"{}")),
                staged_left: None,
            },
            selected: false,
        });
        m
    }

    #[test]
    fn a_repaired_record_settles_only_a_verified_legacy_removal() {
        use crate::sets_doc::{HashTable, SetsDoc};
        let legacy = if cfg!(windows) {
            r"C:\exp\a.json"
        } else {
            r"/exp\a.json"
        };
        let slash = legacy.replace('\\', "/");
        for other in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join(crate::sets_doc::FILE_NAME);
            std::fs::write(
                &file,
                format!("[project]\ncs_pbr_sha256 = {{ '{legacy}' = 'OLD' }}\n"),
            )
            .unwrap();
            let mut m = bare_model();
            let doc = SetsDoc::open(dir.path());
            let side = doc.sidecar_path();
            m.sets_doc = Some(doc);
            std::fs::create_dir_all(side.parent().unwrap()).unwrap();
            std::fs::write(&side, b"{").unwrap();
            let new = BTreeMap::from([(slash.clone(), "NEW".to_string())]);
            let touched = [slash.clone()].into();
            m.record_run(HashTable::CsPbr, &new, &touched, true);
            let pending = |m: &AppModel| {
                let export::RowKind::Sidecar { pending } = &m.export.not_written[0].kind else {
                    panic!("expected a records row");
                };
                pending.tables["cs_pbr_sha256"].clone()
            };
            assert_eq!(pending(&m)[legacy], None);
            assert_eq!(pending(&m)[&slash].as_deref(), Some("NEW"));
            let mut repaired = serde_json::json!({});
            if other {
                repaired["cs_pbr_sha256"][legacy] = "OTHER".into();
            }
            std::fs::write(&side, repaired.to_string()).unwrap();
            // An empty change returns Unchanged without reading the repair.
            m.record_run(HashTable::CsPbr, &new, &Default::default(), false);
            assert_eq!(pending(&m)[legacy], None);
            m.record_run(HashTable::CsPbr, &new, &touched, false);
            let disk: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&side).unwrap()).unwrap();
            assert_eq!(disk["cs_pbr_sha256"][&slash], "NEW");
            if other {
                assert_eq!(disk["cs_pbr_sha256"][legacy], "OTHER");
                assert_eq!(pending(&m), BTreeMap::from([(legacy.to_string(), None)]));
            } else {
                assert!(disk["cs_pbr_sha256"].get(legacy).is_none());
                assert!(
                    m.export.not_written.is_empty(),
                    "{:?}",
                    m.export.not_written
                );
            }
        }
    }

    /// FS-C59 (fix round 2): a newer successful record of a path a carried `Sidecar` row still holds takes that path
    /// out of the row, so the row's Overwrite (refused once, as the file changed since it was listed, then approved
    /// on the bytes it shows now) records only the other path, and the newer hash survives. Catches a row that keeps
    /// its old hash and merges it over the newer one.
    #[test]
    fn a_newer_record_survives_an_overwrite_of_a_carried_row() {
        use crate::sets_doc::HashTable;
        let d = tempfile::tempdir().unwrap();
        let mut m = with_carried_row(d.path(), &[("a.json", "OLD"), ("b.json", "B")]);
        let newer: BTreeMap<String, String> = [("a.json".to_string(), "NEW".to_string())].into();
        m.record_run(HashTable::CsPbr, &newer, &Default::default(), true);
        m.finish_export_result();
        let [row] = &m.export.not_written[..] else {
            panic!("one row: {:?}", m.export.not_written);
        };
        let export::RowKind::Sidecar { pending } = &row.kind else {
            panic!("a sidecar row: {:?}", row.kind);
        };
        let left: Vec<&String> = pending.tables["cs_pbr_sha256"].keys().collect();
        assert_eq!(left, ["b.json"], "the newer record took a.json out");
        for _ in 0..2 {
            for r in &mut m.export.not_written {
                r.selected = true;
            }
            m.overwrite_not_written().unwrap();
        }
        let side = m.sets_doc.as_ref().unwrap().sidecar_path();
        let now: serde_json::Value = serde_json::from_slice(&std::fs::read(side).unwrap()).unwrap();
        assert_eq!(
            now["cs_pbr_sha256"],
            serde_json::json!({"a.json": "NEW", "b.json": "B"})
        );
        assert!(
            m.export.not_written.is_empty(),
            "{:?}",
            m.export.not_written
        );
    }

    /// FS-C62: a record the sidecar already holds under the lock (`SideWrite::Unchanged`: another instance wrote the
    /// same newer hash) resolves the carried row's path as a write does, so the row's Overwrite never puts the older
    /// hash back. Catches a row resolved only on `Written`.
    #[test]
    fn a_record_the_sidecar_already_holds_resolves_a_carried_row() {
        use crate::sets_doc::{HashTable, SetsDoc, SideWrite};
        let d = tempfile::tempdir().unwrap();
        let mut m = with_carried_row(d.path(), &[("a.json", "OLD"), ("b.json", "B")]);
        let newer: BTreeMap<String, String> = [("a.json".to_string(), "NEW".to_string())].into();
        let mut other = SetsDoc::open(d.path());
        assert!(matches!(
            other.record_table(HashTable::CsPbr, &newer, &BTreeSet::new()),
            Ok(SideWrite::Written)
        ));
        let touched = ["a.json".to_string()].into();
        let changes =
            m.sets_doc
                .as_ref()
                .unwrap()
                .table_changes(HashTable::CsPbr, &newer, &touched);
        assert!(
            matches!(
                SetsDoc::open(d.path()).record_changes(&changes),
                Ok(SideWrite::Unchanged)
            ),
            "guard: the sidecar already holds it"
        );
        m.record_run(HashTable::CsPbr, &newer, &touched, false);
        m.finish_export_result();
        let [row] = &m.export.not_written[..] else {
            panic!("one row: {:?}", m.export.not_written);
        };
        let export::RowKind::Sidecar { pending } = &row.kind else {
            panic!("a sidecar row: {:?}", row.kind);
        };
        let left: Vec<&String> = pending.tables["cs_pbr_sha256"].keys().collect();
        assert_eq!(left, ["b.json"], "the verified record took a.json out");
        for _ in 0..2 {
            for r in &mut m.export.not_written {
                r.selected = true;
            }
            m.overwrite_not_written().unwrap();
        }
        let side = m.sets_doc.as_ref().unwrap().sidecar_path();
        let now: serde_json::Value = serde_json::from_slice(&std::fs::read(side).unwrap()).unwrap();
        assert_eq!(
            now["cs_pbr_sha256"],
            serde_json::json!({"a.json": "NEW", "b.json": "B"})
        );
    }

    /// FS-C59: a carried row whose every path a newer record wrote is dropped. Catches a row kept with nothing left
    /// to record.
    #[test]
    fn a_carried_row_with_no_paths_left_is_dropped() {
        use crate::sets_doc::HashTable;
        let d = tempfile::tempdir().unwrap();
        let mut m = with_carried_row(d.path(), &[("a.json", "OLD")]);
        let newer: BTreeMap<String, String> = [("a.json".to_string(), "NEW".to_string())].into();
        m.record_run(HashTable::CsPbr, &newer, &Default::default(), true);
        m.finish_export_result();
        assert!(
            m.export.not_written.is_empty(),
            "{:?}",
            m.export.not_written
        );
    }

    /// FS-C54: a run that changed no record still re-asserts the ones it wrote; one the document lacked (another
    /// instance recorded it, and this instance's sidecar write took it into memory) reaches the document, which is then
    /// saved like any record. Catches a save skipped because the run changed no record, which leaves the document dirty.
    #[test]
    fn a_reasserted_record_that_reaches_the_document_is_saved() {
        use crate::sets_doc::{HashTable, SetsDoc};
        let d = tempfile::tempdir().unwrap();
        let toml = d.path().join(crate::sets_doc::FILE_NAME);
        std::fs::write(&toml, "[project]\n").unwrap();
        let mut m = bare_model();
        m.sets_doc = Some(SetsDoc::open(d.path()));
        let a: BTreeMap<String, String> = [("a.json".to_string(), "h".to_string())].into();
        let mut other = SetsDoc::open(d.path());
        other
            .record_table(HashTable::CsPbr, &a, &BTreeSet::new())
            .unwrap();
        // Another kind's write takes the other instance's CS PBR record into memory, not into the document.
        let doc = m.sets_doc.as_mut().unwrap();
        doc.record_table(
            HashTable::ComplexMaterial,
            &[("c.json".to_string(), "3".to_string())].into(),
            &BTreeSet::new(),
        )
        .unwrap();
        doc.save(false).unwrap();
        assert_eq!(doc.cs_pbr_shas(), a, "guard: memory holds the record");
        assert!(!doc.is_dirty(), "guard");
        // The run adopted `a.json` with the same hash: no record changed, the file was asked again.
        let recorded = doc.cs_pbr_shas();
        let touched = ["a.json".to_string()].into();
        m.record_run(HashTable::CsPbr, &recorded, &touched, false);
        assert!(
            !m.sets_doc.as_ref().unwrap().is_dirty(),
            "the record is saved"
        );
        assert!(std::fs::read_to_string(&toml).unwrap().contains("a.json"));
    }

    /// Fix round 1 minor: a refused sidecar publish that left its staged file gives the `Sidecar` row that file, so the
    /// drawer can name it. Catches a row made without `staged_left`.
    #[test]
    fn a_sidecar_row_names_the_staged_file_left() {
        use crate::sets_doc::{SetsDoc, SideChanges, SideWrite};
        let d = tempfile::tempdir().unwrap();
        let mut m = bare_model();
        m.sets_doc = Some(SetsDoc::open(d.path()));
        let left = d.path().join("_sdc").join(".sdc-staged.tmp");
        let refused = SideWrite::Refused {
            reason: engine::publish::NotWrittenReason::ChangedDuringExport,
            observation: engine::publish::Observation::Present { sha256: "h".into() },
            pending: SideChanges::default(),
            staged_left: Some(left.clone()),
        };
        m.note_side(Ok(refused), &SideChanges::default());
        m.finish_export_result();
        let [row] = &m.export.not_written[..] else {
            panic!("one row: {:?}", m.export.not_written);
        };
        assert_eq!(row.entry.staged_left, Some(left));
        assert!(
            row.entry.to_string().contains(".sdc-staged.tmp"),
            "{}",
            row.entry
        );
    }

    /// FS-C55: a lock timeout recorded nothing in a writable `sdc-project.toml`, so the finisher makes no saved copy
    /// (no save, no "written with the next Save" note); the note says the hash was not recorded. Catches a `note_side`
    /// that stops the save only for a read-only document.
    #[test]
    fn a_lock_timeout_makes_no_saved_copy() {
        use crate::sets_doc::{SetsDoc, SideChanges, SideWrite};
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(crate::sets_doc::FILE_NAME), "[project]\n").unwrap();
        let mut m = bare_model();
        m.sets_doc = Some(SetsDoc::open(d.path()));
        assert!(!m.sets_doc.as_ref().unwrap().read_only(), "guard");
        let locked = m.note_side(Ok(SideWrite::Locked), &SideChanges::default());
        assert!(locked, "no saved copy");
        assert_eq!(m.export.notes, [SIDECAR_LOCKED]);
    }

    /// Note FC5: a cancelled run makes no NIF export due; a run that ended otherwise (here a failure) does.
    #[test]
    fn a_cancelled_run_makes_no_nif_export_due() {
        let mut m = bare_model();
        let c = CancelToken::default();
        c.cancel();
        m.export.running = Some(c);
        m.nif_export_queued = Some(Default::default());
        m.end_export_with(Err("cancelled".into()));
        assert!(!m.take_nif_export_due());
        m.export.running = Some(CancelToken::default());
        m.nif_export_queued = Some(Default::default());
        m.end_export_with(Err("boom".into()));
        assert!(m.take_nif_export_due());
        assert!(!m.take_nif_export_due());
        // A Review closed while its run still owes the NIF export keeps the NIF answers.
        m.nif_clear_answers_request = false;
        m.nif_export_queued = Some(Default::default());
        m.close_review();
        assert!(!m.nif_clear_answers_request);
        m.nif_export_queued = None;
        m.close_review();
        assert!(m.nif_clear_answers_request);
    }

    /// Audit 08f-9: an export-thread panic sets the error dialog once (`export_ended`'s), not twice.
    #[test]
    fn an_export_panic_is_handled_once() {
        let mut m = bare_model();
        m.export.running = Some(CancelToken::default());
        m.handle(WorkerMsg::Panicked {
            what: "export",
            message: "boom".into(),
        });
        assert_eq!(m.dialog, Some(Dialog::Error("internal error: boom".into())));
        assert_eq!(m.export.error.as_deref(), Some("internal error: boom"));
    }

    /// Note RD: Keep, Undo and a cancel in flight each end an approval in every place it can wait, and leave the user's
    /// own waiting export and what a run that still owes its NIF edits was pressed with.
    #[test]
    fn keep_undo_and_cancel_end_an_approval_everywhere() {
        let routes: [fn(&mut AppModel); 3] = [
            |m| m.keep_not_written(),
            |m| m.undo_queued_overwrite(),
            |m| m.cancel_export(),
        ];
        for (i, route) in routes.into_iter().enumerate() {
            let intent = || {
                Some(ExportIntent {
                    approvals: [("a".into(), ("a.dds".into(), "ab".into()))].into(),
                    scope: None,
                    revision: 0,
                    nif_approvals: Approvals::new(),
                })
            };
            let pressed = |intent| {
                Some(Continue::Review {
                    scope_rev: 0,
                    rows: None,
                    write_only: None,
                    reencode_all: false,
                    nif_paths: vec![],
                    intent,
                })
            };
            let mut m = bare_model();
            m.export.finish_after_nif = true;
            m.export.queued = intent();
            m.export_after_plan = true;
            m.queued_intent = intent();
            m.open_review_with(intent());
            m.continue_after_plan = pressed(intent());
            m.nif_approvals = intent().map(|i| i.approvals);
            route(&mut m);
            assert!(
                m.export.queued.is_none() && m.queued_intent.is_none(),
                "{i}"
            );
            assert!(!m.export_queued(), "{i}: no ordinary export is left of it");
            assert!(m.review.as_ref().is_some_and(|r| r.intent.is_none()), "{i}");
            assert!(m.nif_approvals.is_none(), "{i}");
            m.export_after_plan = true;
            m.continue_after_plan = pressed(None);
            m.nif_export_due = Some(review::ReviewedNif {
                approvals: intent().map(|i| i.approvals),
                ..Default::default()
            });
            route(&mut m);
            assert!(
                m.export_after_plan && m.continue_after_plan.is_some(),
                "{i}"
            );
            assert!(
                m.nif_export_due.is_some_and(|n| n.approvals.is_some()),
                "{i}: the run's own approval stays"
            );
        }
    }

    /// Two NIFs' data paths, and an approval of each at its export path in `m`.
    fn two_nif_approvals(m: &AppModel) -> ([&'static str; 2], Approvals) {
        let nifs = ["meshes\\\u{3c3}.nif", r"meshes\b.nif"];
        let approvals = nifs.map(|n| {
            let path = meshes::edit_doc::export_path(&m.output_root(), n).unwrap();
            (engine::publish::path_key(&path), (path, "ab".repeat(32)))
        });
        (nifs, approvals.into())
    }

    fn approves(m: &AppModel, approvals: Option<&Approvals>, nif: &str) -> bool {
        let path = meshes::edit_doc::export_path(&m.output_root(), nif).unwrap();
        approved_hash(approvals, &path).is_some()
    }

    /// Note RD9: an answer given in Review ends the say of every older approval over that NIF, wherever it waits and in
    /// the run pressed with it, and over no other NIF.
    #[test]
    fn a_review_answer_outranks_an_approval_everywhere() {
        let mut m = bare_model();
        let ([a, b], approvals) = two_nif_approvals(&m);
        let intent = || {
            Some(ExportIntent {
                approvals: approvals.clone(),
                scope: None,
                revision: 0,
                nif_approvals: approvals.clone(),
            })
        };
        let run = || {
            Some(review::ReviewedNif {
                approvals: Some(approvals.clone()),
                ..Default::default()
            })
        };
        m.open_review_with(intent());
        m.export.queued = intent();
        m.queued_intent = intent();
        m.continue_after_plan = Some(Continue::Review {
            scope_rev: 0,
            rows: None,
            write_only: None,
            reencode_all: false,
            nif_paths: vec![],
            intent: intent(),
        });
        (m.nif_export_queued, m.nif_export_due) = (run(), run());
        assert!(
            approves(&m, m.nif_approvals_of(m.review_intent()), a),
            "guard"
        );
        let approving = |m: &AppModel, nif: &str| -> Vec<bool> {
            let Some(Continue::Review {
                intent: pressed, ..
            }) = &m.continue_after_plan
            else {
                panic!("the press stays");
            };
            let held = &m.review.as_ref().unwrap().intent;
            let waiting = [&m.export.queued, &m.queued_intent, held, pressed];
            let waiting = waiting.map(|i| m.nif_approvals_of(i.as_ref()));
            let runs = [&m.nif_export_queued, &m.nif_export_due];
            let runs = runs.map(|n| n.as_ref().unwrap().approvals.as_ref());
            let all = waiting.into_iter().chain(runs);
            all.map(|approvals| approves(m, approvals, nif)).collect()
        };
        // Another file with the key of `a` (a final sigma for a small one).
        m.answer_review_nif("meshes\\\u{3c2}.nif", false, [0; 32]);
        assert_eq!(approving(&m, a), [true; 6], "the other name");
        m.answer_review_nif(a, false, [0; 32]);
        assert_eq!(approving(&m, a), [false; 6], "the answered NIF");
        assert_eq!(approving(&m, b), [true; 6], "the other NIF");
    }

    /// Note RD9: at a press, only the rows an approval answered and the press does not carry ask again.
    #[test]
    fn only_a_nif_the_press_does_not_carry_asks_again() {
        use meshes::export::GuardChoice::Overwrite;
        let mut m = bare_model();
        let ([a, b], mut carried) = two_nif_approvals(&m);
        carried.retain(|_, (path, _)| !path.ends_with("b.nif"));
        let row = |path: &str| meshes::NifReviewRow {
            export_note: None,
            draft_removals: vec![],
            nif_matches: false,
            record: PathBuf::new(),
            record_move_aside: None,
            draft_backup: None,
            draft: PathBuf::new(),
            draft_unsaved: false,
            kept_backup: None,
            path: path.into(),
            mod_name: String::new(),
            blocked: None,
            foreign: Some([1; 32]),
            answer: Some(Overwrite),
            compaction: None,
        };
        m.set_nif_review_rows(vec![row(a), row(b), row(r"meshes\direct.nif")]);
        m.nif_rows_approved = vec![a.into(), b.into()];
        m.ask_uncarried_nifs(Some(&carried));
        let answers: Vec<_> = m.nif_rows.iter().map(|r| r.answer).collect();
        assert_eq!(answers, [Some(Overwrite), None, Some(Overwrite)]);
    }

    /// Note RD8: of two ticked names with one key (a small and a final sigma), the waiting approval is the first one's: its exact path
    /// and hash. The other gets its own once it is overwritten alone.
    #[test]
    fn a_waiting_approval_names_the_first_of_two_files_with_one_key() {
        let mut m = bare_model();
        m.export.finish_after_nif = true;
        let files = [("out/\u{3c3}.nif", "11"), ("out/\u{3c2}.nif", "22")];
        for (path, sha) in files {
            let mut row = export::NotWrittenRow::nif(path.into(), Some(sha.into()));
            row.selected = true;
            m.export.not_written.push(row);
        }
        let waiting = |m: &AppModel| -> Vec<(PathBuf, String)> {
            let intent = m.export.queued.as_ref().unwrap();
            intent.approvals.values().cloned().collect()
        };
        m.overwrite_not_written().unwrap();
        assert_eq!(waiting(&m), [(files[0].0.into(), "11".into())]);
        m.export.not_written[0].selected = false;
        m.export.not_written[1].selected = true;
        m.overwrite_not_written().unwrap();
        assert_eq!(waiting(&m), [(files[1].0.into(), "22".into())]);
    }

    #[test]
    fn an_overwrite_waiting_for_readers_drops_on_an_unrelated_plan() {
        let d = reader_folder();
        let mut m = bare_model();
        m.open_folder(d.path().to_owned());
        assert!(m.wait_idle(Duration::from_secs(60)));
        m.defer_profile_answers = true;
        m.export.queued = Some(ExportIntent {
            approvals: [("a".into(), (d.path().join("a.dds"), "ab".into()))].into(),
            scope: None,
            revision: m.project_revision(),
            nif_approvals: Approvals::new(),
        });
        m.start_queued_overwrite();
        assert!(m.profile_look.is_some() && m.export.queued.is_some());
        m.replan();
        assert!(m.full_plan_pending());
        m.start_queued_overwrite();
        assert!(m.export.queued.is_none());
        assert!(m
            .messages
            .entries()
            .any(|e| e.text == "Not overwritten (1 file): a new plan is needed first"));
    }

    /// Note RD: an Overwrite that would wait for a scan-finished database read is dropped whole: the read lands on
    /// nothing, so no ordinary export follows it.
    #[test]
    fn an_overwrite_due_during_a_scan_read_leaves_nothing_queued() {
        let d = tempfile::tempdir().unwrap();
        let mut m = bare_model();
        m.root = Some(d.path().into());
        m.votes_pending = Some((m.votes_gen, false));
        m.export.queued = Some(ExportIntent {
            approvals: [("a".into(), (d.path().join("a.dds"), "ab".into()))].into(),
            scope: None,
            revision: m.project_revision(),
            nif_approvals: Approvals::new(),
        });
        m.start_queued_overwrite();
        assert!(!m.export_queued() && m.queued_intent.is_none());
        assert!(m.export.queued.is_none() && m.nif_approvals.is_none());
        let said: Vec<_> = m.messages.entries().map(|e| e.text.clone()).collect();
        assert_eq!(
            said,
            ["Not overwritten (1 file): a new plan is needed first"]
        );
        m.handle(WorkerMsg::MeshVotes {
            generation: m.votes_gen,
            result: Ok(Default::default()),
        });
        assert!(m.export.running.is_none() && m.review.is_none());
    }

    /// Review m1: an export-thread panic never replaces a dialog that is open (here the banner's Reload question).
    #[test]
    fn an_export_panic_keeps_an_open_dialog() {
        let mut m = bare_model();
        m.export.running = Some(CancelToken::default());
        m.dialog = Some(Dialog::ReloadUnsaved);
        m.handle(WorkerMsg::Panicked {
            what: "export",
            message: "boom".into(),
        });
        assert_eq!(m.dialog, Some(Dialog::ReloadUnsaved));
        assert_eq!(m.export.error.as_deref(), Some("internal error: boom"));
    }
}
