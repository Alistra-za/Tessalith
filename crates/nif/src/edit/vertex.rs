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
use crate::text::lossy;
use crate::write::NifDoc;

#[derive(Debug, Clone, PartialEq)]
pub enum Channel {
    /// Alpha stays; 255 where there were no colours.
    Color([u8; 3]),
    /// The colours stay; white where there were none.
    Alpha(u8),
    /// Red, green, blue and alpha of each vertex.
    Colors(Vec<[u8; 4]>),
    Eye(Eye),
}

/// Whose centre the reflection on an eye is built around: 0 the left eye's, 1 the right's.
#[derive(Debug, Clone, PartialEq)]
pub enum Eye {
    /// 0 on the negative X side and 1 on the other, as in every eye of the game.
    Sides,
    All(f32),
    /// Of each vertex.
    Each(Vec<f32>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum VertexError {
    /// The shape can't have it, and is as it should be; the text goes after its name.
    Lacks(String),
    /// Its vertices can't be read or changed safely.
    Refused(String),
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
pub(crate) fn describe(old: u64, flags: u64) -> u64 {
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

/// What a shape says about its vertices.
struct Head {
    /// Where the description is in the block. After it: triangles and vertices (u16 each), the size of the data, the
    /// data.
    at: usize,
    desc: u64,
    skinned: bool,
    /// The skin partition.
    part: Option<u32>,
    /// The size of its own data.
    own: u32,
    vertices: usize,
    triangles: usize,
}

fn head(h: &Header, b: &[u8], m: &NifModel, shape: u32) -> Option<Head> {
    let (head, at) = decode_head_at(h, b, shape as usize, m.shape(shape)?.kind).ok()?;
    let body = |i: usize| b.get(h.offsets()[i]..)?.get(..h.sizes[i] as usize);
    let known = |i: &usize| *i < h.sizes.len();
    let part = || {
        let skin = Some(word(b, at.shader - 4)? as usize).filter(known)?;
        let kinds: [&[u8]; 2] = [b"NiSkinInstance", b"BSDismemberSkinInstance"];
        let skin = kinds.contains(&h.kind(skin)).then_some(skin)?;
        let part = Some(word(body(skin)?, 4)? as usize).filter(known)?;
        (h.kind(part) == b"NiSkinPartition").then_some(part as u32)
    };
    let at = at.alpha + 4 - h.offsets()[shape as usize];
    Some(Head {
        at,
        desc: head.vertex_desc?,
        skinned: head.skinned,
        part: part(),
        own: word(body(shape as usize)?, at + 12)?,
        vertices: head.num_vertices? as usize,
        triangles: head.num_triangles? as usize,
    })
}

impl Channel {
    fn flag(&self) -> u64 {
        match self {
            Channel::Eye(_) => EYE,
            _ => COLORS,
        }
    }
}

/// Whether the vertices of `shape` have the channel of `what` already.
pub fn has(b: &[u8], shape: u32, what: &Channel) -> bool {
    let read = Header::parse(b).ok().zip(read_model(b).ok());
    let head = read.and_then(|(h, m)| head(&h, b, &m, shape));
    head.is_some_and(|x| x.desc >> 44 & what.flag() != 0)
}

/// Why a shape of the game's kinds can't take `what`.
fn lacking(h: &Header, m: &NifModel, shape: u32, what: &Channel) -> Option<String> {
    let kind = h.kind(shape as usize);
    let kinds: [&[u8]; 3] = [b"BSTriShape", b"BSSubIndexTriShape", b"BSDynamicTriShape"];
    if !kinds.contains(&kind) {
        return Some(format!(
            "is a {}, whose vertices are left alone",
            lossy(kind)
        ));
    }
    let shader = m.shape(shape).and_then(|s| m.lighting.get(&s.shader?));
    let eyes = shader.is_some_and(|l| l.lighting.shader_type == 16);
    let needs = matches!(what, Channel::Eye(_)) && !eyes;
    needs.then(|| "has no eye shader (type 16)".into())
}

/// `b` with `what` on every vertex of `shape`. Other shapes with the same vertices change too, when `chosen`.
pub fn set(
    b: &[u8],
    shape: u32,
    what: &Channel,
    chosen: &dyn Fn(u32) -> bool,
) -> Result<Vec<u8>, VertexError> {
    let lacks = |why: &str| VertexError::Lacks(why.into());
    let bad = |e: String| VertexError::Refused(format!("its vertices can't be changed: {e}"));
    let h = Header::parse(b).map_err(|e| bad(e.to_string()))?;
    let m = read_model(b).map_err(|e| bad(e.to_string()))?;
    let row = m.shape(shape).ok_or_else(|| lacks("is no shape"))?;
    let shader = row.shader;
    if let Some(why) = lacking(&h, &m, shape, what) {
        return Err(VertexError::Lacks(why));
    }
    let mesh = read_shape(&h, b, shape as usize).map_err(|e| bad(e.to_string()))?;
    let unreadable = || bad("its description can't be read".into());
    let Head {
        at,
        desc,
        skinned,
        part,
        own,
        vertices,
        triangles,
    } = head(&h, b, &m, shape).ok_or_else(unreadable)?;
    let count = mesh.positions.len();
    if count == 0 {
        return Err(lacks("has no vertices"));
    }
    let given = match what {
        Channel::Colors(v) => v.len(),
        Channel::Eye(Eye::Each(v)) => v.len(),
        _ => count,
    };
    if given != count {
        return Err(bad(format!("there are {count}, and values for {given}")));
    }
    if own == 0 && !skinned {
        return Err(lacks("has no vertex data beside its positions"));
    }
    let added = what.flag();
    let flags = desc >> 44 & 0xFFF;
    let known = FIELDS.iter().fold(0x400, |a, f| a | f.0);
    let old_size = desc as usize % 16 * 4;
    // Readers skip tangents that have no normals.
    let odd = flags & !known != 0 || flags & 0x18 == 0x10;
    if old_size == 0 || odd || describe(desc, flags) != desc {
        return Err(bad("their layout is not one the game uses".into()));
    }
    if own > 0 && (skinned || vertices != count || own as usize != count * old_size + triangles * 6)
    {
        return Err(bad("the shape's numbers don't fit its data".into()));
    }
    let new = describe(desc, flags | added);
    let value = |i: usize, bytes: &mut [u8]| match what {
        Channel::Color(c) => bytes[..3].copy_from_slice(c),
        Channel::Alpha(a) => bytes[3] = *a,
        Channel::Colors(v) => bytes.copy_from_slice(&v[i]),
        Channel::Eye(e) => {
            let e = match e {
                Eye::Sides => f32::from(u8::from(mesh.positions[i][0] >= 0.0)),
                Eye::All(v) => *v,
                Eye::Each(v) => v[i],
            };
            bytes.copy_from_slice(&e.to_le_bytes());
        }
    };
    let new_size = new as usize % 16 * 4;
    let more = count * (new_size - old_size);
    let fits = |size: usize| match u32::try_from(size + more) {
        Ok(_) => Ok(()),
        Err(_) => Err(bad("there are too many".into())),
    };
    let mut doc = NifDoc::open(b).map_err(|e| bad(e.to_string()))?;
    let mut body = doc.block(shape).to_vec();
    if own > 0 {
        let (from, to) = (at + 16, at + 16 + count * old_size);
        let data = body.get(from..to).ok_or_else(|| lacks("has no vertices"))?;
        let data = records(data, desc, new, added, &value);
        fits(body.len())?;
        put(&mut body, at + 12, &(own + more as u32).to_le_bytes());
        body.splice(from..to, data);
    }
    put(&mut body, at, &new.to_le_bytes());
    doc.set_block(shape, body);
    let mut shaders = vec![shader];
    if own == 0 {
        let part = part.ok_or_else(|| bad("its skin has no partition".into()))?;
        let p = read_skin_partition(&h, b, part as usize).map_err(|e| bad(e.to_string()))?;
        let start = h.offsets()[part as usize];
        let mut body = doc.block(part).to_vec();
        // Partitions, size of the data, size of a record, description, data.
        let (size, to) = (count * old_size, 20 + count * old_size);
        if p.vertex_desc.0 != desc || word(&body, 4) != u32::try_from(size).ok() {
            return Err(bad("the shape and its skin partition disagree".into()));
        }
        for other in m.shapes.iter().filter(|s| s.block != shape) {
            let same = |x: &Head| x.part == Some(part);
            let Some(x) = head(&h, b, &m, other.block).filter(same) else {
                continue;
            };
            if !chosen(other.block) {
                return Err(VertexError::Shared(other.block));
            }
            if x.desc != desc || x.own != 0 {
                return Err(bad("two shapes describe them differently".into()));
            }
            if let Some(why) = lacking(&h, &m, other.block, what) {
                return Err(bad(format!(
                    "block {} has the same ones and {why}",
                    other.block
                )));
            }
            let patched = doc.patch(other.block, x.at, &new.to_le_bytes());
            patched.map_err(|e| bad(e.to_string()))?;
            shaders.push(other.shader);
        }
        for x in &p.partitions {
            put(&mut body, x.vertex_desc_at - start, &new.to_le_bytes());
        }
        let data = records(&body[20..to], desc, new, added, &value);
        fits(body.len())?;
        put(&mut body, 4, &((size + more) as u32).to_le_bytes());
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
