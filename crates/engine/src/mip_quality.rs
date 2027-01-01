//! Test-only measurements of the written DDS against a direct area reference.
use crate::api::{BatchRequest, CancelToken, Engine, Plan};
use crate::config::*;
use crate::coverage::passes;
use crate::dds::{read_dds, DdsFile};
use crate::decode::{decode_level, Decoded};
use crate::encode::{encode_prepared_level, Bc7Route};
use crate::events::{NullSink, Reporter};
use crate::image::Rgba32F;
use crate::manifest::{dispatched_isa, output_key, output_record, Manifest};
use crate::ops::Domain;
use crate::pipeline::{encode_levels, prepare, FileError, FileTracker, Keep, Prepared};
use crate::policy::{AcceptSuggestions, ResolvedJob};
use crate::quantize::{stored_rgb, unorm8, EncoderInput};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path, sync::Arc};

#[derive(Clone, Copy)]
enum RefKind {
    LinearLight {
        weighted: bool,
    },
    /// `rough`: the channel averaged as r², never weighted by alpha, and whether it holds gloss, r = 1 - g.
    Stored {
        rough: Option<(usize, bool)>,
        weighted: bool,
    },
    Vector {
        normalise: bool,
    },
    KeptNormal,
    SignedRg,
}

impl RefKind {
    /// The kind of level `i` of `n`: the smallest gloss level keeps the plain mean (Note PS3).
    fn at_level(self, i: usize, n: usize) -> RefKind {
        match self {
            RefKind::Stored {
                rough: Some((_, true)),
                weighted,
            } if i > 0 && i + 1 == n => RefKind::Stored {
                rough: None,
                weighted,
            },
            kind => kind,
        }
    }
}

fn ref_kind(prep: &Prepared, p: &Profile) -> RefKind {
    match prep.domain {
        Domain::LinearLight => RefKind::LinearLight {
            weighted: prep.weighted,
        },
        // From the kinds, not `Subtype::mip_rules`: the reference must not follow production's switch.
        Domain::Stored => RefKind::Stored {
            rough: (0..3).find_map(|c| {
                let rule = p.subtype.channel_layout()[c]?.mip_rule();
                (rule != MipRule::Plain).then_some((c, rule == MipRule::InverseSquaredRoughness))
            }),
            weighted: prep.weighted,
        },
        Domain::Normal
            if crate::mips::keeps_normal_lengths(
                p,
                p.subtype,
                prep.domain,
                prep.dims.len() as u32,
            ) =>
        {
            RefKind::KeptNormal
        }
        Domain::Normal | Domain::Msn => RefKind::Vector { normalise: true },
        Domain::SignedRg => RefKind::SignedRg,
        Domain::Hdr | Domain::HdrSrgb | Domain::DualVector(_) => {
            unreachable!(
                "HDR and dual-vector normals have no per-level score here (`score_prepared` returns first)"
            )
        }
    }
}

fn length([x, y, z]: [f64; 3]) -> f64 {
    (x * x + y * y + z * z).sqrt()
}

// Integer footprint endpoints avoid drift on odd dimensions. Overlaps are in units
// of 1/dest source texels and need only be divided by the footprint area once.
pub(crate) fn overlaps(i: u32, src: u32, dest: u32) -> impl Iterator<Item = (u32, f64)> {
    let step = u64::from(dest);
    let lo = u64::from(i) * u64::from(src);
    let hi = lo + u64::from(src);
    (lo / step..hi.div_ceil(step))
        .map(move |j| (j as u32, (hi.min((j + 1) * step) - lo.max(j * step)) as f64))
}

fn reference_level(base: &Rgba32F, to: (u32, u32), kind: RefKind) -> Vec<[f64; 4]> {
    area_means(base, to, kind, true, false, None)
}

/// `squared_alpha`: alpha is a coat roughness, averaged as r² (Note PR7). `weights`: the alpha that weights RGB where it
/// is not `base`'s own ([`Prepared::weight_alpha`]).
fn area_means(
    base: &Rgba32F,
    to: (u32, u32),
    kind: RefKind,
    flat_on_cancel: bool,
    squared_alpha: bool,
    weights: Option<&[f32]>,
) -> Vec<[f64; 4]> {
    if to == (base.width, base.height) {
        return base.px.iter().map(|p| p.map(f64::from)).collect();
    }
    let (w, h) = to;
    let area = f64::from(base.width) * f64::from(base.height);
    let mut level = Vec::with_capacity(w as usize * h as usize);
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0.; 4];
            let mut weighted = [0.; 3];
            let mut weight_sum = 0.;
            let mut radii = 0.;
            for (cy, wy) in overlaps(y, base.height, h) {
                for (cx, wx) in overlaps(x, base.width, w) {
                    let weight = wy * wx;
                    let mut p = base.at(cx, cy).map(f64::from);
                    if squared_alpha {
                        p[3] *= p[3];
                    }
                    match kind {
                        RefKind::LinearLight { weighted: true }
                        | RefKind::Stored { weighted: true, .. } => {
                            let at = cy as usize * base.width as usize + cx as usize;
                            let a = weight * weights.map_or(p[3], |w| f64::from(w[at]));
                            weight_sum += a;
                            for c in 0..3 {
                                weighted[c] += p[c] * a;
                            }
                        }
                        RefKind::KeptNormal => radii += weight * length([p[0], p[1], p[2]]),
                        _ => {}
                    }
                    if let RefKind::Stored {
                        rough: Some((c, gloss)),
                        ..
                    } = kind
                    {
                        let r = if gloss { 1. - p[c].clamp(0., 1.) } else { p[c] };
                        p[c] = r * r;
                    }
                    for c in 0..4 {
                        sum[c] += weight * p[c];
                    }
                }
            }
            let mut p = sum.map(|v| v / area);
            if squared_alpha {
                p[3] = p[3].sqrt();
            }
            match kind {
                RefKind::LinearLight { weighted: true } if weight_sum > 0. => {
                    for c in 0..3 {
                        p[c] = weighted[c] / weight_sum;
                    }
                }
                RefKind::Stored {
                    rough,
                    weighted: by_alpha,
                } => {
                    let squared = rough.map(|(c, gloss)| {
                        let r = p[c].sqrt();
                        (c, if gloss { 1. - r } else { r })
                    });
                    if by_alpha && weight_sum > 0. {
                        for c in 0..3 {
                            p[c] = weighted[c] / weight_sum;
                        }
                    }
                    if let Some((c, v)) = squared {
                        p[c] = v;
                    }
                }
                RefKind::KeptNormal | RefKind::Vector { normalise: true } => {
                    let len = length([p[0], p[1], p[2]]);
                    let radius = if matches!(kind, RefKind::KeptNormal) {
                        radii / area
                    } else {
                        1.
                    };
                    if len > 1e-8 {
                        let max = p[0].abs().max(p[1].abs()).max(p[2].abs());
                        let scale = (radius / len).min(1. / max);
                        for v in &mut p[..3] {
                            *v *= scale;
                        }
                    } else if flat_on_cancel {
                        p[..3].copy_from_slice(&[0., 0., radius.min(1.)]);
                    }
                }
                _ => {}
            }
            level.push(p);
        }
    }
    level
}

// The exact sRGB encode of a linear value, clamped to [0, 1] first.
pub(crate) fn linear_to_srgb_f64(x: f64) -> f64 {
    let x = x.clamp(0., 1.);
    if x <= 0.0031308 {
        12.92 * x
    } else {
        1.055 * x.powf(1. / 2.4) - 0.055
    }
}

fn stored_from_reference(level: &[[f64; 4]], kind: RefKind) -> Vec<[f64; 4]> {
    level
        .iter()
        .map(|&src| {
            let mut p = src;
            for v in &mut p[..3] {
                *v = match kind {
                    RefKind::LinearLight { .. } => linear_to_srgb_f64(*v),
                    RefKind::Vector { .. } | RefKind::KeptNormal | RefKind::SignedRg => {
                        0.5 * *v + 0.5
                    }
                    RefKind::Stored { .. } => *v,
                }
            }
            if matches!(kind, RefKind::SignedRg) {
                p[2] = 0.;
            }
            p
        })
        .collect()
}

