//! Status takes one folder or a list of files, with no way to request a write.
use std::process::Command;

#[test]
fn status_takes_one_folder_and_one_output_style() {
    let d = tempfile::tempdir().unwrap();
    let call = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_sdc"))
            .current_dir(d.path())
            .env("APPDATA", d.path().join("app"))
            .env("LOCALAPPDATA", d.path().join("local"))
            .arg("status")
            .args(args)
            .output()
            .unwrap()
    };
    let help = call(&["--help"]);
    let text = String::from_utf8(help.stdout).unwrap();
    assert!(
        help.status.success()
            && text.contains("<INPUT>...")
            && text.contains("--verbose")
            && text.contains("--json"),
        "{text}"
    );
    for args in [
        &[][..],
        &[".", "."],
        &[".", "--json", "--verbose"],
        &[".", "--save"],
        &[".", "-o", "out"],
    ] {
        assert_eq!(call(args).status.code(), Some(2), "{args:?}");
    }
}
