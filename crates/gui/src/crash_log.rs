//! Panic log: `tessalith.exe` has no console (`windows_subsystem = "windows"`), so a panic message would be lost.
use engine::publish::{entry_identity, EntryId};
use std::collections::BTreeMap;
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
pub fn close_after_device_loss(
    folder: Option<&Path>,
    on_exit: impl FnOnce() -> Option<String>,
) -> ! {
    let files = RECOVERY.lock().map(|r| r.clone()).unwrap_or_default();
    // Each text is named where it was kept, which is a fallback name when `.recovery` could not take it.
    let (kept, notes) = write_all(&files);
    for note in notes {
        log_line(&note);
    }
    let kept: Vec<String> = kept.iter().map(|at| at.display().to_string()).collect();
    let cut = on_exit().map_or_else(String::new, |said| format!("\n\n{said}"));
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
            .set_description(format!(
                "{}{cut}",
                if kept.is_empty() || folder.is_none() {
                    "The graphics device was lost. Tessalith restarts."
                } else {
                    "The graphics device was lost. Tessalith restarts and brings your unsaved edits back."
                }
            ))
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
    text += &cut;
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

/// What is said about a job a lost device ends the app under (Note SH7), by `[export, Pack, Archives]`.
const CUT: [&str; 3] = [
    "The graphics device was lost during an export, which may have been interrupted: check its output.",
    "The graphics device was lost during Pack, which may have been interrupted: check its output.",
    "The graphics device was lost during an Archives job, which may have been interrupted: check its output.",
];

/// A line for each of the `running` jobs.
pub fn cut_note(running: [bool; 3]) -> Option<String> {
    let said: Vec<&str> = running
        .into_iter()
        .zip(CUT)
        .filter_map(|(running, said)| running.then_some(said))
        .collect();
    (!said.is_empty()).then(|| said.join("\n"))
}

fn cut_mark(folder: &Path) -> PathBuf {
    suffixed(&recovery_path(&folder.join("sdc.toml")), ".cut")
}

/// The note a mark of ours holds, and its hash. A file of another program at the name is none.
fn read_cut(mark: &Path) -> Option<(String, String)> {
    let text = String::from_utf8(std::fs::read(mark).ok()?).ok()?;
    // The whole text, byte for byte: an edited mark is no longer Tessalith's.
    let ours = (1..8).any(|jobs: u8| {
        let running = [0, 1, 2].map(|job| jobs & (1 << job) != 0);
        cut_note(running).as_deref() == Some(&*text)
    });
    ours.then(|| {
        let sha256 = engine::publish::sha256_hex(text.as_bytes());
        (text, sha256)
    })
}

/// Leaves `said` ([`cut_note`]) in the project `folder` for its next open, over an older mark of ours.
pub fn mark_cut(folder: &Path, said: &str) {
    let mark = cut_mark(folder);
    if let Some((_, sha256)) = read_cut(&mark) {
        let _ = engine::publish::remove_if(&mark, &sha256);
    }
    if let Err(e) = engine::publish::publish_new(&mark, said.as_bytes()) {
        log_line(&e.to_string());
    }
}

/// What the mark in `folder` says, removing it. One that can't be removed says it again at the next open.
pub fn take_cut(folder: &Path) -> Option<String> {
    let mark = cut_mark(folder);
    let (said, sha256) = read_cut(&mark)?;
    let _ = engine::publish::remove_if(&mark, &sha256);
    Some(said)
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

/// One line in this run's crash log, when there is one (`install_in` sets it).
fn log_line(line: &str) {
    if let Some(path) = RUN_LOG.get() {
        append(path, &format!("{} {line}\n", now_stamp()));
    }
}

/// The line for unsaved edits that could not be written anywhere (FS-C112).
fn unwritten(file: &Path) -> String {
    format!(
        "the unsaved edits of {} could not be written to a recovery file",
        file.display()
    )
}

/// Writes each unsaved document to its recovery file; the original is left alone. A text not written at all, and
/// anything else that went wrong, goes to this run's crash log (FS-C108, FS-C112).
pub fn write_recovery(files: &[(PathBuf, String)]) {
    for note in write_all(files).1 {
        log_line(&note);
    }
}

/// [`write_recovery`]'s writes; returns where each text was kept, and what went wrong, for the log. Two texts written
/// here are each other's partner: a load restores both or neither (Note SY2).
fn write_all(files: &[(PathBuf, String)]) -> (Vec<PathBuf>, Vec<String>) {
    let mut paths = vec![];
    let mut notes = vec![];
    let sha = |i: usize| engine::publish::sha256_hex(files[i].1.as_bytes());
    for (i, (path, text)) in files.iter().enumerate() {
        let partner = (files.len() == 2).then(|| sha(1 - i));
        let (kept, more) = write_recovery_at(path, text, partner, now_secs());
        notes.extend(more);
        match kept {
            // `try_lock`: the panic hook calls this.
            Some((at, sha256)) => {
                paths.push(at.clone());
                if let Ok(mut written) = WRITTEN.try_lock() {
                    written.push((path.clone(), at, sha256));
                }
            }
            None => notes.push(unwritten(path)),
        }
    }
    // Only now does a text that stood alone depend on the other.
    if files.len() == 2 && paths.len() == 2 {
        for (i, (path, _)) in files.iter().enumerate() {
            if let Some(mut index) = Indexed::load(path) {
                index.record(Op::Partner(sha(i), sha(1 - i)));
                notes.extend(index.save(path));
            }
        }
    }
    (paths, notes)
}

/// Note LY: writes `text` as `file`'s recovery and returns the path the text is kept at and its hash, or `None` when
/// it could not be written at all; what went wrong goes to this run's crash log. Nothing is written over or moved
/// onto an existing name, and nothing is removed:
/// 1. the text's hash is recorded in the index, then the text is published no-clobber at the first free
///    `<file>.recovery.new-<n>`;
/// 2. a plain file at `<file>.recovery` moves to the first free `<file>.recovery.<yyyymmddThhmmss>-<n>`;
/// 3. the new file moves to `<file>.recovery`, and the index learns the new names.
///
/// A failed step stops the rest, so the text stays where it is. A link or folder at `<file>.recovery` is left alone,
/// so the text stays at its `.new-<n>` name. Discovery finds a recorded text at any of Tessalith's names, so a crash
/// between a move and the index update loses nothing (FS-C108).
pub fn write_recovery_one(file: &Path, text: &str) -> Option<(PathBuf, String)> {
    let (kept, notes) = write_recovery_at(file, text, None, now_secs());
    for note in &notes {
        log_line(note);
    }
    if kept.is_none() {
        log_line(&unwritten(file));
    }
    kept
}

/// [`write_recovery_one`] with the clock at `secs`, which stamps a moved recovery's name; returns the notes instead of
/// logging them.
fn write_recovery_at(
    file: &Path,
    text: &str,
    partner: Option<String>,
    secs: u64,
) -> (Option<(PathBuf, String)>, Vec<String>) {
    use engine::publish::{publish_new, rename_noclobber, NewFile};
    let sha = engine::publish::sha256_hex(text.as_bytes());
    let rec = recovery_path(file);
    let mut notes = vec![];
    let mut index = Indexed::load(file);
    if index.is_none() {
        notes.push(format!(
            "{} cannot be used, so this recovery is not recorded",
            index_path(file).display()
        ));
    }
    let save = |index: &mut Option<Indexed>, notes: &mut Vec<String>| {
        notes.extend(index.as_mut().and_then(|i| i.save(file)));
    };
    // Note SY2: what the index said of this text before holds until the new write is there. A new text is bound to
    // its partner before it is published, so a stop between the two writes leaves no half that looks written alone.
    let (mut new_text, mut bound) = (false, false);
    if let Some(i) = index.as_mut() {
        new_text = !i.index.entries.iter().any(|(_, s)| *s == sha);
        bound = i.index.together.iter().any(|(s, _)| *s == sha);
        if let Some(p) = partner.clone().filter(|_| new_text || bound) {
            i.record(Op::Partner(sha.clone(), p));
        }
    }
    // 1. FS-C108: recorded first, so a crash after the publish leaves the text recorded. FS-C112: no cap on the
    // names tried but the counter's.
    let mut recorded = false;
    let mut n: u32 = 0;
    let new = loop {
        let Some(next) = n.checked_add(1) else {
            return (None, notes);
        };
        n = next;
        let p = suffixed(&rec, &format!(".new-{n}"));
        match std::fs::symlink_metadata(&p) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Ok(_) => continue,
            Err(e) => {
                notes.push(format!("{}: {e}", p.display()));
                return (None, notes);
            }
        }
        if let Some(i) = index.as_mut() {
            i.record(Op::Name(sha.clone(), name_of(&p)));
        }
        if !recorded {
            save(&mut index, &mut notes);
            recorded = true;
        }
        match publish_new(&p, text.as_bytes()) {
            Ok(NewFile::Created(_)) => break p,
            Ok(NewFile::Exists) => {}
            Err(e) => {
                notes.push(e.to_string());
                return (None, notes);
            }
        }
    };
    // 2. Only a plain file moves; a link or folder there is the user's, and an entry that cannot be read is not
    // moved blind.
    let moved = match std::fs::symlink_metadata(&rec) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        Ok(m) if m.is_file() => {
            // The hash names the old text's record, which follows it; an unrecorded file has none.
            let old = std::fs::read(&rec)
                .ok()
                .map(|b| engine::publish::sha256_hex(&b));
            let stamp = backup_stamp(secs);
            let mut m: u32 = 0;
            loop {
                let Some(next) = m.checked_add(1) else {
                    break false;
                };
                m = next;
                let to = suffixed(&rec, &format!(".{stamp}-{m}"));
                match rename_noclobber(&rec, &to) {
                    Ok(true) => {
                        if let (Some(i), Some(old)) = (index.as_mut(), &old) {
                            i.record(Op::Rename(old.clone(), name_of(&to)));
                        }
                        break true;
                    }
                    Ok(false) => {}
                    Err(_) => break false,
                }
            }
        }
        _ => false,
    };
    // 3. shortcut: FS-C110 (FS-C80) - `.new-<n>` was published as a plain file; one swapped for a link before this
    // move is moved as it is. Upgrade by renaming through a handle checked as a plain file, as `publish` does.
    let at = match moved.then(|| rename_noclobber(&new, &rec)) {
        Some(Ok(true)) => {
            if let Some(i) = index.as_mut() {
                i.record(Op::Rename(sha.clone(), name_of(&rec)));
            }
            rec
        }
        _ => new,
    };
    // Written alone this time, and it was bound to a partner: now it may come back alone too.
    if let Some(i) = index
        .as_mut()
        .filter(|_| partner.is_none() && bound && !new_text)
    {
        i.record(Op::Partner(sha.clone(), String::new()));
    }
    save(&mut index, &mut notes);
    (Some((at, sha)), notes)
}

