//! Note PX: `sdc export` from its request to its result. Every test runs the whole command and looks at the disk too.
use crate::command_check::{dir_link, disk, lost_hair, project, protect, saved, small};
use crate::file_outcomes::{Case, CASES};
use crate::support;
use engine::also::Phase;
use engine::api::{BatchSummary, CancelToken};
use engine::command_wire::{
    EntryPreview, ExportRequest, ExportResult, FromProgram, PlannedFile, RunPhase, RunTotals,
};
use engine::events::{EngineEvent, EventKind};
use engine::inventory::OutputState;
use engine::manifest::{output_key, Manifest};
use engine::outcome::{FileKind, FileOutcome, FileState};
use engine::presets::AlsoTarget;
use engine::publish::sha256_hex;
use sdc_gui::model::command::{export, nothing_yet};
use sdc_gui::model::cs_pbr::Statics;
use sdc_gui::model::history::record_key;
use sdc_gui::model::set_groups::GroupTarget;
use sdc_gui::model::sets::member_game_path;
use sdc_gui::model::AppModel;
use sdc_gui::sets_doc::SlotSource;
use sdc_gui::settings::GuiSettings;
use serde_json::json;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use support::idle_long;

pub(crate) fn request(root: &Path) -> ExportRequest {
    ExportRequest {
        folder: root.to_path_buf(),
        out: None,
        dry_run: false,
        accept_questions: false,
        overwrite_foreign: false,
        ev: false,
        files: vec![],
        manual: None,
        save: false,
        flags: Default::default(),
        settings: Default::default(),
    }
}

fn model() -> AppModel {
    AppModel::new(GuiSettings::default(), None, support::session())
}

/// `req` run to its end; `on` sees each message first.
fn told(req: &ExportRequest, on: &mut dyn FnMut(&FromProgram)) -> ExportResult {
    export(&mut model(), req, CancelToken::default(), &mut |said| {
        on(&said)
    })
}

pub(crate) fn run(req: &ExportRequest) -> ExportResult {
    told(req, &mut |_| {})
}

/// Runs `req`; `at` runs between the check and the start of each attempt, with the attempt's number from 1. Also the number
/// of attempts.
fn at_the_start(req: &ExportRequest, mut at: impl FnMut(usize)) -> (ExportResult, usize) {
    let (mut attempts, mut last) = (0, None);
    let r = told(req, &mut |said| {
        if let FromProgram::Progress { phase, .. } = said {
            if last.replace(*phase) == Some(RunPhase::Checking) && *phase == RunPhase::Converting {
                attempts += 1;
                at(attempts);
            }
        }
    });
    (r, attempts)
}

/// The DDS, JSON and copied files under `out`, without Tessalith's own `_sdc` folders.
fn made(out: &Path) -> BTreeSet<PathBuf> {
    let all = walkdir::WalkDir::new(out)
        .into_iter()
        .filter_map(Result::ok);
    let files = all
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path());
    let own = |p: &PathBuf| p.iter().any(|part| part == "_sdc");
    files.filter(|p| !own(p)).collect()
}

/// The files `r` lists, each once, and with one of `states`.
#[track_caller]
fn listed(r: &ExportResult, states: &[FileState]) -> BTreeSet<PathBuf> {
    let wrong: Vec<_> = (r.files.iter())
        .filter(|f| !states.contains(&f.state))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    let all: BTreeSet<PathBuf> = r
        .files
        .iter()
        .map(|f| f.path.components().collect())
        .collect();
    assert_eq!(all.len(), r.files.len(), "a file twice: {:#?}", r.files);
    all
}

const NEW: &[FileState] = &[FileState::Written, FileState::Created];

// A foreign edit that is still readable as JSON. A malformed recorded reader can stop
// the command before it gets to the overwrite decision (TR1).
const FOREIGN: &[u8] = br#"{"mine":true}"#;

/// One PBR set with its PGPatcher JSON, a plain and a complex material set: nothing to answer.
pub(crate) fn clean(d: &Path) -> PathBuf {
    saved(crate::also_export::project(d))
}

/// `clean` that also writes a Vanilla and a complex material folder.
fn also(d: &Path) -> PathBuf {
    let mut m = crate::also_export::project(d);
    m.set_also_tick(AlsoTarget::Vanilla, true);
    m.set_also_tick(AlsoTarget::Cm, true);
    saved(m)
}

/// The saved project of a case, and the path of its file.
fn case(c: &Case, d: &Path) -> (PathBuf, PathBuf) {
    let mut m = (c.open)(d);
    if c.kind == FileKind::CsPbr {
        // Without a scan the entry can't say which objects it is for.
        m.set_cs_statics(c.set.unwrap(), Statics::Always);
    }
    let path = (c.path)(&m);
    (saved(m), path)
}

/// Catches a run without files that ends well.
#[test]
fn a_missing_folder_exits_2() {
    let d = tempfile::tempdir().unwrap();
    let gone = d.path().join("gone");
    for dry_run in [false, true] {
        let r = run(&ExportRequest {
            dry_run,
            ..request(&gone)
        });
        assert_eq!((r.exit_code, &r.run), (2, &RunTotals::None));
        assert!(r.message.unwrap().contains(&gone.display().to_string()));
    }
    assert!(!gone.exists());
}

/// The PGPatcher entry for `match1` as it was written below `out`, and the folder its paths are in.
#[track_caller]
fn written_entry(out: &Path, match1: &str) -> (PathBuf, serde_json::Value) {
    let files = made(out);
    let json = files
        .iter()
        .find(|p| p.iter().any(|part| part == "PBRNIFPatcher"));
    let json = json.unwrap_or_else(|| panic!("no PGPatcher JSON: {files:#?}"));
    let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(json).unwrap()).unwrap();
    let all = doc.get("entries").unwrap_or(&doc).as_array().unwrap();
    let entry = all.iter().find(|e| e["match1"] == match1);
    let entry = entry.unwrap_or_else(|| panic!("no entry {match1} in {doc:#}"));
    (json.ancestors().nth(2).unwrap().into(), entry.clone())
}

fn dry(req: &ExportRequest) -> ExportResult {
    run(&ExportRequest {
        dry_run: true,
        ..req.clone()
    })
}

#[test]
fn dry_run_lists_each_removed_hair_json_once_without_a_dds() {
    use sdc_gui::model::command::inventory::inspect;
    let sigmas = ["σ_n.json", "ς_n.json"];
    for (names, link) in [
        (["x_n.json", "X_n.json"], false),
        (sigmas, false),
        (sigmas, true),
    ] {
        let d = tempfile::tempdir().unwrap();
        let Some((m, [a, b], separate)) =
            crate::hair_json::removed_normal_records(d.path(), names, link)
        else {
            eprintln!("skipped: this volume folds the two sigmas into one file");
            continue;
        };
        let root = saved(m);
        let before = disk(d.path());
        let seen = inspect(
            &crate::command_check::headless(&root, None),
            &CancelToken::default(),
        )
        .unwrap();
        let said = dry(&request(&root));
        assert_eq!(disk(d.path()), before);
        let mut found: Vec<_> = seen
            .json
            .iter()
            .filter(|f| f.kind == FileKind::Hair)
            .map(|f| &f.path)
            .collect();
        if separate {
            let mut expected = [&a, &b];
            expected.sort();
            found.sort();
            assert_eq!(found, expected);
            // Both real entries must reach the export's check for paths that fold together.
            assert!(
                said.blocks
                    .iter()
                    .any(|b| b.text.contains("is one path for")),
                "{said:#?}"
            );
        } else {
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(found[0] == &a || found[0] == &b);
            assert!(said.blocks.is_empty(), "{said:#?}");
            let planned: Vec<_> = said
                .planned
                .iter()
                .filter(|f| f.kind == FileKind::Hair)
                .collect();
            assert_eq!(planned.len(), 1, "{said:#?}");
            assert_eq!(&planned[0].output, found[0]);
            assert!(
                matches!(planned[0].state, OutputState::NotMade { failed: true, .. }),
                "{planned:?}"
            );
        }
    }
}

/// The folder of an Also export that `path` is in, by its name; `Pbr` for a plain export.
fn phase_of(path: &Path) -> Phase {
    let is = |name: &str| (path.iter()).any(|part| part.to_string_lossy().ends_with(name));
    match (is(" Vanilla"), is(" CM")) {
        (true, _) => Phase::Vanilla,
        (_, true) => Phase::Cm,
        _ => Phase::Pbr,
    }
}

/// What a dry run of `req` says of each file, and its exit code. The run that follows makes of every file what was said, or
/// decides on one that was left to it; it makes no other one and has the same exit code. The dry run leaves `dir` as it is.
#[track_caller]
fn foretold(dir: &Path, req: &ExportRequest) -> (BTreeMap<PathBuf, OutputState>, i32) {
    if let Some(out) = &req.out {
        crate::command_status::give_folder(&req.folder, out);
    }
    let before = disk(dir);
    crate::command_status::agree(&req.folder);
    let said = dry(req);
    assert_eq!(disk(dir), before, "the dry run changed the disk");
    assert_eq!((&said.run, said.files.len()), (&RunTotals::None, 0));
    let r = run(req);
    assert_ne!(r.run, RunTotals::None, "guard: it ran: {r:#?}");
    let whole = |p: &Path| p.components().collect::<PathBuf>();
    let did: BTreeMap<_, _> = r.files.iter().map(|f| (whole(&f.path), f)).collect();
    let mut plan = BTreeMap::new();
    let mut wrong = vec![];
    for f in &said.planned {
        let path = whole(&f.output);
        assert!(path.starts_with(whole(&f.root)), "{f:?}");
        let own = did.get(&path);
        use FileState::*;
        let state = own.map(|f| f.state);
        let there = before.contains_key(&path);
        let same = match &f.state {
            // Every project here has a file, or a text for one, wherever the plan leaves the run to decide.
            OutputState::DecidedByRun(_) => {
                matches!(
                    state,
                    Some(Written | Created | Replaced | FileState::Current)
                )
            }
            OutputState::WillWrite { exists: false } => {
                !there && matches!(state, Some(Written | Created))
            }
            OutputState::WillWrite { exists: true } => {
                there && matches!(state, Some(Written | Replaced))
            }
            OutputState::Current => state == Some(FileState::Current),
            OutputState::Kept(why) => {
                state == Some(FileState::Kept) && own.unwrap().why.as_ref() == Some(why)
            }
            OutputState::Failed(why) => {
                matches!(state, Some(FileState::Kept | FileState::Failed))
                    && own.unwrap().why.as_ref() == Some(why)
            }
            OutputState::NotMade { failed, .. } => {
                state == failed.then_some(FileState::Failed) && (f.kind != FileKind::Dds || !there)
            }
            OutputState::Duplicate(_) => false,
        };
        let same_set = own.is_none_or(|o| (o.kind, &o.set) == (f.kind, &f.set));
        if !same || !same_set || f.phase != phase_of(&path) {
            wrong.push((f, own));
        }
        assert!(plan.insert(path, f.state.clone()).is_none(), "twice: {f:?}");
    }
    let unknown: Vec<_> = did.keys().filter(|p| !plan.contains_key(*p)).collect();
    assert!(
        wrong.is_empty() && unknown.is_empty(),
        "{wrong:#?} {unknown:#?}"
    );
    assert_eq!(said.exit_code, r.exit_code, "{said:#?} {r:#?}");
    (plan, said.exit_code)
}

const MADE: OutputState = OutputState::WillWrite { exists: false };
const REPLACED: OutputState = OutputState::WillWrite { exists: true };

/// The state of the one file of `plan` that ends with `name`.
#[track_caller]
fn of(plan: &BTreeMap<PathBuf, OutputState>, name: &str) -> OutputState {
    let all: Vec<_> = plan.iter().filter(|(p, _)| p.ends_with(name)).collect();
    assert_eq!(all.len(), 1, "{name}: {plan:#?}");
    all[0].1.clone()
}

/// Each kind of JSON file and the copy: made, up to date, with a changed setting, edited by hand, and the edit overwritten.
/// Catches a plan that takes a file for due because its texture is, a text that is not compared with the file, and an
/// approval that the plan leaves out.
#[test]
fn the_plan_is_what_the_run_does() {
    use FileKind::{Copy, CsSkin, Hair};
    for c in CASES {
        let d = tempfile::tempdir().unwrap();
        let mut m = (c.open)(d.path());
        if c.kind == FileKind::CsPbr {
            m.set_cs_statics(c.set.unwrap(), Statics::Always);
        }
        let path: PathBuf = (c.path)(&m).components().collect();
        idle_long(&mut m);
        m.save().unwrap();
        let root = m.root.clone().unwrap();
        let req = ExportRequest {
            accept_questions: true,
            ..request(&root)
        };
        let own = |req: &ExportRequest| foretold(d.path(), req).0[&path].clone();
        let by_run = |state: &OutputState| matches!(state, OutputState::DecidedByRun(_));

        let first = own(&req);
        // Their text is made of the texture's bytes.
        match c.kind {
            CsSkin | Hair => assert!(by_run(&first), "{:?}: {first:?}", c.kind),
            _ => assert_eq!(first, MADE, "{:?}", c.kind),
        }
        let (plan, _) = foretold(d.path(), &req);
        let not_made = |s: &&OutputState| matches!(s, OutputState::NotMade { failed: false, .. });
        let rest: Vec<_> = plan.values().filter(|s| !not_made(s)).collect();
        assert!(
            rest.iter().all(|s| **s == OutputState::Current),
            "{plan:#?}"
        );

        (c.change)(&mut m);
        idle_long(&mut m);
        m.save().unwrap();
        let changed = own(&req);
        // The copied texture is written first, and the flow goes into the normal.
        match c.kind {
            Copy | Hair => assert!(by_run(&changed), "{:?}: {changed:?}", c.kind),
            _ => assert_eq!(changed, REPLACED, "{:?}", c.kind),
        }
        std::fs::write(&path, FOREIGN).unwrap();
        let edited = own(&req);
        assert!(
            matches!(edited, OutputState::Kept(_)),
            "{:?}: {edited:?}",
            c.kind
        );
        let foreign = ExportRequest {
            overwrite_foreign: true,
            ..req.clone()
        };
        assert_eq!(own(&foreign), REPLACED, "{:?}", c.kind);
    }
}

/// The three folders of an Also export: made, up to date, a changed source, and a file the user edited. Catches a file of the
/// second folder that is taken for one of the first.
#[test]
fn the_plan_is_what_the_run_does_in_every_folder() {
    let d = tempfile::tempdir().unwrap();
    let root = also(d.path());
    let (req, out) = (request(&root), d.path().join("out"));
    let (plan, code) = foretold(d.path(), &req);
    assert_eq!(code, 0);
    assert_eq!(plan.keys().cloned().collect::<BTreeSet<_>>(), made(&out));
    assert!(plan.values().all(|s| *s == MADE), "{plan:#?}");
    let (plan, code) = foretold(d.path(), &req);
    assert_eq!(code, 0);
    assert!(
        plan.values().all(|s| *s == OutputState::Current),
        "{plan:#?}"
    );

    let cup = "textures/clutter/cup_n.dds";
    support::flat_png(&root.join("textures/clutter"), "cup_n.png", [100, 140, 240]);
    let (plan, code) = foretold(d.path(), &req);
    assert_eq!(code, 0);
    assert_eq!(of(&plan, &format!("Mod PBR/{cup}")), REPLACED);
    let twin = of(&plan, &format!("Mod Vanilla/{cup}"));
    assert!(matches!(twin, OutputState::DecidedByRun(_)), "{twin:?}");

    std::fs::write(out.join("Mod PBR").join(cup), b"mine").unwrap();
    let (plan, code) = foretold(d.path(), &req);
    assert_eq!(code, 1);
    let own = of(&plan, &format!("Mod PBR/{cup}"));
    assert!(matches!(own, OutputState::Kept(_)), "{own:?}");
}

/// The one JSON file that an Also export writes in its Vanilla folder too. Catches a JSON file that is always said to be in
/// the PBR folder.
#[test]
fn the_plan_knows_the_folder_of_a_vanilla_profile() {
    use crate::xpmf_export::{opened_pbr_dir, PBR_ID};
    let d = tempfile::tempdir().unwrap();
    let mut m = opened_pbr_dir(d.path());
    let block = json!({"shelterFade": 40}).as_object().cloned();
    m.sets_doc.as_mut().unwrap().set_xpmf(PBR_ID, block);
    m.set_also_tick(AlsoTarget::Vanilla, true);
    let root = saved(m);
    let req = ExportRequest {
        accept_questions: true,
        ..request(&root)
    };
    let (plan, _) = foretold(d.path(), &req);
    let profiles = plan
        .iter()
        .filter(|(p, _)| p.ends_with("tessalith_rock01.json"));
    let phases: Vec<_> = profiles.map(|(p, s)| (phase_of(p), s)).collect();
    assert_eq!(phases, [(Phase::Pbr, &MADE), (Phase::Vanilla, &MADE)]);
}

