//! Test-only scorer that compares several mip filter configurations on one corpus (mip quality phase 1, Note LX).
//! Cost: per texture and configuration, one prepare and one DDS read (load, chain, encoder input), plus the metrics;
//! the baseline's mip 0 is held (one copy) while the other configurations score, and the references (Lanczos-8 per
//! level and edge, footprint bounds, supersampled renders per view and pixel filter, four shimmer frames per view) are
//! built once per texture. The renders dominate (see `mip_render`); the candidate side costs n^2 trilinear samples per
//! view and offset. Nothing here runs outside a test.
use crate::config::*;
use crate::dds::DdsFile;
use crate::decode::{decode_level, Decoded};
use crate::filter::AxisEdge;
use crate::image::Rgba32F;
use crate::manifest::{dispatched_isa, output_key, Manifest};
use crate::mip_metrics::{
    bilinear_coverage, border_mask, footprint_bounds, halo, iou, lanczos8_level, mse_rgb,
    overshoot_share, psnr_db, reference_mask, srgb_codes, srgb_to_linear, tile_error, Bounds,
};
use crate::mip_quality::{
    decode_codes, hdr_in_range, plan, prepare_job, score_record_with, JobScore, ScoreResult,
};
use crate::mip_render::{
    decoded_chain, decoded_chain_linear, ffd, frame_codes, render_candidate, render_reference,
    Cutout, Frame, PixelFilter, OFFSETS, VIEWS,
};
use crate::mips::{auto_axis, resolve_edges, seam_ratio};
use crate::ops::Domain;
use crate::pipeline::Prepared;
use crate::policy::ResolvedJob;
use crate::quantize::unorm8;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

// Levels 1 to 4 where they exist (spec section 1).
const MAX_LEVEL: usize = 4;
// Footprint range above which a texel counts as mixed, and the halo's reach (spec section 1, metric C).
const EDGE_RANGE: f64 = 0.1;
const HALO_REACH: u32 = 3;
// The border band of metric A, in texels.
const BORDER_BAND: u32 = 3;
// SSIMULACRA2 needs at least 8x8.
const SSIM2_MIN: u32 = 8;

// The scores `ssim2 --pairs` prints: `reference<TAB>distorted<TAB>score` lines; any other line is ignored.
pub(crate) fn parse_ssim2(stdout: &str) -> BTreeMap<(String, String), f64> {
    let mut scores = BTreeMap::new();
    for line in stdout.lines() {
        let mut fields = line.split('\t');
        if let (Some(a), Some(b), Some(score), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        {
            if let Ok(score) = score.trim().parse::<f64>() {
                scores.insert((a.to_owned(), b.to_owned()), score);
            }
        }
    }
    scores
}

// Same size and every f32 equal by bits: the two configurations resampled mip 0 to the same image.
pub(crate) fn same_mip0(a: &Rgba32F, b: &Rgba32F) -> bool {
    a.width == b.width
        && a.height == b.height
        && a.px.len() == b.px.len()
        && a.px
            .iter()
            .zip(&b.px)
            .all(|(p, q)| p.iter().zip(q).all(|(x, y)| x.to_bits() == y.to_bits()))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Class {
    // Unweighted colour in linear light, or an in-range HDR job (`hdr_in_range`): metrics A, C and B.
    Colour,
    // Coverage preservation: the alpha metrics and B with the cutout composite.
    Cutout,
    // Normals, data, blend: the `score_record` row only.
    BaseOnly,
}

fn classify(prep: &Prepared) -> Class {
    if prep.base_coverage.is_some() {
        Class::Cutout
    } else if (prep.domain == Domain::LinearLight && !prep.weighted) || hdr_in_range(prep) {
        Class::Colour
    } else {
        Class::BaseOnly
    }
}

// What `mips::effective_filter` returns, from the prepared job's weighting (that function wants the pipeline's `Work`).
fn effective_filter(prep: &Prepared, p: &Profile) -> MipFilter {
    let weighted_ok =
        !prep.weighted || matches!(p.mips.filter, MipFilter::Tent | MipFilter::Kaiser);
    if crate::filter::filter_allowed(p).is_ok() && weighted_ok {
        p.mips.filter
    } else {
        MipFilter::Box
    }
}

// A reference file is written once per texture: `create_new` makes a second build of the references fail loudly.
fn write_ref_png(path: &Path, codes: &[[u8; 3]], w: u32, h: u32) -> ScoreResult<()> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| png_error(path, e))?;
    write_png(path, codes, w, h)
}

struct ViewRef {
    n: u32,
    box_codes: Vec<[u8; 3]>,
    gauss_codes: Vec<[u8; 3]>,
    box_png: PathBuf,
    gauss_png: PathBuf,
    // The box-filtered reference's frame-to-frame difference over the four shimmer offsets.
    shimmer: f64,
}

// Everything that does not depend on the configuration, built once per texture from the baseline.
struct Refs {
    class: Class,
    // The baseline's chain layout: a candidate with another one cannot be scored against these references.
    dims: Vec<(u32, u32)>,
    cutout: Option<Cutout>,
    // Level i (1 to 4) is at index i - 1.
    a_wrap: Vec<Vec<[u8; 3]>>,
    a_clamp: Vec<Vec<[u8; 3]>>,
    a_png: Vec<PathBuf>,
    bounds: Vec<Bounds>,
    base_alpha: Vec<u8>,
    coverage: f64,
    masks: Vec<Vec<bool>>,
    views: Vec<ViewRef>,
}

pub(crate) struct Ssim2Pair {
    reference: String,
    candidate: String,
    // A JSON pointer into the texture's `jobs` row.
    slot: String,
}

fn png_error(path: &Path, e: impl std::fmt::Display) -> (&'static str, String) {
    ("png failed", format!("{}: {e}", path.display()))
}

fn write_png(path: &Path, codes: &[[u8; 3]], w: u32, h: u32) -> ScoreResult<()> {
    let bytes: Vec<u8> = codes.iter().flatten().copied().collect();
    ::image::save_buffer(path, &bytes, w, h, ::image::ColorType::Rgb8)
        .map_err(|e| png_error(path, e))
}

fn escape(name: &str) -> String {
    name.replace('~', "~0").replace('/', "~1")
}

fn rgb_of(px: &[[u8; 4]]) -> Vec<[u8; 3]> {
    px.iter().map(|p| [p[0], p[1], p[2]]).collect()
}

// One decoded level of an in-range HDR job (Task 6 of the faster-Kaiser plan) in the three forms the metrics read. An
// `HdrSrgb` job's samples are sRGB-encoded (Note NC3): its codes are the samples themselves, and its linear forms
// decode them first.
struct HdrLevel {
    // The decoded linear floats, for metric C's halo (BC6H keeps overshoot above 1).
    raw: Vec<[f64; 3]>,
    // Clamped to [0, 1], alpha 1, for metric B's renderer.
    clamped: Vec<[f64; 4]>,
    // sRGB codes of the clamped floats, alpha 255, for metric A and its PNG.
    codes: Vec<[u8; 4]>,
    // Values (one per channel and texel) the clamp changed (K5).
    clamped_count: u64,
}

// Metric C's halo of one decoded level against its footprint bounds. An HDR level reads its raw floats (BC6H keeps
// overshoot above 1, which a clamped read would hide); any other reads the linear values of its sRGB codes.
fn level_halo(
    hdr: Option<&HdrLevel>,
    codes: &[[u8; 4]],
    bounds: &Bounds,
    w: u32,
    h: u32,
) -> (f64, usize) {
    let decoded_linear: Vec<[f64; 3]>;
    let linear: &[[f64; 3]] = match hdr {
        Some(l) => &l.raw,
        None => {
            decoded_linear = codes
                .iter()
                .map(|q| [0, 1, 2].map(|c| srgb_to_linear(f64::from(q[c]) / 255.0)))
                .collect();
            &decoded_linear
        }
    };
    halo(linear, bounds, w, h, EDGE_RANGE, HALO_REACH)
}

// `encoded`: the samples are sRGB-encoded (`Domain::HdrSrgb`).
fn hdr_level(px: &[[f32; 3]], encoded: bool) -> HdrLevel {
    let mut l = HdrLevel {
        raw: Vec::with_capacity(px.len()),
        clamped: Vec::with_capacity(px.len()),
        codes: Vec::with_capacity(px.len()),
        clamped_count: 0,
    };
    for p in px {
        let sample = p.map(f64::from);
        let raw = if encoded {
            sample.map(srgb_to_linear)
        } else {
            sample
        };
        let c = raw.map(|v| v.clamp(0.0, 1.0));
        l.clamped_count += raw.iter().zip(&c).filter(|(r, c)| r != c).count() as u64;
        let code = |v: f64| (v * 255.0).round() as u8;
        let stored = if encoded {
            sample.map(|v| v.clamp(0.0, 1.0))
        } else {
            c.map(crate::mip_quality::linear_to_srgb_f64)
        };
        l.raw.push(raw);
        l.clamped.push([c[0], c[1], c[2], 1.0]);
        l.codes
            .push([code(stored[0]), code(stored[1]), code(stored[2]), 255]);
    }
    l
}

fn level_count(prep: &Prepared) -> usize {
    prep.dims.len().min(MAX_LEVEL + 1)
}

