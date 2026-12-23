//! User presets that hold something Tessalith can't use (Note PV): which ones load, after which others, and what is said
//! about them.
use engine::api::*;
use engine::config::{Format, ResizeMode, Target};
use engine::events::*;
use engine::manifest::Manifest;
use engine::presets::PresetRegistry;
use image::{ImageBuffer, Rgb};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tempfile::TempDir;

const REFUSED: &str = "CFG-PRESET-SKIPPED";
const SKIPPED: &str = "CFG-SKIPPED";

/// `in/` with a diffuse, and one whose suffix only a preset knows.
fn fixture() -> TempDir {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("in/armor");
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["rock.png", "cup_zz9.png"] {
        ImageBuffer::from_fn(32, 32, |x, y| Rgb([x as u8 * 7, y as u8 * 7, 90]))
            .save(dir.join(name))
            .unwrap();
    }
    d
}

/// The path comes back with one kind of separator, as the texts show it.
fn put(path: PathBuf, text: &str) -> PathBuf {
    let path: PathBuf = path.components().collect();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    path
}

/// A preset file: `rest` holds more top-level keys, then tables.
fn preset(id: &str, base: &str, rest: &str) -> String {
    format!("schema_version = 1\nid = \"{id}\"\nversion = \"1\"\nbase = \"{base}\"\n{rest}")
}

/// Presets from `presets/`; the mode and the preset are left to the files.
fn req(d: &Path) -> BatchRequest {
    let mut r = BatchRequest::new(vec![d.join("in")], d.join("out"), Target::Cs);
    r.target = None;
    r.recursive = true;
    r.accept = engine::policy::AcceptSuggestions::High;
    r.jobs = 1;
    r.user_presets = Some(d.join("presets"));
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

fn says(r: BatchRequest) -> String {
    plan(r).map(|_| ()).unwrap_err().to_string()
}

/// The code and text of each warning about a preset or a setting, in order.
fn said(events: &[EngineEvent]) -> Vec<(String, String)> {
    events
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::Warning(w) if [REFUSED, SKIPPED].contains(&w.code.as_str()) => {
                Some((w.code.as_str().to_string(), w.message.clone()))
            }
            _ => None,
        })
        .collect()
}

fn codes(said: &[(String, String)]) -> Vec<&str> {
    said.iter().map(|(code, _)| code.as_str()).collect()
}

/// What a run writes and records, without batch ids and times, its mode, and what it says about presets.
type Ran = (Target, BTreeMap<String, Value>, Vec<Vec<u8>>);

fn run(r: BatchRequest) -> (Ran, Vec<(String, String)>) {
    let out = r.output_root.clone();
    let _ = std::fs::remove_dir_all(&out);
    let sink = Arc::new(VecSink::default());
    let rep = Reporter::new(sink.clone(), "t");
    let (engine, cancel) = (Engine::new().unwrap(), CancelToken::default());
    let plan = engine.plan(r, &rep, &cancel).unwrap();
    let target = plan.target;
    let sum = engine.run(plan, &rep, &cancel).unwrap();
    assert!(sum.converted > 0 && sum.failed == 0, "{sum:?}");
    let records: BTreeMap<String, Value> = Manifest::at(&out)
        .read()
        .unwrap()
        .into_iter()
        .map(|(key, e)| {
            let mut v = e.raw;
            for key in ["ts", "output_stamp"] {
                v.as_object_mut().unwrap().remove(key);
            }
            (key.to_string(), v)
        })
        .collect();
    let outputs = records
        .keys()
        .map(|key| std::fs::read(out.join(key)).unwrap())
        .collect();
    ((target, records, outputs), said(&sink.take()))
}

