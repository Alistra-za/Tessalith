//! Allocation budgets (Note LF1): how many allocation calls a warm full plan and a one-edit re-plan of the fast
//! fixture make, and enum ids that do not allocate (Note LH4). The plan counter is process-wide (the engine plans on
//! a rayon pool), so every request runs with `jobs = 1` to keep the count the same from run to run. The tests share
//! the counter, so each measuring test holds one static `Mutex` (`MEASURE`) for its whole body; no two run their setup
//! or measuring at the same time.
//! `enum_ids_do_not_allocate` counts per thread instead (`counted_here`): its work runs on the test's own thread, and
//! the harness's threads must not reach an exact-zero count.
#[path = "common/fast_fixture.rs"]
mod fast_fixture;

use engine::also::Phase;
use engine::api::{BatchRequest, BatchSummary, CancelToken};
use engine::command_wire::*;
use engine::config::{Format, RawMap, Subtype};
use engine::events::{Reporter, VecSink};
use engine::outcome::{FileKind, FileOutcome, FileState};
use engine::publish::{NotWritten, NotWrittenReason};
use engine::session::Session;
use engine::skeleton::Skeleton;
use fast_fixture::{fast_fixture, with_entry};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

static CALLS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);
static MEASURE: Mutex<()> = Mutex::new(());

thread_local! {
    static HERE_CALLS: Cell<u64> = const { Cell::new(0) };
    static HERE_BYTES: Cell<u64> = const { Cell::new(0) };
}

/// Adds one allocation of `n` bytes to both the process-wide and this thread's counters. `try_with`: a thread that is
/// starting or ending has no counter, and the allocator must not panic there.
fn add(n: usize) {
    CALLS.fetch_add(1, Ordering::Relaxed);
    BYTES.fetch_add(n as u64, Ordering::Relaxed);
    let _ = HERE_CALLS.try_with(|c| c.set(c.get() + 1));
    let _ = HERE_BYTES.try_with(|b| b.set(b.get() + n as u64));
}

// The sibling counter in `crates/gui/tests/alloc_frame.rs` is per-thread only; this file counts process-wide for the
// plans (rayon) and per thread for `enum_ids_do_not_allocate`. A fix to one is checked against the other.
struct Counting;
// SAFETY: forwards every call to the system allocator; only adds process-wide and per-thread counters.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        add(l.size());
        // SAFETY: the caller's layout contract passes straight through to `System`.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: `p` and `l` come from this allocator, which only forwards to `System`.
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        add(n);
        // SAFETY: `p`, `l` and `n` come from this allocator's caller and pass straight through to `System`.
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static COUNTING: Counting = Counting;

/// Each test takes this for its whole body (setup included), so no other test's allocations land in its count.
fn exclusive() -> std::sync::MutexGuard<'static, ()> {
    MEASURE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The allocation calls and bytes `f` made (freed bytes still count), and its result.
fn counted<R>(f: impl FnOnce() -> R) -> (R, u64, u64) {
    let (c0, b0) = (CALLS.load(Ordering::Relaxed), BYTES.load(Ordering::Relaxed));
    let r = f();
    let (c1, b1) = (CALLS.load(Ordering::Relaxed), BYTES.load(Ordering::Relaxed));
    (r, c1 - c0, b1 - b0)
}

/// The allocation calls and bytes `f` made on this thread only (freed bytes still count), and its result.
fn counted_here<R>(f: impl FnOnce() -> R) -> (R, u64, u64) {
    let (c0, b0) = (HERE_CALLS.with(Cell::get), HERE_BYTES.with(Cell::get));
    let r = f();
    let (c1, b1) = (HERE_CALLS.with(Cell::get), HERE_BYTES.with(Cell::get));
    (r, c1 - c0, b1 - b0)
}

// A run with captured output reads 2 calls higher; the cause is not traced. The counter is process-wide, so allocations
// by the test harness's own threads can land in the measured window (`MEASURE` keeps out only this file's tests).
// Measured 2026-12-20 with `--exact --nocapture`, 5 runs, jobs = 1: 95976 calls in all five (9823324 bytes, 34 jobs).
// 95976 * 1.10 = 105574, rounded up to two significant figures (Note PN).
const WARM_PLAN_CALLS: u64 = 110_000;
// Measured 2026-12-20 with `--exact --nocapture`, 5 runs, jobs = 1: 21924 calls in four, 21925 in one (about 2.09 MB, 5
// jobs). 21925 * 1.10 = 24118, rounded up to two significant figures (Note PN).
const REPLAN_CALLS: u64 = 25_000;
// Measured 2026-12-20 with `--exact --nocapture`, 5 runs, jobs = 1: 16588 calls in all five (1392184 bytes).
// 16588 * 1.10 = 18247, rounded up to two significant figures (Note PN).
const PATCH_CALLS: u64 = 19_000;
// Measured 2026-12-20 on the full-record fixture of the manifest reader test: 89 calls a record; 89 * 1.10 = 98. Cloning
// each field's value before reading it reads 113.
const MANIFEST_READ_CALLS_PER_RECORD: u64 = 98;
// Measured 2026-12-20 on the helper selector test (8 overrides): 4 calls a file;
// 4 * 1.10 = 5. Ranking the overrides once for each of the four fields reads about 10.
const HELPER_REQUESTED_CALLS_PER_FILE: u64 = 5;
// Measured 2026-12-20 on the config-tables test: 245 calls a file with its large project config (191 without one).
// 245 * 1.10 = 270.
const LAYERED_PROFILE_CALLS_PER_FILE: u64 = 270;
// Measured 2026-12-20 on the same test: the config's two tables add 54 calls to a layering (54 * 1.10 = 59); cloning them
// adds 86.
const CONFIG_LAYER_CALLS: (u64, u64) = (45, 59);
// Measured 2026-12-20 on the glob-rules test: 0 extra calls a file for 20 rules (194 a file with or without them; the
// preset's own glob rules fold the file). Folding the paths once for each rule adds 60 (3 a rule). The ceiling is left
// loose enough for noise.
const GLOB_RULES_EXTRA_CALLS_PER_FILE: u64 = 6;
// Measured 2026-12-22 on the unmatched-globs test: 5 calls a file for 20 globs, the fold of its paths (5 * 1.10 = 6). A
// `String` built for each glob would add 20.
const UNMATCHED_GLOBS_CALLS_PER_FILE: u64 = 6;
/// Extra calls a file for the first set edit: 13 measured, 12 of them in `apply_set_edits`. A look at every set's members
/// for its diffuse makes it 38.
const SET_EDIT_CALLS_PER_FILE: u64 = 15;
/// Extra calls a file for the first `[files]` entry, a recipe: -69 measured, since the names are then worked out once for
/// all lookups. Collecting the keys in the skin question too makes it +26.
const RECIPE_ENTRY_CALLS_PER_FILE: i64 = -62;

