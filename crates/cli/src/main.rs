//! `sdc` command line (spec §8). With `--json`, stdout carries only JSON Lines.
//! Exit codes, highest precedence first: 3 fatal > 2 usage/config > 1 partial > 4 validation failed > 0.
/// `eprintln!` that ignores write errors: a closed stderr is not a crash, and a panic while reporting one would end
/// the process with 101 outside `catch_unwind` (trace-debug #18, Note BQ).
macro_rules! err {
    ($($t:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr().lock(), $($t)*);
    }};
}

/// [`err!`] without the newline.
macro_rules! err_raw {
    ($($t:tt)*) => {{
        use std::io::Write as _;
        let _ = write!(std::io::stderr().lock(), $($t)*);
    }};
}

/// `println!` to stdout that ignores write errors: a reader that closes the pipe early (`| head -n1`) is not a
/// crash (audit REPORT #1, Note BC).
macro_rules! out {
    ($($t:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout().lock(), $($t)*);
    }};
}

/// [`out!`] without the newline (`print!`).
macro_rules! out_raw {
    ($($t:tt)*) => {{
        use std::io::Write as _;
        let _ = write!(std::io::stdout().lock(), $($t)*);
    }};
}

mod args;
mod targets_dir;
use targets_dir::targets_dir;
mod bsa;
mod cancel;
mod dilate;
mod errors;
mod export;
mod files;
mod hidden;
mod human;
mod mip;
mod nif;
mod nif_args;
mod not_written;
mod pack;
mod png;
mod status;
mod summary;
mod uv;
mod verbs;
mod version_info;

use args::*;
use clap::{CommandFactory, FromArgMatches};
use engine::also::{folders, project_name, run_also_listed, AlsoSpec, AlsoSummary, Phase};
use engine::api::{
    BatchSummary, CancelToken, Engine, EngineError, EvScope, OverwriteScope, Stopped,
};
use engine::events::{new_batch_id, EventSink, JsonLinesSink, Reporter};
use engine::session::AnalysisCache;
use engine::unmade::Why;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use summary::{short_notes, Outcome, Progress, Summary, LIST_MAX};

/// `text`, plus JSON Lines on stdout with `--json`. `run_also` takes this and makes its own reporters.
fn tee_sink(json: bool, text: Arc<dyn EventSink>) -> Arc<dyn EventSink> {
    let mut sinks = vec![text];
    if json {
        sinks.push(Arc::new(JsonLinesSink::new(std::io::stdout())));
    }
    Arc::new(human::TeeSink(sinks))
}

/// How a cancel or an error stopped the Also export `s`.
fn also_stopped(s: &AlsoSummary) -> Option<String> {
    let name = |p: Phase| match p {
        Phase::Pbr => "PBR",
        Phase::Vanilla => "Vanilla",
        Phase::Cm => "CM",
    };
    let later: Vec<&str> = s.not_run.iter().map(|p| name(*p)).collect();
    let later = match later.as_slice() {
        [] => String::new(),
        [one] => format!(" The {one} folder did not run."),
        many => format!(" The {} folders did not run.", many.join(" and ")),
    };
    if let Some((phase, ..)) = &s.error {
        return Some(format!(
            "Stopped: an error ended the export in the {} folder.{later} Totals are partial.",
            name(*phase)
        ));
    }
    s.cancelled_after.map(|phase| {
        format!(
            "Stopped: cancelled in or after the {} folder.{later}",
            name(phase)
        )
    })
}

/// How the Also export `s` ended, `all` being its totals and lists; the rest is `plain`'s.
fn also_outcome<'a>(
    s: &'a AlsoSummary,
    all: &'a BatchSummary,
    roots: &'a [PathBuf],
    plain: Outcome<'a>,
) -> Outcome<'a> {
    Outcome {
        sum: Some(all),
        unmade: &all.unmade,
        roots,
        sets: &s.sets,
        copied: s.copied,
        stopped: also_stopped(s),
        ..plain
    }
}

/// The totals and lists of every folder.
fn also_totals(s: &AlsoSummary) -> BatchSummary {
    let mut all = s.combined();
    // What a folder that an engine error stopped did not make is in no phase's summary.
    all.unmade.extend(s.unmade.iter().cloned());
    all.failed += s.unmade.iter().filter(|u| u.why == Why::Failed).count() as u32;
    all
}

/// The summary, then the files kept because they are not Tessalith's; and the outputs its rows show.
fn closing_text<'a>(text: &Summary, end: &Outcome<'a>, hint: &str) -> (String, Vec<&'a Path>) {
    let kept = end.sum.map_or(&[][..], |s| &s.not_written);
    let (mut t, mut outputs) = text.render_with_outputs(end);
    let (section, shown) = not_written::section(kept, hint, LIST_MAX);
    t += &section;
    outputs.extend(shown);
    (t, outputs)
}