fn stored_reference(
    base: &Rgba32F,
    to: (u32, u32),
    kind: RefKind,
    domain: Domain,
    squared_alpha: bool,
    weights: Option<&[f32]>,
) -> Vec<[f64; 4]> {
    // Tangent space has a flat +Z. A cancelling model-space footprint has no preferred axis.
    let level = area_means(
        base,
        to,
        kind,
        domain != Domain::Msn,
        squared_alpha,
        weights,
    );
    stored_from_reference(&level, kind)
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum AlphaScore {
    None,
    Values,
    Coverage,
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum NormalScore {
    None,
    Xyz { keep: bool },
    RebuiltZ,
}
struct Scoring {
    rgb: Vec<usize>,
    alpha: AlphaScore,
    normal: NormalScore,
}

fn scored_channels(p: &Profile, alpha_present: bool, kind: RefKind) -> Scoring {
    use Format::*;
    let rgb = match p.format {
        Bc4 | R8 | L16 => vec![0],
        Bc5 | Rg8 => vec![0, 1],
        Bc1 | Bc3 | Bc7 | Rgb8 | Rgba8 => vec![0, 1, 2],
        Bc6hUf16 | Rgba16f => unreachable!("HDR is not scored"),
    };
    let alpha = match p.format {
        Bc1 if alpha_present && p.bc1_one_bit_alpha() => AlphaScore::Coverage,
        Bc3 | Bc7 | Rgba8 if alpha_present => AlphaScore::Values,
        _ => AlphaScore::None,
    };
    let normal = if matches!(crate::ops::domain_for(p), Domain::Normal | Domain::Msn) {
        match rgb.len() {
            2 => NormalScore::RebuiltZ,
            3 => NormalScore::Xyz {
                keep: matches!(kind, RefKind::KeptNormal),
            },
            _ => NormalScore::None,
        }
    } else {
        NormalScore::None
    };
    Scoring { rgb, alpha, normal }
}

fn rebuilt_z(x: f64, y: f64) -> f64 {
    (1. - x * x - y * y).max(0.).sqrt()
}
fn vectors(px: &[[f64; 4]], mode: NormalScore) -> Vec<[f64; 3]> {
    px.iter()
        .map(|p| {
            let [x, y, z, _] = p.map(|c| 2. * c - 1.);
            let z = match mode {
                NormalScore::RebuiltZ => rebuilt_z(x, y),
                _ => z,
            };
            [x, y, z]
        })
        .collect()
}

fn mse_codes(a: &[[f64; 4]], b: &[[f64; 4]], ch: &[usize], mask: Option<&[bool]>) -> f64 {
    assert_eq!(a.len(), b.len());
    if let Some(mask) = mask {
        assert_eq!(mask.len(), a.len());
    }
    let mut sum = 0.;
    let mut count = 0usize;
    for (i, (a, b)) in a.iter().zip(b).enumerate() {
        if mask.is_some_and(|m| !m[i]) {
            continue;
        }
        for &c in ch {
            sum += ((a[c] - b[c]) * 255.).powi(2);
        }
        count += ch.len();
    }
    sum / count.max(1) as f64
}

fn psnr(mse: f64) -> String {
    if mse == 0. {
        "exact".into()
    } else {
        format!("{:.2} dB", 10. * (255f64.powi(2) / mse).log10())
    }
}

fn coverage(alpha: impl Iterator<Item = u8>, threshold: u8, compare: AlphaCompare) -> f64 {
    let (mut pass, mut total) = (0usize, 0usize);
    for a in alpha {
        pass += usize::from(passes(a, threshold, compare));
        total += 1;
    }
    pass as f64 / total.max(1) as f64
}

fn coverage_baseline(prep: &Prepared, p: &Profile) -> Option<f64> {
    prep.base_coverage.or_else(|| {
        (prep.alpha_present && p.alpha.policy == AlphaPolicy::Blend).then(|| {
            coverage(
                prep.chain[0].px.iter().map(|q| unorm8(q[3])),
                p.alpha.threshold,
                p.alpha.compare,
            )
        })
    })
}

fn stats(mut values: Vec<f64>) -> (f64, f64, f64) {
    assert!(!values.is_empty());
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    values.sort_unstable_by(f64::total_cmp);
    let percentile = |pc: usize| values[(values.len() * pc).div_ceil(100) - 1];
    (mean, percentile(1), percentile(99))
}
fn normal_lengths(px: &[[f64; 3]]) -> (f64, f64, f64) {
    stats(px.iter().copied().map(length).collect())
}
fn angle_stats(a: &[[f64; 3]], b: &[[f64; 3]]) -> (f64, f64) {
    assert_eq!(a.len(), b.len());
    // A zero vector has no direction. An all-undefined level writes null angles.
    let angles: Vec<_> = a
        .iter()
        .zip(b)
        .filter_map(|(&a, &b)| {
            let denom = length(a) * length(b);
            let dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            (denom > 0.).then(|| (dot / denom).clamp(-1., 1.).acos().to_degrees())
        })
        .collect();
    if angles.is_empty() {
        return (f64::NAN, f64::NAN);
    }
    let (mean, _, p99) = stats(angles);
    (mean, p99)
}
fn normal_metrics(d: &[[f64; 4]], r: &[[f64; 4]], mode: NormalScore) -> Value {
    let (d, r) = (vectors(d, mode), vectors(r, mode));
    let (mean, p99) = angle_stats(&d, &r);
    let mut row = json!({"angle_mean_degrees":mean,"angle_p99_degrees":p99});
    if let NormalScore::Xyz { keep } = mode {
        let (mean, p1, p99) = normal_lengths(&d);
        let target = if keep {
            r.iter().copied().map(length).sum::<f64>() / r.len() as f64
        } else {
            1.
        };
        row["length_mean"] = json!(mean);
        row["length_p1"] = json!(p1);
        row["length_p99"] = json!(p99);
        row["length_target_mean"] = json!(target);
        row["length_error_mean"] = json!(mean - target);
        let absolute_error = d
            .iter()
            .zip(&r)
            .map(|(&d, &r)| (length(d) - if keep { length(r) } else { 1. }).abs())
            .sum::<f64>();
        row["length_mean_absolute_error"] = json!(absolute_error / d.len() as f64);
    }
    row
}

fn edge_band(
    alpha: &[u8],
    w: u32,
    h: u32,
    threshold: u8,
    compare: AlphaCompare,
    radius: u32,
) -> (Vec<usize>, Vec<usize>) {
    assert_eq!(alpha.len(), w as usize * h as usize);
    let (mut edge, mut inside) = (vec![], vec![]);
    for (i, &a) in alpha.iter().enumerate() {
        if !passes(a, threshold, compare) {
            continue;
        }
        let (x, y) = ((i % w as usize) as u32, (i / w as usize) as u32);
        let near = (y.saturating_sub(radius)..=y.saturating_add(radius).min(h - 1)).any(|cy| {
            (x.saturating_sub(radius)..=x.saturating_add(radius).min(w - 1)).any(|cx| {
                !passes(
                    alpha[cy as usize * w as usize + cx as usize],
                    threshold,
                    compare,
                )
            })
        });
        if near {
            edge.push(i);
        } else {
            inside.push(i);
        }
    }
    (edge, inside)
}
fn edge_metrics(
    d: &[[f64; 4]],
    r: &[[f64; 4]],
    (band, inside): &(Vec<usize>, Vec<usize>),
) -> Value {
    let mse = |indices: &[usize]| {
        let mut sum = 0.;
        for &i in indices {
            for c in 0..3 {
                sum += ((d[i][c] - r[i][c]) * 255.).powi(2);
            }
        }
        sum / (indices.len() * 3).max(1) as f64
    };
    json!({"band_texels":band.len(),"interior_texels":inside.len(),"band_mse":mse(band),"interior_mse":mse(inside)})
}

pub(crate) fn reporter() -> Reporter {
    Reporter::new(Arc::new(NullSink), "mip-quality")
}
pub(crate) fn plan(input: &Path, out: &Path, sets: &str) -> Plan {
    let mut req = BatchRequest::new(vec![input.to_owned()], out.to_owned(), Target::Cs);
    req.target = None;
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    req.overrides = sets
        .split(';')
        .filter(|s| !s.is_empty())
        .map(|s| crate::overrides::parse_set(s).unwrap())
        .collect();
    Engine::new()
        .unwrap()
        .plan(req, &reporter(), &CancelToken::default())
        .unwrap()
}
pub(crate) fn prepare_job(job: &ResolvedJob) -> Result<Prepared, FileError> {
    prepare(
        job,
        &CancelToken::default(),
        &FileTracker::default(),
        Keep::Preview { max_size: u32::MAX },
    )
}
pub(crate) type ScoreResult<T> = Result<T, (&'static str, String)>;

/// Level `i` as the export encodes it; `route` is the job's [`crate::encode::route`].
fn encoded(prep: &Prepared, i: usize, p: &Profile, route: Bc7Route) -> ScoreResult<Vec<u8>> {
    let (w, h) = prep.dims[i];
    encode_prepared_level(
        &prep.inputs[i],
        prep.bc6h.get(i),
        w,
        h,
        p,
        &crate::encode::EncodeCtx {
            cancel: None,
            route,
            alpha_zero: prep.alpha_zero,
        },
    )
    .map_err(|e| ("encode failed", format!("level {i}: {e}")))
}
pub(crate) fn ldr(input: &EncoderInput) -> &[[u8; 4]] {
    let EncoderInput::Ldr(px) = input else {
        unreachable!("HDR is not scored")
    };
    px
}
pub(crate) fn codes(px: &[[u8; 4]]) -> Vec<[f64; 4]> {
    px.iter().map(|p| p.map(|c| f64::from(c) / 255.)).collect()
}
fn engine_stored(img: &Rgba32F, domain: Domain) -> Vec<[f64; 4]> {
    img.px
        .iter()
        .map(|p| {
            let [r, g, b] = stored_rgb(p, domain);
            [r, g, b, p[3]].map(f64::from)
        })
        .collect()
}
pub(crate) fn decode_codes(
    fmt: crate::dds::DdsPixelFormat,
    w: u32,
    h: u32,
    bytes: &[u8],
) -> ScoreResult<Vec<[u8; 4]>> {
    let Decoded::Ldr(px) =
        decode_level(fmt, w, h, bytes).map_err(|e| ("decode failed", e.to_string()))?
    else {
        unreachable!("HDR is not scored")
    };
    Ok(px)
}

/// What every level of one output is scored against, resolved once per output: the reference kind, the channel a
/// normal-variance bake rewrites below mip 0 (the r² roughness or the glossiness channel), dropped from scoring, the
/// add of each texel of a baked gloss's smallest level, which is scored (Note PS3), and whether a coat's alpha is
/// self-baked (dropped too) or averages r² (Note PR7).
struct LevelRules {
    kind: RefKind,
    baked: Option<usize>,
    smallest_gloss_add: Option<Vec<f64>>,
    coat_baked: bool,
    coat_roughness: bool,
}

fn level_rules(job: &ResolvedJob, prep: &Prepared) -> ScoreResult<LevelRules> {
    let p = &job.profile;
    let kind = ref_kind(prep, p);
    let last = prep.dims.len() - 1;
    let smallest_gloss_add = match (&job.bake, kind) {
        (
            Some(b),
            RefKind::Stored {
                rough: Some((_, true)),
                ..
            },
        ) if last > 0 => {
            let lengths = b.load_lengths().map_err(|e| ("bake load failed", e))?;
            // A footprint of at most one `_n` texel has no level: it adds nothing.
            let spread = usize::try_from(last as i64 + i64::from(b.shift))
                .ok()
                .and_then(|m| lengths.level(m));
            let (w, h) = prep.dims[last];
            Some(match spread {
                Some(l) => l
                    .len
                    .iter()
                    .map(|&l| reference_add(0.5, f64::from(l), p.mips.bake_clamp))
                    .collect(),
                None => vec![0.; w as usize * h as usize],
            })
        }
        _ => None,
    };
    Ok(LevelRules {
        kind,
        baked: match kind {
            RefKind::Stored {
                rough: Some((c, _)),
                ..
            } if job.bake.is_some() => Some(c),
            _ => None,
        },
        smallest_gloss_add,
        coat_baked: crate::mips::coat_self_bake(p, prep.domain, prep.alpha_present).is_some(),
        coat_roughness: crate::mips::averages_coat_roughness(p, prep.alpha_present),
    })
}

fn score_level(
    job: &ResolvedJob,
    prep: &Prepared,
    i: usize,
    dds: &DdsFile,
    baseline: Option<f64>,
    rules: &LevelRules,
) -> ScoreResult<Value> {
    let p = &job.profile;
    let kind = rules.kind.at_level(i, dds.levels.len());
    let (w, h, range) = &dds.levels[i];
    let reference = |kind| {
        let weights = prep.weight_alpha.as_deref();
        let coat = rules.coat_roughness;
        stored_reference(&prep.chain[0], (*w, *h), kind, prep.domain, coat, weights)
    };
    let mut r = reference(kind);
    // The smallest level of a baked gloss: the plain mean above, and where the bake adds, from the mean of (1 - g)².
    let smallest_gloss = match (&rules.smallest_gloss_add, rules.baked) {
        (Some(add), Some(c)) if i > 0 && i + 1 == dds.levels.len() => Some((add, c)),
        _ => None,
    };
    if let Some((add, c)) = smallest_gloss {
        for ((r, averaged), &add) in r.iter_mut().zip(reference(rules.kind)).zip(add) {
            if add > 0. {
                let alpha = (1. - averaged[c]).powi(2);
                r[c] = 1. - (alpha * alpha + add).min(1.).powf(0.25);
            }
        }
    }
    let e = engine_stored(&prep.chain[i], prep.domain);
    let bytes = &dds.data[range.clone()];
    let (q, d, raw_q, raw_d) = if let EncoderInput::L16(samples) = &prep.inputs[i] {
        let grey = |v| [f64::from(v) / 65535., 0., 0., 1.];
        let q = samples.iter().copied().map(grey).collect();
        let d = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&v| grey(u16::from_le_bytes(v)))
            .collect();
        (q, d, &[][..], vec![])
    } else {
        let raw_q = ldr(&prep.inputs[i]);
        let raw_d = decode_codes(dds.format, *w, *h, bytes)?;
        (codes(raw_q), codes(&raw_d), raw_q, raw_d)
    };
    let mut scoring = scored_channels(p, prep.alpha_present, kind);
    if i > 0 && smallest_gloss.is_none() {
        scoring.rgb.retain(|&c| rules.baked != Some(c));
    }
    if i > 0 && rules.coat_baked {
        scoring.alpha = AlphaScore::None;
    }
    let mask = (scoring.alpha == AlphaScore::Coverage)
        .then(|| raw_q.iter().map(|p| p[3] != 0).collect::<Vec<bool>>());
    let texels = mask
        .as_ref()
        .map_or(r.len(), |m| m.iter().filter(|&&pass| pass).count());
    let mut row = json!({"level":i,"texels":texels,"level_texels":r.len(),"mse":{},"delta_mse":{}});
    let mut group = |name: &str, channels: &[usize], mask: Option<&[bool]>| {
        if channels.is_empty() || mask.is_some_and(|m| !m.iter().any(|&pass| pass)) {
            return;
        }
        let er = mse_codes(&e, &r, channels, mask);
        let qr = mse_codes(&q, &r, channels, mask);
        let dr = mse_codes(&d, &r, channels, mask);
        for (step, value) in [
            ("e", er),
            ("q", qr),
            ("d", dr),
            ("q_vs_e", mse_codes(&q, &e, channels, mask)),
            ("d_vs_q", mse_codes(&d, &q, channels, mask)),
        ] {
            row["mse"][format!("{step}_{name}")] = json!(value);
        }
        row["delta_mse"][format!("q_minus_e_{name}")] = json!(qr - er);
        row["delta_mse"][format!("d_minus_q_{name}")] = json!(dr - qr);
        row["psnr"][name] = json!(psnr(dr));
    };
    group("rgb", &scoring.rgb, mask.as_deref());
    if scoring.alpha == AlphaScore::Values {
        group("alpha", &[3], None);
    }
    if let Some(base) = baseline.filter(|_| scoring.alpha != AlphaScore::None) {
        let measured = coverage(
            raw_d.iter().map(|q| q[3]),
            p.alpha.threshold,
            p.alpha.compare,
        );
        row["coverage"] = json!({"decoded":measured,"baseline":base,"drift_pp":100.*(measured-base),
            "step":if prep.base_coverage.is_some() {"coverage"} else {"no coverage step"}});
    }
    if scoring.normal != NormalScore::None {
        row["normal"] = normal_metrics(&d, &r, scoring.normal);
    }
    if prep.weighted && prep.alpha_present {
        let alpha: Vec<_> = prep.chain[i].px.iter().map(|p| unorm8(p[3])).collect();
        let masks = edge_band(&alpha, *w, *h, p.alpha.threshold, p.alpha.compare, 2);
        row["edge"] = edge_metrics(&d, &r, &masks);
    }
    Ok(row)
}

pub(crate) struct JobScore {
    pub(crate) row: Value,
    pub(crate) isa_skipped: bool,
}

fn score_prepared(
    job: &ResolvedJob,
    prep: &Prepared,
    dds: &DdsFile,
    isa: &str,
    score: &mut JobScore,
) -> ScoreResult<()> {
    let p = &job.profile;
    let layout_matches = dds
        .format
        .as_format()
        .is_some_and(|(format, _)| format == p.format)
        && prep.dims.len() == dds.mip_count as usize
        && dds
            .levels
            .iter()
            .map(|(w, h, _)| (*w, *h))
            .eq(prep.dims.iter().copied());
    if !layout_matches {
        score.row["why"] = json!("layout mismatch");
        return Ok(());
    }
    // The format matches; its UNORM/sRGB bit must too (validate's check), since the renderer reads the DDS's own bit.
    if dds.format.as_format().map(|(_, srgb)| srgb) != Some(p.srgb_tag()) {
        score.row["why"] = json!("srgb flag mismatch");
        return Ok(());
    }
    score.isa_skipped =
        matches!(p.format, Format::Bc7 | Format::Bc6hUf16) && isa != dispatched_isa();
    if !score.isa_skipped {
        let mut mismatches = Vec::new();
        let last = prep.inputs.len() - 1;
        let first = 1.min(last);
        let route = crate::encode::route(job);
        crate::pipeline::check_opaque(prep, route, job.data_alpha)
            .map_err(|e| ("encode failed", e.to_string()))?;
        // RDO and the BC1 Strong pre-filter are steps of the export's own loop, which encodes every level.
        let with_rdo = crate::rdo::lambda(p)
            .map(|_| {
                let (cancel, rep) = (CancelToken::default(), reporter());
                let data = job.data_alpha;
                encode_levels(prep, p, route, data, true, &cancel, &rep, "", None, None)
            })
            .transpose()
            .map_err(|e| ("encode failed", e.to_string()))?;
        for i in std::iter::once(first).chain((last != first).then_some(last)) {
            let rebuilt = match &with_rdo {
                Some(levels) => levels[i].clone(),
                None => encoded(prep, i, p, route)?,
            };
            if rebuilt != dds.data[dds.levels[i].2.clone()] {
                mismatches.push(i);
            }
        }
        if !mismatches.is_empty() {
            score.row["mismatched_levels"] = json!(mismatches);
            score.row["why"] = json!("rebuild mismatch");
            return Ok(());
        }
    }
    // HDR participates in the byte self-check above. These quality metrics use LDR codes: an in-range HDR job is left
    // to the compare scorer's hook (`score_record_with`), any other HDR job is not scored.
    if p.format.is_hdr() {
        if hdr_in_range(prep) {
            score.row["hdr_in_range"] = json!(true);
        } else {
            score.row["why"] = json!("hdr");
        }
        return Ok(());
    }
    // Note PP: scoring it needs two vectors read from RG and BA; `dual_vector`'s own tests check its levels.
    if matches!(prep.domain, Domain::DualVector(_)) {
        score.row["why"] = json!("normal and flow in one map");
        return Ok(());
    }
    let baseline = coverage_baseline(prep, p);
    let rules = level_rules(job, prep)?;
    score.row["per_level"] = (0..dds.levels.len())
        .map(|i| score_level(job, prep, i, dds, baseline, &rules))
        .collect::<ScoreResult<Value>>()?;
    Ok(())
}

/// An HDR job the compare scorer can score as colour (Task 6 of the faster-Kaiser plan): not alpha-weighted, no
/// coverage step, and every RGB value of its own mip 0 within [0, 1], so its decoded levels clamped to [0, 1] are SDR
/// colour in a half-float container (linear in `Domain::Hdr`, sRGB-encoded in `Domain::HdrSrgb`, Note NC3). Cost: one
/// read of mip 0, once per scored job.
pub(crate) fn hdr_in_range(prep: &Prepared) -> bool {
    prep.domain.is_hdr()
        && !prep.weighted
        && prep.base_coverage.is_none()
        && prep.chain[0]
            .px
            .iter()
            .all(|p| p[..3].iter().all(|v| (0.0..=1.0).contains(v)))
}

pub(crate) fn score_record(
    job: &ResolvedJob,
    output: &str,
    record: &Value,
    prepare_job: impl FnOnce(&ResolvedJob) -> Result<Prepared, FileError>,
) -> JobScore {
    // This scorer has no HDR metric: an in-range HDR job stays skipped here, with its eligibility in the row.
    score_record_with(job, output, record, prepare_job, |_, _, score| {
        if score.row.get("hdr_in_range").is_some() {
            score.row["why"] = json!("hdr");
        }
        Ok(())
    })
}

// `score_record`, plus `then` run inside the same `catch_unwind` right after `score_prepared` returns with no
// `why`, while the prepared data and the read DDS are both live (the multi-configuration scorer's hook).
pub(crate) fn score_record_with(
    job: &ResolvedJob,
    output: &str,
    record: &Value,
    prepare_job: impl FnOnce(&ResolvedJob) -> Result<Prepared, FileError>,
    then: impl FnOnce(&Prepared, &DdsFile, &mut JobScore) -> ScoreResult<()>,
) -> JobScore {
    let p = &job.profile;
    // The manifest retains the validated mip count even when the DDS is missing.
    let mut score = JobScore {
        row: json!({"output":output,"format":p.format,"subtype":p.subtype,
        "levels":record["validation"]["levels"].as_u64()}),
        isa_skipped: false,
    };
    let excluded = if job.cube.is_some() || p.subtype == Subtype::Cubemap {
        Some("cube")
    } else if p.subtype == Subtype::ComplexGrass {
        Some("complex grass")
    } else {
        None
    };
    if let Some(why) = excluded {
        score.row["why"] = json!(why);
        return score;
    }
    let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let bytes = fs::read(&job.output).map_err(|e| ("read failed", e.to_string()))?;
        let dds = read_dds(&bytes).map_err(|e| ("invalid dds", e.to_string()))?;
        drop(bytes);
        score.row["levels"] = json!(dds.mip_count);
        if dds.is_cubemap {
            score.row["why"] = json!("cube");
            return Ok(());
        }
        let isa = record["isa"]
            .as_str()
            .ok_or_else(|| ("missing isa", "manifest has no ISA string".into()))?;
        let prep = prepare_job(job).map_err(|e| ("prepare failed", e.to_string()))?;
        score_prepared(job, &prep, &dds, isa, &mut score)?;
        if score.row.get("why").is_none() {
            then(&prep, &dds, &mut score)?;
        }
        Ok(())
    }));
    let (why, detail) = match attempt {
        Ok(Ok(())) => return score,
        Ok(Err(error)) => error,
        Err(payload) => (
            "scoring panic",
            payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_else(|| "non-string panic payload".into()),
        ),
    };
    score.row["why"] = json!(why);
    score.row["detail"] = json!(detail);
    score
}
fn score_job(job: &ResolvedJob, out_root: &Path) -> JobScore {
    let key = output_key(out_root, &job.output);
    let records = Manifest::at(out_root).read().unwrap();
    let record = output_record(&records, out_root, &job.output).unwrap();
    score_record(job, &key, &record.raw, prepare_job)
}

