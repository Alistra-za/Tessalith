//! Runs one command in the `tessalith.exe` beside `sdc.exe`, without a window (Note PX). It knows nothing of what a command
//! does: `find` the program, `run` a command with it, and get that command's result.
use engine::api::CancelToken;
use engine::command_wire::{
    read_frame, write_frame, Command, CommandResult, FromProgram, ToProgram, PROTOCOL,
};
use std::ffi::OsStr;
use std::fmt;
use std::fs::File;
use std::io::{self, BufReader, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use windows_sys::Win32::Storage::FileSystem::{
    GetFileVersionInfoExW, GetFileVersionInfoSizeExW, VerQueryValueW, FILE_SHARE_READ,
    FILE_VER_GET_NEUTRAL,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

const NAME: &str = "tessalith.exe";
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// How often a wait looks again.
const POLL: Duration = Duration::from_millis(20);

/// How long the program may take for the two steps that are none of the command's own work.
#[derive(Clone, Copy)]
struct Limits {
    /// To its hello, from its start.
    hello: Duration,
    /// To its end, from its result.
    end: Duration,
}

const LIMITS: Limits = Limits {
    hello: Duration::from_secs(30),
    end: Duration::from_secs(10),
};

/// The `tessalith.exe` of this release. Its file is open, so that nobody can write, rename or delete what was checked.
#[derive(Debug)]
pub struct Program {
    path: PathBuf,
    held: File,
}

/// Why there is no result: the program could not be started, broke the rules of the messages or had to be ended. Exit 3.
#[derive(Debug)]
pub struct HiddenError(String);

impl fmt::Display for HiddenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{NAME} {}", self.0)
    }
}

/// The program in the folder of `sdc.exe`, checked and not started. No other place is looked at: an older one would open a
/// window, and another program would be asked to run. `Err`: what is wrong with it, a usage error.
pub fn find() -> Result<Program, String> {
    let sdc = std::env::current_exe();
    let sdc = sdc.map_err(|e| format!("The folder of sdc.exe can't be told: {e}"))?;
    find_in(sdc.parent().unwrap_or(&sdc))
}

fn find_in(folder: &Path) -> Result<Program, String> {
    let path = folder.join(NAME);
    let wrong = |why: String| {
        format!("{why}. sdc runs this command with the {NAME} in its own folder, and both must come from the same release")
    };
    let held = hold(&path).map_err(|e| {
        wrong(match e.kind() {
            io::ErrorKind::NotFound => format!("There is no {NAME} in {}", folder.display()),
            _ => format!("{} can't be opened: {e}", path.display()),
        })
    })?;
    let [name, version, protocol] = resource(
        &path,
        ["InternalName", "ProductVersion", "TessalithHeadless"],
    );
    check(name.as_deref(), version.as_deref(), protocol.as_deref())
        .map_err(|why| wrong(format!("{} {why}", path.display())))?;
    Ok(Program { path, held })
}

/// Opens it so that others can read and start it, and nothing else.
fn hold(path: &Path) -> io::Result<File> {
    let mut open = File::options();
    open.read(true).share_mode(FILE_SHARE_READ).open(path)
}

/// The three texts of the version resource, compared as they are: `3.7.0-dev` is another version.
fn check(name: Option<&str>, version: Option<&str>, protocol: Option<&str>) -> Result<(), String> {
    match name {
        None => return Err("has no version information".into()),
        Some("tessalith") => {}
        Some(other) => return Err(format!("is another program ({other})")),
    }
    match version {
        Some(VERSION) => {}
        other => {
            let other = other.unwrap_or("unknown");
            return Err(format!("is version {other}, and this sdc.exe is {VERSION}"));
        }
    }
    match protocol {
        None => Err("can't run a command without a window".into()),
        Some(p) if p == PROTOCOL.to_string() => Ok(()),
        Some(p) => Err(format!("has protocol {p}, and this sdc.exe has {PROTOCOL}")),
    }
}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

