//! What `sdc` says when a command cannot run (Note PT): the nearest valid name, every bad `--set` at once, and one
//! JSON object with `--json`.
use serde_json::Value;
use std::path::Path;
use std::process::Output;

mod common;
use common::sdc;

fn code(o: &Output) -> i32 {
    o.status.code().expect("sdc was killed by a signal")
}

fn text(b: &[u8]) -> String {
    String::from_utf8(b.to_vec()).unwrap()
}

/// `sdc <args>` run in `dir`.
fn run_in(dir: &Path, args: &[&str]) -> Output {
    sdc().current_dir(dir).args(args).output().unwrap()
}

/// Spec 2: every bad `--set` and `--allow` in one error, each with the nearest valid name.
#[test]
fn every_bad_set_is_listed_with_the_nearest_name() {
    let o = sdc()
        .args(["convert", "in", "--set", "mips.bake_clmp=0.3"])
        .args(["--set", "format=bc9"])
        .args(["--set", "mips.bake_clamp=abc", "--set", "subtype=nrmal"])
        .args(["--set", "file:**/x.png.mips.bake_clmp=0.2"])
        .args(["--allow", "DIM-SMAL"])
        .output()
        .unwrap();
    assert_eq!(code(&o), 2);
    let e = text(&o.stderr);
    for want in [
        "'mips.bake_clmp=0.3': unknown field 'mips.bake_clmp'; did you mean 'mips.bake_clamp'?",
        "'format=bc9': unknown variant `bc9`, expected one of `bc1`",
        "'mips.bake_clamp=abc': invalid type",
        "'subtype=nrmal': unknown type 'nrmal'; did you mean 'normal'?",
        "expected file:<glob>.<field>; did you mean 'mips.bake_clamp'?",
        "--allow DIM-SMAL: unknown code; did you mean 'DIM-SMALL'?",
    ] {
        assert!(e.contains(want), "{want}\n{e}");
    }
    assert_eq!(e.lines().count(), 6, "{e}");
}

#[test]
fn an_error_with_json_is_one_object_on_stdout() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("in")).unwrap();
    std::fs::write(d.path().join("bad.toml"), "[subtypes.difuse]\n").unwrap();
    for (args, want) in [
        (
            &["convert", "in", "--nope"][..],
            "unexpected argument '--nope'",
        ),
        (&["convert", "missing"], "input not found: missing"),
        (
            &["inspect", "in", "--set", "garbage"],
            "expected <field>=<value>",
        ),
        (
            &["convert", "in", "--config", "bad.toml"],
            "did you mean 'diffuse'?",
        ),
        (&["validate", "in"], "is a folder; give .dds files"),
    ] {
        let plain = run_in(d.path(), args);
        assert_eq!(code(&plain), 2, "{args:?}: {}", text(&plain.stderr));
        assert!(
            text(&plain.stderr).contains(want),
            "{args:?} should say {want}: {}",
            text(&plain.stderr)
        );
        assert!(plain.stdout.is_empty(), "{args:?}: {}", text(&plain.stdout));

        let json = run_in(d.path(), &[args, &["--json"]].concat());
        assert_eq!(code(&json), 2, "{args:?}: {}", text(&json.stderr));
        let stderr = text(&json.stderr);
        assert!(stderr.contains(want), "{args:?}");
        let out = text(&json.stdout);
        assert_eq!(out.lines().count(), 1, "{args:?}: {out}");
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["kind"], "error", "{out}");
        assert_eq!(v["exit_code"], 2, "{out}");
        assert_eq!(v["schema"], 1, "{out}");
        let message = v["message"].as_str().unwrap();
        assert!(message.contains(want), "{args:?}: {message}");
        assert!(!message.contains('\u{1b}'), "{args:?}: {message:?}");
        let said = stderr.strip_prefix("sdc: ").unwrap_or(&stderr);
        assert_eq!(format!("{message}\n"), said, "{args:?}");
    }
    let help = run_in(d.path(), &["convert", "--help", "--json"]);
    assert_eq!(code(&help), 0);
    assert!(!text(&help.stdout).contains(r#""kind""#));
    // After `--` the word is a file name, not the flag.
    let file = run_in(d.path(), &["convert", "--nope", "--", "--json"]);
    assert_eq!(code(&file), 2);
    assert!(file.stdout.is_empty(), "{}", text(&file.stdout));
}

/// An engine error that stops the run is reported the same way, with its own exit code.
#[test]
fn a_fatal_error_with_json_ends_stdout_with_the_object() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("in")).unwrap();
    std::fs::write(d.path().join("outfile"), b"x").unwrap();
    let o = run_in(d.path(), &["convert", "in", "--json", "-o", "outfile"]);
    assert_eq!(code(&o), 3, "{}", text(&o.stderr));
    let out = text(&o.stdout);
    let v: Value = serde_json::from_str(out.lines().last().unwrap()).unwrap();
    assert_eq!(v["kind"], "error", "{out}");
    assert_eq!(v["exit_code"], 3, "{out}");
    assert!(
        v["message"].as_str().unwrap().starts_with("output root"),
        "{out}"
    );
}

/// The names come from three places: the engine's own field, type and code lists, and serde's "expected" list.
#[test]
fn a_misspelled_config_key_gets_the_nearest_name() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("in")).unwrap();
    for (toml, want) in [
        ("[defaults.color]\ncontnt = \"srgb\"\n", "content"),
        ("[defaults.validation]\nmpis = \"all\"\n", "mips"),
        (
            "[[rules]]\nmatch = { glob = \"**/x.png\" }\noverrides = { color = { contnt = \"srgb\" } }\n",
            "color.content",
        ),
        ("[files.\"a.png\"]\nallow = [\"DIM-SMAL\"]\n", "DIM-SMALL"),
        ("[files.\"b.png\"]\nsubtype = \"nrmal\"\n", "normal"),
    ] {
        std::fs::write(d.path().join("c.toml"), toml).unwrap();
        let o = run_in(d.path(), &["convert", "in", "--config", "c.toml"]);
        assert_eq!(code(&o), 2, "{toml}: {}", text(&o.stderr));
        let e = text(&o.stderr);
        assert!(
            e.trim_end()
                .ends_with(&format!("; did you mean '{want}'?")),
            "{want}\n{e}"
        );
    }
}

/// An engine error text can become an event, and the events must not change: the hint is only on the final error.
#[test]
fn an_event_keeps_the_engine_text() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("in")).unwrap();
    let presets = d.path().join("appdata/sdc/presets");
    std::fs::create_dir_all(&presets).unwrap();
    std::fs::write(
        presets.join("typo.toml"),
        "schema_version = 1\nid = \"typo\"\nversion = \"1\"\nbase = \"cs-quality\"\n\
         [[rules]]\nmatch = { glob = \"**/x.png\" }\noverrides = { mips = { bake_clmp = 0.3 } }\n",
    )
    .unwrap();
    let o = sdc()
        .current_dir(d.path())
        .env("APPDATA", d.path().join("appdata"))
        .args(["convert", "in", "--json", "--dry-run"])
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let skipped: Vec<Value> = text(&o.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .filter(|v: &Value| v["code"] == "CFG-PRESET-SKIPPED")
        .collect();
    assert_eq!(skipped.len(), 1, "{}", text(&o.stdout));
    let message = skipped[0]["message"].as_str().unwrap();
    assert!(
        message.ends_with("unknown field 'mips.bake_clmp'"),
        "{message}"
    );
}
