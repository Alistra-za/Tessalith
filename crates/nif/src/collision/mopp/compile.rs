//! A tree over triangles: halves along the longest side, and tests on x, y and z alone. Its code is about 1.7 times as long
//! as Havok's.
use super::{Code, RADIUS};
use crate::collision::Triangle;

type P = [f64; 3];

/// The bounds of a triangle, grown by the radius, in the space of the code.
struct Leaf {
    key: u32,
    lo: P,
    hi: P,
}

/// Rescales go no further together; the game's own reach 2048.
const MOST_SCALE: f64 = 256.0;

#[derive(Clone, Copy)]
struct Space {
    scale: f64,
    from: P,
}

impl Space {
    fn at(&self, p: P) -> P {
        [0, 1, 2].map(|a| p[a] * self.scale - self.from[a])
    }
    /// The bounds of some leaves.
    fn around(&self, leaves: &[Leaf]) -> (P, P) {
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for l in leaves {
            for a in 0..3 {
                lo[a] = lo[a].min(l.lo[a]);
                hi[a] = hi[a].max(l.hi[a]);
            }
        }
        (self.at(lo), self.at(hi))
    }
}

pub fn compile(triangles: &[(u32, Triangle)]) -> Result<Code, String> {
    let r = f64::from(RADIUS);
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in triangles.iter().flat_map(|t| t.1) {
        if !p.iter().all(|v| v.is_finite()) {
            return Err("a corner is no number".into());
        }
        for a in 0..3 {
            lo[a] = lo[a].min(f64::from(p[a]) - r);
            hi[a] = hi[a].max(f64::from(p[a]) + r);
        }
    }
    if triangles.is_empty() {
        return Err("there is nothing to search".into());
    }
    let origin = lo.map(|v| v as f32);
    let side = (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f64::max);
    let w = (254.0 * 65536.0 / side) as f32;
    let unit = f64::from(w) / 65536.0;
    let place = |v: f64, a: usize| (v - f64::from(origin[a])) * unit;
    let leaf = |(key, t): &(u32, Triangle)| {
        let of = |a: usize| t.map(|p| f64::from(p[a]));
        let low = |a| of(a).into_iter().fold(f64::MAX, f64::min);
        let high = |a| of(a).into_iter().fold(f64::MIN, f64::max);
        Leaf {
            key: *key,
            lo: [0, 1, 2].map(|a| place(low(a) - r, a)),
            hi: [0, 1, 2].map(|a| place(high(a) + r, a)),
        }
    };
    let mut leaves: Vec<Leaf> = triangles.iter().map(leaf).collect();
    let whole = Space {
        scale: 1.0,
        from: [0.0; 3],
    };
    Ok(Code {
        origin,
        w,
        bytes: branch(&mut leaves, whole, [0.0; 3], [256.0; 3]),
    })
}

/// `lo` and `hi` are what the tests above leave, in this space.
fn branch(leaves: &mut [Leaf], mut space: Space, mut lo: P, mut hi: P) -> Vec<u8> {
    let mut out = vec![];
    let (mut low, mut high) = space.around(leaves);
    // The most that still fits: a cell that is half empty is enlarged.
    let fits = |k: &u8| {
        let by = f64::from(1u32 << k);
        let side = |a: usize| high[a] - low[a].max(0.0).floor();
        space.scale * by <= MOST_SCALE && (0..3).all(|a| side(a) * by < 255.0)
    };
    if let Some(k) = (1..=4).rev().find(fits) {
        let from = low.map(|v| v.max(0.0).floor());
        let by = f64::from(1u32 << k);
        out.extend([k, from[0] as u8, from[1] as u8, from[2] as u8]);
        space = Space {
            scale: space.scale * by,
            from: [0, 1, 2].map(|a| (space.from[a] + from[a]) * by),
        };
        lo = [0, 1, 2].map(|a| (lo[a] - from[a]) * by);
        hi = [0, 1, 2].map(|a| (hi[a] - from[a]) * by);
        (low, high) = space.around(leaves);
    }
    for a in 0..3 {
        let from = low[a].floor().max(0.0);
        let to = (high[a].floor() + 1.0).min(255.0);
        let tighter = from > lo[a] + 0.5 || to < hi[a] - 0.5;
        if tighter && (to - from < 0.8 * (hi[a] - lo[a]) || leaves.len() == 1) {
            out.extend([0x26 + a as u8, from as u8, to as u8]);
            (lo[a], hi[a]) = (from, to);
        }
    }
    if let [one] = leaves {
        let [a, b, c, d] = one.key.to_be_bytes();
        match one.key {
            0..=0x1F => out.push(0x30 + d),
            0x20..=0xFF => out.extend([0x50, d]),
            0x100..=0xFFFF => out.extend([0x51, c, d]),
            0x1_0000..=0xFF_FFFF => out.extend([0x52, b, c, d]),
            _ => out.extend([0x53, a, b, c, d]),
        }
        return out;
    }
    let side = |a: &usize| high[*a] - low[*a];
    let axis = (0..3).max_by(|a, b| side(a).total_cmp(&side(b)));
    let axis = axis.unwrap_or(0);
    let middle = |l: &Leaf| l.lo[axis] + l.hi[axis];
    leaves.sort_by(|a, b| middle(a).total_cmp(&middle(b)));
    let (left, right) = leaves.split_at_mut(leaves.len() / 2);
    let below = (space.around(left).1[axis].floor() + 1.0).min(255.0);
    let from = space.around(right).0[axis].floor().max(0.0);
    let (mut to, mut start) = (hi, lo);
    to[axis] = below.min(hi[axis]);
    start[axis] = from.max(lo[axis]);
    let left = branch(left, space, lo, to);
    let right = branch(right, space, start, hi);
    let (axis, below, from) = (axis as u8, below as u8, from as u8);
    if let Ok(n) = u8::try_from(left.len()) {
        out.extend([0x10 + axis, below, from, n]);
    } else if let Ok(n) = u16::try_from(left.len()) {
        let [a, b] = n.to_be_bytes();
        out.extend([0x23 + axis, below, from, 0, 0, a, b]);
    } else {
        // Too far for a split: a jump over the right side, which stands first.
        let [_, a, b, c] = (right.len() as u32).to_be_bytes();
        out.extend([0x10 + axis, below, from, 4, 0x07, a, b, c]);
        out.extend(right);
        out.extend(left);
        return out;
    }
    out.extend(left);
    out.extend(right);
    out
}
