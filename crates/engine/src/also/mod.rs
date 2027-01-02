//! Track A (DECISIONS Note CN): "Also export as" Vanilla and Complex Material. One export writes `<name> PBR` (the
//! plain cs export, byte for byte), `<name> Vanilla` and `<name> CM` side by side, as three engine runs in sequence.
use crate::api::{
    claim_spec, cleanup_after_failure, currency, ev_covers, kept_note, not_written_events,
    older_encode_tags, read_verdict, refuse_plan_only, refuse_project_files, report_not_written,
    scoped, unmatched_key_line, BatchRequest, BatchSummary, CancelToken, Checked, Currency, Engine,
    EngineError, LowDetailMode, OnExisting, Plan, Presence, Stopped, SKIPPED_EXISTING,
};
use crate::codes::{Code, Warning};
use crate::config::{Format, GraySource, Profile, RawMap, Subtype, Target};
use crate::derive::{
    vanilla_rel, DeriveKind, DeriveMode, DeriveRequest, DeriveSet, LeftOut, LeftOutSet,
};
use crate::encode::route;
use crate::ev_scope::EvScope;
use crate::events::{
    new_batch_id, EngineEvent, EventKind, EventSink, NullSink, PrefixSink, Reporter, SkipKind,
    Stage,
};
use crate::inventory::{cancelled, kept, state_of, to_write, Listing, OutputState};
use crate::manifest::{
    output_key, planned_record, record_path, recorded_route, slash, EncoderVersions, Manifest,
    ManifestEntry, ManifestRecord, ManifestSpelling, RecordedRoute,
};
use crate::pack::{rmaos_channel, ChannelSource, RecipeKind, Slot};
use crate::policy::{JobStatus, Provenance, ResolvedJob, SourceStamp};
use crate::presets::{AlsoTarget, ExportConfig};
use crate::publish::{
    entry_identity, observe, publish, NotWritten, NotWrittenReason, Observation, Outcome, Written,
};
use crate::session::AnalysisCache;
use crate::sets::OutputKey;
use crate::shader::{assign, MapRole, MemberMap, Shader};
use crate::unmade::{files_of, Unmade, Why};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const ALSO_OFF: &str = "Also export is off for this target. Your settings stay in sdc.toml.";

pub(crate) const CUSTOM_TARGET: &str =
    "Also export cannot keep a custom target's format limits. Turn off Also export or choose cs.";

/// One of the three runs of an Also export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Pbr,
    Vanilla,
    Cm,
}

/// What an Also export needs besides the batch request.
#[derive(Debug, Clone)]
pub struct AlsoSpec {
    pub cfg: ExportConfig,
    /// The folder the three output folders are created in (TA10).
    pub location: PathBuf,
    /// The mesh votes were read (TA13).
    pub scanned: bool,
    /// Note RL4: the `output_paths` the PBR folder alone takes. Vanilla and CM write these files to the path given here,
    /// or without one where they would be with no explicit path. The CLI has none.
    pub pbr_only: BTreeMap<OutputKey, Option<PathBuf>>,
}

/// A PBR set's fate in Vanilla and CM that the report lists (a skipped set, ...).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SetNote {
    pub id: String,
    pub why: String,
}

#[derive(Debug, Clone)]
pub struct AlsoSummary {
    /// The phases that ran, in order.
    pub phases: Vec<(Phase, BatchSummary)>,
    /// Vanilla outputs copied from the PBR folder this run (O4).
    pub copied: u32,
    pub sets: Vec<SetNote>,
    pub folders: [PathBuf; 3],
    pub notes: Vec<String>,
    /// Each plan's `helper::report::skipped_lines`, once, then the entries that match nothing in any folder's plan (Note PT):
    /// a `CFG-FILE-UNMATCHED` line per key, then the `Plan::notices`. None of those when the export stops before its last
    /// plan. For the CLI; `notes` also show in the GUI.
    pub helper_lines: Vec<String>,
    /// A cancel stopped the export after this phase.
    pub cancelled_after: Option<Phase>,
    /// The phase an engine error stopped (the PBR run, CN56; the Vanilla or CM plan or run), its message and its exit
    /// code (`EngineError::exit_code`).
    pub error: Option<(Phase, String, i32)>,
    /// Note PT: what that phase did not make, when it stopped after its plan; `phases` holds the lists of the others.
    pub unmade: Vec<Unmade>,
    /// Note PT: the folders that were due after the one a cancel or an error stopped at. No CM when no PBR set is left to
    /// derive.
    pub not_run: Vec<Phase>,
}

/// `b`'s counts added to `a`, its lists concatenated.
fn add(a: &mut BatchSummary, b: &BatchSummary) {
    // No `..`: a field added to `BatchSummary` must fail to compile here until it is summed.
    let BatchSummary {
        converted,
        copied,
        up_to_date,
        checked,
        checked_failed,
        kept_older_encode,
        kept_lower_target,
        skipped,
        skipped_intentional,
        failed,
        validation_failed,
        cancelled,
        cancelled_to,
        not_written,
        unmade,
        invalid,
        ready,
    } = b;
    a.converted += converted;
    a.copied += copied;
    a.up_to_date += up_to_date;
    a.checked += checked;
    a.checked_failed += checked_failed;
    a.kept_older_encode += kept_older_encode;
    a.kept_lower_target += kept_lower_target;
    a.skipped += skipped;
    a.skipped_intentional += skipped_intentional;
    a.failed += failed;
    a.validation_failed += validation_failed;
    a.cancelled.extend(cancelled.iter().cloned());
    a.cancelled_to.extend(cancelled_to.iter().cloned());
    a.not_written.extend(not_written.iter().cloned());
    a.unmade.extend(unmade.iter().cloned());
    a.invalid.extend(invalid.iter().cloned());
    a.ready += ready;
}

impl AlsoSummary {
    /// Every phase's counts summed, the lists concatenated.
    pub fn combined(&self) -> BatchSummary {
        let mut s = BatchSummary::default();
        for (_, p) in &self.phases {
            add(&mut s, p);
        }
        s
    }

    /// [`Self::exit_code_of`] the phases that ran.
    pub fn exit_code(&self) -> i32 {
        self.exit_code_of(&self.combined())
    }

    /// The exit code, `all` being [`Self::combined`], for a caller that has it already. A later phase's engine error
    /// code (2 or 3) when there is one, as a plain export that errors exits with it; else `all`'s, where an export a
    /// cancel stopped before its last phase is partial (1, which beats 4 as in spec §8) even when the phases that ran
    /// were clean.
    pub fn exit_code_of(&self, all: &BatchSummary) -> i32 {
        if let Some((_, _, code)) = &self.error {
            return *code;
        }
        match all.exit_code() {
            0 | 4 if self.cancelled_after.is_some() => 1,
            c => c,
        }
    }
}

/// TA30: `also = ["cm"]` writes the Vanilla folder too.
pub const CM_NEEDS_VANILLA: &str =
    "CM installs on top of Vanilla: the Vanilla folder is written too";
/// TA30: no PBR set to derive.
pub const NO_PBR_SETS: &str = "no PBR sets: Vanilla holds copies only; no CM folder written";
/// C2: a set the user left out.
pub const SKIPPED_SET: &str = "skipped (Skip vanilla/CM for this set)";

/// P2: the CM install text, the one copy the GUI's Review prints. CM never holds `_n` or plain sets (TA7, O4); with
/// Keep metal brightness off it holds only the `_m` files, plus the complex-grass stacks when a PBR grass set is
/// exported (`grass`).
pub fn cm_lines(cfg: &ExportConfig, grass: bool) -> Vec<&'static str> {
    let mut v = vec!["Install the CM folder on top of the Vanilla folder."];
    if !cfg.legacy.keep_metal_brightness {
        v.push(match grass {
            true => {
                "It holds only the `_m` files and the complex-grass stacks of the PBR grass sets."
            }
            false => "It holds only the `_m` files.",
        });
    }
    v
}

/// A path as hash records and folder rules compare it: absolute, `/`-separated, lower-cased (fix/pre-v2's
/// `record_key`).
// shortcut: a junction or 8.3 name is not resolved (no `canonicalize`: the folders may not exist yet); upgrade if a
// user reports it.
fn norm(p: &Path) -> String {
    std::path::absolute(p)
        .unwrap_or_else(|_| p.to_path_buf())
        .to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase()
}

/// The project's folder of records (`generated.json`, `nif-edits`).
const RECORDS: &str = "_sdc";
/// What a project holds beside its sources.
const PROJECT_FILES: [&str; 3] = ["sdc.toml", "sdc-project.toml", RECORDS];

/// Note PX26: `export` is, or lies in, a project file of the opened folder `root` or its folder of records: a folder made
/// in a file's place would keep the project from being opened or saved, and exports would lie among the records. Every
/// spelling that Windows reads as that name counts.
pub(crate) fn project_file_problem(root: &Path, export: &Path) -> Option<String> {
    let export = std::path::absolute(export).unwrap_or_else(|_| export.to_path_buf());
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| norm(p).into());
    let named = |p: &Path| {
        let name = p.file_name()?.to_string_lossy();
        PROJECT_FILES.into_iter().find(|file| match cfg!(windows) {
            true => name.trim_end_matches(['.', ' ']).eq_ignore_ascii_case(file),
            false => name == *file,
        })
    };
    let mut found = export
        .ancestors()
        .filter_map(|p| Some((named(p)?, p.parent()?)));
    let (name, _) = found.find(|(_, folder)| real(folder) == real(root))?;
    let what = match name {
        RECORDS => format!("the project's folder of Tessalith's records ({name})"),
        file => format!("the project file {file}"),
    };
    Some(format!(
        "The export folder must not be {what} or lie in it. Choose another folder."
    ))
}

/// Review Focus 2: discovery skips everything under the output root, so the export folder must not be the opened
/// folder or contain it. A subfolder of the opened folder is fine, unless it takes a project file's place or lies among
/// the records.
pub fn export_folder_problem(root: &Path, export: &Path) -> Option<String> {
    let (r, e) = (norm(root), norm(export));
    (r == e || r.starts_with(&format!("{e}/"))).then(|| {
        "The export folder must not be the opened folder or contain it: Tessalith would not find the sources next time. \
         Choose another folder."
            .to_string()
    })
    .or_else(|| project_file_problem(root, export))
}

/// TA19: the location is not an input folder, and no target folder equals or contains one. A location that contains
/// the opened folder (MO2 `mods\`) is fine.
pub fn check_location(
    inputs: &[PathBuf],
    location: &Path,
    folders: &[PathBuf; 3],
) -> Result<(), String> {
    for r in inputs {
        if norm(r) == norm(location) {
            return Err(
                "The Also export location must not be the opened folder: choose the folder that holds it (for MO2, \
                 the mods folder) or another folder."
                    .into(),
            );
        }
        for f in folders {
            if let Some(p) = export_folder_problem(r, f) {
                return Err(format!("{}: {p}", f.display()));
            }
        }
    }
    Ok(())
}

/// The three folders: the location joined with `folder_names(project)`.
pub fn folders(spec: &AlsoSpec, project: &str) -> [PathBuf; 3] {
    spec.cfg
        .folder_names(project)
        .map(|n| spec.location.join(n))
}

