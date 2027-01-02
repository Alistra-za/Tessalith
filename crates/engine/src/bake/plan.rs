//! Set-level variance bake decisions and companion warnings (R7–R10, LE, PU). The engine plans the bake after packing
//! so packed and pre-packed roughness jobs participate, and reports the decision on both the set and its files.
use super::{bake_shift, BakeJob};
use crate::codes::{Code, Warning};
use crate::config::{ColorContent, Profile, RawMap, Subtype, Target};
use crate::discover::{InputFile, InputKind, IMAGE_EXTS};
use crate::group::{split_suffix_with, TextureSet};
use crate::policy::{JobStatus, ResolvedJob};
use crate::resize::target_dims;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// What `plan_bakes` reads besides the jobs.
pub struct BakeCtx<'a> {
    pub target: Target,
    pub sets: &'a [TextureSet],
    pub files: &'a [InputFile],
    /// Preset suffix aliases (`PresetRegistry::alias_table`), for reading companions' names.
    pub aliases: &'a BTreeMap<String, String>,
    /// Explicit bake exclusions from `BatchRequest::shared_roughness`, as planner set keys.
    pub shared: &'a BTreeSet<String>,
    /// Resolved slot-6 groups with the Normal slot each user reads (Note LE).
    pub groups: &'a [crate::api::SharedRoughness],
    /// Output root used to translate group set IDs to planner keys.
    pub output_root: &'a Path,
    /// Borrower set key → the key of the set whose `_n` it borrows (`BatchRequest::borrowed_normal`, as set keys;
    /// DECISIONS Note R M4-final-1).
    pub borrowed: &'a BTreeMap<String, String>,
}

fn is_normal_suffix(s: &str) -> bool {
    s == "n"
}

/// Canonical file suffixes (not sub-type ids): `rmaos`, `rfaos` (the `skin_rfaos` output keeps the `_rfaos` suffix),
/// or a raw map that would pack one (roughness, glossiness, metallic, AO).
fn is_roughness_suffix(s: &str) -> bool {
    s == "rmaos"
        || s == "rfaos"
        || RawMap::INPUTS
            .iter()
            .any(|r| r.starts_rmaos() && r.id() == s)
}

/// The base name and canonical suffix of a file name (aliases, vocabulary and §6.1 suffixes, as Group reads them).
fn base_and_suffix(
    path: &Path,
    aliases: &BTreeMap<String, String>,
) -> Option<(String, Option<String>)> {
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    let s = split_suffix_with(&stem, aliases);
    Some((s.base, s.suffix))
}

/// Ready, or Blocked only by codes the user must acknowledge: the profile is final (DECISIONS R9).
fn decided(j: &ResolvedJob) -> bool {
    matches!(j.status, JobStatus::Ready | JobStatus::Blocked { .. })
}

/// Resolved into something that is (or, once decided, will be) written.
fn writable(j: &ResolvedJob) -> bool {
    !matches!(
        j.status,
        JobStatus::Error { .. } | JobStatus::PackingInput { .. }
    )
}

fn note(j: &mut ResolvedJob, code: Code, msg: String, companion: Option<&Path>) {
    let data = companion.map_or(
        serde_json::Value::Null,
        |p| json!({ "companion": p.to_string_lossy().replace('\\', "/") }),
    );
    j.warnings.push(Warning::new(code, msg).with_data(data));
}

/// The set's member file whose kind is `kind` and whose canonical suffix passes `want`.
fn member_file<'a>(
    cx: &BakeCtx<'a>,
    set: &TextureSet,
    kind: InputKind,
    want: fn(&str) -> bool,
) -> Option<&'a InputFile> {
    set.members.iter().map(|&i| &cx.files[i]).find(|f| {
        f.kind.is_image() == kind.is_image()
            && base_and_suffix(&f.rel, cx.aliases)
                .and_then(|(_, s)| s)
                .is_some_and(|s| want(&s))
    })
}

