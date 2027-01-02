//! The packed float image of a recipe (spec §6.4 "Sources", "Dimensions", "Precision"). Each source contributes
//! the channel `channels.grayscale_source` picks (R, G, B, A or luma), an `_orm` or `_rmaos` the channel each slot names
//! (Notes AL, CM; an `_rmaos` A is read too); any other alpha is ignored. Values stay as decoded
//! floats, so 16-bit sources keep their precision until Quantise. Sources are decoded **one at a time**: the peak
//! is the output plus one decoded source, inside the 3x per-file estimate of `api::estimated_bytes`, which reads
//! the first source (every source has its size).
use super::{common_size, same_aspect, ChannelSource, PackJob, PackSource};
use crate::analyse::{code8, is_flat, FLAT_CODES};
use crate::config::GraySource;
use crate::filter::AxisEdge;
use crate::image::{luma, Rgba32F, SourceInfo};
use crate::load::{image_size, load_image, LoadError};
use crate::resize::enlarge;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum PackError {
    #[error("{0}")]
    Load(#[from] LoadError),
    #[error("sources have different aspect ratios: {}", sizes(.0))]
    SizeMismatch(Vec<(PathBuf, u32, u32)>),
}

/// `"<file> <w>x<h>, …"`; `pub(crate)` so `pack::plan` words its size-mismatch reason the same way.
pub(crate) fn sizes(s: &[(PathBuf, u32, u32)]) -> String {
    s.iter()
        .map(|(p, w, h)| {
            format!(
                "{} {w}x{h}",
                p.file_name().unwrap_or_default().to_string_lossy()
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub struct Assembled {
    pub image: Rgba32F,
    /// Largest bit depth, any float source, 4 channels; `has_alpha` unless the alpha channel is `Opaque`.
    pub info: SourceInfo,
    /// Sources whose R, G and B differ by more than 4/255 somewhere (`CHAN-NOT-GRAY`).
    pub non_gray: Vec<PathBuf>,
    pub ignored_alpha: Vec<PathBuf>,
}

#[cfg(feature = "test-hooks")]
static SIZE_CHECKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Test hook (`test-hooks` feature only): how many source headers [`check_file_sizes`] has read in this process.
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub fn size_checks() -> u64 {
    SIZE_CHECKS.load(std::sync::atomic::Ordering::Relaxed)
}

/// The common size and every source's own `(path, width, height)`.
pub type SizesFound = ((u32, u32), Vec<(PathBuf, u32, u32)>);

/// The size the packed canvas has, each source's size supplied by `size` (headers for files, the image for memory),
/// and every source's own size for the `PACK-SOURCE-RESIZED` notice: the largest source, when every source has one
/// aspect ratio (Note FM30; the smaller ones are enlarged to it), else `SizeMismatch`.
pub(crate) fn check_sizes_found(
    sources: &[PathBuf],
    mut size: impl FnMut(&Path) -> Result<(u32, u32), PackError>,
) -> Result<SizesFound, PackError> {
    let mut found = vec![];
    for p in sources {
        let (w, h) = size(p)?;
        found.push((p.clone(), w, h));
    }
    if found.is_empty() {
        return Ok(((0, 0), found));
    }
    let dims: Vec<_> = found.iter().map(|f| (f.1, f.2)).collect();
    match common_size(&dims) {
        Some(c) => Ok((c, found)),
        None => Err(PackError::SizeMismatch(found)),
    }
}

/// The source that sets the canvas: the first one whose own size is the common size.
pub(crate) fn canvas_source(found: &SizesFound) -> &Path {
    found
        .1
        .iter()
        .find(|f| (f.1, f.2) == found.0)
        .map_or(Path::new(""), |f| f.0.as_path())
}

/// [`check_sizes_found`] with sizes read from the file headers alone: read by content, and MAX_DIM-checked, so the
/// canvas is never sized by a file `load_image` would refuse.
pub fn check_file_sizes(sources: &[PathBuf]) -> Result<SizesFound, PackError> {
    check_sizes_found(sources, |p| {
        #[cfg(feature = "test-hooks")]
        SIZE_CHECKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(image_size(p)?)
    })
}

/// `src` brought to `to` (Note FM30): a smaller source of the same aspect ratio is enlarged by linear interpolation
/// (`weighted`: colour premultiplied by its alpha). Anything else, such as a file replaced since the headers were
/// read, is a mismatch against `canvas`, the source whose size is `to`.
pub(crate) fn fit_source(
    src: Rgba32F,
    to: (u32, u32),
    weighted: bool,
    canvas: &Path,
    path: &Path,
) -> Result<Rgba32F, PackError> {
    let d = (src.width, src.height);
    if d == to {
        return Ok(src);
    }
    if d.0 > to.0 || d.1 > to.1 || !same_aspect(d, to) {
        return Err(PackError::SizeMismatch(vec![
            (canvas.to_path_buf(), to.0, to.1),
            (path.to_path_buf(), d.0, d.1),
        ]));
    }
    // shortcut: a smaller packed source is enlarged with clamped edges whatever `mips.edge` says; thread the job's
    // edges through `assemble_into` if a seam is reported (Note NS17).
    let clamp = (AxisEdge::Clamp, AxisEdge::Clamp);
    Ok(enlarge(&src, to, weighted, clamp))
}

/// The analysis' grey test (`analyse.rs`): the whole R/G/B spread within 4 codes (same `code8` rounding).
fn grey(q: &[f32; 4]) -> bool {
    let c = |v: f32| i32::from(code8(v));
    let (r, g, b) = (c(q[0]), c(q[1]), c(q[2]));
    r.max(g).max(b) - r.min(g).min(b) <= FLAT_CODES
}

/// The value a channel holds on every texel; `None` for a channel read from a source or mirrored.
pub(crate) fn constant(ch: &ChannelSource) -> Option<f32> {
    match ch {
        ChannelSource::Default { value } => Some(*value),
        ChannelSource::Fill { code, .. } => Some(f32::from(*code) / 255.0),
        ChannelSource::Opaque => Some(1.0),
        ChannelSource::Source { .. } | ChannelSource::MirrorR => None,
    }
}

/// Builds the packed image of `job`.
pub fn assemble(job: &PackJob, gray: GraySource) -> Result<Assembled, PackError> {
    assemble_channels(&job.channels, &job.sources, gray)
}

/// Builds the image whose R, G, B, A are `channels`, read from `sources` (Note CN: derive builds its images here
/// without a `PackJob`).
pub fn assemble_channels(
    channels: &[ChannelSource; 4],
    sources: &[PackSource],
    gray: GraySource,
) -> Result<Assembled, PackError> {
    assemble_channels_with(
        channels,
        sources,
        gray,
        |p| Ok(image_size(p)?),
        |p| Ok(load_image(p)?),
    )
}

/// [`assemble_channels`] with each source's size and pixels supplied by `size` and `load`, so one packing rule
/// serves files and in-memory images. `load` is called for one source at a time.
pub fn assemble_channels_with(
    channels: &[ChannelSource; 4],
    sources: &[PackSource],
    gray: GraySource,
    size: impl FnMut(&Path) -> Result<(u32, u32), PackError>,
    load: impl FnMut(&Path) -> Result<(Rgba32F, SourceInfo), PackError>,
) -> Result<Assembled, PackError> {
    let paths: Vec<PathBuf> = sources.iter().map(|s| s.path.clone()).collect();
    let found = check_sizes_found(&paths, size)?;
    assemble_into(
        channels,
        sources,
        gray,
        (found.0, canvas_source(&found)),
        load,
    )
}

/// [`assemble_channels_with`] on a canvas of `(w, h)` set by the source `canvas`, which no source may exceed: each
/// smaller one is enlarged to it (Note FM30; derive sizes its scalars to its colour map). Packed channels are data,
/// so the sources are interpolated without an alpha weight.
pub(crate) fn assemble_into(
    channels: &[ChannelSource; 4],
    sources: &[PackSource],
    gray: GraySource,
    ((w, h), canvas): ((u32, u32), &Path),
    mut load: impl FnMut(&Path) -> Result<(Rgba32F, SourceInfo), PackError>,
) -> Result<Assembled, PackError> {
    let mut image = Rgba32F::new(w, h, [0.0, 0.0, 0.0, 1.0]);
    let mut info = SourceInfo {
        bit_depth: 8,
        channels: 4,
        has_alpha: !matches!(channels[3], ChannelSource::Opaque),
        is_float: false,
        stored_half: false,
        reread: false,
    };
    for (c, ch) in channels.iter().enumerate() {
        if let Some(v) = constant(ch) {
            for p in &mut image.px {
                p[c] = v;
            }
        }
    }
    let mut non_gray = vec![];
    let mut ignored_alpha = vec![];
    for s in sources {
        let targets: Vec<(usize, bool, Option<u8>)> = channels
            .iter()
            .enumerate()
            .filter_map(|(c, ch)| match ch {
                ChannelSource::Source {
                    path,
                    invert,
                    channel,
                    ..
                } if *path == s.path => Some((c, *invert, *channel)),
                _ => None,
            })
            .collect();
        // An `_orm` is colour by design (Note AL), and an explicit `helper.read` chose its channel (Note DY): never
        // `CHAN-NOT-GRAY`.
        let ingredient = s.role == crate::config::RawMap::Ingredient;
        let multi = if ingredient {
            targets.iter().all(|t| t.2.is_some())
        } else {
            targets.iter().any(|t| t.2.is_some())
        };
        let (src, si) = load(&s.path)?;
        if ingredient && si.has_alpha && src.px.iter().any(|q| q[3] != src.px[0][3]) {
            ignored_alpha.push(s.path.clone());
        }
        // `check_sizes_found` read the sizes; a file replaced since then is caught here.
        let src = fit_source(src, (w, h), false, canvas, &s.path)?;
        info.bit_depth = info.bit_depth.max(si.bit_depth);
        info.is_float |= si.is_float;
        info.reread |= si.reread;
        let mut all_grey = true;
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for (o, q) in image.px.iter_mut().zip(&src.px) {
            all_grey &= grey(q);
            let luma = luma(q);
            let v = gray.read(q);
            lo = lo.min(v);
            hi = hi.max(v);
            for &(c, invert, channel) in &targets {
                let v = match channel {
                    None => v,
                    Some(super::LUMA_CHANNEL) => luma,
                    Some(k) => q[usize::from(k)],
                };
                o[c] = if invert { 1.0 - v } else { v };
            }
        }
        // What the check measures is the channel packed (Note FM36). R and luma assume a grey source. A G, B or A
        // pick is never the default, so it is the user's: it is named only when that channel holds one value (an A
        // pick on a source with no alpha reads 255 everywhere, so it is flat too).
        let fine = match gray {
            GraySource::R | GraySource::Luma => all_grey,
            GraySource::G | GraySource::B | GraySource::A => !is_flat(lo, hi),
        };
        if !fine && !multi {
            non_gray.push(s.path.clone());
        }
    }
    let mirrored: Vec<usize> = (0..4)
        .filter(|&c| matches!(channels[c], ChannelSource::MirrorR))
        .collect();
    for p in &mut image.px {
        for &c in &mirrored {
            p[c] = p[0];
        }
    }
    Ok(Assembled {
        image,
        info,
        non_gray,
        ignored_alpha,
    })
}
