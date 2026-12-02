//! The Archives view's state (Note IL4): one Skyrim SE archive opened for browsing. The "archive-open" worker opens
//! it, builds the folder tree and the sorted order, then reads every file's sizes in blocks; the "archive-extract"
//! worker runs one extract (`vfs::archive::extract`). `poll` only drains their channels and the picker.
use super::export::Pace;
use super::picker::{PickerKind, PickerPurpose, PickerSpec, BUSY_HOVER};
use eframe::egui;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Instant;
use vfs::archive::{
    extract, Archive, ExtractError, ExtractOptions, ExtractReport, NotWritten, Overwrite, Progress,
    Scope, Sizes, Why,
};

/// Files whose sizes go to the page in one message.
const SIZES_BLOCK: usize = 4096;
/// What a reader that ended before the archive landed leaves on the page.
pub const STOPPED: &str = "the archive could not be opened (the reader stopped)";
/// The title of the Open archive… file dialog.
pub const PICK_TITLE: &str = "Open a BSA archive";
/// The title of the folder dialog of the Extract buttons and of the header's extract folder button.
pub const EXTRACT_TITLE: &str = "Extract to";
/// What an extract worker that ended without its result leaves.
pub const JOB_STOPPED: &str = "the extract stopped";
/// Why the Extract buttons are off.
pub const NO_ARCHIVE: &str = "Open an archive first";
pub const NO_FOLDER: &str = "Select a folder first";
pub const NO_FILES: &str = "Select files first";
pub const JOB_RUNNING: &str = "An archive job is running";
pub const RESULT_SHOWING: &str = "Close the last result first";

/// One extract as it was asked for; a retry replays this, never the page's current state.
#[derive(Clone)]
pub struct ExtractRequest {
    pub archive: Arc<Archive>,
    pub dest: PathBuf,
    pub scope: Scope,
}

/// The page's archive job.
#[derive(Default)]
pub enum Job {
    #[default]
    Idle,
    /// `progress` is the last count the worker sent (`files_done` 0 until the first batch is written).
    Extracting {
        request: ExtractRequest,
        progress: Progress,
        pace: Pace,
    },
    /// `result` holds the report of a cancelled run too.
    Extracted {
        request: ExtractRequest,
        cancelled: bool,
        result: Result<ExtractReport, String>,
    },
    // Task C6 adds Creating and Created
}

enum JobMsg {
    Progress(Progress),
    Done {
        cancelled: bool,
        result: Result<ExtractReport, String>,
    },
}

/// The page's inner tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PageTab {
    #[default]
    Browse,
    // Drawn from Task C6 on.
    Create,
}

/// What Browse shows.
#[derive(Default)]
pub enum Browse {
    #[default]
    Empty,
    Opening(PathBuf),
    Open(Box<Opened>),
    Failed {
        path: PathBuf,
        message: String,
    },
}

/// One file's sizes as the page knows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeCell {
    Pending,
    Ready(Sizes),
    Failed,
}

/// One row of the folder tree: a stored folder or a parent it implies.
pub struct FolderRow {
    /// As stored (the first spelling in record order when folders differ only in case).
    pub path: String,
    /// The last part of `path`.
    pub label: String,
    /// Parts above it: 0 for `meshes`, 1 for `meshes\a`.
    pub depth: usize,
    /// Files in this folder and below.
    pub files: usize,
}

/// An archive on the page, with what the view derives from it.
pub struct Opened {
    pub archive: Arc<Archive>,
    /// Every stored folder and the parents it implies, one per game path, sorted part by part.
    pub tree: Vec<FolderRow>,
    /// By item index.
    pub sizes: Vec<SizeCell>,
    /// Every cell is Ready or Failed, or the worker is gone.
    pub sizes_done: bool,
    /// The selected tree row; `None` is all folders.
    pub folder: Option<usize>,
    pub filter: String,
    /// Item indices.
    pub selected: BTreeSet<usize>,
    facts: String,
    /// Every item, sorted by its game path, then by record order.
    order: Vec<usize>,
    /// Per item: its stored name as a game path.
    keys: Vec<String>,
    /// Per item: the tree row of its folder.
    item_row: Vec<usize>,
    /// Per tree row: one past the last row of its subtree.
    subtree_end: Vec<usize>,
    rows: Vec<usize>,
    row_builds: u64,
    selected_bytes: u64,
    selected_builds: u64,
    /// Where a Shift+click range starts.
    anchor: Option<usize>,
}

