//! Memory estimates, admission, worker pools and batch profiling.

use super::error::{lock, panic_message, CancelToken, EngineError};
#[cfg(feature = "test-hooks")]
use super::planning::panic_while_planning_for_test;
use super::planning::PlanFailure;
use super::request::BatchRequest;
use crate::config::*;
use crate::events::Stage;
use crate::policy::*;
use crate::profile::{self, Stage as Timing};
use std::cell::Cell;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};

pub(super) fn profile_first_source<T>(
    recorder: Option<&profile::Recorder>,
    sources: &[T],
    path: impl FnOnce(&T) -> &Path,
) -> Option<profile::Scope> {
    recorder.and_then(|r| sources.first().map(|s| r.enter_input(path(s))))
}

/// Packing, fills and derives (spec §5.9, §6.4; Note CN). A panic fails only that item at the stage it entered
/// (preflight P18). One result per item, in order; `None` = cancelled before its Load started.
pub(super) fn admit_all<T: Sync>(
    pool: &rayon::ThreadPool,
    budget: &Budget,
    cancel: &CancelToken,
    items: &[T],
    est: impl Fn(&T) -> Option<u64>,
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
    let mut slots: Vec<_> = items.iter().map(|_| None).collect();
    let run = |item: &T, admitted: Admitted<'_>| {
        let stage = Cell::new(Stage::Load);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // Named by the output, so the pass-1 hook (named by the input) never fires here.
            #[cfg(feature = "test-hooks")]
            panic_while_planning_for_test(output(item), Stage::Load);
            work(item, admitted, &stage)
        }));
        r.unwrap_or_else(|panic| {
            Err(PlanFailure::Panic(
                stage.get(),
                format!("internal error: {}", panic_message(&*panic)),
            ))
        })
    };
    admit_round(pool, budget, cancel, items, &mut slots, Some(&est), run);
    admit_round(pool, budget, cancel, items, &mut slots, None, run);
    slots
}

/// A possible cache hit returns `None`. A read with an unreadable header returns `Some(0)`.
type Estimate<'a, T> = dyn Fn(&T) -> Option<u64> + 'a;

