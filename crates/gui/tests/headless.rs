//! Note PX: `tessalith.exe --tessalith-headless`, which runs one command for `sdc` without a window. Every test starts the
//! exe, with app data folders of its own, and ends it itself.
use crate::command_check::{disk, saved};
use engine::command_wire::{
    read_frame, write_frame, Command, CommandResult, ExportRequest, ExportResult, FromProgram,
    RunTotals, ScanState, ToProgram, MAX_REQUEST, PROTOCOL,
};
use engine::presets::AlsoTarget;
use sdc_gui::model::command::nothing_yet;
use std::collections::BTreeMap;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant, SystemTime};

#[cfg(windows)]
#[path = "../../cli/src/version_info.rs"]
mod version_info;

/// How long the program may take for one step, on a busy machine too.
const LIMIT: Duration = Duration::from_secs(120);

/// Ends the program with the test, also when that fails.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Running {
    /// The exit code, once it has ended by itself.
    #[track_caller]
    fn code(&mut self) -> i32 {
        let since = Instant::now();
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                return status.code().unwrap();
            }
            assert!(since.elapsed() < LIMIT, "the program does not end");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

struct Program {
    child: Running,
    /// `None` once it is closed.
    stdin: Option<ChildStdin>,
    lines: Receiver<Result<FromProgram, String>>,
}

impl Program {
    /// With `app` for its app data and the hooks `env`, and its hello read.
    fn start(app: &Path, env: &[(&str, &str)]) -> Program {
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_tessalith"))
            .arg("--tessalith-headless")
            .env("APPDATA", app.join("roaming"))
            .env("LOCALAPPDATA", app.join("local"))
            .env_remove("SDC_PROFILE")
            .envs(env.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut from = BufReader::new(child.stdout.take().unwrap());
        let (to, lines) = channel();
        std::thread::spawn(move || loop {
            let line = match read_frame(&mut from, None) {
                Ok(None) => return,
                Ok(Some(message)) => Ok(message),
                Err(e) => Err(e.to_string()),
            };
            let last = line.is_err();
            if to.send(line).is_err() || last {
                return;
            }
        });
        let program = Program {
            stdin: child.stdin.take(),
            child: Running(child),
            lines,
        };
        let hello = FromProgram::Hello {
            protocol: PROTOCOL,
            version: env!("CARGO_PKG_VERSION").into(),
        };
        assert_eq!(program.next(), Some(hello));
        program
    }

    /// The next message; `None` when stdout is closed.
    #[track_caller]
    fn next(&self) -> Option<FromProgram> {
        match self.lines.recv_timeout(LIMIT) {
            Ok(line) => Some(line.expect("a whole message")),
            Err(RecvTimeoutError::Disconnected) => None,
            Err(RecvTimeoutError::Timeout) => panic!("the program says nothing"),
        }
    }

    /// A program that has ended no longer reads, which its answer shows.
    fn write(&mut self, bytes: &[u8]) {
        let to = self.stdin.as_mut().unwrap();
        let _ = to.write_all(bytes).and_then(|()| to.flush());
    }

    fn ask(&mut self, req: &ExportRequest) {
        self.write(&request(PROTOCOL, req));
    }

    /// Every message up to the end, and the exit code.
    #[track_caller]
    fn end(&mut self) -> (Vec<FromProgram>, i32) {
        let all = std::iter::from_fn(|| self.next()).collect();
        (all, self.child.code())
    }

    /// The one result, which is the last message and has the code of the process; and the messages before it.
    #[track_caller]
    fn answer(&mut self) -> (CommandResult, Vec<FromProgram>) {
        let (mut all, code) = self.end();
        let Some(FromProgram::Result(last)) = all.pop() else {
            panic!("no result at the end: {all:#?}");
        };
        let more = all
            .iter()
            .any(|m| matches!(m, FromProgram::Result(_) | FromProgram::Hello { .. }));
        assert!(!more, "{all:#?}");
        assert_eq!(last.exit_code(), code);
        (*last, all)
    }

    /// `answer` of an export.
    #[track_caller]
    fn result(&mut self) -> (ExportResult, Vec<FromProgram>) {
        match self.answer() {
            (CommandResult::Export(r), all) => (*r, all),
            (other, _) => panic!("{other:?}"),
        }
    }
}

fn request(protocol: u32, req: &ExportRequest) -> Vec<u8> {
    let command = Command::Export(Box::new(req.clone()));
    let mut line = vec![];
    write_frame(&mut line, &ToProgram::Request { protocol, command }).unwrap();
    line
}

/// Note OA: paths count from the folder that the request names, wherever the program was started.
#[test]
fn a_mesh_command_runs_in_its_own_folder() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("a.nif"), b"no nif").unwrap();
    let inputs = engine::nif_wire::Inputs {
        paths: vec!["a.nif".into()],
        recursive: false,
    };
    let ask = |cwd: PathBuf| {
        let command = Command::Nif(Box::new(engine::nif_wire::NifRequest {
            cwd,
            command: engine::nif_wire::NifCommand::Info(inputs.clone()),
            lookup: Default::default(),
            to: Default::default(),
        }));
        let mut line = vec![];
        let protocol = PROTOCOL;
        write_frame(&mut line, &ToProgram::Request { protocol, command }).unwrap();
        let mut p = Program::start(&d.path().join("app"), &[]);
        p.write(&line);
        p.answer().0
    };
    let CommandResult::Nif(r) = ask(d.path().into()) else {
        panic!("another result");
    };
    assert_eq!(r.done.map(|d| (d.files, d.failed)), Some((1, 1)));
    let CommandResult::Nif(r) = ask(d.path().join("none")) else {
        panic!("another result");
    };
    let why = r.error.unwrap().text;
    assert_eq!(r.exit_code, 2);
    assert!(why.contains("can't be used"), "{why}");
}

