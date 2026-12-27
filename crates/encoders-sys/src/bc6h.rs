use crate::target::{forced, ispc_target, IspcTarget};
#[cfg(feature = "test-hooks")]
use crate::target::{shim_number, ShimRoute};
use crate::{ffi, init};

/// ISPC TC BC6H effort levels. The discriminants index `g_bc6` in the shim, which aborts on an index out of range or never initialised; 1 and 3
/// belonged to removed levels and stay unused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bc6hLevel {
    Veryfast = 0,
    Basic = 2,
    Veryslow = 4,
    // Veryslow plus the peak-preserving mode (kernel.ispc sdc patch 0001): in a block whose brightest texel is at
    // least 32x the block's geometric-mean luminance, candidates that decode that texel below 0.9 of its source
    // luminance rank last, and a second search on a lifted block competes. Other blocks encode as Veryslow.
    // The engine uses this for Default's peak route (Note NK1) and as the base of MaxPeak (Note NG1).
    VeryslowPeak = 5,
    // Veryslow with the value-domain metric (kernel.ispc sdc patch 0008, flag bit 17): candidates rank by squared
    // error in the stored half value, not in the half bit pattern, and the projection and the endpoint refit are
    // weighted the same way. Peak mode stays off. The engine uses it for each mip of sRGB-encoded colour whose RGB
    // halves are all at or below 1.0, at Default (Note NC4).
    VeryslowValue = 6,
    // `VeryslowValue` plus the max discriminator (kernel.ispc sdc patch 0009, flag bit 23): after the final pick, a
    // neighbour search steps each quantised endpoint channel of the winner by -1, +1, -2 and +2, re-indexes, and keeps
    // a step only when the value-domain error strictly drops and the mode can still store the endpoints, for up to
    // four sweeps. This is the ISPC base of the MaxValue route.
    MaxValue = 7,
}

/// BC6H UF16 compression of a strip of `rows` rows (a multiple of 4) of a `width`-wide RGBA16F image.
/// Pixels are row-major raw IEEE half bits; output blocks are in raster order.
/// Panics when `rows * width * 8` exceeds `i32::MAX` (2 GiB per strip).
pub fn bc6h_compress_rows(
    rgba_f16: &[[u16; 4]],
    width: u32,
    rows: u32,
    out: &mut [u8],
    level: Bc6hLevel,
) {
    bc6h_compress_rows_on(rgba_f16, width, rows, out, level, ispc_target());
}

/// Whether the kernel's 32-bit byte offsets fit for a strip. The input offset
/// `(rows - 1) * stride + 8 * (width - 1) + 4` dominates the output offset
/// `(rows / 4 - 1) * width * 4 + 15`, so one product covers both.
fn strip_offsets_fit_i32(width: u32, rows: u32) -> bool {
    (rows as u64) * (width as u64 * 8) <= i32::MAX as u64
}

/// `bc6h_compress_rows` on one ISPC code path instead of the CPU dispatch. Every plain encode goes through it with `ispc_target()`.
/// Panics when the CPU cannot run `target`, and when `rows * width * 8` exceeds `i32::MAX` (2 GiB per strip).
pub fn bc6h_compress_rows_on(
    rgba_f16: &[[u16; 4]],
    width: u32,
    rows: u32,
    out: &mut [u8],
    level: Bc6hLevel,
    target: IspcTarget,
) {
    assert!(
        target.supported(),
        "this CPU cannot run the {target:?} BC6H path"
    );
    compress_rows(rgba_f16, width, rows, out, level, forced(target));
}

/// Test only. `bc6h_compress_rows` through `route`, whatever the CPU's best target is. `Direct(best())` re-runs that
/// object's table init, so call it only while no other thread encodes.
#[cfg(feature = "test-hooks")]
pub fn bc6h_compress_rows_routed(
    rgba_f16: &[[u16; 4]],
    width: u32,
    rows: u32,
    out: &mut [u8],
    level: Bc6hLevel,
    route: ShimRoute,
) {
    compress_rows(rgba_f16, width, rows, out, level, shim_number(route));
}

/// The shim number is already validated: by `forced` after `supported()`, or by `shim_number`.
fn compress_rows(
    rgba_f16: &[[u16; 4]],
    width: u32,
    rows: u32,
    out: &mut [u8],
    level: Bc6hLevel,
    shim: i32,
) {
    assert!(
        width > 0 && width.is_multiple_of(4) && rows.is_multiple_of(4),
        "width and rows must be a multiple of 4"
    );
    let (w, r) = (width as usize, rows as usize);
    assert_eq!(
        rgba_f16.len(),
        w * r,
        "pixel count does not match width*rows"
    );
    assert_eq!(
        out.len(),
        (w / 4) * (r / 4) * 16,
        "out must hold 16 bytes per block"
    );
    if rows == 0 {
        return;
    }
    // Before the conversions below: with `rows, width >= 1` this bound implies each of them fits.
    assert!(
        strip_offsets_fit_i32(width, rows),
        "strip exceeds the kernel's 32-bit offsets: pass fewer rows"
    );
    let stride = i32::try_from(w * 8).expect("row stride exceeds i32");
    let rows_i = i32::try_from(rows).expect("rows exceed i32");
    let width_i = i32::try_from(width).expect("width exceeds i32");
    init();
    // SAFETY: `rgba_f16` holds `width * rows` RGBA16F texels (8 bytes each) and `stride` is the
    // row pitch in bytes, so the shim reads only within the slice; the byte offsets the kernel
    // forms in 32-bit `int` (`(yy * 4 + y) * stride`, `yy * width * data_size`) fit, by the
    // assert above; `out` holds `(width/4)*(rows/4)` 16-byte blocks, the number ISPC TC writes;
    // `level` comes from the closed `Bc6hLevel` enum, whose discriminants are initialised `g_bc6[8]` slots; the shim
    // aborts on an invalid or uninitialised index; a forced `target` was checked by `bc6h_compress_rows_on` or `shim_number`.
    unsafe {
        ffi::sdc_bc6h_compress(
            rgba_f16.as_ptr() as *const u16,
            width_i,
            rows_i,
            stride,
            out.as_mut_ptr(),
            level as i32,
            shim,
        )
    };
}

