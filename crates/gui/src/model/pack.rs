//! "Pack…" in the Files tab (Note IK9): the dialog's draft, the job and its result. The job is `vfs::pack::pack`, as
//! `sdc pack` runs it, on a thread of its own; its progress and its result come back over a private channel that
//! `pack_poll` drains once per frame.
use super::export::Pace;
use super::picker::{PickerPurpose, PickerSpec};
use super::shell::{ExportFolderState, ShellRequest};
use super::{AppModel, Dialog};
use eframe::egui;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Instant;
use vfs::pack::{
    check_pack_name, default_name, pack, parse_size, Loose, PackError, PackOptions, PackReport,
    Progress, DEFAULT_MAX_SIZE,
};

/// What the dialog edits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackDraft {
    pub input: PathBuf,
    pub name: String,
    pub dest: PathBuf,
    pub max_size_text: String,
    pub keep_main_free: bool,
    pub loader_plugin: bool,
}

impl PackDraft {
    /// Why the name cannot be used, if it cannot.
    pub fn name_error(&self) -> Option<String> {
        check_pack_name(&self.name).err()
    }

    /// Why the max size is not a size, if it is not.
    pub fn size_error(&self) -> Option<String> {
        parse_size(&self.max_size_text).err()
    }

    /// Why Pack cannot start with this draft (the first reason), or `None`. Text only: no file is read.
    pub fn problem(&self) -> Option<String> {
        if self.input.as_os_str().is_empty() {
            return Some("Choose the folder to pack".into());
        }
        if self.dest.as_os_str().is_empty() {
            return Some("Choose the destination folder".into());
        }
        self.name_error().or_else(|| self.size_error())
    }
}

/// A failed Pack: the error's own text, and the files left loose with their reasons (filled only for
/// `NothingToPack`, whose text names the input alone).
#[derive(Debug, Clone, PartialEq)]
pub struct PackFailure {
    pub message: String,
    pub loose: Vec<Loose>,
}

impl From<PackError> for PackFailure {
    fn from(e: PackError) -> Self {
        let message = e.to_string();
        let loose = match e {
            PackError::NothingToPack { loose, .. } => loose,
            _ => Vec::new(),
        };
        PackFailure { message, loose }
    }
}

#[derive(Debug, Default)]
pub enum PackState {
    #[default]
    Editing,
    /// `progress` is the last count Pack reported (`files_done` 0 until the first one arrives).
    Running {
        progress: Progress,
        pace: Pace,
    },
    Done(Result<PackReport, PackFailure>),
}

enum Msg {
    Progress(Progress),
    /// The result, and whether the destination is a folder once the job ended.
    Done(Result<PackReport, PackFailure>, bool),
}

#[derive(Default)]
pub struct PackModel {
    pub draft: PackDraft,
    pub state: PackState,
    /// Whether the destination was a folder when the job ended: "Open folder"'s enabled state, read once.
    dest_exists: bool,
    rx: Option<Receiver<Msg>>,
    cancel: Arc<AtomicBool>,
    /// Moves on every open, so a folder picker opened for an earlier dialog changes nothing in this one.
    generation: u64,
    /// Tests: the worker blocks after sending its first progress until this receives (or its sender is dropped).
    #[cfg(feature = "test-hooks")]
    pub hold_after_first_file: Option<Receiver<()>>,
}

impl PackModel {
    pub fn running(&self) -> bool {
        matches!(self.state, PackState::Running { .. })
    }

    /// Whether the destination was a folder when the job ended.
    pub fn dest_exists(&self) -> bool {
        self.dest_exists
    }
}

/// `<input> packed`, beside the input; empty for an input with no folder name.
fn packed_beside(input: &Path) -> PathBuf {
    input.file_name().map_or_else(PathBuf::new, |n| {
        let mut s = OsString::from(n);
        s.push(" packed");
        input.with_file_name(s)
    })
}

impl AppModel {
    /// The Files tab's Pack…: a fresh draft for the export folder. While a job runs it only shows the dialog again.
    pub fn open_pack_dialog(&mut self) {
        self.dialog = Some(Dialog::Pack);
        if self.pack.running() {
            return;
        }
        let input = self.export_folder_state().folder.unwrap_or_default();
        self.pack.draft = PackDraft {
            name: default_name(&input),
            dest: packed_beside(&input),
            input,
            max_size_text: DEFAULT_MAX_SIZE.to_string(),
            keep_main_free: false,
            loader_plugin: false,
        };
        self.pack.state = PackState::Editing;
        self.pack.generation += 1;
    }

