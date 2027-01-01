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

fn run_in(dir: &Path, args: &[&str]) -> Output {
    sdc().current_dir(dir).args(args).output().unwrap()
}

/// Spec 2: every bad `--set` and `--allow` in one error, each with the nearest valid name.
#[test]
fn every_bad_set_is_listed_with_the_nearest_name() {
    let sets = [
        (
            "mips.bake_clmp=0.3",
            "unknown field 'mips.bake_clmp'; did you mean 'mips.bake_clamp'?",
        ),
        (
            "encoder.chanel_guard.a=true",
            "unknown field 'encoder.chanel_guard.a'; did you mean 'encoder.channel_guard.a'?",
        ),
        (
            "file:**/x.png.encoder.chanel_guard.a=true",
            "expected file:<glob>.<field>; did you mean 'encoder.channel_guard.a'?",
        ),
        ("format=bc9", "unknown variant `bc9`, expected one of `bc1`"),
        ("mips.bake_clamp=abc", "invalid type: string \"abc\""),
        (
            "subtype=Normal",
            "unknown type 'Normal'; did you mean 'normal'?",
        ),
        (
            "subtype=\"Normal\"",
            "unknown type '\"Normal\"'; did you mean 'normal'?",
        ),
        (
            "file:**/x.png.mips.bake_clmp=0.2",
            "expected file:<glob>.<field>; did you mean 'mips.bake_clamp'?",
        ),
        (
            "file:**/x.png.format=bc9",
            "unknown variant `bc9`, expected one of `bc1`",
        ),
        (
            "subtype:normal.mips.bake_clamp=abc",
            "invalid type: string \"abc\"",
        ),
    ];
    let allows = [
        ("DIM-SMAL", "unknown code; did you mean 'DIM-SMALL'?"),
        ("NOPE", "unknown code"),
    ];
    let o = sdc()
        .args(["convert", "in"])
        .args(sets.iter().flat_map(|(s, _)| ["--set", s]))
        .args(allows.iter().flat_map(|(a, _)| ["--allow", a]))
        .output()
        .unwrap();
    assert_eq!(code(&o), 2);
    let want: Vec<String> = sets
        .iter()
        .map(|(s, m)| format!("--set '{s}': {m}"))
        .chain(allows.iter().map(|(a, m)| format!("--allow {a}: {m}")))
        .collect();
    let e = text(&o.stderr);
    let lines: Vec<&str> = e.strip_prefix("sdc: ").unwrap().lines().collect();
    assert_eq!(lines.len(), want.len(), "{e}");
    for (line, want) in lines.iter().zip(&want) {
        assert!(line.starts_with(want.as_str()), "{want}\n{e}");
    }
}

/// Only `convert` and `inspect` get every hint. The other commands print what they printed before, but for the hint
/// after an unknown `--subtype`.
#[test]
fn other_commands_hint_only_an_unknown_subtype() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(
        d.path().join("bad.toml"),
        // Without its version no reading can use it, so the first fault is an error.
        "schema_version = 1\nid = \"mine\"\ntarget = \"vanila\"\n",
    )
    .unwrap();
    let said =
        "preset parse error: bad.toml: unknown variant `vanila`, expected `cs` or `vanilla`\nin `target`\n";
    let list = ["presets", "list", "--preset-file", "bad.toml"];
    let o = run_in(d.path(), &list);
    assert_eq!(code(&o), 2);
    assert_eq!(text(&o.stderr), format!("sdc: {said}\n"));
    let o = run_in(d.path(), &[&list[..], &["--json"]].concat());
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["kind"], "error", "{v}");
    assert_eq!(v["message"], said, "{v}");
    for args in [
        &["validate", "x.dds", "--subtype", "nrmal"][..],
        &["presets", "show", "cs-quality", "--subtype", "nrmal"],
    ] {
        let o = run_in(d.path(), args);
        assert_eq!(code(&o), 2, "{args:?}");
        let err = text(&o.stderr);
        assert!(
            err.starts_with("sdc: --subtype nrmal: unknown type; did you mean 'normal'?"),
            "{args:?}: {err}"
        );
        assert!(
            err.contains("nrmal.toml") && err.contains("Installed types:"),
            "{err}"
        );
    }
}