/// Rows of the BC6H refine's HDR tone table: one per finite unsigned binary16 bit pattern (`rrefine::bc6h::tone_table`).
pub const BC6H_TONE_ROWS: usize = 0x7C00;

/// The BC6H refine kernel's per-block report (`bc6h_refine_probe` in `kernel.ispc`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bc6hRefineProbe {
    /// The Grid value error as a u128 in units of 2^-64, (low, high).
    pub value_err: [u64; 2],
    pub hdr_err: f64,
    /// Guard floors, 0 on texels outside the qualification mask.
    pub floor: [f32; 16],
    pub max_floor: f32,
    /// 1 when a block that is not kept does not unpack, else 0: a kept block reports 0 whatever its base (keep wins).
    pub status: u32,
    /// `pack(unpack(base))`.
    pub repacked: [u8; 16],
}

// The shim asserts the same layout against ISPC's struct (hand values).
const _: () = {
    assert!(std::mem::size_of::<Bc6hRefineProbe>() == 112);
    assert!(std::mem::offset_of!(Bc6hRefineProbe, hdr_err) == 16);
    assert!(std::mem::offset_of!(Bc6hRefineProbe, floor) == 24);
    assert!(std::mem::offset_of!(Bc6hRefineProbe, max_floor) == 88);
    assert!(std::mem::offset_of!(Bc6hRefineProbe, status) == 92);
    assert!(std::mem::offset_of!(Bc6hRefineProbe, repacked) == 96);
};

/// Test only. What the metric probe scores, per block of the band.
#[cfg(feature = "test-hooks")]
#[derive(Clone, Copy, Debug)]
pub struct Bc6hMetricProbeInputs<'a> {
    /// The decodes to score: texel-major RGB halves, each at most `0x7BFF`.
    pub dec: &'a [[[u16; 3]; 16]],
    /// The Grid value route's sources (stored values times 255, texel-major RGB); `None` skips the value error.
    pub value_src: Option<&'a [[f32; 48]]>,
    /// `rrefine`'s half-major tone table; `None` skips the HDR error.
    pub tones: Option<&'a [[f64; 13]]>,
    /// The guard's qualification mask, one bit per texel in raster order.
    pub qmask: &'a [u16],
    pub mip_peak: f32,
}

/// Test only. The kernel's metric probe on `target` over one 4-row band of `width` texels: per block, the value error
/// of its `value_src` against its `dec`, the HDR error of the band's halves against its `dec`, and the guard floors of
/// its `dec` for its `qmask` and `mip_peak`, as `rrefine`'s oracles compute them. `status` and `repacked` are 0.
/// Panics when `width` is not a positive multiple of 4, a slice has the wrong length, a decode half exceeds `0x7BFF`,
/// a source RGB half exceeds `0x7BFF` while `tones` is given (the row past the table's end), the band exceeds the
/// kernel's 32-bit offsets, or the CPU cannot run `target`.
#[cfg(feature = "test-hooks")]
pub fn bc6h_metric_probe_on(
    rgba_f16: &[[u16; 4]],
    width: u32,
    inputs: Bc6hMetricProbeInputs<'_>,
    target: IspcTarget,
) -> Vec<Bc6hRefineProbe> {
    assert!(
        target.supported(),
        "this CPU cannot run the {target:?} BC6H path"
    );
    let (stride, width_i) = band_geometry(width);
    let blocks = width as usize / 4;
    assert_eq!(
        rgba_f16.len(),
        width as usize * 4,
        "pixel count does not match width*4"
    );
    assert_eq!(inputs.dec.len(), blocks, "one decode per block");
    assert_eq!(
        inputs.qmask.len(),
        blocks,
        "one qualification mask per block"
    );
    if let Some(value_src) = inputs.value_src {
        assert_eq!(value_src.len(), blocks, "one value source per block");
    }
    assert!(
        inputs.dec.iter().flatten().flatten().all(|&h| h <= 0x7BFF),
        "a decode half exceeds 0x7BFF"
    );
    if let Some(tones) = inputs.tones {
        assert_eq!(
            tones.len(),
            BC6H_TONE_ROWS,
            "the tone table has 0x7C00 rows"
        );
        assert!(
            rgba_f16.iter().all(|p| p[..3].iter().all(|&h| h <= 0x7BFF)),
            "a source RGB half exceeds 0x7BFF"
        );
    }
    let mut out = vec![Bc6hRefineProbe::default(); blocks];
    // SAFETY: `rgba_f16` holds 4 rows of `width` RGBA16F texels with row pitch `stride`, and the kernel reads 4 rows;
    // `dec`, `qmask` and a given `value_src` hold one entry per block (48 halves, 1 mask, 48 floats), and `out` one
    // 112-byte probe per block, the layout the shim asserts; a given `tones` has 0x7C00 rows of 13, and every half
    // the kernel looks up in it is at most 0x7BFF (asserted above); null pointers stand for `None`, which the kernel
    // reads as "skip"; the offsets fit 32 bits (asserted above); `target` was checked by `supported()`.
    unsafe {
        ffi::sdc_bc6h_probe_metric(
            rgba_f16.as_ptr() as *const u16,
            width_i,
            stride,
            inputs.dec.as_ptr() as *const u16,
            inputs
                .value_src
                .map_or(std::ptr::null(), |v| v.as_ptr() as *const f32),
            inputs
                .tones
                .map_or(std::ptr::null(), |t| t.as_ptr() as *const f64),
            inputs.qmask.as_ptr(),
            inputs.mip_peak,
            0,
            out.as_mut_ptr(),
            forced(target),
        )
    };
    out
}