    /// Why the Files tab's Pack… is off: an export is running, or the export folder is not there.
    pub fn pack_blocked<'a>(&self, folder: &'a ExportFolderState) -> Option<&'a str> {
        if self.export.running.is_some() {
            return Some("An export is running; Pack after it finishes");
        }
        folder.folder.as_ref().err().map(String::as_str)
    }

    /// The dialog's Choose… for the folder to pack (`input`) or the destination.
    pub fn pick_pack_folder(&self, ctx: &egui::Context, input: bool) -> bool {
        let g = self.pack.generation;
        let (purpose, title, start) = if input {
            (
                PickerPurpose::PackInput(g),
                "Folder to pack",
                &self.pack.draft.input,
            )
        } else {
            (
                PickerPurpose::PackDest(g),
                "Pack into",
                &self.pack.draft.dest,
            )
        };
        let mut spec = PickerSpec {
            title: Some(title),
            ..PickerSpec::folder()
        };
        // The picker thread takes the first that is a folder (no stat here).
        spec.start_candidates = [Some(start.clone()), start.parent().map(Path::to_owned)]
            .into_iter()
            .flatten()
            .filter(|p| !p.as_os_str().is_empty())
            .collect();
        self.pick(ctx, purpose, spec)
    }

    /// A finished Pack folder picker. Applied only to the dialog it was opened for, while it is still being edited:
    /// the marker's DT33 guard (the dialog is open) plus the dialog's generation and the Editing state.
    pub(super) fn pack_picked(&mut self, purpose: PickerPurpose, path: PathBuf) {
        let (generation, input) = match purpose {
            PickerPurpose::PackInput(g) => (g, true),
            PickerPurpose::PackDest(g) => (g, false),
            _ => return,
        };
        if self.dialog != Some(Dialog::Pack)
            || generation != self.pack.generation
            || !matches!(self.pack.state, PackState::Editing)
        {
            return;
        }
        if input {
            self.pack.draft.input = path;
        } else {
            self.pack.draft.dest = path;
        }
    }

    /// The dialog's Pack: checks the draft, then runs `vfs::pack::pack` on a thread of its own.
    pub fn start_pack(&mut self) {
        if self.pack.running() || self.pack.draft.problem().is_some() {
            return;
        }
        let d = &self.pack.draft;
        let Ok(max_size) = parse_size(&d.max_size_text) else {
            return;
        };
        let opts = PackOptions {
            input: d.input.clone(),
            name: d.name.clone(),
            dest: d.dest.clone(),
            max_size,
            keep_main_free: d.keep_main_free,
            loader_plugin: d.loader_plugin,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.pack.cancel = cancel.clone();
        #[cfg(feature = "test-hooks")]
        let hold = self.pack.hold_after_first_file.take();
        #[cfg(not(feature = "test-hooks"))]
        let hold: Option<Receiver<()>> = None;
        let (tx, rx) = channel();
        let work = move || {
            let mut hold = hold;
            let r = pack(&opts, &|| cancel.load(Ordering::Relaxed), &mut |p| {
                // Never blocks (unbounded channel); an error only means the dialog's model is gone.
                let _ = tx.send(Msg::Progress(p));
                if let Some(h) = hold.take() {
                    let _ = h.recv();
                }
            });
            let exists = opts.dest.is_dir();
            let _ = tx.send(Msg::Done(r.map_err(PackFailure::from), exists));
        };
        match std::thread::Builder::new().name("pack".into()).spawn(work) {
            Ok(_) => {
                self.pack.rx = Some(rx);
                self.pack.state = PackState::Running {
                    progress: Progress::default(),
                    pace: Pace::new(Instant::now()),
                };
            }
            Err(e) => {
                self.pack.dest_exists = false;
                self.pack.state = PackState::Done(Err(PackFailure {
                    message: format!("could not start the pack: {e}"),
                    loose: Vec::new(),
                }));
            }
        }
    }

    /// The running dialog's Cancel: Pack stops at its next file, unless it is already publishing. The dialog stays
    /// until the job ends.
    pub fn cancel_pack(&mut self) {
        if self.pack.running() {
            self.pack.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// The finished dialog's Open folder.
    pub fn open_pack_folder(&mut self) {
        if self.pack.dest_exists {
            self.shell
                .push(ShellRequest::Open(self.pack.draft.dest.clone()));
        }
    }

    /// The Pack dialog's state, for tests and the dialog.
    pub fn pack_state(&self) -> &PackState {
        &self.pack.state
    }

    /// Once per frame: drains the job's messages, nothing else. A job that ends without its result (a panic) is
    /// "the pack stopped".
    pub(super) fn pack_poll(&mut self) {
        let p = &mut self.pack;
        let Some(rx) = &p.rx else {
            return;
        };
        let (r, exists) = loop {
            match rx.try_recv() {
                Ok(Msg::Progress(new)) => {
                    if let PackState::Running { progress, pace } = &mut p.state {
                        let now = Instant::now();
                        for _ in progress.files_done..new.files_done {
                            pace.finished(now);
                        }
                        *progress = new;
                    }
                }
                Ok(Msg::Done(r, exists)) => break (r, exists),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    let stopped = PackFailure {
                        message: "the pack stopped".into(),
                        loose: Vec::new(),
                    };
                    break (Err(stopped), p.draft.dest.is_dir());
                }
            }
        };
        p.rx = None;
        p.state = PackState::Done(r);
        p.dest_exists = exists;
    }
}
