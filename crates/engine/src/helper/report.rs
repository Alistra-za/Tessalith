//! Note DY: one report per helper of a planned batch: what it is, where it really went, what else it could fill and,
//! when it fills nothing, why. Built from the finished plan, so the GUI never decides any of it.
use super::plan::{accepts, plain, reads_packed_hair, FillPlan};
use super::{AlphaTarget, FillTarget, HelperRead, HelperRole};
use crate::codes::Code;
use crate::config::{PackRecipe, RawMap, Target};
use crate::discover::{InputFile, InputKind};
use crate::group::TextureSet;
use crate::pack::file_name;
use crate::pack::plan::{chosen_skin, raw_role, written_recipes};
use crate::pack::{ChannelSource, RecipeKind};
use crate::policy::{helper_requested, JobStatus, ResolveCtx, ResolvedJob};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub struct HelperReport {
    pub path: PathBuf,
    pub set_key: String,
    pub role: HelperRole,
    pub role_hand_set: bool,
    /// Where it really went: packed channels or an alpha fill.
    pub fills: Vec<FillTarget>,
    pub fills_hand_set: bool,
    /// The alpha targets planned in its set (Ruling 4) and the channels of the packed recipes valid there; for a hair flow
    /// only `n.ba`, where the set can take it (Note PP).
    pub options: Vec<FillTarget>,
    pub skipped_targets: Vec<(FillTarget, String)>,
    /// Why it fills nothing (`None` when `fills` is not empty).
    pub not_used: Option<String>,
    pub read: Option<HelperRead>,
    pub invert: bool,
    /// The outputs it fills: its own set's first, then those of the sets that share it (Note HH1).
    pub outputs: Vec<PathBuf>,
    /// Note HH1: the keys of the sets that share the file, sorted.
    pub shared_with: Vec<String>,
    /// Note HH7: the keys of the sets in `shared_with` whose jobs it lands in (a packed channel or an alpha fill).
    pub used_by: Vec<String>,
}

/// Note NW4: one plain line for each hand-set fill target that got no job while its helper fills another, for the CLI
/// (the GUI shows the same reasons in its helper panel). A helper that fills nothing has no `skipped_targets` (its own
/// job's PACK-UNUSED-INPUT line says why), so it gets none here.
pub fn skipped_lines(helpers: &[HelperReport]) -> Vec<String> {
    SkippedTargets::default().add(helpers)
}

/// A later phase can skip a second helper with the same name, so keep paths until the last phase.
#[derive(Default)]
pub(crate) struct SkippedTargets(Vec<(PathBuf, FillTarget, String)>);

impl SkippedTargets {
    pub(crate) fn add(&mut self, helpers: &[HelperReport]) -> Vec<String> {
        for h in helpers {
            for (target, why) in &h.skipped_targets {
                self.0.push((h.path.clone(), *target, why.clone()));
            }
        }
        let mut names = HashMap::new();
        for (path, _, _) in &self.0 {
            let first = names.entry(path.file_name()).or_insert(Some(path));
            if *first != Some(path) {
                *first = None;
            }
        }
        let mut seen = std::collections::HashSet::new();
        self.0
            .iter()
            .filter(|(path, target, _)| seen.insert((path, target.id_parts())))
            .map(|(path, target, why)| {
                let file = if names[&path.file_name()].is_some() {
                    file_name(path)
                } else {
                    crate::manifest::slash(path).into()
                };
                format!("helper {file}: {} not filled: {why}", target.id())
            })
            .collect()
    }
}

/// The texts that say why a helper's own job converts nothing.
const NOT_USED: [Code; 2] = [Code::PackUnusedInput, Code::InPackingInput];

/// The channels a packed recipe holds a source in (`_p` and the env-mask `_m` have only R).
fn channels(kind: RecipeKind) -> impl Iterator<Item = u8> {
    (0..4u8).filter(move |&c| crate::pack::slot_of(kind, usize::from(c)).is_some())
}

