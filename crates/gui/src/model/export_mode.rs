//! Note PX: the model as `sdc export` runs it. It exports what the window would and saves no document.
use super::{history, AppModel, Approvals, Dialog};
use crate::project::ProjectDoc;
use crate::sets_doc::SideWrite;
use engine::api::CancelToken;
use engine::command_wire::{Choice, RecordFailure};
use engine::events::EngineEvent;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

/// Set before `open_folder` and left as it is until the model is dropped: no cached view is keyed by it.
#[derive(Default)]
pub struct ExportMode {
    /// `-o`, absolute: the export folder and the Also export location in one, whatever the project saved.
    pub out: Option<PathBuf>,
    /// The whole command's token, the export worker's too.
    pub cancel: CancelToken,
    /// Gets every event of the run, `Progress` too, before the model reads it.
    pub events: Option<Sender<EngineEvent>>,
    /// Replace files Tessalith did not write (`OverwriteScope::Foreign`).
    pub foreign: bool,
    pub ev: engine::api::EvScope,
    pub flags: engine::command_wire::RunFlags,
    pub settings: ExportSettings,
    /// What the JSON and copy finishers may replace.
    pub approvals: Approvals,
}

/// Resolve the file and parse the overrides once, before the opening plan.
#[derive(Default)]
pub struct ExportSettings {
    /// After --save, the same engine type decisions apply but the document now supplies the values.
    pub(super) saved: bool,
    pub(super) files: BTreeSet<String>,
    /// A shader flag chooses the type policy of every member, without extending file overrides.
    pub(super) shader_sets: BTreeSet<String>,
    pub(super) target: Option<engine::target_file::TargetId>,
    pub(super) targets_dir: Option<PathBuf>,
    pub(super) command_targets: std::sync::Arc<engine::target_file::CommandTargets>,
    pub(super) preset: Option<String>,
    pub(super) preset_file: Option<PathBuf>,
    pub(super) set: Vec<engine::overrides::SetOverride>,
}

impl TryFrom<&engine::command_wire::RunSettings> for ExportSettings {
    type Error = String;

    fn try_from(s: &engine::command_wire::RunSettings) -> Result<Self, String> {
        let (preset, preset_file) = match &s.preset {
            Some(p) if p.to_ascii_lowercase().ends_with(".toml") => {
                (engine::presets::preset_file_id(p)?, Some(PathBuf::from(p)))
            }
            id => (id.clone(), None),
        };
        Ok(Self {
            saved: false,
            files: BTreeSet::new(),
            shader_sets: BTreeSet::new(),
            target: s.target.clone(),
            targets_dir: Some(crate::targets_dir()?),
            command_targets: Default::default(),
            preset,
            preset_file,
            set: s
                .set
                .iter()
                .map(|s| engine::overrides::parse_set(s))
                .collect::<Result<_, _>>()?,
        })
    }
}

/// Tests: what `AppModel::before_finishers` and `before_walk` run once.
#[cfg(feature = "test-hooks")]
pub type TestHook = Box<dyn FnOnce(&AppModel)>;

/// Every `[files]` setting of an `sdc.toml` text by full key and field. As written: a value the engine can't use is one.
fn file_settings(text: &str) -> BTreeMap<(String, String), serde_json::Value> {
    let Some(doc) = ProjectDoc::from_snapshot(text) else {
        return BTreeMap::new();
    };
    let fields = |key: String| {
        let all = doc.entry_fields(&key).into_iter();
        all.map(move |(field, value)| ((key.clone(), field), value))
    };
    doc.file_keys().into_iter().flat_map(fields).collect()
}

/// What a call that would write a project file answers in export mode, when it answers at all.
pub(super) const SAVES_NOTHING: &str = "sdc export changes no project file";

impl AppModel {
    pub(super) fn config_name(&self) -> &str {
        self.export_mode
            .as_ref()
            .and_then(|mode| mode.flags.config.as_deref())
            .and_then(Path::to_str)
            .unwrap_or("sdc.toml")
    }

    /// Note PX19: export mode writes no document, no gui.toml, no crash backup and no read-only flag of theirs. Each call
    /// of the model that would asks here itself, so none relies on not being called.
    pub(super) fn saves_nothing(&self) -> bool {
        self.export_mode.is_some()
    }

