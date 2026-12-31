//! The summary `sdc convert` prints by default (Note PT). The program runs in the fixture's folder with relative paths,
//! so the text does not depend on the temp folder.
use std::path::{Path, MAIN_SEPARATOR_STR};
use std::process::Output;

mod common;
use common::sdc;

fn code(o: &Output) -> i32 {
    o.status.code().expect("sdc was killed by a signal")
}

fn text(b: &[u8]) -> String {
    String::from_utf8(b.to_vec()).unwrap()
}

fn run(dir: &Path, args: &[&str]) -> Output {
    sdc().current_dir(dir).args(args).output().unwrap()
}

/// `run`, its stderr, and the exit code it must have.
fn said(dir: &Path, args: &[&str], exit: i32) -> String {
    let o = run(dir, args);
    let e = text(&o.stderr);
    assert_eq!(code(&o), exit, "{args:?}\n{e}");
    e
}

fn png(dir: &Path, rel: &str, rgb: [u8; 3]) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    image::RgbImage::from_pixel(8, 8, image::Rgb(rgb))
        .save(p)
        .unwrap();
}

fn write(dir: &Path, rel: &str, bytes: &[u8]) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes).unwrap();
}

/// A PBR set: albedo, normal and three raw maps, below `dir`.
fn pbr_set(dir: &Path, base: &str) {
    png(dir, &format!("{base}.png"), [120, 90, 60]);
    png(dir, &format!("{base}_n.png"), [128, 128, 255]);
    for raw in ["roughness", "metallic", "ao"] {
        png(dir, &format!("{base}_{raw}.png"), [100; 3]);
    }
}

/// `<dir>/mod/textures`: the spec's fixture of 510 images, 8 px wide.
fn fixture(dir: &Path) {
    for i in 0..100 {
        pbr_set(dir, &format!("mod/textures/pbr/armor/set{i:03}/set{i:03}"));
    }
    for i in 0..10 {
        png(dir, &format!("mod/textures/misc/odd{i}_bump.png"), [90; 3]);
    }
}

const HIGH: [&str; 3] = ["--recursive", "--accept-suggestions", "high"];

const CONVERT: [&str; 7] = [
    "convert",
    "mod",
    "--recursive",
    "--accept-suggestions",
    "high",
    "-o",
    "out",
];

const MORE: &str = "Add --verbose for a line per file, or --json for every event.\n";

const CONVERT_NOTICE: &str = "sdc convert will be removed in Tessalith 4.0. Use sdc export for a project, or sdc export --manual for single images.\n";
const INSPECT_NOTICE: &str = "sdc inspect will be removed in Tessalith 4.0. Use sdc status, or sdc export --dry-run to see what an export would write.\n";

#[test]
fn replacement_notice_ends_each_run_except_usage_errors() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "wall.png", [116, 80, 75]);
    write(d.path(), "bad.dds", b"broken");
    for (verb, notice) in [("convert", CONVERT_NOTICE), ("inspect", INSPECT_NOTICE)] {
        let help = run(d.path(), &[verb, "--help"]);
        assert!(help.stderr.is_empty());
        assert!(text(&help.stdout)
            .split("Usage:")
            .next()
            .unwrap()
            .contains(notice.trim()));
        for bad in ["--bogus", "missing.png"] {
            let e = said(d.path(), &[verb, bad], 2);
            assert!(!e.contains("will be removed"), "{e}");
        }
        for json in [false, true] {
            for failed in [false, true] {
                let mut args = vec![verb];
                if verb == "convert" {
                    args.extend(["-o", "out"]);
                    if !failed {
                        args.extend(["--accept-suggestions", "high"]);
                    }
                }
                args.push(if failed && verb == "inspect" {
                    "bad.dds"
                } else {
                    "wall.png"
                });
                if json {
                    args.push("--json");
                }
                let o = run(d.path(), &args);
                assert_eq!(code(&o), i32::from(failed), "{args:?} {o:?}");
                let e = text(&o.stderr);
                assert!(e.ends_with(notice), "{args:?} {e}");
                assert_eq!(e.matches(notice).count(), 1);
                let out = text(&o.stdout);
                assert!(!out.contains("will be removed"));
                if json {
                    assert!(!out.is_empty());
                    for line in out.lines() {
                        serde_json::from_str::<serde_json::Value>(line).unwrap();
                    }
                }
            }
        }
    }
}

const BODY: &str = "\
mod: 510 files, 110 sets (100 pbr, 10 default)

blocking SUG-LOW-CONFIDENCE (10): Set subtype or alpha.policy in sdc.toml or with --set; --accept-suggestions high takes the sure suggestions
  textures/misc/odd0_bump.png: unknown suffix: assign a type with --set file:<path>.subtype=<type> or a [files] entry
  textures/misc/odd1_bump.png
  textures/misc/odd2_bump.png
warning PACK-DEFAULTED (100): A packed channel had no input and got a default - add the missing map
  textures/pbr/armor/set000/set000_roughness.png: set000_rmaos.dds A: no specular source; neutral default 1
  textures/pbr/armor/set001/set001_roughness.png
  textures/pbr/armor/set002/set002_roughness.png
warning SHADER-MISSING-MAP (20): This set lacks a map its shader needs - add it or change the shader
  textures/misc/odd0_bump: the default shader needs diffuse; none is in the set (nothing is generated)
  textures/misc/odd1_bump
  textures/misc/odd2_bump
warning SHADER-EXTRA-MAP (10): This set has a map its shader doesn't read - remove it or change the shader
  textures/misc/odd0_bump: odd0_bump.dds is not used by the default shader; it is still converted
  textures/misc/odd1_bump
  textures/misc/odd2_bump

Not converted (10):
  SUG-LOW-CONFIDENCE unknown suffix: assign a type with --set file:<path>.subtype=<type> or a [files] entry
    textures/misc/odd0_bump.png
    textures/misc/odd1_bump.png
    textures/misc/odd2_bump.png
    textures/misc/odd3_bump.png
    textures/misc/odd4_bump.png
    textures/misc/odd5_bump.png
    textures/misc/odd6_bump.png
    textures/misc/odd7_bump.png
    textures/misc/odd8_bump.png
    textures/misc/odd9_bump.png

";

/// Spec 1: under 2 KB, and word for word. PACK-DEFAULTED (100) also shows that a job's warning, which comes in two
/// events, counts once.
#[test]
fn convert_prints_a_short_summary() {
    let d = tempfile::tempdir().unwrap();
    fixture(d.path());
    let o = run(d.path(), &CONVERT);
    assert_eq!(code(&o), 1);
    assert!(o.stdout.is_empty());
    let done = "done: 300 converted, 0 up to date, 10 skipped (0 on purpose), 0 failed, validation off, 0 cancelled\n";
    assert_eq!(
        text(&o.stderr),
        format!("{BODY}{done}{MORE}{CONVERT_NOTICE}")
    );
    assert!(o.stderr.len() < 2048, "{} bytes", o.stderr.len());
    // Again: nothing converted, and the ten files left out keep "Nothing to do" away.
    let again = said(d.path(), &CONVERT, 1);
    assert!(
        again.contains("done: 0 converted, 300 up to date, 10 skipped"),
        "{again}"
    );
    assert!(!again.contains("Nothing to do"), "{again}");
    let dry = said(d.path(), &[&CONVERT[..], &["--dry-run"]].concat(), 1);
    let plan = "plan: 300 ready, 10 skipped (0 on purpose), 0 failed, 0 cancelled\n";
    assert_eq!(dry, format!("{BODY}{plan}{MORE}{CONVERT_NOTICE}"));
    let v = ["--verbose", "--on-existing", "overwrite"];
    let v = said(d.path(), &[&CONVERT[..], &v].concat(), 1);
    assert_eq!(v.lines().filter(|l| l.starts_with("ok    ")).count(), 300);
    assert!(!v.contains("Add --verbose"), "{v}");
}

/// Note RE: a renamed file counts as converted, once, and the summary, `--verbose` and `--json` say it was copied.
#[test]
fn a_renamed_file_is_said_to_be_copied() {
    let d = tempfile::tempdir().unwrap();
    let d = d.path();
    png(d, "mod/textures/a/bake_1001_n.png", [128, 128, 255]);
    let first = said(d, &CONVERT, 0);
    assert!(first.contains("done: 1 converted, 0 up to date"), "{first}");
    let rename = |from: &str, to: &str| {
        let at = |n: &str| d.join("mod/textures/a").join(n);
        std::fs::rename(at(from), at(to)).unwrap();
    };
    rename("bake_1001_n.png", "head_n.png");
    let dry = said(d, &[&CONVERT[..], &["--dry-run"]].concat(), 0);
    assert!(
        dry.contains("plan: 1 ready,") && !dry.contains("copied"),
        "{dry}"
    );
    let done = "done: 1 converted (1 copied instead of encoded), 0 up to date";
    let e = said(d, &CONVERT, 0);
    assert!(e.contains(done), "{e}");
    assert!(said(d, &CONVERT, 0).contains("done: 0 converted, 1 up to date"));

    rename("head_n.png", "body_n.png");
    let e = said(d, &[&CONVERT[..], &["--verbose"]].concat(), 0);
    let line = e.lines().find(|l| l.starts_with("ok    ")).unwrap();
    assert!(
        line.contains("body_n.dds (copied from bake_1001_n.dds)"),
        "{line}"
    );
    assert!(e.contains(done), "{e}");

    rename("body_n.png", "hand_n.png");
    let o = run(d, &[&CONVERT[..], &["--json"]].concat());
    let events = json_lines(&o);
    let of = |kind: &str| events.iter().find(|e| e["kind"] == kind).unwrap();
    let from = of("file_done")["copied_from"].as_str().unwrap();
    assert!(from.ends_with("textures/a/bake_1001_n.dds"), "{from}");
    let done = of("batch_done");
    assert_eq!(
        (&done["converted"], &done["copied"]),
        (&1.into(), &1.into())
    );
}

#[test]
fn a_failed_a_left_out_and_a_kept_file_are_each_listed() {
    let d = tempfile::tempdir().unwrap();
    for f in ["wall", "odd_bump", "floor", "good"] {
        png(d.path(), &format!("in2/textures/a/{f}.png"), [90, 60, 30]);
    }
    write(d.path(), "out2/textures/a/floor.dds", b"someone else's");
    let threshold = ["--set", "file:**/wall.png.alpha.threshold=0"];
    let args = [&["convert", "in2", "-o", "out2"], &HIGH[..], &threshold].concat();
    let e = said(d.path(), &args, 1);
    assert!(e.starts_with("in2: 4 files, 4 sets (4 default)\n\n"), "{e}");
    let floor = "out2/textures/a/floor.dds".replace('/', MAIN_SEPARATOR_STR);
    let want = format!(
        "\
Failed (1):
  textures/a/wall.png -> textures/a/wall.dds: Resolve: resolve error: CFG-INVALID

Not converted (1):
  textures/a/odd_bump.png: SUG-LOW-CONFIDENCE unknown suffix: assign a type with --set file:<path>.subtype=<type> or a [files] entry

done: 1 converted, 0 up to date, 2 skipped (0 on purpose), 1 failed, validation off, 0 cancelled
{MORE}Not written (1):
  {floor}: exists, and Tessalith has no record of writing it
run again with --overwrite-foreign
{CONVERT_NOTICE}"
    );
    assert_eq!(
        e.split_once("\n\nFailed (1):").unwrap().1,
        &want[11..],
        "{e}"
    );
}

