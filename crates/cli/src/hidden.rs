//! Runs one command in the `tessalith.exe` beside `sdc.exe`, without a window (Note PX). It knows nothing of what a command
//! does: `find` the program, `run` a command with it, and get that command's result.
use crate::version_info::resource;
use engine::api::CancelToken;
use engine::command_wire::{
    read_frame, write_frame, Command, CommandResult, FromProgram, ToProgram, PROTOCOL,
};
use std::fmt;
use std::fs::File;
use std::io::{self, BufReader, PipeReader, PipeWriter, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
use windows_sys::Win32::System::Diagnostics::Debug::{
    GetThreadErrorMode, SetThreadErrorMode, SEM_FAILCRITICALERRORS, THREAD_ERROR_MODE,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
use HiddenError::Broken;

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

/// Why there is no result.
#[derive(Debug)]
pub enum HiddenError {
    /// The user cancelled before the program was asked for anything. Exit 1.
    Cancelled,
    /// Windows doesn't start the file. A usage error, as every fault `find` sees.
    Unusable(String),
    /// The program has no job or pipes, broke the rules of the messages or had to be ended. Exit 3.
    Broken(String),
}

impl fmt::Display for HiddenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HiddenError::Cancelled => f.write_str("The command was cancelled before it began"),
            HiddenError::Unusable(why) => f.write_str(why),
            HiddenError::Broken(why) => write!(f, "{NAME} {why}"),
        }
    }
}

/// The program in the folder of `sdc.exe`, checked and not started. No other place is looked at: an older one would open a
/// window, and another program would be asked to run. `Err`: what is wrong with it, a usage error.
pub fn find() -> Result<Program, String> {
    let sdc = std::env::current_exe();
    let sdc = sdc.map_err(|e| format!("The folder of sdc.exe can't be told: {e}"))?;
    find_in(sdc.parent().unwrap_or(&sdc))
}

/// What is wrong with the program, and which one is needed.
fn wrong(why: String) -> String {
    format!("{why}. sdc runs this command with the {NAME} in its own folder, and both must come from the same release")
}

