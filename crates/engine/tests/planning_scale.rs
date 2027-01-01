//! Batch P1: the planner's per-file lookups must not grow with the batch. Each test counts the visits one lookup makes
//! (`engine::visits`, `test-hooks`) on a synthetic batch of thousands of sets, which no allocation budget sees, and
//! pins the answer the lookup gives (Notes HH1, DY).
use engine::also::derive_sets;
use engine::api::{BatchRequest, Plan, SkippedFile};
use engine::codes::Code;
use engine::config::*;
use engine::discover::{InputFile, InputKind};
use engine::group::{join_detail_n, join_helpers, join_skin_wet, TextureSet};
use engine::helper::plan::{plan_fills, AlphaFacts, FillPlan};
use engine::helper::report::reports;
use engine::helper::{FillJob, HelperRead, HelperRole};
use engine::overrides::parse_set;
use engine::pack::plan::{plan_packing, PackPlan};
use engine::pack::PackSource;
use engine::policy::*;
use engine::presets::PresetRegistry;
use engine::shader::{Shader, ShaderOrigin, ShaderPick};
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
        named: None,
        entries: vec![],
        unknown_suffix: false,
        format_from_preset: false,
        target_replacement: None,
        flip_green_forced: false,
        bc1_alpha_before_storage: None,
        read_by_non_pbr: false,
        keeps_blue: false,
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
        rules: None,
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
        export: std::path::Path::new(""),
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
    let rep = with_ctx(|ctx| {
        reports(
            ctx,
            &sets,
            &files,
            &jobs,
            &FillPlan::default(),
            &Default::default(),
            &Default::default(),
        )
    });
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
    let rep = with_ctx(|ctx| {
        reports(
            ctx,
            &sets,
            &files,
            &jobs,
            &FillPlan::default(),
            &Default::default(),
            &Default::default(),
        )
    });
    assert!(rep.is_empty());
    // One index over the sets, built once; each set is visited once and no set has a share to list.
    assert_eq!(visits::get(Row::SharerBuilds), 1);
    let seen = visits::get(Row::ReportShares);
    assert_eq!(
        seen, N as u64,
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
    // Each helper looks at the jobs of its two member files and no others.
    let seen = visits::get(Row::FillTargets);
    assert_eq!(seen, 2 * N as u64, "{seen} job visits for {N} helpers");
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
    packed_outputs: &BTreeMap<(String, String), PathBuf>,
) -> PackPlan {
    plan_packing(
        ctx,
        sets,
        files,
        jobs,
        &[],
        &[],
        &mut vec![],
        packed_outputs,
        &BTreeMap::new(),
        &BTreeSet::new(),
        &BTreeSet::new(),
        &FillPlan::default(),
        Path::new("out"),
        &BTreeSet::new(),
    )
}

/// Note DY: a recipe source's explicit read comes from the first image input with its path. Three records share the
/// roughness path, each read by an override of its own (relative paths differ): a DDS twin first (`r`), the image
/// (`g`), then a second image (`b`). Dropping the image-kind filter gives `r`; last-wins gives `b`.
#[test]
fn a_recipe_source_takes_its_read_from_the_first_image_input() {
    let (_, mut files, mut jobs) = raw_batch(1);
    let base = files[0].clone();
    let as_at = |rel: &str, kind| {
        let mut f = base.clone();
        f.rel = PathBuf::from(rel);
        f.game_path = format!("textures/{rel}");
        f.kind = kind;
        f
    };
    files[0].rel = PathBuf::from("one/rough.png");
    files[0].game_path = "textures/one/rough.png".into();
    let twin = as_at("dds/rough.png", InputKind::Dds);
    let second = as_at("two/rough.png", InputKind::Image);
    files.insert(0, twin);
    files.push(second);
    // Members: the roughness image (1), metallic (2) and AO (3).
    let sets = vec![set("s00000", vec![1, 2, 3], vec![])];
    let overrides = vec![
        parse_set("file:dds/rough.png.helper.read=r").unwrap(),
        parse_set("file:one/rough.png.helper.read=g").unwrap(),
        parse_set("file:two/rough.png.helper.read=b").unwrap(),
    ];
    let reg = registry();
    let allow = Default::default();
    let ctx = ResolveCtx {
        rules: None,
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
        export: std::path::Path::new(""),
    };
    let plan = pack(&ctx, &sets, &files, &mut jobs, &BTreeMap::new());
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
    let plan = with_ctx(|ctx| pack(ctx, &sets, &files, &mut jobs, &BTreeMap::new()));
    assert_eq!(plan.candidates.len(), n);
    // One index over every file, built once, and one lookup per recipe source.
    assert_eq!(visits::get(Row::PackBuilds), 1);
    // No explicit packed path: no index of writers.
    assert_eq!(visits::get(Row::PackOutputs), 0);
    let seen = visits::get(Row::PackImages);
    let files = files.len() as u64;
    assert_eq!(seen, 2 * files, "{seen} file visits for {files} files");
}

