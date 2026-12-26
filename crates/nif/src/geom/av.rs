//! NiObjectNET + NiAVObject prefix at BSVER 100 (nif.xml NiAVObject 3440-3460): name, extra-data refs,
//! controller, flags, translation, rotation, scale, collision object. Shared by the shape reader and the node
//! graph. SSE has no property list (that field is `NI_BS_LTE_FO3`).
use crate::cursor::Cursor;
use crate::NifError;

/// `transform` has the `Mesh.transform` convention: row r is `[s·R[r][0], s·R[r][1], s·R[r][2], t[r]]`.
#[derive(Debug, Clone, PartialEq)]
pub struct AvHead {
    /// The file hides it, with all that is below a node.
    pub hidden: bool,
    pub transform: [[f32; 4]; 3],
    /// The parts of `transform`, as stored.
    pub rotation: [f32; 9],
    pub scale: f32,
}

/// Reads from the start of a block body and leaves the cursor at the first field of the concrete type.
pub fn read_av_head(c: &mut Cursor) -> Result<AvHead, NifError> {
    c.i32()?; // name: no caller reads it, so it is not decoded (Note GB1)
    let n = c.u32()? as usize;
    c.skip(n.saturating_mul(4))?; // extra data refs
    c.i32()?; // controller
    let flags = c.u32()?; // u32 above BSVER 26
    let t = c.f32s::<3>()?;
    let r = c.f32s::<9>()?;
    let s = c.f32()?;
    c.i32()?; // collision object
    Ok(AvHead {
        hidden: flags & 1 != 0,
        rotation: r,
        scale: s,
        transform: [0, 1, 2].map(|i| [r[3 * i] * s, r[3 * i + 1] * s, r[3 * i + 2] * s, t[i]]),
    })
}