fn build_refs(prep: &Prepared, p: &Profile, ref_dir: &Path) -> ScoreResult<Refs> {
    let class = classify(prep);
    let mut refs = Refs {
        class,
        dims: prep.dims.clone(),
        cutout: (class == Class::Cutout).then_some(Cutout {
            threshold: p.alpha.threshold,
            compare: p.alpha.compare,
        }),
        a_wrap: vec![],
        a_clamp: vec![],
        a_png: vec![],
        bounds: vec![],
        base_alpha: vec![],
        coverage: prep.base_coverage.unwrap_or(0.0),
        masks: vec![],
        views: vec![],
    };
    if class == Class::BaseOnly {
        return Ok(refs);
    }
    let base = &prep.chain[0];
    if class == Class::Cutout {
        refs.base_alpha = base.px.iter().map(|q| unorm8(q[3])).collect();
    }
    for (i, &(w, h)) in prep.dims[..level_count(prep)].iter().enumerate().skip(1) {
        match class {
            Class::Colour => {
                let wrap = srgb_codes(&lanczos8_level(base, (w, h), AxisEdge::Wrap));
                let clamp = srgb_codes(&lanczos8_level(base, (w, h), AxisEdge::Clamp));
                let png = ref_dir.join(format!("a_wrap_L{i}.png"));
                write_ref_png(&png, &wrap, w, h)?;
                refs.a_wrap.push(wrap);
                refs.a_clamp.push(clamp);
                refs.a_png.push(png);
                refs.bounds.push(footprint_bounds(base, (w, h)));
            }
            _ => refs.masks.push(reference_mask(
                &refs.base_alpha,
                (base.width, base.height),
                (w, h),
                p.alpha.threshold,
                p.alpha.compare,
            )),
        }
    }
    let levels = prep.dims.len();
    for (k, view) in VIEWS.iter().enumerate() {
        let shimmer_frames: Vec<Frame> = OFFSETS
            .iter()
            .map(|&o| render_reference(base, levels, view, o, refs.cutout, PixelFilter::Box))
            .collect();
        let gauss = render_reference(
            base,
            levels,
            view,
            (0.0, 0.0),
            refs.cutout,
            PixelFilter::Gauss,
        );
        let n = gauss.n;
        let (box_codes, gauss_codes) = (frame_codes(&shimmer_frames[0]), frame_codes(&gauss));
        let (box_png, gauss_png) = (
            ref_dir.join(format!("v{k}_box.png")),
            ref_dir.join(format!("v{k}_gauss.png")),
        );
        write_ref_png(&box_png, &box_codes, n, n)?;
        write_ref_png(&gauss_png, &gauss_codes, n, n)?;
        refs.views.push(ViewRef {
            n,
            box_codes,
            gauss_codes,
            box_png,
            gauss_png,
            shimmer: ffd(&shimmer_frames),
        });
    }
    Ok(refs)
}

// One configuration's metrics from its decoded DDS against the references: the `levels` and `views` arrays, and for
// an HDR DDS the clamped count of every decoded mip (`hdr_clamped`, K5).
type Metrics = (Value, Value, Option<Value>);

fn candidate_metrics(
    job: &ResolvedJob,
    prep: &Prepared,
    dds: &DdsFile,
    refs: &Refs,
    config: &str,
    dir: &Path,
    pairs: &mut Vec<Ssim2Pair>,
) -> ScoreResult<Metrics> {
    // A chain of one level (mips.levels = none) has no filter output to score, and metric B would render every
    // candidate from mip 0, a tie for any filter.
    if refs.class == Class::BaseOnly {
        return Ok((json!([]), json!([]), None));
    }
    let p = &job.profile;
    // An in-range HDR job (the only HDR job classed as colour) decodes to floats: metrics A and B read them clamped to
    // [0, 1] (as sRGB codes and as linear values), metric C's halo reads them unclamped, in linear light.
    let mut hdr = vec![];
    let encoded = prep.domain == Domain::HdrSrgb;
    if p.format.is_hdr() {
        for (w, h, range) in &dds.levels {
            let Decoded::Hdr(px) = decode_level(dds.format, *w, *h, &dds.data[range.clone()])
                .map_err(|e| ("decode failed", e.to_string()))?
            else {
                return Err(("decode failed", "an HDR DDS decoded to codes".into()));
            };
            hdr.push(hdr_level(&px, encoded));
        }
    }
    // The clamp count covers every decoded mip, mip 0 of a one-level chain included.
    let clamped_counts =
        (!hdr.is_empty()).then(|| json!(hdr.iter().map(|l| l.clamped_count).collect::<Vec<_>>()));
    if prep.dims.len() < 2 {
        return Ok((json!([]), json!([]), clamped_counts));
    }
    let decoded = if p.format.is_hdr() {
        hdr.iter_mut()
            .map(|l| std::mem::take(&mut l.codes))
            .collect()
    } else {
        dds.levels
            .iter()
            .map(|(w, h, range)| decode_codes(dds.format, *w, *h, &dds.data[range.clone()]))
            .collect::<ScoreResult<Vec<_>>>()?
    };
    let base = &prep.chain[0];
    // The candidate's own edges, as its chain resolved them from the same mip 0 (Note LX5).
    let (ex, ey) = resolve_edges(base, p);
    let name = escape(config);
    let mut pair = |reference: &Path, candidate: &Path, slot: String| {
        pairs.push(Ssim2Pair {
            reference: reference.display().to_string(),
            candidate: candidate.display().to_string(),
            slot,
        });
    };
    let mut levels = vec![];
    for (i, level) in decoded.iter().enumerate().take(level_count(prep)).skip(1) {
        let (w, h) = prep.dims[i];
        let at = levels.len();
        let mut row = json!({"level": i});
        if refs.class == Class::Colour {
            let cand = rgb_of(level);
            let png = dir.join(format!("L{i}.png"));
            write_png(&png, &cand, w, h)?;
            let border = border_mask(w, h, BORDER_BAND);
            let (wrap, clamp) = (&refs.a_wrap[i - 1], &refs.a_clamp[i - 1]);
            let mse = mse_rgb(&cand, wrap, None);
            row["a"] = json!({"mse": mse, "psnr": psnr_db(mse), "ssim2": null,
                "border_psnr_wrap": psnr_db(mse_rgb(&cand, wrap, Some(&border))),
                "border_psnr_clamp": psnr_db(mse_rgb(&cand, clamp, Some(&border)))});
            if w.min(h) >= SSIM2_MIN {
                pair(
                    &refs.a_png[i - 1],
                    &png,
                    format!("/configs/{name}/levels/{at}/a/ssim2"),
                );
            }
            let (halo, texels) = level_halo(hdr.get(i), level, &refs.bounds[i - 1], w, h);
            let filt = effective_filter(prep, p);
            let overshoot = overshoot_share(base, (w, h), filt, p.mips.kaiser_width, ex, ey);
            row["c"] = json!({"overshoot_share": overshoot,
                "halo": halo, "halo_texels": texels});
        } else {
            let alpha: Vec<u8> = level.iter().map(|q| q[3]).collect();
            let (threshold, compare) = (p.alpha.threshold, p.alpha.compare);
            let signed = bilinear_coverage(&alpha, w, h, threshold, compare) - refs.coverage;
            let mask: Vec<bool> = alpha
                .iter()
                .map(|&a| crate::coverage::passes(a, threshold, compare))
                .collect();
            let tile = tile_error(
                &alpha,
                (w, h),
                &refs.base_alpha,
                (base.width, base.height),
                threshold,
                compare,
            );
            row["alpha"] = json!({"bilinear_error": signed, "bilinear_error_abs": signed.abs(),
                "iou": iou(&mask, &refs.masks[i - 1]), "tile_error": tile});
        }
        levels.push(row);
    }
    // The DDS's own UNORM/sRGB bit (the rebuild check made it equal the profile's, and a mismatch was skipped).
    let srgb = dds
        .format
        .as_format()
        .map_or(p.srgb_tag(), |(_, srgb)| srgb);
    let chain = if hdr.is_empty() {
        decoded_chain(&decoded, &prep.dims, srgb)
    } else {
        let clamped: Vec<Vec<[f64; 4]>> = hdr
            .iter_mut()
            .map(|l| std::mem::take(&mut l.clamped))
            .collect();
        decoded_chain_linear(&clamped, &prep.dims)
    };
    let mut views = vec![];
    for (k, view) in VIEWS.iter().enumerate() {
        let vr = &refs.views[k];
        let frames: Vec<Frame> = OFFSETS
            .iter()
            .map(|&o| render_candidate(&chain, view, o, refs.cutout))
            .collect();
        let codes = frame_codes(&frames[0]);
        let png = dir.join(format!("v{k}.png"));
        write_png(&png, &codes, vr.n, vr.n)?;
        pair(
            &vr.box_png,
            &png,
            format!("/configs/{name}/views/{k}/ssim2_box"),
        );
        pair(
            &vr.gauss_png,
            &png,
            format!("/configs/{name}/views/{k}/ssim2_gauss"),
        );
        views.push(
            json!({"view": k, "lod": view.lod(prep.dims.len()), "n": vr.n,
            "ssim2_box": null, "ssim2_gauss": null,
            "psnr_box": psnr_db(mse_rgb(&codes, &vr.box_codes, None)),
            "psnr_gauss": psnr_db(mse_rgb(&codes, &vr.gauss_codes, None)),
            "shimmer_excess": ffd(&frames) - vr.shimmer}),
        );
    }
    Ok((Value::Array(levels), Value::Array(views), clamped_counts))
}

// A job's `edges` row: what `mips.edge = auto` picks per axis on `mip0` under `p`'s sub-type and mesh clamp hint, whatever `p` sets, and
// the two seam ratios. A ratio is a number, or "inf" when only `d_in` is 0 (JSON has no infinity); one that cannot be
// measured (a 1-texel axis) is left out. Cost: the ratios read 4 columns and 4 rows of mip 0, once per texture; the
// picks reuse them.
pub(crate) fn edges_row(mip0: &Rgba32F, p: &Profile) -> Value {
    let ratio = |n: u32, along_x: bool| (n >= 2).then(|| seam_ratio(mip0, along_x));
    let (rx, ry) = (ratio(mip0.width, true), ratio(mip0.height, false));
    let (mu, mv) = p
        .edge_evidence
        .map_or((None, None), |e| (e.u_wrap, e.v_wrap));
    let pick = |n: u32, r: Option<f64>, mesh: Option<bool>| {
        if p.subtype == Subtype::LandscapeDiffuse {
            MipEdge::Wrap
        } else {
            auto_axis(n, mesh, || r.unwrap_or(0.0)).into()
        }
    };
    let mut row = json!({"x": pick(mip0.width, rx, mu), "y": pick(mip0.height, ry, mv)});
    for (key, r) in [("seam_ratio_x", rx), ("seam_ratio_y", ry)] {
        if let Some(r) = r {
            row[key] = if r.is_infinite() {
                json!("inf")
            } else {
                json!(r)
            };
        }
    }
    row
}

pub(crate) enum Entry {
    Kept(Value),
    Skipped(Value),
}

pub(crate) struct TextureOutcome {
    pub entry: Entry,
    // The configurations whose BC7 or BC6H rebuild check was skipped (manifest ISA differs from this run's).
    pub isa_skipped: Vec<String>,
    // The SSIMULACRA2 pairs of a kept texture.
    pub pairs: Vec<Ssim2Pair>,
}

