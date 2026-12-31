use std::process::Command;

mod common;
use common::sdc;

#[test]
fn presets_list_and_show() {
    let (code, out, _) = stdout_of(&["presets", "list"]);
    assert_eq!(code, 0);
    assert!(
        out.contains("cs-quality") && out.contains("vanilla-quality"),
        "{out}"
    );
    let (code, out, _) = stdout_of(&["presets", "show", "cs-quality", "--subtype", "pbr_albedo"]);
    assert_eq!(code, 0);
    assert!(
        out.contains("\"tag\": \"srgb\"") && out.contains("builtin"),
        "{out}"
    );
    assert_eq!(stdout_of(&["presets", "show", "nope"]).0, 2);
}

fn stdout_of(args: &[&str]) -> (i32, String, String) {
    let o = sdc().args(args).output().unwrap();
    (
        o.status.code().unwrap(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

#[test]
fn presets_list_json_has_one_object_per_preset_with_aliases() {
    let (code, out, _) = stdout_of(&["presets", "list", "--json"]);
    assert_eq!(code, 0);
    let rows: Vec<serde_json::Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let ids: Vec<&str> = rows.iter().map(|r| r["id"].as_str().unwrap()).collect();
    assert!(
        ids.contains(&"cs-quality") && ids.contains(&"vanilla-quality"),
        "{ids:?}"
    );
    assert!(!ids.contains(&"sdc-base"), "hidden presets are not listed");
    assert!(rows.iter().all(|r| r["suffix_aliases"].is_object()));
}

#[test]
fn presets_show_reports_provenance_and_rejects_bad_arguments() {
    let (code, out, _) = stdout_of(&["presets", "show", "cs-quality", "--subtype", "normal"]);
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["subtype"], "normal");
    assert!(
        v["provenance"].as_object().is_some_and(|m| !m.is_empty()),
        "{out}"
    );
    assert_eq!(
        stdout_of(&["presets", "show", "cs-quality", "--subtype", "nope"]).0,
        2
    );
    // Without --subtype every sub-type is shown, one object each.
    let (code, out, _) = stdout_of(&["presets", "show", "vanilla-quality", "--target", "vanilla"]);
    assert_eq!(code, 0);
    assert!(out.matches("\"provenance\"").count() >= 20, "{out}");
}

#[test]
fn presets_schema_prints_one_schema_or_writes_all() {
    let (code, out, _) = stdout_of(&["presets", "schema", "event"]);
    assert_eq!(code, 0);
    let committed = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../schema/event.schema.json"
    ))
    .unwrap();
    assert_eq!(out, committed.replace("\r\n", "\n"));
    // `all` without a folder is a usage error; with one it writes every committed file.
    assert_eq!(stdout_of(&["presets", "schema", "all"]).0, 2);
    assert_eq!(stdout_of(&["presets", "schema", "bogus"]).0, 2);
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("out");
    let (code, _, _) = stdout_of(&["presets", "schema", "all", "--out", dir.to_str().unwrap()]);
    assert_eq!(code, 0);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 8);
    let (code, out, _) = stdout_of(&[
        "presets",
        "schema",
        "dds-validation",
        "--out",
        dir.to_str().unwrap(),
    ]);
    assert_eq!(
        (code, out.contains("dds-validation.schema.json")),
        (0, true)
    );
}

/// P3: a hand-edited schema file is kept and listed (exit 1), the others are written; `--overwrite` replaces it.
/// Catches the old unconditional write (exit 0, file lost) and a refusal that stops the other seven.
#[test]
fn schema_out_keeps_a_hand_edited_file() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("out");
    std::fs::create_dir_all(&dir).unwrap();
    let hand = dir.join("profile.schema.json");
    std::fs::write(&hand, b"{\"hand\": true}").unwrap();
    let args = ["presets", "schema", "all", "--out", dir.to_str().unwrap()];
    let (code, _, err) = stdout_of(&args);
    assert_eq!(code, 1, "{err}");
    assert_eq!(std::fs::read(&hand).unwrap(), b"{\"hand\": true}");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 8);
    assert!(
        err.contains("Not written (1):") && err.contains("profile.schema.json"),
        "{err}"
    );
    assert!(err.contains("run again with --overwrite"), "{err}");
    let mut again = args.to_vec();
    again.push("--overwrite");
    let (code, _, err) = stdout_of(&again);
    assert_eq!(code, 0, "{err}");
    let want = engine::schemas::schema_json(engine::schemas::SchemaKind::Profile);
    assert_eq!(std::fs::read_to_string(&hand).unwrap(), want);
}

