//! A run with a settings file that holds something Tessalith can't use (Note PV): what is skipped, what stops it, and
//! what is left alone.
use engine::also::{run_also, run_also_listed, start_also, AlsoSpec};
use engine::api::*;
use engine::codes::Code;
use engine::config_clean::{ChoiceId, Origin};
use engine::events::*;
use engine::manifest::Manifest;
use engine::overrides::parse_set;
use engine::presets::{AlsoTarget, ConfigFile, ExportConfig};
use engine::session::{AnalysisCache, Partial, Session};
use image::{ImageBuffer, Luma, Rgb};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tempfile::TempDir;

#[path = "old_files/mod.rs"]
mod old_files;

const SKIPPED: &str = "CFG-SKIPPED";

fn put(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// `in/` with a diffuse, a normal, and a roughness and an AO map that cs packs into `rock_rmaos`.
fn fixture() -> TempDir {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in/armor");
    std::fs::create_dir_all(&dir).unwrap();
    let ramp = |x: u32, y: u32| (x * 5 + y * 3) as u8;
    ImageBuffer::from_fn(32, 32, |x, y| Rgb([ramp(x, y), ramp(y, x), 40]))
        .save(dir.join("rock.png"))
        .unwrap();
    ImageBuffer::from_fn(32, 32, |x, _| Rgb([120 + (x % 16) as u8, 128, 255]))
        .save(dir.join("rock_n.png"))
        .unwrap();
    for (name, v) in [("roughness", 60), ("ao", 90)] {
        ImageBuffer::from_fn(32, 32, |x, y| Luma([v + ramp(x, y) / 2]))
            .save(dir.join(format!("rock_{name}.png")))
            .unwrap();
    }
    d
}

/// The mode and the preset are left to the files.
fn req(d: &TempDir) -> BatchRequest {
    let mut r = BatchRequest::new(
        vec![d.path().join("in")],
        d.path().join("out"),
        engine::config::Target::Cs,
    );
    r.target = None;
    r.recursive = true;
    r.accept = engine::policy::AcceptSuggestions::High;
    r.jobs = 1;
    r
}

fn plan(r: BatchRequest) -> Result<(Plan, Vec<EngineEvent>), EngineError> {
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "t");
    let p = Engine::new()
        .unwrap()
        .plan(r, &rep, &CancelToken::default())?;
    Ok((p, sink.take()))
}

/// The texts of the skipped settings, in order.
fn skipped(events: &[EngineEvent]) -> Vec<String> {
    let mut texts = vec![];
    for e in events {
        if let EventKind::Warning(w) = &e.kind {
            if w.code.as_str() == SKIPPED {
                assert_eq!((&e.path, &e.set), (&None, &None));
                texts.push(w.message.clone());
            }
        }
    }
    texts
}

/// Every file under `root`, with its bytes.
fn tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                found.insert(path.clone(), vec![]);
                todo.push(path);
            } else {
                found.insert(path.clone(), std::fs::read(&path).unwrap());
            }
        }
    }
    found
}

/// What a run says, records and writes, without batch ids, times and the list of what was skipped.
#[derive(Debug, PartialEq)]
struct Ran {
    events: Vec<Value>,
    records: Vec<Value>,
    outputs: BTreeMap<PathBuf, Vec<u8>>,
}

/// Exports `r` into an empty folder. The texts are what it skipped.
fn run(r: BatchRequest) -> (Ran, Vec<String>) {
    let out = r.output_root.clone();
    let _ = std::fs::remove_dir_all(&out);
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "t");
    let (engine, cancel) = (Engine::new().unwrap(), CancelToken::default());
    let plan = engine.plan(r, &rep, &cancel).unwrap();
    let sum = engine.run(plan, &rep, &cancel).unwrap();
    assert!(sum.converted > 0 && sum.failed == 0, "{sum:?}");
    let all = sink.take();
    let texts = skipped(&all);
    let events = all
        .iter()
        .filter(|e| !matches!(&e.kind, EventKind::Warning(w) if w.code.as_str() == SKIPPED))
        .map(|e| {
            let mut v = serde_json::to_value(e).unwrap();
            for key in ["ts", "seq"] {
                v.as_object_mut().unwrap().remove(key);
            }
            v
        })
        .collect();
    let records = Manifest::at(&out)
        .read()
        .unwrap()
        .into_values()
        .map(|e| {
            let mut v = e.raw;
            for key in ["ts", "output_stamp"] {
                v.as_object_mut().unwrap().remove(key);
            }
            v
        })
        .collect();
    let mut outputs = tree(&out);
    outputs.retain(|p, _| p.extension().is_some_and(|e| e == "dds"));
    let ran = Ran {
        events,
        records,
        outputs,
    };
    (ran, texts)
}

