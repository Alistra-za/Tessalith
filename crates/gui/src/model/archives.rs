//! The Archives view's state (Note IL4): one Skyrim SE archive opened for browsing. The "archive-open" worker opens
//! it, builds the folder tree and the sorted order, then reads every file's sizes in blocks; `poll` only drains.
use super::picker::{PickerKind, PickerPurpose, PickerSpec};
use eframe::egui;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use vfs::archive::{Archive, Sizes};

/// Files whose sizes go to the page in one message.
const SIZES_BLOCK: usize = 4096;
/// What a reader that ended before the archive landed leaves on the page.
pub const STOPPED: &str = "the archive could not be opened (the reader stopped)";
/// The title of the Open archive… file dialog.
pub const PICK_TITLE: &str = "Open a BSA archive";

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
                label: path[path.rfind('\\').map_or(0, |at| at + 1)..].to_string(),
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
    /// Tests: each open takes the next receiver, and its worker waits for one unit before each message it sends;
    /// a dropped sender ends the worker there.
    #[cfg(feature = "test-hooks")]
    pub hold_messages: std::collections::VecDeque<Receiver<()>>,
    /// Tests: the next worker ends without sending anything.
    #[cfg(feature = "test-hooks")]
    pub drop_open_worker: bool,
}

impl ArchivesModel {
    /// Opens `path` on the "archive-open" thread; a newer open wins. The worker sends the archive (or why it could not
    /// be opened), then every file's sizes in blocks, then "done".
    pub fn open(&mut self, path: PathBuf) {
        self.generation += 1;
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
        let mut changed = false;
        for d in self.picker.take() {
            changed = true;
            if let (PickerPurpose::ArchiveOpen, Some(p)) = (d.purpose, d.path) {
                self.open(p);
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

    /// Work is in flight, so the app keeps frames coming: from `open` until it failed or every size is in.
    pub fn busy(&self) -> bool {
        match &self.browse {
            Browse::Opening(_) => true,
            Browse::Open(o) => !o.sizes_done,
            _ => false,
        }
    }
}
