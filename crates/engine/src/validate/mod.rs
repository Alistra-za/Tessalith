//! Validation (spec §5.8): re-read the written DDS, decode every mip, check it against the profile.
//!
//! `alpha` holds the decoded-alpha statistics used by spike S5 and by Validate.
pub mod alpha;

use crate::analyse::CS_COMPLEX_GATE_CODE;
use crate::codes::{Code, Severity, Warning};
use crate::config::*;
use crate::coverage::coverage_fraction;
use crate::dds::{check_header, read_dds};
use crate::decode::{decode_level, Decoded};
use crate::quantize::EncoderInput;
use alpha::{alpha_stats, opaque_block_violations, AlphaStats};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Standalone validation of file-defined maps cares about the stored lanes.
/// RGBA and BGRA both carry four, although export always writes BGRA.
pub fn validation_format(
    format: crate::dds::DdsPixelFormat,
    st: Subtype,
) -> Option<(Format, bool)> {
    match format {
        crate::dds::DdsPixelFormat::Rgba8 { srgb } if st.is_custom() => Some((Format::Rgba8, srgb)),
        other => other.as_format(),
    }
}

/// Levels with fewer texels than this are not coverage-checked: a 1x1 level is 0 % or 100 %, and at 8x8 one
/// texel flipped by a one-code BC7 alpha error is already 1.6 points (the solver puts the boundary texel exactly
/// on the lowest passing code). At 16x16 one flip is 0.4 points.
const COVERAGE_MIN_TEXELS: u32 = 256;

/// Slack on the coverage tolerance, in points: a drift of exactly the tolerance is within it, but in f64
/// `(0.52 - 0.5) * 100.0` is 2.0000000000000018.
const COVERAGE_EPS: f64 = 1e-9;

/// A mip whose PSNR against the encoder input is below this warns (VAL-MIP-ERROR).
pub const MIN_MIP_PSNR_DB: f64 = 30.0;
/// Coverage may drift this many percentage points from mip 0 before VAL-COVERAGE.
pub const COVERAGE_TOLERANCE_PTS: f64 = 2.0;
/// A complex _m whose smallest-mip alpha is at or above this code warns (VAL-M-COMPLEX-MARGIN): 4 codes of
/// headroom below the gate at 251.
pub const COMPLEX_M_WARN_ALPHA: u8 = 247;
/// A decoded BC6H peak below this share of the source peak warns (VAL-BC6H-PEAK).
pub const BC6H_MIN_PEAK_RATIO: f64 = 0.8;
/// A plain _m whose alpha is not 255 over at least this share of blocks warns (VAL-PGPATCHER-50).
pub const PGPATCHER_NON_WHITE_SHARE: f64 = 0.5;
/// CS's complex-material gate, in 8-bit codes: smallest-mip alpha below 251/255 (spike S8).
const CS_COMPLEX_GATE: f64 = CS_COMPLEX_GATE_CODE as f64;

/// Community Shaders' complex-material decision, as read from its Lighting pixel shader in a RenderDoc
/// capture (spike S8, DECISIONS): it samples the `_m` at LOD 15 (the smallest mip) and
/// - `grey`: every pair of R, G, B differs by less than 4/255;
/// - `black`: R, G and B are all below 4/255 and 4/255 < alpha < 251/255 (a height-only `_m`);
/// - complex: not (`grey` and not `black`), and alpha below 251/255.
///
/// A smallest mip of more than one texel (non-square textures) is averaged, which is what a bilinear sample at
/// its centre reads.
struct CsComplexGate {
    rgb: [f64; 3],
    alpha: f64,
    grey: bool,
    black: bool,
}

impl CsComplexGate {
    fn of(px: &[[u8; 4]]) -> Self {
        let n = px.len().max(1) as f64;
        let mean = |c: usize| px.iter().map(|q| f64::from(q[c])).sum::<f64>() / n;
        let (rgb, alpha) = ([mean(0), mean(1), mean(2)], mean(3));
        let [r, g, b] = rgb;
        let grey = (r - g).abs() < 4.0 && (g - b).abs() < 4.0 && (r - b).abs() < 4.0;
        let black = rgb.iter().all(|&c| c < 4.0) && alpha > 4.0 && alpha < CS_COMPLEX_GATE;
        CsComplexGate {
            rgb,
            alpha,
            grey,
            black,
        }
    }

    fn complex(&self) -> bool {
        !(self.grey && !self.black) && self.alpha < CS_COMPLEX_GATE
    }
}

