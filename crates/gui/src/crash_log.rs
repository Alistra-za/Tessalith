//! Panic log: `tessalith.exe` has no console (`windows_subsystem = "windows"`), so a panic message would be lost.
use std::io::Write;
use std::path::{Path, PathBuf};

/// One log line per panic: thread, message, location, then the backtrace (all on one line, `\n` escaped).
pub fn format_panic(
    thread: &str,
    message: &str,
    location: &str,
    backtrace: &str,
    time: &str,
) -> String {
    let bt = backtrace.trim_end().replace('\n', "\\n");
    format!("{time} panic in thread '{thread}' at {location}: {message}\nbacktrace: {bt}\n")
}

/// `YYYY-MM-DD` (UTC) for a count of seconds since the Unix epoch.
pub fn date(secs: u64) -> String {
    let (y, m, d) = civil((secs / 86400) as i64);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Civil date `(year, month, day)` from days since 1970-01-01 (H. Hinnant's algorithm).
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// `yyyymmdd-hhmmss` (UTC; std has no local time) for a count of seconds since the Unix epoch.
pub fn stamp(secs: u64) -> String {
    let rem = secs % 86400;
    let (y, m, d) = civil((secs / 86400) as i64);
    format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// `yyyymmddThhmmss` (UTC), the stamp in a rotated recovery's name.
fn backup_stamp(secs: u64) -> String {
    stamp(secs).replace('-', "T")
}

fn now_stamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    stamp(secs)
}

/// `%LOCALAPPDATA%\sdc\logs`, where each run's `crash-<stamp>.log` goes.
fn log_dir() -> Option<PathBuf> {
    Some(
        Path::new(&std::env::var_os("LOCALAPPDATA")?)
            .join("sdc")
            .join("logs"),
    )
}

/// This run's crash log, set by [`install_in`].
static RUN_LOG: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
/// The unsaved documents as `(file, text)`, refreshed each frame; the panic hook writes them out (Note AR).
static RECOVERY: std::sync::Mutex<Vec<(PathBuf, String)>> = std::sync::Mutex::new(Vec::new());

pub fn run_log_path() -> Option<PathBuf> {
    RUN_LOG.get().cloned()
}

fn append(path: &Path, line: &str) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = f.write_all(line.as_bytes());
    }
}

/// Note AR: wgpu reports a lost device to no one (egui-wgpu then panics on the next frame with "Failed to create
/// staging buffer"), so the reason goes to the crash log.
pub fn watch_device(rs: &eframe::egui_wgpu::RenderState, log: Option<PathBuf>) {
    let backend = format!("{:?}", rs.adapter.get_info().backend);
    rs.device.set_device_lost_callback(move |reason, message| {
        DEVICE_LOST.store(true, std::sync::atomic::Ordering::Release);
        let line = format!(
            "{} wgpu device lost ({reason:?}, {backend}): {message}\n",
            now_stamp()
        );
        if let Some(path) = &log {
            append(path, &line);
        }
    });
}

/// Set by the device-lost callback, which wgpu runs inside the present or submit of the frame that lost it.
static DEVICE_LOST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn device_lost() -> bool {
    DEVICE_LOST.load(std::sync::atomic::Ordering::Acquire)
}

/// Note FC4: a process started with `--after-device-loss` is one restart deep; see `should_relaunch`.
static AFTER_LOSS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// Called once from `main`: `after_loss` is true when this process is a restart (`--after-device-loss` was given),
/// and the start time is recorded for the 60 s loop guard.
pub fn mark_started(after_loss: bool) {
    AFTER_LOSS.store(after_loss, std::sync::atomic::Ordering::Release);
    let _ = STARTED.set(std::time::Instant::now());
}

/// `None`: not a restart. `Some(folder)`: a restart after a device loss, with the folder to reopen if one was open
/// (the program name is skipped by the caller).
pub fn after_device_loss_folder(
    args: impl IntoIterator<Item = std::ffi::OsString>,
) -> Option<Option<PathBuf>> {
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        if a == "--after-device-loss" {
            return Some(it.next().map(PathBuf::from));
        }
    }
    None
}

/// Check the same access the planner needs before the folder goes into Recent.
pub fn checked_folder(path: PathBuf) -> Result<PathBuf, String> {
    checked_folder_with(path, |p| std::fs::read_dir(p))
}

fn checked_folder_with<I>(
    path: PathBuf,
    list: impl FnOnce(&Path) -> std::io::Result<I>,
) -> Result<PathBuf, String>
where
    I: Iterator<Item = std::io::Result<std::fs::DirEntry>>,
{
    std::path::absolute(&path)
        .and_then(|absolute| {
            for entry in list(&absolute)? {
                entry?;
            }
            // Windows grants listing entries and reading folder attributes separately.
            std::fs::metadata(&absolute)?;
            Ok(absolute)
        })
        .map_err(|e| format!("Could not open {}. {e}", path.display()))
}

/// The first usable positional folder, or why the first candidate failed.
pub fn folder_arg(
    args: impl IntoIterator<Item = std::ffi::OsString>,
) -> Result<Option<PathBuf>, String> {
    let mut args = args.into_iter();
    let mut first_error = None;
    while let Some(arg) = args.next() {
        if arg == "--after-device-loss" {
            args.next();
        } else if !arg.as_encoded_bytes().starts_with(b"-") {
            match checked_folder(arg.into()) {
                Ok(folder) => return Ok(Some(folder)),
                Err(e) => {
                    first_error.get_or_insert(e);
                }
            }
        }
    }
    first_error.map_or(Ok(None), Err)
}

