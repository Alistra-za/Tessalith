//! File pickers off the UI thread (Task 6, item 7; DECISIONS AG40-AG44). One service for every picker: the dialog
//! runs on a spawned thread (plain `rfd::FileDialog`; no executor is needed), only one is open at a time, and the
//! result lands in an inbox the owning model drains in its `poll`, tagged with its [`PickerPurpose`].
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What a picker is for; the model that owns the purpose handles the result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerPurpose {
    /// The start screen, the header's Open menu and the command palette: open a folder.
    OpenFolder,
    /// Header: the export folder setting.
    ExportFolder,
    /// Meshes page: an MO2 instance.
    ChooseMo2,
    /// Meshes page: a loose folder to scan.
    ScanFolder,
    /// Export drawer: where to write the report. `generation` is `AppModel::drawer_epoch` at the click, so a report
    /// for an export that was replaced meanwhile is refused.
    SaveReport { generation: u64 },
    /// Review's Also section: where the PBR, Vanilla and CM folders go (TA10).
    AlsoLocation,
    /// Where the marker cube is saved, for the dialog opened as this generation.
    MakeMarker(u64),
    /// Map to target…: the project's target mod folder (Note HL4).
    TargetMod,
    /// A 3D panel's View menu: the HDRI file for its background (`Viewport3d::picker` takes the result itself).
    HdriFile,
    /// The Pack dialog's folder to pack, for the dialog opened as this generation (Note IK9).
    PackInput(u64),
    /// The Pack dialog's destination, for the dialog opened as this generation.
    PackDest(u64),
    /// The Archives view: an archive to browse (Note IL4).
    ArchiveOpen,
    /// The Archives view: the extract destination.
    ArchiveExtractFolder,
    /// The Create tab: the folder to pack, for the pick made as this generation.
    ArchiveCreateInput(u64),
    /// The Create tab: where the archives go, for the pick made as this generation.
    ArchiveCreateDest(u64),
    /// The Create tab: a file to leave out, for the draft with this id.
    ArchiveCreateExclude(u64),
    /// The Meshes view's physics: one of the files it needs.
    #[cfg(feature = "physics")]
    Physics(super::meshes::physics::Role, bool),
}

/// The file picker of the HDRI background: the title and the filter it opens with.
pub fn hdri_spec(start: Option<PathBuf>) -> PickerSpec {
    PickerSpec {
        title: Some("Choose an HDRI"),
        kind: PickerKind::File {
            filter: ("Radiance HDR", &["hdr"]),
        },
        start,
        start_candidates: Vec::new(),
    }
}

/// The hover text of every picker button while one is open ([`Picker::off`]).
pub const BUSY_HOVER: &str = "A file dialog is already open";

/// Their hover until the dialog opens, while its start folder is looked for.
pub const LOOKING_HOVER: &str = "Looking for the folder to start in";

/// How long the dialog waits for its start folder. A network drive that is off takes a minute or more to say so.
const LOOK_LIMIT: Duration = Duration::from_secs(2);

/// What to ask for.
#[derive(Debug, Clone)]
pub enum PickerKind {
    Folder,
    File {
        filter: (&'static str, &'static [&'static str]),
    },
    Save {
        file_name: &'static str,
        filters: &'static [(&'static str, &'static [&'static str])],
        /// The folder the dialog starts in (None: the OS's choice).
        dir: Option<PathBuf>,
    },
}

#[derive(Debug, Clone)]
pub struct PickerSpec {
    pub title: Option<&'static str>,
    pub kind: PickerKind,
    /// The folder the dialog starts in (None: the OS's choice). A `Save` picker has its own `dir`.
    pub start: Option<PathBuf>,
    /// Ordered directories for the picker worker to check before opening the dialog.
    pub start_candidates: Vec<PathBuf>,
}

impl PickerSpec {
    pub fn folder() -> Self {
        PickerSpec {
            title: None,
            kind: PickerKind::Folder,
            start: None,
            start_candidates: Vec::new(),
        }
    }
}

/// The seam tests replace: shows the dialog (blocking the calling thread) and returns the choice.
pub trait PickerBackend: Send + Sync {
    fn pick(&self, spec: &PickerSpec) -> Option<PathBuf>;