/// The cs or vanilla recipes a hand-set fill may name in this set (`packed_target`'s rules), whether planned or not.
/// `first` is a member of the set: the recipe's `[files]` keys are named after it.
fn packed_kinds(
    ctx: &ResolveCtx,
    set: &TextureSet,
    first: &InputFile,
    planned: &[RecipeKind],
    packing: Option<RecipeKind>,
) -> Vec<RecipeKind> {
    match ctx.target {
        Target::Cs => {
            let cs = planned
                .iter()
                .copied()
                .find(|k| matches!(k, RecipeKind::Rmaos | RecipeKind::Rfaos))
                .or(packing);
            // None planned: the one a hand-set fill would build. Its green is another map in each.
            let cs = cs.unwrap_or_else(|| {
                let (rfaos, rmaos) = written_recipes(ctx, set, first, None);
                let auto = rfaos == PackRecipe::Auto && rmaos == PackRecipe::Auto;
                if rfaos == PackRecipe::Rfaos
                    || rmaos == PackRecipe::Rfaos
                    || auto && chosen_skin(ctx, set)
                {
                    RecipeKind::Rfaos
                } else {
                    RecipeKind::Rmaos
                }
            });
            vec![cs, RecipeKind::Parallax]
        }
        Target::Vanilla => {
            let complex = ctx
                .shaders
                .get(&set.key)
                .is_some_and(|p| p.shader == crate::shader::Shader::ComplexMaterial);
            vec![if complex {
                RecipeKind::CpmM
            } else {
                RecipeKind::VanillaM
            }]
        }
    }
}

