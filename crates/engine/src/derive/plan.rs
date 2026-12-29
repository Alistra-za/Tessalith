//! The derive step of `Engine::plan` (DECISIONS Note CN): with `BatchRequest::derive`, each PBR set's jobs are
//! replaced by derived jobs. [`plan_derived`] runs after packing pass 2 and returns the candidates; the caller
//! assembles, analyses and resolves each with [`finish_derived`] under pass 2's admission.
use super::recipe::nif_glossiness;
use super::{
    vanilla_file_path, vanilla_game_path, vanilla_rel, DeriveJob, DeriveKind, DeriveMode,
    DeriveRequest, DeriveSet, DeriveSource,
};
use crate::also::SetNote;
use crate::analyse::Analysis;
use crate::api::{BatchRequest, FailedFile, SkippedFile};
use crate::codes::{Code, Warning};
use crate::config::AlphaPolicy;
use crate::discover::InputFile;
use crate::group::TextureSet;
use crate::image::SourceInfo;
use crate::manifest::slash;
use crate::pack::assemble::{check_file_sizes, PackError};
use crate::pack::file_name as name;
use crate::pack::plan::{
    recipe_error_job, resized_warning, size_mismatch_warning, virtual_input_as,
};
use crate::pack::ChannelSource;
use crate::policy::{
    resolve_decided_inheriting, FileFacts, JobStatus, ResolveCtx, ResolvedJob, SourceStamp,
    SubtypeDecision,
};
use crate::presets::Provenance;
use crate::sets::set_key;
use crate::shader::{mesh_key, Shader, ShaderOrigin, ShaderPick};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// One derived output that passed planning: assembled, analysed and resolved by the caller, as a packing
/// `Candidate` is.
pub struct DeriveCandidate {
    pub set_key: String,
    /// The file it resolves with (TA15): the albedo's for a diffuse, the normal's for the `_n`, the virtual
    /// `<base>_m` beside the colour member for an `_m`; output and game path folded (TA12), `rel` kept for `[files]`.
    pub input: InputFile,
    /// The source file, when it has another sub-type than this job: its per-file format is not this job's (Note IP2).
    pub inherits: Option<InputFile>,
    pub job: DeriveJob,
    /// Set-level notes this job carries (it is the set's diffuse, else its first derived job).
    pub notes: Vec<Warning>,
    /// `PACK-SOURCE-RESIZED` when a source is smaller than the largest (Note FM30).
    pub resized: Option<Warning>,
    /// `Some(env_map)`: this job carries `DERIVE-NIF-SUGGEST`, its glossiness from the mean roughness.
    pub nif: Option<bool>,
}

#[derive(Default)]
pub struct DerivePlan {
    pub candidates: Vec<DeriveCandidate>,
    /// One pick per derived set key (TA29), replacing the fallback pick.
    pub picks: BTreeMap<String, ShaderPick>,
    /// The vanilla set key of each removed member's job or skip, for [`report_unread`]'s skips.
    pub member_sets: BTreeMap<PathBuf, String>,
    /// Note PT: the `_m` names of the sets left out, for the `[files]` keys that name them.
    pub left_out: Vec<InputFile>,
    /// The sets not derived because a file they read failed, and the ones that lose a colour map for want of an albedo.
    pub lost: Vec<SetNote>,
}

fn source_path(c: &ChannelSource) -> Option<&Path> {
    match c {
        ChannelSource::Source { path, .. } => Some(path),
        _ => None,
    }
}

pub(crate) fn members(d: &DeriveRequest) -> BTreeSet<&Path> {
    let paths = d.sets.iter().flat_map(|s| &s.members).chain(&d.drop);
    paths.map(PathBuf::as_path).collect()
}

fn kept_of(s: &DeriveSet) -> impl Iterator<Item = &Path> {
    let height = s.height.as_ref().and_then(source_path);
    height
        .into_iter()
        .chain(s.kept_maps.iter().map(PathBuf::as_path))
}

/// Only surviving jobs can claim a path before TA12. A shared landscape map survives
/// if any of its sets keeps it, even when another set is skipped.
pub(crate) fn replaced_members(d: &DeriveRequest) -> BTreeSet<&Path> {
    let mut replaced = members(d);
    let kept = d.sets.iter().filter(|s| d.keeps_landscape(s));
    for path in kept.flat_map(kept_of) {
        replaced.remove(path);
    }
    replaced
}