/// A file next to `beside` with the same base name (case-insensitive) whose canonical suffix passes `want`, that the
/// batch does not hold: `(path, is_dds)`, the first by path.
fn sibling_outside(
    beside: &Path,
    want: fn(&str) -> bool,
    outside: &Outside,
    aliases: &BTreeMap<String, String>,
) -> Option<(PathBuf, bool)> {
    let (base, _) = base_and_suffix(beside, aliases)?;
    let listed = outside.files_in(beside.parent()?);
    let mut hits: Vec<&(PathBuf, bool)> = listed
        .iter()
        .filter(|(p, _)| {
            base_and_suffix(p, aliases).is_some_and(|(b, s)| {
                b.eq_ignore_ascii_case(&base) && s.as_deref().is_some_and(want)
            })
        })
        .collect();
    hits.sort();
    hits.first().map(|&h| h.clone())
}

/// One folder's files outside the batch: `(path, is_dds)`.
type Listing = std::rc::Rc<Vec<(PathBuf, bool)>>;

/// The batch's paths and, per folder, the image and DDS files in it that the batch does not hold, each folder read
/// once per plan (audit #6, Note BC): a flat folder of thousands of half-finished PBR sets used to be listed, and
/// every entry stat'd, once per set.
struct Outside {
    batch: BTreeSet<PathBuf>,
    dirs: std::cell::RefCell<BTreeMap<PathBuf, Listing>>,
}

impl Outside {
    fn files_in(&self, dir: &Path) -> Listing {
        let mut dirs = self.dirs.borrow_mut();
        dirs.entry(dir.to_path_buf())
            .or_insert_with(|| {
                let Ok(rd) = std::fs::read_dir(dir) else {
                    return Default::default();
                };
                std::rc::Rc::new(
                    rd.filter_map(Result::ok)
                        .filter_map(|e| {
                            let p = e.path();
                            if self.batch.contains(&p) {
                                return None;
                            }
                            let ext = p.extension()?.to_string_lossy().to_ascii_lowercase();
                            let dds = ext == "dds";
                            if !dds && !IMAGE_EXTS.contains(&ext.as_str()) {
                                return None;
                            }
                            // The entry's type is free; only a link is followed with a stat.
                            let t = e.file_type().ok()?;
                            (t.is_file() || (t.is_symlink() && p.is_file())).then_some((p, dds))
                        })
                        .collect(),
                )
            })
            .clone()
    }
}

/// Why a roughness member has no `_n` to bake from (spec §6.3, DECISIONS R8).
fn missing_normal(cx: &BakeCtx, set: &TextureSet, outside: &Outside, j: &mut ResolvedJob) {
    if let Some(f) = member_file(cx, set, InputKind::Image, is_normal_suffix) {
        let msg = format!(
            "Variance bake has no normal map to read: the set's _n ({}) has no normal job that bakes (it failed, was cancelled, is a duplicate, or its type does not bake under this shader)",
            f.path.display()
        );
        note(j, Code::SetMissingCompanion, msg, Some(&f.path));
        return;
    }
    if let Some(f) = member_file(cx, set, InputKind::Dds, is_normal_suffix) {
        let msg = format!(
            "Variance bake has no normal map to read: the set's _n is only a DDS ({}), and a DDS normal can't supply the bake to another texture",
            f.path.display()
        );
        note(j, Code::SetCompanionDds, msg, Some(&f.path));
        return;
    }
    match sibling_outside(&j.input, is_normal_suffix, outside, cx.aliases) {
        Some((p, true)) => {
            let msg = format!(
                "Variance bake has no normal map to read: the set's _n is only a DDS ({}) and is not in this batch",
                p.display()
            );
            note(j, Code::SetCompanionDds, msg, Some(&p));
        }
        // A companion on disk outside the batch is not reported (Note FM21).
        Some((_, false)) => {}
        None => note(j, Code::SetMissingCompanion, NO_NORMAL.into(), None),
    }
}

/// `SET-MISSING-COMPANION`'s text for a roughness member with no `_n` at all.
pub const NO_NORMAL: &str = "Variance bake has no normal map to read: no _n in this set";

