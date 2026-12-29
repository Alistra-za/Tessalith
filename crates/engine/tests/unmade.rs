//! Note PT: `BatchSummary::unmade`, `Stopped::unmade` and `AlsoSummary::unmade` name each input and output that was not
//! made, once, and nothing that was made.
mod also_support;
use also_support::{also, png, project, spec, BOTH};
use engine::also::{Phase, SetNote};
use engine::api::*;
use engine::codes::Code;
use engine::config::Target;
use engine::events::{EngineEvent, EventKind, EventSink, NullSink, Reporter};
use engine::overrides::parse_set;
use engine::policy::{AcceptSuggestions, JobStatus};
use engine::presets::AlsoTarget;
use engine::sets::{OutputKey, SetEdit};
use engine::unmade::{Unmade, Why};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use Why::*;

const GREY: [u8; 4] = [100, 100, 100, 255];

/// (why, input's file name, output's file name), sorted; `-` for none.
fn names(list: &[Unmade]) -> Vec<(Why, String, String)> {
    let name = |p: &Option<PathBuf>| match p {
        Some(p) => p.file_name().unwrap().to_string_lossy().into_owned(),
        None => "-".to_string(),
    };
    let mut v: Vec<_> = list
        .iter()
        .map(|u| (u.why, name(&u.input), name(&u.output)))
        .collect();
    v.sort();
    v
}

fn row(why: Why, input: &str, output: &str) -> (Why, String, String) {
    (why, input.into(), output.into())
}

/// The PBR set `base` in `dir`: a colour map, a normal and three raw maps, 16 px.
fn pbr_set(dir: &Path, base: &str) {
    png(&dir.join(format!("{base}.png")), 16, 16, [120, 90, 60, 255]);
    png(
        &dir.join(format!("{base}_n.png")),
        16,
        16,
        [128, 128, 255, 255],
    );
    for m in ["roughness", "metallic", "ao"] {
        png(&dir.join(format!("{base}_{m}.png")), 16, 16, GREY);
    }
}

fn request(d: &Path) -> BatchRequest {
    let mut r = BatchRequest::new(vec![d.join("in")], d.join("out"), Target::Cs);
    r.recursive = true;
    r.accept = AcceptSuggestions::High;
    r.jobs = 2;
    r
}

fn plan(req: BatchRequest) -> Plan {
    let rep = Reporter::new(Arc::new(NullSink), "b");
    let engine = Engine::new().unwrap();
    engine.plan(req, &rep, &CancelToken::default()).unwrap()
}

fn run_listed(plan: Plan) -> Result<BatchSummary, Stopped> {
    let rep = Reporter::new(Arc::new(NullSink), "b");
    let engine = Engine::new().unwrap();
    engine.run_listed(plan, &rep, &CancelToken::default())
}

/// Plans and runs `req`; the list must agree with the counts.
fn run(req: BatchRequest) -> BatchSummary {
    let plan = plan(req);
    let planned = plan.unmade.clone();
    let s = run_listed(plan).unwrap();
    let failed = s.unmade.iter().filter(|u| u.why == Failed).count();
    assert_eq!(failed, s.failed as usize, "{:#?}", s.unmade);
    // Neither what only the plan knows nor an unpacked raw map counts in `skipped`.
    let raw = |u: &Unmade| matches!(u.code, Some(Code::InPackingInput | Code::PackUnusedInput));
    let skips = s
        .unmade
        .iter()
        .filter(|u| u.why != Failed && !raw(u) && !planned.contains(u))
        .count();
    assert_eq!(
        skips + s.not_written.len(),
        s.skipped as usize,
        "{:#?}",
        s.unmade
    );
    s
}

const A: &str = "in/textures/pbr/a";

/// Note FQ1: each of `names` ends exactly once in the stream of `req`, planned and run dry.
fn each_ends_once(mut req: BatchRequest, names: &[String]) {
    req.dry_run = true;
    let sink = Arc::new(engine::events::VecSink::default());
    let rep = Reporter::new(sink.clone(), "b");
    let (engine, cancel) = (Engine::new().unwrap(), CancelToken::default());
    let plan = engine.plan(req, &rep, &cancel).unwrap();
    engine.run(plan, &rep, &cancel).unwrap();
    let ev = sink.take();
    for name in names {
        let ends: Vec<_> = (ev.iter())
            .filter(|e| (e.path.as_deref()).is_some_and(|p| p.ends_with(&format!("/{name}"))))
            .filter(|e| {
                matches!(
                    e.kind,
                    EventKind::FileSkipped { .. }
                        | EventKind::FileFailed { .. }
                        | EventKind::FileDone { .. }
                )
            })
            .map(|e| &e.kind)
            .collect();
        assert_eq!(ends.len(), 1, "{name}: {ends:#?}");
    }
}

