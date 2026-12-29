//! Note RJ6: the Recent folders that can't be opened. A folder is looked into on a thread of its own, because an
//! unplugged network drive can take half a minute to answer: once when a list with it is first shown, on a click, and
//! after the answer to the unsaved question. The window's thread never looks. The recent archives (Note IN14) are looked
//! at the same way, once each when the Archives page shows; one that is gone leaves the list.
use super::{AppModel, Dialog};
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

/// What looks into a folder; tests put a slow or a failing one here.
type Look = Arc<dyn Fn(&Path) -> std::io::Result<()> + Send + Sync>;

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
    /// The recent archives whose last look has answered.
    answered: HashSet<PathBuf>,
    /// The one look whose answer opens a folder, by its number.
    opening: Option<(u32, PathBuf, Then)>,
    tx: Sender<(u32, PathBuf, Option<Fault>)>,
    rx: Receiver<(u32, PathBuf, Option<Fault>)>,
    look: Look,
    /// How many looks were started; the last one's number.
    pub looks: u32,
    /// Tests: the recent archives' answers that came after a newer look or an open, and changed nothing.
    #[cfg(feature = "test-hooks")]
    pub late: u32,
}

impl Default for RecentFolders {
    fn default() -> Self {
        let (tx, rx) = channel();
        RecentFolders {
            asked: HashMap::new(),
            faults: HashMap::new(),
            answered: HashSet::new(),
            opening: None,
            tx,
            rx,
            look: Arc::new(|p| std::fs::read_dir(p).map(|_| ())),
            looks: 0,
            #[cfg(feature = "test-hooks")]
            late: 0,
        }
    }
}

impl RecentFolders {
    /// For the recent archives: a look at a file.
    pub(super) fn archives() -> Self {
        RecentFolders {
            look: Arc::new(|p| match p.is_file() {
                true => Ok(()),
                false => Err(std::io::ErrorKind::NotFound.into()),
            }),
            ..Default::default()
        }
    }

    pub fn fault(&self, p: &Path) -> Option<&Fault> {
        self.faults.get(p)
    }

    /// Whether the last look at the recent archive `p` has answered, so another look won't wait long.
    pub fn answered(&self, p: &Path) -> bool {
        self.answered.contains(p)
    }

    /// The clicked folder that has not answered yet.
    pub fn opening(&self) -> Option<&Path> {
        self.opening.as_ref().map(|(_, p, _)| p.as_path())
    }

    #[cfg(feature = "test-hooks")]
    pub fn set_look(
        &mut self,
        look: impl Fn(&Path) -> std::io::Result<()> + Send + Sync + 'static,
    ) {
        self.look = Arc::new(look);
    }

    /// Tests: waits until `n` answers are in for the next frame to take.
    #[cfg(feature = "test-hooks")]
    pub fn wait_for_answers(&self, n: usize) {
        let wait = std::time::Duration::from_secs(60);
        let answers: Vec<_> = (0..n)
            .map(|_| self.rx.recv_timeout(wait).expect("an answer"))
            .collect();
        for a in answers {
            self.tx.send(a).expect("the receiver is in self");
        }
    }

    /// Starts a look into `p` and returns its number.
    fn look_into(&mut self, ctx: &egui::Context, p: &Path) -> u32 {
        self.looks += 1;
        let n = self.looks;
        self.asked.insert(p.to_path_buf(), n);
        let (tx, ctx, look, p) = (
            self.tx.clone(),
            ctx.clone(),
            self.look.clone(),
            p.to_path_buf(),
        );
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
    pub(crate) fn opened(&mut self, root: &Path) {
        self.opening = None;
        self.asked.remove(root);
        self.faults.remove(root);
        self.answered.remove(root);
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

    /// Take the archives that are gone off the recent list; called in each frame of the Archives page. Nothing is saved
    /// for it.
    pub fn drop_gone_archives(&mut self, ctx: &egui::Context) {
        for p in &self.settings.archives.recent {
            if !self.recent_archives.asked.contains_key(p) {
                self.recent_archives.look_into(ctx, p);
            }
        }
        while let Ok((n, p, fault)) = self.recent_archives.rx.try_recv() {
            if self.recent_archives.asked.get(&p) != Some(&n) {
                #[cfg(feature = "test-hooks")]
                {
                    self.recent_archives.late += 1;
                }
                continue;
            }
            if fault != Some(Fault::Gone) {
                // A look that couldn't start (no thread) says nothing about the drive.
                if fault.is_none() {
                    self.recent_archives.answered.insert(p);
                }
                continue;
            }
            // A save that merges another window's list can bring it back: it is looked at again then.
            self.recent_archives.asked.remove(&p);
            self.settings.archives.recent.retain(|r| *r != p);
            // From the merge base too: the user removed nothing.
            if let Some((base, _)) = &mut self.settings_base {
                base.archives.recent.retain(|r| *r != p);
            }
        }
    }

    pub(crate) fn cancel_recent_open(&mut self, why: &str) {
        if let Some((_, path, _)) = self.recent.opening.take() {
            self.open_skipped(&path, why);
        }
    }

    /// A click on a Recent folder: look into it, then open it or say why not.
    pub fn open_recent(&mut self, ctx: &egui::Context, p: PathBuf) {
        self.cancel_recent_open("another folder was requested");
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
            if !wanted || self.shell_blocks_open {
                self.open_skipped(&p, "another question or a close request took priority");
                continue;
            }
            match (fault, then) {
                (Some(f), _) => self.dialog = Some(Dialog::FolderFault(p, f)),
                (None, Then::Open) => {
                    self.want_folder(p);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_that_failed_to_start_is_no_answer() {
        let p = PathBuf::from(r"Q:\gone\X - Textures.bsa");
        let mut settings = crate::settings::GuiSettings::default();
        settings.archives.recent = vec![p.clone()];
        let session = Arc::new(engine::session::Session::new().unwrap());
        let mut m = AppModel::new(settings, None, session);
        // What `look_into` sends when the thread can't be started.
        m.recent_archives.asked.insert(p.clone(), 1);
        let fault = Some(Fault::Other("no thread".into()));
        m.recent_archives.tx.send((1, p.clone(), fault)).unwrap();
        m.drop_gone_archives(&egui::Context::default());
        assert!(!m.recent_archives.answered(&p), "the link waits");
        assert_eq!(m.settings.archives.recent, [p]);
    }
}
