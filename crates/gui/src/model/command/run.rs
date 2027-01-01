//! `sdc export` (Note PX): opens a project, checks it, runs the window's Export to its end and says what happened.
use super::super::also::phase_name;
use super::super::export::{ExportDetail, RowKind, RunDetail};
use super::super::export_mode::ExportMode;
use super::super::export_mode::ExportSettings;
use super::super::review::DiskState;
use super::super::{AppModel, Approvals, PLAN_CHANGED};
use super::check::{check, written};
use super::inventory::{inspect, stopped, Inspected};
use super::ready;
use crate::project::ProjectDoc;
use crate::sets_doc::SetsDoc;
use engine::api::{BatchSummary, CancelToken, EvScope, CHECKED_IN_PLACE_FAILED};
use engine::command_wire::{
    ExportRequest, ExportResult, FromProgram, RunPhase, RunTotals, ScanState, RESULT_SCHEMA,
};
use engine::events::{EngineEvent, EventKind, SkipKind};
use engine::manifest::output_key;
use engine::outcome::{FileKind, FileOutcome, FileState};
use engine::overrides::Scope;
use engine::publish::{observe, path_key, Observation};
use engine::sets::set_id;
use engine::unmade::Why;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

const CANCELLED: &str = "The export was cancelled before it wrote a file";

/// Why an attempt started no run.
enum Stop {
    Cancelled,
    /// The project changed between the look at it and the start.
    Changed,
    /// The exit code, and why.
    Refused(i32, String),
}

/// Runs `req` with `m`, a model no folder was opened in yet. `send` gets each event of the run as the engine gave it, and
/// how far the command is. Exit code 0 needs a run that started and reached its end.
pub fn export(
    m: &mut AppModel,
    req: &ExportRequest,
    cancel: CancelToken,
    send: &mut dyn FnMut(FromProgram),
) -> ExportResult {
    if let Some(mode) = req.manual {
        return super::manual(req, mode, &cancel, send);
    }
    if let Some(r) = refused(req, false) {
        return r;
    }
    let r = result(m, req, cancel.clone(), send);
    cancelled_dry_run(req, &cancel).unwrap_or(r)
}

/// Headless dispatch can enter either writer directly. Both share convert's engine enum (XA2).
pub(super) fn refused(req: &ExportRequest, manual: bool) -> Option<ExportResult> {
    let message = if req.flags.on_existing == engine::api::OnExisting::Overwrite {
        "Use --on-existing reencode and add --overwrite-foreign to replace other files".into()
    } else if req.flags.config.is_some() && (manual || req.save) {
        let flag = if manual { "--manual" } else { "--save" };
        format!("--config cannot be used with {flag}")
    } else {
        return None;
    };
    Some(ExportResult {
        exit_code: 2,
        message: Some(message),
        ..nothing_yet(req)
    })
}

/// What a dry run ends with once it is cancelled, whatever was found by then: a plan that was cut short would read as all
/// there is. `None` when `req` is no dry run or not cancelled.
pub fn cancelled_dry_run(req: &ExportRequest, cancel: &CancelToken) -> Option<ExportResult> {
    (req.dry_run && cancel.is_cancelled()).then(|| ExportResult {
        exit_code: 1,
        message: Some(CANCELLED.into()),
        ..nothing_yet(req)
    })
}

pub(super) fn ev_scope(req: &ExportRequest) -> Result<EvScope, String> {
    if !req.ev {
        return Ok(EvScope::Off);
    }
    if req.flags.property.is_empty() {
        return Ok(EvScope::All);
    }
    let groups = req
        .flags
        .property
        .iter()
        .map(|s| s.parse())
        .collect::<Result<_, _>>()?;
    EvScope::matching(groups)
}

fn configure(
    m: &mut AppModel,
    req: &ExportRequest,
    cancel: &CancelToken,
    events: Option<std::sync::mpsc::Sender<EngineEvent>>,
) -> Result<(), String> {
    let ev = ev_scope(req)?;
    let mut settings = ExportSettings::try_from(&req.settings)?;
    settings.files = req.files.iter().map(|p| path_key(p)).collect();
    m.accept = req
        .flags
        .accept
        .unwrap_or(engine::policy::AcceptSuggestions::High);
    m.export_mode = Some(ExportMode {
        out: req.out.clone(),
        cancel: cancel.clone(),
        events,
        foreign: req.overwrite_foreign,
        ev,
        settings,
        flags: req.flags.clone(),
        approvals: Approvals::new(),
    });
    Ok(())
}

