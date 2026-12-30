//! BSTriShape / BSSubIndexTriShape / BSDynamicTriShape at BSVER 100 (nif.xml 8228-8246, 8450-8453; nifly
//! Geometry.cpp 449-600 and NifFile.cpp 2029-2058).
use super::av::read_av_head;
use super::skin_partition::{block_cursor, read_skin_partition, tris};
use super::vertex_desc::{read_vertices, VertexDesc};
use super::Mesh;
use crate::header::Header;
use crate::text::lossy;
use crate::NifError;

/// Decodes one SSE tri-shape block. Skinned shapes with `Data Size == 0`, or without triangles (a few mods left an empty
/// copy of the vertices there), take their vertices and triangles from `Skin → NiSkinInstance/BSDismemberSkinInstance → Skin Partition`.
pub fn read_shape(h: &Header, b: &[u8], block: usize) -> Result<Mesh, NifError> {
    let mut m = read_shape_whole(h, b, block)?;
    let n = m.positions.len();
    m.triangles.retain(|t| t.iter().all(|&i| (i as usize) < n));
    Ok(m)
}

/// [`read_shape`] with the triangles that point past the vertices.
pub(crate) fn read_shape_whole(h: &Header, b: &[u8], block: usize) -> Result<Mesh, NifError> {
    let geo = |msg: String| NifError::Geometry {
        block: block as u32,
        msg,
    };
    if h.bsver != 100 {
        return Err(NifError::NotSkyrim {
            version: 0x1402_0007,
            user: 12,
            bsver: h.bsver,
        });
    }
    if block >= h.sizes.len() {
        return Err(geo("block index out of range".into()));
    }
    let kind = h.kind(block);
    let dynamic = match kind {
        b"BSTriShape" | b"BSSubIndexTriShape" => false,
        b"BSDynamicTriShape" => true,
        other => return Err(geo(format!("{} is not an SSE BSTriShape", lossy(other)))),
    };
    let mut c = block_cursor(h, b, block)?;
    // NiObjectNET + NiAVObject (nif.xml 3440-3460)
    let av = read_av_head(&mut c)?;
    let mut m = Mesh {
        transform: av.transform,
        ..Mesh::default()
    };
    // BSTriShape
    let [x, y, z, radius] = c.f32s::<4>()?;
    let centre = (radius > 0.0).then_some([x, y, z]);
    let skin = c.i32()?;
    c.i32()?; // shader property
    c.i32()?; // alpha property
    let desc = VertexDesc(c.u64()?);
    let num_tris = c.u16()? as usize; // u16 below BSVER 130
    let num_verts = c.u16()? as usize;
    let data_size = c.u32()?;
    if data_size > 0 && (skin == -1 || num_tris > 0) {
        read_vertices(&mut c, desc, num_verts, desc.stride(), &mut m).map_err(geo)?;
        m.triangles = tris(&mut c, num_tris)?;
    } else if skin != -1 {
        c.skip(data_size as usize)?;
        let part = skin_partition_of(h, b, skin).map_err(|e| match e {
            NifError::Geometry { block: sb, msg } => geo(format!("skin block {sb}: {msg}")),
            e => e,
        })?;
        let transform = m.transform;
        m = part.vertices;
        m.transform = transform;
        m.triangles = part
            .partitions
            .into_iter()
            .flat_map(|p| p.triangles_copy)
            .collect();
    }
    // Particle data (SSE only, nifly Geometry.cpp 584-600): uses the head counts
    let particle_size = c.u32()?;
    if particle_size > 0 {
        c.skip(num_verts * 12 + num_tris * 6)?;
    }
    if dynamic {
        // BSDynamicTriShape: Vector4 × (size / 16); xyz = position, w = bitangent X (nifly NifFile.cpp 2048)
        let size = c.u32()? as usize;
        let count = size / 16;
        if count.saturating_mul(16) > c.remaining() {
            return Err(NifError::Truncated {
                at: c.pos(),
                need: size,
            });
        }
        let verts = (0..count)
            .map(|_| c.f32s::<4>())
            .collect::<Result<Vec<_>, _>>()?;
        let n = m
            .positions
            .len()
            .max(m.normals.len())
            .max(m.uvs.len())
            .max(m.bone_weights.len());
        if n != 0 && n != count {
            return Err(geo(format!(
                "dynamic vertex count {count} differs from the vertex data ({n})"
            )));
        }
        m.positions = verts.iter().map(|v| [v[0], v[1], v[2]]).collect();
        for (bt, v) in m.bitangents.iter_mut().zip(&verts) {
            bt[0] = v[3];
        }
    }
    m.centre = centre.filter(|c| c.iter().all(|v| v.is_finite()));
    Ok(m)
}

