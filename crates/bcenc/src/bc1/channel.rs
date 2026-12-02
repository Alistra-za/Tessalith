//! The "Channel weighted" BC1 encode (Note NF1): rgbcx's search unchanged, with the error weights chosen per block from
//! the block's own range in each channel. A channel that varies little in a block gets a large weight (its steps show
//! as banding), and R and B count four times as much as G.

/// The R, G, B error weights of one block, summing to 256 (the bound `sels.rs` takes: each 1..=256, sum at most 256).
/// With `r_c` the block's `max - min` of the 8-bit channel (alpha ignored), `d_c = max(r_c, 8)` and
/// `raw_c = bias_c * prod_{k != c} d_k` for `bias = [4, 1, 4]`, the weight is `256 * raw_c / S` for `S = sum raw`,
/// floored; the 0 to 2 leftover units go one each to the largest remainders, ties to the lower channel. All integer.
pub fn channel_weights(px: &[[u8; 4]; 16]) -> [i32; 3] {
    let mut lo = [255u64; 3];
    let mut hi = [0u64; 3];
    for t in px {
        for c in 0..3 {
            lo[c] = lo[c].min(u64::from(t[c]));
            hi[c] = hi[c].max(u64::from(t[c]));
        }
    }
    let d: [u64; 3] = std::array::from_fn(|c| (hi[c] - lo[c]).max(8));
    let raw = [4 * d[1] * d[2], d[0] * d[2], 4 * d[0] * d[1]];
    let s = raw[0] + raw[1] + raw[2];
    let mut w = [0i32; 3];
    let mut rem = [0u64; 3];
    for c in 0..3 {
        w[c] = (256 * raw[c] / s) as i32;
        rem[c] = 256 * raw[c] % s;
    }
    let mut left = 256 - (w[0] + w[1] + w[2]);
    let mut given = [false; 3];
    while left > 0 {
        let mut best = 3;
        for c in 0..3 {
            if !given[c] && (best == 3 || rem[c] > rem[best]) {
                best = c;
            }
        }
        given[best] = true;
        w[best] += 1;
        left -= 1;
    }
    // With d_c >= 8 no weight floors to 0 (the least, 1, is G at R = B = 8 and G = 255, exactly 64 * 256 / 16384), so
    // this never runs today; it keeps the 1..=256 bound if the floor of 8 changes.
    for c in 0..3 {
        if w[c] == 0 {
            let mut top = 0;
            for k in 1..3 {
                if w[k] > w[top] {
                    top = k;
                }
            }
            w[top] -= 1;
            w[c] = 1;
        }
    }
    w
}

#[cfg(test)]
mod tests {
    use crate::bc1::frames::encode_on;
    use crate::{bc1_encode_block_channel_on, Bc1Search, BC1_FAST_LEVEL};

    /// A second copy of the formula, in 128-bit maths, the leftover units given by sorting the remainders.
    fn reference_weights(px: &[[u8; 4]; 16]) -> [i32; 3] {
        let d: [u128; 3] = std::array::from_fn(|c| {
            let lo = px.iter().map(|t| t[c]).min().unwrap();
            let hi = px.iter().map(|t| t[c]).max().unwrap();
            u128::from(hi - lo).max(8)
        });
        let raw = [4 * d[1] * d[2], d[0] * d[2], 4 * d[0] * d[1]];
        let s: u128 = raw.iter().sum();
        let mut w: [u128; 3] = std::array::from_fn(|c| 256 * raw[c] / s);
        let mut order = [0usize, 1, 2];
        order.sort_by_key(|&c| (std::cmp::Reverse(256 * raw[c] % s), c));
        for &c in order.iter().take((256 - w.iter().sum::<u128>()) as usize) {
            w[c] += 1;
        }
        w.map(|v| v as i32)
    }

    #[test]
    fn fast_uses_the_fast_level_with_channel_weights() {
        let mut r = crate::gen::Rng(0xFA57_C1C1_0000_0001);
        let blocks: Vec<[[u8; 4]; 16]> = (0..4096)
            .map(|_| {
                let width = [r.byte() >> r.below(8), r.byte() >> r.below(8), r.byte()];
                std::array::from_fn(|_| {
                    std::array::from_fn(|c| {
                        if c == 3 {
                            255
                        } else {
                            r.byte() % (width[c].saturating_add(1))
                        }
                    })
                })
            })
            .collect();
        for path in crate::path::tested_paths() {
            for px in &blocks {
                let w = reference_weights(px);
                assert_eq!(
                    bc1_encode_block_channel_on(path, px, Bc1Search::Fast),
                    encode_on::<BC1_FAST_LEVEL>(path, px, true, w),
                    "fast on path {}: texels {px:?}",
                    path.name()
                );
                assert_eq!(
                    bc1_encode_block_channel_on(path, px, Bc1Search::Default),
                    encode_on::<18>(path, px, true, w),
                    "default on path {}: texels {px:?}",
                    path.name()
                );
            }
        }
    }