#[test]
fn same_id_matches_fold_id_without_ascii_allocations() {
    use engine::sets::{fold_id, same_id};
    let _guard = exclusive();
    let ids = [
        "",
        "/",
        r"\\",
        "a",
        "/A/",
        r"\a\\",
        "A/B",
        r"\a\b/",
        "A//B",
        r"a\\B",
        " a",
        "a ",
        "a/./b",
        "a\0b",
        "Straße",
        "STRASSE",
        "İ",
        "i\u{307}",
        "K",
        "K",
        "ΟΣ",
        "ος",
        "οσ",
        "/É/ß",
        r"é\ß",
        "e\u{301}/ß",
    ];
    for a in ids {
        for b in ids {
            assert_eq!(same_id(a, b), fold_id(a) == fold_id(b), "{a:?} {b:?}");
        }
    }
    let (equal, calls, _) = counted_here(|| same_id(r"\Landscape\Rock01/", "landscape/rock01"));
    assert!(equal);
    assert_eq!(calls, 0);
}

fn reporter() -> Reporter {
    Reporter::new(Arc::new(VecSink::default()), "t")
}

/// A session that planned the fast fixture in full once (not measured), and the one-job-at-a-time request it planned.
fn planned() -> (fast_fixture::FastFixture, Session, BatchRequest) {
    let fx = fast_fixture();
    let session = Session::new().unwrap();
    let mut req = fx.req.clone();
    req.jobs = 1;
    session
        .plan_and_keep(req.clone(), &reporter(), &CancelToken::default())
        .unwrap();
    (fx, session, req)
}

/// A result names every file of the export, so writing one allocates only its line, which doubles as it grows.
#[test]
fn a_result_is_written_without_a_copy_of_its_lists() {
    let _guard = exclusive();
    let path = |i: usize| std::path::PathBuf::from(format!("textures/a/file{i}.dds"));
    let files = (0..1000)
        .map(|i| FileOutcome::new(FileKind::Dds, Some("a/set"), &path(i), FileState::Kept))
        .collect();
    let summary = BatchSummary {
        cancelled: (0..1000).map(path).collect(),
        cancelled_to: (0..1000).map(|i| (path(i), path(i))).collect(),
        not_written: (0..1000)
            .map(|i| NotWritten {
                path: path(i),
                reason: NotWrittenReason::Changed,
                disk_sha256: Some("ab12".into()),
                staged_left: None,
            })
            .collect(),
        ..Default::default()
    };
    let result = ExportResult {
        target: None,
        target_name: None,
        schema: RESULT_SCHEMA,
        command: "export".into(),
        exit_code: 1,
        message: None,
        project: path(0),
        roots: vec![],
        dry_run: false,
        validated: false,
        run: RunTotals::Also(AlsoTotals {
            phases: vec![(Phase::Pbr, summary.into())],
            copied: 0,
            sets: vec![],
            folders: [0, 1, 2].map(path),
            notes: vec![],
            helper_lines: vec![],
            cancelled_after: None,
            error: None,
            unmade: vec![],
            not_run: vec![],
        }),
        blocks: vec![],
        questions: vec![],
        files,
        omissions: vec![],
        record_failures: vec![],
        planned: vec![],
        entries: vec![],
        choices: vec![],
        settings: vec![],
        skipped_settings: vec![],
        notes: vec![],
        recovery: vec![],
        recovery_unread: vec![],
        nif_drafts: vec![],
        scan: ScanState::None,
        changed_on_disk: vec![],
    };
    let message = FromProgram::Result(Box::new(CommandResult::Export(Box::new(result))));
    let (sent, calls, _) = counted_here(|| write_frame(&mut std::io::sink(), &message));
    sent.unwrap();
    assert!(calls < 40, "{calls} allocations for 4000 rows");
}

#[test]
fn the_counter_counts_each_allocation() {
    let _x = exclusive();
    let mut keep: Vec<Box<u64>> = Vec::with_capacity(1000);
    let (_, calls, _) = counted(|| {
        for _ in 0..1000 {
            keep.push(Box::new(0u64));
        }
    });
    assert_eq!(keep.len(), 1000);
    eprintln!("1,000 boxes counted as {calls} allocation calls");
    assert!(
        (1000..=1010).contains(&calls),
        "1,000 boxes counted as {calls} allocation calls"
    );
}

#[test]
fn builtin_shader_ids_read_from_manifest_text_do_not_allocate() {
    use engine::shader::{SetShader, Shader};
    let _x = exclusive();
    for shader in Shader::ALL {
        let text = serde_json::to_string(&shader).unwrap();
        let (choice, calls, _) = counted_here(|| serde_json::from_str::<SetShader>(&text).unwrap());
        assert_eq!(choice, SetShader::Builtin(shader));
        assert_eq!(calls, 0, "{text}");
    }
}

/// Note LH4: an enum id is a name, not a new string. Counted on this thread only: the ids run here, and the
/// harness's own threads must not reach an exact-zero count.
#[test]
fn enum_ids_do_not_allocate() {
    let _x = exclusive();
    let (len, calls, _) = counted_here(|| {
        let mut len = 0;
        for r in RawMap::INPUTS {
            len += std::hint::black_box(r.id()).len();
        }
        for s in Subtype::ALL {
            len += std::hint::black_box(s.id()).len();
        }
        len + std::hint::black_box(Format::Bc6hUf16.id()).len()
    });
    assert!(len > 0);
    assert_eq!(calls, 0, "enum ids made {calls} allocation calls");
}

/// The bulk panel asks per texture and per option: a list is built once, and a later call only copies it.
#[test]
fn an_allowed_encodings_list_is_built_once() {
    use engine::{config::Target, policy::allowed_encodings};
    let _x = exclusive();
    let first = allowed_encodings(Subtype::Diffuse, Target::Cs);
    let (again, calls, _) = counted_here(|| allowed_encodings(Subtype::Diffuse, Target::Cs));
    assert_eq!(again, first);
    assert_eq!(calls, 1, "{calls} allocation calls for a stored list");
}

/// `helper.fills` is read for every file with one, so finding a target builds no id.
#[test]
fn a_fill_target_is_parsed_without_allocating() {
    use engine::helper::FillTarget;
    let _x = exclusive();
    let (found, calls, _) = counted_here(|| {
        ["diffuse.a", "n.ba", "rmaos.r", "p.r", "p.g", "none"]
            .map(|s| FillTarget::parse(std::hint::black_box(s)).is_some())
    });
    assert_eq!(found, [true, true, true, true, false, false]);
    assert_eq!(calls, 0, "parsing made {calls} allocation calls");
}

#[test]
fn a_warm_full_plan_stays_within_its_allocation_budget() {
    let _x = exclusive();
    let (_fx, session, req) = planned();
    let cancel = CancelToken::default();
    let rep = reporter();
    let (plan, calls, bytes) = counted(|| {
        session
            .engine()
            .plan_cached(req, &rep, &cancel, session.cache())
            .unwrap()
    });
    let jobs = plan.jobs.len();
    assert!(
        jobs > 0,
        "the warm plan held no job, so its allocation count would mean nothing"
    );
    eprintln!(
        "warm full plan: {calls} calls, {bytes} bytes, {jobs} jobs, {} calls per job",
        calls / jobs as u64
    );
    assert!(
        calls <= WARM_PLAN_CALLS,
        "a warm full plan made {calls} allocation calls, budget {WARM_PLAN_CALLS}"
    );
}

