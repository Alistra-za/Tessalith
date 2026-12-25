//! Note RJ6: the Recent folders that can't be opened. A folder is looked into on a thread of its own, because an
//! unplugged network drive can take half a minute to answer: once when a list with it is first shown, on a click, and
//! after the answer to the unsaved question. The window's thread never looks.
use super::{AppModel, Dialog};
use eframe::egui;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

/// What looks into a folder; tests put a slow or a failing one here.
type Look = fn(&Path) -> std::io::Result<()>;

/// Why a folder can't be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// Nothing is there.
    Gone,
    /// What the system says.
    Other(String),
}

impl Fault {
    pub fn text(&self) -> &str {
        match self {
            Fault::Gone => "Folder not found",
            Fault::Other(e) => e,
        }
    }
}

impl From<std::io::Error> for Fault {
    fn from(e: std::io::Error) -> Self {
        match e.kind() {
            std::io::ErrorKind::NotFound => Fault::Gone,
            _ => Fault::Other(e.to_string()),
        }
    }
}

/// What the answer to a look is for, besides the folder's mark.
enum Then {
    /// A click in a list: open the folder, or ask first.
    Open,
    /// The unsaved question was answered: save or drop the edits, then open.
    Answered { save: bool },
}

pub struct RecentFolders {
    /// The number of the last look at each folder: an older one's answer sets no mark.
    asked: HashMap<PathBuf, u32>,
    faults: HashMap<PathBuf, Fault>,
    /// The one look whose answer opens a folder, by its number.
    opening: Option<(u32, PathBuf, Then)>,
    tx: Sender<(u32, PathBuf, Option<Fault>)>,
    rx: Receiver<(u32, PathBuf, Option<Fault>)>,
    look: Look,
    /// How many looks were started; the last one's number.
    pub looks: u32,
}

impl Default for RecentFolders {
    fn default() -> Self {
        let (tx, rx) = channel();
        RecentFolders {
            asked: HashMap::new(),
            faults: HashMap::new(),
            opening: None,
            tx,
            rx,
            look: |p| std::fs::read_dir(p).map(|_| ()),
            looks: 0,
        }
    }
}

impl RecentFolders {
    pub fn fault(&self, p: &Path) -> Option<&Fault> {
        self.faults.get(p)
    }

    /// The clicked folder that has not answered yet.
    pub fn opening(&self) -> Option<&Path> {
        self.opening.as_ref().map(|(_, p, _)| p.as_path())
    }

    #[cfg(feature = "test-hooks")]
    pub fn set_look(&mut self, look: Look) {
        self.look = look;
    }

    /// Starts a look into `p` and returns its number.
    fn look_into(&mut self, ctx: &egui::Context, p: &Path) -> u32 {
        self.looks += 1;
        let n = self.looks;
        self.asked.insert(p.to_path_buf(), n);
        let (tx, ctx, look, p) = (self.tx.clone(), ctx.clone(), self.look, p.to_path_buf());
        let failed = (self.tx.clone(), p.clone());
        let started = std::thread::Builder::new()
            .name("recent folder".into())
            .spawn(move || {
                let fault = look(&p).err().map(Fault::from);
                let _ = tx.send((n, p, fault));
                ctx.request_repaint();
            });
        if let Err(e) = started {
            let (tx, p) = failed;
            let _ = tx.send((n, p, Some(e.into())));
        }
        n
    }

    /// `root` opens now: a click still out is not wanted any more, and a mark on `root` is out of date.
    pub(super) fn opened(&mut self, root: &Path) {
        self.opening = None;
        self.asked.remove(root);
        self.faults.remove(root);
    }

    /// The question about the unsaved edits was taken back.
    pub fn cancel_click(&mut self) {
        self.opening = None;
    }
}

impl AppModel {
    /// Look into the Recent folders not looked into yet; called while a list of them is on screen.
    pub fn look_for_recent(&mut self, ctx: &egui::Context) {
        for p in &self.settings.recent {
            if !self.recent.asked.contains_key(p) {
                self.recent.look_into(ctx, p);
            }
        }
    }

    /// A click on a Recent folder: look into it, then open it or say why not.
    pub fn open_recent(&mut self, ctx: &egui::Context, p: PathBuf) {
        let n = self.recent.look_into(ctx, &p);
        self.recent.opening = Some((n, p, Then::Open));
    }

    /// The answer to `Dialog::OpenUnsaved`. The folder can have gone while the question was up, so it is looked into
    /// again; the question stays on screen until then, so no edit is made meanwhile.
    pub fn answer_open_unsaved(&mut self, ctx: &egui::Context, root: PathBuf, save: bool) {
        let n = self.recent.look_into(ctx, &root);
        self.recent.opening = Some((n, root, Then::Answered { save }));
    }

    /// Take the answers in; the header calls it in each frame of each view.
    pub fn poll_recent(&mut self) {
        while let Ok((n, p, fault)) = self.recent.rx.try_recv() {
            if self.recent.asked.get(&p) == Some(&n) {
                match &fault {
                    Some(f) => self.recent.faults.insert(p.clone(), f.clone()),
                    None => self.recent.faults.remove(&p),
                };
            }
            let Some((_, _, then)) = self.recent.opening.take_if(|o| o.0 == n) else {
                continue;
            };
            // Another question came up while the folder was slow to answer: it stays.
            let wanted = match &then {
                Then::Open => self.dialog.is_none(),
                Then::Answered { .. } => {
                    matches!(&self.dialog, Some(Dialog::OpenUnsaved(q)) if *q == p)
                }
            };
            if !wanted {
                continue;
            }
            match (fault, then) {
                (Some(f), _) => self.dialog = Some(Dialog::FolderFault(p, f)),
                (None, Then::Open) => {
                    self.request_open(p);
                }
                (None, Then::Answered { save }) => self.resolve_open_unsaved(p, save),
            }
        }
    }

    pub fn remove_recent(&mut self, p: &Path) {
        self.settings.recent.retain(|r| r != p);
        // Cancel puts back the list of before the open (AG93), without what was removed since.
        if let Some((_, recent, ..)) = &mut self.opening {
            recent.retain(|r| r != p);
        }
        self.save_settings();
    }
}