#[test]
fn an_empty_folder_and_a_finished_project_say_so() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("empty")).unwrap();
    let nothing = "Nothing to convert: no images or DDS files in empty.";
    let done = "done: 0 converted, 0 up to date, 0 skipped (0 on purpose), 0 failed, validation off, 0 cancelled\n";
    let e = said(d.path(), &["convert", "empty", "-o", "out"], 0);
    let hint = " Add --recursive to read its subfolders.";
    assert_eq!(
        e,
        format!("{nothing}{hint}\n\n{done}{MORE}{CONVERT_NOTICE}")
    );
    let e = said(
        d.path(),
        &["convert", "empty", "-o", "out", "--recursive"],
        0,
    );
    assert_eq!(e, format!("{nothing}\n\n{done}{MORE}{CONVERT_NOTICE}"));

    pbr_set(d.path(), "mod/textures/pbr/a/iron");
    let first = said(d.path(), &CONVERT, 0);
    assert!(!first.contains("Nothing to do"), "{first}");
    let e = said(d.path(), &CONVERT, 0);
    let last = "\n\nNothing to do: every output is up to date.\ndone: 0 converted, 3 up to date, 0 skipped (0 on purpose), 0 failed, validation off, 0 cancelled\n";
    assert!(e.ends_with(&format!("{last}{MORE}{CONVERT_NOTICE}")), "{e}");
    // A dry run does not look at the outputs, so it can't say it.
    let e = said(d.path(), &[&CONVERT[..], &["--dry-run"]].concat(), 0);
    assert!(!e.contains("Nothing to do"), "{e}");
}

#[test]
fn a_broken_source_names_everything_it_stopped() {
    let d = tempfile::tempdir().unwrap();
    pbr_set(d.path(), "mod/textures/pbr/a/iron");
    let ao = d.path().join("mod/textures/pbr/a/iron_ao.png");
    let bytes = std::fs::read(&ao).unwrap();
    std::fs::write(&ao, &bytes[..bytes.len() / 2]).unwrap();
    let e = said(d.path(), &CONVERT, 1);
    let lists = e.split_once("\n\nFailed (1):\n").unwrap().1;
    let lists = lists.split_once("done:").unwrap().0;
    let source = "mod/textures/pbr/a/iron_ao.png".replace('/', MAIN_SEPARATOR_STR);
    assert_eq!(
        lists,
        format!(
            "  textures/pbr/a/iron_ao.png -> textures/pbr/a/iron_ao.dds: Load: {source}: unexpected end of file

Packed maps not made (1):
  textures/pbr/a/iron_rmaos.dds: source iron_ao.png could not be read

Left out (2):
  textures/pbr/a/iron_metallic.png: DERIVE-NOT-CONVERTED iron_metallic.png is not converted: its rmaos recipe failed
  textures/pbr/a/iron_roughness.png: DERIVE-NOT-CONVERTED iron_roughness.png is not converted: its rmaos recipe failed

"
        ),
        "{e}"
    );
}

fn dangling(dir: &Path, link: &str) {
    let target = dir.join("target");
    std::fs::create_dir_all(&target).unwrap();
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(dir.join(link.replace('/', MAIN_SEPARATOR_STR)))
        .arg(&target)
        .output();
    std::fs::remove_dir(&target).unwrap();
    assert!(
        made.as_ref().is_ok_and(|o| o.status.success()),
        "mklink /J failed: {made:?}"
    );
}

#[test]
fn unreadable_entries_are_named() {
    let d = tempfile::tempdir().unwrap();
    pbr_set(d.path(), "mod/textures/pbr/a/iron");
    std::fs::create_dir(d.path().join("bare")).unwrap();
    said(d.path(), &CONVERT, 0);
    for folder in ["mod", "bare"] {
        for i in 0..4 {
            dangling(d.path(), &format!("{folder}/gone{i}"));
        }
    }
    let e = said(d.path(), &CONVERT, 0);
    let list = e.split_once("\n\nCould not be read (4):\n").unwrap().1;
    for i in 0..4 {
        let n = list.lines().filter(|l| l.contains(&format!("gone{i}")));
        assert_eq!(n.count(), 1, "{e}");
    }
    assert!(e.contains("done: 0 converted, 3 up to date"), "{e}");
    assert!(!e.contains("Nothing to do"), "{e}");
    let e = said(d.path(), &["convert", "bare", "-o", "o"], 0);
    assert!(e.starts_with("bare: 0 files\n\n"), "{e}");
    assert!(e.contains("\n\nCould not be read (4):\n"), "{e}");
    assert!(!e.contains("Nothing to convert"), "{e}");
}

/// The key the log prints can hold a `textures/` the set's id does not have.
#[test]
fn a_set_id_from_the_summary_works_in_set() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "mod/textures/a/iron.png", [120, 90, 60]);
    let args = [&["convert", "mod/textures", "-o", "out"], &HIGH[..]].concat();
    let e = said(d.path(), &args, 0);
    let row = e
        .lines()
        .skip_while(|l| !l.starts_with("warning SHADER-MISSING-MAP (1): "))
        .nth(1)
        .unwrap_or_else(|| panic!("{e}"));
    assert!(row.starts_with("  a/iron: "), "{e}");
    let set = ["--set", "set:a/iron.shader=parallax"];
    let e = said(d.path(), &[&args[..], &set].concat(), 0);
    let first = e.lines().next().unwrap();
    assert!(first.contains("(1 parallax"), "{e}");
    assert!(!e.contains("SET-EDIT-STALE"), "{e}");
    let set = ["--set", "set:textures/a/iron.shader=parallax"];
    let e = said(d.path(), &[&args[..], &set].concat(), 0);
    assert!(
        e.contains("info SET-EDIT-STALE (1): A set id matches no set"),
        "{e}"
    );
}

/// The output is named as it is on disk, below `-o`: by its case, its `textures` folder and its Also folder.
#[test]
fn failed_validations_are_listed() {
    let d = tempfile::tempdir().unwrap();
    for (folder, file) in [
        ("mod", "textures/a"),
        ("inner/textures", "a"),
        ("also", "textures/a"),
    ] {
        png(d.path(), &format!("{folder}/{file}/Checker.png"), [90; 3]);
    }
    write(
        d.path(),
        "also/sdc.toml",
        b"[export]\nalso = [\"vanilla\"]\n",
    );
    let run = |input: &str, out: &str, extra: &[&str]| {
        let o = sdc()
            .current_dir(d.path())
            .env("SDC_TEST_FAIL_VALIDATION", "Checker")
            .args(["convert", input, "-o", out])
            .args(HIGH)
            .args(extra)
            .output()
            .unwrap();
        (code(&o), text(&o.stderr))
    };
    for (input, rows) in [
        (
            "mod",
            &["textures/a/Checker.png -> textures/a/Checker.dds"][..],
        ),
        (
            "inner/textures",
            &["a/Checker.png -> textures/a/Checker.dds"],
        ),
        (
            "also",
            &[
                "textures/a/Checker.png -> also PBR/textures/a/Checker.dds",
                "textures/a/Checker.png -> also Vanilla/textures/a/Checker.dds",
            ],
        ),
    ] {
        let rows: String = rows.iter().map(|r| format!("  {r}\n")).collect();
        let list = |e: &str| {
            let list = e.split_once("\n\nFailed validation (").expect(e).1;
            let (n, list) = list.split_once("):\n").unwrap();
            assert_eq!(n, rows.lines().count().to_string(), "{e}");
            list.split_once("\ndone: ").unwrap().0.to_string()
        };
        let (exit, e) = run(
            input,
            "written",
            &["--validate", "--on-existing", "overwrite"],
        );
        assert_eq!(exit, 4, "{e}");
        assert_eq!(list(&e), rows, "{e}");
        // An unchecked output is checked in place on the next run.
        let kept = format!("kept-{}", input.len());
        let (exit, e) = run(input, &kept, &[]);
        assert_eq!(exit, 0, "{e}");
        let (exit, e) = run(input, &kept, &["--validate"]);
        assert_eq!(exit, 4, "{e}");
        let n = rows.lines().count();
        assert!(
            e.contains(&format!("{n} checked in place ({n} failed)")),
            "{e}"
        );
        assert_eq!(list(&e), rows, "{e}");
    }
}

/// An id without a folder would also name every set whose id ends in it.
#[test]
fn a_root_level_set_id_names_one_set() {
    let d = tempfile::tempdir().unwrap();
    for f in ["iron", "armor/iron"] {
        png(d.path(), &format!("mod/{f}.png"), [120, 90, 60]);
    }
    let e = said(d.path(), &CONVERT, 0);
    let rows: Vec<&str> = e
        .lines()
        .skip_while(|l| !l.starts_with("warning SHADER-MISSING-MAP (2): "))
        .skip(1)
        .take(2)
        .map(|l| l.trim().split(':').next().unwrap())
        .collect();
    assert_eq!(rows, ["armor/iron", "/iron"], "{e}");
    for id in rows {
        let set = format!("set:{id}.shader=parallax");
        let e = said(d.path(), &[&CONVERT[..], &["--set", &set]].concat(), 0);
        assert!(
            e.starts_with("mod: 2 files, 2 sets (1 default, 1 parallax)\n"),
            "{id}\n{e}"
        );
        assert!(!e.contains("SET-EDIT-STALE"), "{e}");
        assert!(
            !e.contains(&format!("  {id}: the default shader")),
            "{id}\n{e}"
        );
    }
}

