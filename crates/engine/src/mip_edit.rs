//! Edit mip chains, compress stored DDS surfaces and detect complex grass (Notes XC, XF, XH).
mod finished;
mod variance;
pub use finished::{compress, is_complex_grass};
use variance::Variance;

use rayon::prelude::*;
use std::sync::LazyLock;

use crate::{
    config::{
        stores_two_channels, AlphaCompare, AlphaPolicy, BakeRule, Bc1Search, ColorContent, Effort,
        MipFilter, MipKeyword, MipLevels, NormalBase, Profile, SearchRadius, Subtype, Target,
    },
    encode::{encode_level, EncodeCtx},
    mips,
    ops::{domain_for, preprocess, Domain, Work},
    presets::PresetRegistry,
    profile::{span, Stage},
    quantize::{to_encoder_input, EncoderInput},
};
use texcore::{
    dds::{DdsPixelFormat, Format, DDPF_FOURCC, DDSCAPS_COMPLEX, DDSCAPS_MIPMAP, DDSD_MIPMAPCOUNT},
    decode::decode_input_level_rgba,
    image::{code8, Rgba32F},
};

use texcore::dds::{full_chain_len, read_dds_header, DdsFile};
use texcore::mip_edit::{check_shape, patch};
pub use texcore::mip_edit::{levels_to_drop, resize, Refused};

/// A tangent normal DDS supplying variance for one linear material channel.
#[derive(Clone, Copy, Debug)]
pub enum Bake<'a> {
    /// RMAOS red.
    Roughness(&'a [u8]),
    /// Complex material green.
    Gloss(&'a [u8]),
}

/// Settings for the new levels only.
#[derive(Clone, Copy, Debug)]
pub struct Options<'a> {
    pub effort: Effort,
    /// Skip the fill beneath zero alpha for Blend and Cutout.
    pub keep_hidden_colour: bool,
    /// Requires [Content::Linear] and a non-floating-point destination.
    pub bake: Option<Bake<'a>>,
}

impl Options<'_> {
    /// Fill hidden colour and leave variance baking off.
    pub const fn new(effort: Effort) -> Self {
        Self {
            effort,
            keep_hidden_colour: false,
            bake: None,
        }
    }
}

/// How to filter the stored pixels when making smaller levels.
#[derive(Clone, Copy, Debug)]
pub enum Content {
    Colour(Alpha),
    Normal,
    ModelSpaceNormal,
    Linear,
}

/// How colour mips use alpha. Cutout passes codes above the threshold.
#[derive(Clone, Copy, Debug)]
pub enum Alpha {
    Opaque,
    Blend,
    /// Average a mask or gloss separately, including all colours even at zero alpha.
    Data,
    Cutout {
        threshold: u8,
    },
}

fn encoder(format: DdsPixelFormat) -> Result<Format, Refused> {
    use DdsPixelFormat::*;
    match format {
        Rgba8 { .. } | Bgrx8 => Ok(Format::Rgba8),
        // BC2 shares BC3's filtering and four-colour search. Only new blocks need packing.
        Bc2 { .. } => Ok(Format::Bc3),
        Bc6hSf16 => Err(Refused::Unsupported("signed BC6H")),
        La8 => Err(Refused::Unsupported("A8L8")),
        Rgba32f => Err(Refused::Unsupported("RGBA32F")),
        _ => Ok(format.as_format().unwrap().0),
    }
}

/// How many mips are missing down to 1x1. Header only.
pub fn levels_to_add(dds: &DdsFile) -> Result<usize, Refused> {
    check_shape(dds)?;
    // The block layout alone cannot tell us whether RGB is premultiplied.
    if dds.dx10.is_some_and(|d| d.misc2 & 7 == 2) && crate::dds_report::carries_alpha(dds.format) {
        return Err(Refused::Premultiplied("DX10"));
    }
    if dds.pf_flags & DDPF_FOURCC != 0 {
        match &dds.fourcc {
            b"DXT2" => return Err(Refused::Premultiplied("DXT2")),
            b"DXT4" => return Err(Refused::Premultiplied("DXT4")),
            _ => {}
        }
    }
    if dds.is_cubemap {
        return Err(Refused::Cube);
    }
    encoder(dds.format)?;
    Ok(full_chain_len(dds.width, dds.height) - dds.levels.len())
}

/// The three search settings offered by the mip editor.
pub fn parse_effort(value: &str) -> Result<Effort, &'static str> {
    match value {
        "fast" => Ok(Effort::Fast),
        "default" => Ok(Effort::Default),
        "max" => Ok(Effort::Max),
        _ => Err("expected fast, default or max"),
    }
}