/// The roots of the three manifests, fixed before any phase can change the source layout.
/// A convert project can have an earlier flat manifest in just one folder (Note TO5).
pub fn output_roots(req: &BatchRequest, spec: &AlsoSpec, folders: &[PathBuf; 3]) -> [PathBuf; 3] {
    let Some(input) = req.inputs.first().filter(|p| p.is_dir()) else {
        return folders.clone();
    };
    let convert = req.own_exports.is_empty();
    let own = if convert {
        std::slice::from_ref(&spec.location)
    } else {
        &req.own_exports
    };
    let prefix = crate::discover::root_prefix(input, &folders[0], own);
    let nested =
        convert && !prefix.as_os_str().is_empty() && crate::discover::holds(input, &spec.location);
    folders.each_ref().map(|folder| {
        // An unreadable flat manifest must still stop its phase, never start a new history.
        if nested && !matches!(Manifest::at(folder).checked_metadata(), Ok(None)) {
            folder.clone()
        } else {
            folder.join(&prefix)
        }
    })
}

/// The project name: the first input folder's name (a file input: its folder's).
pub fn project_name(inputs: &[PathBuf]) -> Result<String, EngineError> {
    let first = inputs
        .first()
        .ok_or_else(|| EngineError::Usage("Also export needs an input folder".into()))?;
    let abs = std::path::absolute(first).unwrap_or_else(|_| first.clone());
    let dir = if abs.is_file() {
        abs.parent().map(Path::to_path_buf).unwrap_or(abs)
    } else {
        abs
    };
    dir.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| EngineError::Usage(format!("{} has no folder name", dir.display())))
}

/// The final folder names, compared pairwise ASCII/Unicode case-folded once the project name is known (closes the
/// CN31 shortcut): a custom name equal to another folder's default is refused, naming the custom key.
pub fn check_names(cfg: &ExportConfig, project: &str) -> Result<(), String> {
    let names = cfg.folder_names(project);
    let custom = [
        cfg.names.pbr.is_some(),
        cfg.names.vanilla.is_some(),
        cfg.names.cm.is_some(),
    ];
    const KEYS: [&str; 3] = ["pbr", "vanilla", "cm"];
    for (a, b) in [(0, 1), (0, 2), (1, 2)] {
        if names[a].to_lowercase() == names[b].to_lowercase() {
            let keys: Vec<String> = [a, b]
                .into_iter()
                .filter(|&i| custom[i])
                .map(|i| format!("export.names.{}", KEYS[i]))
                .collect();
            return Err(format!(
                "{}: two of the three folders would both be named {:?}",
                keys.join(" and "),
                names[a]
            ));
        }
    }
    Ok(())
}

/// I1: a plan-time error job of a derived output: a derive recipe's (`recipe:<kind>`) on a member of a PBR set.
fn derive_error(j: &ResolvedJob, members: &BTreeSet<&Path>) -> bool {
    matches!(j.status, JobStatus::Error { .. })
        && members.contains(j.input.as_path())
        && matches!(j.provenance.get("subtype"), Some(Provenance::Recipe(id)) if DeriveKind::ALL.iter().any(|k| k.id() == id))
}

/// A set the Vanilla plan skipped whole (`DERIVE-DDS-SOURCE`, `DERIVE-NO-ALBEDO`), read before the plan runs: one
/// `SetNote` with the skip's reason (the last one when several members were skipped).
fn skipped_sets(plan: &Plan, sets: &[DeriveSet]) -> Vec<SetNote> {
    sets.iter()
        .filter_map(|s| {
            let why = plan.skipped.iter().rfind(|k| {
                matches!(k.code, Some(Code::DeriveDdsSource | Code::DeriveNoAlbedo))
                    && s.members.contains(&k.path)
            })?;
            Some(SetNote {
                id: s.id.clone(),
                why: why.reason.clone(),
            })
        })
        .collect()
}

/// The PBR sets of the PBR phase's plan (TA11: picked `pbr`, `pbr_landscape` or `pbr_grass`) by the slot rule (Task 4
/// Step 3): albedo and normal by `assign` on the set's own shader spec; the scalars from a packed `_rmaos`, else the
/// `_rmaos` member by channel, else the defaults; the height from a packed `_p`, else the `_p` member's R. A set whose
/// id is in `skip` gives a `SetNote` and its members go in the second list (`DeriveRequest::drop`).
pub fn derive_sets(
    pbr: &Plan,
    skip: &BTreeSet<String>,
) -> (Vec<DeriveSet>, Vec<PathBuf>, Vec<SetNote>) {
    derive_sets_naming(pbr, skip, None)
}

/// A set's jobs without its packed outputs, and the role each fills in the PBR shader, in the same order.
struct SetRoles<'a> {
    shader: Shader,
    plain: Vec<&'a ResolvedJob>,
    roles: Vec<Option<&'static MapRole>>,
}

impl<'a> SetRoles<'a> {
    fn of(shader: Shader, jobs: &[&'a ResolvedJob]) -> Self {
        let plain: Vec<&ResolvedJob> = jobs.iter().copied().filter(|j| j.pack.is_none()).collect();
        let maps: Vec<MemberMap> = plain
            .iter()
            .map(|j| MemberMap {
                name: j
                    .output
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                suffix: None,
                subtype: Some(j.profile.subtype),
            })
            .collect();
        let roles = assign(shader.spec_for(Target::Cs), &maps);
        SetRoles {
            shader,
            plain,
            roles,
        }
    }

    fn all<'s>(&'s self, label: &'s str) -> impl Iterator<Item = &'a ResolvedJob> + 's {
        self.plain
            .iter()
            .zip(&self.roles)
            .filter(move |(_, r)| r.is_some_and(|r| r.label == label))
            .map(|(j, _)| *j)
    }

    fn role(&self, label: &str) -> Option<&'a ResolvedJob> {
        self.all(label).next()
    }

    /// Note JS4 (N-8): on pbr and pbr_grass the `_n` role takes any tangent-space normal; prefer the `pbr_normal`, then
    /// `normal`, then `landscape_normal`, so a set that had a `pbr_normal` keeps its source. PBR Landscape keeps its
    /// first-in-order `_n`, as before.
    fn normal(&self) -> Option<&'a ResolvedJob> {
        if !matches!(self.shader, Shader::Pbr | Shader::PbrGrass) {
            return self.role("_n");
        }
        [
            Subtype::PbrNormal,
            Subtype::Normal,
            Subtype::LandscapeNormal,
        ]
        .into_iter()
        .find_map(|st| self.all("_n").find(|j| j.profile.subtype == st))
    }
}

/// Note PT: the files the outputs of a left-out set would be named after: the ones a derived set takes. A DDS has
/// no job and so no role: it is taken by its suffix where no job fills the role.
fn left_out_set(
    pbr: &Plan,
    shader: Shader,
    jobs: &[&ResolvedJob],
    skipped: &[&crate::api::SkippedFile],
) -> LeftOutSet {
    let roles = SetRoles::of(shader, jobs);
    let dds = |want: &[Option<&str>]| {
        skipped
            .iter()
            .filter(|s| s.code == Some(Code::InDdsSkipped))
            .map(|s| &s.path)
            .find(|p| {
                let stem = p.file_stem().unwrap_or_default().to_string_lossy();
                let split = crate::group::split_suffix_with(&stem, pbr.registry.alias_table());
                want.contains(&split.suffix.as_deref())
            })
            .cloned()
    };
    LeftOutSet {
        albedo: (roles.role("albedo").map(|j| j.input.clone())).or_else(|| dds(&[None, Some("d")])),
        normal: (roles.normal().map(|j| j.input.clone())).or_else(|| dds(&[Some("n")])),
    }
}

/// Note SW2: whether the derivation reads or keeps the map `path`: not an emissive, coat, subsurface or fuzz map.
fn derive_reads(path: &Path, aliases: &BTreeMap<String, String>) -> bool {
    use crate::group::VocabRole::{CoatColour, Emissive, PackingInput};
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let suffix = crate::group::split_suffix_with(&stem, aliases).suffix;
    let role = crate::group::vocab_of(&stem).map(|v| v.role);
    !matches!(suffix.as_deref(), Some("g" | "s" | "cnr" | "f"))
        && !matches!(
            role,
            Some(Emissive | CoatColour | PackingInput(RawMap::Fuzz))
        )
}