fn export_of(folder: &Path) -> ExportRequest {
    ExportRequest {
        folder: folder.to_path_buf(),
        out: None,
        dry_run: false,
        accept_questions: false,
        overwrite_foreign: false,
        ev: false,
        files: vec![],
        manual: None,
        save: false,
        flags: Default::default(),
        settings: Default::default(),
    }
}

/// A project with nothing to answer, `<d>/mods/Mod`, which exports to `<d>/out`.
fn clean(d: &Path) -> PathBuf {
    saved(crate::also_export::project(d))
}

/// Catches a program that does something before it is asked, and one that outlives the `sdc` that started it.
#[test]
fn it_waits_for_a_request_and_ends_when_stdin_closes() {
    let d = tempfile::tempdir().unwrap();
    let mut p = Program::start(d.path(), &[]);
    let early = p.lines.recv_timeout(Duration::from_millis(500));
    assert_eq!(early, Err(RecvTimeoutError::Timeout));
    assert_eq!(p.child.0.try_wait().unwrap(), None);
    p.stdin = None;
    assert_eq!(p.end(), (vec![], 3));
    assert_eq!(disk(d.path()).len(), 1, "nothing but the folder itself");
}

/// Each has its one result, which is no export's and says what is wrong. Catches a request that runs because its first part
/// can be read.
#[test]
fn a_cut_oversized_or_wrong_protocol_request_exports_nothing() {
    let d = tempfile::tempdir().unwrap();
    let app = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let before = disk(d.path());
    let whole = request(PROTOCOL, &export_of(&root));
    let cut = whole.strip_suffix(b"\n").unwrap().to_vec();
    // Spaces before the end of the line change nothing in what it says.
    let mut long = cut.clone();
    long.resize(MAX_REQUEST, b' ');
    long.push(b'\n');
    let mut cancel = vec![];
    write_frame(&mut cancel, &ToProgram::Cancel).unwrap();
    for (line, says) in [
        (cut, "cut off"),
        (long, "too long"),
        (request(PROTOCOL + 1, &export_of(&root)), "protocol"),
        (b"{\"request\":1}\n".to_vec(), "can't be read"),
        (cancel, "no command"),
    ] {
        let mut p = Program::start(app.path(), &[]);
        p.write(&line);
        p.stdin = None;
        let (r, all) = p.answer();
        assert_eq!((r.exit_code(), all.len()), (3, 0));
        let CommandResult::NoCommand(said) = r else {
            panic!("{says}: {r:?}");
        };
        assert!(said.contains(says), "{says}: {said}");
        assert_eq!(disk(d.path()), before, "{says}");
    }
    // Guard: the whole line exports.
    let mut p = Program::start(app.path(), &[]);
    p.write(&whole);
    assert_eq!(p.result().0.exit_code, 0);
    assert_ne!(disk(d.path()), before);
}

