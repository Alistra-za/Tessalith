//! What `sdc` says about settings it can't use (Note PV): the ones it skips, and the ones it asks about.
use serde_json::Value;
use std::path::Path;
use std::process::Output;

mod common;

fn text(b: &[u8]) -> String {
    String::from_utf8(b.to_vec()).unwrap()
}

/// `sdc <args>` in `dir`, whose `appdata` holds the user config, ends with `exit`.
fn run(dir: &Path, args: &[&str], exit: i32) -> Output {
    let o = common::sdc()
        .current_dir(dir)
        .env("APPDATA", dir.join("appdata"))
        .args(args)
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(exit), "{args:?}\n{}", text(&o.stderr));
    o
}

fn png(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    image::RgbImage::from_fn(16, 16, |x, y| image::Rgb([x as u8 * 15, y as u8 * 15, 90]))
        .save(path)
        .unwrap();
}

/// Four in the project, two of them with one text, and one in the user config.
const PROJECT: &str = "bogus = 1\n[defaults]\nmips.bake_clmp = 0.3\n[files.\"wall.png\"]\nsubtype = \"diffuse\"\nallow = [\"NOPE\", \"NOPE\"]\n";
const USER: &str = "[defaults]\nformat = \"bc9\"\n";

fn write(dir: &Path, project: &str, user: &str) {
    std::fs::create_dir_all(dir.join("appdata/sdc")).unwrap();
    std::fs::write(dir.join("in/sdc.toml"), project).unwrap();
    std::fs::write(dir.join("appdata/sdc/config.toml"), user).unwrap();
}

fn texts(dir: &Path) -> Vec<String> {
    let user = dir.join("appdata").join("sdc").join("config.toml");
    vec![
        format!(
            "{}: skipped \"format = bc9\": not a value for this setting; using the default",
            user.display()
        ),
        "sdc.toml: skipped \"bogus\": unknown setting".into(),
        "sdc.toml: skipped \"mips.bake_clmp\": unknown setting; did you mean \"mips.bake_clamp\"?"
            .into(),
        "sdc.toml [files.\"wall.png\"]: skipped \"allow = NOPE\": unknown code".into(),
        "sdc.toml [files.\"wall.png\"]: skipped \"allow = NOPE\": unknown code".into(),
    ]
}

/// The lines of `out` that are, after what `lead` leaves out, the text of a skipped setting.
fn listed(out: &[u8], lead: &str) -> Vec<String> {
    let mut lines: Vec<String> = text(out)
        .lines()
        .filter(|l| l.contains(": skipped \""))
        .map(|l| {
            l.strip_prefix(lead)
                .unwrap_or_else(|| panic!("{l}"))
                .to_string()
        })
        .collect();
    lines.sort();
    lines
}

/// The skipped settings among the events, with their data.
fn events(out: &[u8]) -> Vec<Value> {
    text(out)
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|v| v["code"] == "CFG-SKIPPED")
        .collect()
}