/// A pin of today's behaviour: whatever a file that loads holds, nothing is taken out of it or said about it.
#[test]
fn a_file_that_loads_today_is_untouched() {
    let d = fixture();
    let project = d.path().join("in/sdc.toml");
    let odd = "[defaults]\nformat = \"bc7\"\nalpha.threshold = inf\nmips = {}\n[subtypes.normal]\n[files.\"armor/rock.png\"]\nallow = []\n[[rules]]\nmatch = {}\n";
    put(&project, odd);
    // The same file read by the strict parse: the engine takes nothing out of a config it is given.
    let mut inline = req(&d);
    inline.project_config_inline = Some(ConfigFile::parse(odd, "sdc.toml").unwrap());
    let (today, none) = run(inline);
    assert_eq!(none, [""; 0]);
    assert_eq!(run(req(&d)), (today, vec![]));

    // A value no profile can hold, in the user config, that the project's own value replaces.
    let user = d.path().join("user.toml");
    let mut r = req(&d);
    r.user_config = Some(user.clone());
    put(
        &user,
        "[defaults]\nformat = \"bc7\"\nmips.edge = \"auto\"\n",
    );
    let (today, _) = run(r.clone());
    put(
        &user,
        "[defaults]\nformat = \"bc9\"\nmips.edge = \"auto\"\n",
    );
    assert_eq!(run(r), (today, vec![]));
}

/// The dropped rule stands last, so no other rule's number differs.
#[test]
fn a_refused_file_plans_without_the_bad_parts() {
    let good = "[subtypes.diffuse]\nresize = \"half\"\n[[rules]]\nmatch.suffix = \"n\"\noverrides.mips.levels = 2\n";
    let bad = "bogus = 1\n[defaults]\nmips.bake_clmp = 0.3\nalpha.threshold = 300\npacking.fill.metallic = 255\n[subtypes.Diffuse]\nformat = \"bc1\"\n[subtypes.diffuse]\nresize = \"half\"\n[[rules]]\nmatch.suffix = \"n\"\noverrides.mips.levels = 2\noverrides.format = \"bc9\"\n[[rules]]\nmatch.sufix = \"n\"\noverrides.resize = \"half\"\n";
    let says = |file: &str| {
        [
            ": skipped \"bogus\": unknown setting",
            ": skipped \"alpha.threshold = 300\": not a value for this setting; using the default",
            ": skipped \"mips.bake_clmp\": unknown setting; did you mean \"mips.bake_clamp\"?",
            ": skipped \"packing.fill\": fills are set per set; delete the [defaults] packing.fill line by hand, then set each fill on its packed output's card",
            " [[rules]] #0: skipped \"overrides.format = bc9\": not a value for this setting; using the default",
            " [[rules]] #1: skipped the whole rule: \"match.sufix\": unknown setting; did you mean \"suffix\"?",
            " [subtypes]: skipped \"Diffuse\": unknown type; did you mean \"diffuse\"?",
        ]
        .map(|s| format!("{file}{s}"))
        .to_vec()
    };
    let files = "[files.\"armor/rock.png\"]\nformat = \"bc7\"\n";
    let bad_files =
        "[files.\"armor/rock.png\"]\nformat = \"bc7\"\nresize = \"halff\"\nallow = [\"NOPE\"]\n";
    let d = fixture();
    let user = d.path().join("user.toml");
    let project = d.path().join("in/sdc.toml");
    let other = d.path().join("in/other.toml");
    let sorted = |mut texts: Vec<String>| {
        texts.sort();
        texts
    };

    put(&project, &format!("{good}{files}"));
    let (want, none) = run(req(&d));
    assert_eq!(none, [""; 0]);
    put(&project, &format!("{bad}{bad_files}"));
    let (got, texts) = run(req(&d));
    assert_eq!(got, want);
    let mut all = says("sdc.toml");
    all.extend([
        "sdc.toml [files.\"armor/rock.png\"]: skipped \"allow = NOPE\": unknown code".to_string(),
        "sdc.toml [files.\"armor/rock.png\"]: skipped \"resize = halff\": not a value for this setting; using the default".into(),
    ]);
    assert_eq!(sorted(texts), sorted(all.clone()));

    // As `--config`.
    std::fs::remove_file(&project).unwrap();
    put(&other, &format!("{bad}{bad_files}"));
    let mut r = req(&d);
    r.project_config = Some(other.clone());
    let (got, texts) = run(r);
    assert_eq!(got, want);
    let named: Vec<String> = all
        .iter()
        .map(|s| s.replacen("sdc.toml", "other.toml", 1))
        .collect();
    assert_eq!(sorted(texts), sorted(named));

    // The user config, by itself and beside a project that is refused as well.
    let mut r = req(&d);
    r.user_config = Some(user.clone());
    put(&user, good);
    let (want, _) = run(r.clone());
    put(&user, bad);
    let (got, texts) = run(r.clone());
    assert_eq!(got, want);
    let of_user = says(&user.display().to_string());
    assert_eq!(sorted(texts), sorted(of_user.clone()));

    put(&user, good);
    put(&project, "[subtypes.normal]\nresize = \"half\"\n");
    let (want, _) = run(r.clone());
    put(&user, bad);
    put(
        &project,
        "[subtypes.normal]\nresize = \"half\"\nformat = \"bc9\"\n",
    );
    let (got, texts) = run(r);
    assert_eq!(got, want);
    let mut both = of_user;
    both.push("sdc.toml [subtypes.normal]: skipped \"format = bc9\": not a value for this setting; using the default".into());
    assert_eq!(sorted(texts), sorted(both));
}

