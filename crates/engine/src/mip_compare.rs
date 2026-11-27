//! Test-only scorer that compares several mip filter configurations on one corpus (mip quality phase 1, Note LX).
//! Cost: per texture and configuration, one prepare and one DDS read (load, chain, encoder input), plus the metrics;
//! the baseline's mip 0 is held (one copy) while the other configurations score, and the references (Lanczos-8 per
//! level and edge, footprint bounds, supersampled renders per view and pixel filter, four shimmer frames per view) are
//! built once per texture. The renders dominate (see `mip_render`); the candidate side costs n^2 trilinear samples per
//! view and offset. Nothing here runs outside a test.
use crate::config::*;
use crate::dds::DdsFile;
use crate::image::Rgba32F;
use crate::manifest::{dispatched_isa, output_key, Manifest};
use crate::mip_metrics::{
    bilinear_coverage, border_mask, footprint_bounds, halo, iou, lanczos8_level, mse_rgb,
    overshoot_share, psnr_db, reference_mask, srgb_codes, srgb_to_linear, tile_error, Bounds,
};
use crate::mip_quality::{
    decode_codes, plan, prepare_job, score_record_with, JobScore, ScoreResult,
};
use crate::mip_render::{
    decoded_chain, ffd, frame_codes, render_candidate, render_reference, Cutout, Frame,
    PixelFilter, OFFSETS, VIEWS,
};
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
    // Unweighted colour in linear light: metrics A, C and B.
    Colour,
    // Coverage preservation: the alpha metrics and B with the cutout composite.
    Cutout,
    // Normals, data, blend: the `score_record` row only.
    BaseOnly,
}

fn classify(prep: &Prepared) -> Class {
    if prep.base_coverage.is_some() {
        Class::Cutout
    } else if prep.domain == Domain::LinearLight && !prep.weighted {
        Class::Colour
    } else {
        Class::BaseOnly
    }
}