/// With a config above the input folder a `[files]` key is no name below that folder, so the key is shown too.
#[test]
fn a_file_beside_advice_about_files_entries_has_its_key() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "Mod/textures/a/odd_bump.png", [90; 3]);
    write(d.path(), "Mod/sdc.toml", b"schema_version = 1\n");
    let args = [
        &["convert", "Mod/textures", "-o", "out", "--config"],
        &["Mod/sdc.toml"][..],
        &HIGH,
    ]
    .concat();
    let e = said(d.path(), &args, 1);
    let row = "  a/odd_bump.png ([files] key: textures/a/odd_bump.png): ";
    assert_eq!(e.matches(row).count(), 2, "{e}");
    let key = e
        .split_once("[files] key: ")
        .and_then(|(_, r)| r.split_once(')'))
        .unwrap()
        .0;
    let entry = format!("[files.\"{key}\"]\nsubtype = \"generic_data\"\n");
    write(d.path(), "Mod/sdc.toml", entry.as_bytes());
    let e = said(d.path(), &args, 0);
    assert!(e.contains("done: 1 converted"), "{e}");
    assert!(!e.contains("matches no file"), "{e}");
    // The usual place: the key is the name.
    std::fs::remove_file(d.path().join("Mod/sdc.toml")).unwrap();
    let e = said(
        d.path(),
        &[&["convert", "Mod", "-o", "out2"], &HIGH[..]].concat(),
        1,
    );
    assert!(!e.contains("key: "), "{e}");
}

/// A packed map and a derived `_m` take their settings from a key of their own name, not from their first source's.
#[test]
fn a_packed_or_derived_output_beside_advice_has_its_own_key() {
    for (output, also) in [
        ("iron_rmaos", ""),
        ("iron_m", "[export]\nalso = [\"cm\"]\n"),
    ] {
        for input in ["mod/textures", "mod"] {
            let d = tempfile::tempdir().unwrap();
            pbr_set(d.path(), "mod/textures/pbr/a/iron");
            let set = |key: &str, threshold: u8| {
                let entry = format!("{also}[files.\"{key}\"]\nalpha.threshold = {threshold}\n");
                write(d.path(), "mod/sdc.toml", entry.as_bytes());
            };
            set(&format!("textures/pbr/a/{output}"), 0);
            let args = [
                &["convert", input, "-o", "out", "--config", "mod/sdc.toml"],
                &HIGH[..],
            ]
            .concat();
            let e = said(d.path(), &args, 1);
            assert!(e.contains("error CFG-INVALID (1): "), "{e}");
            let keys: Vec<&str> = (e.split("([files] key: ").skip(1))
                .filter_map(|r| Some(r.split_once(')')?.0))
                .collect();
            assert_eq!(keys, [format!("textures/pbr/a/{output}")], "{e}");
            set(keys[0], 100);
            let e = said(d.path(), &args, 0);
            assert!(!e.contains("matches no file"), "{e}");
        }
    }
}

/// The `_m` is named after the albedo's new name, though the file on disk has another. Its folder is the file's.
#[test]
fn a_derived_output_of_an_aliased_albedo_has_its_own_key() {
    let d = tempfile::tempdir().unwrap();
    pbr_set(d.path(), "mod/textures/pbr/a/Iron");
    let at = |f: &str| d.path().join("mod/textures/pbr/a").join(f);
    std::fs::rename(at("Iron.png"), at("source.png")).unwrap();
    let set = |key: &str, threshold: u8| {
        let toml = format!(
            "[export]\nalso = [\"cm\"]\n[inputs.\"textures/pbr/a/source.png\"]\nas = \"textures/pbr/a/Iron.png\"\n[files.\"{key}\"]\nalpha.threshold = {threshold}\n"
        );
        write(d.path(), "mod/sdc.toml", toml.as_bytes());
    };
    set("textures/pbr/a/iron_m", 0);
    let e = said(d.path(), &CONVERT, 1);
    assert!(e.contains("error CFG-INVALID (1): "), "{e}");
    let key = e.split_once("([files] key: ").expect(&e).1;
    let key = key.split_once(')').unwrap().0;
    assert_eq!(key.to_lowercase(), "textures/pbr/a/iron_m", "{e}");
    assert!(!e.contains("matches no file"), "{e}");
    set(key, 100);
    let e = said(d.path(), &CONVERT, 0);
    assert!(!e.contains("matches no file"), "{e}");
}

#[test]
fn a_refusal_that_allow_cannot_lift_does_not_advise_it() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "mod/textures/a/wall.png", [120, 90, 240]);
    const UNAVAILABLE: &str = "CFG-UNAVAILABLE blocked by CFG-UNAVAILABLE";
    let lift = "; acknowledge with --allow <code> or change the setting";
    for (sets, code, blocked, lifted) in [
        (
            &["subtype=skin_wet", "format=bc4"][..],
            "FMT-CS-SKIN-LOADER",
            "FMT-BC5-NORMAL blocked by FMT-BC5-NORMAL, FMT-CS-SKIN-LOADER",
            false,
        ),
        (
            &["file:**/wall.png.subtype=hdr_sky"],
            "CFG-UNAVAILABLE",
            UNAVAILABLE,
            false,
        ),
        (
            &["file:**/wall.png.subtype=pbr_albedo"],
            "CFG-UNAVAILABLE",
            UNAVAILABLE,
            true,
        ),
    ] {
        let target = if code == "CFG-UNAVAILABLE" {
            "vanilla"
        } else {
            "cs"
        };
        let mut args = [&CONVERT[..], &["--target", target]].concat();
        args.extend(sets.iter().flat_map(|s| ["--set", s]));
        let e = said(d.path(), &args, 1);
        let end = if lifted { lift } else { "; change the setting" };
        let row = format!("  textures/a/wall.png: {blocked}{end}\n");
        assert!(e.contains(&row), "{sets:?}\n{e}");
        args.extend(["--allow", code]);
        said(d.path(), &args, i32::from(!lifted));
        // The line per file keeps the event's text.
        args.truncate(args.len() - 2);
        args.push("--verbose");
        let e = said(d.path(), &args, 1);
        let line = format!("wall.png: {blocked}{lift}\n");
        assert!(e.contains(&line), "{e}");
    }
}

/// Each case is one the sentence has to hold for: an accepted guess, a filter set by another key than `mips.filter`,
/// and a setting that the output's own entry can't bring back.
#[test]
fn fix_sentences_hold_where_the_engine_says_the_code() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "guess/wall_i.png", [90; 3]);
    write(
        d.path(),
        "leaf/sdc.toml",
        b"[defaults]\nmips = { alpha_filter = { cutout = \"mitchell\" } }\n",
    );
    image::RgbaImage::from_fn(16, 16, |x, _| {
        image::Rgba([90, 120, 60, if x < 8 { 0 } else { 255 }])
    })
    .save(d.path().join("leaf/leaf.png"))
    .unwrap();
    std::fs::create_dir(d.path().join("hair")).unwrap();
    image::Rgba32FImage::from_pixel(64, 64, image::Rgba([0.5, 0.5, 0.8, 0.5]))
        .save(d.path().join("hair/x_n.exr"))
        .unwrap();
    for (folder, args, says) in [
        (
            "guess",
            &["--allow", "SUG-LOW-CONFIDENCE"][..],
            "warning SUG-LOW-CONFIDENCE (1): Set subtype or alpha.policy in sdc.toml or with --set; --accept-suggestions high takes the sure suggestions",
        ),
        (
            "leaf",
            &["--set", "alpha.policy=cutout", "--set", "subtype=diffuse"],
            "info CFG-FILTER-IGNORED (1): The mip filter can't be used on this texture, so it uses box - nothing to do",
        ),
        (
            "hair",
            &[
                "--set",
                "file:**/x_n.exr.subtype=hair_normal_flow",
                "--set",
                "file:**/x_n.exr.alpha.exr_straight=false",
            ],
            "info CFG-INHERIT-DROPPED (1): A setting can't be used for this output, so it was left out - nothing to do",
        ),
    ] {
        let e = said(
            d.path(),
            &[&["convert", folder, "-o", "out"], args].concat(),
            0,
        );
        assert!(e.lines().any(|l| l == says), "{folder}\n{e}");
    }
}

/// `SDC_TEST_CANCEL_ON` cancels right before the named file loads, when the first one is planned already. A file that is
/// not planned yet has no output to name: the last one never is, and whether the second is depends on the threads.
#[test]
fn cancelled_files_are_listed_and_counted_once() {
    let d = tempfile::tempdir().unwrap();
    for f in ["a", "b", "c"] {
        png(d.path(), &format!("mod/textures/{f}.png"), [90; 3]);
    }
    for (extra, totals) in [
        (
            &["--dry-run"][..],
            "plan: 0 ready, 0 skipped (0 on purpose), 0 failed, 3 cancelled\n",
        ),
        (
            &[],
            "done: 0 converted, 0 up to date, 0 skipped (0 on purpose), 0 failed, validation off, 3 cancelled\n",
        ),
    ] {
        let o = sdc()
            .current_dir(d.path())
            .env("SDC_TEST_CANCEL_ON", "c.png")
            .args(CONVERT)
            .args(["--jobs", "1"])
            .args(extra)
            .output()
            .unwrap();
        let e = text(&o.stderr);
        assert_eq!(code(&o), 1, "{e}");
        let list = rows(&e, "Cancelled");
        assert_eq!(list.len(), 3, "{e}");
        assert_eq!(list[0], "  textures/a.png -> textures/a.dds", "{e}");
        let b = ["  textures/b.png", "  textures/b.png -> textures/b.dds"];
        assert!(b.contains(&list[1]), "{e}");
        assert_eq!(list[2], "  textures/c.png", "{e}");
        assert!(e.ends_with(&format!("\n\n{totals}{MORE}{CONVERT_NOTICE}")), "{e}");
    }
}

/// The Vanilla file is a copy of the PBR one, so it is no job of the run that counts.
#[test]
fn a_dry_run_counts_the_copies_of_an_also_export() {
    let d = tempfile::tempdir().unwrap();
    let mug = "mod/textures/terrain/clutter/mug_n.png";
    png(d.path(), mug, [128, 128, 255]);
    write(
        d.path(),
        "mod/sdc.toml",
        b"[export]\nalso = [\"vanilla\"]\n",
    );
    said(d.path(), &CONVERT, 0);
    let e = said(d.path(), &[&CONVERT[..], &["--dry-run"]].concat(), 0);
    assert!(e.contains("\nplan: 2 ready, 0 skipped"), "{e}");
}

/// The Also export says of every file it left in its folders that it did not write it. One that a list names already
/// is not said twice; a stray one still is.
#[test]
fn a_kept_also_output_is_said_once() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "mod/textures/a/wall.png", [90; 3]);
    write(
        d.path(),
        "mod/sdc.toml",
        b"[export]\nalso = [\"vanilla\"]\n",
    );
    let foreign = "out/mod Vanilla/textures/a/Wall.dds";
    write(d.path(), foreign, b"theirs");
    write(d.path(), "out/mod PBR/textures/stray.dds", b"theirs");
    let e = said(d.path(), &CONVERT, 1);
    assert!(e.contains("Not written (1):\n"), "{e}");
    let note = "not written by this export; kept as it is";
    let notes = |e: &str| -> Vec<String> {
        e.lines()
            .filter_map(|l| l.strip_suffix(note))
            .map(str::to_string)
            .collect()
    };
    let stray = "mod PBR/textures/stray.dds: ".to_string();
    let wall = "mod Vanilla/textures/a/Wall.dds: ".to_string();
    assert_eq!(notes(&e), std::slice::from_ref(&stray), "{e}");
    let e = said(d.path(), &[&CONVERT[..], &["--verbose"]].concat(), 1);
    assert_eq!(notes(&e), [stray.clone(), wall], "{e}");
    let e = said(
        d.path(),
        &[&CONVERT[..], &["--on-existing", "skip"]].concat(),
        0,
    );
    assert!(e.contains("Left out (2):\n"), "{e}");
    assert_eq!(notes(&e), [stray], "{e}");
}