/// Text that names an open choice, where it is, and how the error asks for it.
const CHOICES: &[(&str, &str)] = &[
    (
        "targt = \"skyrim\"\n",
        "target = \"cs\" or target = \"vanilla\"",
    ),
    (
        "targt = \"vanilla\"\n",
        "target = \"cs\" or target = \"vanilla\"",
    ),
    ("preset = 3\n", "preset = \"<preset id>\""),
    ("prest = \"vanilla-quality\"\n", "preset = \"<preset id>\""),
    (
        "[defaults]\nvalidation.mips = \"al\"\n",
        "validation.mips = \"all\"",
    ),
    (
        "[subtypes.diffuse]\nvalidation = 5\n",
        "validation.mips = \"all\"",
    ),
    (
        "[subtypes.Diffuse]\nvalidation.mips = \"all\"\n",
        "validation.mips = \"all\"",
    ),
    (
        "[[rules]]\nmatch.sufix = \"n\"\noverrides.validation.mips = \"all\"\n",
        "validation.mips = \"all\"",
    ),
    ("[defaults]\nhelper.fills = []\n", "helper.fills = "),
];
const PROJECT_CHOICES: &[(&str, &str)] = &[
    ("export = 3\n", "also = "),
    ("[export]\nalso = \"vanilla\"\n", "also = "),
    ("[export]\nalso = [\"vanila\"]\n", "also = "),
    ("[exprt]\nalso = [\"vanilla\"]\n", "also = "),
    ("[export]\nbogus = 1\n", "also = "),
    ("[export]\nalso = [\"cm\"]\nskip = [3]\n", "skip = "),
    (
        "\"export.skip\" = [\"armor/rock\"]\n[export]\nalso = [\"cm\"]\n",
        "write it without the quotes, or remove it",
    ),
    (
        "[export]\nalso = [\"cm\"]\nnames.pbr = 5\n",
        "in [export.names]",
    ),
    ("inputs = 3\n", "as = \"<path>\""),
    (
        "[input.\"armor/rock.png\"]\nas = \"clutter/rock.png\"\n",
        "as = \"<path>\"",
    ),
    (
        "[files.\"armor/rock.png\"]\nvalidaton.mips = \"all\"\n",
        "validation.mips = \"all\"",
    ),
    (
        "[files.\"armor/rock_ao.png\"]\nhelper.fills = [\"nope\"]\n",
        "helper.fills = ",
    ),
    (
        "[filez.\"armor/rock_ao.png\"]\nhelper.fills = []\n",
        "helper.fills = ",
    ),
];
const USER_CHOICES: &[(&str, &str)] = &[
    (
        "[export]\nalso = [\"vanilla\"]\n",
        "it in the project's sdc.toml instead",
    ),
    (
        "[inputs.\"armor/rock.png\"]\nas = \"b.png\"\n",
        "it in the project's sdc.toml instead",
    ),
];

fn also_spec(d: &TempDir) -> AlsoSpec {
    AlsoSpec {
        cfg: ExportConfig {
            also: vec![AlsoTarget::Vanilla, AlsoTarget::Cm],
            ..Default::default()
        },
        location: d.path().join("out"),
        scanned: false,
        pbr_only: Default::default(),
    }
}

fn also(d: &TempDir, r: BatchRequest) -> Result<(), EngineError> {
    run_also(
        &Engine::new().unwrap(),
        &AnalysisCache::default(),
        r,
        &also_spec(d),
        Arc::new(VecSink::default()),
        &CancelToken::default(),
    )
    .map(|_| ())
}