#[test]
fn a_broken_source_lists_the_recipe_and_its_other_maps() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join(A);
    pbr_set(&a, "Iron");
    std::fs::write(a.join("Iron_ao.png"), b"no image").unwrap();
    let s = run(request(d.path()));
    assert_eq!(
        names(&s.unmade),
        [
            row(Failed, "Iron_ao.png", "Iron_ao.dds"),
            row(Recipe, "-", "Iron_rmaos.dds"),
            row(LeftOut, "Iron_metallic.png", "-"),
            row(LeftOut, "Iron_roughness.png", "-"),
        ]
    );
    let find = |w: Why| s.unmade.iter().find(|u| u.why == w).unwrap();
    assert!(
        find(Failed).reason.starts_with("Load: "),
        "{:?}",
        find(Failed)
    );
    let recipe = find(Recipe);
    assert_eq!(recipe.reason, "source Iron_ao.png could not be read");
    assert_eq!(
        recipe.output,
        Some(d.path().join("out/textures/pbr/a/Iron_rmaos.dds"))
    );
    assert_eq!(find(LeftOut).code, Some(Code::DeriveNotConverted));
}

#[test]
fn a_failed_recipe_is_listed_beside_a_prepacked_file() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join(A);
    pbr_set(&a, "iron");
    std::fs::write(a.join("iron_ao.png"), b"no image").unwrap();
    png(&a.join("iron_rmaos.png"), 16, 16, [128, 0, 200, 90]);
    for (converted, up_to_date) in [(3, 0), (0, 3)] {
        let s = run(request(d.path()));
        assert_eq!((s.converted, s.up_to_date), (converted, up_to_date));
        assert_eq!(
            names(&s.unmade),
            [
                row(Failed, "iron_ao.png", "iron_ao.dds"),
                row(Recipe, "-", "iron_rmaos.dds"),
                row(LeftOut, "iron_metallic.png", "-"),
                row(LeftOut, "iron_roughness.png", "-"),
            ]
        );
    }
}

/// A pre-packed image can be a source of the failed recipe and keep its own job (Note CO103): it is converted, so it is
/// neither listed nor ended as not converted (Note FQ1).
#[test]
fn a_prepacked_source_that_is_converted_is_not_listed() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join(A);
    png(&a.join("iron.png"), 16, 16, [120, 90, 60, 255]);
    png(&a.join("iron_n.png"), 16, 16, [128, 128, 255, 255]);
    // A white B holds no AO: the generated one fills it.
    png(&a.join("iron_rmaos.png"), 16, 16, [128, 0, 255, 90]);
    std::fs::write(a.join("iron_ao_generated.png"), b"no image").unwrap();
    let sink = Arc::new(engine::events::VecSink::default());
    let rep = Reporter::new(sink.clone(), "b");
    let engine = Engine::new().unwrap();
    let p = engine
        .plan(request(d.path()), &rep, &CancelToken::default())
        .unwrap();
    let read = sink.take().into_iter().any(|e| match e.kind {
        EventKind::SetResolved { recipes, .. } => {
            (recipes.iter()).any(|r| r.channels.iter().any(|c| c.contains("iron_rmaos.png")))
        }
        _ => false,
    });
    assert!(
        read,
        "the fixture must read the pre-packed file as a source"
    );
    // Its own job ends it.
    assert!(
        !p.skipped.iter().any(|s| s.path.ends_with("iron_rmaos.png")),
        "{:?}",
        p.skipped
    );
    let s = run_listed(p).unwrap();
    assert_eq!(s.converted, 3);
    assert_eq!(
        names(&s.unmade),
        [
            row(Failed, "iron_ao_generated.png", "iron_ao_generated.dds"),
            row(Recipe, "-", "iron_rmaos.dds"),
        ]
    );
}

#[test]
fn a_size_mismatch_lists_every_map_once() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join(A);
    let mut want = vec![];
    for i in 0..4 {
        let base = format!("iron{i}");
        pbr_set(&a, &base);
        png(&a.join(format!("{base}_metallic.png")), 16, 8, GREY);
        want.push(row(
            Failed,
            &format!("{base}_roughness.png"),
            &format!("{base}_rmaos.dds"),
        ));
        want.push(row(LeftOut, &format!("{base}_ao.png"), "-"));
        want.push(row(LeftOut, &format!("{base}_metallic.png"), "-"));
    }
    want.sort();
    let maps: Vec<String> = (0..4)
        .flat_map(|i| ["roughness", "metallic", "ao"].map(|m| format!("iron{i}_{m}.png")))
        .collect();
    each_ends_once(request(d.path()), &maps);
    let s = run(request(d.path()));
    assert_eq!(names(&s.unmade), want);
    let left = s.unmade.iter().find(|u| u.why == LeftOut).unwrap();
    let input = left.input.as_ref().unwrap().file_name().unwrap();
    assert_eq!(
        left.reason,
        format!(
            "{} is not converted: its rmaos recipe failed",
            input.to_string_lossy()
        )
    );
}