    /// Nothing is under way or due that could still change what an export writes or asks. The target mod's read and the
    /// tile images are not waited for: they are only shown. Of a look at the slot paths only the answers count that a
    /// question or a note needs.
    pub fn settled(&self) -> bool {
        self.plan_settled() && !super::slot_paths::look_due(self)
    }

    pub(super) fn plan_settled(&self) -> bool {
        !self.working() && !self.export_queued() && !self.known_pending
    }

    /// A temporary project-wide mode, preset or config must not change another set's shared JSON.
    pub(super) fn keep_shared_json(&self) -> bool {
        self.export_mode.as_ref().is_some_and(|mode| {
            let s = &mode.settings;
            !s.files.is_empty()
                && !s.saved
                && (s.target.is_some() || s.preset.is_some() || mode.flags.config.is_some())
        })
    }

    /// The export reached its end: every file is written, and an Also export's folders are walked.
    pub fn export_finished(&self) -> bool {
        self.export.finished
    }

    pub(super) fn has_run_settings(&self) -> bool {
        self.export_mode.as_ref().is_some_and(|mode| {
            let s = &mode.settings;
            s.saved || s.target.is_some() || s.preset.is_some() || !s.set.is_empty()
        })
    }

    /// File flags leave the rest of the plan to the window, including other sets' shared JSON entries.
    pub(super) fn uses_engine_types(&self, key: &str) -> bool {
        self.export_mode.as_ref().is_some_and(|mode| {
            let files = &mode.settings.files;
            !files.is_empty()
                && self.has_run_settings()
                && self.item(key).is_some_and(|i| {
                    i.set_key
                        .as_ref()
                        .is_some_and(|set| mode.settings.shader_sets.contains(set))
                        || i.export_inputs()
                            .any(|p| files.contains(&engine::publish::path_key(p)))
                })
        })
    }

    /// The first plan already used the picks for joins. Give the JSON writers the same picks, under
    /// their full ids, without the follow-up edits that a change in the window would make.
    pub(super) fn apply_run_shaders(
        &mut self,
        view: &super::items::PlanView,
    ) -> Result<(), crate::worker::PlanFailure> {
        let Some(mode) = &mut self.export_mode else {
            return Ok(());
        };
        let (picks, stale) = engine::api::match_shaders(
            &view.output_root,
            view.sets.iter().map(|s| &s.key),
            &BTreeMap::new(),
            &mode.settings.set,
        );
        if let Some(id) = stale.first() {
            return Err(crate::worker::PlanFailure {
                message: format!("--set set:{id}.shader: no set named '{id}' in this project"),
                exit_code: 2,
            });
        }
        if !mode.settings.files.is_empty() && !mode.settings.saved {
            mode.settings.shader_sets = picks.keys().cloned().collect();
        }
        if let Some(doc) = &mut self.sets_doc {
            for (key, shader) in picks {
                doc.set_shader(&engine::sets::set_id(&view.output_root, &key), Some(shader));
            }
        }
        Ok(())
    }

    /// The `[files]` settings the app made by itself since `sdc.toml` was read, by full key and field. Compared with the
    /// text as read, never with the file: another program's later edit is none.
    pub fn choices_made(&self) -> Vec<Choice> {
        let mut made = BTreeMap::new();
        let selected = self
            .export_mode
            .as_ref()
            .is_some_and(|mode| !mode.settings.files.is_empty());
        if !self.has_run_settings() || selected {
            if let Some(doc) = self.project.as_ref() {
                let mut read = file_settings(doc.saved_text());
                for (at, value) in file_settings(&doc.text()) {
                    if read.remove(&at).as_ref() != Some(&value) {
                        made.insert(at, Some(value));
                    }
                }
                made.extend(read.into_keys().map(|at| (at, None)));
            }
        }
        if self.has_run_settings() {
            use super::items::{ItemKind, ItemStatus};
            for item in &self.items {
                let own = matches!(item.kind, ItemKind::Image | ItemKind::Dds)
                    && !matches!(
                        item.status,
                        ItemStatus::PackedInto(_) | ItemStatus::Skipped(_)
                    );
                let Some(job) = item.job.as_ref().filter(|_| own) else {
                    continue;
                };
                if selected && !self.uses_engine_types(&item.key) {
                    continue;
                }
                for (field, value) in self.automatic_values(&item.key, job) {
                    if value.is_some() {
                        made.insert((item.key.clone(), field.into()), value);
                    }
                }
            }
        }
        let choice = |((key, field), value)| Choice { key, field, value };
        made.into_iter().map(choice).collect()
    }

