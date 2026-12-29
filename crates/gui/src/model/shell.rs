//! Explorer requests (Task 5, items 6 and 14; DECISIONS AG34): open a folder, or open a folder with a file selected.
//! The model queues a [`ShellRequest`]; the app spawns it ([`spawn`]), so tests see the queue and never start
//! Explorer. The command line is built by a pure function with no shell involved.
use super::export::Row;
use super::AppModel;
use eframe::egui;
use std::ffi::OsString;
use std::fs::FileType;
use std::path::{Component, Path, PathBuf, Prefix};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellRequest {
    /// `explorer.exe "<folder>"`.
    Open(PathBuf),
    /// `explorer.exe /select,"<file>"`.
    Reveal(PathBuf),
    /// `explorer.exe <url>`: Explorer hands it to the default browser. Only `ui::about` builds one, from its fixed
    /// GitHub address and a checked tag or commit, so no user text reaches the command line.
    Url(String),
}

/// The path as Explorer takes it: with backslashes (`/select,` fails with forward slashes) and without a `\\?\` prefix,
/// which the shell refuses.
fn windows_path(p: &Path) -> PathBuf {
    let mut parts = p.components();
    let mut plain = OsString::new();
    if let Some(Component::Prefix(prefix)) = parts.next() {
        match prefix.kind() {
            Prefix::VerbatimDisk(d) => plain.push(format!("{}:", d as char)),
            Prefix::VerbatimUNC(server, share) => {
                plain.push(r"\\");
                plain.push(server);
                plain.push(r"\");
                plain.push(share);
            }
            _ => {}
        }
    }
    if plain.is_empty() {
        return p.components().collect();
    }
    plain.push(parts.as_path());
    Path::new(&plain).components().collect()
}

/// `path` in quotes, which no Windows path can hold.
fn quoted(path: &Path) -> OsString {
    let mut q = OsString::from("\"");
    q.push(path);
    q.push("\"");
    q
}

/// What follows `explorer.exe` on its command line. Explorer splits that line itself, at commas too, and opens
/// Documents for a quoted `"/select,<path>"`, which `Command::arg` makes of a path with a space. So only the path is
/// quoted, and the line is handed over as it is.
pub fn command_line(req: &ShellRequest) -> OsString {
    match req {
        ShellRequest::Open(dir) => {
            let dir = windows_path(dir);
            // Only a root ends in a backslash here, which would escape the quote after it.
            match (dir.parent(), dir.components().next()) {
                (None, Some(Component::Prefix(p))) if matches!(p.kind(), Prefix::UNC(..)) => {
                    quoted(Path::new(p.as_os_str()))
                }
                (None, _) => dir.into_os_string(),
                _ => quoted(&dir),
            }
        }
        ShellRequest::Reveal(file) => {
            let mut line = OsString::from("/select,");
            line.push(quoted(&windows_path(file)));
            line
        }
        ShellRequest::Url(url) => url.into(),
    }
}

/// Run on the worker. Explorer would launch a file in the folder's place (IY4).
pub(super) fn open_folder(path: &Path) -> bool {
    let folder = path.is_dir();
    #[cfg(not(feature = "test-hooks"))]
    if folder {
        spawn(&ShellRequest::Open(path.to_owned()));
    }
    folder
}

/// Start Explorer for `req`, detached and never waited on (Explorer exits with 1 even when it worked). A failure to
/// start is ignored: there is nothing the user could do with it.
pub fn spawn(req: &ShellRequest) {
    let _ = with_request(Command::new("explorer.exe"), req).spawn();
}

/// `c` with `req` on its command line, detached and without input or output. Tests give another program than Explorer.
pub fn with_request(mut c: Command, req: &ShellRequest) -> Command {
    c.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS
        c.creation_flags(0x0000_0008);
        c.raw_arg(command_line(req));
    }
    c
}

pub struct ExportFolderState {
    pub label: &'static str,
    pub folder: Result<PathBuf, String>,
}

fn file_type(p: &Path) -> Option<FileType> {
    p.metadata().ok().map(|m| m.file_type())
}

/// Why the export folder's buttons are off until its first look has answered.
pub const CHECKING_FOLDER: &str = "Checking the export folder…";

/// The longest of the button's texts: `ui::header::open_folder_button` takes its width.
pub const NOT_CREATED_LABEL: &str = "Open export folder (not created yet: export creates it)";

impl AppModel {
    /// The requests queued since the last call; the app starts Explorer for each.
    pub fn take_shell(&mut self) -> Vec<ShellRequest> {
        std::mem::take(&mut self.shell)
    }

    /// The export folder, or why "Open export folder" is off: Explorer would show some other folder instead.
    /// For drawing: the last answer of a look on a thread (Note ST1), never a look of its own.
    pub fn export_folder_state(&self, ctx: &egui::Context) -> ExportFolderState {
        self.export_folder_with(|p| self.folder_looks.borrow_mut().ask(ctx, p))
    }

