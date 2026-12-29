//! M2.5 Task 6: what `Engine::plan` makes of a set's raw maps (spec §6.4, DECISIONS Note M).
use engine::api::*;
use engine::codes::Code;
use engine::config::*;
use engine::events::*;
use engine::overrides::parse_set;
use engine::policy::*;
use engine::presets::Provenance;
use image::{ImageBuffer, Luma, Rgb, Rgba};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

fn put(dir: &Path, name: &str, w: u32, f: impl Fn(u32, u32) -> u8) {
    put_wh(dir, name, w, w, f);
}

fn put_wh(dir: &Path, name: &str, w: u32, h: u32, f: impl Fn(u32, u32) -> u8) {
    let p = dir.join("in/textures/a").join(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(w, h, |x, y| Luma([f(x, y)]))
        .save(p)
        .unwrap();
}

fn request(dir: &Path, target: Target, sets: &[&str]) -> BatchRequest {
    let mut req = BatchRequest::new(vec![dir.join("in")], dir.join("out"), target);
    req.recursive = true;
    req.overrides = sets.iter().map(|s| parse_set(s).unwrap()).collect();
    req
}

#[path = "common/plan_events.rs"]
mod plan_events;
use plan_events::plan_events as plan_of;

fn plan(dir: &Path, target: Target, sets: &[&str]) -> (Plan, Vec<EngineEvent>) {
    plan_of(request(dir, target, sets))
}

/// The dry run of a plan: what `convert --dry-run` reports.
fn dry_run(mut p: Plan) -> (BatchSummary, Vec<EngineEvent>) {
    p.request.dry_run = true;
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "pack-plan");
    let s = Engine::new()
        .unwrap()
        .run(p, &rep, &CancelToken::default())
        .unwrap();
    (s, sink.take())
}

fn job<'a>(p: &'a Plan, name: &str) -> &'a ResolvedJob {
    p.jobs
        .iter()
        .find(|j| j.input.file_name().is_some_and(|n| n == name))
        .unwrap_or_else(|| panic!("no job for {name}"))
}

fn codes(j: &ResolvedJob) -> Vec<Code> {
    j.warnings.iter().map(|w| w.code).collect()
}

fn recipes(ev: &[EngineEvent]) -> Vec<RecipeReport> {
    ev.iter()
        .flat_map(|e| match &e.kind {
            EventKind::SetResolved { recipes, .. } => recipes.clone(),
            _ => vec![],
        })
        .collect()
}

#[test]
fn a_lone_raw_map_packs_into_rmaos() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "iron_roughness.png", 64, |x, _| x as u8 * 4);
    let (p, ev) = plan(d.path(), Target::Cs, &[]);
    assert_eq!(p.jobs.len(), 1, "the consumed raw job leaves the plan");
    let j = job(&p, "iron_roughness.png");
    assert!(
        j.output.ends_with("textures/a/iron_rmaos.dds"),
        "{}",
        j.output.display()
    );
    assert_eq!(j.profile.subtype, Subtype::Rmaos);
    assert_eq!(j.status, JobStatus::Ready);
    assert_eq!(j.provenance["subtype"], Provenance::Recipe("rmaos".into()));
    // Like every job of the batch, the recipe job records where the target came from.
    assert!(j.provenance.contains_key("target"), "{:?}", j.provenance);
    assert_eq!(
        j.provenance["pack.r"],
        Provenance::Source("iron_roughness.png:R".into())
    );
    assert_eq!(j.provenance["pack.g"], Provenance::Default("0".into()));
    assert_eq!(j.provenance["pack.b"], Provenance::Default("1".into()));
    assert_eq!(j.provenance["pack.a"], Provenance::Default("1".into()));
    let defaulted: Vec<&str> = j
        .warnings
        .iter()
        .filter(|w| w.code == Code::PackDefaulted)
        .map(|w| w.data["channel"].as_str().unwrap())
        .collect();
    assert_eq!(defaulted, ["G", "B", "A"]);
    let r = recipes(&ev);
    assert_eq!(r.len(), 1);
    assert_eq!(
        (r[0].status, r[0].subtype),
        (RecipeStatus::Run, Subtype::Rmaos)
    );
    assert!(r[0].output.ends_with("iron_rmaos.dds"));
    assert_eq!(
        r[0].channels,
        [
            "source:iron_roughness.png:R",
            "default:0",
            "default:1",
            "default:1"
        ]
    );
}

/// DECISIONS Note M8: a packed job's `input` is its first source in R, G, B, A order, not the first by path
/// (`iron_ao.png` sorts before `iron_roughness.png` but packs into B).
#[test]
fn a_packed_job_input_is_its_first_source_in_channel_order() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "iron_roughness.png", 64, |x, _| x as u8 * 4);
    put(d.path(), "iron_ao.png", 64, |_, y| y as u8 * 4);
    let (p, _) = plan(d.path(), Target::Cs, &[]);
    assert_eq!(p.jobs.len(), 1, "{:?}", p.jobs);
    let j = job(&p, "iron_roughness.png");
    let pk = j.pack.as_ref().unwrap();
    assert_eq!(j.input, pk.sources[0].path);
    let names: Vec<_> = pk
        .sources
        .iter()
        .map(|s| s.path.file_name().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["iron_roughness.png", "iron_ao.png"]);
    assert!(!p.jobs.iter().any(|j| j.input.ends_with("iron_ao.png")));
}