fn profile(content: Content, format: Format, effort: Effort) -> Profile {
    static PRESETS: LazyLock<PresetRegistry> =
        LazyLock::new(|| PresetRegistry::builtin().expect("valid built-in presets"));
    let subtype = match content {
        Content::Colour(_) => Subtype::Diffuse,
        Content::Normal => Subtype::Normal,
        Content::ModelSpaceNormal => Subtype::Msn,
        Content::Linear => Subtype::GenericData,
    };
    let mut p = PRESETS.base_profile(Target::Cs, subtype);
    p.color.content = if matches!(content, Content::Colour(_)) {
        ColorContent::Srgb
    } else {
        ColorContent::Linear
    };
    p.channels.reconstruct_z = stores_two_channels(format);
    p.mips.normal_base = NormalBase::Renormalize;
    p.mips.filter = MipFilter::Box;
    p.alpha.compare = AlphaCompare::Gt;
    p.alpha.policy = match content {
        Content::Colour(Alpha::Opaque) => AlphaPolicy::Remove,
        Content::Colour(Alpha::Blend) => AlphaPolicy::Blend,
        Content::Colour(Alpha::Cutout { threshold }) => {
            p.alpha.threshold = threshold;
            AlphaPolicy::Cutout
        }
        Content::Colour(Alpha::Data) => {
            // One-bit BC1 rounds at half, regardless of the preset's cutout threshold.
            p.alpha.threshold = 127;
            AlphaPolicy::Data
        }
        _ => AlphaPolicy::Data,
    };
    p.encoder.effort = effort;
    (p.encoder.bc1_search, p.encoder.bc45_search_radius) = match effort {
        Effort::Fast | Effort::Ultrafast => (Bc1Search::Fast, SearchRadius::Fast),
        Effort::Default => (Bc1Search::Default, SearchRadius::Default),
        Effort::Max => (Bc1Search::Default, SearchRadius::Max),
    };
    p
}

// Mip edits rank ties by a scatter key and take coverage from the original
// top level, even when filtering from a smaller level (Note XC).
fn preserve_coverage(level: &mut Rgba32F, target: f64, threshold: u8) {
    let count = (level.px.len() as f64 * target).round() as usize;
    let mut indices: Vec<_> = (0..level.px.len())
        .filter(|&i| level.px[i][3] >= f32::MIN_POSITIVE)
        .collect();
    if count > 0 && count < indices.len() {
        // Scatter ties across flat areas instead of filling from the top left.
        let scatter = |i: usize| (i as u32).wrapping_mul(0x9e37_79b9);
        indices.select_nth_unstable_by(count, |&a, &b| {
            level.px[b][3]
                .total_cmp(&level.px[a][3])
                .then_with(|| scatter(a).cmp(&scatter(b)))
        });
    }
    // Leave two codes of room for block compression error.
    let pass = threshold.saturating_add(3);
    let fail = threshold.saturating_sub(2);
    for (rank, i) in indices.into_iter().enumerate() {
        let alpha = &mut level.px[i][3];
        let code = code8(*alpha);
        // Ranking keeps both sides intact at the target. A zero target keeps both too.
        let keep = rank < count || (count == 0 && code > threshold);
        if keep && code < pass {
            *alpha = f32::from(pass) / 255.;
        } else if !keep && code > fail {
            *alpha = f32::from(fail) / 255.;
        }
    }
}

// The coverage fit leaves two codes of room, but adjacent BC2 values are 17
// apart. Clamp the nearest nibble to the fitted side of the strict cut.
fn bc2_alpha(a: u8, threshold: Option<u8>) -> u8 {
    let nearest = ((u16::from(a) + 8) / 17) as u8;
    match threshold {
        Some(t) if a > t => nearest.max(t / 17 + 1),
        Some(t) => nearest.min(t / 17),
        None => nearest,
    }
}