    /// The look at a start folder, on a thread of its own.
    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }

    /// The dialog opens after this at the latest, whatever the looks do.
    fn look_limit(&self) -> Duration {
        LOOK_LIMIT
    }
}

struct Native;

impl PickerBackend for Native {
    fn pick(&self, spec: &PickerSpec) -> Option<PathBuf> {
        let mut d = rfd::FileDialog::new();
        if let Some(t) = spec.title {
            d = d.set_title(t);
        }
        if let Some(dir) = &spec.start {
            d = d.set_directory(dir);
        }
        match &spec.kind {
            PickerKind::Folder => d.pick_folder(),
            PickerKind::File { filter } => d.add_filter(filter.0, filter.1).pick_file(),
            PickerKind::Save {
                file_name,
                filters,
                dir,
            } => {
                d = d.set_file_name(*file_name);
                if let Some(dir) = dir {
                    d = d.set_directory(dir);
                }
                for f in *filters {
                    d = d.add_filter(f.0, f.1);
                }
                d.save_file()
            }
        }
    }
}

/// A Save dialog's look at the chosen `path` (spec C11, FS-C75): the entry itself first, so a link there (a symbolic
/// link or junction, dangling or not) is never followed. It is carried as `Unreadable` with the engine's link reason,
/// which the write refuses with; anything else is observed by its bytes.
fn observe_entry(path: &std::path::Path) -> engine::publish::Observation {
    use engine::publish::{link_at, observe, Observation};
    let probe = link_at(path);
    match entry_refusal(&probe) {
        Some(e) => Observation::Unreadable(e),
        // Nothing there: absent, without a read through whatever appears next.
        None if probe.is_err() => Observation::Absent,
        None => observe(path),
    }
}

/// What the probe of a chosen entry (`engine::publish::link_at`) decides for a Save report: a link is refused with the
/// engine's link reason, and an entry whose type the probe could not tell with the probe's error (FS-C81), never read
/// through. `None` (not a link, or nothing there) leaves the decision to the bytes there.
pub fn entry_refusal(probe: &std::io::Result<bool>) -> Option<String> {
    match probe {
        Ok(true) => Some(engine::publish::NotWrittenReason::Link.to_string()),
        Ok(false) => None,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => Some(e.to_string()),
    }
}

/// The first of `candidates` that is a folder. Each look has a thread of its own, so a drive that doesn't answer within
/// the limit loses only its own folder, and its late answer goes nowhere (Note RQ4).
fn start_folder(backend: &Arc<dyn PickerBackend>, candidates: &[PathBuf]) -> Option<PathBuf> {
    let end = Instant::now() + backend.look_limit();
    let looks: Vec<_> = candidates
        .iter()
        .map(|p| {
            let (tx, rx) = channel();
            let (backend, dir) = (backend.clone(), p.clone());
            // A thread that can't start drops `tx`, which counts as no folder.
            let _ = std::thread::Builder::new()
                .name("picker-look".into())
                .spawn(move || tx.send(backend.is_dir(&dir)));
            rx
        })
        .collect();
    candidates
        .iter()
        .zip(looks)
        .find(|(_, rx)| rx.recv_timeout(end.saturating_duration_since(Instant::now())) == Ok(true))
        .map(|(p, _)| p.clone())
}

/// A finished picker. `path` is `None` when the user cancelled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picked {
    pub purpose: PickerPurpose,
    /// The opened folder when the picker started (`None`: no folder, or the purpose is app-wide).
    pub scope: Option<PathBuf>,
    /// The requester (`Picker::owner`); only it takes the result.
    owner: u64,
    interrupted: bool,
    pub path: Option<PathBuf>,
    /// A [`PickerKind::Save`] result only: what was at `path` when the dialog returned (spec C11).
    pub observed: Option<engine::publish::Observation>,
}

struct State {
    backend: Arc<dyn PickerBackend>,
    open: Option<PickerPurpose>,
    /// A close may be cancelled before the native folder picker returns.
    interrupted: Option<u64>,
    /// `open`, but its start folder is still looked for.
    looking: bool,
    inbox: Vec<Picked>,
}

