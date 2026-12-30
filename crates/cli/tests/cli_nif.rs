//! Note OA: `sdc nif` up to the start of the hidden program. The tests that start it are in the `sdc-gui` crate.
use std::path::Path;
use std::process::Command;

/// A copy of `sdc.exe` alone in a folder: exit code, stdout, stderr.
fn run<A: AsRef<std::ffi::OsStr>>(at: &Path, args: &[A]) -> (i32, String, String) {
    let exe = at.join("sdc.exe");
    if !exe.exists() {
        std::fs::copy(env!("CARGO_BIN_EXE_sdc"), &exe).unwrap();
    }
    let o = Command::new(exe)
        .arg("nif")
        .args(args)
        .current_dir(at)
        .output()
        .unwrap();
    let text = |b| String::from_utf8(b).unwrap();
    (o.status.code().unwrap(), text(o.stdout), text(o.stderr))
}

#[test]
fn the_help_names_every_command() {
    let d = tempfile::tempdir().unwrap();
    let (code, out, _) = run(d.path(), &["--help"]);
    assert_eq!(code, 0);
    let all = [
        "info",
        "check",
        "diff",
        "dump",
        "set",
        "clips",
        "export",
        "render",
        "convert",
        "remove",
        "copy",
        "new",
        "node",
        "move",
        "order",
        "collision",
        "shape",
    ];
    for name in all {
        assert!(out.contains(&format!("\n  {name} ")), "{name}: {out}");
        assert_eq!(run(d.path(), &[name, "--help"]).0, 0, "{name}");
    }
    let (code, _, err) = run(d.path(), &["infoo", "a.nif"]);
    assert_eq!(code, 2);
    assert!(err.contains("'info'"), "{err}");
}

/// A command that writes names its folder, and what belongs together is asked for together.
#[test]
fn wrong_arguments_are_a_usage_error() {
    let d = tempfile::tempdir().unwrap();
    for (args, want) in [
        (&["info"][..], "<FILE>"),
        (&["set", "a.nif", "scale=2"], "--output"),
        (&["render", "a.nif"], "--output"),
        (&["render", "a", "-o", "x", "--pose", "p"], "--skeleton"),
        (&["render", "a", "-o", "x", "--skeleton", "p"], "--pose"),
        (
            &[
                "render",
                "a",
                "-o",
                "x",
                "--pose",
                "p",
                "--skeleton",
                "s",
                "--clip",
                "c",
            ],
            "cannot be used with",
        ),
        (
            &["convert", "a", "-o", "x", "--head-part", "--no-head-part"],
            "cannot be used with",
        ),
        (
            &["set", "a", "-o", "x", "--clips", "c", "--npz", "n"],
            "cannot be used with",
        ),
        (
            &[
                "collision",
                "a",
                "-o",
                "x",
                "--use",
                "static",
                "--mesh",
                "all",
                "--box",
                "b",
            ],
            "cannot be used with",
        ),
        (
            &["set", "scale=2", "-o", "x"],
            "Name a .nif file or a folder",
        ),
    ] {
        let (code, out, err) = run(d.path(), args);
        assert_eq!((code, out.as_str()), (2, ""), "{args:?}: {err}");
        assert!(err.contains(want), "{args:?}: {err}");
    }
}

/// Said before the program is looked for, which isn't there.
#[cfg(windows)]
#[test]
fn a_wrong_name_that_cannot_be_sent_is_told() {
    use std::os::windows::ffi::OsStringExt;
    let d = tempfile::tempdir().unwrap();
    let odd = std::ffi::OsString::from_wide(&[0xd800]);
    let (code, _, err) = run(d.path(), &["info".into(), odd]);
    assert_eq!(code, 2);
    assert!(err.contains("not valid Unicode"), "{err}");
}

/// The command is right, so what is missing is told, with `--json` as the one object too.
#[test]
fn without_a_tessalith_exe_it_says_so() {
    let d = tempfile::tempdir().unwrap();
    let (code, out, err) = run(d.path(), &["info", "a.nif"]);
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(
        err.starts_with("sdc: There is no tessalith.exe in "),
        "{err}"
    );
    let (code, out, _) = run(d.path(), &["info", "a.nif", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        (code, &v["kind"], &v["exit_code"]),
        (2, &"error".into(), &2.into())
    );
}