/// [`derive_sets`]; with `left_out`, also what the sets left out would have been named after.
fn derive_sets_naming(
    pbr: &Plan,
    skip: &BTreeSet<String>,
    mut left_out: Option<&mut Vec<LeftOutSet>>,
) -> (Vec<DeriveSet>, Vec<PathBuf>, Vec<SetNote>) {
    let root = &pbr.request.output_root;
    let skip: BTreeSet<String> = skip
        .iter()
        .map(|id| crate::sets::set_key(root, id))
        .collect();
    let (mut out, mut drop, mut notes) = (vec![], vec![], vec![]);
    // Only a PBR-family set derives; a plan with none, or the jobs of the other sets, is never indexed.
    let eligible: HashSet<&str> = (pbr.shaders.iter())
        .filter(|(_, p)| p.shader.is_pbr_family())
        .map(|(k, _)| k.as_str())
        .collect();
    if eligible.is_empty() {
        return (out, drop, notes);
    }
    // Backlog T26: a member that failed to load has no job; `FailedFile::set` names its set (final sets).
    let mut failed_in: BTreeMap<&str, usize> = BTreeMap::new();
    for set in pbr.failed.iter().filter_map(|f| f.set.as_deref()) {
        *failed_in.entry(set).or_default() += 1;
    }
    // Each set's jobs and skipped files, in plan order, so a set reads its own without scanning the plan.
    let mut jobs_of: HashMap<&str, Vec<&ResolvedJob>> = HashMap::new();
    visit!(DerivedBuilds, 1);
    for j in pbr
        .jobs
        .iter()
        .filter(|j| j.offer.extra.is_none() && eligible.contains(j.set_key.as_str()))
    {
        visit!(DerivedKeys, 1);
        jobs_of.entry(j.set_key.as_str()).or_default().push(j);
    }
    let mut skipped_of: HashMap<&str, Vec<&crate::api::SkippedFile>> = HashMap::new();
    for s in &pbr.skipped {
        if pbr.extra_slot(&s.path).is_some() {
            continue;
        }
        visit!(DerivedKeys, 1);
        if let Some(key) = s.set.as_deref().filter(|k| eligible.contains(k)) {
            skipped_of.entry(key).or_default().push(s);
        }
    }
    for (key, pick) in &pbr.shaders {
        let Some(shader) = pick.shader.builtin().filter(|s| s.is_pbr_family()) else {
            continue;
        };
        visit!(DerivedKeys, 1);
        let jobs: &[&ResolvedJob] = jobs_of.get(key.as_str()).map_or(&[], Vec::as_slice);
        let set_skipped = skipped_of.get(key.as_str()).map_or(&[][..], Vec::as_slice);
        let mut leave_out = || {
            if let Some(l) = left_out.as_deref_mut() {
                l.push(left_out_set(pbr, shader, jobs, set_skipped));
            }
        };
        let mut members: Vec<PathBuf> = vec![];
        for j in jobs {
            match &j.pack {
                Some(pk) => members.extend(pk.sources.iter().map(|s| s.path.clone())),
                None => members.push(j.input.clone()),
            }
            // Note DY: a helper filling this job's alpha is a member too (derived jobs never take a fill).
            members.extend(j.fill.iter().map(|f| f.source.path.clone()));
            // Notes HS6, PY7: a refused recipe's job lists the sources it could not join; they are members too.
            for w in (j.warnings.iter())
                .filter(|w| matches!(w.code, Code::PackSizeMismatch | Code::InDuplicate))
            {
                let found = w.data["sources"].as_array().into_iter().flatten();
                members.extend(found.filter_map(|s| s["path"].as_str()).map(PathBuf::from));
            }
        }
        members.extend(set_skipped.iter().map(|s| s.path.clone()));
        members.sort();
        members.dedup();
        let id = crate::sets::set_id(root, key);
        if skip.contains(key) {
            leave_out();
            drop.extend(members);
            notes.push(SetNote {
                id,
                why: SKIPPED_SET.into(),
            });
            continue;
        }
        // Note HS6: a job with an Error status (a failed recipe) is a failed map as well. So is one that lost its slot or
        // output path to another (IN-DUPLICATE): derived from the rest, its place would be a default value.
        let n = failed_in.get(key.as_str()).copied().unwrap_or(0)
            + set_skipped
                .iter()
                .filter(|s| s.code == Some(Code::InDuplicate))
                .filter(|s| {
                    let name = pbr.read_as.get(&s.path).unwrap_or(&s.path);
                    derive_reads(name, pbr.registry.alias_table())
                })
                .count()
            + jobs
                .iter()
                .filter(|j| matches!(j.status, JobStatus::Error { .. }))
                .count();
        if n > 0 {
            leave_out();
            drop.extend(members);
            notes.push(SetNote {
                id,
                why: format!(
                    "not derived: {n} map{} failed in the PBR export",
                    if n == 1 { "" } else { "s" }
                ),
            });
            continue;
        }
        // CN99 (owner ruling): Also derives only from a set the PBR export converts. A member still waiting for a
        // decision (`Unresolved`, or `Blocked` by an unacknowledged code: the GUI's "undecided") leaves the set out,
        // as a skipped set is.
        let undecided = jobs
            .iter()
            .filter(|j| {
                matches!(
                    j.status,
                    JobStatus::Unresolved { .. } | JobStatus::Blocked { .. }
                )
            })
            .count();
        if undecided > 0 {
            leave_out();
            drop.extend(members);
            notes.push(SetNote {
                id,
                why: format!(
                    "not derived: {undecided} map{} undecided in the PBR export",
                    if undecided == 1 { "" } else { "s" }
                ),
            });
            continue;
        }
        let roles = SetRoles::of(shader, jobs);
        let role = |label: &str| roles.role(label);
        let albedo = role("albedo");
        let normal = roles.normal();
        let rmaos_member = role("_rmaos");
        let packed = |k: RecipeKind| {
            jobs.iter()
                .find_map(|j| j.pack.as_ref().filter(|p| p.kind == k))
        };
        let channel = |slot: Slot, default: f32| match (packed(RecipeKind::Rmaos), rmaos_member) {
            (Some(pk), _) => pk.channels[rmaos_channel(slot).unwrap_or(0) as usize].clone(),
            (None, Some(j)) => ChannelSource::Source {
                path: j.input.clone(),
                role: RawMap::Rmaos,
                invert: false,
                channel: rmaos_channel(slot),
            },
            (None, None) => ChannelSource::Default { value: default },
        };
        let rough_default = albedo.map_or(0.5, |a| a.profile.packing.roughness_default);
        let height = match (packed(RecipeKind::Parallax), role("_p")) {
            (Some(pk), _) => Some(pk.channels[0].clone()),
            (None, Some(j)) => Some(ChannelSource::Source {
                path: j.input.clone(),
                role: RawMap::Height,
                invert: false,
                channel: None,
            }),
            _ => None,
        };
        // Final review I1: `_curves` and cavity are raw maps, planned as packing inputs (CN3).
        let raw = |want: RawMap| {
            roles.plain.iter().find_map(|j| match j.status {
                JobStatus::PackingInput { role } if role == want => {
                    // Backlog T27: the hand-set `helper.invert` / `helper.read`, as the pack loop applies them.
                    let h = pbr.helpers.iter().find(|h| h.path == j.input);
                    Some(ChannelSource::Source {
                        path: j.input.clone(),
                        role,
                        invert: h.is_some_and(|h| h.invert),
                        channel: h.and_then(|h| h.read).map(|r| r.channel()),
                    })
                }
                _ => None,
            })
        };
        let dds: Vec<PathBuf> = members
            .iter()
            .filter(|m| m.extension().is_some_and(|e| e.eq_ignore_ascii_case("dds")))
            .cloned()
            .collect();
        if !dds.is_empty() {
            leave_out();
        }
        out.push(DeriveSet {
            id,
            shader,
            dds,
            members,
            albedo: albedo.map(|j| j.input.clone()),
            albedo_subtype: albedo.map(|j| j.profile.subtype),
            normal_subtype: normal.map(|j| j.profile.subtype),
            normal: normal.map(|j| j.input.clone()),
            rough: channel(Slot::Roughness, rough_default as f32),
            metal: channel(Slot::Metallic, 0.0),
            ao: channel(Slot::Ao, 1.0),
            height,
            curves: raw(RawMap::Curves),
            cavity: raw(RawMap::Cavity),
            kept_maps: ["_noise", "_detail"]
                .into_iter()
                .filter_map(role)
                .map(|j| j.input.clone())
                .collect(),
            // The raw maps are read as the set's packed output reads them (Note FM36).
            gray: packed(RecipeKind::Rmaos)
                .or_else(|| packed(RecipeKind::Parallax))
                .map_or(GraySource::R, |pk| pk.gray),
        });
    }
    (out, drop, notes)
}

/// O4: the Vanilla job writes what its cs twin wrote, so the PBR folder's file can be copied: both ready, same input,
/// the same key relative to their roots (the cs key folded by `vanilla_rel`, TA12; O6's landscape `_p`), the same
/// pack, bake, cube and helper fill (Note NS20), not derived, the same profile but for the target, and the same BC7
/// route (Notes NL5, NR3b, PC4): a twin that took direction weights is copied when its vanilla job takes them too, and
/// differs only where one twin's path excludes it (`textures/terrain/`, or an alpha-removed `normal` under
/// `textures/landscape/`, Note NR12).
pub fn same_identity(cs: &ResolvedJob, cs_root: &Path, van: &ResolvedJob, van_root: &Path) -> bool {
    let folded = vanilla_rel(Path::new(&output_key(cs_root, &cs.output)), &cs.game_path)
        .to_string_lossy()
        .replace('\\', "/");
    matches!(cs.status, JobStatus::Ready)
        && matches!(van.status, JobStatus::Ready)
        && cs.input == van.input
        && folded == output_key(van_root, &van.output)
        && cs.pack == van.pack
        && cs.bake == van.bake
        && cs.fill == van.fill
        && cs.cube == van.cube
        && van.derive.is_none()
        && Profile {
            target: Target::Cs,
            ..van.profile.clone()
        } == cs.profile
        && route(cs) == route(van)
}

/// Drops batch-level warnings (no job key) of the Vanilla and CM phases: each re-plans the same inputs, and the PBR
/// phase already reported them (review M7).
struct NoBatchWarnings(Arc<dyn EventSink>);

impl EventSink for NoBatchWarnings {
    fn emit(&self, ev: &EngineEvent) {
        if !(ev.job.is_none() && matches!(ev.kind, EventKind::Warning(_))) {
            self.0.emit(ev);
        }
    }
}

/// Drops from `unmade` each unreadable entry whose path is in `seen`, and adds the others to it. `unread` gives the
/// path of an entry's text: the text holds a reason too, which can be another one the next time, and a path can hold
/// `: `.
fn keep_new_unread(
    unread: &[(PathBuf, String)],
    unmade: &mut Vec<Unmade>,
    seen: &mut BTreeSet<PathBuf>,
) {
    let paths: HashMap<&str, &PathBuf> = unread.iter().map(|(p, t)| (t.as_str(), p)).collect();
    unmade.retain(|u| {
        let path = || u.reason.clone().into();
        u.why != Why::Unreadable
            || seen.insert(
                paths
                    .get(u.reason.as_str())
                    .map_or_else(path, |p| (*p).clone()),
            )
    });
}

/// A job as its events name it: its key and its input.
type Ended = (String, Option<String>);

/// A folded key can name distinct files on disk. Keep their original paths for the final walk.
type WrittenFiles = BTreeMap<String, Vec<PathBuf>>;

/// P4: the files (keys relative to the phase's folder, as the walk makes them) a phase wrote, found up to date or
/// kept under `--on-existing skip`, copies included. It is the first sink under the phase's `Reporter`.
struct Recorder {
    inner: Arc<dyn EventSink>,
    keys: Arc<Mutex<WrittenFiles>>,
    folder: PathBuf,
    /// The keys of the planned outputs, by [\Ended\]: only the output says where a job writes, as a relative
    /// folder's spelling can start a job key too, so two jobs can share one. An up-to-date or skip event names those two.
    planned: Mutex<HashMap<Ended, Vec<PathBuf>>>,
}

impl EventSink for Recorder {
    fn emit(&self, ev: &EngineEvent) {
        if let Some(k) = &ev.job {
            match &ev.kind {
                EventKind::FilePlanned { job } => {
                    let output = job.output.clone();
                    let mut planned = crate::api::lock(&self.planned);
                    let job = (k.clone(), ev.path.clone());
                    planned.entry(job).or_default().push(output);
                }
                EventKind::FileDone { output, .. } => {
                    let written = output_key(&self.folder, Path::new(output));
                    crate::api::lock(&self.keys)
                        .entry(written)
                        .or_default()
                        .push(output.into());
                }
                EventKind::FileSkipped {
                    kind: SkipKind::UpToDate | SkipKind::OnExistingSkip,
                    ..
                } => {
                    let job = (k.clone(), ev.path.clone());
                    if let Some(outputs) = crate::api::lock(&self.planned).get(&job) {
                        let mut keys = crate::api::lock(&self.keys);
                        for path in outputs {
                            keys.entry(output_key(&self.folder, path))
                                .or_default()
                                .push(path.clone());
                        }
                    }
                }
                _ => {}
            }
        }
        self.inner.emit(ev);
    }
}

/// Final review I3: a file in an output folder that this run did not write or find up to date. It is kept (Tessalith
/// never deletes) and reported.
pub const NOT_WRITTEN: &str = "not written by this export; kept as it is";

/// Every file under `folder` but `_sdc` folders and leftover `.sdc-*.tmp` files (08d-3), and the first path that could
/// not be read, with why. Such a path is left out and the walk goes on (Note NW4); one that is gone is no failure. A
/// `cancel` ends the walk at the next entry (Note PX), and the list is then not whole.
fn folder_files(
    folder: &Path,
    cancel: &CancelToken,
) -> (Vec<PathBuf>, Option<(PathBuf, std::io::Error)>) {
    let mut unread = None;
    let mut failed = |p: &Path, e: std::io::Error| {
        if e.kind() != std::io::ErrorKind::NotFound && unread.is_none() {
            unread = Some((p.to_path_buf(), e));
        }
    };
    let (mut out, mut todo) = (vec![], vec![]);
    // Note NW4: a linked folder (junction or directory symlink), the root included, is neither walked nor listed: it
    // can loop or lead outside the output folder. A file link is listed.
    match std::fs::symlink_metadata(folder) {
        Ok(m) if is_linked_dir(&m, folder) => {}
        Ok(_) => todo.push(folder.to_path_buf()),
        Err(e) => failed(folder, e),
    }
    'walk: while let Some(d) = todo.pop() {
        // An empty folder has no entry to ask at.
        if cancel.is_cancelled() {
            break;
        }
        crate::publish::walk_folder(&d);
        let entries = match std::fs::read_dir(&d) {
            Ok(entries) => entries,
            Err(e) => {
                failed(&d, e);
                continue;
            }
        };
        for e in entries {
            if cancel.is_cancelled() {
                break 'walk;
            }
            let p = match e {
                Ok(e) => e.path(),
                Err(e) => {
                    failed(&d, e);
                    continue;
                }
            };
            crate::publish::walk_entry(&p);
            let meta = match std::fs::symlink_metadata(&p) {
                Ok(m) => m,
                Err(e) => {
                    failed(&p, e);
                    continue;
                }
            };
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            if is_linked_dir(&meta, &p) {
                continue;
            }
            if meta.is_dir() {
                // Note HQ1: the manifest sits in the output root, which can be below the folder.
                if !name.eq_ignore_ascii_case("_sdc") {
                    todo.push(p);
                }
            } else if !(name.starts_with(".sdc-") && name.ends_with(".tmp")) {
                out.push(p);
            }
        }
    }
    (out, unread)
}

