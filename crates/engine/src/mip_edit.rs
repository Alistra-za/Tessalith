//! Build missing DDS levels or rebuild everything below level zero (Note XC).

use std::sync::LazyLock;

use crate::{
    config::{
        stores_two_channels, AlphaCompare, AlphaPolicy, Bc1Search, ColorContent, Effort, MipFilter,
        MipKeyword, MipLevels, NormalBase, Profile, SearchRadius, Subtype, Target,
    },
    encode::{encode_level, EncodeCtx},
    mips,
    ops::{preprocess, Domain},
    presets::PresetRegistry,
    quantize::to_encoder_input,
};
use texcore::{
    dds::{DdsPixelFormat, Format, DDSCAPS_COMPLEX, DDSCAPS_MIPMAP, DDSD_MIPMAPCOUNT},
    decode::decode_input_level_rgba,
    image::{code8, Rgba32F},
};

use texcore::dds::{full_chain_len, read_dds_header, DdsFile};
use texcore::mip_edit::{check_shape, patch};
pub use texcore::mip_edit::{levels_to_drop, resize, Refused};

/// How to filter the stored pixels when making smaller levels.
#[derive(Clone, Copy, Debug)]
pub enum Content {
    Colour(Alpha),
    Normal,
    ModelSpaceNormal,
    Linear,
}

/// How colour mips use transparency. Cutout passes codes above the threshold.
#[derive(Clone, Copy, Debug)]
pub enum Alpha {
    Opaque,
    Blend,
    Cutout { threshold: u8 },
}

fn encoder(format: DdsPixelFormat) -> Result<Format, Refused> {
    use DdsPixelFormat::*;
    match format {
        Rgba8 { .. } | Bgrx8 => Ok(Format::Rgba8),
        Bc2 { .. } => Ok(Format::Bc3),
        Bc6hSf16 => Err(Refused::Unsupported("signed BC6H")),
        La8 => Err(Refused::Unsupported("A8L8")),
        Rgba32f => Err(Refused::Unsupported("RGBA32F")),
        _ => Ok(format.as_format().unwrap().0),
    }
}

/// How many mips are missing down to 1x1. Header only.
/// A nonzero result for BC2 means adding levels will convert the file to BC3.
pub fn levels_to_add(dds: &DdsFile) -> Result<usize, Refused> {
    check_shape(dds)?;
    if dds.is_cubemap {
        return Err(Refused::Cube);
    }
    encoder(dds.format)?;
    Ok(full_chain_len(dds.width, dds.height) - dds.levels.len())
}

fn profile(content: Content, format: Format) -> Profile {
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
        _ => AlphaPolicy::Data,
    };
    p.encoder.effort = Effort::Max;
    p.encoder.bc45_search_radius = SearchRadius::Max;
    p.encoder.bc1_search = Bc1Search::Default;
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

// Texcore's BC3 interpolator adds one before division. bcenc's BC4 palette rounds instead.
fn palette(a: u8, b: u8) -> [u8; 8] {
    let mut p = [a, b, 0, 0, 0, 0, 0, 255];
    let steps = if a > b { 7 } else { 5 };
    for i in 1..steps {
        p[i + 1] = (((steps - i) * a as usize + i * b as usize + 1) / steps) as u8;
    }
    p
}

fn bc3_alpha(alpha: &[u8; 16], cut: Option<u8>) -> [u8; 8] {
    let bytes = bcenc::bc4_encode_alpha_max(alpha, cut.unwrap_or(128));
    let Some(cut) = cut else { return bytes };
    let p = palette(bytes[0], bytes[1]);
    let bits = u64::from_le_bytes(bytes);
    let same_side = |a: u8, b: u8| (a < cut) == (b < cut);
    if alpha
        .iter()
        .enumerate()
        .all(|(i, &a)| same_side(a, p[(bits >> (16 + 3 * i)) as usize & 7]))
    {
        return bytes;
    }

    // The guard only compares flip counts. Retry the 16x16 source endpoints
    // with nearest same-side selectors. (238,0) covers every cut within 17
    // except cuts above 238, where (255,17) does.
    let mut best = bcenc::bc4::Best::new();
    for e0 in (0..=255).step_by(17) {
        'pair: for e1 in (0..=255).step_by(17) {
            let p = palette(e0, e1);
            let mut err = 0;
            let mut sels = [0; 16];
            for (i, &a) in alpha.iter().enumerate() {
                let Some((j, &b)) = p
                    .iter()
                    .enumerate()
                    .filter(|&(_, &b)| same_side(a, b))
                    .min_by_key(|&(_, &b)| a.abs_diff(b))
                else {
                    continue 'pair;
                };
                let delta = a.abs_diff(b);
                err += u32::from(delta).pow(2);
                if delta > 17 || err >= best.err {
                    continue 'pair;
                }
                sels[i] = j as u8;
            }
            best = bcenc::bc4::Best { e0, e1, sels, err };
        }
    }
    best.bytes()
}

