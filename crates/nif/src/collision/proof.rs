//! What a file with a made mesh or long list holds, read back from its bytes (Note KX). It is written only when this finds
//! nothing.
use super::build::PROPERTY;
use super::chunks::{same, Built, Tri};
use super::mopp::prove::prove;
use super::mopp::{Code, Fault, RADIUS};
use super::{at, mesh, read, Raw, Triangle, UNIT};
use crate::header::Header;
use crate::schema::links;

/// Triangles that were left out, for they have no area, and how deep the tree is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Found {
    pub dropped: usize,
    pub depth: usize,
}

/// What the shapes hang on.
#[derive(Debug, Clone, Copy)]
pub struct Frame<'a> {
    pub node: u32,
    pub object: u32,
    pub object_flags: u16,
    /// The body's block; the number of its shape doesn't count.
    pub body: &'a [u8],
}

struct File<'a> {
    h: Header,
    b: &'a [u8],
}

fn no<T>(what: &str) -> Result<T, Fault> {
    Err(Fault::Field(what.into()))
}

impl<'a> File<'a> {
    fn block(&self, i: i32, kind: &str) -> Result<Raw<'a>, Fault> {
        let n = usize::try_from(i).ok().filter(|i| *i < self.h.sizes.len());
        let Some(n) = n.filter(|n| self.h.kind(*n) == kind.as_bytes()) else {
            return no(&format!("a link to a {kind}"));
        };
        let at = self.h.offsets()[n];
        let d = self.b.get(at..at + self.h.sizes[n] as usize);
        d.map(Raw)
            .ok_or(Fault::Field(format!("the size of a {kind}")))
    }

    /// The tree under the node, and what it is over.
    fn tree(&self, of: &Frame) -> Result<(Code, i32), Fault> {
        let end = || Fault::Field("the size of a block".into());
        let here = links(&self.h, self.b, of.node as usize);
        let here = here.map_err(|e| Fault::Field(e.to_string()))?;
        let mut here = here.refs.iter().filter(|r| r.field == "Collision Object");
        if here.next().map(|r| r.to) != i32::try_from(of.object).ok() {
            return no("the node's link to its collision");
        }
        let object = self.block(of.object as i32, "bhkCollisionObject")?;
        if object.u32(0) != Some(of.node) || object.bytes(4) != Some(of.object_flags.to_le_bytes())
        {
            return no("the collision's node or its flags");
        }
        let body = self.block(object.i32(6).ok_or_else(end)?, "bhkRigidBody")?;
        if body.0.get(4..) != of.body.get(4..) {
            return no("a value of the body");
        }
        let m = self.block(body.i32(0).ok_or_else(end)?, "bhkMoppBvTreeShape")?;
        let [x, y, z, w] = m.f32s(24).ok_or_else(end)?;
        let bytes = m.0.get(41..).ok_or_else(end)?.to_vec();
        if m.0[4..16] != [0; 12] || m.f32s(16) != Some([1.0]) || m.0[40] != 1 {
            return no("a fixed value of the tree");
        }
        if m.u32(20) != u32::try_from(bytes.len()).ok() {
            return no("the length of the tree");
        }
        let origin = [x, y, z];
        Ok((Code { origin, w, bytes }, m.i32(0).ok_or_else(end)?))
    }
}

fn around(points: impl Iterator<Item = [f32; 3]>) -> ([f32; 3], [f32; 3]) {
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in points {
        for a in 0..3 {
            (lo[a], hi[a]) = (lo[a].min(p[a]), hi[a].max(p[a]));
        }
    }
    (lo, hi)
}

/// The ends of all that is within `r` of some points.
pub(super) fn within(points: &[[f32; 3]], r: f32) -> [[f32; 3]; 2] {
    let (lo, hi) = around(points.iter().copied());
    [lo.map(|v| v - r), hi.map(|v| v + r)]
}

