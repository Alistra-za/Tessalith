//! Batch P1: the planner's per-file lookups must not grow with the batch. Each test counts the visits one lookup makes
//! (`engine::visits`, `test-hooks`) on a synthetic batch of thousands of sets, which no allocation budget sees, and
//! pins the answer the lookup gives (Notes HH1, DY).
use engine::config::*;
use engine::discover::{InputFile, InputKind};
use engine::group::TextureSet;
use engine::helper::plan::{plan_fills, AlphaFacts, FillPlan};
use engine::helper::report::reports;
use engine::helper::{FillJob, HelperRead, HelperRole};
use engine::overrides::parse_set;
use engine::pack::plan::{plan_packing, PackPlan};
use engine::pack::PackSource;
use engine::policy::*;
use engine::presets::PresetRegistry;
use engine::visits::{self, Row};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// A batch this size makes any lookup that visits every set for every file count in the tens of millions.
const N: usize = 6000;

fn file(set: &str, name: &str) -> InputFile {
    let stem = name.trim_end_matches(".png");
    InputFile {
        path: PathBuf::from(format!("in/textures/{set}/{name}")),
        rel: format!("{set}/{name}").into(),
        game_path: format!("textures/{set}/{name}"),
        output: PathBuf::from(format!("out/textures/{set}/{stem}.dds")),
        kind: InputKind::Image,
        real_rel: None,
    }
}

fn registry() -> &'static PresetRegistry {
    static REG: std::sync::OnceLock<PresetRegistry> = std::sync::OnceLock::new();
    REG.get_or_init(|| PresetRegistry::builtin().unwrap())
}

fn job(f: &InputFile, set: &str, subtype: Subtype, status: JobStatus) -> ResolvedJob {
    let reg = registry();
    ResolvedJob {
        input: f.path.clone(),
        output: f.output.clone(),
        game_path: f.game_path.clone(),
        set_key: format!("textures/{set}"),
        profile: reg.base_profile(Target::Cs, subtype),
        provenance: BTreeMap::new(),
        suggestions: vec![],
        warnings: vec![],
        status,
        suffix_alias: None,
        source: None,
        pack: None,
        bake: None,
        shader: None,
        derive: None,
        cube: None,
        fill: None,
        unknown_suffix: false,
        format_from_preset: false,
        bc1_alpha_before_storage: None,
        read_by_non_pbr: false,
        hdr_source: false,
        opaque_alpha: false,
        data_alpha: false,
        offer: Default::default(),
    }
}

fn set(key: &str, members: Vec<usize>, shares: Vec<usize>) -> TextureSet {
    TextureSet {
        key: format!("textures/{key}"),
        members,
        suffixes: Default::default(),
        shared_skin: false,
        shares,
    }
}

fn with_ctx<R>(f: impl FnOnce(&ResolveCtx) -> R) -> R {
    let allow = Default::default();
    let ctx = ResolveCtx {
        target: Target::Cs,
        registry: registry(),
        preset: "cs-quality",
        user_config: None,
        project_config: None,
        overrides: &[],
        accept: AcceptSuggestions::High,
        allow: &allow,
        files: &engine::overrides::NO_FILE_SCOPES,
        shaders: &NO_SHADERS,
        mesh_alpha: &NO_MESH_ALPHA,
        edge_evidence: &NO_EDGE_EVIDENCE,
    };
    f(&ctx)
}

fn fill_job(helper: &InputFile) -> FillJob {
    FillJob {
        source: PackSource {
            path: helper.path.clone(),
            role: RawMap::Opacity,
            stamp: None,
            read: None,
        },
        read: None,
        invert: false,
        assigned: false,
    }
}

/// Note HH1: `a/a_opacity.png` (a helper by name) is shared into `c` and `b` (twice in `b`'s list); `d` shares
/// nothing. A job of `b` fills from it. The reverse index must give the same sharers, in set-key order, and the
/// same used-by and outputs as testing each set's list.
#[test]
fn sharing_sets_are_found_in_key_order_and_once() {
    let helper = file("a", "a_opacity.png");
    let plain = file("b", "b.png");
    let c_img = file("c", "c.png");
    let d_img = file("d", "d.png");
    let files = vec![helper.clone(), plain.clone(), c_img.clone(), d_img.clone()];
    // Out of key order on purpose: `reports` sorts.
    let sets = vec![
        set("d", vec![3], vec![]),
        set("c", vec![2], vec![0]),
        set("b", vec![1], vec![0, 0]),
        set("a", vec![0], vec![]),
    ];
    let mut filled = job(&plain, "b", Subtype::Diffuse, JobStatus::Ready);
    filled.fill = Some(fill_job(&helper));
    let jobs = vec![
        filled,
        job(&c_img, "c", Subtype::Diffuse, JobStatus::Ready),
        job(&d_img, "d", Subtype::Diffuse, JobStatus::Ready),
    ];
    let rep = with_ctx(|ctx| reports(ctx, &sets, &files, &jobs, &FillPlan::default()));
    assert_eq!(rep.len(), 1, "{rep:?}");
    let r = &rep[0];
    assert_eq!(r.set_key, "textures/a");
    assert_eq!(r.role, HelperRole::Raw(RawMap::Opacity));
    assert_eq!(r.shared_with, ["textures/b", "textures/c"]);
    assert_eq!(r.used_by, ["textures/b"]);
    assert_eq!(r.outputs, [PathBuf::from("out/textures/b/b.dds")]);
}