/// Note RL: a PBR set without a diffuse, whose files and entry are under `textures\pbr`, and in the Vanilla folder where the
/// sources are. Its normal has a neighbour of nearly the same name (RL12), which keeps its own path. Catches a plan at the
/// sources' paths, or with both files at one.
#[test]
fn the_plan_has_the_pbr_paths_of_a_set_without_a_diffuse() {
    use crate::pbr_folder::{gate, GATE, NEW as PBR, OLD};
    use engine::config::{GreenConvention, Subtype};
    use sdc_gui::model::Answer;
    for also in [false, true] {
        let d = tempfile::tempdir().unwrap();
        support::flat(&d.path().join(format!("{GATE}_n.png.png")));
        let mut m = gate(d.path(), "");
        let other = format!("{GATE}_n.png.png");
        m.decide(&other, Answer::Subtype(Subtype::Normal));
        m.decide(&other, Answer::Green(GreenConvention::Directx));
        m.set_also_tick(AlsoTarget::Vanilla, also);
        let root = saved(m);
        let req = ExportRequest {
            out: Some(d.path().join("export")),
            accept_questions: true,
            ..request(&root)
        };
        let entries = dry(&req).entries;
        let (plan, _) = foretold(d.path(), &req);
        let other = format!("{GATE}_n.png.dds");
        let dds = |phase: Phase| {
            let of = plan.iter().filter(|(p, _)| phase_of(p) == phase);
            let of = of.filter(|(p, s)| p.extension().unwrap() == "dds" && **s == MADE);
            let paths = of.map(|(p, _)| p.to_string_lossy().replace('\\', "/"));
            let at = |p: String| p[p.find("textures/").unwrap()..].to_string();
            paths.map(at).collect::<BTreeSet<_>>()
        };
        let want = |own: [&str; 2]| BTreeSet::from([own[0].into(), own[1].into(), other.clone()]);
        assert_eq!(dds(Phase::Pbr), want(PBR), "{plan:#?}");
        if also {
            let made = dds(Phase::Vanilla);
            assert!(made.contains(OLD[0]) && !made.contains(PBR[0]), "{made:?}");
        }
        let [entry] = &entries[..] else {
            panic!("{entries:#?}");
        };
        let (folder, written) = written_entry(&d.path().join("export"), r"arch\gate\gate.dds");
        for entry in [entry.entry.as_ref().unwrap(), &written] {
            let slot2 = entry["slot2"].as_str().unwrap();
            assert_eq!(slot2.replace('\\', "/"), PBR[0]);
        }
        assert!(folder.join(PBR[0]).is_file());
    }
}

/// A texture that isn't made, or is kept as someone else's, takes the JSON along that needs it. Catches a JSON judged by the
/// file on disk alone, and one that a failed texture elsewhere holds back and the plan promises.
#[test]
fn the_plan_knows_which_json_goes_without_its_texture() {
    let lost = |s: &OutputState| matches!(s, OutputState::NotMade { failed: true, .. });
    let broken = |root: &Path, file: &str| std::fs::write(root.join(file), b"bad").unwrap();

    // The normal of the one PBR set, edited; its entry is the file's only one.
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let req = request(&root);
    let (plan, _) = foretold(d.path(), &req);
    let json = plan.keys().find(|p| p.extension().unwrap() == "json");
    let json = json.unwrap().clone();
    let normal = plan.keys().find(|p| p.ends_with("steel_n.dds")).unwrap();
    std::fs::write(normal, b"mine").unwrap();
    let (plan, code) = foretold(d.path(), &req);
    assert!(matches!(plan[normal], OutputState::Kept(_)), "{plan:#?}");
    assert!(lost(&plan[&json]) && code == 1, "{plan:#?}");
    let entries = dry(&req).entries;
    let without: Vec<_> = entries
        .iter()
        .map(|e| (&*e.set, e.entry.is_none()))
        .collect();
    assert_eq!(without, [("textures/pbr/arm/steel", true)]);
    assert!(entries[0].failed);

    // A normal that can't be decoded is in no set, so the entry goes without it.
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    broken(&root, "textures/pbr/arm/steel_n.png");
    let (plan, code) = foretold(d.path(), &request(&root));
    assert!(lost(&of(&plan, "steel_n.dds")) && code == 1, "{plan:#?}");
    let json = plan.iter().find(|(p, _)| p.extension().unwrap() == "json");
    assert_eq!(json.unwrap().1, &MADE, "{plan:#?}");

    // Any failure holds the complex material JSON of a plain export back.
    let c = CASES
        .into_iter()
        .find(|c| c.kind == FileKind::ComplexMaterial);
    let d = tempfile::tempdir().unwrap();
    let (root, path) = case(&c.unwrap(), d.path());
    broken(&root, "m/axe.png");
    let (plan, code) = foretold(d.path(), &request(&root));
    let path: PathBuf = path.components().collect();
    assert!(lost(&plan[&path]) && code == 1, "{plan:#?}");
}

/// Sets outside the run have no row, and their entry stays in the JSON while its textures are there. An undecided texture is
/// not made, and the rest is. Catches rows of the whole project.
#[test]
fn the_plan_leaves_out_what_the_run_leaves_out() {
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let req = request(&root);
    let (all, _) = foretold(d.path(), &req);
    let doc = root.join("sdc-project.toml");
    let text = std::fs::read_to_string(&doc).unwrap();
    let group =
        "\n[[groups]]\nname = \"Out\"\nexcluded = true\nsets = [\"textures/pbr/arm/steel\"]\n";
    std::fs::write(&doc, text + group).unwrap();
    let (plan, code) = foretold(d.path(), &req);
    assert_eq!(code, 0);
    let gone: Vec<_> = all.keys().filter(|p| !plan.contains_key(*p)).collect();
    assert_eq!(gone.len(), 3, "{gone:?}");
    assert!(gone.iter().all(|p| p.to_string_lossy().contains("steel")));
    assert!(
        plan.values().all(|s| *s == OutputState::Current),
        "{plan:#?}"
    );
    let entries = dry(&req).entries;
    assert!(entries.iter().all(|e| e.entry.is_some()) && entries.len() == 1);

    let d = tempfile::tempdir().unwrap();
    let root = saved(support::pbr_ready(d.path()));
    let req = ExportRequest {
        accept_questions: true,
        ..request(&root)
    };
    let (plan, code) = foretold(d.path(), &req);
    let odd = of(&plan, "odd.dds");
    assert!(
        matches!(odd, OutputState::NotMade { failed: false, .. }),
        "{odd:?}"
    );
    assert_eq!((of(&plan, "rock01.dds"), code), (MADE, 1));
}

/// What a read-only texture becomes shows in the run alone, and so does the JSON made for it. Catches a JSON that is promised
/// for a texture nobody knows of.
#[test]
fn what_hangs_on_a_texture_the_run_decides_is_decided_by_the_run() {
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let req = request(&root);
    run(&req);
    let steel = made(&d.path().join("out"));
    let steel = steel.iter().find(|p| p.ends_with("steel.dds")).unwrap();
    let lock = |on: bool| {
        let mut p = std::fs::metadata(steel).unwrap().permissions();
        p.set_readonly(on);
        std::fs::set_permissions(steel, p).unwrap();
    };
    support::flat_png(&root.join("textures/pbr/arm"), "steel.png", [10, 200, 30]);
    lock(true);
    let said = dry(&req);
    lock(false);
    let state = |end: &str| {
        let path = |f: &&PlannedFile| f.output.to_string_lossy().ends_with(end);
        said.planned.iter().find(path).unwrap().state.clone()
    };
    let read_only = OutputState::DecidedByRun("the file is read-only".into());
    assert_eq!(state("steel.dds"), read_only);
    let json = state(".json");
    assert!(matches!(json, OutputState::DecidedByRun(_)), "{json:?}");
    let [entry] = &said.entries[..] else {
        panic!("{:#?}", said.entries);
    };
    assert!(entry.entry.is_some() && entry.why.is_some(), "{entry:?}");
}

/// The entries a dry run shows are those of the file the run then writes. Catches an entry built another way.
#[test]
fn a_first_dry_run_shows_the_entries() {
    let d = tempfile::tempdir().unwrap();
    let root = saved(support::pbr_ready(d.path()));
    let req = ExportRequest {
        accept_questions: true,
        ..request(&root)
    };
    let said = dry(&req);
    assert!(
        said.entries.iter().all(|e| e.why.is_none()),
        "{:#?}",
        said.entries
    );
    let r = run(&req);
    let json = r
        .files
        .iter()
        .find(|f| f.kind == FileKind::PgPatcher)
        .unwrap();
    let doc: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&json.path).unwrap()).unwrap();
    let written = doc
        .get("entries")
        .unwrap_or(&doc)
        .as_array()
        .unwrap()
        .clone();
    let shown: Vec<_> = said.entries.into_iter().filter_map(|e| e.entry).collect();
    assert!(!shown.is_empty());
    assert_eq!(shown, written);
}

/// A set the user left out of the PGPatcher JSON is no failure of the export; one whose texture is kept is
/// (`the_plan_knows_which_json_goes_without_its_texture`). Catches a plan that can't tell the two apart.
#[test]
fn an_entry_left_out_on_purpose_is_no_failure() {
    const ROCK: &str = "landscape/rock01";
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::cs_pbr_export::with_blocks(d.path());
    m.set_cs_statics(ROCK, Statics::Never);
    let root = saved(m);
    let req = ExportRequest {
        accept_questions: true,
        ..request(&root)
    };
    let never = EntryPreview {
        set: ROCK.into(),
        entry: None,
        why: Some("statics = never".into()),
        failed: false,
    };
    assert_eq!(dry(&req).entries, [never]);
}

/// Another program takes the records in one read after another: the window's review does without them, and the look at the
/// files makes it a block. Catches a read in the plan whose failure takes a file out of the list in silence.
#[cfg(windows)]
#[test]
fn hair_records_that_are_taken_once_block_the_plan() {
    use std::os::windows::fs::OpenOptionsExt;
    use std::sync::Mutex;
    let d = tempfile::tempdir().unwrap();
    let root = saved(crate::hair_json::project(d.path(), false));
    let req = ExportRequest {
        accept_questions: true,
        ..request(&root)
    };
    run(&req);
    let records = d.path().join("export/textures/_sdc/manifest.jsonl");
    let read = |taken_at: usize| {
        let (reads, held) = (Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(None)));
        let hook = {
            let (path, reads, held) = (records.clone(), reads.clone(), held.clone());
            engine::publish::on_read(&records, move || {
                let mut alone = std::fs::File::options();
                let alone = alone.read(true).share_mode(0);
                let now = reads.fetch_add(1, Ordering::SeqCst) + 1;
                *held.lock().unwrap() = (now == taken_at).then(|| alone.open(&path).unwrap());
            })
        };
        let r = dry(&req);
        drop(hook);
        (r, reads.load(Ordering::SeqCst))
    };
    let (whole, all) = read(0);
    assert_eq!(whole.exit_code, 0, "guard: {whole:#?}");
    assert!(whole.planned.iter().any(|f| f.kind == FileKind::Hair));
    let mut blocked = 0;
    for at in 1..=all {
        let (r, _) = read(at);
        if r.exit_code == 0 {
            assert_eq!(r.planned, whole.planned, "{at} of {all}");
            continue;
        }
        assert_eq!((r.exit_code, r.planned.len()), (1, 0), "{at} of {all}");
        assert!(r.blocks[0].text.contains("manifest.jsonl"), "{r:#?}");
        blocked += 1;
    }
    assert!(blocked > 1, "guard: the engine's look and the hair's");
}

