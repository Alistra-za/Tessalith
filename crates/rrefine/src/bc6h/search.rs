//! Fixed endpoint descent for the BC6H Max routes.
//!
//! Each move prepares palettes and refreshes errors only for the regions it changed.
//! The model, source, palettes and candidate errors live on the stack.

use super::block::{
    decode, delta_fits, normalise_anchors, pack, palette, region_of, unpack, Model, MODES,
};
use super::guard::PeakGuard;
#[cfg(feature = "test-hooks")]
use super::metric::PreselectCounts;
use super::metric::{
    fold, prepare_value, Hdr, InRange, Metric, PreparedValue, SelectHooks, WideValue,
};
use crate::Rgb;

pub const ITEM_NEIGH: u32 = 0x02;
pub const ITEM_JOINT: u32 = 0x08;
/// The mode and partition re-pick before the sweeps (plan Part 2); the Rust reference only.
#[cfg(any(test, feature = "test-hooks"))]
pub const ITEM_REPICK: u32 = 0x10;

const DELTAS: [i32; 4] = [-1, 1, -2, 2];
const MAX_SWEEPS: usize = 8;

#[cfg(feature = "test-hooks")]
use super::metric::ValueAccumulator;
#[cfg(test)]
use super::repick::RepickKnobs;

/// `Trace.accepted`'s slot for the re-pick's polish moves (slot 0 the neighbour, 1 to 4 the joint moves).
#[cfg(any(test, feature = "test-hooks"))]
pub(super) const KIND_POLISH: usize = 5;

#[cfg(test)]
#[derive(Default)]
pub(super) struct Trace {
    pub(super) model: Option<Model>,
    pub(super) accepted: [u32; 6],
    /// Re-pick winners installed.
    pub(super) repicked: u32,
    /// The two-region partitions in rank order, when the re-pick ran.
    pub(super) ranked_parts: Option<[u8; 32]>,
}

/// The trial's `Stats` counters the re-pick tests read (trial `search.rs` `Stats`).
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Counts {
    pub(super) candidates: u64,
    pub(super) sweeps: u64,
    pub(super) guard_refusals: u64,
    pub(super) unrepresentable: u64,
    pub(super) accepted: u64,
    /// Improving candidates the guard admitted (the trial counts them only with its re-pick item; every test that
    /// reads this sets it).
    pub(super) passed: u64,
}

/// Adds one to a `Counts` field under `cfg(test)`; nothing otherwise.
macro_rules! count {
    ($search:expr, $field:ident) => {
        #[cfg(test)]
        {
            $search.observation.counts.$field += 1;
        }
    };
}
#[cfg(any(test, feature = "test-hooks"))]
pub(super) use count;

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mutation {
    StaleStart,
    TieLe,
    NoFinalCheck,
    NoMargin,
    JointFirst,
    /// The Grid pre-select takes the double winner and skips its slow path.
    NoFallback,
    /// The Grid pre-select skips a later entry whose R alone equals the double winner's decode.
    DuplicateRedOnly,
    /// A failed first `normalise_anchors` refuses the move: texel 0 never falls back to the lower half.
    NoLowerRetry,
    /// Texel 0 is selected over the lower half from the start, so it never takes the upper half through the swap.
    LowerFirst,
    /// Texel 0's lower-half fallback takes its double winner and skips the slow path.
    LowerNoFallback,
    /// The re-pick offers only its polished seeds.
    PolishedOnly,
    /// The re-pick admits its polished seeds without the guard.
    UnguardedPolished,
    /// The re-pick admits its unpolished seeds without the guard.
    UnguardedReserve,
    /// The sweeps run a ninth time.
    NinthSweep,
}

#[derive(Default)]
pub(super) struct Observation {
    #[cfg(test)]
    pub(super) mutation: Option<Mutation>,

