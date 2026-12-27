//! The triangles of a `bhkCompressedMeshShapeData`: chunks of up to 65.5 units with corners in steps of 0.001, and big
//! triangles beside them.
use super::Triangle;
use crate::cursor::Cursor;
use crate::NifError;

#[derive(Debug, Clone, PartialEq)]
pub struct MeshTriangle {
    /// What the search tree calls it.
    pub key: u32,
    /// Havok units.
    pub corners: Triangle,
    pub material: u32,
}

/// A count and as many elements of `size` bytes, which are there.
fn list<'a>(c: &mut Cursor<'a>, size: usize) -> Result<&'a [u8], NifError> {
    let n = c.u32()? as usize;
    let (at, need) = (c.pos(), n.saturating_mul(size));
    c.take(need).map_err(|_| NifError::Truncated { at, need })
}

fn words(b: &[u8]) -> Vec<u16> {
    let two = b.as_chunks().0.iter();
    two.map(|x| u16::from_le_bytes(*x)).collect()
}

fn floats<const N: usize>(b: &[u8]) -> [f32; N] {
    let four = b.as_chunks().0;
    std::array::from_fn(|i| f32::from_le_bytes(four[i]))
}

/// Where the layers of its materials are, which repeat that of the body.
pub fn layers(data: &[u8]) -> Result<Vec<usize>, NifError> {
    let mut c = Cursor::new(data, 54);
    for _ in 0..3 {
        list(&mut c, 4)?;
    }
    let from = c.pos() + 4;
    let n = list(&mut c, 8)?.len() / 8;
    Ok((0..n).map(|i| from + 8 * i + 4).collect())
}

/// The one transform that all of the game's have, which does nothing: a place and a turn.
pub const TRANSFORM: [f32; 8] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
/// The fourth number of all their big corners, 0x4479FFFF.
pub const BIG_FOURTH: f32 = 999.999_94;

/// Whether all values that are the same in all of the game's files are so, with nothing before or behind. Gives the
/// bounds.
pub fn strict(data: &[u8], layer: u8) -> Result<([f32; 3], [f32; 3]), String> {
    let mut c = Cursor::new(data, 0);
    let bits = |e: NifError| e.to_string();
    let must = |ok: bool, what: &str| match ok {
        true => Ok(()),
        false => Err(what.to_string()),
    };
    let head = [(); 4].map(|_| c.u32().unwrap_or(0));
    must(head == [17, 18, 0x3FFFF, 0x1FFFF], "the form of the keys")?;
    must(c.f32().map_err(bits)? == 0.001, "the size of a step")?;
    let bounds: [f32; 8] = c.f32s().map_err(bits)?;
    must(bounds[3] == 0.0 && bounds[7] == 0.0, "the bounds")?;
    let kinds = c.take(2).map_err(bits)?;
    must(kinds == [0, 1], "the kind of welding or materials")?;
    for _ in 0..3 {
        must(
            list(&mut c, 4).map_err(bits)?.is_empty(),
            "a list of materials",
        )?;
    }
    for m in list(&mut c, 8).map_err(bits)?.as_chunks::<8>().0 {
        must(m[4..] == [layer, 0, 0, 0], "the layer of a material")?;
    }
    must(c.u32().map_err(bits)? == 0, "the named materials")?;
    let place = list(&mut c, 32).map_err(bits)?;
    let own = place.len() == 32 && floats::<8>(place) == TRANSFORM;
    must(own, "the transform")?;
    for p in list(&mut c, 16).map_err(bits)?.as_chunks::<16>().0 {
        must(
            floats::<4>(p)[3] == BIG_FOURTH,
            "a corner of a big triangle",
        )?;
    }
    list(&mut c, 12).map_err(bits)?;
    for _ in 0..c.u32().map_err(bits)? {
        let at: [f32; 4] = c.f32s().map_err(bits)?;
        c.u32().map_err(bits)?;
        let refer = (c.u16().map_err(bits)?, c.u16().map_err(bits)?);
        must(at[3] == 0.0 && refer == (0xFFFF, 0), "the head of a chunk")?;
        let corners = list(&mut c, 2).map_err(bits)?.len() / 2;
        must(
            corners % 3 == 0 && corners <= 3 * 255,
            "the corners of a chunk",
        )?;
        let indices = list(&mut c, 2).map_err(bits)?.len();
        must(
            list(&mut c, 2).map_err(bits)?.is_empty(),
            "the strips of a chunk",
        )?;
        let welds = list(&mut c, 2).map_err(bits)?.len();
        must(welds == indices, "the welding of a chunk")?;
    }
    let rest = c.u32().map_err(bits)?;
    must(rest == 0 && c.pos() == data.len(), "the end of the mesh")?;
    let [a, b, d, _, e, f, g, _] = bounds;
    Ok(([a, b, d], [e, f, g]))
}

