use crate::target::{forced, ispc_target, IspcTarget};
#[cfg(feature = "test-hooks")]
use crate::target::{shim_number, ShimRoute};
use crate::{ffi, init};

/// The numbers are the shim's level indices (`g_bc7`); 1, 2 and 4 belonged to removed levels and stay unused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bc7Level {
    Ultrafast = 0,
    Basic = 3,
    Veryslow = 5,
    Slowest = 6,
    /// sdc patch 0002: veryslow's search plus a wider, fully refined partition ranking, uber 4, two least-squares
    /// passes and a quantised endpoint search (docs/research/bc7e-tuning.md). Needs the patch-0002 objects.
    Max = 7,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bc7Params {
    pub level: Bc7Level,
    pub perceptual: bool,
    /// The channel guard's A: bit 3 of bc7e's exact-constants mask (patch 0005, Note LR, LR17). On a block whose alpha
    /// is 255 throughout, mode 6 takes p-bits 1, so alpha decodes exactly 255 (a rotated mode 4/5 winner needs
    /// [`crate::bc7_fixup::force_opaque_rotated`], LR6); in an alpha block, a subset whose alpha is 0 or 255 on every
    /// texel decodes it exactly wherever the kernel finds such a solution, above any guarded R, G or B
    /// ([`Bc7Tune::exact_constants`]).
    pub exact_opaque: bool,
}

/// Compress `pixels.len() / 16` blocks. `pixels` holds 16 texels per block (see `gather_blocks`).
pub fn bc7e_compress_blocks(pixels: &[[u8; 4]], out: &mut [u8], p: Bc7Params) {
    bc7e_compress_blocks_on(pixels, out, p, ispc_target());
}

/// `bc7e_compress_blocks` on one ISPC code path instead of the CPU dispatch. Every plain encode goes through it with `ispc_target()`.
/// The best supported target goes through the dispatcher, which already runs that path; forcing it would
/// re-run its table init under concurrent encodes. Panics when the CPU cannot run `target`.
pub fn bc7e_compress_blocks_on(
    pixels: &[[u8; 4]],
    out: &mut [u8],
    p: Bc7Params,
    target: IspcTarget,
) {
    assert!(
        target.supported(),
        "this CPU cannot run the {target:?} bc7e path"
    );
    compress(pixels, out, p, forced(target));
}

/// Test only. `bc7e_compress_blocks` through `route`, whatever the CPU's best target is. `Direct(best())` re-runs that
/// object's table init, so call it only while no other thread encodes.
#[cfg(feature = "test-hooks")]
pub fn bc7e_compress_blocks_routed(
    pixels: &[[u8; 4]],
    out: &mut [u8],
    p: Bc7Params,
    route: ShimRoute,
) {
    compress(pixels, out, p, shim_number(route));
}

/// Blocks per kernel call. The AVX2 kernel computes each 64-byte source-block offset with a 32-bit shift
/// (bc7e.ispc, `compress_blocks_kernel`), which wraps at block 2^25; a call this size stays far below it. Blocks are
/// independent, so the split never changes a byte (A1-C19).
const CHUNK_BLOCKS: usize = 1 << 20;

/// `(first block, block count)` of each chunk of an `n`-block call, in order. A requested chunk above
/// `CHUNK_BLOCKS` is capped there, so the test hooks cannot reach the kernel's offset wrap either.
fn chunk_ranges(n: usize, chunk: usize) -> impl Iterator<Item = (usize, usize)> {
    assert!(chunk > 0, "a chunk holds at least one block");
    let chunk = chunk.min(CHUNK_BLOCKS);
    (0..n)
        .step_by(chunk)
        .map(move |start| (start, chunk.min(n - start)))
}

/// Stages one chunk's texels as u32 so the ISPC code sees naturally aligned data.
fn stage(pixels: &[[u8; 4]]) -> Vec<u32> {
    pixels.iter().map(|c| u32::from_le_bytes(*c)).collect()
}

fn unstage(dst: &[u64], out: &mut [u8]) {
    for (i, w) in dst.iter().enumerate() {
        out[i * 8..i * 8 + 8].copy_from_slice(&w.to_le_bytes());
    }
}

/// Blocks a call stages on the stack; the engine calls with 64 (`BC7_BLOCKS_PER_CALL`), so a band allocates nothing per call.
const STACK_BLOCKS: usize = 64;

