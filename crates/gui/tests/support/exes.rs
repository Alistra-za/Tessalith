//! Note PX: `sdc.exe` and `tessalith.exe` as one build made them, for the tests that run both.
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Longer than a cold build of `sdc.exe` on a busy machine: past it another cargo holds the build folder.
const LIMIT: Duration = Duration::from_secs(900);

/// The folder with both exes, made once per process. A run of `--test it` alone does not build `sdc.exe` again, so an old one
/// can lie beside the `tessalith.exe` under test; cargo is asked for both, with the profile, target and folder of this run.
pub fn stage_exes() -> &'static Path {
    static STAGED: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    match STAGED.get_or_init(stage) {
        Ok(folder) => folder,
        Err(why) => panic!("sdc.exe and tessalith.exe can't be staged: {why}"),
    }
}

fn stage() -> Result<PathBuf, String> {
    let own = Path::new(env!("CARGO_BIN_EXE_tessalith"));
    // `<build folder>/<triple>/<profile>/tessalith.exe`: `.cargo/config.toml` always names a triple.
    let above: Vec<&Path> = own.ancestors().skip(1).take(3).collect();
    let [profile, triple, target] = above[..] else {
        return Err(format!("{} is in no build folder", own.display()));
    };
    let name = |p: &Path| p.file_name().unwrap_or_default().to_owned();
    let cargo = std::env::var_os("CARGO").ok_or("run the tests with cargo")?;
    let file = || tempfile::tempfile().map_err(|e| format!("no temporary file: {e}"));
    let (mut out, mut err) = (file()?, file()?);
    let mut build = Command::new(cargo);
    build
        .args(["test", "--no-run", "--offline", "--message-format=json"])
        // The two test binaries that need the exes. Without them every test binary of both packages would be linked.
        .args([
            "-p",
            "sdc-gui",
            "-p",
            "sdc",
            "--test",
            "it",
            "--test",
            "cli_export",
        ])
        .arg("--target")
        .arg(name(triple))
        .arg("--target-dir")
        .arg(target)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .stdout(out.try_clone().map_err(|e| e.to_string())?)
        .stderr(err.try_clone().map_err(|e| e.to_string())?);
    if name(profile) != "debug" {
        build.arg("--profile").arg(name(profile));
    }
    // Cargo gives a test what the build script sets, so it is there and empty in a build without a tag. The script looks at
    // it: cargo would build the running test binary again, which fails.
    if std::env::var_os("SDC_RELEASE_TAG").is_some_and(|tag| tag.is_empty()) {
        build.env_remove("SDC_RELEASE_TAG");
    }
    let since = Instant::now();
    let mut build = build.spawn().map_err(|e| format!("cargo: {e}"))?;
    let ended = loop {
        if let Some(status) = build.try_wait().map_err(|e| e.to_string())? {
            break Some(status);
        }
        if since.elapsed() > LIMIT {
            let _ = build.kill();
            let _ = build.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let read = |f: &mut std::fs::File| {
        let mut bytes = vec![];
        let done = f.rewind().and_then(|()| f.read_to_end(&mut bytes));
        done.map(|_| String::from_utf8_lossy(&bytes).into_owned())
            .map_err(|e| e.to_string())
    };
    let (said, more) = (read(&mut out)?, read(&mut err)?);
    match ended {
        None => {
            return Err(format!(
                "cargo did not end within {} s; another cargo may hold the build folder:\n{more}",
                LIMIT.as_secs()
            ))
        }
        Some(status) if !status.success() => {
            let lines = said.lines().filter_map(|l| serde_json::from_str(l).ok());
            let errors = lines.filter_map(|v: serde_json::Value| {
                let shown = v["message"]["level"] == "error";
                shown.then(|| v["message"]["rendered"].as_str().map(String::from))?
            });
            let errors: String = errors.collect();
            return Err(format!("the build failed:\n{more}{errors}"));
        }
        Some(_) => {}
    }
    let mut built = 0;
    let mut exes: [Vec<PathBuf>; 2] = Default::default();
    for line in said.lines() {
        let v: serde_json::Value =
            serde_json::from_str(line).map_err(|e| format!("cargo said {line}: {e}"))?;
        if v["reason"] != "compiler-artifact" {
            continue;
        }
        built += usize::from(v["fresh"] == false);
        let bin = v["target"]["kind"][0] == "bin";
        for (exe, want) in exes.iter_mut().zip(["sdc", "tessalith"]) {
            if let Some(path) = v["executable"].as_str().filter(|_| bin) {
                if v["target"]["name"] == want {
                    exe.push(path.into());
                }
            }
        }
    }
    let [[sdc], [tessalith]] = exes.each_ref().map(Vec::as_slice) else {
        return Err(format!("the build names {exes:?}"));
    };
    if tessalith.components().ne(own.components()) {
        return Err(format!(
            "{} is not the exe of this run, {}",
            tessalith.display(),
            own.display()
        ));
    }
    // In the build folder, and the same one each time: together they are about 100 MB.
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("staged-exes");
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    for exe in [sdc, tessalith] {
        let to = folder.join(name(exe));
        let failed = |e: std::io::Error| format!("{}: {e}", to.display());
        let bytes = std::fs::read(exe).map_err(failed)?;
        // One that another run of the tests has started can't be written, and need not be.
        if !std::fs::read(&to).is_ok_and(|had| had == bytes) {
            std::fs::write(&to, bytes).map_err(failed)?;
        }
    }
    // Not `eprintln!`, which the test harness holds back: how much a run spends here shows in its log.
    let _ = writeln!(
        std::io::stderr(),
        "staged sdc.exe and tessalith.exe: {:.1} s, {built} parts built",
        since.elapsed().as_secs_f32()
    );
    Ok(folder)
}
