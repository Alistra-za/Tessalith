//! `sdc.toml` as the GUI edits it (M3a spec §5.3–5.4): format-preserving (`toml_edit`), so comments, ordering and
//! hand-written tables survive. The GUI owns only `target`, `preset`, `[defaults] encoder.rdo`, `[files.*]` and `[inputs]`.
use crate::model::presets::written_like;
use crate::model::{clear_own, deciding};
use engine::codes::Code;
use engine::config::{RdoLevel, Target};
use engine::config_clean::{judge, judge_files, Origin, Skipped};
use engine::overrides::{CHANNEL_GUARD_A, EXACT_OPAQUE_FIELD};
use engine::policy::SourceStamp;
use engine::presets::{ConfigFile, ExportConfig};
use engine::publish::{publish, Claim, NotWritten, NotWrittenReason, Outcome};
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use toml_edit::{
    Array, ArrayOfTables, Decor, DocumentMut, InlineTable, Item, RawString, Table, TableLike, Value,
};

#[derive(Debug, Clone, PartialEq)]
pub enum SaveError {
    /// The file did not parse when it was opened; the GUI does not write it.
    ReadOnly,
    /// The file changed on disk since it was loaded or saved; save again with `force` to overwrite.
    ChangedOnDisk,
    /// The file has the read-only flag, so it cannot be replaced.
    ReadOnlyFlag,
    Io(String),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SaveError::ReadOnly => {
                f.write_str("the file is read-only until its error is fixed and it is reloaded")
            }
            SaveError::ChangedOnDisk => f.write_str("the file changed on disk since it was loaded"),
            SaveError::ReadOnlyFlag => {
                f.write_str("the file is read-only: clear the read-only flag to save")
            }
            SaveError::Io(e) => write!(f, "could not save: {e}"),
        }
    }
}

/// The state both project files share (REPORT #15): the document, its disk stamp, unsaved-edit flag, load error and
/// revision. `ProjectDoc` and `SetsDoc` wrap it; every edit ends with `touch()`, so `rev` names the edited document.
#[derive(Default)]
pub(crate) struct TomlFile {
    pub(crate) path: PathBuf,
    pub(crate) doc: DocumentMut,
    disk: Option<SourceStamp>,
    /// The hash of the bytes last loaded or saved, `None` when there was no file (spec C12): Save replaces the file
    /// only while it still has them.
    pub(crate) disk_sha256: Option<String>,
    /// The text of the file as last read or written, empty when there was none: Save keeps its line ends.
    on_disk: String,
    /// The last load couldn't read the file that is there.
    unread: bool,
    pub(crate) dirty: bool,
    /// The text last loaded or saved: `restore` compares with it, so an Undo back to it is clean (Note FB3).
    pub(crate) saved_text: String,
    /// The saved text with subsequent automatic decisions applied. Undo compares against it for the title and prompts.
    pub(crate) baseline_text: String,
    /// The other automatic baseline while the undoable fuzz switch is on the history stack.
    pub(crate) before_switch: Option<String>,
    pub(crate) user_dirty: bool,
    pub(crate) error: Option<String>,
    /// Changes with every edit, restore and reload, from one counter for every document (DECISIONS Note Y7).
    pub(crate) rev: u64,
    /// TJ4 compares content even across Undo, which gives the same text a new revision.
    edited_sig: u64,
    /// A batch is writing (Note PB5): `touch` leaves the text comparison to `release`.
    held: bool,
    /// An edit since `hold` waits for that comparison.
    compare_due: bool,
}

// Counts `TomlFile::touch` calls on this thread, for the tests that pin one touch per edit (Note NS6).
#[cfg(test)]
thread_local! {
    pub(crate) static TOUCHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl TomlFile {
    pub(crate) fn open(path: PathBuf) -> TomlFile {
        let mut f = TomlFile {
            path,
            ..Default::default()
        };
        f.reload();
        f
    }

    /// `doc` to try an edit on: nothing asks whether it is saved, so its edits compare no text.
    pub(crate) fn trial(doc: DocumentMut) -> TomlFile {
        TomlFile {
            doc,
            held: true,
            ..Default::default()
        }
    }

    /// Re-read the file, dropping unsaved edits.
    pub(crate) fn reload(&mut self) {
        self.dirty = false;
        self.error = None;
        self.doc = DocumentMut::new();
        self.disk = SourceStamp::of(&self.path);
        // One read gives the text parsed and the hash Save's claim is bound to.
        let read = std::fs::read(&self.path);
        self.on_disk = String::new();
        self.disk_sha256 = read.as_deref().ok().map(engine::publish::sha256_hex);
        self.unread = matches!(&read, Err(e) if e.kind() != std::io::ErrorKind::NotFound);
        let text = read.and_then(|b| {
            String::from_utf8(b)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
        });
        match text {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => self.error = Some(format!("{}: {e}", self.path.display())),
            Ok(text) => {
                match text.parse::<DocumentMut>() {
                    Ok(doc) => self.doc = doc,
                    Err(e) => self.error = Some(format!("{}: {e}", self.path.display())),
                }
                self.on_disk = text;
            }
        }
        self.saved_text = self.doc.to_string();
        self.baseline_text.clone_from(&self.saved_text);
        self.before_switch = None;
        self.user_dirty = false;
        self.rev = crate::sets_doc::next_rev();
    }

    /// An unsaved edit, made just before.
    pub(crate) fn touch(&mut self) {
        #[cfg(test)]
        TOUCHES.with(|n| n.set(n.get() + 1));
        self.dirty = true;
        if self.held {
            self.compare_due = true;
        } else {
            self.compare_text();
        }
        self.rev = crate::sets_doc::next_rev();
    }

    /// Note PB5: until `release`, each edit moves `dirty` and `rev` but `user_dirty` keeps its old value.
    pub(crate) fn hold(&mut self) {
        self.held = true;
    }

    pub(crate) fn is_held(&self) -> bool {
        self.held
    }

    pub(crate) fn release(&mut self) {
        self.held = false;
        if std::mem::take(&mut self.compare_due) {
            self.compare_text();
        }
    }

    /// The flag as it was before a write that left the text as it was. That write's own comparison was of the same text, so
    /// only a document that was clean has anything to put back.
    pub(crate) fn set_dirty(&mut self, dirty: bool) {
        self.dirty = dirty;
        self.user_dirty &= dirty;
    }

    pub(crate) fn compare_text(&mut self) {
        #[cfg(feature = "test-hooks")]
        DOC_TEXTS.with(|c| {
            let mut n = c.get();
            n[usize::from(self.path.ends_with(crate::sets_doc::FILE_NAME))] += 1;
            c.set(n);
        });
        self.update_user_dirty(&self.text());
    }

    pub(crate) fn read_only(&self) -> bool {
        self.error.is_some()
    }

    pub(crate) fn text(&self) -> String {
        self.doc.to_string()
    }

    /// Replace the document with `text` (an undo, a redo or recovered edits): an unsaved change unless `text` is the
    /// saved text (Note FB3). The one place that recomputes `dirty` from the text. A read-only document is left alone:
    /// its edits never happened.
    pub(crate) fn restore(&mut self, text: &str) {
        if self.read_only() {
            return;
        }
        if let Ok(doc) = text.parse::<DocumentMut>() {
            self.doc = doc;
            self.rev = crate::sets_doc::next_rev();
            self.reconcile(&self.text());
        }
    }

    pub(crate) fn reconcile(&mut self, text: &str) {
        self.dirty = text != self.saved_text;
        self.update_user_dirty(text);
    }

    fn signature(text: &str) -> u64 {
        use std::hash::{DefaultHasher, Hasher};
        let mut h = DefaultHasher::new();
        h.write(text.as_bytes());
        h.finish()
    }

    pub(crate) fn text_sig(&self) -> u64 {
        if self.dirty {
            self.edited_sig
        } else {
            Self::signature(&self.saved_text)
        }
    }

    pub(crate) fn update_user_dirty(&mut self, text: &str) {
        self.edited_sig = Self::signature(text);
        self.user_dirty = self.dirty
            && text != self.baseline_text
            && text != self.saved_text
            && self.before_switch.as_deref() != Some(text);
    }

    /// Also a file that another program held at the load and lets go now.
    pub(crate) fn changed_on_disk(&self) -> bool {
        SourceStamp::of(&self.path) != self.disk
            || self.unread && std::fs::File::open(&self.path).is_ok()
    }

    /// Why a save can't replace the file, as far as that shows without writing.
    pub(crate) fn write_off(&self) -> Option<SaveError> {
        if engine::publish::link_at(&self.path).is_ok_and(|link| link) {
            let (path, why) = (self.path.display(), NotWrittenReason::Link);
            return Some(SaveError::Io(format!("{path} {why}")));
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            // A save moves the new file over this one, which takes the right to delete it.
            const GENERIC_WRITE: u32 = 0x4000_0000;
            const DELETE: u32 = 0x0001_0000;
            options.access_mode(GENERIC_WRITE | DELETE);
        }
        match options.open(&self.path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Some(write_error(&self.path, e)),
            _ => None,
        }
    }

    /// Write the document (atomically: a temporary file, then rename).
    pub(crate) fn save(&mut self, force: bool) -> Result<(), SaveError> {
        if self.read_only() {
            return Err(SaveError::ReadOnly);
        }
        self.write_text(self.doc.to_string(), force)?;
        // The `.recovery` file stays: only a user's Save holds the recovered edits (`AppModel::save`, wave 2 #3).
        self.dirty = false;
        Ok(())
    }

    /// The changed-on-disk check (the stamp, a fast pre-check), then `text` published over the file bound to the hash
    /// of the bytes last loaded or saved (spec C12); `force` replaces whatever is there. A file that changed is
    /// `ChangedOnDisk`; a link or an unreadable file is an I/O error naming the reason (FS-C90), as Overwrite would be
    /// refused again. `text` becomes the saved text; the file gets it with its own line ends (Note SE2).
    fn write_text(&mut self, text: String, force: bool) -> Result<(), SaveError> {
        if !force && self.changed_on_disk() {
            return Err(SaveError::ChangedOnDisk);
        }
        let claim = Claim {
            approved_sha256: self.disk_sha256.as_deref().filter(|_| !force),
            any: force,
            ..Claim::default()
        };
        // A new or empty file has no line ends to keep, and takes the text whole.
        let out = match self.on_disk.as_str() {
            "" => text.clone(),
            was => written_like(was, &text),
        };
        // shortcut: FS-T1 R1 - a write to the file after publish's re-check and before its move is replaced (spec
        // §3.7 R1); Windows has no replace-if-unchanged.
        let (sha256, stamp) = match publish(&self.path, out.as_bytes(), &claim, None) {
            Ok(Outcome::Done { sha256, stamp, .. }) => (sha256, stamp),
            Ok(Outcome::NotWritten(nw))
                if matches!(
                    nw.reason,
                    NotWrittenReason::Link | NotWrittenReason::Unreadable(_)
                ) =>
            {
                return Err(SaveError::Io(refusal_text(&nw, "")));
            }
            // shortcut: FS-C91 - staged_left is not shown for a project refusal; name it when ChangedOnDisk carries text
            Ok(Outcome::NotWritten(_)) => return Err(SaveError::ChangedOnDisk),
            Err(e) => return Err(write_error(&self.path, e)),
        };
        self.baseline_text.clone_from(&text);
        self.before_switch = None;
        self.user_dirty = false;
        self.saved_text = text;
        self.on_disk = out;
        self.disk = stamp.or_else(|| SourceStamp::of(&self.path));
        self.disk_sha256 = Some(sha256);
        Ok(())
    }
}

/// The `[files]` entry spelled `from` goes to the key `to`; with `copy` it stays too, for the texture on disk it names.
#[derive(Debug, Clone, PartialEq)]
pub struct EntryMove {
    pub from: String,
    pub to: String,
    pub copy: bool,
}

/// Note RH3: what an Undo took out of the baselines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Forgotten {
    writes: Vec<AutoWrite>,
    /// Each baseline without the writes, and with them.
    texts: Vec<(String, String)>,
}

/// `text` with what `with` has and `without` lacks, one run of whole lines, in its old place. `None` where that place
/// isn't found.
fn put_back(text: &str, without: &str, with: &str) -> Option<String> {
    if text == without {
        return Some(with.to_owned());
    }
    put_back_lines(text, without, with).or_else(|| put_back_inside(text, without, with))
}

/// [`put_back`] for entries of an inline `files` table: each goes back behind the entry that stood before it.
fn put_back_inside(text: &str, without: &str, with: &str) -> Option<String> {
    let parse = |s: &str| s.parse::<DocumentMut>().ok();
    let (mut doc, old, new) = (parse(text)?, parse(without)?, parse(with)?);
    let (old, new) = (
        old.get("files")?.as_inline_table()?,
        new.get("files")?.as_inline_table()?,
    );
    let files = doc.get_mut("files")?.as_inline_table_mut()?;
    // The missing entries, by the last entry before them that is there.
    let mut missing = HashMap::<Option<&str>, Vec<(&toml_edit::Key, &Value)>>::new();
    let mut neighbour = None;
    for (name, value) in new {
        if files.contains_key(name) {
            neighbour = Some(name);
        } else if !old.contains_key(name) {
            let entry = (new.key(name)?, value);
            missing.entry(neighbour).or_default().push(entry);
        }
    }
    if missing.is_empty() {
        return None;
    }
    let mut built = files.clone();
    built.clear();
    let mut add = |key: &toml_edit::Key, value: &Value| {
        #[cfg(test)]
        KEYS_COPIED.set(KEYS_COPIED.get() + 1);
        built.insert_formatted(key, value.clone());
    };
    let behind = |name| missing.get(&name).into_iter().flatten();
    behind(None).for_each(|(k, v)| add(k, v));
    for (name, value) in files.iter() {
        add(files.key(name)?, value);
        behind(Some(name)).for_each(|(k, v)| add(k, v));
    }
    *files = built;
    Some(doc.to_string())
}

fn put_back_lines(text: &str, without: &str, with: &str) -> Option<String> {
    let same = std::iter::zip(without.bytes(), with.bytes()).take_while(|(a, b)| a == b);
    let line = without.as_bytes()[..same.count()]
        .iter()
        .rposition(|b| *b == b'\n');
    let (head, tail) = without.split_at(line.map_or(0, |i| i + 1));
    let taken = with[head.len()..].strip_suffix(tail)?;
    let first = |s: &str| s.lines().find(|l| !l.trim().is_empty()).map(str::to_owned);
    let next = first(tail);
    let rest = text.strip_prefix(head).filter(|rest| match &next {
        Some(_) => first(rest) == next,
        None => first(rest).is_none_or(|l| l.starts_with('[')),
    });
    let at = match rest {
        Some(_) => head.len(),
        None => text.find(&format!("\n{}", next.filter(|l| l.starts_with('['))?))? + 1,
    };
    let back = format!("{}{taken}{}", &text[..at], &text[at..]);
    back.parse::<DocumentMut>().is_ok().then_some(back)
}

/// `text` as a string or a quoted key of a toml file, for a line someone is told to write there. Rust's `{:?}` makes
/// escapes no TOML reader takes.
pub(crate) fn toml_text(text: &str) -> String {
    Value::from(text).to_string()
}

/// `list` as an array of strings, likewise.
pub(crate) fn toml_list(list: &[String]) -> String {
    Array::from_iter(list).to_string()
}

/// A planner decision may fill an absent field or replace a particular previously recorded value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoWrite {
    /// The file.
    pub key: String,
    /// The `[files]` table it was recorded in, which no other file reads: the other documents take it there too, or in a new
    /// table of that name (Note RO1).
    pub table: String,
    pub field: &'static str,
    pub value: Json,
    pub only_if: Option<Json>,
}

/// Use the live editor's dotted fields and comment preservation on a history snapshot.
pub fn apply_auto(text: &str, writes: &[AutoWrite]) -> String {
    apply_auto_beside(text, &Default::default(), writes)
}

/// [`apply_auto`] on a text whose places that can't be used are `skipped`: an entry with one is left alone (Note PV).
pub(crate) fn apply_auto_beside(text: &str, skipped: &SkipPaths, writes: &[AutoWrite]) -> String {
    let Some(mut project) = ProjectDoc::from_state(text, skipped) else {
        return text.to_owned();
    };
    project.apply_writes(writes);
    project.text()
}

/// `skipped`, the places of `text` that can't be used, and with them the entries of all six faces of each of `cubes` (a
/// key, the other faces' keys) that has one: an automatic step leaves such a cube alone.
pub(crate) fn with_faces(
    text: &str,
    skipped: &SkipPaths,
    cubes: &[(String, Vec<String>)],
) -> SkipPaths {
    let mut all = skipped.clone();
    if skipped.is_empty() || cubes.is_empty() {
        return all;
    }
    let Some(doc) = ProjectDoc::from_state(text, skipped) else {
        return all;
    };
    for (key, others) in cubes {
        let faces = || std::iter::once(key).chain(others);
        if faces().any(|f| doc.entry_has_skipped(f)) {
            for f in faces() {
                let table = doc.file_table_key(f).unwrap_or_else(|| f.clone());
                Arc::make_mut(&mut all).insert(vec!["files".into(), table]);
            }
        }
    }
    all
}

/// The editor's spelling of a batch of new file entries. For simple snapshots the editor appends
/// these same bytes, so Undo can receive them without rebuilding thousands of unrelated tables.
pub(crate) struct NewFileEntries {
    names: Vec<String>,
    tables: String,
}

impl NewFileEntries {
    pub(crate) fn new(writes: &[AutoWrite]) -> Option<Self> {
        if writes.is_empty()
            || writes
                .iter()
                .any(|w| w.only_if.is_some() || w.value.is_null())
        {
            return None;
        }
        let mut names: Vec<_> = writes
            .iter()
            .map(|w| {
                // Lowercase before dropping the extension, which can affect Unicode case conversion.
                let lower = w.key.to_lowercase();
                without_ext(&lower).map(str::to_owned).unwrap_or(lower)
            })
            .collect();
        names.sort_unstable();
        names.dedup();
        let tables = apply_auto("", writes);
        (!tables.is_empty()).then_some(Self { names, tables })
    }

    pub(crate) fn can_append(&self, text: &str) -> bool {
        if text.is_empty() {
            return true;
        }
        let folded = text.to_lowercase();
        !self.names.iter().any(|key| folded.contains(key)) && files_append_at_end(text)
    }

    pub(crate) fn appended(&self, text: &str) -> Option<String> {
        if !self.can_append(text) {
            return None;
        }
        let mut out = String::new();
        if !text.is_empty() {
            out.reserve_exact(text.len() + self.tables.len() + 2);
            out.push_str(text);
            if !text.ends_with('\n') {
                out.push('\n');
            }
            out.push('\n');
        }
        out.push_str(&self.tables);
        Some(out)
    }
}