/// The Also location is relative (`-o out`), and the project has a folder that spells the PBR folder's own path, so
/// the key of its texture starts with it: written, up to date and kept files get no note, a stray file does.
#[test]
fn a_relative_also_location_notes_only_the_stray_file() {
    let d = tempfile::tempdir().unwrap();
    png(
        d.path(),
        "src/textures/armor/out/armor PBR/iron.png",
        [90; 3],
    );
    write(
        d.path(),
        "src/textures/armor/sdc.toml",
        b"[export]\nalso = [\"vanilla\"]\n",
    );
    write(d.path(), "out/armor PBR/iron.dds", b"theirs");
    let note = "not written by this export; kept as it is";
    let convert = [
        "convert",
        "src/textures/armor",
        "--recursive",
        "--accept-suggestions",
        "high",
        "-o",
        "out",
        "--verbose",
    ];
    for more in [&[][..], &[], &["--on-existing", "skip"]] {
        let e = said(d.path(), &[&convert[..], more].concat(), 0);
        let notes: Vec<_> = (e.lines()).filter_map(|l| l.strip_suffix(note)).collect();
        assert_eq!(notes, ["armor PBR/iron.dds: "], "{more:?}\n{e}");
    }
}
/// A row that names no output, or that `and N more` stands for, does not say that a file was kept.
#[test]
fn a_kept_also_output_no_row_shows_keeps_its_note() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "mod/textures/a/odd_bump.png", [90; 3]);
    for i in 0..22 {
        png(d.path(), &format!("mod/textures/a/wall{i:02}.png"), [90; 3]);
        let foreign = format!("out/mod Vanilla/textures/a/wall{i:02}.dds");
        write(d.path(), &foreign, b"theirs");
    }
    write(
        d.path(),
        "mod/sdc.toml",
        b"[export]\nalso = [\"vanilla\"]\n",
    );
    write(d.path(), "out/mod PBR/textures/a/odd_bump.dds", b"theirs");
    let e = said(d.path(), &CONVERT, 1);
    assert!(e.contains("\n    textures/a/odd_bump.png\n"), "{e}");
    assert!(
        e.contains("Not written (22):\n") && e.contains("and 2 more\n"),
        "{e}"
    );
    let note = ": not written by this export; kept as it is";
    let notes: Vec<&str> = e.lines().filter_map(|l| l.strip_suffix(note)).collect();
    let want = [
        "mod PBR/textures/a/odd_bump.dds",
        "mod Vanilla/textures/a/wall20.dds",
        "mod Vanilla/textures/a/wall21.dds",
    ];
    assert_eq!(notes, want, "{e}");
}

/// The PBR folder can be named like the input's own folder. A file left out has no output to show, and its own name is
/// not the kept file's.
#[test]
fn a_kept_also_output_named_like_an_input_keeps_its_note() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "mod/textures/a/old.dds", b"no dds");
    let names = b"[export]\nalso = [\"vanilla\"]\n[export.names]\npbr = \"textures\"\n";
    write(d.path(), "mod/sdc.toml", names);
    write(d.path(), "out/textures/a/old.dds", b"theirs");
    let e = said(d.path(), &CONVERT, 0);
    assert!(
        rows(&e, "Left out")[0].starts_with("  textures/a/old.dds: "),
        "{e}"
    );
    let note = "textures/a/old.dds: not written by this export; kept as it is";
    assert_eq!(e.lines().filter(|l| *l == note).count(), 1, "{e}");
}

/// One worker: the maps are loaded before the last file is, and the packed output is put together after it.
#[test]
fn a_cancelled_packed_output_is_in_one_list() {
    for (out, exit, list) in [("out", 1, "Cancelled"), ("outfile", 3, "Not run")] {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "outfile", b"x");
        for f in ["iron_roughness", "iron_ao", "x", "zz_hook"] {
            png(d.path(), &format!("mod/textures/a/{f}.png"), [90; 3]);
        }
        let o = sdc()
            .current_dir(d.path())
            .env("SDC_TEST_CANCEL_ON", "zz_hook.png")
            .args(&CONVERT[..6])
            .args([out, "--jobs", "1"])
            .output()
            .unwrap();
        let e = text(&o.stderr);
        assert_eq!(code(&o), exit, "{e}");
        let row = "  textures/a/iron_roughness.png -> textures/a/iron_rmaos.dds";
        assert!(rows(&e, list).contains(&row), "{e}");
        assert_eq!(e.matches("iron_rmaos.dds").count(), 1, "{e}");
        assert!(!e.contains("Packed maps not made"), "{e}");
    }
}

/// The file already packed has a job of its own for the output the recipe was to make. That it did not run says nothing
/// about the recipe, which failed because of its source.
#[test]
fn a_failed_recipe_is_listed_beside_a_stopped_prepacked_file() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "outfile", b"x");
    pbr_set(d.path(), "mod/textures/pbr/a/iron");
    write(d.path(), "mod/textures/pbr/a/iron_ao.png", b"no image");
    png(d.path(), "mod/textures/pbr/a/iron_rmaos.png", [128, 0, 200]);
    let e = said(d.path(), &[&CONVERT[..6], &["outfile"]].concat(), 3);
    let own = "  textures/pbr/a/iron_rmaos.png -> textures/pbr/a/iron_rmaos.dds";
    assert!(rows(&e, "Not run").contains(&own), "{e}");
    let recipe = "  textures/pbr/a/iron_rmaos.dds: source iron_ao.png could not be read";
    assert_eq!(rows(&e, "Packed maps not made"), [recipe], "{e}");
}

#[test]
fn notices_stay_with_verbose() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "mod/textures/a/wall.png", [90; 3]);
    write(
        d.path(),
        "mod/sdc.toml",
        b"[files.\"*_n.png\"]\nformat = \"bc7\"\n",
    );
    let set = ["--set", "file:**/nope*.png.format=bc7"];
    for extra in [&[][..], &["--verbose"]] {
        let e = said(d.path(), &[&CONVERT[..], &set, extra].concat(), 0);
        for want in [
            "warning: --set \"file:**/nope*.png\" matches no input file.",
            "warning: [files] \"*_n.png\" matches no file: keys are exact paths.",
            "info CFG-FILE-UNMATCHED [files] entry '*_n.png' matches no file",
        ] {
            let n = e.lines().filter(|l| l.starts_with(want)).count();
            assert_eq!(n, 1, "{extra:?} {want}\n{e}");
        }
        // The event can name the key of an output that could not be planned, so it is no problem of its own.
        assert_eq!(e.matches("CFG-FILE-UNMATCHED").count(), 1, "{e}");
    }
}

#[test]
fn files_left_out_on_purpose_are_listed() {
    let d = tempfile::tempdir().unwrap();
    let raws = ["roughness", "metallic", "ao", "specular", "height"];
    png(d.path(), "mod/textures/pbr/a/iron.png", [120, 90, 60]);
    png(d.path(), "mod/textures/pbr/a/iron_n.png", [128, 128, 255]);
    for raw in raws {
        png(
            d.path(),
            &format!("mod/textures/pbr/a/iron_{raw}.png"),
            [100; 3],
        );
    }
    let off = ["--set", "packing.enabled=false"];
    let e = said(d.path(), &[&CONVERT[..], &off].concat(), 0);
    let list = e.split_once("\n\nLeft out (5):\n").expect(&e).1;
    let list = list.split_once("\n\n").unwrap().0;
    for raw in raws {
        assert!(
            list.contains(&format!("  textures/pbr/a/iron_{raw}.png")),
            "{raw}\n{e}"
        );
    }

    png(d.path(), "plain/textures/a/wall.png", [90; 3]);
    let args = [&["convert", "plain", "-o", "kept"], &HIGH[..]].concat();
    said(d.path(), &args, 0);
    let e = said(
        d.path(),
        &[&args[..], &["--on-existing", "skip"]].concat(),
        0,
    );
    assert!(
        e.contains(
            "\n\nLeft out (1):\n  textures/a/wall.png -> textures/a/wall.dds: output exists (--on-existing skip)\n\ndone: "
        ),
        "{e}"
    );
}

#[test]
fn file_names_are_cut_only_below_the_one_input_folder() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "mod/textures/a/odd_bump.png", [90; 3]);
    png(d.path(), "more/b/odd_bump.png", [90; 3]);
    let row = |cwd: &str, inputs: &[&str]| {
        let args = [&["convert"], inputs, &["-o", "out"], &HIGH[..]].concat();
        let e = said(&d.path().join(cwd), &args, 1);
        let list = e.split_once("\n\nNot converted (").expect(&e).1;
        let list = list.split_once("\n\n").unwrap().0;
        list.lines()
            .filter_map(|l| l.split_whitespace().next())
            .filter(|w| w.contains(".png"))
            .map(|w| w.trim_end_matches(':').to_string())
            .collect::<Vec<_>>()
    };
    let long = ["textures/a/odd_bump.png"];
    assert_eq!(row("mod", &["."]), long);
    assert_eq!(row("", &["mod"]), long);
    assert_eq!(row("", &["mod/"]), long);
    if cfg!(windows) {
        assert_eq!(row("", &["mod\\"]), long);
        assert_eq!(row("", &["mod\\textures"]), ["a/odd_bump.png"]);
    }
    assert_eq!(row("", &["mod/textures"]), ["a/odd_bump.png"]);
    // A file named on the command line has no folder to be cut from.
    let file = "mod/textures/a/odd_bump.png";
    assert_eq!(row("", &[file]), [file]);
    assert_eq!(row("", &["mod", "more"]), [file, "more/b/odd_bump.png"]);
    let args = [&["convert", "mod", "more", "-o", "out"], &HIGH[..]].concat();
    let e = said(d.path(), &args, 1);
    assert!(
        e.starts_with("2 inputs: 2 files, 2 sets (2 default)\n"),
        "{e}"
    );
}

const ALSO: &[u8] = b"[export]\nalso = [\"vanilla\", \"cm\"]\n";