/// A packed output sent to a path another file writes is refused as a whole, and its skip names one source.
#[test]
fn a_taken_output_path_lists_every_map_once() {
    let d = tempfile::tempdir().unwrap();
    pbr_set(&d.path().join(A), "iron");
    let mut req = request(d.path());
    req.output_paths.insert(
        OutputKey::Packed {
            set: "textures/pbr/a/iron".into(),
            suffix: "rmaos".into(),
        },
        "textures/pbr/a/iron.dds".into(),
    );
    let maps = ["roughness", "metallic", "ao"].map(|m| format!("iron_{m}.png"));
    each_ends_once(req.clone(), &maps);
    // A map the diffuse's alpha reads too ends with that, and is not said a second time.
    let toml = "[files.\"textures/pbr/a/iron_ao\"]\nhelper.fills = [\"diffuse.a\", \"rmaos.b\"]\n";
    let filled = tempfile::tempdir().unwrap();
    pbr_set(&filled.path().join(A), "iron");
    std::fs::write(filled.path().join("in/sdc.toml"), toml).unwrap();
    let mut with_fill = request(filled.path());
    with_fill.output_paths = req.output_paths.clone();
    each_ends_once(with_fill, &maps);
    let s = run(req);
    assert_eq!(
        names(&s.unmade),
        [
            row(NotConverted, "iron_roughness.png", "iron.dds"),
            row(LeftOut, "iron_ao.png", "-"),
            row(LeftOut, "iron_metallic.png", "-"),
        ]
    );
}

/// A link to the folder `to` at `link`; false when this machine makes none.
fn linked(link: &Path, to: &Path) -> bool {
    #[cfg(windows)]
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(to)
        .output()
        .is_ok_and(|o| o.status.success());
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(to, link).is_ok();
    made
}

#[test]
fn unreadable_entries_are_listed() {
    let d = tempfile::tempdir().unwrap();
    png(&d.path().join("in/textures/a/wall.png"), 16, 16, GREY);
    let gone = d.path().join("gone");
    std::fs::create_dir_all(&gone).unwrap();
    let links: Vec<PathBuf> = (0..4)
        .map(|i| {
            d.path()
                .join("in")
                .join("textures")
                .join(format!("link{i}"))
        })
        .collect();
    for l in &links {
        if !linked(l, &gone) {
            eprintln!("skipped: no junction here");
            return;
        }
    }
    std::fs::remove_dir(&gone).unwrap();
    // The second request walks the links twice, the second time under a root spelled with the other separator.
    let mut overlap = request(d.path());
    overlap
        .inputs
        .push(format!("{}/in", d.path().display()).into());
    for req in [request(d.path()), overlap] {
        let s = run(req);
        assert_eq!(names(&s.unmade), vec![row(Unreadable, "-", "-"); 4]);
        for l in &links {
            let want = format!("{}: ", l.display());
            let hits = s.unmade.iter().filter(|u| u.reason.starts_with(&want));
            assert_eq!(hits.count(), 1, "{want} {:#?}", s.unmade);
        }
    }
}

/// Each kind of skip and of failure a run can meet, beside a file that is made.
#[test]
fn a_mixed_run_lists_each_file_once() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join("in/textures/a");
    for f in ["good", "kept", "folder", "foreign", "odd_bump", "bad"] {
        png(&a.join(format!("{f}.png")), 16, 16, GREY);
    }
    png(&a.join("twin.png"), 16, 16, GREY);
    png(&a.join("twin.tga"), 16, 16, GREY);
    png(&a.join("lone_ao.png"), 16, 16, GREY);
    png(&a.join("blocked.png"), 3, 3, GREY);
    std::fs::write(a.join("old.dds"), b"no dds").unwrap();
    let out = d.path().join("out/textures/a");
    std::fs::create_dir_all(&out).unwrap();
    // A folder at the output fails the write.
    std::fs::create_dir_all(out.join("folder.dds")).unwrap();
    std::fs::write(out.join("foreign.dds"), b"mine").unwrap();
    let mut req = request(d.path());
    req.overrides = [
        "file:**/bad.png.alpha.threshold=0",
        "file:**/lone_rmaos.png.packing.enabled=false",
    ]
    .map(|s| parse_set(s).unwrap())
    .to_vec();
    let p = plan(req.clone());
    let status = |n: &str| &p.jobs.iter().find(|j| j.input.ends_with(n)).unwrap().status;
    assert!(matches!(
        status("lone_ao.png"),
        JobStatus::PackingInput { .. }
    ));
    assert!(matches!(status("blocked.png"), JobStatus::Blocked { .. }));
    let s = run(req.clone());
    let of = |n: &str| -> Vec<&Unmade> {
        let named = |u: &&Unmade| u.input.as_ref().is_some_and(|p| p.ends_with(n));
        s.unmade.iter().filter(named).collect()
    };
    let twin = "two inputs map to one output; exclude one";
    // The input, the kind, the output, the code and the start of the reason.
    type Row = (
        &'static str,
        Why,
        Option<&'static str>,
        Option<Code>,
        &'static str,
    );
    let want: [Row; 8] = [
        ("folder.png", Failed, Some("folder.dds"), None, "Write: "),
        (
            "bad.png",
            Failed,
            Some("bad.dds"),
            None,
            "Resolve: resolve error: CFG-INVALID",
        ),
        (
            "blocked.png",
            NotConverted,
            Some("blocked.dds"),
            Some(Code::DimSmall),
            "blocked by DIM-SMALL",
        ),
        (
            "odd_bump.png",
            NotConverted,
            Some("odd_bump.dds"),
            Some(Code::SugLowConfidence),
            "unknown suffix: ",
        ),
        (
            "twin.png",
            NotConverted,
            Some("twin.dds"),
            Some(Code::InDuplicate),
            twin,
        ),
        (
            "twin.tga",
            NotConverted,
            Some("twin.dds"),
            Some(Code::InDuplicate),
            twin,
        ),
        (
            "old.dds",
            LeftOut,
            None,
            Some(Code::InDdsSkipped),
            "DDS inputs are not re-encoded by default",
        ),
        (
            "lone_ao.png",
            LeftOut,
            None,
            Some(Code::InPackingInput),
            "lone_ao.png: packing is off for lone_rmaos.dds",
        ),
    ];
    for (input, why, output, code, reason) in want {
        let rows = of(input);
        assert_eq!(rows.len(), 1, "{input} {rows:#?}");
        let u = rows[0];
        assert_eq!((u.why, u.code), (why, code), "{u:?}");
        assert_eq!(u.output, output.map(|o| out.join(o)), "{u:?}");
        assert!(u.reason.starts_with(reason), "{u:?}");
    }
    assert_eq!(s.unmade.len(), want.len(), "{:#?}", s.unmade);
    assert_eq!(s.not_written.len(), 1);

    req.on_existing = OnExisting::Skip;
    let s = run(req);
    let left = names(&s.unmade);
    for n in ["good", "kept", "foreign"] {
        let want = row(LeftOut, &format!("{n}.png"), &format!("{n}.dds"));
        assert_eq!(
            left.iter().filter(|r| r.1 == want.1).collect::<Vec<_>>(),
            [&want]
        );
    }
}