/// [`CsComplexGate::complex`] of a smallest mip, for `mip_quality::complex_m_gate_census` (Note PS1).
#[cfg(test)]
pub(crate) fn cs_reads_complex(px: &[[u8; 4]]) -> bool {
    CsComplexGate::of(px).complex()
}

pub struct ValidationInput<'a> {
    pub bytes: &'a [u8],
    pub profile: &'a Profile,
    /// What went into the encoder, largest level first (enables the per-mip error and exact-opaque checks).
    pub encoder_input: Option<&'a [EncoderInput]>,
    /// Coverage of mip 0 under the profile's threshold and comparison (enables the coverage check).
    /// Callers pass `None` when the alpha policy is `remove`: a removed channel decodes to all-255, which
    /// would otherwise be compared against the source's coverage.
    pub base_coverage: Option<f64>,
    /// Peak luminance of the HDR source (enables the BC6H peak check).
    pub source_peak: Option<f32>,
    pub expected_levels: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ValidationSummary {
    /// No `Error`-severity warning. True when `skipped`: nothing was checked.
    pub passed: bool,
    /// The header's mip count.
    pub levels: u32,
    pub min_mip_psnr_db: Option<f64>,
    /// Decoded-alpha statistics per level, for formats that carry alpha (BC1, BC3, BC7).
    pub alpha: Vec<AlphaStats>,
    /// Decoded coverage per level; filled only when the coverage check ran.
    pub coverage: Vec<f64>,
    pub bc6h_peak_ratio: Option<f64>,
    /// The run did not validate this output (`BatchRequest::validate` off): nothing was checked, `passed` is true
    /// and `levels` is the header's mip count.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skipped: bool,
}

impl ValidationSummary {
    /// The summary of an output the run did not validate: `levels` is the header's mip count per face.
    pub fn not_run(levels: u32) -> ValidationSummary {
        ValidationSummary {
            passed: true,
            levels,
            skipped: true,
            ..Default::default()
        }
    }
}

/// Note LG9: these types are validated whatever BatchRequest::validate says.
pub fn always_validated(st: Subtype) -> bool {
    st.is_complex_material() || st.is_complex_grass()
}

#[derive(Debug, Clone, PartialEq)]
pub struct ValidationReport {
    pub summary: ValidationSummary,
    pub warnings: Vec<Warning>,
}

/// PSNR in dB for a mean squared error over 8-bit values (99 dB when it is zero).
pub fn psnr_from_mse(mse: f64) -> f64 {
    if mse <= 1e-12 {
        99.0
    } else {
        10.0 * (65025.0 / mse).log10()
    }
}

/// PSNR in dB over the channels `ch` of two equally long images (99 dB when they are identical).
pub fn psnr(a: &[[u8; 4]], b: &[[u8; 4]], ch: &[usize]) -> f64 {
    let mut s = 0.0f64;
    for (x, y) in a.iter().zip(b) {
        for &c in ch {
            let e = x[c] as f64 - y[c] as f64;
            s += e * e;
        }
    }
    psnr_from_mse(s / (a.len() * ch.len()).max(1) as f64)
}

/// PSNR in dB of the Rec.709 luma (54, 183, 19 of 256, the integer weights `encoder.perceptual` gives rgbcx, Note FM42)
/// of two equally long images; 99 dB when identical. Alpha is not part of luma.
pub fn psnr_luma(a: &[[u8; 4]], b: &[[u8; 4]]) -> f64 {
    let y = |p: &[u8; 4]| {
        (54.0 * f64::from(p[0]) + 183.0 * f64::from(p[1]) + 19.0 * f64::from(p[2])) / 256.0
    };
    let s: f64 = a.iter().zip(b).map(|(x, z)| (y(x) - y(z)).powi(2)).sum();
    psnr_from_mse(s / a.len().max(1) as f64)
}

fn finish(mut summary: ValidationSummary, warnings: Vec<Warning>) -> ValidationReport {
    summary.passed = !warnings.iter().any(|w| w.severity == Severity::Error);
    ValidationReport { summary, warnings }
}