/// The scratch of the kernel's polish pool (Note PC1), the layout at `BC6R_REC` in `kernel.ispc`. A band holds every
/// block's records (`SCRATCH_RECORDS` a block, `SCRATCH_RECORD_WORDS` u64 each), then two job lists (`SCRATCH_LIST_WORDS`
/// u64 a block each), then the guard floors (`SCRATCH_FLOORS` u32 a block), then the final pool's first list (one u32 a
/// block).
const SCRATCH_RECORDS: usize = 9;
const SCRATCH_RECORD_WORDS: usize = 7;
const SCRATCH_LIST_WORDS: usize = 4;
const SCRATCH_FLOORS: usize = 17;
/// `u64` words a block before the first job list, and before the floors.
const SCRATCH_LISTS_AT: usize = SCRATCH_RECORDS * SCRATCH_RECORD_WORDS;
const SCRATCH_FLOORS_AT: usize = SCRATCH_LISTS_AT + 2 * SCRATCH_LIST_WORDS;
/// `u64` words of scratch per block: 640 bytes.
const BC6H_SCRATCH_WORDS: usize = SCRATCH_FLOORS_AT + SCRATCH_FLOORS.div_ceil(2);

/// Test only. The first scratch word of record `record` of the band's block `block` (both in kernel order). Records 0 to 7
/// are the chosen seeds, least error first; the last one is the block's state after the pick.
#[cfg(feature = "test-hooks")]
fn scratch_record(block: usize, record: usize) -> usize {
    SCRATCH_RECORD_WORDS * (SCRATCH_RECORDS * block + record)
}

/// The item bits the kernel reads on a route: the sweeps and the re-pick (0x18 on the value route, 0x1A on the peak route).
/// A call whose items hold none of them gets no scratch and only probes its blocks.
fn scratch_items(peak: bool) -> u32 {
    if peak {
        0x1a
    } else {
        0x18
    }
}

/// What the BC6H Max refine scores a band against (`bc6h_refine_band`). Every slice but `tones` holds one entry per
/// block of the band.
#[derive(Clone, Copy, Debug)]
pub enum Bc6hRefine<'a> {
    /// MaxValue: per block the 48 scaled stored values (`rrefine::bc6h::value_grid_source`, texel-major RGB);
    /// `keep[b]` leaves block b; `no_repick[b]` skips its re-pick.
    Value {
        src: &'a [[f32; 48]],
        keep: &'a [bool],
        no_repick: &'a [bool],
    },
    /// MaxPeak with peak admission: `rrefine::bc6h::tone_table`, the mip's peak and per block the qualification mask
    /// (`rrefine::bc6h::peak_qmask`).
    Peak {
        tones: &'a [[f64; 13]],
        mip_peak: f32,
        qmask: &'a [u16],
        no_repick: &'a [bool],
    },
}

/// The moves the BC6H Max refine may make.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bc6hRefineItems {
    /// Today's Max search: joint moves on the value route, neighbour then joint moves on the peak route.
    Max,
    /// The re-pick, then `Max`'s moves.
    MaxRepick,
}

impl Bc6hRefineItems {
    /// The kernel's item mask: 0x02 neighbour, 0x08 joint, 0x10 re-pick.
    fn mask(self, peak: bool) -> u32 {
        let neighbour = if peak { 0x02 } else { 0 };
        match self {
            Bc6hRefineItems::Max => 0x08 | neighbour,
            Bc6hRefineItems::MaxRepick => 0x18 | neighbour,
        }
    }
}

/// BC6H Max refine of one 4-row band of a `width`-wide RGBA16F mip (raw half bits, row-major): `out` holds the band's
/// ISPC base blocks in raster order and is rewritten in place. A block that does not unpack (a reserved mode) is left.
/// On the value route every block that unpacks and is not kept takes `rrefine`'s MaxValue joint search; on the peak
/// route every block that unpacks takes `rrefine`'s MaxPeak search (neighbour, then joint moves, with peak admission
/// against `qmask`). With `MaxRepick` a block whose `no_repick` flag is false first takes `rrefine`'s re-pick, seeded
/// from the band's halves: on the value route `rgba_f16` must hold the stored values' binary16 halves. The kernel takes
/// the blocks grouped by region count and partition (`bc6h_band_key`), which writes the bytes raster order writes.
/// Panics when `width` is not a positive multiple of 4, a slice has the wrong length (`rgba_f16` 4 rows, `out` 16 bytes
/// per block, `tones` 0x7C00 rows, every other slice one entry per block), a peak-route source RGB half exceeds
/// `0x7BFF`, or the band exceeds the kernel's 32-bit offsets.
pub fn bc6h_refine_band(
    rgba_f16: &[[u16; 4]],
    width: u32,
    out: &mut [u8],
    refine: Bc6hRefine<'_>,
    items: Bc6hRefineItems,
) {
    bc6h_refine_band_on(rgba_f16, width, out, refine, items, ispc_target());
}