    #[cfg(test)]
    pub(super) trace: Trace,
    #[cfg(test)]
    pub(super) counts: Counts,
    /// The re-pick's knobs; `None` is production's.
    #[cfg(test)]
    pub(super) knobs: Option<RepickKnobs>,
    /// The slots of the seeds the re-pick polishes, in the kernel's numbering and by (error, slot).
    #[cfg(any(test, feature = "test-hooks"))]
    pub(super) chosen: Vec<u8>,

    #[cfg(feature = "test-hooks")]
    pub(super) accumulator: Option<ValueAccumulator>,
    #[cfg(feature = "test-hooks")]
    pub(super) qmask: Option<u16>,
    #[cfg(feature = "test-hooks")]
    pub(super) guard_time: Option<std::time::Duration>,
    #[cfg(feature = "test-hooks")]
    pub(super) preselect: PreselectCounts,
}
/// Region 0's swapped orientation: `normalise_anchors` swaps region 0 when its anchor's index has the top bit set.
pub(super) fn swap0(m: &Model) -> Model {
    let mut s = *m;
    s.ep[0].swap(0, 1);
    s
}

/// Re-indexes the texels of the regions in `rmask` (bit r = region r) to their best palette entry by the true error
/// (`Metric::select`), then `normalise_anchors`. Region 0's anchor (texel 0) takes the upper half only through the
/// swap; when that swap breaks a delta, it is limited to the lower half, selected on its own. Updates `terr` for the
/// re-indexed texels. `false`: no valid anchor form.
pub(super) fn reindex_regions<M: Metric>(
    metric: &M,
    sp: &[M::SrcPre; 16],
    m: &mut Model,
    terr: &mut [M::Err; 16],
    rmask: u8,
    hooks: &mut SelectHooks,
) -> bool {
    let two = MODES[m.mode as usize].regions == 2;
    let n = if two { 8 } else { 16 };
    let half = n / 2;
    let mut dp = [[M::DecPre::default(); 16]; 2];
    for (r, d) in dp.iter_mut().enumerate().take(if two { 2 } else { 1 }) {
        if rmask & (1 << r) != 0 {
            let pal = palette(m, r);
            for k in 0..n {
                d[k] = metric.dec_pre(&pal[k]);
            }
        }
    }
    for t in 0..16 {
        let r = region_of(m, t);
        if rmask & (1 << r) == 0 {
            continue;
        }
        let entries = &dp[r][..n];
        #[cfg(test)]
        let entries = if t == 0 && hooks.mutation == Some(Mutation::LowerFirst) {
            &dp[r][..half]
        } else {
            entries
        };
        (m.idx[t], terr[t]) = metric.select(&sp[t], entries, hooks);
    }
    if let Some(nm) = normalise_anchors(m) {
        *m = nm;
        return true;
    }
    #[cfg(test)]
    if hooks.mutation == Some(Mutation::NoLowerRetry) {
        return false;
    }
    if rmask & 1 != 0 && usize::from(m.idx[0]) >= half {
        #[cfg(test)]
        let saved = hooks.mutation;
        #[cfg(test)]
        if saved == Some(Mutation::LowerNoFallback) {
            hooks.mutation = Some(Mutation::NoFallback);
        }
        (m.idx[0], terr[0]) = metric.select(&sp[0], &dp[0][..half], hooks);
        #[cfg(test)]
        {
            hooks.mutation = saved;
        }
        if let Some(nm) = normalise_anchors(m) {
            *m = nm;
            return true;
        }
    }
    false
}

/// The descent's current model, cached texel errors, block error and packed bytes.
pub(super) struct Search<'a, M: Metric> {
    pub(super) metric: &'a M,
    pub(super) sp: &'a [M::SrcPre; 16],
    pub(super) guard: Option<PeakGuard>,
    pub(super) cur: Model,
    pub(super) terr: [M::Err; 16],
    pub(super) err: M::Err,
    pub(super) bytes: [u8; 16],
    #[cfg(test)]
    pub(super) sweep_start: Option<Model>,
    #[cfg(any(test, feature = "test-hooks"))]
    pub(super) observation: &'a mut Observation,
}

