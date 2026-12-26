//! Vertex colours and eye data of a whole SSE shape, added when it has none (Note KQ). A skinned shape keeps its
//! vertices in its skin partition; every copy of the vertex description changes with them.
use crate::fields::{locate, Field, Value};
use crate::geom::read_shape;
use crate::geom::skin_partition::read_skin_partition;
use crate::header::Header;
use crate::model::{read_model, NifModel};
use crate::props::decode_effect;
use crate::schema;
use crate::shape_head::decode_head_at;
use crate::write::NifDoc;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Channel {
    /// Alpha stays; 255 where there were no colours.
    Color([u8; 3]),
    /// The colours stay; white where there were none.
    Alpha(u8),
    Eye(Eye),
}

/// Whose centre the reflection on an eye is built around: 0 the left eye's, 1 the right's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Eye {
    /// 0 on the negative X side and 1 on the other, as in every eye of the game.
    Sides,
    All(f32),
}

#[derive(Debug, Clone, PartialEq)]
pub enum VertexError {
    /// The shape can't have it; the text goes after its name.
    Lacks(String),
    /// This shape, which wasn't chosen, has the same vertices.
    Shared(u32),
}

const COLORS: u64 = 0x20;
const EYE: u64 = 0x100;
/// (attribute, bytes in a record, where the description keeps its place), in record order.
const FIELDS: [(u64, usize, u32); 7] = [
    (0x1, 16, 0), // position; it is first, so no place is kept
    (0x2, 4, 8),
    (0x8, 4, 16),
    (0x10, 4, 20),
    (COLORS, 4, 24),
    (0x40, 12, 28),
    (EYE, 4, 36),
];
/// What the description holds beside the record's size, the places and the attributes: the size in a
/// `BSDynamicTriShape`, and unused bits.
const KEPT: u64 = 0xFF00_0F00_0000_00F0;

/// The description of a record with the attributes `flags`; `old` gives what isn't about them.
fn describe(old: u64, flags: u64) -> u64 {
    let (mut d, mut at) = (old & KEPT | flags << 44, 0);
    for (_, size, place) in FIELDS.iter().filter(|f| flags & f.0 != 0) {
        d |= if *place > 0 { at << place } else { 0 };
        at += *size as u64 / 4;
    }
    d | at
}

/// `data`, records described by `old`, as records described by `new`, each finished by `value`, which gets its
/// number and the bytes of the channel `added`.
fn records(
    data: &[u8],
    old: u64,
    new: u64,
    added: u64,
    value: &dyn Fn(usize, &mut [u8]),
) -> Vec<u8> {
    let (stride, wide) = (old as usize % 16 * 4, new as usize % 16 * 4);
    let mut out = Vec::with_capacity(data.len() / stride * wide);
    for (i, record) in data.chunks_exact(stride).enumerate() {
        let mut from = 0;
        for (flag, size, _) in FIELDS {
            let start = out.len();
            if old >> 44 & flag != 0 {
                out.extend_from_slice(&record[from..from + size]);
                from += size;
            } else if flag == added {
                out.extend([if flag == COLORS { 255 } else { 0 }; 4]);
            }
            if flag == added {
                value(i, &mut out[start..]);
            }
        }
    }
    out
}

fn word(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4)?.try_into().ok().map(u32::from_le_bytes)
}

fn put(b: &mut [u8], at: usize, bytes: &[u8]) {
    b[at..at + bytes.len()].copy_from_slice(bytes);
}

/// Where a shape's own description is in its block, and the partition with its vertices.
fn head(h: &Header, b: &[u8], m: &NifModel, shape: u32) -> Option<(usize, u64, Option<u32>)> {
    let kind = m.shape(shape)?.kind;
    let (head, at) = decode_head_at(h, b, shape as usize, kind).ok()?;
    let part = || {
        let skin = word(b, at.shader - 4)? as usize;
        let kinds: [&[u8]; 2] = [b"NiSkinInstance", b"BSDismemberSkinInstance"];
        if skin >= h.sizes.len() {
            return None;
        }
        let skin = kinds.contains(&h.kind(skin)).then_some(skin)?;
        let part = word(b, h.offsets()[skin] + 4)?;
        let there = (part as usize) < h.sizes.len();
        (there && h.kind(part as usize) == b"NiSkinPartition").then_some(part)
    };
    let start = h.offsets()[shape as usize];
    Some((at.alpha + 4 - start, head.vertex_desc?, part()))
}