fn append_bc2(out: &mut Vec<u8>, input: &EncoderInput, w: u32, h: u32, p: &Profile) {
    let EncoderInput::Ldr(px) = input else {
        unreachable!("BC2 needs RGBA8 input")
    };
    let threshold = (p.alpha.policy == AlphaPolicy::Cutout).then_some(p.alpha.threshold);
    let channel = p.bc1_channel_applies();
    let search = crate::encode::bc1_search(p.encoder.bc1_search);
    let gathered = encoders_sys::gather_blocks(px, w, h);
    let blocks = gathered.as_chunks::<16>().0;
    let start = out.len();
    out.resize(start + blocks.len() * 16, 0);
    out[start..]
        .as_chunks_mut::<16>()
        .0
        .par_iter_mut()
        .zip_eq(blocks)
        .for_each(|(dst, src)| {
            for (byte, pair) in dst[..8].iter_mut().zip(src.as_chunks::<2>().0) {
                *byte = bc2_alpha(pair[0][3], threshold) | (bc2_alpha(pair[1][3], threshold) << 4);
            }
            let colour = if channel {
                bcenc::bc1_encode_block_channel_four_with(src, search)
            } else {
                bcenc::bc1_encode_block_with(src, false, p.encoder.perceptual, search)
            };
            dst[8..].copy_from_slice(&colour);
        });
}

/// Add mips down to 1x1, returning [`Refused::NothingToDo`] for a full chain.
/// Retain every existing level byte for byte.
pub fn add(bytes: &[u8], content: Content, options: Options<'_>) -> Result<Vec<u8>, Refused> {
    prepare(bytes, false, content, options, false)?.finish()
}

/// Keep level zero and rebuild all smaller levels.
/// A 1x1 texture returns [Refused::NothingToDo].
pub fn replace(bytes: &[u8], content: Content, options: Options<'_>) -> Result<Vec<u8>, Refused> {
    prepare(bytes, true, content, options, false)?.finish()
}

/// Reject implicit opaque colour at the first offending level and texel (Note XC3).
/// A preview needs no filtered pixels.
pub fn check_opaque(bytes: &[u8], rebuild: bool) -> Result<(), Refused> {
    let dds = read_dds_header(bytes, bytes.len() as u64)?;
    let last = dds.levels.len() - 1;
    if crate::dds_report::carries_alpha(dds.format) {
        scan(&dds, bytes, 0, true, None)?;
        if !rebuild && last > 0 {
            scan(&dds, bytes, last, true, None)?;
        }
    }
    Ok(())
}

/// As [check_opaque], retaining the first filtered level for [Prepared::finish].
pub fn prepare_opaque<'a>(
    bytes: &'a [u8],
    rebuild: bool,
    options: Options<'_>,
) -> Result<Prepared<'a>, Refused> {
    prepare(
        bytes,
        rebuild,
        Content::Colour(Alpha::Opaque),
        options,
        true,
    )
}

// Whole block rows keep the decoder's edge clipping on a partial last block.
const ROWS: u32 = 16;

#[derive(Default)]
struct Counts {
    passing: usize,
    zero: bool,
    issue: Option<(usize, &'static str)>,
}

impl Counts {
    fn read(px: &[[f32; 4]], row: usize, check: bool, threshold: Option<u8>, bc1: bool) -> Self {
        let issue = if check {
            px.iter().find(|p| p[3].is_nan() || p[3] < 1.).map(|p| {
                (
                    row,
                    if p[3].is_nan() {
                        "NaN alpha"
                    } else {
                        "alpha below 255"
                    },
                )
            })
        } else {
            None
        };
        Self {
            passing: threshold.map_or(0, |t| px.iter().filter(|p| code8(p[3]) > t).count()),
            zero: bc1 && px.iter().any(|p| p[3] == 0.),
            issue,
        }
    }

    fn merge(self, other: Self) -> Self {
        Self {
            passing: self.passing + other.passing,
            zero: self.zero || other.zero,
            issue: self.issue.into_iter().chain(other.issue).min(),
        }
    }

    fn checked(self, level: usize) -> Result<Self, Refused> {
        if let Some((_, found)) = self.issue {
            return Err(Refused::AlphaRequired { level, found });
        }
        Ok(self)
    }
}

fn scan(
    dds: &DdsFile,
    bytes: &[u8],
    i: usize,
    check: bool,
    threshold: Option<u8>,
) -> Result<Counts, Refused> {
    let _span = span(Stage::Decode);
    let (w, h, ref range) = dds.levels[i];
    let data = &bytes[dds.payload_offset()..][range.clone()];
    let mut counts = Counts::default();
    for (j, rows) in data.chunks(dds.format.level_size(w, ROWS)).enumerate() {
        let px = decode_input_level_rgba(dds.format, w, (h - j as u32 * ROWS).min(ROWS), rows)?;
        counts = counts.merge(
            Counts::read(
                &px,
                j,
                check,
                threshold,
                matches!(dds.format, DdsPixelFormat::Bc1 { .. }),
            )
            .checked(i)?,
        );
    }
    Ok(counts)
}

fn prepare_base(mut base: Rgba32F, p: &Profile, signed: bool, unorm8: bool) -> Work {
    if signed {
        // The stored domain would replace infinities with LDR endpoints.
        for v in base.px.as_flattened_mut() {
            *v = if v.is_nan() {
                0.
            } else {
                v.clamp(-65504., 65504.)
            };
        }
    }
    let mut work = if unorm8 {
        crate::ops::preprocess_unorm8(base, p)
    } else {
        preprocess(base, p)
    };
    if matches!(work.domain, Domain::Normal | Domain::Msn) {
        mips::normalize_base(&mut work.img, work.domain, p.mips.normal_base);
    }
    work
}

struct Source<'a> {
    format: DdsPixelFormat,
    width: u32,
    height: u32,
    data: &'a [u8],
    check: bool,
    threshold: Option<u8>,
    signed: bool,
}