/// The vertex and triangle counts of [`read_shape`] for a shape whose own block counts none; an error when the skin
/// partition's data doesn't bear them out.
pub fn skin_counts(h: &Header, b: &[u8], block: usize) -> Result<(usize, usize), NifError> {
    let mesh = read_shape(h, b, block)?;
    let bad = |msg: &str| NifError::Geometry {
        block: block as u32,
        msg: msg.into(),
    };
    let (skin, _) = skin_blocks(h, b, block)?.ok_or_else(|| bad("no skin"))?;
    let part = skin_partition_of(h, b, skin as i32)?;
    let told: usize = part.partitions.iter().map(|p| p.triangles_copy.len()).sum();
    // `read_shape` drops the triangles that point past the vertices.
    let fits = part.unread == 0 && mesh.triangles.len() == told;
    if !fits || mesh.positions.is_empty() || mesh.triangles.is_empty() {
        return Err(bad("the skin partition's counts don't fit its data"));
    }
    Ok((mesh.positions.len(), mesh.triangles.len()))
}

/// The skin-to-root transform of a skinned tri-shape (Meshes UI T5b): the inverse of its NiSkinData "Skin
/// Transform" (global to skin space, nif.xml NiTransform: rotation, translation, scale), as a 3×4 row-major matrix
/// in the `Mesh.transform` convention. `Ok(None)` for a shape without a skin.
pub fn skin_to_root(h: &Header, b: &[u8], block: usize) -> Result<Option<[[f32; 4]; 3]>, NifError> {
    let bad = |msg: String| NifError::Geometry {
        block: block as u32,
        msg,
    };
    let Some((_, di)) = skin_blocks(h, b, block)? else {
        return Ok(None);
    };
    let mut d = block_cursor(h, b, di)?;
    let r = d.f32s::<9>()?;
    let t = d.f32s::<3>()?;
    let s = d.f32()?;
    if !(s.is_finite() && s.abs() > f32::EPSILON) {
        return Err(bad(format!("skin transform scale {s}")));
    }
    // p_skin = s·R·p + t, so p = Rᵀ·(p_skin − t) / s (R is a rotation: its inverse is its transpose).
    let rt = |i: usize, j: usize| r[3 * j + i] / s;
    Ok(Some([0, 1, 2].map(|i| {
        let row = [rt(i, 0), rt(i, 1), rt(i, 2)];
        [
            row[0],
            row[1],
            row[2],
            -(row[0] * t[0] + row[1] * t[1] + row[2] * t[2]),
        ]
    })))
}

/// The bones of a skin, in the order its vertices count them.
#[derive(Debug, Clone, PartialEq)]
pub struct Skin {
    /// Node blocks, as the file names them.
    pub bones: Vec<i32>,
    /// From the space of the vertices to that of the bone.
    pub to_bone: Vec<[[f32; 4]; 3]>,
}