fn convert(a: ConvertArgs) -> Result<i32, EngineError> {
    let out = a
        .output
        .clone()
        .unwrap_or_else(|| std::path::PathBuf::from("sdc-out"));
    let mut req = build_request(&a.batch, out.clone()).map_err(EngineError::Usage)?;
    req.jobs = a.jobs;
    req.mem_budget = a
        .mem_budget
        .as_deref()
        .map(parse_bytes)
        .transpose()
        .map_err(EngineError::Usage)?
        .unwrap_or(0);
    req.on_existing = a
        .on_existing
        .checked(a.ev, a.overwrite_foreign)
        .map_err(EngineError::Usage)?;
    if a.overwrite_foreign {
        req.overwrite = OverwriteScope::Foreign;
    }
    let hint = not_written::convert_hint(a.on_existing);
    req.ev = match (a.ev, a.property.is_empty()) {
        (false, _) => EvScope::Off,
        (true, true) => EvScope::All,
        (true, false) => EvScope::matching(a.property).map_err(EngineError::Usage)?,
    };
    req.dry_run = a.dry_run;
    req.validate = a.validate;
    let profile = std::env::var_os("SDC_PROFILE")
        .filter(|v| !v.is_empty())
        .map(|dir| (PathBuf::from(dir), engine::profile::Recorder::new()));
    req.profile = profile.as_ref().map(|(_, r)| r.clone());
    // Before planning, so a Ctrl-C during a long scan is not lost. A failed install is not fatal, but it is
    // reported: without the handler Ctrl-C ends the process at once, as for any console program.
    let cancel = CancelToken::default();
    if let Err(e) = cancel::install(cancel.clone(), cancel::CONVERT_NOTE) {
        err!(
            "warning: could not install the Ctrl-C handler ({e}); Ctrl-C will end sdc immediately"
        );
    }
    let engine = Engine::new()?;
    let summary =
        (!a.batch.verbose).then(|| Arc::new(Summary::new(&a.batch.inputs, a.batch.recursive)));
    let sink = tee_sink(
        a.batch.json,
        match &summary {
            Some(s) => s.clone(),
            None => Arc::new(human::HumanSink::new().validating(a.validate)),
        },
    );
    let progress = summary.as_ref().map(Progress::watch);
    let project = keys_root(&req);
    let end = Outcome {
        sum: None,
        unmade: &[],
        out: &out,
        roots: &[],
        project: project.as_deref(),
        dry_run: a.dry_run,
        validated: a.validate,
        sets: &[],
        copied: 0,
        stopped: None,
    };
    let finish = |end: Outcome| match (&summary, end.sum) {
        (Some(s), _) => err_raw!("{}", closing_text(s, &end, hint).0),
        (None, Some(sum)) => not_written::print(&sum.not_written, hint),
        (None, None) => {}
    };
    // Track A (Note CN): `[export] also` in the project `sdc.toml` writes the three folders under `-o`. A bad
    // `[export.legacy]` value is an error on this path only (O2): `run_also` checks it, `Checked::export` does not. A choice
    // the user still has to make ends the command here, before anything is written or created (Note PV).
    let selected = req.preset.clone();
    let files = req.preset_files.clone();
    let checked = engine.check(req).map_err(|e| {
        // Only qualify an error of the supplied preset. A broken project can fail this same check.
        if let Some(p) = &a.batch.preset {
            if let Err(why) = args::check_selected_preset(p, selected.as_deref(), &files) {
                if why.ends_with(&e.to_string()) {
                    return EngineError::Usage(why);
                }
            }
        }
        e
    })?;
    // The folder is made with the report, which only a run that was accepted gets.
    if let Some((dir, _)) = &profile {
        let full = std::path::absolute(dir).unwrap_or_default();
        if !(full.ancestors().find(|p| p.exists())).is_some_and(Path::is_dir) {
            let e = format!("SDC_PROFILE must name a folder: {}", dir.display());
            return Err(EngineError::Usage(e));
        }
    }
    if let Some(r) = checked.target().rules().filter(|_| !a.batch.json) {
        err!("Target {} ({})", r.name, r.id.as_str());
    }
    let req = checked.request();
    if checked.also_parked() {
        err!("{}", engine::also::ALSO_OFF);
    }
    let cfg = checked.export();
    if !cfg.also.is_empty() {
        let spec = AlsoSpec {
            cfg,
            // The export folder itself, not the request's output root below it (Note HQ1).
            location: out.clone(),
            // The CLI reads no scan (TA13, TA18), so no env `_m` is written.
            scanned: false,
            pbr_only: Default::default(),
        };
        let roots: Vec<PathBuf> = project_name(&req.inputs)
            .map(|name| engine::also::output_roots(req, &spec, &folders(&spec, &name)))
            .into_iter()
            .flatten()
            .collect();
        // `run_also` returns Ok even when the PBR phase failed (CN56), so the exit code is the summary's.
        let sum = run_also_listed(
            &engine,
            &AnalysisCache::default(),
            checked,
            &spec,
            sink,
            &cancel,
        );
        if let (Some((dir, rec)), Ok(_)) = (&profile, &sum) {
            rec.write_and_note(dir, &new_batch_id(), true);
        }
        let _quiet = progress.as_ref().map(Progress::finish);
        let sum = match sum {
            Ok(sum) => sum,
            Err(s) => {
                finish(Outcome {
                    unmade: &s.unmade,
                    roots: &roots,
                    ..end
                });
                return Err(s.error);
            }
        };
        let all = also_totals(&sum);
        let end = also_outcome(&sum, &all, &roots, end);
        // Plain lines on stderr (stdout carries the JSON lines): the files this export did not write, and with
        // `--verbose` the sets left out, which the summary lists itself.
        let closing = summary.as_ref().map(|s| closing_text(s, &end, hint));
        let lines: Vec<String> = match &closing {
            Some((_, outputs)) => short_notes(&sum.notes, outputs, &out),
            None => {
                let sets = sum.sets.iter().map(|n| format!("{}: {}", n.id, n.why));
                sum.notes.iter().cloned().chain(sets).collect()
            }
        };
        for n in &lines {
            err!("{n}");
        }
        for n in &sum.helper_lines {
            err!("{n}");
        }
        // After the last phase: the list is final (spec C7).
        match closing {
            Some((text, _)) => err_raw!("{text}"),
            None => not_written::print(&all.not_written, hint),
        }
        // `run_also` returns no `Err` for this one, so `main` can't add the object (Note PT).
        if let (true, Some((phase, error, code))) = (a.batch.json, &sum.error) {
            out!(
                "{}",
                errors::object(*code, &format!("{phase:?} phase failed: {error}"))
            );
        }
        return Ok(sum.exit_code_of(&all));
    }
    let rep = Reporter::new(sink, new_batch_id());
    let roots = [req.output_root.clone()];
    let planned = engine
        .plan_checked(checked, &rep, &cancel, &AnalysisCache::default())
        .and_then(|p| {
            p.check_export_types()?;
            Ok(p)
        })
        .map_err(Stopped::from);
    let accepted = planned.is_ok();
    let result = planned.and_then(|plan| {
        for n in engine::helper::report::skipped_lines(&plan.helpers) {
            err!("{n}");
        }
        for k in &plan.unmatched_keys {
            err!("{}", engine::api::unmatched_key_line(k));
        }
        for n in plan.skipped_sources.iter().chain(&plan.notices) {
            err!("{n}");
        }
        engine.run_listed(plan, &rep, &cancel)
    });
    if let Some((dir, rec)) = profile.as_ref().filter(|_| accepted) {
        rec.write_and_note(dir, &rep.batch, true);
    }
    let _quiet = progress.as_ref().map(Progress::finish);
    match result {
        Ok(sum) => {
            finish(Outcome {
                sum: Some(&sum),
                unmade: &sum.unmade,
                roots: &roots,
                ..end
            });
            Ok(sum.exit_code())
        }
        Err(s) => {
            finish(Outcome {
                unmade: &s.unmade,
                roots: &roots,
                ..end
            });
            Err(s.error)
        }
    }
}

