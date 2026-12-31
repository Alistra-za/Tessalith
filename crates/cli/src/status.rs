//! Read-only project status, one result from the hidden program.
use crate::args::StatusArgs;
use crate::export::{issue, whole, Text};
use crate::{cancel, errors, hidden, summary::LIST_MAX};
use engine::api::{CancelToken, EngineError};
use engine::command_wire::{Command, CommandResult, StatusRequest, StatusResult};
use engine::inventory::OutputState;
use std::collections::BTreeMap;

pub fn run(a: StatusArgs) -> Result<i32, EngineError> {
    let cancel = CancelToken::default();
    if let Err(e) = cancel::install(
        cancel.clone(),
        "cancelling status... (Ctrl-C again to exit immediately)",
    ) {
        err!(
            "warning: could not install the Ctrl-C handler ({e}); Ctrl-C will end sdc immediately"
        );
    }
    let folder = whole("The project folder", &a.folder).map_err(EngineError::Usage)?;
    let program = hidden::find().map_err(EngineError::Usage)?;
    let r = match hidden::run(
        program,
        Command::Status(StatusRequest { folder }),
        &cancel,
        &mut |_| {},
    ) {
        Ok(CommandResult::Status(r)) => r,
        Ok(other) => {
            return Err(EngineError::Fatal(
                other
                    .message()
                    .unwrap_or("tessalith.exe gave no status")
                    .into(),
            ))
        }
        Err(hidden::HiddenError::Unusable(why)) => return Err(EngineError::Usage(why)),
        Err(hidden::HiddenError::Cancelled) => {
            if a.json {
                out!("{}", errors::object(1, "Status cancelled"));
            } else {
                err!("Status cancelled");
            }
            return Ok(1);
        }
        Err(e) => return Err(EngineError::Fatal(e.to_string())),
    };
    if a.json {
        let object = serde_json::to_string(&r).map_err(|e| EngineError::Fatal(e.to_string()))?;
        out!("{object}");
    } else {
        err_raw!("{}", text(&r, a.verbose));
    }
    Ok(r.exit_code)
}

fn text(r: &StatusResult, verbose: bool) -> String {
    if let Some(why) = &r.message {
        return format!("sdc: {why}\n");
    }
    let mut t = Text {
        t: String::new(),
        max: if verbose { usize::MAX } else { LIST_MAX },
    };
    t.line(&format!(
        "{} ({}, {})",
        r.project.display(),
        match r.target {
            engine::config::Target::Cs => "cs",
            engine::config::Target::Vanilla => "vanilla",
        },
        r.preset
    ));
    let mut shaders = BTreeMap::new();
    for set in &r.sets {
        *shaders.entry(&set.shader).or_insert(0usize) += 1;
    }
    let groups = shaders
        .iter()
        .map(|(s, n)| format!("{n} {s}"))
        .collect::<Vec<_>>()
        .join(", ");
    let excluded = r.sets.iter().filter(|s| s.excluded).count();
    t.line(&format!(
        "Sets {} ({excluded} excluded) {groups}",
        r.sets.len()
    ));
    let textures = r.sets.iter().flat_map(|s| &s.textures).chain(&r.loose);
    let waits = textures.clone().filter(|i| i.waits).count();
    t.line(&format!(
        "Textures {} ({} loose, {waits} waiting)",
        textures.count(),
        r.loose.len()
    ));
    for (title, rows) in [
        ("Blocks", &r.blocks),
        ("Questions for sdc export", &r.questions),
    ] {
        if rows.is_empty() {
            t.line(&format!("{title} 0"));
        } else {
            t.list(title, rows.iter().map(|i| issue(i, true)), "");
        }
    }
    if !verbose || r.problems.is_empty() {
        t.line(&format!("Problems {}", r.problems.len()));
    }
    let mut shown = r
        .problems
        .iter()
        .filter(|p| verbose || p.level == "blocks")
        .peekable();
    if shown.peek().is_some() {
        t.list(
            if verbose {
                "Problems"
            } else {
                "Blocking problems"
            },
            shown.map(|p| {
                let at = p
                    .file
                    .as_ref()
                    .or(p.set.as_ref())
                    .map(|s| format!(" {s}"))
                    .unwrap_or_default();
                let mark = if p.intended { " (intended)" } else { "" };
                format!("{}{at}{mark} {}", p.level, p.text)
            }),
            "",
        );
    }
    if let Some(files) = &r.outputs {
        let (mut create, mut replace, mut current, mut kept, mut pending, mut unmade) =
            (0, 0, 0, 0, 0, 0);
        for file in files {
            match file.state {
                OutputState::WillWrite { exists: false } => create += 1,
                OutputState::WillWrite { exists: true } => replace += 1,
                OutputState::Current => current += 1,
                OutputState::Kept(_) => kept += 1,
                OutputState::DecidedByRun(_) => pending += 1,
                OutputState::Duplicate(_)
                | OutputState::NotMade { .. }
                | OutputState::Failed(_) => unmade += 1,
            }
        }
        t.line(&format!("Outputs {create} to create, {replace} to replace, {current} up to date, {kept} kept, {pending} decided at export, {unmade} not made"));
    } else {
        t.line("Outputs not compared");
    }
    t.list("Skipped settings", r.skipped_settings.iter().cloned(), "");
    t.list(
        "Recovery files",
        r.recovery.iter().map(|p| p.display().to_string()),
        "",
    );
    t.list(
        "Mesh drafts",
        r.nif_drafts.iter().map(|p| p.display().to_string()),
        "",
    );
    t.list("Notes", r.notes.iter().cloned(), "");
    t.t
}
