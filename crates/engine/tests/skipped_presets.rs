//! User presets that hold something Tessalith can't use (Note PV): which ones load, after which others, and what is said
//! about them.
use engine::api::*;
use engine::config::{Format, ResizeMode, Target};
use engine::events::*;
use engine::manifest::Manifest;
use engine::presets::{check_chain, PresetFile, PresetRegistry};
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
                    // A fault that the strict parse sees; `a_folder_preset_on_a_given_base_with_a_late_fault_stops` has the
                    // other kind.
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
    let one_name = "\"defaults.validation.mips\": it is written as one quoted key; write it without the quotes, or remove it";
    let quoted = preset(
        "mine",
        "cs-quality",
        "\"defaults.validation.mips\" = \"all\"\n",
    );
    let misspelt =
        preset("mine", "cs-quality", "[suffix_aliases]\nzz9 = \"d\"\n").replace("base =", "bse =");
    let d = fixture();
    let file = d.path().join("presets").join("mine.toml");
    for (text, want) in [(&checks, mips), (&misspelt, base), (&quoted, one_name)] {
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
    let file = file.display();
    let both = format!("{file}: skipped {mips}\n{file} [subtypes.diffuse]: skipped {mips}");
    assert_eq!(says(r), both);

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
}

/// Checks that ended up in the table of the aliases are lost with it.
#[test]
fn a_check_in_the_alias_table_is_asked_for() {
    for table in [
        "[suffix_aliases.zz9]\nvalidation.mips = \"all\"\n",
        "[suffix_aliases.validation]\nmips = \"all\"\n",
    ] {
        let d = fixture();
        let text = preset("mine", "fast-preview", table);
        let file = put(d.path().join("presets/mine.toml"), &text);
        let (_, events) = plan(req(d.path())).unwrap();
        assert_eq!(codes(&said(&events)), [REFUSED], "{table}");
        let mut r = req(d.path());
        r.user_presets = None;
        r.preset_files = vec![file];
        let says = says(r);
        assert!(says.contains("write validation.mips = \"all\""), "{says}");
    }
}

/// One error asks for everything: what the project's file lost and what each preset in use did, whichever way it was found.
#[test]
fn every_open_choice_is_in_one_error() {
    let d = fixture();
    let project = "target = \"skyrim\"\n[defaults]\nvalidation.mips = \"al\"\n";
    put(d.path().join("in/sdc.toml"), project);
    let late = |id: &str, rest: &str| {
        let tables = format!("[defaults]\nvalidation.mips = \"of\"\n{rest}");
        preset(id, "cs-quality", &tables)
    };
    let early = |id: &str| preset(id, "cs-quality", "target = \"skyrim\"\n");
    let alias = "[suffix_aliases]\nzz9 = \"d\"\n";
    let (folder, given) = (d.path().join("presets"), d.path().join("given"));
    for (chosen, files, asked) in [
        // Found by the check of the run, by the strict reading, and one of each.
        (late("mine", ""), vec![], ["mine.toml"].as_slice()),
        (early("mine"), vec![], &["mine.toml"]),
        (
            early("mine"),
            vec![late("other", alias)],
            &["mine.toml", "other.toml"],
        ),
        (
            late("mine", ""),
            vec![early("other")],
            &["mine.toml", "other.toml"],
        ),
        (
            early("mine"),
            vec![early("other")],
            &["mine.toml", "other.toml"],
        ),
    ] {
        for in_folder in [false, true] {
            let _ = std::fs::remove_dir_all(&folder);
            let dir = if in_folder { &folder } else { &given };
            let mine = put(dir.join("mine.toml"), &chosen);
            let mut r = req(d.path());
            r.preset = Some("mine".into());
            if !in_folder {
                r.preset_files.push(mine);
            }
            for text in &files {
                r.preset_files.push(put(given.join("other.toml"), text));
            }
            let says = says(r);
            let lines: Vec<&str> = says.lines().collect();
            assert_eq!(lines.len(), 2 + asked.len(), "{says}");
            for part in [
                "sdc.toml: skipped \"target",
                "sdc.toml: skipped \"validation",
            ] {
                assert_eq!(
                    lines.iter().filter(|l| l.starts_with(part)).count(),
                    1,
                    "{says}"
                );
            }
            for file in asked {
                assert_eq!(
                    lines.iter().filter(|l| l.contains(file)).count(),
                    1,
                    "{says}"
                );
            }
        }
    }
}