/// The seeded ranking key of `key`: SHA-256 of the seed and the key.
pub(crate) fn sample_rank(seed: u64, key: &str) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::new()
        .chain_update(seed.to_le_bytes())
        .chain_update(key.as_bytes())
        .finalize()
        .into()
}

// Seeded ordering within each sub-type, then one from each nonempty stratum per round.
fn sample<'a>(
    jobs: &'a [ResolvedJob],
    out: &Path,
    records: &BTreeMap<String, crate::manifest::ManifestEntry>,
    limit: usize,
    seed: u64,
) -> Vec<(&'a ResolvedJob, String)> {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for j in jobs {
        let key = output_key(out, &j.output);
        if output_record(records, out, &j.output).is_none() {
            continue;
        }
        let rank = sample_rank(seed, &key);
        groups
            .entry(j.profile.subtype)
            .or_default()
            .push((rank, j, key));
    }
    for group in groups.values_mut() {
        group.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.2.cmp(&a.2)));
    }
    let mut selected = vec![];
    while selected.len() < limit {
        let before = selected.len();
        for group in groups.values_mut() {
            if let Some((_, job, key)) = group.pop() {
                selected.push((job, key));
            }
            if selected.len() == limit {
                break;
            }
        }
        if selected.len() == before {
            break;
        }
    }
    selected
}

#[test]
#[ignore = "needs a converted corpus: SDC_MIPQ_INPUT, SDC_MIPQ_OUT and SDC_MIPQ_REPORT"]
fn mip_quality_on_a_corpus() {
    use std::{env, io::Write, path::PathBuf};
    let path = |name| PathBuf::from(env::var_os(name).unwrap_or_else(|| panic!("missing {name}")));
    let input = path("SDC_MIPQ_INPUT");
    let out = path("SDC_MIPQ_OUT");
    let report = path("SDC_MIPQ_REPORT");
    let plan = plan(&input, &out, &env::var("SDC_MIPQ_SET").unwrap_or_default());
    let records = Manifest::at(&plan.request.output_root).read().unwrap();
    assert!(
        !records.is_empty(),
        "no manifest records in {}",
        plan.request.output_root.display()
    );
    let limit = env::var("SDC_MIPQ_SAMPLE").map_or(300, |s| s.parse().unwrap());
    let seed = env::var("SDC_MIPQ_SEED").map_or(20261121, |s| s.parse().unwrap());
    let mut jobs = vec![];
    let mut skipped = vec![];
    let mut isa_skips = 0;
    for (job, key) in sample(&plan.jobs, &plan.request.output_root, &records, limit, seed) {
        let record = output_record(&records, &plan.request.output_root, &job.output).unwrap();
        let score = score_record(job, &key, &record.raw, prepare_job);
        isa_skips += usize::from(score.isa_skipped);
        if score.row.get("why").is_some() {
            skipped.push(score.row);
        } else {
            jobs.push(score.row);
        }
    }
    // The commit and the input set come first (CODING_STANDARDS: a long run keeps its per-item results).
    let result = json!({"commit":crate::manifest::engine_commit(),"input":input.display().to_string(),
        "isa":dispatched_isa(),"self_check":{"isa_skipped":isa_skips,
        "rebuild_mismatches":skipped.iter().filter(|s|s["why"]=="rebuild mismatch").count()},"jobs":jobs,"skipped":skipped});
    let mut file = std::io::BufWriter::new(fs::File::create_new(&report).unwrap());
    serde_json::to_writer_pretty(&mut file, &result).unwrap();
    file.flush().unwrap();
    eprintln!(
        "{} scored, {} skipped; {}",
        jobs.len(),
        skipped.len(),
        report.display()
    );
}

pub(crate) fn fixture(convert: bool) -> (tempfile::TempDir, Vec<ResolvedJob>) {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in");
    let expected = crate::profile_fixture::write_project(&input).unwrap();
    let plan = plan(&input, &dir.path().join("out"), "");
    let jobs = plan.jobs.clone();
    assert_eq!(jobs.len(), expected.len());
    if convert {
        let result = Engine::new()
            .unwrap()
            .run(plan, &reporter(), &CancelToken::default())
            .unwrap();
        assert_eq!(result.converted as usize, expected.len());
    }
    (dir, jobs)
}

fn prepared(job: &ResolvedJob) -> Prepared {
    prepare_job(job).unwrap()
}

pub(crate) fn named<'a>(jobs: &'a [ResolvedJob], name: &str) -> &'a ResolvedJob {
    jobs.iter().find(|j| j.output.ends_with(name)).unwrap()
}

fn pair(a: [f32; 4], b: [f32; 4], kind: RefKind) -> [f64; 4] {
    reference_level(
        &Rgba32F {
            width: 2,
            height: 1,
            px: vec![a, b],
        },
        (1, 1),
        kind,
    )[0]
}

#[test]
fn box_reference_equals_the_engine_chain_on_a_power_of_two_stored_map() {
    let p = crate::presets::PresetRegistry::builtin()
        .unwrap()
        .profile("cs-quality", Target::Cs, Subtype::Rmaos)
        .unwrap();
    let mut seed = 20261121u32;
    let mut img = Rgba32F::new(64, 64, [0.; 4]);
    for c in img.px.iter_mut().flatten() {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        *c = f32::from((seed >> 24) as u8) / 255.;
    }
    let work = crate::ops::preprocess(img, &p);
    let chain = crate::mips::build_chain(&work, &p);
    for level in &chain {
        let r = reference_level(
            &chain[0],
            (level.width, level.height),
            RefKind::Stored {
                rough: Some((0, false)),
                weighted: false,
            },
        );
        assert_eq!(r.len(), level.px.len());
        for (a, b) in level.px.iter().flatten().zip(r.iter().flatten()) {
            assert!(
                (f64::from(*a) - b).abs() < 1e-6,
                "{a} vs {b} at width {}",
                level.width
            );
        }
    }
}

#[test]
fn linear_light_box_reference_matches_the_stored_engine_chain() {
    let mut p = crate::presets::PresetRegistry::builtin()
        .unwrap()
        .profile("cs-quality", Target::Cs, Subtype::Diffuse)
        .unwrap();
    p.mips.filter = MipFilter::Box;
    p.alpha.policy = AlphaPolicy::Remove;
    let mut img = Rgba32F::new(8, 8, [0.; 4]);
    for (i, px) in img.px.iter_mut().enumerate() {
        *px = [
            i as f32 / 63.,
            (i % 3) as f32 / 255.,
            (i % 5) as f32 / 4.,
            1.,
        ];
    }
    let work = crate::ops::preprocess(img, &p);
    assert_eq!(work.domain, Domain::LinearLight);
    let chain = crate::mips::build_chain(&work, &p);
    assert_eq!(chain.len(), 4);
    for level in &chain {
        let r = stored_reference(
            &chain[0],
            (level.width, level.height),
            RefKind::LinearLight { weighted: false },
            work.domain,
            false,
            None,
        );
        let e = engine_stored(level, work.domain);
        assert_eq!(r.len(), e.len());
        for (r, e) in r.iter().flatten().zip(e.iter().flatten()) {
            assert!((r - e).abs() < 1e-6, "{r} vs {e} at width {}", level.width);
        }
    }
}

#[test]
fn a_failed_corpus_job_is_recorded_and_the_other_jobs_are_scored() {
    let (dir, jobs) = fixture(true);
    let out = dir.path().join("out");
    let partial = dir.path().join("partial");
    let manifest = Manifest::at(&partial);
    fs::create_dir_all(manifest.path().parent().unwrap()).unwrap();
    fs::copy(Manifest::at(&out).path(), manifest.path()).unwrap();
    let missing = named(&jobs, "plain.dds");
    for j in jobs.iter().filter(|j| j.output != missing.output) {
        let path = partial.join(j.output.strip_prefix(&out).unwrap());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(&j.output, path).unwrap();
    }
    let report = dir.path().join("quality.json");
    let run = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "mip_quality::mip_quality_on_a_corpus",
            "--ignored",
            "--nocapture",
        ])
        .env("SDC_MIPQ_INPUT", dir.path().join("in"))
        .env("SDC_MIPQ_OUT", &partial)
        .env("SDC_MIPQ_REPORT", &report)
        .env_remove("SDC_MIPQ_SET")
        .env_remove("SDC_MIPQ_SAMPLE")
        .env_remove("SDC_MIPQ_SEED")
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "a missing DDS aborted the corpus: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let result: Value = serde_json::from_slice(&fs::read(report).unwrap()).unwrap();
    // A long run keeps its per-item results and names the commit and input set (CODING_STANDARDS).
    assert_eq!(result["commit"], json!(crate::manifest::engine_commit()));
    assert_eq!(
        result["input"],
        json!(dir.path().join("in").display().to_string())
    );
    let scored = result["jobs"].as_array().unwrap();
    let skipped = result["skipped"].as_array().unwrap();
    assert_eq!((scored.len(), skipped.len()), (10, 2));
    let ids: std::collections::BTreeSet<_> = scored
        .iter()
        .chain(skipped)
        .map(|row| row["output"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        ids,
        jobs.iter().map(|j| output_key(&out, &j.output)).collect()
    );
    let bad = skipped
        .iter()
        .find(|j| j["output"] == output_key(&out, &missing.output))
        .unwrap();
    assert_eq!(bad["why"], "read failed");
    assert_eq!(bad["format"], json!(missing.profile.format));
    assert_eq!(bad["subtype"], json!(missing.profile.subtype));
    assert_eq!(bad["levels"], 7);
    assert!(bad["detail"].as_str().is_some_and(|s| !s.is_empty()));
    assert_eq!(result["self_check"]["rebuild_mismatches"], 0);
}

#[test]
fn cube_and_grass_skip_unreadable_sources_and_hdr_reports_prepare_failure() {
    let (dir, jobs) = fixture(true);
    for (name, reason) in [
        ("plain.dds", "cube"),
        ("glass.dds", "complex grass"),
        ("lamp_g.dds", "prepare failed"),
    ] {
        let mut job = named(&jobs, name).clone();
        job.input = dir.path().join("absent.png");
        match reason {
            "cube" => {
                job.cube = Some(crate::cube::CubeJob {
                    layout: CubeLayout::Faces,
                    sources: vec![],
                })
            }
            "complex grass" => job.profile.subtype = Subtype::ComplexGrass,
            _ => {}
        }
        let score = score_job(&job, &dir.path().join("out"));
        assert_eq!(score.row["why"], reason);
        if job.profile.format.is_hdr() {
            assert!(score.row["detail"].as_str().is_some_and(|s| !s.is_empty()));
            assert_eq!(
                score.row["output"],
                output_key(&dir.path().join("out"), &job.output)
            );
            assert!(score.row.get("per_level").is_none());
        }
        assert!(score.row["levels"].as_u64().unwrap() > 0);
        assert!(!score.isa_skipped);
    }
}

#[test]
fn layout_mismatches_are_distinct_from_rebuilt_bytes() {
    let (dir, jobs) = fixture(true);
    let mut job = named(&jobs, "plain.dds").clone();
    job.profile.format = Format::Rgba8;
    let row = score_job(&job, &dir.path().join("out")).row;
    assert_eq!(row["why"], "layout mismatch");
    assert!(row.get("mismatched_levels").is_none());
}

#[test]
fn model_space_keep_does_not_enable_kept_length_scoring() {
    let (_dir, jobs) = fixture(true);
    let mut job = named(&jobs, "keep_n.dds").clone();
    job.profile.subtype = Subtype::Msn;
    let prep = prepared(&job);
    assert_eq!(prep.domain, Domain::Msn);
    let dds = read_dds(&fs::read(&job.output).unwrap()).unwrap();
    let row = score_level(
        &job,
        &prep,
        0,
        &dds,
        None,
        &level_rules(&job, &prep).unwrap(),
    )
    .unwrap();
    assert_eq!(row["normal"]["length_target_mean"], 1.);
}

#[test]
fn linear_light_reference_averages_light_not_codes() {
    let k = RefKind::LinearLight { weighted: false };
    let mean = pair([1.; 4], [0.; 4], k);
    assert!((stored_from_reference(&[mean], k)[0][0] - 0.7354).abs() < 1e-4);
}

#[test]
fn weighted_reference_ignores_transparent_colour() {
    assert_eq!(
        pair(
            [1., 0., 0., 1.],
            [0., 0., 1., 0.],
            RefKind::LinearLight { weighted: true }
        ),
        [1., 0., 0., 0.5]
    );
}

#[test]
fn prepared_carries_the_weighting_facts() {
    let (_dir, jobs) = fixture(false);
    let leaf = prepared(named(&jobs, "leaf.dds"));
    assert!(leaf.alpha_present && leaf.weighted);
    for name in ["plain.dds", "keep_n.dds"] {
        assert!(!prepared(named(&jobs, name)).weighted);
    }
}

