//! Builds the colour and cutout mip quality corpora from a source corpus (test only).
//!
//! Cost: test-only. The source is planned once (an analysis of every file); the alpha of each cutout-eligible
//! colour-category file is decoded once, in parallel; the copies are planned once more, to check them.
use crate::config::{Category, ColorContent, MipFilter, Subtype};
use crate::filter::filter_allowed;
use crate::manifest::output_key;
use crate::mip_quality::{plan, sample_rank};
use crate::ops::{domain_for, Domain};
use crate::policy::{JobStatus, ResolvedJob};
use rayon::prelude::*;
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

/// The lower-cased game path split at `/`, `_`, `-`, `.`, spaces and digits, empties dropped.
pub(crate) fn path_tokens(game_path: &str) -> Vec<String> {
    game_path
        .to_lowercase()
        .split(|c: char| matches!(c, '/' | '_' | '-' | '.' | ' ') || c.is_ascii_digit())
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect()
}

const FOLIAGE: [&str; 13] = [
    "plant", "tree", "grass", "leaf", "leaves", "bush", "shrub", "fern", "vine", "ivy", "flora",
    "foliage", "branch",
];
const ATLAS: [&str; 5] = ["armor", "armour", "clothes", "actors", "weapons"];

// Token rules, not substrings: "street" contains "tree", "divine" contains "vine", "chair" contains "hair".
pub(crate) fn colour_class(game_path: &str) -> &'static str {
    let tokens = path_tokens(game_path);
    if tokens.iter().any(|t| t == "landscape") {
        "tiling"
    } else if tokens
        .iter()
        .any(|t| ATLAS.iter().any(|a| t.starts_with(a)))
    {
        "atlas"
    } else {
        "other"
    }
}
pub(crate) fn cutout_class(game_path: &str) -> &'static str {
    let tokens = path_tokens(game_path);
    if tokens
        .iter()
        .any(|t| t.ends_with("hair") && !t.ends_with("chair"))
    {
        "hair"
    } else if tokens
        .iter()
        .any(|t| FOLIAGE.iter().any(|f| t.starts_with(f)))
    {
        "foliage"
    } else {
        "other"
    }
}

/// Suggest's rule (`policy::near_binary`) on decoded alpha codes: the share of texels at 5 or below, or 250 or above.
pub(crate) fn near_binary_share(alpha: &[u8]) -> f64 {
    let near = alpha.iter().filter(|&&a| a <= 5 || a >= 250).count();
    near as f64 / alpha.len().max(1) as f64
}

/// A plain colour texture the Kaiser filter may be asked for: no alpha-weighted mips, nothing packed or built.
pub(crate) fn colour_candidate(job: &ResolvedJob) -> bool {
    let p = &job.profile;
    let mut kaiser = p.clone();
    kaiser.mips.filter = MipFilter::Kaiser;
    job.status == JobStatus::Ready
        && p.category == Category::Color
        && domain_for(p) == Domain::LinearLight
        && !p.alpha_weighted_mips()
        && !p.format.is_hdr()
        && filter_allowed(&kaiser).is_ok()
        && job.pack.is_none()
        && job.derive.is_none()
        && job.cube.is_none()
        && job.fill.is_none()
        && job.bake.is_none()
        && p.subtype != Subtype::ComplexGrass
}

/// What `cutout_candidate` reads of a job before the alpha is loaded.
fn cutout_eligible(job: &ResolvedJob) -> bool {
    let p = &job.profile;
    p.subtype.alpha_from_mesh()
        && p.category == Category::Color
        && p.color.content == ColorContent::Srgb
        && job.pack.is_none()
        && job.derive.is_none()
        && job.cube.is_none()
        && job.fill.is_none()
}

/// A colour-category cutout: a near-binary alpha (at least 90 % of the texels at 5 or below, or 250 or above) that
/// passes 2 % to 98 % of the texels at threshold 127 with `gt`.
pub(crate) fn cutout_candidate(job: &ResolvedJob, alpha: &[u8]) -> bool {
    if !cutout_eligible(job) || near_binary_share(alpha) < 0.9 {
        return false;
    }
    let pass = alpha.iter().filter(|&&a| a > 127).count() as f64 / alpha.len().max(1) as f64;
    (0.02..=0.98).contains(&pass)
}