/// A handle on the one picker state; clones share it.
#[derive(Clone)]
pub struct Picker(Arc<Mutex<State>>, u64);

static OWNERS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

thread_local! {
    // The UI thread has one; a test thread (each test is its own thread) gets its own.
    static SHARED: Picker = Picker::new();
}

impl Default for Picker {
    fn default() -> Self {
        Picker::shared()
    }
}

impl Picker {
    pub fn new() -> Picker {
        Picker(
            Arc::new(Mutex::new(State {
                backend: Arc::new(Native),
                open: None,
                interrupted: None,
                looking: false,
                inbox: vec![],
            })),
            0,
        )
    }

    /// The UI thread's picker: the app's models all hold a clone, so one dialog blocks every picker button.
    pub fn shared() -> Picker {
        SHARED.with(|p| {
            Picker(
                p.0.clone(),
                OWNERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            )
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Replace the dialog (tests).
    pub fn set_backend(&self, b: Arc<dyn PickerBackend>) {
        self.lock().backend = b;
    }

    /// Is a dialog open, or about to? Every picker button is off meanwhile, with [`Picker::off`] on hover.
    pub fn busy(&self) -> bool {
        self.lock().open.is_some()
    }

    /// Why every picker button is off now, or `None`.
    pub fn off(&self) -> Option<&'static str> {
        let s = self.lock();
        s.open?;
        Some(if s.looking { LOOKING_HOVER } else { BUSY_HOVER })
    }

    /// Open the dialog on a thread; `false` (nothing started) when one is open already. `scope` is the opened
    /// folder for a result that must be dropped if the folder changed. A repaint is requested when it lands.
    pub fn request(
        &self,
        ctx: &egui::Context,
        purpose: PickerPurpose,
        scope: Option<PathBuf>,
        spec: PickerSpec,
    ) -> bool {
        let backend = {
            let mut s = self.lock();
            if s.open.is_some() {
                return false;
            }
            s.open = Some(purpose);
            s.interrupted = None;
            s.looking = !spec.start_candidates.is_empty();
            s.backend.clone()
        };
        let (me, ctx, owner) = (self.clone(), ctx.clone(), self.1);
        let save = matches!(spec.kind, PickerKind::Save { .. });
        let work = move || {
            // A panicking dialog must not leave the buttons disabled for good.
            let (path, observed) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut spec = spec;
                if !spec.start_candidates.is_empty() {
                    spec.start = start_folder(&backend, &spec.start_candidates);
                    me.lock().looking = false;
                    ctx.request_repaint();
                }
                let path = backend.pick(&spec);
                // shortcut: FS-T1 R4 - a file arriving between the dialog's OK and this observation is taken as the one
                // the dialog confirmed; the OS dialog reports nothing earlier to bind to.
                let observed = path.as_deref().filter(|_| save).map(observe_entry);
                (path, observed)
            }))
            .unwrap_or((None, None));
            {
                let mut s = me.lock();
                s.open = None;
                let interrupted = s.interrupted.take() == Some(owner);
                s.inbox.push(Picked {
                    owner,
                    interrupted,
                    purpose,
                    scope,
                    path,
                    observed,
                });
            }
            ctx.request_repaint();
        };
        if std::thread::Builder::new()
            .name("picker".into())
            .spawn(work)
            .is_err()
        {
            self.lock().open = None;
            return false;
        }
        true
    }

    pub(super) fn interrupt_folder_open(&self) {
        let mut s = self.lock();
        if s.open == Some(PickerPurpose::OpenFolder) {
            s.interrupted = Some(self.1);
        }
        for answer in &mut s.inbox {
            if answer.owner == self.1 && answer.purpose == PickerPurpose::OpenFolder {
                answer.interrupted = true;
            }
        }
    }

    /// The finished pickers this handle asked for, oldest first. Each model and each 3D viewport has its own owner, so a
    /// result reaches only the one that opened the dialog.
    pub fn take(&self) -> Vec<Picked> {
        let me = self.1;
        let mut s = self.lock();
        let (taken, rest) = std::mem::take(&mut s.inbox)
            .into_iter()
            .partition(|p| p.owner == me);
        s.inbox = rest;
        taken
    }
}

