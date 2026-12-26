//! Collision (Note KW): what a NIF's Havok blocks look like, and making simple ones.
pub mod build;
mod chunks;
pub mod fit;
mod mesh;
mod mopp;
mod proof;

use crate::graph::{mul, Mat3x4, IDENTITY};
use crate::header::Header;
use crate::schema::is_a;
use crate::text::lossy;
use std::collections::BTreeMap;

/// Game units in one Havok unit.
pub const UNIT: f32 = 69.99125;

/// What moves a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Fixed,
    /// A clip, by moving its node.
    Animated,
    Physics,
    /// Nothing is stopped by it.
    Trigger,
}

pub type Triangle = [[f32; 3]; 3];

/// One shape, or the triangles of one material of a mesh.
#[derive(Debug, Clone, PartialEq)]
pub struct Solid {
    /// "box", "sphere", "capsule", "hull" or "mesh".
    pub name: &'static str,
    pub material: u32,
    /// Its outer surface with the radius, in game units and the space of the node.
    pub triangles: Vec<Triangle>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Body {
    /// The collision object, and the node or shape that has it.
    pub object: u32,
    pub node: u32,
    /// The rigid body or phantom.
    pub body: u32,
    pub kind: Kind,
    pub layer: u8,
    pub solids: Vec<Solid>,
    /// What isn't in `solids`, and why.
    pub left_out: Vec<String>,
}

/// Shapes looked at and triangles made for one file at most: a list can name one shape many times. What costs more to
/// read than its triangles tell counts as more of them.
const MOST_SHAPES: usize = 100_000;
const MOST_TRIANGLES: usize = 4_000_000;
const PAST: &str = "shapes past the limit of one file";
/// Of one hull.
const MOST_PLANES: usize = 1024;
/// Vanilla has four: a list, a transform, a MOPP and its mesh.
const DEEPEST: usize = 16;

/// The bytes of a block, read at fixed places.
pub(crate) struct Raw<'a>(pub &'a [u8]);

impl Raw<'_> {
    pub fn bytes<const N: usize>(&self, at: usize) -> Option<[u8; N]> {
        self.0.get(at..at.checked_add(N)?)?.try_into().ok()
    }
    pub fn u32(&self, at: usize) -> Option<u32> {
        self.bytes(at).map(u32::from_le_bytes)
    }
    pub fn i32(&self, at: usize) -> Option<i32> {
        self.bytes(at).map(i32::from_le_bytes)
    }
    pub fn f32s<const N: usize>(&self, at: usize) -> Option<[f32; N]> {
        let mut out = [0.0; N];
        for (i, v) in out.iter_mut().enumerate() {
            *v = f32::from_bits(self.u32(at + 4 * i)?);
        }
        Some(out)
    }
}

struct Reader<'a> {
    h: &'a Header,
    b: &'a [u8],
    shapes: usize,
    triangles: usize,
}

/// Where things are in a body; the layout is the same in all of the game's.
pub(crate) mod at {
    pub const SHAPE: usize = 0;
    pub const LAYER: usize = 4;
    pub const TRANSLATION: usize = 52;
    pub const ROTATION: usize = 68;
    pub const LAYER_AGAIN: usize = 36;
    pub const TENSOR: usize = 116;
    pub const CENTRE: usize = 164;
    pub const MASS: usize = 180;
    pub const DAMPING: usize = 184;
    pub const FRICTION: usize = 200;
    pub const RESTITUTION: usize = 208;
    /// The greatest speeds.
    pub const FAST: usize = 212;
    pub const DEPTH: usize = 220;
    pub const MOTION: usize = 224;
    pub const SOLVER: usize = 226;
    pub const QUALITY: usize = 227;
    /// Of a body without constraints.
    pub const END: usize = 250;
}

