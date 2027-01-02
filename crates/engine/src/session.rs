//! A GUI session over the engine (M3a spec §4.4, §4.5): an `Engine`, the encoders initialised once with the
//! session's BC1 model, and an `AnalysisCache` so re-planning after an edit or a target change reloads only what
//! changed.
use crate::analyse::{code8, AnalyseHints, Analysis};
use crate::analysis_store::AnalysisStore;
use crate::api::{
    lock, unmatched_key_line, BatchRequest, BatchSummary, CancelToken, Engine, EngineError, Plan,
    Stopped,
};
use crate::codes::Warning;
use crate::config::{Category, Format, Profile, RawMap};
use crate::dds::{dds_bytes, read_dds};
use crate::decode::{decode_level, Decoded};
use crate::events::{NullSink, Reporter, Stage};
use crate::helper::FillJob;
use crate::image::{Rgba32F, SourceInfo};
use crate::manifest::sha256_json;
use crate::ops::{hdr_display, linear_to_srgb, Domain, HdrDisplay};
use crate::pack::PackJob;
use crate::pipeline::{dds_desc, encode_levels, prepare, FileError, FileTracker, Keep};
use crate::policy::{content_from_layer, ResolvedJob, SourceStamp};
use crate::quantize::stored_rgb;
use crate::skeleton::Skeleton;
use crate::sources::Sources;
use crate::validate::{validate_with_edges, ValidationInput, ValidationSummary};
use rayon::prelude::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Largest side of a thumbnail (DECISIONS AV2: 128, a 64 KiB RGBA8 tile per file; grid tiles are 64-192 pt).
pub const THUMB_MAX: u32 = 128;

/// A display-ready RGBA8 thumbnail (straight alpha).
#[derive(Debug, Clone, PartialEq)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Box-downscale `img` so its larger side is at most `THUMB_MAX`. A float source holds linear radiance, so its
/// RGB is tone-mapped (`x / (1 + x)`) and sRGB-encoded; any other source is shown as stored, clamped to [0, 1].
pub fn make_thumbnail(img: &Rgba32F, info: &SourceInfo) -> Thumbnail {
    let step = img.width.max(img.height).div_ceil(THUMB_MAX).max(1);
    let (w, h) = (img.width.div_ceil(step), img.height.div_ceil(step));
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for ty in 0..h {
        for tx in 0..w {
            let mut acc = [0f32; 4];
            let mut n = 0f32;
            for y in ty * step..((ty + 1) * step).min(img.height) {
                for x in tx * step..((tx + 1) * step).min(img.width) {
                    let p = img.px[(y * img.width + x) as usize];
                    for c in 0..4 {
                        acc[c] += if p[c].is_finite() { p[c] } else { 0.0 };
                    }
                    n += 1.0;
                }
            }
            for (c, a) in acc.iter().enumerate() {
                let v = a / n;
                let v = if info.is_float && c < 3 {
                    linear_to_srgb(v.max(0.0) / (1.0 + v.max(0.0)))
                } else {
                    v
                };
                rgba.push(code8(v));
            }
        }
    }
    Thumbnail {
        width: w,
        height: h,
        rgba,
    }
}

#[derive(Clone)]
struct FileEntry {
    stamp: SourceStamp,
    hints: AnalyseHints,
    analysis: Analysis,
    info: SourceInfo,
    thumb: Option<Arc<Thumbnail>>,
}

/// A packed image's cached analysis, with what `finish_recipe` needs besides it.
#[derive(Clone)]
pub(crate) struct PackEntry {
    pub analysis: Analysis,
    pub info: SourceInfo,
    pub non_gray: Vec<PathBuf>,
    pub ignored_alpha: Vec<PathBuf>,
    pub thumb: Option<Arc<Thumbnail>>,
    /// The hints it was analysed with: another set is another entry (Note DZ).
    pub hints: AnalyseHints,
}

/// Each source's analysis (keyed by path, valid while its size and mtime match) and each packed image's analysis
/// (keyed by `pack_key`, which includes every source's stamp).
#[derive(Default)]
pub struct AnalysisCache {
    /// Whether to build a thumbnail beside each analysis. Off by default, so the throwaway cache `Engine::plan`
    /// uses (the CLI) never pays for a downscale; `Session::new` turns it on.
    pub thumbnails: bool,
    /// Whether each analysis carries the artist check stats (DECISIONS Note CL). Off by default like `thumbnails`,
    /// so the CLI computes none; `Session::new` turns it on.
    pub checks: bool,
    /// The on-disk store behind the maps below (Note DZ); `None` unless [`Session::with_disk_cache`] turned it on.
    pub disk: Option<AnalysisStore>,
    /// Test observer for plans made on this session, including the opening plan and Also phases.
    #[cfg(feature = "test-hooks")]
    pub plan_requests: std::sync::OnceLock<std::sync::mpsc::Sender<BatchRequest>>,
    files: Mutex<HashMap<PathBuf, FileEntry>>,
    packs: Mutex<HashMap<String, PackEntry>>,
    loads: AtomicU64,
    #[cfg(feature = "test-hooks")]
    pub colour_trials: AtomicU64,
    /// Simulate an edit or cancellation between analysis and a colour trial's read.
    #[cfg(feature = "test-hooks")]
    pub before_colour_reload: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>>,
}

/// The key of a packed image: everything that shapes it, including each source's stamp. `None` when the job cannot
/// be serialised.
pub fn pack_key(pk: &PackJob) -> Option<String> {
    sha256_json(pk).ok()
}

