//! "Pack…" in the Files tab (Note IK9): the dialog's draft, the job and its result. The job is `vfs::pack::pack`, as
//! `sdc pack` runs it, on a thread of its own; its progress and its result come back over a private channel that
//! `pack_poll` drains once per frame.
use super::export::Pace;
use super::picker::{PickerPurpose, PickerSpec};
use super::shell::{ExportFolderState, ShellRequest};
use super::{AppModel, Dialog};
use eframe::egui;
use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Instant, SystemTime};
use vfs::archive::Seen;
use vfs::pack::{
    check_pack_name, default_name, pack_approved, parse_size, Loose, PackError, PackOptions,
    PackReport, Progress, Recorded, WrittenBy, DEFAULT_MAX_SIZE,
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

/// An archive an earlier Pack wrote at the destination, as the worker found it: what the question shows and what
/// Replace approves.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Packed {
    /// The archive's file name, which Replace approves.
    pub file: String,
    /// The question's line, made once: the name, the size and the date.
    pub row: String,
    pub bytes: u64,
    pub modified: Option<SystemTime>,
}

/// The question's rows. With `listed` (a Name or a Destination that is not the default): the archives the record of
/// `name` lists that `pack` replaces or removes without being told to (Notes IK5, OX). Always: each archive of
/// `approved` as it is now, so one that changed since it was shown is asked about again (Note RQ2).
/// shortcut: an archive with no recorded writer is listed although a shrinking run keeps it, and `pack` reads the
/// record again, so archives another window packs between the two looks are not asked about; upgrade when
/// `vfs::pack` takes a question, as Create does.
fn question_rows(
    opts: &PackOptions,
    listed: bool,
    approved: &HashSet<Packed>,
) -> Result<Vec<Packed>, String> {
    let failed = |p: &Path, e: std::io::Error| Err(format!("{}: {e}", p.display()));
    if !listed && approved.is_empty() {
        return Ok(Vec::new());
    }
    let sdc = opts.dest.join("_sdc");
    // Nothing is read through a link (Note IK5): `pack` refuses one here with its reason.
    match engine::publish::link_at(&sdc) {
        Ok(false) => {}
        Ok(true) => return Ok(Vec::new()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return failed(&sdc, e),
    }
    let main = format!("{}.bsa", opts.name);
    let mut found = Vec::new();
    // Every Pack writes this one, so its question can't wait until everything is compressed.
    let first = format!("{} - Textures.bsa", opts.name);
    for r in recorded(&opts.dest, &opts.name)? {
        let replaced = listed
            && (!r.asks || r.file.eq_ignore_ascii_case(&first))
            && r.file.to_ascii_lowercase().ends_with(".bsa")
            && !(opts.keep_main_free
                && r.by == WrittenBy::Unrecorded
                && r.file.eq_ignore_ascii_case(&main));
        if !replaced
            && !approved
                .iter()
                .any(|a| a.file.eq_ignore_ascii_case(&r.file))
        {
            continue;
        }
        let path = opts.dest.join(&r.file);
        match packed_row(&path, r.by) {
            Ok(row) => found.push(row),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return failed(&path, e),
        }
    }
    Ok(found)
}

/// A record `pack` will refuse is no missing record: there is nothing to approve, and nothing to pack.
fn recorded(dest: &Path, name: &str) -> Result<Vec<Recorded>, String> {
    match vfs::pack::recorded_files(dest, name) {
        Ok(files) => Ok(files.unwrap_or_default()),
        Err(e) => Err(format!("Pack will refuse: {e}")),
    }
}

/// `found` with a row for each archive `pack` refused to replace unasked.
fn with_refused(
    mut found: Vec<Packed>,
    opts: &PackOptions,
    paths: &[PathBuf],
) -> Option<Vec<Packed>> {
    let files = recorded(&opts.dest, &opts.name).ok()?;
    for path in paths {
        let name = path.file_name()?.to_string_lossy();
        let by = files
            .iter()
            .find(|r| r.file.eq_ignore_ascii_case(&name))
            .map_or(WrittenBy::Unrecorded, |r| r.by);
        found.retain(|f| !f.file.eq_ignore_ascii_case(&name));
        found.push(packed_row(path, by).ok()?);
    }
    Some(found)
}

fn packed_row(path: &Path, by: WrittenBy) -> std::io::Result<Packed> {
    let m = std::fs::symlink_metadata(path)?;
    let (bytes, modified) = (m.len(), m.modified().ok());
    let when = modified.and_then(vfs::local_date_time);
    let when = when.as_deref().unwrap_or("no date");
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    let by = match by {
        WrittenBy::Pack => "recorded as Pack's",
        WrittenBy::Create => "recorded as Create's",
        WrittenBy::Unrecorded => "writer not recorded",
        WrittenBy::Unchecked => "another pack record can't be read",
    };
    Ok(Packed {
        row: format!("{file}  {}  {when}  {by}", vfs::human(bytes)),
        file: file.into_owned(),
        bytes,
        modified,
    })
}

#[derive(Debug, Default)]
pub enum PackState {
    #[default]
    Editing,
    /// The app's Archives page is letting go of the destination (Note OP1); holds the archives Replace approved.
    Checking(Vec<Packed>),
    /// The destination holds these archives of an earlier Pack; nothing is packed until the user says Replace (Note RQ2).
    Asking(Vec<Packed>),
    /// `progress` is the last count Pack reported (`files_done` 0 until the first one arrives).
    Running {
        progress: Progress,
        pace: Pace,
    },
    Done(Result<PackReport, PackFailure>),
}

enum Msg {
    Progress(Progress),
    /// The job ended before it packed: these archives are there and not approved.
    Exists(Vec<Packed>),
    /// The result, and whether the destination is a folder once the job ended.
    Done(Result<PackReport, PackFailure>, bool),
}

/// Whether the destination was a folder when the job ended, as the worker found it (the UI thread never asks).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Dest {
    Exists,
    Missing,
    /// The worker ended without its result, so it never looked.
    #[default]
    Unknown,
}