#[test]
fn a_large_batch_finds_sharers_without_visiting_every_set_per_file() {
    let files: Vec<InputFile> = (0..N)
        .map(|i| file(&format!("s{i:05}"), &format!("s{i:05}.png")))
        .collect();
    let sets: Vec<TextureSet> = (0..N)
        .map(|i| set(&format!("s{i:05}"), vec![i], vec![]))
        .collect();
    let jobs: Vec<ResolvedJob> = (0..N)
        .map(|i| {
            job(
                &files[i],
                &format!("s{i:05}"),
                Subtype::Diffuse,
                JobStatus::Ready,
            )
        })
        .collect();
    visits::reset();
    let rep = with_ctx(|ctx| reports(ctx, &sets, &files, &jobs, &FillPlan::default()));
    assert!(rep.is_empty());
    let seen = visits::get(Row::ReportShares);
    assert!(
        seen <= 4 * N as u64,
        "{seen} set visits for {N} files in {N} sets"
    );
}

/// Opacity helper and colour file of each of `n` sets: the helper's suggested fill targets the colour file.
fn opacity_batch(n: usize) -> (Vec<TextureSet>, Vec<InputFile>, Vec<ResolvedJob>) {
    let mut files = vec![];
    let mut jobs = vec![];
    let mut sets = vec![];
    for i in 0..n {
        let s = format!("s{i:05}");
        let colour = file(&s, &format!("{s}.png"));
        let helper = file(&s, &format!("{s}_opacity.png"));
        jobs.push(job(&colour, &s, Subtype::Diffuse, JobStatus::Ready));
        jobs.push(job(
            &helper,
            &s,
            Subtype::GenericData,
            JobStatus::PackingInput {
                role: RawMap::Opacity,
            },
        ));
        sets.push(set(&s, vec![files.len(), files.len() + 1], vec![]));
        files.push(colour);
        files.push(helper);
    }
    (sets, files, jobs)
}

fn facts(files: &[InputFile]) -> BTreeMap<PathBuf, AlphaFacts> {
    files
        .iter()
        .map(|f| {
            (
                f.path.clone(),
                AlphaFacts {
                    empty: true,
                    size: (4, 4),
                },
            )
        })
        .collect()
}

/// Note DY (Ruling 8): a helper fills the first by input of the set's plain jobs that accept the alpha, never itself
/// and never a job of another set's file, whatever the job order.
#[test]
fn a_fill_takes_the_first_member_job_by_input() {
    let b = file("x", "b.png");
    let a = file("x", "a.png");
    let helper = file("x", "x_opacity.png");
    let other = file("y", "0.png");
    let files = vec![b.clone(), a.clone(), helper.clone(), other.clone()];
    // `b.png` is first in plan order, `a.png` first by input; `0.png` belongs to another set and sorts before both.
    let mut jobs = vec![
        job(&b, "x", Subtype::Diffuse, JobStatus::Ready),
        job(&other, "y", Subtype::Diffuse, JobStatus::Ready),
        job(&a, "x", Subtype::Diffuse, JobStatus::Ready),
        job(
            &helper,
            "x",
            Subtype::GenericData,
            JobStatus::PackingInput {
                role: RawMap::Opacity,
            },
        ),
    ];
    // `0.png` is shared into `x` as well: a shared file is a helper there, never a target.
    let sets = vec![set("x", vec![0, 1, 2], vec![3])];
    let plan = with_ctx(|ctx| plan_fills(ctx, &sets, &files, &mut jobs, &facts(&files)));
    assert_eq!(plan.candidates.len(), 1, "{:?}", plan.not_used);
    assert_eq!(plan.candidates[0].target, a.path);
}

#[test]
fn a_large_batch_picks_fill_targets_without_scanning_every_job() {
    let (sets, files, mut jobs) = opacity_batch(N);
    let f = facts(&files);
    visits::reset();
    let plan = with_ctx(|ctx| plan_fills(ctx, &sets, &files, &mut jobs, &f));
    assert_eq!(plan.candidates.len(), N);
    let seen = visits::get(Row::FillTargets);
    assert!(seen <= 8 * N as u64, "{seen} job visits for {N} helpers");
}