#[test]
fn kept_reference_follows_la2() {
    let mean = |a, b| pair(a, b, RefKind::KeptNormal);
    assert_eq!(mean([1., 0., 0., 1.], [-1., 0., 0., 1.]), [0., 0., 1., 1.]);
    assert_eq!(
        mean([0.5, 0., 0., 1.], [1., 0., 0., 1.]),
        [0.75, 0., 0., 1.]
    );
    assert_eq!(mean([1., 1., 0., 1.], [1., -1., 0., 1.]), [1., 0., 0., 1.]);
    let (dir, jobs) = fixture(true);
    let job = named(&jobs, "keep_n.dds");
    let prep = prepared(job);
    let score = score_job(job, &dir.path().join("out"));
    let last = score.row["per_level"].as_array().unwrap().last().unwrap();
    let r = reference_level(&prep.chain[0], (1, 1), RefKind::KeptNormal)[0];
    let expected = length([r[0], r[1], r[2]]);
    assert!((expected - 1.).abs() > 0.01);
    let n = &last["normal"];
    assert!(
        (n["length_error_mean"].as_f64().unwrap()
            - (n["length_mean"].as_f64().unwrap() - expected))
            .abs()
            < 1e-10
    );
}

#[test]
fn bc1_one_bit_alpha_scores_rgb_on_opaque_texels_and_alpha_as_coverage() {
    let (dir, jobs) = fixture(true);
    let job = named(&jobs, "onebit.dds");
    let prep = prepared(job);
    let channels = scored_channels(
        &job.profile,
        prep.alpha_present,
        ref_kind(&prep, &job.profile),
    );
    assert_eq!(channels.rgb, [0, 1, 2]);
    assert_eq!(channels.alpha, AlphaScore::Coverage);
    let q = ldr(&prep.inputs[0]);
    assert!(q.iter().any(|px| px[3] == 0));
    for (px, src) in q.iter().zip(&prep.chain[0].px) {
        if !passes(
            unorm8(src[3]),
            job.profile.alpha.threshold,
            job.profile.alpha.compare,
        ) {
            assert_eq!(*px, [0; 4]);
        }
    }
    let score = score_job(job, &dir.path().join("out"));
    let lv = &score.row["per_level"][0];
    let e = engine_stored(&prep.chain[0], prep.domain);
    let mut sum = 0.;
    let mut count = 0;
    for (q, e) in q.iter().zip(e) {
        if q[3] != 0 {
            for c in 0..3 {
                sum += (f64::from(q[c]) - e[c] * 255.).powi(2);
                count += 1;
            }
        }
    }
    assert!(
        (lv["mse"]["q_vs_e_rgb"].as_f64().unwrap() - sum / f64::from(count)).abs() < 1e-8,
        "RGB must score only texels Q keeps opaque"
    );
    assert!(lv["coverage"].is_object() && lv["mse"]["d_alpha"].is_null());
}

#[test]
fn bc5_normals_rebuild_z_and_skip_length() {
    let mut p = crate::presets::PresetRegistry::builtin()
        .unwrap()
        .profile("cs-quality", Target::Cs, Subtype::Normal)
        .unwrap();
    p.format = Format::Bc5;
    let mode = scored_channels(&p, false, RefKind::Vector { normalise: true }).normal;
    assert_eq!(mode, NormalScore::RebuiltZ);
    let px = codes(&[[160, 150, 0, 255]]);
    let x = 2. * px[0][0] - 1.;
    let y = 2. * px[0][1] - 1.;
    let v = vectors(&px, mode);
    let stats = angle_stats(&v, &[[x, y, (1. - x * x - y * y).sqrt()]]);
    assert!(
        stats.0 < 1e-5 && stats.1 < 1e-5,
        "decoded BC5 uses rebuilt Z: {stats:?}"
    );
    assert_eq!(rebuilt_z(1., 1.), 0.);
    assert!(normal_metrics(&px, &px, mode).get("length_mean").is_none());
}

#[test]
fn a_blend_output_uses_the_chains_level_0_coverage() {
    let (_dir, jobs) = fixture(false);
    let job = named(&jobs, "glass.dds");
    let prep = prepared(job);
    assert_eq!(prep.base_coverage, None);
    let a = &job.profile.alpha;
    let expected = coverage(
        prep.chain[0].px.iter().map(|q| unorm8(q[3])),
        a.threshold,
        a.compare,
    );
    assert!(expected > 0. && expected < 1.);
    assert_eq!(coverage_baseline(&prep, &job.profile), Some(expected));
}

#[test]
fn edge_band_finds_the_two_texel_ring() {
    let alpha: Vec<_> = (0..144)
        .map(|i| {
            if (2..10).contains(&(i % 12)) && (2..10).contains(&(i / 12)) {
                255
            } else {
                0
            }
        })
        .collect();
    let (edge, inside) = edge_band(&alpha, 12, 12, 127, AlphaCompare::Gt, 2);
    assert_eq!((edge.len(), inside.len()), (48, 16));
    assert!(inside
        .iter()
        .all(|i| (4..8).contains(&(i % 12)) && (4..8).contains(&(i / 12))));
}

#[test]
fn the_bleed_control_changes_only_the_colour_under_zero_alpha() {
    let (_dir, jobs) = fixture(false);
    let job = named(&jobs, "leaf.dds");
    let first = prepared(job);
    let second = without_dilation(|| prepared(job));
    let base = &first.chain[0];
    let mut changed = false;
    for (a, b) in base.px.iter().zip(&second.chain[0].px) {
        assert_eq!(a[3], b[3]);
        if a[3] > 0. {
            assert_eq!(a, b);
        } else {
            changed |= a != b;
        }
    }
    assert!(changed, "at least one alpha-0 texel differs");
    let decode = |prep: &Prepared| {
        decode_codes(
            job.profile.format.pixel_format(false),
            base.width,
            base.height,
            &encoded(prep, 0, &job.profile, Bc7Route::Std).unwrap(),
        )
        .unwrap()
    };
    let (a, b) = (decode(&first), decode(&second));
    let w = base.width as usize;
    assert!(
        w.is_multiple_of(4) && base.height.is_multiple_of(4),
        "leaf fixture needs complete BC blocks"
    );
    let mut solid_blocks = 0;
    let mut has_mixed_block = false;
    for y in (0..base.height as usize).step_by(4) {
        for x in (0..w).step_by(4) {
            let block = (0..4).flat_map(|dy| (0..4).map(move |dx| (y + dy) * w + x + dx));
            if block.clone().all(|i| base.px[i][3] > 0.) {
                solid_blocks += 1;
                for i in block {
                    assert_eq!(a[i], b[i]);
                }
            } else if block.clone().any(|i| base.px[i][3] > 0.) {
                has_mixed_block = true;
            }
        }
    }
    assert!(solid_blocks > 0);
    assert!(has_mixed_block, "the alpha edge must cross a BC block");
    let k = ref_kind(&first, &job.profile);
    let r = stored_from_reference(&reference_level(base, first.dims[0], k), k);
    let alpha: Vec<_> = base.px.iter().map(|q| unorm8(q[3])).collect();
    let masks = edge_band(
        &alpha,
        base.width,
        base.height,
        job.profile.alpha.threshold,
        job.profile.alpha.compare,
        2,
    );
    let control = edge_metrics(&codes(&a), &r, &masks);
    let disabled = edge_metrics(&codes(&b), &r, &masks);
    eprintln!("leaf level 0 with dilation {control}, without dilation {disabled}");
    assert!(disabled["band_mse"].as_f64().unwrap() > control["band_mse"].as_f64().unwrap());
}

/// R2-2 and Note NL: for an admitted job (`pbr_normal`, ordinary path) and a terrain-excluded one, the written DDS, the
/// preview's levels and this scorer's same-ISA rebuild agree with RDO off: each takes the job's one A1 decision.
#[test]
fn export_preview_and_rebuild_agree_on_the_a1_route() {
    let dir = tempfile::tempdir().unwrap();
    for rel in ["textures/a/x_n.png", "textures/terrain/t/y_n.png"] {
        let p = dir.path().join("in").join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        image::RgbImage::from_fn(64, 64, |x, y| {
            image::Rgb([
                (64 + x * 2) as u8,
                (200 - y * 2) as u8,
                (200 + (x + y) / 4) as u8,
            ])
        })
        .save(&p)
        .unwrap();
    }
    let out = dir.path().join("out");
    let plan = plan(
        &dir.path().join("in"),
        &out,
        "subtype=pbr_normal;format=bc7;encoder.rdo=off",
    );
    let jobs = plan.jobs.clone();
    assert_eq!(jobs.len(), 2);
    let summary = Engine::new()
        .unwrap()
        .run(plan, &reporter(), &CancelToken::default())
        .unwrap();
    assert_eq!(summary.converted, 2);
    let session = crate::session::Session::new().unwrap();
    let records = Manifest::at(&out).read().unwrap();
    for job in &jobs {
        let terrain = job.game_path.starts_with("textures/terrain/");
        let route = if terrain { "bc7e-r1-std" } else { "bc7e-r1-nm" };
        assert_eq!(crate::encode::route(job).name(), route, "{}", job.game_path);
        let record = output_record(&records, &out, &job.output).unwrap();
        assert_eq!(record.raw["encoders"]["bc7e_fixes"], route);
        let dds = read_dds(&fs::read(&job.output).unwrap()).unwrap();
        let written: Vec<_> = dds
            .levels
            .iter()
            .map(|(_, _, r)| &dds.data[r.clone()])
            .collect();
        let preview = session
            .preview_without_rdo(job, u32::MAX, &CancelToken::default())
            .unwrap();
        assert!(
            preview
                .levels
                .iter()
                .map(Vec::as_slice)
                .eq(written.iter().copied()),
            "{}: preview levels",
            job.game_path
        );
        // The rebuild ran and matched: not skipped for the ISA, no reason, and a row for each of the 64² chain's levels.
        let score = score_job(job, &out);
        let row = &score.row;
        assert!(!score.isa_skipped, "{}: {row}", job.game_path);
        assert!(row.get("why").is_none(), "{row}");
        assert!(row.get("mismatched_levels").is_none(), "{row}");
        assert_eq!(row["per_level"].as_array().map(Vec::len), Some(7), "{row}");
    }
}

/// Note PC4: the rebuild takes the job's signed route, so it matches the written DDS, and it asks the prepared levels
/// as the export does: one texel of any level is no longer opaque, and both say so. Catches a check of mip 0 alone.
#[test]
fn the_rebuild_takes_the_signed_route_and_checks_its_levels() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in/textures/a/x.png");
    fs::create_dir_all(input.parent().unwrap()).unwrap();
    // Squares of 2 x 2 texels, so mip 1 still holds the opposed channels.
    image::RgbImage::from_fn(64, 64, |x, y| {
        let (x, y) = (x / 2, y / 2);
        let k = (7 * x + 5 * y) % 16;
        image::Rgb(if (x + 2 * y) % 10 < 5 {
            [20 + 8 * k, 170 - 8 * k, 60].map(|c| c as u8)
        } else {
            [110 + 8 * k, 250 - 8 * k, 150 + 2 * k].map(|c| c as u8)
        })
    })
    .save(&input)
    .unwrap();
    let out = dir.path().join("out");
    let sets = "subtype=generic_data;encoder.effort=max";
    let plan = plan(&dir.path().join("in"), &out, sets);
    let job = plan.jobs[0].clone();
    assert_eq!(crate::encode::route(&job), Bc7Route::PdmSigned);
    Engine::new()
        .unwrap()
        .run(plan, &reporter(), &CancelToken::default())
        .unwrap();
    let score = score_job(&job, &out);
    assert!(
        !score.isa_skipped && score.row.get("why").is_none(),
        "{}",
        score.row
    );
    let dds = read_dds(&fs::read(&job.output).unwrap()).unwrap();
    assert!(
        encoded(&prepared(&job), 1, &job.profile, Bc7Route::Std).unwrap()
            != dds.data[dds.levels[1].2.clone()],
        "the fixture tells the routes apart on a level the rebuild compares"
    );

    let key = output_key(&out, &job.output);
    let records = Manifest::at(&out).read().unwrap();
    let record = output_record(&records, &out, &job.output).unwrap();
    let changed = "source changed since planning; save it again and re-run";
    for level in [0, 2] {
        let mut prep = prepared(&job);
        let EncoderInput::Ldr(px) = &mut prep.inputs[level] else {
            panic!("expected LDR")
        };
        px[9][3] = 254;
        let (cancel, rep) = (CancelToken::default(), reporter());
        let route = crate::encode::route(&job);
        let export = crate::pipeline::encode_levels(
            &prep,
            &job.profile,
            route,
            job.data_alpha,
            true,
            &cancel,
            &rep,
            &key,
            None,
            None,
        );
        assert!(
            matches!(&export, Err(FileError::Failed(_, e)) if e == changed),
            "level {level}: the export's encode"
        );
        let row = score_record(&job, &key, &record.raw, |_| Ok(prep)).row;
        assert!(row.to_string().contains(changed), "level {level}: {row}");
    }
}

