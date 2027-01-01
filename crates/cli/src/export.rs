//! `sdc export` (Note PX): the window's Export of a whole project, done by the hidden `tessalith.exe`.
use crate::args::{ExportArgs, ExportExisting};
use crate::hidden::HiddenError;
use crate::human::{done_line, skip_line, HumanSink};
use crate::summary::{below, plural, Outcome, Progress, Summary, LIST_MAX, MORE};
use crate::{also_outcome, also_totals, cancel, closing_text, errors, hidden, not_written};
use clap::ValueEnum;
use engine::also::{AlsoSummary, NOT_WRITTEN, NO_PBR_SETS};
use engine::api::{BatchSummary, CancelToken, EngineError};
use engine::codes::Code;
use engine::command_wire::{
    BatchTotals, Choice, Command, CommandResult, EntryPreview, ExportRequest, ExportResult,
    FromProgram, Issue, PlannedFile, RunFlags, RunPhase, RunSettings, RunTotals, ScanState,
};
use engine::discover::effective_output_root;
use engine::events::{EventKind, EventSink, JsonLinesSink};
use engine::inventory::OutputState;
use engine::outcome::{FileKind, FileState, Omission};
use engine::unmade::{Unmade, Why};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The exit code of an export that has a result. `Err`: there is none.
pub fn run(a: &ExportArgs) -> Result<i32, EngineError> {
    // Before the first look at a folder, which can take long on a share.
    let cancel = CancelToken::default();
    if let Err(e) = cancel::install(cancel.clone(), cancel::FILES_NOTE) {
        err!(
            "warning: could not install the Ctrl-C handler ({e}); Ctrl-C will end sdc immediately"
        );
    }
    let request = request(a).map_err(EngineError::Usage)?;
    check_size("export", Command::Export(Box::new(request.clone())))?;
    let program = hidden::find().map_err(EngineError::Usage)?;
    report(
        a,
        request,
        std::io::stdout,
        std::io::stderr(),
        |command, on| hidden::run(program, command, &cancel, on),
    )
}

pub(super) fn check_size(name: &str, command: Command) -> Result<(), EngineError> {
    use engine::command_wire::{write_frame, ToProgram, MAX_REQUEST, PROTOCOL};
    let mut line = Vec::new();
    write_frame(
        &mut line,
        &ToProgram::Request {
            protocol: PROTOCOL,
            command,
        },
    )
    .map_err(|e| EngineError::Usage(e.to_string()))?;
    if line.len() > MAX_REQUEST {
        return Err(EngineError::Usage(format!(
            "The {name} request is too long. Give fewer files or settings"
        )));
    }
    Ok(())
}

fn project_above(
    parent: &Path,
    metadata: impl Fn(&Path) -> std::io::Result<std::fs::Metadata>,
) -> Result<Option<&Path>, String> {
    for dir in parent.ancestors().take_while(|d| d.parent().is_some()) {
        for name in ["sdc.toml", "sdc-project.toml"] {
            let path = dir.join(name);
            match metadata(&path) {
                Ok(m) if m.is_file() => return Ok(Some(dir)),
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("Can't check {}: {e}", path.display())),
            }
        }
    }
    Ok(None)
}

pub(super) fn folder_conflict(folder: &Path, file: &Path) -> String {
    format!(
        "Give one folder or files, not {} and {}",
        folder.display(),
        file.display()
    )
}

fn inputs(given: &[PathBuf], status: bool) -> Result<(PathBuf, Vec<PathBuf>), String> {
    let mut files = given
        .iter()
        .map(|p| {
            if status {
                whole_as("Input", p, "a file or folder")
            } else {
                whole("The project folder", p)
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    // Status reports a single missing folder as a project result, after checking the flags.
    if status && files.len() == 1 && !files[0].exists() {
        return Ok((files.remove(0), vec![]));
    }
    if let Some(dir) = files.iter().position(|p| p.is_dir()) {
        if files.len() == 1 {
            return Ok((files.remove(0), vec![]));
        }
        return Err(folder_conflict(&files[dir], &files[usize::from(dir == 0)]));
    }
    let mut project: Option<PathBuf> = None;
    for file in &mut files {
        if !file.is_file() {
            return Err(format!("There is no folder {}", file.display()));
        }
        if !file.extension().is_some_and(|s| {
            engine::discover::is_input_ext(&s.to_ascii_lowercase().to_string_lossy())
        }) {
            return Err(format!("{} is not an image or a DDS file", file.display()));
        }
        // Discovery lists a link by its name under the opened folder. Only a junction
        // above that folder can hide the project. Never resolve the leaf to pick its set.
        let parent = file.parent().ok_or("An input has no parent folder")?;
        let find = |p: &Path| std::fs::metadata(p);
        let (root, relative) = if let Some(root) = project_above(parent, find)? {
            (root.to_owned(), file.strip_prefix(root).unwrap().to_owned())
        } else {
            let real = std::fs::canonicalize(parent)
                .map_err(|e| format!("Can't resolve {}: {e}", parent.display()))?;
            let real = plain(real);
            let name = file.file_name().ok_or("An input has no file name")?;
            match project_above(&real, find)? {
                Some(root) => (root.to_owned(), real.strip_prefix(root).unwrap().join(name)),
                None => (parent.to_owned(), PathBuf::from(name)),
            }
        };
        if root.parent().is_none() {
            return Err(format!(
                "The project folder of {} is a whole drive. Give a file in a project folder",
                file.display()
            ));
        }
        let first = project.get_or_insert_with(|| root.clone());
        if first != &root && !engine::publish::same_file(first, &root).unwrap_or(false) {
            return Err(format!(
                "{} and {} must belong to the same project",
                given[0].display(),
                file.display()
            ));
        }
        *file = first.join(relative);
    }
    Ok((project.ok_or("Give a project folder or files")?, files))
}

/// The request, with whole paths: the program has a working folder of its own.
fn request(a: &ExportArgs) -> Result<ExportRequest, String> {
    request_for(a, false)
}

pub(super) fn request_for(a: &ExportArgs, status: bool) -> Result<ExportRequest, String> {
    if a.project.config.is_some() {
        if a.manual {
            return Err("--config cannot be used with --manual".into());
        }
        if a.save {
            return Err("--config cannot be used with --save".into());
        }
    }
    let on_existing = a
        .on_existing
        .unwrap_or(ExportExisting::IfChanged)
        .checked(a.ev, a.overwrite_foreign)?;
    if a.manual && a.project.accept_suggestions.is_some() {
        return Err("--accept-suggestions cannot be used with --manual".into());
    }
    if a.ignore_suffixes && !a.manual {
        return Err("--ignore-suffixes needs --manual".into());
    }
    if a.save && !a.manual {
        if a.project.set.is_empty() && a.project.target.is_none() && a.project.preset.is_none() {
            return Err("--save needs --set, --target or --preset".into());
        }
        if a.project
            .preset
            .as_ref()
            .is_some_and(|p| p.to_ascii_lowercase().ends_with(".toml"))
        {
            return Err("With --save give --preset a preset id, not a file".into());
        }
    }
    let manual = a.manual.then_some(engine::command_wire::Manual {
        ignore_suffixes: a.ignore_suffixes,
    });
    let (folder, files) = if a.manual {
        let files = a
            .inputs
            .iter()
            .map(|p| whole("input", p))
            .collect::<Result<_, _>>()?;
        (std::env::current_dir().map_err(|e| e.to_string())?, files)
    } else {
        inputs(&a.inputs, status)?
    };
    let mut bad = vec![];
    let settings = crate::args::overrides(&a.project.set, &mut bad);
    let allow = a.project.warnings.codes(&mut bad);
    if !bad.is_empty() {
        return Err(errors::explain(&bad.join("\n")));
    }
    if let Some(mode) = manual {
        mode.check(
            a.output.as_deref(),
            a.save,
            a.accept_questions,
            &settings,
            &files,
        )?;
    }
    let preset_files = a
        .project
        .extra
        .preset_file
        .iter()
        .map(|p| whole_as("--preset-file", p, "a file"))
        .collect::<Result<Vec<_>, _>>()?;
    let preset = a
        .project
        .preset
        .as_deref()
        .map(|p| checked_preset(p, &a.project.extra.preset_file))
        .transpose()
        .map_err(|why| errors::explain(&why))?;
    let out = a.output.as_deref();
    Ok(ExportRequest {
        manual,
        save: a.save,
        folder,
        files,
        out: out.map(|out| whole("-o", out)).transpose()?,
        dry_run: a.dry_run,
        accept_questions: a.accept_questions,
        overwrite_foreign: a.overwrite_foreign,
        ev: a.ev,
        settings: RunSettings {
            target: a.project.target.clone(),
            preset,
            set: a.project.set.clone(),
        },
        flags: RunFlags {
            config: a
                .project
                .config
                .as_deref()
                .map(|p| whole_as("--config", p, "a file"))
                .transpose()?,
            on_existing,
            accept: a.project.accept_suggestions.map(Into::into),
            allow,
            preset_files,
            jobs: a.jobs.unwrap_or_default(),
            mem_budget: a
                .mem_budget
                .as_deref()
                .map(crate::args::parse_bytes)
                .transpose()?
                .unwrap_or(0),
            validate: a.validate,
            property: a.property.clone(),
        },
    })
}

/// Check the selected id against the same user presets the hidden program will load.
fn checked_preset(p: &str, extra: &[PathBuf]) -> Result<String, String> {
    use engine::presets::preset_file_id;
    let (id, mut files) = if p.to_ascii_lowercase().ends_with(".toml") {
        (preset_file_id(p)?, vec![PathBuf::from(p)])
    } else {
        (Some(p.to_string()), vec![])
    };
    let selected = files.first().cloned();
    files.extend_from_slice(extra);
    crate::args::check_selected_preset(p, id.as_deref(), &files)?;
    match selected {
        Some(path) => Ok(whole_as("--preset", &path, "a file")?.display().to_string()),
        None => Ok(p.into()),
    }
}

/// Keep discovery and its output exclusion on the same spelling, including network shares.
fn plain(path: PathBuf) -> PathBuf {
    let Some(tail) = path.to_str().and_then(|s| s.strip_prefix(r"\\?\")) else {
        return path;
    };
    if let Some(share) = tail.strip_prefix(r"UNC\") {
        return PathBuf::from(format!(r"\\{share}"));
    }
    let disk = Path::new(tail);
    if disk.is_absolute() && engine::publish::same_file(disk, &path).unwrap_or(false) {
        disk.to_owned()
    } else {
        path
    }
}

fn whole(what: &str, p: &Path) -> Result<PathBuf, String> {
    whole_as(what, p, "a folder")
}

pub(super) fn whole_as(what: &str, p: &Path, expected: &str) -> Result<PathBuf, String> {
    // Windows reads a path of spaces as the current folder.
    if p.to_string_lossy().trim().is_empty() {
        return Err(format!("{what} is blank. Give {expected}"));
    }
    let whole = std::path::absolute(p);
    let whole = whole.map_err(|e| format!("{what} is {}, which is no path: {e}", p.display()))?;
    if whole.parent().is_none() {
        return Err(format!(
            "{what} is {}, a whole drive. Give {expected} on it",
            whole.display()
        ));
    }
    if whole.to_str().is_none() {
        return Err(format!(
            "{what} is {}, whose name is not valid Unicode. Rename it",
            whole.display()
        ));
    }
    Ok(plain(whole))
}

/// As the program says it of an export it was told to cancel before the run.
const CANCELLED: &str = "The export was cancelled before it wrote a file";

/// Asks for `request` with `ask` and prints what is said. With `--json` the result is the last line of `out`; an `Err` has
/// none, and `main` prints its object.
fn report<W: Write + Send>(
    a: &ExportArgs,
    request: ExportRequest,
    out: impl Fn() -> W,
    mut err: impl Write,
    ask: impl FnOnce(Command, &mut dyn FnMut(FromProgram)) -> Result<CommandResult, HiddenError>,
) -> Result<i32, EngineError> {
    let lines = a.json.then(|| JsonLinesSink::new(out()));
    let summary = Arc::new(if a.manual {
        Summary::new(&request.files, true).for_export(if a.ignore_suffixes {
            unnamed_words
        } else {
            manual_words
        })
    } else if a.project.config.is_some() {
        Summary::new(std::slice::from_ref(&request.folder), true).for_export(config_words)
    } else {
        summary_of(&request.folder)
    });
    let each = a.verbose.then(|| {
        if a.manual {
            HumanSink::new().wording(manual_words)
        } else if a.project.config.is_some() {
            HumanSink::new().wording(config_words)
        } else {
            each_line()
        }
    });
    let progress = (!a.verbose).then(|| Progress::watch(&summary));
    let got = ask(Command::Export(Box::new(request)), &mut |said| match said {
        FromProgram::Event(e) => {
            if let Some(lines) = &lines {
                lines.emit(&e);
            }
            match &each {
                // Whether the run validates, which its line of totals needs, comes with the result.
                Some(_) if matches!(e.kind, EventKind::BatchDone { .. }) => {}
                Some(each) => each.emit(&e),
                None => summary.emit(&e),
            }
        }
        FromProgram::Progress {
            phase: RunPhase::Opening | RunPhase::Checking,
            total,
            ..
        } if total > 0 => summary.planning(total),
        _ => {}
    });
    let _quiet = progress.as_ref().map(Progress::finish);
    let fatal = |why: String| Err(EngineError::Fatal(why));
    let mut r = match got {
        Ok(CommandResult::Export(r)) => r,
        Ok(other) => {
            let why = other.message().unwrap_or("it ran another command");
            return fatal(format!("tessalith.exe gave no result of an export: {why}"));
        }
        Err(HiddenError::Cancelled) => {
            let _ = writeln!(err, "sdc: {CANCELLED}");
            if a.json {
                let _ = writeln!(out(), "{}", errors::object(1, CANCELLED));
            }
            return Ok(1);
        }
        Err(HiddenError::Unusable(why)) => return Err(EngineError::Usage(why)),
        Err(e) => return fatal(e.to_string()),
    };
    // Only the caller still has the relative preset name and the units of the memory limit.
    if a.manual {
        r.settings.push("--manual".into());
        if a.ignore_suffixes {
            r.settings.push("--ignore-suffixes".into());
        }
    }
    if a.save {
        r.settings.push("--save".into());
    }
    if let Some(target) = &a.project.target {
        let name = target.as_str();
        r.settings.push(format!("--target {name}"));
    }
    if let Some(p) = &a.project.preset {
        r.settings.push(format!("--preset {p}"));
    }
    r.settings
        .extend(a.project.set.iter().map(|s| format!("--set {s}")));
    r.settings.extend(
        a.project
            .extra
            .preset_file
            .iter()
            .map(|p| format!("--preset-file {}", p.display())),
    );
    r.settings.extend(
        a.project
            .warnings
            .allow
            .iter()
            .map(|c| format!("--allow {c}")),
    );
    if let Some(path) = &a.project.config {
        r.settings.push(format!("--config {}", path.display()));
    }
    if let Some(level) = a.project.accept_suggestions {
        r.settings.push(format!(
            "--accept-suggestions {}",
            level.to_possible_value().unwrap().get_name()
        ));
    }
    if let Some(mode) = a.on_existing {
        r.settings.push(format!(
            "--on-existing {}",
            mode.to_possible_value().unwrap().get_name()
        ));
    }
    if a.overwrite_foreign {
        r.settings.push("--overwrite-foreign".into());
    }
    if let Some(jobs) = a.jobs {
        r.settings.push(format!("--jobs {jobs}"));
    }
    if let Some(b) = &a.mem_budget {
        r.settings.push(format!("--mem-budget {b}"));
    }
    if a.validate {
        r.settings.push("--validate".into());
    }
    if a.ev {
        r.settings.push("--ev".into());
    }
    r.settings
        .extend(a.property.iter().map(|s| format!("--property {s}")));
    // Nor is there anyone to tell when stderr is closed.
    let _ = err.write_all(text(a, &summary, &r).as_bytes());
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

/// How to replace the files that were kept. The second is for an export that had the flag.
const KEPT_HINT: &str = "run again with --overwrite-foreign";
const STILL_KEPT_HINT: &str =
    "run again; --overwrite-foreign replaces a file as it is when the export looks at it, and never a link";

/// What the engine's texts say about `convert`'s flags, and what holds for this command. A row is for the texts of its
/// code, which hold no name of a file; one without a code holds a sign that no name of a file can have.
const WORDS: [(Option<Code>, &str, &str); 7] = [
    (
        Some(Code::SugLowConfidence),
        " or with --set; --accept-suggestions high takes the sure suggestions",
        "",
    ),
    (
        Some(Code::CfgInvalid),
        "fix it in sdc.toml or --set",
        "fix it in sdc.toml",
    ),
    (
        None,
        "assign a type with --set file:<path>.subtype=<type> or a [files] entry",
        "set its subtype in a [files] entry of sdc.toml",
    ),
    (
        Some(Code::CfgUnavailable),
        "--allow CFG-UNAVAILABLE",
        "allow = [\"CFG-UNAVAILABLE\"] in its [files] entry of sdc.toml",
    ),
    (
        None,
        ALLOW,
        "acknowledge with allow = [\"<code>\"] in its [files] entry of sdc.toml",
    ),
    // The JSON files are told of apart from it.
    (
        None,
        "Nothing to do: every output is up to date.",
        "Nothing to do: every texture is up to date.",
    ),
    (
        Some(Code::OutKeptLowerTarget),
        "--on-existing overwrite",
        "--on-existing reencode",
    ),
];

const ALLOW: &str = "acknowledge with --allow <code>";

fn words(code: Option<Code>, text: &str) -> Cow<'_, str> {
    let mut said = crate::human::words(code, text);
    for (of, theirs, ours) in WORDS {
        if (of.is_none() || of == code) && said.contains(theirs) {
            said = Cow::Owned(said.replace(theirs, ours));
        }
    }
    said
}

/// With --config the engine's --allow and --set advice applies directly. Never substitute
/// the default document name into a question, file event or summary.
fn config_words(code: Option<Code>, text: &str) -> Cow<'_, str> {
    match code {
        Some(c @ (Code::SugLowConfidence | Code::CfgInvalid))
            if text == crate::summary::fix_sentence(c) =>
        {
            manual_words(code, text)
        }
        Some(Code::CfgInvalid) => Cow::Owned(crate::human::words(code, text).replace(
            "fix it in sdc.toml or --set",
            "fix it in the supplied config or --set",
        )),
        Some(Code::CfgUnavailable) => crate::human::words(code, text),
        _ if text.contains(ALLOW) || text.contains("--set file:<path>") => {
            crate::human::words(code, text)
        }
        _ => words(code, text),
    }
}

fn unnamed_words(code: Option<Code>, text: &str) -> Cow<'_, str> {
    if code == Some(Code::SugContradiction)
        && text == crate::summary::fix_sentence(Code::SugContradiction)
    {
        Cow::Borrowed(
            "The contents look different from the chosen type. Check the subtype given with --set",
        )
    } else {
        manual_words(code, text)
    }
}

/// A manual command reads no project and has no acknowledgements.
fn manual_words(code: Option<Code>, text: &str) -> Cow<'_, str> {
    match code {
        Some(c @ Code::SugLowConfidence) if text == crate::summary::fix_sentence(c) => {
            Cow::Borrowed("Choose a type or alpha policy with --set")
        }
        Some(c @ Code::CfgInvalid) if text == crate::summary::fix_sentence(c) => {
            Cow::Borrowed("Check the value given with --set")
        }
        Some(Code::CfgUnavailable) if text.ends_with(" with --allow CFG-UNAVAILABLE") => {
            let (why, _) = text.split_once("accept the fallback").unwrap_or((text, ""));
            Cow::Owned(format!("{why}change the type or the target"))
        }
        _ if text.contains(ALLOW) => Cow::Owned(text.replace(&format!("{ALLOW} or "), "")),
        _ => words(code, text),
    }
}

/// The lines of `--verbose`. An event offers `allow` for every blocked file, and only the list after the run knows where it
/// helps.
fn each_line() -> HumanSink {
    HumanSink::new().wording(|code, text| match text.contains(ALLOW) {
        true => Cow::Owned(text.replace(&format!("{ALLOW} or "), "")),
        false => words(code, text),
    })
}

fn summary_of(project: &Path) -> Summary {
    Summary::new(&[project.into()], true).for_export(words)
}

/// A question can quote the engine's message, behind the name of its file.
fn quoted(text: &str, words: crate::human::Words) -> Cow<'_, str> {
    let unavailable = Code::CfgUnavailable;
    match text.split_once(": ") {
        Some((file, said)) if said.contains(&format!("{}: ", unavailable.as_str())) => {
            Cow::Owned(format!("{file}: {}", words(Some(unavailable), said)))
        }
        _ => Cow::Borrowed(text),
    }
}