/// A picker button: disabled with [`Picker::off`] while a dialog is open. True when clicked and free.
pub fn button(ui: &mut egui::Ui, picker: &Picker, b: egui::Button<'_>) -> bool {
    let off = picker.off();
    let r = ui.add_enabled(off.is_none(), b);
    r.on_disabled_hover_text(off.unwrap_or_default()).clicked()
}

impl PickerPurpose {
    /// The purposes whose result belongs to the opened folder: it is dropped if the folder changed meanwhile.
    /// OpenFolder is not one: the folder picked is the user's latest choice whatever was open (AG129).
    /// The others (a scan source) mean the same whatever folder is open.
    fn folder_scoped(self) -> bool {
        matches!(
            self,
            PickerPurpose::ExportFolder
                | PickerPurpose::SaveReport { .. }
                | PickerPurpose::AlsoLocation
                | PickerPurpose::TargetMod
        )
    }
}

use super::AppModel;

impl AppModel {
    /// Open a picker for `purpose`, tagged with the opened folder when the purpose is folder-scoped. False when a
    /// dialog is already open.
    pub fn pick(&self, ctx: &egui::Context, purpose: PickerPurpose, mut spec: PickerSpec) -> bool {
        match purpose {
            PickerPurpose::ExportFolder => {
                let chosen = self
                    .sets_doc
                    .as_ref()
                    .filter(|d| !d.read_only())
                    .and_then(|d| d.export_folder_ref())
                    .map(std::path::Path::to_owned);
                spec.start = None;
                spec.start_candidates = [
                    chosen,
                    self.settings.last_export_folder.clone(),
                    self.project_start(),
                ]
                .into_iter()
                .flatten()
                .collect();
            }
            PickerPurpose::AlsoLocation | PickerPurpose::TargetMod => {
                spec.start = self.project_start();
            }
            PickerPurpose::SaveReport { .. } => {
                if let PickerKind::Save { dir, .. } = &mut spec.kind {
                    *dir = self.project_start();
                }
            }
            _ => {}
        }
        let scope = purpose.folder_scoped().then(|| self.root.clone()).flatten();
        self.picker.request(ctx, purpose, scope, spec)
    }

    /// Unchecked: the parent can be on a share that is slow to answer, so only the picker's thread looks at it (Note
    /// RJ6).
    fn recent_parent(&self) -> Option<PathBuf> {
        Some(self.settings.recent.first()?.parent()?.to_path_buf())
    }

    fn project_start(&self) -> Option<PathBuf> {
        self.root.clone().or_else(|| self.recent_parent())
    }

    /// The Open folder dialog: it starts in the parent of the most recent project, when that parent still exists
    /// (Note FI10), so the next mod is usually one click away.
    pub fn open_folder_spec(&self) -> PickerSpec {
        PickerSpec {
            start_candidates: self.recent_parent().into_iter().collect(),
            ..PickerSpec::folder()
        }
    }

    /// Open the export folder picker for the current project.
    pub fn pick_export_folder(&self, ctx: &egui::Context) -> bool {
        self.pick(ctx, PickerPurpose::ExportFolder, PickerSpec::folder())
    }

    /// The export folder chosen in the picker, for this project (owner ruling, Note BV6): saved in
    /// `sdc-project.toml` at once, or with the next Save when it holds unsaved edits (those are the user's to save,
    /// Note BD2). With no usable project file (none open, or one that does not parse) it is the app-wide default in
    /// `gui.toml`, as before.
    pub fn set_export_folder(&mut self, path: std::path::PathBuf) {
        if self.saves_nothing() {
            return;
        }
        // Note PV: a picker opened before `sdc.toml` became unusable.
        if let Some(why) = self.toml_read_only_reason() {
            self.status_line = why;
            return;
        }
        match self.sets_doc.as_mut().filter(|d| !d.read_only()) {
            Some(d) => {
                let was_dirty = d.defer_record_save();
                if let Some((_, prefs)) = &mut self.history.crash_step {
                    prefs.folder = None;
                }
                d.set_export_folder(&path);
                if was_dirty {
                    self.status_line =
                        "Export folder set; it is saved in sdc-project.toml with the next Save"
                            .into();
                } else if let Err(e) = d.save(false) {
                    self.auto_save_failed(&e);
                }
            }
            None => {
                self.settings.export_folder = Some(path);
                self.save_settings();
            }
        }
        // Existing outputs decide which textures are up to date.
        self.replan();
    }