/// The source's size and 8-bit alpha codes.
fn source_alpha(job: &ResolvedJob) -> Result<((u32, u32), Vec<u8>), String> {
    let img = image::open(&job.input)
        .map_err(|e| format!("read failed: {e}"))?
        .to_rgba8();
    Ok((
        img.dimensions(),
        img.pixels().map(|p| p.0[3]).collect::<Vec<u8>>(),
    ))
}

fn power_of_two((w, h): (u32, u32)) -> bool {
    w.is_power_of_two() && h.is_power_of_two()
}

/// `path` relative to `root`, `/`-separated.
fn rel_of(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or_else(|_| panic!("{} is not under {}", path.display(), root.display()))
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// `path` with its longest existing prefix canonicalised, so a folder that does not exist yet is compared by where it
/// would be.
fn resolved(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let mut tail = vec![];
    let mut head = path.as_path();
    loop {
        if let Ok(canonical) = head.canonicalize() {
            return tail.iter().rev().fold(canonical, |p, t| p.join(t));
        }
        match (head.parent(), head.file_name()) {
            (Some(parent), Some(name)) => {
                tail.push(name);
                head = parent;
            }
            // shortcut: a `..` in the part that does not exist yet is compared as written, upgrade if a corpus is ever named so.
            _ => return path.clone(),
        }
    }
}

/// Whether `corpus` is `source` or lies inside it.
fn inside(source: &Path, corpus: &Path) -> bool {
    resolved(corpus).starts_with(resolved(source))
}

/// Why a copy is not an entry: the re-plan has no job for it, it is not ready or its sub-type is not the pinned one.
fn replan_verdict(pinned: Subtype, replanned: Option<&ResolvedJob>) -> Option<String> {
    match replanned {
        None => Some("the re-plan has no job for it".to_owned()),
        Some(j) if j.status != JobStatus::Ready => Some(format!("not ready: {:?}", j.status)),
        Some(j) if j.profile.subtype != pinned => Some(format!(
            "sub-type {} after the copy, {} in the source plan",
            j.profile.subtype.id(),
            pinned.id()
        )),
        Some(_) => None,
    }
}

struct Pick<'a> {
    job: &'a ResolvedJob,
    rel: String,
    class: &'static str,
}

/// Seeded order within a stratum, then the first `limit`.
fn take(mut group: Vec<&ResolvedJob>, seed: u64, limit: usize) -> Vec<&ResolvedJob> {
    group.sort_by_cached_key(|j| (sample_rank(seed, &j.game_path), j.game_path.clone()));
    group.truncate(limit);
    group
}

struct Corpus<'a> {
    name: &'static str,
    picks: Vec<Pick<'a>>,
    dropped: Vec<Value>,
    cutout: bool,
    candidates: Option<Value>,
}

/// Copies the picks under `<corpus>/<name>/`, pins their sub-types in a new `sdc.toml`, re-plans the copies and
/// writes `corpus.json`. Returns the counts printed for the run.
fn write_corpus(
    source: &Path,
    corpus_root: &Path,
    seed: u64,
    c: Corpus,
) -> BTreeMap<String, BTreeMap<String, usize>> {
    // Created even with no pick: Task 5 reads `corpus.json` of an empty stratum too.
    let dir = corpus_root.join(c.name);
    fs::create_dir_all(&dir).unwrap();
    let mut toml = String::new();
    for pick in &c.picks {
        let to = dir.join(&pick.rel);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(&pick.job.input, &to).unwrap();
        writeln!(
            toml,
            "[files.{}]\nsubtype = \"{}\"",
            serde_json::to_string(&pick.rel).unwrap(),
            pick.job.profile.subtype.id()
        )
        .unwrap();
        if c.cutout {
            // A pin, not a `--set`: an unscoped set would override a file's `cutout_blend` (layer 11 over 10).
            toml += "alpha.policy = \"cutout\"\n";
        }
    }
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join("sdc.toml"))
        .unwrap()
        .write_all(toml.as_bytes())
        .unwrap();
    // The copies planned with no `--set`: a job that is not ready or whose sub-type moved is not an entry.
    let replan_out = corpus_root.join("_plan");
    let replan = plan(&dir, &replan_out, "");
    let by_rel: BTreeMap<String, &ResolvedJob> = replan
        .jobs
        .iter()
        .map(|j| (rel_of(&dir, &j.input), j))
        .collect();
    let (mut entries, mut mismatch) = (vec![], vec![]);
    let mut counts = BTreeMap::<String, BTreeMap<String, usize>>::new();
    for pick in &c.picks {
        let pinned = pick.job.profile.subtype;
        match replan_verdict(pinned, by_rel.get(&pick.rel).copied()) {
            Some(why) => mismatch.push(json!({"input": pick.rel, "why": why})),
            None => {
                let j = by_rel[&pick.rel];
                *counts
                    .entry(pick.class.to_owned())
                    .or_default()
                    .entry(pinned.id().to_owned())
                    .or_default() += 1;
                entries.push(json!({
                    "output": output_key(&replan.request.output_root, &j.output),
                    "input": pick.rel,
                    "class": pick.class,
                    "subtype": pinned.id(),
                    "source": "t10k",
                }));
            }
        }
    }
    let commit = crate::manifest::engine_commit();
    let header = json!({"commit": commit, "input": source.display().to_string(), "corpus": c.name});
    let mut body = json!({
        "source": source.display().to_string(), "seed": seed, "commit": commit, "base_set": "",
        "entries": entries, "counts": counts, "dropped": c.dropped, "replan_mismatch": mismatch,
    });
    if let Some(candidates) = c.candidates {
        body["candidates"] = candidates;
    }
    let mut file = std::io::BufWriter::new(
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join("corpus.json"))
            .unwrap(),
    );
    // Line 1 is the results header (CODING_STANDARDS); the full JSON follows (Task 3's reader parses lines 2 on).
    writeln!(file, "{header}").unwrap();
    serde_json::to_writer_pretty(&mut file, &body).unwrap();
    file.flush().unwrap();
    counts
}