/// The key the pass-2 pack cache uses, or `None` when the image must not be cached: the key is unavailable, or a
/// source has no stamp (it could not be read when the job was planned), so nothing says when it changed.
pub fn pack_cache_key(pk: &PackJob) -> Option<String> {
    pk.sources
        .iter()
        .all(|s| s.stamp.is_some())
        .then(|| pack_key(pk))
        .flatten()
}

/// The key of a filled target's analysis (Note FM31): the target and the helper with their stamps, the fill's own
/// settings, and what of `p` shapes the filled image: the EXR straight-alpha setting the target was loaded under, and
/// the `mips.edge` setting, sub-type and mesh evidence its enlarge resolves its edges from (Note NS17; the setting,
/// not the resolved edges, since the key is built before any image loads). `None` when either file has no stamp.
pub fn fill_cache_key(
    target: &Path,
    target_stamp: Option<SourceStamp>,
    fill: &FillJob,
    p: &Profile,
) -> Option<String> {
    let stamps = (target_stamp?, fill.source.stamp?);
    sha256_json(&(target, stamps, fill, fill_shape(p, fill.source.role)))
        .ok()
        .map(|k| format!("fill:{k}"))
}

/// What of `p` shapes the image a helper of `role` fills ([`fill_cache_key`]); the plan loads again when it changes. A
/// hair flow (Note PP) always makes the packed type, read as stored, so the plain normal's profile gives the packed
/// one's key and a warm re-plan hits the cache. Only it reads `channels.reconstruct_z`.
// shortcut: a different `mips.edge` on the two types costs two loads per re-plan; keep both keys if a real project does
// that.
pub(crate) fn fill_shape(
    p: &Profile,
    role: RawMap,
) -> (
    bool,
    crate::config::MipEdge,
    crate::config::Subtype,
    Option<crate::edge_evidence::EdgeEvidence>,
    bool,
) {
    let (straight, subtype, rebuild_z) = if role == RawMap::HairFlow {
        let packed = crate::config::Subtype::HairNormalFlow;
        (true, packed, p.channels.reconstruct_z)
    } else {
        (p.alpha.exr_straight, p.subtype, false)
    };
    (straight, p.mips.edge, subtype, p.edge_evidence, rebuild_z)
}