/// The texts `names` of the version resource in the block `winres::embed` writes; `None` for one that is not there.
fn resource<const N: usize>(path: &Path, names: [&str; N]) -> [Option<String>; N] {
    let file = wide(path.as_os_str());
    let mut unused = 0;
    // SAFETY: `file` ends with its zero, and `unused` is a live u32.
    let size =
        unsafe { GetFileVersionInfoSizeExW(FILE_VER_GET_NEUTRAL, file.as_ptr(), &mut unused) };
    // The structures in it are aligned to 32 bits.
    let mut block = vec![0u32; (size as usize).div_ceil(4)];
    let to = block.as_mut_ptr().cast();
    // SAFETY: `file` ends with its zero, and `to` has room for `size` bytes.
    let read = size > 0
        && unsafe { GetFileVersionInfoExW(FILE_VER_GET_NEUTRAL, file.as_ptr(), 0, size, to) } != 0;
    // SAFETY: any two u16 are a valid view of a u32.
    let (_, units, _) = unsafe { block.align_to::<u16>() };
    names.map(|name| {
        let key = wide(OsStr::new(&format!(r"\StringFileInfo\040904B0\{name}")));
        let (mut at, mut len) = (std::ptr::null_mut(), 0);
        // SAFETY: `block` holds what `GetFileVersionInfoExW` read, `key` ends with its zero, and the other two are live.
        let found = read
            && unsafe { VerQueryValueW(block.as_ptr().cast(), key.as_ptr(), &mut at, &mut len) }
                != 0;
        // The place and the length come from the file, so they are taken as an offset into `units`, which checks both.
        let from = (at as usize).checked_sub(units.as_ptr() as usize)? / 2;
        let text = units.get(from..).filter(|_| found)?.iter().copied();
        let text: Vec<u16> = text.take(len as usize).take_while(|c| *c != 0).collect();
        String::from_utf16(&text).ok()
    })
}

/// Ends the processes in it when its handle closes, also when `sdc` is killed.
struct Job(OwnedHandle);

impl Job {
    fn new() -> io::Result<Job> {
        // SAFETY: both may be null. The handle is then not inherited, and the job has no name another program could open.
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the handle is new and has no other owner.
        let job = Job(unsafe { OwnedHandle::from_raw_handle(job) });
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the handle is a live job, and `limits` is the structure this class takes, with its size.
        let set = unsafe {
            SetInformationJobObject(
                job.0.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
        };
        match set {
            0 => Err(io::Error::last_os_error()),
            _ => Ok(job),
        }
    }

    fn take(&self, child: &Child) -> io::Result<()> {
        // SAFETY: both handles are live while they are borrowed.
        match unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), child.as_raw_handle()) } {
            0 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }
}

/// A child that does not outlive this.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        // Nothing is done to one that has been waited for.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Running {
    /// Its exit code; `None` when it has not ended by `until`.
    fn ended(&mut self, until: Instant) -> Option<i32> {
        loop {
            match self.0.try_wait() {
                Ok(Some(status)) => return status.code(),
                Ok(None) if Instant::now() < until => std::thread::sleep(POLL),
                Ok(None) | Err(_) => return None,
            }
        }
    }
}

/// Starts `command` with pipes and without a window. `join` puts it in the job; when that fails the child is ended.
fn start(
    mut command: std::process::Command,
    join: impl FnOnce(&Child) -> io::Result<()>,
) -> Result<Running, HiddenError> {
    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let child = command.creation_flags(CREATE_NO_WINDOW).spawn();
    let child = child.map_err(|e| HiddenError(format!("can't be started: {e}")))?;
    let running = Running(child);
    join(&running.0).map_err(|e| HiddenError(format!("can't be put in a job: {e}")))?;
    Ok(running)
}