/// `sdc.toml` → `sdc.toml.recovery.index.json`, beside it.
fn index_path(file: &Path) -> PathBuf {
    suffixed(file, ".recovery.index.json")
}

/// Note LY: `<file>.recovery.index.json`, Tessalith's record of the recovery texts it wrote for `file` (FS-T2): the
/// SHA-256 of each text with the name it was last known at, in the order written. It is the only authority for
/// removing a recovery file: a file at one of Tessalith's names whose bytes match a record is Tessalith's, wherever
/// it moved (FS-C108); any other file is the user's.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RecoveryIndex {
    pub entries: Vec<(String, String)>,
    /// Note SY2: a text's SHA-256 with that of an other document's text written with it, one row for each; an empty
    /// second hash says it was also written alone. A text not listed was written alone, as every text of an index
    /// without this field was.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub together: Vec<(String, String)>,
}

/// One change to the index, kept so it can be applied again to a fresh read (FS-C109).
#[derive(Debug, Clone)]
enum Op {
    /// Record a text's hash under a name; a record of that hash takes the name.
    Name(String, String),
    /// A recorded text moved to a name; nothing happens when it is not recorded.
    Rename(String, String),
    /// A text's record leaves the index.
    Drop(String),
    /// A text was written with this partner too.
    Partner(String, String),
}

impl Op {
    fn apply(&self, index: &mut RecoveryIndex) {
        let RecoveryIndex { entries, together } = index;
        match self {
            Op::Name(sha, name) | Op::Rename(sha, name) => {
                match entries.iter().position(|(_, s)| s == sha) {
                    Some(i) => entries[i].0.clone_from(name),
                    None if matches!(self, Op::Name(..)) => {
                        entries.push((name.clone(), sha.clone()));
                    }
                    None => {}
                }
            }
            Op::Drop(sha) => {
                entries.retain(|(_, s)| s != sha);
                together.retain(|(s, _)| s != sha);
            }
            Op::Partner(sha, partner) => {
                let row = (sha.clone(), partner.clone());
                if !together.contains(&row) {
                    together.push(row);
                }
            }
        }
    }
}

/// The index as read, with the hash of the bytes read, which binds its next write: `publish` replaces only those
/// bytes, and creates the file only where none was read (FS-C109). `ops` are this writer's changes; `saved` counts
/// those on disk.
struct Indexed {
    index: RecoveryIndex,
    sha256: Option<String>,
    ops: Vec<Op>,
    saved: usize,
}

/// Why [`Indexed::write`] wrote nothing. `left`: `text` can name a file it left, so it is told also when a retry works.
struct Refused {
    text: String,
    left: bool,
}

/// Why [`Indexed::open`] gave no index.
enum Unusable {
    /// A link or folder at its name: never read and never replaced, so it records nothing a load missed.
    NotPlain,
    /// A plain file that cannot be read or is not an index, or a look at its name that failed other than with "not
    /// found": it may record recoveries.
    Unread,
}

impl Indexed {
    /// `None` when the index cannot be used ([`Self::open`]).
    fn load(file: &Path) -> Option<Indexed> {
        Self::open(file).ok()
    }

    /// The index, or why it cannot be used: a link or folder at its name (never read, never replaced), or a file
    /// that cannot be read or is not an index.
    fn open(file: &Path) -> Result<Indexed, Unusable> {
        let path = index_path(file);
        let empty = |sha256| Indexed {
            index: RecoveryIndex::default(),
            sha256,
            ops: vec![],
            saved: 0,
        };
        match std::fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(empty(None)),
            Ok(m) if m.is_file() => {}
            Ok(_) => return Err(Unusable::NotPlain),
            Err(_) => return Err(Unusable::Unread),
        }
        // shortcut: FS-C110 (FS-C80) - a link put at the index between the check above and this read is read through;
        // upgrade by reading through a handle opened on the entry itself, as `publish` does.
        let bytes = std::fs::read(&path).map_err(|_| Unusable::Unread)?;
        Ok(Indexed {
            index: serde_json::from_slice(&bytes).map_err(|_| Unusable::Unread)?,
            ..empty(Some(engine::publish::sha256_hex(&bytes)))
        })
    }

    fn record(&mut self, op: Op) {
        op.apply(&mut self.index);
        self.ops.push(op);
    }

    /// Writes the changes not yet on disk. Refused (another writer changed or removed the index since it was read),
    /// it reads the index again, applies every change of this writer to that, and tries once more (FS-C109). The note
    /// says why it is not written, and names every file a try left (FS-C111).
    fn save(&mut self, file: &Path) -> Option<String> {
        if self.saved == self.ops.len() {
            return None;
        }
        let mut note = None;
        if let Err(first) = self.write(file) {
            let not_updated = |e: &str| Some(format!("the recovery index was not updated: {e}"));
            let Some(mut fresh) = Indexed::load(file) else {
                return not_updated(&first.text);
            };
            for op in &self.ops {
                op.apply(&mut fresh.index);
            }
            if let Err(second) = fresh.write(file) {
                return not_updated(&if first.left {
                    format!("{}; {}", first.text, second.text)
                } else {
                    second.text
                });
            }
            self.index = fresh.index;
            self.sha256 = fresh.sha256;
            note = first.left.then(|| {
                format!(
                    "the recovery index was updated on the second try; the first: {}",
                    first.text
                )
            });
        }
        self.saved = self.ops.len();
        note
    }

    /// Publishes the entries over the bytes read, or removes the index with `remove_if` on them once it is empty.
    fn write(&mut self, file: &Path) -> Result<(), Refused> {
        use engine::publish::{publish, remove_if, Claim, Observation, Outcome, Removed};
        // The engine words a file it left into the error's text.
        let failed = |e: std::io::Error| Refused {
            text: e.to_string(),
            left: true,
        };
        let path = index_path(file);
        if self.index.entries.is_empty() {
            let Some(sha) = self.sha256.clone() else {
                return Ok(());
            };
            return match remove_if(&path, &sha) {
                Ok(Removed::Removed | Removed::Absent) => {
                    self.sha256 = None;
                    Ok(())
                }
                Ok(kept) => Err(Refused {
                    text: format!(
                        "{}: changed since Tessalith read it{}",
                        path.display(),
                        kept.retained().map_or_else(String::new, |p| format!(
                            "; it is kept as {}",
                            p.display()
                        ))
                    ),
                    left: kept.retained().is_some(),
                }),
                Err(e) => Err(failed(e)),
            };
        }
        let bytes = serde_json::to_vec_pretty(&self.index).map_err(|e| failed(e.into()))?;
        let sha = engine::publish::sha256_hex(&bytes);
        if self.sha256.as_deref() == Some(sha.as_str()) {
            return Ok(());
        }
        let first = match &self.sha256 {
            Some(read) => Observation::Present {
                sha256: read.clone(),
            },
            None => Observation::Absent,
        };
        let claim = Claim {
            recorded_sha256: self.sha256.as_deref(),
            ..Claim::default()
        };
        match publish(&path, &bytes, &claim, Some(first)) {
            Ok(Outcome::Done { sha256, .. }) => {
                self.sha256 = Some(sha256);
                Ok(())
            }
            Ok(Outcome::NotWritten(nw)) => Err(Refused {
                text: nw.to_string(),
                left: nw.staged_left.is_some(),
            }),
            Err(e) => Err(failed(e)),
        }
    }
}

fn digits(b: &[u8]) -> bool {
    !b.is_empty() && b.iter().all(u8::is_ascii_digit)
}