/// Whether `meta` (of `path` itself, links not followed) is a junction or directory symlink. On Windows the
/// directory attribute of the link's own metadata says so without resolving the target.
fn is_linked_dir(meta: &std::fs::Metadata, path: &Path) -> bool {
    // `is_symlink` is true only for name-surrogate reparse points (symlinks and junctions): a cloud placeholder or a
    // dedup folder carries another tag and is walked as the plain folder it is.
    if !meta.file_type().is_symlink() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;
        let _ = path;
        meta.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0
    }
    #[cfg(not(windows))]
    {
        std::fs::metadata(path).is_ok_and(|m| m.is_dir())
    }
}

fn folder_name(folder: &Path) -> String {
    folder
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn matches_written(paths: &[PathBuf], file: &Path) -> bool {
    paths.iter().any(|p| p == file)
        || entry_identity(file).is_ok_and(|id| {
            paths
                .iter()
                .any(|p| entry_identity(p).is_ok_and(|written| written == id))
        })
}

/// Final review I3: in each folder that ran, every file this run did not write or find up to date (`keys`) is kept
/// and gets a `NOT_WRITTEN` note. Files the walk could not see get one note for the folder. A walk
/// `cancel` cut short adds no note, not even for the folders before the cut (Note PX).
fn note_unwritten_files(s: &mut AlsoSummary, keys: &[WrittenFiles; 3], cancel: &CancelToken) {
    let mut notes = vec![];
    let ran: Vec<usize> = s.phases.iter().map(|(p, _)| *p as usize).collect();
    for i in ran {
        let folder = s.folders[i].clone();
        let name = folder_name(&folder);
        let (files, unread) = folder_files(&folder, cancel);
        if cancel.is_cancelled() {
            return;
        }
        // A lone file under the output's name is the output, whatever the ASCII case of its folders. Any other
        // spelling, or a second file, is compared by identity.
        let named = |paths: &[PathBuf], f: &Path| {
            let f = slash(f);
            paths.iter().any(|p| slash(p).eq_ignore_ascii_case(&f))
        };
        let mut first = HashMap::new();
        let mut left = Vec::new();
        for file in files {
            let Some((key, paths)) = keys[i].get_key_value(&output_key(&folder, &file)) else {
                left.push(file);
                continue;
            };
            match first.entry(key) {
                std::collections::hash_map::Entry::Vacant(slot) if named(paths, &file) => {
                    slot.insert(Some(file));
                }
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(None);
                    if !matches_written(paths, &file) {
                        left.push(file);
                    }
                }
                std::collections::hash_map::Entry::Occupied(mut slot) => {
                    for f in slot.get_mut().take().into_iter().chain([file]) {
                        if !matches_written(paths, &f) {
                            left.push(f);
                        }
                    }
                }
            }
        }
        left.sort();
        for f in left {
            let rel = slash(f.strip_prefix(&folder).unwrap_or(&f));
            notes.push(format!("{name}/{rel}: {NOT_WRITTEN}"));
        }
        if let Some((p, e)) = unread {
            notes.push(format!(
                "{name}: some files could not be listed ({}: {e}); they are kept as they are",
                p.display()
            ));
        }
    }
    s.notes.append(&mut notes);
}

/// Buffers a phase's planning events until the plan is filtered, then forwards the kept ones and everything after.
struct Gate {
    inner: Arc<dyn EventSink>,
    held: Mutex<Option<Vec<EngineEvent>>>,
}

impl Gate {
    fn release(&self, keep: impl Fn(&EngineEvent) -> bool) {
        let held = crate::api::lock(&self.held).take().unwrap_or_default();
        for ev in held.iter().filter(|e| keep(e)) {
            self.inner.emit(ev);
        }
    }
}

impl EventSink for Gate {
    fn emit(&self, ev: &EngineEvent) {
        match crate::api::lock(&self.held).as_mut() {
            Some(v) => v.push(ev.clone()),
            None => self.inner.emit(ev),
        }
    }
}

/// A Vanilla job taken out of the plan to be copied from the PBR folder: the twin's current record and file.
struct Copy {
    job: ResolvedJob,
    twin: ManifestEntry,
    twin_output: PathBuf,
}

/// Note PC5: whether the copy's record `e` holds what a later run judges it by as a copy made now would: the twin's
/// profile hash, today's encode version and encoder tags, and on BC7 this job's route. A twin encoded again to the same
/// bytes moves them. Beside a twin whose record has no hash only the route is asked.
fn records_the_encode(e: &ManifestEntry, c: &Copy, encoders: &EncoderVersions) -> bool {
    let p = &c.job.profile;
    let rec = e.encoders.as_ref();
    let fixes = (p.format == Format::Bc7)
        .then(|| recorded_route(rec.and_then(|r| r.bc7e_fixes.as_deref())));
    fixes.is_none_or(|f| f == RecordedRoute::Is(route(&c.job)))
        && (c.twin.output_sha256.is_none()
            || (e.profile_sha256 == c.twin.profile_sha256
                && rec.is_some_and(|r| !older_encode_tags(e, r, fixes, p, encoders))))
}

/// What a copy's destination and its record say before the twin is read.
enum CopyLook {
    /// `--on-existing skip` keeps what is there.
    Skip,
    UpToDate,
    /// `refresh`: the record alone is out of date (Note PC5), so equal bytes count as up to date.
    Write {
        refresh: bool,
    },
}

/// The destination's one metadata call: what is there, its stamp, and what the copy's record `mine` makes of it. Only
/// `NotFound` is absent; a failed query is unknown (FS-C10).
fn look_at_copy(
    c: &Copy,
    mine: Option<&ManifestEntry>,
    req: &BatchRequest,
    encoders: &EncoderVersions,
) -> (Presence, Option<SourceStamp>, CopyLook) {
    let (presence, dest_stamp) = match std::fs::metadata(&c.job.output) {
        Ok(m) => (Presence::Present, SourceStamp::of_metadata(&m)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Presence::Absent, None),
        Err(_) => (Presence::Unknown, None),
    };
    let mut look = CopyLook::Write { refresh: false };
    if dest_stamp.is_some() {
        match req.on_existing {
            OnExisting::Skip => look = CopyLook::Skip,
            // JA11: re-encoding the PBR twin can leave its bytes and stamp unchanged.
            OnExisting::IfChanged | OnExisting::Reencode
                if mine.is_some_and(|e| {
                    e.sources == c.twin.sources
                        && e.source_sha256 == c.twin.source_sha256
                        && e.copied_from.is_some()
                        && e.copied_from == SourceStamp::of(&c.twin_output)
                        && e.output_stamp == dest_stamp
                        // Note PC5: a twin encoded again can keep its size and time.
                        && (c.twin.output_sha256.is_none()
                            || e.output_sha256 == c.twin.output_sha256)
                }) =>
            {
                look = match mine.is_some_and(|e| records_the_encode(e, c, encoders)) {
                    true => CopyLook::UpToDate,
                    false => CopyLook::Write { refresh: true },
                };
            }
            _ => {}
        }
    }
    (presence, dest_stamp, look)
}

/// The twin's bytes, proved to be the recorded ones (Note NS20), and its record as the copy's is made from it. `Err`: the
/// stage and the text the copy fails with.
fn read_twin(c: &Copy) -> Result<(Vec<u8>, ManifestRecord), (Stage, String)> {
    let twin = || slash(&c.twin_output);
    crate::publish::reading(&c.twin_output);
    let bytes =
        std::fs::read(&c.twin_output).map_err(|e| (Stage::Load, format!("{}: {e}", twin())))?;
    let recorded = c.twin.output_sha256.as_deref();
    if recorded.is_some_and(|sha| sha != crate::publish::sha256_hex(&bytes)) {
        return Err((
            Stage::Load,
            format!(
                "{}: the PBR file changed since it was checked; export again",
                twin()
            ),
        ));
    }
    let rec = <ManifestRecord as serde::Deserialize>::deserialize(&c.twin.raw)
        .map_err(|e| (Stage::Write, format!("the PBR record cannot be read: {e}")))?;
    Ok((bytes, rec))
}

/// Note PX: what [`do_copies`] would make of `c`, by its own checks in its order, with nothing written. `Err`: a cancel.
fn copy_state(
    c: &Copy,
    existing: &BTreeMap<String, ManifestEntry>,
    encoders: &EncoderVersions,
    req: &BatchRequest,
    cancel: &CancelToken,
    list: &mut Listing,
) -> Result<OutputState, EngineError> {
    let output = &c.job.output;
    let mine = planned_record(existing, req, output);
    let (presence, stamp, look) = look_at_copy(c, mine, req, encoders);
    let refresh = match look {
        CopyLook::Skip => return Ok(OutputState::Kept(SKIPPED_EXISTING.into())),
        CopyLook::UpToDate => return Ok(OutputState::Current),
        CopyLook::Write { refresh } => refresh,
    };
    list.copy_record();
    let twin = match read_twin(c) {
        // A recorded hash was proved just now.
        Ok((bytes, _)) => match &c.twin.output_sha256 {
            Some(sha) => sha.clone(),
            None => crate::publish::sha256_hex(&bytes),
        },
        Err((_, error)) => return Ok(OutputState::Failed(error)),
    };
    // Each of the two files can be large.
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    // `publish` refuses a link and a folder before it reads, then adopts equal bytes whoever wrote them.
    let at = to_write(req, output);
    if !matches!(at, OutputState::WillWrite { .. }) {
        return Ok(at);
    }
    let observed = match presence {
        Presence::Absent => Observation::Absent,
        _ => observe(output),
    };
    if let Observation::Unreadable(e) = &observed {
        return Ok(kept(NotWrittenReason::Unreadable(e.clone())));
    }
    if matches!(&observed, Observation::Present { sha256 } if *sha256 == twin) {
        return Ok(if refresh { OutputState::Current } else { at });
    }
    let (verdict, ownership) = read_verdict(req, output, mine, stamp, observed.clone());
    let seen = Some(observed);
    Ok(state_of(req, output, verdict, ownership.as_ref(), seen))
}

