//! Plan-time wiring of channel packing (spec §6.4, plan M2.5, DECISIONS Note M). `Engine::plan` calls
//! [`plan_packing`] once every file is resolved (pass 1: recipes, packing settings, conflicts, consumed and unused
//! raw jobs), then assembles, analyses and resolves each [`Candidate`] with [`finish_recipe`] (pass 2).
use super::assemble::{check_file_sizes, sizes, PackError, SizesFound};
use super::{
    file_name as name, recipes_for_sel, recipes_for_with, resolve_channels, set_recipes,
    ChannelSource, PackJob, PackSource, RawInput, RecipeKind, Slot,
};
use crate::analyse::{analyse, Analysis};
use crate::api::{BatchRequest, SkippedFile};
use crate::codes::{Code, Warning};
use crate::config::{
    GraySource, PackPrefer, PackRecipe, PackingSpec, Profile, RawMap, Subtype, Target,
};
use crate::discover::{InputFile, InputKind};
use crate::events::{RecipeReport, RecipeStatus};
use crate::group::{member_split, split_suffix_with, split_vocab, TextureSet, VocabRole};
use crate::image::{Rgba32F, SourceInfo};
use crate::manifest::slash;
use crate::overrides::FileScopes;
use crate::policy::{
    layered_profile_placeholder, resolve_pack, FileFacts, JobStatus, PackedName, ResolveCtx,
    ResolvedJob, SourceStamp, SubtypeDecision,
};
use crate::presets::Provenance;
use crate::unmade::{recipe_failed, FailedRecipe, CANCELLED};
use serde_json::json;
use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

const CHANNELS: [&str; 4] = ["R", "G", "B", "A"];

// `name` is `pack::file_name` (imported above), the file-name text used in every message of this module.

fn list(paths: &[PathBuf]) -> String {
    paths.iter().map(|p| name(p)).collect::<Vec<_>>().join(", ")
}

/// The raw-map role of an input file, from its name (spec §4.4).
pub fn raw_role(f: &InputFile) -> Option<RawMap> {
    if !f.kind.is_image() {
        return None;
    }
    let stem = f.rel.file_stem()?.to_string_lossy().into_owned();
    match split_vocab(&stem)?.1.role {
        VocabRole::PackingInput(r) => Some(r),
        _ => None,
    }
}

/// The packed output as an input file: the `path` of `first`, the first source as its set names it ([`placed`]), with
/// the output's name `<base>_<suffix>.<ext>` in `rel` and `game_path` (rule globs and `file:` scopes match it)
/// and the packed `output` next to the source's.
pub fn virtual_input(first: &InputFile, kind: RecipeKind) -> InputFile {
    virtual_input_as(first, kind.suffix())
}

/// [`virtual_input`] for an output whose suffix is `suffix` (a derived `_m`, Note CN).
pub(crate) fn virtual_input_as(first: &InputFile, suffix: &str) -> InputFile {
    let stem = virtual_stem_as(&first.rel, suffix);
    named_input(first, &stem)
}

fn named_input(first: &InputFile, stem: &str) -> InputFile {
    let ext = first
        .rel
        .extension()
        .map_or_else(|| "png".to_string(), |e| e.to_string_lossy().into_owned());
    let file = format!("{stem}.{ext}");
    let lower = file.to_lowercase();
    let game_path = match first.game_path.rsplit_once('/') {
        Some((dir, _)) => format!("{dir}/{lower}"),
        None => lower,
    };
    InputFile {
        path: first.path.clone(),
        rel: first.rel.with_file_name(&file),
        game_path,
        output: first.output.with_file_name(format!("{stem}.dds")),
        kind: InputKind::Virtual,
        real_rel: None,
    }
}

/// The packed output's stem, from its first source's name: `<base>_<suffix>` (`rock01_roughness` → `rock01_rmaos`,
/// and `rock01_rmaos` → `rock01_rmaos` for a source that already carries a §6.1 suffix, audit 08a-4). A shared or
/// joined helper's output takes its set's name instead; [`files_stem`] gives the stem its `[files]` key uses.
/// The base is `group::base_of`, which carries the alias `shortcut:`.
pub fn virtual_stem(first_source: &Path, kind: RecipeKind) -> String {
    virtual_stem_as(first_source, kind.suffix())
}

/// The path whose folder a packed job's `[files]` key is in: its name's (`ResolvedJob::named`), else its first source's.
pub fn name_path(job: &ResolvedJob) -> &Path {
    job.named.as_ref().map_or(&job.input, |n| &n.key)
}

/// Note HS2: the stem of a packed job's `[files]` key, as policy reads it (the key is this stem in the folder of
/// [`name_path`], wherever an output path puts the file): the job's name where it has one, else the stem of its own
/// output name (`game_path`), so a joined helper's output (`x_rmaos` from `x_mask`) keys under its set's name.
/// [`virtual_stem`] when the two agree but for letter case, so existing keys keep theirs.
pub fn files_stem(job: &ResolvedJob, kind: RecipeKind) -> String {
    if let Some(stem) = job.named.as_ref().and_then(|n| n.key.file_stem()) {
        return stem.to_string_lossy().into_owned();
    }
    stem_as_named(job, virtual_stem(&job.input, kind))
}

/// The stem of `job`'s virtual name (`game_path`), or `own` when the two agree but for letter case.
fn stem_as_named(job: &ResolvedJob, own: String) -> String {
    let named = Path::new(&job.game_path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    // Both sides folded alike: `game_path` may be folded for ASCII only (`discover::game_path`).
    if named.is_empty() || own.to_lowercase() == named.to_lowercase() {
        own
    } else {
        named
    }
}

/// The stem of `job`'s `[files]` key where that is not its input's name: a packed output's ([`files_stem`]), or a derived
/// `_m`'s (TA15, Note CN19). The key is this stem in the folder of [`name_path`]. Policy reads an `_m` of an aliased
/// albedo under the alias.
pub fn key_stem(job: &ResolvedJob) -> Option<String> {
    match &job.pack {
        Some(_) => matched_stem(job),
        None => matched_stem(job).map(|own| stem_as_named(job, own)),
    }
}

/// Note PT: [`key_stem`] for the `[files]` check of an output named after its source: a packed output, or a derived `_m`
/// under its input's name on disk.
pub(crate) fn matched_stem(job: &ResolvedJob) -> Option<String> {
    match (&job.pack, &job.derive) {
        (Some(pk), _) => Some(files_stem(job, pk.kind)),
        (None, Some(dj)) => (dj.kind.suffix())
            .filter(|s| *s == "m")
            .map(|s| virtual_stem_as(&job.input, s)),
        (None, None) => None,
    }
}

/// The folded `[files]` key of a packed output; `None` for any other job.
fn pack_key(job: &ResolvedJob) -> Option<String> {
    let stem = job.pack.as_ref().and_then(|_| matched_stem(job))?;
    Some(crate::group::fold(&name_path(job).with_file_name(stem)))
}

/// The file name of a packed output without its extension, lower-cased: also the last part of its `[files]` key.
fn key_name(job: &ResolvedJob) -> &str {
    let file = job.game_path.rsplit('/').next().unwrap_or_default();
    file.rsplit_once('.').map_or(file, |(stem, _)| stem)
}

/// Whether packed outputs of `req` may not have one `[files]` key even where no entry sets them both. Only the GUI makes set
/// edits, and it has one item per key: the second output would have none, and so no path of its own (a PBR set's file would
/// lie outside `textures/pbr`).
fn one_key_each(req: &BatchRequest) -> bool {
    !req.set_edits.is_empty()
}

/// The keys only one packed output may hold, of `job`: those of the entries its settings were read from and, with `own`,
/// the one of its name. None for any other job.
fn held_keys(job: &ResolvedJob, own: bool) -> impl Iterator<Item = Cow<'_, str>> {
    let own = own.then(|| pack_key(job)).flatten();
    let read = job.pack.iter().flat_map(|_| &job.entries);
    read.map(|k| Cow::Borrowed(k.as_str()))
        .chain(own.map(Cow::Owned))
}

/// By key, the set of the packed output of `jobs` that holds it.
pub(crate) fn pack_keys(req: &BatchRequest, jobs: &[ResolvedJob]) -> HashMap<String, String> {
    jobs.iter()
        .flat_map(|j| held_keys(j, one_key_each(req)).map(|k| (k.into_owned(), j.set_key.clone())))
        .collect()
}

/// Note PY7: each packed output of `jobs`, of those `writes` takes, that may not be written, with the output that keeps a
/// key both hold ([`held_keys`]). The output that is named after its own first source keeps it, else the first in plan
/// order.
pub(crate) fn key_clashes(
    req: &BatchRequest,
    jobs: &[ResolvedJob],
    writes: impl Fn(&ResolvedJob) -> bool,
) -> Vec<(usize, PathBuf)> {
    let packs = || (jobs.iter().enumerate()).filter(|(_, j)| j.pack.is_some() && writes(j));
    // A name's key is only built where two outputs have the name: this runs over every packed output of a full plan.
    let mut names: HashMap<&str, bool> = HashMap::new();
    if one_key_each(req) {
        for (_, j) in packs() {
            let seen = names.entry(key_name(j));
            seen.and_modify(|t| *t = true).or_default();
        }
    }
    let keys = |j| held_keys(j, names.get(key_name(j)).is_some_and(|t| *t));
    let mut twice: HashMap<Cow<str>, bool> = HashMap::new();
    for key in packs().flat_map(|(_, j)| keys(j)) {
        twice.entry(key).and_modify(|t| *t = true).or_default();
    }
    twice.retain(|_, t| *t);
    let mut order: Vec<(usize, Vec<Cow<str>>)> = packs()
        .map(|(i, j)| (i, keys(j).filter(|k| twice.contains_key(k)).collect()))
        .filter(|(_, keys): &(_, Vec<_>)| !keys.is_empty())
        .collect();
    let own_name = |j: &ResolvedJob| {
        let stem = j.pack.as_ref().map(|p| virtual_stem(&j.input, p.kind));
        stem.is_some_and(|s| Some(crate::group::fold(&j.input.with_file_name(s))) == pack_key(j))
    };
    order.sort_by_cached_key(|(i, _)| !own_name(&jobs[*i]));
    let mut held: HashMap<Cow<str>, usize> = HashMap::new();
    let mut out = vec![];
    for (i, keys) in order {
        // Two outputs on one path are a duplicate already.
        let other =
            (keys.iter().filter_map(|k| held.get(k))).find(|&&h| jobs[h].output != jobs[i].output);
        if let Some(&h) = other {
            out.push((i, jobs[h].output.clone()));
            continue;
        }
        for k in keys {
            held.entry(k).or_insert(i);
        }
    }
    out.sort();
    out
}

/// Whether [`refuse_key`] refused `job`: it keeps its type, its set and its first source, and writes nothing.
pub(crate) fn key_refused(job: &ResolvedJob) -> bool {
    matches!(&job.status, JobStatus::Error { codes } if codes.contains(&Code::InDuplicate))
}

/// The virtual file of a refused recipe's job (sources of different sizes, or [`refuse_key`]), which has no `pack`; `None` for any other job.
pub fn refused_name(job: &ResolvedJob) -> Option<PathBuf> {
    let refused = matches!(job.status, JobStatus::Error { .. })
        && job.pack.is_none()
        && job.derive.is_none()
        && matches!(job.provenance.get("subtype"), Some(Provenance::Recipe(_)));
    refused.then(|| match &job.named {
        Some(n) => n.key.clone(),
        None => (job.input).with_file_name(job.game_path.rsplit('/').next().unwrap_or_default()),
    })
}

pub(crate) fn virtual_stem_as(first_source: &Path, suffix: &str) -> String {
    format!("{}_{suffix}", source_base(first_source))
}

/// The base a source names a packed output after: its stem without a recognised suffix (`group::base_of`).
pub(crate) fn source_base(p: &Path) -> String {
    let stem = p
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    crate::group::base_of(&stem)
}

/// Note DY: a hand-role helper that `group::join_helpers` moved into set `x` (`x_mask`) names a packed output as the
/// set's own members do (`x_rmaos`, with its `[files]` key): each such member with `rel` renamed to the stem of a
/// member whose base is the set's. The whole stem, never the bare base: `virtual_stem_as` parses the name again, and
/// a base that itself ends in a term (`x_ao`) would be cut twice. Empty for every set without a joined helper, so
/// other names never change.
fn joined_helper_names(
    ctx: &ResolveCtx,
    set: &TextureSet,
    files: &[InputFile],
) -> Vec<(PathBuf, InputFile)> {
    let key_base = set
        .key
        .rsplit_once('/')
        .map_or(set.key.as_str(), |(_, b)| b);
    let own = |f: &InputFile| source_base(&f.rel).to_lowercase() == key_base;
    let Some(stem) = set
        .members
        .iter()
        .map(|&i| &files[i])
        .find(|f| own(f))
        .map(|f| f.rel.file_stem().unwrap_or_default().to_string_lossy())
    else {
        return vec![];
    };
    set.members
        .iter()
        .map(|&i| &files[i])
        .filter(|f| {
            f.kind.is_image()
                && !own(f)
                && crate::policy::helper_requested(ctx, f)
                    .role
                    .is_some_and(|r| r != crate::helper::HelperRole::NotHelper)
        })
        .map(|f| {
            let ext = f.rel.extension().unwrap_or_default().to_string_lossy();
            let mut g = f.clone();
            g.rel = f.rel.with_file_name(format!("{stem}.{ext}"));
            (f.path.clone(), g)
        })
        .collect()
}