/// It is the block it is for a run. Catches a manifest that can't be read taken for an empty one.
#[test]
fn an_unreadable_manifest_is_not_will_write() {
    for (make, folder) in [
        (clean as fn(&Path) -> PathBuf, "out"),
        (also, "out/Mod PBR"),
        (also, "out/Mod Vanilla"),
        (also, "out/Mod CM"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let root = make(d.path());
        assert!(
            dry(&request(&root)).planned.iter().any(|f| f.state == MADE),
            "guard"
        );
        std::fs::create_dir_all(d.path().join(folder).join("_sdc/manifest.jsonl")).unwrap();
        let before = disk(d.path());
        let r = dry(&request(&root));
        let writes = |f: &&PlannedFile| matches!(f.state, OutputState::WillWrite { .. });
        assert_eq!(
            r.planned.iter().filter(writes).count(),
            0,
            "{folder}: {r:#?}"
        );
        assert_eq!((r.exit_code, r.blocks.len()), (1, 1), "{folder}: {r:#?}");
        assert!(r.blocks[0].text.contains("manifest.jsonl"));
        assert_eq!(disk(d.path()), before);
    }
}

/// No folder, record or lock, whatever there is to say, and the exit code the run has for it: open questions beside the plan
/// (1), out-of-date files alone (0), a link into the target mod (2). Catches a dry run that ends with the questions, and one
/// that doesn't ask where its folders lead.
#[test]
fn a_dry_run_leaves_the_whole_tree_alone() {
    let whole = |dir: &Path, req: &ExportRequest| {
        let before = disk(dir);
        let mut phases = vec![];
        let r = told(
            &ExportRequest {
                dry_run: true,
                ..req.clone()
            },
            &mut |said| match said {
                FromProgram::Progress { phase, .. } if phases.last() != Some(phase) => {
                    phases.push(*phase)
                }
                FromProgram::Progress { .. } => {}
                other => panic!("{other:?}"),
            },
        );
        assert_eq!(disk(dir), before);
        assert_eq!(phases, [RunPhase::Opening, RunPhase::Checking]);
        assert!(r.dry_run && r.files.is_empty() && r.run == RunTotals::None);
        r
    };
    for make in [clean as fn(&Path) -> PathBuf, also] {
        let d = tempfile::tempdir().unwrap();
        let root = make(d.path());
        let r = whole(d.path(), &request(&root));
        assert_eq!((r.exit_code, r.message), (0, None));
        assert!(!r.planned.is_empty() && !d.path().join("out").exists());
        run(&request(&root));
        support::flat_png(&root.join("textures/clutter"), "cup.png", [10, 200, 30]);
        let r = whole(d.path(), &request(&root));
        assert_eq!(r.exit_code, 0);
        assert!(r.planned.iter().any(|f| f.state == REPLACED), "{r:#?}");
    }
    let d = tempfile::tempdir().unwrap();
    let root = saved(support::pbr_ready(d.path()));
    let r = whole(d.path(), &request(&root));
    assert_eq!((r.exit_code, r.questions.len()), (1, 1));
    assert!(r.message.unwrap().contains("--accept-questions"));
    assert!(r.planned.iter().any(|f| f.state == MADE));

    let d = tempfile::tempdir().unwrap();
    let out = project("export_folder", &d.path().join("out"), "");
    let root = small(d.path(), "", &out);
    let target = d.path().join("Target");
    std::fs::create_dir_all(target.join("textures")).unwrap();
    std::fs::create_dir_all(d.path().join("out")).unwrap();
    protect(&root, &target);
    dir_link(&d.path().join("out/textures"), &target.join("textures"));
    let r = whole(d.path(), &request(&root));
    assert_eq!((r.exit_code, r.planned.len()), (2, 0), "{r:#?}");
    assert_eq!(run(&request(&root)).message, r.message);
}

/// Cancelled at each read of a toml file, of the records and of the two textures the hair JSON is made from, the last look
/// at the toml files and a second attempt included: nothing more is read, and there is exit 1 and no list. Catches a list
/// that reads as all there is, a plan with exit 0, and a flow map or toml file that is read after the one before it.
#[test]
fn a_cancelled_dry_run_lists_nothing() {
    use engine::publish::{on_hash, on_read};
    let d = tempfile::tempdir().unwrap();
    let root = saved(crate::hair_json::project(d.path(), false));
    let req = ExportRequest {
        accept_questions: true,
        ..request(&root)
    };
    run(&req);
    let req = ExportRequest {
        dry_run: true,
        ..req
    };
    let doc = root.join("sdc-project.toml");
    let out = d.path().join("export/textures");
    let read = |changes: bool, cancel_at: usize| {
        let cancel = CancelToken::default();
        let (reads, late) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        // Of the flow map alone: a path has one hook.
        let flows = Arc::new(AtomicUsize::new(0));
        let seen = |is_flow: bool| {
            let (cancel, reads, late) = (cancel.clone(), reads.clone(), late.clone());
            let flows = flows.clone();
            move || {
                flows.fetch_add(is_flow.into(), Ordering::SeqCst);
                late.fetch_add(cancel.is_cancelled().into(), Ordering::SeqCst);
                if reads.fetch_add(1, Ordering::SeqCst) + 1 == cancel_at {
                    cancel.cancel();
                }
            }
        };
        let hooks = [
            on_read(&root.join("sdc.toml"), seen(false)),
            on_read(&doc, seen(false)),
            on_read(&out.join("_sdc/manifest.jsonl"), seen(false)),
            on_hash(&out.join("hair/x_n.dds"), seen(false)),
            on_hash(&out.join("hair/x_flow.dds"), seen(true)),
        ];
        let mut due = changes;
        let r = export(&mut model(), &req, cancel.clone(), &mut |said| {
            let checking = RunPhase::Checking;
            let now = matches!(said, FromProgram::Progress { phase, .. } if phase == checking);
            if now && std::mem::take(&mut due) {
                let text = std::fs::read_to_string(&doc).unwrap();
                std::fs::write(&doc, text + "# more\n").unwrap();
            }
        });
        drop(hooks);
        let count = |n: &AtomicUsize| n.load(Ordering::SeqCst);
        (r, count(&reads), count(&late), count(&flows))
    };
    for changes in [false, true] {
        let (r, all, _, flows) = read(changes, 0);
        assert!(r.exit_code == 0 && !r.planned.is_empty(), "guard: {r:#?}");
        assert!(all > 8 && flows > 0, "guard: {all} {flows}");
        for at in 1..=all {
            let (r, _, late, _) = read(changes, at);
            let lists = (r.planned.len(), r.entries.len(), r.changed_on_disk.len());
            assert_eq!((r.exit_code, lists), (1, (0, 0, 0)), "{at} of {all}");
            assert_eq!(late, 0, "{at} of {all}, {changes}");
        }
    }
}

/// Catches a plan that says only that a file can't be read, where the run says why.
#[cfg(windows)]
#[test]
fn a_json_that_cannot_be_read_says_why() {
    use engine::config::{ColorTag, Format};
    use std::os::windows::fs::OpenOptionsExt;
    let d = tempfile::tempdir().unwrap();
    // Reach the file operation even when the recorded JSON is locked (TR1).
    let mut m = crate::also_export::project(d.path());
    m.set_format("textures/pbr/arm/steel_n.png", Format::Bc7, ColorTag::Unorm);
    let root = saved(m);
    let req = request(&root);
    run(&req);
    let json = dry(&req).planned;
    let json = json.iter().find(|f| f.kind == FileKind::PgPatcher).unwrap();
    let mut alone = std::fs::File::options();
    let held = alone.read(true).share_mode(0).open(&json.output).unwrap();
    let (said, r) = (dry(&req), run(&req));
    drop(held);
    let of = |f: &&FileOutcome| f.kind == FileKind::PgPatcher;
    let did = r.files.iter().find(of).unwrap().why.clone().unwrap();
    assert!(did.contains("os error 32"), "guard: {did}");
    let state = said.planned.into_iter().find(|f| f.output == json.output);
    assert_eq!(state.unwrap().state, OutputState::Failed(did));
    assert_eq!((said.exit_code, r.exit_code), (1, 1));
}

/// A folder that can't be read makes the run partial, so it makes the plan partial too, and is named.
#[test]
fn a_dry_run_names_a_folder_it_cannot_read() {
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let (link, gone) = (root.join("textures/dead"), d.path().join("gone"));
    std::fs::create_dir(&gone).unwrap();
    dir_link(&link, &gone);
    std::fs::remove_dir(&gone).unwrap();
    let r = dry(&request(&root));
    assert_eq!(r.exit_code, 1, "{r:#?}");
    assert!(r.notes.iter().any(|n| n.contains("dead")), "{:?}", r.notes);
    assert_eq!(run(&request(&root)).exit_code, 1, "guard");
}

/// The plan is that of the files as they are at its end. Catches a dry run that shows the plan of the old text.
#[test]
fn a_dry_run_looks_again_when_a_toml_file_changes() {
    let d = tempfile::tempdir().unwrap();
    let to = |name: &str| project("export_folder", &d.path().join(name), "");
    let root = small(d.path(), "", &to("out"));
    let mut n = 0;
    let req = ExportRequest {
        dry_run: true,
        ..request(&root)
    };
    let r = told(&req, &mut |said| {
        let checks = matches!(
            said,
            FromProgram::Progress {
                phase: RunPhase::Checking,
                ..
            }
        );
        if checks && n == 0 {
            n = 1;
            std::fs::write(root.join("sdc-project.toml"), to("other")).unwrap();
        }
    });
    assert_eq!((r.exit_code, n), (0, 1), "{r:#?}");
    let other = d.path().join("other");
    assert!(!r.planned.is_empty());
    assert!(
        r.planned.iter().all(|f| f.output.starts_with(&other)),
        "{r:#?}"
    );
}

/// The files change again at the second try: the plan of that try is of no file as it is now. Catches a rejected plan that
/// stays in the result.
#[test]
fn a_second_change_leaves_no_plan_in_the_result() {
    let d = tempfile::tempdir().unwrap();
    let to = |name: &str| project("export_folder", &d.path().join(name), "");
    for dry_run in [true, false] {
        let root = small(&d.path().join(dry_run.to_string()), "", &to("a"));
        let (mut tries, mut last) = (0, None);
        let req = ExportRequest {
            dry_run,
            ..request(&root)
        };
        let r = told(&req, &mut |said| {
            if let FromProgram::Progress { phase, .. } = said {
                let before = last.replace(*phase);
                if *phase == RunPhase::Checking && before != Some(*phase) {
                    tries += 1;
                    let name = ["b", "c"][tries - 1];
                    std::fs::write(root.join("sdc-project.toml"), to(name)).unwrap();
                }
            }
        });
        assert_eq!((r.exit_code, tries), (1, 2), "{r:#?}");
        assert_eq!(r.changed_on_disk, [root.join("sdc-project.toml")]);
        let said = r.message.clone().unwrap();
        assert!(said.contains("again at the second try"), "{said}");
        let bare = ExportResult {
            message: r.message.clone(),
            exit_code: 1,
            changed_on_disk: r.changed_on_disk.clone(),
            ..nothing_yet(&req)
        };
        assert_eq!(r, bare);
        assert!(!["a", "b", "c"].iter().any(|n| d.path().join(n).exists()));
    }
}

/// Note PX53: the folder of an output, and of a borrowed copy, is a link back into the project, to a texture of the same
/// name. The dry run and the run name the source, exit 1 and leave it, whatever they may overwrite. Catches a guard of the
/// engine's files alone.
#[test]
fn a_source_behind_a_link_outlives_every_answer() {
    let dds = |d: &Path| {
        let root = small(d, "", "");
        let folder = d.join("out/textures/a");
        (root, folder.join("wall_n.dds"), FileKind::Dds)
    };
    let copy = |d: &Path| {
        let (m, _, copy) = crate::pbr_export::vanilla_borrow(d);
        (saved(m), copy, FileKind::Copy)
    };
    for make in [
        &dds as &dyn Fn(&Path) -> (PathBuf, PathBuf, FileKind),
        &copy,
    ] {
        let d = tempfile::tempdir().unwrap();
        let (root, at, kind) = make(d.path());
        let source = root.join("other").join(at.file_name().unwrap());
        let source: PathBuf = source.components().collect();
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, b"theirs").unwrap();
        let folder = at.parent().unwrap();
        std::fs::create_dir_all(folder.parent().unwrap()).unwrap();
        dir_link(folder, source.parent().unwrap());
        let out = (kind == FileKind::Dds).then(|| d.path().join("out"));
        let req = ExportRequest {
            out,
            accept_questions: true,
            overwrite_foreign: true,
            ..request(&root)
        };
        let named = |why: &str| {
            let why = why.replace('/', r"\");
            why.contains(&source.display().to_string())
        };
        let r = dry(&req);
        let not_made = |f: &&PlannedFile| {
            f.kind == kind
                && matches!(&f.state, OutputState::NotMade { failed: true, reason, .. } if named(reason))
        };
        assert_eq!(r.planned.iter().filter(not_made).count(), 1, "{r:#?}");
        assert_eq!(r.exit_code, 1, "{r:#?}");
        let r = run(&req);
        assert_eq!(std::fs::read(&source).unwrap(), b"theirs", "{r:#?}");
        let failed = |f: &&FileOutcome| {
            (f.kind, f.state) == (kind, FileState::Failed) && f.why.as_deref().is_some_and(named)
        };
        assert_eq!(r.files.iter().filter(failed).count(), 1, "{r:#?}");
        assert_eq!(r.exit_code, 1, "{r:#?}");
    }
}

/// A PBR project borrows nothing for a copy: neither the dry run nor the end of the export goes through the project's files
/// for one, and the end goes through its rows once, for the PGPatcher JSON.
#[test]
fn without_borrowed_copies_nothing_is_built_for_them() {
    use sdc_gui::model::pbr_export::key_looks;
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let mut found = vec![];
    for dry_run in [true, false] {
        let mut m = model();
        let start = Arc::new(std::sync::Mutex::new(0));
        let at = start.clone();
        m.before_finishers = Some(Box::new(move |_| *at.lock().unwrap() = key_looks()));
        let req = ExportRequest {
            dry_run,
            ..request(&root)
        };
        let r = export(&mut m, &req, CancelToken::default(), &mut |_| {});
        assert_eq!(r.exit_code, 0, "guard: {r:#?}");
        let (rows, looks) = (m.export.rows.len() as u64, key_looks());
        let passes = match dry_run {
            true => 1,
            // Each row once, and the few textures of the one entry.
            false => (looks - *start.lock().unwrap()) / rows,
        };
        found.push((m.dds_indexes.get(), passes));
    }
    assert_eq!(found, [(0, 1), (0, 1)]);
}

/// `n` PBR sets, each with a normal its entry needs and a slot path that has no file: what a dry run of the whole command
/// folds and compares, ids and job keys, and the rows it goes past.
pub(crate) fn work(n: usize, status: bool) -> u64 {
    use std::fmt::Write;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    let px = image::RgbImage::from_fn(4, 4, |x, y| image::Rgb([x as u8 * 60, y as u8 * 60, 9]));
    std::fs::create_dir_all(root.join("new")).unwrap();
    let (mut files, mut sets) = (String::new(), String::new());
    for i in 0..n {
        for (suffix, subtype) in [("", "pbr_albedo"), ("_n", "pbr_normal")] {
            let name = format!("new/r{i:04}{suffix}.png");
            px.save(root.join(&name)).unwrap();
            writeln!(files, "[files.\"{name}\"]\nsubtype = \"{subtype}\"").unwrap();
            writeln!(files, "allow = [\"DIM-SMALL\"]").unwrap();
        }
        writeln!(sets, "[[sets]]\nid = \"new/r{i:04}\"\nshader = \"pbr\"").unwrap();
        writeln!(sets, "slot1 = 'textures\\old\\r{i:04}.dds'").unwrap();
    }
    std::fs::write(root.join("sdc.toml"), files).unwrap();
    std::fs::write(root.join("sdc-project.toml"), sets).unwrap();
    crate::slot_follow::store_scan(&mut model(), d.path(), true, &[]);
    let req = ExportRequest {
        out: Some(d.path().join("out")),
        dry_run: true,
        accept_questions: true,
        ..request(&root)
    };
    let done = || engine::sets::id_folds() + sdc_gui::model::pbr_export::key_looks();
    let before = done();
    if status {
        let out = crate::command_check::project("export_folder", &d.path().join("out"), "");
        let file = root.join("sdc-project.toml");
        std::fs::write(&file, out + &std::fs::read_to_string(&file).unwrap()).unwrap();
        let mut m = model();
        m.scan_db = Some(d.path().join("scan.db"));
        let r = crate::command_status::read(&mut m, &root, CancelToken::default());
        assert_eq!(r.sets.len(), n);
        assert_eq!(
            r.questions
                .iter()
                .filter(|q| q.text.contains("no file at"))
                .count(),
            n
        );
        assert!(r.outputs.unwrap().len() >= 2 * n);
        return done() - before;
    }
    let r = scanned(d.path(), &req);
    let done = done() - before;
    assert_eq!(r.blocks, [], "guard");
    let paths = r.questions.iter().filter(|q| q.text.contains("no file at"));
    let written = r.entries.iter().filter(|e| e.entry.is_some());
    assert_eq!(
        (paths.count(), written.count(), r.exit_code),
        (n, n, 0),
        "guard"
    );
    done
}

/// Catches a search through every row for every texture an entry needs, and one through every set for every answer.
#[test]
fn a_dry_run_of_many_sets_is_linear() {
    let (few, many) = (work(100, false), work(1_000, false));
    eprintln!("{few} at 100 sets, {many} at 1,000");
    assert!(many <= few * 11, "{few} at 100, {many} at 1,000");
}

/// Exit 0, each file with its set, and every event as the engine gave it. The second run finds all of it up to date: what
/// the first one wrote is recorded. Catches a list from the engine's counts alone, a row without its set, and a project
/// file that is saved.
#[test]
fn a_clean_project_exits_0_and_lists_every_file() {
    for (make, folders) in [(clean as fn(&Path) -> PathBuf, 1), (also, 3)] {
        let d = tempfile::tempdir().unwrap();
        let root = make(d.path());
        let before = disk(&root.join("textures"));
        let toml = |name| std::fs::read(root.join(name)).unwrap();
        let docs = [toml("sdc.toml"), toml("sdc-project.toml")];
        let (mut phases, mut events) = (vec![], Vec::<EngineEvent>::new());
        let r = told(&request(&root), &mut |said| match said {
            FromProgram::Progress { phase, done, total } => {
                assert!(done <= total);
                if phases.last() != Some(phase) {
                    phases.push(*phase);
                }
            }
            FromProgram::Event(e) => events.push(EngineEvent::clone(e)),
            other => panic!("{other:?}"),
        });
        assert_eq!(r.exit_code, 0, "{r:#?}");
        assert_eq!(r.message, None);
        use RunPhase::{Checking, Converting, Finishing, Opening};
        assert_eq!(phases, [Opening, Checking, Converting, Finishing]);
        assert_eq!(r.roots.len(), folders, "{:?}", r.roots);
        assert_eq!(matches!(r.run, RunTotals::Also(_)), folders == 3);
        let out = d.path().join("out");
        assert_eq!(listed(&r, NEW), made(&out));
        for f in r.files.iter().filter(|f| f.kind == FileKind::Dds) {
            // The project's own id, in every folder.
            let name = f.path.file_name().unwrap().to_string_lossy();
            let sets = ["pbr/arm/steel", "clutter/cup", "clutter/iron"];
            let own = |s: &&str| name.starts_with(s.rsplit('/').next().unwrap());
            let set = sets.into_iter().find(own).map(|s| format!("textures/{s}"));
            assert_eq!(f.set, set, "{f:?}");
        }
        let done = |e: &&EngineEvent| matches!(e.kind, EventKind::FileDone { .. });
        let dds = r.files.iter().filter(|f| f.kind == FileKind::Dds).count();
        assert_eq!(events.iter().filter(done).count(), dds);
        assert!(events
            .iter()
            .any(|e| matches!(e.kind, EventKind::Progress { .. })));
        assert!(r.changed_on_disk.is_empty() && r.record_failures.is_empty());

        let again = run(&request(&root));
        assert_eq!(again.exit_code, 0, "{again:#?}");
        assert_eq!(listed(&again, &[FileState::Current]), made(&out));
        assert_eq!([toml("sdc.toml"), toml("sdc-project.toml")], docs);
        assert_eq!(disk(&root.join("textures")), before);
    }
}

/// Every JSON kind and the copies are in the list. Catches one that the finishers write and the result leaves out.
#[test]
fn each_kind_of_file_is_listed() {
    for c in CASES {
        let d = tempfile::tempdir().unwrap();
        let (root, path) = case(&c, d.path());
        let r = run(&ExportRequest {
            accept_questions: true,
            ..request(&root)
        });
        assert!(path.is_file(), "{:?}: {r:#?}", c.kind);
        let own = r.files.iter().find(|f| f.path == path).unwrap();
        assert_eq!((own.kind, own.state), (c.kind, FileState::Created));
        assert_eq!(own.set.as_deref(), c.set);
        assert_eq!(listed(&r, NEW), made(r.roots[0].as_path()));
    }
}

#[test]
fn blocks_and_questions_write_nothing() {
    let d = tempfile::tempdir().unwrap();
    let root = saved(support::pbr_ready(d.path()));
    let before = disk(d.path());
    let r = run(&request(&root));
    assert_eq!((r.exit_code, &r.run), (1, &RunTotals::None));
    assert_eq!(r.questions.len(), 1, "{:#?}", r.questions);
    assert!(r.blocks.is_empty() && r.files.is_empty());
    assert!(r.message.unwrap().contains("--accept-questions"));
    assert_eq!(disk(d.path()), before);

    // A manifest that can't be read is a block, which no flag lifts.
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    std::fs::create_dir_all(d.path().join("out/_sdc/manifest.jsonl")).unwrap();
    let before = disk(d.path());
    let r = run(&ExportRequest {
        accept_questions: true,
        overwrite_foreign: true,
        ..request(&root)
    });
    assert_eq!((r.exit_code, &r.run), (1, &RunTotals::None));
    assert!(!r.blocks.is_empty() && r.files.is_empty(), "{r:#?}");
    assert!(r.message.is_some());
    assert_eq!(disk(d.path()), before);
}

/// The saved project of a set whose slot 8 names a path no file of it is written to, with a scan in `d` of a game that has
/// `textures`.
fn wrong_slot(d: &Path, textures: &[crate::slot_follow::Scanned]) -> ExportRequest {
    use crate::slot_follow::{eye, store_scan, type_path, STEEL, WRONG};
    let mut m = eye(d);
    type_path(&mut m, STEEL, 8, WRONG);
    store_scan(&mut m, d, true, textures);
    ExportRequest {
        out: Some(d.join("export")),
        ..request(&saved(m))
    }
}

/// `req` with the scan in `d`.
fn scanned(d: &Path, req: &ExportRequest) -> ExportResult {
    let mut m = model();
    m.scan_db = Some(d.join("scan.db"));
    export(&mut m, req, CancelToken::default(), &mut |_| {})
}

/// Notes RL11, PX48: a mod has the file, and the disk of another mod hangs. The command has the answer it needs, for the
/// question a scan of a whole game asks as for the note without one, so it exports.
#[test]
fn a_disk_that_hangs_stops_no_export_that_has_its_answers() {
    use crate::slot_follow::{eye, store_scan, type_path, STEEL, WRONG};
    use std::sync::mpsc::{channel, RecvTimeoutError};
    for game in [true, false] {
        let (d, mods) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let [hangs, has] = ["hangs", "other"].map(|f| mods.path().join(f));
        let file = has.join("Two").join(WRONG.replace('\\', "/"));
        std::fs::create_dir_all(hangs.join("One")).unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"theirs").unwrap();
        let mut m = eye(d.path());
        type_path(&mut m, STEEL, 8, WRONG);
        let (one, two) = (hangs.join("One"), has.join("Two"));
        let listed = [
            ("textures/x.dds", &*one, false),
            ("textures/y.dds", &*two, false),
        ];
        store_scan(&mut m, d.path(), game, &listed);
        let req = ExportRequest {
            out: Some(d.path().join("export")),
            ..request(&saved(m))
        };
        let hung = sdc_gui::model::slot_paths::HungDisk::at(&hangs);
        let cancel = CancelToken::default();
        // Ends a command that waits for that disk.
        let (done, ended) = channel::<()>();
        let late = cancel.clone();
        std::thread::spawn(move || {
            if ended.recv_timeout(Duration::from_secs(120)) == Err(RecvTimeoutError::Timeout) {
                late.cancel();
            }
        });
        let mut m = model();
        m.scan_db = Some(d.path().join("scan.db"));
        let r = export(&mut m, &req, cancel, &mut |_| {});
        drop(done);
        hung.reached();
        assert_eq!((r.exit_code, &r.questions), (0, &vec![]), "{game}: {r:#?}");
        let said = r.notes.iter().any(|n| n.contains("Slot 8"));
        assert!(!said && d.path().join("export").exists(), "{game}: {r:#?}");
    }
}

