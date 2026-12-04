//! Fixed endpoint descent for the BC6H Max routes.
//!
//! Each move prepares palettes and refreshes errors only for the regions it changed.
//! The model, source, palettes and candidate errors live on the stack.

use super::block::{
    decode, delta_fits, normalise_anchors, pack, palette, region_of, unpack, Model, MODES,
};
use super::guard::PeakGuard;
use super::metric::{fold, prepare_value, Hdr, InRange, Metric, PreparedValue, WideValue};
use crate::Rgb;

const DELTAS: [i32; 4] = [-1, 1, -2, 2];
const MAX_SWEEPS: usize = 8;

#[cfg(feature = "test-hooks")]
use super::metric::ValueAccumulator;
#[cfg(test)]
#[derive(Default)]
struct Trace {
    model: Option<Model>,
    accepted: [u32; 5],
}

#[derive(Default)]
struct Observation {
    #[cfg(test)]
    trace: Trace,

    #[cfg(feature = "test-hooks")]
    accumulator: Option<ValueAccumulator>,
    #[cfg(feature = "test-hooks")]
    qmask: Option<u16>,
    #[cfg(feature = "test-hooks")]
    guard_time: Option<std::time::Duration>,
}
/// Region 0's swapped orientation: `normalise_anchors` swaps region 0 when its anchor's index has the top bit set.
fn swap0(m: &Model) -> Model {
    let mut s = *m;
    s.ep[0].swap(0, 1);
    s
}

/// Re-indexes the texels of the regions in `rmask` (bit r = region r) to their best palette entry by the true error,
/// then `normalise_anchors`. Region 0's anchor (texel 0) takes the upper half only through the swap; when that swap
/// breaks a delta, it is limited to the lower half. Updates `terr` for the re-indexed texels. `false`: no valid
/// anchor form.
fn reindex_regions<M: Metric>(
    metric: &M,
    sp: &[M::SrcPre; 16],
    m: &mut Model,
    terr: &mut [M::Err; 16],
    rmask: u8,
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
    // texel 0's best lower-half entry, for the fallback
    let mut lower0 = (0u8, M::Err::default());
    for t in 0..16 {
        let r = region_of(m, t);
        if rmask & (1 << r) == 0 {
            continue;
        }
        let mut best = (0u8, metric.texel(&sp[t], &dp[r][0]));
        for (k, prepared) in dp[r][..n].iter().enumerate().skip(1) {
            let e = metric.texel(&sp[t], prepared);
            if e < best.1 {
                best = (k as u8, e);
            }
            if t == 0 && k + 1 == half {
                lower0 = best;
            }
        }
        m.idx[t] = best.0;
        terr[t] = best.1;
    }
    if let Some(nm) = normalise_anchors(m) {
        *m = nm;
        return true;
    }
    if rmask & 1 != 0 && usize::from(m.idx[0]) >= half {
        m.idx[0] = lower0.0;
        terr[0] = lower0.1;
        if let Some(nm) = normalise_anchors(m) {
            *m = nm;
            return true;
        }
    }
    false
}

/// The descent's current model, cached texel errors, block error and packed bytes.
struct Search<'a, M: Metric> {
    metric: &'a M,
    sp: &'a [M::SrcPre; 16],
    guard: Option<PeakGuard>,
    cur: Model,
    terr: [M::Err; 16],
    err: M::Err,
    bytes: [u8; 16],
    #[cfg(any(test, feature = "test-hooks"))]
    observation: &'a mut Observation,
}