/// Note HH2: the file as set `set` reads it. A recipe's output is built from its first source, so a shared helper
/// stands in under the set's folder, base and game folder, as `joined_helper_names` does for a hand-set helper in
/// the same folder. `path` has the set's folder too (Note PY7): no such file need exist. `None` in a set without a member.
fn shared_stand_in(set: &TextureSet, files: &[InputFile], f: &InputFile) -> Option<InputFile> {
    let key_base = set
        .key
        .rsplit_once('/')
        .map_or(set.key.as_str(), |(_, b)| b);
    let mut members = set.members.iter().map(|&i| &files[i]);
    let anchor = members
        .clone()
        .find(|m| source_base(&m.rel).to_lowercase() == key_base)
        .or_else(|| members.clone().find(|m| m.kind.is_image()))
        .or_else(|| members.next())?;
    let stem = anchor.rel.file_stem().unwrap_or_default().to_string_lossy();
    let ext = f.rel.extension().unwrap_or_default().to_string_lossy();
    let file = format!("{stem}.{ext}");
    let lower = file.to_lowercase();
    let mut g = f.clone();
    g.path = (anchor.path).with_file_name(f.path.file_name().unwrap_or_default());
    g.rel = anchor.rel.with_file_name(&file);
    g.output = anchor.output.with_file_name(format!("{stem}.dds"));
    g.game_path = match anchor.game_path.rsplit_once('/') {
        Some((dir, _)) => format!("{dir}/{lower}"),
        None => lower,
    };
    Some(g)
}

/// A raw input as its set reads it.
struct Member<'a> {
    file: Cow<'a, InputFile>,
    /// Note PY7: `file` has the set's name in place of its own, so a packed output it is the first source of has too
    /// (`ResolvedJob::named`). The paths can't tell: a shared file can lie in the folder of the set's diffuse.
    by_set: bool,
}

/// Whether the set edits changed `set`: only such a set can hold a file from elsewhere. `before` holds the sets without
/// them, sorted by key.
pub(crate) fn set_edited(set: &TextureSet, before: &[TextureSet]) -> bool {
    let was = before.binary_search_by(|b| b.key.cmp(&set.key));
    !set.shares.is_empty() || was.map_or(true, |b| before[b].members != set.members)
}

/// Note PY7: the diffuse of each set the set edits changed, by set key; `before` holds the sets without them, sorted by
/// key as `sets` is. A diffuse is a member with no suffix or `_d` that no table gives another role (`other`); of several,
/// the one with the set's own name, then one that has company under its name. Its `rel` ends in `<base>_d` whatever its own
/// spelling, so the base is read as the set reads it, aliases included. `files` must still have the outputs of the
/// automatic grouping.
pub(crate) fn own_diffuses(
    sets: &[TextureSet],
    before: &[TextureSet],
    files: &[InputFile],
    aliases: &BTreeMap<String, String>,
    other: impl Fn(usize) -> bool,
) -> BTreeMap<String, InputFile> {
    let folder = |f: &InputFile| f.output.parent().map(crate::group::fold);
    let mut out = BTreeMap::new();
    for set in sets.iter().filter(|s| set_edited(s, before)) {
        let split = |i: usize| {
            let stem = files[i].rel.file_stem().unwrap_or_default();
            crate::group::member_split(&stem.to_string_lossy(), set, aliases)
        };
        let name = |i: usize| (folder(&files[i]), split(i).base.to_lowercase());
        let names: Vec<_> = set.members.iter().map(|&i| name(i)).collect();
        let diffuse = (set.members.iter().zip(&names))
            .filter(|(&i, _)| matches!(split(i).suffix.as_deref(), None | Some("d")) && !other(i))
            .min_by_key(|(_, n)| {
                let own = set.key.rsplit_once('/') == n.0.as_deref().map(|d| (d, n.1.as_str()));
                (!own, names.iter().filter(|x| x == n).count() < 2)
            });
        if let Some((&i, _)) = diffuse {
            let mut f = files[i].clone();
            let ext = f.rel.extension().unwrap_or_default().to_string_lossy();
            f.rel = (f.rel).with_file_name(format!("{}_d.{ext}", split(i).base));
            out.insert(set.key.clone(), f);
        }
    }
    out
}

/// Note PY7: the first source `first` under the name of its set's diffuse, so that [`virtual_input`] names the output
/// after that. Unchanged where `first` has the diffuse's folders and base already, or the set has no entry in
/// `own_diffuses`. `shared`: `first` is a [`shared_stand_in`], which has the set's name either way. Two folders count: the one below the output root, which tells sets apart
/// (`group_sets_with`; two mods in one project have the same game folders, and an explicit path has replaced `output`),
/// and the real one, which the `[files]` key has where `[inputs]` reads a file elsewhere.
/// The extension stays the source's, which globs and `[files]` keys read.
fn placed<'a>(
    ctx: &ResolveCtx,
    set: &TextureSet,
    first: &'a InputFile,
    shared: bool,
) -> Member<'a> {
    let own = Member {
        file: Cow::Borrowed(first),
        by_set: shared,
    };
    let Some(d) = ctx.files.own_diffuses.get(&set.key) else {
        return own;
    };
    let folder = |p: &Path| p.parent().map(crate::group::fold);
    if folder(&first.rel) == folder(&d.rel)
        && folder(&first.path) == folder(&d.path)
        && source_base(&first.rel).to_lowercase() == source_base(&d.rel).to_lowercase()
    {
        return own;
    }
    let stem = d.rel.file_stem().unwrap_or_default().to_string_lossy();
    let ext = first.rel.extension().unwrap_or_default().to_string_lossy();
    let file = format!("{stem}.{ext}");
    let file = InputFile {
        path: d.path.with_file_name(&file),
        rel: d.rel.with_file_name(&file),
        game_path: match d.game_path.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/{}", file.to_lowercase()),
            None => file.to_lowercase(),
        },
        output: d.output.with_file_name(format!("{stem}.dds")),
        kind: InputKind::Image,
        real_rel: None,
    };
    Member {
        file: Cow::Owned(file),
        by_set: true,
    }
}

/// The virtual name in the folder policy reads, even when the recipe never reaches resolution.
fn virtual_key(vin: &InputFile) -> PathBuf {
    vin.path
        .with_file_name(vin.rel.file_name().unwrap_or_default())
}

/// Gives `job`, resolved from the virtual input `vin`, its real first source back; `vin`'s folders stay its names where
/// the set gave them (`by_set`, [`Member`]).
fn with_source(mut job: ResolvedJob, vin: &InputFile, by_set: bool, first: &Path) -> ResolvedJob {
    if by_set {
        job.named = Some(PackedName {
            key: virtual_key(vin),
            rel: vin.rel.clone(),
            refused: None,
        });
        job.input = first.to_path_buf();
    }
    job
}

/// A recipe that passed pass 1: assembled, analysed and resolved in pass 2.
pub struct Candidate {
    pub set_key: String,
    pub kind: RecipeKind,
    pub virtual_input: InputFile,
    /// [`Member::by_set`] of its first source.
    by_set: bool,
    /// Carries `gray`, the `channels.grayscale_source` every later step uses (Note M6).
    pub job: PackJob,
    /// Channels that took a neutral default (index, slot): one `PACK-DEFAULTED` each.
    pub defaulted: Vec<(usize, Slot)>,
    /// A `packing.recipe` notice: `PACK-RECIPE-CONFLICT` (the `_rfaos` and `_rmaos` keys disagree) or
    /// `PACK-RECIPE-UNBUILDABLE` (`rfaos` was asked for on a set that cannot build it).
    pub notes: Vec<(Code, String)>,
    /// `PACK-SOURCE-RESIZED` when a source is smaller than the largest (Note FM30), read from the headers.
    pub resized: Option<Warning>,
    /// Why a defaulted fuzz channel has no source although a fuzz map is shared in (Note TF):
    /// added to its `PACK-DEFAULTED` message and as its `data.why`.
    pub fuzz_why: Option<String>,
    green: Option<crate::config::GreenConvention>,
    /// [`ResolvedJob::entries`] of its job.
    entries: Vec<String>,
}

/// The folder on disk and the base of the name the file is read under (PY7).
pub(crate) fn project_base(rel: &str, file: &InputFile) -> String {
    let dir = &rel[..rel.rfind('/').map_or(0, |i| i + 1)];
    format!("{dir}{}", source_base(&file.rel))
}

/// Extensionless project keys for a CS recipe switch. The recipe is read at either suffix
/// of the probe base. Each output takes its own first source's name.
#[derive(Debug, Clone)]
pub struct RecipeNames {
    pub entry_base: String,
    pub rmaos: String,
    pub rfaos: String,
    /// The engine could build RMAOS with a fuzz input among the landed sources.
    pub fuzz_can_start_rmaos: bool,
}

#[derive(Default)]
struct RecipeRead {
    entries: Vec<String>,
    names: Option<RecipeNames>,
}

pub struct PackPlan {
    pub(crate) recipe_names: BTreeMap<String, std::sync::Arc<RecipeNames>>,
    pub candidates: Vec<Candidate>,
    /// Recipe reports per set key, for `set_resolved`.
    pub reports: BTreeMap<String, Vec<RecipeReport>>,
    /// Generated AO maps skipped `GEN-REPLACED` because a pre-packed image's B holds AO (Note CO103); the caller
    /// drops them from their sets, as step 3b does its losers.
    pub gen_replaced: Vec<PathBuf>,
    /// Folded `[files]` keys per recipe lost to a failed or cancelled read, even when its list is empty (PT8).
    pub lost: Vec<Vec<String>>,
    /// Note PT: the recipes that failed, were cancelled or were refused, for `Plan::unmade` and never an event. Pass 2 adds
    /// its own.
    pub failed_recipes: Vec<FailedRecipe>,
    /// Note PY4: (set key, helper) → its hand-set packed targets that got no channel in that set, with the reason. The
    /// caller adds them to `FillPlan::skipped_targets`.
    pub skipped_targets: Vec<SkippedTargets>,
    /// The sets whose `_rfaos` reads `packing.recipe = rfaos` with no `[files]` entry saying so.
    pub rfaos_inherited: BTreeSet<String>,
    /// Per set with a raw input, the packed map a hand-set fill would build: `_rmaos` or `_rfaos`.
    pub cs_kinds: BTreeMap<String, RecipeKind>,
    /// (set key, fuzz map) where packing would refuse a hand-set `rfaos.g` of that map.
    pub refused_green: BTreeSet<(String, PathBuf)>,
}

/// TE1: these keys match verbatim. Stripping another extension would truncate a dotted base.
pub(crate) fn recipe_keys<'a>(
    files: &'a FileScopes,
    kind: RecipeKind,
    entries: &'a [String],
) -> impl Iterator<Item = &'a String> {
    entries.iter().filter(move |key| {
        let stem = key
            .rsplit_once('.')
            .filter(|(_, ext)| crate::discover::IMAGE_EXTS.contains(ext))
            .map_or(key.as_str(), |(stem, _)| stem);
        stem.rsplit_once('_')
            .is_some_and(|(_, suffix)| suffix == kind.suffix())
            && files.sets_recipe(key)
    })
}

/// PT8: a source still counts when its set has no skip in this export. Only a recipe that would
/// run with readable sources can also account for a virtual output and its recipe choice.
fn lost_keys<'a>(
    files: &FileScopes,
    sources: impl Iterator<Item = &'a PathBuf>,
    output: Option<(&InputFile, RecipeKind, &[String])>,
) -> Vec<String> {
    if files.overrides.is_empty() && files.allow.is_empty() {
        return vec![];
    }
    let mut keys: Vec<_> = sources
        .flat_map(|p| files.source_keys(p))
        .map(String::from)
        .collect();
    if let Some((vin, kind, entries)) = output {
        if let Some(forms) = files.forms_of(vin) {
            let forms = forms.into_owned();
            keys.push(forms.full);
            keys.extend(forms.stem);
        }
        keys.extend(recipe_keys(files, kind, entries).cloned());
    }
    keys
}

impl Candidate {
    pub(crate) fn lost_keys(&self, files: &FileScopes) -> Vec<String> {
        lost_keys(
            files,
            self.job.sources.iter().map(|s| &s.path),
            Some((&self.virtual_input, self.kind, &self.entries)),
        )
    }
}

/// One entry of [`PackPlan::skipped_targets`].
type SkippedTargets = ((String, PathBuf), Vec<(crate::helper::FillTarget, String)>);

/// Marks the report of the set's recipe for `output` `Failed` with `reason`: pass 2 could not plan it (a load or assembly
/// failure, a panic, or a cancel before its sources were loaded; DECISIONS Note M11), or [`refuse_key`] refused it, so `set_resolved` must not say it runs.
pub fn fail_report(
    reports: &mut BTreeMap<String, Vec<RecipeReport>>,
    set_key: &str,
    output: &Path,
    reason: String,
) {
    let output = slash(output);
    if let Some(r) = reports
        .get_mut(set_key)
        .and_then(|v| v.iter_mut().find(|r| r.output == output))
    {
        r.status = RecipeStatus::Failed;
        r.reason = Some(reason);
    }
}

