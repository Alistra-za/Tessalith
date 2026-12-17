//! Note DY: which alpha channel each helper of a set fills (Rulings 4-8, 11, 12). Runs before `plan_packing` and
//! decides only from the plain file jobs, the [`AlphaFacts`] and the `helper.*` selectors; packed targets belong to
//! packing (`pack::recipes_for_sel`).
use super::{AlphaTarget, FillJob, FillTarget, HelperRole, HelperSel};
use crate::config::{Category, RawMap, Subtype, Target};
use crate::discover::{InputFile, InputKind};
use crate::group::TextureSet;
use crate::pack::common_size;
use crate::pack::plan::{raw_role, resized_warning, size_mismatch_warning};
use crate::pack::PackSource;
use crate::policy::{helper_requested, JobStatus, ResolveCtx, ResolvedJob};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// What pass 1 knows of a file's alpha and size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlphaFacts {
    /// Ruling 6: no alpha, a constant 255 alpha, or alpha min == max, judged on the original source.
    pub empty: bool,
    pub size: (u32, u32),
}

/// A helper landed on a target: `target` is the target job's `input` (jobs are found by input everywhere).
#[derive(Debug, Clone, PartialEq)]
pub struct FillCandidate {
    pub set_key: String,
    pub target: PathBuf,
    pub fill: FillJob,
    /// `PACK-SOURCE-RESIZED` when the helper and the target differ in size (an assigned fill; Note FM30).
    pub resized: Option<crate::codes::Warning>,
    /// `FILL-COLOUR-UPSCALED` when the target is the enlarged one; it counts only for a colour sub-type, which
    /// `size_warning` judges (Note NS18).
    pub upscaled: Option<crate::codes::Warning>,
}

impl FillCandidate {
    /// Note NS18: the one size diagnostic of the filled job, by the sub-type `st` it has once its filled image is
    /// resolved (a rule on the filled alpha can change it).
    pub fn size_warning(&self, st: Subtype) -> Option<&crate::codes::Warning> {
        self.upscaled
            .as_ref()
            .filter(|_| st.category() == Category::Color)
            .or(self.resized.as_ref())
    }
}

/// The alpha fills of a batch. `used` and `not_used` cover only helpers that had an alpha target: a helper may miss
/// every alpha target and still feed a packed channel, so the caller reconciles `not_used` with packing's unused list.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FillPlan {
    pub candidates: Vec<FillCandidate>,
    pub used: BTreeSet<PathBuf>,
    /// Helper → why it fills no alpha (the first reason over its targets).
    pub not_used: BTreeMap<PathBuf, String>,
    /// (Set key, helper) → the hand-set alpha targets that got no job in that set, with the reason. Per set, since a
    /// shared helper (Note HH1) can land in one set and miss in another.
    pub skipped_targets: BTreeMap<(String, PathBuf), Vec<(FillTarget, String)>>,
}

/// Ruling 5: the alpha a role fills when nothing is hand-set (`cnr.a` never: base roughness is not coat roughness).
fn suggested(role: RawMap) -> Option<AlphaTarget> {
    match role {
        RawMap::Opacity => Some(AlphaTarget::Diffuse),
        RawMap::Specular => Some(AlphaTarget::N),
        RawMap::FuzzWeight => Some(AlphaTarget::F),
        RawMap::SubsurfaceWeight => Some(AlphaTarget::S),
        _ => None,
    }
}

/// Ruling 4: the sub-types whose alpha `t` is.
pub(super) fn accepts(t: AlphaTarget, s: Subtype) -> bool {
    match t {
        AlphaTarget::Diffuse => matches!(
            s,
            Subtype::Diffuse | Subtype::PbrAlbedo | Subtype::SkinAlbedo
        ),
        AlphaTarget::N => s == Subtype::Normal,
        AlphaTarget::F => s == Subtype::PbrFuzz,
        AlphaTarget::S => s == Subtype::PbrSubsurface,
        AlphaTarget::Cnr => s == Subtype::CoatNormal,
    }
}

fn what(t: AlphaTarget) -> &'static str {
    match t {
        AlphaTarget::Diffuse => "colour texture",
        AlphaTarget::N => "non-PBR _n",
        AlphaTarget::F => "_f",
        AlphaTarget::S => "_s",
        AlphaTarget::Cnr => "_cnr",
    }
}