#[test]
fn a_one_edit_replan_stays_within_its_allocation_budget() {
    let _x = exclusive();
    let (_fx, session, base) = planned();
    let cancel = CancelToken::default();
    let rep = reporter();
    let edit = vec![(
        "dir/a.png".to_string(),
        Some(toml::from_str::<toml::Table>("alpha.policy = \"cutout\"").unwrap()),
    )];
    let req = with_entry(&base, &edit[0].0, edit[0].1.as_ref());
    let (partial, calls, bytes) =
        counted(|| session.replan_sets(&req, &edit, &rep, &cancel).unwrap());
    let jobs = partial.plan.jobs.len();
    assert!(
        jobs > 0,
        "the one-edit re-plan held no job, so its allocation count would mean nothing"
    );
    eprintln!(
        "one-edit re-plan: {calls} calls, {bytes} bytes, {jobs} jobs, {} calls per job",
        calls / jobs as u64
    );
    assert!(
        calls <= REPLAN_CALLS,
        "a one-edit re-plan made {calls} allocation calls, budget {REPLAN_CALLS}"
    );
}

/// Note LH5: one `[files]` edit patched into the kept skeleton, without planning.
#[test]
fn a_skeleton_patch_stays_within_its_allocation_budget() {
    let _x = exclusive();
    let (_fx, session, base) = planned();
    let edit = vec![(
        "dir/a.png".to_string(),
        Some(toml::from_str::<toml::Table>("alpha.policy = \"cutout\"").unwrap()),
    )];
    let req = with_entry(&base, &edit[0].0, edit[0].1.as_ref());
    let sig = req.sig_without_files();
    let skel = session.skeleton().expect("the full plan kept a skeleton");
    let (patched, calls, bytes) = counted(|| Skeleton::patch_sig(Some(&skel), sig, &edit));
    assert!(
        patched.is_ok(),
        "the edit must patch, or the count means nothing: {:?}",
        patched.err()
    );
    eprintln!("skeleton patch: {calls} calls, {bytes} bytes");
    assert!(
        calls <= PATCH_CALLS,
        "a skeleton patch made {calls} allocation calls, budget {PATCH_CALLS}"
    );
}

#[test]
fn an_unrelated_skipped_target_costs_no_helper_lookup_allocations() {
    use engine::helper::{plan::FillPlan, report::reports};
    let _x = exclusive();
    let reg = engine::presets::PresetRegistry::builtin().unwrap();
    let allow = Default::default();
    let ctx = policy_ctx(&reg, &[], None, &allow);
    let (_, _, set) = facts_parts();
    let sets = [set];
    let kinds = [("x".to_string(), engine::pack::RecipeKind::Rfaos)].into();
    let refused = [("y".into(), "x_fuzz.png".into())].into();
    // Hand roles cost different amounts to parse. Read both roles from the file name.
    let count = |name: &str, fills: &FillPlan| {
        let files = [engine::discover::InputFile {
            path: name.into(),
            rel: name.into(),
            game_path: format!("textures/{name}"),
            output: "x.dds".into(),
            kind: engine::discover::InputKind::Image,
            real_rel: None,
        }];
        counted_here(|| reports(&ctx, &sets, &files, &[], fills, &kinds, &refused))
    };
    let mut fills = FillPlan::default();
    count("x_fuzz.png", &fills);
    let (before, bare, _) = count("x_fuzz.png", &fills);
    assert_eq!(before.len(), 1);
    assert_eq!(
        before[0].role,
        engine::helper::HelperRole::Raw(RawMap::Fuzz)
    );
    fills
        .skipped_targets
        .insert(("y".into(), "x_fuzz.png".into()), vec![]);
    let (after, with, _) = count("x_fuzz.png", &fills);
    assert_eq!(before, after);
    // Only fuzz checks refused_green, so two fuzz reports would both pay for a cloned lookup key.
    let (ao, non_fuzz, _) = count("x_ao.png", &fills);
    assert_eq!(ao.len(), 1);
    assert_eq!(ao[0].role, engine::helper::HelperRole::Raw(RawMap::Ao));
    assert_eq!(ao[0].options, before[0].options);
    eprintln!(
        "helper report allocations: {bare} bare, {with} with unrelated target, {non_fuzz} AO"
    );
    assert_eq!(with, bare);
    assert_eq!(with, non_fuzz);
}

/// Bytes a warm `cs-compact` plan allocates for a 512 px `foo_n.png` beside a kept BC1 `foo.dds` of `side` px.
fn warm_compact_plan_bytes(side: u32) -> u64 {
    use engine::dds::{dds_bytes, DdsDesc, ResolvedHeader};
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("textures/a");
    std::fs::create_dir_all(&t).unwrap();
    let desc = DdsDesc {
        width: side,
        height: side,
        format: Format::Bc1,
        srgb: false,
        header: ResolvedHeader::Legacy,
    };
    let data = vec![[0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0].repeat((side as usize / 4).pow(2))];
    std::fs::write(t.join("foo.dds"), dds_bytes(&desc, &data).unwrap()).unwrap();
    drop(data);
    image::ImageBuffer::from_fn(512, 512, |x, _| image::Rgb([128 + (x % 8) as u8, 128, 250]))
        .save(t.join("foo_n.png"))
        .unwrap();
    let mut req = BatchRequest::new(
        vec![d.path().join("textures")],
        d.path().join("out"),
        engine::config::Target::Cs,
    );
    req.recursive = true;
    req.accept = engine::policy::AcceptSuggestions::High;
    req.preset = Some("cs-compact".into());
    req.jobs = 1;
    let session = Session::new().unwrap();
    let (cancel, rep) = (CancelToken::default(), reporter());
    session.plan_and_keep(req.clone(), &rep, &cancel).unwrap();
    let (plan, _, bytes) = counted(|| {
        session
            .engine()
            .plan_cached(req, &rep, &cancel, session.cache())
            .unwrap()
    });
    let n = plan
        .jobs
        .iter()
        .find(|j| j.input.ends_with("foo_n.png"))
        .unwrap();
    assert_eq!(n.profile.resize_reference, Some((side, side)));
    bytes
}

/// Branch review I1: the planner reads a kept `.dds` reference's header, not its payload, so a 4096 px reference
/// (8 MiB of BC1) costs a warm plan no more than a 2048 px one (2 MiB).
#[test]
fn a_kept_dds_reference_is_read_by_its_header() {
    let _x = exclusive();
    let (small, big) = (warm_compact_plan_bytes(2048), warm_compact_plan_bytes(4096));
    eprintln!("warm compact plan: {small} bytes with a 2048 px reference, {big} with 4096 px");
    assert!(
        big.saturating_sub(small) < 1 << 20,
        "a 4096 px reference made {big} bytes against {small} for 2048 px"
    );
}