/// Note PY7: `job`, a packed output that holds a key the output `other` keeps ([`held_keys`]), fails like a recipe that
/// can't be built (`recipe_error_job`, Note HS6): both would take one entry's settings.
pub(crate) fn refuse_key(
    job: &mut ResolvedJob,
    other: &Path,
    reports: &mut BTreeMap<String, Vec<RecipeReport>>,
) -> Option<FailedRecipe> {
    let pack = job.pack.take()?;
    let reason = format!(
        "two packed files read one [files] key ({} and {}); give one of the two another name with Rename inputs ([inputs]), or move a file",
        slash(&job.output),
        slash(other)
    );
    fail_report(reports, &job.set_key, &job.output, reason.clone());
    let sources: Vec<PathBuf> = pack.sources.into_iter().map(|s| s.path).collect();
    let data: Vec<_> = (sources.iter())
        .map(|p| json!({ "path": slash(p) }))
        .collect();
    job.warnings =
        vec![Warning::new(Code::InDuplicate, reason).with_data(json!({ "sources": data }))];
    job.status = JobStatus::Error {
        codes: vec![Code::InDuplicate],
    };
    Some(FailedRecipe {
        set_key: job.set_key.clone(),
        kind: pack.kind,
        sources,
        unnamed: None,
    })
}

/// Backlog T17, Note FQ1: a recipe that failed, was cancelled or was refused has no job, so only the file that carries
/// its refusal would end. Ends as not converted, once each, every source of `recipes` and every face of a refused cube
/// (`faces`, each with its set) that `ended`, the files this run ends already, does not hold.
pub fn end_lost_sources<'a>(
    recipes: &'a [FailedRecipe],
    faces: &'a [(String, PathBuf)],
    files: &'a [InputFile],
    mut ended: BTreeSet<&'a Path>,
) -> Vec<SkippedFile> {
    // Once for them all: a link at the export folder refuses every packed file of a project.
    let outputs: HashMap<&Path, &PathBuf> = (files.iter())
        .map(|f| (f.path.as_path(), &f.output))
        .collect();
    let sources = recipes
        .iter()
        .flat_map(|r| (r.sources.iter()).map(move |p| (&r.set_key, p, Some(r.kind))));
    let faces = faces.iter().map(|(set, p)| (set, p, None));
    sources
        .chain(faces)
        .filter_map(|(set, path, kind)| {
            let output = *outputs.get(path.as_path())?;
            ended.insert(path).then(|| SkippedFile {
                path: path.clone(),
                output: output.clone(),
                set: Some(set.clone()),
                code: Some(Code::DeriveNotConverted),
                reason: match kind {
                    Some(kind) => recipe_failed(path, kind),
                    None => format!("{} is not converted: its cube was not written", name(path)),
                },
            })
        })
        .collect()
}
/// The analysis pass 1 resolves a packed profile with: the packed image does not exist yet (DECISIONS Note M6).
/// Pass 1 ignores rules that match on `alpha`, `source_alpha` or `min_bit_depth` (`layered_profile_placeholder`), so its
/// alpha and depth never decide anything.
fn placeholder() -> (Analysis, SourceInfo) {
    let info = SourceInfo {
        bit_depth: 8,
        channels: 4,
        has_alpha: true,
        is_float: false,
        stored_half: false,
        reread: false,
    };
    (analyse(&Rgba32F::new(4, 4, [0.5; 4]), &info), info)
}

// Recipe decisions can remove jobs. Keep the last replacement per path until the first
// surviving packing input, preserving the data from its original warning.
#[derive(Default)]
struct Retags(HashMap<PathBuf, Warning>);

impl Retags {
    fn unused(&mut self, path: PathBuf, reason: &str) {
        let message = format!("{}: {reason}; not converted", name(&path));
        self.0
            .insert(path, Warning::new(Code::PackUnusedInput, message));
    }

    fn apply(&mut self, job: &mut ResolvedJob) {
        if self.0.is_empty() || !matches!(job.status, JobStatus::PackingInput { .. }) {
            return;
        }
        visit!(RetagJobs, 1);
        if let Some(mut warning) = self.0.remove(&job.input) {
            if let Some(first) = job.warnings.first_mut() {
                warning.data = first.data.take();
            }
            job.warnings.clear();
            job.warnings.push(warning);
        }
    }
}

/// A planned non-raw member that already provides `kind`'s output (spec §6.4 "Pre-packed conflict", DECISIONS
/// Note M9). A DDS counts once it is planned (re-encoded, S6; Note BV1); a skipped DDS has no job.
fn prepacked_member<'a>(
    ctx: &ResolveCtx,
    set: &TextureSet,
    files: &'a [InputFile],
    kind: RecipeKind,
    present: impl Fn(&PathBuf) -> bool,
) -> Option<&'a InputFile> {
    set.members.iter().map(|&i| &files[i]).find(|f| {
        let stem = f
            .rel
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        raw_role(f).is_none()
            && split_suffix_with(&stem, ctx.registry.alias_table())
                .suffix
                .as_deref()
                == Some(kind.suffix())
            && present(&f.path)
    })
}

/// Note HC1: a specular beside a pre-packed `_rmaos`/`_rfaos` image whose alpha is flat (cs): the image joins `raw` as
/// `RawMap::Rmaos` and `recipes_for_with` takes A from the specular, the other channels as CO104. A generated AO that
/// `prepacked_b` kept fills B too. Any other loose source, or an alpha with content, keeps today's M9 result.
// shortcut: a pre-packed DDS is never joined (images only, as CO103), upgrade if users ask for a specular beside one.
fn prepacked_a<'a>(
    ctx: &ResolveCtx,
    set: &TextureSet,
    files: &'a [InputFile],
    flat_a: &BTreeSet<PathBuf>,
    raw: &mut Vec<RawInput>,
    members: &mut BTreeMap<PathBuf, Member<'a>>,
) {
    let stem = |p: &Path| {
        p.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    let loose_ok = |r: &RawInput| match r.role {
        RawMap::Specular => true,
        RawMap::Ao => crate::group::is_generated(&stem(&r.path)),
        RawMap::Roughness | RawMap::Glossiness | RawMap::Metallic | RawMap::Fuzz | RawMap::Orm => {
            false
        }
        _ => true,
    };
    if !raw.iter().any(|r| r.role == RawMap::Specular)
        || raw.iter().any(|r| r.role == RawMap::Rmaos)
        || !raw.iter().all(loose_ok)
    {
        return;
    }
    let Some(img) = prepacked_image(ctx, set, files) else {
        return;
    };
    if flat_a.contains(&img.path) && !prepacked_aliased(ctx, img) {
        raw.push(RawInput {
            path: img.path.clone(),
            role: RawMap::Rmaos,
        });
        members.insert(img.path.clone(), placed(ctx, set, img, false));
    }
}

/// The set's pre-packed `_rmaos`/`_rfaos` image, by name.
fn prepacked_image<'a>(
    ctx: &ResolveCtx,
    set: &TextureSet,
    files: &'a [InputFile],
) -> Option<&'a InputFile> {
    set.members.iter().map(|&i| &files[i]).find(|f| {
        f.kind.is_image()
            && raw_role(f).is_none()
            && matches!(
                split_suffix_with(
                    &f.rel.file_stem().unwrap_or_default().to_string_lossy(),
                    ctx.registry.alias_table()
                )
                .suffix
                .as_deref(),
                Some("rmaos" | "rfaos")
            )
    })
}

/// CO107: the recipe kind and `virtual_stem` read the built-in suffix only, so an aliased image is never joined.
// shortcut: an aliased `_rmaos`/`_rfaos` image always keeps its own job; pass the alias table to the recipe and
// `virtual_stem` if users ask for AO on aliased pre-packed images.
fn prepacked_aliased(ctx: &ResolveCtx, img: &InputFile) -> bool {
    let stem = img.rel.file_stem().unwrap_or_default().to_string_lossy();
    crate::group::split_suffix(&stem).1.as_deref()
        != split_suffix_with(&stem, ctx.registry.alias_table())
            .suffix
            .as_deref()
}