/// Stages `pixels` (whole blocks), runs `kernel(src, dst)` on them with a zeroed destination of 2 u64 per block, and
/// writes the blocks to `out`. Up to `STACK_BLOCKS` blocks use stack scratch, larger chunks the heap.
fn run_chunk(pixels: &[[u8; 4]], out: &mut [u8], kernel: impl FnOnce(*const u32, *mut u64)) {
    let len = pixels.len() / 16;
    if len <= STACK_BLOCKS {
        let mut src = [0u32; STACK_BLOCKS * 16];
        let mut dst = [0u64; STACK_BLOCKS * 2];
        for (s, c) in src.iter_mut().zip(pixels) {
            *s = u32::from_le_bytes(*c);
        }
        kernel(src.as_ptr(), dst.as_mut_ptr());
        unstage(&dst[..len * 2], out);
    } else {
        let src = stage(pixels);
        let mut dst = vec![0u64; len * 2];
        kernel(src.as_ptr(), dst.as_mut_ptr());
        unstage(&dst, out);
    }
}

fn compress(pixels: &[[u8; 4]], out: &mut [u8], p: Bc7Params, target: i32) {
    compress_chunked(pixels, out, p, target, CHUNK_BLOCKS);
}

fn compress_chunked(pixels: &[[u8; 4]], out: &mut [u8], p: Bc7Params, target: i32, chunk: usize) {
    assert_eq!(pixels.len() % 16, 0, "pixels must hold whole 4x4 blocks");
    let n = pixels.len() / 16;
    assert_eq!(out.len(), n * 16, "out must hold 16 bytes per block");
    if n == 0 {
        return;
    }
    init();
    for (start, len) in chunk_ranges(n, chunk) {
        let blocks = &pixels[start * 16..(start + len) * 16];
        run_chunk(
            blocks,
            &mut out[start * 16..(start + len) * 16],
            |src, dst| {
                // SAFETY: `src` holds 16 * len texels and `dst` 2 * len u64 (16 bytes per block), as `run_chunk` sizes
                // them; both are naturally aligned (u32, u64) and live through this synchronous call. `level` comes
                // from the closed `Bc7Level` enum (0..=7), and the shim checks the range and initialization; a forced
                // `target` was checked against the CPU by `bc7e_compress_blocks_on` or `shim_number`.
                unsafe {
                    ffi::sdc_bc7e_compress(
                        len as u32,
                        dst,
                        src,
                        p.level as i32,
                        p.perceptual as i32,
                        p.exact_opaque as i32,
                        target,
                    )
                };
            },
        );
    }
}

/// Test only: `bc7e_compress_blocks_on` with `chunk` blocks per kernel call.
#[cfg(feature = "test-hooks")]
pub fn bc7e_compress_blocks_chunked(
    pixels: &[[u8; 4]],
    out: &mut [u8],
    p: Bc7Params,
    target: IspcTarget,
    chunk: usize,
) {
    assert!(
        target.supported(),
        "this CPU cannot run the {target:?} bc7e path"
    );
    compress_chunked(pixels, out, p, forced(target), chunk);
}

/// The default flat tolerance of bc7e patch 0005 (Q2t, T_d), in the kernel's 0..1 domain: every level's
/// `m_flat_tolerance` (DECISIONS Note LR).
pub const BC7_FLAT_TOLERANCE_DEFAULT: f32 = 0.5 / 255.0;
/// The flat tolerance for data maps guarded on G (T_data, Note LR).
pub const BC7_FLAT_TOLERANCE_DATA: f32 = 2.0 / 255.0;

/// The flat tolerance a call sets (patch 0005 Q2t): `fixDegenerateEndpoints` spreads a channel only when its float
/// endpoints differ by more than it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bc7FlatTolerance {
    /// [`BC7_FLAT_TOLERANCE_DEFAULT`], the levels' own value.
    Default,
    /// [`BC7_FLAT_TOLERANCE_DATA`].
    Data,
}

impl Bc7FlatTolerance {
    pub fn value(self) -> f32 {
        match self {
            Bc7FlatTolerance::Default => BC7_FLAT_TOLERANCE_DEFAULT,
            Bc7FlatTolerance::Data => BC7_FLAT_TOLERANCE_DATA,
        }
    }
}