/// A texture that grows on one axis only is not copied for the axis that keeps its size: 255 x 512 becomes 256 x 512
/// (diffuse, alpha-weighted), and 512 x 255 likewise: the unchanged axis costs no copy of the image.
#[test]
fn growing_one_axis_does_not_copy_the_other() {
    use engine::config::{AlphaPolicy, Subtype, Target};
    use engine::image::Rgba32F;
    use engine::ops::{Domain, Work};
    use engine::presets::PresetRegistry;
    let _x = exclusive();
    let mut p = PresetRegistry::builtin()
        .unwrap()
        .profile("cs-quality", Target::Cs, Subtype::Diffuse)
        .unwrap();
    p.alpha.policy = AlphaPolicy::Blend;
    // Width-only growth, then height-only growth.
    for ((w, h), to) in [((255, 512), (256, 512)), ((512, 255), (512, 256))] {
        let img = Rgba32F::new(w, h, [0.25, 0.5, 0.75, 0.5]);
        let image_bytes = u64::from(w) * u64::from(h) * 16;
        let mut work = Work {
            img,
            alpha_present: true,
            domain: Domain::LinearLight,
            squared_roughness: None,
            nonfinite_samples: 0,
            source_coverage: None,
        };
        let ((), _, bytes) = counted_here(|| engine::resize::resize_work(&mut work, &p));
        assert_eq!((work.img.width, work.img.height), to);
        eprintln!("resize {w}x{h} to {to:?}: {bytes} bytes, image {image_bytes}");
        // The premultiplied copy, its pass and the plain pass are 3 images; a clone for the unchanged axis adds 2.
        assert!(
            bytes <= image_bytes * 7 / 2,
            "{w}x{h}: resize made {bytes} bytes for a {image_bytes}-byte image"
        );
    }
}

/// The curl check of a normal map allocates its three slope rows once, not one vector per row.
#[test]
fn the_curl_check_reuses_three_slope_rows() {
    use engine::image::Rgba32F;
    let _x = exclusive();
    let mut img = Rgba32F::new(256, 256, [0.5, 0.5, 1.0, 1.0]);
    for (i, p) in img.px.iter_mut().enumerate() {
        p[0] = 0.5 + ((i * 7) % 11) as f32 / 100.0;
    }
    let (c, calls, _) = counted_here(|| engine::checks::curl(&img));
    assert!(c.as_stored > 0.0, "the fixture must have curl: {c:?}");
    eprintln!("curl of 256 x 256: {calls} allocation calls");
    assert!(calls <= 4, "curl made {calls} allocation calls");
}

/// A plan groups the inputs by their output paths once (after the output paths are final), not a second time while it
/// builds the automatic sets.
#[test]
fn a_plan_checks_duplicate_outputs_once() {
    let _x = exclusive();
    let (_fx, session, req) = planned();
    let before = engine::group::duplicate_output_passes();
    session
        .engine()
        .plan_cached(req, &reporter(), &CancelToken::default(), session.cache())
        .unwrap();
    let passes = engine::group::duplicate_output_passes() - before;
    eprintln!("duplicate-output passes in one plan: {passes}");
    assert_eq!(passes, 1);
}

/// Both bake passes of a plan read one job-by-set index, built once.
#[test]
fn a_plan_builds_the_bake_job_index_once() {
    let _x = exclusive();
    let (_fx, session, req) = planned();
    let before = engine::bake::plan::job_index_builds();
    session
        .engine()
        .plan_cached(req, &reporter(), &CancelToken::default(), session.cache())
        .unwrap();
    let builds = engine::bake::plan::job_index_builds() - before;
    eprintln!("bake job indexes built in one plan: {builds}");
    assert_eq!(builds, 1);
}

/// Note PU: planning opens no image header for the bake of a texture whose switch is off, its `_n`'s included; a complex
/// `_m` is off by default. Catches a switch tested after the sizes are read.
#[test]
fn an_off_receiver_reads_no_header_for_the_bake() {
    let _x = exclusive();
    let d = tempfile::tempdir().unwrap();
    let put = |rel: &str, px: [u8; 3]| {
        let p = d.path().join("in/textures").join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        image::ImageBuffer::from_pixel(16, 16, image::Rgb(px))
            .save(p)
            .unwrap();
    };
    for rel in ["pbr/iron_n.png", "a/wall_n.png"] {
        put(rel, [128, 128, 255]);
    }
    for rel in ["pbr/iron_rmaos.png", "pbr/steel_rmaos.png", "a/wall_m.png"] {
        put(rel, [100, 40, 200]);
    }
    let reads = |sets: &[&str]| {
        let mut req = BatchRequest::new(
            vec![d.path().join("in")],
            d.path().join("out"),
            engine::config::Target::Cs,
        );
        req.recursive = true;
        req.accept = engine::policy::AcceptSuggestions::High;
        // `steel` borrows `iron`'s `_n`.
        req.borrowed_normal
            .insert("textures/pbr/steel".into(), "textures/pbr/iron".into());
        req.overrides = ["file:**/wall_m.png.subtype=complex_material"]
            .iter()
            .chain(sets)
            .map(|s| engine::overrides::parse_set(s).unwrap())
            .collect();
        let before = engine::bake::plan::bake_header_reads();
        let engine = engine::api::Engine::new().unwrap();
        let plan = engine
            .plan(req, &reporter(), &CancelToken::default())
            .unwrap();
        let baking = plan.jobs.iter().filter(|j| j.bake.is_some()).count();
        (baking, engine::bake::plan::bake_header_reads() - before)
    };
    assert_eq!(reads(&["mips.variance_bake=false"]), (0, 0));
    assert_eq!(reads(&["subtype:rmaos.mips.variance_bake=false"]), (0, 0));
    // Two sets of a `_n` and an `_rmaos`; then the complex set too.
    assert_eq!(reads(&[]), (2, 4));
    assert_eq!(reads(&["mips.variance_bake=true"]), (3, 6));
}

/// The unmatched `[files]` key check turns no path into match forms when the project has no key to check, and still
/// does when it has (the fast fixture's keys).
#[test]
fn the_unmatched_key_check_builds_nothing_without_keys() {
    let _x = exclusive();
    let (_fx, session, req) = planned();
    let plan = |req: BatchRequest| {
        let before = engine::api::key_path_forms();
        session
            .engine()
            .plan_cached(req, &reporter(), &CancelToken::default(), session.cache())
            .unwrap();
        engine::api::key_path_forms() - before
    };
    let with_keys = plan(req.clone());
    let mut bare = req;
    bare.project_config_inline = Some(engine::presets::ConfigFile::parse("", "no keys").unwrap());
    let without = plan(bare);
    eprintln!("match forms built: {with_keys} with keys, {without} without");
    assert!(with_keys > 0, "the fixture's keys must reach the check");
    assert_eq!(without, 0);
}

/// Packing's size checks read each source's header once while planning a recipe with no pre-packed file, also when an explicit packed path has every recipe checked before
/// any is planned (DECISIONS AF7).
#[test]
fn a_plan_reads_each_recipe_source_header_once() {
    use engine::sets::OutputKey;
    let _x = exclusive();
    let (_fx, session, req) = planned();
    let plan = |req: BatchRequest| {
        let before = engine::pack::assemble::size_checks();
        let plan = session
            .engine()
            .plan_cached(req, &reporter(), &CancelToken::default(), session.cache())
            .unwrap();
        (plan, engine::pack::assemble::size_checks() - before)
    };
    let (base, none) = plan(req.clone());
    let packed = base
        .jobs
        .iter()
        .find(|j| j.pack.is_some())
        .expect("a packed job");
    let key = OutputKey::Packed {
        set: engine::sets::set_id(&req.output_root, &packed.set_key),
        suffix: packed.pack.as_ref().unwrap().kind.suffix().to_string(),
    };
    let rel = std::path::PathBuf::from("moved/packed.dds");
    let mut explicit = req;
    explicit.output_paths.insert(key, rel.clone());
    let (moved, some) = plan(explicit);
    // The key matched: a job writes the explicit path.
    assert!(moved.jobs.iter().any(|j| j.output.ends_with(&rel)));
    eprintln!("recipe header reads: {none} with no explicit path, {some} with one");
    assert_eq!(none, 8);
    // The fixture plans 5 recipes over 8 sources (one recipe writes no job; the jobs hold the other 4 and 7).
    assert_eq!(some, 8, "each header is read once");
}

