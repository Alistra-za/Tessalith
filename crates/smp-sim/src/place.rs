//! Turns and places, in the plugin's order: scale, then turn, then move (`btQsTransform`).
use crate::system::Frame;
use nif::graph::Mat3x4;

pub type V3 = [f32; 3];
/// x y z w
pub type Turn = [f32; 4];

pub const NO_TURN: Turn = [0.0, 0.0, 0.0, 1.0];

pub fn add(a: V3, b: V3) -> V3 {
    std::array::from_fn(|i| a[i] + b[i])
}

pub fn times(a: V3, s: f32) -> V3 {
    a.map(|v| v * s)
}

pub fn length(a: V3) -> f32 {
    a.iter().map(|v| v * v).sum::<f32>().sqrt()
}

/// First `b`, then `a`.
pub fn turns(a: Turn, b: Turn) -> Turn {
    let ([ax, ay, az, aw], [bx, by, bz, bw]) = (a, b);
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by + ay * bw + az * bx - ax * bz,
        aw * bz + az * bw + ax * by - ay * bx,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

pub fn back(q: Turn) -> Turn {
    [-q[0], -q[1], -q[2], q[3]]
}

pub fn turned(q: Turn, v: V3) -> V3 {
    let r = turns(turns(q, [v[0], v[1], v[2], 0.0]), back(q));
    [r[0], r[1], r[2]]
}

pub fn unit(q: Turn) -> Turn {
    let l = q.iter().map(|v| v * v).sum::<f32>().sqrt();
    q.map(|v| v / l)
}

pub fn around(axis: V3, angle: f32) -> Turn {
    let s = (angle * 0.5).sin() / length(axis);
    [axis[0] * s, axis[1] * s, axis[2] * s, (angle * 0.5).cos()]
}

/// The short way from `a` to `b`, as Bullet's `slerp`. They need not be 1 long, and what comes out isn't then either.
pub fn between(a: Turn, b: Turn, t: f32) -> Turn {
    let dot = |a: Turn, b: Turn| (0..4).map(|i| a[i] * b[i]).sum::<f32>();
    let dot = dot(a, b) / (dot(a, a) * dot(b, b)).sqrt();
    let (dot, sign) = (dot.abs(), dot.signum());
    if dot >= 1.0 - f32::EPSILON {
        return a;
    }
    let angle = dot.acos();
    let (s, u, v) = (
        angle.sin(),
        ((1.0 - t) * angle).sin(),
        (t * angle).sin() * sign,
    );
    std::array::from_fn(|i| (a[i] * u + b[i] * v) / s)
}

impl Frame {
    /// First `b`, then this.
    pub fn then(&self, b: &Frame) -> Frame {
        Frame {
            pos: add(self.pos, turned(self.rot, b.pos)),
            rot: turns(self.rot, b.rot),
        }
    }

    pub fn inverse(&self) -> Frame {
        let rot = back(self.rot);
        Frame {
            pos: turned(rot, times(self.pos, -1.0)),
            rot,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub at: Frame,
    pub scale: f32,
}

impl Default for Place {
    fn default() -> Place {
        Place {
            at: Frame::default(),
            scale: 1.0,
        }
    }
}

impl From<Frame> for Place {
    fn from(at: Frame) -> Place {
        Place { at, scale: 1.0 }
    }
}

impl Place {
    /// Its place as Bullet's `asTransform`: a turn of full length, no size.
    pub fn rigid(&self) -> Frame {
        Frame {
            pos: self.at.pos,
            rot: unit(self.at.rot),
        }
    }

    /// First `b`, then this.
    pub fn then(&self, b: &Place) -> Place {
        Place {
            at: Frame {
                pos: add(
                    self.at.pos,
                    turned(self.at.rot, times(b.at.pos, self.scale)),
                ),
                rot: turns(self.at.rot, b.at.rot),
            },
            scale: self.scale * b.scale,
        }
    }

    pub fn inverse(&self) -> Place {
        let (rot, scale) = (back(self.at.rot), 1.0 / self.scale);
        Place {
            at: Frame {
                pos: turned(rot, times(self.at.pos, -scale)),
                rot,
            },
            scale,
        }
    }
}

/// A node's place as the game keeps it: nine numbers for the turn, which some meshes stretch, and the size beside them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub turn: [V3; 3],
    pub pos: V3,
    pub scale: f32,
}

impl Spot {
    pub fn sized(scale: f32) -> Spot {
        Spot {
            turn: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            pos: [0.0; 3],
            scale,
        }
    }

    pub fn is_finite(&self) -> bool {
        self.turn
            .as_flattened()
            .iter()
            .chain(&self.pos)
            .chain([&self.scale])
            .all(|v| v.is_finite())
    }

    /// Its sides are not all 1 long.
    pub fn stretched(&self) -> bool {
        (0..3).any(|i| {
            (length([self.turn[0][i], self.turn[1][i], self.turn[2][i]]) - 1.0).abs() > 1e-3
        })
    }

    /// First `b`, then this.
    pub fn then(&self, b: &Spot) -> Spot {
        let row = |i: usize, v: V3| (0..3).map(|k| self.turn[i][k] * v[k]).sum::<f32>();
        let column = |j: usize| [b.turn[0][j], b.turn[1][j], b.turn[2][j]];
        Spot {
            turn: std::array::from_fn(|i| std::array::from_fn(|j| row(i, column(j)))),
            pos: std::array::from_fn(|i| self.pos[i] + row(i, b.pos) * self.scale),
            scale: self.scale * b.scale,
        }
    }

    /// As the plugin reads a node (`convertNi`): Bullet's `getRotation`. The turn of a stretched one isn't 1 long, and
    /// the plugin leaves it so.
    pub fn place(&self) -> Place {
        let r = &self.turn;
        let trace = r[0][0] + r[1][1] + r[2][2];
        let rot = if trace > 0.0 {
            let s = (trace + 1.0).sqrt();
            let k = 0.5 / s;
            [
                (r[2][1] - r[1][2]) * k,
                (r[0][2] - r[2][0]) * k,
                (r[1][0] - r[0][1]) * k,
                s * 0.5,
            ]
        } else {
            let i = match r[0][0] < r[1][1] {
                true if r[1][1] < r[2][2] => 2,
                true => 1,
                false if r[0][0] < r[2][2] => 2,
                false => 0,
            };
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            let s = (r[i][i] - r[j][j] - r[k][k] + 1.0).sqrt();
            let mut q = [0.0; 4];
            q[i] = s * 0.5;
            q[3] = (r[k][j] - r[j][k]) * 0.5 / s;
            q[j] = (r[j][i] + r[i][j]) * 0.5 / s;
            q[k] = (r[k][i] + r[i][k]) * 0.5 / s;
            q
        };
        Place {
            at: Frame { pos: self.pos, rot },
            scale: self.scale,
        }
    }
}

pub fn matrix(f: &Frame) -> Mat3x4 {
    let [x, y, z, w] = f.rot;
    let p = f.pos;
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - z * w),
            2.0 * (x * z + y * w),
            p[0],
        ],
        [
            2.0 * (x * y + z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - x * w),
            p[1],
        ],
        [
            2.0 * (x * z - y * w),
            2.0 * (y * z + x * w),
            1.0 - 2.0 * (x * x + y * y),
            p[2],
        ],
    ]
}
