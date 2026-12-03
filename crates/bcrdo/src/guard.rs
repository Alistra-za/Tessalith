//! Guard inputs from the original level, before any stream unit mutates its blocks.

use crate::{decode, Format, Spec};

#[derive(Default)]
pub(crate) struct Baselines {
    pub opaque: Vec<bool>,
    pub cut: Vec<u8>,
    pub channels: Vec<[u16; 4]>,
}

impl Baselines {
    pub(crate) fn new(level: &[u8], pixels: &[[[u8; 4]; 16]], spec: &Spec) -> Self {
        if spec.format == Format::Bc1 {
            return Self::default();
        }
        let mut result = Self {
            opaque: pixels
                .iter()
                .map(|p| p.iter().all(|t| t[3] == 255))
                .collect(),
            cut: vec![0; pixels.len()],
            channels: vec![[0; 4]; pixels.len()],
        };
        let bb = spec.format.block_bytes();
        match spec.format {
            Format::Bc7 if spec.cut.is_some() || spec.exact_mask != 0 => {
                for (i, (block, px)) in level.chunks_exact(bb).zip(pixels).enumerate() {
                    let mut decoded = [[0; 4]; 16];
                    if !decode::bc7(block, &mut decoded) {
                        continue;
                    }
                    if let Some(cut) = spec.cut {
                        result.cut[i] = wrong_side_count(
                            px.iter().map(|p| p[3]),
                            decoded.iter().map(|p| p[3]),
                            cut,
                        );
                    }
                    for c in 0..4 {
                        if spec.exact_mask & (1 << c) != 0 {
                            for (t, (p, d)) in px.iter().zip(&decoded).enumerate() {
                                if matches!(p[c], 0 | 255) && d[c] == p[c] {
                                    result.channels[i][c] |= 1 << t;
                                }
                            }
                        }
                    }
                }
            }
            Format::Bc3 => {
                if let Some(cut) = spec.cut.filter(|_| !spec.exact_alpha) {
                    for (i, (block, px)) in level.chunks_exact(bb).zip(pixels).enumerate() {
                        let palette = decode::bc3_alpha_palette(block[0], block[1]);
                        result.cut[i] = wrong_side_count(
                            px.iter().map(|p| p[3]),
                            (0..16).map(|t| palette[decode::bc4_sel(block, t)]),
                            cut,
                        );
                    }
                }
            }
            _ => {}
        }
        result
    }
}

fn wrong_side_count(
    px: impl Iterator<Item = u8>,
    decoded: impl Iterator<Item = u8>,
    cut: u8,
) -> u8 {
    px.zip(decoded)
        .filter(|&(p, d)| (p >= cut) != (d >= cut))
        .count() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bc1_guard_baselines_have_no_capacity() {
        let pixels = [[[0, 0, 0, 255]; 16]; 2];
        let spec = Spec {
            format: Format::Bc1,
            lambda: 1.0,
            opaque_alpha_min: Some(255),
            cut: Some(128),
            exact_mask: 0xf,
            exact_alpha: true,
        };
        let baselines = Baselines::new(&[0; 16], &pixels, &spec);
        assert_eq!(
            (
                baselines.opaque.capacity(),
                baselines.cut.capacity(),
                baselines.channels.capacity(),
            ),
            (0, 0, 0)
        );
    }
}
