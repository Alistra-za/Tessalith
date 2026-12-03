use crate::Cancelled;

const DIAMETER: usize = 5;
const RADIUS: isize = 2;

// IEEE 754 bits from exp(-distance_squared / 4.5) and exp(-difference_squared / 32).
#[rustfmt::skip]
const SPATIAL_BITS: [[u64; DIAMETER]; DIAMETER] = [
    [0x3fc5a23a7320f89b, 0x3fd5117f772d475f, 0x3fda4fa9ecad91c2, 0x3fd5117f772d475f, 0x3fc5a23a7320f89b],
    [0x3fd5117f772d475f, 0x3fe4848cbbe4955b, 0x3fe99fa40bc6c5f7, 0x3fe4848cbbe4955b, 0x3fd5117f772d475f],
    [0x3fda4fa9ecad91c2, 0x3fe99fa40bc6c5f7, 0x3ff0000000000000, 0x3fe99fa40bc6c5f7, 0x3fda4fa9ecad91c2],
    [0x3fd5117f772d475f, 0x3fe4848cbbe4955b, 0x3fe99fa40bc6c5f7, 0x3fe4848cbbe4955b, 0x3fd5117f772d475f],
    [0x3fc5a23a7320f89b, 0x3fd5117f772d475f, 0x3fda4fa9ecad91c2, 0x3fd5117f772d475f, 0x3fc5a23a7320f89b],
];

#[rustfmt::skip]
const RANGE_BITS: [u64; 256] = [
    0x3ff0000000000000, 0x3fef03f56a88b5d8, 0x3fec3d6a24ed8222, 0x3fe827a561889716,
    0x3fe368b2fc6f960a, 0x3fdd4d244cf4ea9e, 0x3fd4c71b2477ab20, 0x3fcbae93b5663055,
    0x3fc152aaa3bf81cc, 0x3fb45e031007d65f, 0x3fa67ee6d9ff847c, 0x3f97575b95bca50f,
    0x3f86c0504695c417, 0x3f74d5215032c158, 0x3f61eb805a03296c, 0x3f4cf6128ab46776,
    0x3f35fc21041027ad, 0x3f1f5b15b1510d8f, 0x3f05017922d4b0f7, 0x3eea70635783271b,
    0x3ecf42ed3f68e690, 0x3eb15caa3cf88f3e, 0x3e921dd72e8b8a27, 0x3e71c234f2b423b9,
    0x3e505a628c699fa1, 0x3e2c4af434799080, 0x3e06fdfb3b3a9e2f, 0x3de18d6fd2fef641,
    0x3db92d07d6f15a44, 0x3d90f614c2e2b866, 0x3d657822cd9621de, 0x3d39876be2827d8b,
    0x3d0c8464f7616468, 0x3cddecd3a96697d9, 0x3cad7ffe1f368722, 0x3c7b51a71fd7a037,
    0x3c47c432199df55a, 0x3c136c51590794b2, 0x3bddd2dc8e6e9c57, 0x3ba5826ddcef67e5,
    0x3b6d257d547e083f, 0x3b328d0f3f14996a, 0x3af62f0ec9b04622, 0x3ab8ebb81155982e,
    0x3a7a4c9bf9a78412, 0x3a3a128c4f3ef05e, 0x39f84815a7ba04e7, 0x39b53e5e1b8a8fda,
    0x397175af0cf60ec5, 0x392af5f27905a0e0, 0x38e38e068885a148, 0x389aa5d53ae68154,
    0x38510e85bfca7eb3, 0x3804832e1667fd2f, 0x37b72c756341082c, 0x376898104cee6203,
    0x3718851d84118908, 0x36c6f70eacccf30b, 0x367434a2b2459d0c, 0x3620b35c144ddc0e,
    0x35c9ef43eeb7c3f7, 0x3572eac58e093f16, 0x3519ecbc77060aa5, 0x34c0b01a5d1eabef,
    0x34642eb9f39afb0b, 0x3406ee1aa8e624e0, 0x33a8792b18640307, 0x334889afd16935e1,
    0x32e71ca83d4b8e80, 0x32847332be988656, 0x3220ff9322ee2504, 0x31ba8be3e7d6ad83,
    0x31537916a222f236, 0x30ead6765c0e65a7, 0x30815f99712454c5, 0x3015216f7f2e7d12,
    0x2fa824a8e2512510, 0x2f39e9fb7a574404, 0x2eca21243a1426f4, 0x2e58c01d71129744,
    0x2de6061812054cfa, 0x2d726902089d6ea4, 0x2cfcea06b72fd521, 0x2c8554772ac63fa2,
    0x2c0d903f442e9815, 0x2b933f0e7693b5ad, 0x2b178a844b6fb698, 0x2a9b0cb695b87f79,
    0x2a1d32b363b58467, 0x299d9b8854daafdf, 0x291c342c6591ffd0, 0x28993d24e7e1048d,
    0x28153799c1650ca8, 0x2790c1764287b2bf, 0x2708dc806b1fa1de, 0x2681539a25943ba8,
    0x25f6b0028fe3a3b8, 0x256be848c1f02383, 0x24e01fc80984719d, 0x245180dbd1ba1dcb,
    0x23c1d96f12e8ee34, 0x233119707d97f7b1, 0x229ec6e142104fd8, 0x220a04f03b2acfb8,
    0x2174aa16b0ce0f41, 0x20ded5a2b292834b, 0x20459c7428628e59, 0x1fac7542c32303ef,
    0x1f119a14c98634c6, 0x1e74747b15189c5e, 0x1dd65495937b7f64, 0x1d36e699bb5c6273,
    0x1c961013a44a98a8, 0x1bf3f7b98f6d05eb, 0x1b50fa03217dec14, 0x1aab1e431d5b56a9,
    0x1a0458ccc7924dab, 0x195caec97a40b435, 0x18b2fdf40e38704b, 0x1807a07e6301a9e9,
    0x175b9cb63629a932, 0x16ae5080f0701f67, 0x15ff43cc6154dd62, 0x154e4a979a9a82f6,
    0x149b91f2657da318, 0x13e792aea03d0a8c, 0x1332ef27f85679fe, 0x127c92dcfbd0cb52,
    0x11c44109edb20931, 0x110af95452a3dcc2, 0x1050df993be89463, 0x0f93d4c98cc800e8,
    0x0ed5e5334cbebec8, 0x0e16b5a9eed07e12, 0x0d56208c57e5c9f0, 0x0c9440dcc7de5152,
    0x0bd16a439bf9113a, 0x0b0c22761b25ba1a, 0x0a455968bef94388, 0x097e700983ab2205,
    0x08b46205c3efdf2e, 0x07e9a53150824d01, 0x071e4fb63a07577c, 0x0650d3f25478b513,
    0x05818d77b8a44ad7, 0x04b133022d6dc09e, 0x03dfa9f3ab847d71, 0x030b6178093c0e35,
    0x02363e11eaf9b07d, 0x0160f945eee80fbe, 0x00885624669b9c29, 0x0000418ed6bbc55f,
    0x000000014bcd6996, 0x0000000000062993, 0x000000000000001c, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000,
];