/// `bc6h_refine_band` on one ISPC code path instead of the CPU dispatch. Also panics when the CPU cannot run `target`.
pub fn bc6h_refine_band_on(
    rgba_f16: &[[u16; 4]],
    width: u32,
    out: &mut [u8],
    refine: Bc6hRefine<'_>,
    items: Bc6hRefineItems,
    target: IspcTarget,
) {
    assert!(
        target.supported(),
        "this CPU cannot run the {target:?} BC6H path"
    );
    let peak = matches!(refine, Bc6hRefine::Peak { .. });
    let run = Run {
        items: items.mask(peak),
        grouped: true,
        shim: forced(target),
    };
    refine_band(rgba_f16, width, out, refine, None, run);
}

/// Test only. The order `bc6h_refine_band_probe_order_on` hands a band's blocks to the kernel in.
#[cfg(feature = "test-hooks")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bc6hBandOrder {
    /// Production's order: by group key (region count and partition), raster order within a key.
    Grouped,
    /// Raster order, with no permuted copies.
    Raster,
}

/// Test only. `bc6h_refine_band_on` with any item mask, returning the kernel's per-block report: the error of the block
/// it wrote (the value error on the value route, the HDR error on the peak route), on the peak route the guard floors
/// of the base's decode that admission used, status 1 for a block that does not unpack, and `pack(unpack(base))`. A kept block's report is all zero, also when its base does not
/// unpack.
#[cfg(feature = "test-hooks")]
pub fn bc6h_refine_band_probe_on(
    rgba_f16: &[[u16; 4]],
    width: u32,
    out: &mut [u8],
    refine: Bc6hRefine<'_>,
    items: u32,
    target: IspcTarget,
) -> Vec<Bc6hRefineProbe> {
    bc6h_refine_band_probe_order_on(
        rgba_f16,
        width,
        out,
        refine,
        items,
        target,
        Bc6hBandOrder::Grouped,
    )
}

/// Test only. `bc6h_refine_band_probe_on` with the blocks handed to the kernel in `order`; blocks and probes come
/// back in raster order either way.
#[cfg(feature = "test-hooks")]
pub fn bc6h_refine_band_probe_order_on(
    rgba_f16: &[[u16; 4]],
    width: u32,
    out: &mut [u8],
    refine: Bc6hRefine<'_>,
    items: u32,
    target: IspcTarget,
    order: Bc6hBandOrder,
) -> Vec<Bc6hRefineProbe> {
    assert!(
        target.supported(),
        "this CPU cannot run the {target:?} BC6H path"
    );
    let (_, _, blocks) = check_band(rgba_f16, width, out);
    let mut probe = vec![Bc6hRefineProbe::default(); blocks];
    let run = Run {
        items,
        grouped: order == Bc6hBandOrder::Grouped,
        shim: forced(target),
    };
    refine_band(rgba_f16, width, out, refine, Some(&mut probe), run);
    probe
}

/// Test only. The kernel's block order of a band and the scratch it left (empty when it got none).
#[cfg(feature = "test-hooks")]
fn recorded_scratch(
    rgba_f16: &[[u16; 4]],
    width: u32,
    out: &mut [u8],
    refine: Bc6hRefine<'_>,
    items: u32,
    target: IspcTarget,
) -> (Vec<u32>, Vec<u64>) {
    let flags = match refine {
        Bc6hRefine::Value {
            keep, no_repick, ..
        } => raster_flags(Some(keep), no_repick),
        Bc6hRefine::Peak { no_repick, .. } => raster_flags(None, no_repick),
    };
    let order = band_order(out, &flags);
    let mut calls = bc6h_record_kernel_calls(|| {
        bc6h_refine_band_probe_on(rgba_f16, width, out, refine, items, target);
    });
    (order, calls.swap_remove(0).scratch)
}

/// Test only. One entry of the final pool's first list: a block that is live, with the shape of its state after the pick.
#[cfg(feature = "test-hooks")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bc6hFinalJob {
    /// The block's raster index in the band.
    pub block: u32,
    pub regions: u8,
    pub part: u8,
}

/// Test only. `bc6h_refine_band_probe_on`, returning the final pool's jobs in the order the kernel takes them in its first
/// sweep; empty where the call runs no pool.
#[cfg(feature = "test-hooks")]
pub fn bc6h_refine_band_final_jobs_on(
    rgba_f16: &[[u16; 4]],
    width: u32,
    out: &mut [u8],
    refine: Bc6hRefine<'_>,
    items: u32,
    target: IspcTarget,
) -> Vec<Bc6hFinalJob> {
    let (order, scratch) = recorded_scratch(rgba_f16, width, out, refine, items, target);
    let n = order.len();
    let at = (2 * SCRATCH_FLOORS_AT + SCRATCH_FLOORS) * n;
    let list = scratch
        .iter()
        .flat_map(|&w| [w as u32, (w >> 32) as u32])
        .skip(at)
        .take(n);
    list.take_while(|&job| job != u32::MAX)
        .map(|block| {
            let head = scratch[scratch_record(block as usize, SCRATCH_RECORDS - 1)];
            Bc6hFinalJob {
                block: order[block as usize],
                regions: if head as u8 >= 10 { 1 } else { 2 },
                part: (head >> 8) as u8,
            }
        })
        .collect()
}

