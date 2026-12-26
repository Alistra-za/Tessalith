//! `sdc export` (Note PX): the window's Export of a whole project, done by the hidden `tessalith.exe`.
use crate::args::ExportArgs;
use crate::hidden::HiddenError;
use crate::{cancel, hidden};
use engine::api::{CancelToken, EngineError};
use engine::command_wire::{Command, CommandResult, ExportRequest, ExportResult, FromProgram};
use engine::events::{EventSink, JsonLinesSink};
use std::io::Write;
use std::path::{Path, PathBuf};

/// The exit code of an export that has a result. `Err`: there is none.
pub fn run(a: &ExportArgs) -> Result<i32, EngineError> {
    let command = Command::Export(request(a).map_err(EngineError::Usage)?);
    let cancel = CancelToken::default();
    if let Err(e) = cancel::install(cancel.clone(), cancel::FILES_NOTE) {
        err!(
            "warning: could not install the Ctrl-C handler ({e}); Ctrl-C will end sdc immediately"
        );
    }
    let program = hidden::find().map_err(EngineError::Usage)?;
    report(a, std::io::stdout, |on| {
        hidden::run(program, command, &cancel, on)
    })
}

/// The request, with whole paths: the program has a working folder of its own.
fn request(a: &ExportArgs) -> Result<ExportRequest, String> {
    let folder = whole("The project folder", &a.folder)?;
    if !folder.is_dir() {
        return Err(format!("There is no folder {}", folder.display()));
    }
    let out = a.output.as_deref();
    Ok(ExportRequest {
        folder,
        out: out.map(|out| whole("-o", out)).transpose()?,
        dry_run: a.dry_run,
        accept_questions: a.accept_questions,
        overwrite_foreign: a.overwrite_foreign,
    })
}

fn whole(what: &str, p: &Path) -> Result<PathBuf, String> {
    // Windows reads a path of spaces as the current folder.
    if p.to_string_lossy().trim().is_empty() {
        return Err(format!("{what} is blank. Give a folder"));
    }
    let whole = std::path::absolute(p);
    let whole = whole.map_err(|e| format!("{what} is {}, which is no path: {e}", p.display()))?;
    if whole.parent().is_none() {
        return Err(format!(
            "{what} is {}, a whole drive. Give a folder on it",
            whole.display()
        ));
    }
    if whole.to_str().is_none() {
        return Err(format!(
            "{what} is {}, whose name is not valid Unicode. Rename it",
            whole.display()
        ));
    }
    Ok(whole)
}

/// Runs the command with `ask` and prints what it says. With `--json` the result is the last line of `out`; an `Err` has
/// none, and `main` prints its object.
fn report<W: Write + Send>(
    a: &ExportArgs,
    out: impl Fn() -> W,
    ask: impl FnOnce(&mut dyn FnMut(FromProgram)) -> Result<CommandResult, HiddenError>,
) -> Result<i32, EngineError> {
    let lines = a.json.then(|| JsonLinesSink::new(out()));
    let got = ask(&mut |said| {
        if let (Some(lines), FromProgram::Event(e)) = (&lines, &said) {
            lines.emit(e);
        }
    });
    let fatal = |why: String| Err(EngineError::Fatal(why));
    let r = match got {
        Ok(CommandResult::Export(r)) => r,
        Ok(other) => {
            let why = other.message().unwrap_or("it ran another command");
            return fatal(format!("tessalith.exe gave no result of an export: {why}"));
        }
        Err(e) => return fatal(e.to_string()),
    };
    err_raw!("{}", text(&r));
    if a.json {
        let line = match object(&r) {
            Ok(line) => line,
            Err(e) => return fatal(format!("the result can't be written as JSON: {e}")),
        };
        // A reader that is gone is no failure of the export.
        let _ = writeln!(out(), "{line}");
    }
    Ok(r.exit_code)
}

/// The last line of `--json`.
fn object(r: &ExportResult) -> serde_json::Result<String> {
    let mut line = serde_json::to_value(r)?;
    line["kind"] = "result".into();
    Ok(line.to_string())
}