/// Every helper of every set, by set key then file name.
pub fn reports(
    ctx: &ResolveCtx,
    sets: &[TextureSet],
    files: &[InputFile],
    jobs: &[ResolvedJob],
    fills: &FillPlan,
    cs_kinds: &std::collections::BTreeMap<String, RecipeKind>,
    refused_green: &std::collections::BTreeSet<(String, PathBuf)>,
) -> Vec<HelperReport> {
    let index = crate::shader::JobIndex::new(jobs);
    let mut out = vec![];
    let mut sets: Vec<&TextureSet> = sets.iter().collect();
    sets.sort_by(|a, b| a.key.cmp(&b.key));
    // Note HH1: file index → the sets that share it, each once, in key order.
    let mut sharers: HashMap<usize, Vec<&TextureSet>> = HashMap::new();
    visit!(SharerBuilds, 1);
    for &s in &sets {
        visit!(ReportShares, 1 + s.shares.len());
        for &i in &s.shares {
            let v = sharers.entry(i).or_default();
            if !v.last().is_some_and(|l| std::ptr::eq(*l, s)) {
                v.push(s);
            }
        }
    }
    // Where `f` went among `jobs`: packed channels and alpha fills.
    let went_in = |jobs: &[&ResolvedJob], f: &InputFile| {
        let mut went: Vec<(FillTarget, PathBuf)> = vec![];
        for j in jobs {
            if let Some(pk) = &j.pack {
                for (c, ch) in pk.channels.iter().enumerate() {
                    if matches!(ch, ChannelSource::Source { path, .. } if *path == f.path) {
                        let t = FillTarget::Packed {
                            suffix: pk.kind.suffix(),
                            channel: c as u8,
                        };
                        went.push((t, j.output.clone()));
                    }
                }
            }
            if let Some(x) = j.fill.as_ref().filter(|x| x.source.path == f.path) {
                // Note PP: a target packed with a flow has another sub-type now, so the fill says which it was.
                let target = if x.two_channel() {
                    Some(FillTarget::NormalFlow)
                } else {
                    AlphaTarget::ALL
                        .into_iter()
                        .find(|&a| accepts(a, j.profile.subtype))
                        .map(FillTarget::Alpha)
                };
                went.extend(target.map(|t| (t, j.output.clone())));
            }
        }
        went
    };
    for &set in &sets {
        let in_set: Vec<&ResolvedJob> = index.in_set(&set.key).collect();
        let mut members: Vec<(usize, &InputFile)> = set
            .members
            .iter()
            .map(|&i| (i, &files[i]))
            .filter(|(_, f)| f.kind == InputKind::Image)
            .collect();
        members.sort_by(|(_, a), (_, b)| file_name(&a.path).cmp(&file_name(&b.path)));
        for (i, f) in members {
            let sel = helper_requested(ctx, f);
            // Note HH1: the sets that share it (sorted, as `sets` is) and their jobs.
            let sharing: &[&TextureSet] = sharers.get(&i).map_or(&[], Vec::as_slice);
            let shared_jobs: Vec<&ResolvedJob> =
                sharing.iter().flat_map(|s| index.in_set(&s.key)).collect();
            // A recipe's job has its first source as `input` (Note M8); it is not that source's own job. A refused one has
            // no `pack`, but is another set's where the source is shared.
            let own = index
                .by_input(&f.path)
                .find(|j| j.pack.is_none() && j.derive.is_none() && j.set_key == set.key);
            let packed_role = in_set.iter().chain(&shared_jobs).find_map(|j| {
                let pack = j
                    .pack
                    .iter()
                    .flat_map(|p| &p.sources)
                    .map(|s| (&s.path, s.role));
                let fill = j.fill.iter().map(|x| (&x.source.path, x.source.role));
                pack.chain(fill)
                    .find(|(p, r)| **p == f.path && *r != RawMap::Rmaos)
                    .map(|(_, r)| r)
            });
            let role = match (sel.role, own.map(|j| &j.status)) {
                (Some(HelperRole::NotHelper), _) => continue,
                (Some(r), _) => r,
                (None, Some(JobStatus::PackingInput { role })) => HelperRole::Raw(*role),
                // Converted as an ordinary file (a sub-type was named): no helper.
                (None, Some(_)) => continue,
                // Consumed by a recipe or a fill, or failed or cancelled before it had a job.
                (None, None) => match packed_role.or_else(|| raw_role(f)) {
                    Some(r) => HelperRole::Raw(r),
                    None => continue,
                },
            };
            let went = went_in(&in_set, f);
            let offers = |a: AlphaTarget| {
                in_set.iter().any(|j| {
                    let packed_n = j.fill.as_ref().is_some_and(|x| x.two_channel());
                    j.input != f.path
                        && plain(j)
                        && (accepts(a, j.profile.subtype) || (a == AlphaTarget::N && packed_n))
                })
            };
            let planned: Vec<RecipeKind> = in_set
                .iter()
                .filter_map(|j| j.pack.as_ref().map(|p| p.kind))
                .collect();
            // A fuzz map is never offered the green of `_rmaos`, its metallic.
            let fuzz = role == HelperRole::Raw(RawMap::Fuzz);
            let packing = cs_kinds.get(&set.key).copied();
            let key = (set.key.clone(), f.path.clone());
            let refused = fuzz && refused_green.contains(&key);
            let packed = packed_kinds(ctx, set, f, &planned, packing)
                .into_iter()
                .flat_map(|k| {
                    channels(k)
                        .filter(move |&c| {
                            let green = c == 1 && fuzz;
                            !(green
                                && (k == RecipeKind::Rmaos || refused && k == RecipeKind::Rfaos))
                        })
                        .map(move |channel| FillTarget::Packed {
                            suffix: k.suffix(),
                            channel,
                        })
                });
            let options: Vec<FillTarget> = if role == HelperRole::Raw(RawMap::HairFlow) {
                let offered = reads_packed_hair(ctx, &set.key) && offers(AlphaTarget::N);
                offered
                    .then_some(FillTarget::NormalFlow)
                    .into_iter()
                    .collect()
            } else {
                AlphaTarget::ALL
                    .into_iter()
                    .filter(|&a| offers(a))
                    .map(FillTarget::Alpha)
                    .chain(packed)
                    .collect()
            };
            let used_by: Vec<String> = sharing
                .iter()
                .filter(|s| !went_in(&index.in_set(&s.key).collect::<Vec<_>>(), f).is_empty())
                .map(|s| s.key.clone())
                .collect();
            let mut outputs: Vec<PathBuf> = vec![];
            for (_, o) in went.iter().chain(&went_in(&shared_jobs, f)) {
                if !outputs.contains(o) {
                    outputs.push(o.clone());
                }
            }
            let not_used = if !outputs.is_empty() {
                None
            } else if sel.fills.as_ref().is_some_and(|v| v.is_empty()) {
                Some("no targets chosen".to_string())
            } else {
                // Its own job's reason, else the alpha planner's.
                own.into_iter()
                    .flat_map(|j| &j.warnings)
                    .find(|w| NOT_USED.contains(&w.code))
                    .map(|w| w.message.clone())
                    .or_else(|| fills.not_used.get(&f.path).cloned())
            };
            out.push(HelperReport {
                role,
                role_hand_set: sel.role.is_some(),
                fills: went.into_iter().map(|(t, _)| t).collect(),
                fills_hand_set: sel.fills.is_some(),
                options,
                // A helper that fills nothing says its first reason in `not_used`, so the list would repeat it.
                skipped_targets: if not_used.is_some() || fills.skipped_targets.is_empty() {
                    vec![]
                } else {
                    fills.skipped_targets.get(&key).cloned().unwrap_or_default()
                },
                set_key: key.0,
                path: key.1,
                not_used,
                read: sel.read,
                invert: sel.invert,
                outputs,
                shared_with: sharing.iter().map(|s| s.key.clone()).collect(),
                used_by,
            });
        }
    }
    out
}