#[test]
fn unused_raw_maps_are_reported_not_converted() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "iron_roughness.png", 64, |x, _| x as u8 * 4);
    put(d.path(), "iron_opacity.png", 64, |_, _| 255);
    let (p, _) = plan(d.path(), Target::Cs, &[]);
    let o = job(&p, "iron_opacity.png");
    assert_eq!(
        o.status,
        JobStatus::PackingInput {
            role: RawMap::Opacity
        }
    );
    assert_eq!(codes(o), [Code::PackUnusedInput]);
    let (s, ev) = dry_run(p);
    assert_eq!((s.skipped, s.exit_code()), (0, 0));
    assert!(ev.iter().any(|e| matches!(
        e.kind,
        EventKind::FileSkipped {
            code: Some(Code::PackUnusedInput),
            ..
        }
    ) && e
        .path
        .as_deref()
        .is_some_and(|p| p.ends_with("iron_opacity.png"))));
}

#[test]
fn packing_can_be_turned_off_per_output() {
    for set in [
        "packing.enabled=false",
        "subtype:rmaos.packing.enabled=false",
        "file:**/iron_rmaos.png.packing.enabled=false",
    ] {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "iron_roughness.png", 64, |x, _| x as u8 * 4);
        let (p, ev) = plan(d.path(), Target::Cs, &[set]);
        let j = job(&p, "iron_roughness.png");
        assert!(j.pack.is_none(), "{set}");
        assert_eq!(
            j.status,
            JobStatus::PackingInput {
                role: RawMap::Roughness
            },
            "{set}"
        );
        assert_eq!(codes(j), [Code::InPackingInput], "{set}");
        assert!(
            j.warnings[0].message.contains("packing.enabled = false"),
            "{set}"
        );
        assert_eq!(recipes(&ev)[0].status, RecipeStatus::Disabled, "{set}");
    }
}

/// Note M4 (review risk c): raw maps of a disabled recipe stay `IN-PACKING-INPUT`; they are reported but do not
/// count as skipped, so the batch is not partial.
#[test]
fn a_disabled_recipe_is_not_a_partial_batch() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "iron_roughness.png", 64, |x, _| x as u8 * 4);
    put(d.path(), "iron_ao.png", 64, |_, y| y as u8 * 4);
    let (p, _) = plan(d.path(), Target::Cs, &["packing.enabled=false"]);
    assert_eq!(p.jobs.len(), 2, "{:?}", p.jobs);
    let (s, ev) = dry_run(p);
    assert_eq!(
        (s.skipped, s.skipped_intentional, s.failed, s.exit_code()),
        (0, 0, 0, 0)
    );
    let raw_skips = ev
        .iter()
        .filter(|e| {
            matches!(
                e.kind,
                EventKind::FileSkipped {
                    code: Some(Code::InPackingInput),
                    ..
                }
            )
        })
        .count();
    assert_eq!(raw_skips, 2);
}

/// Note M11, ruling W7: a recipe whose sources were planned but whose pass-2 Load the cancel pre-empted has no
/// job, so its report says `failed`/"cancelled", not `run`. One worker thread makes the timing deterministic: the
/// budget admits one file at a time, so `iron_roughness.png` has finished its pass-1 Load before `x.png` is
/// admitted, and the hook cancels just before `zz_cancel_hook.png` (the last file) would load.
#[test]
fn a_recipe_cancelled_before_pass_2_is_reported_failed() {
    struct Hook;
    impl Drop for Hook {
        fn drop(&mut self) {
            std::env::remove_var("SDC_TEST_CANCEL_ON");
        }
    }
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "iron_roughness.png", 64, |x, _| x as u8 * 4);
    put(d.path(), "iron_ao.png", 64, |_, y| y as u8 * 4);
    put(d.path(), "x.png", 16, |_, _| 128);
    put(d.path(), "zz_cancel_hook.png", 16, |_, _| 128);
    std::env::set_var("SDC_TEST_CANCEL_ON", "zz_cancel_hook.png");
    let _hook = Hook;
    let mut req = request(d.path(), Target::Cs, &[]);
    req.jobs = 1;
    let (p, ev) = plan_of(req);
    assert!(
        p.cancelled
            .iter()
            .any(|c| c.ends_with("iron_roughness.png")),
        "{:?}",
        p.cancelled
    );
    assert!(!p.jobs.iter().any(|j| j.pack.is_some()), "{:?}", p.jobs);
    let r = &recipes(&ev)[0];
    assert_eq!(r.status, RecipeStatus::Failed);
    assert_eq!(r.reason.as_deref(), Some("cancelled"));
    // Backlog T17: the recipe's other source ends as not converted, once.
    let ao: Vec<_> = p
        .skipped
        .iter()
        .filter(|s| s.path.ends_with("iron_ao.png"))
        .collect();
    assert_eq!(ao.len(), 1, "{:?} {:?}", p.skipped, p.cancelled);
    assert_eq!(ao[0].code, Some(Code::DeriveNotConverted));
    assert!(!p.cancelled.iter().any(|c| c.ends_with("iron_ao.png")));
}