/// A configuration's name, and its job with its manifest record: the job is `None` when the output has no plan,
/// the record is `None` when the manifest has none.
pub(crate) type Config<'a> = (&'a str, Option<(&'a ResolvedJob, Option<&'a Value>)>);

// A name is a folder under each texture's work folder and a key in the report: 1-32 characters of ASCII `a-z`, `0-9`,
// `_` and `-`, different from every other name and from `ref`. Nothing else folds to another name on a case-insensitive
// file system, so two candidates never share a folder.
pub(crate) fn validate_names(names: &[String]) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for n in names {
        let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-';
        if !(1..=32).contains(&n.len()) || !n.chars().all(plain) {
            return Err(format!(
                "configuration name {n:?} must be 1-32 characters of a-z, 0-9, _ and -"
            ));
        }
        if n == "ref" {
            return Err(format!(
                "configuration name {n:?} clashes with the reference folder"
            ));
        }
        if !seen.insert(n) {
            return Err(format!("configuration name {n:?} repeats another name"));
        }
    }
    Ok(())
}

// `configs` has the baseline first. `dir` is the texture's folder for PNGs. A configuration without a record has
// that as its reason; the others are still scored, so their reasons and ISA flags are kept.
pub(crate) fn score_texture(
    configs: &[Config],
    key: &str,
    class: &str,
    source: &str,
    dir: &Path,
) -> TextureOutcome {
    let names: Vec<String> = configs.iter().map(|(n, _)| (*n).to_owned()).collect();
    validate_names(&names).unwrap_or_else(|e| panic!("{e}"));
    let ref_dir = dir.join("ref");
    fs::create_dir_all(&ref_dir).unwrap();
    for (name, _) in configs {
        fs::create_dir_all(dir.join(name)).unwrap();
    }
    let mut mip0: Option<Rgba32F> = None;
    let mut edges = Value::Null;
    let mut refs: Option<Refs> = None;
    let mut dropped = false;
    let mut pairs = vec![];
    let mut scored: Vec<(JobScore, Option<Metrics>)> = vec![];
    for (idx, (name, entry)) in configs.iter().enumerate() {
        let Some((job, Some(record))) = entry else {
            // The job's subtype stays in the row when only the record is missing.
            let subtype = entry.map_or(Value::Null, |(job, _)| json!(job.profile.subtype));
            let row = json!({"output": key, "subtype": subtype, "why": "no manifest record"});
            scored.push((
                JobScore {
                    row,
                    isa_skipped: false,
                },
                None,
            ));
            dropped = true;
            continue;
        };
        let mut metrics = None;
        let score = score_record_with(job, key, record, prepare_job, |prep, dds, score| {
            if idx == 0 {
                mip0 = Some(prep.chain[0].clone());
                edges = edges_row(&prep.chain[0], &job.profile);
                refs = Some(build_refs(prep, &job.profile, &ref_dir)?);
            } else {
                // The comparison runs for every configuration that prepared, even after an earlier one failed.
                let Some(base0) = &mip0 else { return Ok(()) };
                if !same_mip0(&prep.chain[0], base0) {
                    score.row["why"] = json!("mip 0 differs");
                    return Ok(());
                }
                // Equal mip 0 does not make the chains or the alpha test alike, and the references hold both.
                if let Some(base) = &refs {
                    if prep.dims != base.dims {
                        score.row["why"] = json!("layout differs");
                        return Ok(());
                    }
                    let alpha = &job.profile.alpha;
                    if base.cutout.is_some_and(|c| {
                        (c.threshold, c.compare) != (alpha.threshold, alpha.compare)
                    }) {
                        score.row["why"] = json!("alpha settings differ");
                        return Ok(());
                    }
                }
                if dropped {
                    return Ok(());
                }
            }
            let Some(refs) = &refs else { return Ok(()) };
            metrics = Some(candidate_metrics(
                job,
                prep,
                dds,
                refs,
                name,
                &dir.join(name),
                &mut pairs,
            )?);
            Ok(())
        });
        dropped |= score.row.get("why").is_some();
        scored.push((score, metrics));
    }
    let mut why = BTreeMap::new();
    for ((name, _), (score, _)) in configs.iter().zip(&scored) {
        if let Some(reason) = score.row.get("why") {
            why.insert((*name).to_owned(), reason.clone());
        }
    }
    let isa_skipped: Vec<String> = configs
        .iter()
        .zip(&scored)
        .filter(|(_, (score, _))| score.isa_skipped)
        .map(|((name, _), _)| (*name).to_owned())
        .collect();
    let first = &scored[0].0.row;
    let (subtype, format) = (first["subtype"].clone(), first["format"].clone());
    if !why.is_empty() {
        return TextureOutcome {
            entry: Entry::Skipped(
                json!({"output": key, "subtype": subtype, "why": why, "isa_skipped": isa_skipped}),
            ),
            isa_skipped,
            pairs: vec![],
        };
    }
    let mut by_config = serde_json::Map::new();
    for ((name, _), (score, metrics)) in configs.iter().zip(scored) {
        let (levels, views, clamped) =
            metrics.expect("metrics ran for every configuration of a kept texture");
        let mut cfg = json!({"base": score.row, "isa_skipped": score.isa_skipped, "levels": levels, "views": views});
        if let Some(c) = clamped {
            cfg["hdr_clamped"] = c;
        }
        by_config.insert((*name).to_owned(), cfg);
    }
    TextureOutcome {
        entry: Entry::Kept(json!({"output": key, "subtype": subtype, "class": class,
            "source": source, "format": format, "edges": edges, "configs": by_config})),
        isa_skipped,
        pairs,
    }
}

// The report's `isa_skips`: counted over every scored texture, kept or skipped.
fn tally_isa(isa_skips: &mut BTreeMap<String, usize>, outcome: &TextureOutcome) {
    for name in &outcome.isa_skipped {
        *isa_skips.entry(name.clone()).or_default() += 1;
    }
}

// Writes each pair's score into its texture's row at the pair's slot; a pair without a score stays null.
fn apply_ssim2(
    jobs: &mut [Value],
    pairs: &[(usize, Ssim2Pair)],
    scores: &BTreeMap<(String, String), f64>,
) {
    for (job, p) in pairs {
        if let Some(score) = scores.get(&(p.reference.clone(), p.candidate.clone())) {
            *jobs[*job].pointer_mut(&p.slot).expect("ssim2 slot") = json!(score);
        }
    }
}

// Runs `ssim2 --pairs` on up to 8 chunks at once; returns the scores and the stderr lines.
fn run_ssim2(
    exe: &Path,
    pairs: &[(String, String)],
    work: &Path,
) -> (BTreeMap<(String, String), f64>, Vec<String>) {
    let mut scores = BTreeMap::new();
    let mut errors = vec![];
    if pairs.is_empty() {
        return (scores, errors);
    }
    let size = pairs.len().div_ceil(8);
    let outputs: Vec<_> = std::thread::scope(|s| {
        let runs: Vec<_> = pairs
            .chunks(size)
            .enumerate()
            .map(|(k, chunk)| {
                let list = work.join(format!("pairs-{k}.tsv"));
                let text: String = chunk.iter().map(|(a, b)| format!("{a}\t{b}\n")).collect();
                fs::write(&list, text).unwrap();
                s.spawn(move || {
                    std::process::Command::new(exe)
                        .arg("--pairs")
                        .arg(&list)
                        .output()
                })
            })
            .collect();
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    });
    for output in outputs {
        let output = output.unwrap_or_else(|e| panic!("cannot run {}: {e}", exe.display()));
        scores.extend(parse_ssim2(&String::from_utf8_lossy(&output.stdout)));
        errors.extend(
            String::from_utf8_lossy(&output.stderr)
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(str::to_owned),
        );
    }
    (scores, errors)
}

/// The (output key, class, source) of each entry of a corpus file: line 1 is the results header
/// (CODING_STANDARDS), the rest is JSON with `entries`.
pub(crate) fn read_corpus_entries(text: &str) -> Vec<(String, String, String)> {
    let body = text.split_once('\n').map_or("", |(_, rest)| rest);
    let corpus: Value = serde_json::from_str(body).unwrap();
    let field = |e: &Value, f: &str| {
        e[f].as_str()
            .unwrap_or_else(|| panic!("corpus entry {e} lacks {f}"))
            .to_owned()
    };
    corpus["entries"]
        .as_array()
        .expect("the corpus has entries")
        .iter()
        .map(|e| (field(e, "output"), field(e, "class"), field(e, "source")))
        .collect()
}

/// Splits a selection into its first use of each output key and a skipped row (reason "repeated output key") for
/// every later one: one DDS must count once, whatever the corpus file lists.
pub(crate) fn drop_repeated_keys(
    selection: Vec<(String, String, String)>,
) -> (Vec<(String, String, String)>, Vec<Value>) {
    let mut seen = std::collections::BTreeSet::new();
    let (mut first, mut repeats) = (vec![], vec![]);
    for entry in selection {
        if seen.contains(&entry.0) {
            repeats
                .push(json!({"output": entry.0, "why": "repeated output key", "isa_skipped": []}));
        } else {
            seen.insert(entry.0.clone());
            first.push(entry);
        }
    }
    (first, repeats)
}

