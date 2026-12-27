//! Note PX: `sdc.exe` and `tessalith.exe` as one build made them, for the tests that run both.
use std::io::{Read, Seek, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows_sys::Win32::System::Console::{GenerateConsoleCtrlEvent, CTRL_BREAK_EVENT};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicAccountingInformation,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::{CREATE_NEW_CONSOLE, CREATE_NEW_PROCESS_GROUP};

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

/// An `sdc.exe` that a test stops, in a job of the test's own: whatever it started ends with this, also when `sdc` is gone
/// and the test fails.
pub struct Started {
    child: Child,
    job: OwnedHandle,
    /// Files, because a pipe that nobody reads would hold the process.
    said: [std::fs::File; 2],
}

impl Started {
    /// In a process group of its own, for `ctrl_break`.
    #[track_caller]
    pub fn new(c: &mut Command) -> Started {
        Started::with(c.creation_flags(CREATE_NEW_PROCESS_GROUP))
    }

    /// In a console of its own whose window is never shown, for `close_console`.
    #[track_caller]
    pub fn in_a_console(c: &mut Command) -> Started {
        const SW_HIDE: u16 = 0;
        Started::with(c.creation_flags(CREATE_NEW_CONSOLE).show_window(SW_HIDE))
    }

    #[track_caller]
    fn with(c: &mut Command) -> Started {
        // SAFETY: both may be null: no access rights of its own, and no name.
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        assert!(!job.is_null(), "{}", std::io::Error::last_os_error());
        // SAFETY: the handle is new and has no other owner.
        let job = unsafe { OwnedHandle::from_raw_handle(job) };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the job is live, and `limits` is the structure of this class, with its size.
        let set = unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
        };
        assert_ne!(set, 0, "{}", std::io::Error::last_os_error());
        let said = [(); 2].map(|()| tempfile::tempfile().unwrap());
        let [out, err] = said.each_ref().map(|f| f.try_clone().unwrap());
        let child = c.stdout(out).stderr(err).spawn().unwrap();
        let started = Started { child, job, said };
        let (job, child) = (started.job.as_raw_handle(), started.child.as_raw_handle());
        // SAFETY: both handles are live. It is in the job long before it has checked and started `tessalith.exe`.
        let taken = unsafe { AssignProcessToJobObject(job, child) };
        if taken == 0 {
            let e = std::io::Error::last_os_error();
            // Not in the job, so this one is ended by its own handle.
            let _ = { started }.child.kill();
            panic!("{e}");
        }
        started
    }

    /// How many processes of it still run.
    #[track_caller]
    fn running(&self) -> u32 {
        let mut all = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: the job is live, and `all` is the structure of this class, with its size. The length may be null.
        let read = unsafe {
            QueryInformationJobObject(
                self.job.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                (&raw mut all).cast(),
                size_of_val(&all) as u32,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(read, 0, "{}", std::io::Error::last_os_error());
        all.ActiveProcesses
    }

    /// The end of `sdc` and all it started, within `limit`.
    #[track_caller]
    pub fn gone_within(&mut self, limit: Duration) -> Output {
        let since = Instant::now();
        while self.running() > 0 {
            let left = self.running();
            assert!(since.elapsed() < limit, "{left} still run after {limit:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
        let [stdout, stderr] = self.said.each_mut().map(|f| {
            let mut bytes = vec![];
            f.rewind().and_then(|()| f.read_to_end(&mut bytes)).unwrap();
            bytes
        });
        Output {
            status: self.child.wait().unwrap(),
            stdout,
            stderr,
        }
    }

    /// The same without a time to hold it to.
    #[track_caller]
    pub fn ended(&mut self) -> Output {
        self.gone_within(Duration::from_secs(120))
    }

    pub fn is_running(&mut self) -> bool {
        self.child.try_wait().unwrap().is_none()
    }

    /// Ends `sdc.exe` alone, as the Task Manager would.
    pub fn kill(&mut self) {
        self.child.kill().unwrap();
    }

    /// Windows sends a Ctrl+C to no single group of processes; `sdc` takes both.
    #[track_caller]
    pub fn ctrl_break(&self) {
        // SAFETY: it takes two numbers. The group is that of a child whose handle is open, so its id is no one else's.
        let sent = unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, self.child.id()) };
        assert_ne!(sent, 0, "{}", std::io::Error::last_os_error());
    }

    /// What a click on the X of its console window sends. The window is found by the id of the child.
    #[track_caller]
    pub fn close_console(&self) {
        use windows_sys::core::BOOL;
        use windows_sys::Win32::Foundation::{HWND, LPARAM};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
        };
        struct Search(u32, Vec<HWND>);
        unsafe extern "system" fn each(window: HWND, to: LPARAM) -> BOOL {
            // SAFETY: `to` is the `Search` of the call below, which waits for the last window and shares it with nobody.
            let search = unsafe { &mut *(to as *mut Search) };
            let mut owner = 0;
            // SAFETY: a window that is gone by now leaves `owner` as it is.
            unsafe { GetWindowThreadProcessId(window, &raw mut owner) };
            if owner == search.0 {
                search.1.push(window);
            }
            1
        }
        let mut search = Search(self.child.id(), vec![]);
        // SAFETY: `each` gets a pointer that lives as long as this call.
        unsafe { EnumWindows(Some(each), (&raw mut search) as LPARAM) };
        let [window] = search.1[..] else {
            panic!("{} windows", search.1.len());
        };
        // SAFETY: a message to a window of the child, without pointers in it.
        let sent = unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
        assert_ne!(sent, 0, "{}", std::io::Error::last_os_error());
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        // The job ends with its handle, after this, and all of its processes with it. The child is ended here too, so that
        // it can be waited for.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