/// Whether `name` is one of Tessalith's recovery names for the document whose recovery is named `rec`: `rec` itself,
/// `rec.new-<digits>`, or `rec.<8 digits>T<6 digits>-<digits>`.
fn is_recovery_name(rec: &str, name: &str) -> bool {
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
    is_dated(rest)
}

fn is_dated(rest: &str) -> bool {
    let b = rest.as_bytes();
    b.len() > 16
        && digits(&b[..8])
        && b[8] == b'T'
        && digits(&b[9..15])
        && b[15] == b'-'
        && digits(&b[16..])
}

/// A plain file (a link is never one) at one of Tessalith's recovery names whose bytes match a record: its path,
/// hash, bytes, modification time and its record's place in the index.
struct Candidate {
    path: PathBuf,
    sha256: String,
    bytes: Vec<u8>,
    modified: Option<std::time::SystemTime>,
    order: usize,
}

/// What a scan saw of one entry without reading it: whether it is a plain file (a link never is), and when it was
/// last modified.
struct Look {
    is_file: bool,
    modified: Option<std::time::SystemTime>,
}

/// The folder `file`'s recoveries are listed in (`.` for a bare name).
fn folder_of(file: &Path) -> &Path {
    file.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

/// FS-C108: every recorded text found at any of Tessalith's names beside `file`, whatever name its record gives, and
/// the paths [`scan`] could not read.
fn candidates(file: &Path, index: &RecoveryIndex) -> (Vec<Candidate>, Vec<PathBuf>) {
    let rec = name_of(&recovery_path(file));
    let folder = folder_of(file);
    let Ok(listed) = std::fs::read_dir(folder) else {
        return (vec![], vec![folder.to_path_buf()]);
    };
    scan(
        folder,
        &rec,
        index,
        listed.map(|e| e.map(|e| e.file_name())),
        |p| {
            std::fs::symlink_metadata(p).map(|m| Look {
                is_file: m.is_file(),
                modified: m.modified().ok(),
            })
        },
        // shortcut: FS-C110 (FS-C80) - a link put here between the look and this read is read through; upgrade by
        // reading through a handle opened on the entry itself, as `publish` does.
        |p| std::fs::read(p),
    )
}

/// [`candidates`] over `entries` (the names listed in `folder`), with `look` and `read` standing in for the file
/// system.
fn scan(
    folder: &Path,
    rec: &str,
    index: &RecoveryIndex,
    entries: impl Iterator<Item = std::io::Result<std::ffi::OsString>>,
    look: impl Fn(&Path) -> std::io::Result<Look>,
    read: impl Fn(&Path) -> std::io::Result<Vec<u8>>,
) -> (Vec<Candidate>, Vec<PathBuf>) {
    // "Not found" means the entry left after the listing, so there is nothing to keep.
    let missed = |e: std::io::Error| e.kind() != std::io::ErrorKind::NotFound;
    let mut found = vec![];
    let mut unread: Vec<PathBuf> = vec![];
    for entry in entries {
        let Ok(name) = entry else {
            if !unread.iter().any(|p| p == folder) {
                unread.push(folder.to_path_buf());
            }
            continue;
        };
        let Ok(name) = name.into_string() else {
            continue;
        };
        if !is_recovery_name(rec, &name) {
            continue;
        }
        let path = folder.join(&name);
        let m = match look(&path) {
            Ok(m) if m.is_file => m,
            Ok(_) => continue,
            Err(e) => {
                if missed(e) {
                    unread.push(path);
                }
                continue;
            }
        };
        let bytes = match read(&path) {
            Ok(b) => b,
            Err(e) => {
                if missed(e) {
                    unread.push(path);
                }
                continue;
            }
        };
        let sha256 = engine::publish::sha256_hex(&bytes);
        let Some(order) = index.entries.iter().position(|(_, s)| *s == sha256) else {
            continue;
        };
        found.push(Candidate {
            path,
            sha256,
            bytes,
            modified: m.modified,
            order,
        });
    }
    (found, unread)
}

/// The recovery files [`recovery_text_held`] found for a document: `text` is read from `chosen`, the newest, and
/// `candidates` are all of them, newest first, each with the hash its record holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryFound {
    pub text: String,
    pub chosen: PathBuf,
    pub candidates: Vec<(PathBuf, String)>,
    /// Note SY2: the partners of `chosen`'s text, from the index that chose it.
    pub partners: Vec<String>,
    file: PathBuf,
}

/// Removes `found`'s candidates with `remove_if` on each one's recorded hash, while the index still records it
/// (FS-C107): one whose bytes differ (edited after discovery) is kept, and its record leaves the index, so it is the
/// user's from then on. Returns what the user must be told: a file kept under another name, an index not updated.
pub fn discard_recovery(found: &RecoveryFound) -> Vec<String> {
    discard(&found.file, &found.candidates)
}

/// Takes the record `sha256` of a recovery of `file` out of the index, for a text that can't be restored (Note RS3): the
/// recovery is the user's from then on, so no Save of this session or a later one removes it. False when the index could
/// not be written. `notes` gets what the user must be told, as [`discard_recovery`] returns it.
pub fn release(file: &Path, sha256: &str, notes: &mut Vec<String>) -> bool {
    let Some(mut index) = Indexed::load(file) else {
        return false;
    };
    index.record(Op::Drop(sha256.to_string()));
    notes.extend(index.save(file));
    // A note can come with a success too.
    index.saved == index.ops.len()
}

/// Why a load restores neither of two recoveries written together (Note SY2).
pub enum Apart {
    /// The other document is read-only: they come back once it is fixed and reloaded.
    ReadOnly,
    /// A recovery of the other document could not be read.
    Unread,
    Older,
    Newer,
    Unrestorable,
    Missing,
}

/// The Messages warning for the recovery `kept` of the document `file`, not restored because of its partner: the
/// recovery of `other`, at `partner` when it was found. As in [`unread_note`], no `:` before the name.
pub fn apart_note(
    file: &Path,
    kept: &Path,
    other: &Path,
    partner: Option<&Path>,
    why: &Apart,
) -> String {
    let (a, doc, b) = (name_of(kept), name_of(file), name_of(other));
    let p = partner.map(name_of);
    let start = match &p {
        Some(p) => {
            format!("{a} and {p} hold unsaved edits of {doc} and {b} that were written together.")
        }
        None => format!(
            "{a} holds unsaved edits of {doc} that were written together with edits of {b}."
        ),
    };
    let files = if p.is_some() { "the files" } else { "the file" };
    let edits = p.unwrap_or_else(|| format!("the recovery of {b}"));
    let why = match why {
        Apart::ReadOnly => {
            return format!(
                "{start} Neither is restored, because {b} is read-only. Tessalith keeps {files}, and the edits come \
                 back once {b} is fixed and reloaded. Don't save before that."
            )
        }
        Apart::Unread => {
            return format!(
                "{start} Neither is restored, because {edits} could not be read. Tessalith keeps {files}. To get the \
                 edits back, close the program that has it open and open the folder again before you save."
            )
        }
        Apart::Older => format!("{edits} is older than {b}"),
        Apart::Newer => format!("{b} has newer unsaved edits"),
        Apart::Unrestorable => format!("{edits} can't be restored"),
        Apart::Missing => format!("the edits of {b} are missing"),
    };
    format!(
        "{start} Neither is restored, because {why}. Tessalith keeps {files}: copy what you need by hand."
    )
}

/// Note SH3: after a load, which removes a recovery here and nowhere else. `offered` is the recovery restored into the
/// editor; those of the hashes `waits` are left alone (Note SY1). Each other recorded one is removed when its text is
/// the document's, or holds `nothing` to restore beside it, or is the offered one's while that is still at its path;
/// otherwise it is named. A displaced edit can still be offered on a later open (TR5).
pub fn set_aside(
    file: &Path,
    offered: Option<(&Path, &str)>,
    waits: &[String],
    seen: &[Seen],
    nothing: &dyn Fn(&str) -> bool,
    notes: &mut Vec<String>,
) -> Vec<PathBuf> {
    use engine::publish::Removed;
    let Some(mut index) = Indexed::load(file) else {
        return vec![];
    };
    // Most projects have never crashed: their documents are not read for this.
    if index.index.entries.is_empty() {
        return vec![];
    }
    let read = std::fs::read_to_string(file).ok();
    // A recovery holds the editor's text, which the file may spell with other line ends, a byte order mark or no last
    // line end. From the same read, and only for a candidate that needs it.
    let text = std::cell::OnceCell::new();
    let editor = || {
        let parse = || {
            let doc = read.as_deref()?;
            Some(doc.parse::<toml_edit::DocumentMut>().ok()?.to_string())
        };
        text.get_or_init(parse).as_deref()
    };
    let mut kept = vec![];
    for c in candidates(file, &index.index).0 {
        if offered.is_some_and(|(p, _)| *p == c.path)
            || waits.contains(&c.sha256)
            // One this load's discovery did not see is not this load's to judge (Note SY1).
            || !seen.iter().any(|s| s.sha256 == c.sha256)
            || written_here(file, &c.path, &c.sha256)
        {
            continue;
        }
        // The record is the text's, so one the offered file shares stays.
        let shared = offered.is_some_and(|(_, s)| s == c.sha256);
        // Another window may have rotated the offered file away since: then this is the copy to keep.
        let copy = shared && offered.is_some_and(|(p, s)| holds(p, s));
        if !copy
            && !std::str::from_utf8(&c.bytes)
                .is_ok_and(|t| holds_text(t, read.as_deref(), editor()) || nothing(t))
        {
            if !seen.iter().any(|s| s.eligible && s.sha256 == c.sha256) {
                index.record(Op::Drop(c.sha256));
            }
            kept.push(c.path);
            continue;
        }
        match engine::publish::remove_if(&c.path, &c.sha256) {
            Ok(Removed::Removed | Removed::Absent) => {}
            Ok(Removed::Different) => kept.push(c.path),
            Ok(Removed::KeptAs(at)) => kept.push(at),
            Ok(Removed::Unreadable { .. }) | Err(_) => continue,
        }
        if !shared {
            index.record(Op::Drop(c.sha256));
        }
    }
    notes.extend(index.save(file));
    kept
}
/// The recoveries this process wrote and may live on after (the panic hook's), as `(document, path, sha256)`.
static WRITTEN: std::sync::Mutex<Vec<(PathBuf, PathBuf, String)>> =
    std::sync::Mutex::new(Vec::new());