/// Why a roughness member whose set borrows the `_n` of set `owner` has nothing to bake from (DECISIONS Note R
/// M4-final-1): the owner has no usable normal job.
fn missing_borrowed_normal(cx: &BakeCtx, owner: &TextureSet, j: &mut ResolvedJob) {
    let file = member_file(cx, owner, InputKind::Image, is_normal_suffix)
        .or_else(|| member_file(cx, owner, InputKind::Dds, is_normal_suffix));
    let msg = match file {
        Some(f) => format!(
            "Variance bake has no normal map to read: the set's borrowed _n ({}) has no usable normal job",
            f.path.to_string_lossy().replace('\\', "/")
        ),
        None => "Variance bake has no normal map to read: the set's _n is borrowed from a set with no usable _n".into(),
    };
    note(
        j,
        Code::SetMissingCompanion,
        msg,
        file.map(|f| f.path.as_path()),
    );
}

/// Why the selected normal has no roughness member to bake into (DECISIONS R8, JS2).
fn missing_roughness(cx: &BakeCtx, set: &TextureSet, outside: &Outside, j: &mut ResolvedJob) {
    if let Some(f) = member_file(cx, set, InputKind::Dds, is_roughness_suffix) {
        let msg = format!(
            "the set's roughness member is only a DDS ({}), so there is no roughness bake. Supply the original image.",
            f.path.display()
        );
        note(j, Code::SetCompanionDds, msg, Some(&f.path));
        return;
    }
    match sibling_outside(&j.input, is_roughness_suffix, outside, cx.aliases) {
        Some((p, true)) => {
            let msg = format!(
                "the set's roughness member is only a DDS ({}) and is not in this batch, so there is no roughness bake. Supply the original image.",
                p.display()
            );
            note(j, Code::SetCompanionDds, msg, Some(&p));
        }
        // A companion on disk outside the batch is not reported (Note FM21).
        Some((_, false)) => {}
        None => note(
            j,
            Code::SetMissingCompanion,
            "no _rmaos or _rfaos in this set, so there is no roughness bake".into(),
            None,
        ),
    }
}

/// The job's size after its resize, its input sized by content (`load::image_size`, as Load reads it), not by
/// extension. A packed job starts from the common canvas its sources are enlarged to (Note FM30, FO5), as the run
/// does. `None` when the size cannot be read.
fn post_resize_dims(j: &ResolvedJob) -> Option<(u32, u32)> {
    #[cfg(feature = "test-hooks")]
    BAKE_HEADER_READS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let own = crate::load::image_size(&j.input).ok();
    crate::api::job_dims(j, own).map(|d| target_dims(d, &j.profile))
}