fn prepacked(dir: &Path) {
    let p = dir.join("in/textures/a/iron_rmaos.png");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    ImageBuffer::from_fn(64, 64, |x, _| Rgba([x as u8 * 4, 0, 255, 255]))
        .save(p)
        .unwrap();
}

#[test]
fn a_prepacked_file_wins_by_default() {
    let d = tempfile::tempdir().unwrap();
    prepacked(d.path());
    put(d.path(), "iron_roughness.png", 64, |x, _| x as u8 * 4);
    let (p, ev) = plan(d.path(), Target::Cs, &[]);
    let pre = job(&p, "iron_rmaos.png");
    assert!(pre.pack.is_none());
    assert!(
        codes(pre).contains(&Code::PackConflict),
        "{:?}",
        pre.warnings
    );
    let raw = job(&p, "iron_roughness.png");
    assert_eq!(codes(raw), [Code::PackUnusedInput]);
    assert!(raw.warnings[0].message.contains("iron_rmaos.png"));
    assert_eq!(recipes(&ev)[0].status, RecipeStatus::Conflict);
}

#[test]
fn disabled_roughness_warning_precedes_the_prepacked_parallax_conflict() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "s_p.png", 16, |x, _| x as u8);
    put(d.path(), "s_height.png", 16, |_, y| y as u8);
    std::fs::write(
        d.path().join("in/sdc.toml"),
        r#"[files."textures/a/s_p.png"]
helper.role = "roughness"
[files."textures/a/s_rmaos"]
packing.enabled = false
[files."textures/a/s_p"]
packing.prefer = "prepacked"
"#,
    )
    .unwrap();
    let (p, _) = plan(d.path(), Target::Cs, &[]);
    assert_eq!(
        codes(job(&p, "s_p.png")),
        [Code::InPackingInput, Code::PackConflict]
    );
}

/// DECISIONS Note M9: with `packing.prefer = raw` the pre-packed file is an intentional skip.
#[test]
fn prefer_raw_replaces_the_prepacked_file() {
    let d = tempfile::tempdir().unwrap();
    prepacked(d.path());
    put(d.path(), "iron_roughness.png", 64, |x, _| x as u8 * 4);
    let (p, ev) = plan(d.path(), Target::Cs, &["packing.prefer=raw"]);
    assert!(job(&p, "iron_roughness.png").pack.is_some());
    assert!(!p.jobs.iter().any(|j| j.input.ends_with("iron_rmaos.png")));
    let sk = p
        .skipped
        .iter()
        .find(|s| s.path.ends_with("iron_rmaos.png"))
        .unwrap();
    assert_eq!(sk.code, Some(Code::PackConflict));
    assert_eq!(recipes(&ev)[0].status, RecipeStatus::Conflict);
    let (s, _) = dry_run(p);
    assert_eq!((s.skipped, s.skipped_intentional, s.exit_code()), (1, 1, 0));
}

/// Note M9: the pre-packed file's own path given explicitly (the GUI sends it for a set already in `textures\pbr`) is no
/// rival writer; `packing.prefer` decides, as it does without a path.
#[test]
fn an_explicit_path_equal_to_the_prepacked_files_own_leaves_the_choice_to_prefer() {
    for prefer in ["raw", "prepacked"] {
        let d = tempfile::tempdir().unwrap();
        prepacked(d.path());
        put(d.path(), "iron_roughness.png", 64, |x, _| x as u8 * 4);
        let set = format!("packing.prefer={prefer}");
        let mut req = request(d.path(), Target::Cs, &[set.as_str()]);
        let packed = |set: &str| engine::sets::OutputKey::Packed {
            set: set.into(),
            suffix: "rmaos".into(),
        };
        let own = "textures/a/iron_rmaos.dds";
        req.output_paths
            .insert(packed("textures/a/iron"), own.into());
        let (p, ev) = plan_of(req.clone());
        assert!(
            !(p.skipped.iter()).any(|s| s.code == Some(Code::InDuplicate)),
            "{prefer}: {:?}",
            p.skipped
        );
        assert_eq!(recipes(&ev)[0].status, RecipeStatus::Conflict, "{prefer}");
        if prefer == "raw" {
            let j = job(&p, "iron_roughness.png");
            assert!(j.pack.is_some());
            assert!(j.output.ends_with(own), "{:?}", j.output);
            assert!(!p.jobs.iter().any(|j| j.input.ends_with("iron_rmaos.png")));
            let replaced = |s: &SkippedFile| {
                s.path.ends_with("iron_rmaos.png") && s.code == Some(Code::PackConflict)
            };
            assert!(p.skipped.iter().any(replaced), "{:?}", p.skipped);
        } else {
            assert!(codes(job(&p, "iron_rmaos.png")).contains(&Code::PackConflict));
            assert_eq!(
                codes(job(&p, "iron_roughness.png")),
                [Code::PackUnusedInput]
            );
        }

        // Another set's packed output sent to that path is a second writer still.
        put(d.path(), "wood_roughness.png", 64, |x, _| x as u8 * 4);
        req.output_paths
            .insert(packed("textures/a/wood"), own.into());
        let (p, _) = plan_of(req);
        assert!(
            (p.skipped.iter()).any(|s| s.code == Some(Code::InDuplicate)),
            "{prefer}: {:?}",
            p.skipped
        );
    }
}