fn result(
    m: &mut AppModel,
    req: &ExportRequest,
    cancel: CancelToken,
    send: &mut dyn FnMut(FromProgram),
) -> ExportResult {
    let mut r = nothing_yet(req);
    let refused = if !req.folder.is_dir() {
        Some((2, format!("There is no folder {}", req.folder.display())))
    } else if cancel.is_cancelled() {
        Some((1, CANCELLED.to_string()))
    } else {
        None
    };
    if let Some((code, why)) = refused {
        (r.exit_code, r.message) = (code, Some(why));
        return r;
    }
    let (to, events) = channel();
    if let Err(why) = configure(m, req, &cancel, Some(to)) {
        r.exit_code = 2;
        r.message = Some(why);
        return r;
    }
    let mut c = Export {
        m,
        req,
        cancel: &cancel,
        events,
        send,
        said: None,
    };
    let files = [
        req.flags
            .config
            .clone()
            .unwrap_or_else(|| req.folder.join("sdc.toml")),
        req.folder.join("sdc-project.toml"),
    ];
    let look = |stoppable: bool| -> Result<Vec<Observation>, Stop> {
        let one = |p: &PathBuf| match stoppable && cancel.is_cancelled() {
            true => Err(Stop::Cancelled),
            false => Ok(observe(p)),
        };
        files.iter().map(one).collect()
    };
    let mut preview = None;
    let mut save = None;
    if req.save {
        match c.prepare_save(&files) {
            Ok((edits, docs)) => {
                save = Some(edits);
                preview = docs;
            }
            Err(Stop::Refused(code, why)) => {
                r.exit_code = code;
                r.message = Some(why);
                return r;
            }
            Err(_) => {
                r.exit_code = 1;
                r.message = Some("The export was cancelled before saving".into());
                return r;
            }
        }
    }
    let mut read = vec![];
    let mut attempt = |r: &mut ExportResult| {
        read = look(true)?;
        c.attempt(r, &|| Ok(look(true)? == read), preview.take())
    };
    let mut end = attempt(&mut r);
    // Once more, from the start: the choices, blocks and approvals are those of the files as they are then.
    if req.save && req.dry_run && matches!(end, Err(Stop::Changed)) {
        r = nothing_yet(req);
        end = Err(Stop::Refused(
            1,
            "The project changed while previewing --save. Run it again".into(),
        ));
    }
    if matches!(end, Err(Stop::Changed)) {
        r = nothing_yet(req);
        end = attempt(&mut r);
        if matches!(end, Err(Stop::Changed)) {
            // What this try found is of files that are gone too.
            r = nothing_yet(req);
        }
    }
    if !matches!(end, Err(Stop::Cancelled)) {
        // A run that was cancelled still says what changed under it.
        if let Ok(now) = look(req.dry_run) {
            let changed = files.iter().zip(read.into_iter().zip(now));
            let changed = changed.filter(|(_, (read, now))| read != now);
            r.changed_on_disk = changed.map(|(p, _)| p.clone()).collect();
        }
    }
    let interrupted = matches!(end, Err(Stop::Changed | Stop::Cancelled));
    match end {
        Ok(_) if req.dry_run => {}
        Ok(skipped) => ended(&mut r, m, skipped, &cancel),
        Err(stop) => {
            let (code, why) = match stop {
                Stop::Refused(code, why) => (code, why),
                Stop::Cancelled if req.save && !req.dry_run => (
                    1,
                    "The settings were saved. Export was cancelled before writing outputs".into(),
                ),
                Stop::Cancelled => (1, CANCELLED.into()),
                Stop::Changed => (
                    1,
                    "Nothing was exported: the project's files changed while the export started, and again at the \
                     second try. Run it again when nothing else writes them"
                        .into(),
                ),
            };
            (r.exit_code, r.message) = (code, Some(why));
        }
    }
    if let Some(edits) = save {
        edits.report(m, &mut r, interrupted);
    }
    r
}