// What `mips::effective_filter` returns, from the prepared job's weighting (that function wants the pipeline's `Work`).
fn effective_filter(prep: &Prepared, p: &Profile) -> MipFilter {
    let weighted_ok = !prep.weighted || p.mips.filter == MipFilter::Tent;
    if crate::filter::filter_allowed(p).is_ok() && weighted_ok {
        p.mips.filter
    } else {
        MipFilter::Box
    }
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

fn level_count(prep: &Prepared) -> usize {
    prep.dims.len().min(MAX_LEVEL + 1)
}

fn build_refs(prep: &Prepared, p: &Profile, ref_dir: &Path) -> ScoreResult<Refs> {
    let class = classify(prep);
    let mut refs = Refs {
        class,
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
    for i in 1..level_count(prep) {
        let (w, h) = prep.dims[i];
        match class {
            Class::Colour => {
                let wrap = srgb_codes(&lanczos8_level(base, (w, h), MipEdge::Wrap));
                let clamp = srgb_codes(&lanczos8_level(base, (w, h), MipEdge::Clamp));
                let png = ref_dir.join(format!("a_wrap_L{i}.png"));
                write_png(&png, &wrap, w, h)?;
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
        write_png(&box_png, &box_codes, n, n)?;
        write_png(&gauss_png, &gauss_codes, n, n)?;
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

// One configuration's metrics (the `levels` and `views` arrays) from its decoded DDS against the references.
fn candidate_metrics(
    job: &ResolvedJob,
    prep: &Prepared,
    dds: &DdsFile,
    refs: &Refs,
    config: &str,
    dir: &Path,
    pairs: &mut Vec<Ssim2Pair>,
) -> ScoreResult<(Value, Value)> {
    if refs.class == Class::BaseOnly {
        return Ok((json!([]), json!([])));
    }
    let p = &job.profile;
    let decoded = dds
        .levels
        .iter()
        .map(|(w, h, range)| decode_codes(dds.format, *w, *h, &dds.data[range.clone()]))
        .collect::<ScoreResult<Vec<_>>>()?;
    let base = &prep.chain[0];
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
            let linear: Vec<[f64; 3]> = level
                .iter()
                .map(|q| [0, 1, 2].map(|c| srgb_to_linear(f64::from(q[c]) / 255.0)))
                .collect();
            let (halo, texels) = halo(&linear, &refs.bounds[i - 1], w, h, EDGE_RANGE, HALO_REACH);
            row["c"] = json!({"overshoot_share": overshoot_share(base, (w, h), effective_filter(prep, p), p.mips.edge),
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
    let chain = decoded_chain(&decoded, &prep.dims, p.srgb_tag());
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
    Ok((Value::Array(levels), Value::Array(views)))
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

// `configs` is (name, job, manifest record) with the baseline first. `dir` is the texture's folder for PNGs.
pub(crate) fn score_texture(
    configs: &[(&str, &ResolvedJob, &Value)],
    key: &str,
    class: &str,
    source: &str,
    dir: &Path,
) -> TextureOutcome {
    let ref_dir = dir.join("ref");
    fs::create_dir_all(&ref_dir).unwrap();
    for (name, _, _) in configs {
        fs::create_dir_all(dir.join(name)).unwrap();
    }
    let mut mip0: Option<Rgba32F> = None;
    let mut refs: Option<Refs> = None;
    let mut dropped = false;
    let mut pairs = vec![];
    let mut scored: Vec<(JobScore, Option<(Value, Value)>)> = vec![];
    for (idx, (name, job, record)) in configs.iter().enumerate() {
        let mut metrics = None;
        let score = score_record_with(job, key, record, prepare_job, |prep, dds, score| {
            if idx == 0 {
                mip0 = Some(prep.chain[0].clone());
                refs = Some(build_refs(prep, &job.profile, &ref_dir)?);
            } else {
                // The comparison runs for every configuration that prepared, even after an earlier one failed.
                let Some(base0) = &mip0 else { return Ok(()) };
                if !same_mip0(&prep.chain[0], base0) {
                    score.row["why"] = json!("mip 0 differs");
                    return Ok(());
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
    for ((name, _, _), (score, _)) in configs.iter().zip(&scored) {
        if let Some(reason) = score.row.get("why") {
            why.insert((*name).to_owned(), reason.clone());
        }
    }
    let isa_skipped: Vec<String> = configs
        .iter()
        .zip(&scored)
        .filter(|(_, (score, _))| score.isa_skipped)
        .map(|((name, _, _), _)| (*name).to_owned())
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
    for ((name, _, _), (score, metrics)) in configs.iter().zip(scored) {
        let (levels, views) =
            metrics.expect("metrics ran for every configuration of a kept texture");
        by_config.insert(
            (*name).to_owned(),
            json!({"base": score.row, "isa_skipped": score.isa_skipped, "levels": levels, "views": views}),
        );
    }
    TextureOutcome {
        entry: Entry::Kept(json!({"output": key, "subtype": subtype, "class": class,
            "source": source, "format": format, "configs": by_config})),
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
    for &i in &order {
        let c = &configs[i];
        let plan = plan(&input, Path::new(&field(c, "out")), &field(c, "set"));
        let root = plan.request.output_root.clone();
        let records = Manifest::at(&root).read().unwrap();
        assert!(
            !records.is_empty(),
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
    fs::create_dir(&work).unwrap();
    let (mut jobs, mut skipped, mut isa_skips) = (vec![], vec![], BTreeMap::<String, usize>::new());
    let mut all_pairs: Vec<(usize, Ssim2Pair)> = vec![];
    for (n, (key, class, source)) in selection.iter().enumerate() {
        let missing: BTreeMap<_, _> = roots
            .iter()
            .filter(|(_, jobs, records)| !jobs.contains_key(key) || !records.contains_key(key))
            .map(|(name, _, _)| (name.clone(), "no manifest record"))
            .collect();
        if !missing.is_empty() {
            skipped
                .push(json!({"output": key, "subtype": null, "why": missing, "isa_skipped": []}));
            continue;
        }
        let texture: Vec<(&str, &ResolvedJob, &Value)> = roots
            .iter()
            .map(|(name, jobs, records)| (name.as_str(), &jobs[key], &records[key].raw))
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
        for ((job, p), key) in all_pairs.iter().zip(&list) {
            if let Some(score) = scores.get(key) {
                *jobs[*job].pointer_mut(&p.slot).expect("ssim2 slot") = json!(score);
            }
        }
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
    out: Vec<PathBuf>,
    jobs: Vec<Vec<ResolvedJob>>,
    records: Vec<BTreeMap<String, ManifestEntry>>,
}

const NAMES: [&str; 2] = ["box", "tent"];

// The fixture project converted in-process under `mips.filter=box` and `mips.filter=tent`.
fn convert_two() -> Roots {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in");
    crate::profile_fixture::write_project(&input).unwrap();
    let mut roots = Roots {
        dir,
        out: vec![],
        jobs: vec![],
        records: vec![],
    };
    for name in NAMES {
        let out = roots.dir.path().join(name);
        let plan = plan(&input, &out, &format!("mips.filter={name}"));
        roots.jobs.push(plan.jobs.clone());
        Engine::new()
            .unwrap()
            .run(plan, &reporter(), &CancelToken::default())
            .unwrap();
        roots.records.push(Manifest::at(&out).read().unwrap());
        roots.out.push(out);
    }
    roots
}

impl Roots {
    fn job(&self, i: usize, file: &str) -> &ResolvedJob {
        named(&self.jobs[i], file)
    }
    fn key(&self, file: &str) -> String {
        output_key(&self.out[0], &self.job(0, file).output)
    }
    fn configs(&self, file: &str) -> Vec<(&str, &ResolvedJob, &Value)> {
        let key = self.key(file);
        (0..2)
            .map(|i| (NAMES[i], self.job(i, file), &self.records[i][&key].raw))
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

#[test]
fn same_mip0_compares_bits_and_size() {
    let a = Rgba32F::new(2, 1, [0.5; 4]);
    let mut b = a.clone();
    assert!(same_mip0(&a, &b));
    b.px[1][2] = f32::from_bits(0.5f32.to_bits() + 1);
    assert!(!same_mip0(&a, &b));
    assert!(!same_mip0(&a, &Rgba32F::new(1, 2, [0.5; 4])));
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
        ("box", box_job, &r.records[0][&key].raw),
        ("tent", tent_job, &bogus),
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
        ("box", r.job(0, file), &r.records[0][&key].raw),
        ("tent", r.job(1, file), &bogus),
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
        ("box", r.job(0, "wide.dds"), &r.records[0][&key].raw),
        ("gone", &gone, &r.records[0][&key].raw),
        ("tent", r.job(1, "wide.dds"), &r.records[1][&key].raw),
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

// The ignored scorer run as a child process over the two converted roots; returns the parsed report.
fn run_compare(r: &Roots, ssim2: Option<&std::ffi::OsStr>) -> Value {
    let input = r.dir.path().join("in");
    let configs = r.dir.path().join("configs.json");
    let report = r.dir.path().join("report.json");
    let appdata = r.dir.path().join("appdata");
    fs::create_dir(&appdata).unwrap();
    let list: Vec<Value> = NAMES
        .iter()
        .enumerate()
        .map(|(i, n)| json!({"name": n, "set": format!("mips.filter={n}"), "out": r.out[i]}))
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
        .env_remove("SDC_MIPQ_BASELINE")
        .env_remove("SDC_MIPQ_CORPUS_JSON");
    match ssim2 {
        Some(exe) => command.env("SDC_SSIM2", exe),
        None => command.env_remove("SDC_SSIM2"),
    };
    let run = command.output().unwrap();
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
    assert_eq!(body["isa_skips"], json!({}));
}