/// Test only. The bits of a peak block's base error as the pick pass sums it, of its state's error (the winner's, or the
/// base's), and of its 16 guard floors and max floor as the seed pass left them; all zero where the call gets no scratch.
/// For a block that is not live (kept, or a reserved mode) the kernel writes none of it, so the words are the host's
/// all-ones fill.
#[cfg(feature = "test-hooks")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bc6hStateError {
    pub base: u64,
    pub state: u64,
    pub floors: [u32; SCRATCH_FLOORS],
}

/// Test only. `bc6h_refine_band_probe_on`, returning each block's `Bc6hStateError` in raster order (record 0's error
/// words and record 8's in the kernel's scratch).
#[cfg(feature = "test-hooks")]
pub fn bc6h_refine_band_state_errors_on(
    rgba_f16: &[[u16; 4]],
    width: u32,
    out: &mut [u8],
    refine: Bc6hRefine<'_>,
    items: u32,
    target: IspcTarget,
) -> Vec<Bc6hStateError> {
    let (order, scratch) = recorded_scratch(rgba_f16, width, out, refine, items, target);
    let n = order.len();
    let mut errors = vec![Bc6hStateError::default(); n];
    if !scratch.is_empty() {
        // A record's sixth word is its error.
        let words = |w: usize| (scratch[w / 2] >> (32 * (w % 2))) as u32;
        for (kb, &raster) in order.iter().enumerate() {
            errors[raster as usize] = Bc6hStateError {
                base: scratch[scratch_record(kb, 0) + 5],
                state: scratch[scratch_record(kb, SCRATCH_RECORDS - 1) + 5],
                floors: std::array::from_fn(|i| {
                    words(2 * SCRATCH_FLOORS_AT * n + SCRATCH_FLOORS * kb + i)
                }),
            };
        }
    }
    errors
}

/// Test only. One entry of the polish pool's first job list: a chosen seed of a block that re-picks.
#[cfg(feature = "test-hooks")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bc6hPolishJob {
    /// The block's raster index in the band.
    pub block: u32,
    /// The seed's place among the block's chosen ones, least error first.
    pub rank: u8,
    /// Its seed slot (`rrefine::bc6h::oracle::chosen_seeds` on the value route, `chosen_seeds_hdr` on the peak route).
    pub slot: u8,
    pub regions: u8,
    pub part: u8,
}

/// Test only. `bc6h_refine_band_probe_on`, returning the polish pool's jobs in the order the kernel takes them in its
/// first sweep; empty where the call runs no pool.
#[cfg(feature = "test-hooks")]
pub fn bc6h_refine_band_jobs_on(
    rgba_f16: &[[u16; 4]],
    width: u32,
    out: &mut [u8],
    refine: Bc6hRefine<'_>,
    items: u32,
    target: IspcTarget,
) -> Vec<Bc6hPolishJob> {
    let (order, scratch) = recorded_scratch(rgba_f16, width, out, refine, items, target);
    let list = (scratch.iter().skip(SCRATCH_LISTS_AT * order.len()))
        .take(SCRATCH_LIST_WORDS * order.len());
    list.flat_map(|&w| [w as u32, (w >> 32) as u32])
        .take_while(|&job| job != u32::MAX)
        .map(|job| {
            let (block, rank) = (job as usize / 8, job as usize % 8);
            let head = scratch[scratch_record(block, rank)];
            Bc6hPolishJob {
                block: order[block],
                rank: rank as u8,
                slot: (head >> 16) as u8,
                regions: if head as u8 >= 10 { 1 } else { 2 },
                part: (head >> 8) as u8,
            }
        })
        .collect()
}

/// Test only. The group key `refine_band` sorts a block by: 67 for a kept block or a reserved mode, otherwise
/// `(no_repick ? 34 : 0) + (one region ? 0 : 1 + partition)`.
#[cfg(feature = "test-hooks")]
pub fn bc6h_band_key(block: &[u8; 16], keep: bool, no_repick: bool) -> u8 {
    band_key(block, flag_byte(keep, no_repick))
}

/// Test only. The block order `refine_band` hands the kernel for a band of `blocks` (16 bytes each) with these flags.
/// Panics when a slice has the wrong length.
#[cfg(feature = "test-hooks")]
pub fn bc6h_band_order(blocks: &[u8], keep: &[bool], no_repick: &[bool]) -> Vec<u32> {
    band_order(blocks, &hook_flags(blocks, keep, no_repick))
}

/// Test only. The flag bytes (bit 0 keep, bit 1 no re-pick) `refine_band` hands the kernel, in its block order.
/// Panics when a slice has the wrong length.
#[cfg(feature = "test-hooks")]
pub fn bc6h_band_permuted_flags(blocks: &[u8], keep: &[bool], no_repick: &[bool]) -> Vec<u8> {
    let flags = hook_flags(blocks, keep, no_repick);
    permuted(&flags, &band_order(blocks, &flags))
}

/// Test only. What one refine kernel call was handed: the flag bytes and the blocks (16 bytes each), in the order the
/// kernel reads them; and the scratch as the kernel left it (empty when it got none).
#[cfg(feature = "test-hooks")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bc6hKernelCall {
    pub flags: Vec<u8>,
    pub blocks: Vec<u8>,
    pub scratch: Vec<u64>,
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static KERNEL_CALLS: std::cell::RefCell<Option<Vec<Bc6hKernelCall>>> =
        const { std::cell::RefCell::new(None) };
}