/// With an estimate, dispatch all items. Without one, retry just the reads
/// deferred by the first scope, which now know their full cost.
/// Only the dispatcher waits. Workers reuse the original slots and panic handling.
pub(super) fn admit_round<T: Sync, R: Send>(
    pool: &rayon::ThreadPool,
    budget: &Budget,
    cancel: &CancelToken,
    items: &[T],
    slots: &mut [Option<Result<R, PlanFailure>>],
    estimate: Option<&Estimate<'_, T>>,
    run: impl Fn(&T, Admitted<'_>) -> Result<R, PlanFailure> + Sync,
) {
    if estimate.is_none() && !budget.deferred.swap(false, Ordering::Relaxed) {
        return;
    }
    let _join = profile::span(Timing::ScopeJoin);
    pool.in_place_scope(|scope| {
        let _span = profile::span(Timing::Dispatch);
        for (item, slot) in items.iter().zip(slots) {
            let n = if let Some(est) = estimate {
                if cancel.is_cancelled() {
                    break;
                }
                let _span = profile::span(Timing::PlanAdmitEstimate);
                est(item)
            } else {
                let Some(Err(PlanFailure::Deferred(n))) = *slot else {
                    continue;
                };
                *slot = None;
                if cancel.is_cancelled() {
                    continue;
                }
                Some(n)
            };
            let admitted = {
                let _span = profile::span(Timing::PlanAdmitWait);
                budget.admit(n)
            };
            let run = &run;
            scope.spawn(move |_| {
                if !cancel.is_cancelled() {
                    *slot = Some(run(item, admitted));
                }
            });
        }
    });
}

/// Memory admission (spec §5.9). Only the scheduling thread waits.
///
/// Besides bytes, admission caps the files admitted and not yet finished at `max_files` (the pool size). A pool
/// worker waiting inside one file's band-parallel encode may pick up another admitted file from rayon's queue and
/// run it on the same stack; the cap bounds that nesting by the thread count (review M1).
pub(super) struct Budget {
    pub(super) limit: u64,
    max_files: usize,
    /// (bytes, files) admitted and not yet released.
    pub(super) used: Mutex<(u64, usize)>,
    /// The most bytes ever admitted at once.
    pub(super) peak: AtomicU64,
    /// Avoid scanning the result slots again when no worker needed a retry.
    deferred: AtomicBool,
    cv: Condvar,
}

impl Budget {
    pub(super) fn new(limit: u64, max_files: usize) -> Self {
        Budget {
            limit,
            max_files: max_files.max(1),
            used: Mutex::new((0, 0)),
            peak: AtomicU64::new(0),
            deferred: AtomicBool::new(false),
            cv: Condvar::new(),
        }
    }
    /// A possible cache hit needs only a file slot. Even a zero-byte estimate
    /// is final once the dispatcher has admitted the read.
    pub(super) fn admit(&self, estimate: Option<u64>) -> Admitted<'_> {
        let bytes = estimate.unwrap_or(0);
        self.acquire(bytes);
        Admitted {
            budget: self,
            bytes,
            reserved: estimate.is_some(),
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
pub(super) struct Admitted<'a> {
    budget: &'a Budget,
    bytes: u64,
    reserved: bool,
}

impl Admitted<'_> {
    // The worker already owns a file slot. Never wait for memory here: a
    // nested Rayon task may be running on the very stack holding the bytes.
    // On contention the caller retries after joining the workers.
    pub(super) fn reserve(&mut self, bytes: impl FnOnce() -> u64) -> Result<(), PlanFailure> {
        #[cfg(feature = "test-hooks")]
        if let Some(observe) = crate::worker_boundary::DEFER_READS.get() {
            observe(self.bytes);
        }
        if self.reserved {
            return Ok(());
        }
        let n = bytes();
        let mut used = lock(&self.budget.used);
        let busy = used.0 != 0 && used.0.saturating_add(n) > self.budget.limit;
        #[cfg(feature = "test-hooks")]
        let busy = busy || crate::worker_boundary::DEFER_READS.get().is_some();
        if busy {
            self.budget.deferred.store(true, Ordering::Relaxed);
            return Err(PlanFailure::Deferred(n));
        }
        used.0 += n;
        self.bytes = n;
        self.reserved = true;
        self.budget.peak.fetch_max(used.0, Ordering::Relaxed);
        Ok(())
    }
}

impl Drop for Admitted<'_> {
    fn drop(&mut self) {
        self.budget.release(self.bytes);
    }
}

/// Peak bytes one file holds while converting: the float base plus its mip chain (about 1.34x), counted three
/// times for the loaded image, the chain and the encoder inputs, decoded validation levels and output bytes.
/// A DDS input (`image` cannot read its size) also holds its file data while mip 0 decodes (`load::load_dds`).
pub(super) fn estimated_bytes(path: &Path) -> u64 {
    input_dims(path).map_or(0, |d| bytes_at(path, d))
}