/// History contains valid TOML. In this layout all file sections are flat, consecutive and last.
/// Other layouts, escaped keys, and trailing decorations require the editor's placement rules.
fn files_append_at_end(text: &str) -> bool {
    let body = text.strip_suffix('\n').unwrap_or(text);
    if body.is_empty()
        || body.ends_with('\n')
        || body.as_bytes().contains(&b'\r')
        || body.as_bytes().contains(&b'\\')
        || body.contains('{')
        || body.contains("\"\"\"")
        || body.contains("'''")
    {
        return false;
    }
    let bare = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    };
    let mut in_section = false;
    let mut in_files = false;
    for line in body.split('\n') {
        if line.is_empty() {
            continue;
        }
        if let Some(key) = line
            .strip_prefix("[files.\"")
            .and_then(|s| s.strip_suffix("\"]"))
        {
            if key.contains('"') {
                return false;
            }
            in_files = true;
            in_section = true;
        } else if let Some(table) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if in_files || table == "files" || !bare(table) {
                return false;
            }
            in_section = true;
        } else {
            let Some((field, _)) = line.split_once('=') else {
                return false;
            };
            let field = field.trim_end();
            // The editor groups dotted fields even when another assignment separates them.
            if !bare(field) || (!in_section && field == "files") {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
thread_local! {
    pub(crate) static STATE_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static SKIPPED_IDS_COPIED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    // Comments are placed by the text written and parsed, the reference of the comparison test.
    static INDEXED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static TEXT_PATH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static KEYS_COPIED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub struct ProjectDoc {
    f: TomlFile,
    /// Last type or alpha edit since Save. A command records whether this changed during its step.
    pub(crate) type_alpha_edit: Option<u64>,
    /// Why the engine can't use the document, as [`Self::check`] last found it. The text stays in place.
    refused: Option<String>,
    /// The engine's reading of the document, by `rev` (Note CN: Review and `view_key` read `[export]` every frame).
    reading: std::cell::RefCell<Reading>,
    /// The last config `judge` accepted, without its `[files]`.
    judged: std::cell::RefCell<Option<ConfigFile>>,
    /// The `[inputs]` (key, alias) pairs by lower-cased key, by `rev` (Note NW3: every tile asks on each frame).
    alias_cache: std::cell::RefCell<(Option<u64>, AliasIndex)>,
    /// The `[files]` keys of `f.doc`, built by the first lookup that has no exact match (Note PB5). Not keyed by `rev`:
    /// `apply_writes` adds and removes keys several times before one `touch`. So `entry_mut_as` and `drop_entry` keep it
    /// in step, and whatever replaces `f.doc` drops it.
    key_index: std::cell::RefCell<Option<KeyIndex>>,
    /// The [`Places`] of `f.doc`, kept from one removal of a batch to the next. Whatever else writes drops them.
    // shortcut: a batch that writes between its removals builds them again after each write, and a removal from a list of
    // tables, or beside a table added since the parse, reads the text; keep them across writes if a reset with a PBR
    // follow-on is slow.
    places: Option<Places>,
    skips: std::cell::RefCell<Skips>,
    /// The places that can't be used in `f.saved_text`, and so in its baselines.
    saved_skipped: SkipPaths,
}

/// What the engine makes of the text: the config, and the settings left out of it.
type Read = Result<(ConfigFile, Arc<[Skipped]>), String>;
/// The revision that was read (`None`: none yet).
type Reading = (Option<u64>, Read);

/// Note PV: the places of the reading's list, which the document's questions ask (`ProjectDoc::has_skipped`).
#[derive(Default)]
struct Skips {
    /// The revision they are of; `None`: read them at the next question, inside an edit too.
    rev: Option<u64>,
    /// Inside an edit they stay as they were at its start, but for the places it writes: a parse would follow each write.
    frozen: bool,
    /// An Undo state, which the engine never reads: its places are those it was recorded with.
    raw: bool,
    paths: SkipPaths,
}

/// The places of a text that can't be used (table keys and list positions from the top).
pub type SkipPaths = Arc<BTreeSet<Vec<String>>>;

impl Skips {
    /// Whether one of the places is `path` or holds it.
    fn at_or_above(&self, path: &[&str]) -> bool {
        !self.paths.is_empty()
            && (1..=path.len()).any(|n| {
                let part: Vec<String> = path[..n].iter().map(|s| s.to_string()).collect();
                self.paths.contains(&part)
            })
    }

    /// The places at or inside `path`.
    fn inside<'a>(&'a self, path: &[&str]) -> impl Iterator<Item = &'a Vec<String>> {
        let path: Vec<String> = path.iter().map(|s| s.to_string()).collect();
        let from = self.paths.range(path.clone()..);
        from.take_while(move |p| p.starts_with(&path))
    }

    /// `path` was written: what stood there is gone.
    fn forget(&mut self, path: &[&str]) {
        if self.paths.is_empty() {
            return;
        }
        let gone: Vec<_> = self.inside(path).cloned().collect();
        for p in gone {
            Arc::make_mut(&mut self.paths).remove(&p);
        }
    }
}

/// Lower-cased key to its spellings, in document order.
type KeyIndex = HashMap<String, Vec<String>>;

type AliasIndex = HashMap<String, Vec<(String, String)>>;

/// What [`ProjectDoc::input_keys`] reads.
pub(crate) type AliasKeys = HashMap<String, Vec<(String, Option<String>)>>;

/// What one file's new name changes in `[inputs]`.
#[derive(Default)]
pub(crate) struct AliasEdit {
    /// The key and its new alias.
    pub write: Option<(String, String)>,
    /// The keys that go.
    pub drop: Vec<String>,
}

/// The entries of `keys`, by lower-cased key, that name file `file`, in the order the engine tries them
/// (`discover::apply_read_as`, Note NW3).
pub(crate) fn keys_of<'a, A: Ord>(
    keys: &'a HashMap<String, Vec<(String, A)>>,
    file: &str,
) -> Vec<&'a (String, A)> {
    let lower = file.to_lowercase();
    let forms = [Some(lower.as_str()), without_ext(&lower)].into_iter();
    let mut found: Vec<_> = (forms.flatten().filter_map(|f| keys.get(f)).flatten()).collect();
    found.sort_unstable();
    found
}

/// Each value in `v` by its keys from the top.
fn leaves(v: &Json) -> BTreeMap<Vec<&str>, &Json> {
    fn walk<'a>(v: &'a Json, at: &mut Vec<&'a str>, out: &mut BTreeMap<Vec<&'a str>, &'a Json>) {
        match v {
            Json::Object(o) => {
                for (k, x) in o {
                    at.push(k);
                    walk(x, at, out);
                    at.pop();
                }
            }
            v => {
                out.insert(at.clone(), v);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(v, &mut vec![], &mut out);
    out
}

pub(crate) fn json_to_toml(v: &Json) -> Option<Value> {
    Some(match v {
        Json::Bool(b) => Value::from(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) => Value::from(i),
            None => Value::from(n.as_f64()?),
        },
        Json::String(s) => Value::from(s.as_str()),
        Json::Array(a) => {
            let mut arr = Array::new();
            for x in a {
                arr.push(json_to_toml(x)?);
            }
            Value::Array(arr)
        }
        Json::Null | Json::Object(_) => return None,
    })
}

/// Why a crash's `text` can't be restored into either project file, as a sentence without its full stop.
pub(crate) fn not_toml(text: &str) -> Option<String> {
    let bad = text.parse::<DocumentMut>().is_err();
    bad.then(|| "It is not valid TOML".into())
}

pub(crate) fn toml_to_json(v: &Item) -> Option<Json> {
    fn convert(v: &Value) -> Option<Json> {
        Some(match v {
            Value::String(s) => Json::from(s.value().as_str()),
            Value::Integer(n) => Json::from(*n.value()),
            Value::Float(n) => Json::from(*n.value()),
            Value::Boolean(b) => Json::from(*b.value()),
            Value::Datetime(d) => serde_json::to_value(d.value()).ok()?,
            Value::Array(a) => Json::Array(a.iter().map(convert).collect::<Option<_>>()?),
            Value::InlineTable(t) => Json::Object(
                t.iter()
                    .map(|(k, v)| {
                        // TOML's deserializer reserves this key for a date object.
                        if k == "$__toml_private_datetime" {
                            return None;
                        }
                        Some((k.to_owned(), convert(v)?))
                    })
                    .collect::<Option<_>>()?,
            ),
        })
    }

    let v = v.as_value()?;
    // A value lifted out of a list can carry a newline before it, invalid after a standalone '='.
    let prefix = v.decor().prefix().and_then(RawString::as_str).unwrap_or("");
    if prefix.trim_matches([' ', '\t']).is_empty() {
        if let Some(json) = convert(v) {
            return Some(json);
        }
    }
    let t: toml::Table = toml::from_str(&format!("v = {v}")).ok()?;
    serde_json::to_value(&t["v"]).ok()
}

/// A TOML item as JSON; a `[table]` (or dotted keys) becomes an object, as an inline table does.
pub(crate) fn item_json(item: &Item) -> Option<Json> {
    match item {
        Item::Table(t) => Some(Json::Object(
            t.iter()
                .filter_map(|(k, i)| Some((k.to_string(), item_json(i)?)))
                .collect(),
        )),
        _ => toml_to_json(item),
    }
}

/// A new table whose keys print as dotted keys (`alpha.policy = ...`) inside their parent.
pub(crate) fn dotted_table() -> Item {
    let mut t = Table::new();
    t.set_dotted(true);
    Item::Table(t)
}

/// `t[name]` as a table or inline table, created with `make()` when missing. `None` when it exists but is a
/// plain value. (`insert` rather than `entry`: inserting a `Table` item into an inline table converts it.)
pub(crate) fn sub_table<'a>(
    t: &'a mut dyn TableLike,
    name: &str,
    make: impl FnOnce() -> Item,
) -> Option<&'a mut dyn TableLike> {
    if !t.contains_key(name) {
        t.insert(name, make());
    }
    t.get_mut(name)?.as_table_like_mut()
}

/// [`sub_table`] for the user's edit of the table `name` itself: a plain value there is what the edit replaces (Note PV).
fn own_table<'a>(
    t: &'a mut dyn TableLike,
    name: &str,
    make: impl FnOnce() -> Item,
) -> Option<&'a mut dyn TableLike> {
    let plain = |i: &Item| i.is_value() && !i.is_inline_table();
    let mut comments = String::new();
    if t.get(name).is_some_and(plain) {
        take_comments(t, name, &mut comments);
        t.remove(name);
    }
    sub_table(t, name, || {
        let mut new = make();
        if let Some(table) = new.as_table_mut().filter(|_| !comments.is_empty()) {
            table.decor_mut().set_prefix(comments);
        }
        new
    })
}

/// Set `t[key] = v`, replacing an existing item in place so the key keeps its comments and position; a comment on
/// the value's own line (its decor) is carried over (audit 19), and those inside what it replaces as `set_value_or` does.
pub(crate) fn set_value(t: &mut dyn TableLike, key: &str, v: Value) {
    let mut homeless = String::new();
    set_value_or(t, key, v, &mut homeless);
    if !homeless.is_empty() {
        // What `t` stands in is out of reach here: they take lines of their own between its braces.
        add_above(t, key, &format!("\n{homeless}"));
    }
}
/// Every write of a value goes through here (Note PV), and `v` is always a new one, without comments. A list over several
/// lines is changed element by element (`set_list`); the comments inside anything else it replaces go above the key. It adds
/// those it had no line for to `homeless`: `key` stands between the braces of an inline table.
fn set_value_or(t: &mut dyn TableLike, key: &str, mut v: Value, homeless: &mut String) {
    let mut comments = String::new();
    if let (Some(Item::Value(Value::Array(old))), Value::Array(new)) = (t.get_mut(key), &v) {
        // On one line with no comment it reads the same written anew, as the long lists Tessalith keeps do.
        if old.to_string().contains(['#', '\n']) {
            return set_list(old, new);
        }
    }
    match t.get(key) {
        Some(Item::Value(old)) => {
            *v.decor_mut() = old.decor().clone();
            inner_comments(old, &mut comments);
        }
        Some(Item::Table(_) | Item::ArrayOfTables(_)) => {
            take_comments(t, key, &mut comments);
            if let Some(mut k) = t.key_mut(key) {
                k.leaf_decor_mut().clear();
            }
        }
        Some(Item::None) | None => {}
    }
    match t.get_mut(key) {
        Some(slot) => *slot = Item::Value(v),
        None => {
            t.insert(key, Item::Value(v));
        }
    }
    if comments.is_empty() {
        return;
    }
    if is_inline(t) {
        homeless.push_str(&comments);
    } else {
        add_above(t, key, &comments);
    }
}

pub(crate) fn add_above(t: &mut dyn TableLike, key: &str, comments: &str) {
    if let Some(mut k) = t.key_mut(key) {
        let above = k.leaf_decor().prefix().and_then(RawString::as_str);
        let above = format!("{}{comments}", above.unwrap_or_default());
        k.leaf_decor_mut().set_prefix(above);
    }
}

/// Puts `comments` above the inline table that `path` leads into; false where it leads into none.
fn above_inline(t: &mut dyn TableLike, path: &[&str], comments: &str) -> bool {
    let Some((key, rest)) = path.split_first() else {
        return false;
    };
    match t.get_mut(key) {
        Some(Item::Table(inner)) => above_inline(inner, rest, comments),
        Some(Item::Value(Value::InlineTable(_))) => {
            add_above(t, key, comments);
            true
        }
        _ => false,
    }
}

/// Puts `comments` above the header of `t`, or above its first setting where it is written without one.
fn above_table(t: &mut Table, comments: &str) {
    let first = t.iter().next().map(|(k, _)| k.to_owned());
    match first.filter(|_| t.is_dotted()) {
        Some(first) => match t.get_mut(&first) {
            Some(Item::Table(inner)) => above_table(inner, comments),
            _ => add_above(t, &first, comments),
        },
        None => {
            let above = t.decor().prefix().and_then(RawString::as_str);
            let above = format!("{}{comments}", above.unwrap_or("\n"));
            t.decor_mut().set_prefix(above);
            // One that only its inner tables imply has no header to stand above.
            t.set_implicit(false);
        }
    }
}

/// An inline table turns a table put into it into an inline one.
fn is_inline(t: &mut dyn TableLike) -> bool {
    // The user's key can be any text.
    let mut probe = MARK.to_owned();
    while t.contains_key(&probe) {
        probe.push_str(MARK);
    }
    t.insert(&probe, Item::Table(Table::new()));
    let inline = t.get(&probe).is_some_and(Item::is_value);
    t.remove(&probe);
    inline
}

/// `v` as written, without what stands around it.
fn bare_text(v: &Value) -> String {
    let mut v = v.clone();
    v.decor_mut().clear();
    v.to_string()
}

/// `items` as a list to write over the stored `old`, whose elements that `stays` names keep their place in it.
pub(crate) fn list_beside(
    old: Option<&Item>,
    items: &[String],
    stays: impl Fn(&Value) -> bool,
) -> Array {
    // The place behind each item; the first of two equal ones counts.
    let behind = items.iter().enumerate().rev();
    let behind: HashMap<&str, usize> = behind.map(|(i, s)| (s.as_str(), i + 1)).collect();
    let mut kept: Vec<(usize, &Value)> = vec![];
    let mut at = 0;
    for v in old.and_then(Item::as_array).into_iter().flatten() {
        if stays(v) {
            kept.push((at, v));
        } else if let Some(i) = v.as_str().and_then(|s| behind.get(s)) {
            at = *i;
        }
    }
    kept.sort_by_key(|(at, _)| *at);
    let mut kept = kept.into_iter().peekable();
    let mut new = Array::new();
    for i in 0..=items.len() {
        while let Some((_, v)) = kept.next_if(|(at, _)| *at == i) {
            new.push(v.clone());
        }
        new.extend(items.get(i).map(String::as_str));
    }
    new
}

/// Makes `list` hold what `new` does, one element at a time: those in both stay where they are, with their comments.
fn set_list(list: &mut Array, new: &Array) {
    let same = |a: Option<&Value>, b: Option<&Value>| match (a, b) {
        (Some(Value::String(a)), Some(Value::String(b))) => a.value() == b.value(),
        (Some(a), Some(b)) => {
            // What stands around it is no part of it, and a line break there can't be read.
            let json = |v: &Value| {
                let mut v = v.clone();
                v.decor_mut().clear();
                toml_to_json(&Item::Value(v))
            };
            json(a).is_some_and(|a| Some(a) == json(b)) || bare_text(a) == bare_text(b)
        }
        _ => false,
    };
    let short = list.len().min(new.len());
    let head = (0..short)
        .take_while(|i| same(list.get(*i), new.get(*i)))
        .count();
    let end = |n: usize| n - 1;
    let tail = (0..short - head)
        .take_while(|i| same(list.get(end(list.len()) - i), new.get(end(new.len()) - i)))
        .count();
    let wanted = head..new.len() - tail;
    for i in (head..list.len() - tail).rev() {
        if !wanted.clone().any(|n| same(list.get(i), new.get(n))) {
            remove_element(list, i);
        }
    }
    for i in wanted {
        let found = (i..list.len() - tail).find(|j| same(list.get(*j), new.get(i)));
        match (found, new.get(i)) {
            (Some(j), _) if j > i => move_element(list, j, i),
            (None, Some(v)) => insert_element(list, i, v.clone()),
            _ => {}
        }
    }
    while list.len() > new.len() {
        remove_element(list, new.len() - tail);
    }
}

fn built<'a>(index: &'a mut Option<KeyIndex>, files: &dyn TableLike) -> &'a KeyIndex {
    index.get_or_insert_with(|| {
        walked();
        let mut all = KeyIndex::new();
        for (k, _) in files.iter() {
            all.entry(k.to_lowercase()).or_default().push(k.to_owned());
        }
        all
    })
}

/// The spelling `key` has in `[files]`: an exact match, else a case-insensitive one, else one without the extension
/// (the engine matches `[files]` keys that way (`path_key_matches`; trace #29), so a GUI write must reuse a hand-written
/// `Landscape/Rock01_N.png` or `Landscape/Rock01_N` rather than add a twin). `index` must be that of the document
/// `files` is in.
fn indexed_file_key(
    index: &std::cell::RefCell<Option<KeyIndex>>,
    files: &dyn TableLike,
    key: &str,
) -> Option<String> {
    if files.contains_key(key) {
        return Some(key.to_owned());
    }
    let mut index = index.borrow_mut();
    let index = built(&mut index, files);
    let lower = key.to_lowercase();
    let first = |form: &str| index.get(form)?.first().cloned();
    first(&lower).or_else(|| first(without_ext(&lower)?))
}

impl ProjectDoc {
    pub(crate) fn from_snapshot(text: &str) -> Option<Self> {
        Self::from_state(text, &Default::default())
    }