/// DECISIONS Note M9: a recipe that cannot be packed never costs the user the file they had. With
/// `packing.prefer = raw` and sources of different aspect ratios the pre-packed file stays a job (no `PACK-CONFLICT`
/// skip) and the recipe fails with `PACK-SIZE-MISMATCH`.
#[test]
fn prefer_raw_with_mismatched_sources_keeps_the_prepacked_file() {
    let d = tempfile::tempdir().unwrap();
    prepacked(d.path());
    put(d.path(), "iron_roughness.png", 64, |_, _| 100);
    put_wh(d.path(), "iron_ao.png", 64, 32, |_, _| 200);
    // The kept pre-packed file must convert, not wait on its `_rmaos` suggestion (never auto-decide).
    let mut req = request(d.path(), Target::Cs, &["packing.prefer=raw"]);
    req.accept = AcceptSuggestions::High;
    let (p, ev) = plan_of(req);
    // The other raw map of the refused recipe ends as not converted (Note FQ1); the pre-packed file is not skipped.
    let skipped: Vec<_> = (p.skipped.iter())
        .map(|s| (s.path.file_name().unwrap(), s.code))
        .collect();
    assert_eq!(
        skipped,
        [("iron_ao.png".as_ref(), Some(Code::DeriveNotConverted))]
    );
    let pre = job(&p, "iron_rmaos.png");
    assert!(pre.pack.is_none());
    assert_eq!(pre.status, JobStatus::Ready, "{:?}", pre.warnings);
    assert_eq!(
        job(&p, "iron_roughness.png").status,
        JobStatus::Error {
            codes: vec![Code::PackSizeMismatch]
        }
    );
    let r = &recipes(&ev)[0];
    assert_eq!(r.status, RecipeStatus::Failed);
    assert!(
        r.reason.as_deref().unwrap().contains("iron_rmaos.png"),
        "{:?}",
        r.reason
    );
    let (s, _) = dry_run(p);
    assert_eq!((s.skipped, s.failed, s.exit_code()), (1, 1, 1));
}

/// Note M9 with an explicit packed path, whose sizes are read before any recipe is planned: a source replaced after
/// that read still keeps the pre-packed file.
#[test]
fn a_source_replaced_after_its_sizes_were_read_keeps_the_prepacked_file() {
    let d = tempfile::tempdir().unwrap();
    prepacked(d.path());
    put(d.path(), "iron_roughness.png", 64, |_, _| 100);
    put(d.path(), "iron_ao.png", 64, |_, _| 200);
    let mut req = request(d.path(), Target::Cs, &["packing.prefer=raw"]);
    req.accept = AcceptSuggestions::High;
    let key = engine::sets::OutputKey::Packed {
        set: "textures/a/iron".into(),
        suffix: "rmaos".into(),
    };
    let moved = std::path::PathBuf::from("textures/a/moved_rmaos.dds");
    req.output_paths.insert(key, moved.clone());
    let dir = d.path().to_path_buf();
    let roughness = d.path().join("in/textures/a/iron_roughness.png");
    let _hook = engine::publish::on_before_recipe(&roughness, move || {
        put_wh(&dir, "iron_ao.png", 64, 32, |_, _| 200);
    });
    let (p, _) = plan_of(req);
    let pre = job(&p, "iron_rmaos.png");
    assert_eq!(pre.status, JobStatus::Ready, "{:?}", pre.warnings);
    let failed = job(&p, "iron_roughness.png");
    assert_eq!(
        failed.status,
        JobStatus::Error {
            codes: vec![Code::PackSizeMismatch]
        }
    );
    assert!(failed.output.ends_with(&moved), "{:?}", failed.output);
    assert!(
        !p.skipped.iter().any(|s| s.code == Some(Code::PackConflict)),
        "{:?}",
        p.skipped
    );
}

