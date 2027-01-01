//! Note OA: `sdc nif` with the staged exes. What each command does is tested on its own (`nif_cmd` and the others); here is
//! the way there and back.
#[path = "../../nif/tests/builder/mod.rs"]
mod builder;
#[path = "../../modscan/tests/common/mod.rs"]
mod mo2;

use crate::export_parity::{long, sdc};
use crate::support::exes::Started;
use builder::scenes;
use engine::api::CancelToken;
use sdc_gui::nif_cmd::{self, Lookup};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::{Duration, Instant};

struct Bench {
    _d: tempfile::TempDir,
    at: PathBuf,
}

impl Bench {
    fn new() -> Bench {
        let d = tempfile::tempdir().unwrap();
        let at = long(d.path());
        std::fs::create_dir(at.join("work")).unwrap();
        Bench { _d: d, at }
    }

    /// Below the folder the command starts in.
    fn put(&self, rel: &str, b: &[u8]) {
        let p = self.at.join("work").join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b).unwrap();
    }

    fn command(&self, args: &[&str]) -> std::process::Command {
        let args = [&["nif"], args].concat();
        sdc(&self.at.join("work"), &self.at.join("app"), &args)
    }

    fn run(&self, args: &[&str]) -> (i32, String, String) {
        ended(self.command(args).output().unwrap())
    }
}

/// Exit code, stdout and stderr.
fn ended(o: Output) -> (i32, String, String) {
    let text = |b| String::from_utf8(b).unwrap();
    (o.status.code().unwrap(), text(o.stdout), text(o.stderr))
}

/// Paths count from the folder `sdc` runs in, a name can have any letter, and a path below `meshes` is looked for in the
/// load order.
#[test]
fn a_mesh_is_read_changed_and_compared() {
    let b = Bench::new();
    b.put("in/dör 門.nif", &scenes::lsp_shape(0, &[]));
    b.put("Data/meshes/x/a.nif", &scenes::lsp_shape(0, &[]));
    let (code, out, err) = b.run(&["info", "in/dör 門.nif"]);
    assert_eq!((code, err.as_str()), (0, "1 file\n"));
    assert!(out.starts_with("in/dör 門.nif: "), "{out}");
    assert!(out.contains("\n    glossiness=80\n"), "{out}");

    let (code, out, err) = b.run(&["set", "in/dör 門.nif", "glossiness=5", "-o", "out"]);
    assert_eq!((code, err.as_str()), (0, "1 file\n"));
    let change = "BSLightingShaderProperty\n    glossiness: 80 -> 5\n";
    assert!(out.starts_with("written: out\\dör 門.nif\n"), "{out}");
    assert!(out.ends_with(change), "{out}");
    let (code, out, _) = b.run(&["diff", "in/dör 門.nif", "out/dör 門.nif"]);
    assert_eq!(code, 0);
    assert!(out.ends_with(change), "{out}");
    let again = b.run(&["set", "in/dör 門.nif", "glossiness=5", "-o", "out"]);
    assert_eq!(again.0, 1, "{again:?}");
    let kept = "1 file, 1 kept as it was\n";
    assert_eq!(again.2, kept);

    let (code, out, _) = b.run(&["info", "meshes/x/a.nif", "--data", "Data"]);
    assert_eq!(code, 0);
    assert!(out.contains("glossiness=80"), "{out}");
    let args = ["set", "meshes/x/a.nif", "glossiness=5", "-o", "out"];
    let (code, out, _) = b.run(&[&args[..], &["--data", "Data"]].concat());
    assert_eq!(code, 0, "{out}");
    let args = ["set", "in/dör 門.nif", "-o", "bad"];
    let args = [&args[..], &["flag.FaceGen_RGB_Tint=on"]].concat();
    let (code, out, _) = b.run(&args);
    assert_eq!(code, 1, "{out}");
    let (code, out, _) = b.run(&[&args[..], &["--allow-errors"]].concat());
    assert_eq!(code, 0, "{out}");
    assert!(!b.at.join("app").exists(), "no app data");
}

