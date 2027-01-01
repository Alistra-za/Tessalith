//! Batch requests, caller options and output-folder guards.

use super::error::EngineError;
use crate::codes::Code;
use crate::config::*;
use crate::config_clean::Skipped;
use crate::ev_scope::EvScope;
use crate::overrides::SetOverride;
use crate::policy::*;
use crate::presets::*;
use crate::shader::{MeshAlpha, SetShader, Shader};
use crate::target_file::{Chosen, CommandTargets, TargetId, TargetProblem};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;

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
    // does, and write them under the request's `OverwriteScope` as `if-changed` does. The GUI's re-encode box and
    // `sdc export --on-existing reencode` (XA2).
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
    /// Independent images without project or set operations.
    pub manual: Option<crate::command_wire::Manual>,
    pub inputs: Vec<PathBuf>,
    pub output_root: PathBuf,
    /// `--target`. `None` lets the project config, then the user config, then the selected preset decide, and
    /// finally `cs`; the origin is recorded as `provenance["target"]` of every job.
    pub target: Option<TargetId>,
    /// Folder containing target files. Its presence alone selects nothing.
    pub targets_dir: Option<PathBuf>,
    /// Share one lazy directory snapshot across requests made by the same command.
    /// Leave unset for a session that must see target edits between plans.
    pub command_targets: Option<Arc<CommandTargets>>,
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
    /// An explicit path still names the document for diagnostics and anchors its `[inputs]` aliases.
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
    /// Absolute path keys that may take a command-line file setting. Empty means all inputs.
    /// Separate from write_only, since a selected set must still export its other members.
    pub override_files: BTreeSet<String>,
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
    pub set_shaders: BTreeMap<String, SetShader>,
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
    pub(crate) fn resolve_target(&self, id: &TargetId) -> Result<Chosen, TargetProblem> {
        let folder = self.targets_dir.as_deref();
        match &self.command_targets {
            Some(snapshot) => snapshot.choose(id, folder),
            None => id.resolve(folder),
        }
    }

    /// Keep the installed spelling for display and saving, even when the request used another case.
    pub(super) fn use_installed_id(&mut self, rules: Option<&crate::target_file::TargetRules>) {
        if let Some(rules) = rules.filter(|_| self.target.is_some()) {
            self.target = Some(rules.id.clone());
        }
    }

    /// `export` is the export folder; the request plans under `set_export`'s output root inside it (Note HQ1).
    pub fn new(inputs: Vec<PathBuf>, export: PathBuf, target: Target) -> Self {
        Self::with_target(inputs, export, Some(target.into()))
    }

    /// With no explicit id the configs and preset select the target.
    pub fn with_target(
        inputs: Vec<PathBuf>,
        export: PathBuf,
        target: Option<crate::target_file::TargetId>,
    ) -> Self {
        let mut r = BatchRequest {
            manual: None,
            inputs,
            output_root: PathBuf::new(),
            target,
            targets_dir: None,
            command_targets: None,
            preset: None,
            preset_files: vec![],
            user_config: None,
            user_presets: None,
            project_config: None,
            project_config_inline: None,
            project_skips: vec![],
            plan_only: false,
            overrides: vec![],
            override_files: BTreeSet::new(),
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
    pub(super) fn check_prefixes(&self) -> Result<(), EngineError> {
        // `prepare` names an input that doesn't exist; its prefix would only hide that.
        if self.manual.is_some() || self.inputs.len() < 2 || self.inputs.iter().any(|i| !i.exists())
        {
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
            manual,
            inputs,
            output_root,
            target,
            targets_dir,
            command_targets: _,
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
            override_files,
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
        if let Some(mode) = manual {
            let _ = write!(h, "{mode:?};");
        }
        let target_key = target.as_ref().map(crate::target_file::TargetId::key);
        let fields: [&dyn std::fmt::Debug; 44] = [
            inputs,
            output_root,
            &target_key,
            targets_dir,
            preset,
            preset_files,
            user_config,
            user_presets,
            project_config,
            plan_only,
            overrides,
            override_files,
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
                    &target.as_ref().map(crate::target_file::TargetId::key),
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

#[cfg(test)]
mod tests {
    use super::super::test_support::preview_fixture;
    use super::*;

    /// Note SJ: the manifest and its folder are made in the output root, also by a run with no job.
    #[test]
    fn the_output_root_is_asked_without_any_output() {
        let mut req = BatchRequest::new(vec![], PathBuf::from("out"), Target::Vanilla);
        req.folder_guard = Some(FolderGuard::new(|f| Err(f.display().to_string())));
        let e = req.guard_folders(std::iter::empty()).unwrap_err();
        assert!(e.to_string().contains("out"), "{e}");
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
}