impl AnalysisCache {
    /// Note PX: an empty cache that makes the same analyses and never touches the disk. No thumbnail: nobody sees it.
    pub(crate) fn in_memory(&self) -> AnalysisCache {
        AnalysisCache {
            checks: self.checks,
            ..Default::default()
        }
    }
    /// Images decoded so far (a packed image counts each of its sources).
    pub fn loads(&self) -> u64 {
        self.loads.load(Ordering::Relaxed)
    }
    pub(crate) fn count_loads(&self, n: u64) {
        self.loads.fetch_add(n, Ordering::Relaxed);
    }
    /// The thumbnail of `img` when this cache makes them.
    pub(crate) fn make_thumb(&self, img: &Rgba32F, info: &SourceInfo) -> Option<Arc<Thumbnail>> {
        self.thumbnails.then(|| Arc::new(make_thumbnail(img, info)))
    }
    /// The pixel size of the source analysed at `path` (with any hints) while its size and mtime still match `stamp`;
    /// no file is read. Memory only: a caller without the plan's hints, like the GUI's output sizes, asks here.
    pub fn dims(&self, path: &Path, stamp: SourceStamp) -> Option<(u32, u32)> {
        lock(&self.files)
            .get(path)
            .filter(|e| e.stamp == stamp)
            .map(|e| (e.analysis.width, e.analysis.height))
    }
    /// The memory map's entry for `path` while its stamp and hints match.
    pub(crate) fn file_in_memory(
        &self,
        path: &Path,
        stamp: SourceStamp,
        hints: AnalyseHints,
    ) -> Option<(Analysis, SourceInfo)> {
        visit!(CacheProbes, 1);
        lock(&self.files)
            .get(path)
            .filter(|e| e.stamp == stamp && e.hints == hints)
            .map(|e| (e.analysis.clone(), e.info))
    }
    /// Memory first; on a miss the disk, whose hit fills memory. A disk entry without the thumbnail this cache
    /// wants is a miss.
    pub(crate) fn file(
        &self,
        path: &Path,
        stamp: SourceStamp,
        hints: AnalyseHints,
    ) -> Option<(Analysis, SourceInfo)> {
        let hit = self.file_in_memory(path, stamp, hints);
        if hit.is_some() {
            return hit;
        }
        let disk = self.disk.as_ref()?;
        visit!(CacheDiskGets, 1);
        let (analysis, info, thumb) = disk.get_file(path, stamp, hints)?;
        if self.thumbnails && thumb.is_none() {
            return None;
        }
        let out = (analysis.clone(), info);
        lock(&self.files).insert(
            path.to_path_buf(),
            FileEntry {
                stamp,
                hints,
                analysis,
                info,
                thumb,
            },
        );
        Some(out)
    }
    pub(crate) fn put_file(
        &self,
        path: &Path,
        stamp: SourceStamp,
        hints: AnalyseHints,
        analysis: Analysis,
        info: SourceInfo,
        thumb: Option<Arc<Thumbnail>>,
    ) {
        if let Some(d) = &self.disk {
            d.put_file(path, stamp, hints, &analysis, info, thumb.as_deref());
        }
        lock(&self.files).insert(
            path.to_path_buf(),
            FileEntry {
                stamp,
                hints,
                analysis,
                info,
                thumb,
            },
        );
    }
    pub(crate) fn pack(&self, key: &str, hints: AnalyseHints) -> Option<PackEntry> {
        let hit = lock(&self.packs)
            .get(key)
            .filter(|e| e.hints == hints)
            .cloned();
        if hit.is_some() {
            return hit;
        }
        let e = self.disk.as_ref()?.get_pack(key, hints)?;
        if self.thumbnails && e.thumb.is_none() {
            return None;
        }
        lock(&self.packs).insert(key.to_string(), e.clone());
        Some(e)
    }
    pub(crate) fn packs_empty(&self) -> bool {
        lock(&self.packs).is_empty()
    }
    /// A filled target's analysis (see [`fill_cache_key`]), kept in the pack map; memory only, because the disk
    /// store's version pin does not run the fill.
    pub(crate) fn fill(&self, key: &str, hints: AnalyseHints) -> Option<(Analysis, SourceInfo)> {
        lock(&self.packs)
            .get(key)
            .filter(|e| e.hints == hints)
            .map(|e| (e.analysis.clone(), e.info))
    }
    pub(crate) fn put_fill(
        &self,
        key: String,
        hints: AnalyseHints,
        analysis: Analysis,
        info: SourceInfo,
        thumb: Option<Arc<Thumbnail>>,
    ) {
        let e = PackEntry {
            analysis,
            info,
            non_gray: vec![],
            ignored_alpha: vec![],
            thumb,
            hints,
        };
        lock(&self.packs).insert(key, e);
    }
    pub(crate) fn put_pack(&self, key: String, e: PackEntry) {
        if let Some(d) = &self.disk {
            d.put_pack(&key, e.hints, &e);
        }
        lock(&self.packs).insert(key, e);
    }
    /// Audit 8 (Note Y7): keep only what this plan can use. Files outside its inputs go; packs go only after an
    /// uncancelled plan (the caller checks), which saw everything it needs.
    pub(crate) fn retain_plan(&self, plan: &Plan) {
        let roots = &plan.request.inputs;
        lock(&self.files).retain(|p, _| roots.iter().any(|r| p.starts_with(r)));
        let keep: std::collections::HashSet<String> = plan
            .jobs
            .iter()
            .filter_map(|j| j.pack.as_ref())
            .filter_map(pack_cache_key)
            .chain(plan.jobs.iter().filter_map(|j| {
                let fill = j.fill.as_ref()?;
                fill_cache_key(&j.input, j.source, fill, &j.profile)
            }))
            .collect();
        lock(&self.packs).retain(|k, _| keep.contains(k));
    }
    /// The source file's thumbnail, if the cache holds one.
    pub fn thumbnail_of(&self, path: &Path) -> Option<Arc<Thumbnail>> {
        lock(&self.files).get(path).and_then(|e| e.thumb.clone())
    }
    /// The analysis of the source file itself, if the cache holds one made with its size and mtime at `stamp`: for a
    /// filled job, of the target without its helper.
    pub fn analysis_of(&self, path: &Path, stamp: SourceStamp) -> Option<Analysis> {
        lock(&self.files)
            .get(path)
            .filter(|e| e.stamp == stamp)
            .map(|e| e.analysis.clone())
    }
    /// The job's thumbnail: the filled image's for a filled job (Note NW4), its packed image's for a packed job, else
    /// its source's.
    pub fn thumbnail(&self, job: &ResolvedJob) -> Option<Arc<Thumbnail>> {
        if let Some(fill) = &job.fill {
            let key = fill_cache_key(&job.input, job.source, fill, &job.profile)?;
            return lock(&self.packs).get(&key).and_then(|e| e.thumb.clone());
        }
        match &job.pack {
            Some(pk) => {
                let key = pack_cache_key(pk)?;
                lock(&self.packs).get(&key).and_then(|e| e.thumb.clone())
            }
            None => self.thumbnail_of(&job.input),
        }
    }
    /// The job's analysis: its packed image's for a packed job, else its source's. Like [`Self::thumbnail`], it
    /// ignores stamps. `None` for a derived job: its image is never cached, and its input's analysis is the
    /// albedo's, not its own (preflight P25). A filled job's is the filled image's (FM31's cache entry), `None` when
    /// that entry is missing: never the analysis of the unfilled source.
    pub fn analysis(&self, job: &ResolvedJob) -> Option<Analysis> {
        self.read_facts(job, |a, _| a.clone())
    }
    /// The job's source facts (bit depth, alpha channel, float), by the same three-way branch as
    /// [`Self::analysis`]: `None` for a derived job, the filled image's for a filled job, the packed image's for a
    /// packed job. The GUI's BC6H lock reads them (Note NC5).
    pub fn source_info(&self, job: &ResolvedJob) -> Option<SourceInfo> {
        self.read_facts(job, |_, i| *i)
    }
    /// `read` on the job's cached analysis and source facts, found by the branch [`Self::analysis`] describes.
    fn read_facts<R>(
        &self,
        job: &ResolvedJob,
        read: impl FnOnce(&Analysis, &SourceInfo) -> R,
    ) -> Option<R> {
        if job.derive.is_some() {
            return None;
        }
        if let Some(fill) = &job.fill {
            let key = fill_cache_key(&job.input, job.source, fill, &job.profile)?;
            return lock(&self.packs)
                .get(&key)
                .map(|e| read(&e.analysis, &e.info));
        }
        match &job.pack {
            Some(pk) => {
                let key = pack_cache_key(pk)?;
                lock(&self.packs)
                    .get(&key)
                    .map(|e| read(&e.analysis, &e.info))
            }
            None => lock(&self.files).get(&job.input).map(|e| {
                // A rule can decide the type after analysis. Never show another
                // layout's curl for the same file (for example an _n now in AG).
                if e.hints.curl && e.hints.normal_ag != job.profile.subtype.info().normal_ag() {
                    let mut a = e.analysis.clone();
                    if let Some(checks) = &mut a.checks {
                        checks.curl = None;
                    }
                    read(&a, &e.info)
                } else {
                    read(&e.analysis, &e.info)
                }
            }),
        }
    }
}

