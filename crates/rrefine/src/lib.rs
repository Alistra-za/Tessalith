//! Block-compression refinement.

pub mod bc6h;
pub use bc6h::mip_peak;

/// RGB components as raw binary16 bits, in R, G, B order.
pub type Rgb = [u16; 3];

/// Widen a binary16 bit pattern to f32, exactly for finite values.
pub fn h2f(bits: u16) -> f32 {
    half::f16::from_bits(bits).to_f32()
}

#[cfg(test)]
mod tests {
    use super::h2f;

    #[test]
    fn half_bits_widen_exactly() {
        for (bits, expected) in [
            (0x0000, 0.0_f32),
            (0x0001, 1.0 / 16_777_216.0),
            (0x0400, 1.0 / 16_384.0),
            (0x3e01, 1.5 + 1.0 / 1024.0),
            (0x7bff, 65_504.0),
        ] {
            assert_eq!(h2f(bits).to_bits(), expected.to_bits(), "half {bits:#06x}");
        }
    }
}