/// The command's own result, also when a worker panicked, and exit 3 with the panic's text when the command itself did, after
/// the run wrote its files. Catches an event after the result, two results, and a program that dies without one.
#[test]
fn one_result_and_it_is_the_last_line() {
    let app = tempfile::tempdir().unwrap();
    let run = |env: &[(&str, &str)], dry_run: bool| {
        let d = tempfile::tempdir().unwrap();
        let root = clean(d.path());
        let mut p = Program::start(app.path(), env);
        p.ask(&ExportRequest {
            dry_run,
            ..export_of(&root)
        });
        let (r, all) = p.result();
        assert_eq!(r.project, root);
        let events = all.iter().filter(|m| matches!(m, FromProgram::Event(_)));
        (r, events.count(), d.path().join("out").exists())
    };
    let (r, events, made) = run(&[], false);
    assert_eq!((r.exit_code, r.message), (0, None));
    assert!(events > 0 && made && r.files.len() > 4, "{:#?}", r.files);

    let (r, events, made) = run(&[], true);
    assert_eq!((r.exit_code, events, made), (0, 0, false), "{r:#?}");
    assert!(!r.planned.is_empty());

    let (r, events, made) = run(&[("SDC_TEST_PANIC_ON_PLAN", "cup.png@load")], false);
    assert_eq!(r.exit_code, 1, "{r:#?}");
    assert!(events > 0 && made && r.run != RunTotals::None);

    // The folder isn't there, so the hook panics on the main thread, between the engine's run and the JSON.
    let gone = app.path().join("gone");
    let hold = format!("finish:{}", gone.display());
    let (r, events, made) = run(&[("SDC_TEST_HOLD", &hold)], false);
    assert_eq!((r.exit_code, &r.run), (3, &RunTotals::None));
    assert!(events > 0 && made);
    let said = r.message.unwrap();
    assert!(said.contains("SDC_TEST_HOLD's folder"), "{said}");
}

/// D353: the result is made ready behind the run, and a panic there is still a result.
#[test]
fn a_panic_behind_the_run_is_a_result() {
    let d = tempfile::tempdir().unwrap();
    let app = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let mut p = Program::start(app.path(), &[("SDC_TEST_PANIC_BEHIND_RUN", "1")]);
    p.ask(&export_of(&root));
    let (r, _) = p.result();
    assert_eq!(r.exit_code, 3, "{r:#?}");
    let said = r.message.unwrap();
    assert!(said.contains("SDC_TEST_PANIC_BEHIND_RUN"), "{said}");
}

/// The system starts no thread for the program that would hear a cancel. Catches a program that dies without a result, and
/// one that runs a command nobody can stop.
#[test]
fn a_command_that_cannot_hear_a_cancel_does_not_start() {
    let d = tempfile::tempdir().unwrap();
    let app = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let before = disk(d.path());
    let mut p = Program::start(app.path(), &[("SDC_TEST_NO_LISTENER", "1")]);
    p.ask(&export_of(&root));
    let (r, all) = p.result();
    assert_eq!((r.exit_code, &r.project, all.len()), (3, &root, 0));
    let said = r.message.unwrap();
    assert!(said.contains("a cancel could not be heard"), "{said}");
    assert_eq!(disk(d.path()), before);
}