/// An explicit packed path is looked up among the other writers, not compared with each of them: one fold for each
/// writing job, each recipe and each lookup. The paths differ from the default ones in case only, so the plan also
/// shows that the key matched.
#[test]
fn a_large_batch_checks_explicit_packed_paths_without_scanning_every_output() {
    let n = N / 2;
    let (sets, files, mut jobs) = raw_batch(n);
    let mut packed = BTreeMap::new();
    for set in &sets {
        let s = &set.key;
        let f = file(s, &format!("{s}.png"));
        jobs.push(job(&f, s, Subtype::Diffuse, JobStatus::Ready));
        let out = PathBuf::from(format!("out/textures/{s}/{s}_RMAOS.dds"));
        packed.insert((s.clone(), "rmaos".to_string()), out);
    }
    visits::reset();
    let plan = with_ctx(|ctx| pack(ctx, &sets, &files, &mut jobs, &packed));
    assert_eq!(plan.candidates.len(), n);
    for c in &plan.candidates {
        let want = &packed[&(c.set_key.clone(), "rmaos".to_string())];
        assert_eq!(&c.virtual_input.output, want);
    }
    assert_eq!(visits::get(Row::PackOutputs), 3 * n as u64);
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

fn aliases() -> BTreeMap<String, String> {
    BTreeMap::new()
}

/// Sets and files of `n` hosts `tNNNN`, each with a companion set `tNNNN_<tail>` holding one file `tNNNN<ext>.png`,
/// in key order.
fn host_pairs(n: usize, tail: &str, ext: &str) -> (Vec<TextureSet>, Vec<InputFile>) {
    let mut files = vec![];
    let mut sets = vec![];
    for i in 0..n {
        let host = format!("t{i:04}");
        files.push(file("a", &format!("{host}.png")));
        files.push(file("a", &format!("{host}{ext}.png")));
        sets.push(set(&format!("a/{host}"), vec![2 * i], vec![]));
        sets.push(set(&format!("a/{host}_{tail}"), vec![2 * i + 1], vec![]));
    }
    (sets, files)
}

/// What a join leaves: each set's key, members and suffixes, by key.
fn shape(sets: &[TextureSet]) -> Vec<(String, Vec<usize>, Vec<String>)> {
    let mut v: Vec<_> = sets
        .iter()
        .map(|s| {
            (
                s.key.clone(),
                s.members.clone(),
                s.suffixes.iter().cloned().collect(),
            )
        })
        .collect();
    v.sort();
    v
}

type Join = fn(&mut Vec<TextureSet>, &[InputFile], &BTreeMap<String, String>);

/// The odd files (`tNNNN_mask.png`) are the hand-set helpers.
fn helpers(sets: &mut Vec<TextureSet>, files: &[InputFile], a: &BTreeMap<String, String>) {
    join_helpers(sets, files, a, |i| i % 2 == 1);
}

fn wet(sets: &mut Vec<TextureSet>, files: &[InputFile], a: &BTreeMap<String, String>) {
    join_skin_wet(sets, files, a, |_| true);
}

fn detail_n(sets: &mut Vec<TextureSet>, files: &[InputFile], a: &BTreeMap<String, String>) {
    join_detail_n(sets, files, a, |_| true);
}

/// Notes DY, R, GW1: each join moves the companion's file into its host, whatever order the sets come in; a
/// companion with no host stays alone.
#[test]
fn joins_find_hosts_the_same_in_sorted_and_unsorted_sets() {
    let cases: [(&str, &str, Join); 3] = [
        ("mask", "_mask", helpers),
        ("wet", "_wet", wet),
        ("detail", "_detail_n", detail_n),
    ];
    for (tail, ext, join) in cases {
        let (mut sets, mut files) = host_pairs(4, tail, ext);
        // An orphan companion: no host `t9999` exists. Its index is even, so the helper join leaves it too.
        files.push(file("a", &format!("t9999{ext}.png")));
        sets.push(set(
            &format!("a/t9999_{tail}"),
            vec![files.len() - 1],
            vec![],
        ));
        let mut sorted = sets.clone();
        join(&mut sorted, &files, &aliases());
        let mut reversed: Vec<TextureSet> = sets.into_iter().rev().collect();
        join(&mut reversed, &files, &aliases());
        assert_eq!(shape(&sorted), shape(&reversed), "{tail}");
        let shaped = shape(&sorted);
        let host = shaped.iter().find(|(k, ..)| k == "textures/a/t0002");
        assert_eq!(host.map(|h| &h.1[..]), Some(&[4, 5][..]), "{tail}: joined");
        let keys: Vec<&String> = shaped.iter().map(|(k, ..)| k).collect();
        assert!(
            keys.contains(&&format!("textures/a/t9999_{tail}")),
            "{tail}: orphan stays"
        );
        assert!(
            !keys.contains(&&format!("textures/a/t0002_{tail}")),
            "{tail}: emptied set dropped"
        );
    }
}

#[test]
fn a_large_batch_joins_without_scanning_the_sets_per_companion() {
    let n = N - N / 6;
    let cases: [(&str, &str, Join); 3] = [
        ("mask", "_mask", helpers),
        ("wet", "_wet", wet),
        ("detail", "_detail_n", detail_n),
    ];
    for (tail, ext, join) in cases {
        let (mut sets, files) = host_pairs(n, tail, ext);
        visits::reset();
        join(&mut sets, &files, &aliases());
        assert_eq!(sets.len(), n, "{tail}: every companion joined its host");
        // The sortedness check runs once per join, not per lookup; each companion searches at least once.
        assert_eq!(visits::get(Row::SortChecks), 1, "{tail}");
        let seen = visits::get(Row::JoinKeys);
        assert!(
            (n as u64..=40 * n as u64).contains(&seen),
            "{tail}: {seen} key comparisons for {n} companions"
        );
    }
}

/// A PBR plan of the given sets: every job and skipped record is the plan's, in the order given.
fn pbr_plan(keys: &[String], jobs: Vec<ResolvedJob>, skipped: Vec<SkippedFile>) -> Plan {
    let request = BatchRequest::new(vec![], PathBuf::from("out"), Target::Cs);
    let registry = PresetRegistry::builtin().unwrap();
    let mut plan = Plan::of_jobs(request, registry, "cs-quality".into(), Target::Cs, jobs);
    plan.skipped = skipped;
    plan.shaders = keys
        .iter()
        .map(|k| {
            let pick = ShaderPick {
                shader: Shader::Pbr.into(),
                provenance: ShaderOrigin::Set,
                wanted: None,
            };
            (k.clone(), pick)
        })
        .collect();
    plan
}

/// The key of PBR set `id` under the plan's output root.
fn pbr_key(id: &str) -> String {
    let root = BatchRequest::new(vec![], PathBuf::from("out"), Target::Cs).output_root;
    engine::sets::set_key(&root, id)
}

fn pbr_job(set: &str, name: &str, subtype: Subtype, status: JobStatus) -> ResolvedJob {
    let f = file(set, &format!("{name}.png"));
    let mut j = job(&f, set, subtype, status);
    j.set_key = pbr_key(set);
    j
}

fn kept_record(set: &str, name: &str) -> SkippedFile {
    SkippedFile {
        path: PathBuf::from(format!("in/textures/{set}/{name}.dds")),
        output: PathBuf::from(format!("out/textures/{set}/{name}.dds")),
        set: Some(pbr_key(set)),
        code: Some(Code::InDdsSkipped),
        reason: String::new(),
    }
}

/// Note CN (derive): a PBR set's members, albedo and normal come from its own jobs and skipped files, in plan order,
/// with the other sets' interleaved; a set with a failed map or a skip id is dropped with its note.
#[test]
fn derived_sets_take_their_own_jobs_and_skipped_files() {
    let ok = JobStatus::Ready;
    let jobs = vec![
        pbr_job("pbr/a", "a", Subtype::PbrAlbedo, ok.clone()),
        pbr_job("pbr/b", "b", Subtype::PbrAlbedo, ok.clone()),
        pbr_job("pbr/a", "a_n", Subtype::PbrNormal, ok.clone()),
        pbr_job("pbr/c", "c", Subtype::PbrAlbedo, ok.clone()),
        pbr_job(
            "pbr/b",
            "b_n",
            Subtype::PbrNormal,
            JobStatus::Error { codes: vec![] },
        ),
        pbr_job("pbr/c", "c_n", Subtype::PbrNormal, ok),
    ];
    let skipped = vec![kept_record("pbr/a", "a_old"), kept_record("pbr/b", "b_old")];
    let keys: Vec<String> = ["pbr/a", "pbr/b", "pbr/c"]
        .iter()
        .map(|s| pbr_key(s))
        .collect();
    let plan = pbr_plan(&keys, jobs, skipped);
    let skip = BTreeSet::from(["pbr/c".to_string()]);
    let (sets, drop, notes) = derive_sets(&plan, &skip);
    let p = |s: &str| PathBuf::from(format!("in/textures/pbr/{s}"));
    assert_eq!(sets.len(), 1);
    assert_eq!(sets[0].id, "pbr/a");
    assert_eq!(
        sets[0].members,
        [p("a/a.png"), p("a/a_n.png"), p("a/a_old.dds")]
    );
    assert_eq!(sets[0].albedo, Some(p("a/a.png")));
    assert_eq!(sets[0].normal, Some(p("a/a_n.png")));
    assert_eq!(sets[0].dds, [p("a/a_old.dds")]);
    // `b` has a failed map, `c` is in `skip`: both drop their members, in set-key order.
    assert_eq!(
        drop,
        [
            p("b/b.png"),
            p("b/b_n.png"),
            p("b/b_old.dds"),
            p("c/c.png"),
            p("c/c_n.png")
        ]
    );
    let notes: Vec<(&str, &str)> = notes
        .iter()
        .map(|n| (n.id.as_str(), n.why.as_str()))
        .collect();
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[0].0, "pbr/b");
    assert!(
        notes[0].1.starts_with("not derived: 1 map failed"),
        "{notes:?}"
    );
    assert_eq!(notes[1].0, "pbr/c");
}