/// `r` stops through each of the engine's entries, says `want` once, and leaves `d` as it was.
fn stops(d: &TempDir, r: &BatchRequest, what: &str, want: &str) {
    let before = tree(d.path());
    let engine = Engine::new().unwrap();
    let ends = [
        ("plan", plan(r.clone()).map(|_| ())),
        ("check", engine.check(r.clone()).map(|_| ())),
        ("preflight", engine.preflight(r).map(|_| ())),
        ("also", also(d, r.clone())),
    ];
    for (how, end) in ends {
        let Err(EngineError::Config(says)) = end else {
            panic!("{how} went on or failed otherwise: {end:?}\n{what}");
        };
        assert_eq!(says.lines().count(), 1, "{how}: {says}");
        assert!(says.contains(want), "{how}: {says}\n{what}");
    }
    assert_eq!(tree(d.path()), before, "{what}");
}

#[test]
fn an_open_choice_writes_nothing() {
    let d = fixture();
    let (project, user) = (d.path().join("in/sdc.toml"), d.path().join("user.toml"));
    for (text, want) in CHOICES.iter().chain(PROJECT_CHOICES) {
        put(&project, text);
        stops(&d, &req(&d), text, want);
    }
    std::fs::remove_file(&project).unwrap();
    let mut r = req(&d);
    r.user_config = Some(user.clone());
    for (text, want) in CHOICES.iter().chain(USER_CHOICES) {
        put(&user, text);
        stops(&d, &r, text, want);
    }

    // In both files, one line each; the folders of a plain and of an Also export keep what they hold.
    put(
        &project,
        "[export]\nalso = \"vanilla\"\n[defaults]\nvalidation.mips = \"al\"\n",
    );
    put(&user, "targt = \"skyrim\"\n");
    for file in ["out/armor/rock.dds", "out/in PBR/armor/rock.dds"] {
        put(&d.path().join(file), "someone else's");
    }
    let before = tree(d.path());
    r.on_existing = OnExisting::Overwrite;
    let Err(EngineError::Config(says)) = plan(r.clone()).map(|_| ()) else {
        panic!("planned");
    };
    assert_eq!(
        says.lines().collect::<Vec<_>>(),
        [
            &format!("{}: skipped \"targt\": unknown setting; did you mean \"target\"? Write target = \"cs\" or target = \"vanilla\", or remove it", user.display())[..],
            "sdc.toml: skipped \"validation.mips = al\": not a value for this setting; write validation.mips = \"all\" or validation.mips = \"smallest\", or remove it",
            "sdc.toml [export]: skipped \"also = vanilla\": not a value for this setting; write also = [\"vanilla\", \"cm\"] (or only one) in [export], or remove it",
        ]
    );
    let checked = Engine::new().unwrap().check(r.clone()).map(|_| ());
    assert_eq!(checked.unwrap_err().to_string(), says);
    assert!(also(&d, r).is_err());
    assert_eq!(tree(d.path()), before);
}

/// Without its alias the file goes to its own folder, or to the one that another key names, and other rules reach it.
#[test]
fn a_lost_alias_moves_no_file() {
    let d = fixture();
    let project = d.path().join("in/sdc.toml");
    let rest = "[inputs.\"armor/rock\"]\nas = \"misc/rock\"\n[[rules]]\nmatch.glob = \"**/armor/**\"\noverrides.resize = \"half\"\n";
    let rest = format!("{rest}[files.\"armor/rock.png\"]\nformat = \"bc7\"\n");
    put(
        &project,
        &format!(
            "[inputs.\"armor/rock\"]\nas = \"clutter/rock\"\n{}",
            rest.split_once("[[")
                .map(|(_, r)| format!("[[{r}"))
                .unwrap()
        ),
    );
    let (ran, _) = run(req(&d));
    let written = d.path().join("out/clutter/rock.dds");
    assert!(
        ran.outputs.contains_key(&written),
        "{:?}",
        ran.outputs.keys()
    );
    for lost in ["as = 3", "", "sa = \"clutter/rock.png\""] {
        let text = format!("[inputs.\"armor/rock.png\"]\n{lost}\n{rest}");
        put(&project, &text);
        stops(
            &d,
            &req(&d),
            &text,
            "as = \"<path>\" in [inputs.\"<file>\"]",
        );
    }
}