#[test]
#[ignore = "needs converted output roots: SDC_MIPQ_INPUT, SDC_MIPQ_CONFIGS and SDC_MIPQ_REPORT"]
fn mip_quality_compare_on_a_corpus() {
    use std::{env, io::Write};
    let path = |name| PathBuf::from(env::var_os(name).unwrap_or_else(|| panic!("missing {name}")));
    let input = path("SDC_MIPQ_INPUT");
    let report = path("SDC_MIPQ_REPORT");
    let work = env::var_os("SDC_MIPQ_WORK").map_or_else(
        || PathBuf::from(format!("{}.work", report.display())),
        PathBuf::from,
    );
    let configs: Value =
        serde_json::from_slice(&fs::read(path("SDC_MIPQ_CONFIGS")).unwrap()).unwrap();
    let configs = configs
        .as_array()
        .expect("SDC_MIPQ_CONFIGS is a JSON array");
    let field = |c: &Value, f: &str| {
        c[f].as_str()
            .unwrap_or_else(|| panic!("config {c} lacks {f}"))
            .to_owned()
    };
    let names: Vec<String> = configs.iter().map(|c| field(c, "name")).collect();
    validate_names(&names).unwrap_or_else(|e| panic!("{e}"));
    let baseline = env::var("SDC_MIPQ_BASELINE").unwrap_or_else(|_| names[0].clone());
    let at = names
        .iter()
        .position(|n| *n == baseline)
        .unwrap_or_else(|| panic!("baseline {baseline} is not a configuration"));
    // The baseline first, then the others in file order.
    let order: Vec<usize> = std::iter::once(at)
        .chain((0..configs.len()).filter(|&i| i != at))
        .collect();
    let mut roots = vec![];
    for (pos, &i) in order.iter().enumerate() {
        let c = &configs[i];
        let plan = plan(&input, Path::new(&field(c, "out")), &field(c, "set"));
        let root = plan.request.output_root.clone();
        let records = Manifest::at(&root).read().unwrap();
        // An empty candidate manifest is that configuration's "no manifest record" on every texture.
        assert!(
            pos > 0 || !records.is_empty(),
            "no manifest records in {}",
            root.display()
        );
        let by_key: BTreeMap<String, ResolvedJob> = plan
            .jobs
            .iter()
            .map(|j| (output_key(&root, &j.output), j.clone()))
            .collect();
        roots.push((names[i].clone(), by_key, records));
    }
    // (key, class, source): the corpus file's entries, or every baseline job with a record.
    let selection: Vec<(String, String, String)> = match env::var_os("SDC_MIPQ_CORPUS_JSON") {
        Some(file) => read_corpus_entries(&fs::read_to_string(file).unwrap()),
        None => roots[0]
            .1
            .keys()
            .filter(|k| roots[0].2.contains_key(*k))
            .map(|k| (k.clone(), "all".to_owned(), String::new()))
            .collect(),
    };
    let (selection, repeats) = drop_repeated_keys(selection);
    fs::create_dir(&work).unwrap();
    // Every configuration has a count, 0 on a clean run.
    let mut isa_skips: BTreeMap<String, usize> = names.iter().map(|n| (n.clone(), 0)).collect();
    let (mut jobs, mut skipped) = (vec![], repeats);
    let mut all_pairs: Vec<(usize, Ssim2Pair)> = vec![];
    for (n, (key, class, source)) in selection.iter().enumerate() {
        let texture: Vec<Config> = roots
            .iter()
            .map(|(name, jobs, records)| {
                let entry = jobs
                    .get(key)
                    .map(|job| (job, records.get(key).map(|e| &e.raw)));
                (name.as_str(), entry)
            })
            .collect();
        let outcome = score_texture(&texture, key, class, source, &work.join(n.to_string()));
        tally_isa(&mut isa_skips, &outcome);
        match outcome.entry {
            Entry::Kept(row) => {
                all_pairs.extend(outcome.pairs.into_iter().map(|p| (jobs.len(), p)));
                jobs.push(row);
            }
            Entry::Skipped(entry) => skipped.push(entry),
        }
    }
    let (mut ssim2_errors, ssim2_run) = (vec![], env::var_os("SDC_SSIM2"));
    if let Some(exe) = &ssim2_run {
        let list: Vec<(String, String)> = all_pairs
            .iter()
            .map(|(_, p)| (p.reference.clone(), p.candidate.clone()))
            .collect();
        let (scores, errors) = run_ssim2(Path::new(exe), &list, &work);
        ssim2_errors = errors;
        apply_ssim2(&mut jobs, &all_pairs, &scores);
    }
    let header = json!({"commit": crate::manifest::engine_commit(), "input": input.display().to_string(),
        "isa": dispatched_isa(), "baseline": baseline,
        "ssim2": if ssim2_run.is_some() { "run" } else { "not run" },
        "configs": configs});
    let mut body = header.clone();
    body["jobs"] = Value::Array(jobs);
    body["skipped"] = Value::Array(skipped);
    body["isa_skips"] = json!(isa_skips);
    body["ssim2_errors"] = json!(ssim2_errors);
    let mut file = std::io::BufWriter::new(fs::File::create_new(&report).unwrap());
    serde_json::to_writer(&mut file, &header).unwrap();
    file.write_all(b"\n").unwrap();
    serde_json::to_writer_pretty(&mut file, &body).unwrap();
    file.flush().unwrap();
    eprintln!(
        "{} scored, {} skipped; {}",
        body["jobs"].as_array().unwrap().len(),
        body["skipped"].as_array().unwrap().len(),
        report.display()
    );
}

// ---- tests ----

use crate::api::{CancelToken, Engine};
use crate::manifest::ManifestEntry;
use crate::mip_quality::{fixture, named, reporter};

struct Roots {
    dir: tempfile::TempDir,
    names: Vec<String>,
    sets: Vec<String>,
    out: Vec<PathBuf>,
    jobs: Vec<Vec<ResolvedJob>>,
    records: Vec<BTreeMap<String, ManifestEntry>>,
}

const NAMES: [&str; 2] = ["box", "tent"];

// The fixture project converted in-process once per (name, override set).
fn convert(configs: &[(&str, &str)]) -> Roots {
    convert_project(
        |input| {
            crate::profile_fixture::write_project(input).unwrap();
        },
        configs,
    )
}

// The project `write` puts in a new input folder, converted in-process once per (name, override set).
fn convert_project(write: impl Fn(&Path), configs: &[(&str, &str)]) -> Roots {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in");
    write(&input);
    let mut roots = Roots {
        dir,
        names: vec![],
        sets: vec![],
        out: vec![],
        jobs: vec![],
        records: vec![],
    };
    for (name, sets) in configs {
        let out = roots.dir.path().join(name);
        let plan = plan(&input, &out, sets);
        roots.jobs.push(plan.jobs.clone());
        Engine::new()
            .unwrap()
            .run(plan, &reporter(), &CancelToken::default())
            .unwrap();
        roots.records.push(Manifest::at(&out).read().unwrap());
        roots.out.push(out);
        roots.names.push((*name).to_owned());
        roots.sets.push((*sets).to_owned());
    }
    roots
}

// The fixture project converted in-process under `mips.filter=box` and `mips.filter=tent`.
fn convert_two() -> Roots {
    convert(&[("box", "mips.filter=box"), ("tent", "mips.filter=tent")])
}

// Rewrites the manifest of `root`: `edit` changes a record in place and returns whether to keep it.
fn edit_manifest(root: &Path, edit: impl Fn(&mut Value) -> bool) {
    let path = Manifest::at(root).path().to_owned();
    let text = fs::read_to_string(&path).unwrap();
    let mut out = String::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let mut record: Value = serde_json::from_str(line).unwrap();
        if edit(&mut record) {
            out += &serde_json::to_string(&record).unwrap();
            out.push('\n');
        }
    }
    fs::write(&path, out).unwrap();
}

impl Roots {
    fn job(&self, i: usize, file: &str) -> &ResolvedJob {
        named(&self.jobs[i], file)
    }
    fn key(&self, file: &str) -> String {
        output_key(&self.out[0], &self.job(0, file).output)
    }
    fn config(&self, i: usize, file: &str) -> Config<'_> {
        let record = &self.records[i][&self.key(file)].raw;
        (&self.names[i], Some((self.job(i, file), Some(record))))
    }
    fn configs(&self, file: &str) -> Vec<Config<'_>> {
        (0..self.names.len())
            .map(|i| self.config(i, file))
            .collect()
    }
    fn bc7_job(&self) -> &'static str {
        let job = self.job(0, "plain.dds");
        assert_eq!(
            job.profile.format,
            Format::Bc7,
            "the ISA tests need a BC7 job"
        );
        "plain.dds"
    }
}

fn kept(outcome: &TextureOutcome) -> &Value {
    match &outcome.entry {
        Entry::Kept(row) => row,
        Entry::Skipped(entry) => panic!("skipped: {entry}"),
    }
}

fn skipped(outcome: &TextureOutcome) -> &Value {
    match &outcome.entry {
        Entry::Skipped(entry) => entry,
        Entry::Kept(row) => panic!("kept: {row}"),
    }
}

#[test]
fn parse_ssim2_reads_scores_and_ignores_other_lines() {
    let scores = parse_ssim2("a.png\tb.png\t91.2500\nnoise\nc.png\td.png\t-3.1000\n");
    assert_eq!(scores.len(), 2);
    assert_eq!(scores[&("a.png".to_owned(), "b.png".to_owned())], 91.25);
    assert_eq!(scores[&("c.png".to_owned(), "d.png".to_owned())], -3.1);
}

#[test]
fn a_polyphase_down_resize_changes_mip_0() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in");
    crate::profile_fixture::write_project(&input).unwrap();
    let prep = |sets: &str, file: &str| {
        let plan = plan(&input, &dir.path().join("out"), sets);
        prepare_job(named(&plan.jobs, file)).unwrap()
    };
    let (box_, tent) = ("mips.filter=box", "mips.filter=tent");
    let resized = |f: &str| format!("{f};resize=half;resize_floor=32");
    // (a) no resize: mip 0 is the source whatever the filter.
    let (a, b) = (prep(box_, "crate.dds"), prep(tent, "crate.dds"));
    assert_eq!((a.chain[0].width, a.chain[0].height), (64, 64));
    assert!(same_mip0(&a.chain[0], &b.chain[0]));
    // (b) a halving resize runs area_resample for box and the polyphase down path for tent.
    let (a, b) = (
        prep(&resized(box_), "crate.dds"),
        prep(&resized(tent), "crate.dds"),
    );
    for p in [&a, &b] {
        assert_eq!((p.chain[0].width, p.chain[0].height), (32, 32));
    }
    assert!(!same_mip0(&a.chain[0], &b.chain[0]));
    // (c) wide: 31x20 is made 32x16 without any resize setting, and y shrinks through the filter.
    let (a, b) = (prep(box_, "wide.dds"), prep(tent, "wide.dds"));
    for p in [&a, &b] {
        assert_eq!((p.chain[0].width, p.chain[0].height), (32, 16));
    }
    assert!(!same_mip0(&a.chain[0], &b.chain[0]));
}