#[test]
fn an_error_with_json_is_one_object_on_stdout() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("in")).unwrap();
    std::fs::write(d.path().join("bad.toml"), "targt = \"cs\"\n").unwrap();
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
            "did you mean \"target\"?",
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
    let lines: Vec<Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines[0]["kind"], "batch_started", "{out}");
    let errors = lines.iter().filter(|v| v["kind"] == "error").count();
    assert_eq!(errors, 1, "{out}");
    let v = lines.last().unwrap();
    assert_eq!(v["kind"], "error", "{out}");
    assert_eq!(v["exit_code"], 3, "{out}");
    assert!(
        v["message"].as_str().unwrap().starts_with("output root"),
        "{out}"
    );
}

/// The names come from the engine's field, type and code lists. `validation.mips` decides how much is checked, so that one
/// stops the run.
#[test]
fn a_misspelled_config_key_gets_the_nearest_name() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("in")).unwrap();
    for (toml, want, exit) in [
        (
            "[defaults.color]\ncontnt = \"srgb\"\n",
            "color.content",
            0,
        ),
        (
            "[defaults.validation]\nmpis = \"all\"\n",
            "validation.mips",
            2,
        ),
        (
            "[[rules]]\nmatch = { glob = \"**/x.png\" }\noverrides = { color = { contnt = \"srgb\" } }\n",
            "color.content",
            0,
        ),
        (
            "[files.\"a.png\"]\nallow = [\"DIM-SMAL\"]\n",
            "DIM-SMALL",
            0,
        ),
        (
            "[files.\"b.png\"]\nsubtype = \"Normal\"\n",
            "normal",
            0,
        ),
    ] {
        std::fs::write(d.path().join("c.toml"), toml).unwrap();
        let o = run_in(d.path(), &["convert", "in", "--config", "c.toml"]);
        assert_eq!(code(&o), exit, "{toml}: {}", text(&o.stderr));
        let e = text(&o.stderr);
        assert_eq!(e.matches("did you mean").count(), 1, "{e}");
        assert!(e.contains(&format!("; did you mean \"{want}\"?")), "{e}");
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
        // Without its version no reading can use it, so the first fault is the reason.
        "schema_version = 1\nid = \"typo\"\nbase = \"cs-quality\"\ntarget = \"vanila\"\n",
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
        message.contains("unknown variant `vanila`, expected `cs` or `vanilla`"),
        "{message}"
    );
    assert!(!message.contains("did you mean"), "{message}");
}

/// An 8 px image at `dir/rel`.
fn png(dir: &Path, rel: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    image::RgbImage::from_fn(8, 8, |x, y| image::Rgb([x as u8 * 30, y as u8 * 30, 90]))
        .save(p)
        .unwrap();
}

/// The stderr lines about entries that match nothing. The engine's own lines have no colon after `warning`.
fn notices(o: &Output) -> Vec<String> {
    text(&o.stderr)
        .lines()
        .filter(|l| l.starts_with("warning: "))
        .map(str::to_string)
        .collect()
}

fn glob_line(glob: &str) -> String {
    format!(
        "warning: --set \"file:{glob}\" matches no input file. A glob is compared with the path below the input folder and the path from textures/; without a / it is compared with the file name."
    )
}

/// Neither notice is on stdout; the `CFG-FILE-UNMATCHED` event may be.
fn assert_no_notice_on_stdout(o: &Output) {
    let out = text(&o.stdout);
    for said in ["matches no input", "keys are exact paths"] {
        assert!(!out.contains(said), "{said}\n{out}");
    }
}

fn key_line(key: &str) -> String {
    format!(
        "warning: [files] \"{key}\" matches no file: keys are exact paths. Put a pattern in [[rules]] (match.glob)."
    )
}

