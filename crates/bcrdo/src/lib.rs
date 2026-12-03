//! LZ4-native rate-distortion optimization for BC textures.
#![forbid(unsafe_code)]

mod bc7d;
pub mod core;
mod cost;
mod decode;
mod guard;
mod hits;
mod level;
mod prefilter;
mod smooth;

#[cfg(test)]
mod coverage_tests;
#[cfg(test)]
#[path = "../tests/support/gen.rs"]
pub(crate) mod gen;

pub use level::{apply_level, Place, Stats};
#[doc(hidden)]
pub use prefilter::bc1_strong_weight_bits;
pub use prefilter::{prefilter_bc1_strong, prefilter_bc1_strong_cancellable};

/// Formats the RDO core can score.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Bc1,
    Bc3,
    Bc7,
}

impl Format {
    /// Bytes per encoded 4 x 4 block.
    pub const fn block_bytes(self) -> usize {
        match self {
            Self::Bc1 => 8,
            Self::Bc3 | Self::Bc7 => 16,
        }
    }
}

/// Scoring parameters and guards for one level.
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub format: Format,
    pub lambda: f32,
    /// Minimum decoded BC7 alpha on fully opaque input blocks, when enabled.
    pub opaque_alpha_min: Option<u8>,
    /// Alpha coverage cutoff, when enabled on BC3 or BC7.
    pub cut: Option<u8>,
    /// BC7 exact-channel mask, bit 0 R through bit 3 A.
    pub exact_mask: u8,
    /// Preserve BC3 alpha-half bytes or every BC7 texel's decoded alpha.
    pub exact_alpha: bool,
}

/// The caller cancelled a run and must discard its partial output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cancelled;