    /// The document of an Undo state whose places that can't be used are `skipped`.
    pub(crate) fn from_state(text: &str, skipped: &SkipPaths) -> Option<Self> {
        #[cfg(test)]
        STATE_PARSES.set(STATE_PARSES.get() + 1);
        Some(Self {
            f: TomlFile {
                doc: text.parse().ok()?,
                ..Default::default()
            },
            type_alpha_edit: None,
            refused: None,
            reading: std::cell::RefCell::new((None, Ok(Default::default()))),
            judged: Default::default(),
            alias_cache: Default::default(),
            key_index: Default::default(),
            places: None,
            skips: std::cell::RefCell::new(Skips {
                raw: true,
                paths: skipped.clone(),
                ..Default::default()
            }),
            saved_skipped: Default::default(),
        })
    }

    /// The places of the document that can't be used, for the Undo state made of it.
    pub(crate) fn skip_paths(&self) -> SkipPaths {
        self.skips().paths.clone()
    }

    /// Those of the text last loaded or saved, with the faces of `cubes` they keep an automatic write out of.
    pub(crate) fn baseline_skipped(&mut self, cubes: &[(String, Vec<String>)]) -> SkipPaths {
        self.saved_skipped = with_faces(&self.f.baseline_text, &self.saved_skipped, cubes);
        self.saved_skipped.clone()
    }

    pub(crate) fn baseline(&self) -> &str {
        &self.f.baseline_text
    }
    pub(crate) fn saved_text(&self) -> &str {
        &self.f.saved_text
    }
    pub(crate) fn disk_sha256(&self) -> Option<&str> {
        self.f.disk_sha256.as_deref()
    }
    pub fn open(root: &Path) -> ProjectDoc {
        Self::open_file(root.join("sdc.toml"))
    }

    pub(crate) fn open_file(path: PathBuf) -> ProjectDoc {
        let mut d = ProjectDoc {
            f: TomlFile::open(path),
            type_alpha_edit: None,
            refused: None,
            reading: std::cell::RefCell::new((None, Ok(Default::default()))),
            judged: Default::default(),
            alias_cache: Default::default(),
            key_index: Default::default(),
            places: None,
            skips: Default::default(),
            saved_skipped: Default::default(),
        };
        d.check();
        d.saved_skipped = d.skip_paths();
        d
    }

    /// Re-read the file, dropping unsaved edits.
    pub fn reload(&mut self) {
        self.type_alpha_edit = None;
        self.f.reload();
        self.drop_key_index();
        self.check();
        self.saved_skipped = self.skip_paths();
    }

    /// Take the document's reading as its error, or as none: a document the engine refuses is read-only until its text
    /// changes. Call it before a plan reads the document.
    pub fn check(&mut self) {
        let refused = match (&self.f.error, &*self.reading()) {
            (None, Err(e)) => Some(format!("{}: {e}", self.f.path.display())),
            _ => None,
        };
        if refused != self.refused {
            self.refused = refused;
            // What is cached by `rev` may hold the other state; the reading itself still stands.
            self.f.rev = crate::sets_doc::next_rev();
            self.reading.get_mut().0 = Some(self.f.rev);
        }
    }

    pub fn path(&self) -> &Path {
        &self.f.path
    }
    pub fn is_dirty(&self) -> bool {
        self.f.dirty
    }
    /// Put the flag back after a write that left the text as it was.
    pub fn set_dirty(&mut self, dirty: bool) {
        self.f.set_dirty(dirty);
    }

    /// Whether Save writes the document.
    pub(crate) fn needs_save(&self) -> bool {
        self.is_dirty() || self.user_dirty()
    }

    pub fn user_dirty(&self) -> bool {
        self.f.user_dirty || self.type_alpha_edit.is_some()
    }

    pub(crate) fn mark_type_alpha_edit(&mut self) {
        self.type_alpha_edit = Some(crate::sets_doc::next_rev());
    }

    fn touch_field(&mut self, field: &str) {
        self.touch();
        if matches!(field, "subtype" | "alpha.policy") {
            self.mark_type_alpha_edit();
        }
    }

    fn apply_writes(&mut self, writes: &[AutoWrite]) -> bool {
        let mut changed = false;
        for w in writes {
            let Some(table) = self.auto_table(w) else {
                continue;
            };
            changed |= if w.value.is_null() {
                !self.read_only()
                    && (self.remove_in(&table, w.field, false) || self.drop_empty(&table))
            } else {
                self.write_field(&table, w.field, &w.value, false)
            };
        }
        changed
    }

    /// An automatic write of `field` for file `key`, to the table an edit would write now.
    pub(crate) fn auto_write(
        &self,
        key: &str,
        field: &'static str,
        value: Json,
        only_if: Option<Json>,
    ) -> AutoWrite {
        AutoWrite {
            key: key.to_owned(),
            table: self.file_table_key(key).unwrap_or_else(|| key.to_owned()),
            field,
            value,
            only_if,
        }
    }

    /// Where `w` goes in this document: `w.table`, as it is spelled here. `None` where the file has a value it may not
    /// replace, or text that can't be used (Note PV).
    pub(crate) fn auto_table(&self, w: &AutoWrite) -> Option<String> {
        let mut same = self.spellings(&w.table.to_lowercase());
        let at = same.iter().position(|t| *t == w.table).unwrap_or(0);
        let there = !same.is_empty();
        let table = if there {
            same.swap_remove(at)
        } else {
            w.table.clone()
        };
        let free = match &w.only_if {
            None => !self.written(&w.key, w.field) && !(there && self.written(&table, w.field)),
            want => {
                self.file_value(&w.key, w.field) == *want
                    && self.exact_value(&table, w.field) == *want
            }
        };
        let bad = self.entry_has_skipped(&w.key) || self.has_skipped(&["files", &table]);
        (free && !bad).then_some(table)
    }

    pub(crate) fn touch_auto(&mut self, writes: &[AutoWrite], baseline: &[AutoWrite]) {
        self.write_baselines(baseline);
        self.record_writes(writes);
    }

    pub(crate) fn write_baselines(&mut self, writes: &[AutoWrite]) {
        let switch = self.f.before_switch.iter_mut();
        for text in switch.chain([&mut self.f.baseline_text]) {
            *text = apply_auto_beside(text, &self.saved_skipped, writes);
        }
    }

    /// Note RH3: Undo deleted the texture `key` names, so what the recorder put in the baselines for it (`fields`) goes
    /// back to what the saved text holds. A Redo hands the result to [`Self::remember_auto`].
    pub(crate) fn forget_auto(&mut self, key: &str, fields: &[&'static str]) -> Forgotten {
        let read = |text: &str| Self::from_state(text, &self.saved_skipped);
        let (Some(held), Some(saved)) = (read(&self.f.baseline_text), read(&self.f.saved_text))
        else {
            return Forgotten::default();
        };
        let (mut out, mut writes) = (vec![], vec![]);
        for &field in fields {
            let table = held.file_table_key(key).unwrap_or_default();
            let (now, was) = (
                held.exact_value(&table, field),
                saved.exact_value(&table, field),
            );
            if now != was {
                let write = |value: &Option<Json>, only_if: &Option<Json>| {
                    let value = value.clone().unwrap_or(Json::Null);
                    held.auto_write(key, field, value, only_if.clone())
                };
                out.push(write(&was, &now));
                writes.push(write(&now, &was));
            }
        }
        if writes.is_empty() {
            return Forgotten::default();
        }
        let texts = |f: &TomlFile| -> Vec<String> {
            let switch = f.before_switch.iter();
            switch.chain([&f.baseline_text]).cloned().collect()
        };
        let with = texts(&self.f);
        self.write_baselines(&out);
        let texts = std::iter::zip(texts(&self.f), with).collect();
        Forgotten { writes, texts }
    }

    /// Note RH3: the baselines hold what [`Self::forget_auto`] took again, in its old place: they are compared with the
    /// redone state as text. In a baseline a Save changed around that place it goes to the end.
    pub(crate) fn remember_auto(&mut self, was: &Forgotten) {
        if was.writes.is_empty() {
            return;
        }
        let switch = self.f.before_switch.iter_mut();
        for text in switch.chain([&mut self.f.baseline_text]) {
            let mut kept = was.texts.iter();
            *text = kept
                .find_map(|(without, with)| put_back(text, without, with))
                .unwrap_or_else(|| apply_auto_beside(text, &self.saved_skipped, &was.writes));
        }
    }

    pub(crate) fn touch_switch(&mut self, writes: &[AutoWrite]) {
        self.f
            .before_switch
            .get_or_insert_with(|| self.f.baseline_text.clone());
        self.f.baseline_text =
            apply_auto_beside(&self.f.baseline_text, &self.saved_skipped, writes);
        self.record_writes(writes);
    }

    pub(crate) fn record_writes(&mut self, writes: &[AutoWrite]) {
        if self.apply_writes(writes) {
            self.touch();
        } else {
            self.f.compare_text();
        }
    }

    pub fn rev(&self) -> u64 {
        self.f.rev
    }

    pub(crate) fn text_sig(&self) -> u64 {
        self.f.text_sig()
    }
    fn touch(&mut self) {
        self.places = None;
        self.f.touch();
    }

    /// `touch_field` after a removal, which leaves the places of the rest as they are.
    fn touch_removed(&mut self, field: &str) {
        let places = self.places.take();
        self.touch_field(field);
        self.places = places;
    }
    pub fn read_only(&self) -> bool {
        self.error().is_some()
    }
    pub fn error(&self) -> Option<&str> {
        self.f.error.as_deref().or(self.refused.as_deref())
    }

    /// The document as text (undo snapshots, DECISIONS P9).
    pub fn text(&self) -> String {
        self.f.text()
    }

    /// Replace the document with `text` (an undo or redo). It is an unsaved change. Only a file that wasn't TOML when it
    /// was read is left alone: a document the engine refuses must take the Undo that repairs it.
    pub fn restore(&mut self, text: &str) {
        self.f.restore(text);
        self.drop_key_index();
        self.check();
    }

    /// `f.doc` was replaced.
    fn drop_key_index(&mut self) {
        self.key_index.take();
        self.places = None;
        self.skips.get_mut().rev = None;
    }

    /// `TomlFile::hold`, around a batch's writes.
    pub(crate) fn hold(&mut self) {
        self.places = None;
        self.f.hold();
        self.freeze(true);
    }
    pub(crate) fn release(&mut self) {
        self.places = None;
        self.f.release();
        self.freeze(false);
    }

    /// Around the writes of one edit: its questions read no text (`Skips::frozen`), and one reading follows them all.
    pub(crate) fn freeze(&mut self, on: bool) {
        self.skips();
        self.skips.get_mut().frozen = on;
    }

    /// Crash recovery marks only the type and alpha values it restores differently from disk.
    pub(crate) fn restore_recovery(&mut self, text: &str) -> bool {
        fn values(doc: &DocumentMut) -> BTreeMap<&str, (Option<&str>, Option<&str>)> {
            doc.get("files")
                .and_then(Item::as_table_like)
                .into_iter()
                .flat_map(TableLike::iter)
                .filter_map(|(key, entry)| {
                    let subtype = entry.get("subtype").and_then(Item::as_str);
                    let alpha = entry
                        .get("alpha")
                        .and_then(|a| a.get("policy"))
                        .and_then(Item::as_str);
                    (subtype.is_some() || alpha.is_some()).then_some((key, (subtype, alpha)))
                })
                .collect()
        }

        let old = self.text();
        self.restore(text);
        if self.text() == old {
            return false;
        }
        let saved = self
            .saved_text()
            .parse()
            .expect("serialized files document");
        if values(&self.f.doc) != values(&saved) {
            self.mark_type_alpha_edit();
        }
        true
    }

    pub(crate) fn restore_snapshot(&mut self, text: &str) {
        if self.f.read_only() {
            return;
        }
        if self.text() == text {
            self.f.reconcile(text);
        } else {
            self.restore(text);
        }
    }

    /// The document as the engine reads it, or why it can't use it.
    pub fn config(&self) -> Result<ConfigFile, String> {
        self.reading()
            .as_ref()
            .map(|(c, _)| c.clone())
            .map_err(Clone::clone)
    }

    /// Note PV: what `config` leaves out of the text because it can't be used.
    pub fn skipped(&self) -> Arc<[Skipped]> {
        self.reading()
            .as_ref()
            .map(|(_, list)| list.clone())
            .unwrap_or_default()
    }

    fn skips(&self) -> std::cell::Ref<'_, Skips> {
        let rev = Some(self.rev());
        let old = {
            let s = self.skips.borrow();
            !s.raw && s.rev != rev && (s.rev.is_none() || !s.frozen)
        };
        if old {
            let paths: BTreeSet<_> = self.skipped().iter().map(|s| s.path.clone()).collect();
            let mut s = self.skips.borrow_mut();
            s.rev = rev;
            s.paths = Arc::new(paths);
        }
        self.skips.borrow()
    }

    /// Note PV: whether anything that can't be used stands at, inside or above `path` (table keys from the top). An
    /// automatic write leaves such an entry alone.
    pub fn has_skipped(&self, path: &[&str]) -> bool {
        let s = self.skips();
        !s.paths.is_empty() && (s.at_or_above(path) || s.inside(path).next().is_some())
    }

    /// [`Self::has_skipped`] of the `[files]` entry an edit of `key` would write.
    pub fn entry_has_skipped(&self, key: &str) -> bool {
        if self.skips().paths.is_empty() {
            return false;
        }
        let table = self.file_table_key(key);
        self.has_skipped(&["files", table.as_deref().unwrap_or(key)])
    }

    /// Note PV: whether a value stands where a table on the way to `path` belongs, so that an edit there has no place.
    pub fn blocked(&self, path: &[&str]) -> bool {
        self.blocked_at(path).is_some()
    }

    /// Note PV: `path`, or the part of it, whose text or a part of whose text can't be used, as a dotted path.
    pub(crate) fn skipped_at(&self, path: &[&str]) -> Option<String> {
        let above = (1..=path.len()).find(|n| self.skips().at_or_above(&path[..*n]));
        let n = above.or_else(|| self.has_skipped(path).then_some(path.len()))?;
        Some(path[..n].join("."))
    }

    /// The place of that value, as a dotted path.
    pub(crate) fn blocked_at(&self, path: &[&str]) -> Option<String> {
        if self.skips().paths.is_empty() {
            return None;
        }
        let mut item = self.f.doc.as_item();
        for (n, key) in path[..path.len() - 1].iter().enumerate() {
            match item.get(key) {
                Some(i) if i.is_table_like() => item = i,
                // An edit names its settings (Note RC7).
                Some(i) if named_keys(key, i).is_some() => return None,
                Some(i) if !i.is_none() => return Some(path[..=n].join(".")),
                _ => return None,
            }
        }
        None
    }

