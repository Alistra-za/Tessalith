//! BC1: the total-ordering tables and the two-decoder ("dual", NVIDIA plus AMD) palettes of rgbcx's `cBC1Dual` mode
//! (Note HY2), and the encode at rgbcx levels 10, 12, 13, 15 and 18 (`params`, Note HY15) with four- and three-colour
//! blocks and plain or perceptual weights (Notes HY3, HY4) and with one-bit alpha (Note HY5). `tables` is generated
//! from the vendored text by `tools/gen-bcenc-tables.py`; `palette` ports the palette and single-colour code; `params`
//! holds each level's search depth; `encode` drives the encode, `initial` picks the starting endpoints, `fit` holds the
//! least-squares fits and rounding, `order_keys` fits a whole 4- or 3-colour total-ordering pass at once (Note HY13),
//! `sels` the selector searches; `alpha` is the one-bit-alpha encode; `channel` picks the per-block weights of the
//! channel-weighted encode (Note NF1). `frames` holds the entries that run the encode and
//! the one-bit-alpha encode on a code path: as plain code, or compiled again with AVX2 (Note HY21).

pub(crate) mod alpha;
pub mod channel;
pub(crate) mod encode;
mod fit;
pub(crate) mod frames;
// For `coverage_tests`, which checks the class generators' restated rounding against the port's and builds the
// total-ordering tables on its own thread.
#[cfg(test)]
pub(crate) use fit::{build_order_tables, order_tables, precise_round_565, to_5, to_6};
mod initial;
mod order_keys;
pub mod palette;
mod params;
// Read by the integration tests (`tests/levels.rs`) and `lib.rs`'s `BC1_FAST_LEVEL` assert.
#[doc(hidden)]
pub use params::LEVELS;
#[cfg(test)]
pub(crate) use params::{params, Params};
mod seen;
mod sels;
pub mod tables;

/// The R, G, B error weights with perceptual off: plain squared error.
pub const PLAIN: [i32; 3] = [1, 1, 1];
/// The weights `set_bc1_perceptual(true)` stores (sdc patch "bc1 perceptual"): Rec.709 luma scaled to 256.
pub const PERCEPTUAL: [i32; 3] = [54, 183, 19];

/// How much each decoder's error counts, NVIDIA then AMD. (1, 1) is rgbcx's `cBC1Dual`: today's bytes.
pub(crate) const DUAL: [i32; 2] = [1, 1];

/// The weights the shim's `Bc1Weights` sets around a call: [`PERCEPTUAL`] or [`PLAIN`].
pub(crate) fn weights(perceptual: bool) -> [i32; 3] {
    if perceptual {
        PERCEPTUAL
    } else {
        PLAIN
    }
}

/// A block's two endpoints as 5:6:5 codes, r, g, b: `l` is rgbcx's `lr, lg, lb` (linear selector 0), `h` its
/// `hr, hg, hb` (linear selector 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ends {
    pub l: [i32; 3],
    pub h: [i32; 3],
}

/// What `encode_bc1` gathers from the texels before it picks endpoints.
pub(crate) struct BlockStats {
    pub min: [i32; 3],
    pub max: [i32; 3],
    pub avg: [i32; 3],
    pub total: [i32; 3],
    pub grayscale: bool,
}