#[test]
fn a_stopped_run_lists_its_ready_files() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join("in/textures/a");
    png(&a.join("wall.png"), 16, 16, GREY);
    png(&a.join("odd_bump.png"), 16, 16, GREY);
    std::fs::write(d.path().join("out"), b"a file").unwrap();
    let mut p = plan(request(d.path()));
    let want = [
        row(NotConverted, "odd_bump.png", "odd_bump.dds"),
        row(NotRun, "wall.png", "wall.dds"),
    ];
    assert_eq!(names(&p.not_run()), want);
    // Cancelled twice (two outputs of one input), named once.
    p.cancelled = vec!["late.png".into(), "late.png".into()];
    let e = run_listed(p).unwrap_err();
    assert!(e.error.to_string().starts_with("output root "));
    let mut want = want.to_vec();
    want.push(row(NotRun, "late.png", "-"));
    want.sort();
    assert_eq!(names(&e.unmade), want);
    let reasons: Vec<_> = (e.unmade.iter().filter(|u| u.why == NotRun))
        .map(|u| u.reason.as_str())
        .collect();
    assert_eq!(reasons, ["not started", "cancelled"]);
}

/// Note HF9: a run of some sets lists nothing of the others.
#[test]
fn a_partial_run_lists_its_own_sets() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join(A);
    for base in ["iron", "zinc", "lead", "gold"] {
        pbr_set(&a, base);
    }
    for base in ["iron", "zinc"] {
        std::fs::write(a.join(format!("{base}_ao.png")), b"no image").unwrap();
    }
    for base in ["lead", "gold"] {
        png(&a.join(format!("{base}_ao.png")), 16, 8, GREY);
    }
    let mut req = request(d.path());
    let key = |id: &str| engine::sets::set_key(&d.path().join("out"), id);
    let only = ["textures/pbr/a/iron", "textures/pbr/a/lead"].map(key);
    req.write_only = Some(only.into_iter().collect());
    assert_eq!(
        names(&run(req).unmade),
        [
            row(Failed, "iron_ao.png", "iron_ao.dds"),
            row(Failed, "lead_roughness.png", "lead_rmaos.dds"),
            row(Recipe, "-", "iron_rmaos.dds"),
            row(LeftOut, "iron_metallic.png", "-"),
            row(LeftOut, "iron_roughness.png", "-"),
            row(LeftOut, "lead_ao.png", "-"),
            row(LeftOut, "lead_metallic.png", "-"),
        ]
    );
}

/// Note HH1: the other maps of a failed recipe are judged by the jobs of this run. `rock` reads its own AO, or fails too
/// and ends it, but is not exported.
#[test]
fn a_shared_map_of_a_failed_recipe_is_listed_when_its_owner_is_not_exported() {
    // What is wrong: only the exported set's map, the owner's too, the size of the exported set's map, or the packing.
    for case in ["broken", "both broken", "size", "pack"] {
        let d = tempfile::tempdir().unwrap();
        let t = d.path().join("in/textures");
        for f in ["a/rock.png", "b/boomstone.png"] {
            png(&t.join(f), 16, 16, [120, 90, 60, 255]);
        }
        for f in ["a/rock_ao.png", "a/rock_roughness.png"] {
            png(&t.join(f), 16, 16, GREY);
        }
        let h = if case == "size" { 8 } else { 16 };
        png(&t.join("b/boomstone_roughness.png"), 16, h, GREY);
        if case.ends_with("broken") {
            std::fs::write(t.join("b/boomstone_roughness.png"), b"no image").unwrap();
        }
        if case == "both broken" {
            std::fs::write(t.join("a/rock_roughness.png"), b"no image").unwrap();
        }
        let mut req = request(d.path());
        req.set_edits = vec![SetEdit::Share {
            file: "textures/a/rock_ao.png".into(),
            to: "textures/b/boomstone".into(),
        }];
        let boomstone = engine::sets::set_key(&d.path().join("out"), "textures/b/boomstone");
        req.write_only = Some([boomstone].into_iter().collect());
        let _hook = (case == "pack")
            .then(|| Hook::set("SDC_TEST_PANIC_ON_PLAN", "boomstone_rmaos.dds@load"));
        let s = run(req);
        assert_eq!(s.converted, 1);
        let mut want = if case.ends_with("broken") {
            vec![
                row(Failed, "boomstone_roughness.png", "boomstone_roughness.dds"),
                row(Recipe, "-", "boomstone_rmaos.dds"),
            ]
        } else {
            vec![row(
                Failed,
                "boomstone_roughness.png",
                "boomstone_rmaos.dds",
            )]
        };
        want.push(row(LeftOut, "rock_ao.png", "-"));
        assert_eq!(names(&s.unmade), want, "{case}");
    }
}