#[test]
fn entries_that_match_nothing_are_on_stderr() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "plain/textures/a/wall.png");
    let entry = |k: &str| format!("[files.\"{k}\"]\nformat = \"bc7\"\n");
    for (dir, keys, pattern) in [
        ("first", &["*_n.png", "gone.png"][..], "*_n.png"),
        (
            "last",
            &["a.png", "b.png", "gone.png", "wall_?.png"],
            "wall_?.png",
        ),
    ] {
        png(d.path(), &format!("{dir}/textures/a/wall.png"));
        let toml: String = keys.iter().map(|k| entry(k)).collect();
        std::fs::write(d.path().join(dir).join("sdc.toml"), toml).unwrap();
        for cmd in [&["convert", "--dry-run", "-o", "out"][..], &["inspect"]] {
            for json in [&[][..], &["--json"]] {
                let args = [cmd, json, &["--recursive"]].concat();
                let bare = run_in(d.path(), &[&args[..], &["plain"]].concat());
                assert_eq!(notices(&bare), [""; 0], "{args:?}");
                let set = ["--set", "file:**/nope*.png.format=bc7", dir];
                let o = run_in(d.path(), &[&args[..], &set].concat());
                assert_eq!(
                    notices(&o),
                    [glob_line("**/nope*.png"), key_line(pattern)],
                    "{args:?}: {}",
                    text(&o.stderr)
                );
                assert_no_notice_on_stdout(&o);
                assert_eq!(code(&o), code(&bare), "{args:?}");
            }
        }
    }
}

/// `convert`'s text names the entries that reach nothing, as `inspect`'s does.
#[test]
fn convert_prints_the_info_lines_of_unused_entries() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "in/textures/a/wall.png");
    std::fs::write(
        d.path().join("in/sdc.toml"),
        "[files.\"gone.png\"]\nformat = \"bc7\"\n[inputs.\"lost.png\"]\nas = \"found.png\"\n",
    )
    .unwrap();
    let args = ["convert", "in", "--recursive", "--dry-run", "-o", "out"];
    let o = run_in(
        d.path(),
        &[&args[..], &["--verbose", "--set", "set:nope.shader=pbr"]].concat(),
    );
    let e = text(&o.stderr);
    for want in [
        "info CFG-FILE-UNMATCHED [files] entry 'gone.png' matches no file",
        "info IN-ALIAS-STALE [inputs.\"lost.png\"] matches no file",
        "info SET-EDIT-STALE ",
    ] {
        let n = e.lines().filter(|l| l.starts_with(want)).count();
        assert_eq!(n, 1, "{want}\n{e}");
    }
}

#[test]
fn an_inputs_alias_matches_under_its_new_name() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "in/textures/a/x.png");
    std::fs::write(
        d.path().join("in/sdc.toml"),
        "[inputs.\"textures/a/x.png\"]\nas = \"textures/a/y.png\"\n",
    )
    .unwrap();
    let sets = [
        "--set",
        "file:**/y.png.format=bc7",
        "--set",
        "file:**/x.png.format=bc7",
    ];
    let o = run_in(
        d.path(),
        &[&["inspect", "in", "--recursive"][..], &sets].concat(),
    );
    assert_eq!(notices(&o), [glob_line("**/x.png")], "{}", text(&o.stderr));
}

/// Two packed files with one `[files]` key and an entry under it: one fails like any recipe, and the text says how to go on
/// (Note PY7).
#[test]
fn a_shared_files_key_fails_one_packed_file() {
    let d = tempfile::tempdir().unwrap();
    for f in ["rock", "rock_roughness", "other", "stone_roughness"] {
        png(d.path(), &format!("in/src/{f}.png"));
    }
    let toml = "[inputs.\"src/other.png\"]\nas = \"b/rock.png\"\n[inputs.\"src/stone_roughness.png\"]\nas = \"b/rock_roughness.png\"\n";
    let args = [
        "convert",
        "in",
        "--recursive",
        "-o",
        "out",
        "--target",
        "cs",
        "--accept-suggestions",
        "high",
    ];
    for (entry, exit) in [
        ("", 0),
        ("[files.\"src/rock_rmaos\"]\npacking.fill.ao = 11\n", 1),
    ] {
        std::fs::write(d.path().join("in/sdc.toml"), format!("{toml}{entry}")).unwrap();
        let o = run_in(d.path(), &args);
        let e = text(&o.stderr);
        assert_eq!(code(&o), exit, "{e}\n{}", text(&o.stdout));
        let said = ["src/rock_rmaos.dds", "b/rock_rmaos.dds", "Rename inputs"];
        let all = format!("{e}{}", text(&o.stdout));
        let line = all.lines().find(|l| said.iter().all(|s| l.contains(s)));
        assert_eq!(line.is_some(), exit == 1, "{all}");
        assert_eq!(all.contains("1 failed"), exit == 1, "{all}");
    }
}

