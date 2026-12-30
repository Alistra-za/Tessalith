//! One shape as plain lists of numbers, as the file stores them (Note KR).
use crate::geom::skin_partition::read_skin_partition;
use crate::geom::{read_shape, Mesh};
use crate::graph::{place, Mat3x4, NodeGraph};
use crate::header::Header;
use crate::model::NifModel;
use crate::props::decode_effect;
use crate::schema::{self, Node, Value};
use crate::shape_head::ShapeKind;
use crate::text::lossy;

/// Row by row: `p' = m[..3][..3] · p + m[..3][3]`.
pub type Mat4 = [[f32; 4]; 4];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SkinArrays {
    /// Their names, in the order of the weights' columns. A name can be there twice.
    pub bones: Vec<String>,
    /// Vertices x bones.
    pub weights: Vec<f32>,
    /// From the space of the vertices to that of each bone.
    pub skin2bone: Vec<Mat4>,
    pub root2skin: Mat4,
}

/// Every list is empty or as long as `positions`; no transform is applied.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShapeArrays {
    pub positions: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub normals: Vec<[f32; 3]>,
    /// Along the V of the UVs, as the file names it.
    pub tangents: Vec<[f32; 3]>,
    pub bitangents: Vec<[f32; 3]>,
    /// 0 to 1, alpha last.
    pub colors: Vec<[f32; 4]>,
    pub eye: Vec<f32>,
    pub triangles: Vec<[i32; 3]>,
    pub skin: Option<SkinArrays>,
    /// The body part of each triangle, -1 when the file doesn't say; empty for a shape without body parts.
    pub part: Vec<i32>,
    /// Shape to root.
    pub world: Mat4,
    /// The path in its first texture slot, as stored; empty without one.
    pub diffuse: String,
}

impl ShapeArrays {
    /// How many values it holds, a letter of a text as one.
    pub fn values(&self) -> usize {
        let skin = self.skin.as_ref().map_or(0, |s| {
            let wide = s.bones.iter().map(String::len).max().unwrap_or(0);
            s.weights.len() + (wide + 16) * s.bones.len()
        });
        let four = self.colors.len() * 4 + self.uvs.len() * 2 + self.eye.len();
        let three = [
            &self.positions,
            &self.normals,
            &self.tangents,
            &self.bitangents,
        ];
        let three = three.iter().map(|v| v.len() * 3).sum::<usize>();
        let part = self.triangles.len() * 3 + self.part.len();
        skin + four + three + part + self.diffuse.len()
    }
}

pub(crate) fn field<'a>(nodes: &'a [Node], name: &str) -> Option<&'a Node> {
    nodes.iter().find(|n| n.name == name)
}

pub(crate) fn int(nodes: &[Node], name: &str) -> Option<i64> {
    match field(nodes, name)?.value {
        Value::Int(v) => Some(v),
        Value::Uint(v) | Value::Named { raw: v, .. } => i64::try_from(v).ok(),
        Value::Ref { to, .. } => Some(to.into()),
        _ => None,
    }
}

/// The fields of each element that was read.
fn items<'a>(nodes: &'a [Node], name: &str) -> impl Iterator<Item = &'a [Node]> {
    let items = match field(nodes, name).map(|n| &n.value) {
        Some(Value::Array { items, .. }) => &items[..],
        _ => &[],
    };
    items.iter().map(|n| match &n.value {
        Value::Struct(f) => &f[..],
        _ => &[],
    })
}

/// A block read by the layout table, for the places of its arrays; the table is too slow for their values.
pub(crate) struct Block<'a> {
    pub bytes: &'a [u8],
    pub fields: Vec<Node>,
}

impl<'a> Block<'a> {
    pub fn read(
        h: &Header,
        b: &'a [u8],
        block: i64,
        max_items: usize,
    ) -> Result<Block<'a>, String> {
        let i = usize::try_from(block).map_err(|_| "it isn't there")?;
        let fields = schema::read(h, b, i, max_items).map_err(|e| format!("block {i}: {e}"))?;
        let at = h.offsets[i];
        let bytes = &b[at..at + h.sizes[i] as usize];
        Ok(Block { bytes, fields })
    }

    pub fn raw(&self, n: Option<&Node>) -> &'a [u8] {
        n.map_or(&[], |n| &self.bytes[n.at..n.at + n.len])
    }

    pub fn floats<const N: usize>(&self, name: &str) -> Vec<[f32; N]> {
        let v = floats(self.raw(field(&self.fields, name)));
        v.as_chunks().0.to_vec()
    }
}

fn floats(b: &[u8]) -> Vec<f32> {
    let four = b.as_chunks().0;
    four.iter().map(|x| f32::from_le_bytes(*x)).collect()
}