    /// Closes the open dialog, which nobody can answer here, and says what it was.
    pub fn take_error(&mut self) -> Option<String> {
        Some(match self.dialog.take()? {
            Dialog::Error(text) => text,
            Dialog::ExternalChange(kind) => {
                format!("{} was changed by another program", kind.file())
            }
            other => format!("a question only the window can answer: {other:?}"),
        })
    }

    /// Note PX25: the folders that hold this project's exports, whatever `-o` says: the saved export folder, and the saved
    /// Also location or, with no tick on, its three folders. With a tick on also the location in use, since one folder of
    /// an Also export can be named `textures` and the next one's layout is read after it.
    pub(super) fn own_exports(&self) -> Vec<PathBuf> {
        let mut own: Vec<_> = self
            .project_export_ref()
            .map(Path::to_path_buf)
            .into_iter()
            .collect();
        let also = self.sets_doc.as_ref().and_then(|d| d.also_location());
        if self.also_root().is_some() {
            own.extend(also);
            own.push(self.also_location());
        } else if let Some(location) = also {
            own.extend(self.with_also_config(|c| self.folders_in(c, location)));
        }
        own
    }

    /// Where a plan into `export` puts its files and its manifest (`BatchRequest::output_root`); `None` with no folder open.
    pub(super) fn planned_root(&self, export: &Path) -> Option<PathBuf> {
        let root = self.root.as_ref()?;
        Some(engine::discover::effective_output_root(
            root,
            export,
            &self.own_exports(),
        ))
    }

    /// The command was cancelled: no JSON kind starts any more.
    pub(super) fn command_cancelled(&self) -> bool {
        self.export_mode
            .as_ref()
            .is_some_and(|mode| mode.cancel.is_cancelled())
    }

    /// Names the files among `done`, written or adopted by a finisher, that `shas` cannot hold a record of. Call it
    /// before the finisher returns for having no record to write.
    pub(super) fn report_unrecordable<'a>(
        &mut self,
        shas: &BTreeMap<String, String>,
        done: impl IntoIterator<Item = &'a Path>,
    ) {
        if self.export_mode.is_none() {
            return;
        }
        let lost = done
            .into_iter()
            .filter(|path| history::record_for(shas, path).is_none());
        let why = "hash not recorded: its path is not valid Unicode, or holds U+FFFD";
        let lost = lost.map(|path| failure(path, why)).collect();
        self.export.add_record_failures(lost);
    }

    /// Names the files of `touched` when `side`, the sidecar's write, recorded none of them.
    pub(super) fn report_unrecorded(
        &mut self,
        side: &std::io::Result<SideWrite>,
        touched: &BTreeSet<String>,
    ) {
        if self.export_mode.is_none() {
            return;
        }
        let why = match side {
            Ok(SideWrite::Written | SideWrite::Unchanged) => return,
            Ok(SideWrite::Locked) => super::SIDECAR_LOCKED.to_string(),
            Ok(SideWrite::Refused { reason, .. }) => {
                format!("hash not recorded: _sdc/generated.json was kept ({reason})")
            }
            Err(e) => format!("hash not recorded: {e}"),
        };
        let lost = touched.iter().map(|key| failure(Path::new(key), &why));
        self.export.add_record_failures(lost.collect());
    }
}

fn failure(path: &Path, why: &str) -> RecordFailure {
    RecordFailure {
        // A record's key and a JSON path hold `/`; the components are joined the system's way.
        path: path.components().collect(),
        why: why.to_string(),
    }
}

#[cfg(test)]
mod tests {
    /// An export waits only behind work `busy` counts, so only a model set by hand shows that the wait itself counts.
    #[test]
    fn a_queued_export_is_not_settled() {
        let mut m = super::super::tests::bare_model();
        assert!(m.settled());
        m.export_after_plan = true;
        assert!(!m.busy() && !m.settled());
    }
}