/// Note CO103: a generated AO beside a pre-packed `_rmaos`/`_rfaos` image of the set (cs). When the image's B holds
/// AO (or was not analysed), the generated AO is skipped `GEN-REPLACED` and leaves `raw`. When it is empty and the
/// AO is the set's only `_rmaos`/`_rfaos` source, the image joins `raw` as `RawMap::Rmaos` and `recipes_for_with`
/// builds R, G and A from it, B from the AO. With other loose sources the M9 conflict of today stands.
#[allow(
    clippy::too_many_arguments,
    reason = "plan_packing's per-set loop state: the context, set, files and flat_b it reads, and the raw, members, jobs, skipped and out collections it changes in place, each owned separately there"
)]
fn prepacked_b<'a>(
    ctx: &ResolveCtx,
    set: &TextureSet,
    files: &'a [InputFile],
    flat_b: &BTreeSet<PathBuf>,
    raw: &mut Vec<RawInput>,
    members: &mut BTreeMap<PathBuf, Member<'a>>,
    jobs: &mut Vec<ResolvedJob>,
    skipped: &mut Vec<SkippedFile>,
    out: &mut PackPlan,
) {
    let stem = |p: &Path| {
        p.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    let Some(ai) = raw
        .iter()
        .position(|r| r.role == RawMap::Ao && crate::group::is_generated(&stem(&r.path)))
    else {
        return;
    };
    let Some(img) = prepacked_image(ctx, set, files) else {
        return;
    };
    let aliased = prepacked_aliased(ctx, img);
    if aliased || !flat_b.contains(&img.path) {
        let ao = raw.remove(ai).path;
        let f = members.remove(&ao).expect("a raw member");
        jobs.retain(|j| j.input != ao);
        skipped.push(SkippedFile {
            path: ao.clone(),
            output: f.file.output.clone(),
            set: Some(set.key.clone()),
            code: Some(Code::GenReplaced),
            reason: format!(
                "generated {} replaced by {}{}",
                name(&ao),
                name(&img.path),
                if aliased { "" } else { " (B)" }
            ),
        });
        out.gen_replaced.push(ao);
        return;
    }
    let ao = &raw[ai].path;
    let lone = !raw.iter().any(|r| {
        &r.path != ao
            && matches!(
                r.role,
                RawMap::Roughness
                    | RawMap::Glossiness
                    | RawMap::Metallic
                    | RawMap::Specular
                    | RawMap::Fuzz
                    | RawMap::Orm
                    | RawMap::Ao
            )
    });
    if lone {
        raw.push(RawInput {
            path: img.path.clone(),
            role: RawMap::Rmaos,
        });
        members.insert(img.path.clone(), placed(ctx, set, img, false));
    }
}

/// PACK-SIZE-MISMATCH for `output`, whose sources have different aspect ratios (spec §6.4 "Dimensions"; derive TA22;
/// Note FM30).
pub(crate) fn size_mismatch_warning(output: &Path, found: &[(PathBuf, u32, u32)]) -> Warning {
    let data: Vec<_> = found
        .iter()
        .map(|(p, w, h)| json!({ "path": slash(p), "width": w, "height": h }))
        .collect();
    Warning::new(
        Code::PackSizeMismatch,
        format!(
            "sources of {} have different aspect ratios: {}",
            name(output),
            sizes(found)
        ),
    )
    .with_data(json!({ "sources": data }))
}

/// PACK-SOURCE-RESIZED for `output`: each source of `found` smaller than `to` is enlarged to it (Note FM30). `None`
/// when every source already has that size.
pub(crate) fn resized_warning(
    output: &Path,
    found: &[(PathBuf, u32, u32)],
    to: (u32, u32),
) -> Option<Warning> {
    let small: Vec<_> = found.iter().filter(|f| (f.1, f.2) != to).cloned().collect();
    if small.is_empty() {
        return None;
    }
    let data: Vec<_> = small
        .iter()
        .map(|(p, w, h)| json!({ "path": slash(p), "width": w, "height": h }))
        .collect();
    Some(
        Warning::new(
            Code::PackSourceResized,
            format!(
                "{}: {} resized to {}x{}",
                name(output),
                sizes(&small),
                to.0,
                to.1
            ),
        )
        .with_data(json!({
            "output": slash(output),
            "width": to.0,
            "height": to.1,
            "sources": data,
        })),
    )
}

/// A recipe (packed or derived) that cannot be built: an error job carrying `w`, so `run` fails it. Its sub-type
/// and category come from the recipe (`recipe:<id>`), as for a recipe job that runs; the caller adds
/// `provenance["target"]`, as for every job.
pub(crate) fn recipe_error_job(
    ctx: &ResolveCtx,
    vin: &InputFile,
    set_key: &str,
    subtype: crate::config::Subtype,
    recipe_id: &str,
    w: Warning,
) -> ResolvedJob {
    let recipe = Provenance::Recipe(recipe_id.into());
    let code = w.code;
    ResolvedJob {
        provenance: BTreeMap::from([
            ("subtype".to_string(), recipe.clone()),
            ("category".to_string(), recipe),
        ]),
        warnings: vec![w],
        ..ResolvedJob::from_input(
            vin,
            set_key,
            ctx.placeholder(subtype),
            JobStatus::Error { codes: vec![code] },
        )
    }
}

/// The packed output's pass 1 profile (DECISIONS Note M6): its `packing.*` and `channels.grayscale_source`.
fn pass1_profile(
    ctx: &ResolveCtx,
    set: &TextureSet,
    vin: &InputFile,
    kind: RecipeKind,
    pa: &Analysis,
    pinfo: &SourceInfo,
) -> Profile {
    let facts = FileFacts {
        input: vin,
        suffix: Some(kind.suffix()),
        alias: None,
        set,
        analysis: pa,
        info: pinfo,
    };
    layered_profile_placeholder(ctx, &facts, kind.subtype())
        .map(|(p, _)| p)
        .unwrap_or_else(|_| ctx.placeholder(kind.subtype()))
}

fn first_source(recipe: &super::Recipe) -> &Path {
    recipe
        .channels
        .iter()
        .find_map(|c| match c {
            super::ChannelNeed::Source { path, .. } => Some(path.as_path()),
            _ => None,
        })
        .expect("a recipe always has a source")
}

/// The set's `packing.recipe` (cs only; DECISIONS Note R-fills-1) and a notice for the packed job when the
/// setting could not be followed as written. The packed output's `[files]` key carries its suffix, which is what
/// the recipe decides, so both candidate keys (`<base>_rfaos`, `<base>_rmaos`) are read: an explicit non-auto
/// value on either wins; if they disagree the `_rfaos` key wins and the notice names both. A project, preset or
/// `--set` value applies to both keys alike. `rfaos` on a set with only a metallic map cannot build `_rfaos`
/// (no metallic channel) and falls back to Auto with a notice.
fn chosen_recipe(
    ctx: &ResolveCtx,
    set: &TextureSet,
    member: &dyn Fn(&Path) -> InputFile,
    raw: &[RawInput],
    sel: &BTreeMap<PathBuf, crate::helper::HelperSel>,
    read: Option<&mut RecipeRead>,
) -> (PackRecipe, Option<(Code, String)>) {
    // CO109: a pre-packed image keeps its own layout (`_rmaos` or `_rfaos`), whatever `packing.recipe` says.
    if ctx.target != Target::Cs || raw.iter().any(|r| r.role == RawMap::Rmaos) {
        return (PackRecipe::Auto, None);
    }
    // Note DY: a hand-set fill may build the `_rfaos`/`_rmaos` only under its own recipe (a lone `_specular` filling
    // `rfaos.a`), so those are probed after `auto`. Without hand-set fills they add nothing: their triggers are a
    // subset of `auto`'s. Note PY2: they go by each target's name as written, because their first source says under which
    // key the recipe is read.
    let probe = |pick, as_written| {
        set_recipes(ctx.target, raw, pick, false, sel, as_written)
            .recipes
            .into_iter()
            .find(|r| matches!(r.kind, RecipeKind::Rfaos | RecipeKind::Rmaos))
    };
    let Some(base) = [PackRecipe::Auto, PackRecipe::Rfaos, PackRecipe::Rmaos]
        .into_iter()
        .find_map(|p| probe(p, true))
    else {
        return (PackRecipe::Auto, None);
    };
    let path = first_source(&base);
    let first = member(path);
    let names = |root: &Path| {
        let name =
            |f: &InputFile| crate::overrides::project_rel(root, f).map(|rel| project_base(&rel, f));
        let entry_base = name(&first)?;
        // Hand fills translate between recipes for outputs. The lookup above uses their written targets (PY2).
        let fuzz = raw.iter().any(|r| r.role == RawMap::Fuzz);
        let output = |pick, kind: RecipeKind| {
            let recipe = (raw.len() > 1 || (pick == PackRecipe::Rmaos && fuzz))
                .then(|| probe(pick, false))
                .flatten();
            let other = recipe
                .as_ref()
                .filter(|r| r.kind == kind)
                .map(first_source)
                .filter(|&p| p != path)
                .and_then(|p| name(&member(p)));
            let key = format!(
                "{}_{}",
                other.as_deref().unwrap_or(&entry_base),
                kind.suffix()
            );
            (key, recipe.is_some_and(|r| r.kind == kind))
        };
        let (rmaos, can_rmaos) = output(PackRecipe::Rmaos, RecipeKind::Rmaos);
        Some(RecipeNames {
            rmaos,
            fuzz_can_start_rmaos: fuzz && can_rmaos,
            rfaos: output(PackRecipe::Rfaos, RecipeKind::Rfaos).0,
            entry_base,
        })
    };
    let entries = read.map(|read| {
        read.names = ctx.files.root.as_deref().and_then(names);
        &mut read.entries
    });
    let (on_rfaos, on_rmaos) = written_recipes(ctx, set, &first, entries);
    // Note DV1: a set whose chosen shader is Advanced Skin packs `_rfaos` unless a recipe is written; the user wrote
    // none, so a set that cannot build it keeps `auto` without a notice. Final review M2: a hand-set fill of it, under
    // either name (Note PY1), also builds it; the plain test runs first so a hand fill never takes an `_rfaos` away
    // (DV1 unchanged).
    if chosen_skin(ctx, set) && on_rfaos == PackRecipe::Auto && on_rmaos == PackRecipe::Auto {
        let rfaos = |s: &BTreeMap<PathBuf, crate::helper::HelperSel>| {
            recipes_for_sel(ctx.target, raw, PackRecipe::Rfaos, false, s)
                .0
                .iter()
                .any(|r| r.kind == RecipeKind::Rfaos)
        };
        let built = rfaos(&BTreeMap::new()) || rfaos(sel);
        let pick = if built {
            PackRecipe::Rfaos
        } else {
            PackRecipe::Auto
        };
        return (pick, None);
    }
    let mut note = None;
    let pick = if on_rfaos != PackRecipe::Auto {
        if on_rmaos != PackRecipe::Auto && on_rmaos != on_rfaos {
            // As the entries are looked up: in the real folder, not the one `[inputs]` reads the file in.
            let key = |kind| {
                let vin = virtual_input(&first, kind);
                let root = ctx.files.root.as_deref();
                let rel = root.and_then(|r| crate::overrides::project_rel(r, &vin));
                slash(&rel.map_or(vin.rel, PathBuf::from).with_extension(""))
            };
            let (rfaos_key, rmaos_key) = (key(RecipeKind::Rfaos), key(RecipeKind::Rmaos));
            note = Some((Code::PackRecipeConflict, format!(
                "packing.recipe disagrees: {rfaos_key} says {}, {rmaos_key} says {}; the _rfaos entry wins",
                on_rfaos.id(),
                on_rmaos.id()
            )));
        }
        on_rfaos
    } else {
        on_rmaos
    };
    if pick == PackRecipe::Rfaos
        && !recipes_for_sel(ctx.target, raw, pick, false, sel)
            .0
            .iter()
            .any(|r| r.kind == RecipeKind::Rfaos)
    {
        // Trace-debug #34 (Note BQ): when `auto` builds the `_rfaos` anyway (a fuzz source), nothing was refused.
        if base.kind == RecipeKind::Rfaos {
            return (PackRecipe::Auto, None);
        }
        return (
            PackRecipe::Auto,
            Some((Code::PackRecipeUnbuildable, format!(
                "packing.recipe = rfaos needs a roughness, glossiness or AO source; built _{} instead",
                base.kind.suffix()
            ))),
        );
    }
    (pick, note)
}

/// The set's written `packing.recipe` at its two packed keys, `(on <base>_rfaos, on <base>_rmaos)`, read from the
/// pass 1 profile of the packed output named after `first`, a raw member of the set (`chosen_recipe`). The packing passes
/// `entries` and gets the keys of the `[files]` entries that hold them; the skin question, asked for every file, doesn't.
pub(crate) fn written_recipes(
    ctx: &ResolveCtx,
    set: &TextureSet,
    first: &InputFile,
    mut entries: Option<&mut Vec<String>>,
) -> (PackRecipe, PackRecipe) {
    let (pa, pinfo) = placeholder();
    let mut read = |kind| {
        let vin = virtual_input(first, kind);
        if let Some(entries) = entries.as_deref_mut() {
            entries.extend(ctx.files.keys_read(&vin, true));
        }
        pass1_profile(ctx, set, &vin, kind, &pa, &pinfo)
            .packing
            .recipe
    };
    (read(RecipeKind::Rfaos), read(RecipeKind::Rmaos))
}

/// Note DV1: the set's explicit shader (`ShaderOrigin::Set`) is Advanced Skin, so its diffuse reads `skin_albedo`
/// and it packs `_rfaos`; Note DW1: not while its diffuse member is pinned in the GUI.
pub fn chosen_skin(ctx: &ResolveCtx, set: &TextureSet) -> bool {
    ctx.shaders.get(&set.key).is_some_and(|p| {
        p.shader == crate::shader::Shader::AdvancedSkin
            && p.provenance == crate::shader::ShaderOrigin::Set
    }) && !set
        .members
        .iter()
        .any(|i| ctx.files.skin_pinned.contains(i))
}

/// Fuzz-9: the set's explicit shader (`ShaderOrigin::Set`) is in the PBR family (`Pbr`, `PbrGrass`, `PbrLandscape`).
pub fn chosen_pbr(ctx: &ResolveCtx, set: &TextureSet) -> bool {
    ctx.shaders.get(&set.key).is_some_and(|p| {
        p.provenance == crate::shader::ShaderOrigin::Set && p.shader.is_pbr_family()
    })
}

/// Whether the set is Advanced skin (DECISIONS Note R-skin-1): shared skin (Note HG2); a fuzz map with other skin
/// evidence (Fuzz-5: a written `rfaos` on either packed key, or a member typed a skin sub-type); a hand-set
/// `helper.role = "fuzz"` (Fuzz-22); an `_rfaos` member; or a raw-map recipe other than a fuzz map's that resolves to
/// `_rfaos` (Note DV1's chosen Advanced Skin). A fuzz map alone is no evidence (Fuzz-1). Called at suggestion time,
/// before Pass 1, from the raw roles the set's suffixes name; `this` is any member of the set (it supplies the folder
/// and base the packed output's `[files]` key is read from).
///
/// `set.suffixes` also holds the suffixes `auto` predicts from the raw roles (DECISIONS Note M7). Without a fuzz map
/// `auto` never builds `_rfaos` (Fuzz-1), and `api::predict_suffixes` predicts an `rfaos` from a fuzz map only when the
/// set already reads it as the skin mask (this answer, on the set before prediction), so an `rfaos` in the suffixes is
/// either a real `_rfaos` member or the prediction of a set that is already skin.
pub fn set_is_advanced_skin(ctx: &ResolveCtx, set: &TextureSet, this: &InputFile) -> bool {
    if ctx.target != Target::Cs || ctx.files.group(&set.key).is_some() {
        return false;
    }
    if set.shared_skin {
        return true;
    }
    // The packed output's key is built from a raw map's name under its set's, so give it one: `this` may be `x_sk`,
    // `x_wet` or `x`. Built only where a recipe is read (this runs per file from `suggest`).
    let renamed = || {
        let stem = this
            .rel
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let base = member_split(&stem, set, ctx.registry.alias_table()).base;
        let ext = this
            .rel
            .extension()
            .map_or_else(|| "png".to_string(), |e| e.to_string_lossy().into_owned());
        let mut this = this.clone();
        this.rel = this.rel.with_file_name(format!("{base}_ao.{ext}"));
        placed(ctx, set, &this, false).file.into_owned()
    };
    // Fuzz-5: the evidence that keeps a fuzz map the skin mask. Only in a set with a fuzz map, so no other set's
    // reading changes (a metallic-only set with a written `rfaos` stays `_rmaos`, DQ2).
    if has_fuzz_map(set) {
        let (on_rfaos, on_rmaos) = written_recipes(ctx, set, &renamed(), None);
        if on_rfaos == PackRecipe::Rfaos || on_rmaos == PackRecipe::Rfaos {
            return true;
        }
        if set.members.iter().any(|i| ctx.files.skin_typed.contains(i)) {
            return true;
        }
    }
    // Fuzz-22: a hand-set fuzz role is skin evidence; its file need not carry the `_fuzz` suffix (Note DY).
    if set
        .members
        .iter()
        .chain(&set.shares)
        .any(|i| ctx.files.hand_fuzz.contains(i))
    {
        return true;
    }
    // A real `_rfaos` member, with or without a fuzz map (JQ48); see the doc comment for a predicted one.
    // shortcut: an in-place skin project's own earlier `<base>_rfaos.dds` (a kept DDS) counts here too, so such a set
    // stays Advanced Skin until the file is deleted; upgrade when the planner can tell an output the manifest records
    // as Tessalith's from a hand-made file (follow-up F14), and leave that one out.
    if set.suffixes.contains("rfaos") {
        return true;
    }
    // Fuzz-1: a fuzz map takes no part in the recipe test: `auto` with a fuzz map alone builds `_rmaos`.
    let roles: BTreeSet<RawMap> = RawMap::INPUTS
        .into_iter()
        .filter(|&r| r != RawMap::Fuzz && set.suffixes.contains(r.id()))
        .collect();
    let raw: Vec<RawInput> = roles
        .iter()
        .map(|&role| RawInput {
            path: PathBuf::from(format!("{}.{}", set.key, role.id())),
            role,
        })
        .collect();
    if raw.is_empty() {
        return false;
    }
    let this = renamed();
    let (choice, _) = chosen_recipe(ctx, set, &|_| this.clone(), &raw, &BTreeMap::new(), None);
    recipes_for_with(ctx.target, &raw, choice, false)
        .0
        .iter()
        .any(|r| r.kind == RecipeKind::Rfaos)
}

/// What a set's fuzz map (`_fuzz`/`_sheen`) is (Fuzz-1, Fuzz-2, Fuzz-5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FuzzReading {
    /// The Advanced Skin mask: a packing input of the `_rfaos` G channel.
    Skin,
    /// The PBR fuzz texture (`pbr_fuzz`), written `<base>_f.dds`.
    Pbr,
    /// Nothing reads it under this shader.
    Unused(crate::shader::SetShader),
}