#[cfg(feature = "test-hooks")]
static BAKE_HEADER_READS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Test hook (`test-hooks` feature only): how many image headers bake planning has read in this process.
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub fn bake_header_reads() -> u64 {
    BAKE_HEADER_READS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Bake every member from the `_n` at `n`; the caller passes only members whose switch is on. Returns whether any member
/// bakes.
fn bake_set(jobs: &mut [ResolvedJob], n: usize, members: &[usize]) -> bool {
    if !decided(&jobs[n]) {
        let p = jobs[n].input.clone();
        let msg = format!(
            "Variance bake has no normal map to read: the set's _n ({}) is not decided yet",
            p.display()
        );
        for &m in members {
            note(
                &mut jobs[m],
                Code::SetMissingCompanion,
                msg.clone(),
                Some(&p),
            );
        }
        return false;
    }
    attach(jobs, n, members)
}

/// How one roughness member bakes its set's `_n` (spec §6.2–6.3), from the post-resize sizes.
#[derive(Debug, Clone, PartialEq)]
pub enum BakeDecision {
    /// Bake with this level shift ([`bake_shift`]).
    Bake { shift: i32 },
    /// Never, silently: the member is sRGB (R10).
    Never,
    /// The sizes do not pair: bake from the `_n` fitted to the member's size (Note HD2).
    Fit,
}

/// The bake rule for one `member` whose switch is on ([`Profile::bakes_variance`]); `ndims`/`mdims` are the `_n`'s and
/// the member's post-resize sizes.
pub fn decide_bake(ndims: (u32, u32), member: &Profile, mdims: (u32, u32)) -> BakeDecision {
    // DECISIONS R10: an sRGB member never bakes. `check_profile` raised TAG-CONTENT-MISMATCH for a roughness
    // member; an sRGB complex `_m` (Note CL40) is skipped with no code.
    if member.color.content == ColorContent::Srgb {
        return BakeDecision::Never;
    }
    match bake_shift(ndims, mdims) {
        Ok(shift) => BakeDecision::Bake { shift },
        Err(_) => BakeDecision::Fit,
    }
}

/// Attach a `BakeJob` from the `_n` at `n` to every member, fitted to the member's size when it does not pair.
/// Returns whether any member bakes. It reads an image header for the `_n` and for each member, so the caller passes only
/// members whose switch is on, and at least one.
fn attach(jobs: &mut [ResolvedJob], n: usize, members: &[usize]) -> bool {
    let nj = &jobs[n];
    // S-mips-7: both sizes are the post-resize ones Preprocess writes, and the fit takes the member's.
    let Some(ndims) = post_resize_dims(nj) else {
        return false;
    };
    // A group recipe's first source can be a scalar or a direction. Only
    // the normal image and the size it was fitted to shape this bake.
    let normal_profile = nj.profile.clone();
    let (normal, stamp, loose_canvas) = if let Some(pk) = &nj.pack {
        let x = normal_profile
            .subtype
            .info()
            .normal_pair()
            .unwrap_or([0, 1])[0];
        let crate::pack::ChannelSource::Source { path, .. } = &pk.channels[x] else {
            return false;
        };
        let stamp = pk
            .sources
            .iter()
            .find(|s| s.path == *path)
            .and_then(|s| s.stamp);
        (
            path.clone(),
            stamp,
            crate::api::job_dims(nj, crate::load::image_size(&nj.input).ok()),
        )
    } else {
        (nj.input.clone(), nj.source, None)
    };
    let mut any = false;
    for &m in members {
        let Some(mdims) = post_resize_dims(&jobs[m]) else {
            continue;
        };
        // Note HD5: mip 0 gains nothing (HD1), so a member with one level has nothing to bake.
        if crate::mips::level_count(mdims.0, mdims.1, &jobs[m].profile.mips.levels) == 1 {
            continue;
        }
        let (shift, fit) = match decide_bake(ndims, &jobs[m].profile, mdims) {
            BakeDecision::Never => continue,
            BakeDecision::Bake { shift } => (shift, None),
            BakeDecision::Fit => (0, Some(mdims)),
        };
        jobs[m].bake = Some(BakeJob {
            loose_canvas,
            normal: normal.clone(),
            normal_profile: normal_profile.clone(),
            fill: jobs[n].fill.clone(),
            shift,
            stamp,
            fit,
        });
        any = true;
    }
    any
}

/// A re-encoded DDS member (DECISIONS S6: it does not bake, as bakee or source); the `missing_*` notes then say so.
fn is_dds(j: &ResolvedJob) -> bool {
    j.pack.is_none()
        && j.input
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("dds"))
}

/// The roughness member's shader decides which of the owner's normal types it can bake, in priority order.
/// Advanced Skin treats a landscape normal as SHADER-EXTRA-MAP (NF-8).
fn own_normal(jobs: &[ResolvedJob], owner: &[usize], receiver: &[usize]) -> Option<usize> {
    use Subtype::{LandscapeNormal, Normal, PbrNormal};
    let shader = receiver
        .iter()
        .find_map(|&i| jobs[i].shader.as_ref())
        .filter(|p| p.bakes_any_tangent())
        .and_then(|p| p.shader.builtin());
    let types: &[Subtype] = match shader {
        Some(crate::shader::Shader::AdvancedSkin) => &[PbrNormal, Normal],
        Some(_) => &[PbrNormal, Normal, LandscapeNormal],
        None => &[PbrNormal],
    };
    types.iter().find_map(|&st| first_of(jobs, owner, st))
}

/// The set's first job of sub-type `st` by path that is not a DDS and did not fail.
fn first_of(jobs: &[ResolvedJob], idx: &[usize], st: Subtype) -> Option<usize> {
    idx.iter()
        .copied()
        .filter(|&i| {
            !is_dds(&jobs[i])
                && jobs[i].profile.subtype == st
                && !matches!(jobs[i].status, JobStatus::Error { .. })
        })
        .min_by(|&a, &b| jobs[a].input.cmp(&jobs[b].input))
}