/// The copy rule (O4, TA25): publish each copy into the Vanilla folder through `publish::publish` and append its
/// record, under `on_existing` and the request's overwrite scope (Note LY). The destination is observed once: one
/// metadata call at the stamp lookup and, after the skip and up-to-date checks, one hash before the twin is read.
/// `publish` replaces it only when it was present then and the copy's own record, or the scope, makes it ours: a file
/// kept is listed in `sum.not_written` (and counted in `sum.skipped`), and the caller carries the list into the
/// phase's run. Copies due under a refused lock return to `plan` as not started. Each completed copy has one terminal
/// event and counts in `sum`. The record is the twin's (cs profile, hash and preset included; Note CN33, review L1),
/// with the hash and stamp of the file published. `existing` holds the records the copies were chosen by. A newer one
/// could vouch for a file chosen without it (Note PB3).
/// `encoders` is today's names. A copy whose record alone is out of date (Note PC5) takes the same path: its bytes are
/// proved equal and adopted, its record is written again, and it counts as up to date (Note NS20).
fn do_copies(
    copies: Vec<Copy>,
    existing: &BTreeMap<String, ManifestEntry>,
    encoders: &EncoderVersions,
    plan: &mut Plan,
    rep: &Reporter,
    cancel: &CancelToken,
    sum: &mut BatchSummary,
) -> Result<u32, EngineError> {
    let req = &plan.request;
    let root = &req.output_root;
    if let Err(e) = req.guard_folders(copies.iter().map(|c| c.job.output.as_path())) {
        plan.jobs.extend(copies.into_iter().map(|c| c.job));
        return Err(e);
    }
    crate::publish::before_copies(root);
    plan.sources.look_again();
    let manifest = Manifest::at(root);
    let mut copied = 0;
    let mut appendable = None;
    for c in copies {
        let job = &c.job;
        let key = output_key(root, &job.output);
        let emit =
            |kind: EventKind| rep.emit_job(Some(&key), Some(&job.set_key), Some(&job.input), kind);
        if req.dry_run {
            if !cancel.is_cancelled() && crate::api::write_conflict(req, &job.output).is_none() {
                copied += 1;
            }
            // Let the batch check the path and count the copy in its dry-run total.
            plan.jobs.push(c.job);
            continue;
        }
        if cancel.is_cancelled() {
            sum.cancel(job);
            continue;
        }
        let mine = planned_record(existing, req, &job.output);
        let (presence, dest_stamp, look) = look_at_copy(&c, mine, req, encoders);
        let skipped = |sum: &mut BatchSummary, kind: SkipKind, code, reason: String| {
            emit(EventKind::FileSkipped {
                kind,
                code,
                reason,
                check_passed: None,
                not_written: None,
            });
            sum.skipped += 1;
        };
        let up_to_date = |sum: &mut BatchSummary| {
            sum.up_to_date += 1;
            emit(EventKind::FileSkipped {
                kind: SkipKind::UpToDate,
                code: None,
                reason: "up to date".into(),
                check_passed: None,
                not_written: None,
            });
        };
        let refresh = match look {
            CopyLook::Skip => {
                let reason = SKIPPED_EXISTING;
                skipped(sum, SkipKind::OnExistingSkip, None, reason.into());
                sum.unmade.push(Unmade::kept(job, reason));
                sum.skipped_intentional += 1;
                continue;
            }
            CopyLook::UpToDate => {
                up_to_date(sum);
                continue;
            }
            CopyLook::Write { refresh } => refresh,
        };
        // Even a refresh appends. After a refusal only due copies belong in the stopped plan.
        if appendable
            .get_or_insert_with(|| manifest.check_appendable())
            .is_err()
        {
            plan.jobs.push(c.job);
            continue;
        }
        let fail = |sum: &mut BatchSummary, stage: Stage, error: String| {
            sum.unmade
                .push(Unmade::failed(&job.input, &job.output, stage, &error));
            emit(EventKind::FileFailed { stage, error });
            sum.failed += 1;
        };
        // The one observation of the destination, from the metadata call above and, unless it was absent, one read and
        // hash here, before the twin is read (cost: one read of an existing Vanilla file per copy that is not up to
        // date). A file that appears after it is never replaced: a path absent here is published no-clobber.
        // `claim_spec` is the run's own rule: the record vouches by its hash, or by its stamp when it has none (P1);
        // `overwrite` and the scope make a file present here ours; an unknown or unreadable destination is published
        // no-clobber (FS-C10).
        let scope = scoped(req, &job.output);
        let spec = claim_spec(
            mine,
            presence,
            None,
            req.on_existing == OnExisting::Overwrite || scope.foreign,
            scope.approved,
            || observe(&job.output),
        );
        crate::publish::before_copy_read(&job.output);
        let (bytes, rec) = match read_twin(&c) {
            Ok(twin) => twin,
            Err((stage, error)) => {
                fail(sum, stage, error);
                continue;
            }
        };
        // Note PX53, as `process_file`.
        let ours = |sha: &str| mine.is_some_and(|e| e.wrote(&job.output, sha));
        if let Some(why) = plan.sources.refuses(&job.output, ours) {
            fail(sum, Stage::Write, why);
            continue;
        }
        let (kind, sha256, stamp) =
            match publish(&job.output, &bytes, &spec.claim(), spec.first.clone()) {
                Ok(Outcome::Done {
                    kind,
                    sha256,
                    stamp,
                }) => (kind, sha256, stamp),
                Ok(Outcome::NotWritten(mut nw)) => {
                    // FS-C2: a record with neither a hash nor a stamp gives `publish` nothing to judge by, so a file
                    // present at the first look is unproven, not unrecorded. An unknown destination's no-clobber
                    // refusal (FS-C10) keeps its reason.
                    if nw.reason == NotWrittenReason::Unrecorded
                        && presence == Presence::Present
                        && !spec.claim().no_clobber
                        && mine
                            .is_some_and(|e| e.output_sha256.is_none() && e.output_stamp.is_none())
                    {
                        nw.reason = NotWrittenReason::Unproven;
                    }
                    report_not_written(rep, job, &key, &nw, mine.is_some());
                    sum.skipped += 1;
                    sum.not_written.push(nw);
                    continue;
                }
                Err(e) => {
                    fail(sum, Stage::Write, e.to_string());
                    continue;
                }
            };
        // Note PC5: a program holding the file open for writing leaves the proof without a stamp. The one read before the
        // proof is the recorded one, and a write after it moves the file's own.
        let stamp = stamp.or(dest_stamp.filter(|_| refresh && kind == Written::Adopted));
        let mut raw = c.twin.raw.clone();
        let fields = raw
            .as_object_mut()
            .expect("the parsed manifest record is an object");
        fields.insert("output".into(), record_path(root, &job.output).into());
        fields.insert(
            "spelling".into(),
            serde_json::json!(ManifestSpelling::Exact),
        );
        fields.insert("ts".into(), crate::manifest::now_rfc3339().into());
        fields.insert("output_sha256".into(), serde_json::json!(sha256));
        for (key, value) in [
            ("output_stamp", stamp),
            ("copied_from", c.twin.output_stamp),
        ] {
            if let Some(value) = value {
                fields.insert(key.into(), serde_json::json!(value));
            } else {
                fields.remove(key);
            }
        }
        fields.insert(
            "encode_version".into(),
            crate::manifest::encode_version(rec.profile.subtype).into(),
        );
        // Note NL5: today's bare encoder names, `bc7e_fixes` for this job's route; the twin may carry 3.3 spellings.
        if let Some(serde_json::Value::Object(tags)) = fields.get_mut("encoders") {
            let now = EncoderVersions::current(route(job));
            for (key, value) in [
                ("bc7e_patch", now.bc7e_patch),
                ("rgbcx_patch", now.rgbcx_patch),
                ("bc7e_fixes", now.bc7e_fixes),
            ] {
                match value {
                    Some(v) => tags.insert(key.into(), v.into()),
                    None => tags.remove(key),
                };
            }
        }
        if let Err(e) = manifest.append_raw(&c.twin, fields) {
            // As `run_one`: a created output is removed only while it is still the bytes written; a replaced one is
            // kept, and the failure says so.
            let kept = kept_note(
                Some(kind),
                cleanup_after_failure(&job.output, Some((&kind, &sha256))),
            );
            fail(sum, Stage::Write, format!("manifest: {e}{kept}"));
            continue;
        }
        if refresh && kind == Written::Adopted {
            up_to_date(sum);
            continue;
        }
        emit(EventKind::FileDone {
            output: slash(&job.output),
            validation: rec.validation,
            copied_from: None,
        });
        copied += 1;
    }
    if let Some(Err(e)) = appendable {
        plan.cancelled.append(&mut sum.cancelled);
        plan.cancelled_to.append(&mut sum.cancelled_to);
        return Err(EngineError::Fatal(format!(
            "manifest {}: {e}",
            manifest.path().display()
        )));
    }
    Ok(copied)
}

/// One Also export (Note CN): check the location and the `[export]` table, then run the PBR, Vanilla and CM phases
/// in order. Errors before the PBR phase writes anything are returned. A cancel stops the remaining phases and is
/// recorded in `cancelled_after`; an engine error of the PBR run (CN56) or of the Vanilla or CM phase stops them too
/// and is recorded in `error` with its exit code, plus an `ALSO-PHASE-FAILED` event.
/// `start_also` then `finish_also` with no extra file: the CLI, which writes no JSON into the PBR folder.
pub fn run_also(
    engine: &Engine,
    cache: &AnalysisCache,
    base: BatchRequest,
    spec: &AlsoSpec,
    sink: Arc<dyn EventSink>,
    cancel: &CancelToken,
) -> Result<AlsoSummary, EngineError> {
    let base = engine.check(base)?;
    run_also_listed(engine, cache, base, spec, sink, cancel).map_err(|s| s.error)
}

/// [`run_also`] of a checked request, which the PBR phase doesn't check again. Also gives what an export refused after its
/// PBR plan did not make (Note PT).
pub fn run_also_listed(
    engine: &Engine,
    cache: &AnalysisCache,
    base: Checked,
    spec: &AlsoSpec,
    sink: Arc<dyn EventSink>,
    cancel: &CancelToken,
) -> Result<AlsoSummary, Stopped> {
    let run = start_also_listed(engine, cache, base, spec, sink, cancel)?;
    Ok(finish_also(run, &[], cancel))
}

/// An Also export between its phases and its walk of the folders (final review I2): the GUI writes the PBR folder's
/// PGPatcher, CS and CM JSON in between, so the walk counts them as this run's files.
pub struct AlsoRun {
    /// The phases' summary: no walk note yet.
    pub summary: AlsoSummary,
    keys: [Arc<Mutex<WrittenFiles>>; 3],
    dry_run: bool,
}

/// The phases of `run_also`.
pub fn start_also(
    engine: &Engine,
    cache: &AnalysisCache,
    base: BatchRequest,
    spec: &AlsoSpec,
    sink: Arc<dyn EventSink>,
    cancel: &CancelToken,
) -> Result<AlsoRun, EngineError> {
    let base = engine.check(base)?;
    start_also_listed(engine, cache, base, spec, sink, cancel).map_err(|s| s.error)
}

/// [`start_also`] that also gives what an export refused after its PBR plan did not make (Note PT).
pub fn start_also_listed(
    engine: &Engine,
    cache: &AnalysisCache,
    base: Checked,
    spec: &AlsoSpec,
    sink: Arc<dyn EventSink>,
    cancel: &CancelToken,
) -> Result<AlsoRun, Stopped> {
    let req = base.request();
    refuse_plan_only(req)?;
    let keys: [Arc<Mutex<WrittenFiles>>; 3] = Default::default();
    let dry_run = req.dry_run;
    let folders = folders(spec, &project_name(&req.inputs)?);
    let recorder = |i: usize, inner: Arc<dyn EventSink>| -> Arc<dyn EventSink> {
        Arc::new(Recorder {
            inner,
            keys: keys[i].clone(),
            folder: folders[i].clone(),
            planned: Mutex::default(),
        })
    };
    // The PBR phase's reporter; the later phases' batch-level warnings go out under its batch.
    let rep = Reporter::new(recorder(0, sink.clone()), new_batch_id());
    let summary = run_phases(
        engine, cache, base, spec, sink, cancel, &rep, &recorder, None,
    )?;
    Ok(AlsoRun {
        summary,
        keys,
        dry_run,
    })
}