/// A DDS gets its header report only, whatever `reencode` says; the entries that match nothing are still reported, with
/// or without an image beside it.
#[test]
fn inspect_reports_unmatched_entries_beside_the_dds_report() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("empty")).unwrap();
    std::fs::create_dir_all(d.path().join("one/textures")).unwrap();
    std::fs::write(d.path().join("one/textures/x.dds"), b"no dds").unwrap();
    png(d.path(), "both/textures/wall.png");
    std::fs::write(d.path().join("both/textures/x.dds"), b"no dds").unwrap();
    for dir in ["one", "empty", "both"] {
        std::fs::write(
            d.path().join(dir).join("sdc.toml"),
            "[files.\"*_n.dds\"]\nformat = \"bc7\"\n",
        )
        .unwrap();
    }
    for (dir, glob, reported) in [
        ("one", "**/nope.dds", true),
        ("one", "**/x.dds", false),
        ("empty", "**/nope.dds", true),
        ("both", "**/nope.dds", true),
        ("both", "**/x.dds", false),
    ] {
        for json in [&[][..], &["--json"]] {
            let set = format!("file:{glob}.reencode=true");
            let args = [&["inspect", dir, "--recursive"][..], json].concat();
            let bare = run_in(d.path(), &args);
            let o = run_in(d.path(), &[&args[..], &["--set", &set]].concat());
            let key = key_line("*_n.dds");
            assert_eq!(notices(&bare), std::slice::from_ref(&key), "{dir} {json:?}");
            let want: Vec<String> = reported
                .then(|| glob_line(glob))
                .into_iter()
                .chain([key])
                .collect();
            assert_eq!(notices(&o), want, "{dir} {glob} {json:?}");
            assert_no_notice_on_stdout(&o);
            assert_eq!(code(&o), code(&bare), "{dir} {glob} {json:?}");
            // The DDS is reported by its header alone, never as a job.
            assert_eq!(
                text(&o.stdout).lines().count(),
                text(&bare.stdout).lines().count(),
                "{dir} {glob} {json:?}"
            );
        }
    }
}

/// A glob may name a file of one folder only (here CM's `_m`), so only what no folder has is reported.
#[test]
fn also_export_reports_what_no_folder_has() {
    let d = tempfile::tempdir().unwrap();
    let also = "[export]\nalso = [\"cm\"]\n";
    let raw = &["", "_n", "_roughness", "_metallic", "_ao"][..];
    let pbr = |dir: &str, maps: &[&str]| {
        for f in maps {
            png(d.path(), &format!("{dir}/textures/pbr/a/iron{f}.png"));
        }
    };
    let fills = |dir: &str| -> String {
        (0..21)
            .map(|i| {
                png(d.path(), &format!("{dir}/textures/b/p{i:02}.png"));
                png(d.path(), &format!("{dir}/textures/b/p{i:02}_mask.png"));
                format!(
                    "[files.\"textures/b/p{i:02}_mask\"]\nhelper.role = \"opacity\"\nhelper.fills = [\"diffuse.a\", \"n.a\"]\n"
                )
            })
            .collect()
    };
    let run = |dir: &str, toml: &str, sets: &[&str]| {
        std::fs::write(d.path().join(dir).join("sdc.toml"), toml).unwrap();
        let out = format!("{dir}-out");
        let mut args = vec!["convert", dir, "--recursive", "-o", &out];
        args.extend(["--accept-suggestions", "high"]);
        args.extend(sets.iter().flat_map(|s| ["--set", s]));
        run_in(d.path(), &args)
    };
    let m = "file:textures/pbr/a/iron_m.png.format=bc3";
    let nope = "file:**/nope.png.format=bc7";
    let fill_sets = [
        "file:**/p??.png.subtype=diffuse",
        "file:**/p??.png.alpha.policy=blend",
    ];

    // Without the CM folder nothing has that name.
    pbr("plain", raw);
    let o = run("plain", "", &[m, nope]);
    assert_eq!(
        notices(&o),
        [
            glob_line("textures/pbr/a/iron_m.png"),
            glob_line("**/nope.png")
        ]
    );

    // The vanilla plan of the raw maps names an `_m`, and is the last plan here.
    pbr("vanilla", raw);
    let o = run("vanilla", "[export]\nalso = [\"vanilla\"]\n", &[m, nope]);
    assert_eq!(notices(&o), [glob_line("**/nope.png")]);

    // Of a packed `_rmaos` only the CM plan makes one.
    pbr("sets", &["", "_n", "_rmaos"]);
    let toml = format!("{also}{}", fills("sets"));
    let o = run("sets", &toml, &[m, nope, fill_sets[0], fill_sets[1]]);
    let e = text(&o.stderr);
    assert!(
        d.path()
            .join("sets-out/sets CM/textures/a/iron_m.dds")
            .exists(),
        "{e}"
    );
    assert_eq!(notices(&o), [glob_line("**/nope.png")], "{e}");
    assert_eq!(
        e.lines().filter(|l| l.contains(" not filled: ")).count(),
        21,
        "{e}"
    );

    // No PBR set: the Vanilla plan is the last one.
    let toml = format!("{also}{}", fills("none"));
    let o = run("none", &toml, &[nope, fill_sets[0], fill_sets[1]]);
    assert_eq!(
        notices(&o),
        [glob_line("**/nope.png")],
        "{}",
        text(&o.stderr)
    );
}