/// Sets an environment variable a test hook reads, until it is dropped.
struct Hook(&'static str);
impl Hook {
    fn set(var: &'static str, value: &str) -> Hook {
        std::env::set_var(var, value);
        Hook(var)
    }
}
impl Drop for Hook {
    fn drop(&mut self) {
        std::env::remove_var(self.0);
    }
}

/// An output that is current but was never checked is checked in place: a check that cannot finish is a failure, one
/// that finds a fault is a file that was made.
#[test]
fn a_check_in_place_that_fails_is_listed() {
    let d = tempfile::tempdir().unwrap();
    png(&d.path().join("in/textures/a/checkme.png"), 16, 16, GREY);
    let mut req = request(d.path());
    req.validate = false;
    assert_eq!(run(req.clone()).converted, 1);
    req.validate = true;
    let out = d.path().join("out");
    let manifest = engine::manifest::Manifest::at(&out).path().to_path_buf();
    let readonly = |on: bool| {
        let mut p = std::fs::metadata(&manifest).unwrap().permissions();
        p.set_readonly(on);
        std::fs::set_permissions(&manifest, p).unwrap();
    };
    readonly(true);
    let s = run(req.clone());
    readonly(false);
    let dds = out.join("textures/a/checkme.dds");
    assert!(dds.exists());
    assert_eq!(s.unmade.len(), 1, "{:#?}", s.unmade);
    let u = &s.unmade[0];
    assert_eq!((u.why, u.output.as_ref()), (Failed, Some(&dds)));
    assert!(u.reason.starts_with("Validate: manifest "), "{u:?}");

    let _hook = Hook::set("SDC_TEST_FAIL_VALIDATION", "checkme");
    let s = run(req.clone());
    assert_eq!((s.checked, s.checked_failed), (1, 1));
    assert_eq!(s.unmade, []);
    req.on_existing = OnExisting::Overwrite;
    let s = run(req);
    assert_eq!((s.converted, s.validation_failed), (1, 1));
    assert_eq!(s.unmade, []);
}

/// A cancel while the files load: the packed output is listed, and each map is either in `cancelled` or in the list.
#[test]
fn a_cancelled_plan_lists_the_recipe() {
    let _hook = Hook::set("SDC_TEST_CANCEL_ON", "stopme_roughness.png");
    let d = tempfile::tempdir().unwrap();
    pbr_set(&d.path().join(A), "stopme");
    let s = run_listed(plan(request(d.path()))).unwrap();
    let list = names(&s.unmade);
    let recipes: Vec<_> = s.unmade.iter().filter(|u| u.why == Recipe).collect();
    assert_eq!(recipes.len(), 1, "{list:#?}");
    assert_eq!(recipes[0].reason, "cancelled");
    for m in ["ao", "metallic", "roughness"] {
        let f = format!("stopme_{m}.png");
        let listed = list.iter().filter(|r| r.1 == f).count();
        let cancelled = s.cancelled.iter().filter(|p| p.ends_with(&f)).count();
        assert_eq!(listed + cancelled, 1, "{f} {list:#?} {:?}", s.cancelled);
    }
}

/// A cancel after the files loaded and before the recipes are assembled.
#[test]
fn a_cancelled_assembly_lists_the_recipe() {
    struct CancelOnDecode(CancelToken);
    impl EventSink for CancelOnDecode {
        fn emit(&self, ev: &EngineEvent) {
            if matches!(&ev.kind, EventKind::Warning(w) if w.code == Code::InDecode) {
                self.0.cancel();
            }
        }
    }
    let d = tempfile::tempdir().unwrap();
    pbr_set(&d.path().join(A), "iron");
    let bad = d.path().join("in/textures/b/bad.png");
    std::fs::create_dir_all(bad.parent().unwrap()).unwrap();
    std::fs::write(bad, b"no image").unwrap();
    let cancel = CancelToken::default();
    let rep = Reporter::new(Arc::new(CancelOnDecode(cancel.clone())), "b");
    let engine = Engine::new().unwrap();
    let p = engine.plan(request(d.path()), &rep, &cancel).unwrap();
    let s = engine.run_listed(p, &rep, &cancel).unwrap();
    assert_eq!(
        names(&s.unmade),
        [
            row(Failed, "bad.png", "bad.dds"),
            row(Recipe, "-", "iron_rmaos.dds"),
            row(LeftOut, "iron_ao.png", "-"),
            row(LeftOut, "iron_metallic.png", "-"),
        ]
    );
    let cancelled: Vec<_> = (s.cancelled.iter())
        .map(|p| p.file_name().unwrap().to_string_lossy())
        .collect();
    assert_eq!(cancelled, ["iron.png", "iron_n.png", "iron_roughness.png"]);
}

fn steel_and_cup(m: &Path) {
    also_support::steel(m);
    also_support::cup(m);
}

#[test]
fn a_stopped_phase_lists_its_files() {
    // The folder that cannot be written or read, the phase it stops and what that phase was to write.
    type Break = fn(&Path);
    let cases: [(Break, Phase, &[&str]); 4] = [
        (
            |loc| std::fs::write(loc.join("Mod PBR"), b"").unwrap(),
            Phase::Pbr,
            &[
                "cup.dds",
                "cup_n.dds",
                "steel.dds",
                "steel_n.dds",
                "steel_rmaos.dds",
            ],
        ),
        (
            |loc| std::fs::create_dir_all(loc.join("Mod Vanilla/_sdc/manifest.jsonl")).unwrap(),
            Phase::Vanilla,
            &["cup.dds", "cup_n.dds", "steel.dds", "steel_n.dds"],
        ),
        // The two copies fail on their own before the run stops.
        (
            |loc| std::fs::write(loc.join("Mod Vanilla"), b"").unwrap(),
            Phase::Vanilla,
            &["steel.dds", "steel_n.dds"],
        ),
        (
            |loc| std::fs::write(loc.join("Mod CM"), b"").unwrap(),
            Phase::Cm,
            &["steel_m.dds"],
        ),
    ];
    for (i, (break_it, phase, due)) in cases.into_iter().enumerate() {
        let (_d, m, loc) = project(steel_and_cup);
        break_it(&loc);
        let s = also(also_support::request(&m, &loc), &spec(&loc, BOTH))
            .0
            .unwrap();
        assert_eq!(s.error.as_ref().map(|e| e.0), Some(phase), "case {i}");
        assert!(s.unmade.iter().all(|u| u.why == NotRun), "{:#?}", s.unmade);
        let mut outputs: Vec<String> = names(&s.unmade).into_iter().map(|r| r.2).collect();
        outputs.sort();
        assert_eq!(outputs, due, "case {i}");
        let before: Vec<_> = names(&s.combined().unmade);
        if i == 2 {
            let copies = [
                row(Failed, "cup.png", "cup.dds"),
                row(Failed, "cup_n.png", "cup_n.dds"),
            ];
            assert_eq!(before, copies);
        } else {
            assert_eq!(before, [], "case {i}");
        }
    }
}

/// Removes the next of `0` at the end of each phase.
struct RemoveAfterPhase(std::sync::Mutex<Vec<PathBuf>>);

impl EventSink for RemoveAfterPhase {
    fn emit(&self, ev: &EngineEvent) {
        if matches!(ev.kind, EventKind::BatchDone { .. }) {
            if let Some(gone) = self.0.lock().unwrap().pop() {
                std::fs::remove_dir_all(gone).unwrap();
            }
        }
    }
}

/// Each phase looks for the files again. The first that can't read an entry lists it, and the later ones don't.
#[test]
fn an_entry_a_later_folder_cannot_read_is_listed_once() {
    let (d, m, loc) = project(steel_and_cup);
    let target = |name: &str| d.path().join(name);
    for name in ["gone1", "gone2", "gone3"] {
        png(&target(name).join("wall.png"), 16, 16, GREY);
        if !linked(&m.join("textures").join(name), &target(name)) {
            eprintln!("skipped: no junction here");
            return;
        }
    }
    std::fs::remove_dir_all(target("gone1")).unwrap();
    let s = also_support::also_with(
        also_support::request(&m, &loc),
        &spec(&loc, BOTH),
        Arc::new(RemoveAfterPhase(
            vec![target("gone3"), target("gone2")].into(),
        )),
        &CancelToken::default(),
    )
    .unwrap();
    let listed: Vec<(Phase, &str)> = (s.phases.iter())
        .flat_map(|(p, sum)| sum.unmade.iter().map(|u| (*p, u.reason.as_str())))
        .collect();
    assert_eq!(listed.len(), 3, "{listed:#?}");
    let folders = [
        (Phase::Pbr, "gone1"),
        (Phase::Vanilla, "gone2"),
        (Phase::Cm, "gone3"),
    ];
    for ((phase, reason), (p, name)) in listed.into_iter().zip(folders) {
        let entry = format!("{}: ", m.join("textures").join(name).display());
        assert!(
            phase == p && reason.starts_with(&entry),
            "{phase:?} {reason}"
        );
    }
    // As after a plain export: the text alone says it.
    assert_eq!(s.exit_code(), 0);
}

/// Each phase lists the outputs it was to write and did not; an input that no folder uses is named once, by the first.
#[test]
fn an_also_export_lists_each_file_once() {
    let broken = |m: &Path| {
        steel_and_cup(m);
        let a = m.join("textures/pbr/arm");
        pbr_set(&a, "iron");
        std::fs::write(a.join("iron_metallic.png"), b"no image").unwrap();
        // A plain set: cs packs its height into a `_p`, vanilla into a complex `_m`.
        also_support::plate(m);
        std::fs::write(m.join("textures/clutter/plate_height.png"), b"no image").unwrap();
        pbr_set(&a, "zinc");
        png(&a.join("zinc_metallic.png"), 16, 8, GREY);
        // Its albedo has other proportions than its `_rmaos`: only the derived files are refused.
        png(&a.join("lead.png"), 16, 8, GREY);
        png(&a.join("lead_n.png"), 16, 16, [128, 128, 255, 255]);
        png(&a.join("lead_rmaos.png"), 16, 16, [128, 255, 200, 255]);
        std::fs::write(m.join("textures/clutter/old.dds"), b"no dds").unwrap();
    };
    let (_d, m, loc) = project(broken);
    let s = also(also_support::request(&m, &loc), &spec(&loc, BOTH))
        .0
        .unwrap();
    assert_eq!(s.unmade, []);
    let list = |p: Phase| names(&s.phases.iter().find(|(q, _)| *q == p).unwrap().1.unmade);
    assert_eq!(
        list(Phase::Pbr),
        [
            row(Failed, "iron_metallic.png", "iron_metallic.dds"),
            row(Failed, "plate_height.png", "plate_height.dds"),
            row(Failed, "zinc_roughness.png", "zinc_rmaos.dds"),
            row(Recipe, "-", "iron_rmaos.dds"),
            row(Recipe, "-", "plate_p.dds"),
            row(LeftOut, "iron_ao.png", "-"),
            row(LeftOut, "iron_roughness.png", "-"),
            row(LeftOut, "old.dds", "-"),
            row(LeftOut, "zinc_ao.png", "-"),
            row(LeftOut, "zinc_metallic.png", "-"),
        ]
    );
    assert_eq!(
        list(Phase::Vanilla),
        [
            row(Failed, "iron_metallic.png", "iron_metallic.dds"),
            row(Failed, "lead.png", "lead.dds"),
            row(Failed, "plate_height.png", "plate_height.dds"),
            // No `iron_m.dds`: a PBR set never packs an environment mask here.
            row(Recipe, "-", "plate_m.dds"),
        ]
    );
    assert_eq!(list(Phase::Cm), [row(Failed, "lead.png", "lead_m.dds")]);
}

/// A map that one folder leaves out and another uses is made: the PBR folder packs the height and holds the glow map,
/// Vanilla's diffuse reads the curves. The same when every output is up to date.
#[test]
fn a_clean_also_export_lists_nothing() {
    for targets in [&[AlsoTarget::Vanilla][..], BOTH] {
        for curves in [false, true] {
            let (_d, m, loc) = project(|m| {
                steel_and_cup(m);
                let a = m.join("textures/pbr/arm");
                pbr_set(&a, "iron");
                png(&a.join("iron_height.png"), 16, 16, GREY);
                png(&a.join("steel_g.png"), 16, 16, GREY);
                if curves {
                    png(&a.join("iron_curves.png"), 16, 16, GREY);
                }
            });
            for rerun in [false, true] {
                let s = also(also_support::request(&m, &loc), &spec(&loc, targets))
                    .0
                    .unwrap();
                assert_eq!((s.phases.len(), s.exit_code()), (1 + targets.len(), 0));
                assert_eq!(s.combined().converted == 0, rerun);
                assert!(s.combined().skipped > 0, "a member some folder leaves out");
                assert_eq!(names(&s.combined().unmade), [], "{targets:?} {curves}");
                // The curves are the one map the PBR folder cannot tell is used later, so only they cost a row.
                for (phase, sum) in &s.phases {
                    let row = curves && *phase == Phase::Pbr;
                    assert_eq!(sum.unmade.capacity() > 0, row, "{phase:?}");
                }
            }
        }
    }
}

/// Final review TA12: the refused output's event is keyed by its member's own path; the list says where it was to go.
#[test]
fn a_path_conflict_names_the_real_destination() {
    let (_d, m, loc) = project(|m| {
        let t = m.join("textures");
        png(&t.join("pbr/a.png"), 16, 16, [200, 200, 200, 255]);
        png(&t.join("pbr/a_n.png"), 16, 16, [128, 128, 255, 255]);
        png(&t.join("pbr/a_rmaos.png"), 16, 16, [128, 0, 255, 255]);
        png(&t.join("a.png"), 16, 16, [50, 60, 70, 255]);
    });
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    let (s, events) = also(also_support::request(&m, &loc), &sp);
    let list = s.unwrap().combined().unmade;
    assert_eq!(list.len(), 1, "{list:#?}");
    let due = loc.join("Mod Vanilla").join("textures").join("a.dds");
    assert_eq!(list[0].why, Failed);
    assert_eq!(list[0].input, Some(m.join("textures/pbr/a.png")));
    // As text too: the event's data has the other separator.
    assert_eq!(
        list[0].output.as_ref().unwrap().as_os_str(),
        due.as_os_str()
    );
    let keys: Vec<_> = (events.iter())
        .filter(|e| matches!(e.kind, EventKind::FileFailed { .. }))
        .map(|e| e.job.as_deref().unwrap())
        .collect();
    assert_eq!(keys, ["Mod Vanilla/textures/pbr/a.dds"]);
}

/// A PBR set with no file left has no member to know it by, and still packs nothing in the Vanilla folder.
#[test]
fn a_wholly_broken_pbr_set_owes_no_vanilla_recipe() {
    let (_d, m, loc) = project(|m| {
        also_support::cup(m);
        let a = m.join("textures/pbr/arm");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::write(a.join("iron_metallic.png"), b"no image").unwrap();
    });
    let s = also(also_support::request(&m, &loc), &spec(&loc, BOTH))
        .0
        .unwrap();
    let failed = row(Failed, "iron_metallic.png", "iron_metallic.dds");
    let list = |i: usize| names(&s.phases[i].1.unmade);
    assert_eq!(
        list(0),
        [failed.clone(), row(Recipe, "-", "iron_rmaos.dds")]
    );
    assert_eq!(list(1), [failed]);
}

/// Overwrites `file` when the `at`-th folder is done (its `batch_done`), so a later folder is the first to fail on it.
struct BreakAfter {
    file: PathBuf,
    at: usize,
    done: std::sync::atomic::AtomicUsize,
}

impl EventSink for BreakAfter {
    fn emit(&self, ev: &EngineEvent) {
        let done = &self.done;
        if matches!(ev.kind, EventKind::BatchDone { .. })
            && done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1 == self.at
        {
            std::fs::write(&self.file, b"no image").unwrap();
        }
    }
}

/// A map that breaks after the PBR folder is done keeps its set out of the later folders. Their lists name the map; the
/// note names the set whose files they lack.
#[test]
fn a_set_lost_in_a_later_folder_has_a_note() {
    // The map, the folder after which it breaks, the set, and the exports the note names.
    let cases: [(&str, usize, &str, &[&str]); 3] = [
        ("steel_rmaos.png", 1, "steel", &["Vanilla", "CM"]),
        ("steel_rmaos.png", 2, "steel", &["CM"]),
        // The set's only file: nothing else of it is in the folder's plan.
        ("lone.png", 1, "lone", &["Vanilla", "CM"]),
    ];
    for (file, at, set, exports) in cases {
        for in_run in [true, false] {
            let (_d, m, loc) = project(|m| {
                steel_and_cup(m);
                png(&m.join("textures/pbr/arm/lone.png"), 16, 16, GREY);
            });
            let mut req = also_support::request(&m, &loc);
            if !in_run {
                let cup = engine::sets::set_key(&loc, "textures/clutter/cup");
                req.write_only = Some([cup].into_iter().collect());
            }
            let sink = BreakAfter {
                file: m.join("textures/pbr/arm").join(file),
                at,
                done: Default::default(),
            };
            let s = also_support::also_with(
                req,
                &spec(&loc, BOTH),
                Arc::new(sink),
                &CancelToken::default(),
            )
            .unwrap();
            let note = |export: &&str| SetNote {
                id: format!("textures/pbr/arm/{set}"),
                why: format!("not derived: 1 map failed in the {export} export"),
            };
            // Note HF9: nothing is said of a set outside the run.
            let want: Vec<_> = exports.iter().filter(|_| in_run).map(note).collect();
            assert_eq!(s.sets, want, "{file} after {at}");
            let failed = names(&s.combined().unmade);
            let row = row(Failed, file, &file.replace(".png", ".dds"));
            assert_eq!(failed, vec![row; want.len()], "{file} after {at}");
        }
    }
}

/// `--on-existing skip` keeps the copied vanilla files too, each named once.
#[test]
fn a_kept_vanilla_copy_is_listed() {
    let (_d, m, loc) = project(also_support::cup);
    let mut req = also_support::request(&m, &loc);
    let sp = spec(&loc, &[AlsoTarget::Vanilla]);
    assert_eq!(also(req.clone(), &sp).0.unwrap().copied, 2);
    req.on_existing = OnExisting::Skip;
    let s = also(req, &sp).0.unwrap();
    for (phase, sum) in &s.phases {
        let want = [
            row(LeftOut, "cup.png", "cup.dds"),
            row(LeftOut, "cup_n.png", "cup_n.dds"),
        ];
        assert_eq!(names(&sum.unmade), want, "{phase:?}");
    }
}

#[test]
fn nothing_is_listed_when_all_is_made() {
    let d = tempfile::tempdir().unwrap();
    pbr_set(&d.path().join(A), "iron");
    for converted in [3, 0] {
        let s = run(request(d.path()));
        assert_eq!((s.converted, s.unmade.capacity()), (converted, 0));
    }
    let mut s = BatchSummary::default();
    let entry = Unmade {
        why: NotRun,
        input: None,
        output: None,
        code: None,
        reason: String::new(),
    };
    s.unmade.push(entry);
    let json = serde_json::to_value(&s).unwrap();
    assert!(json.get("unmade").is_none(), "{json}");
}