    fn reading(&self) -> std::cell::Ref<'_, Read> {
        let rev = Some(self.rev());
        if self.reading.borrow().0 != rev {
            let read = self.read();
            *self.reading.borrow_mut() = (rev, read);
        }
        std::cell::Ref::map(self.reading.borrow(), |(_, read)| read)
    }

    fn read(&self) -> Read {
        if let Some(e) = &self.f.error {
            return Err(e.clone());
        }
        #[cfg(feature = "test-hooks")]
        CONFIG_PARSES.with(|c| c.set(c.get() + 1));
        let name = self
            .path()
            .file_name()
            .and_then(|p| p.to_str())
            .unwrap_or("sdc.toml");
        ConfigFile::read_judged(&self.text(), name, Origin::Project, |mut config| {
            // Apart, so that an edit of one file does not try every rule on every type again.
            let files = ConfigFile {
                files: std::mem::take(&mut config.files),
                ..Default::default()
            };
            if self.judged.borrow().as_ref() != Some(&config) {
                judge(&config, Origin::Project)?;
                *self.judged.borrow_mut() = Some(config.clone());
            }
            judge_files(&files)?;
            config.files = files.files;
            Ok(config)
        })
        .map(|(config, skipped)| (config, skipped.into()))
        .map_err(|e| e.to_string())
    }

    /// `target`, read from the document (no parse: the unmatched-entries row asks every frame, Note JI6).
    pub fn target(&self) -> Option<Target> {
        let s = self.target_text()?;
        if s.eq_ignore_ascii_case("cs") {
            Some(Target::Cs)
        } else if s.eq_ignore_ascii_case("vanilla") {
            Some(Target::Vanilla)
        } else {
            None
        }
    }
    pub(crate) fn target_text(&self) -> Option<&str> {
        self.f.doc.get("target")?.as_str()
    }
    pub fn set_target(&mut self, t: Target) {
        self.set_target_id(&t.into());
    }
    pub(crate) fn set_target_id(&mut self, id: &engine::target_file::TargetId) {
        if !self.read_only() {
            set_value(
                self.f.doc.as_table_mut(),
                "target",
                Value::from(id.as_str()),
            );
            self.touch();
        }
    }

    /// `preset`, read from the document (no parse: the header asks every frame).
    pub fn preset(&self) -> Option<String> {
        self.f.doc.get("preset")?.as_str().map(str::to_string)
    }

    /// `preset = "<id>"`, or removed with `None` (the target's default preset then applies).
    pub fn set_preset(&mut self, id: Option<&str>) {
        if self.read_only() {
            return;
        }
        match id {
            Some(id) => set_value(self.f.doc.as_table_mut(), "preset", Value::from(id)),
            None => {
                self.take_own(&["preset"], 0);
            }
        }
        self.touch();
    }

    /// Remove the setting at `path` (table keys and list positions from the top), and each table that leaves empty. For
    /// the user's own removal of that very text.
    pub fn remove_written(&mut self, path: &[String]) {
        if self.read_only() {
            return;
        }
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        if self.take_own(&path, 0) {
            self.drop_key_index();
            self.touch();
        }
    }

    /// Note PV, the gate of every removal that isn't the user's own of the very text at `path`: nothing goes where
    /// something that can't be used stands at, above or below it. Else [`Self::take_own`].
    fn take_out(&mut self, path: &[&str], keep: usize) -> bool {
        !self.has_skipped(path) && self.take_own(path, keep)
    }

    /// Every removal of a setting goes through here: `path` (table keys and list positions from the top) goes, and each
    /// table that leaves empty but the first `keep`. The user's comments above, beside and in them stay where they were
    /// in the text, each on its own line. True when it was there.
    fn take_own(&mut self, path: &[&str], keep: usize) -> bool {
        self.take_at(path, keep, true)
    }

    /// [`Self::take_own`]. `quick`: comments move in the document, by its [`Places`]; else, and where those can't tell, the
    /// whole text is written and parsed for them, which takes long for each of thousands of removals. A batch keeps the
    /// places until it writes (Note PB5).
    fn take_at(&mut self, path: &[&str], keep: usize, quick: bool) -> bool {
        let doc = self.f.doc.as_table_mut();
        let there = path
            .split_last()
            .and_then(|(last, up)| Some(node_at(doc, up)?.has(last)));
        if there != Some(true) {
            return false;
        }
        // How deep the topmost removed key is: a table with nothing else in it goes too.
        let mut depth = path.len() - 1;
        while depth > keep && node_at(doc, &path[..depth]).is_some_and(|n| n.len() == 1) {
            depth -= 1;
        }
        #[cfg(test)]
        let quick = quick && !TEXT_PATH.get();
        let (up, key) = (&path[..depth], path[depth]);
        if let Some(t) = inline_at(self.f.doc.as_table_mut(), up) {
            remove_key(t, key);
            self.forget_place(&path[..=depth]);
            return true;
        }
        let doc = self.f.doc.as_table_mut();
        // Tables can stand in the text in another order than in the document's tree, so the place is found in the text.
        let mut comments = String::new();
        let commented = node_at(doc, up).is_some_and(|n| n.commented(key));
        // A removal from a list of tables moves the numbers of those behind it.
        let listed = matches!(node_at(doc, up), Some(Node::Tables(_) | Node::Array(_)));
        let mut places = self.places.take().filter(|_| !listed);
        if places.is_none() && commented && quick && !listed {
            places = Places::of(self.f.doc.as_table());
        }
        let at = places.as_mut().and_then(|p| p.remove(&path[..=depth]));
        let next = at.filter(|_| commented && quick);
        let marked = if next.is_some() {
            if let Some(n) = node_at(self.f.doc.as_table_mut(), up) {
                n.take_comments(key, &mut comments);
            }
            None
        } else if commented {
            let mut marked = self.f.doc.clone();
            if let Some(n) = node_at(marked.as_table_mut(), up) {
                n.take_comments(key, &mut comments);
            }
            Some(marked)
        } else {
            None
        };
        if let Some(n) = node_at(self.f.doc.as_table_mut(), up) {
            n.remove(key);
        }
        if let Some((places, next)) = places.as_ref().zip(next) {
            #[cfg(test)]
            INDEXED.set(INDEXED.get() + 1);
            if places.put(&mut self.f.doc, next, &comments).is_none() {
                comments.push_str(self.f.doc.trailing().as_str().unwrap_or_default());
                self.f.doc.set_trailing(comments);
            }
        } else if let Some(marked) = marked {
            #[cfg(feature = "test-hooks")]
            CONFIG_PARSES.with(|c| c.set(c.get() + 1));
            let text = self.f.doc.to_string();
            let split = |at: usize| Some((text.get(..at)?, text.get(at..)?));
            let placed = (marked.to_string().find(MARK).and_then(split))
                .and_then(|(above, below)| format!("{above}{comments}{below}").parse().ok());
            if let Some(doc) = placed {
                self.f.doc = doc;
                self.key_index.take();
            } else if !above_inline(self.f.doc.as_table_mut(), up, &comments) {
                comments.push_str(self.f.doc.trailing().as_str().unwrap_or_default());
                self.f.doc.set_trailing(comments);
            }
        }
        self.forget_place(&path[..=depth]);
        // The text path reads the document again, with other positions.
        self.places = places.filter(|_| self.f.is_held() && (at.is_some() || !commented));
        true
    }

    /// What stood at `path` was removed.
    fn forget_place(&mut self, path: &[&str]) {
        if let ["files", table] = path {
            if let Some(index) = self.key_index.get_mut() {
                if let Some(same) = index.get_mut(&table.to_lowercase()) {
                    same.retain(|k| k != table);
                }
            }
        }
        self.skips.get_mut().forget(path);
    }

    /// The project's Archive size setting, read directly from the editable document.
    pub fn rdo_default(&self) -> Option<RdoLevel> {
        let id = self
            .f
            .doc
            .get("defaults")?
            .get("encoder")?
            .get("rdo")?
            .as_str()?;
        crate::model::fields::RDO_LEVELS
            .into_iter()
            .find_map(|(level, key, _)| (key == id).then_some(level))
    }

    pub fn set_rdo_default(&mut self, level: Option<RdoLevel>) {
        if self.read_only() {
            return;
        }
        let doc = self.f.doc.as_table_mut();
        if let Some(level) = level {
            if let Some(defaults) = sub_table(doc, "defaults", || Item::Table(Table::new())) {
                if let Some(encoder) = sub_table(defaults, "encoder", || {
                    let mut table = Table::new();
                    table.set_dotted(true);
                    Item::Table(table)
                }) {
                    let id = crate::model::fields::rdo_id(level);
                    let mut homeless = String::new();
                    set_value_or(encoder, "rdo", Value::from(id), &mut homeless);
                    let at = ["defaults", "encoder", "rdo"];
                    above_inline(self.f.doc.as_table_mut(), &at, &homeless);
                }
            }
        } else {
            self.take_own(&["defaults", "encoder", "rdo"], 0);
        }
        self.touch();
    }

    /// A preview counts automatic choices relative to the proposed file.
    pub(crate) fn preview_saved(&mut self) {
        self.f.saved_text = self.text();
        self.f.baseline_text.clone_from(&self.f.saved_text);
        self.saved_skipped = self.skip_paths();
        self.set_dirty(false);
    }

    /// The command writes only a requested profile field. A selector belongs on a file,
    /// and an unusable value or table is the user's text to fix.
    pub(crate) fn save_profile_field(
        &mut self,
        subtype: Option<&str>,
        field: &str,
        value: &Json,
    ) -> Option<()> {
        if field == "subtype" || engine::overrides::is_selector(field) {
            return None;
        }
        let mut at = match subtype {
            Some(id) => vec!["subtypes", id],
            None => vec!["defaults"],
        };
        let depth = at.len();
        at.extend(field.split('.'));
        if self.has_skipped(&at) {
            return None;
        }
        let (key, parents) = at.split_last()?;
        let mut t: &mut dyn TableLike = self.f.doc.as_table_mut();
        for (i, name) in parents.iter().enumerate() {
            if i >= depth {
                name_list(t, name);
            }
            if i == depth
                && field == "alpha.exact_opaque"
                && field_value(t, crate::model::fields::GUARD_A_ALIAS)
                    .is_some_and(|v| v.is_boolean())
            {
                let guard = t
                    .get_mut("encoder")?
                    .get_mut("channel_guard")?
                    .as_table_like_mut()?;
                set_value(guard, "a", json_to_toml(value)?);
                if field_value(t, field).is_none() {
                    self.touch();
                    return Some(());
                }
            }
            t = sub_table(t, name, || {
                if i >= depth {
                    return dotted_table();
                }
                let mut table = Table::new();
                table.set_implicit(i + 1 < depth);
                Item::Table(table)
            })?;
        }
        set_value(t, key, json_to_toml(value)?);
        self.touch();
        (!self.has_skipped(&at)).then_some(())
    }

    /// The `[files]` table (or inline table), if there is one.
    fn files(&self) -> Option<&dyn TableLike> {
        self.f.doc.get("files")?.as_table_like()
    }

    /// The existing table a picker edit to `key` would write.
    pub(crate) fn file_table_key(&self, key: &str) -> Option<String> {
        indexed_file_key(&self.key_index, self.files()?, key)
    }

    /// The `[files]` keys whose lower-cased spelling is `lower`, in document order.
    pub(crate) fn spellings(&self, lower: &str) -> Vec<String> {
        let Some(files) = self.files() else {
            return vec![];
        };
        let mut index = self.key_index.borrow_mut();
        let same = built(&mut index, files).get(lower);
        same.cloned().unwrap_or_default()
    }

    /// Every `[files]` key that names the file `rel`, as `engine::overrides::path_key_matches` tells: those spelled as
    /// its full name, then those without its extension.
    pub(crate) fn matching_file_keys(&self, rel: &str) -> Vec<String> {
        let lower = rel.to_lowercase();
        let mut keys = self.spellings(&lower);
        if let Some(stem) = without_ext(&lower) {
            keys.extend(self.spellings(stem));
        }
        keys
    }

    /// The `[files]` tables that are the file `key`'s own, in the order the engine applies them: every spelling of its full
    /// name, or, where there is none, of its name without the extension, which another file can have too.
    pub(crate) fn own_tables(&self, key: &str) -> Vec<String> {
        let lower = key.to_lowercase();
        let mut own = self.spellings(&lower);
        if own.is_empty() {
            own = without_ext(&lower).map_or(own, |stem| self.spellings(stem));
        }
        own.sort_unstable();
        own
    }

    /// The entry for `key`, matched the way the engine matches (case-insensitively), as a table or inline table.
    fn entry(&self, key: &str) -> Option<&dyn TableLike> {
        let files = self.files()?;
        files
            .get(&indexed_file_key(&self.key_index, files, key)?)?
            .as_table_like()
    }

    /// The entry for `key`, matched as the engine matches it (`resolve`) or taken byte for byte with no walk over the keys
    /// (N8-s), and created as `[files."<key>"]` when absent. `None` when `[files]` or the entry is not a table.
    fn entry_mut_as(&mut self, key: &str, resolve: bool) -> Option<&mut dyn TableLike> {
        // Note FC1: a file of comments only holds them as the document's trailing text, which toml_edit writes after
        // a table added here; they go in front of the new entry instead, so the user's first line stays first.
        let mut lead = None;
        if self.f.doc.as_table().is_empty() {
            let t = self
                .f
                .doc
                .trailing()
                .as_str()
                .unwrap_or_default()
                .to_owned();
            if !t.trim().is_empty() {
                self.f.doc.set_trailing("");
                lead = Some(t);
            }
        }
        // `[files]` is created implicit (no bare `[files]` header).
        let files = sub_table(self.f.doc.as_table_mut(), "files", || {
            let mut t = Table::new();
            t.set_implicit(true);
            Item::Table(t)
        })?;
        let found = resolve
            .then(|| indexed_file_key(&self.key_index, files, key))
            .flatten();
        let name = found.unwrap_or_else(|| key.to_owned());
        if let Some(index) = self.key_index.get_mut() {
            if !files.contains_key(&name) {
                let same = index.entry(name.to_lowercase()).or_default();
                same.push(name.clone());
            }
        }
        sub_table(files, &name, || {
            let mut t = Table::new();
            if let Some(l) = lead {
                t.decor_mut().set_prefix(l);
            }
            Item::Table(t)
        })
    }

    /// Remove the entry for `key` (any spelling of it) with all it holds; true when one existed.
    fn drop_entry(&mut self, key: &str) -> bool {
        let Some(name) = self.file_table_key(key) else {
            return false;
        };
        let typed = ["subtype", "alpha.policy"]
            .iter()
            .any(|f| self.written(&name, f));
        let gone = self.take_own(&["files", &name], 1);
        if gone && typed {
            self.mark_type_alpha_edit();
        }
        gone
    }

    /// Note PV: whether any text stands at `field` of the entry an edit of `key` would write, or a value where a table on
    /// the way there belongs. For automatic writes and Undo states: it asks the text, not what the engine makes of it.
    pub fn written(&self, key: &str, field: &str) -> bool {
        let Some(files) = self.f.doc.get("files") else {
            return false;
        };
        let Some(table) = files.as_table_like() else {
            return true;
        };
        let entry = indexed_file_key(&self.key_index, table, key).and_then(|k| table.get(&k));
        let Some(mut item) = entry else {
            return false;
        };
        for part in field.split('.') {
            let Some(t) = item.as_table_like() else {
                return true;
            };
            match t.get(part) {
                Some(next) => item = next,
                None => return false,
            }
        }
        true
    }

    /// The value of `field` in the entry an edit of `key` would write. What can't be used reads as absent (Note PV).
    pub fn file_value(&self, key: &str, field: &str) -> Option<Json> {
        let files = self.files()?;
        let table = indexed_file_key(&self.key_index, files, key)?;
        let v = field_value(files.get(&table)?.as_table_like()?, field)?;
        let skips = self.skips();
        if skips.paths.is_empty() {
            return Some(v);
        }
        let path: Vec<&str> = ["files", &table]
            .into_iter()
            .chain(field.split('.'))
            .collect();
        usable(&skips, &path, v)
    }

    /// The value of `field` the engine takes for `key`: of all the entries that name it, the last in key order that has
    /// the field. For showing, copying and counting; an edit writes one entry.
    pub fn effective_value(&self, key: &str, field: &str) -> Option<Json> {
        let mut tables = self.matching_file_keys(key);
        tables.sort_unstable();
        self.last_value(tables.iter(), field)
    }

    /// The value of `field` the engine takes from `tables`, which stand in the order it applies them. The guard's A is one
    /// setting under two names, which the engine joins in each table before the tables are merged, so a later table decides
    /// it under either.
    pub(crate) fn last_value<'t>(
        &self,
        tables: impl DoubleEndedIterator<Item = &'t String>,
        field: &str,
    ) -> Option<Json> {
        const A: [&str; 2] = [EXACT_OPAQUE_FIELD, CHANNEL_GUARD_A];
        let one = [field];
        let names: &[&str] = if A.contains(&field) { &A } else { &one };
        let held = |t: &'t String| names.iter().find_map(|f| self.exact_value(t, f));
        tables.rev().find_map(held)
    }

    /// `field` in the table spelled exactly `table`; `file_value` would look on in another table where that one is gone. A
    /// table with nothing in it sets nothing, so it is no value either.
    pub(crate) fn exact_value(&self, table: &str, field: &str) -> Option<Json> {
        fn sets(v: &Json) -> bool {
            match v {
                Json::Object(o) => o.values().any(sets),
                v => !v.is_null(),
            }
        }
        self.has_file_key(table)
            .then(|| self.file_value(table, field))
            .flatten()
            .filter(sets)
    }

    /// Write `field` into the entry of `key`. Text there that can't be used stays, and the value isn't written (Note PV);
    /// the user's own pick of `field` is `RowTables::set`.
    pub fn set_file_value(&mut self, key: &str, field: &str, value: &Json) {
        let table = self.file_table_key(key);
        if self.may_write(table.as_deref().unwrap_or(key), field) {
            self.write_file_value(key, field, value, true);
        }
    }

    /// Whether the entry spelled `table` has nothing at `field` that can't be used.
    fn may_write(&self, table: &str, field: &str) -> bool {
        if self.skips().paths.is_empty() {
            return true;
        }
        let path: Vec<&str> = ["files", table]
            .into_iter()
            .chain(field.split('.'))
            .collect();
        !self.has_skipped(&path)
    }

    /// Note JS7 (N8-s): write `field` into the `[files]` table spelled byte for byte `key`, created under that spelling
    /// when absent: no case, Unicode or extension-less lookup, so no walk over the keys (`set_file_value` resolves the
    /// key as the engine matches it). For a caller that has already chosen the table, as the shared-alpha step does
    /// from its index.
    pub fn set_exact_file_value(&mut self, key: &str, field: &str, value: &Json) {
        if self.may_write(key, field) {
            self.write_file_value(key, field, value, false);
        }
    }

    /// [`Self::set_exact_file_value`] over whatever text stands there.
    pub(crate) fn pick_exact_file_value(&mut self, key: &str, field: &str, value: &Json) {
        self.write_file_value(key, field, value, false);
    }

    fn write_file_value(&mut self, key: &str, field: &str, value: &Json, resolve: bool) {
        if self.write_field(key, field, value, resolve) {
            self.touch_field(field);
        }
    }

    fn write_field(&mut self, key: &str, field: &str, value: &Json, resolve: bool) -> bool {
        self.places = None;
        if self.read_only() {
            return false;
        }
        let Some(v) = json_to_toml(value) else {
            return false;
        };
        let parts: Vec<&str> = field.split('.').collect();
        let (last, path) = parts.split_last().expect("split yields one part at least");
        let mut homeless = String::new();
        let written = (|| {
            let mut t = self.entry_mut_as(key, resolve)?;
            if let [table] = path {
                name_list(t, table);
                let inline = t.get_mut(table).and_then(Item::as_inline_table_mut);
                if let Some(t) = inline.filter(|t| !t.contains_key(last)) {
                    set_key(t, last, v);
                    return Some(());
                }
            }
            for part in path {
                t = sub_table(t, part, dotted_table)?;
            }
            set_value_or(t, last, v, &mut homeless);
            Some(())
        })();
        if written.is_some() {
            if !self.skips.get_mut().paths.is_empty() || !homeless.is_empty() {
                let found = resolve.then(|| self.file_table_key(key)).flatten();
                let table = found.unwrap_or_else(|| key.to_owned());
                let at: Vec<&str> = ["files", &table].into_iter().chain(parts).collect();
                above_inline(self.f.doc.as_table_mut(), &at, &homeless);
                self.skips.get_mut().forget(&at);
            }
            return true;
        }
        // A field path ran into a non-table: do not leave the entry we just created behind.
        let left = if resolve {
            self.entry(key)
        } else {
            self.files()
                .and_then(|f| f.get(key))
                .and_then(Item::as_table_like)
        };
        if left.is_some_and(|t| t.is_empty()) {
            self.drop_entry(key);
        }
        false
    }

    /// Remove `field` from the entry of `key`. Text there that can't be used stays (Note PV); the user's own reset of
    /// `field` is `RowTables::reset`.
    pub fn clear_file_value(&mut self, key: &str, field: &str) {
        if self.remove_field(key, field) {
            self.touch_removed(field);
        }
    }

    fn remove_field(&mut self, key: &str, field: &str) -> bool {
        let Some(table) = self.file_table_key(key).filter(|_| !self.read_only()) else {
            return false;
        };
        self.remove_in(&table, field, false) || self.drop_empty(&table)
    }

    /// Remove `field` from the `[files]` table spelled byte for byte `table`, which goes when that leaves it empty. `own`:
    /// whatever its text is.
    fn remove_in(&mut self, table: &str, field: &str, own: bool) -> bool {
        let path: Vec<&str> = ["files", table]
            .into_iter()
            .chain(field.split('.'))
            .collect();
        let files = self.f.doc.get_mut("files");
        // Not `Item::get_mut`, which leaves an empty place for a table that isn't there.
        let files = files.and_then(Item::as_table_like_mut);
        let entry = files.and_then(|files| files.get_mut(table)?.as_table_like_mut());
        if let Some(t) =
            entry.filter(|t| field.starts_with("mips.") && field_value(*t, field).is_some())
        {
            if name_list(t, "mips") {
                self.places = None;
            }
        }
        if own {
            self.take_own(&path, 1)
        } else {
            self.take_out(&path, 1)
        }
    }

    fn drop_empty(&mut self, table: &str) -> bool {
        self.entry(table).is_some_and(|t| t.is_empty()) && self.drop_entry(table)
    }

    /// The user's own reset of `field` in the `[files]` table spelled byte for byte `table`, whatever its text is.
    pub(crate) fn clear_field_in(&mut self, table: &str, field: &str) {
        if !self.read_only() && (self.remove_in(table, field, true) || self.drop_empty(table)) {
            self.touch_removed(field);
        }
    }

    /// Note JS7 (N8-k): remove `field` from the `[files]` table spelled byte for byte `key`, and only while it holds
    /// `want`: the check and the removal are one operation on that one table, with no case, Unicode or extension-less
    /// fallback (`clear_file_value` resolves the key as the engine matches it). The table goes when that leaves it
    /// empty. True when it removed the value.
    pub fn clear_exact_file_value(&mut self, key: &str, field: &str, want: &Json) -> bool {
        if self.read_only() {
            return false;
        }
        let held = self
            .files()
            .and_then(|files| files.get(key)?.as_table_like())
            .and_then(|entry| field_value(entry, field));
        if held.as_ref() != Some(want) || !self.remove_in(key, field, false) {
            return false;
        }
        self.touch_removed(field);
        true
    }

    /// The `[files]` table spelled byte for byte `key`, as text (N8-k's read-back of the tables a clear must leave).
    pub fn exact_file_entry_text(&self, key: &str) -> Option<String> {
        self.files()?.get(key).map(|i| i.to_string())
    }

    /// Every value in `key`'s entry by its dotted field name (`cubemap.yaw`), as `file_value` reads it. A key with a dot in
    /// it is no part of such a name.
    pub fn entry_fields(&self, key: &str) -> BTreeMap<String, Json> {
        fn walk(skips: &Skips, path: &mut Vec<String>, v: Json, out: &mut BTreeMap<String, Json>) {
            if path.last().is_some_and(|k| k.contains('.')) {
                return;
            }
            if let Json::Object(o) = v {
                for (k, v) in o {
                    path.push(k);
                    walk(skips, path, v, out);
                    path.pop();
                }
                return;
            }
            let at: Vec<&str> = path.iter().map(String::as_str).collect();
            if let Some(v) = usable(skips, &at, v) {
                out.insert(path[2..].join("."), v);
            }
        }
        let mut out = BTreeMap::new();
        let Some(table) = self.file_table_key(key) else {
            return out;
        };
        let skips = self.skips();
        let mut path = vec!["files".to_string(), table];
        for (k, item) in self.entry(key).into_iter().flat_map(|t| t.iter()) {
            let listed = (k == "mips")
                .then(|| listed_mips(self.entry(key)?))
                .flatten();
            if let Some(v) = listed.or_else(|| item_json(item)) {
                path.push(k.to_string());
                walk(&skips, &mut path, v, &mut out);
                path.pop();
            }
        }
        out
    }

    /// [`Self::entry_fields`] of all of the file `key`'s own tables.
    pub(crate) fn own_fields(&self, key: &str) -> BTreeMap<String, Json> {
        self.fields_of(&self.own_tables(key), |t| self.entry_fields(t))
    }

    /// What the engine reads for the file `key` in all the tables that match it. The guard's A has one name here, as in
    /// `last_value`.
    pub(crate) fn applied_fields(&self, key: &str) -> BTreeMap<String, Json> {
        self.fields_of(&self.applied_tables(key), |t| self.named_fields(t))
    }

    /// [`Self::entry_fields`] with one name for the guard's A.
    pub(crate) fn named_fields(&self, key: &str) -> BTreeMap<String, Json> {
        let mut fields = self.entry_fields(key);
        if let Some(a) = fields.remove(CHANNEL_GUARD_A) {
            fields.entry(EXACT_OPAQUE_FIELD.into()).or_insert(a);
        }
        fields
    }

    /// The tables that match the file `key`, in the order the engine applies them.
    fn applied_tables(&self, key: &str) -> Vec<String> {
        let mut all = self.matching_file_keys(key);
        all.sort_unstable();
        all
    }

    /// The fields of `tables`, as `read` gives them: one as the last of them has it, `allow` as they have it together.
    fn fields_of(
        &self,
        tables: &[String],
        read: impl Fn(&str) -> BTreeMap<String, Json>,
    ) -> BTreeMap<String, Json> {
        let mut out = BTreeMap::new();
        for table in tables {
            for (f, v) in read(table) {
                match (out.get_mut(&f), &v) {
                    (Some(Json::Array(had)), Json::Array(more)) if f == "allow" => {
                        had.extend(more.iter().cloned());
                    }
                    _ => {
                        out.insert(f, v);
                    }
                }
            }
        }
        out
    }

    /// Repeat on each of `to`, in the tables that decide there, what changed in what the engine reads for `from` since it was
    /// `before` (its `applied_fields` then); in `allow`, the codes that came and went. A file with text that can't be used in
    /// a table of its own is left alone (Note PV).
    pub fn copy_entry_changes(
        &mut self,
        from: &str,
        before: &BTreeMap<String, Json>,
        to: &[String],
    ) {
        let after = self.applied_fields(from);
        if after == *before {
            return;
        }
        let changed: Vec<&str> = (before.keys())
            .chain(after.keys().filter(|f| !before.contains_key(*f)))
            .filter(|f| *f != "allow" && before.get(*f) != after.get(*f))
            .map(String::as_str)
            .collect();
        let own = self.own_tables(from);
        let set = |f: &&str| self.last_value(own.iter(), f).is_some();
        let mut gone: Vec<&str> = changed.iter().copied().filter(|f| !set(f)).collect();
        if gone.contains(&EXACT_OPAQUE_FIELD) {
            gone.push(CHANNEL_GUARD_A);
        }
        let codes = |of: &BTreeMap<String, Json>| codes_of(of.get("allow"));
        let (was, now) = (codes(before), codes(&after));
        for k in to {
            let own = self.own_tables(k);
            if own.iter().any(|t| self.has_skipped(&["files", t])) {
                continue;
            }
            clear_own(self, &own, &gone);
            for f in &changed {
                let Some(v) = after.get(*f) else { continue };
                let tables = self.applied_tables(k);
                if self.last_value(tables.iter(), f).as_ref() == Some(v) {
                    continue;
                }
                if let Ok(t) = deciding(self, k, f, false) {
                    self.set_exact_file_value(&t, f, v);
                    if *f == EXACT_OPAQUE_FIELD {
                        // The engine refuses a table with two values for it.
                        clear_own(self, &[t], &[CHANNEL_GUARD_A]);
                    }
                }
            }
            let mut codes = self.allow(k);
            let had = codes.len();
            codes.extend(now.difference(&was));
            if codes.len() != had {
                self.set_allow(k, &codes);
            }
            for t in &own {
                let mut codes = self.allow(t);
                let had = codes.len();
                codes.retain(|c| now.contains(c) || !was.contains(c));
                if codes.len() != had {
                    self.set_allow(t, &codes);
                }
            }
        }
    }

    pub fn allow(&self, key: &str) -> BTreeSet<Code> {
        codes_of(self.file_value(key, "allow").as_ref())
    }

    /// Whether the entry an edit of `key` would write has an `allow` that no code can be added to in place.
    pub(crate) fn allow_is_no_list(&self, key: &str) -> bool {
        let allow = self.entry(key).and_then(|t| t.get("allow"));
        allow.is_some_and(|i| !i.is_array())
    }

    /// Make the usable codes of `key`'s `allow` be `codes`, one by one: an element that is no code stays, and so does an
    /// `allow` that is no list (Note PV).
    pub fn set_allow(&mut self, key: &str, codes: &BTreeSet<Code>) {
        if self.read_only() {
            return;
        }
        let table = self.file_table_key(key).unwrap_or_else(|| key.to_owned());
        let path = ["files", table.as_str(), "allow"];
        let no_list = self.allow_is_no_list(&table);
        let Some(Node::Array(list)) = node_at(self.f.doc.as_table_mut(), &path) else {
            if !codes.is_empty() && !no_list {
                let list: Vec<Json> = codes.iter().map(|c| Json::from(c.as_str())).collect();
                self.set_file_value(key, "allow", &Json::Array(list));
            }
            return;
        };
        let code = |v: &Value| v.as_str().and_then(Code::parse);
        for i in (0..list.len()).rev() {
            let gone = list.get(i).and_then(code);
            if gone.is_some_and(|c| !codes.contains(&c)) {
                remove_element(list, i);
            }
        }
        for c in codes {
            if !list.iter().any(|v| code(v) == Some(*c)) {
                let codes: Vec<_> = list.iter().map(code).collect();
                let after = codes.iter().rposition(|x| x.is_some_and(|x| x < *c));
                let before = codes.iter().position(|x| x.is_some_and(|x| x > *c));
                let at = after.map(|i| i + 1).or(before).unwrap_or(codes.len());
                insert_element(list, at, Value::from(c.as_str()));
            }
        }
        let unusable: Vec<usize> = (0..list.len())
            .filter(|i| list.get(*i).and_then(code).is_none())
            .collect();
        if list.is_empty() {
            return self.clear_file_value(key, "allow");
        }
        let skips = self.skips.get_mut();
        if !skips.paths.is_empty() {
            // The positions moved.
            skips.forget(&path);
            for i in unusable {
                let at = path.iter().map(|s| s.to_string());
                let place = at.chain([i.to_string()]).collect();
                Arc::make_mut(&mut skips.paths).insert(place);
            }
        }
        self.touch();
    }

    /// F3b: the path file `key` is read as: the first of its `[inputs]` aliases the engine takes (Note NW3), or the
    /// first one when it takes none, so a refused alias still shows.
    // shortcut: an alias refused because another file has that name counts as taken here; `AppModel::read_as_of` asks the
    // engine.
    pub fn read_as(&self, key: &str) -> Option<String> {
        self.read_as_first(key).map(|(alias, _)| alias)
    }

    /// [`Self::read_as`], and whether another key names the file too.
    pub(crate) fn read_as_first(&self, key: &str) -> Option<(String, bool)> {
        let rev = self.f.rev;
        if self.alias_cache.borrow().0 != Some(rev) {
            alias_walked();
            let mut index = AliasIndex::new();
            for (k, a) in self.read_as_all() {
                index.entry(k.to_lowercase()).or_default().push((k, a.path));
            }
            *self.alias_cache.borrow_mut() = (Some(rev), index);
        }
        let cache = self.alias_cache.borrow();
        if cache.1.is_empty() {
            return None;
        }
        let found = keys_of(&cache.1, key);
        let used = (found.iter()).find(|(_, a)| !engine::discover::read_as_refused(a, key));
        let alias = used.or(found.first())?.1.clone();
        Some((alias, found.len() > 1))
    }

    /// The `[inputs]` alone, to try names on.
    pub(crate) fn inputs_copy(&self) -> ProjectDoc {
        let mut doc = DocumentMut::new();
        if let Some(inputs) = self.f.doc.get("inputs") {
            doc.insert("inputs", inputs.clone());
        }
        let mut p = Self::from_snapshot("").expect("no text is TOML");
        p.f = TomlFile::trial(doc);
        p
    }

    /// Whether the part of a rename that is in this file differs from what the file has: the `[inputs]` names, and the
    /// set ids of the Also export opt-outs.
    pub(crate) fn names_unsaved(&self) -> bool {
        let names = |p: &Self| (p.read_as_all(), p.with_export_config(|c| c.skip.clone()));
        Self::from_snapshot(&self.f.saved_text).is_none_or(|saved| names(&saved) != names(self))
    }

    /// Every `[inputs]` alias, by the key as written: the table the engine validates all at once.
    pub fn read_as_all(&self) -> BTreeMap<String, engine::presets::ReadAs> {
        let Some(t) = self.f.doc.get("inputs").and_then(Item::as_table_like) else {
            return BTreeMap::new();
        };
        t.iter()
            .filter_map(|(k, v)| {
                let path = v.get("as")?.as_str()?.to_string();
                Some((k.to_string(), engine::presets::ReadAs { path }))
            })
            .collect()
    }

    /// The `[inputs]` keys by their lower-case spelling, each with its alias, `None` for one that is no text.
    pub(crate) fn input_keys(&self) -> AliasKeys {
        alias_walked();
        let mut keys = AliasKeys::new();
        let table = self.f.doc.get("inputs").and_then(Item::as_table_like);
        for (k, v) in table.into_iter().flat_map(TableLike::iter) {
            let alias = v.get("as").and_then(Item::as_str).map(str::to_string);
            let same = keys.entry(k.to_lowercase()).or_default();
            same.push((k.to_string(), alias));
        }
        keys
    }

    /// F3b: set file `key`'s alias to `alias`, on the key the engine reads for it, or with `None` remove every key that
    /// names the file. Only for a file that shares no key: `AppModel::alias_edits` knows the others.
    pub fn set_read_as(&mut self, key: &str, alias: Option<&str>) {
        let keys = self.input_keys();
        let found = keys_of(&keys, key);
        let taken = |a: &String| !engine::discover::read_as_refused(a, key);
        let used = found.iter().find(|(_, a)| a.as_ref().is_some_and(taken));
        let name = used.or(found.first()).map_or(key, |(k, _)| k);
        let edit = match alias {
            Some(a) => AliasEdit {
                write: Some((name.to_string(), a.to_string())),
                ..AliasEdit::default()
            },
            None => AliasEdit {
                drop: found.iter().map(|(k, _)| k.clone()).collect(),
                ..AliasEdit::default()
            },
        };
        self.edit_aliases(&[edit]);
    }

    /// Makes `edits`, whose keys are those of [`Self::input_keys`], or new ones. An empty `[inputs]` goes too.
    pub(crate) fn edit_aliases(&mut self, edits: &[AliasEdit]) {
        if self.read_only() {
            return;
        }
        let mut changed = false;
        for e in edits {
            if let Some((name, alias)) = &e.write {
                changed |= self.write_alias(name, alias).is_some();
            }
            for name in &e.drop {
                self.take_alias(name);
                changed = true;
            }
        }
        if changed {
            self.touch();
        }
    }

    /// Writes `alias` to the `[inputs]` key `name`; `None` where there is no place for it.
    fn write_alias(&mut self, name: &str, alias: &str) -> Option<()> {
        self.places = None;
        let inputs = own_table(self.f.doc.as_table_mut(), "inputs", || {
            let mut t = Table::new();
            t.set_implicit(true);
            Item::Table(t)
        })?;
        let entry = own_table(inputs, name, || Item::Table(Table::new()))?;
        let mut homeless = String::new();
        set_value_or(entry, "as", Value::from(alias), &mut homeless);
        let at = ["inputs", name, "as"];
        above_inline(self.f.doc.as_table_mut(), &at, &homeless);
        Some(())
    }

    /// Takes the alias from the `[inputs]` key `name`: another key of the entry goes only with an entry that is then empty.
    fn take_alias(&mut self, name: &str) {
        let entry = self.f.doc["inputs"].get(name);
        let whole = entry
            .and_then(Item::as_table_like)
            .is_none_or(TableLike::is_empty);
        let path = ["inputs", name, "as"];
        self.take_own(&path[..if whole { 2 } else { 3 }], 0);
    }

    pub fn file_keys(&self) -> Vec<String> {
        walked();
        self.files()
            .map(|t| t.iter().map(|(k, _)| k.to_string()).collect())
            .unwrap_or_default()
    }

    /// Whether `[files]` has an entry spelled exactly `key` (as `file_keys` lists it), without copying the keys.
    pub fn has_file_key(&self, key: &str) -> bool {
        self.files().is_some_and(|t| t.contains_key(key))
    }

    /// All of `moves` at once, so two entries can swap keys. Each stays as it is written, with its comments. Those with
    /// one new key become one entry, with the fields and the comments of all; the caller has seen to it that no two of
    /// them set a field differently (`pack_fills::clash`).
    // shortcut: an entry that is an inline table goes to the end of `[files]`; rebuild the table in order if that bothers
    // someone.
    pub(crate) fn move_file_entries(&mut self, moves: &[EntryMove]) {
        if self.read_only() || moves.is_empty() {
            return;
        }
        let mut keys = HashSet::new();
        let (moves, more): (Vec<_>, Vec<_>) = moves.iter().partition(|m| keys.insert(&m.to));
        let more: Vec<_> = (more.into_iter())
            .map(|m| (m, self.named_fields(&m.from)))
            .collect();
        let files = self.f.doc.get_mut("files");
        let Some(files) = files.and_then(Item::as_table_like_mut) else {
            return;
        };
        let mut comments = vec![];
        for (m, _) in more.iter().filter(|(m, _)| !m.copy) {
            let mut lines = String::new();
            take_comments(files, &m.from, &mut lines);
            files.remove(&m.from);
            comments.push((&m.to, lines));
        }
        let mut taken = vec![];
        for m in moves {
            let key = files.key(&m.from).cloned();
            let item = if m.copy {
                files.get(&m.from).cloned()
            } else {
                files.remove(&m.from)
            };
            taken.extend(key.zip(item).map(|entry| (entry, &m.to)));
        }
        for ((key, item), to) in taken {
            files.insert(to, item);
            if let Some(mut k) = files.key_mut(to) {
                k.leaf_decor_mut().clone_from(key.leaf_decor());
                k.dotted_decor_mut().clone_from(key.dotted_decor());
            }
        }
        self.drop_key_index();
        for (m, fields) in more {
            let has = self.named_fields(&m.to);
            for (f, v) in fields.iter().filter(|(f, _)| !has.contains_key(*f)) {
                self.write_field(&m.to, f, v, false);
            }
        }
        for (key, lines) in comments.iter().filter(|(_, lines)| !lines.is_empty()) {
            let doc = self.f.doc.as_table_mut();
            if above_inline(doc, &["files", key], lines) {
                continue;
            }
            let entry = doc.get_mut("files").and_then(|f| f.get_mut(key));
            if let Some(t) = entry.and_then(Item::as_table_mut) {
                above_table(t, lines);
            }
        }
        self.touch();
    }

    pub fn remove_file_entry(&mut self, key: &str) {
        if self.read_only() {
            return;
        }
        if self.drop_entry(key) {
            let places = self.places.take();
            self.touch();
            self.places = places;
        }
    }

    /// Clear every field of `key`'s entry but `keep`. Those stay as written in the table that holds them: written back
    /// after the entry is gone, they would land in another table that names the file (its stem's). So does text that can't
    /// be used, which nobody asked to reset (Note PV).
    pub(crate) fn reset_file_entry(&mut self, key: &str, keep: &[&str]) {
        let Some(table) = self.file_table_key(key) else {
            return;
        };
        if !self.entry_has_skipped(&table) && !keep.iter().any(|f| self.written(&table, f)) {
            return self.remove_file_entry(&table);
        }
        for (f, v) in self.entry_fields(&table) {
            if !keep.contains(&f.as_str()) {
                self.clear_exact_file_value(&table, &f, &v);
            }
        }
    }

    /// `[export]` (Track A, TA9), the default when absent or when the engine can't use the document.
    pub fn export_config(&self) -> ExportConfig {
        self.with_export_config(|c| {
            #[cfg(test)]
            SKIPPED_IDS_COPIED.with(|n| n.set(n.get() + c.skip.len()));
            c.clone()
        })
    }

    pub(crate) fn with_export_config<T>(&self, read: impl FnOnce(&ExportConfig) -> T) -> T {
        static NONE: std::sync::LazyLock<ExportConfig> = std::sync::LazyLock::new(Default::default);
        let reading = self.reading();
        read(
            reading
                .as_ref()
                .ok()
                .and_then(|(c, _)| c.export.as_ref())
                .unwrap_or(&NONE),
        )
    }

    /// Make `[export]` say `cfg`: only the settings that differ from what the engine reads there now are written, each in
    /// its place, so whatever else stands in the table stays (Note PV). One set to its default is removed, so a tick does
    /// not freeze today's recipe defaults into the file (CN60). No edit when nothing changes.
    pub fn set_export_config(&mut self, cfg: &ExportConfig) {
        // An earlier write of the same step can have spoiled the document: `cfg` then comes from the defaults.
        if self.read_only() || self.reading().is_err() || self.export_config() == *cfg {
            return;
        }
        let json = |c: &ExportConfig| serde_json::to_value(c).unwrap_or_default();
        let (now, new) = (json(&self.export_config()), json(cfg));
        let default = json(&ExportConfig::default());
        let (now, new, default) = (leaves(&now), leaves(&new), leaves(&default));
        for path in now.keys().chain(new.keys()).collect::<BTreeSet<_>>() {
            let v = new.get(path);
            if now.get(path) == v {
                continue;
            }
            let full: Vec<&str> = ["export"].iter().chain(path).copied().collect();
            let own = v.filter(|v| default.get(path) != Some(v));
            let Some(v) = own.and_then(|v| json_to_toml(v)) else {
                self.take_own(&full, 0);
                continue;
            };
            let (key, tables) = path.split_last().expect("a leaf has a key");
            let table = || Item::Table(Table::new());
            self.places = None;
            let mut at = own_table(self.f.doc.as_table_mut(), "export", table);
            for t in tables {
                at = at.and_then(|a| own_table(a, t, table));
            }
            if let Some(at) = at {
                let mut homeless = String::new();
                set_value_or(at, key, v, &mut homeless);
                above_inline(self.f.doc.as_table_mut(), &full, &homeless);
                self.skips.get_mut().forget(&full);
            }
        }
        self.touch();
    }

    /// C2 (TA9): leave set `set_id` out of Vanilla and CM (`on`), or put it back.
    pub fn set_skip_also(&mut self, set_id: &str, on: bool) {
        let mut c = self.export_config();
        c.skip.retain(|s| !engine::sets::same_id(s, set_id));
        if on {
            c.skip.push(set_id.to_string());
        }
        self.set_export_config(&c);
    }

    /// TA31: a renamed set keeps its opt-out.
    pub fn rename_skip_also(&mut self, old: &str, new: &str) {
        self.rename_skips_also(&[(old.to_string(), new.to_string())]);
    }

    /// TA31 for a whole mapping: each `[export] skip` element moves at most once, by the first pair whose `from` it
    /// matches (a chain `a -> b`, `b -> c` leaves `a` on `b`). The matching elements are replaced in place, keeping
    /// their decor, so the table's comments survive; the document is touched only when one changed.
    pub fn rename_skips_also(&mut self, map: &[(String, String)]) {
        if self.read_only() || map.is_empty() || self.has_skipped(&["export", "skip"]) {
            return;
        }
        let Some(skip) = self
            .f
            .doc
            .get_mut("export")
            .and_then(Item::as_table_like_mut)
            .and_then(|t| t.get_mut("skip"))
            .and_then(Item::as_array_mut)
        else {
            return;
        };
        let mut changed = false;
        for v in skip.iter_mut() {
            let Some(to) = v.as_str().and_then(|s| {
                map.iter()
                    .find(|(from, _)| engine::sets::same_id(s, from))
                    .map(|(_, to)| to)
            }) else {
                continue;
            };
            let mut moved = Value::from(to.as_str());
            *moved.decor_mut() = v.decor().clone();
            *v = moved;
            changed = true;
        }
        if changed {
            self.touch();
        }
    }

    pub fn changed_on_disk(&self) -> bool {
        self.f.changed_on_disk()
    }

    /// Write the document (atomically: a temporary file, then rename). One the engine refuses is never written.
    pub fn save(&mut self, force: bool) -> Result<(), SaveError> {
        self.check();
        if self.read_only() {
            return Err(SaveError::ReadOnly);
        }
        self.f.save(force)?;
        self.saved_skipped = self.skip_paths();
        self.type_alpha_edit = None;
        Ok(())
    }
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static KEY_WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static ALIAS_WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static DOC_TEXTS: std::cell::Cell<[usize; 2]> = const { std::cell::Cell::new([0; 2]) };
    static CONFIG_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Tests (Note PB5): how many times this thread has written out and parsed the whole of `sdc.toml` (`ProjectDoc::read` and
/// `take_at`).
#[cfg(feature = "test-hooks")]
pub fn config_parses() -> usize {
    CONFIG_PARSES.with(std::cell::Cell::get)
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static PLACE_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many tables and places were visited on this thread to find where a removal's comments go (tests only).
#[cfg(feature = "test-hooks")]
pub fn place_visits() -> usize {
    PLACE_VISITS.with(std::cell::Cell::get)
}

/// Tests (Note PB5): how many whole-document texts this thread has made to compare an edited document with the saved one:
/// of `sdc.toml`, of `sdc-project.toml`.
#[cfg(feature = "test-hooks")]
pub fn doc_texts() -> [usize; 2] {
    DOC_TEXTS.with(std::cell::Cell::get)
}

/// Tests (Note NW3): how many times this thread has read a document's `[inputs]` keys.
#[cfg(feature = "test-hooks")]
pub fn alias_walks() -> usize {
    ALIAS_WALKS.with(std::cell::Cell::get)
}

fn alias_walked() {
    #[cfg(feature = "test-hooks")]
    ALIAS_WALKS.with(|c| c.set(c.get() + 1));
}

/// Tests (Note JS7, N8-o, N8-s): how many times this thread has walked a document's `[files]` keys: a `file_keys` call,
/// or the key index built by a lookup that missed the exact spelling. `[inputs]` lookups are not counted.
#[cfg(feature = "test-hooks")]
pub fn key_walks() -> usize {
    KEY_WALKS.with(std::cell::Cell::get)
}

/// Count one walk of the `[files]` keys (tests only; nothing in a build without `test-hooks`).
fn walked() {
    #[cfg(feature = "test-hooks")]
    KEY_WALKS.with(|c| c.set(c.get() + 1));
}

/// The settings of `entry`'s `mips` by name, when it is written as a list (Note RC7).
fn listed_mips(entry: &dyn TableLike) -> Option<Json> {
    let mips = entry.get("mips").filter(|i| i.is_array())?;
    engine::config_clean::named_list("mips", &toml_to_json(mips)?)
}

/// The names of the settings in `item`, where it is a mip setting `key` written as a list (Note RC7).
fn named_keys(key: &str, item: &Item) -> Option<&'static [&'static str]> {
    let field = match key {
        "mips" => key,
        "alpha_filter" => "mips.alpha_filter",
        _ => return None,
    };
    let list = item.is_array().then(|| toml_to_json(item))??;
    engine::config_clean::list_keys(field, &list)
}

/// Writes `t`'s mip setting `key` by name where it is such a list, so that an edit of one setting in it keeps the others:
/// each keeps its spelling and the text around it, comments included. `true` where it was one.
pub(crate) fn name_list(t: &mut dyn TableLike, key: &str) -> bool {
    let Some(item) = t.get_mut(key) else {
        return false;
    };
    let (Some(keys), Some(list)) = (named_keys(key, item), item.as_array()) else {
        return false;
    };
    fn text(raw: Option<&RawString>) -> &str {
        raw.and_then(RawString::as_str).unwrap_or_default()
    }
    let settings = keys.iter().zip(list).map(|(key, v)| {
        let (before, after) = (text(v.decor().prefix()), text(v.decor().suffix()));
        let before = if before.is_empty() { " " } else { before };
        format!("{before}{key} = {}{after}", bare_text(v))
    });
    let settings: Vec<String> = settings.collect();
    let comma = if list.trailing_comma() { "," } else { "" };
    let end = text(Some(list.trailing()));
    let mut named = format!("v = {{{}{comma}{end}", settings.join(","));
    if !named.ends_with(char::is_whitespace) {
        named.push(' ');
    }
    named.push('}');
    let doc = named.parse::<DocumentMut>().ok();
    if let Some(Ok(mut v)) = doc.and_then(|mut d| Some(d.remove("v")?.into_value())) {
        *v.decor_mut() = list.decor().clone();
        *item = Item::Value(v);
        return true;
    }
    false
}

fn field_value(entry: &dyn TableLike, field: &str) -> Option<Json> {
    if let Some(key) = field.strip_prefix("mips.") {
        if let Some(mips) = listed_mips(entry) {
            return mips.get(key).cloned();
        }
    }
    let mut parts = field.split('.');
    let mut item = entry.get(parts.next()?)?;
    for part in parts {
        item = item.get(part)?;
    }
    toml_to_json(item)
}

/// `v`, read at `path`, without what is on the list (Note PV).
fn usable(skips: &Skips, path: &[&str], v: Json) -> Option<Json> {
    if skips.at_or_above(path) {
        return None;
    }
    let Json::Array(mut list) = v else {
        return skips.inside(path).next().is_none().then_some(v);
    };
    let gone: Vec<usize> = skips
        .inside(path)
        .filter_map(|p| p.get(path.len())?.parse().ok())
        .collect();
    let all = !gone.is_empty() && gone.len() == list.len();
    let mut i = 0;
    list.retain(|_| {
        i += 1;
        !gone.contains(&(i - 1))
    });
    (!all).then_some(Json::Array(list))
}

fn codes_of(allow: Option<&Json>) -> BTreeSet<Code> {
    let list = allow.and_then(Json::as_array).into_iter().flatten();
    list.filter_map(|c| c.as_str().and_then(Code::parse))
        .collect()
}

/// What a settings path walks through: its keys name a table's settings or a list's positions.
enum Node<'a> {
    Table(&'a mut dyn TableLike),
    Tables(&'a mut ArrayOfTables),
    Array(&'a mut Array),
}

fn node_at<'a>(root: &'a mut dyn TableLike, path: &[&str]) -> Option<Node<'a>> {
    path.iter()
        .try_fold(Node::Table(root), |node, key| match node {
            Node::Table(t) => Some(match t.get_mut(key)? {
                Item::ArrayOfTables(a) => Node::Tables(a),
                Item::Value(Value::Array(a)) => Node::Array(a),
                i => Node::Table(i.as_table_like_mut()?),
            }),
            Node::Tables(a) => Some(Node::Table(a.get_mut(key.parse().ok()?)?)),
            Node::Array(a) => {
                let t = a.get_mut(key.parse().ok()?)?.as_inline_table_mut()?;
                Some(Node::Table(t))
            }
        })
}

/// The inline table that the table keys `path` lead to.
fn inline_at<'a>(root: &'a mut Table, path: &[&str]) -> Option<&'a mut InlineTable> {
    let (first, rest) = path.split_first()?;
    let item = rest
        .iter()
        .try_fold(root.get_mut(first)?, |i, k| i.get_mut(*k))?;
    item.as_inline_table_mut()
}

