use image::{Rgba, RgbaImage};

pub fn bc1_noise(w: u32, h: u32, mut seed: u32, scale: u32) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, y| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = (seed >> 28) as u8;
        let shade = if (x / scale + y / scale) % 4 < 2 {
            65
        } else {
            164
        };
        let tile = y / 4 * w.div_ceil(4) + x / 4;
        Rgba([
            shade + noise,
            shade + 11 + (tile * 17 % 9) as u8,
            shade + 17 - noise,
            255,
        ])
    })
}