/// Note PX: `sdc` prints and writes the schema of `sdc-project.toml` by itself, as it is committed. Catches a kind that is
/// missing from the list `all` writes, and a text that differs from the committed file.
#[test]
fn presets_schema_project_prints_and_writes_it() {
    let committed = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../schema/project.schema.json"
    ))
    .unwrap_or_default();
    let (code, out, err) = stdout_of(&["presets", "schema", "project"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, committed);
    let sets = serde_json::from_str::<serde_json::Value>(&out).unwrap();
    assert_eq!(sets["properties"]["sets"]["type"], "array");

    let d = tempfile::tempdir().unwrap();
    for which in ["project", "all"] {
        let dir = d.path().join(which);
        let file = dir.join("project.schema.json");
        let args = ["presets", "schema", which, "--out", dir.to_str().unwrap()];
        let (code, _, err) = stdout_of(&args);
        assert_eq!(code, 0, "{err}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), committed);

        std::fs::write(&file, b"{\"hand\": true}").unwrap();
        let (code, _, err) = stdout_of(&args);
        assert_eq!(code, 1, "{err}");
        assert!(
            err.contains("Not written (1):") && err.contains("project.schema.json"),
            "{err}"
        );
        assert_eq!(std::fs::read(&file).unwrap(), b"{\"hand\": true}");
    }
}

/// Review T8: the single-kind form `schema <kind> --out` has the same safety: a file with differing bytes is kept
/// (exit 1, listed), and `--overwrite` writes it. Catches the old unconditional write in the single-kind branch.
#[test]
fn single_schema_out_keeps_a_differing_file_until_overwrite() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("out");
    std::fs::create_dir_all(&dir).unwrap();
    let hand = dir.join("profile.schema.json");
    std::fs::write(&hand, b"{\"hand\": true}").unwrap();
    let args = [
        "presets",
        "schema",
        "profile",
        "--out",
        dir.to_str().unwrap(),
    ];
    let (code, _, err) = stdout_of(&args);
    assert_eq!(code, 1, "{err}");
    assert_eq!(std::fs::read(&hand).unwrap(), b"{\"hand\": true}");
    assert!(
        err.contains("Not written (1):") && err.contains("profile.schema.json"),
        "{err}"
    );
    let mut again = args.to_vec();
    again.push("--overwrite");
    let (code, _, err) = stdout_of(&again);
    assert_eq!(code, 0, "{err}");
    let want = engine::schemas::schema_json(engine::schemas::SchemaKind::Profile);
    assert_eq!(std::fs::read_to_string(&hand).unwrap(), want);
}

/// Review I5: a folder where a schema file belongs is an error, and the list of kept files survives it. Catches an
/// `io::Result<Vec<_>>` that loses the list on the error.
#[test]
fn a_schema_write_error_keeps_the_list() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("out");
    std::fs::create_dir_all(dir.join("preset.schema.json")).unwrap();
    std::fs::write(dir.join("profile.schema.json"), b"{\"hand\": true}").unwrap();
    let (code, _, err) = stdout_of(&["presets", "schema", "all", "--out", dir.to_str().unwrap()]);
    assert_eq!(code, 3, "{err}");
    let not_written = err
        .find("Not written (1):")
        .unwrap_or_else(|| panic!("{err}"));
    let listed = err.find("profile.schema.json").unwrap();
    let error = err.rfind("preset.schema.json").unwrap();
    assert!(not_written < listed && listed < error, "{err}");
}