/// Neither file loads today, so the first one by name wins what both claim, whatever each was refused for.
#[test]
fn refused_files_are_tried_in_file_order() {
    let early =
        |size: &str| format!("bogus = 1\n[defaults]\nresize_floor = 1\nresize = \"{size}\"\n");
    let late =
        |size: &str| format!("[defaults]\nbogus = 1\nresize_floor = 1\nresize = \"{size}\"\n");
    for (first, second) in [
        (early("half"), late("quarter")),
        (late("half"), early("quarter")),
        (early("half"), early("quarter")),
    ] {
        for (ids, aliases, stem) in [
            (["mine", "mine"], "", "rock"),
            (["one", "two"], "[suffix_aliases]\nzz9 = \"d\"\n", "cup"),
        ] {
            let d = fixture();
            let dir = d.path().join("presets");
            for ((name, version), (id, text)) in [("a.toml", "first"), ("b.toml", "second")]
                .into_iter()
                .zip(ids.into_iter().zip([&first, &second]))
            {
                let text = preset(id, "cs-quality", &format!("{text}{aliases}"));
                let text = text.replace("version = \"1\"", &format!("version = \"{version}\""));
                put(dir.join(name), &text);
            }
            let mut r = req(d.path());
            if ids[0] == ids[1] {
                r.preset = Some("mine".into());
            }
            let ((_, records, _), said) = run(r);
            assert_eq!(codes(&said), [REFUSED, SKIPPED]);
            assert!(said[0].1.contains("b.toml"), "{said:?}");
            let (key, record) = records.iter().find(|(key, _)| key.contains(stem)).unwrap();
            assert_eq!(record["preset"]["version"], "first", "{key}");
            // The height, in the header of the file on disk.
            let dds = std::fs::read(d.path().join("out").join(key)).unwrap();
            assert_eq!(dds[12..16], 16u32.to_le_bytes(), "{key}");
        }
    }
}

/// Another preset's fault is no reason to touch one that this run can use as it is, even where they share a chain.
#[test]
fn a_preset_that_passes_keeps_its_hash_beside_one_that_fails() {
    for base in ["cs-quality", "mine"] {
        let d = fixture();
        put(
            d.path().join("in/sdc.toml"),
            "[defaults]\nformat = \"bc7\"\n",
        );
        let hidden = "[defaults]\nformat = \"bc9\"\n";
        let mine = put(
            d.path().join("mine.toml"),
            &preset("mine", "cs-quality", hidden),
        );
        let mut r = req(d.path());
        r.preset = Some("mine".into());
        r.preset_files = vec![mine];
        let (today, none) = run(r.clone());
        assert_eq!(none, []);

        let other = "[defaults]\nbogus = 1\n[suffix_aliases]\nxx9 = \"d\"\n";
        r.preset_files.push(put(
            d.path().join("other.toml"),
            &preset("other", base, other),
        ));
        let (now, said) = run(r);
        assert_eq!(now, today, "{base}");
        assert_eq!(codes(&said), [SKIPPED]);
        assert!(said[0].1.contains("other.toml"), "{said:?}");
    }
}

/// The chosen preset hides its base's fault, so the base keeps its text while another preset is cleaned.
#[test]
fn a_base_whose_fault_is_hidden_keeps_its_hash() {
    let d = fixture();
    let late = |format: &str| format!("[defaults]\nformat = \"{format}\"\n");
    let mut r = req(d.path());
    r.preset = Some("mine".into());
    r.preset_files = vec![
        put(
            d.path().join("ground.toml"),
            &preset("ground", "cs-quality", &late("bc9")),
        ),
        put(
            d.path().join("mine.toml"),
            &preset("mine", "ground", &late("bc7")),
        ),
    ];
    let (today, none) = run(r.clone());
    assert_eq!(none, []);
    let other = "[defaults]\nbogus = 1\n[suffix_aliases]\nxx9 = \"d\"\n";
    let other = put(
        d.path().join("other.toml"),
        &preset("other", "cs-quality", other),
    );
    r.preset_files.push(other);
    let (now, said) = run(r.clone());
    assert_eq!(now, today);
    assert_eq!(codes(&said), [SKIPPED]);
    assert!(said[0].1.contains("other.toml"), "{said:?}");

    // The chosen one fails by itself: without its fault the rest passes as it is.
    r.preset_files.pop();
    let faulty = late("bc7").replace("[defaults]", "[defaults]\nbogus = 1");
    put(
        d.path().join("mine.toml"),
        &preset("mine", "ground", &faulty),
    );
    let (now, said) = run(r);
    assert_eq!(now, today);
    assert_eq!(codes(&said), [SKIPPED], "{said:?}");
    assert!(said[0].1.contains("mine.toml"), "{said:?}");
}