#[test]
fn a_large_batch_derives_sets_without_scanning_every_job_per_set() {
    let n = N / 2;
    let mut keys = vec![];
    let mut jobs = vec![];
    let mut skipped = vec![];
    for i in 0..n {
        let s = format!("pbr/s{i:05}");
        keys.push(pbr_key(&s));
        for (name, st) in [
            (format!("s{i:05}"), Subtype::PbrAlbedo),
            (format!("s{i:05}_n"), Subtype::PbrNormal),
            (format!("s{i:05}_x"), Subtype::GenericData),
            (format!("s{i:05}_y"), Subtype::GenericData),
        ] {
            jobs.push(pbr_job(&s, &name, st, JobStatus::Ready));
        }
        skipped.push(kept_record(&s, &format!("s{i:05}_old")));
    }
    let total = (jobs.len() + skipped.len() + keys.len()) as u64;
    let plan = pbr_plan(&keys, jobs, skipped);
    visits::reset();
    let (sets, drop, notes) = derive_sets(&plan, &BTreeSet::new());
    assert_eq!((sets.len(), drop.len(), notes.len()), (n, 0, 0));
    assert_eq!(visits::get(Row::DerivedBuilds), 1);
    // Every job and record once to index it, then one lookup per set.
    let seen = visits::get(Row::DerivedKeys);
    assert_eq!(
        seen, total,
        "{seen} key visits for {total} jobs, records and sets"
    );
}

