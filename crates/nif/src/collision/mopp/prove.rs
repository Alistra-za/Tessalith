//! Whether a tree finds every triangle. Each leaf is reached by every box that meets all tests above it; so if a whole
//! triangle lies inside of them, each box that touches the triangle finds it. No sampling.
use super::{Code, Fault, RADIUS};
use crate::collision::Triangle;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Proof {
    pub depth: usize,
    pub scale: u32,
}

/// The most of the game's own.
const DEEPEST: usize = 28;
const MOST_SCALE: f64 = 2048.0;
/// A tenth less than the radius, for the rounding of the numbers in the file.
const GROWN: f64 = 0.9 * RADIUS as f64;

/// The tests above a place count in a space that the rescales before it moved and enlarged.
#[derive(Clone, Copy)]
struct Frame {
    scale: f64,
    from: [f64; 3],
}

#[derive(Clone, Copy)]
struct Test {
    at: usize,
    axis: u8,
    /// `value < number`, else `value >= number`.
    below: bool,
    number: f64,
    frame: Frame,
}

/// x, y, z, and the diagonals.
fn along(axis: u8, [x, y, z]: [f64; 3]) -> f64 {
    match axis {
        0 => x,
        1 => y,
        2 => z,
        3 => (y + z) / 2.0,
        4 => 127.5 + (y - z) / 2.0,
        5 => (x + z) / 2.0,
        6 => 127.5 + (x - z) / 2.0,
        7 => (x + y) / 2.0,
        8 => 127.5 + (x - y) / 2.0,
        9 => (x + y + z) / 3.0,
        10 => 85.0 + (x + y - z) / 3.0,
        11 => 85.0 + (x - y + z) / 3.0,
        _ => 170.0 + (x - y - z) / 3.0,
    }
}

/// How far a ball of radius 1 reaches on an axis.
fn reach(axis: u8) -> f64 {
    match axis {
        0..=2 => 1.0,
        3..=8 => 0.5f64.sqrt(),
        _ => (1.0f64 / 3.0).sqrt(),
    }
}

struct Walk<'a> {
    code: &'a Code,
    /// In the space of the code.
    triangles: HashMap<u32, [[f64; 3]; 3]>,
    /// Code units in a Havok unit.
    unit: f64,
    seen: HashSet<u32>,
    steps: usize,
    path: Vec<Test>,
    proof: Proof,
}

pub fn prove(code: &Code, triangles: &[(u32, Triangle)]) -> Result<Proof, Fault> {
    let unit = f64::from(code.w) / 65536.0;
    let place =
        |p: [f32; 3]| [0, 1, 2].map(|a| (f64::from(p[a]) - f64::from(code.origin[a])) * unit);
    let mut all = HashMap::new();
    for (key, t) in triangles {
        if all.insert(*key, t.map(place)).is_some() {
            return Err(Fault::Twice(*key));
        }
    }
    let mut w = Walk {
        code,
        triangles: all,
        unit,
        seen: HashSet::new(),
        steps: 0,
        path: vec![],
        proof: Proof { depth: 0, scale: 1 },
    };
    let frame = Frame {
        scale: 1.0,
        from: [0.0; 3],
    };
    w.branch(0, 0, frame, 0)?;
    match triangles.iter().find(|t| !w.seen.contains(&t.0)) {
        Some(t) => Err(Fault::Missing(t.0)),
        None => Ok(w.proof),
    }
}