/// [`Session::replan_sets`]'s result: the jobs, skipped and failed files, helpers and events of the `scope` sets
/// only (set keys).
pub struct PartialPlan {
    pub plan: Plan,
    pub scope: std::collections::BTreeSet<String>,
}

impl std::fmt::Debug for PartialPlan {
    // `Plan` has no `Debug`: its size is enough to tell partials apart.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PartialPlan")
            .field("scope", &self.scope)
            .field("jobs", &self.plan.jobs.len())
            .field("skipped", &self.plan.skipped.len())
            .field("failed", &self.plan.failed.len())
            .finish_non_exhaustive()
    }
}

/// Why [`Session::replan_sets`] gave no partial plan.
#[derive(Debug)]
pub enum Partial {
    /// A `crate::skeleton` reason: the caller plans in full.
    NeedsFull(&'static str),
    Err(EngineError),
}

impl std::fmt::Display for Partial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Partial::NeedsFull(why) => write!(f, "needs a full plan: {why}"),
            Partial::Err(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for Partial {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Partial::NeedsFull(_) => None,
            Partial::Err(e) => Some(e),
        }
    }
}

/// An engine for one GUI window: encoders initialised once (their tables are process-global, spec §4.6).
pub struct Session {
    engine: Engine,
    cache: AnalysisCache,
    /// The last uncancelled full plan's skeleton (fast re-plan), replaced wholesale by the next one.
    skeleton: Mutex<Option<Arc<Skeleton>>>,
    /// `SDC_PROFILE`'s folder (`set_profile_out`).
    profile_out: Option<PathBuf>,
}

impl Session {
    pub fn new() -> Result<Session, EngineError> {
        encoders_sys::init();
        Ok(Session {
            engine: Engine::new()?,
            cache: AnalysisCache {
                thumbnails: true,
                checks: true,
                ..Default::default()
            },
            skeleton: Mutex::new(None),
            profile_out: None,
        })
    }
    /// Keep analyses in `dir` between sessions (Note DZ), first pruning it to `max_bytes` (Note HV2: the caller's
    /// limit; the GUI's is a setting).
    pub fn with_disk_cache(mut self, dir: PathBuf, max_bytes: u64) -> Session {
        let store = AnalysisStore::new(dir);
        store.prune(max_bytes);
        self.cache.disk = Some(store);
        self
    }
    pub fn engine(&self) -> &Engine {
        &self.engine
    }
    pub fn cache(&self) -> &AnalysisCache {
        &self.cache
    }
    /// `Engine::plan` through the cache. Leaves the skeleton (and the cache's trim) alone.
    pub fn plan(
        &self,
        req: BatchRequest,
        rep: &Reporter,
        cancel: &CancelToken,
    ) -> Result<Plan, EngineError> {
        Ok(self.engine.plan_full(&req, rep, cancel, &self.cache)?.0)
    }

    /// `plan` that also replaces the session's skeleton when it is not cancelled (Note FL3). Only the GUI's edit
    /// plans call it, each on a token the next edit's plan cancels before it starts: an export plans on its own
    /// token, which no re-plan cancels, so its skeleton could land after a newer edit's plan.
    pub fn plan_and_keep(
        &self,
        req: BatchRequest,
        rep: &Reporter,
        cancel: &CancelToken,
    ) -> Result<Plan, EngineError> {
        let (plan, prepared, pbr, f) = self.engine.plan_full(&req, rep, cancel, &self.cache)?;
        self.keep_skeleton(&plan, prepared, &pbr, &f, cancel);
        Ok(plan)
    }

    /// Store a finished full plan's skeleton (and trim the cache to it) unless the plan was cancelled: it saw only
    /// part of its folder, or a newer plan superseded it. The skeleton is built outside the lock; the token is read
    /// again under it, so a superseded plan that finished late never overwrites (or trims for) the newer plan (the
    /// caller cancels the old token before it starts the new plan, as the GUI's `replan` does).
    fn keep_skeleton(
        &self,
        plan: &Plan,
        prepared: crate::api::Prepared,
        pbr: &std::collections::BTreeSet<String>,
        f: &std::collections::BTreeSet<String>,
        cancel: &CancelToken,
    ) {
        if !plan.cancelled.is_empty() || cancel.is_cancelled() {
            return;
        }
        let skeleton = Arc::new(Skeleton::new(prepared, plan, pbr, f));
        let mut slot = lock(&self.skeleton);
        if !cancel.is_cancelled() {
            self.cache.retain_plan(plan);
            *slot = Some(skeleton);
        }
    }

    /// The skeleton of the last uncancelled full plan, if any.
    pub fn skeleton(&self) -> Option<Arc<Skeleton>> {
        lock(&self.skeleton).clone()
    }

    /// Fast re-plan (R2 §4): the plan of only the sets that `changed` reaches, on the last full plan's skeleton.
    /// `changed` holds the current entry (`None`: removed) of every `[files]` key changed since that plan; `req` is the
    /// current request, which must differ from the skeleton's in `[files]` only. Neither the skeleton nor the cache's
    /// contents are replaced. `Err(Partial::NeedsFull)`: plan in full instead (also when `cancel` stopped it, or when
    /// its outputs meet another writer's).
    pub fn replan_sets(
        &self,
        req: &BatchRequest,
        changed: &[(String, Option<toml::Table>)],
        rep: &Reporter,
        cancel: &CancelToken,
    ) -> Result<PartialPlan, Partial> {
        self.replan_sets_on(self.skeleton().as_deref(), req, changed, rep, cancel)
    }

