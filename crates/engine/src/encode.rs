//! Compress (spec §5.6): one block row per rayon task; bc7e gets at most 64 blocks per call.
//!
//! Every block is encoded independently from its own 16 texels. MaxPeak blocks also read the shared peak
//! of the unpadded mip. RDO (Note LP) runs afterwards in `pipeline::encode_levels` and couples blocks
//! within stream units fixed by the full DDS layout. Rayon scheduling and worker count leave the bytes unchanged.
use crate::config::*;
use crate::grass::{unit_err, CS_GRASS_THRESHOLD, GRASS_GUARD_MARGIN};
use crate::ops::{domain_for, Domain};
use crate::profile::{self, Stage as Timing};
use crate::quantize::{Bc6hMipRef, EncoderInput};
// BC1, BC3, BC4 and BC5 blocks come from `bcenc`, the Rust port of rgbcx, byte-equal to it (Note HY7); its calls are
// written `bcenc::..`. The `BC45_RADIUS_*` constants are the engine's own, defined below.
use encoders_sys::bc7_fixup::{force_opaque_rotated, force_zero_alpha};
use encoders_sys::*;
use rayon::prelude::*;
use std::borrow::Cow;
use std::num::NonZeroU8;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Blocks per bc7e call (what the bench used).
const BC7_BLOCKS_PER_CALL: usize = 64;
/// Texels per 4x4 block.
const BLOCK_TEXELS: usize = 16;
/// Bytes per BC7 block.
const BC7_BLOCK_BYTES: usize = 16;

mod a1;
pub(crate) use a1::unsigned_route_at;
pub use a1::{route, route_at, A1Row, Bc7Route, A1_ADMITTED};

#[derive(Debug, Clone, Default)]
pub struct EncodeCtx {
    /// Stops an in-flight level at the next band boundary, or during the MaxPeak mip scan.
    pub cancel: Option<Arc<AtomicBool>>,
    /// [`route`] of the job, decided once per file before the mip loop: which kernel call BC7 bands make (Notes NL,
    /// PC4). `Std` by default, so a profile-only caller encodes the stock route.
    pub route: Bc7Route,
    /// The job writes alpha 0 on a complex `_m` (`ops::complex_alpha_zero` of the profile and the source); `false` keeps
    /// the profile-only route (Note NU2).
    pub alpha_zero: bool,
}

impl EncodeCtx {
    fn cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("cancelled")]
pub struct Cancelled;

pub fn bc7_level(e: Effort) -> Bc7Level {
    match e {
        Effort::Ultrafast => Bc7Level::Ultrafast,
        Effort::Fast => Bc7Level::Basic,
        Effort::Default => Bc7Level::Veryslow,
        Effort::Max => Bc7Level::Max,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bc6hRoute {
    Ispc(Bc6hLevel),
    MaxValue,
    MaxPeak,
}

pub fn bc6h_level(e: Effort) -> Bc6hRoute {
    Bc6hRoute::Ispc(match e {
        Effort::Ultrafast => Bc6hLevel::Veryfast,
        Effort::Fast => Bc6hLevel::Basic,
        Effort::Default => Bc6hLevel::VeryslowPeak,
        Effort::Max => return Bc6hRoute::MaxPeak,
    })
}

/// The alternate route for an in-range mip, if this effort and storage domain have one.
pub(crate) fn bc6h_value_route(effort: Effort, domain: Domain) -> Option<Bc6hRoute> {
    match (domain, effort) {
        (Domain::HdrSrgb, Effort::Max) => Some(Bc6hRoute::MaxValue),
        (Domain::HdrSrgb, Effort::Default) => Some(Bc6hRoute::Ispc(Bc6hLevel::VeryslowValue)),
        _ => None,
    }
}

pub(crate) fn bc6h_rgb_in_range(q: &[u16; 4]) -> bool {
    q[0] <= 0x3c00 && q[1] <= 0x3c00 && q[2] <= 0x3c00
}

fn canonical_bc6h_half(h: u16) -> u16 {
    match h {
        0..=0x7bff => h,
        0x7c00 => 0x7bff,
        _ => 0,
    }
}

fn canonical_bc6h_halves(px: &[[u16; 4]]) -> Cow<'_, [[u16; 4]]> {
    let Some(first) = px.iter().position(|&[r, g, b, _]| r.max(g).max(b) > 0x7bff) else {
        return Cow::Borrowed(px);
    };
    let mut halves = Vec::with_capacity(px.len());
    halves.extend_from_slice(&px[..first]);
    halves.extend(px[first..].iter().map(|&[r, g, b, a]| {
        [
            canonical_bc6h_half(r),
            canonical_bc6h_half(g),
            canonical_bc6h_half(b),
            a,
        ]
    }));
    Cow::Owned(halves)
}

/// Lets integration tests inspect the half codes before lossy BC6H encoding.
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub fn canonical_bc6h_halves_for_test(px: &[[u16; 4]]) -> Cow<'_, [[u16; 4]]> {
    canonical_bc6h_halves(px)
}

pub(crate) fn bc6h_route_for_canonical(
    effort: Effort,
    domain: Domain,
    px: &[[u16; 4]],
) -> Bc6hRoute {
    bc6h_value_route(effort, domain)
        .filter(|_| px.iter().all(bc6h_rgb_in_range))
        .unwrap_or_else(|| bc6h_level(effort))
}

/// Selects the per-mip route (Notes NC4 and NG). Only sRGB-encoded colour can take
/// a value route. The threshold is 1.0 in the stored RGB halves, after Max sanitization.
pub fn bc6h_level_for(p: &Profile, input: &[[u16; 4]]) -> Bc6hRoute {
    let effort = p.encoder.effort;
    let domain = domain_for(p);
    if effort != Effort::Max {
        return bc6h_route_for_canonical(effort, domain, input);
    }
    bc6h_value_route(effort, domain)
        .filter(|_| {
            input
                .iter()
                .all(|q| q[..3].iter().all(|&h| canonical_bc6h_half(h) <= 0x3c00))
        })
        .unwrap_or(Bc6hRoute::MaxPeak)
}

/// The least alpha that passes the texture's alpha test, the cutoff the BC3 alpha guard keeps texels on the right side
/// of (Note FM): `gt` t passes alpha >= t + 1, `ge` t passes alpha >= t. `threshold` is 1..=254 (policy refuses any other
/// value with CFG-INVALID, and a mesh threshold is clamped), so the result is 1..=255. The default (127, `gt`) gives 128.
pub fn alpha_cut(a: &AlphaSpec) -> u8 {
    let cut = match a.compare {
        AlphaCompare::Gt => a.threshold.saturating_add(1),
        AlphaCompare::Ge => a.threshold,
    };
    // rgbcx read cutoff 0 as "use 128", so a 0 here would silently guard the wrong test.
    debug_assert!(cut >= 1, "alpha threshold {} gives cutoff 0", a.threshold);
    cut
}

/// An [`alpha_cut`] as the BC3 encoder takes it (Note HY7). A 0, which policy rules out, stays the 128 that rgbcx
/// made of it, so no input changes its bytes.
fn bc3_cut(cut: u8) -> NonZeroU8 {
    NonZeroU8::new(cut).unwrap_or(NonZeroU8::new(128).unwrap())
}

/// The BC1 search depth `bcenc` encodes with (Note HY17).
fn bc1_search(s: Bc1Search) -> bcenc::Bc1Search {
    match s {
        Bc1Search::Default => bcenc::Bc1Search::Default,
        Bc1Search::Fast => bcenc::Bc1Search::Fast,
    }
}

/// Search radius of `encoder.bc45_search_radius = "fast"` (M6 Track D, DECISIONS Note T11): the smallest radius within
/// 0.1 dB of `default` on the bench corpus (docs/research/encoder-benchmark.md, "BC4/BC5 search radius").
pub const BC45_RADIUS_FAST: u32 = 4;
/// Search radius of `default`: the radius the bench used for `-3/-4/-5` (rdo_bc_params::m_bc345_search_rad = 5).
pub const BC45_RADIUS_DEFAULT: u32 = 5;
/// Start radius for the BC4-family Max search (bench `-hr10`, Note LI).
pub const BC45_RADIUS_MAX: u32 = 10;

const _: () = assert!(
    bcenc::MAX_SEARCH_RADIUS == BC45_RADIUS_MAX,
    "bcenc's Max starts at the engine's radius 10"
);

#[cfg(test)]
#[path = "../../bcenc/tests/support/pins.rs"]
mod test_pins;

/// The radius of the radius search. `Max` starts with that radius-10 search and then runs the pair search
/// (`bcenc::*_max`), so it reads 10 too; not a rank (`api::radius_rank` orders the four values).
pub fn radius(r: SearchRadius) -> u32 {
    match r {
        SearchRadius::Default => BC45_RADIUS_DEFAULT,
        SearchRadius::Max => BC45_RADIUS_MAX,
        SearchRadius::Fast => BC45_RADIUS_FAST,
    }
}