/// `fast-preview` checks only the smallest mip, so without the project's own word a defect in a larger one goes unseen.
#[test]
fn a_lost_check_is_no_smaller_check() {
    let d = fixture();
    let mut n = 1u32;
    ImageBuffer::from_fn(64, 64, |_, _| {
        Rgb([(); 3].map(|()| {
            n = n.wrapping_mul(1664525).wrapping_add(1013904223);
            (n >> 24) as u8
        }))
    })
    .save(d.path().join("in/armor/rock.png"))
    .unwrap();
    let project = d.path().join("in/sdc.toml");
    let mut r = req(&d);
    r.preset = Some("fast-preview".into());
    r.overrides = vec![parse_set("file:**/rock.png.format=bc1").unwrap()];
    r.validate = true;
    let defects = |r: &BatchRequest| {
        let _ = std::fs::remove_dir_all(&r.output_root);
        let sink = Arc::new(VecSink::default());
        let rep = Reporter::new(sink.clone(), "t");
        let (engine, cancel) = (Engine::new().unwrap(), CancelToken::default());
        let plan = engine.plan(r.clone(), &rep, &cancel).unwrap();
        engine.run(plan, &rep, &cancel).unwrap();
        let events = serde_json::to_string(&sink.take()).unwrap();
        events.contains(Code::ValMipError.as_str())
    };
    assert!(!defects(&r), "the preset's own check sees it");
    put(&project, "[defaults]\nvalidation.mips = \"all\"\n");
    assert!(defects(&r), "the fixture has no defect");
    put(&project, "[defaults]\nvalidation.mips = \"al\"\n");
    stops(&d, &r, "al", "validation.mips = \"all\"");
}

/// What the run decides itself makes a lost `target` or `preset` harmless: then it is listed, and the run goes on.
#[test]
fn a_decision_settles_the_target_and_the_preset() {
    let d = fixture();
    let (project, user) = (d.path().join("in/sdc.toml"), d.path().join("user.toml"));
    let lost = "targt = \"skyrim\"\npreset = 3\n";
    let mut r = req(&d);
    r.user_config = Some(user.clone());
    let decided = |r: &mut BatchRequest| {
        r.target = Some(engine::config::Target::Vanilla.into());
        r.preset = Some("vanilla-compact".into());
    };
    let check = |r: &BatchRequest, texts: usize| {
        let (p, events) = plan(r.clone()).unwrap();
        assert_eq!(skipped(&events).len(), texts);
        assert_eq!(p.preset_id, "vanilla-compact");
        assert_eq!(p.target, engine::config::Target::Vanilla);
    };

    put(&project, lost);
    put(&user, lost);
    let mut by_arguments = r.clone();
    decided(&mut by_arguments);
    check(&by_arguments, 4);

    put(
        &project,
        "target = \"vanilla\"\npreset = \"vanilla-compact\"\n",
    );
    check(&r, 2);

    // One decision settles one of the two, and the user config settles nothing for the project.
    put(&project, "target = \"vanilla\"\n");
    stops(&d, &r, "the user's preset", "preset = \"<preset id>\"");
    put(&project, lost);
    put(
        &user,
        "target = \"vanilla\"\npreset = \"vanilla-compact\"\n",
    );
    let says = plan(r).map(|_| ()).unwrap_err().to_string();
    assert_eq!(says.lines().count(), 2, "{says}");
}

/// A plan made to be looked at goes on over an open choice, with what is used meanwhile. Nothing runs it, nor a request
/// that asks for one, whatever the files hold.
#[test]
fn a_plan_only_request_is_never_executed() {
    let d = fixture();
    let project = d.path().join("in/sdc.toml");
    for (text, listed) in [("targt = \"vanila\"\nbogus = 1\n", 2), ("", 0)] {
        put(&project, text);
        let mut r = req(&d);
        r.plan_only = true;
        let before = tree(d.path());
        let (p, events) = plan(r.clone()).unwrap();
        assert_eq!(skipped(&events).len(), listed);
        assert_eq!(p.target, engine::config::Target::Cs);
        assert_eq!(p.jobs.len(), 3);
        let engine = Engine::new().unwrap();
        engine.check(r.clone()).unwrap();

        let (cancel, cache) = (CancelToken::default(), AnalysisCache::default());
        let sink = Arc::new(VecSink::default());
        let rep = Reporter::new(sink.clone(), "t");
        let ends = [
            ("run", engine.run(p, &rep, &cancel).map(|_| ())),
            (
                "export",
                Session::new()
                    .unwrap()
                    .export(r.clone(), &rep, &cancel)
                    .map(|_| ()),
            ),
            (
                "start_also",
                start_also(&engine, &cache, r, &also_spec(&d), sink.clone(), &cancel).map(|_| ()),
            ),
        ];
        for (how, end) in ends {
            let says = end.expect_err(how).to_string();
            assert!(
                says.starts_with("this plan is only a preview"),
                "{how}: {says}"
            );
        }
        assert!(sink.take().is_empty());
        assert_eq!(tree(d.path()), before);
    }
}

