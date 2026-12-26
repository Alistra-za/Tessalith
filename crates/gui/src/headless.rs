//! `tessalith.exe --tessalith-headless`: one command without a window, for `sdc` (Note PX). The messages of
//! `engine::command_wire` are on stdin and stdout, and panics on stderr.
use engine::api::CancelToken;
use engine::command_wire::{
    read_frame, write_frame, Command, CommandResult, ExportRequest, ExportResult, FromProgram,
    ToProgram, MAX_REQUEST, PROTOCOL,
};
use engine::session::Session;
use sdc_gui::model::command::{export, nothing_yet};
use sdc_gui::model::AppModel;
use sdc_gui::settings::{settings_path, GuiSettings};
use sdc_gui::worker::panic_text;
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;

/// Whether the one argument is that of this mode.
pub fn asked() -> bool {
    let mut args = std::env::args_os().skip(1);
    args.next().is_some_and(|a| a == "--tessalith-headless") && args.next().is_none()
}

/// Says hello, waits for a request, runs it and says its one result. Stdin that ends without a request gets no result, for
/// there is nobody left to read it.
pub fn run() -> ExitCode {
    let (out, lines) = channel::<Vec<u8>>();
    let writer = std::thread::spawn(move || {
        let mut to = std::io::stdout().lock();
        // The reader is gone when this fails. The end of stdin then cancels the command.
        for line in lines {
            let _ = to.write_all(&line).and_then(|()| to.flush());
        }
    });
    send(
        &out,
        &FromProgram::Hello {
            protocol: PROTOCOL,
            version: env!("CARGO_PKG_VERSION").into(),
        },
    );
    let asked = read_frame(&mut std::io::stdin().lock(), Some(MAX_REQUEST));
    let result = match asked {
        Ok(None) => None,
        Ok(Some(ToProgram::Request { protocol, command })) if protocol == PROTOCOL => {
            Some(answer(&out, command))
        }
        Ok(Some(ToProgram::Request { protocol, .. })) => Some(no_command(format!(
            "The request is of protocol {protocol}, and this Tessalith has {PROTOCOL}"
        ))),
        Ok(Some(ToProgram::Cancel)) => Some(no_command("There is no command to cancel".into())),
        Err(e) => Some(no_command(format!("The request can't be read: {e}"))),
    };
    let code = result.as_ref().map_or(3, CommandResult::exit_code);
    if let Some(result) = result {
        send(&out, &FromProgram::Result(Box::new(result)));
    }
    drop(out);
    let _ = writer.join();
    ExitCode::from(u8::try_from(code).unwrap_or(3))
}

/// `false`: `message` can't be written as JSON, so it is left out. Only an event of a file whose name is not valid Unicode
/// is such a message.
fn send(out: &Sender<Vec<u8>>, message: &FromProgram) -> bool {
    let mut line = vec![];
    let whole = write_frame(&mut line, message).is_ok();
    if whole {
        let _ = out.send(line);
    }
    whole
}

fn answer(out: &Sender<Vec<u8>>, command: Command) -> CommandResult {
    let cancel = CancelToken::default();
    let token = cancel.clone();
    // Never joined: it waits for a message that need not come. Any message is a cancel, or is as good as one: a bad line,
    // and the end of stdin.
    std::thread::spawn(move || {
        let _ = read_frame::<ToProgram>(&mut std::io::stdin().lock(), Some(MAX_REQUEST));
        token.cancel();
    });
    match command {
        Command::Export(req) => CommandResult::Export(run_export(out, &req, cancel)),
    }
}

fn run_export(out: &Sender<Vec<u8>>, req: &ExportRequest, cancel: CancelToken) -> ExportResult {
    let (mut notes, mut unsent) = (vec![], 0);
    let token = cancel.clone();
    let done = catch_unwind(AssertUnwindSafe(|| {
        let mut m = model(&mut notes)?;
        #[cfg(feature = "test-hooks")]
        hold(&mut m);
        Ok(export(&mut m, req, token, &mut |said| {
            unsent += usize::from(!send(out, &said));
        }))
    }));
    let failed = |why: String| ExportResult {
        message: Some(why),
        ..nothing_yet(req)
    };
    let mut r = match done {
        Ok(Ok(r)) => r,
        Ok(Err(why)) => failed(why),
        Err(panic) => {
            // The run may still go on in its workers; what is under way there ends with the process.
            cancel.cancel();
            failed(format!("Tessalith failed: {}", panic_text(&*panic)))
        }
    };
    if unsent > 0 {
        notes.push(format!(
            "{unsent} messages about files are left out, because the files' names are not valid Unicode"
        ));
    }
    r.notes.splice(0..0, notes);
    r
}

/// Exit 3. There is no command, so the result is that of an export of nothing.
fn no_command(why: String) -> CommandResult {
    let none = ExportRequest {
        folder: PathBuf::new(),
        out: None,
        dry_run: false,
        accept_questions: false,
        overwrite_foreign: false,
    };
    CommandResult::Export(ExportResult {
        message: Some(why),
        ..nothing_yet(&none)
    })
}

/// The window's model, but with nothing it could write to outside the project: no settings path, analysis cache, shader
/// cache or profile folder.
fn model(notes: &mut Vec<String>) -> Result<AppModel, String> {
    let (settings, err, _) = settings_path()
        .as_deref()
        .map(GuiSettings::load_hashed)
        .unwrap_or_default();
    notes.extend(err.map(|e| format!("Settings were not read, defaults are used: {e}")));
    let session = Session::new().map_err(|e| format!("cannot start the engine: {e}"))?;
    let mut m = AppModel::new(settings, None, Arc::new(session));
    m.user_config = engine::presets::user_config_path();
    m.user_presets = engine::presets::user_presets_dir();
    m.scan_db = sdc_gui::model::meshes::default_store_path();
    Ok(m)
}

/// `SDC_TEST_HOLD=<convert|finish|walk>:<folder>`: the export stops before that part, with the process id in
/// `<folder>/reached`, until `<folder>/go` exists or it is cancelled.
#[cfg(feature = "test-hooks")]
fn hold(m: &mut AppModel) {
    fn at() -> Option<(String, PathBuf)> {
        let v = std::env::var("SDC_TEST_HOLD").ok()?;
        let (place, folder) = v.split_once(':')?;
        Some((place.to_string(), folder.into()))
    }
    fn wait(m: &AppModel) {
        let (_, folder) = at().expect("SDC_TEST_HOLD");
        // Whole once it is there.
        let part = folder.join("reached.part");
        std::fs::write(&part, std::process::id().to_string()).expect("SDC_TEST_HOLD's folder");
        std::fs::rename(part, folder.join("reached")).expect("SDC_TEST_HOLD's folder");
        let cancelled = || {
            let mode = m.export_mode.as_ref();
            mode.is_some_and(|mode| mode.cancel.is_cancelled())
        };
        while !folder.join("go").exists() && !cancelled() {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    match at().as_ref().map(|(place, _)| place.as_str()) {
        None => {}
        Some("convert") => m.before_export_worker = Some(wait),
        Some("finish") => m.before_finishers = Some(Box::new(wait)),
        Some("walk") => m.before_walk = Some(Box::new(wait)),
        Some(other) => panic!("SDC_TEST_HOLD: {other}"),
    }
}