#[test]
fn the_cli_lists_every_skipped_setting() {
    let d = tempfile::tempdir().unwrap();
    let dir = &d.path().canonicalize().unwrap();
    let dir = Path::new(dir.to_str().unwrap().trim_start_matches(r"\\?\"));
    png(&dir.join("in/wall.png"));
    write(dir, PROJECT, USER);
    let mut want = texts(dir);
    want.sort();
    let title = "warning CFG-SKIPPED (5): Tessalith skipped a setting it can't use.\n";
    let verbose = "warning CFG-SKIPPED ";

    let o = run(dir, &["convert", "in", "-o", "out"], 0);
    assert_eq!(listed(&o.stderr, "  "), want, "{}", text(&o.stderr));
    assert!(text(&o.stderr).contains(title), "{}", text(&o.stderr));
    assert!(dir.join("out/wall.dds").exists());
    let o = run(dir, &["convert", "in", "-o", "out", "--dry-run"], 0);
    assert_eq!(listed(&o.stderr, "  "), want);
    let o = run(dir, &["convert", "in", "-o", "out", "--verbose"], 0);
    assert_eq!(listed(&o.stderr, verbose), want, "{}", text(&o.stderr));
    let o = run(dir, &["inspect", "in"], 0);
    assert_eq!(listed(&o.stdout, "  "), want, "{}", text(&o.stdout));
    let o = run(dir, &["inspect", "in", "--verbose"], 0);
    assert_eq!(listed(&o.stdout, verbose), want, "{}", text(&o.stdout));

    for args in [&["convert", "in", "-o", "out"][..], &["inspect", "in"]] {
        let o = run(dir, &[args, &["--json"]].concat(), 0);
        let found = events(&o.stdout);
        let mut said: Vec<&str> = found
            .iter()
            .map(|v| v["message"].as_str().unwrap())
            .collect();
        said.sort();
        assert_eq!(said, want, "{args:?}");
        assert!(found.iter().all(|v| v["severity"] == "warning"));
        let code = found
            .iter()
            .find(|v| v["data"]["path"][3] == "1")
            .unwrap_or_else(|| panic!("{found:#?}"));
        assert_eq!(code["data"]["origin"], "project", "{code}");
        assert_eq!(code["data"]["reason"], "unknown code", "{code}");
        assert_eq!(code["data"]["path"][1], "wall.png", "{code}");
    }

    // Three folders are planned, and the list comes once.
    let also = format!("{PROJECT}[export]\nalso = [\"vanilla\", \"cm\"]\n");
    for map in ["iron", "iron_n", "iron_rmaos"] {
        png(&dir.join(format!("in/textures/pbr/a/{map}.png")));
    }
    write(dir, &also, USER);
    let args = [
        "convert",
        "in",
        "-o",
        "all",
        "--recursive",
        "--accept-suggestions",
        "high",
    ];
    let o = run(dir, &args, 0);
    assert_eq!(listed(&o.stderr, "  "), want, "{}", text(&o.stderr));
    assert!(dir.join("all/in CM").exists(), "{}", text(&o.stderr));
    let o = run(dir, &[&args[..], &["--json"]].concat(), 0);
    assert_eq!(events(&o.stdout).len(), 5);
}

/// `inspect` plans nothing then, so it reports the list itself.
#[test]
fn inspect_without_an_image_lists_them_too() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("in")).unwrap();
    write(d.path(), PROJECT, "");
    for dds in [false, true] {
        if dds {
            std::fs::write(d.path().join("in/junk.dds"), b"no dds").unwrap();
        }
        let exit = i32::from(dds);
        let o = run(d.path(), &["inspect", "in"], exit);
        let said = listed(&o.stdout, "warning CFG-SKIPPED ");
        assert_eq!(said.len(), 4, "{}", text(&o.stdout));
        let o = run(d.path(), &["inspect", "in", "--json"], exit);
        let found = text(&o.stdout).matches("CFG-SKIPPED").count();
        assert_eq!(found, 4, "{}", text(&o.stdout));
    }
}

/// A pin of today's behaviour.
#[test]
fn a_clean_project_lists_nothing() {
    let d = tempfile::tempdir().unwrap();
    png(&d.path().join("in/wall.png"));
    let clean = "[defaults]\nalpha.threshold = inf\n[files.\"wall.png\"]\nsubtype = \"diffuse\"\n";
    write(d.path(), clean, "target = \"cs\"\n");
    for args in [
        &["convert", "in", "-o", "out"][..],
        &["convert", "in", "-o", "out", "--json"],
        &["inspect", "in"],
    ] {
        let o = run(d.path(), args, 0);
        let said = text(&o.stdout) + &text(&o.stderr);
        assert!(
            !said.contains("kipped a setting") && !said.contains("CFG-SKIPPED"),
            "{said}"
        );
    }
}

