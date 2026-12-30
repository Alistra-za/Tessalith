//! A shape's numbers as the file stores them, SE and LE, with no triangle left out: what `check` looks at, `diff`
//! compares and `info` counts. `arrays::shape_arrays` gives what a tool can use, without what points nowhere.
use crate::arrays::{field, int, Block};
use crate::geom::skin_partition::{block_cursor, read_skin_partition};
use crate::geom::{read_av_head, read_shape_whole, Mesh};
use crate::header::Header;
use crate::shape_head::ShapeKind;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stored {
    /// The block with the numbers: the shape's own, or its data block.
    pub block: u32,
    /// Every stream that is there is as long as `positions`; no transform is applied.
    pub positions: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub normals: Vec<[f32; 3]>,
    pub tangents: Vec<[f32; 3]>,
    pub bitangents: Vec<[f32; 3]>,
    pub colors: Vec<[f32; 4]>,
    pub eye: Vec<f32>,
    /// Those past the vertices too.
    pub triangles: Vec<[u16; 3]>,
    /// The stored bounding sphere: centre and radius.
    pub sphere: [f32; 4],
    pub skin: Option<u32>,
    /// What the weights of each vertex add up to; empty without a skin.
    pub weights: Vec<f32>,
    /// The corners of the skin partitions that point past the vertices: how many, and the first partition with one.
    pub astray: Option<(usize, usize)>,
}

fn u16s(d: &Block, name: &str) -> Vec<u16> {
    let raw = d.raw(field(&d.fields, name)).as_chunks().0;
    raw.iter().map(|x| u16::from_le_bytes(*x)).collect()
}

/// `None` for a kind whose numbers are not read (particles, and an SE shape with levels of detail of its own). An
/// error completes "its geometry can't be read: ...".
pub fn stored(h: &Header, b: &[u8], block: u32, kind: ShapeKind) -> Result<Option<Stored>, String> {
    use ShapeKind::*;
    let at = block as usize;
    let mut out = match kind {
        BSTriShape | BSSubIndexTriShape | BSDynamicTriShape if h.bsver == 100 => {
            let m = read_shape_whole(h, b, at).map_err(|e| e.to_string())?;
            new_shape(h, b, block, m)?
        }
        NiTriShape | NiTriStrips | BSLODTriShape | BSSegmentedTriShape => {
            match old_shape(h, b, block)? {
                Some(s) => s,
                None => return Ok(None),
            }
        }
        _ => return Ok(None),
    };
    if let Some(skin) = out.skin {
        partitions(h, b, skin, &mut out)?;
    }
    Ok(Some(out))
}

fn new_shape(h: &Header, b: &[u8], block: u32, m: Mesh) -> Result<Stored, String> {
    let bad = |e: crate::NifError| e.to_string();
    let mut c = block_cursor(h, b, block as usize).map_err(bad)?;
    read_av_head(&mut c).map_err(bad)?;
    let sphere = c.f32s::<4>().map_err(bad)?;
    let skin = u32::try_from(c.i32().map_err(bad)?).ok();
    let share = |c: &[u8; 4]| c.map(|v| f32::from(v) / 255.0);
    Ok(Stored {
        block,
        colors: m.colors.iter().map(share).collect(),
        weights: m.bone_weights.iter().map(|w| w.iter().sum()).collect(),
        positions: m.positions,
        uvs: m.uvs,
        normals: m.normals,
        tangents: m.tangents,
        bitangents: m.bitangents,
        eye: m.eye,
        triangles: m.triangles,
        sphere,
        skin,
        astray: None,
    })
}

/// `None` for a shape without a data block.
fn old_shape(h: &Header, b: &[u8], block: u32) -> Result<Option<Stored>, String> {
    let s = Block::read(h, b, block.into(), 0)?;
    let data = int(&s.fields, "Data").and_then(|d| u32::try_from(d).ok());
    let Some(data) = data else {
        return Ok(None);
    };
    if data as usize >= h.sizes.len() {
        return Err("its data isn't in the file".into());
    }
    let kind = h.kind(data as usize);
    if kind != b"NiTriShapeData" && kind != b"NiTriStripsData" {
        return Err("its data is of another type".into());
    }
    let d = Block::read(h, b, data.into(), 0)?;
    let positions = d.floats::<3>("Vertices");
    let mut uvs = d.floats::<2>("UV Sets");
    uvs.truncate(positions.len());
    let triangles = if kind == b"NiTriShapeData" {
        u16s(&d, "Triangles").as_chunks::<3>().0.to_vec()
    } else {
        let points = u16s(&d, "Points");
        let mut rest = &points[..];
        let mut out = vec![];
        for n in u16s(&d, "Strip Lengths") {
            let Some((strip, after)) = rest.split_at_checked(n.into()) else {
                break;
            };
            rest = after;
            for (i, w) in strip.windows(3).enumerate() {
                let (a, b, c) = (w[0], w[1], w[2]);
                // Every other triangle of a strip turns the other way; one with a corner twice only joins two parts.
                if a != b && b != c && a != c {
                    out.push(if i % 2 == 0 { [a, b, c] } else { [a, c, b] });
                }
            }
        }
        out
    };
    let sphere = d.floats::<4>("Bounding Sphere");
    Ok(Some(Stored {
        block: data,
        normals: d.floats("Normals"),
        tangents: d.floats("Tangents"),
        bitangents: d.floats("Bitangents"),
        colors: d.floats("Vertex Colors"),
        positions,
        uvs,
        triangles,
        sphere: sphere.first().copied().unwrap_or_default(),
        skin: int(&s.fields, "Skin Instance").and_then(|i| u32::try_from(i).ok()),
        ..Stored::default()
    }))
}

/// What the skin partitions say: corners that point nowhere, and in an LE file the weights.
fn partitions(h: &Header, b: &[u8], skin: u32, out: &mut Stored) -> Result<(), String> {
    let s = Block::read(h, b, skin.into(), 0)?;
    let part = int(&s.fields, "Skin Partition").and_then(|i| usize::try_from(i).ok());
    let Some(part) = part.filter(|&i| i < h.sizes.len()) else {
        return Ok(());
    };
    let n = out.positions.len();
    let mut astray = (0, None);
    let mut count = |i: usize, bad: usize| {
        if bad > 0 {
            astray = (astray.0 + bad, astray.1.or(Some(i)));
        }
    };
    if h.bsver == 100 {
        let p = read_skin_partition(h, b, part).map_err(|e| e.to_string())?;
        for (i, p) in p.partitions.iter().enumerate() {
            let past = p
                .vertex_map
                .iter()
                .filter(|&&v| usize::from(v) >= n)
                .count();
            let copies = p.triangles_copy.iter().flatten();
            // The shape's own triangles are these copies when it takes them from here.
            let copies = copies.filter(|&&v| usize::from(v) >= n).count();
            count(i, past + copies);
        }
    } else if let Ok(parts) = crate::convert::parts(h, b, part) {
        let mut sums = vec![0.0; n];
        for (i, p) in parts.iter().enumerate() {
            count(i, p.map.iter().filter(|&&v| usize::from(v) >= n).count());
            let each = p.weights.as_chunks::<4>().0.chunks(p.wide.max(1));
            for (&v, w) in p.map.iter().zip(each) {
                if let Some(sum) = sums.get_mut(usize::from(v)) {
                    *sum = w.iter().map(|w| f32::from_le_bytes(*w)).sum();
                }
            }
        }
        out.weights = sums;
    }
    out.astray = astray.1.map(|first| (astray.0, first));
    Ok(())
}