impl<M: Metric> Search<'_, M> {
    /// Select hooks for one re-index, carrying the test mutation.
    pub(super) fn hooks(&self) -> SelectHooks {
        #[cfg(test)]
        {
            SelectHooks {
                mutation: self.observation.mutation,
                ..SelectHooks::default()
            }
        }
        #[cfg(not(test))]
        SelectHooks::default()
    }

    pub(super) fn better(&self, new: M::Err, old: M::Err) -> bool {
        #[cfg(test)]
        if self.observation.mutation == Some(Mutation::NoMargin) {
            return new < old;
        }
        self.metric.better(new, old)
    }

    fn final_improves(&self, original_error: M::Err) -> bool {
        #[cfg(test)]
        if self.observation.mutation == Some(Mutation::NoFinalCheck) {
            return true;
        }
        self.better(
            self.metric.block_pre(self.sp, &decode(&self.cur)),
            original_error,
        )
    }

    fn finish(&mut self, base: &[u8; 16], original_error: M::Err) -> [u8; 16] {
        if self.bytes != *base && self.final_improves(original_error) {
            #[cfg(test)]
            {
                self.observation.trace.model = Some(self.cur);
            }
            self.bytes
        } else {
            *base
        }
    }

    fn move_origin(&self) -> Model {
        #[cfg(test)]
        if let Some(start) = self.sweep_start {
            return start;
        }
        self.cur
    }

    /// Offers a move after re-indexing and anchor normalization. Keep the incumbent unless
    /// the new model improves its score, satisfies the original guard floors and packs.
    fn try_move(&mut self, mut cand: Model, rmask: u8, _kind: usize) -> bool {
        if !delta_fits(&cand) && (rmask & 1 == 0 || !delta_fits(&swap0(&cand))) {
            count!(self, unrepresentable);
            return false;
        }
        count!(self, candidates);
        let mut terr = self.terr;
        let mut hooks = self.hooks();
        let indexed = reindex_regions(
            self.metric,
            self.sp,
            &mut cand,
            &mut terr,
            rmask,
            &mut hooks,
        );
        #[cfg(feature = "test-hooks")]
        {
            self.observation.accumulator = M::VALUE_ACCUMULATOR;
            self.observation.preselect += hooks.counts;
        }
        if !indexed {
            count!(self, unrepresentable);
            return false;
        }
        let err = fold(&terr);
        if !self.better(err, self.err) || !self.admits(&cand) {
            return false;
        }
        let Ok(bytes) = pack(&cand) else {
            count!(self, unrepresentable);
            return false;
        };
        self.cur = cand;
        self.terr = terr;
        self.err = err;
        self.bytes = bytes;
        count!(self, accepted);
        #[cfg(test)]
        {
            self.observation.trace.accepted[_kind] += 1;
        }
        true
    }

    /// The peak guard's verdict on an improving candidate (always true on the value route).
    pub(super) fn admits(&mut self, cand: &Model) -> bool {
        let Some(guard) = &self.guard else {
            return true;
        };
        let admitted = guard.admits(&decode(cand));
        #[cfg(test)]
        if admitted {
            self.observation.counts.passed += 1;
        } else {
            self.observation.counts.guard_refusals += 1;
        }
        admitted
    }

    /// The current model with `d` added to channel `c` of the listed endpoints (`(region, A|B)`, the `sign` of each
    /// delta); `None` when a code leaves `0..2^epb`.
    fn moved(&self, eps: &[(usize, usize, i32)], c: usize, d: i32) -> Option<Model> {
        let mut m = self.move_origin();
        let top = (1i32 << MODES[m.mode as usize].epb) - 1;
        for &(r, e, sign) in eps {
            let v = i32::from(m.ep[r][e][c]) + sign * d;
            if !(0..=top).contains(&v) {
                return None;
            }
            m.ep[r][e][c] = v as u16;
        }
        Some(m)
    }

    /// The current model with `d` added to every channel of endpoint `e` of region `r`.
    fn moved_rgb(&self, r: usize, e: usize, d: i32) -> Option<Model> {
        let mut m = self.move_origin();
        let top = (1i32 << MODES[m.mode as usize].epb) - 1;
        for channel in &mut m.ep[r][e] {
            let v = i32::from(*channel) + d;
            if !(0..=top).contains(&v) {
                return None;
            }
            *channel = v as u16;
        }
        Some(m)
    }

    /// One endpoint, one channel, by each of `deltas`: the neighbour move (`DELTAS`) and the re-pick's polish (±1).
    pub(super) fn single(&mut self, deltas: &[i32], kind: usize) -> bool {
        let regions = MODES[self.cur.mode as usize].regions as usize;
        let mut any = false;
        for r in 0..regions {
            for e in 0..2 {
                for c in 0..3 {
                    for &d in deltas {
                        if let Some(m) = self.moved(&[(r, e, 1)], c, d) {
                            any |= self.try_move(m, 1 << r, kind);
                        }
                    }
                }
            }
        }
        any
    }

    fn joint(&mut self) -> bool {
        let regions = MODES[self.cur.mode as usize].regions as usize;
        let mut any = false;
        // (a) a region's two endpoints by the same delta on one channel
        for r in 0..regions {
            for c in 0..3 {
                for d in DELTAS {
                    if let Some(m) = self.moved(&[(r, 0, 1), (r, 1, 1)], c, d) {
                        any |= self.try_move(m, 1 << r, 1);
                    }
                }
            }
        }
        // (b) one endpoint on R, G and B together
        for r in 0..regions {
            for e in 0..2 {
                for d in DELTAS {
                    if let Some(m) = self.moved_rgb(r, e, d) {
                        any |= self.try_move(m, 1 << r, 2);
                    }
                }
            }
        }
        // (c) a region's endpoints in opposite directions on one channel (A by d, B by -d)
        for r in 0..regions {
            for c in 0..3 {
                for d in DELTAS {
                    if let Some(m) = self.moved(&[(r, 0, 1), (r, 1, -1)], c, d) {
                        any |= self.try_move(m, 1 << r, 3);
                    }
                }
            }
        }
        // (d) every endpoint of the block by the same delta on one channel (keeps every delta); on one region it is
        // move (a)
        if regions == 2 {
            for c in 0..3 {
                for d in DELTAS {
                    if let Some(m) = self.moved(&[(0, 0, 1), (0, 1, 1), (1, 0, 1), (1, 1, 1)], c, d)
                    {
                        any |= self.try_move(m, 0b11, 4);
                    }
                }
            }
        }
        any
    }
}