/// The 8x8 step of `mips::tests::narrow_flat_and_flat_inside_axes` (columns 0 to 3 at 0, 4 to 7 at 1): d_in is 0 and
/// d_seam 1 across, so the ratio is infinite and is written "inf"; down, both are 0 and the ratio is the number 0. The
/// decision is what `auto` picks under a profile set to `wrap`. A 1-texel axis has no ratio.
#[test]
fn an_infinite_seam_ratio_is_written_as_inf() {
    let mut step = Rgba32F::new(8, 8, [0.0, 0.0, 0.0, 1.0]);
    for (i, px) in step.px.iter_mut().enumerate() {
        let v = if i % 8 < 4 { 0.0 } else { 1.0 };
        px[..3].copy_from_slice(&[v; 3]);
    }
    let p = crate::presets::PresetRegistry::builtin()
        .unwrap()
        .profile("cs-quality", Target::Cs, Subtype::Diffuse)
        .unwrap();
    assert_eq!(p.mips.edge, MipEdge::Wrap);
    assert_eq!(
        edges_row(&step, &p),
        json!({"x": "clamp", "y": "wrap", "seam_ratio_x": "inf", "seam_ratio_y": 0.0})
    );
    let column = Rgba32F::new(1, 8, [0.5, 0.5, 0.5, 1.0]);
    assert_eq!(
        edges_row(&column, &p),
        json!({"x": "wrap", "y": "wrap", "seam_ratio_y": 0.0})
    );
}

#[test]
fn same_mip0_compares_bits_and_size() {
    let a = Rgba32F::new(2, 1, [0.5; 4]);
    let mut b = a.clone();
    assert!(same_mip0(&a, &b));
    b.px[1][2] = f32::from_bits(0.5f32.to_bits() + 1);
    assert!(!same_mip0(&a, &b));
    assert!(!same_mip0(&a, &Rgba32F::new(1, 2, [0.5; 4])));
    // +0.0 and -0.0 are equal as floats and differ in bits.
    let (zero, negative) = (Rgba32F::new(1, 1, [0.0; 4]), Rgba32F::new(1, 1, [-0.0; 4]));
    assert!(zero.px[0][0] == negative.px[0][0]);
    assert!(!same_mip0(&zero, &negative));
    assert!(same_mip0(&negative, &negative.clone()));
}

#[test]
fn score_record_with_runs_then_once_with_live_data() {
    let (dir, jobs) = fixture(true);
    let out = dir.path().join("out");
    let job = named(&jobs, "plain.dds");
    let key = output_key(&out, &job.output);
    let record = Manifest::at(&out).read().unwrap()[&key].raw.clone();
    let (prepared, ran) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
    let seen = std::cell::Cell::new(((0, 0), 0));
    let score = score_record_with(
        job,
        &key,
        &record,
        |j: &ResolvedJob| {
            prepared.set(prepared.get() + 1);
            prepare_job(j)
        },
        |prep, dds, _| {
            ran.set(ran.get() + 1);
            seen.set((
                (prep.chain[0].width, prep.chain[0].height),
                dds.levels.len(),
            ));
            Ok(())
        },
    );
    assert!(score.row.get("why").is_none(), "{}", score.row);
    assert_eq!((prepared.get(), ran.get()), (1, 1));
    let (dims, levels) = seen.get();
    assert_eq!(dims, (64, 64));
    assert_eq!(json!(levels), record["validation"]["levels"]);
    // A missing DDS stops before `prepare` and `then`.
    let mut missing = job.clone();
    missing.output = dir.path().join("absent.dds");
    let ran = std::cell::Cell::new(false);
    let score = score_record_with(
        &missing,
        &key,
        &record,
        prepare_job,
        |_: &Prepared, _: &DdsFile, _: &mut JobScore| {
            ran.set(true);
            Ok(())
        },
    );
    assert_eq!(score.row["why"], "read failed");
    assert!(!ran.get());
    // `then` failing is recorded like any scoring failure.
    let score = score_record_with(job, &key, &record, prepare_job, |_, _, _| {
        Err(("then failed", "detail".into()))
    });
    assert_eq!(score.row["why"], "then failed");
}

#[test]
fn an_isa_mismatch_is_flagged_in_the_row() {
    let r = convert_two();
    let file = r.bc7_job();
    let key = r.key(file);
    let mut bogus = r.records[1][&key].raw.clone();
    bogus["isa"] = json!("bogus");
    let (box_job, tent_job) = (r.job(0, file), r.job(1, file));
    let configs = [
        ("box", Some((box_job, Some(&r.records[0][&key].raw)))),
        ("tent", Some((tent_job, Some(&bogus)))),
    ];
    let work = tempfile::tempdir().unwrap();
    let outcome = score_texture(&configs, &key, "all", "", work.path());
    let row = kept(&outcome);
    assert_eq!(row["configs"]["tent"]["isa_skipped"], true);
    assert_eq!(row["configs"]["box"]["isa_skipped"], false);
    assert_eq!(outcome.isa_skipped, ["tent"]);
}

#[test]
fn an_isa_skip_is_counted_even_when_the_texture_is_dropped() {
    let r = convert_two();
    let file = r.bc7_job();
    let key = r.key(file);
    let mut bogus = r.records[1][&key].raw.clone();
    bogus["isa"] = json!("bogus");
    fs::remove_file(&r.job(0, file).output).unwrap();
    let configs = [
        ("box", Some((r.job(0, file), Some(&r.records[0][&key].raw)))),
        ("tent", Some((r.job(1, file), Some(&bogus)))),
    ];
    let work = tempfile::tempdir().unwrap();
    let outcome = score_texture(&configs, &key, "all", "", work.path());
    let entry = skipped(&outcome);
    assert_eq!(entry["why"], json!({"box": "read failed"}));
    assert_eq!(entry["isa_skipped"], json!(["tent"]));
    let mut isa_skips = BTreeMap::new();
    tally_isa(&mut isa_skips, &outcome);
    assert_eq!(isa_skips, BTreeMap::from([("tent".to_owned(), 1)]));
    assert!(outcome.pairs.is_empty());
}

#[test]
fn a_texture_one_configuration_cannot_score_is_skipped_in_all() {
    let r = convert_two();
    fs::remove_file(&r.job(1, "crate.dds").output).unwrap();
    let work = tempfile::tempdir().unwrap();
    let outcome = score_texture(
        &r.configs("crate.dds"),
        &r.key("crate.dds"),
        "all",
        "",
        work.path(),
    );
    assert_eq!(skipped(&outcome)["why"], json!({"tent": "read failed"}));
}

#[test]
fn every_configurations_own_reason_is_recorded() {
    // MQ-C2: the baseline scores, the second configuration has no DDS and the third has another mip 0.
    let r = convert_two();
    let key = r.key("wide.dds");
    let mut gone = r.job(0, "wide.dds").clone();
    gone.output = r.dir.path().join("absent.dds");
    let configs = [
        (
            "box",
            Some((r.job(0, "wide.dds"), Some(&r.records[0][&key].raw))),
        ),
        ("gone", Some((&gone, Some(&r.records[0][&key].raw)))),
        (
            "tent",
            Some((r.job(1, "wide.dds"), Some(&r.records[1][&key].raw))),
        ),
    ];
    let work = tempfile::tempdir().unwrap();
    let outcome = score_texture(&configs, &key, "all", "", work.path());
    assert_eq!(
        skipped(&outcome)["why"],
        json!({"gone": "read failed", "tent": "mip 0 differs"})
    );
}

