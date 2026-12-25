//! Note RJ6: the Recent folders that are gone. A folder is looked for on a thread of its own, because an unplugged
//! network drive can take half a minute to answer: once when a list with it is first shown, and again when it is
//! clicked.
use super::{AppModel, Dialog};
use eframe::egui;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

/// What looks for a folder; tests put a slow one here.
type Look = fn(&Path) -> bool;

pub struct RecentFolders {
    asked: HashSet<PathBuf>,
    gone: HashSet<PathBuf>,
    /// The clicked folder: it opens when it answers.
    opening: Option<PathBuf>,
    tx: Sender<(PathBuf, bool)>,
    rx: Receiver<(PathBuf, bool)>,
    look: Look,
    /// How many looks were started (tests).
    pub looks: u32,
}

impl Default for RecentFolders {
    fn default() -> Self {
        let (tx, rx) = channel();
        RecentFolders {
            asked: HashSet::new(),
            gone: HashSet::new(),
            opening: None,
            tx,
            rx,
            look: |p| p.is_dir(),
            looks: 0,
        }
    }
}

impl RecentFolders {
    pub fn is_gone(&self, p: &Path) -> bool {
        self.gone.contains(p)
    }

    /// The clicked folder that has not answered yet.
    pub fn opening(&self) -> Option<&Path> {
        self.opening.as_deref()
    }

    #[cfg(feature = "test-hooks")]
    pub fn set_look(&mut self, look: Look) {
        self.look = look;
    }

    fn look_for(&mut self, ctx: &egui::Context, p: PathBuf) {
        self.looks += 1;
        let (tx, ctx, look) = (self.tx.clone(), ctx.clone(), self.look);
        // A thread that can't start leaves the folder unmarked; opening it then says what is wrong.
        let _ = std::thread::Builder::new()
            .name("recent folder".into())
            .spawn(move || {
                let there = look(&p);
                let _ = tx.send((p, there));
                ctx.request_repaint();
            });
    }
}

impl AppModel {
    /// Look for the Recent folders not looked for yet; called while a list of them is on screen.
    pub fn look_for_recent(&mut self, ctx: &egui::Context) {
        for p in &self.settings.recent {
            if self.recent.asked.insert(p.clone()) {
                self.recent.look_for(ctx, p.clone());
            }
        }
    }

    /// A click on a Recent folder: look for it, then open it or say that it is gone.
    pub fn open_recent(&mut self, ctx: &egui::Context, p: PathBuf) {
        self.recent.opening = Some(p.clone());
        self.recent.look_for(ctx, p);
    }

    /// Take the answers in; the header calls it in each frame of each view.
    pub fn poll_recent(&mut self) {
        while let Ok((p, there)) = self.recent.rx.try_recv() {
            if there {
                self.recent.gone.remove(&p);
            } else {
                self.recent.gone.insert(p.clone());
            }
            if self.recent.opening.as_ref() != Some(&p) {
                continue;
            }
            self.recent.opening = None;
            // Another question came up while the folder was slow to answer: it stays.
            if self.dialog.is_none() {
                if there {
                    self.request_open(p);
                } else {
                    self.folder_gone(p);
                }
            }
        }
    }

    /// Whether `root` is no folder; it then says so and nothing is opened.
    pub(super) fn refuse_missing(&mut self, root: &Path) -> bool {
        let missing = !root.is_dir();
        if missing {
            self.folder_gone(root.to_path_buf());
        }
        missing
    }

    fn folder_gone(&mut self, p: PathBuf) {
        self.recent.gone.insert(p.clone());
        self.dialog = Some(Dialog::FolderGone(p));
    }

    pub(super) fn forget_recent_click(&mut self) {
        self.recent.opening = None;
    }

    pub fn remove_recent(&mut self, p: &Path) {
        self.settings.recent.retain(|r| r != p);
        self.save_settings();
    }
}
