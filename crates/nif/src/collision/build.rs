//! Makes the collision of a node from simple shapes, or gives what it has another use (Note KW). The values are those
//! most of the game's own bodies of that use have (evidence 3, 1.3 to 1.6).
use super::chunks::{self, Built, Tri};
use super::fit::{fit, Fit, Fitted, Shape, THINNEST};
use super::mopp::compile::compile;
use super::mopp::{Code, Fault, RADIUS};
use super::proof::{list_is, mesh_is, within, Found, Frame};
use super::{at, mesh, read, turned, Body, Kind, Raw, Triangle, UNIT};
use crate::arrays::shape_arrays;
use crate::blocks::{add as count, all_links, name_of, remove, Changed, Note, Refused};
use crate::extra::{encode_extra, read_extra, ExtraValue};
use crate::graph::{place, read_graph, Mat3x4, NodeGraph, IDENTITY};
use crate::header::Header;
use crate::model::read_model;
use crate::schema::{is_a, Links};
use crate::text::lossy;
use crate::write::NifDoc;

/// What the body is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    /// It stays where it is.
    Static,
    /// Physics moves it.
    Clutter,
    /// A weapon on the ground.
    Weapon,
    /// A clip moves its node: a door, a lift.
    Animated,
}

impl Use {
    fn moves(self) -> bool {
        matches!(self, Use::Clutter | Use::Weapon)
    }
}

/// What a use sets, beside mass and what follows from it.
struct Values {
    object_flags: u16,
    layer: u8,
    motion: u8,
    solver: u8,
    quality: u8,
    /// Linear and angular, at most.
    fast: [f32; 2],
}

fn values(u: Use) -> Values {
    let (layer, motion, solver, quality) = match u {
        Use::Static => (1, 5, 1, 0),
        Use::Clutter => (4, 3, 2, 4),
        Use::Weapon => (5, 3, 2, 4),
        Use::Animated => (2, 4, 2, 1),
    };
    let clip = u == Use::Animated;
    Values {
        object_flags: if clip { 137 } else { 129 },
        layer,
        motion,
        solver,
        quality,
        fast: if clip {
            [1_000_002.0; 2]
        } else {
            [104.4, 31.57]
        },
    }
}

const MASS: f32 = 10.0;

/// What a shape is fitted around.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub name: String,
    /// In the world, in game units.
    pub points: Vec<[f32; 3]>,
    /// The directions a box and a capsule lie along; right-handed.
    pub axes: [[f32; 3]; 3],
    /// By the numbers of their points; for a mesh alone.
    pub triangles: Vec<[usize; 3]>,
}