/// How the set reads its fuzz map `this` (Fuzz-2, Fuzz-3): not on cs it is never read. An explicit pick decides
/// first: the PBR family reads it as the PBR fuzz texture, Advanced Skin ([`chosen_skin`]) as the skin mask, any other
/// shader not at all. Then skin evidence ([`set_is_advanced_skin`]) makes it the skin mask, ahead of an automatic
/// pick; an automatic pick reads it as the explicit one would. With no pick (pass 1) it is the PBR fuzz texture.
/// An explicit Advanced Skin whose diffuse is pinned (Note DW1) has no arm of its own: it reads as if unpicked.
pub fn fuzz_reading(ctx: &ResolveCtx, set: &TextureSet, this: &InputFile) -> FuzzReading {
    use crate::shader::{Shader, ShaderOrigin};
    if ctx.target != Target::Cs {
        return FuzzReading::Unused(Shader::Default.into());
    }
    if chosen_pbr(ctx, set) {
        return FuzzReading::Pbr;
    }
    if chosen_skin(ctx, set) {
        return FuzzReading::Skin;
    }
    let pick = ctx.shaders.get(&set.key);
    if let Some(p) = pick.filter(|p| p.provenance == ShaderOrigin::Set) {
        if p.shader != Shader::AdvancedSkin {
            return FuzzReading::Unused(p.shader.clone());
        }
    }
    if set_is_advanced_skin(ctx, set, this) {
        return FuzzReading::Skin;
    }
    match pick.filter(|p| p.provenance != ShaderOrigin::Set) {
        Some(p) if p.shader.is_pbr_family() => FuzzReading::Pbr,
        Some(p) if p.shader == Shader::AdvancedSkin => FuzzReading::Skin,
        Some(p) => FuzzReading::Unused(p.shader.clone()),
        None => FuzzReading::Pbr,
    }
}

/// Fuzz-4 (Note JQ53): the set's own `_f` members, excluding a fuzz map's earlier output.
pub(crate) fn pbr_f_members<'a>(
    ctx: &'a ResolveCtx,
    set: &'a TextureSet,
    files: &'a [InputFile],
) -> impl Iterator<Item = &'a InputFile> {
    let members: &[_] = if set.suffixes.contains("f") {
        &set.members
    } else {
        &[]
    };
    let aliases = ctx.registry.alias_table();
    members.iter().map(move |&i| &files[i]).filter(move |f| {
        split_suffix_with(
            &f.rel.file_stem().unwrap_or_default().to_string_lossy(),
            aliases,
        )
        .suffix
        .as_deref()
            == Some("f")
            && !crate::group::is_fuzz_own_f(set, files, f)
    })
}

/// Note DR: whether `f` is a `_f` that a set already Advanced skin packs into the `_rfaos` G channel (a `_f` whose
/// sub-type was requested is converted alone). `policy::resolve_file_with` applies the same test to a planned file.
pub fn is_skin_f(ctx: &ResolveCtx, set: &TextureSet, f: &InputFile) -> bool {
    skin_f_candidate(ctx, set, f) && !crate::policy::subtype_requested(ctx, f)
}

/// The part of the skin `_f` test that needs no provenance: an image with suffix `f` in an Advanced skin set that has
/// no `_fuzz`/`_sheen` raw map (that one fills G, Note DR7). Policy adds its provenance check to this.
pub fn skin_f_candidate(ctx: &ResolveCtx, set: &TextureSet, f: &InputFile) -> bool {
    let stem = f
        .rel
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    f.kind.is_image()
        && split_suffix_with(&stem, ctx.registry.alias_table())
            .suffix
            .as_deref()
            == Some("f")
        && !has_fuzz_map(set)
        && set_is_advanced_skin(ctx, set, f)
}

/// The set lists a fuzz map, its own or one shared in (Note HH1): the gate of `set_is_advanced_skin`'s Fuzz-5
/// evidence, and of the fast re-plan's `FUZZ_SUBTYPE` check (`skeleton.rs`), so the two never disagree.
pub(crate) fn has_fuzz_map(set: &TextureSet) -> bool {
    set.suffixes.contains(RawMap::Fuzz.id())
}

/// Only the final jobs tell whether the lender used this map and the borrower did not (TF1, TK1).
pub(crate) fn unused_fuzz_share(
    jobs: &crate::shader::JobIndex,
    set: &TextureSet,
    lender: &str,
    file: &InputFile,
    output_root: &Path,
    alone: bool,
) -> Option<Warning> {
    let packs = |j: &ResolvedJob| {
        j.pack
            .as_ref()
            .is_some_and(|pack| pack.sources.iter().any(|s| s.path == file.path))
    };
    // A typed raw map can fill the slot under another name even when map_members skips its suffix.
    if jobs.in_set(&set.key).any(|j| {
        j.profile.subtype == Subtype::PbrFuzz
            || packs(j)
            || j.fill
                .as_ref()
                .is_some_and(|fill| fill.source.path == file.path)
    }) {
        return None;
    }
    let packed = jobs.in_set(lender).any(packs);
    if !packed
        && !(alone
            && jobs.by_input(&file.path).any(|j| {
                j.set_key == lender
                    && j.profile.subtype == Subtype::PbrFuzz
                    && matches!(j.status, JobStatus::Ready)
            }))
    {
        return None;
    }
    let lender = crate::sets::set_id(output_root, lender);
    if alone {
        return Some(Warning::new(
            Code::PackUnusedInput,
            format!(
                "Sharing {} from {lender} alone does not make this set PBR. The default shader ignores it. Add a separate fuzz map to this set.",
                name(&file.path)
            ),
        ));
    }
    let base = name(Path::new(&set.key));
    Some(Warning::new(
        Code::PackUnusedInput,
        format!(
            "{lender} packs {}. This set gets no {base}_f.dds. Add a separate fuzz map to this set.",
            name(&file.path)
        ),
    ).with_data(json!({"missing_slot": "fuzz"})))
}

fn recipe_report(
    output: &Path,
    st: Subtype,
    channels: &[ChannelSource; 4],
    gray: GraySource,
) -> RecipeReport {
    RecipeReport {
        output: slash(output),
        subtype: st,
        channels: channels
            .iter()
            .map(|c| {
                c.provenance(gray)
                    .map(|p| p.to_string())
                    .unwrap_or_default()
            })
            .collect(),
        status: RecipeStatus::Run,
        reason: None,
    }
}

// Membership has settled every ending, including ready-made precedence.
// Bind each table once. Assembly and pass two see ordinary channel sources.
impl PackPlan {
    fn group_recipe(
        &mut self,
        ctx: &ResolveCtx,
        set: &TextureSet,
        files: &[InputFile],
        jobs: &mut Vec<ResolvedJob>,
        index: usize,
        packed_outputs: &BTreeMap<(String, String), PathBuf>,
    ) {
        use crate::type_file::Layout;
        let group = ctx.files.bindings(&set.key).expect("selected slots");
        let slot = &group.declared[index];
        let kind = slot.recipe.expect("a loose slot has a recipe");
        let def = slot.st.definition().expect("recipe type");
        let (first, tail) = slot
            .ingredients()
            .find_map(|f| Some((&files[*group.loose.get(f)?], f)))
            .expect("at least one ingredient");
        let stem = first.rel.file_stem().unwrap_or_default().to_string_lossy();
        let base = &stem[..stem.len() - tail.len()];
        let mut vin = named_input(first, &format!("{base}{}", slot.suffix));
        if !packed_outputs.is_empty() {
            if let Some(path) =
                packed_outputs.get(&(set.key.clone(), kind.suffix().to_ascii_lowercase()))
            {
                vin.output.clone_from(path);
            }
        }
        let mut channels = std::array::from_fn(|i| ChannelSource::Default {
            value: if i == 3 { 1.0 } else { 0.0 },
        });
        let mut sources = Vec::<PackSource>::new();
        let mut missing = vec![];
        let mut green = None;
        let mut notes = vec![];
        let mut conflict = false;
        let mut table = |label: &str, lanes: &[usize]| {
            let pos = lanes[0];
            if def.channels[pos].is_none() {
                return;
            }
            let from = def.from[pos].as_deref();
            if let Some(&i) = from.and_then(|f| group.loose.get(f)) {
                if lanes.len() > 1
                    && slot.st.dual_vector().is_none_or(|pair| {
                        let v = if pos == 0 { pair.first } else { pair.second };
                        v == crate::config::Renorm::RebuiltZ
                    })
                {
                    if let Some(g) = crate::policy::loose_green(ctx, &files[i]) {
                        conflict |= green.replace(g).is_some_and(|prev| prev != g);
                    }
                }
                let path = &files[i].path;
                if !sources.iter().any(|s| s.path == *path) {
                    sources.push(PackSource {
                        path: path.clone(),
                        stamp: SourceStamp::of(path),
                        role: RawMap::Ingredient,
                        read: None,
                    });
                }
                for (component, &dest) in lanes.iter().enumerate() {
                    channels[dest] = ChannelSource::Source {
                        path: path.clone(),
                        role: RawMap::Ingredient,
                        invert: false,
                        channel: (lanes.len() > 1).then_some(component as u8),
                    };
                }
            } else if let Some(code) = def.neutral[pos] {
                if let Some(ending) = from {
                    notes.push((
                        Code::PackDefaulted,
                        format!(
                            "{label} uses the neutral value {code}. No {base}{ending}.* was found."
                        ),
                    ));
                }
                channels[pos] = ChannelSource::Default {
                    value: f32::from(code) / 255.0,
                };
            } else {
                missing.push(match from {
                    Some(ending) => format!(
                        "{label} needs {base}{ending}.{}",
                        first.rel.extension().unwrap_or_default().to_string_lossy()
                    ),
                    None => format!("{label} needs a from ending in {}.toml", def.id),
                });
            }
        };
        match def.layout {
            Layout::Values => {
                for (n, label) in CHANNELS.iter().enumerate() {
                    table(label, &[n]);
                }
            }
            Layout::NormalRgb => {
                table("normal", &[0, 1, 2]);
                table("A", &[3]);
            }
            Layout::NormalAg => {
                table("R", &[0]);
                table("B", &[2]);
                table("normal", &[3, 1]);
            }
            Layout::TwoVectors => {
                table("rg", &[0, 1]);
                table("ba", &[2, 3]);
            }
        }
        let gray = GraySource::R;
        let paths: Vec<_> = sources.iter().map(|s| s.path.clone()).collect();
        let job = PackJob {
            kind,
            channels,
            gray,
            sources,
        };
        let mut report = recipe_report(&vin.output, slot.st, &job.channels, gray);
        let mut resized = None;
        let error = if conflict {
            Some(Warning::new(
                Code::CfgInvalid,
                format!(
                    "{} needs both normal images to use the same green convention.",
                    name(&vin.output)
                ),
            ))
        } else if missing.is_empty() {
            match check_file_sizes(&paths) {
                Ok((to, found)) => {
                    resized = resized_warning(&vin.output, &found, to);
                    None
                }
                Err(PackError::SizeMismatch(found)) => {
                    Some(size_mismatch_warning(&vin.output, &found))
                }
                Err(PackError::Load(e)) => Some(Warning::new(Code::InDecode, e.to_string())),
            }
        } else {
            Some(Warning::new(
                Code::PackMissingSource,
                format!("Cannot pack {}. {}.", name(&vin.output), missing.join(". ")),
            ))
        };
        if let Some(w) = error {
            report.status = RecipeStatus::Failed;
            report.reason = Some(w.message.clone());
            let failed = recipe_error_job(ctx, &vin, &set.key, slot.st, kind.id(), w);
            let mut failed = with_source(failed, &vin, true, &paths[0]);
            if let Some(name) = &mut failed.named {
                name.refused = Some(Box::new(job));
            }
            jobs.push(failed);
            self.failed_recipes.push(FailedRecipe {
                set_key: set.key.clone(),
                kind,
                sources: paths,
                unnamed: None,
            });
        } else {
            self.candidates.push(Candidate {
                set_key: set.key.clone(),
                kind,
                by_set: true,
                entries: ctx.files.keys_read(&vin, false),
                virtual_input: vin,
                job,
                defaulted: vec![],
                notes,
                resized,
                fuzz_why: None,
                green,
            });
        }
        self.reports
            .entry(set.key.clone())
            .or_default()
            .push(report);
    }
}