/// ASCII lower case with `/` read as `\` (Note BF), the form two archive names are compared in.
fn game_path(s: &str) -> String {
    s.to_ascii_lowercase().replace('/', "\\")
}

/// `label (n)`, `n` with thousands separators.
pub fn counted(label: &str, n: usize) -> String {
    format!("{label} ({})", super::thousands(n))
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!(
        "{} {}",
        super::thousands(n),
        if n == 1 { one } else { many }
    )
}

/// `<label> <n>`, `n` with thousands separators.
pub fn count_text(label: &str, n: usize) -> String {
    format!("{label} {}", super::thousands(n))
}

/// `Extracted <n> files (<size>) to <dest>`: `n` counts the written and the replaced files, the size their bytes.
pub fn extracted_text(r: &ExtractReport, dest: &std::path::Path) -> String {
    format!(
        "Extracted {} ({}) to {}",
        plural(r.written + r.replaced, "file", "files"),
        super::out_size::human(r.bytes),
        dest.display()
    )
}

/// The result's Overwrite button.
pub fn overwrite_text(k: usize) -> String {
    format!("Overwrite {}", plural(k, "file", "files"))
}

/// What an `Exists` row whose modified time cannot be read adds: Overwrite cannot check it is still that file.
pub const NOT_OFFERED: &str =
    " (its time cannot be read, so it is not offered here; sdc bsa extract --overwrite replaces it)";

/// One "Not written" row: `<path or stored name> - <reason>`.
pub fn not_written_text(n: &NotWritten, dest: &std::path::Path) -> String {
    let label = match &n.rel {
        Some(rel) => dest.join(rel).display().to_string(),
        None => n.stored.clone(),
    };
    let not_offered = matches!(&n.why, Why::Exists(s) if s.modified.is_none());
    format!(
        "{label} - {}{}",
        n.why,
        if not_offered { NOT_OFFERED } else { "" }
    )
}