/// A PBR export of ordinary sets derives nothing, so it indexes none of their jobs; in a mixed plan only the PBR-family
/// sets' jobs and skipped files are indexed.
#[test]
fn derive_sets_indexes_only_the_pbr_family_sets() {
    let n = N / 2;
    let build = |pbr_sets: usize| {
        let mut keys = vec![];
        let mut jobs = vec![];
        let mut skipped = vec![];
        for i in 0..n {
            let s = format!("pbr/s{i:05}");
            keys.push(pbr_key(&s));
            jobs.push(pbr_job(
                &s,
                &format!("s{i:05}"),
                Subtype::PbrAlbedo,
                JobStatus::Ready,
            ));
            jobs.push(pbr_job(
                &s,
                &format!("s{i:05}_n"),
                Subtype::PbrNormal,
                JobStatus::Ready,
            ));
            skipped.push(kept_record(&s, &format!("s{i:05}_old")));
        }
        let mut plan = pbr_plan(&keys, jobs, skipped);
        for k in &keys[pbr_sets..] {
            plan.shaders.get_mut(k).unwrap().shader = Shader::Default.into();
        }
        plan
    };
    visits::reset();
    let (sets, ..) = derive_sets(&build(0), &BTreeSet::new());
    assert!(sets.is_empty());
    assert_eq!(
        visits::get(Row::DerivedBuilds),
        0,
        "no PBR-family pick, no index"
    );
    assert_eq!(visits::get(Row::DerivedKeys), 0);

    let mixed = build(n / 10);
    visits::reset();
    let (sets, ..) = derive_sets(&mixed, &BTreeSet::new());
    assert_eq!(sets.len(), n / 10);
    assert_eq!(visits::get(Row::DerivedBuilds), 1);
    let eligible = (n / 10) as u64;
    let seen = visits::get(Row::DerivedKeys);
    // Two jobs per eligible set, every skipped record (filtered as it is read), one lookup per eligible set.
    assert_eq!(seen, 3 * eligible + n as u64);
}