/// The kinds in the order the counts have them.
const KINDS: [(FileKind, &str); 8] = [
    (FileKind::Dds, "DDS"),
    (FileKind::PgPatcher, "PGPatcher"),
    (FileKind::CsPbr, "CS PBR"),
    (FileKind::ComplexMaterial, "complex material"),
    (FileKind::Xpmf, "XPMF"),
    (FileKind::CsSkin, "CS skin"),
    (FileKind::Hair, "hair"),
    (FileKind::Copy, "borrowed copies"),
];

fn kind_name(kind: FileKind) -> &'static str {
    let named = KINDS.iter().find(|(k, _)| *k == kind);
    named.map_or("", |(_, name)| name)
}

fn state_name(state: FileState) -> &'static str {
    match state {
        FileState::Written => "written",
        FileState::Created => "created",
        FileState::Replaced => "replaced",
        FileState::Current => "up to date",
        FileState::Kept => "kept",
        FileState::Failed => "failed",
        FileState::Cancelled => "cancelled",
    }
}

/// The word for a planned file, and why it is not simply written.
fn plan_state(f: &PlannedFile, args: Option<&ExportArgs>) -> (&'static str, String) {
    let manual = args.is_some_and(|a| a.manual);
    if engine::outcome::ExportRow::Planned(f.kind, &f.state).skipped_existing() {
        return (SKIPPED, String::new());
    }
    match &f.state {
        OutputState::WillWrite { exists: false } => (TO_CREATE, String::new()),
        OutputState::WillWrite { exists: true } => (TO_REPLACE, String::new()),
        OutputState::Current => (UP_TO_DATE, String::new()),
        OutputState::DecidedByRun(why) => (BY_RUN, why.clone()),
        OutputState::Kept(why) => (KEPT, why.clone()),
        OutputState::NotMade { code, reason, .. } => {
            let words: crate::human::Words = if manual {
                manual_words
            } else if args.is_some_and(|a| a.project.config.is_some()) {
                config_words
            } else {
                words
            };
            (NOT_MADE, skip_line(*code, &words(*code, reason)))
        }
        OutputState::Duplicate(owners) => {
            let owners = owners.iter().map(|o| {
                if manual {
                    o.source.display().to_string()
                } else {
                    format!("{} ({})", o.source.display(), o.set)
                }
            });
            let owners = Vec::from_iter(owners).join(" and ");
            (NOT_MADE, format!("the same path as {owners}"))
        }
        OutputState::Failed(why) => (FAILING, why.clone()),
    }
}

const BY_RUN: &str = "decided by the run";
const TO_CREATE: &str = "to create";
const TO_REPLACE: &str = "to replace";
const UP_TO_DATE: &str = "up to date";
const SKIPPED: &str = "skipped";
const KEPT: &str = "kept";
const NOT_MADE: &str = "not made";
const FAILING: &str = "failing";

/// `DDS 3 to create, 1 kept; PGPatcher 1 to create`, the states in the order of `states`.
fn tally(files: &[(FileKind, &str)], states: &[&str]) -> String {
    let of = |kind: FileKind| {
        let count = |state: &&str| files.iter().filter(|f| **f == (kind, *state)).count();
        let counts = states.iter().map(|s| (count(s), s)).filter(|(n, _)| *n > 0);
        Vec::from_iter(counts.map(|(n, s)| format!("{n} {s}"))).join(", ")
    };
    let kinds = KINDS.iter().map(|(kind, name)| (name, of(*kind)));
    let kinds = kinds.filter(|(_, counts)| !counts.is_empty());
    Vec::from_iter(kinds.map(|(name, counts)| format!("{name} {counts}"))).join("; ")
}

pub(super) struct Text {
    pub(super) t: String,
    /// The most rows of one list.
    pub(super) max: usize,
}

impl Text {
    pub(super) fn line(&mut self, line: &str) {
        self.t += line;
        self.t.push('\n');
    }

    /// Nothing without rows, else `title (N):`, the rows, what to do about them, and an empty line.
    pub(super) fn list(&mut self, title: &str, rows: impl IntoIterator<Item = String>, hint: &str) {
        self.list_to(self.max, "", title, rows, hint);
    }

    /// `list` with `max` rows; `how` is said beside the number of those left out.
    fn list_to(
        &mut self,
        max: usize,
        how: &str,
        title: &str,
        rows: impl IntoIterator<Item = String>,
        hint: &str,
    ) {
        let rows = Vec::from_iter(rows);
        self.rows(max, how, &format!("{title} ({}):", rows.len()), &rows, hint);
    }

    /// `list` of sets, each with a row for each file it lacks.
    fn sets(&mut self, title: &str, rows: &[(String, String)]) {
        let head = format!("{title} ({}):", count_sets(rows));
        let rows = Vec::from_iter(rows.iter().map(|(set, why)| format!("{set}: {why}")));
        self.rows(self.max, "", &head, &rows, "");
    }

