//! Extract (Note IL2): which stored names it may write (`safe_rel`, which touches nothing on disk), then the run that
//! looks at the destination and writes the entries (`extract`).
use super::{Archive, Progress};
use crate::pack::{file_form, is_link, new_temp, open_entry, Opened};
use crate::VfsError;
use rayon::prelude::*;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
#[cfg(feature = "fault-inject")]
use std::sync::Mutex;
use tempfile::NamedTempFile;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UnsafeName {
    #[error("an empty path part")]
    Empty,
    #[error("a . or .. part")]
    Dots,
    #[error("starts with a separator")]
    Rooted,
    #[error("a separator in the file name")]
    Separator,
    #[error("one of < > : \" | ? *")]
    Reserved,
    #[error("a control character")]
    Control,
    #[error("a part ends with a dot or a space")]
    Trailing,
    #[error("{0} is a Windows device name")]
    Device(String),
    #[error("a part longer than 255 UTF-16 units (some characters take two)")]
    TooLong,
}

/// The parts of a stored name, or the first refusal. Each kind is checked over all parts before the next kind, so
/// the refusal does not depend on where in the path the fault sits.
fn parts<'a>(folder: &'a str, name: &'a str) -> Result<Vec<&'a str>, UnsafeName> {
    if name.contains(['\\', '/']) {
        return Err(UnsafeName::Separator);
    }
    if folder.starts_with(['\\', '/']) {
        return Err(UnsafeName::Rooted);
    }
    let mut parts: Vec<&str> = folder.split(['\\', '/']).collect();
    parts.push(name);
    let first = |bad: fn(&str) -> bool| parts.iter().any(|p| bad(p));
    if first(|p| p.is_empty()) {
        return Err(UnsafeName::Empty);
    }
    if first(|p| p == "." || p == "..") {
        return Err(UnsafeName::Dots);
    }
    if first(|p| p.contains(['<', '>', ':', '"', '|', '?', '*'])) {
        return Err(UnsafeName::Reserved);
    }
    if first(|p| p.chars().any(|c| c < '\u{20}' || c == '\u{7F}')) {
        return Err(UnsafeName::Control);
    }
    if first(|p| p.ends_with(['.', ' '])) {
        return Err(UnsafeName::Trailing);
    }
    if let Some(p) = parts.iter().find(|p| is_device(p)) {
        return Err(UnsafeName::Device((*p).to_string()));
    }
    if first(|p| p.encode_utf16().count() > 255) {
        return Err(UnsafeName::TooLong);
    }
    Ok(parts)
}