/// Note GW1, where only a mesh makes the set a landscape and one of its two detail maps can't be read. Catches a map that
/// is left out for the slot and named by nothing.
#[test]
fn a_detail_map_beside_an_unreadable_one_is_a_block() {
    detail_clash(false);
}

#[test]
fn two_unreadable_detail_maps_are_a_block() {
    detail_clash(true);
}

fn detail_clash(both_unreadable: bool) {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    support::colour(&root.join("a/dirt.png"), 60);
    let maps = ["a/dirt_detail.png", "a/dirt_detailnorm.png"];
    if both_unreadable {
        std::fs::write(root.join(maps[1]), b"no image").unwrap();
    } else {
        support::flat(&root.join(maps[1]));
    }
    std::fs::write(root.join(maps[0]), b"no image").unwrap();
    // A shape of the landscape type.
    let mesh = [(8, 0, 1, false, true)];
    crate::sets_model::scan_db(&d.path().join("scan.db"), "textures/a/dirt.dds", &mesh);
    let req = ExportRequest {
        out: Some(d.path().join("export")),
        ..request(&root)
    };
    let r = scanned(d.path(), &req);
    let [one] = &r.blocks[..] else {
        panic!("{r:#?}");
    };
    let text = "a/dirt has one slot for a detail map and 2 for it, so none is written: ";
    assert_eq!(one.text, format!("{text}{}", maps.join(", ")));
    assert!(!d.path().join("export").exists());
    assert_eq!((r.exit_code, &r.run), (1, &RunTotals::None));
}

/// The window's gate waits for an answer; here it is one question, whose fix is what the window's two buttons write. The
/// dry run says the same. Catches a gate that stops the export although the question is accepted, and a fix that isn't
/// one.
#[test]
fn a_slot_path_without_a_file_is_a_question() {
    use crate::slot_follow::{no_file, RIGHT, STEEL, WRONG};
    let d = tempfile::tempdir().unwrap();
    let req = wrong_slot(d.path(), &[]);
    let of = |dry_run: bool, accept_questions: bool| {
        let r = scanned(
            d.path(),
            &ExportRequest {
                dry_run,
                accept_questions,
                ..req.clone()
            },
        );
        let said = r.notes.iter().any(|n| n.contains("Slot 8"));
        assert!(r.blocks.is_empty() && !said, "{r:#?}");
        r
    };
    let (open, said) = (of(false, false), of(true, false));
    let [one] = &open.questions[..] else {
        panic!("{:#?}", open.questions);
    };
    assert_eq!(
        (&one.text, &one.sets),
        (&no_file(d.path()), &vec![STEEL.into()])
    );
    assert_eq!((open.exit_code, &open.run), (1, &RunTotals::None));
    assert!(!d.path().join("export").exists());
    assert_eq!((said.exit_code, &said.questions), (1, &open.questions));

    let said = of(true, true);
    let r = of(false, true);
    assert_eq!((r.exit_code, said.exit_code), (0, 0), "{r:#?}");
    assert_eq!(
        (&r.questions, &said.questions),
        (&open.questions, &open.questions)
    );
    let slot = |r: &ExportResult| {
        let entry = r.entries.iter().find(|e| e.set == STEEL).unwrap();
        entry.entry.as_ref().unwrap()["slot8"].clone()
    };
    let written = || written_entry(&d.path().join("export"), r"armor\steel.dds").1["slot8"].clone();
    assert_eq!((slot(&said), written()), (json!(WRONG), json!(WRONG)));

    // Each half of the fix, written by hand.
    let toml = req.folder.join("sdc-project.toml");
    let had = std::fs::read_to_string(&toml).unwrap();
    let typed = format!("slot8 = '{WRONG}'");
    let typed = [typed, format!("slot8 = {WRONG:?}")];
    let typed = typed.iter().find(|t| had.contains(*t)).expect(&had);
    let right = format!("slot8 = '{RIGHT}'");
    assert!(one.fix.contains(&format!("set {right}")), "{}", one.fix);
    std::fs::write(&toml, had.replace(typed, &right)).unwrap();
    let r = of(true, false);
    assert_eq!(
        (r.exit_code, &r.questions, slot(&r)),
        (0, &vec![], json!(RIGHT))
    );
    assert_eq!((of(false, false).exit_code, written()), (0, json!(RIGHT)));

    let mark = one.fix.find("{ code").unwrap()..one.fix.find(" to the list").unwrap();
    let list = format!("intended = [{}]", &one.fix[mark]);
    let marked = match had.contains("[project]\n") {
        true => had.replace("[project]\n", &format!("[project]\n{list}\n")),
        false => format!("[project]\n{list}\n{had}"),
    };
    std::fs::write(&toml, marked).unwrap();
    let r = of(true, false);
    assert_eq!(
        (r.exit_code, &r.questions, slot(&r)),
        (0, &vec![], json!(WRONG))
    );
    assert_eq!((of(false, false).exit_code, written()), (0, json!(WRONG)));
}

fn toml_of(path: &Path) -> toml_edit::DocumentMut {
    std::fs::read_to_string(path).unwrap().parse().unwrap()
}

/// A line of `[sets.slot_links]` counts while its path is that of the slot, so the answer would bring an old one back, here
/// one of a texture that is gone. Catches an answer that says nothing of it, and one that speaks of a line that isn't there.
#[test]
fn the_answer_of_a_slot_path_question_names_the_slots_old_line() {
    use crate::slot_follow::{RIGHT, STEEL};
    const LINE: &str = "remove its line slot8 from [sets.slot_links]";
    let d = tempfile::tempdir().unwrap();
    let req = wrong_slot(d.path(), &[]);
    let toml = req.folder.join("sdc-project.toml");
    let dry = ExportRequest {
        dry_run: true,
        ..req.clone()
    };
    let fix = || scanned(d.path(), &dry).questions[0].fix.clone();
    assert!(!fix().contains("slot_links"), "{}", fix());

    let old = format!("slot8 = {{ file = 'textures/armor/gone.png', path = '{RIGHT}' }}");
    let old: toml_edit::Table = old
        .parse::<toml_edit::DocumentMut>()
        .unwrap()
        .as_table()
        .clone();
    let edit = |change: &dyn Fn(&mut toml_edit::Table)| {
        let mut doc = toml_of(&toml);
        let sets = doc["sets"].as_array_of_tables_mut().unwrap();
        change(
            sets.iter_mut()
                .find(|t| t["id"].as_str() == Some(STEEL))
                .unwrap(),
        );
        std::fs::write(&toml, doc.to_string()).unwrap();
    };
    edit(&|set| {
        set.insert("slot_links", toml_edit::Item::Table(old.clone()));
    });
    let said = fix();
    assert!(
        said.contains(&format!("set slot8 = '{RIGHT}' and {LINE}")),
        "{said}"
    );

    edit(&|set| set["slot8"] = toml_edit::value(RIGHT));
    let r = scanned(d.path(), &dry);
    assert!(
        r.blocks[0].text.contains("slot 8"),
        "guard: the line is back: {r:#?}"
    );
    edit(&|set| {
        set.remove("slot_links");
    });
    assert_eq!(scanned(d.path(), &req).exit_code, 0);
    let (_, entry) = written_entry(&d.path().join("export"), r"armor\steel.dds");
    assert_eq!(entry["slot8"], RIGHT);
}

/// The path has a no-break space, which a name may hold and Rust's way to quote a text makes `\u{a0}`. Catches an answer that
/// no TOML reader takes.
#[test]
fn both_answers_of_a_slot_path_question_are_toml() {
    const SET: &str = "textures/old\u{a0}kit/steel";
    let d = tempfile::tempdir().unwrap();
    let parts: &[&str] = &["_n", "_roughness", "_ao"];
    let mut m = crate::slot_links::cape_project(d.path(), &[(SET, parts, "")]);
    let wrong = format!("{SET}_rmaos.dds").replace('/', "\\");
    crate::slot_follow::type_path(&mut m, SET, 8, &wrong);
    crate::slot_follow::store_scan(&mut m, d.path(), true, &[]);
    let req = ExportRequest {
        out: Some(d.path().join("export")),
        dry_run: true,
        ..request(&saved(m))
    };
    let questions = || scanned(d.path(), &req).questions;
    let fix = questions()[0].fix.clone();
    let part = |from: &str, to: &str| {
        let rest = fix
            .split_once(from)
            .unwrap_or_else(|| panic!("{from}: {fix}"))
            .1;
        rest.split_once(to)
            .unwrap_or_else(|| panic!("{to}: {fix}"))
            .0
    };
    let read = |text: String| -> toml_edit::DocumentMut {
        text.parse().unwrap_or_else(|e| panic!("{e}: {fix}"))
    };
    let id = read(format!("id = {}", part("with id = ", " (add it")));
    assert_eq!(id["id"].as_str(), Some(SET));
    let slot = read(part("set ", ";").to_string());
    let mark = read(format!(
        "intended = [{}]",
        part("is right, add ", " to the list")
    ));

    let toml = req.folder.join("sdc-project.toml");
    let had = toml_of(&toml);
    let mut one = had.clone();
    let sets = one["sets"].as_array_of_tables_mut().unwrap();
    sets.get_mut(0).unwrap()["slot8"] = slot["slot8"].clone();
    let mut other = had;
    other["project"]["intended"] = mark["intended"].clone();
    for doc in [one, other] {
        std::fs::write(&toml, doc.to_string()).unwrap();
        assert_eq!(questions(), [], "{doc}");
    }
}

/// With a file at the path nothing is said, and without a scan nobody knows: a note, which stops nothing. The dry run says
/// the same. Catches a question from the scan alone, and one that no scan can answer.
#[test]
fn a_slot_path_that_is_found_or_not_checked_stops_nothing() {
    use crate::slot_follow::{unchecked, STEEL, WRONG};
    for found in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let mods = tempfile::tempdir().unwrap();
        let listed = mods.path().join("Listed");
        let file = listed.join(WRONG.replace('\\', "/"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"theirs").unwrap();
        // The scan has the mod's other file, so the path itself is looked up on the disk.
        let req = wrong_slot(d.path(), &[("textures/x.dds", &listed, false)]);
        let notes = match found {
            true => vec![],
            false => {
                std::fs::remove_file(d.path().join("scan.db")).unwrap();
                vec![format!("{STEEL}: {}", unchecked())]
            }
        };
        for dry_run in [true, false] {
            let r = scanned(
                d.path(),
                &ExportRequest {
                    dry_run,
                    ..req.clone()
                },
            );
            assert_eq!((r.exit_code, &r.questions), (0, &vec![]), "{r:#?}");
            let said = r.notes.iter().filter(|n| n.contains("Slot 8")).cloned();
            assert_eq!(said.collect::<Vec<_>>(), notes);
        }
    }
}

/// The look at the disk hangs, as on a drive that is gone, and the cancel comes with it. Catches a wait that asks the token
/// only once the look has answered.
#[test]
fn a_cancel_ends_the_wait_for_a_slot_path() {
    for dry_run in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let req = wrong_slot(d.path(), &[]);
        let (mut m, cancel) = (model(), CancelToken::default());
        m.scan_db = Some(d.path().join("scan.db"));
        m.hold_slot_look = true;
        // What the look reads first.
        let records = d.path().join("export/_sdc/manifest.jsonl");
        let token = cancel.clone();
        let hook = engine::publish::on_read(&records, move || token.cancel());
        let req = ExportRequest { dry_run, ..req };
        let r = export(&mut m, &req, cancel, &mut |_| {});
        drop(hook);
        assert_eq!(m.slot_looks(), 1, "guard: it waited for a look");
        assert_eq!((r.exit_code, &r.run), (1, &RunTotals::None), "{r:#?}");
        assert!(r.message.unwrap().contains("cancelled"));
        assert!(r.questions.is_empty());
        assert!(!d.path().join("export").exists());
    }
}

/// The undecided textures are left out: exit 1. A question about a set that is written all the same: exit 0. Catches an
/// accepted question that is no longer listed, and one that always makes exit 1.
#[test]
fn accepted_questions_are_listed_and_exit_1() {
    let accept = |root: &Path| ExportRequest {
        accept_questions: true,
        ..request(root)
    };
    let d = tempfile::tempdir().unwrap();
    let root = saved(support::pbr_ready(d.path()));
    let r = run(&accept(&root));
    assert_eq!((r.exit_code, r.questions.len()), (1, 1), "{r:#?}");
    let files = listed(&r, NEW);
    assert_eq!(files, made(&d.path().join("export")));
    assert!(files.iter().any(|f| f.ends_with("rock01.dds")));
    assert!(!files.iter().any(|f| f.ends_with("odd.dds")));

    let d = tempfile::tempdir().unwrap();
    let mut m = crate::also_export::project(d.path());
    m.set_json_value("textures/pbr/arm/steel", "match1", Some(json!("")));
    let root = saved(m);
    let r = run(&request(&root));
    assert_eq!((r.exit_code, r.questions.len()), (1, 1), "guard: {r:#?}");
    let fix = &r.questions[0].fix;
    assert!(
        fix.ends_with("leaves the set out of the PGPatcher JSON"),
        "{fix}"
    );
    let r = run(&accept(&root));
    assert_eq!((r.exit_code, r.questions.len()), (0, 1), "{r:#?}");
    listed(&r, NEW);
}

/// A plan that can't be made ends with its own code and its own text. Here the texture's folder can't be read as one.
#[test]
fn a_failed_plan_keeps_its_code() {
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let moved = d.path().join("moved");
    let (mut m, mut gone) = (model(), false);
    // The folder goes between the documents and the plan.
    let r = export(&mut m, &request(&root), CancelToken::default(), &mut |_| {
        if !gone {
            gone = true;
            std::fs::rename(&root, &moved).unwrap();
        }
    });
    let code = m.plan_exit_code.expect("guard: the plan failed");
    assert_eq!((r.exit_code, &r.run), (code, &RunTotals::None), "{r:#?}");
    assert_eq!(r.blocks.len(), 1, "{r:#?}");
    assert_eq!(r.message.as_ref(), Some(&r.blocks[0].text));
    assert!(!d.path().join("out").exists());
}

#[test]
fn convert_overwrite_is_refused_before_any_export() {
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let mut req = request(&root);
    req.flags.on_existing = engine::api::OnExisting::Overwrite;
    let r = run(&req);
    assert_eq!(r.exit_code, 2, "{r:?}");
    assert!(!d.path().join("out").exists());

    // The headless dispatcher calls manual directly, without opening a model.
    let mode = engine::command_wire::Manual {
        ignore_suffixes: false,
    };
    req.manual = Some(mode);
    req.files = vec![d.path().join("cup.png")];
    support::colour(&req.files[0], 90);
    let out = d.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let file = out.join("cup.dds");
    std::fs::write(&file, b"foreign").unwrap();
    req.out = Some(out);
    for config in [false, true] {
        if config {
            req.flags.on_existing = engine::api::OnExisting::IfChanged;
            req.flags.config = Some(root.join("sdc.toml"));
        }
        for dry in [true, false] {
            req.dry_run = dry;
            let direct =
                sdc_gui::model::command::manual(&req, mode, &CancelToken::default(), &mut |_| {});
            for r in [direct, run(&req)] {
                assert_eq!(r.exit_code, 2, "{r:?}");
                let why = r.message.unwrap();
                if config {
                    assert_eq!(why, "--config cannot be used with --manual");
                } else {
                    assert!(
                        why.contains("reencode") && why.contains("--overwrite-foreign"),
                        "{why}"
                    );
                }
            }
            assert_eq!(std::fs::read(&file).unwrap(), b"foreign");
        }
    }
}

#[test]
fn gaps_review_and_dry_run_approve_the_same_json() {
    let d = tempfile::tempdir().unwrap();
    let (root, path) = case(&CASES[0], d.path());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, FOREIGN).unwrap();
    let mut req = request(&root);
    req.accept_questions = true;
    req.dry_run = true;
    req.flags.on_existing = engine::api::OnExisting::Reencode;
    req.overwrite_foreign = true;
    let mut m = model();
    let dry = export(&mut m, &req, CancelToken::default(), &mut |_| {});
    assert!(
        m.review_json().iter().any(|j| j.path == path && j.approved),
        "{:?}",
        m.review_json()
    );
    assert!(dry
        .planned
        .iter()
        .any(|f| f.output == path && f.state == OutputState::WillWrite { exists: true }));
    assert_eq!(std::fs::read(path).unwrap(), FOREIGN);

    // A skipped DDS may supply a JSON entry only while it is still there.
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let mut req = request(&root);
    let first = run(&req);
    let json = first
        .files
        .iter()
        .find(|f| f.kind == FileKind::PgPatcher)
        .unwrap();
    std::fs::remove_file(&json.path).unwrap();
    let normal = first
        .files
        .iter()
        .find(|f| f.path.ends_with("steel_n.dds"))
        .unwrap()
        .path
        .clone();
    req.flags.on_existing = engine::api::OnExisting::Skip;
    let mut m = model();
    m.before_finishers = Some(Box::new(move |_| std::fs::remove_file(&normal).unwrap()));
    let r = export(&mut m, &req, CancelToken::default(), &mut |_| {});
    assert_eq!(r.exit_code, 1, "{r:?}");
    assert!(r.omissions.iter().any(|o| o.failure), "{r:?}");
    assert!(!json.path.exists(), "{r:?}");
}