/// Every setting that a profile has to have, for a preset without a base. Its mipmaps are an older preset's (Note RC).
const WHOLE: &str = r#"
color = { content = "linear", tag = "unorm" }
alpha = { policy = "remove", threshold = 127, compare = "gt", exact_opaque = false }
channels = { flip_green = false, reconstruct_z = false, grayscale_source = "r" }
mips = { levels = "full", filter = "box", normal = "renormalize", normal_base = "renormalize", bake_clamp = 0.25, coverage = "auto" }
format = "bc7"
header = "auto"
encoder = { effort = "default", perceptual = false, bc45_search_radius = "default" }
packing = { enabled = true, roughness_default = 0.5, prefer = "prepacked" }
"#;
/// Swaps red and blue. It loads today, though it is no table.
const SWAPPED: &str = "[subtypes.diffuse]\nchannels = [\"bgra\", false, false, \"r\"]\n";

/// A preset for one suffix is used over the default preset, and passes there. That another preset built on it fails is no
/// reason to touch it.
#[test]
fn a_shared_base_that_works_is_never_cleaned() {
    let d = fixture();
    image::RgbImage::from_pixel(32, 32, Rgb([255, 0, 0]))
        .save(d.path().join("in/armor/cup_zz9.png"))
        .unwrap();
    let alias = format!("[suffix_aliases]\nzz9 = \"d\"\n{SWAPPED}");
    let ground = preset("ground", "", &alias).replace("base = \"\"\n", "");
    let file = d.path().join("mine.toml");
    let mut r = req(d.path());
    r.preset = Some("mine".into());
    r.preset_files = vec![put(d.path().join("ground.toml"), &ground), file.clone()];
    let mine = |fault: &str| preset("mine", "ground", &format!("[defaults]{WHOLE}{fault}"));
    put(file.clone(), &mine(""));
    let (by_hand, old) = run(r.clone());
    assert_eq!(codes(&old), [SKIPPED], "{old:?}");
    assert!(old[0].1.contains("skipped \"mips\""), "{old:?}");
    put(file, &mine("bogus = 1\n"));
    let (now, said) = run(r);
    assert_eq!(codes(&said), [SKIPPED; 2], "{said:?}");
    assert!(said.iter().all(|s| s.1.contains("mine.toml")), "{said:?}");
    assert!(is_blue(&now, "cup"));
    assert_eq!(now, by_hand);
}

/// Whether the first pixel of `name`'s output is blue.
fn is_blue(ran: &Ran, name: &str) -> bool {
    let at = ran.1.keys().position(|key| key.contains(name)).unwrap();
    let f = engine::dds::read_dds(&ran.2[at]).unwrap();
    let (w, h, level) = f.levels[0].clone();
    let px = engine::decode::decode_level(f.format, w, h, &f.data[level]).unwrap();
    let engine::decode::Decoded::Ldr(px) = px else {
        panic!("not 8 bit");
    };
    px[0][0] < 8 && px[0][2] > 247
}

/// Note RC: only the mipmaps leave an older preset. The rest is read as it was, so channels written in order still swap
/// red and blue, over a base and in a preset without one, which can't do without them.
#[test]
fn a_retired_mip_line_takes_nothing_else_with_it() {
    let whole: String = (WHOLE.lines().filter(|l| !l.starts_with("channels")))
        .map(|l| format!("{l}\n"))
        .collect();
    let in_order = SWAPPED.split_once('\n').unwrap().1;
    let alone = format!("[defaults]\n{in_order}{whole}");
    let based = format!("[defaults]\nmips.filter = \"box\"\n{SWAPPED}");
    for (base, rest) in [("cs-quality", based), ("", alone)] {
        let text = preset("mine", base, &rest).replace("base = \"\"\n", "");
        for folder in ["presets", "given"] {
            let d = fixture();
            image::RgbImage::from_pixel(32, 32, Rgb([255, 0, 0]))
                .save(d.path().join("in/armor/rock.png"))
                .unwrap();
            let file = put(d.path().join(folder).join("mine.toml"), &text);
            let mut r = req(d.path());
            r.preset = Some("mine".into());
            r.preset_files = (folder == "given").then_some(file).into_iter().collect();
            let (ran, said) = run(r);
            assert_eq!(codes(&said), [SKIPPED], "{folder} {base}: {said:?}");
            assert!(said[0].1.contains("skipped \"mips\""), "{said:?}");
            assert!(is_blue(&ran, "rock"), "{folder} {base}");
        }
    }
}