/// Note PC6: a data job with varying alpha takes the signed route, and the rebuild encodes that alpha on the levels it
/// checks (mip 1 and the last) as the export did: its payload is the written one at both, and mip 1 tells the signed
/// payload from the stock one. The scorer takes the same job with both facts set alike.
/// Catches `check_opaque` holding a data job to the opaque claim, and a rebuild on another route.
#[test]
fn the_rebuild_of_a_data_job_with_varying_alpha_takes_the_signed_route() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in/textures/a/x.png");
    fs::create_dir_all(input.parent().unwrap()).unwrap();
    // Squares of 2 x 2 texels, so mip 1 still holds the opposed channels and its own alpha.
    image::RgbaImage::from_fn(64, 64, |x, y| {
        let (x, y) = (x / 2, y / 2);
        let k = (7 * x + 5 * y) % 16;
        let a = (40 + (3 * x + 2 * y) % 180) as u8;
        let [r, g, b] = if (x + 2 * y) % 10 < 5 {
            [20 + 8 * k, 170 - 8 * k, 60].map(|c| c as u8)
        } else {
            [110 + 8 * k, 250 - 8 * k, 150 + 2 * k].map(|c| c as u8)
        };
        image::Rgba([r, g, b, a])
    })
    .save(&input)
    .unwrap();
    let out = dir.path().join("out");
    let plan = plan(
        &dir.path().join("in"),
        &out,
        "subtype=generic_data;encoder.effort=max",
    );
    let job = plan.jobs[0].clone();
    assert!(job.data_alpha && !job.opaque_alpha, "data, no opaque claim");
    assert_eq!(crate::encode::route(&job), Bc7Route::PdmSigned);
    Engine::new()
        .unwrap()
        .run(plan, &reporter(), &CancelToken::default())
        .unwrap();
    let score = score_job(&job, &out);
    assert!(
        !score.isa_skipped && score.row.get("why").is_none(),
        "{}",
        score.row
    );
    let both = ResolvedJob {
        opaque_alpha: true,
        ..job.clone()
    };
    let score = score_job(&both, &out);
    assert!(
        !score.isa_skipped && score.row.get("why").is_none(),
        "both facts: {}",
        score.row
    );
    let dds = read_dds(&fs::read(&job.output).unwrap()).unwrap();
    let prep = prepared(&job);
    let last = prep.inputs.len() - 1;
    for level in [1, last] {
        let written = &dds.data[dds.levels[level].2.clone()];
        let signed = encoded(&prep, level, &job.profile, Bc7Route::PdmSigned).unwrap();
        assert!(signed == written, "level {level}: the export's payload");
        // The last level is one block of one partition: the routes agree there.
        let stock = encoded(&prep, level, &job.profile, Bc7Route::Std).unwrap();
        assert!(
            (level == last) || stock != written,
            "level {level}: the fixture tells the routes apart"
        );
    }
}
/// The rebuild runs RDO and the BC1 Strong pre-filter as the export does, so a texture they changed is scored, and a
/// changed byte is still found.
#[test]
fn a_texture_that_rdo_changed_is_scored() {
    for set in [
        "format=bc1;encoder.rdo=strong",
        "format=bc7;encoder.rdo=balanced",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in/textures/a/x.png");
        fs::create_dir_all(input.parent().unwrap()).unwrap();
        image::RgbImage::from_fn(64, 64, |x, y| {
            let block = ((x / 4) ^ (y / 4)) % 11;
            let tile = (x % 4) * 4 + y % 4;
            let drift = (x / 16 + y / 16) % 5;
            image::Rgb([
                (32 + tile * 8 + block * 3 + drift) as u8,
                (56 + tile * 5 + block * 4 + drift) as u8,
                (88 + tile * 3 + block * 6 + drift) as u8,
            ])
        })
        .save(&input)
        .unwrap();
        let out = dir.path().join("out");
        let sets = format!("subtype=diffuse;encoder.perceptual=false;{set}");
        let plan = plan(&dir.path().join("in"), &out, &sets);
        let mut job = plan.jobs[0].clone();
        Engine::new()
            .unwrap()
            .run(plan, &reporter(), &CancelToken::default())
            .unwrap();
        let mut bytes = fs::read(&job.output).unwrap();
        let dds = read_dds(&bytes).unwrap();
        let plain = encoded(&prepared(&job), 1, &job.profile, crate::encode::route(&job)).unwrap();
        assert!(
            plain != dds.data[dds.levels[1].2.clone()],
            "{set}: RDO changes a level the rebuild compares"
        );
        let row = score_job(&job, &out).row;
        assert!(row.get("why").is_none(), "{set}: {row}");
        assert_eq!(row["per_level"].as_array().map(Vec::len), Some(7), "{row}");

        let at = bytes.len() - dds.data.len() + dds.levels[1].2.start;
        bytes[at] ^= 1;
        job.output = dir.path().join("changed.dds");
        fs::write(&job.output, bytes).unwrap();
        let record = json!({"isa": dispatched_isa(), "validation": {"levels": dds.mip_count}});
        let row = score_record(&job, "changed.dds", &record, prepare_job).row;
        assert_eq!(row["why"], "rebuild mismatch", "{set}");
        assert_eq!(row["mismatched_levels"], json!([1]), "{set}");
    }
}

#[test]
fn the_self_check_catches_a_wrong_middle_level() {
    let (dir, jobs) = fixture(true);
    let job = named(&jobs, "plain.dds");
    let bytes = fs::read(&job.output).unwrap();
    let dds = read_dds(&bytes).unwrap();
    let mut prep = prepared(job);
    let EncoderInput::Ldr(q) = &mut prep.inputs[1] else {
        panic!("expected LDR")
    };
    for code in q.iter_mut().flatten() {
        *code = !*code;
    }
    let last = prep.inputs.len() - 1;
    assert_ne!(
        encoded(&prep, 1, &job.profile, Bc7Route::Std).unwrap(),
        dds.data[dds.levels[1].2.clone()]
    );
    assert_eq!(
        encoded(&prep, last, &job.profile, Bc7Route::Std).unwrap(),
        dds.data[dds.levels[last].2.clone()]
    );
    let out = dir.path().join("out");
    let key = output_key(&out, &job.output);
    let records = Manifest::at(&out).read().unwrap();
    let record = output_record(&records, &out, &job.output).unwrap();
    let score = score_record(job, &key, &record.raw, |_| Ok(prep));
    assert_eq!(score.row["why"], "rebuild mismatch");
    assert_eq!(score.row["mismatched_levels"], json!([1]));
}

#[test]
fn every_fixture_job_scores_or_says_why() {
    let (dir, jobs) = fixture(true);
    let out = dir.path().join("out");
    for job in jobs {
        let row = score_job(&job, &out).row;
        assert_eq!(row["subtype"], json!(job.profile.subtype));
        assert_eq!(row["format"], json!(job.profile.format));
        assert_eq!(row["output"], output_key(&out, &job.output));
        let levels = row["levels"].as_u64().unwrap() as usize;
        assert!(levels > 0);
        if job.profile.format.is_hdr() {
            assert_eq!(row["why"], "hdr");
        } else {
            let per_level = row["per_level"]
                .as_array()
                .unwrap_or_else(|| panic!("{row}"));
            assert_eq!(per_level.len(), levels);
            let prep = prepared(&job);
            for (i, lv) in per_level.iter().enumerate() {
                assert_eq!(lv["level"], i);
                let q = ldr(&prep.inputs[i]);
                let scored = if job.profile.bc1_one_bit_alpha() && prep.alpha_present {
                    q.iter().filter(|p| p[3] != 0).count()
                } else {
                    q.len()
                };
                assert_eq!(lv["level_texels"], q.len());
                assert_eq!(lv["texels"], scored);
                assert_eq!(lv["mse"]["d_rgb"].is_number(), scored != 0);
            }
        }
    }
}

#[test]
fn psnr_from_mse_and_exact() {
    assert_eq!(psnr(1.), "48.13 dB");
    assert_eq!(psnr(0.), "exact");
}

#[test]
fn coverage_counts_the_threshold_by_its_compare() {
    let a = [127, 128, 200, 0];
    assert_eq!(coverage(a.into_iter(), 127, AlphaCompare::Gt), 0.5);
    assert_eq!(coverage(a.into_iter(), 127, AlphaCompare::Ge), 0.75);
}

#[test]
fn odd_footprints_take_their_area_directly_from_mip_zero() {
    let mut base = Rgba32F::new(5, 1, [0.; 4]);
    base.px[2] = [1.; 4];
    let plain = RefKind::Stored {
        rough: None,
        weighted: false,
    };
    let r = reference_level(&base, (2, 1), plain);
    assert_eq!(r, [[0.2; 4]; 2]);
    let r = reference_level(&base, (1, 1), RefKind::SignedRg);
    assert_eq!(
        stored_from_reference(&r, RefKind::SignedRg),
        [[0.6, 0.6, 0., 0.2]]
    );
}

#[test]
fn attribution_measures_direct_steps_even_when_errors_cancel() {
    let (_dir, jobs) = fixture(true);
    let job = named(&jobs, "glass.dds");
    let prep = prepared(job);
    let dds = read_dds(&fs::read(&job.output).unwrap()).unwrap();
    let i = 1;
    let (w, h, range) = &dds.levels[i];
    let d = decode_codes(dds.format, *w, *h, &dds.data[range.clone()]).unwrap();
    let q = ldr(&prep.inputs[i]);
    let r = reference_level(&prep.chain[0], (*w, *h), ref_kind(&prep, &job.profile));
    let mut sums = [0.; 5];
    for (((r, e), q), d) in r.iter().zip(&prep.chain[i].px).zip(q).zip(&d) {
        let r = r[3] * 255.;
        let e = f64::from(e[3]) * 255.;
        let (q, d) = (f64::from(q[3]), f64::from(d[3]));
        for (sum, error) in sums.iter_mut().zip([e - r, q - r, d - r, q - e, d - q]) {
            *sum += error * error;
        }
    }
    let expected = sums.map(|s| s / d.len() as f64);
    let row = score_level(
        job,
        &prep,
        i,
        &dds,
        coverage_baseline(&prep, &job.profile),
        &level_rules(job, &prep).unwrap(),
    )
    .unwrap();
    let close = |v: &Value, x: f64| assert!((v.as_f64().unwrap() - x).abs() < 1e-9, "{v} vs {x}");
    for (name, value) in [
        "e_alpha",
        "q_alpha",
        "d_alpha",
        "q_vs_e_alpha",
        "d_vs_q_alpha",
    ]
    .into_iter()
    .zip(expected)
    {
        close(&row["mse"][name], value);
    }
    close(
        &row["delta_mse"]["d_minus_q_alpha"],
        expected[2] - expected[1],
    );
    let a = &job.profile.alpha;
    let baseline = coverage(
        prep.chain[0].px.iter().map(|p| unorm8(p[3])),
        a.threshold,
        a.compare,
    );
    let decoded = coverage(d.iter().map(|p| p[3]), a.threshold, a.compare);
    close(&row["coverage"]["drift_pp"], 100. * (decoded - baseline));
    assert_eq!(row["coverage"]["step"], "no coverage step");
}

#[test]
fn sampling_is_seeded_stratified_and_requires_a_record() {
    let (dir, jobs) = fixture(true);
    let out = dir.path().join("out");
    let mut records = Manifest::at(&out).read().unwrap();
    let missing = output_key(&out, &named(&jobs, "wide.dds").output);
    let count = records.len();
    records.retain(|_, record| record.output != missing);
    assert_eq!(records.len(), count - 1);
    let order = |jobs: &[ResolvedJob], limit, seed| {
        sample(jobs, &out, &records, limit, seed)
            .into_iter()
            .map(|(j, key)| (j.profile.subtype, key))
            .collect::<Vec<_>>()
    };
    let full = order(&jobs, 300, 20261121);
    assert_eq!(full.len(), records.len());
    assert!(full.iter().all(|(_, key)| key != &missing));
    let types = |s: &[(Subtype, String)]| {
        s.iter()
            .map(|(st, _)| *st)
            .collect::<std::collections::BTreeSet<_>>()
    };
    let k = types(&full).len();
    assert_eq!(types(&order(&jobs, k, 20261121)), types(&full));
    let mut reversed = jobs.clone();
    reversed.reverse();
    assert_eq!(order(&reversed, 300, 20261121), full);
    assert!((1..8).any(|seed| order(&jobs, 300, seed) != full));
}

#[test]
fn self_check_skips_only_isa_dependent_encoders_on_a_different_isa() {
    let (dir, jobs) = fixture(true);
    for (name, skip) in [
        ("plain.dds", true),
        ("onebit.dds", false),
        ("lamp_g.dds", true),
    ] {
        let mut job = named(&jobs, name).clone();
        let mut bytes = fs::read(&job.output).unwrap();
        let dds = read_dds(&bytes).unwrap();
        let at = bytes.len() - dds.data.len() + dds.levels[1].2.start;
        bytes[at] ^= 1;
        job.output = dir.path().join(name);
        fs::write(&job.output, bytes).unwrap();
        let check = |isa| {
            score_record(
                &job,
                name,
                &json!({"isa":isa,"validation":{"levels":dds.mip_count}}),
                prepare_job,
            )
        };
        let score = check("other ISA");
        assert_eq!(score.isa_skipped, skip);
        assert_eq!(score.row["why"] == "rebuild mismatch", !skip);
        if job.profile.format.is_hdr() {
            assert_eq!(score.row["why"], "hdr");
            assert!(score.row.get("per_level").is_none());
        } else if skip {
            assert!(score.row["per_level"].is_array());
        }
        let same = check(dispatched_isa());
        assert_eq!(same.row["why"], "rebuild mismatch");
        assert_eq!(same.row["mismatched_levels"], json!([1]));
        assert!(!same.isa_skipped);
    }
}

// A header whose UNORM/sRGB bit differs from the planned profile's, over unchanged payload bytes, is not the file the
// converter wrote: the renderer would decode it in the wrong transfer curve (a code of 0.5 is 0.214 or 0.5 in light).
#[test]
fn a_flipped_srgb_header_bit_is_a_skip_reason() {
    let (dir, jobs) = fixture(true);
    let mut job = named(&jobs, "plain.dds").clone();
    assert_eq!(job.profile.format, Format::Bc7);
    let mut bytes = fs::read(&job.output).unwrap();
    let dds = read_dds(&bytes).unwrap();
    let record = json!({"isa": dispatched_isa(), "validation": {"levels": dds.mip_count}});
    let intact = score_record(&job, "plain.dds", &record, prepare_job);
    assert!(intact.row.get("why").is_none(), "{}", intact.row);
    // The DX10 header's DXGI format follows the 4-byte magic and the 124-byte header; BC7_UNORM is 98, _SRGB 99.
    let at = 128;
    let dxgi = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    assert!(dxgi == 98 || dxgi == 99, "{dxgi}");
    bytes[at..at + 4].copy_from_slice(&(dxgi ^ 1).to_le_bytes());
    job.output = dir.path().join("flipped.dds");
    fs::write(&job.output, bytes).unwrap();
    let flipped = score_record(&job, "plain.dds", &record, prepare_job);
    assert_eq!(flipped.row["why"], "srgb flag mismatch", "{}", flipped.row);
    assert!(flipped.row.get("per_level").is_none());
}

#[test]
fn rgba16f_checks_the_smallest_level_on_both_isas_before_skipping_metrics() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in");
    let out = dir.path().join("out");
    crate::profile_fixture::write_project(&input).unwrap();
    let plan = plan(&input, &out, "file:**/lamp_g.hdr.format=rgba16f");
    let mut job = named(&plan.jobs, "lamp_g.dds").clone();
    assert_eq!(job.profile.format, Format::Rgba16f);
    Engine::new()
        .unwrap()
        .run(plan, &reporter(), &CancelToken::default())
        .unwrap();
    let key = output_key(&out, &job.output);
    let records = Manifest::at(&out).read().unwrap();
    let mut record = output_record(&records, &out, &job.output)
        .unwrap()
        .raw
        .clone();
    let intact = score_record(&job, &key, &record, prepare_job);
    assert_eq!(intact.row["why"], "hdr");
    assert!(!intact.isa_skipped);
    assert!(intact.row.get("per_level").is_none());

    let mut bytes = fs::read(&job.output).unwrap();
    let dds = read_dds(&bytes).unwrap();
    let last = dds.levels.len() - 1;
    assert!(last > 1);
    let at = bytes.len() - dds.data.len() + dds.levels[last].2.start;
    bytes[at] ^= 1;
    job.output = dir.path().join("changed.dds");
    fs::write(&job.output, bytes).unwrap();
    for isa in [dispatched_isa(), "other ISA"] {
        record["isa"] = json!(isa);
        let score = score_record(&job, &key, &record, prepare_job);
        assert_eq!(score.row["why"], "rebuild mismatch");
        assert_eq!(score.row["mismatched_levels"], json!([last]));
        assert!(!score.isa_skipped);
        assert!(score.row.get("per_level").is_none());
    }
}