/// Bytes Tessalith didn't write stay, and the run exits 1; `--overwrite-foreign` replaces them. Catches an approval for the
/// engine alone, one for a part of the kinds, and a kept file that exits 0.
#[test]
fn overwrite_foreign_replaces_dds_json_and_copies() {
    let run = |root: &Path, overwrite_foreign| {
        run(&ExportRequest {
            accept_questions: true,
            overwrite_foreign,
            ..request(root)
        })
    };
    let check = |root: &Path, path: &Path, replaced| {
        std::fs::write(path, FOREIGN).unwrap();
        let of = |r: &ExportResult| r.files.iter().find(|f| f.path == path).unwrap().state;
        let r = run(root, false);
        assert_eq!((of(&r), r.exit_code), (FileState::Kept, 1), "{r:#?}");
        assert_eq!(std::fs::read(path).unwrap(), FOREIGN);
        let r = run(root, true);
        assert_eq!(of(&r), replaced, "{r:#?}");
        assert_ne!(std::fs::read(path).unwrap(), FOREIGN);
        // The rest is up to date and nobody's but Tessalith's.
        let r = run(root, false);
        assert_eq!(of(&r), FileState::Current, "{r:#?}");
    };
    for c in CASES {
        let d = tempfile::tempdir().unwrap();
        let (root, path) = case(&c, d.path());
        run(&root, false);
        check(&root, &path, FileState::Replaced);
    }
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    run(&root, false);
    let dds = made(&d.path().join("out"));
    let dds = dds.iter().find(|p| p.ends_with("steel_n.dds")).unwrap();
    check(&root, dds, FileState::Written);

    // Only the manifest knows that this JSON is due.
    let d = tempfile::tempdir().unwrap();
    let (root, json) = lost_hair(d.path(), "");
    std::fs::write(&json, b"mine").unwrap();
    let r = run(&root, false);
    let state = |r: &ExportResult| r.files.iter().find(|f| f.path == json).unwrap().state;
    assert_eq!((state(&r), r.exit_code), (FileState::Kept, 1), "{r:#?}");
    let r = run(&root, true);
    assert_eq!((state(&r), r.exit_code), (FileState::Replaced, 0), "{r:#?}");
}

const OLDER: &str = "0.9.0";

/// Of each line of the manifests below `out`: the manifest, the record, and the path of its output.
pub(crate) fn records(out: &Path) -> Vec<(PathBuf, serde_json::Value, PathBuf)> {
    let all = walkdir::WalkDir::new(out).into_iter().map(Result::unwrap);
    let manifests = all.filter(|e| e.file_name() == "manifest.jsonl");
    let of = |manifest: PathBuf| {
        let text = std::fs::read_to_string(&manifest).unwrap();
        let root = manifest.ancestors().nth(2).unwrap().to_path_buf();
        let record = move |line: &str| {
            let v: serde_json::Value = serde_json::from_str(line).unwrap();
            let file = root.join(v["output"].as_str().unwrap());
            (manifest.clone(), v, file.components().collect())
        };
        text.lines().map(record).collect::<Vec<_>>()
    };
    manifests.flat_map(|e| of(e.into_path())).collect()
}

/// Makes the records of the files `is` picks those of an older encode version.
pub(crate) fn age(out: &Path, is: impl Fn(&Path) -> bool) {
    let mut texts = BTreeMap::<PathBuf, String>::new();
    for (manifest, mut v, file) in records(out) {
        if is(&file) {
            v["encode_version"] = OLDER.into();
        }
        let text = texts.entry(manifest).or_default();
        text.extend([v.to_string(), "\n".into()]);
    }
    for (manifest, text) in texts {
        std::fs::write(manifest, text).unwrap();
    }
}

/// The files whose last record is of that version.
pub(crate) fn older(out: &Path) -> BTreeSet<PathBuf> {
    let last = records(out).into_iter().map(|(_, v, file)| (file, v));
    let last: BTreeMap<_, _> = last.collect();
    let old = last
        .into_iter()
        .filter(|(_, v)| v["encode_version"] == OLDER);
    old.map(|(file, _)| file).collect()
}

/// How many files the run kept for their older encode version, and for their higher target.
fn kept(r: &ExportResult) -> (u32, u32) {
    let of = match &r.run {
        RunTotals::Plain { summary, .. } => vec![summary],
        RunTotals::Also(s) => s.phases.iter().map(|(_, s)| s).collect(),
        other => panic!("{other:?}"),
    };
    let of = of.into_iter().map(|s| BatchSummary::from(s.clone()));
    of.fold((0, 0), |(older, higher), s| {
        (older + s.kept_older_encode, higher + s.kept_lower_target)
    })
}

/// The same bytes come out, so the records say who was written. In an Also export `cup_n.dds` of Vanilla is a copy of the PBR
/// file, with a record of its own. Catches a flag for the first folder alone, one that encodes every file, and a dry run
/// that doesn't know it.
#[test]
fn ev_encodes_the_files_of_an_older_version_again() {
    let is_dds = |p: &&PathBuf| p.extension().is_some_and(|e| e == "dds");
    let copied = |out: &Path| -> BTreeSet<PathBuf> {
        let all = records(out).into_iter();
        let copies = all.filter(|(_, v, _)| !v["copied_from"].is_null());
        copies.map(|(_, _, file)| file).collect()
    };
    for (make, only, not) in [
        (clean as fn(&Path) -> PathBuf, "out", "steel_rmaos.dds"),
        (also, "out", "steel_rmaos.dds"),
        (also, "out/Mod Vanilla", "cup_n.dds"),
        (also, "out/Mod CM", "cup_n.dds"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let (root, out) = (make(d.path()), d.path().join("out"));
        let req = request(&root);
        assert_eq!(run(&req).exit_code, 0, "guard");
        let only: PathBuf = d.path().join(only).components().collect();
        age(&out, |f| f.starts_with(&only) && !f.ends_with(not));
        let old = older(&out);
        assert!(!old.is_empty(), "guard");
        assert!(old.is_superset(&copied(&out)) || not == "cup_n.dds");
        let current = |plan: &BTreeMap<PathBuf, OutputState>| {
            let current = plan.iter().filter(|(_, s)| **s == OutputState::Current);
            BTreeSet::from_iter(current.map(|(p, _)| p.clone()))
        };

        let (plan, code) = foretold(d.path(), &req);
        assert_eq!((current(&plan), code), (made(&out), 0));
        assert_eq!(older(&out), old);
        assert_eq!(kept(&run(&req)), (old.len() as u32, 0));

        let req = ExportRequest { ev: true, ..req };
        let (plan, code) = foretold(d.path(), &req);
        let rest = &made(&out) - &old;
        assert_eq!((current(&plan), code), (rest, 0), "{only:?}: {plan:#?}");
        assert_eq!(older(&out), BTreeSet::new(), "{only:?}");
        assert!(old.iter().all(|f| is_dds(&f) && f.is_file()));

        let (plan, _) = foretold(d.path(), &req);
        assert_eq!(current(&plan), made(&out), "once is enough");
    }

    // The record of the copy alone: its bytes are those of the current PBR file, so the record is written again and the
    // file is up to date, without the flag too (Note PC5).
    for ev in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (root, out) = (also(d.path()), d.path().join("out"));
        let req = ExportRequest {
            ev,
            ..request(&root)
        };
        run(&req);
        let copies = copied(&out);
        assert!(!copies.is_empty(), "guard");
        age(&out, |f| copies.contains(f));
        assert_eq!((foretold(d.path(), &req).1, older(&out)), (0, [].into()));
    }
}

/// The lent file is encoded again, and its copy follows it. Catches a copy that is out of date, or kept, after the export.
#[test]
fn ev_reaches_the_borrowed_copies() {
    let d = tempfile::tempdir().unwrap();
    let (m, lent, copy) = crate::pbr_export::vanilla_borrow(d.path());
    let out = m.export_root();
    let req = ExportRequest {
        accept_questions: true,
        ..request(&saved(m))
    };
    run(&req);
    age(&out, |f| f.ends_with(lent.file_name().unwrap()));
    let whole = |p: &Path| p.components().collect::<PathBuf>();
    let (lent, copy) = (whole(&lent), whole(&copy));
    assert_eq!(older(&out), [lent.clone()].into(), "guard");

    let (plan, _) = foretold(d.path(), &req);
    let current = &OutputState::Current;
    assert_eq!((&plan[&lent], &plan[&copy]), (current, current));
    let req = ExportRequest { ev: true, ..req };
    let (plan, _) = foretold(d.path(), &req);
    assert_eq!(plan[&lent], REPLACED);
    assert!(matches!(plan[&copy], OutputState::DecidedByRun(_)));
    assert_eq!(older(&out), BTreeSet::new());
    let (plan, _) = foretold(d.path(), &req);
    assert_eq!((&plan[&lent], &plan[&copy]), (current, current));
}

/// An edited file, and one made with a higher quality than the project asks for now. Catches a flag that overwrites, or
/// encodes, whatever has a record.
#[test]
fn ev_keeps_a_foreign_file_and_a_higher_target() {
    let d = tempfile::tempdir().unwrap();
    let (root, out) = (clean(d.path()), d.path().join("out"));
    let req = ExportRequest {
        ev: true,
        ..request(&root)
    };
    run(&req);
    age(&out, |_| true);
    let cup = out.join("textures/clutter/cup.dds");
    std::fs::write(&cup, b"mine").unwrap();
    let (plan, code) = foretold(d.path(), &req);
    assert!(matches!(of(&plan, "cup.dds"), OutputState::Kept(_)));
    assert_eq!((of(&plan, "cup_n.dds"), code), (REPLACED, 1));
    assert_eq!(std::fs::read(&cup).unwrap(), b"mine");
    let theirs = ExportRequest {
        overwrite_foreign: true,
        ..req.clone()
    };
    let (plan, code) = foretold(d.path(), &theirs);
    assert_eq!((of(&plan, "cup.dds"), code), (REPLACED, 0));
    assert_ne!(std::fs::read(&cup).unwrap(), b"mine");

    let toml = root.join("sdc.toml");
    let had = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(
        &toml,
        format!("{had}\n[defaults.encoder]\neffort = \"ultrafast\"\n"),
    )
    .unwrap();
    let (plan, code) = foretold(d.path(), &req);
    assert!(
        plan.values().all(|s| *s == OutputState::Current),
        "{plan:#?}"
    );
    let (older, higher) = kept(&run(&req));
    assert!((older, code) == (0, 0) && higher > 0, "{higher}");
}

/// The flag is for the bytes the look saw. Catches a flag that is an approval for the path.
#[test]
fn a_json_or_copy_that_changes_or_appears_after_the_look_is_kept() {
    for c in CASES {
        for had in [true, false] {
            let d = tempfile::tempdir().unwrap();
            let (root, path) = case(&c, d.path());
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            if had {
                std::fs::write(&path, b"mine").unwrap();
            }
            let req = ExportRequest {
                accept_questions: true,
                overwrite_foreign: true,
                ..request(&root)
            };
            let (r, attempts) = at_the_start(&req, |_| std::fs::write(&path, b"theirs").unwrap());
            let what = format!("{:?}, there before: {had}: {r:#?}", c.kind);
            assert_eq!((attempts, r.exit_code), (1, 1), "{what}");
            let own = r.files.iter().find(|f| f.path == path).unwrap();
            assert_eq!(own.state, FileState::Kept, "{what}");
            assert_eq!(std::fs::read(&path).unwrap(), b"theirs", "{what}");
        }
    }
}

/// Catches an approval for a link, which has no bytes to be bound to.
#[test]
fn a_link_is_never_replaced() {
    let check = |root: &Path, path: &Path, target: &Path| {
        std::fs::create_dir_all(target).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        dir_link(path, target);
        let r = run(&ExportRequest {
            accept_questions: true,
            overwrite_foreign: true,
            ..request(root)
        });
        assert_eq!(r.exit_code, 1, "{r:#?}");
        let link = path.symlink_metadata().unwrap();
        assert!(!link.is_file(), "{}: {link:?}", path.display());
        assert_eq!(path.canonicalize().unwrap(), target.canonicalize().unwrap());
        assert_eq!(made(target), BTreeSet::new());
        r
    };
    for c in CASES {
        let d = tempfile::tempdir().unwrap();
        let (root, path) = case(&c, d.path());
        let r = check(&root, &path, &d.path().join("theirs"));
        assert_ne!(r.run, RunTotals::None, "{r:#?}");
        let own = r.files.iter().find(|f| f.path == path).unwrap();
        assert!(own.state.is_failure(), "{own:?}");
    }
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let dds = d.path().join("out/textures/clutter/cup.dds");
    check(&root, &dds, &d.path().join("theirs"));
}

/// Review's gate closes at the last moment: nothing starts and no dialog says so. Catches a command that takes an idle
/// model for one that is done.
#[test]
fn an_idle_model_is_not_a_success() {
    let d = tempfile::tempdir().unwrap();
    let root = also(d.path());
    let (link, elsewhere) = (d.path().join("link"), d.path().join("elsewhere"));
    std::fs::create_dir(&elsewhere).unwrap();
    dir_link(&link, &elsewhere);
    let req = ExportRequest {
        out: Some(link.join("_sdc/deep")),
        ..request(&root)
    };
    let before = made(&root);
    let (r, attempts) = at_the_start(&req, |_| {
        std::fs::remove_dir(&link).unwrap();
        dir_link(&link, &root);
    });
    assert_eq!((attempts, r.exit_code), (1, 1), "{r:#?}");
    assert_eq!(r.run, RunTotals::None);
    let why = r.message.unwrap();
    assert!(why.starts_with("Nothing was exported: "), "{why}");
    assert!(r.files.is_empty());
    assert_eq!(made(&root), before);
    assert_eq!(made(&elsewhere), BTreeSet::new());
}

