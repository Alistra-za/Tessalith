//! End-to-end checks of `sdc convert` through the real binary: spec §8 precedence (built-in, preset, user
//! config, project config, rules, accepted suggestions, `--set`), scoped overrides, suffix aliases, the batch
//! options (`--on-existing`, `--dry-run`, `--jobs`) and the DECISIONS Note I exit codes.
//!
//! Every test points `APPDATA` at its own temporary folder, so the developer's real `%APPDATA%\sdc\config.toml`
//! is never read or written.
use engine::dds::{read_dds, DdsPixelFormat};
use image::{ImageBuffer, Rgb};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

// bcenc's pin harness; `test_dir` resolves against this crate, so the pins are under `tests/pins`.
#[path = "../../bcenc/tests/support/pins.rs"]
mod pins;

/// One test's sandbox: `in/textures/a/` (inputs), `out/` (outputs) and `appdata/` (the user config home).
struct Fx {
    root: tempfile::TempDir,
}

impl Fx {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("in/textures/a")).unwrap();
        Fx { root }
    }

    fn p(&self, rel: &str) -> PathBuf {
        self.root.path().join(rel)
    }

    /// A 32 px RGB gradient (no alpha, so `alpha.policy` resolves to `remove` by analysis) at `in/textures/a/<name>`.
    fn rgb(&self, name: &str) {
        self.rgb_sized(name, 32, 90);
    }

    fn rgb_sized(&self, name: &str, size: u32, blue: u8) {
        let step = (255 / size) as u8;
        ImageBuffer::from_fn(size, size, |x, y| {
            Rgb([x as u8 * step, y as u8 * step, blue])
        })
        .save(self.p(&format!("in/textures/a/{name}")))
        .unwrap();
    }

    /// A 16 px tangent-space-looking map; `_n` makes it a high-confidence `normal`.
    fn normal(&self, name: &str) {
        ImageBuffer::from_fn(16, 16, |x, y| Rgb([x as u8 * 16, y as u8 * 16, 128]))
            .save(self.p(&format!("in/textures/a/{name}")))
            .unwrap();
    }

    fn write(&self, rel: &str, text: &str) -> PathBuf {
        let path = self.p(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }

    fn user_config(&self, text: &str) {
        self.write("appdata/sdc/config.toml", text);
    }

    fn project_config(&self, text: &str) {
        self.write("in/sdc.toml", text);
    }

    fn sdc(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_sdc"));
        c.env("APPDATA", self.p("appdata"));
        // An inherited profile switch would add a report and a stderr line to every test.
        c.env_remove("SDC_PROFILE");
        c
    }

    /// `sdc convert --json --recursive <extra> -o out in`.
    fn convert(&self, extra: &[&str]) -> Output {
        self.convert_to("out", extra)
    }

    fn convert_to(&self, out: &str, extra: &[&str]) -> Output {
        self.convert_cmd(out, extra).output().unwrap()
    }

    /// `convert_to` with the child's ISPC cap chosen: `lift` sets `SDC_TEST_AVX512=1`, otherwise the variable is
    /// removed (a lifted test run sets it for this process, and the child would inherit it).
    fn convert_to_on(&self, out: &str, extra: &[&str], lift: bool) -> Output {
        let mut c = self.convert_cmd(out, extra);
        if lift {
            c.env("SDC_TEST_AVX512", "1");
        } else {
            c.env_remove("SDC_TEST_AVX512");
        }
        c.output().unwrap()
    }

    fn convert_cmd(&self, out: &str, extra: &[&str]) -> Command {
        let mut c = self.sdc();
        c.args(["convert", "--json", "--recursive"])
            .args(extra)
            .arg("-o")
            .arg(self.p(out))
            .arg(self.p("in"));
        c
    }

    fn dds(&self, rel: &str) -> PathBuf {
        self.p("out").join(rel)
    }

    fn format(&self, rel: &str) -> DdsPixelFormat {
        read_dds(&std::fs::read(self.dds(rel)).unwrap())
            .unwrap()
            .format
    }

    fn mip_count(&self, rel: &str) -> u32 {
        read_dds(&std::fs::read(self.dds(rel)).unwrap())
            .unwrap()
            .mip_count
    }
}

#[test]
fn l16_ramp_mips_reencode_and_png_are_exact() {
    let f = Fx::new();
    let ramp = ImageBuffer::from_fn(8, 8, |x, y| {
        image::Luma([0x4200u16 + 2 * (x + 8 * y) as u16])
    });
    ramp.save(f.p("in/textures/a/hill.png")).unwrap();
    f.project_config("[files.\"textures/a/hill.png\"]\nsubtype = \"gray\"\nformat = \"l16\"\nmips.filter = \"box\"\n");
    let o = f.convert(&[]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let path = f.dds("textures/a/hill.dds");
    let d = read_dds(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(d.format, DdsPixelFormat::R16);
    let bytes: Vec<_> = ramp.as_raw().iter().flat_map(|v| v.to_le_bytes()).collect();
    assert_eq!(&d.data[d.levels[0].2.clone()], bytes);
    assert_eq!(
        &d.data[d.levels[1].2.start..][..2],
        &0x4209u16.to_le_bytes()
    );
    let o = f.sdc().arg("png").arg(&path).output().unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let png = image::open(f.dds("textures/a/png/hill.png")).unwrap();
    assert_eq!(png.as_luma16(), Some(&ramp));

    let inspect = f
        .sdc()
        .args(["inspect", "--json"])
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(code(&inspect), 0);
    assert!(text(&inspect.stdout).contains("R16"));
    let validate = f
        .sdc()
        .args(["validate", "--subtype", "gray", "--json"])
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(code(&validate), 0, "{}", text(&validate.stderr));
    let v: Value = serde_json::from_slice(&validate.stdout).unwrap();
    assert_eq!(v["judged"], true, "{v}");
    assert_eq!(v["passed"], true, "{v}");

    let next = Fx::new();
    std::fs::copy(path, next.p("in/textures/a/hill.dds")).unwrap();
    let o = next.convert(&[
        "--set",
        "reencode=true",
        "--set",
        "file:**/hill.dds.subtype=gray",
        "--set",
        "format=l16",
    ]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let d = read_dds(&std::fs::read(next.dds("textures/a/hill.dds")).unwrap()).unwrap();
    assert_eq!(d.format, DdsPixelFormat::R16);
    assert_eq!(&d.data[d.levels[0].2.clone()], bytes);
}

#[test]
fn l16_in_toml_also_converts_an_eight_bit_source() {
    let f = Fx::new();
    image::ImageBuffer::from_fn(16, 16, |x, y| image::Luma([(3 * x + 5 * y) as u8]))
        .save(f.p("in/textures/a/low.png"))
        .unwrap();
    f.project_config("[files.\"textures/a/low.png\"]\nsubtype = \"gray\"\nformat = \"l16\"\n");
    let o = f.convert(&[]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let d = read_dds(&std::fs::read(f.dds("textures/a/low.dds")).unwrap()).unwrap();
    assert_eq!(d.format, DdsPixelFormat::R16);
    assert_eq!(&d.data[2..6], &[3, 3, 6, 6]);
    assert!(!text(&o.stdout).contains("CFG-SKIPPED"));
}

fn code(o: &Output) -> i32 {
    o.status.code().expect("sdc was killed by a signal")
}

fn text(b: &[u8]) -> String {
    String::from_utf8(b.to_vec()).unwrap()
}

fn events(o: &Output) -> Vec<Value> {
    text(&o.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("not JSON: {l}: {e}")))
        .collect()
}

fn file_name(ev: &Value) -> Option<&str> {
    ev["path"].as_str().and_then(|p| p.rsplit('/').next())
}

/// The `job` of every `file_planned` event, keyed by input file name.
fn planned(o: &Output) -> BTreeMap<String, Value> {
    events(o)
        .into_iter()
        .filter(|e| e["kind"] == "file_planned")
        .map(|e| (file_name(&e).unwrap().to_string(), e["job"].clone()))
        .collect()
}

fn batch_started(o: &Output) -> Value {
    events(o).remove(0)
}

fn batch_done(o: &Output) -> Value {
    let ev = events(o).pop().unwrap();
    assert_eq!(ev["kind"], "batch_done");
    ev
}

/// `file_skipped` events as `(file name, code)`.
fn skips(o: &Output) -> Vec<(String, Option<String>)> {
    events(o)
        .iter()
        .filter(|e| e["kind"] == "file_skipped")
        .map(|e| {
            (
                file_name(e).unwrap().to_string(),
                e["code"].as_str().map(str::to_string),
            )
        })
        .collect()
}

fn prov<'a>(job: &'a Value, field: &str) -> &'a str {
    job["provenance"][field]
        .as_str()
        .unwrap_or_else(|| panic!("no provenance for {field}: {}", job["provenance"]))
}

/// `profile.<dotted path>` as f64.
fn num(job: &Value, path: &str) -> f64 {
    let mut v = &job["profile"];
    for part in path.split('.') {
        v = &v[part];
    }
    v.as_f64()
        .unwrap_or_else(|| panic!("profile.{path} is not a number: {v}"))
}

fn read_all(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, into: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(root, &p, into);
            } else if p.extension().is_some_and(|x| x == "dds") {
                let rel = p.strip_prefix(root).unwrap().to_string_lossy().to_string();
                into.insert(rel, std::fs::read(&p).unwrap());
            }
        }
    }
    let mut m = BTreeMap::new();
    walk(dir, dir, &mut m);
    m
}

const DIFFUSE: [&str; 2] = ["--set", "subtype=diffuse"];

/// Note PC4: `--set` of one file's effort reaches that file alone: it writes the signed encode, as under an effort set for
/// every file, and its record names it. Catches a command that drops the file's scoped override.
#[test]
fn a_file_scoped_max_effort_writes_and_records_the_signed_route() {
    let fx = Fx::new();
    for name in ["c.png", "d.png"] {
        // Two materials whose red rises as green falls, so the signed estimate picks other partitions.
        ImageBuffer::from_fn(64, 64, |x, y| {
            let k = (7 * x + 5 * y) % 16;
            Rgb(if (x + 2 * y) % 10 < 5 {
                [20 + 8 * k, 170 - 8 * k, 60].map(|c| c as u8)
            } else {
                [110 + 8 * k, 250 - 8 * k, 150 + 2 * k].map(|c| c as u8)
            })
        })
        .save(fx.p(&format!("in/textures/a/{name}")))
        .unwrap();
    }
    let data = ["--set", "subtype=generic_data"];
    let one = [&data[..], &["--set", "file:c.png.encoder.effort=max"]].concat();
    let all = [&data[..], &["--set", "encoder.effort=max"]].concat();
    for (out, sets) in [("out", one), ("all", all)] {
        let o = fx.convert_to(out, &sets);
        assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    }
    let dds = |rel: &str| std::fs::read(fx.p(rel)).unwrap();
    let max = dds("all/textures/a/c.dds");
    assert!(dds("out/textures/a/c.dds") == max, "the file is at Max");
    assert!(dds("out/textures/a/d.dds") != max, "the other is not");
    let records = engine::manifest::Manifest::at(&fx.p("out")).read().unwrap();
    let seen = ["c", "d"].map(|n| {
        let raw = &records[&format!("textures/a/{n}.dds")].raw;
        let (effort, name) = (
            &raw["profile"]["encoder"]["effort"],
            &raw["encoders"]["bc7e_fixes"],
        );
        (effort.as_str().unwrap(), name.as_str().unwrap())
    });
    assert_eq!(seen, [("max", "bc7e-r2-pdm"), ("default", "bc7e-r1-std")]);
}

#[test]
fn set_encoder_rdo_is_accepted_and_off_changes_nothing() {
    let fx = Fx::new();
    fx.rgb("wall.png");

    let baseline = fx.convert_to("baseline", &DIFFUSE);
    assert_eq!(code(&baseline), 0, "{}", text(&baseline.stderr));
    fx.project_config("[defaults.encoder]\nrdo = \"balanced\"\n");
    let inherited = fx.convert(&["--dry-run", "--set", "subtype=diffuse"]);
    assert_eq!(code(&inherited), 0, "{}", text(&inherited.stderr));
    assert_eq!(
        planned(&inherited)["wall.png"]["profile"]["encoder"]["rdo"],
        "balanced"
    );

    let off = fx.convert(&["--set", "subtype=diffuse", "--set", "encoder.rdo=off"]);
    assert_eq!(code(&off), 0, "{}", text(&off.stderr));
    assert_eq!(
        std::fs::read(fx.dds("textures/a/wall.dds")).unwrap(),
        std::fs::read(fx.p("baseline/textures/a/wall.dds")).unwrap()
    );
    assert!(planned(&off)["wall.png"]["profile"]["encoder"]
        .get("rdo")
        .is_none());

    let invalid = fx.convert(&["--set", "encoder.rdo=fast"]);
    assert_eq!(code(&invalid), 2, "{}", text(&invalid.stderr));
    let stderr = text(&invalid.stderr);
    assert!(stderr.contains("encoder.rdo"), "{stderr}");
}