/// `CON`, `PRN`, `AUX`, `NUL`, `CONIN$`, `CONOUT$`, `COM1`..`COM9`, `LPT1`..`LPT9` (also with `¹ ² ³`) before the first dot, with or
/// without an extension and trailing spaces, in any ASCII case. Not Pack's `is_device_name`, which misses forms.
fn is_device(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or("").trim_end_matches(' ');
    let up = stem.to_ascii_uppercase();
    if matches!(
        up.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    match up.strip_prefix("COM").or_else(|| up.strip_prefix("LPT")) {
        Some(rest) => {
            let mut it = rest.chars();
            matches!(
                (it.next(), it.next()),
                (Some('1'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}'), None)
            )
        }
        None => false,
    }
}

/// The path below the destination for a stored folder and file name, or why there is none. A part's length is
/// counted in UTF-16 units, as Windows limits it.
pub fn safe_rel(folder: &str, name: &str) -> Result<PathBuf, UnsafeName> {
    Ok(parts(folder, name)?.into_iter().collect())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub len: u64,
    pub modified: Option<std::time::SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    All,
    Folder(String),
    Items(Vec<usize>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// A different file is there.
    Exists(Seen),
    /// A file appeared there during this run.
    Appeared,
    Unsafe(UnsafeName),
    /// An earlier entry extracts to this path; its stored name.
    SamePath(String),
    /// The full sentence: what is in the way.
    Blocked(String),
    /// The entry could not be read.
    Corrupt(String),
    Io(String),
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Why::Exists(_) => f.write_str("a different file is there"),
            Why::Appeared => f.write_str("a file appeared there during this run"),
            Why::Unsafe(e) => write!(f, "the name in the archive is not safe to write ({e})"),
            Why::SamePath(_) => {
                f.write_str("skipped, the archive holds another file with this name")
            }
            Why::Blocked(t) | Why::Corrupt(t) | Why::Io(t) => f.write_str(t),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotWritten {
    pub item: usize,
    pub stored: String,
    pub rel: Option<PathBuf>,
    pub why: Why,
}

/// One entry the run will try to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub item: usize,
    pub rel: PathBuf,
}

/// The form two archive names are compared in (Note BF): ASCII lower case, `/` read as `\`.
pub fn game_path(s: &str) -> String {
    s.to_ascii_lowercase().replace('/', "\\")
}

/// The entries in scope with a safe stored name, in record order, and the unsafe ones as rows.
fn safe_in_scope(
    archive: &Archive,
    scope: &Scope,
) -> Result<(Vec<Claim>, Vec<NotWritten>), String> {
    let items = archive.items();
    let in_scope: Vec<usize> = match scope {
        Scope::All => (0..items.len()).collect(),
        Scope::Folder(f) => {
            let want = game_path(f);
            let under = format!("{want}\\");
            let hit: Vec<usize> = (0..items.len())
                .filter(|&i| {
                    let have = game_path(&archive.folders()[items[i].folder as usize]);
                    have == want || have.starts_with(&under)
                })
                .collect();
            if hit.is_empty() {
                return Err(format!("no files under {f}"));
            }
            hit
        }
        Scope::Items(v) => {
            if v.is_empty() {
                return Err("no entries chosen".to_string());
            }
            let mut v = v.clone();
            v.sort_unstable();
            v.dedup();
            if let Some(&i) = v.iter().find(|&&i| i >= items.len()) {
                return Err(format!("no entry {i}"));
            }
            v
        }
    };
    let (mut safe, mut refused) = (vec![], vec![]);
    for i in in_scope {
        let it = &items[i];
        let folder = &archive.folders()[it.folder as usize];
        match safe_rel(folder, &it.name) {
            Ok(rel) => safe.push(Claim { item: i, rel }),
            Err(e) => refused.push(NotWritten {
                item: i,
                stored: archive.stored_name(i),
                rel: None,
                why: Why::Unsafe(e),
            }),
        }
    }
    Ok((safe, refused))
}

#[derive(Debug, Clone, Default)]
pub enum Overwrite {
    #[default]
    No,
    Listed(std::collections::BTreeMap<PathBuf, Seen>),
    Any,
}

pub struct ExtractOptions {
    pub dest: PathBuf,
    pub scope: Scope,
    pub overwrite: Overwrite,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtractReport {
    pub written: usize,
    pub replaced: usize,
    pub unchanged: usize,
    /// Of the written and the replaced files.
    pub bytes: u64,
    /// Record order.
    pub not_written: Vec<NotWritten>,
}

impl ExtractReport {
    /// The item indices and approvals that replace exactly this report's `Exists` rows. A row whose modified time
    /// could not be read is left out: such a file can only be replaced with `Overwrite::Any`.
    pub fn approvals(&self) -> (Vec<usize>, std::collections::BTreeMap<PathBuf, Seen>) {
        let mut items = vec![];
        let mut map = std::collections::BTreeMap::new();
        for n in &self.not_written {
            if let (Why::Exists(seen), Some(rel)) = (&n.why, &n.rel) {
                if seen.modified.is_none() {
                    continue;
                }
                items.push(n.item);
                map.insert(rel.clone(), seen.clone());
            }
        }
        (items, map)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ExtractError {
    #[error("{0}")]
    Usage(String),
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("cancelled")]
    Cancelled(ExtractReport),
}

/// Test parameters for `extract_with_hooks`.
#[cfg(feature = "fault-inject")]
#[derive(Default)]
pub struct ExtractHooks {
    pub batch_files: Option<usize>,
    pub batch_bytes: Option<u64>,
    /// Called with the claim's index among the safe entries in scope after its temp file is written and before it is
    /// published.
    pub after_staging: Option<Box<dyn FnMut(usize) + Send>>,
    /// Abort the process right after this claim's temp file is written (writes `<dest>\reached` first).
    pub abort_after_staging: Option<usize>,
    /// Abort the process when half of this claim's bytes are in its temp file (writes `<dest>\reached` first).
    pub abort_mid_staging: Option<usize>,
    /// Called once, right after the plan and before the first look at the destination.
    pub after_plan: Option<Box<dyn FnOnce() + Send>>,
}

/// A batch holds at most this many files or this many bytes (each file's record in the archive plus its decoded size);
/// a larger file is a batch of its own. Pack's limits (Note IK7).
const BATCH_FILES: usize = 64;
const BATCH_BYTES: u64 = 256 << 20;

/// Every temp file extract makes is `<target's folder>\.sdc-extract-<random>.tmp`.
///
/// shortcut: (accepted limit 1) a killed run leaves its temp file there, and no later run deletes it, because a run
/// cannot prove the file is its own; upgrade if users report leftovers.
const TEMP_PREFIX: &str = ".sdc-extract-";

/// `ExtractHooks::after_staging`, called from the batch's workers one at a time.
#[cfg(feature = "fault-inject")]
type AfterStaging = Mutex<Box<dyn FnMut(usize) + Send>>;

/// Test parameters an extract runs with: Pack's batch limits and no fault.
struct Hooks {
    batch_files: usize,
    batch_bytes: u64,
    #[cfg(feature = "fault-inject")]
    after_staging: Option<AfterStaging>,
    #[cfg(feature = "fault-inject")]
    abort_after: Option<usize>,
    #[cfg(feature = "fault-inject")]
    abort_mid: Option<usize>,
    #[cfg(feature = "fault-inject")]
    after_plan: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Default for Hooks {
    fn default() -> Self {
        Self {
            batch_files: BATCH_FILES,
            batch_bytes: BATCH_BYTES,
            #[cfg(feature = "fault-inject")]
            after_staging: None,
            #[cfg(feature = "fault-inject")]
            abort_after: None,
            #[cfg(feature = "fault-inject")]
            abort_mid: None,
            #[cfg(feature = "fault-inject")]
            after_plan: Mutex::new(None),
        }
    }
}

impl Hooks {
    /// Writes claim `k`'s bytes to a new temp file in `dir`.
    ///
    /// shortcut: (accepted limit 2, the owner's ruling of 2026-12-01) the temp file is not flushed (`sync_all`) before
    /// it is published, so a power loss can leave an empty or short file at a final name; a crash cannot. Upgrade if a
    /// user reports a damaged file after a power cut.
    fn stage(&self, dir: &Path, bytes: &[u8], k: usize, dest: &Path) -> io::Result<NamedTempFile> {
        let mut t = new_temp(dir, TEMP_PREFIX)?;
        #[cfg(feature = "fault-inject")]
        if self.abort_mid == Some(k) {
            t.write_all(&bytes[..bytes.len() / 2])?;
            reach(dest);
        }
        t.write_all(bytes)?;
        #[cfg(feature = "fault-inject")]
        {
            if self.abort_after == Some(k) {
                reach(dest);
            }
            if let Some(f) = &self.after_staging {
                (f.lock().unwrap_or_else(std::sync::PoisonError::into_inner))(k);
            }
        }
        #[cfg(not(feature = "fault-inject"))]
        let _ = (k, dest);
        Ok(t)
    }
}

/// Creates `<dest>\reached` as a new file, then `std::process::abort()` (no unwinding, no destructors). Anything
/// already at that name is a test-setup failure: it is left as it is (never truncated, no link followed) and the run
/// panics instead of aborting.
#[cfg(feature = "fault-inject")]
fn reach(dest: &Path) -> ! {
    let marker = dest.join("reached");
    if let Err(e) = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker)
    {
        panic!(
            "test setup: {} could not be made new: {e}",
            marker.display()
        );
    }
    std::process::abort();
}

/// Writes the entries of `opts.scope` below `opts.dest`, never replacing a file `opts.overwrite` does not approve
/// (Note IL2). `cancelled` is polled before each batch; `progress` is called once per file a batch holds, counting
/// decoded bytes.
pub fn extract(
    archive: &Archive,
    opts: &ExtractOptions,
    cancelled: &(dyn Fn() -> bool + Sync),
    progress: &mut dyn FnMut(Progress),
) -> Result<ExtractReport, ExtractError> {
    run(archive, opts, cancelled, progress, &Hooks::default())
}

/// `extract` with smaller batches and stop points, for tests.
#[cfg(feature = "fault-inject")]
#[doc(hidden)]
pub fn extract_with_hooks(
    archive: &Archive,
    opts: &ExtractOptions,
    cancelled: &(dyn Fn() -> bool + Sync),
    progress: &mut dyn FnMut(Progress),
    hooks: ExtractHooks,
) -> Result<ExtractReport, ExtractError> {
    let h = Hooks {
        batch_files: hooks.batch_files.unwrap_or(BATCH_FILES),
        batch_bytes: hooks.batch_bytes.unwrap_or(BATCH_BYTES),
        after_staging: hooks.after_staging.map(Mutex::new),
        abort_after: hooks.abort_after_staging,
        abort_mid: hooks.abort_mid_staging,
        after_plan: Mutex::new(hooks.after_plan),
    };
    run(archive, opts, cancelled, progress, &h)
}

/// What the first look found at a target that may be written.
enum At {
    Nothing,
    File(Seen),
}

/// A claim that passed the first look and the physical pass.
struct Job {
    /// The claim's index among the safe entries in scope.
    k: usize,
    item: usize,
    rel: PathBuf,
    at: At,
    /// How many of the folders above the target were real folders at the first look; the rest were missing.
    depth: usize,
}

enum Outcome {
    Written(u64),
    Replaced(u64),
    Unchanged,
}

/// What a run shares with its workers.
struct Cx<'a> {
    archive: &'a Archive,
    dest: &'a Path,
    overwrite: &'a Overwrite,
    hooks: &'a Hooks,
}

fn run(
    archive: &Archive,
    opts: &ExtractOptions,
    cancelled: &(dyn Fn() -> bool + Sync),
    progress: &mut dyn FnMut(Progress),
    hooks: &Hooks,
) -> Result<ExtractReport, ExtractError> {
    // Every safe entry goes to the first look: record order is settled there, against the entries that actually won
    // their place on disk, not by name order.
    let (claims, mut rows) = safe_in_scope(archive, &opts.scope).map_err(ExtractError::Usage)?;
    // One absolute root for every look, staging, publish and replace below, taken before the first filesystem call,
    // so a change of the working directory during the run cannot move them. `absolute` resolves no link, so a
    // destination link stays the user's choice.
    let root = std::path::absolute(&opts.dest).map_err(|source| ExtractError::Io {
        path: opts.dest.clone(),
        source,
    })?;
    #[cfg(feature = "fault-inject")]
    if let Some(f) = hooks
        .after_plan
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
    {
        f();
    }
    let dest = root.as_path();
    // The destination is the user's choice and may be a link, so it is followed.
    match std::fs::metadata(dest) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => {
            return Err(ExtractError::Usage(format!(
                "{} is a file, not a folder",
                dest.display()
            )))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            std::fs::create_dir_all(dest).map_err(|source| ExtractError::Io {
                path: dest.to_path_buf(),
                source,
            })?;
        }
        Err(source) => {
            return Err(ExtractError::Io {
                path: dest.to_path_buf(),
                source,
            })
        }
    }

    // The first look and the physical claims, one entry after another, before any file is written.
    //
    // shortcut: a short name that only comes into being during the run (Windows makes one when a folder is created) is
    // not seen here; a later entry that spells it is caught by the no-replace rule, not by record order. Upgrade if a
    // user reports a file kept as `Appeared` that an earlier entry of the same run wrote.
    let mut look = FirstLook::new(dest);
    let mut tree = Tree::default();
    let mut jobs = Vec::with_capacity(claims.len());
    // The open archive's own physical key, in the form the first look gives a file (Windows: the resolved name of a
    // handle on it). When it cannot be had, no target is compared against it.
    let own = archive_key(archive);
    for (k, c) in claims.into_iter().enumerate() {
        let found = look.first(&c.rel).and_then(|(at, depth, key)| {
            if matches!(at, At::File(_)) && own.as_ref() == Some(&key) {
                return Err(Why::Blocked(format!(
                    "{} is the archive being read",
                    dest.join(&c.rel).display()
                )));
            }
            match tree.claim(&key, c.item) {
                Ok(()) => Ok((at, depth)),
                Err(b) => Err(b.why(archive, c.item)),
            }
        });
        match found {
            Ok((at, depth)) => jobs.push(Job {
                k,
                item: c.item,
                rel: c.rel,
                at,
                depth,
            }),
            Err(why) => rows.push(NotWritten {
                item: c.item,
                stored: archive.stored_name(c.item),
                rel: Some(c.rel),
                why,
            }),
        }
    }

    let sized: Vec<Result<super::Sizes, VfsError>> =
        jobs.iter().map(|j| archive.sizes(j.item)).collect();
    let mut done = Progress {
        files_total: jobs.len(),
        bytes_total: sized.iter().flatten().map(|s| s.decoded).sum(),
        ..Progress::default()
    };
    let cx = Cx {
        archive,
        dest,
        overwrite: &opts.overwrite,
        hooks,
    };
    let mut report = ExtractReport::default();
    let mut start = 0;
    while start < jobs.len() {
        if cancelled() {
            report.not_written = in_record_order(rows);
            return Err(ExtractError::Cancelled(report));
        }
        let mut end = start;
        let mut bytes = 0u64;
        while end < jobs.len() && end - start < hooks.batch_files.max(1) {
            // A file whose sizes fail is not read, so it weighs nothing.
            let w = sized[end].as_ref().map_or(0, |s| {
                archive.bsa.entries[jobs[end].item].size as u64 + s.decoded
            });
            if end > start && bytes + w > hooks.batch_bytes {
                break;
            }
            bytes += w;
            end += 1;
        }
        let outs: Vec<Result<Outcome, Why>> = (start..end)
            .into_par_iter()
            .map(|j| one(&cx, &jobs[j], &sized[j]))
            .collect();
        for (j, out) in (start..end).zip(outs) {
            match out {
                Ok(Outcome::Written(n)) => {
                    report.written += 1;
                    report.bytes += n;
                }
                Ok(Outcome::Replaced(n)) => {
                    report.replaced += 1;
                    report.bytes += n;
                }
                Ok(Outcome::Unchanged) => report.unchanged += 1,
                Err(why) => rows.push(NotWritten {
                    item: jobs[j].item,
                    stored: archive.stored_name(jobs[j].item),
                    rel: Some(jobs[j].rel.clone()),
                    why,
                }),
            }
            done.files_done += 1;
            done.bytes_done += sized[j].as_ref().map_or(0, |s| s.decoded);
            progress(done);
        }
        start = end;
    }
    report.not_written = in_record_order(rows);
    Ok(report)
}

fn in_record_order(mut rows: Vec<NotWritten>) -> Vec<NotWritten> {
    rows.sort_by_key(|r| r.item);
    rows
}

fn io_why(path: &Path, e: io::Error) -> Why {
    Why::Io(format!("{}: {e}", path.display()))
}

fn link_or_folder(path: &Path) -> Why {
    Why::Blocked(format!("{} is a link or a folder", path.display()))
}

fn not_a_folder(path: &Path) -> Why {
    Why::Blocked(format!("{} is not a folder", path.display()))
}

/// What is at a path, read without following a link.
enum Found {
    Nothing,
    File(Seen),
    LinkOrFolder,
}

fn seen_of(m: &std::fs::Metadata) -> Seen {
    Seen {
        len: m.len(),
        modified: m.modified().ok(),
    }
}

fn look(p: &Path) -> io::Result<Found> {
    match std::fs::symlink_metadata(p) {
        Ok(m) if is_link(&m) || !m.is_file() => Ok(Found::LinkOrFolder),
        Ok(m) => Ok(Found::File(seen_of(&m))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Found::Nothing),
        Err(e) => Err(e),
    }
}

/// A folder level below the destination, as the first look found it.
#[derive(Clone)]
enum Level {
    Dir,
    Missing,
    Bad(Why),
}

/// The first look, with each folder looked at and canonicalised once.
struct FirstLook<'a> {
    dest: &'a Path,
    levels: HashMap<PathBuf, Level>,
    canon: HashMap<PathBuf, PathBuf>,
}

impl<'a> FirstLook<'a> {
    fn new(dest: &'a Path) -> Self {
        Self {
            dest,
            levels: HashMap::new(),
            canon: HashMap::new(),
        }
    }

    /// What is at `rel`'s target, how many folders above it exist, and its physical key: for a file there, its
    /// resolved name from its own no-follow handle (a file has a short name too); otherwise the canonical path of the
    /// deepest folder that exists and the parts below it. Nothing is created and no link is followed below the
    /// destination.
    ///
    /// shortcut: (accepted limit 8) a folder swapped for a link after this look is out of scope (accidental change,
    /// not tampering); upgrade if a user reports a write through a link made during a run.
    fn first(&mut self, rel: &Path) -> Result<(At, usize, PathBuf), Why> {
        let folders = rel.parent().unwrap_or(Path::new(""));
        let count = folders.components().count();
        let mut dir = self.dest.to_path_buf();
        let mut depth = 0;
        for part in folders.components() {
            dir.push(part);
            let level = match self.levels.get(&dir) {
                Some(l) => l.clone(),
                None => {
                    let l = match std::fs::symlink_metadata(&dir) {
                        Ok(m) if m.is_dir() && !is_link(&m) => Level::Dir,
                        Ok(_) => Level::Bad(not_a_folder(&dir)),
                        Err(e) if e.kind() == io::ErrorKind::NotFound => Level::Missing,
                        Err(e) => Level::Bad(io_why(&dir, e)),
                    };
                    self.levels.insert(dir.clone(), l.clone());
                    l
                }
            };
            match level {
                Level::Dir => depth += 1,
                Level::Missing => break,
                Level::Bad(why) => return Err(why),
            }
        }
        let target = self.dest.join(rel);
        let leaf = if depth < count {
            Leaf::Nothing
        } else {
            leaf(&target).map_err(|e| io_why(&target, e))?
        };
        let (at, key) = match leaf {
            Leaf::LinkOrFolder => return Err(link_or_folder(&target)),
            Leaf::File(seen, key) => (At::File(seen), key),
            Leaf::Nothing => {
                let mut existing = self.dest.to_path_buf();
                existing.extend(rel.components().take(depth));
                let mut key = match self.canon.get(&existing) {
                    Some(c) => c.clone(),
                    None => {
                        let c =
                            std::fs::canonicalize(&existing).map_err(|e| io_why(&existing, e))?;
                        self.canon.insert(existing, c.clone());
                        c
                    }
                };
                key.extend(rel.components().skip(depth));
                (At::Nothing, key)
            }
        };
        Ok((at, depth, key))
    }
}

/// The archive file's physical key, as `leaf` gives it for a file, taken from the handle the archive was opened with
/// (so a link or a relative path does not change it); `None` when it cannot be read.
#[cfg(windows)]
fn archive_key(archive: &Archive) -> Option<PathBuf> {
    final_path(archive.bsa.file()).ok()
}

/// shortcut: elsewhere the archive is identified by canonicalising the path it was opened with, which a changed
/// working directory or a replaced link can defeat; upgrade to the device and inode of the kept handle if extract is
/// used outside Windows.
#[cfg(not(windows))]
fn archive_key(archive: &Archive) -> Option<PathBuf> {
    std::fs::canonicalize(archive.path()).ok()
}

/// What is at a target at the first look.
enum Leaf {
    Nothing,
    /// A regular file: what it is and its resolved name (a short name resolves to the long one).
    File(Seen, PathBuf),
    LinkOrFolder,
}

/// The target's kind, `Seen` and resolved name, all from one handle opened on the entry itself, so no link is
/// followed between the look and the name (no second `canonicalize` by name).
#[cfg(windows)]
fn leaf(target: &Path) -> io::Result<Leaf> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    };
    // Attribute access only: another program's sharing mode does not refuse it.
    let f = match std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(target)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Leaf::Nothing),
        Err(e) => return Err(e),
    };
    let m = f.metadata()?;
    if is_link(&m) || !m.is_file() {
        return Ok(Leaf::LinkOrFolder);
    }
    Ok(Leaf::File(seen_of(&m), final_path(&f)?))
}

