//! Builds the colour and cutout mip quality corpora from a source corpus (test only).
//!
//! The extra cutout sources (`mo2`, `hair-lib`, `hair-atlas`) are added further down, each with its own cost line.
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
    cutout_eligible(job) && alpha_is_cutout(alpha, 127)
}

/// The share of texels passing `gt` at `threshold`.
fn pass_share(alpha: &[u8], threshold: u8) -> f64 {
    alpha.iter().filter(|&&a| a > threshold).count() as f64 / alpha.len().max(1) as f64
}

/// The alpha rules of a cutout, with no job: near-binary (at least 90 %) and 2 % to 98 % passing at `threshold`.
pub(crate) fn alpha_is_cutout(alpha: &[u8], threshold: u8) -> bool {
    near_binary_share(alpha) >= 0.9 && (0.02..=0.98).contains(&pass_share(alpha, threshold))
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
            // shortcut: a path that reaches the source through another name for it (an SMB share of the same folder, a
            // junction made after this check) keeps its own prefix, upgrade if a corpus is ever built through one.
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

// ---- The extra cutout sources (Task 5, Note LX3) ----
//
// Four sources feed the cutout corpus: the source corpus's own files (`t10k`, above), the textures that the meshes of
// an MO2 instance decide are cutouts (`mo2`), a library of DDS hair textures (`hair-lib`) and a set of PNG hair
// atlases (`hair-atlas`). The last three are owner data, read only, and named by an environment variable or an
// argument, never in code. Each source's textures are written as PNG under `cutout/<source>/`, its sub-type is that
// of the PNG planned alone, and it adds `[files]` pins, `entries`, `dropped` and `replan_mismatch` to the existing
// `cutout/corpus.json` and `cutout/sdc.toml`.
//
// Cost: test-only. `mo2` lists every enabled mod's loose meshes and textures once, reads each winning NIF once (the
// scan of its shapes) and decodes mip 0 of each candidate texture until its class is full. A folder source lists the
// files once and decodes one file at a time, in sample order, until its cap; each accepted or examined file is planned
// once alone.
use crate::config::AlphaPolicy;
use crate::shader::{mesh_alpha_policy, MeshAlpha};

const CUTOUT_CAP: usize = 200;
/// The threshold of a cutout whose mesh gives none, and of the folder sources (the engine's default).
const DEFAULT_THRESHOLD: u8 = 127;
/// The sources whose entries count toward a class's cap when the MO2 source fills it up.
const FILL_SOURCES: [&str; 2] = ["t10k", "mo2"];

/// The enabled mods of an MO2 profile, lowest priority first (`modlist.txt` lists the highest first; a `+` line is
/// enabled, `-` is not, `*` is a separator).
pub(crate) fn enabled_mods(profile_dir: &Path, mods_dir: &Path) -> Vec<PathBuf> {
    let file = profile_dir.join("modlist.txt");
    let text = fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let mut mods: Vec<PathBuf> = text
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|l| l.trim_end().strip_prefix('+'))
        .map(|name| mods_dir.join(name))
        .collect();
    mods.reverse();
    mods
}

/// One walk or read failure kept in `corpus.json` under `scan_errors`: where, and why.
fn scan_error(source: &str, path: &Path, why: impl std::fmt::Display) -> Value {
    json!({"source": source, "path": path.display().to_string(), "why": why.to_string()})
}

/// One entry of a mod's top level: its path, and whether it is the game folder looked for (a folder, through a link) or
/// why that could not be told. An entry with another name is `Ok(false)`.
struct Top {
    path: PathBuf,
    is_dir: std::io::Result<bool>,
}

/// The game folders among a mod's top-level entries, and one scan error for each entry that could not be read or
/// typed (the mod's walk would otherwise lose a winning folder without a trace).
fn game_folders(
    mod_dir: &Path,
    entries: impl Iterator<Item = std::io::Result<Top>>,
) -> (Vec<PathBuf>, Vec<Value>) {
    let (mut folders, mut errors) = (vec![], vec![]);
    for entry in entries {
        match entry {
            Ok(Top {
                path,
                is_dir: Ok(true),
            }) => folders.push(path),
            Ok(Top {
                is_dir: Ok(false), ..
            }) => {}
            Ok(Top {
                path,
                is_dir: Err(e),
            }) => errors.push(scan_error("mo2", &path, e)),
            Err(e) => errors.push(scan_error("mo2", mod_dir, e)),
        }
    }
    (folders, errors)
}

/// The loose files of `ext` below each mod's `sub` folder (found without regard to case, as the game folder may be
/// `Textures`), by game path (lower-cased ASCII, `/`), each to the file of the last mod that has it, and the walk
/// errors met on the way.
pub(crate) fn winning_files(
    mods: &[PathBuf],
    sub: &str,
    ext: &[&str],
) -> (BTreeMap<String, PathBuf>, Vec<Value>) {
    let (mut won, mut errors) = (BTreeMap::new(), vec![]);
    for m in mods {
        let mut bases = match fs::read_dir(m) {
            Ok(top) => {
                let (bases, top_errors) = game_folders(
                    m,
                    top.map(|entry| {
                        entry.map(|e| {
                            let named = e.file_name().to_string_lossy().eq_ignore_ascii_case(sub);
                            // `metadata` looks through a link: a linked `textures` folder is still the folder.
                            Top {
                                is_dir: if named {
                                    fs::metadata(e.path()).map(|t| t.is_dir())
                                } else {
                                    Ok(false)
                                },
                                path: e.path(),
                            }
                        })
                    }),
                );
                errors.extend(top_errors);
                bases
            }
            Err(e) => {
                errors.push(scan_error("mo2", m, e));
                continue;
            }
        };
        bases.sort();
        for base in bases {
            for e in walkdir::WalkDir::new(&base).into_iter() {
                let e = match e {
                    Ok(e) => e,
                    Err(e) => {
                        errors.push(scan_error("mo2", e.path().unwrap_or(&base), &e));
                        continue;
                    }
                };
                let wanted = e.file_type().is_file()
                    && e.path()
                        .extension()
                        .and_then(|x| x.to_str())
                        .is_some_and(|x| ext.iter().any(|w| w.eq_ignore_ascii_case(x)));
                if wanted {
                    let game = format!("{sub}/{}", rel_of(&base, e.path())).to_ascii_lowercase();
                    won.insert(game, e.into_path());
                }
            }
        }
    }
    (won, errors)
}

/// For each texture, the alpha properties of the slot-0 shapes that use it, read from the winning NIF of each mesh
/// game path only (`read` is the NIF reader in the run), and the meshes `read` could not read, with the reason.
pub(crate) fn mesh_evidence(
    winning_nifs: &BTreeMap<String, PathBuf>,
    read: impl Fn(&Path) -> Result<Vec<(String, MeshAlpha)>, String> + Sync,
) -> (BTreeMap<String, Vec<MeshAlpha>>, Vec<Value>) {
    let files: Vec<&PathBuf> = winning_nifs.values().collect();
    let rows: Vec<Result<Vec<(String, MeshAlpha)>, String>> =
        files.par_iter().map(|p| read(p)).collect();
    let mut by_texture = BTreeMap::<String, Vec<MeshAlpha>>::new();
    let mut errors = vec![];
    for (file, row) in files.iter().zip(rows) {
        match row {
            Ok(row) => {
                for (texture, alpha) in row {
                    by_texture
                        .entry(texture.to_ascii_lowercase())
                        .or_default()
                        .push(alpha);
                }
            }
            Err(why) => errors.push(scan_error("mo2", file, why)),
        }
    }
    (by_texture, errors)
}

/// The lighting shapes of one NIF as (slot-0 texture, alpha property); a shape without the property is all false.
/// A Skyrim LE mesh gives no rows; a file that cannot be read or parsed, or a panic in the reader, is an `Err`.
fn read_nif_alpha(path: &Path) -> Result<Vec<(String, MeshAlpha)>, String> {
    let bytes = fs::read(path).map_err(|e| format!("read failed: {e}"))?;
    // shortcut: the whole `nif::scan::scan` runs for each winning mesh, though only the shapes' alpha is wanted; this
    // is a one-time corpus build, so a bounded header-only read is not worth it (MQ-C10), upgrade if it ever runs often.
    let scan = std::panic::catch_unwind(|| nif::scan::scan(&bytes))
        .map_err(|p| {
            let text = p.downcast_ref::<&str>().map(|s| (*s).to_owned());
            format!(
                "the NIF reader panicked: {}",
                text.or_else(|| p.downcast_ref::<String>().cloned())
                    .unwrap_or_default()
            )
        })?
        .map_err(|e| format!("parse failed: {e}"))?;
    if scan.le_mesh {
        return Ok(vec![]);
    }
    let rows = scan
        .shapes
        .iter()
        .filter_map(|row| {
            let nif::scan::Shader::Lighting(_, slots) = &row.shader else {
                return None;
            };
            let texture = slots.first().filter(|t| !t.norm.is_empty())?;
            let alpha = row.alpha.as_ref().map_or(
                MeshAlpha {
                    blend: false,
                    test: false,
                    threshold: 0,
                },
                |a| MeshAlpha {
                    blend: a.blend(),
                    test: a.test(),
                    threshold: a.threshold,
                },
            );
            Some((texture.norm.clone(), alpha))
        })
        .collect();
    Ok(rows)
}

/// The pin the shapes decide: only a cutout or a cutout with blend is a cutout texture, the threshold 127 when the
/// shapes give none.
pub(crate) fn mesh_pin(shapes: &[MeshAlpha]) -> Option<(AlphaPolicy, u8)> {
    match mesh_alpha_policy(shapes)? {
        (p @ (AlphaPolicy::Cutout | AlphaPolicy::CutoutBlend), t) => {
            Some((p, t.unwrap_or(DEFAULT_THRESHOLD)))
        }
        _ => None,
    }
}

/// One `[files."<rel_path>"]` block, `rel_path` relative to the cutout corpus root (the engine matches `[files]` keys
/// against the project-relative path).
pub(crate) fn pin_entry(
    rel_path: &str,
    subtype: &str,
    policy: AlphaPolicy,
    threshold: u8,
) -> String {
    format!(
        "[files.{}]\nsubtype = \"{subtype}\"\nalpha.policy = {}\nalpha.threshold = {threshold}\n",
        serde_json::to_string(rel_path).unwrap(),
        serde_json::to_string(&policy).unwrap(),
    )
}

type Pin = (String, String, AlphaPolicy, u8);

/// `text` (an `sdc.toml`) followed by the pins' blocks.
fn with_pins(mut text: String, pins: &[Pin]) -> String {
    if !text.is_empty() && !text.ends_with('\n') && !pins.is_empty() {
        text.push('\n');
    }
    for (rel, subtype, policy, threshold) in pins {
        text += &pin_entry(rel, subtype, *policy, *threshold);
    }
    text
}

/// `text` without the `[files."<prefix>..."]` blocks `pin_entry` wrote (a block runs to the next table header).
fn without_pins(text: &str, prefix: &str) -> String {
    let header = format!("[files.\"{prefix}");
    let mut skipping = false;
    let mut kept = String::new();
    for line in text.split_inclusive('\n') {
        if line.starts_with('[') {
            skipping = line.starts_with(&header);
        }
        if !skipping {
            kept += line;
        }
    }
    kept
}

/// Appends the pins to the corpus's `sdc.toml` (written atomically): the writer of the extra sources' pins.
pub(crate) fn append_pins(corpus: &Path, pins: &[Pin]) -> std::io::Result<()> {
    if pins.is_empty() {
        return Ok(());
    }
    let file = corpus.join("sdc.toml");
    let text = with_pins(fs::read_to_string(&file)?, pins);
    crate::dds::write_atomic(&file, text.as_bytes())
}

/// Width and height from the header alone: a DDS's first 128 bytes, a PNG's header; `None` when it cannot be read
/// (the decode then says why).
fn header_dims(path: &Path) -> Option<(u32, u32)> {
    if !is_dds(path) {
        return image::image_dimensions(path).ok();
    }
    let mut head = [0u8; 128];
    std::io::Read::read_exact(&mut fs::File::open(path).ok()?, &mut head).ok()?;
    let u = |i: usize| u32::from_le_bytes(head[i..i + 4].try_into().unwrap());
    (&head[..4] == b"DDS " && u(12) > 0 && u(16) > 0).then(|| (u(16), u(12)))
}

fn is_dds(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dds"))
}

/// Mip 0 of a `.dds` (through `texcore::dds` and the engine's block decoders; not a cubemap or an HDR format) or a
/// `.png` (`image`), as RGBA8 codes.
pub(crate) fn read_mip0_rgba8(path: &Path) -> Result<(u32, u32, Vec<[u8; 4]>), String> {
    if !is_dds(path) {
        let img = image::open(path).map_err(|e| e.to_string())?.to_rgba8();
        let (w, h) = img.dimensions();
        return Ok((w, h, img.pixels().map(|p| p.0).collect()));
    }
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let dds = crate::dds::read_dds(&bytes).map_err(|e| e.to_string())?;
    if dds.is_cubemap {
        return Err("a cubemap".to_owned());
    }
    let (w, h, range) = dds
        .levels
        .first()
        .cloned()
        .ok_or_else(|| "no mip levels".to_owned())?;
    match crate::decode::decode_level(dds.format, w, h, &dds.data[range]) {
        Ok(crate::decode::Decoded::Ldr(px)) => Ok((w, h, px)),
        Ok(crate::decode::Decoded::Hdr(_)) => Err("an HDR format".to_owned()),
        Err(e) => Err(e.to_string()),
    }
}

