//! Note ST1: a disk that doesn't answer holds no frame. The window's thread looks neither at the export folder while it
//! draws nor at the source files when the window is back: a thread does, and the window reads the last answer. A thread
//! is never joined, so one that never comes back does not hold up a close; while it is out no second one starts for
//! the same path.
//! Under `test-hooks` the frame does wait for the app's own look, so its answer and repaint never arrive between two
//! steps of a test harness; a look a test has set stays unjoined.
//! Nothing that decides what is written reads these answers.
use super::messages::Severity;
#[cfg(feature = "test-hooks")]
use super::shell::ShellRequest;
use super::shell::{self, STAT_TTL};
use super::{planned_sources, AppModel, SourceStamp};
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
    /// `None` while the answer is from before the last [`FolderLooks::stale`].
    at: Option<Instant>,
    out: bool,
    /// The last look couldn't start: no answer.
    failed: bool,
    /// The look that is out wakes the window when it answers, whatever it finds.
    wake: Arc<AtomicBool>,
}

#[cfg(feature = "test-hooks")]
fn wait_unless(test_look: bool, look: std::thread::JoinHandle<()>) {
    if !test_look {
        let _ = look.join();
    }
}

enum Click {
    Checked(egui::Context),
    Opened,
    Refused,
}

/// The export folder as drawing reads it.
pub struct FolderLooks {
    kept: HashMap<PathBuf, Kept>,
    tx: Sender<(PathBuf, u32, Option<FileType>)>,
    rx: Receiver<(PathBuf, u32, Option<FileType>)>,
    /// Moves on every [`Self::stale`]; a look carries the one it started under.
    generation: u32,
    /// The paths a click waits on: one look each at most.
    clicks_out: HashSet<PathBuf>,
    click_tx: Sender<(PathBuf, Click)>,
    click_rx: Receiver<(PathBuf, Click)>,
    look: FolderLook,
    /// Tests: a test set the look, so no frame waits for it.
    #[cfg(feature = "test-hooks")]
    test_look: bool,
    /// Tests: no look for drawing can be started.
    #[cfg(feature = "test-hooks")]
    pub fail_starts: bool,
    /// How many looks were started.
    pub looks: u32,
}

impl Default for FolderLooks {
    fn default() -> Self {
        let (tx, rx) = channel();
        let (click_tx, click_rx) = channel();
        FolderLooks {
            kept: HashMap::new(),
            tx,
            rx,
            generation: 0,
            clicks_out: HashSet::new(),
            click_tx,
            click_rx,
            #[cfg(feature = "test-hooks")]
            fail_starts: false,
            #[cfg(feature = "test-hooks")]
            test_look: false,
            look: Arc::new(|p| p.metadata().ok().map(|m| m.file_type())),
            looks: 0,
        }
    }
}

impl FolderLooks {
    fn keep(&mut self, p: &Path, generation: u32, answer: Option<FileType>) {
        let current = generation == self.generation;
        if let Some(k) = self.kept.get_mut(p) {
            k.answer = Some(answer);
            k.at = current.then(Instant::now);
            k.out = false;
        }
    }

    fn take(&mut self) {
        while let Ok((p, generation, answer)) = self.rx.try_recv() {
            self.keep(&p, generation, answer);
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

    /// Whether a look started since the last [`Self::stale`] has answered about `p`. A look that couldn't start is no
    /// answer; one from before the `stale` has a new look started for it.
    pub fn answered(&mut self, ctx: &egui::Context, p: &Path) -> bool {
        self.take();
        let Some(k) = self.kept.get(p) else {
            return false;
        };
        if k.out || k.failed {
            return false;
        }
        if k.at.is_none() {
            self.start(ctx, p, None);
            return false;
        }
        true
    }

    /// Whether the last look at `p` couldn't start.
    pub(super) fn failed(&self, p: &Path) -> bool {
        self.kept.get(p).is_some_and(|k| k.failed)
    }

    /// A click's own look: what is at `p` now. A second click while it is out starts nothing.
    pub fn look_for_click(&mut self, ctx: &egui::Context, p: &Path) -> std::io::Result<()> {
        if self.clicks_out.contains(p) {
            return Ok(());
        }
        let (tx, ctx, look, path) = (
            self.click_tx.clone(),
            ctx.clone(),
            self.look.clone(),
            p.to_path_buf(),
        );
        let started = std::thread::Builder::new()
            .name("folder look".into())
            .spawn(move || {
                let answer = if look(&path).is_some_and(|kind| kind.is_dir()) {
                    Click::Checked(ctx.clone())
                } else {
                    Click::Refused
                };
                let _ = tx.send((path, answer));
                ctx.request_repaint();
            });
        #[cfg(feature = "test-hooks")]
        let started = started.map(|t| wait_unless(self.test_look, t));
        started?;
        self.clicks_out.insert(p.to_path_buf());
        Ok(())
    }

    /// The window may have been minimized since the answer. Only the worker that starts Explorer
    /// can check the path immediately before the start (TR4).
    fn open_checked(&mut self, ctx: egui::Context, path: PathBuf) -> std::io::Result<()> {
        let tx = self.click_tx.clone();
        let started = std::thread::Builder::new()
            .name("open folder".into())
            .spawn(move || {
                let answer = if shell::open_folder(&path) {
                    Click::Opened
                } else {
                    Click::Refused
                };
                let _ = tx.send((path, answer));
                ctx.request_repaint();
            })?;
        #[cfg(feature = "test-hooks")]
        wait_unless(false, started);
        #[cfg(not(feature = "test-hooks"))]
        drop(started);
        Ok(())
    }

    /// The new look wakes the window when its answer differs from `last`.
    fn start(&mut self, ctx: &egui::Context, p: &Path, last: Option<Option<FileType>>) {
        self.looks += 1;
        let k = self.kept.entry(p.to_path_buf()).or_default();
        #[cfg(feature = "test-hooks")]
        if self.fail_starts {
            (k.failed, k.out, k.at) = (true, false, Some(Instant::now()));
            return;
        }
        let generation = self.generation;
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
                let _ = tx.send((path, generation, answer));
                // Read after the send: a `look_again` that sets it later finds the answer in the channel.
                if last != Some(answer) || wake.load(Ordering::SeqCst) {
                    ctx.request_repaint();
                }
            });
        #[cfg(feature = "test-hooks")]
        let started = started.map(|t| wait_unless(self.test_look, t));
        k.out = started.is_ok();
        k.failed = started.is_err();
        k.at = started.is_err().then(Instant::now);
    }