fn sdc_in(appdata: &std::path::Path, args: &[&str]) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_sdc"))
        .env("APPDATA", appdata)
        .env_remove("SDC_PROFILE")
        .args(args)
        .output()
        .unwrap();
    (
        o.status.code().unwrap(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

const MINE: &str = "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n[subtypes.diffuse]\nformat = \"bc1\"\n";

fn appdata_with_mine() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("sdc/presets")).unwrap();
    std::fs::write(d.path().join("sdc/presets/mine.toml"), MINE).unwrap();
    std::fs::write(d.path().join("sdc/presets/broken.toml"), "nope").unwrap();
    d
}

/// Spec §4: `list` shows a folder preset with its source; `--json` has `source` on every row.
#[test]
fn list_shows_user_presets_with_their_source() {
    let d = appdata_with_mine();
    let (code, out, err) = sdc_in(d.path(), &["presets", "list"]);
    assert_eq!(code, 0, "{err}");
    let line = out.lines().find(|l| l.starts_with("mine")).unwrap();
    assert!(line.contains("mine.toml"), "{line}");
    assert!(
        out.contains("cs-compact") && out.contains("fast-preview"),
        "{out}"
    );
    assert!(
        err.contains("CFG-PRESET-SKIPPED") && err.contains("broken.toml"),
        "{err}"
    );
    let (_, out, _) = sdc_in(d.path(), &["presets", "list", "--json"]);
    let rows: Vec<serde_json::Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let src = |id: &str| rows.iter().find(|r| r["id"] == id).unwrap()["source"].clone();
    assert_eq!(src("cs-quality"), "builtin");
    assert!(src("mine").as_str().unwrap().ends_with("mine.toml"));
}

/// Spec §3: `--preset-file` works on every verb, and a duplicate id is an error (exit 2).
#[test]
fn preset_file_on_the_verbs_and_duplicates() {
    let d = appdata_with_mine();
    let extra = d.path().join("extra.toml");
    std::fs::write(&extra, MINE.replace("\"mine\"", "\"extra\"")).unwrap();
    let (code, out, _) = sdc_in(
        d.path(),
        &["presets", "list", "--preset-file", extra.to_str().unwrap()],
    );
    assert_eq!(code, 0);
    assert!(out.lines().any(|l| l.starts_with("extra")), "{out}");
    let dup = d.path().join("dup.toml");
    std::fs::write(&dup, MINE).unwrap();
    let (code, _, err) = sdc_in(
        d.path(),
        &[
            "presets",
            "show",
            "mine",
            "--preset-file",
            dup.to_str().unwrap(),
        ],
    );
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("already loaded"), "{err}");
}

/// Note PV: a setting that can't be used is named once on stderr, in a hidden preset too, and the preset loads. A fault that
/// only the use of a `--preset-file` finds is one for `show`, as it is for `convert`.
#[test]
fn each_skipped_setting_of_a_preset_is_on_stderr_once() {
    let d = appdata_with_mine();
    let folder = d.path().join("sdc/presets");
    std::fs::remove_file(folder.join("broken.toml")).unwrap();
    let hidden = MINE.replace("\"mine\"", "\"unseen\"");
    let hidden = hidden.replace("[subtypes", "hidden = true\nbogus = 1\n[subtypes");
    std::fs::write(folder.join("unseen.toml"), hidden).unwrap();
    let given = d.path().join("given.toml");
    let fault = "resize = \"halff\"\n";
    std::fs::write(&given, MINE.replace("\"mine\"", "\"given\"") + fault).unwrap();
    let given = given.to_str().unwrap();

    let (code, out, err) = sdc_in(d.path(), &["presets", "list", "--preset-file", given]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("given") && !out.contains("unseen"), "{out}");
    let unseen = "unseen.toml: skipped \"bogus\": unknown setting\n";
    assert!(
        err.starts_with("CFG-SKIPPED: ") && err.ends_with(unseen),
        "{err}"
    );
    assert_eq!(err.lines().count(), 1, "{err}");

    let show = [
        "presets",
        "--preset-file",
        given,
        "show",
        "given",
        "--subtype",
        "diffuse",
    ];
    let (code, out, err) = sdc_in(d.path(), &show);
    assert_eq!(code, 0, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["profile"]["format"], "bc1");
    // The default is not written.
    assert!(v["profile"].get("resize").is_none(), "{out}");
    assert_eq!(err.lines().count(), 2, "{err}");
    assert!(err.contains("skipped \"resize = halff\""), "{err}");
}