/// The keys `convert`'s text says match no file. They are on stderr alone.
fn unmatched_keys(o: &Output) -> Vec<String> {
    assert_eq!(keys_in(&o.stdout), [""; 0], "on stdout");
    keys_in(&o.stderr)
}

fn keys_in(stream: &[u8]) -> Vec<String> {
    text(stream)
        .lines()
        .filter_map(|l| l.strip_prefix("info CFG-FILE-UNMATCHED [files] entry '"))
        .map(|l| l.strip_suffix("' matches no file").unwrap().to_string())
        .collect()
}

/// An Also export of the set `iron` (a packed `_rmaos`, so only the CM plan makes an `_m`), with a key and a glob for the
/// `_m` and a misspelled one of each. The albedo is `width` x 8.
fn also_cm(dir: &Path, width: u32) -> std::process::Command {
    for f in ["_n", "_rmaos"] {
        png(dir, &format!("in/textures/pbr/a/iron{f}.png"));
    }
    image::RgbImage::from_pixel(width, 8, image::Rgb([120, 90, 60]))
        .save(dir.join("in/textures/pbr/a/iron.png"))
        .unwrap();
    std::fs::write(
        dir.join("in/sdc.toml"),
        "[export]\nalso = [\"cm\"]\n[files.\"textures/pbr/a/iron_m\"]\nalpha.threshold = 150\n[files.\"gone.png\"]\nformat = \"bc7\"\n",
    )
    .unwrap();
    let mut c = sdc();
    c.current_dir(dir)
        .args(["convert", "in", "--recursive", "-o", "out"])
        .args(["--accept-suggestions", "high"])
        .args(["--set", "file:textures/pbr/a/iron_m.png.format=bc3"])
        .args(["--set", "file:**/nope.png.format=bc7"]);
    c
}

/// A `[files]` key may name a file of one folder only, so the text waits for every plan. The events are the PBR plan's.
#[test]
fn also_export_names_a_key_only_when_no_folder_has_it() {
    let d = tempfile::tempdir().unwrap();
    let o = also_cm(d.path(), 8).arg("--json").output().unwrap();
    let e = text(&o.stderr);
    assert_eq!(code(&o), 0, "{e}");
    assert!(d.path().join("out/in CM/textures/a/iron_m.dds").exists());
    assert_eq!(unmatched_keys(&o), ["gone.png"], "{e}");
    assert_eq!(notices(&o), [glob_line("**/nope.png")], "{e}");
    let keys: Vec<Value> = text(&o.stdout)
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|v| v["code"] == "CFG-FILE-UNMATCHED")
        .map(|v| v["data"]["key"].clone())
        .collect();
    assert_eq!(keys, ["gone.png", "textures/pbr/a/iron_m"]);
}