/// The window can't be made, and who started the program reads no more of what it says. Catches an error that is written
/// with `eprintln!`, which panics then.
#[test]
fn a_window_that_cannot_open_is_an_exit_code() {
    let app = tempfile::tempdir().unwrap();
    let start = |reads: bool| {
        let child = std::process::Command::new(env!("CARGO_BIN_EXE_tessalith"))
            .env("APPDATA", app.path().join("roaming"))
            .env("LOCALAPPDATA", app.path().join("local"))
            .env("SDC_TEST_NO_WINDOW", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut child = Running(child);
        let err = child.0.stderr.take().filter(|_| reads);
        // Read once it has ended: a window that opens all the same must not hang the test.
        let code = child.code();
        (code, err.map(|err| std::io::read_to_string(err).unwrap()))
    };
    let (code, said) = start(true);
    assert_eq!(code, 1);
    assert!(said.unwrap().contains("SDC_TEST_NO_WINDOW"));
    assert_eq!(start(false), (1, None));
}

/// Waits until a program held at `<folder>/reached` is there: its process id.
#[track_caller]
fn reached(folder: &Path) -> u32 {
    let since = Instant::now();
    loop {
        if let Ok(id) = std::fs::read_to_string(folder.join("reached")) {
            return id.parse().unwrap();
        }
        assert!(since.elapsed() < LIMIT, "the hook is not reached");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Wherever the run is held, each of the three says stop. Catches a program that knows the word alone, and one that listens
/// only until the run starts.
#[test]
fn a_cancel_a_bad_line_and_the_end_of_stdin_stop_the_run() {
    let app = tempfile::tempdir().unwrap();
    for (place, line) in [
        ("convert", Some("\"cancel\"\n")),
        ("finish", Some("nonsense\n")),
        ("walk", None),
    ] {
        let d = tempfile::tempdir().unwrap();
        let mut m = crate::also_export::project(d.path());
        m.set_also_tick(AlsoTarget::Vanilla, true);
        let root = saved(m);
        let hooks = tempfile::tempdir().unwrap();
        let hold = format!("{place}:{}", hooks.path().display());
        let mut p = Program::start(app.path(), &[("SDC_TEST_HOLD", &hold)]);
        p.ask(&export_of(&root));
        assert_eq!(reached(hooks.path()), p.child.0.id());
        assert_eq!(p.child.0.try_wait().unwrap(), None, "{place}");
        match line {
            Some(line) => p.write(line.as_bytes()),
            None => p.stdin = None,
        }
        let (r, _) = p.result();
        assert_eq!(r.exit_code, 1, "{place}: {r:#?}");
        assert!(r.message.unwrap().contains("cancelled"), "{place}");
        let converted = d.path().join("out/Mod PBR/textures").exists();
        assert_eq!(converted, place != "convert", "{place}");
    }
}

/// The plan is there when the cancel comes, and the settings have a note of their own. Catches a cancelled dry run that
/// lists what it had by then or ends well, and one that only leaves the note out.
#[test]
fn a_dry_run_cancelled_with_its_result_lists_nothing() {
    let d = tempfile::tempdir().unwrap();
    let app = tempfile::tempdir().unwrap();
    let hooks = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(app.path().join("roaming/sdc")).unwrap();
    std::fs::write(app.path().join("roaming/sdc/gui.toml"), "recent = 5").unwrap();
    let req = ExportRequest {
        dry_run: true,
        ..export_of(&clean(d.path()))
    };
    let hold = format!("result:{}", hooks.path().display());
    let mut p = Program::start(app.path(), &[("SDC_TEST_HOLD", &hold)]);
    p.ask(&req);
    reached(hooks.path());
    p.write(b"\"cancel\"\n");
    let (r, _) = p.result();
    let why = "The export was cancelled before it wrote a file";
    let empty = ExportResult {
        exit_code: 1,
        message: Some(why.into()),
        ..nothing_yet(&req)
    };
    assert_eq!(r, empty);

    // The folder isn't there, so the hook panics, which sets the token as well.
    let hold = format!("result:{}", app.path().join("gone").display());
    let mut p = Program::start(app.path(), &[("SDC_TEST_HOLD", &hold)]);
    p.ask(&req);
    let (r, _) = p.result();
    assert_eq!(r.exit_code, 3, "{r:#?}");
    let said = r.message.unwrap();
    assert!(said.contains("SDC_TEST_HOLD's folder"), "{said}");
}

/// Such a name can't be sent in an event. Catches a run that ends there, and one that loses the message without a word.
#[cfg(windows)]
#[test]
fn a_name_that_is_not_unicode_is_counted_in_the_notes() {
    use std::os::windows::ffi::OsStringExt;
    let d = tempfile::tempdir().unwrap();
    let app = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let folder = root.join("textures/clutter");
    let mut name = std::ffi::OsString::from_wide(&[0x61, 0xD800]);
    name.push("_n.png");
    std::fs::copy(folder.join("cup_n.png"), folder.join(name)).unwrap();
    let mut p = Program::start(app.path(), &[]);
    p.ask(&ExportRequest {
        accept_questions: true,
        ..export_of(&root)
    });
    let (r, all) = p.result();
    assert!(all.iter().any(|m| matches!(m, FromProgram::Event(_))));
    let said = |n: &String| n.contains("not valid Unicode");
    assert!(r.notes.iter().any(said), "{r:#?}");
    assert!(d.path().join("out/textures/clutter/cup.dds").is_file());
}

/// Every file under `dir` with its date and bytes, and every folder, without the side files SQLite makes for a reader.
fn app_files(dir: &Path) -> BTreeMap<PathBuf, Option<(SystemTime, Vec<u8>)>> {
    let all = walkdir::WalkDir::new(dir).into_iter().map(|e| e.unwrap());
    let side = |p: &Path| p.ends_with("scan.db-wal") || p.ends_with("scan.db-shm");
    let kept = all.filter(|e| !side(e.path()));
    kept.map(|e| {
        let file = e.file_type().is_file().then(|| {
            let date = e.metadata().unwrap().modified().unwrap();
            (date, std::fs::read(e.path()).unwrap())
        });
        (e.into_path(), file)
    })
    .collect()
}

/// The settings, the presets and the scan are read, and nothing is written beside them. Catches the caches and the crash log
/// of the window, `gui.toml` saved with the project among the recent ones, a stage timing, and a scan database that is
/// brought up to date.
#[test]
fn app_data_is_untouched() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Scan {
        None,
        /// A connection has rows that are in the log alone.
        Filled,
        OtherVersion,
    }
    for scan in [Scan::None, Scan::Filled, Scan::OtherVersion] {
        let d = tempfile::tempdir().unwrap();
        let app = tempfile::tempdir().unwrap();
        let root = clean(d.path());
        let (roaming, local) = (app.path().join("roaming/sdc"), app.path().join("local/sdc"));
        std::fs::create_dir_all(roaming.join("presets")).unwrap();
        std::fs::create_dir_all(&local).unwrap();
        let recent = "recent = ['C:\\none']\nanalysis_cache_mb = 64\n";
        std::fs::write(roaming.join("gui.toml"), recent).unwrap();
        std::fs::write(roaming.join("config.toml"), "").unwrap();
        let preset = "[preset]\nid = \"mine\"\nextends = \"cs-quality\"\n";
        std::fs::write(roaming.join("presets/mine.toml"), preset).unwrap();
        let db = local.join("scan.db");
        let open = (scan != Scan::None).then(|| {
            drop(modscan::store::Store::open(&db).unwrap());
            let c = rusqlite::Connection::open(&db).unwrap();
            if scan == Scan::OtherVersion {
                c.execute_batch("PRAGMA user_version = 1").unwrap();
            }
            c.execute_batch("CREATE TABLE more (x); INSERT INTO more VALUES (1);")
                .unwrap();
            c
        });
        if scan == Scan::Filled {
            let log = std::fs::metadata(local.join("scan.db-wal")).unwrap();
            assert!(log.len() > 0, "guard: the log is filled");
        }
        let before = app_files(app.path());
        let profile = d.path().join("profile");
        for dry_run in [true, false] {
            let env = [("SDC_PROFILE", profile.to_str().unwrap())];
            let mut p = Program::start(app.path(), &env);
            p.ask(&ExportRequest {
                dry_run,
                ..export_of(&root)
            });
            let (r, _) = p.result();
            assert_eq!(r.exit_code, 0, "{scan:?}: {r:#?}");
            assert!(!r.notes.iter().any(|n| n.contains("Settings")), "{r:#?}");
            let known = match scan {
                Scan::None => r.scan == ScanState::None,
                Scan::Filled => matches!(r.scan, ScanState::From { .. }),
                Scan::OtherVersion => r.scan == ScanState::OtherVersion,
            };
            assert!(known, "{scan:?}: {:?}", r.scan);
            let after = app_files(app.path());
            assert_eq!(
                after.keys().collect::<Vec<_>>(),
                before.keys().collect::<Vec<_>>()
            );
            assert!(after == before, "{scan:?}: a file was written");
            assert!(!profile.exists());
        }
        drop(open);
    }
}

/// A `gui.toml` that can't be read is said, and the defaults are used, as in the window.
#[test]
fn settings_that_cannot_be_read_are_a_note() {
    let d = tempfile::tempdir().unwrap();
    let app = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    std::fs::create_dir_all(app.path().join("roaming/sdc")).unwrap();
    std::fs::write(app.path().join("roaming/sdc/gui.toml"), "recent = 5").unwrap();
    let mut p = Program::start(app.path(), &[]);
    p.ask(&export_of(&root));
    let (r, _) = p.result();
    assert_eq!(r.exit_code, 0, "{r:#?}");
    assert!(r.notes[0].contains("gui.toml"), "{:?}", r.notes);
}

/// The top-level windows of a process, hidden ones too.
#[cfg(windows)]
fn windows_of(id: u32) -> usize {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId};
    unsafe extern "system" fn each(window: HWND, to: LPARAM) -> i32 {
        // SAFETY: `to` is the `(id, count)` below, which lives until `EnumWindows` returns; it calls this on its thread.
        let (id, count) = unsafe { &mut *(to as *mut (u32, usize)) };
        let mut own = 0;
        // SAFETY: `own` is a live u32, and a handle that is no window any more only makes the call fail.
        unsafe { GetWindowThreadProcessId(window, &mut own) };
        *count += usize::from(own == *id);
        1
    }
    let mut found = (id, 0usize);
    // SAFETY: `each` has the signature that is asked for, and `found` outlives the call.
    unsafe { EnumWindows(Some(each), &raw mut found as LPARAM) };
    found.1
}

/// The names of the libraries a process has loaded, in lower case.
#[cfg(windows)]
fn modules_of(id: u32) -> Vec<String> {
    let said = std::process::Command::new("tasklist")
        .args(["/M", "/FO", "CSV", "/NH", "/FI"])
        .arg(format!("PID eq {id}"))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&said.stdout).to_lowercase();
    let names = said.split([',', '"']).map(str::trim);
    names
        .filter(|n| n.ends_with(".dll"))
        .map(str::to_string)
        .collect()
}