/// Test only. Runs `f` and returns every refine kernel call it made on this thread, in order.
#[cfg(feature = "test-hooks")]
pub fn bc6h_record_kernel_calls(f: impl FnOnce()) -> Vec<Bc6hKernelCall> {
    KERNEL_CALLS.with(|calls| *calls.borrow_mut() = Some(Vec::new()));
    f();
    KERNEL_CALLS.with(|calls| calls.borrow_mut().take().unwrap_or_default())
}

#[cfg(feature = "test-hooks")]
fn hook_flags(blocks: &[u8], keep: &[bool], no_repick: &[bool]) -> Vec<u8> {
    assert_eq!(blocks.len() % 16, 0, "blocks must be 16 bytes each");
    assert_eq!(keep.len(), blocks.len() / 16, "one keep flag per block");
    raster_flags(Some(keep), no_repick)
}

/// The kernel's flag byte: bit 0 keep, bit 1 no re-pick.
fn flag_byte(keep: bool, no_repick: bool) -> u8 {
    u8::from(keep) | u8::from(no_repick) << 1
}

/// One flag byte per block in raster order (one Vec per band); the peak route has no keep flags.
fn raster_flags(keep: Option<&[bool]>, no_repick: &[bool]) -> Vec<u8> {
    if let Some(keep) = keep {
        assert_eq!(keep.len(), no_repick.len(), "one re-pick flag per block");
    }
    no_repick
        .iter()
        .enumerate()
        .map(|(b, &n)| flag_byte(keep.is_some_and(|k| k[b]), n))
        .collect()
}

/// Group keys run 0..BAND_KEYS (hand value: 34 per `no_repick` half, the last one for blocks the kernel leaves).
const BAND_KEYS: usize = 68;

/// The group key of a block with kernel flag byte `flag` (see `bc6h_band_key`). Blocks that share a key take the same
/// branches through the kernel's search, so a gang of them does not diverge (plan 3.4-bc6h-ispc-refine, Task 5c).
fn band_key(block: &[u8; 16], flag: u8) -> u8 {
    const LEFT: u8 = BAND_KEYS as u8 - 1;
    if flag & 1 != 0 {
        return LEFT;
    }
    // The mode field (two bits below 2, else five; `rrefine` block.rs `unpack`, kernel.ispc `bc6r_mode_field`) and the
    // partition at bits 77-81. `rrefine` is only a dev-dependency here, so the header is read again.
    let v = u128::from_le_bytes(*block);
    let two_regions = v & 3 < 2
        || match v & 0x1f {
            0x02 | 0x06 | 0x0a | 0x0e | 0x12 | 0x16 | 0x1a | 0x1e => true,
            0x03 | 0x07 | 0x0b | 0x0f => false,
            _ => return LEFT,
        };
    let shape = if two_regions {
        1 + ((v >> 77) & 0x1f) as u8
    } else {
        0
    };
    34 * ((flag >> 1) & 1) + shape
}

/// The band's blocks in kernel order: a stable counting sort by `band_key`, so a key's blocks keep raster order and
/// the order depends only on the band's own bytes and flags. One Vec per band; the counts live on the stack.
fn band_order(out: &[u8], flags: &[u8]) -> Vec<u32> {
    let blocks = out.as_chunks::<16>().0;
    let mut start = [0u32; BAND_KEYS + 1];
    for (block, &flag) in blocks.iter().zip(flags) {
        start[usize::from(band_key(block, flag)) + 1] += 1;
    }
    for k in 1..=BAND_KEYS {
        start[k] += start[k - 1];
    }
    let mut order = vec![0u32; blocks.len()];
    for (b, (block, &flag)) in blocks.iter().zip(flags).enumerate() {
        let slot = &mut start[usize::from(band_key(block, flag))];
        order[*slot as usize] = b as u32;
        *slot += 1;
    }
    order
}

/// `items` in kernel order.
fn permuted<T: Copy>(items: &[T], order: &[u32]) -> Vec<T> {
    order.iter().map(|&b| items[b as usize]).collect()
}

/// The row stride and width of a 4-row band as the kernel's `int`s. Panics when `width` is not a positive multiple of 4
/// or the band exceeds the kernel's 32-bit offsets: ISPC's varying offsets are 32-bit, and the largest buffer is the
/// refine's scratch (640 bytes per block, so 160 per texel of width; the band's own 4 rows take 32).
fn band_geometry(width: u32) -> (i32, i32) {
    assert!(
        width > 0 && width.is_multiple_of(4),
        "width must be a positive multiple of 4"
    );
    assert!(
        2 * BC6H_SCRATCH_WORDS as u64 * u64::from(width) <= i32::MAX as u64,
        "band exceeds the kernel's 32-bit offsets"
    );
    // Both fit: the assert above bounds `width * 160`.
    (width as i32 * 8, width as i32)
}

/// `band_geometry` and the block count, after checking that `rgba_f16` holds 4 rows and `out` 16 bytes per block.
fn check_band(rgba_f16: &[[u16; 4]], width: u32, out: &[u8]) -> (i32, i32, usize) {
    let (stride, width_i) = band_geometry(width);
    let blocks = width as usize / 4;
    assert_eq!(
        rgba_f16.len(),
        width as usize * 4,
        "pixel count does not match width*4"
    );
    assert_eq!(out.len(), blocks * 16, "out must hold 16 bytes per block");
    (stride, width_i, blocks)
}

/// How `refine_band` runs the kernel: the item mask, whether the blocks go in grouped order, and the shim number
/// (validated by `forced` after `supported()`).
struct Run {
    items: u32,
    grouped: bool,
    shim: i32,
}

