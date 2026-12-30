//! Read the settled project and Review, without starting a run.
use super::super::{
    bottom::{self, At, Level, Problem},
    items::ItemStatus,
    sets, AppModel, TextureItem,
};
use super::{check, inventory, ready, run};
use engine::api::CancelToken;
use engine::command_wire::{
    ProblemRow, ScanState, SetStatus, StatusRequest, StatusResult, TextureStatus, RESULT_SCHEMA,
};
use std::collections::HashSet;

pub fn status_error(req: &StatusRequest, exit_code: i32, message: String) -> StatusResult {
    StatusResult {
        schema: RESULT_SCHEMA,
        command: "status".into(),
        exit_code,
        message: Some(message),
        project: req.folder.clone(),
        target: engine::config::Target::Cs,
        preset: String::new(),
        sets: vec![],
        loose: vec![],
        blocks: vec![],
        questions: vec![],
        problems: vec![],
        outputs: None,
        choices: vec![],
        skipped_settings: vec![],
        recovery: vec![],
        nif_drafts: vec![],
        scan: ScanState::None,
        notes: vec![],
    }
}

fn texture(i: &TextureItem) -> TextureStatus {
    let profile = i.job.as_ref().filter(|_| !i.waiting).map(|j| &j.profile);
    TextureStatus {
        key: i.key.clone(),
        subtype: profile.map(|p| p.subtype.id().into()),
        format: profile.map(|p| p.format.id().into()),
        waits: i.status == ItemStatus::NeedsDecision,
    }
}

fn problem(p: &Problem) -> Option<ProblemRow> {
    if matches!(p.level, Level::Blocks | Level::Decide) || p.question && !p.intended {
        return None;
    }
    let (set, file) = match &p.at {
        At::Set { id, .. } => (Some(id.clone()), None),
        At::Texture(k) | At::File(k) | At::AlsoFile(k) | At::Nif(k) => (None, Some(k.clone())),
        At::Project => (None, None),
    };
    let codes = p
        .code
        .iter()
        .chain(&p.also)
        .map(|c| c.as_str().to_owned())
        .collect();
    Some(ProblemRow {
        level: format!("{:?}", p.level).to_ascii_lowercase(),
        set,
        file,
        text: p.shown().into_owned(),
        codes,
        intended: p.intended,
    })
}

/// Use a fresh model. Missing destinations skip the output comparison, never the project's own checks.
pub fn status(m: &mut AppModel, req: &StatusRequest, cancel: &CancelToken) -> StatusResult {
    let cancelled = || status_error(req, 1, "Status cancelled".into());
    if cancel.is_cancelled() {
        return cancelled();
    }
    if !req.folder.is_dir() {
        return status_error(
            req,
            2,
            format!("There is no folder {}", req.folder.display()),
        );
    }
    if let Err((code, why)) = run::open_for_status(m, &req.folder, cancel) {
        return status_error(req, code, why);
    }
    let destination = m.export_folder_ref().is_some();
    let seen = if destination {
        match inventory::inspect(m, cancel) {
            Ok(seen) => seen,
            Err(_) if cancel.is_cancelled() => return cancelled(),
            Err(why) => return status_error(req, 2, why),
        }
    } else {
        inventory::Inspected::default()
    };
    let checked = check::checked(m, &seen, destination);
    if cancel.is_cancelled() {
        return cancelled();
    }
    if let Some(why) = checked.usage {
        return status_error(req, 2, why);
    }
    if m.plan_failed && m.plan_exit_code == Some(2) {
        let why = checked
            .blocks
            .first()
            .map_or("Planning failed", |b| &b.text);
        return status_error(req, 2, why.into());
    }
    let outputs = if destination && !m.plan_failed {
        let Some((files, _)) = ready::plan(m, &seen, &|| inventory::stopped(m, cancel)) else {
            return cancelled();
        };
        Some(files)
    } else {
        None
    };
    let mut sets = vec![];
    let mut members = HashSet::new();
    for v in sets::views(m).iter() {
        if cancel.is_cancelled() {
            return cancelled();
        }
        let textures = v
            .members
            .iter()
            .filter_map(|k| m.item(k))
            .map(|i| {
                members.insert(i.key.as_str());
                texture(i)
            })
            .collect();
        let shader = v
            .shader
            .as_ref()
            .map(|p| p.shader)
            .or(v.shader_choice)
            .map_or("unknown", |s| s.id());
        sets.push(SetStatus {
            id: v.id.clone(),
            shader: shader.into(),
            excluded: !m.view_in_run(v),
            textures,
        });
    }
    let loose = m
        .items
        .iter()
        .filter(|i| !members.contains(i.key.as_str()))
        .map(texture)
        .collect();
    let problems = bottom::problems(m).iter().filter_map(problem).collect();
    let mut notes = checked.notes;
    notes.extend(seen.notices);
    notes.extend(m.unreadable.iter().map(|w| w.message.clone()));
    notes.extend(
        checked
            .recovery_unread
            .iter()
            .map(|p| format!("Could not read the recovery file {}", p.display())),
    );
    let waits = !checked.blocks.is_empty() || !checked.questions.is_empty();
    if cancel.is_cancelled() {
        return cancelled();
    }
    StatusResult {
        schema: RESULT_SCHEMA,
        command: "status".into(),
        exit_code: i32::from(waits),
        message: None,
        project: req.folder.clone(),
        target: m.target,
        preset: m.shown_preset().unwrap_or_default(),
        sets,
        loose,
        blocks: checked.blocks,
        questions: checked.questions,
        problems,
        outputs,
        choices: m.choices_made(),
        skipped_settings: check::skipped_settings(m),
        recovery: checked.recovery,
        nif_drafts: checked.nif_drafts,
        scan: checked.scan,
        notes,
    }
}