/// Review Focus 1, DECISIONS Note M11.
#[test]
fn a_source_that_fails_to_load_fails_its_recipe() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "iron_roughness.png", 64, |x, _| x as u8 * 4);
    std::fs::write(d.path().join("in/textures/a/iron_ao.png"), b"not a png").unwrap();
    let (p, ev) = plan(d.path(), Target::Cs, &[]);
    assert!(p.failed.iter().any(|f| f.path.ends_with("iron_ao.png")));
    assert!(
        p.jobs.is_empty(),
        "no recipe job and no leftover raw job: {:?}",
        p.jobs
    );
    let r = &recipes(&ev)[0];
    assert_eq!(r.status, RecipeStatus::Failed);
    assert!(r.reason.as_deref().unwrap().contains("iron_ao.png"));
    assert_eq!(dry_run(p).0.exit_code(), 1);
}

/// Note FM30: sources of one aspect ratio and two sizes pack at the larger size; the smaller one is named by an Info
/// notice. The packed job's input is still the first source, and nothing fails.
#[test]
fn pack_sources_of_two_sizes_are_resized() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "iron_ao.png", 1024, |_, _| 200);
    put(d.path(), "iron_roughness.png", 512, |_, _| 100);
    let (p, ev) = plan(d.path(), Target::Cs, &[]);
    assert_eq!(p.jobs.len(), 1, "{:?}", p.jobs);
    let j = job(&p, "iron_roughness.png");
    assert_eq!(j.status, JobStatus::Ready, "{:?}", j.warnings);
    assert_eq!(j.profile.subtype, Subtype::Rmaos);
    assert!(j.pack.is_some());
    assert!(!codes(j).contains(&Code::PackSizeMismatch));
    let w = j
        .warnings
        .iter()
        .find(|w| w.code == Code::PackSourceResized)
        .unwrap_or_else(|| panic!("{:?}", j.warnings));
    assert_eq!(w.severity, engine::codes::Severity::Info);
    assert_eq!(
        w.message,
        "iron_rmaos.dds: iron_roughness.png 512x512 resized to 1024x1024"
    );
    assert_eq!(w.data["sources"].as_array().unwrap().len(), 1);
    assert_eq!(w.data["width"], 1024);
    assert_eq!(recipes(&ev)[0].status, RecipeStatus::Run);
}

/// A pack whose sources already share a size has no notice.
#[test]
fn pack_sources_of_one_size_have_no_resize_notice() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "iron_ao.png", 32, |_, _| 200);
    put(d.path(), "iron_roughness.png", 32, |_, _| 100);
    let (p, _) = plan(d.path(), Target::Cs, &[]);
    assert!(!codes(job(&p, "iron_roughness.png")).contains(&Code::PackSourceResized));
}

/// Note FM30: only a different aspect ratio still refuses, by exact cross-multiplication.
#[test]
fn pack_sources_of_different_aspect_still_refuse() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "iron_ao.png", 1024, |_, _| 200);
    put_wh(d.path(), "iron_roughness.png", 1024, 512, |_, _| 100);
    let (p, ev) = plan(d.path(), Target::Cs, &[]);
    let j = job(&p, "iron_roughness.png");
    assert_eq!(
        j.status,
        JobStatus::Error {
            codes: vec![Code::PackSizeMismatch]
        }
    );
    assert!(
        j.warnings[0].message.contains("different aspect ratios"),
        "{}",
        j.warnings[0].message
    );
    assert_eq!(recipes(&ev)[0].status, RecipeStatus::Failed);
    // One texel off is a different ratio too: 1000x500 against 513x256.
    let d = tempfile::tempdir().unwrap();
    put_wh(d.path(), "iron_ao.png", 1000, 500, |_, _| 200);
    put_wh(d.path(), "iron_roughness.png", 513, 256, |_, _| 100);
    let (p, _) = plan(d.path(), Target::Cs, &[]);
    assert_eq!(
        job(&p, "iron_roughness.png").status,
        JobStatus::Error {
            codes: vec![Code::PackSizeMismatch]
        }
    );
}

#[test]
fn sources_of_different_aspect_ratios_fail_the_recipe() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "iron_roughness.png", 64, |_, _| 100);
    put_wh(d.path(), "iron_ao.png", 64, 32, |_, _| 200);
    let (p, ev) = plan(d.path(), Target::Cs, &[]);
    let j = job(&p, "iron_roughness.png");
    assert_eq!(
        j.status,
        JobStatus::Error {
            codes: vec![Code::PackSizeMismatch]
        }
    );
    // Like every job of the batch (ruling W1), and with the recipe as its sub-type's origin.
    assert_eq!(j.provenance["target"], Provenance::User);
    assert_eq!(j.provenance["subtype"], Provenance::Recipe("rmaos".into()));
    let m = &j.warnings[0].message;
    assert!(
        m.contains("iron_roughness.png 64x64") && m.contains("iron_ao.png 64x32"),
        "{m}"
    );
    assert_eq!(recipes(&ev)[0].status, RecipeStatus::Failed);
    let (s, _) = dry_run(p);
    assert_eq!((s.failed, s.exit_code()), (1, 1));
}