/// Every file a set's slots read.
fn reads(set: &DeriveSet) -> impl Iterator<Item = &Path> {
    [&set.rough, &set.metal, &set.ao]
        .into_iter()
        .chain(
            [&set.height, &set.curves, &set.cavity]
                .into_iter()
                .flatten(),
        )
        .filter_map(source_path)
        .chain(set.albedo.as_deref())
        .chain(set.normal.as_deref())
}

/// The derived job of `kind` for `set`: the slots it reads, and every file read once, in slot order. A kind that
/// reads no colour map (`_m`) is sized by `anchor` (TA22), its first source.
fn derive_job(kind: DeriveKind, set: &DeriveSet, d: &DeriveRequest, anchor: &Path) -> DeriveJob {
    use DeriveKind::*;
    let diffuse = matches!(kind, VanillaDiffuse | CmDiffuse | GrassStack);
    let landscape = set.shader == Shader::PbrLandscape;
    let mut job = DeriveJob {
        kind,
        landscape,
        albedo: set.albedo.clone().filter(|_| diffuse),
        normal: set
            .normal
            .clone()
            .filter(|_| matches!(kind, LegacyN | GrassStack)),
        rough: set.rough.clone(),
        metal: set.metal.clone(),
        ao: set.ao.clone(),
        // The CM `_m` alpha, and the landscape diffuse alpha (TA5).
        height: set
            .height
            .clone()
            .filter(|_| kind == CmM || (landscape && kind == VanillaDiffuse)),
        curves: set.curves.clone().filter(|_| diffuse),
        cavity: set.cavity.clone().filter(|_| diffuse),
        gray: set.gray,
        params: d.params,
        sources: vec![],
    };
    let mut sources: Vec<DeriveSource> = vec![];
    let mut add = |p: &Path, role: &str| match sources.iter_mut().find(|s| s.path == p) {
        Some(s) => s.role = format!("{}+{role}", s.role),
        None => sources.push(DeriveSource {
            path: p.to_path_buf(),
            role: role.into(),
            stamp: SourceStamp::of(p),
        }),
    };
    if let Some(a) = &job.albedo {
        add(a, "albedo");
    }
    if let Some(n) = &job.normal {
        add(n, "normal");
    }
    if job.albedo.is_none() && job.normal.is_none() {
        add(anchor, "size");
    }
    let slots = [
        ("rough", Some(&job.rough)),
        ("metal", Some(&job.metal)),
        ("ao", Some(&job.ao)),
        ("height", job.height.as_ref()),
        ("curves", job.curves.as_ref()),
        ("cavity", job.cavity.as_ref()),
    ];
    for (role, c) in slots {
        if let Some(p) = c.and_then(source_path) {
            add(p, role);
        }
    }
    job.sources = sources;
    job
}

