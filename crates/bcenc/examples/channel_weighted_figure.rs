//! The picture of docs/research/bc1-packed-channels.md, "Channel weighted BC1": a generated 128 x 128 `_rmaos`-like
//! map with independent channels, encoded by today's BC1 and by the channel-weighted entry (both level 18), decoded
//! with the NVIDIA model and drawn as a sheet. Rows are R, G, B; columns are the source, today's BC1 and Channel
//! weighted; every row is stretched by the source's lowest and highest value, the same in all three columns, and
//! zoomed 4x with nearest neighbour. Prints, per channel, how many 4 x 4 blocks vary by 8 or more and how many of
//! those decode flat.
//! Run: `cargo run --offline --release -p bcenc --example channel_weighted_figure -- out.png`.
use bcenc::{bc1_encode_block_channel_with, bc1_encode_block_with, Bc1Search};
use encoders_sys::{bc1_decode_block, Bc1Model};

const SEED: u64 = 0x5EED_2026;
const N: usize = 128;
const ZOOM: usize = 4;
/// The AO cavities: centre x, centre y, radius (the depth falls to 0 at twice the radius) and depth.
const CAVITIES: [(f32, f32, f32, f32); 6] = [
    (30.0, 40.0, 10.0, 120.0),
    (88.0, 28.0, 8.0, 110.0),
    (70.0, 96.0, 14.0, 130.0),
    (20.0, 104.0, 7.0, 100.0),
    (100.0, 110.0, 9.0, 120.0),
    (50.0, 8.0, 7.0, 100.0),
];

type Image = Vec<[u8; 4]>;

/// A hash of a lattice point, in 0..1.
fn unit(x: i64, y: i64, salt: u64) -> f32 {
    let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ SEED.wrapping_add(salt.wrapping_mul(0x1656_67B1_9E37_79F9));
    h ^= h >> 29;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 32;
    (h >> 40) as f32 / (1u64 << 24) as f32
}

/// Smooth value noise in 0..1 with lattice cells of `cell` pixels.
fn smooth(x: usize, y: usize, cell: usize, salt: u64) -> f32 {
    let (gx, gy) = ((x / cell) as i64, (y / cell) as i64);
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    let fx = ease((x % cell) as f32 / cell as f32);
    let fy = ease((y % cell) as f32 / cell as f32);
    let a = unit(gx, gy, salt) * (1.0 - fx) + unit(gx + 1, gy, salt) * fx;
    let b = unit(gx, gy + 1, salt) * (1.0 - fx) + unit(gx + 1, gy + 1, salt) * fx;
    a * (1.0 - fy) + b * fy
}

/// R: 140 plus smooth noise (16-pixel cells, +-15) and grain (+-8). G: 255 where smooth noise (12-pixel cells) is above
/// 0.5 or the pixel is inside a rectangle, a disc or a diagonal band, else 0. B: 235 falling to 185 down the image,
/// minus the cavities, plus grain (+-5). A: 255.
fn make() -> Image {
    let mut img = vec![[0u8; 4]; N * N];
    for y in 0..N {
        for x in 0..N {
            let grain = unit(x as i64, y as i64, 1) * 16.0 - 8.0;
            let r = 140.0 + (smooth(x, y, 16, 2) - 0.5) * 30.0 + grain;
            let in_rect = (14..58).contains(&x) && (60..92).contains(&y);
            let (dx, dy) = (x as f32 - 92.0, y as f32 - 70.0);
            let in_disc = dx * dx + dy * dy < 22.0 * 22.0;
            let in_band = ((x + y) as i32 - 120).abs() < 5 && y < 56;
            let g = if in_rect || in_disc || in_band || smooth(x, y, 12, 4) > 0.5 {
                255.0
            } else {
                0.0
            };
            let mut b = 235.0 - 50.0 * y as f32 / N as f32;
            for &(cx, cy, radius, depth) in &CAVITIES {
                let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
                if d < radius * 2.0 {
                    let t = 1.0 - d / (radius * 2.0);
                    b -= depth * t * t;
                }
            }
            b += unit(x as i64, y as i64, 3) * 10.0 - 5.0;
            img[y * N + x] = [
                r.clamp(0.0, 255.0) as u8,
                g as u8,
                b.clamp(0.0, 255.0) as u8,
                255,
            ];
        }
    }
    img
}

/// Index of texel `i` (0..16) of block (`bx`, `by`).
fn at(bx: usize, by: usize, i: usize) -> usize {
    (by * 4 + i / 4) * N + bx * 4 + i % 4
}

/// The image through BC1 and back: today's encode, or the channel-weighted one.
fn round_trip(img: &Image, channel: bool) -> Image {
    let mut out = vec![[0u8; 4]; N * N];
    for by in 0..N / 4 {
        for bx in 0..N / 4 {
            let px: [[u8; 4]; 16] = std::array::from_fn(|i| img[at(bx, by, i)]);
            let block = if channel {
                bc1_encode_block_channel_with(&px, Bc1Search::Default)
            } else {
                bc1_encode_block_with(&px, true, false, Bc1Search::Default)
            };
            for (i, t) in bc1_decode_block(&block, Bc1Model::Nvidia)
                .iter()
                .enumerate()
            {
                out[at(bx, by, i)] = *t;
            }
        }
    }
    out
}

/// (blocks where channel `c` of `src` varies by 8 or more, of those the ones where `dec` is flat).
fn flat_blocks(src: &Image, dec: &Image, c: usize) -> (usize, usize) {
    let (mut varying, mut flat) = (0, 0);
    for by in 0..N / 4 {
        for bx in 0..N / 4 {
            let range = |im: &Image| {
                let v = (0..16).map(|i| im[at(bx, by, i)][c]);
                v.clone().max().unwrap() - v.min().unwrap()
            };
            if range(src) >= 8 {
                varying += 1;
                flat += usize::from(range(dec) == 0);
            }
        }
    }
    (varying, flat)
}

fn main() {
    let out = std::env::args()
        .nth(1)
        .expect("usage: channel_weighted_figure <out.png>");
    let src = make();
    let today = round_trip(&src, false);
    let weighted = round_trip(&src, true);
    for (c, name) in ["R", "G", "B"].into_iter().enumerate() {
        let (varying, flat_today) = flat_blocks(&src, &today, c);
        let (_, flat_weighted) = flat_blocks(&src, &weighted, c);
        println!("{name}: {varying} blocks vary by 8 or more; flat today {flat_today}, channel weighted {flat_weighted}");
    }
    let side = (3 * N * ZOOM) as u32;
    let mut sheet = image::GrayImage::new(side, side);
    for c in 0..3 {
        let lo = f32::from(src.iter().map(|p| p[c]).min().unwrap());
        let hi = f32::from(src.iter().map(|p| p[c]).max().unwrap());
        for (col, im) in [&src, &today, &weighted].into_iter().enumerate() {
            for y in 0..N * ZOOM {
                for x in 0..N * ZOOM {
                    let v = f32::from(im[(y / ZOOM) * N + x / ZOOM][c]);
                    let grey = ((v - lo) / (hi - lo) * 255.0).round().clamp(0.0, 255.0) as u8;
                    let (px, py) = (col * N * ZOOM + x, c * N * ZOOM + y);
                    sheet.put_pixel(px as u32, py as u32, image::Luma([grey]));
                }
            }
        }
    }
    sheet.save(&out).expect("write the png");
}