/// Note PV: `--preset <file>` selects the id of a file that the strict reading refuses.
#[test]
fn a_preset_given_as_a_file_loads_without_the_bad_parts() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("in")).unwrap();
    image::RgbImage::from_fn(8, 8, |x, y| image::Rgb([x as u8 * 30, y as u8 * 30, 90]))
        .save(d.path().join("in/rock.png"))
        .unwrap();
    let file = d.path().join("x.toml");
    std::fs::write(&file, format!("bogus = 1\n{MINE}")).unwrap();
    let (input, file) = (d.path().join("in"), file.to_str().unwrap());
    let args = [
        "convert",
        "--dry-run",
        "--json",
        "--preset",
        file,
        input.to_str().unwrap(),
    ];
    let (code, out, err) = sdc_in(d.path(), &args);
    assert!(code < 2, "{err}");
    let events: Vec<serde_json::Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(events[0]["preset"], "mine");
    let skipped = events.iter().filter(|e| e["code"] == "CFG-SKIPPED");
    assert_eq!(skipped.count(), 1, "{out}");
}

/// `show` reads a preset without what can't be used only for the types it prints.
#[test]
fn show_asks_only_for_what_it_prints() {
    let d = tempfile::tempdir().unwrap();
    let given = d.path().join("given.toml");
    let given = given.to_str().unwrap();
    let show = |fault: &str, st: &str| {
        std::fs::write(given, format!("{MINE}[subtypes.normal]\n{fault}\n")).unwrap();
        let args = [
            "presets",
            "--preset-file",
            given,
            "show",
            "mine",
            "--subtype",
            st,
        ];
        sdc_in(d.path(), &args)
    };
    for fault in ["validation.mips = \"of\"", "bogus = 1"] {
        let (code, out, err) = show(fault, "diffuse");
        assert_eq!((code, err.as_str()), (0, ""), "{fault}");
        assert!(out.contains("\"bc1\""), "{out}");
    }
    let (code, _, err) = show("validation.mips = \"of\"", "normal");
    assert_eq!(code, 2);
    assert!(err.contains("write validation.mips"), "{err}");
    let (code, _, err) = show("bogus = 1", "normal");
    assert_eq!((code, err.lines().count()), (0, 1), "{err}");
}

/// An accepted limit: a preset that waits for a choice isn't used at all, so `show` asks even where the choice is in another
/// type than the one to print. The line says which file and which setting.
#[test]
fn show_stops_at_a_choice_of_another_type() {
    let d = tempfile::tempdir().unwrap();
    let given = d.path().join("given.toml");
    let faults = "bogus = 1\n[subtypes.normal]\nvalidation.mips = \"of\"\n";
    std::fs::write(&given, format!("{MINE}{faults}")).unwrap();
    let given = given.to_str().unwrap();
    let args = [
        "presets",
        "--preset-file",
        given,
        "show",
        "mine",
        "--subtype",
        "diffuse",
    ];
    let (code, out, err) = sdc_in(d.path(), &args);
    assert_eq!(
        (code, out.as_str(), err.lines().count()),
        (2, "", 1),
        "{err}"
    );
    let line = format!("sdc: {given} [subtypes.normal]: skipped \"validation.mips = of\"");
    assert!(err.starts_with(&line), "{err}");
}