/// The handle's path as `GetFinalPathNameByHandleW` gives it (normalised, `\\?\` form), the form
/// `std::fs::canonicalize` returns for the folders, so the two kinds of key compare.
#[cfg(windows)]
fn final_path(f: &File) -> io::Result<PathBuf> {
    use std::os::windows::{ffi::OsStringExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;
    let mut buf = vec![0u16; 512];
    loop {
        // SAFETY: the handle is open for the whole call (owned by `f`); `buf` is writable for `buf.len()` UTF-16
        // units, the length passed; flags 0 asks for the normalised name with a drive letter.
        let n = unsafe {
            GetFinalPathNameByHandleW(f.as_raw_handle(), buf.as_mut_ptr(), buf.len() as u32, 0)
        } as usize;
        if n == 0 {
            return Err(io::Error::last_os_error());
        }
        if n < buf.len() {
            buf.truncate(n);
            return Ok(std::ffi::OsString::from_wide(&buf).into());
        }
        // Too small: `n` is the length needed, the NUL included.
        buf.resize(n, 0);
    }
}

/// shortcut: elsewhere the target is looked at, then canonicalised by name, which follows a link swapped in between;
/// upgrade to an `O_PATH | O_NOFOLLOW` handle if extract is used outside Windows.
#[cfg(not(windows))]
fn leaf(target: &Path) -> io::Result<Leaf> {
    Ok(match look(target)? {
        Found::Nothing => Leaf::Nothing,
        Found::LinkOrFolder => Leaf::LinkOrFolder,
        Found::File(seen) => Leaf::File(seen, std::fs::canonicalize(target)?),
    })
}

/// Reads, decodes and writes one file of a batch.
fn one(cx: &Cx, job: &Job, sizes: &Result<super::Sizes, VfsError>) -> Result<Outcome, Why> {
    let decoded = match sizes {
        Ok(s) => s.decoded,
        Err(e) => return Err(Why::Corrupt(e.to_string())),
    };
    // The length the batch was charged for: an entry that changed since is refused before it is decoded.
    let read = cx
        .archive
        .entry(job.item)
        .and_then(|e| cx.archive.bsa.read_sized(e, decoded));
    let bytes = match read {
        Ok(b) => b,
        Err(VfsError::Io(e)) => return Err(io_why(cx.archive.path(), e)),
        Err(e) => return Err(Why::Corrupt(e.to_string())),
    };
    let target = cx.dest.join(&job.rel);
    match &job.at {
        At::Nothing => write_new(cx, job, &target, &bytes),
        At::File(first) => over_file(cx, job, &target, &bytes, first),
    }
}

/// A target that was empty at the first look: the missing folders are made, and the file is published without
/// replacing anything.
fn write_new(cx: &Cx, job: &Job, target: &Path, bytes: &[u8]) -> Result<Outcome, Why> {
    let folders = job.rel.parent().unwrap_or(Path::new("")).components();
    let mut dir = cx.dest.to_path_buf();
    dir.extend(folders.clone().take(job.depth));
    for part in folders.skip(job.depth) {
        dir.push(part);
        match std::fs::create_dir(&dir) {
            Ok(()) => {}
            // Another worker made it meanwhile, or something else did.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                match std::fs::symlink_metadata(&dir) {
                    Ok(m) if m.is_dir() && !is_link(&m) => {}
                    Ok(_) => return Err(not_a_folder(&dir)),
                    Err(e) => return Err(io_why(&dir, e)),
                }
            }
            Err(e) => return Err(io_why(&dir, e)),
        }
    }
    let parent = target.parent().unwrap_or(cx.dest);
    let t = cx
        .hooks
        .stage(parent, bytes, job.k, cx.dest)
        .map_err(|e| io_why(target, e))?;
    publish_new(t, target, bytes.len() as u64)
}

