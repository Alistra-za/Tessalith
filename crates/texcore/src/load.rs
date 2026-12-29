//! Load PNG/TGA/TIFF/BMP/JPEG/WebP/OpenEXR/Radiance HDR and Photoshop PSD and PSB into float RGBA.
//!
//! Values are stored exactly as decoded (`k / 255.0` for 8-bit, `k / 65535.0` for 16-bit);
//! no colour-space conversion happens here, the sRGB decode is done later in preprocess.
//! Embedded ICC profiles are detected and ignored (DECISIONS S8).
use crate::image::{Rgba32F, SourceInfo};
use image::metadata::Orientation;
use image::ImageDecoder;
use std::path::{Path, PathBuf};

/// Largest accepted width or height (D3D11 texture limit).
pub const MAX_DIM: u32 = 16384;

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("{}: dimension {dim} exceeds {MAX_DIM} (D3D11 limit)", path.display())]
    TooLarge { path: PathBuf, dim: u32 },
    #[error("{}: {msg}", path.display())]
    Decode { path: PathBuf, msg: String },
}

/// What `load_image_meta` learns besides the pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SourceMeta {
    /// DXGI format of a DDS input (DECISIONS S6); `None` for images.
    pub dds_dxgi: Option<u32>,
    /// A single cube DDS (DECISIONS DS7): the image is its six mip-0 faces side by side, a 6:1 strip.
    pub dds_cube: bool,
    /// The RGB of an OpenEXR with alpha as stored (straight), recorded while it was un-premultiplied; `None` when the
    /// load did not un-premultiply (no EXR, no alpha, or `exr_straight`).
    pub exr_stored: Option<ExrStored>,
}

/// Per channel R, G, B of an un-premultiplied OpenEXR's stored values: the smallest and the largest finite value (as
/// `f32::to_bits`, so [`SourceMeta`] keeps `Eq`; 0 when a channel has no finite value) and the count of NaN and
/// infinite values.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExrStored {
    pub min_bits: [u32; 3],
    pub max_bits: [u32; 3],
    pub nonfinite: [u64; 3],
    pub differing_pairs: u8,
}

impl ExrStored {
    /// The smallest finite stored value of R, G and B.
    pub fn min(&self) -> [f32; 3] {
        self.min_bits.map(f32::from_bits)
    }

    /// The largest finite stored value of R, G and B.
    pub fn max(&self) -> [f32; 3] {
        self.max_bits.map(f32::from_bits)
    }
}

/// Decode `path` to float RGBA. The dimension limit is checked from the header before the float pixel buffer is
/// decoded or allocated; a DDS input is first read whole into memory (its file bytes), then checked.
pub fn load_image(path: &Path) -> Result<(Rgba32F, SourceInfo), LoadError> {
    load_image_as(path, false)
}

/// `load_image`; `exr_straight` reads an OpenEXR with alpha as straight alpha (as stored) instead of
/// un-premultiplying it (`alpha.exr_straight`, Note BQ15).
pub fn load_image_as(path: &Path, exr_straight: bool) -> Result<(Rgba32F, SourceInfo), LoadError> {
    load_meta(path, exr_straight, false).map(|(img, info, _)| (img, info))
}

/// `load_image`, with the ICC flag and a DDS input's DXGI format. A `.dds` path is read as a DDS (mip 0).
pub fn load_image_meta(path: &Path) -> Result<(Rgba32F, SourceInfo, SourceMeta), LoadError> {
    load_meta(path, false, true)
}

fn load_meta(
    path: &Path,
    exr_straight: bool,
    want_meta: bool,
) -> Result<(Rgba32F, SourceInfo, SourceMeta), LoadError> {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dds"))
    {
        return load_dds(path);
    }
    // By content, like the `image` decoders below: a PSD reads as its merged image (`psd`).
    if crate::psd::sniff(path) {
        return load_psd(path);
    }
    if let Some(msg) = unread_format(path) {
        return Err(LoadError::Decode {
            path: path.to_path_buf(),
            msg,
        });
    }
    let reader = image::ImageReader::open(path)
        .and_then(image::ImageReader::with_guessed_format)
        .map_err(|e| LoadError::Decode {
            path: path.to_path_buf(),
            msg: e.to_string(),
        })?;
    decode(reader, path, exr_straight, want_meta)
}