/// Add mips down to 1x1, returning [`Refused::NothingToDo`] for a full chain.
/// Adding mips to BC2 converts the whole file to BC3, preserving old colour blocks.
pub fn add(bytes: &[u8], content: Content) -> Result<Vec<u8>, Refused> {
    build(bytes, read_dds_header(bytes, bytes.len() as u64)?, content)
}

/// Keep level zero and rebuild all smaller levels. As with [add], BC2 becomes BC3.
/// A 1x1 texture returns [Refused::NothingToDo].
pub fn replace(bytes: &[u8], content: Content) -> Result<Vec<u8>, Refused> {
    let mut dds = read_dds_header(bytes, bytes.len() as u64)?;
    dds.levels.truncate(1);
    build(bytes, dds, content)
}

fn build(bytes: &[u8], dds: DdsFile, content: Content) -> Result<Vec<u8>, Refused> {
    let missing = levels_to_add(&dds)?;
    if missing == 0 {
        return Err(Refused::NothingToDo);
    }
    let format = encoder(dds.format)?;
    let mut p = profile(content, format);
    let offset = dds.payload_offset();
    let decode = |i: usize| {
        let (width, height, ref range) = dds.levels[i];
        let px =
            decode_input_level_rgba(dds.format, width, height, &bytes[offset..][range.clone()])?;
        Ok::<_, Refused>(Rgba32F { width, height, px })
    };
    let last = dds.levels.len() - 1;
    let mut base = decode(last)?;
    let mut coverage = None;
    let fit = p.alpha.policy == AlphaPolicy::Cutout && p.alpha.threshold < 255;
    if fit
        || (format == Format::Bc1
            && matches!(p.alpha.policy, AlphaPolicy::Blend | AlphaPolicy::Cutout))
    {
        let top = if last == 0 { &base } else { &decode(0)? };
        if fit {
            let passing = top
                .px
                .iter()
                .filter(|px| code8(px[3]) > p.alpha.threshold)
                .count();
            coverage = Some(passing as f64 / top.px.len() as f64);
        }
        p.encoder.bc1_alpha = format == Format::Bc1 && top.px.iter().any(|px| px[3] == 0.);
    }
    if format == Format::Bc1 && !p.encoder.bc1_alpha {
        // The engine's BC3 colour-only route guarantees four-colour BC1 blocks.
        p.format_requested = Some(Format::Bc3);
        p.alpha.policy = AlphaPolicy::Remove;
        coverage = None;
    }

    // Preprocess otherwise rounds the base to powers of two or whole blocks.
    // Float output formats also override the vector domain for normals.
    p.mips.levels = MipLevels::Keyword(MipKeyword::None);
    let signed = format == Format::Rgba16f && matches!(content, Content::Linear);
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
    p.format = if format.is_hdr()
        && !signed
        && !matches!(content, Content::Normal | Content::ModelSpaceNormal)
    {
        Format::Rgba16f
    } else {
        Format::Rgba8
    };
    let mut work = preprocess(base, &p);
    p.format = format;
    p.mips.levels = MipLevels::Keyword(MipKeyword::Full);
    // SignedRg is the engine's unclamped box average. Its quantizer would drop B.
    if signed {
        work.domain = Domain::SignedRg;
    }
    let chain = mips::build_chain(&work, &p);
    if signed {
        work.domain = Domain::Stored;
    }
    let end = offset + dds.levels[last].2.end;
    let added: usize = chain[1..]
        .iter()
        .map(|m| dds.format.level_size(m.width, m.height))
        .sum();
    let mut out = Vec::with_capacity(end + added);
    out.extend_from_slice(&bytes[..end]);
    patch(&mut out, 8, dds.flags | DDSD_MIPMAPCOUNT);
    patch(&mut out, 28, (dds.levels.len() + missing) as u32);
    patch(&mut out, 108, dds.caps | DDSCAPS_COMPLEX | DDSCAPS_MIPMAP);
    if let DdsPixelFormat::Bc2 { srgb } = dds.format {
        if dds.dx10.is_some() {
            patch(&mut out, 128, if srgb { 78 } else { 77 });
        } else {
            out[87] += 2; // DXT2 and DXT4 both signal premultiplied alpha.
        }
        let cut = match content {
            Content::Colour(Alpha::Cutout { threshold }) => threshold.checked_add(1),
            _ => Some(128),
        };
        for block in out[offset..].as_chunks_mut::<16>().0 {
            let alpha = std::array::from_fn(|i| ((block[i / 2] >> (4 * (i % 2))) & 15) * 17);
            block[..8].copy_from_slice(&bc3_alpha(&alpha, cut));
        }
    }
    for mut level in chain.into_iter().skip(1) {
        if let Some(target) = coverage {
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
        let input = to_encoder_input(&level, &work, &p);
        let mut data = encode_level(&input, level.width, level.height, &p, &EncodeCtx::default())
            .expect("no cancellation token");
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