/// Open folder's disabled reasons.
pub const DEST_MISSING: &str = "The destination folder is not there";
pub const DEST_UNKNOWN: &str = "Pack stopped before it could check the destination folder";

#[derive(Default)]
pub struct PackModel {
    pub draft: PackDraft,
    pub state: PackState,
    /// "Open folder"'s state, from the worker's last message.
    dest: Dest,
    rx: Option<Receiver<Msg>>,
    /// Joined when the result arrives (its last statement sends it), so a close never cuts the worker short.
    worker: Option<JoinHandle<()>>,
    cancel: Arc<AtomicBool>,
    /// The window waits for this job: when it ends the window closes (`close_ready`), as after an export.
    close_after: bool,
    /// Moves on every fresh open, so a folder picker opened for an earlier dialog changes nothing in this one.
    generation: u64,
    /// The app owns the Archives page, which must let go of the destination first: its frame takes `start_wanted` and
    /// starts Pack (Note NW1). A bare model starts Pack at the click.
    pub(crate) defer_start: bool,
    pub(crate) start_wanted: bool,
    /// Tests: the worker blocks after sending its first progress until this receives (or its sender is dropped).
    #[cfg(feature = "test-hooks")]
    pub hold_after_first_file: Option<Receiver<()>>,
    /// Tests: the worker ends without sending its result, as a panic would.
    #[cfg(feature = "test-hooks")]
    pub drop_result: bool,
}

impl PackModel {
    pub fn running(&self) -> bool {
        matches!(self.state, PackState::Running { .. })
    }

    /// Running with its cancel set (Cancel, or Stop in the close question): it ends at its next file, or once its
    /// publication is done. Nothing undoes that.
    pub fn stopping(&self) -> bool {
        self.running() && self.cancel.load(Ordering::Relaxed)
    }

    /// Stopping, with the window closing once it has ended.
    pub(crate) fn stops_for_close(&self) -> bool {
        self.stopping() && self.close_after
    }

    /// Tests: the worker has returned, so its result (its last send) waits in the channel for the next poll.
    #[cfg(feature = "test-hooks")]
    pub fn result_queued(&self) -> bool {
        self.worker.as_ref().is_some_and(|h| h.is_finished())
    }

