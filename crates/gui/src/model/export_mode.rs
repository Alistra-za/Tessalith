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
pub struct ExportMode {
    /// `-o`, absolute: the export folder and the Also export location in one, whatever the project saved.
    pub out: Option<PathBuf>,
    /// The whole command's token, the export worker's too.
    pub cancel: CancelToken,
    /// Gets every event of the run, `Progress` too, before the model reads it.
    pub events: Option<Sender<EngineEvent>>,
    /// Replace files Tessalith did not write (`OverwriteScope::Foreign`).
    pub foreign: bool,
    /// Encode the outputs of an older encode version again (`EvScope::All`).
    pub ev: bool,
    /// What the JSON and copy finishers may replace.
    pub approvals: Approvals,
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
    /// Note PX19: export mode writes no document, no gui.toml, no crash backup and no read-only flag of theirs. Each call
    /// of the model that would asks here itself, so none relies on not being called.
    pub(super) fn saves_nothing(&self) -> bool {
        self.export_mode.is_some()
    }

    /// Nothing is under way or due that could still change what an export writes or asks. The target mod's read and the
    /// tile images are not waited for: they are only shown. Of a look at the slot paths only the answers count that a
    /// question or a note needs.
    pub fn settled(&self) -> bool {
        !self.working()
            && !self.export_queued()
            && !self.known_pending
            && !super::slot_paths::look_due(self)
    }

    /// The export reached its end: every file is written, and an Also export's folders are walked.
    pub fn export_finished(&self) -> bool {
        self.export.finished
    }

    /// The `[files]` settings the app made by itself since `sdc.toml` was read, by full key and field. Compared with the
    /// text as read, never with the file: another program's later edit is none.
    pub fn choices_made(&self) -> Vec<Choice> {
        let Some(doc) = self.project.as_ref() else {
            return vec![];
        };
        let (mut read, now) = (file_settings(doc.saved_text()), file_settings(&doc.text()));
        let mut made: BTreeMap<_, _> = now
            .into_iter()
            .filter(|(at, value)| read.remove(at).as_ref() != Some(value))
            .map(|(at, value)| (at, Some(value)))
            .collect();
        made.extend(read.into_keys().map(|at| (at, None)));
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
    /// an Also export can be named `textures` and the next one's layout is read after it. Empty in the window.
    pub(super) fn own_exports(&self) -> Vec<PathBuf> {
        if self.export_mode.is_none() {
            return vec![];
        }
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