    /// Note NF5: the BC3 channel entries keep the plain BC3 alpha half and encode the colour half four-colour only
    /// with the channel weights, at the level `search` stands for, on the radius and the Max alpha search alike.
    #[test]
    fn bc3_channel_entries_are_plain_alpha_and_four_colour_channel_colour() {
        use crate::{
            bc3_encode_block_channel_on, bc3_encode_block_max_channel_on, bc3_encode_block_max_on,
            bc3_encode_block_raw_cut_on,
        };
        let mut r = crate::gen::Rng(0xBC3C_C1C1_0000_0001);
        let blocks: Vec<[[u8; 4]; 16]> = (0..4096)
            .map(|_| {
                let width = [r.byte() >> r.below(8), r.byte() >> r.below(8), r.byte()];
                std::array::from_fn(|_| {
                    std::array::from_fn(|c| {
                        if c == 3 {
                            r.byte()
                        } else {
                            r.byte() % (width[c].saturating_add(1))
                        }
                    })
                })
            })
            .collect();
        let cut = std::num::NonZeroU8::new(128).unwrap();
        for path in crate::path::tested_paths() {
            for px in &blocks {
                let w = reference_weights(px);
                for search in [Bc1Search::Default, Bc1Search::Fast] {
                    let colour = match search {
                        Bc1Search::Default => encode_on::<18>(path, px, false, w),
                        Bc1Search::Fast => encode_on::<BC1_FAST_LEVEL>(path, px, false, w),
                    };
                    let what = format!("{search:?} on path {}: texels {px:?}", path.name());
                    let got = bc3_encode_block_channel_on(path, px, 5, cut, search);
                    let plain = bc3_encode_block_raw_cut_on(path, px, 5, 128, false, search);
                    assert_eq!(got[..8], plain[..8], "radius alpha, {what}");
                    assert_eq!(got[8..], colour, "radius colour, {what}");
                    let got = bc3_encode_block_max_channel_on(path, px, cut, search);
                    let plain = bc3_encode_block_max_on(path, px, cut, false, search);
                    assert_eq!(got[..8], plain[..8], "max alpha, {what}");
                    assert_eq!(got[8..], colour, "max colour, {what}");
                }
            }
        }
    }

    /// Note NF5, through the public entries: each `_with` result is the public alpha encoder's block for its own
    /// alpha search (radius or Max) followed by the four-colour channel-weighted colour block at the level
    /// `search` stands for. Blocks from the integration tests' `seeded_blocks` generator, same seed.
    #[test]
    fn bc3_channel_with_entries_match_independent_halves() {
        use crate::{
            bc3_encode_block_channel_with, bc3_encode_block_max_channel_with, bc4_encode_alpha,
            bc4_encode_alpha_max, Path,
        };
        let mut r = crate::gen::Rng(0xC1C1_5EED_0000_0001);
        let blocks: Vec<[[u8; 4]; 16]> = (0..4096)
            .map(|_| {
                let base: [u32; 3] = std::array::from_fn(|_| u32::from(r.byte()));
                let width: [u32; 3] = std::array::from_fn(|_| u32::from(r.byte() >> r.below(8)));
                std::array::from_fn(|_| {
                    let mut t = [0u8; 4];
                    for c in 0..3 {
                        t[c] = (base[c] + r.below(u64::from(width[c]) + 1) as u32).min(255) as u8;
                    }
                    t[3] = r.byte();
                    t
                })
            })
            .collect();
        let path = Path::best();
        for px in &blocks {
            let alpha: [u8; 16] = std::array::from_fn(|i| px[i][3]);
            let w = reference_weights(px);
            for search in [Bc1Search::Default, Bc1Search::Fast] {
                let colour = match search {
                    Bc1Search::Default => encode_on::<18>(path, px, false, w),
                    Bc1Search::Fast => encode_on::<BC1_FAST_LEVEL>(path, px, false, w),
                };
                for cut in [128u8, 201] {
                    let nz = std::num::NonZeroU8::new(cut).unwrap();
                    let what = format!("{search:?}, cut {cut}: texels {px:?}");
                    let mut want = [0u8; 16];
                    want[..8].copy_from_slice(&bc4_encode_alpha(&alpha, 5, cut));
                    want[8..].copy_from_slice(&colour);
                    assert_eq!(
                        bc3_encode_block_channel_with(px, 5, nz, search),
                        want,
                        "radius, {what}"
                    );
                    want[..8].copy_from_slice(&bc4_encode_alpha_max(&alpha, cut));
                    assert_eq!(
                        bc3_encode_block_max_channel_with(px, nz, search),
                        want,
                        "max, {what}"
                    );
                }
            }
        }
    }
}