impl<M: Metric> Search<'_, M> {
    /// Offers a move after re-indexing and anchor normalization. Keep the incumbent unless
    /// the new model improves its score, satisfies the original guard floors and packs.
    fn try_move(&mut self, mut cand: Model, rmask: u8, _kind: usize) -> bool {
        if !delta_fits(&cand) && (rmask & 1 == 0 || !delta_fits(&swap0(&cand))) {
            return false;
        }
        let mut terr = self.terr;
        let indexed = reindex_regions(self.metric, self.sp, &mut cand, &mut terr, rmask);
        #[cfg(feature = "test-hooks")]
        {
            self.observation.accumulator = M::VALUE_ACCUMULATOR;
        }
        if !indexed {
            return false;
        }
        let err = fold(&terr);
        if !self.metric.better(err, self.err)
            || self
                .guard
                .as_ref()
                .is_some_and(|guard| !guard.admits(&decode(&cand)))
        {
            return false;
        }
        let Ok(bytes) = pack(&cand) else {
            return false;
        };
        self.cur = cand;
        self.terr = terr;
        self.err = err;
        self.bytes = bytes;
        #[cfg(test)]
        {
            self.observation.trace.accepted[_kind] += 1;
        }
        true
    }

    /// The current model with `d` added to channel `c` of the listed endpoints (`(region, A|B)`, the `sign` of each
    /// delta); `None` when a code leaves `0..2^epb`.
    fn moved(&self, eps: &[(usize, usize, i32)], c: usize, d: i32) -> Option<Model> {
        let top = (1i32 << MODES[self.cur.mode as usize].epb) - 1;
        let mut m = self.cur;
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
        let top = (1i32 << MODES[self.cur.mode as usize].epb) - 1;
        let mut m = self.cur;
        for channel in &mut m.ep[r][e] {
            let v = i32::from(*channel) + d;
            if !(0..=top).contains(&v) {
                return None;
            }
            *channel = v as u16;
        }
        Some(m)
    }

    fn neigh(&mut self) -> bool {
        let regions = MODES[self.cur.mode as usize].regions as usize;
        let mut any = false;
        for r in 0..regions {
            for e in 0..2 {
                for c in 0..3 {
                    for d in DELTAS {
                        if let Some(m) = self.moved(&[(r, e, 1)], c, d) {
                            any |= self.try_move(m, 1 << r, 0);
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
    value_search(src, base, &mut Observation::default())
}

/// Refines a MaxPeak block with the fixed neighbor and joint moves and peak admission.
/// Source RGB is canonical unsigned finite binary16 with padding replicated.
/// The peak comes from the unpadded mip.
pub fn refine_hdr_block(src: &[Rgb; 16], base: &[u8; 16], mip_peak: f32) -> [u8; 16] {
    hdr_search(src, base, mip_peak, &mut Observation::default())
}

/// Reports the accumulator that evaluated candidate palettes, if re-indexing ran.
#[cfg(feature = "test-hooks")]
pub fn refine_value_block_with_accumulator(
    src: &[[f32; 3]; 16],
    base: &[u8; 16],
) -> ([u8; 16], Option<ValueAccumulator>) {
    let mut observation = Observation::default();
    let bytes = value_search(src, base, &mut observation);
    (bytes, observation.accumulator)
}

/// Returns the qualifying mask used by the guarded search, if the base was valid.
#[cfg(feature = "test-hooks")]
pub fn refine_hdr_block_with_mask(
    src: &[Rgb; 16],
    base: &[u8; 16],
    mip_peak: f32,
) -> ([u8; 16], Option<u16>) {
    let (out, mask, _) = refine_hdr_block_with_diagnostics(src, base, mip_peak, false);
    (out, mask)
}

/// Return the qualifying mask and optional guard setup duration with the refined bytes.
#[cfg(feature = "test-hooks")]
pub fn refine_hdr_block_with_diagnostics(
    src: &[Rgb; 16],
    base: &[u8; 16],
    mip_peak: f32,
    time_guard: bool,
) -> ([u8; 16], Option<u16>, std::time::Duration) {
    let mut observation = Observation {
        guard_time: time_guard.then_some(std::time::Duration::ZERO),
        ..Observation::default()
    };
    let out = hdr_search(src, base, mip_peak, &mut observation);
    (
        out,
        observation.qmask,
        observation.guard_time.unwrap_or_default(),
    )
}

fn value_search(src: &[[f32; 3]; 16], base: &[u8; 16], observation: &mut Observation) -> [u8; 16] {
    match prepare_value(src) {
        PreparedValue::Grid(sp) => refine::<_, false>(&InRange, &sp, base, None, observation),
        PreparedValue::Wide(sp) => refine::<_, false>(&WideValue, &sp, base, None, observation),
    }
}

fn hdr_search(
    src: &[Rgb; 16],
    base: &[u8; 16],
    mip_peak: f32,
    observation: &mut Observation,
) -> [u8; 16] {
    let metric = Hdr::new();
    let sp = src.map(|rgb| metric.src_pre(&rgb));
    refine::<_, true>(&metric, &sp, base, Some((src, mip_peak)), observation)
}

fn refine<M: Metric, const HDR: bool>(
    metric: &M,
    sp: &[M::SrcPre; 16],
    base: &[u8; 16],
    peak: Option<(&[Rgb; 16], f32)>,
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
        #[cfg(any(test, feature = "test-hooks"))]
        observation: _observation,
    };
    for _ in 0..MAX_SWEEPS {
        let mut any = false;
        if HDR {
            any |= search.neigh();
        }
        any |= search.joint();
        if !any {
            break;
        }
    }
    if search.bytes != *base
        && metric.better(metric.block_pre(sp, &decode(&search.cur)), original_error)
    {
        #[cfg(test)]
        {
            search.observation.trace.model = Some(search.cur);
        }
        search.bytes
    } else {
        *base
    }
}

#[cfg(test)]
mod tests;