fn written_here(file: &Path, at: &Path, sha256: &str) -> bool {
    WRITTEN.lock().is_ok_and(|w| {
        w.iter()
            .any(|(f, p, s)| f == file && p == at && s == sha256)
    })
}

/// Ends the right to remove what this process wrote for `file`: its window has read the document again.
pub fn forget_written(file: &Path) {
    if let Ok(mut written) = WRITTEN.lock() {
        written.retain(|(f, _, _)| f != file);
    }
}

/// Whether `at` still holds the recovery text of this hash. The right to remove it ends when it does not: a file
/// there later is another recovery, also with the same text.
pub fn holds(at: &Path, sha256: &str) -> bool {
    check_text(at, sha256).unwrap_or(false)
}

pub(crate) fn check_text(at: &Path, sha256: &str) -> std::io::Result<bool> {
    Ok(std::fs::symlink_metadata(at)?.is_file()
        && engine::publish::sha256_hex(&std::fs::read(at)?) == sha256)
}

/// A lock can outlast a rotation. Even the same text back at the plain name can be another window's file.
pub type Offered = BTreeMap<(PathBuf, String), Option<EntryId>>;

#[derive(PartialEq, Eq)]
enum Offer {
    Same,
    NoFullId,
    Other,
}

fn offer(offered: &Offered, pair: &(PathBuf, String)) -> Offer {
    match offered.get(pair) {
        Some(id) if id.is_none_or(|id| !id.is_full()) => Offer::NoFullId,
        Some(Some(id)) if entry_identity(&pair.0).is_ok_and(|now| now == *id) => Offer::Same,
        _ => Offer::Other,
    }
}

#[derive(Default)]
struct SavedCandidates {
    remove: Vec<(PathBuf, String)>,
    rotated: Option<(PathBuf, String)>,
    retry: Option<String>,
}

/// Only an exact offer or a write here grants removal (SH3). A later crash rotates
/// the plain name to a dated one. The record follows the hash, the right to delete does not.
fn saved_candidates(file: &Path, offered: &Offered, retry: Option<&String>) -> SavedCandidates {
    let rec = recovery_path(file);
    let hash = retry.or_else(|| offered.keys().find(|(p, _)| *p == rec).map(|(_, sha)| sha));
    let mut saved = SavedCandidates::default();
    let Some(index) = Indexed::load(file) else {
        saved.retry = hash.cloned();
        return saved;
    };
    let (all, unread) = candidates(file, &index.index);
    // The record is shared by hash. A later crash at the plain name may need it too.
    let moved = hash.filter(|sha| !all.iter().any(|c| c.path == rec && &c.sha256 == *sha));
    if !unread.is_empty() {
        saved.retry = moved.cloned();
    }
    let moved =
        moved.filter(|_| !unread.contains(&rec) && !unread.iter().any(|p| p == folder_of(file)));
    for c in all {
        let pair = (c.path, c.sha256);
        if offer(offered, &pair) == Offer::Same || written_here(file, &pair.0, &pair.1) {
            saved.remove.push(pair);
        } else if moved == Some(&pair.1)
            && pair
                .0
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(is_dated)
        {
            saved.rotated = Some(pair);
        }
    }
    saved
}

/// A saved document's recovery files that the user has seen are stale: [`discard_recovery`] each.
pub fn discard_on_save(
    file: &Path,
    offered: &Offered,
    retry: Option<&String>,
) -> (Vec<String>, Option<String>) {
    let mut found = saved_candidates(file, offered, retry);
    let mut notes = vec![];
    if let Some((path, sha)) = found.rotated {
        if release(file, &sha, &mut notes) {
            found.retry = None;
            notes.push(format!(
                "The restored edits moved to {}. Tessalith kept that file.",
                path.display()
            ));
        } else {
            found.retry = Some(sha);
        }
    }
    if !found.remove.is_empty() {
        notes.extend(discard(file, &found.remove));
    }
    (notes, found.retry)
}

/// Whether [`discard_on_save`] has anything to remove for `file` (Review lists the document then, FS-C95).
pub fn removed_on_save(file: &Path, offered: &Offered) -> bool {
    !saved_candidates(file, offered, None).remove.is_empty()
}
fn discard(file: &Path, found: &[(PathBuf, String)]) -> Vec<String> {
    use engine::publish::Removed;
    let mut notes = vec![];
    let Some(mut index) = Indexed::load(file) else {
        return notes;
    };
    for (path, sha256) in found {
        // FS-C107: the record is asked again right before the removal; a Save elsewhere may have retired it, and a
        // file put at the name since is the user's.
        let recorded = Indexed::load(file)
            .is_some_and(|fresh| fresh.index.entries.iter().any(|(_, s)| s == sha256));
        if !recorded {
            continue;
        }
        // FS-C111: removed, absent, other bytes or a link put back: the record goes. Kept under another name: the
        // record goes and the user is told where. Put back unread, or an error: the record stays, so it is offered
        // again.
        match engine::publish::remove_if(path, sha256) {
            Ok(Removed::Removed | Removed::Absent | Removed::Different) => {
                index.record(Op::Drop(sha256.clone()));
            }
            Ok(Removed::KeptAs(kept)) => {
                notes.push(format!(
                    "{} changed since Tessalith wrote it; it was kept as {}",
                    path.display(),
                    kept.display()
                ));
                index.record(Op::Drop(sha256.clone()));
            }
            Ok(Removed::Unreadable { .. }) | Err(_) => {}
        }
    }
    notes.extend(index.save(file));
    if let Ok(mut written) = WRITTEN.lock() {
        written.retain(|(_, at, sha256)| holds(at, sha256));
    }
    notes
}

/// What `file`'s recovery holds (Note FB5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recovery {
    /// None found: no file, or only older ones than the document: leave them alone.
    None,
    /// Nothing to restore: the same text as the file or the document. An empty text beside another one is an edit
    /// (Note SY1).
    Empty,
    /// Newer than the document (or the document is gone) and different: restore this text.
    Pending(String),
}

impl RecoveryFound {
    /// The toast can outlive a Save. A replacement keeps its record even if it holds the same text.
    pub(crate) fn discard_on_undo(mut self, offered: &mut Offered) -> Vec<String> {
        let mut notes = vec![];
        self.candidates.retain(|pair| match offer(offered, pair) {
            Offer::Same => true,
            Offer::NoFullId if holds(&pair.0, &pair.1) => {
                if release(&self.file, &pair.1, &mut notes) {
                    offered.remove(pair);
                }
                notes.push(format!(
                    "Tessalith kept {} because it could not verify the file's identity.",
                    pair.0.display()
                ));
                false
            }
            _ => false,
        });
        if !self.candidates.is_empty() {
            notes.extend(discard_recovery(&self));
        }
        notes
    }

    /// A Save can make an edit already named in Messages too old to offer again.
    /// Retire only its record, never its file. Undo does not change the document's age.
    pub(crate) fn retire_named(
        &self,
        file: &Path,
        offered: &Offered,
        held: Option<&str>,
    ) -> Vec<String> {
        let mut notes = vec![];
        if self.file != file
            || self.candidates.len() < 2
            || !self
                .candidates
                .iter()
                .any(|c| c.0 == self.chosen && offer(offered, c) == Offer::Same)
        {
            return notes;
        }
        let now = discover(file, held, &[]);
        if !now.unread.is_empty() {
            return notes;
        }
        for (path, sha) in &self.candidates {
            if *path != self.chosen
                && sha != self.chosen_sha256()
                && now
                    .seen
                    .iter()
                    .any(|s| s.path == *path && s.sha256 == *sha && s.modified.is_some())
                && !now.seen.iter().any(|s| s.sha256 == *sha && s.eligible)
            {
                release(file, sha, &mut notes);
            }
        }
        notes
    }

    /// The hash `chosen`'s record holds; empty only if `chosen` is not among `candidates`, which [`discover`] never
    /// builds, and which then matches no record (the safe direction for a held exemption).
    pub fn chosen_sha256(&self) -> &str {
        self.candidates
            .iter()
            .find(|(p, _)| *p == self.chosen)
            .map_or("", |(_, s)| s.as_str())
    }