    fn rows(&mut self, max: usize, how: &str, head: &str, rows: &[String], hint: &str) {
        if rows.is_empty() {
            return;
        }
        self.line(head);
        for row in rows.iter().take(max) {
            self.line(&format!("  {}", row.replace('\n', "\n    ")));
        }
        if rows.len() > max {
            self.line(&format!("  and {} more{how}", rows.len() - max));
        }
        if !hint.is_empty() {
            self.line(hint);
        }
        self.line("");
    }
}

pub(super) fn issue(i: &Issue, fix: bool, config: bool) -> String {
    let words: crate::human::Words = if config { config_words } else { words };
    let named = i.sets.iter().all(|s| i.text.contains(s));
    let sets = match named {
        true => String::new(),
        false => format!("{}: ", i.sets.join(", ")),
    };
    let fix = match fix {
        true => format!("\nFix: {}", i.fix),
        false => String::new(),
    };
    format!("{sets}{}{fix}", quoted(&i.text, words))
}

fn count_sets(rows: &[(String, String)]) -> usize {
    BTreeSet::from_iter(rows.iter().map(|(set, _)| set)).len()
}

/// What the user reads. `summary` had the events of the run; with `--verbose` they were printed as they came.
fn text(a: &ExportArgs, summary: &Summary, r: &ExportResult) -> String {
    let max = if a.verbose { usize::MAX } else { LIST_MAX };
    let mut t = Text {
        t: String::new(),
        max,
    };
    if let (Some(id), Some(name)) = (&r.target, &r.target_name) {
        t.line(&format!("Target {name} ({})", id.as_str()));
    }
    if let Some(why) = why(r) {
        t.line(&format!("sdc: {why}\n"));
    }
    if !r.settings.is_empty() {
        t.line(&format!("Settings of this run: {}", r.settings.join(" ")));
    }
    let hint = match a.on_existing {
        Some(ExportExisting::Skip) => "run again with --on-existing if-changed --overwrite-foreign",
        _ if a.overwrite_foreign => STILL_KEPT_HINT,
        _ => KEPT_HINT,
    };
    let issue = |i: &Issue, fix| issue(i, fix, a.project.config.is_some());
    t.list("Blocks", r.blocks.iter().map(|i| issue(i, true)), "");
    let (title, fix) = match a.accept_questions {
        true => ("Questions accepted", a.verbose),
        false => ("Questions", true),
    };
    t.list(title, r.questions.iter().map(|i| issue(i, fix)), "");

    let ran = r.run != RunTotals::None;
    let planned = has_plan(r);
    let shown = if ran {
        let shown = engine_part(a, summary, r, hint);
        t.t += &shown;
        if !shown.is_empty() {
            t.line("");
        }
        shown
    } else {
        String::new()
    };
    if planned {
        plan(&mut t, a, r, hint, summary);
    }
    json_files(&mut t, a, r, hint);

    let (lost, chosen): (Vec<_>, Vec<_>) = r.omissions.iter().partition(|o| o.failure);
    let row = |o: &Omission| (o.set.clone(), format!("{}: {}", kind_name(o.kind), o.why));
    t.sets("Sets left out", &Vec::from_iter(lost.into_iter().map(row)));
    let mut chosen = Vec::from_iter(chosen.into_iter().map(row));
    // A dry run has them in its entries instead.
    let entries = r.entries.iter().filter(|e| e.entry.is_none() && !e.failed);
    chosen.extend(entries.map(|e| {
        let why = e.why.as_deref().unwrap_or_default();
        let kind = kind_name(FileKind::PgPatcher);
        (e.set.clone(), format!("{kind}: {why}"))
    }));
    if a.verbose {
        t.sets("Sets left out on purpose", &chosen);
    } else if !chosen.is_empty() {
        let n = count_sets(&chosen);
        t.line(&format!(
            "Sets left out on purpose: {n} (--verbose lists them)\n"
        ));
    }
    let lost = r.record_failures.iter();
    t.list(
        "Written, but not recorded",
        lost.map(|f| format!("{}: {}", f.path.display(), f.why)),
        "the next export takes these files for someone else's and keeps them",
    );
    let choice = |c: &Choice| match &c.value {
        Some(value) => format!("{}: {} = {value}", c.key, c.field),
        None => format!("{}: no {}", c.key, c.field),
    };
    // A mod without a sdc.toml has one for each texture.
    t.list_to(
        if a.verbose { max } else { 5 },
        "; --verbose lists them",
        "Chosen for this run, not saved",
        r.choices.iter().map(choice),
        "",
    );
    // Those of sdc.toml are in the run's events too.
    let skipped = r.skipped_settings.iter().filter(|s| !shown.contains(*s));
    t.list("Settings skipped", skipped.cloned(), "");
    let paths = |all: &[PathBuf]| Vec::from_iter(all.iter().map(|p| p.display().to_string()));
    t.list(
        "Changed on disk during the export, which used the text from before",
        paths(&r.changed_on_disk),
        "",
    );
    t.list(
        "Crash backups that wait for the window",
        paths(&r.recovery),
        "",
    );
    t.list(
        "Crash backups that can't be read",
        paths(&r.recovery_unread),
        "",
    );
    t.list("Mesh edits that are not exported", paths(&r.nif_drafts), "");
    t.list("Notes", notes(a, r), "");
    // Without a look at the project nothing is known of its scan.
    if !a.manual && (ran || planned || !r.blocks.is_empty() || !r.questions.is_empty()) {
        t.line(&match &r.scan {
            ScanState::From { modified } => format!("Mesh scan: database from {modified}"),
            ScanState::None => format!("Mesh scan: none{WITHOUT_SCAN}"),
            ScanState::OtherVersion => {
                format!(
                    "Mesh scan: database from another version of Tessalith, not read{WITHOUT_SCAN}"
                )
            }
        });
    }
    if ran || planned {
        let folders = paths(&r.roots).join(", ");
        t.line(&format!("Export folder: {folders}"));
        if !a.verbose {
            t.t += MORE;
        }
    }
    let end = t.t.trim_end().len();
    t.t.truncate(end);
    t.line("");
    t.t
}

const WITHOUT_SCAN: &str =
    ". The choices it helps with were made without it: shaders, alpha, Tree Anim subsurface, entries for statics";

/// Whether the dry run came to its plan, which has no file when none is due. One that was stopped before says why.
fn has_plan(r: &ExportResult) -> bool {
    r.dry_run && (r.message.is_none() || !r.planned.is_empty())
}

/// Why the exit code isn't 0: what stopped the export, or what it leaves out.
fn why(r: &ExportResult) -> Option<String> {
    if r.exit_code == 0 {
        return None;
    }
    let mut short = vec![];
    let mut count = |n: usize, what: &str, rest: &str| {
        if n > 0 {
            short.push(format!("{}{rest}", plural(n, what)));
        }
    };
    if r.dry_run {
        let states = Vec::from_iter(r.planned.iter().map(|f| plan_state(f, None).0));
        for state in [KEPT, NOT_MADE, FAILING] {
            let n = states.iter().filter(|s| **s == state).count();
            count(n, "file", &format!(" {state}"));
        }
        let failed = r.entries.iter().filter(|e| e.failed);
        count(failed.count(), "set", " without a PGPatcher entry");
    } else {
        for state in [FileState::Kept, FileState::Failed, FileState::Cancelled] {
            let n = r
                .files
                .iter()
                .filter(|f| f.state == state && f.is_failure())
                .count();
            count(n, "file", &format!(" {}", state_name(state)));
        }
        let lost = r.omissions.iter().filter(|o| o.failure);
        let lost: BTreeSet<&String> = lost.map(|o| &o.set).collect();
        count(lost.len(), "set", " left out");
        count(r.record_failures.len(), "file", " not recorded");
        let batches: Vec<&BatchTotals> = match &r.run {
            RunTotals::Plain { summary, .. } => vec![summary],
            RunTotals::Also(s) => s.phases.iter().map(|(_, b)| b).collect(),
            _ => vec![],
        };
        let of = |why| {
            let unmade = batches.iter().flat_map(|b| &b.unmade);
            // Each folder of an Also export names its input again. An entry that can't be read has only a reason.
            let one = |u: &Unmade| match &u.input {
                Some(input) => input.clone(),
                None => u.reason.clone().into(),
            };
            let all: BTreeSet<PathBuf> = unmade.filter(|u| u.why == why).map(one).collect();
            all.len()
        };
        count(of(Why::NotConverted), "texture", " without a decision");
        count(of(Why::Unreadable), "source", " that can't be read");
        let invalid = batches
            .iter()
            .map(|b| b.validation_failed + b.checked_failed);
        count(
            invalid.sum::<u32>() as usize,
            "file",
            " that failed validation",
        );
    }
    let short = short.join(", ");
    let short = match (r.dry_run, short.as_str()) {
        (true, "") => "The export would not be whole".to_string(),
        (true, _) => format!("The export would not be whole: {short}"),
        (false, "") => "Not everything was exported".to_string(),
        (false, _) if r.exit_code == 4 => format!("Everything was exported, with {short}"),
        (false, _) => format!("Not everything was exported: {short}"),
    };
    Some(match &r.message {
        None => short,
        // The block itself follows.
        Some(m) if r.blocks.iter().any(|b| b.text == *m) => "Nothing was exported".into(),
        Some(m) if has_plan(r) => format!("{m}\n{short}"),
        Some(m) => m.clone(),
    })
}

/// The folder the lists show files below.
fn out_folder(r: &ExportResult) -> &Path {
    let first = r.roots.first();
    let folder = match r.roots.len() {
        1 => first.map(PathBuf::as_path),
        _ => first.and_then(|f| f.parent()),
    };
    folder.unwrap_or(&r.project)
}

/// `convert`'s text for the engine's part, without its last line; with `--verbose` its lists and the totals. Some rows
/// were lines of the run already, and those of a cancel or an engine error were not (PT3).
fn engine_part(a: &ExportArgs, summary: &Summary, r: &ExportResult, hint: &str) -> String {
    let (mut sum, mut unmade, mut also) = (None, &[][..], None);
    match &r.run {
        RunTotals::None => {}
        RunTotals::Plain { summary, .. } => sum = Some(BatchSummary::from(summary.clone())),
        RunTotals::Also(s) => also = Some(s),
        RunTotals::Stopped {
            unmade: u, also: s, ..
        } => (unmade, also) = (u, s.as_ref()),
    }
    let also = also.map(|s| AlsoSummary::from(s.clone()));
    let all = also.as_ref().map(also_totals);
    let roots = r.roots.iter();
    let roots = roots.map(|out| {
        if a.manual {
            out.clone()
        } else {
            effective_output_root(&r.project, out, &r.roots)
        }
    });
    let roots: Vec<PathBuf> = roots.collect();
    let plain = Outcome {
        sum: sum.as_ref(),
        unmade: sum.as_ref().map_or(unmade, |s| &s.unmade),
        out: out_folder(r),
        roots: &roots,
        project: (!a.manual).then_some(&r.project),
        dry_run: false,
        validated: r.validated,
        sets: &[],
        copied: 0,
        stopped: None,
    };
    let end = match (&also, &all) {
        (Some(s), Some(all)) => also_outcome(s, all, &roots, plain),
        _ => plain,
    };
    if a.verbose {
        let kept = end.sum.map_or(&[][..], |s| &s.not_written);
        let kept = not_written::section(kept, hint, usize::MAX).0;
        let lists = summary.every_row(&end);
        let done = end
            .sum
            .map(|s| done_line(r.validated, s, s.cancelled.len()));
        let lines = end.stopped.into_iter().chain(done);
        return lists + &kept + &String::from_iter(lines.map(|line| line + "\n"));
    }
    closing_text(summary, &end, hint).0.replacen(MORE, "", 1)
}

/// The files the run made after the DDS files.
fn json_files(t: &mut Text, a: &ExportArgs, r: &ExportResult, hint: &str) {
    let files = Vec::from_iter(r.files.iter().filter(|f| f.kind != FileKind::Dds));
    if files.is_empty() {
        return;
    }
    let title = match files.iter().any(|f| f.kind == FileKind::Copy) {
        true => "JSON files and copies",
        false => "JSON files",
    };
    let of = |state: FileState| {
        let files = files.iter().filter(move |f| f.state == state);
        files.map(|f| {
            let why = f.why.as_deref().unwrap_or(kind_name(f.kind));
            format!("{}: {why}", below(out_folder(r), &f.path))
        })
    };
    use FileState::{Cancelled, Created, Current, Failed, Kept, Replaced, Written};
    if a.verbose {
        for state in [Created, Replaced, Current] {
            t.list(&format!("{title} {}", state_name(state)), of(state), "");
        }
    }
    t.list(&format!("{title} kept"), of(Kept), hint);
    t.list(&format!("{title} failed"), of(Failed), "");
    t.list(&format!("{title} cancelled"), of(Cancelled), "");
    let states = [Written, Created, Replaced, Current, Kept, Failed, Cancelled].map(state_name);
    let files = Vec::from_iter(files.iter().map(|f| (f.kind, state_name(f.state))));
    t.line(&format!("{title}: {}\n", tally(&files, &states)));
}