/// Note DY (Ruling 8) with an assigned fill: two plain jobs on one input, and a helper whose aspect differs. The error
/// and the fill go to the first of them in plan order, whatever the index orders its buckets by.
#[test]
fn a_fill_with_a_size_mismatch_lands_on_the_first_of_two_jobs_of_one_input() {
    let target = file("x", "x.png");
    let helper = file("x", "x_opacity.png");
    let files = vec![target.clone(), helper.clone()];
    let mut second = job(&target, "x", Subtype::Diffuse, JobStatus::Ready);
    second.output = PathBuf::from("out/textures/x/x_second.dds");
    let mut jobs = vec![
        job(&target, "x", Subtype::Diffuse, JobStatus::Ready),
        second,
        job(
            &helper,
            "x",
            Subtype::GenericData,
            JobStatus::PackingInput {
                role: RawMap::Opacity,
            },
        ),
    ];
    let mut facts = facts(&files);
    facts.get_mut(&helper.path).unwrap().size = (8, 4);
    let sets = vec![set("x", vec![0, 1], vec![])];
    let overrides = vec![parse_set("file:**/x_opacity.png.helper.fills=[\"diffuse.a\"]").unwrap()];
    let allow = Default::default();
    let ctx = ResolveCtx {
        rules: None,
        target: Target::Cs,
        registry: registry(),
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
        export: std::path::Path::new(""),
    };
    plan_fills(&ctx, &sets, &files, &mut jobs, &facts);
    assert!(
        matches!(jobs[0].status, JobStatus::Error { .. }),
        "{:?}",
        jobs[0].status
    );
    assert!(jobs[0].fill.is_some());
    assert!(matches!(jobs[1].status, JobStatus::Ready));
    assert!(jobs[1].fill.is_none());
}