/// `--target` settles the mode alone and `--preset` the preset alone.
#[test]
fn one_argument_settles_one_choice() {
    let d = tempfile::tempdir().unwrap();
    png(&d.path().join("in/wall.png"));
    write(d.path(), "target = \"skyrim\"\npreset = 3\n", "");
    for (settled, open) in [
        (["--target", "cs"], "\"preset = 3\""),
        (["--preset", "cs-quality"], "\"target = skyrim\""),
    ] {
        for more in [&[][..], &["--dry-run"]] {
            let args = [&["convert", "in", "-o", "out"], &settled[..], more].concat();
            let o = run(d.path(), &args, 2);
            let e = text(&o.stderr);
            assert!(e.lines().count() == 1 && e.contains(open), "{e}");
            let o = run(d.path(), &[&args[..], &["--json"]].concat(), 2);
            let v: Value = serde_json::from_slice(&o.stdout).unwrap();
            assert_eq!(format!("sdc: {}\n", v["message"].as_str().unwrap()), e);
        }
    }
    // Not what was inside the mode's own table.
    write(d.path(), "target = { validation.mips = \"all\" }\n", "");
    let args = ["convert", "in", "-o", "out", "--target", "cs"];
    let e = text(&run(d.path(), &args, 2).stderr);
    assert!(e.contains("write validation.mips = \"all\""), "{e}");
    assert!(!d.path().join("out").exists());
}