fn run(cli: Cli) -> Result<i32, EngineError> {
    match cli.cmd {
        Command::Convert(a) => convert(a),
        Command::Export(a) => export::run(&a),
        Command::Status(a) => status::run(a),
        Command::Nif(a) => nif::run(a),
        Command::Inspect(a) => verbs::inspect(a),
        Command::Validate(a) => verbs::validate_files(a),
        Command::Presets(c) => verbs::presets(c),
        Command::CubemapMarker(a) => verbs::cubemap_marker(a),
        Command::Uv(a) => uv::run(a),
        Command::Dilate(a) => dilate::run(a),
        Command::Mip(a) => mip::run(a),
        Command::Png(a) => png::run(a),
        Command::Pack(a) => pack::run(a),
        Command::Bsa(a) => bsa::run(a),
    }
}

/// The error that ends the command: on stderr, and with `--json` as the last line of stdout (Note PT).
fn fail(json: bool, code: i32, message: &str) -> ExitCode {
    err!("sdc: {message}");
    if json {
        out!("{}", errors::object(code, message));
    }
    ExitCode::from(code as u8)
}

fn parse() -> Result<Cli, clap::Error> {
    let mut command = Cli::command();
    let mut matches = command.try_get_matches_from_mut(std::env::args_os())?;
    // Only project options take a value on status. Keep their order before clap consumes the matches.
    let first = matches.subcommand_matches("status").and_then(|m| {
        command
            .find_subcommand("status")?
            .get_arguments()
            .filter(|a| a.get_action().takes_values())
            .filter_map(|a| Some((m.index_of(a.get_id().as_str())?, a.get_long()?)))
            .min()
    });
    let mut cli = Cli::from_arg_matches_mut(&mut matches)?;
    if let Command::Status(a) = &mut cli.cmd {
        a.first_project_flag = first.map(|(_, name)| format!("--{name}"));
    }
    Ok(cli)
}