#[test]
fn user_config_then_project_config_then_set_decide_the_format() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    fx.rgb("floor.png");
    // User config: every diffuse is BC1. Project config: a rule decides the sub-type of every file.
    fx.user_config("[subtypes.diffuse]\nformat = \"bc1\"\n");
    fx.project_config("[[rules]]\nmatch = { glob = \"**/*.png\" }\nsubtype = \"diffuse\"\n");
    let o = fx.convert(&["--target", "vanilla"]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(
        fx.format("textures/a/wall.dds"),
        DdsPixelFormat::Bc1 { srgb: false }
    );
    assert_eq!(
        fx.format("textures/a/floor.dds"),
        DdsPixelFormat::Bc1 { srgb: false }
    );
    let jobs = planned(&o);
    for name in ["wall.png", "floor.png"] {
        assert_eq!(prov(&jobs[name], "format"), "user_config", "{name}");
        assert_eq!(prov(&jobs[name], "subtype"), "rule:project#0", "{name}");
    }

    // `--set` beats the user config, for one file only.
    let o = fx.convert(&[
        "--target",
        "vanilla",
        "--on-existing",
        "overwrite",
        "--set",
        "file:**/floor.png.format=bc7",
    ]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(
        fx.format("textures/a/floor.dds"),
        DdsPixelFormat::Bc7 { srgb: false }
    );
    assert_eq!(
        fx.format("textures/a/wall.dds"),
        DdsPixelFormat::Bc1 { srgb: false }
    );
    let jobs = planned(&o);
    assert_eq!(prov(&jobs["floor.png"], "format"), "user");
    assert_eq!(prov(&jobs["wall.png"], "format"), "user_config");
}

/// Spec §8, lowest to highest: built-in, preset, user config, project config, rule, `--set` unscoped,
/// `--set subtype:`, `--set file:`. Each level adds one layer; the winner and its provenance are read from the
/// `file_planned` job. Every layer also sets one field nobody above it touches.
#[test]
fn every_layer_overrides_the_one_below_with_provenance() {
    const F: &str = "alpha.threshold";
    // (levels in use, wall value, wall provenance, floor value, floor provenance)
    let steps: [(u8, f64, &str, f64, &str); 8] = [
        (0, 127.0, "builtin", 127.0, "builtin"),
        (1, 31.0, "preset:chainp", 31.0, "preset:chainp"),
        (2, 32.0, "user_config", 32.0, "user_config"),
        (3, 33.0, "project_config", 33.0, "project_config"),
        (4, 34.0, "rule:project#0", 34.0, "rule:project#0"),
        (5, 35.0, "user", 35.0, "user"),
        (6, 36.0, "user", 36.0, "user"),
        (7, 37.0, "user", 36.0, "user"),
    ];
    for (level, wall, wall_prov, floor, floor_prov) in steps {
        let fx = Fx::new();
        fx.rgb("wall.png");
        fx.rgb("floor.png");
        let preset = fx.write(
            "chainp.toml",
            "schema_version = 1\nid = \"chainp\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\
             [subtypes.diffuse]\nalpha = { threshold = 31 }\nmips = { bake_clamp = 0.5 }\n",
        );
        if level >= 2 {
            fx.user_config(
                "[subtypes.diffuse]\nalpha = { threshold = 32 }\npacking = { roughness_default = 0.6 }\n",
            );
        }
        if level >= 3 {
            let mut cfg = String::from("[subtypes.diffuse]\nalpha = { threshold = 33 }\n");
            if level >= 4 {
                cfg.push_str(
                    "[[rules]]\nmatch = { glob = \"**/*.png\" }\n\
                     overrides = { alpha = { threshold = 34 } }\n",
                );
            }
            fx.project_config(&cfg);
        }
        let preset = preset.to_string_lossy().to_string();
        let mut args: Vec<&str> = vec!["--dry-run", "--set", "subtype=diffuse"];
        if level >= 1 {
            args.extend(["--preset", &preset]);
        }
        let unscoped = format!("{F}=35");
        let typed = format!("subtype:diffuse.{F}=36");
        let file = format!("file:**/wall.png.{F}=37");
        for (min, set) in [(5, &unscoped), (6, &typed), (7, &file)] {
            if level >= min {
                args.extend(["--set", set]);
            }
        }
        let o = fx.convert(&args);
        assert_eq!(code(&o), 0, "level {level}: {}", text(&o.stderr));
        let jobs = planned(&o);
        let (w, f) = (&jobs["wall.png"], &jobs["floor.png"]);
        assert_eq!(
            (num(w, F), prov(w, F)),
            (wall, wall_prov),
            "level {level} wall"
        );
        assert_eq!(
            (num(f, F), prov(f, F)),
            (floor, floor_prov),
            "level {level} floor"
        );

        // The distinct fields: each layer's own value survives where nothing above it sets the field.
        let distinct: [(u8, &str, f64, &str, f64); 2] = [
            (1, "mips.bake_clamp", 0.5, "preset:chainp", 0.25),
            (2, "packing.roughness_default", 0.6, "user_config", 0.5),
        ];
        for (min, field, value, source, builtin) in distinct {
            let (want, want_prov) = if level >= min {
                (value, source)
            } else {
                (builtin, "builtin")
            };
            assert_eq!(
                (num(w, field), prov(w, field)),
                (want, want_prov),
                "level {level} {field}"
            );
        }
        assert_eq!(prov(w, "subtype"), "user", "level {level}");
        assert!(
            w["status"]["state"] == "ready",
            "level {level}: {}",
            w["status"]
        );
    }
}

/// Spec §8: `--set` is ranked by scope (unscoped < `subtype:` < `file:`), not by its place on the command line;
/// within one scope the later flag wins.
#[test]
fn set_scopes_rank_by_specificity_not_command_line_order() {
    const F: &str = "alpha.threshold";
    let fx = Fx::new();
    fx.rgb("wall.png");
    fx.rgb("floor.png");
    let file_wall = format!("file:**/wall.png.{F}=47");
    let file_all_first = "file:**/*.png.mips.bake_clamp=0.3";
    let file_floor_later = "file:**/floor.png.mips.bake_clamp=0.4";
    let typed = format!("subtype:diffuse.{F}=46");
    let other_type = format!("subtype:normal.{F}=99");
    let unscoped_a = format!("{F}=44");
    let unscoped_b = format!("{F}=45");
    let o = fx.convert(&[
        "--dry-run",
        "--set",
        &file_wall,
        "--set",
        &typed,
        "--set",
        &unscoped_b,
        "--set",
        &unscoped_a, // same scope as the line before: the later flag wins among unscoped values
        "--set",
        &other_type, // another sub-type: never applies to diffuse files
        "--set",
        "subtype=diffuse",
        "--set",
        file_all_first,
        "--set",
        file_floor_later,
    ]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let jobs = planned(&o);
    let (w, f) = (&jobs["wall.png"], &jobs["floor.png"]);
    assert_eq!(num(w, F), 47.0); // file: beats subtype: and unscoped although it came first
    assert_eq!(num(f, F), 46.0); // subtype: beats unscoped although it came first
    assert_eq!(prov(w, F), "user");
    assert_eq!(prov(f, F), "user");
    // Two file-scoped values on the same field: command-line order decides where both match.
    assert_eq!(num(w, "mips.bake_clamp"), 0.3);
    assert_eq!(num(f, "mips.bake_clamp"), 0.4);

    // Same scope, opposite order: the later unscoped flag wins.
    let o = fx.convert(&[
        "--dry-run",
        "--set",
        "subtype=diffuse",
        "--set",
        &unscoped_a,
        "--set",
        &unscoped_b,
    ]);
    assert_eq!(num(&planned(&o)["wall.png"], F), 45.0);
}

#[test]
fn accept_suggestions_help_explains_both_values() {
    let o = Fx::new()
        .sdc()
        .args(["convert", "--help"])
        .output()
        .unwrap();
    assert_eq!(code(&o), 0);
    let help = text(&o.stdout)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        help.contains(
            "none leaves suggested types waiting. high accepts only High-confidence types"
        ),
        "{help}"
    );
}

#[test]
fn a_suggested_type_names_the_flag_that_accepts_it() {
    let fx = Fx::new();
    fx.normal("wall_n.png");
    let o = fx
        .sdc()
        .arg("convert")
        .arg(fx.p("in/textures/a/wall_n.png"))
        .arg("-o")
        .arg(fx.p("out"))
        .output()
        .unwrap();
    assert_eq!(code(&o), 1);
    let summary = text(&o.stderr);
    assert!(summary.contains("SUG-LOW-CONFIDENCE type 'normal' is only suggested (_n, non-PBR set). Accept it with --accept-suggestions high"), "{summary}");
}

#[test]
fn accepted_suggestion_loses_to_rules_which_lose_to_set() {
    let fx = Fx::new();
    fx.normal("wall_n.png");
    fx.rgb("floor_i.png");
    let accept = ["--dry-run", "--accept-suggestions", "high"];

    // An accepted high-confidence suggestion decides `wall_n.png`; the medium one for `floor_i.png` stays open.
    let o = fx.convert(&accept);
    assert_eq!(code(&o), 1, "{}", text(&o.stderr)); // floor_i.png is unresolved
    let jobs = planned(&o);
    let wall = &jobs["wall_n.png"];
    assert_eq!(wall["profile"]["subtype"], "normal");
    assert_eq!(prov(wall, "subtype"), "suggestion");
    assert_eq!(wall["status"]["state"], "ready");
    assert_eq!(jobs["floor_i.png"]["status"]["state"], "unresolved");

    // Without acceptance nothing is decided.
    let o = fx.convert(&["--dry-run"]);
    assert_eq!(jobs_state(&o, "wall_n.png"), "unresolved");

    // Project rules beat the suggestion; within one source the first matching rule decides the sub-type (field
    // overrides layer, AP10).
    fx.project_config(
        "[[rules]]\nmatch = { glob = \"**/wall_n.png\" }\nsubtype = \"height\"\n\
         [[rules]]\nmatch = { glob = \"**/*.png\" }\nsubtype = \"glow\"\n",
    );
    let o = fx.convert(&accept);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let jobs = planned(&o);
    assert_eq!(jobs["wall_n.png"]["profile"]["subtype"], "height");
    assert_eq!(prov(&jobs["wall_n.png"], "subtype"), "rule:project#0");
    assert_eq!(jobs["floor_i.png"]["profile"]["subtype"], "glow");
    assert_eq!(prov(&jobs["floor_i.png"], "subtype"), "rule:project#1");
    // A rule decides on its own, without `--accept-suggestions`.
    assert_eq!(
        jobs_state(&fx.convert(&["--dry-run"]), "floor_i.png"),
        "ready"
    );

    // A user-config rule is below the project config's rules, both for the sub-type and for field overrides.
    fx.user_config(
        "[[rules]]\nmatch = { glob = \"**/wall_n.png\" }\nsubtype = \"glow\"\n\
         overrides = { alpha = { threshold = 60 }, mips = { bake_clamp = 0.5 } }\n",
    );
    fx.project_config(
        "[[rules]]\nmatch = { glob = \"**/wall_n.png\" }\nsubtype = \"height\"\n\
         overrides = { alpha = { threshold = 70 } }\n",
    );
    let jobs = planned(&fx.convert(&accept));
    let wall = &jobs["wall_n.png"];
    assert_eq!(wall["profile"]["subtype"], "height");
    assert_eq!(prov(wall, "subtype"), "rule:project#0");
    assert_eq!(num(wall, "alpha.threshold"), 70.0);
    assert_eq!(prov(wall, "alpha.threshold"), "rule:project#0");
    // Carried fix 3: the user rule names another sub-type (glow), so none of its overrides apply to a height file.
    assert_ne!(num(wall, "mips.bake_clamp"), 0.5);
    assert_ne!(prov(wall, "mips.bake_clamp"), "rule:user#0");

    // `--set` beats the rules, scoped to one file or for everything.
    let o = fx.convert(&[
        "--dry-run",
        "--accept-suggestions",
        "high",
        "--set",
        "file:**/wall_n.png.subtype=msn",
        "--set",
        "file:**/wall_n.png.alpha.threshold=90",
        "--set",
        "subtype=pbr_normal",
    ]);
    let jobs = planned(&o);
    // File-scoped sub-type beats the unscoped one; the unscoped one still decides floor_i.png.
    assert_eq!(jobs["wall_n.png"]["profile"]["subtype"], "msn");
    assert_eq!(prov(&jobs["wall_n.png"], "subtype"), "user");
    assert_eq!(num(&jobs["wall_n.png"], "alpha.threshold"), 90.0);
    assert_eq!(prov(&jobs["wall_n.png"], "alpha.threshold"), "user");
    assert_eq!(jobs["floor_i.png"]["profile"]["subtype"], "pbr_normal");
    assert_eq!(prov(&jobs["floor_i.png"], "subtype"), "user");
}

fn jobs_state(o: &Output, name: &str) -> String {
    planned(o)[name]["status"]["state"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn target_and_preset_come_from_flag_then_project_then_user_then_preset() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    let run = |extra: &[&str]| {
        let mut args = vec!["--dry-run", "--set", "subtype=diffuse"];
        args.extend(extra);
        let o = fx.convert(&args);
        assert_eq!(code(&o), 0, "{}", text(&o.stderr));
        (batch_started(&o), planned(&o).remove("wall.png").unwrap())
    };
    let (b, job) = run(&[]);
    assert_eq!(
        (b["target"].as_str(), b["preset"].as_str()),
        (Some("cs"), Some("cs-quality"))
    );
    assert_eq!(prov(&job, "target"), "builtin"); // nothing states a target: the documented fall-back

    // A selected preset states its own target.
    let (b, job) = run(&["--preset", "vanilla-quality"]);
    assert_eq!(
        (b["target"].as_str(), b["preset"].as_str()),
        (Some("vanilla"), Some("vanilla-quality"))
    );
    assert_eq!(prov(&job, "target"), "preset:vanilla-quality");

    fx.user_config("target = \"vanilla\"\npreset = \"vanilla-compact\"\n");
    let (b, job) = run(&[]);
    assert_eq!(
        (b["target"].as_str(), b["preset"].as_str()),
        (Some("vanilla"), Some("vanilla-compact"))
    );
    assert_eq!(prov(&job, "target"), "user_config");

    fx.project_config("target = \"cs\"\npreset = \"cs-compact\"\n");
    let (b, job) = run(&[]);
    assert_eq!(
        (b["target"].as_str(), b["preset"].as_str()),
        (Some("cs"), Some("cs-compact"))
    );
    assert_eq!(prov(&job, "target"), "project_config");

    // `--preset` beats both configs' presets; a configured target still outranks the preset's own.
    let (b, job) = run(&["--preset", "vanilla-quality"]);
    assert_eq!(b["preset"], "vanilla-quality");
    assert_eq!(b["target"], "cs");
    assert_eq!(prov(&job, "target"), "project_config");

    let (b, job) = run(&["--target", "vanilla", "--preset", "cs-quality"]);
    assert_eq!(
        (b["target"].as_str(), b["preset"].as_str()),
        (Some("vanilla"), Some("cs-quality"))
    );
    assert_eq!(prov(&job, "target"), "user");
}

#[test]
fn explicit_config_flag_replaces_the_default_sdc_toml() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    fx.project_config("target = \"vanilla\"\n");
    let other = fx.write("other.toml", "target = \"cs\"\n");
    let other = other.to_string_lossy().to_string();
    let o = fx.convert(&["--dry-run", "--set", "subtype=diffuse"]);
    assert_eq!(batch_started(&o)["target"], "vanilla");
    let o = fx.convert(&["--dry-run", "--set", "subtype=diffuse", "--config", &other]);
    assert_eq!(batch_started(&o)["target"], "cs");
}

#[test]
fn suffix_alias_names_the_output_after_the_canonical_suffix() {
    let fx = Fx::new();
    fx.normal("wall_wallultra.png");
    fx.normal("floor_n.png");
    // Outside `in/`, so it is loaded with `--preset-file` and not discovered as an input.
    let ultra = fx.write(
        "ultra.toml",
        "schema_version = 1\nid = \"ultra\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n\
         [suffix_aliases]\nwallultra = \"n\"\n[subtypes.normal]\nmips = { levels = 1 }\n",
    );
    let ultra = ultra.to_string_lossy().to_string();
    let o = fx.convert(&["--accept-suggestions", "high", "--preset-file", &ultra]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(fx.dds("textures/a/wall_n.dds").exists());
    assert!(!fx.dds("textures/a/wall_wallultra.dds").exists());
    // Loaded, not selected.
    assert_eq!(batch_started(&o)["preset"], "cs-quality");
    let jobs = planned(&o);
    let aliased = &jobs["wall_wallultra.png"];
    assert_eq!(
        aliased["suffix_alias"],
        serde_json::json!({ "alias": "wallultra", "canonical": "n", "preset": "ultra" })
    );
    assert_eq!(aliased["profile"]["subtype"], "normal");
    assert_eq!(prov(aliased, "subtype"), "suggestion");
    // The alias preset's settings reach only the aliased file.
    assert_eq!(prov(aliased, "mips.levels"), "preset:ultra");
    assert_eq!(fx.mip_count("textures/a/wall_n.dds"), 1);
    assert!(jobs["floor_n.png"].get("suffix_alias").is_none());
    assert_eq!(prov(&jobs["floor_n.png"], "mips.levels"), "builtin");
    assert!(fx.mip_count("textures/a/floor_n.dds") > 1);
}

/// Catches a project looked for among the inputs only, and `--config`'s empty parent, which is the current folder.
#[test]
fn an_output_folder_never_takes_the_place_of_the_configs_project_files() {
    let f = Fx::new();
    f.normal("iron_n.png");
    f.project_config("");
    for dry in [&[][..], &["--dry-run"]] {
        let mut c = f.sdc();
        c.current_dir(f.p("in"))
            .args(["convert", "textures/a/iron_n.png", "--config", "sdc.toml"])
            .args(["-o", "sdc-project.toml/out"])
            .args(dry);
        let o = c.output().unwrap();
        assert_eq!(code(&o), 2, "{dry:?}: {}", text(&o.stderr));
        assert!(text(&o.stderr).contains("project file sdc-project.toml"));
        assert!(!f.p("in/sdc-project.toml").exists());
    }
}

#[test]
fn dry_run_writes_nothing() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    fx.rgb("floor.png");
    // Unresolved files: exit 1, nothing created, not even the output root.
    let o = fx
        .sdc()
        .args(["convert", "--recursive", "--dry-run", "-o"])
        .arg(fx.p("out"))
        .arg(fx.p("in"))
        .output()
        .unwrap();
    assert_eq!(code(&o), 1, "{}", text(&o.stderr));
    assert!(!fx.p("out").exists());
    // Resolved files: exit 0, still nothing created (no DDS, no manifest folder).
    let o = fx.convert(&["--dry-run", "--set", "subtype=diffuse"]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(!fx.p("out").exists());
    assert_eq!(batch_done(&o)["converted"], 0);
    assert_eq!(planned(&o).len(), 2);
    // The real run, for contrast.
    let o = fx.convert(&["--set", "subtype=diffuse"]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(fx.dds("textures/a/wall.dds").exists());
    assert!(
        !fx.dds("textures/a/wall.dds.json").exists(),
        "no sidecar is written"
    );
    assert!(fx.dds("_sdc/manifest.jsonl").exists());
}

#[test]
fn unresolved_files_are_skipped_with_exit_1() {
    let fx = Fx::new();
    fx.rgb("wall_i.png");
    fx.rgb("floor_i.png");
    // `_i` (a multilayer inner layer) is only a medium-confidence `diffuse` suggestion, so even
    // `--accept-suggestions high` leaves it open (a bare stem is High since M6 Track E).
    let o = fx.convert(&["--accept-suggestions", "high"]);
    assert_eq!(code(&o), 1);
    assert!(
        text(&o.stderr).contains("SUG-LOW-CONFIDENCE"),
        "{}",
        text(&o.stderr)
    );
    let s = skips(&o);
    assert_eq!(s.len(), 2);
    assert!(s
        .iter()
        .all(|(_, c)| c.as_deref() == Some("SUG-LOW-CONFIDENCE")));
    assert!(!fx.p("out/textures").exists());
    // `--allow SUG-LOW-CONFIDENCE` is the explicit acknowledgement.
    let o = fx.convert(&["--allow", "SUG-LOW-CONFIDENCE"]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(fx.dds("textures/a/wall_i.dds").exists());
}

/// Note GY1: a lone file with an unknown suffix waits for a type: exit 1, and the console names the file and the
/// `--set` that assigns one. Assigning it converts it.
#[test]
fn an_unknown_suffix_exits_1_and_names_the_fix() {
    let fx = Fx::new();
    fx.rgb("rock_bump.png");
    let o = fx.convert(&["--accept-suggestions", "high"]);
    assert_eq!(code(&o), 1);
    let log = text(&o.stderr);
    assert!(
        log.lines()
            .any(|l| l.contains("rock_bump.png") && l.contains("--set file:<path>.subtype=")),
        "{log}"
    );
    assert!(!fx.dds("textures/a/rock_bump.dds").exists());
    // R1: the hint's form, with the file's path as written in the docs, works as typed.
    let o = fx.convert(&[
        "--accept-suggestions",
        "high",
        "--set",
        "file:textures/a/rock_bump.png.subtype=diffuse",
    ]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(fx.dds("textures/a/rock_bump.dds").exists());
}

/// DECISIONS S-mips-13: an unscoped filter the `_n` cannot use is an Info line on the console, not an error.
#[test]
fn unscoped_kaiser_prints_a_colour_only_line() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    fx.normal("wall_n.png");
    let o = fx.convert(&[
        "--verbose",
        "--set",
        "mips.filter=kaiser",
        "--set",
        "file:**/wall.png.subtype=diffuse",
        "--accept-suggestions",
        "high",
    ]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let log = text(&o.stderr);
    assert!(
        log.lines().any(|l| l.starts_with("info ")
            && l.ends_with(
                "wall_n.png: CFG-FILTER-IGNORED mips.filter = kaiser only affects colour maps; wall_n.png uses box"
            )),
        "{log}"
    );
    assert!(fx.dds("textures/a/wall_n.dds").exists());
}

/// Note NR8: a derived job that drops its source's per-file format prints one Info line. The CLI shows Info only for
/// named codes, so a dropped code would pass every engine test.
#[test]
fn a_dropped_inherited_format_prints_one_info_line() {
    let fx = Fx::new();
    fx.pbr_and_plain();
    fx.project_config(&format!(
        "{ALSO_ALL}\n[files.\"textures/pbr/arm/steel_n.png\"]\nformat = \"bc5\"\n"
    ));
    let o = fx.convert(&[HI[0], HI[1], "--verbose"]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let err = text(&o.stderr);
    let lines: Vec<&str> = err
        .lines()
        .filter(|l| l.contains("CFG-INHERIT-DROPPED"))
        .collect();
    assert_eq!(lines.len(), 1, "{err}");
    assert!(lines[0].starts_with("info "), "{}", lines[0]);
    assert!(lines[0].contains("steel_n"), "{}", lines[0]);
}

/// Note NQ9: an ignored `mips.anti_ringing` prints one run-level Info line, with no empty path label. The CLI shows
/// Info only for named codes, so a dropped code would pass every engine test.
#[test]
fn an_ignored_key_prints_one_info_line() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    fx.rgb("floor.png");
    fx.project_config("[defaults]\nmips = { anti_ringing = true }\n");
    let o = fx
        .sdc()
        .args(["convert", "--recursive", "--set", "subtype=diffuse", "-o"])
        .arg(fx.p("out"))
        .arg(fx.p("in"))
        .arg("--verbose")
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let all = format!("{}\n{}", text(&o.stdout), text(&o.stderr));
    let lines: Vec<&str> = all
        .lines()
        .filter(|l| l.contains("CFG-KEY-IGNORED"))
        .collect();
    assert_eq!(lines.len(), 1, "{all}");
    assert!(
        lines[0].starts_with("info CFG-KEY-IGNORED "),
        "{}",
        lines[0]
    );
    assert!(lines[0].contains("mips.anti_ringing"), "{}", lines[0]);
}

/// Note NR2: `rdo` on a Perceptual BC7 albedo, which RDO does not touch, prints one run-level Info line naming
/// Perceptual, once however many files; the opaque BC1 albedo of cs-standard has a level and prints none. The CLI shows
/// Info only for named codes, so a dropped code would pass every engine test.
#[test]
fn rdo_on_a_perceptual_albedo_prints_one_info_line() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    fx.rgb("floor.png");
    let run = |extra: &[&str]| {
        let mut args = vec![
            "--verbose",
            "--set",
            "subtype=diffuse",
            "--set",
            "alpha.policy=remove",
            "--set",
            "encoder.rdo=balanced",
        ];
        args.extend_from_slice(extra);
        let o = fx.convert(&args);
        assert_eq!(code(&o), 0, "{}", text(&o.stderr));
        text(&o.stderr)
    };
    let all = run(&["--set", "format=bc7", "--set", "encoder.perceptual=true"]);
    let lines: Vec<&str> = all.lines().filter(|l| l.contains("RDO-NO-LEVEL")).collect();
    assert_eq!(lines.len(), 1, "{all}");
    assert!(lines[0].starts_with("info RDO-NO-LEVEL "), "{}", lines[0]);
    assert!(lines[0].contains("Perceptual"), "{}", lines[0]);
    let all = run(&["--set", "format=bc1", "--set", "encoder.perceptual=true"]);
    assert!(!all.contains("RDO-NO-LEVEL"), "{all}");
}

/// Note NC2: BC6H on an 8-bit colour map is blocked, and the console names why.
#[test]
fn an_8_bit_bc6h_colour_prints_the_reason() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    let o = fx.convert(&[
        "--set",
        "subtype=diffuse",
        "--set",
        "format=bc6h_uf16",
        "--set",
        "color.tag=n/a",
    ]);
    let log = text(&o.stderr);
    assert!(
        log.contains("BC6H needs a 16-bit or deeper source without alpha (this source: 8-bit)"),
        "{log}"
    );
    assert!(!fx.dds("textures/a/wall.dds").exists());
}

/// Spec §8: a cs-only float format set for the whole batch under vanilla exits 2 before any work, for BC6H and for
/// RGBA16F alike (`Format::is_hdr`); nothing is written.
#[test]
fn a_float_format_for_the_whole_batch_under_vanilla_exits_2_before_work() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    for format in ["bc6h_uf16", "rgba16f"] {
        let o = fx.convert(&["--target", "vanilla", "--set", &format!("format={format}")]);
        assert_eq!(code(&o), 2, "{format}: {}", text(&o.stderr));
        // The error object alone: any event before it means work began.
        let ev = events(&o);
        assert_eq!(ev.len(), 1, "{format}: work began");
        assert_eq!(ev[0]["kind"], "error", "{format}");
        assert!(
            text(&o.stderr).contains(&format!(
                "--set format=\"{format}\" is unavailable for the whole batch under Vanilla"
            )),
            "{format}: {}",
            text(&o.stderr)
        );
        assert!(!fx.dds("textures/a/wall.dds").exists(), "{format}");
    }
}

/// Note PB1: an alpha that a swizzle takes from red is refused in RGB8, which cannot store it, and nothing is written.
#[test]
fn a_swizzled_alpha_in_rgb8_is_refused() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    let run = |swizzle: &str| {
        fx.convert(&[
            "--set",
            "subtype=diffuse",
            "--set",
            "format=rgb8",
            "--set",
            swizzle,
            "--set",
            "alpha.policy=data",
        ])
    };
    let o = run("channels.swizzle=rgbr");
    assert_eq!(code(&o), 1, "{}", text(&o.stderr));
    assert!(
        text(&o.stderr).contains("FMT-RGB8-ALPHA"),
        "{}",
        text(&o.stderr)
    );
    assert!(!fx.dds("textures/a/wall.dds").exists());
    let o = run("channels.swizzle=rgb1");
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(fx.dds("textures/a/wall.dds").exists());
}

/// Note LZ2: Kaiser on BC6H for an image above 1 uses tent, and the console says so in one Info line with the input's
/// path and the peak (hand value: the fixture peaks at 4). The CLI shows Info only for named codes, so a dropped code
/// would pass every engine test.
#[test]
fn hdr_kaiser_above_one_prints_a_range_line() {
    let fx = Fx::new();
    image::DynamicImage::ImageRgb32F(ImageBuffer::from_fn(16, 16, |x, y| {
        Rgb([4.0 * x as f32 / 15.0, 2.0 * y as f32 / 15.0, 0.25])
    }))
    .save(fx.p("in/textures/a/lamp.hdr"))
    .unwrap();
    let o = fx.convert(&[
        "--verbose",
        "--set",
        "subtype=glow",
        "--set",
        "format=bc6h_uf16",
        "--set",
        "color.tag=n/a",
        "--set",
        "alpha.policy=remove",
        "--set",
        "mips.filter=kaiser",
    ]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let log = text(&o.stderr);
    let lines: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("CFG-FILTER-RANGE"))
        .collect();
    assert_eq!(lines.len(), 1, "{log}");
    assert!(
        lines[0].starts_with("info ")
            && lines[0].contains("lamp.hdr: CFG-FILTER-RANGE ")
            && lines[0].ends_with("peaks at 4; used tent"),
        "{log}"
    );
}

#[test]
fn if_changed_skip_and_unknown_existing() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    fx.rgb("floor.png");
    let run = |extra: &[&str]| {
        let mut args = DIFFUSE.to_vec();
        args.extend(extra);
        fx.convert(&args)
    };
    let o = run(&[]);
    assert_eq!(code(&o), 0);
    assert_eq!(batch_done(&o)["converted"], 2);

    // Same sources and profile: both are up to date.
    let o = run(&[]);
    assert_eq!(code(&o), 0);
    assert_eq!(batch_done(&o)["up_to_date"], 2);
    assert_eq!(batch_done(&o)["converted"], 0);
    assert!(
        text(&o.stderr).contains("2 up to date"),
        "{}",
        text(&o.stderr)
    );

    // A changed source re-encodes only that file.
    fx.rgb_sized("wall.png", 32, 200);
    let o = run(&[]);
    assert_eq!(code(&o), 0);
    let done = batch_done(&o);
    assert_eq!(
        (done["converted"].as_u64(), done["up_to_date"].as_u64()),
        (Some(1), Some(1))
    );

    // A changed profile re-encodes everything.
    let o = run(&["--set", "alpha.threshold=100"]);
    assert_eq!(code(&o), 0);
    let done = batch_done(&o);
    assert_eq!(
        (done["converted"].as_u64(), done["up_to_date"].as_u64()),
        (Some(2), Some(0))
    );

    // Without the manifest the existing outputs are unknown: kept, reported, exit 1.
    std::fs::remove_file(fx.dds("_sdc/manifest.jsonl")).unwrap();
    let before = std::fs::read(fx.dds("textures/a/wall.dds")).unwrap();
    let o = run(&[]);
    assert_eq!(code(&o), 1, "{}", text(&o.stderr));
    assert!(text(&o.stderr).contains("OUT-UNKNOWN-EXISTING"));
    assert_eq!(
        skips(&o)
            .iter()
            .filter(|(_, c)| c.as_deref() == Some("OUT-UNKNOWN-EXISTING"))
            .count(),
        2
    );
    let done = batch_done(&o);
    assert_eq!(
        (
            done["converted"].as_u64(),
            done["skipped_intentional"].as_u64()
        ),
        (Some(0), Some(0))
    );
    assert_eq!(
        std::fs::read(fx.dds("textures/a/wall.dds")).unwrap(),
        before
    );

    // `--on-existing overwrite` replaces them and records them again.
    let o = run(&["--on-existing", "overwrite"]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(batch_done(&o)["converted"], 2);
    assert_eq!(batch_done(&o)["up_to_date"], 0);
    let o = run(&[]);
    assert_eq!(batch_done(&o)["up_to_date"], 2);
}

#[test]
fn on_existing_skip_keeps_outputs_without_failing_the_batch() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    fx.rgb("floor.png");
    assert_eq!(code(&fx.convert(&DIFFUSE)), 0);
    let wall = std::fs::read(fx.dds("textures/a/wall.dds")).unwrap();
    // A changed source would normally be re-encoded; `skip` keeps the old output whatever it says.
    fx.rgb_sized("wall.png", 32, 200);
    fx.rgb("new.png");
    let o = fx.convert(&["--set", "subtype=diffuse", "--on-existing", "skip"]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let done = batch_done(&o);
    assert_eq!(done["converted"], 1);
    assert_eq!(done["skipped"], 2);
    assert_eq!(done["skipped_intentional"], 2);
    assert_eq!(std::fs::read(fx.dds("textures/a/wall.dds")).unwrap(), wall);
    assert!(fx.dds("textures/a/new.dds").exists());

    // `overwrite` re-encodes regardless of the manifest.
    let o = fx.convert(&["--set", "subtype=diffuse", "--on-existing", "overwrite"]);
    assert_eq!(code(&o), 0);
    assert_eq!(batch_done(&o)["converted"], 3);
    assert_ne!(std::fs::read(fx.dds("textures/a/wall.dds")).unwrap(), wall);
}

#[test]
fn one_job_and_four_jobs_write_identical_files() {
    let fx = Fx::new();
    for (i, name) in ["a.png", "b.png", "c.png", "d.png"].into_iter().enumerate() {
        fx.rgb_sized(name, if i % 2 == 0 { 64 } else { 32 }, 40 + i as u8 * 50);
    }
    fx.normal("e_n.png");
    let one = fx.convert_to(
        "out1",
        &[
            "--jobs",
            "1",
            "--accept-suggestions",
            "high",
            "--set",
            "file:**/[a-d].png.subtype=diffuse",
        ],
    );
    assert_eq!(code(&one), 0, "{}", text(&one.stderr));
    let four = fx.convert_to(
        "out4",
        &[
            "--jobs",
            "4",
            "--accept-suggestions",
            "high",
            "--set",
            "file:**/[a-d].png.subtype=diffuse",
        ],
    );
    assert_eq!(code(&four), 0, "{}", text(&four.stderr));
    let (a, b) = (read_all(&fx.p("out1")), read_all(&fx.p("out4")));
    assert_eq!(a.len(), 5, "{:?}", a.keys().collect::<Vec<_>>());
    assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
    for (name, bytes) in &a {
        assert!(
            bytes == &b[name],
            "{name} differs between --jobs 1 and --jobs 4"
        );
    }
}

#[test]
fn intentional_skips_exit_0_and_unintended_ones_exit_1() {
    // DECISIONS Note I.
    // (a) A lone DDS next to the sources is skipped on purpose.
    let fx = Fx::new();
    fx.rgb("wall.png");
    fx.write("in/textures/a/other.dds", "not a real dds");
    let o = fx.convert(&DIFFUSE);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(skips(&o).contains(&("other.dds".into(), Some("IN-DDS-SKIPPED".into()))));
    let done = batch_done(&o);
    assert_eq!(
        (
            done["converted"].as_u64(),
            done["skipped"].as_u64(),
            done["skipped_intentional"].as_u64()
        ),
        (Some(1), Some(1), Some(1))
    );

    // (b) Two images for the same output are a duplicate to resolve: exit 1, nothing is intentional.
    fx.rgb("wall.tga");
    let o = fx.convert_to("out2", &DIFFUSE);
    assert_eq!(code(&o), 1, "{}", text(&o.stderr));
    let s = skips(&o);
    assert!(s.contains(&("wall.png".into(), Some("IN-DUPLICATE".into()))));
    assert!(s.contains(&("wall.tga".into(), Some("IN-DUPLICATE".into()))));
    assert_eq!(batch_done(&o)["skipped_intentional"], 1); // only other.dds
    assert!(!fx.p("out2/textures/a/wall.dds").exists());

    // (c) A DDS next to the image for the same output has no output of its own: the image converts, the DDS
    // is skipped on purpose, exit 0.
    std::fs::remove_file(fx.p("in/textures/a/wall.tga")).unwrap();
    fx.write("in/textures/a/wall.dds", "not a real dds");
    let o = fx.convert_to("out3", &DIFFUSE);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let s = skips(&o);
    assert!(s.contains(&("wall.dds".into(), Some("IN-DDS-SKIPPED".into()))));
    assert!(!s.iter().any(|(_, c)| c.as_deref() == Some("IN-DUPLICATE")));
    let done = batch_done(&o);
    assert_eq!(
        (
            done["converted"].as_u64(),
            done["skipped_intentional"].as_u64()
        ),
        (Some(1), Some(2))
    );
    assert!(fx.p("out3/textures/a/wall.dds").exists());
}

#[test]
fn raw_maps_pack_and_unused_ones_are_not_a_failure() {
    let fx = Fx::new();
    fx.normal("wall_n.png");
    fx.rgb("tile_roughness.png");
    fx.rgb("tile_opacity.png");
    let o = fx.convert(&["--accept-suggestions", "high"]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(fx.dds("textures/a/wall_n.dds").exists());
    assert!(fx.dds("textures/a/tile_rmaos.dds").exists());
    assert!(skips(&o).contains(&("tile_opacity.png".into(), Some("PACK-UNUSED-INPUT".into()))));
    assert!(!fx.dds("textures/a/tile_roughness.dds").exists());
    assert!(!fx.dds("textures/a/tile_opacity.dds").exists());
}

/// Helper textures (spec Goal 8, Note DY): the `helper.*` keys in `sdc.toml` work in the CLI as in the GUI, and the
/// CLI writes what the engine writes.
#[test]
fn helper_keys_in_sdc_toml_match_the_gui() {
    use engine::api::{BatchRequest, CancelToken, Engine};
    use engine::config::Target;
    use engine::events::{Reporter, VecSink};
    use engine::overrides::parse_set;
    use image::Luma;
    use std::sync::Arc;
    let fx = Fx::new();
    fx.rgb("x.png");
    let mask = |x: u32, y: u32| {
        if (x / 8 + y / 8).is_multiple_of(2) {
            255u8
        } else {
            0
        }
    };
    ImageBuffer::from_fn(32, 32, |x, y| Luma([mask(x, y)]))
        .save(fx.p("in/textures/a/x_mask.png"))
        .unwrap();
    fx.project_config(
        "[files.\"textures/a/x_mask\"]\nhelper.role = \"opacity\"\nhelper.fills = [\"diffuse.a\"]\n",
    );
    let sets = ["file:**/x.png.subtype=diffuse", "alpha.policy=blend"];
    let o = fx.convert(&["--set", sets[0], "--set", sets[1]]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(!fx.dds("textures/a/x_mask.dds").exists());
    let bytes = std::fs::read(fx.dds("textures/a/x.dds")).unwrap();
    let f = read_dds(&bytes).unwrap();
    let (w, h, r) = f.surfaces()[0].clone();
    let px = engine::decode::decode_level_rgba(f.format, w, h, &f.data[r]).unwrap();
    for (i, p) in px.iter().enumerate() {
        let (x, y) = (i as u32 % 32, i as u32 / 32);
        let a = (p[3] * 255.0).round() as u8;
        assert!(a.abs_diff(mask(x, y)) <= 1, "({x}, {y}): {a}");
    }
    let mut req = BatchRequest::new(vec![fx.p("in")], fx.p("out2"), Target::Cs);
    req.recursive = true;
    req.overrides = sets.iter().map(|s| parse_set(s).unwrap()).collect();
    let rep = Reporter::new(Arc::new(VecSink::default()), "cli-parity");
    let e = Engine::new().unwrap();
    let plan = e.plan(req, &rep, &CancelToken::default()).unwrap();
    e.run(plan, &rep, &CancelToken::default()).unwrap();
    assert_eq!(read_all(&fx.p("out")), read_all(&fx.p("out2")));
}

/// `x.png` and a helper `x_mask.png` whose `helper.fills` is `fills` (a TOML array body), under `extra` of `sdc.toml`.
fn helper_fixture(fills: &str, extra: &str) -> Fx {
    let fx = Fx::new();
    fx.rgb("x.png");
    ImageBuffer::from_fn(32, 32, |x, _| image::Luma([(x * 8) as u8]))
        .save(fx.p("in/textures/a/x_mask.png"))
        .unwrap();
    fx.project_config(&format!(
        "{extra}[files.\"textures/a/x_mask\"]\nhelper.role = \"opacity\"\nhelper.fills = [{fills}]\n"
    ));
    fx
}

const FILL_SETS: [&str; 4] = [
    "--set",
    "file:**/x.png.subtype=diffuse",
    "--set",
    "alpha.policy=blend",
];

/// Note NW4: a hand-set fill target that got no job while the helper fills another says why on stderr, in a plain
/// convert and in an Also export, and stdout gains no line. A helper that fills nothing has its own
/// PACK-UNUSED-INPUT line already, so it gets no second one; a target listed twice that lands says nothing (t4-r1 m2).
#[test]
fn a_hand_set_fill_that_cannot_land_says_why_on_stderr() {
    // The diffuse's alpha lands; no `_n` is planned, so `n.a` has no job.
    for also in [false, true] {
        let fx = helper_fixture("\"diffuse.a\", \"n.a\"", if also { ALSO_ALL } else { "" });
        let o = fx.convert(&FILL_SETS);
        let err = text(&o.stderr);
        let lines: Vec<&str> = err.lines().filter(|l| l.contains("not filled")).collect();
        assert_eq!(lines.len(), 1, "also={also}: {err}");
        assert!(
            lines[0].starts_with("helper x_mask.png: n.a not filled: ") && lines[0].contains("_n"),
            "{}",
            lines[0]
        );
        assert!(!text(&o.stdout).contains("not filled"), "stdout stays JSON");
    }
    let fx = helper_fixture("\"n.a\"", "");
    let err = text(&fx.convert(&FILL_SETS).stderr);
    assert!(
        err.contains("PACK-UNUSED-INPUT") && !err.contains("not filled"),
        "{err}"
    );
    // Listed twice, and landing: no line.
    let fx = helper_fixture("\"diffuse.a\", \"diffuse.a\"", "");
    let o = fx.convert(&FILL_SETS);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(
        !text(&o.stderr).contains("not filled"),
        "{}",
        text(&o.stderr)
    );
}

#[test]
fn a_file_that_fails_to_resolve_exits_1_and_the_rest_are_converted() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    fx.rgb("floor.png");
    // alpha.threshold 0 is outside 1..=254: a per-file CFG-INVALID error, not a usage error.
    let o = fx.convert(&[
        "--set",
        "subtype=diffuse",
        "--set",
        "file:**/wall.png.alpha.threshold=0",
    ]);
    assert_eq!(code(&o), 1, "{}", text(&o.stderr));
    assert!(text(&o.stderr).contains("CFG-INVALID"));
    let failed: Vec<Value> = events(&o)
        .into_iter()
        .filter(|e| e["kind"] == "file_failed")
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(file_name(&failed[0]), Some("wall.png"));
    assert_eq!(failed[0]["stage"], "resolve");
    assert_eq!(batch_done(&o)["failed"], 1);
    assert!(fx.dds("textures/a/floor.dds").exists());
    assert!(!fx.dds("textures/a/wall.dds").exists());
}

#[test]
fn unusable_settings_are_listed_and_every_config_is_really_read() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    let args = ["--dry-run", "--set", "subtype=diffuse"];
    assert_eq!(code(&fx.convert(&args)), 0);

    let skips = |setting: &str| {
        let o = fx.convert(&args);
        assert_eq!(code(&o), 0, "{}", text(&o.stderr));
        let skipped: Vec<String> = events(&o)
            .iter()
            .filter(|e| e["code"] == "CFG-SKIPPED")
            .map(|e| e["message"].to_string())
            .collect();
        assert_eq!(skipped.len(), 1, "{skipped:?}");
        assert!(skipped[0].contains(setting), "{skipped:?}");
    };

    // The user config under APPDATA is read: an unknown key is listed.
    fx.user_config("no_such_key = 1\n");
    skips("no_such_key");
    fx.user_config("[defaults\n"); // not TOML
    let o = fx.convert(&args);
    assert_eq!(code(&o), 2, "{}", text(&o.stderr));
    let ev = events(&o);
    assert_eq!(ev.len(), 1, "{}", text(&o.stdout));
    assert_eq!(ev[0]["kind"], "error");
    std::fs::remove_file(fx.p("appdata/sdc/config.toml")).unwrap();
    assert_eq!(code(&fx.convert(&args)), 0);

    // The same for the project config, found next to the input folder's root.
    fx.project_config(
        "[[rules]]\nmatch = { glob = \"**/*.png\" }\nsubtype = \"no_such_subtype\"\n",
    );
    let unavailable = fx.convert(&args);
    assert_eq!(code(&unavailable), 2);
    assert!(text(&unavailable.stdout).contains("no_such_subtype"));
    fx.project_config("[subtypes.diffuse]\nformat = \"bc9\"\n");
    skips("bc9");
    let missing = fx.p("missing.toml").to_string_lossy().to_string();
    let mut with_missing = args.to_vec();
    with_missing.extend(["--config", &missing]);
    assert_eq!(code(&fx.convert(&with_missing)), 2);

    // An invalid layer value that parses is a per-file CFG-INVALID (exit 1), not a config error.
    fx.project_config("[subtypes.diffuse]\nalpha = { threshold = 255 }\n");
    let o = fx.convert(&args);
    assert_eq!(code(&o), 1, "{}", text(&o.stderr));
    assert_eq!(planned(&o)["wall.png"]["status"]["state"], "error");
    assert_eq!(
        prov(&planned(&o)["wall.png"], "alpha.threshold"),
        "project_config"
    );
}

/// The bytes of a linear congruential generator seeded with `seed`.
fn lcg(seed: u32) -> impl FnMut() -> u8 {
    let mut state = seed;
    move || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (state >> 24) as u8
    }
}