impl Opened {
    /// Everything the view needs from `archive` but its sizes; run on the worker. One pass over the items and the
    /// folders, and one sort.
    fn build(archive: Arc<Archive>) -> Opened {
        use std::collections::HashMap;
        let folders = archive.folders();
        let items = archive.items();
        // The tree: every folder and its parents, keyed by game path; the spelling is the first one met.
        let mut nodes: HashMap<String, String> = HashMap::new();
        let folder_keys: Vec<String> = folders.iter().map(|f| game_path(f)).collect();
        for (key, stored) in folder_keys.iter().zip(folders) {
            // `game_path` keeps every byte offset, so a cut of the key is a cut of the stored name.
            let cuts = key.match_indices('\\').map(|(at, _)| at).chain([key.len()]);
            for at in cuts {
                nodes
                    .entry(key[..at].to_string())
                    .or_insert_with(|| stored[..at].to_string());
            }
        }
        let distinct = folder_keys
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len();
        let mut keyed: Vec<(String, String)> = nodes.into_iter().collect();
        // Part by part, so `meshes\a\b` stays under `meshes\a` and before `meshes\a2`.
        keyed.sort_by(|a, b| a.0.split('\\').cmp(b.0.split('\\')));
        let row_of: HashMap<&str, usize> = keyed
            .iter()
            .enumerate()
            .map(|(r, (k, _))| (k.as_str(), r))
            .collect();
        let folder_row: Vec<usize> = folder_keys.iter().map(|k| row_of[k.as_str()]).collect();
        let parent: Vec<Option<usize>> = keyed
            .iter()
            .map(|(k, _)| k.rfind('\\').map(|at| row_of[&k[..at]]))
            .collect();
        let item_row: Vec<usize> = items
            .iter()
            .map(|it| folder_row[it.folder as usize])
            .collect();
        let mut files = vec![0usize; keyed.len()];
        for &r in &item_row {
            files[r] += 1;
        }
        // Children sort after their parent, so walking back adds each subtree before its parent is added on.
        for r in (0..keyed.len()).rev() {
            if let Some(p) = parent[r] {
                files[p] += files[r];
            }
        }
        let tree: Vec<FolderRow> = keyed
            .into_iter()
            .zip(files)
            .map(|((key, path), files)| FolderRow {
                depth: key.matches('\\').count(),
                // `game_path` reads `/` as `\`, so a stored `/` is a separator for the label too.
                label: path[path.rfind(['\\', '/']).map_or(0, |at| at + 1)..].to_string(),
                path,
                files,
            })
            .collect();
        // A subtree is the rows after its root that are deeper than it.
        let mut subtree_end = vec![tree.len(); tree.len()];
        let mut open: Vec<usize> = Vec::new();
        for (r, row) in tree.iter().enumerate() {
            while let Some(&top) = open.last().filter(|&&t| tree[t].depth >= row.depth) {
                subtree_end[top] = r;
                open.pop();
            }
            open.push(r);
        }
        let keys: Vec<String> = (0..items.len())
            .map(|i| game_path(&archive.stored_name(i)))
            .collect();
        let mut order: Vec<usize> = (0..items.len()).collect();
        order.sort_by(|&a, &b| keys[a].cmp(&keys[b]));
        let facts = facts_text(&archive, distinct);
        Opened {
            sizes: vec![SizeCell::Pending; items.len()],
            sizes_done: items.is_empty(),
            folder: None,
            filter: String::new(),
            selected: BTreeSet::new(),
            facts,
            rows: order.clone(),
            row_builds: 1,
            order,
            keys,
            item_row,
            subtree_end,
            tree,
            selected_bytes: 0,
            selected_builds: 0,
            anchor: None,
            archive,
        }
    }

    /// The items shown, sorted by ASCII-lowercased stored name.
    pub fn rows(&self) -> &[usize] {
        &self.rows
    }

    /// How often `rows` was built.
    pub fn row_builds(&self) -> u64 {
        self.row_builds
    }

    /// The decoded size of every selected file whose sizes are known.
    pub fn selected_bytes(&self) -> u64 {
        self.selected_bytes
    }

    /// How often `selected_bytes` was summed over the whole selection.
    pub fn selected_builds(&self) -> u64 {
        self.selected_builds
    }

    /// `<n> files in <m> folders · <size> · <LZ4 | not compressed> · [embedded names · ]flags … · file flags …`.
    pub fn facts(&self) -> &str {
        &self.facts
    }

    /// `<shown> files · <k> selected (<size>)`.
    pub fn footer(&self) -> String {
        format!(
            "{} · {} selected ({})",
            plural(self.rows.len(), "file", "files"),
            super::thousands(self.selected.len()),
            super::out_size::human(self.selected_bytes)
        )
    }

    fn rebuild_rows(&mut self) {
        let under = self.folder.map(|r| r..self.subtree_end[r]);
        let needle = game_path(&self.filter);
        self.rows = self
            .order
            .iter()
            .copied()
            .filter(|&i| {
                under.as_ref().is_none_or(|u| u.contains(&self.item_row[i]))
                    && (needle.is_empty() || self.keys[i].contains(&needle))
            })
            .collect();
        self.row_builds += 1;
        self.selected.clear();
        self.anchor = None;
        self.sum_selected();
    }

    fn sum_selected(&mut self) {
        self.selected_bytes = self
            .selected
            .iter()
            .map(|&i| match self.sizes[i] {
                SizeCell::Ready(s) => s.decoded,
                _ => 0,
            })
            .sum();
        self.selected_builds += 1;
    }

    fn take_sizes(&mut self, start: usize, cells: Vec<SizeCell>) {
        for (i, cell) in (start..).zip(cells) {
            let Some(slot) = self.sizes.get_mut(i) else {
                break;
            };
            *slot = cell;
            if let SizeCell::Ready(s) = cell {
                if self.selected.contains(&i) {
                    self.selected_bytes += s.decoded;
                }
            }
        }
    }