/// The flat tolerance bc7e's level holds (the shim's copy of the level's params), for the test that pins
/// [`BC7_FLAT_TOLERANCE_DEFAULT`] against the kernel. Test builds only (feature `test-hooks`).
#[cfg(feature = "test-hooks")]
pub fn bc7e_level_flat_tolerance(p: Bc7Params) -> f32 {
    init();
    // SAFETY: `level` comes from the closed `Bc7Level` enum (0..=7), which the shim indexes without a range check.
    unsafe {
        ffi::sdc_bc7e_level_flat_tolerance(
            p.level as i32,
            p.perceptual as i32,
            p.exact_opaque as i32,
        )
    }
}

/// An override of a level's bc7e parameters (`encoder.bc7_weights`, DECISIONS Note CP). `None` keeps the level's
/// value. The shim's other tuning slots (the BC7 tuning study's) are always sent unset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Bc7Tune {
    /// Linear per-channel error weights (used with `perceptual = false`), as passed. Since patch 0005 (L16) bc7e ranks
    /// every linear call as the same weights x16 would, so pass x1-form weights (`[1, 1, 1, N]` for Alpha xN; weights
    /// x16 would rank at x256). Each weight must be 1 to 65535, else the call panics. The shim reads a weight as `i32`
    /// (2^31 and above read as "unset"). The bound covers the kernel's `uint32` per-product sites, such as
    /// `(be * be) * m_weights[3]` (safe up to 66,051, summed in `uint64`); the per-texel colour distances
    /// (`compute_color_distance_rgb` and `compute_color_distance_rgba`) are float, so a large weight does not wrap
    /// there and only coarsens float precision. A weight of 0 makes Q3's copy and the estimators divide by a zero sum.
    /// Note CP, Note LR (LR25).
    pub weights: Option<[u32; 4]>,
    /// The flat tolerance of patch 0005 (Q2t); `None` keeps the level's value, [`BC7_FLAT_TOLERANCE_DEFAULT`]
    /// (Note LR).
    pub flat_tolerance: Option<Bc7FlatTolerance>,
    /// Exact constants (patch 0005 XC): bit 0 R, bit 1 G, bit 2 B. A subset whose masked channel is 0 on every texel,
    /// or 255 on every texel, decodes that channel exactly wherever the kernel finds such a solution. `None` keeps the
    /// level's value, 0, which writes the bytes the plain call writes (Note LR, LR12). Where masked channels cannot all
    /// be kept, the higher of G, B and R is kept first, across every subset (LR14). Alpha is the mask's bit 3, set from
    /// [`Bc7Params::exact_opaque`] and never from here, so an alpha bit is refused; with both set, alpha is kept above
    /// R, G and B (LR17).
    pub exact_constants: Option<u8>,
    /// bc7e-r2: rank partitions on a line whose signs follow each subset's channel covariances, so a channel that falls
    /// as another rises is ranked on its own diagonal: modes 0 to 3 of an opaque block over R, G and B, and mode 7 of a
    /// block with a texel below 255 over R, G, B and A. `false` keeps the level's own estimate; the other overrides
    /// still apply. Only a level that ranks a shortlist reads it (a level that refines every partition returns before
    /// the estimate). The call must be linear with equal R, G and B weights, and the weighted entry refuses it. A
    /// different alpha weight is accepted: the leader and the flips follow the unweighted ranges and covariances, and the
    /// weights only enter the error that ranks the line.
    pub signed_partitions: bool,
}

/// `bc7e_compress_blocks` with `tune` applied over the level's parameters.
pub fn bc7e_compress_blocks_tuned(pixels: &[[u8; 4]], out: &mut [u8], p: Bc7Params, tune: Bc7Tune) {
    bc7e_compress_blocks_tuned_on(pixels, out, p, tune, ispc_target());
}

/// `bc7e_compress_blocks_tuned` on one ISPC code path (see `bc7e_compress_blocks_on`). Panics when the CPU cannot
/// run `target`.
pub fn bc7e_compress_blocks_tuned_on(
    pixels: &[[u8; 4]],
    out: &mut [u8],
    p: Bc7Params,
    tune: Bc7Tune,
    target: IspcTarget,
) {
    compress_tuned_chunked(pixels, out, p, tune, target, CHUNK_BLOCKS);
}