/// Deterministic white noise (an LCG) at `in/textures/a/<name>`.
fn noise(fx: &Fx, name: &str) {
    let mut next = lcg(12345);
    ImageBuffer::from_fn(64, 64, |_, _| Rgb([next(), next(), next()]))
        .save(fx.p(&format!("in/textures/a/{name}")))
        .unwrap();
}

#[test]
fn convert_help_lists_canonical_effort_values() {
    let o = Fx::new()
        .sdc()
        .args(["convert", "--help"])
        .output()
        .unwrap();
    assert_eq!(code(&o), 0);
    let help = text(&o.stdout);
    for example in [
        "encoder.effort=fast",
        "encoder.bc1_search=default",
        "encoder.bc45_search_radius=max",
        "ultrafast, fast, default, max",
    ] {
        assert!(help.contains(example), "{example}: {help}");
    }
    for alias in ["veryfast", "basic", "veryslow", "slowest"] {
        assert!(!help.contains(alias), "{alias}: {help}");
    }
}

/// Notes PS4, PU: no flags of their own, so `--set`'s help is where the limit and the switch are found.
#[test]
fn convert_help_names_the_bake_limit_and_its_switch() {
    let o = Fx::new()
        .sdc()
        .args(["convert", "--help"])
        .output()
        .unwrap();
    assert_eq!(code(&o), 0);
    let help = text(&o.stdout);
    let help = help.split_whitespace().collect::<Vec<_>>().join(" ");
    for part in [
        "--set subtype:rmaos.mips.bake_clamp=0.4",
        "(above 0, up to 1; default 0.25)",
        "--set subtype:rmaos.mips.variance_bake=false` turns that bake off",
    ] {
        assert!(help.contains(part), "{part}: {help}");
    }
}