fn print_counts(name: &str, counts: &BTreeMap<String, BTreeMap<String, usize>>) {
    for (class, subtypes) in counts {
        for (subtype, n) in subtypes {
            eprintln!("{name}: {class} {subtype}: {n}");
        }
    }
}

#[test]
#[ignore = "needs the source corpus: SDC_MIPQ_SOURCE and SDC_MIPQ_CORPUS"]
fn build_mip_corpora() {
    use std::env;
    let path = |name| PathBuf::from(env::var_os(name).unwrap_or_else(|| panic!("missing {name}")));
    let number = |name: &str, default: u64| {
        env::var(name).map_or(default, |s| {
            s.parse().unwrap_or_else(|_| panic!("bad {name}"))
        })
    };
    let (source, corpus) = (path("SDC_MIPQ_SOURCE"), path("SDC_MIPQ_CORPUS"));
    let seed = number("SDC_MIPQ_SEED", 20261127);
    let per_subtype = number("SDC_MIPQ_PER_SUBTYPE", 40) as usize;
    let cap = number("SDC_MIPQ_CUTOUT_CAP", 200) as usize;
    // Before anything is created: a corpus inside the source would write into it.
    assert!(
        !inside(&source, &corpus),
        "{} is the source or inside it ({})",
        corpus.display(),
        source.display()
    );
    fs::create_dir_all(corpus.parent().expect("SDC_MIPQ_CORPUS has a parent")).unwrap();
    // An existing folder fails: a corpus is built once.
    fs::create_dir(&corpus).unwrap_or_else(|e| panic!("{}: {e}", corpus.display()));
    let source_plan = plan(&source, &corpus.join("_plan"), "");
    let root = &source;
    let rel = |j: &ResolvedJob| rel_of(root, &j.input);

    // Colour: a power-of-two source (never resized under the defaults), at most `per_subtype` per sub-type.
    let mut dropped = vec![];
    let mut strata = BTreeMap::<Subtype, Vec<&ResolvedJob>>::new();
    for job in source_plan.jobs.iter().filter(|j| colour_candidate(j)) {
        match image::image_dimensions(&job.input) {
            Ok(dims) if power_of_two(dims) => {
                strata.entry(job.profile.subtype).or_default().push(job)
            }
            Ok((w, h)) => dropped
                .push(json!({"input": rel(job), "why": format!("not a power of two ({w}x{h})")})),
            Err(e) => dropped.push(json!({"input": rel(job), "why": format!("read failed: {e}")})),
        }
    }
    let picks = strata
        .into_values()
        .flat_map(|g| take(g, seed, per_subtype))
        .map(|job| Pick {
            job,
            rel: rel(job),
            class: colour_class(&job.game_path),
        })
        .collect();
    let counts = write_corpus(
        &source,
        &corpus,
        seed,
        Corpus {
            name: "colour",
            picks,
            dropped,
            cutout: false,
            candidates: None,
        },
    );
    print_counts("colour", &counts);

    // Cutout: the alpha of each eligible job is read once. Each worker reduces its decode to a small record
    // (dimensions, verdict) before the next, so at most one alpha plane per pool thread is alive.
    let scanned: Vec<_> = source_plan
        .jobs
        .par_iter()
        .filter(|j| cutout_eligible(j))
        .map(|j| {
            let verdict = source_alpha(j).map(|(dims, alpha)| (dims, cutout_candidate(j, &alpha)));
            (j, verdict)
        })
        .collect();
    let mut dropped = vec![];
    let mut strata = BTreeMap::<&str, Vec<&ResolvedJob>>::new();
    for (job, verdict) in scanned {
        match verdict {
            Ok((dims, true)) => {
                if power_of_two(dims) {
                    strata
                        .entry(cutout_class(&job.game_path))
                        .or_default()
                        .push(job);
                } else {
                    dropped.push(json!({"input": rel(job), "why": format!("not a power of two ({}x{})", dims.0, dims.1)}));
                }
            }
            Ok((_, false)) => {}
            Err(why) => dropped.push(json!({"input": rel(job), "why": why})),
        }
    }
    let candidates: BTreeMap<&str, usize> = strata.iter().map(|(c, g)| (*c, g.len())).collect();
    let picks = strata
        .into_iter()
        .flat_map(|(class, g)| take(g, seed, cap).into_iter().map(move |job| (class, job)))
        .map(|(class, job)| Pick {
            job,
            rel: rel(job),
            class,
        })
        .collect();
    let counts = write_corpus(
        &source,
        &corpus,
        seed,
        Corpus {
            name: "cutout",
            picks,
            dropped,
            cutout: true,
            candidates: Some(json!(candidates)),
        },
    );
    print_counts("cutout", &counts);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyse::analyse;
    use crate::image::{Rgba32F, SourceInfo};
    use crate::mip_compare::read_corpus_entries;
    use crate::mip_quality::{fixture, named};
    use serde_json::Value;
    use std::fs;

    #[test]
    fn classes_follow_path_tokens() {
        for (path, cutout) in [
            ("textures/actors/character/hair/femalehair.png", "hair"),
            ("textures/furniture/chair01.png", "other"),
            ("textures/plants/fern01.png", "foliage"),
            ("textures/clutter/street_lamp.png", "other"),
            ("textures/dungeons/divine01.png", "other"),
            ("textures/clutter/bucket.png", "other"),
        ] {
            assert_eq!(cutout_class(path), cutout, "{path}");
        }
        for (path, colour) in [
            ("textures/landscape/dirt01.png", "tiling"),
            ("textures/armor/steel/cuirass.png", "atlas"),
            ("textures/clutter/bucket.png", "other"),
        ] {
            assert_eq!(colour_class(path), colour, "{path}");
        }
        assert_eq!(
            path_tokens("Textures/Plants/Fern_01-a b.PNG"),
            ["textures", "plants", "fern", "a", "b", "png"]
        );
    }

    #[test]
    fn near_binary_follows_suggests_rule() {
        let alpha = |zero: usize, mid: usize| {
            let mut v = vec![0u8; zero];
            v.extend(vec![128u8; mid]);
            near_binary_share(&v)
        };
        assert_eq!(alpha(90, 10), 0.9);
        assert_eq!(alpha(89, 11), 0.89);
    }

    #[test]
    fn near_binary_share_agrees_with_suggest() {
        const RGBA8: SourceInfo = SourceInfo {
            bit_depth: 8,
            channels: 4,
            has_alpha: true,
            is_float: false,
        };
        let cases: [Vec<u8>; 4] = [
            vec![0; 16],
            vec![255; 16],
            [0u8, 5, 6, 249, 250, 255].repeat(3),
            (0..=255).collect(),
        ];
        for alpha in cases {
            let mut img = Rgba32F::new(alpha.len() as u32, 1, [0.5; 4]);
            for (px, &a) in img.px.iter_mut().zip(&alpha) {
                px[3] = f32::from(a) / 255.;
            }
            let suggest = crate::policy::near_binary(&analyse(&img, &RGBA8));
            assert!(
                (near_binary_share(&alpha) - suggest).abs() < 1e-12,
                "{alpha:?}"
            );
        }
    }

    #[test]
    fn colour_candidates_on_the_fixture() {
        let (_dir, jobs) = fixture(false);
        for yes in ["plain", "wide", "crate"] {
            assert!(
                colour_candidate(named(&jobs, &format!("{yes}.dds"))),
                "{yes}"
            );
        }
        for no in [
            "leaf",
            "onebit",
            "glass",
            "keep_n",
            "cliff_h",
            "water_flow",
            "lamp_g",
            "crate_rmaos",
        ] {
            assert!(
                !colour_candidate(named(&jobs, &format!("{no}.dds"))),
                "{no}"
            );
        }
    }

    #[test]
    fn cutout_candidates_need_a_real_near_binary_cutout() {
        let (_dir, jobs) = fixture(false);
        let alpha_of = |name: &str| source_alpha(named(&jobs, name)).unwrap().1;
        let leaf = named(&jobs, "leaf.dds");
        assert!(cutout_candidate(leaf, &alpha_of("leaf.dds")));
        assert!(!cutout_candidate(
            named(&jobs, "glass.dds"),
            &alpha_of("glass.dds")
        ));
        let empty = vec![0u8; alpha_of("leaf.dds").len()];
        assert!(!cutout_candidate(leaf, &empty));
    }

    fn child(
        source: &Path,
        corpus: &Path,
        appdata: &Path,
        caps: &[(&str, &str)],
    ) -> std::process::Output {
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "--exact",
            "mip_corpus::build_mip_corpora",
            "--ignored",
            "--nocapture",
        ])
        .env("SDC_MIPQ_SOURCE", source)
        .env("SDC_MIPQ_CORPUS", corpus)
        .env("APPDATA", appdata)
        .env_remove("SDC_MIPQ_SEED")
        .env_remove("SDC_MIPQ_PER_SUBTYPE")
        .env_remove("SDC_MIPQ_CUTOUT_CAP");
        for (k, v) in caps {
            cmd.env(k, v);
        }
        cmd.output().unwrap()
    }

    fn read(path: &Path) -> (Value, Value, String) {
        let text = fs::read_to_string(path).unwrap();
        let (first, rest) = text.split_once('\n').unwrap();
        (
            serde_json::from_str(first).unwrap(),
            serde_json::from_str(rest).unwrap(),
            text,
        )
    }

    /// The sub-type each `[files]` entry of a corpus's `sdc.toml` pins, and its `alpha.policy` when it pins one.
    fn pins(dir: &Path) -> std::collections::BTreeMap<String, (String, Option<String>)> {
        let doc: toml::Table = fs::read_to_string(dir.join("sdc.toml"))
            .unwrap()
            .parse()
            .unwrap();
        doc["files"]
            .as_table()
            .unwrap()
            .iter()
            .map(|(k, v)| {
                let sub = v["subtype"].as_str().unwrap().to_owned();
                let policy = v
                    .get("alpha")
                    .map(|a| a["policy"].as_str().unwrap().to_owned());
                (k.clone(), (sub, policy))
            })
            .collect()
    }

    #[test]
    fn the_builder_writes_both_corpora_once() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("src");
        let expected = crate::profile_fixture::write_project(&source).unwrap();
        assert!(!expected.is_empty());
        // The source plan pins only sub-types, so `leaf` plans with a varying alpha, as the source corpus's cutouts do.
        fs::write(
            source.join("sdc.toml"),
            ["leaf", "onebit", "glass", "wide"]
                .map(|n| {
                    let dir = if n == "leaf" { "plants" } else { "clutter" };
                    format!("[files.\"textures/{dir}/{n}.png\"]\nsubtype = \"diffuse\"\n")
                })
                .concat(),
        )
        .unwrap();
        let source_plan = crate::mip_quality::plan(&source, &dir.path().join("plan-out"), "");
        let candidates: Vec<String> = source_plan
            .jobs
            .iter()
            .filter(|j| colour_candidate(j))
            .map(|j| j.game_path.clone())
            .collect();
        let appdata = dir.path().join("appdata");
        fs::create_dir(&appdata).unwrap();
        let corpus = dir.path().join("corpus");
        let run = child(&source, &corpus, &appdata, &[]);
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );

        let (colour_head, colour, colour_text) = read(&corpus.join("colour/corpus.json"));
        let (cutout_head, cutout, cutout_text) = read(&corpus.join("cutout/corpus.json"));
        for head in [&colour_head, &cutout_head] {
            assert!(head["commit"].is_string() && head["input"].is_string());
        }
        let listed = |body: &Value, field: &str| -> Vec<String> {
            body[field]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| e["input"].as_str().unwrap().to_owned())
                .collect()
        };
        // Every listed file exists, and the corpus's sdc.toml pins exactly the copied files' sub-types.
        for (name, body, text) in [
            ("colour", &colour, &colour_text),
            ("cutout", &cutout, &cutout_text),
        ] {
            let root = corpus.join(name);
            let copied: Vec<String> =
                [listed(body, "entries"), listed(body, "replan_mismatch")].concat();
            for rel in &copied {
                assert!(root.join(rel).is_file(), "{name}: {rel}");
            }
            let pinned = pins(&root);
            assert_eq!(
                pinned
                    .keys()
                    .cloned()
                    .collect::<std::collections::BTreeSet<_>>(),
                copied.iter().cloned().collect(),
                "{name}"
            );
            for e in body["entries"].as_array().unwrap() {
                let rel = e["input"].as_str().unwrap();
                assert_eq!(
                    pinned[rel].0,
                    e["subtype"].as_str().unwrap(),
                    "{name} {rel}"
                );
            }
            for e in body["replan_mismatch"].as_array().unwrap() {
                assert!(e["why"].as_str().is_some_and(|w| !w.is_empty()), "{e}");
            }
            // Task 3's reader sees the entries the builder wrote.
            let read_back = read_corpus_entries(text);
            let wrote: Vec<(String, String, String)> = body["entries"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| {
                    let f = |k: &str| e[k].as_str().unwrap().to_owned();
                    (f("output"), f("class"), f("source"))
                })
                .collect();
            assert!(!wrote.is_empty(), "{name}");
            assert_eq!(read_back, wrote, "{name}");
        }

        // Colour: `wide` is dropped as not a power of two; the other source candidates are listed or explained.
        let wide = colour["dropped"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["input"].as_str().unwrap().ends_with("wide.png"))
            .expect("wide is dropped");
        assert!(wide["why"].as_str().unwrap().contains("not a power of two"));
        for game_path in candidates.iter().filter(|g| !g.ends_with("wide.png")) {
            let found = ["entries", "replan_mismatch"].iter().any(|f| {
                listed(&colour, f)
                    .iter()
                    .any(|i| i.to_lowercase() == *game_path)
            });
            assert!(found, "{game_path} is neither an entry nor a mismatch");
        }
        assert!(candidates.iter().any(|g| g.ends_with("plain.png")));
        assert!(candidates.iter().any(|g| g.ends_with("crate.png")));

        // Cutout: `leaf` is foliage, `onebit` other, `glass` is not a cutout; both are pinned to cutout.
        let entry = |file: &str| {
            cutout["entries"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["input"].as_str().unwrap().ends_with(file))
                .cloned()
        };
        assert_eq!(entry("leaf.png").unwrap()["class"], "foliage");
        assert_eq!(entry("onebit.png").unwrap()["class"], "other");
        assert!(entry("glass.png").is_none());
        let pinned = pins(&corpus.join("cutout"));
        for (rel, (_, policy)) in &pinned {
            assert_eq!(policy.as_deref(), Some("cutout"), "{rel}");
        }
        assert!(cutout["candidates"]["foliage"].as_u64().unwrap() >= 1);

        // A second run over the same folder fails.
        let again = child(&source, &corpus, &appdata, &[]);
        assert!(!again.status.success());

        // Plan the written copies on their own, and compare each entry with the source plan and its pin.
        let source_subtype = |rel: &str| {
            let job = source_plan
                .jobs
                .iter()
                .find(|j| rel_of(&source, &j.input) == rel)
                .unwrap();
            job.profile.subtype.id()
        };
        for name in ["colour", "cutout"] {
            let root = corpus.join(name);
            let body = if name == "colour" { &colour } else { &cutout };
            let pinned = pins(&root);
            let replan = plan(&root, &dir.path().join(format!("replan-{name}")), "");
            let planned = |rel: &str| replan.jobs.iter().find(|j| rel_of(&root, &j.input) == rel);
            for e in body["entries"].as_array().unwrap() {
                let rel = e["input"].as_str().unwrap();
                let job = planned(rel).unwrap_or_else(|| panic!("{name} {rel}: not planned"));
                assert_eq!(job.status, JobStatus::Ready, "{name} {rel}");
                assert_eq!(pinned[rel].0, source_subtype(rel), "{name} {rel} pin");
                assert_eq!(job.profile.subtype.id(), pinned[rel].0, "{name} {rel}");
                assert_eq!(
                    output_key(&replan.request.output_root, &job.output),
                    e["output"].as_str().unwrap(),
                    "{name} {rel}"
                );
            }
            // A mismatch is a copy the independent re-plan also does not accept as pinned.
            for e in body["replan_mismatch"].as_array().unwrap() {
                let rel = e["input"].as_str().unwrap();
                assert_eq!(pinned[rel].0, source_subtype(rel), "{name} {rel} pin");
                assert!(
                    planned(rel)
                        .is_none_or(|j| j.status != JobStatus::Ready
                            || j.profile.subtype.id() != pinned[rel].0),
                    "{name} {rel} planned as pinned yet listed as a mismatch"
                );
            }
        }
        // `crate` keeps its source sub-type when copied alone, so it is an entry and not a mismatch.
        let has_crate = |field: &str| {
            listed(&colour, field)
                .iter()
                .any(|i| i.ends_with("crate.png"))
        };
        assert!(has_crate("entries"));
        assert!(!has_crate("replan_mismatch"));
    }

    #[test]
    fn a_pin_the_copy_does_not_keep_is_not_an_entry() {
        let (_dir, jobs) = fixture(false);
        let plain = named(&jobs, "plain.dds");
        assert_eq!(plain.profile.subtype, Subtype::Diffuse);
        assert_eq!(replan_verdict(Subtype::Diffuse, Some(plain)), None);
        // Pinned to what the source plan said, the copy planned as another sub-type: caught.
        let moved = replan_verdict(Subtype::Normal, Some(plain)).unwrap();
        assert!(moved.contains("sub-type diffuse after the copy"), "{moved}");
        assert!(replan_verdict(Subtype::Diffuse, None)
            .unwrap()
            .contains("no job"));
        let mut blocked = plain.clone();
        blocked.status = JobStatus::Error { codes: vec![] };
        assert!(replan_verdict(Subtype::Diffuse, Some(&blocked))
            .unwrap()
            .contains("not ready"));
    }

    /// Four colour files in each of two sub-types, four cutouts in each of two classes, and a 32x20 of each kind.
    fn capped_source(root: &Path) {
        let rgb = |path: String, w: u32, h: u32| {
            let file = root.join(&path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x * 9) as u8, (y * 9) as u8, 7]))
                .save(file)
                .unwrap();
        };
        let cut = |path: String, w: u32, h: u32| {
            let file = root.join(&path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            image::RgbaImage::from_fn(w, h, |x, _| {
                image::Rgba([40, 90, 20, if x < w / 2 { 255 } else { 0 }])
            })
            .save(file)
            .unwrap();
        };
        let mut config = String::new();
        let mut pin = |path: &str, subtype: &str| {
            writeln!(config, "[files.\"{path}\"]\nsubtype = \"{subtype}\"").unwrap();
        };
        for i in 0..4 {
            rgb(format!("textures/clutter/c{i}.png"), 16, 16);
            pin(&format!("textures/clutter/c{i}.png"), "diffuse");
            rgb(format!("textures/landscape/l{i}.png"), 16, 16);
            pin(&format!("textures/landscape/l{i}.png"), "landscape_diffuse");
            cut(format!("textures/plants/leaf{i}.png"), 16, 16);
            pin(&format!("textures/plants/leaf{i}.png"), "diffuse");
            cut(format!("textures/hair/hair{i}.png"), 16, 16);
            pin(&format!("textures/hair/hair{i}.png"), "diffuse");
        }
        rgb("textures/clutter/wide.png".into(), 32, 20);
        pin("textures/clutter/wide.png", "diffuse");
        cut("textures/plants/leafwide.png".into(), 32, 20);
        pin("textures/plants/leafwide.png", "diffuse");
        fs::write(root.join("sdc.toml"), config).unwrap();
    }

    fn run_capped(caps: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf, Vec<ResolvedJob>) {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("src");
        fs::create_dir(&source).unwrap();
        capped_source(&source);
        let jobs = plan(&source, &dir.path().join("plan-out"), "").jobs;
        let appdata = dir.path().join("appdata");
        fs::create_dir(&appdata).unwrap();
        let corpus = dir.path().join("corpus");
        let run = child(&source, &corpus, &appdata, caps);
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        (dir, corpus, jobs)
    }

    fn entries_of(corpus: &Path, name: &str) -> Vec<String> {
        let (_, body, _) = read(&corpus.join(name).join("corpus.json"));
        let mut v: Vec<String> = body["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["input"].as_str().unwrap().to_owned())
            .collect();
        v.sort();
        v
    }

    /// The first of `group` by the seeded rank (ties by path), found without sorting the group.
    fn rank_winner(group: &[&str]) -> String {
        let seed = 20261127;
        group
            .iter()
            .min_by_key(|p| (sample_rank(seed, &p.to_lowercase()), p.to_string()))
            .unwrap()
            .to_string()
    }

    #[test]
    fn a_cap_of_one_keeps_the_ranked_winner_of_each_stratum() {
        let (_dir, corpus, _) =
            run_capped(&[("SDC_MIPQ_PER_SUBTYPE", "1"), ("SDC_MIPQ_CUTOUT_CAP", "1")]);
        let names = |dir: &str, stem: &str| -> Vec<String> {
            (0..4)
                .map(|i| format!("textures/{dir}/{stem}{i}.png"))
                .collect()
        };
        let winner = |dir: &str, stem: &str| {
            let all = names(dir, stem);
            rank_winner(&all.iter().map(String::as_str).collect::<Vec<_>>())
        };
        let mut want_colour = vec![winner("clutter", "c"), winner("landscape", "l")];
        want_colour.sort();
        assert_eq!(entries_of(&corpus, "colour"), want_colour);
        let mut want_cutout = vec![winner("plants", "leaf"), winner("hair", "hair")];
        want_cutout.sort();
        assert_eq!(entries_of(&corpus, "cutout"), want_cutout);
        // The cap would pick a different file if it took the first by name rather than by rank.
        let first_by_name = |dir: &str, stem: &str| format!("textures/{dir}/{stem}0.png");
        assert!([
            ("clutter", "c"),
            ("landscape", "l"),
            ("plants", "leaf"),
            ("hair", "hair")
        ]
        .iter()
        .any(|(d, s)| winner(d, s) != first_by_name(d, s)));
        // The counts are those before the cap, and the 32x20 files are in no stratum.
        let (_, cutout, _) = read(&corpus.join("cutout/corpus.json"));
        assert_eq!(cutout["candidates"], json!({"foliage": 4, "hair": 4}));
        let (_, colour, _) = read(&corpus.join("colour/corpus.json"));
        for (body, wide) in [(&colour, "wide.png"), (&cutout, "leafwide.png")] {
            let dropped = body["dropped"].as_array().unwrap();
            assert!(dropped
                .iter()
                .any(|d| d["input"].as_str().unwrap().ends_with(wide)
                    && d["why"].as_str().unwrap().contains("32x20")));
        }
    }

    #[test]
    fn an_empty_stratum_still_gets_its_files() {
        let (_dir, corpus, _) = run_capped(&[("SDC_MIPQ_CUTOUT_CAP", "0")]);
        assert!(entries_of(&corpus, "cutout").is_empty());
        assert!(!entries_of(&corpus, "colour").is_empty());
        let toml = fs::read_to_string(corpus.join("cutout/sdc.toml")).unwrap();
        assert!(toml.trim().is_empty(), "{toml}");
        let (head, cutout, text) = read(&corpus.join("cutout/corpus.json"));
        assert_eq!(head["corpus"], "cutout");
        // The counts are those before the cap.
        assert_eq!(cutout["candidates"], json!({"foliage": 4, "hair": 4}));
        assert!(read_corpus_entries(&text).is_empty());
    }

    #[test]
    fn a_corpus_inside_the_source_is_refused_before_anything_is_made() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("src");
        crate::profile_fixture::write_project(&source).unwrap();
        let appdata = dir.path().join("appdata");
        fs::create_dir(&appdata).unwrap();
        for corpus in [
            source.join("new/corpus"),
            source.join("corpus"),
            source.clone(),
        ] {
            let before = fs::read_dir(&source).unwrap().count();
            let run = child(&source, &corpus, &appdata, &[]);
            assert!(!run.status.success(), "{}", corpus.display());
            let err = String::from_utf8_lossy(&run.stderr);
            assert!(err.contains("is the source or inside it"), "{err}");
            assert_eq!(fs::read_dir(&source).unwrap().count(), before);
            assert!(!source.join("new").exists());
            assert!(!source.join("corpus").exists());
        }
        // A sibling is not inside (the check alone: nothing is built).
        assert!(!inside(&source, &dir.path().join("elsewhere/corpus")));
    }
}