    /// The reader is gone: what it never sent cannot be read.
    fn sizes_stopped(&mut self) {
        for c in &mut self.sizes {
            if *c == SizeCell::Pending {
                *c = SizeCell::Failed;
            }
        }
        self.sizes_done = true;
    }
}

fn facts_text(archive: &Archive, folders: usize) -> String {
    let f = archive.facts();
    format!(
        "{} in {} · {} · {} · {}flags {} · file flags {}",
        plural(f.files, "file", "files"),
        plural(folders, "folder", "folders"),
        super::out_size::human(f.len),
        if f.archive_flags & 0x4 != 0 {
            "LZ4"
        } else {
            "not compressed"
        },
        if f.archive_flags & 0x100 != 0 {
            "embedded names · "
        } else {
            ""
        },
        vfs::archive::archive_flags_text(f.archive_flags),
        vfs::archive::file_flags_text(f.file_flags),
    )
}

/// The first dropped path that is a file whose name ends in `.bsa` (ASCII case-insensitive).
pub fn dropped_archive(paths: &[PathBuf]) -> Option<&PathBuf> {
    paths.iter().find(|p| {
        p.file_name().is_some_and(|n| {
            let n = n.as_encoded_bytes();
            n.len() >= 4 && n[n.len() - 4..].eq_ignore_ascii_case(b".bsa")
        }) && p.is_file()
    })
}

enum Msg {
    Opened(Box<Opened>),
    Failed(String),
    Sizes { start: usize, cells: Vec<SizeCell> },
    Done,
}

/// The Archives view's model, held by `SdcApp` beside the Meshes one.
#[derive(Default)]
pub struct ArchivesModel {
    /// The UI thread's shared picker (`Picker::default`), so one open file dialog blocks every picker button.
    pub picker: super::picker::Picker,
    pub tab: PageTab,
    pub browse: Browse,
    /// The open worker's messages, each tagged with the open it answers. A new open replaces it, so an older
    /// worker's next send fails and it stops.
    rx: Option<Receiver<(u64, Msg)>>,
    generation: u64,
    pub job: Job,
    /// The window's close request waits on a running job: the page asks Stop and close or Keep going.
    pub close_question: bool,
    /// Open folder: taken by `SdcApp::ui`, which hands it to the shell.
    pub open_folder_request: Option<PathBuf>,
    /// Where the Extract buttons write once chosen: kept while the app runs, never saved.
    pub extract_dest: Option<PathBuf>,
    /// Moves on an open, a job start, `close_result` and a tab switch, so a destination picked before any of them
    /// starts nothing.
    pick_generation: u64,
    /// The Extract button's folder dialog waiting for its answer: its generation and its scope.
    pending: Option<(u64, Scope)>,
    job_rx: Option<Receiver<JobMsg>>,
    /// Joined when the result arrives (its last statement sends it), so a close never cuts the worker short.
    worker: Option<JoinHandle<()>>,
    cancel: Arc<AtomicBool>,
    /// Stop and close (or a close while stopping): the window closes once the job has ended.
    close_after: bool,
    close_ready: bool,
    /// The rows the result's Overwrite offers (`report.approvals()`), counted once when the result lands.
    offered: usize,
    /// Tests: each open takes the next receiver, and its worker waits for one unit before each message it sends;
    /// a dropped sender ends the worker there.
    #[cfg(feature = "test-hooks")]
    pub hold_messages: std::collections::VecDeque<Receiver<()>>,
    /// Tests: the next worker ends without sending anything.
    #[cfg(feature = "test-hooks")]
    pub drop_open_worker: bool,
    /// Tests: the extract worker sends its first progress, then waits on this (or its dropped sender).
    #[cfg(feature = "test-hooks")]
    pub hold_after_first_file: Option<Receiver<()>>,
    /// Tests: the next job's worker ends without sending its result.
    #[cfg(feature = "test-hooks")]
    pub drop_result: bool,
}