/// Pins today's winners: whatever a file that needs cleaning claims, a preset that loads without it keeps its id, its
/// alias and with them the mode, the output paths and the records.
#[test]
fn a_tolerated_preset_never_displaces_a_working_one() {
    let good = preset(
        "mine",
        "vanilla-quality",
        "target = \"vanilla\"\n[subtypes.diffuse]\nformat = \"bc1\"\n[suffix_aliases]\nzz9 = \"d\"\n",
    );
    let odd = good.replace("[subtypes", "[defaults]\nalpha.threshold = inf\n[subtypes");
    let clash = |id: &str, fault: &str| {
        let tables =
            "[subtypes.diffuse]\nresize = \"half\"\n[suffix_aliases]\nzz9 = \"n\"\n".to_string();
        preset(id, "cs-quality", &format!("{fault}{tables}"))
    };
    // A fault the strict parse sees, and one that only the check of a loaded preset does.
    let faults = ["bogus = 1\n", "[defaults]\nbogus = 1\n"];
    let mut runs = 0;
    for good in [&good, &odd] {
        for id in ["mine", "other"] {
            for (good_name, bad_name) in [("a.toml", "b.toml"), ("b.toml", "a.toml")] {
                for as_file in [false, true] {
                    // The clean one stands for a preset that today loses to a file with an `inf`.
                    for fault in faults.iter().chain((good_name == "a.toml").then_some(&"")) {
                        if as_file && fault.is_empty() {
                            continue;
                        }
                        let d = fixture();
                        let mut r = req(d.path());
                        put(d.path().join("in/sdc.toml"), "preset = \"mine\"\n");
                        let dir = if as_file { "given" } else { "presets" };
                        let file = put(d.path().join(dir).join(good_name), good);
                        if as_file {
                            r.preset_files = vec![file];
                        }
                        let (today, none) = run(r.clone());
                        assert_eq!(none, []);
                        assert!(!today.1.is_empty());
                        assert_eq!(today.0, Target::Vanilla);
                        let bad = d.path().join("presets").join(bad_name);
                        put(bad, &clash(id, fault));
                        let (now, said) = run(r);
                        assert_eq!(now, today, "{id} {good_name} {as_file} {fault:?}");
                        assert_eq!(codes(&said), [REFUSED], "{said:?}");
                        assert!(said[0].1.contains(bad_name), "{said:?}");
                        runs += 1;
                    }
                }
            }
        }
    }
    assert_eq!(runs, 36);
}

/// Four presets with clashing ids: `a` can't be used as it is, and `b` is based on its id. As for any unknown setting
/// before Note PV, `d` holds `chosen`: `b` had no base while the ids were given out.
#[test]
fn a_faulty_base_leaves_the_id_to_the_same_preset_as_before() {
    let d = fixture();
    let dir = d.path().join("presets");
    for (name, id, base, rest) in [
        ("a.toml", "mine", "cs-quality", "[defaults]\nbogus = 1\n"),
        ("b.toml", "chosen", "mine", ""),
        ("c.toml", "mine", "cs-quality", ""),
        (
            "d.toml",
            "chosen",
            "cs-quality",
            "[defaults]\nresize = \"half\"\n",
        ),
    ] {
        put(dir.join(name), &preset(id, base, rest));
    }
    let mut r = req(d.path());
    r.preset = Some("chosen".into());
    let (p, events) = plan(r).unwrap();
    assert!(p.registry.source("chosen").unwrap().ends_with("d.toml"));
    assert!(p.registry.source("mine").unwrap().ends_with("c.toml"));
    assert_eq!(p.jobs[0].profile.resize, ResizeMode::Half);
    assert_eq!(codes(&said(&events)), [REFUSED, REFUSED]);
}

/// A `--preset-file` that loads today keeps every byte of its meaning: a value that the project's own replaces, and a file
/// that nothing uses.
#[test]
fn a_preset_file_that_loads_today_is_untouched() {
    let d = fixture();
    let hidden = "[defaults]\nformat = \"bc9\"\nalpha.threshold = inf\n";
    let file = put(
        d.path().join("mine.toml"),
        &preset("mine", "cs-quality", hidden),
    );
    let mut strict = PresetRegistry::builtin().unwrap();
    strict.add_file(&file).unwrap();
    put(
        d.path().join("in/sdc.toml"),
        "[defaults]\nformat = \"bc7\"\n",
    );
    let mut r = req(d.path());
    r.preset_files = vec![file.clone()];
    r.preset = Some("mine".into());
    let (p, events) = plan(r).unwrap();
    assert_eq!(said(&events), []);
    assert_eq!(p.registry.sha256("mine"), strict.sha256("mine"));

    for unused in [
        preset("mine", "cs-quality", "[defaults]\nbogus = 1\n"),
        preset(
            "mine",
            "cs-quality",
            "[defaults]\nvalidation.mips = \"of\"\n",
        ),
        preset("mine", "nope", ""),
    ] {
        put(file.clone(), &unused);
        let mut r = req(d.path());
        r.preset_files = vec![file.clone()];
        let (p, events) = plan(r).unwrap();
        assert_eq!(said(&events), [], "{unused}");
        assert!(p.registry.get("mine").is_some());

        // The folder's own file, given by itself as well: refused as the one, loaded as the other.
        let mut r = req(d.path());
        let ours = put(d.path().join("presets").join("mine.toml"), &unused);
        r.preset_files = vec![ours];
        let (p, events) = plan(r).unwrap();
        assert_eq!(codes(&said(&events)), [REFUSED], "{unused}");
        assert!(p.registry.get("mine").is_some());
        std::fs::remove_dir_all(d.path().join("presets")).unwrap();
    }
}