    /// `replan_sets` on `skeleton`, which the caller read from `Self::skeleton` when the edit was made. A partial that
    /// reads the skeleton only when its thread starts can find the one its own edit's full plan stored meanwhile, and
    /// then sees no change to plan in full for.
    pub fn replan_sets_on(
        &self,
        skeleton: Option<&Skeleton>,
        req: &BatchRequest,
        changed: &[(String, Option<toml::Table>)],
        rep: &Reporter,
        cancel: &CancelToken,
    ) -> Result<PartialPlan, Partial> {
        use crate::skeleton::{CANCELLED, DERIVE, OPEN_CHOICE, WRITER_CLASH};
        if req.derive.is_some() {
            return Err(Partial::NeedsFull(DERIVE));
        }
        if crate::api::has_open_choice(req) {
            return Err(Partial::NeedsFull(OPEN_CHOICE));
        }
        let sig = req.sig_without_files();
        let (mut skel, hit) =
            Skeleton::patch_sig(skeleton, sig, changed).map_err(|e| Partial::NeedsFull(e.0))?;
        let local = crate::target_file::CommandTargets::default();
        let snapshot = req
            .command_targets
            .as_deref()
            .unwrap_or(&local)
            .load(req.targets_dir.as_deref());
        if snapshot.types != skel.prepared.registry.types {
            return Err(Partial::NeedsFull("the types folder changed"));
        }
        if let Some(old) = &skel.prepared.rules {
            if !matches!(snapshot.choose(&old.id), Ok(crate::target_file::Chosen::Custom(now)) if now == *old)
            {
                return Err(Partial::NeedsFull("the target file changed"));
            }
        }
        (skel.prepared.req.project_skips).clone_from(&req.project_skips);
        let scope = skel.scope(&hit);
        if scope.iter().any(|k| skel.clash_sets.contains(k)) {
            return Err(Partial::NeedsFull(WRITER_CLASH));
        }
        let (plan, ..) = self
            .engine
            .plan_sets(&skel.prepared, Some(&scope), rep, cancel, &self.cache)
            .map_err(Partial::Err)?;
        if !plan.cancelled.is_empty() {
            return Err(Partial::NeedsFull(CANCELLED));
        }
        if skel.writer_clash(&scope, &plan) {
            return Err(Partial::NeedsFull(WRITER_CLASH));
        }
        Ok(PartialPlan { plan, scope })
    }
    pub fn run(
        &self,
        plan: Plan,
        rep: &Reporter,
        cancel: &CancelToken,
    ) -> Result<BatchSummary, EngineError> {
        self.engine.run(plan, rep, cancel)
    }

    /// Where `export` writes one stage-timing report per call (`SDC_PROFILE`); `None`: no recorder is created.
    pub fn set_profile_out(&mut self, dir: Option<PathBuf>) {
        self.profile_out = dir;
    }

    /// `plan` then `run`. With a profile folder set, a recorder goes on the request and its report is written after
    /// the run; a write error goes to stderr and the run's result is returned unchanged. A request that can't be planned
    /// writes nothing, no report either (Note PV).
    pub fn export(
        &self,
        req: BatchRequest,
        rep: &Reporter,
        cancel: &CancelToken,
    ) -> Result<BatchSummary, EngineError> {
        self.export_listed(req, rep, cancel)
            .map(|(summary, ..)| summary)
            .map_err(|s| s.error)
    }

    /// [`Self::export`] that also gives the lines `convert` prints for the plan (the helpers' skipped fills, the keys
    /// that match nothing, the notices), also for a run that stopped after its plan, with what it did not make (Note PX),
    /// and the DDS sources it found, for the files the caller writes after it (Note PX53).
    pub fn export_listed(
        &self,
        mut req: BatchRequest,
        rep: &Reporter,
        cancel: &CancelToken,
    ) -> Result<(BatchSummary, Vec<String>, Arc<Sources>), Stopped> {
        crate::api::refuse_plan_only(&req)?;
        let profiled = self.profile_out.as_deref().map(|dir| {
            let rec = crate::profile::Recorder::new();
            req.profile = Some(rec.clone());
            (dir, rec)
        });
        let plan = self.plan(req, rep, cancel)?;
        plan.check_export_types()?;
        plan.check_shown(cancel)?;
        let mut lines = crate::helper::report::skipped_lines(&plan.helpers);
        lines.extend(plan.unmatched_keys.iter().map(|k| unmatched_key_line(k)));
        lines.extend(plan.notices.iter().cloned());
        let sources = plan.sources.clone();
        let result = self.engine.run_listed(plan, rep, cancel);
        if let Some((dir, rec)) = profiled {
            rec.write_and_note(dir, &rep.batch, false);
        }
        match result {
            Ok(summary) => Ok((summary, lines, sources)),
            Err(stopped) => Err(Stopped { lines, ..stopped }),
        }
    }
    pub fn thumbnail(&self, job: &ResolvedJob) -> Option<Arc<Thumbnail>> {
        self.cache.thumbnail(job)
    }

    /// The float chain the encoder works on (M3a spec §6.2), in its working domain (linear light for sRGB colour,
    /// −1..1 for vectors), from the first mip within `max_size`. Nothing is encoded or written.
    /// Test/golden use; the GUI uses [`Self::preview_source_stored`] (DECISIONS AV5).
    #[doc(hidden)]
    pub fn preview_source(
        &self,
        job: &ResolvedJob,
        max_size: u32,
        cancel: &CancelToken,
    ) -> Result<SourcePreview, FileError> {
        let prep = prepare(
            job,
            cancel,
            &FileTracker::default(),
            Keep::SourceOnly { max_size, face: 0 },
        )?;
        Ok(SourcePreview {
            first_level: prep.first_level,
            dims: prep.dims,
            levels: prep.chain,
            display: None,
        })
    }

