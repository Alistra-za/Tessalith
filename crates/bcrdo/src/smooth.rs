//! The prototype's smooth and ultrasmooth weights, with the same scalar f32 operation order.

use crate::{Format, Spec};

type Block = [[u8; 4]; 16];

fn std_dev(block: &Block, channel: usize) -> f32 {
    let (mut sum, mut squares) = (0u32, 0u32);
    for p in block {
        let v = u32::from(p[channel]);
        sum += v;
        squares += v * v;
    }
    ((16 * squares - sum * sum) as f32).sqrt() / 16.0
}

fn max_std_dev(block: &Block, channels: usize) -> f32 {
    (0..channels).map(|c| std_dev(block, c)).fold(0.0, f32::max)
}

fn block_scale(std_dev: f32, limit: f32) -> f32 {
    let y = (std_dev / 18.0).clamp(0.0, 1.0);
    limit + (1.0 - limit) * (y * y)
}

pub(crate) fn scales(px: &[Block], cols: usize, rows: usize, spec: &Spec) -> Vec<[f32; 2]> {
    let us = ultrasmooth(px, cols, rows);
    let lambda = spec.lambda;
    let (channels, ramp) = if spec.format == Format::Bc7 {
        (4, 4.0)
    } else {
        (3, 8.0)
    };
    let colour_limit = 15.0 + (50.0 - 15.0) * (lambda / ramp).min(1.0);
    let alpha_limit = 10.0 + (30.0 - 10.0) * (lambda / 4.0).min(1.0);
    px.iter()
        .zip(us)
        .map(|(p, ultrasmooth)| {
            let colour = if ultrasmooth {
                colour_limit.max(120.0 * lambda.min(3.0))
            } else {
                block_scale(max_std_dev(p, channels), colour_limit)
            };
            if spec.format == Format::Bc3 {
                [block_scale(std_dev(p, 3), alpha_limit), colour]
            } else {
                [colour, 0.0]
            }
        })
        .collect()
}

/// Port of erttool's compute_block_mse_scales. A false cell is part of a smooth luma region.
fn ultrasmooth(px: &[Block], cols: usize, rows: usize) -> Vec<bool> {
    let mut rough: Vec<bool> = px
        .iter()
        .map(|p| {
            let y = (max_std_dev(p, 3) / 2.9).clamp(0.0, 1.0);
            let y = y * y;
            let luma: u32 = p
                .iter()
                .map(|&[r, g, b, _]| {
                    (13_938 * u32::from(r) + 46_869 * u32::from(g) + 4729 * u32::from(b) + 32_768)
                        >> 16
                })
                .sum();
            let average = luma as f32 / 16.0;
            !(13.0..222.0).contains(&average) || (y * 255.0 + 0.5) as u32 >= 255
        })
        .collect();

    let mut next = vec![false; px.len()];
    // Dilate once, then fill cells with five rough neighbours. The 3 x 3 stencil clamps
    // at the edges and counts the centre, just as in the prototype.
    for threshold in std::iter::once(1).chain(std::iter::repeat_n(5, 32)) {
        let mut changed = false;
        for (i, cell) in next.iter_mut().enumerate() {
            let (x, y) = (i % cols, i / cols);
            *cell = rough[i]
                || [y.saturating_sub(1), y, (y + 1).min(rows - 1)]
                    .into_iter()
                    .flat_map(|y| {
                        [x.saturating_sub(1), x, (x + 1).min(cols - 1)].map(|x| y * cols + x)
                    })
                    .filter(|&j| rough[j])
                    .take(threshold)
                    .count()
                    == threshold;
            changed |= *cell != rough[i];
        }
        std::mem::swap(&mut rough, &mut next);
        if !changed {
            break;
        }
    }

    // Four-connected regions of fewer than 64 blocks do not qualify.
    next.copy_from_slice(&rough);
    let mut stack = Vec::with_capacity(px.len());
    let mut region = Vec::with_capacity(64);
    for start in 0..rough.len() {
        if rough[start] {
            continue;
        }
        rough[start] = true;
        stack.push(start);
        region.clear();
        while let Some(i) = stack.pop() {
            if region.len() < 64 {
                region.push(i);
            }
            let (x, y) = (i % cols, i / cols);
            let mut push = |j: usize| {
                if !rough[j] {
                    rough[j] = true;
                    stack.push(j);
                }
            };
            if x > 0 {
                push(i - 1);
            }
            if x + 1 < cols {
                push(i + 1);
            }
            if y > 0 {
                push(i - cols);
            }
            if y + 1 < rows {
                push(i + cols);
            }
        }
        if region.len() < 64 {
            for &i in &region {
                next[i] = true;
            }
        }
    }
    for cell in &mut next {
        *cell = !*cell;
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gen::{Lcg, SEED};
    use sha2::{Digest, Sha256};

    fn image(i: usize, r: &mut impl FnMut() -> u32) -> (usize, usize, Vec<[[u8; 4]; 16]>) {
        let (cols, rows) = match i % 10 {
            0 => (1, 1),
            1 => (64, 64),
            2 => (7, 9),  // 63 blocks
            3 => (8, 8),  // 64 blocks
            4 => (5, 13), // 65 blocks
            _ => (1 + r() as usize % 64, 1 + r() as usize % 64),
        };
        let px = (0..cols * rows)
            .map(|b| {
                let base = match i % 10 {
                    5 if b % cols < cols / 2 => 10,
                    6 if b / cols < rows / 2 => 225,
                    _ => 96 + (b % 4) as u8,
                };
                let noisy = i % 10 >= 5 && b % cols > cols / 2 && (b / cols + i).is_multiple_of(7);
                std::array::from_fn(|_| {
                    let n = r();
                    [
                        if noisy { n as u8 } else { base + (n % 3) as u8 },
                        base + ((n >> 8) % 7) as u8,
                        base + ((n >> 16) % 3) as u8,
                        if i.is_multiple_of(3) {
                            n as u8
                        } else {
                            120 + ((n >> 24) % 7) as u8
                        },
                    ]
                })
            })
            .collect();
        (cols, rows, px)
    }

    #[test]
    fn scales_equal_the_prototypes() {
        let mut hashes: [Sha256; 3] = std::array::from_fn(|_| Sha256::new());
        let mut random = Lcg(SEED);
        for i in 0..300 {
            let (cols, rows, px) = image(i, &mut || random.next());
            let lambda = [0.05, 0.25, 2.0, 4.0, 6.0, 8.0, 9.0][i % 7];
            for (format, hash) in [Format::Bc1, Format::Bc3, Format::Bc7]
                .into_iter()
                .zip(&mut hashes)
            {
                let spec = Spec {
                    format,
                    lambda,
                    opaque_alpha_min: None,
                    cut: None,
                    exact_mask: 0,
                    exact_alpha: false,
                };
                for pair in scales(&px, cols, rows, &spec) {
                    for weight in pair {
                        hash.update(weight.to_le_bytes());
                    }
                }
            }
        }
        // Raster-order little-endian weights recorded from proto1c's smooth.rs and level.rs.
        assert_eq!(
            hashes.map(|h| hex::encode(h.finalize())),
            [
                "7ea82b9009b5ac4f5ca2ba5be7745d8cef69677caaccaa1addd06e5b980d5a14",
                "b05f751741111c060d2e7eed843a6205007e7826c9e2ed93f0c6920497c88e71",
                "4bb82e1996bced2480cf72378c241fd00bf5b67ff1d74b240ba647f9d2513bcb",
            ]
        );
    }
}