/// Runs `command` with `program` and gives its result once the program has ended as it should. `on` gets every message
/// before the result. A set `cancel` is passed on once; the result then says what became of the command.
pub fn run(
    program: Program,
    command: Command,
    cancel: &CancelToken,
    on: &mut dyn FnMut(FromProgram),
) -> Result<CommandResult, HiddenError> {
    let job = Job::new().map_err(|e| HiddenError(format!("needs a job, which failed: {e}")))?;
    let Program { path, held } = program;
    let mut exe = std::process::Command::new(path);
    exe.arg("--tessalith-headless");
    let mut child = start(exe, |child| job.take(child))?;
    let pipes = child.0.stdin.take().zip(child.0.stdout.take());
    let (stdin, stdout) = pipes.ok_or_else(|| HiddenError("has no pipes".into()))?;
    let ends = |until| child.ended(until);
    converse(
        stdin,
        stdout,
        command,
        cancel,
        LIMITS,
        || drop(held),
        ends,
        on,
    )
}

type Said = io::Result<FromProgram>;

/// The whole talk with a program that reads `to` and writes `from`. `greeted` is called once it has said its hello, and
/// `ended` gives its exit code, or `None` when it has none by then.
#[allow(
    clippy::too_many_arguments,
    reason = "the process and the tests' stand-in for one"
)]
fn converse(
    to: impl Write + Send + 'static,
    from: impl Read + Send + 'static,
    command: Command,
    cancel: &CancelToken,
    limits: Limits,
    greeted: impl FnOnce(),
    ended: impl FnOnce(Instant) -> Option<i32>,
    on: &mut dyn FnMut(FromProgram),
) -> Result<CommandResult, HiddenError> {
    let mut request = vec![];
    let protocol = PROTOCOL;
    write_frame(&mut request, &ToProgram::Request { protocol, command })
        .map_err(|e| HiddenError(format!("can't be sent the request: {e}")))?;
    let (say, frames) = channel();
    // Never joined, like the other: the end of the program ends both, and nothing waits for them.
    std::thread::spawn(move || listen(from, &say));
    let (running, over) = channel::<()>();
    let cancel = cancel.clone();
    let greeted = || {
        greeted();
        std::thread::spawn(move || control(to, &request, &cancel, &over));
    };
    let result = talk(&frames, limits, greeted, ended, on);
    // Until here stdin was open: its end is a cancel.
    drop(running);
    result
}

/// Reads all the program says at once, so that it never waits for a slow reader of `sdc`'s own output.
fn listen(from: impl Read, to: &Sender<Said>) {
    let mut from = BufReader::new(from);
    // The result can be a long line, so no line has a limit.
    while let Some(said) = read_frame(&mut from, None).transpose() {
        let last = said.is_err();
        if to.send(said).is_err() || last {
            return;
        }
    }
}

/// Writes the request, then one cancel when the token is set, and keeps `to` open until `over` is closed. The program may
/// have ended by then or may not read: its missing result says so.
fn control(mut to: impl Write, request: &[u8], cancel: &CancelToken, over: &Receiver<()>) {
    let _ = to.write_all(request).and_then(|()| to.flush());
    while over.recv_timeout(POLL) == Err(RecvTimeoutError::Timeout) {
        if cancel.is_cancelled() {
            let _ = write_frame(&mut to, &ToProgram::Cancel);
            let _ = over.recv();
            return;
        }
    }
}