    /// The source side the preview shows (DECISIONS Note AQ): [`Self::preview_source`] in stored values, mapped as
    /// the encoder input is, so it compares with the decoded encode.
    pub fn preview_source_stored(
        &self,
        job: &ResolvedJob,
        max_size: u32,
        cancel: &CancelToken,
    ) -> Result<SourcePreview, FileError> {
        self.preview_source_face(job, 0, max_size, cancel)
    }

    /// [`Self::preview_source_stored`] for the GUI's source pane. A six-file cube shows its processed face `face`
    /// (+X -X +Y -Y +Z -Z), the image that fills that face's cell of the cross; a single-image cube shows its input
    /// image as a 2D item's source pane would (Note DT21). `face` is ignored for everything else.
    pub fn preview_source_face(
        &self,
        job: &ResolvedJob,
        face: usize,
        max_size: u32,
        cancel: &CancelToken,
    ) -> Result<SourcePreview, FileError> {
        let plain;
        let job = match &job.cube {
            Some(cj) if cj.sources.len() == 1 => {
                plain = ResolvedJob {
                    cube: None,
                    ..job.clone()
                };
                &plain
            }
            _ => job,
        };
        let prep = prepare(
            job,
            cancel,
            &FileTracker::default(),
            Keep::SourceOnly { max_size, face },
        )?;
        Ok(stored_source(
            prep.first_level,
            prep.dims,
            prep.chain,
            prep.domain,
            preview_display(job),
        ))
    }

    /// Source and encoded sides (M3a spec §4.5): every mip within `max_size`, byte-identical to the same mips of
    /// the DDS `run` writes, with the validation readouts of those mips (mip indices in the readouts count from
    /// the first mip kept; the checks that look at "mip 0" alpha or the BC6H peak read the first mip kept, with the
    /// peak measured on that same mip, so they describe the preview, not the export's mip 0). Nothing is written.
    pub fn preview(
        &self,
        job: &ResolvedJob,
        max_size: u32,
        cancel: &CancelToken,
    ) -> Result<PreviewResult, FileError> {
        self.preview_impl(job, max_size, cancel, true)
    }

    /// Preview the encoder's output for live edits, skipping any applicable RDO (Note LP).
    pub fn preview_without_rdo(
        &self,
        job: &ResolvedJob,
        max_size: u32,
        cancel: &CancelToken,
    ) -> Result<PreviewResult, FileError> {
        self.preview_impl(job, max_size, cancel, false)
    }

    fn preview_impl(
        &self,
        job: &ResolvedJob,
        max_size: u32,
        cancel: &CancelToken,
        rdo: bool,
    ) -> Result<PreviewResult, FileError> {
        if let Some(w) = job
            .warnings
            .iter()
            .find(|w| w.code == crate::codes::Code::FmtTargetForbids)
        {
            return Err(FileError::Failed(Stage::Resolve, w.message.clone()));
        }
        let rep = Reporter::new(Arc::new(NullSink), "preview");
        let p = &job.profile;
        let prep = prepare(
            job,
            cancel,
            &FileTracker::default(),
            Keep::Preview { max_size },
        )?;
        let route = crate::encode::route(job);
        let levels = encode_levels(
            &prep,
            p,
            route,
            job.data_alpha,
            rdo,
            cancel,
            &rep,
            "",
            None,
            None,
        )?;
        let (width, height) = prep.dims[prep.first_level];
        let desc = dds_desc(p, width, height);
        let faces = prep.faces as u8;
        let bytes = if faces == 6 {
            crate::dds::dds_bytes_cube(&desc, &levels)
        } else {
            dds_bytes(&desc, &levels)
        }
        .map_err(|e| FileError::Failed(Stage::Write, e.to_string()))?;
        let per_face = levels.len() as u32 / u32::from(faces);
        let report = validate_with_edges(
            &ValidationInput {
                bytes: &bytes,
                profile: p,
                encoder_input: Some(&prep.inputs),
                base_coverage: prep.base_coverage,
                source_peak: prep.source_peak,
                expected_levels: Some(per_face),
            },
            prep.coverage_edges,
        );
        // A dual-vector normal's blue is its second vector, not Z (Note PQ3).
        let normal_len = if p.subtype.info().rgb_normal() {
            normal_lengths(&bytes, levels.len())
        } else {
            vec![]
        };
        let display = preview_display(job);
        Ok(PreviewResult {
            source: stored_source(
                prep.first_level,
                prep.dims,
                prep.chain,
                prep.domain,
                display,
            ),
            format: p.format,
            srgb: desc.srgb,
            display,
            rdo_skipped: !rdo && crate::rdo::lambda(p).is_some(),
            levels,
            faces,
            validation: report.summary,
            warnings: report.warnings,
            normal_len,
        })
    }
}

/// How the preview shows `job`'s stored samples (Note NC6), from the job alone: its profile, the HDR fact planning
/// read from the values the conversion reads (`ResolvedJob::hdr_source`, Note NC11) and whether a layer chose its
/// content. Decided once per response; the GUI also keys a preview's change signature on it.
pub fn preview_display(job: &ResolvedJob) -> Option<HdrDisplay> {
    let p = &job.profile;
    let real_hdr = p.subtype.category() == Category::Hdr || job.hdr_source;
    hdr_display(p, real_hdr, content_from_layer(&job.provenance))
}