/// The bc7e tune a BC7 profile's encoder settings give (spec D5; Note LR, LR8), or `None` for the plain call:
/// - weights: Note CP: perceptual uses bc7e's own weights, so it wins over `bc7_weights`; an `alphaN` passes its
///   `[1, 1, 1, N]` (x1-form: bc7e ranks every linear call as x16 would, LR15), unset and `linear` keep the level's.
///   An A1 band (Note NL3) drops them: its weighted call takes the per-block tuple, whose alpha is `100·N` (NL2).
/// - `exact_constants`: the channel guard's R, G and B (`None` when none is guarded); A is `Bc7Params::exact_opaque`.
/// - `flat_tolerance`: `Some(Data)` for `data`; `default` keeps the level's T_d.
///
/// The guard and the tolerance apply under perceptual too (BC7-O16, O20): they are constraints, not weightings, and
/// the tuned entry starts from the level's perceptual params.
fn bc7_tune(e: &EncoderSpec) -> Option<Bc7Tune> {
    let mask = e.channel_guard.mask();
    let t = Bc7Tune {
        weights: e
            .bc7_weights
            .filter(|w| !e.perceptual && *w != Bc7Weights::Linear)
            .map(Bc7Weights::weights),
        exact_constants: (mask != 0).then_some(mask),
        flat_tolerance: match e.bc7_flat_tolerance {
            crate::config::Bc7FlatTolerance::Default => None,
            crate::config::Bc7FlatTolerance::Data => Some(encoders_sys::Bc7FlatTolerance::Data),
        },
        signed_partitions: false,
    };
    (t != Bc7Tune::default()).then_some(t)
}

/// Encode one band (one block row) of an LDR image. `b` holds 16 texels per block (see
/// `gather_blocks`), `o` the matching output bytes.
///
/// BC7 blocks whose input alpha is 255 throughout (spec §5.6, §5.8):
/// - Rotated mode 4/5 blocks always get the lossless rotated-slot fix, whatever `alpha.exact_opaque`
///   and the alpha policy (fix batch 41), as the guarantee behind `remove`. Before bc7e patch 0005 bc7e could decode
///   such a block's alpha well below 254 (239 on white noise); since 0005 (Q2t) the four probe inputs give none (0 of
///   1210 to 2310 rotated blocks at veryslow, basic, slowest and max on SSE2, AVX2 and AVX-512; Note LR6).
/// - `alpha.exact_opaque`, the channel guard's A (bc7e's exact-constants mask bit 3, Note LR, LR17), reaches these
///   blocks only through mode 6, whose p-bits it forces so alpha decodes 255: the part that costs RGB. With it off,
///   mode 6 is the only source of alpha 254.
///
/// In blocks with alpha, A keeps a subset whose alpha is 0 or 255 throughout exact wherever bc7e finds such a
/// solution, above any guarded R, G or B ([`bc7_tune`]).
///
/// A complex `_m` written with alpha 0 (`complex_material`, parallax off, alpha kept: `ops::complex_alpha_zero`) takes A
/// whatever `alpha.exact_opaque` says (BC7-O29 (e2), Note LR, LR18): the file has no opaque block, so A only ranks
/// alpha in its alpha blocks, and bc7e keeps alpha 0 itself. The exact-0 fix after the encode then rewrites only a
/// block whose alpha still decodes above 0 ([`bc7_opaque_fix`]). A parallax-on `_m` whose source has no alpha
/// takes the same route through `EncodeCtx::alpha_zero` (Note NU2).
///
/// On route `Nm` (Note NL) each block takes its own direction weights ([`a1::tuple`]) through the weighted entry, with
/// the band's tune minus its weights: an `alphaN` setting's N goes into the tuple's alpha weight instead. On `PdmSigned`
/// (Notes PC4, PC6) the band's tune also asks for the signed partition estimate.
fn encode_bc7_band(
    b: &[[u8; 4]],
    o: &mut [u8],
    p: &Profile,
    level: Bc7Level,
    route: Bc7Route,
    alpha_zero: bool,
) {
    let e = &p.encoder;
    // The channel guard's A (Note LR, LR17), or the alpha-0 `_m` route. The pipeline always resolves `alpha.parallax`
    // for an `_m` (policy sets it from the analysis unless explicit), so `zero_fix`'s `!= Some(true)` and this
    // `== Some(false)` agree there.
    let params = Bc7Params {
        level,
        perceptual: e.perceptual,
        exact_opaque: p.alpha.exact_opaque || alpha_zero || crate::ops::complex_alpha_zero(p, true),
    };
    // Resolved once per band, before the 64-block calls.
    let tune = match route {
        Bc7Route::PdmSigned => Some(Bc7Tune {
            signed_partitions: true,
            ..bc7_tune(e).unwrap_or_default()
        }),
        Bc7Route::Nm | Bc7Route::Pdm | Bc7Route::Std => bc7_tune(e),
    };
    let chunks = o
        .chunks_mut(BC7_BLOCKS_PER_CALL * BC7_BLOCK_BYTES)
        .zip(b.chunks(BC7_BLOCKS_PER_CALL * BLOCK_TEXELS));
    if route == Bc7Route::Nm {
        let tune = Bc7Tune {
            weights: None,
            ..tune.unwrap_or_default()
        };
        let n = a1::alpha_n(p);
        let mut weights = [[0u32; 4]; BC7_BLOCKS_PER_CALL];
        for (oc, bc) in chunks {
            let k = bc.len() / BLOCK_TEXELS;
            for (slot, block) in weights.iter_mut().zip(bc.as_chunks::<BLOCK_TEXELS>().0) {
                *slot = a1::tuple(block, n);
            }
            bc7e_compress_blocks_weighted(bc, oc, params, tune, &weights[..k]);
        }
    } else {
        for (oc, bc) in chunks {
            match tune {
                Some(t) => bc7e_compress_blocks_tuned(bc, oc, params, t),
                None => bc7e_compress_blocks(bc, oc, params),
            }
        }
    }
    bc7_opaque_fix(o, b, zero_fix(p) || alpha_zero);
}

fn encode_band(b: &[[u8; 4]], o: &mut [u8], p: &Profile, route: Bc7Route, alpha_zero: bool) {
    let e = &p.encoder;
    match p.format {
        Format::Bc7 => encode_bc7_band(b, o, p, bc7_level(e.effort), route, alpha_zero),
        f => {
            let bs = f.block_bytes().expect("block format");
            let max = e.bc45_search_radius == SearchRadius::Max;
            let bc1s = bc1_search(e.bc1_search);
            let channel = p.bc1_channel_applies();
            let four_colour_only = p.bc1_four_colour_only();
            // A closure: `alpha_cut` asserts a cut of 1 or more, which only BC3 needs.
            let cut = || bc3_cut(alpha_cut(&p.alpha));
            for (blk, src) in o.chunks_mut(bs).zip(b.chunks(BLOCK_TEXELS)) {
                let src: &[[u8; 4]; 16] = src.try_into().unwrap();
                match f {
                    Format::Bc1 if four_colour_only => {
                        let colour = if channel {
                            bcenc::bc1_encode_block_channel_four_with(src, bc1s)
                        } else {
                            bcenc::bc1_encode_block_with(src, false, e.perceptual, bc1s)
                        };
                        blk.copy_from_slice(&colour);
                    }
                    // Note FM: with `bc1_alpha` quantise cut the alpha to 0/255; texels below 128 go transparent.
                    // Without it rgbcx ignores alpha.
                    Format::Bc1 if e.bc1_alpha => {
                        // Precondition: `quantize::to_encoder_input` already cut the alpha, so 128 only splits 0 from 255.
                        debug_assert!(
                            src.iter().all(|t| matches!(t[3], 0 | 255)),
                            "BC1 1-bit alpha input not cut to 0/255"
                        );
                        let mask = src
                            .iter()
                            .enumerate()
                            .fold(0u16, |m, (i, t)| m | (u16::from(t[3] < 128) << i));
                        blk.copy_from_slice(&bcenc::bc1_encode_block_alpha_with(
                            src,
                            mask,
                            e.perceptual,
                            bc1s,
                        ))
                    }
                    Format::Bc1 if channel => {
                        blk.copy_from_slice(&bcenc::bc1_encode_block_channel_with(src, bc1s))
                    }
                    // FM42: `perceptual` weights the BC1 colour error by Rec.709 luma (BC3's colour block too).
                    Format::Bc1 => blk.copy_from_slice(&bcenc::bc1_encode_block_with(
                        src,
                        true,
                        e.perceptual,
                        bc1s,
                    )),
                    Format::Bc3 if max && channel => blk.copy_from_slice(
                        &bcenc::bc3_encode_block_max_channel_with(src, cut(), bc1s),
                    ),
                    Format::Bc3 if channel => {
                        blk.copy_from_slice(&bcenc::bc3_encode_block_channel_with(
                            src,
                            radius(e.bc45_search_radius),
                            cut(),
                            bc1s,
                        ))
                    }
                    Format::Bc3 if max => blk.copy_from_slice(&bcenc::bc3_encode_block_max_with(
                        src,
                        cut(),
                        e.perceptual,
                        bc1s,
                    )),
                    Format::Bc3 => blk.copy_from_slice(&bcenc::bc3_encode_block_with(
                        src,
                        radius(e.bc45_search_radius),
                        cut(),
                        e.perceptual,
                        bc1s,
                    )),
                    // Every single-channel sub-type (envmask, height, msn_specular) keeps its map in R.
                    Format::Bc4 if max => blk.copy_from_slice(&bcenc::bc4_encode_block_max(src, 0)),
                    Format::Bc4 => blk.copy_from_slice(&bcenc::bc4_encode_block(
                        src,
                        0,
                        radius(e.bc45_search_radius),
                    )),
                    Format::Bc5 if max => blk.copy_from_slice(&bcenc::bc5_encode_block_max(src)),
                    Format::Bc5 => blk.copy_from_slice(&bcenc::bc5_encode_block(
                        src,
                        radius(e.bc45_search_radius),
                    )),
                    Format::Bc7
                    | Format::Bc6hUf16
                    | Format::Rgba8
                    | Format::Rgb8
                    | Format::R8
                    | Format::Rg8
                    | Format::Rgba16f => unreachable!("handled elsewhere"),
                }
            }
        }
    }
}