/// Note FC4 (DN3): the arguments the restarted process gets, so it reopens the folder and FB5's restore runs.
/// The bare flag (no folder open) still marks the restart, so the loop guard holds.
pub fn relaunch_args(folder: Option<&Path>) -> Vec<std::ffi::OsString> {
    let mut args = vec![std::ffi::OsString::from("--after-device-loss")];
    args.extend(folder.map(|f| f.as_os_str().to_owned()));
    args
}

/// Loop guard: a restarted process that loses the device again within 60 s of its start does not restart again.
pub fn should_relaunch(started_with_flag: bool, uptime: std::time::Duration) -> bool {
    !started_with_flag || uptime >= std::time::Duration::from_secs(60)
}

/// Note FC4 (supersedes DN1's exit): called from the frame after a device loss, before egui-wgpu's paint would
/// panic. eframe cannot recreate the device, so the app writes the unsaved documents to their recovery files, runs
/// `on_exit` (the layout save, DN3), starts itself again on the same folder, and exits.
pub fn close_after_device_loss(folder: Option<&Path>, on_exit: impl FnOnce()) -> ! {
    let files = RECOVERY.lock().map(|r| r.clone()).unwrap_or_default();
    // Each text is named where it was kept, which is a fallback name when `.recovery` could not take it.
    let kept: Vec<String> = files
        .iter()
        .filter_map(|(p, text)| write_recovery_one(p, text))
        .map(|(at, _)| at.display().to_string())
        .collect();
    on_exit();
    if let Some(path) = RUN_LOG.get() {
        append(
            path,
            &format!(
                "{} closed after the device loss; recovery files: {kept:?}\n",
                now_stamp()
            ),
        );
    }
    let uptime = STARTED.get().map(|s| s.elapsed()).unwrap_or_default();
    if should_relaunch(
        AFTER_LOSS.load(std::sync::atomic::Ordering::Acquire),
        uptime,
    ) {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(crate::PRODUCT_NAME)
            .set_description(if kept.is_empty() || folder.is_none() {
                "The graphics device was lost. Tessalith restarts."
            } else {
                "The graphics device was lost. Tessalith restarts and brings your unsaved edits back."
            })
            .set_buttons(rfd::MessageButtons::OkCustom("Restart".into()))
            .show();
        let spawned = std::env::current_exe().and_then(|exe| {
            std::process::Command::new(exe)
                .args(relaunch_args(folder))
                .spawn()
        });
        match spawned {
            // The device is gone and eframe cannot recreate it, so this process ends here, after attempting the
            // recovery writes and calling `on_exit`; the replacement it just started takes over.
            #[allow(
                clippy::exit,
                reason = "the device is gone and eframe cannot recreate it; see the comment above"
            )]
            Ok(_) => std::process::exit(0),
            Err(e) => {
                if let Some(path) = RUN_LOG.get() {
                    append(path, &format!("{} restart failed: {e}\n", now_stamp()));
                }
            }
        }
    }
    // A failed spawn, or a second loss within 60 s of a restart: FB5's text, then exit.
    let mut text = "The graphics device was lost (a driver reset, or a fault around alt-tab or screen capture), \
                    so Tessalith has to close."
        .to_string();
    if !kept.is_empty() {
        text += "\n\nUnsaved edits were kept and come back the next time you open the folder.";
    }
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(crate::PRODUCT_NAME)
        .set_description(text)
        .show();
    // The device is gone and eframe cannot recreate it, so the process ends after attempting the recovery writes,
    // calling `on_exit` and showing the message.
    #[allow(
        clippy::exit,
        reason = "the device is gone and eframe cannot recreate it; see the comment above"
    )]
    std::process::exit(1);
}

pub fn set_recovery(files: Vec<(PathBuf, String)>) {
    if let Ok(mut r) = RECOVERY.lock() {
        *r = files;
    }
}

/// `sdc.toml` → `sdc.toml.recovery`, beside it.
pub fn recovery_path(file: &Path) -> PathBuf {
    suffixed(file, ".recovery")
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// `<path><suffix>`, beside it.
fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// The last component of `path` as text, the form the index records.
fn name_of(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// How many numbered names a write tries before it gives up (the panic hook runs it, so every loop is bounded).
const MAX_NAMES: u32 = 1000;

/// Writes each unsaved document to its recovery file; the original is left alone.
pub fn write_recovery(files: &[(PathBuf, String)]) {
    for (path, text) in files {
        write_recovery_one(path, text);
    }
}

/// Note LY: writes `text` as `file`'s recovery and returns the path the text is kept at and its hash, or `None` when
/// it could not be written at all. Nothing is written over or moved onto an existing name, and nothing is removed:
/// 1. the text is published no-clobber at the first free `<file>.recovery.new-<n>` and indexed;
/// 2. a plain file at `<file>.recovery` moves to the first free `<file>.recovery.<yyyymmddThhmmss>-<n>`;
/// 3. the new file moves to `<file>.recovery`.
///
/// A failed step stops the rest, so the text stays where it is. A link or folder at `<file>.recovery` is left alone,
/// so the text stays at its `.new-<n>` name; discovery finds it there.
pub fn write_recovery_one(file: &Path, text: &str) -> Option<(PathBuf, String)> {
    write_recovery_at(file, text, now_secs())
}

/// [`write_recovery_one`] with the clock at `secs`, which stamps a moved recovery's name.
fn write_recovery_at(file: &Path, text: &str, secs: u64) -> Option<(PathBuf, String)> {
    use engine::publish::{publish_new, rename_noclobber, NewFile};
    let sha = engine::publish::sha256_hex(text.as_bytes());
    let rec = recovery_path(file);
    let new = (1..=MAX_NAMES)
        .map(|n| suffixed(&rec, &format!(".new-{n}")))
        .find_map(|p| match publish_new(&p, text.as_bytes()) {
            Ok(NewFile::Created(_)) => Some(Ok(p)),
            Ok(NewFile::Exists) => None,
            Err(e) => Some(Err(e)),
        })?
        .ok()?;
    let kept = Some((new.clone(), sha.clone()));
    let Some(mut index) = Indexed::load(file) else {
        return kept;
    };
    index.set(name_of(&new), sha.clone());
    if !index.save(file) {
        return kept;
    }
    match std::fs::symlink_metadata(&rec) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Ok(m) if m.is_file() => {
            let stamp = backup_stamp(secs);
            let moved = (1..=MAX_NAMES)
                .map(|n| suffixed(&rec, &format!(".{stamp}-{n}")))
                .find_map(|to| match rename_noclobber(&rec, &to) {
                    Ok(true) => Some(Some(to)),
                    Ok(false) => None,
                    Err(_) => Some(None),
                })
                .flatten();
            let Some(to) = moved else {
                return kept;
            };
            index.rename(&name_of(&rec), name_of(&to));
        }
        // A link or folder is the user's, and an entry that cannot be read is not moved blind.
        _ => return kept,
    }
    let at = match rename_noclobber(&new, &rec) {
        Ok(true) => {
            index.rename(&name_of(&new), name_of(&rec));
            rec
        }
        Ok(false) | Err(_) => new,
    };
    index.save(file);
    Some((at, sha))
}

/// `sdc.toml` → `sdc.toml.recovery.index.json`, beside it.
fn index_path(file: &Path) -> PathBuf {
    suffixed(file, ".recovery.index.json")
}

/// Note LY: `<file>.recovery.index.json`, Tessalith's record of the recovery files it wrote for `file` (FS-T2): each
/// one's file name with the SHA-256 of the text written, in the order written. It is the only authority for removing
/// a recovery file; a file it does not name is the user's.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RecoveryIndex {
    pub entries: Vec<(String, String)>,
}