impl Walk<'_> {
    /// Follows the code from `at` to a leaf, and both ways at a split.
    fn branch(
        &mut self,
        mut at: usize,
        mut base: u32,
        mut frame: Frame,
        depth: usize,
    ) -> Result<(), Fault> {
        if depth > DEEPEST {
            return Err(Fault::Deep(DEEPEST));
        }
        self.proof.depth = self.proof.depth.max(depth);
        let above = self.path.len();
        loop {
            let byte = *self.code.bytes.get(at).ok_or(Fault::End(at))?;
            self.steps += 1;
            // In a tree each instruction is passed once.
            if self.steps > self.code.bytes.len() {
                return Err(Fault::Bad { at, byte });
            }
            let length = match byte {
                0x30..=0x4F => 1,
                0x05 | 0x09 | 0x50 => 2,
                0x06 | 0x0A | 0x20..=0x22 | 0x26..=0x28 | 0x51 => 3,
                0x01..=0x04 | 0x07 | 0x10..=0x1C | 0x52 => 4,
                0x0B | 0x53 | 0x70 => 5,
                0x23..=0x25 | 0x29..=0x2B => 7,
                _ => return Err(Fault::Bad { at, byte }),
            };
            let code = self.code;
            let a = code.bytes.get(at..at + length).ok_or(Fault::End(at))?;
            // Numbers of several bytes have the largest first.
            let number = |from: usize, n: usize| {
                a[from..from + n]
                    .iter()
                    .fold(0u32, |v, b| v << 8 | u32::from(*b))
            };
            let small = |i: usize| f64::from(a[i]);
            let next = at + length;
            let split = match byte {
                0x10..=0x1C => Some((
                    byte - 0x10,
                    small(1),
                    small(2),
                    0,
                    usize::from(a[length - 1]),
                )),
                0x20..=0x22 => Some((byte - 0x20, small(1) + 1.0, small(1), 0, usize::from(a[2]))),
                0x23..=0x25 => Some((
                    byte - 0x23,
                    small(1),
                    small(2),
                    number(3, 2) as usize,
                    number(5, 2) as usize,
                )),
                _ => None,
            };
            if let Some((axis, high, low, left, right)) = split {
                for (below, number, to) in [(true, high, left), (false, low, right)] {
                    self.path.push(Test {
                        at,
                        axis,
                        below,
                        number,
                        frame,
                    });
                    self.branch(next + to, base, frame, depth + 1)?;
                    self.path.pop();
                }
                self.path.truncate(above);
                return Ok(());
            }
            match byte {
                0x01..=0x04 => {
                    let by = f64::from(1u32 << byte);
                    frame.scale *= by;
                    for (i, from) in frame.from.iter_mut().enumerate() {
                        *from = (*from + small(i + 1)) * by;
                    }
                    if frame.scale > MOST_SCALE {
                        return Err(Fault::Scale { at });
                    }
                    self.proof.scale = self.proof.scale.max(frame.scale as u32);
                    at = next;
                }
                0x05 => at = next + number(1, 1) as usize,
                0x06 => at = next + number(1, 2) as usize,
                0x07 => at = next + number(1, 3) as usize,
                0x70 => at = number(1, 4) as usize,
                0x09 | 0x0A => {
                    base = base.wrapping_add(number(1, length - 1));
                    at = next;
                }
                0x0B => {
                    base = number(1, 4);
                    at = next;
                }
                0x26..=0x2B => {
                    let (low, high, frame) = match byte {
                        0x26..=0x28 => (small(1), small(2), frame),
                        // Of 24 bits, in the space before any rescale.
                        _ => (
                            f64::from(number(1, 3)) / 65536.0,
                            f64::from(number(4, 3)) / 65536.0,
                            Frame {
                                scale: 1.0,
                                from: [0.0; 3],
                            },
                        ),
                    };
                    let axis = (byte - 0x26) % 3;
                    for (below, number) in [(false, low), (true, high)] {
                        self.path.push(Test {
                            at,
                            axis,
                            below,
                            number,
                            frame,
                        });
                    }
                    at = next;
                }
                _ => {
                    let own = match byte {
                        0x30..=0x4F => u32::from(byte - 0x30),
                        _ => number(1, length - 1),
                    };
                    self.leaf(base.wrapping_add(own))?;
                    self.path.truncate(above);
                    return Ok(());
                }
            }
        }
    }

    fn leaf(&mut self, key: u32) -> Result<(), Fault> {
        let t = self.triangles.get(&key).ok_or(Fault::Unknown(key))?;
        if !self.seen.insert(key) {
            return Err(Fault::Twice(key));
        }
        for test in &self.path {
            let f = &test.frame;
            let grown = GROWN * self.unit * f.scale * reach(test.axis);
            for p in t {
                let p = [0, 1, 2].map(|a| p[a] * f.scale - f.from[a]);
                let v = along(test.axis, p);
                // Written so that what is no number fails.
                let inside = match test.below {
                    true => v + grown <= test.number,
                    false => v - grown >= test.number,
                };
                if !inside {
                    return Err(Fault::Unreached { key, at: test.at });
                }
            }
        }
        Ok(())
    }
}