/// Two sets share a key, as a plain scan sees them: the companion joins the first, whether the sets are sorted (searched)
/// or not (scanned).
#[test]
fn joins_give_the_companion_to_the_first_of_equal_host_keys() {
    let cases: [(&str, &str, Join); 3] = [
        ("mask", "_mask", helpers),
        ("wet", "_wet", wet),
        ("detail", "_detail_n", detail_n),
    ];
    for (tail, ext, join) in cases {
        // Files: 0 host, 1 companion, 2 a second host of the same key.
        let (mut sets, mut files) = host_pairs(1, tail, ext);
        files.push(file("a", "t0000b.png"));
        sets.insert(1, set("a/t0000", vec![2], vec![]));
        for s in &mut sets {
            s.key = s.key.replace("textures/textures", "textures");
        }
        let companion = sets.remove(2);
        for order in ["sorted", "unsorted"] {
            let mut input = sets.clone();
            if order == "sorted" {
                input.push(companion.clone());
            } else {
                input.insert(0, companion.clone());
            }
            join(&mut input, &files, &aliases());
            let members: Vec<(&str, &[usize])> = input
                .iter()
                .map(|s| (s.key.as_str(), s.members.as_slice()))
                .collect();
            assert_eq!(
                members,
                [
                    ("textures/a/t0000", &[0, 1][..]),
                    ("textures/a/t0000", &[2][..])
                ],
                "{tail} {order}"
            );
        }
    }
}