#[derive(Debug, Clone)]
pub struct Plan<'a> {
    pub node: u32,
    pub for_use: Use,
    /// With the number of each one's material. Two and more become a list, six and more with a search tree.
    pub shapes: Vec<(Fit, &'a Source, u32)>,
    /// Or their triangles as they are, all in one mesh.
    pub mesh: Vec<(&'a Source, u32)>,
    /// None: 10 for what physics moves.
    pub mass: Option<f32>,
    /// Take the node's old collision away.
    pub replace: bool,
}

fn no<T>(why: impl Into<String>) -> Result<T, Refused> {
    Err(Refused::Collision(why.into()))
}

/// Whether a place mirrors what it holds.
fn turns_over(w: &Mat3x4) -> bool {
    let [x, y, z] = [0, 1, 2].map(|r| [w[r][0], w[r][1], w[r][2]]);
    let across = [
        x[1] * y[2] - x[2] * y[1],
        x[2] * y[0] - x[0] * y[2],
        x[0] * y[1] - x[1] * y[0],
    ];
    dot(across, z) < 0.0
}

/// The render shapes at and below `node`, in the order of the file.
pub fn shapes_below(h: &Header, g: &NodeGraph, node: u32) -> Vec<u32> {
    let shapes = (0..h.sizes.len())
        .filter(|i| crate::shape_head::ShapeKind::from_name(h.kind(*i)).is_some());
    let up = |i: &u32| std::iter::successors(Some(*i), |at| g.parent.get(at).copied());
    let shapes = shapes.map(|i| i as u32);
    shapes
        .filter(|i| up(i).take(300).any(|at| at == node))
        .collect()
}

/// A render shape as a source. A skinned one is refused: its bones say where it is.
pub fn source(b: &[u8], shape: u32) -> Result<Source, Refused> {
    let h = Header::parse(b)?;
    let (m, g) = (read_model(b)?, read_graph(&h, b));
    let name = match name_of(&h, b, shape as usize) {
        n if n.is_empty() => format!("#{shape}"),
        n => lossy(&n),
    };
    let a = match shape_arrays(&h, b, &m, &g, shape, usize::MAX) {
        Ok(a) => a,
        Err(e) => return no(format!("{name} {e}")),
    };
    if a.skin.is_some() {
        return no(format!(
            "{name} is skinned: its bones place it, so a shape around it would be wrong"
        ));
    }
    let w = a.world;
    let mut s = Source::new(name, &a.positions, &[w[0], w[1], w[2]]);
    s.connect(&a.triangles, &[w[0], w[1], w[2]])?;
    Ok(s)
}

impl Source {
    /// Of points that `w` brings into the world.
    pub fn new(name: String, points: &[[f32; 3]], w: &Mat3x4) -> Source {
        let point = |p: &[f32; 3]| {
            [0, 1, 2].map(|r| w[r][0] * p[0] + w[r][1] * p[1] + w[r][2] * p[2] + w[r][3])
        };
        Source {
            name,
            points: points.iter().map(point).collect(),
            axes: axes(w),
            triangles: vec![],
        }
    }

    /// Adds the triangles between its points. `w` is what brought those into the world: a mirror turns them round.
    pub fn connect(&mut self, triangles: &[[i32; 3]], w: &Mat3x4) -> Result<(), Refused> {
        let mirror = turns_over(w);
        for t in triangles {
            let t = t.map(|i| usize::try_from(i).unwrap_or(usize::MAX));
            if t.iter().any(|i| *i >= self.points.len()) {
                return no(format!("{} has a triangle without its corners", self.name));
            }
            let [a, b, c] = t;
            self.triangles.push(if mirror { [a, c, b] } else { t });
        }
        Ok(())
    }
}

/// The directions of a place's x, y and z, without scale.
pub fn axes(m: &Mat3x4) -> [[f32; 3]; 3] {
    let mut out = [0, 1, 2].map(|c| {
        let v = [m[0][c], m[1][c], m[2][c]];
        let l = dot(v, v).sqrt();
        v.map(|v| v / l)
    });
    if !out.iter().flatten().all(|v| v.is_finite()) {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let [x, y, z] = out;
    let cross = [
        x[1] * y[2] - x[2] * y[1],
        x[2] * y[0] - x[0] * y[2],
        x[0] * y[1] - x[1] * y[0],
    ];
    if dot(cross, z) < 0.0 {
        out[2] = z.map(|v| -v);
    }
    out
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `x y z w` of three axes.
fn quaternion([x, y, z]: [[f32; 3]; 3]) -> [f32; 4] {
    // Four times the square of each; the largest is safe to divide by.
    let of = [
        1.0 + x[0] - y[1] - z[2],
        1.0 - x[0] + y[1] - z[2],
        1.0 - x[0] - y[1] + z[2],
        1.0 + x[0] + y[1] + z[2],
    ];
    let k = (0..4).max_by(|a, b| of[*a].total_cmp(&of[*b])).unwrap_or(3);
    let s = 2.0 * of[k].max(0.0).sqrt();
    let (a, b, c) = (y[2] - z[1], z[0] - x[2], x[1] - y[0]);
    let (d, e, f) = (x[1] + y[0], z[0] + x[2], y[2] + z[1]);
    let q = [
        [s * s / 4.0, d, e, a],
        [d, s * s / 4.0, f, b],
        [e, f, s * s / 4.0, c],
        [a, b, c, s * s / 4.0],
    ];
    q[k].map(|v| v / s)
}

/// One fitted shape in the space of the node, in Havok units.
struct Part {
    fitted: Fitted,
    /// Of the fitted shape, in the node's space.
    axes: [[f32; 3]; 3],
    material: u32,
    name: String,
}

impl Part {
    fn put(&self, p: [f32; 3]) -> [f32; 3] {
        [0, 1, 2].map(|i| (0..3).map(|a| self.axes[a][i] * p[a]).sum())
    }
    /// Lowest and highest corner in the node's space.
    fn bounds(&self) -> [[f32; 3]; 2] {
        let f = &self.fitted;
        let (mid, half) = match &f.shape {
            Shape::Box { .. } => {
                let reach = |i: usize| (0..3).map(|a| self.axes[a][i].abs() * f.half[a]).sum();
                (self.put(f.middle), [0, 1, 2].map(reach))
            }
            Shape::Capsule { a, b, radius } => {
                let (a, b) = (self.put(*a), self.put(*b));
                let half = |i: usize| (a[i] - b[i]).abs() / 2.0 + radius;
                (self.put(f.middle), [0, 1, 2].map(half))
            }
            Shape::Sphere { .. } | Shape::Hull { .. } => (self.put(f.middle), f.half),
        };
        [
            [0, 1, 2].map(|i| mid[i] - half[i]),
            [0, 1, 2].map(|i| mid[i] + half[i]),
        ]
    }
    /// Without a place of its own in its block.
    fn needs_place(&self) -> bool {
        matches!(self.fitted.shape, Shape::Box { .. } | Shape::Sphere { .. })
    }
    fn block(&self) -> (&'static [u8], Vec<u8>) {
        let mut d = self.material.to_le_bytes().to_vec();
        let floats = |d: &mut Vec<u8>, v: &[f32]| v.iter().for_each(|v| d.extend(v.to_le_bytes()));
        match &self.fitted.shape {
            Shape::Box { half, radius } => {
                floats(&mut d, &[*radius]);
                d.extend([0; 8]);
                floats(&mut d, half);
                floats(&mut d, &[0.0]);
                (b"bhkBoxShape", d)
            }
            Shape::Sphere { radius } => {
                floats(&mut d, &[*radius]);
                (b"bhkSphereShape", d)
            }
            Shape::Capsule { a, b, radius } => {
                floats(&mut d, &[*radius]);
                d.extend([0; 8]);
                for p in [a, b] {
                    floats(&mut d, &self.put(*p));
                    floats(&mut d, &[*radius]);
                }
                (b"bhkCapsuleShape", d)
            }
            Shape::Hull {
                corners,
                planes,
                radius,
            } => {
                floats(&mut d, &[*radius]);
                d.extend(PROPERTY.repeat(2));
                d.extend((corners.len() as u32).to_le_bytes());
                corners
                    .iter()
                    .for_each(|c| floats(&mut d, &[c[0], c[1], c[2], 0.0]));
                d.extend((planes.len() as u32).to_le_bytes());
                planes.iter().for_each(|p| floats(&mut d, p));
                (b"bhkConvexVerticesShape", d)
            }
        }
    }
    fn told(&self) -> String {
        let f = &self.fitted;
        let units = |v: f32| format!("{:.1}", v * UNIT);
        let sides = || f.half.map(|h| units(2.0 * h)).join(" x ");
        let out = units(f.outside);
        let size = match &f.shape {
            Shape::Box { .. } => format!("a box of {}", sides()),
            Shape::Sphere { radius } => format!("a sphere of radius {}", units(*radius)),
            Shape::Capsule { a, b, radius } => {
                let d = [0, 1, 2].map(|i| a[i] - b[i]);
                let long = units(dot(d, d).sqrt() + 2.0 * radius);
                format!("a capsule, {long} long with radius {}", units(*radius))
            }
            Shape::Hull { corners, .. } => {
                let more = match f.outside * UNIT >= 0.05 {
                    true => format!("; the model sticks out {out} at most, less with more corners"),
                    false => String::new(),
                };
                format!("a hull of {} corners, {}{more}", corners.len(), sides())
            }
        };
        let least = THINNEST as f32 * 1.0001;
        let thin = match &f.shape {
            Shape::Box { .. } if f.half.iter().any(|h| *h <= least) => {
                format!(
                    " (the thinnest side a box can have is {})",
                    units(2.0 * THINNEST as f32)
                )
            }
            _ => String::new(),
        };
        format!("{}: {size}{thin}, in game units", self.name)
    }
}

/// An empty array of Havok's.
pub(super) const PROPERTY: [u8; 12] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x80];

/// Mass, tensor, centre and how deep things may sink in.
struct Weight {
    mass: f32,
    tensor: [f32; 3],
    centre: [f32; 3],
    depth: f32,
}

impl Weight {
    /// `half` are half the sides of the bounds, `width` the smallest side of a shape.
    fn of(u: Use, mass: Option<f32>, half: [f32; 3], width: f32, centre: [f32; 3]) -> Weight {
        if !u.moves() {
            return Weight {
                mass: 0.0,
                tensor: [0.0; 3],
                centre: [0.0; 3],
                depth: if u == Use::Static { 0.1 } else { 0.15 },
            };
        }
        let mass = mass.unwrap_or(MASS);
        // A solid box, 0.1 larger on each side: so are most of the game's, and small things turn less wildly.
        let s = half.map(|h| (h + 0.1) * (h + 0.1));
        let two = |a: usize, b: usize| mass / 3.0 * (s[a] + s[b]);
        Weight {
            mass,
            tensor: [two(1, 2), two(0, 2), two(0, 1)],
            centre,
            depth: width / 3.0,
        }
    }

    fn finite(self) -> Result<Weight, Refused> {
        let all = [&self.tensor[..], &self.centre, &[self.mass, self.depth]];
        match all.concat().iter().all(|v| v.is_finite()) {
            true => Ok(self),
            false => no("its shape or its mass is too large to have an inertia"),
        }
    }
}

/// The numbers of `Weight` and `Values` by their place in the block.
fn numbers(v: &Values, w: &Weight) -> Vec<(usize, &'static str, f32)> {
    vec![
        (at::TENSOR, "inertia x", w.tensor[0]),
        (at::TENSOR + 20, "inertia y", w.tensor[1]),
        (at::TENSOR + 40, "inertia z", w.tensor[2]),
        (at::CENTRE, "centre x", w.centre[0]),
        (at::CENTRE + 4, "centre y", w.centre[1]),
        (at::CENTRE + 8, "centre z", w.centre[2]),
        (at::MASS, "mass", w.mass),
        (at::FAST, "greatest speed", v.fast[0]),
        (at::FAST + 4, "greatest turning speed", v.fast[1]),
        (at::DEPTH, "penetration depth", w.depth),
    ]
}

fn bytes(v: &Values) -> [(usize, &'static str, u8); 5] {
    [
        (at::LAYER, "layer", v.layer),
        (at::LAYER_AGAIN, "layer in the body", v.layer),
        (at::MOTION, "motion", v.motion),
        (at::SOLVER, "solver deactivation", v.solver),
        (at::QUALITY, "quality", v.quality),
    ]
}

/// A whole rigid body without constraints.
fn body(shape: u32, v: &Values, w: &Weight, translation: [f32; 3], rotation: [f32; 4]) -> Vec<u8> {
    let mut d = vec![0u8; at::END];
    let mut put = |at: usize, b: &[u8]| d[at..at + b.len()].copy_from_slice(b);
    put(at::SHAPE, &shape.to_le_bytes());
    put(12, &[1]); // broad phase: a thing
    put(16, &PROPERTY);
    // Twice: what a contact does, and how often it is told: never.
    put(28, &[1, 0, 0xFF, 0xFF]);
    put(48, &[1, 0, 0xFF, 0xFF]);
    let floats = [
        (at::DAMPING, 0.099_609_375),
        (at::DAMPING + 4, 0.049_804_688),
        (192, 1.0), // time
        (196, 1.0), // gravity
        (at::FRICTION, 0.5),
        (at::RESTITUTION, 0.4),
    ];
    let places = translation.into_iter().chain([0.0]).chain(rotation);
    let places = places
        .enumerate()
        .map(|(i, v)| (at::TRANSLATION + 4 * i, v));
    let rest = numbers(v, w).into_iter().map(|(at, _, v)| (at, v));
    for (at, v) in floats.into_iter().chain(places).chain(rest) {
        put(at, &v.to_le_bytes());
    }
    for (at, _, v) in bytes(v) {
        put(at, &[v]);
    }
    put(225, &[1]); // deactivator
    put(230, &[3]); // shape keys in a contact point
    d
}

/// The node's collision object, and all that must hold before anything is changed on it.
fn checked(h: &Header, b: &[u8], all: &[Links], node: u32) -> Result<Option<Old>, Refused> {
    if h.bsver != 100 {
        return Err(Refused::Le);
    }
    let n = node as usize;
    if n >= all.len() {
        return Err(Refused::NoBlock(node));
    }
    if !is_a(h.kind(n), "NiNode") {
        return no(format!(
            "block {n} is a {}: collision goes on a node",
            lossy(h.kind(n))
        ));
    }
    let object = all[n].refs.iter().find(|r| r.field == "Collision Object");
    let Some(object) = object.and_then(|r| usize::try_from(r.to).ok()) else {
        return Ok(None);
    };
    let owner = || lossy(&name_of(h, b, n));
    let kind = h.kind(object);
    if kind != b"bhkCollisionObject" {
        let kind = lossy(kind);
        return no(format!(
            "block {object}, a {kind}, is the collision of {}: only a plain one can be changed",
            owner()
        ));
    }
    let body = all[object].refs.iter().find(|r| r.field == "Body");
    let body = body.and_then(|r| usize::try_from(r.to).ok());
    let Some(body) = body.filter(|i| is_a(h.kind(*i), "bhkRigidBody")) else {
        return no(format!(
            "block {object}, the collision of {}, has no rigid body",
            owner()
        ));
    };
    let holds = |i: usize| all[i].refs.iter().any(|r| r.to == body as i32);
    let own = all[body]
        .refs
        .iter()
        .find(|r| r.field == "Constraints" && r.to >= 0);
    let other = (0..all.len()).find(|&i| i != object && holds(i));
    if let Some(i) = own.map(|r| r.to as usize).or(other) {
        let kind = lossy(h.kind(i));
        return no(format!(
            "block {i}, a {kind}, belongs to the collision of {}",
            owner()
        ));
    }
    Ok(Some(Old { object, body }))
}

struct Old {
    object: usize,
    body: usize,
}

/// `b`, an SE file, with a body of `p.shapes` on the node.
pub fn add(b: &[u8], p: &Plan) -> Result<Changed, Refused> {
    let h = Header::parse(b)?;
    let all = all_links(&h, b, false)?;
    let old = checked(&h, b, &all, p.node)?;
    if let Some(old) = old.as_ref().filter(|_| !p.replace) {
        let name = lossy(&name_of(&h, b, p.node as usize));
        return no(format!(
            "{name} has collision already, block {}; --replace replaces it",
            old.object
        ));
    }
    match (p.shapes.len(), p.mesh.len()) {
        (0, 0) => return no("there is no shape to make"),
        (0, _) if p.for_use.moves() => {
            return no("a mesh shape can't be moved by physics: none of the game's is; use a box, a capsule or a hull")
        }
        (0..=MOST_SHAPES, 0) | (0, _) => {}
        (n, 0) => {
            return too_many(n);
        }
        _ => return no("a mesh stands alone: the game's have no other shape beside it"),
    }
    mass_fits(p.for_use, p.mass)?;
    let g = read_graph(&h, b);
    let up = std::iter::successors(Some(p.node), |at| g.parent.get(at).copied());
    for i in up.take(300) {
        let sizes = g
            .local
            .get(&i)
            .map(|m| [0, 1, 2].map(|c| (0..3).map(|r| m[r][c] * m[r][c]).sum::<f32>().sqrt()));
        if !sizes.is_some_and(|s| s.iter().all(|s| (s - 1.0).abs() < 1e-3)) {
            let name = lossy(&name_of(&h, b, i as usize));
            return no(format!("{name} has a scale other than 1, and no collision of the game's is below such a node"));
        }
    }
    let node = place(&g, &h, b, p.node).ok_or(Refused::NoBlock(p.node))?;
    if turns_over(&node) {
        let name = lossy(&name_of(&h, b, p.node as usize));
        return no(format!("{name} is mirrored, and a body can't be"));
    }
    let mut doc = NifDoc::open(b)?;
    let mut added = vec![];
    let mut append = |kind: &[u8], d: Vec<u8>| -> Result<u32, Refused> {
        let i = doc.append(kind, d)?;
        added.push((i, lossy(kind)));
        Ok(i)
    };
    let v = values(p.for_use);
    let root = h.roots(b)?.first().copied().unwrap_or(0);
    let made = match p.mesh.is_empty() {
        true => fitted(p, &node, &mut append)?,
        false => whole_mesh(p, &node, (root, v.layer), &mut append)?,
    };
    let Made {
        shape,
        weight: w,
        kind,
        at,
        turn,
        ..
    } = made;
    let body_is = body(shape, &v, &w, at, turn);
    let body = append(kind, body_is.clone())?;
    let mut d = p.node.to_le_bytes().to_vec();
    d.extend(v.object_flags.to_le_bytes());
    d.extend(body.to_le_bytes());
    let object = append(b"bhkCollisionObject", d)?;
    let slot = all[p.node as usize]
        .refs
        .iter()
        .find(|r| r.field == "Collision Object");
    let slot = slot.ok_or(Refused::NoBlock(p.node))?.at;
    doc.patch(p.node, slot, &object.to_le_bytes())?;

    let mut notes: Vec<Note> = made.told.into_iter().map(Note::Told).collect();
    if p.for_use.moves() {
        notes.push(Note::Told(format!("mass {}", w.mass)));
    }
    let mut out = Changed {
        bytes: doc.bytes(),
        removed: vec![],
        added,
        notes: vec![],
    };
    if let Some(old) = old {
        let cut = remove(&out.bytes, old.object as u32)?;
        let shift = |i: u32| i - cut.removed.iter().filter(|r| r.0 < i).count() as u32;
        out.added.iter_mut().for_each(|a| a.0 = shift(a.0));
        (out.bytes, out.removed) = (cut.bytes, cut.removed);
    }
    flags((&h, b), &mut out, (p.node, p.for_use), &mut notes)?;
    // Read back from what will be written.
    let object = out.added.iter().find(|a| a.1 == "bhkCollisionObject");
    let object = object.map_or(u32::MAX, |a| a.0);
    let frame = Frame {
        node: p.node - out.removed.iter().filter(|r| r.0 < p.node).count() as u32,
        object,
        object_flags: v.object_flags,
        body: &body_is,
    };
    match &made.check {
        Check::None => {}
        Check::List(n) => notes.push(proven(list_is(&out.bytes, &frame, *n))?),
        Check::Mesh(tris, built) => {
            notes.push(proven(mesh_is(&out.bytes, &frame, tris, built))?);
        }
    }
    out.notes = notes;
    Ok(out)
}

/// What is told of a proof. Without one nothing is written.
fn proven(found: Result<Found, Fault>) -> Result<Note, Refused> {
    let Found { dropped, depth } = match found {
        Ok(f) => f,
        Err(e) => {
            return no(format!(
                "what was made is wrong, so nothing is written: {e}"
            ))
        }
    };
    let left = match dropped {
        0 => String::new(),
        1 => "; 1 triangle without an area is left out".into(),
        n => format!("; {n} triangles without an area are left out"),
    };
    Ok(Note::Told(format!(
        "proven: read back, everything is there, and the search tree, {depth} deep, finds all of it{left}"
    )))
}

/// The most shapes in a list; the game's longest has 59.
pub const MOST_SHAPES: usize = 255;

pub fn too_many<T>(n: usize) -> Result<T, Refused> {
    no(format!(
        "{n} shapes are more than the {MOST_SHAPES} a list can have here; use a mesh"
    ))
}

/// The shape of a new body, and what follows from it.
struct Made {
    shape: u32,
    weight: Weight,
    kind: &'static [u8],
    /// Of the body.
    at: [f32; 3],
    turn: [f32; 4],
    told: Vec<String>,
    check: Check,
}

/// What has to be found in the written bytes.
enum Check {
    None,
    /// So many shapes.
    List(usize),
    /// These triangles, and what was made of them.
    Mesh(Vec<Tri>, Built),
}

type Append<'a> = &'a mut dyn FnMut(&[u8], Vec<u8>) -> Result<u32, Refused>;

/// The block of a search tree over `shape`.
pub(super) fn tree(shape: u32, code: &Code) -> Vec<u8> {
    let mut d = shape.to_le_bytes().to_vec();
    d.extend([0; 12]);
    d.extend(1.0f32.to_le_bytes());
    d.extend((code.bytes.len() as u32).to_le_bytes());
    let [x, y, z] = code.origin;
    for v in [x, y, z, code.w] {
        d.extend(v.to_le_bytes());
    }
    d.push(1); // built without parts for each chunk, as all of the game's
    d.extend(&code.bytes);
    d
}

/// From the node, in Havok units. The engine is thought to keep places as numbers of 24 bits, whose steps come near the
/// radius from about here on.
const FARTHEST: f32 = 10_000.0;

fn too_far(keyed: &[(u32, Triangle)]) -> Option<String> {
    let mut all = keyed.iter().flat_map(|t| t.1).flatten();
    all.any(|v| v.abs() > FARTHEST).then(|| {
        format!(
            "reaches more than {} game units from the node, where the numbers of a search tree are too coarse",
            FARTHEST * UNIT
        )
    })
}

/// What of a mesh's size or place no mesh of the game has: theirs are 0.063 to 244.5 units long, and end at most 251 from
/// the node.
fn odd_size(keyed: &[(u32, Triangle)]) -> Option<String> {
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in keyed.iter().flat_map(|t| t.1) {
        for a in 0..3 {
            (lo[a], hi[a]) = (lo[a].min(p[a]), hi[a].max(p[a]));
        }
    }
    let long = (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f32::max);
    let far = lo.iter().chain(&hi).fold(0.0f32, |m, v| m.max(v.abs()));
    let what = match (long, far) {
        (l, _) if l < 0.063 => format!("it is {:.1} game units long, smaller", l * UNIT),
        (l, _) if l > 245.0 => format!("it is {:.0} game units long, larger", l * UNIT),
        (_, f) if f > 252.0 => format!(
            "it reaches {:.0} game units from the node, farther",
            f * UNIT
        ),
        _ => return None,
    };
    Some(what + " than any mesh in the game's collision, so try it there")
}

/// The triangles of all sources as one compressed mesh.
fn whole_mesh(
    p: &Plan,
    node: &Mat3x4,
    (root, layer): (i32, u8),
    append: Append,
) -> Result<Made, Refused> {
    let back = into(node);
    let mut tris = vec![];
    for (s, material) in &p.mesh {
        let points: Vec<[f32; 3]> = s.points.iter().map(|v| back(*v)).collect();
        if !points.as_flattened().iter().all(|v| v.is_finite()) {
            return no(format!("{} has a corner that is no number", s.name));
        }
        tris.extend(s.triangles.iter().map(|t| Tri {
            corners: t.map(|i| points[i]),
            material: *material,
        }));
    }
    let names: Vec<&str> = p.mesh.iter().take(5).map(|s| &*s.0.name).collect();
    let more = if p.mesh.len() > 5 { ", ..." } else { "" };
    let name = names.join(", ") + more;
    let bad = |e: String| Refused::Collision(format!("{name}: {e}"));
    let built = chunks::build(&tris, layer).map_err(bad)?;
    let read = mesh::triangles(&built.data, usize::MAX).map_err(bad)?;
    let keyed = read.unwrap_or_default();
    let keyed: Vec<(u32, Triangle)> = keyed.iter().map(|t| (t.key, t.corners)).collect();
    if let Some(why) = too_far(&keyed) {
        return Err(bad(format!("it {why}")));
    }
    let code = compile(&keyed).map_err(bad)?;
    let kb = (built.data.len() + code.bytes.len()).div_ceil(1024);
    let some = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
    let mut told = vec![format!(
        "{name}: a mesh of {} in {}, {kb} KB",
        some(keyed.len(), "triangle"),
        some(built.chunks, "chunk")
    )];
    told.extend(odd_size(&keyed));
    let data = append(b"bhkCompressedMeshShapeData", built.data.clone())?;
    let mut d = root.to_le_bytes().to_vec();
    d.extend([0; 4]);
    for v in [RADIUS, 0.0, 1.0, 1.0, 1.0, 0.0, RADIUS, 1.0, 1.0, 1.0, 0.0] {
        d.extend(v.to_le_bytes());
    }
    d.extend(data.to_le_bytes());
    let shape = append(b"bhkCompressedMeshShape", d)?;
    Ok(Made {
        shape: append(b"bhkMoppBvTreeShape", tree(shape, &code))?,
        weight: Weight::of(p.for_use, None, [0.0; 3], 0.0, [0.0; 3]),
        kind: b"bhkRigidBody",
        at: [0.0; 3],
        turn: [0.0, 0.0, 0.0, 1.0],
        told,
        check: Check::Mesh(tris, built),
    })
}

/// One simple shape, or a list of them.
fn fitted(p: &Plan, node: &Mat3x4, append: Append) -> Result<Made, Refused> {
    let parts = p.shapes.iter();
    let parts = parts.map(|(f, s, material)| part(node, *f, s, *material));
    let parts: Vec<Part> = parts.collect::<Result<_, _>>()?;
    let mut refs = vec![];
    for part in &parts {
        let (kind, d) = part.block();
        let mut i = append(kind, d)?;
        if parts.len() > 1 && part.needs_place() {
            let mut d = i.to_le_bytes().to_vec();
            d.extend(part.material.to_le_bytes());
            let r = match part.fitted.shape {
                Shape::Box { radius, .. } | Shape::Sphere { radius } => radius,
                _ => 0.0,
            };
            d.extend(r.to_le_bytes());
            d.extend([0; 8]);
            let [x, y, z] = part.axes;
            for row in [x, y, z, part.put(part.fitted.centre)] {
                // The fourth numbers are 0 in all of the game's.
                row.iter()
                    .chain(&[0.0])
                    .for_each(|v| d.extend(v.to_le_bytes()));
            }
            i = append(b"bhkConvexTransformShape", d)?;
        }
        refs.push(i);
    }
    let alone = parts.len() == 1;
    let shape = match alone {
        true => refs[0],
        false => {
            let mut d = (refs.len() as u32).to_le_bytes().to_vec();
            refs.iter().for_each(|i| d.extend(i.to_le_bytes()));
            // Most of the game's lists have that of their first shape too.
            d.extend(parts[0].material.to_le_bytes());
            d.extend(PROPERTY.repeat(2));
            let long = parts.len() > 5;
            // An empty filter for each, as in all 405 lists of the game.
            d.extend((parts.len() as u32).to_le_bytes());
            d.extend(vec![0; 4 * parts.len()]);
            let list = append(b"bhkListShape", d)?;
            match long {
                false => list,
                true => {
                    // The compiler looks at x, y and z alone, so these reach as far as the shapes.
                    let ends = parts.iter().map(|p| {
                        let [lo, hi] = match &p.fitted.shape {
                            // The corners that are written, which aren't quite the model's.
                            Shape::Hull {
                                corners, radius, ..
                            } => within(corners, *radius),
                            _ => p.bounds(),
                        };
                        [lo, hi, lo]
                    });
                    let keyed: Vec<(u32, Triangle)> = (0..).zip(ends).collect();
                    if let Some(why) = too_far(&keyed) {
                        return no(format!("the list {why}"));
                    }
                    let code = compile(&keyed).map_err(Refused::Collision)?;
                    append(b"bhkMoppBvTreeShape", tree(list, &code))?
                }
            }
        }
    };
    let placed = alone && parts[0].needs_place();
    let width = parts
        .iter()
        .map(|x| x.fitted.width)
        .fold(f32::MAX, f32::min);
    let (half, centre) = match placed {
        // The body is where the shape is.
        true => (parts[0].fitted.half, [0.0; 3]),
        false => {
            let mut ends = parts[0].bounds();
            for b in parts.iter().map(Part::bounds) {
                for i in 0..3 {
                    ends[0][i] = ends[0][i].min(b[0][i]);
                    ends[1][i] = ends[1][i].max(b[1][i]);
                }
            }
            let whole: f32 = parts.iter().map(|x| x.fitted.volume).sum();
            let mean = |i: usize| {
                parts
                    .iter()
                    .map(|x| x.put(x.fitted.centre)[i] * x.fitted.volume / whole)
                    .sum()
            };
            (
                [0, 1, 2].map(|i| (ends[1][i] - ends[0][i]) / 2.0),
                [0, 1, 2].map(mean),
            )
        }
    };
    let w = Weight::of(p.for_use, p.mass, half, width, centre).finite()?;
    let (kind, at, turn): (&'static [u8], _, _) = match placed {
        true => (
            b"bhkRigidBodyT",
            parts[0].put(parts[0].fitted.centre),
            quaternion(parts[0].axes),
        ),
        false => (b"bhkRigidBody", [0.0; 3], [0.0, 0.0, 0.0, 1.0]),
    };
    let told = parts.iter().map(Part::told).collect();
    let check = match parts.len() {
        0..=5 => Check::None,
        n => Check::List(n),
    };
    Ok(Made {
        shape,
        weight: w,
        kind,
        at,
        turn,
        told,
        check,
    })
}

/// From the world into the space of a node without a scale, in Havok units: its rows are the way back.
fn into(node: &Mat3x4) -> impl Fn([f32; 3]) -> [f32; 3] + '_ {
    |v| {
        let v = [0, 1, 2].map(|i| v[i] - node[i][3]);
        [0, 1, 2].map(|c| (0..3).map(|r| node[r][c] * v[r]).sum::<f32>() / UNIT)
    }
}

fn mass_fits(u: Use, mass: Option<f32>) -> Result<(), Refused> {
    match mass {
        Some(_) if !u.moves() => no("a mass is only for what physics moves: clutter and weapon"),
        Some(m) if !(m.is_finite() && m > 0.0) => no(format!("a mass of {m} isn't more than 0")),
        _ => Ok(()),
    }
}

fn part(node: &Mat3x4, f: Fit, s: &Source, material: u32) -> Result<Part, Refused> {
    // Into the space of the node, which has no scale: its rows are the way back.
    let back = |v: [f32; 3]| [0, 1, 2].map(|c| (0..3).map(|r| node[r][c] * v[r]).sum::<f32>());
    let lies = matches!(f, Fit::Box | Fit::Capsule);
    let axes = match lies {
        true => s.axes.map(back),
        false => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    };
    let point = |p: &[f32; 3]| {
        let p = back([0, 1, 2].map(|i| p[i] - node[i][3]));
        axes.map(|a| dot(a, p) / UNIT)
    };
    let points: Vec<[f32; 3]> = s.points.iter().map(point).collect();
    let fitted = match fit(&points, f) {
        Ok(f) => f,
        Err(e) => return no(format!("{} {e}", s.name)),
    };
    Ok(Part {
        fitted,
        axes,
        material,
        name: s.name.clone(),
    })
}

/// What BSXFlags follows (evidence 3, 6).
struct Counted {
    objects: usize,
    moving: bool,
    constraint: bool,
    skeleton: bool,
}

fn counted(h: &Header, b: &[u8]) -> Counted {
    let any = |k: &str| (0..h.sizes.len()).any(|i| is_a(h.kind(i), k));
    Counted {
        objects: (0..h.sizes.len())
            .filter(|i| is_a(h.kind(*i), "bhkNiCollisionObject"))
            .count(),
        moving: read(h, b).iter().any(|x| x.kind == Kind::Physics),
        constraint: any("bhkConstraint"),
        skeleton: any("bhkBlendCollisionObject"),
    }
}

/// Sets the BSXFlags of the root to what the game's own files have, as far as the node's collision changed it.
fn flags(
    old: (&Header, &[u8]),
    out: &mut Changed,
    // The node by its old number.
    (node, u): (u32, Use),
    notes: &mut Vec<Note>,
) -> Result<(), Refused> {
    let h = Header::parse(&out.bytes)?;
    let (was, now) = (counted(old.0, old.1), counted(&h, &out.bytes));
    let at_root = old
        .0
        .roots(old.1)?
        .first()
        .is_none_or(|r| *r as u32 == node);
    let root = h.roots(&out.bytes)?.first().copied().unwrap_or(0) as u32;
    let all = all_links(&h, &out.bytes, false)?;
    let list = all.get(root as usize).ok_or(Refused::NoBlock(root))?;
    let extra = list.refs.iter().filter(|r| r.field == "Extra Data List");
    let mut extra = extra.filter_map(|r| usize::try_from(r.to).ok());
    let bsx = extra.find(|i| h.kind(*i) == b"BSXFlags");
    let stored = match bsx {
        Some(i) => match read_extra(&h, &out.bytes, i)?.value {
            Some(ExtraValue::Bsx(v)) => v,
            _ => 0,
        },
        None => 0,
    };
    const COMPLEX: u32 = 1 << 3;
    const DYNAMIC: u32 = 1 << 6;
    const ARTICULATED: u32 = 1 << 7;
    let mut v = stored | 1 << 1; // Havok
    if !now.skeleton {
        if u.moves() {
            v |= DYNAMIC;
        } else if was.moving && !now.moving {
            v &= !DYNAMIC;
        }
        // Without the block nothing was ever counted.
        let before = if bsx.is_some() { was.objects } else { 0 };
        match (before, now.objects) {
            (a, b) if a == b => {}
            (_, 1) => v |= ARTICULATED | if at_root { 0 } else { COMPLEX },
            (_, _) => {
                v |= COMPLEX;
                if before == 1 && !now.constraint {
                    v &= !ARTICULATED;
                }
            }
        }
    }
    if v == stored && bsx.is_some() {
        return Ok(());
    }
    let mut doc = NifDoc::open(&out.bytes)?;
    match bsx {
        Some(i) => {
            doc.patch(i as u32, 4, &v.to_le_bytes())?;
            notes.push(Note::Told(format!("BSXFlags {stored} is {v} now")));
        }
        None => {
            let name = doc.string(b"BSX")?;
            let (kind, d) = encode_extra(name, &ExtraValue::Bsx(v), -1);
            let i = doc.append(kind.as_bytes(), d)?;
            let l = list.lists.iter().find(|l| l.field == "Extra Data List");
            let l = l.ok_or(Refused::NoBlock(root))?;
            let mut d = doc.block(root).to_vec();
            d.splice(l.end..l.end, i.to_le_bytes());
            count(&mut d, l.count_at, 1);
            doc.set_block(root, d);
            out.added.push((i, kind.into()));
            notes.push(Note::Told(format!("the root has BSXFlags {v} now")));
        }
    }
    out.bytes = doc.bytes();
    Ok(())
}

/// The collision a node has, with the values of another use; its shapes stay.
pub fn change_use(b: &[u8], node: u32, u: Use, mass: Option<f32>) -> Result<Changed, Refused> {
    let h = Header::parse(b)?;
    let all = all_links(&h, b, false)?;
    let Some(old) = checked(&h, b, &all, node)? else {
        let name = lossy(&name_of(&h, b, node as usize));
        return no(format!("{name} has no collision yet; name a shape for it"));
    };
    mass_fits(u, mass)?;
    let bodies = read(&h, b);
    let has = bodies.iter().find(|x| x.object as usize == old.object);
    let Some(has) = has else {
        return no(format!("block {} can't be read", old.body));
    };
    let mut doc = NifDoc::open(b)?;
    let mut told = vec![];
    let v = values(u);
    let own = Raw(doc.block(old.body as u32));
    let short = || Refused::Collision(format!("block {} can't be read", old.body));
    let mut patches: Vec<(u32, usize, Vec<u8>)> = vec![];
    // The materials of a mesh repeat the layer.
    let meshes = below(&h, &all, own.i32(at::SHAPE).ok_or_else(short)?);
    if u.moves() && !meshes.is_empty() {
        return no("a mesh shape can't be moved by physics: none of the game's is; give it a box, a capsule or a hull");
    }
    for data in meshes {
        let d = doc.block(data);
        for at in mesh::layers(d).map_err(|e| Refused::Collision(format!("block {data}: {e}")))? {
            if d[at] != v.layer {
                patches.push((data, at, vec![v.layer]));
            }
        }
    }
    if !patches.is_empty() {
        told.push(format!(
            "the layer of the mesh's materials is {} now",
            v.layer
        ));
    }
    let mut weight = match u.moves() && !has.left_out.is_empty() {
        true => {
            return no(format!(
                "its shape can't be measured: {}",
                has.left_out.join(", ")
            ))
        }
        false => measured(&own, h.kind(old.body), has, u, mass).ok_or_else(short)?,
    };
    // What physics moves already keeps its own, unless a mass is asked for.
    if has.kind == Kind::Physics && u.moves() && mass.is_none() {
        let one = |at: usize| own.f32s::<1>(at).map(|v| v[0]);
        let three = |at: [usize; 3]| Some([one(at[0])?, one(at[1])?, one(at[2])?]);
        let t = at::TENSOR;
        weight = Weight {
            mass: one(at::MASS).ok_or_else(short)?,
            tensor: three([t, t + 20, t + 40]).ok_or_else(short)?,
            centre: own.f32s(at::CENTRE).ok_or_else(short)?,
            depth: one(at::DEPTH).ok_or_else(short)?,
        };
    }
    let weight = weight.finite()?;
    for (at, name, to) in bytes(&v) {
        let was = own.bytes::<1>(at).ok_or_else(short)?[0];
        if was != to {
            told.push(format!("{name} {was} is {to} now"));
            patches.push((old.body as u32, at, vec![to]));
        }
    }
    for (at, name, to) in numbers(&v, &weight) {
        let was = own.f32s::<1>(at).ok_or_else(short)?[0];
        if was != to {
            told.push(format!("{name} {was} is {to} now"));
            patches.push((old.body as u32, at, to.to_le_bytes().to_vec()));
        }
    }
    let was = Raw(doc.block(old.object as u32))
        .bytes(4)
        .map(u16::from_le_bytes);
    if let Some(was) = was.filter(|w| *w != v.object_flags) {
        told.push(format!(
            "the flags of the collision object {was} are {} now",
            v.object_flags
        ));
        patches.push((old.object as u32, 4, v.object_flags.to_le_bytes().to_vec()));
    }
    for (block, at, d) in patches {
        doc.patch(block, at, &d)?;
    }
    let mut out = Changed {
        bytes: doc.bytes(),
        ..Changed::default()
    };
    let mut notes = told.into_iter().map(Note::Told).collect();
    flags((&h, b), &mut out, (node, u), &mut notes)?;
    out.notes = notes;
    Ok(out)
}

/// The data blocks of the meshes in a shape.
fn below(h: &Header, all: &[Links], shape: i32) -> Vec<u32> {
    let from = usize::try_from(shape).ok();
    let seen = crate::blocks::reached(all, from, |r| r.to);
    let data = |i: &usize| seen[*i] && h.kind(*i) == b"bhkCompressedMeshShapeData";
    (0..all.len()).filter(data).map(|i| i as u32).collect()
}

/// From the bounds of what is there, in the space of the body.
fn measured(own: &Raw, kind: &[u8], has: &Body, u: Use, mass: Option<f32>) -> Option<Weight> {
    let m = match kind == b"bhkRigidBodyT" {
        true => turned(own.f32s(at::ROTATION)?, own.f32s(at::TRANSLATION)?),
        false => IDENTITY,
    };
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in has.solids.iter().flat_map(|s| &s.triangles).flatten() {
        let p = [0, 1, 2].map(|i| p[i] / UNIT - m[i][3]);
        for a in 0..3 {
            let v = (0..3).map(|r| m[r][a] * p[r]).sum::<f32>();
            (lo[a], hi[a]) = (lo[a].min(v), hi[a].max(v));
        }
    }
    if lo[0] > hi[0] {
        // Nothing to measure, and nothing that needs it.
        return (!u.moves()).then(|| Weight::of(u, mass, [0.0; 3], 0.0, [0.0; 3]));
    }
    let half = [0, 1, 2].map(|a| (hi[a] - lo[a]) / 2.0);
    let centre = [0, 1, 2].map(|a| (hi[a] + lo[a]) / 2.0);
    let width = 2.0 * half.iter().copied().fold(f32::MAX, f32::min);
    Some(Weight::of(u, mass, half, width, centre))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No input that comes this far is known to fail since what lies too far away is refused, so the way out is tried by
    /// itself.
    #[test]
    fn without_a_proof_nothing_is_written() {
        let e = proven(Err(Fault::Lost(7))).unwrap_err().to_string();
        assert!(
            e.contains("nothing is written: triangle 7 of the source is lost"),
            "{e}"
        );
        let told = |dropped| match proven(Ok(Found { dropped, depth: 3 })) {
            Ok(Note::Told(t)) => t,
            other => panic!("{other:?}"),
        };
        assert!(told(0).ends_with("finds all of it"));
        assert!(told(1).ends_with("; 1 triangle without an area is left out"));
        assert!(told(2).ends_with("; 2 triangles without an area are left out"));
    }
}