/// The source side in stored values, mapped as the encoder input is (Note AQ), shown as `display` says.
fn stored_source(
    first_level: usize,
    dims: Vec<(u32, u32)>,
    mut levels: Vec<Rgba32F>,
    domain: Domain,
    display: Option<HdrDisplay>,
) -> SourcePreview {
    for level in &mut levels {
        level.px.par_iter_mut().for_each(|p| {
            let rgb = stored_rgb(p, domain);
            p[..3].copy_from_slice(&rgb);
        });
    }
    SourcePreview {
        first_level,
        dims,
        levels,
        display,
    }
}

/// The first mip whose larger side is at most `max_size`; the last mip when none is (M3a spec §6.5).
pub fn first_level_within(dims: &[(u32, u32)], max_size: u32) -> usize {
    dims.iter()
        .position(|&(w, h)| w.max(h) <= max_size)
        .unwrap_or(dims.len().saturating_sub(1))
}

/// The source side of a preview: `dims` of every mip, `levels` from `first_level` on (the chain after Preprocess,
/// Mipmaps and coverage). `Session::preview` and `preview_source_stored` hold stored values (Note AQ);
/// `preview_source` the working domain.
#[derive(Debug, Clone)]
pub struct SourcePreview {
    pub first_level: usize,
    pub dims: Vec<(u32, u32)>,
    pub levels: Vec<Rgba32F>,
    /// How the pane shows these stored samples (Note NC6), `None` for a format that is not half-float and for
    /// `preview_source`'s working-domain values.
    pub display: Option<HdrDisplay>,
}

/// How far a decoded normal map's vectors are from unit length, for one mip. Both fields are NaN for a mip that
/// could not be decoded, so `PreviewResult::normal_len` always has one entry per encoded level.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct NormalLenStats {
    pub mean_err: f64,
    pub max_err: f64,
}

/// `levels[i]` is mip `source.first_level + i`'s block data.
#[derive(Debug, Clone)]
pub struct PreviewResult {
    pub source: SourcePreview,
    pub format: Format,
    pub srgb: bool,
    /// How the encoded pane shows this result (Note NC6): the mode it was made with, kept while it is stale.
    pub display: Option<HdrDisplay>,
    /// When true the mip bytes and validation come from the encode with RDO bypassed.
    /// The mip bytes match the export's when this is false.
    pub rdo_skipped: bool,
    pub levels: Vec<Vec<u8>>,
    /// 1 for a 2D texture, 6 for a cube: levels is then face-major, each face's chain the same length.
    pub faces: u8,
    pub validation: ValidationSummary,
    pub warnings: Vec<Warning>,
    pub normal_len: Vec<NormalLenStats>,
}