/// The result of an export that ended (exit 3) before it had anything to say.
pub fn nothing_yet(req: &ExportRequest) -> ExportResult {
    ExportResult {
        target: None,
        target_name: None,
        schema: RESULT_SCHEMA,
        command: "export".into(),
        exit_code: 3,
        message: None,
        project: req.folder.clone(),
        roots: vec![],
        dry_run: req.dry_run,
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

type Documents = (ProjectDoc, SetsDoc);

/// Previous profiles are needed only for a project-wide change beside named files.
struct Saved {
    flags: ExportSettings,
    previous: BTreeMap<String, engine::config::Profile>,
}

impl Saved {
    fn report(&self, m: &AppModel, r: &mut ExportResult, interrupted: bool) {
        use engine::presets::Provenance;
        if !r.dry_run {
            r.notes
                .push("The settings were saved in the project.".into());
        }
        if interrupted || m.plan_failed || !m.plan_settled() {
            return;
        }
        let mut kept = vec![];
        let mut stale = 0;
        for item in &m.items {
            let Some(job) = &item.job else {
                continue;
            };
            if self
                .previous
                .get(&item.key)
                .is_some_and(|was| *was != job.profile)
            {
                stale += 1;
            }
            if !m.item_in_run(item) {
                continue;
            }
            if !self.flags.files.is_empty() {
                continue;
            }
            let beats = |o: &engine::overrides::SetOverride| {
                let applies = match o.scope {
                    Scope::All => true,
                    Scope::Subtype(st) => job.profile.subtype.id() == st.id(),
                    _ => false,
                };
                applies
                    && matches!(
                        job.provenance.get(&o.field),
                        Some(Provenance::ProjectFile | Provenance::Rule(_))
                    )
            };
            if self.flags.set.iter().any(beats) {
                kept.push(item.key.as_str());
            }
        }
        if !kept.is_empty() {
            r.notes.push(format!("For {} textures a file setting or rule takes precedence over a default or subtype setting. {}",kept.len(),kept[..kept.len().min(20)].join(", ")));
        }
        if self.count_others() {
            r.notes.push(format!(
                "{stale} other textures are out of date with these project settings."
            ));
        }
    }

    fn count_others(&self) -> bool {
        !self.flags.files.is_empty() && (self.flags.preset.is_some() || self.flags.target.is_some())
    }

    fn edit(
        &mut self,
        m: &AppModel,
        project: &mut ProjectDoc,
        sets: &mut SetsDoc,
    ) -> Result<(), Stop> {
        let flags = &self.flags;
        let usage = |s| Stop::Refused(2, s);
        if let Some(t) = &flags.target {
            if project.has_skipped(&["target"]) {
                return Err(usage(
                    "Cannot replace an unusable target in sdc.toml".into(),
                ));
            }
            if project.target_text() != Some(t.as_str()) {
                project.set_target_id(t);
            }
        }
        if let Some(id) = &flags.preset {
            if project.has_skipped(&["preset"]) {
                return Err(usage(
                    "Cannot replace an unusable preset in sdc.toml".into(),
                ));
            }
            if project.preset().as_ref() != Some(id) {
                project.set_preset(Some(id));
            }
        }
        let root = m.sets_root();
        let (shaders, stale) = engine::api::match_shaders(
            &root,
            m.sets.iter().map(|s| &s.key),
            &Default::default(),
            &flags.set,
        );
        if let Some(id) = stale.first() {
            return Err(usage(format!("--save: --set names no set: {id}")));
        }
        for (key, shader) in shaders {
            let id = set_id(&root, &key);
            if !flags.files.is_empty() && !m.in_run(&key) {
                return Err(usage(format!(
                    "--set names a set outside this export: {id}"
                )));
            }
            if !sets.save_shader(&id, shader) {
                return Err(usage(format!(
                    "Cannot save a shader for {id} in sdc-project.toml"
                )));
            }
        }
        if self.count_others() {
            self.previous
                .retain(|key, _| m.item(key).is_some_and(|i| !m.item_in_run(i)));
        }
        let faces: BTreeMap<_, _> = m.cube_face_keys().into_iter().collect();
        let mut fields: Vec<_> = flags
            .set
            .iter()
            .filter(|o| !matches!(o.scope, Scope::Set(_)))
            .collect();
        // Once narrowed to a file these have equal rank in the document. Apply them in engine order.
        fields.sort_by_key(|o| match o.scope {
            Scope::All => 0,
            Scope::Subtype(_) => 1,
            _ => 2,
        });
        for o in fields {
            let field = &o.field;
            if flags.files.is_empty() && matches!(o.scope, Scope::All | Scope::Subtype(_)) {
                let subtype = if let Scope::Subtype(st) = o.scope {
                    if !m.items.iter().any(|item| {
                        item.job
                            .as_ref()
                            .is_some_and(|job| job.profile.subtype.id() == st.id())
                    }) {
                        return Err(usage(format!("--save: no input has subtype {}", st.id())));
                    }
                    Some(st.id())
                } else {
                    None
                };
                project
                    .save_profile_field(subtype, field, &o.value)
                    .ok_or_else(|| {
                        usage(format!(
                            "--save: {field} cannot go in that table in sdc.toml"
                        ))
                    })?;
                continue;
            }
            let mut matched = false;
            for i in &m.items {
                use super::super::items::{virtual_key, ItemKind};
                let packed = i.kind == ItemKind::Packed;
                if !flags.files.is_empty() && (packed || !flags.files.contains(&path_key(&i.input)))
                {
                    continue;
                }
                let keys = std::iter::once(&i.key).chain(faces.get(&i.key).into_iter().flatten());
                for key in keys {
                    let applies = match &o.scope {
                        Scope::All => true,
                        Scope::Subtype(st) => i
                            .job
                            .as_ref()
                            .is_some_and(|j| j.profile.subtype.id() == st.id()),
                        Scope::File(glob) if packed => i.job.as_ref().is_some_and(|job| {
                            engine::policy::matches_file_glob(
                                glob,
                                Path::new(&virtual_key(key, job)),
                                &job.game_path,
                            )
                        }),
                        Scope::File(glob) => {
                            let rel = PathBuf::from(m.read_as_of(key).as_deref().unwrap_or(key));
                            let game = engine::discover::game_path(
                                &project.path().with_file_name(&rel),
                                &rel,
                            );
                            engine::policy::matches_file_glob(glob, &rel, &game)
                        }
                        _ => false,
                    };
                    if !applies {
                        continue;
                    }
                    matched = true;
                    let refused = || {
                        usage(format!(
                            "--save: cannot write {field} for {key} alone in sdc.toml"
                        ))
                    };
                    let tables = m.save_tables(key, project);
                    if tables.why(project, field).is_some()
                        || m.packed_field(key, field)
                        || packed && (field == "subtype" || engine::overrides::is_selector(field))
                    {
                        return Err(refused());
                    }
                    let table = tables.table(project, field).ok_or_else(refused)?;
                    let alias = super::super::fields::GUARD_A_ALIAS;
                    if field == "alpha.exact_opaque" && project.exact_value(&table, alias).is_some()
                    {
                        // Update either spelling in place so the user's inline comments survive.
                        project.set_exact_file_value(&table, alias, &o.value);
                        if project.exact_value(&table, alias).as_ref() != Some(&o.value) {
                            return Err(refused());
                        }
                        if project.exact_value(&table, field).is_none() {
                            continue;
                        }
                    }
                    project.set_exact_file_value(&table, field, &o.value);
                    if project.exact_value(&table, field).as_ref() != Some(&o.value) {
                        return Err(refused());
                    }
                }
            }
            if !matched {
                let scope = match &o.scope {
                    Scope::File(glob) => format!("file:{glob}."),
                    Scope::Subtype(st) => format!("subtype:{}.", st.id()),
                    _ => String::new(),
                };
                return Err(usage(format!(
                    "--save: --set {scope}{field} matches no input"
                )));
            }
        }
        project.check();
        if project.read_only() {
            return Err(usage("These settings cannot be saved in sdc.toml".into()));
        }
        Ok(())
    }
}

/// The opening plan and the text to publish must describe the same two files.
fn unchanged_document(
    path: &Path,
    was: &Observation,
    sha: Option<&str>,
    unusable: bool,
) -> Result<(), Stop> {
    let refuse = |why: &str| Stop::Refused(1, format!("Cannot save {}: {why}", path.display()));
    let expected = match was {
        Observation::Present { sha256 } => Some(sha256.as_str()),
        Observation::Absent => None,
        Observation::Unreadable(why) => return Err(refuse(why)),
    };
    if unusable {
        return Err(refuse("the document cannot be read or has errors"));
    }
    match std::fs::symlink_metadata(path) {
        Ok(meta)
            if !meta.is_file()
                || engine::publish::is_reparse_point(&meta)
                || meta.permissions().readonly() =>
        {
            return Err(refuse("read-only, a link or not a regular file"))
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(refuse(&e.to_string())),
        _ => {}
    }
    if expected != sha || observe(path) != *was {
        return Err(refuse("changed on disk"));
    }
    Ok(())
}

struct Export<'a> {
    m: &'a mut AppModel,
    req: &'a ExportRequest,
    cancel: &'a CancelToken,
    events: Receiver<EngineEvent>,
    send: &'a mut dyn FnMut(FromProgram),
    /// The last progress sent.
    said: Option<(RunPhase, usize, usize)>,
}

pub(super) fn check_config(m: &AppModel, seen: &Inspected) -> Result<(), String> {
    let mode = m
        .export_mode
        .as_ref()
        .expect("export mode set before opening");
    let dds = seen.outputs.iter().map(|o| &o.output);
    let other = seen.json.iter().map(|f| &f.path);
    check_inputs(
        &mode.flags,
        mode.settings.preset_file.as_ref(),
        dds.chain(other),
    )
}

pub(super) const OUTPUT_ADVICE: &str = ". Choose a different output folder";

/// Compare existing outputs by file identity, including hard links and case aliases.
/// Without explicit inputs we never visit the outputs.
pub(super) fn check_inputs<'a>(
    flags: &engine::command_wire::RunFlags,
    preset: Option<&PathBuf>,
    outputs: impl Iterator<Item = &'a PathBuf> + Clone,
) -> Result<(), String> {
    let config = flags.config.iter().map(|p| ("--config", p));
    let files = flags.preset_files.iter().map(|p| ("--preset-file", p));
    for (flag, input) in config.chain(files).chain(preset.map(|p| ("--preset", p))) {
        if outputs
            .clone()
            .any(|path| path.exists() && engine::publish::same_file(path, input).unwrap_or(false))
        {
            return Err(format!(
                "{flag} {} is also an output{OUTPUT_ADVICE}",
                input.display()
            ));
        }
    }
    Ok(())
}

pub(super) fn choices(m: &AppModel) -> Vec<engine::command_wire::Choice> {
    let mut choices = m.choices_made();
    if m.export_scope().is_some() {
        choices.retain(|choice| m.item(&choice.key).is_some_and(|i| m.item_in_run(i)));
    }
    choices
}

/// The same settings, project and selection as a dry run, without a progress stream.
pub(super) fn open_for_status(
    m: &mut AppModel,
    status: &engine::command_wire::StatusRequest,
    cancel: &CancelToken,
) -> Result<(), (i32, String)> {
    let req = ExportRequest {
        folder: status.folder.clone(),
        files: status.files.clone(),
        flags: status.flags.clone(),
        settings: status.settings.clone(),
        dry_run: true,
        ..Default::default()
    };
    configure(m, &req, cancel, None).map_err(|why| (2, why))?;
    let mut c = Export {
        m,
        req: &req,
        cancel,
        events: channel().1,
        send: &mut |_| {},
        said: None,
    };
    c.review(None).map_err(|stop| match stop {
        Stop::Refused(code, why) => (code, why),
        Stop::Cancelled => (1, "Status cancelled".into()),
        Stop::Changed => unreachable!("opening has no write guard"),
    })
}

/// Both comparisons read their settings from the project. Keep the engine's type choices
/// for the same named files in each pass.
fn take_flags(mode: &mut ExportMode) -> ExportSettings {
    let flags = std::mem::take(&mut mode.settings);
    mode.settings.saved = true;
    mode.settings.targets_dir.clone_from(&flags.targets_dir);
    mode.settings
        .command_targets
        .clone_from(&flags.command_targets);
    mode.settings.files.clone_from(&flags.files);
    mode.settings.shader_sets.clone_from(&flags.shader_sets);
    flags
}

impl Export<'_> {
    /// Only this pair of fresh documents may be written. The model remains in export mode,
    /// including its normal ban on saving automatic decisions, recovery and preferences.
    fn prepare_save(&mut self, files: &[PathBuf; 2]) -> Result<(Saved, Option<Documents>), Stop> {
        let mode = self
            .m
            .export_mode
            .as_mut()
            .expect("export mode set before opening");
        let flags = &mode.settings;
        if flags.preset_file.is_some()
            || (flags.target.is_none() && flags.preset.is_none() && flags.set.is_empty())
        {
            return Err(Stop::Refused(
                2,
                "--save needs --set, --target or --preset with a preset id".into(),
            ));
        }
        let was = files.each_ref().map(|p| observe(p));
        let root = &self.req.folder;
        // Only the stale count needs the old project. Resolve joins, groups and types with
        // the same settings as the requested export before choosing a destination for each edit.
        let mut previous = BTreeMap::new();
        if !flags.files.is_empty() && (flags.target.is_some() || flags.preset.is_some()) {
            let settings = take_flags(mode);
            self.m.open_folder(root.clone());
            self.m.refresh_known_paths();
            self.settle(RunPhase::Opening)?;
            for item in &self.m.items {
                if let Some(job) = &item.job {
                    previous.insert(item.key.clone(), job.profile.clone());
                }
            }
            self.m.export_mode.as_mut().unwrap().settings = settings;
        }
        self.m.open_folder(root.clone());
        self.m.refresh_known_paths();
        self.settle(RunPhase::Opening)?;
        if let Some(why) = self.m.type_export_error() {
            return Err(Stop::Refused(2, why));
        }
        let mut project = ProjectDoc::open(root);
        let mut sets = SetsDoc::open_text(root);
        self.progress(RunPhase::Checking);
        self.go_on()?;
        let check = |p: &ProjectDoc, s: &SetsDoc| {
            unchanged_document(&files[0], &was[0], p.disk_sha256(), p.read_only())?;
            unchanged_document(&files[1], &was[1], s.disk_sha256(), s.read_only())
        };
        check(&project, &sets)?;
        if self.m.plan_failed {
            return Err(Stop::Refused(
                self.m.plan_exit_code.unwrap_or(3),
                super::check::plan_failure(self.m).text,
            ));
        }
        if !self.req.files.is_empty() {
            self.m
                .select_export_files(&self.req.files)
                .map_err(|why| Stop::Refused(2, why))?;
        }
        let mode = self.m.export_mode.as_mut().unwrap();
        let flags = take_flags(mode);
        // Keep the flag's provenance even when the saved document now agrees.
        mode.settings.target.clone_from(&flags.target);
        let mut edits = Saved { flags, previous };
        let skipped = project.skip_paths();
        project.hold();
        sets.hold();
        edits.edit(self.m, &mut project, &mut sets)?;
        self.m.set_scope(None);
        project.release();
        sets.release();
        if let Some(bad) = project.skip_paths().difference(&skipped).next() {
            return Err(Stop::Refused(
                2,
                format!(
                    "--save: the project cannot use {} in sdc.toml",
                    bad.join(".")
                ),
            ));
        }
        check(&project, &sets)?;
        self.go_on()?;
        if self.req.dry_run {
            project.preview_saved();
            return Ok((edits, Some((project, sets.with_records()))));
        }
        let wrote = project.is_dirty();
        if wrote {
            project
                .save(false)
                .map_err(|e| Stop::Refused(1, format!("Cannot save sdc.toml: {e}")))?;
        }
        if sets.is_dirty() {
            sets.save(false).map_err(|e| {
                let first = if wrote { "sdc.toml was saved. " } else { "" };
                Stop::Refused(1, format!("{first}Cannot save sdc-project.toml: {e}"))
            })?;
        }
        Ok((edits, None))
    }

    fn review(&mut self, preview: Option<Documents>) -> Result<(), Stop> {
        self.go_on()?;
        let root = &self.req.folder;
        let documents = if let Some(path) = &self.req.flags.config {
            let name = path.display();
            if path.is_dir() {
                return Err(Stop::Refused(
                    2,
                    format!("--config needs a file. {name} is a folder"),
                ));
            }
            let doc = ProjectDoc::open_file(path.clone());
            if let Some(why) = doc.error() {
                return Err(Stop::Refused(2, format!("--config can't be used: {why}")));
            }
            if doc.disk_sha256().is_none() {
                return Err(Stop::Refused(2, format!("--config {name} does not exist")));
            }
            // The model's generated [files] entries and sdc-project.toml share the input root.
            if !doc.file_keys().is_empty()
                && !path
                    .parent()
                    .is_some_and(|p| engine::publish::same_file(p, root).unwrap_or(false))
            {
                return Err(Stop::Refused(2, format!("--config {name} has [files] entries. Use a config in the project folder {}", root.display())));
            }
            Some((doc, SetsDoc::open(root)))
        } else {
            preview
        };
        self.m.open_with_documents(root.clone(), true, documents);
        self.m.refresh_known_paths();
        self.settle(RunPhase::Opening)?;
        if !self.req.files.is_empty() && !self.m.plan_failed {
            // Open Review before polling again: an idle scope ends on the next poll.
            self.m
                .select_export_files(&self.req.files)
                .map_err(|why| Stop::Refused(2, why))?;
        }
        self.m.open_review();
        self.settle(RunPhase::Checking)
    }

    /// One export from the opened folder on. `Ok`: its run started and ended, and whether it left undecided textures out;
    /// or the plan of a dry run is in `r`, with its exit code.
    /// `unchanged`: the two toml files are still as they were before this call.
    fn attempt(
        &mut self,
        r: &mut ExportResult,
        unchanged: &dyn Fn() -> Result<bool, Stop>,
        preview: Option<Documents>,
    ) -> Result<bool, Stop> {
        self.review(preview)?;
        if let Some(why) = self.m.type_export_error() {
            return Err(Stop::Refused(2, why));
        }
        if !self.m.plan_failed {
            r.target = Some(self.m.target_id());
            r.target_name = self.m.target_rules.as_ref().map(|r| r.name.clone());
        }
        let seen = inspect(self.m, self.cancel).map_err(|_| Stop::Cancelled)?;
        if let Some(mode) = self.m.export_mode.as_mut().filter(|mode| mode.foreign) {
            mode.approvals = approvals(&seen);
            self.m.review_json_cache.take();
            self.m.review_writes_cache.take();
        }
        self.check(r, &seen)?;
        if self.req.dry_run {
            self.plan(r, &seen)?;
            return match unchanged()? {
                true => Ok(false),
                false => Err(Stop::Changed),
            };
        }
        // Said before the last look at the files, so that nothing but the press follows that look.
        self.progress(RunPhase::Converting);
        let same = unchanged()?;
        self.go_on()?;
        if !same {
            return Err(Stop::Changed);
        }
        let skipped = self.m.undecided() > 0;
        self.press()?;
        // The worker has the command's token, so a cancel ends the run itself and what it wrote is recorded.
        loop {
            self.progress(match self.m.export.detail {
                None => RunPhase::Converting,
                Some(_) => RunPhase::Finishing,
            });
            if self.m.export_finished() {
                return Ok(skipped);
            }
            self.m.poll();
            for e in self.events.try_iter() {
                (self.send)(FromProgram::Event(Box::new(e)));
            }
            if !self.m.export_finished() {
                std::thread::sleep(POLL);
            }
        }
    }

    fn go_on(&self) -> Result<(), Stop> {
        match self.cancel.is_cancelled() {
            true => Err(Stop::Cancelled),
            false => Ok(()),
        }
    }

    /// Polls until nothing is under way that could change the export.
    fn settle(&mut self, phase: RunPhase) -> Result<(), Stop> {
        loop {
            self.progress(phase);
            self.go_on()?;
            self.m.poll();
            // A worker that panicked may never let the model settle. `check` tells a failed plan.
            if let Some(why) = self.m.take_error().filter(|_| !self.m.plan_failed) {
                return Err(Stop::Refused(3, why));
            }
            let selecting = phase == RunPhase::Opening && !self.req.files.is_empty();
            if (selecting && self.m.plan_settled()) || (!selecting && self.m.settled()) {
                return self.go_on();
            }
            std::thread::sleep(POLL);
        }
    }

    fn progress(&mut self, phase: RunPhase) {
        let (done, total) = match phase {
            RunPhase::Opening | RunPhase::Checking => self.m.plan_progress.unwrap_or_default(),
            RunPhase::Converting | RunPhase::Finishing => self.m.export.progress(),
        };
        if self.said.replace((phase, done, total)) != Some((phase, done, total)) {
            (self.send)(FromProgram::Progress { phase, done, total });
        }
    }

    /// What the settled model says of the project, and whether that stops the export.
    fn check(&mut self, r: &mut ExportResult, seen: &Inspected) -> Result<(), Stop> {
        let m = &*self.m;
        check_config(m, seen).map_err(|why| Stop::Refused(2, why))?;
        let checked = check(m, seen);
        // A cancelled check has a part of its lists.
        self.go_on()?;
        r.roots = written(m);
        r.choices = choices(m);
        r.skipped_settings = super::check::skipped_settings(m);
        r.blocks = checked.blocks;
        r.questions = checked.questions;
        r.recovery = checked.recovery;
        r.recovery_unread = checked.recovery_unread;
        r.nif_drafts = checked.nif_drafts;
        r.scan = checked.scan;
        r.notes = checked.notes;
        if m.keep_shared_json() {
            let flags = if self.req.flags.config.is_some() {
                "--config, --preset or --target"
            } else {
                "--preset or --target"
            };
            r.notes.push(format!("PGPatcher JSON left unchanged. A set without an entry gets one on the next export without {flags}."));
        }
        if self.req.dry_run {
            r.notes.extend_from_slice(&seen.notices);
        }
        let stop = |code, why: &str| Err(Stop::Refused(code, why.to_string()));
        if let Some(why) = checked.usage {
            return stop(2, &why);
        }
        if m.plan_failed {
            let why = r.blocks.first().map_or("Planning failed", |b| &b.text);
            return stop(m.plan_exit_code.unwrap_or(3), why);
        }
        if !r.blocks.is_empty() {
            return stop(1, "Nothing was exported: correct what blocks the export");
        }
        if !r.questions.is_empty() && !self.req.accept_questions && !self.req.dry_run {
            return stop(
                1,
                "Nothing was exported: questions are open. Answer them, or pass --accept-questions",
            );
        }
        Ok(())
    }

    /// What the run would do, and the code it would end with (Note PX34).
    fn plan(&self, r: &mut ExportResult, seen: &Inspected) -> Result<(), Stop> {
        let m = &*self.m;
        let stopped = || stopped(m, self.cancel);
        (r.planned, r.entries) = ready::plan(m, seen, &stopped).ok_or(Stop::Cancelled)?;
        r.notes
            .extend(m.unreadable.iter().map(|w| w.message.clone()));
        let open = !r.questions.is_empty() && !self.req.accept_questions;
        if open {
            let why = "Questions are open. Answer them, or pass --accept-questions";
            r.message = Some(why.into());
        }
        let lacks = r.entries.iter().any(|e| e.failed);
        let short = lacks || !m.unreadable.is_empty() || m.undecided() > 0;
        r.exit_code =
            i32::from(open || short || r.planned.iter().any(|f| !f.state.succeeds(f.kind)));
        Ok(())
    }

    /// Review's Export. `Ok`: the run has started.
    fn press(&mut self) -> Result<(), Stop> {
        self.m.export_from_review();
        if self.m.export.running.is_some() {
            return Ok(());
        }
        self.go_on()?;
        if self.m.status_note.as_deref() == Some(PLAN_CHANGED) {
            return Err(Stop::Changed);
        }
        let why = self.m.take_error().or_else(|| self.m.review_gate().err());
        let why = why.unwrap_or_else(|| self.m.status_line.clone());
        Err(Stop::Refused(
            1,
            format!("Nothing was exported: the export did not start: {why}"),
        ))
    }
}