/// `Ok(None)` for a shape without a skin.
pub fn read_skin(h: &Header, b: &[u8], block: usize) -> Result<Option<Skin>, NifError> {
    let Some((si, di)) = skin_blocks(h, b, block)? else {
        return Ok(None);
    };
    let bad = |msg: &str| NifError::Geometry {
        block: block as u32,
        msg: msg.into(),
    };
    let mut c = block_cursor(h, b, si)?;
    c.skip(12)?; // skin data, skin partition, skeleton root
    let n = c.u32()? as usize;
    if n > c.remaining() / 4 {
        return Err(bad("the skin names more bones than it holds"));
    }
    let bones = (0..n).map(|_| c.i32()).collect::<Result<_, _>>()?;
    let mut d = block_cursor(h, b, di)?;
    d.skip(52)?; // the skin's own transform
    if d.u32()? as usize != n {
        return Err(bad("the skin and its data count different bones"));
    }
    let weights = d.u8()? != 0;
    // `n` is no more than the bones just read.
    let mut to_bone = Vec::with_capacity(n);
    for _ in 0..n {
        let r = d.f32s::<9>()?;
        let t = d.f32s::<3>()?;
        let s = d.f32()?;
        d.skip(16)?; // bounding sphere
        let vertices = d.u16()? as usize;
        d.skip(if weights { 6 * vertices } else { 0 })?;
        to_bone.push([0, 1, 2].map(|i| [r[3 * i] * s, r[3 * i + 1] * s, r[3 * i + 2] * s, t[i]]));
    }
    Ok(Some(Skin { bones, to_bone }))
}

/// Where the bones put vertex `i`, as the shader does it: `bones` are place × `to_bone`.
pub fn bend(m: &Mesh, i: usize, bones: &[[[f32; 4]; 3]]) -> [f32; 3] {
    let p = m.positions[i];
    let none = ([1.0, 0.0, 0.0, 0.0], [0; 4]);
    let of = m.bone_weights.get(i).zip(m.bone_indices.get(i));
    let (weights, indices) = of.map_or(none, |(w, i)| (*w, *i));
    let mut out = [0.0; 3];
    for (w, k) in weights.iter().zip(indices) {
        let own = [p[0], p[1], p[2]];
        let at = bones.get(usize::from(k)).map_or(own, |t| {
            t.map(|t| t[0] * p[0] + t[1] * p[1] + t[2] * p[2] + t[3])
        });
        (0..3).for_each(|c| out[c] += w * at[c]);
    }
    out
}

/// The skin instance and the skin data of a tri-shape; None without a skin.
fn skin_blocks(h: &Header, b: &[u8], block: usize) -> Result<Option<(usize, usize)>, NifError> {
    let bad = |msg: String| NifError::Geometry {
        block: block as u32,
        msg,
    };
    let mut c = block_cursor(h, b, block)?;
    read_av_head(&mut c)?;
    c.skip(16)?; // bounding sphere
    let skin = c.i32()?;
    if skin == -1 {
        return Ok(None);
    }
    let in_range = |r: i32| usize::try_from(r).ok().filter(|&i| i < h.sizes.len());
    let si = in_range(skin).ok_or_else(|| bad(format!("skin ref {skin} out of range")))?;
    match h.kind(si) {
        b"NiSkinInstance" | b"BSDismemberSkinInstance" => {}
        other => return Err(bad(format!("skin ref points at {}", lossy(other)))),
    }
    let data = block_cursor(h, b, si)?.i32()?;
    let di = in_range(data).ok_or_else(|| bad(format!("skin data ref {data} out of range")))?;
    if h.kind(di) != b"NiSkinData" {
        return Err(bad(format!(
            "skin data ref points at {}",
            crate::text::label(&lossy(h.kind(di)))
        )));
    }
    Ok(Some((si, di)))
}

fn skin_partition_of(
    h: &Header,
    b: &[u8],
    skin: i32,
) -> Result<super::skin_partition::SkinPartition, NifError> {
    let bad = |msg: String| NifError::Geometry {
        block: skin as u32,
        msg,
    };
    let si = usize::try_from(skin)
        .ok()
        .filter(|&i| i < h.sizes.len())
        .ok_or_else(|| bad(format!("skin ref {skin} out of range")))?;
    match h.kind(si) {
        b"NiSkinInstance" | b"BSDismemberSkinInstance" => {}
        other => return Err(bad(format!("skin ref points at {}", lossy(other)))),
    }
    let mut c = block_cursor(h, b, si)?;
    c.i32()?; // NiSkinData
    let p = c.i32()?;
    let pi = usize::try_from(p)
        .ok()
        .filter(|&i| i < h.sizes.len())
        .ok_or_else(|| bad(format!("skin partition ref {p} out of range")))?;
    read_skin_partition(h, b, pi)
}
