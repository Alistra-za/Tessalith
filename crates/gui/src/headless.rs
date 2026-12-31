//! `tessalith.exe --tessalith-headless`: one command without a window, for `sdc` (Note PX). The messages of
//! `engine::command_wire` are on stdin and stdout, and panics on stderr.
use engine::api::CancelToken;
use engine::command_wire::{
    read_frame, write_frame, Command, CommandResult, ExportRequest, ExportResult, FromProgram,
    StatusRequest, StatusResult, ToProgram, MAX_REQUEST, PROTOCOL,
};
use engine::nif_wire::{NifRequest, NifResult, Usage};
use engine::session::Session;
use sdc_gui::model::command::{cancelled_dry_run, export, nothing_yet, status, status_error};
use sdc_gui::model::viewport3d::default_cache_dir;
use sdc_gui::model::AppModel;
use sdc_gui::nif_cmd;
use sdc_gui::settings::{settings_path, GuiSettings};
use sdc_gui::worker::panic_text;
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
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
    let writer = std::thread::Builder::new().spawn(move || {
        let mut to = std::io::stdout().lock();
        // The reader is gone when this fails. The end of stdin then cancels the command.
        for line in lines {
            let _ = to.write_all(&line).and_then(|()| to.flush());
        }
    });
    let writer = match writer {
        Ok(writer) => writer,
        // Without a hello there is no request, so no result either.
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "Tessalith can't answer: {e}");
            return ExitCode::from(3);
        }
    };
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
        Ok(Some(ToProgram::Request { protocol, .. })) => Some(CommandResult::NoCommand(format!(
            "The request is of protocol {protocol}, and this Tessalith has {PROTOCOL}"
        ))),
        Ok(Some(ToProgram::Cancel)) => Some(CommandResult::NoCommand(
            "There is no command to cancel".into(),
        )),
        Err(e) => Some(CommandResult::NoCommand(format!(
            "The request can't be read: {e}"
        ))),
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
    match command {
        Command::Export(req) => {
            // Around the whole command: the run has a catch of its own, the making ready of its result has none.
            let done = catch_unwind(AssertUnwindSafe(|| run_export(out, &req)));
            let done = done.unwrap_or_else(|panic| ExportResult {
                message: Some(format!("Tessalith failed: {}", panic_text(&*panic))),
                ..nothing_yet(&req)
            });
            CommandResult::Export(Box::new(done))
        }
        Command::Status(req) => CommandResult::Status(Box::new(run_status(&req))),
        Command::Nif(req) => CommandResult::Nif(Box::new(run_nif(out, *req))),
    }
}

/// No project and no settings: it reads what the command names, and the shader cache of the 3D view.
fn run_nif(out: &Sender<Vec<u8>>, req: NifRequest) -> NifResult {
    let failed = |exit_code: i32, error: Usage| NifResult {
        exit_code,
        done: None,
        error: Some(error),
    };
    let say = |text: String| Usage {
        text,
        ..Usage::default()
    };
    let cancel = CancelToken::default();
    let done = catch_unwind(AssertUnwindSafe(|| {
        listen(cancel.clone()).map_err(|why| (3, say(why)))?;
        std::env::set_current_dir(&req.cwd).map_err(|e| {
            let why = format!("The folder {} can't be used: {e}", req.cwd.display());
            (2, say(why))
        })?;
        // Without a profile folder: the shaders are compiled again after the next clean-up of the temp folder.
        let cache =
            default_cache_dir().unwrap_or_else(|| std::env::temp_dir().join("sdc-shader-cache"));
        nif_cmd::run(req, cache, &cancel, &mut |row| {
            send(out, &FromProgram::Nif(Box::new(row)));
        })
        .map_err(|why| (2, why))
    }));
    match done {
        Ok(Ok(done)) => NifResult {
            exit_code: done.exit_code,
            done: Some(done),
            error: None,
        },
        Ok(Err((code, why))) => failed(code, why),
        Err(panic) => failed(3, say(format!("Tessalith failed: {}", panic_text(&*panic)))),
    }
}

/// Sets `cancel` at the next message, whatever it is, for a bad line and the end of stdin are as good as a cancel. `Err`: it
/// can't be heard, so the command must not start.
fn listen(cancel: CancelToken) -> Result<(), String> {
    let thread = std::thread::Builder::new();
    #[cfg(feature = "test-hooks")]
    let thread = match std::env::var_os("SDC_TEST_NO_LISTENER") {
        // More than the address space has, so the system refuses it.
        Some(_) => thread.stack_size(1 << 47),
        None => thread,
    };
    // Never joined: it waits for a message that need not come.
    let started = thread.spawn(move || {
        let _ = read_frame::<ToProgram>(&mut std::io::stdin().lock(), Some(MAX_REQUEST));
        cancel.cancel();
    });
    let failed = |e| format!("Nothing was started, because a cancel could not be heard: {e}");
    started.map(|_| ()).map_err(failed)
}