/// Every collision object with a body, in the order of the file. Nothing here fails: what can't be read is told.
pub fn read(h: &Header, b: &[u8]) -> Vec<Body> {
    let mut r = Reader {
        h,
        b,
        shapes: 0,
        triangles: 0,
    };
    let objects = (0..h.sizes.len()).filter(|i| is_a(h.kind(*i), "bhkNiCollisionObject"));
    objects.filter_map(|i| r.object(i)).collect()
}

/// Of the Havok blocks: what [`read`] gives is the same while this is, as long as their links name no others.
pub fn stamp(h: &Header, b: &[u8]) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut s = DefaultHasher::new();
    let r = Reader {
        h,
        b,
        shapes: 0,
        triangles: 0,
    };
    for i in (0..h.sizes.len()).filter(|i| h.kind(*i).starts_with(b"bhk")) {
        (i, h.kind(i), r.raw(i).map(|d| d.0)).hash(&mut s);
    }
    s.finish()
}

impl<'a> Reader<'a> {
    fn raw(&self, block: usize) -> Option<Raw<'a>> {
        let (at, size) = (*self.h.offsets.get(block)?, *self.h.sizes.get(block)?);
        Some(Raw(self.b.get(at..at.checked_add(size as usize)?)?))
    }

    /// None for an object that is on nothing or has no body.
    fn object(&mut self, object: usize) -> Option<Body> {
        let o = self.raw(object)?;
        let node = u32::try_from(o.i32(0)?).ok()?;
        let body = usize::try_from(o.i32(6)?).ok()?;
        Some(self.body(object, node, body).unwrap_or_else(|| Body {
            object: object as u32,
            node,
            body: body as u32,
            kind: Kind::Fixed,
            layer: 0,
            solids: vec![],
            left_out: vec!["a body that can't be read".into()],
        }))
    }

    fn body(&mut self, object: usize, node: u32, body: usize) -> Option<Body> {
        let d = self.raw(body)?;
        let kind = self.h.kind(body);
        let (what, place) = match kind {
            b"bhkRigidBody" | b"bhkRigidBodyT" => {
                let what = match d.bytes::<1>(at::MOTION)?[0] {
                    0 | 5 => Kind::Fixed,
                    4 => Kind::Animated,
                    _ => Kind::Physics,
                };
                // The plain one has numbers there too, and the game ignores them.
                let place = match kind == b"bhkRigidBodyT" {
                    true => turned(d.f32s(at::ROTATION)?, d.f32s(at::TRANSLATION)?),
                    false => IDENTITY,
                };
                (what, Some(place))
            }
            b"bhkSimpleShapePhantom" => (Kind::Trigger, matrix(&d, 36)),
            _ => (Kind::Trigger, None),
        };
        let mut out = Body {
            object: object as u32,
            node,
            body: body as u32,
            kind: what,
            layer: d.bytes::<1>(at::LAYER)?[0],
            solids: vec![],
            left_out: vec![],
        };
        match place {
            Some(p) => self.shape(d.i32(at::SHAPE)?, &p, 0, &mut out),
            None => out.left_out.push(format!("a {}", lossy(kind))),
        }
        out.left_out.sort();
        out.left_out.dedup();
        Some(out)
    }

    fn shape(&mut self, block: i32, place: &Mat3x4, depth: usize, out: &mut Body) {
        self.shapes += 1;
        if depth > DEEPEST || self.shapes > MOST_SHAPES || self.triangles > MOST_TRIANGLES {
            return out.left_out.push(PAST.into());
        }
        let i = usize::try_from(block).ok();
        let Some((i, d)) = i.and_then(|i| Some((i, self.raw(i)?))) else {
            return out.left_out.push("a shape that isn't there".into());
        };
        let bad = || format!("block {i}: a shape that can't be read");
        if self.known(i, &d, place, depth, out).is_none() {
            out.left_out.push(bad());
        }
    }

    /// None when the block ends early.
    fn known(
        &mut self,
        i: usize,
        d: &Raw,
        place: &Mat3x4,
        depth: usize,
        out: &mut Body,
    ) -> Option<()> {
        let kind = self.h.kind(i);
        let (name, triangles) = match kind {
            b"bhkMoppBvTreeShape" => {
                self.shape(d.i32(0)?, place, depth + 1, out);
                return Some(());
            }
            b"bhkConvexTransformShape" | b"bhkTransformShape" => {
                self.shape(d.i32(0)?, &mul(place, &matrix(d, 20)?), depth + 1, out);
                return Some(());
            }
            b"bhkListShape" => {
                for k in 0..d.u32(0)? as usize {
                    let at = k.checked_mul(4)?.checked_add(4)?;
                    self.shape(d.i32(at)?, place, depth + 1, out);
                    if self.shapes > MOST_SHAPES {
                        break;
                    }
                }
                return Some(());
            }
            b"bhkCompressedMeshShape" => {
                let data = usize::try_from(d.i32(52)?).ok()?;
                let data = self
                    .raw(data)
                    .filter(|_| self.h.kind(data) == b"bhkCompressedMeshShapeData")?;
                self.triangles += data.0.len() / 16;
                let mut by: BTreeMap<u32, Vec<Triangle>> = BTreeMap::new();
                let most = MOST_TRIANGLES.saturating_sub(self.triangles);
                let Some(all) = mesh::triangles(data.0, most).ok()? else {
                    out.left_out.push(PAST.into());
                    return Some(());
                };
                for t in all {
                    by.entry(t.material).or_default().push(t.corners);
                }
                for (material, t) in by {
                    self.add("mesh", material, t, place, out);
                }
                return Some(());
            }
            b"bhkBoxShape" => {
                let ([r], half) = (d.f32s(4)?, d.f32s::<3>(16)?);
                ("box", cuboid(half.map(|h| h + r)))
            }
            b"bhkSphereShape" => ("sphere", round([0.0; 3], [0.0; 3], d.f32s::<1>(4)?[0])),
            b"bhkCapsuleShape" => {
                let ([r], a, b) = (d.f32s(4)?, d.f32s(16)?, d.f32s(32)?);
                ("capsule", round(a, b, r))
            }
            b"bhkConvexVerticesShape" => {
                let ([r], n) = (d.f32s(4)?, d.u32(32)? as usize);
                let four = |at: usize, n: usize| -> Option<Vec<[f32; 4]>> {
                    let all = d.0.get(at..n.checked_mul(16)?.checked_add(at)?)?;
                    all.as_chunks::<16>()
                        .0
                        .iter()
                        .map(|c| Raw(c).f32s(0))
                        .collect()
                };
                let corners = four(36, n)?;
                // Now: the planes may be missing.
                self.triangles += n;
                let end = 36 + 16 * n;
                let planes = four(end + 4, d.u32(end)? as usize)?;
                // Each is cut by all others.
                self.triangles += planes.len().pow(2) / 2;
                if planes.len() > MOST_PLANES {
                    let n = planes.len();
                    out.left_out.push(format!("a hull of {n} planes"));
                    return Some(());
                }
                let corners: Vec<_> = corners.iter().map(|c| [c[0], c[1], c[2]]).collect();
                let t = fit::surface(&corners, &planes, r);
                if t.is_empty() {
                    let e = format!("block {i}: a hull without a volume");
                    out.left_out.push(e);
                    return Some(());
                }
                ("hull", t)
            }
            _ => {
                out.left_out.push(format!("a {}", lossy(kind)));
                return Some(());
            }
        };
        self.add(name, d.u32(0)?, triangles, place, out);
        Some(())
    }

    fn add(
        &mut self,
        name: &'static str,
        material: u32,
        t: Vec<Triangle>,
        place: &Mat3x4,
        out: &mut Body,
    ) {
        self.triangles += t.len();
        let put = |p: [f32; 3]| {
            let at = |m: &[f32; 4]| m[0] * p[0] + m[1] * p[1] + m[2] * p[2] + m[3];
            place.each_ref().map(|m| at(m) * UNIT)
        };
        let triangles: Vec<Triangle> = t.into_iter().map(|t| t.map(put)).collect();
        if !triangles.iter().flatten().flatten().all(|v| v.is_finite()) {
            return out.left_out.push(format!("a {name} at no finite place"));
        }
        out.solids.push(Solid {
            name,
            material,
            triangles,
        });
    }
}