/// What a window with its 3D view brings: Direct3D 12, Vulkan and the graphics drivers. `d3d11`, `dxgi` and `opengl32` say
/// nothing, since the exe names them itself and they are there before `main`.
#[cfg(windows)]
fn of_a_gpu(modules: &[String]) -> Vec<&String> {
    let named = |n: &&String| {
        let whole = ["d3d12.dll", "d3d12core.dll", "vulkan-1.dll"];
        let driver = [
            "nvwgf2", "nvoglv", "nvldumd", "amdxc", "atidx", "amdvlk", "igd1", "igc",
        ];
        whole.contains(&n.as_str()) || driver.iter().any(|d| n.starts_with(d))
    };
    modules.iter().filter(named).collect()
}

/// Looked at when the engine is done and the finishers begin. The control: this process gets a hidden window and Direct3D 12,
/// and the same two looks find them.
#[cfg(windows)]
#[test]
fn no_window_and_no_gpu_module() {
    let d = tempfile::tempdir().unwrap();
    let app = tempfile::tempdir().unwrap();
    let root = clean(d.path());
    let hold = format!("finish:{}", app.path().display());
    let mut p = Program::start(app.path(), &[("SDC_TEST_HOLD", &hold)]);
    p.ask(&export_of(&root));
    let id = reached(app.path());
    let modules = modules_of(id);
    assert!(modules.iter().any(|m| m == "kernel32.dll"), "{modules:?}");
    assert_eq!(of_a_gpu(&modules), [""; 0], "{modules:?}");
    assert_eq!(windows_of(id), 0);
    std::fs::write(app.path().join("go"), "").unwrap();
    assert_eq!(p.result().0.exit_code, 0);

    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut std::ffi::c_void;
    }
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (class, library) = (wide("STATIC"), wide("d3d12.dll"));
    let none = std::ptr::null_mut();
    let had = windows_of(std::process::id());
    // SAFETY: `class` is a system class's name with its zero, and every other argument may be null or 0.
    let window = unsafe {
        let (name, data) = (std::ptr::null(), std::ptr::null());
        CreateWindowExW(
            0,
            class.as_ptr(),
            name,
            0,
            0,
            0,
            1,
            1,
            none,
            none,
            none,
            data,
        )
    };
    assert!(!window.is_null());
    let has = windows_of(std::process::id());
    // SAFETY: the window was made above, on this thread.
    unsafe { DestroyWindow(window) };
    assert!(has > had, "{has} {had}");
    // SAFETY: `library` is a name with its zero. The library stays loaded, so nothing is left pointing into it.
    assert!(!unsafe { LoadLibraryW(library.as_ptr()) }.is_null());
    assert!(!of_a_gpu(&modules_of(std::process::id())).is_empty());
}

/// `sdc` reads these from the exe before it starts it, with this same function. Catches a protocol number that isn't the
/// engine's, and one that is not in the version resource.
#[cfg(windows)]
#[test]
fn the_resource_names_the_protocol() {
    let names = ["InternalName", "ProductVersion", "TessalithHeadless"];
    let read = version_info::resource(Path::new(env!("CARGO_BIN_EXE_tessalith")), names);
    let protocol = PROTOCOL.to_string();
    assert_eq!(
        read.each_ref().map(Option::as_deref),
        [
            Some("tessalith"),
            Some(env!("CARGO_PKG_VERSION")),
            Some(&*protocol)
        ],
        "without rc.exe of the Windows SDK the build leaves the resource out"
    );
}