/// The index as read, with the hash of the bytes read, which binds its next write (`publish` replaces only those
/// bytes, and creates it only where nothing is).
struct Indexed {
    index: RecoveryIndex,
    sha256: Option<String>,
    changed: bool,
}

impl Indexed {
    /// `None` when the index cannot be used: a link or folder at its name (never read, never replaced), or a file
    /// that cannot be read or is not an index.
    fn load(file: &Path) -> Option<Indexed> {
        let path = index_path(file);
        match std::fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Some(Indexed {
                    index: RecoveryIndex::default(),
                    sha256: None,
                    changed: false,
                });
            }
            Ok(m) if m.is_file() => {}
            _ => return None,
        }
        let bytes = std::fs::read(&path).ok()?;
        Some(Indexed {
            index: serde_json::from_slice(&bytes).ok()?,
            sha256: Some(engine::publish::sha256_hex(&bytes)),
            changed: false,
        })
    }

    fn set(&mut self, name: String, sha256: String) {
        self.index.entries.retain(|(n, _)| *n != name);
        self.index.entries.push((name, sha256));
        self.changed = true;
    }

    /// The entry named `from` is now named `to`; an older entry named `to` named a file that is no longer there.
    fn rename(&mut self, from: &str, to: String) {
        self.index.entries.retain(|(n, _)| *n != to);
        if let Some(entry) = self.index.entries.iter_mut().find(|(n, _)| n == from) {
            entry.0 = to;
        }
        self.changed = true;
    }

    /// Writes the changes through `publish`, bound to the bytes read; an index left empty is removed with
    /// `remove_if` on those bytes. True when the disk holds this index now.
    fn save(&mut self, file: &Path) -> bool {
        use engine::publish::{publish, remove_if, Claim, Outcome, Removed};
        if !self.changed {
            return true;
        }
        let path = index_path(file);
        let saved = if self.index.entries.is_empty() {
            self.sha256.as_deref().is_none_or(|sha| {
                matches!(
                    remove_if(&path, sha),
                    Ok(Removed::Removed | Removed::Absent)
                )
            })
        } else {
            let Ok(bytes) = serde_json::to_vec_pretty(&self.index) else {
                return false;
            };
            let claim = Claim {
                recorded_sha256: self.sha256.as_deref(),
                ..Claim::default()
            };
            match publish(&path, &bytes, &claim, None) {
                Ok(Outcome::Done { sha256, .. }) => {
                    self.sha256 = Some(sha256);
                    true
                }
                _ => false,
            }
        };
        if saved {
            self.changed = false;
            if self.index.entries.is_empty() {
                self.sha256 = None;
            }
        }
        saved
    }
}

/// Whether `name` is one of Tessalith's recovery names for the document whose recovery is named `rec`: `rec` itself,
/// `rec.new-<digits>`, or `rec.<8 digits>T<6 digits>-<digits>`.
fn is_recovery_name(rec: &str, name: &str) -> bool {
    let digits = |b: &[u8]| !b.is_empty() && b.iter().all(u8::is_ascii_digit);
    let Some(rest) = name.strip_prefix(rec) else {
        return false;
    };
    if rest.is_empty() {
        return true;
    }
    let Some(rest) = rest.strip_prefix('.') else {
        return false;
    };
    if let Some(n) = rest.strip_prefix("new-") {
        return digits(n.as_bytes());
    }
    let b = rest.as_bytes();
    b.len() > 16
        && digits(&b[..8])
        && b[8] == b'T'
        && digits(&b[9..15])
        && b[15] == b'-'
        && digits(&b[16..])
}

/// A recovery file in the index, at one of Tessalith's names, and a plain file now (a link is never one): its path,
/// recorded hash, modification time and place in the index.
struct Candidate {
    path: PathBuf,
    sha256: String,
    modified: Option<std::time::SystemTime>,
    order: usize,
}