fn name(p: &Path) -> String {
    p.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Ruling 4: a plain file job (no recipe, derive or cube) that converts.
pub(super) fn plain(j: &ResolvedJob) -> bool {
    j.pack.is_none()
        && j.derive.is_none()
        && j.cube.is_none()
        && !matches!(
            j.status,
            JobStatus::Error { .. } | JobStatus::PackingInput { .. }
        )
}

struct Helper<'a> {
    f: &'a InputFile,
    role: RawMap,
    sel: HelperSel,
    targets: Vec<AlphaTarget>,
}

/// Note NS18: the target `output` is enlarged from `from` to `to` to match `helper`. It has no Go to: the
/// helper is chosen in the Helpers dialog, not in a panel field.
fn colour_upscaled_warning(
    output: &Path,
    helper: &Path,
    from: (u32, u32),
    to: (u32, u32),
) -> crate::codes::Warning {
    crate::codes::Warning::new(
        crate::codes::Code::FillColourUpscaled,
        format!(
            "{}: the colour map is enlarged from {}x{} to {}x{} to match its helper {}; use a helper of the colour map's size to keep it sharp.",
            name(output),
            from.0,
            from.1,
            to.0,
            to.1,
            name(helper)
        ),
    )
    .with_data(serde_json::json!({
        "output": output.to_string_lossy().replace('\\', "/"),
        "helper": helper.to_string_lossy().replace('\\', "/"),
        "from": [from.0, from.1],
        "to": [to.0, to.1],
    }))
}

