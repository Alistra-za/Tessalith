//! Per-block refinement for unsigned BC6H.

mod block;
mod guard;
mod metric;
mod search;

pub use guard::mip_peak;
pub use search::{refine_hdr_block, refine_value_block};

#[cfg(feature = "test-hooks")]
pub use metric::tone_table_bytes;
#[cfg(feature = "test-hooks")]
pub use search::{
    refine_hdr_block_with_mask, refine_value_block_with_accumulator, ValueAccumulator,
};