/// A fault that only the use of an older preset finds is taken out as well.
#[test]
fn a_retired_mip_line_hides_no_other_fault() {
    let rest = "[defaults]\nmips.filter = \"box\"\nformat = \"bc9\"\n";
    for folder in ["presets", "given"] {
        let d = fixture();
        let file = put(
            d.path().join(folder).join("mine.toml"),
            &preset("mine", "cs-quality", rest),
        );
        let mut r = req(d.path());
        r.preset = Some("mine".into());
        r.preset_files = (folder == "given").then_some(file).into_iter().collect();
        let (_, said) = run(r);
        assert_eq!(codes(&said), [SKIPPED; 2], "{folder}: {said:?}");
    }
}

/// A project and a preset that work apart and not together, with nothing to take out of either: the built-in base keeps
/// its mipmaps, and the error is the one there was.
#[test]
fn a_failing_chain_leaves_the_built_in_base_alone() {
    let d = fixture();
    let project = "[subtypes.normal]\nchannels = [\"rgba\", false, false, \"r\"]\n";
    let project = engine::presets::ConfigFile::parse(project, "sdc.toml").unwrap();
    let mine = "[[rules]]\nmatch = {}\n[rules.overrides]\nchannels.flip_green = true\n";
    let file = put(
        d.path().join("mine.toml"),
        &preset("mine", "cs-quality", mine),
    );

    let mut r = PresetRegistry::builtin().unwrap();
    r.add_file(&file).unwrap();
    let ids: Vec<String> = (r.chain("mine").unwrap().iter())
        .map(|p| p.id.clone())
        .collect();
    let before: Vec<_> = ids.iter().map(|id| r.sha256(id)).collect();
    let passes = |c: &[&PresetFile]| check_chain(c, &[&project], Target::Cs).is_ok();
    assert!(!passes(&r.chain("mine").unwrap()));
    assert!(!r.clean_failing(std::slice::from_ref(&ids), passes).unwrap());
    let after: Vec<_> = ids.iter().map(|id| r.sha256(id)).collect();
    assert_eq!(after, before);

    let mut r = req(d.path());
    r.preset = Some("mine".into());
    r.preset_files = vec![file];
    r.project_config_inline = Some(project);
    let says = says(r);
    assert!(
        says.contains("normal") && says.contains("missing field `reconstruct_z`"),
        "{says}"
    );
}

/// The base works for its alias and not for the chosen preset, which has nothing to take out itself. Without what the base
/// swaps it would pass, but the alias would write other colours.
#[test]
fn a_preset_that_only_a_changed_working_base_would_save_stops() {
    let d = fixture();
    let ground = format!("[defaults]{WHOLE}{SWAPPED}[suffix_aliases]\nzz9 = \"d\"\n");
    let ground = preset("ground", "", &ground).replace("base = \"\"\n", "");
    let mine = preset(
        "mine",
        "ground",
        "[subtypes.diffuse]\nchannels.flip_green = true\n",
    );
    let mut r = req(d.path());
    r.preset_files = vec![
        put(d.path().join("ground.toml"), &ground),
        put(d.path().join("mine.toml"), &mine),
    ];
    let (_, old) = run(r.clone());
    assert_eq!(codes(&old), [SKIPPED], "{old:?}");
    r.preset = Some("mine".into());
    let says = says(r);
    assert!(
        says.contains("preset 'mine', diffuse") && says.contains("missing field"),
        "{says}"
    );
}