#[test]
fn reference_pngs_are_written_once_per_texture() {
    let r = convert_two();
    let key = r.key("crate.dds");
    let all = r.configs("crate.dds");
    let count = |n: usize| {
        let work = tempfile::tempdir().unwrap();
        let outcome = score_texture(&all[..n], &key, "all", "", work.path());
        kept(&outcome);
        let mut dirs: Vec<String> = fs::read_dir(work.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        dirs.sort();
        (dirs, fs::read_dir(work.path().join("ref")).unwrap().count())
    };
    let (one_dirs, one_files) = count(1);
    let (two_dirs, two_files) = count(2);
    assert_eq!(one_dirs, ["box", "ref"]);
    assert_eq!(two_dirs, ["box", "ref", "tent"]);
    assert_eq!(one_files, two_files);
    // Four A levels and a box and a Gaussian frame for each of the four views.
    assert_eq!(two_files, 4 + 4 * 2);
}

#[test]
fn ssim2_scores_an_identical_pair_as_100() {
    let Some(exe) = std::env::var_os("SDC_SSIM2") else {
        eprintln!("skipped: SDC_SSIM2 is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let codes: Vec<[u8; 3]> = (0..256u32)
        .map(|i| [(i * 7) as u8, (i * 3) as u8, i as u8])
        .collect();
    let (a, b) = (dir.path().join("a.png"), dir.path().join("b.png"));
    write_png(&a, &codes, 16, 16).unwrap();
    write_png(&b, &codes, 16, 16).unwrap();
    let pair = (a.display().to_string(), b.display().to_string());
    let (scores, errors) = run_ssim2(Path::new(&exe), std::slice::from_ref(&pair), dir.path());
    assert!(errors.is_empty(), "{errors:?}");
    assert!((scores[&pair] - 100.0).abs() < 0.01, "{scores:?}");
}

// The ignored scorer run as a child process over the converted roots, with `names` as the configuration names;
// returns the process output and the report's path.
fn run_child(
    r: &Roots,
    names: &[&str],
    ssim2: Option<&std::ffi::OsStr>,
) -> (std::process::Output, PathBuf) {
    run_child_on(r, names, ssim2, None)
}

// `run_child` with the texture list of a corpus file (`SDC_MIPQ_CORPUS_JSON`) when one is given.
fn run_child_on(
    r: &Roots,
    names: &[&str],
    ssim2: Option<&std::ffi::OsStr>,
    corpus: Option<&Path>,
) -> (std::process::Output, PathBuf) {
    let input = r.dir.path().join("in");
    let configs = r.dir.path().join("configs.json");
    let report = r.dir.path().join("report.json");
    let appdata = r.dir.path().join("appdata");
    fs::create_dir(&appdata).unwrap();
    let list: Vec<Value> = names
        .iter()
        .enumerate()
        .map(|(i, n)| json!({"name": n, "set": r.sets[i], "out": r.out[i]}))
        .collect();
    fs::write(&configs, serde_json::to_vec(&list).unwrap()).unwrap();
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "mip_compare::mip_quality_compare_on_a_corpus",
            "--ignored",
            "--nocapture",
        ])
        .env("SDC_MIPQ_INPUT", &input)
        .env("SDC_MIPQ_CONFIGS", &configs)
        .env("SDC_MIPQ_REPORT", &report)
        .env("APPDATA", &appdata)
        .env_remove("SDC_MIPQ_WORK")
        .env_remove("SDC_MIPQ_BASELINE");
    match corpus {
        Some(file) => command.env("SDC_MIPQ_CORPUS_JSON", file),
        None => command.env_remove("SDC_MIPQ_CORPUS_JSON"),
    };
    match ssim2 {
        Some(exe) => command.env("SDC_SSIM2", exe),
        None => command.env_remove("SDC_SSIM2"),
    };
    (command.output().unwrap(), report)
}

// `run_child` over the roots' own names, which must succeed; returns the parsed report.
fn run_compare(r: &Roots, ssim2: Option<&std::ffi::OsStr>) -> Value {
    run_compare_on(r, ssim2, None)
}

fn run_compare_on(r: &Roots, ssim2: Option<&std::ffi::OsStr>, corpus: Option<&Path>) -> Value {
    let names: Vec<&str> = r.names.iter().map(String::as_str).collect();
    let (run, report) = run_child_on(r, &names, ssim2, corpus);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let text = fs::read_to_string(&report).unwrap();
    let (first, rest) = text.split_once('\n').unwrap();
    let header: Value = serde_json::from_str(first).unwrap();
    assert!(header["commit"].is_string() && header["input"].is_string());
    let body: Value = serde_json::from_str(rest).unwrap();
    assert_eq!(body["commit"], header["commit"]);
    body
}

#[test]
fn ssim2_scores_reach_the_report_when_the_exe_is_set() {
    let Some(exe) = std::env::var_os("SDC_SSIM2") else {
        eprintln!("skipped: SDC_SSIM2 is not set");
        return;
    };
    let body = run_compare(&convert_two(), Some(&exe));
    assert_eq!(body["ssim2"], "run");
    assert_eq!(body["ssim2_errors"], json!([]));
    let jobs = body["jobs"].as_array().unwrap();
    let krate = jobs
        .iter()
        .find(|j| j["output"].as_str().unwrap().ends_with("crate.dds"))
        .unwrap();
    for name in NAMES {
        let cfg = &krate["configs"][name];
        for lv in cfg["levels"].as_array().unwrap() {
            // Levels 1 to 4 are 32, 16, 8 and 4 texels wide; SSIMULACRA2 needs 8x8.
            let w = 64u32 >> lv["level"].as_u64().unwrap();
            assert_eq!(lv["a"]["ssim2"].is_number(), w >= 8, "{lv}");
        }
        for v in cfg["views"].as_array().unwrap() {
            assert!(
                v["ssim2_box"].is_number() && v["ssim2_gauss"].is_number(),
                "{v}"
            );
        }
    }
}

#[test]
fn compare_scores_two_configurations_on_the_fixture() {
    let r = convert_two();
    let body = run_compare(&r, None);
    assert_eq!(body["baseline"], "box");
    assert_eq!(body["ssim2"], "not run");
    let (jobs, skipped) = (
        body["jobs"].as_array().unwrap(),
        body["skipped"].as_array().unwrap(),
    );
    let find = |rows: &'_ [Value], file: &str| {
        rows.iter()
            .find(|row| row["output"].as_str().unwrap().ends_with(file))
            .cloned()
    };
    let scored = |file: &str| {
        find(jobs, file).unwrap_or_else(|| panic!("{file} is not scored: {skipped:?}"))
    };

    let krate = scored("crate.dds");
    // Note LX5: every kept job carries what `auto` would pick, with both ratios (crate is 64x64).
    let edges = &krate["edges"];
    assert!(edges["x"].is_string() && edges["y"].is_string(), "{edges}");
    assert!(
        !edges["seam_ratio_x"].is_null() && !edges["seam_ratio_y"].is_null(),
        "{edges}"
    );
    for name in NAMES {
        let cfg = &krate["configs"][name];
        let levels = cfg["levels"].as_array().unwrap();
        assert_eq!(levels.len(), 4);
        for (i, lv) in levels.iter().enumerate() {
            assert_eq!(lv["level"], i + 1);
            assert!(
                lv["a"]["psnr"].is_number() && lv["a"]["ssim2"].is_null(),
                "{lv}"
            );
            assert!(lv["c"]["halo"].is_number());
            assert!(lv.get("alpha").is_none());
        }
        let views = cfg["views"].as_array().unwrap();
        assert_eq!(views.len(), 4);
        assert!(views
            .iter()
            .all(|v| v["psnr_box"].is_number() && v["ssim2_box"].is_null()));
        assert_eq!(views[0]["n"], 26);
    }
    assert_eq!(
        krate["configs"]["tent"]["levels"][0]["c"]["overshoot_share"],
        0.0
    );

    let wide = find(skipped, "wide.dds").expect("wide is skipped");
    assert_eq!(wide["why"], json!({"tent": "mip 0 differs"}));
    assert!(find(jobs, "wide.dds").is_none());

    let leaf = scored("leaf.dds");
    for name in NAMES {
        let levels = leaf["configs"][name]["levels"].as_array().unwrap();
        assert!(!levels.is_empty());
        for lv in levels {
            let iou = lv["alpha"]["iou"].as_f64().unwrap();
            assert!((0.0..=1.0).contains(&iou));
            assert!(lv.get("a").is_none() && lv.get("c").is_none());
        }
        assert_eq!(leaf["configs"][name]["views"].as_array().unwrap().len(), 4);
    }

    let plain = scored("plain.dds");
    assert!(plain["configs"]["box"].is_object() && plain["configs"]["tent"].is_object());
    for file in ["glass.dds", "keep_n.dds"] {
        for name in NAMES {
            let cfg = &scored(file)["configs"][name];
            assert!(cfg["base"].is_object());
            assert_eq!(cfg["levels"], json!([]));
            assert_eq!(cfg["views"], json!([]));
        }
    }
    let lamp = find(skipped, "lamp_g.dds").expect("lamp_g is skipped");
    assert_eq!(lamp["why"], json!({"box": "hdr", "tent": "hdr"}));
    for entry in skipped {
        let why = entry["why"].as_object().unwrap();
        assert!(why.values().all(|w| w != "rebuild mismatch"), "{entry}");
    }
    // A clean run counts 0 for every configuration.
    assert_eq!(body["isa_skips"], json!({"box": 0, "tent": 0}));
}

fn entry_of<'a>(body: &'a Value, list: &str, file: &str) -> &'a Value {
    body[list]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["output"].as_str().unwrap().ends_with(file))
        .unwrap_or_else(|| panic!("{file} is not in {list}: {body}"))
}

#[test]
fn a_missing_record_keeps_the_other_configurations_reasons_and_isa_flags() {
    // box (baseline), tent without the record of the BC7 texture, and a box copy with an ISA mismatch on it.
    let r = convert(&[
        ("box", "mips.filter=box"),
        ("tent", "mips.filter=tent"),
        ("again", "mips.filter=box"),
    ]);
    let file = r.bc7_job();
    let key = r.key(file);
    edit_manifest(&r.out[1], |v| v["output"] != json!(key));
    edit_manifest(&r.out[2], |v| {
        if v["output"] == json!(key) {
            v["isa"] = json!("bogus");
        }
        true
    });
    let body = run_compare(&r, None);
    let entry = entry_of(&body, "skipped", file);
    assert_eq!(entry["why"], json!({"tent": "no manifest record"}));
    assert_eq!(entry["isa_skipped"], json!(["again"]));
    assert_eq!(entry["subtype"], json!(r.job(0, file).profile.subtype));
    assert_eq!(body["isa_skips"], json!({"box": 0, "tent": 0, "again": 1}));
}

#[test]
fn a_missing_record_on_the_baseline_still_scores_the_others() {
    let r = convert_two();
    let file = r.bc7_job();
    let key = r.key(file);
    edit_manifest(&r.out[0], |v| v["output"] != json!(key));
    let mut bogus = r.records[1][&key].raw.clone();
    bogus["isa"] = json!("bogus");
    let configs = [
        ("box", Some((r.job(0, file), None))),
        ("tent", Some((r.job(1, file), Some(&bogus)))),
    ];
    let work = tempfile::tempdir().unwrap();
    let outcome = score_texture(&configs, &key, "all", "", work.path());
    let entry = skipped(&outcome);
    assert_eq!(entry["why"], json!({"box": "no manifest record"}));
    assert_eq!(entry["subtype"], json!(r.job(0, file).profile.subtype));
    assert_eq!(entry["isa_skipped"], json!(["tent"]));
}

#[test]
fn a_baseline_without_a_job_has_no_subtype_in_the_row() {
    let r = convert_two();
    let file = r.bc7_job();
    let key = r.key(file);
    let configs = [("box", None), ("tent", Some((r.job(1, file), None)))];
    let work = tempfile::tempdir().unwrap();
    let outcome = score_texture(&configs, &key, "all", "", work.path());
    let entry = skipped(&outcome);
    assert_eq!(
        entry["why"],
        json!({"box": "no manifest record", "tent": "no manifest record"})
    );
    assert_eq!(entry["subtype"], json!(null));
}

#[test]
fn a_baseline_record_missing_from_the_report_keeps_the_job_s_subtype() {
    // The harness, not just `score_texture`: the corpus file names the texture, the baseline has its job but no record.
    let r = convert_two();
    let file = r.bc7_job();
    let key = r.key(file);
    edit_manifest(&r.out[0], |v| v["output"] != json!(key));
    let list = r.dir.path().join("corpus.json");
    let entry = json!({"output": key, "class": "all", "source": ""});
    fs::write(&list, format!("{{}}\n{}", json!({"entries": [entry]}))).unwrap();
    let body = run_compare_on(&r, None, Some(&list));
    let entry = entry_of(&body, "skipped", file);
    assert_eq!(entry["why"], json!({"box": "no manifest record"}));
    assert_eq!(entry["subtype"], json!(r.job(0, file).profile.subtype));
}

#[test]
fn an_empty_candidate_manifest_is_each_texture_s_reason_not_a_stop() {
    let r = convert_two();
    fs::remove_file(Manifest::at(&r.out[1]).path()).unwrap();
    let body = run_compare(&r, None);
    assert!(body["jobs"].as_array().unwrap().is_empty());
    let skipped = body["skipped"].as_array().unwrap();
    assert!(!skipped.is_empty());
    for entry in skipped {
        assert_eq!(entry["why"]["tent"], "no manifest record", "{entry}");
    }
    assert_eq!(body["isa_skips"], json!({"box": 0, "tent": 0}));
}