    /// Why Open folder is off once the job has ended, or `None` when the destination was a folder.
    pub fn open_folder_off(&self) -> Option<&'static str> {
        match self.dest {
            Dest::Exists => None,
            Dest::Missing => Some(DEST_MISSING),
            Dest::Unknown => Some(DEST_UNKNOWN),
        }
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
    /// The Files tab's Pack…: a fresh draft for the export folder. While a job runs, or its result has not been
    /// closed yet, it only shows the dialog again: only Close acknowledges a result.
    pub fn open_pack_dialog(&mut self) {
        self.dialog = Some(Dialog::Pack);
        if !matches!(self.pack.state, PackState::Editing) {
            return;
        }
        // The button waited for the folder's answer (Note ST1); only a known non-folder is left out. Pack's own job
        // looks at the folder again.
        let input = self
            .export_folder_chosen()
            .filter(|p| {
                let known = self.folder_looks.borrow_mut().last(p);
                known.is_none_or(|kind| kind.is_some_and(|k| k.is_dir()))
            })
            .unwrap_or_default();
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

    /// The click waits for the app: the dialog says so, and offers Cancel.
    pub(crate) fn pack_check(&mut self) {
        let rows = match std::mem::take(&mut self.pack.state) {
            PackState::Asking(rows) => rows,
            _ => Vec::new(),
        };
        self.pack.state = PackState::Checking(rows);
    }

    pub(crate) fn pack_checking(&self) -> bool {
        matches!(self.pack.state, PackState::Checking(_))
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
        let d = &mut self.pack.draft;
        if input {
            // Note RQ1: kept at the old folder's default, they would pack this mod over the last one's archives.
            if d.name.is_empty() || d.name == default_name(&d.input) {
                d.name = default_name(&path);
            }
            if d.dest == packed_beside(&d.input) {
                d.dest = packed_beside(&path);
            }
            d.input = path;
        } else {
            d.dest = path;
        }
    }

    /// The dialog's Pack click: starts Pack, or asks the app to once the Archives page has released the destination.
    pub fn pack_clicked(&mut self) {
        if self.pack.defer_start {
            self.pack.start_wanted = true;
        } else {
            self.start_pack();
        }
    }

    /// Whether `start_pack` would start nothing now; the app asks before it releases anything for a click.
    pub(crate) fn pack_refused(&self) -> bool {
        self.pack.running() || self.pack.draft.problem().is_some()
    }

    /// Don't replace: back to the form, as it was.
    pub fn keep_packed(&mut self) {
        if matches!(self.pack.state, PackState::Asking(_)) {
            self.pack.state = PackState::Editing;
        }
    }

    /// The dialog's Pack, or Replace on its question, which approves the archives shown: checks the draft, then runs
    /// `vfs::pack::pack` on a thread of its own, or ends in the question when it finds an archive not approved.
    pub fn start_pack(&mut self) {
        if self.pack_refused() {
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
        // Note RQ2: at both defaults, the archives there are of this folder.
        let own = d.name == default_name(&d.input) && d.dest == packed_beside(&d.input);
        let approved: HashSet<Packed> = match std::mem::take(&mut self.pack.state) {
            PackState::Asking(rows) | PackState::Checking(rows) => rows.into_iter().collect(),
            _ => HashSet::new(),
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.pack.cancel = cancel.clone();
        #[cfg(feature = "test-hooks")]
        let hold = self.pack.hold_after_first_file.take();
        #[cfg(not(feature = "test-hooks"))]
        let hold: Option<Receiver<()>> = None;
        #[cfg(feature = "test-hooks")]
        let drop_result = std::mem::take(&mut self.pack.drop_result);
        #[cfg(not(feature = "test-hooks"))]
        let drop_result = false;
        let (tx, rx) = channel();
        let work = move || {
            let mut hold = hold;
            let r = match question_rows(&opts, !own, &approved) {
                Ok(found) if found.iter().any(|f| !approved.contains(f)) => {
                    let _ = tx.send(Msg::Exists(found));
                    return;
                }
                Ok(found) => {
                    let shown: Vec<(String, Seen)> = found
                        .iter()
                        .map(|a| {
                            let (len, modified) = (a.bytes, a.modified);
                            (a.file.clone(), Seen { len, modified })
                        })
                        .collect();
                    let cancelled = || cancel.load(Ordering::Relaxed);
                    let r = pack_approved(&opts, &shown, &cancelled, &mut |p| {
                        // Never blocks (unbounded channel); an error only means the dialog's model is gone.
                        let _ = tx.send(Msg::Progress(p));
                        if let Some(h) = hold.take() {
                            let _ = h.recv();
                        }
                    });
                    // Create's archive at a name Pack writes: ask, as for any archive Replace can take.
                    if let Err(PackError::OtherRecipe(paths)) = &r {
                        if let Some(rows) = with_refused(found, &opts, paths) {
                            let _ = tx.send(Msg::Exists(rows));
                            return;
                        }
                    }
                    r.map_err(PackFailure::from)
                }
                Err(message) => Err(PackFailure {
                    message,
                    loose: Vec::new(),
                }),
            };
            if drop_result {
                return;
            }
            let exists = opts.dest.is_dir();
            let _ = tx.send(Msg::Done(r, exists));
        };
        match std::thread::Builder::new().name("pack".into()).spawn(work) {
            Ok(h) => {
                self.pack.worker = Some(h);
                self.pack.rx = Some(rx);
                self.pack.state = PackState::Running {
                    progress: Progress::default(),
                    pace: Pace::new(Instant::now()),
                };
            }
            Err(e) => {
                self.pack.dest = Dest::Unknown;
                self.pack.state = PackState::Done(Err(PackFailure {
                    message: format!("could not start the pack: {e}"),
                    loose: Vec::new(),
                }));
            }
        }
    }

    /// The window's close request while Pack runs: `Dialog::PackRunning` asks first, as `ExportRunning` does. Once
    /// Pack is stopping there is nothing to ask (Keep packing could not undo the cancel): the window waits for the
    /// job to end, then closes.
    pub(super) fn pack_blocks_close(&mut self) -> bool {
        if !self.pack.running() {
            return false;
        }
        if self.pack.stopping() {
            self.pack.close_after = true;
            self.dialog = Some(Dialog::Pack);
        } else {
            self.dialog = Some(Dialog::PackRunning);
        }
        true
    }

    /// The answer to `Dialog::PackRunning`. Stop: cancel (Pack stops at its next file unless it is already
    /// publishing, which it then finishes) and close the window once the job has ended. Keep: the window stays (the
    /// question is never asked once Pack is stopping). Either way the Pack dialog shows again.
    pub fn resolve_pack_running(&mut self, stop: bool) {
        self.dialog = Some(Dialog::Pack);
        self.pack.close_after = stop;
        if !stop {
            return;
        }
        if self.pack.running() {
            self.cancel_pack();
        } else {
            // It ended while the question was up.
            self.pack.close_after = false;
            self.close_ready = true;
        }
    }

    /// The running dialog's Cancel: Pack stops at its next file, unless it is already publishing. The dialog stays
    /// until the job ends.
    pub fn cancel_pack(&mut self) {
        if self.pack.running() {
            self.pack.cancel.store(true, Ordering::Relaxed);
        }
        if let PackState::Checking(rows) = &mut self.pack.state {
            // Back where the click was made: the form, or the question.
            let rows = std::mem::take(rows);
            self.pack.state = match rows.is_empty() {
                true => PackState::Editing,
                false => PackState::Asking(rows),
            };
        }
    }

    /// The finished dialog's Open folder.
    pub fn open_pack_folder(&mut self) {
        if self.pack.open_folder_off().is_none() {
            self.shell
                .push(ShellRequest::Open(self.pack.draft.dest.clone()));
        }
    }

    /// The finished dialog's Close (Enter, Esc): the result is acknowledged, and the next Pack… starts fresh.
    pub fn close_pack_result(&mut self) {
        self.dialog = None;
        if matches!(self.pack.state, PackState::Done(_)) {
            self.pack.state = PackState::Editing;
        }
    }

    /// The Pack dialog's state, for tests and the dialog.
    pub fn pack_state(&self) -> &PackState {
        &self.pack.state
    }

    /// Once per frame: drains the job's messages, nothing else (no file is read here). A job that ends without its
    /// result (a panic) is "the pack stopped", with the destination unknown.
    pub(super) fn pack_poll(&mut self) {
        let p = &mut self.pack;
        let Some(rx) = &p.rx else {
            return;
        };
        let (r, dest) = loop {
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
                Ok(Msg::Exists(found)) => {
                    if let Some(h) = p.worker.take() {
                        let _ = h.join();
                    }
                    if p.stopping() {
                        break (Err(PackError::Cancelled.into()), Dest::Exists);
                    }
                    p.rx = None;
                    p.state = PackState::Asking(found);
                    if self.dialog == Some(Dialog::PackRunning) {
                        self.dialog = Some(Dialog::Pack);
                    }
                    return;
                }
                Ok(Msg::Done(r, exists)) => {
                    // Its last statement sent this, so the join returns at once.
                    if let Some(h) = p.worker.take() {
                        let _ = h.join();
                    }
                    break (r, if exists { Dest::Exists } else { Dest::Missing });
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    // Its sender is gone, so the thread is at its end.
                    if let Some(h) = p.worker.take() {
                        let _ = h.join();
                    }
                    let stopped = PackFailure {
                        message: "the pack stopped".into(),
                        loose: Vec::new(),
                    };
                    break (Err(stopped), Dest::Unknown);
                }
            }
        };
        p.rx = None;
        p.state = PackState::Done(r);
        p.dest = dest;
        // A close question still up when the job ends is dropped (the window stays, with the result), as after an
        // export; a stop answered earlier closes the window now.
        if self.dialog == Some(Dialog::PackRunning) {
            self.dialog = Some(Dialog::Pack);
        }
        if std::mem::take(&mut self.pack.close_after) {
            self.close_ready = true;
        }
    }
}
