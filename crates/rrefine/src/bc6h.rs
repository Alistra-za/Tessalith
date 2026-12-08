//! Per-block refinement for unsigned BC6H.

mod block;
mod guard;
mod metric;
#[cfg(any(test, feature = "test-hooks"))]
mod repick;
mod search;
mod skip;

pub use guard::{mip_peak, peak_qmask};
pub use metric::{tone_table, value_grid_source};
pub use search::{refine_hdr_block, refine_value_block};
pub use skip::{hdr_natural, skip_threshold, skips_repick, value_natural};

#[cfg(feature = "test-hooks")]
pub use metric::{tone_table_bytes, PreselectCounts, ValueAccumulator};
#[cfg(feature = "test-hooks")]
pub use search::{
    refine_hdr_block_with_diagnostics, refine_hdr_block_with_mask,
    refine_value_block_with_accumulator, refine_value_block_with_preselect_counts,
};

#[cfg(any(test, feature = "test-hooks"))]
pub mod oracle;

/// Whether the bytes have a supported unsigned BC6H block model.
pub fn unpacks(base: &[u8; 16]) -> bool {
    block::unpack(base).is_ok()
}