/// How long the loops sleep between two polls.
const POLL: Duration = Duration::from_millis(10);

/// What `--overwrite-foreign` lets the finishers replace: the bytes the look saw, at the path it saw them. The engine gets
/// its own scope.
pub(super) fn approvals(seen: &Inspected) -> Approvals {
    let theirs = seen.json.iter().filter(|f| f.state == DiskState::Edited);
    let approval = theirs.filter_map(|f| {
        let sha = f.sha256.clone()?;
        Some((path_key(&f.path), (f.path.clone(), sha)))
    });
    approval.collect()
}

/// The run started and ended. `skipped`: it left undecided textures out.
fn ended(r: &mut ExportResult, m: &mut AppModel, skipped: bool, cancel: &CancelToken) {
    let detail = m.export.detail.take().unwrap_or_default();
    let code = detail.exit_code();
    r.validated = m.export.validated;
    let (files, unread) = dds(m, &detail, &r.roots);
    r.files = files;
    r.files.append(&mut m.export.files);
    r.omissions = std::mem::take(&mut m.export.omissions);
    r.record_failures = std::mem::take(&mut m.export.record_failures);
    r.notes.append(&mut m.export.notes);
    r.message = match (&detail.failed, &detail.run) {
        (Some(f), _) => Some(f.message.clone()),
        (None, Some(RunDetail::Also(s))) => s
            .error
            .as_ref()
            .map(|(phase, why, _)| format!("The {} phase failed: {why}", phase_name(*phase))),
        _ => None,
    };
    // A panic of another worker while the export ran.
    r.notes.extend(
        m.take_error()
            .filter(|said| r.message.as_ref() != Some(said)),
    );
    r.run = totals(detail);
    let lacks = r.files.iter().any(FileOutcome::is_failure)
        || r.omissions.iter().any(|o| o.failure)
        || !r.record_failures.is_empty()
        || skipped
        || unread;
    // Read last: neither the engine nor the finishers know of a cancel that came after their part.
    let cancelled = cancel.is_cancelled();
    if cancelled && r.message.is_none() {
        r.message = Some("The export was cancelled".into());
    }
    r.exit_code = match code {
        2 | 3 => code,
        _ if cancelled || lacks => 1,
        _ => code,
    };
}

