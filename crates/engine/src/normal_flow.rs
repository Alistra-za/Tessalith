//! `Domain::NormalFlow` (Note PP): a hair normal map that carries its flow map, normal X/Y in RG and flow X/Y in BA,
//! all four as stored codes `v * 0.5 + 0.5`. The two vectors are filtered and renormalised apart: the normal in 3D with
//! Z rebuilt from X and Y (a 2D renormalise would push every lower mip to a grazing normal), the flow in 2D.
use crate::filter::AxisEdge;
use crate::image::Rgba32F;
use crate::mips;
use crate::ops::Domain;

/// A flow vector shorter than this has no direction. 8-bit codes have no exact zero: (128, 128) decodes to 0.0055.
const MIN_FLOW: f32 = 0.02;
/// A flow without direction in a working image: the zero vector, which adds nothing to an average.
const WORKING_NO_DIRECTION: [f32; 2] = [0.5, 0.5];
/// The same in an emitted mip, 8-bit codes (128, 255). It decodes to a direction, so it is never averaged.
const EMITTED_NO_DIRECTION: [f32; 2] = [0.5, 1.0];

/// `(x, y)` at unit length, `None` when it has no direction.
fn unit_flow(x: f32, y: f32) -> Option<[f32; 2]> {
    let len = (x * x + y * y).sqrt();
    (len >= MIN_FLOW).then(|| [x / len, y / len])
}

/// A flow's stored codes for a working image: one without direction is the zero vector, whatever its codes, so nothing
/// that reads the codes (an analysis, `mips::resolve_edges`) sees a difference that means nothing.
pub(crate) fn working_flow(x: f32, y: f32) -> [f32; 2] {
    unit_flow(x * 2.0 - 1.0, y * 2.0 - 1.0).map_or(WORKING_NO_DIRECTION, |_| [x, y])
}

/// The two vectors of an image as unnormalised accumulators: (X, Y, Z, 1) and (X, Y, 0, 1).
struct Vectors {
    normal: Rgba32F,
    flow: Rgba32F,
}

impl Vectors {
    /// Reads a working image. A flow without direction becomes exactly zero.
    fn decode(img: &Rgba32F) -> Self {
        let map = |texel: fn([f32; 4]) -> [f32; 4]| Rgba32F {
            width: img.width,
            height: img.height,
            px: (img.px.iter())
                .map(|px| texel(px.map(|c| c * 2.0 - 1.0)))
                .collect(),
        };
        Vectors {
            normal: map(|[x, y, ..]| [x, y, (1.0 - x * x - y * y).max(0.0).sqrt(), 1.0]),
            flow: map(|[_, _, x, y]| match unit_flow(x, y) {
                Some(_) => [x, y, 0.0, 1.0],
                None => [0.0, 0.0, 0.0, 1.0],
            }),
        }
    }

    fn map(&self, f: impl Fn(&Rgba32F) -> Rgba32F) -> Self {
        Vectors {
            normal: f(&self.normal),
            flow: f(&self.flow),
        }
    }

    /// Both vectors at unit length as stored codes, `no_direction` where the flow has none.
    fn encode(&self, no_direction: [f32; 2]) -> Rgba32F {
        let code = |v: f32| v * 0.5 + 0.5;
        let texel = |(n, f): (&[f32; 4], &[f32; 4])| {
            let mut n = *n;
            mips::normalize_vector(&mut n, Domain::Normal);
            let [b, a] = unit_flow(f[0], f[1]).map_or(no_direction, |u| u.map(code));
            [code(n[0]), code(n[1]), b, a]
        };
        Rgba32F {
            width: self.normal.width,
            height: self.normal.height,
            px: self
                .normal
                .px
                .iter()
                .zip(&self.flow.px)
                .map(texel)
                .collect(),
        }
    }
}

/// `levels` mips of the working image `img`, as stored codes, level 0 first. Always the box filter; each level averages
/// the unnormalised one above it. Cost: holds two float copies of `img` beside the chain (`api::job_bytes` charges them).
pub(crate) fn chain(img: &Rgba32F, levels: u32) -> Vec<Rgba32F> {
    let mut acc = Vectors::decode(img);
    let mut out = Vec::with_capacity(levels as usize);
    out.push(acc.encode(EMITTED_NO_DIRECTION));
    for _ in 1..levels {
        acc = acc.map(|v| mips::downsample(v, false));
        out.push(acc.encode(EMITTED_NO_DIRECTION));
    }
    out
}

