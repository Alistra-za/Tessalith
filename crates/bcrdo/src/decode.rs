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
