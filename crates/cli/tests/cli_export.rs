//! Note PX: `sdc export` up to the start of the hidden program, which no test here starts (those are in the `sdc-gui`
//! crate). Each test runs a copy of `sdc.exe` in a folder of its own, because the built one can have a real
//! `tessalith.exe` beside it.
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Output;

#[path = "../src/version_info.rs"]
mod version_info;

struct Bench {
    _d: tempfile::TempDir,
    /// The temp folder with its long names: a CI runner's `TEMP` can be a short path (`RUNNER~1`).
    at: PathBuf,
}

impl Bench {
    /// `bin\sdc.exe`, `project`, and `work` to start in.
    fn new() -> Bench {
        let d = tempfile::tempdir().unwrap();
        let at = std::fs::canonicalize(d.path()).unwrap();
        let at = at.to_str().and_then(|s| s.strip_prefix(r"\\?\"));
        let at = PathBuf::from(at.unwrap());
        for folder in ["bin", "project", "work"] {
            std::fs::create_dir(at.join(folder)).unwrap();
        }
        std::fs::copy(env!("CARGO_BIN_EXE_sdc"), at.join("bin/sdc.exe")).unwrap();
        Bench { _d: d, at }
    }

    fn bin(&self) -> String {
        self.at.join("bin").display().to_string()
    }

    /// `sdc.exe` where a `tessalith.exe` would be found by name: exit code, stdout, stderr.
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let o: Output = std::process::Command::new(self.at.join("bin/sdc.exe"))
            .args(args)
            .current_dir(self.at.join("work"))
            .env("PATH", self.at.join("work"))
            .env("APPDATA", self.at.join("roaming"))
            .env("LOCALAPPDATA", self.at.join("local"))
            .output()
            .unwrap();
        let text = |b: Vec<u8>| String::from_utf8(b).unwrap();
        (o.status.code().unwrap(), text(o.stdout), text(o.stderr))
    }

    /// `args` end with exit 2 and `sdc: <says>`, and with `--json` that is the one object.
    #[track_caller]
    fn refuses(&self, args: &[&str], says: &str) {
        let said = format!("sdc: {says}\n");
        assert_eq!(self.run(args), (2, String::new(), said.clone()), "{args:?}");
        let (code, out, err) = self.run(&[args, &["--json"]].concat());
        assert_eq!((code, err), (2, said), "{args:?}");
        assert_eq!(out.lines().count(), 1, "{out}");
        let v: Value = serde_json::from_str(&out).unwrap();
        let want =
            serde_json::json!({"schema": 1, "kind": "error", "exit_code": 2, "message": says});
        assert_eq!(v, want);
    }
}

#[test]
fn gaps_config_conflicts() {
    let b = Bench::new();
    for flag in ["--manual", "--save"] {
        b.refuses(
            &[
                "export",
                r"..\project",
                "-o",
                "out",
                "--config",
                "alt.toml",
                flag,
            ],
            &format!("--config cannot be used with {flag}"),
        );
    }
}

#[test]
fn gaps_flag_errors() {
    let b = Bench::new();
    for inputs in [&[][..], &[r"..\project"]] {
        let args = [&["export", "--on-existing", "overwrite"][..], inputs].concat();
        let (code, out, err) = b.run(&args);
        assert_eq!((code, out), (2, String::new()));
        let want = "error: invalid value 'overwrite' for '--on-existing <ON_EXISTING>': use --on-existing reencode to re-encode Tessalith's outputs and add --overwrite-foreign to replace other files\n\nFor more information, try '--help'.\n";
        assert_eq!(err, want);
        let (code, out, err) = b.run(&[&args[..], &["--json"]].concat());
        assert_eq!((code, err.as_str()), (2, want));
        assert_eq!(
            serde_json::from_str::<Value>(&out).unwrap(),
            serde_json::json!({"schema": 1, "kind": "error", "exit_code": 2, "message": want.trim_end()})
        );
    }
    b.refuses(
        &[
            "export",
            r"..\project",
            "--on-existing",
            "skip",
            "--overwrite-foreign",
        ],
        "--overwrite-foreign applies only with --on-existing if-changed or reencode",
    );
    for mode in ["skip", "reencode"] {
        b.refuses(
            &["export", r"..\project", "--on-existing", mode, "--ev"],
            "--ev applies only with --on-existing if-changed",
        );
    }
    b.refuses(
        &[
            "export",
            r"..\project",
            "--manual",
            "-o",
            "out",
            "--accept-suggestions",
            "high",
        ],
        "--accept-suggestions cannot be used with --manual",
    );
    b.refuses(
        &["export", r"..\project", "--allow", "BAD", "--allow", "NOPE"],
        "--allow BAD: unknown code\n--allow NOPE: unknown code",
    );
}

#[test]
fn the_arguments_of_the_command() {
    let b = Bench::new();
    let (code, out, _) = b.run(&["export", "--help"]);
    assert_eq!(code, 0);
    for flag in [
        "unless you pass --save",
        "whole sets",
        "-o, --output",
        "--dry-run",
        "--accept-questions",
        "if-changed, skip, reencode",
        "--overwrite-foreign",
        "--ev",
        "--encoder-version",
        "--preset",
        "--target",
        "--set",
        "--validate",
        "--property",
        "--jobs",
        "--mem-budget",
        "--verbose",
        "--json",
    ] {
        assert!(out.contains(flag), "{flag}: {out}");
    }
    for (args, want) in [
        (&["export"][..], "<INPUT>"),
        (
            &["export", "a", "--verbose", "--json"],
            "cannot be used with",
        ),
    ] {
        let (code, _, err) = b.run(args);
        assert_eq!(code, 2, "{args:?}: {err}");
        assert!(err.contains(want), "{args:?}: {err}");
    }
}

/// Catches a relative path taken from the project or from `sdc.exe`'s folder, and a drive that passes as a folder.
#[test]
fn a_folder_it_cannot_use_is_a_usage_error() {
    let b = Bench::new();
    let (work, project) = (b.at.join("work"), b.at.join("project"));
    std::fs::write(project.join("a.txt"), "").unwrap();
    let project = project.to_str().unwrap();
    let missing = format!("There is no folder {}", work.join("project").display());
    b.refuses(&["export", "project"], &missing);
    let file = b.at.join(r"project\a.txt");
    let file = format!("{} is not an image or a DDS file", file.display());
    b.refuses(&["export", r"..\project\a.txt"], &file);
    let drive = Path::new(project).ancestors().last().unwrap();
    let drive = drive.to_str().unwrap();
    b.refuses(
        &["export", drive],
        &format!("The project folder is {drive}, a whole drive. Give a folder on it"),
    );
    b.refuses(
        &["export", project, "-o", &format!(r"{drive}none\..")],
        &format!("-o is {drive}, a whole drive. Give a folder on it"),
    );
    b.refuses(
        &["export", project, "-o", "  "],
        "-o is blank. Give a folder",
    );
}

/// The two folders another program would be found in by its name have one. Catches a search by name.
#[test]
fn no_tessalith_exe_is_one_clear_error() {
    let b = Bench::new();
    let sdc = b.at.join("bin/sdc.exe");
    std::fs::copy(sdc, b.at.join("work/tessalith.exe")).unwrap();
    let says = format!(
        "There is no tessalith.exe in {}. sdc runs this command with the tessalith.exe in its own folder, and both must \
         come from the same release",
        b.bin()
    );
    b.refuses(&["export", r"..\project"], &says);
    // A folder of that name is there and is no program.
    std::fs::create_dir(b.at.join("bin/tessalith.exe")).unwrap();
    let (code, _, err) = b.run(&["export", r"..\project"]);
    assert_eq!(code, 2);
    assert!(
        err.contains(r"bin\tessalith.exe can't be opened: "),
        "{err}"
    );
}

/// `sdc.exe` itself, renamed: had it been started, its own usage error would be on stderr too, and the exit code 3.
#[test]
fn an_exe_without_the_mode_is_never_started() {
    let b = Bench::new();
    let sdc = b.at.join("bin/sdc.exe");
    std::fs::copy(sdc, b.at.join("bin/tessalith.exe")).unwrap();
    let needs = "sdc runs this command with the tessalith.exe in its own folder, and both must come from the same release";
    let exe = format!(r"{}\tessalith.exe", b.bin());
    let says = format!("{exe} is another program (sdc). {needs}");
    b.refuses(&["export", r"..\project"], &says);
    std::fs::write(&exe, "no program").unwrap();
    let says = format!("{exe} has no version information. {needs}");
    b.refuses(&["export", r"..\project"], &says);
}

/// Read as `sdc` reads the exe beside it. Catches a `sdc.exe` that says it can run a command without a window.
#[test]
fn sdc_has_no_protocol_in_its_resource() {
    let names = ["InternalName", "ProductVersion", "TessalithHeadless"];
    let read = version_info::resource(Path::new(env!("CARGO_BIN_EXE_sdc")), names);
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(
        read.each_ref().map(Option::as_deref),
        [Some("sdc"), Some(version), None],
        "without rc.exe of the Windows SDK the build leaves the resource out"
    );
}

/// `export` says the engine's texts in words of its own, and `convert` shares the code: its flags stay in its text.
#[test]
fn convert_keeps_its_own_advice_before_the_replacement_notice() {
    let b = Bench::new();
    let textures = b.at.join("work/in/textures/a");
    std::fs::create_dir_all(&textures).unwrap();
    for name in ["wall_n.png", "odd_zork.png"] {
        image::RgbImage::from_pixel(8, 8, image::Rgb([128, 128, 255]))
            .save(textures.join(name))
            .unwrap();
    }
    const LACKS: &str = "is in the set (nothing is generated)";
    const TYPE: &str = "SUG-LOW-CONFIDENCE unknown suffix: assign a type with --set file:<path>.subtype=<type> or a \
                        [files] entry";
    let command = [
        "convert",
        "in",
        "-o",
        "out",
        "--recursive",
        "--accept-suggestions",
        "high",
    ];
    let (code, out, err) = b.run(&command);
    assert_eq!((code, out.as_str()), (1, ""));
    let warning = TYPE.strip_prefix("SUG-LOW-CONFIDENCE ").unwrap();
    assert_eq!(
        err,
        format!(
            "in: 2 files, 2 sets (2 default)\n\n\
             blocking SUG-LOW-CONFIDENCE (1): Set subtype or alpha.policy in sdc.toml or with --set; \
             --accept-suggestions high takes the sure suggestions\n  textures/a/odd_zork.png: {warning}\n\
             warning SHADER-MISSING-MAP (3): This set lacks a map its shader needs - add it or change the shader\n  \
             textures/a/odd_zork: the default shader needs diffuse; none {LACKS}\n  textures/a/wall\n\
             warning SHADER-EXTRA-MAP (1): This set has a map its shader doesn't read - remove it or change the shader\n  \
             textures/a/odd_zork: odd_zork.dds is not used by the default shader; it is still converted\n\n\
             Not converted (1):\n  textures/a/odd_zork.png: {TYPE}\n\n\
             done: 1 converted, 0 up to date, 1 skipped (0 on purpose), 0 failed, validation off, 0 cancelled\n\
             Add --verbose for a line per file, or --json for every event.\n\
             sdc convert will be removed in Tessalith 4.0. Use sdc export for a project, or sdc export --manual for single images.\n"
        )
    );
    let (code, _, err) = b.run(&[&command[..], &["--verbose"]].concat());
    assert_eq!(code, 1);
    for line in [
        &format!("skip  in\\textures\\a\\odd_zork.png: {TYPE}"),
        "done: 0 converted, 1 up to date, 1 skipped (0 on purpose), 0 failed, validation off, 0 cancelled",
    ] {
        assert!(err.replace('/', "\\").contains(&line.replace('/', "\\")), "{line}\n{err}");
    }
}

#[test]
fn a_bad_flag_starts_no_program() {
    let b = Bench::new();
    for flags in [
        &["--mem-budget", "0"][..],
        &["--ev", "--property", "nonsense"],
        &["--property", "bc7"],
    ] {
        let error = |verb| {
            let (code, _, err) = b.run(&[&[verb, r"..\project"][..], flags].concat());
            assert_eq!(code, 2, "{err}");
            err.split("Usage:").next().unwrap().trim().to_string()
        };
        assert_eq!(error("export"), error("convert"), "{flags:?}");
    }
}

#[test]
fn a_bad_set_starts_no_program() {
    let b = Bench::new();
    let bad = [
        "formt=bc1",
        "file:**/a.png.subtype=norml",
        "encoder.effort=wrong",
        "set:iron.shader=9no", // A well-formed id needs the target before it can be refused.
    ];
    let error = |verb| {
        let mut args = vec![verb, r"..\project"];
        for flag in bad {
            args.extend(["--set", flag]);
        }
        let (code, _, err) = b.run(&args);
        assert_eq!(code, 2);
        for flag in bad {
            assert!(err.contains(flag), "{err}");
        }
        err
    };
    assert_eq!(error("export"), error("convert"));
}

#[test]
fn a_bad_preset_starts_no_program() {
    let b = Bench::new();
    for preset in ["cs-missing", "missing.toml"] {
        let error = |verb| {
            let (code, _, err) = b.run(&[verb, r"..\project", "--preset", preset, "--dry-run"]);
            assert_eq!(code, 2, "{err}");
            assert!(err.contains(preset), "{err}");
            err
        };
        assert_eq!(error("convert"), error("export"));
    }
}

#[test]
fn invalid_preset_contents_start_no_program() {
    let b = Bench::new();
    for (name, body) in [
        ("cycle", "base='cycle'"),
        (
            "glob",
            "base='cs-quality'\n[[rules]]\nmatch={glob='['}\noverrides={}",
        ),
        ("profile", "base='cs-quality'\n[defaults]\nformat='invalid'"),
    ] {
        let path = format!("{name}.toml");
        std::fs::write(
            b.at.join("work").join(&path),
            format!("schema_version=1\nid='{name}'\nversion='1.0.0'\n{body}\n"),
        )
        .unwrap();
        let (code, _, why) = b.run(&["export", r"..\project", "--preset", &path]);
        assert_eq!(code, 2);
        assert!(
            why.contains(&format!("--preset {path}")) && !why.contains("tessalith.exe"),
            "{why}"
        );
    }
}

#[test]
fn preset_errors_name_the_flag_in_both_commands() {
    let b = Bench::new();
    let presets = b.at.join("roaming/sdc/presets");
    std::fs::create_dir_all(&presets).unwrap();
    for path in [presets.join("installed.toml"), b.at.join("work/dup.toml")] {
        std::fs::write(
            path,
            "schema_version=1\nid='mine'\nversion='1.0.0'\nbase='cs-quality'\n",
        )
        .unwrap();
    }
    for id in ["cs-missing", "", "dup.toml"] {
        let why = |verb| b.run(&[verb, r"..\project", "--preset", id, "--dry-run"]);
        let (code, _, err) = why("convert");
        assert_eq!(why("export"), (code, String::new(), err.clone()));
        assert!(
            code == 2 && err.contains("--preset") && err.contains(id),
            "{err}"
        );
    }
}

#[test]
fn files_of_two_projects_exit_2() {
    let b = Bench::new();
    for dir in ["a", "b"] {
        std::fs::create_dir_all(b.at.join("work").join(dir)).unwrap();
        std::fs::write(b.at.join("work").join(dir).join(format!("{dir}.png")), []).unwrap();
    }
    for (first, second, why) in [
        ("a/a.png", "b/b.png", "same project"),
        ("a", "b/b.png", "one folder"),
        ("a", "b", "one folder"),
    ] {
        let (code, _, err) = b.run(&["export", first, second]);
        assert_eq!(code, 2);
        assert!(
            err.contains(why)
                && err.contains(first.split('/').next_back().unwrap())
                && err.contains(second.split('/').next_back().unwrap()),
            "{err}"
        );
    }
}

#[test]
fn a_request_too_long_is_refused() {
    let b = Bench::new();
    let file = "long-file-name.png";
    std::fs::write(b.at.join("work").join(file), []).unwrap();
    let mut args = vec![file; 1500];
    args[0] = "export";
    let (code, _, err) = b.run(&args);
    assert_eq!(code, 2);
    assert!(
        err.contains("too long") && !err.contains("tessalith.exe"),
        "{err}"
    );
}

#[test]
fn ignore_suffixes_without_a_type_exits_2() {
    let b = Bench::new();
    for flags in [&[][..], &["--set", "subtype:normal.format=bc7"]] {
        let (code, _, err) = b.run(
            &[
                &[
                    "export",
                    "missing",
                    "-o",
                    "out",
                    "--manual",
                    "--ignore-suffixes",
                ][..],
                flags,
            ]
            .concat(),
        );
        assert_eq!(code, 2);
        for word in ["--set subtype=diffuse", "normal", "generic_data"] {
            assert!(err.contains(word), "{err}");
        }
    }
}

#[test]
fn manual_refuses_options_that_need_a_project_or_another_file() {
    let b = Bench::new();
    for (flags, why) in [
        (&["--ignore-suffixes"][..], "--manual"),
        (&["--manual"], "-o"),
        (
            &["--manual", "-o", "out", "--save", "--target", "cs"],
            "--save",
        ),
        (
            &["--manual", "-o", "out", "--accept-questions"],
            "--accept-questions",
        ),
        (
            &["--manual", "-o", "out", "--set", "set:x.shader=pbr"],
            "shader",
        ),
        (
            &[
                "--manual",
                "-o",
                "out",
                "--set",
                "file:x.png.helper.role=ao",
            ],
            "helper.role",
        ),
        (
            &["--manual", "-o", "out", "--set", "resize_relative_to=slot1"],
            "resize_relative_to",
        ),
    ] {
        let (code, _, err) = b.run(&[&["export", "missing"][..], flags].concat());
        assert_eq!(code, 2);
        assert!(
            err.contains(why) && !err.contains("unexpected argument"),
            "{flags:?} {err}"
        );
    }
}

#[test]
fn manual_checks_inputs_before_starting_the_program() {
    let b = Bench::new();
    std::fs::write(b.at.join("work/note.txt"), "hello").unwrap();
    for name in ["missing.dds", "missing", "note.txt"] {
        for dry in [false, true] {
            let mut args = vec!["export", "--manual", name, "-o", "out"];
            if dry {
                args.push("--dry-run");
            }
            let (code, _, err) = b.run(&args);
            assert_eq!(code, 2, "{err}");
            assert!(err.contains(name), "{err}");
        }
    }
}