/// Test only: `bc7e_compress_blocks_tuned_on` with `chunk` blocks per kernel call.
#[cfg(feature = "test-hooks")]
pub fn bc7e_compress_blocks_tuned_chunked(
    pixels: &[[u8; 4]],
    out: &mut [u8],
    p: Bc7Params,
    tune: Bc7Tune,
    target: IspcTarget,
    chunk: usize,
) {
    compress_tuned_chunked(pixels, out, p, tune, target, chunk);
}

fn compress_tuned_chunked(
    pixels: &[[u8; 4]],
    out: &mut [u8],
    p: Bc7Params,
    tune: Bc7Tune,
    target: IspcTarget,
    chunk: usize,
) {
    assert!(
        target.supported(),
        "this CPU cannot run the {target:?} bc7e path"
    );
    assert_eq!(pixels.len() % 16, 0, "pixels must hold whole 4x4 blocks");
    let n = pixels.len() / 16;
    assert_eq!(out.len(), n * 16, "out must hold 16 bytes per block");
    // The tune is checked before the empty-input return, so a refused value is refused whatever the input size.
    if let Some(w) = tune.weights {
        assert!(
            w.iter().all(|&x| (1..=65535).contains(&x)),
            "Bc7Tune::weights must be 1..=65535, got {w:?} (Note LR)"
        );
    }
    if tune.signed_partitions {
        assert!(
            !p.perceptual,
            "Bc7Tune::signed_partitions is linear only: perceptual is refused"
        );
        assert!(
            tune.weights.is_none_or(|w| w[0] == w[1] && w[0] == w[2]),
            "Bc7Tune::signed_partitions needs equal R, G and B weights, got {:?}",
            tune.weights
        );
    }
    let mut t = tune_slots(tune);
    if let Some(w) = tune.weights {
        for (slot, x) in t[4..8].iter_mut().zip(w) {
            *slot = x as i32;
        }
    }
    if n == 0 {
        return;
    }
    init();
    for (start, len) in chunk_ranges(n, chunk) {
        let blocks = &pixels[start * 16..(start + len) * 16];
        run_chunk(
            blocks,
            &mut out[start * 16..(start + len) * 16],
            |src, dst| {
                // SAFETY: as in `compress_chunked`; `t` is 16 ints, which is what the shim reads; `target` was checked above.
                unsafe {
                    ffi::sdc_bc7e_compress_tuned(
                        len as u32,
                        dst,
                        src,
                        p.level as i32,
                        p.perceptual as i32,
                        p.exact_opaque as i32,
                        t.as_ptr(),
                        forced(target),
                    )
                };
            },
        );
    }
}

/// The shim's 16 tuning ints for `tune`'s signed partitions (slot 13), flat tolerance (14) and exact constants (15);
/// every other slot is -1, which leaves it at the level's value (sdc_shim.cpp). Panics on an exact-constants alpha bit.
fn tune_slots(tune: Bc7Tune) -> [i32; 16] {
    let mut t = [-1i32; 16];
    if tune.signed_partitions {
        t[13] = 1;
    }
    if let Some(v) = tune.flat_tolerance {
        // A finite tolerance at or above 0 has a non-negative bit pattern, so it never reads as "unset".
        t[14] = v.value().to_bits() as i32;
    }
    if let Some(m) = tune.exact_constants {
        assert!(
            m & !0b111 == 0,
            "Bc7Tune::exact_constants is R, G and B only (alpha keeps exact opaque, BC7-O14)"
        );
        t[15] = m as i32;
    }
    t
}

/// `bc7e_compress_blocks_tuned` with one linear weight tuple per block (bc7e-r1): block `i` gets the bytes
/// `bc7e_compress_blocks_tuned` writes for that block alone with `weights: Some(weights[i])`. `weights` holds one
/// `[r, g, b, a]` tuple per block, in block order, each weight 1 to 65535 (as [`Bc7Tune::weights`], Note LR); `p` must
/// be linear (`perceptual` false), `tune.weights` `None`, since the tuples replace it, and `tune.signed_partitions`
/// false. Any other input panics, whatever the input size.
pub fn bc7e_compress_blocks_weighted(
    pixels: &[[u8; 4]],
    out: &mut [u8],
    p: Bc7Params,
    tune: Bc7Tune,
    weights: &[[u32; 4]],
) {
    bc7e_compress_blocks_weighted_on(pixels, out, p, tune, weights, ispc_target());
}