/// Refines a MaxValue block with the fixed joint moves. Source values are the
/// stored RGB before half rounding on an in-range mip, with padding replicated.
pub fn refine_value_block(src: &[[f32; 3]; 16], base: &[u8; 16]) -> [u8; 16] {
    value_search(src, base, ITEM_JOINT, &mut Observation::default())
}

/// Refines a MaxPeak block with the fixed neighbor and joint moves and peak admission.
/// Source RGB is canonical unsigned finite binary16 with padding replicated.
/// The peak comes from the unpadded mip.
pub fn refine_hdr_block(src: &[Rgb; 16], base: &[u8; 16], mip_peak: f32) -> [u8; 16] {
    hdr_search(
        src,
        base,
        mip_peak,
        ITEM_NEIGH | ITEM_JOINT,
        &mut Observation::default(),
    )
}

/// Reports the accumulator that evaluated candidate palettes, if re-indexing ran.
#[cfg(feature = "test-hooks")]
pub fn refine_value_block_with_accumulator(
    src: &[[f32; 3]; 16],
    base: &[u8; 16],
) -> ([u8; 16], Option<ValueAccumulator>) {
    let mut observation = Observation::default();
    let bytes = value_search(src, base, ITEM_JOINT, &mut observation);
    (bytes, observation.accumulator)
}