/// Note NU2: the rebuild encodes with the job's alpha-0 route, so a parallax-on `_m` without source alpha is scored,
/// not skipped as "rebuild mismatch".
#[test]
fn a_parallax_on_m_without_source_alpha_is_scored_not_a_rebuild_mismatch() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in");
    let out = dir.path().join("out");
    let png = input.join("textures/a/iron_m.png");
    fs::create_dir_all(png.parent().unwrap()).unwrap();
    // Tests' `xc_fixture` clusters (tests/encode.rs): R and B per-block clusters on the p-bit a flat G does not want, G
    // 255 on the top half and 0 on the bottom, so bc7e's mode 6 can decode alpha 1 where the exact-0 fix rewrites it.
    let mut px = vec![[0u8; 3]; 64 * 64];
    for (half, (seed, g)) in [(0x5C0C_2026u32, 255u8), (0x5C0C_2027, 0)]
        .into_iter()
        .enumerate()
    {
        let mut s = seed;
        let mut next = move || {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (s >> 24) as i32
        };
        let centre = |d: i32| {
            if g == 0 {
                255 - 2 * (d % 16)
            } else {
                2 * (d % 16)
            }
        };
        for k in 0..256 {
            let (bx, by) = (k % 16 * 4, k / 16 * 4);
            let c: [[i32; 2]; 2] = std::array::from_fn(|_| [centre(next()), centre(next())]);
            for t in 0..16 {
                let (x, y) = (t % 4, t / 4);
                let v: [i32; 2] = match k % 4 {
                    1 if x < 2 => c[0],
                    0 | 1 => c[x / 2].map(|m| m + next() % 5 - 2),
                    2 => c[0].map(|m| m + i32::from(next() % 3 == 0)),
                    _ => c[0],
                };
                let (px_x, px_y) = (bx + x, by + y);
                if (px_y < 32) == (half == 0) {
                    px[px_y * 64 + px_x] = [v[0].clamp(0, 255) as u8, g, v[1].clamp(0, 255) as u8];
                }
            }
        }
    }
    image::RgbImage::from_fn(64, 64, |x, y| image::Rgb(px[(y * 64 + x) as usize]))
        .save(&png)
        .unwrap();
    let plan = plan(
        &input,
        &out,
        "file:**/iron_m.png.subtype=complex_material;file:**/iron_m.png.alpha.parallax=true;file:**/iron_m.png.alpha.exact_opaque=false",
    );
    let job = named(&plan.jobs, "iron_m.dds").clone();
    assert_eq!(job.profile.alpha.parallax, Some(true));
    Engine::new()
        .unwrap()
        .run(plan, &reporter(), &CancelToken::default())
        .unwrap();
    let key = output_key(&out, &job.output);
    let records = Manifest::at(&out).read().unwrap();
    let record = output_record(&records, &out, &job.output)
        .unwrap()
        .raw
        .clone();
    let score = score_record(&job, &key, &record, prepare_job);
    assert!(score.row.get("why").is_none(), "{}", score.row);
    assert!(score.row["per_level"].is_array(), "{}", score.row);
}
fn without_dilation<T>(run: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::ops::SKIP_DILATE.set(self.0);
        }
    }
    let _restore = Restore(crate::ops::SKIP_DILATE.replace(true));
    run()
}

#[test]
fn the_dilation_control_restores_the_previous_value_on_unwind() {
    assert!(!crate::ops::SKIP_DILATE.get());
    let panic = std::panic::catch_unwind(|| {
        without_dilation(|| {
            without_dilation(|| assert!(crate::ops::SKIP_DILATE.get()));
            assert!(crate::ops::SKIP_DILATE.get());
            panic!("test unwind")
        })
    });
    assert_eq!(
        panic.unwrap_err().downcast_ref::<&str>(),
        Some(&"test unwind")
    );
    assert!(!crate::ops::SKIP_DILATE.get());
}