/// Review Focus 5.
#[test]
fn a_raw_map_given_a_subtype_leaves_the_recipes() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "iron_roughness.png", 64, |x, _| x as u8 * 4);
    put(d.path(), "iron_height.png", 64, |_, y| y as u8 * 4);
    let (p, ev) = plan(
        d.path(),
        Target::Cs,
        &["file:**/iron_height.png.subtype=height"],
    );
    let h = job(&p, "iron_height.png");
    assert!(h.pack.is_none() && h.output.ends_with("iron_height.dds"));
    assert_eq!(h.profile.subtype, Subtype::Height);
    assert!(job(&p, "iron_roughness.png").pack.is_some());
    let kinds: Vec<Subtype> = recipes(&ev).iter().map(|r| r.subtype).collect();
    assert_eq!(kinds, [Subtype::Rmaos]);
}

/// Spec §6.4 "Set membership", DECISIONS Note M7.
#[test]
fn set_has_rules_see_the_packed_suffix() {
    let d = tempfile::tempdir().unwrap();
    let n = |name: &str| {
        ImageBuffer::from_fn(16, 16, |_, _| Rgb([128u8, 128, 255]))
            .save(d.path().join("in/textures/a").join(name))
            .unwrap()
    };
    put(d.path(), "iron_ao.png", 16, |_, _| 255);
    n("iron_n.png");
    n("steel_n.png");
    let cfg = d.path().join("sdc.toml");
    std::fs::write(
        &cfg,
        "[[rules]]\nmatch = { suffix = \"n\", set_has = \"rmaos\" }\noverrides = { mips = { levels = 3 } }\n",
    )
    .unwrap();
    let mut req = request(d.path(), Target::Cs, &[]);
    req.project_config = Some(cfg);
    let (p, _) = plan_of(req);
    assert_eq!(
        job(&p, "iron_n.png").profile.mips.levels,
        MipLevels::Count(3)
    );
    assert_eq!(
        job(&p, "steel_n.png").profile.mips.levels,
        MipLevels::Keyword(MipKeyword::Full)
    );
}

/// Note AZ (ruling 3): under vanilla an explicit complex-material set shader predicts the complex `_m` from glossiness
/// and height alone, so a `set_has = "m"` rule sees it; without the set shader nothing packs and the rule misses.
#[test]
fn set_has_sees_the_complex_m_of_an_explicit_complex_material_set() {
    for (sets, levels) in [
        (
            &["set:iron.shader=complex_material"][..],
            MipLevels::Count(3),
        ),
        (&[][..], MipLevels::Keyword(MipKeyword::Full)),
    ] {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "iron_glossiness.png", 16, |_, _| 200);
        put(d.path(), "iron_height.png", 16, |_, _| 100);
        ImageBuffer::from_fn(16, 16, |_, _| Rgb([128u8, 128, 255]))
            .save(d.path().join("in/textures/a/iron_n.png"))
            .unwrap();
        let cfg = d.path().join("sdc.toml");
        std::fs::write(
            &cfg,
            "[[rules]]\nmatch = { suffix = \"n\", set_has = \"m\" }\noverrides = { mips = { levels = 3 } }\n",
        )
        .unwrap();
        let mut req = request(d.path(), Target::Vanilla, sets);
        req.project_config = Some(cfg);
        let (p, _) = plan_of(req);
        assert_eq!(
            job(&p, "iron_n.png").profile.mips.levels,
            levels,
            "{sets:?}"
        );
    }
}

/// Review Focus 4, DECISIONS Note M8, final review I5.
#[test]
fn file_planned_paths_stay_unique() {
    let d = tempfile::tempdir().unwrap();
    prepacked(d.path());
    put(d.path(), "iron_roughness.png", 64, |x, _| x as u8 * 4);
    put(d.path(), "iron_height.png", 64, |_, y| y as u8 * 4);
    ImageBuffer::from_fn(16, 16, |_, _| Rgb([128u8, 128, 255]))
        .save(d.path().join("in/textures/a/iron_n.png"))
        .unwrap();
    let (p, ev) = plan(d.path(), Target::Cs, &["packing.prefer=raw"]);
    let planned: Vec<String> = ev
        .iter()
        .filter(|e| matches!(e.kind, EventKind::FilePlanned { .. }))
        .map(|e| e.path.clone().unwrap())
        .collect();
    let unique: BTreeSet<&String> = planned.iter().collect();
    assert_eq!(unique.len(), planned.len(), "{planned:?}");
    assert_eq!(
        planned.len(),
        3,
        "iron_n, the _rmaos recipe and the _p recipe: {planned:?}"
    );
    for s in &p.skipped {
        let sp = s.path.to_string_lossy().replace('\\', "/");
        assert!(!planned.contains(&sp), "{sp} is both skipped and planned");
    }
}