/// The plan itself knows that it is a preview, whatever happens to its request.
#[test]
fn a_preview_stays_one_when_its_request_is_changed() {
    let d = fixture();
    put(&d.path().join("in/sdc.toml"), "targt = \"vanila\"\n");
    let mut r = req(&d);
    r.plan_only = true;
    let (mut p, _) = plan(r).unwrap();
    p.request.plan_only = false;
    let before = tree(d.path());
    let rep = Reporter::new(Arc::new(VecSink::default()), "t");
    let engine = Engine::new().unwrap();
    let says = engine.run(p, &rep, &CancelToken::default()).unwrap_err();
    assert!(says.to_string().contains("only a preview"), "{says}");
    assert_eq!(tree(d.path()), before);
}

/// The signature leaves the list of skipped settings out, so the fast re-plan looks at it itself.
#[test]
fn a_fast_re_plan_stops_at_a_new_open_choice() {
    let d = fixture();
    let read = |entry: &str| {
        let text = format!("[files.\"armor/rock.png\"]\n{entry}");
        ConfigFile::read(&text, "sdc.toml", Origin::Project).unwrap()
    };
    let (session, cancel) = (Session::new().unwrap(), CancelToken::default());
    let rep = Reporter::new(Arc::new(VecSink::default()), "t");
    for plan_only in [false, true] {
        let mut r = req(&d);
        r.plan_only = plan_only;
        r.project_config_inline = Some(read("format = \"bc7\"\n").0);
        session.plan_and_keep(r.clone(), &rep, &cancel).unwrap();
        for (entry, open) in [
            ("format = \"bc1\"\nbogus = 1\n", false),
            ("format = \"bc1\"\nvalidation.mips = \"al\"\n", true),
        ] {
            let (config, list) = read(entry);
            assert_eq!(list.len(), 1);
            let changed = [(
                "armor/rock.png".to_string(),
                Some(toml::from_str("format = \"bc1\"").unwrap()),
            )];
            r.project_config_inline = Some(config);
            r.project_skips = list;
            match session.replan_sets(&r, &changed, &rep, &cancel) {
                Ok(p) => {
                    assert!(plan_only || !open, "{entry}");
                    assert_eq!(p.plan.request.project_skips, r.project_skips);
                    let run = session.run(p.plan, &rep, &cancel);
                    assert_eq!(run.is_err(), plan_only);
                }
                Err(Partial::NeedsFull(_)) => assert!(open && !plan_only, "{entry}"),
                Err(e) => panic!("{e:?}"),
            }
        }
        // What the arguments decide is no open choice.
        let (config, list) =
            ConfigFile::read("targt = \"skyrim\"\n", "sdc.toml", Origin::Project).unwrap();
        r.project_config_inline = Some(config);
        r.project_skips = list;
        r.target = Some(engine::config::Target::Cs.into());
        session.plan_and_keep(r.clone(), &rep, &cancel).unwrap();
        assert!(session.replan_sets(&r, &[], &rep, &cancel).is_ok());
    }
}

/// The CLI reads `[export]` before it plans or starts an Also export: a project with thousands of entries is checked once
/// for that and the first plan.
#[test]
fn a_clean_project_is_checked_once() {
    use engine::config_clean::profiles_tried;
    let d = fixture();
    let project = d.path().join("in/sdc.toml");
    let entry = "[files.\"armor/rock.png\"]\nformat = \"bc7\"\n";
    put(&project, &format!("{entry}[export]\nskip = [\"x\"]\n"));
    let engine = Engine::new().unwrap();
    let rep = Reporter::new(Arc::new(VecSink::default()), "t");
    let (cancel, cache) = (CancelToken::default(), AnalysisCache::default());
    let before = (up_front_checks(), profiles_tried().0);
    let checked = engine.check(req(&d)).unwrap();
    assert_eq!(checked.export().skip, ["x"]);
    let p = engine.plan_checked(checked, &rep, &cancel, &cache).unwrap();
    assert_eq!(p.jobs.len(), 3);
    assert_eq!(
        (up_front_checks(), profiles_tried().0),
        (before.0 + 1, before.1)
    );

    // The PBR phase alone: the others are for another target, which has its own checks.
    let checked = engine.check(req(&d)).unwrap();
    let spec = AlsoSpec {
        cfg: checked.export(),
        ..also_spec(&d)
    };
    let sink = Arc::new(VecSink::default());
    let sum = run_also_listed(&engine, &cache, checked, &spec, sink, &cancel).unwrap();
    assert!(sum.error.is_none() && tree(d.path()).len() > 6);
    assert_eq!(up_front_checks(), before.0 + 2);
}