fn whole(m: &Mat3x4) -> Mat4 {
    [m[0], m[1], m[2], [0.0, 0.0, 0.0, 1.0]]
}

/// The first 52 bytes: rotation, translation, scale.
pub(crate) fn transform(b: &[u8]) -> Result<Mat4, String> {
    let v = floats(b.get(..52).ok_or("its skin data ends early")?);
    let row = |i: usize| {
        let s = v[12];
        [v[3 * i] * s, v[3 * i + 1] * s, v[3 * i + 2] * s, v[9 + i]]
    };
    Ok(whole(&[row(0), row(1), row(2)]))
}

/// The arrays of shape block `shape`. The error completes "shape X ..."; it is one when the weights and the names of the
/// bones are more than `room` values: a small file can name many bones and many vertices.
pub fn shape_arrays(
    h: &Header,
    b: &[u8],
    m: &NifModel,
    g: &NodeGraph,
    shape: u32,
    room: usize,
) -> Result<ShapeArrays, String> {
    let model = m.shape(shape).ok_or("isn't a shape")?;
    use ShapeKind::*;
    let mut out = match model.kind {
        NiTriStrips => return Err("is made of strips, which are not exported".into()),
        NiParticleSystem | BSStripParticleSystem => return Err("is a particle system".into()),
        // By the type, not by the version of the file: SE files hold old shapes too.
        BSTriShape | BSSubIndexTriShape | BSDynamicTriShape | BSMeshLODTriShape => {
            new_shape(h, b, shape, room)
        }
        NiTriShape | BSLODTriShape | BSSegmentedTriShape => old_shape(h, b, shape, room),
    }
    .map_err(|e| format!("can't be read: {e}"))?;
    if out.positions.is_empty() {
        return Err("has no vertices".into());
    }
    let world = place(g, h, b, shape).ok_or("has no transform that can be read")?;
    out.world = whole(&world);
    out.diffuse = diffuse(h, b, m, model.shader).unwrap_or_default();
    Ok(out)
}

fn diffuse(h: &Header, b: &[u8], m: &NifModel, shader: Option<u32>) -> Option<String> {
    let shader = shader?;
    if let Some(l) = m.lighting.get(&shader) {
        return Some(lossy(m.texsets.get(&l.texture_set?)?.raw.slots.first()?));
    }
    Some(
        decode_effect(h, b, shader as usize)
            .ok()?
            .source
            .raw
            .to_string(),
    )
}

fn new_shape(h: &Header, b: &[u8], shape: u32, room: usize) -> Result<ShapeArrays, String> {
    let m = read_shape(h, b, shape as usize).map_err(|e| e.to_string())?;
    let s = Block::read(h, b, shape.into(), 0)?;
    let skin = int(&s.fields, "Skin").filter(|s| *s >= 0);
    let (skin, part) = match skin {
        None => (None, vec![]),
        Some(i) => {
            let from = skin_blocks(h, b, i)?;
            let part = parts(h, b, &from.0, &m);
            // The weights of the records, never those of NiSkinData: they differ in one of twelve vanilla shapes.
            let (names, at) = (&m.bone_indices, &m.bone_weights);
            let four = names.iter().zip(at).enumerate();
            let each = four.flat_map(|(v, (n, w))| {
                let of = move |k: usize| (v, usize::from(n[k]), w[k]);
                (0..4).map(of).filter(|x| x.2 != 0.0)
            });
            let each = each.collect::<Vec<_>>();
            (
                Some(skinned(h, &from, b, m.positions.len(), each, room)?),
                part,
            )
        }
    };
    let share = |c: &[u8; 4]| c.map(|v| f32::from(v) / 255.0);
    Ok(ShapeArrays {
        colors: m.colors.iter().map(share).collect(),
        triangles: m.triangles.iter().map(|t| t.map(i32::from)).collect(),
        positions: m.positions,
        uvs: m.uvs,
        normals: m.normals,
        tangents: m.tangents,
        bitangents: m.bitangents,
        eye: m.eye,
        skin,
        part,
        ..ShapeArrays::default()
    })
}