/// `b` with `what` on every vertex of `shape`. Other shapes with the same vertices change too, when `chosen`.
pub fn set(
    b: &[u8],
    shape: u32,
    what: &Channel,
    chosen: &dyn Fn(u32) -> bool,
) -> Result<Vec<u8>, VertexError> {
    let lacks = |why: &str| VertexError::Lacks(why.into());
    let bad = |e: String| VertexError::Lacks(format!("its vertices can't be changed: {e}"));
    let h = Header::parse(b).map_err(|e| bad(e.to_string()))?;
    let m = read_model(b).map_err(|e| bad(e.to_string()))?;
    let row = m.shape(shape).ok_or_else(|| lacks("is no shape"))?;
    let shader = row.shader;
    let lit = shader.and_then(|s| m.lighting.get(&s));
    let eyes = lit.is_some_and(|l| l.lighting.shader_type == 16);
    if matches!(what, Channel::Eye(_)) && !eyes {
        return Err(lacks("has no eye shader (type 16)"));
    }
    let mesh = read_shape(&h, b, shape as usize).map_err(|e| bad(e.to_string()))?;
    let (at, desc, part) =
        head(&h, b, &m, shape).ok_or_else(|| bad("its description can't be read".into()))?;
    let count = mesh.positions.len();
    if count == 0 {
        return Err(lacks("has no vertices"));
    }
    let added = match what {
        Channel::Eye(_) => EYE,
        _ => COLORS,
    };
    let flags = desc >> 44 & 0xFFF;
    let known = FIELDS.iter().fold(0x400, |a, f| a | f.0);
    if describe(desc, flags) != desc || flags & !known != 0 {
        return Err(bad("their layout is not one the game uses".into()));
    }
    let new = describe(desc, flags | added);
    let value = |i: usize, bytes: &mut [u8]| match what {
        Channel::Color(c) => bytes[..3].copy_from_slice(c),
        Channel::Alpha(a) => bytes[3] = *a,
        Channel::Eye(e) => {
            let e = match e {
                Eye::Sides => f32::from(u8::from(mesh.positions[i][0] >= 0.0)),
                Eye::All(v) => *v,
            };
            bytes.copy_from_slice(&e.to_le_bytes());
        }
    };
    let (old_size, new_size) = (desc as usize % 16 * 4, new as usize % 16 * 4);
    let mut doc = NifDoc::open(b).map_err(|e| bad(e.to_string()))?;
    let mut body = doc.block(shape).to_vec();
    // After the description: triangles and vertices (u16 each), the size of the data, the data.
    let own = word(&body, at + 12).unwrap_or(0);
    if own == 0 && part.is_none() {
        return Err(lacks("has no vertex data beside its positions"));
    }
    let grown = |size: u32| {
        let more = count * (new_size - old_size);
        u32::try_from(size as usize + more).map_err(|_| bad("there are too many".into()))
    };
    if own > 0 {
        let (from, to) = (at + 16, at + 16 + count * old_size);
        let data = body.get(from..to).ok_or_else(|| lacks("has no vertices"))?;
        let data = records(data, desc, new, added, &value);
        put(&mut body, at + 12, &grown(own)?.to_le_bytes());
        body.splice(from..to, data);
    }
    put(&mut body, at, &new.to_le_bytes());
    doc.set_block(shape, body);
    let mut shaders = vec![shader];
    if let Some(part) = part.filter(|_| own == 0) {
        let p = read_skin_partition(&h, b, part as usize).map_err(|e| bad(e.to_string()))?;
        let start = h.offsets()[part as usize];
        let mut body = doc.block(part).to_vec();
        // Partitions, size of the data, size of a record, description, data.
        let (size, to) = (count * old_size, 20 + count * old_size);
        if p.vertex_desc.0 != desc || word(&body, 4) != u32::try_from(size).ok() {
            return Err(bad("the shape and its skin partition disagree".into()));
        }
        for other in m.shapes.iter().filter(|s| s.block != shape) {
            let Some((at, d, Some(_))) = head(&h, b, &m, other.block).filter(|x| x.2 == Some(part))
            else {
                continue;
            };
            if !chosen(other.block) {
                return Err(VertexError::Shared(other.block));
            }
            if d != desc {
                return Err(bad("two shapes describe them differently".into()));
            }
            let patched = doc.patch(other.block, at, &new.to_le_bytes());
            patched.map_err(|e| bad(e.to_string()))?;
            shaders.push(other.shader);
        }
        for x in &p.partitions {
            put(&mut body, x.vertex_desc_at - start, &new.to_le_bytes());
        }
        let data = records(&body[20..to], desc, new, added, &value);
        put(&mut body, 4, &grown(size as u32)?.to_le_bytes());
        put(&mut body, 8, &(new_size as u32).to_le_bytes());
        put(&mut body, 12, &new.to_le_bytes());
        body.splice(20..to, data);
        doc.set_block(part, body);
    }
    for shader in shaders.into_iter().flatten().filter(|_| added == COLORS) {
        flag_on(&h, b, &mut doc, shader).map_err(bad)?;
    }
    Ok(doc.bytes())
}

/// Vertex_Colors (SLSF2 bit 5), for the tools that go by it: the engine sets it itself, so who shares the shader
/// doesn't matter.
fn flag_on(h: &Header, b: &[u8], doc: &mut NifDoc, shader: u32) -> Result<(), String> {
    let on = |v: u32| (v | 1 << 5).to_string();
    let now = match locate(h, b, shader as usize, Field::Slsf2) {
        Ok((_, Value::U32(v))) => on(v),
        _ => match decode_effect(h, b, shader as usize) {
            Ok(e) => on(e.slsf2),
            Err(_) => return Ok(()),
        },
    };
    let set = schema::set(doc, shader, "Shader Flags 2", &now);
    set.map(|_| ()).map_err(|e| e.to_string())
}