/// A bulk edit writes one value for thousands of files: each type's profile is built once per (field, value).
#[test]
fn a_repeated_files_value_is_checked_once() {
    use engine::api::file_value_checks;
    let d = fixture();
    let text: String = (0..300)
        .map(|i| {
            let value = if i % 2 == 0 {
                "format = \"bc7\""
            } else {
                "mips.levels = 3"
            };
            format!("[files.\"{i}.png\"]\n{value}\nreencode = true\n")
        })
        .collect();
    let mut r = req(&d);
    r.project_config_inline = Some(ConfigFile::parse(&text, "sdc.toml").unwrap());
    let engine = Engine::new().unwrap();
    let before = file_value_checks();
    engine.check(r).unwrap();
    assert_eq!(
        file_value_checks() - before,
        2 * engine::config::Subtype::ALL.len()
    );
}

/// The error of a bad value that many files have names the first of them.
#[test]
fn a_repeated_bad_files_value_names_its_first_key() {
    let d = fixture();
    let text = "[files.\"a.png\"]\nformat = \"bc7\"\n[files.\"b.png\"]\nformat = \"bc9\"\n\
                [files.\"c.png\"]\nformat = \"bc9\"\n[files.\"d.png\"]\nalpha.threshold = \"x\"\n";
    let mut r = req(&d);
    r.project_config_inline = Some(ConfigFile::parse(text, "sdc.toml").unwrap());
    let Err(EngineError::Config(m)) = plan(r).map(|_| ()) else {
        panic!("the plan stops");
    };
    assert!(m.starts_with("[files.\"b.png\"] format=\"bc9\":"), "{m}");
    assert!(!m.contains("c.png") && !m.contains("d.png"), "{m}");
}

/// A timing report counts as written.
#[test]
fn an_open_choice_leaves_no_timing_report() {
    let d = fixture();
    put(&d.path().join("in/sdc.toml"), "targt = \"vanilla\"\n");
    let mut session = Session::new().unwrap();
    session.set_profile_out(Some(d.path().join("profiles")));
    let before = tree(d.path());
    let rep = Reporter::new(Arc::new(VecSink::default()), "t");
    assert!(session
        .export(req(&d), &rep, &CancelToken::default())
        .is_err());
    assert_eq!(tree(d.path()), before);
}

/// `--config` can name the user config.
#[test]
fn one_file_in_both_places_is_reported_once() {
    let d = fixture();
    let file = d.path().join("config.toml");
    let mut r = req(&d);
    r.user_config = Some(file.clone());
    r.project_config = Some(d.path().join("in").join("..").join("config.toml"));
    put(
        &file,
        "bogus = 1\n[files.\"armor/rock.png\"]\nallow = [\"NOPE\", \"NOPE\"]\n",
    );
    let name = file.display();
    assert_eq!(
        skipped(&plan(r.clone()).unwrap().1),
        [
            format!("{name}: skipped \"bogus\": unknown setting"),
            format!("{name}: skipped \"files\": [files] is only valid in a project sdc.toml"),
            "config.toml [files.\"armor/rock.png\"]: skipped \"allow = NOPE\": unknown code".into(),
            "config.toml [files.\"armor/rock.png\"]: skipped \"allow = NOPE\": unknown code".into(),
        ]
    );
    // One place, wrong for a reason of its own in each layer.
    put(&file, "files = 3\n");
    let said = skipped(&plan(r.clone()).unwrap().1);
    assert!(
        said.len() == 2 && said[0].contains("only valid") && said[1].contains("files = 3"),
        "{said:?}"
    );
    put(&file, "targt = \"vanilla\"\n");
    stops(&d, &r, "targt", "target = \"cs\" or target = \"vanilla\"");

    // Two files with the same text are two faults.
    put(&file, "bogus = 1\n");
    let other = d.path().join("other.toml");
    put(&other, "bogus = 1\n");
    r.project_config = Some(other);
    assert_eq!(skipped(&plan(r).unwrap().1).len(), 2);
}

/// The engine can't see what the caller took out of an inline config, so the caller's list stops the run.
#[test]
fn an_inline_config_brings_its_open_choices() {
    let d = fixture();
    let text = "targt = \"skyrim\"\nbogus = 1\n";
    let (config, list) = ConfigFile::read(text, "sdc.toml", Origin::Project).unwrap();
    assert_eq!(list.len(), 2);
    let mut r = req(&d);
    r.project_config_inline = Some(config);
    let sig = r.sig_without_files();
    r.project_skips = list;
    assert_eq!(r.sig_without_files(), sig);
    stops(&d, &r, text, "target = \"cs\" or target = \"vanilla\"");

    // Decided, or only looked at, it plans; the caller has the list, so it isn't said again.
    let mut decided = r.clone();
    decided.target = Some(engine::config::Target::Cs.into());
    assert_eq!(skipped(&plan(decided).unwrap().1), [""; 0]);
    r.plan_only = true;
    assert_ne!(r.sig_without_files(), sig);
    let user = d.path().join("user.toml");
    put(&user, "bogus = 1\n");
    r.user_config = Some(user.clone());
    let says = format!("{}: skipped \"bogus\": unknown setting", user.display());
    assert_eq!(skipped(&plan(r).unwrap().1), [says]);

    // Without a list it is taken as it is: a fault in it is an error, not something to clean.
    let mut r = req(&d);
    let bad = "[subtypes.diffuse]\nformat = \"bc9\"\n";
    r.project_config_inline = Some(ConfigFile::parse(bad, "sdc.toml").unwrap());
    assert!(matches!(plan(r).map(|_| ()), Err(EngineError::Config(m)) if m.contains("bc9")));
}