#[test]
fn effort_spellings_resolve_and_encode_through_convert() {
    let fx = Fx::new();
    let mut next = lcg(137);
    ImageBuffer::from_fn(32, 32, |_, _| Rgb([next(), next(), next()]))
        .save(fx.p("in/textures/a/swatch.png"))
        .unwrap();
    let mut previous = BTreeMap::new();
    for (input, canonical) in [
        ("ultrafast", "ultrafast"),
        ("fast", "fast"),
        ("default", "default"),
        ("max", "max"),
        ("veryfast", "fast"),
        ("basic", "fast"),
        ("veryslow", "default"),
        ("slowest", "default"),
        ("slow", "default"),
    ] {
        let out = format!("out_{input}");
        let o = fx.convert_to(
            &out,
            &[
                "--set",
                "subtype=diffuse",
                "--set",
                "format=bc7",
                "--set",
                "encoder.rdo=off",
                "--set",
                &format!("encoder.effort={input}"),
            ],
        );
        assert_eq!(code(&o), 0, "{input}: {}", text(&o.stderr));
        let log = std::fs::read_to_string(fx.p(&out).join("_sdc/manifest.jsonl")).unwrap();
        let record: Value = serde_json::from_str(log.trim()).unwrap();
        assert_eq!(record["profile"]["encoder"]["effort"], canonical, "{input}");
        let bytes = std::fs::read(fx.p(&out).join("textures/a/swatch.dds")).unwrap();
        if let Some(other) = previous.get(canonical) {
            assert!(other == &bytes, "{input} must match {canonical}");
        } else {
            assert!(
                previous.values().all(|other| other != &bytes),
                "{canonical} must produce distinct DDS bytes"
            );
            previous.insert(canonical, bytes);
        }
    }
    let o = fx.convert(&["--set", "encoder.effort=impossible"]);
    assert_eq!(code(&o), 2);
    assert!(
        text(&o.stderr).contains("impossible"),
        "{}",
        text(&o.stderr)
    );
}