/// In use, it loads without what can't be used, and is the same preset as the file without that text.
#[test]
fn a_preset_file_in_use_loads_without_the_bad_parts() {
    let good = "[defaults]\nresize = \"half\"\n[suffix_aliases]\nzz9 = \"d\"\n";
    for (bad, want) in [
        (
            good.replace("[defaults]", "[defaults]\nbogus = 1"),
            "\"bogus\": unknown setting",
        ),
        (format!("bogus = 1\n{good}"), "\"bogus\": unknown setting"),
        (
            good.replace("[defaults]", "[defaults]\nformat_requested = \"bc3\""),
            "\"format_requested\": the planner records it",
        ),
    ] {
        // Chosen, the base of the chosen one, or used through its alias alone.
        for chosen in ["mine", "child", "cs-quality"] {
            let d = fixture();
            let file = put(
                d.path().join("mine.toml"),
                &preset("mine", "cs-quality", good),
            );
            let child = put(d.path().join("child.toml"), &preset("child", "mine", ""));
            let mut r = req(d.path());
            r.preset_files = vec![child, file.clone()];
            r.preset = Some(chosen.into());
            let (ran, none) = run(r.clone());
            assert_eq!(none, []);
            put(file.clone(), &preset("mine", "cs-quality", &bad));
            let (now, said) = run(r);
            assert_eq!(now, ran, "{chosen}: {bad}");
            assert_eq!(codes(&said), [SKIPPED], "{said:?}");
            let lead = format!("{}: skipped {want}", file.display());
            assert!(said[0].1.starts_with(&lead), "{said:?}");
        }
    }
}

/// Each preset waits until its base is there, whichever of the two needs cleaning.
#[test]
fn a_preset_waits_for_its_base() {
    let (clean, fault) = ("", "[defaults]\nbogus = 1\n");
    for (child, base) in [(clean, fault), (fault, fault), (fault, clean)] {
        for (child_name, base_name) in [("a.toml", "b.toml"), ("b.toml", "a.toml")] {
            for base_dir in ["presets", "given"] {
                let d = fixture();
                let diffuse = "[subtypes.diffuse]\nresize = \"half\"\n";
                let bc1 = "[subtypes.diffuse]\nformat = \"bc1\"\n";
                put(
                    d.path().join("presets").join(child_name),
                    &preset("child", "ground", &format!("{child}{diffuse}")),
                );
                let ground = put(
                    d.path().join(base_dir).join(base_name),
                    &preset("ground", "cs-quality", &format!("{base}{bc1}")),
                );
                let mut r = req(d.path());
                r.preset = Some("child".into());
                if base_dir == "given" {
                    // The strict parse has to refuse it: nothing else asks for this file by itself.
                    let bogus = if base.is_empty() { "" } else { "bogus = 1\n" };
                    put(
                        ground.clone(),
                        &preset("ground", "cs-quality", &format!("{bogus}{bc1}")),
                    );
                    r.preset_files = vec![ground];
                }
                let (p, events) = plan(r).unwrap();
                let profile = &p.jobs.iter().find(|j| j.input.ends_with("rock.png"));
                let profile = &profile.unwrap().profile;
                assert_eq!(
                    (profile.format, profile.resize),
                    (Format::Bc1, ResizeMode::Half)
                );
                let faults = [child, base].iter().filter(|t| !t.is_empty()).count();
                assert_eq!(codes(&said(&events)), vec![SKIPPED; faults]);
            }
        }
    }
}