fn run_status(req: &StatusRequest) -> StatusResult {
    let cancel = CancelToken::default();
    let done = catch_unwind(AssertUnwindSafe(|| -> Result<_, String> {
        listen(cancel.clone())?;
        let mut notes = vec![];
        let mut m = model(&mut notes)?;
        let mut r = status(&mut m, req, &cancel);
        #[cfg(feature = "test-hooks")]
        if held().is_some_and(|(place, _)| place == "result") {
            wait(&m);
        }
        r.notes.splice(0..0, notes);
        Ok(r)
    }));
    match done {
        Ok(Ok(_)) if cancel.is_cancelled() => status_error(req, 1, "Status cancelled".into()),
        Ok(Ok(r)) => r,
        Ok(Err(why)) => status_error(req, 3, why),
        Err(panic) => {
            cancel.cancel();
            status_error(req, 3, format!("Tessalith failed: {}", panic_text(&*panic)))
        }
    }
}

fn run_export(out: &Sender<Vec<u8>>, req: &ExportRequest) -> ExportResult {
    let (mut notes, mut unsent) = (vec![], 0);
    let cancel = CancelToken::default();
    let token = cancel.clone();
    let done = catch_unwind(AssertUnwindSafe(|| {
        listen(token.clone())?;
        if let Some(mode) = req.manual {
            return Ok(sdc_gui::model::command::manual(
                req,
                mode,
                &token,
                &mut |said| {
                    unsent += usize::from(!send(out, &said));
                },
            ));
        }
        let mut m = model(&mut notes)?;
        #[cfg(feature = "test-hooks")]
        hold(&mut m);
        let r = export(&mut m, req, token, &mut |said| {
            unsent += usize::from(!send(out, &said));
        });
        #[cfg(feature = "test-hooks")]
        if held().is_some_and(|(place, _)| place == "result") {
            wait(&m);
        }
        Ok(r)
    }));
    #[cfg(feature = "test-hooks")]
    if std::env::var_os("SDC_TEST_PANIC_BEHIND_RUN").is_some() {
        panic!("SDC_TEST_PANIC_BEHIND_RUN");
    }
    let failed = |why: String| ExportResult {
        message: Some(why),
        ..nothing_yet(req)
    };
    // The token is set after a panic too, whose result stays.
    let ended = matches!(done, Ok(Ok(_)));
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
    // Once more, for a cancel that came with the model's result or after it.
    let cancelled = ended.then(|| cancelled_dry_run(req, &cancel)).flatten();
    cancelled.unwrap_or(r)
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

/// `SDC_TEST_HOLD=<convert|finish|walk|result>:<folder>`: the export stops before that part, or with its result, with the
/// process id in `<folder>/reached`, until `<folder>/go` exists or it is cancelled. After `<part>!` a cancel doesn't end it.
#[cfg(feature = "test-hooks")]
fn held() -> Option<(String, std::path::PathBuf)> {
    let v = std::env::var("SDC_TEST_HOLD").ok()?;
    let (place, folder) = v.split_once(':')?;
    Some((place.to_string(), folder.into()))
}

#[cfg(feature = "test-hooks")]
fn wait(m: &AppModel) {
    let (place, folder) = held().expect("SDC_TEST_HOLD");
    // Whole once it is there.
    let part = folder.join("reached.part");
    std::fs::write(&part, std::process::id().to_string()).expect("SDC_TEST_HOLD's folder");
    std::fs::rename(part, folder.join("reached")).expect("SDC_TEST_HOLD's folder");
    let cancelled = || {
        let mode = m.export_mode.as_ref();
        mode.is_some_and(|mode| mode.cancel.is_cancelled())
    };
    while !folder.join("go").exists() && (place.ends_with('!') || !cancelled()) {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[cfg(feature = "test-hooks")]
fn hold(m: &mut AppModel) {
    match held()
        .as_ref()
        .map(|(place, _)| place.trim_end_matches('!'))
    {
        None | Some("result") => {}
        Some("convert") => m.before_export_worker = Some(wait),
        Some("finish") => m.before_finishers = Some(Box::new(wait)),
        Some("walk") => m.before_walk = Some(Box::new(wait)),
        Some(other) => panic!("SDC_TEST_HOLD: {other}"),
    }
}
