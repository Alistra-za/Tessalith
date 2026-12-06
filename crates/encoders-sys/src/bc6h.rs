use crate::target::{forced, ispc_target, IspcTarget};
#[cfg(feature = "test-hooks")]
use crate::target::{shim_number, ShimRoute};
use crate::{ffi, init};

/// ISPC TC BC6H effort levels. The discriminants index `g_bc6` in the shim, which has no range check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bc6hLevel {
    Veryfast = 0,
    Fast = 1,
    Basic = 2,
    Slow = 3,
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
    // `level` comes from the closed `Bc6hLevel` enum (0..=7, `g_bc6[8]`), which the shim indexes
    // without a range check; a forced `target` was checked by `bc6h_compress_rows_on` or `shim_number`.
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
    /// 0 ok, 1 the base does not unpack.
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
/// a source RGB half exceeds `0x7BFF` while `tones` is given (the row past the table's end), or the CPU cannot run
/// `target`.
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
    assert!(
        width > 0 && width.is_multiple_of(4),
        "width must be a positive multiple of 4"
    );
    let w = width as usize;
    let blocks = w / 4;
    assert_eq!(rgba_f16.len(), w * 4, "pixel count does not match width*4");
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
    // ISPC's varying offsets are 32-bit: the band's input offsets, and the value sources (48 floats of 4 bytes per
    // block), the largest new buffer.
    assert!(
        strip_offsets_fit_i32(width, 4) && 48 * (w as u64) <= i32::MAX as u64,
        "band exceeds the kernel's 32-bit offsets"
    );
    let stride = i32::try_from(w * 8).expect("row stride exceeds i32");
    let width_i = i32::try_from(width).expect("width exceeds i32");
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

#[cfg(test)]
mod tests {
    use super::strip_offsets_fit_i32;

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