/// Note DY: a recipe's raw sources in `plan_packing`; set `x` has a roughness, a metallic and an AO map.
fn raw_batch(n: usize) -> (Vec<TextureSet>, Vec<InputFile>, Vec<ResolvedJob>) {
    let mut files = vec![];
    let mut jobs = vec![];
    let mut sets = vec![];
    for i in 0..n {
        let s = format!("s{i:05}");
        let first = files.len();
        for (suffix, role) in [
            ("roughness", RawMap::Roughness),
            ("metallic", RawMap::Metallic),
            ("ao", RawMap::Ao),
        ] {
            let f = file(&s, &format!("{s}_{suffix}.png"));
            jobs.push(job(
                &f,
                &s,
                Subtype::GenericData,
                JobStatus::PackingInput { role },
            ));
            files.push(f);
        }
        sets.push(set(&s, (first..files.len()).collect(), vec![]));
    }
    (sets, files, jobs)
}

fn pack(
    ctx: &ResolveCtx,
    sets: &[TextureSet],
    files: &[InputFile],
    jobs: &mut Vec<ResolvedJob>,
) -> PackPlan {
    plan_packing(
        ctx,
        sets,
        files,
        jobs,
        &[],
        &[],
        &mut vec![],
        &BTreeMap::new(),
        &BTreeSet::new(),
        &BTreeSet::new(),
        &BTreeSet::new(),
        &FillPlan::default(),
        Path::new("out"),
    )
}

/// Note DY: a recipe source's explicit read comes from the first image input with its path, so a hand-set
/// `helper.read` reaches the recipe. A pin of today's answer: the DDS twin of the path matches the same override, so
/// this test alone would not catch a lookup that drops the image-kind filter.
#[test]
fn a_recipe_source_takes_its_read_from_the_first_image_input() {
    let (_, mut files, mut jobs) = raw_batch(1);
    // A kept DDS twin of the roughness path comes first and is no image input.
    let mut twin = files[0].clone();
    twin.kind = InputKind::Dds;
    files.insert(0, twin);
    let sets = vec![set("s00000", vec![1, 2, 3], vec![])];
    let overrides = vec![parse_set("file:**/s00000_roughness.png.helper.read=g").unwrap()];
    let reg = registry();
    let allow = Default::default();
    let ctx = ResolveCtx {
        target: Target::Cs,
        registry: reg,
        preset: "cs-quality",
        user_config: None,
        project_config: None,
        overrides: &overrides,
        accept: AcceptSuggestions::High,
        allow: &allow,
        files: &engine::overrides::NO_FILE_SCOPES,
        shaders: &NO_SHADERS,
        mesh_alpha: &NO_MESH_ALPHA,
        edge_evidence: &NO_EDGE_EVIDENCE,
    };
    let plan = pack(&ctx, &sets, &files, &mut jobs);
    assert_eq!(plan.candidates.len(), 1);
    let reads: Vec<(String, Option<HelperRead>)> = plan.candidates[0]
        .job
        .sources
        .iter()
        .map(|s| {
            (
                s.path.file_name().unwrap().to_string_lossy().into_owned(),
                s.read,
            )
        })
        .collect();
    assert_eq!(
        reads,
        [
            ("s00000_roughness.png".to_string(), Some(HelperRead::G)),
            ("s00000_metallic.png".to_string(), None),
            ("s00000_ao.png".to_string(), None),
        ]
    );
}

#[test]
fn a_large_batch_reads_recipe_sources_without_scanning_every_file() {
    let n = N / 2;
    let (sets, files, mut jobs) = raw_batch(n);
    visits::reset();
    let plan = with_ctx(|ctx| pack(ctx, &sets, &files, &mut jobs));
    assert_eq!(plan.candidates.len(), n);
    let seen = visits::get(Row::PackImages);
    let files = files.len() as u64;
    assert!(seen <= 4 * files, "{seen} file visits for {files} files");
}

/// The key-sorted order the planner's searches rely on (`api::set_by_key`, the joins) survives a set edit: a Rename
/// that moves a key past its neighbour is sorted again, so the first set of a key is still the one a scan finds.
#[test]
fn edited_sets_come_back_sorted_by_key() {
    let root = Path::new("out");
    let files = vec![file("a", "b.png"), file("a", "d.png")];
    let mut sets = vec![set("x", vec![0], vec![]), set("y", vec![1], vec![])];
    sets[0].key = engine::sets::set_key(root, "a/b");
    sets[1].key = engine::sets::set_key(root, "a/d");
    let edits = [engine::sets::SetEdit::Rename {
        from: "a/d".into(),
        to: "a/a".into(),
    }];
    let stale =
        engine::sets::apply_set_edits(&mut sets, &files, None, root, &BTreeMap::new(), &edits);
    assert!(stale.is_empty(), "{stale:?}");
    let keys: Vec<&str> = sets.iter().map(|s| s.key.as_str()).collect();
    assert_eq!(keys, ["out/a/a", "out/a/b"]);
}