/// Reading a manifest takes each optional field of a record from the parsed line without cloning it first (hot-path
/// sweep E-H20). The fixture's records carry every optional field, so a clone of each one shows in the count.
#[test]
fn the_manifest_reader_does_not_clone_fields_it_deserializes() {
    let _x = exclusive();
    const N: usize = 1000;
    let dir = tempfile::tempdir().unwrap();
    let m = engine::manifest::Manifest::at(dir.path());
    let enc = serde_json::to_value(engine::manifest::EncoderVersions::current(
        engine::encode::Bc7Route::Std,
    ))
    .unwrap();
    use std::fmt::Write as _;
    let mut text = String::new();
    for i in 0..N {
        let line = serde_json::json!({
            "schema": 2, "output": format!("tex/{i}.dds"), "spelling": "exact",
            "source_sha256": "s", "profile_sha256": "p", "engine_version": "3.6.0",
            "encode_version": "3.5.0",
            "sources": [{"path": "a.png", "sha256": "x"}, {"path": "b.png", "sha256": "y"}],
            "encoders": enc, "preset": {"id": "p", "version": "1", "sha256": "h"},
            "bc1_model": "dual", "rdo": "r1",
            "output_stamp": {"size": i, "mtime_ns": 5}, "output_sha256": "abc",
            "copied_from": {"size": 1, "mtime_ns": 2},
        });
        writeln!(text, "{line}").unwrap();
    }
    std::fs::create_dir_all(m.path().parent().unwrap()).unwrap();
    std::fs::write(m.path(), text).unwrap();
    let (entries, calls, _) = counted_here(|| m.read().unwrap());
    assert_eq!(entries.len(), N);
    let per = calls / N as u64;
    eprintln!("reading {N} full records: {calls} allocation calls, {per} a record");
    assert!(
        (60..=MANIFEST_READ_CALLS_PER_RECORD).contains(&per),
        "{per} allocation calls a record"
    );
}

/// A fixture of the per-file policy calls: a context with `n` `--set file:` overrides of `field`, the last of which
/// reaches the file `textures/a/x.png`.
fn policy_ctx_fixture(
    field: &str,
    value: &str,
    n: usize,
) -> (
    engine::presets::PresetRegistry,
    Vec<engine::overrides::SetOverride>,
    engine::discover::InputFile,
) {
    use engine::overrides::parse_set;
    let mut overrides: Vec<_> = (0..n - 1)
        .map(|i| parse_set(&format!("file:**/other{i}.png.{field}={value}")).unwrap())
        .collect();
    overrides.push(parse_set(&format!("file:**/x.png.{field}={value}")).unwrap());
    let input = engine::discover::InputFile {
        path: "x.png".into(),
        rel: "x.png".into(),
        game_path: "textures/a/x.png".into(),
        output: "x.dds".into(),
        kind: engine::discover::InputKind::Image,
        real_rel: None,
    };
    (
        engine::presets::PresetRegistry::builtin().unwrap(),
        overrides,
        input,
    )
}

fn policy_ctx<'a>(
    registry: &'a engine::presets::PresetRegistry,
    overrides: &'a [engine::overrides::SetOverride],
    project_config: Option<&'a engine::presets::ConfigFile>,
    allow: &'a std::collections::BTreeSet<engine::codes::Code>,
) -> engine::policy::ResolveCtx<'a> {
    engine::policy::ResolveCtx {
        rules: None,
        target: engine::config::Target::Cs,
        registry,
        preset: "cs-quality",
        user_config: None,
        project_config,
        overrides,
        accept: engine::policy::AcceptSuggestions::None,
        allow,
        files: &engine::overrides::NO_FILE_SCOPES,
        shaders: &engine::policy::NO_SHADERS,
        mesh_alpha: &engine::policy::NO_MESH_ALPHA,
        edge_evidence: &engine::policy::NO_EDGE_EVIDENCE,
        export: std::path::Path::new(""),
    }
}

/// The source info, analysis and set of an opaque 8-bit RGB file, for a `FileFacts`.
fn facts_parts() -> (
    engine::image::SourceInfo,
    engine::analyse::Analysis,
    engine::group::TextureSet,
) {
    let img = engine::image::Rgba32F::new(4, 4, [0.5, 0.5, 0.5, 1.0]);
    let info = engine::image::SourceInfo {
        bit_depth: 8,
        channels: 3,
        has_alpha: false,
        is_float: false,
        stored_half: false,
        reread: false,
    };
    let set = engine::group::TextureSet {
        key: "x".into(),
        members: vec![0],
        suffixes: Default::default(),
        shared_skin: false,
        shares: vec![],
    };
    (info, engine::analyse::analyse(&img, &info), set)
}

/// The four `helper.*` selectors of a file are read from one ranked list of the overrides, not one list each (hot-path
/// sweep E-H18). Eight overrides of one field, so the other three fields' reads cost only the ranking.
#[test]
fn the_helper_selectors_rank_the_overrides_once() {
    use engine::policy::helper_requested;
    let _x = exclusive();
    let (reg, overrides, input) = policy_ctx_fixture("helper.invert", "true", 8);
    let allow = std::collections::BTreeSet::new();
    let ctx = policy_ctx(&reg, &overrides, None, &allow);
    const FILES: u64 = 100;
    let lists = engine::visits::get(engine::visits::Row::RankedLists);
    let (invert, calls, _) = counted_here(|| {
        let mut invert = 0;
        for _ in 0..FILES {
            invert += u64::from(helper_requested(&ctx, &input).invert);
        }
        invert
    });
    assert_eq!(invert, FILES);
    let lists = engine::visits::get(engine::visits::Row::RankedLists) - lists;
    assert_eq!(
        lists, FILES,
        "one ranked list for the four selectors of a file"
    );
    let per = calls / FILES;
    eprintln!("helper_requested with 8 overrides: {per} allocation calls a file");
    assert!(
        (3..=HELPER_REQUESTED_CALLS_PER_FILE).contains(&per),
        "{per} allocation calls a file"
    );
}

/// A profile layering of one file ranks the `--set` overrides once, not once for the alpha rules and again for the
/// per-file entries (hot-path sweep E-H18).
#[test]
fn a_profile_layering_ranks_the_overrides_once() {
    use engine::policy::{layered_profile, FileFacts};
    let _x = exclusive();
    let (reg, overrides, input) = policy_ctx_fixture("format", "bc7", 8);
    let allow = std::collections::BTreeSet::new();
    let ctx = policy_ctx(&reg, &overrides, None, &allow);
    let (info, analysis, set) = facts_parts();
    let facts = FileFacts {
        input: &input,
        suffix: None,
        alias: None,
        set: &set,
        analysis: &analysis,
        info: &info,
    };
    let lists = engine::visits::get(engine::visits::Row::RankedLists);
    let (p, _) = layered_profile(&ctx, &facts, engine::config::Subtype::Diffuse).unwrap();
    assert_eq!(p.format, engine::config::Format::Bc7);
    let lists = engine::visits::get(engine::visits::Row::RankedLists) - lists;
    assert_eq!(lists, 1);
}