fn totals(detail: ExportDetail) -> RunTotals {
    let also = |run| match run {
        Some(RunDetail::Also(s)) => Some(s.into()),
        _ => None,
    };
    match (detail.failed, detail.run) {
        (Some(f), run) => RunTotals::Stopped {
            exit_code: f.exit_code,
            message: f.message,
            unmade: f.unmade,
            lines: f.lines,
            also: also(run),
        },
        (None, Some(RunDetail::Plain { summary, lines, .. })) => RunTotals::Plain {
            summary: summary.into(),
            lines,
        },
        (None, Some(RunDetail::Also(s))) => RunTotals::Also(s.into()),
        (None, None) => RunTotals::None,
    }
}

/// The DDS files of the run in the folders `roots`, by path, and whether a folder or file of the project could not be read,
/// which the totals name. Only the events say which files were written or were up to date; the engine's lists have the
/// others. An undecided texture has no row: it is a question.
fn dds(m: &AppModel, detail: &ExportDetail, roots: &[PathBuf]) -> (Vec<FileOutcome>, bool) {
    // By whether the PBR phase said it: the keys of an Also folder start with its name, which a folder of the
    // project can have too.
    let mut failed_sets: HashMap<(bool, &str), &str> = HashMap::new();
    let pbr_batch = m.export.events.first().map(|e| &e.batch);
    let mut unread = false;
    let mut planned: HashMap<(&str, &str), &Path> = HashMap::new();
    let mut set_keys: HashMap<&Path, &str> = HashMap::new();
    let mut rows: BTreeMap<&Path, (FileState, Option<String>)> = BTreeMap::new();
    for e in &m.export.events {
        let Some(key) = &e.job else {
            continue;
        };
        // Two folders can have one key, and each has a batch of its own.
        let at = (e.batch.as_str(), key.as_str());
        let (state, valid) = match &e.kind {
            EventKind::FilePlanned { job } => {
                planned.insert(at, &job.output);
                set_keys.insert(&job.output, &job.set_key);
                continue;
            }
            // One that fails before it is planned has no other event with its set.
            EventKind::FileFailed { .. } => {
                let at = (Some(&e.batch) == pbr_batch, key.as_str());
                failed_sets.extend(e.set.as_deref().map(|set| (at, set)));
                continue;
            }
            EventKind::FileDone { validation, .. } => (FileState::Written, validation.passed),
            EventKind::FileSkipped {
                kind: SkipKind::UpToDate,
                reason,
                ..
            } => (
                FileState::Current,
                !reason.ends_with(CHECKED_IN_PLACE_FAILED),
            ),
            _ => continue,
        };
        // The event's own path is a text, which can't hold every name.
        if let Some(path) = planned.get(&at) {
            rows.insert(path, (state, (!valid).then(|| "failed validation".into())));
        }
    }
    let kept = m.export.not_written.iter();
    for row in kept.filter(|r| r.kind == RowKind::Dds) {
        let why = row.entry.reason.to_string();
        rows.insert(&row.entry.path, (FileState::Kept, Some(why)));
    }
    let (phases, stopped): (Vec<&BatchSummary>, _) = match &detail.run {
        Some(RunDetail::Plain { summary, .. }) => (vec![summary], &[][..]),
        Some(RunDetail::Also(s)) => (s.phases.iter().map(|(_, s)| s).collect(), &s.unmade[..]),
        None => (vec![], &[][..]),
    };
    let roots = roots.iter().filter_map(|r| Some((r, m.planned_root(r)?)));
    let roots: Vec<(&PathBuf, PathBuf)> = roots.collect();
    // The keys of the folders behind the first start with the folder's name.
    let failed_set = |path: &Path| {
        roots.iter().enumerate().find_map(|(i, (folder, root))| {
            let key = output_key(root, path);
            let name = folder.file_name().filter(|_| i > 0);
            let key = name.map_or(key.clone(), |n| format!("{}/{key}", n.to_string_lossy()));
            failed_sets.get(&(i == 0, key.as_str())).copied()
        })
    };
    let failed = detail.failed.iter().flat_map(|f| &f.unmade);
    let unmade = phases.iter().flat_map(|s| &s.unmade);
    for u in unmade.chain(stopped).chain(failed) {
        let state = match u.why {
            Why::NotRun if u.is_cancelled() => FileState::Cancelled,
            Why::Failed | Why::Recipe | Why::NotRun => FileState::Failed,
            Why::Unreadable => {
                unread = true;
                continue;
            }
            Why::LeftOut if engine::outcome::ExportRow::Unmade(u).skipped_existing() => {
                FileState::Kept
            }
            Why::NotConverted | Why::LeftOut => continue,
        };
        if let Some(path) = &u.output {
            if let Some(set) = failed_set(path) {
                set_keys.entry(path).or_insert(set);
            }
            rows.insert(path, (state, Some(u.reason.clone())));
        }
    }
    for (_, path) in phases.iter().flat_map(|s| &s.cancelled_to) {
        rows.insert(path, (FileState::Cancelled, Some("cancelled".into())));
    }
    // A set's key starts with the output root of its folder.
    let id = |key: &str| (roots.iter().map(|(_, r)| set_id(r, key))).find(|id| id != key);
    let row = |(path, (state, why)): (&Path, _)| FileOutcome {
        kind: FileKind::Dds,
        set: set_keys.get(path).and_then(|key| id(key)),
        path: path.to_path_buf(),
        state,
        why,
    };
    (rows.into_iter().map(row).collect(), unread)
}