/// A recipe as [`plan_packing`] works it out, once.
struct Prepared {
    recipe: super::Recipe,
    sources: Vec<PathBuf>,
    vin: InputFile,
    /// Its output is an explicit packed path.
    explicit: bool,
    packing: PackingSpec,
    gray: GraySource,
    /// The sources' header sizes, where the index of writers needed them.
    sizes: Option<Result<SizesFound, PackError>>,
    /// Its place in planning order.
    me: usize,
}

/// Pass 1 over every set. `jobs` holds every resolved job of the batch and is changed in place: consumed raw jobs
/// are removed, unused ones re-tagged `PACK-UNUSED-INPUT` (`IN-PACKING-INPUT` when their recipe is disabled), a
/// pre-packed job gets `PACK-CONFLICT` or (with `packing.prefer = raw`) moves to `skipped`, and a recipe whose
/// sources of different aspect ratios becomes an error job. `failed` holds the paths that failed planning and `cancelled` those
/// whose Load never started because the batch was cancelled: a recipe with a member in either is `Failed` (Note M11).
/// `packed_outputs` holds explicit GUI output paths of packed outputs by (set key, suffix), M3b. `derive_heights`
/// holds the raw heights of the landscape sets a Vanilla derive converts (Note CN26, O6): each gets the cs
/// `Parallax` recipe, which the vanilla target otherwise never plans. It is empty without `derive` (C6).
/// `flat_b` holds the pass-1 images whose B is empty (`!pack::b_has_content`, Note CO103), `flat_a` those whose alpha
/// is flat (Note HC1). `output_root` turns set keys into the set ids a fuzz-map message names.
#[allow(
    clippy::too_many_arguments,
    reason = "pass 1's inputs, owned separately by the planner (context, sets, files, the jobs edited in place, failed and cancelled paths, skipped, packed_outputs, derive_heights, flat_b, flat_a, fills, output_root, no_set_sets)"
)]
pub fn plan_packing(
    ctx: &ResolveCtx,
    sets: &[TextureSet],
    files: &[InputFile],
    jobs: &mut Vec<ResolvedJob>,
    failed: &[PathBuf],
    cancelled: &[PathBuf],
    skipped: &mut Vec<SkippedFile>,
    packed_outputs: &BTreeMap<(String, String), PathBuf>,
    derive_heights: &BTreeMap<String, BTreeSet<PathBuf>>,
    flat_b: &BTreeSet<PathBuf>,
    flat_a: &BTreeSet<PathBuf>,
    fills: &crate::helper::plan::FillPlan,
    output_root: &Path,
    no_set_sets: &BTreeSet<String>,
) -> PackPlan {
    visit!(CancelledPaths, cancelled.len());
    let cancelled: std::collections::HashSet<_> = cancelled.iter().map(PathBuf::as_path).collect();
    let is_cancelled = |path: &Path| {
        visit!(CancelledPaths, 1);
        cancelled.contains(path)
    };
    let (pa, pinfo) = placeholder();
    let mut out = PackPlan {
        recipe_names: BTreeMap::new(),
        candidates: vec![],
        reports: BTreeMap::new(),
        gen_replaced: vec![],
        lost: vec![],
        failed_recipes: vec![],
        skipped_targets: vec![],
        rfaos_inherited: BTreeSet::new(),
        cs_kinds: BTreeMap::new(),
        refused_green: BTreeSet::new(),
    };
    let mut consumed: BTreeSet<PathBuf> = BTreeSet::new();
    let mut heads = vec![];
    // Audit EP-5 (Note BJ): the waiting raw inputs, collected once; `jobs` does not change until the planning loop.
    // Note DR: the role comes from the job too, because a skin `_f` has no file-name role.
    let waiting: BTreeMap<PathBuf, RawMap> = jobs
        .iter()
        .filter_map(|j| match j.status {
            JobStatus::PackingInput { role } => Some((j.input.clone(), role)),
            _ => None,
        })
        .collect();
    // A kept _f.dds supplies fuzz by name. Converted inputs have a resolved subtype.
    let kept_dds = skipped
        .iter()
        .filter(|s| s.code == Some(Code::InDdsSkipped))
        .map(|s| (s.path.clone(), Subtype::PbrFuzz));
    let subtypes: BTreeMap<_, _> = jobs
        .iter()
        .map(|j| (j.input.clone(), j.profile.subtype))
        .chain(kept_dds)
        .collect();
    let renamed: BTreeMap<PathBuf, InputFile> = sets
        .iter()
        .flat_map(|set| joined_helper_names(ctx, set, files))
        .collect();
    // Note HH2: one stand-in per (set, shared file), indexed like `sets`.
    let stand_ins: Vec<BTreeMap<PathBuf, InputFile>> = sets
        .iter()
        .map(|set| {
            (set.shares.iter())
                .filter_map(|&i| {
                    let g = shared_stand_in(set, files, &files[i])?;
                    Some((files[i].path.clone(), g))
                })
                .collect()
        })
        .collect();
    // Fuzz-2, Fuzz-3: per waiting fuzz map, each set that does not read it as the skin mask (set key, reading); per
    // set, why its mask has no shared fuzz source; and every file some set takes as a raw input.
    let mut unread: BTreeMap<PathBuf, Vec<(String, FuzzReading)>> = BTreeMap::new();
    let mut lent: BTreeMap<String, String> = BTreeMap::new();
    // Fuzz-4: a fuzz map a PBR set's own `_f` keeps out, with the reason (F15).
    let mut f_wins: BTreeMap<PathBuf, String> = BTreeMap::new();
    let mut in_raw: BTreeSet<PathBuf> = BTreeSet::new();
    for (set, stand_in) in sets.iter().zip(&stand_ins) {
        // Raw members still waiting for a recipe: a planned packing input, or one that failed to load or was
        // cancelled before its Load. A raw map whose sub-type a rule or `--set` named is an ordinary file
        // (spec §4.4) and takes no part. A shared file (Note HH1) takes part as a member does.
        let mut raw = vec![];
        let mut members: BTreeMap<PathBuf, Member> = BTreeMap::new();
        let mut sel = BTreeMap::new();
        for &i in set.members.iter().chain(&set.shares) {
            let f = &files[i];
            // Images only: a re-encoded raw-map DDS keeps its old behaviour (no part in packing). The job's role comes
            // first: a hand-set `helper.role` (Note DY) overrides the name's.
            if ctx.files.group(&set.key).is_some()
                && !crate::policy::helper_requested(ctx, f).assigned()
            {
                continue;
            }
            let image = f.kind.is_image();
            let by_name = || {
                raw_role(f).or_else(|| {
                    // A failed or cancelled file has no job, so a skin `_f` is recognised by the same test as policy.
                    // shortcut: a rule-named sub-type needs the analysis a failed file lacks, so it is not seen here.
                    ((failed.contains(&f.path) || is_cancelled(&f.path)) && is_skin_f(ctx, set, f))
                        .then_some(RawMap::Fuzz)
                })
            };
            let role = match image.then(|| waiting.get(&f.path).copied()).flatten() {
                Some(r) => Some(r),
                // A failed or cancelled image has no job: its hand-set role decides as policy's would; `none` or a
                // layer role leaves it out of packing.
                None => match image
                    .then(|| crate::policy::helper_requested(ctx, f).role)
                    .flatten()
                {
                    Some(crate::helper::HelperRole::Raw(r)) => Some(r),
                    Some(_) => None,
                    None => by_name(),
                },
            };
            let Some(role) = role else {
                continue;
            };
            // Fuzz-2, Fuzz-3: a fuzz map the set does not read as the skin mask is no packing input, also when it
            // failed or was cancelled (its role then comes from its name). Under another shader it is listed unused.
            // A hand-set role is outside this (spec §3a).
            if role == RawMap::Fuzz
                && ctx.files.group(&set.key).is_none()
                && ctx.target == Target::Cs
                && crate::group::is_fuzz_map_image(f)
                && crate::policy::helper_requested(ctx, f).role.is_none()
            {
                let reading = fuzz_reading(ctx, set, f);
                // Fuzz-4: under PBR the set's own `_f` wins; the fuzz map is listed unused after the loop.
                if reading == FuzzReading::Pbr && waiting.contains_key(&f.path) {
                    if let Some(fm) = pbr_f_members(ctx, set, files)
                        .min_by_key(|m| (subtypes.get(&m.path) != Some(&Subtype::PbrFuzz), &m.path))
                    {
                        let n = name(&fm.path);
                        let reason = match subtypes.get(&fm.path) {
                            Some(Subtype::PbrFuzz) => {
                                format!("{n} is the set's PBR fuzz texture (_f)")
                            }
                            Some(st) => format!(
                                "{n} ({}) is written at the set's _f path",
                                json!(st).as_str().unwrap_or_default()
                            ),
                            None if failed.contains(&fm.path) => {
                                format!("{n}, the set's _f, failed to load")
                            }
                            None if is_cancelled(&fm.path) => {
                                format!("{n}, the set's _f, was cancelled")
                            }
                            None => format!("{n}, the set's _f, is skipped"),
                        };
                        f_wins.entry(f.path.clone()).or_insert(reason);
                        continue;
                    }
                }
                if reading != FuzzReading::Skin {
                    // Listed unused after the loop, with every set that does not read it (Note HH1: one may lend it).
                    if waiting.contains_key(&f.path) {
                        unread
                            .entry(f.path.clone())
                            .or_default()
                            .push((set.key.clone(), reading));
                    }
                    continue;
                }
                // shortcut: a shared fuzz map has one job. When two sets need different forms, the borrower's
                // default or missing file is explained with a separate-map fix (TF). Revisit when packed sources
                // can also have conversion jobs (F10).
                let own_job = !waiting.contains_key(&f.path)
                    && !failed.contains(&f.path)
                    && !is_cancelled(&f.path);
                if own_job && set.shares.contains(&i) {
                    if let Some(lender) = sets.iter().find(|s| s.members.contains(&i)) {
                        let shader = ctx
                            .shaders
                            .get(&lender.key)
                            .map(|p| format!(" ({} shader)", p.shader.id()))
                            .unwrap_or_default();
                        lent.insert(
                            set.key.clone(),
                            format!(
                                "the shared {} is converted by its own set {}{shader} and is not read here",
                                name(&f.path),
                                crate::sets::set_id(output_root, &lender.key)
                            ),
                        );
                    }
                }
            }
            if waiting.contains_key(&f.path) || failed.contains(&f.path) || is_cancelled(&f.path) {
                raw.push(RawInput {
                    path: f.path.clone(),
                    role,
                });
                in_raw.insert(f.path.clone());
                let shared = stand_in.get(&f.path);
                let named = shared.or_else(|| renamed.get(&f.path)).unwrap_or(f);
                members.insert(f.path.clone(), placed(ctx, set, named, shared.is_some()));
                // Note DY: its hand-set fills, read and invert.
                let s = crate::policy::helper_requested(ctx, f);
                if s != crate::helper::HelperSel::default() {
                    sel.insert(f.path.clone(), s);
                }
            }
        }
        if ctx.target == Target::Cs && ctx.files.group(&set.key).is_none() {
            prepacked_b(
                ctx,
                set,
                files,
                flat_b,
                &mut raw,
                &mut members,
                jobs,
                skipped,
                &mut out,
            );
            prepacked_a(ctx, set, files, flat_a, &mut raw, &mut members);
        }
        if raw.is_empty() {
            continue;
        }
        let mut read = RecipeRead::default();
        let (choice, recipe_note) = chosen_recipe(
            ctx,
            set,
            &|p| members[p].file.clone().into_owned(),
            &raw,
            &sel,
            Some(&mut read),
        );
        if let Some(names) = read.names {
            out.recipe_names
                .insert(set.key.clone(), std::sync::Arc::new(names));
        }
        // Note DY: AO is a channel of both, so it asks which one a fill would build and changes neither.
        let mut probe = raw.clone();
        probe.push(RawInput {
            path: PathBuf::new(),
            role: RawMap::Ao,
        });
        let named = |p: &Path| {
            let m = members.get(p).or_else(|| members.values().next());
            m.expect("a raw input has a member")
                .file
                .clone()
                .into_owned()
        };
        let (would, _) = chosen_recipe(ctx, set, &named, &probe, &sel, None);
        let built = super::set_recipes(ctx.target, &probe, would, false, &sel, false).recipes;
        let kind = built.iter().map(|r| r.kind);
        out.cs_kinds.extend(
            kind.filter(|k| matches!(k, RecipeKind::Rmaos | RecipeKind::Rfaos))
                .map(|k| (set.key.clone(), k)),
        );
        // A fuzz map given a hand fill no longer counts as the set's fuzz source, which can turn `auto` from `_rfaos`
        // to `_rmaos`: its green is asked of the set as it would be with that fill.
        let fuzz = raw.iter().filter(|r| r.role == RawMap::Fuzz);
        for r in fuzz.filter(|_| ctx.target == Target::Cs) {
            let fills = vec![crate::helper::FillTarget::Packed {
                suffix: RecipeKind::Rfaos.suffix(),
                channel: 1,
            }];
            let previous = if let Some(s) = sel.get_mut(&r.path) {
                Some(s.fills.replace(fills))
            } else {
                sel.entry(r.path.clone()).or_default().fills = Some(fills);
                None
            };
            let (pick, _) = chosen_recipe(ctx, set, &named, &raw, &sel, None);
            let built = super::set_recipes(ctx.target, &raw, pick, false, &sel, false).recipes;
            if let Some(fills) = previous {
                sel.get_mut(&r.path).unwrap().fills = fills;
            } else {
                sel.remove(&r.path);
            }
            if !built.iter().any(|x| x.kind == RecipeKind::Rfaos) {
                out.refused_green.insert((set.key.clone(), r.path.clone()));
            }
        }
        // Note AZ: a vanilla set whose shader pick is complex material packs the complex `_m`.
        let complex = ctx
            .shaders
            .get(&set.key)
            .is_some_and(|p| p.shader == crate::shader::Shader::ComplexMaterial);
        let super::SetRecipes {
            mut recipes,
            mut unused,
            skipped: refused,
        } = set_recipes(ctx.target, &raw, choice, complex, &sel, false);
        out.skipped_targets
            .extend((refused.into_iter()).map(|(p, why)| ((set.key.clone(), p), why)));
        if let Some(i) = unused.iter().position(|u| {
            u.role == RawMap::Height
                && derive_heights
                    .get(&set.key)
                    .is_some_and(|heights| heights.contains(&u.path))
        }) {
            let h = unused.remove(i);
            recipes.push(super::Recipe {
                kind: RecipeKind::Parallax,
                channels: [
                    super::ChannelNeed::Source {
                        path: h.path,
                        role: RawMap::Height,
                        invert: false,
                        channel: None,
                    },
                    super::ChannelNeed::MirrorR,
                    super::ChannelNeed::MirrorR,
                    super::ChannelNeed::Opaque,
                ],
            });
        }
        let packed = |r: &&super::Recipe| matches!(r.kind, RecipeKind::Rfaos | RecipeKind::Rmaos);
        if let Some(r) = (recipes.iter().find(packed)).filter(|_| ctx.target == Target::Cs) {
            let vin = virtual_input(&members[&r.sources()[0].0].file, RecipeKind::Rfaos);
            let facts = FileFacts {
                input: &vin,
                suffix: Some(RecipeKind::Rfaos.suffix()),
                alias: None,
                set,
                analysis: &pa,
                info: &pinfo,
            };
            let st = RecipeKind::Rfaos.subtype();
            let left = crate::policy::placeholder_without_file_recipe(ctx, &facts, st);
            if left.is_ok_and(|p| p.packing.recipe == PackRecipe::Rfaos) {
                out.rfaos_inherited.insert(set.key.clone());
            }
        }
        let recipe_note = (recipe_note, read.entries);
        heads.push((set, members, recipe_note, recipes, unused));
    }
    // Who writes each output, first match first: the jobs that write (or will, once decided or acknowledged: not a raw
    // input or an error), then every recipe's output (explicit or default), with its index in planning order, collected
    // before any recipe is planned, so a later recipe counts too (DECISIONS AF7). A recipe that writes nothing (a failed
    // or cancelled source, packing off, sources of different aspect ratios) holds no path. Paths compare
    // case-insensitively, with either separator. Only an explicit packed path reads the index, so a plan with none
    // builds nothing and reads no header ahead of the planning loop.
    let fold = |p: &Path| {
        visit!(PackOutputs, 1);
        slash(p).to_lowercase()
    };
    let mut writers: HashMap<String, Vec<(Option<usize>, PathBuf)>> = HashMap::new();
    for j in jobs.iter().filter(|_| !packed_outputs.is_empty()) {
        let writes = !matches!(
            j.status,
            JobStatus::PackingInput { .. } | JobStatus::Error { .. }
        );
        if writes && !no_set_sets.contains(&j.set_key) {
            let by = writers.entry(fold(&j.output)).or_default();
            by.push((None, j.input.clone()));
        }
    }
    // Each recipe once, for the index and the planning loop alike.
    let mut count = 0;
    let heads: Vec<_> = heads
        .into_iter()
        .map(|(set, members, note, recipes, unused)| {
            let recipes: Vec<Prepared> = recipes
                .into_iter()
                .map(|recipe| {
                    let sources: Vec<PathBuf> =
                        recipe.sources().into_iter().map(|(p, _)| p).collect();
                    let mut vin = virtual_input(&members[&sources[0]].file, recipe.kind);
                    let key = (set.key.clone(), recipe.kind.suffix().to_string());
                    let explicit = packed_outputs.get(&key);
                    if let Some(p) = explicit {
                        vin.output.clone_from(p);
                    }
                    // Pass 1: the packed output's own profile decides `packing.*` (DECISIONS Note M6).
                    let profile = pass1_profile(ctx, set, &vin, recipe.kind, &pa, &pinfo);
                    let mut sizes = None;
                    if !packed_outputs.is_empty()
                        && !no_set_sets.contains(&set.key)
                        && !sources
                            .iter()
                            .any(|p| failed.contains(p) || is_cancelled(p))
                        && profile.packing.enabled
                    {
                        let found = check_file_sizes(&sources);
                        if !matches!(found, Err(PackError::SizeMismatch(_))) {
                            let by = writers.entry(fold(&vin.output)).or_default();
                            by.push((Some(count), sources[0].clone()));
                        }
                        sizes = Some(found);
                    }
                    count += 1;
                    Prepared {
                        me: count - 1,
                        explicit: explicit.is_some(),
                        packing: profile.packing,
                        gray: profile.channels.grayscale_source,
                        recipe,
                        sources,
                        vin,
                        sizes,
                    }
                })
                .collect();
            (set, members, note, recipes, unused)
        })
        .collect();
    // The inputs whose jobs a pre-packed image's recipe removed: they hold no path for the recipes planned after.
    let mut replaced: BTreeSet<PathBuf> = BTreeSet::new();
    // The first image input of each path, built when a recipe first reads a source's explicit read.
    let images: OnceCell<HashMap<&Path, &InputFile>> = OnceCell::new();
    let mut retags = Retags::default();
    for (set, members, (recipe_note, recipe_entries), recipes, unused) in heads {
        let mut unused: Vec<(PathBuf, String)> =
            unused.into_iter().map(|u| (u.path, u.reason)).collect();
        let mut reports = vec![];
        for prepared in recipes {
            let Prepared {
                recipe,
                sources,
                vin,
                explicit,
                packing,
                gray,
                sizes,
                me,
            } = prepared;
            crate::publish::before_recipe(&sources[0]);
            let st = recipe.kind.subtype();
            let (channels, defaulted) = resolve_channels(&recipe, &packing);
            let mut report = recipe_report(&vin.output, st, &channels, gray);
            // Audit 2026-10-14 finding 4: an explicit packed path (GUI `OutputKey::Packed`) is set here, after
            // step 5's duplicate check ran on the files, so it is checked against every other output now. Two
            // jobs on one path would both write it (the last rename wins) and append two manifest records.
            let pre = prepacked_member(ctx, set, files, recipe.kind, |p| {
                jobs.iter().any(|j| j.input == *p)
            });
            if explicit && !no_set_sets.contains(&set.key) {
                // The jobs of the recipe's own images are no rivals: a pre-packed image it reads (Note CO104) or
                // replaces (Note M9).
                let own = |input: &Path| {
                    sources.iter().any(|s| s == input) || pre.is_some_and(|f| f.path == input)
                };
                let other = writers.get(&fold(&vin.output)).and_then(|by| {
                    by.iter().find(|(recipe, input)| match recipe {
                        Some(i) => *i != me,
                        None => !replaced.contains(input) && !own(input),
                    })
                });
                if let Some((_, other)) = other {
                    report.status = RecipeStatus::Failed;
                    report.reason = Some(format!(
                        "output path {} is also written by {}",
                        name(&vin.output),
                        name(other)
                    ));
                    reports.push(report);
                    skipped.push(SkippedFile {
                        path: sources[0].clone(),
                        output: vin.output.clone(),
                        set: Some(set.key.clone()),
                        code: Some(Code::InDuplicate),
                        reason: format!(
                            "two outputs map to one path ({} and {}); change the packed output path",
                            name(&vin.output),
                            name(other)
                        ),
                    });
                    consumed.extend(sources.iter().cloned());
                    out.failed_recipes.push(FailedRecipe {
                        set_key: set.key.clone(),
                        kind: recipe.kind,
                        sources,
                        unnamed: None,
                    });
                    continue;
                }
            }
            // DECISIONS Note M11: a source that failed to load fails the recipe. So does one whose Load was
            // cancelled: the report must not claim `default:` channels for sources that exist.
            let loss = sources
                .iter()
                .find(|p| failed.contains(p))
                .map(|bad| format!("source {} could not be read", name(bad)))
                .or_else(|| {
                    sources
                        .iter()
                        .any(|p| is_cancelled(p))
                        .then(|| CANCELLED.into())
                });
            if let Some(reason) = loss {
                // A cancellation can also leave the preferred pre-packed member without a job.
                let preferred = packing.prefer == PackPrefer::Prepacked
                    && pre
                        .or_else(|| {
                            prepacked_member(ctx, set, files, recipe.kind, |p| {
                                failed.contains(p) || is_cancelled(p)
                            })
                        })
                        .is_some_and(|f| !sources.contains(&f.path));
                let output = (packing.enabled && !preferred).then_some((
                    &vin,
                    recipe.kind,
                    recipe_entries.as_slice(),
                ));
                out.lost.push(lost_keys(ctx.files, sources.iter(), output));
                report.status = RecipeStatus::Failed;
                report.reason = Some(reason.clone());
                reports.push(report);
                consumed.extend(sources.iter().cloned());
                out.failed_recipes.push(FailedRecipe {
                    set_key: set.key.clone(),
                    kind: recipe.kind,
                    sources,
                    unnamed: Some((vin.output, reason)),
                });
                continue;
            }
            if !packing.enabled {
                report.status = RecipeStatus::Disabled;
                report.reason = Some("packing.enabled = false".into());
                reports.push(report);
                for p in sources {
                    let message = format!(
                        "{}: packing is off for {} (packing.enabled = false); a raw map is not converted on its own",
                        name(&p),
                        name(&vin.output)
                    );
                    retags
                        .0
                        .insert(p, Warning::new(Code::InPackingInput, message));
                }
                continue;
            }
            // Headers only. Checked before the conflict below so that a recipe which cannot be packed never
            // replaces the pre-packed file the user had (DECISIONS Note M9: never write neither).
            // The index's sizes can be old by now. They are read again where that could cost a file: after a read that
            // failed, and where the recipe can replace a pre-packed one (Note M9).
            let sizes = match sizes {
                Some(Ok(found)) if pre.is_none() => Ok(found),
                _ => check_file_sizes(&sources),
            };
            let (mismatch, resized) = match sizes {
                Err(PackError::SizeMismatch(found)) => (Some(found), None),
                Ok((to, found)) => (None, resized_warning(&vin.output, &found, to)),
                Err(_) => (None, None),
            };
            let mut kept = None;
            // Note CO104: a pre-packed image that is a channel source of this recipe is consumed like a raw map
            // (`PackedSource`), never a conflict; on a size mismatch its own job stays, as M9 keeps one.
            if let Some(own) = pre.filter(|f| sources.contains(&f.path)) {
                if mismatch.is_some() {
                    kept = Some(format!("{} is kept", name(&own.path)));
                } else {
                    jobs.retain(|j| j.input != own.path);
                    if !packed_outputs.is_empty() {
                        replaced.insert(own.path.clone());
                    }
                }
            } else if let Some(pre) = pre {
                let pre_output = pre.output.clone();
                let pre = pre.path.clone();
                report.status = RecipeStatus::Conflict;
                if packing.prefer == PackPrefer::Prepacked {
                    report.reason = Some(format!(
                        "{} is used (packing.prefer = prepacked)",
                        name(&pre)
                    ));
                    reports.push(report);
                    if let Some(j) = jobs.iter_mut().find(|j| j.input == pre) {
                        // A conflict appends after any earlier replacement on this same job.
                        retags.apply(j);
                        j.warnings.push(Warning::new(
                            Code::PackConflict,
                            format!(
                                "{} and the raw maps {} both make {}; the pre-packed file is used (packing.prefer = prepacked)",
                                name(&pre),
                                list(&sources),
                                name(&vin.output)
                            ),
                        ));
                    }
                    for p in &sources {
                        unused.push((
                            p.clone(),
                            format!(
                                "the pre-packed {} is used (packing.prefer = prepacked)",
                                name(&pre)
                            ),
                        ));
                    }
                    continue;
                }
                if mismatch.is_some() {
                    // The recipe fails below; the pre-packed job stays: no `retain`, no `PACK-CONFLICT` skip.
                    kept = Some(format!("{} is kept (packing.prefer = raw)", name(&pre)));
                } else {
                    report.reason =
                        Some(format!("{} is replaced (packing.prefer = raw)", name(&pre)));
                    jobs.retain(|j| j.input != pre);
                    if !packed_outputs.is_empty() {
                        replaced.insert(pre.clone());
                    }
                    skipped.push(SkippedFile {
                        path: pre.clone(),
                        output: pre_output,
                        set: Some(set.key.clone()),
                        code: Some(Code::PackConflict),
                        reason: format!(
                            "replaced by {} packed from {} (packing.prefer = raw)",
                            name(&vin.output),
                            list(&sources)
                        ),
                    });
                }
            }
            consumed.extend(sources.iter().cloned());
            if let Some(found) = mismatch {
                report.status = RecipeStatus::Failed;
                report.reason = Some(match kept {
                    Some(kept) => format!("sources have different aspect ratios; {kept}"),
                    None => "sources have different aspect ratios".into(),
                });
                reports.push(report);
                let failed = recipe_error_job(
                    ctx,
                    &vin,
                    &set.key,
                    st,
                    recipe.kind.id(),
                    size_mismatch_warning(&vin.output, &found),
                );
                let by_set = members[&sources[0]].by_set;
                jobs.push(with_source(failed, &vin, by_set, &sources[0]));
                out.failed_recipes.push(FailedRecipe {
                    set_key: set.key.clone(),
                    kind: recipe.kind,
                    sources,
                    unnamed: None,
                });
                continue;
            }
            reports.push(report);
            // Under the name its settings are read under, here and in pass 2 (Note PY7).
            let mut entries = ctx.files.keys_read(&vin, false);
            if matches!(recipe.kind, RecipeKind::Rfaos | RecipeKind::Rmaos) {
                entries.extend(recipe_entries.iter().cloned());
            }
            let job = PackJob {
                kind: recipe.kind,
                channels,
                gray,
                sources: recipe
                    .sources()
                    .into_iter()
                    .map(|(path, role)| PackSource {
                        stamp: SourceStamp::of(&path),
                        // Note DY: every source's explicit read, a pre-packed `_rmaos`/`_rfaos` image too
                        // (`prepacked_b`), whose channels it does not change.
                        read: {
                            visit!(PackImages, 1);
                            images
                                .get_or_init(|| {
                                    visit!(PackBuilds, 1);
                                    let mut by_path: HashMap<&Path, &InputFile> = HashMap::new();
                                    for f in files.iter().filter(|f| f.kind.is_image()) {
                                        visit!(PackImages, 1);
                                        by_path.entry(f.path.as_path()).or_insert(f);
                                    }
                                    by_path
                                })
                                .get(path.as_path())
                                .and_then(|f| crate::policy::helper_requested(ctx, f).read)
                        },
                        path,
                        role,
                    })
                    .collect(),
            };
            out.candidates.push(Candidate {
                set_key: set.key.clone(),
                kind: recipe.kind,
                by_set: members[&sources[0]].by_set,
                virtual_input: vin,
                job,
                defaulted,
                resized,
                notes: recipe_note
                    .iter()
                    .filter(|_| matches!(recipe.kind, RecipeKind::Rfaos | RecipeKind::Rmaos))
                    .cloned()
                    .collect(),
                green: None,
                fuzz_why: lent.get(&set.key).cloned(),
                entries,
            });
        }
        for (p, reason) in unused {
            // Note DY: an alpha fill consumes it (below); otherwise its alpha reason says more than packing's.
            if fills.used.contains(&p) {
                continue;
            }
            let reason = fills.not_used.get(&p).cloned().unwrap_or(reason);
            if !failed.contains(&p) {
                retags.unused(p, &reason);
            }
        }
        out.reports.insert(set.key.clone(), reports);
    }
    // Fuzz-3: a fuzz map no set takes as a raw input is listed unused when some set's shader reads no fuzz map. A
    // set that would read it as its PBR fuzz texture is named too (it is shared in: only its own set converts it).
    for (p, mut readers) in unread {
        if in_raw.contains(&p)
            || !readers
                .iter()
                .any(|(_, r)| matches!(r, FuzzReading::Unused(_)))
        {
            continue;
        }
        let own = |key: &str| {
            sets.iter()
                .any(|s| s.key == key && s.members.iter().any(|&m| files[m].path == p))
        };
        readers.sort_by_key(|(key, _)| !own(key));
        let reason = if let [(_, FuzzReading::Unused(sh))] = readers.as_slice() {
            format!("the {} shader reads no fuzz map", sh.id())
        } else {
            readers
                .iter()
                .map(|(key, r)| {
                    let id = crate::sets::set_id(output_root, key);
                    match r {
                        FuzzReading::Unused(sh) => {
                            format!("the {} shader of set {id} reads no fuzz map", sh.id())
                        }
                        _ => {
                            let sh = ctx.shaders.get(key).map_or("its", |p| p.shader.id());
                            format!(
                                "set {id} ({sh} shader) would read it as its fuzz texture, which only the file's own \
                                 set can convert"
                            )
                        }
                    }
                })
                .collect::<Vec<_>>()
                .join(", and ")
        };
        retags.unused(p, &reason);
    }
    // Fuzz-4: a fuzz map beside the set's own `_f` under PBR is listed unused, unless another set takes it as a source.
    // Last on purpose: when a shared fuzz map is also in `unread`, its own set's `_f` is the reason that holds for the
    // file's own job, so this retag replaces the one above.
    for (p, reason) in f_wins {
        if !in_raw.contains(&p) {
            retags.unused(p, &reason);
        }
    }
    // Note DY: a helper an alpha fill uses is consumed too, whatever packing did with it.
    consumed.extend(fills.used.iter().cloned());
    // DECISIONS Note M8: the recipe job stands for the raw jobs it consumed.
    jobs.retain_mut(|j| {
        retags.apply(j);
        !(consumed.contains(&j.input) && matches!(j.status, JobStatus::PackingInput { .. }))
    });
    if ctx.files.groups.is_some() {
        for set in sets {
            if let Some(group) = ctx.files.bindings(&set.key) {
                for &slot in &group.recipes {
                    out.group_recipe(ctx, set, files, jobs, slot, packed_outputs);
                }
            }
        }
    }
    out
}