/// Whether the space of the tree is the game's: from the lowest corner less the radius, and 254 places for the longest
/// side. What a list's shapes measure is read back from other numbers than it was made from, so nearly is enough.
fn space_is(code: &Code, (lo, hi): ([f32; 3], [f32; 3])) -> Result<(), Fault> {
    let r = f64::from(RADIUS);
    let side = |a: usize| f64::from(hi[a]) - f64::from(lo[a]) + 2.0 * r;
    let side = (0..3).map(side).fold(0.0, f64::max);
    let near = |is: f32, want: f64, by: f64| (f64::from(is) - want).abs() <= by;
    let w = 254.0 * 65536.0 / side;
    let start = |a: usize| {
        let want = f64::from(lo[a]) - r;
        near(
            code.origin[a],
            want,
            r / 10.0 + 4.0 * want.abs() * f64::from(f32::EPSILON),
        )
    };
    match near(code.w, w, w * 1e-3) && (0..3).all(start) {
        true => Ok(()),
        false => no("the space of the tree"),
    }
}

/// Whether the node holds `source`, whose data block is `built`.
pub fn mesh_is(b: &[u8], of: &Frame, source: &[Tri], built: &Built) -> Result<Found, Fault> {
    let h = Header::parse(b).map_err(|e| Fault::Field(e.to_string()))?;
    let roots = h.roots(b).map_err(|e| Fault::Field(e.to_string()))?;
    let f = File { h, b };
    let (code, shape) = f.tree(of)?;
    let shape = f.block(shape, "bhkCompressedMeshShape")?;
    let one = [1.0, 1.0, 1.0, 0.0];
    let fixed = shape.0.len() == 56
        && shape.i32(0) == roots.first().copied()
        && shape.0[4..8] == [0; 4]
        && shape.f32s(8) == Some([RADIUS, 0.0])
        && shape.f32s(16) == Some(one)
        && shape.f32s(32) == Some([RADIUS])
        && shape.f32s(36) == Some(one);
    if !fixed {
        return no("a fixed value of the mesh shape");
    }
    let data = f.block(shape.i32(52).unwrap_or(-1), "bhkCompressedMeshShapeData")?;
    let layer = of.body.get(at::LAYER).copied().unwrap_or(0);
    let (lo, hi) = mesh::strict(data.0, layer).map_err(Fault::Field)?;
    let read = mesh::triangles(data.0, usize::MAX).map_err(Fault::Field)?;
    let read = read.unwrap_or_default();
    // Those of the corners, as in the game's files; what is no number is never the same.
    if around(read.iter().flat_map(|t| t.corners)) != (lo, hi) {
        return no("the bounds of the mesh");
    }
    let dropped = same(source, &read, &built.order)?;
    space_is(&code, (lo, hi))?;
    let keyed: Vec<(u32, Triangle)> = read.iter().map(|t| (t.key, t.corners)).collect();
    let depth = prove(&code, &keyed)?.depth;
    // What nothing above looks at: the welding numbers.
    if data.0 != built.data {
        return no("the data of the mesh");
    }
    Ok(Found { dropped, depth })
}