fn old_shape(h: &Header, b: &[u8], shape: u32, room: usize) -> Result<ShapeArrays, String> {
    let s = Block::read(h, b, shape.into(), 0)?;
    let data = int(&s.fields, "Data").filter(|d| *d >= 0);
    let d = Block::read(h, b, data.ok_or("it has no data")?, 0)?;
    let positions = d.floats::<3>("Vertices");
    let n = positions.len();
    let mut uvs = d.floats::<2>("UV Sets");
    uvs.truncate(n);
    let indices = d.raw(field(&d.fields, "Triangles")).as_chunks().0;
    let indices = indices.iter().map(|x| u16::from_le_bytes(*x).into());
    let indices: Vec<i32> = indices.collect();
    let mut triangles = indices.as_chunks::<3>().0.to_vec();
    triangles.retain(|t| t.iter().all(|i| (*i as usize) < n));
    let skin = match int(&s.fields, "Skin Instance").filter(|s| *s >= 0) {
        None => None,
        Some(i) => {
            let from = skin_blocks(h, b, i)?;
            let mut each = vec![];
            for (bone, f) in items(&from.1.fields, "Bone List").enumerate() {
                let of = from.1.raw(field(f, "Vertex Weights"));
                for [v, v2, w @ ..] in of.as_chunks::<6>().0 {
                    let v = u16::from_le_bytes([*v, *v2]);
                    each.push((usize::from(v), bone, f32::from_le_bytes(*w)));
                }
            }
            if each.is_empty() {
                return Err("its skin data has no weights".into());
            }
            Some(skinned(h, &from, b, n, each, room)?)
        }
    };
    let out = ShapeArrays {
        normals: d.floats("Normals"),
        tangents: d.floats("Tangents"),
        bitangents: d.floats("Bitangents"),
        colors: d.floats("Vertex Colors"),
        positions,
        uvs,
        triangles,
        skin,
        ..ShapeArrays::default()
    };
    Ok(out)
}

/// The skin's own block and its data, each with the fields of every bone.
fn skin_blocks<'a>(h: &Header, b: &'a [u8], skin: i64) -> Result<(Block<'a>, Block<'a>), String> {
    // A count is 16 bits for body parts, and no vertex can name a bone past that.
    let s = Block::read(h, b, skin, usize::from(u16::MAX))?;
    let data = int(&s.fields, "Data").filter(|d| *d >= 0);
    let bones = s.raw(field(&s.fields, "Bones")).len() / 4;
    let d = Block::read(h, b, data.ok_or("its skin has no data")?, bones)?;
    Ok((s, d))
}

/// `each` is a vertex, a bone and a weight.
fn skinned(
    h: &Header,
    (s, d): &(Block, Block),
    b: &[u8],
    vertices: usize,
    each: Vec<(usize, usize, f32)>,
    room: usize,
) -> Result<SkinArrays, String> {
    let named = s.raw(field(&s.fields, "Bones")).as_chunks().0.iter();
    let named = named.map(|x| i32::from_le_bytes(*x));
    let name = |block: i32| {
        let net = crate::net::read_net(h, b, usize::try_from(block).ok()?).ok()?;
        h.string(net.name)
    };
    let bones: Vec<&[u8]> = named.map(|n| name(n).unwrap_or_default()).collect();
    let n = bones.len();
    let wide = bones.iter().map(|b| b.len()).max().unwrap_or(0);
    if (vertices + wide) * n > room {
        return Err(format!("{vertices} vertices with {n} bones are too many, or the names of the bones are too long"));
    }
    let mut weights = vec![0.0; vertices * n];
    for (v, bone, w) in each {
        if v >= vertices || bone >= n {
            return Err(format!("vertex {v} hangs on bone {bone} of {n}"));
        }
        weights[v * n + bone] += w;
    }
    let own = items(&d.fields, "Bone List").map(|f| {
        let at = f.first().map_or(0, |n| n.at);
        transform(&d.bytes[at..])
    });
    let skin2bone = own.collect::<Result<Vec<_>, _>>()?;
    if skin2bone.len() != n {
        return Err("its skin and the data of it count different bones".into());
    }
    Ok(SkinArrays {
        bones: bones.into_iter().map(lossy).collect(),
        weights,
        skin2bone,
        root2skin: transform(d.bytes)?,
    })
}

/// The body part of each triangle of `m`, which has those of the partitions one after the other.
fn parts(h: &Header, b: &[u8], s: &Block, m: &Mesh) -> Vec<i32> {
    if field(&s.fields, "Partitions").is_none() {
        return vec![];
    }
    let ids = items(&s.fields, "Partitions").map(|f| int(f, "Body Part"));
    let ids: Vec<i64> = ids.map(|i| i.unwrap_or(-1)).collect();
    let from = int(&s.fields, "Skin Partition").and_then(|i| usize::try_from(i).ok());
    let from = from.and_then(|i| read_skin_partition(h, b, i).ok());
    let unknown = vec![-1; m.triangles.len()];
    let Some(from) = from else { return unknown };
    let inside = |t: &&[u16; 3]| t.iter().all(|i| usize::from(*i) < m.positions.len());
    let each = from.partitions.iter().enumerate().flat_map(|(i, p)| {
        let id = ids.get(i).map_or(-1, |id| *id as i32);
        let kept = p.triangles_copy.iter().filter(inside);
        kept.map(move |t| (*t, id))
    });
    let (triangles, out): (Vec<_>, Vec<_>) = each.unzip();
    match triangles == m.triangles {
        true => out,
        false => unknown,
    }
}