/// The lines of a `--json` run.
fn json_lines(o: &Output) -> Vec<serde_json::Value> {
    text(&o.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// The rows of the list `title`, whose own count must be theirs.
fn rows<'a>(e: &'a str, title: &str) -> Vec<&'a str> {
    let list = e.split_once(&format!("\n\n{title} (")).expect(e).1;
    let (n, list) = list.split_once("):\n").unwrap();
    let rows: Vec<&str> = list.split_once("\n\n").unwrap().0.lines().collect();
    assert_eq!(n, rows.len().to_string(), "{e}");
    rows
}

#[test]
fn also_export_prints_one_summary() {
    let d = tempfile::tempdir().unwrap();
    pbr_set(d.path(), "mod/textures/pbr/a/iron");
    let mug = "mod/textures/terrain/clutter/mug_n.png";
    png(d.path(), mug, [128, 128, 255]);
    write(d.path(), "mod/sdc.toml", ALSO);
    let e = said(d.path(), &CONVERT, 0);
    let first = e.lines().find(|l| l.starts_with("mod: ")).unwrap();
    assert!(first.contains("(1 default, 1 pbr)"), "{e}");
    let json = [&CONVERT[..6], &["out-json", "--json"]].concat();
    let events = json_lines(&run(d.path(), &json));
    let each: Vec<u64> = events
        .iter()
        .filter(|v| v["kind"] == "batch_done")
        .map(|v| v["converted"].as_u64().unwrap())
        .collect();
    assert_eq!(each.len(), 3, "{each:?}");
    assert!(each.iter().all(|n| *n > 0), "{each:?}");
    let done = format!(
        "copied: 1 vanilla file from the PBR folder\ndone: {} converted, 0 up to date, ",
        each.iter().sum::<u64>()
    );
    assert!(e.contains(&done), "{e}");
    assert_eq!(e.matches("done: ").count(), 1, "{e}");
    let e = said(d.path(), &[&CONVERT[..], &["--dry-run"]].concat(), 0);
    assert!(
        e.contains("\nwould copy: 1 vanilla file from the PBR folder\nplan: "),
        "{e}"
    );
    assert!(!e.contains("copied: "), "{e}");
    let e = said(d.path(), &CONVERT, 0);
    assert!(e.contains("\nNothing to do: "), "{e}");
    assert!(!e.contains("copied: "), "{e}");
    std::fs::remove_file(
        d.path()
            .join("out/mod Vanilla/textures/terrain/clutter/mug_n.dds"),
    )
    .unwrap();
    let e = said(d.path(), &CONVERT, 0);
    assert!(
        e.contains("\ncopied: 1 vanilla file from the PBR folder\ndone: 0 converted, "),
        "{e}"
    );
    assert!(!e.contains("Nothing to do"), "{e}");
}

/// The Vanilla and CM folders can lack a set that no list of files names.
#[test]
fn an_also_export_names_the_sets_a_folder_lacks() {
    let d = tempfile::tempdir().unwrap();
    for set in ["a/iron", "a/steel", "a/gold"] {
        pbr_set(d.path(), &format!("mod/textures/pbr/{set}"));
    }
    write(d.path(), "mod/textures/pbr/a/gold_ao.png", b"no image");
    let skip = [ALSO, b"skip = [\"textures/pbr/a/steel\"]\n"].concat();
    write(d.path(), "mod/sdc.toml", &skip);
    let on_purpose = |e: &str| {
        assert_eq!(
            rows(e, "Sets left out of Vanilla and CM on purpose"),
            ["  textures/pbr/a/steel: skipped (Skip vanilla/CM for this set)"],
            "{e}"
        );
        assert_eq!(e.matches("skipped (Skip vanilla/CM").count(), 1, "{e}");
    };
    let e = said(d.path(), &CONVERT, 1);
    on_purpose(&e);
    assert_eq!(
        rows(&e, "Sets not made for Vanilla or CM"),
        ["  textures/pbr/a/gold: not derived: 1 map failed in the PBR export"],
        "{e}"
    );
    std::fs::remove_dir_all(d.path().join("mod/textures/pbr/a")).unwrap();
    for set in ["a/iron", "a/steel"] {
        pbr_set(d.path(), &format!("mod/textures/pbr/{set}"));
    }
    said(d.path(), &CONVERT, 0);
    let e = said(d.path(), &CONVERT, 0);
    assert!(e.contains("done: 0 converted, "), "{e}");
    on_purpose(&e);
    assert!(!e.contains("Sets not made"), "{e}");
    assert!(!e.contains("Nothing to do"), "{e}");
}

/// The folder a file stands in for, what it holds back, and what the run says. A broken file fails in each folder that
/// plans it, so the totals and the list must agree on it.
#[test]
fn an_export_stopped_by_an_error_ends_with_one_object() {
    const VANILLA: &[u8] = b"[export]\nalso = [\"vanilla\"]\n";
    struct Case {
        folder: &'static str,
        config: &'static [u8],
        pbr: bool,
        left: &'static str,
        converted: u32,
        broken: &'static [&'static str],
        not_run: &'static [&'static str],
    }
    let vanilla = Case {
        folder: "Vanilla",
        config: ALSO,
        pbr: true,
        left: " The CM folder did not run.",
        converted: 3,
        broken: &["PBR", "Vanilla"],
        not_run: &[
            "iron.png -> textures/a/iron.dds",
            "iron_n.png -> textures/a/iron_n.dds",
        ],
    };
    for case in [
        Case {
            folder: "PBR",
            left: " The Vanilla and CM folders did not run.",
            converted: 0,
            broken: &["PBR"],
            not_run: &[
                "iron.png -> textures/pbr/a/iron.dds",
                "iron_n.png -> textures/pbr/a/iron_n.dds",
                "iron_roughness.png -> textures/pbr/a/iron_rmaos.dds",
            ],
            ..vanilla
        },
        Case {
            folder: "PBR",
            config: VANILLA,
            pbr: false,
            left: " The Vanilla folder did not run.",
            converted: 0,
            broken: &["PBR"],
            not_run: &[],
        },
        Case {
            folder: "CM",
            left: "",
            converted: 5,
            not_run: &["iron.png -> textures/a/iron_m.dds"],
            ..vanilla
        },
        Case {
            config: VANILLA,
            left: "",
            ..vanilla
        },
        // Without a PBR set there is no CM folder to make.
        Case {
            pbr: false,
            left: "",
            converted: 0,
            not_run: &[],
            ..vanilla
        },
        vanilla,
    ] {
        let folder = case.folder;
        let phase = if folder == "PBR" {
            "Pbr"
        } else if folder == "CM" {
            "Cm"
        } else {
            folder
        };
        for verbose in [false, true] {
            let d = tempfile::tempdir().unwrap();
            if case.pbr {
                pbr_set(d.path(), "mod/textures/pbr/a/iron");
            }
            write(d.path(), "mod/textures/b/bad.png", b"no image");
            write(d.path(), "mod/sdc.toml", case.config);
            write(d.path(), &format!("out/mod {folder}"), b"a file");
            let extra: &[&str] = if verbose {
                &["--json", "--verbose"]
            } else {
                &["--json"]
            };
            let o = run(d.path(), &[&CONVERT[..], extra].concat());
            let e = text(&o.stderr);
            assert_eq!(code(&o), 3, "{e}");
            let lines = json_lines(&o);
            let (last, events) = lines.split_last().unwrap();
            assert_eq!(last["kind"], "error", "{last}");
            assert_eq!(last["exit_code"], 3, "{last}");
            assert!(events.iter().all(|v| v["kind"] != "error"), "{events:?}");
            let event = events.last().unwrap();
            assert_eq!(event["code"], "ALSO-PHASE-FAILED", "{event}");
            assert_eq!(last["message"], event["message"]);
            let message = last["message"].as_str().unwrap();
            assert!(
                message.starts_with(&format!("{phase} phase failed: output root ")),
                "{message}"
            );
            assert!(!e.contains("\nsdc: "), "{e}");
            let message = message.replacen(phase, folder, 1);
            if verbose {
                let line = format!("error ALSO-PHASE-FAILED {message}");
                assert_eq!(e.lines().filter(|l| *l == line).count(), 1, "{e}");
                assert!(!e.contains("Stopped: "), "{e}");
                continue;
            }
            assert!(e.contains(&format!("\n  {message}\n")), "{e}");
            let stopped = format!(
                "\nStopped: an error ended the export in the {folder} folder.{} Totals are partial.\ndone: {} converted, 0 up to date, ",
                case.left, case.converted
            );
            assert!(e.contains(&stopped), "{e}");
            let n = case.broken.len();
            assert!(e.contains(&format!(" on purpose), {n} failed, ")), "{e}");
            let source = "mod/textures/b/bad.png".replace('/', MAIN_SEPARATOR_STR);
            let reason =
                format!("Load: {source}: Format error decoding Png: Invalid PNG signature.");
            let row = |f: &str| format!("textures/b/bad.png -> mod {f}/textures/b/bad.dds");
            let failed = match case.broken {
                [f] => format!("Failed (1):\n  {}: {reason}\n\n", row(f)),
                many => {
                    let rows: String = many.iter().map(|f| format!("    {}\n", row(f))).collect();
                    format!("Failed ({n}):\n  {reason}\n{rows}\n")
                }
            };
            assert!(e.contains(&failed), "{failed}\n{e}");
            if case.not_run.is_empty() {
                assert!(!e.contains("Not run ("), "{e}");
            } else {
                let want: Vec<String> = (case.not_run.iter())
                    .map(|r| {
                        format!(
                            "  textures/pbr/a/{}",
                            r.replace("-> ", &format!("-> mod {folder}/"))
                        )
                    })
                    .collect();
                assert_eq!(rows(&e, "Not run"), want, "{e}");
            }
            assert!(!e.contains("Nothing to do"), "{e}");
        }
    }
}

/// The export is refused for its target only once the PBR folder is planned.
#[test]
fn an_export_refused_after_its_plan_names_every_file() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "mod/textures/a/wall.png", [90; 3]);
    write(d.path(), "mod/textures/a/bad.png", b"no image");
    write(d.path(), "mod/sdc.toml", ALSO);
    let args = [&CONVERT[..], &["--target", "vanilla", "--json"]].concat();
    let o = run(d.path(), &args);
    let e = text(&o.stderr);
    assert_eq!(code(&o), 2, "{e}");
    let failed = rows(&e, "Failed");
    assert_eq!(failed.len(), 1, "{e}");
    let row = "  textures/a/bad.png -> mod PBR/textures/a/bad.dds: Load: ";
    assert!(failed[0].starts_with(row), "{e}");
    assert_eq!(
        rows(&e, "Not run"),
        ["  textures/a/wall.png -> mod PBR/textures/a/wall.dds"],
        "{e}"
    );
    assert!(!e.contains("done: "), "{e}");
    let lines = json_lines(&o);
    let (last, events) = lines.split_last().unwrap();
    assert_eq!(last["exit_code"], 2, "{last}");
    assert!(events.iter().all(|v| v["kind"] != "error"), "{events:?}");
    let error = format!("\n\nsdc: {}\n", last["message"].as_str().unwrap());
    assert!(e.ends_with(&error), "{e}");
    let e = said(d.path(), &[&args[..], &["--verbose"]].concat(), 2);
    assert!(!e.contains("Not run"), "{e}");
}