/// Note PT: "matches nothing" is never said when the run can't know, because a name it would have made was not planned.
#[test]
fn also_export_is_silent_about_what_it_cannot_know() {
    // The `_m` is refused, but its name is known: the misspelled entries are still reported.
    let d = tempfile::tempdir().unwrap();
    let o = also_cm(d.path(), 16).arg("--verbose").output().unwrap();
    let e = text(&o.stderr);
    assert!(
        e.contains("PACK-SIZE-MISMATCH sources of iron_m.dds"),
        "{e}"
    );
    assert_eq!(notices(&o), [glob_line("**/nope.png")], "{e}");
    assert_eq!(unmatched_keys(&o), ["gone.png"], "{e}");

    // A map cannot be read.
    let d = tempfile::tempdir().unwrap();
    let mut c = also_cm(d.path(), 8);
    std::fs::write(d.path().join("in/textures/pbr/a/iron_rmaos.png"), b"x").unwrap();
    let o = c.output().unwrap();
    let e = text(&o.stderr);
    assert!(e.contains("not derived: 1 map failed"), "{e}");
    assert_eq!(notices(&o), [""; 0], "{e}");
    assert_eq!(unmatched_keys(&o), [""; 0], "{e}");

    // The CM plan fails on the set.
    let d = tempfile::tempdir().unwrap();
    let o = also_cm(d.path(), 8)
        .env("SDC_TEST_PANIC_ON_PLAN", "iron_m.dds@resolve")
        .output()
        .unwrap();
    let e = text(&o.stderr);
    assert_eq!(code(&o), 1, "{e}");
    assert_eq!(notices(&o), [""; 0], "{e}");
    assert_eq!(unmatched_keys(&o), [""; 0], "{e}");

    // Ctrl-C while the CM folder is planned.
    let d = tempfile::tempdir().unwrap();
    let o = also_cm(d.path(), 8)
        .env("SDC_TEST_CANCEL_ON", "iron_m.dds")
        .output()
        .unwrap();
    let e = text(&o.stderr);
    assert!(
        d.path().join("out/in Vanilla/textures/a/iron.dds").exists(),
        "{e}"
    );
    assert!(
        !d.path().join("out/in CM/textures/a/iron_m.dds").exists(),
        "{e}"
    );
    assert_eq!(code(&o), 1, "{e}");
    assert_eq!(notices(&o), [""; 0], "{e}");
    assert_eq!(unmatched_keys(&o), [""; 0], "{e}");
}

/// A set left out on purpose, or because it has a DDS source, makes no `_m`; the entries for that `_m` are still right.
#[test]
fn also_export_knows_the_names_of_the_sets_it_leaves_out() {
    let d = tempfile::tempdir().unwrap();
    let mut c = also_cm(d.path(), 8);
    for f in [
        "brass.png",
        "brass_n.png",
        "brass_rmaos.png",
        "zinc.png",
        "zinc_n.png",
    ] {
        png(d.path(), &format!("in/textures/pbr/a/{f}"));
    }
    std::fs::write(d.path().join("in/textures/pbr/a/zinc_rmaos.dds"), b"no dds").unwrap();
    let keys: String = ["iron_m", "brass_m", "zinc_m.png", "zink_m"]
        .iter()
        .map(|k| format!("[files.\"textures/pbr/a/{k}\"]\nalpha.threshold = 150\n"))
        .collect();
    std::fs::write(
        d.path().join("in/sdc.toml"),
        format!("[export]\nalso = [\"cm\"]\nskip = [\"textures/pbr/a/brass\"]\n{keys}"),
    )
    .unwrap();
    // The path from textures/ is the one below the output folder, without `pbr`.
    for g in ["**/brass_m.png", "textures/a/zinc_m.png", "**/bras_m.png"] {
        c.args(["--set", &format!("file:{g}.format=bc3")]);
    }
    let o = c.output().unwrap();
    let e = text(&o.stderr);
    assert!(e.contains("textures/pbr/a/brass: skipped"), "{e}");
    assert!(e.contains("zinc_rmaos.dds is DDS"), "{e}");
    assert!(
        d.path().join("out/in CM/textures/a/iron_m.dds").exists(),
        "{e}"
    );
    assert_eq!(
        notices(&o),
        [glob_line("**/nope.png"), glob_line("**/bras_m.png")],
        "{e}"
    );
    assert_eq!(unmatched_keys(&o), ["textures/pbr/a/zink_m"], "{e}");
}