/// Note FM: Krita (`.kra`) and OpenRaster (`.ora`) files are discovered but not read. The name decides, so the
/// source is reported (`IN-DECODE`) with the way out instead of being skipped silently.
fn unread_format(path: &Path) -> Option<String> {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("kra") || e.eq_ignore_ascii_case("ora"))
        .then(|| "Krita and OpenRaster files are not read; export the image as PNG".into())
}

/// What the png crate may allocate besides the image (DECISIONS AV1): its line buffer and ancillary chunks, the
/// iCCP profile inflated among them. The decoded pixels do not count against it.
const PNG_METADATA_BUDGET: u64 = 64 << 20;

/// The explicit MAX_DIM header check bounds the image, so the crate's default 512 MiB allocation cap (which
/// rejects valid 16384 px images) is lifted. A PNG keeps a bound: `max_alloc` is also what its iCCP inflates
/// under (png 0.18 `decompress_to_vec_bounded`), parsed before any size is known (audit 2026-10-15 item 1).
fn lift_limits<R: std::io::BufRead + std::io::Seek>(reader: &mut image::ImageReader<R>) {
    let mut limits = image::Limits::no_limits();
    if reader.format() == Some(image::ImageFormat::Png) {
        limits.max_alloc = Some(PNG_METADATA_BUDGET);
    }
    reader.limits(limits);
}

/// Width, height and decoded bytes per texel of an image file, from its header, by the decoder its content picks
/// (the one [`load_image`] decodes with). `None` when the header cannot be read or a side exceeds [`MAX_DIM`]; a DDS
/// or PSD is not read here. A caller sizes a decode with this instead of opening an `image` reader itself: a second
/// crate that opens one compiles every decoder a second time (Note HX8).
pub fn decoded_header(path: &Path) -> Option<(u32, u32, u8)> {
    let mut reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    lift_limits(&mut reader);
    let format = reader.format();
    let mut decoder = reader.into_decoder().ok()?;
    let (_, (w, h)) = oriented(format, &mut decoder);
    // A hostile header must not overflow a caller's size product; the load refuses a file this large anyway (review M1).
    (w.max(h) <= MAX_DIM).then(|| (w, h, decoder.color_type().bytes_per_pixel()))
}