    /// Route one finished picker to its handler. A result for a folder that is no longer open is dropped; a cancel
    /// does nothing.
    pub fn picked(&mut self, d: Picked) {
        let Some(path) = d.path else { return };
        if d.purpose.folder_scoped() && d.scope != self.root {
            let note = "Picker result ignored: the folder changed while the dialog was open";
            self.status_line = note.into();
            self.messages
                .notify(super::messages::Severity::Warning, note);
            return;
        }
        match d.purpose {
            PickerPurpose::OpenFolder if d.interrupted => {
                self.open_skipped(&path, "the window was asked to close");
            }
            PickerPurpose::OpenFolder => self.want_folder(path),
            PickerPurpose::ExportFolder if self.export.running.is_some() => {
                // A dialog opened before the export started (AG129).
                let note = "Picker result ignored: an export is running";
                self.status_line = note.into();
                self.messages
                    .notify(super::messages::Severity::Warning, note);
            }
            PickerPurpose::ExportFolder => {
                // A fresh pick is an edit even when it repeats the loaded value (three-way settings merge).
                if let Some((base, _)) = &mut self.settings_base {
                    base.last_export_folder = None;
                }
                self.settings.last_export_folder = Some(path.clone());
                // Without a writable project, set_export_folder saves both settings together.
                if self.sets_doc.as_ref().is_some_and(|d| !d.read_only()) {
                    self.save_settings();
                }
                self.set_export_folder(path);
            }
            // Refused (with the status line) while an export runs, as every Also edit is.
            PickerPurpose::AlsoLocation => self.set_also_location(&path),
            PickerPurpose::SaveReport { generation } => {
                self.save_report(path, generation, d.observed);
            }
            PickerPurpose::MakeMarker(generation) => self.marker_picked(&path, generation),
            PickerPurpose::TargetMod => self.target_picked(path),
            PickerPurpose::PackInput(_) | PickerPurpose::PackDest(_) => {
                self.pack_picked(d.purpose, path)
            }
            // The meshes model, the archives model and each 3D viewport handle their own.
            PickerPurpose::ChooseMo2
            | PickerPurpose::ScanFolder
            | PickerPurpose::HdriFile
            | PickerPurpose::ArchiveOpen
            | PickerPurpose::ArchiveExtractFolder
            | PickerPurpose::ArchiveCreateInput(_)
            | PickerPurpose::ArchiveCreateDest(_)
            | PickerPurpose::ArchiveCreateExclude(_) => {}
            #[cfg(feature = "physics")]
            PickerPurpose::Physics(..) => {}
        }
    }
}

impl AppModel {
    /// AG130, spec C11: the report text is built here, at delivery, and the file is written on a worker; the result
    /// goes to the status line and a toast (`report_saved`). `generation` is the `drawer_epoch` the Save click saw: a
    /// newer export, or one running now, refuses, as the report would describe another run. The write is bound to
    /// `observed`, the picker thread's look at `path` (`write_report_file`); a result without one is refused.
    pub fn save_report(
        &mut self,
        path: std::path::PathBuf,
        generation: u64,
        observed: Option<engine::publish::Observation>,
    ) {
        if generation != self.drawer_epoch || self.export.running.is_some() {
            let note = "The export changed while the Save dialog was open; save the report again";
            self.status_line = note.into();
            self.messages
                .notify(super::messages::Severity::Warning, note);
            return;
        }
        let Some(observed) = observed else {
            let e = "the file was not looked at when the dialog closed; save the report again";
            return self.report_saved(&path, Err(e.into()));
        };
        let text = crate::ui::drawer::report_text(self, &path);
        self.report_saving = true;
        crate::worker::spawn_guarded(self.tx.clone(), "save-report", move |tx| {
            let result = write_report_file(&path, &text, &observed);
            let _ = tx.send(crate::worker::WorkerMsg::ReportSaved { path, result });
        });
    }