/// A profile layering reads the preset chain's tables and the config's tables by reference (hot-path sweep E-H19). The
/// project config is large enough that cloning its two tables alone shows: its layering costs a bounded number of calls
/// more than the same file without a config.
#[test]
fn a_profile_layering_does_not_clone_the_config_tables() {
    use engine::policy::{layered_profile, FileFacts};
    let _x = exclusive();
    let (reg, _, input) = policy_ctx_fixture("format", "bc1", 1);
    let project: engine::presets::ConfigFile = toml::from_str(
        "[defaults]\nformat = \"bc1\"\nresize_floor = 256\n[defaults.mips]\nlevels = 3\nfilter = \"tent\"\nanti_ringing = true\nkaiser_width = 3\nbake_clamp = 0.25\n[defaults.alpha]\nthreshold = 100\nexact_opaque = true\n[defaults.encoder]\neffort = \"default\"\n[subtypes.diffuse]\nresize_floor = 128\n[subtypes.diffuse.mips]\nlevels = 2\nanti_ringing = false\nkaiser_width = 4\n[subtypes.diffuse.alpha]\npolicy = \"remove\"\nthreshold = 90\n",
    )
    .unwrap();
    let allow = std::collections::BTreeSet::new();
    let (info, analysis, set) = facts_parts();
    let facts = FileFacts {
        input: &input,
        suffix: None,
        alias: None,
        set: &set,
        analysis: &analysis,
        info: &info,
    };
    const FILES: u64 = 100;
    let per_file = |config: Option<&engine::presets::ConfigFile>| {
        let ctx = policy_ctx(&reg, &[], config, &allow);
        let (levels, calls, _) = counted_here(|| {
            let mut levels = None;
            for _ in 0..FILES {
                let (p, _) =
                    layered_profile(&ctx, &facts, engine::config::Subtype::Diffuse).unwrap();
                levels = Some(p.mips.levels);
            }
            levels
        });
        (levels, calls / FILES)
    };
    let (_, bare) = per_file(None);
    let (levels, with) = per_file(Some(&project));
    assert_eq!(levels, Some(engine::config::MipLevels::Count(2)));
    eprintln!("layered_profile of one diffuse file: {bare} allocation calls without a config, {with} with");
    assert!(
        (230..=LAYERED_PROFILE_CALLS_PER_FILE).contains(&with),
        "{with} allocation calls a file"
    );
    assert!(
        (CONFIG_LAYER_CALLS.0..=CONFIG_LAYER_CALLS.1).contains(&(with - bare)),
        "{} allocation calls for the config's layers",
        with - bare
    );
}

/// Note RC: a preset without a base gets the built-in mipmaps where it has none. One whose own tables have them all pays
/// nothing for that: the same preset without one of them costs a table more.
#[test]
fn a_complete_standalone_preset_layers_no_spare_mipmaps() {
    use engine::policy::{layered_profile, FileFacts};
    let _x = exclusive();
    let (mut reg, _, input) = policy_ctx_fixture("format", "bc1", 1);
    let whole = "color = { content = \"srgb\", tag = \"srgb\" }\nalpha = { policy = \"remove\", threshold = 127, compare = \"gt\", exact_opaque = false }\nchannels = { flip_green = false, reconstruct_z = false, grayscale_source = \"r\" }\nformat = \"bc7\"\nheader = \"auto\"\nencoder = { effort = \"default\", perceptual = false, bc45_search_radius = \"default\" }\npacking = { enabled = true, roughness_default = 0.5, prefer = \"prepacked\" }\n";
    let mips = "levels = \"full\"\nfilter = \"box\"\nnormal = \"renormalize\"\nnormal_base = \"renormalize\"\nbake_clamp = 0.25\n";
    // Each one that a profile can't be read without.
    let needed =
        "levels = \"full\"\nfilter = \"box\"\nnormal = \"renormalize\"\ncoverage = \"auto\"\n";
    let all = format!("{mips}coverage = \"auto\"\n");
    for (id, mips) in [("all", all.as_str()), ("needed", needed), ("most", mips)] {
        reg.add_toml(&format!("schema_version = 1\nid = \"{id}\"\nversion = \"1\"\n[defaults]\n{whole}[subtypes.diffuse.mips]\n{mips}")).unwrap();
    }
    let allow = std::collections::BTreeSet::new();
    let (info, analysis, set) = facts_parts();
    let facts = FileFacts {
        input: &input,
        suffix: None,
        alias: None,
        set: &set,
        analysis: &analysis,
        info: &info,
    };
    let per_file = |preset: &'static str| {
        let mut ctx = policy_ctx(&reg, &[], None, &allow);
        ctx.preset = preset;
        let layer = || layered_profile(&ctx, &facts, engine::config::Subtype::Diffuse).unwrap();
        let first = layer().0;
        (
            first,
            counted_here(|| (0..100).for_each(|_| drop(layer()))).1 / 100,
        )
    };
    let ((of_all, all), (of_most, most)) = (per_file("all"), per_file("most"));
    let (of_needed, needed) = per_file("needed");
    eprintln!("layered_profile of a standalone preset: {all} allocation calls a file with all its mipmaps, {most} without one");
    assert_eq!(
        (&of_all.mips, &of_all.mips),
        (&of_most.mips, &of_needed.mips)
    );
    assert!(needed <= all, "{all} and {needed} allocation calls a file");
    assert!(all > 50, "the counter must see the layering: {all}");
    assert!(most >= all + 10, "{all} and {most} allocation calls a file");
}

/// A file's glob rules share one fold of its paths, not one each (hot-path sweep E-H21). Over 100 distinct files, twenty
/// rules whose globs miss cost each file the fold (a few calls), not three calls a rule; the same file again costs
/// nothing.
#[test]
fn glob_rules_fold_a_files_paths_once() {
    use engine::discover::{InputFile, InputKind};
    use engine::policy::{layered_profile, FileFacts};
    let _x = exclusive();
    let (reg, _, _) = policy_ctx_fixture("format", "bc1", 1);
    let allow = std::collections::BTreeSet::new();
    let (info, analysis, set) = facts_parts();
    let inputs: Vec<InputFile> = (0..100)
        .map(|i| InputFile {
            path: format!("f{i}.png").into(),
            rel: format!("dir\\f{i}.png").into(),
            game_path: format!("textures/dir/f{i}.png"),
            output: format!("f{i}.dds").into(),
            kind: InputKind::Image,
            real_rel: None,
        })
        .collect();
    let per_file = |rules: usize| {
        let toml: String = (0..rules)
            .map(|i| format!("[[rules]]\nmatch = {{ glob = \"**/miss{i}.png\" }}\noverrides = {{ mips = {{ levels = 1 }} }}\n"))
            .collect();
        let project: engine::presets::ConfigFile = toml::from_str(&toml).unwrap();
        let ctx = policy_ctx(&reg, &[], Some(&project), &allow);
        let layer_all = || {
            for input in &inputs {
                let facts = FileFacts {
                    input,
                    suffix: None,
                    alias: None,
                    set: &set,
                    analysis: &analysis,
                    info: &info,
                };
                layered_profile(&ctx, &facts, engine::config::Subtype::Diffuse).unwrap();
            }
        };
        layer_all(); // compiles the globs
        counted_here(layer_all).1 / 100
    };
    let (none, twenty) = (per_file(0), per_file(20));
    eprintln!(
        "layered_profile: {none} allocation calls a file with no rule, {twenty} with 20 glob rules"
    );
    assert!(none > 100, "the counter must see the layering: {none}");
    assert!(
        (175..=215).contains(&twenty),
        "{twenty} allocation calls a file"
    );
    let extra = twenty - none;
    assert!(
        extra <= GLOB_RULES_EXTRA_CALLS_PER_FILE,
        "{extra} extra allocation calls a file for 20 glob rules"
    );
}