/// Pass 2 for one candidate: resolve the assembled image as the packed sub-type (provenance `recipe:<kind>`),
/// then record the channel provenance (`pack.r` …), one `PACK-DEFAULTED` per defaulted channel and one
/// `CHAN-NOT-GRAY` per non-grey source. The caller adds `provenance["target"]`, as for every job. Everything about
/// the packed channels uses `c.job.gray`, never the final profile's `channels.grayscale_source` (Note M6).
pub fn finish_recipe(
    ctx: &ResolveCtx,
    c: &Candidate,
    set: &TextureSet,
    analysis: &Analysis,
    info: &SourceInfo,
    non_gray: &[PathBuf],
    ignored_alpha: &[PathBuf],
) -> ResolvedJob {
    let facts = FileFacts {
        input: &c.virtual_input,
        suffix: Some(c.kind.suffix()),
        alias: None,
        set,
        analysis,
        info,
    };
    let decision = SubtypeDecision {
        subtype: c.kind.subtype(),
        provenance: Provenance::Recipe(c.kind.id().into()),
        decided: true,
        suggestions: vec![],
        waits: false,
    };
    let job = resolve_pack(ctx, &facts, decision, c.green);
    let mut job = with_source(job, &c.virtual_input, c.by_set, &c.job.sources[0].path);
    for (ch, src) in ["r", "g", "b", "a"].iter().zip(&c.job.channels) {
        if let Some(p) = src.provenance(c.job.gray) {
            job.provenance.insert(format!("pack.{ch}"), p);
        }
    }
    let out = name(&c.virtual_input.output);
    for &(i, slot) in &c.defaulted {
        if let ChannelSource::Default { value } = &c.job.channels[i] {
            let mut data = json!({
                "output": slash(&c.virtual_input.output),
                "channel": CHANNELS[i],
                "slot": slot,
                "value": value,
            });
            let message = if let (Slot::Fuzz, Some(why)) = (slot, &c.fuzz_why) {
                data["why"] = json!(why);
                format!(
                    "{out} {}: {why}, so the default {value} (no fuzz) is used. Add a separate fuzz map to this set.",
                    CHANNELS[i]
                )
            } else {
                format!(
                    "{out} {}: no {} source; neutral default {value}",
                    CHANNELS[i],
                    slot.id()
                )
            };
            job.warnings
                .push(Warning::new(Code::PackDefaulted, message).with_data(data));
        }
    }
    if let ChannelSource::Source {
        path,
        role: RawMap::Ao,
        ..
    } = &c.job.channels[2]
    {
        if crate::group::is_generated(&path.file_stem().unwrap_or_default().to_string_lossy()) {
            let file = name(path);
            job.warnings.push(
                Warning::new(
                    Code::GenAo,
                    format!(
                        "{out} B: AO generated from the normal map ({file}); a baked AO is better"
                    ),
                )
                .with_data(json!({
                    "output": slash(&c.virtual_input.output),
                    "channel": "B",
                    "source": file,
                })),
            );
        }
    }
    for (code, note) in &c.notes {
        job.warnings
            .push(Warning::new(*code, format!("{out}: {note}")));
    }
    job.warnings.extend(c.resized.clone());
    for p in ignored_alpha {
        job.warnings.push(Warning::new(
            Code::PackAlphaIgnored,
            format!("{}: the alpha channel varies. Packing ignores it.", name(p)),
        ));
    }
    for p in non_gray {
        let pick = c.job.gray;
        let why = match pick {
            GraySource::R | GraySource::Luma => format!(
                "R/G/B differ by more than 4/255; packing its {}",
                pick.label()
            ),
            // An A pick on a file with no alpha channel lands here too: it reads 255 everywhere.
            _ => format!(
                "its {} holds one value everywhere{}; packing it as it is",
                pick.label(),
                if pick == GraySource::A {
                    " (or the file has no alpha channel)"
                } else {
                    ""
                }
            ),
        };
        job.warnings.push(Warning::new(
            Code::ChanNotGray,
            format!("{}: {why}", name(p)),
        ));
    }
    job.pack = Some(c.job.clone());
    job.entries.clone_from(&c.entries);
    job
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Subtype;

    #[test]
    fn rmaos_placeholder_resolves_remove_without_matching_assembled_alpha() {
        use crate::config::{AlphaPolicy, Format, Target};
        use crate::overrides::NO_FILE_SCOPES;
        use crate::policy::{AcceptSuggestions, NO_EDGE_EVIDENCE, NO_MESH_ALPHA, NO_SHADERS};
        use crate::presets::{ConfigFile, PresetRegistry};

        let config: ConfigFile = toml::from_str(
            r#"
[subtypes.rmaos]
format = "bc3"
alpha = { policy = "remove" }

[[rules]]
match = { suffix = "rmaos", alpha = "varying" }
overrides = { alpha = { policy = "data" } }
"#,
        )
        .unwrap();
        let registry = PresetRegistry::builtin().unwrap();
        let ctx = ResolveCtx {
            rules: None,
            target: Target::Cs,
            registry: &registry,
            preset: "cs-quality",
            user_config: None,
            project_config: Some(&config),
            overrides: &[],
            accept: AcceptSuggestions::None,
            allow: &BTreeSet::new(),
            files: &NO_FILE_SCOPES,
            shaders: &NO_SHADERS,
            mesh_alpha: &NO_MESH_ALPHA,
            edge_evidence: &NO_EDGE_EVIDENCE,
            export: std::path::Path::new(""),
        };
        let first = InputFile {
            path: "textures/a/varying_roughness.png".into(),
            rel: "textures/a/varying_roughness.png".into(),
            game_path: "textures/a/varying_roughness.png".into(),
            output: "textures/a/varying_roughness.dds".into(),
            kind: crate::discover::InputKind::Image,
            real_rel: None,
        };
        let kind = RecipeKind::Rmaos;
        let vin = virtual_input(&first, kind);
        let set = TextureSet {
            key: "textures/a/varying".into(),
            members: vec![0],
            suffixes: BTreeSet::new(),
            shared_skin: false,
            shares: vec![],
        };
        let (a, info) = placeholder();
        let p = pass1_profile(&ctx, &set, &vin, kind, &a, &info);
        assert_eq!(p.alpha.policy, AlphaPolicy::Remove);
        assert_eq!(
            (p.format, p.format_requested),
            (Format::Bc1, Some(Format::Bc3))
        );
    }

    fn job(input: &str, game_path: &str) -> ResolvedJob {
        ResolvedJob::ready_job(
            input,
            PathBuf::new(),
            game_path,
            "",
            crate::presets::PresetRegistry::builtin()
                .unwrap()
                .base_profile(Target::Cs, Subtype::Diffuse),
        )
    }

    /// Note HS2: the own stem when the names agree but for letter case (ASCII or not), else the job's own name.
    #[test]
    fn files_stem_keeps_the_own_case_and_takes_a_set_name() {
        let stem =
            |input: &str, game_path: &str| files_stem(&job(input, game_path), RecipeKind::Rmaos);
        assert_eq!(
            stem("a/Rock_roughness.png", "textures/a/rock_rmaos.png"),
            "Rock_rmaos"
        );
        // `discover::game_path` folds ASCII only.
        assert_eq!(
            stem("a/ÄRMEL.png", "textures/a/Ärmel_rmaos.png"),
            "ÄRMEL_rmaos"
        );
        assert_eq!(
            stem("a/rock_roughness.png", "textures/c/slab_rmaos.png"),
            "slab_rmaos"
        );
        assert_eq!(stem("a/Rock_roughness.png", ""), "Rock_rmaos");
    }
}