/// `refine_value_block` and the Grid pre-select's counts over the whole search (zero on a Wide block).
#[cfg(feature = "test-hooks")]
pub fn refine_value_block_with_preselect_counts(
    src: &[[f32; 3]; 16],
    base: &[u8; 16],
) -> ([u8; 16], PreselectCounts) {
    let mut observation = Observation::default();
    let bytes = value_search(src, base, ITEM_JOINT, &mut observation);
    (bytes, observation.preselect)
}

/// Returns the qualifying mask used by the guarded search, if the base was valid.
#[cfg(feature = "test-hooks")]
pub fn refine_hdr_block_with_mask(
    src: &[Rgb; 16],
    base: &[u8; 16],
    mip_peak: f32,
) -> ([u8; 16], Option<u16>) {
    let items = ITEM_NEIGH | ITEM_JOINT;
    let (out, mask, _) = refine_hdr_block_with_diagnostics(src, base, mip_peak, items, false);
    (out, mask)
}

/// `refine_hdr_block_items` with the qualifying mask its guard used and the optional guard setup duration.
#[cfg(feature = "test-hooks")]
pub fn refine_hdr_block_with_diagnostics(
    src: &[Rgb; 16],
    base: &[u8; 16],
    mip_peak: f32,
    items: u32,
    time_guard: bool,
) -> ([u8; 16], Option<u16>, std::time::Duration) {
    let mut observation = Observation {
        guard_time: time_guard.then_some(std::time::Duration::ZERO),
        ..Observation::default()
    };
    let out = hdr_search(src, base, mip_peak, items, &mut observation);
    (
        out,
        observation.qmask,
        observation.guard_time.unwrap_or_default(),
    )
}

#[cfg(any(test, feature = "test-hooks"))]
pub fn refine_value_block_items(src: &[[f32; 3]; 16], base: &[u8; 16], items: u32) -> [u8; 16] {
    value_search(src, base, items, &mut Observation::default())
}

#[cfg(any(test, feature = "test-hooks"))]
pub fn refine_hdr_block_items(
    src: &[Rgb; 16],
    base: &[u8; 16],
    mip_peak: f32,
    items: u32,
) -> [u8; 16] {
    hdr_search(src, base, mip_peak, items, &mut Observation::default())
}

#[cfg(test)]
pub(super) fn mutate_value(src: &[[f32; 3]; 16], base: &[u8; 16], mutation: Mutation) -> [u8; 16] {
    let mut observation = Observation {
        mutation: Some(mutation),
        ..Observation::default()
    };
    value_search(src, base, ITEM_JOINT, &mut observation)
}

#[cfg(test)]
pub(super) fn mutate_hdr(
    src: &[Rgb; 16],
    base: &[u8; 16],
    mip_peak: f32,
    mutation: Mutation,
) -> [u8; 16] {
    let mut observation = Observation {
        mutation: Some(mutation),
        ..Observation::default()
    };
    hdr_search(
        src,
        base,
        mip_peak,
        ITEM_NEIGH | ITEM_JOINT,
        &mut observation,
    )
}

pub(super) fn value_search(
    src: &[[f32; 3]; 16],
    base: &[u8; 16],
    items: u32,
    observation: &mut Observation,
) -> [u8; 16] {
    match prepare_value(src) {
        PreparedValue::Grid(sp) => {
            // The trial seeds the re-pick from the stored values rounded to halves (its `seed_halves`).
            #[cfg(any(test, feature = "test-hooks"))]
            let seeds = src.map(|rgb| rgb.map(|v| half::f16::from_f32(v).to_bits()));
            refine(
                &InRange,
                &sp,
                base,
                None,
                items,
                #[cfg(any(test, feature = "test-hooks"))]
                Some(&seeds),
                observation,
            )
        }
        // A Wide block never re-picks (plan ruling BI-C3; the trial's metric had no Wide branch).
        PreparedValue::Wide(sp) => refine(
            &WideValue,
            &sp,
            base,
            None,
            items,
            #[cfg(any(test, feature = "test-hooks"))]
            None,
            observation,
        ),
    }
}