fn main() -> ExitCode {
    let json = errors::wants_json(std::env::args_os());
    let cli = match parse() {
        Ok(c) => c,
        Err(e) => {
            let _ = e.print();
            // Help and version arrive here too; they are no errors.
            if !e.use_stderr() {
                return ExitCode::SUCCESS;
            }
            if json {
                out!("{}", errors::object(2, e.render().to_string().trim_end()));
            }
            return ExitCode::from(2);
        }
    };
    let notice = match cli.cmd {
        Command::Convert(_) => Some(CONVERT_NOTICE),
        Command::Inspect(_) => Some(INSPECT_NOTICE),
        _ => None,
    };
    // An internal error (panic) is a fatal exit 3, not Rust's 101 (spec §8).
    let exit = match std::panic::catch_unwind(|| run(cli)) {
        Ok(Ok(code)) => ExitCode::from(code as u8),
        Ok(Err(e)) => {
            let message = e.to_string();
            let message = if notice.is_some() {
                errors::explain(&message)
            } else {
                message
            };
            fail(json, e.exit_code(), &message)
        }
        Err(_) => fail(json, 3, "internal error"),
    };
    if let Some(line) = notice.filter(|_| exit != ExitCode::from(2)) {
        err!("{line}");
    }
    exit
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text an Also export that ended as `s` prints.
    fn text(s: &AlsoSummary) -> String {
        let all = also_totals(s);
        let plain = Outcome {
            sum: None,
            unmade: &[],
            out: Path::new("out"),
            roots: &[],
            project: None,
            dry_run: false,
            validated: false,
            sets: &[],
            copied: 0,
            stopped: None,
        };
        let end = also_outcome(s, &all, &s.folders, plain);
        closing_text(&Summary::new(&["in".into()], true), &end, "the hint").0
    }

    #[test]
    fn a_cancel_between_folders_is_named() {
        let clean = BatchSummary {
            up_to_date: 3,
            ..Default::default()
        };
        let mut s = AlsoSummary {
            phases: vec![(Phase::Pbr, clean)],
            copied: 0,
            sets: vec![],
            folders: Default::default(),
            notes: vec![],
            helper_lines: vec![],
            cancelled_after: None,
            error: None,
            unmade: vec![],
            not_run: vec![Phase::Vanilla, Phase::Cm],
        };
        assert!(text(&s).contains("Nothing to do"), "the control");
        s.cancelled_after = Some(Phase::Pbr);
        let t = text(&s);
        assert!(
            t.contains("\nStopped: cancelled in or after the PBR folder. The Vanilla and CM folders did not run.\ndone: 0 converted, 3 up to date, "),
            "{t}"
        );
        assert!(!t.contains("Nothing to do"), "{t}");

        // The refusal of a copy, made before the Vanilla run failed.
        s.cancelled_after = None;
        s.error = Some((Phase::Vanilla, "manifest m: no".into(), 3));
        s.not_run = vec![];
        let kept = not_written::existing(Path::new("out/in Vanilla/a.dds"));
        let vanilla = BatchSummary {
            skipped: 1,
            not_written: vec![kept],
            ..Default::default()
        };
        s.phases.push((Phase::Vanilla, vanilla));
        let t = text(&s);
        assert!(
            t.contains("\nStopped: an error ended the export in the Vanilla folder. Totals are partial.\ndone: "),
            "{t}"
        );
        assert!(
            t.contains("Not written (1):\n  out/in Vanilla/a.dds: exists"),
            "{t}"
        );
        assert!(!t.contains("Nothing to do"), "{t}");
    }
}