/// A derived set's albedo and normal are the first competing job in plan order (two of each, other sets between), and
/// its members are every job input, packed source, helper fill source, mismatched source and skipped file.
#[test]
fn a_derived_set_picks_the_first_competing_maps_and_lists_every_source() {
    use engine::codes::Warning;
    use engine::pack::{ChannelSource, PackJob, RecipeKind};
    let ok = JobStatus::Ready;
    let mut albedo_with_fill = pbr_job("pbr/d", "d1", Subtype::PbrAlbedo, ok.clone());
    albedo_with_fill.fill = Some(fill_job(&file("pbr/d", "d_fill.png")));
    let mut mismatched = pbr_job("pbr/d", "d_x", Subtype::GenericData, ok.clone());
    mismatched.warnings.push(
        Warning::new(Code::PackSizeMismatch, "sizes").with_data(
            serde_json::json!({ "sources": [{ "path": "in/textures/pbr/d/d_odd.png" }] }),
        ),
    );
    let mut packed = pbr_job("pbr/d", "d_rmaos", Subtype::GenericData, ok.clone());
    let src = file("pbr/d", "d_rough.png");
    packed.pack = Some(PackJob {
        kind: RecipeKind::Rmaos,
        channels: [
            ChannelSource::Source {
                path: src.path.clone(),
                role: RawMap::Roughness,
                invert: false,
                channel: None,
            },
            ChannelSource::Fill {
                role: RawMap::Metallic,
                code: 0,
            },
            ChannelSource::Fill {
                role: RawMap::Ao,
                code: 255,
            },
            ChannelSource::Fill {
                role: RawMap::Specular,
                code: 255,
            },
        ],
        gray: GraySource::R,
        sources: vec![PackSource {
            path: src.path.clone(),
            role: RawMap::Roughness,
            stamp: None,
            read: None,
        }],
    });
    let jobs = vec![
        albedo_with_fill,
        pbr_job("pbr/e", "e1", Subtype::PbrAlbedo, ok.clone()),
        pbr_job("pbr/d", "d2", Subtype::PbrAlbedo, ok.clone()),
        pbr_job("pbr/d", "d_n1", Subtype::PbrNormal, ok.clone()),
        pbr_job("pbr/e", "e_n", Subtype::PbrNormal, ok.clone()),
        pbr_job("pbr/d", "d_n2", Subtype::PbrNormal, ok),
        mismatched,
        packed,
    ];
    let keys = vec![pbr_key("pbr/d"), pbr_key("pbr/e")];
    let plan = pbr_plan(&keys, jobs, vec![kept_record("pbr/d", "d_old")]);
    let (sets, ..) = derive_sets(&plan, &BTreeSet::new());
    let d = sets.iter().find(|s| s.id == "pbr/d").unwrap();
    let p = |n: &str| PathBuf::from(format!("in/textures/pbr/d/{n}"));
    assert_eq!(d.albedo, Some(p("d1.png")));
    assert_eq!(d.normal, Some(p("d_n1.png")));
    let mut want = vec![
        p("d1.png"),
        p("d2.png"),
        p("d_n1.png"),
        p("d_n2.png"),
        p("d_x.png"),
        p("d_fill.png"),
        p("d_odd.png"),
        p("d_rough.png"),
        p("d_old.dds"),
    ];
    want.sort();
    assert_eq!(d.members, want);
}

#[test]
fn a_large_cancel_does_not_scan_the_list_per_member() {
    let mut counts = vec![];
    for n in [5000, 10000] {
        let files: Vec<_> = (0..n)
            .map(|i| file(&format!("s{i}"), "s_roughness.png"))
            .collect();
        let sets: Vec<_> = (0..n)
            .map(|i| set(&format!("s{i}"), vec![i], vec![]))
            .collect();
        let cancelled: Vec<_> = files.iter().map(|f| f.path.clone()).collect();
        visits::reset();
        let plan = with_ctx(|ctx| {
            plan_packing(
                ctx,
                &sets,
                &files,
                &mut vec![],
                &[],
                &cancelled,
                &mut vec![],
                &Default::default(),
                &Default::default(),
                &Default::default(),
                &Default::default(),
                &Default::default(),
                Path::new("out"),
                &Default::default(),
            )
        });
        assert!(plan.candidates.is_empty());
        assert_eq!(plan.failed_recipes.len(), n);
        assert_eq!(plan.lost.len(), n);
        counts.push(visits::get(Row::CancelledPaths));
    }
    // One index entry per path and one lookup each for the member and recipe.
    assert_eq!(counts, [15000, 30000]);
}