/// `img` at size `to` as a working image: growing axes are enlarged first, shrinking ones then take the area box.
/// `edges` (across, down) are read by a growing axis only.
pub(crate) fn resize(img: &Rgba32F, to: (u32, u32), edges: (AxisEdge, AxisEdge)) -> Rgba32F {
    let grown = (to.0.max(img.width), to.1.max(img.height));
    if grown == to {
        return enlarge(img, to, edges);
    }
    let mut v = Vectors::decode(img);
    if grown != (img.width, img.height) {
        v = v.map(|v| crate::resize::enlarge(v, grown, false, edges));
    }
    v.map(|v| mips::area_resample(v, to, false))
        .encode(WORKING_NO_DIRECTION)
}

/// [`resize`] where no axis shrinks: linear interpolation of both vectors.
pub(crate) fn enlarge(img: &Rgba32F, to: (u32, u32), edges: (AxisEdge, AxisEdge)) -> Rgba32F {
    Vectors::decode(img)
        .map(|v| crate::resize::enlarge(v, to, false, edges))
        .encode(WORKING_NO_DIRECTION)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAMP: (AxisEdge, AxisEdge) = (AxisEdge::Clamp, AxisEdge::Clamp);
    const FLAT: [f32; 2] = [0.0, 0.0];
    /// What an emitted mip holds in BA where the flow has no direction.
    const NEUTRAL_CODE: [f32; 2] = [0.5, 1.0];

    fn code(v: f32) -> f32 {
        v * 0.5 + 0.5
    }

    fn row(texels: &[([f32; 2], [f32; 2])]) -> Rgba32F {
        let mut img = Rgba32F::new(texels.len() as u32, 1, [0.0; 4]);
        for (px, (n, f)) in img.px.iter_mut().zip(texels) {
            *px = [code(n[0]), code(n[1]), code(f[0]), code(f[1])];
        }
        img
    }

    fn close(got: &[f32], want: &[f32]) {
        assert_eq!(got.len(), want.len());
        assert!(
            got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-5),
            "{got:?} vs {want:?}"
        );
    }

    /// Catches a 2D renormalise of RG, which gives `code(0.70711)` there.
    #[test]
    fn normal_and_flow_are_renormalised_apart() {
        let img = row(&[([0.6, 0.0], [1.0, 0.0]), ([0.0, 0.6], [0.0, 1.0])]);
        let c = chain(&img, 2);
        assert_eq!((c.len(), c[1].width, c[1].height), (2, 1, 1));
        let diagonal = std::f32::consts::FRAC_1_SQRT_2;
        close(
            &c[1].px[0],
            &[0.33129, 0.33129, diagonal, diagonal].map(code),
        );
    }

    /// Catches a cancelled flow divided by its zero length, and a neutral that leaks into RG.
    #[test]
    fn cancelling_flow_is_neutral() {
        let c = chain(
            &row(&[([0.6, 0.0], [1.0, 0.0]), ([0.6, 0.0], [-1.0, 0.0])]),
            2,
        );
        close(&c[1].px[0][..2], &[0.6, 0.0].map(code));
        close(&c[1].px[0][2..], &NEUTRAL_CODE);
    }

    /// Catches an emitted neutral fed to the next level: mip 2 would be diagonal.
    #[test]
    fn neutral_is_never_averaged() {
        let img = row(&[
            (FLAT, [1.0, 0.0]),
            (FLAT, [-1.0, 0.0]),
            (FLAT, [1.0, 0.0]),
            (FLAT, [1.0, 0.0]),
        ]);
        let right = [1.0, 0.0].map(code);
        let c = chain(&img, 3);
        close(&c[1].px[0][2..], &NEUTRAL_CODE);
        close(&c[1].px[1][2..], &right);
        close(&c[2].px[0][2..], &right);
        let small = resize(&img, (2, 1), CLAMP);
        assert_eq!((small.width, small.height), (2, 1));
        close(&small.px[0][2..], &[0.5, 0.5]);
        close(&chain(&small, 2)[1].px[0][2..], &right);
    }

    /// Catches the emitted neutral in an enlarged working image: it decodes to +Y and bends the first mip.
    #[test]
    fn enlarging_keeps_no_direction_at_zero() {
        let img = row(&[(FLAT, [0.0, 0.0]), (FLAT, [1.0, 0.0])]);
        let big = resize(&img, (4, 1), CLAMP);
        assert_eq!((big.width, big.height), (4, 1));
        close(&big.px[0][2..], &[0.5, 0.5]);
        close(&chain(&big, 2)[1].px[0][2..], &[1.0, 0.0].map(code));
    }

    /// 8-bit codes have no exact zero: (128, 128) decodes to a length of 0.0055. Catches it counted as a direction.
    #[test]
    fn a_texel_without_direction_does_not_bend() {
        let mut img = row(&[(FLAT, [0.0, 0.0]), (FLAT, [1.0, 0.0])]);
        img.px[0][2..].fill(128.0 / 255.0);
        let c = chain(&img, 2);
        close(&c[0].px[0][2..], &NEUTRAL_CODE);
        close(&c[1].px[0][2..], &[1.0, 0.0].map(code));
    }

    /// The code of 0.02 decodes to 0.01999998, so the exact value is checked on the decoded vector.
    #[test]
    fn the_cutoff_is_strict() {
        let mip_0 = |len: f32| chain(&row(&[(FLAT, [len, 0.0])]), 1)[0].px[0];
        close(&mip_0(0.0199)[2..], &NEUTRAL_CODE);
        close(&mip_0(0.0201)[2..], &[1.0, 0.0].map(code));
        assert_eq!(unit_flow(0.0199, 0.0), None);
        assert_eq!(unit_flow(0.02, 0.0), Some([1.0, 0.0]));
        assert_eq!(unit_flow(0.0, -0.0201), Some([0.0, -1.0]));
    }

    #[test]
    fn mip_0_flow_is_unit() {
        let c = chain(&row(&[(FLAT, [0.3, 0.4])]), 1);
        close(&c[0].px[0][2..], &[0.6, 0.8].map(code));
    }

    /// Catches an odd level that drops its last texel (1, 0) or takes the middle one.
    #[test]
    fn an_odd_width_uses_the_area_box() {
        let c = chain(
            &row(&[(FLAT, [1.0, 0.0]), (FLAT, [1.0, 0.0]), (FLAT, [0.0, 1.0])]),
            2,
        );
        close(&c[1].px[0][2..], &[0.89443, 0.44721].map(code));
    }

    /// Against f64: 3 columns grow to 4 by linear interpolation (wrapped), then 4 rows shrink to 2 by pairs. Catches the
    /// two edges swapped, a vector renormalised between the two steps, and Z interpolated from RG's codes.
    #[test]
    fn one_axis_grows_and_the_other_shrinks() {
        let mut img = Rgba32F::new(3, 4, [0.0; 4]);
        for (i, px) in img.px.iter_mut().enumerate() {
            let t = i as f32;
            let (n, f) = (0.9 * (t * 0.7).sin(), t * 1.3);
            *px = [n * 0.8, n * 0.6, f.cos(), 0.5 * f.sin()].map(code);
        }
        img.px[4][2..].fill(0.5);
        let out = resize(&img, (4, 2), (AxisEdge::Wrap, AxisEdge::Clamp));
        assert_eq!((out.width, out.height), (4, 2));
        // Normal X, Y, Z then flow X, Y of a source texel.
        let vector = |x: usize, y: usize| {
            let [nx, ny, fx, fy] = img.px[y * 3 + x].map(|v| f64::from(v) * 2.0 - 1.0);
            [nx, ny, (1.0 - nx * nx - ny * ny).sqrt(), fx, fy]
        };
        for y in 0..2 {
            for x in 0..4 {
                let s = (x as f64 + 0.5) * 0.75 - 0.5;
                let t = s - s.floor();
                let left = (s.floor() as i32).rem_euclid(3) as usize;
                let mut v = [0.0f64; 5];
                for sy in [2 * y, 2 * y + 1] {
                    let (a, b) = (vector(left, sy), vector((left + 1) % 3, sy));
                    for (c, sum) in v.iter_mut().enumerate() {
                        *sum += (a[c] + (b[c] - a[c]) * t) / 2.0;
                    }
                }
                let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                let f = (v[3] * v[3] + v[4] * v[4]).sqrt();
                assert!(f > 0.02, "the reference has a direction at {x},{y}");
                let want = [v[0] / n, v[1] / n, v[3] / f, v[4] / f].map(|v| code(v as f32));
                close(&out.px[y * 4 + x], &want);
            }
        }
    }
}