#[cfg(test)]
#[test]
fn plan_usage_precedes_folder_and_also_checks() {
    for destination in [true, false] {
        let settings =
            "preset='cs-quality'\n[export]\nalso=['vanilla']\n[export.names]\npbr='textures'";
        let reason = "Preset cs-quality does not match Classic Skyrim";
        let dir = tempfile::tempdir().unwrap();
        let m = reviewed(dir.path(), &format!("target='trial'\n{settings}"), None);
        assert_eq!(m.plan_exit_code, Some(2), "{}", m.status_line);
        let checked = super::check::checked(&m, &Inspected::default(), destination);
        let [issue] = &checked.blocks[..] else {
            panic!("{checked:?}")
        };
        assert!(issue.text.contains(reason), "{issue:?}");
    }
}

#[cfg(test)]
#[test]
fn custom_mode_parks_also_before_planning_the_destination() {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("out");
    let m = reviewed(
        d.path(),
        "target='trial'\n[export]\nalso=['vanilla']\n[export.names]\npbr='textures'",
        Some(out.clone()),
    );
    assert!(!m.plan_failed, "{}", m.status_line);
    assert!(!m.also_on());
    assert_eq!(m.output_root(), out);
    let checked = check(&m, &Inspected::default());
    assert!(checked.usage.is_none());
    assert_eq!(
        checked
            .notes
            .iter()
            .filter(|n| n.contains("Also export is off"))
            .count(),
        1
    );
}

