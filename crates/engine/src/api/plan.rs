//! Plan and preflight results, checked requests and batch outcomes.

use super::error::EngineError;
use super::request::BatchRequest;
#[cfg(doc)]
use super::settings::Engine;
use super::settings::Setup;
use crate::codes::{Code, Warning};
use crate::config::*;
use crate::events::{SkipKind, Stage};
use crate::manifest::ManifestEntry;
use crate::pack;
use crate::policy::*;
use crate::presets::*;
use crate::publish::NotWritten;
use crate::shader::ShaderPick;
use crate::sources::Sources;
use crate::unmade::Unmade;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct SkippedFile {
    pub path: PathBuf,
    /// The output the file would have written (its job key is this relative to the output root).
    pub output: PathBuf,
    /// The key of the texture set the file belongs to.
    pub set: Option<String>,
    pub code: Option<Code>,
    pub reason: String,
}

impl SkippedFile {
    /// Only a duplicate makes a plan skip unintentional for the batch exit code (Note I).
    pub fn kind(&self) -> SkipKind {
        match self.code {
            Some(Code::InDdsSkipped | Code::DeriveDdsSource) => SkipKind::DdsInput,
            Some(Code::PackConflict) => SkipKind::PackConflict,
            Some(Code::DeriveNotConverted | Code::SkinWetGrey) => SkipKind::PackingInput,
            Some(Code::GenReplaced) => SkipKind::GeneratedReplaced,
            _ => SkipKind::Duplicate,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FailedFile {
    pub path: PathBuf,
    /// The output the file would have written.
    pub output: PathBuf,
    pub stage: Stage,
    pub error: String,
    /// The key of the set the file belongs to, filled once the sets are final (`None` while planning and for a
    /// file in no set).
    pub set: Option<String>,
}

/// What a caller of [`Engine::preflight`] that does not go on to `plan` needs.
pub struct Preflight {
    pub target: crate::target_file::Chosen,
    /// The CFG-PRESET-SKIPPED and CFG-SKIPPED warnings, for the caller to report.
    pub warnings: Vec<Warning>,
    /// The project config has `[files]` entries.
    pub file_entries: bool,
}

/// A DDS the plan leaves as it is. Its shader map is absent where the map check ignores it.
pub struct KeptInput {
    pub game_path: String,
    pub map: Option<crate::shader::MemberMap>,
}

pub struct Plan {
    /// Made for a `plan_only` request. `request` is the caller's to change, so the plan keeps this itself (Note PV).
    pub(super) preview: bool,
    pub(super) groups: Option<Arc<crate::shader_groups::Groups>>,
    pub request: BatchRequest,
    pub registry: PresetRegistry,
    pub preset_id: String,
    /// The batch target as resolved from `request.target`, the configs or the preset.
    pub target: Target,
    pub rules: Option<std::sync::Arc<crate::target_file::TargetRules>>,
    /// Every resolved file, plus one job per packed output (spec §6.4); raw maps consumed by a recipe are not
    /// listed.
    pub jobs: Vec<ResolvedJob>,
    /// Files reported before Resolve: `IN-DUPLICATE` and `IN-DDS-SKIPPED`, and `PACK-CONFLICT` (a pre-packed file
    /// replaced under `packing.prefer = raw`).
    pub skipped: Vec<SkippedFile>,
    /// Sources only the editor lists (Note TS1). They have no job, output claim or export event.
    pub no_set_inputs: Vec<SkippedFile>,
    /// The game path and shader map of every DDS input that is not re-encoded (`IN-DDS-SKIPPED`), by its file: under the `[inputs]` alias
    /// where the plan took it.
    pub kept_dds: BTreeMap<PathBuf, KeptInput>,
    /// Files that could not be loaded (`DIM-TOO-LARGE`, `IN-DECODE`), or that panicked while planning (at the
    /// stage they had entered: Load, Analyse or Resolve).
    pub failed: Vec<FailedFile>,
    /// The most estimated bytes admitted at once while loading and analysing (spec §5.9 memory admission).
    pub peak_admitted_bytes: u64,
    /// Files whose Load/Analyse never ran because the batch was cancelled while planning. `run` lists them as
    /// cancelled in `batch_done` (exit 1).
    pub cancelled: Vec<PathBuf>,
    /// Note PT: input and output of each entry of `cancelled` whose output was known: a packed, derived or filled one.
    pub cancelled_to: Vec<(PathBuf, PathBuf)>,
    /// M6 (DECISIONS Note S): set key → the set's shader pick.
    pub shaders: BTreeMap<String, ShaderPick>,
    /// Note CN23: members of derived or dropped sets whose own output a job of this plan writes (no TA12 fold: a
    /// derived diffuse on its albedo's path, a kept landscape `_p`). That job's event ends them, so `run` emits no
    /// `packed_source` for them.
    pub derive_own: BTreeSet<PathBuf>,
    /// Note DY (review 4 I1): helpers an alpha fill consumed whose target has no job left (failed or cancelled while
    /// planning, or replaced): (helper, the output it filled, set key). `run` ends each with a `packed_source` skip.
    pub fill_ends: Vec<(PathBuf, PathBuf, String)>,
    /// Note DY: every helper of the batch (`helper::report::reports`), by set key then file name.
    pub helpers: Vec<crate::helper::report::HelperReport>,
    /// Note HF1: the files `[project] no_set` names (`sets::no_set_paths`). Their jobs stay in `jobs` (the GUI lists
    /// them), but `run` never writes one, whatever `write_only` says.
    pub no_set: BTreeSet<PathBuf>,
    /// Note HH4: the sets whose jobs `run` never writes (every member is in `no_set`); a set sharing a no-set helper
    /// is not one.
    pub no_set_sets: BTreeSet<String>,
    /// The sets whose `_rfaos` output keeps `packing.recipe = rfaos` once no `[files]` entry says it: a preset,
    /// config or rule gives it.
    pub rfaos_inherited: BTreeSet<String>,
    pub(super) recipe_names: BTreeMap<String, Arc<pack::plan::RecipeNames>>,
    /// Note LY: refusals an earlier step of the same phase already made (the Also export's Vanilla copies), listed in
    /// this run's `not_written` and `batch_done`. Their counts (`skipped`) stay with the step that made them, so the
    /// run's own `skipped` leaves them out. `plan` leaves it empty.
    pub carried_not_written: Vec<NotWritten>,
    /// Note NS20: the kept PBR twins of this Vanilla plan's outputs. The Also export fills it; `plan` leaves it empty.
    pub kept_twins: KeptTwins,
    /// Note PT: finished lines for the CLI's stderr: each `--set file:` glob that matches no input, in command order,
    /// then each `[files]` key that is a pattern and matches no file. Never an event, so the `--json` stream does not
    /// have them. Empty on a partial re-plan. An entry that names an output this plan refused or left out is not in it,
    /// and none is when names can't be known: after a cancel, and when an input could not be read (for the globs only
    /// in a plan that derives: they are compared with a packed output's name before its sources matter).
    pub notices: Vec<String>,
    /// Note VT1. Source images left out because they are in the export folder.
    pub skipped_sources: Option<String>,
    /// Note PT: the keys of this plan's `CFG-FILE-UNMATCHED` events, under the same rule as `notices`. The text output
    /// names these; an Also export those that every folder's plan has.
    pub unmatched_keys: Vec<String>,
    /// Note PT: what the plan knows is not made and no other field of it holds: the entries discovery could not read,
    /// the outputs of recipes a source stopped, and the other sources of a recipe refused for its sizes or its path.
    pub unmade: Vec<Unmade>,
    /// Path and discovery's text of each entry of `unmade` that could not be read.
    pub(crate) unread: Vec<(PathBuf, String)>,
    /// Each file `[inputs]` reads under another name, by its path: a skip names the file on disk.
    pub(crate) read_as: BTreeMap<PathBuf, PathBuf>,
    /// Note PT: the sets of the run this plan does not derive because a file they read failed, or derives without the
    /// colour map their albedo would give. The Also export takes them.
    pub lost_sets: Vec<crate::also::SetNote>,
    /// Note PX: each face skipped with a cube that lost its path -> that path (`plan_cubes`). Empty without
    /// `BatchRequest::keep_lost`, as `lost_details` is.
    pub(crate) lost_cubes: BTreeMap<PathBuf, PathBuf>,
    /// Note PX: the detail maps that lost the one slot of their set, a list per set ([`crate::group::duplicate_details`]).
    /// Their skips name different outputs.
    pub(crate) lost_details: Vec<Vec<PathBuf>>,
    /// Note PX53: the DDS sources, which no output may replace. Empty for a `plan_only` request.
    pub(crate) sources: Arc<Sources>,
    /// Note SQ: when a compared export refused a destination because it is a source file (Note PX53), the jobs as the
    /// window's plan has them, which refuses none, and where those refusals lie in `failed`.
    pub(crate) unrefused: Option<(Vec<ResolvedJob>, std::ops::Range<usize>)>,
}

/// Note NS20: Vanilla output -> its PBR twin's record, which holds an `output_sha256`, and the twin's job with that
/// Vanilla output, for twins `if-changed` kept as an older encode (a run without `--ev`) or for a lower target alone (Note PC5).
/// Only the engine can fill it.
#[derive(Default)]
pub struct KeptTwins(pub(crate) BTreeMap<PathBuf, (ManifestEntry, ResolvedJob)>);

/// A request that [`Engine::check`] accepted, with what the checks resolved: planning it checks nothing again.
pub struct Checked {
    pub(super) req: BatchRequest,
    pub(super) setup: Setup,
}

impl Checked {
    pub fn target(&self) -> crate::target_file::Chosen {
        use crate::target_file::Chosen;
        self.setup
            .rules
            .clone()
            .map_or(Chosen::Builtin(self.setup.target), Chosen::Custom)
    }

    pub(crate) fn custom_target(&self) -> bool {
        self.setup.rules.is_some()
    }

    pub fn request(&self) -> &BatchRequest {
        &self.req
    }

    /// The same request writing into `folder`, a part of the export at `location`. The caller has
    /// checked `folder` (`also::check_location`, `refuse_project_files`): no other check reads where the files go.
    pub(crate) fn into_folder(
        mut self,
        folder: PathBuf,
        root: PathBuf,
        location: PathBuf,
    ) -> Checked {
        let from = self.req.output_root.clone();
        self.req.export_root = (root != folder).then_some(folder);
        self.req.output_root = root;
        self.req.skip_root = Some(location);
        crate::also::rebase_write_only(&mut self.req, &from);
        self
    }

    /// The project's `[export]`, or the default when absent or parked for a custom target.
    /// A bad `[export.legacy]` value is not refused, so it cannot break
    /// a plain export (O2): `run_also` checks it before it plans.
    pub fn export(&self) -> ExportConfig {
        if self.custom_target() {
            return ExportConfig::default();
        }
        self.setup
            .project_config
            .as_ref()
            .and_then(|c| c.export.clone())
            .unwrap_or_default()
    }

    /// Saved Also destinations that this run must skip.
    pub fn also_parked(&self) -> bool {
        self.custom_target()
            && self
                .setup
                .project_config
                .as_ref()
                .and_then(|c| c.export.as_ref())
                .is_some_and(|e| !e.also.is_empty())
    }
}

impl Plan {
    /// Optional slot of a ready-made map or one of its loose images.
    pub fn extra_slot(&self, path: &std::path::Path) -> Option<usize> {
        self.groups.as_ref()?.extra_paths.get(path).copied()
    }

    /// Slot indices by original input path, including kept DDS files.
    pub fn group_slots(
        &self,
        key: &str,
    ) -> Option<&Arc<std::collections::HashMap<PathBuf, usize>>> {
        self.groups.as_ref()?.slots(key)
    }

    pub fn check_export_types(&self) -> Result<(), EngineError> {
        if let Some(message) = self
            .jobs
            .iter()
            .find_map(|j| crate::type_file::export_error(j.profile.subtype))
        {
            return Err(EngineError::Config(message));
        }
        Ok(())
    }

    pub fn target_id(&self) -> crate::target_file::TargetId {
        self.rules
            .as_ref()
            .map_or_else(|| self.target.into(), |r| r.id.clone())
    }
    /// Project keys of the recipe entry and each possible output for a CS packing job.
    /// Absent when the set has no recipe lookup, including pre-packed inputs (CO109).
    pub fn recipe_names(&self, job: &ResolvedJob) -> Option<Arc<pack::plan::RecipeNames>> {
        if !matches!(
            job.pack.as_ref()?.kind,
            pack::RecipeKind::Rmaos | pack::RecipeKind::Rfaos
        ) {
            return None;
        }
        self.recipe_names.get(&job.set_key).cloned()
    }

    /// A plan of `jobs` alone, before adding skips, failures and source protection.
    #[doc(hidden)]
    pub fn of_jobs(
        request: BatchRequest,
        registry: PresetRegistry,
        preset_id: String,
        target: Target,
        jobs: Vec<ResolvedJob>,
    ) -> Plan {
        Plan {
            preview: request.plan_only,
            request,
            registry,
            preset_id,
            target,
            rules: None,
            jobs,
            skipped: vec![],
            no_set_inputs: vec![],
            kept_dds: BTreeMap::new(),
            failed: vec![],
            peak_admitted_bytes: 0,
            cancelled: vec![],
            cancelled_to: vec![],
            shaders: BTreeMap::new(),
            derive_own: BTreeSet::new(),
            fill_ends: vec![],
            helpers: vec![],
            no_set: BTreeSet::new(),
            no_set_sets: BTreeSet::new(),
            rfaos_inherited: BTreeSet::new(),
            groups: None,
            recipe_names: BTreeMap::new(),
            carried_not_written: vec![],
            kept_twins: KeptTwins::default(),
            notices: vec![],
            skipped_sources: None,
            unmatched_keys: vec![],
            unmade: vec![],
            unread: vec![],
            read_as: BTreeMap::new(),
            lost_sets: vec![],
            lost_cubes: BTreeMap::new(),
            lost_details: vec![],
            sources: Arc::default(),
            unrefused: None,
        }
    }

    /// Note NS20: the record and the job that decide the currency of `job`'s recorded output. A copy of a kept twin, by
    /// its output hash and its sources, is judged by the twin's: the twin can be recorded again for the same bytes, and
    /// the copy's own record then names an encode it would be stale by (Note PC5). Every other output is judged by its
    /// own. Whether the file is still the one recorded is always the copy's own record's to say (`look_at`).
    pub(super) fn judged_as<'a>(
        &'a self,
        job: &'a ResolvedJob,
        e: &'a ManifestEntry,
    ) -> (&'a ManifestEntry, &'a ResolvedJob) {
        self.kept_twins
            .0
            .get(&job.output)
            .filter(|(twin, _)| {
                e.copied_from.is_some()
                    && e.output_sha256.is_some()
                    && e.output_sha256 == twin.output_sha256
                    && e.source_sha256 == twin.source_sha256
                    && e.sources == twin.sources
            })
            .map_or((e, job), |(twin, as_twin)| (twin, as_twin))
    }

    pub(crate) fn scoped_jobs(&self) -> impl Iterator<Item = &ResolvedJob> {
        self.jobs.iter().filter(|job| {
            !self.no_set_sets.contains(&job.set_key)
                && self
                    .request
                    .write_only
                    .as_ref()
                    .is_none_or(|only| only.contains(&job.set_key))
        })
    }

    pub(crate) fn ready_jobs(&self) -> impl Iterator<Item = &ResolvedJob> {
        self.scoped_jobs()
            .filter(|job| matches!(job.status, JobStatus::Ready))
    }
}

/// Why `OnExisting::Skip` keeps an output.
pub const SKIPPED_EXISTING: &str = "output exists (--on-existing skip)";
/// The suffix after `up to date; ` in the `file_skipped` reason of a current output checked in place that passed.
pub const CHECKED_IN_PLACE: &str = "checked in place";
/// The same suffix when the check's validation reported an error.
pub const CHECKED_IN_PLACE_FAILED: &str = "checked in place: failed validation";

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct BatchSummary {
    /// Written outputs, including those whose validation failed.
    pub converted: u32,
    /// Of `converted`, outputs copied from an earlier output's file instead of encoded (Note RE).
    #[serde(skip_serializing_if = "crate::events::is_zero")]
    pub copied: u32,
    /// Outputs kept under `if-changed`: current ones and the kept ones counted below.
    pub up_to_date: u32,
    /// Of `up_to_date`, outputs checked in place during this run.
    pub checked: u32,
    /// Of `checked`, outputs whose validation reported an error.
    pub checked_failed: u32,
    /// Of `up_to_date`, outputs written by an older encode version and kept (Note JA; `--ev` re-encodes them).
    pub kept_older_encode: u32,
    /// Of `up_to_date`, outputs encoded at a higher quality target than asked and kept (Note JA).
    pub kept_lower_target: u32,
    /// Every `file_skipped` except up-to-date files and raw packing inputs.
    pub skipped: u32,
    /// Of `skipped`, those skipped on purpose: `IN-DDS-SKIPPED` inputs, `PACK-CONFLICT` pre-packed files replaced
    /// under `packing.prefer = raw` and outputs kept by an explicit `--on-existing skip` (low-detail textures are no
    /// longer held). They do not make the batch partial (DECISIONS Notes I, M9).
    pub skipped_intentional: u32,
    pub failed: u32,
    /// Written outputs whose validation reported an error (`passed = false`); also counted in `converted`.
    pub validation_failed: u32,
    /// Sorted.
    pub cancelled: Vec<PathBuf>,
    /// Note PT: input and output of each entry of `cancelled` whose output was known, in any order. For text only
    /// (`unmade::cancelled_files`).
    #[serde(skip)]
    pub cancelled_to: Vec<(PathBuf, PathBuf)>,
    /// The outputs kept because they are not Tessalith's, with why and the hash seen there (Note LY); each is also
    /// counted in `skipped`, except one carried into the run (`Plan::carried_not_written`), whose count the step that
    /// made it holds. Sorted by path.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_written: Vec<NotWritten>,
    /// Note PT: every other input and output the run did not make, once each: `not_written` and `cancelled` hold
    /// theirs. An output whose validation failed was made. For the CLI's text, never part of a stream.
    #[serde(skip)]
    pub unmade: Vec<Unmade>,
    /// Note PT: input and output of each file `validation_failed` and `checked_failed` count, in any order. Like `unmade`,
    /// for text only.
    #[serde(skip)]
    pub invalid: Vec<(PathBuf, PathBuf)>,
    /// Note PT: what a dry run found ready to write; 0 for a real run, and for a cancelled one, whose ready files are in
    /// `cancelled`. For text only.
    #[serde(skip)]
    pub ready: u32,
}

/// An engine error that stopped a run before its first file.
#[derive(Debug)]
pub struct Stopped {
    pub error: EngineError,
    /// What the run did not make: its ready outputs and the inputs cancelled while planning (`Why::NotRun`) too.
    pub unmade: Vec<Unmade>,
    /// The lines `convert` prints for the plan. Only `Session::export_listed` fills it.
    pub lines: Vec<String>,
}

/// An error before anything was planned.
impl From<EngineError> for Stopped {
    fn from(error: EngineError) -> Stopped {
        Stopped {
            error,
            unmade: vec![],
            lines: vec![],
        }
    }
}

impl BatchSummary {
    pub(crate) fn cancel(&mut self, job: &ResolvedJob) {
        self.cancelled.push(job.input.clone());
        self.cancelled_to
            .push((job.input.clone(), job.output.clone()));
    }

    /// Spec §8 precedence for a batch that ran: 1 partial (unintentionally skipped, failed or cancelled
    /// files) > 4 validation failed on a written or checked output > 0. Up-to-date files, raw packing inputs and
    /// intentional skips (DECISIONS Note I) do not make a batch partial. (2 and 3 come from
    /// `EngineError`.)
    pub fn exit_code(&self) -> i32 {
        let unintended = self.skipped.saturating_sub(self.skipped_intentional);
        if unintended + self.failed > 0 || !self.cancelled.is_empty() {
            1
        } else if self.validation_failed + self.checked_failed > 0 {
            4
        } else {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_code_precedence() {
        let mut s = BatchSummary::default();
        assert_eq!(s.exit_code(), 0);
        s.up_to_date = 3;
        assert_eq!(s.exit_code(), 0);
        (s.skipped, s.skipped_intentional) = (2, 2);
        assert_eq!(s.exit_code(), 0);
        s.skipped = 3;
        assert_eq!(s.exit_code(), 1);
        s.skipped = 2;
        s.validation_failed = 1;
        assert_eq!(s.exit_code(), 4);
        s.cancelled.push("a.png".into());
        assert_eq!(s.exit_code(), 1);
        assert_eq!(EngineError::Usage("x".into()).exit_code(), 2);
        assert_eq!(EngineError::Config("x".into()).exit_code(), 2);
        assert_eq!(EngineError::Fatal("x".into()).exit_code(), 3);
    }
}