struct First {
    img: Rgba32F,
    counts: Counts,
    // PS3 needs both the plain gloss at the tail and an independent mean of r².
    gloss: Option<Rgba32F>,
}

impl Source<'_> {
    fn counts(&self, px: &[[f32; 4]], row: usize) -> Counts {
        Counts::read(
            px,
            row,
            self.check,
            self.threshold,
            matches!(self.format, DdsPixelFormat::Bc1 { .. }),
        )
    }

    fn first(
        &self,
        p: &mut Profile,
        decide_bc1_alpha: bool,
        rule: Option<BakeRule>,
    ) -> Result<First, Refused> {
        let odd = |n: u32| n > 1 && n % 2 == 1;
        if !odd(self.width) && !odd(self.height) && self.height > ROWS {
            if let Some(result) = self.strips(p, rule)? {
                return Ok(result);
            }
        }
        let (width, height) = (self.width, self.height);
        let px = {
            let _span = span(Stage::Decode);
            decode_input_level_rgba(self.format, width, height, self.data)?
        };
        let counts = self.counts(&px, 0);
        // Odd area weights can sum to just under one. Dividing by that
        // sum changes opaque BC1 colours even when every alpha is one.
        if decide_bc1_alpha && !counts.zero {
            p.alpha.policy = AlphaPolicy::Remove;
        }
        let work = {
            let _span = span(Stage::Preprocess);
            prepare_base(Rgba32F { width, height, px }, p, self.signed, false)
        };
        let _span = span(Stage::Mips);
        let img = if rule == Some(BakeRule::Roughness) {
            mips::downsample_base(&work.img, false, Some(0))
        } else {
            mips::downsample(&work.img, mips::weighted_rgb(&work, p))
        };
        let gloss = (rule == Some(BakeRule::Gloss)).then(|| {
            mips::downsample_read(&work.img, false, |q| {
                mips::square_channel(q, 1, BakeRule::Gloss)
            })
        });
        Ok(First { img, counts, gloss })
    }

    fn strips(&self, p: &Profile, rule: Option<BakeRule>) -> Result<Option<First>, Refused> {
        enum Stop {
            Fill,
            Decode(texcore::dds::DdsError),
        }
        let mut next = Rgba32F::new((self.width / 2).max(1), self.height / 2, [0.; 4]);
        let capture = crate::profile::capture();
        let timing = |stage| capture.as_ref().map(|c| c.span(stage));
        let stride = self.format.level_size(self.width, ROWS);
        let dst = next.width as usize * (ROWS / 2) as usize;
        let _join = span(Stage::RowJoin);
        let mut gloss =
            (rule == Some(BakeRule::Gloss)).then(|| Rgba32F::new(next.width, next.height, [0.; 4]));
        let rows = next.px.par_chunks_mut(dst);
        let outputs = match &mut gloss {
            Some(g) => rayon::iter::Either::Left(rows.zip_eq(g.px.par_chunks_mut(dst).map(Some))),
            None => rayon::iter::Either::Right(rows.map(|out| (out, None))),
        };
        let counts = outputs
            .zip_eq(self.data.par_chunks(stride))
            .enumerate()
            .map(|(i, ((out, gloss), data))| {
                let width = self.width;
                let height = (self.height - i as u32 * ROWS).min(ROWS);
                let px = {
                    let _span = timing(Stage::Decode);
                    decode_input_level_rgba(self.format, width, height, data)
                        .map_err(Stop::Decode)?
                };
                // Push-pull can sample across any strip boundary, including when a
                // half-float alpha rounds to code zero after sanitisation.
                if p.dilates_under_zero_alpha() && px.iter().any(|q| code8(q[3]) == 0) {
                    return Err(Stop::Fill);
                }
                let counts = self.counts(&px, i);
                let work = {
                    let _span = timing(Stage::Preprocess);
                    let unorm8 = !matches!(
                        self.format,
                        DdsPixelFormat::R16 | DdsPixelFormat::Rgba16f | DdsPixelFormat::Bc6hUf16
                    );
                    prepare_base(Rgba32F { width, height, px }, p, self.signed, unorm8)
                };
                let _span = timing(Stage::Mips);
                if rule == Some(BakeRule::Roughness) {
                    mips::box_pairs(
                        &work.img,
                        false,
                        |q| mips::square_channel(q, 0, BakeRule::Roughness),
                        out,
                    );
                } else {
                    mips::box_pairs(&work.img, mips::weighted_rgb(&work, p), |q| q, out);
                }
                if let Some(g) = gloss {
                    mips::box_pairs(
                        &work.img,
                        false,
                        |q| mips::square_channel(q, 1, BakeRule::Gloss),
                        g,
                    );
                }
                Ok(counts)
            })
            .try_reduce(Counts::default, |a, b| Ok(a.merge(b)));
        match counts {
            Ok(counts) => Ok(Some(First {
                img: next,
                counts,
                gloss,
            })),
            Err(Stop::Fill) => Ok(None),
            Err(Stop::Decode(e)) => Err(e.into()),
        }
    }
}