impl Node<'_> {
    fn len(&self) -> usize {
        match self {
            Node::Table(t) => t.len(),
            Node::Tables(a) => a.len(),
            Node::Array(a) => a.len(),
        }
    }

    fn has(&self, key: &str) -> bool {
        match self {
            Node::Table(t) => t.contains_key(key),
            _ => key.parse().is_ok_and(|i: usize| i < self.len()),
        }
    }

    /// Whether [`Self::take_comments`] would find any, without a copy of the document.
    fn commented(&self, key: &str) -> bool {
        fn beside(d: &Decor) -> bool {
            let around = [d.prefix(), d.suffix()].into_iter().flatten();
            around
                .filter_map(RawString::as_str)
                .any(|s| s.contains('#'))
        }
        fn table(t: &Table) -> bool {
            beside(t.decor()) || t.iter().any(|(k, _)| under(t, k))
        }
        fn under(t: &dyn TableLike, key: &str) -> bool {
            t.key(key).is_some_and(|k| beside(k.leaf_decor()))
                || match t.get(key) {
                    Some(Item::Value(v)) => {
                        let mut inner = String::new();
                        inner_comments(v, &mut inner);
                        beside(v.decor()) || !inner.is_empty()
                    }
                    Some(Item::Table(t)) => table(t),
                    Some(Item::ArrayOfTables(a)) => a.iter().any(table),
                    Some(Item::None) | None => false,
                }
        }
        match self {
            Node::Table(t) => under(*t, key),
            Node::Tables(a) => {
                let t = key.parse().ok().and_then(|i| a.get(i));
                t.is_some_and(table)
            }
            // `remove_element` moves them.
            Node::Array(_) => false,
        }
    }

    fn take_comments(self, key: &str, out: &mut String) {
        match self {
            Node::Table(t) => take_comments(t, key, out),
            Node::Tables(a) => {
                if let Some(t) = key.parse().ok().and_then(|i| a.get_mut(i)) {
                    take_table_comments(t, out);
                }
            }
            Node::Array(_) => {}
        }
    }

    fn remove(self, key: &str) {
        match (self, key.parse()) {
            (Node::Table(t), _) => {
                t.remove(key);
            }
            (Node::Tables(a), Ok(i)) => {
                a.remove(i);
            }
            (Node::Array(a), Ok(i)) => remove_element(a, i),
            _ => {}
        }
    }
}

