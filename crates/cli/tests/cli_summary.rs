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

const BODY: &str = "\
mod: 510 files, 110 sets (100 pbr, 10 default)

blocking SUG-LOW-CONFIDENCE (10): The type or alpha is not decided - set it in sdc.toml or with --set; --accept-suggestions high takes the sure suggestions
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
    assert_eq!(text(&o.stderr), format!("{BODY}{done}{MORE}"));
    assert!(o.stderr.len() < 2048, "{} bytes", o.stderr.len());
    // Again: nothing converted, and the ten files left out keep "Nothing to do" away.
    let again = said(d.path(), &CONVERT, 1);
    assert!(
        again.contains("done: 0 converted, 300 up to date, 10 skipped"),
        "{again}"
    );
    assert!(!again.contains("Nothing to do"), "{again}");
    // A dry run has the plan in place of the totals.
    let dry = said(d.path(), &[&CONVERT[..], &["--dry-run"]].concat(), 1);
    let plan = "plan: 300 ready, 10 skipped (0 on purpose), 0 failed, 0 cancelled\n";
    assert_eq!(dry, format!("{BODY}{plan}{MORE}"));
    // The line per file is one flag away.
    let v = ["--verbose", "--on-existing", "overwrite"];
    let v = said(d.path(), &[&CONVERT[..], &v].concat(), 1);
    assert_eq!(v.lines().filter(|l| l.starts_with("ok    ")).count(), 300);
    assert!(!v.contains("Add --verbose"), "{v}");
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
"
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
    assert_eq!(e, format!("{nothing}{hint}\n\n{done}{MORE}"));
    let e = said(
        d.path(),
        &["convert", "empty", "-o", "out", "--recursive"],
        0,
    );
    assert_eq!(e, format!("{nothing}\n\n{done}{MORE}"));

    pbr_set(d.path(), "mod/textures/pbr/a/iron");
    let first = said(d.path(), &CONVERT, 0);
    assert!(!first.contains("Nothing to do"), "{first}");
    let e = said(d.path(), &CONVERT, 0);
    let last = "\n\nNothing to do: every output is up to date.\ndone: 0 converted, 3 up to date, 0 skipped (0 on purpose), 0 failed, validation off, 0 cancelled\n";
    assert!(e.ends_with(&format!("{last}{MORE}")), "{e}");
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

/// Makes a junction to a folder that is gone, or says why this machine can't.
fn dangling(dir: &Path, link: &str) -> Result<(), String> {
    let target = dir.join("target");
    std::fs::create_dir_all(&target).unwrap();
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(dir.join(link.replace('/', MAIN_SEPARATOR_STR)))
        .arg(&target)
        .output();
    std::fs::remove_dir(&target).unwrap();
    match made {
        Ok(o) if o.status.success() => Ok(()),
        other => Err(format!("{other:?}")),
    }
}

#[test]
fn unreadable_entries_are_named() {
    let d = tempfile::tempdir().unwrap();
    pbr_set(d.path(), "mod/textures/pbr/a/iron");
    std::fs::create_dir(d.path().join("bare")).unwrap();
    said(d.path(), &CONVERT, 0);
    for folder in ["mod", "bare"] {
        for i in 0..4 {
            if let Err(e) = dangling(d.path(), &format!("{folder}/gone{i}")) {
                eprintln!("skipped: no junction here ({e})");
                return;
            }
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
    // An id that names nothing is said.
    let set = ["--set", "set:textures/a/iron.shader=parallax"];
    let e = said(d.path(), &[&args[..], &set].concat(), 0);
    assert!(
        e.contains("info SET-EDIT-STALE (1): A set id matches no set"),
        "{e}"
    );
}

#[test]
fn failed_validations_are_listed() {
    let d = tempfile::tempdir().unwrap();
    png(d.path(), "mod/textures/a/checker.png", [90; 3]);
    let run = |out: &str, extra: &[&str]| {
        let o = sdc()
            .current_dir(d.path())
            .env("SDC_TEST_FAIL_VALIDATION", "checker")
            .args(["convert", "mod", "-o", out])
            .args(HIGH)
            .args(extra)
            .output()
            .unwrap();
        (code(&o), text(&o.stderr))
    };
    let list =
        "\n\nFailed validation (1):\n  textures/a/checker.png -> textures/a/checker.dds\n\ndone: ";
    let (exit, e) = run("written", &["--validate"]);
    assert_eq!(exit, 4, "{e}");
    assert!(e.contains(list) && e.contains("done: 1 converted"), "{e}");
    // An unchecked output is checked in place on the next run.
    let (exit, e) = run("kept", &[]);
    assert_eq!(exit, 0, "{e}");
    let (exit, e) = run("kept", &["--validate"]);
    assert_eq!(exit, 4, "{e}");
    assert!(e.contains(list), "{e}");
    assert!(e.contains("done: 0 converted, 1 up to date"), "{e}");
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