/// Replaces the jobs of every set in `d` (and of `d.drop`) with derived candidates (DECISIONS Note CN). Jobs whose
/// input is a member and the packed jobs of these sets are removed, with the members' `PACK-CONFLICT` skips. A set that cannot be
/// derived becomes a `SkippedFile` (`DERIVE-DDS-SOURCE`, `DERIVE-NO-ALBEDO`) or error jobs (`PACK-SIZE-MISMATCH`,
/// `DERIVE-PATH-CONFLICT`), pushed here; the caller adds their target provenance. A set with a member that failed
/// to load (in `failed`) is not derived: the failure is already reported.
pub fn plan_derived(
    ctx: &ResolveCtx,
    d: &DeriveRequest,
    req: &BatchRequest,
    files: &[InputFile],
    jobs: &mut Vec<ResolvedJob>,
    skipped: &mut Vec<SkippedFile>,
    failed: &[FailedFile],
) -> DerivePlan {
    use DeriveKind::*;
    let by_path: BTreeMap<&Path, &InputFile> =
        files.iter().map(|f| (f.path.as_path(), f)).collect();
    // The vanilla plan's set key of each file, from its job or skip, read before the jobs go.
    let member_sets: BTreeMap<PathBuf, String> = jobs
        .iter()
        .map(|j| (&j.input, &j.set_key))
        .chain(
            skipped
                .iter()
                .filter_map(|k| Some((&k.path, k.set.as_ref()?))),
        )
        .map(|(p, k)| (p.clone(), k.clone()))
        .collect();
    let keys: Vec<Option<String>> = d
        .sets
        .iter()
        .map(|s| {
            // Its own maps first: a member can be a shared file, which another set has (Note PY7).
            let own = s.albedo.iter().chain(&s.normal).chain(&s.members);
            own.into_iter().find_map(|m| member_sets.get(m).cloned())
        })
        .collect();
    let gone = members(d);
    // O6 (TA5, preflight P7): the Vanilla folder keeps a derived landscape set's `_p` job (the `_p` member's own,
    // or the `Parallax` recipe of a raw `_height`), folded by TA12; Note GI27 adds its `_noise` and `_detail`
    // jobs. The CM folder never has them.
    let id_key = |s: &DeriveSet| set_key(&req.output_root, &s.id);
    let mut keep: BTreeMap<&Path, BTreeSet<String>> = BTreeMap::new();
    for s in d.sets.iter().filter(|s| d.keeps_landscape(s)) {
        for p in kept_of(s) {
            keep.entry(p).or_default().insert(id_key(s));
        }
    }
    // For a set that is not in `lost`. A `_p` packed from a height is its own set's alone: another set can share the height.
    let holds = |lost: &BTreeSet<String>, j: &ResolvedJob| {
        let by = |p: &Path| keep.get(p).into_iter().flatten();
        match &j.pack {
            None => by(&j.input).any(|k| !lost.contains(k)),
            Some(p) => {
                p.kind == crate::pack::RecipeKind::Parallax
                    && !lost.contains(&j.set_key)
                    && (p.sources.iter()).any(|s| {
                        keep.get(s.path.as_path()).is_some_and(|owners| {
                            visit!(HeightOwners, 1);
                            owners.contains(&j.set_key)
                        })
                    })
            }
        }
    };
    let kept = |j: &ResolvedJob| holds(&BTreeSet::new(), j);
    // A packed job goes by its own set: its sources can be a helper another set shares with it (Note HH).
    let left_out = d.left_out.ids.iter();
    let left_out = left_out.map(|id| set_key(&req.output_root, id));
    let gone_sets: BTreeSet<String> = d.sets.iter().map(id_key).chain(left_out).collect();
    jobs.retain(|j| {
        kept(j)
            || match j.pack {
                None => !gone.contains(j.input.as_path()),
                Some(_) => !gone_sets.contains(&j.set_key),
            }
    });
    // Below the export folder, where an explicit path starts.
    let root = req.export_root.as_ref().unwrap_or(&req.output_root);
    let place = |output: &Path, game_path: &str| match output.strip_prefix(root) {
        Ok(rel) => root.join(vanilla_rel(rel, game_path)),
        Err(_) => vanilla_rel(output, game_path),
    };
    for j in jobs.iter_mut().filter(|j| kept(j)) {
        j.output = place(&j.output, &j.game_path);
        j.game_path = vanilla_game_path(&j.game_path);
    }
    skipped.retain(|s| !(s.code == Some(Code::PackConflict) && gone.contains(s.path.as_path())));
    let failed: BTreeSet<&Path> = failed.iter().map(|f| f.path.as_path()).collect();

    // TA12: every output another job writes, so a derived output that lands on one is refused before the
    // IN-DUPLICATE guard sees it. Folded as `pack::plan::plan_packing`'s index of writers is.
    let fold = |p: &Path| slash(p).to_lowercase();
    let mut taken: BTreeMap<String, PathBuf> = jobs
        .iter()
        .filter(|j| {
            !matches!(
                j.status,
                JobStatus::PackingInput { .. } | JobStatus::Error { .. }
            )
        })
        .map(|j| (fold(&j.output), j.input.clone()))
        .collect();

    let mut out = DerivePlan {
        member_sets: member_sets
            .into_iter()
            .filter(|(p, _)| gone.contains(p.as_path()))
            .collect(),
        ..DerivePlan::default()
    };
    let folded = |f: InputFile| InputFile {
        game_path: vanilla_game_path(&f.game_path),
        ..f
    };
    for set in &d.left_out.sets {
        let file = |p: &Option<PathBuf>| p.as_deref().and_then(|p| by_path.get(p).copied());
        let (albedo, normal) = (file(&set.albedo), file(&set.normal));
        // A `[files]` key names these two by their own paths, so only the globs need the folded ones.
        if ctx.files.globs.is_some() {
            for f in albedo.into_iter().chain(normal) {
                ctx.files.note_globs(&folded(f.clone()));
            }
        }
        if let Some(anchor) = albedo.or(normal).filter(|_| d.left_out.cm) {
            visit!(LeftOutNames, 1);
            let m = folded(virtual_input_as(anchor, "m"));
            ctx.files.note_globs(&m);
            out.left_out.push(m);
        }
    }
    let set_keys = keys.clone();
    for (set, key) in d.sets.iter().zip(keys) {
        if let Some(first) = set.dds.first() {
            // One skip per file (review M2): this replaces its `IN-DDS-SKIPPED`.
            skipped.retain(|s| s.path != *first);
            skipped.push(SkippedFile {
                path: first.clone(),
                output: by_path
                    .get(first.as_path())
                    .map_or_else(|| first.clone(), |f| f.output.clone()),
                set: key,
                code: Some(Code::DeriveDdsSource),
                reason: format!(
                    "set {} is not converted: {} is DDS, and DDS is never read for conversion",
                    set.id,
                    set.dds
                        .iter()
                        .map(|p| name(p))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            });
            continue;
        }
        let unread = reads(set).filter(|p| failed.contains(p));
        let lost = match unread.collect::<BTreeSet<_>>().len() {
            0 => None,
            n => Some(SetNote {
                id: set.id.clone(),
                why: format!(
                    "not derived: {n} map{} failed in the {} export",
                    if n == 1 { "" } else { "s" },
                    match d.mode {
                        DeriveMode::Vanilla => "Vanilla",
                        DeriveMode::Cm => "CM",
                    }
                ),
            }),
        };
        // No other file of the set is in this plan: they all failed or are gone.
        let Some(key) = key else {
            out.lost.extend(lost);
            continue;
        };
        let colour = |p: &Option<PathBuf>| p.as_deref().and_then(|p| by_path.get(p).copied());
        let (albedo, normal) = (colour(&set.albedo), colour(&set.normal));
        let Some(anchor) = albedo.or(normal) else {
            let first = set.members.first().cloned().unwrap_or_default();
            skipped.push(SkippedFile {
                output: by_path
                    .get(first.as_path())
                    .map_or_else(|| first.clone(), |f| f.output.clone()),
                path: first,
                set: Some(key),
                code: Some(Code::DeriveNoAlbedo),
                reason: format!("set {} is not converted: no albedo and no _n", set.id),
            });
            continue;
        };
        if lost.is_some() {
            out.lost.extend(lost);
            continue;
        }

        let metal_source = source_path(&set.metal).is_some();
        let grass = set.shader == Shader::PbrGrass;
        // Landscape and grass have no metal, env `_m` or NIF suggestion (TA5, O3; Note CN).
        let object = !grass && set.shader != Shader::PbrLandscape;
        // TA8: otherwise the CM diffuse equals the vanilla one.
        let cm_diffuse = object
            && d.params.keep_metal_brightness
            && metal_source
            && d.params.keep_metal_strength > 0.0;
        let mut kinds = vec![];
        let mut notes = vec![];
        match d.mode {
            DeriveMode::Vanilla => {
                if albedo.is_some() {
                    kinds.push(VanillaDiffuse);
                }
                // O3: vanilla grass is the converted diffuse only.
                if normal.is_some() && !grass {
                    kinds.push(LegacyN);
                }
                if metal_source && object {
                    // TA13: the vote for the file the Vanilla folder gets for the colour member, which the mesh names.
                    let file = place(&anchor.output, &anchor.game_path);
                    let file = vanilla_file_path(
                        file.strip_prefix(root).unwrap_or(&file),
                        &anchor.game_path,
                    );
                    let stem = anchor
                        .output
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy();
                    // Trace #17: an albedo anchor keeps its own stem (steel_d, the name the vanilla file gets and the GUI asks
                    // the scan for, CN68); only a normal-only anchor drops its _n.
                    let stem = if albedo.is_some() {
                        stem.into_owned()
                    } else {
                        crate::group::split_suffix(&stem).0
                    };
                    let mesh = mesh_key(&file, &stem);
                    // No scan, or no scanned mesh with the Environment Map shader: no env _m, silently (Note FM).
                    if d.scanned
                        && (req.mesh_shaders)
                            .get(&mesh)
                            .is_some_and(|v| v.contains(&Shader::Envmap))
                    {
                        kinds.push(EnvM);
                    }
                }
            }
            // shortcut: a grass set with no `_n` writes no stack; build one on a flat normal if such sets turn up.
            DeriveMode::Cm if grass => {
                if albedo.is_some() && normal.is_some() {
                    kinds.push(GrassStack);
                }
            }
            DeriveMode::Cm => {
                kinds.push(CmM);
                if albedo.is_some() && cm_diffuse {
                    kinds.push(CmDiffuse);
                }
            }
        }
        let shader = match (d.mode, set.shader) {
            (DeriveMode::Cm, Shader::PbrGrass) => Shader::ComplexGrass,
            (DeriveMode::Cm, _) => Shader::ComplexMaterial,
            (DeriveMode::Vanilla, Shader::PbrLandscape) => Shader::Landscape,
            (DeriveMode::Vanilla, _) if kinds.contains(&EnvM) => Shader::Envmap,
            (DeriveMode::Vanilla, _) => Shader::Default,
        };
        // In CM mode only a CM diffuse or the grass stack would need the albedo (review M1).
        if albedo.is_none() && (d.mode == DeriveMode::Vanilla || cm_diffuse || grass) {
            notes.push(Warning::new(
                Code::DeriveNoAlbedo,
                format!("set {}: no albedo, so no diffuse is written", set.id),
            ));
            // Note PT: the set's other outputs are made, so no list of files says what the folder lacks.
            out.lost.push(SetNote {
                id: set.id.clone(),
                why: match d.mode {
                    DeriveMode::Vanilla => "no albedo, so the Vanilla folder has no diffuse",
                    DeriveMode::Cm if grass => {
                        "no albedo, so the CM folder has no complex-grass texture"
                    }
                    DeriveMode::Cm => "no albedo, so the CM folder has no diffuse",
                }
                .into(),
            });
        }
        if normal.is_none() && grass && d.mode == DeriveMode::Cm {
            out.lost.push(SetNote {
                id: set.id.clone(),
                why: "no _n, so the CM folder has no complex-grass texture".into(),
            });
        }
        // TA11: members that feed no slot are reported once, on the Vanilla plan.
        if d.mode == DeriveMode::Vanilla {
            let used: BTreeSet<&Path> = reads(set).collect();
            for m in set.members.iter().filter(|m| !used.contains(m.as_path())) {
                let reason = "no vanilla or complex-material map uses it";
                notes.push(
                    Warning::new(
                        Code::DeriveNotConverted,
                        format!("{} is not converted: {reason}", name(m)),
                    )
                    .with_data(json!({ "member": slash(m), "reason": reason })),
                );
            }
        }

        // The anchor's name without its own suffix. What else that ends in is the set's name (`iron_metal`).
        let stem = anchor.output.file_stem().unwrap_or_default();
        let stem = stem.to_string_lossy();
        let own = match albedo {
            Some(_) => &["d"][..],
            None => &["n", "msn"],
        };
        let base = own.iter().find_map(|s| crate::group::cut_tail(&stem, s));
        let base = base.unwrap_or(&stem);
        let first_cand = out.candidates.len();
        let any = !kinds.is_empty();
        for kind in kinds {
            let job = derive_job(kind, set, d, &anchor.path);
            let mut input = match kind {
                VanillaDiffuse | CmDiffuse | GrassStack => anchor.clone(),
                LegacyN => normal.unwrap_or(anchor).clone(),
                CmM | EnvM => {
                    let mut m = virtual_input_as(anchor, "m");
                    // Explicit paths can rename the outputs, and the `_m` belongs to the diffuse and the `_n` beside it.
                    m.output.set_file_name(format!("{base}_m.dds"));
                    m
                }
            };
            let source_file = input.clone();
            let own = input.output.clone();
            input.output = place(&input.output, &input.game_path);
            input.game_path = vanilla_game_path(&input.game_path);
            input.path.clone_from(&job.sources[0].path);
            // Note PT: here, not only where the candidate is resolved, which one refused below never is.
            ctx.files.note_globs(&input);
            let st = kind.subtype(job.landscape);
            let paths: Vec<PathBuf> = job.sources.iter().map(|s| s.path.clone()).collect();
            // P6 (TA22): sources of different aspect ratios fail at plan time, as a packing recipe does; smaller
            // ones of the same ratio are enlarged to the largest (Note FM30).
            let mut resized = None;
            match check_file_sizes(&paths) {
                Err(PackError::SizeMismatch(found)) => {
                    let w = size_mismatch_warning(&input.output, &found);
                    jobs.push(recipe_error_job(ctx, &input, &key, st, kind.id(), w));
                    continue;
                }
                Ok((to, found)) => resized = resized_warning(&input.output, &found, to),
                Err(_) => {}
            }
            if let Some(other) = taken.get(&fold(&input.output)) {
                let w = Warning::new(
                    Code::DerivePathConflict,
                    format!(
                        "{} is also written from {}; that file is kept and set {} is not written there",
                        slash(&input.output),
                        slash(other),
                        set.id
                    ),
                )
                .with_data(json!({ "output": slash(&input.output), "other": slash(other) }));
                // TI3: the unfolded name can itself belong to the winner. An error job never writes,
                // so its key can use a reserved, non-DDS name without claiming a real output.
                let mut refused = input;
                refused.output = if taken.contains_key(&fold(&own)) {
                    req.output_root.join(format!(
                        "{}{}/{}",
                        crate::events::REFUSED_RECIPE,
                        set.id,
                        kind.id()
                    ))
                } else {
                    own
                };
                jobs.push(recipe_error_job(ctx, &refused, &key, st, kind.id(), w));
                continue;
            }
            taken.insert(fold(&input.output), input.path.clone());
            let source = match kind {
                VanillaDiffuse | CmDiffuse | GrassStack => set.albedo_subtype,
                LegacyN => set.normal_subtype,
                CmM | EnvM => None,
            };
            out.candidates.push(DeriveCandidate {
                set_key: key.clone(),
                input,
                inherits: source.filter(|s| *s != st).map(|_| source_file),
                job,
                notes: vec![],
                resized,
                nif: None,
            });
        }
        if any {
            out.picks.insert(
                key.clone(),
                ShaderPick {
                    shader,
                    provenance: ShaderOrigin::Derived,
                    wanted: None,
                },
            );
        }
        let mine = &mut out.candidates[first_cand..];
        let find = |c: &[DeriveCandidate], k: &[DeriveKind]| {
            c.iter().position(|c| k.contains(&c.job.kind))
        };
        if let Some(i) =
            find(mine, &[VanillaDiffuse, CmDiffuse]).or((!mine.is_empty()).then_some(0))
        {
            mine[i].notes = notes;
        }
        if d.mode == DeriveMode::Vanilla && object {
            if let Some(i) = find(mine, &[LegacyN]).or(find(mine, &[VanillaDiffuse])) {
                mine[i].nif = Some(metal_source);
            }
        }
    }
    // Final review M4b: a kept `_p` follows its set. A set with no derived candidate (a failed member, only error
    // jobs) drops it, and `report_unread` ends it as not converted.
    let derived: BTreeSet<&str> = out.candidates.iter().map(|c| c.set_key.as_str()).collect();
    let lost: BTreeSet<String> = d
        .sets
        .iter()
        .zip(&set_keys)
        .filter(|(_, k)| k.as_deref().is_none_or(|k| !derived.contains(k)))
        .map(|(s, _)| id_key(s))
        .collect();
    jobs.retain(|j| !kept(j) || holds(&lost, j));
    out
}

/// Review I1: a `DERIVE-NOT-CONVERTED` skip for each member of `d`'s sets and of `d.drop` that nothing else ends:
/// no derived job in `jobs` reads it (those get a `packed_source` event in `run`), and it has no skip, no earlier
/// failure (`failed`, before the derive admission) and was not cancelled. So every discovered file gets one
/// terminal event, keyed by its own output: `_g`, members left out (C2), the other members of a set
/// skipped for DDS or no albedo, and the sources of an error or failed derived job. A member in `own` (its own
/// output is written by a job) is ended by that job.
#[allow(
    clippy::too_many_arguments,
    reason = "the derive step's read-only inputs (request, member sets, files, jobs, failed, cancelled, own) and the skipped list it appends to, each a separate local of the planner at its one call site"
)]
pub fn report_unread(
    d: &DeriveRequest,
    member_sets: &BTreeMap<PathBuf, String>,
    files: &[InputFile],
    jobs: &[ResolvedJob],
    skipped: &mut Vec<SkippedFile>,
    failed: &[FailedFile],
    cancelled: &[PathBuf],
    own: &BTreeSet<PathBuf>,
) {
    let mut ended: BTreeSet<&Path> = jobs
        .iter()
        .filter_map(|j| j.derive.as_ref())
        .flat_map(|dj| dj.sources.iter().map(|s| s.path.as_path()))
        .chain(failed.iter().map(|f| f.path.as_path()))
        .chain(cancelled.iter().map(PathBuf::as_path))
        .chain(own.iter().map(PathBuf::as_path))
        // Final review M4a: a kept landscape `_p` (O6) is ended by its own job under the folded key, or by the
        // `packed_source` of its kept `Parallax` recipe.
        .chain(
            jobs.iter()
                .filter(|j| j.derive.is_none() && !matches!(j.status, JobStatus::Error { .. }))
                .flat_map(|j| {
                    std::iter::once(j.input.as_path()).chain(
                        j.pack
                            .iter()
                            .flat_map(|p| p.sources.iter().map(|s| s.path.as_path())),
                    )
                }),
        )
        // Note DY: a helper whose filled job is kept ends with that job's `filled into`.
        .chain(
            jobs.iter()
                .filter_map(|j| j.fill.as_ref())
                .map(|f| f.source.path.as_path()),
        )
        .collect();
    let had: BTreeSet<PathBuf> = skipped.iter().map(|s| s.path.clone()).collect();
    ended.extend(had.iter().map(PathBuf::as_path));
    let by_path: BTreeMap<&Path, &InputFile> =
        files.iter().map(|f| (f.path.as_path(), f)).collect();
    let members = d
        .sets
        .iter()
        .flat_map(|s| s.members.iter().map(move |m| (m, Some(s))))
        .chain(d.drop.iter().map(|m| (m, None)));
    let mut new = vec![];
    for (m, set) in members {
        // Only discovered files: a hand-built set may name a member outside the inputs.
        let Some(f) = by_path.get(m.as_path()) else {
            continue;
        };
        if !ended.insert(m.as_path()) {
            continue;
        }
        new.push(SkippedFile {
            path: m.clone(),
            output: f.output.clone(),
            set: member_sets.get(m).cloned(),
            code: Some(Code::DeriveNotConverted),
            reason: match set {
                Some(s) => format!("{} is not converted (set {})", name(m), s.id),
                None => format!("{} is not converted: its set is left out", name(m)),
            },
        });
    }
    skipped.extend(new);
}