/// Publishes `t` at `target` without replacing anything. A name taken meanwhile is never replaced: a file there is
/// `Appeared`, a link or folder `Blocked`; an occupant that left again gets one more try.
fn publish_new(t: NamedTempFile, target: &Path, len: u64) -> Result<Outcome, Why> {
    let to = file_form(target).map_err(|e| io_why(target, e))?;
    let e = match t.persist_noclobber(&to) {
        Ok(_) => return Ok(Outcome::Written(len)),
        Err(e) => e,
    };
    let t = taken(target, e)?;
    match t.persist_noclobber(&to) {
        Ok(_) => Ok(Outcome::Written(len)),
        // Taken again: that is the answer, whatever is there now.
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => Err(Why::Appeared),
        // Any other failure is told as the first one is.
        Err(e) => Err(taken(target, e).err().unwrap_or(Why::Appeared)),
    }
}

/// Why a no-clobber publish at `target` failed; the temp file back when the name was taken and is free again.
fn taken(target: &Path, e: tempfile::PersistError) -> Result<NamedTempFile, Why> {
    let was_taken = e.error.kind() == io::ErrorKind::AlreadyExists;
    match look(target) {
        Ok(Found::LinkOrFolder) => Err(link_or_folder(target)),
        Ok(Found::File(_)) if was_taken => Err(Why::Appeared),
        Ok(Found::Nothing) if was_taken => Ok(e.file),
        Ok(_) => Err(io_why(target, e.error)),
        Err(le) => Err(io_why(target, le)),
    }
}