/// The rest of `run_also`: the walk of the folders. `extra`: files this export wrote into the PBR or Vanilla folder
/// after its phases (the GUI's JSON), counted as this run's outputs; any other path is ignored.
pub fn finish_also(run: AlsoRun, extra: &[PathBuf], cancel: &CancelToken) -> AlsoSummary {
    let AlsoRun {
        summary: mut s,
        keys,
        dry_run,
    } = run;
    if dry_run {
        return s;
    }
    // Final review I3: an export that finished lists the files it did not write (they are kept). After a cancel or a
    // phase error most files were not reached, so none is listed.
    let finished = !cancel.is_cancelled() && s.error.is_none();
    let mut keys = keys.map(|k| std::mem::take(&mut *crate::api::lock(&k)));
    // Note GI27: the GUI also writes the XPMF profile copy into the Vanilla folder.
    for (folder, keys) in s.folders.iter().zip(&mut keys).take(2) {
        let under = format!("{}/", norm(folder));
        for p in extra.iter().filter(|p| norm(p).starts_with(&under)) {
            keys.entry(output_key(folder, p))
                .or_default()
                .push(p.clone());
        }
    }
    if finished {
        note_unwritten_files(&mut s, &keys, cancel);
    }
    s
}

/// Note HF9: set keys hold their output root, so a phase planned under another folder lists the same set ids under
/// its own root.
pub(crate) fn rebase_write_only(r: &mut BatchRequest, from: &Path) {
    if let Some(w) = r.write_only.as_mut() {
        *w = w
            .iter()
            .map(|k| crate::sets::set_key(&r.output_root, &crate::sets::set_id(from, k)))
            .collect();
    }
}

/// Note PT: the entries that match nothing in the plans made so far. A glob or key may name a file of one folder only.
struct Unmatched {
    keys: Vec<String>,
    notices: Vec<String>,
}

impl Unmatched {
    fn keep(&mut self, plan: &Plan) {
        self.keys.retain(|k| plan.unmatched_keys.contains(k));
        self.notices.retain(|n| plan.notices.contains(n));
    }

    /// Adds the lines to `s` once the last plan is made.
    fn report(&mut self, s: &mut AlsoSummary) {
        s.helper_lines
            .extend(self.keys.drain(..).map(|k| unmatched_key_line(&k)));
        s.helper_lines.append(&mut self.notices);
    }
}

/// Note PT: the PBR run lists each input no PBR output uses. Drops the ones `next`, a later folder's plan, reads (the
/// curve map Vanilla's diffuse takes). The later folders list no such input themselves (`Plan::not_made`).
fn drop_used(phases: &mut [(Phase, BatchSummary)], next: &Plan) {
    let mut entries = phases.iter().flat_map(|(_, p)| &p.unmade);
    if !entries.any(|u| u.unused_input().is_some()) {
        return;
    }
    let used: BTreeSet<&Path> = next.ready_jobs().flat_map(files_of).collect();
    for (_, p) in phases {
        p.unmade
            .retain(|u| !u.unused_input().is_some_and(|i| used.contains(i)));
    }
}

/// Note PX: lists the files of an Also dry run and returns the lines common to its phases. An error of a
/// later phase is an error here too, because the list would lack that folder.
pub(crate) fn list_phases(
    engine: &Engine,
    cache: &AnalysisCache,
    base: Checked,
    spec: &AlsoSpec,
    list: &mut Listing,
    cancel: &CancelToken,
) -> Result<Vec<String>, Stopped> {
    let sink: Arc<dyn EventSink> = Arc::new(NullSink);
    let rep = Reporter::new(sink.clone(), new_batch_id());
    let recorder = |_: usize, inner: Arc<dyn EventSink>| inner;
    let s = run_phases(
        engine,
        cache,
        base,
        spec,
        sink,
        cancel,
        &rep,
        &recorder,
        Some(list),
    )?;
    let Some((_, message, code)) = s.error else {
        return Ok(s.helper_lines);
    };
    Err(Stopped {
        error: match code {
            2 => EngineError::Usage(message),
            _ => EngineError::Fatal(message),
        },
        unmade: s.unmade,
        lines: vec![],
    })
}