/// Re-read `inp.bytes`, decode every level and run the spec §5.8 checks for `inp.profile`.
///
/// Never panics on malformed bytes: header and decode failures become `VAL-HEADER` errors. `passed` is true
/// when no warning has `Error` severity.
///
/// Gating on the stored alpha (`alpha.policy != remove`):
/// - `VAL-M-GRAYSCALE` runs for every complex `_m`, with or without stored alpha: it applies CS's smallest-mip
///   grey rule ([`CsComplexGate`]), whose black exception reads the decoded alpha (255 when removed).
/// - `VAL-M-COMPLEX-MARGIN` and `VAL-M-HEIGHT-CLIP` measure the stored alpha and are skipped under `remove`
///   (they would only see the synthesised 255). A complex `_m` whose alpha is removed is Resolve's finding
///   (`LOSS-ALPHA-DATA` for a varying source, a violation for a flat one), not a Validate one.
/// - `VAL-PGPATCHER-50` likewise needs stored alpha.
/// - The remove guarantee (decoded alpha >= 254 for BC7 without `exact_opaque`, else 255) is checked for
///   BC1, BC3 and BC7 only; BC1 and BC3 store 255 exactly.
///
/// `encoder_input` is a contract with the caller: its level count and per-level texel counts must match the
/// file. A mismatch (level count, texel count, or LDR/HDR kind) is a caller bug; it is reported as `VAL-HEADER`.
pub fn validate(inp: &ValidationInput) -> ValidationReport {
    validate_with_edges(inp, None)
}

