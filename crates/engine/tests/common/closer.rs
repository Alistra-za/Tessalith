use image::{DynamicImage, ImageBuffer, Rgb};

pub fn trial_image(detail: bool) -> DynamicImage {
    DynamicImage::ImageRgb16(ImageBuffer::from_fn(64, 64, |x, y| {
        let v = x + 3 * y;
        Rgb(if detail {
            [
                3000 + ((x * 13 + y * 9) % 7) * 9000,
                8000 + ((x + 2 * y) % 4) * 16000,
                19000 + ((x * 9 + y * 7) % 5) * 10000,
            ]
        } else {
            [32000 + v, 39000 + 2 * v, 44000 - v]
        }
        .map(|c| c as u16))
    }))
}