fn candidates(file: &Path, index: &RecoveryIndex) -> Vec<Candidate> {
    let rec = name_of(&recovery_path(file));
    let folder = file.parent().unwrap_or(Path::new(""));
    index
        .entries
        .iter()
        .enumerate()
        .filter(|(_, (name, _))| is_recovery_name(&rec, name))
        .filter_map(|(order, (name, sha256))| {
            let path = folder.join(name);
            let m = std::fs::symlink_metadata(&path)
                .ok()
                .filter(|m| m.is_file())?;
            Some(Candidate {
                modified: m.modified().ok(),
                path,
                sha256: sha256.clone(),
                order,
            })
        })
        .collect()
}

/// The recovery files [`recovery_text_held`] found for a document: `text` is read from `chosen`, the newest, and
/// `candidates` are all of them, newest first, each with the hash recorded when it was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryFound {
    pub text: String,
    pub chosen: PathBuf,
    pub candidates: Vec<(PathBuf, String)>,
    file: PathBuf,
}

/// Removes `found`'s candidates with `remove_if` on each one's recorded hash: one whose bytes differ (edited before or
/// after discovery) is kept. Each one handled leaves the index, so a kept file is the user's from then on.
pub fn discard_recovery(found: &RecoveryFound) {
    discard(&found.file, &found.candidates);
}

/// FS-C105: [`discard_recovery`] of `found.chosen` alone, for a newest recovery with nothing to restore. Older
/// backups the user never saw stay, indexed, and may be offered on a later launch.
pub fn discard_chosen(found: &RecoveryFound) {
    let chosen: Vec<(PathBuf, String)> = found
        .candidates
        .iter()
        .filter(|(p, _)| *p == found.chosen)
        .cloned()
        .collect();
    discard(&found.file, &chosen);
}

/// What [`discard_on_save`] removes: every candidate of `file`, whatever its age.
fn saved_candidates(file: &Path) -> Vec<(PathBuf, String)> {
    Indexed::load(file).map_or_else(Vec::new, |i| {
        candidates(file, &i.index)
            .into_iter()
            .map(|c| (c.path, c.sha256))
            .collect()
    })
}

/// A saved document's recovery files are stale: [`discard_recovery`] every candidate, whatever its age.
pub fn discard_on_save(file: &Path) {
    let found = saved_candidates(file);
    if !found.is_empty() {
        discard(file, &found);
    }
}

/// Whether [`discard_on_save`] has anything to remove for `file` (Review lists the document then, FS-C95).
pub fn removed_on_save(file: &Path) -> bool {
    !saved_candidates(file).is_empty()
}

fn discard(file: &Path, found: &[(PathBuf, String)]) {
    let Some(mut index) = Indexed::load(file) else {
        return;
    };
    for (path, sha256) in found {
        // Removed, absent, or kept as the user's (other bytes, or a link): none is offered again. After an error the
        // entry stays, so a later discard tries again.
        if engine::publish::remove_if(path, sha256).is_ok() {
            let name = name_of(path);
            let before = index.index.entries.len();
            // Only the entry discovery saw: a newer write at the same name keeps its own.
            index
                .index
                .entries
                .retain(|(n, s)| !(*n == name && s == sha256));
            index.changed |= index.index.entries.len() != before;
        }
    }
    index.save(file);
}

/// What `file`'s recovery holds (Note FB5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recovery {
    /// None found: no file, or only older ones than the document: leave them alone.
    None,
    /// Nothing to restore (empty, whitespace only, or the same text as the file or the document): discard it alone
    /// ([`discard_chosen`], FS-C105).
    Empty,
    /// Newer than the document (or the document is gone) and different: restore this text.
    Pending(String),
}

impl RecoveryFound {
    /// `Empty` or `Pending` for the chosen text against `file` on disk and `doc_text`, the document as loaded.
    pub fn kind(&self, file: &Path, doc_text: Option<&str>) -> Recovery {
        let on_disk = std::fs::read_to_string(file).ok();
        let norm = lf(&self.text);
        if norm.trim().is_empty()
            || [on_disk.as_deref(), doc_text]
                .into_iter()
                .flatten()
                .any(|t| lf(t) == norm)
        {
            Recovery::Empty
        } else {
            Recovery::Pending(self.text.clone())
        }
    }
}

/// Line endings as `\n`, so a CRLF copy of the same text compares equal.
fn lf(s: &str) -> String {
    s.replace("\r\n", "\n")
}

/// What `file`'s recovery holds. `doc_text` is the document as loaded, if any.
pub fn recovery_text(file: &Path, doc_text: Option<&str>) -> Recovery {
    recovery_text_held(file, false).map_or(Recovery::None, |f| f.kind(file, doc_text))
}

/// Note LY: discovery. `file`'s recovery files that are in its index, at Tessalith's names and newer than the
/// document (or the document is gone), newest first by modification time (the later write first on a tie); `None`
/// when there are none, or none can be read. An unindexed file is the user's and is never offered. `held` skips the
/// age test: the document was read-only while the file waited, and fixing it by hand made it newer than the file.
pub fn recovery_text_held(file: &Path, held: bool) -> Option<RecoveryFound> {
    // shortcut: FS-C106 - a `.recovery` written by a build before the index is unindexed, so it is never offered or
    // removed (the next crash moves it to a stamped name, where it is kept); upgrade by offering an unindexed
    // exact-name `.recovery` read-only, never deleting it.
    let index = Indexed::load(file)?;
    let doc_time = std::fs::metadata(file).and_then(|m| m.modified()).ok();
    let mut found: Vec<Candidate> = candidates(file, &index.index)
        .into_iter()
        .filter(|c| held || doc_time.is_none_or(|d| c.modified.is_some_and(|t| t > d)))
        .collect();
    found.sort_by_key(|c| std::cmp::Reverse((c.modified, c.order)));
    let (chosen, text) = found
        .iter()
        .find_map(|c| Some((c.path.clone(), std::fs::read_to_string(&c.path).ok()?)))?;
    Some(RecoveryFound {
        text,
        chosen,
        candidates: found.into_iter().map(|c| (c.path, c.sha256)).collect(),
        file: file.to_path_buf(),
    })
}