/// `path` without its last extension (a dot in a folder name is not one).
fn without_extension(path: &str) -> &str {
    let name_at = path.rfind('/').map_or(0, |i| i + 1);
    path[name_at..]
        .rfind('.')
        .map_or(path, |dot| &path[..name_at + dot])
}

/// A texture's path in the cutout corpus: `textures/x/Leaf.dds` is `mo2/textures/x/leaf.png`, so the token rules never
/// see `dds`.
fn mo2_rel(game_path: &str) -> String {
    format!(
        "mo2/{}.png",
        without_extension(&game_path.to_ascii_lowercase())
    )
}

/// The target size of each folder's share: a folder never gets more than it has, the rest is shared out evenly (the
/// remainder to the smaller folders first).
fn shares(avail: &[usize], cap: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..avail.len()).collect();
    order.sort_by_key(|&i| (avail[i], i));
    let mut quota = vec![0; avail.len()];
    let mut rest = cap;
    for (n, &i) in order.iter().enumerate() {
        quota[i] = avail[i].min(rest.div_ceil(order.len() - n));
        rest -= quota[i];
    }
    quota
}

/// Takes at most `cap` accepted files, spread evenly over the folders (`sizes[i]` files each, tried in their own order
/// by `accept(folder, file)`, which is called only for a file that may still be taken). The quotas are computed once,
/// from the folder sizes. A rejected file is replaced by the next of its folder; the quota a folder could not fill is
/// then given out in one more pass, one file at a time over the folders in turn, never above `cap` in all. Returns
/// each folder's accepted file indices.
fn spread_pick(
    sizes: &[usize],
    cap: usize,
    mut accept: impl FnMut(usize, usize) -> bool,
) -> Vec<Vec<usize>> {
    let n = sizes.len();
    let quota = shares(sizes, cap);
    let mut next = vec![0; n];
    let mut got: Vec<Vec<usize>> = vec![vec![]; n];
    let mut try_next = |i: usize, got: &mut Vec<Vec<usize>>, next: &mut Vec<usize>| {
        while next[i] < sizes[i] {
            let k = next[i];
            next[i] += 1;
            if accept(i, k) {
                got[i].push(k);
                return true;
            }
        }
        false
    };
    for i in 0..n {
        while got[i].len() < quota[i] && try_next(i, &mut got, &mut next) {}
    }
    let mut left = cap.saturating_sub(got.iter().map(Vec::len).sum());
    let mut progress = left > 0;
    while progress && left > 0 {
        progress = false;
        for i in 0..n {
            if left > 0 && try_next(i, &mut got, &mut next) {
                left -= 1;
                progress = true;
            }
        }
    }
    got
}

/// Where a candidate PNG is planned on its own: a scratch project holding that one file.
struct Alone {
    dir: tempfile::TempDir,
}

impl Alone {
    fn new() -> Alone {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("in")).unwrap();
        Alone { dir }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join("in").join(rel)
    }

    /// The sub-type of the staged PNG at `rel` planned with no pin and no `--set`, when it is a mesh-alpha colour type.
    fn subtype(&self, rel: &str) -> Result<Subtype, String> {
        let root = self.dir.path().join("in");
        let planned = plan(&root, &self.dir.path().join("out"), "");
        let job = planned
            .jobs
            .iter()
            .find(|j| rel_of(&root, &j.input) == rel)
            .ok_or_else(|| "the plan has no job for it".to_owned())?;
        // Unpinned, a cutout candidate waits for its alpha meaning: the pin the entry gets settles that, so only a
        // sub-type nobody confirmed (or any other state) is a reason to drop.
        let only_alpha_meaning = matches!(&job.status,
            JobStatus::Unresolved { needs, .. } if needs.as_slice() == [crate::policy::Need::AlphaMeaning]);
        if job.status != JobStatus::Ready && !only_alpha_meaning {
            return Err(format!("not ready: {:?}", job.status));
        }
        if !cutout_eligible(job) {
            return Err(format!(
                "sub-type {} is not a mesh-alpha colour type",
                job.profile.subtype.id()
            ));
        }
        Ok(job.profile.subtype)
    }

    /// Moves the staged PNG to `dest`.
    fn take(&self, rel: &str, dest: &Path) {
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::copy(self.path(rel), dest).unwrap();
        fs::remove_file(self.path(rel)).unwrap();
    }
}

/// Decides one candidate texture: a power-of-two size (from the header), a decodable mip 0, the alpha rules of a
/// cutout at `threshold`, and a mesh-alpha colour sub-type for the PNG planned alone. Ok leaves the PNG staged at
/// `rel` in `alone` (a lossless PNG source is copied as it is, a DDS is written as PNG); Err is the drop's reason.
fn qualify(alone: &Alone, rel: &str, src: &Path, threshold: u8) -> Result<Subtype, String> {
    if let Some((w, h)) = header_dims(src).filter(|&d| !power_of_two(d)) {
        return Err(format!("not a power of two ({w}x{h})"));
    }
    let (w, h, px) = read_mip0_rgba8(src).map_err(|e| format!("decode failed: {e}"))?;
    let alpha: Vec<u8> = px.iter().map(|p| p[3]).collect();
    if !alpha_is_cutout(&alpha, threshold) {
        return Err(format!(
            "alpha is not a near-binary cutout at threshold {threshold} (near-binary {:.3}, passing {:.3})",
            near_binary_share(&alpha),
            pass_share(&alpha, threshold)
        ));
    }
    let staged = alone.path(rel);
    fs::create_dir_all(staged.parent().unwrap()).unwrap();
    if is_dds(src) {
        let flat: Vec<u8> = px.iter().flatten().copied().collect();
        image::RgbaImage::from_raw(w, h, flat)
            .unwrap()
            .save(&staged)
            .map_err(|e| format!("write failed: {e}"))?;
    } else {
        fs::copy(src, &staged).map_err(|e| format!("write failed: {e}"))?;
    }
    alone.subtype(rel).inspect_err(|_| {
        let _ = fs::remove_file(&staged);
    })
}

struct Added {
    /// Relative to the cutout corpus root.
    rel: String,
    class: &'static str,
    subtype: Subtype,
    policy: AlphaPolicy,
    threshold: u8,
    source: &'static str,
}

/// Whether `corpus.json` records `source`: an entry of it, or its note in `extra_sources` (an addition that found
/// nothing it could take is recorded by its drops and its note).
fn recorded(dir: &Path, source: &str) -> bool {
    let (_, body) = read_corpus(dir);
    let has = |field: &str| {
        body[field]
            .as_array()
            .is_some_and(|v| v.iter().any(|e| e["source"] == source))
    };
    has("entries") || has("extra_sources")
}

/// The folder a source's additions are staged in until they are recorded: inside the corpus root, beside `cutout`.
fn staging_dir(corpus_root: &Path, source: &str) -> PathBuf {
    corpus_root.join(format!("_staging-{source}"))
}

/// Makes the corpus consistent after an addition of `source` that stopped part way. `corpus.json` is written after
/// `sdc.toml` and before the staged folder moves in. A staging folder of a source `corpus.json` does not record is
/// removed with the pins `sdc.toml` already holds for it; one of a recorded source is moved into place.
fn recover_interrupted(corpus_root: &Path, source: &str) {
    let staging = staging_dir(corpus_root, source);
    if !staging.exists() {
        return;
    }
    // shortcut: the folder's name is the only evidence that Tessalith made it; `check_roots` keeps every source root out
    // of the corpus root, but a folder someone else put there is removed too. Upgrade with a marker file if a corpus
    // root is ever shared.
    let dir = corpus_root.join("cutout");
    let staged = staging.join(source);
    if recorded(&dir, source) {
        if staged.exists() && !dir.join(source).exists() {
            fs::rename(&staged, dir.join(source)).unwrap();
        }
    } else {
        let file = dir.join("sdc.toml");
        let text = fs::read_to_string(&file).unwrap();
        let kept = without_pins(&text, &format!("{source}/"));
        if kept != text {
            crate::dds::write_atomic(&file, kept.as_bytes()).unwrap();
        }
    }
    fs::remove_dir_all(&staging).unwrap();
}

/// The sources that stage their additions.
const STAGED_SOURCES: [&str; 3] = ["mo2", HAIR_LIB.name, HAIR_ATLAS.name];

/// Finishes or rolls back the staging folder of every source, whichever source this run adds: the first thing a run
/// does after `check_roots`, before any quota or early return can skip it.
fn recover_all(corpus_root: &Path) {
    for source in STAGED_SOURCES {
        recover_interrupted(corpus_root, source);
    }
}

/// Panics when `source` is already in the corpus: its pins would be a second `[files]` table of the same key.
fn refuse_a_second_run(corpus_root: &Path, source: &str) {
    let dir = corpus_root.join("cutout");
    assert!(
        !dir.join(source).exists() && !recorded(&dir, source),
        "{source} is already in {}",
        dir.display()
    );
}

/// The header line and the JSON body of `<dir>/corpus.json`.
fn read_corpus(dir: &Path) -> (String, Value) {
    let file = dir.join("corpus.json");
    let text = fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let (header, body) = text.split_once('\n').expect("a header line");
    (header.to_owned(), serde_json::from_str(body).unwrap())
}

/// One source's additions, staged in `_staging-<source>/<source>/` (with their own `sdc.toml` of the new pins, so the
/// staged project can be planned alone: a pin is per file, and the files of a source share no folder with another's).
/// `commit` writes the corpus's `sdc.toml` and `corpus.json` atomically, then moves the folder into `cutout/`.
struct Stage {
    corpus_root: PathBuf,
    source: &'static str,
    dir: PathBuf,
    added: Vec<Added>,
    /// The re-plan of each added file: the entry's output key, or why it is not an entry.
    verdicts: Vec<Result<String, String>>,
}

impl Stage {
    /// Cleans up an interrupted earlier run, refuses a source that is already in the corpus, and makes the folder.
    fn open(corpus_root: &Path, source: &'static str) -> Stage {
        recover_interrupted(corpus_root, source);
        refuse_a_second_run(corpus_root, source);
        let dir = staging_dir(corpus_root, source);
        fs::create_dir_all(&dir).unwrap();
        Stage {
            corpus_root: corpus_root.to_owned(),
            source,
            dir,
            added: vec![],
            verdicts: vec![],
        }
    }

    fn add(&mut self, a: Added) {
        self.added.push(a);
    }

    fn pins(&self) -> Vec<Pin> {
        self.added
            .iter()
            .map(|a| {
                (
                    a.rel.clone(),
                    a.subtype.id().to_owned(),
                    a.policy,
                    a.threshold,
                )
            })
            .collect()
    }

    /// Plans the staged project with the corpus's own `sdc.toml` and the pins of everything added so far, which is the
    /// `sdc.toml` the corpus will hold (an `[inputs]` alias already in it renames an output), as the builder re-plans
    /// a corpus: a file that is not ready or whose sub-type moved is not an entry.
    fn settle(&mut self) {
        let corpus_toml = self.corpus_root.join("cutout/sdc.toml");
        let merged = with_pins(fs::read_to_string(&corpus_toml).unwrap(), &self.pins());
        crate::dds::write_atomic(&self.dir.join("sdc.toml"), merged.as_bytes()).unwrap();
        let replan = plan(&self.dir, &self.corpus_root.join("_plan"), "");
        let inputs = crate::presets::ConfigFile::load(&self.dir.join("sdc.toml"))
            .unwrap()
            .inputs;
        let by_rel: BTreeMap<String, &ResolvedJob> = replan
            .jobs
            .iter()
            .map(|j| (rel_of(&self.dir, &j.input), j))
            .collect();
        self.verdicts = self
            .added
            .iter()
            .map(|a| {
                let job = by_rel.get(&a.rel).copied();
                match replan_verdict(a.subtype, job) {
                    Some(why) => Err(why),
                    None => Ok(output_key(
                        &replan.request.output_root,
                        &self.destination_output(
                            a,
                            &inputs,
                            &replan.request.output_root,
                            &job.unwrap().output,
                        ),
                    )),
                }
            })
            .collect();
    }