/// A band's per-block route inputs, in the block order the kernel is handed.
#[derive(Clone, Copy)]
enum Inputs<'a> {
    Value {
        src: &'a [[f32; 48]],
    },
    Peak {
        tones: &'a [[f64; 13]],
        mip_peak: f32,
        qmask: &'a [u16],
    },
}

fn refine_band(
    rgba_f16: &[[u16; 4]],
    width: u32,
    out: &mut [u8],
    refine: Bc6hRefine<'_>,
    probe: Option<&mut [Bc6hRefineProbe]>,
    run: Run,
) {
    let (_, _, blocks) = check_band(rgba_f16, width, out);
    if let Some(probe) = &probe {
        assert_eq!(probe.len(), blocks, "one probe per block");
    }
    let (inputs, keep, no_repick) = match refine {
        Bc6hRefine::Value {
            src,
            keep,
            no_repick,
        } => {
            assert_eq!(src.len(), blocks, "one value source per block");
            assert_eq!(keep.len(), blocks, "one keep flag per block");
            (Inputs::Value { src }, Some(keep), no_repick)
        }
        Bc6hRefine::Peak {
            tones,
            mip_peak,
            qmask,
            no_repick,
        } => {
            assert_eq!(
                tones.len(),
                BC6H_TONE_ROWS,
                "the tone table has 0x7C00 rows"
            );
            assert_eq!(qmask.len(), blocks, "one qualification mask per block");
            // A 0x7C00 half would read the row past the tone table's end.
            assert!(
                rgba_f16.iter().all(|p| p[..3].iter().all(|&h| h <= 0x7BFF)),
                "a source RGB half exceeds 0x7BFF"
            );
            let inputs = Inputs::Peak {
                tones,
                mip_peak,
                qmask,
            };
            (inputs, None, no_repick)
        }
    };
    assert_eq!(no_repick.len(), blocks, "one re-pick flag per block");
    let flags = raster_flags(keep, no_repick);
    let order = run
        .grouped
        .then(|| band_order(out, &flags))
        .filter(|order| order.iter().enumerate().any(|(k, &b)| b as usize != k));
    let Some(order) = order else {
        call_kernel(rgba_f16, width, out, &flags, inputs, probe, &run);
        return;
    };
    // The kernel reads a block's inputs at its own position, so each input it reads is copied in kernel order (one
    // buffer per input per band, never per block; plan Task 5c's exception to "no clone of the band").
    let blocks_in = out.as_chunks::<16>().0;
    let mut kernel_out = permuted(blocks_in, &order);
    let kernel_flags = permuted(&flags, &order);
    let (kernel_src, kernel_qmask, kernel_rgba);
    let (rgba, inputs) = match inputs {
        Inputs::Value { src } => {
            kernel_src = permuted(src, &order);
            // The value route reads the surface only for the re-pick's (0x10) seeds.
            let rgba = if run.items & 0x10 != 0 {
                kernel_rgba = permuted_rows(rgba_f16, width as usize, &order);
                &kernel_rgba[..]
            } else {
                rgba_f16
            };
            (rgba, Inputs::Value { src: &kernel_src })
        }
        Inputs::Peak {
            tones,
            mip_peak,
            qmask,
        } => {
            kernel_qmask = permuted(qmask, &order);
            kernel_rgba = permuted_rows(rgba_f16, width as usize, &order);
            let inputs = Inputs::Peak {
                tones,
                mip_peak,
                qmask: &kernel_qmask,
            };
            (&kernel_rgba[..], inputs)
        }
    };
    let mut kernel_probe = probe
        .as_ref()
        .map(|_| vec![Bc6hRefineProbe::default(); blocks]);
    call_kernel(
        rgba,
        width,
        kernel_out.as_flattened_mut(),
        &kernel_flags,
        inputs,
        kernel_probe.as_deref_mut(),
        &run,
    );
    let blocks_out = out.as_chunks_mut::<16>().0;
    for (k, &b) in order.iter().enumerate() {
        blocks_out[b as usize] = kernel_out[k];
    }
    if let (Some(probe), Some(kernel_probe)) = (probe, kernel_probe) {
        for (k, &b) in order.iter().enumerate() {
            probe[b as usize] = kernel_probe[k];
        }
    }
}

/// The band's 4 rows with each block's 4x4 texels moved to its position in `order`.
fn permuted_rows(rgba_f16: &[[u16; 4]], width: usize, order: &[u32]) -> Vec<[u16; 4]> {
    let mut rows = Vec::with_capacity(rgba_f16.len());
    for row in rgba_f16.chunks_exact(width) {
        for &b in order {
            let x = 4 * b as usize;
            rows.extend_from_slice(&row[x..x + 4]);
        }
    }
    rows
}