/// The right table loses its only key, or has the other setting only: what the misspelt one held is still asked for, and no
/// folder gets a file.
#[test]
fn a_misspelt_table_stops_the_export_whatever_is_left_of_the_right_one() {
    let entry = "[files.\"wall.png\"]\nsubtype = \"diffuse\"\n";
    for (settings, table, write_this) in [
        (
            "[export]\nzip = true\n[exprt]\nalso = [\"vanilla\"]\n",
            "exprt",
            "also = [\"vanilla\", \"cm\"]",
        ),
        (
            "[export.legacy]\nbrightnes = 1\n[exprt]\nalso = [\"vanilla\"]\n",
            "exprt",
            "also = [\"vanilla\", \"cm\"]",
        ),
        (
            "preset = \"fast-preview\"\n[input.\"wall.png\"]\nas = \"stone.png\"\nvalidation.mips = \"all\"\n[inputs.\"wall.png\"]\nas = \"stone.png\"\n",
            "input",
            "validation.mips = \"all\"",
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        png(&d.path().join("in/wall.png"));
        write(d.path(), &format!("{settings}{entry}"), "");
        let o = run(d.path(), &["convert", "in", "-o", "out"], 2);
        let e = text(&o.stderr);
        let lead = format!("sdc: sdc.toml: skipped \"{table}\": unknown setting");
        assert!(
            e.lines().count() == 1 && e.starts_with(&lead) && e.contains(write_this),
            "{e}"
        );
        let names = |dir: &Path| -> Vec<String> {
            let entries = std::fs::read_dir(dir).unwrap();
            let mut names: Vec<_> = entries
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        };
        assert_eq!(names(d.path()), ["appdata", "in"]);
        assert_eq!(names(&d.path().join("in")), ["sdc.toml", "wall.png"]);
    }
}

/// `wall` looks like the name of `wall.v2_opacity` without its extension and is another file's: its `helper.fills` says
/// nothing of the opacity map, which would fill the diffuse's alpha.
#[test]
fn a_fill_of_another_file_does_not_cover_a_lost_one() {
    let d = tempfile::tempdir().unwrap();
    png(&d.path().join("in/wall.v2.png"));
    image::GrayImage::from_fn(16, 16, |x, y| image::Luma([(x * 9 + y * 7) as u8]))
        .save(d.path().join("in/wall.v2_opacity.png"))
        .unwrap();
    let settings =
        "[files.\"wall.v2\"]\nsubtype = \"diffuse\"\nalpha.policy = \"blend\"\nformat = \"bc7\"\n\
         [files.wall]\nhelper.fills = []\n\
         [files.\"wall.v2_opacity\"]\nhelper.role = \"opacity\"\nvalidation.mips = \"all\"\n\
         [filez.\"wall.v2_opacity\"]\nhelper.fills = []\nvalidation.mips = \"all\"\n";
    write(d.path(), settings, "");
    let e = text(&run(d.path(), &["convert", "in", "-o", "out"], 2).stderr);
    assert!(
        e.lines().count() == 1
            && e.starts_with("sdc: sdc.toml: skipped \"filez\": unknown setting")
            && e.contains("Write helper.fills = "),
        "{e}"
    );
    assert!(!d.path().join("out").exists());
}

/// The timing report and its folder too are made only for a run that was accepted, which then can fail.
#[test]
fn only_an_accepted_run_makes_a_timing_report() {
    let d = tempfile::tempdir().unwrap();
    png(&d.path().join("in/wall.png"));
    let also = "[export]\nalso = [\"vanilla\"]\n";
    let bad = format!("{also}legacy.brightness = 2.0\n");
    let run = |project: &str, input: &str, more: &[&str], exit: i32| {
        write(d.path(), project, "");
        let o = common::sdc()
            .current_dir(d.path())
            .env("APPDATA", d.path().join("appdata"))
            .env("SDC_PROFILE", d.path().join("out/profiles"))
            .args([&["convert", input, "-o", "out"], more].concat())
            .output()
            .unwrap();
        assert_eq!(
            o.status.code(),
            Some(exit),
            "{project}\n{}",
            text(&o.stderr)
        );
        std::fs::read_dir(d.path().join("out/profiles")).map_or(0, Iterator::count)
    };
    for more in [&[][..], &["--dry-run"]] {
        for (project, input) in [
            ("targt = \"vanilla\"\n", "in"),
            // Seen only by the checks of the whole run.
            ("[defaults]\nvalidation.mips = \"al\"\n", "in"),
            // By the Also export itself, and by the plan.
            (&bad, "in"),
            ("", "in/none.png"),
        ] {
            assert_eq!(run(project, input, more, 2), 0, "{project}");
            assert!(!d.path().join("out").exists(), "{project}");
        }
    }
    std::fs::write(d.path().join("in/torn.png"), b"no picture").unwrap();
    assert_eq!(run("", "in", &[], 1), 1);
    assert_eq!(run(also, "in", &[], 1), 2);
}

/// Exit 2 before anything is written, with one line for each choice in either file.
#[test]
fn an_open_choice_stops_every_command() {
    let d = tempfile::tempdir().unwrap();
    png(&d.path().join("in/wall.png"));
    let set = ["--set", "subtype=diffuse"];
    for (project, user, want) in [
        (
            "[export]\nalso = [\"vanila\"]\n",
            "",
            &["sdc.toml [export]: skipped \"also = [\"vanila\"]\": not a value for this setting; write also = [\"vanilla\", \"cm\"] (or only one) in [export], or remove it"][..],
        ),
        (
            "targt = \"vanilla\"\nprest = \"vanilla-quality\"\nbogus = 1\n",
            "",
            &[
                "sdc.toml: skipped \"prest\": unknown setting; did you mean \"preset\"? Write preset = \"<preset id>\", or remove it",
                "sdc.toml: skipped \"targt\": unknown setting; did you mean \"target\"? Write target = \"cs\" or target = \"vanilla\", or remove it",
            ],
        ),
        (
            "[inputs.\"wall.png\"]\nsa = \"door.png\"\n",
            "target = \"skyrim\"\n",
            &[
                "config.toml: skipped \"target = skyrim\": not a value for this setting; write target = \"cs\" or target = \"vanilla\", or remove it",
                "sdc.toml [inputs.\"wall.png\"]: skipped the whole entry: \"as\" is missing; write as = \"<path>\" in [inputs.\"<file>\"], or remove it",
            ],
        ),
        (
            "",
            "[export]\nalso = [\"cm\"]\n",
            &["config.toml: skipped \"export\": [export] is only valid in a project sdc.toml; write it in the project's sdc.toml instead, or remove it"],
        ),
    ] {
        write(d.path(), project, user);
        for args in [&["convert", "in", "-o", "out"][..], &["inspect", "in"]] {
            let o = run(d.path(), &[args, &set].concat(), 2);
            assert!(o.stdout.is_empty());
            let e = text(&o.stderr);
            let lines: Vec<&str> = e.strip_prefix("sdc: ").unwrap().lines().collect();
            assert_eq!(lines.len(), want.len(), "{e}");
            for (line, want) in lines.iter().zip(want) {
                assert!(line.ends_with(want), "{want}\n{e}");
            }
            let o = run(d.path(), &[args, &set, &["--json"]].concat(), 2);
            let v: Value = serde_json::from_slice(&o.stdout).unwrap();
            assert_eq!((&v["kind"], &v["exit_code"]), (&"error".into(), &2.into()));
            assert_eq!(format!("sdc: {}\n", v["message"].as_str().unwrap()), e);
        }
        assert!(!d.path().join("out").exists());
    }
}