/// `run_also` without the walk; `rep` is the PBR phase's reporter, `recorder` wraps each later phase's sink (P4). With
/// `list`, which goes with a dry run only, each phase's files are judged and put into it. It ends after a folder whose
/// manifest can't be read, as the run would.
#[allow(
    clippy::too_many_arguments,
    reason = "run_also's state, each from a different owner (the engine and its analysis cache, the request, spec, sink and cancel token, the PBR phase's reporter, the recorder, the inventory's list), handed down from its two callers"
)]
fn run_phases(
    engine: &Engine,
    cache: &AnalysisCache,
    base: Checked,
    spec: &AlsoSpec,
    sink: Arc<dyn EventSink>,
    cancel: &CancelToken,
    rep: &Reporter,
    recorder: &dyn Fn(usize, Arc<dyn EventSink>) -> Arc<dyn EventSink>,
    mut list: Option<&mut Listing>,
) -> Result<AlsoSummary, Stopped> {
    if base.custom_target() {
        return Err(EngineError::Config(CUSTOM_TARGET.into()).into());
    }
    let cfg = &spec.cfg;
    let inputs = &base.request().inputs;
    let project = project_name(inputs)?;
    let folders = folders(spec, &project);
    let names = cfg.folder_names(&project);
    check_location(inputs, &spec.location, &folders).map_err(EngineError::Usage)?;
    for folder in &folders {
        refuse_project_files(base.request(), folder)?;
    }
    cfg.check().map_err(EngineError::Config)?;
    check_names(cfg, &project).map_err(EngineError::Config)?;
    let want_cm = cfg.also.contains(&AlsoTarget::Cm);
    let want_vanilla = want_cm || cfg.also.contains(&AlsoTarget::Vanilla);

    // TA14: the same request (preset id included) with target vanilla; each preflighted before anything is written.
    let roots = output_roots(base.request(), spec, &folders);
    let pbr_checked = base.into_folder(folders[0].clone(), roots[0].clone(), spec.location.clone());
    let pbr_req = pbr_checked.request().clone();
    let phase_req =
        |i: usize, mode: DeriveMode, sets: &[DeriveSet], drop: &[PathBuf], left_out: &LeftOut| {
            let mut r = pbr_req.clone();
            r.target = Some(Target::Vanilla.into());
            r.output_root.clone_from(&roots[i]);
            r.export_root = (roots[i] != folders[i]).then(|| folders[i].clone());
            if r.own_exports.is_empty() && r.export_root.is_some() {
                r.own_exports.push(spec.location.clone());
            }
            r.also_paths_changed.clear();
            for (key, path) in &spec.pbr_only {
                if let OutputKey::File(name) = key {
                    if r.output_paths.get(key) != path.as_ref() {
                        r.also_paths_changed.insert(name.clone());
                    }
                }
                r.prefixed_outputs.remove(key);
                match path {
                    Some(p) => r.output_paths.insert(key.clone(), p.clone()),
                    None => r.output_paths.remove(key),
                };
            }
            rebase_write_only(&mut r, &pbr_req.output_root);
            // P10: the low-detail check runs once, in the PBR phase.
            r.low_detail = LowDetailMode::Off;
            r.derive = Some(DeriveRequest {
                mode,
                params: cfg.legacy,
                sets: sets.to_vec(),
                drop: drop.to_vec(),
                left_out: left_out.clone(),
                scanned: spec.scanned,
            });
            r
        };
    if want_vanilla {
        engine.preflight(&phase_req(
            1,
            DeriveMode::Vanilla,
            &[],
            &[],
            &LeftOut::default(),
        ))?;
    }
    if want_cm {
        engine.preflight(&phase_req(2, DeriveMode::Cm, &[], &[], &LeftOut::default()))?;
    }

    let mut s = AlsoSummary {
        phases: vec![],
        copied: 0,
        sets: vec![],
        folders: folders.clone(),
        notes: vec![],
        helper_lines: vec![],
        cancelled_after: None,
        error: None,
        unmade: vec![],
        not_run: vec![],
    };

    // PBR phase: today's export into folder 0, unprefixed, so the GUI's PGPatcher-JSON rows match.
    let pbr_plan = engine.plan_checked(pbr_checked, rep, cancel, cache)?;
    pbr_plan.check_export_types()?;
    // Note SQ: the later folders are made from this one's files, so it alone is compared with what Review showed.
    pbr_plan.check_shown(cancel)?;
    let mut skipped = crate::helper::report::SkippedTargets::default();
    s.helper_lines = skipped.add(&pbr_plan.helpers);
    if pbr_req.project_config_inline.is_none() {
        s.notes.extend(pbr_plan.skipped_sources.iter().cloned());
    }
    let mut unmatched = Unmatched {
        keys: pbr_plan.unmatched_keys.clone(),
        notices: pbr_plan.notices.clone(),
    };
    if pbr_plan.target != Target::Cs {
        return Err(Stopped {
            error: EngineError::Usage(
                "Also export needs the cs mode: the PBR folder is the cs export".into(),
            ),
            unmade: pbr_plan.not_run(),
            lines: vec![],
        });
    }
    // Each phase looks for the files again, and an entry can become unreadable between two of them.
    let mut unread = BTreeSet::new();
    keep_new_unread(&pbr_plan.unread, &mut pbr_plan.unmade.clone(), &mut unread);
    let skip: BTreeSet<String> = cfg.skip.iter().cloned().collect();
    let mut left_out = LeftOut {
        ids: Default::default(),
        sets: vec![],
        cm: want_cm,
    };
    let entries = !unmatched.keys.is_empty() || !unmatched.notices.is_empty();
    let (sets, drop, set_notes) =
        derive_sets_naming(&pbr_plan, &skip, entries.then_some(&mut left_out.sets));
    left_out.ids = set_notes.iter().map(|n| n.id.clone()).collect();
    s.sets = set_notes;
    let pbr_jobs = pbr_plan.jobs.clone();
    let due_after = |phase: Phase| -> Vec<Phase> {
        let due = [
            (Phase::Vanilla, want_vanilla),
            (Phase::Cm, want_cm && !sets.is_empty()),
        ];
        due.into_iter()
            .filter(|(p, wanted)| *wanted && *p as usize > phase as usize)
            .map(|(p, _)| p)
            .collect()
    };
    // Review M1: a phase's error keeps its phase and exit code, and is reported as an event, which goes out unprefixed
    // under the PBR phase's batch, as the later phases' batch-level events do. N1 (CN56): the PBR phase's too, so the
    // export still returns its summary. `carried` is the refusals the phase's run was to list in its `batch_done` (the
    // Vanilla copies'); a failed run emits none, so the event's `data.not_written` lists them.
    let failed = |s: &mut AlsoSummary, phase: Phase, e: EngineError, carried: &[NotWritten]| {
        let mut w = Warning::new(
            Code::AlsoPhaseFailed,
            format!("{phase:?} phase failed: {e}"),
        );
        if !carried.is_empty() {
            w = w.with_data(serde_json::json!({ "not_written": not_written_events(carried) }));
        }
        rep.emit(None, None, EventKind::Warning(w));
        s.error = Some((phase, e.to_string(), e.exit_code()));
        s.not_run = due_after(phase);
    };
    if let Some(list) = list.as_deref_mut() {
        list.note_claims(Phase::Pbr, &pbr_plan);
        if !list.plan(engine, Phase::Pbr, &pbr_plan, cancel)? {
            return Ok(s);
        }
    }
    // The records are read for the list alone, which a cancel ends; a run says itself what it was cancelled at.
    let listing = list.is_some();
    let go_on = || match listing && cancel.is_cancelled() {
        true => Err(cancelled()),
        false => Ok(()),
    };
    go_on()?;
    match engine.run_listed(pbr_plan, rep, cancel) {
        Ok(sum) => s.phases.push((Phase::Pbr, sum)),
        Err(e) => {
            failed(&mut s, Phase::Pbr, e.error, &[]);
            s.unmade = e.unmade;
            return Ok(s);
        }
    }
    if want_cm && !cfg.also.contains(&AlsoTarget::Vanilla) {
        s.notes.push(CM_NEEDS_VANILLA.into());
    }
    if !want_vanilla {
        unmatched.report(&mut s);
        return Ok(s);
    }
    if cancel.is_cancelled() {
        s.cancelled_after = Some(Phase::Pbr);
        s.not_run = due_after(Phase::Pbr);
        return Ok(s);
    }

    // Vanilla phase: derived jobs for the PBR sets; every other job copied from its cs twin when that is current, unless
    // its own encode still stands (Note PB3).
    let vrep = Reporter::new(
        recorder(
            1,
            Arc::new(NoBatchWarnings(Arc::new(PrefixSink::new(
                format!("{}/", names[1]),
                sink.clone(),
            )))),
        ),
        new_batch_id(),
    );
    let vreq = phase_req(1, DeriveMode::Vanilla, &sets, &drop, &left_out);
    let mut vplan = match engine.plan_cached(vreq.clone(), &vrep, cancel, cache) {
        Ok(p) => p,
        Err(e) => {
            failed(&mut s, Phase::Vanilla, e, &[]);
            return Ok(s);
        }
    };
    if let Some(list) = list.as_deref_mut() {
        list.note_claims(Phase::Vanilla, &vplan);
    }
    s.sets.extend(skipped_sets(&vplan, &sets));
    s.sets.append(&mut vplan.lost_sets);
    let mut vunmade = std::mem::take(&mut vplan.unmade);
    keep_new_unread(&vplan.unread, &mut vunmade, &mut unread);
    vplan.unmade = vunmade;
    // Note NW4: a hand-set target this folder alone has no job for is said too.
    s.helper_lines = skipped.add(&vplan.helpers);
    drop_used(&mut s.phases, &vplan);
    unmatched.keep(&vplan);
    if !want_cm || sets.is_empty() {
        unmatched.report(&mut s);
    }
    let pbr_root = &folders[0];
    // Note HQ1: a phase's manifest and its records lie under its request's output root, which a project opened inside
    // `textures` puts below the phase's folder.
    let pbr_out = &pbr_req.output_root;
    let encoders = EncoderVersions::current(crate::encode::Bc7Route::Std);
    let bc6h = crate::manifest::Bc6hMaxNames::current();
    let mut by_input: BTreeMap<&Path, Vec<&ResolvedJob>> = BTreeMap::new();
    for j in &pbr_jobs {
        by_input.entry(j.input.as_path()).or_default().push(j);
    }
    // Notes NS20, PC5: only `if-changed` keeps a twin. A copy of an older encode is kept only without `--ev`; one of a
    // twin kept for a lower target alone also under `--ev`, which keeps that twin.
    let keeps_copy = |older_encode: bool| {
        vreq.on_existing == OnExisting::IfChanged && (!older_encode || vreq.ev == EvScope::Off)
    };
    // Note PB3: an unreadable manifest fails the phase here, before it writes. Read as empty, the Vanilla one would hide
    // the files Vanilla encoded itself, and the PBR one the twins the PBR phase kept, whose copies would be encoded.
    let records = |root: &Path| {
        go_on()?;
        let m = Manifest::at(root);
        m.read()
            .map_err(|e| EngineError::Fatal(format!("manifest {}: {e}", m.path().display())))
    };
    let read = records(pbr_out).and_then(|pbr| Ok((pbr, records(&vreq.output_root)?)));
    let (pbr_records, van_records) = match read {
        Ok(r) => r,
        Err(e) => {
            if let Some(list) = list {
                list.unreadable(Phase::Vanilla, &vplan, e)?;
                return Ok(s);
            }
            failed(&mut s, Phase::Vanilla, e, &[]);
            s.unmade = vplan.not_run();
            return Ok(s);
        }
    };
    // Note PB3: a file Vanilla encoded itself (its record is no copy) is the run's to judge while `if-changed` would keep
    // it. The run asks again, with ownership (Notes LY, NS20), so this decides only that the twin does not replace it.
    let own_stands = |j: &ResolvedJob| {
        vreq.on_existing == OnExisting::IfChanged
            && planned_record(&van_records, &vreq, &j.output).is_some_and(|e| {
                e.copied_from.is_none()
                    && matches!(
                        currency(e, j, &encoders, &bc6h, ev_covers(&vreq, e, j)),
                        Currency::Current | Currency::Kept { .. }
                    )
            })
    };
    let mut copies = vec![];
    let mut keep = vec![];
    for j in std::mem::take(&mut vplan.jobs) {
        // Note HF9: a set outside the run is neither copied nor written (`run` drops its jobs too), and its twin vouches
        // for no other source of the same output (Note PC5).
        if vplan.no_set_sets.contains(&j.set_key)
            || vreq
                .write_only
                .as_ref()
                .is_some_and(|w| !w.contains(&j.set_key))
        {
            continue;
        }
        // shortcut: a packed job is never copied (its raw sources' `packed_source` events belong to its encode);
        // upgrade if a pre-packed copy matters for speed.
        let twin = (j.pack.is_none())
            .then(|| by_input.get(j.input.as_path()))
            .flatten()
            .and_then(|ts| {
                ts.iter()
                    .find(|t| same_identity(t, pbr_root, &j, &folders[1]))
            });
        if let (Some(list), Some(t)) = (list.as_deref_mut(), twin) {
            if cancel.is_cancelled() {
                return Err(cancelled().into());
            }
            // The run asks for the twin's record again once the twin is written.
            if list.writes(&t.output) {
                if own_stands(&j) {
                    keep.push(j);
                } else {
                    list.await_twin(&vreq, &j, &t.output, || {
                        let Some(mine) = planned_record(&van_records, &vreq, &j.output) else {
                            return false;
                        };
                        // A copy carries the PBR encode and its stamp. If that record was lost,
                        // adoption can leave both files in place. This predicts no ownership.
                        let twin = match planned_record(&pbr_records, &pbr_req, &t.output) {
                            Some(e) => e.clone(),
                            None if mine.output_sha256.is_some() => ManifestEntry {
                                output_stamp: mine.copied_from,
                                ..mine.clone()
                            },
                            None => return false,
                        };
                        let ev = ev_covers(&vreq, &twin, t);
                        if currency(&twin, t, &encoders, &bc6h, ev) != Currency::Current {
                            return false;
                        }
                        let c = Copy {
                            job: j.clone(),
                            twin,
                            twin_output: t.output.clone(),
                        };
                        let look = look_at_copy(&c, Some(mine), &vreq, &encoders).2;
                        matches!(look, CopyLook::UpToDate)
                    });
                }
                continue;
            }
        }
        let copy = twin.and_then(|t| {
            let e = planned_record(&pbr_records, &pbr_req, &t.output)?;
            // TA25: only a current twin is copied, so a failed or stale PBR output is encoded instead. A twin
            // `if-changed` kept (older encode version, lower target; Note JA) is not copied either: this job
            // then goes through the run's verdict on its own record, which the run judges by the twin's record
            // and job when it is already a copy of a kept twin (Notes NS20, PC5). So is a current twin that an encode
            // wouldn't write today (Note RE8).
            let now = currency(e, t, &encoders, &bc6h, ev_covers(&vreq, e, t));
            // Only a block-compressed texture without mips can have such a size, so no other twin is opened here. One
            // that can't be read now may be readable when it is copied, so its size must be known.
            let outdated = || {
                let loads = |dims| crate::resize::loads(dims, &t.profile);
                crate::reuse::is_unchecked_cross(t, e)
                    || crate::resize::pot_exempt(&t.profile)
                        && t.profile.format.is_block()
                        && !crate::load::image_size(&t.output).is_ok_and(loads)
            };
            let kept = match now {
                Currency::Kept { older_encode, .. } => Some(older_encode),
                Currency::Current => outdated().then_some(false),
                Currency::Stale => None,
            };
            if kept.is_some_and(keeps_copy) && e.output_sha256.is_some() {
                let twin = ResolvedJob {
                    output: j.output.clone(),
                    ..(*t).clone()
                };
                let twins = &mut vplan.kept_twins.0;
                twins.insert(j.output.clone(), (e.clone(), twin));
            }
            (now == Currency::Current && kept.is_none() && !own_stands(&j)).then(|| Copy {
                job: j.clone(),
                twin: e.clone(),
                twin_output: t.output.clone(),
            })
        });
        match copy {
            Some(c) => copies.push(c),
            None => keep.push(j),
        }
    }
    vplan.jobs = keep;
    if let Some(list) = list.as_deref_mut() {
        for c in &copies {
            if cancel.is_cancelled() {
                return Err(cancelled().into());
            }
            let state = copy_state(c, &van_records, &encoders, &vreq, cancel, list)?;
            list.job(Phase::Vanilla, &vreq, &c.job, Some(&c.twin_output), state);
        }
        if !list.judge(engine, Phase::Vanilla, &vplan, &van_records, cancel)? {
            return Ok(s);
        }
    }
    // The copies' events must come before the phase's `batch_done`.
    let mut vsum = BatchSummary::default();
    s.copied = match do_copies(
        copies,
        &van_records,
        &encoders,
        &mut vplan,
        &vrep,
        cancel,
        &mut vsum,
    ) {
        Ok(n) => n,
        Err(e) => {
            failed(&mut s, Phase::Vanilla, e, &[]);
            s.unmade = vplan.not_run();
            s.unmade.append(&mut vsum.unmade);
            if vsum.up_to_date + vsum.skipped > 0 {
                s.phases.push((Phase::Vanilla, vsum));
            }
            return Ok(s);
        }
    };
    // Review r2 I3: the copies' refusals ride in the run, so the phase's `batch_done` lists them. The run's summary
    // then holds them, and `add` brings them into `vsum` once; when the run fails they come back, and the phase's
    // failure event lists them instead of a `batch_done`.
    let carried = std::mem::take(&mut vsum.not_written);
    vplan.carried_not_written.clone_from(&carried);
    go_on()?;
    let run = engine.run_listed(vplan, &vrep, cancel);
    if let Ok(r) = &run {
        add(&mut vsum, r);
    }
    vsum.cancelled.sort();
    if let Err(e) = run {
        failed(&mut s, Phase::Vanilla, e.error, &carried);
        s.unmade = e.unmade;
        vsum.not_written = carried;
        s.phases.push((Phase::Vanilla, vsum));
        return Ok(s);
    }
    s.phases.push((Phase::Vanilla, vsum));
    if !want_cm {
        return Ok(s);
    }
    if sets.is_empty() {
        s.notes.push(NO_PBR_SETS.into());
        return Ok(s);
    }
    if cancel.is_cancelled() {
        s.cancelled_after = Some(Phase::Vanilla);
        s.not_run = due_after(Phase::Vanilla);
        return Ok(s);
    }

    // CM phase: only the derived items, so the Vanilla phase's non-PBR outcomes are not counted (or shown) twice.
    let gate = Arc::new(Gate {
        inner: Arc::new(NoBatchWarnings(Arc::new(PrefixSink::new(
            format!("{}/", names[2]),
            sink,
        )))),
        held: Mutex::new(Some(vec![])),
    });
    let crep = Reporter::new(recorder(2, gate.clone()), new_batch_id());
    let mut cplan = match engine.plan_cached(
        phase_req(2, DeriveMode::Cm, &sets, &drop, &left_out),
        &crep,
        cancel,
        cache,
    ) {
        Ok(p) => p,
        Err(e) => {
            gate.release(|_| true);
            failed(&mut s, Phase::Cm, e, &[]);
            return Ok(s);
        }
    };
    if let Some(list) = list.as_deref_mut() {
        list.note_claims(Phase::Cm, &cplan);
    }
    s.sets.append(&mut cplan.lost_sets);
    s.helper_lines = skipped.add(&cplan.helpers);
    unmatched.keep(&cplan);
    unmatched.report(&mut s);
    let members: BTreeSet<&Path> = sets
        .iter()
        .flat_map(|d| &d.members)
        .map(PathBuf::as_path)
        .collect();
    // I1: a derived output's plan-time error (a CM-only size mismatch or path conflict) runs too, so it is failed and
    // counted; a plain error job, which the Vanilla phase reports already, does not.
    cplan
        .jobs
        .retain(|j| j.derive.is_some() || derive_error(j, &members));
    cplan.skipped.retain(|f| members.contains(f.path.as_path()));
    cplan.failed.retain(|f| members.contains(f.path.as_path()));
    cplan.cancelled.retain(|p| members.contains(p.as_path()));
    (cplan.cancelled_to).retain(|(p, _)| members.contains(p.as_path()));
    // The earlier phases list the packing recipes of the other sets; a derived set has none.
    let mut cunmade = std::mem::take(&mut cplan.unmade);
    cunmade.retain(|u| u.why == Why::Unreadable);
    keep_new_unread(&cplan.unread, &mut cunmade, &mut unread);
    cplan.unmade = cunmade;
    drop_used(&mut s.phases, &cplan);
    let paths: BTreeSet<String> = members
        .iter()
        .map(|p| slash(p))
        .chain(cplan.jobs.iter().map(|j| slash(&j.input)))
        .collect();
    let set_keys: BTreeSet<&str> = cplan
        .jobs
        .iter()
        .map(|j| j.set_key.as_str())
        .chain(cplan.skipped.iter().filter_map(|f| f.set.as_deref()))
        .collect();
    gate.release(|e| match (&e.path, &e.set) {
        (Some(p), _) => paths.contains(p),
        (None, Some(k)) => set_keys.contains(k.as_str()),
        (None, None) => true,
    });
    if let Some(list) = list {
        list.plan(engine, Phase::Cm, &cplan, cancel)?;
        return Ok(s);
    }
    go_on()?;
    match engine.run_listed(cplan, &crep, cancel) {
        Ok(c) => s.phases.push((Phase::Cm, c)),
        Err(e) => {
            failed(&mut s, Phase::Cm, e.error, &[]);
            s.unmade = e.unmade;
        }
    }
    Ok(s)
}