/// A target that held a regular file at the first look: kept when it holds these bytes, listed when it differs, and
/// replaced only when the mode approves it and it is still the file approved.
fn over_file(
    cx: &Cx,
    job: &Job,
    target: &Path,
    bytes: &[u8],
    first: &Seen,
) -> Result<Outcome, Why> {
    let now = match compare(target, bytes).map_err(|e| io_why(target, e))? {
        Compared::Gone => return write_new(cx, job, target, bytes),
        Compared::LinkOrFolder => return Err(link_or_folder(target)),
        Compared::Same => return Ok(Outcome::Unchanged),
        Compared::Differs(now) => now,
    };
    // shortcut: (accepted limit 4) "still the file the list showed" is its size and modified time, not a hash, and a
    // file whose time cannot be read never counts as seen; upgrade if a user reports a replaced edit.
    let approved = match cx.overwrite {
        Overwrite::No => false,
        Overwrite::Any => true,
        Overwrite::Listed(map) => first.modified.is_some() && map.get(&job.rel) == Some(first),
    };
    if !approved {
        return Err(Why::Exists(now));
    }
    let parent = target.parent().unwrap_or(cx.dest);
    let t = cx
        .hooks
        .stage(parent, bytes, job.k, cx.dest)
        .map_err(|e| io_why(target, e))?;
    match look(target).map_err(|e| io_why(target, e))? {
        Found::Nothing => publish_new(t, target, bytes.len() as u64),
        Found::LinkOrFolder => Err(link_or_folder(target)),
        Found::File(last) => {
            if matches!(cx.overwrite, Overwrite::Listed(_)) && last != *first {
                return Err(Why::Exists(last));
            }
            // shortcut: (accepted limit 3) this last look and the replacing rename are two steps, so a program that
            // rewrites the file in between loses that write, as with every `write_atomic` export; upgrade to a
            // handle-held check if a user reports a lost edit.
            let to = file_form(target).map_err(|e| io_why(target, e))?;
            t.persist(&to).map_err(|e| io_why(target, e.error))?;
            Ok(Outcome::Replaced(bytes.len() as u64))
        }
    }
}