/// What stays of `gone` in the text, where `before` stood before it: the comments above, in and beside it, if any.
fn left_by(gone: &Value, before: &str) -> Option<String> {
    let suffix = gone.decor().suffix().and_then(RawString::as_str);
    let mut beside = suffix.unwrap_or_default().to_owned();
    let mut inner = String::new();
    inner_comments(gone, &mut inner);
    if !inner.is_empty() {
        beside.push(' ');
        beside.push_str(&inner);
    }
    let any = before.contains('#') || beside.contains('#');
    any.then(|| format!("{before}{beside}"))
}

/// [`set_value`] in an inline table that is edited in place. A new key gets a line of its own in a table written so, and the
/// comment beside the last one stays there.
pub(crate) fn set_key(t: &mut InlineTable, key: &str, mut v: Value) {
    let new = !t.contains_key(key);
    if new && t.trailing_comma() {
        // Else it gets the blank that belongs before a closing brace.
        *v.decor_mut() = Decor::new(" ", "");
    }
    let prefix = |k: &toml_edit::Key| Some(k.leaf_decor().prefix()?.as_str()?.to_owned());
    let first = t.iter().next().and_then(|(k, _)| prefix(t.key(k)?));
    let indent = first.and_then(|p| Some(p.rsplit_once('\n')?.1.to_owned()));
    set_value(t, key, v);
    let after = t.trailing().as_str().unwrap_or_default().to_owned();
    let Some((beside, rest)) = after.split_once('\n').filter(|_| new) else {
        return;
    };
    if let Some(mut k) = t.key_mut(key) {
        let indent = indent.unwrap_or_default();
        k.leaf_decor_mut().set_prefix(format!("{beside}\n{indent}"));
    }
    t.set_trailing(format!("\n{rest}"));
}

/// `key` goes from an inline table that is edited in place, and its comments stay as `remove_element` leaves them. True when
/// it was there.
pub(crate) fn remove_key(t: &mut InlineTable, key: &str) -> bool {
    let Some(gone) = t.get(key) else {
        return false;
    };
    let before = t.key(key).and_then(|k| k.leaf_decor().prefix()?.as_str());
    let kept = left_by(gone, before.unwrap_or_default());
    let Some(kept) = kept else {
        t.remove(key);
        return true;
    };
    // A bulk edit comes here once per texture (Note PB5), so the table is walked only for comments that need a place.
    let visit = |_: &(&str, &Value)| {
        #[cfg(feature = "test-hooks")]
        crate::model::hot(crate::model::Hot::RecordVisits);
    };
    let next = (t.iter().inspect(visit))
        .skip_while(|(k, _)| *k != key)
        .nth(1);
    let next = next.map(|(k, _)| k.to_owned());
    t.remove(key);
    // What follows one that began its line takes its place there, or keeps its own line without a line of blanks above it.
    let joined = |after: &str| {
        let above = kept.trim_end_matches([' ', '\t']).strip_suffix('\n');
        match above {
            // `\r\n` in a file with those line ends.
            Some(above) if after.trim_start_matches('\r').starts_with('\n') => {
                format!("{above}{after}")
            }
            Some(_) => format!("{kept}{}", after.trim_start_matches([' ', '\t'])),
            None => format!("{kept}{after}"),
        }
    };
    match next.and_then(|n| t.key_mut(&n)) {
        Some(mut next) => {
            let after = next.leaf_decor().prefix().and_then(RawString::as_str);
            let after = joined(after.unwrap_or_default());
            next.leaf_decor_mut().set_prefix(after);
        }
        None => {
            let after = joined(t.trailing().as_str().unwrap_or_default());
            t.set_trailing(after);
        }
    }
    true
}

/// Element `i` goes. What stands before an element in the text holds the comment on the line of the one before it, so it
/// stays, before the next.
pub(crate) fn remove_element(list: &mut Array, i: usize) {
    let gone = list.remove(i);
    let text = |raw: Option<&RawString>| raw.and_then(RawString::as_str).unwrap_or("").to_owned();
    let before = text(gone.decor().prefix());
    let kept = if let Some(kept) = left_by(&gone, &before) {
        kept
    } else if i == 0 && !before.contains('\n') {
        // The next one is the first now, and stands where the first stood, unless it has a line of its own.
        let next = list.get_mut(0).map(Value::decor_mut);
        if let Some(next) = next.filter(|d| !text(d.prefix()).contains('\n')) {
            next.set_prefix(before);
        }
        return;
    } else {
        return;
    };
    match list.get_mut(i) {
        Some(next) => {
            let after = text(next.decor().prefix());
            next.decor_mut().set_prefix(kept + &after);
        }
        None => {
            let after = text(Some(list.trailing()));
            list.set_trailing(kept + &after);
        }
    }
}

/// `v` becomes element `i`, on a line of its own in a list written so. The comment beside the element before it stays there.
pub(crate) fn insert_element(list: &mut Array, i: usize, mut v: Value) {
    let text = |raw: Option<&RawString>| raw.and_then(RawString::as_str).unwrap_or("").to_owned();
    let last = i == list.len();
    let after = match list.get(i) {
        Some(next) => text(next.decor().prefix()),
        None => text(Some(list.trailing())),
    };
    let lines = list.iter().map(|e| text(e.decor().prefix()));
    let indent = lines
        .filter_map(|p| p.rsplit_once('\n').map(|(_, indent)| indent.to_owned()))
        .next();
    let (own, rest) = match (after.split_once('\n'), indent) {
        (Some((beside, rest)), indent) if indent.is_some() || beside.contains('#') => {
            let indent = indent.unwrap_or_default();
            (format!("{beside}\n{indent}"), format!("\n{rest}"))
        }
        _ if last => ((if i == 0 { "" } else { " " }).to_owned(), after),
        _ if i == 0 => (after, " ".to_owned()),
        _ => (" ".to_owned(), after),
    };
    if let Some(next) = list.get_mut(i) {
        next.decor_mut().set_prefix(rest);
    } else {
        list.set_trailing(rest);
    }
    v.decor_mut().set_prefix(own);
    list.insert_formatted(i, v);
}