impl ArchivesModel {
    /// Opens `path` on the "archive-open" thread; a newer open wins. The worker sends the archive (or why it could not
    /// be opened), then every file's sizes in blocks, then "done".
    pub fn open(&mut self, path: PathBuf) {
        self.generation += 1;
        self.pick_generation += 1;
        let generation = self.generation;
        // The older worker's receiver goes, so its next send fails and it stops.
        self.rx = None;
        #[cfg(feature = "test-hooks")]
        let hold = self.hold_messages.pop_front();
        #[cfg(not(feature = "test-hooks"))]
        let hold: Option<Receiver<()>> = None;
        #[cfg(feature = "test-hooks")]
        let drop_worker = std::mem::take(&mut self.drop_open_worker);
        #[cfg(not(feature = "test-hooks"))]
        let drop_worker = false;
        let (tx, rx) = std::sync::mpsc::channel();
        let p = path.clone();
        let work = move || {
            if drop_worker {
                return;
            }
            // False when the page no longer listens (or a test's hold ended): the worker stops there.
            let send = |msg: Msg| {
                hold.as_ref().is_none_or(|h| h.recv().is_ok()) && tx.send((generation, msg)).is_ok()
            };
            let archive = match Archive::open(&p) {
                Ok(a) => Arc::new(a),
                Err(e) => {
                    send(Msg::Failed(e.to_string()));
                    return;
                }
            };
            if !send(Msg::Opened(Box::new(Opened::build(archive.clone())))) {
                return;
            }
            let n = archive.items().len();
            for start in (0..n).step_by(SIZES_BLOCK) {
                let cells = (start..(start + SIZES_BLOCK).min(n))
                    .map(|i| match archive.sizes(i) {
                        Ok(s) => SizeCell::Ready(s),
                        Err(_) => SizeCell::Failed,
                    })
                    .collect();
                if !send(Msg::Sizes { start, cells }) {
                    return;
                }
            }
            send(Msg::Done);
        };
        match std::thread::Builder::new()
            .name("archive-open".into())
            .spawn(work)
        {
            Ok(_) => {
                self.rx = Some(rx);
                self.browse = Browse::Opening(path);
            }
            Err(e) => {
                self.browse = Browse::Failed {
                    path,
                    message: format!("could not start: {e}"),
                }
            }
        }
    }

    /// The Open archive… file dialog. False when a dialog is open already.
    pub fn pick_archive(&self, ctx: &egui::Context) -> bool {
        let shown = match &self.browse {
            Browse::Empty => None,
            Browse::Opening(p) | Browse::Failed { path: p, .. } => Some(p.as_path()),
            Browse::Open(o) => Some(o.archive.path()),
        };
        let spec = PickerSpec {
            title: Some(PICK_TITLE),
            kind: PickerKind::File {
                filter: ("Skyrim SE archive", &["bsa"]),
            },
            start: None,
            // The folder of the archive on the page, when it still exists (checked on the picker's thread).
            start_candidates: shown
                .and_then(|p| p.parent())
                .map(|p| vec![p.to_path_buf()])
                .unwrap_or_default(),
        };
        self.picker
            .request(ctx, PickerPurpose::ArchiveOpen, None, spec)
    }

    /// Shows `row` of the tree and below (`None`: every folder). A change clears the selection.
    pub fn select_folder(&mut self, row: Option<usize>) {
        let Browse::Open(o) = &mut self.browse else {
            return;
        };
        let row = row.filter(|&r| r < o.tree.len());
        if o.folder != row {
            o.folder = row;
            o.rebuild_rows();
        }
    }

    /// Shows the files whose stored name holds `text`, compared as game paths. Clears the selection.
    pub fn set_filter(&mut self, text: String) {
        let Browse::Open(o) = &mut self.browse else {
            return;
        };
        o.filter = text;
        o.rebuild_rows();
    }