/// The exact-0 alpha fix is for the complex `_m` written with alpha 0 only; parallax on keeps the source alpha as
/// data, byte for byte as before (DECISIONS AH1), unless the job has no source alpha (`EncodeCtx::alpha_zero`, Note NU2).
fn zero_fix(p: &Profile) -> bool {
    p.subtype == Subtype::ComplexMaterial && p.alpha.parallax != Some(true)
}

/// The BC7 opaque fix-ups on blocks `o` whose source texels `b` (16 per
/// block) have alpha 255 throughout: the lossless rotated mode 4/5 fix. With `zero`, blocks whose source alpha is 0
/// throughout get the exact-0 fix (DECISIONS AH1: bc7e's mode-6 p-bit can decode them as 1), which rewrites a block
/// only if its alpha decodes above 0 at some texel (the gate in `force_zero_alpha`, Note LR, LR18). It runs once per
/// block of every mip, and only an all-0 source block pays for the gate's decode.
fn bc7_opaque_fix(o: &mut [u8], b: &[[u8; 4]], zero: bool) {
    for (blk, src) in o.chunks_mut(BC7_BLOCK_BYTES).zip(b.chunks(BLOCK_TEXELS)) {
        if zero && src.iter().all(|t| t[3] == 0) {
            force_zero_alpha(blk.try_into().unwrap());
        } else if src.iter().all(|t| t[3] == 255) {
            let blk: &mut [u8; 16] = blk.try_into().unwrap();
            // Rotated mode 4/5 carry alpha in a colour endpoint pair, which the native flag does not cover.
            // Lossless for RGB, so it runs with the flag off.
            force_opaque_rotated(blk);
        }
    }
}

/// Uncompressed level bytes (DECISIONS S4): `rgba8` as B8G8R8A8, `rgb8` as B8G8R8 (Note FM38), `r8` as R,
/// `rg8` as R then G, `rgba16f` as four little-endian halves per texel. Rows are tightly packed (pitch
/// `w * bytes_per_pixel`).
pub(crate) fn pack_uncompressed(input: &EncoderInput, format: Format) -> Vec<u8> {
    match (input, format) {
        (EncoderInput::Ldr(px), Format::Rgba8) => {
            px.iter().flat_map(|p| [p[2], p[1], p[0], p[3]]).collect()
        }
        (EncoderInput::Ldr(px), Format::Rgb8) => {
            px.iter().flat_map(|p| [p[2], p[1], p[0]]).collect()
        }
        (EncoderInput::Ldr(px), Format::R8) => px.iter().map(|p| p[0]).collect(),
        (EncoderInput::Ldr(px), Format::Rg8) => px.iter().flat_map(|p| [p[0], p[1]]).collect(),
        (EncoderInput::Hdr(px), Format::Rgba16f) => px
            .iter()
            .flat_map(|p| p.iter().flat_map(|h| h.to_le_bytes()))
            .collect(),
        _ => unreachable!("encode_level_with checks the input kind against the format"),
    }
}

/// Pad a row-major half image to a multiple of 4 in both directions by edge replication.
/// Borrows `px` when both dimensions are already multiples of 4.
fn pad_hdr(px: &[[u16; 4]], w: u32, h: u32) -> (Cow<'_, [[u16; 4]]>, u32, u32) {
    assert!(w > 0 && h > 0, "empty image");
    assert_eq!(
        px.len(),
        w as usize * h as usize,
        "pixel count does not match width*height"
    );
    let (pw, ph) = (w.div_ceil(4) * 4, h.div_ceil(4) * 4);
    if (pw, ph) == (w, h) {
        return (Cow::Borrowed(px), w, h);
    }
    let mut out = Vec::with_capacity(pw as usize * ph as usize);
    for y in 0..ph {
        for x in 0..pw {
            out.push(px[(y.min(h - 1) as usize) * w as usize + x.min(w - 1) as usize]);
        }
    }
    (Cow::Owned(out), pw, ph)
}

/// Compress one `w` x `h` level to `p.format`: blocks in raster order,
/// `ceil(w/4) * ceil(h/4) * block_bytes` bytes. Levels smaller than a block (2x2, 1x1, or a
/// non-multiple-of-4 edge) are padded to whole 4x4 blocks by edge replication (`gather_blocks`
/// for LDR, `pad_hdr` for BC6H). Cancellation is checked before each band and once more at the end.
///
/// Panics if `input` does not match `p.format` (HDR input exactly for BC6H and RGBA16F; uncompressed
/// formats are packed, not encoded) or `w * h` pixels. Both are programmer-error invariants, not
/// user-reachable: `quantize::to_encoder_input` yields HDR input iff the format is HDR, and the level's
/// pixel count comes from the mip chain.
pub fn encode_level(
    input: &EncoderInput,
    w: u32,
    h: u32,
    p: &Profile,
    ctx: &EncodeCtx,
) -> Result<Vec<u8>, Cancelled> {
    encode_level_with(input, w, h, p, ctx.route, ctx.alpha_zero, &|| {
        ctx.cancelled()
    })
}