/// The CM diffuse and the CM `_m` are both made from the colour map first.
#[test]
fn cancelled_outputs_of_one_input_are_told_apart() {
    let d = tempfile::tempdir().unwrap();
    pbr_set(d.path(), "mod/textures/pbr/a/iron");
    let keep = [ALSO, b"[export.legacy]\nkeep_metal_brightness = true\n"].concat();
    write(d.path(), "mod/sdc.toml", &keep);
    let o = sdc()
        .current_dir(d.path())
        .env("SDC_TEST_CANCEL_ON", "iron_m.dds")
        .args(CONVERT)
        .arg("--json")
        .output()
        .unwrap();
    let e = text(&o.stderr);
    assert_eq!(code(&o), 1, "{e}");
    let row = |f: &str| format!("  textures/pbr/a/iron.png -> mod CM/textures/a/{f}.dds");
    assert_eq!(rows(&e, "Cancelled"), [row("iron"), row("iron_m")], "{e}");
    assert!(e.contains(", 2 cancelled\n"), "{e}");
    let lines = json_lines(&o);
    let input = "mod/textures/pbr/a/iron.png";
    assert_eq!(
        lines.last().unwrap()["cancelled"],
        serde_json::json!([input, input])
    );
}

/// A set without a colour map gets its other files, so no list of files names what the folder lacks.
#[test]
fn a_set_without_an_albedo_is_named() {
    for (keep, folders) in [(false, &["Vanilla"][..]), (true, &["CM", "Vanilla"])] {
        let d = tempfile::tempdir().unwrap();
        pbr_set(d.path(), "mod/textures/pbr/a/iron");
        std::fs::remove_file(d.path().join("mod/textures/pbr/a/iron.png")).unwrap();
        let legacy = format!("[export.legacy]\nkeep_metal_brightness = {keep}\n");
        write(
            d.path(),
            "mod/sdc.toml",
            &[ALSO, legacy.as_bytes()].concat(),
        );
        for _ in 0..2 {
            let e = said(d.path(), &CONVERT, 0);
            let want: Vec<String> = folders
                .iter()
                .map(|f| {
                    format!("  textures/pbr/a/iron: no albedo, so the {f} folder has no diffuse")
                })
                .collect();
            assert_eq!(rows(&e, "Sets not made for Vanilla or CM"), want, "{e}");
            assert!(!e.contains("Nothing to do"), "{e}");
        }
    }
}

/// `and N more` counts files; a folder that could not be read hides an unknown number of them.
#[test]
fn a_folder_that_cannot_be_read_is_said_beside_twenty_files() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "mod/textures/a/wall.png", [90; 3]);
    write(
        d.path(),
        "mod/sdc.toml",
        b"[export]\nalso = [\"vanilla\"]\n",
    );
    for i in 0..21 {
        write(
            d.path(),
            &format!("out/mod PBR/textures/stray{i:02}.dds"),
            b"theirs",
        );
    }
    let closed = d.path().join("out/mod PBR/closed");
    std::fs::create_dir_all(&closed).unwrap();
    let icacls = |args: &[&str]| {
        std::process::Command::new("icacls")
            .arg(&closed)
            .args(args)
            .output()
            .is_ok_and(|o| o.status.success())
    };
    let denied = icacls(&["/deny", "*S-1-1-0:(RD)"]) && closed.read_dir().is_err();
    let o = denied.then(|| run(d.path(), &CONVERT));
    icacls(&["/remove:d", "*S-1-1-0"]);
    let Some(o) = o else {
        eprintln!("skipped: the folder cannot be denied here");
        return;
    };
    let e = text(&o.stderr);
    assert_eq!(code(&o), 0, "{e}");
    let said = |what: &str| e.lines().filter(|l| l.contains(what)).count();
    assert_eq!(said("mod PBR: some files could not be listed ("), 1, "{e}");
    assert_eq!(said("stray"), 20, "{e}");
    assert_eq!(said("and 1 more"), 1, "{e}");
}

/// A set left out on purpose is a PBR set, and the plain file here is encoded for Vanilla, not copied.
#[test]
fn the_note_on_a_missing_cm_folder_is_true() {
    let d = tempfile::tempdir().unwrap();
    pbr_set(d.path(), "mod/textures/pbr/a/iron");
    png(d.path(), "mod/textures/b/wall.png", [90; 3]);
    let skip = [ALSO, b"skip = [\"textures/pbr/a/iron\"]\n"].concat();
    write(d.path(), "mod/sdc.toml", &skip);
    let e = said(d.path(), &CONVERT, 0);
    assert!(!e.contains("copied: "), "{e}");
    assert!(
        e.starts_with("no PBR sets to derive; no CM folder written\n"),
        "{e}"
    );
    assert!(!e.contains("copies only"), "{e}");
    let e = said(d.path(), &[&CONVERT[..], &["--verbose"]].concat(), 0);
    let line = "no PBR sets: Vanilla holds copies only; no CM folder written";
    assert!(e.lines().any(|l| l == line), "{e}");
}

#[test]
fn a_vanilla_record_that_cannot_be_read_lists_the_folder() {
    let d = tempfile::tempdir().unwrap();
    pbr_set(d.path(), "mod/textures/pbr/a/iron");
    let mug = "mod/textures/terrain/clutter/mug_n.png";
    png(d.path(), mug, [128, 128, 255]);
    write(d.path(), "mod/sdc.toml", ALSO);
    let record = "out/mod Vanilla/_sdc/manifest.jsonl";
    std::fs::create_dir_all(d.path().join(record)).unwrap();
    for totals in ["done: 4 converted, ", "done: 0 converted, 4 up to date, "] {
        let e = said(d.path(), &CONVERT, 3);
        let not_run = rows(&e, "Not run");
        for file in ["a/iron.dds", "a/iron_n.dds", "terrain/clutter/mug_n.dds"] {
            let output = format!("-> mod Vanilla/textures/{file}");
            assert!(
                not_run.iter().any(|r| r.ends_with(&output)),
                "{output}\n{e}"
            );
        }
        assert!(
            e.contains(&format!(
                "in the Vanilla folder. The CM folder did not run. Totals are partial.\n{totals}"
            )),
            "{e}"
        );
        assert!(!e.contains("Nothing to do"), "{e}");
    }
}

#[test]
fn a_fatal_error_names_every_file() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "in/a.png", [90; 3]);
    write(d.path(), "outfile", b"x");
    let args = [
        "convert",
        "in",
        "--recursive",
        "--set",
        "file:**/a.png.subtype=diffuse",
        "-o",
        "outfile",
    ];
    let not_run = "\n\nNot run (1):\n  a.png -> a.dds\n\nsdc: output root ";
    let e = said(d.path(), &args, 3);
    assert!(e.starts_with("in: 1 file, 1 set (1 default)\n\n"), "{e}");
    assert!(e.contains(not_run), "{e}");
    png(d.path(), "in/lonely_unknown.png", [90; 3]);
    write(d.path(), "in/bad.png", b"no image");
    let e = said(d.path(), &args, 3);
    let source = "in/bad.png".replace('/', MAIN_SEPARATOR_STR);
    let row = format!(
        "  bad.png -> bad.dds: Load: {source}: Format error decoding Png: Invalid PNG signature."
    );
    assert_eq!(rows(&e, "Failed"), [row], "{e}");
    assert_eq!(rows(&e, "Not converted").len(), 1, "{e}");
    assert!(
        rows(&e, "Not converted")[0].starts_with("  lonely_unknown.png: "),
        "{e}"
    );
    assert!(e.contains(not_run), "{e}");
    for no in ["done: ", "plan: ", "Stopped: ", "Nothing to do"] {
        assert!(!e.contains(no), "{no}\n{e}");
    }
    let o = run(d.path(), &[&args[..], &["--json"]].concat());
    let lines = json_lines(&o);
    let errors = lines.iter().filter(|v| v["kind"] == "error");
    assert_eq!(errors.count(), 1);
    assert_eq!(lines.last().unwrap()["kind"], "error");
    assert_eq!(text(&o.stderr), e);
}

#[test]
fn a_run_with_failed_files_has_no_error_object() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "mod/textures/a/wall.png", [90; 3]);
    write(d.path(), "mod/textures/a/bad.png", b"no image");
    for also in [false, true] {
        if also {
            write(d.path(), "mod/sdc.toml", ALSO);
        }
        let o = run(d.path(), &[&CONVERT[..], &["--json"]].concat());
        assert_eq!(code(&o), 1, "{}", text(&o.stderr));
        let lines = json_lines(&o);
        assert_eq!(lines.last().unwrap()["kind"], "batch_done");
        assert!(lines.iter().all(|v| v["kind"] != "error"));
    }
}

/// `inspect`'s report, on stdout, and the exit code it must have.
fn inspected(dir: &Path, args: &[&str], exit: i32) -> String {
    let o = run(dir, &[&["inspect"], args].concat());
    let (t, e) = (text(&o.stdout), text(&o.stderr));
    assert_eq!(code(&o), exit, "{args:?}\n{t}{e}");
    assert_eq!(e, INSPECT_NOTICE, "{args:?}");
    t
}

#[test]
fn inspect_prints_the_same_summary_as_a_dry_run() {
    let d = tempfile::tempdir().unwrap();
    fixture(d.path());
    // With a `textures` folder as the input, outputs and set ids are cut below different folders.
    for input in ["mod", "mod/textures"] {
        let t = inspected(d.path(), &[&[input], &HIGH[..]].concat(), 0);
        let dry = [&["convert", input, "-o", "out", "--dry-run"], &HIGH[..]].concat();
        assert_eq!(format!("{t}{CONVERT_NOTICE}"), said(d.path(), &dry, 1));
        if input == "mod" {
            let plan = "plan: 300 ready, 10 skipped (0 on purpose), 0 failed, 0 cancelled\n";
            assert_eq!(t, format!("{BODY}{plan}{MORE}"));
            assert!(t.len() < 2048, "{} bytes", t.len());
        }
    }
    assert!(!d.path().join("out").exists());
}

/// A DDS `sdc` made, without a header issue under its own name.
fn good_dds(dir: &Path) -> Vec<u8> {
    png(dir, "src/good.png", [120, 90, 60]);
    said(
        dir,
        &["convert", "src", "-o", "made", "--set", "subtype=diffuse"],
        0,
    );
    std::fs::read(dir.join("made/good.dds")).unwrap()
}