/// Note PT: every file and every settings resolution looks for `--set file:` globs that match it. Without one that costs
/// no allocation; globs that never match cost a file the fold of its paths, not calls a glob.
#[test]
fn globs_that_never_match_stay_cheap() {
    use engine::discover::{InputFile, InputKind};
    use engine::overrides::{glob_noter, parse_set};
    let _x = exclusive();
    let inputs: Vec<InputFile> = (0..100)
        .map(|i| InputFile {
            path: format!("f{i}.png").into(),
            rel: format!("dir\\f{i}.png").into(),
            game_path: format!("textures/dir/f{i}.png"),
            output: format!("f{i}.dds").into(),
            kind: InputKind::Image,
            real_rel: None,
        })
        .collect();
    let calls = |sets: &[String]| {
        let overrides: Vec<_> = sets.iter().map(|s| parse_set(s).unwrap()).collect();
        let note = glob_noter(&overrides);
        let all = || inputs.iter().for_each(&note);
        all(); // compiles the globs
        counted_here(all).1
    };
    let none = calls(&["format=bc7".to_string()]);
    let misses: Vec<String> = (0..20)
        .map(|i| format!("file:**/miss{i}.png.format=bc7"))
        .collect();
    let twenty = calls(&misses);
    eprintln!(
        "note_globs over 100 files: {none} allocation calls without a glob, {twenty} with 20"
    );
    assert_eq!(none, 0);
    let per = twenty / 100;
    assert!(
        (1..=UNMATCHED_GLOBS_CALLS_PER_FILE).contains(&per),
        "{per} allocation calls a file"
    );
}

/// Two inputs matched against one override in turn (a derived job and its source) each keep their fold.
#[test]
fn two_interleaved_files_keep_their_glob_folds() {
    use engine::discover::{InputFile, InputKind};
    use engine::policy::subtype_override;
    let _x = exclusive();
    let (reg, _, _) = policy_ctx_fixture("format", "bc1", 1);
    let allow = std::collections::BTreeSet::new();
    let file = |name: &str| InputFile {
        path: name.into(),
        rel: format!("dir\\{name}").into(),
        game_path: format!("textures/dir/{name}"),
        output: "o.dds".into(),
        kind: InputKind::Image,
        real_rel: None,
    };
    let (a, b) = (file("a.png"), file("b.png"));
    let per_pair = |n: usize| {
        let overrides: Vec<_> = (0..n)
            .map(|i| {
                engine::overrides::parse_set(&format!("file:**/miss{i}.png.subtype=diffuse"))
                    .unwrap()
            })
            .collect();
        let ctx = policy_ctx(&reg, &overrides, None, &allow);
        let pair = || {
            assert!(subtype_override(&ctx, &a).is_none() && subtype_override(&ctx, &b).is_none());
        };
        pair();
        let probes = engine::visits::get(engine::visits::Row::GlobProbes);
        let calls = counted_here(|| (0..100).for_each(|_| pair())).1 / 100;
        // Warm, each of the two inputs' match attempts probes the compiled-glob cache once per glob.
        let probes = engine::visits::get(engine::visits::Row::GlobProbes) - probes;
        assert_eq!(probes, 100 * 2 * n as u64, "glob cache probes");
        calls
    };
    let (one, twenty) = (per_pair(1), per_pair(20));
    eprintln!(
        "a pair of subtype_override calls: {one} allocation calls with 1 glob, {twenty} with 20"
    );
    assert!((2..=8).contains(&one), "{one} allocation calls for a pair");
    let extra = twenty - one;
    assert!(
        extra <= 6,
        "{extra} extra allocation calls for 19 more globs"
    );
}

/// A BC7 band's 64-block kernel calls stage their texels and blocks in fixed scratch, not in two heap buffers each
/// (hot-path sweep E-H23): 16384 calls and 32768 allocations for one 4096 x 4096 mip. Calls of 1, 37 and 64 blocks
/// cover a tiny mip, a partial band and a full call. The first call of each size is the warm-up (kernel table init).
#[test]
fn a_bc7_call_of_up_to_64_blocks_allocates_nothing() {
    use encoders_sys::{
        bc7e_compress_blocks, bc7e_compress_blocks_tuned, bc7e_compress_blocks_weighted, Bc7Level,
        Bc7Params, Bc7Tune,
    };
    let _x = exclusive();
    for blocks in [1usize, 37, 64] {
        let px: Vec<[u8; 4]> = (0..blocks * 16)
            .map(|i| {
                [
                    (i * 7) as u8,
                    ((i * 13) >> 1) as u8,
                    (i * 29) as u8,
                    255 - (i % 9) as u8,
                ]
            })
            .collect();
        let p = Bc7Params {
            level: Bc7Level::Basic,
            perceptual: false,
            exact_opaque: false,
        };
        let weights = vec![[1u32, 1, 1, 2]; blocks];
        let mut out = vec![0u8; blocks * 16];
        let run = |out: &mut [u8]| {
            bc7e_compress_blocks(&px, out, p);
            bc7e_compress_blocks_tuned(&px, out, p, Bc7Tune::default());
            bc7e_compress_blocks_weighted(&px, out, p, Bc7Tune::default(), &weights);
        };
        run(&mut out);
        let (_, calls, bytes) = counted_here(|| {
            for _ in 0..16 {
                run(&mut out);
            }
        });
        eprintln!("48 calls of {blocks} blocks: {calls} allocation calls, {bytes} bytes");
        assert_eq!(
            calls, 0,
            "{blocks} blocks: {calls} allocation calls, {bytes} bytes"
        );
        assert!(out.iter().any(|&b| b != 0));
    }
}