    /// As [`Self::ask`], starting nothing: for a click on what was drawn.
    pub fn last(&mut self, p: &Path) -> Option<Option<FileType>> {
        self.take();
        self.kept.get(p).and_then(|k| k.answer)
    }

    /// The disk has changed: the next drawing looks again, and shows the last answer until then.
    pub fn stale(&mut self) {
        self.generation += 1;
        for k in self.kept.values_mut() {
            k.at = None;
        }
    }

    #[cfg(feature = "test-hooks")]
    pub fn set_look(&mut self, look: impl Fn(&Path) -> Option<FileType> + Send + Sync + 'static) {
        self.look = Arc::new(look);
        self.test_look = true;
    }

    /// Tests: waits until every look that is out has answered; a click's answer is left for the next poll.
    #[cfg(feature = "test-hooks")]
    pub fn settle(&mut self) {
        let wait = std::time::Duration::from_secs(60);
        while self.kept.values().any(|k| k.out) {
            let (p, generation, answer) = self.rx.recv_timeout(wait).expect("an answer");
            self.keep(&p, generation, answer);
        }
        let clicks: Vec<_> = (0..self.clicks_out.len())
            .map(|_| self.click_rx.recv_timeout(wait).expect("an answer"))
            .collect();
        for c in clicks {
            self.click_tx.send(c).expect("the receiver is in self");
        }
    }
}

type SourceLook = Arc<dyn Fn(&Path) -> Option<SourceStamp> + Send + Sync>;

/// The answer to one look at a folder's source files.
struct Sources {
    root: Option<PathBuf>,
    /// The plan whose files were looked at: `(generation, applied_seq)`.
    plan: (u64, u64),
    stamps: HashMap<PathBuf, Option<SourceStamp>>,
    definitions: Option<Arc<engine::target_file::CommandTargets>>,
    ctx: egui::Context,
}

/// The looks at the source files on a return to the window.
pub struct SourceLooks {
    /// The folders whose look has not answered: one each at most. `Some` holds a window to wake: it was returned to
    /// while the look was out, so another follows it.
    out: HashMap<Option<PathBuf>, Option<egui::Context>>,
    /// A matching answer can still precede the full plan that clears its marks (TR2).
    after_plan: Option<(PathBuf, egui::Context)>,
    tx: Sender<Sources>,
    rx: Receiver<Sources>,
    look: SourceLook,
    /// Tests: a test set the look, so no frame waits for it.
    #[cfg(feature = "test-hooks")]
    test_look: bool,
    /// How many looks were started.
    pub looks: u32,
}