/// A packed roughness output (`_rmaos`, `_rfaos`; Note PR4) that is (or will be) written, whatever its switch: also
/// one that is off is its `_n`'s companion.
fn is_roughness_member(j: &ResolvedJob) -> bool {
    !is_dds(j) && j.profile.subtype.info().packs_roughness() && writable(j)
}

/// Why a shared roughness has no `_n` to bake from. The text is built only for a note, so an off producer builds none.
enum NoSharedNormal<'a> {
    Unverified(&'a str),
    Different,
    NoUsers,
}

impl NoSharedNormal<'_> {
    fn text(&self) -> String {
        match self {
            Self::Unverified(user) => format!("The shared roughness skips the variance bake because {user} has no verified normal map for it."),
            Self::Different => "The shared roughness skips the variance bake because its sets use different normal maps.".into(),
            Self::NoUsers => "The shared roughness has no verified normal map for the variance bake.".into(),
        }
    }
}

/// Verify the effective slot image against the planner's normal priority for each receiving shader (JS2).
fn shared_normal<'a>(
    group: &'a crate::api::SharedRoughness,
    root: &Path,
    jobs: &[ResolvedJob],
    by_set: &BTreeMap<String, Vec<usize>>,
) -> Result<usize, NoSharedNormal<'a>> {
    let of = |id: &str| {
        by_set
            .get(&crate::sets::set_key(root, id))
            .map(Vec::as_slice)
    };
    let mut common = None;
    for (user, slot) in &group.users {
        let normal = slot.as_ref().and_then(|(owner, path)| {
            let n = own_normal(jobs, of(owner)?, of(user)?)?;
            (decided(&jobs[n]) && jobs[n].input == *path).then_some(n)
        });
        let Some(n) = normal else {
            return Err(NoSharedNormal::Unverified(user));
        };
        if common.is_some_and(|first| first != n) {
            return Err(NoSharedNormal::Different);
        }
        common = Some(n);
    }
    common.ok_or(NoSharedNormal::NoUsers)
}

/// Job indices per set key. Both bake passes read it, and neither changes a job's set key or the job order.
pub(crate) fn jobs_by_set(jobs: &[ResolvedJob]) -> BTreeMap<String, Vec<usize>> {
    #[cfg(feature = "test-hooks")]
    JOB_INDEX_BUILDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut by_set: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, j) in jobs.iter().enumerate() {
        if j.offer.extra.is_some() {
            continue;
        }
        by_set.entry(j.set_key.clone()).or_default().push(i);
    }
    by_set
}

#[cfg(feature = "test-hooks")]
static JOB_INDEX_BUILDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Test hook (`test-hooks` feature only): how many job-by-set indexes bake planning has built in this process.
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub fn job_index_builds() -> u64 {
    JOB_INDEX_BUILDS.load(std::sync::atomic::Ordering::Relaxed)
}

// Only the built-in shaders define Skyrim companions. A file-defined group
// can still supply a normal to a file-defined map.
fn group(jobs: &[ResolvedJob], idx: &[usize]) -> bool {
    idx.first()
        .and_then(|&i| jobs[i].shader.as_ref())
        .is_some_and(|p| p.shader.builtin().is_none())
}

fn file_bakes(jobs: &mut [ResolvedJob], idx: &[usize], lent: &mut BTreeSet<usize>) -> bool {
    let mut source = None;
    let mut any = false;
    for &m in idx {
        let p = &jobs[m].profile;
        if !p.subtype.is_custom() || !p.bakes_variance() || !writable(&jobs[m]) || is_dds(&jobs[m])
        {
            continue;
        }
        if p.subtype.info().self_bakes() {
            any = true;
            continue;
        }
        let source = *source.get_or_insert_with(|| {
            let mut normals = idx
                .iter()
                .copied()
                .filter(|&i| decided(&jobs[i]) && !is_dds(&jobs[i]))
                .flat_map(|i| {
                    std::iter::repeat_n(i, jobs[i].profile.subtype.info().normal_count())
                });
            match (normals.next(), normals.next()) {
                (Some(n), None) => Ok(n),
                (None, _) => Err("no normal map"),
                _ => Err("several normal maps"),
            }
        });
        let why = match source {
            Ok(n) => {
                if bake_set(jobs, n, &[m]) {
                    lent.insert(n);
                    any = true;
                }
                continue;
            }
            Err(why) => why,
        };
        note(
            &mut jobs[m],
            Code::SetMissingCompanion,
            format!("Skipped variance bake because this set has {why}. Use a single normal slot."),
            None,
        );
    }
    any
}

