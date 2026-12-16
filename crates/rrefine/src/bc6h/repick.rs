//! The cheap mode and partition re-pick (plan Part 2, D8): the Rust reference the kernel's re-pick is tested against.
//!
//! A port of the combo trial's `refine-cheap` re-pick (`search.rs` `seed_code`, `rank_partitions`, `project_seed`,
//! `prepare_seed`, `polish_seed`, `consider_seed`, `repick`) at its measured knobs: 8 partitions, the 8 seeds with the
//! lowest unpolished error polished, 3 polish sweeps, one-orientation pruning and guard-aware re-index off. The seed
//! and polish re-indexes and the ranking's per-texel minimum use `Metric::select`, the exact pick (plan addenda r4).
//! Runs once per re-picked block; seeds live on the stack.

use super::block::{delta_fits, finished, pack, palette, region_of, Model, MODES};
use super::metric::{fold, Metric};
use super::search::{count, reindex_regions, Search, KIND_POLISH};
use crate::Rgb;

/// Two-region partitions kept from the ranking.
pub const REPICK_PARTS: usize = 8;
/// Seeds polished: those with the lowest unpolished error, ties to the earlier seed.
pub const REPICK_PTOP: usize = 8;
/// Polish sweeps per polished seed.
pub const REPICK_POLISH: u32 = 3;

/// D3D mode 10, the untransformed two-region mode the ranking scores every partition with.
const D3D_10: u8 = 9;
const TWO_REGION_MODES: std::ops::RangeInclusive<u8> = 0..=D3D_10;
const ONE_REGION_MODES: std::ops::Range<u8> = D3D_10 + 1..MODES.len() as u8;
/// Ten two-region modes per kept partition, then the best orientation of each of the four one-region modes.
const MAX_SEEDS: usize = REPICK_PARTS * 10 + 4;

/// The re-pick's knobs; tests set the trial's own to reproduce its counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RepickKnobs {
    pub(super) parts: usize,
    pub(super) ptop: usize,
    pub(super) polish: u32,
}

const PRODUCTION: RepickKnobs = RepickKnobs {
    parts: REPICK_PARTS,
    ptop: REPICK_PTOP,
    polish: REPICK_POLISH,
};