/// Without its check or its base it would be another preset, so it isn't loaded.
#[test]
fn a_preset_that_checks_less_is_refused() {
    let mips = "\"validation.mips = of\": not a value for this setting; write validation.mips = \"all\" or validation.mips = \"smallest\", or remove it";
    let base = "\"bse\": unknown setting; did you mean \"base\"? Write base = \"<preset id>\", and target = \"cs\" or \"vanilla\" if it is for one game, or remove it";
    let checks = preset(
        "mine",
        "cs-quality",
        "[defaults]\nvalidation.mips = \"of\"\n",
    );
    let misspelt =
        preset("mine", "cs-quality", "[suffix_aliases]\nzz9 = \"d\"\n").replace("base =", "bse =");
    let d = fixture();
    let file = d.path().join("presets").join("mine.toml");
    for (text, want) in [(&checks, mips), (&misspelt, base)] {
        put(file.clone(), text);
        let (p, events) = plan(req(d.path())).unwrap();
        assert!(p.registry.get("mine").is_none());
        let said = said(&events);
        assert_eq!(codes(&said), [REFUSED]);
        assert!(said[0].1.ends_with(want), "{said:?}");
        let mut r = req(d.path());
        r.preset = Some("mine".into());
        let says = says(r);
        assert!(says.ends_with(want), "{says}");
        assert!(says.contains(&file.display().to_string()), "{says}");
    }

    // In a type's table, and two at once: the file is named once in the reason.
    let two =
        "[defaults]\nvalidation.mips = \"of\"\n[subtypes.diffuse]\nvalidation.mips = \"of\"\n";
    put(file.clone(), &preset("mine", "cs-quality", two));
    let (_, events) = plan(req(d.path())).unwrap();
    let reasons: Vec<&Value> = events
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::Warning(w) if w.code.as_str() == REFUSED => Some(&w.data["reason"]),
            _ => None,
        })
        .collect();
    let both = format!("{mips}\n[subtypes.diffuse]: {mips}");
    assert_eq!(reasons, [&both]);
    let mut r = req(d.path());
    r.preset = Some("mine".into());
    let lead = format!("preset 'mine' was skipped: {}: ", file.display());
    assert_eq!(says(r), format!("{lead}{both}"));

    // Given by itself: an error when it is in use, or when the strict parse refuses it.
    let given = d.path().join("given.toml");
    for (text, chosen, want) in [
        (&checks, Some("mine"), mips),
        (&misspelt, Some("mine"), base),
        (&misspelt, None, base),
    ] {
        std::fs::remove_dir_all(d.path().join("presets")).ok();
        put(given.clone(), text);
        let mut r = req(d.path());
        r.preset_files = vec![given.clone()];
        r.preset = chosen.map(str::to_string);
        let Err(EngineError::Config(says)) = plan(r).map(|_| ()) else {
            panic!("{text}");
        };
        let lead = format!("{}: skipped ", given.display());
        assert_eq!(says, format!("{lead}{want}"));
    }

    // What the project's file asks comes first.
    put(given.clone(), &checks);
    let mut r = req(d.path());
    r.preset_files = vec![given];
    r.preset = Some("mine".into());
    put(d.path().join("in/sdc.toml"), "target = \"skyrim\"\n");
    assert!(says(r).starts_with("sdc.toml: skipped \"target = skyrim\""));
}

/// `helper.fills` does something in `[files]` only, so its loss leaves a preset as it is and asks nothing.
#[test]
fn a_lost_fill_in_a_preset_asks_nothing() {
    let d = fixture();
    let fills = preset("mine", "cs-quality", "[defaults]\nhelper.fills = []\n");
    put(d.path().join("presets").join("mine.toml"), &fills);
    let mut r = req(d.path());
    r.preset = Some("mine".into());
    let (p, _) = plan(r).unwrap();
    assert_eq!(p.preset_id, "mine");
    let open: Vec<bool> = p.registry.skipped().map(|s| s.is_open()).collect();
    assert_eq!(open, [false]);
}

#[test]
fn one_bad_alias_goes_alone() {
    let d = fixture();
    let aliases = "[suffix_aliases]\nn = \"rmaos\"\nzz9 = \"d\"\n";
    let file = put(
        d.path().join("presets/mine.toml"),
        &preset("mine", "cs-quality", aliases),
    );
    let (p, events) = plan(req(d.path())).unwrap();
    assert_eq!(p.registry.alias_for("zz9"), Some(("d", "mine")));
    assert_eq!(p.registry.alias_for("n"), None);
    assert_eq!(
        said(&events),
        [(
            SKIPPED.to_string(),
            format!(
                "{} [suffix_aliases]: skipped \"n = rmaos\": suffix alias 'n' is a canonical suffix",
                file.display()
            )
        )]
    );

    // Two that need cleaning: the clash refuses the later one, whole and with the words the GUI's row reads.
    put(
        d.path().join("presets/other.toml"),
        &preset("other", "cs-quality", aliases),
    );
    let (p, events) = plan(req(d.path())).unwrap();
    assert!(p.registry.get("other").is_none());
    let reasons: Vec<Value> = events
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::Warning(w) if w.code.as_str() == REFUSED => Some(w.data["reason"].clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        reasons,
        ["CFG-INVALID: preset 'other': suffix alias 'zz9' is already declared by preset 'mine'"]
    );
}