/// Whether the tree under the node finds each of the `count` shapes of a list by its number.
pub fn list_is(b: &[u8], of: &Frame, count: usize) -> Result<Found, Fault> {
    let h = Header::parse(b).map_err(|e| Fault::Field(e.to_string()))?;
    let bodies = read(&h, b);
    let f = File { h, b };
    let (code, list) = f.tree(of)?;
    let list = f.block(list, "bhkListShape")?;
    // The shapes, a material, two properties, and an empty filter for each shape.
    let filters = 36 + 4 * count;
    let n = u32::try_from(count).ok();
    let fixed = list.0.len() == filters + 4 * count
        && list.u32(0) == n
        && list.0[8 + 4 * count..filters - 4] == PROPERTY.repeat(2)
        && list.u32(filters - 4) == n
        && list.0[filters..].iter().all(|b| *b == 0);
    if !fixed {
        return no("a fixed value of the list");
    }
    let body = bodies.iter().find(|x| x.object == of.object);
    let Some(body) = body.filter(|x| x.solids.len() == count) else {
        return no("the shapes of the list");
    };
    let mut keyed: Vec<(u32, Triangle)> = vec![];
    for (k, s) in body.solids.iter().enumerate() {
        let corners = s.triangles.iter().flatten();
        let (mut lo, mut hi) = around(corners.map(|p| p.map(|v| v / UNIT)));
        // A capsule is drawn with 16 sides, which lie inside of the round one, and a hull with sharp edges, where the
        // real ones are round. Both are everything within the radius of their points.
        let to = list.i32(4 + 4 * k).unwrap_or(-1);
        let round = match s.name {
            "capsule" => {
                let c = f.block(to, "bhkCapsuleShape")?;
                [c.f32s(16), c.f32s(32)]
                    .into_iter()
                    .collect::<Option<Vec<[f32; 3]>>>()
                    .zip(c.f32s(4))
            }
            "hull" => {
                let c = f.block(to, "bhkConvexVerticesShape")?;
                let n = c.u32(32).unwrap_or(0) as usize;
                // The block was read already, so its corners are there.
                let corners = (0..n).map(|i| c.f32s(36 + 16 * i));
                corners.collect::<Option<Vec<_>>>().zip(c.f32s(4))
            }
            _ => None,
        };
        if let Some((points, [r])) = round {
            [lo, hi] = within(&points, r);
        }
        keyed.push((k as u32, [lo, hi, lo]));
    }
    space_is(&code, around(keyed.iter().flat_map(|k| k.1)))?;
    let depth = prove(&code, &keyed)?.depth;
    Ok(Found { dropped: 0, depth })
}

#[cfg(test)]
mod tests {
    use super::super::build::{add, Plan, Source, Use};
    use super::super::chunks::build;
    use super::super::fit::Fit;
    use super::*;
    use crate::graph::IDENTITY;

    /// The bytes, the number of the collision object, and the body's block.
    fn made(mesh: bool) -> (Vec<u8>, u32, Vec<u8>) {
        let b = crate::nodes::file("NiNode", b"Root").unwrap();
        let points = [
            [0.0; 3],
            [200.0, 0.0, 0.0],
            [200.0, 200.0, 30.0],
            [0.0, 200.0, 0.0],
        ];
        let mut s = Source::new("Floor".into(), &points, &IDENTITY);
        s.connect(&[[0, 1, 2], [0, 2, 3]], &IDENTITY).unwrap();
        let p = Plan {
            node: 0,
            for_use: Use::Static,
            shapes: if mesh {
                vec![]
            } else {
                vec![(Fit::Box, &s, 7); 6]
            },
            mesh: if mesh { vec![(&s, 7)] } else { vec![] },
            mass: None,
            replace: false,
        };
        let c = add(&b, &p).unwrap();
        let object = c
            .added
            .iter()
            .find(|a| a.1 == "bhkCollisionObject")
            .unwrap()
            .0;
        let h = Header::parse(&c.bytes).unwrap();
        let body = block(&h, "bhkRigidBody");
        let at = h.offsets()[body];
        let body = c.bytes[at..at + h.sizes[body] as usize].to_vec();
        (c.bytes, object, body)
    }

    fn block(h: &Header, kind: &str) -> usize {
        let mut all = 0..h.sizes.len();
        all.find(|i| h.kind(*i) == kind.as_bytes()).unwrap()
    }