/// Filter bit patterns in pin order: spatial rows first, then range weights by code-value difference.
pub fn bc1_strong_weight_bits() -> impl Iterator<Item = u64> {
    SPATIAL_BITS.iter().flatten().chain(&RANGE_BITS).copied()
}

/// Port of `prefilter.py::bilateral_rgba` and `bilateral_channel` for BC1 Strong.
/// Filters one row-major RGBA mip with spatial sigma 1.5 and range sigma 4 in code values.
pub fn prefilter_bc1_strong(px: &[[u8; 4]], width: u32, height: u32) -> Vec<[u8; 4]> {
    prefilter_bc1_strong_cancellable(px, width, height, || false)
        .expect("the filter has no cancellation callback")
}

/// Filter one mip, checking for cancellation before processing each row.
pub fn prefilter_bc1_strong_cancellable(
    px: &[[u8; 4]],
    width: u32,
    height: u32,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<[u8; 4]>, Cancelled> {
    let (width, height) = (width as usize, height as usize);
    assert_eq!(width.checked_mul(height), Some(px.len()));
    let mut out = px.to_vec();
    if out.is_empty() {
        return Ok(out);
    }
    for (y, row) in out.chunks_exact_mut(width).enumerate() {
        if cancelled() {
            return Err(Cancelled);
        }
        let y_rows = neighbours(y, height).map(|j| &px[j * width..][..width]);
        for (x, pixel) in row.iter_mut().enumerate() {
            let x_cols = neighbours(x, width);
            let centre = px[y * width + x];
            let (mut num, mut den) = ([0.0; 3], [0.0; 3]);
            // Same order as the prototype: dy outside dx, with one sum and range weight per RGB channel.
            for (src_row, spatial) in y_rows.iter().zip(&SPATIAL_BITS) {
                for (&j, &ws) in x_cols.iter().zip(spatial) {
                    let ws = f64::from_bits(ws);
                    let q = src_row[j];
                    for c in 0..3 {
                        let diff = usize::from(q[c].abs_diff(centre[c]));
                        let w = ws * f64::from_bits(RANGE_BITS[diff]);
                        num[c] += w * f64::from(q[c]);
                        den[c] += w;
                    }
                }
            }
            for c in 0..3 {
                pixel[c] = (num[c] / den[c] + 0.5).floor().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Ok(out)
}

// NumPy's reflect padding, including repeated reflection when the axis has only two pixels.
fn neighbours(i: usize, n: usize) -> [usize; DIAMETER] {
    if n == 1 {
        return [0; DIAMETER];
    }
    std::array::from_fn(|j| {
        let at = i as isize + j as isize - RADIUS;
        if (at as usize) < n {
            return at as usize;
        }
        let period = 2 * (n as isize - 1);
        let at = at.rem_euclid(period);
        at.min(period - at) as usize
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bc1_strong_filter_stops_between_rows() {
        let rows = std::cell::Cell::new(0);
        let px = [[30, 60, 120, 255]; 20];
        let result = prefilter_bc1_strong_cancellable(&px, 4, 5, || {
            rows.set(rows.get() + 1);
            rows.get() == 3
        });
        assert_eq!(result, Err(Cancelled));
        assert_eq!(rows.get(), 3);
    }

    #[test]
    fn weight_bits_match_the_formula() {
        for (y, row) in SPATIAL_BITS.iter().enumerate() {
            let dy = y as isize - RADIUS;
            for (x, &bits) in row.iter().enumerate() {
                let dx = x as isize - RADIUS;
                let expected = (-(dx * dx + dy * dy) as f64 / (2.0 * 1.5 * 1.5)).exp();
                assert_eq!(bits, expected.to_bits(), "spatial ({dx}, {dy})");
            }
        }
        for (diff, &bits) in RANGE_BITS.iter().enumerate() {
            let expected = (-((diff * diff) as f64) * (1.0 / (2.0 * 4.0 * 4.0))).exp();
            assert_eq!(bits, expected.to_bits(), "range difference {diff}");
        }
    }
}