enum Compared {
    Gone,
    LinkOrFolder,
    Same,
    Differs(Seen),
}

/// Opens the entry at `target` itself and compares it with `bytes`; the kind and `Seen` come from that handle, so the
/// file compared is the file looked at.
fn compare(target: &Path, bytes: &[u8]) -> io::Result<Compared> {
    let (f, m) = match open_entry(target)? {
        Opened::Nothing => return Ok(Compared::Gone),
        Opened::LinkOrFolder => return Ok(Compared::LinkOrFolder),
        Opened::File(f, m) => (f, m),
    };
    if m.len() == bytes.len() as u64 && holds(&f, bytes)? {
        Ok(Compared::Same)
    } else {
        Ok(Compared::Differs(seen_of(&m)))
    }
}

/// Whether reading `f` to its end gives exactly `want`.
fn holds(mut f: &File, want: &[u8]) -> io::Result<bool> {
    let mut buf = vec![0u8; want.len().clamp(1, 64 * 1024)];
    let mut at = 0;
    loop {
        let n = match f.read(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if n == 0 {
            return Ok(at == want.len());
        }
        if want.get(at..at + n) != Some(&buf[..n]) {
            return Ok(false);
        }
        at += n;
    }
}

/// The claimed paths as a tree of lower-cased parts (`str::to_lowercase`, an approximation of how Windows compares
/// names). Node 0 is the root.
#[derive(Default)]
struct Tree {
    nodes: Vec<Node>,
}

struct Node {
    /// The first entry that claimed this file, or that needs this folder.
    first: usize,
    file: bool,
    children: HashMap<String, usize>,
}

enum Block {
    Same,
    FileAsFolder,
    FolderAsFile,
}

/// Folds a stored name as `Tree` compares its parts: `str::to_lowercase`, `\` separators.
fn fold(stored: &str) -> String {
    stored.to_lowercase().replace('/', "\\")
}

struct Blocked {
    kind: Block,
    first: usize,
}

impl Blocked {
    /// The reason. Two entries whose stored names fold to one name are the archive holding that name twice, and the row
    /// names the earlier one; two different names on one destination are a physical alias (a Windows short name), and the
    /// message omits the earlier spelling: the folded names differ, so `Why::SamePath` would claim a duplicate that is not one.
    fn why(&self, archive: &Archive, item: usize) -> Why {
        let first = archive.stored_name(self.first);
        match self.kind {
            Block::Same if fold(&first) == fold(&archive.stored_name(item)) => Why::SamePath(first),
            Block::Same => Why::Blocked("another entry writes to the same destination".into()),
            Block::FileAsFolder => {
                Why::Blocked(format!("{first} is a file where this entry needs a folder"))
            }
            Block::FolderAsFile => {
                Why::Blocked(format!("{first} needs a folder where this entry is a file"))
            }
        }
    }
}

impl Tree {
    /// Claims `rel` for entry `item`: one map operation per part. A path is only refused at a node that already
    /// exists, and once a part creates a node nothing below it exists, so a refusal never leaves nodes behind.
    fn claim(&mut self, rel: &std::path::Path, item: usize) -> Result<(), Blocked> {
        if self.nodes.is_empty() {
            self.nodes.push(Node {
                first: item,
                file: false,
                children: HashMap::new(),
            });
        }
        let mut cur = 0;
        let mut parts = rel.components().peekable();
        while let Some(part) = parts.next() {
            let last = parts.peek().is_none();
            let next = self.nodes.len();
            let at = *self.nodes[cur]
                .children
                .entry(part.as_os_str().to_string_lossy().to_lowercase())
                .or_insert(next);
            if at == next {
                self.nodes.push(Node {
                    first: item,
                    file: last,
                    children: HashMap::new(),
                });
            } else {
                let n = &self.nodes[at];
                let kind = match (n.file, last) {
                    (true, true) => Some(Block::Same),
                    (true, false) => Some(Block::FileAsFolder),
                    (false, true) => Some(Block::FolderAsFile),
                    (false, false) => None,
                };
                if let Some(kind) = kind {
                    return Err(Blocked {
                        kind,
                        first: n.first,
                    });
                }
            }
            cur = at;
        }
        Ok(())
    }
}

#[cfg(test)]
mod limit_tests {
    use super::*;

    /// L126: Windows counts UTF-16 units, so 128 characters can be over.
    #[test]
    fn the_part_limit_is_said_in_the_units_it_is_counted_in() {
        let e = safe_rel("textures", &"\u{1f600}".repeat(128)).unwrap_err();
        assert!(e.to_string().contains("255 UTF-16 units"), "{e}");
    }
}

/// The name-only order of `safe_in_scope` and `Tree`, which `extract` settles again on the disk's own names.
#[cfg(test)]
#[path = "../../tests/common/mod.rs"]
mod fixtures;

#[cfg(test)]
mod plan_tests {
    use super::fixtures::{build, compressible, noise, Rec};
    use super::*;

    fn plan_extract(
        archive: &Archive,
        scope: &Scope,
    ) -> Result<(Vec<Claim>, Vec<NotWritten>), String> {
        let (safe, mut refused) = safe_in_scope(archive, scope)?;
        let mut tree = Tree::default();
        let mut claims = vec![];
        for c in safe {
            match tree.claim(&c.rel, c.item) {
                Ok(()) => claims.push(c),
                Err(block) => refused.push(NotWritten {
                    item: c.item,
                    stored: archive.stored_name(c.item),
                    rel: Some(c.rel),
                    why: block.why(archive, c.item),
                }),
            }
        }
        Ok((claims, in_record_order(refused)))
    }

    fn rel(parts: &[&str]) -> PathBuf {
        parts.iter().collect()
    }

    fn open(recs: &[(&str, &str)]) -> (tempfile::TempDir, Archive) {
        // Payloads vary so that no two entries share bytes; the plan never reads them.
        let data: Vec<Vec<u8>> = (0..recs.len() as u64)
            .map(|i| {
                if i % 2 == 0 {
                    noise(24, i)
                } else {
                    compressible(24, i)
                }
            })
            .collect();
        let recs: Vec<Rec> = recs
            .iter()
            .zip(&data)
            .map(|((folder, file), data)| Rec {
                folder: folder.as_bytes(),
                file: file.as_bytes(),
                data,
                lz4: false,
            })
            .collect();
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.bsa");
        std::fs::write(&p, build(&recs, false, false, 0)).unwrap();
        (dir, Archive::open(&p).unwrap())
    }

    fn claimed(c: &[Claim]) -> Vec<usize> {
        c.iter().map(|c| c.item).collect()
    }

    fn why(n: &[NotWritten], item: usize) -> &Why {
        &n.iter().find(|n| n.item == item).unwrap().why
    }

    #[test]
    fn claims_settle_in_record_order() {
        let (_d, a) = open(&[("Textures", "A.dds"), ("textures", "a.dds")]);
        let (c, n) = plan_extract(&a, &Scope::All).unwrap();
        assert_eq!(claimed(&c), [0]);
        assert_eq!(c[0].rel, rel(&["Textures", "A.dds"]));
        assert_eq!(why(&n, 1), &Why::SamePath("Textures\\A.dds".into()));
        assert_eq!(n[0].rel, Some(rel(&["textures", "a.dds"])));

        let (_d, a) = open(&[("textures", "a.dds"), ("Textures", "A.dds")]);
        let (c, n) = plan_extract(&a, &Scope::All).unwrap();
        assert_eq!(claimed(&c), [0]);
        assert_eq!(why(&n, 1), &Why::SamePath("textures\\a.dds".into()));

        let (_d, a) = open(&[("a", "b"), ("a\\b", "c.nif")]);
        let (c, n) = plan_extract(&a, &Scope::All).unwrap();
        assert_eq!(claimed(&c), [0]);
        match why(&n, 1) {
            Why::Blocked(t) => assert!(t.contains("a\\b is a file"), "{t}"),
            w => panic!("{w:?}"),
        }

        let (_d, a) = open(&[("a\\b", "c.nif"), ("a", "b")]);
        let (c, n) = plan_extract(&a, &Scope::All).unwrap();
        assert_eq!(claimed(&c), [0]);
        match why(&n, 1) {
            Why::Blocked(t) => {
                assert_eq!(t, "a\\b\\c.nif needs a folder where this entry is a file")
            }
            w => panic!("{w:?}"),
        }
    }

    #[test]
    fn scope_takes_only_what_it_names() {
        let (_d, a) = open(&[
            ("meshes\\armor", "a.nif"),
            ("meshes\\armory", "b.nif"),
            ("Meshes\\Armor\\iron", "c.nif"),
            ("meshes", "d.nif"),
        ]);
        let (c, n) = plan_extract(&a, &Scope::Folder("MESHES/armor".into())).unwrap();
        assert_eq!(claimed(&c), [0, 2]);
        assert!(n.is_empty());

        let (c, n) = plan_extract(&a, &Scope::Items(vec![3, 1, 1])).unwrap();
        assert_eq!(
            c,
            [
                Claim {
                    item: 1,
                    rel: rel(&["meshes", "armory", "b.nif"])
                },
                Claim {
                    item: 3,
                    rel: rel(&["meshes", "d.nif"])
                }
            ]
        );
        assert_eq!(n, []);

        // The scope matches its text exactly (the CLI trims a trailing separator, Note IW1); `""` is the GUI's
        // "(no folder)" row and keeps the root-level entries, and a lone separator names nothing.
        let (_d2, root) = open(&[("", "r.nif"), ("meshes", "d.nif")]);
        for f in ["/", "\\"] {
            let e = plan_extract(&root, &Scope::Folder(f.into())).unwrap_err();
            assert!(e.contains("no files under"), "{f}: {e}");
        }
        // A root entry has no safe place on disk, so it comes back as a refusal: item 0 only, never `meshes`.
        let (c, n) = plan_extract(&root, &Scope::Folder(String::new())).unwrap();
        assert!(c.is_empty());
        assert_eq!(n.iter().map(|n| n.item).collect::<Vec<_>>(), [0]);

        assert!(plan_extract(&a, &Scope::Folder("nope".into())).is_err());
        assert!(plan_extract(&a, &Scope::Items(vec![99])).is_err());
        assert!(plan_extract(&a, &Scope::Items(vec![])).is_err());
    }

    #[test]
    fn an_unsafe_entry_does_not_claim_its_path() {
        let (_d, a) = open(&[("meshes\\..\\x", "a.nif"), ("x", "a.nif")]);
        let (c, n) = plan_extract(&a, &Scope::All).unwrap();
        assert_eq!(claimed(&c), [1]);
        assert_eq!(why(&n, 0), &Why::Unsafe(UnsafeName::Dots));
        assert_eq!(n[0].rel, None);
        assert_eq!(n[0].stored, "meshes\\..\\x\\a.nif");
    }
}
