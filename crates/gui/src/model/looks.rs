//! Note ST1: a disk that doesn't answer holds no frame. The window's thread looks neither at the export folder while it
//! draws nor at the source files when the window is back: a thread does, and the window reads the last answer. A thread
//! is never joined, so one that never comes back does not hold up a close; while it is out no second one starts for
//! the same path.
//! Nothing that decides what is written reads these answers.
use super::{planned_sources, shell::STAT_TTL, AppModel, SourceStamp};
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::fs::FileType;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Instant;

/// What a path is; `None`: nothing there, or it can't be read.
type FolderLook = Arc<dyn Fn(&Path) -> Option<FileType> + Send + Sync>;

#[derive(Default)]
struct Kept {
    /// The last answer; `None` until the first one.
    answer: Option<Option<FileType>>,
    /// When it came (or a look failed to start).
    at: Option<Instant>,
    out: bool,
    /// The look that is out wakes the window when it answers, whatever it finds.
    wake: Arc<AtomicBool>,
}

/// The export folder as drawing reads it.
pub struct FolderLooks {
    kept: HashMap<PathBuf, Kept>,
    tx: Sender<(PathBuf, Option<FileType>)>,
    rx: Receiver<(PathBuf, Option<FileType>)>,
    look: FolderLook,
    /// How many looks were started.
    pub looks: u32,
}

impl Default for FolderLooks {
    fn default() -> Self {
        let (tx, rx) = channel();
        FolderLooks {
            kept: HashMap::new(),
            tx,
            rx,
            look: Arc::new(|p| p.metadata().ok().map(|m| m.file_type())),
            looks: 0,
        }
    }
}

impl FolderLooks {
    fn keep(&mut self, p: &Path, answer: Option<FileType>) {
        if let Some(k) = self.kept.get_mut(p) {
            k.answer = Some(answer);
            k.at = Some(Instant::now());
            k.out = false;
        }
    }

    fn take(&mut self) {
        while let Ok((p, answer)) = self.rx.try_recv() {
            self.keep(&p, answer);
        }
    }

    /// The last answer about `p`, `None` before the first. Starts a look when none is out and the answer is missing or
    /// older than [`STAT_TTL`]; a still window repaints only when an answer differs from the last.
    pub fn ask(&mut self, ctx: &egui::Context, p: &Path) -> Option<Option<FileType>> {
        self.take();
        let due = self
            .kept
            .get(p)
            .is_none_or(|k| !k.out && k.at.is_none_or(|at| at.elapsed() >= STAT_TTL));
        if due {
            let last = self.kept.get(p).and_then(|k| k.answer);
            self.start(ctx, p, last);
        }
        self.kept.get(p).and_then(|k| k.answer)
    }

    /// Looks at `p` however young the kept answer is, or takes the look that is out: either way the window wakes
    /// when it answers. [`Self::is_out`] tells when that was.
    pub fn look_again(&mut self, ctx: &egui::Context, p: &Path) {
        self.take();
        match self.kept.get(p).filter(|k| k.out) {
            Some(k) => k.wake.store(true, Ordering::SeqCst),
            None => self.start(ctx, p, None),
        }
    }

    pub fn is_out(&mut self, p: &Path) -> bool {
        self.take();
        self.kept.get(p).is_some_and(|k| k.out)
    }

    /// The new look wakes the window when its answer differs from `last`.
    fn start(&mut self, ctx: &egui::Context, p: &Path, last: Option<Option<FileType>>) {
        self.looks += 1;
        let k = self.kept.entry(p.to_path_buf()).or_default();
        k.wake = Arc::default();
        let wake = k.wake.clone();
        let (tx, ctx, look, path) = (
            self.tx.clone(),
            ctx.clone(),
            self.look.clone(),
            p.to_path_buf(),
        );
        let started = std::thread::Builder::new()
            .name("folder look".into())
            .spawn(move || {
                let answer = look(&path);
                let _ = tx.send((path, answer));
                // Read after the send: a `look_again` that sets it later finds the answer in the channel.
                if last != Some(answer) || wake.load(Ordering::SeqCst) {
                    ctx.request_repaint();
                }
            });
        k.out = started.is_ok();
        k.at = started.is_err().then(Instant::now);
    }

    /// As [`Self::ask`], starting nothing: for a click on what was drawn.
    pub fn last(&mut self, p: &Path) -> Option<Option<FileType>> {
        self.take();
        self.kept.get(p).and_then(|k| k.answer)
    }

    /// The disk has changed: the next drawing looks again, and shows the last answer until then.
    pub fn stale(&mut self) {
        for k in self.kept.values_mut() {
            k.at = None;
        }
    }

    #[cfg(feature = "test-hooks")]
    pub fn set_look(&mut self, look: impl Fn(&Path) -> Option<FileType> + Send + Sync + 'static) {
        self.look = Arc::new(look);
    }