/// One kernel call over a band whose blocks, flags, route inputs and probes share one block order.
fn call_kernel(
    rgba_f16: &[[u16; 4]],
    width: u32,
    out: &mut [u8],
    flags: &[u8],
    inputs: Inputs<'_>,
    probe: Option<&mut [Bc6hRefineProbe]>,
    run: &Run,
) {
    let (stride, width_i, blocks) = check_band(rgba_f16, width, out);
    assert_eq!(flags.len(), blocks, "one flag per block");
    let (peak, value_src, tones, qmask, mip_peak) = match inputs {
        Inputs::Value { src } => {
            assert_eq!(src.len(), blocks, "one value source per block");
            let src = src.as_ptr() as *const f32;
            (false, src, std::ptr::null(), std::ptr::null(), 0.0)
        }
        Inputs::Peak {
            tones,
            mip_peak,
            qmask,
        } => {
            assert_eq!(qmask.len(), blocks, "one qualification mask per block");
            assert_eq!(
                tones.len(),
                BC6H_TONE_ROWS,
                "the tone table has 0x7C00 rows"
            );
            let tones = tones.as_ptr() as *const f64;
            (true, std::ptr::null(), tones, qmask.as_ptr(), mip_peak)
        }
    };
    if let Some(probe) = &probe {
        assert_eq!(probe.len(), blocks, "one probe per block");
    }
    #[cfg(feature = "test-hooks")]
    KERNEL_CALLS.with(|calls| {
        if let Some(calls) = calls.borrow_mut().as_mut() {
            calls.push(Bc6hKernelCall {
                flags: flags.to_vec(),
                blocks: out.to_vec(),
                scratch: Vec::new(),
            });
        }
    });
    // One buffer per band. All ones, because `bc6h_refine_band_jobs_on` and `bc6h_refine_band_final_jobs_on` find the end
    // of their lists by them; the kernel does not need it, only those hooks.
    let mut scratch =
        (run.items & scratch_items(peak) != 0).then(|| vec![u64::MAX; BC6H_SCRATCH_WORDS * blocks]);
    // SAFETY: `rgba_f16` holds 4 rows of `width` RGBA16F texels with row pitch `stride`, and the kernel reads 4 rows;
    // `out` holds 16 bytes per block, which the kernel reads and rewrites; `flags` one byte per block; on the value
    // route `value_src` holds 48 floats per block and `tones` and `qmask` are null, which the kernel does not read
    // there; on the peak route `tones` has 0x7C00 rows of 13, every half the kernel looks up in it is at most 0x7BFF
    // (`refine_band` asserts it on the band these rows are, or are copied from), `qmask` holds one mask per block and
    // `value_src` is null; a given `probe` holds one 112-byte probe per block (the layout the shim asserts), and a
    // null one is not written (lengths asserted above); a given `scratch` holds the 80 words per block the kernel writes
    // and reads, and is given only where the inputs its passes read are not null: `value_src` on the value route,
    // `tones` and `qmask` on the peak route; with a null one the kernel runs no pool; the offsets fit 32 bits
    // (`band_geometry`); the shim number was validated by `forced` after `supported()`.
    unsafe {
        ffi::sdc_bc6h_refine(
            rgba_f16.as_ptr() as *const u16,
            width_i,
            stride,
            out.as_mut_ptr(),
            flags.as_ptr(),
            i32::from(peak),
            value_src,
            tones,
            qmask,
            mip_peak,
            run.items as i32,
            0,
            probe.map_or(std::ptr::null_mut(), |p| p.as_mut_ptr()),
            scratch
                .as_mut()
                .map_or(std::ptr::null_mut(), |s| s.as_mut_ptr()),
            run.shim,
        )
    };
    #[cfg(feature = "test-hooks")]
    KERNEL_CALLS.with(|calls| {
        if let Some(call) = calls.borrow_mut().as_mut().and_then(|c| c.last_mut()) {
            call.scratch = scratch.unwrap_or_default();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{band_geometry, strip_offsets_fit_i32, Bc6hRefineItems};

    #[test]
    fn the_items_are_the_kernel_masks() {
        // Hand values (plan 3.4-bc6h-ispc-refine D3): 0x08 MaxValue, 0x0A MaxPeak, 0x18 / 0x1A with the re-pick.
        assert_eq!(Bc6hRefineItems::Max.mask(false), 0x08);
        assert_eq!(Bc6hRefineItems::Max.mask(true), 0x0a);
        assert_eq!(Bc6hRefineItems::MaxRepick.mask(false), 0x18);
        assert_eq!(Bc6hRefineItems::MaxRepick.mask(true), 0x1a);
    }

    #[test]
    fn the_widest_band_fits() {
        // Hand value: 640 bytes * (13,421,772 / 4) blocks = 2,147,483,520, the most whose scratch fits i32.
        assert_eq!(band_geometry(13_421_772).1, 13_421_772);
    }

    #[test]
    #[should_panic(expected = "band exceeds the kernel's 32-bit offsets")]
    fn a_band_too_wide_for_the_scratch_is_refused() {
        // Hand value: 640 bytes * (13,421,776 / 4) blocks = 2,147,484,160 > i32::MAX.
        band_geometry(13_421_776);
    }

    #[test]
    fn a_four_row_strip_fits() {
        assert!(strip_offsets_fit_i32(4, 4));
    }

    #[test]
    fn a_very_tall_narrow_strip_does_not_fit() {
        // (1 << 26) rows * 32 bytes = 2 GiB
        assert!(!strip_offsets_fit_i32(4, 1 << 26));
    }

    #[test]
    fn two_gib_total_does_not_fit() {
        // stride 8 MiB: 256 rows = 2 GiB
        assert!(!strip_offsets_fit_i32(1 << 20, 256));
    }

    #[test]
    fn just_under_two_gib_fits() {
        // stride 8 MiB: 252 rows = 1.97 GiB
        assert!(strip_offsets_fit_i32(1 << 20, 252));
    }

    #[test]
    fn a_stride_that_fits_alone_is_not_enough() {
        // w * 8 = 2^30 fits i32, rows * stride = 2^32 does not
        assert!(!strip_offsets_fit_i32(1 << 27, 4));
    }
}