/// The rows of `--json` are those of the command itself, and its exit code is the program's and the last line's.
#[test]
fn json_rows_and_exit_codes_come_through() {
    let b = Bench::new();
    b.put("in/a.nif", &scenes::lsp_shape(0, &[]));
    b.put("in/b.nif", b"no nif");
    let (code, out, _) = b.run(&["info", "in", "--json"]);
    let mut lines: Vec<Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let last = json!({
        "schema": 1, "kind": "result", "exit_code": 1, "files": 2, "failed": 1, "kept": 0, "cancelled": false,
    });
    assert_eq!((code, lines.pop()), (1, Some(last)));
    let mut want = vec![];
    let folder = [b.at.join("work/in")];
    let (at, go) = (Lookup::default(), CancelToken::default());
    nif_cmd::info(&folder, false, &at, &go, &mut |r| {
        want.push(serde_json::to_value(r).unwrap());
    })
    .unwrap();
    for v in lines.iter_mut().chain(&mut want) {
        let path = v["path"].as_str().unwrap();
        v["path"] = Path::new(path).file_name().unwrap().to_str().into();
    }
    assert_eq!((lines.len(), &lines), (2, &want));

    // An alpha property where the shader belongs.
    let mut n = builder::Nif::new(100);
    n.block("BSTriShape", scenes::bstri(1, 1));
    n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    b.put("bad.nif", &n.bytes());
    assert_eq!(b.run(&["check", "bad.nif"]).0, 4);

    let (code, out, err) = b.run(&["set", "in/a.nif", "glosiness=5", "-o", "out"]);
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(err.ends_with("did you mean 'glossiness'?\n"), "{err}");
    assert!(!b.at.join("work/out").exists());
    let (code, out, _) = b.run(&["info", "none.nif", "--json"]);
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        (code, &v["kind"], &v["exit_code"]),
        (2, &json!("error"), &json!(2))
    );
}

/// bug-257: the reason names the instance, the file and what Windows said, and the exit code is 2.
#[test]
fn an_unreadable_load_order_ends_it_with_2_and_says_why() {
    let b = Bench::new();
    let m = mo2::instance_fixture("");
    // The profile outside the instance, so that naming the file doesn't name the instance.
    let other = tempfile::tempdir().unwrap();
    let profile = other.path().join("Default");
    std::fs::create_dir_all(profile.join("plugins.txt")).unwrap();
    for f in ["modlist.txt", "settings.ini"] {
        std::fs::copy(m.path().join("profiles/Default").join(f), profile.join(f)).unwrap();
    }
    let ini = m.path().join("ModOrganizer.ini");
    let text = std::fs::read_to_string(&ini).unwrap();
    let profiles = other.path().display().to_string().replace('\\', "/");
    std::fs::write(
        &ini,
        format!("{text}[Settings]\nprofiles_directory={profiles}\n"),
    )
    .unwrap();
    let at = m.path().to_str().unwrap();
    let (code, _, err) = b.run(&["info", "meshes/x.nif", "--mo2", at]);
    assert_eq!(code, 2, "{err}");
    let folder = other.path().file_name().unwrap().to_str().unwrap();
    let said = [at, folder, "plugins.txt", "os error 5"].map(|w| err.contains(w));
    assert_eq!(said, [true; 4], "{err}");
}