pub(crate) fn validate_with_edges(
    inp: &ValidationInput,
    edges: Option<crate::coverage::Edges>,
) -> ValidationReport {
    let p = inp.profile;
    let v = &p.validation;
    let mut s = ValidationSummary::default();
    let mut w: Vec<Warning> = vec![];
    let file = match read_dds(inp.bytes) {
        Ok(f) => f,
        Err(e) => {
            w.push(Warning::new(Code::ValHeader, e.to_string()));
            return finish(s, w);
        }
    };
    for msg in check_header(&file) {
        w.push(Warning::new(Code::ValHeader, msg));
    }
    s.levels = file.mip_count;
    if validation_format(file.format, p.subtype) != Some((p.format, p.srgb_tag())) {
        w.push(Warning::new(
            Code::ValHeader,
            format!(
                "file format {:?} != expected {:?} (srgb {})",
                file.format,
                p.format,
                p.srgb_tag()
            ),
        ));
        // Every later check reads the decoded data as the profile's format.
        return finish(s, w);
    }
    if p.subtype.is_custom() && (file.is_cubemap || p.alpha.policy != AlphaPolicy::Data) {
        w.push(Warning::new(
            Code::ValHeader,
            format!(
                "{} needs a 2D texture with alpha policy data.",
                p.subtype.id()
            ),
        ));
        return finish(s, w);
    }
    if p.subtype.is_custom()
        && !p
            .subtype
            .info()
            .encoding_pairs(p.target)
            .contains(&(p.format, p.color.tag))
    {
        w.push(Warning::new(
            Code::ValHeader,
            format!(
                "{} cannot store all channels of {} as linear data. Choose a compatible format.",
                p.format.id(),
                p.subtype.id()
            ),
        ));
        return finish(s, w);
    }
    if inp.expected_levels.is_some_and(|n| n != file.mip_count) {
        w.push(Warning::new(
            Code::ValHeader,
            format!(
                "mip count {} != expected {:?}",
                file.mip_count, inp.expected_levels
            ),
        ));
    }
    // A cube's surfaces are face-major (DECISIONS DS10); a 2D file has one face.
    let per_face = file.levels.len().max(1);
    let mip = |l: usize| {
        if file.is_cubemap {
            format!("face {} mip {}", l / per_face, l % per_face)
        } else {
            format!("mip {l}")
        }
    };
    // A warning's data: `level` (the surface index), plus `face` and `mip` on a cube, then `extra`'s keys.
    let level_data = |l: usize, extra: serde_json::Value| {
        let mut v = json!({ "level": l });
        if file.is_cubemap {
            v["face"] = json!(l / per_face);
            v["mip"] = json!(l % per_face);
        }
        if let (Some(m), serde_json::Value::Object(e)) = (v.as_object_mut(), extra) {
            m.extend(e);
        }
        v
    };
    let mut decoded = vec![];
    let surfaces = file.surfaces();
    for (lw, lh, range) in surfaces.iter().cloned() {
        match decode_level(file.format, lw, lh, &file.data[range]) {
            Ok(d) => decoded.push((lw, lh, d)),
            Err(e) => {
                w.push(Warning::new(Code::ValHeader, format!("decode failed: {e}")));
                return finish(s, w);
            }
        }
    }
    let alpha_present = p.alpha.policy != AlphaPolicy::Remove;

    // Per-mip error and exact-opaque blocks.
    let mut opaque_causes: Vec<String> = vec![];
    if let Some(enc) = inp.encoder_input {
        if enc.len() != decoded.len() {
            let msg = format!(
                "caller supplied encoder_input does not match the file: {} levels, the file {}",
                enc.len(),
                decoded.len()
            );
            w.push(Warning::new(Code::ValHeader, msg));
        }
        let ch: Vec<usize> = match p.format {
            _ if p.subtype.is_custom() => p
                .subtype
                .channel_layout()
                .iter()
                .enumerate()
                .filter_map(|(i, lane)| lane.is_some().then_some(i))
                .collect(),
            Format::Bc4 | Format::R8 | Format::L16 => vec![0],
            Format::Bc5 | Format::Rg8 => vec![0, 1],
            Format::Bc1 | Format::Rgb8 => vec![0, 1, 2],
            _ if alpha_present => vec![0, 1, 2, 3],
            _ => vec![0, 1, 2],
        };
        // M6 Track D (Note T5): fast preview checks PSNR on the smallest mip only (coverage runs on every level, Note Y6).
        let smallest_only = v.mips == ValidationMips::Smallest;
        for (l, ((lw, lh, d), e)) in decoded.iter().zip(enc).enumerate() {
            // Texel counts are checked for both kinds (Codex-B M1); only LDR levels get the metrics below.
            let (dn, en) = match (d, e) {
                (Decoded::Ldr(d), EncoderInput::Ldr(e)) if p.format != Format::L16 => {
                    (d.len(), e.len())
                }
                (Decoded::Ldr(d), EncoderInput::L16(e)) if p.format == Format::L16 => {
                    (d.len(), e.len())
                }
                (Decoded::Hdr(d), EncoderInput::Hdr(e)) => (d.len(), e.len()),
                _ => {
                    w.push(Warning::new(
                        Code::ValHeader,
                        format!(
                            "caller supplied encoder_input does not match the file: {} LDR/HDR kind differs", mip(l)
                        ),
                    ));
                    continue;
                }
            };
            if dn != en {
                let msg = format!(
                    "caller supplied encoder_input does not match the file: {} has {en} texels, the decoded level {dn}", mip(l)
                );
                w.push(Warning::new(Code::ValHeader, msg));
                continue;
            }
            let Decoded::Ldr(d) = d else { continue };
            if !smallest_only || (l + 1) % per_face == 0 {
                // Note FM43: a perceptual BC1, BC3 or BC7 trades RGB error for luma error on purpose, so it is scored
                // on the luma the encoder optimised, against the same floor.
                let luma = p.encoder.perceptual
                    && matches!(p.format, Format::Bc1 | Format::Bc3 | Format::Bc7);
                let q = match e {
                    EncoderInput::Ldr(e) if luma => psnr_luma(e, d),
                    EncoderInput::Ldr(e) => psnr(e, d, &ch),
                    EncoderInput::L16(e) => {
                        // The inspection decoder keeps only the high byte. PSNR uses both, in 8-bit units.
                        let bytes = &file.data[surfaces[l].2.clone()];
                        let sum: f64 = bytes
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .zip(e)
                            .map(|(&b, &v)| {
                                ((f64::from(u16::from_le_bytes(b)) - f64::from(v)) / 257.0).powi(2)
                            })
                            .sum();
                        psnr_from_mse(sum / en as f64)
                    }
                    EncoderInput::Hdr(_) => unreachable!(),
                };
                s.min_mip_psnr_db = Some(s.min_mip_psnr_db.map_or(q, |m| m.min(q)));
                if q < MIN_MIP_PSNR_DB {
                    let what = if luma { " luma" } else { "" };
                    w.push(
                        Warning::new(
                            Code::ValMipError,
                            format!("{}: {q:.2}{what} dB < {:.1} dB", mip(l), MIN_MIP_PSNR_DB),
                        )
                        .with_data(level_data(l, json!({"psnr": q}))),
                    );
                }
            }
            let EncoderInput::Ldr(e) = e else { continue };
            if p.format == Format::Bc7 && p.alpha.exact_opaque {
                let bad = opaque_block_violations(e, d, *lw, *lh);
                if bad > 0 {
                    opaque_causes.push(format!(
                        "{}: {bad} texels of all-255 blocks decode below 255",
                        mip(l)
                    ));
                }
            }
        }
    }

    // CS and ENB use the decoded bottom-left texel of mip 0 to detect complex grass (Design §3.6, ruling R8).
    if p.subtype.is_complex_grass() {
        if let Some((lw, lh, Decoded::Ldr(px))) = decoded.first() {
            let q = px[((lh - 1) * lw) as usize];
            let e = crate::grass::unit_err([q[0], q[1], q[2]].map(|c| f32::from(c) / 255.0));
            let limit = crate::grass::CS_GRASS_THRESHOLD - crate::grass::GRASS_GUARD_MARGIN;
            if e >= limit {
                w.push(
                    Warning::new(
                        Code::ValGrassDetect,
                        format!(
                            "decoded bottom-left texel ({}, {}, {}) fails the complex grass corner check \
                             (|L-1| = {e:.4}, limit {limit:.2}). Community Shaders may not detect this texture as complex grass",
                            q[0], q[1], q[2]
                        ),
                    )
                    .with_data(json!({ "texel": [q[0], q[1], q[2]], "err": e })),
                );
            }
        }
    }

    if p.format.has_alpha() {
        let ldr: Vec<(u32, u32, &Vec<[u8; 4]>)> = decoded
            .iter()
            .filter_map(|(a, b, d)| match d {
                Decoded::Ldr(px) => Some((*a, *b, px)),
                Decoded::Hdr(_) => None,
            })
            .collect();
        s.alpha = ldr.iter().map(|(_, _, px)| alpha_stats(px)).collect();

        let guarantee = if p.format == Format::Bc7 && !p.alpha.exact_opaque {
            254
        } else {
            255
        };
        let mut causes: Vec<String> = vec![];
        if p.alpha.policy == AlphaPolicy::Remove {
            for (l, st) in s.alpha.iter().enumerate() {
                if st.min < guarantee {
                    causes.push(format!(
                        "{}: decoded alpha {} below the guarantee {guarantee}",
                        mip(l),
                        st.min
                    ));
                }
            }
        }
        causes.extend(opaque_causes);
        // One error per file naming every cause: under `remove` with `exact_opaque` the opaque-block texels
        // are a subset of the decoded-alpha ones, so separate errors would only duplicate the finding.
        if !causes.is_empty() {
            w.push(
                Warning::new(Code::ValAlphaGuarantee, causes.join("; "))
                    .with_data(json!({"causes": causes})),
            );
        }

        if p.coverage_enabled() {
            if let Some(base) = inp.base_coverage {
                let edges = if p.mips.coverage_target == CoverageTarget::Sampled {
                    edges.or_else(|| {
                        ldr.first()
                            .map(|&(w, h, px)| crate::coverage::decoded_edges(px, w, h, p))
                    })
                } else {
                    None
                };
                for (l, (lw, lh, px)) in ldr.iter().enumerate() {
                    let c = if let Some(edges) = edges {
                        crate::coverage::decoded_fraction(px, *lw, p, edges)
                    } else {
                        coverage_fraction(
                            px.iter().map(|q| q[3] as f32 / 255.0),
                            p.alpha.threshold,
                            p.alpha.compare,
                        )
                    };
                    s.coverage.push(c);
                    if u64::from(*lw) * u64::from(*lh) >= u64::from(COVERAGE_MIN_TEXELS)
                        && (c - base).abs() * 100.0 > COVERAGE_TOLERANCE_PTS + COVERAGE_EPS
                    {
                        w.push(
                            Warning::new(
                                Code::ValCoverage,
                                format!(
                                    "{}: coverage {:.1}% vs base {:.1}%",
                                    mip(l),
                                    c * 100.0,
                                    base * 100.0
                                ),
                            )
                            .with_data(level_data(l, json!({"coverage": c, "base": base}))),
                        );
                    }
                }
            }
        }

        if p.subtype.is_complex_material() {
            if let Some((_, _, px)) = ldr.last() {
                let gate = CsComplexGate::of(px);
                if gate.grey && !gate.black {
                    let [r, g, b] = gate.rgb.map(|c| c.round());
                    w.push(
                        Warning::new(
                            Code::ValMGrayscale,
                            format!(
                                "smallest-mip RGB ({r}, {g}, {b}) is grey and not black: CS reads this _m as a plain \
                                 env mask, not a complex material"
                            ),
                        )
                        .with_data(json!({"smallest_rgb": gate.rgb})),
                    );
                }
                if alpha_present && gate.alpha >= f64::from(COMPLEX_M_WARN_ALPHA) {
                    // An averaged non-square smallest mip can be fractional: keep one decimal there.
                    let a = if gate.alpha.fract() == 0.0 {
                        format!("{}", gate.alpha)
                    } else {
                        format!("{:.1}", gate.alpha)
                    };
                    let message = if gate.alpha < CS_COMPLEX_GATE {
                        let below = (CS_COMPLEX_GATE - gate.alpha).ceil();
                        let s = if below == 1.0 { "" } else { "s" };
                        format!(
                            "smallest-mip alpha {a}/255 is {below} code{s} below CS's 251/255 complex gate; mip or \
                             encode drift can switch complex material off"
                        )
                    } else {
                        format!(
                            "smallest-mip alpha {a}/255 is at or above CS's 251/255 complex gate: CS reads this _m as \
                             a plain env mask (complex material and parallax off)"
                        )
                    };
                    w.push(Warning::new(Code::ValMComplexMargin, message).with_data(
                        json!({"smallest_alpha": gate.alpha, "complex": gate.complex()}),
                    ));
                }
            }
            if let (Some((_, _, px)), Some(h)) =
                (ldr.first(), p.subtype.channel_of(ChannelKind::Height))
            {
                let n = px.len().max(1) as f64;
                let clip = px
                    .iter()
                    .filter(|q| q[h] <= 4 || q[h] >= CS_COMPLEX_GATE_CODE)
                    .count() as f64
                    / n;
                // All texels <= 4 is a deliberate "no parallax" _m (the packed default), not a clipped height.
                let has_height = px.iter().any(|q| q[h] > 4);
                if alpha_present && has_height && clip > 0.25 {
                    w.push(Warning::new(
                        Code::ValMHeightClip,
                        format!("{:.0}% of height alpha is ≤4 or ≥251", clip * 100.0),
                    ));
                }
            }
        }

        if p.subtype.is_envmask() && alpha_present {
            if let Some(a0) = s.alpha.first() {
                if a0.share_not_255() >= PGPATCHER_NON_WHITE_SHARE {
                    w.push(Warning::new(
                        Code::ValPgpatcher50,
                        format!(
                            "{:.0}% of alpha is not 255: PGPatcher treats this _m as complex",
                            a0.share_not_255() * 100.0
                        ),
                    ));
                }
            }
        }
    }

    if p.format == Format::Bc6hUf16 {
        if let (Some(peak), Some((_, _, Decoded::Hdr(px)))) = (inp.source_peak, decoded.first()) {
            let dec_peak = px
                .iter()
                .map(|c| crate::image::luma_rgb(c[0], c[1], c[2]))
                .fold(0.0f32, f32::max);
            if peak > 0.0 {
                let r = (dec_peak / peak) as f64;
                s.bc6h_peak_ratio = Some(r);
                if r < BC6H_MIN_PEAK_RATIO {
                    w.push(Warning::new(
                        Code::ValBc6hPeak,
                        format!("BC6H keeps {:.0}% of the source peak", r * 100.0),
                    ));
                }
            }
        }
    }
    finish(s, w)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 3.0.0 record has no `skipped`: it reads as validated, and a validated summary writes none.
    #[test]
    fn a_summary_without_skipped_reads_as_validated() {
        let old: ValidationSummary = serde_json::from_str(
            r#"{"passed":true,"levels":7,"min_mip_psnr_db":null,"alpha":[],"coverage":[],"bc6h_peak_ratio":null}"#,
        )
        .unwrap();
        assert!(!old.skipped);
        let v = serde_json::to_value(ValidationSummary::default()).unwrap();
        assert!(v.get("skipped").is_none(), "{v}");
        let v = serde_json::to_value(ValidationSummary::not_run(7)).unwrap();
        assert_eq!(v["skipped"], true, "{v}");
        assert_eq!(v["passed"], true, "{v}");
        assert_eq!(v["levels"], 7, "{v}");
    }

    #[test]
    fn always_validated_goes_by_subtype() {
        assert!(always_validated(Subtype::ComplexMaterial));
        assert!(always_validated(Subtype::ComplexGrass));
        for st in [
            Subtype::Envmask,
            Subtype::Diffuse,
            Subtype::Normal,
            Subtype::Msn,
        ] {
            assert!(!always_validated(st), "{st:?}");
        }
    }
}
