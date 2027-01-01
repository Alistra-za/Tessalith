//! Read the settled project and Review, without starting a run.
use super::super::{
    bottom::{self, At, Level, Problem},
    items::{key_of, ItemStatus},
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
        exit_code,
        message: Some(message),
        ..empty(req)
    }
}

fn empty(req: &StatusRequest) -> StatusResult {
    StatusResult {
        schema: RESULT_SCHEMA,
        command: "status".into(),
        exit_code: 0,
        message: None,
        project: req.folder.clone(),
        target: None,
        target_name: None,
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
        dds: vec![],
        dds_in_folders: Default::default(),
    }
}

fn texture(i: &TextureItem) -> TextureStatus {
    let job = i.job.as_ref();
    let profile = job.filter(|_| !i.waiting).map(|j| &j.profile);
    TextureStatus {
        key: i.key.clone(),
        kept_dds: i.kept_dds(),
        subtype: profile.map(|p| p.subtype.id().into()),
        format: profile.map(|p| p.format.id().into()),
        waits: i.status == ItemStatus::NeedsDecision,
        suggestion: job.and_then(|j| j.suggestions.first()).cloned(),
        color_tag: profile.map(|p| p.color.tag),
        alpha_policy: profile.map(|p| p.alpha.policy),
        output: job.map(|j| j.output.clone()),
        warnings: i.warnings.clone(),
    }
}