/// The lowest endpoint code nearest to a finite unsigned half at a BC6H endpoint precision.
pub(super) fn seed_code(h: u16, epb: u8) -> u16 {
    fn lower_bound(h: u16, epb: u8, mut hi: u32) -> u32 {
        let mut lo = 0;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if finished(mid as u16, epb) < h {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    let upper = lower_bound(h, epb, (1 << epb) - 1);
    if upper > 0 {
        let lower = finished((upper - 1) as u16, epb);
        if lower.abs_diff(h) <= finished(upper as u16, epb).abs_diff(h) {
            // At 16 bits several codes can finish to the same half.
            return if epb == 16 {
                lower_bound(lower, epb, upper - 1)
            } else {
                upper - 1
            } as u16;
        }
    }
    upper as u16
}

/// A region's per-channel minimum and maximum half.
type Bounds = [Rgb; 2];

fn bounds(src: &[Rgb; 16], regions: &[usize; 16]) -> [Bounds; 2] {
    let mut out = [[[u16::MAX; 3], [0; 3]]; 2];
    for (&rgb, &r) in src.iter().zip(regions) {
        for (c, v) in rgb.into_iter().enumerate() {
            out[r][0][c] = out[r][0][c].min(v);
            out[r][1][c] = out[r][1][c].max(v);
        }
    }
    out
}

fn quantise(bounds: Bounds, epb: u8) -> Bounds {
    bounds.map(|rgb| rgb.map(|h| seed_code(h, epb)))
}

/// R runs from minimum to maximum; G and B each pick a direction (bit 0 G, bit 1 B): the box's four diagonals.
fn orient(mut endpoints: Bounds, diagonal: usize) -> Bounds {
    for c in 1..3 {
        if diagonal & (1 << (c - 1)) != 0 {
            let [a, b] = &mut endpoints;
            std::mem::swap(&mut a[c], &mut b[c]);
        }
    }
    endpoints
}

struct Partition<E> {
    part: u8,
    score: E,
    bounds: [Bounds; 2],
    diagonals: [usize; 2],
}

/// Every partition scored on D3D mode 10 by the sum over its regions of the best diagonal's error (each texel at its
/// least-error palette entry, either half: untransformed endpoints can always swap for the anchor); sorted by score,
/// then partition.
fn rank_partitions<M: Metric>(search: &Search<'_, M>, src: &[Rgb; 16]) -> [Partition<M::Err>; 32] {
    let metric = search.metric;
    let mut ranked = std::array::from_fn(|part| {
        let mut m = Model {
            mode: D3D_10,
            part: part as u8,
            ep: [[[0; 3]; 2]; 2],
            idx: [0; 16],
        };
        let regions = std::array::from_fn(|t| region_of(&m, t));
        let bounds = bounds(src, &regions);
        let best: [(M::Err, usize); 2] = std::array::from_fn(|r| {
            let ep = quantise(bounds[r], MODES[usize::from(D3D_10)].epb);
            let mut best = None;
            for diagonal in 0..4 {
                m.ep[r] = orient(ep, diagonal);
                let pal = palette(&m, r);
                let dp: [M::DecPre; 8] = std::array::from_fn(|k| metric.dec_pre(&pal[k]));
                let mut err = M::Err::default();
                for (s, &region) in search.sp.iter().zip(&regions) {
                    if region == r {
                        err = err + metric.select(s, &dp, &mut search.hooks()).1;
                    }
                }
                if best.is_none_or(|(score, _)| err < score) {
                    best = Some((err, diagonal));
                }
            }
            best.expect("four diagonals")
        });
        Partition {
            part: m.part,
            score: best[0].0 + best[1].0,
            bounds,
            diagonals: best.map(|(_, d)| d),
        }
    });
    ranked.sort_unstable_by(|a, b| {
        a.score
            .partial_cmp(&b.score)
            .expect("finite scores")
            .then(a.part.cmp(&b.part))
    });
    ranked
}

/// Pulls a seed's non-base endpoints into its mode's delta window around region 0's A, by the shorter way round on a
/// wrapped window.
fn project_seed(m: &mut Model) {
    if delta_fits(m) {
        return;
    }
    let info = &MODES[usize::from(m.mode)];
    let mask = (1u32 << info.epb) - 1;
    let base = m.ep[0][0];
    for ep in m.ep[..usize::from(info.regions)]
        .iter_mut()
        .flatten()
        .skip(1)
    {
        for (c, code) in ep.iter_mut().enumerate() {
            let a = u32::from(base[c]);
            let half = 1u32 << (info.delta[c] - 1);
            let lo = (a + mask + 1 - half) & mask;
            let hi = (a + half - 1) & mask;
            let v = u32::from(*code);
            // A wrapped window is [0, hi] plus [lo, mask]. Compare distance in endpoint codes.
            *code = if lo <= hi {
                v.clamp(lo, hi)
            } else if v <= hi || v >= lo {
                v
            } else if v - hi <= lo - v {
                hi
            } else {
                lo
            } as u16;
        }
    }
}

#[derive(Clone, Copy)]
struct Seed<E> {
    model: Model,
    texel_errors: [E; 16],
    error: E,
    bytes: [u8; 16],
}

impl<M: Metric> Search<'_, M> {
    fn knobs(&self) -> RepickKnobs {
        #[cfg(test)]
        if let Some(knobs) = self.observation.knobs {
            return knobs;
        }
        PRODUCTION
    }

    fn prepare_seed(&mut self, mut model: Model) -> Option<Seed<M::Err>> {
        project_seed(&mut model);
        let mut texel_errors = [M::Err::default(); 16];
        count!(self, candidates);
        let mut hooks = self.hooks();
        if reindex_regions(
            self.metric,
            self.sp,
            &mut model,
            &mut texel_errors,
            0b11,
            &mut hooks,
        ) {
            if let Ok(bytes) = pack(&model) {
                return Some(Seed {
                    model,
                    error: fold(&texel_errors),
                    texel_errors,
                    bytes,
                });
            }
        }
        count!(self, unrepresentable);
        None
    }

    /// Up to `polish` sweeps of ±1 single-endpoint moves from the seed, under the block's guard.
    fn polish_seed(&mut self, seed: Seed<M::Err>, polish: u32) -> Seed<M::Err> {
        let mut local = Search {
            metric: self.metric,
            sp: self.sp,
            guard: self.guard,
            cur: seed.model,
            terr: seed.texel_errors,
            err: seed.error,
            bytes: seed.bytes,
            #[cfg(test)]
            sweep_start: None,
            observation: &mut *self.observation,
        };
        for _ in 0..polish {
            count!(local, sweeps);
            if !local.single(&[-1, 1], KIND_POLISH) {
                break;
            }
        }
        Seed {
            model: local.cur,
            texel_errors: local.terr,
            error: local.err,
            bytes: local.bytes,
        }
    }

    /// Keeps `cand` as the best seed when it beats the block's error from before the re-pick, the guard admits it, and
    /// its error is strictly below the best so far. `polished`: it is one of the polished seeds.
    fn consider_seed(
        &mut self,
        cand: Seed<M::Err>,
        best: &mut Option<Seed<M::Err>>,
        polished: bool,
    ) {
        #[cfg(test)]
        let unguarded = match self.observation.mutation {
            Some(super::search::Mutation::UnguardedPolished) => polished,
            Some(super::search::Mutation::UnguardedReserve) => !polished,
            _ => false,
        };
        #[cfg(not(test))]
        let unguarded = {
            let _ = polished;
            false
        };
        if !self.better(cand.error, self.err) || !(unguarded || self.admits(&cand.model)) {
            return;
        }
        if best.as_ref().is_none_or(|b| cand.error < b.error) {
            *best = Some(cand);
        }
    }

    /// Seeds every kept partition on the ten two-region modes and the best orientation of each one-region mode,
    /// polishes the `ptop` best, offers every seed in that order and installs the winner. `src`: the source as halves.
    pub(super) fn repick(&mut self, src: &[Rgb; 16]) {
        let knobs = self.knobs();
        let ranked = rank_partitions(self, src);
        #[cfg(test)]
        {
            self.observation.trace.ranked_parts = Some(std::array::from_fn(|p| ranked[p].part));
        }
        let mut seeds: [Option<Seed<M::Err>>; MAX_SEEDS] = [None; MAX_SEEDS];
        // The kernel's slot of each packed seed: it keeps a hole for a seed that does not prepare.
        let mut slots = [0u8; MAX_SEEDS];
        let mut n = 0;
        for (rank, p) in ranked.iter().take(knobs.parts).enumerate() {
            for mode in TWO_REGION_MODES {
                let epb = MODES[usize::from(mode)].epb;
                let ep =
                    std::array::from_fn(|r| orient(quantise(p.bounds[r], epb), p.diagonals[r]));
                let model = Model {
                    mode,
                    part: p.part,
                    ep,
                    idx: [0; 16],
                };
                if let Some(seed) = self.prepare_seed(model) {
                    seeds[n] = Some(seed);
                    slots[n] = 10 * rank as u8 + mode;
                    n += 1;
                }
            }
        }
        let whole = bounds(src, &[0; 16])[0];
        for mode in ONE_REGION_MODES {
            let ep = quantise(whole, MODES[usize::from(mode)].epb);
            let mut best_orientation: Option<Seed<M::Err>> = None;
            for d in 0..4 {
                let model = Model {
                    mode,
                    part: 0,
                    ep: [orient(ep, d), [[0; 3]; 2]],
                    idx: [0; 16],
                };
                if let Some(seed) = self.prepare_seed(model) {
                    if best_orientation
                        .as_ref()
                        .is_none_or(|b| seed.error < b.error)
                    {
                        best_orientation = Some(seed);
                    }
                }
            }
            if let Some(seed) = best_orientation {
                seeds[n] = Some(seed);
                slots[n] = 10 * REPICK_PARTS as u8 + mode - ONE_REGION_MODES.start;
                n += 1;
            }
        }
        let mut order: [usize; MAX_SEEDS] = std::array::from_fn(|i| i);
        let error = |i: usize| seeds[i].as_ref().expect("prepared").error;
        order[..n].sort_by(|&a, &b| {
            error(a)
                .partial_cmp(&error(b))
                .expect("finite errors")
                .then(a.cmp(&b))
        });
        let chosen = &order[..knobs.ptop.min(n)];
        let mut polish = [false; MAX_SEEDS];
        for &i in chosen {
            polish[i] = true;
        }
        self.observation.chosen = chosen.iter().map(|&i| slots[i]).collect();
        let mut best = None;
        for (i, seed) in seeds.iter_mut().take(n).enumerate() {
            let seed = seed.take().expect("prepared");
            let polished = polish[i] && knobs.polish > 0;
            let cand = if polished {
                self.polish_seed(seed, knobs.polish)
            } else {
                #[cfg(test)]
                if self.observation.mutation == Some(super::search::Mutation::PolishedOnly) {
                    continue;
                }
                seed
            };
            self.consider_seed(cand, &mut best, polished);
        }
        if let Some(seed) = best {
            self.cur = seed.model;
            self.terr = seed.texel_errors;
            self.err = seed.error;
            self.bytes = seed.bytes;
            count!(self, accepted);
            #[cfg(test)]
            {
                self.observation.trace.repicked += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests;