    fn frame(object: u32, body: &[u8]) -> Frame<'_> {
        Frame {
            node: 0,
            object,
            object_flags: 129,
            body,
        }
    }

    /// One byte wrong in any place that matters.
    #[test]
    fn what_was_written_is_what_is_proven() {
        let (b, object, body) = made(true);
        let of = frame(object, &body);
        let h = Header::parse(&b).unwrap();
        let at = |kind: &str| h.offsets()[block(&h, kind)];
        let corner = |x: f32, y: f32, z: f32| [x, y, z].map(|v| v / UNIT);
        let (p, q) = (corner(0.0, 0.0, 0.0), corner(200.0, 0.0, 0.0));
        let (r, s) = (corner(200.0, 200.0, 30.0), corner(0.0, 200.0, 0.0));
        let tris = [[p, q, r], [p, r, s]].map(|corners| Tri {
            corners,
            material: 7,
        });
        let built = build(&tris, 1).unwrap();
        let ok = |b: &[u8]| mesh_is(b, &of, &tris, &built);
        assert_eq!(
            ok(&b).unwrap(),
            Found {
                dropped: 0,
                depth: 1
            }
        );
        let (mopp, shape, data) = (
            at("bhkMoppBvTreeShape"),
            at("bhkCompressedMeshShape"),
            at("bhkCompressedMeshShapeData"),
        );
        // Of the only chunk: behind a head of 54, empty lists, one material, a transform, no big ones, and its number.
        let chunk = data + 130;
        let (holder, body_at) = (at("bhkCollisionObject"), at("bhkRigidBody"));
        let links = links(&h, &b, 0).unwrap();
        let own = links.refs.iter().find(|r| r.field == "Collision Object");
        for (what, at) in [
            ("the node's link", h.offsets()[0] + own.unwrap().at),
            ("the collision's node", holder),
            ("its flags", holder + 4),
            ("its body", holder + 6),
            ("the body's shape", body_at),
            ("the layer", body_at + at::LAYER),
            ("the layer again", body_at + at::LAYER_AGAIN),
            ("the motion", body_at + at::MOTION),
            ("the body's place", body_at + at::TRANSLATION + 2),
            ("the shape the tree is over", mopp),
            ("an unused byte", mopp + 5),
            ("the tree's scale", mopp + 18),
            ("the tree's length", mopp + 20),
            ("the tree's origin", mopp + 27),
            ("the tree's size of a unit", mopp + 39),
            ("a small part of it", mopp + 38),
            ("the kind of tree", mopp + 40),
            ("the target", shape),
            ("the radius", shape + 10),
            ("the scale", shape + 18),
            ("the second radius", shape + 34),
            ("the second scale", shape + 38),
            ("the data", shape + 52),
            ("the bits of a key", data),
            ("the error", data + 17),
            ("the bounds", data + 38),
            ("the welding type", data + 52),
            ("the material type", data + 53),
            ("a material", data + 70),
            ("a layer", data + 74),
            ("the transform", data + 86),
            ("the chunk's place", chunk + 2),
            ("the chunk's material", chunk + 16),
            ("the chunk it stands for", chunk + 20),
            ("the chunk's transform", chunk + 22),
            ("how many corners", chunk + 24),
            ("a corner", chunk + 28 + 7),
            ("an index", chunk + 28 + 24 + 4 + 2),
            ("the strips", chunk + 28 + 24 + 4 + 12),
            ("how many welding numbers", chunk + 28 + 24 + 4 + 12 + 4),
        ] {
            let mut b = b.clone();
            b[at] ^= 1;
            let e = ok(&b).unwrap_err();
            // The bytes are looked at last, so that each of these is found for what it is.
            assert_ne!(e, Fault::Field("the data of the mesh".into()), "{what}");
        }
        let mut welded = b.clone();
        welded[chunk + 28 + 24 + 4 + 12 + 4 + 4] ^= 1;
        assert_eq!(
            ok(&welded),
            Err(Fault::Field("the data of the mesh".into()))
        );
        // No number at all.
        for at in [mopp + 24, mopp + 36] {
            let mut b = b.clone();
            b[at..at + 4].copy_from_slice(&f32::NAN.to_le_bytes());
            assert_eq!(ok(&b), Err(Fault::Field("the space of the tree".into())));
        }
        // Of the tree every byte but those of a test that only got wider.
        let code = mopp + 41;
        let end = h.sizes[block(&h, "bhkMoppBvTreeShape")] as usize - 41;
        let found = (code..code + end).filter(|at| {
            let mut b = b.clone();
            b[*at] ^= 0x20;
            ok(&b).is_err()
        });
        assert!(found.count() * 3 > end * 2);
        let other = [
            tris[0],
            Tri {
                material: 8,
                ..tris[1]
            },
        ];
        assert_eq!(
            mesh_is(&b, &of, &other, &built),
            Err(Fault::Material(1 << 18 | 3))
        );
    }

    #[test]
    fn a_list_is_proven_by_its_shapes() {
        let (b, object, body) = made(false);
        let of = frame(object, &body);
        assert_eq!(list_is(&b, &of, 6).unwrap().depth, 3);
        assert!(list_is(&b, &of, 5).is_err());
        let h = Header::parse(&b).unwrap();
        // A box that is larger than the tree knows.
        let mut large = b.clone();
        let at = h.offsets()[block(&h, "bhkBoxShape")] + 16;
        large[at..at + 4].copy_from_slice(&9.0f32.to_le_bytes());
        assert!(list_is(&large, &of, 6).is_err());
        let mut coarse = b.clone();
        coarse[h.offsets()[block(&h, "bhkMoppBvTreeShape")] + 38] ^= 1;
        let space = Err(Fault::Field("the space of the tree".into()));
        assert_eq!(list_is(&coarse, &of, 6), space);
        let list = h.offsets()[block(&h, "bhkListShape")];
        for (what, at) in [
            ("a property", list + 32),
            ("how many filters", list + 56),
            ("a filter", list + 60 + 21),
        ] {
            let mut b = b.clone();
            b[at] ^= 1;
            let e = Err(Fault::Field("a fixed value of the list".into()));
            assert_eq!(list_is(&b, &of, 6), e, "{what}");
        }
    }

    /// A capsule is drawn smaller than it is, and a tree around the drawn ones hides the rest.
    #[test]
    fn a_drawn_capsule_proves_no_list() {
        let b = crate::nodes::file("NiNode", b"Root").unwrap();
        // Between two of the 16 sides, where they lie farthest inside.
        let (s, c) = (std::f32::consts::PI / 16.0).sin_cos();
        let points = [[0.0; 3], [700.0, 140.0, 0.0], [350.0, 70.0, 400.0]];
        let mut source = Source::new("Rod".into(), &points, &IDENTITY);
        source.axes = [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]];
        let p = Plan {
            node: 0,
            for_use: Use::Static,
            shapes: vec![(Fit::Capsule, &source, 7); 6],
            mesh: vec![],
            mass: None,
            replace: false,
        };
        let b = add(&b, &p).unwrap().bytes;
        let h = Header::parse(&b).unwrap();
        let drawn = read(&h, &b).remove(0);
        let body = drawn.body as usize;
        let at = h.offsets()[body];
        let body = &b[at..at + h.sizes[body] as usize];
        let of = frame(drawn.object, body);
        list_is(&b, &of, 6).unwrap();
        let bounds = |s: &crate::collision::Solid| {
            let corners = s.triangles.iter().flatten();
            let (lo, hi) = around(corners.map(|p| p.map(|v| v / UNIT)));
            [lo, hi, lo]
        };
        let keyed: Vec<_> = (0..).zip(drawn.solids.iter().map(bounds)).collect();
        let code = crate::collision::mopp::compile::compile(&keyed).unwrap();
        let tree = block(&h, "bhkMoppBvTreeShape") as u32;
        let list = block(&h, "bhkListShape") as u32;
        let mut doc = crate::write::NifDoc::open(&b).unwrap();
        doc.set_block(tree, crate::collision::build::tree(list, &code));
        let space = Err(Fault::Field("the space of the tree".into()));
        assert_eq!(list_is(&doc.bytes(), &of, 6), space);
    }
}