/// Decide every set's bake (spec §6.2–6.3). Attaches `ResolvedJob::bake` to each roughness member whose switch is on
/// (Note PU) and that has a normal to bake, and appends the `SET-*` codes to the jobs they concern. Returns the keys of
/// the sets that bake (`set_resolved.bake`).
pub(crate) fn plan_bakes(
    cx: &BakeCtx,
    jobs: &mut [ResolvedJob],
    by_set: &BTreeMap<String, Vec<usize>>,
) -> BTreeSet<String> {
    let outside = Outside {
        batch: cx.files.iter().map(|f| f.path.clone()).collect(),
        dirs: Default::default(),
    };
    let mut baking = BTreeSet::new();
    let of = |key: &str| by_set.get(key).map_or(&[][..], Vec::as_slice);
    // A normal used by a borrower's roughness, or verified for a shared output below, has a companion (M4-final-1, LE).
    let mut lent: BTreeSet<usize> = cx
        .borrowed
        .iter()
        .filter(|(b, _)| of(b).iter().any(|&i| is_roughness_member(&jobs[i])))
        .filter_map(|(b, o)| own_normal(jobs, of(o), of(b)))
        .collect();
    // A shared output has only one DDS mip chain. Decide it once on its producer (Note LE).
    let mut shared = cx.shared.clone();
    for group in cx.groups {
        if cx.target != Target::Cs {
            break;
        }
        let key = |id: &str| crate::sets::set_key(cx.output_root, id);
        let producer = key(&group.producer);
        let Some(&m) = of(&producer).iter().find(|&&i| {
            let j = &jobs[i];
            j.profile.subtype.info().packs_roughness()
                && j.profile.subtype == group.subtype
                && j.pack.is_none().then_some(&j.input) == group.source.as_ref()
        }) else {
            continue;
        };
        shared.insert(producer.clone());
        shared.extend(group.users.keys().map(|id| key(id)));
        // An errored producer, or a DDS (S6), keeps R7 suppression for every user even though it cannot bake.
        if !writable(&jobs[m])
            || is_dds(&jobs[m])
            || cx.shared.contains(&producer)
            || group.users.keys().any(|id| cx.shared.contains(&key(id)))
        {
            continue;
        }
        let on = jobs[m].profile.bakes_variance();
        match shared_normal(group, cx.output_root, jobs, by_set) {
            Ok(n) => {
                // Lent whether the producer bakes or not: a lender reached only here would be told it has no roughness.
                lent.insert(n);
                if on && bake_set(jobs, n, &[m]) {
                    baking.insert(producer);
                }
            }
            Err(why) if on => note(
                &mut jobs[m],
                Code::SetSharedRoughnessNormal,
                why.text(),
                None,
            ),
            Err(_) => {}
        }
    }
    // Extras can read the base normal but never supply a shader companion
    // or suppress a missing-map warning on the normal.
    for m in 0..jobs.len() {
        let j = &jobs[m];
        if j.offer.extra.is_none() || !j.profile.bakes_variance() || !writable(j) || is_dds(j) {
            continue;
        }
        let key = &j.set_key;
        if j.profile.subtype.info().self_bakes() {
            baking.insert(key.clone());
        } else if let Some(n) = of(key).iter().copied().find(|&i| {
            jobs[i].profile.subtype.is_base_normal() && decided(&jobs[i]) && !is_dds(&jobs[i])
        }) {
            if bake_set(jobs, n, &[m]) {
                baking.insert(jobs[m].set_key.clone());
            }
        } else {
            note(
                &mut jobs[m],
                Code::SetMissingCompanion,
                NO_NORMAL.into(),
                None,
            );
        }
    }
    for set in cx.sets {
        let idx = of(&set.key);
        if file_bakes(jobs, idx, &mut lent) {
            baking.insert(set.key.clone());
        }
        if group(jobs, idx) {
            continue;
        }
        // Spec §10 SET-MISSING-COMPANION, the two triggers that are not about the bake (any target).
        for &i in idx {
            let lacking = match jobs[i].profile.subtype {
                // Trace-debug #32 (Note BQ): the eye shader re-types an eye's `_n` to msn, and eyes have no `_s`.
                Subtype::Msn
                    if !set.suffixes.contains("s")
                        && jobs[i]
                            .shader
                            .as_ref()
                            .is_none_or(|p| p.shader != crate::shader::Shader::Eye) =>
                {
                    Some("_msn without an _s (specular) in its set")
                }
                Subtype::Flow if !set.suffixes.contains("n") => {
                    Some("_flow without an _n in its set")
                }
                _ => None,
            };
            // An unavailable sub-type (CFG-UNAVAILABLE) raises nothing else (pre-flight drift 1, controller ruling).
            let unavailable = jobs[i]
                .warnings
                .iter()
                .any(|w| w.code == Code::CfgUnavailable);
            if let (Some(m), true) = (lacking, writable(&jobs[i]) && !unavailable) {
                note(&mut jobs[i], Code::SetMissingCompanion, m.into(), None);
            }
        }
        if cx.target != Target::Cs {
            continue;
        }
        let shared = shared.contains(&set.key);
        // A borrowed Normal slot (GUI) stands in for the set's own `_n` (DECISIONS Note R M4-final-1).
        let owner = cx.borrowed.get(&set.key);
        let normal = own_normal(jobs, owner.map_or(idx, |o| of(o)), idx);
        let mut members: Vec<usize> = idx
            .iter()
            .copied()
            .filter(|&i| is_roughness_member(&jobs[i]))
            .collect();
        let companion = !members.is_empty();
        members.retain(|&i| jobs[i].profile.bakes_variance());
        match (normal, companion) {
            (None, false) => {}
            // Shared slots were handled once on their producer (Note LE).
            _ if shared => {}
            (_, true) if members.is_empty() => {}
            (None, true) => match owner.and_then(|o| cx.sets.iter().find(|s| &s.key == o)) {
                Some(os) => {
                    for &m in &members {
                        missing_borrowed_normal(cx, os, &mut jobs[m]);
                    }
                }
                None => {
                    for &m in &members {
                        missing_normal(cx, set, &outside, &mut jobs[m]);
                    }
                }
            },
            (Some(n), false) => {
                if owner.is_none() && !lent.contains(&n) {
                    missing_roughness(cx, set, &outside, &mut jobs[n]);
                }
            }
            (Some(n), true) => {
                if bake_set(jobs, n, &members) {
                    baking.insert(set.key.clone());
                }
            }
        }
    }
    baking
}