    /// A click on the row of `item`: that row alone; with Ctrl it toggles; with Shift, the rows from the anchor to it.
    pub fn click_row(&mut self, item: usize, ctrl: bool, shift: bool) {
        let Browse::Open(o) = &mut self.browse else {
            return;
        };
        let at = |i: usize| o.rows.iter().position(|&r| r == i);
        match (shift, o.anchor.and_then(at), at(item)) {
            (true, Some(a), Some(b)) => {
                o.selected = o.rows[a.min(b)..=a.max(b)].iter().copied().collect();
            }
            _ if ctrl => {
                if !o.selected.remove(&item) {
                    o.selected.insert(item);
                }
                o.anchor = Some(item);
            }
            _ => {
                o.selected = BTreeSet::from([item]);
                o.anchor = Some(item);
            }
        }
        o.sum_selected();
    }

    /// Takes this frame's picker answers and worker messages; true when something changed. Runs every frame.
    pub fn poll(&mut self) -> bool {
        let mut changed = self.poll_job();
        for d in self.picker.take() {
            changed = true;
            match (d.purpose, d.path) {
                (PickerPurpose::ArchiveOpen, Some(p)) => self.open(p),
                (PickerPurpose::ArchiveExtractFolder, Some(p)) => self.extract_dest = Some(p),
                (PickerPurpose::ArchiveExtractDest(g), p) => self.dest_picked(g, p),
                _ => {}
            }
        }
        let Some(rx) = self.rx.take() else {
            return changed;
        };
        loop {
            match rx.try_recv() {
                Ok((g, msg)) => {
                    changed = true;
                    if g != self.generation {
                        continue;
                    }
                    if let Msg::Done = msg {
                        self.take(msg);
                        return changed;
                    }
                    self.take(msg);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.stopped();
                    return true;
                }
            }
        }
        self.rx = Some(rx);
        changed
    }

    fn take(&mut self, msg: Msg) {
        match (msg, &mut self.browse) {
            (Msg::Opened(o), Browse::Opening(_)) => self.browse = Browse::Open(o),
            (Msg::Failed(message), Browse::Opening(path)) => {
                let path = std::mem::take(path);
                self.browse = Browse::Failed { path, message };
            }
            (Msg::Sizes { start, cells }, Browse::Open(o)) => o.take_sizes(start, cells),
            (Msg::Done, Browse::Open(o)) => o.sizes_done = true,
            _ => {}
        }
    }

    /// The worker ended without its last message.
    fn stopped(&mut self) {
        match &mut self.browse {
            Browse::Opening(path) => {
                let path = std::mem::take(path);
                self.browse = Browse::Failed {
                    path,
                    message: STOPPED.into(),
                };
            }
            Browse::Open(o) if !o.sizes_done => o.sizes_stopped(),
            _ => {}
        }
    }

    /// Work is in flight, so the app keeps frames coming: from `open` until it failed or every size is in, and while
    /// a job runs.
    pub fn busy(&self) -> bool {
        self.job_running()
            || match &self.browse {
                Browse::Opening(_) => true,
                Browse::Open(o) => !o.sizes_done,
                _ => false,
            }
    }

    /// Shows the page's inner tab `tab`; a switch drops a destination still being picked.
    pub fn set_tab(&mut self, tab: PageTab) {
        if self.tab != tab {
            self.tab = tab;
            self.pick_generation += 1;
        }
    }