    pub(super) fn report_saved(&mut self, path: &std::path::Path, result: Result<(), String>) {
        self.report_saving = false;
        let (sev, note) = match result {
            Ok(()) => (
                super::messages::Severity::Info,
                format!("Saved report: {}", path.display()),
            ),
            Err(e) => (
                super::messages::Severity::Error,
                format!("Could not write the report to {}: {e}", path.display()),
            ),
        };
        self.status_line.clone_from(&note);
        self.messages.notify(sev, note);
    }
}

/// Write the report `text` to `path`, bound to `observed`, what the Save dialog's thread saw there (spec C11). Seen
/// absent, it is published no-clobber, so a file that appeared since is kept. Seen present, the dialog's replace
/// prompt approved those bytes: it replaces them only while they are unchanged. Reports are not on the Not written
/// list (P4): a refusal is an error, and the retry is Save report again. The error leaves the path out, as
/// `report_saved` names the file once (FS-C78).
pub fn write_report_file(
    path: &std::path::Path,
    text: &str,
    observed: &engine::publish::Observation,
) -> Result<(), String> {
    use engine::publish::{link_at, publish, publish_new, Claim, NewFile, Observation, Outcome};
    // FS-C75: a link put at the path since the dialog's look is kept, whatever the look saw.
    // shortcut: FS-T1 rule 2 - a link put here between this check and `publish`'s own read is followed by its
    // equal-bytes adoption (no spec §3.7 line yet); upgrade by asking the entry inside that adoption if it is ever seen.
    if let Some(e) = entry_refusal(&link_at(path)) {
        return Err(e);
    }
    match observed {
        Observation::Absent => match publish_new(path, text.as_bytes()) {
            Ok(NewFile::Created(_)) => Ok(()),
            Ok(NewFile::Exists) => Err("a file appeared there; save the report again".into()),
            Err(e) => Err(cause(path, &e)),
        },
        Observation::Present { sha256 } => {
            let claim = Claim {
                approved_sha256: Some(sha256),
                ..Claim::default()
            };
            match publish(path, text.as_bytes(), &claim, Some(observed.clone())) {
                Ok(Outcome::Done { .. }) => Ok(()),
                Ok(Outcome::NotWritten(nw)) => Err(report_refusal(&nw)),
                Err(e) => Err(cause(path, &e)),
            }
        }
        Observation::Unreadable(e) => Err(e.clone()),
    }
}

/// The text of a report `publish` did not write, without its path (FS-C78): a change since the dialog's look is "it
/// changed after you chose it" with the retry; another refusal (a link, a file that could not be read at the re-check)
/// is the engine's reason. A staged file the engine left in place is named after the reason, in the engine's words
/// (FS-C77).
pub fn report_refusal(nw: &engine::publish::NotWritten) -> String {
    use engine::publish::{NotWritten, NotWrittenReason};
    // What the engine's text adds for `staged_left`: its whole text less the text without it.
    let full = nw.to_string();
    let bare = NotWritten {
        staged_left: None,
        ..nw.clone()
    }
    .to_string();
    let left = full.strip_prefix(&bare).unwrap_or_default();
    match &nw.reason {
        NotWrittenReason::ChangedDuringExport
        | NotWrittenReason::ChangedSinceApproved
        | NotWrittenReason::AppearedDuringExport => {
            format!("it changed after you chose it{left}; save the report again")
        }
        reason => format!("{reason}{left}"),
    }
}

/// `e`'s text without `path`, which the status line names once (FS-C78, FS-C83): the "{path}: " the engine's writers
/// put in front is dropped, "{path} is a folder" becomes "it is a folder", and any other mention becomes "the file".
fn cause(path: &std::path::Path, e: &std::io::Error) -> String {
    let (text, shown) = (e.to_string(), path.display().to_string());
    if let Some(rest) = text.strip_prefix(&format!("{shown}: ")) {
        rest.to_owned()
    } else if let Some(rest) = text.strip_prefix(&format!("{shown} ")) {
        format!("it {rest}")
    } else {
        text.replace(&shown, "the file")
    }
}