    /// The output the corpus's own plan writes for `a`: the staged plan sees only the staged files, so an alias that
    /// names a file already in `cutout/` is accepted there but refused in the destination, which keeps the input's name.
    /// The planner's occupied-name rule (`discover::apply_read_as`) on the alias as written: a file of `cutout/` is
    /// already that name, a folder is not.
    fn destination_output(
        &self,
        a: &Added,
        inputs: &BTreeMap<String, crate::presets::ReadAs>,
        output_root: &Path,
        staged: &Path,
    ) -> PathBuf {
        let Some(read_as) = inputs
            .iter()
            .find(|(key, _)| crate::overrides::path_key_matches(key, &a.rel))
            .map(|(_, r)| r)
        else {
            return staged.to_owned();
        };
        let alias = read_as.path.trim().replace('\\', "/");
        let alias = alias.trim_start_matches("./");
        let ext = Path::new(&a.rel).extension().unwrap_or_default();
        let named = Path::new(alias);
        let with_ext = if named
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        {
            named.to_owned()
        } else {
            PathBuf::from(format!("{alias}.{}", ext.to_string_lossy()))
        };
        if self.corpus_root.join("cutout").join(with_ext).is_file() {
            output_root.join(Path::new(&a.rel).with_extension("dds"))
        } else {
            staged.to_owned()
        }
    }

    /// The staged files of `class` that re-planned as pinned (as of the last `settle`).
    fn entries_of(&self, class: &str) -> usize {
        self.added
            .iter()
            .zip(&self.verdicts)
            .filter(|(a, v)| a.class == class && v.is_ok())
            .count()
    }

    /// Adds the entries, the counts, the drops, the scan errors and the copies that did not re-plan as pinned to
    /// `corpus.json`, the pins to `sdc.toml`, and moves the staged folder into `cutout/`. With nothing added, nothing
    /// dropped and no scan error nothing in the corpus is touched. Returns the number of entries added.
    fn commit(mut self, dropped: Vec<Value>, scan_errors: Vec<Value>, note: Value) -> usize {
        if self.added.is_empty() && dropped.is_empty() && scan_errors.is_empty() {
            fs::remove_dir_all(&self.dir).unwrap();
            return 0;
        }
        if self.verdicts.len() != self.added.len() {
            self.settle();
        }
        let dir = self.corpus_root.join("cutout");
        let (header, mut body) = read_corpus(&dir);
        let (mut entries, mut mismatch) = (vec![], vec![]);
        for (a, verdict) in self.added.iter().zip(&self.verdicts) {
            match verdict {
                Err(why) => mismatch.push(json!({"input": a.rel, "why": why})),
                Ok(output) => {
                    let n = &mut body["counts"][a.class][a.subtype.id()];
                    *n = json!(n.as_u64().unwrap_or(0) + 1);
                    entries.push(json!({
                        "output": output,
                        "input": a.rel,
                        "class": a.class,
                        "subtype": a.subtype.id(),
                        "source": a.source,
                    }));
                }
            }
        }
        let n = entries.len();
        for (field, new) in [
            ("entries", entries),
            ("dropped", dropped),
            ("replan_mismatch", mismatch),
            ("scan_errors", scan_errors),
            ("extra_sources", vec![note]),
        ] {
            match body[field].as_array_mut() {
                Some(v) => v.extend(new),
                None if new.is_empty() => {}
                None => body[field] = json!(new),
            }
        }
        let mut file = header;
        file.push('\n');
        file += &serde_json::to_string_pretty(&body).unwrap();
        // sdc.toml first, corpus.json (the record) second, the files last: a stop before the record is undone from
        // the staging folder, a stop after it is finished from it (`recover_interrupted`).
        let toml = dir.join("sdc.toml");
        let text = with_pins(fs::read_to_string(&toml).unwrap(), &self.pins());
        crate::dds::write_atomic(&toml, text.as_bytes()).unwrap();
        crate::dds::write_atomic(&dir.join("corpus.json"), file.as_bytes()).unwrap();
        let staged = self.dir.join(self.source);
        if staged.exists() {
            fs::rename(&staged, dir.join(self.source)).unwrap();
        }
        fs::remove_dir_all(&self.dir).unwrap();
        n
    }
}

/// A read-only source folder of `ext` files, class hair.
struct Folder {
    name: &'static str,
    ext: &'static str,
    cap: usize,
}
const HAIR_LIB: Folder = Folder {
    name: "hair-lib",
    ext: "dds",
    cap: 300,
};
const HAIR_ATLAS: Folder = Folder {
    name: "hair-atlas",
    ext: "png",
    cap: 150,
};

/// Panics unless every root is a folder that neither holds nor lies inside the corpus root (`cutout/` and the staging
/// folders beside it) or another root. Reads nothing but paths, so a run checks all its roots before it writes or
/// recovers anything.
fn check_roots(corpus_root: &Path, roots: &[&Path]) {
    for (i, root) in roots.iter().enumerate() {
        assert!(root.is_dir(), "{}: not a folder", root.display());
        assert!(
            !inside(root, corpus_root) && !inside(corpus_root, root),
            "{} overlaps the corpus ({})",
            root.display(),
            corpus_root.display()
        );
        for other in &roots[i + 1..] {
            assert!(
                !inside(root, other) && !inside(other, root),
                "{} overlaps {}",
                root.display(),
                other.display()
            );
        }
    }
}

/// A source's run limit: the requested number, never above the source's own maximum.
fn run_cap(requested: u64, ceiling: usize) -> usize {
    usize::try_from(requested).map_or(ceiling, |r| r.min(ceiling))
}

/// Adds up to `f.cap` hair cutouts from the files below `root`, spread evenly over its first-level folders, each folder
/// in `sample_rank` order, to the corpus at `corpus_root`. Nothing under `root` is written. Returns the number added.
fn add_folder_source(corpus_root: &Path, root: &Path, f: &Folder, seed: u64) -> usize {
    check_roots(corpus_root, &[root]);
    let mut stage = Stage::open(corpus_root, f.name);
    let mut folders = BTreeMap::<String, Vec<(String, PathBuf)>>::new();
    let mut scan_errors = vec![];
    for e in walkdir::WalkDir::new(root).sort_by_file_name() {
        let e = match e {
            Ok(e) => e,
            Err(e) => {
                scan_errors.push(scan_error(f.name, e.path().unwrap_or(root), &e));
                continue;
            }
        };
        let wanted = e.file_type().is_file()
            && e.path()
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case(f.ext));
        if !wanted {
            continue;
        }
        let rel = rel_of(root, e.path());
        let folder = rel.split_once('/').map_or("", |(d, _)| d).to_owned();
        folders
            .entry(folder)
            .or_default()
            .push((rel, e.into_path()));
    }
    for files in folders.values_mut() {
        files.sort_by_cached_key(|(rel, _)| {
            (sample_rank(seed, &rel.to_ascii_lowercase()), rel.clone())
        });
    }
    let lists: Vec<&Vec<(String, PathBuf)>> = folders.values().collect();
    let sizes: Vec<usize> = lists.iter().map(|l| l.len()).collect();
    let alone = Alone::new();
    let mut dropped = vec![];
    let picked = spread_pick(&sizes, f.cap, |folder, file| {
        let (rel, path) = &lists[folder][file];
        let out_rel = format!("{}/{}.png", f.name, without_extension(rel));
        match qualify(&alone, &out_rel, path, DEFAULT_THRESHOLD) {
            Ok(subtype) => {
                alone.take(&out_rel, &stage.dir.join(&out_rel));
                stage.add(Added {
                    rel: out_rel,
                    class: "hair",
                    subtype,
                    policy: AlphaPolicy::Cutout,
                    threshold: DEFAULT_THRESHOLD,
                    source: f.name,
                });
                true
            }
            Err(why) => {
                dropped.push(
                    json!({"input": format!("{}/{rel}", f.name), "source": f.name, "why": why}),
                );
                false
            }
        }
    });
    let per_folder: BTreeMap<&str, usize> = folders
        .keys()
        .zip(&picked)
        .map(|(k, v)| (k.as_str(), v.len()))
        .collect();
    for (folder, n) in &per_folder {
        eprintln!("{}: {folder}: {n} of {}", f.name, folders[*folder].len());
    }
    let note = json!({"source": f.name, "root": root.display().to_string(), "cap": f.cap, "seed": seed,
        "files": folders.values().map(Vec::len).sum::<usize>(), "per_folder": per_folder,
        "added": stage.added.len()});
    let n = stage.commit(dropped, scan_errors, note);
    eprintln!("{}: added {n}", f.name);
    n
}

/// Adds the mesh-decided cutouts: for each class in `wants` (class to the number of entries it still takes), the
/// textures of that class whose shapes pin a cutout (`mesh_pin`) and that have a loose file in `textures`, in
/// `sample_rank` order of their game path, until the class has its number of entries (a copy that does not re-plan as
/// pinned is not one, and the next candidate is tried). Two references to the same output file keep the first by game
/// path; the others go to `dropped`. Returns the number of entries added.
fn add_mesh_textures(
    corpus_root: &Path,
    seed: u64,
    wants: &BTreeMap<&'static str, usize>,
    evidence: &BTreeMap<String, Vec<MeshAlpha>>,
    textures: &BTreeMap<String, PathBuf>,
    scan_errors: Vec<Value>,
) -> usize {
    add_mesh_textures_with(
        corpus_root,
        seed,
        wants,
        (evidence, textures),
        scan_errors,
        &qualify,
    )
}

/// The candidate check: `qualify`'s signature.
type Check<'a> = dyn Fn(&Alone, &str, &Path, u8) -> Result<Subtype, String> + 'a;

/// `add_mesh_textures` with the candidate check given (a test supplies one that pins a wrong sub-type).
fn add_mesh_textures_with(
    corpus_root: &Path,
    seed: u64,
    wants: &BTreeMap<&'static str, usize>,
    (evidence, textures): (
        &BTreeMap<String, Vec<MeshAlpha>>,
        &BTreeMap<String, PathBuf>,
    ),
    scan_errors: Vec<Value>,
    check: &Check<'_>,
) -> usize {
    let mut stage = Stage::open(corpus_root, "mo2");
    let alone = Alone::new();
    let mut dropped = vec![];
    let mut seen = std::collections::BTreeSet::new();
    let mut eligible: Vec<(&String, AlphaPolicy, u8, &PathBuf)> = vec![];
    for (game, shapes) in evidence {
        let Some((policy, threshold)) = mesh_pin(shapes) else {
            continue;
        };
        let Some(file) = textures.get(game) else {
            continue;
        };
        if seen.insert(mo2_rel(game)) {
            eligible.push((game, policy, threshold, file));
        } else {
            dropped.push(json!({"input": game, "source": "mo2", "why": "duplicate output key"}));
        }
    }
    let mut per_class = BTreeMap::<&str, usize>::new();
    for (&class, &want) in wants {
        let mut candidates: Vec<_> = eligible
            .iter()
            .filter(|(game, ..)| cutout_class(&mo2_rel(game)) == class)
            .collect();
        candidates.sort_by_cached_key(|(game, ..)| (sample_rank(seed, game), (*game).clone()));
        let mut next = 0;
        while stage.entries_of(class) < want && next < candidates.len() {
            // Enough copies to fill the class if each re-plans as pinned; the re-plan then says how many did.
            let take = want - stage.entries_of(class);
            let mut copied = 0;
            while copied < take && next < candidates.len() {
                let &(game, policy, threshold, file) = candidates[next];
                next += 1;
                let rel = mo2_rel(game);
                match check(&alone, &rel, file, threshold) {
                    Ok(subtype) => {
                        alone.take(&rel, &stage.dir.join(&rel));
                        stage.add(Added {
                            rel,
                            class,
                            subtype,
                            policy,
                            threshold,
                            source: "mo2",
                        });
                        copied += 1;
                    }
                    Err(why) => {
                        dropped.push(json!({"input": game, "source": "mo2", "why": why}));
                    }
                }
            }
            if copied > 0 {
                stage.settle();
            }
        }
        let n = stage.entries_of(class);
        per_class.insert(class, n);
        if n == 0 {
            eprintln!("{class}: no mesh-decided textures found");
        } else {
            eprintln!("{class}: {n} mesh-decided textures added");
        }
    }
    let note = json!({"source": "mo2", "wants": wants, "added": per_class});
    stage.commit(dropped, scan_errors, note)
}

/// The classes the MO2 source fills (hair and foliage with fewer than 200 candidates in the source corpus, whatever
/// `cap` is) and how many entries each still takes up to `cap`. The entries of the source corpus and of an earlier MO2
/// run count toward the cap; the folder sources' never do, so the result does not depend on which source ran first.
fn mesh_wants(body: &Value, cap: usize) -> BTreeMap<&'static str, usize> {
    let mut wants = BTreeMap::new();
    for class in ["hair", "foliage"] {
        let candidates = body["candidates"][class].as_u64().unwrap_or(0) as usize;
        let have = body["entries"].as_array().map_or(0, |entries| {
            entries
                .iter()
                .filter(|e| e["class"] == class && FILL_SOURCES.iter().any(|s| e["source"] == *s))
                .count()
        });
        if candidates < CUTOUT_CAP && have < cap {
            wants.insert(class, cap - have);
        } else {
            eprintln!("{class}: {candidates} candidates, no mesh-decided textures needed");
        }
    }
    wants
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

