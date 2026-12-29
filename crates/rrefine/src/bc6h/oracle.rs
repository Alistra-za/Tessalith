//! Reference inputs and outputs for BC6H kernel differential tests.

use super::block::{decode, pack, unpack, MODES};
use super::metric::{Hdr, InRange, Metric};
use super::search::{hdr_search, value_search, Observation};
use crate::Rgb;

pub use super::guard::guard_floors;
pub use super::repick::{REPICK_PARTS, REPICK_POLISH, REPICK_PTOP};
pub use super::search::{
    refine_hdr_block, refine_hdr_block_items, refine_value_block_items, ITEM_JOINT, ITEM_NEIGH,
    ITEM_REPICK,
};

pub mod witness;

/// Decode a valid unsigned BC6H block to texel-major binary16 RGB.
pub fn decode_block(base: &[u8; 16]) -> Option<[Rgb; 16]> {
    unpack(base).ok().map(|model| decode(&model))
}

/// Pack the model read from a valid unsigned BC6H block.
pub fn repack(base: &[u8; 16]) -> Option<[u8; 16]> {
    pack(&unpack(base).ok()?).ok()
}

/// The region count (1 or 2) and partition (0 for one region) of a valid unsigned BC6H block.
pub fn regions_and_part(base: &[u8; 16]) -> Option<(u8, u8)> {
    unpack(base)
        .ok()
        .map(|model| (MODES[usize::from(model.mode)].regions, model.part))
}

/// The seed slots the value route's re-pick polishes for a Grid source, least error first, ties to the lower slot, in
/// the kernel's numbering: 10 x partition rank + mode, then 80 to 83 for the one-region modes. They do not depend on
/// the block's base. Empty for a Wide source, which never re-picks.
pub fn chosen_seeds(src: &[[f32; 3]; 16]) -> Vec<u8> {
    let mut observation = Observation::default();
    // All zero bytes are a valid block: mode 0, every code and index 0.
    value_search(src, &[0; 16], ITEM_REPICK, &mut observation);
    observation.chosen
}

/// `chosen_seeds` on the peak route: the slots the re-pick polishes for an HDR source (halves up to `0x7BFF`), by the
/// HDR error, ties to the lower slot. They depend on neither the base nor the guard.
pub fn chosen_seeds_hdr(src: &[Rgb; 16]) -> Vec<u8> {
    let rgba = src.map(|[r, g, b]| [r, g, b, 0]);
    let mip_peak = super::mip_peak(&rgba, 4, || false).expect("finite halves");
    let mut observation = Observation::default();
    hdr_search(src, &[0; 16], mip_peak, ITEM_REPICK, &mut observation);
    observation.chosen
}

/// Sum the exact Grid errors from already scaled source values.
pub fn value_error(src48: &[f32; 48], dec: &[Rgb; 16]) -> u128 {
    let src = std::array::from_fn(|t| [src48[3 * t], src48[3 * t + 1], src48[3 * t + 2]]);
    InRange.block_pre(&src, dec)
}

/// Sum the HDR errors in metric order over all texels and exposures.
pub fn hdr_error(src: &[Rgb; 16], dec: &[Rgb; 16]) -> f64 {
    Hdr::new().block(src, dec)
}

#[cfg(test)]
mod tests;