/// A validated edit, borrowing the original DDS until it is encoded.
pub struct Prepared<'a> {
    bytes: &'a [u8],
    dds: DdsFile,
    missing: usize,
    work: Work,
    profile: Profile,
    coverage: Option<f64>,
    signed: bool,
    variance: Option<Variance>,
    gloss: Option<Rgba32F>,
}

fn prepare<'a>(
    bytes: &'a [u8],
    rebuild: bool,
    content: Content,
    options: Options<'_>,
    check: bool,
) -> Result<Prepared<'a>, Refused> {
    let mut dds = read_dds_header(bytes, bytes.len() as u64)?;
    if options.bake.is_some() && !matches!(content, Content::Linear) {
        return Err(Refused::BakeContent);
    }
    if rebuild {
        dds.levels.truncate(1);
    }
    let missing = levels_to_add(&dds)?;
    let format = encoder(dds.format)?;
    if options.bake.is_some() && format.is_hdr() {
        return Err(Refused::BakeFloat);
    }
    if missing == 0 {
        return Err(Refused::NothingToDo);
    }
    let mut p = profile(content, format, options.effort);
    p.alpha.keep_hidden_color = options.keep_hidden_colour;
    let last = dds.levels.len() - 1;
    let fit = (p.alpha.policy == AlphaPolicy::Cutout && p.alpha.threshold < 255)
        .then_some(p.alpha.threshold);
    let bc1_top =
        format == Format::Bc1 && matches!(p.alpha.policy, AlphaPolicy::Blend | AlphaPolicy::Cutout);
    let top = if last > 0 && (check || fit.is_some() || bc1_top) {
        Some(scan(&dds, bytes, 0, check, fit)?)
    } else {
        None
    };
    // For add, an opaque BC1 top overrides even a transparent smallest level.
    if bc1_top && top.as_ref().is_some_and(|c| !c.zero) {
        p.alpha.policy = AlphaPolicy::Remove;
    }
    let signed = format == Format::Rgba16f && matches!(content, Content::Linear);
    // Preprocess otherwise rounds the base to powers of two or whole blocks.
    // Float output formats also override the vector domain for normals.
    p.mips.levels = MipLevels::Keyword(MipKeyword::None);
    p.format = if format.is_hdr()
        && !signed
        && !matches!(content, Content::Normal | Content::ModelSpaceNormal)
    {
        Format::Rgba16f
    } else {
        Format::Rgba8
    };
    let (width, height, ref range) = dds.levels[last];
    let source = Source {
        width,
        height,
        format: dds.format,
        data: &bytes[dds.payload_offset()..][range.clone()],
        check,
        threshold: if last == 0 { fit } else { None },
        signed,
    };
    let variance = options
        .bake
        .map(|b| Variance::new(b, (width, height), last > 0, p.mips.bake_clamp))
        .transpose()?;
    let First { img, counts, gloss } = source.first(
        &mut p,
        bc1_top && last == 0,
        variance.as_ref().map(|v| v.rule),
    )?;
    let base = counts.checked(last)?;
    let top = top.as_ref().unwrap_or(&base);
    let mut coverage = fit.map(|_| top.passing as f64 / (dds.width as f64 * dds.height as f64));
    if bc1_top {
        p.encoder.bc1_alpha = top.zero;
    } else if format == Format::Bc1 && matches!(content, Content::Colour(Alpha::Data)) {
        p.encoder.bc1_alpha = base.zero;
    }
    if format == Format::Bc1 && !p.encoder.bc1_alpha {
        // In strips the opaque box divides by exactly two or four, so
        // its alpha decision can wait until the counts have been merged.
        p.format_requested = Some(Format::Bc3);
        p.alpha.policy = AlphaPolicy::Remove;
        coverage = None;
    }
    // SignedRg is the engine's unclamped box average. Its quantizer would drop B.
    let work = Work {
        img,
        domain: if signed {
            Domain::SignedRg
        } else {
            domain_for(&p)
        },
        alpha_present: p.alpha.policy != AlphaPolicy::Remove,
        squared_roughness: None,
        nonfinite_samples: 0,
        source_coverage: None,
    };
    p.format = format;
    p.mips.levels = MipLevels::Keyword(MipKeyword::Full);
    Ok(Prepared {
        bytes,
        dds,
        missing,
        work,
        profile: p,
        coverage,
        signed,
        variance,
        gloss,
    })
}