#[cfg(test)]
#[test]
fn inventory_reports_a_config_error_as_usage() {
    let dir = tempfile::tempdir().unwrap();
    let m = reviewed(dir.path(), "", Some(dir.path().join("out")));
    assert!(!m.plan_failed, "{}", m.status_line);
    std::fs::write(dir.path().join("config.toml"), "target='Missing'").unwrap();
    let seen = inspect(&m, &CancelToken::default()).unwrap();
    let checked = check(&m, &seen);
    assert!(checked.blocks.is_empty(), "{checked:?}");
    assert!(checked.usage.unwrap().contains("Missing"));
}

#[cfg(test)]
fn reviewed(dir: &Path, settings: &str, out: Option<PathBuf>) -> AppModel {
    let (mut m, req, cancel, events) = trial_command(dir, settings, out);
    let mut c = Export {
        m: &mut m,
        req: &req,
        cancel: &cancel,
        events,
        send: &mut |_| {},
        said: None,
    };
    assert!(c.review(None).is_ok());
    m
}

#[cfg(test)]
fn trial_command(
    dir: &Path,
    settings: &str,
    out: Option<PathBuf>,
) -> (AppModel, ExportRequest, CancelToken, Receiver<EngineEvent>) {
    let root = dir.join("mod");
    std::fs::create_dir_all(root.join("textures")).unwrap();
    image::RgbImage::from_pixel(32, 32, image::Rgb([128, 128, 255]))
        .save(root.join("textures/wall_n.png"))
        .unwrap();
    std::fs::write(
        dir.join("Trial.toml"),
        include_str!("../../../../../targets/classic-skyrim.toml"),
    )
    .unwrap();
    std::fs::write(root.join("sdc.toml"), settings).unwrap();
    let mut m = AppModel::new(
        Default::default(),
        None,
        std::sync::Arc::new(engine::session::Session::new().unwrap()),
    );
    let req = ExportRequest {
        folder: root,
        out,
        ..Default::default()
    };
    let cancel = CancelToken::default();
    let (to, events) = channel();
    configure(&mut m, &req, &cancel, Some(to)).unwrap();
    m.export_mode.as_mut().unwrap().settings.targets_dir = Some(dir.into());
    std::fs::write(dir.join("config.toml"), "target='cs'").unwrap();
    m.user_config = Some(dir.join("config.toml"));
    (m, req, cancel, events)
}