/// The banner line for a read-only document that has crash edits waiting: they are not applied, and come back once
/// the file is fixed and reloaded (Note FB5). It names the file the text was found in. A document that can be edited
/// gets no banner; its edits are restored.
pub fn recovery_note(file: &Path, doc_text: &str, held: bool) -> Option<String> {
    let found = recovery_text_held(file, held)?;
    let Recovery::Pending(_) = found.kind(file, Some(doc_text)) else {
        return None;
    };
    Some(format!(
        "Unsaved edits from a crash are in {}; they come back when {} is fixed and reloaded.",
        name_of(&found.chosen),
        name_of(file)
    ))
}

thread_local! {
    /// The label of the [`catch_expected`] call running on this thread, `None` outside one.
    static EXPECTED: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// The label of the [`catch_expected`] call running on this thread, if any.
fn expected_label() -> Option<&'static str> {
    EXPECTED.try_with(std::cell::Cell::get).ok().flatten()
}

/// `catch_unwind` for a panic the caller handles on purpose (Note JM): the hook logs it as one line under `label`,
/// with no backtrace, and writes no recovery files.
pub fn catch_expected<R>(
    label: &'static str,
    f: impl FnOnce() -> R + std::panic::UnwindSafe,
) -> std::thread::Result<R> {
    let old = EXPECTED.replace(Some(label));
    let result = std::panic::catch_unwind(f);
    EXPECTED.set(old);
    result
}

/// [`install_in`] the `%LOCALAPPDATA%\sdc\logs` folder.
pub fn install() {
    install_in(log_dir());
}