/// Of `x y z w` and a translation.
fn turned([x, y, z, w]: [f32; 4], at: [f32; 3]) -> Mat3x4 {
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - w * z),
            2.0 * (x * z + w * y),
            at[0],
        ],
        [
            2.0 * (x * y + w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - w * x),
            at[1],
        ],
        [
            2.0 * (x * z - w * y),
            2.0 * (y * z + w * x),
            1.0 - 2.0 * (x * x + y * y),
            at[2],
        ],
    ]
}

/// Four rows of four: the axes, then the place.
fn matrix(d: &Raw, at: usize) -> Option<Mat3x4> {
    let m: [f32; 16] = d.f32s(at)?;
    Some([0, 1, 2].map(|r| [m[r], m[4 + r], m[8 + r], m[12 + r]]))
}

fn cuboid(h: [f32; 3]) -> Vec<Triangle> {
    let corner = |i: usize| [0, 1, 2].map(|a| if i >> a & 1 == 1 { h[a] } else { -h[a] });
    // Seen from outside, against the clock.
    let sides = [
        [0, 4, 6, 2],
        [1, 3, 7, 5],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 2, 3, 1],
        [4, 5, 7, 6],
    ];
    let two = |s: [usize; 4]| [[s[0], s[1], s[2]], [s[0], s[2], s[3]]];
    let all = sides.into_iter().flat_map(two);
    all.map(|t| t.map(corner)).collect()
}