/// The orientation tag of a JPEG or TIFF, all eight values, and the size the picture has once turned by it (Note SD2).
/// Every size and pixel read goes by the turned picture. Other formats are read as stored.
fn oriented(
    format: Option<image::ImageFormat>,
    decoder: &mut impl ImageDecoder,
) -> (Orientation, (u32, u32)) {
    use image::ImageFormat::{Jpeg, Tiff};
    let o = match format {
        // A tag that can't be read is none: the pixels still load.
        Some(Jpeg | Tiff) => decoder.orientation().unwrap_or(Orientation::NoTransforms),
        _ => Orientation::NoTransforms,
    };
    let (w, h) = decoder.dimensions();
    let quarter = matches!(
        o,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    (o, if quarter { (h, w) } else { (w, h) })
}

/// Decode with the `image` decoder `reader` picked, MAX_DIM-checked from its header first.
/// An OpenEXR with alpha is un-premultiplied (OpenEXR stores premultiplied colour; trace-debug #30, Note BQ15):
/// RGB / A where A > 0, unclamped; A = 0 texels stay as stored. `exr_straight` skips it. While it un-premultiplies, the
/// stored RGB minima, maxima and non-finite counts go into [`SourceMeta::exr_stored`].
fn decode<R: std::io::BufRead + std::io::Seek>(
    mut reader: image::ImageReader<R>,
    path: &Path,
    exr_straight: bool,
    want_meta: bool,
) -> Result<(Rgba32F, SourceInfo, SourceMeta), LoadError> {
    let err = |e: image::ImageError| LoadError::Decode {
        path: path.to_path_buf(),
        msg: e.to_string(),
    };
    let format = reader.format();
    let exr = format == Some(image::ImageFormat::OpenExr);
    lift_limits(&mut reader);
    let mut decoder = reader.into_decoder().map_err(err)?;
    // Checked on the decoder chosen by content (the one that allocates), not one chosen by extension.
    let (w, h) = decoder.dimensions();
    if w.max(h) > MAX_DIM {
        return Err(LoadError::TooLarge {
            path: path.to_path_buf(),
            dim: w.max(h),
        });
    }
    let (orientation, _) = oriented(format, &mut decoder);
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(err)?;
    img.apply_orientation(orientation);
    let ct = img.color();
    let channels = ct.channel_count();
    let mut info = SourceInfo {
        bit_depth: (ct.bits_per_pixel() / u16::from(channels)) as u8,
        channels,
        has_alpha: ct.has_alpha(),
        is_float: matches!(ct, image::ColorType::Rgb32F | image::ColorType::Rgba32F),
        stored_half: false,
        reread: orientation != Orientation::NoTransforms,
    };
    let (width, height) = (img.width(), img.height());
    // `into_rgba32f` drops the decoded image; the f32 buffer becomes the `[f32; 4]` Vec without a second copy (same
    // alignment; the copy only runs if the allocation's capacity is not a whole number of texels).
    let raw = img.into_rgba32f().into_raw();
    let mut px: Vec<[f32; 4]> = bytemuck::allocation::try_cast_vec(raw)
        .unwrap_or_else(|(_, raw)| raw.as_chunks::<4>().0.to_vec());
    // The same pass records the stored (straight) RGB, before the division, for a conversion that reads it straight.
    // A load that does not ask for the metadata skips the accumulation: the plan has recorded it already.
    let unpremultiply = exr && info.has_alpha && !exr_straight;
    let exr_stored = if !unpremultiply {
        None
    } else if want_meta {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        let mut nonfinite = [0u64; 3];
        let mut differing_pairs = 0;
        let mut block = [[0u8; 4]; 256];
        for pixels in px.chunks_mut(block.len()) {
            if differing_pairs != 0b11_1111 {
                let codes = &mut block[..pixels.len()];
                for (dst, src) in codes.iter_mut().zip(pixels.iter()) {
                    *dst = src.map(crate::image::code8);
                }
                differing_pairs = crate::image::differing_pairs(differing_pairs, codes);
            }
            for p in pixels {
                for c in 0..3 {
                    if p[c].is_finite() {
                        min[c] = min[c].min(p[c]);
                        max[c] = max[c].max(p[c]);
                    } else {
                        nonfinite[c] += 1;
                    }
                }
                let a = p[3];
                if a > 0.0 {
                    for c in &mut p[..3] {
                        *c /= a;
                    }
                }
            }
        }
        // A channel with no finite value keeps its fold identity (±inf): it reads 0.
        let bits = |v: [f32; 3]| v.map(|m| if m.is_finite() { m } else { 0.0 }.to_bits());
        Some(ExrStored {
            min_bits: bits(min),
            max_bits: bits(max),
            differing_pairs,
            nonfinite,
        })
    } else {
        for p in &mut px {
            let a = p[3];
            if a > 0.0 {
                for c in &mut p[..3] {
                    *c /= a;
                }
            }
        }
        None
    };
    if format == Some(image::ImageFormat::Tiff) && info.has_alpha && associated_alpha(path)? {
        let max = (!info.is_float).then(|| ((1u32 << info.bit_depth) - 1) as f32);
        info.reread |= unassociate(&mut px, max);
    }
    let meta = SourceMeta {
        exr_stored,
        ..SourceMeta::default()
    };
    Ok((Rgba32F { width, height, px }, info, meta))
}

/// Whether a TIFF marks its alpha as associated (ExtraSamples 1): the colour is stored multiplied by it. `image` does
/// not say, so a TIFF with alpha has its first directory read once more. Only an absent tag is "no": a failed read
/// fails the load, or premultiplied colour would be written and recorded as current.
fn associated_alpha(path: &Path) -> Result<bool, LoadError> {
    let extra = || -> Result<Option<Vec<u16>>, tiff::TiffError> {
        let file = std::io::BufReader::new(std::fs::File::open(path)?);
        tiff::decoder::Decoder::new(file)?.find_tag_unsigned_vec(tiff::tags::Tag::ExtraSamples)
    };
    let extra = extra().map_err(|e| LoadError::Decode {
        path: path.to_path_buf(),
        msg: format!("could not read the ExtraSamples tag: {e}"),
    })?;
    Ok(extra.is_some_and(|e| e.first() == Some(&1)))
}

/// Associated alpha to straight alpha (Note SD3): RGB / A where A > 0, and A = 0 keeps the stored RGB. `max` is the
/// highest code of an integer file, `None` for floats, which are divided as they are. True when a texel has an alpha
/// between 0 and 1, the only ones a division changes.
fn unassociate(px: &mut [[f32; 4]], max: Option<f32>) -> bool {
    let mut soft = false;
    for p in px {
        let a = p[3];
        if a > 0.0 && a != 1.0 {
            soft = true;
            for c in &mut p[..3] {
                *c = match max {
                    None => *c / a,
                    Some(max) => code_ratio((*c * max).round(), (a * max).round()),
                };
            }
        }
    }
    soft
}

/// `c / a` of two sample codes (whole numbers up to 65535): the nearest `f32`, moved by one where its 8-bit code
/// would not be the exact ratio's, halves up. At most 1: a straight integer sample has nothing above white.
#[doc(hidden)]
pub fn code_ratio(c: f32, a: f32) -> f32 {
    if c >= a {
        return 1.0;
    }
    let near = c / a;
    let exact = (510 * c as u32 + a as u32) / (2 * a as u32);
    // `engine::analyse::code8`, which the quantiser writes with.
    match ((near * 255.0).round() as u32).cmp(&exact) {
        std::cmp::Ordering::Less => near.next_up(),
        std::cmp::Ordering::Equal => near,
        std::cmp::Ordering::Greater => near.next_down(),
    }
}

/// Width and height of `path` from its header alone, MAX_DIM-checked: a `.dds` from its DDS header, anything else
/// from the decoder its content picks (the one `load_image_meta` decodes with), never one its extension names.
pub fn image_size(path: &Path) -> Result<(u32, u32), LoadError> {
    let bad = |msg: String| LoadError::Decode {
        path: path.to_path_buf(),
        msg,
    };
    let (w, h) = if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dds"))
    {
        dds_header_size(path).ok_or_else(|| bad("not a readable DDS header".into()))?
    } else if crate::psd::sniff(path) {
        crate::psd::size(path).map_err(|e| psd_error(path, e))?
    } else if let Some(msg) = unread_format(path) {
        return Err(bad(msg));
    } else {
        let mut reader = image::ImageReader::open(path)
            .and_then(image::ImageReader::with_guessed_format)
            .map_err(|e| bad(e.to_string()))?;
        lift_limits(&mut reader);
        let format = reader.format();
        let mut decoder = reader.into_decoder().map_err(|e| bad(e.to_string()))?;
        oriented(format, &mut decoder).1
    };
    if w.max(h) > MAX_DIM {
        return Err(LoadError::TooLarge {
            path: path.to_path_buf(),
            dim: w.max(h),
        });
    }
    Ok((w, h))
}

/// Width and height of a DDS from its first 20 bytes (the offsets `dds::read_dds` uses; that reader needs the
/// whole payload). `None` when the file cannot be read or is not a DDS. Unchecked against MAX_DIM.
pub fn dds_header_size(path: &Path) -> Option<(u32, u32)> {
    dds_header_facts(path).map(|(size, _)| size)
}

/// [`dds_header_size`] and whether the header says cube (caps2 or the DX10 misc flag, as `dds::read_dds` decides).
/// The size is the face size; a cube loads as a 6w x h strip (DECISIONS DS7).
pub fn dds_header_facts(path: &Path) -> Option<((u32, u32), bool)> {
    use std::io::Read;
    let mut b = [0u8; 144];
    let n = std::fs::File::open(path).ok()?.read(&mut b).ok()?;
    if n < 20 || &b[..4] != b"DDS " {
        return None;
    }
    let u = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let dx10 = n >= 144 && &b[84..88] == b"DX10";
    let cube = (n >= 116 && u(112) & 0x200 != 0) || (dx10 && u(136) & 0x4 != 0);
    Some(((u(16), u(12)), cube))
}

fn psd_error(path: &Path, e: crate::psd::PsdError) -> LoadError {
    match e {
        crate::psd::PsdError::TooLarge(dim) => LoadError::TooLarge {
            path: path.to_path_buf(),
            dim,
        },
        crate::psd::PsdError::Bad(msg) => LoadError::Decode {
            path: path.to_path_buf(),
            msg,
        },
    }
}

/// A PSD or PSB input: its merged image, MAX_DIM-checked from the header before anything is allocated.
fn load_psd(path: &Path) -> Result<(Rgba32F, SourceInfo, SourceMeta), LoadError> {
    let (img, info) = crate::psd::load(path, MAX_DIM).map_err(|e| psd_error(path, e))?;
    Ok((img, info, SourceMeta::default()))
}

/// `SourceInfo` of a DDS input's pixel format (DECISIONS S6).
fn dds_source_info(f: crate::dds::DdsPixelFormat) -> SourceInfo {
    use crate::dds::DdsPixelFormat::*;
    let (bit_depth, channels, has_alpha, is_float) = match f {
        Bc1 { .. } | Bc2 { .. } | Bc3 { .. } | Bc7 { .. } | Rgba8 { .. } | Bgra8 { .. } => {
            (8, 4, true, false)
        }
        Bgrx8 | Rgb8 => (8, 3, false, false),
        // A8L8 decodes to grey in R, G and B plus its alpha: four channels, because `analyse` takes `channels == 2` for
        // a two-channel (Z-less) normal source. L16 reads its high byte only, so it counts as 8-bit.
        La8 => (8, 4, true, false),
        Bc4 | R8 | R16 => (8, 1, false, false),
        Bc5 | Rg8 => (8, 2, false, false),
        Bc6hUf16 | Bc6hSf16 => (16, 3, false, true),
        Rgba16f => (16, 4, true, true),
        Rgba32f => (32, 4, true, true),
    };
    SourceInfo {
        bit_depth,
        channels,
        has_alpha,
        is_float,
        // P4 (Note NC3): half floats a texture stored. RGBA32F is taken as linear light, as a float image is.
        stored_half: matches!(f, Bc6hUf16 | Bc6hSf16 | Rgba16f),
        reread: false,
    }
}

/// A DDS input (DECISIONS S6): mip 0 decoded to float RGBA; every other mip is regenerated. 2D only.
fn load_dds(path: &Path) -> Result<(Rgba32F, SourceInfo, SourceMeta), LoadError> {
    let bad = |msg: String| LoadError::Decode {
        path: path.to_path_buf(),
        msg,
    };
    let bytes = std::fs::read(path).map_err(|e| bad(e.to_string()))?;
    let f = crate::dds::read_dds(&bytes).map_err(|e| bad(e.to_string()))?;
    drop(bytes);
    if f.dx10.is_some_and(|d| d.array_size > 1) {
        return Err(bad(
            "a cubemap or texture array DDS cannot be re-encoded (2D and single cubes only)".into(),
        ));
    }
    if f.width.max(f.height) > MAX_DIM {
        return Err(LoadError::TooLarge {
            path: path.to_path_buf(),
            dim: f.width.max(f.height),
        });
    }
    let decode = |w, h, r: std::ops::Range<usize>| {
        crate::decode::decode_input_level_rgba(f.format, w, h, &f.data[r])
            .map_err(|e| bad(e.to_string()))
    };
    // A single cube (DECISIONS DS7) loads as a 6:1 strip of its mip-0 faces, face k at x = k * w.
    let (w, h, px) = if f.is_cubemap {
        if f.width != f.height {
            return Err(bad(format!(
                "cube faces are {}x{}, not square",
                f.width, f.height
            )));
        }
        let (n, s) = (f.levels.len(), f.surfaces());
        let (w, h) = (f.width, f.height);
        let mut px = vec![[0.0; 4]; 6 * (w * h) as usize];
        for k in 0..6 {
            let (_, _, r) = s[k * n].clone();
            for (i, p) in decode(w, h, r)?.into_iter().enumerate() {
                let (x, y) = (i as u32 % w, i as u32 / w);
                px[(y * 6 * w + k as u32 * w + x) as usize] = p;
            }
        }
        (6 * w, h, px)
    } else {
        let (w, h, r) = f.levels[0].clone();
        (w, h, decode(w, h, r)?)
    };
    Ok((
        Rgba32F {
            width: w,
            height: h,
            px,
        },
        dds_source_info(f.format),
        SourceMeta {
            dds_dxgi: Some(f.format.dxgi()),
            dds_cube: f.is_cubemap,
            exr_stored: None,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A path in the system temp folder; the file is removed when this drops.
    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    fn temp(name: &str) -> Temp {
        Temp(std::env::temp_dir().join(format!("texcore-load-{}-{name}", std::process::id())))
    }

    fn exr(path: &Path, px: [[f32; 4]; 2]) {
        let img = image::ImageBuffer::from_fn(2, 1, |x, _| image::Rgba(px[x as usize]));
        image::DynamicImage::ImageRgba32F(img).save(path).unwrap();
    }

    /// Stored texels (0.75, 0.2, 0.1, A 0.5) and (0.9, 0.3, 0.05, A 0): the planned load un-premultiplies the first to
    /// (1.5, 0.4, 0.2) and leaves the A = 0 one alone, and records the stored maxima over both, (0.9, 0.3, 0.1) (hand
    /// values), and the stored minima (0.75, 0.2, 0.05). Catches maxima recorded after the division (R would be 1.5) and
    /// maxima of the divided texels only (B would be 0.2, G 0.4).
    #[test]
    fn an_unpremultiplied_exr_records_its_stored_maxima() {
        let f = temp("stored.exr");
        exr(&f.0, [[0.75, 0.2, 0.1, 0.5], [0.9, 0.3, 0.05, 0.0]]);
        let (img, _, meta) = load_image_meta(&f.0).unwrap();
        assert_eq!(img.px, [[1.5, 0.4, 0.2, 0.5], [0.9, 0.3, 0.05, 0.0]]);
        let stored = meta.exr_stored.expect("the load un-premultiplied");
        assert_eq!(stored.max(), [0.9, 0.3, 0.1]);
        // Minima after the division would be (0.9, 0.3, 0.05).
        assert_eq!(stored.min(), [0.75, 0.2, 0.05]);
        assert_eq!(stored.nonfinite, [0; 3]);
        // The straight load keeps both texels as stored and records nothing.
        let (img, _, meta) = load_meta(&f.0, true, true).unwrap();
        assert_eq!(img.px, [[0.75, 0.2, 0.1, 0.5], [0.9, 0.3, 0.05, 0.0]]);
        assert_eq!(meta.exr_stored, None);
    }

    #[test]
    fn stored_exr_pairs_include_the_last_partial_block_before_division() {
        let f = temp("stored-pairs.exr");
        let img = image::ImageBuffer::from_fn(257, 1, |x, _| {
            let b = if x == 256 { 0.75 } else { 0.5 };
            image::Rgba([0.5, 0.5, b, 0.5])
        });
        image::DynamicImage::ImageRgba32F(img).save(&f.0).unwrap();
        let (_, _, meta) = load_image_meta(&f.0).unwrap();
        // Only RB, GB and BA. After division RGB would round to white throughout.
        assert_eq!(meta.exr_stored.unwrap().differing_pairs, 0b10_0110);
    }

    /// A load that does not ask for the metadata un-premultiplies the same pixels and records no maxima (the plan
    /// recorded them already). Catches a load that accumulates for every caller, and one that skips the division too.
    #[test]
    fn a_load_without_metadata_unpremultiplies_but_records_nothing() {
        let f = temp("nometa.exr");
        exr(&f.0, [[0.75, 0.2, 0.1, 0.5], [0.9, 0.3, 0.05, 0.0]]);
        let (img, _, meta) = load_meta(&f.0, false, false).unwrap();
        assert_eq!(img.px, [[1.5, 0.4, 0.2, 0.5], [0.9, 0.3, 0.05, 0.0]]);
        assert_eq!(meta.exr_stored, None);
        assert_eq!(load_image_as(&f.0, false).unwrap().0.px, img.px);
    }

    /// Non-finite stored values are counted per channel and left out of the minima and maxima (hand values: R holds
    /// +inf and 0.5, B NaN and 0.25). Catches an infinite maximum and a missed count.
    #[test]
    fn an_unpremultiplied_exr_counts_non_finite_stored_values() {
        let f = temp("nonfinite.exr");
        exr(
            &f.0,
            [[f32::INFINITY, 0.25, f32::NAN, 0.5], [0.5, 0.5, 0.25, 1.0]],
        );
        let (_, _, meta) = load_image_meta(&f.0).unwrap();
        let stored = meta.exr_stored.expect("the load un-premultiplied");
        assert_eq!(stored.nonfinite, [1, 0, 1]);
        assert_eq!(stored.max(), [0.5, 0.5, 0.25]);
        assert_eq!(stored.min(), [0.5, 0.25, 0.25]);
    }

    /// Pin (passes at RED for the trait check): a PNG and an EXR without alpha are not un-premultiplied, so they record
    /// nothing, and `SourceMeta` keeps its public traits. Catches stored maxima recorded for every load.
    #[test]
    fn only_an_unpremultiplied_exr_records_stored_maxima() {
        fn assert_eq_copy<T: Eq + Copy + Default>() {}
        assert_eq_copy::<SourceMeta>();
        let png = temp("plain.png");
        image::RgbImage::from_pixel(2, 2, image::Rgb([200, 10, 30]))
            .save(&png.0)
            .unwrap();
        assert_eq!(load_image_meta(&png.0).unwrap().2.exr_stored, None);
        let rgb = temp("rgb.exr");
        let img = image::ImageBuffer::from_pixel(2, 2, image::Rgb([2.0f32, 0.5, 0.25]));
        image::DynamicImage::ImageRgb32F(img).save(&rgb.0).unwrap();
        assert_eq!(load_image_meta(&rgb.0).unwrap().2.exr_stored, None);
    }

    /// The pixels decode, then the second read for ExtraSamples fails: the path the reader came from is gone. Treating
    /// that as "not associated" would write the premultiplied colour and record it as current.
    #[test]
    fn a_tiff_whose_tag_cannot_be_read_again_fails_the_load() {
        let mut bytes = std::io::Cursor::new(vec![]);
        image::RgbaImage::from_pixel(1, 1, image::Rgba([100, 90, 80, 128]))
            .write_to(&mut bytes, image::ImageFormat::Tiff)
            .unwrap();
        bytes.set_position(0);
        let reader = image::ImageReader::with_format(bytes, image::ImageFormat::Tiff);
        // In a folder this run creates, so the path names nobody's file; nothing is deleted through it.
        let dir =
            std::env::temp_dir().join(format!("texcore-load-{}-gone-dir", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let got = decode(reader, &dir.join("gone.tif"), false, false);
        std::fs::remove_dir(&dir).unwrap();
        assert!(got.is_err(), "{:?}", got.map(|g| g.0.px));
    }
}