/// Resolves an assembled candidate as its kind's sub-type (provenance `recipe:<kind>`), with the set's notes and
/// its NIF suggestion. The caller adds `provenance["target"]`, as for every job.
pub fn finish_derived(
    ctx: &ResolveCtx,
    c: &DeriveCandidate,
    set: &TextureSet,
    analysis: &Analysis,
    info: &SourceInfo,
    mean_rough: f64,
) -> ResolvedJob {
    let kind = c.job.kind;
    let facts = FileFacts {
        input: &c.input,
        suffix: kind.suffix(),
        alias: None,
        set,
        analysis,
        info,
    };
    let decision = SubtypeDecision {
        subtype: kind.subtype(c.job.landscape),
        provenance: Provenance::Recipe(kind.id().into()),
        decided: true,
        suggestions: vec![],
        waits: false,
    };
    let mut job = resolve_decided_inheriting(ctx, &facts, decision, c.inherits.as_ref());
    // CN14: the stack's bottom half is the `_n`, whose specular alpha `remove` would drop (an opaque albedo, mesh
    // evidence or an explicit layer).
    if kind == DeriveKind::GrassStack && job.profile.alpha.policy == AlphaPolicy::Remove {
        job.profile.alpha.policy = AlphaPolicy::Cutout;
        job.provenance
            .insert("alpha.policy".into(), Provenance::Recipe(kind.id().into()));
    }
    job.warnings.extend(c.notes.iter().cloned());
    job.warnings.extend(c.resized.clone());
    if let Some(env_map) = c.nif {
        let glossiness = nif_glossiness(mean_rough);
        job.warnings.push(
            Warning::new(
                Code::DeriveNifSuggest,
                format!(
                    "suggested NIF values: glossiness {glossiness:.1}, specular strength 1.0{}",
                    if env_map {
                        ", Environment Map shader"
                    } else {
                        ""
                    }
                ),
            )
            .with_data(json!({
                "glossiness": glossiness,
                "specular_strength": 1.0,
                "env_map": env_map,
            })),
        );
    }
    job.derive = Some(c.job.clone());
    job
}