/// One moved map costs its own sets and the index that finds it, not a second look at every file, and nor does one recipe
/// entry: only the packing collects the keys it reads, not the skin question asked for each file (Note PY7).
#[test]
fn one_set_edit_in_a_large_project_costs_its_set_alone() {
    let _x = exclusive();
    let d = tempfile::tempdir().unwrap();
    let t = d.path().join("in/a");
    std::fs::create_dir_all(&t).unwrap();
    const SETS: usize = 400;
    for n in 0..SETS {
        for end in ["", "_roughness"] {
            image::GrayImage::from_pixel(4, 4, image::Luma([90]))
                .save(t.join(format!("s{n:03}{end}.png")))
                .unwrap();
        }
    }
    let mut req = BatchRequest::new(
        vec![d.path().join("in")],
        d.path().join("out"),
        engine::config::Target::Cs,
    );
    req.recursive = true;
    req.jobs = 1;
    let session = Session::new().unwrap();
    let calls = |edits: Vec<engine::sets::SetEdit>, toml: &str| {
        let mut r = req.clone();
        r.set_edits = edits;
        r.project_config_inline = Some(engine::presets::ConfigFile::parse(toml, "budget").unwrap());
        let cancel = CancelToken::default();
        session.plan(r.clone(), &reporter(), &cancel).unwrap();
        let (plan, calls, _) = counted(|| session.plan(r, &reporter(), &cancel).unwrap());
        assert!(plan.jobs.len() >= 2 * SETS - 2, "{}", plan.jobs.len());
        calls
    };
    let one = engine::sets::SetEdit::Move {
        file: "a/s000_roughness.png".into(),
        to: "a/s001".into(),
    };
    let none = calls(vec![], "");
    let edit = calls(vec![one], "");
    let renames = |n| {
        (0..n)
            .map(|i| engine::sets::SetEdit::Rename {
                from: format!("a/s{i:03}"),
                to: format!("a/r{i:03}"),
            })
            .collect()
    };
    let first = calls(renames(1), "");
    let rename = calls(renames(10), "");
    let extra = rename.saturating_sub(first);
    eprintln!("ten renames vs one: {rename} - {first}, {extra} extra calls");
    // 1649 extra calls for nine more renames, plus the usual 10% margin rounded up.
    assert!(extra <= 1900, "{extra} extra calls for ten renames");
    let per_file = edit.saturating_sub(none) / (2 * SETS as u64);
    eprintln!("one set edit: {none} -> {edit}, {per_file} calls a file");
    assert!(
        per_file <= SET_EDIT_CALLS_PER_FILE,
        "{per_file} calls a file, budget {SET_EDIT_CALLS_PER_FILE}"
    );
    let recipe = "[files.\"a/s000_rmaos\"]\npacking.recipe = \"rmaos\"\n";
    let entry = calls(vec![], recipe);
    let per_file = (entry as i64 - none as i64) / (2 * SETS as i64);
    eprintln!("one recipe entry: {none} -> {entry}, {per_file} calls a file");
    assert!(
        per_file <= RECIPE_ENTRY_CALLS_PER_FILE,
        "{per_file} calls a file, budget {RECIPE_ENTRY_CALLS_PER_FILE}"
    );
}

#[test]
fn merging_one_cube_only_folds_unrelated_outputs_once() {
    let _x = exclusive();
    let (_fx, session, req) = planned();
    let plan = session
        .plan(req, &reporter(), &CancelToken::default())
        .unwrap();
    let plain = plan
        .jobs
        .iter()
        .find(|j| j.profile.subtype == Subtype::Diffuse)
        .unwrap();
    let face = plan
        .jobs
        .iter()
        .find(|j| j.profile.subtype == Subtype::Cubemap)
        .unwrap();
    let measure = |n: usize| {
        let mut jobs = vec![];
        for tag in ["nx", "px", "py", "ny", "pz", "nz"] {
            let mut j = face.clone();
            j.input = format!("env_{tag}.png").into();
            j.output = format!("env_{tag}.dds").into();
            j.cube = None;
            jobs.push(j);
        }
        for i in 0..n {
            let mut j = plain.clone();
            j.input = format!("i{i:05}.png").into();
            j.output = format!("i{i:05}.dds").into();
            jobs.push(j);
        }
        let mut skipped = vec![];
        let (_, calls, _) = counted_here(|| {
            engine::cube::plan::plan_cubes(&Default::default(), &mut jobs, &mut skipped, None)
        });
        assert!(skipped.is_empty());
        assert_eq!(jobs.len(), n + 1);
        assert_eq!(jobs[0].cube.as_ref().unwrap().sources.len(), 6);
        calls
    };
    let base = measure(0);
    let small = measure(4997) - base;
    let large = measure(9994) - base;
    eprintln!("extra allocations with 4997 and 9994 unrelated jobs: {small}, {large}");
    // Two allocations per fold, plus the usual 10% margin.
    assert!(small <= 11_000 && large <= 22_000);
}

#[test]
fn checking_face_tags_does_not_copy_stems() {
    let _x = exclusive();
    let mut counts = vec![];
    for n in [5000, 10000] {
        let stems: Vec<_> = (0..n)
            .map(|i| format!("é{i}{}", if i % 2 == 0 { "_pOsX" } else { "_roughness" }))
            .collect();
        let (hits, calls, _) = counted_here(|| {
            stems
                .iter()
                .filter(|s| engine::cube::plan::face_tag(s).is_some())
                .count()
        });
        assert_eq!(hits, n / 2);
        counts.push(calls);
    }
    assert_eq!(counts, [0, 0]);
}

#[test]
fn review_twenty_thousand_unmatched_files_cost_no_group_allocations() {
    use engine::{
        discover::{InputFile, InputKind},
        presets::PresetRegistry,
        target_file::Targets,
        visits::{self, Row},
    };
    let _guard = exclusive();
    let d = tempfile::tempdir().unwrap();
    let text = "schema_version=1\nname='Test'\nbased_on='cs'\nnewest_format='bc6h'\n";
    std::fs::write(d.path().join("plain.toml"), text).unwrap();
    std::fs::write(d.path().join("extra.toml"),format!("{text}[[group]]\nid='stone'\nname='Stone'\nslots=[{{suffix='',type='diffuse'}},{{suffix='_n',type='gray'}},{{suffix='_detailp',type='gray',required=true}}]\n[[extra]]\nsuffix='_unused'\ntype='height'")).unwrap();
    let targets = Targets::load(Some(d.path()));
    for ending in ["_Other", "_n"] {
        let mut files = (0..20_000)
            .map(|i| InputFile {
                rel: format!("a{i}{ending}.png").into(),
                path: format!("in/a{i}{ending}.png").into(),
                output: format!("out/a{i}{ending}.dds").into(),
                game_path: format!("textures/a{i}{ending}.png"),
                kind: InputKind::Image,
                real_rel: None,
            })
            .collect::<Vec<_>>();
        let registry = PresetRegistry::builtin().unwrap();
        let mut measure = |id: &str| {
            let chosen = targets.choose(&id.parse().unwrap()).unwrap();
            let r = chosen.rules().unwrap();
            let req = BatchRequest::new(vec!["in".into()], "out".into(), r.base);
            visits::reset();
            let (sets, calls, bytes) =
                counted_here(|| r.measure_grouping(&req, &registry, &mut files));
            assert_eq!(sets, 20_000);
            eprintln!("{id} 20,000 files: {calls} calls, {bytes} bytes");
            (calls, bytes)
        };
        measure("plain");
        let plain = measure("plain");
        assert_eq!(measure("extra"), plain);
        assert_eq!(visits::get(Row::GroupEndings), 20_000);
    }
}