#[test]
fn inspect_counts_the_dds_files_of_a_folder() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "mix/textures/a/good.dds", &good_dds(d.path()));
    write(d.path(), "mix/textures/a/junk.dds", b"no dds");
    png(d.path(), "mix/textures/a/wall.png", [120, 90, 60]);
    let t = inspected(d.path(), &[&["mix"], &HIGH[..]].concat(), 1);
    let block = "DDS files: 2 (1 unreadable)\n  textures/a/junk.dds: cannot be read: ";
    assert!(t.starts_with(block), "{t}");
    assert_eq!(t.lines().nth(2), Some(""), "{t}");
    assert_eq!(t.matches("junk.dds").count(), 1, "{t}");
    assert!(!t.contains("good.dds"), "{t}");
    let plan = "\nplan: 1 ready, 0 skipped (0 on purpose), 0 failed, 0 cancelled\n";
    assert!(t.contains(plan), "{t}");
    let good = "mix/textures/a/good.dds";
    let t = inspected(d.path(), &[good], 0);
    assert!(t.starts_with(&format!("{good}\n  format Bc")), "{t}");
    assert!(!t.contains("DDS files"), "{t}");
}

/// The plan leaves this one out because a real map takes its place, not because it is a DDS.
#[test]
fn a_generated_dds_is_in_the_dds_report_alone() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "mix/textures/a/rock_p_generated.dds", b"no dds");
    png(d.path(), "mix/textures/a/rock_p.png", [90; 3]);
    let t = inspected(d.path(), &[&["mix"], &HIGH[..]].concat(), 1);
    assert!(t.starts_with("DDS files: 1 (1 unreadable)\n"), "{t}");
    assert_eq!(t.matches("rock_p_generated").count(), 1, "{t}");
    assert!(
        t.contains("\nplan: 1 ready, 0 skipped (0 on purpose), "),
        "{t}"
    );
}

#[test]
fn inspect_says_which_fill_of_a_helper_cannot_land() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "mod/textures/a/x.png", [120, 90, 60]);
    png(d.path(), "mod/textures/a/x_mask.png", [90; 3]);
    let entry = b"[files.\"textures/a/x_mask\"]\nhelper.role = \"opacity\"\nhelper.fills = [\"diffuse.a\", \"n.a\"]\n";
    write(d.path(), "mod/sdc.toml", entry);
    let sets = [
        "--set",
        "file:**/x.png.subtype=diffuse",
        "--set",
        "alpha.policy=blend",
    ];
    let t = inspected(d.path(), &[&["mod"], &HIGH[..], &sets].concat(), 0);
    assert!(t.starts_with("helper x_mask.png: n.a not filled: "), "{t}");
    let dry = [&CONVERT[..], &sets, &["--dry-run"]].concat();
    assert_eq!(format!("{t}{CONVERT_NOTICE}"), said(d.path(), &dry, 0));
}

/// The output of a run that says that it still works as often as it can, both streams in the order they were written. Its
/// stages wait for a line of their own (`engine::api::progress_point`).
fn merged(dir: &Path, args: &[&str]) -> String {
    let log = dir.join("merged.log");
    let f = std::fs::File::create(&log).unwrap();
    sdc()
        .current_dir(dir)
        .env("SDC_TEST_PROGRESS_MS", "0")
        .args(args)
        .stdout(f.try_clone().unwrap())
        .stderr(f)
        .status()
        .unwrap();
    std::fs::read_to_string(log).unwrap()
}

const WORKING: &str = "still working: ";

/// The lines about the work come first, then the report in one piece, which starts with `first`.
fn split_report<'a>(t: &'a str, first: &str) -> (Vec<&'a str>, &'a str) {
    let at = if t.starts_with(first) {
        0
    } else {
        let line = t.find(&format!("\n{first}"));
        line.unwrap_or_else(|| panic!("no line starts with {first:?}\n{t:.3000}")) + 1
    };
    let (before, report) = t.split_at(at);
    assert!(before.lines().all(|l| l.starts_with(WORKING)), "{before}");
    assert!(!report.contains(WORKING), "{report}");
    (before.lines().collect(), report)
}

/// A run writes the lines without a pause, so one that is stopped late has some among or after its report.
#[test]
fn no_working_line_is_in_or_after_the_report() {
    let d = tempfile::tempdir().unwrap();
    for i in 0..20 {
        pbr_set(d.path(), &format!("mod/textures/pbr/a/iron{i}"));
        pbr_set(d.path(), &format!("also/textures/pbr/a/iron{i}"));
        write(d.path(), &format!("mod/textures/junk{i}.dds"), b"no dds");
    }
    write(d.path(), "also/sdc.toml", ALSO);
    write(d.path(), "file", b"x");
    let named = "mod/textures/junk0.dds";
    let junk: Vec<String> = (0..20)
        .map(|i| format!("mod/textures/junk{i}.dds"))
        .collect();
    let junk: Vec<&str> = junk.iter().map(String::as_str).collect();
    let last = |out: &'static str| ["-o", out];
    for (args, first, end) in [
        (
            [&["convert", "mod"], &last("o")[..]].concat(),
            "mod: ",
            MORE,
        ),
        (
            [&["convert", "also"], &last("o")[..]].concat(),
            "also: ",
            MORE,
        ),
        // The error comes after the lists.
        (
            [&["convert", "mod"], &last("file")[..]].concat(),
            "mod: ",
            "",
        ),
        (vec!["inspect", "mod"], "DDS files: 20 ", MORE),
        (vec!["inspect", "mod", named], named, MORE),
        ([&["inspect"], &junk[..]].concat(), named, ""),
    ] {
        let args = [&args[..], &HIGH].concat();
        for _ in 0..3 {
            let t = merged(d.path(), &args);
            let (lines, report) = split_report(&t, first);
            assert!(!lines.is_empty(), "{args:?}\n{report}");
            let notice = if args[0] == "convert" {
                CONVERT_NOTICE
            } else {
                INSPECT_NOTICE
            };
            assert!(
                report.ends_with(&format!("{end}{notice}")),
                "{args:?}\n{report}"
            );
        }
    }
}

/// The `[files]` entry needs a plan, whose events nobody sees.
#[test]
fn inspect_reads_dds_files_and_then_plans() {
    let d = tempfile::tempdir().unwrap();
    for i in 0..3 {
        write(d.path(), &format!("dds/{i}.dds"), b"no dds");
    }
    write(
        d.path(),
        "dds/sdc.toml",
        b"[files.\"*.png\"]\nformat = \"bc7\"\n",
    );
    let t = merged(d.path(), &["inspect", "dds"]);
    let notice = "warning: [files] \"*.png\" matches no file";
    let (lines, report) = split_report(&t, notice);
    assert!(report.contains("\nDDS files: 3 (3 unreadable)\n"), "{t}");
    // Without the seconds, once each.
    let mut stages: Vec<&str> = (lines.iter())
        .map(|l| l[WORKING.len()..].rsplit_once(", ").unwrap().0)
        .collect();
    stages.dedup();
    let all = [
        "looking for files",
        "reading DDS files, 0 of 3",
        "reading DDS files, 1 of 3",
        "reading DDS files, 2 of 3",
        "planning 3 files",
    ];
    // A command can find its files before the first line.
    assert_eq!(stages, all[all.len() - stages.len().clamp(4, 5)..], "{t}");
}

#[test]
fn the_working_lines_are_on_stderr_without_verbose() {
    let d = tempfile::tempdir().unwrap();
    for i in 0..20 {
        pbr_set(d.path(), &format!("mod/textures/pbr/a/iron{i}"));
    }
    for cmd in [&["convert", "mod", "-o", "out"][..], &["inspect", "mod"]] {
        for json in [&[][..], &["--json"]] {
            let args = [cmd, &HIGH, json].concat();
            let run = |extra: &[&str]| {
                let mut c = sdc();
                c.current_dir(d.path()).env("SDC_TEST_PROGRESS_MS", "0");
                c.args(&args).args(extra).output().unwrap()
            };
            let o = run(&[]);
            assert!(!text(&o.stdout).contains(WORKING), "{args:?}");
            let e = text(&o.stderr);
            assert!(
                e.contains("still working: planning 100 files, "),
                "{args:?}"
            );
            let o = run(&["--verbose"]);
            for stream in [&o.stdout, &o.stderr] {
                assert!(!text(stream).contains(WORKING), "{args:?}");
            }
        }
    }
}

/// A folder of DDS files alone reaches no plan. Every one with a problem is a row or is in `and N more`, and one that is
/// also named on the command line has its own report instead, however it is spelled.
#[test]
fn every_dds_with_a_problem_is_listed_or_counted() {
    let d = tempfile::tempdir().unwrap();
    let good = good_dds(d.path());
    for f in ["b/good", "a_e"] {
        write(d.path(), &format!("dds/textures/{f}.dds"), &good);
    }
    let issue = "  textures/a_e.dds: header issue: 2D texture where a cubemap is expected (the game reads _e and textures\\cubemaps\\ files as cubes)\n";
    let t = inspected(d.path(), &["dds", "--recursive"], 0);
    assert_eq!(t, format!("DDS files: 2 (1 with header issues)\n{issue}\n"));
    for i in 0..22 {
        write(
            d.path(),
            &format!("dds/textures/c/junk{i:02}.dds"),
            b"no dds",
        );
    }
    let t = inspected(d.path(), &["dds", "--recursive"], 1);
    let first = "DDS files: 24 (22 unreadable, 1 with header issues)\n";
    assert!(t.starts_with(&format!("{first}{issue}")), "{t}");
    assert_eq!(t.matches(": cannot be read: ").count(), 19, "{t}");
    assert!(t.ends_with("\n  and 3 more\n\n"), "{t}");
    let named = "dds/textures/../textures/c/junk00.dds";
    let t = inspected(d.path(), &["dds", named, "--recursive"], 1);
    assert!(t.contains("junk00.dds\n  cannot be read: "), "{t}");
    assert_eq!(t.matches("junk00").count(), 1, "{t}");
    assert!(t.contains("\nDDS files: 23 (21 unreadable, 1 with"), "{t}");
}