/// The rules of the messages: a hello first, then anything but a hello, then one result as the last, and the exit code of
/// the result.
fn talk(
    frames: &Receiver<Said>,
    limits: Limits,
    greeted: impl FnOnce(),
    ended: impl FnOnce(Instant) -> Option<i32>,
    on: &mut dyn FnMut(FromProgram),
) -> Result<CommandResult, HiddenError> {
    let fail = |why: String| Err(HiddenError(why));
    match frames.recv_timeout(limits.hello) {
        Ok(Ok(FromProgram::Hello { protocol, version })) => {
            if (protocol, version.as_str()) != (PROTOCOL, VERSION) {
                return fail(format!(
                    "says it is version {version} with protocol {protocol}, and this sdc.exe is {VERSION} with {PROTOCOL}"
                ));
            }
        }
        Ok(Ok(_)) => return fail("did not say hello first".into()),
        Ok(Err(e)) => return fail(format!("can't be understood: {e}")),
        Err(RecvTimeoutError::Timeout) => {
            return fail(format!(
                "did not answer within {} s",
                limits.hello.as_secs()
            ))
        }
        Err(RecvTimeoutError::Disconnected) => return fail("ended before it said hello".into()),
    }
    greeted();
    let result = loop {
        match frames.recv() {
            Ok(Ok(FromProgram::Result(result))) => break *result,
            Ok(Ok(FromProgram::Hello { .. })) => return fail("said hello twice".into()),
            Ok(Ok(said)) => on(said),
            Ok(Err(e)) => return fail(format!("can't be understood: {e}")),
            Err(_) => {
                let code = ended(Instant::now() + limits.end);
                let code = code.map_or(String::new(), |code| format!(" (exit code {code})"));
                return fail(format!("ended without a result{code}"));
            }
        }
    };
    let until = Instant::now() + limits.end;
    let late = || {
        fail(format!(
            "gave a result and did not end within {} s, so it was ended",
            limits.end.as_secs()
        ))
    };
    match frames.recv_timeout(limits.end) {
        Err(RecvTimeoutError::Disconnected) => {}
        Err(RecvTimeoutError::Timeout) => return late(),
        Ok(_) => return fail("said more after its result".into()),
    }
    match ended(until) {
        None => late(),
        Some(code) if code != result.exit_code() => fail(format!(
            "ended with exit code {code}, and its result says {}",
            result.exit_code()
        )),
        Some(_) => Ok(result),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use engine::command_wire::RunPhase;
    use std::io::{BufRead, PipeReader, PipeWriter};
    use std::os::windows::io::{AsHandle, RawHandle};
    use std::sync::Arc;
    use windows_sys::Win32::Foundation::{GetHandleInformation, HANDLE_FLAG_INHERIT};

    /// For a wait that must not end by itself, on a busy machine too.
    const LONG: Duration = Duration::from_secs(600);
    /// For one that must.
    const SHORT: Duration = Duration::from_millis(50);

    fn system(name: &str) -> PathBuf {
        let windows = std::env::var_os("SystemRoot").unwrap();
        Path::new(&windows).join("System32").join(name)
    }

    /// A child that reads nothing and runs for a minute if it is let.
    fn minute() -> std::process::Command {
        let mut c = std::process::Command::new(system("ping.exe"));
        c.args(["-n", "60", "127.0.0.1"]);
        c
    }

    fn hello(protocol: u32, version: &str) -> FromProgram {
        let version = version.into();
        FromProgram::Hello { protocol, version }
    }

    pub fn progress(done: usize) -> FromProgram {
        FromProgram::Progress {
            phase: RunPhase::Converting,
            done,
            total: 0,
        }
    }

    /// Exit code 3.
    fn result() -> FromProgram {
        FromProgram::Result(Box::new(CommandResult::NoCommand("why".into())))
    }

    /// What a program says, whether it then closes stdout, and its exit code, `None` when it does not end.
    pub struct Story {
        pub says: Vec<Said>,
        pub closes: bool,
        pub code: Option<i32>,
        pub why: String,
    }

    /// One that says hello and `then`, and ends with `code`.
    pub fn good(then: Vec<FromProgram>, code: i32) -> Story {
        let hello = [hello(PROTOCOL, VERSION)].into_iter();
        Story {
            says: hello.chain(then).map(Ok).collect(),
            closes: true,
            code: Some(code),
            why: String::new(),
        }
    }

    /// Each breaks one rule; `why` is what is said of it. `more` stands before each result.
    pub fn broken(more: impl Fn() -> FromProgram) -> Vec<Story> {
        let story = |says: Vec<Said>, code: Option<i32>, why: &str| Story {
            says,
            closes: true,
            code,
            why: why.into(),
        };
        let other = |version: &str, protocol: u32| {
            format!(
                "says it is version {version} with protocol {protocol}, and this sdc.exe is {VERSION} with {PROTOCOL}"
            )
        };
        let open = |s: Story| Story { closes: false, ..s };
        let cut = || {
            let mut line = vec![];
            write_frame(&mut line, &result()).unwrap();
            line.pop();
            read_frame::<FromProgram>(&mut &line[..], None).map(|_| result())
        };
        let hi = || Ok(hello(PROTOCOL, VERSION));
        let done = |then: Vec<Said>| {
            let mut all = vec![hi(), Ok(more()), Ok(result())];
            all.extend(then);
            all
        };
        vec![
            story(vec![], Some(0), "ended before it said hello"),
            open(story(vec![], None, "did not answer within 0 s")),
            story(
                vec![cut()],
                Some(3),
                "can't be understood: a message is cut off",
            ),
            story(vec![Ok(result())], Some(3), "did not say hello first"),
            story(
                vec![Ok(hello(PROTOCOL + 1, VERSION)), Ok(result())],
                Some(3),
                &other(VERSION, PROTOCOL + 1),
            ),
            story(
                vec![Ok(hello(PROTOCOL, "3.6.0")), Ok(result())],
                Some(3),
                &other("3.6.0", PROTOCOL),
            ),
            story(vec![hi(), Ok(more()), hi()], Some(3), "said hello twice"),
            story(
                vec![hi(), Ok(more())],
                Some(101),
                "ended without a result (exit code 101)",
            ),
            story(vec![hi(), Ok(more())], None, "ended without a result"),
            story(
                vec![hi(), Ok(more()), cut()],
                Some(3),
                "can't be understood: a message is cut off",
            ),
            story(
                done(vec![Ok(result())]),
                Some(3),
                "said more after its result",
            ),
            story(
                done(vec![Ok(more())]),
                Some(3),
                "said more after its result",
            ),
            story(done(vec![cut()]), Some(3), "said more after its result"),
            open(story(
                done(vec![]),
                Some(3),
                "gave a result and did not end within 0 s, so it was ended",
            )),
            story(
                done(vec![]),
                None,
                "gave a result and did not end within 600 s, so it was ended",
            ),
            story(
                done(vec![]),
                Some(0),
                "ended with exit code 0, and its result says 3",
            ),
        ]
    }

    /// `talk` with a program that says `s`; `ended` is called when it is asked for its exit code.
    pub fn tell(
        s: Story,
        ended: impl FnOnce(),
        on: &mut dyn FnMut(FromProgram),
    ) -> Result<CommandResult, HiddenError> {
        let (say, frames) = channel();
        s.says.into_iter().for_each(|m| say.send(m).unwrap());
        let open = (!s.closes).then_some(say);
        let wait = if open.is_some() { SHORT } else { LONG };
        let limits = Limits {
            hello: wait,
            end: wait,
        };
        let code = |_| {
            ended();
            s.code
        };
        talk(&frames, limits, || {}, code, on)
    }

    /// Each rule of the messages has a program that breaks it alone. Catches a result that is given although the program
    /// didn't end as it should.
    #[test]
    fn a_program_that_breaks_a_rule_has_no_result() {
        for s in broken(|| progress(1)) {
            let why = format!("tessalith.exe {}", s.why);
            let got = tell(s, || {}, &mut |_| {}).expect_err(&why);
            assert_eq!(got.to_string(), why);
        }
        let mut heard = vec![];
        let story = good(vec![progress(1), progress(2), result()], 3);
        let got = tell(story, || {}, &mut |m| heard.push(m)).unwrap();
        assert_eq!(FromProgram::Result(Box::new(got)), result());
        assert_eq!(heard, [progress(1), progress(2)]);
    }

    /// Says by its `Arc` whether it is still open.
    struct Watched(
        PipeWriter,
        #[expect(dead_code, reason = "its count is read")] Arc<()>,
    );

    impl Write for Watched {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.0.write(b)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }

    /// The other end of the two pipes, as the program holds it.
    fn stand_in(
        play: impl FnOnce(BufReader<PipeReader>, PipeWriter) + Send + 'static,
    ) -> (PipeWriter, PipeReader, std::thread::JoinHandle<()>) {
        let (stdin, to) = io::pipe().unwrap();
        let (from, stdout) = io::pipe().unwrap();
        let program = std::thread::spawn(move || play(BufReader::new(stdin), stdout));
        (to, from, program)
    }

    /// The program writes far more than a pipe holds before it reads the cancel. Catches a cancel that is written by the
    /// thread that reads, two cancels, and stdin closed before the end, which would be a second one.
    #[test]
    fn a_cancel_gets_through_a_burst_of_messages() {
        const MANY: usize = 50_000;
        let (hung_up, may_end) = channel();
        let (to, from, program) = stand_in(move |mut stdin, mut stdout| {
            write_frame(&mut stdout, &hello(PROTOCOL, VERSION)).unwrap();
            let asked: Option<ToProgram> = read_frame(&mut stdin, None).unwrap();
            assert!(matches!(
                asked,
                Some(ToProgram::Request {
                    protocol: PROTOCOL,
                    ..
                })
            ));
            for n in 0..MANY {
                write_frame(&mut stdout, &progress(n)).unwrap();
            }
            let said: Option<ToProgram> = read_frame(&mut stdin, None).unwrap();
            assert_eq!(said, Some(ToProgram::Cancel));
            write_frame(&mut stdout, &result()).unwrap();
            drop(stdout);
            hung_up.send(()).unwrap();
            // The end of stdin, and no byte before it.
            assert_eq!(stdin.fill_buf().unwrap(), b"");
        });
        let (cancel, mut heard, open) = (CancelToken::default(), 0, Arc::new(()));
        let to = Watched(to, open.clone());
        let limits = Limits {
            hello: LONG,
            end: LONG,
        };
        let ended = |_| {
            may_end.recv().unwrap();
            assert_eq!(Arc::strong_count(&open), 2, "stdin is still open");
            Some(3)
        };
        let got = converse(
            to,
            from,
            export(),
            &cancel,
            limits,
            || {},
            ended,
            &mut |said| {
                assert_eq!(said, progress(heard));
                heard += 1;
                cancel.cancel();
            },
        );
        assert_eq!(got.unwrap().exit_code(), 3);
        assert_eq!(heard, MANY);
        program.join().unwrap();
    }

    fn export() -> Command {
        Command::Export(engine::command_wire::ExportRequest {
            folder: "p".into(),
            out: None,
            dry_run: false,
            accept_questions: false,
            overwrite_foreign: false,
        })
    }

    /// Catches a request that goes to a program that didn't say who it is.
    #[test]
    fn nothing_is_asked_before_the_hello() {
        let (to, from, program) = stand_in(|mut stdin, mut stdout| {
            write_frame(&mut stdout, &hello(PROTOCOL + 1, VERSION)).unwrap();
            assert_eq!(stdin.fill_buf().unwrap(), b"");
        });
        let limits = Limits {
            hello: LONG,
            end: LONG,
        };
        let cancel = CancelToken::default();
        let greeted = || panic!("greeted");
        let got = converse(
            to,
            from,
            export(),
            &cancel,
            limits,
            greeted,
            |_| None,
            &mut |_| {},
        );
        assert!(got.is_err());
        program.join().unwrap();
    }

    /// Catches a comparison of the start of a version, of its numbers alone, and one that ignores case.
    #[test]
    fn another_version_a_suffix_another_name_and_no_protocol_are_refused() {
        let (now, next) = (PROTOCOL.to_string(), (PROTOCOL + 1).to_string());
        let zero = format!("0{now}");
        let own = (Some("tessalith"), Some(VERSION), Some(&*now));
        assert_eq!(check(own.0, own.1, own.2), Ok(()));
        let dev = format!("{VERSION}-dev");
        let is = |other: &str| format!("is version {other}, and this sdc.exe is {VERSION}");
        let has = |other: &str| format!("has protocol {other}, and this sdc.exe has {PROTOCOL}");
        for (name, version, protocol, why) in [
            (None, own.1, own.2, "has no version information".into()),
            (Some("sdc"), own.1, own.2, "is another program (sdc)".into()),
            (
                Some("Tessalith"),
                own.1,
                own.2,
                "is another program (Tessalith)".into(),
            ),
            (own.0, Some("3.6.0"), own.2, is("3.6.0")),
            (own.0, Some(&*dev), own.2, is(&dev)),
            (own.0, None, own.2, is("unknown")),
            (
                own.0,
                own.1,
                None,
                "can't run a command without a window".into(),
            ),
            (own.0, own.1, Some(&*next), has(&next)),
            (own.0, own.1, Some(&*zero), has(&zero)),
        ] {
            assert_eq!(check(name, version, protocol), Err(why));
        }
    }

    fn inherited(handle: RawHandle) -> bool {
        let mut flags = 0;
        // SAFETY: the caller holds the handle, and `flags` is a live u32.
        assert_ne!(unsafe { GetHandleInformation(handle, &mut flags) }, 0);
        flags & HANDLE_FLAG_INHERIT != 0
    }

    /// A job handle in the child would keep the job open when `sdc` is killed, and a pipe's end would keep the child from
    /// seeing the end of its stdin.
    #[test]
    fn the_child_gets_no_job_or_parent_pipe_handle() {
        let job = Job::new().unwrap();
        let running = start(minute(), |child| job.take(child)).unwrap();
        let (stdin, stdout) = (&running.0.stdin, &running.0.stdout);
        assert!(!inherited(job.0.as_raw_handle()));
        assert!(!inherited(stdin.as_ref().unwrap().as_raw_handle()));
        assert!(!inherited(stdout.as_ref().unwrap().as_raw_handle()));
        let held = hold(&system("ping.exe")).unwrap();
        assert!(!inherited(held.as_raw_handle()));
    }

    /// Whether the process has ended.
    fn gone(process: &OwnedHandle) -> bool {
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        // SAFETY: the handle is live.
        unsafe { WaitForSingleObject(process.as_raw_handle(), 0) == WAIT_OBJECT_0 }
    }

    /// The failure is Windows' own, for a handle that is no job. Catches a child that is left behind.
    #[test]
    fn a_child_that_cannot_join_the_job_is_ended() {
        let since = Instant::now();
        let no_job = Job(File::open(system("ping.exe")).unwrap().into());
        let mut process = None;
        let got = start(minute(), |child| {
            process = Some(child.as_handle().try_clone_to_owned()?);
            no_job.take(child)
        });
        let said = got.err().unwrap().to_string();
        assert!(said.contains("can't be put in a job: "), "{said}");
        assert!(gone(&process.unwrap()));
        assert!(since.elapsed() < Duration::from_secs(45), "not by itself");
    }

    /// Catches a job without its limit: a killed `sdc` would leave the program running.
    #[test]
    fn the_end_of_the_job_ends_the_child() {
        let since = Instant::now();
        let job = Job::new().unwrap();
        let mut running = start(minute(), |child| job.take(child)).unwrap();
        assert_eq!(running.ended(Instant::now() + SHORT), None);
        drop(job);
        assert!(running.ended(since + Duration::from_secs(45)).is_some());
    }

    /// Between the look and the start nobody can put another file there, and the start itself is not in its way.
    #[test]
    fn a_held_program_can_be_started_and_not_replaced() {
        let d = tempfile::tempdir().unwrap();
        let exe = d.path().join("a.exe");
        std::fs::copy(system("ping.exe"), &exe).unwrap();
        let held = hold(&exe).unwrap();
        assert!(File::options().write(true).open(&exe).is_err());
        assert!(std::fs::rename(&exe, d.path().join("b.exe")).is_err());
        assert!(std::fs::remove_file(&exe).is_err());
        let mut running = start(std::process::Command::new(&exe), |_| Ok(())).unwrap();
        assert!(running.ended(Instant::now() + LONG).is_some());
        drop(held);
        std::fs::rename(&exe, d.path().join("b.exe")).unwrap();
    }
}