/// `encode_level` with the cancellation probe as a closure (called before each band and at the end).
fn encode_level_with(
    input: &EncoderInput,
    w: u32,
    h: u32,
    p: &Profile,
    route: Bc7Route,
    alpha_zero: bool,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Vec<u8>, Cancelled> {
    assert_eq!(
        matches!(input, EncoderInput::Hdr(_)),
        p.format.is_hdr(),
        "encoder input kind does not match format {:?}",
        p.format
    );
    if !p.format.is_block() {
        let n = match input {
            EncoderInput::Ldr(v) => v.len(),
            EncoderInput::Hdr(v) => v.len(),
        };
        assert_eq!(
            n,
            w as usize * h as usize,
            "pixel count does not match width*height"
        );
        return if cancelled() {
            Err(Cancelled)
        } else {
            Ok({
                let _span = profile::span(Timing::EncodePack);
                pack_uncompressed(input, p.format)
            })
        };
    }
    // Set when any band is skipped, so its zero-filled output can never be returned, whatever the
    // probe reads at the end (a shared flag may be cleared by another holder).
    let skipped = AtomicBool::new(false);
    let go = || {
        let stop = cancelled();
        if stop {
            skipped.store(true, Ordering::Relaxed);
        }
        !stop
    };
    let out = match input {
        EncoderInput::Ldr(px) => {
            let blocks = {
                let _span = profile::span(Timing::EncodeGather);
                gather_blocks(px, w, h)
            };
            let (bw, bs) = (
                w.div_ceil(4) as usize,
                p.format.block_bytes().expect("block format"),
            );
            let mut out = vec![0u8; blocks.len() / BLOCK_TEXELS * bs];
            let rows = out
                .par_chunks_mut(bw * bs)
                .zip(blocks.par_chunks(bw * BLOCK_TEXELS))
                .filter(|_| go());
            let encode = |(o, b): (&mut [u8], &[[u8; 4]])| {
                encode_band(b, o, p, route, alpha_zero);
            };
            match profile::capture() {
                None => rows.for_each(encode),
                Some(cap) => {
                    let _join = profile::span(Timing::RowJoin);
                    rows.for_each(|row| {
                        let _row = cap.span(Timing::EncodeBand);
                        encode(row);
                    });
                }
            }
            if p.subtype == Subtype::ComplexGrass
                && p.format == Format::Bc7
                && !skipped.load(Ordering::Relaxed)
            {
                guard_grass_corner(&mut out, &blocks, w, h, p);
            }
            out
        }
        EncoderInput::Hdr(px) => {
            let effort = p.encoder.effort;
            let px = if effort == Effort::Max {
                canonical_bc6h_halves(px)
            } else {
                Cow::Borrowed(px.as_slice())
            };
            let route = bc6h_route_for_canonical(effort, domain_for(p), &px);
            return encode_bc6h_mip(
                &px,
                w,
                h,
                route,
                None,
                cancelled,
                #[cfg(feature = "test-hooks")]
                None,
            );
        }
    };
    if skipped.load(Ordering::Relaxed) || cancelled() {
        Err(Cancelled)
    } else {
        Ok(out)
    }
}

/// Encode an input whose BC6H halves and per-mip route are already prepared.
pub(crate) fn encode_prepared_level(
    input: &EncoderInput,
    bc6h: Option<&Bc6hMipRef>,
    w: u32,
    h: u32,
    p: &Profile,
    ctx: &EncodeCtx,
) -> Result<Vec<u8>, Cancelled> {
    let Some(bc6h) = bc6h else {
        return encode_level(input, w, h, p, ctx);
    };
    let EncoderInput::Hdr(halves) = input else {
        unreachable!("prepared BC6H input must be half-float");
    };
    encode_bc6h_mip(
        halves,
        w,
        h,
        bc6h.route,
        bc6h.stored_rgb.as_deref(),
        &|| ctx.cancelled(),
        #[cfg(feature = "test-hooks")]
        None,
    )
}

/// The encoder input and size of each mip `job`'s export encodes, from the export's own preparation (Note NL's
/// written-DDS witnesses build their expected payload from it).
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub fn encoder_inputs_for_test(job: &crate::policy::ResolvedJob) -> Vec<(u32, u32, EncoderInput)> {
    use crate::pipeline::{prepare, FileTracker, Keep};
    let prep = prepare(
        job,
        &crate::api::CancelToken::default(),
        &FileTracker::default(),
        Keep::Encode,
    )
    .expect("the job prepares");
    let dims = prep.dims[prep.first_level..].to_vec();
    prep.inputs
        .into_iter()
        .zip(dims)
        .map(|(input, (w, h))| (w, h, input))
        .collect()
}

#[cfg(feature = "test-hooks")]
#[derive(Debug, Clone, Copy, Default)]
pub struct Bc6hProbeOptions {
    pub target: Option<IspcTarget>,
    pub base_only: bool,
    pub capture_base: bool,
    /// Per block, raster order: `None` for a base that does not unpack, else MaxValue's metric choice
    /// (`rrefine::bc6h::value_grid_source`) or MaxPeak's qualification mask.
    pub observe_blocks: bool,
    pub time_phases: bool,
    /// MaxValue and MaxPeak refine every block with `rrefine`'s per-block search (the kernel's oracle) instead of the
    /// kernel.
    pub rust_refine: bool,
    /// The refine items of MaxValue and MaxPeak mips instead of production's (`None`). `MaxRepick` (items `0x18` and
    /// `0x1A`) runs the two-pass flow: a base pass, then the refine with the re-pick on every block the skip keeps
    /// (`rrefine::bc6h::skips_repick` against the mip's `skip_threshold`); `Max` (`0x08` and `0x0A`) refines each band
    /// right after its base. With `rust_refine`, `rrefine`'s search refines each block under the same items and flags.
    pub items: Option<Bc6hRefineItems>,
    /// Sets `EncodeCtx::cancel`, which must be given, at that point of the run.
    pub cancel_at: Option<Bc6hCancelAt>,
}

#[cfg(feature = "test-hooks")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bc6hCancelAt {
    /// Once `n` bands have finished their refine.
    AfterBands(usize),
    /// Once the base pass of a mip that re-picks has finished, before any band refines; never on a mip without one.
    AfterBasePass,
}

#[cfg(feature = "test-hooks")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bc6hBlockObservation {
    Value(rrefine::bc6h::ValueAccumulator),
    Peak(u16),
}

#[cfg(feature = "test-hooks")]
#[derive(Debug, Default)]
pub struct Bc6hPhaseTimes {
    pub prepare: std::time::Duration,
    pub peak_and_mask: std::time::Duration,
    pub ispc: std::time::Duration,
    pub refine: std::time::Duration,
}

#[cfg(feature = "test-hooks")]
pub struct Bc6hProbeOutput {
    pub route: Bc6hRoute,
    pub payload: Vec<u8>,
    pub base: Option<Vec<u8>>,
    pub blocks: Option<Vec<Option<Bc6hBlockObservation>>>,
    /// Sum of CPU-side phase durations across all bands.
    pub phases: Option<Bc6hPhaseTimes>,
}

#[cfg(feature = "test-hooks")]
struct Bc6hProbe {
    options: Bc6hProbeOptions,
    base: Option<std::sync::Mutex<Vec<u8>>>,
    blocks: Option<std::sync::Mutex<Vec<Option<Bc6hBlockObservation>>>>,
    phases: Option<std::sync::Mutex<Bc6hPhaseTimes>>,
    cancel: Option<Arc<AtomicBool>>,
    bands_done: std::sync::atomic::AtomicUsize,
}

#[cfg(feature = "test-hooks")]
impl Bc6hProbe {
    /// Called as each band finishes; raises the cancel flag at `cancel_at`.
    fn band_done(&self) {
        if let (Some(Bc6hCancelAt::AfterBands(n)), Some(flag)) =
            (self.options.cancel_at, self.cancel.as_ref())
        {
            if self.bands_done.fetch_add(1, Ordering::Relaxed) + 1 == n {
                flag.store(true, Ordering::Relaxed);
            }
        }
    }