/// What a dry run foretells: the files that need a look, and the count of all.
fn plan(t: &mut Text, a: &ExportArgs, r: &ExportResult, hint: &str, summary: &Summary) {
    t.line(&format!(
        "{}: dry run, nothing was written\n",
        if a.manual {
            summary.input()
        } else {
            r.project.display().to_string()
        }
    ));
    let files = r.planned.iter().map(|f| (f, plan_state(f, Some(a))));
    let files: Vec<(&PlannedFile, (&str, String))> = files.collect();
    let of = |state: &'static str| {
        let files = files.iter().filter(move |(_, (s, _))| *s == state);
        files.map(|(f, (_, why))| {
            let file = below(out_folder(r), &f.output);
            match why.as_str() {
                "" => file,
                why => format!("{file}: {why}"),
            }
        })
    };
    const DONE: [(&str, &str); 4] = [
        ("To create", TO_CREATE),
        ("To replace", TO_REPLACE),
        ("Up to date", UP_TO_DATE),
        ("Skipped by request", SKIPPED),
    ];
    if a.verbose {
        for (title, state) in DONE {
            t.list(title, of(state), "");
        }
    }
    t.list("Would be kept", of(KEPT), hint);
    t.list("Would not be made", of(NOT_MADE), "");
    t.list("Would fail", of(FAILING), "");
    t.list(
        "Decided by the run",
        of(BY_RUN),
        "decided by the run: only the finished textures show whether such a file is written or stays as it is",
    );
    let with = Vec::from_iter(r.entries.iter().filter(|e| e.entry.is_some()));
    let why = |e: &EntryPreview| e.why.clone().unwrap_or_default();
    if a.verbose {
        let row = |e: &EntryPreview| {
            let entry = e.entry.as_ref().map(Value::to_string).unwrap_or_default();
            let run = e.why.iter().map(|why| format!(" ({BY_RUN}: {why})"));
            format!("{}: {entry}{}", e.set, String::from_iter(run))
        };
        t.list("PGPatcher entries", with.iter().map(|e| row(e)), "");
    }
    let failed = r.entries.iter().filter(|e| e.failed);
    let rows = failed.map(|e| format!("{}: {}", e.set, why(e)));
    t.list("Sets without a PGPatcher entry", rows, "");
    let states = DONE.map(|(_, state)| state).into_iter();
    let states = states.chain([BY_RUN, KEPT, NOT_MADE, FAILING]);
    let count = Vec::from_iter(files.iter().map(|(f, (s, _))| (f.kind, *s)));
    let count = match count.is_empty() {
        true => "no files".to_string(),
        false => tally(&count, &Vec::from_iter(states)),
    };
    let entries = match with.len() {
        0 => String::new(),
        1 => "; 1 PGPatcher entry".to_string(),
        n => format!("; {n} PGPatcher entries"),
    };
    t.line(&format!("Plan: {count}{entries}\n"));
}

/// What the window notes of each PGPatcher file it is done with, one that needed no change included.
const JSON_WRITTEN: &str = "PGPatcher JSON written: ";

/// Whether the note gives `why` as its reason, where a note has one: behind a colon, up to its end or a "; ", or in the
/// brackets it ends with. Anywhere else it is part of a name, of a folder too.
fn gives(note: &str, why: &str) -> bool {
    let reason = |(at, _): (usize, &str)| {
        let (before, after) = (&note[..at], &note[at + why.len()..]);
        if before.ends_with('(') {
            return after == ")";
        }
        (before.is_empty() || before.ends_with(": "))
            && (after.is_empty() || after.starts_with("; "))
    };
    !why.is_empty() && note.match_indices(why).any(reason)
}