/// The published radius spellings reach distinct searches. The legacy spelling resolves to Default.
#[test]
fn bc45_search_radius_spellings_reach_the_encoder() {
    let fx = Fx::new();
    let mut next = lcg(777);
    let grey: Vec<u8> = (0..32 * 32).map(|_| next()).collect();
    ImageBuffer::from_fn(32, 32, |x, y| image::Luma([grey[(y * 32 + x) as usize]]))
        .save(fx.p("in/textures/a/g.png"))
        .unwrap();
    let texels: Vec<[u8; 4]> = grey.iter().map(|&g| [g, g, g, 255]).collect();
    let src = encoders_sys::gather_blocks(&texels, 32, 32);
    let mut payloads: BTreeMap<&str, Vec<u8>> = BTreeMap::new();
    let spellings = [
        ("fast", Some(4)),
        ("default", Some(5)),
        ("slowest", None),
        ("max", None),
    ];
    // Each spelling with an rgbcx radius checks its payload (64 BC4 blocks) against the pin of rgbcx's bytes, written
    // while the payload was also compared with the vendored C++ (it left the build after commit e2423519).
    let mut pins = pins::Pins::open(
        &pins::test_dir("cli_convert"),
        "bc45_search_radius_spellings_reach_the_encoder",
    );
    let key = |spelling: &str, r: u32| format!("format=bc4:spelling={spelling}:radius={r}");
    let want_pins: Vec<_> = spellings
        .iter()
        .filter_map(|&(spelling, r)| {
            r.map(|r| pins::expect(key(spelling, r), 32 / 4 * (32 / 4), 8))
        })
        .collect();
    for (spelling, r) in spellings {
        let out = format!("out_{spelling}");
        let setting = format!("encoder.bc45_search_radius={spelling}");
        let o = fx.convert_to(
            &out,
            &[
                "--set",
                "subtype=height",
                "--set",
                "format=bc4",
                "--set",
                &setting,
            ],
        );
        assert_eq!(code(&o), 0, "{spelling}: {}", text(&o.stderr));
        let manifest = std::fs::read_to_string(fx.p(&out).join("_sdc/manifest.jsonl")).unwrap();
        let records: Vec<Value> = manifest
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(records.len(), 1, "{spelling}: {manifest}");
        assert_eq!(
            records[0]["profile"]["encoder"]["bc45_search_radius"],
            if spelling == "slowest" {
                "default"
            } else {
                spelling
            },
            "{spelling}"
        );
        let dds = std::fs::read_dir(fx.p(&out).join("textures/a"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.extension().is_some_and(|x| x == "dds"))
            .unwrap();
        let f = read_dds(&std::fs::read(dds).unwrap()).unwrap();
        let (w, h, range) = f.surfaces()[0].clone();
        assert_eq!((w, h), (32, 32));
        let payload = f.data[range].to_vec();
        // `max` has no rgbcx counterpart to pin.
        if let Some(r) = r {
            pins.check(&key(spelling, r), &payload, (src.len() / 16) as u64);
        }
        payloads.insert(spelling, payload);
    }
    assert_eq!(payloads["slowest"], payloads["default"]);
    assert_ne!(payloads["fast"], payloads["default"]);
    assert_ne!(payloads["max"], payloads["default"]);
    pins.finish(&want_pins);
}

/// A layered value is not only reported: the engine acts on it. A noisy source misses the fixed 30 dB mip
/// threshold (`VAL-MIP-ERROR`) on several mips, and each layer can move `validation.mips`.
#[test]
fn a_layered_validation_mips_changes_what_validation_reports() {
    let fx = Fx::new();
    noise(&fx, "noise.png");
    let mip_errors = |o: &Output| -> Vec<String> {
        events(o)
            .iter()
            .filter(|e| e["kind"] == "warning" && e["code"] == "VAL-MIP-ERROR")
            .map(|e| e["message"].as_str().unwrap().to_string())
            .collect()
    };
    // The defaults (`alpha.exact_opaque` off, alpha removed) hold the decoded-alpha guarantee on this noise (fix
    // batch 41), so every run exits 0 and only the warning moves.
    let mut base = DIFFUSE.to_vec();
    base.push("--validate");
    let o = fx.convert(&base);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(
        mip_errors(&o).iter().any(|m| m.contains("< 30.0 dB")),
        "{:?}",
        mip_errors(&o)
    );

    let all = mip_errors(&o).len();

    fx.user_config(
        "[subtypes.diffuse]
validation = { mips = \"smallest\" }
",
    );
    let o = fx.convert_to("out2", &base);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(mip_errors(&o).len() < all, "{:?}", mip_errors(&o));

    let mut args = base.to_vec();
    args.extend(["--set", "validation.mips=all"]);
    let o = fx.convert_to("out3", &args);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(mip_errors(&o).len(), all, "{:?}", mip_errors(&o));
}

/// No setting reaches an error-severity `VAL-*` code, so exit 4 is triggered by the engine's test-only hook: the
/// named file's validation report gets one `VAL-HEADER` error. The variable is set on the child process only.
const FAIL_VALIDATION_ON: (&str, &str) = ("SDC_TEST_FAIL_VALIDATION", "checker");

impl Fx {
    fn convert_failing_validation(&self, extra: &[&str]) -> Output {
        self.sdc()
            .env(FAIL_VALIDATION_ON.0, FAIL_VALIDATION_ON.1)
            .args([
                "convert",
                "--json",
                "--verbose",
                "--recursive",
                "--set",
                "subtype=diffuse",
            ])
            .args(extra)
            .arg("-o")
            .arg(self.p("out"))
            .arg(self.p("in"))
            .output()
            .unwrap()
    }
}

/// Spec §8: a written output that fails validation exits 4, and a partial batch (1) outranks it.
#[test]
fn failed_validation_exits_4_unless_the_batch_is_also_partial() {
    let fx = Fx::new();
    fx.rgb("checker.png");
    let o = fx.convert_failing_validation(&["--validate"]);
    assert_eq!(code(&o), 4, "{}", text(&o.stderr));
    let done = batch_done(&o);
    assert_eq!(
        (
            done["converted"].as_u64(),
            done["validation_failed"].as_u64()
        ),
        (Some(1), Some(1))
    );
    assert!(text(&o.stderr).contains("[VALIDATION FAILED]"));
    assert!(text(&o.stderr).contains("VAL-HEADER"));
    // The output is still written (the report says so; the file is not deleted).
    assert!(fx.dds("textures/a/checker.dds").exists());
    // A failed validation is not up to date: the next run encodes it again and reports it again.
    let o = fx.convert_failing_validation(&["--validate"]);
    assert_eq!(code(&o), 4, "{}", text(&o.stderr));
    assert_eq!(batch_done(&o)["converted"], 1);

    // Partial (exit 1) outranks validation failed (exit 4).
    fx.rgb("bad.png");
    let o = fx.convert_failing_validation(&[
        "--validate",
        "--set",
        "file:**/bad.png.alpha.threshold=0",
    ]);
    assert_eq!(code(&o), 1, "{}", text(&o.stderr));
    assert_eq!(batch_done(&o)["validation_failed"], 1);
}

/// Validation runs only with `--validate` (Note LG): without it the same failing fixture exits 0 and the record says
/// `validation.skipped`.
#[test]
fn convert_validates_only_with_the_flag() {
    let fx = Fx::new();
    fx.rgb("checker.png");
    let o = fx.convert_failing_validation(&[]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let done = batch_done(&o);
    assert_eq!(done["validation_failed"], 0);
    assert_eq!(done["converted"], 1);
    let err = text(&o.stderr);
    assert!(!err.contains("[VALIDATION FAILED]"), "{err}");
    assert!(!err.contains("VAL-HEADER"), "{err}");
    assert!(err.contains("failed, validation off,"), "{err}");
    let lines = manifest_lines(&fx.p("out"));
    let rec: Value = serde_json::from_str(lines.last().unwrap()).unwrap();
    assert_eq!(rec["validation"]["skipped"], true, "{rec}");
    assert_eq!(rec["validation"]["passed"], true, "{rec}");

    let o = fx.convert_failing_validation(&["--validate", "--on-existing", "overwrite"]);
    assert_eq!(code(&o), 4, "{}", text(&o.stderr));
    let err = text(&o.stderr);
    assert!(err.contains("[VALIDATION FAILED]"), "{err}");
    assert!(!err.contains("validation off"), "{err}");
    assert!(err.contains("1 failed validation,"), "{err}");
    assert!(!err.contains("complex types only"), "{err}");
}

#[test]
fn convert_validate_checks_in_place_and_exits_4_on_a_failure() {
    let fx = Fx::new();
    fx.rgb("checker.png");
    assert_eq!(code(&fx.convert_failing_validation(&[])), 0);
    let path = fx.dds("textures/a/checker.dds");
    let bytes = std::fs::read(&path).unwrap();
    let o = fx.convert_failing_validation(&["--validate"]);
    let err = text(&o.stderr);
    assert_eq!(code(&o), 4, "{err}");
    let skipped = events(&o)
        .into_iter()
        .find(|e| e["kind"] == "file_skipped")
        .unwrap();
    assert_eq!(skipped["skip"], "up_to_date");
    assert_eq!(skipped["check_passed"], false);
    let done = batch_done(&o);
    for (field, n) in [
        ("converted", 0),
        ("up_to_date", 1),
        ("checked", 1),
        ("checked_failed", 1),
    ] {
        assert_eq!(done[field], n, "{done}");
    }
    for fragment in [
        "VAL-HEADER",
        ": up to date; checked in place: failed validation",
        "1 checked in place (1 failed)",
    ] {
        assert!(err.contains(fragment), "{err}");
    }
    assert!(!err.contains("[VALIDATION FAILED]"), "{err}");
    assert!(std::fs::read(path).unwrap() == bytes);
    let lines = manifest_lines(&fx.p("out"));
    let rec: Value = serde_json::from_str(lines.last().unwrap()).unwrap();
    assert_eq!(rec["output"], "textures/a/checker.dds");
    assert_eq!(rec["validation"]["passed"], false);
    assert!(rec["validation"].get("skipped").is_none());

    let o = fx.convert_failing_validation(&["--validate"]);
    assert_eq!(code(&o), 4);
    assert_eq!(batch_done(&o)["converted"], 1);
    assert_eq!(batch_done(&o)["checked"], 0);
    assert!(text(&o.stderr).contains("[VALIDATION FAILED]"));
}

/// The checked file sits under `textures/terrain/`, which takes no direction weights (R2-2), so its vanilla twin is a
/// copy; the fixture's `clutter/cup_n` takes weights in the cs phase and is never copied (Note NL5).
#[test]
fn a_failed_pbr_check_reencodes_the_vanilla_copy() {
    let fx = Fx::new();
    fx.pbr_and_plain();
    let mug = fx.p("in/textures/terrain/clutter/mug_n.png");
    std::fs::create_dir_all(mug.parent().unwrap()).unwrap();
    ImageBuffer::from_pixel(16, 16, Rgb([128u8, 128, 255]))
        .save(mug)
        .unwrap();
    fx.project_config(ALSO_ALL);
    let run = |args: &[&str]| {
        fx.convert_cmd("out", args)
            .env("SDC_TEST_FAIL_VALIDATION", "mug_n")
            .output()
            .unwrap()
    };
    let key = "textures/terrain/clutter/mug_n.dds";
    let van = fx.dds("in Vanilla");
    let latest = |folder: &Path| {
        engine::manifest::Manifest::at(folder)
            .read()
            .unwrap()
            .into_values()
            .find(|entry| entry.output == key)
            .unwrap()
            .raw
    };
    assert_eq!(code(&run(&HI)), 0);
    let copy = latest(&van);
    assert!(!copy["copied_from"].is_null());
    let o = run(&[HI[0], HI[1], "--validate"]);
    let err = text(&o.stderr);
    assert_eq!(code(&o), 4, "{err}");
    assert_eq!(latest(&fx.dds("in PBR"))["validation"]["passed"], false);
    let after = latest(&van);
    assert!(after.get("copied_from").is_none());
    assert_eq!(after["validation"]["passed"], false);
    let ev = events(&o);
    assert!(ev.iter().any(|e| e["job_key"] == key
        && e["kind"] == "file_skipped"
        && e["reason"] == "up to date; checked in place: failed validation"));
    assert!(ev
        .iter()
        .any(|e| e["job_key"] == format!("in Vanilla/{key}") && e["kind"] == "file_done"));
}

#[test]
fn a_check_in_a_later_also_phase_keys_its_events_with_the_phase_prefix() {
    let fx = Fx::new();
    fx.pbr_and_plain();
    fx.project_config(ALSO_ALL);
    assert_eq!(code(&fx.convert_cmd("out", &HI).output().unwrap()), 0);
    let o = fx
        .convert_cmd("out", &[HI[0], HI[1], "--validate"])
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let checked: Vec<String> = events(&o)
        .iter()
        .filter(|e| {
            e["kind"] == "file_skipped"
                && e["reason"]
                    .as_str()
                    .is_some_and(|r| r.ends_with("checked in place"))
        })
        .map(|e| e["job_key"].as_str().unwrap().to_string())
        .collect();
    // The key the phase's other events carry (a file_done of the same output in the first run uses it too).
    let key = "in Vanilla/textures/arm/steel.dds";
    assert!(checked.iter().any(|k| k == key), "{checked:?}");
}

/// Note LY (review r2 I3): a Vanilla copy the export keeps (its file was edited, size and mtime unchanged) is listed once
/// on the Vanilla phase's `batch_done` line, not twice and not on another phase's. Catches the copy summary's list
/// added to the run's again, and the row carried on another phase's line. The file is under `textures/terrain/`, which
/// takes no direction weights (R2-2), so its Vanilla twin is a copy (Note NL5).
#[test]
fn an_also_copy_refusal_is_one_json_line_row() {
    const KEY: &str = "textures/terrain/clutter/mug_n.dds";
    let fx = Fx::new();
    fx.pbr_and_plain();
    let mug = fx.p("in/textures/terrain/clutter/mug_n.png");
    std::fs::create_dir_all(mug.parent().unwrap()).unwrap();
    ImageBuffer::from_pixel(16, 16, Rgb([128u8, 128, 255]))
        .save(&mug)
        .unwrap();
    fx.project_config("[export]\nalso = [\"vanilla\"]\n");
    assert_eq!(code(&fx.convert_cmd("out", &HI).output().unwrap()), 0);
    let van = fx.dds("in Vanilla");
    let record = engine::manifest::Manifest::at(&van)
        .read()
        .unwrap()
        .into_values()
        .find(|entry| entry.output == KEY)
        .unwrap()
        .raw;
    assert!(!record["copied_from"].is_null(), "premise: a copy");
    let copy = van.join(KEY);
    let mtime = std::fs::metadata(&copy).unwrap().modified().unwrap();
    let mut bytes = std::fs::read(&copy).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    std::fs::write(&copy, &bytes).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&copy)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
    ImageBuffer::from_pixel(16, 16, Rgb([100u8, 150, 255]))
        .save(&mug)
        .unwrap();
    let o = fx.convert_cmd("out", &HI).output().unwrap();
    let ev = events(&o);
    let carrying: Vec<&Value> = ev
        .iter()
        .filter(|e| e["kind"] == "batch_done")
        .filter(|e| e["not_written"].as_array().is_some_and(|a| !a.is_empty()))
        .collect();
    assert_eq!(carrying.len(), 1, "{}", text(&o.stdout));
    // The Vanilla phase's line: the batch of the copy's own skip event.
    let skip = ev
        .iter()
        .find(|e| e["kind"] == "file_skipped" && e["job_key"] == format!("in Vanilla/{KEY}"))
        .expect("the copy's skip event");
    assert_eq!(carrying[0]["batch"], skip["batch"]);
    let rows = carrying[0]["not_written"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(
        rows[0]["path"]
            .as_str()
            .unwrap()
            .ends_with(&format!("in Vanilla/{KEY}")),
        "{rows:?}"
    );
    assert_eq!(std::fs::read(&copy).unwrap(), bytes, "the edit stays");
    let err = text(&o.stderr);
    assert!(err.contains("Not written (1):"), "{err}");
}

/// One output overwritten with `theirs` and its source changed: the rerun has a file it must not replace.
fn a_foreign_output(fx: &Fx) -> PathBuf {
    fx.rgb("wall.png");
    assert_eq!(code(&fx.convert(&DIFFUSE)), 0);
    let out = fx.dds("textures/a/wall.dds");
    std::fs::write(&out, b"theirs").unwrap();
    fx.rgb_sized("wall.png", 32, 200);
    out
}

/// Note LY: the run lists what it kept, on stderr after `done:`, with the hint for the mode; stdout stays JSON. Catches:
/// no section, the section before `done:`, and the section on stdout.
#[test]
fn a_kept_output_is_listed_after_the_run() {
    let fx = Fx::new();
    let out = a_foreign_output(&fx);
    let o = fx.convert(&DIFFUSE);
    let err = text(&o.stderr);
    assert_eq!(code(&o), 1, "{err}");
    assert_eq!(std::fs::read(&out).unwrap(), b"theirs");
    let at = |needle: &str| {
        err.find(needle)
            .unwrap_or_else(|| panic!("{needle}: {err}"))
    };
    assert!(at("done:") < at("Not written (1):"), "{err}");
    // The section's own line (the per-file warning above it names the file too).
    let line = err[at("Not written (1):")..]
        .lines()
        .nth(1)
        .unwrap_or_else(|| panic!("{err}"));
    assert!(
        line.starts_with("  ")
            && line.contains("wall.dds")
            && line.ends_with("changed since Tessalith wrote it"),
        "{line}"
    );
    assert!(at("Not written (1):") < at("run again with --overwrite-foreign"));
    assert!(
        text(&o.stdout).lines().all(|l| l.starts_with('{')),
        "{}",
        text(&o.stdout)
    );
}

/// Catches the flag left unmapped: the rerun would keep the file again.
#[test]
fn overwrite_foreign_writes_them_on_a_rerun() {
    let fx = Fx::new();
    let out = a_foreign_output(&fx);
    let mut args = DIFFUSE.to_vec();
    args.push("--overwrite-foreign");
    let o = fx.convert(&args);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(!text(&o.stderr).contains("Not written"));
    assert!(read_dds(&std::fs::read(&out).unwrap()).is_ok());
}

/// Catches a flag that is accepted with a mode that never reads it.
#[test]
fn overwrite_foreign_needs_if_changed() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    for mode in ["skip", "overwrite"] {
        let o = fx.convert(&["--on-existing", mode, "--overwrite-foreign"]);
        let err = text(&o.stderr);
        assert_eq!(code(&o), 2, "{mode}: {err}");
        assert!(
            err.contains("--overwrite-foreign applies only with --on-existing if-changed"),
            "{err}"
        );
    }
}

/// DECISIONS Note M5: `--set packing.fill.<role>` writes a packed channel that has no source; it is provenance
/// `fill:<v>` and not a defaulted channel.
#[test]
fn a_set_fill_writes_a_packed_channel_without_a_source() {
    let fx = Fx::new();
    fx.rgb("tile_ao.png");
    let o = fx.convert(&["--set", "packing.fill.metallic=255"]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let job = &planned(&o)["tile_ao.png"];
    assert_eq!(job["provenance"]["pack.g"], "fill:255");
    assert_eq!(job["profile"]["packing"]["fill"]["metallic"], 255);
    assert_eq!(
        job["pack"]["channels"][1],
        serde_json::json!({ "from": "fill", "role": "metallic", "code": 255 })
    );
    let defaulted: Vec<String> = events(&o)
        .iter()
        .filter(|e| e["kind"] == "warning" && e["code"] == "PACK-DEFAULTED")
        .map(|e| e["data"]["channel"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(defaulted, ["R", "A"]);
    assert!(fx.dds("textures/a/tile_rmaos.dds").exists());
}

/// DECISIONS S6: `--set reencode=true` passes the up-front check (it is not a profile field) and opts a DDS input in.
#[test]
fn set_reencode_true_converts_a_dds_input() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    let o = fx.convert(&["--target", "vanilla", "--set", "subtype=diffuse"]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    std::fs::rename(
        fx.dds("textures/a/wall.dds"),
        fx.p("in/textures/a/wall.dds"),
    )
    .unwrap();
    std::fs::remove_file(fx.p("in/textures/a/wall.png")).unwrap();
    // Without the opt-in the DDS is skipped and nothing is written.
    let o = fx.convert_to("out2", &["--target", "vanilla", "--set", "subtype=diffuse"]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(!fx.p("out2/textures/a/wall.dds").exists());
    let o = fx.convert_to(
        "out2",
        &[
            "--target",
            "vanilla",
            "--set",
            "subtype=diffuse",
            "--set",
            "reencode=true",
        ],
    );
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let out = read_dds(&std::fs::read(fx.p("out2/textures/a/wall.dds")).unwrap()).unwrap();
    assert_eq!(out.format, DdsPixelFormat::Bc7 { srgb: false });
}

/// Note FM29: an NPOT file converts at its power-of-two size (48x40 becomes 32x16, exit 0); the 1.x
/// `resize = pot-down` is refused.
#[test]
fn an_npot_file_converts_at_its_power_of_two_size() {
    let fx = Fx::new();
    ImageBuffer::from_fn(48, 40, |x, y| Rgb([x as u8 * 5, y as u8 * 6, 90]))
        .save(fx.p("in/textures/a/odd.png"))
        .unwrap();
    let o = fx.convert(&DIFFUSE);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(skips(&o).is_empty());
    let f = read_dds(&std::fs::read(fx.dds("textures/a/odd.dds")).unwrap()).unwrap();
    assert_eq!((f.width, f.height), (32, 16));
    let o = fx.convert(&[
        DIFFUSE[0],
        DIFFUSE[1],
        "--set",
        "file:odd.png.resize=pot-down",
    ]);
    assert_ne!(code(&o), 0);
    assert!(
        text(&o.stderr).contains("unknown variant `pot-down`"),
        "{}",
        text(&o.stderr)
    );
}

#[test]
fn the_manifest_records_the_shader() {
    let fx = Fx::new();
    fx.rgb("wall_d.png");
    fx.normal("wall_n.png");
    let o = fx.convert(&[
        "--target",
        "vanilla",
        "--accept-suggestions",
        "high",
        "--set",
        "set:wall.shader=hair",
    ]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let manifest = std::fs::read_to_string(fx.dds("_sdc/manifest.jsonl")).unwrap();
    let rec: Value = manifest
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|v| v["output"].as_str().unwrap().ends_with("wall_d.dds"))
        .expect("a wall_d.dds record");
    assert_eq!(
        rec["shader"],
        serde_json::json!({ "shader": "hair", "provenance": "set" })
    );
}

/// M6 Track D spec §3: a preset in `%APPDATA%\sdc\presets\` is usable by `--preset <id>` with no other flag.
#[test]
fn a_user_folder_preset_is_usable_by_id() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    fx.write(
        "appdata/sdc/presets/mine.toml",
        "schema_version = 1\nid = \"mine\"\nversion = \"1.0.0\"\nbase = \"cs-quality\"\n[subtypes.diffuse]\nformat = \"bc1\"\n",
    );
    let o = fx.convert(&["--preset", "mine", DIFFUSE[0], DIFFUSE[1]]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(
        fx.format("textures/a/wall.dds"),
        DdsPixelFormat::Bc1 { srgb: false }
    );
}

/// M6 Track D spec §1: `--preset cs-compact` writes an opaque colour map as BC1 and halves a data map (larger side
/// above 512). A packed `_rmaos` halves once after assembly, beside its halved `_n` (Review Focus 3).
#[test]
fn cs_compact_writes_bc1_colour_and_half_size_normals() {
    let fx = Fx::new();
    fx.rgb("trim_d.png");
    ImageBuffer::from_fn(1024, 1024, |_, _| Rgb([128u8, 128, 255]))
        .save(fx.p("in/textures/a/wall_n.png"))
        .unwrap();
    fx.rgb_sized("wall_roughness.png", 1024, 90);
    fx.rgb_sized("wall_ao.png", 1024, 200);
    let o = fx.convert(&["--preset", "cs-compact", "--accept-suggestions", "high"]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(
        fx.format("textures/a/trim_d.dds"),
        DdsPixelFormat::Bc1 { srgb: false }
    );
    let c = read_dds(&std::fs::read(fx.dds("textures/a/trim_d.dds")).unwrap()).unwrap();
    assert_eq!((c.width, c.height), (32, 32));
    let n = read_dds(&std::fs::read(fx.dds("textures/a/wall_n.dds")).unwrap()).unwrap();
    assert_eq!((n.width, n.height), (512, 512));
    let p = read_dds(&std::fs::read(fx.dds("textures/a/wall_rmaos.dds")).unwrap()).unwrap();
    assert_eq!((p.width, p.height), (512, 512));
}

/// Note AZ: `cpm` is a hard error everywhere (unreleased, no alias): the flag, a config's target and the preset.
#[test]
fn cpm_is_rejected_as_target_config_and_preset() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    let args = ["--dry-run", "--set", "subtype=diffuse"];
    for extra in [&["--target", "cpm"][..], &["--preset", "cpm-quality"]] {
        let o = fx.convert(&[&args[..], extra].concat());
        assert_eq!(code(&o), 2, "{extra:?}: {}", text(&o.stderr));
        assert!(text(&o.stderr).contains("cpm"), "{}", text(&o.stderr));
    }
    fx.project_config("target = \"cpm\"\n");
    let o = fx.convert(&args);
    assert_eq!(code(&o), 2, "{}", text(&o.stderr));
    assert!(text(&o.stderr).contains("cpm"), "{}", text(&o.stderr));
}

/// Audit REPORT #3 (Note BC): `-o` equal to the input folder converts beside the sources, and the S6 guard still
/// refuses to write a re-encoded DDS over itself.
#[test]
fn an_output_root_equal_to_the_input_converts_in_place_and_never_overwrites_a_source_dds() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    let args = ["--target", "vanilla", "--set", "subtype=diffuse"];
    let o = fx.convert_to("in", &args);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let dds = fx.p("in/textures/a/wall.dds");
    let before = std::fs::read(&dds).expect("converted in place");
    std::fs::remove_file(fx.p("in/textures/a/wall.png")).unwrap();
    let o = fx.convert_to("in", &[&args[..], &["--set", "reencode=true"]].concat());
    assert_ne!(code(&o), 0, "{}", text(&o.stderr));
    assert!(
        text(&o.stdout).contains("would overwrite the source DDS"),
        "{}",
        text(&o.stdout)
    );
    assert_eq!(std::fs::read(&dds).unwrap(), before);
}

/// Review M3 (Note BC2): an in-place re-run finds its own earlier outputs as DDS inputs. Those whose manifest record
/// still matches the file on disk are folded into one counted IN-DDS-SKIPPED warning, not one skip per file.
#[test]
fn earlier_outputs_in_place_are_one_counted_line() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    fx.rgb("door.png");
    let args = ["--target", "vanilla", "--set", "subtype=diffuse"];
    let o = fx.convert_to("in", &args);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let o = fx.convert_to("in", &args);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let dds_skips: Vec<_> = skips(&o)
        .into_iter()
        .filter(|(_, c)| c.as_deref() == Some("IN-DDS-SKIPPED"))
        .collect();
    assert!(dds_skips.is_empty(), "{dds_skips:?}");
    let folded: Vec<Value> = events(&o)
        .into_iter()
        .filter(|e| e["kind"] == "warning" && e["code"] == "IN-DDS-SKIPPED")
        .collect();
    assert_eq!(folded.len(), 1, "{folded:?}");
    assert!(
        folded[0]["message"]
            .as_str()
            .unwrap()
            .starts_with("2 earlier outputs"),
        "{}",
        folded[0]
    );
}

// ---- Track A Task 10 (Note CN): `[export] also` in sdc.toml drives `engine::also` ----

impl Fx {
    /// A PBR set `textures/pbr/arm/steel` (albedo, `_n`, `_rmaos`) and a plain set `textures/clutter/cup`.
    fn pbr_and_plain(&self) {
        let px = |name: &str, c: [u8; 3]| {
            let path = self.p(&format!("in/textures/{name}"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            ImageBuffer::from_pixel(16, 16, Rgb(c)).save(path).unwrap();
        };
        px("pbr/arm/steel.png", [200, 200, 200]);
        px("pbr/arm/steel_n.png", [128, 128, 255]);
        px("pbr/arm/steel_rmaos.png", [128, 255, 200]);
        px("clutter/cup.png", [90, 120, 150]);
        px("clutter/cup_n.png", [128, 128, 255]);
    }
}

const HI: [&str; 2] = ["--accept-suggestions", "high"];
const ALSO_ALL: &str = "[export]\nalso = [\"vanilla\", \"cm\"]\n";

#[test]
fn also_in_sdc_toml_writes_three_folders_under_o() {
    let fx = Fx::new();
    fx.pbr_and_plain();
    fx.project_config(ALSO_ALL);
    let o = fx.convert(&HI);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    for f in ["in PBR", "in Vanilla", "in CM"] {
        assert!(fx.dds(f).is_dir(), "{f}");
    }
    assert!(fx.dds("in PBR/textures/pbr/arm/steel.dds").exists());
    assert!(
        fx.dds("in Vanilla/textures/arm/steel.dds").exists(),
        "TA12 folds pbr"
    );
    assert!(fx.dds("in CM/textures/arm/steel_m.dds").exists());
    // Not today's layout.
    assert!(!fx.dds("textures").exists());
    // The JSON stream carries all three phases.
    let done = events(&o)
        .iter()
        .filter(|e| e["kind"] == "batch_done")
        .count();
    assert_eq!(done, 3);
}

/// Note HQ1 (fix round 1): the Also folders go beside each other in `-o` itself, not below the output root a
/// `textures` input moves to, and each folder keeps the `textures` folder.
#[test]
fn also_from_a_textures_root_writes_its_folders_in_o() {
    let fx = Fx::new();
    fx.pbr_and_plain();
    fx.write("in/textures/sdc.toml", ALSO_ALL);
    let o = fx
        .sdc()
        .args(["convert", "--json", "--recursive"])
        .args(HI)
        .arg("-o")
        .arg(fx.p("out"))
        .arg(fx.p("in/textures"))
        .output()
        .unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let folders: Vec<String> = std::fs::read_dir(fx.p("out"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    let pbr = folders
        .iter()
        .find(|f| f.ends_with(" PBR"))
        .unwrap_or_else(|| panic!("no PBR folder in {folders:?}"));
    assert!(fx
        .dds(&format!("{pbr}/textures/pbr/arm/steel.dds"))
        .exists());
    assert!(
        !text(&o.stderr).contains("not written by this export"),
        "{}",
        text(&o.stderr)
    );
}
#[test]
fn the_cli_and_the_engine_write_the_same_bytes() {
    use engine::also::{run_also, AlsoSpec};
    use engine::api::{BatchRequest, CancelToken, Engine};
    use engine::config::Target;
    use engine::events::VecSink;
    use engine::policy::AcceptSuggestions;
    use engine::presets::{AlsoTarget, ExportConfig};
    use engine::session::AnalysisCache;
    use std::sync::Arc;
    let fx = Fx::new();
    fx.pbr_and_plain();
    fx.project_config(ALSO_ALL);
    assert_eq!(code(&fx.convert(&HI)), 0);
    let loc2 = fx.p("out2");
    let mut req = BatchRequest::new(vec![fx.p("in")], loc2.clone(), Target::Cs);
    req.recursive = true;
    req.accept = AcceptSuggestions::High;
    let spec = AlsoSpec {
        cfg: ExportConfig {
            also: vec![AlsoTarget::Vanilla, AlsoTarget::Cm],
            ..Default::default()
        },
        location: loc2.clone(),
        scanned: false,
        pbr_only: Default::default(),
    };
    let s = run_also(
        &Engine::new().unwrap(),
        &AnalysisCache::default(),
        req,
        &spec,
        Arc::new(VecSink::default()),
        &CancelToken::default(),
    )
    .unwrap();
    assert_eq!(s.exit_code(), 0);
    let (a, b) = (read_all(&fx.p("out")), read_all(&loc2));
    let dds = |m: &BTreeMap<String, Vec<u8>>| {
        m.iter()
            .filter(|(k, _)| k.ends_with(".dds"))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect::<BTreeMap<_, _>>()
    };
    assert!(dds(&a).len() >= 5, "{:?}", dds(&a).keys());
    assert_eq!(dds(&a), dds(&b));
}

// ---- AVX-512 ISPC plan: a test build encodes on AVX2 at most unless `SDC_TEST_AVX512=1` ----

/// The lines of `<out>/_sdc/manifest.jsonl`.
fn manifest_lines(out: &Path) -> Vec<String> {
    std::fs::read_to_string(out.join("_sdc/manifest.jsonl"))
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

/// The `isa` of each manifest line.
fn isas(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .map(|l| {
            let v: Value = serde_json::from_str(l).unwrap();
            v["isa"].as_str().unwrap().to_string()
        })
        .collect()
}

#[test]
fn sdc_encodes_on_avx2_unless_the_cap_is_lifted() {
    use encoders_sys::IspcTarget;
    use std::collections::BTreeSet;
    let fx = Fx::new();
    fx.pbr_and_plain();
    let o = fx.convert_to_on("out", &HI, false);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let o = fx.convert_to_on("out2", &HI, true);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let (capped, lifted) = (
        isas(&manifest_lines(&fx.p("out"))),
        isas(&manifest_lines(&fx.p("out2"))),
    );
    assert!(!capped.is_empty() && !lifted.is_empty());
    assert!(
        !capped.iter().any(|i| i == "avx512"),
        "a capped sdc encoded on AVX-512: {capped:?}"
    );
    if IspcTarget::Avx512.supported() {
        // The bytes are not compared: this small fixture may encode alike on both paths; `level_identity` pins the
        // difference.
        assert!(lifted.iter().all(|i| i == "avx512"), "{lifted:?}");
    } else {
        let (a, b) = (read_all(&fx.p("out")), read_all(&fx.p("out2")));
        assert!(!a.is_empty());
        assert_eq!(a, b);
        assert_eq!(
            capped.iter().collect::<BTreeSet<_>>(),
            lifted.iter().collect::<BTreeSet<_>>()
        );
    }
}

type OutputTimes = BTreeMap<String, std::time::SystemTime>;

/// Every output's modified time and bytes: a kept file and a re-encoded one can have equal bytes, but not times.
fn output_state(out: &Path) -> (OutputTimes, BTreeMap<String, Vec<u8>>) {
    let bytes = read_all(out);
    let times = bytes
        .keys()
        .map(|k| {
            let t = std::fs::metadata(out.join(k)).unwrap().modified().unwrap();
            (k.clone(), t)
        })
        .collect();
    (times, bytes)
}

/// The latest manifest line of each output.
fn latest_records(out: &Path) -> BTreeMap<String, String> {
    manifest_lines(out)
        .into_iter()
        .map(|l| {
            let v: Value = serde_json::from_str(&l).unwrap();
            (v["output"].as_str().unwrap().to_string(), l)
        })
        .collect()
}

/// `--on-existing if-changed` does not compare the `isa`: outputs written on AVX-512 stay as they are when the next
/// run is capped, and keep their records.
#[test]
fn a_rerun_on_the_other_path_keeps_every_output() {
    let fx = Fx::new();
    fx.pbr_and_plain();
    let out = fx.p("out");
    let o = fx.convert_to_on("out", &HI, true);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    // The bytes alone could not tell a re-encode from a kept file on this fixture: the modified time can.
    let ((times, bytes), records) = (output_state(&out), latest_records(&out));
    assert!(!bytes.is_empty() && !records.is_empty());
    let o = fx.convert_to_on("out", &HI, false);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let (times2, bytes2) = output_state(&out);
    assert_eq!(times2, times, "an output was written again");
    assert!(bytes2 == bytes, "an output's bytes changed");
    assert_eq!(latest_records(&out), records);
}

/// Records written by an older Tessalith on a CPU without AVX2 name a path this build no longer has. They load, and
/// `--on-existing if-changed` (the default) keeps every output (Note JB).
#[test]
fn a_record_naming_a_dropped_isa_is_kept() {
    let fx = Fx::new();
    fx.pbr_and_plain();
    let out = fx.p("out");
    let o = fx.convert_to_on("out", &HI, false);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let lines = manifest_lines(&out);
    let isa = isas(&lines);
    // Rewrite: the first half of the lines says "sse4", the rest "avx"; each line holds the field exactly once.
    let half = lines.len() / 2;
    assert!(half > 0, "the fixture wrote too few records to split");
    let rewritten: Vec<String> = lines
        .iter()
        .zip(&isa)
        .enumerate()
        .map(|(i, (l, isa))| {
            let from = format!("\"isa\":\"{isa}\"");
            assert_eq!(l.matches(&from).count(), 1, "{l}");
            l.replace(
                &from,
                if i < half {
                    "\"isa\":\"sse4\""
                } else {
                    "\"isa\":\"avx\""
                },
            )
        })
        .collect();
    std::fs::write(out.join("_sdc/manifest.jsonl"), rewritten.join("\n") + "\n").unwrap();
    // As in a_rerun_on_the_other_path_keeps_every_output: the modified time tells a re-encode from a kept file.
    let ((times, bytes), records) = (output_state(&out), latest_records(&out));
    assert!(!bytes.is_empty());
    let o = fx.convert_to_on("out", &HI, false);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let (times2, bytes2) = output_state(&out);
    assert_eq!(times2, times, "an output was written again");
    assert!(bytes2 == bytes, "an output's bytes changed");
    assert_eq!(latest_records(&out), records);
    // Every line still parses and names a dropped path.
    for i in isas(&manifest_lines(&out)) {
        assert!(i == "sse4" || i == "avx", "{i}");
    }
}

#[test]
fn a_bad_export_value_exits_2() {
    let fx = Fx::new();
    fx.pbr_and_plain();
    fx.project_config("[export]\nalso = [\"vanilla\"]\n[export.legacy]\nbrightness = 2\n");
    let o = fx.convert(&HI);
    assert_eq!(code(&o), 2, "{}", text(&o.stderr));
    assert!(text(&o.stderr).contains("export.legacy.brightness"));
    assert!(!fx.p("out").exists(), "no folder is created");
    // The same value with no `also` is not looked at (O2): the plain output.
    fx.project_config("[export.legacy]\nbrightness = 2\n");
    let o = fx.convert(&HI);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(fx.dds("textures/clutter/cup.dds").exists());
}

#[test]
fn without_also_the_output_is_the_plain_one() {
    for cfg in [None, Some("[export]\nalso = []\n")] {
        let fx = Fx::new();
        fx.pbr_and_plain();
        if let Some(c) = cfg {
            fx.project_config(c);
        }
        let o = fx.convert(&HI);
        assert_eq!(code(&o), 0, "{}", text(&o.stderr));
        assert!(fx.dds("textures/clutter/cup.dds").exists());
        assert!(fx.dds("_sdc/manifest.jsonl").exists());
        assert!(!fx.dds("in PBR").exists());
    }
}

#[test]
fn also_exit_codes_follow_the_summary_not_err() {
    // Fatal 3: the PBR phase fails (its folder name is taken by a file); `run_also` still returns Ok.
    let fx = Fx::new();
    fx.pbr_and_plain();
    fx.project_config(ALSO_ALL);
    fx.write("out/in PBR", "a file");
    let o = fx.convert(&HI);
    assert_eq!(code(&o), 3, "{}", text(&o.stderr));
    assert!(!fx.p("out/in Vanilla").exists());
    // Usage 2: a cs-only --set fails the Vanilla preflight before anything is written.
    let fx = Fx::new();
    fx.pbr_and_plain();
    fx.project_config(ALSO_ALL);
    let o = fx.convert(&["--accept-suggestions", "high", "--set", "format=bc6h_uf16"]);
    assert_eq!(code(&o), 2, "{}", text(&o.stderr));
    assert!(!fx.p("out").exists());
    // A location equal to the opened folder is refused (2).
    let fx = Fx::new();
    fx.pbr_and_plain();
    fx.project_config(ALSO_ALL);
    let o = fx.convert_to("in", &HI);
    assert_eq!(code(&o), 2, "{}", text(&o.stderr));
}

/// Task 10 M1: a Ctrl-C on the Also path (simulated by the engine's `SDC_TEST_CANCEL_ON` hook, which cancels the
/// token `run_also` was given just before the named file loads, as `cli_edges` does for the plain path) is partial:
/// exit 1 and no later phase.
#[test]
fn a_cancel_on_the_also_path_exits_1_and_stops_the_later_phases() {
    let fx = Fx::new();
    fx.pbr_and_plain();
    fx.project_config(ALSO_ALL);
    let o = fx
        .sdc()
        .env("SDC_TEST_CANCEL_ON", "cup_n.png")
        .args(["convert", "--json", "--recursive"])
        .args(HI)
        .arg("-o")
        .arg(fx.p("out"))
        .arg(fx.p("in"))
        .output()
        .unwrap();
    assert_eq!(code(&o), 1, "{}", text(&o.stderr));
    assert!(!fx.dds("in Vanilla").exists());
    assert!(!fx.dds("in CM").exists());
}

/// Task 10 M2, CN99 (owner ruling): the Also path with the default acceptance (no `--accept-suggestions`). Every
/// file stays undecided, so the PBR folder gets no texture, and Also derives nothing from the PBR set: no Vanilla or
/// CM file. The undecided files make it partial (exit 1).
#[test]
fn the_default_flow_with_undecided_sets() {
    let fx = Fx::new();
    fx.pbr_and_plain();
    fx.project_config(ALSO_ALL);
    let o = fx.convert(&[]);
    assert_eq!(code(&o), 1, "{}", text(&o.stderr));
    assert!(!fx.dds("in PBR/textures/pbr/arm/steel.dds").exists());
    assert!(!fx.dds("in Vanilla/textures/arm/steel.dds").exists());
    assert!(!fx.dds("in Vanilla/textures/arm/steel_n.dds").exists());
    assert!(!fx.dds("in Vanilla/textures/clutter/cup.dds").exists());
    assert!(!fx.dds("in CM/textures/arm/steel_m.dds").exists());
    // Note FM23: the sets left out are lines on stderr, one per set.
    let err = text(&o.stderr);
    assert!(
        err.lines()
            .any(|l| l.contains("steel") && l.contains("maps undecided in the PBR export")),
        "{err}"
    );
}

/// Note FM23: a file in an output folder that the export did not write is kept and named on stderr, one line each.
#[test]
fn a_file_the_export_did_not_write_is_named_on_stderr() {
    let fx = Fx::new();
    fx.pbr_and_plain();
    fx.project_config(ALSO_ALL);
    let o = fx.convert(&HI);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(
        !text(&o.stderr).contains("not written by this export"),
        "{}",
        text(&o.stderr)
    );
    let stray = fx.dds("in Vanilla/textures/stray.dds");
    std::fs::write(&stray, b"mine").unwrap();
    let o = fx.convert(&HI);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let err = text(&o.stderr);
    let lines: Vec<&str> = err
        .lines()
        .filter(|l| l.contains("stray.dds: not written by this export"))
        .collect();
    assert_eq!(lines.len(), 1, "{err}");
    assert_eq!(std::fs::read(&stray).unwrap(), b"mine");
    // The notes go to stderr: stdout is still JSON lines only.
    assert!(!events(&o).is_empty());
}

/// Task 10 M3: `[export]` is read on every convert, but without `also` a valid table changes nothing, and a
/// unknown key in it is a config error (exit 2), since it could be a misspelt `also`. The retired `zip` can't be one.
#[test]
fn an_export_table_without_also_stays_plain_or_fails_as_config() {
    let fx = Fx::new();
    fx.pbr_and_plain();
    fx.project_config("[export]\nskip = [\"textures/pbr/arm/steel\"]\n");
    let o = fx.convert(&HI);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(fx.dds("textures/clutter/cup.dds").exists());
    assert!(!fx.dds("in PBR").exists());
    for (key, exit) in [("zip", 0), ("bogus", 2)] {
        let fx = Fx::new();
        fx.pbr_and_plain();
        fx.project_config(&format!("[export]\n{key} = true\n"));
        let o = fx.convert(&HI);
        assert_eq!(code(&o), exit, "{key}: {}", text(&o.stderr));
        let said = format!("sdc.toml [export]: skipped \"{key}\": unknown setting");
        assert!(text(&o.stderr).contains(&said), "{}", text(&o.stderr));
        assert_eq!(fx.p("out").exists(), exit == 0);
    }
}

/// Note HY17: `--set encoder.bc1_search=fast` reaches the BC1 encoder and the file is validated as any other.
#[test]
fn set_bc1_search_fast_converts() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    let o = fx.convert(&[
        "--target",
        "vanilla",
        "--set",
        "subtype=diffuse",
        "--set",
        "format=bc1",
        "--set",
        "encoder.bc1_search=fast",
    ]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(
        fx.format("textures/a/wall.dds"),
        DdsPixelFormat::Bc1 { srgb: false }
    );
    let rec: Value = serde_json::from_str(&manifest_lines(&fx.p("out"))[0]).unwrap();
    assert_eq!(rec["validation"]["passed"], true, "{rec}");
    assert!(rec["validation"]["levels"].as_u64().unwrap() >= 1, "{rec}");
    // What gets written records the setting: the profile that encoded the file carries `fast`.
    assert_eq!(rec["profile"]["encoder"]["bc1_search"], "fast", "{rec}");
}

#[test]
fn set_bc1_search_rejects_an_unknown_value() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    let o = fx.convert(&[
        "--set",
        "subtype=diffuse",
        "--set",
        "format=bc1",
        "--set",
        "encoder.bc1_search=slow",
    ]);
    assert_eq!(code(&o), 2, "{}", text(&o.stderr));
    let err = text(&o.stderr);
    assert!(err.contains("`default`") && err.contains("`fast`"), "{err}");
}

// ---- Note JA: `--ev` and `--property` on `--on-existing if-changed` ----

/// Marks the latest manifest record of each output whose path ends in one of `names` as written by an older encode
/// version (`0.9.0`), as an earlier Tessalith would have left it.
fn older_encode(fx: &Fx, names: &[&str]) {
    let path = fx.dds("_sdc/manifest.jsonl");
    let mut marked = 0;
    let lines: Vec<String> = std::fs::read_to_string(&path)
        .unwrap()
        .lines()
        .map(|l| {
            let mut v: Value = serde_json::from_str(l).unwrap();
            if names
                .iter()
                .any(|n| v["output"].as_str().unwrap().ends_with(n))
            {
                v["encode_version"] = "0.9.0".into();
                marked += 1;
            }
            v.to_string()
        })
        .collect();
    assert!(marked >= names.len(), "no record for {names:?}");
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
}

/// `args` then `extra`.
fn with<'a>(args: &[&'a str], extra: &[&'a str]) -> Vec<&'a str> {
    args.iter().chain(extra).copied().collect()
}

/// `(converted, up_to_date)` of the run's `batch_done`.
fn counts(o: &Output) -> (u64, u64) {
    let d = batch_done(o);
    (
        d["converted"].as_u64().unwrap(),
        d["up_to_date"].as_u64().unwrap(),
    )
}

/// The warning events with `code`.
fn coded(o: &Output, code: &str) -> Vec<Value> {
    events(o)
        .into_iter()
        .filter(|e| e["kind"] == "warning" && e["code"] == code)
        .collect()
}

#[test]
fn ev_reencodes_an_older_encode_version() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    let o = fx.convert(&DIFFUSE);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    older_encode(&fx, &["wall.dds"]);
    let wall = std::fs::read(fx.dds("textures/a/wall.dds")).unwrap();

    // Without --ev the output is kept, counted on the done line and in one run-level event.
    let o = fx.convert(&DIFFUSE);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(counts(&o), (0, 1));
    let err = text(&o.stderr);
    assert!(
        err.lines().any(|l| {
            // A zero count is not named.
            l.starts_with("done: ")
                && l.ends_with(" cancelled, 1 kept from an older encode version (--ev re-encodes)")
        }),
        "{err}"
    );
    assert_eq!(coded(&o, "OUT-KEPT-OLDER-ENCODE").len(), 1, "{err}");
    assert_eq!(std::fs::read(fx.dds("textures/a/wall.dds")).unwrap(), wall);

    // With --ev it is encoded again, and the next run finds it current.
    let o = fx.convert(&with(&DIFFUSE, &["--ev"]));
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(counts(&o), (1, 0));
    let o = fx.convert(&with(&DIFFUSE, &["--ev"]));
    assert_eq!(counts(&o), (0, 1));
    assert!(coded(&o, "OUT-KEPT-OLDER-ENCODE").is_empty());
    assert!(
        !text(&o.stderr).contains(" kept "),
        "nothing kept, no clause: {}",
        text(&o.stderr)
    );
}

#[test]
fn the_encoder_version_alias_is_ev() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    assert_eq!(code(&fx.convert(&DIFFUSE)), 0);
    older_encode(&fx, &["wall.dds"]);
    let o = fx.convert(&with(&DIFFUSE, &["--encoder-version"]));
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(counts(&o), (1, 0));
}

#[test]
fn a_lower_effort_is_kept_and_a_higher_one_reencodes() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    let args = with(&DIFFUSE, &["--set", "format=bc7"]);
    let o = fx.convert(&args);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let rec: Value = serde_json::from_str(&manifest_lines(&fx.p("out"))[0]).unwrap();
    let effort = rec["profile"]["encoder"]["effort"].as_str().unwrap();
    assert!(effort != "fast" && effort != "max", "{rec}");

    let o = fx.convert(&with(&args, &["--set", "encoder.effort=fast"]));
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(counts(&o), (0, 1));
    // Only the count above 0 is named.
    assert!(
        text(&o.stderr).lines().any(
            |l| l.starts_with("done: ") && l.ends_with(" cancelled, 1 kept at a higher target")
        ),
        "{}",
        text(&o.stderr)
    );
    assert_eq!(coded(&o, "OUT-KEPT-LOWER-TARGET").len(), 1);

    let o = fx.convert(&with(&args, &["--set", "encoder.effort=max"]));
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(counts(&o), (1, 0));
}

#[test]
fn ev_with_skip_or_overwrite_is_a_usage_error() {
    for mode in ["skip", "overwrite"] {
        let fx = Fx::new();
        fx.rgb("wall.png");
        let o = fx.convert(&with(&DIFFUSE, &["--ev", "--on-existing", mode]));
        assert_eq!(code(&o), 2, "{mode}: {}", text(&o.stderr));
        assert!(
            text(&o.stderr).contains("--ev applies only with --on-existing if-changed"),
            "{mode}: {}",
            text(&o.stderr)
        );
        assert!(
            !fx.p("out").exists(),
            "{mode}: nothing is planned or written"
        );
    }
}

#[test]
fn ev_property_reencodes_only_matching_outputs() {
    let fx = Fx::new();
    fx.rgb("a.png");
    fx.rgb("b.png");
    // `a` is BC1 with one mip level, `b` BC7 with a full chain. Every run passes the same settings.
    let args = with(
        &DIFFUSE,
        &[
            "--set",
            "file:**/a.png.format=bc1",
            "--set",
            "file:**/a.png.mips.levels=none",
            "--set",
            "file:**/b.png.format=bc7",
        ],
    );
    let o = fx.convert(&args);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(counts(&o), (2, 0));
    assert_eq!(fx.mip_count("textures/a/a.dds"), 1);
    assert!(fx.mip_count("textures/a/b.dds") > 1);
    let both = || older_encode(&fx, &["a.dds", "b.dds"]);

    // One word: only the BC1 output; the BC7 one is kept and counted by format.
    both();
    let o = fx.convert(&with(&args, &["--ev", "--property", "bc1"]));
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(counts(&o), (1, 1));
    assert!(
        text(&o.stderr).contains(", 1 kept from an older encode version"),
        "{}",
        text(&o.stderr)
    );
    let kept = coded(&o, "OUT-KEPT-OLDER-ENCODE");
    assert_eq!(kept.len(), 1);
    assert_eq!(
        kept[0]["data"]["by_format"],
        serde_json::json!({ "bc7": 1 })
    );

    // A comma list is AND: `a` is BC1 without mips, `b` has mips but is not BC1, so both are kept.
    both();
    let o = fx.convert(&with(&args, &["--ev", "--property", "bc1,mips"]));
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(counts(&o), (0, 2));

    // A repeated flag is OR.
    let o = fx.convert(&with(
        &args,
        &["--ev", "--property", "bc1", "--property", "bc7"],
    ));
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(counts(&o), (2, 0));
}

#[test]
fn ev_property_rdo_reencodes_only_rdo_outputs() {
    let fx = Fx::new();
    fx.rgb("a.png");
    fx.rgb("b.png");
    let args = with(
        &DIFFUSE,
        &[
            "--set",
            "file:**/*.png.format=bc7",
            "--set",
            "file:**/*.png.alpha.policy=remove",
            "--set",
            "file:**/a.png.encoder.rdo=balanced",
        ],
    );
    let o = fx.convert(&args);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(counts(&o), (2, 0));

    let path = fx.dds("_sdc/manifest.jsonl");
    let read = || {
        std::fs::read_to_string(&path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .collect::<Vec<_>>()
    };
    // The RDO ID of the released 3.6.0: moving `RDO_ENCODE_ID` back to it fails this test (Note PO).
    const RDO_3_6: &str = "lz4n-u64k-r64k-s2048-t5";
    let mark_old_rdo = |name: &str| {
        let mut records = read();
        for record in &mut records {
            if record["output"] == name {
                record["rdo"] = RDO_3_6.into();
            }
        }
        let lines: Vec<_> = records.iter().map(Value::to_string).collect();
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    };
    let initial = read();
    mark_old_rdo("textures/a/a.dds");
    let o = fx.convert(&args);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(counts(&o), (0, 2));
    assert_eq!(
        coded(&o, "OUT-KEPT-OLDER-ENCODE").len(),
        1,
        "the 3.6 RDO output is kept as an older encode"
    );
    older_encode(&fx, &["b.dds"]);
    let scoped = with(&args, &["--ev", "--property", "rdo"]);
    let o = fx.convert(&scoped);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(counts(&o), (1, 1));
    let records = read();
    let a = |records: &[Value]| {
        records
            .iter()
            .rev()
            .find(|record| record["output"] == "textures/a/a.dds")
            .unwrap()["rdo"]
            .clone()
    };
    assert!(a(&initial).is_string());
    assert_eq!(a(&records), a(&initial));
    assert_eq!(records.len(), initial.len() + 1);

    // A record by itself scopes in a job that no longer expects an RDO identity.
    mark_old_rdo("textures/a/b.dds");
    let o = fx.convert(&scoped);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(counts(&o), (1, 1));
    let records = read();
    let b = records.last().unwrap();
    assert_eq!(b["output"], "textures/a/b.dds");
    assert!(b.get("rdo").is_none());
}

#[test]
fn property_without_ev_is_a_usage_error() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    let o = fx.convert(&with(&DIFFUSE, &["--property", "bc1"]));
    assert_eq!(code(&o), 2, "{}", text(&o.stderr));
    assert!(text(&o.stderr).contains("--ev"), "{}", text(&o.stderr));
    assert!(!fx.p("out").exists());
}

#[test]
fn an_unknown_property_lists_the_valid_words() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    let o = fx.convert(&with(&DIFFUSE, &["--ev", "--property", "cutuot"]));
    assert_eq!(code(&o), 2, "{}", text(&o.stderr));
    let err = text(&o.stderr);
    for w in ["cutuot", "cutout", "bc7"] {
        assert!(err.contains(w), "{w}: {err}");
    }
}

#[test]
fn a_never_true_property_list_is_a_usage_error() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    let o = fx.convert(&with(&DIFFUSE, &["--ev", "--property", "bc1,bc3"]));
    assert_eq!(code(&o), 2, "{}", text(&o.stderr));
    assert!(
        text(&o.stderr).contains("repeat --property for alternatives"),
        "{}",
        text(&o.stderr)
    );
}

#[test]
fn property_words_are_trimmed_and_case_blind() {
    let fx = Fx::new();
    fx.rgb("wall.png");
    let o = fx.convert(&with(&DIFFUSE, &["--ev", "--property", " BC1 , Mips "]));
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    for bad in ["bc1,,mips", ""] {
        let o = fx.convert(&with(&DIFFUSE, &["--ev", "--property", bad]));
        assert_eq!(code(&o), 2, "{bad:?}: {}", text(&o.stderr));
    }
}

const PROFILE_ARGS: [&str; 5] = [
    "--accept-suggestions",
    "high",
    "--set",
    "file:**/*.png.subtype=diffuse",
    "--jobs=2",
];

fn profile_fixture() -> Fx {
    let fx = Fx::new();
    fx.rgb_sized("a.png", 64, 40);
    fx.rgb_sized("b.png", 32, 90);
    fx
}

#[test]
fn sdc_profile_writes_one_report_beside_the_same_outputs() {
    let fx = profile_fixture();
    let plain = fx.convert_to("out_a", &PROFILE_ARGS);
    assert_eq!(code(&plain), 0, "{}", text(&plain.stderr));
    let mut c = fx.convert_cmd("out_b", &PROFILE_ARGS);
    c.env("SDC_PROFILE", fx.p("prof"));
    let o = c.output().unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    let (a, b) = (read_all(&fx.p("out_a")), read_all(&fx.p("out_b")));
    assert!(!a.is_empty(), "the plain run wrote no .dds");
    assert!(
        a == b,
        "the profiled run's outputs differ from the plain run's"
    );
    let reports: Vec<PathBuf> = std::fs::read_dir(fx.p("prof"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(reports.len(), 1, "{reports:?}");
    let name = reports[0]
        .file_name()
        .unwrap()
        .to_string_lossy()
        .to_string();
    assert!(
        name.starts_with("profile-") && name.ends_with(".json"),
        "{name}"
    );
    let r: Value = serde_json::from_slice(&std::fs::read(&reports[0]).unwrap()).unwrap();
    assert_eq!(r["schema"], 1);
    assert!(!r["spans"].as_array().unwrap().is_empty());
    assert_eq!(r["jobs"].as_array().unwrap().len(), a.len());
    assert!(
        text(&o.stderr).lines().any(|l| l.starts_with("profile: ")),
        "{}",
        text(&o.stderr)
    );
    assert!(!text(&plain.stderr).contains("profile: "));
    #[cfg(windows)]
    assert!(r["process"]["peak_working_set"].as_u64().unwrap() > 0);
}

#[test]
fn an_empty_sdc_profile_writes_no_report() {
    let fx = profile_fixture();
    let mut c = fx.convert_cmd("out", &PROFILE_ARGS);
    c.env("SDC_PROFILE", "");
    c.current_dir(fx.p("in"));
    let o = c.output().unwrap();
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(!text(&o.stderr).contains("profile"), "{}", text(&o.stderr));
    assert!(!read_all(&fx.p("out")).is_empty());
    // An empty value must not create a folder named "" or write a report beside the inputs.
    let stray = std::fs::read_dir(fx.p("in")).unwrap().any(|e| {
        e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("profile-")
    });
    assert!(!stray);
}

#[test]
fn sdc_profile_naming_a_file_is_a_usage_error() {
    let fx = profile_fixture();
    let file = fx.write("not-a-folder", "x");
    let below = file.join("sub");
    for (i, target) in [file, below].into_iter().enumerate() {
        let out = format!("out{i}");
        let mut c = fx.convert_cmd(&out, &PROFILE_ARGS);
        c.env("SDC_PROFILE", &target);
        let o = c.output().unwrap();
        assert_eq!(code(&o), 2, "{target:?}: {}", text(&o.stderr));
        assert!(
            text(&o.stderr).contains("SDC_PROFILE must name a folder"),
            "{}",
            text(&o.stderr)
        );
        assert!(!fx.p(&out).exists() || read_all(&fx.p(&out)).is_empty());
        assert!(!fx.p(&out).join("_sdc").exists());
    }
}

#[cfg(windows)]
#[test]
fn a_report_that_cannot_be_written_keeps_the_exit_code_and_outputs() {
    let fx = profile_fixture();
    let plain = fx.convert_to("out_a", &PROFILE_ARGS);
    assert_eq!(code(&plain), 0, "{}", text(&plain.stderr));
    let prof = fx.p("prof");
    std::fs::create_dir_all(&prof).unwrap();
    let acl = |args: &[&str]| {
        assert!(Command::new("icacls")
            .arg(&prof)
            .args(args)
            .output()
            .unwrap()
            .status
            .success());
    };
    acl(&["/deny", "*S-1-1-0:(WD)"]);
    let check = std::panic::catch_unwind(|| {
        let mut c = fx.convert_cmd("out_b", &PROFILE_ARGS);
        c.env("SDC_PROFILE", &prof);
        c.output().unwrap()
    });
    acl(&["/remove:d", "*S-1-1-0"]);
    let o = check.unwrap_or_else(|p| std::panic::resume_unwind(p));
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert!(text(&o.stderr).contains("warning: profile report not written"));
    assert!(read_all(&fx.p("out_a")) == read_all(&fx.p("out_b")));
    assert_eq!(std::fs::read_dir(&prof).unwrap().count(), 0);
}

#[test]
fn forced_bc3_with_remove_prints_one_storage_info() {
    let fx = Fx::new();
    fx.rgb_sized("wall.png", 64, 90);
    let settings = [
        "--set",
        "subtype=diffuse",
        "--set",
        "format=bc3",
        "--set",
        "alpha.policy=remove",
    ];
    let human = fx
        .sdc()
        .args(["convert", "--recursive", "--verbose"])
        .args(settings)
        .arg("-o")
        .arg(fx.p("human"))
        .arg(fx.p("in"))
        .output()
        .unwrap();
    let log = text(&human.stderr);
    assert_eq!(code(&human), 0, "{log}");
    let lines: Vec<_> = log
        .lines()
        .filter(|line| line.contains("FMT-BC3-AS-BC1"))
        .collect();
    assert_eq!(lines.len(), 1, "{log}");
    assert!(lines[0].starts_with("info "), "{log}");
    assert!(lines[0].contains("wall.png: FMT-BC3-AS-BC1 BC3 with alpha removed is stored as BC1. The colour blocks take half the space."), "{log}");

    let json = fx.convert(&settings);
    assert_eq!(code(&json), 0, "{}", text(&json.stderr));
    let events = events(&json);
    let notices: Vec<_> = events
        .iter()
        .filter(|e| e["kind"] == "warning" && e["code"] == "FMT-BC3-AS-BC1")
        .collect();
    assert_eq!(notices.len(), 1, "{events:#?}");
    assert_eq!(notices[0]["severity"], "info");
    let jobs = planned(&json);
    assert_eq!(jobs["wall.png"]["profile"]["format"], "bc1");
    assert_eq!(jobs["wall.png"]["profile"]["format_requested"], "bc3");
    assert_eq!(
        fx.format("textures/a/wall.dds"),
        DdsPixelFormat::Bc1 { srgb: false }
    );
}

/// Note PP: a `_flow` given the Hair flow role on the command line is packed into its `_n`. The set JSON comes from the
/// GUI's export alone.
#[test]
fn a_hair_flow_set_on_the_command_line_packs_one_normal() {
    let fx = Fx::new();
    fx.normal("x_n.png");
    ImageBuffer::from_fn(16, 16, |x, _| Rgb([255u8, 128 + x as u8, 0]))
        .save(fx.p("in/textures/a/x_flow.png"))
        .unwrap();
    let role = "file:**/x_flow.png.helper.role=hairflow";
    let o = fx.convert(&["--accept-suggestions", "high", "--set", role]);
    assert_eq!(code(&o), 0, "{}", text(&o.stderr));
    assert_eq!(batch_done(&o)["converted"], 1);
    let job = &planned(&o)["x_n.png"];
    assert_eq!(job["profile"]["subtype"], "hair_normal_flow");
    assert_eq!(
        fx.format("textures/a/x_n.dds"),
        DdsPixelFormat::Bc7 { srgb: false }
    );
    let written: Vec<PathBuf> = std::fs::read_dir(fx.p("out/textures/a"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(written, [fx.dds("textures/a/x_n.dds")]);
}

#[test]
fn mixed_file_and_folder_prefixes_use_the_actual_export_root() {
    let fx = Fx::new();
    fx.rgb("first.png");
    let folder = fx.p("in/textures/a");
    let file = fx.p("other/textures/weapons/blade.png");
    let same = fx.p("same/textures/a/shield.png");
    for p in [&file, &same] {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::copy(folder.join("first.png"), p).unwrap();
    }
    let convert = |a: &std::path::Path, b: &std::path::Path, out: &str| {
        fx.sdc()
            .arg("convert")
            .args(DIFFUSE)
            .args([a, b])
            .arg("-o")
            .arg(fx.p(out))
            .output()
            .unwrap()
    };
    let bad = [
        convert(&file, &folder, "file-first"),
        convert(&folder, &file, "folder-first"),
    ];
    assert_eq!(bad.each_ref().map(|o| o.status.code()), [Some(2); 2]);
    for o in bad {
        let msg = String::from_utf8_lossy(&o.stderr);
        for input in [&file, &folder] {
            assert!(msg.contains(&*input.display().to_string()), "{msg}");
        }
        assert!(msg.contains("one by one"), "{msg}");
    }
    assert!(!fx.p("file-first").exists() && !fx.p("folder-first").exists());
    let missing = fx.p("in/missing");
    for (a, b) in [(&missing, &folder), (&folder, &missing)] {
        let o = convert(a, b, "missing");
        let msg = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(2), "{msg}");
        assert!(msg.contains("input not found"), "{msg}");
    }
    assert!(convert(&folder, &same, "matched").status.success());
    assert!(fx.p("matched/textures/a/shield.dds").is_file());
    assert!(convert(&file, &same, "flat").status.success());
    assert!(fx.p("flat/blade.dds").is_file() && fx.p("flat/shield.dds").is_file());
}

#[test]
fn folder_prefixes_must_agree_before_convert_writes() {
    let fx = Fx::new();
    fx.rgb("first.png");
    let a = fx.p("in/textures/a");
    let convert = |other: &str| {
        let b = fx.p(other);
        std::fs::create_dir_all(&b).unwrap();
        std::fs::copy(a.join("first.png"), b.join("second.png")).unwrap();
        fx.sdc()
            .arg("convert")
            .args(DIFFUSE)
            .arg(&a)
            .arg(b)
            .arg("-o")
            .arg(fx.p("out"))
            .output()
            .unwrap()
    };
    let bad = convert("different/textures/weapons");
    let msg = String::from_utf8_lossy(&bad.stderr);
    assert_eq!(bad.status.code(), Some(2), "{msg}");
    assert!(
        msg.contains(&*a.display().to_string())
            && msg.contains("weapons")
            && msg.contains("one by one"),
        "{msg}"
    );
    assert!(!fx.p("out").exists());

    let good = convert("same/textures/a");
    assert!(good.status.success(), "{good:?}");
    for name in ["first.dds", "second.dds"] {
        assert!(fx.p("out/textures/a").join(name).is_file());
    }
}