/// Each choice of a refused preset is a line with its file.
#[test]
fn show_names_the_file_of_every_choice() {
    let d = appdata_with_mine();
    let file = d.path().join("sdc/presets/z.toml");
    let mips = "validation.mips = \"of\"\n";
    let text = MINE.replace("\"mine\"", "\"ground\"");
    std::fs::write(&file, format!("{text}{mips}[subtypes.normal]\n{mips}")).unwrap();
    let (code, _, err) = sdc_in(d.path(), &["presets", "show", "ground"]);
    assert_eq!(code, 2);
    let lines: Vec<&str> = err
        .lines()
        .filter(|l| l.contains("validation.mips = of"))
        .collect();
    assert_eq!(lines.len(), 2, "{err}");
    assert!(
        lines.iter().all(|l| l.contains("z.toml [subtypes.")),
        "{err}"
    );
}

/// The error of `show` says why the file isn't loaded, and says it once.
#[test]
fn show_names_the_file_of_a_refused_preset() {
    let d = appdata_with_mine();
    let folder = d.path().join("sdc/presets");
    std::fs::write(
        folder.join("z.toml"),
        MINE.replace("\"mine\"", "\"ground\"")
            .replace("cs-quality", "nope"),
    )
    .unwrap();
    let (code, _, err) = sdc_in(d.path(), &["presets", "show", "ground"]);
    assert_eq!(code, 2);
    let lines: Vec<&str> = err.lines().filter(|l| l.contains("z.toml")).collect();
    assert_eq!(lines.len(), 1, "{err}");
    assert!(
        lines[0].starts_with("sdc: preset 'ground' was skipped: "),
        "{err}"
    );
    assert!(lines[0].ends_with(": unknown preset 'nope'"), "{err}");
    assert!(err.contains("broken.toml"), "{err}");
}

/// The choice of a refused base is the error of `show`, so it is no warning too. A base refused for another reason isn't in
/// the error, and keeps its warning.
#[test]
fn show_says_the_choice_of_a_base_once() {
    let d = appdata_with_mine();
    let folder = d.path().join("sdc/presets");
    let child = |id: &str, base: &str| {
        let text = MINE.replace("\"mine\"", &format!("\"{id}\""));
        let text = text.replace("cs-quality", base);
        std::fs::write(folder.join(format!("{id}.toml")), text).unwrap();
    };
    let ground = |fault: &str| {
        let text = MINE.replace("\"mine\"", "\"ground\"");
        std::fs::write(folder.join("ground.toml"), format!("{fault}{text}")).unwrap();
    };
    child("child", "ground");
    child("top", "child");
    ground("target = \"skyrim\"\n");
    for id in ["ground", "child", "top"] {
        let (code, _, err) = sdc_in(d.path(), &["presets", "show", id]);
        assert_eq!(code, 2);
        let lines: Vec<&str> = err.lines().filter(|l| l.contains("skyrim")).collect();
        assert_eq!(lines.len(), 1, "{id}: {err}");
        assert!(lines[0].starts_with("sdc: "), "{id}: {err}");
        assert!(err.contains("broken.toml"), "{id}: {err}");
    }
    ground("base = \"nope\"\nsuffix = [\n");
    let (code, _, err) = sdc_in(d.path(), &["presets", "show", "child"]);
    assert_eq!(code, 2);
    let warned = |l: &str| l.starts_with("CFG-PRESET-SKIPPED") && l.contains("ground.toml");
    assert!(err.lines().any(warned), "{err}");
    assert!(err.contains("unknown preset 'ground'"), "{err}");
}

/// A choice in the `--preset` file doesn't hide the project's, and the file still settles the project's own `preset`.
#[test]
fn a_preset_file_and_the_project_ask_together() {
    let d = tempfile::tempdir().unwrap();
    let input = d.path().join("in");
    std::fs::create_dir(&input).unwrap();
    std::fs::write(input.join("sdc.toml"), "targt = \"skyrim\"\npreset = 3\n").unwrap();
    let file = d.path().join("x.toml");
    std::fs::write(&file, format!("target = \"skyrim\"\n{MINE}")).unwrap();
    let args = [
        "convert",
        "--preset",
        file.to_str().unwrap(),
        input.to_str().unwrap(),
    ];
    let (code, _, err) = sdc_in(d.path(), &args);
    assert_eq!(code, 2);
    assert!(
        err.contains("skipped \"targt\"") && err.contains("skipped \"target = skyrim\""),
        "{err}"
    );
    assert_eq!(err.lines().count(), 2, "{err}");
}