/// Plans every set's alpha fills (Rulings 4-8). An assigned fill whose aspect ratio differs from its target's turns
/// the target job into a `PACK-SIZE-MISMATCH` error; nothing else changes `jobs`.
pub fn plan_fills(
    ctx: &ResolveCtx,
    sets: &[TextureSet],
    files: &[InputFile],
    jobs: &mut [ResolvedJob],
    facts: &BTreeMap<PathBuf, AlphaFacts>,
) -> FillPlan {
    let mut out = FillPlan::default();
    // Owned keys: a map borrowed from jobs would block the &mut jobs[ji] below. Values keep plan order.
    let mut by_input: HashMap<PathBuf, Vec<usize>> = HashMap::new();
    for (i, j) in jobs.iter().enumerate() {
        by_input.entry(j.input.clone()).or_default().push(i);
    }
    let jobs_of = |p: &Path| by_input.get(p).into_iter().flatten().copied();
    for set in sets {
        // The targets are members only; a shared file (Note HH1) is a helper here as a member is.
        let members: Vec<&InputFile> = set.members.iter().map(|&i| &files[i]).collect();
        let mut helpers = vec![];
        for f in set.members.iter().chain(&set.shares).map(|&i| &files[i]) {
            // Ruling 12: images only.
            if f.kind != InputKind::Image {
                continue;
            }
            let sel = helper_requested(ctx, f);
            let role = match sel.role {
                Some(HelperRole::NotHelper) => continue,
                Some(HelperRole::Raw(r)) => r,
                // The file's own job decides (Note DR: a skin `_f` has its role there only); any other job converts it
                // alone (DY2, final review I1). Only a file with no job (failed or cancelled) falls back to its name.
                None => match jobs_of(&f.path)
                    .map(|i| &jobs[i])
                    .find(|j| j.pack.is_none())
                {
                    Some(j) => match j.status {
                        JobStatus::PackingInput { role } => role,
                        _ => continue,
                    },
                    None => match raw_role(f) {
                        Some(r) => r,
                        None => continue,
                    },
                },
            };
            let mut targets: Vec<AlphaTarget> = match &sel.fills {
                Some(v) => v
                    .iter()
                    .filter_map(|t| match t {
                        FillTarget::Alpha(a) => Some(*a),
                        FillTarget::Packed { .. } => None,
                    })
                    .collect(),
                None => suggested(role).into_iter().collect(),
            };
            // A target listed twice is planned once; its second turn would find its own win and report it.
            let mut seen = Vec::with_capacity(targets.len());
            targets.retain(|t| {
                let new = !seen.contains(t);
                seen.push(*t);
                new
            });
            if !targets.is_empty() {
                helpers.push(Helper {
                    f,
                    role,
                    sel,
                    targets,
                });
            }
        }
        // Ruling 8: assigned before suggested, then the first by path.
        helpers.sort_by(|a, b| (!a.sel.assigned(), &a.f.path).cmp(&(!b.sel.assigned(), &b.f.path)));
        let mut winner: BTreeMap<String, PathBuf> = BTreeMap::new();
        for h in helpers {
            let assigned = h.sel.assigned();
            let mut landed = false;
            let mut why = vec![];
            for t in h.targets {
                let id = FillTarget::Alpha(t).id();
                if let Some(w) = winner.get(&id) {
                    why.push((
                        FillTarget::Alpha(t),
                        format!("{id} is filled by {}", name(w)),
                    ));
                    continue;
                }
                // Two matching jobs in one set: the first by input.
                let Some(ji) = (0..jobs.len())
                    .filter(|&i| {
                        let j = &jobs[i];
                        j.input != h.f.path
                            && members.iter().any(|m| m.path == j.input)
                            && plain(j)
                            && accepts(t, j.profile.subtype)
                    })
                    .min_by(|&a, &b| jobs[a].input.cmp(&jobs[b].input))
                else {
                    let under = if ctx.target == Target::Vanilla {
                        " under vanilla"
                    } else {
                        ""
                    };
                    why.push((
                        FillTarget::Alpha(t),
                        format!("no {} planned{under}", what(t)),
                    ));
                    continue;
                };
                let target = jobs[ji].input.clone();
                // A file without facts failed to load; its own error reports it.
                let (Some(hf), Some(tf)) = (facts.get(&h.f.path), facts.get(&target)) else {
                    let missing = if facts.contains_key(&h.f.path) {
                        &target
                    } else {
                        &h.f.path
                    };
                    why.push((
                        FillTarget::Alpha(t),
                        format!("{} was not analysed", name(missing)),
                    ));
                    // An assigned fill still holds its target: no suggested helper takes it instead.
                    if assigned {
                        winner.insert(id, h.f.path.clone());
                    }
                    continue;
                };
                let fill = FillJob {
                    source: PackSource {
                        read: None,
                        // From the helper's planned job, never the file system (a pure planner).
                        stamp: jobs_of(&h.f.path).next().and_then(|i| jobs[i].source),
                        path: h.f.path.clone(),
                        role: h.role,
                    },
                    read: h.sel.read,
                    invert: h.sel.invert,
                    assigned,
                };
                let (mut resized, mut upscaled) = (None, None);
                if hf.size != tf.size {
                    let ((hw, hh), (tw, th)) = (hf.size, tf.size);
                    if !assigned {
                        // Ruling 7: a suggestion never makes an existing project fail.
                        why.push((
                            FillTarget::Alpha(t),
                            format!("{hw}x{hh}, target {tw}x{th}: sizes differ"),
                        ));
                        continue;
                    }
                    let found = [(h.f.path.clone(), hw, hh), (target.clone(), tw, th)];
                    let j = &mut jobs[ji];
                    match common_size(&[hf.size, tf.size]) {
                        // Note FM30: the smaller of the two is enlarged to the other's size when the load applies
                        // the fill.
                        Some(to) => {
                            resized = resized_warning(&j.output, &found, to);
                            upscaled = (tf.size != to).then(|| {
                                colour_upscaled_warning(&j.output, &h.f.path, tf.size, to)
                            });
                        }
                        None => {
                            // Ruling 7: the user asked; never silently drop it.
                            j.status = JobStatus::Error {
                                codes: vec![crate::codes::Code::PackSizeMismatch],
                            };
                            j.warnings.push(size_mismatch_warning(&j.output, &found));
                            // The error job keeps the helper, so the run ends the helper with this output (never
                            // run).
                            j.fill = Some(fill);
                            winner.insert(id, h.f.path.clone());
                            landed = true;
                            continue;
                        }
                    }
                }
                if !assigned && !tf.empty {
                    why.push((
                        FillTarget::Alpha(t),
                        format!("{} already has alpha", name(&target)),
                    ));
                    continue;
                }
                out.candidates.push(FillCandidate {
                    set_key: set.key.clone(),
                    target,
                    fill,
                    resized,
                    upscaled,
                });
                winner.insert(id, h.f.path.clone());
                landed = true;
            }
            // Note HH1: a shared helper is planned once per set; the set it lands in wins over one it didn't.
            // Note NW4: a hand-set target that got no job keeps its reason, whether the helper filled another alpha
            // target, only packs, or fills nothing (the report drops it again in that last case).
            if h.sel.fills.is_some() && !why.is_empty() {
                out.skipped_targets
                    .insert((set.key.clone(), h.f.path.clone()), why.clone());
            }
            if landed {
                out.used.insert(h.f.path.clone());
                out.not_used.remove(&h.f.path);
            } else if let Some((_, r)) = why.into_iter().next() {
                if !out.used.contains(&h.f.path) {
                    out.not_used.insert(h.f.path.clone(), r);
                }
            }
        }
    }
    out
}