/// DECISIONS Note M6: pass 1 has no packed image, so a rule that matches on `alpha` cannot change `packing.*`,
/// whatever its value. Pass 2 still applies it to the real packed image for the other fields.
#[test]
fn alpha_rules_cannot_change_the_recipe() {
    for alpha in ["varying", "none", "constant255"] {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "iron_roughness.png", 64, |x, _| x as u8 * 4);
        let cfg = d.path().join("sdc.toml");
        std::fs::write(
            &cfg,
            format!(
                "[[rules]]\nmatch = {{ alpha = \"{alpha}\" }}\noverrides = {{ packing = {{ enabled = false }}, channels = {{ grayscale_source = \"luma\" }}, mips = {{ levels = 3 }} }}\n"
            ),
        )
        .unwrap();
        let mut req = request(d.path(), Target::Cs, &[]);
        req.project_config = Some(cfg);
        let (p, ev) = plan_of(req);
        let j = job(&p, "iron_roughness.png");
        let pk = j.pack.as_ref().unwrap_or_else(|| panic!("{alpha}: {j:?}"));
        assert_eq!(recipes(&ev)[0].status, RecipeStatus::Run, "{alpha}");
        assert_eq!(
            pk.gray,
            GraySource::R,
            "{alpha}: grayscale_source stays frozen from pass 1"
        );
        // The packed roughness-only image has a defaulted (constant 255) alpha: only that rule applies in pass 2.
        let expected = if alpha == "constant255" {
            MipLevels::Count(3)
        } else {
            MipLevels::Keyword(MipKeyword::Full)
        };
        assert_eq!(j.profile.mips.levels, expected, "{alpha}");
    }
}

/// Audit 08b-1 (Note BV1, amending M9): a re-encoded pre-packed DDS conflicts with the recipe like an image does,
/// so only one job writes `iron_rmaos.dds`.
#[test]
fn a_reencoded_prepacked_dds_follows_packing_prefer() {
    use engine::dds::{dds_bytes, level_size, DdsDesc, ResolvedHeader};
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("in/textures/a/iron_rmaos.dds");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let desc = DdsDesc {
        width: 64,
        height: 64,
        format: Format::Bc7,
        srgb: false,
        header: ResolvedHeader::Dx10,
    };
    let levels = vec![vec![0x11; level_size(Format::Bc7, 64, 64)]];
    std::fs::write(&p, dds_bytes(&desc, &levels).unwrap()).unwrap();
    put(d.path(), "iron_roughness.png", 64, |x, _| x as u8 * 4);
    let (p, _) = plan(
        d.path(),
        Target::Cs,
        &["file:**/iron_rmaos.dds.reencode=true"],
    );
    let writers = p
        .jobs
        .iter()
        .filter(|j| j.output.ends_with("textures/a/iron_rmaos.dds"))
        .count();
    assert_eq!(
        writers,
        1,
        "{:#?}",
        p.jobs.iter().map(|j| &j.output).collect::<Vec<_>>()
    );
    assert!(codes(job(&p, "iron_rmaos.dds")).contains(&Code::PackConflict));
}

/// Backlog T17: `end_lost_sources` runs after every job is known, so a source another recipe packs, one a failure or
/// cancel already ends, and one a skip already ends get nothing, and a lone source ends once however often it is listed.
#[test]
fn lost_sources_end_once_and_never_when_something_else_ends_them() {
    use engine::discover::{InputFile, InputKind};
    use engine::pack::plan::end_lost_sources;
    use engine::pack::RecipeKind;
    use std::path::PathBuf;
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "iron_roughness.png", 64, |x, _| x as u8 * 4);
    put(d.path(), "iron_ao.png", 64, |_, y| y as u8 * 4);
    let (p, _) = plan(d.path(), Target::Cs, &[]);
    let packed = p.jobs.iter().find(|j| j.pack.is_some()).unwrap();
    let shared = packed.pack.as_ref().unwrap().sources[0].path.clone();
    let (lone, cancelled, failed_path) = (
        PathBuf::from("lone.png"),
        PathBuf::from("cancelled.png"),
        PathBuf::from("failed.png"),
    );
    let recipe = engine::unmade::FailedRecipe {
        set_key: "set".into(),
        kind: RecipeKind::Rmaos,
        sources: [&shared, &lone, &lone, &cancelled, &failed_path]
            .map(Clone::clone)
            .into(),
        unnamed: None,
    };
    let files: Vec<InputFile> = [&shared, &lone, &cancelled, &failed_path]
        .map(|path| InputFile {
            path: path.clone(),
            rel: path.clone(),
            game_path: String::new(),
            output: PathBuf::from("out.dds"),
            kind: InputKind::Image,
            real_rel: None,
        })
        .into();
    let ended = (p.jobs.iter())
        .filter_map(|j| j.pack.as_ref())
        .flat_map(|k| k.sources.iter().map(|s| s.path.as_path()))
        .chain([failed_path.as_path(), cancelled.as_path()])
        .collect();
    let recipes = [recipe];
    let skipped = end_lost_sources(&recipes, &[], &files, ended);
    let paths: Vec<&PathBuf> = skipped.iter().map(|s| &s.path).collect();
    assert_eq!(paths, vec![&lone], "{skipped:?}");
    assert_eq!(skipped[0].code, Some(Code::DeriveNotConverted));
}