/// A file with an open choice claims nothing, so the choice is what is said, whichever of the two comes first.
#[test]
fn a_choice_comes_before_a_clash() {
    for (ids, aliases) in [
        (["one", "two"], "[suffix_aliases]\nzz9 = \"d\"\n"),
        (["mine", "mine"], ""),
    ] {
        let d = fixture();
        put(d.path().join("in/sdc.toml"), "target = \"skyrim\"\n");
        let asks = preset(
            ids[0],
            "cs-quality",
            &format!("target = \"skyrim\"\n{aliases}"),
        );
        let asks = put(d.path().join("asks.toml"), &asks);
        let works = preset(ids[1], "cs-quality", aliases);
        let works = put(d.path().join("works.toml"), &works);
        let clashes = preset(ids[1], "fast-preview", aliases);
        let clashes = put(d.path().join("clashes.toml"), &clashes);
        // Before a clash of two others too, and once when it is given twice.
        for files in [
            vec![works.clone(), clashes, asks.clone()],
            vec![asks.clone(), works.clone()],
            vec![works.clone(), asks.clone()],
            vec![asks.clone(), works.clone(), asks.clone()],
        ] {
            let mut r = req(d.path());
            r.preset_files = files.clone();
            let says = says(r);
            let lines: Vec<&str> = says.lines().collect();
            assert_eq!(lines.len(), 2, "{says}");
            assert!(
                lines[0].starts_with("sdc.toml: skipped \"target = skyrim\""),
                "{says}"
            );
            let lead = format!("{}: skipped \"target = skyrim\"", asks.display());
            assert!(lines[1].starts_with(&lead), "{says}");

            let mut registry = PresetRegistry::builtin().unwrap();
            let first = registry.add_user(None, &files).unwrap_err();
            assert!(registry.source(ids[0]).is_none_or(|s| !s.contains("asks")));
            assert_eq!(registry.add_user(None, &files).unwrap_err(), first);
        }
    }
}

/// A preset whose base isn't there still says what it asks itself, chosen or used for its alias.
#[test]
fn a_missing_base_does_not_hide_a_choice() {
    let d = fixture();
    let folder = d.path().join("presets").join("broken.toml");
    let alias = "[suffix_aliases]\nzz9 = \"d\"\n";
    let mips = "[defaults]\nvalidation.mips = \"of\"\n";
    let file = put(
        d.path().join("other.toml"),
        &preset("other", "ground", mips),
    );
    let mut r = req(d.path());
    r.preset_files = vec![file.clone()];
    let choice = format!("{}: skipped \"validation.mips = of\"", file.display());
    for (base, reason) in [
        (
            "target = \"skyrim\"\n",
            format!("{}: skipped \"target = skyrim\"", folder.display()),
        ),
        (
            "base = 3\n",
            format!("{}: skipped \"base = 3\"", folder.display()),
        ),
        ("", "unknown preset 'ground'".to_string()),
    ] {
        let _ = std::fs::remove_file(&folder);
        if !base.is_empty() {
            let text = preset("ground", "cs-quality", "").replace("base = \"cs-quality\"\n", base);
            put(folder.clone(), &text);
        }
        for (chosen, alias) in [(None, alias), (Some("other"), alias), (Some("other"), "")] {
            put(
                file.clone(),
                &preset("other", "ground", &format!("{mips}{alias}")),
            );
            r.preset = chosen.map(str::to_string);
            let says = says(r.clone());
            let lines: Vec<&str> = says.lines().collect();
            assert_eq!(lines.len(), 2, "{chosen:?}: {says}");
            assert!(lines[0].starts_with(&choice), "{says}");
            assert!(lines[1].starts_with(&reason), "{says}");
        }
    }
}