/// Element `from` becomes element `to`, before where it stood. The comments above and beside each element go or stay with
/// it: the one beside an element stands in the text before the next.
fn move_element(list: &mut Array, from: usize, to: usize) {
    let text = |raw: Option<&RawString>| raw.and_then(RawString::as_str).unwrap_or("").to_owned();
    let mut v = list.remove(from);
    let before = text(v.decor().prefix());
    let after = match list.get(from) {
        Some(next) => text(next.decor().prefix()),
        None => text(Some(list.trailing())),
    };
    let lined = before.split_once('\n');
    let (left, above) = lined.unwrap_or(("", &before));
    let (beside, closed) = match after.split_once('\n') {
        Some((beside, rest)) => (beside, format!("{left}\n{rest}")),
        None if left.contains('#') => ("", format!("{left}\n{after}")),
        None => ("", after.clone()),
    };
    match list.get_mut(from) {
        Some(next) => next.decor_mut().set_prefix(closed),
        None => list.set_trailing(closed),
    }
    let here = text(list.get(to).and_then(|e| e.decor().prefix()));
    let (own, rest) = match here.split_once('\n') {
        Some((first, indent)) => {
            // Without a line of its own it takes the indent there, not the comments above the one that stood there.
            let line = indent.rsplit_once('\n').map_or(indent, |(_, line)| line);
            let above = if lined.is_some() { above } else { line };
            (format!("{first}\n{above}"), format!("{beside}\n{indent}"))
        }
        None if above.contains('#') => (format!("{here}\n{above}"), format!("{beside}\n")),
        None if beside.contains('#') => (here, format!("{beside}\n")),
        None => (here, " ".to_owned()),
    };
    if let Some(next) = list.get_mut(to) {
        next.decor_mut().set_prefix(rest);
    }
    v.decor_mut().set_prefix(own);
    list.insert_formatted(to, v);
}

/// Where each header and value of a document stands in its text, in the order the encoder writes them. A removal takes
/// out what goes, so the next one stands where the gone text's comments belong.
#[derive(Default)]
struct Places {
    /// By position in the text: the path, and whether it is a header.
    order: BTreeMap<(isize, usize), (Vec<String>, bool)>,
    /// The position of each path, so all of a table's can be found.
    paths: BTreeMap<Vec<String>, (isize, usize)>,
}

impl Places {
    /// `None` where a table that shows in the text has no position: one added since the parse, or one that only its
    /// values make visible. `toml_edit` writes it behind whatever it walks before it, which a removal can change, and it
    /// goes with its last value.
    fn of(root: &Table) -> Option<Places> {
        let mut out = Places::default();
        out.walk(root, &mut vec![])?;
        Some(out)
    }

    fn add(&mut self, position: isize, path: Vec<String>, header: bool) {
        #[cfg(feature = "test-hooks")]
        PLACE_VISITS.with(|c| c.set(c.get() + 1));
        let at = (position, self.paths.len());
        self.paths.insert(path.clone(), at);
        self.order.insert(at, (path, header));
    }

    /// As `toml_edit` writes a document: the root first, then each table by its position.
    fn walk(&mut self, t: &Table, path: &mut Vec<String>) -> Option<()> {
        if !t.is_dotted() {
            let values = t.get_values();
            let header = !path.is_empty() && !(t.is_implicit() && values.is_empty());
            if header || path.is_empty() {
                let position = if header { t.position()? } else { isize::MIN };
                if header {
                    self.add(position, path.clone(), true);
                }
                for (keys, _) in values {
                    let keys = keys.iter().map(|k| k.get().to_owned());
                    let full = path.iter().cloned().chain(keys).collect();
                    self.add(position, full, false);
                }
            }
        }
        for (key, item) in t {
            path.push(key.to_owned());
            match item {
                Item::Table(t) => self.walk(t, path)?,
                Item::ArrayOfTables(a) => {
                    for (i, t) in a.iter().enumerate() {
                        path.push(i.to_string());
                        self.walk(t, path)?;
                        path.pop();
                    }
                }
                _ => {}
            }
            path.pop();
        }
        Some(())
    }

    /// Takes out `path` and all below it. The position of the first of them.
    fn remove(&mut self, path: &[&str]) -> Option<(isize, usize)> {
        let path: Vec<String> = path.iter().map(|k| k.to_string()).collect();
        let gone: Vec<Vec<String>> = (self.paths.range(path.clone()..))
            .map(|(p, _)| p)
            .take_while(|p| p.starts_with(&path))
            .cloned()
            .collect();
        let taken = gone.iter().filter_map(|p| self.paths.remove(p));
        taken.inspect(|at| drop(self.order.remove(at))).min()
    }

    /// Writes `comments` into `doc` in front of what stands at or behind `at`.
    fn put(&self, doc: &mut DocumentMut, at: (isize, usize), comments: &str) -> Option<()> {
        let above = |raw: Option<&RawString>, unset: &str| {
            let old = raw.map_or(unset, |r| r.as_str().unwrap_or_default());
            format!("{comments}{old}")
        };
        let Some((_, (path, header))) = self.order.range(at..).next() else {
            let trailing = above(Some(doc.trailing()), "");
            doc.set_trailing(trailing);
            return Some(());
        };
        if *header {
            let unset = match self.order.range(..at).next() {
                Some(_) => "\n",
                None => "",
            };
            let t = table_at(doc.as_table_mut(), path)?;
            let prefix = above(t.decor().prefix(), unset);
            t.decor_mut().set_prefix(prefix);
        } else {
            let path: Vec<&str> = path.iter().map(String::as_str).collect();
            let (key, up) = path.split_last()?;
            let Node::Table(t) = node_at(doc.as_table_mut(), up)? else {
                return None;
            };
            let mut key = t.key_mut(key)?;
            let prefix = above(key.leaf_decor().prefix(), "");
            key.leaf_decor_mut().set_prefix(prefix);
        }
        Some(())
    }
}

fn table_at<'a>(t: &'a mut Table, path: &[String]) -> Option<&'a mut Table> {
    let [key, rest @ ..] = path else {
        return Some(t);
    };
    match t.get_mut(key)? {
        Item::Table(t) => table_at(t, rest),
        Item::ArrayOfTables(a) => {
            let [i, rest @ ..] = rest else {
                return None;
            };
            table_at(a.get_mut(i.parse().ok()?)?, rest)
        }
        _ => None,
    }
}

/// No TOML text holds a NUL.
const MARK: &str = "\0";

/// The comments above and beside `key` of `t` and all it holds, each on its own line; [`MARK`] takes the place of what
/// stood above.
pub(crate) fn take_comments(t: &mut dyn TableLike, key: &str, out: &mut String) {
    if let Some(mut k) = t.key_mut(key) {
        take_decor(k.leaf_decor_mut(), out);
    }
    match t.get_mut(key) {
        Some(Item::Value(v)) => {
            take_decor(v.decor_mut(), out);
            inner_comments(v, out);
        }
        Some(Item::Table(t)) => take_table_comments(t, out),
        Some(Item::ArrayOfTables(a)) => a.iter_mut().for_each(|t| take_table_comments(t, out)),
        Some(Item::None) | None => {}
    }
}

/// The comments in `text`, which stands between two values, each on its own line.
fn comment_lines(text: &str, out: &mut String) {
    for line in text.lines().filter(|l| l.contains('#')) {
        out.push_str(line.trim());
        out.push('\n');
    }
}

/// The comments between the brackets of `v`, each on its own line.
fn inner_comments(v: &Value, out: &mut String) {
    fn lines(raw: Option<&RawString>, out: &mut String) {
        comment_lines(raw.and_then(RawString::as_str).unwrap_or_default(), out);
    }
    fn whole(v: &Value, out: &mut String) {
        lines(v.decor().prefix(), out);
        inner_comments(v, out);
        lines(v.decor().suffix(), out);
    }
    match v {
        Value::Array(list) => {
            list.iter().for_each(|e| whole(e, out));
            lines(Some(list.trailing()), out);
        }
        Value::InlineTable(t) => {
            for (key, v) in t {
                let decors = t.key(key).map(|k| [k.dotted_decor(), k.leaf_decor()]);
                for d in decors.into_iter().flatten() {
                    lines(d.prefix(), out);
                    lines(d.suffix(), out);
                }
                whole(v, out);
            }
            lines(Some(t.trailing()), out);
        }
        _ => {}
    }
}
fn take_table_comments(t: &mut Table, out: &mut String) {
    take_decor(t.decor_mut(), out);
    let keys: Vec<String> = t.iter().map(|(k, _)| k.to_string()).collect();
    for inner in keys {
        take_comments(t, &inner, out);
    }
}

fn take_decor(decor: &mut Decor, out: &mut String) {
    let around = [decor.prefix(), decor.suffix()].into_iter().flatten();
    for text in around.filter_map(RawString::as_str) {
        if text.contains('#') {
            out.push_str(text.trim_start_matches([' ', '\t']));
            if !out.ends_with('\n') {
                out.push('\n');
            }
        }
    }
    decor.set_prefix(MARK);
}

/// `key` without the extension of its file name (`a/b.png` → `a/b`), as the engine also matches keys.
pub(crate) fn without_ext(key: &str) -> Option<&str> {
    let dir_len = key.rfind('/').map_or(0, |i| i + 1);
    let dot = key[dir_len..].rfind('.').filter(|&d| d > 0)?;
    Some(&key[..dir_len + dot])
}

/// A document write `publish` refused (spec C12): documents stay off the not-written list (P4), so the text names the
/// file and why. `changed` says how a file that changed since it was read is described; a link or an unreadable file
/// gives its own reason, and a temporary file left beside it is named.
pub(crate) fn refusal_text(nw: &NotWritten, changed: &str) -> String {
    let why = match &nw.reason {
        NotWrittenReason::Link | NotWrittenReason::Unreadable(_) => nw.reason.to_string(),
        _ => changed.to_string(),
    };
    let text = format!("{} {why}", nw.path.display());
    match &nw.staged_left {
        Some(staged) => format!(
            "{text}; its temporary file {} was left there",
            staged.display()
        ),
        None => text,
    }
}

