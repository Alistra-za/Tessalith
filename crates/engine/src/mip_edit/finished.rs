//! Finished DDS surfaces retain their stored codes through the encoder boundary.
use super::{encode_level, profile, Content, Effort, EncodeCtx, EncoderInput, Refused};
use crate::{config::AlphaPolicy, encode, grass};
use texcore::{
    dds::{
        header_bytes_with, level_size, read_dds_header, resolve_header, DdsDesc, DdsPixelFormat,
        Format, HeaderForm,
    },
    decode::{decode_input_level, decode_input_level_rgba, Decoded},
    image::Rgba32F,
    mip_edit::{check_shape, patch},
};

fn destination(source: DdsPixelFormat) -> Result<(Format, bool), Refused> {
    use DdsPixelFormat::*;
    let name = match source {
        Rgba8 { srgb } | Bgra8 { srgb } => return Ok((Format::Bc7, srgb)),
        Bgrx8 | Rgb8 => return Ok((Format::Bc7, false)),
        Rg8 => return Ok((Format::Bc5, false)),
        R8 => return Ok((Format::Bc4, false)),
        Bc1 { .. } => "BC1",
        Bc2 { .. } => "BC2",
        Bc3 { .. } => "BC3",
        Bc4 => "BC4",
        Bc5 => "BC5",
        Bc6hUf16 => "BC6H UF16",
        Bc6hSf16 => "BC6H SF16",
        Bc7 { .. } => "BC7",
        La8 => "A8L8",
        R16 => "L16",
        Rgba16f => "RGBA16F",
        Rgba32f => "RGBA32F",
    };
    Err(Refused::Compression(name))
}

/// Compress every stored level of a 2D or cube DDS independently. Content
/// selects error weights only, even for opaque colour or premultiplied input.
pub fn compress(bytes: &[u8], content: Content, effort: Effort) -> Result<Vec<u8>, Refused> {
    let dds = read_dds_header(bytes, bytes.len() as u64)?;
    check_shape(&dds)?;
    let (format, srgb) = destination(dds.format)?;
    if !dds.width.is_multiple_of(4) || !dds.height.is_multiple_of(4) {
        return Err(Refused::BlockSize);
    }
    let desc = DdsDesc {
        width: dds.width,
        height: dds.height,
        format,
        srgb,
        header: resolve_header(format, srgb, HeaderForm::Auto),
    };
    let mut out = header_bytes_with(&desc, dds.levels.len() as u32, dds.is_cubemap)?;
    if let Some(dx) = dds.dx10 {
        patch(&mut out, 144, dx.misc2);
    }
    let faces = if dds.is_cubemap { 6 } else { 1 };
    let stride = dds.levels.last().unwrap().2.end;
    let data = &bytes[dds.payload_offset()..][..faces * stride];
    let mut p = profile(content, format, effort);
    p.format = format;
    // Only the tangent normal route distinguishes opaque from data alpha.
    // One nonopaque texel anywhere excludes the file from NormalRemove.
    p.alpha.policy = if matches!(content, Content::Normal)
        && (!crate::dds_report::carries_alpha(dds.format)
            || data.as_chunks::<4>().0.iter().all(|q| q[3] == 255))
    {
        AlphaPolicy::Remove
    } else {
        AlphaPolicy::Data
    };
    let ctx = EncodeCtx {
        route: encode::profile_route(&p, "", effort, true),
        ..Default::default()
    };
    out.reserve(
        faces
            * dds
                .levels
                .iter()
                .map(|(w, h, _)| level_size(format, *w, *h))
                .sum::<usize>(),
    );
    for face in data.chunks_exact(stride) {
        for &(w, h, ref r) in &dds.levels {
            let Decoded::Ldr(codes) = decode_input_level(dds.format, w, h, &face[r.clone()])?
            else {
                unreachable!("only byte formats admitted")
            };
            out.extend_from_slice(
                &encode_level(&EncoderInput::Ldr(codes), w, h, &p, &ctx)
                    .expect("no cancellation token"),
            );
        }
    }
    Ok(out)
}

/// Test the 2D top level against the export's complex grass pixel criteria.
pub fn is_complex_grass(bytes: &[u8]) -> Result<bool, Refused> {
    use DdsPixelFormat::*;
    let dds = read_dds_header(bytes, bytes.len() as u64)?;
    check_shape(&dds)?;
    if dds.is_cubemap {
        return Err(Refused::GrassCube);
    }
    let (width, height, ref r) = dds.levels[0];
    if width.checked_mul(2) != Some(height) {
        return Ok(false);
    }
    let fmt = dds.format;
    // Zero-filled blue and replicated grey can both pass the unit-vector test.
    if matches!(fmt, Bc5 | Rg8 | Bc4 | R8 | R16 | La8) {
        return Ok(false);
    }
    let data = &bytes[dds.payload_offset()..][r.clone()];
    // A partial last block still has four rows. CS reads the last real row.
    let corner = if let Some(size) = fmt.block_bytes() {
        let y = (height - 1) as usize;
        let start = (y / 4) * width.div_ceil(4) as usize * size;
        decode_input_level_rgba(fmt, 4, 4, &data[start..start + size])?[(y % 4) * 4]
    } else {
        let start = fmt.level_size(width, height - 1);
        decode_input_level_rgba(fmt, 1, 1, &data[start..])?[0]
    };
    if grass::unit_err([corner[0], corner[1], corner[2]]) >= grass::CS_GRASS_THRESHOLD {
        return Ok(false);
    }
    let px = decode_input_level_rgba(fmt, width, height, data)?;
    Ok(grass::facts(&Rgba32F { width, height, px }).is_some_and(grass::passes_thresholds))
}