/// [`estimated_bytes`] of `path` whose size `dims` is already read.
pub(super) fn bytes_at(path: &Path, (w, h): (u32, u32)) -> u64 {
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
pub(super) fn input_dims(path: &Path) -> Option<(u32, u32)> {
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
pub(super) fn canvas(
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
/// plus sampled coverage scratch on the largest fitted level or its reference, whichever is larger (Note XD),
/// plus, for a complex `_m`, the r² chain of its gloss, 24 B a texel of mip 1 (Note PS3),
/// plus the RDO search scratch and the Max BC6H refine's ([`bc6h_scratch_bytes`]) for eligible encodes. Checks pass
/// zero search workers.
pub(super) fn job_bytes(job: &ResolvedJob, search_workers: usize) -> u64 {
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
            let directions = if crate::mips::self_bake(p, domain, true).is_some() {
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
        // Note XD: alpha, indices, pass flags and trial codes coexist on the largest fitted level.
        // Reference and decoded codes each live alone. Tent scratch is charged separately above.
        let sampled = if job.cube.is_none()
            && p.coverage_enabled()
            && p.mips.coverage_target == CoverageTarget::Sampled
        {
            let base = u64::from(to.0) * u64::from(to.1);
            let largest = if to != (w, h) {
                base
            } else if crate::mips::level_count(to.0, to.1, &p.mips.levels) > 1 {
                u64::from((to.0 / 2).max(1)) * u64::from((to.1 / 2).max(1))
            } else {
                0
            };
            (14 * largest).max(base).max(texels)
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
        let grass = if p.subtype.is_complex_grass() {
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
        let gloss = if p.subtype.is_complex_material()
            && domain == crate::ops::Domain::Stored
            && (levels > 2 || (levels == 2 && job.bake.is_some()))
        {
            (u64::from(to.0) / 2).max(1) * (u64::from(to.1) / 2).max(1) * 24
        } else {
            0
        };
        // Note PP: the two vector images `dual_vector` decodes the map into, for the resize or the chain.
        let vector_bytes = if matches!(domain, crate::ops::Domain::DualVector(_)) {
            32
        } else if p.subtype.info().normal_ag() {
            16
        } else {
            0
        };
        let vectors = vector_bytes * texels.max(u64::from(to.0) * u64::from(to.1));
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
            + sampled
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
pub(super) struct ProfileCall<'a> {
    pub(super) recorder: &'a profile::Recorder,
    pub(super) id: u32,
    pub(super) limit: u64,
    pub(super) peak: u64,
}

impl<'a> ProfileCall<'a> {
    pub(super) fn begin(req: &'a BatchRequest, kind: profile::CallKind) -> Option<Self> {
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
pub(super) fn budget_limit(req: &BatchRequest) -> u64 {
    if req.mem_budget > 0 {
        req.mem_budget
    } else {
        crate::sysmem::total_ram() / 2
    }
}

pub(super) fn thread_pool(jobs: usize) -> Result<rayon::ThreadPool, EngineError> {
    let _span = profile::span(Timing::PoolBuild);
    rayon::ThreadPoolBuilder::new()
        .num_threads(jobs)
        .thread_name(|i| format!("sdc-worker-{i}"))
        .build()
        .inspect(|pool| profile::note_pool_threads(pool.current_num_threads()))
        .map_err(|e| EngineError::Fatal(format!("thread pool: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::*;
    use std::path::PathBuf;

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
    fn a_zero_byte_retry_is_final_even_beside_an_oversized_file() {
        let b = Budget::new(1, 2);
        let attempts = AtomicU64::new(0);
        let results = admit_all(
            &thread_pool(2).unwrap(),
            &b,
            &CancelToken::default(),
            &[()],
            |_| None,
            |_| Path::new("fill.dds"),
            |_, mut admitted, _| {
                attempts.fetch_add(1, Ordering::Relaxed);
                // The dispatcher can admit a file larger than the limit while
                // the zero-byte file owns only a slot, in either round.
                let oversized = b.admit(Some(2));
                let read = admitted.reserve(|| 0);
                drop(oversized);
                read?;
                Err(PlanFailure::Pack("missing header".into()))
            },
        );
        assert_eq!(attempts.load(Ordering::Relaxed), 2);
        assert!(matches!(results[0], Some(Err(PlanFailure::Pack(_)))));
        assert_eq!(*lock(&b.used), (0, 0));
    }

    #[test]
    fn budget_admits_an_oversized_file_alone_and_releases() {
        let b = Budget::new(10, 8);
        let admitted = b.admit(Some(100));
        assert_eq!(*lock(&b.used), (100, 1));
        drop(admitted);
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
                loose_canvas: None,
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

    #[test]
    fn job_bytes_counts_sampled_scratch_on_the_largest_fit() {
        let d = tempfile::tempdir().unwrap();
        let mut j = png_job(d.path(), "sampled.png", (64, 32), Subtype::Diffuse);
        j.profile.alpha.policy = AlphaPolicy::Cutout;
        let delta = |j: &mut ResolvedJob| {
            j.profile.mips.coverage_target = CoverageTarget::Texels;
            let base = job_bytes(j);
            j.profile.mips.coverage_target = CoverageTarget::Sampled;
            job_bytes(j) - base
        };
        assert_eq!(delta(&mut j), 32 * 16 * 14);
        j.profile.mips.levels = MipLevels::Keyword(MipKeyword::None);
        assert_eq!(delta(&mut j), 64 * 32);
        j.profile.resize = ResizeMode::Half;
        j.profile.resize_floor = 1;
        assert_eq!(delta(&mut j), 32 * 16 * 14);
        j.profile.mips.coverage = CoverageMode::Off;
        assert_eq!(delta(&mut j), 0);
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
}