#[cfg(test)]
#[test]
fn named_target_is_pinned_from_review_through_inventory_and_export() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Trial.toml");
    let (mut m, req, cancel, events) =
        trial_command(dir.path(), "target='trial'", Some(dir.path().join("out")));
    let mut edited = false;
    let mut send = |e| {
        if matches!(
            e,
            FromProgram::Progress {
                phase: RunPhase::Checking,
                ..
            }
        ) {
            std::fs::write(&file, "broken").unwrap();
            edited = true;
        }
    };
    let mut c = Export {
        m: &mut m,
        req: &req,
        cancel: &cancel,
        events,
        send: &mut send,
        said: None,
    };
    let mut r = nothing_yet(&req);
    if let Err(stop) = c.attempt(&mut r, &|| Ok(true), None) {
        if let Stop::Refused(code, why) = stop {
            panic!("{code} {why}")
        }
        panic!("interrupted");
    }
    assert!(edited);
    assert_eq!(r.target_name.as_deref(), Some("Classic Skyrim"));
    assert!(dir.path().join("out/textures/wall_n.dds").exists());
}

#[cfg(test)]
#[test]
fn review12_failure_cannot_be_a_requested_skip() {
    let mut m = AppModel::new(
        Default::default(),
        None,
        std::sync::Arc::new(engine::session::Session::new().unwrap()),
    );
    for (kind, state, code) in [
        (FileKind::Dds, FileState::Kept, 0),
        (FileKind::Dds, FileState::Failed, 1),
        (FileKind::Dds, FileState::Cancelled, 1),
        (FileKind::PgPatcher, FileState::Kept, 1),
    ] {
        m.export.detail = Some(
            RunDetail::Plain {
                summary: Default::default(),
                lines: vec![],
                sources: Default::default(),
            }
            .into(),
        );
        m.export.files.push(
            FileOutcome::new(kind, None, Path::new("file"), state)
                .because(engine::api::SKIPPED_EXISTING),
        );
        let mut r = nothing_yet(&ExportRequest::default());
        ended(&mut r, &mut m, false, &CancelToken::default());
        assert_eq!(r.exit_code, code, "{kind:?} {state:?}");
    }
}