/// None when there may be more than `most`.
pub fn triangles(data: &[u8], most: usize) -> Result<Option<Vec<MeshTriangle>>, String> {
    let mut c = Cursor::new(data, 0);
    let bits = |e: NifError| e.to_string();
    let read = |c: &mut Cursor| -> Result<_, NifError> {
        let [index, winding] = [c.u32()?, c.u32()?];
        c.skip(8)?; // masks
        let step = c.f32()?;
        c.skip(34)?; // bounds, welding and material type
        for _ in 0..3 {
            list(c, 4)?;
        }
        Ok((index, winding, step))
    };
    let (index, winding, step) = read(&mut c).map_err(bits)?;
    if index > 24 || winding > 24 {
        return Err("its numbers have another layout than the game's".into());
    }
    let materials = list(&mut c, 8).map_err(bits)?.as_chunks::<8>().0;
    let material = |i: u32| {
        let m = materials
            .get(i as usize)
            .ok_or("a material past the list")?;
        Ok::<_, String>(u32::from_le_bytes([m[0], m[1], m[2], m[3]]))
    };
    c.skip(4).map_err(bits)?; // named materials
    let places = list(&mut c, 32).map_err(bits)?.as_chunks::<32>().0;
    let corners = list(&mut c, 16).map_err(bits)?.as_chunks::<16>().0;
    let mut out = vec![];
    let big = list(&mut c, 12).map_err(bits)?.as_chunks::<12>().0;
    if big.len() > most {
        return Ok(None);
    }
    for (i, t) in big.iter().enumerate() {
        let corner =
            |k: usize| corners.get(usize::from(u16::from_le_bytes([t[2 * k], t[2 * k + 1]])));
        let all = [corner(0), corner(1), corner(2)];
        let [Some(a), Some(b), Some(c)] = all else {
            return Err("a corner past the list".into());
        };
        out.push(MeshTriangle {
            key: i as u32,
            corners: [a, b, c].map(|x| floats(x)),
            material: material(u32::from_le_bytes([t[6], t[7], t[8], t[9]]))?,
        });
    }
    for number in 0..c.u32().map_err(bits)? {
        let head: [f32; 4] = c.f32s().map_err(bits)?;
        let m = material(c.u32().map_err(bits)?)?;
        let (refer, place) = (c.u16().map_err(bits)?, c.u16().map_err(bits)?);
        // Its count is of numbers, three to a corner.
        let corners = words(list(&mut c, 2).map_err(bits)?);
        let indices = words(list(&mut c, 2).map_err(bits)?);
        let strips = words(list(&mut c, 2).map_err(bits)?);
        // The welding. A triangle takes one index at least.
        list(&mut c, 2).map_err(bits)?;
        if out.len() + indices.len() > most {
            return Ok(None);
        }
        if refer != 0xFFFF {
            return Err("a chunk that stands for another".into());
        }
        let place = places
            .get(usize::from(place))
            .ok_or("a transform past the list")?;
        let p: [f32; 8] = floats(place);
        let turn = super::turned([p[4], p[5], p[6], p[7]], [0, 1, 2].map(|i| p[i] + head[i]));
        let corner = |v: &[u16; 3]| {
            let v = v.map(|v| f32::from(v) * step);
            turn.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2] + r[3])
        };
        let corners: Vec<[f32; 3]> = corners.as_chunks().0.iter().map(corner).collect();
        let at = |i: usize| {
            let v = indices.get(i).and_then(|v| corners.get(usize::from(*v)));
            v.copied().ok_or("a corner past the chunk")
        };
        let base = number.saturating_add(1).checked_shl(winding).unwrap_or(0);
        let mut from = 0;
        for n in strips.iter().map(|n| usize::from(*n)) {
            for k in 0..n.saturating_sub(2) {
                let i = from + k;
                let odd = k % 2 == 1;
                let (a, b, c) = (at(i)?, at(i + 1)?, at(i + 2)?);
                out.push(MeshTriangle {
                    key: base | u32::from(odd) << index | i as u32,
                    corners: if odd { [a, c, b] } else { [a, b, c] },
                    material: m,
                });
            }
            from += n;
        }
        let rest = indices.len().checked_sub(from);
        if rest.is_none_or(|n| n % 3 != 0) {
            return Err("its indices are no triangles".into());
        }
        for i in (from..indices.len()).step_by(3) {
            out.push(MeshTriangle {
                key: base | i as u32,
                corners: [at(i)?, at(i + 1)?, at(i + 2)?],
                material: m,
            });
        }
    }
    Ok(Some(out))
}