/// The lines about the plan and the notes, but those that a list or a count says already. With `--verbose` all.
fn notes(a: &ExportArgs, r: &ExportResult) -> Vec<String> {
    let (lines, also) = match &r.run {
        RunTotals::Plain { lines, .. } => (&lines[..], None),
        RunTotals::Stopped { lines, also, .. } => (&lines[..], also.as_ref()),
        RunTotals::Also(s) => (&s.helper_lines[..], Some(s)),
        RunTotals::None => (&[][..], None),
    };
    let mut all = lines.to_vec();
    let current = r.files.iter().filter(|f| f.state == FileState::Current);
    let current = current.filter(|f| f.kind == FileKind::PgPatcher);
    let current = Vec::from_iter(current.map(|f| format!("{JSON_WRITTEN}{} (", f.path.display())));
    // The window's own line for what the totals count, with a button in it.
    let notes = r.notes.iter().filter(|n| !n.contains(": tick "));
    let say = |n: &String| match n.as_str() {
        NO_PBR_SETS => "no PBR sets to derive; no CM folder written".to_string(),
        n if current.iter().any(|c| n.starts_with(c)) => n.replacen("written", "up to date", 1),
        n => n.to_string(),
    };
    if a.verbose {
        all.extend(notes.map(say));
        return all;
    }
    let stays = || r.files.iter().filter(|f| f.is_failure());
    let listed = stays().map(|f| below(out_folder(r), &f.path).to_lowercase());
    let listed: BTreeSet<String> = listed.collect();
    let copies = r.files.iter().filter(|f| f.kind == FileKind::Copy);
    let copies: BTreeSet<String> = copies.map(|f| f.path.display().to_string()).collect();
    let mut whys: Vec<&str> = stays().filter_map(|f| f.why.as_deref()).collect();
    whys.extend(r.omissions.iter().map(|o| o.why.as_str()));
    let mut count = String::new();
    if let Some(s) = also {
        whys.extend(s.sets.iter().map(|n| n.why.as_str()));
        whys.extend(s.error.iter().map(|(_, why, _)| why.as_str()));
        let files = plural(s.copied as usize, "Vanilla file");
        count = format!("{files} copied from the PBR folder");
    }
    let told = |n: &str| {
        let left = n.strip_suffix(NOT_WRITTEN);
        // Any file can be named here, so nothing but the name counts.
        if let Some(file) = left.and_then(|n| n.strip_suffix(": ")) {
            return listed.contains(&file.to_lowercase());
        }
        let copy = n.strip_prefix("copied ").and_then(|n| n.rsplit_once(" → "));
        n == count
            || copy.is_some_and(|(_, to)| copies.contains(to))
            || (n.split_once(" written: ")).is_some_and(|(what, _)| what.ends_with(" JSON"))
            || (also.is_some() && n.starts_with("Also export cancelled "))
            || whys.iter().any(|why| gives(n, why))
    };
    all.extend(notes.filter(|n| !told(n)).map(say));
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::{Cli, Command as Verb};
    use crate::hidden::tests::{broken, good, tell};
    use clap::Parser;
    use engine::also::Phase;
    use engine::command_wire::{RecordFailure, RESULT_SCHEMA};
    use engine::events::EngineEvent;
    use engine::outcome::FileOutcome;
    use std::io::sink;
    use std::sync::Mutex;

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
            target: None,
            target_name: None,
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
            settings: vec![],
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
                target: engine::config::Target::Cs.into(),
                target_name: None,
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
            ("--dry-run", [true, false, false, false]),
            ("--accept-questions", [false, true, false, false]),
            ("--overwrite-foreign", [false, false, true, false]),
            ("--ev", [false, false, false, true]),
            ("--encoder-version", [false, false, false, true]),
        ] {
            let r = request(&args(&[".", flag])).unwrap();
            let got = [r.dry_run, r.accept_questions, r.overwrite_foreign, r.ev];
            assert_eq!(got, want, "{flag}");
        }
        let r = asked(&args(&[
            ".",
            "--jobs",
            "3",
            "--mem-budget",
            "512M",
            "--validate",
            "--ev",
            "--property",
            "Mips,bc7",
            "--property",
            "bc1",
        ]));
        assert_eq!(
            serde_json::to_value(r).unwrap()["flags"],
            serde_json::json!({
                "jobs": 3, "mem_budget": 536870912, "validate": true, "property": ["Mips,bc7", "bc1"]
            })
        );
    }

    fn asked(a: &ExportArgs) -> ExportRequest {
        request(a).unwrap()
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
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }

        fn lines(&self) -> Vec<Value> {
            self.text()
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect()
        }

        fn kinds(&self) -> Vec<String> {
            let kind = |v: &Value| v["kind"].as_str().unwrap().to_string();
            self.lines().iter().map(kind).collect()
        }
    }

    #[test]
    fn settings_include_ev_with_and_without_a_property() {
        for extra in [&[][..], &["--property", "bc7"]] {
            let a = args(&[&[".", "--json", "--ev"][..], extra].concat());
            let (out, err) = (Out::default(), Out::default());
            report(
                &a,
                asked(&a),
                || out.clone(),
                err.clone(),
                |_, _| Ok(CommandResult::Export(Box::new(nothing()))),
            )
            .unwrap();
            let mut expected = vec!["--ev"];
            if !extra.is_empty() {
                expected.push("--property bc7");
            }
            assert_eq!(out.lines()[0]["settings"], serde_json::json!(expected));
            let line = format!("Settings of this run: {}", expected.join(" "));
            assert!(err.text().lines().any(|s| s == line), "{}", err.text());
        }
    }

    #[test]
    fn settings_keep_explicit_zero_and_units() {
        let a = args(&[
            ".",
            "--json",
            "--on-existing",
            "reencode",
            "--overwrite-foreign",
            "--jobs",
            "0",
            "--mem-budget",
            "512M",
            "--validate",
        ]);
        let out = Out::default();
        report(
            &a,
            asked(&a),
            || out.clone(),
            sink(),
            |_, _| Ok(CommandResult::Export(Box::new(nothing()))),
        )
        .unwrap();
        assert_eq!(
            out.lines()[0]["settings"],
            serde_json::json!([
                "--on-existing reencode",
                "--overwrite-foreign",
                "--jobs 0",
                "--mem-budget 512M",
                "--validate"
            ])
        );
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
            let ended = move || assert!(!seen.text().contains("result"));
            let got = report(
                &json,
                asked(&json),
                || out.clone(),
                sink(),
                |_, on| tell(story, ended, on),
            );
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
        let ended = move || assert!(!seen.text().contains("result"));
        let says = vec![
            event(),
            event(),
            done(CommandResult::Export(Box::new(r.clone()))),
        ];
        let got = report(
            &json,
            asked(&json),
            || out.clone(),
            sink(),
            |_, on| tell(good(says, 1), ended, on),
        );
        assert_eq!(got.unwrap(), 1);
        assert_eq!(out.kinds(), ["batch_started", "batch_started", "result"]);
        let mut last = out.lines().pop().unwrap();
        last.as_object_mut().unwrap().remove("kind");
        assert_eq!(last, serde_json::to_value(&r).unwrap());

        let refused = |_, _: &mut dyn FnMut(FromProgram)| Err(HiddenError::Unusable("no".into()));
        let got = report(&json, asked(&json), Out::default, sink(), refused);
        assert_eq!(got.unwrap_err().exit_code(), 2);

        // A cancel before the program was asked for anything.
        for (a, count) in [(&json, 1), (&args(&["."]), 0)] {
            let (out, mut err) = (Out::default(), vec![]);
            let stop = |_, _: &mut dyn FnMut(FromProgram)| Err(HiddenError::Cancelled);
            let got = report(a, asked(a), || out.clone(), &mut err, stop);
            assert_eq!(got.unwrap(), 1);
            assert_eq!(
                err,
                b"sdc: The export was cancelled before it wrote a file\n"
            );
            let said = serde_json::json!({
                "schema": 1, "kind": "error", "exit_code": 1, "message": "The export was cancelled before it wrote a file"
            });
            assert_eq!(out.lines(), vec![said; count]);
        }

        // Without the flag nothing is on stdout.
        let out = Out::default();
        let says = vec![event(), done(CommandResult::Export(Box::new(r)))];
        let plain = args(&["."]);
        let got = report(
            &plain,
            asked(&plain),
            || out.clone(),
            sink(),
            |_, on| tell(good(says, 1), || {}, on),
        );
        assert_eq!((got.unwrap(), out.lines()), (1, vec![]));

        // An answer to something that wasn't asked.
        let says = vec![done(CommandResult::NoCommand(
            "a message is cut off".into(),
        ))];
        let got = report(&json, asked(&json), Out::default, sink(), |_, on| {
            tell(good(says, 3), || {}, on)
        });
        assert_eq!(
            got.unwrap_err().to_string(),
            "tessalith.exe gave no result of an export: a message is cut off"
        );
    }

    const OUT: &str = r"X:\out";

    /// A result of a run of `X:\Mod` into `X:\out`.
    fn ran(run: RunTotals) -> ExportResult {
        ExportResult {
            project: r"X:\Mod".into(),
            roots: vec![OUT.into()],
            run,
            scan: ScanState::From {
                modified: "2026-12-20T10:00:00Z".into(),
            },
            ..nothing()
        }
    }

    fn plain(summary: BatchSummary) -> RunTotals {
        RunTotals::Plain {
            summary: summary.into(),
            lines: vec![],
        }
    }

    /// `BatchStarted` of 9 files, and two sets.
    fn events() -> Vec<EngineEvent> {
        let FromProgram::Event(started) = event() else {
            unreachable!()
        };
        let set = |id: &str| EngineEvent {
            set: Some(format!(r"{OUT}\{id}")),
            kind: EventKind::SetResolved {
                members: vec![],
                pbr: false,
                bake: false,
                recipes: vec![],
                shader: None,
                shader_name: None,
                warnings: vec![],
            },
            ..(*started).clone()
        };
        let sets = [set("textures/a/rock"), set("textures/a/wall")];
        std::iter::once(*started).chain(sets).collect()
    }

    /// What `sdc export X:\Mod <flags>` prints for `r` after a run with `events`.
    fn said(flags: &[&str], events: &[EngineEvent], r: &ExportResult) -> String {
        let a = args(&[&[r"X:\Mod"], flags].concat());
        let summary = summary_of(&a.inputs[0]);
        events.iter().for_each(|e| summary.emit(e));
        text(&a, &summary, r)
    }

    fn file(kind: FileKind, name: &str, state: FileState) -> FileOutcome {
        FileOutcome::new(kind, None, &Path::new(OUT).join(name), state)
    }

    fn block(set: &str, text: &str, fix: &str) -> Issue {
        Issue {
            sets: vec![set.into()],
            text: text.into(),
            fix: fix.into(),
        }
    }

    const DONE_9: &str = "done: 9 converted, 0 up to date, 0 skipped (0 on purpose), 0 failed, validation off, 0 cancelled\n";
    const FIRST: &str = "X:\\Mod: 9 files, 2 sets (2 no shader)\n\n";
    const LAST: &str = "Mesh scan: database from 2026-12-20T10:00:00Z\nExport folder: X:\\out\nAdd --verbose for a line per file, or --json for every event.\n";

    fn nine() -> BatchSummary {
        BatchSummary {
            converted: 9,
            ..Default::default()
        }
    }

    #[test]
    fn a_clean_project() {
        use FileState::{Created, Current, Replaced};
        let r = ExportResult {
            files: vec![
                file(FileKind::Dds, "a.dds", FileState::Written),
                file(FileKind::CsSkin, "b.json", Current),
                file(FileKind::CsSkin, "a.json", Created),
                file(FileKind::PgPatcher, "Mod.json", Replaced),
                file(FileKind::CsSkin, "c.json", Current),
            ],
            // Those of a mod without a sdc.toml.
            choices: (10..99)
                .map(|i| Choice {
                    key: format!("textures/architecture/whiterun/wrwalls{i}_n.png"),
                    field: "subtype".into(),
                    value: Some("normal".into()),
                })
                .collect(),
            // What the window lists of a good export says nothing the counts don't.
            notes: vec![
                r"PGPatcher JSON written: X:\out\Mod.json (3 entries)".into(),
                "2 kept from an older encode version: tick Re-encode every output (Tools) to encode them again".into(),
            ],
            ..ran(plain(nine()))
        };
        let t = said(&[], &events(), &r);
        let json = "JSON files: PGPatcher 1 replaced; CS skin 1 created, 2 up to date\n\n";
        let chosen = (10..15).map(|i| {
            format!("  textures/architecture/whiterun/wrwalls{i}_n.png: subtype = \"normal\"\n")
        });
        let chosen = String::from_iter(chosen);
        assert_eq!(
            t,
            format!(
                "{FIRST}{DONE_9}\n{json}Chosen for this run, not saved (89):\n{chosen}  and 84 more; --verbose lists them\n\n{LAST}"
            )
        );
        assert!(t.len() < 2048, "{}", t.len());
    }

    /// The set is named in front where the text doesn't name it. A failed plan is its own block, and is said once.
    #[test]
    fn what_stops_an_export() {
        let mut r = ExportResult {
            exit_code: 1,
            message: Some("Nothing was exported: correct what blocks the export".into()),
            blocks: vec![
                block("a/rock", "a/rock has no normal", "In sdc.toml, do this"),
                block(
                    "a/wall",
                    "two files on one path",
                    "In sdc-project.toml, do that",
                ),
            ],
            ..ran(RunTotals::None)
        };
        assert_eq!(
            said(&[], &[], &r),
            "sdc: Nothing was exported: correct what blocks the export\n\nBlocks (2):\n  a/rock has no normal\n    Fix: In \
             sdc.toml, do this\n  a/wall: two files on one path\n    Fix: In sdc-project.toml, do that\n\nMesh scan: \
             database from 2026-12-20T10:00:00Z\n"
        );
        r.exit_code = 3;
        r.blocks = vec![general("Planning failed: no space", "Make room")];
        r.message = Some("Planning failed: no space".into());
        r.scan = ScanState::None;
        assert_eq!(
            said(&[], &[], &r),
            "sdc: Nothing was exported\n\nBlocks (1):\n  Planning failed: no space\n    Fix: Make room\n\nMesh scan: none. The \
             choices it helps with were made without it: shaders, alpha, Tree Anim subsurface, entries for statics\n"
        );
        // Of a project that wasn't looked at there is no more to say.
        let r = ExportResult {
            exit_code: 2,
            message: Some("The export stops: no export folder is chosen".into()),
            ..nothing()
        };
        assert_eq!(
            said(&[], &[], &r),
            "sdc: The export stops: no export folder is chosen\n"
        );
    }

    fn general(text: &str, fix: &str) -> Issue {
        Issue {
            sets: vec![],
            ..block("", text, fix)
        }
    }

    #[test]
    fn questions_open_and_accepted() {
        let ask = block(
            "a/rock",
            "a/rock.png: its type is not known",
            "In sdc.toml, write subtype",
        );
        let mut r = ExportResult {
            exit_code: 1,
            message: Some(
                "Nothing was exported: questions are open. Answer them, or pass --accept-questions"
                    .into(),
            ),
            questions: vec![ask],
            ..ran(RunTotals::None)
        };
        assert_eq!(
            said(&[], &[], &r),
            "sdc: Nothing was exported: questions are open. Answer them, or pass --accept-questions\n\nQuestions (1):\n  \
             a/rock.png: its type is not known\n    Fix: In sdc.toml, write subtype\n\nMesh scan: database from \
             2026-12-20T10:00:00Z\n"
        );
        r.message = None;
        let waits = Unmade {
            why: Why::NotConverted,
            input: Some(r"X:\Mod\a\rock.png".into()),
            output: Some(r"X:\out\a\rock.dds".into()),
            code: None,
            reason: "unknown suffix: assign a type with --set file:<path>.subtype=<type> or a [files] entry"
                .into(),
        };
        r.run = plain(BatchSummary {
            converted: 8,
            skipped: 1,
            unmade: vec![waits],
            ..Default::default()
        });
        let t = said(&["--accept-questions"], &events(), &r);
        assert_eq!(
            t,
            format!(
                "sdc: Not everything was exported: 1 texture without a decision\n\nQuestions accepted (1):\n  a/rock.png: its type \
                 is not known\n\n{FIRST}Not converted (1):\n  a/rock.png: unknown suffix: set its subtype in a [files] entry of \
                 sdc.toml\n\ndone: 8 converted, 0 up to date, 1 skipped (0 on purpose), 0 failed, validation off, 0 cancelled\n\n\
                 {LAST}"
            )
        );
    }

    /// Note RL, with the texts as the program gives them: the set is named in front, for the text's own path has other
    /// slashes. Catches a fix that goes with the accepted question, and a note that is taken for one a list has.
    #[test]
    fn a_slot_path_question_and_the_note_without_a_scan() {
        const SKIPS: &str = "PGPatcher skips a mesh when one texture is missing. This project writes steel_rmaos.dds at \
             textures\\pbr\\armor\\steel_rmaos.dds.";
        const SET: &str = "textures/armor/steel";
        let text = format!(
            r"Slot 8: no file at textures\armor\steel_rmaos.dds. The scan of 2026-12-20 knows none, and {SKIPS}"
        );
        let fix = r#"In sdc-project.toml, in the [[sets]] table with id = "textures/armor/steel" (add it if there is none), set slot8 = 'textures\pbr\armor\steel_rmaos.dds'; or, when the path is right, add { code = "SLOT-PATH-MISSING", subject = "set:textures/armor/steel", sentence = 'slot 8: textures\armor\steel_rmaos.dds' } to the list intended in [project]; or pass --accept-questions, which changes no setting"#;
        let why =
            "Nothing was exported: questions are open. Answer them, or pass --accept-questions";
        let open = ExportResult {
            exit_code: 1,
            message: Some(why.into()),
            questions: vec![block(SET, &text, fix)],
            ..ran(RunTotals::None)
        };
        let scan = "Mesh scan: database from 2026-12-20T10:00:00Z\n";
        let row = format!("  {SET}: {text}\n");
        let fix = format!("    Fix: {fix}\n");
        let want = format!("sdc: {why}\n\nQuestions (1):\n{row}{fix}\n{scan}");
        assert_eq!(said(&[], &[], &open), want);

        let accepted = ExportResult {
            exit_code: 0,
            message: None,
            run: plain(nine()),
            ..open
        };
        let t = said(&["--accept-questions"], &events(), &accepted);
        let list = format!("Questions accepted (1):\n{row}\n");
        assert_eq!(t, format!("{list}{FIRST}{DONE_9}\n{LAST}"));
        let t = said(&["--accept-questions", "--verbose"], &[], &accepted);
        let list = format!("Questions accepted (1):\n{row}{fix}\n");
        assert!(t.starts_with(&list), "{t}");

        let note = format!(
            r"{SET}: Slot 8 names textures\armor\steel_rmaos.dds, which wasn't checked against the other mods. {SKIPS}"
        );
        let r = ExportResult {
            notes: vec![note.clone()],
            scan: ScanState::None,
            ..ran(plain(nine()))
        };
        for flags in [&[][..], &["--verbose"]] {
            let t = said(flags, &events(), &r);
            assert!(t.contains(&format!("Notes (1):\n  {note}\n\n")), "{t}");
        }
    }

    /// After an update of Tessalith. The window's own line names a tick, so the totals say it alone. Catches a way that is
    /// taken out, as before the command had the flag.
    #[test]
    fn files_of_an_older_version_name_the_flag() {
        let summary = BatchSummary {
            up_to_date: 2,
            kept_older_encode: 2,
            ..nine()
        };
        let r = ExportResult {
            notes: vec![
                "2 kept from an older encode version: tick Re-encode every output (Tools) to encode them again".into(),
            ],
            ..ran(plain(summary))
        };
        let done = "done: 9 converted, 2 up to date, 0 skipped (0 on purpose), 0 failed, validation off, 0 cancelled, \
                    2 kept from an older encode version (--ev re-encodes)\n";
        assert_eq!(said(&[], &events(), &r), format!("{FIRST}{done}\n{LAST}"));
        let t = said(&["--verbose"], &events(), &r);
        assert!(t.contains(done), "{t}");
    }

    #[test]
    fn kept_files_name_the_flag() {
        let kept = not_written::existing(Path::new(r"X:\out\a.dds"));
        let why = kept.reason.to_string();
        let r = ExportResult {
            exit_code: 1,
            files: vec![
                file(FileKind::Dds, "a.dds", FileState::Kept).because(&*why),
                file(FileKind::PgPatcher, "Mod.json", FileState::Kept).because(&*why),
            ],
            notes: vec![
                format!(r"X:\out\Mod.json kept as edited outside Tessalith ({why})"),
                format!("Mod.json: {NOT_WRITTEN}"),
                format!("old.dds: {NOT_WRITTEN}"),
            ],
            ..ran(plain(BatchSummary {
                skipped: 1,
                not_written: vec![kept],
                ..nine()
            }))
        };
        let done = "done: 9 converted, 0 up to date, 1 skipped (0 on purpose), 0 failed, validation off, 0 cancelled\n";
        let of = |hint: &str| {
            format!(
                "sdc: Not everything was exported: 2 files kept\n\n{FIRST}{done}Not written (1):\n  X:\\out\\a.dds: exists, and \
                 Tessalith has no record of writing it\n{hint}\n\nJSON files kept (1):\n  Mod.json: exists, and Tessalith has no \
                 record of writing it\n{hint}\n\nJSON files: PGPatcher 1 kept\n\nNotes (1):\n  old.dds: not written by this \
                 export; kept as it is\n\n{LAST}"
            )
        };
        assert_eq!(
            said(&[], &events(), &r),
            of("run again with --overwrite-foreign")
        );
        // It had the flag, so the flag alone is no advice.
        assert_eq!(
            said(&["--overwrite-foreign"], &events(), &r),
            of(STILL_KEPT_HINT)
        );
    }

    #[test]
    fn what_the_json_files_lack() {
        let failed = file(FileKind::CsSkin, "h.csskin.json", FileState::Failed);
        let r = ExportResult {
            exit_code: 1,
            files: vec![
                failed.because("disk full"),
                file(FileKind::PgPatcher, "Mod.json", FileState::Created),
            ],
            omissions: vec![
                Omission::failure(FileKind::PgPatcher, "a/rock", "rock_n.dds is not exported"),
                Omission {
                    failure: false,
                    ..Omission::failure(FileKind::CsSkin, "a/wall", "left out of this export")
                },
            ],
            record_failures: vec![RecordFailure {
                path: r"X:\out\Mod.json".into(),
                why: "another Tessalith writes the records".into(),
            }],
            choices: vec![
                Choice {
                    key: "a/rock_n.png".into(),
                    field: "subtype".into(),
                    value: Some("normal".into()),
                },
                Choice {
                    key: "a/wall.png".into(),
                    field: "format".into(),
                    value: None,
                },
            ],
            skipped_settings: vec!["sdc-project.toml: skipped \"colour = 5\": unknown key".into()],
            notes: vec![
                r"X:\out\h.csskin.json: hair JSON not written: disk full".into(),
                "Settings were not read, defaults are used: gui.toml: no".into(),
            ],
            recovery: vec![r"X:\r\one.toml".into()],
            recovery_unread: vec![r"X:\r\two.toml".into()],
            nif_drafts: vec![r"X:\Mod\_sdc\nif-edits\a.sdc-nifedit.toml".into()],
            changed_on_disk: vec![r"X:\Mod\sdc.toml".into()],
            scan: ScanState::OtherVersion,
            ..ran(plain(nine()))
        };
        assert_eq!(
            said(&[], &events(), &r),
            format!(
                "sdc: Not everything was exported: 1 file failed, 1 set left out, 1 file not recorded\n\n{FIRST}{DONE_9}\n\
                 JSON files failed (1):\n  h.csskin.json: disk full\n\n\
                 JSON files: PGPatcher 1 created; CS skin 1 failed\n\n\
                 Sets left out (1):\n  a/rock: PGPatcher: rock_n.dds is not exported\n\n\
                 Sets left out on purpose: 1 (--verbose lists them)\n\n\
                 Written, but not recorded (1):\n  X:\\out\\Mod.json: another Tessalith writes the records\nthe next export takes \
                 these files for someone else's and keeps them\n\n\
                 Chosen for this run, not saved (2):\n  a/rock_n.png: subtype = \"normal\"\n  a/wall.png: no format\n\n\
                 Settings skipped (1):\n  sdc-project.toml: skipped \"colour = 5\": unknown key\n\n\
                 Changed on disk during the export, which used the text from before (1):\n  X:\\Mod\\sdc.toml\n\n\
                 Crash backups that wait for the window (1):\n  X:\\r\\one.toml\n\n\
                 Crash backups that can't be read (1):\n  X:\\r\\two.toml\n\n\
                 Mesh edits that are not exported (1):\n  X:\\Mod\\_sdc\\nif-edits\\a.sdc-nifedit.toml\n\n\
                 Notes (1):\n  Settings were not read, defaults are used: gui.toml: no\n\n\
                 Mesh scan: database from another version of Tessalith, not read. The choices it helps with were made without it: \
                 shaders, alpha, Tree Anim subsurface, entries for statics\nExport folder: X:\\out\n{MORE}"
            )
        );
    }

    #[test]
    fn a_cancelled_export() {
        let json = file(FileKind::PgPatcher, "Mod.json", FileState::Cancelled);
        let r = ExportResult {
            exit_code: 1,
            message: Some("The export was cancelled".into()),
            files: vec![json.because("the export did not finish")],
            ..ran(plain(BatchSummary {
                converted: 8,
                cancelled: vec![r"X:\Mod\a\rock.png".into()],
                cancelled_to: vec![(r"X:\Mod\a\rock.png".into(), r"X:\out\a\rock.dds".into())],
                ..Default::default()
            }))
        };
        assert_eq!(
            said(&[], &events(), &r),
            format!(
                "sdc: The export was cancelled\n\n{FIRST}Cancelled (1):\n  a/rock.png -> a/rock.dds\n\ndone: 8 converted, 0 up to \
                 date, 0 skipped (0 on purpose), 0 failed, validation off, 1 cancelled\n\nJSON files cancelled (1):\n  Mod.json: \
                 the export did not finish\n\nJSON files: PGPatcher 1 cancelled\n\n{LAST}"
            )
        );
    }

    fn stopped_in_vanilla() -> AlsoSummary {
        AlsoSummary {
            phases: vec![(Phase::Pbr, nine()), (Phase::Vanilla, Default::default())],
            copied: 2,
            sets: vec![],
            folders: ["PBR", "Vanilla", "CM"].map(|f| Path::new(OUT).join(f)),
            notes: vec!["said twice".into()],
            helper_lines: vec!["a helper line".into()],
            cancelled_after: None,
            error: Some((Phase::Vanilla, "manifest: no space".into(), 3)),
            unmade: vec![Unmade {
                why: Why::NotRun,
                input: Some(r"X:\Mod\a\rock.png".into()),
                output: Some(r"X:\out\Vanilla\a\rock.dds".into()),
                code: None,
                reason: "not started".into(),
            }],
            not_run: vec![Phase::Cm],
        }
    }

    #[test]
    fn an_also_export_stopped_in_vanilla() {
        let r = ExportResult {
            exit_code: 3,
            message: Some("The Vanilla phase failed: manifest: no space".into()),
            roots: ["PBR", "Vanilla", "CM"]
                .map(|f| Path::new(OUT).join(f))
                .into(),
            notes: vec![
                "said twice".into(),
                "2 Vanilla files copied from the PBR folder".into(),
                "Also export: the Vanilla phase failed (exit 3): manifest: no space".into(),
            ],
            ..ran(RunTotals::Also(stopped_in_vanilla().into()))
        };
        let last = LAST.replace(r"X:\out", r"X:\out\PBR, X:\out\Vanilla, X:\out\CM");
        assert_eq!(
            said(&[], &events(), &r),
            format!(
                "sdc: The Vanilla phase failed: manifest: no space\n\n{FIRST}Not run (1):\n  a/rock.png -> Vanilla/a/rock.dds\n\n\
                 copied: 2 vanilla files from the PBR folder\nStopped: an error ended the export in the Vanilla folder. The CM \
                 folder did not run. Totals are partial.\n{DONE_9}\nNotes (2):\n  a helper line\n  said twice\n\n{last}"
            )
        );
    }

    /// An engine error or a panic leaves lists and no totals, unless the folders of an Also export were done.
    #[test]
    fn a_fatal_end() {
        let stopped = |also| RunTotals::Stopped {
            exit_code: 3,
            message: "internal error".into(),
            unmade: vec![],
            lines: vec!["a line of the plan".into()],
            also,
        };
        let mut r = ExportResult {
            exit_code: 3,
            message: Some("internal error".into()),
            ..ran(stopped(None))
        };
        let start = "sdc: internal error\n\n";
        let notes = "Notes (1):\n  a line of the plan\n\n";
        assert_eq!(said(&[], &events(), &r), format!("{start}{notes}{LAST}"));
        let also = AlsoSummary {
            error: None,
            not_run: vec![],
            unmade: vec![],
            copied: 0,
            ..stopped_in_vanilla()
        };
        r.run = stopped(Some(also.into()));
        let t = said(&[], &events(), &r);
        assert_eq!(t, format!("{start}{FIRST}{DONE_9}\n{notes}{LAST}"));
    }

    fn planned(kind: FileKind, name: &str, state: OutputState) -> PlannedFile {
        PlannedFile {
            kind,
            phase: Phase::Pbr,
            set: None,
            source: None,
            root: OUT.into(),
            output: Path::new(OUT).join(name),
            state,
        }
    }

    fn dry() -> ExportResult {
        use OutputState::{Current, DecidedByRun, Failed, Kept, NotMade, WillWrite};
        let entry = |set: &str, entry: Option<Value>, why: Option<&str>| EntryPreview {
            set: set.into(),
            failed: set == "a/wall",
            entry,
            why: why.map(Into::into),
        };
        let undecided = NotMade {
            code: Some(engine::codes::Code::SugLowConfidence),
            reason: "no type".into(),
            failed: false,
        };
        ExportResult {
            dry_run: true,
            planned: vec![
                planned(FileKind::Dds, "a.dds", WillWrite { exists: false }),
                planned(FileKind::Dds, "b.dds", WillWrite { exists: true }),
                planned(FileKind::Dds, "c.dds", Current),
                planned(
                    FileKind::Dds,
                    "d.dds",
                    Kept("changed since Tessalith wrote it".into()),
                ),
                planned(FileKind::Dds, "e.dds", undecided),
                planned(
                    FileKind::Hair,
                    "h.json",
                    DecidedByRun("its text is made from a.dds".into()),
                ),
                planned(FileKind::PgPatcher, "Mod.json", WillWrite { exists: false }),
                planned(
                    FileKind::CsSkin,
                    "s.json",
                    Failed("it can't be read".into()),
                ),
            ],
            entries: vec![
                entry(
                    "a/rock",
                    Some(serde_json::json!({"match_normal": "rock"})),
                    None,
                ),
                entry("a/wall", None, Some("wall_n.dds is not exported")),
                entry("a/leaf", None, Some("statics = never")),
            ],
            ..ran(RunTotals::None)
        }
    }

    /// Catches a plan that ends with 1 and doesn't say why at its start.
    #[test]
    fn a_dry_run() {
        let r = ExportResult {
            exit_code: 1,
            ..dry()
        };
        let short = "The export would not be whole: 1 file kept, 1 file not made, 1 file failing, 1 set without a PGPatcher \
                     entry";
        let plan = "Plan: DDS 1 to create, 1 to replace, 1 up to date, 1 kept, 1 not made; PGPatcher 1 to create; CS skin 1 \
                    failing; hair 1 decided by the run; 1 PGPatcher entry";
        let body = format!(
            "X:\\Mod: dry run, nothing was written\n\n\
             Would be kept (1):\n  d.dds: changed since Tessalith wrote it\nrun again with --overwrite-foreign\n\n\
             Would not be made (1):\n  e.dds: SUG-LOW-CONFIDENCE no type\n\n\
             Would fail (1):\n  s.json: it can't be read\n\n\
             Decided by the run (1):\n  h.json: its text is made from a.dds\ndecided by the run: only the finished textures show \
             whether such a file is written or stays as it is\n\n\
             Sets without a PGPatcher entry (1):\n  a/wall: wall_n.dds is not exported\n\n\
             {plan}\n\nSets left out on purpose: 1 (--verbose lists them)\n\n{LAST}"
        );
        assert_eq!(
            said(&["--dry-run"], &[], &r),
            format!("sdc: {short}\n\n{body}")
        );

        let open = "Questions are open. Answer them, or pass --accept-questions";
        let r = ExportResult {
            message: Some(open.into()),
            ..r
        };
        let t = said(&["--dry-run"], &[], &r);
        assert_eq!(t, format!("sdc: {open}\n{short}\n\n{body}"));

        // Nothing is wrong and nothing hangs on the run, so only the counts are left.
        let mut r = dry();
        r.planned
            .retain(|f| matches!(plan_state(f, None).0, "to create" | "to replace"));
        r.entries.truncate(1);
        assert_eq!(
            said(&["--dry-run"], &[], &r),
            format!(
                "X:\\Mod: dry run, nothing was written\n\nPlan: DDS 1 to create, 1 to replace; PGPatcher 1 to create; 1 PGPatcher \
                 entry\n\n{LAST}"
            )
        );
    }

    #[test]
    fn verbose_lists_everything() {
        let t = said(&["--dry-run", "--verbose"], &[], &dry());
        for part in [
            "To create (2):\n  a.dds\n  Mod.json\n\nTo replace (1):\n  b.dds\n\nUp to date (1):\n  c.dds\n\n",
            "PGPatcher entries (1):\n  a/rock: {\"match_normal\":\"rock\"}\n\n",
            "Sets left out on purpose (1):\n  a/leaf: PGPatcher: statics = never\n\n",
        ] {
            assert!(t.contains(part), "{part}\n{t}");
        }
        assert!(!t.contains(MORE), "{t}");

        // The files were printed as they came, so the totals follow, with what the result alone knows.
        let r = ExportResult {
            validated: true,
            files: vec![
                file(FileKind::Dds, "a.dds", FileState::Written),
                file(FileKind::PgPatcher, "Mod.json", FileState::Created),
            ],
            omissions: vec![Omission {
                failure: false,
                ..Omission::failure(FileKind::CsSkin, "a/wall", "left out of this export")
            }],
            notes: vec![r"PGPatcher JSON written: X:\out\Mod.json (3 entries)".into()],
            ..ran(plain(nine()))
        };
        let done = DONE_9.replace("validation off", "0 failed validation");
        let last = LAST.replace(MORE, "");
        assert_eq!(
            said(&["--verbose"], &events(), &r),
            format!(
                "{done}\nJSON files created (1):\n  Mod.json: PGPatcher\n\nJSON files: PGPatcher 1 created\n\nSets left out on \
                 purpose (1):\n  a/wall: CS skin: left out of this export\n\nNotes (1):\n  PGPatcher JSON written: \
                 X:\\out\\Mod.json (3 entries)\n\n{last}"
            )
        );
    }

    /// Each list of the export's own, with 23 rows; that of the choices stops at five.
    #[test]
    fn lists_stop_at_twenty_but_not_with_verbose() {
        fn many<T>(of: impl Fn(String) -> T) -> Vec<T> {
            (0..23).map(|i| of(format!("{i:02}"))).collect()
        }
        let of_run = ExportResult {
            exit_code: 1,
            files: [FileState::Kept, FileState::Failed, FileState::Cancelled]
                .into_iter()
                .flat_map(|s| many(|i| file(FileKind::Hair, &i, s).because(format!("why {i}"))))
                .collect(),
            omissions: many(|i| Omission::failure(FileKind::Hair, &i, "lost")),
            record_failures: many(|i| RecordFailure {
                path: i.into(),
                why: "no".into(),
            }),
            choices: many(|key| Choice {
                key,
                field: "f".into(),
                value: None,
            }),
            skipped_settings: many(|i| i),
            notes: many(|i| format!("note {i}")),
            recovery: many(PathBuf::from),
            recovery_unread: many(PathBuf::from),
            nif_drafts: many(PathBuf::from),
            questions: many(|i| general(&i, "f")),
            ..ran(plain(nine()))
        };
        let of_plan = ExportResult {
            exit_code: 1,
            blocks: many(|i| general(&i, "f")),
            planned: many(|i| planned(FileKind::Dds, &i, OutputState::Kept("no".into()))),
            entries: many(|set| EntryPreview {
                set,
                entry: None,
                why: Some("no".into()),
                failed: true,
            }),
            ..dry()
        };
        for (r, lists) in [(of_run, 12), (of_plan, 3)] {
            let t = said(&[], &events(), &r);
            assert_eq!(t.matches(" (23):\n").count(), lists, "{t}");
            let chosen = usize::from(!r.choices.is_empty());
            let more = |line: &str| t.matches(line).count();
            assert_eq!(more("\n  and 3 more\n"), lists - chosen, "{t}");
            let of_choices = more("\n  04: no f\n  and 18 more; --verbose lists them\n");
            assert_eq!(of_choices, chosen, "{t}");
            assert!(!t.contains("22"), "{t}");
            let t = said(&["--verbose"], &events(), &r);
            assert_eq!(t.matches(" (23):\n").count(), lists, "{t}");
            assert!(!t.contains(" more"), "{t}");
        }
    }

    /// Catches a count of outputs: each folder of an Also export lists the texture again.
    #[test]
    fn a_texture_that_waits_in_three_folders_is_one_texture() {
        let waits = |folder: &str| Unmade {
            why: Why::NotConverted,
            input: Some(r"X:\Mod\a\rock.png".into()),
            output: Some(Path::new(OUT).join(folder).join("a/rock.dds")),
            code: None,
            reason: "no type".into(),
        };
        let phase = |phase, folder| {
            let unmade = vec![waits(folder)];
            (phase, BatchSummary { unmade, ..nine() })
        };
        let also = AlsoSummary {
            phases: vec![
                phase(Phase::Pbr, "PBR"),
                phase(Phase::Vanilla, "Vanilla"),
                phase(Phase::Cm, "CM"),
            ],
            error: None,
            not_run: vec![],
            unmade: vec![],
            ..stopped_in_vanilla()
        };
        let r = ExportResult {
            exit_code: 1,
            ..ran(RunTotals::Also(also.into()))
        };
        assert_eq!(
            why(&r).unwrap(),
            "Not everything was exported: 1 texture without a decision"
        );
    }

    /// The program names files by the whole paths it was sent. Catches a list that shows them whole, as the folder was typed
    /// `.` or `Mod`.
    #[test]
    fn lists_show_files_below_a_project_typed_as_a_relative_path() {
        let a = args(&["src"]);
        let sent = asked(&a);
        let skip = EngineEvent {
            path: Some(sent.folder.join("a/rock.png").display().to_string()),
            kind: EventKind::Warning(engine::codes::Warning::new(
                engine::codes::Code::CfgUnavailable,
                "no",
            )),
            ..events().remove(0)
        };
        let r = ExportResult {
            project: sent.folder.clone(),
            ..ran(plain(nine()))
        };
        let done = FromProgram::Result(Box::new(CommandResult::Export(Box::new(r))));
        let says = vec![FromProgram::Event(Box::new(skip)), done];
        let mut err = vec![];
        let got = report(&a, sent, sink, &mut err, |_, on| {
            tell(good(says, 0), || {}, on)
        });
        assert_eq!(got.unwrap(), 0);
        let err = String::from_utf8(err).unwrap();
        assert!(err.contains("\n  a/rock.png: no\n"), "{err}");
    }

    /// A borrowed copy is no JSON file.
    #[test]
    fn copies_are_named_in_the_title() {
        let r = ExportResult {
            files: vec![
                file(FileKind::PgPatcher, "Mod.json", FileState::Created),
                file(FileKind::Copy, "a.dds", FileState::Created),
            ],
            ..ran(plain(nine()))
        };
        let t = said(&[], &events(), &r);
        let line = "\nJSON files and copies: PGPatcher 1 created; borrowed copies 1 created\n";
        assert!(t.contains(line), "{t}");
    }

    /// Catches advice that is left in a question because its file's name must stay.
    #[test]
    fn a_question_quotes_the_engine_in_the_words_of_the_command() {
        let own = "a --allow CFG-UNAVAILABLE.png: CFG-UNAVAILABLE: x is unavailable under Vanilla; accept the fallback y with";
        let path = r"X:\a --allow CFG-UNAVAILABLE\b.dds: a folder has this name";
        let r = ExportResult {
            exit_code: 1,
            message: Some("no".into()),
            blocks: vec![general(path, "f")],
            questions: vec![general(&format!("{own} --allow CFG-UNAVAILABLE"), "f")],
            ..ran(RunTotals::None)
        };
        let t = said(&[], &[], &r);
        let ours = "allow = [\"CFG-UNAVAILABLE\"] in its [files] entry of sdc.toml";
        for row in [path, &format!("{own} {ours}")] {
            assert!(
                t.contains(&format!("\n  {row}\n    Fix: f\n")),
                "{row}\n{t}"
            );
        }
    }

    /// The advice is exchanged before a name stands beside it. Catches an exchange over the finished text.
    #[test]
    fn a_folder_named_like_advice_keeps_its_name() {
        let r = ExportResult {
            project: r"X:\A or --set".into(),
            roots: vec![r"X:\out (--allow CFG-UNAVAILABLE)".into()],
            ..ran(plain(nine()))
        };
        let a = args(&[r"X:\A or --set"]);
        let summary = summary_of(&a.inputs[0]);
        events().iter().for_each(|e| summary.emit(e));
        let t = text(&a, &summary, &r);
        assert!(t.starts_with("X:\\A or --set: 9 files"), "{t}");
        let out = "\nExport folder: X:\\out (--allow CFG-UNAVAILABLE)\n";
        assert!(t.contains(out), "{t}");
    }

    /// The event offers it for every code, and the list after the run knows. Catches an `allow` that can't help, such as
    /// for a type the target has no fallback for.
    #[test]
    fn a_blocked_file_is_offered_allow_only_where_it_helps() {
        let blocked = |then: &str| format!("blocked by CFG-UNAVAILABLE; {then}");
        let skip = EngineEvent {
            path: Some("a.png".into()),
            kind: EventKind::FileSkipped {
                kind: engine::events::SkipKind::Blocked,
                code: Some(engine::codes::Code::CfgUnavailable),
                reason: blocked("acknowledge with --allow <code> or change the setting"),
                check_passed: None,
                not_written: None,
            },
            ..events().remove(0)
        };
        assert_eq!(
            each_line().line(&skip).unwrap(),
            format!(
                "skip  a.png: CFG-UNAVAILABLE {}",
                blocked("change the setting")
            )
        );
        let row = |name: &str, then: &str| Unmade {
            why: Why::NotConverted,
            input: Some(Path::new(r"X:\Mod").join(name)),
            output: None,
            code: Some(engine::codes::Code::CfgUnavailable),
            reason: blocked(then),
        };
        let r = ExportResult {
            exit_code: 1,
            ..ran(plain(BatchSummary {
                skipped: 2,
                unmade: vec![
                    row("a.png", "change the setting"),
                    row(
                        "b.png",
                        "acknowledge with --allow <code> or change the setting",
                    ),
                ],
                ..nine()
            }))
        };
        let t = said(&["--verbose"], &[], &r);
        let helps = "acknowledge with allow = [\"<code>\"] in its [files] entry of sdc.toml or change the setting";
        for part in [
            "\nNot converted (2):\n",
            &format!(
                "\n  a.png: CFG-UNAVAILABLE {}\n",
                blocked("change the setting")
            ),
            &format!("\n  b.png: CFG-UNAVAILABLE {}\n", blocked(helps)),
        ] {
            assert!(t.contains(part), "{part}\n{t}");
        }
    }
    /// Files that wait when the cancel comes, a stopped run's rest and a folder that can't be read have no event. Catches a
    /// `--verbose` that only counts them, and one that cuts the list.
    #[test]
    fn verbose_names_the_files_that_have_no_event() {
        let a = args(&["src", "--verbose"]);
        let folder = asked(&a).folder;
        let file = |i: i32, end: &str| format!("{i:02}.{end}");
        let input = |i| folder.join(file(i, "png"));
        let unread = Unmade {
            why: Why::Unreadable,
            input: None,
            output: None,
            code: None,
            reason: r"X:\Mod\b: no access".into(),
        };
        let r = ExportResult {
            exit_code: 1,
            project: folder.clone(),
            ..ran(plain(BatchSummary {
                cancelled: (0..23).map(input).collect(),
                cancelled_to: (0..23)
                    .map(|i| (input(i), Path::new(OUT).join(file(i, "dds"))))
                    .collect(),
                unmade: vec![unread],
                ..Default::default()
            }))
        };
        let done = FromProgram::Result(Box::new(CommandResult::Export(Box::new(r))));
        let started = events()
            .into_iter()
            .map(|e| FromProgram::Event(Box::new(e)));
        let story = good(started.chain([done]).collect(), 1);
        let mut err = vec![];
        let got = report(&a, asked(&a), sink, &mut err, |_, on| {
            tell(story, || {}, on)
        });
        assert_eq!(got.unwrap(), 1);
        let t = String::from_utf8(err).unwrap();
        for i in 0..23 {
            let row = format!("\n  {} -> {}\n", file(i, "png"), file(i, "dds"));
            assert!(t.contains(&row), "{row}\n{t}");
        }
        assert!(t.contains("\nCancelled (23):\n"), "{t}");
        assert!(
            t.contains("Could not be read (1):\n  X:\\Mod\\b: no access\n"),
            "{t}"
        );
        assert!(!t.contains(" more\n"), "{t}");
    }
    /// A project with nothing but DDS files has no file to write. Catches a plan told from its files, which printed one
    /// empty line; and a stop before the plan is none.
    #[test]
    fn a_plan_without_files_is_a_plan() {
        let mut r = dry();
        r.planned.clear();
        r.entries.clear();
        assert_eq!(
            said(&["--dry-run"], &[], &r),
            format!("X:\\Mod: dry run, nothing was written\n\nPlan: no files\n\n{LAST}")
        );
        r.exit_code = 1;
        r.message = Some(CANCELLED.into());
        let t = said(&["--dry-run"], &[], &r);
        assert_eq!(t, "sdc: The export was cancelled before it wrote a file\n");
    }

    /// Catches `convert`'s sentence, by which the JSON file that was kept is up to date too.
    #[test]
    fn current_textures_are_not_every_output() {
        let kept = file(FileKind::PgPatcher, "Mod.json", FileState::Kept);
        let r = ExportResult {
            exit_code: 1,
            files: vec![kept.because("changed since Tessalith wrote it")],
            ..ran(plain(BatchSummary {
                up_to_date: 9,
                ..Default::default()
            }))
        };
        let t = said(&[], &events(), &r);
        let line =
            "\nNothing to do: every texture is up to date.\ndone: 0 converted, 9 up to date, ";
        assert!(t.contains(line), "{t}");
    }
    /// Catches a note that is dropped for a part of a name: a file called like the count of copies, and one whose name
    /// another file's begins with.
    #[test]
    fn only_a_note_that_was_told_is_dropped() {
        let unwritten = |name: &str| format!("{name}: {NOT_WRITTEN}");
        let kept = file(
            FileKind::ComplexMaterial,
            r"PBR\old.dds.json",
            FileState::Kept,
        );
        let r = ExportResult {
            exit_code: 1,
            roots: ["PBR", "Vanilla", "CM"]
                .map(|f| Path::new(OUT).join(f))
                .into(),
            files: vec![
                kept.because("no record"),
                file(FileKind::Copy, r"PBR\c.dds", FileState::Created),
            ],
            notes: vec![
                "2 Vanilla files copied from the PBR folder".into(),
                format!(r"copied X:\a.dds → {OUT}\PBR\c.dds"),
                format!(r"{OUT}\PBR\old.dds.json kept as edited outside Tessalith (no record)"),
                unwritten("PBR/OLD.dds.json"),
                unwritten("PBR/old.dds"),
                unwritten("PBR/textures/copied rock.dds"),
                unwritten("PBR/textures/no record"),
            ],
            ..ran(RunTotals::Also(
                AlsoSummary {
                    error: None,
                    not_run: vec![],
                    unmade: vec![],
                    helper_lines: vec![],
                    ..stopped_in_vanilla()
                }
                .into(),
            ))
        };
        let t = said(&[], &events(), &r);
        let left = [
            "PBR/old.dds",
            "PBR/textures/copied rock.dds",
            "PBR/textures/no record",
        ];
        let left = left.map(|name| format!("  {}\n", unwritten(name)));
        let notes = format!("\nNotes (3):\n{}\n", left.concat());
        assert!(t.contains(&notes), "{t}");
    }

    /// D354. Catches a reason found in the name of the export folder.
    #[test]
    fn a_folder_named_like_a_reason_keeps_the_notes_about_its_files() {
        const WHY: &str = "changed since Tessalith wrote it";
        let out = Path::new(OUT).join(format!("out ({WHY})"));
        let kept = FileOutcome::new(FileKind::Dds, None, &out.join("a.dds"), FileState::Kept);
        let note = format!(r"{}\Mod.json: a set has no entry", out.display());
        let r = ExportResult {
            exit_code: 1,
            roots: vec![out],
            files: vec![kept.because(WHY)],
            notes: vec![note.clone()],
            ..ran(plain(nine()))
        };
        let t = said(&[], &events(), &r);
        assert!(t.contains(&note), "{t}");
    }

    /// D354, an Also export: the PBR folder itself is named like the reason, below the folder the lists are shown from.
    #[test]
    fn an_also_folder_named_like_a_reason_keeps_the_notes_about_its_files() {
        const WHY: &str = "changed since Tessalith wrote it";
        let pbr = Path::new(OUT).join(format!("PBR ({WHY})"));
        let kept = FileOutcome::new(FileKind::Dds, None, &pbr.join("a.dds"), FileState::Kept);
        let json = pbr.join("PBRNIFPatcher");
        let note = format!(
            "{}: the PGPatcher JSON is now {}; the old file was left in place and PGPatcher still reads it",
            json.join("old.json").display(),
            json.join("new.json").display()
        );
        let r = ExportResult {
            exit_code: 1,
            roots: vec![pbr, Path::new(OUT).join("Vanilla")],
            files: vec![kept.because(WHY)],
            notes: vec![note.clone()],
            ..ran(plain(nine()))
        };
        let t = said(&[], &events(), &r);
        assert!(t.contains(&note), "{t}");
    }

    /// An unchanged JSON file is taken as it is. Catches the window's note, which says it was written.
    #[test]
    fn verbose_does_not_say_that_a_current_json_was_written() {
        let mut r = ExportResult {
            files: vec![file(FileKind::PgPatcher, "Mod.json", FileState::Current)],
            notes: vec![r"PGPatcher JSON written: X:\out\Mod.json (3 entries)".into()],
            ..ran(plain(nine()))
        };
        let note = |how: &str| {
            format!("\nNotes (1):\n  PGPatcher JSON {how}: X:\\out\\Mod.json (3 entries)\n")
        };
        let t = said(&["--verbose"], &events(), &r);
        assert!(t.contains(&note("up to date")), "{t}");
        // The count of the JSON files has said it.
        let t = said(&[], &events(), &r);
        assert!(!t.contains("Notes"), "{t}");
        r.files[0].state = FileState::Replaced;
        let t = said(&["--verbose"], &events(), &r);
        assert!(t.contains(&note("written")), "{t}");
    }

    /// Catches a count of rows: a set can be left out of two kinds of file.
    #[test]
    fn a_set_left_out_twice_is_one_set() {
        for (failure, title) in [(false, "Sets left out on purpose"), (true, "Sets left out")] {
            let out = |kind| Omission {
                failure,
                ..Omission::failure(kind, "a/wall", "no")
            };
            let r = ExportResult {
                omissions: vec![out(FileKind::ComplexMaterial), out(FileKind::Xpmf)],
                ..ran(plain(nine()))
            };
            let t = said(&["--verbose"], &events(), &r);
            let list =
                format!("\n{title} (1):\n  a/wall: complex material: no\n  a/wall: XPMF: no\n");
            assert!(t.contains(&list), "{t}");
            let t = said(&[], &events(), &r);
            let short = "\nSets left out on purpose: 1 (--verbose lists them)\n";
            assert!(t.contains(if failure { &list } else { short }), "{t}");
        }
    }
    /// The code is the result's, and a text that doesn't end with 0 starts with why.
    #[test]
    fn the_exit_code_is_the_results() {
        for code in 0..5 {
            let r = ExportResult {
                exit_code: code,
                ..ran(plain(BatchSummary {
                    validation_failed: 2,
                    ..nine()
                }))
            };
            let done = FromProgram::Result(Box::new(CommandResult::Export(Box::new(r.clone()))));
            let started = events()
                .into_iter()
                .map(|e| FromProgram::Event(Box::new(e)));
            let story = good(started.chain([done]).collect(), code);
            let (a, mut err) = (args(&["."]), vec![]);
            let got = report(&a, asked(&a), sink, &mut err, |_, on| {
                tell(story, || {}, on)
            });
            assert_eq!(got.unwrap(), code);
            let err = String::from_utf8(err).unwrap();
            let first = err.lines().next().unwrap();
            let start = format!(
                "{}: 9 files, 2 sets (2 no shader)",
                asked(&a).folder.display()
            );
            let want = match code {
                0 => start.as_str(),
                4 => "sdc: Everything was exported, with 2 files that failed validation",
                _ => "sdc: Not everything was exported: 2 files that failed validation",
            };
            assert_eq!(first, want, "{code}");
        }
    }

    /// The flags an advice names are this command's. The engine's own warning for a file without a type is a real one.
    #[test]
    fn no_advice_names_a_flag_the_command_lacks() {
        use clap::CommandFactory;
        let cli = Cli::command();
        let export = cli.find_subcommand("export").unwrap();
        let own: Vec<&str> = export
            .get_arguments()
            .filter_map(|a| a.get_long())
            .collect();
        let check = |t: &str| {
            let flags = t.split("--").skip(1).map(|rest| {
                let end = rest.find(|c: char| !c.is_ascii_lowercase() && c != '-');
                &rest[..end.unwrap_or(rest.len())]
            });
            for flag in flags.filter(|f| !f.is_empty()) {
                assert!(own.contains(&flag), "--{flag}: {t}");
            }
        };
        for &code in engine::codes::Code::ALL {
            check(&words(Some(code), &crate::summary::fix_sentence(code)));
        }
        let kept = BatchSummary {
            kept_older_encode: 1,
            kept_lower_target: 1,
            ..nine()
        };
        check(&done_line(false, &kept, 0));
        let line = Some(Code::OutKeptOlderEncode);
        // The lines of a run after an update of Tessalith; `engine::api`'s tests pin those for more than one output.
        for (n, them) in [("1 output was", "it"), ("2 outputs were", "them")] {
            let older = format!("{n} written by an older encode version and kept (bc7 2)");
            let ev = format!("; --ev re-encodes {them}");
            let some = ", --ev --property <words> only the matching ones";
            let hint = format!("{older}{ev}{some}");
            assert_eq!(words(line, &hint), hint);
            check(&hint);
            let higher = format!("{n} encoded at a higher quality target than asked and kept");
            let again = format!("; --on-existing overwrite re-encodes {them}");
            let line = Some(Code::OutKeptLowerTarget);
            assert_eq!(
                words(line, &(higher.clone() + &again)),
                format!("{higher}; --on-existing reencode re-encodes {them}")
            );
        }

        let d = tempfile::tempdir().unwrap();
        image::RgbImage::new(8, 8)
            .save(d.path().join("a_zork.png"))
            .unwrap();
        let summary = Arc::new(summary_of(d.path()));
        let rep = engine::events::Reporter::new(summary.clone(), "b");
        let target = engine::config::Target::Cs;
        let req =
            engine::api::BatchRequest::new(vec![d.path().into()], d.path().join("out"), target);
        let engine = engine::api::Engine::new().unwrap();
        let plan = engine.plan(req, &rep, &CancelToken::default()).unwrap();
        let sum = engine
            .run_listed(plan, &rep, &CancelToken::default())
            .unwrap();
        assert!(!sum.unmade.is_empty(), "guard");
        let r = ExportResult {
            project: d.path().into(),
            ..ran(plain(sum))
        };
        let t = text(&args(&["."]), &summary, &r);
        assert!(t.contains("SUG-LOW-CONFIDENCE (1)"), "guard: {t}");
        check(&t);
    }

    #[test]
    fn named_network_paths_keep_the_share_prefix() {
        for name in ["project", "output"] {
            let path = whole(name, Path::new(r"\\?\UNC\server\share\textures\Mod")).unwrap();
            assert_eq!(path, Path::new(r"\\server\share\textures\Mod"));
        }
    }

    #[test]
    fn drive_root_marker_is_not_a_project() {
        let parent = Path::new(r"C:\Loose");
        let marker = |p: &Path| {
            if p == Path::new(r"C:\sdc.toml") {
                std::fs::metadata("Cargo.toml")
            } else {
                Err(std::io::ErrorKind::NotFound.into())
            }
        };
        assert_eq!(project_above(parent, marker).unwrap(), None);
    }

    #[test]
    fn review12_only_refusals_count_as_kept() {
        let skip = engine::api::SKIPPED_EXISTING;
        let mut r = ran(plain(nine()));
        r.exit_code = 1;
        r.files = vec![
            file(FileKind::Dds, "skip.dds", FileState::Kept).because(skip),
            file(FileKind::Dds, "bad.dds", FileState::Failed).because(skip),
            file(FileKind::PgPatcher, "Mod.json", FileState::Kept).because(skip),
        ];
        assert_eq!(
            why(&r).as_deref(),
            Some("Not everything was exported: 1 file kept, 1 file failed")
        );
        r.dry_run = true;
        r.planned = vec![
            planned(FileKind::Dds, "skip.dds", OutputState::Kept(skip.into())),
            planned(
                FileKind::PgPatcher,
                "Mod.json",
                OutputState::Kept(skip.into()),
            ),
        ];
        assert_eq!(
            why(&r).as_deref(),
            Some("The export would not be whole: 1 file kept")
        );
    }

    #[test]
    fn review12_skip_has_no_overwrite_hint() {
        let r = ExportResult {
            dry_run: true,
            planned: vec![planned(
                FileKind::Dds,
                "skip.dds",
                OutputState::Kept(engine::api::SKIPPED_EXISTING.into()),
            )],
            ..ran(nothing().run)
        };
        let t = said(&["--dry-run", "--on-existing", "skip"], &[], &r);
        assert!(
            !t.contains("Would be kept") && !t.contains(KEPT_HINT) && t.contains("1 skipped"),
            "{t}"
        );
    }

    #[test]
    fn review12_skipped_file_does_not_hide_a_note() {
        let note = format!("skip.dds: {NOT_WRITTEN}");
        let r = ExportResult {
            files: vec![file(FileKind::Dds, "skip.dds", FileState::Kept)
                .because(engine::api::SKIPPED_EXISTING)],
            notes: vec![note.clone()],
            ..ran(plain(nine()))
        };
        assert!(notes(&args(&["."]), &r).contains(&note));
    }

    #[test]
    fn review12_config_invalid_advice_uses_the_selected_document() {
        let text = "bad value: fix it in sdc.toml or --set";
        let said = config_words(Some(Code::CfgInvalid), text);
        assert!(
            !said.contains("sdc.toml") && said.contains("--set"),
            "{said}"
        );
    }
}