fn text(r: &ExportResult) -> String {
    let mut lines = Vec::from_iter(r.message.iter().map(|why| format!("sdc: {why}\n")));
    for (title, issues) in [("Blocks", &r.blocks), ("Questions", &r.questions)] {
        if !issues.is_empty() {
            lines.push(format!("{title} ({}):\n", issues.len()));
        }
        lines.extend(
            issues
                .iter()
                .map(|i| format!("  {}\n    {}\n", i.text, i.fix)),
        );
    }
    lines.concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::{Cli, Command as Verb};
    use crate::hidden::tests::{broken, good, tell};
    use clap::Parser;
    use engine::command_wire::{Issue, RunTotals, ScanState, RESULT_SCHEMA};
    use engine::events::{EngineEvent, EventKind};
    use serde_json::Value;
    use std::sync::{Arc, Mutex};

    fn args(rest: &[&str]) -> ExportArgs {
        let all = ["sdc", "export"].iter().chain(rest);
        match Cli::try_parse_from(all).unwrap().cmd {
            Verb::Export(a) => a,
            _ => unreachable!(),
        }
    }

    /// The result of an export with nothing to say.
    fn nothing() -> ExportResult {
        ExportResult {
            schema: RESULT_SCHEMA,
            command: "export".into(),
            exit_code: 0,
            message: None,
            project: "p".into(),
            roots: vec![],
            dry_run: false,
            validated: false,
            run: RunTotals::None,
            blocks: vec![],
            questions: vec![],
            files: vec![],
            omissions: vec![],
            record_failures: vec![],
            planned: vec![],
            entries: vec![],
            choices: vec![],
            skipped_settings: vec![],
            notes: vec![],
            recovery: vec![],
            recovery_unread: vec![],
            nif_drafts: vec![],
            scan: ScanState::None,
            changed_on_disk: vec![],
        }
    }

    fn event() -> FromProgram {
        FromProgram::Event(Box::new(EngineEvent {
            schema: 2,
            seq: 0,
            ts: String::new(),
            batch: "b".into(),
            set: None,
            path: None,
            job: None,
            kind: EventKind::BatchStarted {
                target: engine::config::Target::Cs,
                preset: "cs-quality".into(),
                inputs: 9,
            },
        }))
    }

    /// The folder `sdc` was started in counts, not the project's. Catches a `.` that is sent as it is, by which the program
    /// would name the project's JSON file.
    #[test]
    fn paths_are_whole_before_they_are_sent() {
        let here = std::env::current_dir().unwrap();
        let d = tempfile::tempdir().unwrap();
        let project = d.path().to_str().unwrap();
        let of = |rest: &[&str]| {
            let r = request(&args(rest)).unwrap();
            (r.folder, r.out)
        };
        assert_eq!(of(&["."]), (here.clone(), None));
        assert_eq!(of(&[".."]), (here.parent().unwrap().into(), None));
        let given = (d.path().to_path_buf(), Some(here.join("out")));
        assert_eq!(of(&[project, "-o", "out"]), given);
        assert_eq!(of(&[project, "-o", r"x\..\out"]), given);
    }

    #[test]
    fn each_flag_reaches_its_field() {
        for (flag, want) in [
            ("--dry-run", [true, false, false]),
            ("--accept-questions", [false, true, false]),
            ("--overwrite-foreign", [false, false, true]),
        ] {
            let r = request(&args(&[".", flag])).unwrap();
            let got = [r.dry_run, r.accept_questions, r.overwrite_foreign];
            assert_eq!(got, want, "{flag}");
        }
    }

    #[derive(Clone, Default)]
    struct Out(Arc<Mutex<Vec<u8>>>);

    impl Write for Out {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(b)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Out {
        fn lines(&self) -> Vec<Value> {
            let all = String::from_utf8(self.0.lock().unwrap().clone()).unwrap();
            all.lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect()
        }

        fn kinds(&self) -> Vec<String> {
            let kind = |v: &Value| v["kind"].as_str().unwrap().to_string();
            self.lines().iter().map(kind).collect()
        }
    }

    /// For an end without a result nothing but the events is printed here; `main` prints the one object, as the tests of
    /// `cli_export` show. Catches an object that is printed when the result comes, before the program has ended.
    #[test]
    fn with_json_the_one_object_comes_last_and_after_the_end() {
        let json = args(&[".", "--json"]);
        for story in broken(event) {
            let (out, why) = (Out::default(), story.why.clone());
            let events = story
                .says
                .iter()
                .filter(|m| matches!(m, Ok(FromProgram::Event(_))));
            // One that comes after the result isn't passed on.
            let events = events.count().min(1);
            let seen = out.clone();
            let ended = move || assert_eq!(seen.kinds(), vec!["batch_started"; events]);
            let got = report(&json, || out.clone(), |on| tell(story, ended, on));
            assert_eq!(got.unwrap_err().exit_code(), 3, "{why}");
            assert_eq!(out.kinds(), vec!["batch_started"; events], "{why}");
        }

        let block = Issue {
            sets: vec!["a/b".into()],
            text: "no".into(),
            fix: "do".into(),
        };
        let r = ExportResult {
            exit_code: 1,
            message: Some("stopped".into()),
            blocks: vec![block],
            ..nothing()
        };
        let done = |r| FromProgram::Result(Box::new(r));
        let out = Out::default();
        let seen = out.clone();
        let ended = move || assert_eq!(seen.kinds(), ["batch_started"; 2]);
        let says = vec![
            event(),
            event(),
            done(CommandResult::Export(Box::new(r.clone()))),
        ];
        let got = report(&json, || out.clone(), |on| tell(good(says, 1), ended, on));
        assert_eq!(got.unwrap(), 1);
        assert_eq!(out.kinds(), ["batch_started", "batch_started", "result"]);
        let mut last = out.lines().pop().unwrap();
        last.as_object_mut().unwrap().remove("kind");
        assert_eq!(last, serde_json::to_value(&r).unwrap());

        // Without the flag nothing is on stdout.
        let out = Out::default();
        let says = vec![event(), done(CommandResult::Export(Box::new(r)))];
        let plain = args(&["."]);
        let got = report(&plain, || out.clone(), |on| tell(good(says, 1), || {}, on));
        assert_eq!((got.unwrap(), out.lines()), (1, vec![]));

        // An answer to something that wasn't asked.
        let says = vec![done(CommandResult::NoCommand(
            "a message is cut off".into(),
        ))];
        let got = report(&json, Out::default, |on| tell(good(says, 3), || {}, on));
        assert_eq!(
            got.unwrap_err().to_string(),
            "tessalith.exe gave no result of an export: a message is cut off"
        );
    }
}
