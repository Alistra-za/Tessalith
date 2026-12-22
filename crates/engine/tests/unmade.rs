//! Note PT: `BatchSummary::unmade`, `Stopped::unmade` and `AlsoSummary::unmade` name each input and output that was not
//! made, once, and nothing that was made.
mod also_support;
use also_support::{also, png, project, spec, BOTH};
use engine::also::Phase;
use engine::api::*;
use engine::codes::Code;
use engine::config::Target;
use engine::events::{EngineEvent, EventKind, EventSink, NullSink, Reporter};
use engine::overrides::parse_set;
use engine::policy::AcceptSuggestions;
use engine::sets::OutputKey;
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
/// not listed, although the event stream also ends it as not converted.
#[test]
fn a_prepacked_source_that_is_converted_is_not_listed() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join(A);
    png(&a.join("iron.png"), 16, 16, [120, 90, 60, 255]);
    png(&a.join("iron_n.png"), 16, 16, [128, 128, 255, 255]);
    // A white B holds no AO: the generated one fills it.
    png(&a.join("iron_rmaos.png"), 16, 16, [128, 0, 255, 90]);
    std::fs::write(a.join("iron_ao_generated.png"), b"no image").unwrap();
    let p = plan(request(d.path()));
    assert!(
        p.skipped.iter().any(|s| s.path.ends_with("iron_rmaos.png")),
        "the fixture must read the pre-packed file as a source"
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

#[test]
fn unreadable_entries_are_listed() {
    let d = tempfile::tempdir().unwrap();
    png(&d.path().join("in/textures/a/wall.png"), 16, 16, GREY);
    let gone = d.path().join("gone");
    std::fs::create_dir_all(&gone).unwrap();
    let links: Vec<PathBuf> = (0..4)
        .map(|i| d.path().join("in").join(format!("link{i}")))
        .collect();
    for l in &links {
        #[cfg(windows)]
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(l)
            .arg(&gone)
            .output()
            .is_ok_and(|o| o.status.success());
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&gone, l).is_ok();
        if !made {
            eprintln!("skipped: no junction here");
            return;
        }
    }
    std::fs::remove_dir(&gone).unwrap();
    let s = run(request(d.path()));
    assert_eq!(names(&s.unmade), vec![row(Unreadable, "-", "-"); 4]);
    for l in &links {
        let want = format!("{}: ", l.display());
        let hits = s.unmade.iter().filter(|u| u.reason.starts_with(&want));
        assert_eq!(hits.count(), 1, "{want} {:#?}", s.unmade);
    }
}

/// Each kind of skip and of failure a run can meet, beside a file that is made.
#[test]
fn a_mixed_run_lists_each_file_once() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join("in/textures/a");
    for f in [
        "good", "kept", "blocked", "folder", "foreign", "odd_bump", "bad",
    ] {
        png(&a.join(format!("{f}.png")), 16, 16, GREY);
    }
    png(&a.join("twin.png"), 16, 16, GREY);
    png(&a.join("twin.tga"), 16, 16, GREY);
    png(&a.join("lone_ao.png"), 16, 16, GREY);
    std::fs::write(a.join("old.dds"), b"no dds").unwrap();
    let out = d.path().join("out/textures/a");
    std::fs::create_dir_all(&out).unwrap();
    // A folder at the output fails the write.
    std::fs::create_dir_all(out.join("folder.dds")).unwrap();
    std::fs::write(out.join("foreign.dds"), b"mine").unwrap();
    let mut req = request(d.path());
    req.overrides = [
        "file:**/blocked.png.format=bc5",
        "file:**/bad.png.alpha.threshold=0",
        "file:**/lone_ao.png.packing.enabled=false",
    ]
    .map(|s| parse_set(s).unwrap())
    .to_vec();
    let s = run(req.clone());
    let left = names(&s.unmade);
    let listed = |n: &str| left.iter().filter(|r| r.1 == n).count();
    for n in ["good.png", "kept.png", "foreign.png"] {
        assert_eq!(listed(n), 0, "{n} {left:#?}");
    }
    for want in [
        row(Failed, "folder.png", "folder.dds"),
        row(Failed, "bad.png", "bad.dds"),
        row(NotConverted, "odd_bump.png", "odd_bump.dds"),
        row(NotConverted, "twin.png", "twin.dds"),
        row(NotConverted, "twin.tga", "twin.dds"),
        row(LeftOut, "old.dds", "-"),
    ] {
        assert_eq!(left.iter().filter(|r| **r == want).count(), 1, "{want:?}");
        assert_eq!(listed(&want.1), 1, "{want:?} {left:#?}");
    }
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

/// A cancel while the files load: the packed output is listed, and each map is either in `cancelled` or in the list.
#[test]
fn a_cancelled_plan_lists_the_recipe() {
    struct Hook;
    impl Drop for Hook {
        fn drop(&mut self) {
            std::env::remove_var("SDC_TEST_CANCEL_ON");
        }
    }
    let _hook = Hook;
    std::env::set_var("SDC_TEST_CANCEL_ON", "stopme_roughness.png");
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

/// Each phase lists the outputs its own folder lacks; an input that nothing uses is named once in the whole export.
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
        // No vanilla or complex map uses a glow map.
        png(&a.join("steel_g.png"), 16, 16, GREY);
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
            row(LeftOut, "iron.png", "-"),
            row(LeftOut, "iron_n.png", "-"),
            row(LeftOut, "steel_g.png", "-"),
            row(LeftOut, "zinc.png", "-"),
            row(LeftOut, "zinc_n.png", "-"),
        ]
    );
    assert_eq!(list(Phase::Cm), [row(Failed, "lead.png", "lead_m.dds")]);
}

/// A map that one folder leaves out and another uses is made: Vanilla's diffuse reads the curves, CM's `_m` the height.
#[test]
fn a_clean_also_export_lists_nothing() {
    let (_d, m, loc) = project(|m| {
        steel_and_cup(m);
        let a = m.join("textures/pbr/arm");
        pbr_set(&a, "iron");
        png(&a.join("iron_height.png"), 16, 16, GREY);
        png(&a.join("iron_curves.png"), 16, 16, GREY);
    });
    for _ in 0..2 {
        let s = also(also_support::request(&m, &loc), &spec(&loc, BOTH))
            .0
            .unwrap();
        assert_eq!((s.phases.len(), s.exit_code()), (3, 0));
        assert!(s.combined().skipped > 0, "a member some folder leaves out");
        assert_eq!(names(&s.combined().unmade), []);
    }
}

/// `--on-existing skip` keeps the copied vanilla files too, each named once.
#[test]
fn a_kept_vanilla_copy_is_listed() {
    let (_d, m, loc) = project(also_support::cup);
    let mut req = also_support::request(&m, &loc);
    let sp = spec(&loc, &[engine::presets::AlsoTarget::Vanilla]);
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