    /// `Empty` or `Pending` for the chosen text against `file` on disk and `doc_text`, the document as loaded.
    pub fn kind(&self, file: &Path, doc_text: Option<&str>) -> Recovery {
        kind_of(file, &self.text, doc_text)
    }
}

/// [`RecoveryFound::kind`] of a recovery's `text`.
pub fn kind_of(file: &Path, text: &str, doc_text: Option<&str>) -> Recovery {
    let on_disk = std::fs::read_to_string(file).ok();
    if holds_text(text, on_disk.as_deref(), doc_text) {
        Recovery::Empty
    } else {
        Recovery::Pending(text.to_string())
    }
}

/// Save follows a nonempty file's line endings even after a final comment (TX1).
fn holds_text(text: &str, disk: Option<&str>, editor: Option<&str>) -> bool {
    let lf = text.replace("\r\n", "\n");
    [disk, editor]
        .into_iter()
        .flatten()
        .any(|t| t.replace("\r\n", "\n") == lf)
        || disk.is_some_and(|t| !t.is_empty() && crate::model::presets::written_like(t, text) == t)
}

/// Note LY: discovery. `file`'s recovery files that are in its index, at Tessalith's names and newer than the
/// document (or the document is gone), newest first by modification time (the later write first on a tie); `None`
/// when there are none, or none can be read. An unindexed file is the user's and is never offered. The candidate
/// whose record holds the hash `held` skips the age test: it is the one a read-only document's banner named, and
/// fixing the document by hand made it newer than the file (Note NP2). Every other candidate must still be newer.
pub fn recovery_text_held(file: &Path, held: Option<&str>) -> Option<RecoveryFound> {
    discover(file, held, &[]).found
}

/// What one discovery found, and what it could not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovery {
    /// The newest eligible recovery file, as [`recovery_text_held`] answers.
    pub found: Option<RecoveryFound>,
    /// Paths that may hold a recovery of the document that this discovery could not look at: a recovery-named entry
    /// whose look or read failed other than with "not found", the folder when it could not be listed in full, or the
    /// index when it is a plain file that failed to load or a look at it failed.
    pub unread: Vec<PathBuf>,
    /// Every recorded recovery found, however old.
    pub seen: Vec<Seen>,
}

/// One recorded recovery as a discovery saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub(crate) modified: Option<std::time::SystemTime>,
    /// Passed discovery's age check, including an NP2 hold.
    pub(crate) eligible: bool,
    /// Bytes matched to this index entry, so pair selection never needs a second read (TR5).
    pub(crate) text: Option<String>,
    pub sha256: String,
    pub path: PathBuf,
    /// Older than the document.
    pub older: bool,
    /// Note SY2: see [`RecoveryFound::partners`].
    pub partners: Vec<String>,
}

/// [`recovery_text_held`] without the files in `skip` (the ones a load already examined and could not remove, so the
/// next eligible one is found instead of the same one again), with the paths it could not read. A non-empty `unread`
/// means Save must not clean this document's recoveries in that session: one it could not read may be an edit nobody
/// saw (Note NP1).
pub fn discover(file: &Path, held: Option<&str>, skip: &[PathBuf]) -> Discovery {
    // shortcut: FS-C106 - a `.recovery` written by a build before the index is unindexed, so it is never offered or
    // removed (the next crash moves it to a stamped name, where it is kept); upgrade by offering an unindexed
    // exact-name `.recovery` read-only, never deleting it.
    let index = match Indexed::open(file) {
        Ok(index) => index,
        Err(why) => {
            return Discovery {
                found: None,
                unread: match why {
                    Unusable::NotPlain => vec![],
                    Unusable::Unread => vec![index_path(file)],
                },
                seen: vec![],
            }
        }
    };
    // No index file records no recovery, so a folder or file this cannot read hides no crash edits (Note NP1).
    if index.sha256.is_none() {
        return Discovery {
            found: None,
            unread: vec![],
            seen: vec![],
        };
    }
    let doc_time = std::fs::metadata(file).and_then(|m| m.modified()).ok();
    let (all, unread) = candidates(file, &index.index);
    let older = |c: &Candidate| doc_time.is_some_and(|d| c.modified.is_none_or(|t| t <= d));
    let eligible = |c: &Candidate| held == Some(c.sha256.as_str()) || !older(c);
    let partners_of = |sha: &str| -> Vec<String> {
        let rows = index.index.together.iter();
        rows.filter(|(s, _)| s == sha)
            .map(|(_, p)| p.clone())
            .collect()
    };
    let seen = all
        .iter()
        .map(|c| Seen {
            modified: c.modified,
            eligible: eligible(c),
            text: std::str::from_utf8(&c.bytes).ok().map(str::to_owned),
            sha256: c.sha256.clone(),
            path: c.path.clone(),
            older: older(c),
            partners: partners_of(&c.sha256),
        })
        .collect();
    let mut found: Vec<Candidate> = all
        .into_iter()
        .filter(|c| !skip.contains(&c.path))
        .filter(eligible)
        .collect();
    found.sort_by_key(|c| std::cmp::Reverse((c.modified, c.order)));
    // The text is the bytes hashed and matched, read once.
    let chosen = found
        .iter()
        .find_map(|c| Some((c.path.clone(), String::from_utf8(c.bytes.clone()).ok()?)));
    let partners = chosen
        .as_ref()
        .and_then(|(path, _)| found.iter().find(|c| c.path == *path))
        .map(|c| partners_of(&c.sha256))
        .unwrap_or_default();
    let found = chosen.map(|(chosen, text)| RecoveryFound {
        partners,
        text,
        chosen,
        candidates: found.into_iter().map(|c| (c.path, c.sha256)).collect(),
        file: file.to_path_buf(),
    });
    Discovery {
        found,
        unread,
        seen,
    }
}

/// The banner line for a read-only document that has crash edits waiting: they are not applied, and come back once
/// the file is fixed and reloaded (Note FB5), or stay in their file where `refused` gives a reason why no document takes
/// their text (Note RS3). It names the file the text was found in. A document that can be edited
/// gets no banner; its edits are restored. Returns the line and the hash of the file it names, from the same
/// discovery, so the hold the caller records is the file the user was told about (Note NP2).
pub fn recovery_note(
    file: &Path,
    doc_text: &str,
    held: Option<&str>,
    refused: impl Fn(&str) -> Option<String>,
) -> Option<(String, String)> {
    let found = recovery_text_held(file, held)?;
    let Recovery::Pending(_) = found.kind(file, Some(doc_text)) else {
        return None;
    };
    let line = match refused(&found.text) {
        Some(why) => unrestored_note(file, &found.chosen, &why),
        None => format!(
            "Unsaved edits from a crash are in {}; they come back when {} is fixed and reloaded.",
            name_of(&found.chosen),
            name_of(file)
        ),
    };
    Some((line, found.chosen_sha256().to_string()))
}