#[test]
fn inspect_of_an_empty_folder_says_so() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("empty")).unwrap();
    let nothing = "Nothing to inspect: no images or DDS files in empty.";
    assert_eq!(
        inspected(d.path(), &["empty"], 0),
        format!("{nothing} Add --recursive to read its subfolders.\n")
    );
    assert_eq!(
        inspected(d.path(), &["empty", "--recursive"], 0),
        format!("{nothing}\n")
    );
    for i in 0..4 {
        dangling(d.path(), &format!("empty/gone{i}"));
    }
    let unread = |t: &str| {
        let list = t.split_once("Could not be read (4):\n").expect(t).1;
        let list = list.split_once("\n\n").unwrap().0;
        assert_eq!(list.lines().count(), 4, "{t}");
        for i in 0..4 {
            assert_eq!(list.matches(&format!("gone{i}: ")).count(), 1, "{t}");
        }
        assert!(!t.contains("Nothing to"), "{t}");
    };
    // Two spellings of one folder reach each entry twice.
    let whole = d.path().join("empty");
    for other in ["empty/", whole.to_str().unwrap()] {
        unread(&inspected(d.path(), &["empty", other], 0));
        unread(&said(d.path(), &["convert", "empty", other, "-o", "o"], 0));
    }
    write(d.path(), "empty/good.dds", &good_dds(d.path()));
    let t = inspected(d.path(), &["empty"], 0);
    assert!(
        t.starts_with("DDS files: 1\n\nCould not be read (4):\n"),
        "{t}"
    );
    unread(&t);
    png(d.path(), "empty/wall.png", [90; 3]);
    let t = inspected(d.path(), &[&["empty"], &HIGH[..]].concat(), 0);
    unread(&t);
    assert!(t.contains("\nplan: 1 ready, "), "{t}");
}

/// No plan runs for the text of a folder without images, but the entries that match nothing are said all the same.
#[test]
fn inspect_names_unmatched_keys_without_an_image() {
    let d = tempfile::tempdir().unwrap();
    write(
        d.path(),
        "empty/sdc.toml",
        b"[files.\"missing.png\"]\nformat = \"bc7\"\n",
    );
    write(
        d.path(),
        "dds/sdc.toml",
        b"[files.\"missing.png\"]\nformat = \"bc7\"\n",
    );
    write(d.path(), "dds/good.dds", &good_dds(d.path()));
    let line = "info CFG-FILE-UNMATCHED [files] entry 'missing.png' matches no file\n";
    let t = inspected(d.path(), &["dds"], 0);
    assert_eq!(t, format!("DDS files: 1\n\n{line}"));
    for args in [
        &["empty"][..],
        &["empty", "--verbose"],
        &["dds", "--verbose"],
    ] {
        let t = inspected(d.path(), args, 0);
        assert_eq!(t.matches(line).count(), 1, "{args:?}\n{t}");
    }
    // Its events stay as they are, so nothing says it there.
    let t = inspected(d.path(), &["dds", "--json"], 0);
    assert!(!t.contains("missing.png"), "{t}");
}

#[test]
fn inspect_names_every_file_it_cannot_plan() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "bad/textures/a/bad.png", b"no image");
    let t = inspected(d.path(), &["bad", "--recursive"], 1);
    assert_eq!(rows(&t, "Failed").len(), 1, "{t}");
    let row = "  textures/a/bad.png -> textures/a/bad.dds: Load: ";
    assert!(rows(&t, "Failed")[0].starts_with(row), "{t}");
    let plan = "\nplan: 0 ready, 0 skipped (0 on purpose), 1 failed, 0 cancelled\n";
    assert!(t.contains(plan), "{t}");
    // A setting that is refused fails the file; the exit code is for files that cannot be read.
    png(d.path(), "in/textures/a/wall.png", [90; 3]);
    png(d.path(), "in/textures/a/odd_bump.png", [90; 3]);
    let threshold = ["--set", "file:**/wall.png.alpha.threshold=0"];
    let args = [&["in"], &HIGH[..], &threshold].concat();
    let t = inspected(d.path(), &args, 0);
    let failed =
        ["  textures/a/wall.png -> textures/a/wall.dds: Resolve: resolve error: CFG-INVALID"];
    assert_eq!(rows(&t, "Failed"), failed, "{t}");
    let undecided = rows(&t, "Not converted");
    assert_eq!(undecided.len(), 1, "{t}");
    assert!(
        undecided[0].starts_with("  textures/a/odd_bump.png: "),
        "{t}"
    );
}

/// The engine's text for two writers of one file holds the whole output path.
#[test]
fn inspect_never_shows_its_temporary_folder() {
    let d = tempfile::tempdir().unwrap();
    for f in ["x.png", "x_rough.png", "x_ao.png", "x_ao.tga"] {
        png(d.path(), &format!("in/{f}"), [90; 3]);
    }
    let rule = b"[[rules]]\nmatch = { glob = \"**/x_ao.*\" }\nsubtype = \"diffuse\"\n";
    write(d.path(), "in/sdc.toml", rule);
    let t = inspected(d.path(), &["in"], 0);
    assert!(
        t.contains("two outputs map to one path (x_ao.dds is also written"),
        "{t}"
    );
    assert!(!t.contains("sdc-inspect-"), "{t}");
}

/// Note PY: green under the other packed output's name is refused with its reason, though the list's roughness lands.
#[test]
fn inspect_says_why_a_fixed_green_is_refused() {
    let d = tempfile::tempdir().unwrap();
    for (f, v) in [("x", 120), ("x_roughness", 90), ("x_ao", 200)] {
        png(d.path(), &format!("mod/textures/a/{f}.png"), [v; 3]);
    }
    let entry = b"[files.\"textures/a/x_roughness\"]\nhelper.fills = [\"rmaos.r\", \"rmaos.g\"]\n";
    write(d.path(), "mod/sdc.toml", entry);
    let skin = ["--set", "set:textures/a/x.shader=advanced_skin"];
    let t = inspected(d.path(), &[&["mod"], &HIGH[..], &skin].concat(), 0);
    let want = "helper x_roughness.png: rmaos.g not filled: the set packs _rfaos, whose G is fuzz, not metallic; use rfaos.g for fuzz, or set the packing recipe to rmaos for metallic\n";
    assert!(t.starts_with(want), "{t}");
    assert_eq!(t.matches("not filled").count(), 1, "{t}");
}

fn copy_example(name: &str, args: &[&str], alpha: Option<u8>, field: &str) {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path();
    let folder = "mod/textures/fur & $hair";
    std::fs::create_dir_all(dir.join(folder)).unwrap();
    for name in [name, "wings"] {
        let path = format!("{folder}/{name}.png");
        if let Some(a) = alpha {
            image::RgbaImage::from_fn(16, 16, |x, _| {
                image::Rgba([100, 70, 20, if x < 8 { a } else { 255 }])
            })
            .save(dir.join(path))
            .unwrap();
        } else {
            png(dir, &path, [100, 70, 20]);
        }
    }
    let base = [&["convert", "mod", "--recursive", "-o", "out"][..], args].concat();
    let msg = said(dir, &base, 1);
    assert!(msg.contains("SUG-LOW-CONFIDENCE"), "{msg}");
    let examples: Vec<_> = msg
        .lines()
        .filter_map(|l| l.trim().strip_prefix("--set "))
        .collect();
    assert_eq!(examples.len(), 1, "{msg}");
    let arg = examples[0].replace('\'', "");
    let retry = [&base[..], &["--set", &arg]].concat();
    let second = said(dir, &retry, 1);
    let out = dir.join("out/textures/fur & $hair");
    assert!(out.join(format!("{name}.dds")).is_file(), "{second}");
    assert!(!out.join("wings.dds").exists(), "{second}");
    assert_eq!(
        examples[0],
        format!(
            "file:'textures/fur & $hair/{}.png'.{field}",
            name.replace('=', "[=]")
        )
    );
}

#[test]
fn copy_hint_for_type() {
    copy_example("feathers=white", &[], None, "subtype=diffuse");
}

#[test]
fn copy_hint_for_alpha() {
    for (alpha, policy) in [(0, "cutout"), (109, "blend")] {
        copy_example(
            "feathers",
            &["--accept-suggestions", "high"],
            Some(alpha),
            &format!("alpha.policy={policy}"),
        );
    }
}

#[test]
fn copy_hint_uses_the_filled_alpha() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "mod/textures/coat.png", [70, 110, 200]);
    image::GrayImage::from_fn(8, 8, |x, _| image::Luma([(x * 32) as u8]))
        .save(d.path().join("mod/textures/coat_opacity.png"))
        .unwrap();
    let msg = said(d.path(), &CONVERT, 1);
    assert!(msg.contains("proposed Blend"), "{msg}");
    assert!(
        msg.contains("--set file:'textures/coat.png'.alpha.policy=blend"),
        "{msg}"
    );
}

#[test]
fn copy_hint_omits_unavailable_and_missing_types() {
    for name in ["coat_rmaos", "coat_zork"] {
        let d = tempfile::tempdir().unwrap();
        png(d.path(), &format!("mod/{name}.png"), [70, 110, 200]);
        let msg = said(
            d.path(),
            &["convert", "mod", "--target", "vanilla", "-o", "out"],
            1,
        );
        assert!(msg.contains("blocking SUG-LOW-CONFIDENCE"), "{msg}");
        assert!(!msg.contains("--set file:'"), "{msg}");
    }
}

#[test]
fn copy_hint_uses_the_first_type_available_on_vanilla() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "mod/iron_coat.png", [70, 110, 200]);
    let msg = said(
        d.path(),
        &["convert", "mod", "--target", "vanilla", "-o", "out"],
        1,
    );
    assert!(
        msg.contains("--set file:'iron_coat.png'.subtype=subsurface_tint"),
        "{msg}"
    );
}

#[test]
fn copy_hint_names_the_file_it_can_help() {
    let d = tempfile::tempdir().unwrap();
    for name in ["a_zork", "b"] {
        png(d.path(), &format!("mod/{name}.png"), [70, 110, 200]);
    }
    let msg = said(d.path(), &["convert", "mod", "-o", "out"], 1);
    assert!(
        msg.contains("Example:\n    --set file:'b.png'.subtype=diffuse"),
        "{msg}"
    );
}

#[test]
fn copy_hint_for_field_prefix() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "mod/a.png", [70, 110, 200]);
    for (word, fields) in [
        ("alpha", &["alpha.policy", "alpha.threshold"][..]),
        ("alpha.po", &["alpha.policy"]),
        ("alp", &["alpha.policy"]),
        ("reen", &["reencode"]),
    ] {
        let flag = format!("file:a[=]x.png.{word}=cutout");
        let o = run(d.path(), &["convert", "mod", "--set", &flag, "--json"]);
        assert_eq!(code(&o), 2);
        let msg = text(&o.stderr);
        let obj: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
        for field in fields {
            assert!(
                msg.contains(field) && obj["message"].as_str().unwrap().contains(field),
                "{msg}"
            );
        }
    }
}

#[test]
fn copy_hint_keeps_sdc_out_of_the_mod() {
    let d = tempfile::tempdir().unwrap();
    let o = run(d.path(), &["convert", "--help"]);
    assert_eq!(code(&o), 0);
    let help = text(&o.stdout);
    let output = help
        .split_once("--output")
        .unwrap()
        .1
        .split("--jobs")
        .next()
        .unwrap();
    let words = output.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        words.contains("_sdc") && words.contains("out of the mod"),
        "{words}"
    );
}