    /// Why the three Extract buttons are off, or `None`. Each button also needs its own scope.
    pub fn extract_problem(&self) -> Option<&'static str> {
        if !matches!(self.browse, Browse::Open(_)) {
            return Some(NO_ARCHIVE);
        }
        match self.job {
            Job::Extracting { .. } => Some(JOB_RUNNING),
            Job::Extracted { .. } => Some(RESULT_SHOWING),
            Job::Idle => self.picker.busy().then_some(BUSY_HOVER),
        }
    }

    /// An Extract button's click: with `extract_dest` set the job starts there at once, else the "Extract to" folder
    /// dialog asks first.
    pub fn request_extract(&mut self, ctx: &egui::Context, scope: Scope) {
        if self.extract_problem().is_some() {
            return;
        }
        let Browse::Open(o) = &self.browse else {
            return;
        };
        match self.extract_dest.clone() {
            Some(dest) => {
                let request = ExtractRequest {
                    archive: o.archive.clone(),
                    dest,
                    scope,
                };
                self.start_extract(request, Overwrite::No);
            }
            None => {
                self.pick_extract_dest(ctx, scope);
            }
        }
    }

    /// The "Extract to" folder dialog for an extract of `scope`. False when a dialog is open already.
    pub fn pick_extract_dest(&mut self, ctx: &egui::Context, scope: Scope) -> bool {
        let g = self.pick_generation;
        let spec = PickerSpec {
            title: Some(EXTRACT_TITLE),
            ..PickerSpec::folder()
        };
        let asked = self
            .picker
            .request(ctx, PickerPurpose::ArchiveExtractDest(g), None, spec);
        if asked {
            self.pending = Some((g, scope));
        }
        asked
    }

    /// The header's extract folder button: the "Extract to" folder dialog, started at `extract_dest` when it is a
    /// folder (checked on the picker's thread). False when a dialog is open already.
    pub fn pick_extract_folder(&self, ctx: &egui::Context) -> bool {
        let spec = PickerSpec {
            title: Some(EXTRACT_TITLE),
            start_candidates: self.extract_dest.iter().cloned().collect(),
            ..PickerSpec::folder()
        };
        self.picker
            .request(ctx, PickerPurpose::ArchiveExtractFolder, None, spec)
    }

    /// The Extract buttons' folder answer: it starts the job it was asked for, and becomes `extract_dest`, only while
    /// its generation is current; a cancel or a stale answer changes nothing.
    fn dest_picked(&mut self, g: u64, path: Option<PathBuf>) {
        let Some((asked, scope)) = self.pending.take() else {
            return;
        };
        let (Some(dest), Browse::Open(o), Job::Idle) = (path, &self.browse, &self.job) else {
            return;
        };
        if g != asked || asked != self.pick_generation {
            return;
        }
        let request = ExtractRequest {
            archive: o.archive.clone(),
            dest: dest.clone(),
            scope,
        };
        self.extract_dest = Some(dest);
        self.start_extract(request, Overwrite::No);
    }

    /// Runs `request` on the "archive-extract" thread. Nothing starts while a job runs.
    pub fn start_extract(&mut self, request: ExtractRequest, overwrite: Overwrite) {
        if self.job_running() {
            return;
        }
        self.pick_generation += 1;
        self.pending = None;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        #[cfg(feature = "test-hooks")]
        let hold = self.hold_after_first_file.take();
        #[cfg(not(feature = "test-hooks"))]
        let hold: Option<Receiver<()>> = None;
        #[cfg(feature = "test-hooks")]
        let drop_result = std::mem::take(&mut self.drop_result);
        #[cfg(not(feature = "test-hooks"))]
        let drop_result = false;
        let (tx, rx) = std::sync::mpsc::channel();
        let archive = request.archive.clone();
        let opts = ExtractOptions {
            dest: request.dest.clone(),
            scope: request.scope.clone(),
            overwrite,
        };
        let work = move || {
            let mut hold = hold;
            let r = extract(
                &archive,
                &opts,
                &|| cancel.load(Ordering::Relaxed),
                &mut |p| {
                    // Never blocks (unbounded channel); an error only means the page's model is gone.
                    let _ = tx.send(JobMsg::Progress(p));
                    if let Some(h) = hold.take() {
                        let _ = h.recv();
                    }
                },
            );
            if drop_result {
                return;
            }
            // A cancel seen before a batch returns the report so far; one that came during the last batch is not one.
            let (cancelled, result) = match r {
                Ok(report) => (false, Ok(report)),
                Err(ExtractError::Cancelled(report)) => (true, Ok(report)),
                Err(e) => (false, Err(e.to_string())),
            };
            let _ = tx.send(JobMsg::Done { cancelled, result });
        };
        match std::thread::Builder::new()
            .name("archive-extract".into())
            .spawn(work)
        {
            Ok(h) => {
                self.worker = Some(h);
                self.job_rx = Some(rx);
                self.job = Job::Extracting {
                    request,
                    progress: Progress::default(),
                    pace: Pace::new(Instant::now()),
                };
            }
            // As a worker that ends without its result.
            Err(_) => {
                self.offered = 0;
                self.job = Job::Extracted {
                    request,
                    cancelled: false,
                    result: Err(JOB_STOPPED.into()),
                };
            }
        }
    }

    /// The result's Overwrite: the same archive and destination again, for exactly the rows `approvals` offers, each
    /// replaced only while it is still the file the result listed.
    pub fn overwrite_listed(&mut self) {
        let Job::Extracted {
            request,
            result: Ok(report),
            ..
        } = &self.job
        else {
            return;
        };
        let (items, approvals) = report.approvals();
        if items.is_empty() {
            return;
        }
        let request = ExtractRequest {
            archive: request.archive.clone(),
            dest: request.dest.clone(),
            scope: Scope::Items(items),
        };
        self.job = Job::Idle;
        self.start_extract(request, Overwrite::Listed(approvals));
    }

    /// Cancel: the job stops before its next batch; the page shows what it wrote.
    pub fn cancel_job(&mut self) {
        if self.job_running() {
            self.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// The result's Close.
    pub fn close_result(&mut self) {
        if matches!(self.job, Job::Extracted { .. }) {
            self.job = Job::Idle;
            self.pick_generation += 1;
        }
    }

    /// How many files the result's Overwrite replaces; 0 hides it.
    pub fn offered(&self) -> usize {
        match self.job {
            Job::Extracted { .. } => self.offered,
            _ => 0,
        }
    }

    pub fn job_running(&self) -> bool {
        matches!(self.job, Job::Extracting { .. })
    }

    /// Running with its cancel set: nothing undoes that.
    pub fn job_stopping(&self) -> bool {
        self.job_running() && self.cancel.load(Ordering::Relaxed)
    }

    /// The window's close request: true while a job runs, and then the close waits. The page asks Stop and close or
    /// Keep going; once the job is stopping it asks nothing and the window closes when the job has ended.
    pub fn blocks_close(&mut self) -> bool {
        if !self.job_running() {
            return false;
        }
        if self.job_stopping() {
            self.close_after = true;
            // A question still up would let Keep going drop the close this request holds.
            self.close_question = false;
        } else {
            self.close_question = true;
        }
        true
    }

    /// The close question's answer. Stop: cancel, and close once the job has ended. Keep going: the window stays.
    pub fn resolve_close(&mut self, stop: bool) {
        self.close_question = false;
        if !stop {
            self.close_after = false;
        } else if self.job_running() {
            self.cancel_job();
            self.close_after = true;
        } else {
            self.close_ready = true;
        }
    }

    /// True once after a job that held a close has ended and its thread is joined.
    pub fn take_close_ready(&mut self) -> bool {
        std::mem::take(&mut self.close_ready)
    }

    /// Drains the job's channel; true when something changed. A worker that ends without its result is
    /// `JOB_STOPPED`.
    fn poll_job(&mut self) -> bool {
        let Some(rx) = self.job_rx.take() else {
            return false;
        };
        let mut changed = false;
        loop {
            match rx.try_recv() {
                Ok(JobMsg::Progress(new)) => {
                    changed = true;
                    if let Job::Extracting { progress, pace, .. } = &mut self.job {
                        let now = Instant::now();
                        for _ in progress.files_done..new.files_done {
                            pace.finished(now);
                        }
                        *progress = new;
                    }
                }
                Ok(JobMsg::Done { cancelled, result }) => {
                    self.job_ended(cancelled, result);
                    return true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.job_ended(false, Err(JOB_STOPPED.into()));
                    return true;
                }
            }
        }
        self.job_rx = Some(rx);
        changed
    }

    fn job_ended(&mut self, cancelled: bool, result: Result<ExtractReport, String>) {
        // The result is its last statement, and a disconnect means it has returned or unwound: the join is short.
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        self.offered = result.as_ref().map_or(0, |r| r.approvals().0.len());
        if let Job::Extracting { request, .. } = std::mem::take(&mut self.job) {
            self.job = Job::Extracted {
                request,
                cancelled,
                result,
            };
        }
        // A question still up when the job ends by itself is dropped; a Stop given earlier closes the window now.
        self.close_question = false;
        if std::mem::take(&mut self.close_after) {
            self.close_ready = true;
        }
    }
}
