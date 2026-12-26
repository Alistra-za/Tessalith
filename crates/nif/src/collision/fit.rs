//! Boxes, balls, capsules and hulls around points (Note KW). Lengths are Havok units.
use super::Triangle;
use std::collections::BTreeSet;

type P = [f64; 3];
/// A normal that points out, and the distance: `n · p + w` is 0 on it and negative inside.
type Plane = [f64; 4];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    Box,
    Sphere,
    /// Along the longest side.
    Capsule,
    Hull {
        /// At most.
        corners: usize,
    },
}

/// What a shape's block holds. The outer surface of a box and of a hull's corners is `radius` farther out; the planes
/// of a hull are on it.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Box {
        half: [f32; 3],
        radius: f32,
    },
    Sphere {
        radius: f32,
    },
    Capsule {
        a: [f32; 3],
        b: [f32; 3],
        radius: f32,
    },
    Hull {
        corners: Vec<[f32; 3]>,
        planes: Vec<[f32; 4]>,
        radius: f32,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fitted {
    pub shape: Shape,
    /// How far the farthest point is outside.
    pub outside: f32,
    pub volume: f32,
    /// The smallest width of the outer surface.
    pub width: f32,
    /// The middle of a box and a ball, which don't say where they are; else the middle of the volume.
    pub centre: [f32; 3],
    /// Half the sides of the outer surface's bounds, and their middle.
    pub half: [f32; 3],
    pub middle: [f32; 3],
}

/// Half a side can't be less: a box needs a radius.
pub const THINNEST: f64 = 0.005;

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: P, b: P) -> P {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn length(a: P) -> f64 {
    dot(a, a).sqrt()
}
fn single(p: P) -> [f32; 3] {
    p.map(|v| v as f32)
}

fn plane([a, b, c]: [P; 3]) -> Option<Plane> {
    let n = cross(sub(b, a), sub(c, a));
    let l = length(n);
    let n = n.map(|v| v / l);
    (l > 1e-14).then(|| [n[0], n[1], n[2], -dot(n, a)])
}

/// How far `v` is outside.
fn over(p: &Plane, v: P) -> f64 {
    p[0] * v[0] + p[1] * v[1] + p[2] * v[2] + p[3]
}

fn bounds(points: &[P]) -> (P, P) {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in points {
        for a in 0..3 {
            (lo[a], hi[a]) = (lo[a].min(p[a]), hi[a].max(p[a]));
        }
    }
    (lo, hi)
}

struct Hull {
    corners: Vec<P>,
    planes: Vec<Plane>,
    /// Corner numbers, seen from outside against the clock.
    faces: Vec<[usize; 3]>,
}

/// The number of the point where `f` is largest, and the value.
fn far(points: &[P], f: impl Fn(P) -> f64) -> Option<(usize, f64)> {
    let all = points.iter().map(|p| f(*p)).enumerate();
    all.max_by(|a, b| a.1.total_cmp(&b.1))
}

/// Starts from four points, and adds the one that is farthest outside until `most` are corners or none is outside.
/// None for points in one plane.
fn hull(points: &[P], most: usize) -> Option<Hull> {
    let p = |i: usize| points[i];
    let a = far(points, |p| -p[0] - 1e-3 * p[1] - 1e-6 * p[2])?.0;
    let (b, size) = far(points, |v| length(sub(v, p(a))))?;
    let u = sub(p(b), p(a));
    let c = far(points, |v| length(cross(u, sub(v, p(a)))))?.0;
    let base = plane([p(a), p(b), p(c)])?;
    let (d, high) = far(points, |v| over(&base, v).abs())?;
    if size < 1e-9 || high < 1e-4 * size {
        return None;
    }
    let (b, c) = if over(&base, p(d)) > 0.0 {
        (c, b)
    } else {
        (b, c)
    };
    let face = |t: [usize; 3]| Some((t, plane(t.map(p))?));
    let first = [[a, b, c], [a, d, b], [b, d, c], [c, d, a]];
    let mut faces: Vec<([usize; 3], Plane)> = first.map(face).into_iter().collect::<Option<_>>()?;
    let near = 1e-9 * size;
    // Points that are corners, or can't become one without a face that has no area.
    let mut done = BTreeSet::from([a, b, c, d]);
    let mut corners = 4;
    // Of each point, how far it is outside; a hull only grows, so what is inside stays there.
    let mut open: Vec<usize> = (0..points.len()).collect();
    loop {
        let mut left = 0.0;
        let mut best = None;
        open.retain(|&i| {
            if done.contains(&i) {
                return false;
            }
            let out = faces
                .iter()
                .map(|f| over(&f.1, p(i)))
                .fold(f64::MIN, f64::max);
            if out > left {
                (left, best) = (out, Some(i));
            }
            out > near * 10.0
        });
        let Some(i) = best.filter(|_| left > near * 10.0 && corners < most) else {
            break;
        };
        done.insert(i);
        let (seen, rest): (Vec<_>, Vec<_>) =
            faces.iter().copied().partition(|f| over(&f.1, p(i)) > near);
        let edges = seen
            .iter()
            .flat_map(|([a, b, c], _)| [(*a, *b), (*b, *c), (*c, *a)]);
        let edges: BTreeSet<(usize, usize)> = edges.collect();
        let rim = edges.iter().filter(|(a, b)| !edges.contains(&(*b, *a)));
        let rim: Vec<(usize, usize)> = rim.copied().collect();
        let starts: BTreeSet<usize> = rim.iter().map(|e| e.0).collect();
        let new: Option<Vec<_>> = rim.iter().map(|&(a, b)| face([a, b, i])).collect();
        // One ring, once around.
        if let Some(new) = new.filter(|_| starts.len() == rim.len() && rim.len() >= 3) {
            faces = rest.into_iter().chain(new).collect();
            corners += 1;
        }
    }
    let used: BTreeSet<usize> = faces.iter().flat_map(|f| f.0).collect();
    let used: Vec<usize> = used.into_iter().collect();
    let corners: Vec<P> = used.iter().map(|&i| p(i)).collect();
    // One plane for faces that lie in one, the largest face's. The angle alone doesn't tell: the sides of a thin wedge
    // differ by less.
    let area = |t: &[usize; 3]| {
        let [a, b, c] = t.map(p);
        length(cross(sub(b, a), sub(c, a)))
    };
    let mut by: Vec<&([usize; 3], Plane)> = faces.iter().collect();
    by.sort_by(|a, b| area(&b.0).total_cmp(&area(&a.0)));
    let mut planes: Vec<Plane> = vec![];
    for (t, q) in by {
        let n = [q[0], q[1], q[2]];
        let same = |k: &Plane| {
            let on = t.iter().all(|&i| over(k, p(i)).abs() < 1e-4 * size);
            dot([k[0], k[1], k[2]], n) > 0.9999 && on
        };
        if !planes.iter().any(same) {
            planes.push(support(n, &corners));
        }
    }
    let number = |i: usize| used.binary_search(&i).unwrap_or_default();
    Some(Hull {
        faces: faces.iter().map(|f| f.0.map(number)).collect(),
        corners,
        planes,
    })
}

/// The plane with this normal that touches the outermost of `corners`.
fn support(n: P, corners: &[P]) -> Plane {
    let most = corners.iter().map(|v| dot(n, *v)).fold(f64::MIN, f64::max);
    [n[0], n[1], n[2], -most]
}

/// The corners of `h`, each moved so that it is `by` outside of the planes it lies on, as nearly as least squares gets it.
fn moved(h: &Hull, by: f64) -> Vec<P> {
    let one = |v: &P| {
        let mut m = [[1e-3, 0.0, 0.0], [0.0, 1e-3, 0.0], [0.0, 0.0, 1e-3]];
        let mut to = [0.0; 3];
        for p in h.planes.iter().filter(|p| over(p, *v) > -1e-4) {
            for i in 0..3 {
                to[i] += by * p[i];
                (0..3).for_each(|j| m[i][j] += p[i] * p[j]);
            }
        }
        let d = dot(m[0], cross(m[1], m[2]));
        let step = [
            dot(to, cross(m[1], m[2])),
            dot(m[0], cross(to, m[2])),
            dot(m[0], cross(m[1], to)),
        ];
        [0, 1, 2].map(|i| v[i] + step[i] / d)
    };
    h.corners.iter().map(one).collect()
}

/// The outer surface of a hull's block: its planes, cut to within two radii of its corners. The corners alone don't
/// tell it: those of a blade or a sign often lie in one plane. Empty without a volume.
pub(super) fn surface(corners: &[[f32; 3]], planes: &[[f32; 4]], radius: f32) -> Vec<Triangle> {
    let points: Vec<P> = corners.iter().map(|p| p.map(f64::from)).collect();
    let all = points.iter().flatten().copied();
    let mut numbers = all.chain(planes.iter().flatten().map(|v| f64::from(*v)));
    if planes.len() < 4 || points.is_empty() || !numbers.all(f64::is_finite) {
        return vec![];
    }
    let (lo, hi) = bounds(&points);
    // The corner of a slanted cube is 1.7 radii out.
    let r = 2.0 * f64::from(radius);
    let size = (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f64::max) + 2.0 * r;
    let mut sides: Vec<Plane> = vec![];
    let ends = (0..3).flat_map(|a| {
        let along = |s: f64| [0, 1, 2].map(|i| if i == a { s } else { 0.0 });
        let ([a1, b1, c1], [a2, b2, c2]) = (along(1.0), along(-1.0));
        [[a1, b1, c1, -hi[a] - r], [a2, b2, c2, lo[a] - r]]
    });
    for p in planes.iter().map(|p| p.map(f64::from)).chain(ends) {
        let same = |q: &Plane| {
            dot([p[0], p[1], p[2]], [q[0], q[1], q[2]]) > 0.99999
                && (p[3] - q[3]).abs() < 1e-3 * size
        };
        if !sides.iter().any(same) {
            sides.push(p);
        }
    }
    let mid = [0, 1, 2].map(|a| (lo[a] + hi[a]) / 2.0);
    let mut out = vec![];
    for (i, s) in sides.iter().enumerate() {
        let n = [s[0], s[1], s[2]];
        let least = (0..3)
            .min_by(|a, b| n[*a].abs().total_cmp(&n[*b].abs()))
            .unwrap_or(0);
        let mut e = [0.0; 3];
        e[least] = 1.0;
        let u = cross(n, e);
        let u = u.map(|v| v * 4.0 * size / length(u));
        let v = cross(n, u);
        let from = over(s, mid);
        let at = |x: f64, y: f64| [0, 1, 2].map(|a| mid[a] - from * n[a] + x * u[a] + y * v[a]);
        let mut face = vec![at(-1.0, -1.0), at(1.0, -1.0), at(1.0, 1.0), at(-1.0, 1.0)];
        for (_, cut) in sides.iter().enumerate().filter(|(k, _)| *k != i) {
            face = below(&face, cut);
        }
        let near = |a: P, b: P| length(sub(a, b)) < 1e-6 * size;
        for k in 2..face.len() {
            let t = [face[0], face[k - 1], face[k]];
            if !near(t[0], t[1]) && !near(t[1], t[2]) && !near(t[2], t[0]) {
                out.push(t.map(single));
            }
        }
    }
    out
}

/// The part of a flat outline that is inside of a plane.
fn below(face: &[P], cut: &Plane) -> Vec<P> {
    let mut out = vec![];
    for (i, a) in face.iter().enumerate() {
        let b = face[(i + 1) % face.len()];
        let (x, y) = (over(cut, *a), over(cut, b));
        if x <= 0.0 {
            out.push(*a);
        }
        if (x < 0.0 && y > 0.0) || (x > 0.0 && y < 0.0) {
            let t = x / (x - y);
            out.push([0, 1, 2].map(|k| a[k] + t * (b[k] - a[k])));
        }
    }
    out
}

/// `f` around `points`, along the axes. The error completes "the shape ...".
pub fn fit(points: &[[f32; 3]], f: Fit) -> Result<Fitted, String> {
    let points: Vec<P> = points.iter().map(|p| p.map(f64::from)).collect();
    if points.is_empty() {
        return Err("has no points".into());
    }
    if !points.iter().flatten().all(|v| v.is_finite()) {
        return Err("has a point at no finite place".into());
    }
    let (lo, hi) = bounds(&points);
    let middle = [0, 1, 2].map(|a| (lo[a] + hi[a]) / 2.0);
    let half = [0, 1, 2].map(|a| (hi[a] - lo[a]) / 2.0);
    let farthest = |d: &dyn Fn(P) -> f64| points.iter().map(|p| d(*p)).fold(0.0, f64::max);
    let pi = std::f64::consts::PI;
    match f {
        Fit::Box => {
            let half = half.map(|h| h.max(THINNEST));
            let r = (half.iter().copied().fold(f64::MAX, f64::min) / 2.0).min(0.1);
            Ok(Fitted {
                shape: Shape::Box {
                    half: half.map(|h| (h - r) as f32),
                    radius: r as f32,
                },
                outside: 0.0,
                width: (2.0 * half.iter().copied().fold(f64::MAX, f64::min)) as f32,
                volume: (8.0 * half[0] * half[1] * half[2]) as f32,
                centre: single(middle),
                half: single(half),
                middle: single(middle),
            })
        }
        Fit::Sphere => {
            // Steps of 1/n towards the farthest point end at the smallest ball.
            let mut c = middle;
            for n in 2..500 {
                let Some((i, _)) = far(&points, |p| length(sub(p, c))) else {
                    break;
                };
                c = [0, 1, 2].map(|a| c[a] + (points[i][a] - c[a]) / f64::from(n));
            }
            let round = |c: P| farthest(&|p| length(sub(p, c)));
            let c = if round(c) < round(middle) { c } else { middle };
            let r = round(c).max(THINNEST);
            Ok(Fitted {
                shape: Shape::Sphere { radius: r as f32 },
                outside: 0.0,
                width: (2.0 * r) as f32,
                volume: (4.0 / 3.0 * pi * r.powi(3)) as f32,
                centre: single(c),
                half: [r as f32; 3],
                middle: single(c),
            })
        }
        Fit::Capsule => {
            let a = (0..3)
                .max_by(|x, y| half[*x].total_cmp(&half[*y]))
                .unwrap_or(0);
            let from_line = |p: P| {
                let mut d = sub(p, middle);
                d[a] = 0.0;
                length(d)
            };
            let r = farthest(&from_line).max(THINNEST);
            // The straight part reaches as far as the round end leaves a point outside.
            let reach =
                |p: P| (p[a] - middle[a]).abs() - (r * r - from_line(p).powi(2)).max(0.0).sqrt();
            // The shortest of the game's: without a length it would have no direction.
            let long = farthest(&reach).max(0.005 / f64::from(super::UNIT));
            let end = |s: f64| {
                let mut e = middle;
                e[a] += s * long;
                single(e)
            };
            let mut half = [r; 3];
            half[a] += long;
            Ok(Fitted {
                shape: Shape::Capsule {
                    a: end(1.0),
                    b: end(-1.0),
                    radius: r as f32,
                },
                outside: 0.0,
                width: (2.0 * r) as f32,
                volume: (pi * r * r * (2.0 * long + 4.0 / 3.0 * r)) as f32,
                centre: single(middle),
                half: single(half),
                middle: single(middle),
            })
        }
        Fit::Hull { corners } => {
            let most = corners.max(4);
            let h = hull(&points, most).ok_or("is flat, so it can't be a hull; use a box")?;
            let size = 2.0 * half.iter().copied().fold(0.0, f64::max);
            let wide = |p: &Plane| h.corners.iter().map(|v| -over(p, *v)).fold(0.0, f64::max);
            let thin = h.planes.iter().map(wide).fold(f64::MAX, f64::min);
            let (r, corners, planes) = inner(&h, (thin / 4.0).min(0.05), size)
                .ok_or("is too thin for a hull; use a box")?;
            let out = |p: P| planes.iter().map(|q| over(q, p)).fold(f64::MIN, f64::max);
            let outside = farthest(&out);
            if h.corners.len() < most && outside > 0.1 * size {
                return Err(
                    "has a form the hull can't follow; use a box, or several shapes".into(),
                );
            }
            let faces: Vec<_> = h.faces.iter().map(|f| f.map(|i| h.corners[i])).collect();
            let (volume, centre) = volume(&faces);
            let (lo, hi) = bounds(&h.corners);
            Ok(Fitted {
                shape: Shape::Hull {
                    corners: corners.iter().map(|p| single(*p)).collect(),
                    planes: planes.iter().map(|p| p.map(|v| v as f32)).collect(),
                    radius: r as f32,
                },
                outside: outside as f32,
                width: thin as f32,
                volume: volume as f32,
                centre: single(centre),
                half: single([0, 1, 2].map(|a| (hi[a] - lo[a]) / 2.0)),
                middle: single([0, 1, 2].map(|a| (hi[a] + lo[a]) / 2.0)),
            })
        }
    }
}

/// The radius, the corners one radius inside of `h`, and the planes on its surface. At a sharp edge a corner moves in by
/// much more than the radius, or no place is one radius from all its planes. Then the radius is halved, from `r` on,
/// until the surface is off by less than a hundredth of the size, or the radius at a corner.
fn inner(h: &Hull, r: f64, size: f64) -> Option<(f64, Vec<P>, Vec<Plane>)> {
    let mut best: Option<(f64, f64, Hull)> = None;
    for k in 0..6 {
        let r = r / f64::from(1 << k);
        let to = moved(h, -r);
        let Some(n) = hull(&to, usize::MAX) else {
            continue;
        };
        let reach = |of: &Hull, p: &Plane| -support([p[0], p[1], p[2]], &of.corners)[3];
        let all = h.planes.iter().chain(&n.planes);
        let off = all.map(|p| (reach(&n, p) + r - reach(h, p)).abs());
        let short = h
            .corners
            .iter()
            .zip(&to)
            .map(|(a, b)| length(sub(*a, *b)) - r);
        // The corners of a crate are 0.7 radii short, and round.
        let short = short.filter(|d| *d > r).fold(0.0, f64::max);
        let off = off.fold(short, f64::max);
        if best.as_ref().is_none_or(|b| off < b.0) {
            best = Some((off, r, n));
        }
        if off < 0.01 * size {
            break;
        }
    }
    let (_, r, n) = best?;
    let out = |p: &Plane| [p[0], p[1], p[2], p[3] - r];
    Some((r, n.corners, n.planes.iter().map(out).collect()))
}

/// Of a closed surface, and the middle of the volume.
fn volume(faces: &[[P; 3]]) -> (f64, P) {
    let from = faces.first().map_or([0.0; 3], |f| f[0]);
    let (mut all, mut centre) = (0.0, [0.0; 3]);
    for f in faces {
        let [a, b, c] = f.map(|p| sub(p, from));
        let v = dot(a, cross(b, c)) / 6.0;
        all += v;
        (0..3).for_each(|i| centre[i] += v * (a[i] + b[i] + c[i]) / 4.0);
    }
    (all, [0, 1, 2].map(|i| from[i] + centre[i] / all))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(h: [f32; 3]) -> Vec<[f32; 3]> {
        let of = |i: usize| [0, 1, 2].map(|a| if i >> a & 1 == 1 { h[a] } else { -h[a] });
        (0..8).map(of).collect()
    }

    fn near(a: &[f32], b: &[f32]) {
        let same = a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4);
        assert!(same, "{a:?} {b:?}");
    }

    fn a_box(points: &[[f32; 3]]) -> ([f32; 3], f32, Fitted) {
        let f = fit(points, Fit::Box).unwrap();
        let Shape::Box { half, radius } = f.shape else {
            panic!("{f:?}")
        };
        (half, radius, f)
    }

    type Made = (Vec<[f32; 3]>, Vec<[f32; 4]>, f32, Fitted);

    fn a_hull(points: &[[f32; 3]], corners: usize) -> Result<Made, String> {
        let f = fit(points, Fit::Hull { corners })?;
        let Shape::Hull {
            corners,
            planes,
            radius,
        } = f.shape.clone()
        else {
            panic!("{f:?}")
        };
        // Corners one radius inside of the planes, and none farther out.
        for p in &planes {
            let over = |v: &[f32; 3]| p[0] * v[0] + p[1] * v[1] + p[2] * v[2] + p[3];
            let most = corners.iter().map(over).fold(f32::MIN, f32::max);
            assert!((most + radius).abs() < 1e-5, "{most} {radius}");
            assert!((p[0].hypot(p[1]).hypot(p[2]) - 1.0).abs() < 1e-5);
        }
        Ok((corners, planes, radius, f))
    }

    /// `n` points evenly on a ball.
    fn ball(n: usize) -> Vec<[f32; 3]> {
        let of = |i: usize| {
            let z = 1.0 - 2.0 * (i as f32 + 0.5) / n as f32;
            let (s, c) = (2.399_963_2 * i as f32).sin_cos();
            let r = (1.0 - z * z).sqrt();
            [r * c, r * s, z]
        };
        (0..n).map(of).collect()
    }

    #[test]
    fn a_box_keeps_its_size() {
        let mut p = cube([1.0, 0.5, 0.25]);
        let (h, r, f) = a_box(&p);
        near(&h, &[0.9, 0.4, 0.15]);
        near(&[r, f.volume, f.outside], &[0.1, 1.0, 0.0]);
        p.iter_mut().for_each(|p| p[1] += 7.0);
        assert_eq!(a_box(&p).0, h);
        near(&a_box(&p).2.centre, &[0.0, 7.0, 0.0]);
        // Half of a side of 0.02, and the least there is.
        let (h, r, _) = a_box(&cube([1.0, 0.5, 0.02]));
        near(&[h[2], r], &[0.01, 0.01]);
        let (h, r, f) = a_box(&cube([1.0, 0.5, 0.0]));
        near(&[h[2], r, f.half[2]], &[0.0025, 0.0025, 0.005]);
    }

    #[test]
    fn a_cube_is_a_hull_of_eight() {
        let mut p = cube([1.0; 3]);
        p.extend(cube([0.5; 3]));
        p.extend(cube([1.0; 3]));
        let (c, planes, r, f) = a_hull(&p, 32).unwrap();
        assert_eq!((c.len(), planes.len()), (8, 6));
        near(&[r, f.volume], &[0.05, 8.0]);
        for p in &planes {
            near(&[p[3]], &[-1.0]);
        }
        for c in &c {
            near(&c.map(f32::abs), &[0.95; 3]);
        }
        near(&f.half, &[1.0; 3]);
        near(&f.centre, &[0.0; 3]);
    }

    #[test]
    fn a_thin_hull_keeps_its_body() {
        let (c, _, r, _) = a_hull(&cube([0.6, 0.06, 0.02]), 32).unwrap();
        near(&[r], &[0.01]);
        let z: Vec<f32> = c.iter().map(|c| c[2].abs()).collect();
        near(&z, &[0.01; 8]);
    }

    /// A lens: 24 corners on a sharp rim, where the two faces meet at 11 degrees, and a flat middle.
    #[test]
    fn a_sharp_rim_stays_where_it_is() {
        let ring = |r: f32, z: f32| {
            (0..24).map(move |i| {
                let (s, c) = (std::f32::consts::TAU * i as f32 / 24.0).sin_cos();
                [r * c, r * s, z]
            })
        };
        let p: Vec<_> = ring(1.0, 0.0)
            .chain(ring(0.5, 0.05))
            .chain(ring(0.5, -0.05))
            .collect();
        let (_, planes, r, f) = a_hull(&p, 255).unwrap();
        assert!(f.outside < 0.02 && r > 0.0, "{} {r}", f.outside);
        near(&f.half, &[1.0, 1.0, 0.05]);
        // The game goes by the corners: their distance from the rim is the radius.
        let Shape::Hull { corners, .. } = &f.shape else {
            panic!("{f:?}")
        };
        let far = corners.iter().map(|c| c[0].hypot(c[1])).fold(0.0, f32::max);
        assert!(far + 2.0 * r > 0.98, "{far} {r}");
        // Nor does it reach farther than the model.
        for q in &planes {
            let over = |p: &[f32; 3]| q[0] * p[0] + q[1] * p[1] + q[2] * p[2] + q[3];
            let most = p.iter().map(over).fold(f32::MIN, f32::max);
            assert!(most > -0.02, "{most}");
        }
    }

    /// 100 long, 1 wide and 0.1 thick at one end, nothing at the other: its two faces are 0.06 degrees apart.
    #[test]
    fn a_thin_wedge_is_closed() {
        let p = [
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [100.0, 0.0, 0.0],
            [100.0, 1.0, 0.0],
            [100.0, 0.0, 0.1],
            [100.0, 1.0, 0.1],
        ];
        let (_, planes, _, f) = a_hull(&p, 32).unwrap();
        assert_eq!(planes.len(), 5);
        assert!(f.outside < 0.1, "{}", f.outside);
    }

    #[test]
    fn few_corners_leave_a_little_outside() {
        let p = ball(1000);
        let (c, _, _, f) = a_hull(&p, 32).unwrap();
        assert!(
            c.len() <= 32 && f.outside > 0.02 && f.outside < 0.15,
            "{}",
            f.outside
        );
        let more = a_hull(&p, 64).unwrap().3.outside;
        assert!(more < f.outside, "{more}");
        // Told, not refused, when the limit is why.
        assert!(a_hull(&p, 12).unwrap().3.outside > 0.2);
    }

    #[test]
    fn a_ball_and_a_capsule_hold_every_point() {
        let mut p = ball(200);
        let f = fit(&p, Fit::Sphere).unwrap();
        let Shape::Sphere { radius } = f.shape else {
            panic!("{f:?}")
        };
        assert!((radius - 1.0).abs() < 0.01, "{radius}");
        let corners = fit(&cube([1.0, 2.0, 2.0]), Fit::Sphere).unwrap();
        near(&corners.half, &[3.0; 3]);
        p.iter_mut()
            .for_each(|p| p[1] += if p[1] > 0.0 { 5.0 } else { 0.0 });
        let f = fit(&p, Fit::Capsule).unwrap();
        let Shape::Capsule { a, b, radius } = f.shape else {
            panic!("{f:?}")
        };
        let close = |v: f32, to: f32| assert!((v - to).abs() < 0.03, "{v} {to}");
        close(radius, 1.0);
        close(a[1], 5.0);
        close(b[1], 0.0);
        for p in &p {
            let on = p[1].clamp(b[1], a[1]);
            let d = (p[0] - a[0]).hypot(p[1] - on).hypot(p[2] - a[2]);
            assert!(d <= radius + 1e-5, "{d}");
        }
    }

    #[test]
    fn odd_points() {
        let hull = Fit::Hull { corners: 32 };
        let e = fit(&cube([1.0, 1.0, 0.0]), hull).unwrap_err();
        assert!(e.contains("flat") && e.contains("box"), "{e}");
        for f in [Fit::Box, Fit::Sphere, Fit::Capsule, hull] {
            assert!(fit(&[], f).is_err());
            assert!(fit(&[[0.0, f32::NAN, 0.0]; 9], f).is_err());
            // All in one place, and three points.
            let one = fit(&[[1.0, 2.0, 3.0]; 9], f);
            assert_eq!(one.is_err(), f == hull, "{one:?}");
            let three = fit(&ball(3), f);
            assert_eq!(three.is_err(), f == hull, "{three:?}");
        }
    }

    #[test]
    fn many_points_take_no_time() {
        let mut p = ball(60_000);
        p.extend(vec![[100.0, 0.0, 0.0]; 3]);
        let start = std::time::Instant::now();
        a_hull(&p, 255).unwrap();
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    }

    #[test]
    fn a_hull_is_drawn_by_its_planes() {
        let h = [1.0, 0.5, 0.1];
        let mut sides = vec![];
        for (a, h) in h.iter().enumerate() {
            for s in [1.0, -1.0] {
                let n = [0, 1, 2].map(|i| if i == a { s } else { 0.0 });
                sides.push([n[0], n[1], n[2], -h]);
            }
        }
        // All corners in the plane z = 0, as those of an ingot are.
        let t = surface(&cube([0.9, 0.4, 0.0]), &sides, 0.1);
        assert_eq!(t.len(), 12);
        for p in t.iter().flatten() {
            near(&p.map(f32::abs), &h);
        }
        // A cut corner is one more face; a plane given twice is one.
        let r = 3f32.sqrt().recip();
        sides.extend([[r, r, r, -1.4 * r], sides[0]]);
        let cut = surface(&cube([0.9, 0.4, 0.0]), &sides, 0.1);
        let inside = |p: &[f32; 3]| p[0] + p[1] + p[2] < 1.4 + 1e-4;
        assert!(cut.len() > 12 && cut.iter().flatten().all(inside));
        // Planes that leave a side open are closed near the corners.
        let open = surface(&cube([0.9, 0.4, 0.0]), &sides[1..5], 0.1);
        assert_eq!(open.len(), 12);
        assert!(surface(&cube([1.0; 3]), &sides[..3], 0.1).is_empty());
        assert!(surface(&[[f32::NAN; 3]; 8], &sides, 0.1).is_empty());
        assert!(surface(&[], &sides, 0.1).is_empty());
    }

    /// Without a length it would have no direction.
    #[test]
    fn a_capsule_around_a_ball_has_a_straight_part() {
        let ball = |i: usize| {
            let z = 1.0 - 2.0 * (i as f32 + 0.5) / 500.0;
            let (s, c) = (2.4 * i as f32).sin_cos();
            let r = (1.0 - z * z).sqrt();
            [r * c, r * s, z]
        };
        let points: Vec<_> = (0..500).map(ball).collect();
        let f = fit(&points, Fit::Capsule).unwrap();
        let Shape::Capsule { a, b, .. } = f.shape else {
            panic!("{f:?}")
        };
        let long = (0..3).map(|i| (a[i] - b[i]).abs()).sum::<f32>();
        assert!(long * crate::collision::UNIT >= 0.0099, "{long}");
    }
}