/// The Messages warning for `unread`, a path [`discover`] could not read for the document `file`: its folder, its
/// index, or a recovery file. An editable document has no Reload, so the way back each names is opening the folder
/// again before a Save (Note NP1). No `:` before the name: Messages groups queued toasts on that prefix.
pub fn unread_note(file: &Path, unread: &Path) -> String {
    let what = unread.file_name().map_or_else(
        || unread.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let doc = name_of(file);
    if unread == folder_of(file) {
        // shortcut: NP1 - the load posts one line per folder, naming the first document whose listing failed;
        // when both did, the second keeps its recovery files unnamed. Name both if users report the gap.
        format!(
            "The folder {what} could not be listed in full, so crash edits for {doc} may have been missed. Save \
             keeps the recovery files of {doc} this session. Open the folder again before you save to look again."
        )
    } else if what.ends_with(".recovery.index.json") {
        format!(
            "{what} could not be read, so {doc}'s crash edits were not looked for. Save keeps its recovery files \
             this session. If another program has the file open, close it and open the folder again before you save."
        )
    } else {
        format!(
            "{what} could not be read (another program may have it open), so its crash edits were not restored. \
             Save keeps {doc}'s recovery files this session. To get them back, close that program and open the \
             folder again before you save."
        )
    }
}

/// The warnings for what a load could not read, each path with the document it was looked for: [`unread_note`] for
/// each, but one for a document with more than three unread recovery files, which names them all and comes with the
/// shorter text of its toast.
pub fn unread_notes(
    unread: &std::collections::BTreeMap<PathBuf, PathBuf>,
) -> Vec<(String, Option<String>)> {
    let is_recovery =
        |p: &Path, doc: &Path| p != folder_of(doc) && !name_of(p).ends_with(".recovery.index.json");
    let mut count = std::collections::BTreeMap::<&Path, usize>::new();
    for (p, doc) in unread {
        *count.entry(doc).or_default() += usize::from(is_recovery(p, doc));
    }
    let mut notes: Vec<(String, Option<String>)> = unread
        .iter()
        .filter(|(p, doc)| count[doc.as_path()] <= 3 || !is_recovery(p, doc))
        .map(|(p, doc)| (unread_note(doc, p), None))
        .collect();
    for (doc, n) in count.into_iter().filter(|(_, n)| *n > 3) {
        let names: Vec<String> = unread
            .iter()
            .filter(|(p, d)| d.as_path() == doc && is_recovery(p, d))
            .map(|(p, _)| name_of(p))
            .collect();
        let doc = name_of(doc);
        let text = |which: String| {
            format!(
                "{n} recovery files of {doc} could not be read (another program may have them open), so their crash \
                 edits were not restored{which}. Save keeps {doc}'s recovery files this session. To get them back, \
                 close that program and open the folder again before you save."
            )
        };
        let all = text(format!(". They are {}", names.join(", ")));
        notes.push((all, Some(text(", see Messages for their names".into()))));
    }
    notes
}

/// Note SH3: a recovery the load did not put before the user.
pub fn set_aside_note(doc: &str, kept: &Path) -> String {
    format!(
        "{} holds other unsaved edits of {doc} from a crash. Tessalith keeps the file: copy what you need from it by \
         hand.",
        name_of(kept)
    )
}
/// The Messages warning and the banner line for `kept`, a recovery of the document `file` that can't be restored for the
/// reason `why` (a sentence without its full stop). As in [`unread_note`], no `:` before the name.
pub fn unrestored_note(file: &Path, kept: &Path, why: &str) -> String {
    format!(
        "{} holds unsaved edits from a crash that can't be restored. {why}. Tessalith keeps the file: copy what you \
         need from it into {} by hand.",
        name_of(kept),
        name_of(file)
    )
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

    /// What `file`'s recovery holds. `doc_text` is the document as loaded, if any.
    fn recovery_text(file: &Path, doc_text: Option<&str>) -> Recovery {
        recovery_text_held(file, None).map_or(Recovery::None, |f| f.kind(file, doc_text))
    }

    /// Note FB5: only a newer, non-empty, different recovery file is restored; an empty or equal one is deleted
    /// (Review Focus 2); an older one is left alone. Each case has its own folder, so earlier texts are not found.
    /// Note SH7: only a mark as Tessalith writes it is read, removed or replaced.
    #[test]
    fn a_mark_that_was_edited_is_left_alone() {
        let said = cut_note([true, true, false]).unwrap();
        let [first, second] = [CUT[0], CUT[1]];
        for edited in [
            format!("{said}\n"),
            said.replace('\n', "\r\n"),
            format!("{first}\n{first}"),
            format!("{second}\n{first}"),
        ] {
            let d = tempfile::tempdir().unwrap();
            let mark = cut_mark(d.path());
            std::fs::write(&mark, &edited).unwrap();
            assert_eq!(take_cut(d.path()), None, "{edited:?}");
            mark_cut(d.path(), &said);
            assert_eq!(std::fs::read_to_string(&mark).unwrap(), edited);
        }
    }
    /// Every indexed recovery of `doc`, as though each had been shown.
    fn every(doc: &Path) -> Offered {
        let index = Indexed::load(doc).map(|i| i.index).unwrap_or_default();
        let all = candidates(doc, &index).0.into_iter();
        all.map(|c| {
            let id = entry_identity(&c.path).ok();
            ((c.path, c.sha256), id)
        })
        .collect()
    }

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
        assert_eq!(
            recovery_text(&doc, None),
            Recovery::Pending(" \r\n\t".into()),
            "an empty text beside another one is an edit"
        );
        let (_d, doc) = case("");
        assert_eq!(recovery_text(&doc, Some("")), Recovery::Empty, "as held");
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
            recovery_note(&doc, "", None, |_| None).map(|(line, _)| line).as_deref(),
            Some("Unsaved edits from a crash are in sdc.toml.recovery; they come back when sdc.toml is fixed and reloaded.")
        );
    }

    /// Note SY1: a load leaves a recovery that waits for its partner, also when another window has rotated it away
    /// since the load looked, and never takes a rotated file for a duplicate of the one it restored.
    #[test]
    fn a_waiting_or_rotated_recovery_is_never_removed() {
        for waiting in [true, false] {
            let d = tempfile::tempdir().unwrap();
            let doc = d.path().join("sdc.toml");
            std::fs::write(&doc, "a = 0\n").unwrap();
            let (at, sha256) = write_recovery_one(&doc, "a = 1\n").unwrap();
            write_recovery_one(&doc, "a = 2\n").unwrap();
            let offered = (!waiting).then_some((at.as_path(), sha256.as_str()));
            let waits: Vec<String> = waiting.then(|| sha256.clone()).into_iter().collect();
            let seen = discover(&doc, None, &[]).seen;
            let named = set_aside(&doc, offered, &waits, &seen, &|_| false, &mut vec![]);
            let held: Vec<_> = std::fs::read_dir(d.path())
                .unwrap()
                .filter_map(|e| std::fs::read(e.unwrap().path()).ok())
                .filter(|b| b == b"a = 1\n")
                .collect();
            assert_eq!(held.len(), 1, "waiting {waiting}: {named:?}");
            if waiting {
                // TR5 keeps the newer, unoffered edit indexed too. Look behind it for the waiting one.
                let newest = discover(&doc, None, &[]).found.expect("newer edit");
                assert_eq!(newest.text, "a = 2\n");
                let found = discover(&doc, None, &[newest.chosen])
                    .found
                    .expect("still recorded");
                assert_eq!(found.text, "a = 1\n");
            }
        }
    }

    /// Note SY2: what a discovery says of a recovery's partner comes from the index that chose it.
    #[test]
    fn partners_come_with_the_chosen_recovery() {
        let d = tempfile::tempdir().unwrap();
        let (toml, sets) = (d.path().join("sdc.toml"), d.path().join("sdc-project.toml"));
        write_recovery(&[(toml.clone(), "a".into()), (sets, "b".into())]);
        let found = discover(&toml, None, &[]).found.expect("found");
        std::fs::write(index_path(&toml), "not an index").unwrap();
        assert_eq!(found.partners, [engine::publish::sha256_hex(b"b")]);
    }

    /// Note SY2: a stop right after the index learns of a new pair leaves the earlier one standing.
    #[test]
    fn a_stop_after_the_index_update_keeps_the_earlier_partner() {
        let d = tempfile::tempdir().unwrap();
        let (toml, sets) = (d.path().join("sdc.toml"), d.path().join("sdc-project.toml"));
        write_recovery(&[(toml.clone(), "a".into()), (sets.clone(), "b".into())]);
        let next = suffixed(&recovery_path(&toml), ".new-1");
        let hook = engine::publish::on_before_swap(&next, || panic!("stopped"));
        let crashed = std::panic::catch_unwind(|| {
            write_recovery(&[(toml.clone(), "a".into()), (sets.clone(), "c".into())]);
        });
        drop(hook);
        assert!(crashed.is_err(), "the hook stood for a crash");
        let found = discover(&toml, None, &[]).found.expect("found");
        assert!(found.partners.contains(&engine::publish::sha256_hex(b"b")));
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
        recovery_text_held(doc, None)
    }

    /// [`write_recovery_at`], which must keep the text.
    fn write_at(doc: &Path, text: &str, secs: u64) -> (PathBuf, String) {
        write_recovery_at(doc, text, None, secs)
            .0
            .expect("the text is kept")
    }

    /// The index on disk, `[]` when there is none.
    fn entries(doc: &Path) -> Vec<(String, String)> {
        std::fs::read(index_path(doc)).map_or_else(
            |_| vec![],
            |b| serde_json::from_slice::<RecoveryIndex>(&b).unwrap().entries,
        )
    }

    fn sha(text: &str) -> String {
        engine::publish::sha256_hex(text.as_bytes())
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
            write_at(&doc, text, T);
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
        write_at(&doc, "first\n", T);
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
        let (at, _) = write_at(&doc, "second\n", T);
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

    /// Review r3 C5, FS-C108. Catches a name in the index taken as authority: the user edits the file at
    /// `.recovery.new-1` while Tessalith is closed (a file of theirs took `.recovery` as it was written). No record
    /// holds its bytes now, so it is neither offered nor removed.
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
        assert_eq!(found(&doc), None, "its bytes match no record");
        assert!(!removed_on_save(&doc, &every(&doc)));
        discard_on_save(&doc, &every(&doc), None);
        assert_eq!(std::fs::read_to_string(&at).unwrap(), "edited\n");
        assert_eq!(std::fs::read_to_string(&rec).unwrap(), "theirs\n");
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
        // FS-C114: a record of `.recovery.old`'s bytes does not make that name one of Tessalith's.
        let mut index = RecoveryIndex {
            entries: entries(&doc),
            ..Default::default()
        };
        index
            .entries
            .push((name_of(&sibling(&doc, ".recovery.old")), sha("old\n")));
        std::fs::write(index_path(&doc), serde_json::to_vec(&index).unwrap()).unwrap();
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
        write_at(&doc, "first\n", T);
        write_at(&doc, "second\n", T);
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

    // ---- Task 18 fix round 1 (FS-C107..FS-C112) ----

    /// FS-C107. Catches a discard that trusts the record it found: one window restores a recovery, another's Save
    /// removes it and the index, and the user puts a copy with the same bytes at the name. The first window's discard
    /// leaves that copy, which no record names any more.
    #[test]
    fn discard_leaves_a_copy_after_another_save_retired_the_record() {
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        let rec = recovery_path(&doc);
        write_recovery_one(&doc, "crash\n").unwrap();
        let f = found(&doc).expect("found");
        discard_on_save(&doc, &every(&doc), None);
        assert!(!rec.exists() && !index_path(&doc).exists(), "precondition");
        std::fs::write(&rec, "crash\n").unwrap();
        discard_recovery(&f);
        assert_eq!(std::fs::read_to_string(&rec).unwrap(), "crash\n");
    }

    /// FS-C108. Catches an index that names the old places only: a crash right after the old `.recovery` moved, before
    /// the index learned it, still leaves both texts found.
    #[test]
    fn a_crash_after_the_old_recovery_moved_still_finds_both() {
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        write_at(&doc, "A\n", T);
        age(&recovery_path(&doc), 2_000);
        let hook = engine::publish::on_after_publish(&rotated(&doc, T, 1), || panic!("crash"));
        let crashed = std::panic::catch_unwind(|| write_recovery_at(&doc, "B\n", None, T));
        drop(hook);
        assert!(crashed.is_err(), "the hook stood for a crash");
        let f = found(&doc).expect("found");
        let mut texts: Vec<String> = f
            .candidates
            .iter()
            .map(|(p, _)| std::fs::read_to_string(p).unwrap())
            .collect();
        texts.sort();
        assert_eq!(texts, ["A\n", "B\n"]);
        assert_eq!(f.text, "B\n", "the newer one");
    }

    /// FS-C108. The same after the final move: `.recovery` holds B, the stamped name A, and the index still names
    /// `.recovery` for A and `.new-1` for B.
    #[test]
    fn a_crash_after_the_final_move_still_finds_both() {
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        let rec = recovery_path(&doc);
        write_at(&doc, "A\n", T);
        age(&rec, 2_000);
        let hook = engine::publish::on_after_publish(&rec, || panic!("crash"));
        let crashed = std::panic::catch_unwind(|| write_recovery_at(&doc, "B\n", None, T));
        drop(hook);
        assert!(crashed.is_err(), "the hook stood for a crash");
        let f = found(&doc).expect("found");
        assert_eq!((f.text.as_str(), &f.chosen), ("B\n", &rec));
        assert_eq!(f.candidates.len(), 2, "{:?}", f.candidates);
        assert!(f.candidates.contains(&(rotated(&doc, T, 1), sha("A\n"))));
    }

    /// FS-C108. Catches an ignored final index save: another program changes the index between the write's own two
    /// saves, so the second is refused, and the write says so.
    #[test]
    fn a_refused_final_index_save_is_reported() {
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        write_at(&doc, "A\n", T);
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (c, q) = (calls.clone(), index_path(&doc));
        let hook = engine::publish::on_before_swap(&index_path(&doc), move || {
            if c.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 1 {
                std::fs::write(&q, b"not an index").unwrap();
            }
        });
        let (kept, notes) = write_recovery_at(&doc, "B\n", None, T);
        drop(hook);
        assert!(kept.is_some());
        assert!(
            notes
                .iter()
                .any(|n| n.contains("sdc.toml.recovery.index.json")),
            "{notes:?}"
        );
    }

    /// FS-C111. Another program changes the index before the discard removes it, and puts a file at its name while it is
    /// aside: the first try keeps the changed one as `.kept-1`, the second writes. Catches a success that forgets the
    /// file the first try left.
    #[test]
    fn a_file_the_first_index_try_left_is_reported_when_the_second_works() {
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        let rec = recovery_path(&doc);
        write_recovery_one(&doc, "crash\n").unwrap();
        let f = found(&doc).expect("found");
        let index = index_path(&doc);
        let other = |name: &str| {
            let entries = vec![(name.to_string(), sha(name))];
            serde_json::to_vec(&RecoveryIndex {
                entries,
                ..Default::default()
            })
            .unwrap()
        };
        let (q, bytes) = (index.clone(), other("one"));
        let changed = engine::publish::on_after_aside(&rec, move || {
            std::fs::write(&q, &bytes).unwrap();
        });
        let (q, bytes) = (index.clone(), other("two"));
        let taken = engine::publish::on_after_aside(&index, move || {
            std::fs::write(&q, &bytes).unwrap();
        });
        let notes = discard_recovery(&f);
        drop((changed, taken));
        let kept = suffixed(&index, ".kept-1");
        assert!(kept.is_file(), "guard: the first try left a file");
        assert_eq!(entries(&doc), [("two".to_string(), sha("two"))]);
        let [note] = notes.as_slice() else {
            panic!("{notes:?}")
        };
        assert!(note.contains(&kept.display().to_string()), "{note}");
        assert!(!note.contains("not updated"), "{note}");
    }

    /// FS-C109. Catches an index revived from a stale read: another Save retires the old recoveries and removes the
    /// index while this write runs (after its final move, before its final index save); the write's own entry is
    /// recorded again, the retired ones are not.
    #[test]
    fn an_index_removed_by_another_save_is_not_revived() {
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        write_at(&doc, "A1\n", T);
        write_at(&doc, "A2\n", T);
        let retired = [rotated(&doc, T, 1), rotated(&doc, T, 2), index_path(&doc)];
        let hook = engine::publish::on_after_publish(&recovery_path(&doc), move || {
            for p in &retired {
                std::fs::remove_file(p).unwrap();
            }
        });
        write_at(&doc, "B\n", T);
        drop(hook);
        let shas: Vec<String> = entries(&doc).into_iter().map(|(_, s)| s).collect();
        assert_eq!(shas, [sha("B\n")]);
    }

    /// FS-C111. Catches a record dropped for a file `remove_if` put back unread: the recovery stays offered.
    #[cfg(windows)]
    #[test]
    fn an_unreadable_recovery_keeps_its_record() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        let rec = recovery_path(&doc);
        write_recovery_one(&doc, "crash\n").unwrap();
        let f = found(&doc).expect("found");
        let held = std::sync::Arc::new(std::sync::Mutex::new(None));
        let (h, aside) = (held.clone(), d.path().join(".sdc-del-0.tmp"));
        // Read and delete sharing: the move back works, the hash's exclusive open does not.
        let hook = engine::publish::on_after_aside(&rec, move || {
            let file = std::fs::File::options()
                .read(true)
                .share_mode(1 | 4)
                .open(&aside)
                .unwrap();
            *h.lock().unwrap() = Some(file);
        });
        discard_recovery(&f);
        drop(hook);
        drop(held.lock().unwrap().take());
        assert_eq!(std::fs::read_to_string(&rec).unwrap(), "crash\n");
        assert_eq!(found(&doc).map(|f| f.chosen), Some(rec), "offered again");
    }

    /// FS-C111. Catches a kept file nobody is told about: the recovery changed, and its name was taken while it was
    /// aside, so `remove_if` keeps it as `.kept-1`; the discard names that path and drops the record.
    #[test]
    fn a_recovery_kept_under_another_name_is_reported() {
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        let rec = recovery_path(&doc);
        write_recovery_one(&doc, "crash\n").unwrap();
        let f = found(&doc).expect("found");
        std::fs::write(&rec, "edited\n").unwrap();
        let q = rec.clone();
        let hook = engine::publish::on_after_aside(&rec, move || {
            std::fs::write(&q, b"new\n").unwrap();
        });
        let notes = discard_recovery(&f);
        drop(hook);
        let kept = sibling(&doc, ".recovery.kept-1");
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "edited\n");
        let kept = kept.display().to_string();
        assert!(notes.iter().any(|n| n.contains(&kept)), "{notes:?}");
        assert_eq!(entries(&doc), vec![], "the record is dropped");
    }

    /// FS-C112. Catches a cap on the names tried: with `.new-1` to `.new-1000` taken, the text is still kept.
    #[test]
    fn a_thousand_taken_names_do_not_lose_the_text() {
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        for n in 1..=1000 {
            std::fs::write(sibling(&doc, &format!(".recovery.new-{n}")), b"theirs").unwrap();
        }
        let (at, _) = write_recovery_one(&doc, "crash\n").expect("kept");
        assert_eq!(std::fs::read_to_string(&at).unwrap(), "crash\n");
        assert_eq!(found(&doc).map(|f| f.text), Some("crash\n".into()));
    }

    /// FS-C112. Catches a lost text nobody is told about: a recovery that cannot be written at all (its folder is a
    /// file) is reported by the batch write.
    #[test]
    fn a_recovery_that_cannot_be_written_is_reported() {
        let d = tempfile::tempdir().unwrap();
        let not_a_folder = d.path().join("plain");
        std::fs::write(&not_a_folder, b"").unwrap();
        let doc = not_a_folder.join("sdc.toml");
        let notes = write_all(&[(doc.clone(), "crash\n".into())]).1;
        let name = doc.display().to_string();
        assert!(notes.iter().any(|n| n.contains(&name)), "{notes:?}");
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
        assert!(removed_on_save(&doc, &every(&doc)));
        discard_on_save(&doc, &every(&doc), None);
        assert!(!at.exists());
        assert!(engine::publish::link_at(&rec).unwrap(), "the link stays");
        assert!(
            !removed_on_save(&doc, &every(&doc)),
            "nothing left to remove"
        );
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
        assert!(!removed_on_save(&doc, &every(&doc)));
        discard_on_save(&doc, &every(&doc), None);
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
        write_at(&doc, "first\n", T);
        write_at(&doc, "second\n", T);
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
        assert!(!removed_on_save(&doc, &every(&doc)));
        discard_on_save(&doc, &every(&doc), None);
        assert!(engine::publish::link_at(&rec).unwrap(), "the link stays");
    }

    /// Note NP1. Catches a discovery that drops what it cannot read: a recovery another program
    /// holds, an index it holds, and an index whose look is denied are each named in `unread`, and nothing else is.
    #[cfg(windows)]
    #[test]
    fn discovery_reports_what_it_could_not_read() {
        use std::os::windows::fs::OpenOptionsExt;
        let hold = |p: &Path| {
            std::fs::File::options()
                .read(true)
                .share_mode(0)
                .open(p)
                .unwrap()
        };
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        let rec = recovery_path(&doc);
        write_recovery_one(&doc, "crash\n").unwrap();
        let held = hold(&rec);
        let seen = discover(&doc, None, &[]);
        drop(held);
        assert_eq!((seen.found, seen.unread), (None, vec![rec.clone()]));
        assert_eq!(discover(&doc, None, &[]).unread, Vec::<PathBuf>::new());

        let index = index_path(&doc);
        let held = hold(&index);
        let seen = discover(&doc, None, &[]);
        drop(held);
        assert_eq!((seen.found, seen.unread), (None, vec![index.clone()]));

        // Everyone is denied reading the index and listing its folder (through which NTFS grants reading attributes,
        // and std falls back to a folder listing), so the look itself fails.
        let icacls = |path: &Path, args: &[&str]| {
            std::process::Command::new("icacls")
                .arg(path)
                .args(args)
                .output()
                .is_ok_and(|o| o.status.success())
        };
        let denied = icacls(&index, &["/deny", "*S-1-1-0:(R)"])
            && icacls(d.path(), &["/deny", "*S-1-1-0:(RD)"]);
        let looked = std::fs::symlink_metadata(&index).map(|_| ());
        let seen = discover(&doc, None, &[]);
        // The folder first: icacls cannot change the file's list while its folder denies listing.
        icacls(d.path(), &["/remove:d", "*S-1-1-0"]);
        icacls(&index, &["/remove:d", "*S-1-1-0"]);
        if !denied {
            eprintln!("skipped: icacls could not deny looking at the index");
            return;
        }
        let e = looked.expect_err("precondition: the denied index cannot be looked at");
        assert_ne!(e.kind(), std::io::ErrorKind::NotFound, "{e}");
        assert_eq!((seen.found, seen.unread), (None, vec![index]));
    }

    /// Note NP1: a recovery file another program holds names no crash edits when there is no index at all (nothing
    /// is recorded, so nothing can be missed), but still does beside an index that exists, empty or not a valid one.
    #[cfg(windows)]
    #[test]
    fn a_held_recovery_with_no_index_at_all_warns_of_nothing() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        let (rec, index) = (recovery_path(&doc), index_path(&doc));
        std::fs::write(&rec, "crash\n").unwrap();
        let unread = |doc: &Path| {
            let held = std::fs::File::options()
                .read(true)
                .share_mode(0)
                .open(&rec)
                .unwrap();
            let seen = discover(doc, None, &[]);
            drop(held);
            seen.unread
        };
        assert_eq!(unread(&doc), Vec::<PathBuf>::new(), "no index file");
        std::fs::write(
            &index,
            serde_json::to_vec(&RecoveryIndex::default()).unwrap(),
        )
        .unwrap();
        assert_eq!(
            unread(&doc),
            std::slice::from_ref(&rec),
            "an index with no entries"
        );
        std::fs::write(&index, "not an index").unwrap();
        assert_eq!(unread(&doc), [index], "an index that is not one");
    }

    /// Note NP1. Catches a discovery that takes a folder it cannot list as holding no recovery:
    /// Everyone is denied listing the folder alone, so the index (opened by name) still loads and the listing fails.
    #[cfg(windows)]
    #[test]
    fn a_folder_that_cannot_be_listed_marks_discovery_incomplete() {
        let d = tempfile::tempdir().unwrap();
        let doc = old_doc(d.path());
        write_recovery_one(&doc, "crash\n").unwrap();
        let icacls = |path: &Path, args: &[&str]| {
            std::process::Command::new("icacls")
                .arg(path)
                .args(args)
                .output()
                .is_ok_and(|o| o.status.success())
        };
        let denied = icacls(d.path(), &["/deny", "*S-1-1-0:(RD)"]);
        let listed = std::fs::read_dir(d.path()).map(|_| ());
        let index = Indexed::open(&doc).map(|i| i.index.entries.len());
        let seen = discover(&doc, None, &[]);
        icacls(d.path(), &["/remove:d", "*S-1-1-0"]);
        if !denied {
            eprintln!("skipped: icacls could not deny listing the folder");
            return;
        }
        listed.expect_err("precondition: the folder cannot be listed");
        assert!(
            matches!(index, Ok(1)),
            "precondition: the index still loads"
        );
        assert_eq!(
            (seen.found, seen.unread),
            (None, vec![d.path().to_path_buf()])
        );
    }

    /// Note NP1: each kind of unread path gets its own warning, naming the action
    /// that exists for an editable document (open the folder again). No `:` before the name: Messages groups queued
    /// toasts on the text before the first `:`. Catches one text for all three, and a text that names Reload.
    #[test]
    fn each_unread_path_has_its_own_warning() {
        let doc = Path::new("F:/mods/x/sdc-project.toml");
        let file = unread_note(
            doc,
            Path::new("F:/mods/x/sdc-project.toml.recovery.20261208T101010-1"),
        );
        let folder = unread_note(doc, Path::new("F:/mods/x"));
        let index = unread_note(
            doc,
            Path::new("F:/mods/x/sdc-project.toml.recovery.index.json"),
        );
        assert_eq!(
            file,
            "sdc-project.toml.recovery.20261208T101010-1 could not be read (another program may have it open), so \
             its crash edits were not restored. Save keeps sdc-project.toml's recovery files this session. To get \
             them back, close that program and open the folder again before you save."
        );
        assert_eq!(
            folder,
            "The folder x could not be listed in full, so crash edits for sdc-project.toml may have been missed. Save \
             keeps the recovery files of sdc-project.toml this session. Open the folder again before you save to look \
             again."
        );
        assert_eq!(
            index,
            "sdc-project.toml.recovery.index.json could not be read, so sdc-project.toml's crash edits were not \
             looked for. Save keeps its recovery files this session. If another program has the file open, close \
             it and open the folder again before you save."
        );
        for t in [&file, &folder, &index] {
            assert!(!t.contains(':'), "{t}");
        }
    }

    /// Note NP1, on the seam: real files cannot fail a listing or a look on demand. Catches a
    /// scan that drops errors, one that counts "not found" (the entry left), and one that counts a folder at a recovery
    /// name; the folder is named once however many entries fail.
    #[test]
    fn a_listing_error_or_a_failed_look_marks_discovery_incomplete() {
        use std::io::{Error, ErrorKind};
        let folder = Path::new("F:/mods/x");
        let rec = "sdc.toml.recovery";
        let at = |n: &str| folder.join(format!("{rec}{n}"));
        let index = RecoveryIndex {
            entries: vec![(rec.into(), sha("kept\n"))],
            ..Default::default()
        };
        let entries = [
            Err(Error::other("listing")),
            Ok(""),
            Ok(".new-1"),
            Ok(".new-2"),
            Ok(".new-3"),
            Ok(".new-4"),
            Err(Error::other("listing again")),
            Ok(".new-5"),
        ]
        .map(|e| e.map(|n| std::ffi::OsString::from(format!("{rec}{n}"))));
        let look = |p: &Path| {
            let file = |is_file| {
                Ok(Look {
                    is_file,
                    modified: None,
                })
            };
            match p.file_name().and_then(|n| n.to_str()) {
                Some(n) if n.ends_with(".new-1") => Err(Error::from(ErrorKind::PermissionDenied)),
                Some(n) if n.ends_with(".new-2") => Err(Error::from(ErrorKind::NotFound)),
                Some(n) if n.ends_with(".new-3") => file(false),
                _ => file(true),
            }
        };
        let read = |p: &Path| match p.file_name().and_then(|n| n.to_str()) {
            Some(n) if n.ends_with(".new-4") => Err(Error::from(ErrorKind::PermissionDenied)),
            Some(n) if n.ends_with(".new-5") => Err(Error::from(ErrorKind::NotFound)),
            _ => Ok(b"kept\n".to_vec()),
        };
        let (found, unread) = scan(folder, rec, &index, entries.into_iter(), look, read);
        let found: Vec<&PathBuf> = found.iter().map(|c| &c.path).collect();
        assert_eq!(found, [&at("")]);
        assert_eq!(unread, [folder.to_path_buf(), at(".new-1"), at(".new-4")]);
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

    /// Note SH7: every running job is named. Catches one that names the first alone.
    #[test]
    fn each_running_job_has_its_line() {
        let said = cut_note([true, true, true]).unwrap();
        assert_eq!(said.lines().collect::<Vec<_>>(), CUT);
        assert_eq!(cut_note([false; 3]), None);
    }
}