fn find_in(folder: &Path) -> Result<Program, String> {
    let path = folder.join(NAME);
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

/// Until dropped, a file Windows can't start is an error for this thread and no dialog, which would hold the command
/// until a click.
struct NoDialog(THREAD_ERROR_MODE);

impl NoDialog {
    fn new() -> NoDialog {
        // SAFETY: it only reads this thread's mode.
        let before = unsafe { GetThreadErrorMode() };
        // SAFETY: the old mode is not asked for, so the null pointer is allowed.
        unsafe { SetThreadErrorMode(before | SEM_FAILCRITICALERRORS, std::ptr::null_mut()) };
        NoDialog(before)
    }
}

impl Drop for NoDialog {
    fn drop(&mut self) {
        // SAFETY: as in `new`.
        unsafe { SetThreadErrorMode(self.0, std::ptr::null_mut()) };
    }
}

/// Starts `command` without a window, and gives the ends of its stdin and stdout. `join` puts it in the job; when that
/// fails the child is ended.
fn start(
    command: std::process::Command,
    join: impl FnOnce(&Child) -> io::Result<()>,
) -> Result<(Running, (PipeWriter, PipeReader)), HiddenError> {
    start_with(command, std::process::Command::spawn, join)
}

fn start_with(
    mut command: std::process::Command,
    spawn: impl FnOnce(&mut std::process::Command) -> io::Result<Child>,
    join: impl FnOnce(&Child) -> io::Result<()>,
) -> Result<(Running, (PipeWriter, PipeReader)), HiddenError> {
    // Made here and not by `spawn`, whose error is then one of the program's file.
    let pipe = || io::pipe().map_err(|e| Broken(format!("needs a pipe, which failed: {e}")));
    let ((stdin, to), (from, stdout)) = (pipe()?, pipe()?);
    command.stdin(stdin).stdout(stdout);
    let child = {
        let _quiet = NoDialog::new();
        spawn(command.creation_flags(CREATE_NO_WINDOW))
    };
    let child = child.map_err(|e| {
        let path = Path::new(command.get_program()).display();
        HiddenError::Unusable(wrong(format!("{path} can't be started: {e}")))
    })?;
    let running = Running(child);
    join(&running.0).map_err(|e| Broken(format!("can't be put in a job: {e}")))?;
    // `command` ends here, and with it `sdc`'s copies of the program's own ends.
    Ok((running, (to, from)))
}

/// Runs `command` with `program` and gives its result once the program has ended as it should. `on` gets every message
/// before the result. A set `cancel` is passed on once, and the result then says what became of the command; before the
/// program has the command it is ended instead.
pub fn run(
    program: Program,
    command: Command,
    cancel: &CancelToken,
    on: &mut dyn FnMut(FromProgram),
) -> Result<CommandResult, HiddenError> {
    let job = Job::new().map_err(|e| Broken(format!("needs a job, which failed: {e}")))?;
    let Program { path, held } = program;
    let mut exe = std::process::Command::new(path);
    exe.arg("--tessalith-headless");
    let (mut child, pipes) = start(exe, |child| job.take(child))?;
    let ends = move |until| child.ended(until);
    converse(pipes, command, cancel, LIMITS, || drop(held), ends, on)
}

type Said = io::Result<FromProgram>;

/// What the thread that keeps the rules is told by the two that hold the pipes.
enum Heard {
    /// With when it was read.
    Said(Said, Instant),
    /// The program closed its stdout, or said what can't be read.
    End,
    /// The token was set before the first byte of the request, so none was written.
    NotAsked,
    /// The request, or the cancel, could not be written.
    NotSent {
        cancel: bool,
        why: io::Error,
        at: Instant,
    },
}

/// The whole talk with a program that reads `to` and writes `from`. `greeted` is called once it has said its hello, and
/// `ended` gives its exit code, or `None` when it has none by then. The program ends when `ended` is dropped: a thread
/// of its own keeps the rules, so that no deadline waits for `on`, which prints.
fn converse(
    (to, from): (impl Write + Send + 'static, impl Read + Send + 'static),
    command: Command,
    cancel: &CancelToken,
    limits: Limits,
    greeted: impl FnOnce() + Send + 'static,
    ended: impl FnOnce(Instant) -> Option<i32> + Send + 'static,
    on: &mut dyn FnMut(FromProgram),
) -> Result<CommandResult, HiddenError> {
    let mut request = vec![];
    let protocol = PROTOCOL;
    write_frame(&mut request, &ToProgram::Request { protocol, command })
        .map_err(|e| Broken(format!("can't be sent the request: {e}")))?;
    let (say, heard) = channel();
    let told = say.clone();
    // Never joined, like the one of `control`: the end of the program ends both, and nothing waits for them.
    std::thread::spawn(move || listen(from, &say));
    let (pass, passed) = channel();
    let cancel = cancel.clone();
    let talk = std::thread::spawn(move || {
        let (running, over) = channel::<()>();
        let pressed = cancel.clone();
        let greeted = || {
            greeted();
            std::thread::spawn(move || control(to, &request, &pressed, &over, &told));
        };
        let result = talk(&heard, &cancel, limits, greeted, ended, &pass);
        // Until here stdin was open: its end is a cancel.
        drop(running);
        result
    });
    passed.iter().for_each(on);
    let panicked = |panic| std::panic::resume_unwind(panic);
    talk.join().unwrap_or_else(panicked)
}

/// Reads all the program says at once, so that it never waits for a slow reader of `sdc`'s own output.
fn listen(from: impl Read, to: &Sender<Heard>) {
    let mut from = BufReader::new(from);
    // The result can be a long line, so no line has a limit.
    while let Some(said) = read_frame(&mut from, None).transpose() {
        let last = said.is_err();
        if to.send(Heard::Said(said, Instant::now())).is_err() || last {
            break;
        }
    }
    let _ = to.send(Heard::End);
}

/// Writes the request, then one cancel when the token is set, and keeps `to` open until `over` is closed. With the token
/// set before it writes nothing. A failed write closes `to`, because the program could wait for the rest of the line. Both
/// are `told`.
fn control(
    mut to: impl Write,
    request: &[u8],
    cancel: &CancelToken,
    over: &Receiver<()>,
    told: &Sender<Heard>,
) {
    let not_sent = |to, cancel, why| {
        let at = Instant::now();
        // Told first: the program can end as soon as `to` closes, and its end must not come before this.
        let _ = told.send(Heard::NotSent { cancel, why, at });
        drop(to);
    };
    if cancel.is_cancelled() {
        let _ = told.send(Heard::NotAsked);
        return;
    }
    if let Err(why) = to.write_all(request).and_then(|()| to.flush()) {
        return not_sent(to, false, why);
    }
    // Before the first wait: a cancel that came with the request is sent, however fast the program is.
    while !cancel.is_cancelled() {
        if over.recv_timeout(POLL) != Err(RecvTimeoutError::Timeout) {
            return;
        }
    }
    if let Err(why) = write_frame(&mut to, &ToProgram::Cancel) {
        return not_sent(to, true, why);
    }
    let _ = over.recv();
}

/// The rules of the messages: a hello first, then anything but a hello, then one result as the last, and the exit code of
/// the result.
fn talk(
    heard: &Receiver<Heard>,
    cancel: &CancelToken,
    limits: Limits,
    greeted: impl FnOnce(),
    ended: impl FnOnce(Instant) -> Option<i32>,
    pass: &Sender<FromProgram>,
) -> Result<CommandResult, HiddenError> {
    let fail = |why: String| Err(Broken(why));
    let left = |by: Instant| by.saturating_duration_since(Instant::now());
    let hello_by = Instant::now() + limits.hello;
    let first = loop {
        if cancel.is_cancelled() {
            return Err(HiddenError::Cancelled);
        }
        let left = left(hello_by);
        match heard.recv_timeout(left.min(POLL)) {
            Ok(first) => break first,
            Err(_) if !left.is_zero() => {}
            Err(_) => {
                return fail(format!(
                    "did not answer within {} s",
                    limits.hello.as_secs()
                ))
            }
        }
    };
    match first {
        Heard::Said(Ok(FromProgram::Hello { protocol, version }), _) => {
            if (protocol, version.as_str()) != (PROTOCOL, VERSION) {
                return fail(format!(
                    "says it is version {version} with protocol {protocol}, and this sdc.exe is {VERSION} with {PROTOCOL}"
                ));
            }
        }
        Heard::Said(Err(e), _) => return fail(format!("can't be understood: {e}")),
        Heard::End => return fail("ended before it said hello".into()),
        _ => return fail("did not say hello first".into()),
    }
    greeted();
    // When a cancel can't be written the program is most likely ending with its result, so it gets the time for that. It
    // stays the last moment for all that follows.
    let mut unsent: Option<(Instant, io::Error)> = None;
    let (result, until) = loop {
        let by = unsent.as_ref().map(|(by, _)| *by);
        let within = |until: Instant| by.map_or(until, |by| by.min(until));
        let next = match heard.recv_timeout(by.map_or(Duration::MAX, left)) {
            // It was read too late, however many messages waited before it.
            Ok(Heard::Said(_, at)) if by.is_some_and(|by| at > by) => {
                Err(RecvTimeoutError::Timeout)
            }
            next => next,
        };
        match next {
            Ok(Heard::Said(Ok(FromProgram::Result(result)), at)) => {
                break (*result, within(at + limits.end))
            }
            Ok(Heard::Said(Ok(FromProgram::Hello { .. }), _)) => {
                return fail("said hello twice".into())
            }
            Ok(Heard::Said(Ok(said), _)) => {
                let _ = pass.send(said);
            }
            Ok(Heard::Said(Err(e), _)) => return fail(format!("can't be understood: {e}")),
            Ok(Heard::NotAsked) => return Err(HiddenError::Cancelled),
            Ok(Heard::NotSent {
                cancel: false, why, ..
            }) => return fail(format!("can't be sent the request: {why}")),
            Ok(Heard::NotSent { why, at, .. }) => unsent = Some((at + limits.end, why)),
            Err(RecvTimeoutError::Timeout) => {
                let why = unsent.map_or(String::new(), |(_, why)| why.to_string());
                return fail(format!("can't be sent the cancel: {why}"));
            }
            Ok(Heard::End) | Err(RecvTimeoutError::Disconnected) => {
                let code = ended(within(Instant::now() + limits.end));
                let code = code.map_or(String::new(), |code| format!(" (exit code {code})"));
                return fail(format!("ended without a result{code}"));
            }
        }
    };
    let late = || {
        fail(format!(
            "gave a result and did not end within {} s, so it was ended",
            limits.end.as_secs()
        ))
    };
    loop {
        match heard.recv_timeout(left(until)) {
            Ok(Heard::End) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => return late(),
            Ok(Heard::Said(..)) => return fail("said more after its result".into()),
            // It has done its work and reads no more.
            Ok(Heard::NotSent { .. } | Heard::NotAsked) => {}
        }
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
    use std::io::BufRead;
    use std::os::windows::io::{AsHandle, RawHandle};
    use std::sync::Arc;
    use windows_sys::Win32::Foundation::{GetHandleInformation, HANDLE_FLAG_INHERIT};
    use windows_sys::Win32::System::Diagnostics::Debug::SEM_NOOPENFILEERRORBOX;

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
        ended: impl FnOnce() + Send + 'static,
        on: &mut dyn FnMut(FromProgram),
    ) -> Result<CommandResult, HiddenError> {
        let (say, heard) = channel();
        for said in s.says {
            say.send(Heard::Said(said, Instant::now())).unwrap();
        }
        // The sender lives until the end, as that of `control` does.
        if s.closes {
            say.send(Heard::End).unwrap();
        }
        let wait = if s.closes { LONG } else { SHORT };
        let limits = Limits {
            hello: wait,
            end: wait,
        };
        let code = move |_| {
            ended();
            s.code
        };
        let (pass, passed) = channel();
        let talk = std::thread::spawn(move || {
            let token = CancelToken::default();
            talk(&heard, &token, limits, || {}, code, &pass)
        });
        loop {
            match passed.recv_timeout(WATCH) {
                Ok(said) => on(said),
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => panic!("the talk hangs"),
            }
        }
        talk.join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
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
    struct Watched {
        to: PipeWriter,
        _open: Arc<()>,
    }

    impl Write for Watched {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.to.write(b)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.to.flush()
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

    /// Ends a test whose talk would never end. Its threads stay behind until the tests' process ends.
    const WATCH: Duration = Duration::from_secs(60);

    fn watched(talk: impl FnOnce() + Send + 'static) {
        let (say, over) = channel();
        let talk = std::thread::spawn(move || {
            talk();
            say.send(()).unwrap();
        });
        match over.recv_timeout(WATCH) {
            Ok(()) => {}
            Err(RecvTimeoutError::Timeout) => panic!("the talk hangs"),
            Err(RecvTimeoutError::Disconnected) => {
                std::panic::resume_unwind(talk.join().unwrap_err())
            }
        }
    }

    /// The program writes far more than a pipe holds before it reads the cancel, and nothing is printed until it has read
    /// it. Catches a cancel or a message that waits for the output, two cancels, and stdin closed before the end, which
    /// would be a second one.
    #[test]
    fn a_cancel_gets_through_a_burst_of_messages() {
        watched(cancel_in_a_burst);
    }

    fn cancel_in_a_burst() {
        const MANY: usize = 50_000;
        let (hung_up, may_end) = channel();
        let (has_read, was_read) = channel();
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
            has_read.send(()).unwrap();
            write_frame(&mut stdout, &result()).unwrap();
            drop(stdout);
            hung_up.send(()).unwrap();
            // The end of stdin, and no byte before it.
            assert_eq!(stdin.fill_buf().unwrap(), b"");
        });
        let (cancel, mut heard, open) = (CancelToken::default(), 0, Arc::new(()));
        let to = Watched {
            to,
            _open: open.clone(),
        };
        let limits = Limits {
            hello: LONG,
            end: LONG,
        };
        let ended = move |_| {
            may_end.recv().unwrap();
            assert_eq!(Arc::strong_count(&open), 2, "stdin is still open");
            Some(3)
        };
        let got = converse(
            (to, from),
            export(),
            &cancel,
            limits,
            || {},
            ended,
            &mut |said| {
                assert_eq!(said, progress(heard));
                heard += 1;
                if !cancel.is_cancelled() {
                    cancel.cancel();
                    let read = was_read.recv_timeout(WATCH / 2);
                    read.expect("the cancel waits for the output");
                }
            },
        );
        assert_eq!(got.unwrap().exit_code(), 3);
        assert_eq!(heard, MANY);
        program.join().unwrap();
    }

    /// `converse` with the program `play`, whose exit code is `code`. The channel `play` gets is closed when a real program
    /// would have been ended.
    fn act<W: Write + Send + 'static>(
        play: impl FnOnce(BufReader<PipeReader>, PipeWriter, Receiver<()>) + Send + 'static,
        writer: impl FnOnce(PipeWriter) -> W,
        cancel: &CancelToken,
        (end, code): (Duration, Option<i32>),
        on: &mut dyn FnMut(FromProgram),
    ) -> Result<CommandResult, String> {
        let (life, alive) = channel();
        let (to, from, program) = stand_in(move |stdin, stdout| play(stdin, stdout, alive));
        let ended = move |_| {
            let _until_here = &life;
            code
        };
        let limits = Limits { hello: LONG, end };
        let pipes = (writer(to), from);
        let got = converse(pipes, export(), cancel, limits, || {}, ended, on);
        program.join().unwrap();
        got.map_err(|e| e.to_string())
    }

    /// Reads the request, and gives an error for one that is cut off.
    fn request(stdin: &mut BufReader<PipeReader>) -> io::Result<Option<ToProgram>> {
        read_frame(stdin, None)
    }

    const CANCELLED: &str = "The command was cancelled before it began";

    /// Catches a wait for the hello that doesn't look at the token: 30 s, and then an error.
    #[test]
    fn a_cancel_ends_a_program_that_does_not_answer() {
        watched(|| {
            let cancel = CancelToken::default();
            cancel.cancel();
            let silent = |_, _, alive: Receiver<()>| assert!(alive.recv().is_err());
            let got = act(silent, |to| to, &cancel, (LONG, None), &mut |_| {});
            assert_eq!(got.unwrap_err(), CANCELLED);
        });
    }

    /// The cancel comes just before the hello. Catches a request that is sent all the same: a small export can be done
    /// before the cancel reaches it.
    #[test]
    fn nothing_is_asked_after_a_cancel() {
        watched(|| {
            let cancel = CancelToken::default();
            let pressed = cancel.clone();
            let play = move |mut stdin: BufReader<PipeReader>, mut stdout, _| {
                pressed.cancel();
                write_frame(&mut stdout, &hello(PROTOCOL, VERSION)).unwrap();
                assert_eq!(stdin.fill_buf().unwrap(), b"");
            };
            let got = act(play, |to| to, &cancel, (LONG, None), &mut |_| {});
            assert_eq!(got.unwrap_err(), CANCELLED);
        });
    }

    /// Nothing is printed until the program has been ended. Catches 10 s that begin when the output is printed.
    #[test]
    fn the_time_to_end_runs_while_the_output_is_stuck() {
        watched(|| {
            let (killed, was_killed) = channel::<()>();
            let play = move |mut stdin, mut stdout, alive: Receiver<()>| {
                write_frame(&mut stdout, &hello(PROTOCOL, VERSION)).unwrap();
                request(&mut stdin).unwrap();
                for said in [progress(0), result()] {
                    write_frame(&mut stdout, &said).unwrap();
                }
                assert!(alive.recv().is_err());
                drop(killed);
            };
            let mut stuck = |_| {
                let end = was_killed.recv_timeout(WATCH / 2);
                assert_eq!(end, Err(RecvTimeoutError::Disconnected), "it still runs");
            };
            let token = CancelToken::default();
            let got = act(play, |to| to, &token, (SHORT, None), &mut stuck);
            let why = "tessalith.exe gave a result and did not end within 0 s, so it was ended";
            assert_eq!(got.unwrap_err(), why);
        });
    }

    /// Fails for good at the first byte of `at`.
    struct Failing {
        to: PipeWriter,
        at: &'static [u8],
    }

    impl Write for Failing {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            match b.windows(self.at.len()).position(|w| w == self.at) {
                Some(0) => Err(io::Error::other("no")),
                Some(n) => self.to.write(&b[..n]),
                None => self.to.write(b),
            }
        }
        fn flush(&mut self) -> io::Result<()> {
            self.to.flush()
        }
    }

    /// The program waits for the rest of the line. Catches an error that is dropped, and a pipe that stays open.
    #[test]
    fn a_request_that_cannot_be_sent_ends_the_program() {
        watched(|| {
            let play = |mut stdin, mut stdout, alive: Receiver<()>| {
                write_frame(&mut stdout, &hello(PROTOCOL, VERSION)).unwrap();
                assert!(request(&mut stdin).is_err(), "cut off");
                assert!(alive.recv().is_err());
            };
            let writer = |to| Failing { to, at: b"folder" };
            let token = CancelToken::default();
            let got = act(play, writer, &token, (LONG, None), &mut |_| {});
            let why = "tessalith.exe can't be sent the request: no";
            assert_eq!(got.unwrap_err(), why);
        });
    }

    /// The end of its stdin tells the program the same. One that then gives its result was ending; one that doesn't is
    /// ended.
    #[test]
    fn a_cancel_that_cannot_be_sent_leaves_time_for_the_result() {
        for (end, code, want) in [
            (LONG, Some(3), Ok(())),
            (
                SHORT,
                None,
                Err("tessalith.exe can't be sent the cancel: no"),
            ),
        ] {
            watched(move || {
                let play =
                    move |mut stdin: BufReader<PipeReader>, mut stdout, alive: Receiver<()>| {
                        write_frame(&mut stdout, &hello(PROTOCOL, VERSION)).unwrap();
                        request(&mut stdin).unwrap();
                        write_frame(&mut stdout, &progress(0)).unwrap();
                        assert_eq!(stdin.fill_buf().unwrap(), b"");
                        match code {
                            Some(_) => write_frame(&mut stdout, &result()).unwrap(),
                            None => assert!(alive.recv().is_err()),
                        }
                    };
                let writer = |to| Failing {
                    to,
                    at: b"\"cancel",
                };
                let token = CancelToken::default();
                let got = act(play, writer, &token, (end, code), &mut |_| token.cancel());
                let want = want.map_err(String::from);
                assert_eq!(got.map(|r| assert_eq!(r.exit_code(), 3)), want);
            });
        }
    }

    /// Sets the token with the first byte.
    struct Pressing {
        to: PipeWriter,
        cancel: CancelToken,
    }

    impl Write for Pressing {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.cancel.cancel();
            self.to.write(b)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.to.flush()
        }
    }

    /// The cancel comes while the request is written, and the program ended with its result before the thread came to look
    /// at the token.
    #[test]
    fn a_cancel_follows_the_request_at_once() {
        let (running, over) = channel();
        drop(running);
        let (told, heard) = channel();
        let (mut from, to) = io::pipe().unwrap();
        let cancel = CancelToken::default();
        let to = Pressing {
            to,
            cancel: cancel.clone(),
        };
        control(to, b"the request\n", &cancel, &over, &told);
        let mut sent = String::new();
        from.read_to_string(&mut sent).unwrap();
        assert_eq!(sent, "the request\n\"cancel\"\n");
        assert!(heard.try_recv().is_err());
    }

    /// `talk` of a program that said hello and then `said`: how it ends, and until when its end was waited for.
    fn heard(
        said: Vec<Heard>,
        end: Duration,
    ) -> (Result<CommandResult, HiddenError>, Option<Instant>) {
        let (say, heard) = channel();
        let hello = Heard::Said(Ok(hello(PROTOCOL, VERSION)), Instant::now());
        for h in std::iter::once(hello).chain(said) {
            say.send(h).unwrap();
        }
        let limits = Limits { hello: LONG, end };
        let mut waits = None;
        let ended = |until| {
            waits = Some(until);
            Some(3)
        };
        let (pass, _passed) = channel();
        let cancel = CancelToken::default();
        let got = talk(&heard, &cancel, limits, || {}, ended, &pass);
        (got, waits)
    }

    /// Every message waits in the queue when the talk comes to it. Catches a time that is taken there, a result that counts
    /// though it was read behind the deadline, one that doesn't because it was looked at behind it, and a deadline that a
    /// later one moves.
    #[test]
    fn the_clock_runs_from_when_it_happened() {
        let now = Instant::now();
        let failed = |at| {
            let why = io::Error::other("no");
            Heard::NotSent {
                cancel: true,
                why,
                at,
            }
        };
        let says = |m, at| Heard::Said(Ok(m), at);
        let second = Duration::from_secs(1);

        let (got, until) = heard(vec![says(result(), now), Heard::End], LONG);
        assert_eq!((got.is_ok(), until), (true, Some(now + LONG)));

        let late = vec![failed(now), says(result(), now + second), Heard::End];
        let (got, until) = heard(late, LONG);
        assert_eq!((got.is_ok(), until), (true, Some(now + LONG)));

        let (got, until) = heard(vec![failed(now), Heard::End], LONG);
        assert_eq!((got.is_err(), until), (true, Some(now + LONG)));

        // No time at all: what was read by then counts.
        let in_time = vec![failed(now), says(result(), now), Heard::End];
        let (got, until) = heard(in_time, Duration::ZERO);
        assert_eq!((got.is_ok(), until), (true, Some(now)));
        for m in [progress(1), result()] {
            let late = vec![
                failed(now),
                says(m, now + second),
                says(result(), now + second),
                Heard::End,
            ];
            let (got, until) = heard(late, Duration::ZERO);
            let why = "tessalith.exe can't be sent the cancel: no";
            assert_eq!(got.unwrap_err().to_string(), why);
            assert_eq!(until, None);
        }
    }

    /// The cancel comes behind the last look at the token before the thread that writes is there. Catches a request that is
    /// sent under a set token, and a talk that waits for an answer to one that wasn't.
    #[test]
    fn a_cancel_before_the_first_byte_asks_nothing() {
        watched(|| {
            let (to, from, program) = stand_in(|mut stdin, mut stdout| {
                write_frame(&mut stdout, &hello(PROTOCOL, VERSION)).unwrap();
                assert_eq!(stdin.fill_buf().unwrap(), b"");
            });
            let cancel = CancelToken::default();
            let pressed = cancel.clone();
            let limits = Limits {
                hello: LONG,
                end: LONG,
            };
            let greeted = move || pressed.cancel();
            let ended = |_| None;
            let on = &mut |_| {};
            let got = converse((to, from), export(), &cancel, limits, greeted, ended, on);
            assert_eq!(got.unwrap_err().to_string(), CANCELLED);
            program.join().unwrap();
        });
    }

    /// The cancel can't be written, and the program closes its stdout later on without a result. Catches a wait for its end
    /// that counts anew from there.
    #[test]
    fn a_failed_cancel_leaves_one_deadline() {
        watched(|| {
            let (closes, closed) = channel();
            let (to, from, program) = stand_in(move |mut stdin, mut stdout| {
                write_frame(&mut stdout, &hello(PROTOCOL, VERSION)).unwrap();
                request(&mut stdin).unwrap();
                write_frame(&mut stdout, &progress(0)).unwrap();
                assert_eq!(stdin.fill_buf().unwrap(), b"");
                closes.send(Instant::now()).unwrap();
            });
            let to = Failing {
                to,
                at: b"\"cancel",
            };
            let limits = Limits {
                hello: LONG,
                end: LONG,
            };
            let (say, waits) = channel();
            let ended = move |until| {
                say.send(until).unwrap();
                None
            };
            let cancel = CancelToken::default();
            let on = &mut |_| cancel.cancel();
            let got = converse((to, from), export(), &cancel, limits, || {}, ended, on);
            let why = "tessalith.exe ended without a result";
            assert_eq!(got.unwrap_err().to_string(), why);
            let closed: Instant = closed.recv().unwrap();
            assert!(waits.recv().unwrap() <= closed + LONG);
            program.join().unwrap();
        });
    }

    fn export() -> Command {
        Command::Export(Box::new(engine::command_wire::ExportRequest {
            folder: "p".into(),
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
        }))
    }

    /// Catches a request that goes to a program that didn't say who it is.
    #[test]
    fn nothing_is_asked_before_the_hello() {
        watched(ask_a_stranger);
    }

    fn ask_a_stranger() {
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
            (to, from),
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
        let (_running, (to, from)) = start(minute(), |child| job.take(child)).unwrap();
        assert!(!inherited(job.0.as_raw_handle()));
        assert!(!inherited(to.as_raw_handle()));
        assert!(!inherited(from.as_raw_handle()));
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
        let (mut running, _pipes) = start(minute(), |child| job.take(child)).unwrap();
        assert_eq!(running.ended(Instant::now() + SHORT), None);
        drop(job);
        assert!(running.ended(since + Duration::from_secs(45)).is_some());
    }

    /// Windows' own dialog for a file it can't start would hold the command until a click. The mode is this thread's,
    /// so the test sets what it starts from.
    #[test]
    fn a_start_raises_no_dialog_and_puts_the_thread_mode_back() {
        // SAFETY: it only reads this thread's mode.
        let mode = || unsafe { GetThreadErrorMode() };
        for before in [0, SEM_NOOPENFILEERRORBOX, SEM_FAILCRITICALERRORS] {
            // SAFETY: the old mode is not asked for, so the null pointer is allowed.
            unsafe { SetThreadErrorMode(before, std::ptr::null_mut()) };
            let quiet = before | SEM_FAILCRITICALERRORS;
            for (spawns, joins) in [(true, true), (false, true), (true, false)] {
                let mut during = None;
                let got = start_with(
                    minute(),
                    |c| {
                        during = Some(mode());
                        match spawns {
                            true => c.spawn(),
                            false => Err(io::Error::other("no start")),
                        }
                    },
                    |_| {
                        assert_eq!(mode(), before, "joining");
                        match joins {
                            true => Ok(()),
                            false => Err(io::Error::other("no job")),
                        }
                    },
                );
                assert_eq!(got.is_ok(), spawns && joins);
                assert_eq!(during, Some(quiet), "during the start, from {before:#x}");
                assert_eq!(mode(), before, "after it, spawns {spawns}, joins {joins}");
            }
        }
    }

    /// Its resource can be right all the same, as that of a damaged exe. Catches a message that names no file.
    #[test]
    fn a_program_that_windows_does_not_start_is_named() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join(NAME);
        std::fs::write(&path, "no program").unwrap();
        let held = hold(&path).unwrap();
        let program = Program { path, held };
        let start = format!("{} can't be started: ", program.path.display());
        let got = run(program, export(), &CancelToken::default(), &mut |_| {});
        let said = got.unwrap_err().to_string();
        assert!(said.starts_with(&start), "{said}");
        assert!(said.ends_with("must come from the same release"), "{said}");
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
        let exe_alone = std::process::Command::new(&exe);
        let (mut running, _pipes) = start(exe_alone, |_| Ok(())).unwrap();
        assert!(running.ended(Instant::now() + LONG).is_some());
        drop(held);
        std::fs::rename(&exe, d.path().join("b.exe")).unwrap();
    }
}