#[cfg(all(test, windows))]
mod tests {
    use super::{folder_files, CancelToken};
    use std::path::Path;

    fn junction(link: &Path, target: &Path) {
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output();
        assert!(
            made.as_ref().is_ok_and(|o| o.status.success()),
            "mklink /J failed: {made:?}"
        );
    }

    /// Two planned jobs can share a key: an output outside a relative output root keeps its whole spelling, which can
    /// read as a key below the root. The written file is the one `FileDone` names, and a skip records both.
    #[test]
    fn a_shared_event_key_records_the_written_file() {
        use super::*;
        use crate::discover::{InputFile, InputKind};
        let job = |path: &str, output: &str| {
            let input = InputFile {
                path: path.into(),
                rel: path.into(),
                game_path: String::new(),
                output: output.into(),
                kind: InputKind::Image,
                real_rel: None,
            };
            let registry = crate::presets::PresetRegistry::builtin().unwrap();
            let profile = registry.base_profile(Target::Cs, crate::config::Subtype::Diffuse);
            ResolvedJob::from_input(&input, "a", profile, JobStatus::Ready)
        };
        let done = EventKind::FileDone {
            output: "out/textures/a.dds".into(),
            validation: Default::default(),
            copied_from: None,
        };
        let up_to_date = EventKind::FileSkipped {
            kind: SkipKind::UpToDate,
            code: None,
            reason: String::new(),
            check_passed: None,
            not_written: None,
        };
        for ended in [done, up_to_date] {
            let keys = Arc::new(Mutex::new(WrittenFiles::new()));
            let rec = Recorder {
                inner: Arc::new(NullSink),
                keys: keys.clone(),
                folder: "out".into(),
                planned: Mutex::default(),
            };
            let rep = Reporter::new(Arc::new(rec), "b");
            let outputs = ["out/textures/a.dds", "textures/a.dds.other"];
            for (path, output) in ["a.png", "b.png"].into_iter().zip(outputs) {
                let job = Box::new(job(path, output));
                let planned = EventKind::FilePlanned { job };
                rep.emit_job(Some("textures/a.dds"), None, Some(Path::new(path)), planned);
            }
            rep.emit_job(
                Some("textures/a.dds"),
                None,
                Some(Path::new("a.png")),
                ended,
            );
            // Only the file of the job that ended, so the other stays a leftover.
            let keys: Vec<String> = crate::api::lock(&keys).keys().cloned().collect();
            assert_eq!(keys, ["textures/a.dds"]);
        }
    }

    /// Note NW4: an entry that can't be read is one by its path: not by its reason, which can change, nor by the text
    /// before a `: `, which a drive-relative path holds.
    #[test]
    fn unreadable_entries_are_one_by_path() {
        use super::*;
        let entry = |path: &str, why: &str| (PathBuf::from(path), format!("{path}: {why}"));
        let kept = |unread: &[(PathBuf, String)], seen: &mut BTreeSet<PathBuf>| {
            let texts = unread.iter().map(|(_, t)| t.clone());
            let mut unmade: Vec<Unmade> = texts.map(Unmade::unreadable).collect();
            keep_new_unread(unread, &mut unmade, seen);
            unmade.into_iter().map(|u| u.reason).collect::<Vec<_>>()
        };
        let mut seen = BTreeSet::new();
        let two = [entry("F: assets", "denied"), entry("F: other", "denied")];
        assert_eq!(kept(&two, &mut seen).len(), 2);
        let later = [entry("F: assets", "in use"), entry("F: third", "denied")];
        assert_eq!(kept(&later, &mut seen), ["F: third: denied"]);
    }

    fn walked(folder: &Path) -> Vec<String> {
        let (files, unread) = folder_files(folder, &CancelToken::default());
        assert!(unread.is_none(), "{unread:?}");
        let mut v: Vec<String> = files
            .iter()
            .map(|p| {
                p.strip_prefix(folder)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        v.sort();
        v
    }

    /// A folder `top` with `a.dds` and `sub\b.dds`, and a second folder `outside` with `c.dds`.
    fn tree(d: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
        let (top, outside) = (d.join("top"), d.join("outside"));
        std::fs::create_dir_all(top.join("sub")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(top.join("a.dds"), b"a").unwrap();
        std::fs::write(top.join("sub").join("b.dds"), b"b").unwrap();
        std::fs::write(outside.join("c.dds"), b"c").unwrap();
        (top, outside)
    }

    /// Note NW4 (bug 22): a junction is neither walked nor listed. One loop junction only: the old walk follows it a
    /// bounded depth and returns, so the failure is an assertion on the file set.
    #[test]
    fn folder_files_does_not_follow_a_junction() {
        let d = tempfile::tempdir().unwrap();
        let (top, outside) = tree(d.path());
        junction(&top.join("loop"), &top);
        junction(&top.join("out"), &outside);
        assert_eq!(walked(&top), ["a.dds", "sub\\b.dds"]);
    }

    #[test]
    fn folder_files_does_not_follow_a_directory_symlink() {
        let d = tempfile::tempdir().unwrap();
        let (top, outside) = tree(d.path());
        if let Err(e) = std::os::windows::fs::symlink_dir(&outside, top.join("linked")) {
            assert!(
                e.raw_os_error() == Some(1314),
                "cannot create symbolic link: {e}"
            );
            eprintln!("skipped: missing privilege to create a symbolic link ({e})");
            return;
        }
        assert_eq!(walked(&top), ["a.dds", "sub\\b.dds"]);
    }

    /// The notes `note_unwritten_files` adds for a PBR folder `top` that this run wrote nothing in.
    fn notes_for(top: &Path) -> Vec<String> {
        let mut s = super::AlsoSummary {
            phases: vec![(super::Phase::Pbr, Default::default())],
            copied: 0,
            sets: vec![],
            folders: [top.to_path_buf(), Default::default(), Default::default()],
            notes: vec![],
            helper_lines: vec![],
            cancelled_after: None,
            error: None,
            unmade: vec![],
            not_run: vec![],
        };
        super::note_unwritten_files(&mut s, &Default::default(), &CancelToken::default());
        s.notes
    }

    #[test]
    fn a_folded_link_is_distinct_from_its_target() {
        let d = tempfile::tempdir().unwrap();
        let written = d.path().join("İ.dds");
        let link = d.path().join("i\u{307}.dds");
        // A junction exercises the same comparison without file symlink privileges.
        if let Err(e) = std::os::windows::fs::symlink_file(&written, &link) {
            assert_eq!(e.raw_os_error(), Some(1314), "{e}");
            std::fs::create_dir(&written).unwrap();
            junction(&link, &written);
        } else {
            std::fs::write(&written, b"ours").unwrap();
        }
        assert!(crate::publish::same_file(&written, &link).unwrap());
        assert!(!super::matches_written(&[written], &link));
    }

    /// Note NW4: an entry that is gone when it is looked at (here a name Windows enumerates but cannot find again: it
    /// ends in a dot) is skipped without a word; its siblings are still listed.
    #[test]
    fn an_entry_that_is_gone_does_not_end_the_walk() {
        let d = tempfile::tempdir().unwrap();
        let (top, _) = tree(d.path());
        let odd = format!(r"\\?\{}\gone.", top.display());
        std::fs::write(&odd, b"x").unwrap();
        assert!(
            std::fs::symlink_metadata(top.join("gone.")).is_err(),
            "guard: the enumerated name is not found"
        );
        let notes = notes_for(&top);
        std::fs::remove_file(&odd).unwrap();
        let kept = super::NOT_WRITTEN;
        assert_eq!(
            notes,
            [
                format!("top/a.dds: {kept}"),
                format!("top/sub/b.dds: {kept}")
            ]
        );
    }

    /// Note NW4: a folder that cannot be read is named once for the phase; the files beside it are still listed.
    #[test]
    fn an_unreadable_folder_does_not_end_the_walk() {
        let d = tempfile::tempdir().unwrap();
        let (top, _) = tree(d.path());
        let icacls = |args: &[&str]| {
            std::process::Command::new("icacls")
                .arg(top.join("sub"))
                .args(args)
                .output()
                .is_ok_and(|o| o.status.success())
        };
        let denied = icacls(&["/deny", "*S-1-1-0:(RD)"]) && top.join("sub").read_dir().is_err();
        let notes = denied.then(|| notes_for(&top));
        icacls(&["/remove:d", "*S-1-1-0"]);
        let Some(notes) = notes else {
            eprintln!("skipped: the folder cannot be denied here");
            return;
        };
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert_eq!(notes[0], format!("top/a.dds: {}", super::NOT_WRITTEN));
        assert!(
            notes[1].starts_with("top: ") && notes[1].contains("sub"),
            "{notes:?}"
        );
    }

    /// Review I1: a phase root that is itself a junction is not opened.
    #[test]
    fn folder_files_does_not_open_a_junction_root() {
        let d = tempfile::tempdir().unwrap();
        let (top, _) = tree(d.path());
        let root = d.path().join("root");
        junction(&root, &top);
        assert_eq!(walked(&root), Vec::<String>::new());
    }
}