/// `bc7e_compress_blocks_weighted` on one ISPC code path (see `bc7e_compress_blocks_on`). Panics when the CPU cannot
/// run `target`.
pub fn bc7e_compress_blocks_weighted_on(
    pixels: &[[u8; 4]],
    out: &mut [u8],
    p: Bc7Params,
    tune: Bc7Tune,
    weights: &[[u32; 4]],
    target: IspcTarget,
) {
    compress_weighted_chunked(pixels, out, p, tune, weights, target, CHUNK_BLOCKS);
}

/// Test only: `bc7e_compress_blocks_weighted_on` with `chunk` blocks per kernel call.
#[cfg(feature = "test-hooks")]
pub fn bc7e_compress_blocks_weighted_chunked(
    pixels: &[[u8; 4]],
    out: &mut [u8],
    p: Bc7Params,
    tune: Bc7Tune,
    weights: &[[u32; 4]],
    target: IspcTarget,
    chunk: usize,
) {
    compress_weighted_chunked(pixels, out, p, tune, weights, target, chunk);
}

fn compress_weighted_chunked(
    pixels: &[[u8; 4]],
    out: &mut [u8],
    p: Bc7Params,
    tune: Bc7Tune,
    weights: &[[u32; 4]],
    target: IspcTarget,
    chunk: usize,
) {
    assert!(
        target.supported(),
        "this CPU cannot run the {target:?} bc7e path"
    );
    assert_eq!(pixels.len() % 16, 0, "pixels must hold whole 4x4 blocks");
    let n = pixels.len() / 16;
    assert_eq!(out.len(), n * 16, "out must hold 16 bytes per block");
    assert!(
        !p.perceptual,
        "bc7e_compress_blocks_weighted is linear only: perceptual is refused"
    );
    assert!(
        tune.weights.is_none(),
        "bc7e_compress_blocks_weighted takes its weights per block: Bc7Tune::weights is refused"
    );
    assert!(
        !tune.signed_partitions,
        "bc7e_compress_blocks_weighted: Bc7Tune::signed_partitions is refused"
    );
    assert_eq!(
        weights.len(),
        n,
        "bc7e_compress_blocks_weighted needs one weight tuple per block"
    );
    for (i, w) in weights.iter().enumerate() {
        assert!(
            w.iter().all(|&x| (1..=65535).contains(&x)),
            "bc7e_compress_blocks_weighted: block {i}'s weights must be 1..=65535, got {w:?} (Note LR)"
        );
    }
    let t = tune_slots(tune);
    if n == 0 {
        return;
    }
    init();
    for (start, len) in chunk_ranges(n, chunk) {
        let blocks = &pixels[start * 16..(start + len) * 16];
        run_chunk(
            blocks,
            &mut out[start * 16..(start + len) * 16],
            |src, dst| {
                // SAFETY: as in `compress_tuned_chunked`; `weights` was checked to hold n tuples, so this chunk's slice is
                // the 4 * len contiguous u32 the shim reads.
                unsafe {
                    ffi::sdc_bc7e_compress_weighted(
                        len as u32,
                        dst,
                        src,
                        p.level as i32,
                        p.exact_opaque as i32,
                        t.as_ptr(),
                        weights[start..start + len].as_flattened().as_ptr(),
                        forced(target),
                    )
                };
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::chunk_ranges;

    #[test]
    fn chunks_cover_the_batch_in_order() {
        let r: Vec<_> = chunk_ranges(10, 4).collect();
        assert_eq!(r, [(0, 4), (4, 4), (8, 2)]);
        assert_eq!(chunk_ranges(8, 4).collect::<Vec<_>>(), [(0, 4), (4, 4)]);
        assert_eq!(chunk_ranges(3, 4).collect::<Vec<_>>(), [(0, 3)]);
        assert_eq!(chunk_ranges(0, 4).count(), 0);
        assert_eq!(chunk_ranges(1, 1).collect::<Vec<_>>(), [(0, 1)]);
    }

    #[test]
    fn a_chunk_larger_than_the_cap_is_split_at_the_cap() {
        let n = (1 << 25) + 1;
        let r: Vec<_> = chunk_ranges(n, n).collect();
        assert!(
            r.iter().all(|&(_, len)| len <= super::CHUNK_BLOCKS),
            "{r:?}"
        );
        assert_eq!(r.iter().map(|&(_, len)| len).sum::<usize>(), n);
    }
}