#[test]
fn each_preset_skip_is_reported_once() {
    // A hidden preset, and one that takes three tries: its base is based on another that needs cleaning.
    let d = fixture();
    let dir = d.path().join("presets");
    let bad = |id: &str, base: &str| preset(id, base, "hidden = true\nbogus = 1\n");
    put(dir.join("a.toml"), &bad("a", "b"));
    put(dir.join("b.toml"), &bad("b", "c"));
    let last = put(dir.join("c.toml"), &bad("c", "cs-quality"));
    put(dir.join("d.toml"), &bad("d", "nope"));
    let (_, events) = plan(req(d.path())).unwrap();
    let all = said(&events);
    assert_eq!(codes(&all), [REFUSED, SKIPPED, SKIPPED, SKIPPED]);
    assert!(all[0].1.contains("unknown preset 'nope'"), "{all:?}");
    for name in ["a.toml", "b.toml", "c.toml", "d.toml"] {
        assert_eq!(all.iter().filter(|s| s.1.contains(name)).count(), 1);
    }

    // The folder's file given as `--preset-file` too, with a fault of either kind.
    std::fs::remove_file(dir.join("d.toml")).unwrap();
    let late = "[defaults]\nbogus = 1\n[suffix_aliases]\nzz9 = \"d\"\n";
    for text in [bad("c", "cs-quality"), preset("c", "cs-quality", late)] {
        put(last.clone(), &text);
        let mut r = req(d.path());
        r.preset_files = vec![last.clone(), last.clone()];
        let (_, events) = plan(r.clone()).unwrap();
        assert_eq!(codes(&said(&events)), [SKIPPED; 3], "{text}");
        let checked = Engine::new().unwrap().preflight(&r).unwrap();
        assert_eq!(checked.warnings.len(), 3);
    }
}

/// The preset in use stops the run with the reason of its file. A plan made to be looked at goes on with the default and
/// names the file once.
#[test]
fn a_refused_preset_in_use_stops() {
    let d = fixture();
    // The id is not the file's name.
    let file = put(
        d.path().join("presets/file.toml"),
        &preset("mine", "nope", "target = \"vanilla\"\n"),
    );
    let (project, user) = (d.path().join("in/sdc.toml"), d.path().join("user.toml"));
    let mut r = req(d.path());
    r.user_config = Some(user.clone());

    let (_, events) = plan(r.clone()).unwrap();
    assert_eq!(codes(&said(&events)), [REFUSED]);

    let by_user = user.display().to_string();
    for (at, name) in [(&project, "sdc.toml"), (&user, by_user.as_str())] {
        for (id, why, others) in [
            (
                "mine",
                format!("{} was skipped: unknown preset 'nope'", file.display()),
                vec![],
            ),
            ("gone", "the preset is not installed".into(), vec![REFUSED]),
        ] {
            put(at.clone(), &format!("preset = \"{id}\"\n"));
            let stop = plan(r.clone()).map(|_| ()).unwrap_err();
            assert_eq!(stop.exit_code(), 2);
            let want = match id {
                "mine" => format!(
                    "preset 'mine' was skipped: {}: unknown preset 'nope'",
                    file.display()
                ),
                _ => "unknown preset 'gone'".to_string(),
            };
            assert_eq!(stop.to_string(), want);

            let mut look = r.clone();
            look.plan_only = true;
            let (p, events) = plan(look).unwrap();
            assert_eq!((p.preset_id.as_str(), p.target), ("cs-quality", Target::Cs));
            let mut said = said(&events);
            let entry = said.pop().unwrap();
            assert_eq!(codes(&said), others);
            assert_eq!(
                entry,
                (
                    SKIPPED.to_string(),
                    format!("{name}: skipped \"preset = {id}\": {why}")
                )
            );
            let data = events
                .iter()
                .find_map(|e| match &e.kind {
                    EventKind::Warning(w) if w.message == entry.1 => Some(&w.data),
                    _ => None,
                })
                .unwrap();
            assert_eq!(data["choice"], "preset");
            assert_eq!(data["settled"], false);
        }
        std::fs::remove_file(at).unwrap();
    }

    // Not readable at all: the file is known by its name.
    put(file.clone(), "id = [\n");
    r.preset = Some("file".into());
    let lead = format!("preset 'file' was skipped: {}: ", file.display());
    assert!(says(r.clone()).starts_with(&lead));
}