    /// Tests: waits until every look that is out has answered.
    #[cfg(feature = "test-hooks")]
    pub fn settle(&mut self) {
        while self.kept.values().any(|k| k.out) {
            let wait = std::time::Duration::from_secs(60);
            let (p, answer) = self.rx.recv_timeout(wait).expect("an answer");
            self.keep(&p, answer);
        }
    }
}

type SourceLook = Arc<dyn Fn(&Path) -> Option<SourceStamp> + Send + Sync>;

/// The answer to one look at a folder's source files.
struct Sources {
    root: PathBuf,
    /// The plan whose files were looked at: `(generation, applied_seq)`.
    plan: (u64, u64),
    stamps: HashMap<PathBuf, Option<SourceStamp>>,
}

/// The looks at the source files on a return to the window.
pub struct SourceLooks {
    /// The folders whose look has not answered: one each at most.
    out: HashSet<PathBuf>,
    tx: Sender<Sources>,
    rx: Receiver<Sources>,
    look: SourceLook,
    /// How many looks were started.
    pub looks: u32,
}

impl Default for SourceLooks {
    fn default() -> Self {
        let (tx, rx) = channel();
        SourceLooks {
            out: HashSet::new(),
            tx,
            rx,
            look: Arc::new(SourceStamp::of),
            looks: 0,
        }
    }
}

impl SourceLooks {
    #[cfg(feature = "test-hooks")]
    pub fn set_look(&mut self, look: impl Fn(&Path) + Send + Sync + 'static) {
        // Read first, so a test can hold an answer that was true before it changed the file.
        self.look = Arc::new(move |p| {
            let stamp = SourceStamp::of(p);
            look(p);
            stamp
        });
    }

    /// Tests: waits until every look that is out has answered; the next poll takes the answers.
    #[cfg(feature = "test-hooks")]
    pub fn settle(&mut self) {
        let wait = std::time::Duration::from_secs(60);
        let answers: Vec<_> = (0..self.out.len())
            .map(|_| self.rx.recv_timeout(wait).expect("an answer"))
            .collect();
        for a in answers {
            self.tx.send(a).expect("the receiver is in self");
        }
    }
}

impl AppModel {
    /// The window is back. A hand edit of `sdc.toml` is taken now, before anything of the window can be saved over
    /// it; the source files are looked at on a thread, and `sources_landed` marks what changed.
    pub fn check_sources_on_focus(&mut self, ctx: &egui::Context) {
        if self.take_hand_edit() {
            self.replan_hand_edit();
        }
        // The export folder can have come or gone meanwhile, and its drive with it: what looks into it waits for
        // this answer (`take_due_rechecks`).
        let export = self.export_folder_chosen();
        let looks = self.folder_looks.get_mut();
        looks.stale();
        if let Some(p) = export {
            looks.look_again(ctx, &p);
        }
        self.rechecks_due = true;
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.items.is_empty() || self.source_looks.out.contains(&root) {
            return;
        }
        let paths: HashSet<PathBuf> = self
            .items
            .iter()
            .flat_map(|i| {
                planned_sources(i)
                    .filter_map(|(p, stamp)| stamp.map(|_| p))
                    .chain(i.stamp.map(|_| i.input.as_path()))
            })
            .map(Path::to_path_buf)
            .collect();
        let plan = (self.generation, self.applied_seq);
        let (tx, ctx, look) = (
            self.source_looks.tx.clone(),
            ctx.clone(),
            self.source_looks.look.clone(),
        );
        let folder = root.clone();
        let started = std::thread::Builder::new()
            .name("source look".into())
            .spawn(move || {
                let stamps = paths.into_iter().map(|p| {
                    let now = look(&p);
                    (p, now)
                });
                let stamps = stamps.collect();
                let _ = tx.send(Sources {
                    root: folder,
                    plan,
                    stamps,
                });
                ctx.request_repaint();
            });
        // A thread that can't start leaves the marks as they are; the next return tries again.
        if started.is_ok() {
            self.source_looks.looks += 1;
            self.source_looks.out.insert(root);
        }
    }

    /// True once after a return to the window, as soon as no look at the export folder is out: then the caller runs
    /// its own rechecks, after this one's.
    pub fn take_due_rechecks(&mut self) -> bool {
        let out = self.rechecks_due
            && self
                .export_folder_chosen()
                .is_some_and(|p| self.folder_looks.get_mut().is_out(&p));
        if !self.rechecks_due || out {
            return false;
        }
        self.rechecks_due = false;
        self.recheck_old_names();
        true
    }

    /// Takes the answers in. One for another folder, or from before a plan, is dropped: that plan read the files anew.
    pub(super) fn sources_landed(&mut self) {
        while let Ok(a) = self.source_looks.rx.try_recv() {
            self.source_looks.out.remove(&a.root);
            if self.root.as_ref() == Some(&a.root) && a.plan == (self.generation, self.applied_seq)
            {
                self.flag_changed(|p| a.stamps.get(p).copied());
            }
        }
    }
}