/// The key of a packed output that could not be planned is right, and neither the text nor the event calls it unmatched.
#[test]
fn the_text_does_not_call_the_key_of_a_failed_packed_output_unmatched() {
    let d = tempfile::tempdir().unwrap();
    for f in ["", "_n", "_roughness", "_metallic", "_ao"] {
        png(d.path(), &format!("in/textures/pbr/a/iron{f}.png"));
    }
    std::fs::write(
        d.path().join("in/sdc.toml"),
        "[files.\"textures/pbr/a/iron_rmaos\"]\nformat = \"bc7\"\n[files.\"gone.png\"]\nformat = \"bc7\"\n",
    )
    .unwrap();
    let rough = d.path().join("in/textures/pbr/a/iron_roughness.png");
    let check = |want: &[&str], events: usize| {
        for cmd in [&["convert", "--dry-run", "-o", "out"][..], &["inspect"]] {
            let args = [cmd, &["in", "--recursive"]].concat();
            let o = run_in(d.path(), &args);
            // `inspect`'s report is on stdout.
            let (said, other) = match cmd[0] {
                "inspect" => (&o.stdout, &o.stderr),
                _ => (&o.stderr, &o.stdout),
            };
            assert_eq!(keys_in(said), want, "{args:?}: {}", text(&o.stderr));
            assert_eq!(keys_in(other), [""; 0], "{args:?}: the other stream");
            let json = run_in(d.path(), &[&args[..], &["--json"]].concat());
            let n = text(&json.stdout).matches("CFG-FILE-UNMATCHED").count();
            assert_eq!(n, events, "{args:?}");
        }
    };
    check(&["gone.png"], 1);
    // Refused for its sources' sizes: the name is known, so the other key is still reported.
    image::RgbImage::from_pixel(16, 8, image::Rgb([90, 90, 90]))
        .save(&rough)
        .unwrap();
    check(&["gone.png"], 1);
    std::fs::write(&rough, b"x").unwrap();
    // The unread source silences the text; the event still names the key that fits nothing.
    check(&[], 1);
}

/// Only the names the outputs of a left-out set would have had count: its diffuse and `_n` without `pbr`, and one `_m`
/// beside its albedo.
#[test]
fn a_left_out_set_does_not_hide_an_entry_no_output_would_have() {
    let write = |dir: &Path, also: &str, keys: &[&str]| {
        let mut c = also_cm(dir, 8);
        let a = dir.join("in/textures/pbr/a");
        // A TGA normal, so an `_m` named after it would be `iron_m.tga`: 8 x 8, 24 bits a pixel.
        std::fs::remove_file(a.join("iron_n.png")).unwrap();
        let mut tga = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8, 0, 8, 0, 24, 0];
        tga.extend([255, 128, 128].repeat(64));
        std::fs::write(a.join("iron_n.tga"), tga).unwrap();
        // Every map is a DDS: the set still has a name for its `_m`.
        for f in ["lead", "lead_n", "lead_rmaos"] {
            std::fs::write(a.join(f).with_extension("dds"), b"no dds").unwrap();
        }
        let entries: String = keys
            .iter()
            .map(|k| format!("[files.\"textures/pbr/a/{k}\"]\nalpha.threshold = 150\n"))
            .collect();
        std::fs::write(
            dir.join("in/sdc.toml"),
            format!("[export]\nalso = [\"{also}\"]\nskip = [\"textures/pbr/a/iron\"]\n{entries}"),
        )
        .unwrap();
        for g in ["textures/a/iron_n.tga", "textures/a/iron_rmaos.png"] {
            c.args(["--set", &format!("file:{g}.format=bc7")]);
        }
        c
    };
    let keys = ["iron_m", "iron_m.png", "iron_m.tga", "lead_m"];
    let wrong = [
        glob_line("**/nope.png"),
        glob_line("textures/a/iron_rmaos.png"),
    ];
    let d = tempfile::tempdir().unwrap();
    let o = write(d.path(), "cm", &keys).output().unwrap();
    let e = text(&o.stderr);
    assert!(e.contains("textures/pbr/a/iron: skipped"), "{e}");
    assert!(e.contains("lead.dds, lead_n.dds"), "{e}");
    assert_eq!(notices(&o), wrong, "{e}");
    assert_eq!(unmatched_keys(&o), ["textures/pbr/a/iron_m.tga"], "{e}");

    // The skipped set is the only one, so the export ends with the Vanilla folder.
    let d = tempfile::tempdir().unwrap();
    let mut c = write(d.path(), "cm", &keys[..3]);
    for f in ["lead", "lead_n", "lead_rmaos"] {
        std::fs::remove_file(d.path().join(format!("in/textures/pbr/a/{f}.dds"))).unwrap();
    }
    let o = c.output().unwrap();
    let e = text(&o.stderr);
    assert!(e.contains("no PBR sets"), "{e}");
    assert_eq!(notices(&o), wrong, "{e}");
    assert_eq!(unmatched_keys(&o), ["textures/pbr/a/iron_m.tga"], "{e}");

    // Without a CM folder nothing makes an `_m`.
    let d = tempfile::tempdir().unwrap();
    let o = write(d.path(), "vanilla", &["iron_m"]).output().unwrap();
    let e = text(&o.stderr);
    assert_eq!(unmatched_keys(&o), ["textures/pbr/a/iron_m"], "{e}");
}