/// Note FQ1: every source of a packed or cube file that is refused after pass 2 ends once, and only the file's first
/// source counts in the totals' `failed` or partial `skipped`.
fn ends(ev: &[EngineEvent], name: &str) -> Vec<EventKind> {
    ev.iter()
        .filter(|e| {
            e.path
                .as_deref()
                .is_some_and(|p| p.ends_with(&format!("/{name}")))
        })
        .map(|e| e.kind.clone())
        .filter(|k| {
            matches!(
                k,
                EventKind::FileSkipped { .. }
                    | EventKind::FileFailed { .. }
                    | EventKind::FileDone { .. }
            )
        })
        .collect()
}

/// Plans and runs `req`, with the events of both.
fn exported(req: BatchRequest) -> (BatchSummary, Vec<EngineEvent>) {
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "t");
    let (engine, cancel) = (Engine::new().unwrap(), CancelToken::default());
    let plan = engine.plan(req, &rep, &cancel).unwrap();
    let s = engine.run(plan, &rep, &cancel).unwrap();
    (s, sink.take())
}

#[test]
fn a_packed_file_that_loses_its_path_ends_every_source() {
    let d = tempfile::tempdir().unwrap();
    for n in ["aaa.png", "iron_roughness.png", "iron_ao.png"] {
        put(d.path(), n, 64, |x, _| x as u8 * 4);
    }
    let mut req = request(d.path(), Target::Cs, &[]);
    let at = "textures/a/iron_rmaos.dds".into();
    let key = engine::sets::OutputKey::File("textures/a/aaa.png".into());
    req.output_paths.insert(key, at);
    req.accept = AcceptSuggestions::High;
    let (s, ev) = exported(req);
    for n in ["aaa.png", "iron_roughness.png", "iron_ao.png"] {
        assert_eq!(ends(&ev, n).len(), 1, "{n}: {:#?}", ends(&ev, n));
    }
    assert_eq!(recipes(&ev)[0].status, RecipeStatus::Failed);
    assert_eq!((s.converted, s.skipped, s.failed), (1, 2, 0), "{s:#?}");
    assert_eq!(s.skipped_intentional, 1, "{s:#?}");
}

/// PX53: a packed file or cube refused because it would overwrite a source.
#[cfg(windows)]
#[test]
fn a_refused_packed_or_cube_file_ends_every_source() {
    let d = tempfile::tempdir().unwrap();
    let packed = ["iron_roughness.png", "iron_ao.png"];
    let faces = ["px", "nx", "py", "ny", "pz", "nz"].map(|f| format!("sky_{f}.png"));
    for n in packed {
        put(d.path(), n, 64, |x, _| x as u8 * 4);
    }
    for n in &faces {
        put(d.path(), n, 64, |x, _| x as u8 * 4);
    }
    for kept in ["iron_rmaos.dds", "sky.dds"] {
        std::fs::write(d.path().join("in/textures/a").join(kept), b"theirs").unwrap();
    }
    let (input, out) = (d.path().join("in"), d.path().join("out"));
    let mut cmd = std::process::Command::new("cmd");
    let made = cmd
        .args(["/C", "mklink", "/J"])
        .arg(&out)
        .arg(&input)
        .output();
    if !made.is_ok_and(|o| o.status.success()) {
        eprintln!("skipped: no junction here");
        return;
    }
    let mut req = request(d.path(), Target::Cs, &["packing.prefer=raw"]);
    req.overrides
        .push(parse_set("file:**/sky_*.png.subtype=cubemap").unwrap());
    let (s, ev) = exported(req);
    for n in packed.into_iter().chain(faces.iter().map(String::as_str)) {
        assert_eq!(ends(&ev, n).len(), 1, "{n}: {:#?}\n{s:#?}", ends(&ev, n));
    }
    // Two DDS inputs, one more packed source and five more faces, all intentional beside the two failures.
    assert_eq!(
        (s.failed, s.skipped, s.skipped_intentional),
        (2, 8, 8),
        "{s:#?}"
    );
    assert_eq!(s.exit_code(), 1, "{s:#?}");
    let r = &recipes(&ev)[0];
    assert_eq!(r.status, RecipeStatus::Failed, "{r:?}");
    assert!(
        r.reason.as_deref().unwrap().contains("iron_rmaos.dds"),
        "{r:?}"
    );
}

/// HC1: a finished `_rmaos` joined with a loose specular is kept whatever `packing.prefer` says (the default is
/// `prepacked`), so the reason names no setting.
#[test]
fn a_joined_image_kept_on_a_size_mismatch_names_no_setting() {
    let d = tempfile::tempdir().unwrap();
    prepacked(d.path());
    put_wh(d.path(), "iron_specular.png", 64, 32, |_, _| 200);
    let (_, ev) = plan(d.path(), Target::Cs, &[]);
    assert_eq!(
        recipes(&ev)[0].reason.as_deref(),
        Some("sources have different aspect ratios; iron_rmaos.png is kept")
    );
}
