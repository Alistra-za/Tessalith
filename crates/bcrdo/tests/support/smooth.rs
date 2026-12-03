//! The smooth-block weighting, as ERT and erttool compute it (kept from ERT, Design "Keep ERT's quality
//! protections"):
//! - per level, the ultrasmooth map: a port of erttool's `compute_block_mse_scales` (itself copied from bc7enc_rdo
//!   `rdo_bc_encoder.cpp`), with `utils::color_quad_u8::get_luma`, `compute_block_max_std_dev` and `tracked_stat`;
//! - per block, ERT's std-dev weight `lerp(smooth_max, 1, clamp(std / 18, 0, 1)^2)`, replaced by the ultrasmooth
//!   scale `max(smooth_max, 120 * min(lambda, 3))` where the map marks the block (BC7, BC1 and BC3 colour only).
//!
//! Scalar f32 in the C++ operation order, with no FMA.

/// `tracked_stat::get_std_dev` over `n` values: `sqrtf((float)(n * total2 - total * total)) / n`.
#[inline]
pub fn std_dev(vals: impl Iterator<Item = u32>) -> f32 {
    let (mut n, mut t, mut t2) = (0u32, 0u64, 0u64);
    for v in vals {
        n += 1;
        t += v as u64;
        t2 += (v * v) as u64;
    }
    if n == 0 {
        return 0.0;
    }
    ((n as u64 * t2 - t * t) as f32).sqrt() / n as f32
}

/// `compute_block_max_std_dev` over the first `comps` channels of a block's 16 texels.
#[inline]
pub fn block_max_std_dev(px: &[[u8; 4]; 16], comps: usize) -> f32 {
    let mut m = 0.0f32;
    for c in 0..comps {
        m = m.max(std_dev(px.iter().map(|p| p[c] as u32)));
    }
    m
}

/// ERT's per-block weight for one symbol: `lerp(smooth_max, 1, yl)` with `yl = clamp(std / 18, 0, 1)^2`, unless the
/// ultrasmooth scale (already scaled, > 0) applies.
#[inline]
pub fn block_scale(max_std_dev: f32, smooth_max: f32, ultrasmooth: f32) -> f32 {
    let mut yl = (max_std_dev / 18.0f32).clamp(0.0, 1.0);
    yl *= yl;
    let s = smooth_max + (1.0f32 - smooth_max) * yl;
    if ultrasmooth > 0.0 {
        ultrasmooth
    } else {
        s
    }
}

/// erttool's `compute_block_mse_scales` on a padded level (`pw` x `ph`, whole blocks): 120 for an ultrasmooth block,
/// -1 otherwise, in block raster order.
pub fn ultrasmooth_map(img: &[[u8; 4]], pw: usize, ph: usize) -> Vec<f32> {
    let (bx_n, by_n) = (pw / 4, ph / 4);
    let mut vis = vec![0u8; bx_n * by_n];
    for by in 0..by_n {
        for bx in 0..bx_n {
            let mut luma = [0u32; 16];
            let mut blk = [[0u8; 4]; 16];
            for y in 0..4 {
                for x in 0..4 {
                    let p = img[(by * 4 + y) * pw + bx * 4 + x];
                    blk[y * 4 + x] = p;
                    luma[y * 4 + x] = (13938u32 * p[0] as u32
                        + 46869u32 * p[1] as u32
                        + 4729u32 * p[2] as u32
                        + 32768u32)
                        >> 16;
                }
            }
            let max_std_dev = block_max_std_dev(&blk, 3);
            let mut yl = (max_std_dev / 2.9f32).clamp(0.0, 1.0);
            yl *= yl;
            let y_avg = luma.iter().map(|&v| v as u64).sum::<u64>() as f32 / 16.0;
            if y_avg < 13.0f32 || y_avg >= 222.0f32 {
                yl = 1.0;
            }
            let k = ((yl * 255.0f32 + 0.5f32) as i32).min(255);
            vis[by * bx_n + bx] = k as u8;
        }
    }
    let get = |v: &[u8], x: isize, y: isize| -> u8 {
        let cx = x.clamp(0, bx_n as isize - 1) as usize;
        let cy = y.clamp(0, by_n as isize - 1) as usize;
        v[cy * bx_n + cx]
    };
    // One pass: a block becomes 255 if any of its 3x3 (clamped) neighbours is 255, else 0.
    {
        let mut next = vis.clone();
        for y in 0..by_n as isize {
            for x in 0..bx_n as isize {
                let mut m = 0u8;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        if get(&vis, x + dx, y + dy) == 255 {
                            m = 255;
                        }
                    }
                }
                next[y as usize * bx_n + x as usize] = m;
            }
        }
        vis = next;
    }
    // 32 passes: a block below 255 with at least 5 of its 3x3 (clamped) neighbours at 255 becomes 255.
    for _ in 0..32 {
        let mut next = vis.clone();
        for y in 0..by_n as isize {
            for x in 0..bx_n as isize {
                if get(&vis, x, y) < 255 {
                    let mut m = 0;
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            if get(&vis, x + dx, y + dy) == 255 {
                                m += 1;
                            }
                        }
                    }
                    if m >= 5 {
                        next[y as usize * bx_n + x as usize] = 255;
                    }
                }
            }
        }
        vis = next;
    }
    // Regions of 0 (4-connected, as the seed fill) smaller than 64 blocks are not ultrasmooth.
    let mut orig = vis.clone();
    let mut stack = Vec::new();
    let mut region = Vec::new();
    for start in 0..vis.len() {
        if vis[start] != 0 {
            continue;
        }
        region.clear();
        stack.push(start);
        vis[start] = 255;
        while let Some(i) = stack.pop() {
            region.push(i);
            let (x, y) = (i % bx_n, i / bx_n);
            let mut push = |j: usize| {
                if vis[j] == 0 {
                    vis[j] = 255;
                    stack.push(j);
                }
            };
            if x > 0 {
                push(i - 1);
            }
            if x + 1 < bx_n {
                push(i + 1);
            }
            if y > 0 {
                push(i - bx_n);
            }
            if y + 1 < by_n {
                push(i + bx_n);
            }
        }
        if region.len() < 64 {
            for &i in &region {
                orig[i] = 255;
            }
        }
    }
    orig.iter()
        .map(|&v| if v == 0 { 120.0 } else { -1.0 })
        .collect()
}