fn problem(p: &Problem) -> Option<ProblemRow> {
    // Carried rows are export blocks and PGPatcher questions. The window also
    // blocks on individual failed textures, which have no export issue of their own.
    if p.level == Level::Decide
        || (p.carried || p.question) && !p.intended
        || p.mark
            .as_ref()
            .is_some_and(|k| k.code == bottom::kind::SLOT_LINK_GONE)
    {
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

/// Review also serves export, which has a destination override that status does not take.
fn advice(text: &str) -> String {
    text.replace(check::WHERE, check::WHERE.trim_start_matches("-o, or "))
}

/// Use a fresh model. Missing destinations skip the output comparison, never the project's own checks.
pub fn status(m: &mut AppModel, req: &StatusRequest, cancel: &CancelToken) -> StatusResult {
    let cancelled = || status_error(req, 1, "Status cancelled".into());
    if cancel.is_cancelled() {
        return cancelled();
    }
    let mut r = if req.folder.as_os_str().is_empty() && !req.dds.is_empty() {
        empty(req)
    } else {
        project_status(m, req, cancel)
    };
    if r.message.is_some() {
        return r;
    }
    for path in &req.dds {
        if cancel.is_cancelled() {
            return cancelled();
        }
        let info = engine::dds_report::dds_info(path);
        if matches!(info, engine::reports::DdsInfo::Unreadable(_)) {
            r.exit_code = 1;
        }
        r.dds.push(info);
    }
    if req.files.is_empty() && req.dds.is_empty() {
        // Skipped and failed items can have no job. One job can read six cube faces
        // and several jobs can share the same source.
        let inputs = m.items.iter().flat_map(|item| {
            let sources = super::super::planned_sources(item).map(|(path, _)| path);
            std::iter::once(item.input.as_path()).chain(sources)
        });
        let mut seen = HashSet::new();
        for path in inputs {
            if cancel.is_cancelled() {
                return cancelled();
            }
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("dds"))
                && seen.insert(path)
            {
                r.dds_in_folders.add(
                    || key_of(&req.folder, path),
                    engine::dds_report::dds_issues(path),
                );
            }
        }
        r.dds_in_folders.rows.sort();
        if r.dds_in_folders.unreadable > 0 {
            r.exit_code = 1;
        }
    }
    if cancel.is_cancelled() {
        return cancelled();
    }
    r
}

fn project_status(m: &mut AppModel, req: &StatusRequest, cancel: &CancelToken) -> StatusResult {
    let cancelled = || status_error(req, 1, "Status cancelled".into());
    if !req.folder.is_dir() {
        return status_error(
            req,
            2,
            format!("There is no folder {}", req.folder.display()),
        );
    }
    if let Err((code, why)) = run::open_for_status(m, req, cancel) {
        return status_error(req, code, why);
    }
    let destination = m.export_folder_ref().is_some();
    let seen = match inventory::inspect_for(m, cancel, destination) {
        Ok(seen) => seen,
        Err(_) if cancel.is_cancelled() => return cancelled(),
        Err(why) => return status_error(req, 2, why),
    };
    if let Err(why) = run::check_config(m, &seen) {
        let why = why.trim_end_matches(run::OUTPUT_ADVICE);
        return status_error(req, 2, why.into());
    }
    let mut checked = check::checked(m, &seen, destination);
    if cancel.is_cancelled() {
        return cancelled();
    }
    if let Some(why) = checked.usage {
        let lines = why
            .lines()
            .map(|line| line.trim_start_matches("The export stops: "));
        return status_error(req, 2, advice(&lines.collect::<Vec<_>>().join("\n")));
    }
    if m.plan_failed {
        let why = checked
            .blocks
            .first()
            .map_or("Planning failed", |b| &b.text);
        return status_error(req, m.plan_exit_code.unwrap_or(3), why.into());
    }
    if !m.items.is_empty() && m.items.iter().all(TextureItem::kept_dds) {
        checked
            .blocks
            .retain(|b| b.text != super::super::review::REVIEW_NOTHING);
    }
    for issue in &mut checked.blocks {
        if issue.fix.contains(check::WHERE) {
            issue.fix = advice(&issue.fix);
        }
    }
    let outputs = if destination && seen.failed.is_none() && !seen.unreadable {
        let Some((files, _)) = ready::plan(m, &seen, &|| inventory::stopped(m, cancel)) else {
            return cancelled();
        };
        Some(files)
    } else {
        None
    };
    let scoped = m.export_scope().is_some();
    let mut sets = vec![];
    let mut members = HashSet::new();
    for v in sets::views(m).iter() {
        if cancel.is_cancelled() {
            return cancelled();
        }
        if scoped && !m.view_in_run(v) {
            continue;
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
            .map(|p| &p.shader)
            .or(v.shader_choice.as_ref())
            .map_or("unknown", |s| s.id());
        sets.push(SetStatus {
            id: v.id.clone(),
            shader: shader.into(),
            shader_name: m
                .target_rules
                .as_ref()
                .and_then(|r| r.group(shader))
                .map(|g| g.name.clone()),
            excluded: !m.view_in_run(v),
            textures,
        });
    }
    let loose = m
        .items
        .iter()
        .filter(|i| !members.contains(i.key.as_str()))
        .filter(|i| !scoped || i.set_key.as_deref().is_some_and(|k| m.in_run(k)))
        .map(texture)
        .collect();
    let rows = bottom::problems(m);
    let mut rows = rows.iter().filter(|p| {
        !scoped
            || match &p.at {
                At::Set { id, .. } => m.in_run_id(id),
                At::Texture(k) => m.item(k).is_some_and(|i| m.item_in_run(i)),
                _ => true,
            }
    });
    let problems = rows.clone().filter_map(problem).collect();
    let mut notes = checked.notes;
    if !destination {
        notes.push(
            "No export folder chosen. Folder locations and files on disk were not checked.".into(),
        );
    }
    notes.extend(seen.notices);
    notes.extend(m.unreadable.iter().map(|w| w.message.clone()));
    notes.extend(
        checked
            .recovery_unread
            .iter()
            .map(|p| format!("Could not read the recovery file {}", p.display())),
    );
    let waits = !checked.blocks.is_empty()
        || !checked.questions.is_empty()
        || rows.any(|p| p.level == Level::Blocks);
    if cancel.is_cancelled() {
        return cancelled();
    }
    StatusResult {
        schema: RESULT_SCHEMA,
        command: "status".into(),
        exit_code: i32::from(waits),
        message: None,
        project: req.folder.clone(),
        target: Some(m.target_id()),
        target_name: m.target_rules.as_ref().map(|r| r.name.clone()),
        preset: m.shown_preset().unwrap_or_default(),
        sets,
        loose,
        blocks: checked.blocks,
        questions: checked.questions,
        problems,
        outputs,
        choices: run::choices(m),
        skipped_settings: check::skipped_settings(m),
        recovery: checked.recovery,
        nif_drafts: checked.nif_drafts,
        scan: checked.scan,
        dds: vec![],
        dds_in_folders: Default::default(),
        notes,
    }
}
