//! Safe wrappers over the vendored BC encoders (bc7e, ISPC TC).
mod bc6h;
mod bc7;
pub mod bc7_fixup;
mod ffi;
mod target;

pub use bc6h::*;
pub use bc7::{
    bc7e_compress_blocks, bc7e_compress_blocks_on, bc7e_compress_blocks_tuned,
    bc7e_compress_blocks_tuned_on, bc7e_compress_blocks_weighted, bc7e_compress_blocks_weighted_on,
    Bc7FlatTolerance, Bc7Level, Bc7Params, Bc7Tune, BC7_FLAT_TOLERANCE_DATA,
    BC7_FLAT_TOLERANCE_DEFAULT,
};
#[cfg(feature = "test-hooks")]
pub use bc7::{
    bc7e_compress_blocks_chunked, bc7e_compress_blocks_routed, bc7e_compress_blocks_tuned_chunked,
    bc7e_compress_blocks_weighted_chunked, bc7e_level_flat_tolerance,
};
#[cfg(feature = "test-hooks")]
pub use target::{intel_cpu, skip_byte_pins, ShimRoute};
pub use target::{ispc_target, IspcTarget};

use std::sync::Once;

static INIT: Once = Once::new();

/// Initialise bc7e and the BC6H profiles once per process. Safe to call from any thread, any number of times.
pub fn init() {
    // SAFETY: `Once` runs `sdc_init` once, as it requires (it writes the shim's global parameter tables).
    INIT.call_once(|| unsafe { ffi::sdc_init() });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Versions {
    pub bc7enc_rdo: &'static str,
    pub ispctc: &'static str,
    pub ispc: &'static str,
    /// bc7e patch 0001's name (`0001-exact-opaque-alpha`), frozen: the manifest's `bc7e_patch` tag, which every record
    /// carries (compared by name, Note NL).
    pub bc7e_patch: Option<&'static str>,
    /// The names a record's BC7-only `bc7e_fixes` tag can have: the forked kernel's revision that last changed the
    /// route's bytes, then the route. `nm` takes per-block direction weights, `pdm` is a packed data map, `std` the rest
    /// (Note NL); `bc7e-r2-pdm` is a data map at Max whose alpha is opaque for certain or holds data, encoded with the signed
    /// partition estimate (Notes PC4, PC6).
    pub bc7e_fixes: [&'static str; 4],
    /// Today's full name of the Max BC6H in-range route (MaxValue), `fork-bc6h-rN-ir`, or `None` when it is not named.
    /// Each route's name moves on its own, when that route's output changes (Note NN).
    pub bc6h_max_ir: Option<&'static str>,
    /// Today's full name of the Max BC6H HDR route (MaxPeak), `fork-bc6h-rN-hdr`, or `None` when it is not named
    /// (Note NN).
    pub bc6h_max_hdr: Option<&'static str>,
    /// The sdc patches of rgbcx (BC4 palette rounded to nearest, M6 Track D; BC4 block search; BC1 dual; BC3 alpha guard cutoff in `mode_flag` bits 8..15; BC1 1-bit alpha; BC1 perceptual weights), which `bcenc` ports; README-VENDOR.md. The C++ left the build after commit e2423519; the name stays, as the manifest tag's.
    pub rgbcx_patch: Option<&'static str>,
}

pub fn versions() -> Versions {
    Versions {
        bc7enc_rdo: "b943862",
        rgbcx_patch: Some(
            "bc4-round-to-nearest+bc4-search+bc1-dual+bc4-guard-cut+bc1-alpha+bc1-perceptual",
        ),
        ispctc: "79ddbc9",
        ispc: "1.32.0",
        bc7e_patch: Some("0001-exact-opaque-alpha"),
        bc7e_fixes: ["bc7e-r1-nm", "bc7e-r1-pdm", "bc7e-r1-std", "bc7e-r2-pdm"],
        bc6h_max_ir: Some("fork-bc6h-r1-ir"),
        bc6h_max_hdr: Some("fork-bc6h-r1-hdr"),
    }
}

/// Re-arrange a row-major RGBA8 image into 4x4 blocks (row-major blocks, row-major texels inside a block).
/// Texels past the right or bottom edge replicate the nearest edge texel.
pub fn gather_blocks(px: &[[u8; 4]], width: u32, height: u32) -> Vec<[u8; 4]> {
    let (w, h) = (width as usize, height as usize);
    assert!(w > 0 && h > 0, "empty image");
    assert_eq!(px.len(), w * h, "pixel count does not match width*height");
    let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
    let mut out = Vec::with_capacity(bw * bh * 16);
    for by in 0..bh {
        for bx in 0..bw {
            for y in 0..4 {
                let sy = (by * 4 + y).min(h - 1);
                for x in 0..4 {
                    let sx = (bx * 4 + x).min(w - 1);
                    out.push(px[sy * w + sx]);
                }
            }
        }
    }
    out
}