/// The run plans again when it starts, and a texture added since the check brings a folder nobody asked about: a link into
/// the target mod. In the Vanilla folder it is one the engine copies. Catches a question asked before the run alone.
#[test]
fn a_folder_the_runs_own_plan_brings_is_asked_too() {
    for (make, linked) in [
        (clean as fn(&Path) -> PathBuf, "textures/new"),
        (also, "Mod Vanilla/textures/new"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let (root, out) = (make(d.path()), d.path().join("out"));
        let target = d.path().join("Target");
        std::fs::create_dir_all(&target).unwrap();
        protect(&root, &target);
        let link = out.join(linked);
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        dir_link(&link, &target);
        let mut m = model();
        m.before_export_worker =
            Some(|m| support::flat(&m.root.as_ref().unwrap().join("textures/new/x_n.png")));
        let r = export(&mut m, &request(&root), CancelToken::default(), &mut |_| {});
        assert_eq!(made(&target), BTreeSet::new(), "{linked}: {r:#?}");
        assert_eq!(r.exit_code, 2, "{linked}: {r:#?}");
        let why = r.message.unwrap();
        assert!(why.contains("is the target mod, lies in it"), "{why}");
        let files = made(&out);
        assert!(
            files.iter().all(|f| f.starts_with(out.join("Mod PBR"))),
            "{files:#?}"
        );
    }
}

/// What another program does to a file: its path, and its new text (`None`: gone).
type Edit = (&'static str, Option<&'static str>);

const PNG: &str = "textures/a/wall_n.png";

/// `small` with only the toml files `had` names.
fn with_files(d: &Path, had: &[&str]) -> PathBuf {
    let root = small(d, "", "");
    for name in ["sdc.toml", "sdc-project.toml"] {
        if !had.contains(&name) {
            std::fs::remove_file(root.join(name)).unwrap();
        }
    }
    root
}

/// `n`: another number gives another text.
fn edit(root: &Path, (name, text): Edit, n: usize) {
    let path = root.join(name);
    match text {
        // The size of the flat normal is its content here.
        _ if name == PNG => {
            let size = 16 * n as u32;
            image::ImageBuffer::from_pixel(size, size, image::Rgb([128u8, 128, 255]))
                .save(path)
                .unwrap();
        }
        Some(text) => std::fs::write(path, format!("{text}# {n}\n")).unwrap(),
        None => std::fs::remove_file(path).unwrap(),
    }
}

#[test]
fn gaps_config_is_watched_in_place_of_the_project_file() {
    let d = tempfile::tempdir().unwrap();
    let root = with_files(d.path(), &["sdc.toml"]);
    let other = root.join("another.toml");
    std::fs::write(&other, "").unwrap();
    let mut req = request(&root);
    req.out = Some(d.path().join("out"));
    let mut flags = serde_json::to_value(&req.flags).unwrap();
    flags["config"] = json!(other);
    req.flags = serde_json::from_value(flags).unwrap();
    let (backup, _) =
        sdc_gui::crash_log::write_recovery_one(&root.join("sdc.toml"), "target='vanilla'").unwrap();
    let before = std::fs::read(&backup).unwrap();
    let (r, attempts) = at_the_start(&req, |n| {
        if n == 1 {
            std::fs::write(&other, "# new").unwrap();
        }
    });
    assert_eq!((attempts, r.exit_code), (2, 0), "{r:?}");
    assert!(
        r.recovery.is_empty() && r.recovery_unread.is_empty(),
        "{r:?}"
    );
    assert_eq!(std::fs::read(&backup).unwrap(), before);
    let r = told(&req, &mut |message| {
        if matches!(message, FromProgram::Event(_)) {
            std::fs::write(&other, "# newer").unwrap();
            std::fs::write(root.join("sdc.toml"), "[").unwrap();
        }
    });
    assert_eq!(r.exit_code, 0, "{r:?}");
    assert_eq!(r.changed_on_disk, [other]);
}

const EDITS: [(&[&str], Edit); 7] = [
    (&[], (PNG, None)),
    (&["sdc.toml"], ("sdc.toml", Some(""))),
    (&[], ("sdc.toml", Some(""))),
    (&["sdc.toml"], ("sdc.toml", None)),
    (&["sdc-project.toml"], ("sdc-project.toml", Some(""))),
    (&[], ("sdc-project.toml", Some(""))),
    (&["sdc-project.toml"], ("sdc-project.toml", None)),
];

/// The second attempt opens the project again and exports it as it is then; a second change ends the command with nothing
/// written. Catches a run of the old documents, a retry of the start alone, and one without an end.
#[test]
fn a_change_before_the_start_is_tried_once_more() {
    for (had, change) in EDITS {
        let d = tempfile::tempdir().unwrap();
        let root = with_files(d.path(), had);
        let out = d.path().join("out");
        let req = ExportRequest {
            out: Some(out.clone()),
            ..request(&root)
        };
        let (r, attempts) = at_the_start(&req, |n| {
            if n == 1 {
                edit(&root, change, 2);
            }
        });
        assert_eq!((attempts, r.exit_code), (2, 0), "{change:?}: {r:#?}");
        assert_eq!(listed(&r, NEW), made(&out), "{change:?}");
        assert_eq!(r.changed_on_disk, Vec::<PathBuf>::new());
        if change.0 == PNG {
            let dds = made(&out).into_iter().next().unwrap();
            let size = std::fs::read(dds).unwrap()[12..20].to_vec();
            assert_eq!(size, [32, 0, 0, 0, 32, 0, 0, 0], "the changed texture");
        }

        let d = tempfile::tempdir().unwrap();
        let root = with_files(d.path(), had);
        let out = d.path().join("out");
        let req = ExportRequest {
            out: Some(out.clone()),
            ..request(&root)
        };
        let (r, attempts) = at_the_start(&req, |n| match change {
            (name, None) if name != PNG && n == 2 => edit(&root, (name, Some("")), n),
            _ => edit(&root, change, n + 1),
        });
        assert_eq!((attempts, r.exit_code), (2, 1), "{change:?}: {r:#?}");
        assert_eq!(r.run, RunTotals::None, "{change:?}");
        let why = r.message.unwrap();
        assert!(why.contains("changed"), "{why}");
        assert!(r.files.is_empty());
        assert_eq!(made(&out), BTreeSet::new(), "{change:?}");
    }

    // Choices the first attempt made, which wait to be saved, are no question when the project is opened again.
    let d = tempfile::tempdir().unwrap();
    let root = saved(support::pbr_ready(d.path()));
    let req = ExportRequest {
        accept_questions: true,
        ..request(&root)
    };
    let toml = root.join("sdc.toml");
    let (r, attempts) = at_the_start(&req, |n| {
        if n == 1 {
            let text = std::fs::read_to_string(&toml).unwrap();
            std::fs::write(&toml, text + "# 2\n").unwrap();
        }
    });
    assert_eq!((attempts, r.exit_code), (2, 1), "{r:#?}");
    assert!(!r.choices.is_empty(), "guard");
    assert_eq!(listed(&r, NEW), made(&d.path().join("export")));

    // The new text counts for everything the first look decided.
    let d = tempfile::tempdir().unwrap();
    let root = with_files(d.path(), &["sdc.toml"]);
    let out = d.path().join("out");
    let req = ExportRequest {
        out: Some(out.clone()),
        ..request(&root)
    };
    let bad = ("sdc.toml", Some("preset = \"nobody\"\n"));
    let (r, attempts) = at_the_start(&req, |n| edit(&root, bad, n));
    assert_eq!((attempts, r.exit_code), (1, 2), "{r:#?}");
    assert!(r.message.unwrap().contains("preset = nobody"));
    assert_eq!(made(&out), BTreeSet::new());
}

/// The run has the text it was started with. Catches a second run, a file that is saved over, and a change that is not said.
#[test]
fn a_toml_file_changed_during_the_run_is_reported() {
    for (had, change) in EDITS.into_iter().filter(|(_, e)| e.0 != PNG) {
        let d = tempfile::tempdir().unwrap();
        let root = with_files(d.path(), had);
        let out = d.path().join("out");
        let req = ExportRequest {
            out: Some(out.clone()),
            ..request(&root)
        };
        let (mut events, mut opened) = (0, 0);
        let mut last = None;
        let r = told(&req, &mut |said| match said {
            FromProgram::Event(_) => {
                if events == 0 {
                    edit(&root, change, 2);
                }
                events += 1;
            }
            FromProgram::Progress { phase, .. } => {
                let new = last.replace(*phase) != Some(*phase);
                opened += usize::from(new && *phase == RunPhase::Opening);
            }
            _ => {}
        });
        assert!(events > 0, "guard");
        assert_eq!((opened, r.exit_code), (1, 0), "{change:?}: {r:#?}");
        assert_eq!(r.changed_on_disk, [root.join(change.0)]);
        assert_eq!(listed(&r, NEW), made(&out));
        let now = std::fs::read_to_string(root.join(change.0)).ok();
        assert_eq!(now, change.1.map(|text| format!("{text}# 2\n")));
    }
}

/// Every file of `before`, which a cancelled run of `root` made, has its hash in the manifest of its folder or in
/// `generated.json`, and a run without a cancel finds it as Tessalith's.
#[track_caller]
fn all_recorded(root: &Path, before: &BTreeSet<PathBuf>) -> ExportResult {
    // Looked up before the second run, which adopts equal bytes and would mend a record that is missing.
    let sidecar = std::fs::read(root.join("_sdc/generated.json")).unwrap_or_default();
    let sidecar: serde_json::Value = serde_json::from_slice(&sidecar).unwrap_or_default();
    for path in before {
        let sha = sha256_hex(&std::fs::read(path).unwrap());
        if path.extension().is_some_and(|e| e == "dds") {
            let mut above = path.ancestors();
            let folder = above.find(|p| p.join("_sdc").is_dir()).unwrap();
            let records = Manifest::at(folder).read().unwrap();
            let own = &records[&output_key(folder, path)];
            assert_eq!(own.output_sha256.as_ref(), Some(&sha), "{path:?}");
        } else {
            let own = &sidecar["pgp_json_sha256"][record_key(path)];
            assert_eq!(own, &json!(sha), "{path:?}: {sidecar:#}");
        }
    }
    let r = run(&request(root));
    assert_eq!(r.exit_code, 0, "{r:#?}");
    for path in before {
        let own = r.files.iter().find(|f| &f.path == path);
        assert_eq!(own.unwrap().state, FileState::Current, "{r:#?}");
    }
    r
}

/// Exit 1 wherever the cancel comes, up to the last message, and every file that was published is recorded. Catches a cancel
/// during the opening or the check that starts a run, a code read before the last part, and an abandoned run.
#[test]
fn a_cancel_is_never_lost() {
    let (mut n, mut started, mut ended) = (0, 0, 0);
    loop {
        let d = tempfile::tempdir().unwrap();
        let root = small(
            d.path(),
            "",
            &project("export_folder", &d.path().join("out"), ""),
        );
        let (cancel, at) = (CancelToken::default(), Cell::new(0));
        let r = export(&mut model(), &request(&root), cancel.clone(), &mut |_| {
            if at.replace(at.get() + 1) == n {
                cancel.cancel();
            }
        });
        if !cancel.is_cancelled() {
            assert_eq!(r.exit_code, 0, "{r:#?}");
            break;
        }
        assert_eq!(r.exit_code, 1, "message {n}: {r:#?}");
        assert!(r.message.unwrap().contains("cancelled"), "message {n}");
        let files = made(&d.path().join("out"));
        match r.run {
            RunTotals::None => assert_eq!((files.len(), r.files.len()), (0, 0)),
            _ => started += 1,
        }
        ended += files.len();
        all_recorded(&root, &files);
        n += 1;
    }
    assert!(started > 1 && started < n, "guard: {started} of {n}");
    assert!(ended > 0, "guard: some cancels came after the file");
}

/// Set before the command starts, or while it compares the toml files for the last time: nothing starts, and the hair JSON,
/// which is written after any end of a run, is not replaced. Catches a token that is asked only before the comparison, and
/// one that is asked for the first time once the folder is open.
#[test]
fn a_cancel_before_the_start_starts_nothing() {
    let d = tempfile::tempdir().unwrap();
    let (root, json) = lost_hair(d.path(), "");
    std::fs::write(&json, b"mine").unwrap();
    let req = ExportRequest {
        overwrite_foreign: true,
        ..request(&root)
    };
    let before = disk(d.path());
    let (mut m, cancel) = (model(), CancelToken::default());
    cancel.cancel();
    let read = Arc::new(AtomicBool::new(false));
    let hooks = ["sdc.toml", "sdc-project.toml"].map(|name| {
        let read = read.clone();
        engine::publish::on_read(&root.join(name), move || read.store(true, Ordering::SeqCst))
    });
    let r = export(&mut m, &req, cancel, &mut |said| panic!("{said:?}"));
    drop(hooks);
    assert!(!read.load(Ordering::SeqCst), "a toml file was read");
    assert_eq!((r.exit_code, &r.run), (1, &RunTotals::None), "{r:#?}");
    assert!(m.root.is_none());
    assert_eq!(disk(d.path()), before);

    // From the message before the run on: the cancel comes with it, or with the last look at `sdc-project.toml`.
    for with_the_message in [true, false] {
        let (cancel, armed) = (CancelToken::default(), Arc::new(AtomicBool::new(false)));
        let after = Arc::new(AtomicUsize::new(0));
        let hooks = ["sdc.toml", "sdc-project.toml"].map(|name| {
            let (cancel, armed, after) = (cancel.clone(), armed.clone(), after.clone());
            engine::publish::on_read(&root.join(name), move || {
                if cancel.is_cancelled() {
                    after.fetch_add(1, Ordering::SeqCst);
                }
                if armed.load(Ordering::SeqCst) && name == "sdc-project.toml" {
                    cancel.cancel();
                }
            })
        });
        let r = export(&mut model(), &req, cancel.clone(), &mut |said| {
            if let FromProgram::Progress { phase, .. } = said {
                let last = phase == RunPhase::Converting;
                armed.store(last, Ordering::SeqCst);
                if last && with_the_message {
                    cancel.cancel();
                }
            }
        });
        drop(hooks);
        assert!(cancel.is_cancelled(), "guard: {r:#?}");
        assert_eq!((r.exit_code, &r.run), (1, &RunTotals::None), "{r:#?}");
        assert_eq!(after.load(Ordering::SeqCst), 0, "a toml file was read");
        assert_eq!(std::fs::read(&json).unwrap(), b"mine");
        assert_eq!(disk(d.path()), before);
    }
}

/// A folder of the project that can't be read is named and makes the export partial; the rest is written. Here it is a link
/// that leads nowhere. Catches an exit code from the engine's counts, which leave it out.
#[test]
fn an_unreadable_source_folder_exits_1() {
    for (make, also) in [(clean as fn(&Path) -> PathBuf, false), (also, true)] {
        let d = tempfile::tempdir().unwrap();
        let root = make(d.path());
        assert_eq!(run(&request(&root)).exit_code, 0, "guard");
        let (gone, link) = (d.path().join("gone"), root.join("textures/more"));
        std::fs::create_dir(&gone).unwrap();
        dir_link(&link, &gone);
        std::fs::remove_dir(&gone).unwrap();
        let r = run(&request(&root));
        assert_eq!(r.exit_code, 1, "{r:#?}");
        listed(&r, &[FileState::Current]);
        assert_eq!(matches!(r.run, RunTotals::Also(_)), also);
        let totals = serde_json::to_string(&r.run).unwrap();
        assert!(
            totals.contains("unreadable") && totals.contains("more"),
            "{totals}"
        );
    }
}

/// A texture that fails before it is planned: its rows have its set in every folder. Catches sets known from the planned
/// jobs alone.
#[test]
fn a_failed_file_has_its_set() {
    for (make, folders) in [(clean as fn(&Path) -> PathBuf, 1), (also, 2)] {
        let d = tempfile::tempdir().unwrap();
        let root = make(d.path());
        std::fs::write(root.join("textures/clutter/cup.png"), b"").unwrap();
        let r = run(&request(&root));
        assert_eq!(r.exit_code, 1, "{r:#?}");
        let failed = r.files.iter().filter(|f| f.state == FileState::Failed);
        let failed: Vec<_> = failed.collect();
        assert_eq!(failed.len(), folders, "{r:#?}");
        for f in failed {
            assert!(f.path.ends_with("textures/clutter/cup.dds"), "{f:?}");
            assert_eq!(f.set.as_deref(), Some("textures/clutter/cup"), "{f:?}");
            assert!(f.why.is_some());
        }
    }
}

thread_local!(static ASKS: Cell<usize> = const { Cell::new(0) });

/// A borrowed texture on a slow share: whether it is there is one look, its bytes are another, and the token is asked
/// before each. With the texture gone only the first is left. Catches a cancel that waits for a file to be read.
#[test]
fn the_token_is_asked_before_a_borrowed_texture_is_read() {
    let d = tempfile::tempdir().unwrap();
    let (m, lent, _) = crate::pbr_export::vanilla_borrow(d.path());
    let req = ExportRequest {
        accept_questions: true,
        ..request(&saved(m))
    };
    run(&req);
    let req = ExportRequest {
        dry_run: true,
        ..req
    };
    let copy = |r: &ExportResult| {
        let mut copies = r.planned.iter().filter(|f| f.kind == FileKind::Copy);
        copies.next().unwrap().state.clone()
    };
    let asks = || {
        let mut m = model();
        m.before_look = Some(|_| ASKS.set(ASKS.get() + 1));
        ASKS.set(0);
        let r = export(&mut m, &req, CancelToken::default(), &mut |_| {});
        (copy(&r), ASKS.get())
    };
    let (state, there) = asks();
    assert_eq!(state, OutputState::Current, "guard: it was read");
    std::fs::remove_file(&lent).unwrap();
    let (state, gone) = asks();
    assert!(matches!(state, OutputState::DecidedByRun(_)), "{state:?}");
    assert_eq!(there, gone + 1);
}

/// The same at the places no message marks: a file of each folder of an Also export, before the JSON, in one JSON file and
/// before the walk.
#[test]
fn a_cancel_inside_the_run_is_never_lost() {
    let after = |file: &'static str| {
        move |out: &Path, _: &mut AppModel, cancel: &CancelToken| {
            let cancel = cancel.clone();
            let hook = engine::publish::on_after_publish(&out.join(file), move || cancel.cancel());
            Box::new(hook) as Box<dyn std::any::Any>
        }
    };
    type At = Box<dyn Fn(&Path, &mut AppModel, &CancelToken) -> Box<dyn std::any::Any>>;
    let places: [(&str, At); 8] = [
        (
            "worker",
            Box::new(|_, m, _| {
                m.before_export_worker = Some(|m| m.export_mode.as_ref().unwrap().cancel.cancel());
                Box::new(())
            }),
        ),
        ("PBR", Box::new(after("Mod PBR/textures/pbr/arm/steel.dds"))),
        (
            "Vanilla",
            Box::new(after("Mod Vanilla/textures/arm/steel.dds")),
        ),
        ("CM", Box::new(after("Mod CM/textures/arm/steel_m.dds"))),
        ("JSON", Box::new(after("Mod PBR/PBRNIFPatcher/Mod.json"))),
        (
            "look",
            Box::new(|_, m, _| {
                m.before_look = Some(|m| m.export_mode.as_ref().unwrap().cancel.cancel());
                Box::new(())
            }),
        ),
        (
            "finishers",
            Box::new(|_, m, cancel| {
                let cancel = cancel.clone();
                m.before_finishers = Some(Box::new(move |_| cancel.cancel()));
                Box::new(())
            }),
        ),
        (
            "walk",
            Box::new(|_, m, cancel| {
                let cancel = cancel.clone();
                m.before_walk = Some(Box::new(move |_| cancel.cancel()));
                Box::new(())
            }),
        ),
    ];
    for (place, at) in places {
        let d = tempfile::tempdir().unwrap();
        let root = also(d.path());
        let out = d.path().join("out");
        let (mut m, cancel) = (model(), CancelToken::default());
        let _held = at(&out, &mut m, &cancel);
        let r = export(&mut m, &request(&root), cancel.clone(), &mut |_| {});
        assert!(cancel.is_cancelled(), "guard: {place}: {r:#?}");
        assert_eq!(r.exit_code, 1, "{place}: {r:#?}");
        assert_eq!(matches!(r.run, RunTotals::None), place == "look", "{r:#?}");
        let files = made(&out);
        let state = |f: &&FileOutcome| !f.state.is_failure();
        let done: BTreeSet<PathBuf> = (r.files.iter().filter(state))
            .map(|f| f.path.clone())
            .collect();
        assert_eq!(done, files, "{place}: {r:#?}");
        let json = files.iter().any(|f| f.ends_with("Mod.json"));
        assert_eq!(json, matches!(place, "JSON" | "walk"), "{place}");
        let full = all_recorded(&root, &files);
        if place == "PBR" {
            // What the folder still lacked is listed as cancelled.
            let pbr = out.join("Mod PBR");
            let dds = |f: &&FileOutcome| f.kind == FileKind::Dds && f.path.starts_with(&pbr);
            for f in full.files.iter().filter(dds) {
                let own = r.files.iter().find(|o| o.path == f.path);
                let own = own.unwrap_or_else(|| panic!("{f:?}: {r:#?}"));
                let there = files.contains(&f.path);
                assert_eq!(own.state == FileState::Cancelled, !there, "{own:?}");
            }
        }
    }
}