    /// Called once the base pass of a re-picking mip has finished; raises the cancel flag at `AfterBasePass`.
    fn base_pass_done(&self) {
        if let (Some(Bc6hCancelAt::AfterBasePass), Some(flag)) =
            (self.options.cancel_at, self.cancel.as_ref())
        {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

/// Parity runner entry for already-stored RGB. The ordinary encoder uses the
/// same preparation and band encode. Block observations are in raster order.
#[cfg(feature = "test-hooks")]
pub fn encode_bc6h_stored_for_test(
    rgb: impl ExactSizeIterator<Item = [f32; 3]>,
    w: u32,
    h: u32,
    domain: Domain,
    effort: Effort,
    options: Bc6hProbeOptions,
    ctx: &EncodeCtx,
) -> Result<Bc6hProbeOutput, Cancelled> {
    use std::sync::Mutex;
    use std::time::Instant;

    let start = options.time_phases.then(Instant::now);
    let mip = crate::quantize::prepare_bc6h_mip_from_stored(rgb, domain, effort);
    let phases = start.map(|start| {
        Mutex::new(Bc6hPhaseTimes {
            prepare: start.elapsed(),
            ..Default::default()
        })
    });
    let blocks = w.div_ceil(4) as usize * h.div_ceil(4) as usize;
    let probe = Bc6hProbe {
        options,
        base: options
            .capture_base
            .then(|| Mutex::new(vec![0; blocks * 16])),
        blocks: options
            .observe_blocks
            .then(|| Mutex::new(vec![None; blocks])),
        phases,
        cancel: options.cancel_at.map(|_| {
            ctx.cancel
                .clone()
                .expect("Bc6hProbeOptions::cancel_at needs EncodeCtx::cancel")
        }),
        bands_done: Default::default(),
    };
    let route = mip.scoring.route;
    let payload = encode_bc6h_mip(
        &mip.halves,
        w,
        h,
        route,
        mip.scoring.stored_rgb.as_deref(),
        &|| ctx.cancelled(),
        Some(&probe),
    )?;
    Ok(Bc6hProbeOutput {
        route,
        payload,
        base: probe.base.map(|v| v.into_inner().unwrap()),
        blocks: probe.blocks.map(|v| v.into_inner().unwrap()),
        phases: probe.phases.map(|v| v.into_inner().unwrap()),
    })
}

/// Exposure-major little-endian f64 tone scores from the live production lookup.
#[cfg(feature = "test-hooks")]
pub use rrefine::bc6h::tone_table_bytes as bc6h_tone_table_bytes_for_test;

fn bc6h_block<T: Copy>(pixels: &[T], w: usize, h: usize, x: usize, y: usize) -> [T; 16] {
    std::array::from_fn(|i| pixels[(y + i / 4).min(h - 1) * w + (x + i % 4).min(w - 1)])
}

/// MaxValue's source for block `x` of band `band`: the stored values before half rounding where the mip has them
/// (`reference`, `w` x `h`, unpadded), else the band's padded halves (`rows`, `width` wide) widened.
fn bc6h_value_block(
    reference: Option<&[[f32; 3]]>,
    (w, h): (u32, u32),
    rows: &[[u16; 4]],
    width: usize,
    band: usize,
    x: usize,
) -> [[f32; 3]; 16] {
    if let Some(reference) = reference {
        bc6h_block(reference, w as usize, h as usize, x * 4, band * 4)
    } else {
        bc6h_block(rows, width, 4, x * 4, 0)
            .map(|[r, g, b, _]| [r, g, b].map(|h| half::f16::from_bits(h).to_f32()))
    }
}

/// The refine items production Max runs on MaxValue and MaxPeak mips: the re-pick, then the Max search (Note NN), in the
/// two-pass flow (plan D8). Each route's record name moves with its items (`encoders_sys::versions`).
const BC6H_MAX_ITEMS: Bc6hRefineItems = Bc6hRefineItems::MaxRepick;

/// Runs `encode` on every band of `bands`, under the profiler's band spans when it is capturing.
fn for_each_band<I: ParallelIterator>(bands: I, encode: impl Fn(I::Item) + Sync + Send) {
    match profile::capture() {
        None => bands.for_each(encode),
        Some(cap) => {
            let _join = profile::span(Timing::RowJoin);
            bands.for_each(|band| {
                let _band = cap.span(Timing::EncodeBand);
                encode(band);
            });
        }
    }
}

fn encode_bc6h_mip(
    halves: &[[u16; 4]],
    w: u32,
    h: u32,
    route: Bc6hRoute,
    reference: Option<&[[f32; 3]]>,
    cancelled: &(dyn Fn() -> bool + Sync),
    #[cfg(feature = "test-hooks")] probe: Option<&Bc6hProbe>,
) -> Result<Vec<u8>, Cancelled> {
    use rrefine::bc6h::{mip_peak, peak_qmask};
    #[cfg(feature = "test-hooks")]
    use std::time::{Duration, Instant};

    let (padded, pw, ph) = pad_hdr(halves, w, h);
    let level = match route {
        Bc6hRoute::Ispc(level) => level,
        Bc6hRoute::MaxValue => Bc6hLevel::MaxValue,
        Bc6hRoute::MaxPeak => Bc6hLevel::VeryslowPeak,
    };
    #[cfg(feature = "test-hooks")]
    let run_refine = !probe.is_some_and(|p| p.options.base_only);
    #[cfg(not(feature = "test-hooks"))]
    let run_refine = true;

    #[cfg(feature = "test-hooks")]
    let phase_times = probe.and_then(|probe| probe.phases.as_ref());
    #[cfg(feature = "test-hooks")]
    let start_peak = phase_times.map(|_| Instant::now());
    let peak = if run_refine && route == Bc6hRoute::MaxPeak {
        Some(mip_peak(halves, w as usize, cancelled).ok_or(Cancelled)?)
    } else {
        None
    };
    #[cfg(feature = "test-hooks")]
    if let Some((phases, start)) = phase_times.zip(start_peak) {
        phases.lock().unwrap().peak_and_mask = start.elapsed();
    }

    let width = pw as usize;
    let band_bytes = width * 4;
    let refining = run_refine && !matches!(route, Bc6hRoute::Ispc(_));
    #[cfg(feature = "test-hooks")]
    let items = probe
        .and_then(|p| p.options.items)
        .unwrap_or(BC6H_MAX_ITEMS);
    #[cfg(not(feature = "test-hooks"))]
    let items = BC6H_MAX_ITEMS;
    let repick = refining && items == Bc6hRefineItems::MaxRepick;
    #[cfg(feature = "test-hooks")]
    let target = probe.and_then(|p| p.options.target);
    #[cfg(not(feature = "test-hooks"))]
    let target: Option<IspcTarget> = None;

    let base_band = |o: &mut [u8], rows: &[[u16; 4]]| {
        #[cfg(feature = "test-hooks")]
        let start_ispc = phase_times.map(|_| Instant::now());
        if let Some(target) = target {
            bc6h_compress_rows_on(rows, pw, 4, o, level, target);
        } else {
            bc6h_compress_rows(rows, pw, 4, o, level);
        }
        #[cfg(feature = "test-hooks")]
        if let Some((phases, start)) = phase_times.zip(start_ispc) {
            phases.lock().unwrap().ispc += start.elapsed();
        }
    };
    // Plan D8's skip input: per block of the band, the base's error per metric term (`None` for a base that does not
    // unpack or a Wide MaxValue block).
    let band_naturals = |band: usize, o: &[u8], rows: &[[u16; 4]], naturals: &mut [Option<f64>]| {
        #[cfg(feature = "test-hooks")]
        let start = phase_times.map(|_| Instant::now());
        for (x, (base, natural)) in o.as_chunks::<16>().0.iter().zip(naturals).enumerate() {
            *natural = match route {
                Bc6hRoute::MaxValue => rrefine::bc6h::value_natural(
                    &bc6h_value_block(reference, (w, h), rows, width, band, x),
                    base,
                ),
                _ => rrefine::bc6h::hdr_natural(
                    &bc6h_block(rows, width, 4, x * 4, 0).map(|[r, g, b, _]| [r, g, b]),
                    base,
                ),
            };
        }
        #[cfg(feature = "test-hooks")]
        if let Some((phases, start)) = phase_times.zip(start) {
            phases.lock().unwrap().refine += start.elapsed();
        }
    };
    // `o` holds the band's bases on entry. `no_repick[x]`: block `x` of the band skips the re-pick (all true unless
    // `items` is `MaxRepick`).
    let refine_band = |band: usize, o: &mut [u8], rows: &[[u16; 4]], no_repick: &[bool]| {
        #[cfg(feature = "test-hooks")]
        if let Some(base) = probe.and_then(|p| p.base.as_ref()) {
            base.lock().unwrap()[band * band_bytes..(band + 1) * band_bytes].copy_from_slice(o);
        }
        #[cfg(feature = "test-hooks")]
        let mut observations = probe
            .and_then(|p| p.blocks.as_ref())
            .filter(|_| refining)
            .map(|_| Vec::with_capacity(width / 4));
        #[cfg(feature = "test-hooks")]
        let start_refine = phase_times.map(|_| Instant::now());
        #[cfg(feature = "test-hooks")]
        let mut mask_time = Duration::ZERO;
        #[cfg(feature = "test-hooks")]
        let rust_refine = probe.is_some_and(|p| p.options.rust_refine);
        #[cfg(not(feature = "test-hooks"))]
        let rust_refine = false;

        #[cfg(feature = "test-hooks")]
        let repick_items = |x: usize, sweeps: u32| {
            if no_repick[x] {
                sweeps
            } else {
                rrefine::bc6h::oracle::ITEM_REPICK | sweeps
            }
        };
        if run_refine && route == Bc6hRoute::MaxValue {
            let block_rgb = |x: usize| bc6h_value_block(reference, (w, h), rows, width, band, x);
            #[cfg(feature = "test-hooks")]
            if let Some(observations) = observations.as_mut() {
                use rrefine::bc6h::ValueAccumulator::{Grid, Wide};
                observations.extend(o.as_chunks::<16>().0.iter().enumerate().map(|(x, base)| {
                    rrefine::bc6h::unpacks(base).then(|| {
                        let grid = rrefine::bc6h::value_grid_source(&block_rgb(x)).is_some();
                        Bc6hBlockObservation::Value(if grid { Grid } else { Wide })
                    })
                }));
            }
            if rust_refine {
                for (x, base) in o.as_chunks_mut::<16>().0.iter_mut().enumerate() {
                    #[cfg(feature = "test-hooks")]
                    let refined = rrefine::bc6h::oracle::refine_value_block_items(
                        &block_rgb(x),
                        base,
                        repick_items(x, rrefine::bc6h::oracle::ITEM_JOINT),
                    );
                    #[cfg(not(feature = "test-hooks"))]
                    let refined = rrefine::bc6h::refine_value_block(&block_rgb(x), base);
                    *base = refined;
                }
            } else {
                refine_value_band(rows, pw, o, block_rgb, no_repick, items, target);
            }
        } else if let Some(peak) = peak {
            // The canonical padded halves: the kernel reads the same band as its source.
            let block_rgb =
                |x: usize| bc6h_block(rows, width, 4, x * 4, 0).map(|[r, g, b, _]| [r, g, b]);
            if rust_refine {
                // The oracle qualifies each block once, inside `rrefine`; its guard setup counts as mask time. The
                // re-pick reference has no diagnostics, so there it counts as refine time.
                #[cfg(feature = "test-hooks")]
                for (x, base) in o.as_chunks_mut::<16>().0.iter_mut().enumerate() {
                    use rrefine::bc6h::oracle::{refine_hdr_block_items, ITEM_JOINT, ITEM_NEIGH};
                    let src = block_rgb(x);
                    let (bytes, mask, guard_time) = if repick {
                        let items = repick_items(x, ITEM_NEIGH | ITEM_JOINT);
                        let mask = rrefine::bc6h::unpacks(base).then(|| peak_qmask(&src));
                        (
                            refine_hdr_block_items(&src, base, peak, items),
                            mask,
                            Duration::ZERO,
                        )
                    } else {
                        rrefine::bc6h::refine_hdr_block_with_diagnostics(
                            &src,
                            base,
                            peak,
                            phase_times.is_some(),
                        )
                    };
                    *base = bytes;
                    mask_time += guard_time;
                    if let Some(observations) = observations.as_mut() {
                        observations.push(mask.map(Bc6hBlockObservation::Peak));
                    }
                }
            } else {
                #[cfg(feature = "test-hooks")]
                let start_mask = phase_times.map(|_| Instant::now());
                let qmask: Vec<u16> = (0..width / 4).map(|x| peak_qmask(&block_rgb(x))).collect();
                #[cfg(feature = "test-hooks")]
                if let Some(start) = start_mask {
                    mask_time = start.elapsed();
                }
                #[cfg(feature = "test-hooks")]
                if let Some(observations) = observations.as_mut() {
                    observations.extend(o.as_chunks::<16>().0.iter().zip(&qmask).map(
                        |(base, &mask)| {
                            rrefine::bc6h::unpacks(base).then_some(Bc6hBlockObservation::Peak(mask))
                        },
                    ));
                }
                let refine = Bc6hRefine::Peak {
                    tones: rrefine::bc6h::tone_table(),
                    mip_peak: peak,
                    qmask: &qmask,
                    no_repick,
                };
                match target {
                    Some(t) => bc6h_refine_band_on(rows, pw, o, refine, items, t),
                    None => bc6h_refine_band(rows, pw, o, refine, items),
                }
            }
        }

        #[cfg(feature = "test-hooks")]
        if let Some((phases, start)) = phase_times.zip(start_refine) {
            let elapsed = start.elapsed().saturating_sub(mask_time);
            let mut phases = phases.lock().unwrap();
            phases.peak_and_mask += mask_time;
            phases.refine += elapsed;
        }
        #[cfg(feature = "test-hooks")]
        if let Some(observations) = observations {
            let offset = band * (width / 4);
            probe.unwrap().blocks.as_ref().unwrap().lock().unwrap()
                [offset..offset + observations.len()]
                .copy_from_slice(&observations);
        }
        #[cfg(feature = "test-hooks")]
        if let Some(probe) = probe {
            probe.band_done();
        }
    };

    let mut out = vec![0; band_bytes * (ph / 4) as usize];
    let skipped = AtomicBool::new(false);
    let go = || {
        let stop = cancelled();
        if stop {
            skipped.store(true, Ordering::Relaxed);
        }
        !stop
    };
    if repick {
        // Plan D8: the skip threshold needs every base of the mip, so the bases come first, then the refine.
        let blocks_x = width / 4;
        let mut naturals = vec![None; out.len() / 16];
        for_each_band(
            out.par_chunks_mut(band_bytes)
                .zip(padded.par_chunks(width * 4))
                .zip(naturals.par_chunks_mut(blocks_x))
                .enumerate()
                .filter(|_| go()),
            |(band, ((o, rows), naturals))| {
                base_band(o, rows);
                band_naturals(band, o, rows, naturals);
            },
        );
        #[cfg(feature = "test-hooks")]
        if let Some(probe) = probe {
            probe.base_pass_done();
        }
        if skipped.load(Ordering::Relaxed) || cancelled() {
            return Err(Cancelled);
        }
        let threshold = rrefine::bc6h::skip_threshold(naturals.iter().copied());
        let no_repick: Vec<bool> = naturals
            .iter()
            .map(|&natural| rrefine::bc6h::skips_repick(natural, threshold))
            .collect();
        for_each_band(
            out.par_chunks_mut(band_bytes)
                .zip(padded.par_chunks(width * 4))
                .zip(no_repick.par_chunks(blocks_x))
                .enumerate()
                .filter(|_| go()),
            |(band, ((o, rows), no_repick))| refine_band(band, o, rows, no_repick),
        );
    } else {
        let no_repick = if refining {
            vec![true; width / 4]
        } else {
            Vec::new()
        };
        for_each_band(
            out.par_chunks_mut(band_bytes)
                .zip(padded.par_chunks(width * 4))
                .enumerate()
                .filter(|_| go()),
            |(band, (o, rows))| {
                base_band(o, rows);
                refine_band(band, o, rows, &no_repick);
            },
        );
    }
    if skipped.load(Ordering::Relaxed) || cancelled() {
        Err(Cancelled)
    } else {
        Ok(out)
    }
}

/// The MaxValue refine of one band of `width` texels (`out` its ISPC base blocks, rewritten in place): blocks on the
/// value grid in the kernel, the rest with `rrefine` after it. Runs once per band of every MaxValue mip, so it allocates
/// two `Vec`s per band and nothing per block.
fn refine_value_band(
    rows: &[[u16; 4]],
    width: u32,
    out: &mut [u8],
    block_rgb: impl Fn(usize) -> [[f32; 3]; 16],
    no_repick: &[bool],
    items: Bc6hRefineItems,
    target: Option<IspcTarget>,
) {
    let n = width as usize / 4;
    let mut src = vec![[0f32; 48]; n];
    let mut keep = vec![false; n];
    for (x, (s, k)) in src.iter_mut().zip(&mut keep).enumerate() {
        match rrefine::bc6h::value_grid_source(&block_rgb(x)) {
            Some(v) => *s = v,
            None => *k = true,
        }
    }
    let refine = Bc6hRefine::Value {
        src: &src,
        keep: &keep,
        no_repick,
    };
    match target {
        Some(t) => bc6h_refine_band_on(rows, width, out, refine, items, t),
        None => bc6h_refine_band(rows, width, out, refine, items),
    }
    // A block off the value grid (Wide) needs the six-limb metric, which stays in Rust (plan ruling BI-C3).
    for (x, base) in out.as_chunks_mut::<16>().0.iter_mut().enumerate() {
        if keep[x] {
            *base = rrefine::bc6h::refine_value_block(&block_rgb(x), base);
        }
    }
}

/// Design §3.6 (ruling R8): the decoded bottom-left texel of a complex-grass level must stay a unit vector within
/// `CS_GRASS_THRESHOLD - GRASS_GUARD_MARGIN`. A failing block is encoded again at native BC7 L6 with the same
/// opaque fix-ups. `validate` reports `VAL-GRASS-DETECT` if the retry fails the guard.
fn guard_grass_corner(out: &mut [u8], blocks: &[[u8; 4]], w: u32, h: u32, p: &Profile) {
    let i = (h.div_ceil(4) as usize - 1) * w.div_ceil(4) as usize; // column 0 of the last block row
    let texel = ((h - 1) % 4) as usize * 4; // x = 0 inside that block
    let blk = &mut out[i * BC7_BLOCK_BYTES..(i + 1) * BC7_BLOCK_BYTES];
    if grass_corner_ok(blk, texel) {
        return;
    }
    encode_bc7_band(
        &blocks[i * BLOCK_TEXELS..(i + 1) * BLOCK_TEXELS],
        blk,
        p,
        Bc7Level::Slowest,
        Bc7Route::Std,
        false,
    );
}

/// Whether texel `t` (0..16, row-major) of BC7 block `blk` decodes within the complex-grass guard.
fn grass_corner_ok(blk: &[u8], t: usize) -> bool {
    let mut d = [0u8; 64];
    bcdec_rs::bc7(blk, &mut d, 16);
    let q = [d[t * 4], d[t * 4 + 1], d[t * 4 + 2]].map(|c| f32::from(c) / 255.0);
    unit_err(q) < CS_GRASS_THRESHOLD - GRASS_GUARD_MARGIN
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::PresetRegistry;

    use super::test_pins::{expect, Pins};

    /// The pin file `src/pins/encode/<test>.json` of one of these tests.
    fn unit_pins(test: &str) -> Pins {
        Pins::open(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/pins/encode"),
            test,
        )
    }

    /// Blocks of the 64 x 64 `search_px` fixture.
    const SEARCH_BLOCKS: u64 = 64 / 4 * (64 / 4);

    #[test]
    fn radius_max_is_bcenc_max_search_radius() {
        assert_eq!(BC45_RADIUS_MAX, bcenc::MAX_SEARCH_RADIUS);
    }

    #[test]
    fn bc3_cut_keeps_every_cut_and_reads_0_as_128() {
        for cut in 1..=255u8 {
            assert_eq!(bc3_cut(cut).get(), cut);
        }
        assert_eq!(bc3_cut(0).get(), 128);
    }

    #[test]
    fn alpha_cut_is_the_least_passing_alpha() {
        let spec = |threshold, compare| AlphaSpec {
            policy: AlphaPolicy::Cutout,
            threshold,
            compare,
            exact_opaque: false,
            parallax: None,
            exr_straight: false,
        };
        for (t, c, want) in [
            (127, AlphaCompare::Gt, 128),
            (200, AlphaCompare::Gt, 201),
            (254, AlphaCompare::Gt, 255),
            (1, AlphaCompare::Ge, 1),
            (200, AlphaCompare::Ge, 200),
        ] {
            assert_eq!(alpha_cut(&spec(t, c)), want, "{t} {c:?}");
        }
    }

    fn bc7_exact_profile() -> Profile {
        let mut p = PresetRegistry::builtin()
            .unwrap()
            .profile("cs-quality", Target::Cs, Subtype::ComplexMaterial)
            .unwrap();
        p.format = Format::Bc7;
        p.alpha.exact_opaque = true;
        p
    }

    /// A band skipped by cancellation must fail the level even if the probe reads false again
    /// afterwards (e.g. a shared flag reset by another holder).
    #[test]
    fn skipped_band_fails_even_if_cancel_flag_clears() {
        use std::sync::atomic::AtomicUsize;
        let px: Vec<[u8; 4]> = (0..16 * 16u32).map(|i| [i as u8, 7, 9, 255]).collect();
        let input = EncoderInput::Ldr(px);
        for fmt in [Format::Bc7, Format::Bc1] {
            let mut p = bc7_exact_profile();
            p.format = fmt;
            let calls = AtomicUsize::new(0);
            let first_only = || calls.fetch_add(1, Ordering::Relaxed) == 0;
            assert_eq!(
                encode_level_with(&input, 16, 16, &p, Bc7Route::Std, false, &first_only),
                Err(Cancelled),
                "{fmt:?}"
            );
        }
        let calls = AtomicUsize::new(0);
        let first_only = || calls.fetch_add(1, Ordering::Relaxed) == 0;
        let hdr = EncoderInput::Hdr(vec![[0x3C00; 4]; 8 * 8]);
        let mut p = bc7_exact_profile();
        p.format = Format::Bc6hUf16;
        assert_eq!(
            encode_level_with(&hdr, 8, 8, &p, Bc7Route::Std, false, &first_only),
            Err(Cancelled)
        );
    }

    #[test]
    fn max_bc6h_cancels_during_peak_scan_before_any_band() {
        use std::sync::atomic::AtomicUsize;

        let mut p = bc7_exact_profile();
        p.subtype = Subtype::PbrEmissive;
        p.format = Format::Bc6hUf16;
        p.encoder.effort = Effort::Max;
        let input = EncoderInput::Hdr(vec![[0x4200, 0x3c00, 0, 0xffff]; 8 * 8]);
        // Eight peak rows, then two bands, then the final discard check.
        for stop_at in [3, 8, 10] {
            let calls = AtomicUsize::new(0);
            let cancel = || calls.fetch_add(1, Ordering::Relaxed) == stop_at;
            assert_eq!(
                encode_level_with(&input, 8, 8, &p, Bc7Route::Std, false, &cancel),
                Err(Cancelled),
                "probe {stop_at}"
            );
        }
    }

    #[test]
    fn pad_hdr_borrows_unless_padding_is_needed() {
        let px = vec![[0x3C00u16; 4]; 8 * 4];
        assert!(matches!(pad_hdr(&px, 8, 4), (Cow::Borrowed(_), 8, 4)));
        let px = vec![[0x3C00u16; 4]; 6 * 5];
        let (padded, pw, ph) = pad_hdr(&px, 6, 5);
        assert!(matches!(padded, Cow::Owned(_)));
        assert_eq!((padded.len(), pw, ph), (8 * 8, 8, 8));
    }

    #[test]
    fn uncompressed_levels_are_packed_as_their_dxgi_layout() {
        let mut p = bc7_exact_profile();
        let px = vec![[10u8, 20, 30, 40], [50, 60, 70, 80]];
        for (f, want) in [
            (Format::Rgba8, vec![30u8, 20, 10, 40, 70, 60, 50, 80]),
            // Note FM38: B, G, R with no alpha byte.
            (Format::Rgb8, vec![30, 20, 10, 70, 60, 50]),
            (Format::R8, vec![10, 50]),
            (Format::Rg8, vec![10, 20, 50, 60]),
        ] {
            p.format = f;
            assert_eq!(
                encode_level(
                    &EncoderInput::Ldr(px.clone()),
                    2,
                    1,
                    &p,
                    &EncodeCtx::default()
                )
                .unwrap(),
                want,
                "{f:?}"
            );
        }
        p.format = Format::Rgba16f;
        let h = [half::f16::from_f32(2.0).to_bits(), 0, 0x3c00, 0x3800];
        let out =
            encode_level(&EncoderInput::Hdr(vec![h]), 1, 1, &p, &EncodeCtx::default()).unwrap();
        assert_eq!(
            out,
            h.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()
        );
    }

    /// Design §3.6: a corner block that decodes off unit length is encoded again from its own texels.
    #[test]
    fn grass_guard_reencodes_a_failing_corner_block() {
        let p = PresetRegistry::builtin()
            .unwrap()
            .profile("cs-quality", Target::Cs, Subtype::ComplexGrass)
            .unwrap();
        // 4 x 8: top block = opaque colour, bottom block = flat +Z normal with specular 12.
        let px: Vec<[u8; 4]> = (0..32)
            .map(|i| {
                if i < 16 {
                    [200, 180, 90, 255]
                } else {
                    [128, 128, 255, 12]
                }
            })
            .collect();
        let blocks = gather_blocks(&px, 4, 8);
        let mut out = vec![0u8; 32];
        encode_band(&blocks, &mut out, &p, Bc7Route::Std, false);
        let top = out[..16].to_vec();
        assert!(
            grass_corner_ok(&out[16..], 12),
            "a flat normal encodes within the guard"
        );
        // A red block in the corner's place decodes to (1, -1, -1): far from unit length.
        let red = gather_blocks(&[[255, 0, 0, 12]; 16], 4, 4);
        encode_band(&red, &mut out[16..], &p, Bc7Route::Std, false);
        assert!(!grass_corner_ok(&out[16..], 12));
        guard_grass_corner(&mut out, &blocks, 4, 8, &p);
        assert!(grass_corner_ok(&out[16..], 12));
        assert_eq!(out[..16], top[..], "the top block is left alone");
    }

    #[test]
    fn grass_corner_retry_uses_native_level_six() {
        let p = PresetRegistry::builtin()
            .unwrap()
            .profile("cs-quality", Target::Cs, Subtype::ComplexGrass)
            .unwrap();
        let blocks = search_blocks(false);
        let (block, mut initial, l6) = blocks
            .as_chunks::<16>()
            .0
            .iter()
            .find_map(|block| {
                let mut l5 = [0; 16];
                let mut l6 = [0; 16];
                encode_bc7_band(block, &mut l5, &p, Bc7Level::Veryslow, Bc7Route::Std, false);
                encode_bc7_band(block, &mut l6, &p, Bc7Level::Slowest, Bc7Route::Std, false);
                (!grass_corner_ok(&l5, 12) && l5 != l6).then_some((block, l5, l6))
            })
            .expect("the noisy block must fail the guard and distinguish L5 from L6");
        guard_grass_corner(&mut initial, block, 4, 4, &p);
        assert_eq!(initial, l6);
    }

    /// A 64 x 64 image of noise on top and a gradient below, as the encoder's blocks. With `holes`, the texels of
    /// rows 0..32 with `(x + 2 y) % 5 == 0` are transparent (alpha 0, the rest 255): every noise block then holds
    /// some transparent texels, and the gradient blocks stay opaque.
    fn search_px(holes: bool) -> Vec<[u8; 4]> {
        let mut s = 0x9E37_79B9u32;
        let mut next = move || {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            (s >> 24) as u8
        };
        let px: Vec<[u8; 4]> = (0..64u32 * 64)
            .map(|i| {
                let (x, y) = (i % 64, i / 64);
                let a = if holes && y < 32 && (x + 2 * y) % 5 == 0 {
                    0
                } else {
                    255
                };
                if y < 32 {
                    [next(), next(), next(), a]
                } else {
                    [(x * 4) as u8, (y * 4) as u8, ((x + y) * 2) as u8, a]
                }
            })
            .collect();
        px
    }

    fn search_blocks(holes: bool) -> Vec<[u8; 4]> {
        gather_blocks(&search_px(holes), 64, 64)
    }

    fn search_profile(format: Format, search: Bc1Search) -> Profile {
        let mut p = bc7_exact_profile();
        p.format = format;
        p.encoder.perceptual = true;
        p.encoder.bc1_search = search;
        p
    }

    fn encode_blocks(b: &[[u8; 4]], p: &Profile) -> Vec<u8> {
        let mut out = vec![0u8; b.len() / BLOCK_TEXELS * p.format.block_bytes().unwrap()];
        encode_band(b, &mut out, p, Bc7Route::Std, false);
        out
    }

    fn texels(blk: &[[u8; 4]]) -> &[[u8; 4]; 16] {
        blk.try_into().unwrap()
    }

    #[test]
    fn marked_bc1_writes_the_bc3_colour_half_in_every_search_mode() {
        use crate::config::AlphaPolicy;
        use crate::decode::bc1_block_nvidia;

        let blocks = search_blocks(false);
        let mut three_colour_witness = false;
        let mut channel_witness = false;
        for search in [Bc1Search::Default, Bc1Search::Fast] {
            for effort in [
                Effort::Ultrafast,
                Effort::Fast,
                Effort::Default,
                Effort::Max,
            ] {
                for radius in [SearchRadius::Default, SearchRadius::Max, SearchRadius::Fast] {
                    for perceptual in [false, true] {
                        let mut direct = search_profile(Format::Bc1, search);
                        direct.alpha.policy = AlphaPolicy::Remove;
                        direct.encoder.bc1_alpha = false;
                        direct.encoder.perceptual = perceptual;
                        direct.encoder.effort = effort;
                        direct.encoder.bc45_search_radius = radius;
                        let mut marked = direct.clone();
                        marked.format_requested = Some(Format::Bc3);
                        let mut bc3 = direct.clone();
                        bc3.format = Format::Bc3;

                        let outputs = [Bc1Weights::Linear, Bc1Weights::Channel].map(|weights| {
                            marked.encoder.bc1_weights = Some(weights);
                            bc3.encoder.bc1_weights = Some(weights);
                            direct.encoder.bc1_weights = Some(weights);
                            let stored = encode_blocks(&blocks, &marked);
                            let original = encode_blocks(&blocks, &bc3);
                            three_colour_witness |= stored != encode_blocks(&blocks, &direct);
                            assert_eq!(stored.len() * 2, original.len());
                            let (stored_blocks, stored_tail) = stored.as_chunks::<8>();
                            let (original_blocks, original_tail) = original.as_chunks::<16>();
                            assert!(stored_tail.is_empty() && original_tail.is_empty());
                            for (i, (one, three)) in stored_blocks.iter().zip(original_blocks).enumerate() {
                                let colour: &[u8; 8] = three[8..].try_into().unwrap();
                                assert_eq!(one, colour, "{search:?}/{effort:?}/{radius:?}/{perceptual}/{weights:?} block {i}");
                                assert!(u16::from_le_bytes([one[0], one[1]]) > u16::from_le_bytes([one[2], one[3]]));
                                let decoded = bc1_block_nvidia(one);
                                assert_eq!(decoded, bc1_block_nvidia(colour));
                                assert!(decoded.iter().all(|p| p[3] == 255));
                                if weights == Bc1Weights::Channel && !perceptual {
                                    let src = texels(&blocks[i * BLOCK_TEXELS..(i + 1) * BLOCK_TEXELS]);
                                    assert_eq!(*colour, bcenc::bc1_encode_block_channel_four_with(src, bc1_search(search)));
                                }
                            }
                            stored
                        });
                        if perceptual {
                            assert_eq!(outputs[0], outputs[1], "perceptual takes precedence");
                        } else {
                            channel_witness |= outputs[0] != outputs[1];
                        }
                    }
                }
            }
        }
        assert!(three_colour_witness, "fixture must distinguish direct BC1");
        assert!(
            channel_witness,
            "fixture must distinguish Channel from Linear"
        );
    }

    #[test]
    fn production_bc1_and_bc3_decoders_can_interpolate_the_same_colour_differently() {
        use crate::dds::DdsPixelFormat;
        use crate::decode::{decode_level, Decoded};

        let colour = [0x00, 0x08, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff];
        let mut bc3 = [255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        bc3[8..].copy_from_slice(&colour);
        for (format, block, red) in [
            (DdsPixelFormat::Bc1 { srgb: false }, colour.as_slice(), 2),
            (DdsPixelFormat::Bc3 { srgb: false }, bc3.as_slice(), 3),
        ] {
            let Decoded::Ldr(px) = decode_level(format, 4, 4, block).unwrap() else {
                panic!("expected LDR texels");
            };
            assert_eq!(px, [[red, 0, 0, 255]; 16]);
        }
    }

    /// The transparent-texel mask of a one-bit-alpha block, bit `j` for texel `j`.
    fn alpha_mask(px: &[[u8; 4]; 16]) -> u16 {
        px.iter()
            .enumerate()
            .fold(0u16, |m, (j, t)| m | (u16::from(t[3] < 128) << j))
    }

    /// The `holes` fixture holds opaque blocks and blocks with some, but not all, texels transparent.
    fn assert_mixed_masks(b: &[[u8; 4]]) {
        let masks: Vec<u16> = b
            .chunks(BLOCK_TEXELS)
            .map(|c| alpha_mask(texels(c)))
            .collect();
        assert!(masks.contains(&0), "no opaque block");
        assert!(
            masks.iter().filter(|&&m| m != 0 && m != 0xFFFF).count() > masks.len() / 4,
            "too few mixed blocks"
        );
    }

    #[test]
    fn default_bc1_search_bytes_are_unchanged() {
        let b = search_blocks(false);
        let bh = search_blocks(true);
        assert_mixed_masks(&bh);
        let p3 = search_profile(Format::Bc3, Bc1Search::Default);
        let cut = bc3_cut(alpha_cut(&p3.alpha));
        let rad = radius(p3.encoder.bc45_search_radius);
        let bc1 = encode_blocks(&b, &search_profile(Format::Bc1, Bc1Search::Default));
        let bc3 = encode_blocks(&b, &p3);
        let mut p1a = search_profile(Format::Bc1, Bc1Search::Default);
        p1a.encoder.bc1_alpha = true;
        let bc1a = encode_blocks(&bh, &p1a);
        // Each output against the pin of rgbcx's bytes, written while every block was also compared with the vendored
        // C++ (it left the build after commit e2423519); the block counts are the outputs' own (RX-C4).
        let mut pins = unit_pins("default_bc1_search_bytes_are_unchanged");
        let k1 = "fixture=opaque:format=bc1:search=default:perceptual=true";
        let k3 = format!(
            "fixture=opaque:format=bc3:search=default:perceptual=true:radius={rad}:cut={cut}"
        );
        let k1a = "fixture=holes:format=bc1_alpha:search=default:perceptual=true";
        pins.check(k1, &bc1, bc1.chunks(8).count() as u64);
        pins.check(&k3, &bc3, bc3.chunks(16).count() as u64);
        pins.check(k1a, &bc1a, bc1a.chunks(8).count() as u64);
        pins.finish(&[
            expect(k1, SEARCH_BLOCKS, 8),
            expect(k3, SEARCH_BLOCKS, 16),
            expect(k1a, SEARCH_BLOCKS, 8),
        ]);
    }

    #[test]
    fn fast_bc1_and_bc3_are_rgbcx_at_the_fast_level() {
        let b = search_blocks(false);
        let lvl = bcenc::BC1_FAST_LEVEL;
        let p3 = search_profile(Format::Bc3, Bc1Search::Fast);
        let cut = bc3_cut(alpha_cut(&p3.alpha));
        let rad = radius(p3.encoder.bc45_search_radius);
        let bc1 = encode_blocks(&b, &search_profile(Format::Bc1, Bc1Search::Fast));
        let bc3 = encode_blocks(&b, &p3);
        let dflt = encode_blocks(&b, &search_profile(Format::Bc1, Bc1Search::Default));
        assert_ne!(bc1, dflt, "the fixture must tell the levels apart");
        // Against the pins of rgbcx at the fast level, as in `default_bc1_search_bytes_are_unchanged`.
        let mut pins = unit_pins("fast_bc1_and_bc3_are_rgbcx_at_the_fast_level");
        let k1 = format!("fixture=opaque:format=bc1:search=fast:level={lvl}:perceptual=true");
        let k3 = format!(
            "fixture=opaque:format=bc3:search=fast:level={lvl}:perceptual=true:radius={rad}:cut={cut}"
        );
        pins.check(&k1, &bc1, bc1.chunks(8).count() as u64);
        pins.check(&k3, &bc3, bc3.chunks(16).count() as u64);
        pins.finish(&[expect(k1, SEARCH_BLOCKS, 8), expect(k3, SEARCH_BLOCKS, 16)]);
    }

    #[test]
    fn fast_one_bit_alpha_is_rgbcx_at_the_fast_level() {
        let b = search_blocks(true);
        assert_mixed_masks(&b);
        let mut p = search_profile(Format::Bc1, Bc1Search::Fast);
        p.encoder.bc1_alpha = true;
        let out = encode_blocks(&b, &p);
        let mut d = p.clone();
        d.encoder.bc1_search = Bc1Search::Default;
        let dflt = encode_blocks(&b, &d);
        assert_ne!(out, dflt, "the fixture must tell the levels apart");
        // Against the pin of rgbcx at the fast level, as in `default_bc1_search_bytes_are_unchanged`.
        let mut pins = unit_pins("fast_one_bit_alpha_is_rgbcx_at_the_fast_level");
        let key = format!(
            "fixture=holes:format=bc1_alpha:search=fast:level={}:perceptual=true",
            bcenc::BC1_FAST_LEVEL
        );
        pins.check(&key, &out, out.chunks(8).count() as u64);
        pins.finish(&[expect(key, SEARCH_BLOCKS, 8)]);
    }

    #[test]
    fn bc1_search_changes_nothing_on_other_formats() {
        let input = EncoderInput::Ldr(search_px(false));
        let enc = |f, s| {
            encode_level(&input, 64, 64, &search_profile(f, s), &EncodeCtx::default()).unwrap()
        };
        for f in [Format::Bc7, Format::Bc4, Format::Bc5, Format::Rgba8] {
            assert_eq!(enc(f, Bc1Search::Default), enc(f, Bc1Search::Fast), "{f:?}");
        }
    }
}