#[test]
fn unusable_configuration_names_are_rejected() {
    let bad = |names: &[&str]| {
        let names: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
        validate_names(&names).expect_err(&format!("{names:?} was accepted"))
    };
    assert!(validate_names(&["box".to_owned(), "tent".to_owned()]).is_ok());
    bad(&["/abs"]);
    bad(&["C:\\abs"]);
    bad(&["C:"]);
    bad(&[".."]);
    bad(&["."]);
    bad(&["a/b"]);
    bad(&["a\\b"]);
    bad(&[""]);
    bad(&["box", "box"]);
    bad(&["ref"]);
    // ASCII lower case, digits, `_` and `-` only, so no Unicode case alias can share a folder on NTFS.
    bad(&["Box"]);
    bad(&["Ref"]);
    bad(&["\u{3c3}"]);
    bad(&["\u{3c2}"]);
    bad(&["\u{3a3}"]);
    bad(&["caf\u{e9}"]);
    bad(&["a b"]);
    bad(&["a.b"]);
    bad(&[&"a".repeat(33)]);
    assert!(validate_names(&["a".repeat(32), "a_b-9".to_owned()]).is_ok());
}

#[test]
fn bad_names_stop_the_run_before_any_folder_exists() {
    let r = convert_two();
    let (run, report) = run_child(&r, &["box", "box"], None);
    assert!(!run.status.success());
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(stderr.contains("repeats another name"), "{stderr}");
    assert!(!report.exists());
    assert!(!PathBuf::from(format!("{}.work", report.display())).exists());
}

#[test]
fn a_candidate_with_another_chain_layout_is_skipped_in_either_order() {
    // Equal mip 0, two levels against the full chain.
    let r = convert(&[
        ("short", "mips.filter=box;mips.levels=2"),
        ("full", "mips.filter=box"),
    ]);
    for file in ["crate.dds", "leaf.dds"] {
        let key = r.key(file);
        let (short, full) = (r.config(0, file), r.config(1, file));
        assert_ne!(
            r.job(0, file).profile.mips.levels,
            r.job(1, file).profile.mips.levels
        );
        let work = tempfile::tempdir().unwrap();
        let outcome = score_texture(&[short, full], &key, "all", "", work.path());
        assert_eq!(
            skipped(&outcome)["why"],
            json!({"full": "layout differs"}),
            "{file}"
        );
        let (short, full) = (r.config(0, file), r.config(1, file));
        let work = tempfile::tempdir().unwrap();
        let outcome = score_texture(&[full, short], &key, "all", "", work.path());
        assert_eq!(
            skipped(&outcome)["why"],
            json!({"short": "layout differs"}),
            "{file}"
        );
    }
}

#[test]
fn a_repeated_output_key_is_skipped_and_counted() {
    let row = |key: &str, class: &str| (key.to_owned(), class.to_owned(), String::new());
    let (first, skipped) = drop_repeated_keys(vec![
        row("a.dds", "x"),
        row("b.dds", "x"),
        row("a.dds", "y"),
        row("a.dds", "x"),
    ]);
    assert_eq!(first, [row("a.dds", "x"), row("b.dds", "x")]);
    assert_eq!(skipped.len(), 2);
    for s in &skipped {
        assert_eq!(s["output"], "a.dds");
        assert_eq!(s["why"], "repeated output key");
    }
}

// A texture pinned to `mips.levels = none` has one level: no filter ran, so it must give no A level and no B view
// (every filter would render the same mip 0 and tie).
#[test]
fn a_chain_of_one_level_scores_no_levels_and_no_views() {
    let r = convert(&[
        ("box", "mips.filter=box;mips.levels=none"),
        ("tent", "mips.filter=tent;mips.levels=none"),
    ]);
    for file in ["crate.dds", "leaf.dds"] {
        let work = tempfile::tempdir().unwrap();
        let outcome = score_texture(&r.configs(file), &r.key(file), "all", "", work.path());
        let row = kept(&outcome);
        for name in ["box", "tent"] {
            let cfg = &row["configs"][name];
            assert_eq!(cfg["levels"], json!([]), "{file} {name}");
            assert_eq!(cfg["views"], json!([]), "{file} {name}");
        }
        assert!(outcome.pairs.is_empty(), "{file}");
    }
}

#[test]
fn a_cutout_candidate_with_another_alpha_test_is_skipped() {
    let r = convert(&[
        ("a", "mips.filter=box"),
        ("threshold", "mips.filter=box;alpha.threshold=100"),
        ("compare", "mips.filter=box;alpha.compare=ge"),
        ("same", "mips.filter=box"),
    ]);
    let alpha = |i| r.job(i, "leaf.dds").profile.alpha.clone();
    assert_ne!(alpha(0).threshold, alpha(1).threshold);
    assert_ne!(alpha(0).compare, alpha(2).compare);
    let work = tempfile::tempdir().unwrap();
    let outcome = score_texture(
        &r.configs("leaf.dds"),
        &r.key("leaf.dds"),
        "all",
        "",
        work.path(),
    );
    assert_eq!(
        skipped(&outcome)["why"],
        json!({"threshold": "alpha settings differ", "compare": "alpha settings differ"})
    );
    // The settings do not matter to a colour texture, which has no cutout.
    let work = tempfile::tempdir().unwrap();
    kept(&score_texture(
        &r.configs("crate.dds"),
        &r.key("crate.dds"),
        "all",
        "",
        work.path(),
    ));
}

#[test]
fn ssim2_scores_land_at_their_own_destination() {
    let r = convert_two();
    let work = tempfile::tempdir().unwrap();
    let outcome = score_texture(
        &r.configs("crate.dds"),
        &r.key("crate.dds"),
        "all",
        "",
        work.path(),
    );
    let mut row = kept(&outcome).clone();
    // A score that depends on which reference the pair has, so a swapped destination shows.
    let score = |p: &Ssim2Pair| {
        let name = Path::new(&p.reference)
            .file_name()
            .unwrap()
            .to_str()
            .unwrap();
        match name {
            n if n.ends_with("_box.png") => 70.0,
            n if n.ends_with("_gauss.png") => 80.0,
            n => {
                10.0 * n
                    .trim_start_matches("a_wrap_L")
                    .trim_end_matches(".png")
                    .parse::<f64>()
                    .unwrap()
            }
        }
    };
    let pairs: Vec<(usize, Ssim2Pair)> = outcome.pairs.into_iter().map(|p| (0, p)).collect();
    let scores: BTreeMap<_, _> = pairs
        .iter()
        .map(|(_, p)| ((p.reference.clone(), p.candidate.clone()), score(p)))
        .collect();
    let mut jobs = [std::mem::take(&mut row)];
    apply_ssim2(&mut jobs, &pairs, &scores);
    for name in NAMES {
        let cfg = &jobs[0]["configs"][name];
        for v in cfg["views"].as_array().unwrap() {
            assert_eq!(v["ssim2_box"], 70.0, "{v}");
            assert_eq!(v["ssim2_gauss"], 80.0, "{v}");
        }
        for lv in cfg["levels"].as_array().unwrap() {
            let level = lv["level"].as_f64().unwrap();
            let want = if level >= 1.0 && 64.0 / 2f64.powf(level) >= 8.0 {
                json!(10.0 * level)
            } else {
                json!(null)
            };
            assert_eq!(lv["a"]["ssim2"], want, "{lv}");
        }
    }
}

/// Note LX8: the emitted overshoot share reruns the resampler at each configuration's own `mips.kaiser_width`. A
/// 32x8 opaque Kaiser diffuse, black with green from column 16 (wrapped, so two steps), at level 1 (16x4): 16 of 64
/// texels overshoot at width 3 and 32 at width 6 (plan review values). Catches a scorer that assumes width 3.
#[test]
fn overshoot_share_reads_each_configuration_s_kaiser_width() {
    let write = |input: &Path| {
        let png = input.join("textures/clutter/step.png");
        fs::create_dir_all(png.parent().unwrap()).unwrap();
        let toml = "[files.\"textures/clutter/step.png\"]\nsubtype = \"diffuse\"\nmips.filter = \"kaiser\"\n";
        fs::write(input.join("sdc.toml"), toml).unwrap();
        let step = |x: u32| if x < 16 { 0 } else { 255 };
        image::RgbImage::from_fn(32, 8, |x, _| image::Rgb([0, step(x), 0]))
            .save(&png)
            .unwrap();
    };
    let r = convert_project(
        write,
        &[("w3", "mips.kaiser_width=3"), ("w6", "mips.kaiser_width=6")],
    );
    for (i, width) in [3u8, 6].into_iter().enumerate() {
        let p = &r.job(i, "step.dds").profile;
        assert_eq!(
            (p.mips.filter, p.mips.kaiser_width),
            (MipFilter::Kaiser, width)
        );
    }
    let work = tempfile::tempdir().unwrap();
    let outcome = score_texture(
        &r.configs("step.dds"),
        &r.key("step.dds"),
        "all",
        "",
        work.path(),
    );
    let row = kept(&outcome);
    let share = |name: &str| row["configs"][name]["levels"][0]["c"]["overshoot_share"].as_f64();
    assert_eq!(share("w3"), Some(16.0 / 64.0), "{row}");
    assert_eq!(share("w6"), Some(32.0 / 64.0), "{row}");
}