/// The run's own code is 0 in this and the next two tests. Catches an exit code from the engine's totals.
#[test]
fn a_kept_json_alone_exits_1() {
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let json = d.path().join("out/PBRNIFPatcher/Mod.json");
    std::fs::create_dir_all(json.parent().unwrap()).unwrap();
    std::fs::write(&json, b"mine").unwrap();
    let r = run(&request(&root));
    let kept: Vec<_> = r.files.iter().filter(|f| f.state.is_failure()).collect();
    assert!(matches!(kept[..], [f] if f.path == json), "{r:#?}");
    assert!(r.omissions.is_empty() && r.record_failures.is_empty());
    assert!(matches!(&r.run, RunTotals::Plain { .. }));
    assert_eq!(r.exit_code, 1);
    std::fs::remove_file(&json).unwrap();
    assert_eq!(run(&request(&root)).exit_code, 0, "guard");
}

/// An entry with a texture of a set outside the run, which goes while the export runs.
#[test]
fn a_left_out_entry_alone_exits_1() {
    const STEEL: &str = "textures/pbr/arm/steel";
    const BRASS: &str = "textures/pbr/arm/brass";
    let d = tempfile::tempdir().unwrap();
    let arm = d.path().join("mods/Mod/textures/pbr/arm");
    std::fs::create_dir_all(&arm).unwrap();
    // The JSON is still written, for the second set.
    for set in ["brass", "tin"] {
        support::flat_png(&arm, &format!("{set}.png"), [90, 80, 20]);
        support::flat_png(&arm, &format!("{set}_rmaos.png"), [128, 255, 200]);
    }
    let mut m = crate::also_export::project(d.path());
    let normal = format!("{STEEL}_n.png");
    let path = member_game_path(&m, &normal).unwrap();
    m.edit_docs("slot", None, true, |_, s| {
        s.set_slot(BRASS, 2, Some(&path), Some(&SlotSource::File(normal)))
    });
    idle_long(&mut m);
    crate::file_outcomes::export(&mut m);
    m.move_to_group(&[STEEL.into()], GroupTarget::New("Out".into()))
        .unwrap();
    m.set_group_excluded("Out", true).unwrap();
    let root = saved(m);
    let r = run(&request(&root));
    assert_eq!(r.exit_code, 0, "guard: {r:#?}");

    let files = made(&d.path().join("out"));
    let normal = files.iter().find(|p| p.ends_with("steel_n.dds"));
    let normal = normal.unwrap_or_else(|| panic!("{files:#?}")).clone();
    let mut m = model();
    m.before_finishers = Some(Box::new(move |_| std::fs::remove_file(&normal).unwrap()));
    let r = export(&mut m, &request(&root), CancelToken::default(), &mut |_| {});
    let left: Vec<_> = r.omissions.iter().filter(|o| o.failure).collect();
    assert!(matches!(left[..], [o] if o.set == BRASS), "{r:#?}");
    assert!(!r.files.iter().any(|f| f.state.is_failure()), "{r:#?}");
    assert!(r.record_failures.is_empty());
    assert_eq!(r.exit_code, 1);
}

#[test]
fn a_record_failure_alone_exits_1() {
    if cfg!(not(windows)) {
        eprintln!("skipped: `FileLock` locks on Windows only");
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    std::fs::create_dir_all(root.join("_sdc")).unwrap();
    let lock = root.join("_sdc/generated.lock");
    let held = engine::publish::FileLock::take(&lock, Duration::ZERO).unwrap();
    assert!(held.is_some(), "guard: free");
    let r = run(&request(&root));
    listed(&r, NEW);
    assert!(r.omissions.is_empty());
    let [lost] = &r.record_failures[..] else {
        panic!("{r:#?}");
    };
    assert!(lost.path.ends_with("Mod.json"), "{lost:?}");
    assert_eq!(r.exit_code, 1);
}

/// Note SJ: a records folder that turns into a link into the target mod during the run takes no hash, and the command
/// says which files lost theirs.
#[test]
fn a_records_folder_barred_during_the_run_fails_the_export_and_names_the_files() {
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::hair_json::project(d.path(), true);
    let target = d.path().join("mods/target");
    std::fs::create_dir_all(target.join("records")).unwrap();
    m.set_target_mod(Some(target.clone())).unwrap();
    m.save().unwrap();
    let (root, out) = (m.root.clone().unwrap(), m.export_root());
    drop(m);
    let records = root.join("_sdc");
    let behind = target.join("records");
    let before = disk(&target);
    let mut m = model();
    m.before_finishers = Some(Box::new(move |_| {
        if records.exists() {
            std::fs::remove_dir_all(&records).unwrap();
        }
        dir_link(&records, &behind);
    }));
    let req = ExportRequest {
        out: Some(out),
        ..request(&root)
    };
    let r = export(&mut m, &req, CancelToken::default(), &mut |_| {});
    assert_eq!(disk(&target), before, "{r:#?}");
    assert_eq!(r.exit_code, 1, "{r:#?}");
    let named = r.record_failures.iter();
    assert!(
        named
            .clone()
            .any(|f| f.path.extension().is_some_and(|e| e == "json")),
        "{r:#?}"
    );
    assert!(
        named.clone().all(|f| f.why.contains("target mod")),
        "{r:#?}"
    );
}

/// D351: the run ends with 1 for a JSON whose hash it can't record, so the dry run does too: a folder in the lock's
/// place, on a first export and over its own files, and U+FFFD in the export path.
#[test]
fn a_dry_run_says_when_a_json_hash_cant_be_recorded() {
    let mut got = vec![];
    for case in ["lock", "lock over an export", "U+FFFD"] {
        let d = tempfile::tempdir().unwrap();
        let root = clean(d.path());
        let lock = root.join("_sdc/generated.lock");
        let mut req = request(&root);
        if case == "U+FFFD" {
            req.out = Some(d.path().join("out\u{fffd}"));
        } else {
            if case == "lock over an export" {
                assert_eq!(run(&req).exit_code, 0);
                let _ = std::fs::remove_file(&lock);
            }
            std::fs::create_dir_all(&lock).unwrap();
        }
        let said = dry(&req);
        let why = said
            .blocks
            .iter()
            .map(|b| b.text.clone())
            .collect::<String>();
        let r = run(&req);
        got.push((case, said.exit_code, r.exit_code, why.contains("record")));
    }
    let want = |case| (case, 1, 1, true);
    assert_eq!(got, ["lock", "lock over an export", "U+FFFD"].map(want));
}

/// D343: the excluded set is the only one with an entry, and a broken link leaves it out, so no PGPatcher JSON is due.
#[test]
fn a_json_that_is_not_due_is_not_asked_about() {
    const STEEL: &str = "textures/pbr/arm/steel";
    let d = tempfile::tempdir().unwrap();
    let mut m = crate::also_export::project(d.path());
    let source = SlotSource::File("textures/pbr/arm/gone_f.png".into());
    m.edit_docs("link", None, true, |_, s| {
        s.set_slot(STEEL, 7, Some(r"textures\gone_f.dds"), Some(&source))
    });
    let root = saved(m);
    std::fs::create_dir_all(d.path().join("out/PBRNIFPatcher/Mod.json")).unwrap();
    let due = dry(&request(&root)).blocks;
    assert!(
        due.iter().any(|b| b.text.contains("Mod.json")),
        "guard: {due:#?}"
    );
    let toml = root.join("sdc-project.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    let group = format!("\n[[groups]]\nname = \"g\"\nexcluded = true\nsets = [{STEEL:?}]\n");
    std::fs::write(&toml, text + &group).unwrap();
    let said = dry(&request(&root));
    assert_eq!(
        (said.exit_code, &said.blocks[..]),
        (0, &[][..]),
        "{said:#?}"
    );
    let r = run(&request(&root));
    assert_eq!(r.exit_code, 0, "{r:#?}");
}

/// D349: an Also folder `v` beside a source folder `v`, so that a failed `v/textures/...` of the PBR phase and a failed
/// `textures/...` of the Vanilla phase have one job key. Each row names its own set.
#[test]
fn a_failed_file_has_the_set_of_its_own_phase() {
    let d = tempfile::tempdir().unwrap();
    let root = also(d.path());
    let toml = root.join("sdc.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(&toml, format!("{text}\n[export.names]\nvanilla = \"v\"\n")).unwrap();
    for folder in ["textures/clutter", "v/textures/clutter"] {
        std::fs::create_dir_all(root.join(folder)).unwrap();
        std::fs::write(root.join(folder).join("cup.png"), b"").unwrap();
    }
    let r = run(&request(&root));
    let failed = r.files.iter().filter(|f| f.state == FileState::Failed);
    assert!(failed.clone().count() >= 4, "{r:#?}");
    for f in failed {
        let below = |folder: &str| f.path.strip_prefix(d.path().join("out").join(folder)).ok();
        let own = below("v").or_else(|| below("Mod PBR"));
        let own = own.map(|p| p.with_extension("").to_string_lossy().replace('\\', "/"));
        assert_eq!(f.set, own, "{f:?}");
    }
}

const STEEL: &str = "textures/pbr/arm/steel";

fn exclude_steel(root: &Path) {
    let toml = root.join("sdc-project.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    let group = format!("\n[[groups]]\nname = \"g\"\nexcluded = true\nsets = [{STEEL:?}]\n");
    std::fs::write(&toml, text + &group).unwrap();
}

/// D351: a run that writes and adopts no JSON file records none, so a hash that can't be recorded stops nothing: the
/// entry is left out, or the JSON is someone else's and kept.
#[test]
fn no_record_is_asked_of_a_json_that_is_not_written() {
    let mut got = vec![];
    for case in ["left out, lock", "left out, U+FFFD", "kept, lock"] {
        let d = tempfile::tempdir().unwrap();
        let root = clean(d.path());
        let mut req = request(&root);
        let out = d.path().join(if case.ends_with("U+FFFD") {
            "out\u{fffd}"
        } else {
            "out"
        });
        req.out = Some(out.clone());
        let cup = out.join("textures/clutter/cup.dds");
        if case.starts_with("kept") {
            assert_eq!(run(&req).exit_code, 0);
            std::fs::write(out.join("PBRNIFPatcher/Mod.json"), b"[]").unwrap();
            std::fs::remove_file(&cup).unwrap();
            let _ = std::fs::remove_file(root.join("_sdc/generated.lock"));
        } else {
            exclude_steel(&root);
        }
        if case.ends_with("lock") {
            std::fs::create_dir_all(root.join("_sdc/generated.lock")).unwrap();
        }
        let before = disk(d.path());
        let said = dry(&req);
        assert_eq!(
            disk(d.path()),
            before,
            "{case}: the dry run changed the disk"
        );
        let r = run(&req);
        got.push((case, said.exit_code, r.exit_code, cup.is_file()));
    }
    let want = |(case, code)| (case, code, code, true);
    let all = [
        ("left out, lock", 0),
        ("left out, U+FFFD", 0),
        ("kept, lock", 1),
    ];
    assert_eq!(got, all.map(want));
}

/// D343: a link in the JSON's folder leads into the target mod. It counts only when the JSON is due, for the dry run and
/// for the run alike.
#[test]
fn the_folder_of_a_json_that_is_not_due_is_not_guarded() {
    let mut got = vec![];
    for second in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let mut m = crate::also_export::project(d.path());
        let source = SlotSource::File("textures/pbr/arm/gone_f.png".into());
        m.edit_docs("link", None, true, |_, s| {
            s.set_slot(STEEL, 7, Some(r"textures\gone_f.dds"), Some(&source))
        });
        let target = d.path().join("mods/target");
        std::fs::create_dir_all(&target).unwrap();
        m.set_target_mod(Some(target.clone())).unwrap();
        let root = saved(m);
        exclude_steel(&root);
        if second {
            let arm = root.join("textures/pbr/arm");
            for tail in ["", "_n", "_rmaos"] {
                let from = arm.join(format!("steel{tail}.png"));
                std::fs::copy(from, arm.join(format!("brass{tail}.png"))).unwrap();
            }
        }
        std::fs::create_dir_all(d.path().join("out")).unwrap();
        dir_link(&d.path().join("out/PBRNIFPatcher"), &target);
        let said = dry(&request(&root));
        let r = run(&request(&root));
        assert_eq!(
            disk(&target).len(),
            1,
            "written into the target mod: {r:#?}"
        );
        got.push((second, said.exit_code, r.exit_code));
    }
    assert_eq!(got, [(false, 0, 0), (true, 2, 2)]);
}

/// The exit code a dry run promises is the run's, over each mix of: an earlier export (none, its JSON as Tessalith left
/// it, or edited since), the one set with an entry excluded, its link broken, and a folder in the lock's place.
#[test]
fn a_dry_run_ends_as_the_run_does_in_every_small_project() {
    let mut wrong = vec![];
    for n in 0..24 {
        let (earlier, excluded, broken, lock) = (n / 8, n & 4 != 0, n & 2 != 0, n & 1 != 0);
        let d = tempfile::tempdir().unwrap();
        let root = clean(d.path());
        let json = d.path().join("out/PBRNIFPatcher/Mod.json");
        if earlier > 0 {
            assert_eq!(run(&request(&root)).exit_code, 0);
            if earlier == 2 {
                std::fs::write(&json, b"[]").unwrap();
            }
        }
        // Behind the earlier export, which the link would block.
        if broken {
            let mut m = support::opened_as_the_app(root.clone(), d.path().join("out"));
            let source = SlotSource::File("textures/pbr/arm/gone_f.png".into());
            m.edit_docs("link", None, true, |_, s| {
                s.set_slot(STEEL, 7, Some(r"textures\gone_f.dds"), Some(&source))
            });
            saved(m);
        }
        if excluded {
            exclude_steel(&root);
        }
        if lock {
            let lock = root.join("_sdc/generated.lock");
            let _ = std::fs::remove_file(&lock);
            std::fs::create_dir_all(lock).unwrap();
        }
        let said = dry(&request(&root));
        let r = run(&request(&root));
        // Each of the four bites on its own, so that the mixes are not one project over again.
        let why: String = said.blocks.iter().map(|b| b.text.as_str()).collect();
        match n {
            1 => assert!(why.contains("generated.lock"), "{said:#?}"),
            2 => assert!(why.contains("slot 7"), "{said:#?}"),
            5 => assert_eq!(r.exit_code, 0, "{r:#?}"),
            16 => assert_eq!(r.exit_code, 1, "{r:#?}"),
            _ => {}
        }
        if said.exit_code != r.exit_code {
            let case = (earlier, excluded, broken, lock);
            wrong.push((case, said.exit_code, r.exit_code, r.message));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_blocked_record_fails_even_when_the_bytes_depend_on_the_run() {
    use FileKind::{Copy, CsSkin, Hair};
    let mut codes = vec![];
    for c in CASES
        .iter()
        .filter(|c| matches!(c.kind, CsSkin | Hair | Copy))
    {
        let d = tempfile::tempdir().unwrap();
        let mut m = (c.open)(d.path());
        if c.kind == Copy {
            support::decide_all(&mut m);
        }
        idle_long(&mut m);
        m.save().unwrap();
        let root = m.root.clone().unwrap();
        let req = ExportRequest {
            accept_questions: true,
            ..request(&root)
        };
        let lock = root.join("_sdc/generated.lock");
        if c.kind == Copy {
            let first = run(&req);
            assert_eq!(first.exit_code, 0, "{first:#?}");
            (c.change)(&mut m);
            idle_long(&mut m);
            std::fs::remove_file(&lock).unwrap();
        }
        let preview = dry(&req);
        assert_eq!(preview.exit_code, 0, "{preview:#?}");
        assert!(preview
            .planned
            .iter()
            .any(|f| f.kind == c.kind && matches!(f.state, OutputState::DecidedByRun(_))));
        std::fs::create_dir_all(&lock).unwrap();
        codes.push((c.kind, dry(&req).exit_code, run(&req).exit_code));
    }
    assert_eq!(codes, [(CsSkin, 1, 1), (Hair, 1, 1), (Copy, 1, 1)]);
}

#[test]
fn trial_sources_inside_the_output() {
    for older in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let root = small(
            d.path(),
            "[files.'textures/a/wall_n.png']\nsubtype = 'normal'\n",
            "",
        );
        let out = root.join("textures");
        std::fs::write(out.join("second.EXR"), b"").unwrap();
        std::fs::write(out.join("old.dds"), b"").unwrap();
        if older {
            std::fs::write(root.join("older.dds"), b"").unwrap();
        }
        let m = crate::command_check::headless(&root, Some(&out));
        assert!(m.unmatched_keys.is_empty(), "{:?}", m.unmatched_keys);
        assert!(sdc_gui::model::bottom::problems(&m)
            .iter()
            .any(|p| p.text.contains("2 source images")));
        let r = run(&ExportRequest {
            out: Some(out),
            ..request(&root)
        });
        assert_eq!(r.exit_code, if older { 0 } else { 1 }, "{r:#?}");
        let text = format!("{:?} {:?} {:?}", r.blocks, r.notes, r.run);
        assert!(
            text.contains("2 source images")
                && text.contains("textures")
                && text
                    .matches("choose an output folder without your sources")
                    .count()
                    == 1,
            "{r:#?}"
        );
        assert!(
            !text.contains("matches no file") && !text.contains("Put the source"),
            "{text}"
        );
    }
}

#[test]
fn jobs_and_memory_reach_every_plan_and_phase() {
    let d = tempfile::tempdir().unwrap();
    let root = also(d.path());
    let mut raw = serde_json::to_value(request(&root)).unwrap();
    raw["flags"] = json!({"jobs": 2, "mem_budget": 536870912, "validate":true, "property":[]});
    let req = serde_json::from_value(raw).unwrap();
    let session = support::session();
    let (send, seen) = std::sync::mpsc::channel();
    session.cache().plan_requests.set(send).unwrap();
    let mut m = AppModel::new(GuiSettings::default(), None, session);
    let r = export(&mut m, &req, CancelToken::default(), &mut |_| {});
    assert_eq!(r.exit_code, 0, "{r:#?}");
    let plans: Vec<_> = seen.try_iter().collect();
    assert!(plans[0].plan_only);
    for plan in &plans {
        assert_eq!((plan.jobs, plan.mem_budget), (2, 536870912));
        if !plan.plan_only {
            assert!(plan.validate);
        }
    }
    for name in ["Mod PBR", "Mod Vanilla", "Mod CM"] {
        assert!(
            plans
                .iter()
                .any(|p| !p.plan_only && p.output_root.ends_with(name)),
            "{name}"
        );
    }
}

#[test]
fn the_plan_with_flags_is_what_the_run_does() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path();
    let root = small(
        dir,
        "target = 'cs'",
        &project("export_folder", &dir.join("out"), ""),
    );
    let mut raw = serde_json::to_value(request(&root)).unwrap();
    raw["settings"] =
        json!({"target":"vanilla","preset":null,"set":["file:**/wall_n.png.mips.levels=none"]});
    let req = serde_json::from_value(raw).unwrap();
    let (plan, code) = foretold(dir, &req);
    assert_eq!((plan.len(), code), (1, 0));
    let files = records(&dir.join("out"));
    let profile = &files[0].1["profile"];
    assert_eq!(profile["target"], "vanilla", "{profile}");
    assert_eq!(profile["mips"]["levels"], "none");
}

fn selected(req: ExportRequest, files: &[&str]) -> ExportRequest {
    let mut raw = serde_json::to_value(&req).unwrap();
    raw["files"] = json!(files.iter().map(|s| req.folder.join(s)).collect::<Vec<_>>());
    serde_json::from_value(raw).unwrap()
}

#[test]
fn a_dry_run_of_files_is_what_the_run_does() {
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let req = selected(request(&root), &["textures/clutter/cup.png"]);
    let preview = dry(&req);
    assert!(preview.entries.is_empty(), "{:?}", preview.entries);
    let (plan, code) = foretold(d.path(), &req);
    assert_eq!(code, 0);
    assert_eq!(plan.len(), 2, "{plan:?}");
    assert!(plan
        .keys()
        .all(|f| f.ends_with("cup.dds") || f.ends_with("cup_n.dds")));
}

#[test]
fn a_file_in_no_set_exits_2() {
    for excluded in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let root = clean(d.path());
        if excluded {
            exclude_steel(&root);
        } else {
            let path = root.join("sdc-project.toml");
            let text = std::fs::read_to_string(&path).unwrap();
            std::fs::write(
                &path,
                text.replacen(
                    "[project]",
                    "[project]\nno_set=['textures/pbr/arm/steel.png']",
                    1,
                ),
            )
            .unwrap();
        }
        let before = disk(d.path());
        let r = run(&selected(request(&root), &["textures/pbr/arm/steel.png"]));
        assert_eq!(r.exit_code, 2, "{r:?}");
        assert!(r.message.unwrap().contains("steel.png"));
        assert_eq!(disk(d.path()), before);
    }
}

