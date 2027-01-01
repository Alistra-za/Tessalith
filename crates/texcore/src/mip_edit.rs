//! Resize a DDS by dropping whole mip levels, without decoding its pixels.

use crate::dds::{read_dds_header, DdsError, DdsFile};

/// Why a DDS mip edit produced no output.
#[derive(Debug, thiserror::Error)]
pub enum Refused {
    #[error("The texture already meets the request.")]
    NothingToDo,
    #[error("Cannot read this texture: {0}")]
    Invalid(#[from] DdsError),
    #[error("Texture arrays are not supported.")]
    Array,
    #[error("Expected a 2D texture or a cube map with six square faces.")]
    InvalidShape,
    #[error("Cannot add mips to a cube map.")]
    Cube,
    #[error("The maximum side must be at least one pixel.")]
    ZeroLimit,
    #[error("The file has no mip small enough to fit.")]
    TooFewMips,
    #[error("Both sides of the new top mip must be multiples of four for block compression.")]
    BlockSize,
    #[error("Cannot compress textures in {0} format.")]
    Compression(&'static str),
    #[error("A variance bake needs linear data.")]
    BakeContent,
    #[error("Cannot bake variance into a floating-point texture (RGBA16F or BC6H).")]
    BakeFloat,
    #[error("Cannot use the normal DDS: {0}")]
    Normal(String),
    #[error("Expected a 2D texture for complex grass.")]
    GrassCube,
    #[error("Cannot add mips to textures in {0} format.")]
    Unsupported(&'static str),
    #[error("{0} stores premultiplied alpha; sdc mip can only resize it")]
    Premultiplied(&'static str),
    #[error("level {level} has {found}. Choose --alpha opaque to discard alpha, --alpha blend for smooth transparency, --alpha cutout for holes or --alpha data for a mask or gloss")]
    AlphaRequired { level: usize, found: &'static str },
}

/// Accept a single 2D texture or one cube with six square faces.
pub fn check_shape(dds: &DdsFile) -> Result<(), Refused> {
    if dds.dx10.is_some_and(|d| d.array_size > 1) {
        return Err(Refused::Array);
    }
    if dds
        .dx10
        .is_some_and(|d| d.dimension != 3 || d.array_size == 0)
        || (dds.is_cubemap && dds.width != dds.height)
    {
        return Err(Refused::InvalidShape);
    }
    Ok(())
}

/// Patch one little-endian field in a validated DDS header.
pub fn patch(header: &mut [u8], at: usize, value: u32) {
    header[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

/// How many top mips must go so the longer side is at most `max_side`. Header only.
pub fn levels_to_drop(dds: &DdsFile, max_side: u32) -> Result<usize, Refused> {
    if max_side == 0 {
        return Err(Refused::ZeroLimit);
    }
    check_shape(dds)?;
    let n = dds
        .levels
        .iter()
        .position(|(w, h, _)| *w <= max_side && *h <= max_side)
        .ok_or(Refused::TooFewMips)?;
    let (w, h, _) = dds.levels[n];
    if n != 0 && dds.format.block_bytes().is_some() && (w % 4 != 0 || h % 4 != 0) {
        return Err(Refused::BlockSize);
    }
    Ok(n)
}

/// Remove the top mips, returning [`Refused::NothingToDo`] if the texture already fits.
pub fn resize(bytes: &[u8], max_side: u32) -> Result<Vec<u8>, Refused> {
    let dds = read_dds_header(bytes, bytes.len() as u64)?;
    let n = levels_to_drop(&dds, max_side)?;
    if n == 0 {
        return Err(Refused::NothingToDo);
    }
    let (w, h, ref top) = dds.levels[n];
    let offset = dds.payload_offset();
    let stride = dds.levels.last().unwrap().2.end;
    let faces = if dds.is_cubemap { 6 } else { 1 };
    let mut out = Vec::with_capacity(offset + faces * (stride - top.start));
    out.extend_from_slice(&bytes[..offset]);
    patch(&mut out, 12, h);
    patch(&mut out, 16, w);
    patch(&mut out, 28, (dds.levels.len() - n) as u32);
    // Writers disagree on pitch versus size even when the flags are set.
    let size = dds.linear_size as usize;
    if size == dds.levels[0].2.len() {
        patch(&mut out, 20, top.len() as u32);
    } else if size == dds.format.level_size(dds.width, 1) {
        patch(&mut out, 20, dds.format.level_size(w, 1) as u32);
    }
    for face in bytes[offset..].chunks_exact(stride).take(faces) {
        out.extend_from_slice(&face[top.start..]);
    }
    Ok(out)
}