#[test]
fn cutout_iou_matches_a_hand_computed_value() {
    // leaf.png is an opaque disc (centre (31.5, 30.5), radius 21) on a transparent field, 64x64. Level i's
    // reference mask is true where at least half of the 2^i x 2^i block of mip-0 texels is inside; the
    // candidate's mask is read from the stored level.
    let r = convert_two();
    let (job, key) = (r.job(0, "leaf.dds"), r.key("leaf.dds"));
    let work = tempfile::tempdir().unwrap();
    let outcome = score_texture(&r.configs("leaf.dds"), &key, "all", "", work.path());
    let row = kept(&outcome);
    let dds = crate::dds::read_dds(&fs::read(&job.output).unwrap()).unwrap();
    let inside = |x: u32, y: u32| {
        (f64::from(x) - 31.5).powi(2) + (f64::from(y) - 30.5).powi(2) <= 21.0 * 21.0
    };
    let mut values = vec![];
    for level in 1..=4usize {
        let (w, h, range) = &dds.levels[level];
        let px = decode_codes(dds.format, *w, *h, &dds.data[range.clone()]).unwrap();
        let block = 1u32 << level;
        let (mut both, mut either) = (0usize, 0usize);
        for (i, q) in px.iter().enumerate() {
            let (x, y) = (i as u32 % w, i as u32 / w);
            let candidate = crate::coverage::passes(
                q[3],
                job.profile.alpha.threshold,
                job.profile.alpha.compare,
            );
            let covered = (0..block)
                .flat_map(|dy| (0..block).map(move |dx| (dx, dy)))
                .filter(|(dx, dy)| inside(x * block + dx, y * block + dy))
                .count();
            let reference = 2 * covered >= (block * block) as usize;
            both += usize::from(candidate && reference);
            either += usize::from(candidate || reference);
        }
        values.push(both as f64 / either as f64);
    }
    let got: Vec<f64> = row["configs"]["box"]["levels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|lv| lv["alpha"]["iou"].as_f64().unwrap())
        .collect();
    assert_eq!(got.len(), 4);
    for (g, want) in got.iter().zip(&values) {
        assert!((g - want).abs() < 1e-12, "{got:?} against {values:?}");
    }
    // The fixture must tell a constant 1 from the real value.
    assert!(values.iter().any(|v| *v < 1.0), "{values:?}");
}

// A 64x64 16-bit `glow` within [0, 1] (a hard step at the middle column) converted as BC6H with box and with tent.
fn convert_in_range_bc6h() -> Roots {
    convert_in_range_bc6h_with("")
}

// The same, with `extra` appended to both configurations' settings.
fn convert_in_range_bc6h_with(extra: &str) -> Roots {
    let write = |input: &Path| {
        let png = input.join("textures/fx/lamp.png");
        fs::create_dir_all(png.parent().unwrap()).unwrap();
        image::ImageBuffer::from_fn(64, 64, |x, y| {
            let v = if x < 32 { 3000u16 } else { 60000 };
            image::Rgb([v, (y * 1000) as u16, 65535 - v])
        })
        .save(&png)
        .unwrap();
    };
    let base = "subtype=glow;format=bc6h_uf16;color.tag=n/a;alpha.policy=remove";
    convert_project(
        write,
        &[
            ("box", &format!("{base};mips.filter=box{extra}")),
            ("tent", &format!("{base};mips.filter=tent{extra}")),
        ],
    )
}

/// A BC6H job pinned to `mips.levels = none` has one level: no levels or views are scored, but mip 0 is still decoded
/// and its clamp count recorded (hand value: the fixture is within [0, 1], so a single count and it is a number).
/// Catches the early return that skipped the decode and left `hdr_clamped` out.
#[test]
fn a_single_mip_hdr_job_still_records_mip_zeros_clamp_count() {
    let r = convert_in_range_bc6h_with(";mips.levels=none");
    let work = tempfile::tempdir().unwrap();
    let outcome = score_texture(
        &r.configs("lamp.dds"),
        &r.key("lamp.dds"),
        "all",
        "",
        work.path(),
    );
    let row = kept(&outcome);
    for name in NAMES {
        let cfg = &row["configs"][name];
        assert_eq!(cfg["levels"], json!([]), "{name}");
        assert_eq!(cfg["views"], json!([]), "{name}");
        let clamped = cfg["hdr_clamped"]
            .as_array()
            .unwrap_or_else(|| panic!("{cfg}"));
        assert_eq!(clamped.len(), 1, "{name}: mip 0 only");
        assert!(clamped[0].is_u64(), "{clamped:?}");
    }
    assert!(outcome.pairs.is_empty());
}

/// Metric C's halo of an HDR level reads the raw floats: a texel decoded at 1.02 over footprint bounds [0, 1] adds
/// (1.02 - 1) / 3 (hand value, in f32 precision), where the clamped 1.0 would add nothing. Catches a halo fed the
/// clamped values.
#[test]
fn the_halo_of_an_hdr_level_reads_raw_values() {
    let l = hdr_level(&[[1.02, 0.5, 0.5]], false);
    let b = Bounds {
        min: vec![[0.0; 3]],
        max: vec![[1.0; 3]],
    };
    let (halo, texels) = level_halo(Some(&l), &l.codes, &b, 1, 1);
    assert_eq!(texels, 1);
    let want = (f64::from(1.02f32) - 1.0) / 3.0;
    assert!((halo - want).abs() < 1e-12, "{halo} against {want}");
    // The same texel as clamped values gives 0: the fixture tells the two reads apart.
    let c = hdr_level(&[[1.0, 0.5, 0.5]], false);
    assert_eq!(level_halo(Some(&c), &c.codes, &b, 1, 1).0, 0.0);
}

/// Task 6 Step 6 (K5): an in-range BC6H job is scored as colour by the compare scorer: metric A and C rows at levels 1
/// to 4, four views, the SSIMULACRA2 pair slots of every level of 8 x 8 or more and of every view, and one clamped
/// count per decoded mip. Catches the HDR skip left in place, metric A or B dropped for HDR, and a clamp count for the
/// metric rows only.
#[test]
fn an_in_range_bc6h_job_is_scored_as_colour() {
    let r = convert_in_range_bc6h();
    assert_eq!(r.job(0, "lamp.dds").profile.format, Format::Bc6hUf16);
    let work = tempfile::tempdir().unwrap();
    let outcome = score_texture(
        &r.configs("lamp.dds"),
        &r.key("lamp.dds"),
        "all",
        "",
        work.path(),
    );
    let row = kept(&outcome);
    let mut want = std::collections::BTreeSet::new();
    for name in NAMES {
        let cfg = &row["configs"][name];
        let levels = cfg["levels"].as_array().unwrap();
        assert_eq!(levels.len(), 4, "{name}: {cfg}");
        for (at, lv) in levels.iter().enumerate() {
            assert_eq!(lv["level"], at + 1);
            assert!(lv["a"]["psnr"].is_number(), "{lv}");
            assert!(lv["c"]["halo"].is_number(), "{lv}");
            if 64 >> (at + 1) >= SSIM2_MIN {
                want.insert(format!("/configs/{name}/levels/{at}/a/ssim2"));
            }
        }
        assert_eq!(cfg["views"].as_array().unwrap().len(), 4, "{name}");
        for k in 0..4 {
            want.insert(format!("/configs/{name}/views/{k}/ssim2_box"));
            want.insert(format!("/configs/{name}/views/{k}/ssim2_gauss"));
        }
        let clamped = cfg["hdr_clamped"]
            .as_array()
            .unwrap_or_else(|| panic!("{cfg}"));
        assert_eq!(clamped.len(), 7, "{name}: one count per decoded mip");
        assert!(clamped.iter().all(Value::is_u64), "{clamped:?}");
    }
    let got: std::collections::BTreeSet<String> =
        outcome.pairs.iter().map(|p| p.slot.clone()).collect();
    assert_eq!(got, want);
    assert_eq!(
        want.len(),
        2 * (3 + 8),
        "hand count: three levels and eight views each"
    );
}

/// The standalone scorer has no HDR metric, so an eligible job stays under `skipped` there with its eligibility shown.
/// Catches an eligible job listed as scored with no metric (the corpus report would count it).
#[test]
fn the_standalone_scorer_keeps_an_in_range_hdr_job_skipped() {
    let r = convert_in_range_bc6h();
    let (job, key) = (r.job(0, "lamp.dds"), r.key("lamp.dds"));
    let score = crate::mip_quality::score_record(job, &key, &r.records[0][&key].raw, prepare_job);
    assert_eq!(score.row["why"], "hdr", "{}", score.row);
    assert_eq!(score.row["hdr_in_range"], true, "{}", score.row);
    assert!(score.row.get("per_level").is_none());
}

/// Metric B of an HDR chain filters linear values and encodes sRGB once, when the frame is written: the midpoint of 0
/// and 1 is linear 0.5, display code 188 (hand value: round(linear_to_srgb(0.5) * 255)). Interpolating codes and
/// decoding afterwards, as `decoded_chain(.., false)` does with BC6H's UNORM bit, gives 128.
#[test]
fn an_hdr_chain_renders_linear_values() {
    let chain = decoded_chain_linear(
        &[vec![[0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]]],
        &[(2, 1)],
    );
    let mid = |c: &crate::mip_render::DecodedChain| {
        let s = crate::mip_render::sample_linear(c, 0.0, 0.5, 0.5);
        frame_codes(&Frame {
            n: 1,
            px: vec![[s[0], s[1], s[2]]],
        })[0]
    };
    assert_eq!(mid(&chain), [188; 3]);
    let codes = decoded_chain(
        &[vec![[0, 0, 0, 255], [255, 255, 255, 255]]],
        &[(2, 1)],
        false,
    );
    assert_eq!(mid(&codes), [128; 3]);
}

/// A decoded HDR level's three forms: the clamped floats give codes 0 and 255 and two clamped values (hand values:
/// -0.01 and 1.02), while the raw 1.02 is kept for the halo. Catches a halo on clamped values (overshoot above 1 would
/// read as 1) and an unclamped code conversion.
#[test]
fn an_hdr_level_keeps_raw_clamped_and_code_forms() {
    let l = hdr_level(&[[-0.01, 1.02, 0.5]], false);
    assert_eq!(l.codes, [[0, 255, 188, 255]]);
    assert_eq!(l.clamped_count, 2);
    assert_eq!(l.clamped, [[0.0, 1.0, 0.5, 1.0]]);
    assert_eq!(l.raw, [[f64::from(-0.01f32), f64::from(1.02f32), 0.5]]);
}

/// Note NC3: an `HdrSrgb` level's samples are sRGB-encoded. Metric A's code is the sample itself (0.73535698 is code
/// 188, hand value), and metrics B and C read its linear value, 0.5 within f32 error; a sample above 1 decodes above
/// 1 for the halo. Catches a second curve on the codes (223) and encoded samples taken as linear (0.735 for B).
#[test]
fn an_encoded_hdr_level_decodes_its_samples_to_linear() {
    let l = hdr_level(&[[0.735_357, 1.02, 0.0]], true);
    assert_eq!(l.codes, [[188, 255, 0, 255]]);
    assert!((l.clamped[0][0] - 0.5).abs() < 1e-6, "{:?}", l.clamped);
    assert_eq!(l.clamped[0][1], 1.0);
    assert_eq!(l.clamped_count, 1);
    let want = srgb_to_linear(f64::from(1.02f32));
    assert!(l.raw[0][1] > 1.0 && l.raw[0][1] == want, "{:?}", l.raw);
}