#[test]
fn a_lender_comes_along() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, normal, copy) = crate::pbr_export::vanilla_borrow(d.path());
    let leaf = m
        .items
        .iter()
        .find(|i| i.name == "leaf.png")
        .unwrap()
        .key
        .clone();
    m.decide(
        &leaf,
        sdc_gui::model::Answer::Alpha(engine::config::AlphaPolicy::Cutout),
    );
    for key in [&leaf[..], "landscape/rock01.png"] {
        idle_long(&mut m);
        m.decide(
            key,
            sdc_gui::model::Answer::Acknowledge(engine::codes::Code::CfgUnavailable),
        );
    }
    let root = saved(m);
    let r = run(&selected(request(&root), &[&leaf]));
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert!(normal.exists() && copy.exists());
    assert!(
        r.files.iter().all(|f| f.path.ends_with("leaf.dds")
            || f.path == copy
            || f.path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("rock01")),
        "{r:#?}"
    );
    assert_eq!(
        r.files
            .iter()
            .filter_map(|f| f.set.as_ref())
            .collect::<BTreeSet<_>>()
            .len(),
        2
    );
}

#[test]
fn the_folder_is_the_real_one() {
    for flag in [true, false] {
        let d = tempfile::tempdir().unwrap();
        let root = also(d.path());
        let loc = d.path().join("location");
        let path = root.join("sdc-project.toml");
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(
            &path,
            text.replacen("[project]\n", &project("also_location", &loc, ""), 1),
        )
        .unwrap();
        let mut req = selected(request(&root), &["textures/clutter/cup.png"]);
        req.out = flag.then(|| d.path().join("given"));
        let pbr = req.out.as_ref().unwrap_or(&loc).join("Mod PBR");
        let r = run(&req);
        assert_eq!(r.roots.as_slice(), std::slice::from_ref(&pbr), "{r:?}");
        assert_eq!(r.exit_code, 0, "{r:?}");
        assert!(pbr.join("textures/clutter/cup.dds").exists());
        assert!(r
            .files
            .iter()
            .all(|f| f.path.starts_with(&pbr) && f.set.as_deref() == Some("textures/clutter/cup")));
        crate::command_check::protect(&root, &pbr);
        let r = run(&req);
        assert_eq!(r.exit_code, 2, "{r:?}");
        assert!(r.message.unwrap().contains("target mod"));
    }
}

#[test]
fn a_dead_drive_elsewhere_holds_nothing() {
    let d = tempfile::tempdir().unwrap();
    let req = selected(wrong_slot(d.path(), &[]), &["textures/armor/plate.png"]);
    let session = support::session();
    let (send, seen) = std::sync::mpsc::channel();
    session.cache().plan_requests.set(send).unwrap();
    let mut m = AppModel::new(GuiSettings::default(), None, session);
    m.scan_db = Some(d.path().join("scan.db"));
    m.hold_slot_look = true;
    let cancel = CancelToken::default();
    let late = cancel.clone();
    let (done, ended) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        if ended.recv_timeout(Duration::from_secs(20))
            == Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        {
            late.cancel();
        }
    });
    let r = export(&mut m, &req, cancel, &mut |_| {});
    drop(done);
    assert_eq!(r.exit_code, 0, "{r:?}");
    let requests: Vec<_> = seen
        .try_iter()
        .filter(|p| !p.plan_only && !p.dry_run)
        .collect();
    assert!(!requests.is_empty());
    for req in requests {
        let keys = req.write_only.unwrap();
        assert_eq!(keys.len(), 1);
        assert!(keys.first().unwrap().ends_with("/plate"));
    }
}

fn saving(mut req: ExportRequest, settings: &[&str]) -> ExportRequest {
    req.settings.set = settings.iter().map(|s| s.to_string()).collect();
    let mut raw = serde_json::to_value(req).unwrap();
    raw["save"] = json!(true);
    serde_json::from_value(raw).unwrap()
}

const BOTH: &[&str] = &["encoder.effort=fast", "set:cup.shader=pbr"];

#[test]
fn a_file_changed_meanwhile_is_kept() {
    for name in ["sdc-project.toml", "sdc.toml"] {
        let d = tempfile::tempdir().unwrap();
        let root = clean(d.path());
        let changed = root.join(name);
        let mut before = disk(d.path());
        let mut once = false;
        let r = told(&saving(request(&root), BOTH), &mut |msg| {
            if !once
                && matches!(
                    msg,
                    FromProgram::Progress {
                        phase: RunPhase::Checking,
                        ..
                    }
                )
            {
                once = true;
                let mut text = std::fs::read_to_string(&changed).unwrap();
                text.push_str("\n# other editor\n");
                std::fs::write(&changed, text).unwrap();
                before = disk(d.path());
            }
        });
        assert!(once);
        assert_eq!(r.exit_code, 1, "{r:?}");
        assert!(r.message.unwrap().contains(name));
        assert_eq!(disk(d.path()), before);
    }
}

#[test]
fn a_read_only_project_exits_1() {
    for name in ["sdc-project.toml", "sdc.toml"] {
        for broken in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let root = clean(d.path());
            let path = root.join(name);
            let permissions = std::fs::metadata(&path).unwrap().permissions();
            if broken {
                std::fs::write(&path, "[broken\n").unwrap();
            } else {
                let mut ro = permissions.clone();
                ro.set_readonly(true);
                std::fs::set_permissions(&path, ro).unwrap();
            }
            let before = disk(d.path());
            let r = run(&saving(request(&root), BOTH));
            std::fs::set_permissions(&path, permissions).unwrap();
            assert_eq!(r.exit_code, 1, "{r:?}");
            assert!(r.message.unwrap().contains(name));
            assert_eq!(disk(d.path()), before);
        }
    }
}

#[test]
fn an_open_window_notices_it() {
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let mut m = model();
    m.open_folder(root.clone());
    idle_long(&mut m);
    m.project.as_mut().unwrap().set_preset(Some("cs-compact"));
    let r = run(&saving(request(&root), &["encoder.effort=fast"]));
    assert_eq!(r.exit_code, 0, "{r:?}");
    assert_eq!(m.save(), Err(sdc_gui::project::SaveError::ChangedOnDisk));
    assert!(matches!(
        m.dialog,
        Some(sdc_gui::model::Dialog::ExternalChange(_))
    ));
    assert_eq!(
        m.project.as_ref().unwrap().preset().as_deref(),
        Some("cs-compact")
    );
}

#[test]
fn cancel_before_save_keeps_both_documents() {
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let before = disk(d.path());
    let token = CancelToken::default();
    let r = export(
        &mut model(),
        &saving(request(&root), BOTH),
        token.clone(),
        &mut |msg| {
            if matches!(
                msg,
                FromProgram::Progress {
                    phase: RunPhase::Checking,
                    ..
                }
            ) {
                token.cancel();
            }
        },
    );
    assert_eq!(r.exit_code, 1);
    assert!(r.message.unwrap().contains("before saving"));
    assert_eq!(disk(d.path()), before);
}

#[test]
fn a_late_edit_beats_each_document_save() {
    for name in ["sdc.toml", "sdc-project.toml"] {
        let d = tempfile::tempdir().unwrap();
        let root = clean(d.path());
        let changed = root.join(name);
        let other = root.join("sdc-project.toml");
        let sets = std::fs::read(&other).unwrap();
        let at = changed.clone();
        let _hook = engine::publish::on_before_swap(&changed, move || {
            std::fs::write(&at, "# late edit\n").unwrap()
        });
        let r = run(&saving(request(&root), BOTH));
        assert_eq!(r.exit_code, 1, "{r:?}");
        assert_eq!(std::fs::read_to_string(changed).unwrap(), "# late edit\n");
        assert!(r.files.is_empty());
        let why = r.message.unwrap();
        assert!(why.contains(name), "{why}");
        if name == "sdc.toml" {
            assert_eq!(std::fs::read(&other).unwrap(), sets);
        } else {
            assert!(why.contains("sdc.toml") && why.contains("saved"), "{why}");
            assert!(std::fs::read_to_string(root.join("sdc.toml"))
                .unwrap()
                .contains("fast"));
        }
    }
}

#[test]
fn save_cancellation_knows_what_was_written() {
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let mut req = saving(selected(request(&root), &["textures/clutter/cup.png"]), &[]);
    req.settings.target = Some(engine::config::Target::Vanilla.into());
    let token = CancelToken::default();
    let mut checking = false;
    let r = export(&mut model(), &req, token.clone(), &mut |msg| {
        if let FromProgram::Progress { phase, .. } = msg {
            if phase == RunPhase::Checking {
                checking = true;
            }
            if checking && phase == RunPhase::Opening {
                token.cancel();
            }
        }
    });
    assert_eq!(r.exit_code, 1, "{r:?}");
    assert!(r.message.as_ref().unwrap().contains("saved"), "{r:?}");
    assert!(r.files.is_empty() && !r.notes.iter().any(|n| n.contains("out of date")));
    assert!(std::fs::read_to_string(root.join("sdc.toml"))
        .unwrap()
        .contains("vanilla"));
}

#[test]
fn manual_wire_asks_for_no_project_or_set() {
    let d = tempfile::tempdir().unwrap();
    let missing = d.path().join("no-project");
    let input = d.path().join("a.png");
    support::colour(&input, 97);
    let mut req = request(&missing);
    req.files.push(input);
    req.out = Some(d.path().join("out"));
    req.settings.set.push("subtype=diffuse".into());
    req.flags.validate = true;
    let mut json = serde_json::to_value(&req).unwrap();
    json["manual"] = serde_json::json!({"ignore_suffixes":true});
    let req = serde_json::from_value(json).unwrap();
    let mut planned = 0;
    let r = told(&req, &mut |m| {
        if let FromProgram::Event(e) = m {
            match &e.kind {
                engine::events::EventKind::SetResolved { .. } => panic!("a set was made"),
                engine::events::EventKind::FilePlanned { job } => {
                    planned += 1;
                    assert!(job.suggestions.is_empty());
                }
                _ => {}
            }
        }
    });
    assert_eq!(r.exit_code, 0, "{r:?}");
    assert_eq!(planned, 1);
    assert!(r.validated && matches!(r.run, engine::command_wire::RunTotals::Plain { .. }));
    assert!(d.path().join("out/a.dds").exists());
}

#[test]
fn named_choices_are_only_for_the_run() {
    let d = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    support::colour(&root.join("textures/clutter/extra.png"), 91);
    support::colour(&root.join("textures/clutter/other.png"), 93);
    let req = selected(request(&root), &["textures/clutter/extra.png"]);
    for r in [dry(&req), run(&req)] {
        assert!(
            !r.choices.is_empty() && r.choices.iter().all(|c| c.key.ends_with("extra.png")),
            "{:?}",
            r.choices
        );
    }
}

#[test]
fn named_flags_leave_window_cleanup_and_recording_on_the_rest() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("textures");
    for stem in ["iron", "steel"] {
        support::colour(&root.join(format!("{stem}.png")), 91);
        support::flat(&root.join(format!("{stem}_n.png")));
    }
    let text =
        "[files.'iron.png']\nsubtype='pbr_albedo'\nformat='bc7'\ncolor.tag='unorm'\nencoder.bc1_weights='channel'\n";
    std::fs::write(root.join("sdc.toml"), text).unwrap();
    std::fs::write(
        root.join("sdc-project.toml"),
        "[[sets]]\nid='iron'\nshader='pbr'\n[[sets]]\nid='steel'\nshader='pbr'\n",
    )
    .unwrap();
    let mut req = selected(request(&root), &["steel_n.png"]);
    req.out = Some(d.path().join("out"));
    req.settings.set.push("encoder.effort=fast".into());
    let mut m = model();
    let r = export(&mut m, &req, CancelToken::default(), &mut |_| {});
    assert_eq!(r.exit_code, 0, "{r:?}");
    let doc = m.project.as_ref().unwrap();
    for field in ["format", "color.tag", "encoder.bc1_weights"] {
        assert_eq!(
            doc.file_value("iron.png", field),
            None,
            "{field} {}",
            doc.text()
        );
    }
    assert_eq!(
        doc.file_value("iron_n.png", "subtype"),
        Some(json!("pbr_normal")),
        "{}",
        doc.text()
    );
    assert_eq!(doc.file_value("steel_n.png", "subtype"), None);
    assert_eq!(
        std::fs::read_to_string(root.join("sdc.toml")).unwrap(),
        text
    );
    let files = records(&d.path().join("out"));
    let normal = files
        .iter()
        .find(|(_, _, p)| p.ends_with("steel_n.dds"))
        .unwrap();
    assert_eq!(normal.1["profile"]["subtype"], "normal");
}

#[test]
fn save_baseline_leaves_named_types_to_the_engine() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("Mod");
    support::colour(&root.join("steel.png"), 91);
    let mut req = selected(request(&root), &["steel.png"]);
    req.settings.target = Some(engine::config::Target::Cs.into());
    req.save = true;
    req.dry_run = true;
    req.out = Some(d.path().join("out"));
    // A window recording would add a replan only to the untyped file's baseline.
    let plans = |config: &str| {
        std::fs::write(root.join("sdc.toml"), config).unwrap();
        let mut m = model();
        let r = export(&mut m, &req, CancelToken::default(), &mut |_| {});
        assert_eq!(r.exit_code, 0, "{r:?}");
        m.plan_marks().1
    };
    assert_eq!(plans(""), plans("[files.'steel.png']\nsubtype='diffuse'\n"));
}

#[test]
fn manual_wire_rejects_bad_inputs_before_loading_any() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    support::colour(&root.join("good.png"), 95);
    std::fs::write(root.join("note.txt"), "hello").unwrap();
    let mut req = request(root);
    req.out = Some(root.join("out"));
    req.manual = Some(engine::command_wire::Manual {
        ignore_suffixes: false,
    });
    for name in ["note.txt", "missing.dds", "missing"] {
        req.files = vec![root.join("good.png"), root.join(name)];
        for dry in [false, true] {
            req.dry_run = dry;
            let mut started = false;
            let r = told(&req, &mut |m| started |= matches!(m, FromProgram::Event(_)));
            assert_eq!(r.exit_code, 2, "{r:?}");
            assert!(
                !started
                    && r.message.as_ref().unwrap().contains(name)
                    && !root.join("out").exists()
            );
        }
    }
}