/// Install the hook: append the panic to this run's crash log in `dir`, write the unsaved documents to their
/// recovery files when the panic is on the main thread (a worker's panic is caught and shown, the app lives on), then
/// run the previous hook. A panic inside [`catch_expected`] gets one line and nothing else. Failures to write are
/// ignored (a panic hook cannot report them anywhere).
pub fn install_in(dir: Option<PathBuf>) {
    let log = dir.map(|d| d.join(format!("crash-{}.log", now_stamp())));
    if let Some(path) = &log {
        let _ = RUN_LOG.set(path.clone());
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("(non-string payload)");
        let location = info
            .location()
            .map_or("(unknown)".to_string(), ToString::to_string);
        let thread = std::thread::current();
        if let Some(label) = expected_label() {
            if let Some(path) = &log {
                append(
                    path,
                    &format!(
                        "{} {label} (caught, Note JM) in thread '{}' at {location}: {message}\n",
                        now_stamp(),
                        thread.name().unwrap_or("(unnamed)")
                    ),
                );
            }
            return;
        }
        let line = format_panic(
            thread.name().unwrap_or("(unnamed)"),
            message,
            &location,
            &std::backtrace::Backtrace::force_capture().to_string(),
            &now_stamp(),
        );
        if let Some(path) = &log {
            append(path, &line);
        }
        // try_lock: a panic while the snapshot is being replaced must not deadlock the hook.
        if thread.name() == Some("main") {
            if let Ok(files) = RECOVERY.try_lock() {
                write_recovery(&files);
            }
        }
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_arg_reports_an_error_after_the_first_directory_entry() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("texture.png"), []).unwrap();
        let error = std::io::Error::from(std::io::ErrorKind::ConnectionReset);
        let expected = format!("Could not open {}. {error}", dir.path().display());
        let result = checked_folder_with(dir.path().to_owned(), |path| {
            Ok(std::fs::read_dir(path)?.chain(std::iter::once(Err(error))))
        });
        assert_eq!(result, Err(expected));
    }

    #[test]
    fn folder_arg_takes_the_first_existing_folder() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let file = a.path().join("texture.png");
        std::fs::write(&file, []).unwrap();
        let args = [
            "--verbose".into(),
            file.into_os_string(),
            a.path().as_os_str().to_owned(),
            b.path().as_os_str().to_owned(),
        ];
        assert_eq!(folder_arg(args).unwrap(), Some(a.path().to_path_buf()));
        let missing = a.path().join("missing");
        assert!(folder_arg([missing.into_os_string()]).is_err());
    }

    #[test]
    fn folder_arg_skips_the_after_device_loss_value() {
        let d = tempfile::tempdir().unwrap();
        let args = [
            "--after-device-loss".into(),
            d.path().as_os_str().to_owned(),
        ];
        assert_eq!(
            folder_arg(args).unwrap(),
            None,
            "that folder is reopened by the device-loss path"
        );
    }

    #[test]
    fn the_line_names_thread_location_message_and_one_line_backtrace() {
        let l = format_panic("main", "boom", "a.rs:1:2", "0: f\n1: g\n", "T");
        assert_eq!(
            l,
            "T panic in thread 'main' at a.rs:1:2: boom\nbacktrace: 0: f\\n1: g\n"
        );
    }

    #[test]
    fn date_is_iso() {
        assert_eq!(date(1_762_776_000), "2025-11-10");
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(stamp(1_762_776_000), "20251110-120000");
    }

    #[test]
    fn the_stamp_is_a_utc_date_and_time() {
        assert_eq!(stamp(0), "19700101-000000");
        assert_eq!(stamp(1_760_000_000), "20251009-085320");
        assert_eq!(stamp(951_782_400 + 3661), "20000229-010101");
    }

    fn age(p: &Path, secs: u64) {
        std::fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
            .unwrap();
    }

    /// Note FB5: only a newer, non-empty, different recovery file is restored; an empty or equal one is deleted
    /// (Review Focus 2); an older one is left alone. Each case has its own folder, so earlier texts are not found.
    #[test]
    fn recovery_text_sorts_files_into_pending_empty_and_none() {
        let case = |rec: &str| {
            let d = tempfile::tempdir().unwrap();
            let doc = d.path().join("sdc.toml");
            std::fs::write(&doc, "a = 1\n").unwrap();
            age(&doc, 1_000);
            write_recovery_one(&doc, rec).unwrap();
            (d, doc)
        };
        let d = tempfile::tempdir().unwrap();
        let none = d.path().join("sdc.toml");
        assert_eq!(recovery_text(&none, None), Recovery::None, "no file");
        let (_d, doc) = case("a = 2\n");
        assert_eq!(
            recovery_text(&doc, Some("a = 1\n")),
            Recovery::Pending("a = 2\n".into())
        );
        let (_d, doc) = case(" \r\n\t");
        assert_eq!(recovery_text(&doc, None), Recovery::Empty, "whitespace");
        let (_d, doc) = case("a = 1\r\n");
        assert_eq!(
            recovery_text(&doc, None),
            Recovery::Empty,
            "CRLF copy of the file"
        );
        let (_d, doc) = case("b = 1\r\n");
        assert_eq!(
            recovery_text(&doc, Some("b = 1\n")),
            Recovery::Empty,
            "equal to the document"
        );
        let (_d, doc) = case("a = 2\n");
        age(&recovery_path(&doc), 10);
        assert_eq!(
            recovery_text(&doc, None),
            Recovery::None,
            "older than the file"
        );
        std::fs::remove_file(&doc).unwrap();
        assert_eq!(
            recovery_text(&doc, None),
            Recovery::Pending("a = 2\n".into()),
            "the document is gone"
        );
    }

    #[test]
    fn the_read_only_note_names_both_files() {
        let d = tempfile::tempdir().unwrap();
        let doc = d.path().join("sdc.toml");
        write_recovery_one(&doc, "a = 2\n").unwrap();
        assert_eq!(
            recovery_note(&doc, "", false).as_deref(),
            Some("Unsaved edits from a crash are in sdc.toml.recovery; they come back when sdc.toml is fixed and reloaded.")
        );
    }

    /// Trace-debug 2026-10-16 #47: a second crash keeps the first crash's unrestored `.recovery` beside the new one.
    #[test]
    fn a_second_crash_keeps_the_first_unrestored_recovery() {
        let d = tempfile::tempdir().unwrap();
        let doc = d.path().join("sdc.toml");
        write_recovery(&[(doc.clone(), "A".into())]);
        write_recovery(&[(doc.clone(), "B".into())]);
        assert_eq!(std::fs::read_to_string(recovery_path(&doc)).unwrap(), "B");
        let kept: Vec<String> = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p != &recovery_path(&doc) && p != &index_path(&doc))
            .map(|p| std::fs::read_to_string(p).unwrap())
            .collect();
        assert_eq!(kept, vec!["A".to_string()]);
    }

    // ---- Note LY (Task 18): recoveries are published no-clobber, indexed, and found wherever they landed ----

    /// A fixed clock for the stamped names.
    const T: u64 = 1_764_000_000;

    /// `sdc.toml` in `d`, older than any recovery written after it.
    fn old_doc(d: &Path) -> PathBuf {
        let doc = d.join("sdc.toml");
        std::fs::write(&doc, "a = 1\n").unwrap();
        age(&doc, 1_000);
        doc
    }

    use super::suffixed as sibling;

    /// The rotated recovery's name for the clock `secs` and number `n`.
    fn rotated(doc: &Path, secs: u64, n: u32) -> PathBuf {
        sibling(doc, &format!(".recovery.{}-{n}", backup_stamp(secs)))
    }

    /// The files in `d` that hold exactly `text`.
    fn holding(d: &Path, text: &str) -> Vec<PathBuf> {
        std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_file() && std::fs::read(p).unwrap() == text.as_bytes())
            .collect()
    }

    fn found(doc: &Path) -> Option<RecoveryFound> {
        recovery_text_held(doc, false)
    }

    /// Catches an ignored rename followed by a truncating write: the names the old recovery would move to are taken
    /// by folders, today's stamped name and the new `-1` names alike, for this second and the next.
    #[test]
    fn a_backup_name_that_is_taken_does_not_cost_the_old_recovery() {
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        write_recovery_one(&doc, "old\n").unwrap();
        let now = now_secs();
        for secs in [now, now + 1] {
            std::fs::create_dir(sibling(&doc, &format!(".recovery.{}", stamp(secs)))).unwrap();
            std::fs::create_dir(rotated(&doc, secs, 1)).unwrap();
        }
        let (at, sha) = write_recovery_one(&doc, "new\n").expect("the new text is kept");
        assert_eq!(std::fs::read_to_string(&at).unwrap(), "new\n");
        assert_eq!(sha, engine::publish::sha256_hex(b"new\n"));
        assert_eq!(
            holding(d.path(), "old\n").len(),
            1,
            "the old recovery survives"
        );
    }

    /// Catches an unconditional write onto `.recovery`: a file that appears there after the old one moved away stays,
    /// and the new text stays at its `.recovery.new-1` name.
    #[test]
    fn a_recovery_that_appears_after_rotation_is_not_overwritten() {
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        let rec = recovery_path(&doc);
        write_recovery_one(&doc, "first\n").unwrap();
        let q = rec.clone();
        let hook = engine::publish::on_before_swap(&rec, move || {
            std::fs::write(&q, b"other").unwrap();
        });
        let (at, _) = write_recovery_one(&doc, "new\n").expect("the new text is kept");
        drop(hook);
        assert_eq!(std::fs::read(&rec).unwrap(), b"other");
        assert_eq!(at, sibling(&doc, ".recovery.new-1"));
        assert_eq!(std::fs::read_to_string(&at).unwrap(), "new\n");
        assert_eq!(holding(d.path(), "first\n").len(), 1, "the first survives");
    }

    /// Catches a stamped name per second: the second rotation in one second would replace the first.
    #[test]
    fn three_rotations_in_one_second_keep_all_texts() {
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        for text in ["a\n", "b\n", "c\n"] {
            write_recovery_at(&doc, text, T).unwrap();
        }
        assert_eq!(std::fs::read_to_string(recovery_path(&doc)).unwrap(), "c\n");
        assert_eq!(std::fs::read_to_string(rotated(&doc, T, 1)).unwrap(), "a\n");
        assert_eq!(std::fs::read_to_string(rotated(&doc, T, 2)).unwrap(), "b\n");
    }

    /// Catches a fallback nobody reads back: step 2 fails (the old `.recovery` is held open without delete sharing
    /// when it is moved), so the newer text stays at `.recovery.new-1`, indexed, and discovery chooses it.
    #[cfg(windows)]
    #[test]
    fn discovery_finds_a_recovery_left_at_a_fallback_name() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        let rec = recovery_path(&doc);
        write_recovery_at(&doc, "first\n", T).unwrap();
        age(&rec, 2_000);
        let held = std::sync::Arc::new(std::sync::Mutex::new(None));
        let (h, q) = (held.clone(), rec.clone());
        let hook = engine::publish::on_before_swap(&rotated(&doc, T, 1), move || {
            let f = std::fs::File::options()
                .read(true)
                .share_mode(0)
                .open(&q)
                .unwrap();
            *h.lock().unwrap() = Some(f);
        });
        let (at, _) = write_recovery_at(&doc, "second\n", T).expect("the new text is kept");
        drop(hook);
        drop(held.lock().unwrap().take());
        assert_eq!(at, sibling(&doc, ".recovery.new-1"));
        assert_eq!(std::fs::read_to_string(&rec).unwrap(), "first\n");
        let f = found(&doc).expect("found");
        assert_eq!((f.text.as_str(), &f.chosen), ("second\n", &at));
    }

    /// The file changes between discovery and discard: it is kept, and leaves the index, so it is not offered again.
    #[test]
    fn discard_keeps_a_recovery_changed_since_discovery() {
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        let rec = recovery_path(&doc);
        write_recovery_one(&doc, "crash\n").unwrap();
        let f = found(&doc).expect("found");
        std::fs::write(&rec, "edited\n").unwrap();
        discard_recovery(&f);
        assert_eq!(std::fs::read_to_string(&rec).unwrap(), "edited\n");
        assert_eq!(found(&doc), None, "not offered again");
    }

    /// Review r3 C5. Catches a hash taken at discovery used as authority to delete: the user edits the file at
    /// `.recovery.new-1` while Tessalith is closed (a file of theirs took `.recovery` as it was written), then
    /// discovery offers it with its recorded hash, and discard keeps it.
    #[test]
    fn discard_keeps_a_recovery_edited_before_discovery() {
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        let rec = recovery_path(&doc);
        let q = rec.clone();
        let hook = engine::publish::on_before_swap(&rec, move || {
            std::fs::write(&q, b"theirs\n").unwrap();
        });
        let (at, _) = write_recovery_one(&doc, "crash\n").unwrap();
        drop(hook);
        assert_eq!(at, sibling(&doc, ".recovery.new-1"));
        std::fs::write(&at, "edited\n").unwrap();
        let f = found(&doc).expect("offered once");
        assert_eq!(f.chosen, at);
        assert_eq!(
            f.candidates,
            [(at.clone(), engine::publish::sha256_hex(b"crash\n"))],
            "the recorded hash, not the file's"
        );
        discard_recovery(&f);
        assert_eq!(std::fs::read_to_string(&at).unwrap(), "edited\n");
        assert_eq!(std::fs::read_to_string(&rec).unwrap(), "theirs\n");
        assert_eq!(found(&doc), None, "not offered again");
    }

    /// Review r2 I4. Catches the wildcard, and an exact-format name treated as Tessalith's without a record: newer
    /// user files with the prefix are neither chosen nor removed.
    #[test]
    fn discovery_ignores_a_user_file_with_a_recovery_prefix() {
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        let rec = recovery_path(&doc);
        write_recovery_one(&doc, "crash\n").unwrap();
        age(&rec, 2_000);
        let theirs = [
            (".recovery.notes.txt", "notes\n"),
            (".recovery.old", "old\n"),
            (".recovery.new-7", "seven\n"),
        ];
        for (suffix, text) in theirs {
            std::fs::write(sibling(&doc, suffix), text).unwrap();
        }
        let f = found(&doc).expect("found");
        assert_eq!(f.chosen, rec);
        assert_eq!(
            f.candidates,
            [(rec.clone(), engine::publish::sha256_hex(b"crash\n"))]
        );
        discard_recovery(&f);
        assert!(!rec.exists());
        for (suffix, text) in theirs {
            assert_eq!(
                std::fs::read_to_string(sibling(&doc, suffix)).unwrap(),
                text
            );
        }
    }

    /// Catches an older backup offered on the next launch: discard removes every candidate it showed.
    #[test]
    fn discard_removes_every_candidate_it_showed() {
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        let rec = recovery_path(&doc);
        write_recovery_at(&doc, "first\n", T).unwrap();
        write_recovery_at(&doc, "second\n", T).unwrap();
        let backup = rotated(&doc, T, 1);
        age(&backup, 2_000);
        let f = found(&doc).expect("found");
        assert_eq!(f.chosen, rec);
        assert_eq!(
            f.candidates.iter().map(|(p, _)| p).collect::<Vec<_>>(),
            [&rec, &backup],
            "newest first"
        );
        discard_recovery(&f);
        assert!(!rec.exists() && !backup.exists());
        assert_eq!(found(&doc), None);
    }

    /// `mklink /J link target`; a junction needs no privilege, so a failure fails the test (FS-C87).
    #[cfg(windows)]
    fn junction(link: &Path, target: &Path) {
        let out = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(out.status.success(), "mklink /J: {out:?}");
    }

    /// A link at `.recovery` (FS-C80, FS-C99) is never followed, moved or written through: the text stays at its
    /// `.new-1` name, and a Save removes that file and leaves the link.
    #[cfg(windows)]
    #[test]
    fn a_link_at_the_recovery_name_is_never_rotated_or_written_through() {
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        let rec = recovery_path(&doc);
        let target = d.path().join("elsewhere");
        std::fs::create_dir(&target).unwrap();
        junction(&rec, &target);
        let (at, _) = write_recovery_one(&doc, "crash\n").expect("kept");
        assert_eq!(at, sibling(&doc, ".recovery.new-1"));
        assert!(engine::publish::link_at(&rec).unwrap(), "the link stays");
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0);
        assert_eq!(found(&doc).map(|f| f.chosen), Some(at.clone()));
        assert!(removed_on_save(&doc));
        discard_on_save(&doc);
        assert!(!at.exists());
        assert!(engine::publish::link_at(&rec).unwrap(), "the link stays");
        assert!(!removed_on_save(&doc), "nothing left to remove");
    }

    /// Catches a look through the link: a file symlink at an indexed `.recovery` whose target holds the recorded text
    /// is neither offered nor removed, and Save leaves both the link and its target. Creating a file symlink needs a
    /// privilege, so this skips on os error 1314 only (FS-C52, FS-C87) and runs where links can be made.
    #[test]
    fn a_file_symlink_at_an_indexed_name_is_never_followed() {
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        let rec = recovery_path(&doc);
        write_recovery_one(&doc, "crash\n").unwrap();
        let target = d.path().join("target.txt");
        std::fs::rename(&rec, &target).unwrap();
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(&target, &rec);
        #[cfg(not(windows))]
        let made = std::os::unix::fs::symlink(&target, &rec);
        if let Err(e) = &made {
            if e.raw_os_error() == Some(1314) {
                eprintln!("skipped: creating a file symlink needs a privilege here ({e})");
                return;
            }
        }
        made.unwrap();
        assert_eq!(found(&doc), None);
        assert!(!removed_on_save(&doc));
        discard_on_save(&doc);
        assert!(std::fs::symlink_metadata(&rec)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "crash\n");
    }

    /// Catches a tie broken by name or by the older write: two recoveries with one modification time, and the later
    /// write is chosen.
    #[test]
    fn the_later_write_wins_a_tie_in_modification_time() {
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        let rec = recovery_path(&doc);
        write_recovery_at(&doc, "first\n", T).unwrap();
        write_recovery_at(&doc, "second\n", T).unwrap();
        let backup = rotated(&doc, T, 1);
        age(&rec, 2_000);
        age(&backup, 2_000);
        let f = found(&doc).expect("found");
        assert_eq!((f.text.as_str(), &f.chosen), ("second\n", &rec));
    }

    /// A link put at an indexed name is not a candidate: Save neither offers nor removes it.
    #[cfg(windows)]
    #[test]
    fn a_link_at_an_indexed_name_is_not_a_candidate() {
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        let rec = recovery_path(&doc);
        write_recovery_one(&doc, "crash\n").unwrap();
        std::fs::remove_file(&rec).unwrap();
        let target = d.path().join("elsewhere");
        std::fs::create_dir(&target).unwrap();
        junction(&rec, &target);
        assert_eq!(found(&doc), None);
        assert!(!removed_on_save(&doc));
        discard_on_save(&doc);
        assert!(engine::publish::link_at(&rec).unwrap(), "the link stays");
    }

    /// Note FC4 (DN3): the restarted process reopens the folder that was open.
    #[test]
    fn relaunch_args_names_the_folder() {
        let args = relaunch_args(Some(Path::new("C:\\mods\\x")));
        assert_eq!(
            args,
            vec![
                std::ffi::OsString::from("--after-device-loss"),
                std::ffi::OsString::from("C:\\mods\\x")
            ]
        );
    }

    #[test]
    fn relaunch_args_without_a_folder_still_marks_a_restart() {
        let args = relaunch_args(None);
        assert_eq!(args, vec![std::ffi::OsString::from("--after-device-loss")]);
        // The restarted process knows it is one, so the loop guard holds with no folder open.
        let restarted = after_device_loss_folder(args).is_some();
        assert!(restarted);
        assert!(!should_relaunch(
            restarted,
            std::time::Duration::from_secs(5)
        ));
    }

    #[test]
    fn after_device_loss_folder_round_trips() {
        let p = Path::new("C:\\mods\\x");
        assert_eq!(
            after_device_loss_folder(relaunch_args(Some(p))),
            Some(Some(p.to_path_buf()))
        );
        assert_eq!(after_device_loss_folder(relaunch_args(None)), Some(None));
        assert_eq!(
            after_device_loss_folder(Vec::<std::ffi::OsString>::new()),
            None
        );
    }

    /// Note FC4: a restarted process that loses the device again within 60 s does not restart again.
    #[test]
    fn no_second_relaunch_within_60s() {
        use std::time::Duration;
        assert!(should_relaunch(false, Duration::from_secs(1)));
        assert!(should_relaunch(false, Duration::from_secs(600)));
        assert!(!should_relaunch(true, Duration::from_secs(59)));
        assert!(should_relaunch(true, Duration::from_secs(60)));
    }
}