/// M6 Track D spec §8: the CLI help names the user presets folder.
#[test]
fn help_names_the_user_presets_folder() {
    for args in [&["presets", "--help"][..], &["convert", "--help"]] {
        let (code, out, _) = stdout_of(args);
        assert_eq!(code, 0);
        assert!(out.contains(r"%APPDATA%\sdc\presets"), "{args:?}: {out}");
    }
}

#[test]
fn presets_show_explains_effort_with_ordinary_provenance() {
    let show = |args: &[&str]| -> serde_json::Value {
        let mut a = vec!["presets", "show"];
        a.extend_from_slice(args);
        let (code, out, err) = stdout_of(&a);
        assert_eq!(code, 0, "{err}");
        serde_json::from_str(&out).unwrap()
    };
    for st in ["pbr_emissive", "hdr_sky"] {
        let v = show(&["cs-quality", "--subtype", st]);
        assert_eq!(v["profile"]["encoder"]["effort"], "default", "{st}");
        assert_eq!(v["provenance"]["encoder.effort"], "builtin", "{st}");
        assert_eq!(v["profile"]["format"], "bc6h_uf16", "{st}");
    }
    let v = show(&["cs-quality", "--subtype", "diffuse"]);
    assert_eq!(v["profile"]["encoder"]["effort"], "default");
    assert_eq!(v["provenance"]["encoder.effort"], "builtin");
    let v = show(&["fast-preview", "--subtype", "pbr_emissive"]);
    assert_eq!(v["profile"]["encoder"]["effort"], "fast");
    assert_eq!(v["provenance"]["encoder.effort"], "preset:fast-preview");
    let v = show(&["cs-max", "--subtype", "pbr_emissive"]);
    assert_eq!(v["profile"]["encoder"]["effort"], "max");
    assert_eq!(v["provenance"]["encoder.effort"], "preset:cs-max");
}

/// Note RC: `show` names the category that set a value, and `inspect --json` gives the same origin for a file.
#[test]
fn a_category_is_the_source_that_show_and_inspect_name() {
    let (code, out, err) = stdout_of(&["presets", "show", "cs-max", "--subtype", "diffuse"]);
    assert_eq!(code, 0, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["profile"]["mips"]["filter"], "kaiser");
    assert_eq!(v["provenance"]["mips.filter"], "category:color:cs-max");
    let (_, out, _) = stdout_of(&["presets", "show", "cs-max", "--subtype", "normal"]);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["profile"]["mips"]["filter"], "box");
    assert_eq!(v["provenance"]["mips.filter"], "builtin");

    let d = tempfile::tempdir().unwrap();
    let input = d.path().join("in");
    std::fs::create_dir(&input).unwrap();
    image::RgbImage::from_fn(8, 8, |x, y| image::Rgb([x as u8 * 30, y as u8 * 30, 90]))
        .save(input.join("rock_d.png"))
        .unwrap();
    std::fs::write(input.join("sdc.toml"), "preset = \"cs-max\"\n").unwrap();
    let args = ["inspect", "--json", "--recursive", input.to_str().unwrap()];
    let (code, out, err) = sdc_in(d.path(), &args);
    assert_eq!(code, 0, "{err}");
    let planned = out
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .find(|e| e["kind"] == "file_planned")
        .unwrap_or_else(|| panic!("{out}"));
    let from = &planned["job"]["provenance"]["mips.filter"];
    assert_eq!(from, "category:color:cs-max", "{planned}");
}