pub(super) fn hdr_search(
    src: &[Rgb; 16],
    base: &[u8; 16],
    mip_peak: f32,
    items: u32,
    observation: &mut Observation,
) -> [u8; 16] {
    let metric = Hdr::new();
    let sp = src.map(|rgb| metric.src_pre(&rgb));
    refine(
        &metric,
        &sp,
        base,
        Some((src, mip_peak)),
        items,
        #[cfg(any(test, feature = "test-hooks"))]
        Some(src),
        observation,
    )
}

/// `seeds`: the source as halves, which `ITEM_REPICK` needs; `None` ignores that item.
pub(super) fn refine<M: Metric>(
    metric: &M,
    sp: &[M::SrcPre; 16],
    base: &[u8; 16],
    peak: Option<(&[Rgb; 16], f32)>,
    items: u32,
    #[cfg(any(test, feature = "test-hooks"))] seeds: Option<&[Rgb; 16]>,
    _observation: &mut Observation,
) -> [u8; 16] {
    let Ok(cur) = unpack(base) else {
        return *base;
    };
    let dec = decode(&cur);
    let terr = std::array::from_fn(|t| metric.texel(&sp[t], &metric.dec_pre(&dec[t])));
    let original_error = fold(&terr);
    #[cfg(feature = "test-hooks")]
    let start = _observation.guard_time.map(|_| std::time::Instant::now());
    let guard = peak.map(|(src, mip_peak)| PeakGuard::new(src, &dec, mip_peak));
    #[cfg(feature = "test-hooks")]
    {
        _observation.guard_time = start.map(|start| start.elapsed());
        _observation.qmask = guard.as_ref().map(PeakGuard::qmask);
    }
    let mut search = Search {
        metric,
        sp,
        guard,
        cur,
        terr,
        err: original_error,
        bytes: *base,
        #[cfg(test)]
        sweep_start: None,
        #[cfg(any(test, feature = "test-hooks"))]
        observation: _observation,
    };
    // The trial's order: the re-pick, then the sweeps from its winner (trial `refine_inner_body`).
    #[cfg(any(test, feature = "test-hooks"))]
    if let Some(seeds) = seeds.filter(|_| items & ITEM_REPICK != 0) {
        search.repick(seeds);
    }
    #[cfg(test)]
    let joint_first = search.observation.mutation == Some(Mutation::JointFirst);
    #[cfg(not(test))]
    let joint_first = false;
    #[cfg(test)]
    let sweeps =
        MAX_SWEEPS + usize::from(search.observation.mutation == Some(Mutation::NinthSweep));
    #[cfg(not(test))]
    let sweeps = MAX_SWEEPS;
    for _ in 0..sweeps {
        #[cfg(test)]
        if search.observation.mutation == Some(Mutation::StaleStart) {
            search.sweep_start = Some(search.cur);
        }
        #[cfg(test)]
        if items & (ITEM_NEIGH | ITEM_JOINT) != 0 {
            search.observation.counts.sweeps += 1;
        }
        let mut any = false;
        if joint_first && items & ITEM_JOINT != 0 {
            any |= search.joint();
        }
        if items & ITEM_NEIGH != 0 {
            any |= search.single(&DELTAS, 0);
        }
        if !joint_first && items & ITEM_JOINT != 0 {
            any |= search.joint();
        }
        if !any {
            break;
        }
    }
    search.finish(base, original_error)
}

#[cfg(test)]
pub(super) use tests::check_final_with_stale_score;
#[cfg(test)]
mod tests;