fn env_number(name: &str, default: u64) -> u64 {
    std::env::var(name).map_or(default, |s| {
        s.parse().unwrap_or_else(|_| panic!("bad {name}"))
    })
}

#[test]
#[ignore = "needs the MO2 instance: SDC_MIPQ_MO2 and SDC_MIPQ_CORPUS"]
fn add_mesh_cutouts() {
    let required = |name| env_path(name).unwrap_or_else(|| panic!("missing {name}"));
    let (instance, corpus) = (required("SDC_MIPQ_MO2"), required("SDC_MIPQ_CORPUS"));
    let profile = std::env::var("SDC_MIPQ_MO2_PROFILE").unwrap_or_else(|_| "Nexus".to_owned());
    let seed = env_number("SDC_MIPQ_SEED", 20261127);
    let cap = env_number("SDC_MIPQ_CUTOUT_CAP", CUTOUT_CAP as u64) as usize;
    assert!(
        !inside(&instance, &corpus) && !inside(&corpus, &instance),
        "{} overlaps the corpus ({})",
        instance.display(),
        corpus.display()
    );
    // Before the quota can end the run: an addition that stopped is finished or undone first.
    recover_all(&corpus);
    let (_, body) = read_corpus(&corpus.join("cutout"));
    let wants = mesh_wants(&body, cap);
    if wants.is_empty() {
        return;
    }
    let mods = enabled_mods(
        &instance.join("profiles").join(profile),
        &instance.join("mods"),
    );
    let (nifs, mut scan_errors) = winning_files(&mods, "meshes", &["nif"]);
    let (evidence, read_errors) = mesh_evidence(&nifs, read_nif_alpha);
    let (all, texture_errors) = winning_files(&mods, "textures", &["dds", "png"]);
    scan_errors.extend(read_errors);
    scan_errors.extend(texture_errors);
    if !scan_errors.is_empty() {
        eprintln!(
            "mo2: {} scan errors, kept in corpus.json",
            scan_errors.len()
        );
    }
    let textures: BTreeMap<String, PathBuf> = evidence
        .keys()
        .filter_map(|game| {
            let file = all
                .get(game)
                .or_else(|| all.get(&format!("{}.png", without_extension(game))))?;
            Some((game.clone(), file.clone()))
        })
        .collect();
    eprintln!(
        "mo2: {} mods, {} winning meshes, {} textures used, {} with a loose file",
        mods.len(),
        nifs.len(),
        evidence.len(),
        textures.len()
    );
    let n = add_mesh_textures(&corpus, seed, &wants, &evidence, &textures, scan_errors);
    eprintln!("mo2: added {n}");
}