/// Note RC: `mips.alpha_filter` written as a list is shown by its names, each from the table that wrote it last.
#[test]
fn show_names_the_settings_of_a_list() {
    let d = tempfile::tempdir().unwrap();
    let given = d.path().join("given.toml");
    std::fs::write(&given, format!("{MINE}mips.alpha_filter = [\"kaiser\"]\n[categories.color]\nmips.alpha_filter = {{ cutout = \"tent\", blend = \"tent\" }}\n")).unwrap();
    let given = given.to_str().unwrap();
    let show = ["show", "mine", "--subtype", "diffuse"];
    let args = [&["presets", "--preset-file", given][..], &show].concat();
    let (code, out, err) = sdc_in(d.path(), &args);
    assert_eq!(code, 0, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let filters = serde_json::json!({ "cutout": "kaiser", "blend": "tent" });
    assert_eq!(v["profile"]["mips"]["alpha_filter"], filters);
    let from = &v["provenance"];
    assert_eq!(from["mips.alpha_filter.cutout"], "preset:mine", "{from}");
    assert_eq!(from["mips.alpha_filter.blend"], "category:color:mine");
    assert_eq!(from["mips.alpha_filter"], serde_json::Value::Null);
}

/// Note RC: a category is read for the types it reaches. A setting there that is written over at the end, such as
/// `target`, is left out with a line too, though the profile it gives would pass.
#[test]
fn show_reads_a_category_for_its_own_types() {
    let d = tempfile::tempdir().unwrap();
    let given = d.path().join("given.toml");
    let given = given.to_str().unwrap();
    let show = |fault: &str, st: &str| {
        std::fs::write(given, format!("{MINE}[categories.color]\n{fault}\n")).unwrap();
        let args = [
            "presets",
            "--preset-file",
            given,
            "show",
            "mine",
            "--subtype",
            st,
        ];
        sdc_in(d.path(), &args)
    };
    for (fault, says) in [
        (
            "target = \"vanilla\"",
            "skipped \"target\": it has no effect there",
        ),
        ("bogus = 1", "skipped \"bogus\": unknown setting"),
    ] {
        let (code, _, err) = show(fault, "normal");
        assert_eq!((code, err.as_str()), (0, ""), "{fault}");
        let (code, _, err) = show(fault, "diffuse");
        assert_eq!((code, err.lines().count()), (0, 1), "{fault}: {err}");
        assert!(
            err.contains(&format!("[categories.color]: {says}")),
            "{err}"
        );
    }
}

/// Note RC: an older preset with mipmaps in `[defaults]` still converts: one line says what was left out and where it
/// goes, and the exit code stays 0.
#[test]
fn an_older_preset_with_default_mips_converts_with_one_line() {
    let d = tempfile::tempdir().unwrap();
    let input = d.path().join("in");
    std::fs::create_dir(&input).unwrap();
    image::RgbImage::from_fn(8, 8, |x, y| image::Rgb([x as u8 * 30, y as u8 * 30, 90]))
        .save(input.join("rock_d.png"))
        .unwrap();
    let file = d.path().join("old.toml");
    std::fs::write(
        &file,
        format!("{MINE}[defaults]\nmips = {{ filter = \"box\" }}\n"),
    )
    .unwrap();
    let (file, out) = (file.to_str().unwrap(), d.path().join("out"));
    let args = [
        "convert",
        "--preset",
        file,
        "--accept-suggestions",
        "high",
        "--output",
        out.to_str().unwrap(),
        input.to_str().unwrap(),
    ];
    let (code, stdout, err) = sdc_in(d.path(), &args);
    let all = format!("{stdout}{err}");
    assert_eq!(code, 0, "{all}");
    assert_eq!(all.matches("skipped \"mips\": ").count(), 1, "{all}");
    assert!(
        all.contains("[categories.color], [categories.normal] and [categories.data]"),
        "{all}"
    );
    let (code, shown, err) = sdc_in(
        d.path(),
        &[
            "presets",
            "--preset-file",
            file,
            "show",
            "mine",
            "--subtype",
            "diffuse",
        ],
    );
    assert_eq!((code, err.lines().count()), (0, 1), "{err}");
    let v: serde_json::Value = serde_json::from_str(&shown).unwrap();
    assert_eq!(v["profile"]["format"], "bc1");
    assert_eq!(v["provenance"]["mips.filter"], "builtin");
}