/// A set left out because its maps are undecided is named too.
#[test]
fn an_undecided_set_does_not_make_its_entries_wrong() {
    let d = tempfile::tempdir().unwrap();
    drop(also_cm(d.path(), 8));
    let args = ["convert", "in", "--recursive", "-o", "out"];
    let sets = [
        "--set",
        "file:textures/a/iron_m.png.format=bc3",
        "--set",
        "file:**/nope.png.format=bc7",
    ];
    let o = run_in(d.path(), &[&args[..], &sets].concat());
    let e = text(&o.stderr);
    assert!(e.contains("undecided in the PBR export"), "{e}");
    assert_eq!(notices(&o), [glob_line("**/nope.png")], "{e}");
    assert_eq!(unmatched_keys(&o), ["gone.png"], "{e}");
}

#[test]
fn set_hints_stay_in_the_named_group_and_scope() {
    let o = sdc()
        .args([
            "convert",
            "in",
            "--set",
            "file:a.png.mips.r=1",
            "--set",
            "subtype:diffuse.s=1",
            "--set",
            "subtype:diffuse.r=1",
            "--set",
            "file:a.png.packing.fill.r=1",
        ])
        .output()
        .unwrap();
    assert_eq!(code(&o), 2);
    let error = text(&o.stderr);
    assert!(error.contains("packing.fill.roughness"), "{error}");
    assert!(error.contains("'resize'"), "{error}");
    assert!(
        !error.contains("'subtype'") && !error.contains("'reencode'"),
        "{error}"
    );
    assert_eq!(error.matches("did you mean").count(), 2, "{error}");
}

#[test]
fn set_hints_skip_group_names_in_dotted_globs() {
    let o = sdc()
        .args([
            "convert",
            "in",
            "--set",
            "file:rock.color.png.formt=bc7",
            "--set",
            "file:leaf.alpha.png.resiz=half",
        ])
        .output()
        .unwrap();
    assert_eq!(code(&o), 2);
    let error = text(&o.stderr);
    assert!(
        error.contains("'format'") && error.contains("'resize'"),
        "{error}"
    );
}

#[test]
fn set_hints_offer_helpers_only_for_files() {
    let o = sdc()
        .args([
            "convert",
            "in",
            "--set",
            "helper.rol=ao",
            "--set",
            "h=1",
            "--set",
            "file:a.png.helper.rol=ao",
        ])
        .output()
        .unwrap();
    assert_eq!(code(&o), 2);
    let error = text(&o.stderr);
    assert!(error.contains("'header'"), "{error}");
    assert_eq!(error.matches("'helper.role'").count(), 1, "{error}");
    assert!(
        error
            .lines()
            .any(|s| s.contains("file:a.png") && s.contains("'helper.role'")),
        "{error}"
    );
}