/// Files that are done stay whole; the rest isn't begun. Catches a program that is ended in place of one that is asked.
#[test]
fn ctrl_break_ends_it_after_the_file_it_is_at() {
    const MANY: usize = 3000;
    let b = Bench::new();
    let mesh = scenes::lsp_shape(0, &[]);
    for i in 0..MANY {
        b.put(&format!("in/{i:04}.nif"), &mesh);
    }
    let mut running = Started::new(&mut b.command(&["set", "in", "glossiness=5", "-o", "out"]));
    let out = b.at.join("work/out");
    let made = || std::fs::read_dir(&out).map_or(0, |d| d.count());
    let since = Instant::now();
    // Two are done by then, for the last one can be half there: "1 file" has no s.
    while made() < 3 {
        assert!(
            since.elapsed() < Duration::from_secs(120),
            "it does not start"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    running.ctrl_break();
    let (code, rows, err) = ended(running.gone_within(Duration::from_secs(20)));
    assert_eq!(code, 1, "{err}");
    let written = rows.lines().filter(|l| l.starts_with("written: ")).count();
    assert!(
        err.ends_with(&format!("{written} files, cancelled\n")),
        "{err}"
    );
    assert!(written < MANY, "all were done before the stop");
    let mut sizes: Vec<u64> = std::fs::read_dir(&out)
        .unwrap()
        .map(|f| f.unwrap().metadata().unwrap().len())
        .collect();
    assert_eq!(sizes.len(), written, "and nothing unfinished");
    sizes.dedup();
    assert_eq!(sizes, [mesh.len() as u64]);
}

/// Its app data is in the build folder: the first run compiles the shaders, which the next ones find there.
#[test]
fn render_through_sdc_keeps_the_shaders_in_the_app_data() {
    let b = Bench::new();
    let mesh = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../nif/tests/fixtures/TestNifFile_Furniture_Col_SE.nif"
    );
    b.put("Data/meshes/a.nif", &std::fs::read(mesh).unwrap());
    let app = Path::new(env!("CARGO_TARGET_TMPDIR")).join("nif_cli-app");
    let args = [
        "nif",
        "render",
        "meshes/a.nif",
        "--data",
        "Data",
        "-o",
        "out",
        "--size",
        "64x48",
        "--allow-missing",
    ];
    let args = [&args[..], &["--view", "front", "--turn", "-30"]].concat();
    let temp = b.at.join("temp");
    std::fs::create_dir(&temp).unwrap();
    let mut c = sdc(&b.at.join("work"), &app, &args);
    let (code, out, err) = ended(c.env("TMP", &temp).env("TEMP", &temp).output().unwrap());
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.starts_with("written: out\\meshes\\a_front.png\n"),
        "{out}"
    );
    let picture = image::open(b.at.join("work/out/meshes/a_front.png")).unwrap();
    assert_eq!((picture.width(), picture.height()), (64, 48));
    let cache = walkdir::WalkDir::new(app.join("local")).into_iter();
    let files = cache.filter(|e| e.as_ref().unwrap().file_type().is_file());
    assert!(files.count() > 0, "no compiled shader in {}", app.display());
    assert!(!temp.join("sdc-shader-cache").exists());
}

/// The notes of an `animate.` line come out of the command, not only out of `animation_notes`.
#[test]
fn set_prints_what_the_controller_keeps() {
    let b = Bench::new();
    // A shape below a root node, which the Animated bit needs.
    let mut n = builder::Nif::new(100);
    let (root, s) = (n.string("Root"), n.string("S"));
    n.block("BSTriShape", scenes::bstri_named(s, 1, -1));
    n.block("BSLightingShaderProperty", scenes::lsp(0, -1));
    n.block("NiNode", scenes::node(root, &[], &[0]));
    n.roots = vec![2];
    b.put("in/a.nif", &n.bytes());
    let line = "animate.emissive_multiple=0:1,2:2";
    let (code, out, err) = b.run(&["set", "in/a.nif", line, "-o", "made"]);
    assert_eq!(code, 0, "{out}{err}");
    let made = std::fs::read(b.at.join("work/made/a.nif")).unwrap();
    let h = nif::header::Header::parse(&made).unwrap();
    let at = scenes::block_of(&h, "BSLightingShaderPropertyFloatController");
    let mut doc = nif::write::NifDoc::open(&made).unwrap();
    // The frequency.
    doc.patch(at as u32, 6, &4.0f32.to_le_bytes()).unwrap();
    b.put("in/slow.nif", &doc.bytes());
    let line = "animate.emissive_multiple=0:1,2:3";
    let (code, out, err) = b.run(&["set", "in/slow.nif", line, "-o", "out"]);
    assert_eq!(code, 0, "{out}{err}");
    let note = "animate.emissive_multiple: the controller keeps its frequency of 4";
    assert!(out.contains(note), "{out}{err}");
}
