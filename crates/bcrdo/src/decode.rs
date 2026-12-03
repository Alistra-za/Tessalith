//! The decoders the prototype scores with (Design "Guards inside the pass"):
//! - BC7: `bcdec_rs::bc7` (Tessalith's reader), byte 0 = 0 refused before decoding;
//! - BC1 (and BC3's colour half): `bcenc::bc1::palette::dual_palette`, the NVIDIA and AMD palettes of rgbcx;
//! - BC3's alpha half: `bcdec_rs::bc3`'s `smooth_alpha_block` arithmetic (bcdec_rs 0.2.0 `src/lib.rs:1315-1354`);

/// BC7 through bcdec_rs. Returns false for byte 0 = 0 (an invalid mode, refused).
#[inline]
pub fn bc7(block: &[u8], out: &mut [[u8; 4]; 16]) -> bool {
    if block[0] == 0 {
        return false;
    }
    let mut buf = [0u8; 64];
    bcdec_rs::bc7(block, &mut buf, 16);
    for (i, o) in out.iter_mut().enumerate() {
        o.copy_from_slice(&buf[i * 4..i * 4 + 4]);
    }
    true
}

/// The BC3 alpha palette exactly as bcdec_rs 0.2.0 `smooth_alpha_block` computes it.
#[inline]
pub fn bc3_alpha_palette(e0: u8, e1: u8) -> [u8; 8] {
    let (a0, a1) = (e0 as u32, e1 as u32);
    let mut a = [a0, a1, 0, 0, 0, 0, 0, 0];
    if a0 > a1 {
        a[2] = (6 * a0 + a1 + 1) / 7;
        a[3] = (5 * a0 + 2 * a1 + 1) / 7;
        a[4] = (4 * a0 + 3 * a1 + 1) / 7;
        a[5] = (3 * a0 + 4 * a1 + 1) / 7;
        a[6] = (2 * a0 + 5 * a1 + 1) / 7;
        a[7] = (a0 + 6 * a1 + 1) / 7;
    } else {
        a[2] = (4 * a0 + a1 + 1) / 5;
        a[3] = (3 * a0 + 2 * a1 + 1) / 5;
        a[4] = (2 * a0 + 3 * a1 + 1) / 5;
        a[5] = (a0 + 4 * a1 + 1) / 5;
        a[6] = 0;
        a[7] = 255;
    }
    a.map(|v| v as u8)
}

/// The 3-bit selector of texel `t` (row-major) of an 8-byte BC3 alpha half.
#[inline]
pub fn bc4_sel(b: &[u8], t: usize) -> usize {
    let bits = u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) >> 16;
    ((bits >> (3 * t)) & 7) as usize
}

/// The 2-bit selector of texel `t` (row-major) of a BC1 block.
#[inline]
pub fn bc1_sel(b: &[u8], t: usize) -> usize {
    ((b[4 + t / 4] >> (2 * (t % 4))) & 3) as usize
}

/// A BC1 block's two palettes in block-selector order: `[model][sel] = [r, g, b]`, model 0 NVIDIA, 1 AMD; and
/// whether the block is in three-colour mode (c0 <= c1).
#[inline]
pub fn bc1_palettes(b: &[u8]) -> ([[[i32; 3]; 4]; 2], bool) {
    let c0 = u16::from_le_bytes([b[0], b[1]]) as i32;
    let c1 = u16::from_le_bytes([b[2], b[3]]) as i32;
    let three = c0 <= c1;
    let p = bcenc::bc1::palette::dual_palette(
        three,
        (c0 >> 11) & 31,
        (c0 >> 5) & 63,
        c0 & 31,
        (c1 >> 11) & 31,
        (c1 >> 5) & 63,
        c1 & 31,
    );
    // rgbcx's linear order to block-selector order: four-colour block selectors 0, 1, 2, 3 are entries 0, 3, 1, 2.
    let map: [usize; 4] = if three { [0, 1, 2, 3] } else { [0, 3, 1, 2] };
    let mut out = [[[0i32; 3]; 4]; 2];
    for (m, model) in out.iter_mut().enumerate() {
        for (slot, e) in model.iter_mut().zip(map) {
            *slot = [p.r[m][e], p.g[m][e], p.b[m][e]];
        }
    }
    (out, three)
}

#[cfg(test)]
mod tests {
    use super::*;
    use texcore::dds::DdsPixelFormat;
    use texcore::decode::{bc1_block_nvidia, decode_level, Decoded};

    #[test]
    fn bc7_decoder_rejects_only_mode_byte_0() {
        for first in 0..=255 {
            let mut block = [0x59; 16];
            block[0] = first;
            let mut out = [[0; 4]; 16];
            assert_eq!(bc7(&block, &mut out), first != 0);
            if first != 0 {
                let Decoded::Ldr(expected) =
                    decode_level(DdsPixelFormat::Bc7 { srgb: false }, 4, 4, &block).unwrap()
                else {
                    panic!("expected BC7 LDR");
                };
                assert_eq!(out.as_slice(), expected.as_slice());
            }
        }
    }

    #[test]
    fn bc1_selector_map_and_three_colour_rule() {
        let four = [0xa7, 0xeb, 0xd4, 0x29, 0xe4, 0x1b, 0x39, 0x93];
        let three = [0xd4, 0x29, 0xa7, 0xeb, 0xe4, 0x1b, 0x39, 0x93];
        for (block, want_three) in [(four, false), (three, true)] {
            let (pal, is_three) = bc1_palettes(&block);
            assert_eq!(is_three, want_three);
            if !is_three {
                // Hand values for selector 2 with the four-colour endpoints.
                assert_eq!([pal[0][2][0], pal[1][2][0]], [173, 174]);
            }
            for (t, p) in bc1_block_nvidia(&block).iter().enumerate() {
                let s = bc1_sel(&block, t);
                if !is_three || s != 3 {
                    assert_eq!(pal[0][s], [p[0], p[1], p[2]].map(i32::from));
                } else {
                    assert_eq!(p[3], 0);
                }
            }
        }
    }

    #[test]
    fn bc3_alpha_decodes_as_texcore() {
        let selectors = (0..16).fold(0u64, |bits, t| bits | (t % 8) << (16 + 3 * t));
        let mut block = [0; 16];
        block[..8].copy_from_slice(&selectors.to_le_bytes());
        for a0 in 0..=255 {
            for a1 in 0..=255 {
                block[..2].copy_from_slice(&[a0, a1]);
                let palette = bc3_alpha_palette(a0, a1);
                let Decoded::Ldr(expected) =
                    decode_level(DdsPixelFormat::Bc3 { srgb: false }, 4, 4, &block).unwrap()
                else {
                    panic!("expected BC3 LDR");
                };
                for (t, p) in expected.iter().enumerate() {
                    assert_eq!(palette[bc4_sel(&block, t)], p[3], "{a0}, {a1}, texel {t}");
                }
            }
        }
        assert_eq!(bc3_alpha_palette(129, 119)[2], 127); // Hand value.
    }
}
