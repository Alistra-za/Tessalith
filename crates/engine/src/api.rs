//! Engine API (spec §2, §5.9, §8): `Engine::plan(BatchRequest) -> Plan`, then `Engine::run(Plan, events, cancel)`.
//!
//! `plan` runs Discover → Group → Load → Analyse → Resolve and reports every decision; nothing is written. Its
//! Load/Analyse work is admitted against `--mem-budget` just like conversion.
//! `run` applies `--on-existing`, then converts the ready files on a rayon pool of `jobs` threads, admitting them
//! by estimated memory against `--mem-budget`. Files that are unresolved, blocked or in error are reported and
//! never converted: the engine does not guess (spec §8, DECISIONS "never auto-decide").
use crate::analyse::analyse_with;
use crate::codes::{Code, Warning};
use crate::config::*;
use crate::config_clean::{
    judge, judge_tables, preset_not_loaded, typed_config, ChoiceId, Origin, Skipped,
};
use crate::discover::{canonicalise_outputs, find, Found, InputFile, InputKind};
use crate::encode::{route_at, unsigned_route_at, Bc7Route};
use crate::events::{EventKind, Reporter, SkipKind, Stage};
use crate::group::{
    group_only_with, join_detail_n, join_skin_wet, member_split, SuffixSplit, TextureSet,
};
use crate::image::SourceInfo;
use crate::load::{load_image_meta, LoadError};
use crate::manifest::{
    bc6h_max_older, encode_version, output_key, planned_record, profile_sha256, record_path,
    recorded_route, recorded_sources, sha256_file, slash, tag_name, Bc6hMaxNames, EncoderVersions,
    Manifest, ManifestEntry, PresetRef, RecordedRoute, SourceRef, BC1_ENCODE_ID,
};
use crate::overrides::{project_rel, to_patch, FileScopes, GlobHits, KeyForms, Scope, SetOverride};
use crate::pack;
use crate::pipeline::{check_in_place, process_file, FileError, FileResult, FileTracker};
use crate::policy::*;
use crate::presets::*;
use crate::profile::{self, Stage as Timing};
use crate::publish::{observe, NotWritten, NotWrittenReason, Observation, Removed, Written};
use crate::reuse::Donors;
use crate::session::{fill_cache_key, pack_cache_key, AnalysisCache, PackEntry};
use crate::shader::{MeshAlpha, Shader, ShaderPick};
use crate::sources::Sources;
use crate::suggest::{is_pbr_set, SuggestContext};
use crate::unmade::{outcome, FailedRecipe, Unmade, CANCELLED};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

pub use crate::ev_scope::{EvScope, Property, PropertyGroup, PropertyGroups};

/// What `run` does when a ready file's output already exists (spec §3.2 `output.on_existing`, §8). It is a batch
/// setting, not a `Profile` field.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum OnExisting {
    /// Re-encode when the source, a settings field other than a quality target, or the validation verdict changed, or
    /// a quality target rose; keep an output only its encode version or a lower target separates (`--ev` re-encodes
    /// the first, Note JA), an output that has no manifest record (`OUT-UNKNOWN-EXISTING`), and a recorded output
    /// that is no longer Tessalith's: changed, unproven or unreadable (`OUT-CHANGED-EXISTING`, Note LY). The request's
    /// `OverwriteScope` writes the last two anyway when it covers them (`--overwrite-foreign`, or an approval of the
    /// hash the user saw), except a file whose state is unknown (FS-C10).
    #[default]
    IfChanged,
    Skip,
    Overwrite,
    // Note JA: encode every recorded output that is still Tessalith's again; keep one without a record
    // (`OUT-UNKNOWN-EXISTING`) and one that is no longer Tessalith's (`OUT-CHANGED-EXISTING`, Note LY), as `if-changed`
    // does, and write them under the request's `OverwriteScope` as `if-changed` does. The GUI's re-encode box; the CLI
    // has no value for it.
    Reencode,
}

/// Which existing outputs that are not Tessalith's a run may write anyway (Note LY). Read only under
/// `OnExisting::IfChanged` and `Reencode`; `Overwrite` and `Skip` ignore it. A file whose state is unknown (its
/// metadata or bytes could not be read, FS-C10) is never written through it, and neither is a file that appears where
/// the verdict found none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum OverwriteScope {
    /// Write only what is Tessalith's.
    #[default]
    None,
    /// Also write every output observed present that is not Tessalith's (`--overwrite-foreign`), each re-checked right
    /// before its write.
    Foreign,
    /// Also write each listed output while its bytes still hash to the approved SHA-256, whatever its verdict was. Keyed
    /// by `publish::path_key(output)`; the value is the exact path the approval was made for (FS-C18) and the hash. An
    /// output counts as approved only when its path equals that path exactly, with no case or Unicode folding, so a
    /// different file whose key folds to the same one is not approved. A key naming no output of the run is ignored.
    Approved(BTreeMap<String, (PathBuf, String)>),
}

/// The disposition of one scoped, ready primary output under the request's existing-output policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewVerdict {
    WillWrite,
    Current,
    Kept {
        older_encode: bool,
        lower_target: bool,
    },
    UnknownExisting,
    // Note LY: a recorded output whose bytes are not the ones recorded, whose record cannot show they are (no hash, and
    // a stamp that moved or is missing: P1, FS-C2), that cannot be read, or that appeared where classification found
    // none: not Tessalith's, so kept under `if-changed` and re-encode.
    ChangedExisting,
    // Note LY, FS-C19: an approved output (`OverwriteScope::Approved`) whose bytes, as classification already read
    // them, no longer hash to the approved SHA-256: kept, as the run keeps it (`ChangedSinceApproved`).
    ChangedSinceApproved,
    // Note LY, FS-C19: an approved output the preview did not read (no record, or its stamp matched): written only if
    // its bytes still hash to the approved SHA-256, which the run checks again at publication.
    WillWriteIfUnchanged,
    OnExistingSkip,
}

/// A shared roughness job and the normal input in each user's resolved slot (Note LE).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedRoughness {
    pub producer: String,
    /// The pre-packed input, or None for the producer's pack of this subtype.
    pub source: Option<PathBuf>,
    pub subtype: Subtype,
    /// Set id to (normal owner id, input path). An empty or external slot has no local input.
    pub users: BTreeMap<String, Option<(String, PathBuf)>>,
}

/// One batch, as the CLI or GUI hands it to the engine. `output_root` and `on_existing` are the spec §3.2
/// `output {path, on_existing}` batch settings.
#[derive(Debug, Clone)]
pub struct BatchRequest {
    pub inputs: Vec<PathBuf>,
    pub output_root: PathBuf,
    /// `--target`. `None` lets the project config, then the user config, then the selected preset decide, and
    /// finally `cs`; the origin is recorded as `provenance["target"]` of every job.
    pub target: Option<Target>,
    /// Preset id; `None` takes the configs' `preset`, then `default_preset_for(target)`.
    pub preset: Option<String>,
    /// Preset files to load (not select), e.g. ones declaring suffix aliases.
    pub preset_files: Vec<PathBuf>,
    /// User config; skipped when the file does not exist.
    pub user_config: Option<PathBuf>,
    /// The user presets folder (`%APPDATA%\sdc\presets`, M6 Track D spec §3): every `*.toml` in it that needs no cleaning
    /// is loaded before `preset_files`, the others after them (`PresetRegistry::add_user`); one that can't be used is
    /// skipped with CFG-PRESET-SKIPPED. `None` (tests) loads nothing.
    pub user_presets: Option<PathBuf>,
    /// Project config; defaults to `sdc.toml` in the first input folder when that exists.
    pub project_config: Option<PathBuf>,
    /// The project config as edited in memory (DECISIONS N4). When `Some`, it is used instead of
    /// `project_config` or the first input folder's `sdc.toml`, and `[files]` keys are relative to the first input.
    pub project_config_inline: Option<ConfigFile>,
    /// What was taken out of `project_config_inline` before it came here (`ConfigFile::read`). An open choice in it
    /// stops the run as one in a file does (Note PV). It is not reported: the caller has the list. Decides only whether a
    /// run is allowed, so it is left out of `sig_without_files`.
    pub project_skips: Vec<Skipped>,
    /// Plan although a setting still needs the user's choice (`config_clean::Skipped::is_open`), with what is used
    /// meanwhile, or although the chosen preset isn't loaded, with the default one. Such a plan or request is never run
    /// (Note PV).
    pub plan_only: bool,
    pub overrides: Vec<SetOverride>,
    pub accept: AcceptSuggestions,
    pub allow: BTreeSet<Code>,
    /// Per-file acknowledgements (DECISIONS N2): `[files]` key → codes. Merged with the project config's
    /// `[files.*].allow` (Task 3).
    pub file_allow: BTreeMap<String, BTreeSet<Code>>,
    /// GUI set edits (M3b spec §2.1): applied in order after the automatic grouping. Empty for the CLI.
    pub set_edits: Vec<crate::sets::SetEdit>,
    /// GUI output paths (M3b, DECISIONS P1), relative to `output_root`. Empty for the CLI.
    pub output_paths: BTreeMap<crate::sets::OutputKey, PathBuf>,
    /// GUI (Note RL9): the `output_paths` that the prefix of a PBR set without an albedo gives its own files. The shader
    /// pick asks for grass under the names these files have without them. Empty for the CLI.
    pub prefixed_outputs: BTreeSet<crate::sets::OutputKey>,
    /// Explicit R7 exclusions for callers that flag shared sets off without resolved slots.
    pub shared_roughness: BTreeSet<String>,
    /// GUI slot-6 outputs with multiple users, including their effective Normal slots.
    pub shared_roughness_groups: Vec<SharedRoughness>,
    /// GUI (DECISIONS Note R M4-final-1): borrower set id → the id of the set whose `_n` its Normal slot borrows. The
    /// engine bakes the borrower's own roughness member from that `_n`, under every usual bake rule. Empty for the CLI.
    pub borrowed_normal: BTreeMap<String, String>,
    /// GUI: borrower set id → the input path of the lender member its Normal slot reads (Notes IP2, NP3). A borrower
    /// with no entry is checked against every member of the lender set. Empty for the CLI, which sends no borrowers
    /// (`borrowed_normal` is empty too).
    pub borrowed_normal_input: BTreeMap<String, PathBuf>,
    /// GUI (Note SG): the inputs of the files an export entry reads as a normal with their stored blue (XPMF
    /// profiles, coat slots). A `pbr_normal` among them keeps BC7 by default. Empty for the CLI.
    pub blue_read_normals: BTreeMap<PathBuf, Option<String>>,
    /// GUI (M6, DECISIONS Note S-shader-2): set id → explicit shader. Empty for the CLI; `--set set:<id>.shader`
    /// beats it.
    pub set_shaders: BTreeMap<String, Shader>,
    /// GUI (Note DW): `[files]` keys of the files in a pinned slot of their own set. A set whose diffuse member is
    /// listed gets no Advanced Skin reading from its chosen shader (Note DV1). Empty for the CLI.
    pub pinned_files: BTreeSet<String>,
    /// GUI (M6, DECISIONS Note S-shader-10): `shader::mesh_key` → the shader each scanned lighting shape that uses
    /// `<key>.dds` as its diffuse reports. Empty for the CLI and when no scan exists: the suffix rules decide.
    pub mesh_shaders: BTreeMap<String, Vec<Shader>>,
    /// GUI (M6 Track E, DECISIONS Note U5): `shader::colour_mesh_key` → the NiAlphaProperty of each scanned lighting
    /// shape that uses `<key>.dds` in slot 0. The GUI fills it from the scan database; the CLI sends none (empty: no
    /// evidence, and the alpha question is asked as before).
    pub mesh_alpha: BTreeMap<String, Vec<MeshAlpha>>,
    /// GUI (Note NR9): `edge_evidence::edge_key` → what the scanned meshes say about the clamp mode of an
    /// `mips.edge = auto` output. The GUI fills it from the scan and records the verdict into the project; the CLI
    /// sends none, so it plans from the project alone (empty: the seam ratio decides).
    pub edge_evidence: BTreeMap<String, crate::edge_evidence::EdgeEvidence>,
    /// GUI (complex grass design §5): the slot-0 textures of the NIFs that GRAS records of the active load order use,
    /// as `grass::path_key` keys. A listed 1:2 file that passes the detection tests gets a high-confidence
    /// `complex_grass` suggestion. Empty for the CLI, which therefore never auto-tags.
    pub gras_diffuses: BTreeSet<String>,
    /// GUI (PBR grass design §4.2): as `gras_diffuses` with TruePBR shapes kept (`Store::gras_all_diffuse_textures`).
    /// A PBR set with a member listed here auto-picks `pbr_grass`. Empty for the CLI, which never auto-picks it.
    pub gras_all_diffuses: BTreeSet<String>,
    /// GUI (Note BM): ids of the sets with a `[sets.cs_txst]` block. A PBR set listed here auto-picks `pbr_landscape`
    /// under CS. Empty for the CLI.
    pub cs_txst_sets: BTreeSet<String>,
    pub recursive: bool,
    pub on_existing: OnExisting,
    /// Which outputs written by an older encode version are re-encoded (`--ev`, `--property`). Read only under
    /// `OnExisting::IfChanged` (Note JA).
    pub ev: EvScope,
    /// Worker threads; 0 = one per logical core.
    pub jobs: usize,
    /// Memory budget in bytes for admitting files; 0 = half of physical RAM.
    pub mem_budget: u64,
    pub dry_run: bool,
    /// Decode and check every written output before it is written (spec §5.8). Off by default (Note LG1); with
    /// `if-changed` it also checks skipped current outputs in place (LG10). `sdc convert --validate` and the GUI's
    /// Validate exported DDS turn it on. Not a planning input: left out of `sig_without_files`.
    pub validate: bool,
    /// GUI (DECISIONS AG91): counters the planner updates while it loads and resolves; nothing is emitted or written.
    pub plan_progress: Option<PlanProgress>,
    pub profile: Option<crate::profile::Recorder>,
    /// GUI (v2 artist checks, check 3, DECISIONS Note CL20): measure each eligible texture's detail ratio during the
    /// run. `Off` for the CLI.
    pub low_detail: LowDetailMode,
    /// Track A (DECISIONS Note CN): replace each PBR set's jobs with derived vanilla or complex-material jobs. `None`
    /// (the default) plans as before (C6).
    pub derive: Option<crate::derive::DeriveRequest>,
    /// File keys whose output path changed in this Also phase. Only their duplicate groups need TA12.
    pub also_paths_changed: BTreeSet<String>,
    /// Track A (Note CN): the folder discovery skips in place of `output_root` (the Also export location, which
    /// holds the PBR, Vanilla and CM folders). `None` skips `output_root` as before.
    pub skip_root: Option<PathBuf>,
    /// Folders that hold exports of this project, wherever this run writes to: neither the files nor the layout below one
    /// is source (Note PX25). One that is or holds an input folder counts for nothing. Set it before `set_export`.
    pub own_exports: Vec<PathBuf>,
    /// The window: `own_exports` settles the layout alone, and the files in those folders stay sources.
    pub own_layout_only: bool,
    /// Note HQ1: the export folder when `output_root` lies below it (`set_export`); `output_paths` are relative to it,
    /// so an explicit path such as a PGPatcher `textures\pbr\...` prefix can leave the output root. `None`: relative
    /// to `output_root`.
    pub export_root: Option<PathBuf>,
    /// GUI (Note HF9): the set keys a partial or excluding export writes. `run` drops every job, skip, failure and
    /// fill end of a set not listed before its first event, so the summary and events cover only them; an entry with
    /// no set stays. `None` (the CLI, and a whole-project export with nothing left out) writes everything.
    pub write_only: Option<BTreeSet<String>>,
    /// Note LY: the outputs that are not Tessalith's this run writes anyway (`--overwrite-foreign`, the GUI's
    /// Overwrite). Not a planning input: left out of `sig_without_files`.
    pub overwrite: OverwriteScope,
    /// Note PX: the plan also keeps which files lost one path or one slot together (`Plan::lost_cubes`, `lost_details`).
    /// Only `inventory::inventory` reads that and turns this on, so its dry run of the plan is known by it: a cancelled one
    /// ends before it looks up the skipped DDS files in the records. Left out of `sig_without_files`.
    pub keep_lost: bool,
    /// Note PX29: asked about each folder the run is about to write outputs to. The run plans the project again (Note
    /// NW8), so it can have one that no check before it saw. `None` (`convert`, or no target mod) asks nothing. Left out of
    /// `sig_without_files`.
    pub folder_guard: Option<FolderGuard>,
    /// Note SQ: the print of the plan Review showed. `Session::export_listed` and the Also export's PBR phase write
    /// nothing when their own plan differs from it ([`EngineError::PlanChanged`]).
    pub shown: Option<Arc<crate::print::PlanPrint>>,
}

/// See [`BatchRequest::folder_guard`]. `Err`: why nothing may be written to the folder; the run stops with exit 2.
#[derive(Clone)]
pub struct FolderGuard(Arc<AskFolder>);

type AskFolder = dyn Fn(&Path) -> Result<(), String> + Send + Sync;

impl FolderGuard {
    pub fn new(may_write: impl Fn(&Path) -> Result<(), String> + Send + Sync + 'static) -> Self {
        Self(Arc::new(may_write))
    }

    /// `Err`: why nothing may be written to `folder`.
    pub fn ask(&self, folder: &Path) -> Result<(), String> {
        (self.0)(folder)
    }
}

impl std::fmt::Debug for FolderGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FolderGuard")
    }
}

/// What a run does with a texture whose mip 0 adds little detail over mip 1 (`CHK-LOW-DETAIL`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LowDetailMode {
    /// Nothing is measured.
    #[default]
    Off,
    /// The warning is emitted and the file is written as usual.
    Warn,
}

/// How far a plan's per-file pass has got: `total` is the number of files it loads and resolves (duplicates and
/// skipped DDS inputs left out), `done` the files finished so far, cache hits included. One per request, so a
/// cancelled plan still draining never counts into the next one.
#[derive(Debug, Clone, Default)]
pub struct PlanProgress {
    pub done: Arc<AtomicUsize>,
    pub total: Arc<AtomicUsize>,
}

impl BatchRequest {
    /// `export` is the export folder; the request plans under `set_export`'s output root inside it (Note HQ1).
    pub fn new(inputs: Vec<PathBuf>, export: PathBuf, target: Target) -> Self {
        let mut r = BatchRequest {
            inputs,
            output_root: PathBuf::new(),
            target: Some(target),
            preset: None,
            preset_files: vec![],
            user_config: None,
            user_presets: None,
            project_config: None,
            project_config_inline: None,
            project_skips: vec![],
            plan_only: false,
            overrides: vec![],
            accept: AcceptSuggestions::None,
            allow: BTreeSet::new(),
            file_allow: BTreeMap::new(),
            set_edits: vec![],
            output_paths: BTreeMap::new(),
            prefixed_outputs: BTreeSet::new(),
            shared_roughness: BTreeSet::new(),
            shared_roughness_groups: Vec::new(),
            borrowed_normal: BTreeMap::new(),
            borrowed_normal_input: BTreeMap::new(),
            blue_read_normals: BTreeMap::new(),
            set_shaders: BTreeMap::new(),
            pinned_files: BTreeSet::new(),
            mesh_shaders: BTreeMap::new(),
            mesh_alpha: BTreeMap::new(),
            edge_evidence: BTreeMap::new(),
            gras_diffuses: BTreeSet::new(),
            gras_all_diffuses: BTreeSet::new(),
            cs_txst_sets: BTreeSet::new(),
            recursive: false,
            on_existing: OnExisting::IfChanged,
            ev: EvScope::Off,
            jobs: 0,
            mem_budget: 0,
            dry_run: false,
            validate: false, // Note LG: off, as the owner ruled ("Off, like sdc").
            plan_progress: None,
            profile: None,
            low_detail: LowDetailMode::Off,
            derive: None,
            also_paths_changed: BTreeSet::new(),
            skip_root: None,
            own_exports: vec![],
            own_layout_only: false,
            export_root: None,
            write_only: None,
            overwrite: OverwriteScope::None,
            keep_lost: false,
            folder_guard: None,
            shown: None,
        };
        r.set_export(export);
        r
    }

    /// Note HQ1: plan into export folder `export`. The output root is `export` below the first input folder's own
    /// `textures` folders (`discover::effective_output_root`), so outputs land at their game paths while `rel`, set ids
    /// and the manifest stay relative to it, while `output_paths` stay relative to `export` (`export_root`).
    /// Discovery then skips the whole export folder, unless that folder holds the input root (HQ5: it writes beside
    /// the source). A first input that is a file, or no input, adds nothing.
    pub fn set_export(&mut self, export: PathBuf) {
        let root = self.inputs.first().filter(|p| p.is_dir());
        self.output_root = match root {
            Some(root) => crate::discover::effective_output_root(root, &export, &self.own_exports),
            None => export.clone(),
        };
        let moved = self.output_root != export;
        let holds_root = root.is_some_and(|r| crate::discover::holds(&export, r));
        self.skip_root = (moved && !holds_root).then(|| export.clone());
        self.export_root = moved.then_some(export);
    }

    // A conversion has one output root. Inspection can still list unrelated folders (Note TI1).
    fn check_prefixes(&self) -> Result<(), EngineError> {
        // `prepare` names an input that doesn't exist; its prefix would only hide that.
        if self.inputs.len() < 2 || self.inputs.iter().any(|i| !i.exists()) {
            return Ok(());
        }
        let export = self.export_root.as_ref().unwrap_or(&self.output_root);
        let expected = self.output_root.strip_prefix(export).map_err(|_| {
            EngineError::Usage(format!(
                "{} lies outside {}",
                self.output_root.display(),
                export.display()
            ))
        })?;
        let first = &self.inputs[0];
        for (i, input) in self.inputs.iter().enumerate() {
            let root = if input.is_dir() {
                input.as_path()
            } else if expected.as_os_str().is_empty() {
                continue;
            } else {
                input.parent().unwrap_or(input)
            };
            let prefix = crate::discover::root_prefix(root, export, &self.own_exports);
            if !prefix
                .as_os_str()
                .eq_ignore_ascii_case(expected.as_os_str())
            {
                if i == 0 {
                    return Err(EngineError::Usage(format!(
                        "The game path prefix of {} has changed. Start the conversion again.",
                        first.display()
                    )));
                }
                return Err(EngineError::Usage(format!(
                    "{} and {} have different game path prefixes. Run these inputs one by one.",
                    first.display(),
                    input.display()
                )));
            }
        }
        Ok(())
    }

    /// Asks `folder_guard` about the output root and the folder of each of `outputs`.
    pub(crate) fn guard_folders<'a>(
        &self,
        outputs: impl Iterator<Item = &'a Path>,
    ) -> Result<(), EngineError> {
        let Some(guard) = &self.folder_guard else {
            return Ok(());
        };
        let folders: BTreeSet<&Path> = outputs.filter_map(Path::parent).collect();
        // The manifest and its folder are made in the output root, also by a run with no job.
        let folders = [self.output_root.as_path()].into_iter().chain(folders);
        let mut asked = folders.map(|folder| guard.ask(folder));
        asked.try_for_each(|a| a).map_err(EngineError::Usage)
    }

    /// A hash of every field except the `[files]` table of `project_config_inline` and `plan_progress` (live
    /// counters, not an input). Fields are hashed through their `Debug` form (most are not `Hash`), streamed into
    /// the hasher with no copy of the request. Every map and set reachable from a request is a `BTreeMap`/`BTreeSet`
    /// (`serde_json` without `preserve_order` included), so the form is the same whatever the insertion order; a
    /// `HashMap` field would need hashing in sorted form. Stable within a build.
    pub fn sig_without_files(&self) -> u64 {
        use std::fmt::Write;
        use std::hash::Hasher;
        struct Sink(std::collections::hash_map::DefaultHasher);
        impl Write for Sink {
            fn write_str(&mut self, s: &str) -> std::fmt::Result {
                self.0.write(s.as_bytes());
                Ok(())
            }
        }
        let mut h = Sink(Default::default());
        // Destructured, so a new field fails to compile until it is hashed or left out on purpose.
        let BatchRequest {
            inputs,
            output_root,
            target,
            preset,
            preset_files,
            user_config,
            user_presets,
            project_config,
            project_config_inline,
            // It changes no plan, only whether there is one.
            project_skips: _,
            plan_only,
            overrides,
            accept,
            allow,
            file_allow,
            set_edits,
            output_paths,
            prefixed_outputs,
            shared_roughness,
            shared_roughness_groups,
            borrowed_normal,
            borrowed_normal_input,
            blue_read_normals,
            set_shaders,
            pinned_files,
            mesh_shaders,
            mesh_alpha,
            edge_evidence,
            gras_diffuses,
            gras_all_diffuses,
            cs_txst_sets,
            recursive,
            on_existing,
            ev,
            jobs,
            mem_budget,
            dry_run,
            // A run setting: it changes no plan, so toggling it re-plans nothing.
            validate: _,
            plan_progress: _,
            profile: _, // stage timing; not a planning input
            low_detail,
            derive,
            also_paths_changed,
            skip_root,
            own_exports,
            own_layout_only,
            export_root,
            // Note HF9: the run's filter, not a planning input (the export plan does not use the skeleton).
            write_only: _,
            // Note LY: left out as `write_only` is: it changes what the run writes, not the plan.
            overwrite: _,
            keep_lost: _,
            folder_guard: _,
            shown: _,
        } = self;
        let fields: [&dyn std::fmt::Debug; 42] = [
            inputs,
            output_root,
            target,
            preset,
            preset_files,
            user_config,
            user_presets,
            project_config,
            plan_only,
            overrides,
            accept,
            allow,
            file_allow,
            set_edits,
            output_paths,
            prefixed_outputs,
            shared_roughness,
            shared_roughness_groups,
            borrowed_normal,
            borrowed_normal_input,
            blue_read_normals,
            set_shaders,
            pinned_files,
            mesh_shaders,
            mesh_alpha,
            edge_evidence,
            gras_diffuses,
            gras_all_diffuses,
            cs_txst_sets,
            recursive,
            on_existing,
            ev,
            jobs,
            mem_budget,
            dry_run,
            low_detail,
            derive,
            also_paths_changed,
            skip_root,
            own_exports,
            own_layout_only,
            export_root,
        ];
        for f in fields {
            let _ = write!(h, "{f:?};");
        }
        match project_config_inline {
            None => {
                let _ = write!(h, "None;");
            }
            Some(ConfigFile {
                schema_version,
                preset,
                target,
                defaults,
                subtypes,
                rules,
                files: _,
                inputs,
                export,
            }) => {
                let inline: [&dyn std::fmt::Debug; 8] = [
                    schema_version,
                    preset,
                    target,
                    defaults,
                    subtypes,
                    rules,
                    inputs,
                    export,
                ];
                for f in inline {
                    let _ = write!(h, "{f:?};");
                }
            }
        }
        h.0.finish()
    }
}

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

/// Why planning produced no job for a file: its Load failed, or it panicked at the stage it had entered.
enum PlanFailure {
    Load(LoadError),
    Panic(Stage, String),
    /// Assembling a packed image failed other than by a load error (spec §6.4): a source changed size after
    /// pass 1. A load error of a source is a `PlanFailure::Load`, handled like a pass-1 load failure.
    Pack(String),
}

impl PlanFailure {
    /// An assembly failure: a source's load error is a `Load`, anything else a `Pack`.
    fn of_pack(e: pack::assemble::PackError) -> Self {
        match e {
            pack::assemble::PackError::Load(e) => PlanFailure::Load(e),
            e => PlanFailure::Pack(e.to_string()),
        }
    }
}

fn profile_first_source<T>(
    recorder: Option<&profile::Recorder>,
    sources: &[T],
    path: impl FnOnce(&T) -> &Path,
) -> Option<profile::Scope> {
    recorder.and_then(|r| sources.first().map(|s| r.enter_input(path(s))))
}

/// Packing pass 2 and the derive step (spec §5.9, §6.4; Note CN): each item is admitted on the calling thread at
/// `est(item)` bytes, then `work` runs on the pool under `catch_unwind`, so a panic fails that item alone at the stage
/// it had entered (preflight P18). One result per item, in order; `None` = cancelled before its Load started.
fn admit_all<T: Sync>(
    pool: &rayon::ThreadPool,
    budget: &Budget,
    cancel: &CancelToken,
    items: &[T],
    est: impl Fn(&T) -> u64,
    #[cfg_attr(
        not(feature = "test-hooks"),
        allow(
            unused_variables,
            reason = "only the test hook reads each item's output path"
        )
    )]
    output: impl Fn(&T) -> &Path + Sync,
    work: impl Fn(&T, Admitted<'_>, &Cell<Stage>) -> Result<ResolvedJob, PlanFailure> + Sync,
) -> Vec<Option<Result<ResolvedJob, PlanFailure>>> {
    let slots: Vec<Mutex<Option<Result<ResolvedJob, PlanFailure>>>> =
        items.iter().map(|_| Mutex::new(None)).collect();
    let join = profile::span(Timing::ScopeJoin);
    pool.in_place_scope(|scope| {
        let _span = profile::span(Timing::Dispatch);
        for (item, slot) in items.iter().zip(&slots) {
            if cancel.is_cancelled() {
                continue;
            }
            let est = {
                let _span = profile::span(Timing::PlanAdmitEstimate);
                est(item)
            };
            {
                let _span = profile::span(Timing::PlanAdmitWait);
                budget.acquire(est);
            }
            let admitted = Admitted(budget, est);
            let work = &work;
            #[cfg(feature = "test-hooks")]
            let output = &output;
            scope.spawn(move |_| {
                if cancel.is_cancelled() {
                    return;
                }
                let stage = Cell::new(Stage::Load);
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    // Named by the output, so the pass-1 hook (named by the input) never fires here.
                    #[cfg(feature = "test-hooks")]
                    panic_while_planning_for_test(output(item), Stage::Load);
                    work(item, admitted, &stage)
                }));
                *lock(slot) = Some(r.unwrap_or_else(|panic| {
                    Err(PlanFailure::Panic(
                        stage.get(),
                        format!("internal error: {}", panic_message(&*panic)),
                    ))
                }));
            });
        }
    });
    drop(join);
    slots
        .into_iter()
        .map(|s| s.into_inner().unwrap_or_else(|e| e.into_inner()))
        .collect()
}

/// The §10 code of a load failure.
fn load_code(e: &LoadError) -> Code {
    match e {
        LoadError::TooLarge { .. } => Code::DimTooLarge,
        LoadError::Decode { .. } => Code::InDecode,
    }
}

/// What a caller of [`Engine::preflight`] that does not go on to `plan` needs.
pub struct Preflight {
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
    preview: bool,
    pub request: BatchRequest,
    pub registry: PresetRegistry,
    pub preset_id: String,
    /// The batch target as resolved from `request.target`, the configs or the preset.
    pub target: Target,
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
    recipe_names: BTreeMap<String, Arc<pack::plan::RecipeNames>>,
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
    req: BatchRequest,
    setup: Setup,
}

impl Checked {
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

    /// The project config's `[export]`, else the default. A bad `[export.legacy]` value is not refused, so it cannot break
    /// a plain export (O2): `run_also` checks it before it plans.
    pub fn export(&self) -> ExportConfig {
        let project = self.setup.project_config.as_ref();
        project.and_then(|c| c.export.clone()).unwrap_or_default()
    }
}

impl Plan {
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

    /// Tests: a plan of `jobs` alone.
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
    fn judged_as<'a>(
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
pub(crate) const SKIPPED_EXISTING: &str = "output exists (--on-existing skip)";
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

#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst)
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
    pub fn flag(&self) -> Arc<AtomicBool> {
        self.0.clone()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// Bad flag, `--set` value or input path (exit 2).
    #[error("{0}")]
    Usage(String),
    /// Invalid preset or config file, including `PresetError::Alias` (`CFG-INVALID`: a bad or conflicting suffix
    /// alias, or the reserved `sdc-base` id) (exit 2).
    #[error("{0}")]
    Config(String),
    /// Output-root I/O, encoder initialisation, internal error (exit 3).
    #[error("{0}")]
    Fatal(String),
    /// Note SQ: the run's plan would not write what the shown one did, at these output paths. Nothing was written.
    #[error("the plan changed since it was shown")]
    PlanChanged(Vec<String>),
}

impl EngineError {
    pub fn exit_code(&self) -> i32 {
        match self {
            EngineError::Usage(_) | EngineError::Config(_) => 2,
            EngineError::Fatal(_) => 3,
            EngineError::PlanChanged(_) => 1,
        }
    }
}

/// A preset or config file error.
fn config_err(e: PresetError) -> EngineError {
    EngineError::Config(e.to_string())
}

/// A preset error reached through a flag (`--preset <id>`): `Alias` stays a config error.
fn preset_err(e: PresetError) -> EngineError {
    match e {
        PresetError::Alias(m) => EngineError::Config(m),
        e => EngineError::Usage(e.to_string()),
    }
}

/// Lock `m`, taking the data of a poisoned lock as it is (engine and session share this).
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Memory admission (spec §5.9). Only the scheduling thread acquires; workers release.
///
/// Besides bytes, admission caps the files admitted and not yet finished at `max_files` (the pool size). A pool
/// worker waiting inside one file's band-parallel encode may pick up another admitted file from rayon's queue and
/// run it on the same stack; the cap bounds that nesting by the thread count (review M1).
struct Budget {
    limit: u64,
    max_files: usize,
    /// (bytes, files) admitted and not yet released.
    used: Mutex<(u64, usize)>,
    /// The most bytes ever admitted at once.
    peak: AtomicU64,
    cv: Condvar,
}

impl Budget {
    fn new(limit: u64, max_files: usize) -> Self {
        Budget {
            limit,
            max_files: max_files.max(1),
            used: Mutex::new((0, 0)),
            peak: AtomicU64::new(0),
            cv: Condvar::new(),
        }
    }
    /// Waits until `n` more bytes fit and fewer than `max_files` files are in flight. A file larger than the
    /// whole budget is admitted alone.
    fn acquire(&self, n: u64) {
        let mut used = lock(&self.used);
        while used.1 >= self.max_files || (used.0 > 0 && used.0.saturating_add(n) > self.limit) {
            used = self.cv.wait(used).unwrap_or_else(|e| e.into_inner());
        }
        used.0 += n;
        used.1 += 1;
        self.peak.fetch_max(used.0, Ordering::Relaxed);
    }
    fn release(&self, n: u64) {
        {
            let mut used = lock(&self.used);
            used.0 -= n;
            used.1 -= 1;
        }
        self.cv.notify_all();
    }
}

/// Releases a file's admitted bytes when dropped, so a panic cannot leak budget.
struct Admitted<'a>(&'a Budget, u64);

impl Drop for Admitted<'_> {
    fn drop(&mut self) {
        self.0.release(self.1);
    }
}

/// Peak bytes one file holds while converting: the float base plus its mip chain (about 1.34x), counted three
/// times for the loaded image, the chain and the encoder inputs, decoded validation levels and output bytes.
/// A DDS input (`image` cannot read its size) also holds its file data while mip 0 decodes (`load::load_dds`).
fn estimated_bytes(path: &Path) -> u64 {
    input_dims(path).map_or(0, |d| bytes_at(path, d))
}

/// [`estimated_bytes`] of `path` whose size `dims` is already read.
fn bytes_at(path: &Path, (w, h): (u32, u32)) -> u64 {
    let file = if is_dds(path) {
        std::fs::metadata(path).map_or(0, |m| m.len())
    } else {
        0
    };
    input_bytes(w, h) + file
}

/// [`estimated_bytes`] of each of `paths` when all are brought to their common size (Note FM30): a smaller source is
/// held enlarged, so it counts at the common size. Equal sizes give [`estimated_bytes`] unchanged.
pub(crate) fn grown_bytes<'a>(paths: impl Iterator<Item = &'a Path>) -> Vec<u64> {
    let each: Vec<(&Path, Option<(u32, u32)>)> = paths.map(|p| (p, input_dims(p))).collect();
    let dims: Vec<_> = each.iter().filter_map(|e| e.1).collect();
    let grown = match crate::pack::common_size(&dims) {
        Some((w, h)) if dims.len() == each.len() => input_bytes(w, h),
        _ => 0,
    };
    each.iter()
        .map(|&(p, d)| d.map_or(0, |d| bytes_at(p, d)).max(grown))
        .collect()
}

fn is_dds(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dds"))
}

/// The input's size: a DDS from its header (`load::dds_header_size`), anything else by content
/// (`load::image_size`, MAX_DIM-checked; a source refused here is refused at load too, so it holds nothing).
/// `None` when the size cannot be read.
fn input_dims(path: &Path) -> Option<(u32, u32)> {
    if is_dds(path) {
        let ((w, h), cube) = crate::load::dds_header_facts(path)?;
        // Clamped: a larger DDS is refused at load, and a hostile header must not overflow `input_bytes`.
        let dim = |v: u32| v.min(crate::load::MAX_DIM);
        // A cube DDS loads as a 6w x h strip (DECISIONS DS7), so that is what it holds.
        return Some((dim(w) * if cube { 6 } else { 1 }, dim(h)));
    }
    crate::load::image_size(path).ok()
}

/// [`estimated_bytes`] of a `w`×`h` input.
fn input_bytes(w: u32, h: u32) -> u64 {
    u64::from(w) * u64::from(h) * 16 * 134 / 100 * 3
}

/// The size `job` holds its input at: its own, or for a pack, a derive or an alpha fill the common size its sources
/// are enlarged to (Note FM30). `own` is `job.input`'s size, read once by the caller.
pub(crate) fn job_dims(job: &ResolvedJob, own: Option<(u32, u32)>) -> Option<(u32, u32)> {
    job_dims_by(job, own, &input_dims)
}

/// [`job_dims`] with each other source's size from `read`.
fn job_dims_by(
    job: &ResolvedJob,
    own: Option<(u32, u32)>,
    read: &dyn Fn(&Path) -> Option<(u32, u32)>,
) -> Option<(u32, u32)> {
    canvas(job, own, read).or(own)
}

/// `OfferFacts::canvas` of `job`.
fn canvas(
    job: &ResolvedJob,
    own: Option<(u32, u32)>,
    read: &dyn Fn(&Path) -> Option<(u32, u32)>,
) -> Option<(u32, u32)> {
    let mut paths: Vec<&Path> = vec![];
    paths.extend(
        job.pack
            .iter()
            .flat_map(|p| &p.sources)
            .map(|s| s.path.as_path()),
    );
    paths.extend(
        job.derive
            .iter()
            .flat_map(|d| &d.sources)
            .map(|s| s.path.as_path()),
    );
    if let Some(f) = &job.fill {
        paths.extend([job.input.as_path(), f.source.path.as_path()]);
    }
    let dims: Vec<_> = paths
        .iter()
        .filter_map(|&p| if p == job.input { own } else { read(p) })
        .collect();
    crate::pack::common_size(&dims).filter(|_| dims.len() == paths.len())
}

/// What `mips::footprint_bounds(src, dst)` holds (Note LX4): the row-pass min and max images (dst width x src
/// height) and the two bounds images (dst width x dst height), 16 B a texel each, plus its two span tables (one
/// range per destination column and per destination row).
fn anti_ringing_bytes(src: (u32, u32), dst: (u32, u32)) -> u64 {
    let (dw, sh, dh) = (u64::from(dst.0), u64::from(src.1), u64::from(dst.1));
    let span = std::mem::size_of::<std::ops::Range<usize>>() as u64;
    32 * dw * sh + 32 * dw * dh + span * (dw + dh)
}

/// The footprint bounds a clamped job holds (Note NQ3) for an input of `(w, h)` written at `to`: its largest step,
/// level 1 (each axis halved, at least 1) or the down resize from the grown image, whichever is larger; 0 when its
/// filter is not clamped. The caller skips a cube.
fn footprint_bytes(p: &Profile, (w, h): (u32, u32), to: (u32, u32)) -> u64 {
    if !crate::mips::anti_ringing(p.mips.filter) {
        return 0;
    }
    let level1 = ((to.0 / 2).max(1), (to.1 / 2).max(1));
    let grown = (to.0.max(w), to.1.max(h));
    let resize = if grown != to {
        anti_ringing_bytes(grown, to)
    } else {
        0
    };
    // MQ-C14: no chain term when only mip 0 is built (`mips.levels` none or one level).
    let chain = if crate::mips::level_count(to.0, to.1, &p.mips.levels) > 1 {
        anti_ringing_bytes(to, level1)
    } else {
        0
    };
    chain.max(resize)
}

/// The guarded weighted Kaiser's two extra images (Note NQ7): the weighted tent's output and the plain tent
/// fallback's, 16 B a destination texel each. The 4-channel intermediates run one at a time inside the 8 B a
/// texel filter charge, and the tent tap tables are smaller than the Kaiser ones already charged.
fn weighted_kaiser_bytes(dst: (u32, u32)) -> u64 {
    32 * u64::from(dst.0) * u64::from(dst.1)
}

/// The guarded resample's charge for a Kaiser job on alpha-weighted colour (Note NQ7), for an input of `(w, h)`
/// written at `to`: its largest step, as [`footprint_bytes`] takes it. The caller skips a cube.
fn weighted_bytes(p: &Profile, (w, h): (u32, u32), to: (u32, u32)) -> u64 {
    if p.mips.filter != MipFilter::Kaiser || !p.alpha_weighted_mips() {
        return 0;
    }
    let resize = if (to.0.max(w), to.1.max(h)) != to {
        weighted_kaiser_bytes(to)
    } else {
        0
    };
    // MQ-C14: no chain term when only mip 0 is built.
    let chain = if crate::mips::level_count(to.0, to.1, &p.mips.levels) > 1 {
        weighted_kaiser_bytes(((to.0 / 2).max(1), (to.1 / 2).max(1)))
    } else {
        0
    };
    chain.max(resize)
}

/// What a tent-ranked coverage fit holds at its peak (Note LX6), for a chain of `levels` levels from `l0` (each axis
/// halved, at least 1, per level) whose level 0 is fitted too when `fit_level0` (after a resize). While resampling
/// level i: the rank arrays of levels 1 to i (4 B a texel), both tent tap tables of `filter::axis_taps_width`
/// (`filter::tap_table_bytes`: per row a `Vec` header and 2·reach + 2 entries, reach = ceil(stretch) + 1 for tent;
/// one entry when the axis keeps its size) and the f64 row pass (level i's width x mip 0's height). While fitting:
/// every rank array and the selection's indices (8 B a texel) of the largest level fitted. The larger of the two.
fn rank_bytes(l0: (u32, u32), levels: u32, fit_level0: bool) -> u64 {
    let taps = |n: u32, m: u32| {
        crate::filter::tap_table_bytes(n, m, MipFilter::Tent, crate::config::DEFAULT_KAISER_WIDTH)
    };
    let (mut l, mut ranks, mut resample, mut level1) = (l0, 0u64, 0u64, 0u64);
    for i in 1..levels {
        l = ((l.0 / 2).max(1), (l.1 / 2).max(1));
        let texels = u64::from(l.0) * u64::from(l.1);
        let mid = 8 * u64::from(l.0) * u64::from(l0.1);
        resample = resample.max(ranks + taps(l0.0, l.0) + taps(l0.1, l.1) + mid + 4 * texels);
        ranks += 4 * texels;
        if i == 1 {
            level1 = texels;
        }
    }
    let sorted = if fit_level0 {
        u64::from(l0.0) * u64::from(l0.1)
    } else {
        level1
    };
    resample.max(ranks + 8 * sorted)
}

/// The tap tables of the largest polyphase resample of a job filtered with `f` (MQ-C17, Note LX8): both axes'
/// `filter::axis_taps_width` tables (`filter::tap_table_bytes`, Kaiser at `kaiser_width`) of each level below mip 0, each
/// resampled from mip 0 at `to` (each axis halved, at least 1, per level), and of a down resize from the grown image.
/// One resample's tables are live at a time, so the largest counts. Each resample also carries, for Kaiser at an
/// integer stretch, the raw-weight vector a table holds while it builds (`filter::kaiser_raw_bytes`): the larger of its
/// two axes', as one is live at a time. A square resample with equal edges builds one table, so the charge is an upper
/// bound there.
fn polyphase_tap_bytes(
    f: MipFilter,
    kaiser_width: u8,
    grown: (u32, u32),
    to: (u32, u32),
    levels: u32,
) -> u64 {
    use crate::filter::{kaiser_raw_bytes, tap_table_bytes};
    let pair = |src: (u32, u32), dst: (u32, u32)| {
        tap_table_bytes(src.0, dst.0, f, kaiser_width)
            + tap_table_bytes(src.1, dst.1, f, kaiser_width)
            + kaiser_raw_bytes(src.0, dst.0, f, kaiser_width).max(kaiser_raw_bytes(
                src.1,
                dst.1,
                f,
                kaiser_width,
            ))
    };
    let resize = if grown != to { pair(grown, to) } else { 0 };
    let (mut l, mut chain) = (to, 0u64);
    for _ in 1..levels {
        l = ((l.0 / 2).max(1), (l.1 / 2).max(1));
        chain = chain.max(pair(to, l));
    }
    resize.max(chain)
}

fn bc6h_reference_bytes(p: &Profile, mut w: u32, mut h: u32) -> u64 {
    if p.format != Format::Bc6hUf16
        || p.encoder.effort != Effort::Max
        || crate::ops::domain_for(p) != crate::ops::Domain::HdrSrgb
    {
        return 0;
    }
    let mut texels = 0;
    for _ in 0..crate::mips::level_count(w, h, &p.mips.levels) {
        texels += u64::from(w) * u64::from(h);
        w = (w / 2).max(1);
        h = (h / 2).max(1);
    }
    12 * texels
}

/// The polish pool's scratch (Note PC1) of a mip 0 of `(w, h)`: 640 bytes a block for each band refined at once.
fn bc6h_scratch_bytes(p: &Profile, (w, h): (u32, u32), workers: usize) -> u64 {
    if p.format != Format::Bc6hUf16 || p.encoder.effort != Effort::Max {
        return 0;
    }
    640 * u64::from(w.div_ceil(4)) * (workers as u64).min(u64::from(h.div_ceil(4)))
}

/// [`estimated_bytes`] of the job's input, plus what its variance bake holds (DECISIONS R4; the M4 carry "the
/// summed-area table counts against `--mem-budget`", a length pyramid since R5), plus (S-mips-11) 8 B/texel for a
/// non-box filter's intermediate and 32 B/texel for a resize (64 when an axis grows), both on the input's size,
/// plus a non-box filter's tap tables ([`polyphase_tap_bytes`]), plus, for complex grass, one more float chain (both half chains and the stacked chain are live together in `grass::build`),
/// plus, for a Kaiser job (Note NQ3), the footprint bounds of its largest step ([`footprint_bytes`]),
/// plus, for Kaiser on alpha-weighted colour, the guarded resample's two extra images (Note NQ7),
/// plus, with `mips.coverage_rank = tent` where coverage preservation applies, the ranked fit's peak ([`rank_bytes`]),
/// plus, for a complex `_m`, the r² chain of its gloss, 24 B a texel of mip 1 (Note PS3),
/// plus the RDO search scratch and the Max BC6H refine's ([`bc6h_scratch_bytes`]) for eligible encodes. Checks pass
/// zero search workers.
fn job_bytes(job: &ResolvedJob, search_workers: usize) -> u64 {
    let p = &job.profile;
    let own = input_dims(&job.input);
    let dims = job_dims(job, own);
    let extra = dims.map_or(0, |(w, h)| {
        let texels = u64::from(w) * u64::from(h);
        let filter = if p.mips.filter != MipFilter::Box {
            8
        } else {
            0
        };
        let to = crate::resize::target_dims((w, h), p);
        let domain = crate::ops::domain_for(p);
        let lengths = if crate::mips::keeps_normal_lengths(
            p,
            p.subtype,
            domain,
            crate::mips::level_count(to.0, to.1, &p.mips.levels),
        ) {
            let reduced = (u64::from(to.0) / 2).max(1) * (u64::from(to.1) / 2).max(1);
            // Kept coat alpha also holds the unit base while reducing it into the first direction level.
            let directions = if crate::mips::coat_self_bake(p, domain, true).is_some() {
                (u64::from(to.0) * u64::from(to.1) + reduced) * 16
            } else {
                0
            };
            reduced * 8 + directions // two rolling f32 length levels
        } else {
            0
        };
        // An enlarge holds its premultiplied copy and two grown images (up to ~1.3x the input) on top.
        let resize = if to == (w, h) {
            0
        } else if to.0 > w || to.1 > h {
            64
        } else {
            32
        };
        // A cube builds its mips in direction space: no footprint pass and no ranked fit (so no charge for either).
        let (ringing, weighted) = if job.cube.is_none() {
            (
                footprint_bytes(p, (w, h), to),
                weighted_bytes(p, (w, h), to),
            )
        } else {
            (0, 0)
        };
        // Note LX6: whatever the RGB filter (box charges nothing above), on the written size. Complex grass is charged
        // for the whole job, more than its top half needs.
        let rank = if job.cube.is_none()
            && p.mips.coverage_rank == CoverageRank::Tent
            && p.coverage_enabled()
        {
            let levels = crate::mips::level_count(to.0, to.1, &p.mips.levels);
            rank_bytes(to, levels, to != (w, h))
        } else {
            0
        };
        // MQ-C17: every polyphase resample (tent, Mitchell and Kaiser alike) holds its two tap tables.
        // A cube's faces use area resizing and a direction-space chain, so a cube job builds no tap tables.
        let taps = if p.mips.filter != MipFilter::Box && job.cube.is_none() {
            let levels = crate::mips::level_count(to.0, to.1, &p.mips.levels);
            let grown = (to.0.max(w), to.1.max(h));
            polyphase_tap_bytes(p.mips.filter, p.mips.kaiser_width, grown, to, levels)
        } else {
            0
        };
        let grass = if p.subtype == Subtype::ComplexGrass {
            texels * 16 * 134 / 100
        } else {
            0
        };
        // Note CN13: a derived job also holds the colour maps it reads, its scalars (and `_curves`/cavity) image and
        // the recipe's output, twice the input for the grass stack.
        let derived = job.derive.as_ref().map_or(0, |dj| {
            use crate::derive::DeriveKind::*;
            let colour = match dj.kind {
                VanillaDiffuse | CmDiffuse | LegacyN => 1,
                CmM | EnvM => 0,
                GrassStack => 2,
            };
            let detail = u64::from(dj.curves.is_some() || dj.cavity.is_some());
            let output = if dj.kind == GrassStack { 2 } else { 1 };
            texels * 16 * (colour + 1 + detail + output)
        });
        let bc6h = if job.cube.is_none() {
            bc6h_reference_bytes(p, to.0, to.1) + bc6h_scratch_bytes(p, to, search_workers)
        } else {
            0
        };
        let rdo = crate::rdo::search_scratch_bytes(p, to, search_workers);
        // Note PS3: two rolling float levels, 16 + 8 B a texel of mip 1 when one axis is already 1. The smallest level
        // reads them only for a bake.
        let levels = crate::mips::level_count(to.0, to.1, &p.mips.levels);
        let gloss = if p.subtype == Subtype::ComplexMaterial
            && domain == crate::ops::Domain::Stored
            && (levels > 2 || (levels == 2 && job.bake.is_some()))
        {
            (u64::from(to.0) / 2).max(1) * (u64::from(to.1) / 2).max(1) * 24
        } else {
            0
        };
        // Note PP: the two vector images `dual_vector` decodes the map into, for the resize or the chain.
        let vectors = if matches!(domain, crate::ops::Domain::DualVector(_)) {
            32 * texels.max(u64::from(to.0) * u64::from(to.1))
        } else {
            0
        };
        texels * (filter + resize)
            + vectors
            + gloss
            + taps
            + grass
            + derived
            + lengths
            + ringing
            + weighted
            + rank
            + bc6h
            + rdo
    });
    // DECISIONS DS8: a cube holds every source plus three float cubes of its face size (base, blur copy, mip chain).
    // Note NU6: the GGX blur also holds its source chain (a third of a cube) beside the base and its output.
    let cube = job.cube.as_ref().map_or(0, |c| {
        let others: u64 = c
            .sources
            .iter()
            .skip(1)
            .map(|s| estimated_bytes(&s.path))
            .sum();
        let face = own.map_or(0, |src| {
            u64::from(crate::cube::layout::face_size(p, c.layout, src))
        });
        let blur_chain = if p.cubemap.blur.is_some_and(|b| b > 0.0) {
            face * face * 16 / 3
        } else {
            0
        };
        others
            + 6 * (face * face * 16 * 3
                + blur_chain
                + bc6h_reference_bytes(p, face as u32, face as u32))
            // The faces are encoded one after another.
            + bc6h_scratch_bytes(p, (face as u32, face as u32), search_workers)
    });
    own.map_or(0, |d| bytes_at(&job.input, d))
        .max(dims.map_or(0, |(w, h)| input_bytes(w, h)))
        + extra
        + cube
        // Note DY: `apply_fill` holds the helper's decoded image beside the target's.
        + job.fill.as_ref().map_or(0, |f| estimated_bytes(&f.source.path))
        + job
            .bake
            .as_ref()
            .map_or(0, crate::bake::BakeJob::estimated_bytes)
}

/// Declared before the batch scope and its root span, so both close before the call ends,
/// including when planning or conversion returns early.
struct ProfileCall<'a> {
    recorder: &'a profile::Recorder,
    id: u32,
    limit: u64,
    peak: u64,
}

impl<'a> ProfileCall<'a> {
    fn begin(req: &'a BatchRequest, kind: profile::CallKind) -> Option<Self> {
        let recorder = req.profile.as_ref()?;
        Some(Self {
            recorder,
            id: recorder.begin_call(kind, 0),
            limit: 0,
            peak: 0,
        })
    }
}

impl Drop for ProfileCall<'_> {
    fn drop(&mut self) {
        self.recorder.end_call(self.id, self.limit, self.peak);
    }
}

/// The admission limit: `--mem-budget`, else half of physical memory (spec §5.9).
fn budget_limit(req: &BatchRequest) -> u64 {
    if req.mem_budget > 0 {
        req.mem_budget
    } else {
        crate::sysmem::total_ram() / 2
    }
}

fn thread_pool(jobs: usize) -> Result<rayon::ThreadPool, EngineError> {
    let _span = profile::span(Timing::PoolBuild);
    rayon::ThreadPoolBuilder::new()
        .num_threads(jobs)
        .thread_name(|i| format!("sdc-worker-{i}"))
        .build()
        .inspect(|pool| profile::note_pool_threads(pool.current_num_threads()))
        .map_err(|e| EngineError::Fatal(format!("thread pool: {e}")))
}

/// The preset named by the request, then the project, then the user config.
pub fn chosen_preset(
    req_preset: Option<&str>,
    project: Option<&ConfigFile>,
    user: Option<&ConfigFile>,
) -> Option<String> {
    req_preset
        .or_else(|| project.and_then(|config| config.preset.as_deref()))
        .or_else(|| user.and_then(|config| config.preset.as_deref()))
        .map(str::to_owned)
}

/// The [`chosen_preset`] when it is loaded with all its bases, else `None`: the target's default stands in for it, not
/// the next one named.
pub fn usable_preset(
    registry: &PresetRegistry,
    req_preset: Option<&str>,
    project: Option<&ConfigFile>,
    user: Option<&ConfigFile>,
) -> Option<String> {
    chosen_preset(req_preset, project, user).filter(|id| registry.missing_from(id).is_none())
}

/// The batch target and where it came from: `--target`, the project config, the user config, the selected
/// preset's chain (nearest preset first), else the built-in `cs`.
fn resolve_target(
    req: &BatchRequest,
    project: Option<&ConfigFile>,
    user: Option<&ConfigFile>,
    preset_chain: &[&PresetFile],
) -> (Target, Provenance) {
    if let Some(t) = req.target {
        return (t, Provenance::User);
    }
    if let Some(t) = project.and_then(|c| c.target) {
        return (t, Provenance::ProjectConfig);
    }
    if let Some(t) = user.and_then(|c| c.target) {
        return (t, Provenance::UserConfig);
    }
    for p in preset_chain.iter().rev() {
        if let Some(t) = p.target {
            let src = if p.id == BASE_ID {
                Provenance::Builtin
            } else {
                Provenance::Preset(p.id.clone())
            };
            return (t, src);
        }
    }
    (Target::Cs, Provenance::Builtin)
}

/// The skip code of an unresolved job: its `SUG-LOW-CONFIDENCE` warning.
pub(crate) fn unresolved_code(job: &ResolvedJob) -> Code {
    job.warnings
        .iter()
        .map(|w| w.code)
        .find(|c| *c == Code::SugLowConfidence)
        .unwrap_or(Code::SugLowConfidence)
}

/// What a listed source (`manifest::recorded_sources`) is compared by: its hash and its bake, derive and fill identity.
pub(crate) fn source_identity(r: &SourceRef) -> [Option<&str>; 4] {
    [
        Some(&r.sha256),
        r.bake.as_deref(),
        r.derive.as_deref(),
        r.fill.as_deref(),
    ]
}

/// Whether `e` records `job`'s files as they are now, the listed ones in record order; those are hashed only when the
/// input matches. False when one cannot be hashed.
fn sources_unchanged(e: &ManifestEntry, job: &ResolvedJob) -> bool {
    let input = {
        let _span = profile::span(Timing::CurrencyHash);
        sha256_file(&job.input)
    };
    let same = |now: Vec<SourceRef>| {
        (now.iter().map(source_identity)).eq(e.sources.iter().map(source_identity))
    };
    input.is_ok_and(|h| h == e.source_sha256 && recorded_sources(job, &h).is_ok_and(same))
}

/// A packed job's sources fill the same roles, inverted the same way, as the record's (DECISIONS N7). A schema-1
/// record has no roles, so it never matches and the output re-encodes once. Ordinary jobs always match.
fn pack_roles_match(e: &ManifestEntry, job: &ResolvedJob) -> bool {
    match &job.pack {
        None => true,
        Some(pk) => e
            .sources
            .iter()
            .filter(|r| r.bake.is_none())
            .map(|r| (r.role, r.invert))
            .eq(pk
                .sources
                .iter()
                .map(|s| (Some(s.role), pack::invert_of(pk, &s.path)))),
    }
}

/// Whether the record's encode version equals the type's version now. A record without one (written by a 1.x
/// engine) is a known, stale baseline: it is never current.
pub(crate) fn encode_current(e: &ManifestEntry, now: &str) -> bool {
    e.encode_version.as_deref() == Some(now)
}

/// Whether what `e` records of its encode (`rec` is its `encoders`, `fixes` the reading of its `bc7e_fixes`, for BC7 only)
/// is older than today's for an output of profile `p`: the encode version, the encoder tags that apply to the format, `bc1_model`
/// and `rdo` (Note JA2).
pub(crate) fn older_encode_tags(
    e: &ManifestEntry,
    rec: &EncoderVersions,
    fixes: Option<RecordedRoute>,
    p: &Profile,
    encoders: &EncoderVersions,
) -> bool {
    // The rgbcx patches change the BC1 colour block (BC1, BC3) and the BC4 blocks (BC3 alpha, BC4, BC5), so other
    // formats ignore the tag.
    let format = p.format;
    let rgbcx = matches!(
        format,
        Format::Bc1 | Format::Bc3 | Format::Bc4 | Format::Bc5
    );
    // Note NL4: encoder tags are compared by name, the part before any `@sha256:`.
    fn name(tag: &Option<String>) -> Option<&str> {
        tag.as_deref().map(tag_name)
    }
    !encode_current(e, encode_version(p.subtype))
        || (&rec.bc7enc_rdo, &rec.ispctc) != (&encoders.bc7enc_rdo, &encoders.ispctc)
        || name(&rec.bc7e_patch) != name(&encoders.bc7e_patch)
        // The ISPC compiler builds only the bc7e (BC7) and ISPC TC (BC6H) objects, so other formats ignore the tag
        // (Note LU2).
        || (matches!(format, Format::Bc6hUf16 | Format::Bc7) && rec.ispc != encoders.ispc)
        || (rgbcx && name(&rec.rgbcx_patch) != name(&encoders.rgbcx_patch))
        // The bc7e kernel changes only BC7 bytes, so other formats ignore `bc7e_fixes` (Note LR, NL4).
        || fixes == Some(RecordedRoute::Older)
        || (matches!(format, Format::Bc1 | Format::Bc3)
            && e.bc1_model.as_deref() != Some(BC1_ENCODE_ID))
        || e.rdo.as_deref() != crate::rdo::lambda(p).map(|_| crate::rdo::RDO_ENCODE_ID)
}

/// Whether `req`'s `--ev` scope covers the output of `job` recorded by `e`: the `ev` argument of [`currency`]. Only
/// `OnExisting::IfChanged` reads the scope (Note JA). `mips` reads the record's `validation.levels`, the written
/// file's header mip count (`ValidationSummary::levels`); a record without it is in scope. `rdo` uses both the job
/// and the recorded RDO identity.
pub(crate) fn ev_covers(req: &BatchRequest, e: &ManifestEntry, job: &ResolvedJob) -> bool {
    let levels = e
        .raw
        .get("validation")
        .and_then(|v| v.get("levels"))
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok());
    let recorded = crate::ev_scope::Recorded {
        levels,
        rdo: e.rdo.is_some(),
    };
    req.on_existing == OnExisting::IfChanged && req.ev.covers(&job.profile, recorded)
}

/// An `if-changed` verdict on an existing output with a manifest record (Note JA).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Currency {
    /// Nothing that decides the bytes changed: the output is up to date.
    Current,
    /// Kept although an older encode version wrote it (`older_encode`, and the run's `--ev` scope leaves it out) or
    /// it was encoded at a higher quality target than the job asks (`lower_target`).
    Kept {
        older_encode: bool,
        lower_target: bool,
    },
    /// Encode it again.
    Stale,
}

#[cfg(test)]
thread_local! {
    static READY_EXISTENCE_CHECKS: Cell<usize> = const { Cell::new(0) };
    // Outputs whose metadata query at the verdict fails on this thread, whatever is there (FS-C10 tests).
    static READY_STAT_DENIED: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Whether a recorded output is still the file Tessalith wrote (Note LY). Both keep the one observation made to decide
/// it, so the write that follows starts from it; a file that is not ours also keeps why, in the not-written list's
/// words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ownership {
    Ours {
        observed: Observation,
    },
    NotOurs {
        observed: Observation,
        reason: NotWrittenReason,
    },
}

/// Read and hash `output` once: ours only when its bytes hash to the record's `output_sha256` (Note LY). A record
/// without the hash (P1: written before it) is not ours once its stamp has moved or when it has none, and neither is
/// an unreadable file. `appeared`: classification found the path absent, so a file there now appeared meanwhile.
fn owned(e: &ManifestEntry, output: &Path, appeared: bool) -> Ownership {
    owned_as(e, observe(output), appeared)
}

/// [`owned`] of a file that was read already.
fn owned_as(e: &ManifestEntry, observed: Observation, appeared: bool) -> Ownership {
    let reason = match (&observed, e.output_sha256.as_deref()) {
        (Observation::Present { sha256 }, Some(recorded)) if sha256 == recorded => {
            return Ownership::Ours { observed };
        }
        (Observation::Unreadable(err), _) => NotWrittenReason::Unreadable(err.clone()),
        (Observation::Absent, _) => NotWrittenReason::AppearedDuringExport,
        _ if appeared => NotWrittenReason::AppearedDuringExport,
        // FS-C2: nothing in the record can show these bytes are Tessalith's, and nothing shows they changed.
        _ if e.output_sha256.is_none() && e.output_stamp.is_none() => NotWrittenReason::Unproven,
        _ => NotWrittenReason::Changed,
    };
    Ownership::NotOurs { observed, reason }
}

/// Not ours because the metadata of a recorded output could not be read: only `NotFound` means absent (Note LY).
fn unreadable(err: &std::io::Error) -> Ownership {
    let err = err.to_string();
    Ownership::NotOurs {
        observed: Observation::Unreadable(err.clone()),
        reason: NotWrittenReason::Unreadable(err),
    }
}

/// What classification found at a recorded output's path, from its one metadata call (Note LY).
#[derive(Debug)]
pub(crate) enum Look {
    /// Absent (`NotFound`), or gone before it could be read. A file there by the verdict is judged then.
    Absent,
    /// There and not read: its stamp matches the record's, or a folder is there (an error at the write, spec C4).
    Unread,
    /// There with a moved, missing or unusable stamp, or with metadata that could not be read: judged once.
    Judged(Ownership),
}

/// One ready job as classification leaves it: its output key, the `if-changed` verdict of its record, and what was
/// found at a recorded output (`None` without a record, or once cancelled).
type Classified<'a> = (
    &'a ResolvedJob,
    String,
    Option<&'a ManifestEntry>,
    Option<Currency>,
    Option<Look>,
);

/// Look at recorded outputs in parallel, preserving plan order for the final existence check and reporting. Each
/// recorded output gets one metadata call (`look_at`). One whose stamp differs from its record's (or whose record has
/// none) is read and hashed once, under every mode, to decide whether it is still Tessalith's (`Ownership`, Note LY);
/// an untouched one, or a folder there, is not read. `encoders` and `bc6h` are today's names, built once per run.
fn classify_ready_jobs<'a>(
    run_call: Option<u32>,
    plan: &'a Plan,
    existing: &'a BTreeMap<String, ManifestEntry>,
    encoders: &EncoderVersions,
    bc6h: &Bc6hMaxNames,
    pool: &rayon::ThreadPool,
    cancel: &CancelToken,
) -> Vec<Classified<'a>> {
    use rayon::prelude::*;
    let req = &plan.request;
    let ready: Vec<_> = plan.ready_jobs().collect();
    pool.install(|| {
        ready
            .into_par_iter()
            .map(|job| {
                let key = output_key(&req.output_root, &job.output);
                let _job = req
                    .profile
                    .as_ref()
                    .zip(run_call)
                    .map(|(r, call)| r.enter_job(call, &key));
                let _span = profile::span(Timing::Currency);
                let mut look = None;
                let entry = planned_record(existing, req, &job.output);
                let recorded = entry.map(|e| {
                    if cancel.is_cancelled() {
                        return Currency::Stale;
                    }
                    let (seen, currency) = look_at(e, plan.judged_as(job, e), req, encoders, bc6h);
                    look = Some(seen);
                    currency
                });
                (job, key, entry, recorded, look)
            })
            .collect()
    })
}

/// One recorded output's look and `if-changed` verdict, from one metadata call (spec C5). `e` is the output's own
/// record, which its file is checked against; `judged` (`Plan::judged_as`) decides the currency.
fn look_at(
    e: &ManifestEntry,
    judged: (&ManifestEntry, &ResolvedJob),
    req: &BatchRequest,
    encoders: &EncoderVersions,
    bc6h: &Bc6hMaxNames,
) -> (Look, Currency) {
    let (record, job) = judged;
    let m = match std::fs::metadata(&job.output) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return (Look::Absent, Currency::Stale)
        }
        Err(err) => return (Look::Judged(unreadable(&err)), Currency::Stale),
    };
    // A folder at the output is an error at the write, never a listed refusal (spec C4, FS-C3), so it is not judged.
    if m.is_dir() {
        return (Look::Unread, Currency::Stale);
    }
    // A file without a usable timestamp is there all the same, and its record cannot vouch for it.
    let stamp = SourceStamp::of_metadata(&m);
    if stamp.is_none() || stamp != e.output_stamp {
        // `currency` is `Stale` for a moved stamp too (Note Y1), so it is not asked.
        return match owned(e, &job.output, false) {
            Ownership::NotOurs {
                observed: Observation::Absent,
                ..
            } => (Look::Absent, Currency::Stale),
            judged => (Look::Judged(judged), Currency::Stale),
        };
    }
    (
        Look::Unread,
        stamp_matched(record, job, req, encoders, bc6h),
    )
}

/// The `if-changed` verdict of a recorded output whose stamp matches its record's (`Stale` under the other modes); the
/// caller has made the stamp check, so `currency` does not stat the file again.
fn stamp_matched(
    e: &ManifestEntry,
    job: &ResolvedJob,
    req: &BatchRequest,
    encoders: &EncoderVersions,
    bc6h: &Bc6hMaxNames,
) -> Currency {
    if req.on_existing == OnExisting::IfChanged {
        let ev = ev_covers(req, e, job);
        currency_of(e, job, encoders, bc6h, ev, None, || {
            sources_unchanged(e, job)
        })
    } else {
        Currency::Stale
    }
}

// Recheck at the verdict: the output can appear or disappear after parallel currency classification. Only `NotFound`
// means absent (Note LY).
fn ready_output_exists(output: &Path) -> std::io::Result<Option<std::fs::Metadata>> {
    #[cfg(test)]
    {
        READY_EXISTENCE_CHECKS.set(READY_EXISTENCE_CHECKS.get() + 1);
        if READY_STAT_DENIED.with_borrow(|denied| denied.iter().any(|p| p == output)) {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
    }
    match std::fs::metadata(output) {
        Ok(m) => Ok(Some(m)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// What the verdict's own look found at a ready output's path (Note LY).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Presence {
    Absent,
    Present,
    /// Metadata that could not be read, on a path without a record: an existing output to the verdict, but never
    /// replaced, even under `overwrite`; it is published no-clobber, so a file really there is kept and listed.
    Unknown,
}

/// A ready output at its verdict: what is there, its record's `if-changed` verdict, and the ownership that weighs.
type AtVerdict = (Presence, Option<Currency>, Option<Ownership>);

/// A ready output at its verdict, from one metadata call. A recorded output whose metadata cannot be read now is not
/// ours, and an unrecorded one is `Unknown`. A folder is never judged (FS-C3), whatever classification found or
/// whether it has a record: it is stale, so it is written and the write fails. A file
/// classification found absent is judged now from that metadata, by classification's rules, as having appeared
/// (review C1). Otherwise classification's judgement and `recorded` (its currency) stand.
fn at_verdict(
    job: &ResolvedJob,
    req: &BatchRequest,
    encoders: &EncoderVersions,
    bc6h: &Bc6hMaxNames,
    entry: Option<&ManifestEntry>,
    recorded: Option<Currency>,
    look: Option<Look>,
) -> AtVerdict {
    match (ready_output_exists(&job.output), look) {
        (Ok(None), _) => (Presence::Absent, recorded, None),
        (Err(err), _) if recorded.is_some() => {
            (Presence::Present, recorded, Some(unreadable(&err)))
        }
        (Err(_), _) => (Presence::Unknown, recorded, None),
        // Written, recorded or not, so the write fails (spec C4, FS-C3).
        (Ok(Some(m)), _) if m.is_dir() => (Presence::Present, Some(Currency::Stale), None),
        (Ok(Some(m)), Some(Look::Absent)) => match entry {
            Some(e) => appeared(&m, e, job, req, encoders, bc6h),
            None => (Presence::Present, recorded, None),
        },
        (Ok(Some(_)), Some(Look::Judged(judged))) => (Presence::Present, recorded, Some(judged)),
        (Ok(Some(_)), _) => (Presence::Present, recorded, None),
    }
}

/// A recorded output's file, absent at classification and there by its verdict, judged from the verdict's metadata
/// `m`. P1, as at classification: a record without the hash vouches for a file whose size and mtime still match its
/// stamp (one moved away and back), and its currency decides. Any other file is read and hashed once.
fn appeared(
    m: &std::fs::Metadata,
    e: &ManifestEntry,
    job: &ResolvedJob,
    req: &BatchRequest,
    encoders: &EncoderVersions,
    bc6h: &Bc6hMaxNames,
) -> AtVerdict {
    let stamp = SourceStamp::of_metadata(m);
    if e.output_sha256.is_none() && stamp.is_some() && stamp == e.output_stamp {
        let currency = stamp_matched(e, job, req, encoders, bc6h);
        return (Presence::Present, Some(currency), None);
    }
    match owned(e, &job.output, true) {
        Ownership::NotOurs {
            observed: Observation::Absent,
            ..
        } => (Presence::Absent, Some(Currency::Stale), None),
        judged => (Presence::Present, Some(Currency::Stale), Some(judged)),
    }
}

/// The owned form of a job's `publish::Claim`, with the observation its write starts from (spec §3.2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ClaimSpec {
    recorded_sha256: Option<String>,
    legacy_stamp: Option<SourceStamp>,
    approved_sha256: Option<String>,
    any: bool,
    pub(crate) no_clobber: bool,
    pub(crate) first: Option<Observation>,
}

impl ClaimSpec {
    pub(crate) fn claim(&self) -> crate::publish::Claim<'_> {
        crate::publish::Claim {
            recorded_sha256: self.recorded_sha256.as_deref(),
            legacy_stamp: self.legacy_stamp,
            approved_sha256: self.approved_sha256.as_deref(),
            accept: None,
            any: self.any,
            no_clobber: self.no_clobber,
        }
    }
}

/// What a ready output's verdict saw, from which its job finishes its claim at its start (`claim_spec`, FS-C14): its
/// record, what was at its path, the ownership classification judged, whether any file present is ours (the mode is
/// `overwrite`, or the scope is `Foreign`), and the hash the scope approved for it.
struct ClaimInput<'a> {
    entry: Option<&'a ManifestEntry>,
    presence: Presence,
    ownership: Option<Ownership>,
    overwrite: bool,
    approved: Option<&'a str>,
}

impl ClaimInput<'_> {
    /// Whether the write is an ordinary new file under `if-changed`, the only one a copy may stand for (Note RE): the
    /// other modes ask for an encode, and an approval names a file that was there.
    fn creates(&self, req: &BatchRequest) -> bool {
        req.on_existing == OnExisting::IfChanged
            && self.presence == Presence::Absent
            && self.approved.is_none()
    }
}

/// The claim of a ready output the verdict writes, and its first observation (spec §3.2, C4). The first observation
/// is `Absent` for an output absent at the verdict, else the one classification made to judge it, else `observe_now`
/// (an output classification did not read: same stamp with its source changed, unrecorded under `overwrite`, or one
/// whose metadata could not be read without a record), which the run calls at the start of the job, on the pool
/// (FS-C14). The record vouches by its hash, or by its stamp only when it has no hash (P1). `overwrite` makes any file
/// present at the verdict ours. `approved` is carried whatever the verdict was, and at publication it alone decides
/// (Note LY). FS-C10: an output whose metadata or bytes could not be read is in an unknown state and gets neither the
/// record nor `any`; its claim is `no_clobber`, so it never selects the replacing writer, and a file found there, equal
/// bytes included, is kept. FS-C86: it keeps its approval, which can then only refuse: an approved path the worker
/// observes absent is refused (FS-C82), not created.
pub(crate) fn claim_spec(
    entry: Option<&ManifestEntry>,
    presence: Presence,
    ownership: Option<Ownership>,
    overwrite: bool,
    approved: Option<&str>,
    observe_now: impl FnOnce() -> Observation,
) -> ClaimSpec {
    let first = match (presence, ownership) {
        (Presence::Absent, _) => Observation::Absent,
        (_, Some(Ownership::Ours { observed } | Ownership::NotOurs { observed, .. })) => observed,
        _ => observe_now(),
    };
    let known = presence != Presence::Unknown && !matches!(first, Observation::Unreadable(_));
    let entry = entry.filter(|_| known);
    ClaimSpec {
        recorded_sha256: entry.and_then(|e| e.output_sha256.clone()),
        legacy_stamp: entry
            .filter(|e| e.output_sha256.is_none())
            .and_then(|e| e.output_stamp),
        approved_sha256: approved.map(str::to_owned),
        any: known && overwrite && presence == Presence::Present,
        no_clobber: !known,
        first: Some(first),
    }
}

/// `Overwrite` writes and `Skip` keeps whatever exists. Under `IfChanged` and `Reencode` an existing output is kept
/// when it has no record (`UnknownExisting`) or is not ours (`ChangedExisting`, Note LY); otherwise its currency
/// decides.
fn ready_verdict(
    policy: OnExisting,
    exists: bool,
    recorded: Option<Currency>,
    ownership: Option<&Ownership>,
) -> PreviewVerdict {
    match (policy, recorded) {
        _ if !exists => PreviewVerdict::WillWrite,
        (OnExisting::Overwrite, _) => PreviewVerdict::WillWrite,
        (OnExisting::Skip, _) => PreviewVerdict::OnExistingSkip,
        (_, None) => PreviewVerdict::UnknownExisting,
        _ if matches!(ownership, Some(Ownership::NotOurs { .. })) => {
            PreviewVerdict::ChangedExisting
        }
        (_, Some(Currency::Stale)) => PreviewVerdict::WillWrite,
        (_, Some(Currency::Current)) => PreviewVerdict::Current,
        (
            _,
            Some(Currency::Kept {
                older_encode,
                lower_target,
            }),
        ) => PreviewVerdict::Kept {
            older_encode,
            lower_target,
        },
    }
}

/// The request's `OverwriteScope` as it bears on one ready output (Note LY): `foreign` makes every file observed there
/// ours, and `approved` is the hash approved for it. Empty under `Overwrite` and `Skip`, which ignore the scope.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Scoped<'a> {
    pub(crate) foreign: bool,
    pub(crate) approved: Option<&'a str>,
}

/// `output`'s part of `req.overwrite`. Under `Approved` its `publish::path_key` is built to look it up, once per ready
/// output and only then.
pub(crate) fn scoped<'a>(req: &'a BatchRequest, output: &Path) -> Scoped<'a> {
    if !matches!(
        req.on_existing,
        OnExisting::IfChanged | OnExisting::Reencode
    ) {
        return Scoped::default();
    }
    match &req.overwrite {
        OverwriteScope::None => Scoped::default(),
        OverwriteScope::Foreign => Scoped {
            foreign: true,
            approved: None,
        },
        OverwriteScope::Approved(map) if map.is_empty() => Scoped::default(),
        OverwriteScope::Approved(map) => Scoped {
            foreign: false,
            // FS-C18: the folded key finds the approval, the exact path decides it.
            approved: map
                .get(&crate::publish::path_key(output))
                .filter(|(path, _)| path == output)
                .map(|(_, sha256)| sha256.as_str()),
        },
    }
}

/// A file kept as not Tessalith's (`UnknownExisting`, `ChangedExisting`) is written when the scope covers it; the
/// write's claim then decides (an approval of another hash refuses it there). One in an unknown state, or unreadable,
/// stays kept (FS-C10), as its write would refuse it.
fn scope_verdict(
    verdict: PreviewVerdict,
    scope: Scoped,
    presence: Presence,
    ownership: Option<&Ownership>,
) -> PreviewVerdict {
    let unreadable = matches!(
        ownership,
        Some(Ownership::NotOurs {
            observed: Observation::Unreadable(_),
            ..
        })
    );
    let covered =
        (scope.foreign || scope.approved.is_some()) && presence == Presence::Present && !unreadable;
    match verdict {
        PreviewVerdict::UnknownExisting | PreviewVerdict::ChangedExisting if covered => {
            PreviewVerdict::WillWrite
        }
        verdict => verdict,
    }
}

/// The preview's view of an approval (FS-C19): a write the scope approved is `ChangedSinceApproved` when the hash
/// classification already took of the file differs from the approved one, `WillWrite` when it matches, and
/// `WillWriteIfUnchanged` when it took none (the preview adds no read). The run decides at publication regardless.
fn preview_approval(
    verdict: PreviewVerdict,
    scope: Scoped,
    presence: Presence,
    ownership: Option<&Ownership>,
) -> PreviewVerdict {
    let (PreviewVerdict::WillWrite, Some(approved), Presence::Present) =
        (verdict, scope.approved, presence)
    else {
        return verdict;
    };
    match ownership {
        Some(Ownership::Ours { observed } | Ownership::NotOurs { observed, .. }) => {
            match observed {
                Observation::Present { sha256 } if sha256 == approved => verdict,
                Observation::Present { .. } => PreviewVerdict::ChangedSinceApproved,
                _ => verdict,
            }
        }
        None => PreviewVerdict::WillWriteIfUnchanged,
    }
}

/// The verdict on what is at `output`, the request's overwrite scope included, as a preview tells it.
fn preview_verdict(
    req: &BatchRequest,
    output: &Path,
    presence: Presence,
    recorded: Option<Currency>,
    ownership: Option<&Ownership>,
) -> PreviewVerdict {
    let exists = presence != Presence::Absent;
    let verdict = ready_verdict(req.on_existing, exists, recorded, ownership);
    let scope = scoped(req, output);
    let verdict = scope_verdict(verdict, scope, presence, ownership);
    preview_approval(verdict, scope, presence, ownership)
}

/// The record of a current output that the run reads and checks in place: it says the file was never validated, and it is
/// no Also copy's.
pub(crate) fn due_check<'a>(
    req: &BatchRequest,
    record: Option<&'a ManifestEntry>,
) -> Option<&'a ManifestEntry> {
    let asked = req.validate && req.on_existing == OnExisting::IfChanged;
    record.filter(|e| {
        asked && e.raw["validation"]["skipped"] == true && e.raw["copied_from"].is_null()
    })
}

/// A ready job as the run would judge it now. `ownership` says why a recorded output is not Tessalith's.
pub(crate) struct Judged<'a> {
    pub(crate) job: &'a ResolvedJob,
    key: String,
    pub(crate) record: Option<&'a ManifestEntry>,
    pub(crate) verdict: PreviewVerdict,
    pub(crate) ownership: Option<Ownership>,
}

/// Note PX: the verdict on a destination that was read and is due a write: the rules of a ready job whose record is stale.
/// `entry` is its record; `stamp` and `observed` are what was seen at `output`.
pub(crate) fn read_verdict(
    req: &BatchRequest,
    output: &Path,
    entry: Option<&ManifestEntry>,
    stamp: Option<SourceStamp>,
    observed: Observation,
) -> (PreviewVerdict, Option<Ownership>) {
    let presence = match observed {
        Observation::Absent => Presence::Absent,
        _ => Presence::Present,
    };
    // P1: a record without a hash vouches by its stamp.
    let vouched =
        |e: &ManifestEntry| e.output_sha256.is_none() && stamp.is_some() && e.output_stamp == stamp;
    let ownership = entry
        .filter(|e| !vouched(e))
        .map(|e| owned_as(e, observed, false));
    let recorded = entry.map(|_| Currency::Stale);
    let verdict = preview_verdict(req, output, presence, recorded, ownership.as_ref());
    (verdict, ownership)
}

/// The if-changed rule (spec §8, carry 13; Note JA, the owner: re-encode when the image changed, not when only our
/// encoder did; a different encoder type, weighting or a higher quality target re-encodes, a lower one does not).
///
/// - Not comparable, so `Stale` whatever `ev` says: no encoders, no preset, a newer schema, or no or an empty
///   encode version (a 1.x record, Note DM).
/// - `Stale`: another output stamp (Note Y1), a failed or missing validation (ruling O2), other sources or pack
///   roles, or another source SHA-256.
/// - The encode version: another `encode_version` for the sub-type, another encoder tag name (Note NL4: the part
///   before any `@sha256:`; the rgbcx patch only for BC1/BC3/BC4/BC5; on BC7 a `bc7e_fixes` of no known kernel
///   revision, [`RecordedRoute::Older`]), a BC1/BC3 `bc1_model` other than [`BC1_ENCODE_ID`], or a recorded `rdo` different from
///   the job's expected ID or absence of an ID (Note LP). With `ev` (the run's `--ev` scope covers the output)
///   `Stale`, else kept (`older_encode`). `encoders.bc7e_fixes` is not read: the expected route is the job's.
/// - The profile is authenticated with its recorded tokens when the hashes differ. Only comparable quality targets
///   can be kept. A target rise is stale and a drop sets `lower_target`.
/// - A BC7 record's route that differs from the job's at the recorded effort (`route_at`) is `Stale` (Note NL4), and so
///   is a name no route has. The one exception is the route 3.5.0 gave a job that takes the signed estimate now: the
///   same target by an older kernel, so it sets `older_encode` (Note PC4).
/// - Legacy BC7 and BC6H routes set `older_encode` (Note NK3), including equal-hash Fast records. The old radius-10
///   interpretation of `max` also applies at equal hashes (Note LI4).
/// - A BC6H record written at Max whose `bc6h_max` is older than `bc6h`, today's route names ([`bc6h_max_older`]), sets
///   `older_encode` (Note NN5); other records never read the field.
///
/// Neither flag gives `Current`. The record's `isa` is irrelevant to currency.
pub(crate) fn currency(
    e: &ManifestEntry,
    job: &ResolvedJob,
    encoders: &EncoderVersions,
    bc6h: &Bc6hMaxNames,
    ev: bool,
) -> Currency {
    // Note Y1: metadata only, and before any hashing.
    if e.output_stamp.is_none() || SourceStamp::of(&job.output) != e.output_stamp {
        return Currency::Stale;
    }
    currency_of(e, job, encoders, bc6h, ev, None, || {
        sources_unchanged(e, job)
    })
}

/// [`currency`] without a look at the output: `classify_ready_jobs` never asks about one that is no longer ours (Note
/// LY), and a copy compares its bytes (Note RE). `profile_sha256` is the hash of the job's profile where the caller has
/// it, and `sources` tells whether the record's sources are the job's.
pub(crate) fn currency_of(
    e: &ManifestEntry,
    job: &ResolvedJob,
    encoders: &EncoderVersions,
    bc6h: &Bc6hMaxNames,
    ev: bool,
    profile_sha256: Option<&str>,
    sources: impl FnOnce() -> bool,
) -> Currency {
    let Some(rec) = e.encoders.as_ref() else {
        return Currency::Stale;
    };
    if e.is_newer_schema()
        || e.preset.is_none()
        || e.encode_version.as_deref().is_none_or(str::is_empty)
    {
        return Currency::Stale;
    }
    let passed = e
        .raw
        .get("validation")
        .and_then(|v| v.get("passed"))
        .and_then(Value::as_bool)
        == Some(true);
    if !(passed && sources() && pack_roles_match(e, job) && pack_identity_matches(e, job)) {
        return Currency::Stale;
    }
    let format = job.profile.format;
    let fixes = (format == Format::Bc7).then(|| recorded_route(rec.bc7e_fixes.as_deref()));
    let older_encode = older_encode_tags(e, rec, fixes, &job.profile, encoders);
    if older_encode && ev {
        return Currency::Stale;
    }
    let Some(targets) = profile_targets(e, &job.profile, profile_sha256) else {
        return Currency::Stale;
    };
    // Note NL4 (A1-C17): one comparison, at the effort the record was written at, so a pure effort drop keeps a
    // weighted output as a lower target, while a shader pick, terrain path or route-table change is stale even when
    // the effort dropped too.
    let mut unsigned = false;
    match fixes {
        None | Some(RecordedRoute::Older) => {}
        Some(RecordedRoute::Invalid) => return Currency::Stale,
        Some(RecordedRoute::Is(was)) => {
            let now = route_at(job, targets.recorded_effort);
            // Note PC4: what the job would have recorded before the signed estimate is the same target, encoded by an
            // older kernel.
            unsigned = now == Bc7Route::PdmSigned
                && was == unsigned_route_at(job, targets.recorded_effort);
            if was != now && !unsigned {
                return Currency::Stale;
            }
        }
    }
    // Note NN5: the Max BC6H route tag, read at the effort the record was written at.
    let bc6h_older = format == Format::Bc6hUf16
        && targets.recorded_effort == Effort::Max
        && bc6h_max_older(rec.bc6h_max.as_deref(), bc6h);
    let older_encode = older_encode || unsigned || targets.older_route || bc6h_older;
    let lower_target = targets.lower_target;
    if older_encode && ev {
        return Currency::Stale;
    }
    if older_encode || lower_target {
        Currency::Kept {
            older_encode,
            lower_target,
        }
    } else {
        Currency::Current
    }
}

struct ProfileTargets {
    older_route: bool,
    lower_target: bool,
    /// The effort the record was written at: the job's own at equal profile hashes, else the authenticated one.
    recorded_effort: Effort,
}

/// A comparable profile with no target rise. Matching hashes avoid reading the stored Profile.
/// `sha256` is `p`'s hash where the caller has it.
fn profile_targets(e: &ManifestEntry, p: &Profile, sha256: Option<&str>) -> Option<ProfileTargets> {
    let now = match sha256 {
        Some(known) => std::borrow::Cow::Borrowed(known),
        None => std::borrow::Cow::Owned(profile_sha256(p).ok()?),
    };
    let f = p.format;
    let new = &p.encoder;
    if now == e.profile_sha256 {
        if new.bc45_search_radius == SearchRadius::Max
            && radius_rank(f, SearchRadius::Max).is_some()
            && old_max(e)
        {
            return None;
        }
        return Some(ProfileTargets {
            older_route: new.effort == Effort::Fast && legacy_fast(e, f),
            lower_target: false,
            recorded_effort: new.effort,
        });
    }

    let raw = e.raw.get("profile")?;
    let encoder = raw.get("encoder")?;
    let effort = encoder.get("effort")?.as_str()?;
    let radius = encoder.get("bc45_search_radius")?.as_str()?;
    let mut was = Profile::deserialize(raw).ok()?;
    if !authenticated_profile(&was, effort, radius, &e.profile_sha256) {
        return None;
    }
    let old_effort = was.encoder.effort;
    let old_radius = was.encoder.bc45_search_radius;
    let old_search = was.encoder.bc1_search;
    was.encoder.effort = new.effort;
    was.encoder.bc45_search_radius = new.bc45_search_radius;
    was.encoder.bc1_search = new.bc1_search;
    if profile_sha256(&was).ok()? != now {
        return None;
    }

    use std::cmp::Ordering::{Greater, Less};
    let moves = [
        effort_rank(f, new.effort).cmp(&effort_rank(f, old_effort)),
        radius_rank(f, new.bc45_search_radius).cmp(&recorded_radius_rank(e, f, old_radius, radius)),
        search_rank(f, new.bc1_search).cmp(&search_rank(f, old_search)),
    ];
    if moves.contains(&Greater) {
        return None;
    }
    let older_route = match (f, effort) {
        (Format::Bc7 | Format::Bc6hUf16, "veryfast")
        | (Format::Bc7, "slowest")
        | (Format::Bc6hUf16, "veryslow") => true,
        (_, "fast") => legacy_fast(e, f),
        _ => false,
    };
    Some(ProfileTargets {
        older_route,
        lower_target: moves.contains(&Less),
        recorded_effort: old_effort,
    })
}

fn authenticated_profile(p: &Profile, effort: &str, radius: &str, hash: &str) -> bool {
    let effort_member = match effort {
        "veryfast" | "basic" => Some("fast"),
        "veryslow" | "slowest" => Some("default"),
        // No released writer emitted `slow`.
        "slow" => return false,
        _ => None,
    };
    let Ok(mut json) = crate::manifest::profile_json(p) else {
        return false;
    };
    if effort_member.is_some_and(|canonical| {
        restore_profile_token(&mut json, "effort", canonical, effort).is_none()
    }) || (radius == "slowest"
        && restore_profile_token(&mut json, "bc45_search_radius", "default", radius).is_none())
    {
        return false;
    }
    crate::publish::sha256_hex(json.as_bytes()) == hash
}

/// The serialized Profile has unique member names. Require one whole-member match so the
/// hash cannot authenticate a shape that omits or duplicates the field.
fn restore_profile_token(json: &mut String, key: &str, canonical: &str, token: &str) -> Option<()> {
    let member = format!(r#""{key}":"{canonical}""#);
    let mut positions = json.match_indices(&member);
    let (start, _) = positions.next()?;
    if positions.next().is_some() {
        return None;
    }
    let end = start + member.len();
    json.replace_range(
        end - canonical.len() - 2..end,
        &serde_json::to_string(token).ok()?,
    );
    Some(())
}

/// Note NK3: through 3.3.x, `fast` selected BC7 L2 or BC6H L1.
/// shortcut: gap builds labelled 3.4.0 can still emit those routes. Add a build marker if
/// one of those builds is known to have reached users.
const FAST_WAS_LEGACY_THROUGH: [u32; 3] = [3, 3, u32::MAX];

fn legacy_fast(e: &ManifestEntry, f: Format) -> bool {
    matches!(f, Format::Bc7 | Format::Bc6hUf16)
        && record_age(&e.engine_version, FAST_WAS_LEGACY_THROUGH) != RecordAge::New
}

/// Note LI4: through engine 3.0.0, `bc45_search_radius = "max"` selected radius 10.
/// shortcut: 3.0.1 builds from before Note LI also wrote `max` for radius 10. Add a build
/// marker if one of those builds is known to have reached users.
const MAX_WAS_SLOWEST_THROUGH: [u32; 3] = [3, 0, 0];

/// Where a record's `engine_version` places it against a last version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecordAge {
    // At most the last version.
    Old,
    // Above it.
    New,
    // Missing, not a string, or not `X.Y.Z`: the manifest reader stores the first two as "".
    Unknown,
}

/// The age of engine version `v` (`X.Y.Z`, a `-pre` or `+build` suffix ignored) against `last`.
pub(crate) fn record_age(v: &str, last: [u32; 3]) -> RecordAge {
    let core = v.split(['-', '+']).next().unwrap_or_default();
    let mut parts = core.split('.');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(a), Some(b), Some(c), None) => {
            let (Ok(a), Ok(b), Ok(c)) = (a.parse(), b.parse(), c.parse()) else {
                return RecordAge::Unknown;
            };
            if [a, b, c] <= last {
                RecordAge::Old
            } else {
                RecordAge::New
            }
        }
        _ => RecordAge::Unknown,
    }
}

fn recorded_radius_rank(
    e: &ManifestEntry,
    f: Format,
    radius: SearchRadius,
    token: &str,
) -> Option<u8> {
    radius_rank(f, radius).map(|rank| {
        if token == "slowest" || (radius == SearchRadius::Max && old_max(e)) {
            2
        } else {
            rank
        }
    })
}

/// Whether the record was written by engine 3.0.0 or older, or by one that cannot be dated. It checks the age only;
/// the callers check that the radius is `max`.
fn old_max(e: &ManifestEntry) -> bool {
    record_age(&e.engine_version, MAX_WAS_SLOWEST_THROUGH) != RecordAge::New
}

/// The four Effort variants are declared in increasing target order.
fn effort_rank(f: Format, effort: Effort) -> Option<u8> {
    matches!(f, Format::Bc7 | Format::Bc6hUf16).then_some(effort as u8)
}

/// Rank 2 is reserved for historic standalone radius-10 records.
fn radius_rank(f: Format, r: SearchRadius) -> Option<u8> {
    matches!(f, Format::Bc3 | Format::Bc4 | Format::Bc5).then_some(match r {
        SearchRadius::Fast => 0,
        SearchRadius::Default => 1,
        SearchRadius::Max => 3,
    })
}

/// The BC1 search depth of format `f` (BC1, BC3's colour): `fast` below `default`; `None` elsewhere.
fn search_rank(f: Format, s: Bc1Search) -> Option<u8> {
    matches!(f, Format::Bc1 | Format::Bc3).then_some(match s {
        Bc1Search::Fast => 0,
        Bc1Search::Default => 1,
    })
}

pub struct Engine {
    registry: PresetRegistry,
}

/// Note PX26: an export into `folder` would take the place of a project file, of an input folder's project or of the one
/// `req`'s config belongs to.
pub(crate) fn refuse_project_files(req: &BatchRequest, folder: &Path) -> Result<(), EngineError> {
    let inputs = req.inputs.iter().filter(|p| p.is_dir()).cloned();
    let mut roots = inputs.chain(project_root(req));
    match roots.find_map(|r| crate::also::project_file_problem(&r, folder)) {
        Some(why) => Err(EngineError::Usage(why)),
        None => Ok(()),
    }
}

/// The folder `[files]` keys are relative to (DECISIONS N2, N4).
pub fn project_root(req: &BatchRequest) -> Option<PathBuf> {
    let first_dir = || req.inputs.first().filter(|p| p.is_dir()).cloned();
    if req.project_config_inline.is_some() {
        return first_dir();
    }
    match &req.project_config {
        // `--config sdc.toml` has an empty parent: that is the current directory.
        Some(p) => p.parent().map(crate::overrides::absolute_or_same),
        None => first_dir().filter(|d| d.join("sdc.toml").exists()),
    }
}

/// A config of a request, and what was taken out of it (Note PV). A file is cleaned at most once, and only when the
/// strict reading of it, or a check of the whole run that it causes, refuses it: a bad value that another layer hides
/// stays as it is, unsaid.
struct ConfigSource {
    config: ConfigFile,
    origin: Origin,
    /// `None` for a config the caller sent.
    path: Option<PathBuf>,
    /// The file's text until it is cleaned; `None` also for a config the caller sent, which is never cleaned here.
    text: Option<String>,
    skipped: Vec<Skipped>,
}

impl ConfigSource {
    fn load(path: &Path, origin: Origin) -> Result<Self, PresetError> {
        let text = crate::presets::config_text(path)?;
        let strict = ConfigFile::parse(&text, &path.display().to_string())
            .and_then(|c| judge_tables(&c, origin).map(|()| c));
        let mut source = ConfigSource {
            config: ConfigFile::default(),
            origin,
            path: Some(path.to_path_buf()),
            text: Some(text),
            skipped: vec![],
        };
        match strict {
            Ok(config) => source.config = config,
            Err(refusal) => source.clean().map_err(|_| refusal)?,
        }
        Ok(source)
    }

    /// Reads the file again without the settings that can't be used.
    fn clean(&mut self) -> Result<(), PresetError> {
        let (Some(path), Some(text)) = (&self.path, self.text.take()) else {
            return Ok(());
        };
        let name = match (self.origin, path.file_name()) {
            (Origin::Project, Some(name)) => name.to_string_lossy().into_owned(),
            _ => path.display().to_string(),
        };
        let table = crate::presets::config_table(&text, &name)?;
        (self.config, self.skipped) = typed_config(table, self.origin, &name)?;
        Ok(())
    }

    /// Whether the file has settings, by itself, that can't be used and that are still in it.
    fn is_refused(&self) -> bool {
        self.text.is_some() && judge(&self.config, self.origin).is_err()
    }
}

/// The user config and the project config: the inline one, `--config`, or the first input folder's `sdc.toml`.
fn config_sources(req: &BatchRequest) -> Result<[Option<ConfigSource>; 2], EngineError> {
    let load = |path: Option<PathBuf>, origin| {
        path.map(|p| ConfigSource::load(&p, origin))
            .transpose()
            .map_err(config_err)
    };
    let user = load(req.user_config.clone().filter(|p| p.exists()), Origin::User)?;
    let project = match &req.project_config_inline {
        Some(config) => Some(ConfigSource {
            config: config.clone(),
            origin: Origin::Project,
            path: None,
            text: None,
            skipped: req.project_skips.clone(),
        }),
        None => load(
            req.project_config.clone().or_else(|| {
                req.inputs
                    .first()
                    .filter(|p| p.is_dir())
                    .map(|p| p.join("sdc.toml"))
                    .filter(|p| p.exists())
            }),
            Origin::Project,
        )?,
    };
    Ok([user, project])
}

/// Whether `req`, or `above` (the project's config, for a choice of the user config), decides the lost `target` or
/// `preset` that `choice` is.
fn settles(req: &BatchRequest, above: Option<&ConfigFile>, choice: Option<ChoiceId>) -> bool {
    match choice {
        Some(ChoiceId::Target) => req.target.is_some() || above.is_some_and(|c| c.target.is_some()),
        Some(ChoiceId::Preset) => req.preset.is_some() || above.is_some_and(|c| c.preset.is_some()),
        _ => false,
    }
}

/// Settles what is decided anyway.
fn settle(req: &BatchRequest, sources: &mut [Option<ConfigSource>; 2]) {
    let [user, project] = sources;
    let above = project.as_ref().map(|p| &p.config);
    for s in user.iter_mut().flat_map(|s| &mut s.skipped) {
        s.settled = settles(req, above, s.choice);
    }
    for s in project.iter_mut().flat_map(|s| &mut s.skipped) {
        s.settled = settles(req, None, s.choice);
    }
}

/// Whether the list that came with an inline config stops a plan of `req` that is to be run, as [`Engine::check`] would.
pub(crate) fn has_open_choice(req: &BatchRequest) -> bool {
    let open = |s: &Skipped| s.choice.is_some() && !settles(req, None, s.choice);
    !req.plan_only && req.project_config_inline.is_some() && req.project_skips.iter().any(open)
}

/// What was taken out of the configs, the user's first. `--config` can name the user config: what both say about the one
/// file is there once.
fn skipped_settings(sources: &[Option<ConfigSource>; 2]) -> Vec<&Skipped> {
    let [user, project] = sources.each_ref().map(Option::as_ref);
    let [users, projects] = [user, project].map(|s| s.map_or(&[][..], |s| &s.skipped));
    let paths = user.and_then(|u| Some((u.path.as_ref()?, project?.path.as_ref()?)));
    let one_file = !users.is_empty()
        && !projects.is_empty()
        && paths.is_some_and(|(u, p)| crate::publish::same_file(u, p).unwrap_or(false));
    let said = |s: &Skipped| {
        let as_users = |u: &Skipped| Skipped {
            origin: s.origin,
            file: s.file.clone(),
            ..u.clone()
        };
        one_file && users.iter().any(|u| u.path == s.path && as_users(u) == *s)
    };
    let theirs = projects.iter().filter(|s| !said(s));
    users.iter().chain(theirs).collect()
}

/// Refuses to run a request that is only to be planned and looked at (`BatchRequest::plan_only`).
pub(crate) fn refuse_plan_only(req: &BatchRequest) -> Result<(), EngineError> {
    refuse_preview(req.plan_only)
}

fn refuse_preview(preview: bool) -> Result<(), EngineError> {
    if preview {
        return Err(EngineError::Usage(
            "this plan is only a preview and can't be exported; plan again for the export".into(),
        ));
    }
    Ok(())
}

/// What [`Engine::preflight`]'s checks resolve, kept for planning.
pub(crate) struct Setup {
    registry: PresetRegistry,
    user_config: Option<ConfigFile>,
    project_config: Option<ConfigFile>,
    target: Target,
    target_src: Provenance,
    preset_id: String,
    warnings: Vec<Warning>,
}

/// The global half of a plan ([`Engine::prepare`]): everything before the per-set work, owned, so
/// [`Engine::plan_sets`] can build its `ResolveCtx` from a borrow of it.
#[derive(Clone)]
pub(crate) struct Prepared {
    pub(crate) req: BatchRequest,
    // The fields below that are `Arc`s are shared by a skeleton patch's copy (Note LH5); a patch writes only
    // `req`, `project_config`, `file_scopes`, `typed` (replaced whole) and, through `Arc::make_mut`, `sets`.
    pub(crate) registry: Arc<PresetRegistry>,
    pub(crate) user_config: Option<Arc<ConfigFile>>,
    pub(crate) project_config: Option<ConfigFile>,
    pub(crate) target: Target,
    pub(crate) target_src: Provenance,
    pub(crate) preset_id: String,
    pub(crate) files: Arc<Vec<InputFile>>,
    /// `group_sets_with`'s sets, before `drop_typed_roles` and the joins.
    pub(crate) grouped: Arc<Vec<TextureSet>>,
    /// The sets after [`join_members`], before set edits.
    pub(crate) joined: Arc<Vec<TextureSet>>,
    /// The sets of [`group_files`], before a generated map that loses to a real one leaves its set.
    pub(crate) made: Arc<Vec<TextureSet>>,
    /// Final membership, before the predicted packing suffixes. Sorted by key: `set_by_key` and the joins search it,
    /// so every producer (grouping, set edits, scope filters) must keep that order.
    pub(crate) sets: Arc<Vec<TextureSet>>,
    // A skeleton patch changes suffixes, never set keys, shader choices or file identities (Note TN).
    explicit: Arc<BTreeMap<String, Shader>>,
    stale_shaders: Arc<Vec<String>>,
    no_set: Arc<BTreeSet<PathBuf>>,
    pub(crate) file_scopes: FileScopes,
    pub(crate) hand: Arc<Vec<Option<crate::helper::HelperRole>>>,
    pub(crate) typed: Arc<BTreeSet<usize>>,
    pub(crate) dup_idx: Arc<BTreeSet<usize>>,
    /// Kept landscape input index to the plain input winning its path.
    plain_winners: BTreeMap<usize, usize>,
    /// The detail maps in `dup_idx`, a list per set.
    details: Arc<Vec<Vec<usize>>>,
    pub(crate) gen_replaced: Arc<Vec<SkippedFile>>,
    pub(crate) packed_outputs: Arc<BTreeMap<(String, String), PathBuf>>,
    /// Note RL9: the output each file of `BatchRequest::prefixed_outputs` has without its explicit path, by input path.
    own_names: Arc<BTreeMap<PathBuf, PathBuf>>,
    pub(crate) outputs: BTreeMap<PathBuf, PathBuf>,
    /// The entries discovery could not read. `plan_full` moves them to its plan, so no skeleton copies them.
    unreadable: Vec<(PathBuf, String)>,
}

impl Prepared {
    /// The pass-1 `ResolveCtx` over this skeleton ([`base_ctx`]).
    pub(crate) fn ctx(&self) -> ResolveCtx<'_> {
        base_ctx(
            &self.req,
            self.target,
            &self.registry,
            &self.preset_id,
            self.user_config.as_deref(),
            self.project_config.as_ref(),
            &self.file_scopes,
        )
    }
}

/// What [`group_files`] reads beside the files.
pub(crate) struct GroupInputs<'a> {
    pub(crate) req: &'a BatchRequest,
    pub(crate) target: Target,
    pub(crate) registry: &'a PresetRegistry,
    pub(crate) preset_id: &'a str,
    pub(crate) user_config: Option<&'a ConfigFile>,
    pub(crate) project_config: Option<&'a ConfigFile>,
    pub(crate) scope_root: Option<&'a Path>,
}

/// The sets of a plan's files, and what making them worked out.
pub(crate) struct Grouping {
    pub(crate) file_scopes: FileScopes,
    pub(crate) hand: Vec<Option<crate::helper::HelperRole>>,
    pub(crate) typed: BTreeSet<usize>,
    pub(crate) grouped: Vec<TextureSet>,
    pub(crate) joined: Vec<TextureSet>,
    pub(crate) sets: Vec<TextureSet>,
    pub(crate) explicit: BTreeMap<String, Shader>,
    stale_shaders: Vec<String>,
    pub(crate) stale: Vec<crate::sets::StaleEdit>,
}

/// Steps 2 and 3 of `prepare`'s planning sequence, on files that have their `[inputs]` and canonical output names. It
/// reads no disk, so `Skeleton::regroup` asks it what other names would give.
pub(crate) fn group_files(
    inputs: &GroupInputs,
    files: &[InputFile],
) -> Result<Grouping, EngineError> {
    let &GroupInputs {
        req,
        target,
        registry,
        preset_id,
        user_config,
        project_config,
        scope_root,
    } = inputs;
    let mut sets = group_only_with(files, registry.alias_table());
    let (file_overrides, mut file_allow) = match project_config {
        Some(c) => c.file_entries().map_err(config_err)?,
        None => (vec![], BTreeMap::new()),
    };
    for (k, codes) in &req.file_allow {
        file_allow
            .entry(k.clone())
            .or_default()
            .extend(codes.iter().copied());
    }
    // Note DW: the pinned files that are a set's diffuse member (no suffix, or `_d`).
    let skin_pinned = match scope_root {
        Some(root) if !req.pinned_files.is_empty() => {
            let index = crate::overrides::KeyIndex::new(root, files);
            req.pinned_files
                .iter()
                .flat_map(|k| index.hits(k).iter().copied())
                .filter(|&i| {
                    let stem = files[i].rel.file_stem().unwrap_or_default();
                    matches!(
                        crate::group::split_suffix_with(
                            &stem.to_string_lossy(),
                            registry.alias_table()
                        )
                        .suffix
                        .as_deref(),
                        None | Some("d")
                    )
                })
                .collect()
        }
        _ => BTreeSet::new(),
    };
    let mut file_scopes = FileScopes {
        root: scope_root.map(Path::to_path_buf),
        overrides: file_overrides,
        allow: file_allow,
        skin_pinned,
        globs: GlobHits::of(&req.overrides),
        ..FileScopes::default()
    };
    file_scopes.index(files);
    // Note PT: a file a glob names counts even when it gets no settings (a skipped DDS, an unread image).
    if file_scopes.globs.is_some() {
        for f in files {
            file_scopes.note_globs(f);
        }
    }
    // Fuzz-5, Fuzz-22: the skin evidence a set with a fuzz map reads (`set_is_advanced_skin`), from a ctx of its
    // own that is dropped before the sets are stored. Each image's hand-set role is read here once (it reads
    // neither field).
    let hand: Vec<Option<crate::helper::HelperRole>>;
    // Note PY7: the files whose table gives them a type that is no diffuse.
    let mut typed_other: BTreeSet<usize> = BTreeSet::new();
    {
        let ctx = base_ctx(
            req,
            target,
            registry,
            preset_id,
            user_config,
            project_config,
            &file_scopes,
        );
        hand = files.iter().map(|f| hand_role(&ctx, f)).collect();
        // shortcut: a sub-type a `[[rules]]` entry names is not seen (rules need the analysis), as in `is_typed`;
        // revisit if a rule names a skin sub-type.
        file_scopes.skin_typed = (0..files.len())
            .filter(|&i| {
                let st = crate::policy::subtype_override(&ctx, &files[i]);
                if !req.set_edits.is_empty() && st.is_some_and(|st| !st.is_diffuse()) {
                    typed_other.insert(i);
                }
                st.is_some_and(Subtype::is_skin)
            })
            .collect();
        file_scopes.hand_fuzz = (0..files.len())
            .filter(|&i| hand[i] == Some(crate::helper::HelperRole::Raw(RawMap::Fuzz)))
            .collect();
    }
    let ctx = base_ctx(
        req,
        target,
        registry,
        preset_id,
        user_config,
        project_config,
        &file_scopes,
    );
    let typed: BTreeSet<usize> = (0..files.len())
        .filter(|&i| is_typed(&ctx, &files[i], hand[i]))
        .collect();
    // The skeleton keeps the grouping before the joins, so a patch can rerun them (fast re-plan).
    let grouped = sets.clone();
    drop_typed_roles(&mut sets, files, &typed);
    let explicit = pre_edit_shaders(req, &sets);
    join_members(
        &mut sets,
        files,
        registry.alias_table(),
        &ctx,
        &hand,
        &explicit,
    );
    let joined = sets.clone();
    let stale = crate::sets::apply_set_edits(
        &mut sets,
        files,
        scope_root,
        &req.output_root,
        registry.alias_table(),
        &req.set_edits,
    );
    // A touched set's suffixes were rebuilt from its members' names.
    drop_typed_roles(&mut sets, files, &typed);
    // Note HG2: decided on the edited sets, so a created or renamed set is shared by the same rule.
    let (explicit, stale_shaders) = explicit_shaders(req, &sets);
    if target == Target::Cs {
        crate::group::mark_shared_skin(&mut sets, files, registry.alias_table(), &explicit);
    }
    // Note PY7: before the explicit paths, which move an output and not its name.
    if !req.set_edits.is_empty() {
        file_scopes.own_diffuses =
            pack::plan::own_diffuses(&sets, &joined, files, registry.alias_table(), |i| {
                hand[i].is_some_and(|r| r != crate::helper::HelperRole::NotHelper)
                    || typed_other.contains(&i)
            });
    }
    Ok(Grouping {
        hand,
        typed,
        grouped,
        joined,
        sets,
        explicit,
        stale_shaders,
        stale,
        file_scopes,
    })
}

/// The pass-1 `ResolveCtx` (no shader picks). `prepare` and `plan_sets` both build theirs here, so the two cannot
/// drift.
fn base_ctx<'a>(
    req: &'a BatchRequest,
    target: Target,
    registry: &'a PresetRegistry,
    preset_id: &'a str,
    user_config: Option<&'a ConfigFile>,
    project_config: Option<&'a ConfigFile>,
    file_scopes: &'a FileScopes,
) -> ResolveCtx<'a> {
    ResolveCtx {
        target,
        registry,
        preset: preset_id,
        user_config,
        project_config,
        overrides: &req.overrides,
        accept: req.accept,
        allow: &req.allow,
        files: file_scopes,
        shaders: &NO_SHADERS,
        mesh_alpha: &req.mesh_alpha,
        edge_evidence: &req.edge_evidence,
        export: req.export_root.as_deref().unwrap_or(&req.output_root),
    }
}

/// The head of the BV2 writer dedupe's IN-DUPLICATE reason, which the fast re-plan skeleton reads back.
pub(crate) const BV2_REASON: &str = "two outputs map to one path ";

/// A DDS input that `ctx` re-encodes (otherwise it is IN-DDS-SKIPPED).
pub(crate) fn reencodes(ctx: &ResolveCtx, f: &InputFile) -> bool {
    f.kind == InputKind::Dds && crate::policy::reencode_requested(ctx, f)
}

/// Note HE7: the images that write nothing of their own (a raw map, a skin `_f`): pack planning
/// consumes them or reports them unused, so two of one name are not duplicates and `prepare` leaves them out of the
/// `IN-DUPLICATE` comparison. The first by path feeds the channel (M13). The fast re-plan runs this on the old and the
/// new state, so an edit that moves any file in or out is seen.
/// shortcut: a file a `[[rules]]` entry types is invisible here (rules need the analysis); the BV2 writer dedupe
/// catches two of those, so none writes twice. Revisit if a rule needs the pre-pass to see it.
/// shortcut: a fuzz map the set reads as the PBR fuzz texture (Fuzz-1a) counts here by its raw name, although it
/// writes `<base>_f.dds`; two that would both write it are left to the BV2 writer dedupe (JQ40). Revisit if the
/// pre-pass must see the reading.
pub(crate) fn waiting_images(
    ctx: &ResolveCtx,
    target: Target,
    sets: &[TextureSet],
    files: &[InputFile],
    typed: &BTreeSet<usize>,
    hand: &[Option<crate::helper::HelperRole>],
) -> BTreeSet<PathBuf> {
    let mut waits = BTreeSet::new();
    for set in sets {
        let mut predicted = set.clone();
        let skin_fuzz = skin_fuzz(ctx, set, files);
        predict_suffixes(&mut predicted, skin_fuzz, target, false, files, typed, hand);
        for &i in set.members.iter().filter(|i| !typed.contains(i)) {
            let f = &files[i];
            let writes_nothing = match hand[i] {
                Some(r) => matches!(r, crate::helper::HelperRole::Raw(_)),
                None => {
                    pack::plan::raw_role(f).is_some() || pack::plan::is_skin_f(ctx, &predicted, f)
                }
            };
            if f.kind == InputKind::Image && writes_nothing {
                waits.insert(f.path.clone());
            }
        }
    }
    waits
}

/// The `skin_fuzz` argument of [`predict_suffixes`]: whether `set` (not yet predicted) is Advanced skin, read from its
/// first member; false for a set with no members.
pub(crate) fn skin_fuzz(ctx: &ResolveCtx, set: &TextureSet, files: &[InputFile]) -> bool {
    set.members
        .first()
        .is_some_and(|&i| pack::plan::set_is_advanced_skin(ctx, set, &files[i]))
}

/// Note DY: an image's hand-set `helper.role`.
pub(crate) fn hand_role(ctx: &ResolveCtx, f: &InputFile) -> Option<crate::helper::HelperRole> {
    (f.kind == InputKind::Image)
        .then(|| crate::policy::helper_requested(ctx, f).role)
        .flatten()
}

/// Fuzz-1a checks file overrides and hand roles on fuzz map images.
/// A rule's type does not vote here. The shader check uses the final job instead (Note TF2).
pub(crate) fn untyped_fuzz_map(ctx: &ResolveCtx, f: &InputFile) -> bool {
    crate::group::is_fuzz_map_image(f)
        && hand_role(ctx, f).is_none()
        && !crate::policy::subtype_requested(ctx, f)
}

/// Fuzz-1a: on cs, `set` (with no `_f` of its own) reads its fuzz map as the PBR fuzz texture by the picks in
/// `ctx.shaders` (`pack::plan::fuzz_reading`); the map is untyped and not hand-set, or typed `pbr_fuzz`. Such a set
/// writes `<base>_f.dds`, so its other members (6c) and its `set_resolved` read it with `f`.
// shortcut: only members can supply the PBR marker. A hand-written share alone warns on the
// borrowing set (TK1). Revisit when one file can have two jobs (F10).
pub(crate) fn pbr_read_fuzz(ctx: &ResolveCtx, set: &TextureSet, files: &[InputFile]) -> bool {
    ctx.target == Target::Cs
        && pack::plan::pbr_f_members(ctx, set, files).next().is_none()
        && set
            .members
            .iter()
            .map(|&i| &files[i])
            .find(|f| {
                untyped_fuzz_map(ctx, f)
                    || (crate::group::is_fuzz_map_image(f)
                        && crate::policy::subtype_override(ctx, f) == Some(Subtype::PbrFuzz))
            })
            .is_some_and(|fm| {
                pack::plan::fuzz_reading(ctx, set, fm) == pack::plan::FuzzReading::Pbr
            })
}

/// Fuzz-1a: a copy of `set` whose suffixes hold the `f` its PBR-read fuzz map writes, as M7 adds a predicted `_rmaos`.
fn with_f(set: &TextureSet) -> TextureSet {
    let mut c = set.clone();
    c.suffixes.insert("f".into());
    c
}

/// Fuzz-1a (Note JQ52): the set member `f` of `set` is typed and checked against. In a set of `f_sets` (its fuzz map
/// is read as the PBR fuzz texture, `pbr_read_fuzz`) the other members read [`with_f`]; the fuzz map itself reads the
/// real set, whose rename guard (JQ37) and `_f` arm read the set's own `f`. 6c, the fill step and the shader map check
/// (`map_members`) all ask here, so a member is typed and checked against one set. The set itself never gains `f`.
/// Note JQ53: a set of `f_sets` whose suffixes hold `f` has no `_f` of its own (`pack::plan::pbr_f_members`): its `f` is a
/// kept DDS, the fuzz map's earlier output. The fuzz map reads a copy without it, so policy's Fuzz-4 test and
/// `fuzz_f_output`'s guard see no `_f` and the map still writes `<base>_f.dds`.
fn member_set<'a>(
    set: &'a TextureSet,
    f: &InputFile,
    f_sets: &BTreeSet<String>,
) -> std::borrow::Cow<'a, TextureSet> {
    if !f_sets.contains(&set.key) {
        std::borrow::Cow::Borrowed(set)
    } else if !crate::group::is_fuzz_map_image(f) {
        std::borrow::Cow::Owned(with_f(set))
    } else if set.suffixes.contains("f") {
        let mut c = set.clone();
        c.suffixes.remove("f");
        std::borrow::Cow::Owned(c)
    } else {
        std::borrow::Cow::Borrowed(set)
    }
}

/// Trace-debug 2026-10-16 #4: a raw map whose sub-type was requested is an ordinary file (spec §4.4), as
/// `plan_packing` treats it, so its role leaves the set's suffixes (unless another raw member has it) and Advanced
/// skin detection and the `auto` prediction follow the recipe actually built. Note DY: a hand role `none` makes a raw
/// map an ordinary file, like a requested sub-type; any other hand role wins over a requested sub-type (ruling 13).
/// shortcut: rule-named sub-types are not seen here (rules need the analysis); revisit if a rule names one.
pub(crate) fn is_typed(
    ctx: &ResolveCtx,
    f: &InputFile,
    hand: Option<crate::helper::HelperRole>,
) -> bool {
    pack::plan::raw_role(f).is_some()
        && match hand {
            Some(r) => r == crate::helper::HelperRole::NotHelper,
            None => crate::policy::subtype_requested(ctx, f),
        }
}

/// Each typed raw member's role leaves its set's suffixes unless an untyped raw member has it too. A shared file
/// counts as a member (Note HH1).
pub(crate) fn drop_typed_roles(
    sets: &mut [TextureSet],
    files: &[InputFile],
    typed: &BTreeSet<usize>,
) {
    for set in sets.iter_mut() {
        let role = |i: usize| pack::plan::raw_role(&files[i]).map(|r| r.id());
        let (typed_m, raw_m): (Vec<usize>, Vec<usize>) = set
            .members
            .iter()
            .chain(&set.shares)
            .partition(|i| typed.contains(i));
        for r in typed_m.into_iter().filter_map(role) {
            if !raw_m.iter().any(|&j| role(j) == Some(r)) {
                set.suffixes.remove(r);
            }
        }
    }
}

/// The membership joins of grouping, in `prepare`'s order.
pub(crate) fn join_members(
    sets: &mut Vec<TextureSet>,
    files: &[InputFile],
    aliases: &BTreeMap<String, String>,
    ctx: &ResolveCtx,
    hand: &[Option<crate::helper::HelperRole>],
    explicit: &BTreeMap<String, Shader>,
) {
    // Note DY: a hand-set helper with no recognised suffix (`x_mask`) joins set `x` when it exists.
    crate::group::join_helpers(sets, files, aliases, |i| {
        hand[i].is_some_and(|r| r != crate::helper::HelperRole::NotHelper)
    });
    // Final review I3 (DECISIONS Note R): `x_wet` joins set `x` as its skin `_wet` member only on cs and only
    // when `x` is Advanced skin. Before set edits, so they see the joined set like any automatic one.
    // shortcut: a set skin only by its chosen shader (Note DV7) is not seen here, unless it is shared (Note HG2, which
    // `set_is_advanced_skin` reads); use `explicit` here too if such a project needs its `_wet` joined.
    if ctx.target == Target::Cs {
        crate::group::mark_shared_skin(sets, files, aliases, explicit);
        let is_skin = |s: &TextureSet| {
            s.members
                .first()
                .is_some_and(|&i| pack::plan::set_is_advanced_skin(ctx, s, &files[i]))
        };
        join_skin_wet(sets, files, aliases, is_skin);
    }
    // Note GW1: `x_detail_n` joins any detail host, on every target (Landscape is on both).
    join_detail_n(sets, files, aliases, detail_host(ctx, files, explicit));
}

/// Note GW1: a set takes the detail names `_detail`, `_detailnorm` and `_detail_n` as one map when it is an Advanced skin
/// set (cs), or is landscape by its path (`suggest::landscape_path`) or by an explicit Landscape or PBR Landscape.
/// shortcut: a Landscape picked later (from a mesh) is not seen here, so such a set needs an explicit shader for
/// `_detail_n`; `plan_sets` repeats the IN-DUPLICATE rule after the pick.
pub(crate) fn detail_host<'a>(
    ctx: &'a ResolveCtx<'a>,
    files: &'a [InputFile],
    explicit: &'a BTreeMap<String, Shader>,
) -> impl Fn(&TextureSet) -> bool + 'a {
    move |s| {
        let first = s.members.first().map(|&i| &files[i]);
        first.is_some_and(|f| {
            (ctx.target == Target::Cs && pack::plan::set_is_advanced_skin(ctx, s, f))
                || crate::suggest::landscape_path(&f.game_path)
        }) || matches!(
            explicit.get(&s.key),
            Some(Shader::Landscape | Shader::PbrLandscape)
        )
    }
}

/// Spec §6.4 "Set membership", DECISIONS Note M7: a recipe's output joins its set before anything resolves.
/// Note AZ: a set explicitly given complex material predicts the complex `_m` (the auto pick comes later and needs
/// a member already typed complex_material, so it never adds a suffix of its own).
/// Fuzz-1: a fuzz map read from its name counts only when `skin_fuzz` (the set reads it as the skin mask,
/// `pack::plan::set_is_advanced_skin` on the set before prediction); a hand-set fuzz role always counts.
pub(crate) fn predict_suffixes(
    set: &mut TextureSet,
    skin_fuzz: bool,
    target: Target,
    complex: bool,
    files: &[InputFile],
    typed: &BTreeSet<usize>,
    hand: &[Option<crate::helper::HelperRole>],
) {
    // Note HH1: a shared helper's role is read as a member's.
    let roles: BTreeSet<RawMap> = set
        .members
        .iter()
        .chain(&set.shares)
        .filter(|i| !typed.contains(i))
        .filter_map(|&i| match hand[i] {
            Some(crate::helper::HelperRole::Raw(r)) => Some(r),
            Some(_) => None,
            None => pack::plan::raw_role(&files[i]).filter(|&r| skin_fuzz || r != RawMap::Fuzz),
        })
        .collect();
    for s in pack::predicted_suffixes(target, complex, &roles) {
        set.suffixes.insert(s.to_string());
    }
}

/// Whether `set` (its predicted suffixes included) is a PBR set, as its `set_resolved` reports it; `None` for a set
/// with no members.
pub(crate) fn set_is_pbr(target: Target, set: &TextureSet, files: &[InputFile]) -> Option<bool> {
    let &first = set
        .members
        .iter()
        .find(|&&i| files[i].kind == InputKind::Image)
        // Note FI2: an all-DDS set resolves too; `first` only feeds `is_pbr_set`'s game path.
        .or_else(|| set.members.first())?;
    Some(is_pbr_set(&SuggestContext {
        target,
        suffix: None,
        game_path: &files[first].game_path,
        set_suffixes: &set.suffixes,
        alpha: AlphaContent::None,
        is_float: false,
        advanced_skin: false,
        // Only `is_pbr_set` reads this context, and it never asks whether a file waits.
        may_wait: false,
    }))
}

impl Engine {
    pub fn new() -> Result<Self, EngineError> {
        Ok(Engine {
            registry: PresetRegistry::builtin().map_err(|e| EngineError::Fatal(e.to_string()))?,
        })
    }

    pub fn registry(&self) -> &PresetRegistry {
        &self.registry
    }

    /// [`Engine::preflight`]'s checks of `req`, kept for [`Engine::plan_checked`]: a caller that needs the config before
    /// the plan ([`Checked::export`]) has it checked once.
    pub fn check(&self, req: BatchRequest) -> Result<Checked, EngineError> {
        req.check_prefixes()?;
        let setup = self.setup(&req)?;
        Ok(Checked { req, setup })
    }

    /// [`Engine::plan_cached`] of a request that is checked already.
    pub fn plan_checked(
        &self,
        checked: Checked,
        rep: &Reporter,
        cancel: &CancelToken,
        cache: &AnalysisCache,
    ) -> Result<Plan, EngineError> {
        let Checked { req, setup } = checked;
        self.plan_of(&req, Some(setup), None, rep, cancel, cache)
            .map(|(plan, ..)| plan)
    }

    /// Spec §8 up-front checks without reading any input: load the preset files and the configs (the user
    /// config, `--config` or the first input folder's `sdc.toml`), resolve the target and preset, and build every
    /// profile with each rule and `--set` value. One that can't be read or built is an error (exit 2); a value outside
    /// its range is not, and fails the files it reaches in the plan. `plan` runs the same checks first; `inspect` calls
    /// this on its own so a DDS-only or empty input is held to them too (Codex-CLI 2). A setting of a config file that
    /// can't be used is skipped and listed; a choice the user still has to make is an error (Note PV).
    pub fn preflight(&self, req: &BatchRequest) -> Result<Preflight, EngineError> {
        self.setup(req).map(|s| Preflight {
            warnings: s.warnings,
            file_entries: s.project_config.is_some_and(|c| !c.files.is_empty()),
        })
    }

    fn setup(&self, req: &BatchRequest) -> Result<Setup, EngineError> {
        refuse_project_files(req, req.export_root.as_ref().unwrap_or(&req.output_root))?;
        let mut registry = self.registry.clone();
        // What the presets need the user to choose. The checks go on, to ask for everything at once.
        let mut asked = vec![];
        match registry.add_user(req.user_presets.as_deref(), &req.preset_files) {
            Ok(_) => {}
            Err(PresetError::NeedsChoice(asks)) => asked = asks,
            Err(e) => return Err(config_err(e)),
        }
        let mut sources = config_sources(req)?;
        let mut checked = check_sources(req, &registry, &sources);
        if matches!(checked, Err(EngineError::Config(_))) {
            // A file that can't be used even so keeps the error it has.
            let mut cleaned = false;
            for s in sources.iter_mut().flatten().filter(|s| s.is_refused()) {
                cleaned |= s.clean().is_ok();
            }
            if cleaned {
                checked = check_sources(req, &registry, &sources);
            }
        }
        let chosen = chosen_of(req, &sources);
        // The default stands in for a chosen preset without its base, and passes.
        let lost = |r: &PresetRegistry| r.missing_from(chosen.as_deref()?).map(str::to_string);
        if matches!(checked, Err(EngineError::Config(_))) || lost(&registry).is_some() {
            match clean_presets(req, &mut registry, &sources) {
                Ok(false) => {}
                Ok(true) => checked = check_sources(req, &registry, &sources),
                Err(PresetError::NeedsChoice(asks)) => asked.extend(asks),
                Err(e) => checked = Err(config_err(e)),
            }
        }
        settle(req, &mut sources);
        let skipped = skipped_settings(&sources);
        // Before the check's own error, which can come from what is used meanwhile.
        let mut open: Vec<String> = skipped.iter().filter_map(|s| s.ask()).collect();
        // A preview goes on without a preset of the folder, but not without a file that was given.
        let stops = !asked.is_empty();
        let in_use = chosen
            .as_deref()
            .into_iter()
            .chain(registry.alias_presets());
        let mut reasons = vec![];
        for e in registry.missing_reasons(in_use) {
            match e {
                PresetError::NeedsChoice(asks) => {
                    for ask in asks {
                        if !asked.contains(&ask) {
                            asked.push(ask);
                        }
                    }
                }
                e => reasons.push(e.to_string()),
            }
        }
        if stops || (!(open.is_empty() && asked.is_empty()) && !req.plan_only) {
            if !asked.is_empty() {
                open.push(PresetError::NeedsChoice(asked).to_string());
                open.extend(reasons);
            }
            return Err(EngineError::Config(open.join("\n")));
        }
        let lost = lost(&registry);
        let lost = lost.as_deref();
        if let Some(id) = lost.filter(|id| !req.plan_only || Some(*id) != chosen.as_deref()) {
            let unknown = PresetError::Unknown(id.to_string());
            return Err(preset_err(registry.name_refused(unknown)));
        }
        let (target, target_src, preset_id) = checked?;
        let said = lost.and_then(|id| registry.refused_as(id));
        let mut warnings = registry.warnings_without(said.as_slice());
        let missing = lost.and_then(|id| missing_preset(req, &registry, &sources, id));
        let theirs = req.project_config_inline.is_some();
        warnings.extend(
            skipped
                .iter()
                .filter(|s| !(theirs && s.origin == Origin::Project))
                .map(|s| s.warning()),
        );
        warnings.extend(missing.map(|entry| entry.warning()));
        let [user_config, project_config] = sources.map(|s| s.map(|s| s.config));
        Ok(Setup {
            registry,
            user_config,
            project_config,
            target,
            target_src,
            preset_id,
            warnings,
        })
    }

    /// Discover, group, load, analyse and resolve every input, emitting `batch_started`, `file_discovered`,
    /// `set_resolved`, `file_planned` and every warning. Presets, configs, rules and `--set` values are
    /// checked first ([`Engine::preflight`]): one it refuses is an error (exit 2) before any file is read, and a value
    /// outside its range fails each file it reaches (`CFG-INVALID`).
    /// Once `cancel` is set, no further file is loaded; those files are returned in `Plan::cancelled`. Each file's
    /// Load, Analyse and Resolve run under `catch_unwind`: a panic fails that file alone (`Plan::failed`).
    pub fn plan(
        &self,
        req: BatchRequest,
        rep: &Reporter,
        cancel: &CancelToken,
    ) -> Result<Plan, EngineError> {
        self.plan_cached(req, rep, cancel, &AnalysisCache::default())
    }

    /// [`Engine::plan`] reusing `cache`: a file whose size and modification time are unchanged is not reloaded, and
    /// neither is a packed image whose recipe and sources are unchanged (M3a spec §4.4).
    pub fn plan_cached(
        &self,
        req: BatchRequest,
        rep: &Reporter,
        cancel: &CancelToken,
        cache: &AnalysisCache,
    ) -> Result<Plan, EngineError> {
        self.plan_full(&req, rep, cancel, cache)
            .map(|(plan, ..)| plan)
    }

    /// The files `req` names, as [`Engine::plan`] looks for them.
    pub fn find_inputs(&self, req: &BatchRequest) -> Result<Found, EngineError> {
        let _span = profile::span(Timing::PlanDiscover);
        let skip = req.skip_root.as_deref();
        let own: &[PathBuf] = if req.own_layout_only {
            &[]
        } else {
            &req.own_exports
        };
        find(&req.inputs, &req.output_root, req.recursive, skip, own)
            .map_err(|e| EngineError::Usage(format!("discover: {e}")))
    }

    /// [`Engine::plan`] of the files [`Engine::find_inputs`] gave for the same `req`, so that a caller which reports on
    /// them itself speaks of the same ones.
    pub fn plan_found(
        &self,
        req: BatchRequest,
        found: Found,
        rep: &Reporter,
        cancel: &CancelToken,
    ) -> Result<Plan, EngineError> {
        self.plan_of(
            &req,
            None,
            Some(found),
            rep,
            cancel,
            &AnalysisCache::default(),
        )
        .map(|(plan, ..)| plan)
    }

    /// The one composition of a full plan: [`Engine::prepare`] then every set through [`Engine::plan_sets`].
    /// Also returns the `Prepared`, the PBR set keys and the keys of the sets read with `f` (Fuzz-1a), which a
    /// session keeps as its skeleton.
    pub(crate) fn plan_full(
        &self,
        req: &BatchRequest,
        rep: &Reporter,
        cancel: &CancelToken,
        cache: &AnalysisCache,
    ) -> Result<(Plan, Prepared, BTreeSet<String>, BTreeSet<String>), EngineError> {
        req.check_prefixes()?;
        self.plan_of(req, None, None, rep, cancel, cache)
    }

    /// [`Engine::plan_full`], with `setup` when `req` is checked already, and of `found` when the caller has looked for the
    /// files already.
    fn plan_of(
        &self,
        req: &BatchRequest,
        setup: Option<Setup>,
        found: Option<Found>,
        rep: &Reporter,
        cancel: &CancelToken,
        cache: &AnalysisCache,
    ) -> Result<(Plan, Prepared, BTreeSet<String>, BTreeSet<String>), EngineError> {
        let mut timing = ProfileCall::begin(req, profile::CallKind::Plan);
        let _batch = timing.as_ref().map(|t| t.recorder.enter_batch(t.id));
        let _span = profile::span(Timing::Plan);
        let mut p = self.prepare(req, setup, found, rep)?;
        let (mut plan, pbr, f) = self.plan_sets(&p, None, rep, cancel, cache)?;
        plan.unread = std::mem::take(&mut p.unreadable);
        let unreadable = plan.unread.iter().map(|(_, text)| text.clone());
        plan.unmade.extend(unreadable.map(Unmade::unreadable));
        if let Some(t) = &mut timing {
            t.limit = budget_limit(req);
            t.peak = plan.peak_admitted_bytes;
            t.recorder.note_request(
                req.inputs.first().map(PathBuf::as_path),
                &req.output_root,
                req.jobs,
                &plan.preset_id,
                match plan.target {
                    Target::Cs => "cs",
                    Target::Vanilla => "vanilla",
                },
            );
        }
        Ok((plan, p, pbr, f))
    }

    /// The global half of [`Engine::plan_cached`]: setup, discover, grouping, `[files]` scopes, set edits, output
    /// paths and duplicates. Emits, in order: `batch_started`; the CFG-PRESET-SKIPPED and CFG-SKIPPED warnings, then the
    /// `[inputs]` read-as warnings; one IN-UNREADABLE per unreadable file; one SET-EDIT-STALE per skipped set edit; one
    /// `file_discovered` per input.
    pub(crate) fn prepare(
        &self,
        req: &BatchRequest,
        setup: Option<Setup>,
        found: Option<Found>,
        rep: &Reporter,
    ) -> Result<Prepared, EngineError> {
        let _span = profile::span(Timing::PlanPrepare);
        let Setup {
            registry,
            user_config,
            project_config,
            target,
            target_src,
            preset_id,
            warnings,
        } = setup.map_or_else(|| self.setup(req), Ok)?;

        for i in &req.inputs {
            if !i.exists() {
                return Err(EngineError::Usage(format!(
                    "input not found: {}",
                    i.display()
                )));
            }
        }
        let found = found.map_or_else(|| self.find_inputs(req), Ok)?;
        let unreadable = found.unreadable_entries();
        let (mut files, unread) = (found.files, found.unread);
        let layout_warning = req
            .export_root
            .is_none()
            .then(|| {
                crate::discover::mixed_layout(
                    &req.inputs,
                    &req.output_root,
                    &req.own_exports,
                    &files,
                )
            })
            .flatten();
        // F3b: `[inputs]` aliases rename files before anything reads their names.
        let read_as_warnings = match (&project_config, project_root(req)) {
            (Some(c), Some(root)) if !c.inputs.is_empty() => {
                crate::discover::apply_read_as(&mut files, &root, &req.output_root, &c.inputs)
            }
            _ => vec![],
        };
        // Task 26a: canonical output names before grouping, so alias/canonical collisions are IN-DUPLICATE.
        canonicalise_outputs(&mut files, registry.alias_table());
        rep.emit(
            None,
            None,
            EventKind::BatchStarted {
                target,
                preset: preset_id.clone(),
                inputs: files.len(),
            },
        );
        for w in warnings
            .into_iter()
            .chain(layout_warning)
            .chain(read_as_warnings)
        {
            rep.emit(None, None, EventKind::Warning(w));
        }
        for (_, u) in &unread {
            rep.emit(
                None,
                None,
                EventKind::Warning(Warning::new(Code::InUnreadable, format!("skipped: {u}"))),
            );
        }
        let key = |out: &Path| output_key(&req.output_root, out);
        // M3b planning sequence (spec §2.1, DECISIONS P1). It is load-bearing:
        // 1. `discover`, then `[inputs]` aliases (`apply_read_as`, F3b), then `canonicalise_outputs` (above).
        // 2. `group_only_with` gives the automatic sets (`group_sets_with` without its duplicate-output groups). On cs,
        //    `join_skin_wet` then moves a skin `_wet` member into its Advanced skin set.
        // 3. `apply_set_edits`. Set keys are fixed from here on: output overrides never change a key.
        // 4. `apply_output_paths` (Task 3).
        // 5. `duplicate_outputs_with` on the final paths, so two sets writing one file are caught after paths change.
        // 6. Predicted packing suffixes (they read the explicit shaders of 6a, Note AZ), the skip/work loop, then pass
        //    1 (Load, Analyse, Resolve with no shaders).
        // 6a. Explicit shader choices (`explicit_shaders`): `BatchRequest::set_shaders`, then `--set set:<id>.shader`.
        // 6b. One `ShaderPick` per set (`shader::pick_for_set`) from the pass-1 sub-types; `ctx.shaders` holds them.
        // 6c. Members of a set whose shader has member defaults are resolved again with the picks; then packing.
        //     A set that reads its fuzz map as the PBR fuzz texture (`pbr_read_fuzz`, Fuzz-1a) resolves its other
        //     members against a clone holding `f`, and its `set_resolved` reads a copy with `f`.
        let scope_root =
            project_root(req).or_else(|| req.inputs.first().filter(|p| p.is_dir()).cloned());
        let Grouping {
            file_scopes,
            hand,
            typed,
            grouped,
            joined,
            mut sets,
            explicit,
            stale_shaders,
            stale,
        } = group_files(
            &GroupInputs {
                req,
                target,
                registry: &registry,
                preset_id: &preset_id,
                user_config: user_config.as_ref(),
                project_config: project_config.as_ref(),
                scope_root: scope_root.as_deref(),
            },
            &files,
        )?;
        let made = sets.clone();
        for s in &stale {
            rep.emit(
                None,
                None,
                EventKind::Warning(
                    Warning::new(
                        Code::SetEditStale,
                        format!("set edit skipped: {}", s.reason),
                    )
                    .with_data(serde_json::json!({ "edit": s.edit, "reason": s.reason })),
                ),
            );
        }
        let ctx = base_ctx(
            req,
            target,
            &registry,
            &preset_id,
            user_config.as_ref(),
            project_config.as_ref(),
            &file_scopes,
        );
        // Note HQ1: explicit paths are under the export folder, which may hold the output root.
        let paths_root = req.export_root.as_deref().unwrap_or(&req.output_root);
        let own_names = crate::sets::apply_output_paths(
            &mut files,
            scope_root.as_deref(),
            paths_root,
            &req.output_paths,
            &req.prefixed_outputs,
        );
        // Read by 3b too (CO102): a DDS at a packed output's explicit path is that output's earlier export.
        let packed_outputs =
            crate::sets::packed_outputs(&req.output_root, paths_root, &req.output_paths);
        // 3b, Note CO (the M9 fold): a generated member loses to a real map for its slot before duplicates and
        // pack planning see it, since a generated `_p` and a real `_p` share one output.
        let mut gen_replaced: Vec<SkippedFile> = vec![];
        let mut losers: BTreeSet<PathBuf> = BTreeSet::new();
        for (g, r) in crate::group::generated_losers(
            &sets,
            &files,
            registry.alias_table(),
            target,
            &packed_outputs,
            &file_scopes.own_diffuses,
        ) {
            let set = sets
                .iter_mut()
                .find(|s| s.members.contains(&g))
                .expect("a loser is a set member");
            set.members.retain(|&i| i != g);
            let suffix_of = |i: usize| {
                let stem = files[i]
                    .rel
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy();
                crate::group::split_suffix_with(&stem, registry.alias_table()).suffix
            };
            if let Some(sfx) = suffix_of(g) {
                if !set
                    .members
                    .iter()
                    .any(|&i| suffix_of(i).as_ref() == Some(&sfx))
                {
                    set.suffixes.remove(&sfx);
                }
            }
            let name = |i: usize| {
                files[i]
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
            };
            let dds = if files[r].kind == InputKind::Dds {
                " (a DDS: not written to the output unless DDS inputs are re-encoded)"
            } else {
                ""
            };
            losers.insert(files[g].path.clone());
            gen_replaced.push(SkippedFile {
                path: files[g].path.clone(),
                output: files[g].output.clone(),
                set: Some(set.key.clone()),
                code: Some(Code::GenReplaced),
                reason: format!("generated {} replaced by {}{dds}", name(g), name(r)),
            });
        }
        for f in &files {
            rep.emit_job(
                Some(&key(&f.output)),
                None,
                Some(&f.path),
                EventKind::FileDiscovered {
                    output: slash(&f.output),
                },
            );
        }
        let waits = waiting_images(&ctx, target, &sets, &files, &typed, &hand);
        // Note HF1: a no-set file writes nothing, so it blocks no same-named file.
        let no_set = crate::sets::no_set_paths(&files, scope_root.as_deref(), &req.set_edits);
        let counts = |f: &InputFile| {
            !losers.contains(&f.path)
                && !waits.contains(&f.path)
                && !no_set.contains(&f.path)
                && (f.kind != InputKind::Dds || reencodes(&ctx, f))
        };
        let mut dups = crate::group::duplicate_outputs_with(&files, counts);
        let mut plain_winners = BTreeMap::new();
        let changed = !req.also_paths_changed.is_empty() && !dups.is_empty();
        if let (Some(d), Some(root)) = (
            req.derive.as_ref().filter(|_| changed),
            scope_root.as_deref(),
        ) {
            let moved = crate::sets::changed_files(&files, root, &req.also_paths_changed);
            let members = crate::derive::plan::members(d);
            let kept = crate::derive::plan::kept_members(d);
            dups.retain_mut(|group| {
                if !group.iter().any(|i| moved.contains(i)) {
                    return true;
                }
                let plain = |i: usize| !members.contains(files[i].path.as_path());
                group.retain(|&i| plain(i) || kept.contains(files[i].path.as_path()));
                if group.len() < 2 {
                    return false;
                }
                // Keep every loser refused even when the plain file fails later. Two plain
                // files or two kept maps alone have no winner (VH6).
                let mut writers = group.iter().copied().filter(|&i| plain(i));
                if let (Some(winner), None) = (writers.next(), writers.next()) {
                    group.retain(|&i| i != winner);
                    plain_winners.extend(group.iter().map(|&i| (i, winner)));
                }
                true
            });
        }
        // Note GW1: two detail maps of one host write different files for one slot.
        let details = crate::group::duplicate_details(
            &sets,
            &files,
            registry.alias_table(),
            detail_host(&ctx, &files, &explicit),
            counts,
        );
        let dup_idx: BTreeSet<usize> = dups.iter().chain(&details).flatten().copied().collect();
        Ok(Prepared {
            req: req.clone(),
            registry: Arc::new(registry),
            user_config: user_config.map(Arc::new),
            project_config,
            target,
            target_src,
            preset_id,
            files: Arc::new(files),
            grouped: Arc::new(grouped),
            joined: Arc::new(joined),
            made: Arc::new(made),
            sets: Arc::new(sets),
            explicit: Arc::new(explicit),
            stale_shaders: Arc::new(stale_shaders),
            no_set: Arc::new(no_set),
            file_scopes,
            hand: Arc::new(hand),
            typed: Arc::new(typed),
            dup_idx: Arc::new(dup_idx),
            plain_winners,
            details: Arc::new(details),
            gen_replaced: Arc::new(gen_replaced),
            packed_outputs: Arc::new(packed_outputs),
            own_names: Arc::new(own_names),
            outputs: found.outputs,
            unreadable,
        })
    }

    /// The per-set half of [`Engine::plan_cached`] on `p`: Load, Analyse and Resolve, shaders, packing, fills,
    /// derive, bakes and the plan's events, the keys of the sets whose `set_resolved` says `pbr` (the skeleton's
    /// `pbr_sets`), and the keys of the sets read with `f` from a PBR-read fuzz map (Fuzz-1a; its `f_sets`).
    /// `Some(scope)` (set keys, closed under [`crate::skeleton::Skeleton::scope`]) plans only those sets
    /// and skips the batch-wide steps: the SET-EDIT-STALE shader warnings, CFG-FILE-UNMATCHED, the BV2 writer dedupe
    /// and the progress counters (the request is the skeleton's). Its skipped entries are the scope files' only.
    pub(crate) fn plan_sets(
        &self,
        p: &Prepared,
        scope: Option<&BTreeSet<String>>,
        rep: &Reporter,
        cancel: &CancelToken,
        cache: &AnalysisCache,
    ) -> Result<(Plan, BTreeSet<String>, BTreeSet<String>), EngineError> {
        let req = &p.req;
        #[cfg(feature = "test-hooks")]
        if let Some(observer) = cache.plan_requests.get() {
            let _ = observer.send(req.clone());
        }
        let registry = &p.registry;
        let (target, target_src, preset_id) = (p.target, &p.target_src, &p.preset_id);
        let (files, file_scopes) = (&p.files, &p.file_scopes);
        let (hand, typed, dup_idx) = (&p.hand, &p.typed, &p.dup_idx);
        // Mutated below (predicted suffixes, replaced generated members); the prepared sets stay as built.
        let mut sets: Vec<TextureSet> = p
            .sets
            .iter()
            .filter(|s| scope.is_none_or(|sc| sc.contains(&s.key)))
            .cloned()
            .collect();
        let key = |out: &Path| output_key(&req.output_root, out);
        let ctx = base_ctx(
            req,
            target,
            registry,
            preset_id,
            p.user_config.as_deref(),
            p.project_config.as_ref(),
            file_scopes,
        );

        let explicit = &p.explicit;
        for set in &mut sets {
            let complex = explicit.get(&set.key) == Some(&Shader::ComplexMaterial);
            let skin_fuzz = skin_fuzz(&ctx, set, files);
            predict_suffixes(set, skin_fuzz, target, complex, files, typed, hand);
        }
        debug_assert!(
            sets.windows(2).all(|w| w[0].key <= w[1].key),
            "the planned sets are sorted by key (`set_by_key` searches them)"
        );
        let set_of: BTreeMap<usize, &str> = sets
            .iter()
            .flat_map(|s| s.members.iter().map(|&i| (i, s.key.as_str())))
            .collect();
        let in_scope =
            |set: Option<&String>| scope.is_none_or(|sc| set.is_some_and(|k| sc.contains(k)));
        let mut skipped: Vec<SkippedFile> = dup_idx
            .iter()
            .filter(|&i| scope.is_none() || set_of.contains_key(i))
            .map(|&i| SkippedFile {
                path: files[i].path.clone(),
                output: files[i].output.clone(),
                set: set_of.get(&i).map(|k| k.to_string()),
                code: Some(if p.plain_winners.contains_key(&i) {
                    Code::DerivePathConflict
                } else {
                    Code::InDuplicate
                }),
                reason: match p.plain_winners.get(&i) {
                    Some(&winner) => format!(
                        "{} is reserved for {}",
                        slash(&files[i].output),
                        slash(&files[winner].path)
                    ),
                    None => "two inputs map to one output; exclude one".into(),
                },
            })
            .collect();
        skipped.extend(
            p.gen_replaced
                .iter()
                .filter(|s| in_scope(s.set.as_ref()))
                .cloned(),
        );
        let mut kept_paths = BTreeMap::new();
        let mut self_overwrite: Vec<FailedFile> = vec![];
        let mut work: Vec<(&TextureSet, &InputFile)> = vec![];
        // Shared by pass 1, the 6c re-resolve and the skip below (which reads only the suffix).
        let split_for = |(set, f): (&TextureSet, &InputFile)| -> SuffixSplit {
            visit!(MemberSplits, 1);
            let stem = f
                .rel
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            member_split(&stem, set, registry.alias_table())
        };
        // Note NS19: each skipped `.dds` the planner would type into slot 1, by set key, for `plan_references`.
        let mut kept_colour: Vec<(String, PathBuf)> = vec![];
        for set in &sets {
            for &i in &set.members {
                if dup_idx.contains(&i) {
                    continue;
                }
                if files[i].kind == InputKind::Dds {
                    if !reencodes(&ctx, &files[i]) {
                        // The classification a planned file gets (a kept DDS never waits, Note GY4).
                        let slot1 = crate::policy::subtype_override(&ctx, &files[i])
                            .or_else(|| {
                                crate::suggest::suggest(&SuggestContext {
                                    target,
                                    suffix: split_for((set, &files[i])).suffix.as_deref(),
                                    game_path: &files[i].game_path,
                                    set_suffixes: &set.suffixes,
                                    alpha: AlphaContent::None,
                                    is_float: false,
                                    advanced_skin: false,
                                    may_wait: false,
                                })
                                .first()
                                .map(|s| s.subtype)
                            })
                            .and_then(|st| st.txst_slot());
                        if slot1 == Some(1) {
                            kept_colour.push((set.key.clone(), files[i].path.clone()));
                        }
                        kept_paths.insert(
                            files[i].path.clone(),
                            KeptInput {
                                game_path: files[i].game_path.clone(),
                                map: None,
                            },
                        );
                        skipped.push(SkippedFile {
                            path: files[i].path.clone(),
                            output: files[i].output.clone(),
                            set: Some(set.key.clone()),
                            code: Some(Code::InDdsSkipped),
                            reason: "DDS inputs are not re-encoded by default".into(),
                        });
                        continue;
                    }
                    // DECISIONS S6: never write over the source DDS (output root == input folder).
                    if crate::dds::same_file(&files[i].path, &files[i].output) {
                        self_overwrite.push(FailedFile {
                            path: files[i].path.clone(),
                            output: files[i].output.clone(),
                            stage: Stage::Load,
                            error: "re-encoding would overwrite the source DDS: choose another output folder".into(),
                            set: None,
                        });
                        continue;
                    }
                }
                work.push((set, &files[i]));
            }
        }

        // Load and Analyse in parallel under the same memory admission as `run` (spec §5.9, Codex-B I1): the calling
        // thread admits each file's estimated bytes before spawning it, and the bytes are released as soon as its
        // analysis is done (or it unwinds). Only the `Analysis` is kept.
        let gras = &req.gras_diffuses;
        // A sub-type a `[files]` entry or `--set` gave the file picks its hints; else the name's suffix does.
        let hints_of = |ctx: &ResolveCtx, f: &InputFile, split: &SuffixSplit| {
            match crate::policy::subtype_override(ctx, f) {
                Some(st) => crate::checks::hints_for_subtype(st, cache.checks),
                None => crate::checks::hints_for(split.suffix.as_deref(), cache.checks),
            }
        };
        let resolve_one =
            |&(set, f): &(&TextureSet, &InputFile),
             admitted: Admitted<'_>,
             stage: &Cell<Stage>,
             source: Option<SourceStamp>,
             hints: crate::analyse::AnalyseHints,
             hit: Option<(crate::analyse::Analysis, SourceInfo)>,
             split: SuffixSplit|
             -> Result<(ResolvedJob, crate::analyse::Analysis, SourceInfo), LoadError> {
                let _input = req.profile.as_ref().map(|r| r.enter_input(&f.path));
                let _span = profile::span(Timing::PlanFile);
                let enter = |st: Stage| {
                    stage.set(st);
                    #[cfg(feature = "test-hooks")]
                    panic_while_planning_for_test(&f.path, st);
                };
                enter(Stage::Load);
                // `source`, `hints`, `hit` and `split` come from the spawner: one stat, one hint lookup, one cache read
                // and one name split per file. A spawner miss reads the cache again (memory, then disk): another worker
                // or session may have stored this file while it waited for admission, and the bytes admitted for it are
                // then released without a load.
                let (a, info) =
                    match hit.or_else(|| source.and_then(|s| cache.file(&f.path, s, hints))) {
                        Some(hit) => {
                            drop(admitted);
                            hit
                        }
                        None => {
                            // shortcut: a type that a rule gives is not known yet, so the statistics and thumbnail of its
                            // packed EXR (`hair_normal_flow`, Note PP) come from the un-premultiplied read; the export
                            // reads it as stored. Load it again under other hints if such rules turn up.
                            let (img, info, meta) = {
                                let _span = profile::span(Timing::PlanLoad);
                                // Only an EXR is divided by its alpha, and only a DDS has more to say than its pixels.
                                if hints.exr_straight && f.kind != InputKind::Dds {
                                    let (img, info) = crate::load::load_image_as(&f.path, true)?;
                                    (img, info, Default::default())
                                } else {
                                    load_image_meta(&f.path)?
                                }
                            };
                            cache.count_loads(1);
                            enter(Stage::Analyse);
                            let _span = profile::span(Timing::PlanAnalyse);
                            let mut a = analyse_with(&img, &info, hints);
                            a.dds_dxgi = meta.dds_dxgi;
                            a.dds_cube = meta.dds_cube;
                            a.exr_stored = meta.exr_stored.map(Into::into);
                            if let Some(s) = source {
                                cache.put_file(
                                    &f.path,
                                    s,
                                    hints,
                                    a.clone(),
                                    info,
                                    cache.make_thumb(&img, &info),
                                );
                            }
                            drop(_span);
                            drop(img);
                            drop(admitted);
                            (a, info)
                        }
                    };
                enter(Stage::Resolve);
                let facts = FileFacts {
                    input: f,
                    suffix: split.suffix.as_deref(),
                    alias: split.alias.as_deref(),
                    set,
                    analysis: &a,
                    info: &info,
                };
                let gras_diffuse = gras.contains(&crate::shader::gras_key(&f.game_path, &f.output));
                let mut job = {
                    let _span = profile::span(Timing::PlanResolve);
                    resolve_file_with(&ctx, &facts, gras_diffuse)
                };
                job.provenance.insert("target".into(), target_src.clone());
                job.source = source;
                Ok((job, a, info))
            };
        let pool = thread_pool(req.jobs)?;
        let budget = Budget::new(budget_limit(req), pool.current_num_threads());
        // One slot per work item, so results keep the input order. A slot left empty is a file that was cancelled
        // before its Load started.
        let slots: Vec<Mutex<Option<_>>> = work.iter().map(|_| Mutex::new(None)).collect();
        // A partial plans on the skeleton's request, whose counters are the last full plan's.
        let progress = req.plan_progress.clone().filter(|_| scope.is_none());
        if let Some(p) = &progress {
            p.total.store(work.len(), Ordering::Relaxed);
        }
        let join = profile::span(Timing::ScopeJoin);
        pool.in_place_scope(|scope| {
            let _span = profile::span(Timing::Dispatch);
            for (item, slot) in work.iter().zip(&slots) {
                #[cfg(feature = "test-hooks")]
                cancel_on_load_for_test(&item.1.path, cancel);
                if cancel.is_cancelled() {
                    continue;
                }
                // DECISIONS AV4: a cache hit loads nothing, so it is admitted at 0 without reading its header.
                let path = &item.1.path;
                let split = split_for(*item);
                let hints = hints_of(&ctx, item.1, &split);
                // Taken before the read, so a change made while it is loaded is seen as a change too.
                let source = SourceStamp::of(path);
                let hit = source.and_then(|s| cache.file(path, s, hints));
                let est = if hit.is_some() {
                    0
                } else {
                    let _span = profile::span(Timing::PlanAdmitEstimate);
                    // shortcut: a header that cannot be read yet (a file still being written) reserves 0 bytes, and the
                    // worker then decodes the finished file under that reservation. Upgrade if a plan is run over
                    // folders another program is writing into.
                    estimated_bytes(path)
                };
                {
                    let _span = profile::span(Timing::PlanAdmitWait);
                    budget.acquire(est);
                }
                let admitted = Admitted(&budget, est);
                #[cfg(feature = "test-hooks")]
                crate::worker_boundary::run(cache, path, source, hints, cancel);
                let resolve_one = &resolve_one;
                let progress = &progress;
                scope.spawn(move |_| {
                    if !cancel.is_cancelled() {
                        // Spec §5.9, §8 (final review I1): a panic fails this file alone, at the stage it had
                        // entered, as in `run_one`. The admitted bytes are released while it unwinds.
                        let stage = Cell::new(Stage::Load);
                        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            resolve_one(item, admitted, &stage, source, hints, hit, split)
                        }));
                        *lock(slot) = Some(match r {
                            Ok(r) => r.map_err(PlanFailure::Load),
                            Err(panic) => Err(PlanFailure::Panic(
                                stage.get(),
                                format!("internal error: {}", panic_message(&*panic)),
                            )),
                        });
                        if let Some(p) = progress {
                            p.done.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                });
            }
        });
        drop(join);
        #[cfg(feature = "test-hooks")]
        crate::worker_boundary::record_budget(*lock(&budget.used));

        // Pass-1 jobs, with the work index, analysis and source info each one needs to be re-resolved (6c).
        let mut pass1_jobs: Vec<ResolvedJob> = vec![];
        let mut pass1 = vec![];
        // Note PX53. A plan that is only looked at asks the disk nothing for it.
        let dds = files.iter().filter(|f| f.kind == InputKind::Dds);
        let dds = dds.filter(|_| !req.plan_only);
        let sources = Sources::new(dds.map(|f| (f.path.as_path(), reencodes(&ctx, f))));
        let mut failed = vec![];
        failed.extend(self_overwrite);
        let mut cancelled = vec![];
        let mut cancelled_to = vec![];
        for (wi, (item, slot)) in work.iter().zip(slots).enumerate() {
            let Some(r) = slot.into_inner().unwrap_or_else(|e| e.into_inner()) else {
                cancelled.push(item.1.path.clone());
                continue;
            };
            let path = item.1.path.clone();
            let output = item.1.output.clone();
            match r {
                Ok((job, a, info)) => {
                    pass1_jobs.push(job);
                    pass1.push((wi, a, info));
                }
                Err(PlanFailure::Load(e)) => {
                    rep.emit_job(
                        Some(&key(&output)),
                        None,
                        Some(&path),
                        EventKind::Warning(Warning::new(load_code(&e), e.to_string())),
                    );
                    failed.push(FailedFile {
                        path,
                        output,
                        stage: Stage::Load,
                        error: e.to_string(),
                        set: None,
                    });
                }
                Err(PlanFailure::Panic(stage, error)) => failed.push(FailedFile {
                    path,
                    output,
                    stage,
                    error,
                    set: None,
                }),
                Err(PlanFailure::Pack(_)) => unreachable!("pass 1 never assembles"),
            }
        }
        // 6a. Explicit shader choices: the GUI map, then `--set set:<id>.shader` (the command line wins).
        for id in p.stale_shaders.iter().filter(|_| scope.is_none()) {
            rep.emit(
                None,
                None,
                EventKind::Warning(
                    Warning::new(
                        Code::SetEditStale,
                        format!("shader choice skipped: no set '{id}'"),
                    )
                    .with_data(serde_json::json!({ "set": id })),
                ),
            );
        }
        // 6b. One pick per set, from the pass-1 sub-types; later resolves see it through `ctx.shaders`.
        let index = crate::shader::JobIndex::new(&pass1_jobs);
        let txst: BTreeSet<String> = req
            .cs_txst_sets
            .iter()
            .map(|t| crate::sets::fold_id(t))
            .collect();
        let mut picks: BTreeMap<String, ShaderPick> = sets
            .iter()
            .map(|s| {
                let pick = crate::shader::pick_for_set(
                    &ctx,
                    s,
                    files,
                    &index,
                    explicit.get(&s.key).copied(),
                    &req.mesh_shaders,
                    &req.gras_all_diffuses,
                    &p.own_names,
                    txst.contains(&crate::sets::fold_id(&crate::sets::set_id(
                        &req.output_root,
                        &s.key,
                    ))),
                );
                (s.key.clone(), pick)
            })
            .collect();
        // Note GI27: a set whose `_noise` or `_detail` the Vanilla derive keeps is typed as its PBR phase typed it,
        // so the 6c pass below re-types them (a detail map into a detail normal, a medium `_noise`).
        let kept_maps: BTreeSet<&Path> = (req.derive.iter())
            .flat_map(|d| d.sets.iter().filter(|s| d.keeps_landscape(s)))
            .flat_map(|s| s.kept_maps.iter().map(PathBuf::as_path))
            .collect();
        for s in &sets {
            if s.members
                .iter()
                .any(|&i| kept_maps.contains(files[i].path.as_path()))
            {
                picks.insert(
                    s.key.clone(),
                    ShaderPick {
                        shader: crate::shader::Shader::PbrLandscape,
                        provenance: crate::shader::ShaderOrigin::Derived,
                        wanted: None,
                    },
                );
            }
        }
        // The pass-1 context (no picks) is kept, so the derive step can rebuild it after adding its picks.
        let base_ctx = ctx;
        let ctx = ResolveCtx {
            shaders: &picks,
            ..base_ctx
        };
        // Note GW1: a Landscape picked now (from a mesh) makes its set a detail host too, so two detail maps in it
        // are IN-DUPLICATE like any other host's. `prepare` could not see the pick; its groups are not repeated. A file
        // that failed or was cancelled in pass 1 has its end already.
        let ended: BTreeSet<&Path> = (failed.iter().map(|f| f.path.as_path()))
            .chain(cancelled.iter().map(PathBuf::as_path))
            .collect();
        let late_details = crate::group::duplicate_details(
            &sets,
            files,
            registry.alias_table(),
            |s| {
                picks
                    .get(&s.key)
                    .is_some_and(|p| matches!(p.shader, Shader::Landscape | Shader::PbrLandscape))
            },
            |f| f.kind != InputKind::Dds || reencodes(&ctx, f),
        );
        let late: Vec<usize> = (late_details.iter().flatten().copied())
            .filter(|&i| !dup_idx.contains(&i) && !ended.contains(files[i].path.as_path()))
            .collect();
        let lost_details = (p.details.iter().chain(&late_details))
            .filter(|_| req.keep_lost)
            .map(|maps| maps.iter().map(|&i| files[i].path.clone()).collect())
            .collect();
        skipped.extend(late.iter().map(|&i| SkippedFile {
            path: files[i].path.clone(),
            output: files[i].output.clone(),
            set: set_of.get(&i).map(|k| k.to_string()),
            code: Some(Code::InDuplicate),
            reason: "two inputs map to one output; exclude one".into(),
        }));
        let late_paths: BTreeSet<&Path> = late.iter().map(|&i| files[i].path.as_path()).collect();
        // Note CO103: images whose B is empty, for a generated AO beside a pre-packed `_rmaos` (pack planning).
        let flat_b: BTreeSet<PathBuf> = pass1
            .iter()
            .filter(|(_, a, _)| !pack::b_has_content(&a.channels[2]))
            .map(|(wi, _, _)| work[*wi].1.path.clone())
            .collect();
        // Read by `plan_cubes` (DECISIONS DS8): each input's loaded size and cube-DDS flag.
        let cube_facts: crate::cube::plan::InputFacts = pass1
            .iter()
            .map(|(wi, a, _)| (work[*wi].1.path.clone(), (a.width, a.height, a.dds_cube)))
            .collect();
        // Read by `plan_fills` (Note DY, Ruling 6): each input's alpha verdict on the original source, and its size.
        let alpha_facts: BTreeMap<PathBuf, crate::helper::plan::AlphaFacts> = pass1
            .iter()
            .map(|(wi, a, _)| {
                let empty = matches!(a.alpha, AlphaContent::None | AlphaContent::Constant255)
                    || a.channels[3].min == a.channels[3].max;
                let facts = crate::helper::plan::AlphaFacts {
                    empty,
                    size: (a.width, a.height),
                };
                (work[*wi].1.path.clone(), facts)
            })
            .collect();
        // Note HC1: images whose alpha is flat, for a specular beside a pre-packed `_rmaos` (pack planning).
        let flat_a: BTreeSet<PathBuf> = alpha_facts
            .iter()
            .filter(|(_, f)| f.empty)
            .map(|(p, _)| p.clone())
            .collect();
        // The load fact a filled target's re-analysis cannot see (it loads pixels only): the DDS format.
        let load_meta: BTreeMap<PathBuf, Option<u32>> = pass1
            .iter()
            .map(|(wi, a, _)| (work[*wi].1.path.clone(), a.dds_dxgi))
            .collect();
        // Fuzz-1a: a set that reads its fuzz map as the PBR fuzz texture writes an `_f`, so its other members are
        // resolved below (and in the fill step, and checked in `map_members`) against a copy whose suffixes hold `f`
        // (`member_set`); `set_resolved` reads a copy with `f`, so it says `pbr`. The set itself never gains it.
        let f_sets: BTreeSet<String> = sets
            .iter()
            .filter(|s| pbr_read_fuzz(&ctx, s, files))
            .map(|s| s.key.clone())
            .collect();
        // 6c. Re-resolve the members of a set whose shader changes member defaults, of a chosen-skin set (DV1) and of a
        // set read with `f` (Fuzz-1a), and every cs fuzz map (its reading follows the pick).
        // Notes IP2, NP3, IR: a borrower reads the lender's finished `_n` under its own shader. A borrower whose
        // shader does not rebuild Z reads its lent file, or, when the request names none, any member of its lender
        // set; the lender itself resolves under its own pick.
        let mut lent_inputs: BTreeSet<&Path> = BTreeSet::new();
        let mut lent_sets: BTreeSet<String> = BTreeSet::new();
        // Note SG: a borrower with no pick turns the default back to BC7 and blocks nothing.
        let mut unpicked_inputs: BTreeSet<&Path> = BTreeSet::new();
        let mut unpicked_sets: BTreeSet<String> = BTreeSet::new();
        for (b, o) in &req.borrowed_normal {
            let pick = picks.get(&crate::sets::set_key(&req.output_root, b));
            if pick.is_some_and(|p| p.shader.rebuilds_bc5_normal_z()) {
                continue;
            }
            let (inputs, owners) = match pick {
                Some(_) => (&mut lent_inputs, &mut lent_sets),
                None => (&mut unpicked_inputs, &mut unpicked_sets),
            };
            match req.borrowed_normal_input.get(b) {
                Some(input) => {
                    inputs.insert(input.as_path());
                }
                None => {
                    owners.insert(crate::sets::set_key(&req.output_root, o));
                }
            }
        }
        let mut jobs = vec![];
        for (mut old, (wi, a, info)) in pass1_jobs.into_iter().zip(pass1) {
            // PBR grass design §4.4: the albedo's corner texel against CS's grass shadow-pass detector, judged on the
            // job's final sub-type (a re-resolve can turn a GRAS complex_grass guess into an albedo).
            let grass_note = |j: &ResolvedJob| {
                picks.get(&j.set_key).and_then(|p| {
                    crate::shader::pbr_grass_albedo_note(p, j.profile.subtype, a.corner_err)
                })
            };
            let (set, f) = work[wi];
            if late_paths.contains(f.path.as_path()) {
                continue;
            }
            // Built on first use, as the next two: only some shaders ask, and this runs for every file.
            let own_split = std::cell::LazyCell::new(|| split_for((set, f)));
            // An explicit set shader also re-resolves a GRAS diffuse: it suppresses the auto-detect (`suggest_grass`).
            let is_gras = || gras.contains(&crate::shader::gras_key(&f.game_path, &f.output));
            // Notes GI (R5), GW1, NR3a: a PBR Landscape detail map, `_noise` or `_n` is typed again. It keys on the top
            // suggestion because `resolve_file_with` does.
            let landscape_retype = || {
                (own_split.suffix.as_deref()).is_some_and(crate::group::is_detail_suffix)
                    || old.suggestions.first().is_some_and(|s| {
                        let landscape = crate::shader::Shader::PbrLandscape;
                        s.subtype == Subtype::ProjectedNoise
                            || crate::shader::member_subtype(landscape, s.subtype).is_some()
                    })
            };
            // Fuzz-2, Fuzz-3: a fuzz map is read again with the pick (`fuzz_reading`). A typed or hand-set one needs no
            // test of its own here: `resolve_file_with` asks `fuzz_reading` for neither.
            let fuzz_map = ctx.target == Target::Cs && crate::group::is_fuzz_map_image(f);
            // Fuzz-1a: the other members of a set read with `f` are resolved against the copy.
            let read = member_set(set, f, &f_sets);
            let with_f = matches!(read, std::borrow::Cow::Owned(_));
            // Notes IP1, IP2, IR, NZ, SG: pass 1 had no pick, and a `pbr_normal`'s format depends on who reads it: BC5 is
            // the default where the set's shader rebuilds Z, and a chosen BC5 or RG8 blocks where it does not. A borrower
            // that does not keeps the default BC7 and only adds the block (`block_bc5_read_beyond_owner`).
            let read_elsewhere =
                lent_sets.contains(&old.set_key) || lent_inputs.contains(old.input.as_path());
            let left = req.blue_read_normals.get(&old.input);
            let blue_read = left.is_some();
            let read_as_stored = read_elsewhere
                || blue_read
                || unpicked_sets.contains(&old.set_key)
                || unpicked_inputs.contains(old.input.as_path());
            let bc5_depends_on_picks = old.profile.subtype == Subtype::PbrNormal
                && picks.get(&old.set_key).is_some_and(|p| {
                    let rebuilds = p.shader.rebuilds_bc5_normal_z();
                    if stores_two_channels(old.profile.format) {
                        !rebuilds
                    } else {
                        rebuilds
                            && !read_as_stored
                            && old.profile.format == Format::Bc7
                            && old.profile.mips.normal_base != crate::config::NormalBase::Keep
                            && !crate::policy::field_explicit(&ctx, &old.provenance, "format")
                    }
                });
            // Note DV1: a chosen Advanced Skin makes the set skin (`chosen_recipe`), so its members are typed again
            // (not while its diffuse is pinned, Note DW1).
            if !picks.get(&old.set_key).is_some_and(|p| {
                p.shader.has_member_defaults()
                    || (p.provenance == crate::shader::ShaderOrigin::Set && is_gras())
                    || (p.shader == crate::shader::Shader::PbrLandscape && landscape_retype())
            }) && !pack::plan::chosen_skin(&ctx, set)
                && !fuzz_map
                && !with_f
                && !bc5_depends_on_picks
            {
                if read_elsewhere || blue_read || crate::policy::may_retype(&ctx, &old) {
                    let facts = FileFacts {
                        input: f,
                        suffix: own_split.suffix.as_deref(),
                        alias: own_split.alias.as_deref(),
                        set,
                        analysis: &a,
                        info: &info,
                    };
                    if read_elsewhere {
                        crate::policy::block_bc5_read_beyond_owner(&ctx, &facts, &mut old);
                    } else if blue_read {
                        let reader = left.and_then(Option::as_deref);
                        crate::policy::block_bc5_read_as_stored(&ctx, &facts, reader, &mut old);
                    }
                    crate::policy::judge_retype(&ctx, &facts, &mut old);
                }
                old.keeps_blue = read_as_stored;
                old.warnings.extend(grass_note(&old));
                jobs.push(old);
                continue;
            }
            let set: &TextureSet = &read;
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                // The set's suffixes decide some splits, and the copy has one more.
                let split_with_f = with_f.then(|| split_for((set, f)));
                let split = split_with_f.as_ref().unwrap_or_else(|| &*own_split);
                let facts = FileFacts {
                    input: f,
                    suffix: split.suffix.as_deref(),
                    alias: split.alias.as_deref(),
                    set,
                    analysis: &a,
                    info: &info,
                };
                let mut job = crate::policy::resolve_file_read_by(
                    &ctx,
                    &facts,
                    gras.contains(&crate::shader::gras_key(&f.game_path, &f.output)),
                    read_as_stored,
                );
                job.keeps_blue = read_as_stored;
                if read_elsewhere {
                    crate::policy::block_bc5_read_beyond_owner(&ctx, &facts, &mut job);
                } else if blue_read {
                    let reader = left.and_then(Option::as_deref);
                    crate::policy::block_bc5_read_as_stored(&ctx, &facts, reader, &mut job);
                }
                crate::policy::judge_retype(&ctx, &facts, &mut job);
                job
            }));
            match r {
                Ok(mut job) => {
                    job.source = old.source;
                    job.warnings.extend(grass_note(&job));
                    job.provenance.insert("target".into(), target_src.clone());
                    jobs.push(job);
                }
                Err(p) => failed.push(FailedFile {
                    path: f.path.clone(),
                    output: f.output.clone(),
                    stage: Stage::Resolve,
                    error: format!("internal error: {}", panic_message(&*p)),
                    set: None,
                }),
            }
        }
        // Spec §6.4 (M2.5): channel packing. Pass 1 decides the recipes; pass 2 assembles, analyses and resolves
        // each under the same memory admission and panic isolation as the files above.
        let failed_paths: Vec<PathBuf> = failed.iter().map(|f| f.path.clone()).collect();
        // Note CN26 (O6): the raw heights whose landscape `_p` a Vanilla derive keeps, each with its set's key (a height can
        // be lent to a set that is left out).
        let mut derive_heights: BTreeMap<String, BTreeSet<PathBuf>> = BTreeMap::new();
        let vanilla = (req.derive.iter()).filter(|d| d.mode == crate::derive::DeriveMode::Vanilla);
        for s in (vanilla.flat_map(|d| &d.sets))
            .filter(|s| s.shader == crate::shader::Shader::PbrLandscape)
        {
            if let Some(pack::ChannelSource::Source {
                path,
                role: crate::config::RawMap::Height,
                ..
            }) = &s.height
            {
                let key = crate::sets::set_key(&req.output_root, &s.id);
                derive_heights.entry(key).or_default().insert(path.clone());
            }
        }
        // DECISIONS DS8: six face files become one cube job, and one-file cubes get their layout.
        let mut lost_cubes = BTreeMap::new();
        let lost = req.keep_lost.then_some(&mut lost_cubes);
        crate::cube::plan::plan_cubes(&cube_facts, &mut jobs, &mut skipped, lost);
        // Note DY: helper alpha fills, decided before packing so a helper an alpha fill uses is not reported unused.
        let mut fills =
            crate::helper::plan::plan_fills(&ctx, &sets, files, &mut jobs, &alpha_facts);
        // Note HF9: a no-set file writes nothing, so it neither claims nor loses a path.
        let no_set = p.no_set.as_ref();
        // Note HH4: by set, so another set's recipe whose first source is a shared no-set helper still writes.
        let all_no_set = |sets: &[TextureSet]| -> BTreeSet<String> {
            (sets.iter())
                .filter(|s| {
                    !s.members.is_empty()
                        && s.members.iter().all(|&i| no_set.contains(&files[i].path))
                })
                .map(|s| s.key.clone())
                .collect()
        };
        let mut packed = pack::plan::plan_packing(
            &ctx,
            &sets,
            files,
            &mut jobs,
            &failed_paths,
            &cancelled,
            &mut skipped,
            &p.packed_outputs,
            &derive_heights,
            &flat_b,
            &flat_a,
            &fills,
            &req.output_root,
            &all_no_set(&sets),
        );
        for (at, why) in std::mem::take(&mut packed.skipped_targets) {
            fills.skipped_targets.entry(at).or_default().extend(why);
        }
        // As step 3b drops its losers, so later steps never read a replaced generated AO.
        for s in &mut sets {
            s.members
                .retain(|&i| !packed.gen_replaced.contains(&files[i].path));
            s.shares
                .retain(|&i| !packed.gen_replaced.contains(&files[i].path));
        }
        // Pass 1 may add a recipe job it fails at once (sources of different sizes); like every job it records the
        // target's origin (`BatchRequest::target`, ruling W1).
        for j in &mut jobs {
            j.provenance
                .entry("target".into())
                .or_insert_with(|| target_src.clone());
        }
        // Pass 2 and the derive step share `admit_all`; the pass-1 block above keeps its own loop (it returns an
        // analysis and source info with each job, and counts progress).
        let pack_results = admit_all(
            &pool,
            &budget,
            cancel,
            &packed.candidates,
            |c| {
                // One decoded source beside the output (the first, counted at the common size when it is enlarged).
                grown_bytes(c.job.sources.iter().map(|s| s.path.as_path()))
                    .first()
                    .copied()
                    .unwrap_or(0)
            },
            |c| &c.virtual_input.output,
            |c, admitted, stage| {
                let _input =
                    profile_first_source(req.profile.as_ref(), &c.job.sources, |s| &s.path);
                let _span = profile::span(Timing::PlanPack);
                // The key includes every source's stamp, so an edited source misses the cache. A recipe
                // without a key (a source with no stamp) is assembled every time and never stored.
                let key = pack_cache_key(&c.job);
                let hints = crate::checks::hints_for(Some(c.job.kind.suffix()), cache.checks);
                let entry = match key.as_deref().and_then(|k| cache.pack(k, hints)) {
                    Some(e) => {
                        drop(admitted);
                        e
                    }
                    None => {
                        // `check_sizes_found` (in `assemble`) enforces MAX_DIM per source before the canvas
                        // is allocated; its `TooLarge` maps to DIM-TOO-LARGE like `load_image`'s.
                        let asm = pack::assemble::assemble(&c.job, c.job.gray)
                            .map_err(PlanFailure::of_pack)?;
                        cache.count_loads(c.job.sources.len() as u64);
                        stage.set(Stage::Analyse);
                        let e = PackEntry {
                            analysis: analyse_with(&asm.image, &asm.info, hints),
                            info: asm.info,
                            non_gray: asm.non_gray,
                            thumb: cache.make_thumb(&asm.image, &asm.info),
                            hints,
                        };
                        drop(asm.image);
                        drop(admitted);
                        if let Some(key) = key {
                            cache.put_pack(key, e.clone());
                        }
                        e
                    }
                };
                stage.set(Stage::Resolve);
                let set = set_by_key(&sets, &c.set_key).expect("a candidate's set is planned");
                Ok(pack::plan::finish_recipe(
                    &ctx,
                    c,
                    set,
                    &entry.analysis,
                    &entry.info,
                    &entry.non_gray,
                ))
            },
        );
        // A pass-2 or derive failure as (stage, error).
        let failure = |output: &Path, f: PlanFailure| match f {
            PlanFailure::Load(e) => {
                // The same §10 warning as a pass-1 load failure, so a JSON consumer sees the code; it names the
                // source that failed, the `file_failed` the caller records names the recipe's input.
                let (LoadError::TooLarge { path: bad, .. } | LoadError::Decode { path: bad, .. }) =
                    &e;
                rep.emit_job(
                    Some(&key(output)),
                    None,
                    Some(bad),
                    EventKind::Warning(Warning::new(load_code(&e), e.to_string())),
                );
                (Stage::Load, e.to_string())
            }
            PlanFailure::Pack(e) => (Stage::Load, e),
            PlanFailure::Panic(stage, e) => (stage, e),
        };
        for (c, r) in packed.candidates.iter().zip(pack_results) {
            let path = c.job.sources[0].path.clone();
            let output = c.virtual_input.output.clone();
            let Some(r) = r else {
                // Cancelled before its sources were loaded: the recipe has no job (Note M11, ruling W7).
                pack::plan::fail_report(
                    &mut packed.reports,
                    &c.set_key,
                    &output,
                    "cancelled".into(),
                );
                packed.lost.push(c.lost_keys(ctx.files));
                packed.failed_recipes.push(FailedRecipe {
                    set_key: c.set_key.clone(),
                    kind: c.kind,
                    sources: c.job.sources.iter().map(|s| s.path.clone()).collect(),
                    unnamed: Some((output.clone(), CANCELLED.into())),
                });
                cancelled_to.push((path.clone(), output));
                cancelled.push(path);
                continue;
            };
            match r {
                Ok(mut job) => {
                    // As `resolve_one` does for every other job; `finish_recipe` cannot (it has no `target_src`).
                    job.provenance.insert("target".into(), target_src.clone());
                    jobs.push(job);
                }
                Err(f) => {
                    let (stage, error) = failure(&output, f);
                    pack::plan::fail_report(
                        &mut packed.reports,
                        &c.set_key,
                        &output,
                        error.clone(),
                    );
                    packed.lost.push(c.lost_keys(ctx.files));
                    packed.failed_recipes.push(FailedRecipe {
                        set_key: c.set_key.clone(),
                        kind: c.kind,
                        sources: c.job.sources.iter().map(|s| s.path.clone()).collect(),
                        unnamed: None,
                    });
                    failed.push(FailedFile {
                        path,
                        output,
                        stage,
                        error,
                        set: Some(c.set_key.clone()),
                    });
                }
            }
        }
        // Note DY: each filled target is loaded, filled and analysed again, then re-resolved as 6c does, so alpha
        // policy, format, coverage and cutout all see the filled image. It runs before the derive step, so a target
        // a derive replaces loses its fill with it (Ruling 15). The filled analysis is cached in memory by both files'
        // stamps and the fill (Note FM31), so a re-plan of unchanged files loads nothing here.
        let mut plain = HashMap::new();
        if !fills.candidates.is_empty() {
            for (i, j) in jobs.iter().enumerate() {
                visit!(FillLookups, 1);
                if j.pack.is_none() && j.derive.is_none() && j.cube.is_none() {
                    plain.entry(j.input.as_path()).or_insert(i);
                }
            }
        }
        let fill_items: Vec<_> = fills
            .candidates
            .iter()
            .filter_map(|c| {
                visit!(FillLookups, 1);
                let &ji = plain.get(c.target.as_path())?;
                let set = set_by_key(&sets, &c.set_key)?;
                // A fill targets a member, never a share. Discovery keeps one file per path (Note BQ1).
                let f = set.members.iter().map(|&i| &files[i]).find(|f| {
                    visit!(FillLookups, 1);
                    f.path == c.target
                })?;
                Some((c, ji, set, f))
            })
            .collect();
        // Review 4 I1: every consumed helper with the output it fills (a size-mismatch error job carries its `fill`),
        // so one whose target job is later gone (failed, cancelled, derived away) still ends with that output.
        let fill_owner: Vec<(PathBuf, PathBuf, String)> = fill_items
            .iter()
            .map(|&(c, ji, ..)| (&c.fill, &jobs[ji]))
            .chain(
                jobs.iter()
                    .filter_map(|j| j.fill.as_ref().map(|fl| (fl, j))),
            )
            .map(|(fl, j)| (fl.source.path.clone(), j.output.clone(), j.set_key.clone()))
            .collect();
        // Test hook: `SDC_TEST_CANCEL_ON=<target output name>` cancels the batch as the fill step starts (pass 1 is
        // named by inputs, so only this step matches an output name).
        #[cfg(feature = "test-hooks")]
        for &(_, ji, ..) in &fill_items {
            cancel_on_load_for_test(&jobs[ji].output, cancel);
        }
        let fill_results = admit_all(
            &pool,
            &budget,
            cancel,
            &fill_items,
            |(c, ..)| estimated_bytes(&c.target) + estimated_bytes(&c.fill.source.path),
            |(_, ji, ..)| jobs[*ji].output.as_path(),
            |&(c, ji, set, f), admitted, stage| {
                let _input = req.profile.as_ref().map(|r| r.enter_input(&c.target));
                let _span = profile::span(Timing::PlanFill);
                let old = &jobs[ji];
                // Fuzz-1a: against the set 6c resolved this member with.
                let read = member_set(set, f, &f_sets);
                let set: &TextureSet = &read;
                let split = split_for((set, f));
                let gras_diffuse = gras.contains(&crate::shader::gras_key(&f.game_path, &f.output));
                // Review 4 I2, Note NS17: the resolved profile may change `alpha.exr_straight` or what the fill's enlarge
                // resolves its edges from (`mips.edge`, sub-type, mesh evidence), so the image is loaded again under the
                // final profile: the analysed image is the one the run writes.
                // shortcut: one retry is not chased further (the edge changes the filled alpha, so a rule on it can
                // flip back and forth, as a wrap edge can lift a stray low column to constant 255); loop until stable
                // if a real set needs it. At the limit the fill is analysed once more under the final job's profile
                // and paired with that job: the kept analysis always comes from the edges the job exports with.
                let hints = hints_of(&ctx, f, &split);
                let hair_flow = c.fill.two_channel();
                let filled = |prof: &crate::config::Profile| -> Result<_, PlanFailure> {
                    let key = fill_cache_key(&c.target, old.source, &c.fill, prof);
                    Ok(match key.as_deref().and_then(|k| cache.fill(k, hints)) {
                        Some(hit) => hit,
                        None => {
                            stage.set(Stage::Load);
                            // The first try has the plain normal's profile, which may un-premultiply (Note PP).
                            let straight = prof.alpha.exr_straight || hair_flow;
                            let (mut img, mut info) =
                                crate::load::load_image_as(&c.target, straight)
                                    .map_err(PlanFailure::Load)?;
                            let replaced =
                                crate::helper::apply_fill(&mut img, &mut info, &c.fill, prof)
                                    .map_err(PlanFailure::Pack)?;
                            cache.count_loads(2);
                            stage.set(Stage::Analyse);
                            let mut a = analyse_with(&img, &info, hints);
                            // For IN-NONFINITE, which adds up the channels: the packed image has none left (Note PP).
                            a.nonfinite[0] += replaced;
                            if let Some(&dxgi) = load_meta.get(&c.target) {
                                // 0 marks a legacy layout whose missing channels the loader made up; this alpha is real.
                                a.dds_dxgi = dxgi.filter(|&d| d != 0);
                            }
                            // No key, no entry to keep a thumbnail in.
                            let thumb = key.as_ref().and_then(|_| cache.make_thumb(&img, &info));
                            drop(img);
                            if let Some(k) = key {
                                cache.put_fill(k, hints, a.clone(), info, thumb);
                            }
                            (a, info)
                        }
                    })
                };
                let mut later: Option<crate::config::Profile> = None;
                let mut tries = 0;
                let (mut job, a) = loop {
                    let prof = later.as_ref().unwrap_or(&old.profile);
                    let (a, info) = filled(prof)?;
                    stage.set(Stage::Resolve);
                    let facts = FileFacts {
                        input: f,
                        suffix: split.suffix.as_deref(),
                        alias: split.alias.as_deref(),
                        set,
                        analysis: &a,
                        info: &info,
                    };
                    let role = c.fill.source.role;
                    let job = crate::policy::resolve_filled(&ctx, &facts, gras_diffuse, role, old);
                    let same = crate::session::fill_shape(&job.profile, role)
                        == crate::session::fill_shape(prof, role);
                    if same {
                        break (job, a);
                    }
                    if tries == 1 {
                        let (a, _) = filled(&job.profile)?;
                        break (job, a);
                    }
                    later = Some(job.profile);
                    tries += 1;
                };
                // The retry limit pairs the job with a later analysis than the one it was resolved on.
                job.opaque_alpha = crate::policy::alpha_surely_opaque(&job.profile, &a);
                // Mirrors opaque_alpha so the fact follows the job that is exported; unobservable while both analyses of one fill agree on the profile and on source alpha.
                job.data_alpha = crate::policy::alpha_is_data(&job.profile, &a);
                drop(admitted);
                let refused = match job.profile.subtype {
                    // Note PB1: cubes are planned before the fills, so this job would be written as a flat 2D texture.
                    Subtype::Cubemap => Some("a cubemap, and a helper cannot fill a cubemap"),
                    // Note PP: a one-channel fill leaves the normal's Z in B, which would be read as flow X.
                    Subtype::HairNormalFlow if !hair_flow => {
                        Some("hair_normal_flow, and a one-channel helper cannot fill a flow")
                    }
                    _ => None,
                };
                if let Some(why) = refused {
                    let helper = c.fill.source.path.file_name().unwrap_or_default();
                    return Err(PlanFailure::Pack(format!(
                        "with its helper {} applied it becomes {why}: set its sub-type, or remove the helper",
                        helper.to_string_lossy()
                    )));
                }
                job.source = old.source;
                // Judged above, on the file and its readers; the fill changes neither.
                job.read_by_non_pbr = old.read_by_non_pbr;
                job.keeps_blue = old.keeps_blue;
                job.offer = crate::policy::OfferFacts {
                    alpha: job.offer.alpha,
                    ..old.offer
                };
                job.warnings
                    .extend(c.size_warning(job.profile.subtype).cloned());
                job.warnings.extend(picks.get(&job.set_key).and_then(|p| {
                    crate::shader::pbr_grass_albedo_note(p, job.profile.subtype, a.corner_err)
                }));
                job.provenance.insert("target".into(), target_src.clone());
                let replaced = hair_flow && alpha_facts.get(&c.target).is_some_and(|a| !a.empty);
                if replaced {
                    job.warnings
                        .push(crate::helper::plan::alpha_replaced_warning(
                            &c.target,
                            &c.fill.source.path,
                        ));
                }
                let alone = [("fill.a", c.fill.read.map(|r| r.channel()))];
                let reads = if hair_flow {
                    &[("fill.b", Some(0)), ("fill.a", Some(1))][..]
                } else {
                    &alone[..]
                };
                for &(key, channel) in reads {
                    let read = pack::ChannelSource::Source {
                        path: c.fill.source.path.clone(),
                        role: c.fill.source.role,
                        invert: c.fill.invert,
                        channel,
                    };
                    if let Some(p) = read.provenance(GraySource::R) {
                        job.provenance.insert(key.into(), p);
                    }
                }
                job.fill = Some(c.fill.clone());
                Ok(job)
            },
        );
        // A target that failed or was cancelled here has no job, as a pass-2 recipe.
        let mut gone = BTreeSet::new();
        for (&(c, ji, ..), r) in fill_items.iter().zip(fill_results) {
            match r {
                Some(Ok(job)) => jobs[ji] = job,
                Some(Err(e)) => {
                    let output = jobs[ji].output.clone();
                    let (stage, error) = failure(&output, e);
                    failed.push(FailedFile {
                        path: c.target.clone(),
                        output,
                        stage,
                        error,
                        set: None,
                    });
                    gone.insert(ji);
                }
                None => {
                    cancelled.push(c.target.clone());
                    cancelled_to.push((c.target.clone(), jobs[ji].output.clone()));
                    gone.insert(ji);
                }
            }
        }
        let mut i = 0;
        jobs.retain(|_| {
            i += 1;
            !gone.contains(&(i - 1))
        });
        // Track A (DECISIONS Note CN): the derive step replaces each PBR set's jobs with derived jobs, after packing
        // (a packed member's job goes too) and before the shader assignment, so a derived set carries its vanilla
        // shader (TA29). Without `derive` nothing below runs (C6).
        let mut derive_own = BTreeSet::new();
        let mut left_out: Vec<InputFile> = vec![];
        let mut lost_sets = vec![];
        let derived = req.derive.as_ref().map(|d| {
            crate::derive::plan::plan_derived(&ctx, d, req, files, &mut jobs, &mut skipped, &failed)
        });
        if let Some(dp) = derived {
            // The derived jobs resolve under their derived pick.
            picks.extend(dp.picks);
            left_out = dp.left_out;
            lost_sets = dp.lost;
            let ctx = ResolveCtx {
                shaders: &picks,
                ..base_ctx
            };
            // Error jobs (sources of different sizes, TA12 conflicts) record the target, as pass 1's do.
            for j in &mut jobs {
                j.provenance
                    .entry("target".into())
                    .or_insert_with(|| target_src.clone());
            }
            // Test hook: `SDC_TEST_CANCEL_ON=<derived output name>` cancels the batch as the derive step starts.
            #[cfg(feature = "test-hooks")]
            for c in &dp.candidates {
                cancel_on_load_for_test(&c.input.output, cancel);
            }
            // shortcut: P25: a derived image's analysis is not cached (never under its albedo's path, which would
            // replace the albedo's own), so each plan assembles it again; key it on `identity_sha256` if
            // re-planning an Also export gets slow.
            let results = admit_all(
                &pool,
                &budget,
                cancel,
                &dp.candidates,
                |c| {
                    grown_bytes(c.job.sources.iter().map(|s| s.path.as_path()))
                        .iter()
                        .sum()
                },
                |c| &c.input.output,
                |c, admitted, stage| {
                    let _input =
                        profile_first_source(req.profile.as_ref(), &c.job.sources, |s| &s.path);
                    let _span = profile::span(Timing::PlanDerive);
                    let (asm, mean_rough, float_albedo) =
                        crate::derive::assemble::assemble_for_plan(&c.job)
                            .map_err(PlanFailure::of_pack)?;
                    cache.count_loads(c.job.sources.len() as u64);
                    stage.set(Stage::Analyse);
                    let analysis = analyse_with(
                        &asm.image,
                        &asm.info,
                        crate::checks::hints_for(c.job.kind.suffix(), cache.checks),
                    );
                    drop(asm.image);
                    drop(admitted);
                    stage.set(Stage::Resolve);
                    #[cfg(feature = "test-hooks")]
                    panic_while_planning_for_test(&c.input.output, Stage::Resolve);
                    let set = set_by_key(&sets, &c.set_key).expect("a candidate's set is planned");
                    let mut job = crate::derive::plan::finish_derived(
                        &ctx, c, set, &analysis, &asm.info, mean_rough,
                    );
                    if float_albedo {
                        // TI6: the albedo is the first source. Its role is part of the path-free
                        // recipe identity, so only these outputs lose their 3.7.0 match.
                        let recipe = job.derive.as_mut().expect("a derived job");
                        recipe.sources[0].role.push_str(":linear-to-srgb");
                    }
                    Ok(job)
                },
            );
            let failed_before = failed.len();
            for (c, r) in dp.candidates.iter().zip(results) {
                let path = c.input.path.clone();
                match r {
                    None => {
                        cancelled_to.push((path.clone(), c.input.output.clone()));
                        cancelled.push(path);
                    }
                    Some(Ok(mut job)) => {
                        job.provenance.insert("target".into(), target_src.clone());
                        jobs.push(job);
                    }
                    Some(Err(f)) => {
                        let (stage, error) = failure(&c.input.output, f);
                        failed.push(FailedFile {
                            path,
                            output: c.input.output.clone(),
                            stage,
                            error,
                            set: None,
                        });
                    }
                }
            }
            if let Some(d) = &req.derive {
                // A derived candidate that failed here ends its own-key source with its `file_failed`.
                let written: BTreeSet<String> = jobs
                    .iter()
                    .map(|j| key(&j.output))
                    .chain(failed[failed_before..].iter().map(|f| key(&f.output)))
                    .collect();
                let members = crate::derive::plan::members(d);
                derive_own = files
                    .iter()
                    .filter(|f| {
                        members.contains(f.path.as_path()) && written.contains(&key(&f.output))
                    })
                    .map(|f| f.path.clone())
                    .collect();
                crate::derive::plan::report_unread(
                    d,
                    &dp.member_sets,
                    files,
                    &jobs,
                    &mut skipped,
                    &failed[..failed_before],
                    &cancelled,
                    &derive_own,
                );
            }
        }
        // Note FM44: a `resize_relative_to` reads its set's final members (after packing and derive), before the bakes
        // and `file_planned` read the sizes. A cube's size comes from pass 1's facts; any other map's
        // from `input_dims`, which reads the file's header again (a few header reads per relative job).
        let known = |p: &Path| {
            cube_facts
                .get(p)
                .map(|&(w, h, _)| (w, h))
                .or_else(|| input_dims(p))
        };
        // Audits 08d-1 / 08e-3 (Note BV2): the last word on output paths, whatever made two jobs meet (default
        // packed names, moved raw maps, re-encoded DDS). Both would write the path (the last rename wins) and append
        // two manifest records; the first in plan order keeps it and every later one is IN-DUPLICATE.
        // Not run on a partial: it sees only its scope's jobs. `Session::replan_sets` falls back instead when the scope
        // holds a set of the last full plan's collisions or the partial writes an output another job writes
        // (`Skeleton::writer_clash`). It runs before the size references and the bakes, which read the surviving jobs (Note NS19).
        // CS no longer reads a grey `skin_wet`: it gets no job, the rest of the batch is written (also on a partial).
        jobs.retain(|j: &ResolvedJob| {
            let Some(w) = j.warnings.iter().find(|w| w.code == Code::SkinWetGrey) else {
                return true;
            };
            skipped.push(SkippedFile {
                path: j.input.clone(),
                output: j.output.clone(),
                set: Some(j.set_key.clone()),
                code: Some(Code::SkinWetGrey),
                reason: w.message.clone(),
            });
            false
        });
        let mut writers: BTreeMap<String, PathBuf> = BTreeMap::new();
        // Note FQ1: the faces of the cubes refused below, each with its cube's set; a cube's first face has the refusal.
        let mut faces: Vec<(String, PathBuf)> = vec![];
        // Again: packing can take a generated map out of a set.
        let no_set_sets = all_no_set(&sets);
        jobs.retain(|j: &ResolvedJob| {
            if scope.is_some()
                || !matches!(j.status, JobStatus::Ready)
                || no_set_sets.contains(&j.set_key)
            {
                return true;
            }
            let Some(first) = writers.get(&output_key(&req.output_root, &j.output)) else {
                writers.insert(output_key(&req.output_root, &j.output), j.input.clone());
                return true;
            };
            skipped.push(SkippedFile {
                path: j.input.clone(),
                output: j.output.clone(),
                set: Some(j.set_key.clone()),
                code: Some(Code::InDuplicate),
                reason: format!(
                    "{BV2_REASON}({} is also written from {}); change an output path or move a file",
                    slash(&j.output),
                    slash(first)
                ),
            });
            let why = skipped.last().map_or("", |s| &s.reason);
            refuse_sources(j, why, &mut packed, &mut faces);
            false
        });
        // Note PX53.
        let mut refused: Vec<ResolvedJob> = vec![];
        let refused_from = failed.len();
        let cm = (req.derive.as_ref()).is_some_and(|d| d.mode == crate::derive::DeriveMode::Cm);
        let records = std::cell::LazyCell::new(|| {
            // An unreadable manifest ends the run, which reads it again.
            Manifest::at(&req.output_root).read().unwrap_or_default()
        });
        jobs.retain(|j: &ResolvedJob| {
            // The CM folder gets the derived files alone.
            if !matches!(j.status, JobStatus::Ready)
                || no_set_sets.contains(&j.set_key)
                || cm && j.derive.is_none()
            {
                return true;
            }
            let ours = |sha: &str| {
                let own = planned_record(&records, req, &j.output);
                own.is_some_and(|e| e.wrote(&j.output, sha))
            };
            let Some(error) = sources.refuses(&j.output, ours) else {
                return true;
            };
            refuse_sources(j, &error, &mut packed, &mut faces);
            refused.push(j.clone());
            failed.push(FailedFile {
                path: j.input.clone(),
                output: j.output.clone(),
                stage: Stage::Write,
                error,
                set: Some(j.set_key.clone()),
            });
            false
        });
        // Note SQ: taken before the steps below, which a removed job changes for the jobs that stay.
        let mut unrefused = (req.shown.is_some() && !refused.is_empty()).then(|| {
            let all: Vec<ResolvedJob> = jobs.iter().chain(&refused).cloned().collect();
            (all, refused_from..failed.len())
        });
        let writes = |j: &ResolvedJob| !no_set_sets.contains(&j.set_key);
        // Not run on a partial, as above.
        if scope.is_none() {
            if let Some((all, _)) = &mut unrefused {
                for (i, other) in pack::plan::key_clashes(req, all, writes) {
                    pack::plan::refuse_key(&mut all[i], &other, &mut Default::default());
                }
            }
            for (i, other) in pack::plan::key_clashes(req, &jobs, writes) {
                let r = pack::plan::refuse_key(&mut jobs[i], &other, &mut packed.reports);
                packed.failed_recipes.extend(r);
            }
        }
        // Note PT: the recipes in the run. Those of sets outside it are left out, and so are the PBR sets of an Also
        // export, derived or not: what they would pack on their own is not due.
        if let (Some(d), false) = (&req.derive, packed.failed_recipes.is_empty()) {
            let ids = d.sets.iter().map(|s| &s.id).chain(d.left_out.ids.iter());
            let ids: BTreeSet<&str> = ids.map(String::as_str).collect();
            packed.failed_recipes.retain(|r| {
                !ids.contains(crate::sets::set_id(&req.output_root, &r.set_key).as_str())
            });
        }
        let only = req.write_only.as_ref();
        let written =
            |set: &String| !no_set_sets.contains(set) && only.is_none_or(|w| w.contains(set));
        // As `run` filters the skips and failures.
        let listed =
            |set: &Option<String>| only.is_none_or(|w| set.as_ref().is_none_or(|s| w.contains(s)));
        packed
            .failed_recipes
            .retain(|r| only.is_none_or(|w| w.contains(&r.set_key)));
        let hidden: Vec<_> = packed
            .failed_recipes
            .extract_if(.., |r| no_set_sets.contains(&r.set_key))
            .collect();
        let mut no_set_inputs = Vec::new();
        // Note FV1: a failed file's set, from the final sets (joins and `[sets]` edits applied).
        let set_of: BTreeMap<&Path, &str> = sets
            .iter()
            .flat_map(|s| {
                s.members
                    .iter()
                    .map(move |&i| (files[i].path.as_path(), s.key.as_str()))
            })
            .collect();
        // Note FQ1: every source of a refused recipe ends exactly once, against what ends in this run. Not before here: a
        // job can be refused this late. Not later: the skips name files for the `[files]` keys.
        if !packed.failed_recipes.is_empty() || !faces.is_empty() || !hidden.is_empty() {
            let ended: BTreeSet<&Path> = (jobs.iter())
                .filter(|j| written(&j.set_key))
                .flat_map(crate::unmade::files_of)
                .chain((skipped.iter().filter(|s| listed(&s.set))).map(|s| &*s.path))
                // A load failure and a cancelled file have their set only below: the lender's, which a run that
                // exports the borrower alone leaves out.
                .chain(
                    (failed.iter())
                        .filter(|f| {
                            let set = f.set.as_deref();
                            let set = set.or_else(|| set_of.get(f.path.as_path()).copied());
                            only.is_none_or(|w| set.is_none_or(|s| w.contains(s)))
                        })
                        .map(|f| &*f.path),
                )
                .chain(
                    (cancelled.iter().map(PathBuf::as_path))
                        .filter(|p| listed(&set_of.get(p).map(|k| k.to_string()))),
                )
                .chain(derive_own.iter().map(PathBuf::as_path))
                // A helper whose fill has no job ends with the output it was to fill.
                .chain(
                    (fill_owner.iter())
                        .filter(|(_, _, set)| listed(&Some(set.clone())))
                        .map(|(h, ..)| h.as_path()),
                )
                .collect();
            // A shared source gets its ordinary export outcome first. No set can only add missing inputs.
            let editor = (!hidden.is_empty()).then(|| ended.clone());
            let lost = pack::plan::end_lost_sources(&packed.failed_recipes, &faces, files, ended);
            if let Some(mut all) = editor {
                all.extend(lost.iter().map(|s| s.path.as_path()));
                all.extend(
                    jobs.iter()
                        .filter(|j| no_set_sets.contains(&j.set_key))
                        .flat_map(crate::unmade::files_of),
                );
                no_set_inputs = pack::plan::end_lost_sources(&hidden, &[], files, all);
            }
            skipped.extend(lost);
        }
        // Note NS19: a kept colour `.dds` is read only for a set the reference reaches: a slot-1 relative resize of a
        // non-cube map, no slot-1 job, and one candidate (two leave no single map, so no size is consumed). It
        // counts when `read_dds_header` (`read_dds`'s checks on the header and the file length) parses it as decode
        // does and it is no cube or array.
        let (mut has_slot1, mut wants) = (BTreeSet::new(), BTreeSet::new());
        // A refused job still wants its set's kept colour map read, for the unrefused jobs above.
        let jobs_in_run = jobs.iter().map(|j| (j, true));
        for (j, in_run) in jobs_in_run.chain(refused.iter().map(|j| (j, false))) {
            let p = &j.profile;
            if p.subtype.txst_slot() == Some(1) {
                if in_run {
                    has_slot1.insert(j.set_key.clone());
                }
            } else if !p.resize.is_none()
                && p.resize_relative_to.slot() == Some(1)
                && p.subtype != crate::config::Subtype::Cubemap
            {
                wants.insert(j.set_key.clone());
            }
        }
        // Audit 08b-2: an in-place run's own earlier output is no candidate, or each run would size from the last.
        let mut candidates: Vec<&(String, PathBuf)> = kept_colour
            .iter()
            .filter(|(k, _)| wants.contains(k) && !has_slot1.contains(k))
            .collect();
        if !candidates.is_empty() {
            let mut outputs: BTreeMap<&str, Vec<&Path>> = BTreeMap::new();
            // Note HE7: a raw packing input writes nothing at its own output, so that path is no earlier output.
            let writes = |j: &&ResolvedJob| !matches!(j.status, JobStatus::PackingInput { .. });
            for j in jobs
                .iter()
                .filter(|j| wants.contains(&j.set_key))
                .filter(writes)
            {
                outputs.entry(&j.set_key).or_default().push(&j.output);
            }
            candidates.retain(|(k, p)| {
                !outputs
                    .get(k.as_str())
                    .is_some_and(|o| o.iter().any(|out| crate::dds::same_file(p, out)))
            });
        }
        let mut per_set: BTreeMap<&str, usize> = BTreeMap::new();
        for (k, _) in &candidates {
            *per_set.entry(k.as_str()).or_default() += 1;
        }
        let mut kept_refs: Vec<(String, Option<(u32, u32)>)> = vec![];
        for (k, p) in &candidates {
            let alone = per_set[k.as_str()] == 1;
            let dims = alone
                .then(|| {
                    use std::io::Read;
                    // Review I1: the header and the file length decide; the payload is never read here.
                    let file = std::fs::File::open(p).ok()?;
                    let len = file.metadata().ok()?.len();
                    let mut head = Vec::with_capacity(crate::dds::DDS_HEADER_MAX);
                    file.take(crate::dds::DDS_HEADER_MAX as u64)
                        .read_to_end(&mut head)
                        .ok()?;
                    let f = crate::dds::read_dds_header(&head, len).ok()?;
                    let single = !f.is_cubemap && f.dx10.is_none_or(|d| d.array_size <= 1);
                    let dim = |v: u32| v.min(crate::load::MAX_DIM);
                    single.then(|| (dim(f.width), dim(f.height)))
                })
                .flatten();
            kept_refs.push((k.clone(), dims));
        }
        let size_references = |jobs: &mut [ResolvedJob], kept_refs| {
            for j in jobs.iter_mut() {
                if j.assembled() {
                    j.offer.canvas = canvas(j, known(&j.input), &known);
                }
            }
            crate::resize::plan_references(jobs, kept_refs, |j| {
                let own = known(&j.input);
                match &j.cube {
                    Some(c) => own.map(|d| {
                        let s = crate::cube::layout::source_cell(c.layout, d);
                        (s, s)
                    }),
                    None => j.offer.canvas.or(own),
                }
            });
        };
        if let Some((all, _)) = &mut unrefused {
            size_references(all, kept_refs.clone());
        }
        size_references(&mut jobs, kept_refs);
        let ctx = ResolveCtx {
            shaders: &picks,
            ..base_ctx
        };
        // Spec §6.2–6.3 (M4): the set-level variance bake, after packing so a packed roughness member counts, and
        // before `set_resolved` and `file_planned` so both carry the decision.
        let shared: BTreeSet<String> = req
            .shared_roughness
            .iter()
            .map(|id| crate::sets::set_key(&req.output_root, id))
            .collect();
        let borrowed: BTreeMap<String, String> = req
            .borrowed_normal
            .iter()
            .map(|(b, o)| {
                (
                    crate::sets::set_key(&req.output_root, b),
                    crate::sets::set_key(&req.output_root, o),
                )
            })
            .collect();
        for j in &mut jobs {
            j.shader = picks.get(&j.set_key).cloned();
        }
        let helpers = crate::helper::report::reports(
            &ctx,
            &sets,
            files,
            &jobs,
            &fills,
            &packed.cs_kinds,
            &packed.refused_green,
        );
        let bake_cx = crate::bake::plan::BakeCtx {
            target,
            sets: &sets,
            files,
            aliases: registry.alias_table(),
            shared: &shared,
            groups: &req.shared_roughness_groups,
            output_root: &req.output_root,
            borrowed: &borrowed,
        };
        let baking = {
            let by_set = crate::bake::plan::jobs_by_set(&jobs);
            let mut baking = crate::bake::plan::plan_bakes(&bake_cx, &mut jobs, &by_set);
            // Note CL40: the complex `_m` gloss bake, any target.
            baking.extend(crate::bake::plan::plan_gloss_bakes(
                &bake_cx, &mut jobs, &by_set,
            ));
            baking
        };
        if let Some((all, _)) = &mut unrefused {
            for j in all.iter_mut() {
                j.shader = picks.get(&j.set_key).cloned();
            }
            let by_set = crate::bake::plan::jobs_by_set(all);
            crate::bake::plan::plan_bakes(&bake_cx, all, &by_set);
            crate::bake::plan::plan_gloss_bakes(&bake_cx, all, &by_set);
        }
        let peak_admitted_bytes = budget.peak.load(Ordering::Relaxed);
        // DECISIONS N2, Note PT8: a [files] key that names nothing planned is reported once (it stays in the file).
        // Batch-wide: a partial keeps the full plan's verdict (a value edit never changes which keys match).
        let mut keys: BTreeSet<&String> = BTreeSet::new();
        if scope.is_none() {
            keys.extend(file_scopes.allow.keys());
            keys.extend(file_scopes.overrides.iter().filter_map(|o| match &o.scope {
                Scope::Path(k) => Some(k),
                _ => None,
            }));
        }
        let mut rels: Vec<String> = vec![];

        let derived_m =
            |j: &ResolvedJob| (j.derive.as_ref()).is_some_and(|d| d.kind.suffix() == Some("m"));
        let rel_of_path = |p: &Path| -> Option<String> {
            #[cfg(feature = "test-hooks")]
            KEY_PATH_FORMS.fetch_add(1, Ordering::Relaxed);
            let f = InputFile {
                path: p.to_path_buf(),
                rel: PathBuf::from(p.file_name()?),
                game_path: String::new(),
                output: PathBuf::new(),
                kind: InputKind::Image,
                real_rel: None,
            };
            project_rel(file_scopes.root.as_deref()?, &f)
        };
        // No key to check (the usual plan, and every partial one): no match forms are built.
        if file_scopes.root.is_some() && !keys.is_empty() {
            for j in &jobs {
                // A packed output, or a derived `_m` (TA15, Note CN19): the folder of its name (`name_path`) plus its
                // stem (e.g. `rock01_rmaos`; a packed output's own name, Note HS2, whatever output path it has),
                // compared with the extension-less key. A packed output's raw sources count too.
                match crate::pack::plan::matched_stem(j) {
                    // A derived `_m` under the name on disk of its albedo: policy reads it under the alias alone
                    // (`key_stem`), which is added below.
                    Some(_) if derived_m(j) => {}
                    Some(stem) => {
                        if let Some(r) = rel_of_path(crate::pack::plan::name_path(j)) {
                            let dir = r
                                .rsplit_once('/')
                                .map_or(String::new(), |(d, _)| format!("{d}/"));
                            // The output's file name too, in the first source's extension (`virtual_input_as`).
                            let ext = Path::new(&r).extension().and_then(|e| e.to_str());
                            // `KeyForms` takes the extension off: the bare stem would lose what follows a dot in it.
                            rels.push(format!("{dir}{stem}.{}", ext.unwrap_or("png")));
                        }
                    }
                    None => rels.extend(rel_of_path(&j.input)),
                }
                if let Some(pk) = &j.pack {
                    rels.extend(pk.sources.iter().filter_map(|s| rel_of_path(&s.path)));
                }
                // Backlog T18: a cube's faces, and its output stem (folder of the first face + the output's name).
                if let Some(cj) = &j.cube {
                    rels.extend(cj.sources.iter().filter_map(|s| rel_of_path(&s.path)));
                    if let (Some(r), Some(stem)) = (rel_of_path(&j.input), j.output.file_stem()) {
                        let dir = r.rsplit_once('/').map_or("", |(d, _)| d);
                        rels.push(
                            format!("{dir}/{}", stem.to_string_lossy())
                                .trim_start_matches('/')
                                .to_string(),
                        );
                    }
                }
                rels.extend(j.fill.iter().filter_map(|f| rel_of_path(&f.source.path)));
            }
            rels.extend(
                skipped
                    .iter()
                    .chain(&no_set_inputs)
                    .filter_map(|s| rel_of_path(&s.path)),
            );
            // Note DY: a helper consumed by a fill or a recipe, or one that fills nothing, is a planned file.
            rels.extend(helpers.iter().filter_map(|h| rel_of_path(&h.path)));
            // The derive step removed the jobs of PBR set members (Note CN); their keys still name planned files.
            if let Some(d) = &req.derive {
                let members = d.sets.iter().flat_map(|s| &s.members).chain(&d.drop);
                rels.extend(members.filter_map(|p| rel_of_path(p)));
            }
            rels.extend(failed.iter().filter_map(|f| rel_of_path(&f.path)));
            rels.extend(cancelled.iter().filter_map(|p| rel_of_path(p)));
        }
        // Every form a key can match, so each key is one lookup (DECISIONS AV3).
        let mut matched: std::collections::HashSet<String> = rels
            .iter()
            .flat_map(|r| {
                let KeyForms { full, stem } = KeyForms::of(r);
                std::iter::once(full).chain(stem)
            })
            .collect();
        let lost_recipe = !packed.lost.is_empty();
        if !keys.is_empty() {
            matched.extend(packed.lost.into_iter().flatten());
            for j in &jobs {
                let Some(pk) = &j.pack else { continue };
                matched.extend(pack::plan::recipe_keys(ctx.files, pk.kind, &j.entries).cloned());
            }
        }
        let mut unmatched_keys: Vec<String> = (keys.into_iter())
            .filter(|key| !matched.contains(&key.to_lowercase()))
            .cloned()
            .collect();
        // Note PT: a set with a map that could not be read is not derived, and its shader may be another one: its outputs
        // have no name here, so nothing is said to match nothing.
        let unsure = cancel.is_cancelled() || (req.derive.is_some() && !failed.is_empty());
        if !unmatched_keys.is_empty() {
            // A refused recipe's job has the output's name in `game_path` alone, and so has an `_m` of an aliased albedo,
            // so the check above misses them.
            left_out.extend(
                jobs.iter()
                    .filter_map(|j| {
                        let named = || j.game_path.rsplit('/').next().unwrap_or_default();
                        crate::pack::plan::refused_name(j)
                            .or_else(|| derived_m(j).then(|| j.input.with_file_name(named())))
                    })
                    .map(|path| InputFile {
                        rel: PathBuf::from(path.file_name().unwrap_or_default()),
                        path,
                        game_path: String::new(),
                        output: PathBuf::new(),
                        kind: InputKind::Image,
                        real_rel: None,
                    }),
            );
            let names: std::collections::HashSet<String> = (left_out.iter())
                .filter_map(|f| file_scopes.forms_of(f))
                .flat_map(|n| {
                    let KeyForms { full, stem } = n.into_owned();
                    std::iter::once(full).chain(stem)
                })
                .collect();
            unmatched_keys.retain(|k| !names.contains(&k.to_lowercase()));
        }
        let scan = scope.is_none() && req.derive.is_none() && !req.keep_lost;
        let skipped_sources = (scan && !p.outputs.is_empty())
            .then(|| crate::discover::skipped_sources(p, &mut unmatched_keys, cancel))
            .flatten();
        // PT8: the events still name genuine unmatched keys when the text stays silent.
        for key in &unmatched_keys {
            rep.emit(
                None,
                None,
                EventKind::Warning(
                    Warning::new(Code::CfgFileUnmatched, unmatched_key(key))
                        .with_data(serde_json::json!({ "key": key })),
                ),
            );
        }
        if unsure || lost_recipe {
            unmatched_keys.clear();
        }
        // Lines for stderr, never events, so the event stream stays as it is.
        let mut notices: Vec<String> = match &file_scopes.globs {
            Some(globs) if scope.is_none() && !unsure => globs
                .unmatched()
                .map(|g| {
                    format!(
                        "warning: --set \"file:{g}\" matches no input file. A glob is compared with the path below the input folder and the path from textures/; without a / it is compared with the file name."
                    )
                })
                .collect(),
            _ => vec![],
        };
        notices.extend((unmatched_keys.iter()).filter(|k| k.contains(['*', '?', '[', '{'])).map(|k| {
            format!(
                "warning: [files] \"{k}\" matches no file: keys are exact paths. Put a pattern in [[rules]] (match.glob)."
            )
        }));
        // Note NQ9: one run-level note for an ignored key, naming the layers that set it. A partial keeps the full plan's.
        if scope.is_none() {
            let from: BTreeSet<String> = jobs
                .iter()
                .filter_map(|j| j.provenance.get("mips.anti_ringing"))
                .map(ToString::to_string)
                .collect();
            if !from.is_empty() {
                let from: Vec<String> = from.into_iter().collect();
                let named = from
                    .iter()
                    .map(|id| crate::policy::layer_label(id))
                    .collect::<Vec<_>>();
                rep.emit(
                    None,
                    None,
                    EventKind::Warning(
                        Warning::new(
                            Code::CfgKeyIgnored,
                            format!(
                                "mips.anti_ringing is ignored: Kaiser mips and resizes are always clamped to their source range, Mitchell's never; delete it from {}",
                                named.join(", ")
                            ),
                        )
                        .with_data(serde_json::json!({ "key": "mips.anti_ringing", "from": from })),
                    ),
                );
            }
            // Note NR2: one run-level note for textures RDO leaves alone for a reason a later measurement could lift.
            let reasons: BTreeSet<&str> = jobs
                .iter()
                .filter(|j| j.profile.encoder.rdo != crate::config::RdoLevel::Off)
                .filter_map(|j| crate::rdo::noted_no_level_reason(&j.profile))
                .collect();
            if !reasons.is_empty() {
                let said: Vec<&str> = reasons
                    .iter()
                    .map(|r| r.trim_start_matches("no effect: "))
                    .collect();
                rep.emit(
                    None,
                    None,
                    EventKind::Warning(
                        Warning::new(
                            Code::RdoNoLevel,
                            format!(
                                "encoder.rdo is on, but some textures get no Archive size saving: {}",
                                said.join("; ")
                            ),
                        )
                        .with_data(serde_json::json!({ "reasons": reasons })),
                    ),
                );
            }
        }
        let index = crate::shader::JobIndex::new(&jobs);
        let kept_dds = KeptDds::new(&skipped);
        let mut pbr_sets = BTreeSet::new();
        for set in &sets {
            // Fuzz-1a: the `_f` the fuzz map writes counts here, on a copy (`with_f`), as it does for the other
            // members (`member_set`). `sets` never gains it: the fill step and pass 2 resolve the fuzz map with the
            // set again, and its `f` would take the fuzz map's `<base>_f.dds` (the rename guard) or make it a packing
            // input (the `_f` arm).
            let copy;
            let read = if f_sets.contains(&set.key) {
                copy = with_f(set);
                &copy
            } else {
                set
            };
            let Some(pbr) = set_is_pbr(target, read, files) else {
                continue;
            };
            if pbr {
                pbr_sets.insert(set.key.clone());
            }
            let members = set.members.iter().map(|&m| slash(&files[m].path)).collect();
            let pick = picks.get(&set.key).cloned();
            let mut warnings = vec![];
            if let Some(p) = &pick {
                warnings = crate::shader::pick_notes(p, target);
                // Note HG2: a shared set holds only the maps other skin sets use, so no map is missing or extra.
                if !set.shared_skin {
                    let maps = map_members(
                        &ctx,
                        set,
                        &f_sets,
                        files,
                        &index,
                        &kept_dds,
                        registry.alias_table(),
                        &mut kept_paths,
                    );
                    warnings.extend(crate::shader::check_maps(p, target, &maps));
                    let reads_fuzz = || {
                        let spec = p.shader.spec_for(target);
                        spec.required
                            .iter()
                            .chain(spec.optional)
                            .any(|role| role.matches(Some("f"), Some(Subtype::PbrFuzz)))
                    };
                    // A typed pbr_fuzz share has no raw "fuzz" suffix after drop_typed_roles.
                    if !set.shares.is_empty()
                        && target == Target::Cs
                        && !read.suffixes.contains("f")
                    {
                        let alone = !pbr
                            && p.shader == crate::shader::Shader::Default
                            && matches!(p.provenance, crate::shader::ShaderOrigin::Auto(_))
                            && !set
                                .members
                                .iter()
                                .any(|&i| crate::group::is_fuzz_map_image(&files[i]));
                        let reads = reads_fuzz();
                        warnings.extend(set.shares.iter().filter_map(|&i| {
                            let f = &files[i];
                            if hand[i].is_some()
                                || !crate::group::is_fuzz_map_image(f)
                                || !(alone
                                    || reads
                                        && pack::plan::fuzz_reading(&ctx, set, f)
                                            == pack::plan::FuzzReading::Pbr)
                            {
                                return None;
                            }
                            let lender = set_of.get(f.path.as_path())?;
                            pack::plan::unused_fuzz_share(
                                &index,
                                set,
                                lender,
                                f,
                                &req.output_root,
                                alone,
                            )
                        }));
                    }
                }
            }
            rep.emit(
                Some(&set.key),
                None,
                EventKind::SetResolved {
                    members,
                    pbr,
                    bake: baking.contains(&set.key),
                    recipes: packed.reports.remove(&set.key).unwrap_or_default(),
                    shader: pick,
                    warnings,
                },
            );
        }
        for job in &jobs {
            rep.emit_job(
                Some(&key(&job.output)),
                Some(&job.set_key),
                Some(&job.input),
                EventKind::FilePlanned {
                    job: Box::new(job.clone()),
                },
            );
            for w in &job.warnings {
                rep.emit_job(
                    Some(&key(&job.output)),
                    Some(&job.set_key),
                    Some(&job.input),
                    EventKind::Warning(w.clone()),
                );
            }
        }
        // Review 4 I1: a consumed helper that no surviving job, skip, failure or cancellation ends (a helper-free plan
        // skips the walk).
        let fill_ends: Vec<(PathBuf, PathBuf, String)> = if fill_owner.is_empty() {
            vec![]
        } else {
            let ended: BTreeSet<&Path> = jobs
                .iter()
                .flat_map(|j| {
                    let pack = j
                        .pack
                        .iter()
                        .flat_map(|p| p.sources.iter().map(|s| &s.path));
                    let derive = j
                        .derive
                        .iter()
                        .flat_map(|d| d.sources.iter().map(|s| &s.path));
                    let fill = j.fill.iter().map(|f| &f.source.path);
                    std::iter::once(&j.input)
                        .chain(pack)
                        .chain(derive)
                        .chain(fill)
                })
                .chain(skipped.iter().map(|s| &s.path))
                .chain(failed.iter().map(|f| &f.path))
                .chain(&cancelled)
                .chain(&derive_own)
                .map(PathBuf::as_path)
                .collect();
            let mut seen = BTreeSet::new();
            fill_owner
                .into_iter()
                .filter(|(h, ..)| !ended.contains(h.as_path()) && seen.insert(h.clone()))
                .collect()
        };
        for f in &mut failed {
            f.set = f
                .set
                .take()
                .or_else(|| set_of.get(f.path.as_path()).map(|k| k.to_string()));
        }
        // Note HF9: a file cancelled while planning is listed only when its set is in the run (`run` filters the
        // rest; a cancelled path keeps no set, so it is done here, where the sets are known).
        if let Some(only) = &req.write_only {
            let listed = |p: &Path| set_of.get(p).is_none_or(|k| only.contains(*k));
            cancelled.retain(|p| listed(p));
            cancelled_to.retain(|(p, _)| listed(p));
        }
        // Note PT: judged last, when every job, skip and failure is known.
        lost_sets.retain(|n| written(&crate::sets::set_key(&req.output_root, &n.id)));
        let unmade = crate::unmade::of_recipes(
            &packed.failed_recipes,
            jobs.iter().filter(|j| written(&j.set_key)),
            skipped.iter().filter(|s| listed(&s.set)),
            failed.iter().filter(|f| listed(&f.set)),
            &cancelled,
        );
        let plan = Plan {
            preview: req.plan_only,
            request: req.clone(),
            registry: PresetRegistry::clone(registry),
            preset_id: preset_id.clone(),
            target,
            jobs,
            skipped,
            no_set_inputs,
            kept_dds: kept_paths,
            failed,
            peak_admitted_bytes,
            cancelled,
            shaders: picks,
            derive_own,
            fill_ends,
            helpers,
            no_set: no_set.clone(),
            no_set_sets,
            rfaos_inherited: packed.rfaos_inherited,
            recipe_names: packed.recipe_names,
            carried_not_written: Vec::new(),
            kept_twins: KeptTwins::default(),
            notices,
            skipped_sources,
            unmatched_keys,
            unmade,
            unread: vec![],
            read_as: (files.iter())
                .filter(|f| f.real_rel.is_some())
                .map(|f| (f.path.clone(), f.rel.clone()))
                .collect(),
            lost_sets,
            lost_cubes,
            lost_details,
            sources: Arc::new(sources),
            unrefused,
            cancelled_to,
        };
        Ok((plan, pbr_sets, f_sets))
    }

    /// Predict each scoped, ready output under the plan's existing-output policy, without writing or compacting
    /// the manifest. Cancellation discards the whole preview.
    pub fn currency_preview(
        &self,
        plan: &Plan,
        cancel: &CancelToken,
    ) -> Result<BTreeMap<String, PreviewVerdict>, EngineError> {
        if cancel.is_cancelled() {
            return Err(EngineError::Fatal("currency preview cancelled".into()));
        }
        let manifest = Manifest::at(&plan.request.output_root);
        let existing = manifest.read().map_err(|e| {
            EngineError::Fatal(format!("manifest {}: {e}", manifest.path().display()))
        })?;
        self.judge_ready(plan, &existing, cancel, |j| (j.key, j.verdict))
    }

    /// [`Engine::currency_preview`] by the records in `existing`: `each` of the ready jobs in plan order, with what its
    /// verdict comes from.
    pub(crate) fn judge_ready<'a, T, C: FromIterator<T>>(
        &self,
        plan: &'a Plan,
        existing: &'a BTreeMap<String, ManifestEntry>,
        cancel: &CancelToken,
        each: impl Fn(Judged<'a>) -> T,
    ) -> Result<C, EngineError> {
        let req = &plan.request;
        let pool = thread_pool(req.jobs)?;
        let encoders = EncoderVersions::current(Bc7Route::Std);
        let bc6h = Bc6hMaxNames::current();
        let judged = classify_ready_jobs(None, plan, existing, &encoders, &bc6h, &pool, cancel)
            .into_iter()
            .take_while(|_| !cancel.is_cancelled())
            .map(|(job, key, record, recorded, look)| {
                let (presence, recorded, ownership) =
                    at_verdict(job, req, &encoders, &bc6h, record, recorded, look);
                let verdict =
                    preview_verdict(req, &job.output, presence, recorded, ownership.as_ref());
                each(Judged {
                    job,
                    key,
                    record,
                    verdict,
                    ownership,
                })
            })
            .collect();
        if cancel.is_cancelled() {
            return Err(EngineError::Fatal("currency preview cancelled".into()));
        }
        Ok(judged)
    }

    /// Report the plan's skipped and failed files, then (unless `dry_run`) convert every ready file and emit
    /// `batch_done`. Cancelled files are listed in `batch_done` and leave no output: the files cancelled while
    /// planning, and once `cancel` is set every ready file not yet started, including one a dry run would only
    /// have listed and one that would have been up to date or kept by `--on-existing`.
    pub fn run(
        &self,
        plan: Plan,
        rep: &Reporter,
        cancel: &CancelToken,
    ) -> Result<BatchSummary, EngineError> {
        self.run_listed(plan, rep, cancel).map_err(|s| s.error)
    }

    /// [`Engine::run`] that also gives what a stopped run did not make.
    pub fn run_listed(
        &self,
        mut plan: Plan,
        rep: &Reporter,
        cancel: &CancelToken,
    ) -> Result<BatchSummary, Stopped> {
        refuse_preview(plan.preview || plan.request.plan_only)?;
        let mut timing = ProfileCall::begin(&plan.request, profile::CallKind::Run);
        let _batch = timing.as_ref().map(|t| t.recorder.enter_batch(t.id));
        let _span = profile::span(Timing::Run);
        let run_call = timing.as_ref().map(|t| t.id);
        // Note HF9: a partial or excluding run covers the listed sets only, from its first event and count; an entry
        // with no set (an input duplicate) is a project-wide fact and stays.
        if let Some(only) = &plan.request.write_only {
            let listed = |s: Option<&String>| s.is_none_or(|s| only.contains(s));
            plan.skipped.retain(|s| listed(s.set.as_ref()));
            plan.failed.retain(|f| listed(f.set.as_ref()));
            plan.fill_ends.retain(|(_, _, set)| only.contains(set));
        }
        let carried = std::mem::take(&mut plan.carried_not_written);
        let req = &plan.request;
        let mut summary = BatchSummary {
            failed: plan.failed.len() as u32,
            cancelled: plan.cancelled.clone(),
            cancelled_to: plan.cancelled_to.clone(),
            not_written: carried,
            ..Default::default()
        };
        // Every skip carries the file's set key (review M9).
        let key = |out: &Path| output_key(&req.output_root, out);
        let skip = |output: &Path,
                    set: Option<&str>,
                    path: &Path,
                    kind: SkipKind,
                    code: Option<Code>,
                    reason: String,
                    s: &mut BatchSummary| {
            rep.emit_job(
                Some(&key(output)),
                set,
                Some(path),
                EventKind::FileSkipped {
                    kind,
                    code,
                    reason,
                    check_passed: None,
                    not_written: None,
                },
            );
            s.skipped += 1;
        };
        if req.keep_lost && cancel.is_cancelled() {
            return Err(crate::inventory::cancelled().into());
        }
        let skips = plan.reported_skips();
        let earlier = plan.skipped.len() - skips.len();
        for s in &skips {
            let kind = s.kind();
            skip(
                &s.output,
                s.set.as_deref(),
                &s.path,
                kind,
                s.code,
                s.reason.clone(),
                &mut summary,
            );
            if kind != SkipKind::Duplicate {
                summary.skipped_intentional += 1;
            }
        }
        if earlier > 0 {
            rep.emit(
                None,
                None,
                EventKind::Warning(
                    Warning::new(
                        Code::InDdsSkipped,
                        format!(
                            "{earlier} earlier outputs in the input folder were not re-read (DDS inputs are not re-encoded by default)"
                        ),
                    )
                    .with_data(serde_json::json!({ "count": earlier })),
                ),
            );
        }
        for f in &plan.failed {
            rep.emit_job(
                Some(&key(&f.output)),
                f.set.as_deref(),
                Some(&f.path),
                EventKind::FileFailed {
                    stage: f.stage,
                    error: f.error.clone(),
                },
            );
        }
        // Note DY (review 4 I1): a helper whose target has no job ends with the output it filled.
        for (helper, output, set) in &plan.fill_ends {
            rep.emit_job(
                Some(&key(output)),
                Some(set),
                Some(helper),
                EventKind::FileSkipped {
                    kind: SkipKind::PackedSource,
                    code: None,
                    reason: format!("filled into {}", slash(output)),
                    check_passed: None,
                    not_written: None,
                },
            );
        }
        // The conflict skip ends a kept map even when the winner failed before it got a job (VH6).
        // A file a recipe packs already ends with the pack event (CN26).
        let mut derive_read: BTreeSet<&Path> = plan
            .derive_own
            .iter()
            .map(PathBuf::as_path)
            .chain(
                plan.skipped
                    .iter()
                    .filter(|s| s.code == Some(Code::DerivePathConflict))
                    .map(|s| s.path.as_path()),
            )
            .chain(
                plan.scoped_jobs()
                    .filter_map(|j| j.pack.as_ref())
                    .flat_map(|pk| pk.sources.iter().map(|s| s.path.as_path())),
            )
            .collect();
        // A refused job's failure, a taken output path's skip and a load failure each end a file that another set's
        // recipe may pack too.
        let refused_inputs: BTreeSet<&Path> = (plan.scoped_jobs())
            .filter(|j| matches!(j.status, JobStatus::Error { .. }))
            .map(|j| j.input.as_path())
            .chain(
                (plan.skipped.iter())
                    .filter(|s| s.code == Some(Code::InDuplicate))
                    .map(|s| s.path.as_path()),
            )
            .chain(plan.failed.iter().map(|f| f.path.as_path()))
            .collect();
        for job in plan.scoped_jobs() {
            let (set, path) = (Some(job.set_key.as_str()), Some(job.input.as_path()));
            // A raw map consumed by a recipe has no job of its own: its terminal event names the packed output. So
            // does each file a derived job reads (Note CN23), once, naming the first derived output it feeds.
            let consumed = job
                .pack
                .iter()
                .flat_map(|pk| pk.sources.iter().map(|s| (&s.path, "packed")))
                .chain(
                    job.derive
                        .iter()
                        .flat_map(|d| d.sources.iter().map(|s| (&s.path, "derived")))
                        // Note DY: so does a helper, with the first output it fills, unless a recipe packs it too.
                        .chain(job.fill.iter().map(|f| (&f.source.path, "filled")))
                        .filter(|(p, _)| derive_read.insert(p.as_path())),
                )
                // DECISIONS DS8: each face of a face-set cube (a broken set lists its lead file only), keyed by the
                // cube's output like a packed source.
                .chain(
                    job.cube
                        .iter()
                        .filter(|c| c.layout == crate::config::CubeLayout::Faces)
                        .flat_map(|c| c.sources.iter().map(|s| (&s.path, "cubed"))),
                );
            for (path, how) in consumed
                .filter(|(p, how)| *how != "packed" || !refused_inputs.contains(p.as_path()))
            {
                rep.emit_job(
                    Some(&key(&job.output)),
                    set,
                    Some(path),
                    EventKind::FileSkipped {
                        kind: SkipKind::PackedSource,
                        code: None,
                        reason: format!("{how} into {}", slash(&job.output)),
                        check_passed: None,
                        not_written: None,
                    },
                );
            }
            let (code, reason) = outcome(job);
            let kind = match &job.status {
                JobStatus::Ready => continue,
                JobStatus::Unresolved { .. } => SkipKind::Unresolved,
                JobStatus::Blocked { .. } => SkipKind::Blocked,
                // Spec §4.4/§6.4 (DECISIONS Note M4): it does not make the batch partial.
                JobStatus::PackingInput { .. } => {
                    let kind = SkipKind::PackingInput;
                    let ended = EventKind::FileSkipped {
                        kind,
                        code,
                        reason,
                        check_passed: None,
                        not_written: None,
                    };
                    rep.emit_job(Some(&key(&job.output)), set, path, ended);
                    continue;
                }
                // Spec §10: an error-severity code fails the file.
                JobStatus::Error { .. } => {
                    summary.failed += 1;
                    let (stage, error) = (Stage::Resolve, reason);
                    let ended = EventKind::FileFailed { stage, error };
                    rep.emit_job(Some(&key(&job.output)), set, path, ended);
                    continue;
                }
            };
            skip(
                &job.output,
                set,
                &job.input,
                kind,
                code,
                reason,
                &mut summary,
            );
        }
        summary.unmade = plan.not_made(&skips);
        if req.dry_run {
            if let Some(e) = folder_conflict(&req.output_root) {
                let root = req.output_root.display();
                return Err(Stopped {
                    error: EngineError::Fatal(format!("output root {root}: {e}")),
                    unmade: plan.not_run(),
                    lines: vec![],
                });
            }
            for job in plan.ready_jobs() {
                if cancel.is_cancelled() {
                    summary.cancel(job);
                } else if let Some(error) = write_conflict(req, &job.output) {
                    let stage = Stage::Write;
                    summary.failed += 1;
                    let entry = Unmade::failed(&job.input, &job.output, stage, &error);
                    summary.unmade.push(entry);
                    let (set, path) = (Some(job.set_key.as_str()), Some(job.input.as_path()));
                    let ended = EventKind::FileFailed { stage, error };
                    rep.emit_job(Some(&key(&job.output)), set, path, ended);
                } else {
                    summary.ready += 1;
                }
            }
            summary.cancelled.sort();
            rep.emit(None, None, done_event(&summary, true));
            return Ok(summary);
        }

        // Carry 8: the encoders' tables (bc7e, the BC6H profiles) are global state; set them once before any encode.
        encoders_sys::init();
        plan.sources.look_again();
        let manifest = Manifest::at(&req.output_root);
        let start = || {
            req.guard_folders(plan.ready_jobs().map(|j| j.output.as_path()))?;
            std::fs::create_dir_all(&req.output_root).map_err(|e| {
                EngineError::Fatal(format!("output root {}: {e}", req.output_root.display()))
            })?;
            let unusable = |e: std::io::Error| {
                EngineError::Fatal(format!("manifest {}: {e}", manifest.path().display()))
            };
            let existing = manifest.load().map_err(unusable)?;
            Ok((existing, thread_pool(req.jobs)?))
        };
        let (existing, pool) = match start() {
            Ok(ready) => ready,
            Err(error) => {
                let mut unmade = std::mem::take(&mut summary.unmade);
                plan.add_not_run(&mut unmade, plan.ready_jobs());
                return Err(Stopped {
                    error,
                    unmade,
                    lines: vec![],
                });
            }
        };
        // Note JA: the outputs kept for an older encode version, per format and per sub-type, for the run's one line.
        let mut older_by_format: BTreeMap<Format, u32> = BTreeMap::new();
        let mut older_by_subtype: BTreeMap<Subtype, u32> = BTreeMap::new();
        enum Work<'a> {
            Encode(&'a ResolvedJob, PresetRef, ClaimInput<'a>),
            Check(&'a ResolvedJob, String, &'a ManifestEntry),
        }
        let mut todo = vec![];
        let encoders = EncoderVersions::current(Bc7Route::Std);
        let bc6h = Bc6hMaxNames::current();
        for (job, job_key, record, recorded, look) in {
            let _span = profile::span(Timing::RunClassify);
            classify_ready_jobs(run_call, &plan, &existing, &encoders, &bc6h, &pool, cancel)
        } {
            if cancel.is_cancelled() {
                summary.cancel(job);
                continue;
            }
            let (mut presence, recorded, ownership) =
                at_verdict(job, req, &encoders, &bc6h, record, recorded, look);
            let exists = presence != Presence::Absent;
            let scope = scoped(req, &job.output);
            let verdict = scope_verdict(
                ready_verdict(req.on_existing, exists, recorded, ownership.as_ref()),
                scope,
                presence,
                ownership.as_ref(),
            );
            let reason = match verdict {
                PreviewVerdict::OnExistingSkip => {
                    let reason = SKIPPED_EXISTING;
                    summary.unmade.push(Unmade::kept(job, reason));
                    skip(
                        &job.output,
                        Some(&job.set_key),
                        &job.input,
                        SkipKind::OnExistingSkip,
                        None,
                        reason.into(),
                        &mut summary,
                    );
                    summary.skipped_intentional += 1;
                    continue;
                }
                PreviewVerdict::UnknownExisting => {
                    // Review I1: read once, so the listed file carries the hash an approval binds to.
                    let observed = observe(&job.output);
                    if observed == Observation::Absent {
                        // Gone since the verdict's look (review T3 minor): written from `Absent`, so no-clobber, and
                        // a file put there meanwhile is kept.
                        presence = Presence::Absent;
                        None
                    } else {
                        let reason = match &observed {
                            Observation::Unreadable(e) => NotWrittenReason::Unreadable(e.clone()),
                            _ => NotWrittenReason::Unrecorded,
                        };
                        let nw = not_written(&job.output, reason, observed);
                        report_not_written(rep, job, &job_key, &nw, false);
                        summary.not_written.push(nw);
                        summary.skipped += 1;
                        continue;
                    }
                }
                PreviewVerdict::ChangedExisting => {
                    // `ready_verdict` gives it only for `NotOurs`; anything else still keeps the file.
                    let (reason, observed) = match ownership {
                        Some(Ownership::NotOurs { reason, observed }) => (reason, observed),
                        _ => (NotWrittenReason::Changed, observe(&job.output)),
                    };
                    let nw = not_written(&job.output, reason, observed);
                    report_not_written(rep, job, &job_key, &nw, true);
                    summary.not_written.push(nw);
                    summary.skipped += 1;
                    continue;
                }
                PreviewVerdict::WillWrite => None,
                // Only `preview_approval` makes these; the run decides an approval at publication.
                PreviewVerdict::ChangedSinceApproved | PreviewVerdict::WillWriteIfUnchanged => {
                    unreachable!("a preview-only verdict reached the run")
                }
                PreviewVerdict::Current => {
                    if let Some(entry) = due_check(req, record) {
                        todo.push(Work::Check(job, job_key.clone(), entry));
                        continue;
                    }
                    Some("up to date".into())
                }
                PreviewVerdict::Kept {
                    older_encode,
                    lower_target,
                } => {
                    let mut why = vec![];
                    if older_encode {
                        summary.kept_older_encode += 1;
                        *older_by_format.entry(job.profile.format).or_default() += 1;
                        *older_by_subtype.entry(job.profile.subtype).or_default() += 1;
                        why.push(match req.ev {
                            EvScope::Matching(_) => {
                                "written by an older encode version (outside the --property scope)"
                            }
                            _ => "written by an older encode version (--ev re-encodes it)",
                        });
                    }
                    if lower_target {
                        summary.kept_lower_target += 1;
                        why.push("encoded at a higher quality target");
                    }
                    Some(format!("kept: {}", why.join("; ")))
                }
            };
            if let Some(reason) = reason {
                summary.up_to_date += 1;
                rep.emit_job(
                    Some(&job_key),
                    Some(&job.set_key),
                    Some(&job.input),
                    EventKind::FileSkipped {
                        kind: SkipKind::UpToDate,
                        code: None,
                        reason,
                        check_passed: None,
                        not_written: None,
                    },
                );
                continue;
            }
            // Spec §3.7 (Task 26a): an aliased file records its alias preset and that preset's chain.
            let preset = match &job.suffix_alias {
                Some(a) => plan
                    .registry
                    .alias_chain(&a.preset, plan.target)
                    .ok()
                    .and_then(|c| PresetRef::for_preset(&plan.registry, &a.preset, Some(&c))),
                None => PresetRef::for_preset(&plan.registry, &plan.preset_id, None),
            };
            match preset {
                Some(p) => {
                    // Review r2 I2, FS-C14: a present output classification did not read is read once, at the start
                    // of its job on the pool (`run_one`), before its encode.
                    let input = ClaimInput {
                        entry: record,
                        presence,
                        ownership,
                        overwrite: req.on_existing == OnExisting::Overwrite || scope.foreign,
                        approved: scope.approved,
                    };
                    todo.push(Work::Encode(job, p, input));
                }
                None => {
                    summary.failed += 1;
                    let stage = Stage::Resolve;
                    let error = "internal error: the resolving preset is not in the registry";
                    summary
                        .unmade
                        .push(Unmade::failed(&job.input, &job.output, stage, error));
                    rep.emit_job(
                        Some(&key(&job.output)),
                        Some(&job.set_key),
                        Some(&job.input),
                        EventKind::FileFailed {
                            stage,
                            error: error.into(),
                        },
                    );
                }
            }
        }

        // Both a validation in place and a publication append a record. No worker has started yet.
        if !todo.is_empty() {
            manifest.check_appendable().map_err(|e| {
                let pending = todo.iter().map(|work| match work {
                    Work::Encode(job, ..) | Work::Check(job, ..) => *job,
                });
                let mut unmade = std::mem::take(&mut summary.unmade);
                plan.add_not_run(&mut unmade, pending);
                Stopped {
                    error: EngineError::Fatal(format!(
                        "manifest {}: {e}",
                        manifest.path().display()
                    )),
                    unmade,
                    lines: vec![],
                }
            })?;
        }

        // Note RE: built only for an output that would be created, so a run whose files are all there pays nothing.
        let creates = |w: &Work| matches!(w, Work::Encode(_, _, input) if input.creates(req));
        let donors = todo.iter().any(creates).then(|| {
            let replaced = todo
                .iter()
                .filter_map(|w| match w {
                    Work::Encode(job, _, input) if input.presence != Presence::Absent => {
                        Some(record_path(&req.output_root, &job.output).to_lowercase())
                    }
                    _ => None,
                })
                .collect();
            Donors::index(req, &encoders, &bc6h, existing.values(), &replaced)
        });

        let workers = pool.current_num_threads();
        let budget = Budget::new(budget_limit(req), workers);
        let listed = summary.unmade.len();
        let state = Mutex::new(summary);
        // Admission runs on the calling thread (outside the pool) and only spawns admitted files, so no pool thread
        // ever blocks on the budget. A pool thread blocked in `acquire` while its nested band-parallel encode stole
        // another file's task could otherwise hold budget forever (deadlock).
        let join = profile::span(Timing::ScopeJoin);
        pool.in_place_scope(|scope| {
            let _span = profile::span(Timing::Dispatch);
            for work in &todo {
                let job = match *work {
                    Work::Check(job, ..) | Work::Encode(job, ..) => job,
                };
                if cancel.is_cancelled() {
                    lock(&state).cancel(job);
                    continue;
                }
                let est = {
                    let _span = profile::span(Timing::RunAdmitEstimate);
                    let search_workers = if matches!(work, Work::Encode(..)) {
                        workers
                    } else {
                        0
                    };
                    job_bytes(job, search_workers)
                };
                {
                    let _span = profile::span(Timing::RunAdmitWait);
                    budget.acquire(est);
                }
                let admitted = Admitted(&budget, est);
                if cancel.is_cancelled() {
                    drop(admitted);
                    lock(&state).cancel(job);
                    continue;
                }
                let (state, manifest, bc6h) = (&state, &manifest, &bc6h);
                let (donors, sources) = (donors.as_ref(), &plan.sources);
                scope.spawn(move |_| {
                    let _admitted = admitted;
                    if cancel.is_cancelled() {
                        lock(state).cancel(job);
                        return;
                    }
                    match *work {
                        Work::Check(_, ref job_key, entry) => {
                            check_one(job, job_key, entry, cancel, rep, manifest, state)
                        }
                        Work::Encode(_, ref preset, ref input) => run_one(
                            run_call, job, req, preset, cancel, rep, manifest, state, input, bc6h,
                            donors, sources,
                        ),
                    }
                });
            }
        });
        drop(join);
        if let Some(t) = &mut timing {
            t.limit = budget.limit;
            t.peak = budget.peak.load(Ordering::Relaxed);
        }
        let mut summary = state.into_inner().unwrap_or_else(|e| e.into_inner());
        summary.cancelled.sort();
        // The workers list their failures in any order.
        summary.unmade[listed..].sort_by(|a, b| (&a.input, &a.output).cmp(&(&b.input, &b.output)));
        summary.not_written.sort_by(|a, b| a.path.cmp(&b.path));
        for w in kept_warnings(&summary, &req.ev, &older_by_format, &older_by_subtype) {
            rep.emit(None, None, EventKind::Warning(w));
        }
        rep.emit(None, None, done_event(&summary, false));
        Ok(summary)
    }
}

/// Note JA: one run-level line per reason `if-changed` kept outputs, so a run that keeps thousands reports them once.
/// `by_format` and `by_subtype` count the outputs kept for an older encode version.
fn kept_warnings(
    s: &BatchSummary,
    ev: &EvScope,
    by_format: &BTreeMap<Format, u32>,
    by_subtype: &BTreeMap<Subtype, u32>,
) -> Vec<Warning> {
    let outputs = |n: u32| {
        if n == 1 {
            "1 output was".to_string()
        } else {
            format!("{n} outputs were")
        }
    };
    let mut out = vec![];
    if s.kept_older_encode > 0 {
        let n = s.kept_older_encode;
        // The message lists the formats in `Format` order; the data maps come out sorted by id (serde_json has no
        // `preserve_order` here).
        let per = by_format
            .iter()
            .map(|(f, k)| format!("{} {k}", f.id()))
            .collect::<Vec<_>>()
            .join(", ");
        let them = if n == 1 { "it" } else { "them" };
        let how = match ev {
            EvScope::Off => {
                format!("; --ev re-encodes {them}, --ev --property <words> only the matching ones")
            }
            EvScope::Matching(_) => {
                let are = if n == 1 { "it is" } else { "they are" };
                format!("; {are} outside the --property scope")
            }
            // Unreachable: under `All` an output of an older encode version is re-encoded, never kept.
            EvScope::All => String::new(),
        };
        out.push(
            Warning::new(
                Code::OutKeptOlderEncode,
                format!(
                    "{} written by an older encode version and kept ({per}){how}",
                    outputs(n)
                ),
            )
            .with_data(serde_json::json!({
                "count": n,
                "by_format": by_format.iter().map(|(f, k)| (f.id(), *k)).collect::<BTreeMap<_, _>>(),
                "by_subtype": by_subtype.iter().map(|(t, k)| (t.id(), *k)).collect::<BTreeMap<_, _>>(),
            })),
        );
    }
    if s.kept_lower_target > 0 {
        let n = s.kept_lower_target;
        let them = if n == 1 { "it" } else { "them" };
        out.push(
            Warning::new(
                Code::OutKeptLowerTarget,
                format!(
                    "{} encoded at a higher quality target than asked and kept; --on-existing overwrite re-encodes {them}",
                    outputs(n)
                ),
            )
            .with_data(serde_json::json!({ "count": n })),
        );
    }
    out
}

/// Whether a packed job's recorded `pack.*` provenance entries equal the ones it resolves now: the same keys, and
/// each label's pick (inversion and channel, not the source's file name: the source hash covers its bytes) equals
/// the recorded one. Pass two can select the same profile after pass one's source-channel choice changed, so the
/// profile hash alone does not identify the pack. A job without `pack`, and a record that holds no `pack.*` key
/// (written before the labels existed), have nothing to compare and return true (Note NW5).
///
/// A label is never parsed: `source:1-a.png:R` is an inverted `a.png` or a plain `1-a.png`. The job's labels are made
/// again with the names the record has for the same sources, which `currency_of` has matched one to one in order.
pub(crate) fn pack_identity_matches(entry: &ManifestEntry, job: &ResolvedJob) -> bool {
    let Some(pk) = &job.pack else {
        return true;
    };
    let Some(recorded) = entry.raw["provenance"].as_object() else {
        return true;
    };
    let count = recorded.keys().filter(|k| k.starts_with("pack.")).count();
    if count == 0 {
        return true;
    }
    let recorded_path = |path: &Path| {
        let i = pk.sources.iter().position(|s| s.path == path)?;
        let mut sources = entry.sources.iter().filter(|r| r.bake.is_none());
        sources.nth(i).map(|r| PathBuf::from(&r.path))
    };
    let mut expected = 0;
    let same = ["r", "g", "b", "a"]
        .iter()
        .zip(&pk.channels)
        .all(|(ch, c)| {
            let mut c = c.clone();
            if let pack::ChannelSource::Source { path, .. } = &mut c {
                if let Some(p) = recorded_path(path) {
                    *path = p;
                }
            }
            let Some(label) = c.provenance(pk.gray) else {
                return true;
            };
            expected += 1;
            recorded.get(&format!("pack.{ch}")).and_then(Value::as_str)
                == Some(label.to_string().as_str())
        });
    same && expected == count
}

/// The listed form of a kept output: why, and the hash seen there when it could be read.
fn not_written(output: &Path, reason: NotWrittenReason, observed: Observation) -> NotWritten {
    NotWritten {
        path: output.to_path_buf(),
        reason,
        disk_sha256: match observed {
            Observation::Present { sha256 } => Some(sha256),
            Observation::Absent | Observation::Unreadable(_) => None,
        },
        staged_left: None,
    }
}

// Note LY: an output that is not ours is kept and named, with why: `OUT-UNKNOWN-EXISTING` without a record,
// `OUT-CHANGED-EXISTING` with one. The text names no flag, as the right one depends on the mode (FS-C10).
pub(crate) fn report_not_written(
    rep: &Reporter,
    job: &ResolvedJob,
    key: &str,
    nw: &NotWritten,
    recorded: bool,
) {
    let emit = |kind| rep.emit_job(Some(key), Some(&job.set_key), Some(&job.input), kind);
    let code = if recorded {
        Code::OutChangedExisting
    } else {
        Code::OutUnknownExisting
    };
    let reason = nw.reason.to_string();
    emit(EventKind::Warning(Warning::new(
        code,
        format!("{}: {reason}; kept", slash(&job.output)),
    )));
    emit(EventKind::FileSkipped {
        kind: SkipKind::UnknownExisting,
        code: Some(code),
        reason,
        check_passed: None,
        not_written: Some(Box::new(nw.clone())),
    });
}

/// Check one admitted current output. Only the manifest is updated on success. Events carry the run loop's `job_key`.
fn check_one(
    job: &ResolvedJob,
    job_key: &str,
    entry: &ManifestEntry,
    cancel: &CancelToken,
    rep: &Reporter,
    manifest: &Manifest,
    state: &Mutex<BatchSummary>,
) {
    let emit = |kind| rep.emit_job(Some(job_key), Some(&job.set_key), Some(&job.input), kind);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        check_in_place(job, entry, cancel, manifest)
    }));
    let (stage, error) = match result {
        Ok(Ok(report)) => {
            for w in report.warnings {
                emit(EventKind::Warning(w));
            }
            let suffix = if report.summary.passed {
                CHECKED_IN_PLACE
            } else {
                CHECKED_IN_PLACE_FAILED
            };
            emit(EventKind::FileSkipped {
                kind: SkipKind::UpToDate,
                code: None,
                reason: format!("up to date; {suffix}"),
                check_passed: Some(report.summary.passed),
                not_written: None,
            });
            let mut s = lock(state);
            s.up_to_date += 1;
            s.checked += 1;
            if !report.summary.passed {
                s.checked_failed += 1;
                s.invalid.push((job.input.clone(), job.output.clone()));
            }
            return;
        }
        Ok(Err(FileError::Cancelled)) => {
            lock(state).cancel(job);
            return;
        }
        Ok(Err(FileError::Failed(stage, error))) => (stage, error),
        Err(panic) => (
            Stage::Validate,
            format!("internal error: {}", panic_message(&*panic)),
        ),
    };
    fail(state, job, stage, &error);
    emit(EventKind::FileFailed { stage, error });
}

/// Count and list one file that failed in the run.
fn fail(state: &Mutex<BatchSummary>, job: &ResolvedJob, stage: Stage, error: &str) {
    let entry = Unmade::failed(&job.input, &job.output, stage, error);
    let mut s = lock(state);
    s.failed += 1;
    s.unmade.push(entry);
}

/// Convert one admitted file under `catch_unwind` and report its outcome. Its claim is finished first, from what its
/// verdict saw (`input`): an output classification did not read is observed here, on the pool, before `file_started`
/// and this job's encode and publish (FS-C14). A file found not ours at publication is kept, reported (its record
/// picks the code) and listed. A file that fails or panics after its output was published (manifest append) is
/// cleaned up by its write's kind (`cleanup_after_failure`), and the failure says what was kept. A panic is reported
/// at the last stage the file entered (review M10).
#[allow(
    clippy::too_many_arguments,
    reason = "one file's call from the batch worker, whose job, request, preset, cancel token, reporter, manifest, summary state, claim inputs, donors and sources each have a different owner; most go on unchanged to process_file"
)]
fn run_one(
    run_call: Option<u32>,
    job: &ResolvedJob,
    req: &BatchRequest,
    preset: &PresetRef,
    cancel: &CancelToken,
    rep: &Reporter,
    manifest: &Manifest,
    state: &Mutex<BatchSummary>,
    input: &ClaimInput,
    bc6h: &Bc6hMaxNames,
    donors: Option<&Donors>,
    sources: &Sources,
) {
    let (set, path) = (Some(job.set_key.as_str()), Some(job.input.as_path()));
    let key = output_key(&req.output_root, &job.output);
    let _job = req
        .profile
        .as_ref()
        .zip(run_call)
        .map(|(r, call)| r.enter_job(call, &key));
    let spec = claim_spec(
        input.entry,
        input.presence,
        input.ownership.clone(),
        input.overwrite,
        input.approved,
        || observe(&job.output),
    );
    let recorded = input.entry.is_some();
    let emit = |kind: EventKind| rep.emit_job(Some(&key), set, path, kind);
    emit(EventKind::FileStarted);
    let tracker = FileTracker::default();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _span = profile::span(Timing::File);
        process_file(
            job,
            req,
            preset,
            cancel,
            rep,
            manifest,
            &tracker,
            &spec.claim(),
            spec.first.clone(),
            bc6h,
            donors.filter(|_| input.creates(req)),
            sources,
        )
    }));
    let (stage, error) = match r {
        Ok(Ok(FileResult::NotWritten(nw))) => {
            report_not_written(rep, job, &key, &nw, recorded);
            let mut s = lock(state);
            s.skipped += 1;
            s.not_written.push(nw);
            return;
        }
        Ok(Ok(FileResult::Written(out))) => {
            for w in &out.report.warnings {
                emit(EventKind::Warning(w.clone()));
            }
            {
                let mut s = lock(state);
                s.converted += 1;
                s.copied += u32::from(out.copied_from.is_some());
                if !out.report.summary.passed {
                    s.validation_failed += 1;
                    s.invalid.push((job.input.clone(), out.output.clone()));
                }
            }
            emit(EventKind::FileDone {
                output: slash(&out.output),
                validation: out.report.summary,
                copied_from: out.copied_from.as_deref().map(slash),
            });
            return;
        }
        Ok(Err(FileError::Cancelled)) => {
            lock(state).cancel(job);
            return;
        }
        Ok(Err(FileError::Failed(stage, error))) => (stage, error),
        Err(panic) => (
            tracker.stage.get(),
            format!("internal error: {}", panic_message(&*panic)),
        ),
    };
    let written = tracker.written.take();
    let written = written
        .as_ref()
        .map(|(kind, sha256)| (kind, sha256.as_str()));
    let kept = kept_note(
        written.map(|(kind, _)| *kind),
        cleanup_after_failure(&job.output, written),
    );
    let error = error + &kept;
    fail(state, job, stage, &error);
    emit(EventKind::FileFailed { stage, error });
}

/// The end of a failure message after `cleanup_after_failure`: what was kept, and where (review r2 C2, r3 I1).
pub(crate) fn kept_note(
    kind: Option<Written>,
    cleanup: std::io::Result<Option<Removed>>,
) -> String {
    match (kind, cleanup) {
        (Some(Written::Replaced), _) => "; the new file is kept without a record".to_owned(),
        (_, Ok(Some(removed))) => match (&removed, removed.retained()) {
            (Removed::KeptAs(_), Some(p)) => {
                format!(
                    "; a different file was found there and kept as {}",
                    slash(p)
                )
            }
            (_, Some(p)) => format!("; it could not be read and was kept at {}", slash(p)),
            (_, None) => String::new(),
        },
        (_, Ok(None)) => String::new(),
        (_, Err(e)) => format!("; it could not be removed ({e})"),
    }
}

/// Spec C4: clean up after a file failed once its output was published (`written`: the kind and the buffer's hash).
/// A created output is removed through `publish::remove_if`, so only while its bytes are the ones written; what it
/// keeps instead (`Removed::retained`) the failure names. A replaced output is kept: it is complete, the file it
/// replaced was Tessalith's and is already gone, and the next run lists it as changed. An adopted one is left alone.
pub(crate) fn cleanup_after_failure(
    output: &Path,
    written: Option<(&Written, &str)>,
) -> std::io::Result<Option<Removed>> {
    match written {
        Some((Written::Created, sha256)) => crate::publish::remove_if(output, sha256).map(Some),
        Some((Written::Replaced | Written::Adopted, _)) | None => Ok(None),
    }
}

/// The set keyed `key` in `sets`, which are sorted by key (`group_sets_with`, `apply_set_edits` and the scope filter
/// keep that order): the first of equal keys, as a scan finds it.
fn set_by_key<'a>(sets: &'a [TextureSet], key: &str) -> Option<&'a TextureSet> {
    let at = sets.partition_point(|s| {
        visit!(SetLookup, 1);
        s.key.as_str() < key
    });
    sets.get(at).filter(|s| s.key == key)
}

/// The number of sets from which `explicit_shaders` indexes their folded ids.
const SHADER_INDEX_FROM: usize = 8;

/// Planning step 6a (DECISIONS Note S-shader-1/-2): set key → explicit shader, from `req.set_shaders` then the
/// `set:` overrides in command-line order (later wins). An id names a set by `sets::set_id`; a command-line id
/// without `/` also names every set whose key ends in `/<id>`. GUI ids are canonical and match exactly (final
/// review I2). Also returns each id that names no set, once, for one SET-EDIT-STALE each at step 6a. Computed
/// before the packing prediction (step 6), which reads it (Note AZ).
pub(crate) fn explicit_shaders(
    req: &BatchRequest,
    sets: &[TextureSet],
) -> (BTreeMap<String, Shader>, Vec<String>) {
    match_shaders(
        &req.output_root,
        sets.iter().map(|s| &s.key),
        &req.set_shaders,
        &req.overrides,
    )
}

/// The planner and the project's JSON writers must resolve short ids and repeated picks alike.
pub fn match_shaders<'a>(
    root: &Path,
    keys: impl ExactSizeIterator<Item = &'a String> + Clone,
    saved: &BTreeMap<String, Shader>,
    overrides: &[SetOverride],
) -> (BTreeMap<String, Shader>, Vec<String>) {
    let gui = saved.iter().map(|(k, s)| (k, *s, false));
    let cli = overrides.iter().filter_map(|o| match &o.scope {
        Scope::Set(id) => Some((
            id,
            serde_json::from_value::<Shader>(o.value.clone()).ok()?,
            true,
        )),
        _ => None,
    });
    let choices: Vec<_> = gui.chain(cli).collect();
    let mut out = BTreeMap::new();
    let mut stale = vec![];
    if choices.is_empty() {
        return (out, stale);
    }
    // Folded set id → its sets, so a choice finds its sets without testing every set. A short slice (one renamed set,
    // a fast re-plan's one set) is cheaper to test directly than to index.
    let by_id = (keys.len() >= SHADER_INDEX_FROM).then(|| {
        visit!(ShaderBuilds, 1);
        let mut by_id: HashMap<String, Vec<&String>> = HashMap::new();
        for key in keys.clone() {
            visit!(ExplicitShaders, 1);
            let id = crate::sets::fold_id(&crate::sets::set_id(root, key));
            by_id.entry(id).or_default().push(key);
        }
        by_id
    });
    for (id, shader, tail_match) in choices {
        visit!(ExplicitShaders, 1);
        let mut hit = false;
        let folded = crate::sets::fold_id(id);
        if let Some(by_id) = &by_id {
            for &key in by_id.get(&folded).into_iter().flatten() {
                out.insert(key.clone(), shader);
                hit = true;
            }
        } else {
            for key in keys.clone() {
                visit!(ExplicitShaders, 1);
                let own = crate::sets::fold_id(&crate::sets::set_id(root, key));
                if own == folded {
                    out.insert(key.clone(), shader);
                    hit = true;
                }
            }
        }
        if tail_match && !id.contains('/') {
            let tail = format!("/{}", crate::sets::fold_id(id));
            visit!(ExplicitShaders, keys.len());
            for key in keys.clone().filter(|k| k.ends_with(&tail)) {
                out.insert(key.clone(), shader);
                hit = true;
            }
        }
        if !hit && !stale.contains(id) {
            stale.push(id.clone());
        }
    }
    (out, stale)
}

/// [`explicit_shaders`] for the sets before set edits (Note HG2): a shader stored under a Rename's new id also names
/// the set it renames, unless that id is taken, which makes the Rename stale. `prepare` and a fast re-plan's rerun of
/// the joins both ask this, so they agree.
// shortcut: a Rename's target is checked against the pre-edit sets, not the sets as the earlier edits leave them, so
// renames in an order that frees and then takes a name (`a` -> `c`, then `b` -> `a`) lend the shader to the wrong set
// and leave its `_wet` typing undecided. Only a hand-edited project reaches this; walk the edits in order if the GUI
// ever writes such a sequence.
pub(crate) fn pre_edit_shaders(
    req: &BatchRequest,
    sets: &[TextureSet],
) -> BTreeMap<String, Shader> {
    let (mut out, _) = explicit_shaders(req, sets);
    let root = &req.output_root;
    let renames: Vec<_> = req
        .set_edits
        .iter()
        .filter_map(|edit| match edit {
            crate::sets::SetEdit::Rename { from, to } => Some((
                crate::sets::set_key(root, from),
                crate::sets::set_key(root, to),
            )),
            _ => None,
        })
        .collect();
    if renames.is_empty() {
        return out;
    }
    for s in sets {
        let mut after = &s.key;
        for (from, to) in &renames {
            if after == from && !sets.iter().any(|t| &t.key == to) {
                after = to;
            }
        }
        if after != &s.key {
            let renamed = TextureSet {
                key: after.clone(),
                members: vec![],
                suffixes: BTreeSet::new(),
                shared_skin: false,
                shares: vec![],
            };
            let (found, _) = explicit_shaders(req, std::slice::from_ref(&renamed));
            if let Some(&shader) = found.get(&renamed.key) {
                out.insert(s.key.clone(), shader);
            }
        }
    }
    out
}

/// Note FQ1: a packed file or a cube that a late guard refuses lists what it reads for the end of the plan, as every
/// refused recipe does, and its recipe no longer says it runs.
fn refuse_sources(
    j: &ResolvedJob,
    why: &str,
    packed: &mut pack::plan::PackPlan,
    faces: &mut Vec<(String, PathBuf)>,
) {
    if let Some(p) = &j.pack {
        pack::plan::fail_report(&mut packed.reports, &j.set_key, &j.output, why.to_string());
        packed.failed_recipes.push(FailedRecipe {
            set_key: j.set_key.clone(),
            kind: p.kind,
            sources: p.sources.iter().map(|s| s.path.clone()).collect(),
            unnamed: None,
        });
    }
    if let Some(cube) = &j.cube {
        let others = cube.sources.iter().filter(|s| s.path != j.input);
        faces.extend(others.map(|s| (j.set_key.clone(), s.path.clone())));
    }
}

/// The first kept-DDS record (`InDdsSkipped`) of each path of a plan, keyed by path.
struct KeptDds<'a>(HashMap<&'a Path, &'a SkippedFile>);

impl<'a> KeptDds<'a> {
    fn new(skipped: &'a [SkippedFile]) -> Self {
        visit!(KeptBuilds, 1);
        let mut first = HashMap::new();
        for s in skipped
            .iter()
            .filter(|s| s.code == Some(Code::InDdsSkipped))
        {
            visit!(SkippedPaths, 1);
            first.entry(s.path.as_path()).or_insert(s);
        }
        KeptDds(first)
    }

    fn get(&self, path: &Path) -> Option<&'a SkippedFile> {
        visit!(SkippedPaths, 1);
        self.0.get(path).copied()
    }
}

/// The members the shader map check sees (spec §5): each non-raw member with its ordinary job (or as a kept DDS
/// input with the sub-type its suffix suggests, not the set's own earlier output), then each packed output of the
/// set. Packing already reports unused raw maps. Exceptions are ordinary members (`helper.role = "none"`)
/// and a CS fuzz map a rule converts to `pbr_fuzz` (TF2). A member's suffix and a kept DDS's sub-type are read
/// against the set it was typed with (`member_set`, Fuzz-1a's `f` from `f_sets`).
#[allow(
    clippy::too_many_arguments,
    reason = "the shader map check's inputs for one set, each a separate borrow from the planner's locals and registry (the resolve context, the set, the f-set ids, files, job index, skipped files, alias table, kept map records); the caller reads the maps and the plan keeps the DDS classifications"
)]
fn map_members(
    ctx: &ResolveCtx,
    set: &TextureSet,
    f_sets: &BTreeSet<String>,
    files: &[InputFile],
    jobs: &crate::shader::JobIndex,
    kept_dds: &KeptDds,
    aliases: &BTreeMap<String, String>,
    kept_paths: &mut BTreeMap<PathBuf, KeptInput>,
) -> Vec<crate::shader::MemberMap> {
    let target = ctx.target;
    let name = |p: &Path| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    let suffix = |f: &InputFile| {
        let stem = f.rel.file_stem().unwrap_or_default().to_string_lossy();
        member_split(&stem, &member_set(set, f, f_sets), aliases).suffix
    };
    let mut out = vec![];
    for &i in &set.members {
        let f = &files[i];
        let raw = pack::plan::raw_role(f).filter(|_| {
            crate::policy::helper_requested(ctx, f).role
                != Some(crate::helper::HelperRole::NotHelper)
        });
        if raw.is_some() && !(raw == Some(RawMap::Fuzz) && target == Target::Cs) {
            continue;
        }
        // A refused output can have this file as its first source, also in another set, and is not its own job.
        let own = |j: &&ResolvedJob| j.pack.is_none() && pack::plan::refused_name(j).is_none();
        if let Some(j) = jobs.by_input(&f.path).find(own) {
            if raw.is_some()
                && !(j.profile.subtype == Subtype::PbrFuzz
                    && matches!(j.status, JobStatus::Ready)
                    && matches!(j.provenance.get("subtype"), Some(Provenance::Rule(_))))
            {
                continue;
            }
            // Note DR: a skin `_f` packing input has no file-name role, so its job status leaves it out.
            if matches!(j.status, JobStatus::PackingInput { .. }) {
                continue;
            }
            out.push(crate::shader::MemberMap {
                name: name(&j.output),
                suffix: suffix(f),
                subtype: Some(j.profile.subtype),
            });
        } else if let Some(s) = kept_dds.get(&f.path) {
            // Audit 08b-2: an in-place run's own earlier output is not a member map; any other kept DDS fills the
            // slot its suffix suggests (`_n.dds` fills `_n`).
            if jobs
                .in_set(&set.key)
                .any(|j| crate::dds::same_file(&f.path, &j.output))
            {
                continue;
            }
            let sfx = suffix(f);
            let subtype = crate::suggest::suggest(&SuggestContext {
                target,
                suffix: sfx.as_deref(),
                game_path: &f.game_path,
                set_suffixes: &member_set(set, f, f_sets).suffixes,
                alpha: AlphaContent::None,
                is_float: false,
                advanced_skin: false,
                // Note GY4: a kept DDS is never planned, so it never waits; its name still fills a slot.
                may_wait: false,
            })
            .first()
            .map(|s| s.subtype);
            let map = crate::shader::MemberMap {
                name: name(&s.output),
                suffix: sfx,
                subtype,
            };
            if let Some(kept) = kept_paths.get_mut(&f.path) {
                kept.map = Some(map.clone());
            }
            out.push(map);
        }
    }
    out.extend(jobs.in_set(&set.key).filter(|j| j.pack.is_some()).map(|j| {
        crate::shader::MemberMap {
            name: name(&j.output),
            suffix: None,
            subtype: Some(j.profile.subtype),
        }
    }));
    out
}

/// The text of a caught panic's payload (`panic!` with a literal or a formatted message), or `panic`.
fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panic".into())
}

/// The text line for a key of `Plan::unmatched_keys`.
pub fn unmatched_key_line(key: &str) -> String {
    let code = Code::CfgFileUnmatched.as_str();
    format!("info {code} {}", unmatched_key(key))
}

/// The `CFG-FILE-UNMATCHED` message.
fn unmatched_key(key: &str) -> String {
    format!("[files] entry '{key}' matches no file")
}

#[cfg(feature = "test-hooks")]
static KEY_PATH_FORMS: AtomicU64 = AtomicU64::new(0);

/// Test hook (`test-hooks` feature only): how many paths the unmatched `[files]` key check has turned into match
/// forms in this process.
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub fn key_path_forms() -> u64 {
    KEY_PATH_FORMS.load(Ordering::Relaxed)
}

/// How often a command says that it still works: `every`. A test build takes the milliseconds in `SDC_TEST_PROGRESS_MS`
/// instead (`test-hooks` feature only), so the lines of a short run can be read.
pub fn progress_every(every: std::time::Duration) -> std::time::Duration {
    #[cfg(feature = "test-hooks")]
    if let Some(ms) = std::env::var("SDC_TEST_PROGRESS_MS")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        return std::time::Duration::from_millis(ms);
    }
    every
}

/// How many of those lines this process has written.
#[cfg(feature = "test-hooks")]
static PROGRESS_LINES: AtomicU64 = AtomicU64::new(0);

/// Call it after each line of [`progress_every`]'s; it does something in a test build only.
pub fn progress_written() {
    #[cfg(feature = "test-hooks")]
    PROGRESS_LINES.fetch_add(1, Ordering::SeqCst);
}

/// Call it after a change of what the lines say, with no lock held that writing one takes. With `SDC_TEST_PROGRESS_MS` 0 it
/// returns once a line says the change, however the threads are scheduled; else it does nothing (`test-hooks` feature
/// only): at another interval the lines can take longer than the wait below.
pub fn progress_point() {
    #[cfg(feature = "test-hooks")]
    if std::env::var_os("SDC_TEST_PROGRESS_MS").is_some_and(|ms| ms == "0") {
        // The next line can be one that was put together before the change.
        let said = PROGRESS_LINES.load(Ordering::SeqCst) + 2;
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while PROGRESS_LINES.load(Ordering::SeqCst) < said {
            assert!(
                std::time::Instant::now() < limit,
                "test hook: no progress line in 30 s"
            );
            std::thread::yield_now();
        }
    }
}

/// Test hook (`test-hooks` feature only): when `SDC_TEST_CANCEL_ON` names an input's file name, planning cancels
/// the batch just before that file's Load, as a Ctrl-C would, so the CLI's cancelled-plan path can be tested
/// without a console.
#[cfg(feature = "test-hooks")]
fn cancel_on_load_for_test(path: &Path, cancel: &CancelToken) {
    if std::env::var_os("SDC_TEST_CANCEL_ON")
        .is_some_and(|v| path.file_name() == Some(v.as_os_str()))
    {
        cancel.cancel();
    }
}

/// Test hook (`test-hooks` feature only, final review I1): when `SDC_TEST_PANIC_ON_PLAN` is `<file name>` or
/// `<file name>@<stage>` (`load`, the default, `analyse` or `resolve`), planning panics as that input enters that
/// stage, to prove per-file panic isolation while planning.
#[cfg(feature = "test-hooks")]
fn panic_while_planning_for_test(path: &Path, stage: Stage) {
    let Some(v) = std::env::var_os("SDC_TEST_PANIC_ON_PLAN") else {
        return;
    };
    let v = v.to_string_lossy();
    let (name, at) = v.split_once('@').unwrap_or((&v, "load"));
    let at = match at {
        "analyse" => Stage::Analyse,
        "resolve" => Stage::Resolve,
        _ => Stage::Load,
    };
    if stage == at
        && path
            .file_name()
            .is_some_and(|n| n.to_string_lossy() == name)
    {
        panic!("test hook: SDC_TEST_PANIC_ON_PLAN");
    }
}

/// DECISIONS N2: a `[files]` sub-type must be a known one (`check_up_front`).
fn check_file_subtype(o: &SetOverride) -> Result<(), EngineError> {
    match &o.scope {
        Scope::Path(key) if o.field == "subtype" => {
            serde_json::from_value::<Subtype>(o.value.clone())
                .map(|_| ())
                .map_err(|_| {
                    EngineError::Config(format!(
                        "[files.\"{key}\"] subtype: unknown type {}",
                        o.value
                    ))
                })
        }
        _ => Ok(()),
    }
}

/// The first `[files]` entry of each distinct (field, value) that goes into a profile: a repeat gives the same answer,
/// and its key is only in the error.
fn distinct_file_values<'a>(
    ovs: impl IntoIterator<Item = &'a SetOverride>,
) -> Vec<&'a SetOverride> {
    let mut seen = HashSet::new();
    ovs.into_iter()
        .filter(|o| {
            // Only a `[files]` entry is checked, so no other may stand for its value.
            matches!(o.scope, Scope::Path(_))
                && o.field != "subtype"
                && !crate::overrides::is_selector(&o.field)
                && seen.insert((o.field.as_str(), &o.value))
        })
        .collect()
}

/// DECISIONS N2: any other `[files]` value must build `st`'s profile over `doc` ([`chain_doc`]) (`check_up_front`).
fn check_file_value(
    doc: &serde_json::Value,
    target: Target,
    st: Subtype,
    o: &SetOverride,
) -> Result<(), EngineError> {
    let Scope::Path(key) = &o.scope else {
        return Ok(());
    };
    #[cfg(feature = "test-hooks")]
    FILE_VALUES.with(|n| n.set(n.get() + 1));
    let mut d = doc.clone();
    merge_json(&mut d, &to_patch(&o.field, &o.value));
    finish_profile(d, target, st)
        .map(|_| ())
        .map_err(|e| EngineError::Config(format!("[files.\"{key}\"] {}={}: {e}", o.field, o.value)))
}

/// `check_up_front`'s `[files]` checks on `ovs` only, against `p`'s preset chain and configs: a skeleton patch holds
/// the entries it changes to them, so an entry the full plan would refuse never plans as a partial.
pub(crate) fn check_file_overrides(p: &Prepared, ovs: &[&SetOverride]) -> Result<(), EngineError> {
    for o in ovs {
        check_file_subtype(o)?;
    }
    let values = distinct_file_values(ovs.iter().copied());
    if values.is_empty() {
        return Ok(());
    }
    let chain = p.registry.chain(&p.preset_id).map_err(preset_err)?;
    let configs: Vec<&ConfigFile> = p
        .user_config
        .as_deref()
        .into_iter()
        .chain(p.project_config.iter())
        .collect();
    for st in Subtype::ALL {
        let doc = chain_doc(&chain, &configs, st);
        for o in &values {
            check_file_value(&doc, p.target, st, o)?;
        }
    }
    Ok(())
}

/// [`chosen_preset`] of `req` and its configs.
fn chosen_of(req: &BatchRequest, sources: &[Option<ConfigSource>; 2]) -> Option<String> {
    let [user, project] = sources.each_ref().map(|s| s.as_ref().map(|s| &s.config));
    chosen_preset(req.preset.as_deref(), project, user)
}

/// The entry for the chosen preset `id`, which isn't loaded, where it is chosen.
fn missing_preset(
    req: &BatchRequest,
    registry: &PresetRegistry,
    sources: &[Option<ConfigSource>; 2],
    id: &str,
) -> Option<Skipped> {
    let project = sources[1].as_ref().map(|s| &s.config);
    let (origin, file) = if req.preset.is_some() {
        (Origin::Project, "--preset".to_string())
    } else if project.is_some_and(|c| c.preset.is_some()) {
        let given = req.project_config.as_deref();
        let given = given.filter(|_| req.project_config_inline.is_none());
        let name = given.and_then(Path::file_name);
        let name = name.map(|n| n.to_string_lossy().into_owned());
        (Origin::Project, name.unwrap_or_else(|| "sdc.toml".into()))
    } else {
        let path = req.user_config.as_deref()?;
        (Origin::User, path.display().to_string())
    };
    let why = match registry.refused_as(id) {
        Some(r) => format!("{} was skipped: {}", r.file.display(), r.reason),
        None => "the preset is not installed".to_string(),
    };
    Some(preset_not_loaded(origin, file, id, &why))
}

/// [`PresetRegistry::clean_failing`] for the chains that [`check_up_front`] checks, and what there is of a chosen preset
/// without its base.
fn clean_presets(
    req: &BatchRequest,
    registry: &mut PresetRegistry,
    sources: &[Option<ConfigSource>; 2],
) -> Result<bool, PresetError> {
    let Ok((target, _, preset_id)) = resolve_batch(req, registry, sources) else {
        return Ok(false);
    };
    let ids = |id: &str, chain: Result<Vec<&PresetFile>, PresetError>| match chain {
        Ok(chain) => chain.iter().map(|p| p.id.clone()).collect(),
        Err(_) => {
            let there = registry.reach(id).0.into_iter().rev();
            there.map(str::to_string).collect::<Vec<_>>()
        }
    };
    let chosen = chosen_of(req, sources).filter(|id| *id != preset_id);
    let chosen = chosen.iter().chain([&preset_id]);
    let aliases = registry.alias_presets().into_iter();
    let chains: Vec<Vec<String>> = chosen
        .map(|id| ids(id, registry.chain(id)))
        .chain(aliases.map(|id| ids(id, registry.alias_chain(id, target))))
        .collect();
    let configs: Vec<_> = sources.iter().flatten().map(|s| &s.config).collect();
    registry.clean_failing(&chains, |c| check_chain(c, &configs, target).is_ok())
}

/// The batch target, where it came from, and the preset. An explicitly chosen preset may state the target; otherwise the
/// target picks the default preset, which also stands in for a chosen one that isn't loaded or has no whole chain: the
/// caller says so, once it knows what else is wrong.
fn resolve_batch(
    req: &BatchRequest,
    registry: &PresetRegistry,
    sources: &[Option<ConfigSource>; 2],
) -> Result<(Target, Provenance, String), EngineError> {
    let [user, project] = sources.each_ref().map(|s| s.as_ref().map(|s| &s.config));
    let chosen = usable_preset(registry, req.preset.as_deref(), project, user);
    let chosen_chain = match &chosen {
        Some(id) => registry.chain(id).map_err(preset_err)?,
        None => vec![],
    };
    let (target, target_src) = resolve_target(req, project, user, &chosen_chain);
    let preset_id = chosen.unwrap_or_else(|| default_preset_for(target).to_string());
    Ok((target, target_src, preset_id))
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static UP_FRONT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static FILE_VALUES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Tests: how many profiles this thread built to check `[files]` values up front.
#[cfg(feature = "test-hooks")]
pub fn file_value_checks() -> usize {
    FILE_VALUES.with(std::cell::Cell::get)
}

/// Tests: how many times this thread ran the up-front checks of a whole request.
#[cfg(feature = "test-hooks")]
pub fn up_front_checks() -> usize {
    UP_FRONT.with(std::cell::Cell::get)
}

/// [`resolve_batch`], once [`check_up_front`] accepts it with the configs in `sources`.
fn check_sources(
    req: &BatchRequest,
    registry: &PresetRegistry,
    sources: &[Option<ConfigSource>; 2],
) -> Result<(Target, Provenance, String), EngineError> {
    #[cfg(feature = "test-hooks")]
    UP_FRONT.with(|n| n.set(n.get() + 1));
    let (target, target_src, preset_id) = resolve_batch(req, registry, sources)?;
    let chain = registry.chain(&preset_id).map_err(preset_err)?;
    let configs: Vec<_> = sources.iter().flatten().map(|s| &s.config).collect();
    check_up_front(req, registry, target, &chain, &configs)?;
    Ok((target, target_src, preset_id))
}

/// Spec §8: a preset, config, rule or `--set` with an unknown field, a value its field can't hold or a glob that does not
/// compile, or a setting unavailable for the whole batch, is an error (exit 2) before any work. Profiles are built for
/// every sub-type from the batch preset chain and the configs, then with each rule's and each `--set` override's patch;
/// every suffix alias preset's chain (spec §3.7) must build too. Ranges are not checked here: a value outside its range,
/// such as `alpha.threshold=0`, fails only the files it reaches (`CFG-INVALID`, exit 1).
fn check_up_front(
    req: &BatchRequest,
    registry: &PresetRegistry,
    target: Target,
    chain: &[&PresetFile],
    configs: &[&ConfigFile],
) -> Result<(), EngineError> {
    let usage = EngineError::Usage;
    for o in req.overrides.iter().filter(|o| o.field == "subtype") {
        serde_json::from_value::<Subtype>(o.value.clone())
            .map_err(|_| usage(format!("--set subtype: unknown type {}", o.value)))?;
    }
    // DECISIONS N2: the project config's `[files]` entries are held to the same checks, as config errors.
    let mut file_overrides = vec![];
    for c in configs {
        file_overrides.extend(c.file_entries().map_err(config_err)?.0);
    }
    for o in &file_overrides {
        check_file_subtype(o)?;
    }
    let mut alias_chains = vec![];
    for pid in registry.alias_presets() {
        let c = registry.alias_chain(pid, target);
        let c = c.map_err(|e| config_err(registry.name_refused(e)))?;
        alias_chains.push((pid, c));
    }
    // Audit #7 (Note BC): a glob that does not compile would match nothing, silently.
    for o in &req.overrides {
        if let Scope::File(g) = &o.scope {
            crate::policy::compile_glob(g)
                .map_err(|e| usage(format!("--set file:{g}.{}: {e}", o.field)))?;
        }
    }
    // Audit EC-6 (Note BJ): the rule and profile checks are `presets validate`'s, for the batch chain with the
    // configs and for every suffix alias preset's chain.
    check_chain(chain, configs, target).map_err(config_err)?;
    for (pid, c) in &alias_chains {
        check_chain(c, configs, target)
            .map_err(|e| EngineError::Config(format!("suffix alias preset '{pid}': {e}")))?;
    }
    let file_values = distinct_file_values(&file_overrides);
    for st in Subtype::ALL {
        let doc = chain_doc(chain, configs, st);
        for o in req.overrides.iter().filter(|o| {
            o.field != "subtype"
                && !crate::overrides::is_selector(&o.field)
                && !matches!(o.scope, Scope::Set(_))
        }) {
            let mut d = doc.clone();
            merge_json(&mut d, &to_patch(&o.field, &o.value));
            finish_profile(d, target, st)
                .map_err(|e| usage(format!("--set {}={}: {e}", o.field, o.value)))?;
        }
        for o in &file_values {
            check_file_value(&doc, target, st, o)?;
        }
    }
    // Spec §8: an unsupported setting for the whole batch exits 2 before work starts.
    for o in req.overrides.iter().filter(|o| o.scope == Scope::All) {
        let bad = match o.field.as_str() {
            "format" => {
                target != Target::Cs
                    && serde_json::from_value::<Format>(o.value.clone()).is_ok_and(Format::is_hdr)
            }
            "color.tag" => o.value == "srgb" && target != Target::Cs,
            "subtype" => serde_json::from_value::<Subtype>(o.value.clone())
                .is_ok_and(|st| !matches!(availability(target, st), Availability::Available)),
            _ => false,
        };
        if bad {
            return Err(usage(format!(
                "--set {}={} is unavailable for the whole batch under {target:?} (CFG-UNAVAILABLE / TAG-SRGB-VANILLA)",
                o.field, o.value
            )));
        }
    }
    Ok(())
}

/// The OS error create_dir_all would give for a file in the way, without trying a write.
fn folder_conflict(folder: &Path) -> Option<std::io::Error> {
    let _file = crate::inventory::file_on_the_way(folder)?;
    #[cfg(windows)]
    let code = windows_sys::Win32::Foundation::ERROR_ALREADY_EXISTS as i32;
    #[cfg(not(windows))]
    let code = if _file == folder { 17 } else { 20 }; // EEXIST at the leaf, ENOTDIR above it.
    Some(std::io::Error::from_raw_os_error(code))
}

/// Only path conflicts. A dry run neither opens the destination nor tests write access.
pub(crate) fn write_conflict(req: &BatchRequest, output: &Path) -> Option<String> {
    match std::fs::symlink_metadata(output) {
        Ok(m) if m.is_dir() && req.on_existing != OnExisting::Skip => {
            Some(format!("{} is a folder", output.display()))
        }
        Err(_) => {
            let error = folder_conflict(output.parent()?)?;
            Some(format!("{}: {error}", output.display()))
        }
        _ => None,
    }
}

fn done_event(s: &BatchSummary, dry_run: bool) -> EventKind {
    EventKind::BatchDone {
        dry_run,
        ready: dry_run.then_some(s.ready),
        converted: s.converted,
        copied: s.copied,
        up_to_date: s.up_to_date,
        checked: s.checked,
        checked_failed: s.checked_failed,
        skipped: s.skipped,
        skipped_intentional: s.skipped_intentional,
        failed: s.failed,
        validation_failed: s.validation_failed,
        cancelled: s.cancelled.iter().map(|p| slash(p)).collect(),
        not_written: not_written_events(&s.not_written),
    }
}

/// The not-written list as `batch_done` carries it, in the order given.
pub(crate) fn not_written_events(list: &[NotWritten]) -> Vec<crate::events::NotWrittenEvent> {
    list.iter()
        .map(|nw| crate::events::NotWrittenEvent {
            path: slash(&nw.path),
            reason: nw.reason.to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{output_record, ENGINE_VERSION};

    /// The reference for `explicit_shaders`: each choice tested against each set by folded id, then by the
    /// command line's bare-name tail.
    fn scanning_explicit_shaders(
        req: &BatchRequest,
        sets: &[TextureSet],
    ) -> (BTreeMap<String, Shader>, Vec<String>) {
        let gui = req.set_shaders.iter().map(|(k, s)| (k, *s, false));
        let cli = req.overrides.iter().filter_map(|o| match &o.scope {
            Scope::Set(id) => Some((
                id,
                serde_json::from_value::<Shader>(o.value.clone()).ok()?,
                true,
            )),
            _ => None,
        });
        let mut out = BTreeMap::new();
        let mut stale = vec![];
        for (id, shader, tail_match) in gui.chain(cli) {
            let tail = format!("/{}", crate::sets::fold_id(id));
            let mut hit = false;
            for s in sets {
                if crate::sets::same_id(&crate::sets::set_id(&req.output_root, &s.key), id)
                    || (tail_match && !id.contains('/') && s.key.ends_with(&tail))
                {
                    out.insert(s.key.clone(), shader);
                    hit = true;
                }
            }
            if !hit && !stale.contains(id) {
                stale.push(id.clone());
            }
        }
        (out, stale)
    }

    fn shader_req(gui: &[(&str, Shader)], cli: &[&str]) -> BatchRequest {
        let mut req = BatchRequest::new(vec![], PathBuf::from("out"), Target::Cs);
        req.set_shaders = gui.iter().map(|(k, s)| (k.to_string(), *s)).collect();
        req.overrides = cli
            .iter()
            .map(|s| crate::overrides::parse_set(s).unwrap())
            .collect();
        req
    }

    /// E-H03 (Notes BF, S-shader-1/-2): GUI ids match a set's id exactly after the Unicode fold (and `\` for `/`); a
    /// command-line id without `/` also names every set whose key ends in `/<id>`; later choices win; an id naming no
    /// set is reported once.
    #[test]
    fn explicit_shaders_match_the_scan_for_gui_and_command_line_ids() {
        let probe = shader_req(&[], &[]);
        let key = |id: &str| crate::sets::set_key(&probe.output_root, id);
        // Ten sets: the index path (eight or more); `sets[..5]` takes the direct path.
        let sets: Vec<TextureSet> = [
            "moss/a",
            "rock/a",
            "rock/b",
            "ÄRMEL/x",
            "weird/aς",
            "rock/c",
            "rock/d",
            "rock/e",
            "zed/q",
            "zed/b",
        ]
        .iter()
        .map(|id| keyed_set(&key(id)))
        .collect();
        type Case<'a> = (&'a [(&'a str, Shader)], &'a [&'a str]);
        let cases: [Case; 8] = [
            (&[], &[]),
            (
                &[("rock/a", Shader::Landscape), ("rock/zz", Shader::Glow)],
                &[],
            ),
            (
                &[("ROCK\\B", Shader::Parallax), ("ärmel/X", Shader::Hair)],
                &[],
            ),
            (
                &[("rock/a", Shader::Landscape)],
                &[
                    "set:a.shader=eye",
                    "set:rock/b.shader=skin",
                    "set:nothere.shader=glow",
                    "set:nothere.shader=glow",
                ],
            ),
            // Final sigma: lower-cased as a whole string `AΣ` ends a word, so it is `ς`, not `σ`.
            (&[("Weird/AΣ", Shader::Envmap)], &[]),
            (
                &[("weird/aς", Shader::Skin), ("Weird/AΣ", Shader::Hair)],
                &[],
            ),
            // Two command-line choices for one set: the later wins, in either order.
            (&[], &["set:rock/b.shader=skin", "set:b.shader=eye"]),
            (&[], &["set:b.shader=eye", "set:rock/b.shader=skin"]),
        ];
        for (gui, cli) in cases {
            let req = shader_req(gui, cli);
            for slice in [&sets[..], &sets[..5]] {
                assert_eq!(
                    explicit_shaders(&req, slice),
                    scanning_explicit_shaders(&req, slice),
                    "{gui:?} {cli:?} over {} sets",
                    slice.len()
                );
            }
        }
        for slice in [&sets[..], &sets[..5]] {
            let one = |gui: &[(&str, Shader)], cli: &[&str]| {
                explicit_shaders(&shader_req(gui, cli), slice)
            };
            let (out, stale) = one(&[("Weird/AΣ", Shader::Envmap)], &[]);
            assert_eq!(out[&key("weird/aς")], Shader::Envmap);
            assert!(stale.is_empty());
            let (out, _) = one(&[("rock/a", Shader::Landscape)], &["set:a.shader=eye"]);
            assert_eq!(out[&key("rock/a")], Shader::Eye);
            assert_eq!(out[&key("moss/a")], Shader::Eye);
            let (out, _) = one(&[], &["set:rock/b.shader=skin", "set:b.shader=eye"]);
            assert_eq!(out[&key("rock/b")], Shader::Eye);
            let (out, _) = one(&[], &["set:b.shader=eye", "set:rock/b.shader=skin"]);
            assert_eq!(out[&key("rock/b")], Shader::Skin);
            // Stale ids: GUI ids in map order, then command-line ids in command-line order, each once.
            let (_, stale) = one(
                &[("zz/none", Shader::Glow), ("aa/none", Shader::Glow)],
                &[
                    "set:zzz.shader=glow",
                    "set:bbb.shader=glow",
                    "set:zzz.shader=eye",
                    "set:bbb.shader=eye",
                ],
            );
            assert_eq!(stale, ["aa/none", "zz/none", "zzz", "bbb"]);
        }
    }
    /// E-H03 (Note HG2): a shader stored under a Rename's new id names the set it renames. The renamed sets are asked
    /// one at a time, so no folded-id index is built for them: one index serves the whole call.
    #[test]
    fn renamed_sets_borrow_their_shader_without_an_index_each() {
        let probe = shader_req(&[], &[]);
        let key = |id: &str| crate::sets::set_key(&probe.output_root, id);
        let n = 40;
        let sets: Vec<TextureSet> = (0..n)
            .map(|i| keyed_set(&key(&format!("g/s{i:02}"))))
            .collect();
        let new_ids: Vec<String> = (0..20).map(|i| format!("g/r{i:02}")).collect();
        let gui: Vec<(&str, Shader)> = new_ids.iter().map(|k| (k.as_str(), Shader::Glow)).collect();
        let mut req = shader_req(&gui, &[]);
        req.set_edits = (0..20)
            .map(|i| crate::sets::SetEdit::Rename {
                from: format!("g/s{i:02}"),
                to: format!("g/r{i:02}"),
            })
            .collect();
        crate::visits::reset();
        let out = pre_edit_shaders(&req, &sets);
        for i in 0..20 {
            assert_eq!(out[&key(&format!("g/s{i:02}"))], Shader::Glow, "{i}");
        }
        assert!((20..n).all(|i| !out.contains_key(&key(&format!("g/s{i:02}")))));
        let builds = crate::visits::get(crate::visits::Row::ShaderBuilds);
        assert_eq!(builds, 1, "one folded-id index for {n} sets and 20 renames");
    }

    #[test]
    fn a_large_batch_resolves_gui_shader_choices_without_visiting_every_pair() {
        let n = 10_000;
        let probe = shader_req(&[], &[]);
        let sets: Vec<TextureSet> = (0..n)
            .map(|i| {
                keyed_set(&crate::sets::set_key(
                    &probe.output_root,
                    &format!("g/s{i:05}"),
                ))
            })
            .collect();
        let choices: Vec<(String, Shader)> = (0..100)
            .map(|i| (format!("g/s{:05}", i * 90), Shader::Landscape))
            .collect();
        let gui: Vec<(&str, Shader)> = choices.iter().map(|(k, s)| (k.as_str(), *s)).collect();
        let req = shader_req(&gui, &[]);
        crate::visits::reset();
        let (out, stale) = explicit_shaders(&req, &sets);
        assert_eq!((out.len(), stale.len()), (100, 0));
        let seen = crate::visits::get(crate::visits::Row::ExplicitShaders);
        assert_eq!(
            seen,
            n as u64 + 100,
            "{seen} visits for {n} sets and 100 choices"
        );
        assert_eq!(crate::visits::get(crate::visits::Row::ShaderBuilds), 1);
        assert!(
            seen <= 2 * n as u64,
            "{seen} visits for {n} sets and 100 choices"
        );
    }

    fn kept_dds_file(set: &str) -> InputFile {
        InputFile {
            path: format!("in/{set}_n.dds").into(),
            rel: format!("{set}_n.dds").into(),
            game_path: format!("textures/{set}_n.dds"),
            output: format!("out/{set}_n.dds").into(),
            kind: InputKind::Dds,
            real_rel: None,
        }
    }

    fn kept_record(f: &InputFile, output: &str) -> SkippedFile {
        SkippedFile {
            path: f.path.clone(),
            output: output.into(),
            set: None,
            code: Some(Code::InDdsSkipped),
            reason: String::new(),
        }
    }

    fn kept_dds_maps<R>(
        sets: &[TextureSet],
        files: &[InputFile],
        jobs: &[ResolvedJob],
        skipped: &[SkippedFile],
        mut check: impl FnMut(&TextureSet, Vec<crate::shader::MemberMap>) -> R,
    ) -> Vec<R> {
        let registry = PresetRegistry::builtin().unwrap();
        let allow = BTreeSet::new();
        let ctx = ResolveCtx {
            target: Target::Cs,
            registry: &registry,
            preset: "cs-quality",
            user_config: None,
            project_config: None,
            overrides: &[],
            accept: AcceptSuggestions::High,
            allow: &allow,
            files: &crate::overrides::NO_FILE_SCOPES,
            shaders: &NO_SHADERS,
            mesh_alpha: &NO_MESH_ALPHA,
            edge_evidence: &NO_EDGE_EVIDENCE,
            export: std::path::Path::new(""),
        };
        let index = crate::shader::JobIndex::new(jobs);
        let kept = KeptDds::new(skipped);
        sets.iter()
            .map(|s| {
                let maps = map_members(
                    &ctx,
                    s,
                    &BTreeSet::new(),
                    files,
                    &index,
                    &kept,
                    &BTreeMap::new(),
                    &mut BTreeMap::new(),
                );
                check(s, maps)
            })
            .collect()
    }

    fn dds_set(set: &str, member: usize) -> TextureSet {
        TextureSet {
            key: format!("textures/{set}"),
            members: vec![member],
            ..keyed_set("")
        }
    }

    /// E-H15: a kept DDS member fills the slot its suffix suggests, named by the first kept record of its path, unless
    /// the set's own job writes that file (an in-place run's earlier output).
    #[test]
    fn a_kept_dds_member_takes_the_first_record_and_skips_its_own_output() {
        let kept = kept_dds_file("a");
        let own = kept_dds_file("b");
        let files = vec![kept.clone(), own.clone()];
        let sets = vec![dds_set("a", 0), dds_set("b", 1)];
        let skipped = vec![
            kept_record(&kept, "out/first_n.dds"),
            kept_record(&kept, "out/second_n.dds"),
            kept_record(&own, "out/b_n.dds"),
        ];
        let registry = PresetRegistry::builtin().unwrap();
        let jobs = vec![ResolvedJob::ready_job(
            "in/b.png",
            own.path.clone(),
            "",
            "textures/b",
            registry.base_profile(Target::Cs, Subtype::Normal),
        )];
        let got = kept_dds_maps(&sets, &files, &jobs, &skipped, |s, maps| {
            let v: Vec<_> = maps
                .into_iter()
                .map(|m| (m.name, m.suffix, m.subtype))
                .collect();
            (s.key.clone(), v)
        });
        assert_eq!(
            got,
            [
                (
                    "textures/a".to_string(),
                    vec![(
                        "first_n.dds".to_string(),
                        Some("n".to_string()),
                        Some(Subtype::Normal)
                    )]
                ),
                ("textures/b".to_string(), vec![]),
            ]
        );
    }

    #[test]
    fn a_large_batch_names_kept_dds_members_without_scanning_the_records() {
        let n = 5000;
        let files: Vec<InputFile> = (0..n).map(|i| kept_dds_file(&format!("s{i:05}"))).collect();
        let sets: Vec<TextureSet> = (0..n).map(|i| dds_set(&format!("s{i:05}"), i)).collect();
        let skipped: Vec<SkippedFile> = files
            .iter()
            .map(|f| kept_record(f, "out/x_n.dds"))
            .collect();
        crate::visits::reset();
        let named = kept_dds_maps(&sets, &files, &[], &skipped, |_, maps| maps.len());
        assert!(named.iter().all(|&c| c == 1));
        // One index of the records, then one lookup per member.
        assert_eq!(crate::visits::get(crate::visits::Row::KeptBuilds), 1);
        let seen = crate::visits::get(crate::visits::Row::SkippedPaths);
        assert_eq!(seen, 2 * n as u64, "{seen} record visits for {n} members");
    }

    fn keyed_set(key: &str) -> TextureSet {
        TextureSet {
            key: key.into(),
            members: vec![],
            suffixes: BTreeSet::new(),
            shared_skin: false,
            shares: vec![],
        }
    }

    /// E-H10: a candidate's set is found by key in the key-sorted planned sets, the first of equal keys, and a missing
    /// key finds none.
    #[test]
    fn a_set_is_found_by_key_in_the_sorted_sets() {
        let sets: Vec<TextureSet> = ["a", "b", "b", "d"].map(keyed_set).into();
        let at = |key: &str| set_by_key(&sets, key).map(|s| std::ptr::from_ref(s) as usize);
        let base = sets.as_ptr() as usize;
        let size = std::mem::size_of::<TextureSet>();
        assert_eq!(at("a"), Some(base));
        assert_eq!(at("b"), Some(base + size));
        assert_eq!(at("d"), Some(base + 3 * size));
        assert_eq!([at("0"), at("c"), at("e"), at("")], [None; 4]);
        assert!(set_by_key(&[], "a").is_none());
    }

    #[test]
    fn a_large_batch_finds_each_candidates_set_without_scanning_the_sets() {
        let n = 8000;
        let sets: Vec<TextureSet> = (0..n).map(|i| keyed_set(&format!("s{i:05}"))).collect();
        crate::visits::reset();
        for i in 0..n {
            assert!(set_by_key(&sets, &format!("s{i:05}")).is_some());
        }
        let seen = crate::visits::get(crate::visits::Row::SetLookup);
        assert!(
            (n as u64..=20 * n as u64).contains(&seen),
            "{seen} key comparisons for {n} lookups"
        );
    }

    #[test]
    fn empty_candidate_has_no_profile_input() {
        let recorder = profile::Recorder::new();
        let result = std::panic::catch_unwind(|| {
            profile_first_source(Some(&recorder), &[] as &[PathBuf], PathBuf::as_path)
        });
        assert!(
            matches!(result, Ok(None)),
            "profiling an empty candidate must leave it to the planner"
        );
        assert!(recorder.report("empty", vec![]).inputs.is_empty());
    }

    /// Note SJ: the manifest and its folder are made in the output root, also by a run with no job.
    #[test]
    fn the_output_root_is_asked_without_any_output() {
        let mut req = BatchRequest::new(vec![], PathBuf::from("out"), Target::Vanilla);
        req.folder_guard = Some(FolderGuard::new(|f| Err(f.display().to_string())));
        let e = req.guard_folders(std::iter::empty()).unwrap_err();
        assert!(e.to_string().contains("out"), "{e}");
    }

    /// DECISIONS DS7: admission counts a cube DDS as the 6w x h strip it loads as, in both header forms.
    #[test]
    fn cube_dds_input_dims_are_the_loaded_strip() {
        use crate::dds::{dds_bytes_cube, DdsDesc, ResolvedHeader};
        let d = tempfile::tempdir().unwrap();
        for header in [ResolvedHeader::Dx10, ResolvedHeader::Legacy] {
            let desc = DdsDesc {
                width: 8,
                height: 8,
                format: crate::config::Format::Rgba8,
                srgb: false,
                header,
            };
            let levels: Vec<Vec<u8>> = (0..6)
                .flat_map(|_| [8usize, 4, 2, 1].map(|s| vec![0u8; s * s * 4]))
                .collect();
            let p = d.path().join(format!("c{header:?}.dds"));
            std::fs::write(&p, dds_bytes_cube(&desc, &levels).unwrap()).unwrap();
            let (img, ..) = crate::load::load_image_meta(&p).unwrap();
            assert_eq!(input_dims(&p), Some((img.width, img.height)), "{header:?}");
            assert_eq!(input_dims(&p), Some((48, 8)));
        }
    }

    /// A pin (passes on the old code too): admission (DS8) counts three float cubes of the face size beside the
    /// source; rebuilt on a strip when the photo layout (and its panorama term) went in 3.0.
    #[test]
    fn a_strip_cube_is_admitted_for_three_float_cubes() {
        let d = tempfile::tempdir().unwrap();
        let mut j = png_job(d.path(), "sky_e.png", (384, 64), Subtype::Cubemap);
        let base = job_bytes(&j);
        j.cube = Some(crate::cube::CubeJob {
            layout: CubeLayout::Hstrip,
            sources: vec![crate::cube::CubeSource {
                path: j.input.clone(),
                stamp: None,
                face: None,
            }],
        });
        let face = u64::from(crate::cube::layout::face_size(
            &j.profile,
            CubeLayout::Hstrip,
            (384, 64),
        ));
        assert_eq!(face, 64);
        assert_eq!(job_bytes(&j), base + 6 * face * face * 16 * 3);
    }

    /// Note NU6: the GGX blur's source chain adds a third of a base cube to the three the cube already holds.
    #[test]
    fn a_blurred_cube_is_charged_its_source_chain() {
        let d = tempfile::tempdir().unwrap();
        let mut j = png_job(d.path(), "sky_b.png", (384, 64), Subtype::Cubemap);
        j.cube = Some(crate::cube::CubeJob {
            layout: CubeLayout::Hstrip,
            sources: vec![crate::cube::CubeSource {
                path: j.input.clone(),
                stamp: None,
                face: None,
            }],
        });
        let plain = job_bytes(&j);
        j.profile.cubemap.blur = Some(0.35);
        let face = u64::from(crate::cube::layout::face_size(
            &j.profile,
            CubeLayout::Hstrip,
            (384, 64),
        ));
        assert_eq!(job_bytes(&j), plain + 6 * (face * face * 16 / 3));
    }

    /// A cube job builds no tap tables (its faces use area resizing and a direction-space chain), so its estimate does
    /// not move with the Kaiser width.
    #[test]
    fn a_cube_job_is_not_charged_tap_tables() {
        let d = tempfile::tempdir().unwrap();
        let mut j = png_job(d.path(), "sky_t.png", (384, 64), Subtype::Cubemap);
        j.cube = Some(crate::cube::CubeJob {
            layout: CubeLayout::Hstrip,
            sources: vec![crate::cube::CubeSource {
                path: j.input.clone(),
                stamp: None,
                face: None,
            }],
        });
        j.profile.color = crate::config::ColorSpec {
            content: crate::config::ColorContent::Srgb,
            tag: crate::config::ColorTag::Srgb,
        };
        j.profile.mips.filter = MipFilter::Kaiser;
        j.profile.mips.kaiser_width = 3;
        let at3 = job_bytes(&j);
        j.profile.mips.kaiser_width = 6;
        assert_eq!(job_bytes(&j), at3);
        // Nor the Kaiser footprint charge (Note NQ3) or the ranked coverage fit: a cube builds its mips in direction
        // space, so its Kaiser job costs what its tent job does.
        let mut tent = j.clone();
        tent.profile.mips.filter = MipFilter::Tent;
        assert_eq!(job_bytes(&j), job_bytes(&tent));
        // Coverage preservation applies here, so only the cube gate keeps the rank term out.
        j.profile.alpha.policy = AlphaPolicy::Cutout;
        assert!(j.profile.coverage_enabled());
        j.profile.mips.coverage_rank = CoverageRank::Box;
        let box_rank = job_bytes(&j);
        j.profile.mips.coverage_rank = CoverageRank::Tent;
        assert_eq!(job_bytes(&j), box_rank);
    }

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

    #[test]
    fn budget_admits_an_oversized_file_alone_and_releases() {
        let b = Budget::new(10, 8);
        b.acquire(100);
        assert_eq!(*lock(&b.used), (100, 1));
        drop(Admitted(&b, 100));
        assert_eq!(*lock(&b.used), (0, 0));
        b.acquire(4);
        b.acquire(6);
        assert_eq!(*lock(&b.used), (10, 2));
    }

    /// Review Focus 4 (Task 7 review I2): a 16K `_n` (16-bit RGBA, the widest integer source) baking into a 4K
    /// roughness member is admitted for at least its peak. The `_n` decode (decoded image 8 + its `into_rgba32f`
    /// conversion 16 per texel) and the member's own conversion (with the 1.33 B/texel pyramid) never overlap.
    #[test]
    fn a_16k_normal_baking_into_a_4k_member_is_admitted_for_its_peak() {
        let (n, m) = (16384u64 * 16384, 4096u64 * 4096);
        let admitted = input_bytes(4096, 4096) + crate::bake::BakeJob::peak_bytes(16384, 16384, 8);
        let decode_peak = n * (8 + 16);
        let member_peak = input_bytes(4096, 4096) + n * 4 / 3 + 1;
        assert!(admitted >= decode_peak, "{admitted} < {decode_peak}");
        assert!(admitted >= member_peak, "{admitted} < {member_peak}");
        assert!(m * 64 <= input_bytes(4096, 4096));
    }

    /// Fix wave (final review I2): a re-encoded DDS is admitted for its size, read from its header, plus its file
    /// bytes; a non-DDS `.dds` and a hostile size do not panic.
    #[test]
    fn a_dds_input_is_admitted_for_its_header_size_plus_its_file() {
        use crate::dds::*;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.DDS");
        let desc = DdsDesc {
            width: 64,
            height: 32,
            format: crate::config::Format::Bc7,
            srgb: false,
            header: ResolvedHeader::Dx10,
        };
        let b = dds_bytes(&desc, &[vec![0; 64 * 32]]).unwrap();
        std::fs::write(&p, &b).unwrap();
        assert_eq!(estimated_bytes(&p), input_bytes(64, 32) + b.len() as u64);
        let mut huge = b.clone();
        huge[12..20].fill(0xff);
        std::fs::write(&p, &huge).unwrap();
        assert_eq!(
            estimated_bytes(&p),
            input_bytes(crate::load::MAX_DIM, crate::load::MAX_DIM) + b.len() as u64
        );
        std::fs::write(&p, b"not a dds").unwrap();
        assert_eq!(estimated_bytes(&p), 0);
    }

    /// Residual fix (re-review minor 1): a non-DDS input's size is read by the decoder its content picks, so a
    /// PNG named `.bmp` is admitted for its size, not 0.
    #[test]
    fn a_non_dds_input_is_admitted_for_its_size_by_content() {
        let d = tempfile::tempdir().unwrap();
        let png = d.path().join("a.png");
        image::GrayImage::new(64, 32).save(&png).unwrap();
        let lying = d.path().join("a.bmp");
        std::fs::rename(&png, &lying).unwrap();
        assert_eq!(estimated_bytes(&lying), input_bytes(64, 32));
    }

    /// A Cs job of `subtype` reading a `w`×`h` RGB PNG at `dir/name`.
    fn png_job(dir: &Path, name: &str, (w, h): (u32, u32), subtype: Subtype) -> ResolvedJob {
        let input = dir.join(name);
        image::RgbImage::new(w, h).save(&input).unwrap();
        ResolvedJob::ready_job(
            input,
            dir.join("out.dds"),
            "a",
            "x/a",
            PresetRegistry::builtin()
                .unwrap()
                .base_profile(Target::Cs, subtype),
        )
    }

    fn job_bytes(job: &ResolvedJob) -> u64 {
        super::job_bytes(job, 1)
    }

    /// Note BB: complex grass holds both half chains and the stacked chain at once, one float chain (16 B/texel ×
    /// 1.34) more than the generic model; about 1.33x the generic admission.
    #[test]
    fn complex_grass_is_admitted_for_its_chain_peak() {
        let d = tempfile::tempdir().unwrap();
        let mut j = png_job(d.path(), "g.png", (32, 64), Subtype::ComplexGrass);
        let grass = job_bytes(&j);
        j.profile.subtype = Subtype::Diffuse;
        let generic = job_bytes(&j);
        assert_eq!(grass, generic + 32 * 64 * 16 * 134 / 100);
        let ratio = grass as f64 / input_bytes(32, 64) as f64;
        assert!((1.3..=1.5).contains(&ratio), "{ratio}");
    }

    /// Note PS3: a complex `_m` holds two rolling levels of its r² means beside the chain, 24 B a texel of the written
    /// mip 1, when some level reads them: none with two levels and no bake, none for sRGB gloss. Packed roughness squares
    /// inside the colour chain and holds none, baked or not. The type without gloss under the same profile is the zero.
    #[test]
    fn a_complex_m_is_charged_its_alpha_chain() {
        use crate::config::{ColorContent, MipKeyword, MipLevels};
        let d = tempfile::tempdir().unwrap();
        let charge = |j: &ResolvedJob| {
            let mut plain = j.clone();
            plain.profile.subtype = Subtype::GenericData;
            job_bytes(j) - job_bytes(&plain)
        };
        let job = |st, levels, bakes: bool| {
            let mut j = png_job(d.path(), "m.png", (1024, 1024), st);
            j.profile.mips.levels = levels;
            j.bake = bakes.then(|| crate::bake::BakeJob {
                normal: d.path().join("missing_n.png"),
                normal_profile: j.profile.clone(),
                fill: None,
                shift: 0,
                stamp: None,
                fit: Some((8, 8)),
            });
            j
        };
        let full = MipLevels::Keyword(MipKeyword::Full);
        let m = Subtype::ComplexMaterial;
        for (st, levels, bakes, want) in [
            (m, full, false, 6_291_456),
            (m, full, true, 6_291_456),
            (m, MipLevels::Count(2), false, 0),
            (m, MipLevels::Count(2), true, 6_291_456),
            (m, MipLevels::Keyword(MipKeyword::None), false, 0),
            (Subtype::Rmaos, full, false, 0),
            (Subtype::Rmaos, full, true, 0),
        ] {
            let got = charge(&job(st, levels, bakes));
            assert_eq!(got, want, "{st:?} {levels:?} bake {bakes}");
        }
        // The bake's own estimate, the same on both sides above, is charged too: 23 B a texel of the 8x8 fit, the `_n`
        // being unreadable.
        assert_eq!(
            job_bytes(&job(m, full, true)) - job_bytes(&job(m, full, false)),
            1472
        );
        // The charge is on the written size, not the source's.
        let mut half = job(m, full, false);
        half.profile.resize = crate::config::ResizeMode::Half;
        half.profile.resize_floor = 1;
        assert_eq!(charge(&half), 1_572_864);
        let mut srgb = job(m, full, false);
        srgb.profile.color.content = ColorContent::Srgb;
        assert_eq!(charge(&srgb), 0);
    }

    /// Note PP: a packed hair normal is decoded into two float images (32 B a texel), at the larger of the two sizes when
    /// it is resized.
    #[test]
    fn a_packed_hair_normal_is_charged_its_two_vector_images() {
        let d = tempfile::tempdir().unwrap();
        let mut j = png_job(d.path(), "n.png", (256, 128), Subtype::GenericData);
        let extra = |j: &mut ResolvedJob| {
            j.profile.subtype = Subtype::GenericData;
            let generic = job_bytes(j);
            j.profile.subtype = Subtype::HairNormalFlow;
            job_bytes(j) - generic
        };
        assert_eq!(extra(&mut j), 32 * 256 * 128);
        j.profile.resize = crate::config::ResizeMode::Half;
        j.profile.resize_floor = 1;
        assert_eq!(extra(&mut j), 32 * 256 * 128);
        // 62x32 is written 64x32.
        let mut j = png_job(d.path(), "up.png", (62, 32), Subtype::GenericData);
        assert_eq!(extra(&mut j), 32 * 64 * 32);
    }

    #[test]
    fn job_bytes_counts_rdo_search_scratch() {
        let d = tempfile::tempdir().unwrap();
        let mut j = png_job(d.path(), "a.png", (16, 16), Subtype::Diffuse);
        j.profile.format = crate::config::Format::Bc7;
        j.profile.mips.filter = MipFilter::Box;
        j.profile.encoder.rdo = crate::config::RdoLevel::Off;
        let off = job_bytes(&j);
        assert_eq!(off, input_bytes(16, 16));
        j.profile.encoder.rdo = crate::config::RdoLevel::Balanced;
        assert!(crate::rdo::lambda(&j.profile).is_some());
        let scratch = job_bytes(&j) - off;
        // The hash heads, per-byte links for 16 BC7 blocks, and stamped dedupe entries.
        let minimum = (65_536 * size_of::<u32>()
            + 16 * 16 * size_of::<u32>()
            + 4096 * size_of::<(u64, u32)>()) as u64;
        assert!(
            scratch >= minimum,
            "RDO charged {scratch} scratch bytes, expected at least {minimum}"
        );
    }

    /// Note PC1: a BC6H file at Max is charged one refine scratch, 640 bytes a block, per band encoded at once.
    #[test]
    fn a_max_bc6h_job_counts_the_refine_scratch() {
        let d = tempfile::tempdir().unwrap();
        let mut j = png_job(d.path(), "a.png", (4096, 4096), Subtype::Diffuse);
        j.profile.format = Format::Bc6hUf16;
        j.profile.encoder.effort = Effort::Max;
        let scratch = |j: &ResolvedJob| super::job_bytes(j, 16) - super::job_bytes(j, 0);
        // Hand value: 1024 blocks a row x 640 bytes x 16 workers.
        assert_eq!(scratch(&j), 10_485_760);
        // Hand value: 2x8 pads to 1 block a row and has 2 rows of blocks, so 2 of the 16 workers hold a band.
        let mut small = png_job(d.path(), "b.png", (2, 8), Subtype::Diffuse);
        small.profile = j.profile.clone();
        assert_eq!(scratch(&small), 640 * 2);
        // Hand value: 64 wide is 16 blocks a row, 4096 high is 1024 rows, so 16 workers hold 16 bands: 640 x 16 x 16.
        // Both sizes are powers of two, so the profile does not resize them; swapping width and height gives 10,485,760.
        let mut tall = png_job(d.path(), "c.png", (64, 4096), Subtype::Diffuse);
        tall.profile = j.profile.clone();
        assert_eq!(scratch(&tall), 163_840);
        small.profile.encoder.effort = Effort::Default;
        assert_eq!(scratch(&small), 0);
        j.profile.format = Format::Bc7;
        assert_eq!(scratch(&j), 0);
        // Hand value: a cube is refined face by face, each 1024 wide here: 256 blocks a row x 640 bytes x 16 workers.
        let mut cube = png_job(d.path(), "cube.png", (6144, 1024), Subtype::Diffuse);
        cube.profile = small.profile.clone();
        cube.profile.encoder.effort = Effort::Max;
        cube.cube = Some(crate::cube::CubeJob {
            layout: CubeLayout::Hstrip,
            sources: vec![],
        });
        assert_eq!(scratch(&cube), 2_621_440);
    }

    /// Generic admission (kept from the Note BB layered tests): a job larger than the whole budget is admitted alone,
    /// and a second job waits while the first holds the budget.
    #[test]
    fn an_oversized_job_runs_alone_and_blocks_a_second() {
        let d = tempfile::tempdir().unwrap();
        let j = png_job(d.path(), "big.png", (64, 64), Subtype::Diffuse);
        let n = job_bytes(&j);
        let oversized = Budget::new(n / 2, 8);
        oversized.acquire(n);
        assert_eq!(*lock(&oversized.used), (n, 1));
        // Two jobs of `n` do not fit in `n + n / 2`: the second is admitted only after the first is released.
        let b = Budget::new(n + n / 2, 8);
        b.acquire(n);
        let admitted = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                b.acquire(n);
                admitted.store(true, Ordering::SeqCst);
            });
            std::thread::sleep(std::time::Duration::from_millis(100));
            assert!(
                !admitted.load(Ordering::SeqCst),
                "second job admitted beside the first"
            );
            b.release(n);
        });
        assert!(admitted.load(Ordering::SeqCst));
        assert_eq!(*lock(&b.used), (n, 1));
    }

    #[test]
    fn kept_coat_admits_its_lengths_and_self_bake_directions() {
        let d = tempfile::tempdir().unwrap();
        let mut j = png_job(d.path(), "coat.png", (8, 8), Subtype::CoatNormal);
        j.profile.format = Format::Rgba8;
        j.profile.alpha.policy = AlphaPolicy::Data;
        j.profile.mips.variance_bake = Some(false);
        let base = job_bytes(&j);
        j.profile.mips.normal_base = NormalBase::Keep;
        let lengths = 4 * 4 * 8;
        j.profile.mips.variance_bake = None;
        assert_eq!(job_bytes(&j), base + lengths + (8 * 8 + 4 * 4) * 16);
        j.profile.mips.variance_bake = Some(false);
        assert_eq!(job_bytes(&j), base + lengths);
    }

    /// Note DY: a filled job also holds its helper's decoded image.
    #[test]
    fn job_bytes_counts_helper() {
        let d = tempfile::tempdir().unwrap();
        let mut j = png_job(d.path(), "x.png", (32, 32), Subtype::Diffuse);
        let base = job_bytes(&j);
        let helper = d.path().join("x_opacity.png");
        image::GrayImage::new(16, 16).save(&helper).unwrap();
        j.fill = Some(crate::helper::FillJob {
            source: crate::pack::PackSource {
                read: None,
                path: helper.clone(),
                role: crate::config::RawMap::Opacity,
                stamp: None,
            },
            read: None,
            invert: false,
            assigned: false,
        });
        assert!(estimated_bytes(&helper) > 0);
        assert_eq!(job_bytes(&j), base + estimated_bytes(&helper));
    }

    /// Note FM30: a smaller target is enlarged to its helper's size, so the job is charged as that larger image; a
    /// pack's pass-2 estimate counts every source at the common size.
    #[test]
    fn an_enlarged_source_is_admitted_at_the_common_size() {
        let d = tempfile::tempdir().unwrap();
        let mut small = png_job(d.path(), "x.png", (32, 32), Subtype::Diffuse);
        let big = png_job(d.path(), "y.png", (64, 64), Subtype::Diffuse);
        let helper = d.path().join("x_opacity.png");
        image::GrayImage::new(64, 64).save(&helper).unwrap();
        small.fill = Some(crate::helper::FillJob {
            source: crate::pack::PackSource {
                read: None,
                path: helper.clone(),
                role: crate::config::RawMap::Opacity,
                stamp: None,
            },
            read: None,
            invert: false,
            assigned: true,
        });
        assert_eq!(
            job_bytes(&small),
            job_bytes(&big) + estimated_bytes(&helper)
        );
        let paths = [small.input.as_path(), big.input.as_path()];
        assert_eq!(
            grown_bytes(paths.into_iter()),
            vec![input_bytes(64, 64); 2],
            "both sources at the larger size"
        );
        assert_eq!(
            grown_bytes([big.input.as_path()].into_iter()),
            vec![estimated_bytes(&big.input)]
        );
    }

    /// Note CN13: a derived job adds 16 B/texel per colour map, the scalars and the output (twice for the grass
    /// stack, which reads the albedo and the normal).
    #[test]
    fn a_derived_job_is_admitted_for_its_colour_scalars_and_output() {
        use crate::derive::{DeriveJob, DeriveKind};
        use crate::pack::ChannelSource::Default;
        let d = tempfile::tempdir().unwrap();
        let mut j = png_job(d.path(), "a_n.png", (32, 32), Subtype::Normal);
        let base = job_bytes(&j);
        let dj = |kind| DeriveJob {
            kind,
            landscape: false,
            albedo: None,
            normal: None,
            rough: Default { value: 0.5 },
            metal: Default { value: 0.0 },
            ao: Default { value: 1.0 },
            height: None,
            curves: None,
            cavity: None,
            gray: crate::config::GraySource::R,
            params: crate::derive::recipe::LegacyParams::default(),
            sources: vec![],
        };
        j.derive = Some(dj(DeriveKind::LegacyN));
        assert_eq!(job_bytes(&j), base + 32 * 32 * 16 * 3);
        j.derive = Some(dj(DeriveKind::GrassStack));
        assert_eq!(job_bytes(&j), base + 32 * 32 * 16 * 5);
    }

    /// S-mips-11: a non-box filter adds its 8 B/texel intermediate, a resize its 32 B/texel; a DDS is sized from
    /// its header for both (ruling F4).
    #[test]
    fn admission_counts_the_filter_and_resize_intermediates() {
        let d = tempfile::tempdir().unwrap();
        let png = d.path().join("a.png");
        image::GrayImage::new(48, 40).save(&png).unwrap();
        let mut job = ResolvedJob::ready_job(
            png,
            d.path().join("a.dds"),
            "a",
            "x/a",
            PresetRegistry::builtin()
                .unwrap()
                .base_profile(Target::Cs, Subtype::Diffuse),
        );
        let texels = 48 * 40;
        // `mips.levels = "none"` keeps the 48x40 size (Note FM29).
        let full = std::mem::replace(
            &mut job.profile.mips.levels,
            crate::config::MipLevels::Keyword(crate::config::MipKeyword::None),
        );
        assert_eq!(job_bytes(&job), input_bytes(48, 40));
        job.profile.mips.filter = MipFilter::Kaiser;
        assert_eq!(job_bytes(&job), input_bytes(48, 40) + texels * 8);
        job.profile.mips.filter = MipFilter::Box;
        // With mips, 48x40 is written 32x16 (it only shrinks).
        job.profile.mips.levels = full;
        assert_eq!(job_bytes(&job), input_bytes(48, 40) + texels * 32);

        use crate::dds::*;
        let dds = d.path().join("a.dds");
        let desc = DdsDesc {
            width: 48,
            height: 40,
            format: crate::config::Format::Bc7,
            srgb: false,
            header: ResolvedHeader::Dx10,
        };
        let b = dds_bytes(&desc, &[vec![0; 48 * 40]]).unwrap();
        std::fs::write(&dds, &b).unwrap();
        job.input = dds;
        assert_eq!(
            job_bytes(&job),
            input_bytes(48, 40) + b.len() as u64 + texels * 32
        );
        // 31x20 is written 32x16: the width grows, so the enlarge's 64 B/texel is charged.
        let grow = d.path().join("g.png");
        image::GrayImage::new(31, 20).save(&grow).unwrap();
        job.input = grow;
        assert_eq!(job_bytes(&job), input_bytes(31, 20) + 31 * 20 * 64);
    }

    /// Note NQ3: every Kaiser job is charged the footprint bounds of its largest step, whatever `mips.anti_ringing`
    /// says, and no other filter is: the larger of the chain's level-1 term and the down resize's term.
    #[test]
    fn job_bytes_counts_the_kaiser_footprint() {
        let d = tempfile::tempdir().unwrap();
        let charge = |name: &str, dims: (u32, u32), filter: MipFilter, key: bool| {
            let mut j = png_job(d.path(), name, dims, Subtype::Diffuse);
            (j.profile.mips.filter, j.profile.mips.anti_ringing) = (filter, key);
            let to = crate::resize::target_dims(dims, &j.profile);
            footprint_bytes(&j.profile, dims, to)
        };
        // One span table entry is a `Range<usize>`: two words.
        let span = std::mem::size_of::<std::ops::Range<usize>>() as u64;
        // (a) 64x64, level 1 is 32x32: the row pass (32 x 64) and the bounds (32 x 32), 32 B a texel each, and the
        // 32 + 32 span entries.
        for key in [false, true] {
            assert_eq!(
                charge("a.png", (64, 64), MipFilter::Kaiser, key),
                32 * 32 * 64 + 32 * 32 * 32 + span * (32 + 32),
                "key {key}"
            );
            for f in [MipFilter::Mitchell, MipFilter::Tent, MipFilter::Box] {
                assert_eq!(charge("a.png", (64, 64), f, key), 0, "{f:?} key {key}");
            }
            // (b) 1x64 keeps its width of 1: level 1 is 1x32, so 32·1·64 + 32·1·32 and 1 + 32 span entries.
            assert_eq!(
                charge("b.png", (1, 64), MipFilter::Kaiser, key),
                32 * 64 + 32 * 32 + span * (1 + 32)
            );
            // (c) 64x40 is written 64x32 (only y shrinks): the resize's 32·64·40 + 32·64·32 + span·(64 + 32) beats
            // level 1's (32x16) 32·32·32 + 32·32·16 + span·(32 + 16).
            assert_eq!(
                charge("c.png", (64, 40), MipFilter::Kaiser, key),
                32 * 64 * 40 + 32 * 64 * 32 + span * (64 + 32)
            );
            // (d) MQ-C14: only mip 0 is built and nothing resizes, so there is no footprint pass.
            let mut j = png_job(d.path(), "d.png", (64, 64), Subtype::Diffuse);
            j.profile.mips.filter = MipFilter::Kaiser;
            j.profile.mips.anti_ringing = key;
            j.profile.mips.levels =
                crate::config::MipLevels::Keyword(crate::config::MipKeyword::None);
            assert_eq!(footprint_bytes(&j.profile, (64, 64), (64, 64)), 0);
        }
        // The job itself: a Kaiser job is its tent twin plus the footprint charge plus the larger tap tables.
        let mut kaiser = png_job(d.path(), "e.png", (64, 64), Subtype::Diffuse);
        kaiser.profile.mips.filter = MipFilter::Kaiser;
        let mut tent = kaiser.clone();
        tent.profile.mips.filter = MipFilter::Tent;
        let p = &kaiser.profile;
        let levels = crate::mips::level_count(64, 64, &p.mips.levels);
        let taps = |f| polyphase_tap_bytes(f, p.mips.kaiser_width, (64, 64), (64, 64), levels);
        assert_eq!(
            job_bytes(&kaiser),
            job_bytes(&tent)
                + (32 * 32 * 64 + 32 * 32 * 32 + span * (32 + 32))
                + taps(MipFilter::Kaiser)
                - taps(MipFilter::Tent)
        );
    }

    /// Note NQ7: Kaiser on alpha-weighted colour is charged the guarded resample's two extra images, 32 B a texel of
    /// the larger of level 1 and the down resize; the same job with the alpha removed, tent or box is not.
    #[test]
    fn job_bytes_counts_the_weighted_kaiser() {
        let d = tempfile::tempdir().unwrap();
        // `job_bytes` of the cutout job minus the remove job's: both carry the same footprint and tap charges.
        let extra = |name: &str, dims: (u32, u32), filter: MipFilter, none: bool| {
            let mut j = png_job(d.path(), name, dims, Subtype::Diffuse);
            j.profile.mips.filter = filter;
            if none {
                j.profile.mips.levels =
                    crate::config::MipLevels::Keyword(crate::config::MipKeyword::None);
            }
            j.profile.alpha.policy = AlphaPolicy::Remove;
            let plain = job_bytes(&j);
            j.profile.alpha.policy = AlphaPolicy::Cutout;
            job_bytes(&j) - plain
        };
        // (a) 64x64: level 1 is 32x32.
        assert_eq!(
            extra("a.png", (64, 64), MipFilter::Kaiser, false),
            32 * 32 * 32
        );
        // (b) 64x40 is written 64x32: the resize's 64x32 term beats level 1's 32x16.
        assert_eq!(
            extra("b.png", (64, 40), MipFilter::Kaiser, false),
            32 * 64 * 32
        );
        // (c) Only mip 0 is built and nothing resizes.
        assert_eq!(extra("c.png", (64, 64), MipFilter::Kaiser, true), 0);
        // (d) Only Kaiser has the guarded resample.
        for f in [MipFilter::Tent, MipFilter::Box] {
            assert_eq!(extra("d.png", (64, 64), f, false), 0, "{f:?}");
        }
    }

    /// MQ-C17, Note LX8: a polyphase job (tent, Mitchell and Kaiser alike) is charged, beyond the box job and its 8 B a
    /// texel, the two tap tables of its largest resample. A row is a 24 B `Vec` header and 2·reach + 2 entries of 16 B
    /// (`(u32, f64)` on the 64-bit targets built), reach = ceil(radius · stretch) + 1, with the Kaiser radius its width.
    #[test]
    fn job_bytes_counts_polyphase_tap_tables() {
        use crate::config::ResizeMode;
        let d = tempfile::tempdir().unwrap();
        let taps = |name: &str, dims: (u32, u32), filter: MipFilter, width: u8, half: bool| {
            let mut j = png_job(d.path(), name, dims, Subtype::Diffuse);
            if half {
                j.profile.resize = ResizeMode::Half;
            }
            (j.profile.mips.filter, j.profile.mips.kaiser_width) = (MipFilter::Box, width);
            let boxed = job_bytes(&j);
            j.profile.mips.filter = filter;
            let to = crate::resize::target_dims(dims, &j.profile);
            job_bytes(&j)
                - boxed
                - 8 * u64::from(dims.0) * u64::from(dims.1)
                - footprint_bytes(&j.profile, dims, to)
        };
        // (a) 64x64: level 1 (32x32, stretch 2) has the largest tables, 32 rows an axis. Kaiser width 3: reach 7, 16
        // entries a row; width 6: reach 13, 28 entries. Kaiser at an integer stretch also holds one raw-weight vector
        // of the row capacity (8 B a weight) while a table builds. Width 3: level 1's 2·32·(24 + 16·16) + 16·8 =
        // 18,048 wins over 64 -> 1 (capacity 388): 2·(24 + 388·16) + 388·8 = 15,568. Width 6: the raw term moves the
        // largest resample to the last level, 64 -> 1 (reach ceil(6·64) + 1 = 385, capacity 772): 2·(24 + 772·16) +
        // 772·8 = 30,928 beats level 1 (capacity 28): 2·32·(24 + 28·16) + 28·8 = 30,432.
        let k = MipFilter::Kaiser;
        assert_eq!(
            taps("a.png", (64, 64), k, 3, false),
            2 * 32 * (24 + 16 * 16) + 16 * 8
        );
        assert_eq!(
            taps("a.png", (64, 64), k, 6, false),
            2 * (24 + 772 * 16) + 772 * 8
        );
        // Tent (reach 3, 8 entries) and Mitchell (reach 5, 12 entries) ignore the width.
        for width in [3, 6] {
            let tent = taps("a.png", (64, 64), MipFilter::Tent, width, false);
            assert_eq!(tent, 2 * 32 * (24 + 8 * 16), "width {width}");
            let mitchell = taps("a.png", (64, 64), MipFilter::Mitchell, width, false);
            assert_eq!(mitchell, 2 * 32 * (24 + 12 * 16), "width {width}");
        }
        // (b) 4096x16 with `resize = half` is written 2048x8. The down resize (2048 rows from 4096 and 8 from 16, both
        // stretch 2) beats level 1 of the chain (1024 + 4 rows at the same stretch).
        assert_eq!(
            taps("b.png", (4096, 16), k, 3, true),
            (2048 + 8) * (24 + 16 * 16) + 16 * 8
        );
        assert_eq!(
            taps("b.png", (4096, 16), k, 6, true),
            (2048 + 8) * (24 + 28 * 16) + 28 * 8
        );
        // (c) One axis keeps its size of 1, so only the other holds raw weights, and the charge takes that axis's.
        // 1x64, width 3: the chain's largest step is 64 -> 1 (stretch 64, reach 193, capacity 388): the kept axis's
        // table 1·(24 + 16) plus the other's 24 + 388·16 and its raw vector 388·8 = 9,376 (level 1 gives 9,128).
        // Charging only the x axis's raw weights (0 here) would give 9,000 at level 1. The transpose pins the y axis.
        // hand value
        for (name, dims) in [("c.png", (1, 64)), ("d.png", (64, 1))] {
            assert_eq!(
                taps(name, dims, k, 3, false),
                (24 + 16) + (24 + 388 * 16) + 388 * 8,
                "{dims:?}"
            );
        }
    }

    /// Note LX6: with `mips.coverage_rank = tent` on a coverage-preserving job, `job_bytes` adds the larger of the rank
    /// resample's peak and the fit's, from the actual level sizes. A tap table row is a 24 B `Vec` header and up to
    /// 2·reach + 2 entries of 16 B (`(u32, f64)`, on the 64-bit targets built), reach = ceil(stretch) + 1 for tent; an
    /// axis that keeps its size has one entry a row.
    #[test]
    fn job_bytes_counts_tent_rank() {
        use crate::config::{
            AlphaPolicy, CoverageRank, MipKeyword, MipLevels, Profile, ResizeMode,
        };
        let d = tempfile::tempdir().unwrap();
        let added = |name: &str, dims: (u32, u32), set: &dyn Fn(&mut Profile)| {
            let mut j = png_job(d.path(), name, dims, Subtype::Diffuse);
            j.profile.alpha.policy = AlphaPolicy::Cutout;
            j.profile.mips.filter = MipFilter::Box;
            set(&mut j.profile);
            let off = job_bytes(&j);
            j.profile.mips.coverage_rank = CoverageRank::Tent;
            job_bytes(&j) - off
        };
        let halved = |p: &mut Profile| {
            p.resize = ResizeMode::Half;
            p.resize_floor = 1;
        };
        let one_level = |p: &mut Profile| p.mips.levels = MipLevels::Keyword(MipKeyword::None);
        // (a) 64x64: resampling level 1 (32x32) holds two tables of 32 rows at stretch 2 (reach 3, 8 entries), the f64
        // row pass (32 x 64) and level 1's rank; that beats the fit, 4·(32·32 + 16·16 + 8·8 + 4·4 + 2·2 + 1·1) for every
        // rank plus 8·32·32 for level 1's sort indices (13,652 B).
        assert_eq!(
            added("a.png", (64, 64), &|_| {}),
            2 * 32 * (24 + 8 * 16) + 8 * 32 * 64 + 4 * 32 * 32
        );
        // Coverage off (`remove`): nothing.
        assert_eq!(
            added("a.png", (64, 64), &|p| p.alpha.policy = AlphaPolicy::Remove),
            0
        );
        // (b) 1x64, wrapped 1x64 -> 1x32: x keeps its size (one row of one entry), y has 32 rows of 8; the row pass is
        // 1 x 64 and level 1's rank 1 x 32. The fit, 4·(32 + 16 + 8 + 4 + 2 + 1) + 8·32, is smaller.
        assert_eq!(
            added("b.png", (1, 64), &|_| {}),
            (24 + 16) + 32 * (24 + 8 * 16) + 8 * 64 + 4 * 32
        );
        // (c) 128x128 halved to 64x64: level 0 is fitted to the source's coverage, so the fit sorts all 64·64 texels,
        // which beats the same resample peak as (a) (30,208 B).
        assert_eq!(
            added("c.png", (128, 128), &halved),
            4 * (32 * 32 + 16 * 16 + 8 * 8 + 4 * 4 + 2 * 2 + 1) + 8 * 64 * 64
        );
        // (d) MQ-C14: one level and no resize: no rank, nothing fitted.
        assert_eq!(added("d.png", (64, 64), &one_level), 0);
        // (e) One level after a resize: no rank, but level 0 is still sorted.
        assert_eq!(
            added("e.png", (128, 128), &|p| {
                one_level(p);
                halved(p);
            }),
            8 * 64 * 64
        );
    }

    /// The kept lines end "it" after a count of 1 and "them" after more (the singular case is pinned in
    /// `tests/api.rs`).
    #[test]
    fn the_kept_lines_say_them_for_more_than_one() {
        let s = BatchSummary {
            kept_older_encode: 2,
            kept_lower_target: 3,
            ..Default::default()
        };
        let by_format = BTreeMap::from([(Format::Bc7, 2)]);
        let by_subtype = BTreeMap::from([(Subtype::Diffuse, 2)]);
        let w = kept_warnings(&s, &EvScope::Off, &by_format, &by_subtype);
        let msg = |c: Code| w.iter().find(|w| w.code == c).unwrap().message.clone();
        assert_eq!(
            msg(Code::OutKeptOlderEncode),
            "2 outputs were written by an older encode version and kept (bc7 2); --ev re-encodes them, --ev --property <words> only the matching ones"
        );
        assert_eq!(
            msg(Code::OutKeptLowerTarget),
            "3 outputs were encoded at a higher quality target than asked and kept; --on-existing overwrite re-encodes them"
        );
        // Under `--property` the tail is singular after a count of 1, plural after more.
        let scope = EvScope::matching(vec![crate::ev_scope::PropertyGroup::new(vec![
            crate::ev_scope::Property::Cutout,
        ])
        .unwrap()])
        .unwrap();
        let one = BatchSummary {
            kept_older_encode: 1,
            ..Default::default()
        };
        let w = kept_warnings(&one, &scope, &by_format, &by_subtype);
        assert!(
            w[0].message
                .ends_with("; it is outside the --property scope"),
            "{}",
            w[0].message
        );
        let w = kept_warnings(&s, &scope, &by_format, &by_subtype);
        assert!(
            w[0].message
                .ends_with("; they are outside the --property scope"),
            "{}",
            w[0].message
        );
    }

    fn preview_fixture() -> (tempfile::TempDir, Engine, BatchRequest) {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in");
        std::fs::create_dir(&input).unwrap();
        let mut req = BatchRequest::new(vec![input.clone()], dir.path().join("out"), Target::Cs);
        for name in ["a", "b", "c", "unassigned"] {
            image::RgbImage::from_fn(32, 32, |x, y| {
                image::Rgb([(x * 7) as u8, (y * 5) as u8, 90])
            })
            .save(input.join(format!("{name}.png")))
            .unwrap();
            req.overrides.push(
                crate::overrides::parse_set(&format!("file:**/{name}.png.subtype=diffuse"))
                    .unwrap(),
            );
        }
        req.set_edits.push(crate::sets::SetEdit::NoSet {
            file: "unassigned.png".into(),
        });
        (dir, Engine::new().unwrap(), req)
    }

    /// Note PB1: a job the alpha check blocks writes nothing, so it gives up an output path it shares and the next job in
    /// plan order writes there. `a_fuzz.png` writes `a_f.dds` by its name; `z.png` is sent to the same path.
    #[test]
    fn a_job_that_becomes_blocked_gives_up_its_output_path() {
        let dir = tempfile::tempdir().unwrap();
        let t = dir.path().join("textures");
        for (name, blue) in [("a/a_fuzz.png", 90), ("b/z.png", 200)] {
            let p = t.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            image::RgbImage::from_fn(64, 64, |x, y| {
                image::Rgb([(x * 4) as u8, (y * 4) as u8, blue])
            })
            .save(p)
            .unwrap();
        }
        let engine = Engine::new().unwrap();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "t");
        // The exact files written, and the source the record of `a_f.dds` names.
        let written = |swizzle: &str| {
            let out = dir.path().join(format!("out-{swizzle}"));
            let mut r = BatchRequest::new(vec![t.clone()], out.clone(), Target::Cs);
            r.recursive = true;
            r.overrides = [
                "file:**/a_fuzz.png.subtype=pbr_fuzz",
                "file:**/a_fuzz.png.format=bc1",
                "file:**/a_fuzz.png.alpha.policy=data",
                &format!("file:**/a_fuzz.png.channels.swizzle={swizzle}"),
                "file:**/z.png.subtype=diffuse",
            ]
            .map(|s| crate::overrides::parse_set(s).unwrap())
            .to_vec();
            r.output_paths.insert(
                crate::sets::OutputKey::File("b/z.png".into()),
                "textures/a/a_f.dds".into(),
            );
            let cancel = Default::default();
            let root = {
                let p = engine.plan(r, &rep, &cancel).unwrap();
                let root = p.request.output_root.clone();
                assert_eq!(engine.run(p, &rep, &cancel).unwrap().converted, 1);
                root
            };
            let dds: Vec<PathBuf> = ["a/a_f.dds", "a/a_fuzz.dds", "b/z.dds"]
                .map(|f| out.join("textures").join(f))
                .into_iter()
                .filter(|p| p.exists())
                .collect();
            assert_eq!(dds, [out.join("textures/a/a_f.dds")]);
            let records = Manifest::at(&root).read().unwrap();
            assert_eq!(records.len(), 1);
            records.into_values().next().unwrap().source_sha256
        };
        let sha = |name: &str| crate::manifest::sha256_file(&t.join(name)).unwrap();
        assert_eq!(written("rgb1"), sha("a/a_fuzz.png"));
        assert_eq!(written("rgbr"), sha("b/z.png"));
    }

    #[test]
    fn a_lowercased_legacy_manifest_record_still_vouches_for_its_output() {
        use crate::events::VecSink;

        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in");
        let out = dir.path().join("out");
        let source = input.join("textures/Actors/x.png");
        let output = out.join("textures/Actors/x.dds");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        let save_source = |blue| {
            image::RgbImage::from_fn(32, 32, |x, y| {
                image::Rgb([(x * 7) as u8, (y * 5) as u8, blue])
            })
            .save(&source)
            .unwrap();
        };
        let engine = Engine::new().unwrap();
        let rep = Reporter::new(Arc::new(VecSink::default()), "legacy manifest");
        let cancel = Default::default();
        let mut req = BatchRequest::new(vec![input], out.clone(), Target::Cs);
        req.recursive = true;
        req.on_existing = OnExisting::IfChanged;
        req.overrides
            .push(crate::overrides::parse_set("file:**/x.png.subtype=diffuse").unwrap());
        let run = || {
            let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
            engine.run(plan, &rep, &cancel).unwrap()
        };

        save_source(50);
        let first = run();
        assert_eq!(first.converted, 1, "{first:?}");
        let manifest = Manifest::at(&out);
        let line = std::fs::read(manifest.path()).unwrap();
        let mut record: serde_json::Value = serde_json::from_slice(&line).unwrap();
        assert_eq!(record["output"], "textures/Actors/x.dds");
        assert_eq!(record["spelling"], "exact");
        let old_hash = sha256_file(&output).unwrap();
        assert_eq!(record["output_sha256"], old_hash);
        // Model a legacy writer's full-lowercase output key with all other record fields intact.
        record["output"] = serde_json::json!("textures/actors/x.dds");
        record.as_object_mut().unwrap().remove("spelling");
        std::fs::write(manifest.path(), format!("{record}\n")).unwrap();

        let unchanged = run();
        assert_eq!(sha256_file(&output).unwrap(), old_hash);
        save_source(210);
        let changed = run();
        assert_eq!(
            (unchanged.up_to_date, changed.converted),
            (1, 1),
            "unchanged source: {unchanged:?}; changed source: {changed:?}"
        );
        assert!(unchanged.not_written.is_empty(), "{unchanged:?}");
        assert!(changed.not_written.is_empty(), "{changed:?}");
        let new_hash = sha256_file(&output).unwrap();
        assert_ne!(new_hash, old_hash);
        let records = manifest.load().unwrap();
        assert_eq!(records.len(), 1, "keys: {:?}", records.keys());
        let updated = &records["textures/Actors/x.dds"];
        assert_eq!(updated.raw["spelling"], "exact");
        assert_eq!(updated.output_sha256.as_deref(), Some(new_hash.as_str()));
    }

    #[test]
    fn a_fold_only_manifest_match_cannot_grant_an_overwrite() {
        assert_unrelated_manifest_path_cannot_grant_an_overwrite("\u{130}", "i\u{307}");
    }

    #[test]
    fn a_kelvin_sign_manifest_record_cannot_grant_an_overwrite_at_k() {
        assert_unrelated_manifest_path_cannot_grant_an_overwrite("\u{212a}", "k");
        assert_unrelated_manifest_path_cannot_grant_an_overwrite("k", "\u{212a}");
    }

    #[test]
    fn a_sigma_manifest_record_cannot_grant_an_overwrite_at_final_sigma() {
        assert_unrelated_manifest_path_cannot_grant_an_overwrite("\u{3c3}", "\u{3c2}");
    }

    fn assert_unrelated_manifest_path_cannot_grant_an_overwrite(first_dir: &str, second_dir: &str) {
        use crate::events::VecSink;

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        let input_for = |root: &str, folder: &str, blue: u8| {
            let root = dir.path().join(root);
            let subdir = root.join(folder);
            std::fs::create_dir_all(&subdir).unwrap();
            image::RgbImage::from_fn(32, 32, |x, y| {
                image::Rgb([(x * 7) as u8, (y * 5) as u8, blue])
            })
            .save(subdir.join("wall.png"))
            .unwrap();
            root
        };
        let first_input = input_for("first", first_dir, 50);
        let second_input = input_for("second", second_dir, 210);
        let first = out.join(first_dir).join("wall.dds");
        let second = out.join(second_dir).join("wall.dds");
        let engine = Engine::new().unwrap();
        let rep = Reporter::new(Arc::new(VecSink::default()), "fold twins");
        let cancel = Default::default();
        let run = |input: PathBuf, overwrite| {
            let mut req = BatchRequest::new(vec![input], out.clone(), Target::Cs);
            req.recursive = true;
            req.on_existing = OnExisting::IfChanged;
            req.overwrite = overwrite;
            req.overrides
                .push(crate::overrides::parse_set("file:**/wall.png.subtype=diffuse").unwrap());
            let plan = engine.plan(req, &rep, &cancel).unwrap();
            engine.run(plan, &rep, &cancel).unwrap()
        };

        let first_run = run(first_input, OverwriteScope::default());
        assert_eq!(first_run.converted, 1, "{first_run:?}");
        let bytes = std::fs::read(&first).unwrap();
        std::fs::create_dir(second.parent().unwrap()).unwrap();
        std::fs::write(&second, &bytes).unwrap();
        let summary = run(second_input.clone(), OverwriteScope::default());
        assert!(
            std::fs::read(&second).unwrap() == bytes,
            "fold-only record granted an overwrite: {summary:?}"
        );
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        assert_eq!(summary.not_written[0].path, second);
        assert_eq!(summary.not_written[0].reason, NotWrittenReason::Unrecorded);

        let approved = run(second_input, approved(&[(&second, &bytes)]));
        assert_eq!(approved.converted, 1, "{approved:?}");
        assert_ne!(
            std::fs::read(&second).unwrap(),
            bytes,
            "the new encode differs"
        );
        assert_eq!(std::fs::read(&first).unwrap(), bytes);
    }

    /// Note LY: a recorded output that is not ours is kept under `if-changed` and re-encode, while `skip` keeps and
    /// `overwrite` writes whatever exists. An output that is ours (stamp moved, same bytes) is written as stale.
    #[test]
    fn the_verdict_maps_ownership_under_every_mode() {
        use OnExisting::*;
        let not_ours = Ownership::NotOurs {
            observed: Observation::Present {
                sha256: "ab".into(),
            },
            reason: NotWrittenReason::Changed,
        };
        let ours = Ownership::Ours {
            observed: Observation::Present {
                sha256: "ab".into(),
            },
        };
        let stale = Some(Currency::Stale);
        for (mode, want) in [
            (IfChanged, PreviewVerdict::ChangedExisting),
            (Reencode, PreviewVerdict::ChangedExisting),
            (Skip, PreviewVerdict::OnExistingSkip),
            (Overwrite, PreviewVerdict::WillWrite),
        ] {
            assert_eq!(
                ready_verdict(mode, true, stale, Some(&not_ours)),
                want,
                "{mode:?}"
            );
        }
        for mode in [IfChanged, Reencode, Overwrite] {
            assert_eq!(
                ready_verdict(mode, true, stale, Some(&ours)),
                PreviewVerdict::WillWrite,
                "{mode:?} ours"
            );
        }
        // Gone by the verdict: nothing to keep.
        assert_eq!(
            ready_verdict(IfChanged, false, stale, Some(&not_ours)),
            PreviewVerdict::WillWrite
        );
    }

    /// Note LY: the scope turns a kept file that is not ours into a write only when it covers the output and the file
    /// was seen present and readable (FS-C10); every other verdict passes through, and an empty scope changes nothing.
    #[test]
    fn the_scope_writes_only_a_readable_file_that_is_not_ours() {
        use PreviewVerdict::*;
        let not_ours = |observed| Ownership::NotOurs {
            observed,
            reason: NotWrittenReason::Changed,
        };
        let seen = not_ours(Observation::Present {
            sha256: "ab".into(),
        });
        let locked = not_ours(Observation::Unreadable("denied".into()));
        let foreign = Scoped {
            foreign: true,
            approved: None,
        };
        let approval = Scoped {
            foreign: false,
            approved: Some("ab"),
        };
        let kept = Kept {
            older_encode: true,
            lower_target: false,
        };
        let present = Presence::Present;
        for scope in [foreign, approval] {
            let cases = [
                (ChangedExisting, present, Some(&seen), WillWrite),
                (UnknownExisting, present, None, WillWrite),
                (ChangedExisting, present, Some(&locked), ChangedExisting),
                (UnknownExisting, Presence::Unknown, None, UnknownExisting),
                (Current, present, None, Current),
                (kept, present, None, kept),
                (OnExistingSkip, present, None, OnExistingSkip),
                (WillWrite, present, None, WillWrite),
            ];
            for (verdict, presence, ownership, want) in cases {
                assert_eq!(
                    scope_verdict(verdict, scope, presence, ownership),
                    want,
                    "{scope:?} {verdict:?} {presence:?} {ownership:?}"
                );
            }
        }
        for verdict in [ChangedExisting, UnknownExisting] {
            assert_eq!(
                scope_verdict(verdict, Scoped::default(), present, Some(&seen)),
                verdict,
                "an empty scope"
            );
        }
    }

    /// Note LY: the preview predicts the run under a scope: `Foreign` writes every foreign output, an approval only its
    /// own, and `skip` ignores the scope.
    #[test]
    fn the_preview_follows_the_overwrite_scope() {
        use PreviewVerdict::*;
        let (_dir, engine, mut req) = preview_fixture();
        req.write_only = Some(
            ["a", "b"]
                .map(|s| crate::sets::set_key(&req.output_root, s))
                .into(),
        );
        std::fs::create_dir_all(&req.output_root).unwrap();
        let a = req.output_root.join("a.dds");
        std::fs::write(&a, b"a foreign").unwrap();
        std::fs::write(req.output_root.join("b.dds"), b"b foreign").unwrap();
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "preview");
        let mut plan = engine.plan(req, &rep, &cancel).unwrap();
        let mut preview = |mode, scope| {
            plan.request.on_existing = mode;
            plan.request.overwrite = scope;
            let got = engine.currency_preview(&plan, &cancel).unwrap();
            (got["a.dds"], got["b.dds"])
        };
        use OnExisting::{IfChanged, Skip};
        assert_eq!(
            preview(IfChanged, OverwriteScope::None),
            (UnknownExisting, UnknownExisting)
        );
        assert_eq!(
            preview(IfChanged, OverwriteScope::Foreign),
            (WillWrite, WillWrite)
        );
        assert_eq!(
            preview(IfChanged, approved(&[(&a, b"a foreign")])),
            (WillWriteIfUnchanged, UnknownExisting)
        );
        assert_eq!(
            preview(Skip, OverwriteScope::Foreign),
            (OnExistingSkip, OnExistingSkip)
        );
    }

    #[test]
    fn currency_preview_agrees_with_the_run() {
        use PreviewVerdict::{Current, WillWrite};
        let (_dir, engine, req) = preview_fixture();
        let cancel = CancelToken::default();
        let sink = Arc::new(crate::events::VecSink::default());
        let rep = Reporter::new(sink.clone(), "preview");
        let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
        let expected = |b| {
            BTreeMap::from([
                ("a.dds".into(), Current),
                ("b.dds".into(), b),
                ("c.dds".into(), Current),
            ])
        };
        let first = engine.currency_preview(&plan, &cancel).unwrap();
        assert_eq!(
            first,
            ["a.dds", "b.dds", "c.dds"]
                .map(|k| (k.to_owned(), WillWrite))
                .into()
        );
        assert!(!req.output_root.exists());
        assert_eq!(engine.run(plan, &rep, &cancel).unwrap().converted, 3);

        image::RgbImage::from_pixel(32, 32, image::Rgb([12, 55, 92]))
            .save(req.inputs[0].join("b.png"))
            .unwrap();
        let manifest = Manifest::at(&req.output_root);
        let mut plan = engine.plan(req, &rep, &cancel).unwrap();
        // Duplicate a stale record past both compaction thresholds, retaining the three live records.
        let mut line = br#"{"schema":1,"output":"stale.dds"}"#.to_vec();
        line.resize(65535, b' ');
        line.push(b'\n');
        let n = crate::manifest::COMPACT_MIN_BYTES as usize / line.len() + 1;
        let mut before = line.repeat(n);
        before.extend(std::fs::read(manifest.path()).unwrap());
        std::fs::write(manifest.path(), &before).unwrap();
        let verdicts = engine.currency_preview(&plan, &cancel).unwrap();
        assert_eq!(verdicts, expected(WillWrite));
        plan.request.on_existing = OnExisting::Reencode;
        assert_eq!(engine.currency_preview(&plan, &cancel).unwrap(), first);
        plan.request.on_existing = OnExisting::IfChanged;
        assert!(
            std::fs::read(manifest.path()).unwrap() == before,
            "currency preview rewrote the manifest"
        );
        sink.take();
        let summary = engine.run(plan, &rep, &cancel).unwrap();
        assert_eq!((summary.converted, summary.up_to_date), (1, 2));
        let mut terminal = BTreeMap::new();
        for event in sink.take() {
            let verdict = match event.kind {
                EventKind::FileDone { .. } => WillWrite,
                EventKind::FileSkipped {
                    kind: SkipKind::UpToDate,
                    ..
                } => Current,
                EventKind::FileSkipped { .. } | EventKind::FileFailed { .. } => panic!("{event:?}"),
                _ => continue,
            };
            assert!(terminal.insert(event.job.unwrap(), verdict).is_none());
        }
        assert_eq!(terminal, verdicts);
    }

    #[test]
    fn run_protects_an_unrecorded_dds_that_appears_on_file_started() {
        use crate::events::{EventSink, VecSink};
        for mode in [
            OnExisting::IfChanged,
            OnExisting::Reencode,
            OnExisting::Skip,
            OnExisting::Overwrite,
        ] {
            let (_dir, engine, mut req) = preview_fixture();
            req.on_existing = mode;
            req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
            let path = req.output_root.join("a.dds");
            let dest = path.clone();
            let events = Arc::new(VecSink::default());
            let log = events.clone();
            let rep = Reporter::new(
                Arc::new(OnEvent(move |e: &crate::events::EngineEvent| {
                    if matches!(e.kind, EventKind::FileStarted) {
                        assert_eq!(e.job.as_deref(), Some("a.dds"));
                        std::fs::write(&dest, b"foreign bytes").unwrap();
                    }
                    log.emit(e);
                })),
                "late file",
            );
            let cancel = CancelToken::default();
            let manifest = Manifest::at(&req.output_root);
            let plan = engine.plan(req, &rep, &cancel).unwrap();
            let summary = engine.run(plan, &rep, &cancel).unwrap();
            assert!(
                events
                    .take()
                    .iter()
                    .any(|e| e.job.as_deref() == Some("a.dds")
                        && matches!(
                            e.kind,
                            EventKind::FileSkipped {
                                kind: SkipKind::UnknownExisting,
                                ..
                            }
                        )),
                "{mode:?}"
            );
            assert_eq!(std::fs::read(&path).unwrap(), b"foreign bytes");
            assert_eq!(
                (summary.converted, summary.skipped, summary.failed),
                (0, 1, 0)
            );
            assert_eq!(summary.not_written.len(), 1, "{mode:?}");
            assert!(manifest.read().unwrap().is_empty());
        }
    }

    /// The preview fixture's `a.dds` alone, exported once; then `setup(a.dds)`, and a second export that calls
    /// `on_started(a.dds)` on its `file_started`. Gives the second summary and events, `a.dds` and its first bytes.
    fn rerun_a(
        setup: impl FnOnce(&Path),
        on_started: impl Fn(&Path) + Send + Sync + 'static,
    ) -> (
        tempfile::TempDir,
        BatchSummary,
        Vec<crate::events::EngineEvent>,
        PathBuf,
        Vec<u8>,
    ) {
        use crate::events::{EventSink, VecSink};
        let (dir, engine, mut req) = preview_fixture();
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        let cancel = CancelToken::default();
        let quiet = Reporter::new(Arc::new(VecSink::default()), "first");
        let plan = engine.plan(req.clone(), &quiet, &cancel).unwrap();
        assert_eq!(engine.run(plan, &quiet, &cancel).unwrap().converted, 1);
        let a = req.output_root.join("a.dds");
        let first = std::fs::read(&a).unwrap();
        setup(&a);
        let dest = a.clone();
        let events = Arc::new(VecSink::default());
        let log = events.clone();
        let rep = Reporter::new(
            Arc::new(OnEvent(move |e: &crate::events::EngineEvent| {
                if matches!(e.kind, EventKind::FileStarted) {
                    on_started(&dest);
                }
                log.emit(e);
            })),
            "second",
        );
        let plan = engine.plan(req, &quiet, &cancel).unwrap();
        let summary = engine.run(plan, &rep, &cancel).unwrap();
        (dir, summary, events.take(), a, first)
    }

    /// `a.dds`'s source, `in/a.png`, given a new image so its recorded output is stale.
    fn change_source(a: &Path) {
        let png = a.parent().unwrap().parent().unwrap().join("in/a.png");
        image::RgbImage::from_pixel(32, 32, image::Rgb([12, 55, 92]))
            .save(png)
            .unwrap();
    }

    /// Note LY (FS audit Critical 1, second race): a recorded output deleted before the run is absent at its verdict,
    /// so its record selects no replace, and a file put there during encoding is kept and listed.
    #[test]
    fn a_recorded_output_deleted_then_republished_during_encoding_is_kept() {
        let (_dir, summary, _, a, _) = rerun_a(
            |a| std::fs::remove_file(a).unwrap(),
            |a| std::fs::write(a, b"foreign bytes").unwrap(),
        );
        assert!(std::fs::read(&a).unwrap() == b"foreign bytes", "kept");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        assert_eq!(
            summary.not_written[0].reason,
            NotWrittenReason::AppearedDuringExport
        );
        assert_eq!((summary.converted, summary.skipped), (0, 1));
    }

    /// Note LY (spec C4): a stale recorded output (its stamp moved, its bytes still Tessalith's, so classification
    /// hashed it; its source changed, so the encode differs and is a replace) that is written over during encoding is
    /// kept, and the manifest gains nothing.
    #[test]
    fn an_output_replaced_during_encoding_is_kept() {
        let manifest_before = std::cell::RefCell::new(vec![]);
        let touch = |a: &Path| {
            let f = std::fs::File::options().write(true).open(a).unwrap();
            let later =
                f.metadata().unwrap().modified().unwrap() + std::time::Duration::from_secs(10);
            f.set_modified(later).unwrap();
            change_source(a);
            *manifest_before.borrow_mut() =
                std::fs::read(Manifest::at(a.parent().unwrap()).path()).unwrap();
        };
        let (_dir, summary, _, a, _) = rerun_a(touch, |a| std::fs::write(a, b"hand edit").unwrap());
        assert!(std::fs::read(&a).unwrap() == b"hand edit", "kept");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        assert_eq!(
            summary.not_written[0].reason,
            NotWrittenReason::ChangedDuringExport
        );
        let manifest = Manifest::at(a.parent().unwrap());
        assert!(
            std::fs::read(manifest.path()).unwrap() == *manifest_before.borrow(),
            "the manifest gained nothing"
        );
    }

    /// Review r2 I2: a current-stamp recorded output whose source changed is a write classification never read, so it
    /// is observed when queued; an edit during encoding that keeps its length and mtime is still caught.
    #[test]
    fn a_same_stamp_output_edited_during_encoding_is_kept() {
        let edit = |a: &Path| {
            let mut bytes = std::fs::read(a).unwrap();
            let mtime = std::fs::metadata(a).unwrap().modified().unwrap();
            let last = bytes.len() - 1;
            bytes[last] ^= 0xff;
            std::fs::write(a, &bytes).unwrap();
            let f = std::fs::File::options().write(true).open(a).unwrap();
            f.set_modified(mtime).unwrap();
        };
        let (_dir, summary, _, a, mut edited) = rerun_a(change_source, edit);
        let last = edited.len() - 1;
        edited[last] ^= 0xff;
        assert!(std::fs::read(&a).unwrap() == edited, "the edit stays");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        assert_eq!(
            summary.not_written[0].reason,
            NotWrittenReason::ChangedDuringExport
        );
    }

    /// Review I1: an existing output without a record is observed once, so its row carries the hash to approve.
    #[test]
    fn an_unrecorded_output_is_listed_with_its_hash() {
        let (_dir, engine, mut req) = preview_fixture();
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        std::fs::create_dir(&req.output_root).unwrap();
        let a = req.output_root.join("a.dds");
        std::fs::write(&a, b"foreign bytes").unwrap();
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "unrecorded");
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        let summary = engine.run(plan, &rep, &cancel).unwrap();
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        let nw = &summary.not_written[0];
        assert_eq!((&nw.path, &nw.reason), (&a, &NotWrittenReason::Unrecorded));
        assert_eq!(
            nw.disk_sha256,
            Some(crate::publish::sha256_hex(b"foreign bytes"))
        );
    }

    /// The preview fixture's sets `sets` exported once under `mode`, with each `existing` output (`<name>.dds`, bytes)
    /// there first and no manifest, and `req.overwrite = scope(output root)`. Gives the summary, the events and the
    /// output root.
    fn export_over(
        sets: &[&str],
        existing: &[(&str, &[u8])],
        mode: OnExisting,
        scope: impl FnOnce(&Path) -> OverwriteScope,
    ) -> (
        tempfile::TempDir,
        BatchSummary,
        Vec<crate::events::EngineEvent>,
        PathBuf,
    ) {
        let (dir, engine, mut req) = preview_fixture();
        req.on_existing = mode;
        req.write_only = Some(
            sets.iter()
                .map(|s| crate::sets::set_key(&req.output_root, s))
                .collect(),
        );
        std::fs::create_dir_all(&req.output_root).unwrap();
        for (name, bytes) in existing {
            std::fs::write(req.output_root.join(format!("{name}.dds")), bytes).unwrap();
        }
        req.overwrite = scope(&req.output_root);
        let out = req.output_root.clone();
        let sink = Arc::new(crate::events::VecSink::default());
        let rep = Reporter::new(sink.clone(), "export over");
        let cancel = CancelToken::default();
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        let summary = engine.run(plan, &rep, &cancel).unwrap();
        (dir, summary, sink.take(), out)
    }

    /// `Approved` of `(path_key(output), (output, sha256_hex(bytes)))` pairs.
    fn approved(pairs: &[(&Path, &[u8])]) -> OverwriteScope {
        OverwriteScope::Approved(
            pairs
                .iter()
                .map(|(p, b)| {
                    (
                        crate::publish::path_key(p),
                        (p.to_path_buf(), crate::publish::sha256_hex(b)),
                    )
                })
                .collect(),
        )
    }

    /// Note LY: `Foreign` writes an existing output that is not Tessalith's, under `if-changed` and re-encode.
    #[test]
    fn foreign_scope_writes_outputs_that_are_not_ours() {
        for mode in [OnExisting::IfChanged, OnExisting::Reencode] {
            let (_dir, summary, _, out) = export_over(&["a"], &[("a", b"a foreign")], mode, |_| {
                OverwriteScope::Foreign
            });
            assert_eq!(
                (summary.converted, summary.skipped),
                (1, 0),
                "{mode:?}: {summary:?}"
            );
            assert!(summary.not_written.is_empty(), "{mode:?}: {summary:?}");
            assert!(std::fs::read(out.join("a.dds")).unwrap() != b"a foreign");
        }
    }

    /// FS-C82: an approval names the file the list showed; when it is deleted before the run, that output is refused,
    /// not created, and an output without an approval is still created.
    #[test]
    fn an_approved_output_deleted_before_the_run_is_not_created() {
        let (_dir, summary, _, out) = export_over(&["a", "b"], &[], OnExisting::IfChanged, |out| {
            approved(&[(&out.join("a.dds"), b"a foreign")])
        });
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        let nw = &summary.not_written[0];
        assert_eq!(nw.path.file_name(), Some("a.dds".as_ref()), "{nw:?}");
        assert_eq!(nw.reason, NotWrittenReason::ChangedSinceApproved);
        assert!(!out.join("a.dds").exists());
        assert!(out.join("b.dds").is_file());
    }

    /// Note LY: an approval writes its own file only, and a key that names no output of the run (here with `b.dds`'s
    /// hash) is ignored; `b.dds` is kept as unrecorded.
    #[test]
    fn an_approval_writes_only_the_listed_file() {
        let (_dir, summary, _, out) = export_over(
            &["a", "b"],
            &[("a", b"a foreign"), ("b", b"b foreign")],
            OnExisting::IfChanged,
            |out| {
                approved(&[
                    (&out.join("a.dds"), b"a foreign"),
                    (&out.join("elsewhere.dds"), b"b foreign"),
                ])
            },
        );
        assert_eq!((summary.converted, summary.skipped), (1, 1), "{summary:?}");
        assert!(std::fs::read(out.join("a.dds")).unwrap() != b"a foreign");
        assert_eq!(std::fs::read(out.join("b.dds")).unwrap(), b"b foreign");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        let nw = &summary.not_written[0];
        assert_eq!(
            (&nw.path, &nw.reason),
            (&out.join("b.dds"), &NotWrittenReason::Unrecorded)
        );
    }

    /// Note LY: an approval binds the hash the user saw; a file that changed since is kept and says so.
    #[test]
    fn a_stale_approval_is_not_written() {
        let (_dir, summary, _, out) =
            export_over(&["a"], &[("a", b"edited")], OnExisting::IfChanged, |out| {
                approved(&[(&out.join("a.dds"), b"seen")])
            });
        assert_eq!(std::fs::read(out.join("a.dds")).unwrap(), b"edited");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        let nw = &summary.not_written[0];
        assert_eq!(nw.reason, NotWrittenReason::ChangedSinceApproved);
        assert_eq!(nw.disk_sha256, Some(crate::publish::sha256_hex(b"edited")));
        assert_eq!((summary.converted, summary.skipped), (0, 1));
    }

    /// FS-C18: an approval binds the exact path. Two folders whose names fold to one `path_key` (`A` and `a` in a
    /// case-sensitive folder) hold the same foreign `a.dds`; approving the first leaves the second's file alone.
    #[test]
    fn an_approval_binds_the_exact_path_not_its_folded_key() {
        let (dir, engine, mut req) = preview_fixture();
        let cs = dir.path().join("cs");
        std::fs::create_dir(&cs).unwrap();
        #[cfg(windows)]
        let _ = std::process::Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&cs)
            .arg("enable")
            .output();
        let (first, second) = (cs.join("A"), cs.join("a"));
        std::fs::create_dir(&first).unwrap();
        // fsutil can refuse with exit code zero; a second folder made proves the two names are two folders.
        if let Err(e) = std::fs::create_dir(&second) {
            eprintln!("skipped: case-sensitive folders unavailable ({e})");
            return;
        }
        for folder in [&first, &second] {
            std::fs::write(folder.join("a.dds"), b"same foreign bytes").unwrap();
        }
        let (approved_path, run_path) = (first.join("a.dds"), second.join("a.dds"));
        assert_eq!(
            crate::publish::path_key(&approved_path),
            crate::publish::path_key(&run_path),
            "the fixture needs one folded key"
        );
        assert!(
            approved_path != run_path,
            "and two names (a filesystem that folds them is no fixture)"
        );
        req.output_root = second;
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        req.overwrite = approved(&[(&approved_path, b"same foreign bytes")]);
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "exact path");
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        let summary = engine.run(plan, &rep, &cancel).unwrap();
        assert_eq!(std::fs::read(&run_path).unwrap(), b"same foreign bytes");
        assert_eq!((summary.converted, summary.skipped), (0, 1), "{summary:?}");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        assert_eq!(summary.not_written[0].path, run_path);
        assert_eq!(summary.not_written[0].reason, NotWrittenReason::Unrecorded);
    }

    /// `a.dds` with the bytes `edited` on disk (recorded as written by a first export when `recorded`, else just
    /// there), approved as `approve`: the preview's verdict for it, then the run's summary on the same unchanged disk.
    fn preview_then_run(
        recorded: bool,
        approve: &[u8],
    ) -> (PreviewVerdict, BatchSummary, PathBuf, tempfile::TempDir) {
        let (dir, engine, mut req) = preview_fixture();
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "approval");
        let a = req.output_root.join("a.dds");
        if recorded {
            let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
            assert_eq!(engine.run(plan, &rep, &cancel).unwrap().converted, 1);
        } else {
            std::fs::create_dir_all(&req.output_root).unwrap();
        }
        std::fs::write(&a, b"edited").unwrap();
        req.overwrite = approved(&[(&a, approve)]);
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        let verdict = engine.currency_preview(&plan, &cancel).unwrap()["a.dds"];
        let summary = engine.run(plan, &rep, &cancel).unwrap();
        (verdict, summary, a, dir)
    }

    /// FS-C19: a recorded output edited since it was approved previews as kept, and the run keeps it for that reason;
    /// the same edit approved as it is previews and runs as a write.
    #[test]
    fn the_preview_shows_a_stale_approval_the_run_refuses() {
        let (verdict, summary, a, _dir) = preview_then_run(true, b"seen");
        assert_eq!(verdict, PreviewVerdict::ChangedSinceApproved);
        assert_eq!(std::fs::read(&a).unwrap(), b"edited");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        assert_eq!(
            summary.not_written[0].reason,
            NotWrittenReason::ChangedSinceApproved
        );
        let (verdict, summary, a, _dir) = preview_then_run(true, b"edited");
        assert_eq!(verdict, PreviewVerdict::WillWrite);
        assert!(std::fs::read(&a).unwrap() != b"edited");
        assert_eq!(summary.converted, 1, "{summary:?}");
    }

    /// FS-C19: an unrecorded output is not read by the preview, so an approved write is marked conditional; the run
    /// then reads it and keeps a stale one.
    #[test]
    fn the_preview_marks_an_unread_approved_write_conditional() {
        let (verdict, summary, a, _dir) = preview_then_run(false, b"seen");
        assert_eq!(verdict, PreviewVerdict::WillWriteIfUnchanged);
        assert_eq!(std::fs::read(&a).unwrap(), b"edited");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        assert_eq!(
            summary.not_written[0].reason,
            NotWrittenReason::ChangedSinceApproved
        );
        let (verdict, summary, _, _dir) = preview_then_run(false, b"edited");
        assert_eq!(verdict, PreviewVerdict::WillWriteIfUnchanged);
        assert_eq!(summary.converted, 1, "{summary:?}");
    }

    /// Review Minor: one batch keeps `a.dds` at classification (unrecorded)
    /// and `b.dds` at publication (a stale approval), and `batch_done` lists both once, in path order, each with its
    /// own reason.
    #[test]
    fn batch_done_lists_each_refusal_once_with_its_reason() {
        let (_dir, summary, events, out) = export_over(
            &["a", "b"],
            &[("a", b"a foreign"), ("b", b"edited")],
            OnExisting::IfChanged,
            |out| approved(&[(&out.join("b.dds"), b"seen")]),
        );
        assert_eq!(summary.not_written.len(), 2, "{summary:?}");
        let done = events
            .into_iter()
            .find(|e| matches!(e.kind, EventKind::BatchDone { .. }))
            .expect("batch_done");
        let value = serde_json::to_value(&done).unwrap();
        let listed = value
            .as_object()
            .and_then(|o| {
                o.values()
                    .find_map(|v| v.get("not_written"))
                    .or(o.get("not_written"))
            })
            .expect("not_written")
            .clone();
        let want = serde_json::json!([
            {"path": slash(&out.join("a.dds")), "reason": NotWrittenReason::Unrecorded.to_string()},
            {"path": slash(&out.join("b.dds")), "reason": NotWrittenReason::ChangedSinceApproved.to_string()},
        ]);
        assert_eq!(listed, want);
        assert_ne!(want[0]["reason"], want[1]["reason"]);
    }

    /// Review C1 setup: `a.dds` exported, then edited with its size and mtime kept, and its source changed. The
    /// rerun finds it stale without reading it, so only publication sees the edit. A third export runs under
    /// `scope(a.dds, the hash the rerun listed)`. Gives the rerun's and the third export's summaries, `a.dds` and the
    /// edited bytes.
    fn rerun_a_same_stamp_edit(
        scope: impl FnOnce(&Path, &str) -> OverwriteScope,
    ) -> (
        tempfile::TempDir,
        BatchSummary,
        BatchSummary,
        PathBuf,
        Vec<u8>,
    ) {
        let (dir, engine, mut req) = preview_fixture();
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "same stamp");
        let run = |req: &BatchRequest| {
            let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
            engine.run(plan, &rep, &cancel).unwrap()
        };
        assert_eq!(run(&req).converted, 1);
        let a = req.output_root.join("a.dds");
        let mut edited = std::fs::read(&a).unwrap();
        let mtime = std::fs::metadata(&a).unwrap().modified().unwrap();
        let last = edited.len() - 1;
        edited[last] ^= 0xff;
        std::fs::write(&a, &edited).unwrap();
        let f = std::fs::File::options().write(true).open(&a).unwrap();
        f.set_modified(mtime).unwrap();
        drop(f);
        change_source(&a);
        let listed = run(&req);
        let disk = listed
            .not_written
            .first()
            .and_then(|nw| nw.disk_sha256.clone())
            .unwrap_or_default();
        req.overwrite = scope(&a, &disk);
        let rerun = run(&req);
        (dir, listed, rerun, a, edited)
    }

    /// The rerun of [`rerun_a_same_stamp_edit`] lists `a.dds` as changed, with the edited bytes' hash.
    fn assert_listed_changed(listed: &BatchSummary, edited: &[u8]) {
        assert_eq!(listed.not_written.len(), 1, "{listed:?}");
        let nw = &listed.not_written[0];
        assert_eq!(nw.reason, NotWrittenReason::Changed);
        assert_eq!(nw.disk_sha256, Some(crate::publish::sha256_hex(edited)));
    }

    /// Review C1: an approval reaches a job whose verdict was `WillWrite` (a stale record, its edit found only at
    /// publication), not only the `ChangedExisting` and `UnknownExisting` ones.
    #[test]
    fn an_approval_reaches_a_job_the_verdict_called_stale() {
        let (_dir, listed, rerun, a, edited) = rerun_a_same_stamp_edit(|a, disk| {
            OverwriteScope::Approved(
                [(
                    crate::publish::path_key(a),
                    (a.to_path_buf(), disk.to_owned()),
                )]
                .into(),
            )
        });
        assert_listed_changed(&listed, &edited);
        assert_eq!((rerun.converted, rerun.skipped), (1, 0), "{rerun:?}");
        assert!(rerun.not_written.is_empty(), "{rerun:?}");
        assert!(std::fs::read(&a).unwrap() != edited, "written");
    }

    /// Review r2 I5: `Foreign` covers an output whose mismatch only publication found, so the rerun the list
    /// advertises writes it rather than listing it forever.
    #[test]
    fn foreign_scope_covers_a_mismatch_found_at_publication() {
        let (_dir, listed, rerun, a, edited) =
            rerun_a_same_stamp_edit(|_, _| OverwriteScope::Foreign);
        assert_listed_changed(&listed, &edited);
        assert_eq!((rerun.converted, rerun.skipped), (1, 0), "{rerun:?}");
        assert!(rerun.not_written.is_empty(), "{rerun:?}");
        assert!(std::fs::read(&a).unwrap() != edited, "written");
    }

    /// Note LY: `overwrite` and `skip` ignore the scope: a stale approval does not stop `overwrite` writing, and
    /// `Foreign` does not make `skip` write.
    #[test]
    fn overwrite_and_skip_ignore_the_overwrite_scope() {
        let (_dir, summary, _, out) =
            export_over(&["a"], &[("a", b"edited")], OnExisting::Overwrite, |out| {
                approved(&[(&out.join("a.dds"), b"seen")])
            });
        assert_eq!((summary.converted, summary.skipped), (1, 0), "{summary:?}");
        assert!(std::fs::read(out.join("a.dds")).unwrap() != b"edited");
        let (_dir, summary, _, out) =
            export_over(&["a"], &[("a", b"foreign")], OnExisting::Skip, |_| {
                OverwriteScope::Foreign
            });
        assert_eq!(
            (summary.converted, summary.skipped_intentional),
            (0, 1),
            "{summary:?}"
        );
        assert!(summary.not_written.is_empty(), "{summary:?}");
        assert_eq!(std::fs::read(out.join("a.dds")).unwrap(), b"foreign");
    }

    /// Note LY: the scope changes what the run writes, not the plan, so it is not part of the signature.
    #[test]
    fn the_overwrite_scope_is_not_part_of_the_signature() {
        let (_dir, _, req) = preview_fixture();
        for scope in [
            OverwriteScope::Foreign,
            OverwriteScope::Approved([("k".into(), ("p".into(), "v".into()))].into()),
        ] {
            let other = BatchRequest {
                overwrite: scope,
                ..req.clone()
            };
            assert_eq!(other.sig_without_files(), req.sig_without_files());
        }
    }

    /// Note LY: `batch_done` lists each file not written with its path, as `file_done` gives an output, and its
    /// reason; a run that kept nothing has no `not_written` key.
    #[test]
    fn batch_done_lists_what_was_not_written() {
        let done = |events: Vec<crate::events::EngineEvent>| {
            let e = events
                .into_iter()
                .find(|e| matches!(e.kind, EventKind::BatchDone { .. }))
                .expect("batch_done");
            serde_json::to_string(&e).unwrap()
        };
        let (_dir, _, events, out) =
            export_over(&["a"], &[("a", b"foreign")], OnExisting::IfChanged, |_| {
                OverwriteScope::None
            });
        let path = serde_json::to_string(&slash(&out.join("a.dds"))).unwrap();
        let want = format!(
            r#""not_written":[{{"path":{path},"reason":"exists, and Tessalith has no record of writing it"}}]"#
        );
        let line = done(events);
        assert!(line.contains(&want), "{line}");
        let (_dir, _, events, _) =
            export_over(&["a"], &[], OnExisting::IfChanged, |_| OverwriteScope::None);
        let line = done(events);
        assert!(!line.contains("not_written"), "{line}");
    }

    /// Note RD: the skip event of a kept output carries the summary's own refusal, hash included, to a sink in this
    /// process, and its JSON line does not.
    #[test]
    fn a_kept_outputs_event_carries_the_refusal_outside_its_json() {
        let (_dir, summary, events, _) =
            export_over(&["a"], &[("a", b"foreign")], OnExisting::IfChanged, |_| {
                OverwriteScope::None
            });
        let [kept] = &summary.not_written[..] else {
            panic!("{summary:?}");
        };
        assert_eq!(
            kept.disk_sha256,
            Some(crate::publish::sha256_hex(b"foreign"))
        );
        let carried: Vec<_> = events
            .iter()
            .filter_map(|e| match &e.kind {
                EventKind::FileSkipped {
                    not_written: Some(nw),
                    ..
                } => Some((&**nw, serde_json::to_value(e).unwrap())),
                _ => None,
            })
            .collect();
        let [(carried, json)] = &carried[..] else {
            panic!("{carried:?}");
        };
        assert_eq!(*carried, kept);
        assert_eq!(json["skip"], "unknown_existing");
        assert_eq!(json.get("not_written"), None);
    }

    /// Note LY: a recorded output another program holds open with no sharing cannot be read, so it is listed as
    /// unreadable under `OUT-CHANGED-EXISTING`, and the file is skipped, not failed.
    #[cfg(windows)]
    #[test]
    fn a_locked_output_is_listed_unreadable() {
        use std::os::windows::fs::OpenOptionsExt;
        let held = std::sync::Mutex::new(None);
        let (_dir, summary, events, a, first) = {
            let held = &held;
            rerun_a(
                |a| {
                    change_source(a);
                    let f = std::fs::File::options()
                        .read(true)
                        .share_mode(0)
                        .open(a)
                        .unwrap();
                    *held.lock().unwrap() = Some(f);
                },
                |_| {},
            )
        };
        drop(held);
        assert!(std::fs::read(&a).unwrap() == first, "kept");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        assert!(
            matches!(
                summary.not_written[0].reason,
                NotWrittenReason::Unreadable(_)
            ),
            "{summary:?}"
        );
        assert_eq!(
            (summary.converted, summary.skipped, summary.failed),
            (0, 1, 0)
        );
        assert!(events.iter().any(|e| matches!(
            &e.kind,
            EventKind::Warning(w) if w.code == Code::OutChangedExisting
        )));
    }

    /// Task 3 review Important: a recorded output another program locks after its first observation (here on
    /// `file_started`, while it is encoded) cannot be re-checked, and is listed as unreadable, never as changed.
    #[cfg(windows)]
    #[test]
    fn a_lock_taken_during_encoding_is_listed_unreadable() {
        use std::os::windows::fs::OpenOptionsExt;
        let held = Arc::new(Mutex::new(None));
        let h = held.clone();
        let (_dir, summary, _, a, first) = rerun_a(change_source, move |a| {
            let f = std::fs::File::options()
                .read(true)
                .share_mode(0)
                .open(a)
                .unwrap();
            *h.lock().unwrap() = Some(f);
        });
        drop(held.lock().unwrap().take().expect("locked on file_started"));
        assert!(std::fs::read(&a).unwrap() == first, "kept");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        assert!(
            matches!(
                summary.not_written[0].reason,
                NotWrittenReason::Unreadable(_)
            ),
            "{summary:?}"
        );
        assert_eq!(
            (summary.converted, summary.skipped, summary.failed),
            (0, 1, 0)
        );
    }

    /// `f` with the verdict's metadata query of `output` failing on this thread (`READY_STAT_DENIED`).
    fn with_ready_stat_denied<T>(output: &Path, f: impl FnOnce() -> T) -> T {
        READY_STAT_DENIED.with_borrow_mut(|d| d.push(output.to_path_buf()));
        let out = f();
        READY_STAT_DENIED.with_borrow_mut(|d| d.retain(|p| p != output));
        out
    }

    /// FS-C10 through the run: an unrecorded output whose metadata could not be read at its verdict keeps no-clobber
    /// through publication under `overwrite`, so a file there holding the very bytes the encode makes is kept and
    /// listed, never adopted and recorded.
    #[test]
    fn an_unknown_output_holding_equal_bytes_is_kept() {
        let (_dir, engine, mut req) = preview_fixture();
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "unknown");
        let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
        assert_eq!(engine.run(plan, &rep, &cancel).unwrap().converted, 1);
        let manifest = Manifest::at(&req.output_root);
        std::fs::remove_file(manifest.path()).unwrap();
        let a = req.output_root.join("a.dds");
        let bytes = std::fs::read(&a).unwrap();
        req.on_existing = OnExisting::Overwrite;
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        let summary = with_ready_stat_denied(&a, || engine.run(plan, &rep, &cancel).unwrap());
        assert_eq!(
            (summary.converted, summary.skipped, summary.failed),
            (0, 1, 0),
            "{summary:?}"
        );
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        let nw = &summary.not_written[0];
        assert_eq!((&nw.path, &nw.reason), (&a, &NotWrittenReason::Unrecorded));
        assert_eq!(nw.disk_sha256, Some(crate::publish::sha256_hex(&bytes)));
        assert!(manifest.read().unwrap().is_empty(), "no record");
    }

    /// Task 3 review minor: an output gone by the observation that would list it (the verdict's metadata query
    /// failed) is no phantom refusal: it is written no-clobber, from a first observation of absent.
    #[test]
    fn an_output_gone_by_its_observation_is_written() {
        let (_dir, engine, mut req) = preview_fixture();
        req.on_existing = OnExisting::IfChanged;
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        let a = req.output_root.join("a.dds");
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "gone");
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        let summary = with_ready_stat_denied(&a, || engine.run(plan, &rep, &cancel).unwrap());
        assert_eq!(
            (summary.converted, summary.skipped, summary.failed),
            (1, 0, 0),
            "{summary:?}"
        );
        assert!(summary.not_written.is_empty(), "{summary:?}");
        assert!(a.is_file());
    }

    /// FS-C86 through a DDS run: the verdict's metadata query fails and the approved file is gone; the run refuses it
    /// (FS-C82) instead of creating it. A pin: the run reads an unrecorded unknown output again and goes on from
    /// `Absent`, which keeps the approval.
    #[test]
    fn an_approved_output_gone_after_an_unknown_verdict_is_not_created() {
        let (_dir, engine, mut req) = preview_fixture();
        req.on_existing = OnExisting::IfChanged;
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        let a = req.output_root.join("a.dds");
        req.overwrite = approved(&[(&a, b"a foreign")]);
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "gone");
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        let summary = with_ready_stat_denied(&a, || engine.run(plan, &rep, &cancel).unwrap());
        assert_eq!(summary.converted, 0, "{summary:?}");
        assert_eq!(summary.not_written.len(), 1, "{summary:?}");
        let nw = &summary.not_written[0];
        assert_eq!(
            (&nw.path, &nw.reason),
            (&a, &NotWrittenReason::ChangedSinceApproved)
        );
        assert!(!a.exists());
    }

    /// FS-C86: the claim a worker builds (DDS `run_one`, Also's copies) keeps the path's approval when the metadata
    /// query failed (`Presence::Unknown`, which Also's copies carry to the worker), so publishing it to a path the
    /// worker observes absent refuses (FS-C82) instead of creating.
    #[test]
    fn an_unknown_presence_keeps_the_approval_so_a_gone_file_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.dds");
        let spec = claim_spec(None, Presence::Unknown, None, false, Some("seen"), || {
            observe(&p)
        });
        assert_eq!(spec.approved_sha256.as_deref(), Some("seen"));
        match crate::publish::publish(&p, b"ours", &spec.claim(), spec.first.clone()).unwrap() {
            crate::publish::Outcome::NotWritten(nw) => {
                assert_eq!(nw.reason, NotWrittenReason::ChangedSinceApproved);
            }
            other => panic!("created: {other:?}"),
        }
        assert!(!p.exists());
    }

    /// FS-C3 with an empty manifest: a folder at an unrecorded output is never judged, under `if-changed` and
    /// `reencode` too. The preview says it is written, and the run's write fails, as for a recorded one; nothing is
    /// listed.
    #[test]
    fn an_unrecorded_folder_at_an_output_fails_the_write() {
        use crate::events::VecSink;
        for mode in [OnExisting::IfChanged, OnExisting::Reencode] {
            let (_dir, engine, mut req) = preview_fixture();
            req.on_existing = mode;
            req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
            let a = req.output_root.join("a.dds");
            std::fs::create_dir_all(&a).unwrap();
            let cancel = CancelToken::default();
            let sink = Arc::new(VecSink::default());
            let rep = Reporter::new(sink.clone(), "folder");
            let plan = engine.plan(req, &rep, &cancel).unwrap();
            assert_eq!(
                engine.currency_preview(&plan, &cancel).unwrap(),
                [("a.dds".into(), PreviewVerdict::WillWrite)].into(),
                "{mode:?}"
            );
            sink.take();
            let summary = engine.run(plan, &rep, &cancel).unwrap();
            assert_eq!(
                (summary.converted, summary.skipped, summary.failed),
                (0, 0, 1),
                "{mode:?}: {summary:?}"
            );
            assert!(summary.not_written.is_empty(), "{mode:?}: {summary:?}");
            let stages: Vec<_> = sink
                .take()
                .into_iter()
                .filter_map(|e| match e.kind {
                    EventKind::FileFailed { stage, .. } => Some(stage),
                    _ => None,
                })
                .collect();
            assert_eq!(stages, [Stage::Write], "{mode:?}");
            assert!(a.is_dir());
        }
    }

    /// FS-C14: the first observation of an output classification did not read (same stamp, source changed) is made at
    /// the start of its job on the worker pool, so the run's calling thread hashes nothing.
    #[test]
    fn a_queued_output_is_observed_on_the_worker_pool() {
        let before = crate::publish::hashes_on_this_thread();
        let (_dir, summary, _, _, _) = rerun_a(change_source, |_| {});
        assert_eq!(summary.converted, 1, "{summary:?}");
        assert_eq!(
            crate::publish::hashes_on_this_thread() - before,
            0,
            "hashed on the calling thread"
        );
    }

    /// Spec C4: cleanup after a failure removes only a file this run created, and only while its bytes are the ones
    /// written; a replaced output (a complete one, the old one already gone) and an adopted one are left alone.
    #[test]
    fn cleanup_removes_a_created_file_only() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.dds");
        let ours = crate::publish::sha256_hex(b"ours");
        std::fs::write(&p, b"ours").unwrap();
        let r = cleanup_after_failure(&p, Some((&Written::Created, &ours))).unwrap();
        assert!(!p.exists(), "{r:?}");
        std::fs::write(&p, b"foreign").unwrap();
        cleanup_after_failure(&p, Some((&Written::Created, &ours))).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"foreign");
        std::fs::write(&p, b"ours").unwrap();
        for kind in [Written::Replaced, Written::Adopted] {
            cleanup_after_failure(&p, Some((&kind, &ours))).unwrap();
            assert_eq!(std::fs::read(&p).unwrap(), b"ours", "{kind:?}");
        }
    }

    /// Review r2 C2: a created output that is no longer the bytes written, whose name is taken again while cleanup
    /// holds it aside, is kept under a new name, which cleanup returns for the failure message.
    #[test]
    fn cleanup_names_a_kept_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.dds");
        std::fs::write(&p, b"replaced").unwrap();
        let again = p.clone();
        let _hook = crate::publish::on_after_aside(&p, move || {
            std::fs::write(&again, b"retaken").unwrap();
        });
        let ours = crate::publish::sha256_hex(b"ours");
        let r = cleanup_after_failure(&p, Some((&Written::Created, &ours))).unwrap();
        let kept = r.as_ref().and_then(Removed::retained).expect("a kept path");
        assert!(matches!(r, Some(Removed::KeptAs(_))), "{r:?}");
        assert_eq!(std::fs::read(kept).unwrap(), b"replaced");
        assert_eq!(std::fs::read(&p).unwrap(), b"retaken");
    }

    /// Review r2 C2, r3 I1: the failure message names what cleanup kept, and where; a removed or absent file adds
    /// nothing.
    #[test]
    fn the_failure_names_what_cleanup_kept() {
        let at = |p: &str| PathBuf::from(p);
        let created = Some(Written::Created);
        let cases = [
            (
                Some(Written::Replaced),
                Ok(None),
                "; the new file is kept without a record",
            ),
            (
                created,
                Ok(Some(Removed::KeptAs(at("o/a.dds.kept-1")))),
                "; a different file was found there and kept as o/a.dds.kept-1",
            ),
            (
                created,
                Ok(Some(Removed::Unreadable {
                    kept_at: at("o/.sdc-del-0.tmp"),
                    error: "denied".into(),
                })),
                "; it could not be read and was kept at o/.sdc-del-0.tmp",
            ),
            (
                created,
                Err(std::io::Error::other("o/a.dds: busy")),
                "; it could not be removed (o/a.dds: busy)",
            ),
            (created, Ok(Some(Removed::Removed)), ""),
            (created, Ok(Some(Removed::Different)), ""),
            (None, Ok(None), ""),
        ];
        for (kind, cleanup, want) in cases {
            assert_eq!(kept_note(kind, cleanup), want, "{kind:?}");
        }
    }

    fn entry(sha256: Option<&str>, stamp: Option<SourceStamp>) -> ManifestEntry {
        ManifestEntry {
            schema: 2,
            output: "a.dds".into(),
            source_sha256: String::new(),
            sources: vec![],
            profile_sha256: String::new(),
            engine_version: String::new(),
            encode_version: None,
            encoders: None,
            preset: None,
            bc1_model: None,
            rdo: None,
            output_stamp: stamp,
            output_sha256: sha256.map(Into::into),
            copied_from: None,
            raw: Value::Null,
            raw_line: Box::default(),
        }
    }

    /// Spec §3.2 and FS-C10: a recorded output vouches by its hash (by its stamp only without one, P1), `overwrite`
    /// makes a present file ours, an approval is carried (Note LY), and the first observation is classification's when
    /// it made one. An output whose metadata or bytes could not be read gets neither the record nor `any`, even under
    /// `overwrite`; it keeps its approval (FS-C86), which under `no_clobber` can only refuse.
    #[test]
    fn the_claim_follows_the_record_the_mode_and_what_was_seen() {
        let stamp = Some(SourceStamp {
            size: 4,
            mtime_ns: 9,
        });
        let seen = || Observation::Present {
            sha256: "seen".into(),
        };
        let unreachable = || -> Observation { panic!("classification observed it") };
        let hashed = entry(Some("ab"), stamp);
        let ours = Ownership::Ours { observed: seen() };
        let got = claim_spec(
            Some(&hashed),
            Presence::Present,
            Some(ours),
            true,
            None,
            unreachable,
        );
        let want = ClaimSpec {
            recorded_sha256: Some("ab".into()),
            legacy_stamp: None,
            approved_sha256: None,
            any: true,
            no_clobber: false,
            first: Some(seen()),
        };
        assert_eq!(got, want, "a hashed record; overwrite");
        let legacy = entry(None, stamp);
        let got = claim_spec(
            Some(&legacy),
            Presence::Present,
            None,
            false,
            Some("seen"),
            seen,
        );
        assert_eq!(
            (got.recorded_sha256, got.legacy_stamp, got.any, got.first),
            (None, stamp, false, Some(seen())),
            "a stamp-only record, observed when queued"
        );
        assert_eq!(
            got.approved_sha256.as_deref(),
            Some("seen"),
            "an approval is carried beside the record (Note LY)"
        );
        let got = claim_spec(None, Presence::Absent, None, true, None, unreachable);
        assert_eq!(
            (got.any, got.first),
            (false, Some(Observation::Absent)),
            "absent"
        );
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        // FS-C86: the approval stays; under `no_clobber` it can only refuse.
        let unknown = ClaimSpec {
            no_clobber: true,
            approved_sha256: Some("seen".into()),
            first: Some(Observation::Unreadable(denied.to_string())),
            ..ClaimSpec::default()
        };
        let got = claim_spec(
            Some(&hashed),
            Presence::Present,
            Some(unreadable(&denied)),
            true,
            Some("seen"),
            unreachable,
        );
        assert_eq!(
            got, unknown,
            "a recorded output whose metadata failed: no record or `any`, the approval kept"
        );
        let got = claim_spec(None, Presence::Unknown, None, true, None, seen);
        assert_eq!(
            (got.any, got.no_clobber, got.first),
            (false, true, Some(seen())),
            "an unrecorded output whose metadata failed"
        );
    }

    /// Review r3 I1: the run learns a write's kind before the manifest append, so an append that panics still cleans
    /// up by kind: the created `a.dds` is removed, the replaced `b.dds` keeps its new bytes and says so.
    #[test]
    fn a_panicking_append_still_cleans_up_a_created_output() {
        use crate::events::VecSink;
        let (_dir, engine, req) = preview_fixture();
        let cancel = CancelToken::default();
        let quiet = Reporter::new(Arc::new(VecSink::default()), "first");
        let plan = engine.plan(req.clone(), &quiet, &cancel).unwrap();
        assert_eq!(engine.run(plan, &quiet, &cancel).unwrap().converted, 3);
        let (a, b) = (req.output_root.join("a.dds"), req.output_root.join("b.dds"));
        let old_b = std::fs::read(&b).unwrap();
        std::fs::remove_file(&a).unwrap();
        image::RgbImage::from_pixel(32, 32, image::Rgb([12, 55, 92]))
            .save(req.inputs[0].join("b.png"))
            .unwrap();
        struct Unlist(Vec<PathBuf>);
        impl Drop for Unlist {
            fn drop(&mut self) {
                crate::pipeline::PANIC_ON_APPEND
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .retain(|p| !self.0.contains(p));
            }
        }
        let _unlist = Unlist(vec![a.clone(), b.clone()]);
        crate::pipeline::PANIC_ON_APPEND
            .lock()
            .unwrap()
            .extend([a.clone(), b.clone()]);
        let sink = Arc::new(VecSink::default());
        let rep = Reporter::new(sink.clone(), "second");
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        let summary = engine.run(plan, &rep, &cancel).unwrap();
        assert_eq!((summary.converted, summary.failed), (0, 2), "{summary:?}");
        assert!(!a.exists(), "the created output is removed");
        let new_b = std::fs::read(&b).expect("the replaced output is kept");
        assert_ne!(new_b, old_b);
        let failed: BTreeMap<_, _> = sink
            .take()
            .into_iter()
            .filter_map(|e| match e.kind {
                EventKind::FileFailed { error, .. } => Some((e.job.unwrap(), error)),
                _ => None,
            })
            .collect();
        assert!(
            failed["b.dds"].ends_with("; the new file is kept without a record"),
            "{failed:?}"
        );
        assert!(!failed["a.dds"].contains("kept"), "{failed:?}");
    }

    /// Note RE: a copy that fails after its publication is cleaned up as an encode is, and the old file stays.
    #[test]
    fn a_copy_whose_append_fails_removes_only_the_new_file() {
        use crate::events::VecSink;
        let (_dir, engine, mut req) = preview_fixture();
        req.accept = AcceptSuggestions::High;
        let cancel = CancelToken::default();
        let sink = Arc::new(VecSink::default());
        let rep = Reporter::new(sink.clone(), "run");
        let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
        assert_eq!(engine.run(plan, &rep, &cancel).unwrap().converted, 3);
        let input = |name: &str| req.inputs[0].join(name);
        std::fs::rename(input("a.png"), input("head.png")).unwrap();
        let (a, head) = (
            req.output_root.join("a.dds"),
            req.output_root.join("head.dds"),
        );
        let old = std::fs::read(&a).unwrap();
        let fails = &crate::pipeline::PANIC_ON_APPEND;
        fails.lock().unwrap().push(head.clone());
        sink.take();
        let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
        let failed = engine.run(plan, &rep, &cancel).unwrap();
        fails.lock().unwrap().retain(|p| *p != head);
        assert_eq!((failed.converted, failed.failed), (0, 1), "{failed:?}");
        let compressed = |e: &crate::events::EngineEvent| {
            matches!(
                e.kind,
                EventKind::Progress {
                    stage: Stage::Compress,
                    ..
                }
            )
        };
        assert!(!sink.take().iter().any(compressed), "it was a copy");
        assert!(!head.exists());
        assert!(std::fs::read(&a).unwrap() == old);
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        let again = engine.run(plan, &rep, &cancel).unwrap();
        assert_eq!((again.converted, again.copied), (1, 1), "{again:?}");
    }

    struct OnEvent<F>(F);

    impl<F: Fn(&crate::events::EngineEvent) + Send + Sync> crate::events::EventSink for OnEvent<F> {
        fn emit(&self, event: &crate::events::EngineEvent) {
            self.0(event);
        }
    }

    #[test]
    fn cancelled_ready_outputs_skip_the_existence_check() {
        let (_dir, engine, req) = preview_fixture();
        std::fs::create_dir(&req.output_root).unwrap();
        std::fs::write(req.output_root.join("a.dds"), b"foreign bytes").unwrap();
        let cancel = CancelToken::default();
        let token = cancel.clone();
        let rep = Reporter::new(
            Arc::new(OnEvent(move |e: &crate::events::EngineEvent| {
                if e.job.as_deref() == Some("a.dds")
                    && matches!(e.kind, EventKind::FileSkipped { .. })
                {
                    token.cancel();
                }
            })),
            "cancel",
        );
        let remaining = ["b.png", "c.png"].map(|name| req.inputs[0].join(name));
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        READY_EXISTENCE_CHECKS.set(0);
        let summary = engine.run(plan, &rep, &cancel).unwrap();
        assert_eq!(summary.cancelled, remaining);
        assert_eq!(READY_EXISTENCE_CHECKS.get(), 1, "only a.dds was checked");
    }

    #[test]
    fn currency_preview_protects_an_unrecorded_dds() {
        let (_dir, engine, mut req) = preview_fixture();
        let cancel = CancelToken::default();
        let sink = Arc::new(crate::events::VecSink::default());
        let rep = Reporter::new(sink.clone(), "preview");
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        std::fs::create_dir(&req.output_root).unwrap();
        let path = req.output_root.join("a.dds");
        std::fs::write(&path, b"foreign bytes").unwrap();
        for mode in [OnExisting::IfChanged, OnExisting::Reencode] {
            req.on_existing = mode;
            let mut plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
            for (policy, want) in [
                (mode, PreviewVerdict::UnknownExisting),
                (OnExisting::Skip, PreviewVerdict::OnExistingSkip),
                (OnExisting::Overwrite, PreviewVerdict::WillWrite),
            ] {
                plan.request.on_existing = policy;
                assert_eq!(
                    engine.currency_preview(&plan, &cancel).unwrap(),
                    [("a.dds".into(), want)].into()
                );
            }
            plan.request.on_existing = mode;
            let summary = engine.run(plan, &rep, &cancel).unwrap();
            assert_eq!(
                (
                    summary.converted,
                    summary.skipped,
                    summary.skipped_intentional
                ),
                (0, 1, 0)
            );
            let protected: Vec<_> = sink
                .take()
                .into_iter()
                .filter(|e| {
                    matches!(
                        e.kind,
                        EventKind::FileSkipped {
                            kind: SkipKind::UnknownExisting,
                            ..
                        }
                    )
                })
                .map(|e| e.job.unwrap())
                .collect();
            assert_eq!(protected, ["a.dds"]);
            assert_eq!(std::fs::read(&path).unwrap(), b"foreign bytes");
        }
    }

    /// Note LY (spec C5): Review's preview knows a hand-replaced recorded output is not ours before anything runs, as
    /// the run does.
    #[test]
    fn currency_preview_names_a_replaced_recorded_output() {
        let (_dir, engine, mut req) = preview_fixture();
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "preview");
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
        assert_eq!(engine.run(plan, &rep, &cancel).unwrap().converted, 1);
        std::fs::write(req.output_root.join("a.dds"), b"replaced by hand").unwrap();
        let mut plan = engine.plan(req, &rep, &cancel).unwrap();
        for (policy, want) in [
            (OnExisting::IfChanged, PreviewVerdict::ChangedExisting),
            (OnExisting::Reencode, PreviewVerdict::ChangedExisting),
            (OnExisting::Skip, PreviewVerdict::OnExistingSkip),
            (OnExisting::Overwrite, PreviewVerdict::WillWrite),
        ] {
            plan.request.on_existing = policy;
            assert_eq!(
                engine.currency_preview(&plan, &cancel).unwrap(),
                [("a.dds".into(), want)].into(),
                "{policy:?}"
            );
        }
    }

    /// Runs the preview fixture once, deletes `b.dds`, then runs it again with `appear(b.dds)` called on `a.dds`'s
    /// skip: `a.dds` is current, so that comes after classification and before `b.dds`'s verdict. Gives the first and
    /// second summaries, the second run's warnings with `OUT-CHANGED-EXISTING`, and `b.dds`'s path.
    fn run_with_b_appearing(
        appear: impl Fn(&Path) + Send + Sync + 'static,
    ) -> (
        tempfile::TempDir,
        BatchSummary,
        BatchSummary,
        Vec<String>,
        PathBuf,
    ) {
        run_with_b_changing(|b| std::fs::remove_file(b).unwrap(), appear)
    }

    /// [`run_with_b_appearing`] with `setup(b.dds)` in place of the deletion.
    fn run_with_b_changing(
        setup: impl FnOnce(&Path),
        appear: impl Fn(&Path) + Send + Sync + 'static,
    ) -> (
        tempfile::TempDir,
        BatchSummary,
        BatchSummary,
        Vec<String>,
        PathBuf,
    ) {
        use crate::events::{EventSink, VecSink};
        let (dir, engine, req) = preview_fixture();
        let cancel = CancelToken::default();
        let quiet = Reporter::new(Arc::new(VecSink::default()), "first");
        let plan = engine.plan(req.clone(), &quiet, &cancel).unwrap();
        let first = engine.run(plan, &quiet, &cancel).unwrap();
        assert_eq!(first.converted, 3);
        let b = req.output_root.join("b.dds");
        setup(&b);
        let dest = b.clone();
        let events = Arc::new(VecSink::default());
        let log = events.clone();
        let rep = Reporter::new(
            Arc::new(OnEvent(move |e: &crate::events::EngineEvent| {
                if e.job.as_deref() == Some("a.dds")
                    && matches!(e.kind, EventKind::FileSkipped { .. })
                {
                    appear(&dest);
                }
                log.emit(e);
            })),
            "appears",
        );
        let plan = engine.plan(req, &quiet, &cancel).unwrap();
        let second = engine.run(plan, &rep, &cancel).unwrap();
        let kept = events
            .take()
            .into_iter()
            .filter_map(|e| match e.kind {
                EventKind::Warning(w) if w.code == Code::OutChangedExisting => Some(w.message),
                _ => None,
            })
            .collect();
        (dir, first, second, kept, b)
    }

    /// Note LY (review C1): a recorded output absent at classification but there by its verdict is judged then, so a
    /// foreign file that appeared meanwhile is kept and named once, never written over.
    #[test]
    fn a_recorded_output_that_appears_after_classification_is_judged() {
        let (_dir, first, summary, kept, b) =
            run_with_b_appearing(|b| std::fs::write(b, b"foreign bytes").unwrap());
        assert_eq!(
            (summary.converted, summary.up_to_date, summary.skipped),
            (0, 2, first.skipped + 1)
        );
        assert_eq!(std::fs::read(&b).unwrap(), b"foreign bytes");
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert!(
            kept[0].ends_with("b.dds: appeared during the export; kept"),
            "{kept:?}"
        );
    }

    /// FS-C3: a folder that appears there instead is not judged, as one found at classification is not: the write
    /// fails.
    #[test]
    fn a_folder_that_appears_at_a_recorded_output_is_not_judged() {
        let (_dir, first, summary, kept, b) =
            run_with_b_appearing(|b| std::fs::create_dir(b).unwrap());
        assert_eq!(
            (summary.converted, summary.failed, summary.skipped),
            (0, 1, first.skipped)
        );
        assert!(b.is_dir());
        assert!(kept.is_empty(), "{kept:?}");
    }

    /// Removes the hash from every record in `root`'s manifest, leaving records of the stamp-only (P1) shape.
    fn strip_hashes(root: &Path) {
        let m = Manifest::at(root);
        let lines: String = std::fs::read_to_string(m.path())
            .unwrap()
            .lines()
            .map(|l| {
                let mut v: Value = serde_json::from_str(l).unwrap();
                assert!(v.as_object_mut().unwrap().remove("output_sha256").is_some());
                format!("{v}\n")
            })
            .collect();
        std::fs::write(m.path(), lines).unwrap();
    }

    /// Strips the hashes, then moves `b.dds` aside (a rename keeps its size and mtime) to bring it back at its verdict.
    fn strip_and_move_aside(b: &Path) {
        strip_hashes(b.parent().unwrap());
        std::fs::rename(b, b.with_extension("away")).unwrap();
    }

    /// P1 (Task 2 review r2): a stamp-only output moved away before classification and back before its verdict still
    /// has the size and mtime its record holds, so it is ours as classification would find it: `if-changed` keeps it
    /// as up to date, with no warning.
    #[test]
    fn a_restored_stamp_only_output_is_up_to_date() {
        let (_dir, first, summary, kept, b) = run_with_b_changing(strip_and_move_aside, |b| {
            std::fs::rename(b.with_extension("away"), b).unwrap()
        });
        assert_eq!(
            (summary.converted, summary.up_to_date, summary.skipped),
            (0, 3, first.skipped)
        );
        assert!(kept.is_empty(), "{kept:?}");
        assert!(b.is_file());
    }

    /// The control: brought back with a later mtime, the stamp-only record no longer vouches for it, so it is kept and
    /// named as having appeared.
    #[test]
    fn a_restored_stamp_only_output_with_a_later_mtime_is_kept() {
        let (_dir, first, summary, kept, _b) = run_with_b_changing(strip_and_move_aside, |b| {
            std::fs::rename(b.with_extension("away"), b).unwrap();
            let f = std::fs::File::options().write(true).open(b).unwrap();
            let later =
                f.metadata().unwrap().modified().unwrap() + std::time::Duration::from_secs(10);
            f.set_modified(later).unwrap();
        });
        assert_eq!(
            (summary.converted, summary.up_to_date, summary.skipped),
            (0, 2, first.skipped + 1)
        );
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert!(
            kept[0].ends_with("b.dds: appeared during the export; kept"),
            "{kept:?}"
        );
    }

    /// FS-C3 (Task 2 review r2): a folder seen at the verdict is never judged, whatever classification found there, so
    /// neither an unreadable verdict nor a current one carries over: it is written, and the write fails.
    #[test]
    fn a_folder_at_the_verdict_drops_what_classification_found() {
        let (_dir, engine, req) = preview_fixture();
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "folder");
        let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
        assert_eq!(engine.run(plan, &rep, &cancel).unwrap().converted, 3);
        let plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
        let existing = Manifest::at(&req.output_root).read().unwrap();
        let job = plan
            .ready_jobs()
            .find(|j| j.output.ends_with("b.dds"))
            .unwrap();
        std::fs::remove_file(&job.output).unwrap();
        std::fs::create_dir(&job.output).unwrap();
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let encoders = EncoderVersions::current(Bc7Route::Std);
        let bc6h = Bc6hMaxNames::current();
        let got: Vec<_> = [
            (Look::Judged(unreadable(&denied)), Currency::Stale),
            (Look::Unread, Currency::Current),
        ]
        .into_iter()
        .map(|(look, currency)| {
            let record = output_record(&existing, &req.output_root, &job.output);
            let (presence, recorded, ownership) = at_verdict(
                job,
                &plan.request,
                &encoders,
                &bc6h,
                record,
                Some(currency),
                Some(look),
            );
            let verdict = ready_verdict(
                plan.request.on_existing,
                presence != Presence::Absent,
                recorded,
                ownership.as_ref(),
            );
            (presence, recorded, ownership.is_some(), verdict)
        })
        .collect();
        let written = (
            Presence::Present,
            Some(Currency::Stale),
            false,
            PreviewVerdict::WillWrite,
        );
        assert_eq!(got, [written; 2]);
    }

    #[test]
    fn currency_preview_counts_a_doubly_kept_output_once() {
        let (_dir, engine, mut req) = preview_fixture();
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "preview");
        req.write_only = Some([crate::sets::set_key(&req.output_root, "a")].into());
        let mut plan = engine.plan(req.clone(), &rep, &cancel).unwrap();
        for job in &mut plan.jobs {
            job.profile.encoder.effort = Effort::Default;
        }
        assert_eq!(engine.run(plan, &rep, &cancel).unwrap().converted, 1);
        let manifest = Manifest::at(&req.output_root);
        let mut record: Value =
            serde_json::from_slice(&std::fs::read(manifest.path()).unwrap()).unwrap();
        record["encode_version"] = "0.9.0".into();
        std::fs::write(manifest.path(), serde_json::to_vec(&record).unwrap()).unwrap();
        let mut plan = engine.plan(req, &rep, &cancel).unwrap();
        for job in &mut plan.jobs {
            job.profile.encoder.effort = Effort::Fast;
        }
        let kept = PreviewVerdict::Kept {
            older_encode: true,
            lower_target: true,
        };
        assert_eq!(
            engine.currency_preview(&plan, &cancel).unwrap(),
            [("a.dds".into(), kept)].into()
        );
        plan.request.ev = EvScope::All;
        assert_eq!(
            engine.currency_preview(&plan, &cancel).unwrap(),
            [("a.dds".into(), PreviewVerdict::WillWrite)].into()
        );
    }

    #[test]
    fn currency_preview_returns_an_error_when_cancelled() {
        let (_dir, engine, req) = preview_fixture();
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "preview");
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        cancel.cancel();
        assert!(engine.currency_preview(&plan, &cancel).is_err());
    }

    #[test]
    fn currency_preview_returns_an_error_for_an_unreadable_manifest() {
        let (_dir, engine, req) = preview_fixture();
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(crate::events::VecSink::default()), "preview");
        let manifest = Manifest::at(&req.output_root);
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        std::fs::create_dir_all(manifest.path()).unwrap();
        assert!(engine.currency_preview(&plan, &cancel).is_err());
    }

    /// Note JA (carry 13, review M2/I2, ruling O2 kept): the owner's if-changed rule, one good BC7 diffuse record and
    /// its variants. Each row gives the verdict without and with `--ev` covering the output.
    #[test]
    fn bc6h_admission_counts_the_reference_for_each_eligible_mip() {
        let mut p = PresetRegistry::builtin()
            .unwrap()
            .profile("cs-max", Target::Cs, Subtype::Diffuse)
            .unwrap();
        p.format = Format::Bc6hUf16;
        p.encoder.effort = Effort::Max;
        p.color.content = crate::config::ColorContent::Srgb;
        p.mips.levels = crate::config::MipLevels::Count(3);
        assert_eq!(bc6h_reference_bytes(&p, 9, 5), 12 * (45 + 8 + 2));
        p.encoder.effort = Effort::Default;
        assert_eq!(bc6h_reference_bytes(&p, 9, 5), 0);
        p.encoder.effort = Effort::Max;
        p.color.content = crate::config::ColorContent::Linear;
        assert_eq!(bc6h_reference_bytes(&p, 9, 5), 0);
    }

    #[test]
    fn effort_ranks_follow_the_four_rungs_for_both_codecs() {
        let efforts = [
            Effort::Ultrafast,
            Effort::Fast,
            Effort::Default,
            Effort::Max,
        ];
        for f in [Format::Bc7, Format::Bc6hUf16] {
            assert_eq!(
                efforts.map(|effort| effort_rank(f, effort)),
                [Some(0), Some(1), Some(2), Some(3)]
            );
        }
        assert_eq!(
            efforts.map(|effort| effort_rank(Format::Bc1, effort)),
            [None; 4]
        );
    }

    #[test]
    fn currency_follows_the_owners_rule() {
        use crate::manifest::MANIFEST_SCHEMA;
        use Currency::{Current, Kept, Stale};
        const ENC: Currency = Kept {
            older_encode: true,
            lower_target: false,
        };
        const TGT: Currency = Kept {
            older_encode: false,
            lower_target: true,
        };
        const BOTH: Currency = Kept {
            older_encode: true,
            lower_target: true,
        };
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("rock.png");
        std::fs::write(&src, b"source bytes").unwrap();
        let reg = PresetRegistry::builtin().unwrap();
        let job0 = ResolvedJob::ready_job(
            src.clone(),
            d.path().join("rock.dds"),
            "rock",
            "x/rock",
            reg.base_profile(Target::Cs, Subtype::Diffuse),
        );
        assert_eq!(job0.profile.format, Format::Bc7);
        std::fs::write(&job0.output, b"dds").unwrap();
        let enc = EncoderVersions::current(Bc7Route::Std);
        // The record the run writes for `job` when the profile was `job`'s edited by `rec`.
        let entry = |job: &ResolvedJob, rec: &dyn Fn(&mut Profile)| {
            let mut p = job.profile.clone();
            rec(&mut p);
            ManifestEntry {
                schema: MANIFEST_SCHEMA,
                output: "rock.dds".into(),
                source_sha256: sha256_file(&src).unwrap(),
                sources: vec![],
                profile_sha256: profile_sha256(&p).unwrap(),
                engine_version: ENGINE_VERSION.into(),
                encode_version: Some(crate::manifest::encode_version(job.profile.subtype).into()),
                // The job's route (`pdm` for the complex material rows, Note NL4).
                encoders: Some(EncoderVersions::current(crate::encode::route(job))),
                preset: PresetRef::for_preset(&reg, "cs-quality", None),
                bc1_model: Some(BC1_ENCODE_ID.into()),
                rdo: None,
                output_stamp: SourceStamp::of(&job.output),
                output_sha256: None,
                copied_from: None,
                raw: serde_json::json!({
                    "validation": { "passed": true, "levels": 7 },
                    "profile": p,
                }),
                raw_line: Box::default(),
            }
        };
        type Edit<'a, T> = &'a dyn Fn(&mut T);
        let same: Edit<Profile> = &|_| {};
        let as_is: Edit<ManifestEntry> = &|_| {};
        let mut rows: Vec<(String, ResolvedJob, ManifestEntry, [Currency; 2])> = vec![];
        let mut row = |what: &str,
                       job: Edit<Profile>,
                       rec: Edit<Profile>,
                       edit: Edit<ManifestEntry>,
                       want: [Currency; 2]| {
            let mut j = job0.clone();
            job(&mut j.profile);
            let mut e = entry(&j, rec);
            edit(&mut e);
            rows.push((what.to_string(), j, e, want));
        };
        let fmt = |f: Format| move |p: &mut Profile| p.format = f;
        let effort = |x: Effort| move |p: &mut Profile| p.encoder.effort = x;
        let radius = |r: SearchRadius| move |p: &mut Profile| p.encoder.bc45_search_radius = r;
        let search = |s: Bc1Search| move |p: &mut Profile| p.encoder.bc1_search = s;
        let both = |a: &dyn Fn(&mut Profile), b: &dyn Fn(&mut Profile), p: &mut Profile| {
            a(p);
            b(p)
        };
        let ev = |v: &'static str| move |e: &mut ManifestEntry| e.encode_version = Some(v.into());

        row("matching record", same, same, as_is, [Current, Current]);
        row(
            "other engine_version",
            same,
            same,
            &|e| e.engine_version = "0.0.0".into(),
            [Current, Current],
        );
        for v in ["0.9.0", "1.0.0", "1.1.0"] {
            row(
                &format!("no encode_version, engine {v}"),
                same,
                same,
                &|e| {
                    e.encode_version = None;
                    e.engine_version = v.into()
                },
                [Stale, Stale],
            );
        }
        row(
            "no encoders",
            same,
            same,
            &|e| e.encoders = None,
            [Stale, Stale],
        );
        row(
            "no preset",
            same,
            same,
            &|e| e.preset = None,
            [Stale, Stale],
        );
        row(
            "newer schema",
            same,
            same,
            &|e| e.schema = MANIFEST_SCHEMA + 1,
            [Stale, Stale],
        );
        for v in ["2.5.0", "99.0.0", "0.9.0"] {
            row(
                &format!("encode_version {v}"),
                same,
                same,
                &ev(v),
                [ENC, Stale],
            );
        }
        row("empty encode_version", same, same, &ev(""), [Stale, Stale]);
        // The ISPC compiler builds only the bc7e (BC7) and ISPC TC (BC6H) objects; other formats ignore the tag (Note LU).
        for f in [
            Format::Bc1,
            Format::Bc3,
            Format::Bc4,
            Format::Bc5,
            Format::Bc6hUf16,
            Format::Bc7,
            Format::Rgba8,
        ] {
            let want = match f {
                Format::Bc6hUf16 | Format::Bc7 => [ENC, Stale],
                _ => [Current, Current],
            };
            row(
                &format!("{f:?} other ispc"),
                &fmt(f),
                same,
                &|e| e.encoders.as_mut().unwrap().ispc = "1.0.0".into(),
                want,
            );
            // A missing value cannot parse (the field has no serde default), so an empty one stands for it.
            row(
                &format!("{f:?} empty ispc"),
                &fmt(f),
                same,
                &|e| e.encoders.as_mut().unwrap().ispc = String::new(),
                want,
            );
        }
        // The rgbcx patches only change BC1/BC3/BC4/BC5 output; a record from before them is current for the rest.
        for f in [
            Format::Bc1,
            Format::Bc3,
            Format::Bc4,
            Format::Bc5,
            Format::Bc6hUf16,
            Format::Bc7,
            Format::Rgba8,
        ] {
            let want = match f {
                Format::Bc1 | Format::Bc3 | Format::Bc4 | Format::Bc5 => [ENC, Stale],
                _ => [Current, Current],
            };
            row(
                &format!("{f:?} without rgbcx_patch"),
                &fmt(f),
                same,
                &|e| e.encoders.as_mut().unwrap().rgbcx_patch = None,
                want,
            );
            // The fake hash only proves that any other tag string counts, not the real old value format.
            row(
                &format!("{f:?} old rgbcx_patch"),
                &fmt(f),
                same,
                &|e| {
                    e.encoders.as_mut().unwrap().rgbcx_patch =
                        Some("bc4-round-to-nearest@sha256:00".into())
                },
                want,
            );
        }
        // bc7e patch 0005 only changes BC7 output; a record from before it is current for the rest (Note LR).
        for f in [
            Format::Bc1,
            Format::Bc3,
            Format::Bc4,
            Format::Bc5,
            Format::Bc6hUf16,
            Format::Bc7,
            Format::Rgba8,
        ] {
            let want = match f {
                Format::Bc7 => [ENC, Stale],
                _ => [Current, Current],
            };
            row(
                &format!("{f:?} without bc7e_fixes"),
                &fmt(f),
                same,
                &|e| e.encoders.as_mut().unwrap().bc7e_fixes = None,
                want,
            );
            // The fake hash only proves that any other tag string counts.
            row(
                &format!("{f:?} old bc7e_fixes"),
                &fmt(f),
                same,
                &|e| {
                    e.encoders.as_mut().unwrap().bc7e_fixes =
                        Some("0005-bc7e-fixes@sha256:00".into())
                },
                want,
            );
        }
        // The BC1 encode id only matters for the formats whose colour blocks are encoded as BC1.
        for f in [Format::Bc1, Format::Bc3] {
            row(
                &format!("{f:?} 1.x target"),
                &fmt(f),
                same,
                &|e| e.bc1_model = Some("ideal".into()),
                [ENC, Stale],
            );
            row(
                &format!("{f:?} unrecorded target"),
                &fmt(f),
                same,
                &|e| e.bc1_model = None,
                [ENC, Stale],
            );
        }
        row(
            "BC7 unrecorded target",
            same,
            same,
            &|e| e.bc1_model = None,
            [Current, Current],
        );
        let balanced = |p: &mut Profile| p.encoder.rdo = crate::config::RdoLevel::Balanced;
        let complex_material = |p: &mut Profile| {
            *p = reg.base_profile(Target::Cs, Subtype::ComplexMaterial);
            balanced(p);
        };
        for (name, profile, recorded, want) in [
            (
                "BC7 with a matching RDO identity",
                &balanced as Edit<Profile>,
                Some(crate::rdo::RDO_ENCODE_ID),
                [Current, Current],
            ),
            (
                "BC7 with an older RDO identity",
                &balanced,
                Some("older-rdo"),
                [ENC, Stale],
            ),
            (
                "BC7 missing its RDO identity",
                &balanced,
                None,
                [ENC, Stale],
            ),
            (
                "excluded complex material with an RDO identity",
                &complex_material,
                Some("older-rdo"),
                [ENC, Stale],
            ),
            (
                "excluded complex material without an RDO identity",
                &complex_material,
                None,
                [Current, Current],
            ),
        ] {
            row(
                name,
                profile,
                same,
                &|e| e.rdo = recorded.map(str::to_owned),
                want,
            );
        }
        let stale: [(&str, Edit<ManifestEntry>); 7] = [
            ("other source", &|e| e.source_sha256 = "0".repeat(64)),
            ("no output stamp", &|e| e.output_stamp = None),
            ("replaced output", &|e| {
                e.output_stamp.as_mut().unwrap().size += 1
            }),
            ("validation failed", &|e| {
                e.raw["validation"]["passed"] = false.into()
            }),
            ("no validation", &|e| {
                e.raw.as_object_mut().unwrap().remove("validation");
            }),
            ("a packed source changed", &|e| {
                e.sources = vec![crate::manifest::SourceRef {
                    path: "a.png".into(),
                    sha256: "0".repeat(64),
                    role: None,
                    invert: false,
                    bake: None,
                    derive: None,
                    derive_role: None,
                    cube_face: None,
                    fill: None,
                }]
            }),
            // The record's own profile, but a hash it does not have.
            ("other profile hash", &|e| e.profile_sha256 = "0".repeat(64)),
        ];
        for (what, edit) in stale {
            row(what, same, same, edit, [Stale, Stale]);
        }
        let changed: [(&str, Edit<Profile>); 5] = [
            ("format", &fmt(Format::Bc3)),
            ("perceptual", &|p| {
                p.encoder.perceptual = !p.encoder.perceptual
            }),
            ("bc7_weights", &|p| {
                p.encoder.bc7_weights = Some(Bc7Weights::Alpha8)
            }),
            ("bc1_weights", &|p| {
                p.encoder.bc1_weights = match p.encoder.bc1_weights {
                    None => Some(Bc1Weights::Channel),
                    Some(_) => None,
                }
            }),
            ("alpha.threshold", &|p| p.alpha.threshold = 100),
        ];
        for (what, rec) in changed {
            row(&format!("{what} changed"), same, rec, as_is, [Stale, Stale]);
        }
        row(
            "effort raised on BC7",
            &effort(Effort::Default),
            &effort(Effort::Fast),
            as_is,
            [Stale, Stale],
        );
        row(
            "effort lowered on BC7",
            &effort(Effort::Fast),
            &effort(Effort::Default),
            as_is,
            [TGT, TGT],
        );
        row(
            "effort raised on BC1",
            &|p| both(&fmt(Format::Bc1), &effort(Effort::Max), p),
            &effort(Effort::Fast),
            as_is,
            [Current, Current],
        );
        // Both logical Max routes rank above Default for the entire format.
        row(
            "BC6H default to max",
            &|p| both(&fmt(Format::Bc6hUf16), &effort(Effort::Max), p),
            &effort(Effort::Default),
            as_is,
            [Stale, Stale],
        );
        // Note NN7: the Max record as today's writer names an in-range output.
        row(
            "BC6H max to default",
            &|p| both(&fmt(Format::Bc6hUf16), &effort(Effort::Default), p),
            &effort(Effort::Max),
            &|e| {
                e.encoders.as_mut().unwrap().bc6h_max =
                    Bc6hMaxNames::current().record_tag(true, false)
            },
            [TGT, TGT],
        );
        row(
            "BC6H fast to default",
            &|p| both(&fmt(Format::Bc6hUf16), &effort(Effort::Default), p),
            &effort(Effort::Fast),
            as_is,
            [Stale, Stale],
        );
        row(
            "BC6H default to ultrafast",
            &|p| both(&fmt(Format::Bc6hUf16), &effort(Effort::Ultrafast), p),
            &effort(Effort::Default),
            as_is,
            [TGT, TGT],
        );
        row(
            "bc1_search to fast on BC7",
            &search(Bc1Search::Fast),
            &search(Bc1Search::Default),
            as_is,
            [Current, Current],
        );
        let rdo = |level| move |p: &mut Profile| p.encoder.rdo = level;
        row(
            "rdo off to balanced on BC7",
            &rdo(RdoLevel::Balanced),
            &rdo(RdoLevel::Off),
            as_is,
            [Stale, Stale],
        );
        row(
            "rdo balanced to off on BC7",
            &rdo(RdoLevel::Off),
            &rdo(RdoLevel::Balanced),
            as_is,
            [Stale, Stale],
        );
        row(
            "radius fast to max on BC4",
            &|p| both(&fmt(Format::Bc4), &radius(SearchRadius::Max), p),
            &radius(SearchRadius::Fast),
            as_is,
            [Stale, Stale],
        );
        row(
            "radius max to fast on BC4",
            &|p| both(&fmt(Format::Bc4), &radius(SearchRadius::Fast), p),
            &radius(SearchRadius::Max),
            as_is,
            [TGT, TGT],
        );
        row(
            "radius default to max on BC4",
            &|p| both(&fmt(Format::Bc4), &radius(SearchRadius::Max), p),
            &radius(SearchRadius::Default),
            as_is,
            [Stale, Stale],
        );
        row(
            "radius max to default on BC4",
            &|p| both(&fmt(Format::Bc4), &radius(SearchRadius::Default), p),
            &radius(SearchRadius::Max),
            as_is,
            [TGT, TGT],
        );
        row(
            "radius default to max on BC3",
            &|p| both(&fmt(Format::Bc3), &radius(SearchRadius::Max), p),
            &radius(SearchRadius::Default),
            as_is,
            [Stale, Stale],
        );
        row(
            "radius default to fast on BC5",
            &|p| both(&fmt(Format::Bc5), &radius(SearchRadius::Fast), p),
            &radius(SearchRadius::Default),
            as_is,
            [TGT, TGT],
        );
        row(
            "bc1_search fast to default on BC1",
            &|p| both(&fmt(Format::Bc1), &search(Bc1Search::Default), p),
            &search(Bc1Search::Fast),
            as_is,
            [Stale, Stale],
        );
        row(
            "bc1_search default to fast on BC1",
            &|p| both(&fmt(Format::Bc1), &search(Bc1Search::Fast), p),
            &search(Bc1Search::Default),
            as_is,
            [TGT, TGT],
        );
        row(
            "bc1_search raised and radius lowered on BC3",
            &|p| {
                both(&fmt(Format::Bc3), &search(Bc1Search::Default), p);
                radius(SearchRadius::Fast)(p)
            },
            &|p| both(&search(Bc1Search::Fast), &radius(SearchRadius::Max), p),
            as_is,
            [Stale, Stale],
        );
        row(
            "radius lowered and effort raised on BC3",
            &|p| {
                both(&fmt(Format::Bc3), &radius(SearchRadius::Fast), p);
                effort(Effort::Max)(p)
            },
            &|p| both(&radius(SearchRadius::Max), &effort(Effort::Fast), p),
            as_is,
            [TGT, TGT],
        );
        row(
            "bc7_weights unset to linear",
            &|p| p.encoder.bc7_weights = Some(Bc7Weights::Linear),
            &|p| p.encoder.bc7_weights = None,
            as_is,
            [Stale, Stale],
        );
        // Note NF2: the BC1 weights reach a BC1 output's identity through the profile hash only, `linear` included.
        for (what, job, rec) in [
            (
                "bc1_weights unset to channel on BC1",
                Some(Bc1Weights::Channel),
                None,
            ),
            (
                "bc1_weights channel to unset on BC1",
                None,
                Some(Bc1Weights::Channel),
            ),
            (
                "bc1_weights unset to linear on BC1",
                Some(Bc1Weights::Linear),
                None,
            ),
        ] {
            row(
                what,
                &|p| both(&fmt(Format::Bc1), &|p| p.encoder.bc1_weights = job, p),
                &|p| p.encoder.bc1_weights = rec,
                as_is,
                [Stale, Stale],
            );
        }
        // The rows below would be a lower target if the record's profile were read as it claims.
        row(
            "raw profile a string",
            &effort(Effort::Fast),
            &effort(Effort::Default),
            &|e| e.raw["profile"] = "cs-quality".into(),
            [Stale, Stale],
        );
        row(
            "a profile that parses but hashes otherwise",
            &effort(Effort::Fast),
            &effort(Effort::Default),
            &|e| e.profile_sha256 = "0".repeat(64),
            [Stale, Stale],
        );
        // A 3.0.0 record has no `bc1_search` (it reads as `default`), and its hash is that of the profile without it.
        let v300: Edit<ManifestEntry> = &|e| {
            let p = &mut e.raw["profile"];
            p["encoder"].as_object_mut().unwrap().remove("bc1_search");
            let was: Profile = serde_json::from_value(p.clone()).unwrap();
            e.profile_sha256 = profile_sha256(&was).unwrap();
        };
        row(
            "3.0.0 record against fast on BC1",
            &|p| both(&fmt(Format::Bc1), &search(Bc1Search::Fast), p),
            &search(Bc1Search::Fast),
            v300,
            [TGT, TGT],
        );
        row(
            "3.0.0 record against fast on BC7",
            &search(Bc1Search::Fast),
            &search(Bc1Search::Fast),
            v300,
            [Current, Current],
        );
        row(
            "encode version changed and target lowered",
            &effort(Effort::Fast),
            &effort(Effort::Default),
            &ev("0.9.0"),
            [BOTH, Stale],
        );
        // Note LI: through engine 3.0.0 a `max` record was the historical radius-10 search.
        let dated = |v: &'static str| move |e: &mut ManifestEntry| e.engine_version = v.into();
        let at = |f: Format, r: SearchRadius| {
            move |p: &mut Profile| {
                p.format = f;
                p.encoder.bc45_search_radius = r;
            }
        };
        row(
            "3.0.0 record at max against max on BC4",
            &at(Format::Bc4, SearchRadius::Max),
            &radius(SearchRadius::Max),
            &dated("3.0.0"),
            [Stale, Stale],
        );
        row(
            "3.0.0 record at max against default on BC4",
            &at(Format::Bc4, SearchRadius::Default),
            &radius(SearchRadius::Max),
            &dated("3.0.0"),
            [TGT, TGT],
        );
        row(
            "2.0.0 record at max against max on BC3",
            &at(Format::Bc3, SearchRadius::Max),
            &radius(SearchRadius::Max),
            &dated("2.0.0"),
            [Stale, Stale],
        );
        row(
            "3.0.0 record at max against max on BC7",
            &at(Format::Bc7, SearchRadius::Max),
            &radius(SearchRadius::Max),
            &dated("3.0.0"),
            [Current, Current],
        );
        // shortcut: a 3.0.1 record is the new `max`, even from a dev build that wrote radius 10.
        row(
            "3.0.1 record at max against max on BC5",
            &at(Format::Bc5, SearchRadius::Max),
            &radius(SearchRadius::Max),
            &dated(ENGINE_VERSION),
            [Current, Current],
        );
        row(
            "record without engine_version at max against max on BC4",
            &at(Format::Bc4, SearchRadius::Max),
            &radius(SearchRadius::Max),
            &dated(""),
            [Stale, Stale],
        );
        row(
            "record without engine_version at max against default on BC4",
            &at(Format::Bc4, SearchRadius::Default),
            &radius(SearchRadius::Max),
            &dated(""),
            [TGT, TGT],
        );
        row(
            "record without engine_version at max against max on BC7",
            &at(Format::Bc7, SearchRadius::Max),
            &radius(SearchRadius::Max),
            &dated(""),
            [Current, Current],
        );
        // BC45-R14: a recorded `max` of unknown age has the historical radius-10 rank.
        row(
            "record without engine_version at fast against default on BC4",
            &at(Format::Bc4, SearchRadius::Default),
            &radius(SearchRadius::Fast),
            &dated(""),
            [Stale, Stale],
        );
        for (what, job, e, [without, with]) in &rows {
            assert_eq!(
                currency(e, job, &enc, &Bc6hMaxNames::current(), false),
                *without,
                "{what}, without ev"
            );
            assert_eq!(
                currency(e, job, &enc, &Bc6hMaxNames::current(), true),
                *with,
                "{what}, with ev"
            );
        }
        // BC45-R9, BC45-R14: the same record as the reader hands it over, with no `engine_version` key on disk.
        let mut bc4 = job0.clone();
        at(Format::Bc4, SearchRadius::Max)(&mut bc4.profile);
        let e = entry(&bc4, &radius(SearchRadius::Max));
        let line = serde_json::json!({
            "schema": e.schema,
            "output": e.output,
            "source_sha256": e.source_sha256,
            "sources": e.sources,
            "profile_sha256": e.profile_sha256,
            "encode_version": e.encode_version,
            "encoders": e.encoders,
            "preset": e.preset,
            "bc1_model": e.bc1_model,
            "output_stamp": e.output_stamp,
            "validation": e.raw["validation"],
            "profile": e.raw["profile"],
        });
        let root = d.path();
        std::fs::create_dir_all(root.join("_sdc")).unwrap();
        std::fs::write(
            root.join("_sdc").join("manifest.jsonl"),
            format!("{line}\n"),
        )
        .unwrap();
        let read = Manifest::at(root).read().unwrap();
        let loaded = output_record(&read, root, &bc4.output).expect("the record is read back");
        assert_eq!(loaded.engine_version, "");
        assert_eq!(
            recorded_radius_rank(loaded, Format::Bc4, SearchRadius::Max, "max"),
            Some(2)
        );
        assert_eq!(
            recorded_radius_rank(loaded, Format::Bc4, SearchRadius::Default, "slowest"),
            Some(2)
        );
        let mut default = bc4.clone();
        at(Format::Bc4, SearchRadius::Default)(&mut default.profile);
        for ev in [false, true] {
            assert_eq!(
                currency(loaded, &bc4, &enc, &Bc6hMaxNames::current(), ev),
                Stale,
                "undated max against max, ev {ev}"
            );
            assert_eq!(
                currency(loaded, &default, &enc, &Bc6hMaxNames::current(), ev),
                TGT,
                "undated max against default, ev {ev}"
            );
        }
    }

    /// The `rgbcx_patch` tag a record written while the C++ rgbcx was in the build carries (`<name>@sha256:<the
    /// patched rgbcx.h and rgbcx.cpp>`): it stays current by name on every format the tag reaches, with `--ev` off and
    /// on (Note NL4). The tag is the literal on disk, never built from `EncoderVersions::current`.
    #[test]
    fn a_record_with_todays_tag_is_current() {
        use crate::manifest::{output_key, MANIFEST_SCHEMA};
        const TAG: &str = "bc4-round-to-nearest+bc4-search+bc1-dual+bc4-guard-cut+bc1-alpha+bc1-perceptual@sha256:14b2900111525b03f1fec6c3d1ae2df6e0024ab34818e3da6dd9dc035f963135";
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let src = root.join("rock.png");
        std::fs::write(&src, b"source bytes").unwrap();
        let reg = PresetRegistry::builtin().unwrap();
        let enc = EncoderVersions::current(Bc7Route::Std);
        let mut encoders = serde_json::to_value(&enc).unwrap();
        encoders["rgbcx_patch"] = TAG.into();
        let formats = [Format::Bc1, Format::Bc3, Format::Bc4, Format::Bc5];
        let mut jobs = vec![];
        let mut lines = String::new();
        for f in formats {
            let mut profile = reg.base_profile(Target::Cs, Subtype::Diffuse);
            profile.format = f;
            let output = root.join(format!("rock_{f:?}.dds"));
            std::fs::write(&output, b"dds").unwrap();
            let line = serde_json::json!({
                "schema": MANIFEST_SCHEMA,
                "output": format!("rock_{f:?}.dds"),
                "source_sha256": sha256_file(&src).unwrap(),
                "sources": [],
                "profile_sha256": profile_sha256(&profile).unwrap(),
                "engine_version": ENGINE_VERSION,
                "encode_version": crate::manifest::encode_version(profile.subtype),
                "encoders": encoders,
                "preset": PresetRef::for_preset(&reg, "cs-quality", None),
                "bc1_model": BC1_ENCODE_ID,
                "output_stamp": SourceStamp::of(&output),
                "validation": { "passed": true, "levels": 7 },
                "profile": profile,
            });
            lines.push_str(&line.to_string());
            lines.push('\n');
            jobs.push(ResolvedJob::ready_job(
                src.clone(),
                output,
                "rock",
                "x/rock",
                profile,
            ));
        }
        std::fs::create_dir_all(root.join("_sdc")).unwrap();
        std::fs::write(root.join("_sdc").join("manifest.jsonl"), lines).unwrap();
        let read = Manifest::at(root).read().unwrap();
        for job in &jobs {
            let f = job.profile.format;
            let rec = read
                .get(&output_key(root, &job.output))
                .expect("the record is read back");
            let tag = rec.encoders.as_ref().unwrap().rgbcx_patch.as_deref();
            assert_eq!(tag, Some(TAG), "{f:?}: the fixture carries the literal");
            for ev in [false, true] {
                assert_eq!(
                    currency(rec, job, &enc, &Bc6hMaxNames::current(), ev),
                    Currency::Current,
                    "{f:?}, ev {ev}"
                );
            }
        }
    }

    /// Note NL4: encoder tags are compared by name, the part before any `@sha256:`. The `encoders` objects are typed
    /// here, never built from `EncoderVersions::current`: the 3.3 cut's tags (a BC7 record reads as an older encode,
    /// since its `bc7e_fixes` name is `0005-bc7e-fixes`, not `bc7e-r1-*`), today's bare names, and today's names with
    /// any digest. `bc7e_patch` counts on every format, `rgbcx_patch` on BC1/BC3/BC4/BC5, `bc7e_fixes` on BC7 only.
    #[test]
    fn records_compare_encoder_names_only() {
        use crate::manifest::{output_key, MANIFEST_SCHEMA};
        use Currency::{Current, Kept, Stale};
        const PATCH: &str = "0001-exact-opaque-alpha@sha256:a15f9db48ec502a0fefb0d93a40b7e9e704f099fc2a0e94fb1d136c57b3809d4";
        const FIXES: &str =
            "0005-bc7e-fixes@sha256:09482c99b3e37e7f06b6565f7932bf21042a68fdf0ce135db07e8bab09b0740d";
        const RGBCX: &str =
            "bc4-round-to-nearest+bc4-search+bc1-dual+bc4-guard-cut+bc1-alpha+bc1-perceptual";
        // One hex digit off each: the name is the same.
        const OTHER_PATCH: &str = "0001-exact-opaque-alpha@sha256:a15f9db48ec502a0fefb0d93a40b7e9e704f099fc2a0e94fb1d136c57b3809d5";
        const OTHER_FIXES: &str =
            "0005-bc7e-fixes@sha256:09482c99b3e37e7f06b6565f7932bf21042a68fdf0ce135db07e8bab09b0740e";
        const OTHER_DIGEST: &str =
            "@sha256:0000000000000000000000000000000000000000000000000000000000000001";
        const ENC: Currency = Kept {
            older_encode: true,
            lower_target: false,
        };
        let cut = serde_json::json!({
            "bc7enc_rdo": "b943862",
            "ispctc": "79ddbc9",
            "ispc": "1.32.0",
            "bc7e_patch": PATCH,
            "rgbcx_patch": format!("{RGBCX}@sha256:14b2900111525b03f1fec6c3d1ae2df6e0024ab34818e3da6dd9dc035f963135"),
            "bc7e_fixes": FIXES,
        });
        let bare = serde_json::json!({
            "bc7enc_rdo": "b943862",
            "ispctc": "79ddbc9",
            "ispc": "1.32.0",
            "bc7e_patch": "0001-exact-opaque-alpha",
            "rgbcx_patch": RGBCX,
            "bc7e_fixes": "bc7e-r1-std",
        });
        let with = |base: &serde_json::Value, edits: &[(&str, Option<String>)]| {
            let mut e = base.clone();
            for (field, value) in edits {
                match value {
                    Some(v) => e[*field] = v.clone().into(),
                    None => {
                        e.as_object_mut().unwrap().remove(*field);
                    }
                }
            }
            e
        };
        let s = |v: &str| Some(v.to_string());
        // (what, format, encoders, [verdict without --ev, with --ev])
        let mut rows: Vec<(String, Format, serde_json::Value, [Currency; 2])> = vec![];
        for f in [Format::Bc7, Format::Bc1, Format::Bc5, Format::Bc6hUf16] {
            let bc7 = f == Format::Bc7;
            let fixes_counts = |v: [Currency; 2]| if bc7 { v } else { [Current, Current] };
            rows.extend([
                (
                    format!("{f:?} cut record"),
                    f,
                    cut.clone(),
                    fixes_counts([ENC, Stale]),
                ),
                (
                    format!("{f:?} cut record, other 0005 digest"),
                    f,
                    with(&cut, &[("bc7e_fixes", s(OTHER_FIXES))]),
                    fixes_counts([ENC, Stale]),
                ),
                (
                    format!("{f:?} 0005@sha256:00"),
                    f,
                    with(&bare, &[("bc7e_fixes", s("0005-bc7e-fixes@sha256:00"))]),
                    fixes_counts([ENC, Stale]),
                ),
                (
                    format!("{f:?} without bc7e_fixes"),
                    f,
                    with(&bare, &[("bc7e_fixes", None)]),
                    fixes_counts([ENC, Stale]),
                ),
                (
                    format!("{f:?} a later revision bc7e-r3-std"),
                    f,
                    with(&bare, &[("bc7e_fixes", s("bc7e-r3-std"))]),
                    fixes_counts([ENC, Stale]),
                ),
                (
                    format!("{f:?} bc7e-r2-std, which no engine wrote"),
                    f,
                    with(&bare, &[("bc7e_fixes", s("bc7e-r2-std"))]),
                    fixes_counts([Stale, Stale]),
                ),
                (
                    format!("{f:?} bc7e-r10-std is not r1"),
                    f,
                    with(&bare, &[("bc7e_fixes", s("bc7e-r10-std"))]),
                    fixes_counts([ENC, Stale]),
                ),
                (
                    format!("{f:?} bare names"),
                    f,
                    bare.clone(),
                    [Current, Current],
                ),
                (
                    format!("{f:?} bc7e-r1-std with a digest"),
                    f,
                    with(
                        &bare,
                        &[("bc7e_fixes", Some(format!("bc7e-r1-std{OTHER_DIGEST}")))],
                    ),
                    [Current, Current],
                ),
                // The diffuse job's route is `std`.
                (
                    format!("{f:?} bc7e-r1-nm on a std route"),
                    f,
                    with(&bare, &[("bc7e_fixes", s("bc7e-r1-nm"))]),
                    if bc7 {
                        [Stale, Stale]
                    } else {
                        [Current, Current]
                    },
                ),
                (
                    format!("{f:?} the cut's bc7e_patch"),
                    f,
                    with(&bare, &[("bc7e_patch", s(PATCH))]),
                    [Current, Current],
                ),
                (
                    format!("{f:?} OTHER_PATCH"),
                    f,
                    with(&bare, &[("bc7e_patch", s(OTHER_PATCH))]),
                    [Current, Current],
                ),
                (
                    format!("{f:?} another bc7e_patch name"),
                    f,
                    with(&bare, &[("bc7e_patch", s("0002-endpoint-search"))]),
                    [ENC, Stale],
                ),
            ]);
        }
        for f in [Format::Bc1, Format::Bc5] {
            rows.extend([
                (
                    format!("{f:?} the cut's rgbcx_patch"),
                    f,
                    with(
                        &bare,
                        &[("rgbcx_patch", cut["rgbcx_patch"].as_str().map(Into::into))],
                    ),
                    [Current, Current],
                ),
                (
                    format!("{f:?} rgbcx_patch with another digest"),
                    f,
                    with(
                        &bare,
                        &[("rgbcx_patch", Some(format!("{RGBCX}{OTHER_DIGEST}")))],
                    ),
                    [Current, Current],
                ),
                (
                    format!("{f:?} a shortened rgbcx_patch name"),
                    f,
                    with(
                        &bare,
                        &[("rgbcx_patch", s("bc4-round-to-nearest@sha256:00"))],
                    ),
                    [ENC, Stale],
                ),
            ]);
        }
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let src = root.join("rock.png");
        std::fs::write(&src, b"source bytes").unwrap();
        let reg = PresetRegistry::builtin().unwrap();
        let mut jobs = vec![];
        let mut lines = String::new();
        for (i, (_, format, encoders, _)) in rows.iter().enumerate() {
            let mut profile = reg.base_profile(Target::Cs, Subtype::Diffuse);
            profile.format = *format;
            let name = format!("rock_{i}.dds");
            let output = root.join(&name);
            std::fs::write(&output, b"dds").unwrap();
            let line = serde_json::json!({
                "schema": MANIFEST_SCHEMA,
                "output": name,
                "source_sha256": sha256_file(&src).unwrap(),
                "sources": [],
                "profile_sha256": profile_sha256(&profile).unwrap(),
                "engine_version": ENGINE_VERSION,
                "encode_version": crate::manifest::encode_version(profile.subtype),
                "encoders": encoders,
                "preset": PresetRef::for_preset(&reg, "cs-quality", None),
                "bc1_model": BC1_ENCODE_ID,
                "output_stamp": SourceStamp::of(&output),
                "validation": { "passed": true, "levels": 7 },
                "profile": profile,
            });
            lines.push_str(&line.to_string());
            lines.push('\n');
            jobs.push(ResolvedJob::ready_job(
                src.clone(),
                output,
                "rock",
                "x/rock",
                profile,
            ));
        }
        std::fs::create_dir_all(root.join("_sdc")).unwrap();
        std::fs::write(root.join("_sdc").join("manifest.jsonl"), lines).unwrap();
        let read = Manifest::at(root).read().unwrap();
        let enc = EncoderVersions::current(Bc7Route::Std);
        for ((what, _, encoders, want), job) in rows.iter().zip(&jobs) {
            let rec = read
                .get(&output_key(root, &job.output))
                .expect("the record is read back");
            assert_eq!(
                serde_json::to_value(rec.encoders.as_ref().unwrap()).unwrap(),
                *encoders,
                "{what}: the fixture carries the literals"
            );
            for (ev, want) in [false, true].into_iter().zip(want) {
                assert_eq!(
                    currency(rec, job, &enc, &Bc6hMaxNames::current(), ev),
                    *want,
                    "{what}, ev {ev}"
                );
            }
        }
    }

    const R1_IR: &str = "fork-bc6h-r1-ir";
    const R1_HDR: &str = "fork-bc6h-r1-hdr";
    const R1_MIXED: &str = "fork-bc6h-r1-ir+fork-bc6h-r1-hdr";
    const SHA_X: &str = "@sha256:0000000000000000000000000000000000000000000000000000000000000001";
    const OLDER: [Currency; 2] = [
        Currency::Kept {
            older_encode: true,
            lower_target: false,
        },
        Currency::Stale,
    ];
    const CURRENT: [Currency; 2] = [Currency::Current, Currency::Current];

    fn bc6h_names(ir: Option<&str>, hdr: Option<&str>) -> Bc6hMaxNames {
        Bc6hMaxNames {
            ir: ir.map(Into::into),
            hdr: hdr.map(Into::into),
        }
    }

    /// Both routes named `-r1`, as constructed names (Note NN): `versions()` is not read.
    fn bc6h_r1() -> Bc6hMaxNames {
        bc6h_names(Some(R1_IR), Some(R1_HDR))
    }

    /// Note NN: today's diffuse job in `format` at `job_effort`, and a constructed record of the same file written at
    /// `rec_effort` whose `encoders.bc6h_max` is `tag`. The verdicts of `currency` under `names`, without and with a
    /// covering `--ev`.
    fn bc6h_max_verdicts(
        format: Format,
        job_effort: Effort,
        rec_effort: Effort,
        tag: Option<&str>,
        names: &Bc6hMaxNames,
    ) -> [Currency; 2] {
        use crate::manifest::MANIFEST_SCHEMA;
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("sky.png");
        std::fs::write(&src, b"source bytes").unwrap();
        let reg = PresetRegistry::builtin().unwrap();
        let mut profile = reg.base_profile(Target::Cs, Subtype::Diffuse);
        profile.format = format;
        profile.encoder.effort = job_effort;
        let job = ResolvedJob::ready_job(
            src.clone(),
            d.path().join("sky.dds"),
            "sky",
            "x/sky",
            profile,
        );
        std::fs::write(&job.output, b"dds").unwrap();
        let mut was = job.profile.clone();
        was.encoder.effort = rec_effort;
        let mut encoders = EncoderVersions::current(crate::encode::route(&job));
        encoders.bc6h_max = tag.map(Into::into);
        let e = ManifestEntry {
            schema: MANIFEST_SCHEMA,
            output: "sky.dds".into(),
            source_sha256: sha256_file(&src).unwrap(),
            sources: vec![],
            profile_sha256: profile_sha256(&was).unwrap(),
            engine_version: ENGINE_VERSION.into(),
            encode_version: Some(crate::manifest::encode_version(job.profile.subtype).into()),
            encoders: Some(encoders),
            preset: PresetRef::for_preset(&reg, "cs-quality", None),
            bc1_model: Some(BC1_ENCODE_ID.into()),
            rdo: None,
            output_stamp: SourceStamp::of(&job.output),
            output_sha256: None,
            copied_from: None,
            raw: serde_json::json!({
                "validation": { "passed": true, "levels": 7 },
                "profile": was,
            }),
            raw_line: Box::default(),
        };
        let enc = EncoderVersions::current(Bc7Route::Std);
        [false, true].map(|ev| currency(&e, &job, &enc, names, ev))
    }

    fn bc6h_at(
        job_effort: Effort,
        rec_effort: Effort,
        tag: Option<&str>,
        names: &Bc6hMaxNames,
    ) -> [Currency; 2] {
        bc6h_max_verdicts(Format::Bc6hUf16, job_effort, rec_effort, tag, names)
    }

    /// Note NN (D9): a Max BC6H record without `bc6h_max` is an older encode, kept by `if-changed`, once either route is
    /// named.
    #[test]
    fn a_legacy_max_bc6h_record_is_an_older_encode() {
        for names in [
            bc6h_r1(),
            bc6h_names(Some(R1_IR), None),
            bc6h_names(None, Some(R1_HDR)),
        ] {
            assert_eq!(
                bc6h_at(Effort::Max, Effort::Max, None, &names)[0],
                OLDER[0],
                "{names:?}"
            );
        }
    }

    /// Note NN (D9): the same legacy record is stale under a covering `--ev`.
    #[test]
    fn a_legacy_max_bc6h_record_with_ev_is_stale() {
        assert_eq!(
            bc6h_at(Effort::Max, Effort::Max, None, &bc6h_r1())[1],
            Currency::Stale
        );
    }

    /// Note NN (D9): the field is read at the effort the record was written at (Max), not today's (Default, Fast or
    /// Ultrafast), so a legacy Max record under a lower job is older and a lower target.
    #[test]
    fn a_legacy_max_record_under_a_default_job_is_older_and_lower() {
        let both = Currency::Kept {
            older_encode: true,
            lower_target: true,
        };
        for job in [Effort::Default, Effort::Fast, Effort::Ultrafast] {
            assert_eq!(
                bc6h_at(job, Effort::Max, None, &bc6h_r1()),
                [both, Currency::Stale],
                "{job:?}"
            );
        }
    }

    /// Note NN (D9): a tagged Max record under a Default, Fast or Ultrafast job is only a lower target, also under
    /// `--ev`.
    #[test]
    fn a_tagged_max_record_under_a_default_job_is_a_lower_target_only() {
        for job in [Effort::Default, Effort::Fast, Effort::Ultrafast] {
            for tag in [R1_IR, R1_HDR, R1_MIXED] {
                assert_eq!(
                    bc6h_at(job, Effort::Max, Some(tag), &bc6h_r1()),
                    [LOWER, LOWER],
                    "{job:?} {tag}"
                );
            }
        }
    }

    /// Note NN (D9): each route's own tag is current; each suffix is compared with its own route's name.
    #[test]
    fn a_tagged_max_record_is_current() {
        for tag in [R1_IR, R1_HDR] {
            assert_eq!(
                bc6h_at(Effort::Max, Effort::Max, Some(tag), &bc6h_r1()),
                CURRENT,
                "{tag}"
            );
        }
    }

    /// Note NN (D9): a BC6H record written below Max (Default, Fast or Ultrafast) never reads the field, whatever it
    /// holds.
    #[test]
    fn a_default_bc6h_record_ignores_the_tag() {
        for effort in [Effort::Default, Effort::Fast, Effort::Ultrafast] {
            for tag in [None, Some("fork-bc6h-r0-ir"), Some("garbage")] {
                assert_eq!(
                    bc6h_at(effort, effort, tag, &bc6h_r1()),
                    CURRENT,
                    "{effort:?} {tag:?}"
                );
            }
        }
    }

    /// Note NN (D9): a Default record under a Max job is a target rise, stale even with a current tag. A pin of the
    /// effort rule (`profile_targets`), which runs before the tag is read.
    #[test]
    fn a_default_record_under_a_max_job_is_stale() {
        for tag in [None, Some(R1_IR)] {
            assert_eq!(
                bc6h_at(Effort::Max, Effort::Default, tag, &bc6h_r1()),
                [Currency::Stale, Currency::Stale],
                "{tag:?}"
            );
        }
    }

    /// Note NN (D9): a file whose mips took both routes lists both, and is current when both names match.
    #[test]
    fn a_mixed_route_tag_is_current() {
        assert_eq!(
            bc6h_at(Effort::Max, Effort::Max, Some(R1_MIXED), &bc6h_r1()),
            CURRENT
        );
    }

    /// Note NN (D9): one old item, in either place, makes the record older; so does an item with another suffix or one
    /// for a route that has no name today.
    #[test]
    fn a_mixed_tag_with_an_old_item_is_older() {
        for (tag, names) in [
            ("fork-bc6h-r1-ir+fork-bc6h-r0-hdr", bc6h_r1()),
            ("fork-bc6h-r0-ir+fork-bc6h-r1-hdr", bc6h_r1()),
            ("fork-bc6h-r1-ir+fork-bc6h-r1-ldr", bc6h_r1()),
            ("", bc6h_r1()),
            (R1_MIXED, bc6h_names(Some(R1_IR), None)),
            (R1_HDR, bc6h_names(Some(R1_IR), None)),
        ] {
            assert_eq!(
                bc6h_at(Effort::Max, Effort::Max, Some(tag), &names),
                OLDER,
                "{tag:?} under {names:?}"
            );
        }
    }

    /// Note NN (D9): while neither route is named, no Max record ages.
    #[test]
    fn a_legacy_max_record_is_current_when_no_route_is_named() {
        assert_eq!(
            bc6h_at(Effort::Max, Effort::Max, None, &Bc6hMaxNames::default()),
            CURRENT
        );
    }

    /// Note NN (D9): a later release names `fork-bc6h-r2-ir` beside `fork-bc6h-r1-hdr`. Records that list the in-range
    /// route at r1 age; an HDR-only record does not.
    #[test]
    fn an_ir_bump_ages_ir_and_mixed_records_only() {
        let bump = bc6h_names(Some("fork-bc6h-r2-ir"), Some(R1_HDR));
        for (tag, want) in [
            (R1_IR, OLDER),
            (R1_MIXED, OLDER),
            (R1_HDR, CURRENT),
            ("fork-bc6h-r2-ir+fork-bc6h-r1-hdr", CURRENT),
        ] {
            assert_eq!(
                bc6h_at(Effort::Max, Effort::Max, Some(tag), &bump),
                want,
                "{tag}"
            );
        }
    }

    /// Note NN (D9): the field is split on `+` before any `@sha256:` is cut, so a digest on the first item cannot hide
    /// an old second item.
    #[test]
    fn a_digest_on_the_first_item_does_not_hide_the_second() {
        let tag = format!("{R1_IR}{SHA_X}+fork-bc6h-r0-hdr");
        assert_eq!(
            bc6h_at(Effort::Max, Effort::Max, Some(&tag), &bc6h_r1()),
            OLDER
        );
    }

    /// Note NN (D9, NL4): items are compared by name, the part before any `@sha256:`.
    #[test]
    fn a_tag_with_a_digest_compares_by_name() {
        for tag in [
            format!("{R1_IR}{SHA_X}"),
            format!("{R1_IR}{SHA_X}+{R1_HDR}{SHA_X}"),
        ] {
            assert_eq!(
                bc6h_at(Effort::Max, Effort::Max, Some(&tag), &bc6h_r1()),
                CURRENT,
                "{tag}"
            );
        }
    }

    /// Note NN (D9): a BC7 record of the same sub-type at Max never reads `bc6h_max`.
    #[test]
    fn a_bc7_record_ignores_bc6h_max() {
        for tag in [None, Some("fork-bc6h-r0-ir")] {
            assert_eq!(
                bc6h_max_verdicts(Format::Bc7, Effort::Max, Effort::Max, tag, &bc6h_r1()),
                CURRENT,
                "{tag:?}"
            );
        }
    }

    /// A CS project with one 64 x 64 tangent normal `textures/a/x_n.png` (`textures/landscape/a/x_n.png` when
    /// `landscape`), converted with `sets`: the folder, the converted job and its record.
    fn a1_converted(
        sets: &[&str],
        landscape: bool,
    ) -> (tempfile::TempDir, ResolvedJob, ManifestEntry) {
        a1_converted_with(sets, landscape, false)
    }

    /// [`a1_converted`] of a source whose alpha varies, when `varying_alpha`.
    fn a1_converted_with(
        sets: &[&str],
        landscape: bool,
        varying_alpha: bool,
    ) -> (tempfile::TempDir, ResolvedJob, ManifestEntry) {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join(if landscape {
            "in/textures/landscape/a/x_n.png"
        } else {
            "in/textures/a/x_n.png"
        });
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        if varying_alpha {
            image::RgbaImage::from_fn(64, 64, |x, y| {
                image::Rgba([
                    (64 + x * 2) as u8,
                    (200 - y * 2) as u8,
                    230,
                    (40 + x + y) as u8,
                ])
            })
            .save(&src)
            .unwrap();
        } else {
            image::RgbImage::from_fn(64, 64, |x, y| {
                image::Rgb([(64 + x * 2) as u8, (200 - y * 2) as u8, 230])
            })
            .save(&src)
            .unwrap();
        }
        let (job, rec) = a1_replan(dir.path(), sets, true);
        (dir, job, rec.expect("the conversion wrote a record"))
    }

    /// Plans `dir`'s project with `sets`, and runs it when `run`: the one job and its record, if any.
    fn a1_replan(
        dir: &std::path::Path,
        sets: &[&str],
        run: bool,
    ) -> (ResolvedJob, Option<ManifestEntry>) {
        use crate::events::VecSink;
        let out = dir.join("out");
        let mut req = BatchRequest::new(vec![dir.join("in")], out.clone(), Target::Cs);
        req.recursive = true;
        req.accept = crate::policy::AcceptSuggestions::High;
        req.on_existing = OnExisting::Overwrite;
        req.overrides = sets
            .iter()
            .map(|s| crate::overrides::parse_set(s).unwrap())
            .collect();
        let engine = Engine::new().unwrap();
        let rep = Reporter::new(Arc::new(VecSink::default()), "a1 route");
        let cancel = Default::default();
        let plan = engine.plan(req, &rep, &cancel).unwrap();
        assert_eq!(plan.jobs.len(), 1);
        let job = plan.jobs[0].clone();
        if run {
            assert_eq!(engine.run(plan, &rep, &cancel).unwrap().converted, 1);
        }
        let records = Manifest::at(&out).read().unwrap_or_default();
        let rec = output_record(&records, &out, &job.output).cloned();
        (job, rec)
    }

    fn route_of(e: &ManifestEntry) -> RecordedRoute {
        recorded_route(e.encoders.as_ref().unwrap().bc7e_fixes.as_deref())
    }

    /// `job` with its game path moved into `textures/landscape/` (`into`) or out of it, as a file moved there plans.
    fn moved(job: &ResolvedJob, into: bool) -> ResolvedJob {
        let (from, to) = if into {
            ("textures/a/", "textures/landscape/a/")
        } else {
            ("textures/landscape/a/", "textures/a/")
        };
        let mut j = job.clone();
        assert!(j.game_path.starts_with(from), "{}", j.game_path);
        j.game_path = j.game_path.replacen(from, to, 1);
        j
    }

    // BC7 is chosen: only a BC7 cell takes the direction weights (Note NL1), and BC5 is the default (Note SG).
    const A1_DEFAULT: [&str; 3] = ["subtype=pbr_normal", "format=bc7", "encoder.effort=default"];
    const A1_ULTRAFAST: [&str; 3] = [
        "subtype=pbr_normal",
        "format=bc7",
        "encoder.effort=ultrafast",
    ];
    /// R2-3 reaches only a `normal` with its alpha removed (Note NR12).
    const NORMAL_DEFAULT: [&str; 3] = [
        "subtype=normal",
        "alpha.policy=remove",
        "encoder.effort=default",
    ];
    const NORMAL_ULTRAFAST: [&str; 3] = [
        "subtype=normal",
        "alpha.policy=remove",
        "encoder.effort=ultrafast",
    ];
    const LOWER: Currency = Currency::Kept {
        older_encode: false,
        lower_target: true,
    };

    /// Note NL4: a weighted output (`bc7e-r1-nm`, written at Default, an admitted effort of `pbr_normal`) and today's
    /// same job at Ultrafast, the effort every row is stock at (no other table-stock effort ranks below Default). At
    /// the recorded effort the route is still `nm`, so a pure effort drop keeps the output as a lower target, with
    /// `--ev` off and on.
    #[test]
    fn an_effort_drop_keeps_the_weighted_output_as_lower_target() {
        let (dir, job, rec) = a1_converted(&A1_DEFAULT, false);
        assert_eq!(route_of(&rec), RecordedRoute::Is(Bc7Route::Nm));
        assert_eq!(route_at(&job, Effort::Default), Bc7Route::Nm);
        let (today, _) = a1_replan(dir.path(), &A1_ULTRAFAST, false);
        assert_eq!(today.profile.encoder.effort, Effort::Ultrafast);
        assert_eq!(
            crate::encode::route(&today),
            Bc7Route::Std,
            "today's own route"
        );
        let enc = EncoderVersions::current(Bc7Route::Std);
        for ev in [false, true] {
            assert_eq!(
                currency(&rec, &today, &enc, &Bc6hMaxNames::current(), ev),
                LOWER,
                "ev {ev}"
            );
        }
    }

    /// Review r3 Critical (A1-C17): a `normal` record written at Default under `textures/landscape/` (`bc7e-r1-std`,
    /// R2-3), and today's same file moved out of it at Default and at Ultrafast. Today's own route at Ultrafast is
    /// `std` too, but outside the folder the recorded effort gives `nm`, so the output is stale in both, with `--ev`
    /// off and on.
    #[test]
    fn a_landscape_to_ordinary_path_with_an_effort_drop_is_stale() {
        let (dir, job, rec) = a1_converted(&NORMAL_DEFAULT, true);
        assert_eq!(route_at(&job, Effort::Default), Bc7Route::Std);
        assert_eq!(route_of(&rec), RecordedRoute::Is(Bc7Route::Std));
        let enc = EncoderVersions::current(Bc7Route::Std);
        // The path leaves the profile alone: only the route tells the two jobs apart.
        let ordinary = moved(&a1_replan(dir.path(), &NORMAL_DEFAULT, false).0, false);
        assert_eq!(
            profile_sha256(&ordinary.profile).unwrap(),
            rec.profile_sha256
        );
        assert_eq!(crate::encode::route(&ordinary), Bc7Route::Nm);
        for ev in [false, true] {
            assert_eq!(
                currency(&rec, &ordinary, &enc, &Bc6hMaxNames::current(), ev),
                Currency::Stale,
                "at Default, ev {ev}"
            );
        }
        let today = moved(&a1_replan(dir.path(), &NORMAL_ULTRAFAST, false).0, false);
        assert_eq!(
            crate::encode::route(&today),
            Bc7Route::Std,
            "today's own route"
        );
        assert_eq!(route_at(&today, Effort::Default), Bc7Route::Nm);
        for ev in [false, true] {
            assert_eq!(
                currency(&rec, &today, &enc, &Bc6hMaxNames::current(), ev),
                Currency::Stale,
                "ev {ev}"
            );
        }
    }

    /// Note NL4: the Default `nm` record of a `normal` and today's same file moved under `textures/landscape/`, at
    /// Ultrafast. The effort drop alone would keep the output as a lower target, but the moved file's route at the
    /// recorded effort is `std` (R2-3), so it is stale, with `--ev` off and on.
    #[test]
    fn an_ordinary_to_landscape_path_with_an_effort_drop_is_stale() {
        let (dir, _, rec) = a1_converted(&NORMAL_DEFAULT, false);
        assert_eq!(route_of(&rec), RecordedRoute::Is(Bc7Route::Nm));
        let today = moved(&a1_replan(dir.path(), &NORMAL_ULTRAFAST, false).0, true);
        assert_ne!(profile_sha256(&today.profile).unwrap(), rec.profile_sha256);
        assert_eq!(route_at(&today, Effort::Default), Bc7Route::Std);
        let enc = EncoderVersions::current(Bc7Route::Std);
        for ev in [false, true] {
            assert_eq!(
                currency(&rec, &today, &enc, &Bc6hMaxNames::current(), ev),
                Currency::Stale,
                "ev {ev}"
            );
        }
    }

    /// Note NL4: a stock record written at Ultrafast (`bc7e-r1-std`, the effort every row is stock at), and today's same
    /// job at Default, an admitted effort. The route at the recorded effort is still `std`, but the effort rose, so the
    /// output is stale, with `--ev` off and on.
    #[test]
    fn an_effort_rise_into_an_admitted_effort_is_stale() {
        let (dir, job, rec) = a1_converted(&A1_ULTRAFAST, false);
        assert_eq!(job.profile.encoder.effort, Effort::Ultrafast);
        assert_eq!(route_of(&rec), RecordedRoute::Is(Bc7Route::Std));
        let (today, _) = a1_replan(dir.path(), &A1_DEFAULT, false);
        assert_eq!(crate::encode::route(&today), Bc7Route::Nm);
        assert_eq!(route_at(&today, Effort::Ultrafast), Bc7Route::Std);
        let enc = EncoderVersions::current(Bc7Route::Nm);
        for ev in [false, true] {
            assert_eq!(
                currency(&rec, &today, &enc, &Bc6hMaxNames::current(), ev),
                Currency::Stale,
                "ev {ev}"
            );
        }
    }

    /// Note NL4: the Default `nm` record of a `normal` and today's job at Default with the file's game path below
    /// `textures/landscape/`, then below `textures/terrain/`: the route at the recorded effort is `std`, so the output
    /// is stale, with `--ev` off and on. The job as it was reads current.
    #[test]
    fn a_path_flip_makes_a_weighted_output_stale() {
        let (_dir, job, rec) = a1_converted(&NORMAL_DEFAULT, false);
        assert_eq!(route_of(&rec), RecordedRoute::Is(Bc7Route::Nm));
        let enc = EncoderVersions::current(Bc7Route::Std);
        for ev in [false, true] {
            assert_eq!(
                currency(&rec, &job, &enc, &Bc6hMaxNames::current(), ev),
                Currency::Current,
                "as it was"
            );
        }
        let landscape = moved(&job, true);
        let mut terrain = job.clone();
        terrain.game_path = "textures/terrain/a/x_n.png".into();
        for (what, today) in [("landscape path", &landscape), ("terrain path", &terrain)] {
            assert_eq!(route_at(today, Effort::Default), Bc7Route::Std, "{what}");
            for ev in [false, true] {
                assert_eq!(
                    currency(&rec, today, &enc, &Bc6hMaxNames::current(), ev),
                    Currency::Stale,
                    "{what}, ev {ev}"
                );
            }
        }
    }

    /// A1-C14: a BC7 `rmaos` records `bc7e-r1-pdm`, which reads current with any digest after it. The same job with the
    /// recorded suffix `std`, and a BC7 diffuse (`std`) with the recorded suffix `pdm`, are stale (the only difference
    /// is the suffix).
    #[test]
    fn a_pdm_route_flip_is_stale() {
        let with = |rec: &ManifestEntry, name: &str| {
            let mut e = rec.clone();
            e.encoders.as_mut().unwrap().bc7e_fixes = Some(name.into());
            e
        };
        let enc = EncoderVersions::current(Bc7Route::Std);
        let (_pdm_dir, pdm, pdm_rec) = a1_converted(
            &["subtype=rmaos", "format=bc7", "alpha.policy=remove"],
            false,
        );
        assert_eq!(route_of(&pdm_rec), RecordedRoute::Is(Bc7Route::Pdm));
        let (_std_dir, std, std_rec) = a1_converted(&["subtype=diffuse", "format=bc7"], false);
        assert_eq!(route_of(&std_rec), RecordedRoute::Is(Bc7Route::Std));
        let other = "@sha256:0000000000000000000000000000000000000000000000000000000000000001";
        for ev in [false, true] {
            for (what, rec, job, want) in [
                ("pdm as written", pdm_rec.clone(), &pdm, Currency::Current),
                (
                    "pdm with a digest",
                    with(&pdm_rec, &format!("bc7e-r1-pdm{other}")),
                    &pdm,
                    Currency::Current,
                ),
                (
                    "pdm job, std record",
                    with(&pdm_rec, "bc7e-r1-std"),
                    &pdm,
                    Currency::Stale,
                ),
                ("std as written", std_rec.clone(), &std, Currency::Current),
                (
                    "std job, pdm record",
                    with(&std_rec, "bc7e-r1-pdm"),
                    &std,
                    Currency::Stale,
                ),
            ] {
                assert_eq!(
                    currency(&rec, job, &enc, &Bc6hMaxNames::current(), ev),
                    want,
                    "{what}, ev {ev}"
                );
            }
        }
    }

    /// Note PC4: both tables of the route names, on a job the signed estimate takes and the same job at Default: the
    /// verdict without `--ev` or with a scope that leaves the file out, and under one that covers it.
    #[test]
    fn the_route_verdicts() {
        use Currency::{Current, Kept, Stale};
        const OLDER: Currency = Kept {
            older_encode: true,
            lower_target: false,
        };
        const OLDER_LOWER: Currency = Kept {
            older_encode: true,
            lower_target: true,
        };
        let digest = |name: &str| format!("{name}@sha256:{}", "0".repeat(64));
        // The opaque claim of the four types (an RGB source, alpha removed) and data in alpha of the four (a source
        // with a varying alpha, kept).
        let (remove, data) = ("alpha.policy=remove", "alpha.policy=data");
        for (subtype, policy, old, other) in [
            (
                "subtype=complex_material",
                data,
                "bc7e-r1-pdm",
                "bc7e-r1-std",
            ),
            ("subtype=rmaos", remove, "bc7e-r1-pdm", "bc7e-r1-std"),
            ("subtype=generic_data", remove, "bc7e-r1-std", "bc7e-r1-pdm"),
            ("subtype=skin_rfaos", remove, "bc7e-r1-pdm", "bc7e-r1-std"),
            (
                "subtype=complex_material",
                remove,
                "bc7e-r1-pdm",
                "bc7e-r1-std",
            ),
            ("subtype=rmaos", data, "bc7e-r1-pdm", "bc7e-r1-std"),
            ("subtype=generic_data", data, "bc7e-r1-std", "bc7e-r1-pdm"),
            ("subtype=skin_rfaos", data, "bc7e-r1-pdm", "bc7e-r1-std"),
        ] {
            let varying = policy == data;
            let max = [subtype, policy, "encoder.effort=max"];
            let default = [subtype, policy, "encoder.effort=default"];
            let (dir, max_job, max_rec) = a1_converted_with(&max, false, varying);
            assert_eq!(route_of(&max_rec), RecordedRoute::Is(Bc7Route::PdmSigned));
            let (_default_dir, _, default_rec) = a1_converted_with(&default, false, varying);
            assert_eq!(
                default_rec.encoders.as_ref().unwrap().bc7e_fixes.as_deref(),
                Some(old)
            );
            let (default_job, _) = a1_replan(dir.path(), &default, false);
            let with =
                |sets: &[&str], extra| a1_replan(dir.path(), &[sets, &[extra]].concat(), false).0;
            // Each row has one fact, so it is the one that routes it.
            assert_eq!(
                (max_job.opaque_alpha, max_job.data_alpha),
                (!varying, varying),
                "{subtype} {policy}"
            );
            let mut uncovered = max_job.clone();
            (uncovered.opaque_alpha, uncovered.data_alpha) = (false, false);
            let one_mip = with(&max, "mips.levels=none");
            assert_eq!(crate::encode::route(&one_mip), Bc7Route::PdmSigned);
            // The complex `_m` has no RDO class, so no RDO level reaches it.
            let rdo_rows = (!subtype.ends_with("complex_material")).then(|| {
                let balanced = [&max[..], &["encoder.rdo=balanced"]].concat();
                let (dir, rdo, rdo_rec) = a1_converted_with(&balanced, false, varying);
                assert_eq!(rdo_rec.rdo.as_deref(), Some(crate::rdo::RDO_ENCODE_ID));
                let mut rdo_signed = rdo_rec.clone();
                rdo_signed.encoders.as_mut().unwrap().bc7e_fixes = Some("bc7e-r2-pdm".into());
                (dir, rdo, rdo_rec, rdo_signed)
            });
            assert_eq!(uncovered.profile, max_job.profile, "only the facts differ");
            assert_eq!(crate::encode::route(&uncovered).name(), old);

            let named = |name: &str| {
                let mut e = max_rec.clone();
                e.encoders.as_mut().unwrap().bc7e_fixes = Some(name.into());
                e
            };
            let none = {
                let mut e = max_rec.clone();
                e.encoders.as_mut().unwrap().bc7e_fixes = None;
                e
            };
            // The Default record is of another copy of the same source, at its own path.
            let mut at_default = default_rec.clone();
            at_default.output_stamp = max_rec.output_stamp;
            let (signed, nm) = ("bc7e-r2-pdm", "bc7e-r1-nm");
            let mut rows = vec![
                ("old name", named(old), &max_job, [OLDER, Stale]),
                (
                    "old name with a digest",
                    named(&digest(old)),
                    &max_job,
                    [OLDER, Stale],
                ),
                (
                    "old name, Default",
                    named(old),
                    &default_job,
                    [OLDER_LOWER, Stale],
                ),
                ("signed", max_rec.clone(), &max_job, [Current; 2]),
                (
                    "signed with a digest",
                    named(&digest(signed)),
                    &max_job,
                    [Current; 2],
                ),
                ("signed, Default", max_rec.clone(), &default_job, [LOWER; 2]),
                ("Default", at_default.clone(), &default_job, [Current; 2]),
                ("Default, Max", at_default, &max_job, [Stale; 2]),
                ("another route", named(other), &max_job, [Stale; 2]),
                (
                    "another route, Default",
                    named(other),
                    &default_job,
                    [Stale; 2],
                ),
                ("nm", named(nm), &max_job, [Stale; 2]),
                ("nm with a digest", named(&digest(nm)), &max_job, [Stale; 2]),
                (
                    "signed, not covered",
                    max_rec.clone(),
                    &uncovered,
                    [Stale; 2],
                ),
                (
                    "old name, not covered",
                    named(old),
                    &uncovered,
                    [Current; 2],
                ),
                ("another profile", max_rec.clone(), &one_mip, [Stale; 2]),
                ("r1-bogus", named("bc7e-r1-bogus"), &max_job, [Stale; 2]),
                (
                    "r1-bogus, Default",
                    named("bc7e-r1-bogus"),
                    &default_job,
                    [Stale; 2],
                ),
                ("r2-std", named("bc7e-r2-std"), &max_job, [Stale; 2]),
                (
                    "r2-std, Default",
                    named("bc7e-r2-std"),
                    &default_job,
                    [Stale; 2],
                ),
                ("r3-std", named("bc7e-r3-std"), &max_job, [OLDER, Stale]),
                ("r10-std", named("bc7e-r10-std"), &max_job, [OLDER, Stale]),
                ("no name", none, &max_job, [OLDER, Stale]),
            ];
            if let Some((_, rdo, rdo_rec, rdo_signed)) = &rdo_rows {
                rows.push(("an RDO level", rdo_rec.clone(), rdo, [Current; 2]));
                rows.push(("signed, an RDO level", rdo_signed.clone(), rdo, [Stale; 2]));
            }
            let mut req = BatchRequest::new(vec![], dir.path().join("out"), Target::Cs);
            for (what, rec, job, [plain, covered]) in &rows {
                for (ev, covers, want) in [
                    (EvScope::Off, false, plain),
                    (
                        EvScope::matching(vec!["bc1".parse().unwrap()]).unwrap(),
                        false,
                        plain,
                    ),
                    (EvScope::All, true, covered),
                ] {
                    req.ev = ev;
                    assert_eq!(
                        ev_covers(&req, rec, job),
                        covers,
                        "{subtype} {policy}: {what}"
                    );
                    let enc = EncoderVersions::current(Bc7Route::Std);
                    let got = currency(rec, job, &enc, &Bc6hMaxNames::current(), covers);
                    assert_eq!(got, *want, "{subtype} {policy}: {what}, {:?}", req.ev);
                }
            }
        }
        // 3.5.0 read a name only as `bc7e-r1-<route>`, so a signed output is an older encode to it, which it keeps.
        let read_by_350 = |tag: &'static str| tag.strip_prefix("bc7e-r1")?.strip_prefix('-');
        assert_eq!(read_by_350(Bc7Route::PdmSigned.name()), None);
        assert_eq!(read_by_350(Bc7Route::Pdm.name()), Some("pdm"));
    }

    /// The `""` rows of `currency_follows_the_owners_rule` stand for what the reader hands `currency`.
    #[test]
    fn a_record_without_engine_version_reads_as_empty() {
        use crate::manifest::MANIFEST_SCHEMA;
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("_sdc")).unwrap();
        let lines = [
            serde_json::json!({ "schema": MANIFEST_SCHEMA, "output": "a.dds" }),
            serde_json::json!({ "schema": MANIFEST_SCHEMA, "output": "b.dds", "engine_version": 3 }),
        ];
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(d.path().join("_sdc").join("manifest.jsonl"), text).unwrap();
        let read = Manifest::at(d.path()).read().unwrap();
        assert_eq!(read.len(), 2);
        for key in ["a.dds", "b.dds"] {
            let entry = output_record(&read, d.path(), &d.path().join(key)).unwrap();
            assert_eq!(entry.engine_version, "", "{key}");
        }
    }

    #[test]
    fn record_age_reads_core_versions() {
        use RecordAge::{New, Old, Unknown};
        let last = MAX_WAS_SLOWEST_THROUGH;
        for v in ["3.0.0", "3.0.0-rc.1", "2.0.0", "1.2.0+x"] {
            assert_eq!(record_age(v, last), Old, "{v}");
        }
        for v in ["3.0.1", "10.0.0", ENGINE_VERSION] {
            assert_eq!(record_age(v, last), New, "{v}");
        }
        for v in ["", "3.0", "a.b.c", "3.0.0.1"] {
            assert_eq!(record_age(v, last), Unknown, "{v}");
        }
    }

    #[test]
    fn encode_current_compares_the_record_with_the_given_type_version() {
        let mk = |enc: Option<&str>, engine: &str| ManifestEntry {
            schema: crate::manifest::MANIFEST_SCHEMA,
            output: "x.dds".into(),
            source_sha256: String::new(),
            sources: vec![],
            profile_sha256: String::new(),
            engine_version: engine.into(),
            encode_version: enc.map(String::from),
            encoders: None,
            preset: None,
            bc1_model: None,
            rdo: None,
            output_stamp: None,
            output_sha256: None,
            copied_from: None,
            raw: serde_json::json!({}),
            raw_line: Box::default(),
        };
        let e = mk(Some("2.0.0"), "2.1.0");
        assert!(encode_current(&e, "2.0.0")); // type unchanged in 2.1.0
        assert!(!encode_current(&e, "2.1.0")); // type bumped in 2.1.0
        for engine in ["0.9.0", "1.0.0", "1.1.0"] {
            assert!(!encode_current(&mk(None, engine), "2.0.0"), "{engine}");
        }
    }

    /// M1: with bytes to spare, the file cap alone holds the next admission until a file finishes.
    #[test]
    fn budget_caps_unfinished_files() {
        let b = Budget::new(u64::MAX, 2);
        b.acquire(1);
        b.acquire(1);
        let admitted = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                b.acquire(1);
                admitted.store(true, Ordering::SeqCst);
            });
            std::thread::sleep(std::time::Duration::from_millis(100));
            assert!(
                !admitted.load(Ordering::SeqCst),
                "third file admitted past the cap"
            );
            b.release(1);
        });
        assert!(admitted.load(Ordering::SeqCst));
        assert_eq!(*lock(&b.used), (2, 2));
    }

    #[test]
    fn target_origin_follows_precedence() {
        let reg = PresetRegistry::builtin().unwrap();
        let chain = reg.chain("vanilla-quality").unwrap();
        let mut req = BatchRequest::new(vec![], "out".into(), Target::Cs);
        let cfg = |t| ConfigFile {
            target: Some(t),
            ..Default::default()
        };
        let (proj, user) = (cfg(Target::Vanilla), cfg(Target::Cs));
        assert_eq!(
            resolve_target(&req, Some(&proj), Some(&user), &chain),
            (Target::Cs, Provenance::User)
        );
        req.target = None;
        assert_eq!(
            resolve_target(&req, Some(&proj), Some(&user), &chain),
            (Target::Vanilla, Provenance::ProjectConfig)
        );
        assert_eq!(
            resolve_target(&req, None, Some(&user), &chain),
            (Target::Cs, Provenance::UserConfig)
        );
        assert_eq!(
            resolve_target(&req, None, None, &chain),
            (
                Target::Vanilla,
                Provenance::Preset("vanilla-quality".into())
            )
        );
        assert_eq!(
            resolve_target(&req, None, None, &[]),
            (Target::Cs, Provenance::Builtin)
        );
    }

    /// Fast re-plan Task 2: one `Prepared` planned twice gives the same plan and events, so `plan_sets` neither
    /// consumes nor changes what it borrows (the cloned `sets`).
    #[test]
    fn prepared_plans_twice_equal() {
        use crate::events::VecSink;
        use image::{ImageBuffer, Luma, Rgb};
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("in/textures/pbr");
        std::fs::create_dir_all(&dir).unwrap();
        ImageBuffer::from_fn(32, 32, |x, y| Rgb([(x * 7) as u8, (y * 5) as u8, 90]))
            .save(dir.join("iron.png"))
            .unwrap();
        for (name, v) in [("iron_roughness.png", 120u8), ("iron_ao.png", 200)] {
            ImageBuffer::from_fn(32, 32, |x, _| Luma([v.wrapping_add(x as u8)]))
                .save(dir.join(name))
                .unwrap();
        }
        let desc = crate::dds::DdsDesc {
            width: 4,
            height: 4,
            format: crate::config::Format::Rgba8,
            srgb: false,
            header: crate::dds::ResolvedHeader::Dx10,
        };
        let dds = crate::dds::dds_bytes(&desc, &[vec![0u8; 64]]).unwrap();
        std::fs::write(dir.join("plain.dds"), dds).unwrap();
        let mut req =
            BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), Target::Cs);
        req.recursive = true;
        let engine = Engine::new().unwrap();
        let cache = AnalysisCache::default();
        let cancel = CancelToken::default();
        let rep = Reporter::new(Arc::new(VecSink::default()), "t");
        let p = engine.prepare(&req, None, None, &rep).unwrap();
        let run = || {
            let sink = Arc::new(VecSink::default());
            let rep = Reporter::new(sink.clone(), "t");
            let plan = engine.plan_sets(&p, None, &rep, &cancel, &cache).unwrap().0;
            let events: Vec<Value> = sink
                .take()
                .into_iter()
                .map(|e| {
                    let mut v = serde_json::to_value(e).unwrap();
                    v.as_object_mut().unwrap().remove("ts");
                    v
                })
                .collect();
            (
                serde_json::to_value(&plan.jobs).unwrap(),
                format!("{:?}", plan.skipped),
                format!("{:?}", plan.failed),
                format!("{:?}", plan.helpers),
                events,
            )
        };
        let (a, b) = (run(), run());
        let jobs = a.0.as_array().unwrap();
        assert!(
            jobs.iter()
                .any(|j| j.get("pack").is_some_and(|v| !v.is_null())),
            "a packed job"
        );
        assert!(a.1.contains("InDdsSkipped"), "a DDS skip: {}", a.1);
        assert!(
            a.4.iter()
                .any(|e| e.to_string().contains("\"set_resolved\"")),
            "set_resolved events"
        );
        assert_eq!(a, b);
    }
}
