//! What a file with a made mesh or long list holds, read back from its bytes (Note KX). It is written only when this finds
//! nothing.
use super::chunks::{same, Tri};
use super::mopp::prove::prove;
use super::mopp::{Code, Fault, RADIUS};
use super::{mesh, read, Raw, Triangle, UNIT};
use crate::header::Header;

/// Triangles that were left out, for they have no area, and how deep the tree is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Found {
    pub dropped: usize,
    pub depth: usize,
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

    /// The tree under this collision object, and what it is over.
    fn tree(&self, object: u32) -> Result<(Code, i32), Fault> {
        let end = || Fault::Field("the size of a block".into());
        let object = self.block(object as i32, "bhkCollisionObject")?;
        let body = self.block(object.i32(6).ok_or_else(end)?, "bhkRigidBody")?;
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

/// Whether the object holds `source` with `layer`; `order` names the source's triangles as they are read.
pub fn mesh_is(
    b: &[u8],
    object: u32,
    source: &[Tri],
    order: &[u32],
    layer: u8,
) -> Result<Found, Fault> {
    let h = Header::parse(b).map_err(|e| Fault::Field(e.to_string()))?;
    let roots = h.roots(b).map_err(|e| Fault::Field(e.to_string()))?;
    let f = File { h, b };
    let (code, shape) = f.tree(object)?;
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
    let (lo, hi) = mesh::strict(data.0, layer).map_err(Fault::Field)?;
    let read = mesh::triangles(data.0, usize::MAX).map_err(Fault::Field)?;
    let read = read.unwrap_or_default();
    // Those of the corners, as in the game's files; what is no number is never the same.
    if around(read.iter().flat_map(|t| t.corners)) != (lo, hi) {
        return no("the bounds of the mesh");
    }
    let dropped = same(source, &read, order)?;
    let keyed: Vec<(u32, Triangle)> = read.iter().map(|t| (t.key, t.corners)).collect();
    let depth = prove(&code, &keyed)?.depth;
    Ok(Found { dropped, depth })
}

/// Whether the tree finds each of the `count` shapes of a list by its number.
pub fn list_is(b: &[u8], object: u32, count: usize) -> Result<Found, Fault> {
    let h = Header::parse(b).map_err(|e| Fault::Field(e.to_string()))?;
    let bodies = read(&h, b);
    let f = File { h, b };
    let (code, list) = f.tree(object)?;
    f.block(list, "bhkListShape")?;
    let body = bodies.iter().find(|x| x.object == object);
    let Some(body) = body.filter(|x| x.left_out.is_empty() && x.solids.len() == count) else {
        return no("the shapes of the list");
    };
    let bounds = |t: &[Triangle]| {
        let (lo, hi) = around(t.iter().flatten().map(|p| p.map(|v| v / UNIT)));
        [lo, hi, lo]
    };
    let all = body.solids.iter().map(|s| bounds(&s.triangles));
    let keyed: Vec<(u32, Triangle)> = (0..).zip(all).collect();
    let depth = prove(&code, &keyed)?.depth;
    Ok(Found { dropped: 0, depth })
}

#[cfg(test)]
mod tests {
    use super::super::build::{add, Plan, Source, Use};
    use super::super::fit::Fit;
    use super::*;
    use crate::graph::IDENTITY;

    fn made(mesh: bool) -> (Vec<u8>, u32) {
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
        (c.bytes, object)
    }

    /// One byte wrong in any place that matters.
    #[test]
    fn what_was_written_is_what_is_proven() {
        let (b, object) = made(true);
        let h = Header::parse(&b).unwrap();
        let block = |kind: &str| {
            let mut all = 0..h.sizes.len();
            all.find(|i| h.kind(*i) == kind.as_bytes()).unwrap()
        };
        let at = |kind: &str| h.offsets()[block(kind)];
        let corner = |x: f32, y: f32, z: f32| [x, y, z].map(|v| v / UNIT);
        let (p, q) = (corner(0.0, 0.0, 0.0), corner(200.0, 0.0, 0.0));
        let (r, s) = (corner(200.0, 200.0, 30.0), corner(0.0, 200.0, 0.0));
        let tris = [[p, q, r], [p, r, s]].map(|corners| Tri {
            corners,
            material: 7,
        });
        let ok = |b: &[u8]| mesh_is(b, object, &tris, &[0, 1], 1);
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
        for (what, at) in [
            ("the shape the tree is over", mopp),
            ("an unused byte", mopp + 5),
            ("the tree's scale", mopp + 18),
            ("the tree's length", mopp + 20),
            ("the tree's origin", mopp + 27),
            ("the tree's size of a unit", mopp + 39),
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
            assert!(ok(&b).is_err(), "{what}");
        }
        // Of the tree every byte but those of a test that only got wider.
        let code = mopp + 41;
        let end = h.sizes[block("bhkMoppBvTreeShape")] as usize - 41;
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
            mesh_is(&b, object, &other, &[0, 1], 1),
            Err(Fault::Material(1 << 18 | 3))
        );
    }

    #[test]
    fn a_list_is_proven_by_its_shapes() {
        let (b, object) = made(false);
        assert_eq!(list_is(&b, object, 6).unwrap().depth, 3);
        assert!(list_is(&b, object, 5).is_err());
        let h = Header::parse(&b).unwrap();
        // A box that is larger than the tree knows.
        let i = (0..h.sizes.len())
            .find(|i| h.kind(*i) == b"bhkBoxShape")
            .unwrap();
        let mut b = b.clone();
        let at = h.offsets()[i] + 16;
        b[at..at + 4].copy_from_slice(&9.0f32.to_le_bytes());
        assert!(matches!(
            list_is(&b, object, 6),
            Err(Fault::Unreached { .. })
        ));
    }
}