/// Presets of the folder that wait for each other: the message is the choice that all of them wait for, once, with its file
/// and what to write, however far down it is and whether the preset is chosen or used for its alias.
#[test]
fn a_refused_base_does_not_hide_a_choice() {
    let d = fixture();
    let dir = d.path().join("presets");
    let alias = "[suffix_aliases]\nzz9 = \"d\"\n";
    let ground = put(
        dir.join("ground.toml"),
        &preset("ground", "cs-quality", "target = \"skyrim\"\n"),
    );
    put(dir.join("child.toml"), &preset("child", "ground", ""));
    // Another fault, which is only listed.
    let middle = preset("middle", "child", "bogus = 1\n");
    put(dir.join("middle.toml"), &middle);
    put(dir.join("a_last.toml"), &preset("last", "middle", ""));
    let want = format!(
        "{}: skipped \"target = skyrim\": not a value for this setting; write base = \"<preset id>\", and target = \"cs\" or \"vanilla\" if it is for one game, or remove it",
        ground.display()
    );
    let mut r = req(d.path());
    for id in ["ground", "child", "middle", "last"] {
        r.preset = Some(id.into());
        assert_eq!(says(r.clone()), want, "{id}");
    }
    // A given file on top of them, chosen and for its alias.
    let given = put(d.path().join("given.toml"), &preset("given", "last", alias));
    r.preset_files = vec![given];
    for chosen in [None, Some("given")] {
        r.preset = chosen.map(str::to_string);
        assert_eq!(says(r.clone()), want, "{chosen:?}");
    }
    r.preset_files.clear();

    // Each one's own choice, from the top down.
    let own = preset("child", "ground", "[defaults]\nvalidation.mips = \"of\"\n");
    let child = put(dir.join("child.toml"), &own);
    r.preset = Some("last".into());
    let both = says(r.clone());
    let lines: Vec<&str> = both.lines().collect();
    let lead = format!("{}: skipped \"validation.mips = of\"", child.display());
    assert!(
        lines.len() == 2 && lines[0].starts_with(&lead) && lines[1] == want,
        "{both}"
    );

    // A base that is there and wrong in another way is no choice: the reason stays the preset's own.
    put(ground.clone(), "id = \"ground\"\nversion = 1\n");
    put(child.clone(), &preset("child", "ground", ""));
    r.preset = Some("child".into());
    let lead = format!("preset 'child' was skipped: {}: ", child.display());
    assert_eq!(says(r.clone()), format!("{lead}unknown preset 'ground'"));

    // Two that wait for each other, with a choice and without one.
    for (rest, want) in [("target = \"skyrim\"\n", Some(want)), ("", None)] {
        put(ground.clone(), &preset("ground", "child", rest));
        let says = says(r.clone());
        match want {
            Some(want) => assert_eq!(says, want),
            None => assert!(says.starts_with(&lead), "{says}"),
        }
    }
}

/// A preview stands in for a chosen preset that isn't there, not for the missing base of one that is.
#[test]
fn a_preview_stops_at_a_missing_base() {
    let d = fixture();
    let mut r = req(d.path());
    r.plan_only = true;
    r.preset = Some("mine".into());
    r.preset_files = vec![put(d.path().join("mine.toml"), &preset("mine", "nope", ""))];
    assert_eq!(says(r), "unknown preset 'nope'");
}

/// An accepted limit: the folder's preset can't be checked over a base whose fault only shows in use, and nothing uses that
/// base by itself. Choosing it stops with the reason, as before.
#[test]
fn a_folder_preset_on_a_given_base_with_a_late_fault_stops() {
    let d = fixture();
    let child = put(
        d.path().join("presets/child.toml"),
        &preset("child", "ground", ""),
    );
    let late = preset("ground", "cs-quality", "[defaults]\nbogus = 1\n");
    let mut r = req(d.path());
    r.preset_files = vec![put(d.path().join("ground.toml"), &late)];
    let (_, events) = plan(r.clone()).unwrap();
    assert_eq!(codes(&said(&events)), [REFUSED]);
    r.preset = Some("child".into());
    let says = says(r);
    let lead = format!("preset 'child' was skipped: {}: ", child.display());
    assert!(
        says.starts_with(&lead) && says.contains("`bogus`"),
        "{says}"
    );
}

/// The file that declares the id, not one that is only called like it; the name counts when the file says nothing.
#[test]
fn a_refused_preset_is_known_by_the_id_it_declares() {
    let d = fixture();
    let dir = d.path().join("presets");
    let named = put(dir.join("mine.toml"), "id = [\n");
    // Both are refused by the strict reading, so nothing but the id puts this one first.
    let no_version = preset("mine", "nope", "").replace("version = \"1\"\n", "");
    let declares = put(dir.join("z.toml"), &no_version);
    let mut r = req(d.path());
    r.preset = Some("mine".into());
    let lead = |file: &Path| format!("preset 'mine' was skipped: {}: ", file.display());
    let stop = says(r.clone());
    assert!(stop.starts_with(&lead(&declares)), "{stop}");
    r.plan_only = true;
    let all = said(&plan(r.clone()).unwrap().1);
    assert_eq!(codes(&all), [REFUSED, SKIPPED]);
    assert!(
        all[0].1.contains("mine.toml") && all[1].1.contains("z.toml"),
        "{all:?}"
    );

    // An id is compared as the registry does, a file name as Windows does.
    r.plan_only = false;
    std::fs::remove_file(&declares).unwrap();
    assert!(says(r.clone()).starts_with(&lead(&named)));
    std::fs::write(&named, preset("mine", "nope", "")).unwrap();
    r.preset = Some("Mine".into());
    assert_eq!(says(r.clone()), "unknown preset 'Mine'");

    // A link to nothing.
    std::fs::remove_file(&named).unwrap();
    // A junction, which needs no privilege.
    #[cfg(windows)]
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .args([&named, &dir.join("gone")])
        .output()
        .is_ok_and(|o| o.status.success());
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(dir.join("gone"), &named).is_ok();
    if !made {
        eprintln!("skipped: a link cannot be created here");
        return;
    }
    r.preset = Some("mine".into());
    let says = says(r);
    assert!(says.starts_with(&lead(&named)), "{says}");
}