/// Per mip: decode with the engine's decoder and measure |length - 1| of RGB read as `2v - 1` (for BC5 and RG8, whose
/// blue is reconstructed, the excess `max(0, x^2 + y^2 - 1)`).
fn normal_lengths(dds_bytes: &[u8], levels: usize) -> Vec<NormalLenStats> {
    let unmeasured = NormalLenStats {
        mean_err: f64::NAN,
        max_err: f64::NAN,
    };
    let Ok(f) = read_dds(dds_bytes) else {
        return vec![unmeasured; levels];
    };
    let two_channel = f
        .format
        .as_format()
        .is_some_and(|(x, _)| crate::config::stores_two_channels(x));
    f.levels
        .iter()
        .map(|(w, h, r)| decode_level(f.format, *w, *h, &f.data[r.clone()]))
        .map(|d| {
            let Ok(Decoded::Ldr(px)) = d else {
                return unmeasured;
            };
            let (mut sum, mut max) = (0f64, 0f64);
            for q in &px {
                let v = |i: usize| q[i] as f64 / 255.0 * 2.0 - 1.0;
                let e = if two_channel {
                    (v(0) * v(0) + v(1) * v(1) - 1.0).max(0.0)
                } else {
                    ((v(0) * v(0) + v(1) * v(1) + v(2) * v(2)).sqrt() - 1.0).abs()
                };
                sum += e;
                max = max.max(e);
            }
            NormalLenStats {
                mean_err: sum / px.len().max(1) as f64,
                max_err: max,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn transfer_rows_store_rgb_on_every_level() {
        use super::*;
        let dims = vec![(37, 19), (18, 9)];
        let levels: Vec<_> = dims
            .iter()
            .map(|&(w, h)| {
                let mut img = Rgba32F::new(w, h, [0.0; 4]);
                for (i, q) in img.px.iter_mut().enumerate() {
                    let v = i as f32 / (w * h) as f32;
                    *q = [v, 1.0 - v, v * v, 0.75 * v];
                }
                img
            })
            .collect();
        let out = stored_source(0, dims, levels.clone(), Domain::LinearLight, None);
        assert_eq!(out.levels.len(), 2);
        for (src, dst) in levels.iter().zip(out.levels) {
            assert_eq!(src.px.len(), dst.px.len());
            for (q, actual) in src.px.iter().zip(dst.px) {
                let [r, g, b] = stored_rgb(q, Domain::LinearLight);
                assert_eq!(actual.map(f32::to_bits), [r, g, b, q[3]].map(f32::to_bits));
            }
        }
    }

    #[test]
    fn session_is_send_and_sync() {
        fn check<T: Send + Sync>() {}
        check::<super::Session>();
    }

    /// Fast re-plan fix round 1: a plan superseded (its token cancelled) after it finished planning but before its
    /// skeleton is stored keeps the newer skeleton; an uncancelled one replaces it.
    #[test]
    fn a_plan_cancelled_before_the_store_keeps_the_skeleton() {
        use super::*;
        use crate::config::Target;
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("in/textures");
        std::fs::create_dir_all(&dir).unwrap();
        image::ImageBuffer::from_fn(16, 16, |x, y| {
            image::Rgb([x as u8 * 16, y as u8 * 16, 90u8])
        })
        .save(dir.join("a.png"))
        .unwrap();
        let req = || {
            let mut r =
                BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), Target::Cs);
            r.recursive = true;
            r
        };
        let s = Session::new().unwrap();
        let rep = Reporter::new(Arc::new(NullSink), "t");
        s.plan_and_keep(req(), &rep, &CancelToken::default())
            .unwrap();
        let first = s.skeleton().expect("a skeleton");
        let late = |cancelled: bool| {
            let cancel = CancelToken::default();
            let (plan, prepared, pbr, f) =
                s.engine.plan_full(&req(), &rep, &cancel, &s.cache).unwrap();
            assert!(plan.cancelled.is_empty(), "it finished planning");
            if cancelled {
                cancel.cancel();
            }
            s.keep_skeleton(&plan, prepared, &pbr, &f, &cancel);
        };
        late(true);
        assert!(
            Arc::ptr_eq(&first, &s.skeleton().unwrap()),
            "superseded: kept"
        );
        late(false);
        assert!(
            !Arc::ptr_eq(&first, &s.skeleton().unwrap()),
            "current: stored"
        );
    }

    /// Fast re-plan (Note FL): an export plans on a token no re-plan cancels, so its plan never stores the skeleton.
    #[test]
    fn an_export_plan_never_stores_the_skeleton() {
        use super::*;
        use crate::config::Target;
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("in/textures");
        std::fs::create_dir_all(&dir).unwrap();
        image::ImageBuffer::from_fn(16, 16, |x, y| {
            image::Rgb([x as u8 * 16, y as u8 * 16, 90u8])
        })
        .save(dir.join("a.png"))
        .unwrap();
        let mut req =
            BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), Target::Cs);
        req.recursive = true;
        let s = Session::new().unwrap();
        let rep = Reporter::new(Arc::new(NullSink), "t");
        let plan = s.plan(req.clone(), &rep, &CancelToken::default()).unwrap();
        assert!(!plan.jobs.is_empty(), "it planned");
        assert!(s.skeleton().is_none(), "none stored");
        s.plan_and_keep(req.clone(), &rep, &CancelToken::default())
            .unwrap();
        let kept = s.skeleton().expect("a skeleton");
        s.plan(req, &rep, &CancelToken::default()).unwrap();
        assert!(Arc::ptr_eq(&kept, &s.skeleton().unwrap()), "export: kept");
    }

    /// Note AQ: the stored source of MSN, flow and complex grass is the encoder input before rounding. Grass builds
    /// its own work (`Stored`); the source takes the domain from the work, not from the profile.
    #[test]
    fn the_stored_source_is_the_encoder_input() {
        use super::*;
        use crate::api::{Engine, OnExisting};
        use crate::config::{Subtype, Target};
        use crate::policy::AcceptSuggestions;
        use crate::quantize::{unorm8, EncoderInput};
        use image::{ImageBuffer, Rgb, Rgba};
        let d = tempfile::tempdir().unwrap();
        let put = |rel: &str| {
            let p = d.path().join("in/textures").join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            p
        };
        let tilted = |x: u32, _| Rgb([if x.is_multiple_of(2) { 204u8 } else { 51 }, 128, 230]);
        for rel in ["a/w_msn.png", "hair/h_flow.png"] {
            ImageBuffer::from_fn(64, 64, tilted).save(put(rel)).unwrap();
        }
        // Top half colour with a cutout alpha, bottom half normals with specular in alpha.
        ImageBuffer::from_fn(32, 64, |x, y| {
            if y < 32 {
                Rgba([64, 128, 38, if (x * 7 + y * 13) % 10 < 3 { 255 } else { 0 }])
            } else {
                Rgba([160 + (x % 8) as u8, 128, 230, 12])
            }
        })
        .save(put("plants/g.png"))
        .unwrap();
        let mut r = BatchRequest::new(vec![d.path().join("in")], d.path().join("out"), Target::Cs);
        r.recursive = true;
        r.accept = AcceptSuggestions::High;
        r.on_existing = OnExisting::Overwrite;
        r.overrides = [
            "file:**/g.png.subtype=complex_grass",
            "file:**/g.png.alpha.policy=cutout",
        ]
        .iter()
        .map(|s| crate::overrides::parse_set(s).unwrap())
        .collect();
        let rep = Reporter::new(Arc::new(NullSink), "t");
        let plan = Engine::new()
            .unwrap()
            .plan(r, &rep, &CancelToken::default())
            .unwrap();
        for (name, subtype) in [
            ("w_msn.png", Subtype::Msn),
            ("h_flow.png", Subtype::Flow),
            ("g.png", Subtype::ComplexGrass),
        ] {
            let job = plan.jobs.iter().find(|j| j.input.ends_with(name)).unwrap();
            assert_eq!(job.profile.subtype, subtype);
            let prep = prepare(
                job,
                &CancelToken::default(),
                &FileTracker::default(),
                Keep::Preview { max_size: 16384 },
            )
            .unwrap();
            if subtype == Subtype::ComplexGrass {
                assert_eq!(prep.domain, Domain::Stored);
            }
            let src = stored_source(prep.first_level, prep.dims, prep.chain, prep.domain, None);
            for (level, input) in src.levels.iter().zip(&prep.inputs) {
                let EncoderInput::Ldr(want) = input else {
                    panic!("{name}: not LDR")
                };
                for (p, w) in level.px.iter().zip(want) {
                    assert_eq!(
                        p[..3].iter().map(|&v| unorm8(v)).collect::<Vec<_>>(),
                        w[..3],
                        "{name}"
                    );
                }
            }
        }
    }
}
