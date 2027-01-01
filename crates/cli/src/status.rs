//! Read-only project status, one result from the hidden program.
use crate::args::StatusArgs;
use crate::export::{folder_conflict, issue, whole_as, Text};
use crate::{cancel, errors, hidden, summary::LIST_MAX};
use engine::api::{CancelToken, EngineError};
use engine::command_wire::{Command, CommandResult, StatusRequest, StatusResult};
use engine::inventory::OutputState;
use std::collections::{BTreeMap, HashSet};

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
    let (dds, inputs): (Vec<_>, Vec<_>) = a
        .inputs
        .into_iter()
        .partition(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dds")) && !p.is_dir());
    if inputs.is_empty() {
        if let Some(flag) = a.first_project_flag {
            return Err(EngineError::Usage(format!(
                "{flag} needs a project folder or image files"
            )));
        }
    }
    let mut seen = HashSet::new();
    let mut named = Vec::new();
    for path in dds {
        if matches!(path.try_exists(), Ok(false)) {
            return Err(EngineError::Usage(format!(
                "input not found: {}",
                path.display()
            )));
        }
        let path = whole_as("DDS file", &path, "a file").map_err(EngineError::Usage)?;
        // As in discovery, resolve aliases only for comparison. Report the first spelling.
        let key = std::fs::canonicalize(&path)
            .unwrap_or_else(|_| engine::publish::path_key(&path).into());
        if seen.insert(key) {
            named.push(path);
        }
    }
    if let Some(file) = named.first() {
        if let Some(folder) = inputs.iter().find(|p| p.is_dir()) {
            return Err(EngineError::Usage(folder_conflict(folder, file)));
        }
    }
    let config = a.project.config.is_some();
    let mut req = if inputs.is_empty() {
        StatusRequest::default()
    } else {
        let req = crate::export::request_for(
            &crate::args::ExportArgs {
                inputs,
                project: a.project,
                dry_run: true,
                ..Default::default()
            },
            true,
        )
        .map_err(EngineError::Usage)?;
        StatusRequest {
            folder: req.folder,
            files: req.files,
            settings: req.settings,
            flags: req.flags,
            ..Default::default()
        }
    };
    req.dds = named;
    let command = Command::Status(Box::new(req));
    crate::export::check_size("status", command.clone())?;
    let program = hidden::find().map_err(EngineError::Usage)?;
    let r = match hidden::run(program, command, &cancel, &mut |_| {}) {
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
        let mut object = serde_json::to_value(&r).map_err(|e| EngineError::Fatal(e.to_string()))?;
        object["kind"] = "status".into();
        out!("{object}");
    } else if let Some(why) = &r.message {
        err!("sdc: {why}");
    } else {
        out_raw!("{}", text(&r, a.verbose, config));
    }
    Ok(r.exit_code)
}

fn text(r: &StatusResult, verbose: bool, config: bool) -> String {
    let mut t = Text {
        t: String::new(),
        max: if verbose { usize::MAX } else { LIST_MAX },
    };
    for report in &r.dds {
        t.t.push_str(&crate::verbs::dds_text(report));
    }
    if r.project.as_os_str().is_empty() {
        return t.t;
    }
    let Some(id) = &r.target else {
        return t.t;
    };
    t.t.push_str(&crate::summary::dds_files_text(&r.dds_in_folders, t.max));
    t.line(&format!(
        "{} ({}, {})",
        r.project.display(),
        r.target_name.as_deref().map_or_else(
            || id.as_str().to_owned(),
            |n| format!("{n} / {}", id.as_str())
        ),
        r.preset
    ));
    let mut shaders = BTreeMap::new();
    for set in &r.sets {
        *shaders
            .entry((&set.shader, &set.shader_name))
            .or_insert(0usize) += 1;
    }
    let groups = shaders
        .iter()
        .map(|((s, name), n)| match name {
            Some(name) => format!("{n} {name} ({s})"),
            None => format!("{n} {s}"),
        })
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
        textures.clone().count(),
        r.loose.len()
    ));
    if verbose {
        use crate::verbs::tag;
        for i in textures {
            if i.kept_dds {
                continue;
            }
            t.line(&i.key);
            match &i.suggestion {
                Some(g) => t.line(&format!(
                    "  suggested {} ({} confidence: {})",
                    g.subtype.id(),
                    tag!(&g.confidence),
                    g.reason
                )),
                None => t.line("  no suggestion"),
            }
            t.line(&format!(
                "  type {}  format {}  tag {}  alpha {}  output {}",
                i.subtype.as_deref().unwrap_or("-"),
                i.format.as_deref().unwrap_or("-"),
                tag!(&i.color_tag),
                tag!(&i.alpha_policy),
                i.output
                    .as_ref()
                    .map_or_else(|| "-".into(), |p| p.display().to_string())
            ));
            for w in &i.warnings {
                t.line(&format!("  {}", crate::human::warning_line(None, w)));
            }
        }
    }
    for (title, rows) in [
        ("Blocks", &r.blocks),
        ("Questions for sdc export", &r.questions),
    ] {
        if rows.is_empty() {
            t.line(&format!("{title} 0"));
        } else {
            t.list(title, rows.iter().map(|i| issue(i, true, config)), "");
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