/// Everything within `r` of the line from `a` to `b`: 16 sides, and 4 rings for each end.
fn round(a: [f32; 3], b: [f32; 3], r: f32) -> Vec<Triangle> {
    const SIDES: usize = 16;
    let along = [0, 1, 2].map(|i| b[i] - a[i]);
    let long = along.iter().map(|v| v * v).sum::<f32>().sqrt();
    let w = if long > 1e-9 {
        along.map(|v| v / long)
    } else {
        [0.0, 0.0, 1.0]
    };
    let least = (0..3)
        .min_by(|x, y| w[*x].abs().total_cmp(&w[*y].abs()))
        .unwrap_or(0);
    let mut e = [0.0; 3];
    e[least] = 1.0;
    let cross = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let u = cross(w, e);
    let s = u.iter().map(|v| v * v).sum::<f32>().sqrt();
    let u = u.map(|v| v / s);
    let v = cross(w, u);
    let ring = |k: usize| {
        // The two rings at the middle are the ends of the straight part.
        let (k, from) = if k < 5 { (k, a) } else { (k - 1, b) };
        let (up, out) = (std::f32::consts::PI * (k as f32 / 8.0 - 0.5)).sin_cos();
        let out = if k % 8 == 0 { 0.0 } else { out };
        (0..SIDES).map(move |i| {
            let (s, c) = (std::f32::consts::TAU * i as f32 / SIDES as f32).sin_cos();
            [0, 1, 2].map(|x| from[x] + r * (out * (c * u[x] + s * v[x]) + up * w[x]))
        })
    };
    let rings: Vec<Vec<[f32; 3]>> = (0..10).map(|k| ring(k).collect()).collect();
    let mut out = vec![];
    for two in rings.windows(2) {
        for i in 0..SIDES {
            let j = (i + 1) % SIDES;
            out.push([two[0][i], two[0][j], two[1][j]]);
            out.push([two[0][i], two[1][j], two[1][i]]);
        }
    }
    // At the poles, and between the middle rings of a sphere.
    out.retain(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0]);
    out
}

#[cfg(test)]
mod corpus;
