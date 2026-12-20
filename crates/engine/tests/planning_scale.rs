//! Batch P1: the planner's per-file lookups must not grow with the batch. Each test counts the visits one lookup makes
//! (`engine::visits`, `test-hooks`) on a synthetic batch of thousands of sets, which no allocation budget sees, and
//! pins the answer the lookup gives (Notes HH1, DY).
use engine::config::*;
use engine::discover::{InputFile, InputKind};
use engine::group::TextureSet;
use engine::helper::plan::FillPlan;
use engine::helper::report::reports;
use engine::helper::{FillJob, HelperRole};
use engine::pack::PackSource;
use engine::policy::*;
use engine::presets::PresetRegistry;
use engine::visits::{self, Row};
use std::collections::BTreeMap;
use std::path::PathBuf;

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