impl Prepared<'_> {
    /// Encode only after the caller has checked the destination.
    pub fn finish(self) -> Result<Vec<u8>, Refused> {
        let Self {
            bytes,
            dds,
            missing,
            mut work,
            profile: p,
            coverage,
            signed,
            variance,
            mut gloss,
        } = self;
        let offset = dds.payload_offset();
        let last = dds.levels.len() - 1;
        let chain = {
            let _span = span(Stage::Mips);
            // The raw mean feeds the next box, even for vectors whose stored direction must be normalised.
            let weighted = mips::weighted_rgb(&work, &p);
            let mut levels = Vec::with_capacity(missing);
            for index in 1..=missing {
                let smallest = index == missing;
                let next = if smallest {
                    Rgba32F::new(0, 0, [0.; 4])
                } else {
                    mips::downsample(&work.img, weighted)
                };
                let mut level = std::mem::replace(&mut work.img, next);
                if let Some(b) = &variance {
                    b.apply(&mut level, index, smallest, &mut gloss);
                }
                mips::finalize_in_place(&mut level, work.domain, None);
                levels.push(level);
            }
            levels
        };
        drop(variance);
        if signed {
            work.domain = Domain::Stored;
        }
        let end = offset + dds.levels[last].2.end;
        let added: usize = chain
            .iter()
            .map(|m| dds.format.level_size(m.width, m.height))
            .sum();
        let mut out = Vec::with_capacity(end + added);
        out.extend_from_slice(&bytes[..end]);
        patch(&mut out, 8, dds.flags | DDSD_MIPMAPCOUNT);
        patch(&mut out, 28, (dds.levels.len() + missing) as u32);
        patch(&mut out, 108, dds.caps | DDSCAPS_COMPLEX | DDSCAPS_MIPMAP);
        for mut level in chain {
            if let Some(target) = coverage {
                let _span = span(Stage::Coverage);
                preserve_coverage(&mut level, target, p.alpha.threshold);
            }
            // The engine quantizes half-float magnitudes but clamps negatives to zero.
            let mut negative = Vec::new();
            if signed {
                for (i, v) in level.px.as_flattened_mut().iter_mut().enumerate() {
                    if *v < 0.0 {
                        negative.push(i);
                        *v = -*v;
                    }
                }
            }
            let input = {
                let _span = span(Stage::Quantize);
                to_encoder_input(&level, &work, &p)
            };
            let encoding = span(Stage::Encode);
            if matches!(dds.format, DdsPixelFormat::Bc2 { .. }) {
                append_bc2(&mut out, &input, level.width, level.height, &p);
                continue;
            }
            let mut data =
                encode_level(&input, level.width, level.height, &p, &EncodeCtx::default())
                    .expect("no cancellation token");
            drop(encoding);
            for i in negative {
                data[2 * i + 1] |= 0x80;
            }
            if matches!(dds.format, DdsPixelFormat::Rgba8 { .. }) {
                for px in data.as_chunks_mut::<4>().0 {
                    px.swap(0, 2);
                }
            }
            out.extend_from_slice(&data);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod reference;
