//! LAYER 1: SSE BSTriShape geometry for the 3D preview (plan B5a; 01 §Recommendation). LE meshes are never
//! rendered (00 §6.5), so NiTriShapeData is not decoded.
pub mod av;
mod bstrishape;
pub mod skin_partition;
mod vertex_desc;

pub use av::{read_av_head, AvHead};
pub(crate) use bstrishape::read_shape_whole;
pub use bstrishape::{bend, read_shape, read_skin, skin_counts, skin_to_root, Skin};
pub use vertex_desc::{Attr, VertexDesc};

/// One shape's vertex streams. Every non-empty stream has one entry per position. `bitangents` and
/// `tangents` are present together (Normals + Tangents set). `triangles` index `positions`; triangles with
/// an out-of-range index are dropped (nifly `RemoveInvalidTris`).
#[derive(Debug, Clone, PartialEq)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub normals: Vec<[f32; 3]>,
    pub tangents: Vec<[f32; 3]>,
    pub bitangents: Vec<[f32; 3]>,
    pub colors: Vec<[u8; 4]>,
    pub bone_weights: Vec<[f32; 4]>,
    pub bone_indices: Vec<[u8; 4]>,
    pub eye: Vec<f32>,
    pub triangles: Vec<[u16; 3]>,
    /// The middle of the stored bounding sphere, in the space of `positions`: the game sorts see-through shapes by it,
    /// and authors move it to win that sort. `None` for a shape without one (radius 0, or a kind that keeps it elsewhere).
    pub centre: Option<[f32; 3]>,
    /// The shape's local (parent-space) transform as a 3×4 row-major matrix: `p' = R·(s·p) + t`, where row r
    /// is `[s·R[r][0], s·R[r][1], s·R[r][2], t[r]]` and R's rows are the file's consecutive float triples
    /// (nifly `Matrix3::rows`, `MatTransform::ApplyTransform`). Parent NiNode transforms are not applied.
    pub transform: [[f32; 4]; 3],
}

impl Default for Mesh {
    fn default() -> Self {
        Mesh {
            positions: vec![],
            uvs: vec![],
            normals: vec![],
            tangents: vec![],
            bitangents: vec![],
            colors: vec![],
            bone_weights: vec![],
            bone_indices: vec![],
            eye: vec![],
            triangles: vec![],
            centre: None,
            transform: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
        }
    }
}

/// Note IW8: a NaN, infinite or overflowing coordinate would give the camera invalid or overflowing bounds; 1e18
/// keeps squares finite.
pub fn usable(v: f32) -> bool {
    v.is_finite() && v.abs() <= 1.0e18
}

/// The `Mesh` invariant the renderer relies on (B5a carried minor): non-empty positions, every non-empty
/// stream as long as `positions`, `tangents`/`bitangents` together, every triangle index in range.
/// A violation is a per-shape error, never a panic.
pub fn validate(m: &Mesh) -> Result<(), String> {
    let n = m.positions.len();
    if n == 0 {
        return Err("no vertex positions".into());
    }
    let streams = [
        ("uvs", m.uvs.len()),
        ("normals", m.normals.len()),
        ("tangents", m.tangents.len()),
        ("bitangents", m.bitangents.len()),
        ("colors", m.colors.len()),
        ("bone weights", m.bone_weights.len()),
        ("bone indices", m.bone_indices.len()),
        ("eye data", m.eye.len()),
    ];
    for (name, len) in streams {
        if len != 0 && len != n {
            return Err(format!("{name}: {len} entries for {n} positions"));
        }
    }
    if m.tangents.len() != m.bitangents.len() {
        return Err("tangents and bitangents differ in length".into());
    }
    if m.bone_weights.len() != m.bone_indices.len() {
        return Err("bone weights and bone indices differ in length".into());
    }
    if let Some(i) = m
        .positions
        .iter()
        .position(|p| !p.iter().all(|&v| usable(v)))
    {
        return Err(format!("vertex {i} is not a usable position"));
    }
    if let Some(t) = m
        .triangles
        .iter()
        .find(|t| t.iter().any(|&i| i as usize >= n))
    {
        return Err(format!("triangle {t:?} indexes past {n} vertices"));
    }
    if m.triangles.is_empty() {
        return Err("no triangles".into());
    }
    Ok(())
}
