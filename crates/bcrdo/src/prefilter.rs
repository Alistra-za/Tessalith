use std::sync::OnceLock;

const DIAMETER: usize = 5;
const RADIUS: isize = 2;

struct Weights {
    spatial: [[f64; DIAMETER]; DIAMETER],
    range: [f64; 256],
}

static WEIGHTS: OnceLock<Weights> = OnceLock::new();

/// Port of `prefilter.py::bilateral_rgba` and `bilateral_channel` for BC1 Strong.
/// Filters one row-major RGBA mip with spatial sigma 1.5 and range sigma 4 in code values.
pub fn prefilter_bc1_strong(px: &[[u8; 4]], width: u32, height: u32) -> Vec<[u8; 4]> {
    let (width, height) = (width as usize, height as usize);
    assert_eq!(width.checked_mul(height), Some(px.len()));
    let mut out = px.to_vec();
    if out.is_empty() {
        return out;
    }
    let weights = WEIGHTS.get_or_init(|| Weights {
        spatial: std::array::from_fn(|y| {
            std::array::from_fn(|x| {
                let (dx, dy) = (x as isize - RADIUS, y as isize - RADIUS);
                (-(dx * dx + dy * dy) as f64 / (2.0 * 1.5 * 1.5)).exp()
            })
        }),
        range: std::array::from_fn(|diff| {
            (-((diff * diff) as f64) * (1.0 / (2.0 * 4.0 * 4.0))).exp()
        }),
    });
    for (y, row) in out.chunks_exact_mut(width).enumerate() {
        let y_rows = neighbours(y, height).map(|j| &px[j * width..][..width]);
        for (x, pixel) in row.iter_mut().enumerate() {
            let x_cols = neighbours(x, width);
            let centre = px[y * width + x];
            let (mut num, mut den) = ([0.0; 3], [0.0; 3]);
            // Same order as the prototype: dy outside dx, with one sum and range weight per RGB channel.
            for (src_row, spatial) in y_rows.iter().zip(&weights.spatial) {
                for (&j, &ws) in x_cols.iter().zip(spatial) {
                    let q = src_row[j];
                    for c in 0..3 {
                        let w = ws * weights.range[usize::from(q[c].abs_diff(centre[c]))];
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
    out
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