impl Default for SourceLooks {
    fn default() -> Self {
        let (tx, rx) = channel();
        SourceLooks {
            out: HashMap::new(),
            after_plan: None,
            tx,
            rx,
            look: Arc::new(SourceStamp::of),
            #[cfg(feature = "test-hooks")]
            test_look: false,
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
        self.test_look = true;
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
        if let Some(p) = &export {
            looks.look_again(ctx, p);
        }
        self.rechecks_due = Some((self.root.clone(), export));
        self.look_at_profiles();
        self.look_at_sources(ctx);
    }

    fn look_at_sources(&mut self, ctx: &egui::Context) {
        let root = self.root.clone();
        if root.is_none() && !self.presets_open {
            return;
        }
        if self.items.is_empty() && self.planning.is_some() {
            self.source_looks.after_plan = root.map(|root| (root, ctx.clone()));
            return;
        }
        self.source_looks.after_plan = None;
        if let Some(again) = self.source_looks.out.get_mut(&root) {
            *again = Some(ctx.clone());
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
        // A failed plan can leave no source rows. Still notice a repaired definition.
        let reviewed = self.targets.snapshot();
        let dir = self
            .targets_dir
            .clone()
            .filter(|_| self.export_mode.is_none());
        let folder = root.clone();
        let started = std::thread::Builder::new()
            .name("source look".into())
            .spawn(move || {
                let stamps = paths.into_iter().map(|p| {
                    let now = look(&p);
                    (p, now)
                });
                let stamps = stamps.collect();
                let definitions = dir
                    .map(|dir| {
                        let fresh = Arc::new(engine::target_file::CommandTargets::window());
                        fresh.load(Some(&dir));
                        fresh
                    })
                    .filter(|fresh| !super::targets::same_files(&reviewed, fresh));
                let _ = tx.send(Sources {
                    definitions,
                    root: folder,
                    plan,
                    stamps,
                    ctx: ctx.clone(),
                });
                ctx.request_repaint();
            });
        #[cfg(feature = "test-hooks")]
        let started = started.map(|t| wait_unless(self.source_looks.test_look, t));
        // A thread that can't start leaves the marks as they are; the next return tries again.
        if started.is_ok() {
            self.source_looks.looks += 1;
            self.source_looks.out.insert(root, None);
        }
    }

    /// True once after a return to the window, as soon as the look at the export folder it started has answered: then
    /// the caller runs its own rechecks, after this one's. Another project or export folder meanwhile drops them; a
    /// look that couldn't start leaves them for the next return.
    pub fn take_due_rechecks(&mut self, ctx: &egui::Context) -> bool {
        let Some((root, export)) = &self.rechecks_due else {
            return false;
        };
        if *root != self.root || *export != self.export_folder_chosen() {
            self.rechecks_due = None;
            return false;
        }
        if let Some(p) = export {
            if !self.folder_looks.get_mut().answered(ctx, p) {
                return false;
            }
        }
        self.rechecks_due = None;
        self.recheck_old_names();
        true
    }

    /// Takes the answers in. One for another folder is dropped. One from before a plan marks nothing and is asked
    /// again: that plan can have read a file before the change the look saw.
    pub(super) fn sources_landed(&mut self) {
        while let Ok(a) = self.source_looks.rx.try_recv() {
            let again = self.source_looks.out.remove(&a.root).flatten();
            if self.root != a.root {
                continue;
            }
            let fits = a.plan == (self.generation, self.applied_seq);
            if fits {
                self.flag_changed(|p| a.stamps.get(p).copied());
                if let Some(snapshot) = a.definitions {
                    if self.root.is_none() {
                        self.targets.pending = Some(snapshot);
                        self.land_targets(true);
                    } else if self.export.in_flight() {
                        self.definitions_waiting = true;
                    } else if self.planning.is_none() {
                        self.drop_waiting_export();
                        self.replan();
                    }
                }
            }
            if let Some(ctx) = again {
                self.look_at_sources(&ctx);
            } else if self.planning.is_some() {
                self.source_looks.after_plan = a.root.map(|root| (root, a.ctx));
            } else if !fits {
                self.look_at_sources(&a.ctx);
            }
        }
    }

    pub(super) fn recheck_after_plan(&mut self) {
        if self.planning.is_none() {
            if let Some((root, ctx)) = self.source_looks.after_plan.take() {
                if self.root.as_ref() == Some(&root) {
                    self.look_at_sources(&ctx);
                }
            }
        }
    }

    pub(super) fn open_click_landed(&mut self) {
        while let Ok((p, answer)) = self.folder_looks.get_mut().click_rx.try_recv() {
            let current = self.export_folder_chosen().as_ref() == Some(&p);
            let looks = self.folder_looks.get_mut();
            if current {
                match answer {
                    Click::Checked(ctx) => match looks.open_checked(ctx, p.clone()) {
                        Ok(()) => continue,
                        Err(e) => self.messages.notify(
                            Severity::Warning,
                            format!("Could not open {}. {e}", p.display()),
                        ),
                    },
                    Click::Opened => {
                        #[cfg(feature = "test-hooks")]
                        self.shell.push(ShellRequest::Open(p.clone()));
                    }
                    Click::Refused => {
                        let why = format!(
                            "{} is not a folder any more, so it was not opened.",
                            p.display()
                        );
                        self.messages.notify(Severity::Warning, why);
                    }
                }
                looks.stale();
            }
            looks.clicks_out.remove(&p);
        }
    }
}