/// The chain of a suffix alias names the refused file as the chosen preset's does.
#[test]
fn an_alias_preset_on_a_refused_base_names_the_file() {
    let d = fixture();
    let broken = preset("ground", "cs-quality", "").replace("version = \"1\"\n", "");
    let broken = put(d.path().join("presets").join("broken.toml"), &broken);
    let mut r = req(d.path());
    let alias = preset("other", "ground", "[suffix_aliases]\nzz9 = \"d\"\n");
    r.preset_files = vec![put(d.path().join("other.toml"), &alias)];
    let says = says(r);
    let lead = format!("preset 'ground' was skipped: {}: ", broken.display());
    assert!(
        says.starts_with(&lead) && says.contains("version"),
        "{says}"
    );
}

/// A preset for one suffix needs no base, though it could not be chosen. In the folder and given by itself it is used, so
/// nothing says that it was skipped.
#[test]
fn a_given_file_that_was_cleaned_is_not_refused_as_well() {
    let d = fixture();
    let text = "schema_version = 1\nid = \"mine\"\nversion = \"1\"\nbogus = 1\n[subtypes.diffuse]\nformat = \"bc1\"\n[suffix_aliases]\nzz9 = \"d\"\n";
    let mut r = req(d.path());
    r.preset_files = vec![put(d.path().join("presets/mine.toml"), text)];
    let ((_, records, _), said) = run(r);
    let (_, cup) = records.iter().find(|(key, _)| key.contains("cup")).unwrap();
    assert_eq!(cup["preset"]["id"], "mine");
    assert_eq!(codes(&said), [SKIPPED], "{said:?}");
}

/// The registry keeps what the file says beside what is used of it, and forgets both together.
#[test]
fn a_cleaned_preset_keeps_its_text_until_it_is_removed() {
    let d = tempfile::tempdir().unwrap();
    let text = preset(
        "mine",
        "cs-quality",
        "bogus = 1\n[defaults]\nformat = \"bc9\"\n[suffix_aliases]\nzz9 = \"d\"\n",
    );
    put(d.path().join("mine.toml"), &text);
    let mut r = PresetRegistry::builtin().unwrap();
    r.add_user(Some(d.path()), &[]).unwrap();
    assert_eq!(r.table("mine"), Some(&toml::from_str(&text).unwrap()));
    assert!(r.get("mine").unwrap().defaults.get("format").is_none());
    assert_eq!(r.skipped().count(), 2);
    r.remove("mine");
    assert!(r.table("mine").is_none() && r.get("mine").is_none());
    assert_eq!((r.alias_for("zz9"), r.skipped().count()), (None, 0));
}

/// The registry is as it was after an open choice, so the choice is there again the next time.
#[test]
fn a_choice_found_in_use_is_asked_again() {
    let d = tempfile::tempdir().unwrap();
    let text = preset(
        "mine",
        "cs-quality",
        "[defaults]\nvalidation.mips = \"of\"\n",
    );
    let mut r = PresetRegistry::builtin().unwrap();
    r.add_file(&put(d.path().join("mine.toml"), &text)).unwrap();
    let chain = r.chain("mine").unwrap();
    let ids = vec![chain.iter().map(|p| p.id.clone()).collect()];
    for _ in 0..2 {
        let passes = |chain: &[&PresetFile]| check_chain(chain, &[], Target::Cs).is_ok();
        let e = r.clean_failing(&ids, passes).unwrap_err();
        assert!(e.to_string().contains("validation.mips = of"), "{e}");
    }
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
    let before = engine::presets::files_read();
    let (_, events) = plan(req(d.path())).unwrap();
    let after = engine::presets::files_read();
    // However many tries a file takes.
    assert_eq!((after.0 - before.0, after.1 - before.1), (4, 4));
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