/// Read by itself, a file has no other layer that could hide a fault.
#[test]
fn a_config_read_by_itself_is_clean_or_refused() {
    let read = |text: &str, origin| ConfigFile::read(text, "c.toml", origin);
    let good = "\u{feff}[defaults]\nalpha.threshold = inf\nmips = {}\n";
    let (config, list) = read(good, Origin::Project).unwrap();
    assert_eq!(
        (config, list),
        (ConfigFile::parse(good, "c.toml").unwrap(), vec![])
    );

    // One fault that the strict parse sees, one that only `judge` does, and a table the user config can't hold.
    for (text, origin, choice) in [
        (
            "bogus = 1\n[defaults]\nresize = \"half\"\n",
            Origin::Project,
            None,
        ),
        (
            "[defaults]\nresize = \"half\"\nformat = \"bc9\"\n",
            Origin::User,
            None,
        ),
        (
            "[defaults]\nresize = \"half\"\n[export]\n",
            Origin::User,
            Some(ChoiceId::UserExport),
        ),
    ] {
        let (config, list) = read(text, origin).unwrap();
        let want = ConfigFile::parse("[defaults]\nresize = \"half\"\n", "c.toml").unwrap();
        assert_eq!(config, want, "{text}");
        assert_eq!(list.len(), 1, "{text}");
        assert_eq!((list[0].choice, list[0].file.as_str()), (choice, "c.toml"));
    }

    // Unusable for good, with today's words, the path of the file included.
    let d = fixture();
    let project = d.path().join("in").join("sdc.toml");
    for text in [
        "[defaults\n",
        "schema_version = 9\nbogus = 1\n",
        "schema_version = 0\n",
        "schema_version = \"1\"\n",
        "[schema_version]\n\"bad.key\" = 1\n",
    ] {
        let strict = ConfigFile::parse(text, "c.toml").unwrap_err();
        assert_eq!(read(text, Origin::Project).unwrap_err(), strict);
        put(&project, text);
        let today = ConfigFile::load(&project).unwrap_err().to_string();
        assert!(today.contains(&project.display().to_string()), "{today}");
        let Err(EngineError::Config(says)) = plan(req(&d)).map(|_| ()) else {
            panic!("{text}");
        };
        assert_eq!(says, today);
    }
}

/// Files written for an older version keep working: what is left of each is planned and written, and each setting that is
/// gone has one entry.
#[test]
fn files_of_each_old_version_open() {
    for old in &old_files::OLD {
        let d = tempfile::tempdir().unwrap();
        let g = d.path().join("in/g");
        std::fs::create_dir_all(&g).unwrap();
        let ramp = |x: u32, y: u32| (x * 5 + y * 3) as u8;
        ImageBuffer::from_fn(32, 32, |x, y| Rgb([ramp(x, y), ramp(y, x), 40]))
            .save(g.join("a.png"))
            .unwrap();
        ImageBuffer::from_fn(32, 32, |x, _| Rgb([120 + (x % 16) as u8, 128, 255]))
            .save(g.join("a_n.png"))
            .unwrap();
        let (project, preset) = (
            d.path().join("in/sdc.toml"),
            d.path().join("presets/old.toml"),
        );
        put(&project, old.project);
        put(&preset, old.preset);
        let mut r = req(&d);
        r.user_presets = Some(d.path().join("presets"));
        if old.project.contains("rfaos") {
            let engine = Engine::new().unwrap();
            let why = engine.preflight(&r).err().unwrap().to_string();
            assert!(why.contains("rfaos") && why.contains("rules[1]"), "{why}");
            r.targets_dir = Some(old_files::installation(d.path()));
        }
        let (ran, said) = run(r);
        let file = preset
            .components()
            .collect::<PathBuf>()
            .display()
            .to_string();
        let said: Vec<String> = said.iter().map(|s| s.replace(&file, "old.toml")).collect();
        assert_eq!(said, old.skipped, "{}", old.version);
        assert_eq!(
            (ran.outputs.len(), ran.records.len()),
            (2, 2),
            "{}",
            old.version
        );
        assert_eq!(std::fs::read_to_string(&project).unwrap(), old.project);
    }
}