/// The gloss bake (DECISIONS Note CL40), any target: the footprint variance of the set's `normal` goes into the gloss (G)
/// of each writable, non-DDS `complex_material` job of the set whose switch is on (Note PU; off by default), a packed one
/// included. Sizes follow `bake_shift`, or a fit to the `_m`'s size when they do not pair (as `bake_set`). An
/// undecided `_n` bakes nothing, silently; a derived CM `_m` (Track A) has no `_n` in its plan, so it never bakes.
/// A borrowed Normal slot is not followed. Returns the keys of the sets that bake (`set_resolved.bake`).
pub(crate) fn plan_gloss_bakes(
    cx: &BakeCtx,
    jobs: &mut [ResolvedJob],
    by_set: &BTreeMap<String, Vec<usize>>,
) -> BTreeSet<String> {
    let mut baking = BTreeSet::new();
    for set in cx.sets {
        let Some(idx) = by_set.get(&set.key) else {
            continue;
        };
        if group(jobs, idx) {
            continue;
        }
        let Some(n) = first_of(jobs, idx, Subtype::Normal) else {
            continue;
        };
        if !decided(&jobs[n]) {
            continue;
        }
        let members: Vec<usize> = idx
            .iter()
            .copied()
            .filter(|&i| {
                !is_dds(&jobs[i])
                    && jobs[i].profile.subtype.is_complex_material()
                    && writable(&jobs[i])
                    && jobs[i].profile.bakes_variance()
            })
            .collect();
        if !members.is_empty() && attach(jobs, n, &members) {
            baking.insert(set.key.clone());
        }
    }
    baking
}