#[test]
fn scoring_failures_preserve_the_job_and_explain_the_skip() {
    let (dir, jobs) = fixture(true);
    let out = dir.path().join("out");
    let mut job = named(&jobs, "plain.dds").clone();
    let key = output_key(&out, &job.output);
    let records = Manifest::at(&out).read().unwrap();
    let record = &output_record(&records, &out, &job.output).unwrap().raw;
    let check = |score: JobScore, reason: &str| {
        assert_eq!(score.row["why"], reason);
        assert_eq!(score.row["output"], key);
        assert_eq!(score.row["levels"], 7);
        assert!(score.row["detail"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(score.row.get("per_level").is_none());
    };
    check(
        score_record(&job, &key, &json!({}), prepare_job),
        "missing isa",
    );
    let panicked = score_record(&job, &key, record, |_| panic!("fixture engine panic"));
    assert_eq!(panicked.row["detail"], "fixture engine panic");
    check(panicked, "scoring panic");
    job.input = dir.path().join("absent.png");
    check(
        score_record(&job, &key, record, prepare_job),
        "prepare failed",
    );
    job.output = dir.path().join("invalid.dds");
    fs::write(&job.output, b"not a DDS").unwrap();
    check(score_record(&job, &key, record, prepare_job), "invalid dds");
}

#[test]
fn normal_statistics_use_degrees_and_nearest_rank_percentiles() {
    let lengths: Vec<_> = (1..=100).map(|n| [f64::from(n), 0., 0.]).collect();
    assert_eq!(normal_lengths(&lengths), (50.5, 1., 99.));
    let reference = vec![[0., 0., 1.]; 100];
    let mut decoded = reference.clone();
    decoded[98] = [0., 1., 0.];
    decoded[99] = [0., 0., -1.];
    assert_eq!(angle_stats(&decoded, &reference), (2.7, 90.));
}

/// Where a roughness case's variance add comes from (spec §6.2): none, its own RGB (`_cnr`), or a `_n` beside it.
#[derive(Clone, Copy, Debug)]
enum RoughVariance {
    Off,
    Own,
    Normal(&'static str),
}

/// One output of [`rough_project`] measured on its roughness channel (Note PR7).
#[derive(Clone, Copy, Debug)]
struct RoughCase {
    name: &'static str,
    channel: usize,
    variance: RoughVariance,
}

/// Mixed rough/smooth footprints at every level: blocks of alternating 0 and 255 between varying ramps.
fn t4_rough(x: u32, y: u32) -> u8 {
    if (x / 8 + y / 8).is_multiple_of(3) {
        if (x + y).is_multiple_of(2) {
            0
        } else {
            255
        }
    } else {
        (40 + (x * 5 + y * 3) % 180) as u8
    }
}

/// A bump left of x = 32 and flat +Z right of it, scaled to length `len`: flat, bumpy and (in the small mips) mixed
/// footprints.
fn t4_normal(x: u32, y: u32, len: f64) -> [u8; 3] {
    let (nx, ny) = if x >= 32 {
        (0., 0.)
    } else {
        (
            0.6 * (f64::from(x) * 1.3 + f64::from(y) * 0.7).sin(),
            0.6 * (f64::from(x) * 0.9 - f64::from(y) * 1.1).cos(),
        )
    };
    let nz = (1. - nx * nx - ny * ny).sqrt();
    [nx, ny, nz].map(|c| (127.5 + 127.5 * c * len).round() as u8)
}

fn put_png(dir: &Path, rel: &str, img: image::DynamicImage) {
    let p = dir.join("in").join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    img.save(p).unwrap();
}

fn rgb64(f: impl Fn(u32, u32) -> [u8; 3]) -> image::DynamicImage {
    image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(64, 64, |x, y| image::Rgb(f(x, y))))
}

fn rgba64(f: impl Fn(u32, u32) -> [u8; 4]) -> image::DynamicImage {
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_fn(64, 64, |x, y| {
        image::Rgba(f(x, y))
    }))
}

/// A complex `_m` with [`t4_rough`]'s roughness as gloss in G and a ramp in B; `alpha` adds a varying A.
fn gloss_m(alpha: bool) -> image::DynamicImage {
    let rgb = |x, y| [64, 255 - t4_rough(x, y), (x * 3) as u8];
    if alpha {
        rgba64(|x, y| {
            let [r, g, b] = rgb(x, y);
            [r, g, b, (50 + (x * 3 + y * 2) % 200) as u8]
        })
    } else {
        rgb64(rgb)
    }
}

/// The roughness-rule fixture under `in/textures/t4/`: packed roughness with and without a `_n` bake, `_rfaos`, the
/// coat under renormalise and Keep with and without its self-bake, two bakes (`open_*`) whose clamp of 1 limits
/// nothing, and complex `_m` gloss with the opt-in bake, beside a `_n` without it, and under blend. Returns the
/// `[files]` overrides and the cases.
fn rough_project(dir: &Path) -> (Vec<String>, Vec<RoughCase>) {
    use RoughVariance::*;
    let t4 = |n: &str| format!("textures/t4/{n}.png");
    let rough = |x, y| [t4_rough(x, y), 128, 200];
    put_png(
        dir,
        &t4("mix_rmaos"),
        rgb64(|x, y| [if (x + y).is_multiple_of(2) { 0 } else { 255 }, 128, 200]),
    );
    for set in ["var", "off", "open"] {
        put_png(dir, &t4(&format!("{set}_rmaos")), rgb64(rough));
        put_png(
            dir,
            &t4(&format!("{set}_n")),
            rgb64(|x, y| t4_normal(x, y, 1.)),
        );
    }
    put_png(
        dir,
        &t4("skin_rfaos"),
        rgb64(|x, y| [t4_rough(x, y), 60, 200]),
    );
    for name in ["coat_r", "coat_r0", "coat_k", "coat_k0", "open_coat"] {
        let len = if name.starts_with("coat_k") { 0.7 } else { 1. };
        put_png(
            dir,
            &t4(name),
            rgba64(|x, y| {
                let [r, g, b] = t4_normal(x, y, len);
                [r, g, b, t4_rough(x, y)]
            }),
        );
    }
    for set in ["gm", "gp"] {
        let diffuse = rgb64(|x, y| [(x * 4) as u8, (y * 4) as u8, 90]);
        put_png(dir, &t4(set), diffuse);
        let normal = rgb64(|x, y| t4_normal(x, y, 1.));
        put_png(dir, &t4(&format!("{set}_n")), normal);
        put_png(dir, &t4(&format!("{set}_m")), gloss_m(false));
    }
    put_png(dir, &t4("gb_m"), gloss_m(true));
    let sets = [
        "mix_rmaos.png.subtype=rmaos",
        "var_rmaos.png.subtype=rmaos",
        "off_rmaos.png.subtype=rmaos",
        "off_rmaos.png.mips.variance_bake=false",
        "skin_rfaos.png.subtype=skin_rfaos",
        "coat_r.png.subtype=coat_normal",
        "coat_r0.png.subtype=coat_normal",
        "coat_r0.png.mips.variance_bake=false",
        "coat_k.png.subtype=coat_normal",
        "coat_k.png.mips.normal_base=keep",
        "coat_k0.png.subtype=coat_normal",
        "coat_k0.png.mips.normal_base=keep",
        "coat_k0.png.mips.variance_bake=false",
        "open_rmaos.png.subtype=rmaos",
        "open_rmaos.png.mips.bake_clamp=1.0",
        "open_coat.png.subtype=coat_normal",
        "open_coat.png.mips.bake_clamp=1.0",
        "gm_m.png.subtype=complex_material",
        "gm_m.png.mips.variance_bake=true",
        "gp_m.png.subtype=complex_material",
        "gb_m.png.subtype=complex_material",
        "gb_m.png.alpha.policy=blend",
    ]
    .iter()
    .map(|s| format!("file:**/t4/{s}"))
    .collect();
    let case = |name, channel, variance| RoughCase {
        name,
        channel,
        variance,
    };
    let cases = vec![
        case("mix_rmaos", 0, Off),
        case("var_rmaos", 0, Normal("var_n")),
        case("off_rmaos", 0, Off),
        case("skin_rfaos", 0, Off),
        case("coat_r", 3, Own),
        case("coat_r0", 3, Off),
        case("coat_k", 3, Own),
        case("coat_k0", 3, Off),
        case("open_rmaos", 0, Normal("open_n")),
        case("open_coat", 3, Own),
        case("gm_m", 1, Normal("gm_n")),
        case("gp_m", 1, Off),
        case("gb_m", 1, Off),
    ];
    (sets, cases)
}

/// `min(numerator/κ, t²)` (spec §6.2, Note PS1) for a footprint mean of unit directions of length `l`, in f64, with the
/// 8-bit noise floor at 0.999: the reference's own copy of the bake's variance.
fn reference_add(numerator: f64, l: f64, t: f64) -> f64 {
    if l >= 0.999 {
        0.
    } else if l <= 0. {
        t * t
    } else {
        let kappa = (3. * l - l * l * l) / (1. - l * l);
        (numerator / kappa).min(t * t)
    }
}

/// Unit directions of a normal image's RGB (Note LA3: the bake reads directions, not authored lengths).
fn unit_directions(px: impl Iterator<Item = [f64; 3]>) -> Vec<[f64; 3]> {
    px.map(|v| {
        let l = length(v);
        if l > 1e-12 {
            v.map(|c| c / l)
        } else {
            [0., 0., 1.]
        }
    })
    .collect()
}

/// RMSE and max absolute error in codes of `got` against `want`.
fn code_errors(got: &[f64], want: &[f64]) -> (f64, f64) {
    let (mut sum, mut max) = (0., 0f64);
    for (g, w) in got.iter().zip(want) {
        let e = (g - w) * 255.;
        sum += e * e;
        max = max.max(e.abs());
    }
    ((sum / got.len().max(1) as f64).sqrt(), max)
}

/// Per-level rows of one case: its roughness channel at the float (`e`), quantised (`q`) and decoded (`d`) stages
/// against the f64 direct-area reference (α the mean of r², r = 1 - g for gloss), with the independently computed
/// variance add where the case bakes; and the largest error of the other three channels at `e` and `q` against [`stored_reference`], which
/// averages them without the roughness rule. The smallest gloss level is scored by its own rule (Notes PS1, PS3): half
/// the constant where a bake adds, the plain mean elsewhere. An `Err` is a level whose rebuild is not the written one.
fn rough_rows(
    job: &ResolvedJob,
    prep: &Prepared,
    dds: &DdsFile,
    case: RoughCase,
    normal: Option<&[[f64; 3]]>,
) -> ScoreResult<Value> {
    let base = &prep.chain[0];
    let (bw, bh) = (base.width, base.height);
    let c = case.channel;
    let t = job.profile.mips.bake_clamp;
    let own;
    let dirs = match case.variance {
        RoughVariance::Off => None,
        RoughVariance::Own => {
            own = unit_directions(base.px.iter().map(|p| [p[0], p[1], p[2]].map(f64::from)));
            Some(own.as_slice())
        }
        RoughVariance::Normal(_) => normal,
    };
    let whole = ref_kind(prep, &job.profile);
    let gloss = matches!(
        whole,
        RefKind::Stored {
            rough: Some((_, true)),
            ..
        }
    );
    let mut rows = vec![];
    for (i, &(w, h)) in prep.dims.iter().enumerate() {
        let n = w as usize * h as usize;
        let kind = whole.at_level(i, prep.dims.len());
        let plain = stored_reference(
            base,
            (w, h),
            kind,
            prep.domain,
            false,
            prep.weight_alpha.as_deref(),
        );
        let smallest_gloss = gloss && i > 0 && i + 1 == prep.dims.len();
        let numerator = if smallest_gloss { 0.5 } else { 1. };
        let mut reference = Vec::with_capacity(n);
        let mut add_texels = 0usize;
        let area = f64::from(bw) * f64::from(bh);
        for y in 0..h {
            for x in 0..w {
                let (mut m2, mut dir) = (0., [0.; 3]);
                for (cy, wy) in overlaps(y, bh, h) {
                    for (cx, wx) in overlaps(x, bw, w) {
                        let k = cy as usize * bw as usize + cx as usize;
                        let (weight, v) = (wy * wx, f64::from(base.px[k][c]));
                        let r = if gloss { 1. - v.clamp(0., 1.) } else { v };
                        m2 += weight * r * r;
                        if let Some(d) = dirs {
                            for a in 0..3 {
                                dir[a] += weight * d[k][a];
                            }
                        }
                    }
                }
                let m2 = m2 / area;
                let add = match dirs {
                    Some(_) if i > 0 => reference_add(numerator, length(dir.map(|v| v / area)), t),
                    _ => 0.,
                };
                add_texels += usize::from(add > 0.);
                let r = (m2 * m2 + add).min(1.).powf(0.25);
                reference.push(if smallest_gloss && add == 0. {
                    plain[(y * w + x) as usize][c]
                } else if gloss {
                    1. - r
                } else {
                    r
                });
            }
        }
        let (lw, lh, range) = &dds.levels[i];
        if encoded(prep, i, &job.profile, crate::encode::route(job))? != dds.data[range.clone()] {
            return Err(("rebuild mismatch", format!("level {i}")));
        }
        let decoded = decode_codes(dds.format, *lw, *lh, &dds.data[range.clone()])?;
        let q = ldr(&prep.inputs[i]);
        let e: Vec<f64> = prep.chain[i].px.iter().map(|p| f64::from(p[c])).collect();
        let q_c: Vec<f64> = q.iter().map(|p| f64::from(p[c]) / 255.).collect();
        let d_c: Vec<f64> = decoded.iter().map(|p| f64::from(p[c]) / 255.).collect();
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        let stage = |v: &[f64]| {
            let (rmse, max) = code_errors(v, &reference);
            json!({"rmse":rmse,"max":max,"mean":mean(v)})
        };
        let others = |v: &[[f64; 4]]| {
            let of = |v: &[[f64; 4]]| -> Vec<f64> {
                v.iter()
                    .flat_map(|p| (0..4).filter(|&o| o != c).map(|o| p[o]))
                    .collect()
            };
            code_errors(&of(v), &of(&plain)).1
        };
        rows.push(json!({"level":i,"texels":n,"add_texels":add_texels,
            "ref_mean":mean(&reference),
            "e":stage(&e),"q":stage(&q_c),"d":stage(&d_c),
            "others":{"e":others(&engine_stored(&prep.chain[i], prep.domain)),"q":others(&codes(q))}}));
    }
    Ok(
        json!({"case":case.name,"channel":c,"variance":format!("{:?}", case.variance),"levels":rows}),
    )
}

/// Notes PR7, PS3: every channel that averages α = r² (`_rmaos` and `_rfaos` R, `_cnr` A, complex `_m` G as 1 - g) is
/// scored per level and stage against the α-space direct-area reference, on outputs whose same-ISA rebuild matched. With `SDC_T4_REPORT` set
/// the rows are written there, for a before/after comparison.
#[test]
fn roughness_channels_follow_the_alpha_reference() {
    let dir = tempfile::tempdir().unwrap();
    let (sets, cases) = rough_project(dir.path());
    let out = dir.path().join("out");
    let plan = plan(&dir.path().join("in"), &out, &sets.join(";"));
    let jobs = plan.jobs.clone();
    let summary = Engine::new()
        .unwrap()
        .run(plan, &reporter(), &CancelToken::default())
        .unwrap();
    assert_eq!((summary.failed, summary.skipped), (0, 0));
    let records = Manifest::at(&out).read().unwrap();
    let mut results = vec![];
    for case in &cases {
        // By source name: the output of `open_coat.png` is `open_s.dds`.
        let source = format!("t4/{}.png", case.name);
        let job = jobs.iter().find(|j| j.input.ends_with(&source)).unwrap();
        let self_bake =
            crate::mips::coat_self_bake(&job.profile, crate::ops::domain_for(&job.profile), true);
        // Each case reaches the path it names.
        match case.variance {
            RoughVariance::Off => {
                assert!(job.bake.is_none() && self_bake.is_none(), "{}", case.name)
            }
            RoughVariance::Own => assert!(self_bake.is_some(), "{}", case.name),
            RoughVariance::Normal(n) => assert!(
                job.bake
                    .as_ref()
                    .is_some_and(|b| b.normal.ends_with(format!("{n}.png"))),
                "{}",
                case.name
            ),
        }
        let clamp = if case.name.starts_with("open") {
            1.0
        } else {
            0.25
        };
        assert_eq!(job.profile.mips.bake_clamp, clamp, "{}", case.name);
        // The coat cases' base mode, and the authored length only Keep leaves in mip 0.
        let kept = case.name.starts_with("coat_k");
        if case.channel == 3 {
            let want = if kept {
                NormalBase::Keep
            } else {
                NormalBase::Renormalize
            };
            assert_eq!(job.profile.mips.normal_base, want, "{}", case.name);
        }
        let normal = match case.variance {
            RoughVariance::Normal(n) => {
                let png = image::open(dir.path().join(format!("in/textures/t4/{n}.png")))
                    .unwrap()
                    .to_rgb8();
                Some(unit_directions(
                    png.pixels().map(|p| p.0.map(|c| f64::from(c) / 127.5 - 1.)),
                ))
            }
            _ => None,
        };
        let key = output_key(&out, &job.output);
        let record = output_record(&records, &out, &job.output).unwrap();
        let score = score_record_with(job, &key, &record.raw, prepare_job, |prep, dds, score| {
            for px in prep.chain[0].px.iter().filter(|_| kept) {
                let len = length([px[0], px[1], px[2]].map(f64::from));
                assert!(
                    (len - 0.7).abs() < 0.01,
                    "{}: mip 0 length {len}",
                    case.name
                );
            }
            score.row["roughness"] = rough_rows(job, prep, dds, *case, normal.as_deref())?;
            Ok(())
        });
        assert!(!score.isa_skipped, "{}: rebuild skipped", case.name);
        assert!(score.row.get("why").is_none(), "{}", score.row);
        // The corpus scorer's own alpha reference: r² for an unbaked coat, unscored for a baked one.
        if case.channel == 3 {
            for level in &score.row["per_level"].as_array().unwrap()[1..] {
                let alpha = level["mse"]["e_alpha"].as_f64();
                match case.variance {
                    RoughVariance::Off => {
                        assert!(alpha.unwrap() < 1e-4, "{}: {alpha:?}", case.name)
                    }
                    _ => assert_eq!(alpha, None, "{}", case.name),
                }
            }
        }
        // Its gloss reference: every level follows it, and the smallest level of a bake, which has a reference of its
        // own (Note PS3), keeps G among the scored channels. There R is exact and B's mean, 94.5 codes, is half a code
        // from both neighbours, so three channels give (G² + 0.25) / 3, and R and B alone 0.125.
        if case.channel == 1 {
            let levels = &score.row["per_level"].as_array().unwrap()[1..];
            for level in levels {
                let rgb = level["mse"]["e_rgb"].as_f64().unwrap();
                assert!(rgb < 1e-4, "{} mip {}: {rgb}", case.name, level["level"]);
            }
            if case.name == "gm_m" {
                let g = score.row["roughness"]["levels"][6]["q"]["rmse"]
                    .as_f64()
                    .unwrap();
                let got = levels[5]["mse"]["q_rgb"].as_f64().unwrap();
                let want = (g * g + 0.25) / 3.;
                assert!((got - want).abs() < 1e-4, "gm_m mip 6: {got} vs {want}");
            }
        }
        results.push(score.row["roughness"].clone());
    }
    let commit = crate::manifest::engine_commit();
    if let Some(path) = std::env::var_os("SDC_T4_REPORT") {
        let report = json!({"commit":commit,"isa":dispatched_isa(),"cases":results});
        fs::write(path, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    }
    assert_eq!(results.len(), cases.len());
    for (case, row) in cases.iter().zip(&results) {
        let levels = row["levels"].as_array().unwrap();
        assert_eq!(levels.len(), 7, "{}", case.name);
        let adds: Vec<u64> = levels
            .iter()
            .map(|l| l["add_texels"].as_u64().unwrap())
            .collect();
        if !matches!(case.variance, RoughVariance::Off) {
            // Some footprint adds variance and some (the flat half) adds none.
            assert!(adds.iter().any(|&a| a > 0), "{}: no variance", case.name);
            assert!(
                levels[1]["add_texels"].as_u64() < levels[1]["texels"].as_u64(),
                "{}: no flat footprint",
                case.name
            );
        }
        for l in levels {
            let at = format!("{} mip {}", case.name, l["level"]);
            // JSON holds no NaN or infinity: a score that is not finite reads as a missing number.
            let score = |stage: &str, key: &str| {
                l[stage][key]
                    .as_f64()
                    .unwrap_or_else(|| panic!("{at}: no finite {stage} {key}"))
            };
            for stage in ["e", "q", "d"] {
                for key in ["rmse", "max", "mean"] {
                    score(stage, key);
                }
            }
            // A code is at most half a step from its float value; what BC7 adds (`d`) has no fixed bound.
            for (stage, limit) in [("e", 0.01), ("q", 0.51)] {
                let (rough, others) = (score(stage, "max"), score("others", stage));
                assert!(
                    rough < limit,
                    "{at}: {stage} {rough} codes from the alpha reference"
                );
                assert!(
                    others < limit,
                    "{at}: {stage} other channels {others} codes off"
                );
            }
        }
    }
}

/// A resized cutout is weighted by its alpha as resized, and the coverage fit then rewrites mip 0's alpha too (Note
/// HR6). Halves (G, A) of (0, 127) and (255, 128) give a smallest G of 128 codes; the fitted alphas, about 125.5 and
/// 129.5, would weight it to 129.5.
#[test]
fn a_resized_cutout_is_scored_with_its_alpha_before_the_coverage_fit() {
    let dir = tempfile::tempdir().unwrap();
    let halves = |x, _| {
        if x < 32 {
            [64, 0, 90, 127]
        } else {
            [64, 255, 90, 128]
        }
    };
    put_png(dir.path(), "textures/g/cut_m.png", rgba64(halves));
    let out = dir.path().join("out");
    let sets = "subtype=complex_material;resize=half;resize_floor=1;alpha.policy=cutout;alpha.parallax=true;\
        alpha.threshold=128;alpha.compare=ge;mips.coverage_rank=box";
    let plan = plan(&dir.path().join("in"), &out, sets);
    let job = plan.jobs[0].clone();
    let summary = Engine::new()
        .unwrap()
        .run(plan, &reporter(), &CancelToken::default())
        .unwrap();
    assert_eq!(summary.converted, 1);
    let prep = prepared(&job);
    assert!(prep.weighted && prep.dims[0] == (32, 32));
    let fitted = prep.chain[0].px[0][3] * 255.;
    assert!(
        (fitted - 127.).abs() > 1.,
        "mip 0 alpha not fitted: {fitted}"
    );
    let score = score_job(&job, &out);
    assert!(score.row.get("why").is_none(), "{}", score.row);
    for level in score.row["per_level"].as_array().unwrap() {
        let rgb = level["mse"]["e_rgb"].as_f64().unwrap();
        assert!(rgb < 1e-4, "mip {}: {rgb}", level["level"]);
    }
}

/// A seeded LCG step for the generated `_m` maps.
fn lcg(s: &mut u32) -> u32 {
    *s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    *s >> 8
}

/// Generated complex `_m` `k` of the gate census (Note PS1), 64 x 64, typical PBR ranges in 8 x 8 material blocks:
/// - kind 0, derived like the CM recipe: B metal 0 or 255 (metal share 0 to 60 %), G gloss 150..230 on metal and
///   40..140 elsewhere, plus or minus 12 per texel, R = G x B / 255, no alpha;
/// - kind 1, authored with height: as kind 0 with R an independent smooth env mask 0..255 and A a height 90..255;
/// - kind 2, dielectric: B 0, G 30..120 plus or minus 12, R 0..40, no alpha;
/// - kind 3, metal with rust: B 255 except rust blocks (B 0, G 20..80), G 120..240, R = G.
fn generated_m(k: u32) -> image::DynamicImage {
    let mut s = 0x7A4_0000 + k;
    let kind = k % 4;
    let metal_share = lcg(&mut s) % 61;
    let blocks: Vec<[u32; 3]> = (0..64)
        .map(|_| [lcg(&mut s) % 100, lcg(&mut s), lcg(&mut s)])
        .collect();
    let (phase, freq) = (lcg(&mut s) % 64, 1 + lcg(&mut s) % 4);
    let texel = move |x: u32, y: u32, noise: u32| -> [u8; 4] {
        let [pick, g1, g2] = blocks[(y / 8 * 8 + x / 8) as usize];
        let jitter = |v: u32| (v + noise % 25).saturating_sub(12).min(255);
        let wave = |lo: f64, hi: f64| {
            let t = (f64::from((x + y + phase) * freq) * std::f64::consts::PI / 64.).sin();
            (lo + (hi - lo) * (0.5 + 0.5 * t)).round() as u32
        };
        let (r, g, b, a) = match kind {
            0 | 1 => {
                let metal = pick < metal_share;
                let g = jitter(if metal { 150 + g1 % 81 } else { 40 + g1 % 101 });
                let b = if metal { 255 } else { 0 };
                let r = if kind == 0 {
                    g * b / 255
                } else {
                    wave(0., 255.)
                };
                (r, g, b, if kind == 1 { wave(90., 255.) } else { 255 })
            }
            2 => (g2 % 41, jitter(30 + g1 % 91), 0, 255),
            _ => {
                let rust = pick < 15;
                let g = jitter(if rust { 20 + g1 % 61 } else { 120 + g1 % 121 });
                (g, g, if rust { 0 } else { 255 }, 255)
            }
        };
        [r, g, b, a].map(|v| v as u8)
    };
    let mut noise = s;
    let img = image::RgbaImage::from_fn(64, 64, |x, y| image::Rgba(texel(x, y, lcg(&mut noise))));
    if kind == 1 {
        image::DynamicImage::ImageRgba8(img)
    } else {
        image::DynamicImage::ImageRgb8(image::DynamicImage::ImageRgba8(img).to_rgb8())
    }
}

/// The contrived complex `_m` near CS's grey or black rule, 50/50 checkers whose smallest mip is the two texels' mean,
/// with their overrides and CS's gate on that plain mean; the mean of (1 - g)² gives the opposite for each:
/// - `rv_m`: R = B = 106, A 128, G 51 / 204: plain G 128 is coloured, squared G 106 grey;
/// - `rv_rev_m`: R = B = 128: plain G 128 grey, squared G 106 coloured;
/// - `r2_m`: a blend with parallax, `[2,0,2,200]` and `[2,10,2,50]`: weighted G 2 takes the black exception, unweighted
///   squared G 5 is grey and not black;
/// - `r2_rev_m`: G 20 in place of 10: weighted G 4 is grey and not black, squared G 10 coloured.
type ContrivedM = (
    &'static str,
    image::DynamicImage,
    &'static [&'static str],
    bool,
);
fn contrived_m() -> Vec<ContrivedM> {
    let checker =
        |a: [u8; 4], b: [u8; 4]| rgba64(move |x, y| if (x + y).is_multiple_of(2) { a } else { b });
    const R2: &[&str] = &["alpha.policy=blend", "alpha.parallax=true"];
    vec![
        (
            "rv_m",
            checker([106, 51, 106, 128], [106, 204, 106, 128]),
            &[],
            true,
        ),
        (
            "rv_rev_m",
            checker([128, 51, 128, 128], [128, 204, 128, 128]),
            &[],
            false,
        ),
        ("r2_m", checker([2, 0, 2, 200], [2, 10, 2, 50]), R2, true),
        (
            "r2_rev_m",
            checker([2, 0, 2, 200], [2, 20, 2, 50]),
            R2,
            false,
        ),
    ]
}

/// One census row: the last level of a complex `_m` as it enters the encoder, as decoded from the written file and as
/// its payload, with CS's gate on both. The rebuilt payload must be the written one, so `job` is the job that wrote it.
fn gate_row(job: &ResolvedJob) -> Value {
    let prep = prepare_job(job).unwrap();
    let dds = read_dds(&fs::read(&job.output).unwrap()).unwrap();
    assert_eq!(prep.dims.len(), dds.levels.len(), "{:?}", job.output);
    let last = prep.dims.len() - 1;
    let (w, h, range) = &dds.levels[last];
    let payload = &dds.data[range.clone()];
    let rebuilt = encoded(&prep, last, &job.profile, crate::encode::route(job)).unwrap();
    assert!(rebuilt == payload, "{:?}: rebuild mismatch", job.output);
    let input = ldr(&prep.inputs[last]);
    let decoded = decode_codes(dds.format, *w, *h, payload).unwrap();
    let gate = crate::validate::cs_reads_complex;
    json!({"input":input,"decoded":decoded,"bytes":hex::encode(payload),
        "complex_input":gate(input),"complex_decoded":gate(&decoded)})
}

/// Notes PS1, PS3: the contrived `_m` near CS's rules keep the decision of the plain mean, on encoder input and on decoded
/// output, although the level above the smallest averages gloss as roughness: `rv_m` mip 1 G is 1 - √0.34 = 106 codes,
/// not the plain 128, so the rule ran. An r² mean in the smallest level turns all four around.
#[test]
fn contrived_complex_m_keep_their_cs_gate() {
    let dir = tempfile::tempdir().unwrap();
    let cases = contrived_m();
    let mut sets = vec![];
    for (name, img, extra, _) in &cases {
        put_png(dir.path(), &format!("textures/g/{name}.png"), img.clone());
        sets.push(format!("file:**/g/{name}.png.subtype=complex_material"));
        sets.extend(extra.iter().map(|e| format!("file:**/g/{name}.png.{e}")));
    }
    let out = dir.path().join("out");
    let plan = plan(&dir.path().join("in"), &out, &sets.join(";"));
    let jobs = plan.jobs.clone();
    let summary = Engine::new()
        .unwrap()
        .run(plan, &reporter(), &CancelToken::default())
        .unwrap();
    assert_eq!(summary.converted as usize, cases.len());
    for (name, _, _, complex) in &cases {
        let row = gate_row(named(&jobs, &format!("g/{name}.dds")));
        assert_eq!(row["complex_input"], *complex, "{name}: {row}");
        assert_eq!(row["complex_decoded"], *complex, "{name}: {row}");
    }
    let prep = prepared(named(&jobs, "g/rv_m.dds"));
    for px in ldr(&prep.inputs[1]) {
        assert!(px[1].abs_diff(106) <= 1, "rv_m mip 1 G {}", px[1]);
    }
}

/// Note PS1 gate census: the smallest mip of complex `_m` outputs, all Community Shaders' complex-material decision
/// reads, one [`gate_row`] each: the contrived maps, the pinned complex fixtures' sources, 200 generated `_m`, some of
/// them again with a gloss bake or limited mips, two packed `_m` and four derived by an Also export. Writes them to
/// `SDC_T4_GATES`; with `SDC_T4_GATES_BASE` naming another, earlier file, every row must equal its row there.
#[test]
#[ignore = "measurement: writes the complex gate census to SDC_T4_GATES"]
fn complex_m_gate_census() {
    let report = std::env::var_os("SDC_T4_GATES").expect("SDC_T4_GATES");
    // Read before the report is written: a run must not replace the file it is compared with.
    let base = std::env::var_os("SDC_T4_GATES_BASE").map(|path| {
        let path = fs::canonicalize(path).unwrap();
        assert_ne!(
            fs::canonicalize(&report).ok().as_ref(),
            Some(&path),
            "SDC_T4_GATES names the baseline"
        );
        serde_json::from_slice::<Value>(&fs::read(path).unwrap()).unwrap()
    });
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let mut sets: Vec<String> = vec![];
    let mut complex = |name: &str, img, extra: &[&str]| {
        put_png(d, &format!("textures/g/{name}.png"), img);
        sets.push(format!("file:**/g/{name}.png.subtype=complex_material"));
        for e in extra {
            sets.push(format!("file:**/g/{name}.png.{e}"));
        }
    };
    let contrived = contrived_m();
    for (name, img, extra, _) in &contrived {
        complex(name, img.clone(), extra);
    }
    // encode_versions.rs: `complex_m` (fam/), `rgba64` (textures/h/) and the `opposed` max pair (cov/).
    complex(
        "fam_m",
        rgb64(|x, y| [64, (60 + (x * 5 + y * 3) % 150) as u8, (x * 3) as u8]),
        &[],
    );
    complex(
        "h_m",
        rgba64(|x, y| [(x * 4) as u8, (y * 4) as u8, 90, ((x + y) * 2) as u8]),
        &[],
    );
    let opposed = |x: u32, y: u32| {
        let k = (7 * x + 5 * y) % 16;
        if (x + 2 * y) % 10 < 5 {
            [20 + 8 * k, 170 - 8 * k, 60]
        } else {
            [110 + 8 * k, 250 - 8 * k, 150 + 2 * k]
        }
        .map(|c| c as u8)
    };
    complex(
        "max_m",
        rgb64(opposed),
        &["alpha.policy=remove", "encoder.effort=max"],
    );
    complex(
        "max_data_m",
        rgba64(|x, y| {
            let [r, g, b] = opposed(x, y);
            [r, g, b, (40 + (x * 3 + y * 2) % 180) as u8]
        }),
        &["alpha.policy=data", "encoder.effort=max"],
    );
    for k in 0..200 {
        complex(&format!("gen{k:03}_m"), generated_m(k), &[]);
    }
    complex("gm_m", gloss_m(false), &[]);
    complex("gp_m", gloss_m(false), &[]);
    complex("gb_m", gloss_m(true), &["alpha.policy=blend"]);
    for k in 0..8 {
        complex(&format!("bake{k:03}_m"), generated_m(k), &[]);
    }
    for k in 0..2 {
        let open = format!("open{k:03}_m");
        complex(&open, generated_m(k), &["mips.bake_clamp=1.0"]);
    }
    let top = |img: image::DynamicImage| img.crop_imm(0, 0, 64, 32);
    for name in ["lim_m", "limbake_m"] {
        complex(name, top(generated_m(1)), &["mips.levels=3"]);
    }
    // The gloss bakes, each switched on on the `_m`.
    let mut baked: Vec<String> = (0..8).map(|k| format!("bake{k:03}")).collect();
    baked.extend(["open000", "open001", "limbake", "gm"].map(String::from));
    for set in &baked {
        let size = |img| if set == "limbake" { top(img) } else { img };
        let diffuse = rgb64(|x, y| [(x * 4) as u8, (y * 4) as u8, 90]);
        let normal = rgb64(|x, y| t4_normal(x, y, 1.));
        put_png(d, &format!("textures/g/{set}.png"), size(diffuse));
        put_png(d, &format!("textures/g/{set}_n.png"), size(normal));
        sets.push(format!("file:**/g/{set}_m.png.mips.variance_bake=true"));
    }
    let mut rows = BTreeMap::new();
    let mut census = |plan: Plan, out: &Path| {
        let jobs = plan.jobs.clone();
        let summary = Engine::new()
            .unwrap()
            .run(plan, &reporter(), &CancelToken::default())
            .unwrap();
        assert_eq!(summary.failed, 0);
        for job in jobs
            .iter()
            .filter(|j| j.profile.subtype == Subtype::ComplexMaterial)
        {
            let stem = job.output.file_stem().unwrap().to_string_lossy();
            let bakes = baked.iter().any(|set| stem == format!("{set}_m"));
            assert_eq!(job.bake.is_some(), bakes, "{stem}");
            let clamp = if stem.starts_with("open") { 1.0 } else { 0.25 };
            assert_eq!(job.profile.mips.bake_clamp, clamp, "{stem}");
            rows.insert(output_key(out, &job.output), gate_row(job));
        }
    };
    let out = d.join("out");
    census(plan(&d.join("in"), &out, &sets.join(";")), &out);
    // Packed complex `_m` (tests/packing.rs): an ORM, and glossiness with height, under Vanilla complex material.
    let packed = d.join("packed");
    let source = |rel: &str, img: image::DynamicImage| {
        put_png(&packed, &format!("textures/a/{rel}.png"), img);
    };
    let ao = |x: u32, y: u32| (150 + (x + y) % 80) as u8;
    let rough = |x: u32, y: u32| (40 + (x * 5 + y * 3) % 200) as u8;
    source(
        "iron_orm",
        rgb64(|x, y| [ao(x, y), rough(x, y), if x < 24 { 255 } else { 0 }]),
    );
    source(
        "steel_glossiness",
        rgb64(|x, y| [255 - rough(x, y); 3]).to_luma8().into(),
    );
    source(
        "steel_height",
        rgb64(|_, y| [(60 + y * 3) as u8; 3]).to_luma8().into(),
    );
    let packed_out = packed.join("out");
    let mut req = BatchRequest::new(vec![packed.join("in")], packed_out.clone(), Target::Vanilla);
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    req.overrides = [
        "set:iron.shader=complex_material",
        "set:steel.shader=complex_material",
    ]
    .iter()
    .map(|s| crate::overrides::parse_set(s).unwrap())
    .collect();
    let engine = Engine::new().unwrap();
    let plan_of = |req| {
        engine
            .plan(req, &reporter(), &CancelToken::default())
            .unwrap()
    };
    census(plan_of(req), &packed_out);
    // Derived `_m`: the CM export of PBR sets with 0, 1, 4 and 8 of 8 metal columns and a roughness ramp in each.
    let mods = d.join("mods");
    let arm = mods.join("Mod/textures/pbr/arm");
    fs::create_dir_all(&arm).unwrap();
    for metal in [0, 1, 4, 8] {
        let save = |suffix: &str, f: &dyn Fn(u32, u32) -> [u8; 3]| {
            let name = format!("s{metal}{suffix}.png");
            rgb64(f).save(arm.join(name)).unwrap();
        };
        save("", &|_, _| [180, 170, 160]);
        save("_n", &|x, y| t4_normal(x, y, 1.));
        save("_rmaos", &|x, y| {
            [rough(x, y), if x / 8 < metal { 255 } else { 0 }, ao(x, y)]
        });
    }
    let mut req = BatchRequest::new(vec![mods.join("Mod")], mods.clone(), Target::Cs);
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    let spec = crate::also::AlsoSpec {
        cfg: crate::presets::ExportConfig {
            also: vec![crate::presets::AlsoTarget::Cm],
            ..Default::default()
        },
        location: mods.clone(),
        scanned: false,
        pbr_only: Default::default(),
    };
    let summary = crate::also::run_also(
        &engine,
        &crate::session::AnalysisCache::default(),
        req.clone(),
        &spec,
        Arc::new(NullSink),
        &CancelToken::default(),
    )
    .unwrap();
    assert_eq!(summary.exit_code(), 0);
    // `run_also` returns no jobs, so its CM plan is planned again; `gate_row` proves it is the same one.
    req.set_export(summary.folders[0].clone());
    req.skip_root = Some(mods.clone());
    let (derive_sets, drop, _) =
        crate::also::derive_sets(&plan_of(req.clone()), &Default::default());
    req.target = Some(Target::Vanilla.into());
    req.set_export(summary.folders[2].clone());
    req.skip_root = Some(mods.clone());
    req.derive = Some(crate::derive::DeriveRequest {
        mode: crate::derive::DeriveMode::Cm,
        params: spec.cfg.legacy,
        sets: derive_sets,
        drop,
        left_out: Default::default(),
        scanned: false,
    });
    let derived = plan_of(req);
    for metal in [0, 1, 4, 8] {
        let job = named(&derived.jobs, &format!("textures/arm/s{metal}_m.dds"));
        assert!(job.derive.is_some() && job.bake.is_none(), "s{metal}_m");
        rows.insert(format!("derived/s{metal}_m"), gate_row(job));
    }
    assert_eq!(rows.len(), 229, "{:?}", rows.keys().collect::<Vec<_>>());
    for (name, _, _, complex) in &contrived {
        let row = &rows[&format!("textures/g/{name}.dds")];
        assert_eq!(row["complex_input"], *complex, "{name}: {row}");
        assert_eq!(row["complex_decoded"], *complex, "{name}: {row}");
    }
    let result =
        json!({"commit":crate::manifest::engine_commit(),"isa":dispatched_isa(),"gates":rows});
    fs::write(report, serde_json::to_vec_pretty(&result).unwrap()).unwrap();
    let Some(base) = base else {
        println!("VERDICT: census RECORDED {} rows", rows.len());
        return;
    };
    let base = base["gates"].as_object().unwrap();
    assert!(
        base.keys().eq(rows.keys()),
        "the two censuses differ in rows"
    );
    let mut differ = vec![];
    for (key, row) in &rows {
        for field in [
            "input",
            "decoded",
            "bytes",
            "complex_input",
            "complex_decoded",
        ] {
            if row[field] != base[key][field] {
                differ.push(format!("{key} {field}"));
            }
        }
    }
    let verdict = if differ.is_empty() { "PASS" } else { "FAIL" };
    println!(
        "VERDICT: census {verdict} {} rows compared, {} fields differ",
        rows.len(),
        differ.len()
    );
    assert!(differ.is_empty(), "{differ:?}");
}

#[test]
fn a_cancelling_model_space_normal_has_no_flat_direction() {
    let base = Rgba32F {
        width: 2,
        height: 1,
        px: vec![[1., 0., 0., 1.], [-1., 0., 0., 1.]],
    };
    let kind = RefKind::Vector { normalise: true };
    assert_eq!(
        stored_reference(&base, (1, 1), kind, Domain::Normal, false, None),
        [[0.5, 0.5, 1., 1.]]
    );
    assert_eq!(
        stored_reference(&base, (1, 1), kind, Domain::Msn, false, None),
        [[0.5, 0.5, 0.5, 1.]]
    );
}