#[test]
fn vanilla_unused_warnings_visit_jobs_once() {
    let mut counts = vec![];
    for n in [5000, 10000] {
        let files: Vec<_> = (0..n)
            .map(|i| file(&format!("s{i}"), "s_roughness.png"))
            .collect();
        let sets: Vec<_> = (0..n)
            .map(|i| set(&format!("s{i}"), vec![i], vec![]))
            .collect();
        let mut jobs: Vec<_> = files
            .iter()
            .zip(&sets)
            .map(|(f, s)| {
                let mut j = job(
                    f,
                    &s.key,
                    Subtype::GenericData,
                    JobStatus::PackingInput {
                        role: RawMap::Roughness,
                    },
                );
                j.set_key.clone_from(&s.key);
                j.warnings.push(
                    engine::codes::Warning::new(Code::InPackingInput, "waiting")
                        .with_data(serde_json::json!(f.game_path)),
                );
                j
            })
            .collect();
        visits::reset();
        let plan = with_ctx(|ctx| {
            pack(
                &ResolveCtx {
                    target: Target::Vanilla,
                    preset: "vanilla-quality",
                    ..*ctx
                },
                &sets,
                &files,
                &mut jobs,
                &Default::default(),
            )
        });
        assert!(plan.candidates.is_empty());
        assert_eq!(jobs.len(), n);
        for (j, f) in jobs.iter().zip(&files) {
            assert_eq!(j.warnings.len(), 1);
            let w = &j.warnings[0];
            assert_eq!(w.code, Code::PackUnusedInput);
            assert_eq!(w.data, f.game_path);
            assert_eq!(w.message,"s_roughness.png: vanilla packs only an env-mask _m, from a metallic or specular source; not converted");
        }
        counts.push(visits::get(Row::RetagJobs));
    }
    assert_eq!(counts, [5000, 10000]);
}

#[test]
fn a_scoped_plan_reuses_the_project_choices() {
    use engine::api::CancelToken;
    use engine::events::{Reporter, VecSink};
    use engine::session::{Partial, Session};
    use engine::sets::SetEdit;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("in");
    std::fs::create_dir_all(&root).unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(4, 4, image::Rgb([20, 80, 120]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    for i in 0..64 {
        std::fs::write(root.join(format!("s{i}.png")), png.get_ref()).unwrap();
    }
    let mut req = BatchRequest::new(vec![root.clone()], d.path().join("out"), Target::Cs);
    req.set_edits.push(SetEdit::NoSet {
        file: "s1.png".into(),
    });
    req.set_shaders.insert("s0".into(), Shader::Glow.into());
    req.project_config_inline = Some(engine::presets::ConfigFile::parse("", "scoped").unwrap());
    let session = Session::new().unwrap();
    let rep = Reporter::new(std::sync::Arc::new(VecSink::default()), "t");
    let cancel = CancelToken::default();
    let full = session.plan_and_keep(req.clone(), &rep, &cancel).unwrap();
    assert!(full.no_set.contains(&root.join("s1.png")));
    let key = engine::sets::set_key(&req.output_root, "s0");
    assert_eq!(full.shaders[&key].shader, Shader::Glow);
    let edit = [(
        "s0.png".to_string(),
        Some(toml::from_str("alpha.policy = \"cutout\"").unwrap()),
    )];
    let replan = |r: &BatchRequest| session.replan_sets(r, &edit, &rep, &cancel);
    for change in 0..7 {
        let mut r = req.clone();
        match change {
            0 => r.inputs.push(root.join("added.png")),
            1 => r.inputs[0] = d.path().to_owned(),
            2 => r.set_edits.clear(),
            3 => r.set_edits.push(SetEdit::Rename {
                from: "s0".into(),
                to: "other".into(),
            }),
            4 => r.set_shaders.clear(),
            5 => r.output_root = d.path().join("elsewhere"),
            _ => r.overrides.push(parse_set("set:s0.shader=eye").unwrap()),
        }
        assert!(
            matches!(
                replan(&r),
                Err(Partial::NeedsFull(engine::skeleton::GLOBAL_CHANGE))
            ),
            "input {change}"
        );
    }
    visits::reset();
    let partial = replan(&req).unwrap();
    assert_eq!(partial.plan.no_set, full.no_set);
    assert_eq!(partial.plan.shaders[&key].shader, Shader::Glow);
    // The join check still needs the pre-edit sets' shader choices.
    let visits = (visits::get(Row::NoSetFiles), visits::get(Row::ShaderBuilds));
    std::fs::rename(root.join("s1.png"), root.join("other.png")).unwrap();
    let fresh = session.plan_and_keep(req, &rep, &cancel).unwrap();
    assert!(fresh.no_set.is_empty());
    assert_eq!(visits, (0, 1));
}