#[test]
#[ignore = "needs a hair library or atlas folder: SDC_MIPQ_HAIR_LIB or SDC_MIPQ_HAIR_ATLAS, and SDC_MIPQ_CORPUS"]
fn add_hair_cutouts() {
    let corpus = env_path("SDC_MIPQ_CORPUS").expect("missing SDC_MIPQ_CORPUS");
    let seed = env_number("SDC_MIPQ_SEED", 20261127);
    let mut configured = vec![];
    for (root_var, cap_var, source) in [
        ("SDC_MIPQ_HAIR_LIB", "SDC_MIPQ_HAIR_LIB_CAP", &HAIR_LIB),
        (
            "SDC_MIPQ_HAIR_ATLAS",
            "SDC_MIPQ_HAIR_ATLAS_CAP",
            &HAIR_ATLAS,
        ),
    ] {
        if let Some(root) = env_path(root_var) {
            // A run may take fewer than the owner's maximum, never more.
            let cap = run_cap(env_number(cap_var, source.cap as u64), source.cap);
            configured.push((
                root,
                Folder {
                    name: source.name,
                    ext: source.ext,
                    cap,
                },
            ));
        }
    }
    assert!(
        !configured.is_empty(),
        "set SDC_MIPQ_HAIR_LIB or SDC_MIPQ_HAIR_ATLAS"
    );
    // Everything is checked before the first source writes: the roots against the corpus and each other, then every
    // interrupted addition is finished or undone (the one of a source this run does not refuse too), then each source
    // against an earlier run.
    let roots: Vec<&Path> = configured.iter().map(|(root, _)| root.as_path()).collect();
    check_roots(&corpus, &roots);
    recover_all(&corpus);
    for (_, folder) in &configured {
        refuse_a_second_run(&corpus, folder.name);
    }
    for (root, folder) in &configured {
        add_folder_source(&corpus, root, folder, seed);
    }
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
            stored_half: false,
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
    fn the_writer_lists_a_copy_whose_pin_does_not_hold_and_keeps_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("src");
        fs::create_dir(&source).unwrap();
        capped_source(&source);
        let jobs = plan(&source, &dir.path().join("plan-out"), "").jobs;
        let job = |file: &str| {
            jobs.iter()
                .find(|j| j.input.ends_with(file))
                .unwrap()
                .clone()
        };
        let good = job("leaf0.png");
        // A height pin on a file with alpha: the copy planned alone is blocked, so the pin is not one it keeps.
        let mut wrong = job("leaf1.png");
        wrong.profile.subtype = Subtype::Height;
        let corpus = dir.path().join("corpus");
        fs::create_dir(&corpus).unwrap();
        let counts = write_corpus(
            &source,
            &corpus,
            1,
            Corpus {
                name: "cutout",
                picks: vec![
                    Pick {
                        job: &good,
                        rel: "textures/plants/leaf0.png".to_owned(),
                        class: "foliage",
                    },
                    Pick {
                        job: &wrong,
                        rel: "textures/plants/leaf1.png".to_owned(),
                        class: "foliage",
                    },
                ],
                dropped: vec![],
                cutout: true,
                candidates: None,
            },
        );
        let (_, body, _) = read(&corpus.join("cutout/corpus.json"));
        let listed = |field: &str| -> Vec<String> {
            body[field]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| e["input"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(listed("entries"), ["textures/plants/leaf0.png"]);
        assert_eq!(listed("replan_mismatch"), ["textures/plants/leaf1.png"]);
        let why = body["replan_mismatch"][0]["why"].as_str().unwrap();
        assert!(why.starts_with("not ready"), "{why}");
        assert_eq!(
            counts,
            BTreeMap::from([(
                "foliage".to_owned(),
                BTreeMap::from([("diffuse".to_owned(), 1)])
            )])
        );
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

    #[test]
    fn a_target_spelled_another_way_is_still_inside_the_source() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("src");
        fs::create_dir(&source).unwrap();
        // A `..` segment through a folder that exists, and one through a folder that does not.
        assert!(inside(&source, &dir.path().join("src/a/../new/corpus")));
        assert!(inside(
            &source,
            &dir.path().join("elsewhere/../src/new/corpus")
        ));
        assert!(!inside(
            &source,
            &dir.path().join("src/../elsewhere/corpus")
        ));
        // The file system folds case on Windows, so another spelling of the source resolves into it.
        if cfg!(windows) {
            let other = dir.path().join("SRC/New/corpus");
            assert!(inside(&source, &other));
            assert!(inside(&dir.path().join("SRC"), &source.join("new")));
        }
    }
}

#[cfg(test)]
mod source_tests {
    use super::*;
    use crate::config::Format;
    use crate::dds::{dds_bytes, DdsDesc, ResolvedHeader};
    use crate::mip_compare::read_corpus_entries;
    use crate::mip_quality::{fixture, named};
    use std::ffi::OsStr;

    const VARS: [&str; 11] = [
        "SDC_MIPQ_SOURCE",
        "SDC_MIPQ_CORPUS",
        "SDC_MIPQ_SEED",
        "SDC_MIPQ_PER_SUBTYPE",
        "SDC_MIPQ_CUTOUT_CAP",
        "SDC_MIPQ_MO2",
        "SDC_MIPQ_MO2_PROFILE",
        "SDC_MIPQ_HAIR_LIB",
        "SDC_MIPQ_HAIR_ATLAS",
        "SDC_MIPQ_HAIR_LIB_CAP",
        "SDC_MIPQ_HAIR_ATLAS_CAP",
    ];
    const SEED: u64 = 20261127;

    /// The test binary run as a child on one ignored test, every `SDC_MIPQ_*` variable removed first.
    fn child(test: &str, envs: &[(&str, &OsStr)], appdata: &Path) -> std::process::Output {
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", test, "--ignored", "--nocapture"])
            .env("APPDATA", appdata);
        for v in VARS {
            cmd.env_remove(v);
        }
        for (k, v) in envs {
            cmd.env(k, v);
        }
        cmd.output().unwrap()
    }

    fn png(path: &Path, w: u32, h: u32, alpha: impl Fn(u32, u32) -> u8) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        image::RgbaImage::from_fn(w, h, |x, y| {
            image::Rgba([40, 90, (y * 7) as u8, alpha(x, y)])
        })
        .save(path)
        .unwrap();
    }

    fn dds(path: &Path, w: u32, h: u32, alpha: impl Fn(u32, u32) -> u8) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut data = vec![];
        for y in 0..h {
            for x in 0..w {
                data.extend([40, 90, (y * 7) as u8, alpha(x, y)]);
            }
        }
        let desc = DdsDesc {
            width: w,
            height: h,
            format: Format::Rgba8,
            srgb: false,
            header: ResolvedHeader::Dx10,
        };
        fs::write(path, dds_bytes(&desc, &[data]).unwrap()).unwrap();
    }

    #[test]
    fn an_alias_naming_a_png_already_in_the_corpus_records_the_input_s_own_name() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = base_corpus(dir.path());
        let root = dir.path().join("lib");
        dds(&root.join("ck/a.dds"), 16, 16, halves(16));
        let taken = "textures/plants/leaf0.png";
        assert!(corpus.join("cutout").join(taken).is_file());
        let toml = corpus.join("cutout/sdc.toml");
        let mut text = fs::read_to_string(&toml).unwrap();
        write!(text, "\n[inputs.\"hair-lib/ck/a.png\"]\nas = \"{taken}\"\n").unwrap();
        fs::write(&toml, text).unwrap();
        assert_eq!(add_folder_source(&corpus, &root, &lib(10), SEED), 1);
        let body = body(&corpus);
        let entry = body["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["source"] == "hair-lib")
            .unwrap();
        // The destination plan refuses the occupied alias and writes the input's own name.
        let replan = plan(&corpus.join("cutout"), &corpus.join("_plan"), "");
        let job = replan
            .jobs
            .iter()
            .find(|j| rel_of(&corpus.join("cutout"), &j.input) == "hair-lib/ck/a.png")
            .unwrap();
        let want = output_key(&replan.request.output_root, &job.output);
        assert!(want.ends_with("hair-lib/ck/a.dds"), "{want}");
        assert_eq!(entry["output"], want.as_str());
    }

    /// Adds `hair-lib/ck/a.png` to a base corpus whose `sdc.toml` aliases it as `alias`, after `prepare` has put
    /// something at the alias in `cutout/`; the recorded output, and the one the destination plan writes.
    fn aliased_entry(alias: &str, prepare: impl Fn(&Path)) -> (String, String) {
        let dir = tempfile::tempdir().unwrap();
        let corpus = base_corpus(dir.path());
        let root = dir.path().join("lib");
        dds(&root.join("ck/a.dds"), 16, 16, halves(16));
        prepare(&corpus.join("cutout"));
        let toml = corpus.join("cutout/sdc.toml");
        let mut text = fs::read_to_string(&toml).unwrap();
        write!(text, "\n[inputs.\"hair-lib/ck/a.png\"]\nas = \"{alias}\"\n").unwrap();
        fs::write(&toml, text).unwrap();
        assert_eq!(add_folder_source(&corpus, &root, &lib(10), SEED), 1);
        let body = body(&corpus);
        let entry = body["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["source"] == "hair-lib")
            .unwrap();
        let replan = plan(&corpus.join("cutout"), &corpus.join("_plan"), "");
        let job = replan
            .jobs
            .iter()
            .find(|j| rel_of(&corpus.join("cutout"), &j.input) == "hair-lib/ck/a.png")
            .unwrap();
        (
            entry["output"].as_str().unwrap().to_owned(),
            output_key(&replan.request.output_root, &job.output),
        )
    }

    #[test]
    fn an_alias_naming_an_occupied_png_that_canonicalises_records_the_input_s_own_name() {
        let (recorded, planned) = aliased_entry("textures/plants/leaf_basecolor.png", |cutout| {
            fs::copy(
                cutout.join("textures/plants/leaf0.png"),
                cutout.join("textures/plants/leaf_basecolor.png"),
            )
            .unwrap();
        });
        assert!(planned.ends_with("hair-lib/ck/a.dds"), "{planned}");
        assert_eq!(recorded, planned);
    }

    #[test]
    fn a_folder_named_like_the_alias_is_not_a_collision() {
        let (recorded, planned) = aliased_entry("textures/plants/folder.png", |cutout| {
            fs::create_dir_all(cutout.join("textures/plants/folder.png")).unwrap();
        });
        assert!(planned.ends_with("textures/plants/folder.dds"), "{planned}");
        assert_eq!(recorded, planned);
    }

    /// Left half opaque, right half clear: a cutout at any threshold.
    fn halves(w: u32) -> impl Fn(u32, u32) -> u8 {
        move |x, _| if x < w / 2 { 255 } else { 0 }
    }

    /// A corpus built by the real builder child from four foliage and four hair cutouts; its root.
    fn base_corpus(dir: &Path) -> PathBuf {
        let source = dir.join("src");
        let mut config = String::new();
        for i in 0..4 {
            for (folder, stem) in [("plants", "leaf"), ("hair", "hair")] {
                let rel = format!("textures/{folder}/{stem}{i}.png");
                png(&source.join(&rel), 16, 16, halves(16));
                writeln!(config, "[files.\"{rel}\"]\nsubtype = \"diffuse\"").unwrap();
            }
        }
        fs::write(source.join("sdc.toml"), config).unwrap();
        let appdata = dir.join("appdata");
        fs::create_dir_all(&appdata).unwrap();
        let corpus = dir.join("corpus");
        let run = child(
            "mip_corpus::build_mip_corpora",
            &[
                ("SDC_MIPQ_SOURCE", source.as_os_str()),
                ("SDC_MIPQ_CORPUS", corpus.as_os_str()),
            ],
            &appdata,
        );
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        corpus
    }

    fn body(corpus: &Path) -> Value {
        let text = fs::read_to_string(corpus.join("cutout/corpus.json")).unwrap();
        serde_json::from_str(text.split_once('\n').unwrap().1).unwrap()
    }

    /// `input`s of the entries whose `source` is `source`, sorted.
    fn inputs(corpus: &Path, source: &str) -> Vec<String> {
        let mut v: Vec<String> = body(corpus)["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["source"] == source)
            .map(|e| e["input"].as_str().unwrap().to_owned())
            .collect();
        v.sort();
        v
    }

    fn tree(root: &Path) -> Vec<(String, u64)> {
        walkdir::WalkDir::new(root)
            .sort_by_file_name()
            .into_iter()
            .map(Result::unwrap)
            .filter(|e| e.file_type().is_file())
            .map(|e| (rel_of(root, e.path()), e.metadata().unwrap().len()))
            .collect()
    }

    fn tested(threshold: u8) -> MeshAlpha {
        MeshAlpha {
            blend: false,
            test: true,
            threshold,
        }
    }
    const BLEND: MeshAlpha = MeshAlpha {
        blend: true,
        test: false,
        threshold: 0,
    };

    /// The nif crate's `DeepGraph` fixture (a real file written by nifly) with `trap` spelled `fern` wherever it
    /// occurs: its lighting shapes then use `textures/fern/tripwirefern01.dds`, a foliage path, with blend and test
    /// at threshold 128 (same length, so every offset holds).
    fn fern_mesh() -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../nif/tests/fixtures/TestNifFile_DeepGraph_SE.nif");
        let mut bytes = fs::read(path).unwrap();
        let mut at = 0;
        while at + 4 <= bytes.len() {
            if bytes[at..at + 4].eq_ignore_ascii_case(b"trap") {
                bytes[at..at + 4].copy_from_slice(b"fern");
                at += 4;
            } else {
                at += 1;
            }
        }
        bytes
    }

    /// An MO2 instance with one mod `m` and the profile `Nexus`.
    fn instance(dir: &Path) -> PathBuf {
        let inst = dir.join("inst");
        fs::create_dir_all(inst.join("profiles/Nexus")).unwrap();
        fs::write(inst.join("profiles/Nexus/modlist.txt"), "+m\n").unwrap();
        inst
    }

    fn mesh_run(dir: &Path, corpus: &Path, inst: &Path) -> std::process::Output {
        child(
            "mip_corpus::add_mesh_cutouts",
            &[
                ("SDC_MIPQ_MO2", inst.as_os_str()),
                ("SDC_MIPQ_CORPUS", corpus.as_os_str()),
            ],
            &dir.join("appdata"),
        )
    }

    fn crc32(bytes: &[u8]) -> u32 {
        let mut c = !0u32;
        for &b in bytes {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 == 1 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
        }
        !c
    }

    /// Adds a `tEXt` chunk after the header: a PNG that a decode and re-save cannot reproduce byte for byte.
    fn with_text_chunk(path: &Path) {
        let mut bytes = fs::read(path).unwrap();
        let mut body = b"tEXt".to_vec();
        body.extend(b"note\0distinctive");
        let mut chunk = ((body.len() - 4) as u32).to_be_bytes().to_vec();
        chunk.extend(&body);
        chunk.extend(crc32(&body).to_be_bytes());
        bytes.splice(33..33, chunk);
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn enabled_mods_read_modlist_priority() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("profiles/Nexus");
        fs::create_dir_all(&profile).unwrap();
        fs::write(
            profile.join("modlist.txt"),
            "# comment\r\n+b\r\n-c\r\n+a\r\n*sep_separator\r\n",
        )
        .unwrap();
        let mods = dir.path().join("mods");
        assert_eq!(
            enabled_mods(&profile, &mods),
            [mods.join("a"), mods.join("b")]
        );
    }

    #[test]
    fn the_last_mod_wins_a_game_path() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        for m in [&a, &b] {
            fs::create_dir_all(m.join("Textures/x")).unwrap();
            fs::write(m.join("Textures/x/Leaf.dds"), b"x").unwrap();
            fs::write(m.join("Textures/x/notes.txt"), b"x").unwrap();
        }
        fs::write(a.join("Textures/x/only_a.DDS"), b"x").unwrap();
        let (won, errors) = winning_files(&[a.clone(), b.clone()], "textures", &["dds"]);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            won.keys().collect::<Vec<_>>(),
            ["textures/x/leaf.dds", "textures/x/only_a.dds"]
        );
        assert!(won["textures/x/leaf.dds"].starts_with(&b));
        assert!(won["textures/x/only_a.dds"].starts_with(&a));
        // Mods listed the other way round: the other file wins.
        let (won, _) = winning_files(&[b.clone(), a.clone()], "textures", &["dds"]);
        assert!(won["textures/x/leaf.dds"].starts_with(&a));
    }

    #[test]
    fn a_losing_mesh_does_not_set_the_pin() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        for m in [&a, &b] {
            fs::create_dir_all(m.join("meshes/x")).unwrap();
            fs::write(m.join("meshes/x/plant.nif"), b"x").unwrap();
        }
        let (nifs, _) = winning_files(&[a.clone(), b.clone()], "meshes", &["nif"]);
        let (evidence, errors) = mesh_evidence(&nifs, |p| {
            let threshold = if p.starts_with(&a) { 200 } else { 100 };
            Ok(vec![("textures/x/plant.dds".to_owned(), tested(threshold))])
        });
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(evidence["textures/x/plant.dds"], [tested(100)]);
        let (policy, threshold) = mesh_pin(&evidence["textures/x/plant.dds"]).unwrap();

        // A cutout corpus holding the one texture, pinned with the real writer, planned with no `--set`.
        let cutout = dir.path().join("cutout");
        png(&cutout.join("mo2/textures/x/plant.png"), 64, 64, halves(64));
        fs::write(cutout.join("sdc.toml"), "").unwrap();
        let rel = mo2_rel("textures/x/plant.dds");
        assert_eq!(rel, "mo2/textures/x/plant.png");
        append_pins(
            &cutout,
            &[(rel.clone(), "diffuse".into(), policy, threshold)],
        )
        .unwrap();
        let planned = plan(&cutout, &dir.path().join("out"), "");
        let job = planned
            .jobs
            .iter()
            .find(|j| rel_of(&cutout, &j.input) == rel)
            .unwrap();
        assert_eq!(job.profile.alpha.policy, AlphaPolicy::Cutout);
        assert_eq!(job.profile.alpha.threshold, 100);
    }

    #[test]
    fn mesh_pins_follow_the_owner_table() {
        assert_eq!(mesh_pin(&[tested(128)]), Some((AlphaPolicy::Cutout, 128)));
        let both = MeshAlpha {
            blend: true,
            test: true,
            threshold: 100,
        };
        assert_eq!(mesh_pin(&[both]), Some((AlphaPolicy::CutoutBlend, 100)));
        assert_eq!(mesh_pin(&[BLEND]), None);
        assert_eq!(mesh_pin(&[]), None);
        // A blend shape beside a testing one: cutout_blend at the tested threshold.
        assert_eq!(
            mesh_pin(&[BLEND, tested(90)]),
            Some((AlphaPolicy::CutoutBlend, 90))
        );
    }

    #[test]
    fn pin_blocks_are_valid_toml_for_the_corpus_relative_key() {
        let block = pin_entry(
            "mo2/textures/x/plant.png",
            "diffuse",
            AlphaPolicy::CutoutBlend,
            90,
        );
        let doc: toml::Table = block.parse().unwrap();
        let f = &doc["files"]["mo2/textures/x/plant.png"];
        assert_eq!(f["subtype"].as_str(), Some("diffuse"));
        assert_eq!(f["alpha"]["policy"].as_str(), Some("cutout_blend"));
        assert_eq!(f["alpha"]["threshold"].as_integer(), Some(90));
    }

    #[test]
    fn a_dds_mip0_decodes_to_rgba8() {
        let (_dir, jobs) = fixture(true);
        let leaf = named(&jobs, "leaf.dds");
        let (w, h, px) = read_mip0_rgba8(&leaf.output).unwrap();
        assert_eq!((w, h), image::image_dimensions(&leaf.input).unwrap());
        assert_eq!(px.len(), (w * h) as usize);
        let alpha: Vec<u8> = px.iter().map(|p| p[3]).collect();
        assert!(near_binary_share(&alpha) >= 0.9);
        assert!(alpha.iter().any(|&a| a > 127) && alpha.iter().any(|&a| a <= 127));
        // A PNG reads through `image`.
        let (pw, ph, _) = read_mip0_rgba8(&leaf.input).unwrap();
        assert_eq!((pw, ph), (w, h));
    }

    #[test]
    fn mo2_output_paths_drop_the_texture_extension() {
        let rel = mo2_rel("textures/x/Leaf.dds");
        assert_eq!(rel, "mo2/textures/x/leaf.png");
        assert!(!path_tokens(&rel).iter().any(|t| t == "dds"));
        assert_eq!(cutout_class(&rel), "foliage");
    }

    #[test]
    fn an_undecodable_texture_is_dropped_with_its_reason() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("bad.dds");
        fs::write(&bad, [0u8; 16]).unwrap();
        assert!(read_mip0_rgba8(&bad).is_err());
        let why = qualify(&Alone::new(), "mo2/textures/x/bad.png", &bad, 127).unwrap_err();
        assert!(why.starts_with("decode failed"), "{why}");
    }

    #[test]
    fn spread_gives_a_small_folder_all_it_has_and_shares_out_the_rest() {
        let mut tried = 0;
        let got = spread_pick(&[1, 3, 6], 7, |_, _| {
            tried += 1;
            true
        });
        assert_eq!(got.iter().map(Vec::len).collect::<Vec<_>>(), [1, 3, 3]);
        assert_eq!(tried, 7);
        // Each folder is taken in its own order.
        assert_eq!(got[2], [0, 1, 2]);
        // Under the cap every file is taken.
        let got = spread_pick(&[2, 1], 10, |_, _| true);
        assert_eq!(got, [vec![0, 1], vec![0]]);
        // A reject is replaced by the next file of its folder, and a folder that runs dry gives its share away.
        let got = spread_pick(&[4, 1, 7], 7, |f, k| !(f == 0 && k == 0) && f != 1);
        assert_eq!(
            got.iter().map(Vec::len).collect::<Vec<_>>(),
            [3, 0, 4],
            "{got:?}"
        );
        assert_eq!(got[0], [1, 2, 3]);
        // A cap of zero tries nothing.
        assert_eq!(spread_pick(&[3], 0, |_, _| panic!("tried")), [vec![0; 0]]);
    }

    /// Hair-library fixture: ck 1 file, dint 4 (the top-ranked one is not a power of two), ks 1 normal map,
    /// vanilla 7. Returns dint's names and vanilla's names, each in rank order.
    fn hair_lib(root: &Path) -> (Vec<String>, Vec<String>) {
        let ranked = |folder: &str, n: usize| {
            let mut v: Vec<String> = (0..n).map(|i| format!("{folder}/p{i}.dds")).collect();
            v.sort_by_key(|k| sample_rank(SEED, k));
            v
        };
        dds(&root.join("ck/c0.dds"), 16, 16, halves(16));
        let dint = ranked("dint", 4);
        dds(&root.join(&dint[0]), 12, 16, halves(12));
        for k in &dint[1..] {
            dds(&root.join(k), 16, 16, halves(16));
        }
        dds(&root.join("ks/a_n.dds"), 16, 16, halves(16));
        let vanilla = ranked("vanilla", 7);
        for k in &vanilla {
            dds(&root.join(k), 32, 16, halves(32));
        }
        (dint, vanilla)
    }

    fn lib(cap: usize) -> Folder {
        Folder { cap, ..HAIR_LIB }
    }

    fn stem(key: &str) -> String {
        format!("hair-lib/{}.png", key.trim_end_matches(".dds"))
    }

    #[test]
    fn the_hair_library_is_spread_across_its_folders_in_rank_order() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = base_corpus(dir.path());
        let root = dir.path().join("lib");
        let (dint, vanilla) = hair_lib(&root);
        let before = tree(&root);
        let (cutout_before, toml_before) = (
            fs::read_to_string(corpus.join("cutout/corpus.json")).unwrap(),
            fs::read_to_string(corpus.join("cutout/sdc.toml")).unwrap(),
        );
        let added = add_folder_source(&corpus, &root, &lib(7), SEED);
        assert_eq!(added, 7);

        // 1 / 3 / 3: the folder of one gives its file, dint's top-ranked reject is replaced by the next, the normal
        // map's folder is dropped, and its share goes to vanilla.
        let mut want: Vec<String> = vec!["hair-lib/ck/c0.png".into()];
        want.extend(dint[1..].iter().map(|k| stem(k)));
        want.extend(vanilla[..3].iter().map(|k| stem(k)));
        want.sort();
        assert_eq!(inputs(&corpus, "hair-lib"), want);

        // Only those are copied, as PNG, under the cutout corpus; the library is untouched.
        let on_disk: Vec<String> = tree(&corpus.join("cutout/hair-lib"))
            .into_iter()
            .map(|(p, _)| format!("hair-lib/{p}"))
            .collect();
        assert_eq!(on_disk, want);
        assert_eq!(tree(&root), before);
        // The fixture's bytes are [40, 90, 7 * y, alpha] in a `rgba8` DDS, which is stored B8G8R8A8: the texel at
        // (1, 3) is red 21, green 90, blue 40. A decode that kept the byte order would give [40, 90, 21, 255].
        let copy = image::open(corpus.join("cutout/hair-lib/ck/c0.png"))
            .unwrap()
            .to_rgba8();
        assert_eq!(copy.get_pixel(1, 3).0, [21, 90, 40, 255]);

        // Class hair whatever the path says, `source` read back by Task 3's reader, drops with their reasons.
        let text = fs::read_to_string(corpus.join("cutout/corpus.json")).unwrap();
        let entries = read_corpus_entries(&text);
        let body = body(&corpus);
        for e in body["entries"].as_array().unwrap() {
            if e["source"] == "hair-lib" {
                assert_eq!(e["class"], "hair");
                assert_eq!(e["subtype"], "diffuse");
            }
        }
        assert_eq!(entries.iter().filter(|e| e.2 == "hair-lib").count(), 7);
        assert_eq!(entries.iter().filter(|e| e.2 == "t10k").count(), 8);
        let why = |input: &str| -> String {
            body["dropped"]
                .as_array()
                .unwrap()
                .iter()
                .find(|d| d["input"] == input)
                .unwrap_or_else(|| panic!("{input} is not in dropped"))["why"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        assert!(why(&format!("hair-lib/{}", dint[0])).contains("not a power of two (12x16)"));
        assert!(why("hair-lib/ks/a_n.dds").contains("is not a mesh-alpha colour type"));
        assert_eq!(body["replan_mismatch"], json!([]));

        // The pins: the planned sub-type, cutout, 127 (the T10K entries pin 'cutout' and the default threshold).
        let doc: toml::Table = fs::read_to_string(corpus.join("cutout/sdc.toml"))
            .unwrap()
            .parse()
            .unwrap();
        for rel in &want {
            let f = &doc["files"][rel.as_str()];
            assert_eq!(f["subtype"].as_str(), Some("diffuse"), "{rel}");
            assert_eq!(f["alpha"]["policy"].as_str(), Some("cutout"), "{rel}");
            assert_eq!(f["alpha"]["threshold"].as_integer(), Some(127), "{rel}");
        }
        // The earlier text is kept as it was.
        assert!(fs::read_to_string(corpus.join("cutout/sdc.toml"))
            .unwrap()
            .starts_with(&toml_before));
        assert_ne!(cutout_before, text);
        // A source is added once.
        let again = std::panic::catch_unwind(|| add_folder_source(&corpus, &root, &lib(7), SEED))
            .expect_err("a second run is refused");
        let message = again.downcast_ref::<String>().cloned().unwrap_or_default();
        assert!(message.contains("hair-lib is already in"), "{message}");
    }

    #[test]
    fn the_hair_atlas_rejects_soft_alpha_and_keeps_png_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = base_corpus(dir.path());
        let root = dir.path().join("atlas");
        png(&root.join("a/x.png"), 16, 16, halves(16));
        // A chunk the `image` encoder does not write: a decode and re-save would lose it.
        with_text_chunk(&root.join("a/x.png"));
        png(&root.join("a/y.png"), 16, 16, halves(16));
        png(&root.join("b/z.png"), 16, 16, halves(16));
        png(&root.join("b/soft.png"), 16, 16, |x, _| (x * 17) as u8);
        png(&root.join("c/solid.png"), 16, 16, |_, _| 255);
        let added = add_folder_source(&corpus, &root, &HAIR_ATLAS, SEED);
        assert_eq!(added, 3);
        assert_eq!(
            inputs(&corpus, "hair-atlas"),
            [
                "hair-atlas/a/x.png",
                "hair-atlas/a/y.png",
                "hair-atlas/b/z.png"
            ]
        );
        // A lossless source is copied byte for byte.
        assert_eq!(
            fs::read(corpus.join("cutout/hair-atlas/a/x.png")).unwrap(),
            fs::read(root.join("a/x.png")).unwrap()
        );
        let body = body(&corpus);
        let dropped: Vec<(&str, &str)> = body["dropped"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["input"].as_str().unwrap().starts_with("hair-atlas/"))
            .map(|d| (d["input"].as_str().unwrap(), d["why"].as_str().unwrap()))
            .collect();
        assert_eq!(dropped.len(), 2, "{dropped:?}");
        assert!(dropped
            .iter()
            .all(|(_, why)| why.starts_with("alpha is not a near-binary cutout")));
        for e in body["entries"].as_array().unwrap() {
            if e["source"] == "hair-atlas" {
                assert_eq!(e["class"], "hair");
            }
        }
    }

    #[test]
    fn mesh_textures_are_added_with_the_pins_of_their_meshes() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = base_corpus(dir.path());
        let tex = dir.path().join("tex");
        let mut textures = BTreeMap::new();
        let mut evidence = BTreeMap::new();
        let mut add = |game: &str, w: u32, shapes: Vec<MeshAlpha>| {
            let file = tex.join(game);
            dds(&file, w, 16, halves(w));
            textures.insert(game.to_owned(), file);
            evidence.insert(game.to_owned(), shapes);
        };
        add("textures/plants/fern1.dds", 16, vec![tested(100)]);
        add("textures/plants/fern2.dds", 16, vec![BLEND, tested(90)]);
        add("textures/plants/fern3.dds", 16, vec![BLEND]);
        add("textures/plants/fern5.dds", 12, vec![tested(100)]);
        add("textures/clutter/pot.dds", 16, vec![tested(100)]);
        add("textures/actors/hair/h1.dds", 16, vec![tested(128)]);
        // Evidence without a loose texture, and a texture that cannot be decoded.
        evidence.insert("textures/plants/fern4.dds".to_owned(), vec![tested(100)]);
        let bad = tex.join("textures/plants/fern6.dds");
        fs::write(&bad, [0u8; 16]).unwrap();
        textures.insert("textures/plants/fern6.dds".to_owned(), bad);
        evidence.insert("textures/plants/fern6.dds".to_owned(), vec![tested(100)]);

        let wants = BTreeMap::from([("foliage", 10), ("hair", 10)]);
        let n = add_mesh_textures(&corpus, SEED, &wants, &evidence, &textures, vec![]);
        assert_eq!(n, 3);
        assert_eq!(
            inputs(&corpus, "mo2"),
            [
                "mo2/textures/actors/hair/h1.png",
                "mo2/textures/plants/fern1.png",
                "mo2/textures/plants/fern2.png"
            ]
        );
        let body = body(&corpus);
        let class_of = |input: &str| -> String {
            body["entries"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["input"] == input)
                .unwrap()["class"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        assert_eq!(class_of("mo2/textures/actors/hair/h1.png"), "hair");
        assert_eq!(class_of("mo2/textures/plants/fern1.png"), "foliage");
        let why = |input: &str| -> String {
            body["dropped"]
                .as_array()
                .unwrap()
                .iter()
                .find(|d| d["input"] == input)
                .unwrap_or_else(|| panic!("{input} is not in dropped"))["why"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        assert!(why("textures/plants/fern5.dds").contains("not a power of two (12x16)"));
        assert!(why("textures/plants/fern6.dds").starts_with("decode failed"));

        // The corpus's own plan reads the mesh pins: the policy and the threshold of the mesh that won.
        let cutout = corpus.join("cutout");
        let planned = plan(&cutout, &dir.path().join("out"), "");
        let pin = |rel: &str| {
            let j = planned
                .jobs
                .iter()
                .find(|j| rel_of(&cutout, &j.input) == rel)
                .unwrap();
            (j.profile.alpha.policy, j.profile.alpha.threshold)
        };
        assert_eq!(
            pin("mo2/textures/plants/fern1.png"),
            (AlphaPolicy::Cutout, 100)
        );
        assert_eq!(
            pin("mo2/textures/plants/fern2.png"),
            (AlphaPolicy::CutoutBlend, 90)
        );
        assert_eq!(
            pin("mo2/textures/actors/hair/h1.png"),
            (AlphaPolicy::Cutout, 128)
        );
    }

    #[test]
    fn a_class_is_filled_to_its_want_in_rank_order() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = base_corpus(dir.path());
        let tex = dir.path().join("tex");
        let mut textures = BTreeMap::new();
        let mut evidence = BTreeMap::new();
        let names: Vec<String> = (0..5)
            .map(|i| format!("textures/plants/f{i}.dds"))
            .collect();
        for n in &names {
            dds(&tex.join(n), 16, 16, halves(16));
            textures.insert(n.clone(), tex.join(n));
            evidence.insert(n.clone(), vec![tested(127)]);
        }
        let wants = BTreeMap::from([("foliage", 2)]);
        assert_eq!(
            add_mesh_textures(&corpus, SEED, &wants, &evidence, &textures, vec![]),
            2
        );
        let mut ranked = names.clone();
        ranked.sort_by_key(|n| sample_rank(SEED, n));
        let mut want: Vec<String> = ranked[..2].iter().map(|n| mo2_rel(n)).collect();
        want.sort();
        assert_eq!(inputs(&corpus, "mo2"), want);
    }

    #[test]
    fn the_mesh_source_fills_a_short_class_from_its_own_entries_only() {
        let entry = |class: &str, source: &str| json!({"class": class, "source": source});
        let mut entries = vec![];
        entries.extend((0..3).map(|_| entry("hair", "t10k")));
        entries.extend((0..50).map(|_| entry("hair", "hair-lib")));
        entries.extend((0..2).map(|_| entry("hair", "mo2")));
        entries.extend((0..5).map(|_| entry("foliage", "t10k")));
        let body = json!({"candidates": {"hair": 3, "foliage": 200}, "entries": entries});
        // Hair is short: 200 less its 5 own entries (the 50 of the library do not count). Foliage had 200 candidates.
        assert_eq!(mesh_wants(&body, 200), BTreeMap::from([("hair", 195)]));
        // Under a smaller cap hair is not short, and foliage (200 candidates, 5 entries) is not either.
        assert_eq!(mesh_wants(&body, 3), BTreeMap::new());
    }

    #[test]
    fn an_instance_without_meshes_adds_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = base_corpus(dir.path());
        let inst = dir.path().join("inst");
        fs::create_dir_all(inst.join("profiles/Nexus")).unwrap();
        fs::write(inst.join("profiles/Nexus/modlist.txt"), "+m\n").unwrap();
        dds(
            &inst.join("mods/m/textures/plants/a.dds"),
            16,
            16,
            halves(16),
        );
        let files = ["corpus.json", "sdc.toml"].map(|f| corpus.join("cutout").join(f));
        let before = files.clone().map(|f| fs::read(f).unwrap());
        let appdata = dir.path().join("appdata");
        let run = child(
            "mip_corpus::add_mesh_cutouts",
            &[
                ("SDC_MIPQ_MO2", inst.as_os_str()),
                ("SDC_MIPQ_CORPUS", corpus.as_os_str()),
            ],
            &appdata,
        );
        let log = String::from_utf8_lossy(&run.stderr);
        assert!(run.status.success(), "{log}");
        assert_eq!(files.map(|f| fs::read(f).unwrap()), before);
        for class in ["hair", "foliage"] {
            assert!(
                log.contains(&format!("{class}: no mesh-decided textures found")),
                "{log}"
            );
        }
    }

    #[test]
    fn the_hair_entry_reads_its_roots_from_the_environment_and_adds_once() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = base_corpus(dir.path());
        let (lib_root, atlas) = (dir.path().join("lib"), dir.path().join("atlas"));
        dds(&lib_root.join("ck/c0.dds"), 16, 16, halves(16));
        png(&atlas.join("a/x.png"), 16, 16, halves(16));
        let appdata = dir.path().join("appdata");
        let envs = [
            ("SDC_MIPQ_HAIR_LIB", lib_root.as_os_str()),
            ("SDC_MIPQ_HAIR_ATLAS", atlas.as_os_str()),
            ("SDC_MIPQ_CORPUS", corpus.as_os_str()),
        ];
        let run = child("mip_corpus::add_hair_cutouts", &envs, &appdata);
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(inputs(&corpus, "hair-lib"), ["hair-lib/ck/c0.png"]);
        assert_eq!(inputs(&corpus, "hair-atlas"), ["hair-atlas/a/x.png"]);
        let before = fs::read(corpus.join("cutout/corpus.json")).unwrap();
        let again = child("mip_corpus::add_hair_cutouts", &envs, &appdata);
        assert!(!again.status.success());
        assert_eq!(fs::read(corpus.join("cutout/corpus.json")).unwrap(), before);
        // A root that holds the corpus is refused.
        let inside = child(
            "mip_corpus::add_hair_cutouts",
            &[
                ("SDC_MIPQ_HAIR_LIB", dir.path().as_os_str()),
                ("SDC_MIPQ_CORPUS", corpus.as_os_str()),
            ],
            &appdata,
        );
        assert!(!inside.status.success());
        assert!(String::from_utf8_lossy(&inside.stderr).contains("overlaps the corpus"));
    }

    #[test]
    fn a_cap_is_never_exceeded_when_rejects_leave_quota_unfilled() {
        // Sizes 3, 2, 2 at cap 4 give the quotas 1, 2, 1. Ranked outcomes: the first and third folders each reject
        // their first file, so every quota fills with exactly 4 files and none is left to hand out.
        let outcome = [
            [false, true, true],
            [true, true, false],
            [false, true, false],
        ];
        let got = spread_pick(&[3, 2, 2], 4, |f, k| outcome[f][k]);
        assert_eq!(got, [vec![1], vec![0, 1], vec![1]]);
        // A folder that comes up short hands its quota on, and the total still stops at the cap: sizes 6, 1, 6 at cap
        // 6 give 3, 1, 2; the single file of the middle folder is rejected, one more file goes to the first folder
        // in the one extra pass.
        let got = spread_pick(&[6, 1, 6], 6, |f, _| f != 1);
        assert_eq!(got.iter().map(Vec::len).sum::<usize>(), 6, "{got:?}");
        assert_eq!(got[1], Vec::<usize>::new());
    }

    #[test]
    fn a_run_limit_is_never_above_the_owner_maximum() {
        assert_eq!(run_cap(1000, 300), 300);
        assert_eq!(run_cap(7, 300), 7);
        assert_eq!(run_cap(u64::MAX, 150), 150);
    }

    #[test]
    fn every_root_is_checked_before_the_first_source_writes() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = base_corpus(dir.path());
        let other = tempfile::tempdir().unwrap();
        let lib_root = other.path().join("lib");
        dds(&lib_root.join("ck/c0.dds"), 16, 16, halves(16));
        let appdata = dir.path().join("appdata");
        let state = |c: &Path| {
            (
                tree(c),
                fs::read(c.join("cutout/corpus.json")).unwrap(),
                fs::read(c.join("cutout/sdc.toml")).unwrap(),
            )
        };
        let before = state(&corpus);
        // The atlas root holds the corpus; the library, which comes first, is fine on its own.
        let run = child(
            "mip_corpus::add_hair_cutouts",
            &[
                ("SDC_MIPQ_HAIR_LIB", lib_root.as_os_str()),
                ("SDC_MIPQ_HAIR_ATLAS", dir.path().as_os_str()),
                ("SDC_MIPQ_CORPUS", corpus.as_os_str()),
            ],
            &appdata,
        );
        assert!(!run.status.success());
        assert!(String::from_utf8_lossy(&run.stderr).contains("overlaps the corpus"));
        assert_eq!(state(&corpus), before);
        assert!(!corpus.join("cutout/hair-lib").exists());
        // Two roots that hold one another are refused too.
        let nested = lib_root.join("ck");
        let run = child(
            "mip_corpus::add_hair_cutouts",
            &[
                ("SDC_MIPQ_HAIR_LIB", lib_root.as_os_str()),
                ("SDC_MIPQ_HAIR_ATLAS", nested.as_os_str()),
                ("SDC_MIPQ_CORPUS", corpus.as_os_str()),
            ],
            &appdata,
        );
        assert!(!run.status.success());
        let err = String::from_utf8_lossy(&run.stderr);
        assert!(
            err.contains("overlaps") && !err.contains("the corpus"),
            "{err}"
        );
        assert_eq!(state(&corpus), before);
    }

    #[test]
    fn a_root_inside_a_staging_folder_is_refused_before_anything_is_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = base_corpus(dir.path());
        let other = tempfile::tempdir().unwrap();
        let lib_root = other.path().join("lib");
        dds(&lib_root.join("ck/c0.dds"), 16, 16, halves(16));
        // The atlas root lies in the folder the library's recovery would remove.
        let atlas = corpus.join("_staging-hair-lib/atlas");
        let owned = atlas.join("a/x.png");
        png(&owned, 16, 16, halves(16));
        let before = tree(&corpus);
        let run = child(
            "mip_corpus::add_hair_cutouts",
            &[
                ("SDC_MIPQ_HAIR_LIB", lib_root.as_os_str()),
                ("SDC_MIPQ_HAIR_ATLAS", atlas.as_os_str()),
                ("SDC_MIPQ_CORPUS", corpus.as_os_str()),
            ],
            &dir.path().join("appdata"),
        );
        assert!(!run.status.success());
        assert!(String::from_utf8_lossy(&run.stderr).contains("overlaps the corpus"));
        assert!(owned.is_file(), "the folder was removed");
        assert_eq!(tree(&corpus), before);
    }

    #[test]
    fn the_staged_plan_uses_the_corpus_sdc_toml_so_an_input_alias_names_the_output() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = base_corpus(dir.path());
        let root = dir.path().join("lib");
        dds(&root.join("ck/a.dds"), 16, 16, halves(16));
        let toml = corpus.join("cutout/sdc.toml");
        let mut text = fs::read_to_string(&toml).unwrap();
        text += "\n[inputs.\"hair-lib/ck/a.png\"]\nas = \"hair-lib/ck/renamed.png\"\n";
        fs::write(&toml, text).unwrap();
        assert_eq!(add_folder_source(&corpus, &root, &lib(10), SEED), 1);
        let body = body(&corpus);
        let entry = body["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["source"] == "hair-lib")
            .unwrap();
        // The name the whole corpus plans, which is what Task 3's reader matches.
        let replan = plan(&corpus.join("cutout"), &corpus.join("_plan"), "");
        let job = replan
            .jobs
            .iter()
            .find(|j| rel_of(&corpus.join("cutout"), &j.input) == "hair-lib/ck/a.png")
            .unwrap();
        let want = output_key(&replan.request.output_root, &job.output);
        assert!(want.ends_with("renamed.dds"), "{want}");
        assert_eq!(entry["output"], want.as_str());
    }

    /// `base_corpus` with `source`'s additions made and then moved back to staging: a run that stopped after
    /// `corpus.json` and before the folder moved in.
    fn stopped_after_the_record(corpus: &Path, source: &str) {
        let placed = corpus.join("cutout").join(source);
        let staged = corpus.join(format!("_staging-{source}")).join(source);
        fs::create_dir_all(staged.parent().unwrap()).unwrap();
        fs::rename(&placed, &staged).unwrap();
    }

    #[test]
    fn a_stopped_mo2_addition_is_finished_even_when_the_quota_is_already_full() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = base_corpus(dir.path());
        let tex = dir.path().join("tex");
        let (mut textures, mut evidence) = (BTreeMap::new(), BTreeMap::new());
        for i in 0..2 {
            let n = format!("textures/plants/f{i}.dds");
            dds(&tex.join(&n), 16, 16, halves(16));
            textures.insert(n.clone(), tex.join(&n));
            evidence.insert(n, vec![tested(127)]);
        }
        let wants = BTreeMap::from([("foliage", 2)]);
        assert_eq!(
            add_mesh_textures(&corpus, SEED, &wants, &evidence, &textures, vec![]),
            2
        );
        stopped_after_the_record(&corpus, "mo2");
        // Four entries per class are in already: with a cap of 4 nothing is wanted, and the run used to end there.
        let run = child(
            "mip_corpus::add_mesh_cutouts",
            &[
                ("SDC_MIPQ_MO2", instance(dir.path()).as_os_str()),
                ("SDC_MIPQ_CORPUS", corpus.as_os_str()),
                ("SDC_MIPQ_CUTOUT_CAP", OsStr::new("4")),
            ],
            &dir.path().join("appdata"),
        );
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert!(!corpus.join("_staging-mo2").exists());
        assert_eq!(inputs(&corpus, "mo2").len(), 2);
        for rel in inputs(&corpus, "mo2") {
            assert!(corpus.join("cutout").join(rel).is_file());
        }
    }

    #[test]
    fn a_stopped_atlas_addition_is_finished_though_the_library_is_already_in() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = base_corpus(dir.path());
        let (lib_root, atlas) = (dir.path().join("lib"), dir.path().join("atlas"));
        dds(&lib_root.join("ck/a.dds"), 16, 16, halves(16));
        png(&atlas.join("a/x.png"), 16, 16, halves(16));
        assert_eq!(add_folder_source(&corpus, &lib_root, &lib(10), SEED), 1);
        assert_eq!(
            add_folder_source(
                &corpus,
                &atlas,
                &Folder {
                    cap: 10,
                    ..HAIR_ATLAS
                },
                SEED
            ),
            1
        );
        stopped_after_the_record(&corpus, "hair-atlas");
        let run = child(
            "mip_corpus::add_hair_cutouts",
            &[
                ("SDC_MIPQ_HAIR_LIB", lib_root.as_os_str()),
                ("SDC_MIPQ_HAIR_ATLAS", atlas.as_os_str()),
                ("SDC_MIPQ_CORPUS", corpus.as_os_str()),
            ],
            &dir.path().join("appdata"),
        );
        // The library is in, so the run is refused; the atlas was finished first.
        assert!(!run.status.success());
        assert!(String::from_utf8_lossy(&run.stderr).contains("hair-lib is already in"));
        assert!(corpus.join("cutout/hair-atlas/a/x.png").is_file());
        assert!(!corpus.join("_staging-hair-atlas").exists());
    }

    #[test]
    fn a_mod_top_level_entry_that_cannot_be_read_or_typed_is_a_scan_error() {
        let m = Path::new("mods/m");
        let broken = std::io::Error::from;
        let entries: Vec<std::io::Result<Top>> = vec![
            Ok(Top {
                path: m.join("Textures"),
                is_dir: Ok(true),
            }),
            Ok(Top {
                path: m.join("readme.txt"),
                is_dir: Ok(false),
            }),
            Err(broken(std::io::ErrorKind::PermissionDenied)),
            Ok(Top {
                path: m.join("textures2"),
                is_dir: Err(broken(std::io::ErrorKind::NotFound)),
            }),
        ];
        let (folders, errors) = game_folders(m, entries.into_iter());
        assert_eq!(folders, [m.join("Textures")]);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors.iter().all(|e| e["source"] == "mo2"));
        assert_eq!(errors[0]["path"], m.display().to_string().as_str());
        assert_eq!(
            errors[1]["path"],
            m.join("textures2").display().to_string().as_str()
        );
    }

    #[test]
    fn a_linked_game_folder_still_counts_in_the_winner_map() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real").join("files");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("a.nif"), b"x").unwrap();
        let m = dir.path().join("m");
        fs::create_dir_all(&m).unwrap();
        // A junction, which needs no privilege and is a link to `DirEntry::file_type` just as a symlink is.
        #[cfg(windows)]
        let link = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(m.join("meshes"))
            .arg(&real)
            .output()
            .and_then(|o| {
                o.status.success().then_some(()).ok_or_else(|| {
                    std::io::Error::other(format!(
                        "{} {}",
                        String::from_utf8_lossy(&o.stdout),
                        String::from_utf8_lossy(&o.stderr)
                    ))
                })
            });
        #[cfg(unix)]
        let link = std::os::unix::fs::symlink(&real, m.join("meshes"));
        if let Err(e) = link {
            eprintln!("skipped: no permission to make a directory link ({e})");
            return;
        }
        let (files, errors) = winning_files(&[m], "meshes", &["nif"]);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(files.keys().collect::<Vec<_>>(), ["meshes/a.nif"]);
    }

    #[test]
    fn two_references_to_one_output_file_keep_the_first_by_game_path() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = base_corpus(dir.path());
        let tex = dir.path().join("tex");
        let (as_dds, as_png) = (
            "textures/plants/leaf.dds".to_owned(),
            "textures/plants/leaf.png".to_owned(),
        );
        dds(&tex.join(&as_dds), 16, 16, halves(16));
        png(&tex.join(&as_png), 32, 32, halves(32));
        let textures = BTreeMap::from([
            (as_dds.clone(), tex.join(&as_dds)),
            (as_png.clone(), tex.join(&as_png)),
        ]);
        let evidence = BTreeMap::from([
            (as_dds.clone(), vec![tested(100)]),
            (as_png.clone(), vec![tested(100)]),
        ]);
        let wants = BTreeMap::from([("foliage", 10)]);
        let n = add_mesh_textures(&corpus, SEED, &wants, &evidence, &textures, vec![]);
        assert_eq!(n, 1);
        assert_eq!(inputs(&corpus, "mo2"), ["mo2/textures/plants/leaf.png"]);
        // The .dds reference sorts first: its 16x16 texture is the copy.
        assert_eq!(
            image::image_dimensions(corpus.join("cutout/mo2/textures/plants/leaf.png")).unwrap(),
            (16, 16)
        );
        let body = body(&corpus);
        let dropped = body["dropped"].as_array().unwrap();
        assert!(dropped.iter().any(|d| d["input"] == as_png
            && d["source"] == "mo2"
            && d["why"] == "duplicate output key"));
        // One table per key: a second one is a TOML error.
        let doc: toml::Table = fs::read_to_string(corpus.join("cutout/sdc.toml"))
            .unwrap()
            .parse()
            .unwrap();
        assert!(doc["files"]
            .as_table()
            .unwrap()
            .contains_key("mo2/textures/plants/leaf.png"));
    }

    #[test]
    fn a_class_counts_entries_and_goes_on_past_a_copy_that_does_not_replan() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = base_corpus(dir.path());
        let tex = dir.path().join("tex");
        let (mut textures, mut evidence) = (BTreeMap::new(), BTreeMap::new());
        let mut names: Vec<String> = (0..5)
            .map(|i| format!("textures/plants/f{i}.dds"))
            .collect();
        for n in &names {
            dds(&tex.join(n), 16, 16, halves(16));
            textures.insert(n.clone(), tex.join(n));
            evidence.insert(n.clone(), vec![tested(127)]);
        }
        names.sort_by_key(|n| sample_rank(SEED, n));
        // The first-ranked copy is pinned with a sub-type its re-plan does not keep (as in Task 4's writer test).
        let bad = mo2_rel(&names[0]);
        let wants = BTreeMap::from([("foliage", 2)]);
        let n = add_mesh_textures_with(
            &corpus,
            SEED,
            &wants,
            (&evidence, &textures),
            vec![],
            &|alone, rel, src, threshold| {
                qualify(alone, rel, src, threshold).map(|st| {
                    if rel == bad {
                        Subtype::Height
                    } else {
                        st
                    }
                })
            },
        );
        // Two copies fill the want, one of them is not an entry, so the third candidate is taken.
        assert_eq!(n, 2);
        let mut want: Vec<String> = names[1..3].iter().map(|n| mo2_rel(n)).collect();
        want.sort();
        assert_eq!(inputs(&corpus, "mo2"), want);
        let body = body(&corpus);
        assert_eq!(body["replan_mismatch"][0]["input"], bad.as_str());
        assert_eq!(body["counts"]["foliage"]["diffuse"], 4 + 2);
    }

    #[test]
    fn a_stopped_addition_is_cleaned_up_before_a_retry() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = base_corpus(dir.path());
        let root = dir.path().join("lib");
        dds(&root.join("ck/a.dds"), 16, 16, halves(16));
        dds(&root.join("ck/b.dds"), 16, 16, halves(16));
        // What a run that stopped after `sdc.toml` and before `corpus.json` leaves: a staging folder, and its pin.
        let staging = corpus.join("_staging-hair-lib");
        png(&staging.join("hair-lib/ck/junk.png"), 16, 16, halves(16));
        fs::write(staging.join("sdc.toml"), "").unwrap();
        append_pins(
            &corpus.join("cutout"),
            &[(
                "hair-lib/ck/junk.png".into(),
                "diffuse".into(),
                AlphaPolicy::Cutout,
                127,
            )],
        )
        .unwrap();
        assert_eq!(add_folder_source(&corpus, &root, &lib(10), SEED), 2);
        assert!(!staging.exists());
        let doc: toml::Table = fs::read_to_string(corpus.join("cutout/sdc.toml"))
            .unwrap()
            .parse()
            .unwrap();
        let mut pinned: Vec<&str> = doc["files"]
            .as_table()
            .unwrap()
            .keys()
            .map(String::as_str)
            .filter(|k| k.starts_with("hair-lib/"))
            .collect();
        pinned.sort();
        assert_eq!(pinned, ["hair-lib/ck/a.png", "hair-lib/ck/b.png"]);
        assert_eq!(pinned, inputs(&corpus, "hair-lib"));
        assert!(!corpus.join("cutout/hair-lib/ck/junk.png").exists());
        assert_eq!(body(&corpus)["extra_sources"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_recorded_addition_whose_files_did_not_move_is_finished_on_retry() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = base_corpus(dir.path());
        let root = dir.path().join("lib");
        dds(&root.join("ck/a.dds"), 16, 16, halves(16));
        assert_eq!(add_folder_source(&corpus, &root, &lib(10), SEED), 1);
        // A run that stopped after `corpus.json` and before the folder moved in.
        let placed = corpus.join("cutout/hair-lib");
        let staged = corpus.join("_staging-hair-lib/hair-lib");
        fs::create_dir_all(staged.parent().unwrap()).unwrap();
        fs::rename(&placed, &staged).unwrap();
        let again = std::panic::catch_unwind(|| add_folder_source(&corpus, &root, &lib(10), SEED))
            .expect_err("a recorded source is not added twice");
        let message = again.downcast_ref::<String>().cloned().unwrap_or_default();
        assert!(message.contains("hair-lib is already in"), "{message}");
        assert!(placed.join("ck/a.png").is_file());
        assert!(!corpus.join("_staging-hair-lib").exists());
        assert_eq!(inputs(&corpus, "hair-lib"), ["hair-lib/ck/a.png"]);
    }

    #[test]
    fn the_mesh_trigger_is_the_fixed_200_whatever_the_fill_cap() {
        let entries = |class: &str, n: usize| -> Vec<Value> {
            (0..n)
                .map(|_| json!({"class": class, "source": "t10k"}))
                .collect()
        };
        let mut all = entries("hair", 190);
        all.extend(entries("foliage", 190));
        // Hair has 210 candidates (not short), foliage 150: at a fill cap of 250 only foliage is filled, by 60.
        let body = json!({"candidates": {"hair": 210, "foliage": 150}, "entries": all});
        assert_eq!(mesh_wants(&body, 250), BTreeMap::from([("foliage", 60)]));
        // A class at exactly 200 candidates is not short either.
        let body = json!({"candidates": {"hair": 200, "foliage": 199}, "entries": []});
        assert_eq!(mesh_wants(&body, 20), BTreeMap::from([("foliage", 20)]));
    }

    #[test]
    fn a_mesh_that_cannot_be_read_is_a_scan_error_not_an_empty_list() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("bad.nif");
        fs::write(&bad, b"not a nif at all").unwrap();
        let why = read_nif_alpha(&bad).unwrap_err();
        assert!(why.starts_with("parse failed"), "{why}");
        let why = read_nif_alpha(&dir.path().join("gone.nif")).unwrap_err();
        assert!(why.starts_with("read failed"), "{why}");
        // The evidence carries the file and the reason.
        let nifs = BTreeMap::from([("meshes/bad.nif".to_owned(), bad.clone())]);
        let (evidence, errors) = mesh_evidence(&nifs, read_nif_alpha);
        assert!(evidence.is_empty());
        assert_eq!(errors.len(), 1);
        assert!(errors[0]["path"].as_str().unwrap().ends_with("bad.nif"));
        assert!(errors[0]["why"]
            .as_str()
            .unwrap()
            .starts_with("parse failed"));
        // A mod folder that is not there is a walk error with its path.
        let (files, errors) = winning_files(&[dir.path().join("no-such-mod")], "meshes", &["nif"]);
        assert!(files.is_empty());
        assert_eq!(errors.len(), 1);
        assert!(errors[0]["path"].as_str().unwrap().ends_with("no-such-mod"));
    }

    #[test]
    fn the_nif_reader_gives_the_alpha_property_of_a_real_mesh() {
        let dir = tempfile::tempdir().unwrap();
        let mesh = dir.path().join("fern.nif");
        fs::write(&mesh, fern_mesh()).unwrap();
        let rows = read_nif_alpha(&mesh).unwrap();
        let fern: Vec<_> = rows
            .iter()
            .filter(|(t, _)| t == "textures/fern/tripwirefern01.dds")
            .collect();
        assert!(!fern.is_empty(), "{rows:?}");
        assert!(fern.iter().all(|(_, a)| *a == both(128)), "{fern:?}");
        let (evidence, _) =
            mesh_evidence(&BTreeMap::from([("m".to_owned(), mesh)]), read_nif_alpha);
        assert_eq!(
            mesh_pin(&evidence["textures/fern/tripwirefern01.dds"]),
            Some((AlphaPolicy::CutoutBlend, 128))
        );
        // A Skyrim LE mesh is skipped, not an error.
        let le = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../nif/tests/fixtures/TestNifFile_Animated_LE.nif");
        assert_eq!(read_nif_alpha(&le), Ok(vec![]));
    }

    fn both(threshold: u8) -> MeshAlpha {
        MeshAlpha {
            blend: true,
            test: true,
            threshold,
        }
    }

    #[test]
    fn a_real_mesh_gives_its_texture_its_pin_through_the_entry_point() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = base_corpus(dir.path());
        let inst = instance(dir.path());
        fs::create_dir_all(inst.join("mods/m/meshes/plants")).unwrap();
        fs::write(inst.join("mods/m/meshes/plants/fern.nif"), fern_mesh()).unwrap();
        dds(
            &inst.join("mods/m/textures/fern/tripwirefern01.dds"),
            16,
            16,
            halves(16),
        );
        let run = mesh_run(dir.path(), &corpus, &inst);
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(
            inputs(&corpus, "mo2"),
            ["mo2/textures/fern/tripwirefern01.png"]
        );
        let cutout = corpus.join("cutout");
        let planned = plan(&cutout, &dir.path().join("out"), "");
        let job = planned
            .jobs
            .iter()
            .find(|j| rel_of(&cutout, &j.input) == "mo2/textures/fern/tripwirefern01.png")
            .unwrap();
        assert_eq!(job.profile.alpha.policy, AlphaPolicy::CutoutBlend);
        assert_eq!(job.profile.alpha.threshold, 128);
        assert_eq!(body(&corpus)["scan_errors"], Value::Null);
    }

    #[test]
    fn an_unreadable_winning_mesh_is_kept_in_corpus_json() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = base_corpus(dir.path());
        let inst = instance(dir.path());
        fs::create_dir_all(inst.join("mods/m/meshes")).unwrap();
        fs::write(inst.join("mods/m/meshes/bad.nif"), b"not a nif at all").unwrap();
        let run = mesh_run(dir.path(), &corpus, &inst);
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        let body = body(&corpus);
        let errors = body["scan_errors"].as_array().expect("scan_errors");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0]["source"], "mo2");
        assert!(errors[0]["path"].as_str().unwrap().ends_with("bad.nif"));
        assert!(errors[0]["why"]
            .as_str()
            .unwrap()
            .starts_with("parse failed"));
        assert!(!corpus.join("_staging-mo2").exists());
    }

    #[test]
    fn the_mesh_threshold_decides_the_alpha_check() {
        let dir = tempfile::tempdir().unwrap();
        let corpus = base_corpus(dir.path());
        let tex = dir.path().join("tex");
        let (mut textures, mut evidence) = (BTreeMap::new(), BTreeMap::new());
        // 248 texels at 0 and 8 at 110: near-binary 96.9 %, passing 3.1 % at 100 and none at 127.
        for (name, threshold) in [("plants/a", 100), ("plants/b", 127)] {
            let game = format!("textures/{name}.dds");
            dds(&tex.join(&game), 16, 16, |x, y| {
                if y == 0 && x < 8 {
                    110
                } else {
                    0
                }
            });
            textures.insert(game.clone(), tex.join(&game));
            evidence.insert(game, vec![tested(threshold)]);
        }
        let wants = BTreeMap::from([("foliage", 10)]);
        assert_eq!(
            add_mesh_textures(&corpus, SEED, &wants, &evidence, &textures, vec![]),
            1
        );
        assert_eq!(inputs(&corpus, "mo2"), ["mo2/textures/plants/a.png"]);
        let body = body(&corpus);
        let why = body["dropped"][0]["why"].as_str().unwrap();
        assert!(
            why.starts_with("alpha is not a near-binary cutout at threshold 127"),
            "{why}"
        );
    }
}