    /// `look` answers `None` while the folder has not been looked at.
    fn export_folder_with(
        &self,
        look: impl FnOnce(&Path) -> Option<Option<FileType>>,
    ) -> ExportFolderState {
        let Some(p) = self.export_folder_chosen() else {
            return ExportFolderState {
                label: "Open export folder (none chosen yet)",
                folder: Err("No export folder chosen yet".into()),
            };
        };
        let Some(found) = look(&p) else {
            return ExportFolderState {
                label: "Open export folder",
                folder: Err(CHECKING_FOLDER.into()),
            };
        };
        match found {
            Some(kind) if kind.is_dir() => ExportFolderState {
                label: "Open export folder",
                folder: Ok(p),
            },
            Some(_) => ExportFolderState {
                label: "Open export folder (a file uses this path)",
                folder: Err(format!(
                    "A file already exists at {}. Choose another export folder.",
                    p.display()
                )),
            },
            None => ExportFolderState {
                label: NOT_CREATED_LABEL,
                folder: Err(format!(
                    "The export folder does not exist yet: {}. Export creates it.",
                    p.display()
                )),
            },
        }
    }

    /// Open the export folder in Explorer; the reason when it cannot.
    /// The kept answer only refuses: the path is looked at again on a thread, before Explorer starts.
    pub fn open_export_folder(&mut self, ctx: &egui::Context) -> Result<(), String> {
        let asked = self
            .export_folder_with(|p| self.folder_looks.borrow_mut().last(p))
            .folder
            .and_then(|p| {
                self.folder_looks
                    .get_mut()
                    .look_for_click(ctx, &p)
                    .map_err(|e| format!("could not look at {}: {e}", p.display()))
            });
        // The button was drawn enabled: an answer that arrived since must not make the click do nothing.
        if let Err(why) = &asked {
            self.messages
                .notify(super::messages::Severity::Warning, why.clone());
        }
        asked
    }

    /// Select `file` in Explorer; the reason when it is not on disk.
    pub fn reveal(&mut self, file: &Path) -> Result<(), String> {
        if !file.is_file() {
            return Err(format!("{} is not on disk", file.display()));
        }
        self.shell.push(ShellRequest::Reveal(file.to_path_buf()));
        Ok(())
    }

    /// `p.is_file()` through [`AppModel::stats`]: drawing code asks every frame (AG128).
    pub fn stat_is_file(&self, p: &Path) -> bool {
        self.stats
            .borrow_mut()
            .is_file(p, std::time::Instant::now())
    }

    /// Why "Show in Explorer" is off for the source of texture `key`.
    pub fn reveal_problem(&self, key: &str) -> Option<String> {
        match self.item(key) {
            None => Some("no such texture".into()),
            Some(i) if !self.stat_is_file(&i.input) => {
                Some(format!("{} is not on disk", i.input.display()))
            }
            Some(_) => None,
        }
    }

    /// Select the source file of texture `key` in Explorer.
    pub fn reveal_item(&mut self, key: &str) -> Result<(), String> {
        let input = self
            .item(key)
            .map(|i| i.input.clone())
            .ok_or_else(|| "no such texture".to_string())?;
        self.reveal(&input)
    }

    /// What a Files row reveals: the written output once it exists, otherwise the source.
    pub fn row_reveal_target(&self, r: &Row) -> Option<PathBuf> {
        self.row_reveal_with(r, &mut |p| p.is_file())
    }

    /// [`Self::row_reveal_target`] with the "is a file" test given.
    pub fn row_reveal_with(
        &self,
        r: &Row,
        is_file: &mut dyn FnMut(&Path) -> bool,
    ) -> Option<PathBuf> {
        #[cfg(feature = "test-hooks")]
        super::hot(super::Hot::RevealCopies);
        self.row_reveal_path(r, is_file).map(Path::to_path_buf)
    }

    /// [`Self::row_reveal_with`] borrowing the path: the drawer asks for every visible row each frame (with a cached
    /// "is a file") and owns the path only when the row's button is pressed.
    pub fn row_reveal_path<'a>(
        &'a self,
        r: &'a Row,
        is_file: &mut dyn FnMut(&Path) -> bool,
    ) -> Option<&'a Path> {
        let of = if r.also {
            &self.export.also_outputs
        } else {
            &self.export.outputs
        };
        let output = of.get(&r.job_key).map(Path::new);
        output
            .filter(|p| is_file(p))
            .or_else(|| Some(Path::new(&r.path)).filter(|p| is_file(p)))
    }
}

/// Filesystem answers the drawer asks every frame, re-checked at most once per [`STAT_TTL`] (DECISIONS AG39).
#[derive(Default)]
pub struct StatCache {
    map: std::collections::HashMap<PathBuf, (std::time::Instant, Option<FileType>)>,
    /// How many real stats were made (tests).
    pub stats: u32,
}

pub const STAT_TTL: std::time::Duration = std::time::Duration::from_secs(1);

impl StatCache {
    pub(crate) fn file_type(&mut self, p: &Path, now: std::time::Instant) -> Option<FileType> {
        if let Some((at, v)) = self.map.get(p) {
            if now.saturating_duration_since(*at) < STAT_TTL {
                return *v;
            }
        }
        self.stats += 1;
        let v = file_type(p);
        self.map.insert(p.to_path_buf(), (now, v));
        v
    }

    pub fn is_file(&mut self, p: &Path, now: std::time::Instant) -> bool {
        self.file_type(p, now).is_some_and(|kind| kind.is_file())
    }

    /// Forget every answer (the disk changed and the clock did not move).
    pub fn clear(&mut self) {
        self.map.clear();
    }

    pub fn is_dir(&mut self, p: &Path, now: std::time::Instant) -> bool {
        self.file_type(p, now).is_some_and(|kind| kind.is_dir())
    }
}
