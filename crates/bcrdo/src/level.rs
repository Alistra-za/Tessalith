//! Gather and score one level on Pack's stream grid.

use crate::{core, guard, smooth, Cancelled, Format, Spec};
use rayon::prelude::*;

pub(crate) const GRID: usize = 65_536;

/// The level's location in the full export, including its header and any levels the caller skips.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub offset: usize,
    /// Whether Pack stores the full entry in independent 64 KiB blocks.
    pub independent: bool,
}

/// Result of a completed level search.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Number of changed BC symbols. BC3's alpha and colour halves count separately.
    pub modified: u32,
}

/// Apply RDO to the encoded blocks of one level using its row-major encoder input.
///
/// The caller supplies both the filtered pixels and the encode of those pixels for BC1 Strong.
/// A mip with either dimension below 4 skips the search and keeps that filtered BC1 encode.
/// Stream units stay inside the level and follow the full export's layout, regardless of thread
/// count. On cancellation the bytes may be partially changed and the caller must discard them.
pub fn apply_level(
    level: &mut [u8],
    px: &[[u8; 4]],
    w: u32,
    h: u32,
    place: Place,
    spec: &Spec,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Stats, Cancelled> {
    if cancelled() {
        return Err(Cancelled);
    }
    if w < 4 || h < 4 || spec.lambda <= 0.0 {
        return Ok(Stats::default());
    }
    let (w, h) = (w as usize, h as usize);
    let (cols, rows) = (w.div_ceil(4), h.div_ceil(4));
    let bb = spec.format.block_bytes();
    assert_eq!(px.len(), w * h);
    assert_eq!(level.len(), cols * rows * bb);

    let pixels = gather(px, w, h, cols, rows);
    let scales = smooth::scales(&pixels, cols, rows, spec);
    let baselines = guard::Baselines::new(level, &pixels, spec);
    let run = |start: usize, bytes: &mut [u8]| {
        if cancelled() {
            return Err(Cancelled);
        }
        let range = start..start + bytes.len() / bb;
        let guard_range = if spec.format == Format::Bc1 {
            0..0
        } else {
            range.clone()
        };
        let mut unit = core::Unit {
            blocks: bytes,
            px: &pixels[range.clone()],
            scale: &scales[range],
            opaque: &baselines.opaque[guard_range.clone()],
            cut_base: &baselines.cut[guard_range.clone()],
            chan_base: &baselines.channels[guard_range],
            row_blocks: cols,
        };
        core::run_unit(&mut unit, spec, cancelled).map(|stats| stats.modified)
    };

    let modified = if place.independent {
        // A block belongs to the grid cell holding its first byte, even if it straddles a grid
        // line under a DX10 header. Every subsequent full unit has GRID / bb blocks.
        let first = (GRID - place.offset % GRID).div_ceil(bb);
        if first * bb >= level.len() {
            run(0, level)?
        } else {
            let (head, tail) = level.split_at_mut(first * bb);
            let (head, tail) = rayon::join(
                || run(0, head),
                || {
                    tail.par_chunks_mut(GRID)
                        .enumerate()
                        .map(|(i, bytes)| run(first + i * (GRID / bb), bytes))
                        .try_reduce(|| 0, |left, right| Ok(left + right))
                },
            );
            head? + tail?
        }
    } else {
        run(0, level)?
    };
    Ok(Stats {
        modified: u32::try_from(modified).expect("level has more than u32::MAX changed BC symbols"),
    })
}

fn gather(px: &[[u8; 4]], w: usize, h: usize, cols: usize, rows: usize) -> Vec<[[u8; 4]; 16]> {
    (0..cols * rows)
        .map(|i| {
            let (x, y) = (i % cols * 4, i / cols * 4);
            std::array::from_fn(|t| px[(y + t / 4).min(h - 1) * w + (x + t % 4).min(w - 1)])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::gather;

    #[test]
    fn gather_replicates_both_edges() {
        let px: Vec<_> = (0..35).map(|i| [i / 7, i % 7, i, 255]).collect();
        let blocks = gather(&px, 7, 5, 2, 2);
        // Hand values from clamping the padded coordinates to the last row and column.
        assert_eq!(blocks[1][15], [3, 6, 27, 255]);
        assert_eq!(blocks[2][15], [4, 3, 31, 255]);
        assert_eq!(
            blocks[3],
            [
                [4, 4, 32, 255],
                [4, 5, 33, 255],
                [4, 6, 34, 255],
                [4, 6, 34, 255],
            ]
            .repeat(4)
            .as_slice(),
        );
    }
}