/// A failed write of a project file: a file with the read-only flag says so (Windows refuses to replace it).
pub(crate) fn write_error(path: &Path, e: std::io::Error) -> SaveError {
    let flagged = std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly());
    if e.kind() == std::io::ErrorKind::PermissionDenied && flagged {
        SaveError::ReadOnlyFlag
    } else {
        SaveError::Io(e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn value_json_keeps_the_standalone_toml_reading() {
        let doc: DocumentMut = r#"
reserved = { "$__toml_private_datetime" = "not a date" }
day = 2026-12-25
stamp = 2026-12-25T13:24:58Z
sizes = [3, # first
    42, -1.25, nan, +inf]
table = { name = "x", inner.flag = true, "a.b" = [9] }
text = """one
two""" # beside the value
[other]
"#
        .parse()
        .unwrap();
        let date = |s: &str| json!({"$__toml_private_datetime": s});
        for (key, expected) in [
            ("day", date("2026-12-25")),
            ("stamp", date("2026-12-25T13:24:58Z")),
            ("sizes", json!([3, 42, -1.25, null, null])),
            (
                "table",
                json!({"name": "x", "inner": {"flag": true}, "a.b": [9]}),
            ),
            ("text", json!("one\ntwo")),
        ] {
            assert_eq!(toml_to_json(&doc[key]), Some(expected), "{key}");
        }
        assert_eq!(toml_to_json(&doc["other"]), None);
        assert_eq!(toml_to_json(&doc["reserved"]), None);
        // A list element lifted out on its own can carry the previous line's comment and newline.
        assert_eq!(toml_to_json(&doc["sizes"][1]), None);
        let mut v = Value::from(17);
        v.decor_mut().set_suffix(" # next to it\n");
        assert_eq!(toml_to_json(&Item::Value(v.clone())), Some(json!(17)));
        v.decor_mut().set_prefix("\n ");
        assert_eq!(toml_to_json(&Item::Value(v)), None);
    }

    /// Catches a comment lost with a list that stands inside an inline table, where the caller can't place it.
    #[test]
    fn a_replaced_list_in_an_inline_table_leaves_its_comment() {
        let mut doc: toml_edit::DocumentMut =
            "a = { x = 1, b = [ # why\n  1 ] }\n".parse().unwrap();
        let a = doc["a"].as_table_like_mut().unwrap();
        set_value(a, "b", Value::from("new"));
        let text = doc.to_string();
        assert!(text.contains("# why\n"), "{text}");
        let read: toml::Table = text.parse().unwrap();
        assert_eq!(read["a"]["b"].as_str(), Some("new"), "{text}");
    }

    const KEYS: [&str; 12] = [
        "a/rock.png",
        "A/Rock.PNG",
        "a/ROCK.png",
        "a/rock",
        "a/ROCK",
        "a/leaf.png",
        "a/LEAF.tga",
        "a/leaf",
        "b.c/stone",
        "b.C/STONE.png",
        "a/\u{c4}rz_n.png",
        "a/\u{e4}rz_N",
    ];

    /// `indexed_file_key` without an index.
    fn find_file_key(files: &dyn TableLike, key: &str) -> Option<String> {
        if files.contains_key(key) {
            return Some(key.to_owned());
        }
        let lower = key.to_lowercase();
        let by = |want: &str| {
            files
                .iter()
                .map(|(k, _)| k)
                .find(|k| k.to_lowercase() == want)
                .map(str::to_owned)
        };
        by(&lower).or_else(|| by(without_ext(&lower)?))
    }

    /// Every lookup through the index answers as a walk over the keys does.
    #[track_caller]
    fn same_as_a_walk(p: &ProjectDoc, after: &str) {
        let walked = |doc: &DocumentMut, key: &str| {
            let files = doc.get("files")?.as_table_like()?;
            let name = find_file_key(files, key)?;
            let depth = field_value(files.get(&name)?.as_table_like()?, "mips.levels");
            Some((name, depth))
        };
        for key in KEYS {
            let live = walked(&p.f.doc, key);
            let name = live.as_ref().map(|(name, _)| name.clone());
            assert_eq!(
                p.file_table_key(key),
                name,
                "{key} after {after}\n{}",
                p.text()
            );
            let depth = live.and_then(|(_, depth)| depth);
            assert_eq!(
                p.file_value(key, "mips.levels"),
                depth,
                "{key} after {after}"
            );
            let mut all: Vec<String> = p.file_keys();
            all.retain(|k| engine::overrides::path_key_matches(k, key));
            all.sort();
            let mut found = p.matching_file_keys(key);
            found.sort();
            assert_eq!(found, all, "{key} after {after}, every match");
        }
    }

    /// Note PB5: the key index follows every write that adds or removes a key, each single one of an `apply_writes` call
    /// too (no `touch` between them), and goes with a document that is replaced. Catches a key not added or removed in
    /// it, and one keyed on `rev`.
    #[test]
    fn the_key_index_answers_as_the_walk_did() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("sdc.toml"),
            "[files.\"a/ROCK.png\"]\nmips.levels = 1\n[files.\"a/Rock.png\"]\nmips.levels = 2\n",
        )
        .unwrap();
        let mut p = ProjectDoc::open(d.path());
        let mut texts = vec![p.text()];
        let mut seed = 7u64;
        let mut pick = |n: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % n
        };
        let mut seen = BTreeSet::new();
        for step in 0..3_000u32 {
            let (key, level) = (KEYS[pick(KEYS.len())], json!(step % 8 + 1));
            let what = match pick(11) {
                0 | 1 => {
                    p.set_file_value(key, "mips.levels", &level);
                    "set"
                }
                2 | 3 => {
                    p.set_exact_file_value(key, "mips.levels", &level);
                    "exact set"
                }
                4 => {
                    p.clear_file_value(key, "mips.levels");
                    "clear"
                }
                5 => {
                    let held = p.file_value(key, "mips.levels").unwrap_or(level);
                    p.clear_exact_file_value(key, "mips.levels", &held);
                    "exact clear"
                }
                6 => {
                    p.remove_file_entry(key);
                    "remove"
                }
                7 | 8 => {
                    for _ in 0..3 {
                        let key = KEYS[pick(KEYS.len())];
                        let value = if pick(2) == 0 {
                            Json::Null
                        } else {
                            level.clone()
                        };
                        let only_if = p.file_value(key, "mips.levels");
                        p.apply_writes(&[p.auto_write(key, "mips.levels", value, only_if)]);
                        same_as_a_walk(&p, "one automatic write");
                    }
                    "automatic writes"
                }
                9 => {
                    let text = texts[pick(texts.len())].clone();
                    p.restore_snapshot(&text);
                    "undo"
                }
                _ => {
                    p.reload();
                    "reload"
                }
            };
            seen.insert(what);
            if texts.len() < 50 {
                texts.push(p.text());
            }
            same_as_a_walk(&p, what);
        }
        assert_eq!(seen.len(), 8, "{seen:?}");
    }

    /// Moving the comments in the document gives the text that writing and parsing it gives, for each setting and table of
    /// each of the engine's test texts, commented on every line.
    #[test]
    fn comments_move_as_the_text_says() {
        let faults: Vec<String> =
            serde_json::from_str(include_str!("../../engine/tests/config_faults.json")).unwrap();
        let more = "a = 1\n# x\n[files.\"b\"]\nformat = \"bc7\"\n\n# y\n[z]\nq.a = 1\nr = 2\nq.b = 3\n[files.\"a\"]\nformat = \"bc1\"\nmips = { a = 1 }\n[files.\"a\".sub]\nk = 1\n";
        let d = tempfile::tempdir().unwrap();
        let mut quick = 0;
        // Sub-tables behind the next entry, and one before its parent.
        let apart = "[files.\"a\"]\nx = 1\n[files.\"b\"]\nx = 2\n[files.\"a\".mips]\nlevels = 1\n[files.\"b\".mips]\nlevels = 2\n[files.\"c\".mips]\nlevels = 3\n[files.\"d\"]\nx = 4\n[files.\"c\"]\nx = 3\n";
        for text in faults.iter().map(String::as_str).chain([more, apart]) {
            let lines = text.lines().enumerate();
            let text: Vec<String> = lines.map(|(n, l)| format!("{l} # n{n}\n")).collect();
            let text = format!("# top\n{}# end\n", text.concat());
            std::fs::write(d.path().join("sdc.toml"), &text).unwrap();
            let mut paths = vec![];
            let mut open: Vec<(Vec<String>, Item)> =
                vec![(vec![], ProjectDoc::open(d.path()).f.doc.as_item().clone())];
            while let Some((at, item)) = open.pop() {
                for (k, i) in item.as_table_like().into_iter().flat_map(TableLike::iter) {
                    let path: Vec<String> = at.iter().cloned().chain([k.to_string()]).collect();
                    paths.push(path.clone());
                    open.push((path, i.clone()));
                }
            }
            for path in paths {
                let path: Vec<&str> = path.iter().map(String::as_str).collect();
                let taken = [true, false].map(|quick| {
                    let mut p = ProjectDoc::open(d.path());
                    assert!(p.take_at(&path, 0, quick), "{path:?}\n{text}");
                    p.text()
                });
                assert_eq!(taken[0], taken[1], "{path:?} of\n{text}");
                let doc = ProjectDoc::open(d.path()).f.doc;
                let path: Vec<String> = path.iter().map(|k| k.to_string()).collect();
                let places = Places::of(doc.as_table());
                quick += usize::from(places.is_some_and(|p| p.paths.contains_key(&path)));
            }
        }

        // One after the other in one document: the comments a removal moved are the next one's to move.
        let entry = |i: usize| {
            format!("# above {i}\n[files.\"{i}\"] # beside {i}\n# in {i}\nformat = \"bc7\" # value {i}\nmips.levels = 1\n\n")
        };
        let text: String = (0..12).map(entry).collect();
        std::fs::write(d.path().join("sdc.toml"), format!("{text}# end\n")).unwrap();
        for order in [[3, 4, 5, 2, 11, 10], [0, 1, 2, 11, 6, 5]] {
            let [mut fast, mut slow] = [true, false].map(|_| ProjectDoc::open(d.path()));
            // A batch keeps the places from one removal to the next.
            fast.hold();
            for i in order.map(|i| i.to_string()) {
                for path in [vec!["files", &i, "format"], vec!["files", &i]] {
                    assert!(fast.take_at(&path, 0, true) && slow.take_at(&path, 0, false));
                    assert_eq!(fast.text(), slow.text(), "{path:?} of {order:?}");
                }
            }
            let left = fast.text();
            assert_eq!(left.matches('#').count(), text.matches('#').count() + 1);
        }
        // In one batch, sub-tables apart from their entries: a type beside a dotted key, then the rest.
        let entry = |i: usize| {
            format!("# above {i}\n[files.\"{i}\"]\nsubtype = \"diffuse\" # by hand\nencoder.effort = \"fast\"\n\n")
        };
        let sub = |i: usize| format!("# mips of {i}\n[files.\"{i}\".mips]\nlevels = 1 # one\n\n");
        let text: String = (0..6).map(entry).chain((0..6).map(sub)).collect();
        std::fs::write(d.path().join("sdc.toml"), format!("{text}# end\n")).unwrap();
        let [mut fast, mut slow] = [true, false].map(|_| ProjectDoc::open(d.path()));
        fast.hold();
        for i in [3, 0, 5, 1, 4, 2].map(|i| i.to_string()) {
            for path in [
                vec!["files", &i, "subtype"],
                vec!["files", &i, "encoder", "effort"],
                vec!["files", &i],
            ] {
                assert!(fast.take_at(&path, 0, true) && slow.take_at(&path, 0, false));
                assert_eq!(fast.text(), slow.text(), "{path:?}");
            }
        }
        assert!(quick > 300, "{quick}");
    }

    /// A held document writes a table and then removes another. Catches places kept from before the write.
    #[test]
    fn a_write_between_two_removals_moves_comments_as_the_text_says() {
        let d = tempfile::tempdir().unwrap();
        let text = "# a\n[inputs.a]\nas = \"x\"\n\n# b\n[inputs.b]\nas = \"y\"\n";
        std::fs::write(d.path().join("sdc.toml"), text).unwrap();
        let [fast, slow] = [true, false].map(|quick| {
            let mut p = ProjectDoc::open(d.path());
            p.hold();
            assert!(p.take_at(&["inputs", "a"], 0, quick));
            assert!(p.write_alias("c", "z").is_some());
            assert!(p.take_at(&["inputs", "b"], 0, quick));
            p.text()
        });
        assert_eq!(fast, slow);
    }

    /// The copy goes back behind the entry it stood behind, which changed, and before the one added since. Catches a place
    /// found by the text, which a comment can hold too.
    #[test]
    fn an_inline_entry_goes_back_behind_its_neighbour() {
        for above in ["", "# \"z\" = { r = 1 }\n"] {
            let file = |entries: &str| format!("{above}files = {{ \"g\" = 1, {entries} }}\n");
            let back = put_back(
                &file("\"z\" = { r = 1, s = 2 }, \"t\" = 3"),
                &file("\"z\" = { r = 1 }"),
                &file("\"z\" = { r = 1 }, \"n\" = 2"),
            );
            let want = file("\"z\" = { r = 1, s = 2 }, \"n\" = 2 , \"t\" = 3");
            assert_eq!(back, Some(want));
        }
    }

    /// A comment put on a header that only its values make visible. Catches one that goes with the last of them.
    #[test]
    fn a_comment_moved_to_an_implied_header_outlives_its_last_value() {
        let d = tempfile::tempdir().unwrap();
        let text = "[files.\"a.png\"]\nmips.levels = 2\nformat = \"bc7\" # keep this explanation\n\n[files.\"b.png\".mips]\nlevels = 3\n";
        for held in [false, true] {
            std::fs::write(d.path().join("sdc.toml"), text).unwrap();
            let mut p = ProjectDoc::open(d.path());
            if held {
                p.hold();
            }
            p.set_file_value("b.png", "format", &json!("bc7"));
            p.clear_file_value("a.png", "format");
            p.clear_file_value("b.png", "format");
            if held {
                p.release();
            }
            p.save(false).unwrap();
            let back = ProjectDoc::open(d.path()).text();
            assert!(
                back.contains("# keep this explanation"),
                "held {held}:\n{back}"
            );
        }
    }

    /// Catches a copy of the inline table's keys for each of them.
    #[test]
    fn an_inline_entry_goes_back_without_a_copy_of_the_keys_for_each() {
        let copied = |n: usize| {
            let entries: String = (0..n).map(|i| format!("\"t{i}\" = 1, ")).collect();
            let file = |end: &str| format!("files = {{ {entries}{end} }}\n");
            let before = KEYS_COPIED.get();
            let back = put_back(
                &file("\"z\" = 1"),
                &file("\"y\" = 1"),
                &file("\"y\" = 1, \"n\" = 2"),
            );
            assert!(back.is_some_and(|b| b.contains("\"n\"")));
            KEYS_COPIED.get() - before
        };
        let (few, many) = (copied(1_000), copied(2_000));
        assert!(many <= 2 * few + 10, "{few} {many}");
    }

    /// One random small document: entries written under headers, as dotted and inline keys under `[files]`, and only as
    /// sub-tables, with comments above, beside and behind.
    fn some_document(pick: &mut impl FnMut(usize) -> usize) -> String {
        let mut n = 0;
        let mut note = |pick: &mut dyn FnMut(usize) -> usize, at: &str| {
            n += 1;
            match pick(3) {
                0 => String::new(),
                _ if at == "beside" => format!(" # c{n};"),
                _ => format!("# c{n};\n"),
            }
        };
        let values = [
            "format = \"bc7\"",
            "subtype = \"diffuse\"",
            "mips.levels = 3",
            "encoder.effort = \"fast\"",
        ];
        let (mut tables, mut under) = (vec![], vec![]);
        for name in ["a.png", "b.png", "c.png", "d.png"] {
            let form = pick(6);
            let own: Vec<&str> = values.into_iter().filter(|_| pick(2) == 0).collect();
            match form {
                0 | 1 => {
                    let mut t = format!(
                        "{}[files.\"{name}\"]{}\n",
                        note(pick, "above"),
                        note(pick, "beside")
                    );
                    for v in own {
                        t = format!("{t}{}{v}{}\n", note(pick, "above"), note(pick, "beside"));
                    }
                    let behind = note(pick, "behind");
                    tables.push(t + &behind);
                }
                2 => {
                    for v in own {
                        under.push(format!(
                            "{}\"{name}\".{v}{}\n",
                            note(pick, "above"),
                            note(pick, "beside")
                        ));
                    }
                }
                3 => {
                    let own = own.join(", ");
                    under.push(format!(
                        "{}\"{name}\" = {{ {own} }}{}\n",
                        note(pick, "above"),
                        note(pick, "beside")
                    ));
                }
                _ => {}
            }
            if form != 3 && (form == 4 || pick(3) == 0) {
                let above = note(pick, "above");
                let beside = note(pick, "beside");
                tables.push(format!(
                    "{above}[files.\"{name}\".mips]\nfilter = \"box\"{beside}\n"
                ));
            }
        }
        if !under.is_empty() {
            tables.push(format!(
                "{}[files]\n{}",
                note(pick, "above"),
                under.concat()
            ));
        }
        for i in (1..tables.len()).rev() {
            tables.swap(i, pick(i + 1));
        }
        let top = note(pick, "above");
        let text = format!("{top}{}{}", tables.join("\n"), note(pick, "behind"));
        if pick(4) == 0 {
            text.replace('\n', "\r\n")
        } else {
            text
        }
    }

    /// One thing production does to an entry.
    fn some_edit(p: &mut ProjectDoc, step: [usize; 3]) -> String {
        const NAMES: [&str; 5] = ["a.png", "b.png", "c.png", "d.png", "e.png"];
        const FIELDS: [&str; 6] = [
            "format",
            "subtype",
            "mips.levels",
            "mips.filter",
            "encoder.effort",
            "resize",
        ];
        let [what, name, field] = step;
        let (name, field) = (NAMES[name % 5], FIELDS[field % 6]);
        let value = match field {
            "format" => json!("bc1"),
            "subtype" => json!("normal"),
            "mips.levels" => json!(2),
            "mips.filter" => json!("tent"),
            "encoder.effort" => json!("max"),
            _ => json!("half"),
        };
        match what % 7 {
            0 => p.set_file_value(name, field, &value),
            1 => p.set_exact_file_value(name, field, &value),
            2 => p.clear_file_value(name, field),
            3 => p.clear_field_in(name, field),
            4 => p.reset_file_entry(name, if field == "format" { &["subtype"] } else { &[] }),
            5 => {
                if let Some(held) = p.exact_value(name, "subtype") {
                    p.clear_exact_file_value(name, "subtype", &held);
                }
            }
            _ => {
                let to = "f.png";
                if p.has_file_key(name) && !p.has_file_key(to) {
                    let from = name.to_owned();
                    let to = to.to_owned();
                    let copy = field == "format";
                    p.move_file_entries(&[EntryMove { from, to, copy }]);
                }
            }
        }
        format!("{} {name} {field}", what % 7)
    }

    /// The comments of a text, each `# c<n>;` as often as it stands there.
    fn comments(text: &str) -> Vec<&str> {
        let mut all: Vec<&str> = (text.match_indices("# c"))
            .map(|(i, _)| &text[i..i + text[i..].find(';').unwrap_or(0)])
            .collect();
        all.sort_unstable();
        all
    }

    /// Comments moved by the places of the document against the text written and parsed for them, over generated
    /// documents and edits, one by one and in held batches. The reference takes each step from a copy of the document
    /// that keeps its places: the text path reads it again, which would move what a later step adds.
    #[test]
    fn places_move_comments_as_the_text_path_does() {
        let mut seed = 11u64;
        let mut pick = move |n: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % n
        };
        let (mut ran, mut reordered, mut indexed) = (0, 0, 0);
        while ran < 2_500 {
            let text = some_document(&mut pick);
            let Some(mut fast) = ProjectDoc::from_snapshot(&text) else {
                continue;
            };
            // A file as read is placed by its positions; else no hand-written one would be.
            assert!(Places::of(fast.f.doc.as_table()).is_some(), "{text}");
            ran += 1;
            let held = ran % 2 == 0;
            if held {
                fast.hold();
            }
            let mut done = vec![];
            for _ in 0..8 {
                let step = [pick(7), pick(5), pick(6)];
                let before = fast.text();
                let mut slow = ProjectDoc::from_snapshot("").unwrap();
                slow.f.doc = fast.f.doc.clone();
                TEXT_PATH.set(true);
                some_edit(&mut slow, step);
                TEXT_PATH.set(false);
                let placed = INDEXED.get();
                done.push(some_edit(&mut fast, step));
                indexed += INDEXED.get() - placed;
                let after = fast.text();
                let context = format!("held {held}, {done:?} on\n{text}");
                let slow = slow.text();
                // The text path reads the document again, which lists a table's settings in the order their first line
                // or header stands. Read back the same way, the two must be one text.
                if after != slow {
                    let read = after.parse::<DocumentMut>().unwrap().to_string();
                    assert_eq!(read, slow, "{context}\n--- places\n{after}");
                    reordered += 1;
                }
                let left = comments(&after);
                let lost = comments(&before).into_iter().find(|c| !left.contains(c));
                assert_eq!(lost, None, "{context}\n--- after\n{after}");
            }
        }
        // Else the comparison has stopped comparing.
        assert!(reordered < 100 && indexed > 500, "{reordered} {indexed}");
        eprintln!("REORDERED {reordered} INDEXED {indexed}");
    }

    /// A document can turn into one the engine refuses with no `check` since. Catches a Save, or an Overwrite, that trusts the
    /// last one.
    #[test]
    fn a_save_checks_the_document_itself() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("sdc.toml");
        for force in [false, true] {
            std::fs::write(&file, "preset = \"cs-quality\"\n").unwrap();
            let mut p = ProjectDoc::open(d.path());
            p.f.doc = "schema_version = 9\n".parse().unwrap();
            p.touch();
            assert!(!p.read_only() && p.is_dirty(), "guard: unchecked");
            assert_eq!(p.save(force), Err(SaveError::ReadOnly));
            let kept = std::fs::read_to_string(&file).unwrap();
            assert_eq!(kept, "preset = \"cs-quality\"\n");
        }
    }

    /// Note PB5: a hold delays only the comparison with the saved text: each write still moves `rev`, which the caches
    /// read, and `dirty`.
    #[test]
    fn a_hold_moves_rev_on_each_write_and_compares_at_its_release() {
        let d = tempfile::tempdir().unwrap();
        let mut p = ProjectDoc::open(d.path());
        p.hold();
        let start = doc_texts();
        let mut rev = p.rev();
        for level in 1..4 {
            p.set_file_value("a/rock.png", "mips.levels", &json!(level));
            assert!(p.rev() > rev && p.is_dirty());
            rev = p.rev();
        }
        assert_eq!(doc_texts(), start);
        assert!(!p.user_dirty(), "not compared yet");
        p.release();
        assert_eq!(doc_texts(), [start[0] + 1, start[1]]);
        assert!(p.user_dirty());
        p.release();
        assert_eq!(doc_texts()[0], start[0] + 1, "nothing to compare");
        p.hold();
        p.clear_file_value("a/rock.png", "mips.levels");
        p.release();
        assert!(!p.user_dirty(), "the text is the saved one again");
    }

    /// Note RC7: a `[files]` entry's `mips` written as a list is read by its names. An edit writes all of it by name.
    #[test]
    fn a_listed_mips_of_a_file_is_read_and_edited_by_name() {
        let d = tempfile::tempdir().unwrap();
        let text = "[files.\"a/rock.png\"]\nmips = [\"full\", \"tent\", \"wrap\", false, 4, \"renormalize\", \"renormalize\", 0.25, true, \"auto\"] # mine\n";
        std::fs::write(d.path().join("sdc.toml"), text).unwrap();
        let key = "a/rock.png";
        let mut p = ProjectDoc::open(d.path());
        assert_eq!(p.file_value(key, "mips.filter"), Some(json!("tent")));
        assert_eq!(p.entry_fields(key).len(), 10);
        p.clear_file_value(key, "mips.alpha_filter");
        assert!(!p.is_dirty(), "nothing there to drop");
        p.set_file_value(key, "mips.levels", &json!(3));
        p.clear_file_value(key, "mips.filter");
        let fields = p.entry_fields(key);
        assert_eq!(fields["mips.levels"], json!(3));
        assert_eq!(fields["mips.kaiser_width"], json!(4));
        assert!(fields.len() == 9 && !fields.contains_key("mips.filter"));
        assert!(p.f.doc.to_string().contains("# mine"), "{}", p.f.doc);
    }

    #[test]
    fn saving_another_mip_setting_keeps_the_sampled_target() {
        let d = tempfile::tempdir().unwrap();
        let key = "leaf.png";
        std::fs::write(
            d.path().join("sdc.toml"),
            "[files.\"leaf.png\"]\nmips.coverage_target = 'sampled'\n",
        )
        .unwrap();
        let mut project = ProjectDoc::open(d.path());
        project.set_file_value(key, "mips.filter", &json!("tent"));
        project.save(false).unwrap();
        let saved = ProjectDoc::open(d.path());
        assert_eq!(
            saved.file_value(key, "mips.coverage_target"),
            Some(json!("sampled"))
        );
        assert_eq!(saved.file_value(key, "mips.filter"), Some(json!("tent")));
    }

    /// Note RC7: an edit in a list names its settings and keeps the others as written, each with its comments.
    #[test]
    fn an_edit_of_a_listed_mips_keeps_the_other_settings_as_written() {
        let list = r#"mips = [
    'full', 'tent', 'wrap', false, # no ringing
    # Leave this one alone
    0x04, # four is enough
    'renormalize', 'renormalize',
    2.50e-1, true, 'auto', # last
]
"#;
        let named = r#"mips = {
    levels = 3, filter = 'tent', edge = 'wrap', anti_ringing = false, # no ringing
    # Leave this one alone
    kaiser_width = 0x04, # four is enough
    normal = 'renormalize', normal_base = 'renormalize',
    bake_clamp = 2.50e-1, variance_bake = true, coverage = 'auto', # last
}
"#;
        let d = tempfile::tempdir().unwrap();
        let head = "[files.\"a/rock.png\"]\n";
        std::fs::write(d.path().join("sdc.toml"), format!("{head}{list}")).unwrap();
        let key = "a/rock.png";
        let mut p = ProjectDoc::open(d.path());
        p.set_file_value(key, "mips.levels", &json!(3));
        assert_eq!(p.text(), format!("{head}{named}"));

        // Without a comma after the last one.
        let [list, named] = [list, named].map(|t| t.replace("'auto', # last", "'auto'"));
        std::fs::write(d.path().join("sdc.toml"), format!("{head}{list}")).unwrap();
        let mut bare = ProjectDoc::open(d.path());
        bare.set_file_value(key, "mips.levels", &json!(3));
        assert_eq!(bare.text(), format!("{head}{named}"));

        p.set_file_value(key, "mips.coverage_rank", &json!("tent"));
        p.clear_file_value(key, "mips.normal");
        let text = p.text();
        let more = "coverage = 'auto', # last\n    coverage_rank = \"tent\",\n}\n";
        assert!(text.contains(more), "{text}");
        let width = "    # Leave this one alone\n    kaiser_width = 0x04, # four is enough\n    normal_base = 'renormalize',\n";
        assert!(
            text.contains(width) && !text.contains("normal = "),
            "{text}"
        );
        assert_eq!(p.file_value(key, "mips.coverage"), Some(json!("auto")));
    }
}
