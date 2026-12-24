//! `sdc.toml` as the GUI edits it (M3a spec §5.3–5.4): format-preserving (`toml_edit`), so comments, ordering and
//! hand-written tables survive. The GUI owns only `target`, `preset`, `[defaults] encoder.rdo`, `[files.*]` and `[inputs]`.
use engine::codes::Code;
use engine::config::{RdoLevel, Target};
use engine::config_clean::{judge, judge_files, Origin};
use engine::policy::SourceStamp;
use engine::presets::{ConfigFile, ExportConfig};
use engine::publish::{publish, Claim, NotWritten, NotWrittenReason, Outcome};
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use toml_edit::{Array, Decor, DocumentMut, Item, RawString, Table, TableLike, Value};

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
    pub(crate) dirty: bool,
    /// The text last loaded or saved: `restore` compares with it, so an Undo back to it is clean (Note FB3).
    pub(crate) saved_text: String,
    /// The saved text with subsequent automatic decisions applied. Undo compares against it for the title and prompts.
    pub(crate) baseline_text: String,
    /// The other automatic baseline while the undoable fuzz switch is on the history stack.
    before_switch: Option<String>,
    pub(crate) user_dirty: bool,
    pub(crate) error: Option<String>,
    /// Changes with every edit, restore and reload, from one counter for every document (DECISIONS Note Y7).
    pub(crate) rev: u64,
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

    /// Re-read the file, dropping unsaved edits.
    pub(crate) fn reload(&mut self) {
        self.dirty = false;
        self.error = None;
        self.doc = DocumentMut::new();
        self.disk = SourceStamp::of(&self.path);
        // One read gives the text parsed and the hash Save's claim is bound to.
        let read = std::fs::read(&self.path);
        self.disk_sha256 = read.as_deref().ok().map(engine::publish::sha256_hex);
        let text = read.and_then(|b| {
            String::from_utf8(b)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
        });
        match text {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => self.error = Some(format!("{}: {e}", self.path.display())),
            Ok(text) => match text.parse::<DocumentMut>() {
                Ok(doc) => self.doc = doc,
                Err(e) => self.error = Some(format!("{}: {e}", self.path.display())),
            },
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

    pub(crate) fn update_user_dirty(&mut self, text: &str) {
        self.user_dirty = self.dirty
            && text != self.baseline_text
            && text != self.saved_text
            && self.before_switch.as_deref() != Some(text);
    }

    pub(crate) fn changed_on_disk(&self) -> bool {
        SourceStamp::of(&self.path) != self.disk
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
    /// refused again. `text` becomes the saved text.
    fn write_text(&mut self, text: String, force: bool) -> Result<(), SaveError> {
        if !force && self.changed_on_disk() {
            return Err(SaveError::ChangedOnDisk);
        }
        let claim = Claim {
            approved_sha256: self.disk_sha256.as_deref().filter(|_| !force),
            any: force,
            ..Claim::default()
        };
        // shortcut: FS-T1 R1 - a write to the file after publish's re-check and before its move is replaced (spec
        // §3.7 R1); Windows has no replace-if-unchanged.
        let (sha256, stamp) = match publish(&self.path, text.as_bytes(), &claim, None) {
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
        self.disk = stamp.or_else(|| SourceStamp::of(&self.path));
        self.disk_sha256 = Some(sha256);
        Ok(())
    }
}

/// A planner decision may fill an absent field or replace a particular previously recorded value.
#[derive(Clone)]
pub struct AutoWrite {
    pub key: String,
    pub field: &'static str,
    pub value: Json,
    pub only_if: Option<Json>,
}

/// Use the live editor's key matching, dotted fields and comment preservation on a history snapshot.
pub fn apply_auto(text: &str, writes: &[AutoWrite]) -> String {
    let Some(mut project) = ProjectDoc::from_snapshot(text) else {
        return text.to_owned();
    };
    project.apply_writes(writes);
    project.text()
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
                // Match find_key's order: a following extension can affect Unicode lowercasing.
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
    pub(crate) static SKIPPED_IDS_COPIED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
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
}

/// A revision (`None`: none yet) and what the engine makes of its text.
type Reading = (Option<u64>, Result<ConfigFile, String>);

/// Lower-cased key to its spellings, in document order.
type KeyIndex = HashMap<String, Vec<String>>;

type AliasIndex = HashMap<String, Vec<(String, String)>>;

/// `v` without the fields equal to `d`'s, recursively; an object left empty goes too. A field that `written` (the
/// table as it is in the file) holds with the same value stays, even at its default: the edit did not touch it, so
/// the user may have pinned it (final review M3). A field the edit sets to its default goes, as before (CN60).
fn prune(v: &mut Json, d: &Json, written: Option<&Json>) {
    if let (Json::Object(o), Json::Object(d)) = (v, d) {
        o.retain(|k, x| {
            let Some(dx) = d.get(k) else { return true };
            let w = written.and_then(|w| w.get(k));
            if x.is_object() {
                prune(x, dx, w);
                return !matches!(x, Json::Object(m) if m.is_empty());
            }
            x != dx || w == Some(&*x)
        });
    }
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

pub(crate) fn toml_to_json(v: &Item) -> Option<Json> {
    let text = match v {
        Item::Value(v) => format!("v = {v}"),
        _ => return None,
    };
    let t: toml::Table = toml::from_str(&text).ok()?;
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

/// Set `t[key] = v`, replacing an existing item in place so the key keeps its comments and position; a comment on
/// the value's own line (its decor) is carried over (audit 19).
pub(crate) fn set_value(t: &mut dyn TableLike, key: &str, mut v: Value) {
    match t.get_mut(key) {
        Some(slot) => {
            if let Some(old) = slot.as_value() {
                *v.decor_mut() = old.decor().clone();
            }
            *slot = Item::Value(v);
        }
        None => {
            t.insert(key, Item::Value(v));
        }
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
        Some(Self {
            f: TomlFile {
                doc: text.parse().ok()?,
                ..Default::default()
            },
            type_alpha_edit: None,
            refused: None,
            reading: std::cell::RefCell::new((None, Ok(ConfigFile::default()))),
            judged: Default::default(),
            alias_cache: Default::default(),
            key_index: Default::default(),
        })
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
        let mut d = ProjectDoc {
            f: TomlFile::open(root.join("sdc.toml")),
            type_alpha_edit: None,
            refused: None,
            reading: std::cell::RefCell::new((None, Ok(ConfigFile::default()))),
            judged: Default::default(),
            alias_cache: Default::default(),
            key_index: Default::default(),
        };
        d.check();
        d
    }

    /// Re-read the file, dropping unsaved edits.
    pub fn reload(&mut self) {
        self.type_alpha_edit = None;
        self.f.reload();
        self.drop_key_index();
        self.check();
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
            if self.file_value(&w.key, w.field) == w.only_if {
                changed |= if w.value.is_null() {
                    self.remove_field(&w.key, w.field)
                } else {
                    self.write_field(&w.key, w.field, &w.value, true)
                };
            }
        }
        changed
    }

    pub(crate) fn touch_auto(&mut self, writes: &[AutoWrite], baseline: &[AutoWrite]) {
        if let Some(before) = &mut self.f.before_switch {
            *before = apply_auto(before, baseline);
        }
        self.record_baseline(writes, baseline);
    }

    pub(crate) fn touch_switch(&mut self, writes: &[AutoWrite]) {
        self.f
            .before_switch
            .get_or_insert_with(|| self.f.baseline_text.clone());
        self.record_baseline(writes, writes);
    }

    fn record_baseline(&mut self, writes: &[AutoWrite], baseline: &[AutoWrite]) {
        self.f.baseline_text = apply_auto(&self.f.baseline_text, baseline);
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
    fn touch(&mut self) {
        self.f.touch();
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
    }

    /// `TomlFile::hold`, around a batch's writes.
    pub(crate) fn hold(&mut self) {
        self.f.hold();
    }
    pub(crate) fn release(&mut self) {
        self.f.release();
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
        self.reading().clone()
    }

    fn reading(&self) -> std::cell::Ref<'_, Result<ConfigFile, String>> {
        let rev = Some(self.rev());
        if self.reading.borrow().0 != rev {
            let read = self.read();
            *self.reading.borrow_mut() = (rev, read);
        }
        std::cell::Ref::map(self.reading.borrow(), |(_, read)| read)
    }

    fn read(&self) -> Result<ConfigFile, String> {
        if let Some(e) = &self.f.error {
            return Err(e.clone());
        }
        #[cfg(feature = "test-hooks")]
        CONFIG_PARSES.with(|c| c.set(c.get() + 1));
        let mut config = ConfigFile::parse(&self.text(), "sdc.toml").map_err(|e| e.to_string())?;
        // Apart, so that an edit of one file does not try every rule on every type again.
        let files = ConfigFile {
            files: std::mem::take(&mut config.files),
            ..Default::default()
        };
        if self.judged.borrow().as_ref() != Some(&config) {
            judge(&config, Origin::Project).map_err(|e| e.to_string())?;
            *self.judged.borrow_mut() = Some(config.clone());
        }
        judge_files(&files).map_err(|e| e.to_string())?;
        config.files = files.files;
        Ok(config)
    }

    /// `target`, read from the document (no parse: the unmatched-entries row asks every frame, Note JI6).
    pub fn target(&self) -> Option<Target> {
        let s = self.f.doc.get("target")?.as_str()?;
        serde_json::from_value(Json::String(s.to_string())).ok()
    }
    pub fn set_target(&mut self, t: Target) {
        if self.read_only() {
            return;
        }
        let s = serde_json::to_value(t).ok();
        if let Some(Json::String(s)) = s {
            set_value(self.f.doc.as_table_mut(), "target", Value::from(s));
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
                self.f.doc.as_table_mut().remove("preset");
            }
        }
        self.touch();
    }

    /// Remove the setting at `path` (table keys from the top), and each table that leaves empty. The user's comments
    /// above and beside them stay: in front of the next entry, else at the end of the text.
    pub fn remove_written(&mut self, path: &[String]) {
        if self.read_only() {
            return;
        }
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        let doc = self.f.doc.as_table_mut();
        // How deep the topmost removed key is: a table with nothing else in it goes too.
        let only = |depth: &usize| table_in(doc, &path[..*depth]).is_some_and(|t| t.len() == 1);
        let kept = (1..path.len()).rev().take_while(only).count();
        let Some(depth) = path.len().checked_sub(1 + kept) else {
            return;
        };
        let mut comments = String::new();
        if let Some(t) = table_in(doc, &path[..depth]) {
            comments_of(t, path[depth], &mut comments);
        }
        // Ordered from the removed key's own table outwards.
        let next: Vec<(usize, String)> = (0..=depth)
            .rev()
            .flat_map(|d| {
                let keys = table_in(doc, &path[..d]).into_iter().flat_map(|t| t.iter());
                let after = keys.map(|(k, _)| k).skip_while(|k| *k != path[d]).skip(1);
                after.map(|k| (d, k.to_string())).collect::<Vec<_>>()
            })
            .collect();
        if !remove_field(doc, &path) {
            return;
        }
        let placed = comments.is_empty()
            || next.iter().any(|(d, key)| {
                table_mut_in(doc, &path[..*d]).is_some_and(|t| put_above(t, key, &comments))
            });
        if !placed {
            comments.push_str(self.f.doc.trailing().as_str().unwrap_or_default());
            self.f.doc.set_trailing(comments);
        }
        self.drop_key_index();
        self.touch();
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
                    set_value(
                        encoder,
                        "rdo",
                        Value::from(crate::model::fields::rdo_id(level)),
                    );
                }
            }
        } else if let Some(defaults) = doc.get_mut("defaults").and_then(Item::as_table_like_mut) {
            let empty_encoder = defaults
                .get_mut("encoder")
                .and_then(Item::as_table_like_mut)
                .is_some_and(|encoder| encoder.remove("rdo").is_some() && encoder.is_empty());
            if empty_encoder {
                let encoder = defaults.remove("encoder");
                let defaults = if defaults.is_empty() {
                    doc.remove("defaults")
                } else {
                    None
                };
                // As with the last files entry, move comments off the removed headers to the trailing text.
                let mut comments = String::new();
                for table in [defaults, encoder]
                    .iter()
                    .flatten()
                    .filter_map(Item::as_table)
                {
                    let decor = table.decor();
                    if let Some(prefix) = decor
                        .prefix()
                        .and_then(|s| s.as_str())
                        .filter(|s| !s.trim().is_empty())
                    {
                        comments.push_str(prefix);
                    }
                    if let Some(suffix) = decor
                        .suffix()
                        .and_then(|s| s.as_str())
                        .filter(|s| !s.trim().is_empty())
                    {
                        comments.push_str(suffix);
                        comments.push('\n');
                    }
                }
                if !comments.is_empty() {
                    comments.push_str(self.f.doc.trailing().as_str().unwrap_or_default());
                    self.f.doc.set_trailing(comments);
                }
            }
        }
        self.touch();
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

    /// The entry for `key`, matched the way the engine matches (case-insensitively), as a table or inline table.
    fn entry(&self, key: &str) -> Option<&dyn TableLike> {
        let files = self.files()?;
        files
            .get(&indexed_file_key(&self.key_index, files, key)?)?
            .as_table_like()
    }

    /// The entry for `key`, created as `[files."<key>"]` when no spelling of it exists yet. `None` when `[files]`
    /// or the entry is not a table.
    fn entry_mut(&mut self, key: &str) -> Option<&mut dyn TableLike> {
        self.entry_mut_as(key, true)
    }

    /// `entry_mut`, with `key` matched as the engine matches it (`resolve`) or taken byte for byte: the table spelled
    /// `key`, created under that spelling when absent, with no walk over the keys (N8-s).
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

    /// Remove the entry for `key` (any spelling of it); true when one existed.
    fn drop_entry(&mut self, key: &str) -> bool {
        let Some(files) = self
            .f
            .doc
            .get_mut("files")
            .and_then(Item::as_table_like_mut)
        else {
            return false;
        };
        let Some(name) = indexed_file_key(&self.key_index, files, key) else {
            return false;
        };
        let Some(gone) = files.remove(&name) else {
            return false;
        };
        if let Some(index) = self.key_index.get_mut() {
            if let Some(same) = index.get_mut(&name.to_lowercase()) {
                same.retain(|k| *k != name);
            }
        }
        let removed_type_alpha = gone.get("subtype").is_some()
            || gone.get("alpha").and_then(|a| a.get("policy")).is_some();
        // Note FC1: the comments `entry_mut` put in front of the only entry go back to the document's trailing text.
        let lead = gone
            .as_table()
            .and_then(|t| t.decor().prefix()?.as_str().map(str::to_owned));
        if let Some(lead) = lead.filter(|l| !l.trim().is_empty()) {
            if files.is_empty() && self.f.doc.len() == 1 {
                let rest = self
                    .f
                    .doc
                    .trailing()
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                self.f.doc.set_trailing(lead + &rest);
            }
        }
        if removed_type_alpha {
            self.mark_type_alpha_edit();
        }
        true
    }

    pub fn file_value(&self, key: &str, field: &str) -> Option<Json> {
        field_value(self.entry(key)?, field)
    }

    pub fn set_file_value(&mut self, key: &str, field: &str, value: &Json) {
        self.write_file_value(key, field, value, true);
    }

    /// Note JS7 (N8-s): write `field` into the `[files]` table spelled byte for byte `key`, created under that spelling
    /// when absent: no case, Unicode or extension-less lookup, so no walk over the keys (`set_file_value` resolves the
    /// key as the engine matches it). For a caller that has already chosen the table, as the shared-alpha step does
    /// from its index.
    pub fn set_exact_file_value(&mut self, key: &str, field: &str, value: &Json) {
        self.write_file_value(key, field, value, false);
    }

    fn write_file_value(&mut self, key: &str, field: &str, value: &Json, resolve: bool) {
        if self.write_field(key, field, value, resolve) {
            self.touch_field(field);
        }
    }

    fn write_field(&mut self, key: &str, field: &str, value: &Json, resolve: bool) -> bool {
        if self.read_only() {
            return false;
        }
        let Some(v) = json_to_toml(value) else {
            return false;
        };
        let parts: Vec<&str> = field.split('.').collect();
        let (last, path) = parts.split_last().expect("split yields one part at least");
        let written = (|| {
            let mut t = self.entry_mut_as(key, resolve)?;
            for part in path {
                t = sub_table(t, part, dotted_table)?;
            }
            set_value(t, last, v);
            Some(())
        })();
        if written.is_some() {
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

    pub fn clear_file_value(&mut self, key: &str, field: &str) {
        if self.remove_field(key, field) {
            self.touch_field(field);
        }
    }

    fn remove_field(&mut self, key: &str, field: &str) -> bool {
        if self.read_only() || self.entry(key).is_none() {
            return false;
        }
        let parts: Vec<&str> = field.split('.').collect();
        let removed = self
            .entry_mut(key)
            .is_some_and(|entry| remove_field(entry, &parts));
        if self.entry(key).is_some_and(|t| t.is_empty()) {
            return self.drop_entry(key);
        }
        removed
    }

    /// Note JS7 (N8-k): remove `field` from the `[files]` table spelled byte for byte `key`, and only while it holds
    /// `want`: the check and the removal are one operation on that one table, with no case, Unicode or extension-less
    /// fallback (`clear_file_value` resolves the key as the engine matches it). The table goes when that leaves it
    /// empty. True when it removed the value.
    pub fn clear_exact_file_value(&mut self, key: &str, field: &str, want: &Json) -> bool {
        if self.read_only() {
            return false;
        }
        let parts: Vec<&str> = field.split('.').collect();
        let Some(entry) = self
            .f
            .doc
            .get_mut("files")
            .and_then(Item::as_table_like_mut)
            .and_then(|files| files.get_mut(key))
            .and_then(Item::as_table_like_mut)
        else {
            return false;
        };
        let mut item = entry.get(parts[0]);
        for part in &parts[1..] {
            item = item.and_then(|i| i.get(part));
        }
        if item.and_then(toml_to_json).as_ref() != Some(want) || !remove_field(entry, &parts) {
            return false;
        }
        let empty = entry.is_empty();
        // `drop_entry` takes the exact spelling first, so this is the table just emptied.
        if empty {
            self.drop_entry(key);
        }
        self.touch_field(field);
        true
    }

    /// The `[files]` table spelled byte for byte `key`, as text (N8-k's read-back of the tables a clear must leave).
    pub fn exact_file_entry_text(&self, key: &str) -> Option<String> {
        self.files()?.get(key).map(|i| i.to_string())
    }

    /// Every value in `key`'s entry by its dotted field name (`cubemap.yaw`), as `file_value` reads it.
    pub fn entry_fields(&self, key: &str) -> BTreeMap<String, Json> {
        fn walk(prefix: String, v: Json, out: &mut BTreeMap<String, Json>) {
            match v {
                Json::Object(o) => {
                    for (k, v) in o {
                        walk(format!("{prefix}.{k}"), v, out);
                    }
                }
                v => {
                    out.insert(prefix, v);
                }
            }
        }
        let mut out = BTreeMap::new();
        for (k, item) in self.entry(key).into_iter().flat_map(|t| t.iter()) {
            if let Some(v) = item_json(item) {
                walk(k.to_string(), v, &mut out);
            }
        }
        out
    }

    /// Repeat on each of `to` what changed in `from`'s entry since it read `before` (its `entry_fields` then).
    pub fn copy_entry_changes(
        &mut self,
        from: &str,
        before: &BTreeMap<String, Json>,
        to: &[String],
    ) {
        let after = self.entry_fields(from);
        for k in to {
            for (f, v) in after.iter().filter(|(f, v)| before.get(*f) != Some(*v)) {
                self.set_file_value(k, f, v);
            }
            for f in before.keys().filter(|f| !after.contains_key(*f)) {
                self.clear_file_value(k, f);
            }
        }
    }

    pub fn allow(&self, key: &str) -> BTreeSet<Code> {
        self.file_value(key, "allow")
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|c| c.as_str().and_then(Code::parse))
            .collect()
    }

    pub fn set_allow(&mut self, key: &str, codes: &BTreeSet<Code>) {
        if codes.is_empty() {
            self.clear_file_value(key, "allow");
        } else {
            let list: Vec<Json> = codes.iter().map(|c| Json::from(c.as_str())).collect();
            self.set_file_value(key, "allow", &Json::Array(list));
        }
    }

    /// The `[inputs]` keys that name file `key`, matched as the engine matches them and in the order it tries them
    /// (`discover::apply_read_as`, Note NW3), each with whether the engine takes its alias: at most one is.
    fn read_as_keys(&self, key: &str) -> Vec<(String, bool)> {
        let Some(t) = self.f.doc.get("inputs").and_then(Item::as_table_like) else {
            return vec![];
        };
        alias_walked();
        let forms = engine::overrides::KeyForms::of(key);
        let mut found: Vec<_> = t
            .iter()
            .filter(|(k, _)| forms.matches(k))
            .map(|(k, v)| (k, v.get("as").and_then(Item::as_str)))
            .collect();
        found.sort_unstable();
        let used = found
            .iter()
            .position(|(_, a)| a.is_some_and(|a| !engine::discover::read_as_refused(a, key)));
        let keys = found.into_iter().enumerate();
        keys.map(|(i, (k, _))| (k.to_owned(), Some(i) == used))
            .collect()
    }

    /// The `[inputs]` keys that name file `key` but whose alias the engine does not take for it.
    pub(crate) fn spare_read_as_keys(&self, key: &str) -> Vec<String> {
        let keys = self.read_as_keys(key).into_iter();
        keys.filter(|(_, used)| !used).map(|(k, _)| k).collect()
    }

    /// F3b: the path file `key` is read as: the first of its `[inputs]` aliases the engine takes (Note NW3), or the
    /// first one when it takes none, so a refused alias still shows.
    // shortcut: an alias refused because another file has that name counts as taken here; upgrade to
    // `apply_read_as` over the project's files if a file with two keys and such a first alias turns up.
    pub fn read_as(&self, key: &str) -> Option<String> {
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
        let lower = key.to_lowercase();
        let forms = [Some(lower.as_str()), without_ext(&lower)];
        let mut found: Vec<&(String, String)> = forms
            .into_iter()
            .flatten()
            .filter_map(|form| cache.1.get(form))
            .flatten()
            .collect();
        found.sort_unstable();
        let mut aliases = found.into_iter().map(|(_, a)| a);
        let first = aliases.clone().next()?;
        let used = aliases.find(|a| !engine::discover::read_as_refused(a, key));
        Some(used.unwrap_or(first).clone())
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

    /// [`Self::set_read_as_beside`] for a file that shares no key.
    pub fn set_read_as(&mut self, key: &str, alias: Option<&str>) {
        self.set_read_as_beside(key, alias, &[]);
    }

    /// F3b: set file `key`'s alias to `alias`, on the key the engine reads for it, or with `None` remove that key and
    /// every other one that names the file (an empty `[inputs]` goes too). `shared` holds the keys that name another
    /// file too: one the engine does not read for this file is left as it is, and the alias goes on a key of its own
    /// (Note NW3).
    // shortcut: a shared key the engine does read here is written or removed for the other file too (a new key would
    // come after it and be refused); upgrade to a key per file if an alias without an extension, the only kind two
    // files can both take, turns up on a shared key.
    pub(crate) fn set_read_as_beside(&mut self, key: &str, alias: Option<&str>, shared: &[String]) {
        if self.read_only() {
            return;
        }
        let mut existing = self.read_as_keys(key);
        existing.retain(|(k, used)| *used || !shared.contains(k));
        match alias {
            Some(a) => {
                let Some(inputs) = sub_table(self.f.doc.as_table_mut(), "inputs", || {
                    let mut t = Table::new();
                    t.set_implicit(true);
                    Item::Table(t)
                }) else {
                    return;
                };
                let used = existing.iter().find(|(_, used)| *used);
                let name = used.or(existing.first()).map_or(key, |(k, _)| k);
                let Some(entry) = sub_table(inputs, name, || Item::Table(Table::new())) else {
                    return;
                };
                set_value(entry, "as", Value::from(a));
            }
            None => {
                if existing.is_empty() {
                    return;
                }
                let Some(inputs) = self
                    .f
                    .doc
                    .get_mut("inputs")
                    .and_then(Item::as_table_like_mut)
                else {
                    return;
                };
                for (name, _) in &existing {
                    inputs.remove(name);
                }
                if inputs.is_empty() {
                    self.f.doc.as_table_mut().remove("inputs");
                }
            }
        }
        self.touch();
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

    pub fn remove_file_entry(&mut self, key: &str) {
        if self.read_only() {
            return;
        }
        if self.drop_entry(key) {
            self.touch();
        }
    }

    /// Clear every field of `key`'s entry but `keep`. Those stay as written in the table that holds them: written back
    /// after the entry is gone, they would land in another table that names the file (its stem's).
    pub(crate) fn reset_file_entry(&mut self, key: &str, keep: &[&str]) {
        let Some(table) = self.file_table_key(key) else {
            return;
        };
        if keep.iter().all(|f| self.file_value(&table, f).is_none()) {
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
                .and_then(|c| c.export.as_ref())
                .unwrap_or(&NONE),
        )
    }

    /// Write `[export]` as `cfg`: only the fields that differ from the default, so a tick does not freeze today's
    /// recipe defaults into the file (CN60); none at all removes the table. No edit when nothing changes.
    // shortcut: the table is rewritten, so comments inside `[export]` are lost on a GUI edit (a skip rename keeps
    // them, `rename_skips_also`); upgrade to per-key `set_value` if users hand-annotate it.
    pub fn set_export_config(&mut self, cfg: &ExportConfig) {
        // An earlier write of the same step can have spoiled the document: `cfg` then comes from the defaults.
        if self.read_only() || self.reading().is_err() || self.export_config() == *cfg {
            return;
        }
        let (Ok(mut v), Ok(d)) = (
            serde_json::to_value(cfg),
            serde_json::to_value(ExportConfig::default()),
        ) else {
            return;
        };
        let written = toml::from_str::<Json>(&self.f.doc.to_string())
            .ok()
            .and_then(|mut t| t.get_mut("export").map(Json::take));
        prune(&mut v, &d, written.as_ref());
        let root = self.f.doc.as_table_mut();
        if v.as_object().is_none_or(|o| o.is_empty()) {
            root.remove("export");
        } else {
            let text = toml::to_string(&serde_json::json!({ "export": v })).unwrap_or_default();
            let Some(item) = text
                .parse::<DocumentMut>()
                .ok()
                .and_then(|mut d| d.remove("export"))
            else {
                return;
            };
            root.insert("export", item);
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
        if self.read_only() || map.is_empty() {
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

/// Tests (Note PB5): how many times this thread has written out and parsed the whole of `sdc.toml` (`ProjectDoc::read`).
#[cfg(feature = "test-hooks")]
pub fn config_parses() -> usize {
    CONFIG_PARSES.with(std::cell::Cell::get)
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

fn field_value(entry: &dyn TableLike, field: &str) -> Option<Json> {
    let mut parts = field.split('.');
    let mut item = entry.get(parts.next()?)?;
    for part in parts {
        item = item.get(part)?;
    }
    toml_to_json(item)
}

/// Remove the dotted field `parts` from table `t`, and each sub-table that leaves empty; true when it was there.
fn remove_field(t: &mut dyn TableLike, parts: &[&str]) -> bool {
    if parts.len() == 1 {
        return t.remove(parts[0]).is_some();
    }
    let Some(sub) = t.get_mut(parts[0]).and_then(Item::as_table_like_mut) else {
        return false;
    };
    let hit = remove_field(sub, &parts[1..]);
    if sub.is_empty() {
        t.remove(parts[0]);
    }
    hit
}

fn table_in<'a>(t: &'a dyn TableLike, path: &[&str]) -> Option<&'a dyn TableLike> {
    let mut parts = path.iter();
    parts.try_fold(t, |t, key| t.get(key)?.as_table_like())
}

fn table_mut_in<'a>(t: &'a mut dyn TableLike, path: &[&str]) -> Option<&'a mut dyn TableLike> {
    match path {
        [] => Some(t),
        [key, rest @ ..] => table_mut_in(t.get_mut(key)?.as_table_like_mut()?, rest),
    }
}

/// The comments above and beside `key` of `t` and all it holds, each on its own line. A comment between the brackets of a
/// value is the value's.
fn comments_of(t: &dyn TableLike, key: &str, out: &mut String) {
    let keep = |decor: &Decor, out: &mut String| {
        let around = [decor.prefix(), decor.suffix()].into_iter().flatten();
        for text in around.filter_map(RawString::as_str) {
            if text.contains('#') {
                out.push_str(text.trim_start_matches([' ', '\t']));
                if !out.ends_with('\n') {
                    out.push('\n');
                }
            }
        }
    };
    let (Some(k), Some(item)) = (t.key(key), t.get(key)) else {
        return;
    };
    keep(k.leaf_decor(), out);
    let tables: Vec<&Table> = match item {
        Item::Value(v) => {
            keep(v.decor(), out);
            vec![]
        }
        Item::Table(t) => vec![t],
        Item::ArrayOfTables(a) => a.iter().collect(),
        Item::None => vec![],
    };
    for t in tables {
        keep(t.decor(), out);
        for (inner, _) in t.iter() {
            comments_of(t, inner, out);
        }
    }
}

/// Write `comments` in front of what `key` of `t` shows first; false when it shows nothing.
fn put_above(t: &mut dyn TableLike, key: &str, comments: &str) -> bool {
    let above = |decor: &mut Decor| {
        let old = decor.prefix().and_then(RawString::as_str);
        let text = format!("{comments}{}", old.unwrap_or_default());
        decor.set_prefix(text);
        true
    };
    match t.get_mut(key) {
        Some(Item::Value(_)) => (t.key_mut(key)).is_some_and(|mut k| above(k.leaf_decor_mut())),
        // Neither has a header of its own in the text.
        Some(Item::Table(t)) if t.is_dotted() || t.is_implicit() => {
            let keys: Vec<String> = t.iter().map(|(k, _)| k.to_string()).collect();
            keys.iter().any(|k| put_above(t, k, comments))
        }
        Some(Item::Table(t)) => above(t.decor_mut()),
        Some(Item::ArrayOfTables(a)) => a.iter_mut().next().is_some_and(|t| above(t.decor_mut())),
        Some(Item::None) | None => false,
    }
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
                        let write = AutoWrite {
                            key: KEYS[pick(KEYS.len())].into(),
                            field: "mips.levels",
                            value: if pick(2) == 0 {
                                Json::Null
                            } else {
                                level.clone()
                            },
                            only_if: None,
                        };
                        let only_if = p.file_value(&write.key, write.field);
                        p.apply_writes(&[AutoWrite { only_if, ..write }]);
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
}
