//! `sdc-project.toml` (M3b spec §7.1): the user's sets and JSON settings, next to `sdc.toml`. Format-preserving
//! like `ProjectDoc`; written only on Save or Export. A file that does not parse makes set and JSON editing
//! read-only (DECISIONS P8); `sdc.toml` editing is unaffected.
use crate::model::bottom::kind::SLOT_PATH_MISSING;
use crate::model::cm_json::{block_of as cm_block_of, CmBlock};
use crate::model::cs_pbr::{self, block_of, field, fields, CsBlock, Kind, Template};
use crate::model::set_groups::{GroupTarget, SetGroup};
use crate::model::sets::{slot_kind, SlotKind};
use crate::model::txst_map::slot_path_key;
use crate::pgp::settings::Settings;
use crate::project::{
    add_above, dotted_table, insert_element, item_json, json_to_toml, list_beside, remove_element,
    remove_key, set_key, set_value, sub_table, take_comments, toml_to_json, SaveError, TomlFile,
};
use crate::project_clean::{self, Cleaned};
use engine::config::Subtype;
use engine::publish::{Claim, FileLock, NotWrittenReason, Observation, Outcome};
use engine::sets::{fold_id, same_id};
use serde_json::Value as Json;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use toml_edit::{Array, ArrayOfTables, Item, Table, TableLike, Value};

pub const FILE_NAME: &str = "sdc-project.toml";
const GENERATED: &str = "generated";
const GROUPS: &str = "groups";
const SETS: &str = "sets";

/// `json_to_toml` that also writes objects, as nested inline tables; `null` members are dropped.
fn json_to_toml_deep(v: &Json) -> Option<Value> {
    match v {
        Json::Object(o) => {
            let mut t = toml_edit::InlineTable::new();
            for (k, x) in o {
                if let Some(x) = json_to_toml_deep(x) {
                    t.insert(k, x);
                }
            }
            Some(Value::InlineTable(t))
        }
        _ => json_to_toml(v),
    }
}
/// `set_project`'s test: removing an absent key or writing the stored value is no edit (trace-debug #58).
fn project_value_same(doc: &toml_edit::DocumentMut, key: &str, v: &Option<Value>) -> bool {
    let now = doc
        .get("project")
        .and_then(|p| p.get(key))
        .and_then(item_json); // review M7: a hand-written `[project.<key>]` table too
    match v {
        None => now.is_none(),
        Some(x) => now.is_some() && toml_to_json(&Item::Value(x.clone())) == now,
    }
}

/// Whether `[project] key` is a record of Tessalith's and `item` can't be one (Note PV).
fn no_record(key: &str, item: &Item) -> bool {
    match key {
        "auto_pbr" | "auto_data" => !item.is_array(),
        LAST_SHA => !item.is_str(),
        "auto_normal" | "auto_suggested" | "auto_recipe" => !item.is_table_like(),
        _ => (SKIN_KEYS.contains(&key) || HASH_KEYS.contains(&key)) && !item.is_table_like(),
    }
}

/// `v` as the new value of the record `key`, with the entries of the stored `old` that can't be read (Note PV).
fn with_unread(old: &Item, key: &str, v: Option<Value>) -> Option<Value> {
    if let ("auto_pbr" | "auto_data", Some(list)) = (key, old.as_array()) {
        if !list.iter().any(no_text) {
            return v;
        }
        let new = v.map(Item::Value);
        let arr = list_beside(Some(old), &strings(new.as_ref()), no_text);
        return Some(Value::Array(arr));
    }
    let words = matches!(key, "auto_normal" | "auto_suggested" | "auto_recipe")
        || (HASH_KEYS.contains(&key) && key != LAST_SHA);
    let Some(t) = old.as_table_like().filter(|_| words) else {
        return v;
    };
    let unread = t.iter().filter(|(_, i)| !i.is_str());
    let mut unread = unread
        .filter_map(|(k, i)| Some((k, i.clone().into_value().ok()?)))
        .peekable();
    if unread.peek().is_none() {
        return v;
    }
    let mut all = match v {
        Some(Value::InlineTable(t)) => t,
        _ => Default::default(),
    };
    for (k, mut x) in unread {
        // `set_value` puts the comments above the key.
        x.decor_mut().clear();
        all.insert(k, x);
    }
    Some(Value::InlineTable(all))
}

/// `[project] key` of `doc` becomes `v`, or goes with `None`; true when that changed something. A record that can't be read
/// stays as the user wrote it, whole or by the entry.
fn put_project(doc: &mut toml_edit::DocumentMut, key: &str, v: Option<Value>) -> bool {
    let old = doc.get("project").and_then(|p| p.get(key));
    if old.is_some_and(|i| no_record(key, i)) {
        return false;
    }
    let v = match old {
        Some(old) => with_unread(old, key, v),
        None => v,
    };
    if project_value_same(doc, key, &v) {
        return false;
    }
    let Some(p) = sub_table(doc.as_table_mut(), "project", || Item::Table(Table::new())) else {
        return false;
    };
    match v {
        Some(v) => {
            let inserting = !p.contains_key(key);
            set_value(p, key, v);
            // Export, its baseline and Undo insert new records in the same order. Keep key comments.
            if let Some(index) = HASH_KEYS
                .iter()
                .position(|k| *k == key)
                .filter(|_| inserting)
            {
                for later in &HASH_KEYS[index + 1..] {
                    if let Some(formatted) = p.key(later).cloned() {
                        let item = p.remove(later).expect("key present");
                        p.entry_format(&formatted).or_insert(item);
                    }
                }
            }
        }
        None => take_out(doc, &["project"], key),
    }
    true
}

/// What of `doc` is in another form than the tables or the list it can only be (Note RS3), and how to write it: no edit could
/// go beside such a text.
fn unusable(doc: &toml_edit::DocumentMut) -> Option<String> {
    // An empty list has nothing to lose.
    let empty = |i: &Item| i.as_array().is_some_and(Array::is_empty);
    let other = |i: &Item| !i.is_array_of_tables() && !empty(i);
    let mut lists = [SETS, GROUPS, SECTIONS].into_iter();
    if let Some(name) = lists.find(|n| doc.get(n).is_some_and(other)) {
        let how = format!("write each entry as a [[{name}]] table");
        return Some(format!("\"{name}\" can't be used: {how}"));
    }
    let project = doc.get("project")?;
    let mut lists = [("no_set", "a/b.png"), ("order", "a/b")].into_iter();
    let (name, like) = lists.find(|(n, _)| project.get(n).is_some_and(|i| !i.is_array()))?;
    let how = format!("write it as a list, like {name} = [\"{like}\"]");
    Some(format!("\"{name}\" in [project] can't be used: {how}"))
}

/// Why `sdc-project.toml` can't take `text`: `not_toml`, or [`unusable`].
pub(crate) fn unrestorable(text: &str) -> Option<String> {
    crate::project::not_toml(text).or_else(|| unusable(&text.parse().ok()?))
}

/// The table the keys `up` lead to from the top of `doc`; after [`SETS`] comes the entry's number.
fn table_at<'a>(doc: &'a mut toml_edit::DocumentMut, up: &[&str]) -> Option<&'a mut dyn TableLike> {
    let (mut t, rest): (&mut dyn TableLike, _) = match up {
        [SETS, i, rest @ ..] => {
            let sets = doc.get_mut(SETS)?.as_array_of_tables_mut()?;
            (sets.get_mut(i.parse().ok()?)?, rest)
        }
        _ => (doc.as_table_mut(), up),
    };
    for key in rest {
        t = t.get_mut(key)?.as_table_like_mut()?;
    }
    Some(t)
}

/// `key` goes from the table of `doc` that `up` leads to. The comments above, beside and in it stay where it stood.
fn take_out(doc: &mut toml_edit::DocumentMut, up: &[&str], key: &str) {
    let inline = up
        .split_last()
        .and_then(|(last, rest)| table_at(doc, rest)?.get_mut(last)?.as_inline_table_mut());
    if let Some(t) = inline {
        remove_key(t, key);
        return;
    }
    let Some(t) = table_at(doc, up) else {
        return;
    };
    if !noted(t, key) {
        t.remove(key);
        return;
    }
    let mark = free_mark(doc);
    let Some(t) = table_at(doc, up) else {
        return;
    };
    set_value(t, key, Value::from(mark.as_str()));
    match cut_marked(doc, &mark) {
        Some(cut) => *doc = cut,
        None => {
            table_at(doc, up).and_then(|t| t.remove(key));
        }
    }
}

/// Whether a comment can stand above, beside or in `key` of `t`.
fn noted(t: &dyn TableLike, key: &str) -> bool {
    let above = t.key(key).and_then(|k| k.leaf_decor().prefix()?.as_str());
    above.is_some_and(|a| a.contains('#'))
        || match t.get(key) {
            Some(Item::Value(v)) => v.to_string().contains('#'),
            other => other.is_some(),
        }
}

/// A text that `doc` doesn't have, for `cut_marked`.
fn free_mark(doc: &toml_edit::DocumentMut) -> String {
    let text = doc.to_string();
    let mut mark = "taken out".to_owned();
    while text.contains(&mark) {
        mark.push('_');
    }
    mark
}

/// `doc` without the settings that hold `mark`, each on a line of its own. `set_value` has gathered the comments in what
/// stood there above the key, so that line is all there is to cut, but for the comment beside it.
fn cut_marked(doc: &toml_edit::DocumentMut, mark: &str) -> Option<toml_edit::DocumentMut> {
    let mut text = doc.to_string();
    while let Some((a, b)) = text.split_once(&format!("\"{mark}\"")) {
        let above = &a[..a.rfind('\n').map_or(0, |i| i + 1)];
        let (beside, below) = b.split_at(b.find('\n').map_or(b.len(), |i| i + 1));
        text = format!("{above}{}{below}", beside.trim_start());
    }
    text.parse().ok()
}

/// A hash table as the document stores it (`None`: an empty table is removed).
// Keep the normal follow list separate on disk (JS5). Both kinds of recorded
// subtype must travel with the same file edits through Save, Undo and Redo.
pub(crate) const TYPE_LISTS: [&str; 2] = ["auto_normal", "auto_suggested"];

pub(crate) fn normal_word(word: &str) -> bool {
    matches!(word, "normal" | "landscape_normal" | "pbr_normal")
}

fn type_values(
    types: &BTreeMap<String, String>,
) -> impl Iterator<Item = (&'static str, Option<Value>)> {
    let mut tables = [toml_edit::InlineTable::new(), toml_edit::InlineTable::new()];
    for (key, word) in types {
        tables[usize::from(!normal_word(word))].insert(key, Value::from(word.as_str()));
    }
    TYPE_LISTS
        .into_iter()
        .zip(tables.map(|t| (!t.is_empty()).then_some(Value::InlineTable(t))))
}

fn put_types(doc: &mut toml_edit::DocumentMut, types: &BTreeMap<String, String>) -> bool {
    let mut changed = false;
    for (name, value) in type_values(types) {
        changed |= put_project(doc, name, value);
    }
    changed
}

fn shas_value(shas: &BTreeMap<String, String>) -> Option<Value> {
    let mut t = toml_edit::InlineTable::new();
    for (k, v) in shas {
        t.insert(k, Value::from(v.as_str()));
    }
    (!shas.is_empty()).then_some(Value::InlineTable(t))
}

/// The `[project]` tables of what shader picks wrote (Note PW). `auto_skin` holds Advanced Skin's alone, as up to 3.6: the
/// type written before ("" for none). `auto_type` holds `now` with `before`, or `inferred` where none was written.
pub(crate) const SKIN_KEYS: [&str; 2] = ["auto_skin", "auto_type"];

/// The type of a set's own diffuse before a shader pick changed it (Note PW). It counts while `[files]` still holds `now`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiffuseRecord {
    pub before: Subtype,
    /// `before` was written in `[files]`; else the texture resolved to it.
    pub written: bool,
    /// The type the last pick wrote.
    pub now: Subtype,
}

/// The type `word` names in a [`DiffuseRecord`]: a diffuse's, else `None`.
pub(crate) fn diffuse_type(word: &str) -> Option<Subtype> {
    Subtype::from_id(word).filter(|st| slot_kind(*st) == Some(SlotKind::Diffuse))
}

/// Whether `v` can't be an entry of `table`, one of `SKIN_KEYS` (Note RS1).
fn no_entry(table: &str, v: &Value) -> bool {
    match table {
        "auto_skin" => v.as_str() != Some("") && v.as_str().and_then(diffuse_type).is_none(),
        _ => DiffuseRecord::of_facts(v).is_none(),
    }
}

impl DiffuseRecord {
    /// An entry of `auto_type`.
    fn of_facts(v: &Value) -> Option<DiffuseRecord> {
        let t = v.as_inline_table()?;
        let typed = |v: &Value| diffuse_type(v.as_str()?);
        Some(DiffuseRecord {
            before: typed(t.get("before").or(t.get("inferred"))?)?,
            written: t.contains_key("before"),
            now: typed(t.get("now")?)?,
        })
    }

    /// The entry of `auto_skin`, for the `now` that has one.
    fn string(self) -> Option<Value> {
        let skin = self.now == Subtype::SkinAlbedo;
        skin.then(|| {
            if self.written {
                word(self.before)
            } else {
                "".into()
            }
        })
    }

    /// Its entries in the two tables. A 3.6 that runs in between changes `auto_skin` alone, so that one decides: `auto_type`
    /// counts where both agree. `None` for anything that is no diffuse's type.
    pub(crate) fn read(string: Option<&Value>, facts: Option<&Value>) -> Option<DiffuseRecord> {
        let facts = facts.and_then(DiffuseRecord::of_facts);
        let string = string.map(Value::as_str);
        let same = |r: &DiffuseRecord| r.string().as_ref().map(Value::as_str) == string;
        facts.filter(same).or_else(|| {
            let was = string??;
            Some(DiffuseRecord {
                before: match was {
                    "" => Subtype::Diffuse,
                    was => diffuse_type(was)?,
                },
                written: !was.is_empty(),
                now: Subtype::SkinAlbedo,
            })
        })
    }
}

/// The two tables of [`SKIN_KEYS`] in `file`, as [`DiffuseRecord::read`] takes their entries.
pub(crate) fn records_of_picks(file: &Table) -> [toml_edit::InlineTable; 2] {
    SKIN_KEYS.map(|name| {
        let t = file.get("project").and_then(|p| p.get(name));
        let v = t.cloned().and_then(|t| t.into_value().ok());
        v.and_then(|v| v.as_inline_table().cloned())
            .unwrap_or_default()
    })
}

fn word(st: Subtype) -> Value {
    serde_json::json!(st).as_str().unwrap_or_default().into()
}

/// A hash table of the document's `[project]` (`SetsDoc::doc_shas`, and Review's copy of it).
fn doc_table(doc: &toml_edit::DocumentMut, key: &str) -> BTreeMap<String, String> {
    doc.get("project")
        .and_then(|p| p.get(key))
        .and_then(Item::as_table_like)
        .map(|t| {
            t.iter()
                .filter_map(|(k, v)| Some((k.to_string(), v.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

/// The automatic writer uses the bare recipe stem. An extension-specific entry, a default
/// or the other packed name can give the same value without belonging to the switch.
pub(crate) fn recipe_still_set(files: &crate::project::ProjectDoc, stem: &str) -> bool {
    let mut names = files.spellings(stem);
    names.sort();
    files
        .last_value(names.iter(), "packing.recipe")
        .as_ref()
        .and_then(Json::as_str)
        == Some("rfaos")
}

fn prune_recipes(marks: &mut BTreeMap<String, String>, files: &crate::project::ProjectDoc) -> bool {
    if files.read_only() {
        return false;
    }
    let count = marks.len();
    marks.retain(|k, v| v != "rfaos" || recipe_still_set(files, k));
    marks.len() != count
}

/// A hash table of the sidecar.
fn side_table(o: &serde_json::Map<String, Json>) -> BTreeMap<String, String> {
    o.iter()
        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
        .collect()
}

/// The record `side` holds under `key` as the document stores it (its inner `None`: an empty table); `None` when it
/// holds none, so the document's own counts.
fn side_record(side: &serde_json::Map<String, Json>, key: &str) -> Option<Option<Value>> {
    match side.get(key)? {
        Json::String(sha) if key == LAST_SHA => Some(Some(Value::from(sha.as_str()))),
        Json::Object(o) if key != LAST_SHA => Some(shas_value(&side_table(o))),
        _ => None,
    }
}

/// Puts the records `side` holds into `doc`'s readable copy; whether that changed it.
fn put_side_records(
    side: &serde_json::Map<String, Json>,
    doc: &mut toml_edit::DocumentMut,
) -> bool {
    let mut changed = false;
    for key in HASH_KEYS {
        let Some(v) = side_record(side, key) else {
            continue;
        };
        changed |= put_project(doc, key, v);
    }
    changed
}

/// The values of a project text without the hash records `side` holds: comments, spelling and layout don't count, and
/// neither does an empty `[project]`. `None` when it does not parse.
fn values_beside_records(side: &serde_json::Map<String, Json>, text: &str) -> Option<toml::Value> {
    let mut doc: toml::Table = toml::from_str(text).ok()?;
    let project = doc
        .entry("project")
        .or_insert_with(|| toml::Table::new().into());
    if let Some(p) = project.as_table_mut() {
        for key in HASH_KEYS {
            if side_record(side, key).is_some() {
                p.remove(key);
            }
        }
    }
    Some(doc.into())
}

/// `a == b`, but a `nan` equals a `nan`: the window keeps one it can't use.
fn same_toml(a: &toml::Value, b: &toml::Value) -> bool {
    use toml::Value::{Array, Float, Table};
    match (a, b) {
        (Float(a), Float(b)) => a == b || (a.is_nan() && b.is_nan()),
        (Array(a), Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_toml(a, b)),
        (Table(a), Table(b)) => {
            let same = |(k, a)| b.get(k).is_some_and(|b| same_toml(a, b));
            a.len() == b.len() && a.iter().all(same)
        }
        _ => a == b,
    }
}

/// `table` with one kind's delta applied per path: a hash recorded, `None` forgotten (`record_changes`, FS-C55).
fn with_delta(
    mut table: BTreeMap<String, String>,
    delta: &BTreeMap<String, Option<String>>,
) -> BTreeMap<String, String> {
    for (path, sha) in delta {
        match sha {
            Some(sha) => table.insert(path.clone(), sha.clone()),
            None => table.remove(path),
        };
    }
    table
}

/// What `_sdc/generated.json` waits for (Note LY, Task 13): per kind (its key in the file), per path, the hash to
/// record (`Some`) or to forget (`None`), and the legacy scalar. A change names paths, so two Tessalith instances that
/// record different paths of one kind both keep theirs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SideChanges {
    pub tables: BTreeMap<String, BTreeMap<String, Option<String>>>,
    /// `Some(Some(sha))` sets `last_json_sha256`, `Some(None)` removes it.
    pub last_json_sha256: Option<Option<String>>,
}

impl SideChanges {
    /// FS-C53: the changes one run made to the table `kind`, which held `now` and holds `new` after it: a path whose
    /// hash is new, a path in `touched` (FS-C54: one the run wrote or adopted, named even when its hash is the same, so
    /// the sidecar is asked whether it holds it), and a path `now` held that `new` lacks. A path the run left alone is
    /// not named, so a stale in-memory hash never restores an old record, or a path another instance removed. `new` is
    /// keyed as `history::normalized_records` keys it: a legacy key whose re-keyed form keeps its hash is no change, and
    /// it goes only when that form goes or is set.
    fn of_table(
        kind: &str,
        now: &BTreeMap<String, String>,
        new: &BTreeMap<String, String>,
        touched: &BTreeSet<String>,
    ) -> Self {
        let base = crate::model::history::normalized_records(now);
        let mut delta: BTreeMap<String, Option<String>> = new
            .iter()
            .filter(|(p, sha)| touched.contains(*p) || base.get(*p) != Some(sha))
            .map(|(p, sha)| (p.clone(), Some(sha.clone())))
            .collect();
        for p in now.keys().filter(|p| !new.contains_key(*p)) {
            let keyed = crate::model::history::normalized_key(p);
            if !new.contains_key(&keyed) || delta.contains_key(&keyed) {
                delta.insert(p.clone(), None);
            }
        }
        SideChanges {
            tables: BTreeMap::from([(kind.to_string(), delta)]),
            last_json_sha256: None,
        }
    }

    /// Whether `apply` starts a table that `side` lacks from the document's.
    fn starts_a_table(&self, side: &serde_json::Map<String, Json>) -> bool {
        self.tables.iter().any(|(kind, delta)| {
            !delta.is_empty() && !matches!(side.get(kind), Some(Json::Object(_)))
        })
    }

    pub fn is_empty(&self) -> bool {
        self.last_json_sha256.is_none() && self.tables.values().all(BTreeMap::is_empty)
    }

    /// `later` on top of `self`: a path both name takes `later`'s value.
    pub fn merge(&mut self, later: &SideChanges) {
        for (kind, delta) in &later.tables {
            let t = self.tables.entry(kind.clone()).or_default();
            t.extend(delta.iter().map(|(p, v)| (p.clone(), v.clone())));
        }
        if later.last_json_sha256.is_some() {
            self.last_json_sha256.clone_from(&later.last_json_sha256);
        }
    }

    /// FS-C59: `self` without every path `done` recorded or removed (and without the scalar when `done` set it), so a
    /// later write is never undone by these older changes. A table left with no path goes.
    pub fn forget(&mut self, done: &SideChanges) {
        for (kind, delta) in &done.tables {
            if let Some(t) = self.tables.get_mut(kind) {
                t.retain(|p, _| !delta.contains_key(p));
            }
        }
        self.tables.retain(|_, t| !t.is_empty());
        if done.last_json_sha256.is_some() {
            self.last_json_sha256 = None;
        }
    }

    /// A verified table settles an old spelling's removal only by exact absence.
    /// A missing table would still fall back to the project's copy (TX4).
    pub(crate) fn settle_removals(&mut self, doc: &SetsDoc) {
        self.tables.retain(|kind, pending| {
            if let Some(Json::Object(table)) = doc.side.get(kind) {
                pending.retain(|path, hash| hash.is_some() || table.contains_key(path));
            }
            !pending.is_empty()
        });
    }

    /// The changes applied to the sidecar's map. Note PX: a missing table starts from the document's (`doc_shas`), since
    /// `SetsDoc::shas` reads the whole sidecar table and would hide a record only the document holds. One already there
    /// is not filled up, which could bring back a record another instance removed. A change that leaves no path still
    /// writes the empty table: without it the next open reads the removed records from an unsaved document's old copy.
    fn apply(
        &self,
        side: &mut serde_json::Map<String, Json>,
        doc_shas: impl Fn(&str) -> BTreeMap<String, String>,
    ) {
        for (kind, delta) in &self.tables {
            if delta.is_empty() {
                continue;
            }
            let mut t = match side.get(kind) {
                Some(Json::Object(o)) => o.clone(),
                _ => doc_shas(kind)
                    .into_iter()
                    .map(|(path, sha)| (path, Json::from(sha)))
                    .collect(),
            };
            for (path, sha) in delta {
                match sha {
                    Some(sha) => {
                        t.insert(path.clone(), Json::from(sha.as_str()));
                    }
                    None => {
                        t.remove(path);
                    }
                }
            }
            side.insert(kind.clone(), Json::Object(t));
        }
        match &self.last_json_sha256 {
            Some(Some(sha)) => {
                side.insert(LAST_SHA.to_string(), Json::from(sha.as_str()));
            }
            Some(None) => {
                side.remove(LAST_SHA);
            }
            None => {}
        }
    }
}

/// A table of hash records, as `SetsDoc::record_table` takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HashTable {
    Pgp,
    Copy,
    CsPbr,
    ComplexMaterial,
    Xpmf,
    CsSkin,
    Hair,
}

impl HashTable {
    /// Its key in `sdc-project.toml`'s `[project]` and in the sidecar.
    fn key(self) -> &'static str {
        match self {
            HashTable::Pgp => PGP_SHA,
            HashTable::Copy => COPY_SHA,
            HashTable::CsPbr => CS_SHA,
            HashTable::ComplexMaterial => CM_SHA,
            HashTable::Xpmf => XPMF_SHA,
            HashTable::CsSkin => CS_SKIN_SHA,
            HashTable::Hair => HAIR_SHA,
        }
    }
}

/// How a write of `_sdc/generated.json` ended (Note LY, Task 13). `Refused` leaves the file as it was and carries what
/// is still to be recorded; no lock is held then, so another instance can write meanwhile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SideWrite {
    Written,
    /// The merged file equals the one on disk.
    Unchanged,
    Refused {
        reason: NotWrittenReason,
        observation: Observation,
        pending: SideChanges,
        /// `NotWritten::staged_left` of a refused publish: Tessalith's own temporary file, left in place.
        staged_left: Option<PathBuf>,
    },
    /// Another Tessalith held `_sdc/generated.lock` for the whole wait.
    Locked,
}

/// What the sidecar file was, read once under the lock.
enum Seen {
    Absent,
    /// A link is the user's setup: it is listed, never merged through or replaced.
    Link,
    Unreadable(String),
    Bytes {
        sha256: String,
        /// `None`: not a JSON object.
        map: Option<serde_json::Map<String, Json>>,
    },
}

impl Seen {
    /// A file the writer refuses to merge into (`cannot_merge`): a link, unreadable, or not a JSON object.
    fn refused(&self) -> bool {
        matches!(
            self,
            Seen::Link | Seen::Unreadable(_) | Seen::Bytes { map: None, .. }
        )
    }
}

/// `path` as the writer sees it: one link check without following, then one read, hashed as `publish::observe` hashes.
fn see_sidecar(path: &Path) -> Seen {
    match engine::publish::link_at(path) {
        Ok(true) => return Seen::Link,
        Ok(false) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Seen::Absent,
        Err(e) => return Seen::Unreadable(e.to_string()),
    }
    match std::fs::read(path) {
        Ok(b) => Seen::Bytes {
            sha256: engine::publish::sha256_hex(&b),
            map: match serde_json::from_slice::<Json>(&b) {
                Ok(Json::Object(o)) => Some(o),
                _ => None,
            },
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Seen::Absent,
        Err(e) => Seen::Unreadable(e.to_string()),
    }
}

/// The refusal for a file that cannot be merged into: a link, an unreadable file or bytes that are not JSON.
fn cannot_merge(seen: Seen, pending: &SideChanges) -> SideWrite {
    let (reason, observation) = match seen {
        Seen::Link => (
            NotWrittenReason::Link,
            Observation::Unreadable(NotWrittenReason::Link.to_string()),
        ),
        Seen::Unreadable(e) => (
            NotWrittenReason::Unreadable(e.clone()),
            Observation::Unreadable(e),
        ),
        Seen::Bytes { sha256, .. } => (
            NotWrittenReason::Unparsable,
            Observation::Present { sha256 },
        ),
        Seen::Absent => unreachable!("an absent file can be merged into"),
    };
    SideWrite::Refused {
        reason,
        observation,
        pending: pending.clone(),
        staged_left: None,
    }
}

/// The refusal for a publish that did not write the merged file.
fn refused_by(nw: engine::publish::NotWritten, pending: &SideChanges) -> SideWrite {
    SideWrite::Refused {
        observation: match nw.disk_sha256 {
            Some(sha256) => Observation::Present { sha256 },
            None => Observation::Unreadable(nw.reason.to_string()),
        },
        reason: nw.reason,
        pending: pending.clone(),
        staged_left: nw.staged_left,
    }
}

/// How long a writer waits for `_sdc/generated.lock`.
#[cfg(any(test, feature = "test-hooks"))]
const SIDE_LOCK_WAIT: std::time::Duration = std::time::Duration::from_millis(200);
#[cfg(not(any(test, feature = "test-hooks")))]
const SIDE_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// E7 (ruling 3c-46): the hash records an export would make, applied to a copy of the document and the sidecar with
/// the tests `set_project` and `record_changes` use (the sidecar's by memory, as the file is not read), so Review can say
/// which of `sdc-project.toml` and `_sdc/generated.json` they change (FS-C63: `record`).
pub struct RecordPreview {
    doc: toml_edit::DocumentMut,
    side: serde_json::Map<String, Json>,
    read_only: bool,
    /// FS-C65: `SetsDoc::side_refused` when the copy was made.
    side_refused: bool,
    side_changed: bool,
}

impl RecordPreview {
    fn project(&mut self, key: &str, v: Option<Value>) {
        if !self.read_only {
            put_project(&mut self.doc, key, v);
        }
    }

    /// FS-C63: `SetsDoc::record_changes` applied to this copy with its appliers, so Review and the finisher share one
    /// predicate: the sidecar as this instance last loaded it changes when `SideChanges::apply` changes it (a record
    /// it lacks), the document when a path's delta changes its own table (`with_delta`). Returns whether the document's
    /// text changed, which makes the finisher save it (`record_run`). FS-C65: a sidecar the last load saw as one the
    /// writer refuses never changes here; the document still takes the record, as `record_changes` gives it.
    pub fn record(&mut self, changes: &SideChanges) -> bool {
        let mut side = self.side.clone();
        changes.apply(&mut side, |kind| doc_table(&self.doc, kind));
        if !self.side_refused && side != self.side {
            self.side = side;
            self.side_changed = true;
        }
        let before = self.text();
        for (kind, delta) in changes.tables.iter().filter(|(_, d)| !d.is_empty()) {
            let table = with_delta(doc_table(&self.doc, kind), delta);
            self.project(kind, shas_value(&table));
        }
        if let Some(sha) = &changes.last_json_sha256 {
            self.project(LAST_SHA, sha.as_deref().map(Value::from));
        }
        self.text() != before
    }

    /// The text a save of the document would write now.
    pub fn text(&self) -> String {
        self.doc.to_string()
    }

    /// Some record differs from the sidecar as this instance holds it, so `_sdc/generated.json` is probably written.
    pub fn side_changed(&self) -> bool {
        self.side_changed
    }
}

/// GUI tweaks G4: the array of extra PGPatcher entries (delete sections).
const SECTIONS: &str = "pgp_sections";
/// Design §5: `[project] cs_pbr_sha256`, path under the export root → hash of the CS JSON sdc last wrote there.
const CS_SHA: &str = "cs_pbr_sha256";
/// Complex material design §3: `[project] cm_json_sha256`, path under the export root → hash of the
/// `<texture>.json` sdc last wrote there.
const CM_SHA: &str = "cm_json_sha256";
/// #43: `[project] pgp_json_sha256`, path under the export root → hash of the PGPatcher JSON sdc last wrote there (one
/// per name it has had). `last_json_sha256` stays the current name's hash, for older builds.
const PGP_SHA: &str = "pgp_json_sha256";
/// Note BV3: `[project] copy_sha256`, absolute path as written (`history::record_key`, FS-C31; lower-cased before)
/// → hash of the vanilla borrowed-slot copy sdc last wrote there.
const COPY_SHA: &str = "copy_sha256";
/// XPMF profile export: `[project] xpmf_sha256` (and the sidecar table of the same name), path under the export
/// root → hash of the profile JSON sdc last wrote there.
const XPMF_SHA: &str = "xpmf_sha256";
/// Advanced skin materials: `[project] cs_skin_sha256` (and the sidecar table), path under the export root → hash of
/// the `.csskin.json` sdc last wrote there.
const CS_SKIN_SHA: &str = "cs_skin_sha256";
/// Note PP: `[project] hair_json_sha256` (and the sidecar table), absolute path as written (`history::record_key`) →
/// hash of the `<normal>.json` sdc last wrote there.
const HAIR_SHA: &str = "hair_json_sha256";
pub(crate) const HASH_KEYS: [&str; 8] = [
    COPY_SHA,
    LAST_SHA,
    PGP_SHA,
    CS_SHA,
    CM_SHA,
    XPMF_SHA,
    CS_SKIN_SHA,
    HAIR_SHA,
];
/// Keys of a `[[sets]]` table that are not JSON settings.
pub(crate) const RESERVED: [&str; 18] = [
    "id",
    "created",
    "renamed_from",
    "add",
    "remove",
    "share",
    "borrow",
    "shader",
    "lock",
    "output_name",
    "cs_txst",
    "cs_mato",
    "skin",
    "cm",
    "xpmf",
    "txst",
    "no_fill",
    "slot_links",
];

/// The texture set record a set is mapped to (`[sets.txst]`): the record's identity (plugin file name, form ID,
/// editor ID) and its paths. `slots` keys are 1-based lighting slots, as `Subtype::txst_slot` gives; each value is the
/// record's path as stored (`textures/...dds`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TxstMap {
    pub plugin: String,
    pub formid: String,
    pub edid: String,
    pub slots: BTreeMap<u8, String>,
    /// Note HL: a mesh path or file base of the target mod (`base = "textures/…"`) instead of a record; the
    /// plugin, FormID and EDID are then empty and not written.
    pub base: Option<String>,
}

impl TxstMap {
    pub fn is_base(&self) -> bool {
        self.base.is_some()
    }
}

/// Note RG: the packed outputs a slot link names by their set. A set packs one of `_rmaos` and `_rfaos`, so the two are
/// one family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackFamily {
    Rmaos,
    P,
    M,
}

impl PackFamily {
    pub(crate) const ALL: [PackFamily; 3] = [PackFamily::Rmaos, PackFamily::P, PackFamily::M];

    /// The word `[sets.slot_links]` stores.
    pub fn word(self) -> &'static str {
        match self {
            PackFamily::Rmaos => "rmaos",
            PackFamily::P => "p",
            PackFamily::M => "m",
        }
    }

    /// The family of a packed output's suffix (`RecipeKind::suffix`).
    pub fn of_suffix(suffix: &str) -> Option<PackFamily> {
        let word = if suffix == "rfaos" { "rmaos" } else { suffix };
        Self::ALL.into_iter().find(|f| f.word() == word)
    }
}

/// Note RG: the texture a slot link follows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotSource {
    /// A source file, by its item key.
    File(String),
    /// A packed output, by the id of the set that packs it (its key would change with its first source).
    Pack { set: String, family: PackFamily },
}

impl SlotSource {
    /// Whether both name one texture (keys and ids fold as `same_id`).
    pub fn same(&self, other: &SlotSource) -> bool {
        match (self, other) {
            (SlotSource::File(a), SlotSource::File(b)) => same_id(a, b),
            (SlotSource::Pack { set: a, family: f }, SlotSource::Pack { set: b, family: g }) => {
                f == g && same_id(a, b)
            }
            _ => false,
        }
    }
}

/// Note RG: one line of `[sets.slot_links]`: `slot8 = { file = "a/x_f.png", path = "textures\\a\\x_f.dds" }`, or
/// `{ set = "a/x", pack = "rmaos", path = … }` for a packed output. `path` is the `slotN` string stored with it: once
/// `slotN` says something else (an older version or a hand edit wrote it), the string wins and the line counts for
/// nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotRef {
    pub source: SlotSource,
    pub path: String,
}

impl SlotRef {
    /// The line whose key `k` holds the text `text(k)`; `None` for one that names no texture or no path. What else it
    /// holds counts for nothing.
    pub(crate) fn read<'a>(text: impl Fn(&str) -> Option<&'a str>) -> Option<SlotRef> {
        let source = match text("file") {
            Some(file) => SlotSource::File(file.into()),
            None => SlotSource::Pack {
                set: text("set")?.into(),
                family: PackFamily::of_suffix(text("pack")?)?,
            },
        };
        let path = text("path")?.into();
        Some(SlotRef { source, path })
    }

    pub(crate) fn of_item(line: &Item) -> Option<SlotRef> {
        let line = line.as_table_like()?;
        SlotRef::read(|k| line.get(k)?.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SetEntry {
    pub id: String,
    pub created: bool,
    pub renamed_from: Option<String>,
    pub add: Vec<String>,
    pub remove: Vec<String>,
    /// Note HH: helper files of other sets (or of no set) this set reads as its own (`share = ["a/rock_ao.png"]`).
    pub share: Vec<String>,
    /// Slot number (1–8) → the id of the set whose finished output this set uses.
    pub borrow: BTreeMap<u8, String>,
    /// M6: the explicit shader choice (`shader = "<id>"`); the selected target decides which ids it knows.
    pub shader: Option<engine::shader::SetShader>,
    /// F3a Task 8: locked slot numbers (`lock = ["slot2"]`), kept as they are by drops, slot commands and bulk edits.
    pub lock: BTreeSet<u8>,
    /// A target can reorder extras. Pin their folded suffix, never the row index.
    pub extra_locks: BTreeSet<String>,
    /// The texture set record the set is mapped to (`[sets.txst]`); its paths name the set's outputs.
    pub txst: Option<TxstMap>,
    /// 1-based record slots the user chose to leave empty (`no_fill = ["slot2"]`).
    pub no_fill: BTreeSet<u8>,
    /// Note RG: game slot (1-8) → the texture its `slotN` path follows.
    pub slot_links: BTreeMap<u8, SlotRef>,
    /// F3b D2: the base name every output of the set takes (`output_name = "steel"`): `steel_n.dds`, `steel.dds`…
    /// in each output's own folder. Never on a CS PBR set, which renames through the PGPatcher `rename` key.
    pub output_name: Option<String>,
    /// Design §3: the Community Shaders PBR texture-set and material-object blocks (`[sets.cs_txst]`, `[sets.cs_mato]`).
    pub cs_txst: Option<CsBlock>,
    pub cs_mato: Option<CsBlock>,
    /// Complex material design §3: the PGPatcher complex material JSON block (`[sets.cm]`).
    pub cm: Option<CmBlock>,
    /// XPMF profile export: the `[sets.xpmf]` block, the profile's own (camelCase) keys. A key left out means the default;
    /// a block present but empty is `Some` of an empty map. Unknown keys stay (`comment`); `null` is not stored.
    pub xpmf: Option<serde_json::Map<String, Json>>,
    /// Task 10b: the Advanced skin card's explicit values (`skin.<CS key>`). Not PGPatcher settings; unknown keys stay.
    pub skin: Settings,
    pub settings: Settings,
}

/// Review E2: one "intended" mark (`[project] intended`): a row the user marked as meant, by its code, its subject
/// (`texture:{item key}`, `set:{set id}`, `file:{job key}`, `nif:{path}` or `project`) and its shown sentence after
/// `normalise_sentence`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IntendedKey {
    pub code: String,
    pub subject: String,
    pub sentence: String,
}

/// Review E2, ruling 1: a row's sentence as a mark stores it: trimmed, each run of whitespace one space, and on a
/// `set:{id}` subject a leading `"{id}: "` naming that same set dropped (the subject carries the id and follows a
/// rename). The shown text does not change.
pub fn normalise_sentence(subject: &str, s: &str) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if let (Some(id), Some((p, rest))) = (subject.strip_prefix("set:"), s.split_once(": ")) {
        if same_id(p, id) {
            return rest.to_string();
        }
    }
    s
}

/// Note RL6: the mark of the path in game slot `n` of set `id` as one no file has to be at. The exact path, not a
/// sentence: `old kit` and `old  kit` are two folders.
pub fn slot_path_mark(id: &str, n: u8, path: &str) -> IntendedKey {
    IntendedKey {
        code: SLOT_PATH_MISSING.into(),
        subject: format!("set:{id}"),
        sentence: format!("slot {n}: {}", slot_path_key(path)),
    }
}

/// A stored mark: an inline table with string `code`, `subject` and `sentence`; anything else is not one.
fn intended_of(v: &Value) -> Option<IntendedKey> {
    let t = v.as_inline_table()?;
    let s = |k: &str| t.get(k)?.as_str().map(str::to_string);
    Some(IntendedKey {
        code: s("code")?,
        subject: s("subject")?,
        sentence: s("sentence")?,
    })
}

/// The set id a stored mark names, if it marks a set.
fn marked_set(v: &Value) -> Option<String> {
    Some(intended_of(v)?.subject.strip_prefix("set:")?.to_string())
}

/// `subject` with a `set:` id, a `texture:` item key or a primary or Also job key folded as set ids and `[files]` keys fold
/// (Note BF): two subjects naming one set or file compare equal. A `nif:` game path is left as it is.
fn fold_subject(subject: &str) -> String {
    for kind in ["set:", "texture:", "file:", "also-file:"] {
        if let Some(key) = subject.strip_prefix(kind) {
            return format!("{kind}{}", fold_id(key));
        }
    }
    subject.to_string()
}

/// The line of `[project] intended` for `key`.
pub(crate) fn intended_line(key: &IntendedKey) -> Value {
    let mut t = toml_edit::InlineTable::new();
    t.insert("code", key.code.as_str().into());
    t.insert("subject", key.subject.as_str().into());
    t.insert("sentence", key.sentence.as_str().into());
    Value::InlineTable(t)
}

fn push_intended(arr: &mut Array, key: &IntendedKey) {
    insert_element(arr, arr.len(), intended_line(key));
}
fn remove_entries(arr: &mut Array, gone: impl Fn(&Value) -> bool) {
    for i in (0..arr.len()).rev() {
        if arr.get(i).is_some_and(&gone) {
            remove_element(arr, i);
        }
    }
}
fn folded(k: &IntendedKey) -> IntendedKey {
    IntendedKey {
        subject: fold_subject(&k.subject),
        ..k.clone()
    }
}

/// Source of `SetsDoc::rev`: one counter for every document, so a replaced document never reuses a revision (DECISIONS Note Y7).
static NEXT_REV: AtomicU64 = AtomicU64::new(1);
pub(crate) fn next_rev() -> u64 {
    NEXT_REV.fetch_add(1, Ordering::Relaxed)
}

/// (old, new) set ids.
pub(crate) type SetMoves = Vec<(String, String)>;

/// Folded old set id → new id.
type Renames<'a> = HashMap<String, &'a str>;

/// What one pair of `SetsDoc::retarget_autos` moves.
#[derive(Debug, Clone, PartialEq)]
enum Retarget {
    /// The `renamed_from` of the entry with this id, which the user named.
    Named(String),
    /// The entry under the old id, and every reference to it.
    Entry,
    /// The references alone: no entry is under the old id.
    References,
    /// Nothing: the old id is a created set's, or one the user gave another set.
    Nothing,
    /// Nothing: the new id stays taken (`split_retargets`).
    Stays,
}

pub struct SetsDoc {
    f: TomlFile,
    entries_cache: RefCell<Option<(u64, Arc<Vec<SetEntry>>)>>,
    /// `no_set_keys`, by revision.
    no_set_cache: RefCell<Option<(u64, Arc<BTreeSet<String>>)>>,
    /// `no_set_lowered`, by revision.
    no_set_lower_cache: RefCell<Option<(u64, Arc<HashSet<String>>)>>,
    /// `intended_keys`, by revision.
    intended_cache: RefCell<Option<(u64, Arc<BTreeSet<IntendedKey>>)>>,
    /// Note FC11: `<project root>/_sdc/generated.json` as last read or written: the records kept outside the undo
    /// history (the JSON hash tables), under the same keys as in this document. Written when a record is made, so it
    /// holds even when the document is never saved; a table it holds wins over the document's. Shared by `shared_shas`.
    side: Arc<serde_json::Map<String, Json>>,
    /// The clean baseline includes sidecar hashes and dropped keys (Note IO1) that the TOML on disk does not yet hold.
    sidecar_pending_save: bool,
    /// FS-C58: the last open, reload or read under the lock saw a link at `_sdc/generated.json`.
    side_link: bool,
    /// FS-C65: `_sdc/generated.json` was last seen as a file the writer refuses (a link, unreadable, or not a JSON
    /// object), so Review's copy never counts it as changed. FS-C66: set on open and reload, and again by every read
    /// under the lock; a write or an adopted valid object clears it.
    side_refused: bool,
    /// Note IO1: the removed PGPatcher keys the last open or reload dropped, until the model reports them.
    dropped_keys: Vec<&'static str>,
    /// The load dropped keys and no Save has written the file since (`migration_pending`).
    keys_unsaved: bool,
    /// The lists of what Tessalith wrote, from a batch's first edit of one to its `flush_lists`.
    lists: Option<HeldLists>,
}

/// `auto_normal`, `auto_recipe`, `auto_skin`, `auto_pbr` and `auto_data` while a batch edits them (Note PB5): each edit is a lookup, and
/// the document gets the result once. Readers use the held lists until the batch ends.
pub(crate) struct HeldLists {
    normal: BTreeMap<String, String>,
    /// `auto_skin` and `auto_type` as stored, entries nothing reads included.
    skin: [toml_edit::InlineTable; 2],
    /// The files of `auto_pbr` by their place in it.
    pbr: BTreeMap<usize, String>,
    pbr_at: HashMap<String, usize>,
    data: HashSet<String>,
    recipes: BTreeMap<String, String>,
    recipes_changed: bool,
    normal_changed: bool,
    /// By table: one that no edit changed is not written, whatever is there (Note PV).
    skin_changed: [bool; 2],
    pbr_changed: bool,
    /// `flush_lists` drops the normal and recipe marks whose `[files]` value is no longer the listed word.
    prune: bool,
}

impl HeldLists {
    fn changed(&self) -> bool {
        self.recipes_changed
            || self.normal_changed
            || self.skin_changed.contains(&true)
            || self.pbr_changed
    }

    fn fill_pbr(&mut self, keys: &[String]) {
        self.pbr.clear();
        self.pbr_at.clear();
        for k in keys {
            self.put_pbr(k, true);
        }
    }

    /// `key` on `auto_pbr`, at its end when new, or off it.
    pub(crate) fn put_pbr(&mut self, key: &str, on: bool) {
        if !on {
            if let Some(at) = self.pbr_at.remove(key) {
                self.pbr.remove(&at);
                self.pbr_changed = true;
            }
        } else if !self.pbr_at.contains_key(key) {
            let at = self.pbr.last_key_value().map_or(0, |(at, _)| at + 1);
            self.pbr.insert(at, key.to_string());
            self.pbr_at.insert(key.to_string(), at);
            self.pbr_changed = true;
        }
    }

    /// `record` for `key`, or none. The other entries stay as they are, and with none so does one that can't be read; the
    /// caller asks `record_blocked` before it stores one.
    pub(crate) fn put_skin(&mut self, key: &str, record: Option<DiffuseRecord>) {
        let facts = record.map(|r| {
            let mut t = toml_edit::InlineTable::new();
            t.insert("now", word(r.now));
            t.insert(
                if r.written { "before" } else { "inferred" },
                word(r.before),
            );
            Value::InlineTable(t)
        });
        let entries = [record.and_then(DiffuseRecord::string), facts];
        let tables = self.skin.iter_mut().zip(&mut self.skin_changed);
        for (((t, changed), v), name) in tables.zip(entries).zip(SKIN_KEYS) {
            *changed |= match v {
                Some(v) => {
                    set_key(t, key, v);
                    true
                }
                None => !t.get(key).is_some_and(|v| no_entry(name, v)) && remove_key(t, key),
            };
        }
    }

    /// Update the recorded subtype of `key`, or remove it.
    pub(crate) fn put_normal(&mut self, key: &str, word: Option<String>) {
        self.normal_changed |= match word {
            Some(w) => self.normal.insert(key.to_string(), w.clone()) != Some(w),
            None => self.normal.remove(key).is_some(),
        };
    }

    pub(crate) fn prune_normals(&mut self) {
        self.prune = true;
    }
}

/// Entry keys PGPatcher 2.5.0 removed; a project holding one loses it on open and reload (Note IO1).
const REMOVED_PGP_KEYS: [&str; 2] = ["cubemap", "lock_cubemap"];

/// Remove the removed keys from every `[[sets]]` and `[[pgp_sections]]` table of `doc`; the distinct keys, sorted.
fn strip_removed_keys(doc: &mut toml_edit::DocumentMut) -> Vec<&'static str> {
    let mut found: Vec<&'static str> = Vec::new();
    for name in ["sets", SECTIONS] {
        let Some(tables) = doc.get_mut(name).and_then(Item::as_array_of_tables_mut) else {
            continue;
        };
        for t in tables.iter_mut() {
            for key in REMOVED_PGP_KEYS {
                if t.remove(key).is_some() && !found.contains(&key) {
                    found.push(key);
                }
            }
        }
    }
    found.sort_unstable();
    found
}

/// Note FC11: the `[project]` key of the current PGPatcher JSON's hash (also a sidecar key).
pub(crate) const LAST_SHA: &str = "last_json_sha256";

/// Flatten a table into `prefix.key` paths; values only (nested tables recurse).
fn flatten(t: &dyn TableLike, prefix: &str, out: &mut Settings) {
    for (k, item) in t.iter() {
        let path = if prefix.is_empty() {
            k.to_string()
        } else {
            format!("{prefix}.{k}")
        };
        flatten_item(item, &path, out);
    }
}

/// `flatten` for the value or table at `path`.
fn flatten_item(item: &Item, path: &str, out: &mut Settings) {
    use crate::pgp::schema::{spec, KeyKind};
    let before = out.len();
    if let Some(t) = item.as_table_like() {
        flatten(t, path, out);
    } else if let Some(v) = toml_to_json(item) {
        out.insert(path.to_string(), v);
    }
    // Note NW10: tables without a value at a colour's key are a value the writer leaves out, not an unset one.
    let colour = |k: &str| spec(k).is_some_and(|s| matches!(s.kind, KeyKind::Rgb | KeyKind::Rgba));
    let tables = item.is_table_like() || item.is_array_of_tables();
    if tables && out.len() == before && colour(path) {
        out.insert(path.to_string(), Json::Object(Default::default()));
    }
}

/// An element of a list of names that Tessalith can't read, and so leaves there (Note PV).
fn no_text(v: &Value) -> bool {
    !v.is_str()
}

fn strings(item: Option<&Item>) -> Vec<String> {
    item.and_then(Item::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// The number of a slot's name in `borrow`, `txst`, `slot_links`, `lock` and `no_fill`, `slot02` included.
pub(crate) fn slot_no(name: &str) -> Option<u8> {
    name.strip_prefix("slot")?.parse().ok()
}

/// The keys of `t` under which `read` takes a value for slot `n` (`slot_no`), in reading order: the last one counts. A
/// line it can't read is the user's, and no write of a slot changes it.
fn slot_keys(t: &dyn TableLike, n: u8, read: fn(&Item) -> bool) -> Vec<String> {
    let of_n = (t.iter()).filter(|(k, v)| slot_no(k) == Some(n) && read(v));
    of_n.map(|(k, _)| k.to_string()).collect()
}

/// The key to write slot `n` under: the last spelling `read` takes, else one no line holds (`slot2`, `slot02`, ...).
fn slot_key(t: &dyn TableLike, n: u8, read: fn(&Item) -> bool) -> String {
    let mut name = n.to_string();
    slot_keys(t, n, read).pop().unwrap_or_else(|| loop {
        let key = format!("slot{name}");
        if !t.contains_key(&key) {
            break key;
        }
        name.insert(0, '0');
    })
}

/// What the reader of `borrow` takes.
fn borrow_line(v: &Item) -> bool {
    v.as_str().is_some()
}

/// What the reader of `slot_links` takes.
fn link_of(v: &Item) -> bool {
    SlotRef::of_item(v).is_some()
}

/// The entries an export reads: the first of each id, as ids compare.
pub(crate) fn first_entries(entries: &[SetEntry]) -> impl Iterator<Item = &SetEntry> {
    let mut seen = std::collections::HashSet::new();
    entries
        .iter()
        .filter(move |e| seen.insert(engine::sets::fold_id(&e.id)))
}

fn entry_of(t: &Table) -> Option<SetEntry> {
    let id = t.get("id")?.as_str()?.to_string();
    let mut settings = Settings::new();
    for (k, item) in t.iter() {
        if RESERVED.contains(&k) {
            continue;
        }
        flatten_item(item, k, &mut settings);
    }
    let block = |k: Kind| {
        t.get(k.key())
            .and_then(Item::as_table_like)
            .map(|b| block_of(b, k))
    };
    let (cs_txst, cs_mato) = (block(Kind::Txst), block(Kind::Mato));
    if let Some(b) = &cs_txst {
        cs_pbr::overlay(&mut settings, b);
    }
    let mut skin = Settings::new();
    if let Some(sub) = t.get("skin").and_then(Item::as_table_like) {
        flatten(sub, "", &mut skin);
    }
    let borrow = t
        .get("borrow")
        .and_then(Item::as_table_like)
        .map(|b| {
            b.iter()
                .filter_map(|(k, v)| Some((slot_no(k)?, v.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let txst = t.get("txst").and_then(Item::as_table_like).map(|b| {
        let text = |k: &str| {
            b.get(k)
                .and_then(Item::as_str)
                .map(str::to_string)
                .unwrap_or_default()
        };
        TxstMap {
            plugin: text("plugin"),
            formid: text("formid"),
            edid: text("edid"),
            base: Some(text("base")).filter(|s| !s.is_empty()),
            slots: b
                .iter()
                .filter_map(|(k, v)| {
                    let n = slot_no(k)?;
                    (1..=8).contains(&n).then_some((n, v.as_str()?.to_string()))
                })
                .collect(),
        }
    });
    let slot_links = t
        .get("slot_links")
        .and_then(Item::as_table_like)
        .map(|b| {
            b.iter()
                .filter_map(|(k, v)| {
                    let n = slot_no(k).filter(|n| (1..=8).contains(n))?;
                    Some((n, SlotRef::of_item(v)?))
                })
                .collect()
        })
        .unwrap_or_default();
    Some(SetEntry {
        id,
        created: t.get("created").and_then(Item::as_bool).unwrap_or(false),
        renamed_from: t
            .get("renamed_from")
            .and_then(Item::as_str)
            .map(str::to_string),
        add: strings(t.get("add")),
        remove: strings(t.get("remove")),
        share: strings(t.get("share")),
        borrow,
        shader: t
            .get("shader")
            .and_then(Item::as_str)
            .and_then(|s| s.parse().ok()),
        extra_locks: strings(t.get("lock"))
            .into_iter()
            .filter(|s| s.starts_with('_'))
            .map(|s| s.to_ascii_lowercase())
            .collect(),
        lock: strings(t.get("lock"))
            .iter()
            .filter_map(|s| slot_no(s))
            .collect(),
        txst,
        no_fill: strings(t.get("no_fill"))
            .iter()
            .filter_map(|s| slot_no(s))
            .collect(),
        slot_links,
        output_name: t
            .get("output_name")
            .and_then(Item::as_str)
            .map(str::to_string)
            .filter(|n| !n.is_empty()),
        cs_txst,
        cs_mato,
        cm: t.get("cm").and_then(Item::as_table_like).map(cm_block_of),
        xpmf: t.get("xpmf").and_then(Item::as_table_like).map(|b| {
            b.iter()
                .filter_map(|(k, i)| Some((k.to_string(), item_json(i)?)))
                .collect()
        }),
        skin,
        settings,
    })
}

#[cfg(test)]
thread_local! {
    pub(crate) static AUTO_NORMAL_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Recorder tables counted by `list_writes`.
#[cfg(feature = "test-hooks")]
pub const LIST_KEYS: [&str; 7] = [
    "auto_pbr",
    "auto_skin",
    "auto_type",
    "auto_normal",
    "auto_suggested",
    "auto_data",
    "auto_recipe",
];

#[cfg(feature = "test-hooks")]
thread_local! {
    static ENTRY_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static LIST_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static LIST_WRITES: std::cell::Cell<[usize; LIST_KEYS.len()]> = const { std::cell::Cell::new([0; LIST_KEYS.len()]) };
}

/// Tests (Note PB5): how many times this thread has read one of the whole lists of what Tessalith wrote (`auto_pbr`,
/// `auto_skin`, `auto_normal`, `auto_suggested`, `auto_data`, `auto_recipe`).
#[cfg(feature = "test-hooks")]
pub fn list_reads() -> usize {
    LIST_READS.with(std::cell::Cell::get)
}

/// Whole-document set parses on this thread.
#[cfg(feature = "test-hooks")]
pub fn entry_parses() -> usize {
    ENTRY_PARSES.with(std::cell::Cell::get)
}

fn list_read() {
    #[cfg(feature = "test-hooks")]
    LIST_READS.with(|c| c.set(c.get() + 1));
}

/// Tests (Note PB5): writes into a document on this thread, in `LIST_KEYS` order.
#[cfg(feature = "test-hooks")]
pub fn list_writes() -> [usize; LIST_KEYS.len()] {
    LIST_WRITES.with(std::cell::Cell::get)
}

/// Counts a write of `[project] key` where that is one of the lists.
fn list_write(_key: &str) {
    #[cfg(feature = "test-hooks")]
    {
        if let Some(i) = LIST_KEYS.iter().position(|l| *l == _key) {
            LIST_WRITES.with(|c| {
                let mut n = c.get();
                n[i] += 1;
                c.set(n);
            });
        }
    }
}

/// TX5: each outer None means the preference is independent of the restore step.
/// A missing path is itself a value the step can restore.
#[derive(Debug, Default)]
pub(crate) struct CrashPreferences {
    pub folder: Option<Option<PathBuf>>,
    pub review: Option<bool>,
    pub target: Option<Option<PathBuf>>,
}

impl SetsDoc {
    pub fn open(root: &Path) -> SetsDoc {
        Self::open_text(root).with_records()
    }

    /// A shader edit from the command must not save migration or record housekeeping.
    pub(crate) fn open_text(root: &Path) -> SetsDoc {
        let mut d = Self::of(TomlFile::open(root.join(FILE_NAME)));
        d.refuse_unusable();
        d
    }

    pub(crate) fn with_records(mut self) -> Self {
        self.load_sidecar();
        self.drop_removed_keys();
        self
    }

    /// The sets and their settings, to try an edit on.
    pub(crate) fn copy(&self) -> SetsDoc {
        Self::of(TomlFile::trial(self.f.doc.clone()))
    }

    fn of(f: TomlFile) -> SetsDoc {
        SetsDoc {
            f,
            entries_cache: RefCell::default(),
            no_set_cache: RefCell::default(),
            no_set_lower_cache: RefCell::default(),
            intended_cache: RefCell::default(),
            side: Default::default(),
            sidecar_pending_save: false,
            side_link: false,
            side_refused: false,
            dropped_keys: Vec::new(),
            keys_unsaved: false,
            lists: None,
        }
    }

    pub fn reload(&mut self) {
        self.lists = None;
        self.f.reload();
        self.refuse_unusable();
        self.load_sidecar();
        self.drop_removed_keys();
    }

    /// Takes a file with something [`unusable`] as `TomlFile::reload` takes broken TOML.
    fn refuse_unusable(&mut self) {
        let Some(why) = unusable(&self.f.doc) else {
            return;
        };
        self.f.error = Some(format!("{}: {why}", self.f.path.display()));
        self.f.doc = Default::default();
        self.f.saved_text.clear();
        self.f.baseline_text.clear();
    }

    /// Note PX27: takes out of the document what an export can't use. The file stays as it is.
    pub(crate) fn clean(&mut self) -> Cleaned {
        let was = self.text();
        let cleaned = project_clean::clean(&mut self.f.doc);
        if self.text() != was {
            self.f.touch();
        }
        cleaned
    }

    /// Note IO1: remove the keys PGPatcher 2.5.0 dropped from every `[[sets]]` and `[[pgp_sections]]` table. The change
    /// is not the user's edit, so the document stays clean (as for a sidecar record) and `needs_save` makes the next
    /// Save write it. Must run after `load_sidecar`, which resets the pending-save flag.
    fn drop_removed_keys(&mut self) {
        self.dropped_keys.clear();
        self.keys_unsaved = false;
        if self.read_only() {
            return;
        }
        self.dropped_keys = strip_removed_keys(&mut self.f.doc);
        if self.dropped_keys.is_empty() {
            return;
        }
        self.sidecar_pending_save = true;
        self.keys_unsaved = true;
        self.f.saved_text = self.text();
        self.f.baseline_text.clone_from(&self.f.saved_text);
        self.f.rev = next_rev();
    }

    /// Note IO1: the removed keys the last open or reload dropped, once: the model says so in one Messages line.
    pub(crate) fn take_dropped_keys(&mut self) -> Vec<&'static str> {
        std::mem::take(&mut self.dropped_keys)
    }

    /// Note IO1: keys stripped from a recovered text join the load's list, so its one line names them too.
    pub(crate) fn add_dropped_keys(&mut self, keys: &[&'static str]) {
        for k in keys {
            if !self.dropped_keys.contains(k) {
                self.dropped_keys.push(k);
            }
        }
        self.dropped_keys.sort_unstable();
    }

    /// Note IO1: the load dropped keys that no Save has written yet. Save is live for it although the user made no
    /// edit, and the close prompt (`user_dirty`) stays quiet.
    pub(crate) fn migration_pending(&self) -> bool {
        self.keys_unsaved && !self.read_only()
    }

    /// Note FC11: `<project root>/_sdc/generated.json`, beside `sdc-project.toml`.
    pub fn sidecar_path(&self) -> PathBuf {
        self.f.path.with_file_name("_sdc").join("generated.json")
    }

    /// FS-C58: the last open, reload or read under the lock saw a link at `_sdc/generated.json`, which Tessalith neither
    /// reads nor replaces (the drawer's standing row); one that sees a plain file, or none, clears it.
    pub fn sidecar_is_link(&self) -> bool {
        self.side_link
    }

    /// The last read saw something at `_sdc/generated.json` that takes no record: a link, bytes that are no JSON object, or
    /// what can't be read.
    pub(crate) fn sidecar_refused(&self) -> bool {
        self.side_refused
    }

    /// Note FC11: read the sidecar as the writer sees it (`see_sidecar`: the link check first, then one read).
    fn load_sidecar(&mut self) {
        let seen = see_sidecar(&self.sidecar_path());
        self.load_seen(seen);
    }

    /// Note FC11: take the records of the sidecar seen as `seen` (missing, unreadable or not a JSON object: nothing, as
    /// before it existed) and reconcile the document's readable copy from them. A value that differs is an unsaved
    /// edit; an equal one changes nothing. FS-C56: a link is never read, so its target's records are never imported;
    /// the next record lists it (`SideWrite::Refused` with `Link`), and `sidecar_is_link` says so (FS-C58).
    fn load_seen(&mut self, seen: Seen) {
        self.sidecar_pending_save = false;
        self.side_link = matches!(seen, Seen::Link);
        self.side_refused = seen.refused();
        let was_dirty = self.f.dirty;
        self.side = match seen {
            Seen::Bytes { map: Some(map), .. } => map.into(),
            _ => Default::default(),
        };
        if !self.read_only() && put_side_records(&self.side, &mut self.f.doc) {
            self.f.touch();
        }
        // Fix round 1 (controller ruling): applied quietly. The records are not the user's edits, so the document stays
        // clean (Discard leaves it clean too); the readable copy reaches `sdc-project.toml` with the next real Save.
        // Note FC14: only a document that was clean before; `TomlFile::open`/`reload` always leave it so today.
        if self.f.dirty && !was_dirty {
            self.f.dirty = false;
            self.sidecar_pending_save = true;
            self.f.saved_text = self.text();
            self.f.baseline_text.clone_from(&self.f.saved_text);
            self.f.user_dirty = false;
        }
    }

    /// A recovered `sdc-project.toml` as a restore takes it, and the removed keys it held (Note IO1): without them, and
    /// with the sidecar's hash records in place of its own, which describe the files on disk and may be newer than the
    /// crash (Note PX). Its text is `None` when it holds nothing to restore: no value beside those records differs
    /// from what `own`, this document's text, holds (an empty text beside values is an edit, Note SY1). `None` when it does not parse.
    pub(crate) fn recovered_text(
        &self,
        own: &str,
        text: &str,
    ) -> Option<(Option<String>, Vec<&'static str>)> {
        let mut doc: toml_edit::DocumentMut = text.parse().ok()?;
        let keys = strip_removed_keys(&mut doc);
        // Before the records go in: a table they replace loses its spelling and comments.
        let values = values_beside_records(&self.side, &doc.to_string());
        let own = values_beside_records(&self.side, own);
        let same = values.zip(own).is_some_and(|(a, b)| same_toml(&a, &b));
        if same {
            return Some((None, keys));
        }
        put_side_records(&self.side, &mut doc);
        Some((Some(doc.to_string()), keys))
    }

    /// Note FC11, Task 13: merge `changes` into `_sdc/generated.json` under `_sdc/generated.lock`, held from the read
    /// to the rename, then record them in the document's copy (if writable). The file is read once, the changes are
    /// applied per path to what it holds (another instance's paths and kinds stay), and the result is published bound
    /// to the hash it was merged from (absent: no-clobber), so a change by a program that is not Tessalith in between
    /// refuses the write (rule 1). A refusal leaves the file as it was and returns what is still to be recorded
    /// (`SideWrite::Refused`); no lock is held then. FS-C55: the document's own tables take the changes, so a record
    /// only it holds (an earlier refusal) stays; a lock timeout (`SideWrite::Locked`) records nothing in either file. A
    /// refused or failed write leaves the document's copy, which the next Save writes, as before the sidecar; Note
    /// FC14: the error is returned, since a read-only document has no such copy.
    pub fn record_changes(&mut self, changes: &SideChanges) -> std::io::Result<SideWrite> {
        let written = self.merge_into_sidecar(changes);
        self.record_beside(changes, written)
    }

    /// `record_changes` once the sidecar's part is over, `written` saying how it went: the document takes its copy.
    pub(crate) fn record_beside(
        &mut self,
        changes: &SideChanges,
        written: std::io::Result<SideWrite>,
    ) -> std::io::Result<SideWrite> {
        if matches!(written, Ok(SideWrite::Locked)) {
            return written;
        }
        for (kind, delta) in changes.tables.iter().filter(|(_, d)| !d.is_empty()) {
            let table = with_delta(self.doc_shas(kind), delta);
            self.record_project_hash(kind, shas_value(&table));
        }
        if let Some(sha) = &changes.last_json_sha256 {
            self.record_project_hash(LAST_SHA, sha.as_deref().map(Value::from));
        }
        if !matches!(written, Ok(SideWrite::Written | SideWrite::Unchanged)) {
            self.forget_in_side(changes);
        }
        written
    }

    /// The keys of `[project]` that `changes` names, each with whether this document's copy holds what they record.
    fn held_kinds<'a>(&'a self, changes: &'a SideChanges) -> impl Iterator<Item = (&'a str, bool)> {
        let tables = changes.tables.iter().filter(|(_, d)| !d.is_empty());
        let tables = tables.map(|(kind, delta)| {
            let held = self.doc_shas(kind);
            let same = delta.iter().all(|(p, sha)| held.get(p) == sha.as_ref());
            (kind.as_str(), same)
        });
        let last = changes.last_json_sha256.iter();
        tables.chain(last.map(|sha| (LAST_SHA, self.project_str(LAST_SHA) == *sha)))
    }

    /// The first key of `[project]` whose text keeps a hash of `changes` out of this document (Note RS1).
    pub(crate) fn unrecorded(&self, changes: &SideChanges) -> Option<String> {
        let (key, _) = self.held_kinds(changes).find(|(_, held)| !held)?;
        Some(format!("project.{key}"))
    }

    /// A record the sidecar did not take is read from the document's copy: dropped from the in-memory sidecar when the
    /// document is writable and holds it. Of a table that the document took in part, the sidecar's copy gets that part and
    /// keeps its old records of the rest.
    fn forget_in_side(&mut self, changes: &SideChanges) {
        if self.read_only() {
            return;
        }
        let held: Vec<String> = (self.held_kinds(changes))
            .filter(|(_, held)| *held)
            .map(|(key, _)| key.to_string())
            .collect();
        let mut side = (*self.side).clone();
        for (kind, delta) in &changes.tables {
            let doc = self.doc_shas(kind);
            if let Some(Json::Object(old)) = side.get_mut(kind) {
                for (p, sha) in delta.iter().filter(|(p, sha)| doc.get(*p) == sha.as_ref()) {
                    match sha {
                        Some(sha) => old.insert(p.clone(), sha.as_str().into()),
                        None => old.remove(p),
                    };
                }
            }
        }
        side.retain(|key, _| !held.contains(key));
        self.side = side.into();
        self.f.rev = next_rev();
    }

    fn lock_path(&self) -> PathBuf {
        self.sidecar_path().with_file_name("generated.lock")
    }

    /// `changes` applied to what the sidecar file holds. Note PX: a table it lacks starts from this document only while
    /// `sdc-project.toml` is the file this document read (else an error): the new table would hide a record another
    /// window saved there since.
    fn merged(
        &self,
        disk: &serde_json::Map<String, Json>,
        changes: &SideChanges,
    ) -> std::io::Result<serde_json::Map<String, Json>> {
        if changes.starts_a_table(disk) && self.changed_on_disk() {
            return Err(std::io::Error::other(SaveError::ChangedOnDisk.to_string()));
        }
        let mut merged = disk.clone();
        changes.apply(&mut merged, |kind| self.doc_shas(kind));
        Ok(merged)
    }

    fn merge_into_sidecar(&mut self, changes: &SideChanges) -> std::io::Result<SideWrite> {
        if changes.is_empty() {
            return Ok(SideWrite::Unchanged);
        }
        let Some(_lock) = FileLock::take(&self.lock_path(), SIDE_LOCK_WAIT)? else {
            return Ok(SideWrite::Locked);
        };
        let path = self.sidecar_path();
        let seen = see_sidecar(&path);
        self.observe(&seen);
        let (disk, first) = match seen {
            Seen::Absent => (serde_json::Map::new(), Observation::Absent),
            Seen::Bytes {
                sha256,
                map: Some(map),
            } => (map, Observation::Present { sha256 }),
            refused => return Ok(cannot_merge(refused, changes)),
        };
        let merged = self.merged(&disk, changes)?;
        if merged == disk {
            return Ok(self.adopt(disk));
        }
        self.publish_merged(&path, merged, first, changes)
    }

    /// The file already holds what the merge makes (the equal shortcut compares with the file, not with memory): it is
    /// not written, and memory takes what the file holds.
    fn adopt(&mut self, disk: serde_json::Map<String, Json>) -> SideWrite {
        // FS-C66: a valid object read under the lock.
        self.side_refused = false;
        if *self.side != disk {
            self.side = disk.into();
            self.f.rev = next_rev();
        }
        SideWrite::Unchanged
    }

    /// FS-C67: what a read under the lock saw replaces the in-memory pair, whatever the write then does: a JSON object
    /// is taken (even when the write is then refused), and a link, unreadable file or malformed bytes leave an empty map
    /// and set `side_refused`, as a load does. A successful publication replaces both again (`publish_merged`). The link
    /// flag follows this read too (FS-C58), so the drawer's standing row shows what the last read saw.
    fn observe(&mut self, seen: &Seen) {
        let side = match seen {
            Seen::Bytes { map: Some(map), .. } => map.clone(),
            _ => serde_json::Map::new(),
        };
        self.side_refused = seen.refused();
        self.side_link = matches!(seen, Seen::Link);
        if *self.side != side {
            self.side = side.into();
            self.f.rev = next_rev();
        }
    }

    /// Task 13: Overwrite on a `Sidecar` row. Under the lock the file is read again and must still hold the bytes the
    /// row showed (`approved_sha256`), else `ChangedSinceApproved`. `pending` is merged into those bytes when they are
    /// JSON (another writer's entries stay), else into an empty map, and published bound to the approved hash. Needs no
    /// document: it works while `sdc-project.toml` is read-only.
    pub fn overwrite_sidecar(
        &mut self,
        approved_sha256: &str,
        pending: &SideChanges,
    ) -> std::io::Result<SideWrite> {
        let Some(_lock) = FileLock::take(&self.lock_path(), SIDE_LOCK_WAIT)? else {
            return Ok(SideWrite::Locked);
        };
        let path = self.sidecar_path();
        let seen = see_sidecar(&path);
        self.observe(&seen);
        let (disk, first) = match seen {
            Seen::Bytes { sha256, map } if sha256 == approved_sha256 => {
                (map, Observation::Present { sha256 })
            }
            seen @ (Seen::Link | Seen::Unreadable(_)) => return Ok(cannot_merge(seen, pending)),
            seen => {
                let observation = match seen {
                    Seen::Bytes { sha256, .. } => Observation::Present { sha256 },
                    _ => Observation::Absent,
                };
                return Ok(SideWrite::Refused {
                    reason: NotWrittenReason::ChangedSinceApproved,
                    observation,
                    pending: pending.clone(),
                    staged_left: None,
                });
            }
        };
        let merged = self.merged(disk.as_ref().unwrap_or(&serde_json::Map::new()), pending)?;
        // Bytes that were not JSON are always replaced; JSON that already holds the merge is left as it is.
        if disk.is_some_and(|disk| disk == merged) {
            return Ok(self.adopt(merged));
        }
        self.publish_merged(&path, merged, first, pending)
    }

    /// The tail of both writers: `merged` is published bound to what `first` observed.
    fn publish_merged(
        &mut self,
        path: &Path,
        mut merged: serde_json::Map<String, Json>,
        first: Observation,
        pending: &SideChanges,
    ) -> std::io::Result<SideWrite> {
        // The key an earlier version kept here (Note GV1): read as nothing, dropped by the next write.
        merged.remove(GENERATED);
        let bytes = serde_json::to_vec_pretty(&merged).map_err(std::io::Error::other)?;
        let claim = Claim {
            approved_sha256: match &first {
                Observation::Present { sha256 } => Some(sha256),
                _ => None,
            },
            ..Claim::default()
        };
        match engine::publish::publish(path, &bytes, &claim, Some(first.clone()))? {
            Outcome::Done { .. } => {
                self.side = merged.into();
                // FS-C66: the file now holds this object, whatever the last load saw.
                self.side_refused = false;
                // The getters read the sidecar first: a cache keyed on `rev` must see the change, even in a read-only
                // document.
                self.f.rev = next_rev();
                Ok(SideWrite::Written)
            }
            Outcome::NotWritten(nw) => Ok(refused_by(nw, pending)),
        }
    }

    /// Changes on every edit, restore and reload (the set-view cache key).
    pub fn rev(&self) -> u64 {
        self.f.rev
    }

    pub(crate) fn text_sig(&self) -> u64 {
        self.f.text_sig()
    }

    /// The text last loaded or saved (`TomlFile::saved_text`): it changes on every save and reload (Note JS5, N-26).
    pub fn saved_text(&self) -> &str {
        &self.f.saved_text
    }
    pub(crate) fn disk_sha256(&self) -> Option<&str> {
        self.f.disk_sha256.as_deref()
    }

    pub fn path(&self) -> &Path {
        &self.f.path
    }
    pub fn is_dirty(&self) -> bool {
        self.f.dirty
    }
    pub(crate) fn needs_save(&self) -> bool {
        !self.read_only()
            && (self.is_dirty() || self.sidecar_pending_save || self.text() != self.saved_text())
    }
    /// Whether what `rename_refs` and `retarget_autos` can change differs from what the file has: the sets, the groups,
    /// their order and the intended marks. The other settings of `[project]` hold no set id.
    pub(crate) fn sets_unsaved(&self) -> bool {
        let sets = |text: &str| -> Option<toml::Value> {
            let mut all: toml::Table = toml::from_str(text).ok()?;
            let mut project = all.remove("project");
            let project = project.as_mut().and_then(toml::Value::as_table_mut);
            let mut project = project.map(std::mem::take).unwrap_or_default();
            project.retain(|key, _| ["order", "intended"].contains(&key));
            all.insert("project".into(), project.into());
            Some(all.into())
        };
        let (saved, now) = (sets(self.saved_text()), sets(&self.text()));
        !saved.zip(now).is_some_and(|(a, b)| same_toml(&a, &b))
    }
    /// `TomlFile::write_off`.
    pub(crate) fn write_off(&self) -> Option<crate::project::SaveError> {
        self.f.write_off()
    }
    /// Counts what differs from the file as the user's own change, which a close asks about. A hash record is written to
    /// the baseline as well, so it alone would not count.
    pub(crate) fn keep_as_edit(&mut self) {
        let text = self.text();
        self.f.baseline_text.clone_from(&self.f.saved_text);
        self.f.before_switch = None;
        self.f.update_user_dirty(&text);
    }

    /// A save-if-clean site may persist a pending automatic normal listing. Other pending writes still wait for Save.
    pub fn defer_record_save(&self) -> bool {
        if !self.is_dirty() {
            return false;
        }
        if self.user_dirty() {
            return true;
        }
        let mut saved = self
            .saved_text()
            .parse()
            .expect("saved text is serialized TOML");
        let listing = Self::type_listing(&self.f.doc);
        !put_types(&mut saved, &listing) || saved.to_string() != self.text()
    }

    pub fn user_dirty(&self) -> bool {
        self.f.user_dirty
    }
    /// Put the flag back after a write that left the text as it was.
    pub fn set_dirty(&mut self, dirty: bool) {
        self.f.set_dirty(dirty);
    }
    pub fn read_only(&self) -> bool {
        self.f.read_only()
    }
    pub fn error(&self) -> Option<&str> {
        self.f.error.as_deref()
    }
    pub fn changed_on_disk(&self) -> bool {
        self.f.changed_on_disk()
    }

    pub fn text(&self) -> String {
        debug_assert!(
            !self.lists.as_ref().is_some_and(HeldLists::changed),
            "a list edit not in the text"
        );
        self.f.text()
    }

    /// `TomlFile::hold`, around a batch's writes.
    pub(crate) fn hold(&mut self) {
        self.f.hold();
    }
    pub(crate) fn release(&mut self) {
        self.lists = None;
        self.f.release();
    }
    pub(crate) fn is_held(&self) -> bool {
        self.f.is_held()
    }

    /// Edit the lists of what Tessalith wrote: at once, or, in a batch, at its `flush_lists`.
    pub(crate) fn edit_lists(&mut self, edit: impl FnOnce(&mut HeldLists)) {
        if self.read_only() {
            return;
        }
        let mut lists = self.lists.take().unwrap_or_else(|| {
            let mut l = HeldLists {
                normal: self.recorded_types(),
                skin: self.skin_tables(),
                pbr: BTreeMap::new(),
                pbr_at: HashMap::new(),
                data: self.auto_data().into_iter().collect(),
                recipes: doc_table(&self.f.doc, "auto_recipe"),
                recipes_changed: false,
                normal_changed: false,
                skin_changed: [false; 2],
                pbr_changed: false,
                prune: false,
            };
            l.fill_pbr(&self.auto_pbr());
            l.pbr_changed = false;
            l
        });
        edit(&mut lists);
        if self.is_held() {
            self.lists = Some(lists);
        } else {
            self.write_lists(lists);
        }
    }

    /// Write a batch's list edits into the document; `files` is the batch's project document after its writes.
    pub(crate) fn flush_lists(&mut self, files: &crate::project::ProjectDoc) {
        let Some(mut l) = self.lists.take() else {
            return;
        };
        if l.prune {
            let n = l.normal.len();
            l.normal.retain(|k, w| {
                files
                    .file_value(k, "subtype")
                    .as_ref()
                    .and_then(Json::as_str)
                    == Some(w.as_str())
            });
            l.normal_changed |= l.normal.len() != n;
            l.recipes_changed |= prune_recipes(&mut l.recipes, files);
        }
        self.write_lists(l);
    }

    fn write_lists(&mut self, l: HeldLists) {
        let tables = SKIN_KEYS.into_iter().zip(l.skin).zip(l.skin_changed);
        for ((name, t), _) in tables.filter(|(_, changed)| *changed) {
            self.set_edited(name, (!t.is_empty()).then_some(Value::InlineTable(t)));
        }
        if l.pbr_changed {
            let arr: Array = l.pbr.values().map(String::as_str).collect();
            self.set_project("auto_pbr", (!arr.is_empty()).then_some(Value::Array(arr)));
        }
        if l.recipes_changed {
            self.set_project("auto_recipe", shas_value(&l.recipes));
        }
        if l.normal_changed {
            self.set_recorded_types(&l.normal);
        }
    }

    /// Replace the document with `text` (undo/redo): an unsaved change. Ignored while read-only, and for a text that is
    /// [`unrestorable`].
    pub fn restore(&mut self, text: &str) {
        self.lists = None;
        if unrestorable(text).is_some() {
            return;
        }
        self.f.restore(text);
    }

    /// Ordinary steps keep all three preferences as well as the export records.
    pub fn restore_keeping_json_sha(&mut self, text: &str) {
        if !self.read_only() && self.text() == text {
            self.f.reconcile(text);
            return;
        }
        self.restore_step(text, &mut CrashPreferences::default());
    }

    pub(crate) fn crash_preferences(&self) -> CrashPreferences {
        CrashPreferences {
            folder: Some(self.export_folder()),
            review: Some(self.export_without_review()),
            target: Some(self.target_mod()),
        }
    }

    /// TX5: only a preference still following the step can change sides.
    pub(crate) fn restore_step(&mut self, text: &str, expected: &mut CrashPreferences) {
        if self.read_only() {
            return;
        }

        // Undo never changes the exported files. Keep the document's own records
        // even when the sidecar has newer ones (FC11).
        let last = self.project_str(LAST_SHA);
        let shas = HASH_KEYS.map(|k| (k, self.doc_shas(k)));
        let folder = self.export_folder();
        let review = self.export_without_review();
        let target = self.target_mod();
        self.restore(text);
        // A change outside a picker also detaches the preference for good.
        fn keep<T: Eq>(expected: &mut Option<T>, live: T, restored: T) -> Option<T> {
            if expected.as_ref() == Some(&live) {
                *expected = Some(restored);
                None
            } else {
                *expected = None;
                (live != restored).then_some(live)
            }
        }
        if let Some(path) = keep(&mut expected.folder, folder, self.export_folder()) {
            let v = path.map(|p| Value::from(p.to_string_lossy().as_ref()));
            self.set_project("export_folder", v);
        }
        if let Some(on) = keep(&mut expected.review, review, self.export_without_review()) {
            self.set_export_without_review(on);
        }
        if let Some(path) = keep(&mut expected.target, target, self.target_mod()) {
            self.set_target_mod(path.as_deref());
        }
        // After the preferences, where an export adds them: another order would count as an edit.
        if self.project_str(LAST_SHA) != last {
            self.set_project(LAST_SHA, last.map(Value::from));
        }
        for (key, table) in shas {
            if key != LAST_SHA && self.doc_shas(key) != table {
                self.set_shas(key, &table);
            }
        }
        self.f.reconcile(&self.text());
    }

    pub fn save(&mut self, force: bool) -> Result<(), SaveError> {
        self.f.save(force)?;
        self.sidecar_pending_save = false;
        self.keys_unsaved = false;
        // Review must see a successful save even when the dirty flag was already clear.
        self.f.rev = next_rev();
        Ok(())
    }

    fn project_str(&self, key: &str) -> Option<String> {
        self.f
            .doc
            .get("project")?
            .get(key)?
            .as_str()
            .map(str::to_string)
    }

    fn set_project(&mut self, key: &str, v: Option<Value>) {
        if self.read_only() {
            return;
        }
        list_write(key);
        if put_project(&mut self.f.doc, key, v) {
            self.f.touch();
        }
    }

    /// `set_project` of an edited clone of the stored value: it has the comments, each where the edit left it, and
    /// `set_value` takes a new one.
    fn set_edited(&mut self, key: &str, v: Option<Value>) {
        if self.read_only() {
            return;
        }
        let stored = self.f.doc.get_mut("project").and_then(|p| p.get_mut(key));
        match (stored.and_then(Item::as_value_mut), v) {
            (Some(old), Some(v)) if old.type_name() == v.type_name() => {
                list_write(key);
                if old.to_string() != v.to_string() {
                    *old = v;
                    self.f.touch();
                }
            }
            (_, v) => self.set_project(key, v),
        }
    }

    /// Owner ruling (Note BV6): `[project] export_folder`, this project's export folder (GUI-only state).
    pub fn export_folder(&self) -> Option<std::path::PathBuf> {
        self.export_folder_ref().map(Path::to_owned)
    }

    pub(crate) fn export_folder_ref(&self) -> Option<&Path> {
        Some(Path::new(
            self.f.doc.get("project")?.get("export_folder")?.as_str()?,
        ))
    }
    pub fn set_export_folder(&mut self, path: &std::path::Path) {
        self.set_project(
            "export_folder",
            Some(Value::from(path.to_string_lossy().as_ref())),
        );
    }

    /// `[project] export_without_review`, this project's opt-out of Review before an export (GUI-only; absent = off).
    pub fn export_without_review(&self) -> bool {
        self.f
            .doc
            .get("project")
            .and_then(|p| p.get("export_without_review"))
            .and_then(Item::as_bool)
            .unwrap_or(false)
    }
    pub fn set_export_without_review(&mut self, on: bool) {
        self.set_project("export_without_review", on.then(|| Value::from(true)));
    }

    /// Note HL: `[project] target_mod`, the mod folder being worked on (an absolute path; GUI-only state).
    pub fn target_mod(&self) -> Option<std::path::PathBuf> {
        self.project_str("target_mod").map(std::path::PathBuf::from)
    }
    pub fn set_target_mod(&mut self, p: Option<&std::path::Path>) {
        self.set_project(
            "target_mod",
            p.map(|p| Value::from(p.to_string_lossy().as_ref())),
        );
    }

    /// TA10: `[project] also_location`, where this project's Also export writes its three folders.
    pub fn also_location(&self) -> Option<std::path::PathBuf> {
        self.project_str("also_location")
            .map(std::path::PathBuf::from)
    }
    pub fn set_also_location(&mut self, path: &std::path::Path) {
        self.set_project(
            "also_location",
            Some(Value::from(path.to_string_lossy().as_ref())),
        );
    }

    pub fn json_name(&self) -> Option<String> {
        self.project_str("json_name")
    }
    pub fn set_json_name(&mut self, name: Option<&str>) {
        self.set_project("json_name", name.map(Value::from));
    }
    /// Note FC11: the sidecar's record first, then the document's.
    pub fn last_json_sha256(&self) -> Option<String> {
        match self.side.get(LAST_SHA).and_then(Json::as_str) {
            Some(s) => Some(s.to_string()),
            None => self.project_str(LAST_SHA),
        }
    }
    pub fn set_last_json_sha256(&mut self, sha: &str) -> std::io::Result<SideWrite> {
        self.record_changes(&SideChanges {
            last_json_sha256: Some(Some(sha.to_string())),
            ..SideChanges::default()
        })
    }

    /// The PGPatcher JSON's per-name records and the legacy scalar, as one change for `record_changes`. `touched`: as
    /// in `record_table`.
    pub fn pgp_changes(
        &self,
        shas: &BTreeMap<String, String>,
        touched: &BTreeSet<String>,
        last_sha: &str,
    ) -> SideChanges {
        let mut changes = SideChanges::of_table(PGP_SHA, &self.shas(PGP_SHA), shas, touched);
        changes.last_json_sha256 = Some(Some(last_sha.to_string()));
        changes
    }

    /// A hash table: the sidecar's copy when it has one (Note FC11), else the document's.
    fn shas(&self, key: &str) -> BTreeMap<String, String> {
        match self.side.get(key) {
            Some(Json::Object(o)) => side_table(o),
            _ => self.doc_shas(key),
        }
    }

    fn doc_shas(&self, key: &str) -> BTreeMap<String, String> {
        doc_table(&self.f.doc, key)
    }

    fn set_shas(&mut self, key: &str, shas: &BTreeMap<String, String>) {
        self.set_project(key, shas_value(shas));
    }

    /// One hash table as recorded now (Note FC11).
    pub fn recorded_shas(&self, table: HashTable) -> BTreeMap<String, String> {
        self.shas(table.key())
    }

    /// Whether one of `tables` records a hash under exactly a key, as `recorded_shas` reads them now, for a worker: the
    /// sidecar is shared, and only a table it lacks is copied, from the document.
    pub(crate) fn shared_shas<const N: usize>(
        &self,
        tables: [HashTable; N],
    ) -> impl Fn(&str, &str) -> bool + Send + 'static {
        let side = self.side.clone();
        let tables = tables.map(|t| {
            let of_side = matches!(side.get(t.key()), Some(Json::Object(_)));
            (t.key(), (!of_side).then(|| self.doc_shas(t.key())))
        });
        move |key, sha| {
            let of = |(table, doc): &(&str, Option<BTreeMap<String, String>>)| match doc {
                Some(t) => t.get(key).is_some_and(|s| s == sha),
                None => side[*table].get(key).and_then(Json::as_str) == Some(sha),
            };
            tables.iter().any(of)
        }
    }

    /// A hash table made now, recorded as the paths it changes (FS-C53) and the paths in `touched` (FS-C54: the files
    /// the run wrote or adopted, so a record only the document holds reaches the sidecar), in the document's copy (if
    /// writable) and in the sidecar (Note FC11). Err: the sidecar was not written (Note FC14).
    pub fn record_table(
        &mut self,
        table: HashTable,
        shas: &BTreeMap<String, String>,
        touched: &BTreeSet<String>,
    ) -> std::io::Result<SideWrite> {
        let changes = self.table_changes(table, shas, touched);
        self.record_changes(&changes)
    }

    /// The change `record_table` records, for a caller that needs it afterwards (FS-C59).
    pub fn table_changes(
        &self,
        table: HashTable,
        shas: &BTreeMap<String, String>,
        touched: &BTreeSet<String>,
    ) -> SideChanges {
        let key = table.key();
        SideChanges::of_table(key, &self.shas(key), shas, touched)
    }

    fn record_project_hash(&mut self, key: &str, value: Option<Value>) {
        if self.read_only() {
            return;
        }
        self.set_project(key, value.clone());
        let mut baseline = self
            .f
            .baseline_text
            .parse::<toml_edit::DocumentMut>()
            .expect("baseline is serialized TOML");
        if put_project(&mut baseline, key, value) {
            self.f.baseline_text = baseline.to_string();
        }
        self.f.update_user_dirty(&self.text());
    }

    /// E7 (ruling 3c-46): a copy of the records as they are now, for Review to apply the hash records an export would
    /// make and read which of the two files they change. Nothing is written.
    pub fn record_preview(&self) -> RecordPreview {
        RecordPreview {
            doc: self.f.doc.clone(),
            side: (*self.side).clone(),
            read_only: self.read_only(),
            side_refused: self.side_refused,
            side_changed: false,
        }
    }

    pub fn cs_pbr_shas(&self) -> BTreeMap<String, String> {
        self.shas(CS_SHA)
    }

    pub fn pgp_json_shas(&self) -> BTreeMap<String, String> {
        self.shas(PGP_SHA)
    }

    pub fn cm_json_shas(&self) -> BTreeMap<String, String> {
        self.shas(CM_SHA)
    }

    pub fn xpmf_shas(&self) -> BTreeMap<String, String> {
        self.shas(XPMF_SHA)
    }

    pub fn cs_skin_shas(&self) -> BTreeMap<String, String> {
        self.shas(CS_SKIN_SHA)
    }

    pub fn hair_shas(&self) -> BTreeMap<String, String> {
        self.shas(HAIR_SHA)
    }

    pub fn copy_shas(&self) -> BTreeMap<String, String> {
        self.shas(COPY_SHA)
    }

    pub fn order(&self) -> Vec<String> {
        strings(self.f.doc.get("project").and_then(|p| p.get("order")))
    }
    pub fn set_order(&mut self, ids: &[String]) {
        let old = self.f.doc.get("project").and_then(|p| p.get("order"));
        let arr = list_beside(old, ids, no_text);
        self.set_project("order", Some(Value::Array(arr)));
    }

    /// Note HF4: the `[[groups]]` tables, in file order. A table with no name is skipped, a repeated name (ignoring
    /// case) keeps its first table.
    pub fn groups(&self) -> Vec<SetGroup> {
        let mut out: Vec<SetGroup> = vec![];
        // By `fold_id`, as `same_id` compares: a menu asks for the groups every frame.
        let (mut names, mut seen) = (HashSet::new(), HashSet::new());
        let tables = self
            .f
            .doc
            .get(GROUPS)
            .and_then(Item::as_array_of_tables)
            .into_iter()
            .flatten();
        for t in tables {
            let Some(name) = t.get("name").and_then(Item::as_str) else {
                continue;
            };
            if !names.insert(fold_id(name)) {
                continue;
            }
            // Note HF4: a set is in one group: a hand edit listing it again (here or in a later group) is not read.
            let mut sets = strings(t.get("sets"));
            sets.retain(|s| seen.insert(fold_id(s)));
            out.push(SetGroup {
                name: name.to_string(),
                sets,
                excluded: t.get("excluded").and_then(Item::as_bool).unwrap_or(false),
            });
        }
        out
    }

    /// Note HF4: store `groups`, the ones `SetsDoc::groups` read with one edit made to them, as the `[[groups]]` tables (none
    /// left: the key goes). A group goes with its last set. Only what the edit changed is written: a table that is not read
    /// as a group, a set that is listed again and an element that is no text stay (Note PV).
    fn write_groups(&mut self, groups: &[SetGroup]) {
        let current = self.groups();
        // Each group with its place in `current`: by its name, or by where it stands when it is renamed.
        let place = |i: usize, g: &SetGroup| {
            let same = current.iter().position(|c| same_id(&c.name, &g.name));
            same.or_else(|| (current.len() == groups.len()).then_some(i))
        };
        let groups: Vec<(Option<usize>, &SetGroup)> = (groups.iter().enumerate())
            .map(|(i, g)| (place(i, g), g))
            .filter(|(at, g)| !g.sets.is_empty() || at.is_some_and(|c| current[c].sets.is_empty()))
            .collect();
        let equal =
            groups.len() == current.len() && groups.iter().zip(&current).all(|((_, g), c)| *g == c);
        if self.read_only() || equal {
            return;
        }
        let old = self.f.doc.get(GROUPS).and_then(Item::as_array_of_tables);
        let old: Vec<Table> = old.into_iter().flatten().cloned().collect();
        let table = |c: &SetGroup| {
            let named = |t: &Table| t.get("name")?.as_str().map(|n| same_id(n, &c.name));
            old.iter().position(|t| named(t) == Some(true))
        };
        let tables: Vec<Option<usize>> = current.iter().map(table).collect();
        let holds = |g: &SetGroup, s: &str| g.sets.iter().any(|x| same_id(x, s));
        // Left where it is listed again, a set that is taken out of its group would be in that one.
        let moved = |s: &str| {
            let was = current.iter().position(|g| holds(g, s));
            let now = groups.iter().find(|(_, g)| holds(g, s));
            now.map(|(at, _)| *at) != was.map(Some)
        };
        let mut out: Vec<(Option<usize>, Table)> = vec![];
        for (at, g) in &groups {
            let was = at.map(|c| &current[c]);
            let from = at.and_then(|c| tables[c]);
            let mut t = from.map_or_else(Table::new, |i| old[i].clone());
            if was.map(|c| &c.name) != Some(&g.name) {
                set_value(&mut t, "name", Value::from(g.name.as_str()));
            }
            let again = |s: &str| !holds(g, s);
            let listed = strings(t.get("sets"));
            if was.map(|c| &c.sets) != Some(&g.sets) || listed.iter().any(|s| again(s) && moved(s))
            {
                // A further listing of a set of this group has no effect, and stays with the set.
                let seen = RefCell::new(HashSet::new());
                let stays = |v: &Value| {
                    v.as_str().is_none_or(|s| match again(s) {
                        true => !moved(s),
                        false => !seen.borrow_mut().insert(fold_id(s)),
                    })
                };
                let sets = list_beside(t.get("sets"), &g.sets, stays);
                set_value(&mut t, "sets", Value::Array(sets));
            }
            if was.is_some_and(|c| c.excluded) != g.excluded {
                if g.excluded {
                    set_value(&mut t, "excluded", Value::from(true));
                } else {
                    t.remove("excluded");
                }
            }
            out.push((from, t));
        }
        for (i, t) in old.iter().enumerate() {
            if !tables.contains(&Some(i)) {
                let before = out
                    .iter()
                    .rposition(|(from, _)| from.is_some_and(|f| f < i));
                out.insert(before.map_or(0, |p| p + 1), (Some(i), t.clone()));
            }
        }
        if out.is_empty() {
            self.f.doc.remove(GROUPS);
        } else {
            let tables = self.tables_mut(GROUPS);
            tables.clear();
            out.into_iter().for_each(|(_, t)| tables.push(t));
        }
        self.f.touch();
    }

    /// Note HF4: put each of `ids` in the group `target` (`None`: in none), after taking it out of the group it was in; one
    /// that is in `target` keeps its place. A group left with no sets goes. The caller has checked the target (`Existing`
    /// exists, `New` is unused).
    pub fn move_to_group(&mut self, ids: &[String], target: &GroupTarget) {
        let mut groups = self.groups();
        let at = match target {
            GroupTarget::Existing(n) => groups.iter().find(|g| same_id(&g.name, n)),
            _ => None,
        };
        let there = |id: &str| at.is_some_and(|g| g.sets.iter().any(|s| same_id(s, id)));
        let ids: Vec<String> = ids.iter().filter(|i| !there(i)).cloned().collect();
        for g in &mut groups {
            g.sets.retain(|s| !ids.iter().any(|i| same_id(i, s)));
        }
        match target {
            GroupTarget::None => {}
            GroupTarget::Existing(n) => {
                if let Some(g) = groups.iter_mut().find(|g| same_id(&g.name, n)) {
                    g.sets.extend(ids.iter().cloned());
                }
            }
            GroupTarget::New(n) => groups.push(SetGroup {
                name: n.clone(),
                sets: ids,
                excluded: false,
            }),
        }
        self.write_groups(&groups);
    }

    /// Note HF4: rename group `old` to `new`; the caller has checked that `new` is free.
    pub fn rename_group(&mut self, old: &str, new: &str) {
        let mut groups = self.groups();
        if let Some(g) = groups.iter_mut().find(|g| same_id(&g.name, old)) {
            g.name = new.to_string();
        }
        self.write_groups(&groups);
    }

    /// Note HF4: remove group `name`; its sets stay.
    pub fn ungroup(&mut self, name: &str) {
        let mut groups = self.groups();
        groups.retain(|g| !same_id(&g.name, name));
        self.write_groups(&groups);
    }

    pub fn set_group_excluded(&mut self, name: &str, on: bool) {
        let mut groups = self.groups();
        if let Some(g) = groups.iter_mut().find(|g| same_id(&g.name, name)) {
            g.excluded = on;
        }
        self.write_groups(&groups);
    }

    /// Note HF4: every renamed set keeps its place in its group (a rename carries membership, as `order` does).
    fn rename_in_groups(&mut self, map: &Renames) {
        let mut groups = self.groups();
        for s in groups.iter_mut().flat_map(|g| g.sets.iter_mut()) {
            if let Some(to) = map.get(&fold_id(s)) {
                *s = to.to_string();
            }
        }
        self.write_groups(&groups);
    }

    /// Note HF1: the textures in no set (`[project] no_set`, `[files]`-style keys): not on a card, never written.
    pub fn no_set(&self) -> Vec<String> {
        strings(self.f.doc.get("project").and_then(|p| p.get("no_set")))
    }
    /// `no_set`, parsed once per revision (the model asks per item; match with `engine::sets::no_set_names`).
    pub fn no_set_keys(&self) -> Arc<BTreeSet<String>> {
        let rev = self.f.rev;
        if let Some((r, k)) = &*self.no_set_cache.borrow() {
            if *r == rev {
                return k.clone();
            }
        }
        let k: Arc<BTreeSet<String>> = Arc::new(self.no_set().into_iter().collect());
        *self.no_set_cache.borrow_mut() = Some((rev, k.clone()));
        k
    }
    /// The `no_set` keys lower-cased, for a lookup by a file's path forms (`AppModel::is_no_set`), by revision.
    pub fn no_set_lowered(&self) -> Arc<HashSet<String>> {
        let rev = self.f.rev;
        if let Some((r, k)) = &*self.no_set_lower_cache.borrow() {
            if *r == rev {
                return k.clone();
            }
        }
        let k: Arc<HashSet<String>> = Arc::new(
            self.no_set_keys()
                .iter()
                .map(|k| k.to_lowercase())
                .collect(),
        );
        *self.no_set_lower_cache.borrow_mut() = Some((rev, k.clone()));
        k
    }
    /// Put `key` in no set (`on`) or take it out; no edit when it already is as asked.
    pub fn set_no_set(&mut self, key: &str, on: bool) {
        if self.read_only() {
            return;
        }
        let mut keys = self.no_set();
        let n = keys.len();
        // Taken out: every key naming the file goes (the engine's rule), so it is in no set no more.
        keys.retain(|k| !(same_id(k, key) || (!on && engine::sets::no_set_names(k, key))));
        if on {
            keys.push(key.to_string());
        } else if keys.len() == n {
            return;
        }
        let old = self.f.doc.get("project").and_then(|p| p.get("no_set"));
        let arr = list_beside(old, &keys, no_text);
        self.set_project("no_set", (!arr.is_empty()).then_some(Value::Array(arr)));
    }

    /// Review E2: the readable marks of `[project] intended`, in the order they were made.
    pub fn intended(&self) -> Vec<IntendedKey> {
        self.intended_array()
            .map(|a| a.iter().filter_map(intended_of).collect())
            .unwrap_or_default()
    }
    /// `intended`, parsed once per revision, with each subject's key folded (`fold_subject`).
    pub fn intended_keys(&self) -> Arc<BTreeSet<IntendedKey>> {
        let rev = self.f.rev;
        if let Some((r, k)) = &*self.intended_cache.borrow() {
            if *r == rev {
                return k.clone();
            }
        }
        let k: Arc<BTreeSet<IntendedKey>> = Arc::new(self.intended().iter().map(folded).collect());
        *self.intended_cache.borrow_mut() = Some((rev, k.clone()));
        k
    }
    /// Whether `key` is marked, its subject's key compared folded as `set_intended` stores and finds it.
    pub fn is_intended(&self, key: &IntendedKey) -> bool {
        self.intended_keys().contains(&folded(key))
    }
    /// Mark `key` as intended (`on`) or take the mark off; no edit when it already is as asked. Controller ruling 9:
    /// the stored array is edited in place, so other entries (unreadable ones too) stay where and as they were.
    pub fn set_intended(&mut self, key: &IntendedKey, on: bool) {
        let want = folded(key);
        let has = |v: &Value| intended_of(v).is_some_and(|k| folded(&k) == want);
        self.edit_intended(|arr| {
            let had = arr.iter().any(has);
            if on && !had {
                push_intended(arr, key);
            } else if !on && had {
                remove_entries(arr, has);
            }
        });
    }

    /// Mark every key of `keys` not marked yet: one array edit and one touch, entries and formatting as
    /// `set_intended` writes them (Note NS6).
    pub fn set_intended_many(&mut self, keys: &[IntendedKey]) {
        self.edit_intended(|arr| {
            let mut seen: BTreeSet<IntendedKey> = arr
                .iter()
                .filter_map(intended_of)
                .map(|k| folded(&k))
                .collect();
            for key in keys {
                if seen.insert(folded(key)) {
                    push_intended(arr, key);
                }
            }
        });
    }

    /// Each mark `moved` gives a new key for takes it in its own line, so what else the line holds stays; with `true`
    /// the old line stays too (a copy). One array edit.
    pub(crate) fn move_intended(
        &mut self,
        moved: impl Fn(&IntendedKey) -> Option<(IntendedKey, bool)>,
    ) {
        let of = |v: &Value| intended_of(v).and_then(|k| moved(&k));
        if !(self.intended_array()).is_some_and(|a| a.iter().any(|v| of(v).is_some())) {
            return;
        }
        // The marks that are still there afterwards: a copy makes none of them twice.
        let mut there: BTreeSet<IntendedKey> = (self.intended_array().into_iter())
            .flat_map(|a| a.iter().filter_map(intended_of))
            .filter(|k| moved(k).is_none_or(|(_, copy)| copy))
            .map(|k| folded(&k))
            .collect();
        let write = |line: &mut Value, new: &IntendedKey| {
            let Some(t) = line.as_inline_table_mut() else {
                return;
            };
            for (field, text) in [("subject", &new.subject), ("sentence", &new.sentence)] {
                let Some(v) = t.get_mut(field).filter(|v| v.as_str() != Some(text)) else {
                    continue;
                };
                let decor = v.decor().clone();
                *v = Value::from(text.as_str());
                *v.decor_mut() = decor;
            }
        };
        self.edit_intended(|arr| {
            let mut i = 0;
            while i < arr.len() {
                match arr.get(i).and_then(of) {
                    Some((new, true)) if there.insert(folded(&new)) => {
                        let mut line = arr.get(i).expect("index in range").clone();
                        write(&mut line, &new);
                        i += 1;
                        insert_element(arr, i, line);
                    }
                    Some((new, false)) => write(arr.get_mut(i).expect("index in range"), &new),
                    Some((_, true)) | None => {}
                }
                i += 1;
            }
        });
    }

    /// Whether `[project]` is absent or a table. A scalar `project = "x"` parses, but nothing can be written under it.
    pub fn project_is_table(&self) -> bool {
        self.f.doc.get("project").is_none_or(|p| p.is_table_like())
    }

    /// Whether `set_intended` can write: false while read-only, when `project` is not a table, or when
    /// `[project] intended` is there but is not an array (a hand-written value the app leaves as written).
    pub fn intended_editable(&self) -> bool {
        let stored = self.f.doc.get("project").and_then(|p| p.get("intended"));
        !self.read_only()
            && self.project_is_table()
            && stored.is_none_or(|i| i.as_array().is_some())
    }

    /// `[project] intended` as stored. `None` when absent or not an array.
    fn intended_array(&self) -> Option<&Array> {
        self.f.doc.get("project")?.get("intended")?.as_array()
    }

    /// Edit a clone of `[project] intended` (empty when absent) and write it back; an array left empty removes the
    /// key. A key that is there but not an array is left as written.
    fn edit_intended(&mut self, edit: impl FnOnce(&mut Array)) {
        if !self.intended_editable() {
            return;
        }
        let mut arr = self.intended_array().cloned().unwrap_or_default();
        edit(&mut arr);
        self.set_edited("intended", (!arr.is_empty()).then_some(Value::Array(arr)));
    }

    /// Review E2: the marks on set `id` go with it (`delete_set`).
    fn drop_intended(&mut self, id: &str) {
        let on_set = |v: &Value| marked_set(v).is_some_and(|s| same_id(&s, id));
        if self.intended_array().is_some_and(|a| a.iter().any(on_set)) {
            self.edit_intended(|arr| remove_entries(arr, on_set));
        }
    }

    /// Note RL6: an answer about the path of game slot `n` of set `id` ends with that path (`set_value`).
    fn drop_slot_mark(&mut self, id: &str, n: u8) {
        let of_slot = slot_path_mark(id, n, "").sentence;
        let gone = |v: &Value| {
            let of_set = marked_set(v).is_some_and(|s| same_id(&s, id));
            of_set
                && intended_of(v).is_some_and(|k| {
                    k.code == SLOT_PATH_MISSING && k.sentence.starts_with(&of_slot)
                })
        };
        if self.intended_array().is_some_and(|a| a.iter().any(gone)) {
            self.edit_intended(|arr| remove_entries(arr, gone));
        }
    }

    /// Review E2: the marks on each renamed set follow it, in one pass (`rename_refs`).
    fn rename_intended(&mut self, map: &Renames) {
        let new_id = |v: &Value| marked_set(v).and_then(|s| map.get(&fold_id(&s)).copied());
        if !self
            .intended_array()
            .is_some_and(|a| a.iter().any(|v| new_id(v).is_some()))
        {
            return;
        }
        self.edit_intended(|arr| {
            for v in arr.iter_mut() {
                let Some(to) = new_id(v) else { continue };
                if let Some(s) = v.as_inline_table_mut().and_then(|t| t.get_mut("subject")) {
                    let decor = s.decor().clone();
                    *s = Value::from(format!("set:{to}"));
                    *s.decor_mut() = decor;
                }
            }
        });
    }

    /// Files whose sub-type was switched to its PBR counterpart because their set's diffuse became `pbr_albedo`
    /// (so a revert finds them). GUI bookkeeping in `[project]`: `sdc.toml` rejects unknown keys.
    pub fn auto_pbr(&self) -> Vec<String> {
        list_read();
        if let Some(l) = &self.lists {
            return l.pbr.values().cloned().collect();
        }
        strings(self.f.doc.get("project").and_then(|p| p.get("auto_pbr")))
    }
    /// Note TV3. Only an automatic change to RFAOS gives the next type change a recipe to revert.
    pub(crate) fn auto_recipe_has(&self, key: &str) -> bool {
        let value = match &self.lists {
            Some(l) => l.recipes.get(key).map(String::as_str),
            None => self
                .f
                .doc
                .get("project")
                .and_then(|p| p.get("auto_recipe"))
                .and_then(|t| t.get(key))
                .and_then(Item::as_str),
        };
        value == Some("rfaos")
    }

    pub(crate) fn recipe_editable(&self, key: &str) -> bool {
        let marks = self.f.doc.get("project").and_then(|p| p.get("auto_recipe"));
        !self.read_only()
            && self.project_is_table()
            && marks.is_none_or(|t| t.is_table_like() && t.get(key).is_none_or(Item::is_str))
    }

    /// On a fresh read, forgetting a dead mark is automatic. An explicit removal belongs to the user's step.
    pub(crate) fn prune_auto_recipes(&mut self, files: &crate::project::ProjectDoc, loaded: bool) {
        if self.read_only() {
            return;
        }
        let mut marks = doc_table(&self.f.doc, "auto_recipe");
        if prune_recipes(&mut marks, files) {
            let clean = loaded && !self.user_dirty();
            let was_dirty = self.f.dirty;
            self.set_project("auto_recipe", shas_value(&marks));
            if clean {
                self.f.baseline_text = self.text();
                self.f.user_dirty = false;
                if !was_dirty {
                    // As after `load_seen`: the next save writes it, and nothing waits for one.
                    self.f.dirty = false;
                    self.sidecar_pending_save = true;
                    self.f.saved_text.clone_from(&self.f.baseline_text);
                }
            }
        }
    }

    /// Record or release ownership of a recipe under its folded lookup stem.
    pub fn set_auto_recipe(&mut self, key: &str, on: bool) {
        if self.auto_recipe_has(key) == on {
            return;
        }
        self.edit_lists(|l| {
            if on {
                l.recipes.insert(key.into(), "rfaos".into());
            } else {
                l.recipes.remove(key);
            }
            l.recipes_changed = true;
        });
    }

    /// Whether `auto_pbr` holds `key`.
    pub(crate) fn auto_pbr_has(&self, key: &str) -> bool {
        match &self.lists {
            Some(l) => l.pbr_at.contains_key(key),
            None => self.listed("auto_pbr", key),
        }
    }
    fn listed(&self, list: &str, key: &str) -> bool {
        list_read();
        let l = self.f.doc.get("project").and_then(|p| p.get(list));
        l.and_then(Item::as_array)
            .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(key)))
    }
    pub fn set_auto_pbr(&mut self, keys: &[String]) {
        if let Some(l) = &mut self.lists {
            l.fill_pbr(keys);
            l.pbr_changed = true;
            return;
        }
        let mut arr = Array::new();
        for k in keys {
            arr.push(k.as_str());
        }
        self.set_project("auto_pbr", (!keys.is_empty()).then_some(Value::Array(arr)));
    }

    /// Notes DU7, PW: the diffuses whose type a shader pick changed.
    pub fn auto_skin(&self) -> BTreeMap<String, DiffuseRecord> {
        let stored = match &self.lists {
            Some(l) => l.skin.clone(),
            None => self.skin_tables(),
        };
        let keys = stored.iter().flat_map(|t| t.iter()).map(|(k, _)| k);
        let read = |k: &str| DiffuseRecord::read(stored[0].get(k), stored[1].get(k));
        keys.filter_map(|k| Some((k.to_string(), read(k)?)))
            .collect()
    }

    /// The place that keeps `record` from being stored for `key` (Note PV): a table it needs an entry in that holds
    /// something else, or an entry of `key` that can't be read. That one counts in both tables: they are read together.
    pub(crate) fn record_blocked(&self, key: &str, record: DiffuseRecord) -> Option<String> {
        let project = self.f.doc.get("project")?;
        let needed = [record.string().is_some(), true];
        SKIN_KEYS
            .into_iter()
            .zip(needed)
            .find_map(|(name, needed)| {
                let table = project.get(name)?;
                if no_record(name, table) {
                    return needed.then(|| format!("project.{name}"));
                }
                let entry = table.get(key)?.clone().into_value();
                let unread = entry.map_or(true, |v| no_entry(name, &v));
                unread.then(|| format!("project.{name}.{key}"))
            })
    }

    fn skin_tables(&self) -> [toml_edit::InlineTable; 2] {
        list_read();
        records_of_picks(&self.f.doc)
    }

    /// Note JS5 (N-17, N-27): the tangent-space normal sub-types Tessalith wrote, each with the word it wrote
    /// (`normal`, `landscape_normal` or `pbr_normal`). A key whose `[files]` sub-type no longer equals it is the
    /// user's. `[project] auto_normal`.
    pub fn auto_normal(&self) -> BTreeMap<String, String> {
        let mut types = self.recorded_types();
        types.retain(|_, word| normal_word(word));
        types
    }

    pub(crate) fn recorded_types(&self) -> BTreeMap<String, String> {
        #[cfg(test)]
        AUTO_NORMAL_READS.set(AUTO_NORMAL_READS.get() + 1);
        list_read();
        if let Some(l) = &self.lists {
            return l.normal.clone();
        }
        Self::type_listing(&self.f.doc)
    }

    pub(crate) fn baseline(&self) -> &str {
        &self.f.baseline_text
    }

    fn type_listing(doc: &toml_edit::DocumentMut) -> BTreeMap<String, String> {
        TYPE_LISTS
            .into_iter()
            .filter_map(|name| doc.get("project")?.get(name)?.as_table_like())
            .flat_map(|t| t.iter())
            .filter_map(|(k, v)| Some((k.to_string(), v.as_str()?.to_string())))
            .collect()
    }

    pub(crate) fn recorded_type(&self, key: &str) -> Option<&str> {
        if let Some(l) = &self.lists {
            return l.normal.get(key).map(String::as_str);
        }
        let project = self.f.doc.get("project")?;
        TYPE_LISTS
            .into_iter()
            .find_map(|name| project.get(name)?.get(key)?.as_str())
    }

    pub(crate) fn auto_normal_word(&self, key: &str) -> Option<&str> {
        self.recorded_type(key).filter(|w| normal_word(w))
    }

    pub(crate) fn unlist_normal(&mut self, key: &str) {
        if self.read_only() || self.recorded_type(key).is_none() {
            return;
        }
        if let Some(l) = &mut self.lists {
            l.normal.remove(key);
        }
        for name in TYPE_LISTS {
            take_out(&mut self.f.doc, &["project", name], key);
        }
        self.f.touch();
    }

    /// Store the recorder's file types, keeping tangent normals in their existing table.
    pub fn set_recorded_types(&mut self, keys: &BTreeMap<String, String>) {
        if let Some(l) = &mut self.lists {
            l.normal.clone_from(keys);
            l.normal_changed = true;
            return;
        }
        for (name, value) in type_values(keys) {
            self.set_project(name, value);
        }
    }

    pub fn set_auto_normal(&mut self, keys: &BTreeMap<String, String>) {
        if let Some(l) = &mut self.lists {
            l.normal.retain(|_, word| !normal_word(word));
            l.normal.extend(keys.clone());
            l.normal_changed = true;
            return;
        }
        self.set_project("auto_normal", shas_value(keys));
    }

    /// Replay just the recorder's changes. A shader pick or an explicit unlisting in this state still owns its keys.
    pub(crate) fn apply_auto_normals(
        text: &mut String,
        snapshot_files: Option<&str>,
        before: &BTreeMap<String, String>,
        after: &BTreeMap<String, String>,
    ) -> BTreeMap<String, String> {
        let Ok(mut doc) = text.parse::<toml_edit::DocumentMut>() else {
            return BTreeMap::new();
        };
        let mut removed = BTreeMap::new();
        let mut listing = Self::type_listing(&doc);
        let project = std::cell::LazyCell::new(|| {
            snapshot_files.map(|files| {
                crate::project::ProjectDoc::from_snapshot(files).expect("serialized project")
            })
        });
        for (key, old) in before {
            if !after.contains_key(key)
                && listing.get(key) == Some(old)
                && project.as_ref().is_none_or(|p| {
                    p.file_value(key, "subtype").as_ref().and_then(Json::as_str) != Some(old)
                })
            {
                listing.remove(key);
                removed.insert(key.clone(), old.clone());
            }
        }
        for (key, word) in after {
            if before.get(key) != Some(word) && listing.get(key) == before.get(key) {
                listing.insert(key.clone(), word.clone());
            }
        }
        if put_types(&mut doc, &listing) {
            *text = doc.to_string();
        }
        removed
    }

    pub(crate) fn touch_auto_normals(
        &mut self,
        before: &BTreeMap<String, String>,
        after: &BTreeMap<String, String>,
    ) -> BTreeMap<String, String> {
        if before == after {
            return BTreeMap::new();
        }
        let removed = Self::apply_auto_normals(&mut self.f.baseline_text, None, before, after);
        self.f.update_user_dirty(&self.text());
        removed
    }

    pub(crate) fn restore_normal_baseline(
        &mut self,
        saved_files: &str,
        restore: &BTreeMap<String, String>,
        prune: &BTreeMap<String, String>,
    ) {
        if restore.is_empty() && prune.is_empty() {
            return;
        }
        let files = std::cell::LazyCell::new(|| {
            crate::project::ProjectDoc::from_snapshot(saved_files)
                .expect("serialized files document")
        });
        let saved = std::cell::LazyCell::new(|| {
            Self::type_listing(&self.f.saved_text.parse().expect("serialized sets document"))
        });
        // Undo may restore a listing the user has since claimed and saved.
        let mut restore = restore.clone();
        restore.retain(|key, word| {
            saved.get(key) == Some(word)
                || files
                    .file_value(key, "subtype")
                    .as_ref()
                    .and_then(Json::as_str)
                    != Some(word)
        });
        Self::apply_auto_normals(&mut self.f.baseline_text, None, prune, &restore);
    }

    /// Note JS7 (N-10, N-27): the owner normals the share step wrote `alpha.policy = "data"` on; one that no longer
    /// holds `data` is the user's. `[project] auto_data`.
    pub fn auto_data(&self) -> Vec<String> {
        list_read();
        strings(self.f.doc.get("project").and_then(|p| p.get("auto_data")))
    }
    /// Whether `auto_data` holds `key`.
    pub(crate) fn auto_data_has(&self, key: &str) -> bool {
        match &self.lists {
            Some(l) => l.data.contains(key),
            None => self.listed("auto_data", key),
        }
    }
    pub fn set_auto_data(&mut self, keys: &[String]) {
        if let Some(l) = &mut self.lists {
            l.data = keys.iter().cloned().collect();
        }
        let mut arr = Array::new();
        for k in keys {
            arr.push(k.as_str());
        }
        self.set_project("auto_data", (!keys.is_empty()).then_some(Value::Array(arr)));
    }

    /// The `[[sets]]` entries, parsed once per revision (REPORT #9).
    pub fn entries(&self) -> Arc<Vec<SetEntry>> {
        let rev = self.f.rev;
        if let Some((r, e)) = &*self.entries_cache.borrow() {
            if *r == rev {
                return e.clone();
            }
        }
        let e = Arc::new(self.parse_entries());
        *self.entries_cache.borrow_mut() = Some((rev, e.clone()));
        e
    }

    /// The entries as the document holds them now. Mutators use this: mid-edit the revision is not bumped yet.
    fn parse_entries(&self) -> Vec<SetEntry> {
        #[cfg(feature = "test-hooks")]
        ENTRY_PARSES.with(|c| c.set(c.get() + 1));
        self.f
            .doc
            .get("sets")
            .and_then(Item::as_array_of_tables)
            .map(|a| a.iter().filter_map(entry_of).collect())
            .unwrap_or_default()
    }

    /// GUI tweaks G4: the `[[pgp_sections]]` tables, in file order: extra PGPatcher entries that belong to no set
    /// (delete entries). Each is its JSON keys, flattened like a set's settings.
    pub fn sections(&self) -> Vec<Settings> {
        self.f
            .doc
            .get(SECTIONS)
            .and_then(Item::as_array_of_tables)
            .map(|a| {
                a.iter()
                    .map(|t| {
                        let mut out = Settings::new();
                        flatten(t, "", &mut out);
                        out
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Append a section with `keys` (values JSON can hold; others are left out).
    pub fn add_section(&mut self, keys: &Settings) {
        if self.read_only() {
            return;
        }
        let mut t = Table::new();
        for (k, v) in keys {
            write_path(&mut t, k, Some(v.clone()));
        }
        self.tables_mut(SECTIONS).push(t);
        self.f.touch();
    }

    /// Remove section `i` (the array goes when it is empty).
    pub fn remove_section(&mut self, i: usize) {
        if self.read_only() {
            return;
        }
        let Some(a) = self
            .f
            .doc
            .get_mut(SECTIONS)
            .and_then(Item::as_array_of_tables_mut)
        else {
            return;
        };
        if i < a.len() {
            a.remove(i);
            if a.is_empty() {
                self.f.doc.remove(SECTIONS);
            }
            self.f.touch();
        }
    }

    /// Set (or with `None` remove) key `key` of section `i`.
    pub fn set_section_value(&mut self, i: usize, key: &str, v: Option<Json>) {
        if self.read_only() {
            return;
        }
        let Some(t) = self
            .f
            .doc
            .get_mut(SECTIONS)
            .and_then(Item::as_array_of_tables_mut)
            .and_then(|a| a.get_mut(i))
        else {
            return;
        };
        if write_path(t, key, v) {
            self.f.touch();
        }
    }

    /// The tables `[[name]]`, made when missing. Only an empty list can stand in their place (`unusable`).
    fn tables_mut(&mut self, name: &str) -> &mut ArrayOfTables {
        let doc = &mut self.f.doc;
        if !doc.get(name).is_some_and(Item::is_array_of_tables) {
            if doc.contains_key(name) {
                take_out(doc, &[], name);
            }
            doc.insert(name, Item::ArrayOfTables(ArrayOfTables::new()));
        }
        doc[name].as_array_of_tables_mut().expect("just made")
    }

    /// The table of set `id`, if it has one (ids compare case-insensitively).
    fn table(&self, id: &str) -> Option<&Table> {
        let lower = fold_id(id);
        let tables = self.f.doc.get("sets")?.as_array_of_tables()?;
        tables.iter().find(|t| is_id(t, &lower))
    }

    fn entry(&self, id: &str) -> Option<SetEntry> {
        entry_of(self.table(id)?)
    }

    /// The table of set `id`, created at the end when missing (ids compare case-insensitively). An edit that only takes
    /// something off a set asks `table` first, so a set without an entry gets none.
    fn table_mut(&mut self, id: &str) -> &mut Table {
        let lower = fold_id(id);
        let tables = self.tables_mut(SETS);
        let i = tables.iter().position(|t| is_id(t, &lower));
        let i = match i {
            Some(i) => i,
            None => {
                let mut t = Table::new();
                t.insert("id", toml_edit::value(id));
                tables.push(t);
                // A new entry even when the caller writes nothing into it (no dirty): the entries changed.
                let i = tables.len() - 1;
                self.f.rev = next_rev();
                i
            }
        };
        self.tables_mut(SETS).get_mut(i).expect("index in range")
    }

    /// --save has no question at which to agree to dropping unreadable or ambiguous text.
    pub(crate) fn save_shader(&mut self, id: &str, shader: engine::shader::SetShader) -> bool {
        if let Some(tables) = self.f.doc.get(SETS) {
            let Some(tables) = tables.as_array_of_tables() else {
                return false;
            };
            let lower = fold_id(id);
            let mut matches = tables.iter().filter(|t| is_id(t, &lower));
            if let Some(table) = matches.next() {
                if matches.next().is_some()
                    || (table.contains_key("shader")
                        && entry_of(table).and_then(|s| s.shader).is_none())
                {
                    return false;
                }
            }
        }
        self.set_shader(id, Some(shader));
        true
    }

    pub fn create_set(&mut self, id: &str) {
        if self.read_only() {
            return;
        }
        let t = self.table_mut(id);
        t.insert("created", toml_edit::value(true));
        self.f.touch();
    }

    /// Note HF1: drop set `id`'s entry and remove it from the order list; its `files` go to no set, so an automatic
    /// set does not come back. An entry with no files just goes. The set's intended marks go too.
    pub fn delete_set(&mut self, id: &str, files: &[String]) {
        if self.read_only() {
            return;
        }
        let lower = fold_id(id);
        if self.table(id).is_some() {
            if let Some(tables) = self
                .f
                .doc
                .get_mut("sets")
                .and_then(Item::as_array_of_tables_mut)
            {
                tables.retain(|t| {
                    !t.get("id")
                        .and_then(Item::as_str)
                        .is_some_and(|s| fold_id(s) == lower)
                });
            }
            self.f.touch();
        }
        let before = self.order();
        let order: Vec<String> = before
            .iter()
            .filter(|o| fold_id(o) != lower)
            .cloned()
            .collect();
        // Only a changed list is written: an unchanged one must not dirty the document.
        if order.len() != before.len() {
            self.set_order(&order);
        }
        for f in files {
            self.set_no_set(f, true);
        }
        // Note HF4: the set leaves its group in the same step; a group left with no sets goes.
        self.move_to_group(&[id.to_string()], &GroupTarget::None);
        self.drop_intended(id);
    }

    /// Rename set `from` to `to`. A created set just changes its id; an automatic set records `renamed_from`. Other
    /// entries that borrow from `from`, and the order list, follow.
    pub fn rename_set(&mut self, from: &str, to: &str) {
        if self.read_only() {
            return;
        }
        let created = self
            .parse_entries()
            .iter()
            .any(|e| same_id(&e.id, from) && e.created);
        let already = self
            .parse_entries()
            .iter()
            .find(|e| same_id(&e.id, from))
            .and_then(|e| e.renamed_from.clone());
        let t = self.table_mut(from);
        t.insert("id", toml_edit::value(to));
        if !created {
            // Renamed back to the engine's own name: no rename left to apply.
            let original = already.unwrap_or_else(|| from.to_string());
            if same_id(&original, to) {
                t.remove("renamed_from");
            } else {
                t.insert("renamed_from", toml_edit::value(original));
            }
        }
        self.rename_refs(&[(from.to_string(), to.to_string())]);
        self.f.touch();
    }

    /// Note HS13: every reference to the `from` of a pair becomes its `to`: the order list (one place for an id, the
    /// first), other entries' borrows and links to a packed output (Note RG), group membership and the intended marks.
    /// Each reference moves at most once, so a chain or a swap of ids is safe (Note NW2).
    fn rename_refs(&mut self, pairs: &[(String, String)]) {
        let mut map = Renames::new();
        for (from, to) in pairs {
            map.entry(fold_id(from)).or_insert(to);
        }
        let before = self.order();
        let mut seen = HashSet::new();
        let mut order: Vec<String> = vec![];
        for o in &before {
            let o = map.get(&fold_id(o)).copied().unwrap_or(o);
            if seen.insert(fold_id(o)) {
                order.push(o.to_string());
            }
        }
        if !order.is_empty() && order != before {
            self.set_order(&order);
        }
        let tables = self.f.doc.get_mut("sets");
        let tables = tables.and_then(Item::as_array_of_tables_mut);
        let mut changed = false;
        // Each table by itself, never found again by its id: two entries can have one id (`HELM` and `helm`).
        for t in tables.into_iter().flat_map(ArrayOfTables::iter_mut) {
            let Some(e) = entry_of(t) else { continue };
            for (slot, src) in &e.borrow {
                let Some(to) = map.get(&fold_id(src)) else {
                    continue;
                };
                if let Some(b) = t.get_mut("borrow").and_then(Item::as_table_like_mut) {
                    let key = slot_key(b, *slot, borrow_line);
                    set_value(b, &key, Value::from(*to));
                    changed = true;
                }
            }
            for (slot, link) in &e.slot_links {
                let SlotSource::Pack { set, .. } = &link.source else {
                    continue;
                };
                let Some(to) = map.get(&fold_id(set)) else {
                    continue;
                };
                // Only `set` changes: what else the line holds is the user's.
                if let Some(b) = t.get_mut("slot_links").and_then(Item::as_table_like_mut) {
                    let key = slot_key(b, *slot, link_of);
                    if let Some(line) = b.get_mut(&key).and_then(Item::as_table_like_mut) {
                        set_value(line, "set", Value::from(*to));
                        changed = true;
                    }
                }
            }
        }
        if changed {
            self.f.touch();
        }
        self.rename_in_groups(&map);
        self.rename_intended(&map);
    }

    /// Note JN2 (B2-1): each first entry whose `borrow.slot<slot>` names set `lender` now names `to`, a locked slot too (as
    /// `rename_refs` rewrites borrows); the entry of `to` itself drops that borrow instead, because it owns the file now
    /// (never a self-borrow). Other slots and other lenders stay.
    pub fn retarget_slot_borrows(&mut self, lender: &str, slot: u8, to: &str) {
        if self.read_only() {
            return;
        }
        for e in first_entries(&self.parse_entries()) {
            if !e.borrow.get(&slot).is_some_and(|src| same_id(src, lender)) {
                continue;
            }
            let own = same_id(&e.id, to);
            self.set_borrow(&e.id, slot, (!own).then_some(to));
        }
    }

    /// `retarget_autos` for one set. Notes HF4, HS13: here the order, borrows and membership follow the set even when
    /// its entry stays (one is already at `to`), so the set never silently leaves its group or the order. Returns what
    /// `retarget_autos` does.
    pub fn retarget_auto(&mut self, from: &str, to: &str) -> SetMoves {
        if self.read_only() || same_id(from, to) {
            return vec![];
        }
        let pair = vec![(from.to_string(), to.to_string())];
        if self.retarget_moves(&pair, &[]) == [Retarget::Stays] {
            self.rename_refs(&pair);
            pair
        } else {
            self.retarget_autos(&pair)
        }
    }

    /// GUI tweaks G1: each automatic set `from` is now named `to` by the engine (its members were given new input
    /// names). The entry that applies to it follows: a renamed entry (`renamed_from = from`) gets
    /// `renamed_from = to`; an entry under the automatic id itself takes the new id, with every reference to it
    /// (`rename_refs`); with no entry the references alone move (Notes HF4, HS13). Created sets are never touched.
    /// Note NW2: all pairs move at once, judged against the document as it is now, so a chain (`a -> b`, `b -> c`) or
    /// a swap moves each set once; a pair `split_retargets` keeps moves nothing. Returns the pairs whose set now has
    /// the new id, for what names sets elsewhere (the Also opt-outs): not a created or user-named set, which keeps its
    /// id.
    pub fn retarget_autos(&mut self, pairs: &[(String, String)]) -> SetMoves {
        if self.read_only() {
            return vec![];
        }
        let moves = self.retarget_moves(pairs, &[]);
        // Every table is found by its id before any id changes.
        let mut writes: Vec<(usize, &Retarget, &str)> = vec![];
        if let Some(tables) = self.f.doc.get("sets").and_then(Item::as_array_of_tables) {
            let mut at: HashMap<String, usize> = HashMap::new();
            for (i, t) in tables.iter().enumerate() {
                if let Some(id) = t.get("id").and_then(Item::as_str) {
                    at.entry(fold_id(id)).or_insert(i);
                }
            }
            for ((from, to), m) in pairs.iter().zip(&moves) {
                let id = match m {
                    Retarget::Entry => from,
                    Retarget::Named(id) => id,
                    _ => continue,
                };
                writes.extend(at.get(&fold_id(id)).map(|i| (*i, m, to.as_str())));
            }
        }
        let refs: Vec<(String, String)> = pairs
            .iter()
            .zip(&moves)
            .filter(|(_, m)| matches!(m, Retarget::Entry | Retarget::References))
            .map(|(p, _)| p.clone())
            .collect();
        // Before the ids: a borrow is written into the table of its entry's id.
        self.rename_refs(&refs);
        if writes.is_empty() {
            return refs;
        }
        for (i, m, to) in writes {
            let t = self.tables_mut(SETS).get_mut(i).expect("index in range");
            match m {
                Retarget::Named(id) if !same_id(id, to) => set_value(t, "renamed_from", to.into()),
                Retarget::Named(_) => {
                    // The line goes; its comments go above `id`.
                    let mut comments = String::new();
                    take_comments(t, "renamed_from", &mut comments);
                    t.remove("renamed_from");
                    add_above(t, "id", &comments);
                }
                _ => set_value(t, "id", to.into()),
            }
        }
        self.f.touch();
        refs
    }

    /// Note NW2: `pairs` split into those `retarget_autos` moves and those it keeps, each in order. A set is kept, with
    /// an entry of its own or without, when an entry holds its new id, unless that entry leaves it in this batch, or
    /// when an earlier moving pair takes the id. The id of a kept set stays taken, so a set moving onto it is kept too.
    /// The sets of `stayed` were settled as staying before (Note SL1): their ids are held, and neither list has them.
    pub(crate) fn split_retargets(
        &self,
        pairs: SetMoves,
        stayed: &[(String, String)],
    ) -> (SetMoves, SetMoves) {
        let moves = self.retarget_moves(&pairs, stayed);
        let (kept, moving): (Vec<_>, Vec<_>) = pairs
            .into_iter()
            .zip(moves)
            .partition(|(_, m)| *m == Retarget::Stays);
        let pairs = |l: Vec<((String, String), Retarget)>| l.into_iter().map(|(p, _)| p).collect();
        (pairs(moving), pairs(kept))
    }

    /// What each of `pairs` does to the document as it is now (`split_retargets`, `retarget_autos`).
    fn retarget_moves(
        &self,
        pairs: &[(String, String)],
        stayed: &[(String, String)],
    ) -> Vec<Retarget> {
        let entries = self.parse_entries();
        let mut named: HashMap<String, &SetEntry> = HashMap::new();
        let mut by_id: HashMap<String, &SetEntry> = HashMap::new();
        for e in &entries {
            by_id.entry(fold_id(&e.id)).or_insert(e);
            if let Some(r) = e.renamed_from.as_ref().filter(|_| !e.created) {
                named.entry(fold_id(r)).or_insert(e);
            }
        }
        let folded: Vec<(String, String)> = pairs
            .iter()
            .chain(stayed)
            .map(|(from, to)| (fold_id(from), fold_id(to)))
            .collect();
        let leaves: HashMap<&str, usize> = folded
            .iter()
            .enumerate()
            .rev()
            .map(|(i, (from, _))| (from.as_str(), i))
            .collect();
        let mut moves: Vec<Retarget> = folded
            .iter()
            .map(|(from, _)| match (named.get(from), by_id.get(from)) {
                (Some(e), _) => Retarget::Named(e.id.clone()),
                (None, None) => Retarget::References,
                (None, Some(e)) if e.created || e.renamed_from.is_some() => Retarget::Nothing,
                (None, Some(_)) => Retarget::Entry,
            })
            .collect();
        moves[pairs.len()..].fill(Retarget::Stays);
        // Keeping one pair can take the id another pair moves onto, so this repeats until no more are kept.
        loop {
            let mut claimed = HashSet::new();
            let mut kept_one = false;
            for (i, (_, to)) in folded.iter().enumerate() {
                let holder = leaves.get(to.as_str()).map(|j| &moves[*j]);
                let held = holder == Some(&Retarget::Stays);
                let keep = match &moves[i] {
                    Retarget::Stays => continue,
                    Retarget::Entry | Retarget::References => {
                        held || (by_id.contains_key(to) && holder != Some(&Retarget::Entry))
                            || (named.contains_key(to) && holder.is_none())
                            || claimed.contains(to.as_str())
                    }
                    // Note SL1: a named set takes a claimed or held name only when it is its own.
                    Retarget::Named(id) => {
                        !same_id(id, to)
                            && (held
                                || (by_id.contains_key(to) && holder != Some(&Retarget::Entry))
                                || (named.contains_key(to) && holder.is_none())
                                || claimed.contains(to.as_str()))
                    }
                    Retarget::Nothing => false,
                };
                if keep {
                    moves[i] = Retarget::Stays;
                    kept_one = true;
                } else {
                    claimed.insert(to.as_str());
                }
            }
            if !kept_one {
                moves.truncate(pairs.len());
                return moves;
            }
        }
    }

    fn list_edit(&mut self, id: &str, key: &str, file: &str, add: bool) {
        if self.read_only() || (!add && self.table(id).is_none()) {
            return;
        }
        let mut items = strings(self.table_mut(id).get(key));
        let slot = slot_no(file);
        items.retain(|f| match slot {
            Some(n) => slot_no(f) != Some(n),
            None => !self.names_only(f, file),
        });
        if add {
            items.push(file.to_string());
        }
        self.set_list(id, key, &items);
    }

    fn set_list(&mut self, id: &str, key: &str, items: &[String]) {
        let t = self.table_mut(id);
        let arr = list_beside(t.get(key), items, no_text);
        if arr.is_empty() {
            t.remove(key);
        } else {
            set_value(t, key, Value::Array(arr));
        }
        self.f.touch();
    }

    /// `file` moves into set `id` (a `Move` edit); it is taken out of every other entry's `add` and `remove`.
    pub fn add_member(&mut self, id: &str, file: &str) {
        self.set_no_set(file, false);
        // Note HH6: a member of the set is not shared with it too.
        if self
            .parse_entries()
            .iter()
            .any(|e| same_id(&e.id, id) && e.share.iter().any(|f| self.names_only(f, file)))
        {
            self.list_edit(id, "share", file, false);
        }
        for e in self.parse_entries() {
            if !same_id(&e.id, id) {
                if e.add.iter().any(|f| self.names_only(f, file)) {
                    self.list_edit(&e.id, "add", file, false);
                }
                if e.remove.iter().any(|f| self.names_only(f, file)) {
                    self.list_edit(&e.id, "remove", file, false);
                }
            }
        }
        // A file this set removed belongs to it by its name: lifting the remove brings it back (an `add` beside the
        // `remove` would leave it out, AG100).
        // A hand-written extension-less key that names a same-stem sibling too cannot just go: it is replaced by an
        // exact `remove` for each sibling, so only this file comes back (trace #30).
        let removed_here = self
            .parse_entries()
            .iter()
            .any(|e| same_id(&e.id, id) && e.remove.iter().any(|f| names_file(f, file)));
        if removed_here {
            let mut items = strings(self.table_mut(id).get("remove"));
            let siblings = self.siblings(file);
            let mut out: Vec<String> = Vec::new();
            for it in items.drain(..) {
                if !names_file(&it, file) {
                    out.push(it);
                } else if !same_id(&it, file) {
                    out.extend(siblings.iter().cloned());
                }
            }
            let mut seen = std::collections::HashSet::new();
            out.retain(|k| seen.insert(fold_id(k)));
            self.set_list(id, "remove", &out);
        } else {
            self.list_edit(id, "add", file, true);
        }
    }

    /// Note HF1: `file` leaves set `id` for no set; a line that moved it in goes too. An older `remove` line stays
    /// as it is (it kept meaning a one-file set).
    pub fn remove_member(&mut self, id: &str, file: &str) {
        let moved_in = self
            .parse_entries()
            .iter()
            .any(|e| same_id(&e.id, id) && e.add.iter().any(|f| self.names_only(f, file)));
        if moved_in {
            self.list_edit(id, "add", file, false);
        }
        self.set_no_set(file, true);
    }

    /// Tests: an older project's `remove` line (Note HF1: nothing writes one any more, but they keep their meaning).
    #[cfg(feature = "test-hooks")]
    pub fn add_remove_line(&mut self, id: &str, file: &str) {
        self.list_edit(id, "remove", file, true);
    }

    /// Note HH: set `id` reads helper `file` as its own (a `share` line); the file stays where it is.
    pub fn add_share(&mut self, id: &str, file: &str) {
        self.list_edit(id, "share", file, true);
    }

    /// Note HH: set `id` stops reading `file`; an emptied list goes. A line goes when it names the file the way the set
    /// view matches it (`path_key_matches`: any case, or without the extension), so the row's ✕ always takes it.
    pub fn remove_share(&mut self, id: &str, file: &str) {
        if self.read_only() || self.table(id).is_none() {
            return;
        }
        let mut items = strings(self.table_mut(id).get("share"));
        let n = items.len();
        items.retain(|f| !engine::overrides::path_key_matches(f, file));
        if items.len() != n {
            self.set_list(id, "share", &items);
        }
    }

    /// Note DU1: drop `key` from set `id`'s `add`, `remove` and `share` lists, as written: an entry that names no
    /// file, so there is nothing to move. True when a list lost the key. An id with no table is left alone (no table
    /// is made, no revision bump), so a caller can tell a drop from a miss without comparing document text.
    pub fn drop_entry(&mut self, id: &str, key: &str) -> bool {
        if self.read_only() || self.table(id).is_none() {
            return false;
        }
        let mut dropped = false;
        for list in ["add", "remove", "share"] {
            let mut items = strings(self.table(id).and_then(|t| t.get(list)));
            let n = items.len();
            items.retain(|f| !same_id(f, key));
            if items.len() != n {
                self.set_list(id, list, &items);
                dropped = true;
            }
        }
        dropped
    }

    /// Review M4: `key` names `file` (`names_file`) and no other file: an extension-less key also names every file
    /// with that stem, so it is dropped for one of them only when no sibling of another extension is on disk. A key
    /// kept that way gets an exact `remove` instead (`remove_member`), which the engine applies after the moves.
    /// shortcut: a kept key in another set's `add` still moves its first match there (`add_member`); upgrade if a
    /// user reports a same-stem pair split across sets.
    fn names_only(&self, key: &str, file: &str) -> bool {
        if same_id(key, file) {
            return true;
        }
        if !names_file(key, file) {
            return false;
        }
        self.siblings(file).is_empty()
    }

    /// The other files on disk with `file`'s folder and stem (another extension), as project-relative paths.
    fn siblings(&self, file: &str) -> Vec<String> {
        let rel = Path::new(file);
        let (Some(root), Some(name), Some(stem)) =
            (self.f.path.parent(), rel.file_name(), rel.file_stem())
        else {
            return Vec::new();
        };
        let dir = root.join(rel.parent().unwrap_or(Path::new("")));
        let prefix = file
            .rsplit_once('/')
            .map_or(String::new(), |(d, _)| format!("{d}/"));
        let (name, stem) = (
            name.to_string_lossy().to_lowercase(),
            stem.to_string_lossy().to_lowercase(),
        );
        let mut found: Vec<String> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| {
                let p = e.path();
                e.file_type().is_ok_and(|t| t.is_file())
                    && p.file_stem()
                        .is_some_and(|s| s.to_string_lossy().to_lowercase() == stem)
                    && e.file_name().to_string_lossy().to_lowercase() != name
                    // Only what the engine reads as an input (images and DDS): a `.txt` beside it is no sibling.
                    && p.extension().is_some_and(|x| {
                        engine::discover::is_input_ext(&x.to_string_lossy().to_lowercase())
                    })
            })
            .map(|e| format!("{prefix}{}", e.file_name().to_string_lossy()))
            .collect();
        found.sort(); // read_dir order differs between filesystems
        found
    }

    pub fn set_borrow(&mut self, id: &str, slot: u8, from: Option<&str>) {
        if self.read_only() || (from.is_none() && self.table(id).is_none()) {
            return;
        }
        let t = self.table_mut(id);
        let Some(b) = sub_table(t, "borrow", || {
            Item::Value(Value::InlineTable(Default::default()))
        }) else {
            return;
        };
        match from {
            Some(f) => {
                let key = slot_key(b, slot, borrow_line);
                set_value(b, &key, Value::from(f));
            }
            None => {
                for key in slot_keys(b, slot, borrow_line) {
                    b.remove(&key);
                }
            }
        }
        if t.get("borrow")
            .and_then(Item::as_table_like)
            .is_some_and(TableLike::is_empty)
        {
            t.remove("borrow");
        }
        self.f.touch();
    }

    /// Whether set `id` can store what a slot follows: `false` when the file has a `slot_links` that is no table.
    pub fn can_link(&self, id: &str) -> bool {
        let at = self.table(id).and_then(|t| t.get("slot_links"));
        at.is_none_or(Item::is_table_like)
    }

    /// Note RG: set game slot `slot` of set `id` to `path` (`""` clears it, `None` removes the key) and to follow
    /// `source`. The one writer of a `slotN` that names a texture: `set_value` leaves no source. With a `source` the
    /// caller has asked `can_link`.
    pub fn set_slot(
        &mut self,
        id: &str,
        slot: u8,
        path: Option<&str>,
        source: Option<&SlotSource>,
    ) {
        self.set_value(id, &format!("slot{slot}"), path.map(Json::from));
        if let (Some(p), Some(s)) = (path, source) {
            self.set_slot_ref(id, slot, Some((s, p)));
        }
    }

    fn set_slot_ref(&mut self, id: &str, slot: u8, link: Option<(&SlotSource, &str)>) {
        if self.read_only() || (link.is_none() && self.table(id).is_none()) {
            return;
        }
        let t = self.table_mut(id);
        match link {
            Some((source, path)) => {
                let Some(b) = sub_table(t, "slot_links", || Item::Table(Table::new())) else {
                    return;
                };
                let key = slot_key(b, slot, link_of);
                set_value(b, &key, link_line(source, path));
            }
            None => {
                let Some(b) = t.get_mut("slot_links").and_then(Item::as_table_like_mut) else {
                    return;
                };
                let keys = slot_keys(b, slot, link_of);
                if keys.is_empty() {
                    return;
                }
                for key in keys {
                    b.remove(&key);
                }
                if b.is_empty() {
                    t.remove("slot_links");
                }
            }
        }
        self.f.touch();
    }

    pub(crate) fn set_extra_lock(&mut self, id: &str, suffix: &str, on: bool) {
        self.list_edit(id, "lock", &suffix.to_ascii_lowercase(), on);
    }

    /// F3a Task 8: lock (or unlock) slot `slot` of set `id`.
    pub fn set_lock(&mut self, id: &str, slot: u8, on: bool) {
        self.list_edit(id, "lock", &format!("slot{slot}"), on);
    }

    /// Map set `id` to a texture set record (`Some`), or remove the mapping (`None`). An equal write is no edit.
    pub fn set_txst(&mut self, id: &str, map: Option<&TxstMap>) {
        if self.read_only() {
            return;
        }
        let now = self.entry(id).and_then(|e| e.txst);
        if now.as_ref() == map {
            return;
        }
        let t = self.table_mut(id);
        match map {
            None => {
                t.remove("txst");
                // A table holding only its id says nothing; an entry with no mapping is no entry.
                if t.len() == 1 {
                    let lower = fold_id(id);
                    self.tables_mut(SETS).retain(|t| !is_id(t, &lower));
                }
            }
            Some(m) => {
                let mut b = Table::new();
                if let Some(base) = &m.base {
                    b.insert("base", toml_edit::value(base.as_str()));
                } else {
                    for (k, v) in [
                        ("plugin", &m.plugin),
                        ("formid", &m.formid),
                        ("edid", &m.edid),
                    ] {
                        b.insert(k, toml_edit::value(v.as_str()));
                    }
                }
                for (n, p) in &m.slots {
                    b.insert(&format!("slot{n}"), toml_edit::value(p.as_str()));
                }
                t.insert("txst", Item::Table(b));
            }
        }
        self.f.touch();
    }

    /// Leave record slot `slot` (1-based) of set `id` empty when filling from its record (`on`), or fill it again.
    pub fn set_no_fill(&mut self, id: &str, slot: u8, on: bool) {
        self.list_edit(id, "no_fill", &format!("slot{slot}"), on);
    }

    /// Set (or with `None` remove) set `id`'s explicit shader (M6 spec §7).
    pub fn set_shader(&mut self, id: &str, shader: Option<engine::shader::SetShader>) {
        if self.read_only() {
            return;
        }
        // Clearing a set with no table changes nothing (no table, no dirty, no undo step).
        let has_table = self.table(id).is_some();
        if shader.is_none() && !has_table {
            return;
        }
        // An equal write is no edit and must not rewrite the line (its comment); Note NW9.
        if let Some(s) = &shader {
            let same = self
                .table(id)
                .is_some_and(|t| t.get("shader").and_then(Item::as_str) == Some(s.id()));
            if same {
                return;
            }
        }
        let t = self.table_mut(id);
        match shader {
            Some(s) => {
                crate::project::set_value(t, "shader", toml_edit::Value::from(s.id()));
            }
            None => {
                t.remove("shader");
            }
        }
        self.f.touch();
    }

    /// F3b D2: set (or with `None` remove) the base name of set `id`'s outputs.
    pub fn set_output_name(&mut self, id: &str, name: Option<&str>) {
        if self.read_only() {
            return;
        }
        let old = self
            .table(id)
            .map(|t| t.get("output_name").and_then(Item::as_str));
        if name.is_none() && old.is_none() {
            return;
        }
        // An equal write is no edit (L55): the set has a table and already holds this name (or none). Nothing is
        // written either, so the item keeps its decor and the text stays as it was.
        if old == Some(name) {
            return;
        }
        let t = self.table_mut(id);
        match name {
            Some(n) => {
                t.insert("output_name", toml_edit::value(n));
            }
            None => {
                t.remove("output_name");
            }
        }
        self.f.touch();
    }

    /// Set (or with `None` remove) JSON setting `key` (a dotted schema path) of set `id`. On a set with a texture-set
    /// block a mapped key lands in the block (design §5.1: one source, so the two files cannot drift).
    pub fn set_value(&mut self, id: &str, key: &str, v: Option<Json>) {
        self.write_value(id, key, v, false);
    }

    /// Where the row `name` of set `id` stands, as the real keys that lead there. `None` unless exactly one value in the
    /// table reads as that name, and it stands outside the blocks ([`RESERVED`]), which are no rows.
    fn unknown_path(&self, id: &str, name: &str) -> Option<Vec<String>> {
        let mut found = vec![];
        named(self.table(id)?, name, &mut vec![], &mut found);
        let [(path, true)] = found.as_slice() else {
            return None;
        };
        let block = path.len() > 1 && RESERVED.contains(&path[0].as_str());
        (!block).then(|| path.clone())
    }

    /// Q116: whether [`Self::remove_unknown`] takes the row `name`.
    pub(crate) fn can_remove_unknown(&self, id: &str, name: &str) -> bool {
        self.unknown_path(id, name).is_some()
    }

    /// Takes the one value behind the unknown row `name` out of set `id`, and each table it leaves empty; their comments
    /// stay.
    pub(crate) fn remove_unknown(&mut self, id: &str, name: &str) {
        let Some(path) = self.unknown_path(id, name).filter(|_| !self.read_only()) else {
            return;
        };
        let lower = fold_id(id);
        let sets = self.f.doc.get(SETS).and_then(Item::as_array_of_tables);
        let Some(i) = sets.and_then(|s| s.iter().position(|t| is_id(t, &lower))) else {
            return;
        };
        let i = i.to_string();
        let mut up = vec![SETS, i.as_str()];
        up.extend(path.iter().map(String::as_str));
        while let Some(key) = up.pop() {
            take_out(&mut self.f.doc, &up, key);
            // Gone already where it was a table of dotted keys alone.
            if up.len() == 2 || table_at(&mut self.f.doc, &up).is_some_and(|t| !t.is_empty()) {
                break;
            }
        }
        self.f.touch();
    }

    /// `set_value` for a value a tick brings along (`fillable`): where the block holds one, the setting beside it is the
    /// user's and stays (Note RS4).
    pub(crate) fn fill_value(&mut self, id: &str, key: &str, v: Option<Json>) {
        self.write_value(id, key, v, true);
    }

    fn write_value(&mut self, id: &str, key: &str, v: Option<Json>, fill: bool) {
        if self.read_only() || (v.is_none() && self.table(id).is_none()) {
            return;
        }
        // A table under a Subsurface switch is not that switch: it is the user's and stays as written (Note TA7).
        if key == "subsurface" || key == crate::pgp::settings::FOLIAGE_KEY {
            let item = self.table(id).and_then(|t| t.get(key));
            if item.is_some_and(|i| !i.is_none() && !plain(i)) {
                return;
            }
        }
        let path = |d: &Self| Some(slot_path_key(d.table(id)?.get(key)?.as_str()?));
        let before = path(self);
        let t = self.table_mut(id);
        if t.get(Kind::Txst.key()).is_some_and(Item::is_table_like) {
            if let Some((cs, cv)) = cs_pbr::pgp_to_cs(key, v.as_ref()) {
                let held = t.get(Kind::Txst.key()).and_then(|b| b.get(cs));
                let beside = fill && held.is_some();
                let mut hit = !beside && move_out(t, key);
                let follows = mato_follows(t, cs.split('.').next().unwrap_or(cs));
                for kind in [Some(Kind::Txst), follows.then_some(Kind::Mato)] {
                    let b = kind.and_then(|k| t.get_mut(k.key())?.as_table_like_mut());
                    hit |= b.is_some_and(|b| match &cv {
                        Some(x) => write_json(b, cs, x),
                        None => write_path(b, cs, None),
                    });
                }
                if hit {
                    self.f.touch();
                }
                return;
            }
        }
        if write_path(t, key, v) {
            self.f.touch();
        }
        // Note RG: a plain write says nothing about a texture, so the path it replaces is followed no more.
        if let Some(n) = key.strip_prefix("slot").and_then(|n| n.parse().ok()) {
            self.set_slot_ref(id, n, None);
            if path(self) != before {
                self.drop_slot_mark(id, n);
            }
        }
    }

    /// Remove every direct entry of set `id`'s `skin` table whose raw key `keep` refuses, whatever its shape (a quoted
    /// dotted key, an empty or nested table). An emptied `skin` table goes too.
    pub fn retain_skin(&mut self, id: &str, keep: impl Fn(&str) -> bool) {
        if self.read_only() || self.table(id).is_none() {
            return;
        }
        let t = self.table_mut(id);
        let Some(skin) = t.get_mut("skin").and_then(Item::as_table_like_mut) else {
            return;
        };
        let drop: Vec<String> = skin
            .iter()
            .map(|(k, _)| k.to_string())
            .filter(|k| !keep(k))
            .collect();
        if drop.is_empty() {
            return;
        }
        for k in &drop {
            skin.remove(k);
        }
        if skin.is_empty() {
            t.remove("skin");
        }
        self.f.touch();
    }

    /// Design §3: set (or with `None` remove) key `key` (dotted, `glintParameters.enabled`) of set `id`'s `kind`
    /// block, creating the block (`[sets.cs_txst]`) when missing.
    pub fn set_cs_value(&mut self, id: &str, kind: Kind, key: &str, v: Option<Json>) {
        if self.read_only() || (v.is_none() && self.table(id).is_none()) {
            return;
        }
        // A new block takes over the set's mapped flat keys (and marks the document dirty), as `add_cs_block` does.
        self.add_cs_block(id, kind);
        if v.is_none() {
            return self.drop_cs_value(id, kind, key);
        }
        let t = self.table_mut(id);
        let Some(b) = sub_table(t, kind.key(), || Item::Table(Table::new())) else {
            return;
        };
        if v.is_some_and(|v| write_json(b, key, &v)) {
            self.f.touch();
        }
    }

    /// Note RS6: a field or glint member goes from block `kind`; the user's comments and foreign members stay.
    fn drop_cs_value(&mut self, id: &str, kind: Kind, key: &str) {
        let before = self.f.doc.clone();
        let mark = free_mark(&before);
        let (name, member) = key
            .split_once('.')
            .map_or((key, None), |(n, m)| (n, Some(m)));
        let Some(block) = self.table_mut(id).get_mut(kind.key()) else {
            return;
        };
        let at = block.as_table_like().and_then(|t| t.get(name));
        let there = match member {
            None => at.is_some(),
            // An empty table has no member to drop, but goes below.
            Some(m) => at
                .and_then(Item::as_table_like)
                .is_some_and(|t| t.is_empty() || t.contains_key(m)),
        };
        if !there {
            return;
        }
        match member {
            None => put_field(block, name, None, &mark),
            Some(m) => drop_key(&mut block[name], m, &mark),
        }
        self.f.doc = cut_marked(&self.f.doc, &mark).unwrap_or_else(|| before.clone());
        // A glint table left empty goes, as `write_path` prunes it.
        if let Some(block) = self.table_mut(id).get_mut(kind.key()) {
            let left = block.as_table_like().and_then(|t| t.get(name));
            let empty = left
                .and_then(Item::as_table_like)
                .is_some_and(|t| t.is_empty());
            if member.is_some() && empty {
                drop_key(block, name, &mark);
                self.f.doc = cut_marked(&self.f.doc, &mark).unwrap_or(before);
            }
        }
        self.f.touch();
    }

    /// Complex material design §3: set (or with `None` remove) key `key` of set `id`'s `[sets.cm]`, creating the block
    /// when missing. Keys are written as given; `cm_json::block_of` decides what is used.
    pub fn set_cm_value(&mut self, id: &str, key: &str, v: Option<Json>) {
        if self.read_only() {
            return;
        }
        // Removing from a set with no block changes nothing (no table, no dirty, no undo step).
        if v.is_none()
            && !self
                .parse_entries()
                .iter()
                .any(|e| same_id(&e.id, id) && e.cm.is_some())
        {
            return;
        }
        let t = self.table_mut(id);
        let Some(b) = sub_table(t, "cm", || Item::Table(Table::new())) else {
            return;
        };
        if write_path(b, key, v) {
            self.f.touch();
        }
    }

    /// XPMF profile export: replace set `set`'s `[sets.xpmf]` with `block` (`Some`, even empty, is a block), or remove it
    /// with `None`. `null` members are not stored (absent is the default). An existing block is updated key by key
    /// (comments and unconvertible members stay). An equal write is no edit.
    pub fn set_xpmf(&mut self, set: &str, block: Option<serde_json::Map<String, Json>>) {
        if self.read_only() {
            return;
        }
        let now = self.entry(set).and_then(|e| e.xpmf);
        // The values as TOML holds them: what a reread gives, so `null` and anything TOML cannot hold drop out.
        let wanted = block.map(|b| {
            b.into_iter()
                .filter_map(|(k, v)| Some((k, json_to_toml_deep(&v)?)))
                .collect::<Vec<_>>()
        });
        let wanted_json = wanted.as_ref().map(|w| {
            w.iter()
                .filter_map(|(k, v)| Some((k.clone(), item_json(&Item::Value(v.clone()))?)))
                .collect::<serde_json::Map<_, _>>()
        });
        if wanted_json == now {
            return;
        }
        let t = self.table_mut(set);
        match wanted {
            None => {
                t.remove("xpmf");
            }
            Some(w) => {
                // Update an existing block key by key, so comments and members the GUI cannot convert (item_json
                // None: an array of tables) stay.
                if let Some(old) = t.get_mut("xpmf").and_then(Item::as_table_like_mut) {
                    let gone: Vec<String> = old
                        .iter()
                        .filter(|(k, i)| !w.iter().any(|(wk, _)| wk == k) && item_json(i).is_some())
                        .map(|(k, _)| k.to_string())
                        .collect();
                    for k in gone {
                        old.remove(&k);
                    }
                    for (k, v) in w {
                        if old.get(&k).and_then(item_json) != item_json(&Item::Value(v.clone())) {
                            set_value(old, &k, v);
                        }
                    }
                } else {
                    let mut b = Table::new();
                    for (k, v) in w {
                        b.insert(&k, Item::Value(v));
                    }
                    t.insert("xpmf", Item::Table(b));
                }
            }
        }
        self.f.touch();
    }

    /// Tick or untick the export (D3). Unticking writes `export = false` and keeps the values, so ticking again
    /// restores them.
    pub fn set_cm_export(&mut self, id: &str, on: bool) {
        self.set_cm_value(id, "export", Some(Json::Bool(on)));
    }

    /// Design §3: start set `id`'s `kind` block (`edids = []`); nothing when it exists. A texture-set block takes
    /// over the set's own values of the keys it maps (moved, so adding the block never drops them, design §5.1).
    pub fn add_cs_block(&mut self, id: &str, kind: Kind) {
        if self.read_only() {
            return;
        }
        if self.table(id).is_some_and(|t| t.contains_key(kind.key())) {
            return;
        }
        let own = self.entry(id).map(|e| e.settings).unwrap_or_default();
        let t = self.table_mut(id);
        let Some(b) = sub_table(t, kind.key(), || Item::Table(Table::new())) else {
            return;
        };
        set_value(b, "edids", Value::Array(Array::new()));
        if kind == Kind::Txst {
            for (_, pgp) in cs_pbr::PGP_MAP {
                if let Some((cs, Some(v))) = cs_pbr::pgp_to_cs(pgp, own.get(pgp)) {
                    write_json(b, cs, &v);
                }
            }
            for (_, pgp) in cs_pbr::PGP_MAP {
                move_out(t, pgp);
            }
        }
        self.f.touch();
    }

    pub fn remove_cs_block(&mut self, id: &str, kind: Kind) {
        if self.read_only() || self.table(id).is_none() {
            return;
        }
        // Mirrors `add_cs_block`: the PGPatcher values the block took over move back to the set (design §5.1).
        let back = (kind == Kind::Txst)
            .then(|| self.entry(id))
            .flatten()
            .and_then(|e| e.cs_txst)
            .map(|b| cs_pbr::cs_to_pgp(&b.values))
            .unwrap_or_default();
        let t = self.table_mut(id);
        if t.remove(kind.key()).is_some() {
            for (k, v) in back {
                write_path(t, &k, Some(v));
            }
            self.f.touch();
        }
    }

    /// Note BM16: the material object's `name` takes the texture set's `v`. Of a glint table only the members
    /// Community Shaders reads change; the others and the comments stay (Note RS6).
    pub fn sync_mato_field(&mut self, id: &str, name: &str, v: Option<&Json>) {
        if self.read_only() || self.table(id).is_none() {
            return;
        }
        let before = self.f.doc.clone();
        let mark = free_mark(&before);
        let block = self.table_mut(id).get_mut(Kind::Mato.key());
        let Some(block) = block.filter(|b| b.is_table_like()) else {
            return;
        };
        put_field(block, name, v, &mark);
        self.f.doc = cut_marked(&self.f.doc, &mark).unwrap_or(before);
        self.f.touch();
    }

    /// Design §4: the template's values replace the block's known fields (unknown keys stay) and it is recorded as
    /// `template`; a block with no EDIDs takes the template's (plan ruling R8). A material object that follows the texture
    /// set takes the shared fields too (Note BM16).
    pub fn apply_cs_template(&mut self, id: &str, t: &Template) {
        if self.read_only() {
            return;
        }
        self.add_cs_block(id, t.kind);
        let before = self.f.doc.clone();
        let mark = free_mark(&before);
        let tbl = self.table_mut(id);
        let shared = cs_pbr::SHARED_FIELDS.into_iter();
        let shared: Vec<&str> = shared
            .filter(|f| t.kind == Kind::Txst && mato_follows(tbl, f))
            .collect();
        let block = tbl.get_mut(t.kind.key());
        let Some(block) = block.filter(|b| b.is_table_like()) else {
            return;
        };
        for f in fields(t.kind) {
            if !t.values.contains_key(f.name) {
                put_field(block, f.name, None, &mark);
            }
        }
        for (k, v) in &t.values {
            if field(t.kind, k).is_some() {
                put_field(block, k, Some(v), &mark);
            }
        }
        let Some(b) = block.as_table_like_mut() else {
            return;
        };
        set_value(b, "template", Value::from(t.name.as_str()));
        if strings(b.get("edids")).is_empty() {
            let mut arr = Array::new();
            for e in &t.edids {
                arr.push(e.as_str());
            }
            set_value(b, "edids", Value::Array(arr));
        }
        if let Some(mato) = tbl.get_mut(Kind::Mato.key()) {
            for f in shared {
                put_field(mato, f, t.values.get(f), &mark);
            }
        }
        // Each mark stands on a line of its own, so the rest always parses.
        self.f.doc = cut_marked(&self.f.doc, &mark).unwrap_or(before);
        self.f.touch();
    }
}

impl SetsDoc {
    /// Whether a write of a plain value at dotted `path` under set `id`'s entry can land and replaces no table:
    /// every dotted parent of `path` under the set's entry is absent or a table
    /// (the rule of `sub_table`, which refuses a plain value); the last key is absent or a plain value (`set_value`
    /// would replace a table there whole). A set with no entry passes the last two: its entry is created empty.
    pub fn path_open(&self, id: &str, path: &str) -> bool {
        let Some(entry) = self.table(id) else {
            return true;
        };
        if let Some(item) = quoted_setting(entry, path) {
            return plain(item);
        }
        let parts: Vec<&str> = path.split('.').collect();
        let (last, dirs) = parts.split_last().expect("one part at least");
        let mut cur: &dyn TableLike = entry;
        for d in dirs {
            match cur.get(d) {
                None => return true,
                Some(item) => match item.as_table_like() {
                    Some(next) => cur = next,
                    None => return false,
                },
            }
        }
        cur.get(last).is_none_or(plain)
    }

    /// Note NS13: whether a switch may fill companion `key` of set `id` from what the TOML holds raw: absent, or a
    /// finite number or an array of them that `key_is_dead` accepts. Anything else (a string, a non-finite float the
    /// reader turns into null, a table, a live number) is the user's and stays, even where a texture-set block hides
    /// it from the settings. Where the block holds the value too, that one is in use and decides.
    pub fn fillable(&self, id: &str, key: &str) -> bool {
        let entry = self.table(id);
        let block = entry.and_then(|t| t.get(Kind::Txst.key())?.as_table_like());
        let of_block = cs_pbr::pgp_to_cs(key, None).and_then(|(cs, _)| block?.get(cs));
        if of_block.is_none() && !self.path_open(id, key) {
            return false;
        }
        let finite = |v: &Value| match v {
            Value::Integer(_) => true,
            Value::Float(f) => f.value().is_finite(),
            _ => false,
        };
        let Some(item) = of_block.or_else(|| entry?.get(key)) else {
            return true;
        };
        let readable = match item.as_value() {
            Some(Value::Array(a)) => a.iter().all(finite),
            Some(v) => finite(v),
            None => false,
        };
        // The item itself, not the entry's settings: a texture-set block's overlay has already removed a flat key.
        readable && crate::pgp::settings::key_is_dead(key, toml_to_json(item).as_ref())
    }
}

/// The quoted key `"a.b"` of `t` where a reader takes it: PX16 reads that spelling for a PGPatcher setting only, so a
/// `skin` or CS block field written so is some other key.
fn quoted_setting<'a>(t: &'a dyn TableLike, path: &str) -> Option<&'a Item> {
    let setting = path.contains('.') && crate::pgp::schema::spec(path).is_some();
    setting.then(|| t.get(path)).flatten()
}

/// A value that is no table: what a write of a plain value may replace.
fn plain(item: &Item) -> bool {
    item.is_value() && item.as_inline_table().is_none()
}

/// Every value in `t` and the tables under it that reads as `name`, with the keys that lead there and whether it is a
/// plain value.
fn named(
    t: &dyn TableLike,
    name: &str,
    path: &mut Vec<String>,
    found: &mut Vec<(Vec<String>, bool)>,
) {
    for (key, item) in t.iter() {
        let Some(rest) = name.strip_prefix(key) else {
            continue;
        };
        path.push(key.to_string());
        if let Some(sub) = item.as_table_like() {
            if let Some(rest) = rest.strip_prefix('.') {
                named(sub, rest, path, found);
            }
        } else if rest.is_empty() && !item.is_none() {
            found.push((path.clone(), plain(item)));
        }
        path.pop();
    }
}

/// The item at `parts` under the tables of `t`.
fn nested<'a>(t: &'a dyn TableLike, parts: &[&str]) -> Option<&'a Item> {
    let (first, rest) = parts.split_first()?;
    let item = t.get(first)?;
    match rest {
        [] => Some(item),
        _ => nested(item.as_table_like()?, rest),
    }
}

/// `path` goes because a block takes its value over. A table the user wrote there is no value, and stays.
fn move_out(t: &mut dyn TableLike, path: &str) -> bool {
    let parts: Vec<&str> = path.split('.').collect();
    let table = quoted_setting(t, path).is_none() && nested(t, &parts).is_some_and(|i| !plain(i));
    !table && write_path(t, path, None)
}

/// Write `v` at dotted `path` under `t` (sub-tables as dotted keys), or remove it with `None` (and any sub-table it
/// leaves empty). True when something changed.
fn write_path(t: &mut dyn TableLike, path: &str, v: Option<Json>) -> bool {
    let parts: Vec<&str> = path.split('.').collect();
    let (last, dirs) = parts.split_last().expect("one part at least");
    // A quoted setting is the one written, and a value at `b` of a table `a` goes. A table under either name stays.
    let quoted = quoted_setting(t, path).is_some_and(plain);
    // A value is never written over a table. A setting goes to its quoted key where that is free (PX16); else nothing is
    // written.
    if let (false, Some(json_v)) = (quoted, &v) {
        if nested(t, &parts).is_some_and(|i| !plain(i)) {
            let setting = path.contains('.') && crate::pgp::schema::spec(path).is_some();
            let free = setting && !t.contains_key(path);
            let v = json_to_toml(json_v).filter(|_| free);
            let written = v.is_some();
            if let Some(v) = v {
                set_value(t, path, v);
            }
            return written;
        }
    }
    match v {
        Some(json_v) => {
            let Some(v) = json_to_toml(&json_v) else {
                return false;
            };
            if quoted {
                let beside = nested(t, &parts).is_some_and(plain) && remove_path(t, &parts);
                if t.get(path)
                    .and_then(toml_to_json)
                    .is_some_and(|now| now == json_v)
                {
                    return beside;
                }
                set_value(t, path, v);
                return true;
            }
            let mut cur: &mut dyn TableLike = t;
            for d in dirs {
                match sub_table(cur, d, dotted_table) {
                    Some(next) => cur = next,
                    None => return false,
                }
            }
            // The stored value already: no edit (trace-debug #58).
            if cur
                .get(last)
                .and_then(toml_to_json)
                .is_some_and(|now| now == json_v)
            {
                return false;
            }
            set_value(cur, last, v);
            true
        }
        None => {
            // Beside a quoted setting, a table at `a.b` is some other line of the user's.
            let other =
                quoted_setting(t, path).is_some() && nested(t, &parts).is_some_and(|i| !plain(i));
            let literal = quoted && t.remove(path).is_some();
            (!other && remove_path(t, &parts)) || literal
        }
    }
}

/// Remove the key at `parts` under `t`, and any sub-table it leaves empty. True when something changed.
fn remove_path(t: &mut dyn TableLike, parts: &[&str]) -> bool {
    if parts.len() == 1 {
        return t.remove(parts[0]).is_some();
    }
    let Some(sub) = t.get_mut(parts[0]).and_then(Item::as_table_like_mut) else {
        return false;
    };
    let hit = remove_path(sub, &parts[1..]);
    // Pruning an emptied (or already empty) sub-table is a change too: the caller touches.
    let pruned = sub.is_empty();
    if pruned {
        t.remove(parts[0]);
    }
    hit || pruned
}

/// Note BM16: whether the material object of set table `t` follows its texture set in the block field `field`, so that a
/// write of the one goes to both. A value that can't be used in either is left out of it.
fn mato_follows(t: &Table, field: &str) -> bool {
    let block = |k: Kind| Some(block_of(t.get(k.key())?.as_table_like()?, k));
    let (Some(txst), Some(mato)) = (block(Kind::Txst), block(Kind::Mato)) else {
        return false;
    };
    let usable = |b: &CsBlock| !b.bad.iter().any(|k| k == field);
    cs_pbr::SHARED_FIELDS.contains(&field)
        && cs_pbr::mato_synced(Some(&txst), &mato, field)
        && usable(&txst)
        && usable(&mato)
}

/// `key` goes from the table `item`, and its comments stay: at once from an inline table; else it holds `mark` until
/// `cut_marked`, when there are any.
fn drop_key(item: &mut Item, key: &str, mark: &str) {
    if let Some(t) = item.as_inline_table_mut() {
        remove_key(t, key);
    } else if let Some(t) = item.as_table_like_mut() {
        if noted(t, key) {
            set_value(t, key, mark.into());
        } else {
            t.remove(key);
        }
    }
}

/// `block` takes the template's value `v` of its known field `name`, or loses the field with `None`. Of a glint table only
/// the members CS reads change; the others and the comments are the user's (Note RS6). `mark`: as for `drop_key`.
fn put_field(block: &mut Item, name: &str, v: Option<&Json>, mark: &str) {
    let known = cs_pbr::glint_known;
    let glint = field(Kind::Txst, name).is_some_and(|f| f.kind == cs_pbr::FieldKind::Glint);
    let stored = block.get(name).and_then(Item::as_table_like);
    let stored = stored.filter(|_| glint).into_iter().flat_map(|t| t.iter());
    let stored: Vec<String> = stored.map(|(k, _)| k.to_string()).collect();
    let Some(v) = v else {
        if stored.iter().all(|k| known(k)) {
            return drop_key(block, name, mark);
        }
        let known = stored.iter().filter(|k| known(k));
        return known.for_each(|k| drop_key(&mut block[name], k, mark));
    };
    let new = |k: &str| v.get(k).is_some();
    for k in stored.iter().filter(|k| known(k) && !new(k)) {
        drop_key(&mut block[name], k, mark);
    }
    let Some(b) = block.as_table_like_mut() else {
        return;
    };
    if glint && b.get(name).is_some_and(|i| !i.is_table_like()) {
        // A member can't go into a plain value; this one keeps its comment.
        set_value(b, name, toml_edit::InlineTable::new().into());
    }
    let Some(new) = v.as_object() else {
        write_json(b, name, v);
        return;
    };
    for (k, x) in new {
        if known(k) || !stored.contains(k) {
            write_json(b, &format!("{name}.{k}"), x);
        }
    }
}

/// `write_path` for a value that may be a JSON object (a block's `glintParameters`): its keys go one level down.
fn write_json(t: &mut dyn TableLike, path: &str, v: &Json) -> bool {
    match v {
        Json::Object(o) => o.iter().fold(false, |hit, (k, x)| {
            write_json(t, &format!("{path}.{k}"), x) | hit
        }),
        _ => write_path(t, path, Some(v.clone())),
    }
}

/// #37: whether an `add`/`remove` key names file `file` as the engine reads it (`path_key_matches`: case-folded, the
/// extension optional).
pub(crate) fn names_file(key: &str, file: &str) -> bool {
    same_id(key, file) || engine::overrides::path_key_matches(key, file)
}

/// One line of `[sets.slot_links]` (`SlotRef`).
fn link_line(source: &SlotSource, path: &str) -> Value {
    let mut line = toml_edit::InlineTable::new();
    match source {
        SlotSource::File(f) => {
            line.insert("file", Value::from(f.as_str()));
        }
        SlotSource::Pack { set, family } => {
            line.insert("set", Value::from(set.as_str()));
            line.insert("pack", Value::from(family.word()));
        }
    }
    line.insert("path", Value::from(path));
    Value::InlineTable(line)
}

/// Whether set table `t` has the id whose folded form is `lower` (ids compare case-insensitively).
fn is_id(t: &Table, lower: &str) -> bool {
    t.get("id")
        .and_then(Item::as_str)
        .is_some_and(|s| fold_id(s) == lower)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    /// Each value of `t` and the tables under it: the keys to it and its text.
    fn leaves(t: &dyn TableLike, path: &mut Vec<String>, out: &mut Vec<(Vec<String>, String)>) {
        for (k, item) in t.iter() {
            path.push(k.to_string());
            match item.as_table_like() {
                Some(sub) => leaves(sub, path, out),
                None => out.extend(toml_to_json(item).map(|v| (path.clone(), v.to_string()))),
            }
            path.pop();
        }
    }

    fn set_leaves(text: &str) -> Vec<(Vec<String>, String)> {
        let doc: toml_edit::DocumentMut = text.parse().unwrap();
        let mut out = vec![];
        let t = doc[SETS].as_array_of_tables().unwrap().get(0).unwrap();
        leaves(t, &mut vec![], &mut out);
        out.sort();
        out
    }

    /// Q116, over random set tables of quoted, dotted, inline, header and block keys: Remove of any unknown row leaves
    /// the text as it was, or takes exactly that one value and no comment.
    #[test]
    fn remove_of_an_unknown_row_takes_its_value_or_nothing() {
        const WORDS: [&str; 5] = ["a", "b", "x_on", "skin", "cm"];
        // A fixed seed: the same tables on every run.
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let (mut tables, mut removed, mut refused) = (0, 0, 0);
        for _ in 0..4000 {
            let mut text = String::from("[[sets]]\nid = \"s\"\n");
            let mut notes = 0;
            let mut note = |text: &mut String, end: &str| {
                notes += 1;
                write!(text, "# note{notes};{end}").unwrap();
            };
            let mut headers = String::new();
            for n in 0..2 + next(4) {
                let (a, b) = (WORDS[next(5)], WORDS[next(5)]);
                if next(2) == 0 {
                    note(&mut text, "\n");
                }
                let line = match next(7) {
                    0 => format!("\"{a}.{b}\" = {n}"),
                    1 => format!("{a}.{b} = {n}"),
                    2 => format!("{a} = {{ {b} = {n}, \"{b}.a\" = {} }}", n + 10),
                    3 => format!("{a} = {{ {b} = {{ a = {n} }} }}"),
                    4 => format!("\"{a}\" = {n}"),
                    // One name, written twice.
                    5 => format!("\"{a}.{b}\" = {n}\n{a} = {{ {b} = {} }}", n + 20),
                    _ => {
                        write!(headers, "# head{n};\n[sets.{a}]\n# in{n};\n{b} = {n}\n").unwrap();
                        continue;
                    }
                };
                text.push_str(&line);
                text.push(' ');
                if next(2) == 0 {
                    note(&mut text, "");
                }
                text.push('\n');
            }
            text.push_str(&headers);
            // Words drawn twice make a table no TOML reader takes.
            let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else {
                continue;
            };
            tables += 1;
            let before = set_leaves(&text);
            // What the text reads as with no edit: toml_edit prints dotted keys of a table together.
            let untouched = SetsDoc::of(TomlFile::trial(doc.clone())).text();
            let t = doc[SETS].as_array_of_tables().unwrap().get(0).unwrap();
            let rows = entry_of(t).unwrap().settings;
            for name in rows.keys() {
                let mut d = SetsDoc::of(TomlFile::trial(text.parse().unwrap()));
                let can = d.can_remove_unknown("s", name);
                d.remove_unknown("s", name);
                let after = d.text();
                let same: Vec<_> = before
                    .iter()
                    .filter(|(p, _)| p.join(".") == *name)
                    .collect();
                let one = same.len() == 1
                    && !(same[0].0.len() > 1 && RESERVED.contains(&same[0].0[0].as_str()));
                assert_eq!(can, one, "{name}\n{text}");
                if !one {
                    refused += 1;
                    assert_eq!(after, untouched, "{name}");
                    continue;
                }
                removed += 1;
                let mut left = before.clone();
                left.retain(|l| l != same[0]);
                assert_eq!(set_leaves(&after), left, "{name}\n{text}\n{after}");
                for line in text.split('#').skip(1) {
                    let comment = line.split(';').next().unwrap();
                    assert!(
                        after.contains(comment),
                        "{name}: {comment}\n{text}\n{after}"
                    );
                }
            }
        }
        // Premise: the tables reach both outcomes often.
        assert!(
            tables > 500 && removed > 500 && refused > 100,
            "{tables} {removed} {refused}"
        );
    }

    #[test]
    fn a_nan_is_the_same_value_and_nothing_else_is_looser() {
        let same = |a: &str, b: &str| {
            let [a, b] = [a, b].map(|t| toml::from_str::<toml::Table>(t).unwrap().into());
            same_toml(&a, &b)
        };
        assert!(same(
            "a = nan\nb = [{ c = nan }]",
            "b = [{ c = nan }]\na = nan"
        ));
        for (a, b) in [
            ("a = nan", "a = 1.0"),
            ("a = 1", "a = 1.0"),
            ("a = [1, 2]", "a = [2, 1]"),
            ("a = [1]", "a = [1, 2]"),
            ("a = 1", "a = 1\nb = 2"),
            ("a = 1\nb = 2", "a = 1"),
        ] {
            assert!(!same(a, b), "{a} / {b}");
        }
    }
    use serde_json::json;

    /// A `nan` the user wrote is no unsaved change, and a real change beside it still is one.
    #[test]
    fn a_nan_is_no_unsaved_change_of_the_sets() {
        let d = tempfile::tempdir().unwrap();
        for odd in [
            "[[sets]]\nid = \"a/x\"\nglow = nan\n",
            "shiny = nan\n",
            "[project]\norder = [\"a/x\", nan]\nintended = [{ code = nan }]\n",
        ] {
            std::fs::write(d.path().join(FILE_NAME), odd).unwrap();
            let mut s = SetsDoc::open(d.path());
            assert!(!s.sets_unsaved(), "{odd}");
            s.set_json_name(Some("n"));
            assert!(!s.sets_unsaved(), "{odd}");
            s.set_order(&["b".into()]);
            assert!(s.sets_unsaved(), "{odd}");
        }
    }

    fn mark_key(n: usize) -> IntendedKey {
        IntendedKey {
            code: "CHAN-NOT-GRAY".into(),
            subject: format!("texture:t/t{n:03}"),
            sentence: format!("row {n}"),
        }
    }

    /// Note NS6: a `project` that is not a table takes no mark.
    #[test]
    fn a_scalar_project_is_not_editable() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(FILE_NAME), "project = \"bad\"\n").unwrap();
        let mut s = SetsDoc::open(d.path());
        assert!(!s.read_only(), "valid TOML");
        assert!(!s.intended_editable());
        let before = s.f.text();
        s.set_intended_many(&[mark_key(1)]);
        assert_eq!(s.f.text(), before);
    }

    /// Note NS6: marking many keys is one array edit and one touch, with the entries single Mark would write.
    #[test]
    fn a_bulk_mark_is_one_edit_with_the_single_marks_text() {
        let d = tempfile::tempdir().unwrap();
        let keys: Vec<_> = (0..200).map(mark_key).collect();
        let mut one = SetsDoc::open(d.path());
        one.set_intended(&keys[7], true);
        let mut by_one = SetsDoc::open(d.path());
        by_one.set_intended(&keys[7], true);
        for k in &keys {
            by_one.set_intended(k, true);
        }
        let before = crate::project::TOUCHES.with(|n| n.get());
        one.set_intended_many(&keys);
        let touches = crate::project::TOUCHES.with(|n| n.get()) - before;
        assert_eq!(touches, 1, "one touch for 200 keys");
        assert_eq!(one.intended().len(), 200, "the marked key is not doubled");
        assert_eq!(one.f.text(), by_one.f.text(), "same entries and formatting");
    }

    #[test]
    fn undo_keeps_every_export_record() {
        let d = tempfile::tempdir().unwrap();
        let mut doc = SetsDoc::open(d.path());
        let before = doc.text();
        for key in HASH_KEYS {
            if key == LAST_SHA {
                doc.set_project(key, Some(Value::from("latest")));
            } else {
                doc.set_shas(key, &shas(&[("file.json", key)]));
            }
        }
        doc.restore_keeping_json_sha(&before);
        for key in HASH_KEYS {
            if key == LAST_SHA {
                assert_eq!(doc.project_str(key).as_deref(), Some("latest"));
            } else {
                assert_eq!(doc.doc_shas(key), shas(&[("file.json", key)]));
            }
        }
    }

    /// Review M7 (#58, Note BS11): a hash record written by hand as a standard `[project.cs_pbr_sha256]` table is
    /// compared like the inline form: an equal rewrite is no edit, and clearing it removes the table.
    #[test]
    fn a_standard_table_hash_record_compares_and_clears() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join(FILE_NAME),
            "[project.cs_pbr_sha256]\n\"a.json\" = \"x\"\n",
        )
        .unwrap();
        let mut s = SetsDoc::open(d.path());
        let shas = s.cs_pbr_shas();
        assert_eq!(shas.len(), 1);
        s.record_table(HashTable::CsPbr, &shas, &BTreeSet::new())
            .unwrap();
        assert!(!s.is_dirty(), "an equal map is no edit");
        s.record_table(HashTable::CsPbr, &BTreeMap::new(), &BTreeSet::new())
            .unwrap();
        assert!(s.cs_pbr_shas().is_empty(), "the table is removed");
        assert!(s.is_dirty());
    }

    /// Trace-debug #58: writing what is already stored (a focused field left unchanged) is no edit.
    #[test]
    fn writing_an_equal_value_does_not_dirty() {
        let d = tempfile::tempdir().unwrap();
        let mut s = SetsDoc::open(d.path());
        s.create_set("a/x");
        s.set_value("a/x", "rename", Some(json!("n")));
        s.set_json_name(Some("mine"));
        s.create_set("a/y");
        s.add_cs_block("a/y", Kind::Txst);
        s.set_value("a/y", "specular_level", Some(json!(0.5)));
        s.save(false).unwrap();
        s.set_value("a/x", "rename", Some(json!("n")));
        assert!(!s.is_dirty(), "set_value");
        s.set_json_name(Some("mine"));
        assert!(!s.is_dirty(), "set_project");
        s.set_value("a/y", "specular_level", Some(json!(0.5)));
        assert!(!s.is_dirty(), "a key mapped into the texture-set block");
        s.set_value("a/x", "rename", Some(json!("m")));
        assert!(s.is_dirty(), "a change still dirties");
    }

    /// Note RG: a slot's texture is stored beside its path, moves with the set that packs it (a swap of two ids too), and
    /// goes with any plain write of the slot, in the text as in the entries.
    #[test]
    fn a_slot_link_is_stored_beside_the_path_and_follows_its_set() {
        let d = tempfile::tempdir().unwrap();
        let mut s = SetsDoc::open(d.path());
        let links = |s: &SetsDoc| {
            let e = s.entries().iter().find(|e| e.id == "c/z").unwrap().clone();
            assert!(!e.settings.contains_key("slot_links"), "no JSON setting");
            e.slot_links
        };
        let pack = |set: &str| SlotSource::Pack {
            set: set.into(),
            family: PackFamily::of_suffix("rfaos").unwrap(),
        };
        let file = SlotSource::File("a/x_f.png".into());
        s.set_slot("c/z", 7, Some(r"textures\a\x_f.dds"), Some(&file));
        s.set_slot(
            "c/z",
            6,
            Some(r"textures\a\x_rmaos.dds"),
            Some(&pack("a/x")),
        );
        s.set_slot(
            "c/z",
            8,
            Some(r"textures\b\y_rmaos.dds"),
            Some(&pack("b/y")),
        );
        s.save(false).unwrap();
        let mut s = SetsDoc::open(d.path());
        s.retarget_autos(&[("a/x".into(), "b/y".into()), ("b/y".into(), "a/x".into())]);
        let l = links(&s);
        assert_eq!(l[&6].source, pack("b/y"), "{}", s.text());
        assert_eq!(l[&8].source, pack("a/x"));
        assert_eq!(l[&7].source, file);
        assert_eq!(l[&6].path, r"textures\a\x_rmaos.dds", "the guard stays");
        s.rename_set("b/y", "b/new");
        assert_eq!(links(&s)[&6].source, pack("b/new"));
        s.set_value("c/z", "slot6", Some(json!(r"textures\other.dds")));
        s.set_value("c/z", "slot7", None);
        assert_eq!(links(&s).into_keys().collect::<Vec<_>>(), [8]);
        s.set_value("c/z", "slot8", Some(json!("")));
        assert!(links(&s).is_empty() && !s.text().contains("slot_links"));
    }

    /// Two entries whose ids differ only in case are both in the file (the first one counts): a rename changes each one's
    /// own lines, and never writes one entry's into the other.
    #[test]
    fn a_rename_keeps_two_entries_of_one_id_apart() {
        let d = tempfile::tempdir().unwrap();
        let entry = |id: &str, set: &str| {
            format!(
                "[[sets]]\nid = \"{id}\"\nslot8 = \"textures/{set}.dds\"\n[sets.borrow]\nslot2 = \"{set}\"\n\
                 [sets.slot_links]\nslot8 = {{ set = \"{set}\", pack = \"rmaos\", path = \"textures/{set}.dds\" }}\n"
            )
        };
        let text = entry("a/helm", "b/x") + &entry("a/HELM", "b/y");
        std::fs::write(d.path().join("sdc-project.toml"), text).unwrap();
        let mut s = SetsDoc::open(d.path());
        s.rename_set("b/y", "b/new");
        s.save(false).unwrap();
        let s = SetsDoc::open(d.path());
        let sources: Vec<_> = (s.entries().iter())
            .filter(|e| same_id(&e.id, "a/helm"))
            .map(|e| (e.borrow[&2].clone(), e.slot_links[&8].clone()))
            .collect();
        let link = |set: &str, at: &str| SlotRef {
            source: SlotSource::Pack {
                set: set.into(),
                family: PackFamily::Rmaos,
            },
            path: format!("textures/{at}.dds"),
        };
        let want = [
            ("b/x".into(), link("b/x", "b/x")),
            ("b/new".into(), link("b/new", "b/y")),
        ];
        assert_eq!(sources, want, "{}", s.text());
    }

    /// REPORT #9: after every mutator the cached `entries()` is what the document holds.
    #[test]
    fn the_entries_cache_follows_every_mutator() {
        let d = tempfile::tempdir().unwrap();
        let mut s = SetsDoc::open(d.path());
        let template = Template {
            name: "t".into(),
            kind: Kind::Txst,
            edids: vec!["E".into()],
            values: serde_json::Map::new(),
        };
        type Step<'a> = (&'a str, Box<dyn Fn(&mut SetsDoc) + 'a>);
        let steps: Vec<Step> = vec![
            ("create_set", Box::new(|s| s.create_set("a/x"))),
            ("add_member", Box::new(|s| s.add_member("a/x", "a/f.png"))),
            (
                "remove_member",
                Box::new(|s| s.remove_member("a/x", "a/g.png")),
            ),
            (
                "set_borrow",
                Box::new(|s| s.set_borrow("a/x", 2, Some("b/y"))),
            ),
            ("set_lock", Box::new(|s| s.set_lock("a/x", 2, true))),
            (
                "set_txst",
                Box::new(|s| s.set_txst("a/x", Some(&TxstMap::default()))),
            ),
            ("set_no_fill", Box::new(|s| s.set_no_fill("a/x", 2, true))),
            (
                "set_shader",
                Box::new(|s| s.set_shader("a/x", Some(engine::shader::Shader::Pbr.into()))),
            ),
            (
                "set_output_name",
                Box::new(|s| s.set_output_name("a/x", Some("steel"))),
            ),
            (
                "set_value",
                Box::new(|s| s.set_value("a/x", "hair", Some(json!(true)))),
            ),
            (
                "set_slot",
                Box::new(|s| {
                    let source = SlotSource::File("a/f.png".into());
                    s.set_slot("a/x", 8, Some("f.dds"), Some(&source))
                }),
            ),
            (
                "set_value on a new set",
                Box::new(|s| s.set_value("c/z", "hair", None)),
            ),
            (
                "add_cs_block",
                Box::new(|s| s.add_cs_block("a/x", Kind::Txst)),
            ),
            (
                "set_cs_value",
                Box::new(|s| s.set_cs_value("a/x", Kind::Mato, "edids", Some(json!(["M"])))),
            ),
            (
                "apply_cs_template",
                Box::new(|s| s.apply_cs_template("a/x", &template)),
            ),
            (
                "remove_cs_block",
                Box::new(|s| s.remove_cs_block("a/x", Kind::Txst)),
            ),
            (
                "remove_cs_block on a new set",
                Box::new(|s| s.remove_cs_block("d/w", Kind::Txst)),
            ),
            (
                "set_cm_value",
                Box::new(|s| s.set_cm_value("a/x", "glossiness", Some(json!(0.5)))),
            ),
            ("set_cm_export", Box::new(|s| s.set_cm_export("a/x", false))),
            (
                "set_xpmf",
                Box::new(|s| s.set_xpmf("a/x", json!({"name": "n"}).as_object().cloned())),
            ),
            ("set_xpmf none", Box::new(|s| s.set_xpmf("a/x", None))),
            (
                "set_order",
                Box::new(|s| s.set_order(&["a/x".into(), "b/y".into()])),
            ),
            ("rename_set", Box::new(|s| s.rename_set("a/x", "a/renamed"))),
            (
                "rename_set (no order)",
                Box::new(|s| {
                    s.set_order(&[]);
                    s.rename_set("a/renamed", "a/again")
                }),
            ),
            (
                "retarget_auto",
                Box::new(|s| {
                    s.retarget_auto("a/x", "a/y");
                }),
            ),
            ("delete_set", Box::new(|s| s.delete_set("c/z", &[]))),
            ("add_section", Box::new(|s| s.add_section(&Settings::new()))),
            ("set_json_name", Box::new(|s| s.set_json_name(Some("n")))),
            (
                "restore_keeping_json_sha",
                Box::new(|s| s.restore_keeping_json_sha("[[sets]]\nid = \"r/one\"\n")),
            ),
            (
                "restore",
                Box::new(|s| s.restore("[[sets]]\nid = \"r/two\"\n")),
            ),
            ("reload", Box::new(|s| s.reload())),
        ];
        for (what, step) in &steps {
            s.entries();
            step(&mut s);
            assert_eq!(*s.entries(), s.parse_entries(), "{what}");
        }
    }

    /// Review M1: removing the last key of a block, or a key under an empty sub-table that gets pruned, is a change:
    /// rev moves, the document is dirty and the cached entries match.
    #[test]
    fn pruning_a_block_sub_table_bumps_the_revision() {
        let d = tempfile::tempdir().unwrap();
        let mut s = SetsDoc::open(d.path());
        s.restore(
            "[[sets]]\nid = \"a/x\"\n[sets.cm]\nglossiness = 0.5\n[sets.cm.extra]\n\
             [sets.cs_txst]\nedids = []\n[sets.cs_txst.glintParameters]\n",
        );
        type Step<'a> = (&'a str, Box<dyn Fn(&mut SetsDoc) + 'a>);
        let steps: Vec<Step> = vec![
            (
                "cm: empty sub-table pruned",
                Box::new(|s| s.set_cm_value("a/x", "extra.k", None)),
            ),
            (
                "cm: last key",
                Box::new(|s| s.set_cm_value("a/x", "glossiness", None)),
            ),
            (
                "cs: empty sub-table pruned",
                Box::new(|s| s.set_cs_value("a/x", Kind::Txst, "glintParameters.enabled", None)),
            ),
        ];
        for (what, step) in &steps {
            s.entries();
            let rev = s.rev();
            let text = s.text();
            step(&mut s);
            assert_ne!(s.text(), text, "{what}: the document changed");
            assert_ne!(s.rev(), rev, "{what}");
            assert!(s.is_dirty(), "{what}");
            assert_eq!(*s.entries(), s.parse_entries(), "{what}");
        }
    }

    /// Backlog L55: writing the output name a set already has is no edit (no revision bump, no dirty flag).
    #[test]
    fn an_equal_output_name_write_is_no_edit() {
        let d = tempfile::tempdir().unwrap();
        let mut s = SetsDoc::open(d.path());
        s.restore("[[sets]]\nid = \"a/x\"\noutput_name = \"same\" # kept\n");
        let (rev, dirty, text) = (s.rev(), s.is_dirty(), s.text());
        s.set_output_name("a/x", Some("same"));
        assert_eq!((s.rev(), s.is_dirty()), (rev, dirty));
        assert_eq!(s.text(), text, "the document is not rewritten");
        s.set_output_name("a/x", Some("other"));
        assert_ne!(s.rev(), rev, "a different name is an edit");
    }

    fn shas(items: &[(&str, &str)]) -> BTreeMap<String, String> {
        items
            .iter()
            .map(|(p, s)| (p.to_string(), s.to_string()))
            .collect()
    }

    /// One path of one kind to record.
    fn record(kind: &str, path: &str, sha: &str) -> SideChanges {
        SideChanges {
            tables: BTreeMap::from([(
                kind.to_string(),
                BTreeMap::from([(path.to_string(), Some(sha.to_string()))]),
            )]),
            last_json_sha256: None,
        }
    }

    fn side_file(s: &SetsDoc) -> Json {
        serde_json::from_slice(&std::fs::read(s.sidecar_path()).unwrap()).unwrap()
    }

    /// `[project] auto_skin` and `auto_type` are inline tables, a quote and a backslash escaped in a key; empty ones go. A
    /// string alone means Advanced Skin wrote `skin_albedo`; an entry that holds no diffuse's type is left out.
    #[test]
    fn auto_skin_reads_back_what_it_writes_and_the_older_form() {
        use Subtype::{Diffuse, PbrAlbedo, SkinAlbedo};
        let d = tempfile::tempdir().unwrap();
        let mut s = SetsDoc::open(d.path());
        let (a, b) = ("a/first.png", r#"b/se"c\ond.png"#);
        let record = |before, written, now| DiffuseRecord {
            before,
            written,
            now,
        };
        let recs = [
            (a, record(PbrAlbedo, true, Diffuse)),
            (b, record(PbrAlbedo, false, SkinAlbedo)),
        ];
        s.edit_lists(|l| recs.iter().for_each(|(k, r)| l.put_skin(k, Some(*r))));
        assert_eq!(
            s.text(),
            "[project]\nauto_skin = { 'b/se\"c\\ond.png' = \"\" }\nauto_type = { \"a/first.png\" = { now = \"diffuse\", before = \"pbr_albedo\" }, 'b/se\"c\\ond.png' = { now = \"skin_albedo\", inferred = \"pbr_albedo\" } }\n"
        );
        assert_eq!(s.auto_skin(), recs.map(|(k, r)| (k.to_string(), r)).into());
        s.edit_lists(|l| recs.iter().for_each(|(k, _)| l.put_skin(k, None)));
        assert!(!s.text().contains("auto_"), "{}", s.text());

        let old = "[project]\nauto_skin = { a = \"diffuse\", b = \"\", c = 1, d = \"normal\", e = \"pbr_albedoo\" }\n";
        std::fs::write(d.path().join(FILE_NAME), old).unwrap();
        let want = [
            ("a", record(Diffuse, true, SkinAlbedo)),
            ("b", record(Diffuse, false, SkinAlbedo)),
        ];
        let read = SetsDoc::open(d.path()).auto_skin();
        assert_eq!(read, want.map(|(k, r)| (k.to_string(), r)).into());
    }

    /// Note DU1: a set with `x.png`, and with `with_key` also `k.png`, in each of `add`, `remove` and `share`.
    fn set_with_key(dir: &Path, with_key: bool) -> SetsDoc {
        let mut s = SetsDoc::open(dir);
        s.create_set("a/s");
        for list in ["add", "remove", "share"] {
            s.list_edit("a/s", list, "x.png", true);
            if with_key {
                s.list_edit("a/s", list, "k.png", true);
            }
        }
        s
    }

    /// Note DU1: the key leaves all three lists, and the text is that of a set that never had it.
    #[test]
    fn drop_entry_removes_the_key_from_add_remove_and_share() {
        let d = tempfile::tempdir().unwrap();
        let mut s = set_with_key(d.path(), true);
        let d2 = tempfile::tempdir().unwrap();
        let want = set_with_key(d2.path(), false).text();
        assert_ne!(s.text(), want, "guard: the key is in the text");
        assert!(s.drop_entry("a/s", "K.PNG"), "the key was in three lists");
        assert_eq!(s.text(), want);
    }

    /// Note DU1: a key no list names changes nothing and says so.
    #[test]
    fn drop_entry_on_an_absent_key_leaves_the_text_identical() {
        let d = tempfile::tempdir().unwrap();
        let mut s = set_with_key(d.path(), false);
        let (text, rev) = (s.text(), s.rev());
        assert!(!s.drop_entry("a/s", "k.png"));
        assert_eq!((s.text(), s.rev()), (text, rev));
    }

    /// Note DU1: a read-only document drops nothing.
    #[test]
    fn drop_entry_on_a_read_only_doc_reports_no_change() {
        let d = tempfile::tempdir().unwrap();
        let mut s = set_with_key(d.path(), true);
        s.f.error = Some("broken".into());
        let (text, rev) = (s.text(), s.rev());
        assert!(!s.drop_entry("a/s", "k.png"));
        assert_eq!((s.text(), s.rev()), (text, rev));
    }

    /// Note DU1: an id with no `[[sets]]` table gets none made, so no entry appears and the cache key holds.
    #[test]
    fn drop_entry_on_an_unknown_id_creates_no_table() {
        let d = tempfile::tempdir().unwrap();
        let mut s = set_with_key(d.path(), true);
        let (text, rev) = (s.text(), s.rev());
        assert!(!s.drop_entry("nowhere/else", "k.png"));
        assert_eq!(s.text(), text, "no table was appended");
        assert_eq!(s.rev(), rev);
        let d2 = tempfile::tempdir().unwrap();
        let mut empty = SetsDoc::open(d2.path());
        let (text, rev) = (empty.text(), empty.rev());
        assert!(!empty.drop_entry("nowhere/else", "k.png"));
        assert_eq!((empty.text(), empty.rev()), (text, rev), "no `sets` array");
    }

    /// A document that cannot be edited (a broken `sdc-project.toml`, ruling P8).
    fn read_only_doc(dir: &Path) -> SetsDoc {
        std::fs::write(dir.join(FILE_NAME), "[[sets]\nbroken").unwrap();
        let s = SetsDoc::open(dir);
        assert!(s.read_only(), "guard: the document is read-only");
        s
    }

    fn refusal(w: SideWrite) -> (NotWrittenReason, Observation, SideChanges) {
        match w {
            SideWrite::Refused {
                reason,
                observation,
                pending,
                ..
            } => (reason, observation, pending),
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    /// Fix round 1 minor: a refused publish that left its staged file says where (`NotWritten::staged_left`), so the
    /// row can name it. Catches a refusal that drops the field.
    #[test]
    fn a_refused_publish_carries_its_staged_file() {
        let left = PathBuf::from("_sdc/.sdc-staged.tmp");
        let nw = engine::publish::NotWritten {
            path: PathBuf::from("_sdc/generated.json"),
            reason: NotWrittenReason::ChangedDuringExport,
            disk_sha256: Some("h".into()),
            staged_left: Some(left.clone()),
        };
        let ch = record(CS_SHA, "a.json", "1");
        let SideWrite::Refused {
            staged_left,
            observation,
            ..
        } = refused_by(nw, &ch)
        else {
            panic!("a refusal");
        };
        assert_eq!(staged_left, Some(left));
        assert_eq!(observation, Observation::Present { sha256: "h".into() });
    }

    /// Task 13 (review C3): two instances record different paths of one kind; the file holds both. Catches a write of
    /// the whole map per kind, which leaves only the last writer's paths.
    #[test]
    fn two_instances_keep_each_others_paths_of_the_same_kind() {
        let d = tempfile::tempdir().unwrap();
        let mut a = SetsDoc::open(d.path());
        let mut b = SetsDoc::open(d.path());
        a.record_table(
            HashTable::CsPbr,
            &shas(&[("a.json", "1")]),
            &BTreeSet::new(),
        )
        .unwrap();
        b.record_table(
            HashTable::CsPbr,
            &shas(&[("b.json", "2")]),
            &BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(
            side_file(&a),
            json!({"cs_pbr_sha256": {"a.json": "1", "b.json": "2"}})
        );
        assert_eq!(
            b.cs_pbr_shas(),
            shas(&[("a.json", "1"), ("b.json", "2")]),
            "the second instance reads what it merged"
        );
    }

    /// Two instances opened on a sidecar holding `a.json -> H1`.
    fn two_on_h1(dir: &Path) -> (SetsDoc, SetsDoc) {
        let p = dir.join("_sdc").join("generated.json");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, br#"{"cs_pbr_sha256":{"a.json":"H1"}}"#).unwrap();
        (SetsDoc::open(dir), SetsDoc::open(dir))
    }

    /// FS-C53 (fs-t13 C1): B's whole map still holds `a.json -> H1` when it records only `b.json`; A's `H2` stays.
    /// Catches a record that sets every path of the caller's map, which restores B's stale hash.
    #[test]
    fn a_record_never_restores_a_stale_hash_of_another_path() {
        let d = tempfile::tempdir().unwrap();
        let (mut a, mut b) = two_on_h1(d.path());
        a.record_table(
            HashTable::CsPbr,
            &shas(&[("a.json", "H2")]),
            &BTreeSet::new(),
        )
        .unwrap();
        b.record_table(
            HashTable::CsPbr,
            &shas(&[("a.json", "H1"), ("b.json", "Hb")]),
            &BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(
            side_file(&a),
            json!({"cs_pbr_sha256": {"a.json": "H2", "b.json": "Hb"}})
        );
    }

    /// FS-C53: A removes `a.json`; B's later record of `b.json`, from a map still holding `a.json`, does not bring it
    /// back. Catches a record that sets every path of the caller's map.
    #[test]
    fn a_record_never_resurrects_a_path_another_instance_removed() {
        let d = tempfile::tempdir().unwrap();
        let (mut a, mut b) = two_on_h1(d.path());
        a.record_table(HashTable::CsPbr, &BTreeMap::new(), &BTreeSet::new())
            .unwrap();
        b.record_table(
            HashTable::CsPbr,
            &shas(&[("a.json", "H1"), ("b.json", "Hb")]),
            &BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(side_file(&a), json!({"cs_pbr_sha256": {"b.json": "Hb"}}));
    }

    /// FS-C53: a legacy key (an absolute path with `\`, audit 08c-1) that the caller's map holds re-keyed with `/` and
    /// the same hash is no change; with a new hash the `/` key is set and the legacy key goes. Catches a diff against
    /// the raw map, which writes the legacy (possibly stale) hash under the `/` key.
    #[test]
    fn a_legacy_key_is_re_keyed_only_with_a_new_hash() {
        let legacy = if cfg!(windows) {
            r"C:\x\a.json"
        } else {
            r"/x\a.json"
        };
        let slash = legacy.replace('\\', "/");
        let now = shas(&[(legacy, "H1")]);
        let none = BTreeSet::new();
        assert!(SideChanges::of_table(CS_SHA, &now, &shas(&[(&slash, "H1")]), &none).is_empty());
        let ch = SideChanges::of_table(CS_SHA, &now, &shas(&[(&slash, "H2")]), &none);
        assert_eq!(
            ch.tables[CS_SHA],
            BTreeMap::from([
                (legacy.to_string(), None),
                (slash.clone(), Some("H2".to_string()))
            ])
        );
        // FS-C54: a path the run wrote is named with its hash unchanged, and its legacy key goes with it.
        let wrote = BTreeSet::from([slash.clone()]);
        let ch = SideChanges::of_table(CS_SHA, &now, &shas(&[(&slash, "H1")]), &wrote);
        assert_eq!(
            ch.tables[CS_SHA],
            BTreeMap::from([
                (legacy.to_string(), None),
                (slash.clone(), Some("H1".to_string()))
            ])
        );
    }

    /// FS-C55 (fs-t13 I2): a CS PBR record refused by the sidecar is kept in the document; another kind's write then
    /// loads the sidecar's older CS PBR table into memory, and a later CS PBR record must still leave the refused path
    /// in the document. Catches a document table rebuilt from the sidecar's table.
    #[test]
    fn a_record_only_the_document_holds_survives_another_kinds_write() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("_sdc").join("generated.json");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, br#"{"cs_pbr_sha256":{"x.json":"0"}}"#).unwrap();
        let mut s = SetsDoc::open(d.path());
        assert!(!s.read_only(), "guard: the document is writable");
        // The same records in other bytes before the swap: the merge is refused as changed meanwhile.
        let q = p.clone();
        let hook = engine::publish::on_before_swap(&p, move || {
            std::fs::write(&q, br#"{ "cs_pbr_sha256": { "x.json": "0" } }"#).unwrap();
        });
        refusal(s.record_changes(&record(CS_SHA, "a.json", "1")).unwrap());
        drop(hook);
        assert!(s.doc_shas(CS_SHA).contains_key("a.json"), "guard");
        let cm = s.record_changes(&record(CM_SHA, "c.json", "3")).unwrap();
        assert_eq!(cm, SideWrite::Written, "guard: another kind's write");
        let cs = s.record_changes(&record(CS_SHA, "b.json", "2")).unwrap();
        assert_eq!(cs, SideWrite::Written);
        assert_eq!(
            s.doc_shas(CS_SHA),
            shas(&[("a.json", "1"), ("b.json", "2"), ("x.json", "0")])
        );
    }

    /// Note RS1: one record of a refused write that the document can't take hides none that it took. Catches a table that
    /// is read from one of the two files as a whole.
    #[test]
    fn a_refused_write_is_read_path_by_path() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("_sdc").join("generated.json");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, br#"{"cs_pbr_sha256":{"a.json":"0","x.json":"0"}}"#).unwrap();
        let text = "[project]\ncs_pbr_sha256 = { \"a.json\" = 7 }\n";
        std::fs::write(d.path().join(FILE_NAME), text).unwrap();
        let mut s = SetsDoc::open(d.path());
        let q = p.clone();
        let hook = engine::publish::on_before_swap(&p, move || {
            std::fs::write(&q, b"{}").unwrap();
        });
        let mut both = record(CS_SHA, "a.json", "1");
        let b = record(CS_SHA, "b.json", "2").tables.remove(CS_SHA).unwrap();
        both.tables.get_mut(CS_SHA).unwrap().extend(b);
        refusal(s.record_changes(&both).unwrap());
        drop(hook);
        assert!(s.text().contains("\"a.json\" = 7"), "{}", s.text());
        let want = shas(&[("a.json", "0"), ("b.json", "2"), ("x.json", "0")]);
        assert_eq!(s.recorded_shas(HashTable::CsPbr), want);
    }

    /// Task 13: two instances record different kinds; the file holds both. Catches a write of the instance's own
    /// in-memory map, which has never seen the other's kind.
    #[test]
    fn two_instances_keep_each_others_kinds() {
        let d = tempfile::tempdir().unwrap();
        let mut a = SetsDoc::open(d.path());
        let mut b = SetsDoc::open(d.path());
        a.record_table(
            HashTable::CsPbr,
            &shas(&[("a.json", "1")]),
            &BTreeSet::new(),
        )
        .unwrap();
        b.record_table(
            HashTable::ComplexMaterial,
            &shas(&[("c.json", "3")]),
            &BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(
            side_file(&a),
            json!({"cs_pbr_sha256": {"a.json": "1"}, "cm_json_sha256": {"c.json": "3"}})
        );
    }

    /// Task 13 (review r2 C2): the legacy scalar is merged under the same lock. Catches `set_last_json_sha256`
    /// writing its instance's whole sidecar beside the locked path, which drops the other instance's CS PBR path.
    #[test]
    fn the_legacy_scalar_goes_through_the_same_merge() {
        let d = tempfile::tempdir().unwrap();
        let mut a = SetsDoc::open(d.path());
        let mut b = SetsDoc::open(d.path());
        b.record_table(
            HashTable::CsPbr,
            &shas(&[("b.json", "2")]),
            &BTreeSet::new(),
        )
        .unwrap();
        a.set_last_json_sha256("L").unwrap();
        assert_eq!(
            side_file(&a),
            json!({"cs_pbr_sha256": {"b.json": "2"}, "last_json_sha256": "L"})
        );
    }

    /// Rule 1: no sidecar when read, one made before the move. Catches a replacing write after the merge, which
    /// overwrites the file that appeared.
    #[test]
    fn a_sidecar_created_after_an_absent_read_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let mut s = SetsDoc::open(d.path());
        let p = s.sidecar_path();
        let q = p.clone();
        let _h = engine::publish::on_before_swap(&p, move || {
            std::fs::write(&q, br#"{"other":1}"#).unwrap();
        });
        let ch = record(CS_SHA, "a.json", "1");
        let (reason, _, pending) = refusal(s.record_changes(&ch).unwrap());
        assert_eq!(reason, NotWrittenReason::AppearedDuringExport);
        assert_eq!(pending, ch);
        assert_eq!(std::fs::read(&p).unwrap(), br#"{"other":1}"#);
    }

    /// Rule 1: a sidecar present when read and edited before the swap. Catches a replace that is not bound to the hash
    /// the merge was made from.
    #[test]
    fn a_sidecar_edited_during_the_merge_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let mut s = SetsDoc::open(d.path());
        let p = s.sidecar_path();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, br#"{"cs_pbr_sha256":{"x.json":"0"}}"#).unwrap();
        let q = p.clone();
        let _h = engine::publish::on_before_swap(&p, move || {
            std::fs::write(&q, br#"{"edited":true}"#).unwrap();
        });
        let ch = record(CS_SHA, "a.json", "1");
        let (reason, observation, pending) = refusal(s.record_changes(&ch).unwrap());
        assert_eq!(reason, NotWrittenReason::ChangedDuringExport);
        assert_eq!(
            observation,
            Observation::Present {
                sha256: engine::publish::sha256_hex(br#"{"edited":true}"#)
            }
        );
        assert_eq!(pending, ch);
        assert_eq!(std::fs::read(&p).unwrap(), br#"{"edited":true}"#);
    }

    /// Task 13: bytes that are not JSON are listed, not replaced; Overwrite merges the pending hashes into an empty map
    /// and writes valid JSON. Catches a merge that starts from an empty map when the read fails.
    #[test]
    fn a_malformed_sidecar_is_listed_not_replaced() {
        let d = tempfile::tempdir().unwrap();
        let mut s = SetsDoc::open(d.path());
        let p = s.sidecar_path();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"{not json").unwrap();
        let ch = record(CS_SHA, "a.json", "1");
        let (reason, observation, pending) = refusal(s.record_changes(&ch).unwrap());
        assert_eq!(reason, NotWrittenReason::Unparsable);
        assert_eq!(reason.to_string(), "could not be read as JSON");
        assert_eq!(std::fs::read(&p).unwrap(), b"{not json");
        let Observation::Present { sha256 } = observation else {
            panic!("the bytes were read");
        };
        assert_eq!(sha256, engine::publish::sha256_hex(b"{not json"));
        assert_eq!(
            s.overwrite_sidecar(&sha256, &pending).unwrap(),
            SideWrite::Written
        );
        assert_eq!(side_file(&s), json!({"cs_pbr_sha256": {"a.json": "1"}}));
    }

    /// Review r2 I1: nothing holds the lock while a row waits, and another instance meets the same refusal rather
    /// than a lock. Catches a guard kept in the row (or the document) until Overwrite.
    #[test]
    fn the_lock_is_free_while_the_row_waits() {
        let d = tempfile::tempdir().unwrap();
        let mut a = SetsDoc::open(d.path());
        let mut b = SetsDoc::open(d.path());
        let p = a.sidecar_path();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"{not json").unwrap();
        // The refusal stays alive across both probes, as a row holds it.
        let held = a.record_changes(&record(CS_SHA, "a.json", "1")).unwrap();
        assert!(matches!(held, SideWrite::Refused { .. }), "{held:?}");
        let lock = p.with_file_name("generated.lock");
        assert!(FileLock::take(&lock, std::time::Duration::ZERO)
            .unwrap()
            .is_some());
        let (reason, ..) = refusal(b.record_changes(&record(CS_SHA, "b.json", "2")).unwrap());
        assert_eq!(reason, NotWrittenReason::Unparsable, "not Locked");
        assert!(matches!(held, SideWrite::Refused { .. }), "still held");
    }

    /// Review r3 I2: an approved retry merges into the bytes the user approved. Catches a retry that applies its delta
    /// to an empty map, which loses the other writer's entry. The document is read-only: the retry needs no document.
    #[test]
    fn an_approved_retry_keeps_another_writers_entries() {
        let d = tempfile::tempdir().unwrap();
        let mut s = read_only_doc(d.path());
        let p = s.sidecar_path();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, br#"{"cs_pbr_sha256":{"seed.json":"s"}}"#).unwrap();
        let other = br#"{"cs_pbr_sha256": {"other.json": "x"}}"#;
        let q = p.clone();
        let hook = engine::publish::on_before_swap(&p, move || std::fs::write(&q, other).unwrap());
        let ch = record(CS_SHA, "a.json", "1");
        let (reason, observation, pending) = refusal(s.record_changes(&ch).unwrap());
        drop(hook);
        assert_eq!(reason, NotWrittenReason::ChangedDuringExport);
        let Observation::Present { sha256 } = observation else {
            panic!("the bytes were read");
        };
        assert_eq!(
            s.overwrite_sidecar(&sha256, &pending).unwrap(),
            SideWrite::Written
        );
        assert_eq!(
            side_file(&s),
            json!({"cs_pbr_sha256": {"other.json": "x", "a.json": "1"}})
        );
    }

    /// Task 13: Overwrite is bound to the hash the row showed. Catches an overwrite that writes whatever is there now.
    #[test]
    fn an_overwrite_of_a_sidecar_changed_since_listing_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let mut s = SetsDoc::open(d.path());
        let p = s.sidecar_path();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"{not json").unwrap();
        let (_, observation, pending) =
            refusal(s.record_changes(&record(CS_SHA, "a.json", "1")).unwrap());
        let Observation::Present { sha256 } = observation else {
            panic!("the bytes were read");
        };
        std::fs::write(&p, b"{still not json").unwrap();
        let (reason, ..) = refusal(s.overwrite_sidecar(&sha256, &pending).unwrap());
        assert_eq!(reason, NotWrittenReason::ChangedSinceApproved);
        assert_eq!(std::fs::read(&p).unwrap(), b"{still not json");
    }

    /// FS-C47/C49: a link at the sidecar is the user's setup; it is listed, never merged through. Catches a read that
    /// follows the link and a write that replaces it.
    #[cfg(windows)]
    #[test]
    fn a_sidecar_that_is_a_link_is_listed_not_merged_through() {
        let d = tempfile::tempdir().unwrap();
        let mut s = SetsDoc::open(d.path());
        let p = s.sidecar_path();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let target = d.path().join("elsewhere.json");
        std::fs::write(&target, br#"{"theirs":1}"#).unwrap();
        // FS-C52: only the missing privilege (os error 1314) skips; any other error fails the fixture.
        match std::os::windows::fs::symlink_file(&target, &p) {
            Ok(()) => {}
            Err(e) if e.raw_os_error() == Some(1314) => {
                eprintln!("skipped: no right to make a symbolic link ({e})");
                return;
            }
            Err(e) => panic!("symbolic link: {e}"),
        }
        let (reason, observation, _) =
            refusal(s.record_changes(&record(CS_SHA, "a.json", "1")).unwrap());
        assert_eq!(reason, NotWrittenReason::Link);
        assert!(matches!(observation, Observation::Unreadable(_)));
        assert_eq!(std::fs::read(&target).unwrap(), br#"{"theirs":1}"#);
        assert!(std::fs::symlink_metadata(&p).unwrap().is_symlink());
    }

    /// The records an open would take from a sidecar holding them.
    const LINKED_RECORDS: &[u8] = br#"{"cs_pbr_sha256":{"a.json":"1"},"last_json_sha256":"L"}"#;

    /// FS-C56 (fs-t13 I3), with the observation passed in (this account cannot make a symbolic link): a sidecar seen as
    /// a link imports no record, though the path reads as JSON holding them. Open and reload both load through
    /// `load_seen`. Catches a load that reads the path whatever `see_sidecar` saw there.
    #[test]
    fn a_sidecar_seen_as_a_link_imports_nothing() {
        let d = tempfile::tempdir().unwrap();
        let mut s = SetsDoc::open(d.path());
        let p = s.sidecar_path();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, LINKED_RECORDS).unwrap();
        s.f.reload();
        s.load_seen(Seen::Link);
        assert!(s.cs_pbr_shas().is_empty(), "{:?}", s.cs_pbr_shas());
        assert_eq!(s.last_json_sha256(), None);
        assert!(
            s.doc_shas(CS_SHA).is_empty(),
            "nothing reaches the document"
        );
        // Control: the same file seen as a plain file is imported.
        s.load_seen(see_sidecar(&p));
        assert_eq!(s.cs_pbr_shas(), shas(&[("a.json", "1")]));
    }

    /// FS-C58 (fix round 2), with the observation passed in as above: a load that sees a link says so, and a later
    /// load that sees a plain file or none clears it. Catches a flag that is never set, and one that sticks.
    #[test]
    fn the_link_flag_follows_the_last_load() {
        let d = tempfile::tempdir().unwrap();
        let mut s = SetsDoc::open(d.path());
        assert!(!s.sidecar_is_link(), "no sidecar");
        let p = s.sidecar_path();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, LINKED_RECORDS).unwrap();
        s.load_seen(Seen::Link);
        assert!(s.sidecar_is_link());
        s.reload();
        assert!(!s.sidecar_is_link(), "a plain file clears it");
        s.load_seen(Seen::Link);
        std::fs::remove_file(&p).unwrap();
        s.reload();
        assert!(!s.sidecar_is_link(), "no file clears it");
    }

    /// FS-C58 with FS-C66/C67: a read under the lock sets and clears the link flag as a load does, so the drawer's
    /// standing row follows the last read. Catches a flag only open and reload set.
    #[test]
    fn the_link_flag_follows_a_read_under_the_lock() {
        let d = tempfile::tempdir().unwrap();
        let mut s = SetsDoc::open(d.path());
        assert!(!s.sidecar_is_link(), "guard: no sidecar at open");
        s.observe(&Seen::Link);
        assert!(s.sidecar_is_link(), "a read that sees a link sets it");
        s.observe(&Seen::Bytes {
            sha256: "00".into(),
            map: Some(serde_json::Map::new()),
        });
        assert!(
            !s.sidecar_is_link(),
            "a read that sees a plain file clears it"
        );
    }

    /// FS-C65, with the observation passed in as above: a sidecar the last load saw as a link, unreadable or not JSON is
    /// one the finisher refuses, so Review's copy of a record never counts it as changed, while the document still takes
    /// the record. Catches a preview that applies the change to the empty map such a load leaves.
    #[test]
    fn a_preview_never_changes_a_sidecar_the_finisher_refuses() {
        let refused = [
            ("link", Seen::Link),
            ("unreadable", Seen::Unreadable("denied".into())),
            (
                "not JSON",
                Seen::Bytes {
                    sha256: "00".into(),
                    map: None,
                },
            ),
        ];
        for (what, seen) in refused {
            let d = tempfile::tempdir().unwrap();
            std::fs::write(d.path().join(FILE_NAME), "[project]\n").unwrap();
            let mut s = SetsDoc::open(d.path());
            s.load_seen(seen);
            let new = shas(&[("a.json", "1")]);
            let touched: BTreeSet<String> = ["a.json".to_string()].into();
            let mut r = s.record_preview();
            assert!(
                r.record(&s.table_changes(HashTable::CsPbr, &new, &touched)),
                "{what}: the document takes it"
            );
            assert!(!r.side_changed(), "{what}");
        }
        // Control: a load that saw no file.
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(FILE_NAME), "[project]\n").unwrap();
        let mut s = SetsDoc::open(d.path());
        s.load_seen(Seen::Absent);
        let mut r = s.record_preview();
        let touched: BTreeSet<String> = ["a.json".to_string()].into();
        r.record(&s.table_changes(HashTable::CsPbr, &shas(&[("a.json", "1")]), &touched));
        assert!(r.side_changed(), "control");
    }

    /// FS-C56 with a real link, present before `SetsDoc::open` and before a reload: no record of its target is
    /// imported. Catches a load that follows the link. Skips only without the right to make one (os error 1314).
    #[test]
    fn a_linked_sidecar_is_never_read_on_open_or_reload() {
        let d = tempfile::tempdir().unwrap();
        let target = d.path().join("elsewhere.json");
        std::fs::write(&target, LINKED_RECORDS).unwrap();
        let p = d.path().join("_sdc").join("generated.json");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(&target, &p);
        #[cfg(not(windows))]
        let made = std::os::unix::fs::symlink(&target, &p);
        match made {
            Ok(()) => {}
            Err(e) if cfg!(windows) && e.raw_os_error() == Some(1314) => {
                eprintln!("skipped: no right to make a symbolic link ({e})");
                return;
            }
            Err(e) => panic!("symbolic link: {e}"),
        }
        let mut s = SetsDoc::open(d.path());
        assert!(s.cs_pbr_shas().is_empty(), "open: {:?}", s.cs_pbr_shas());
        assert_eq!(s.last_json_sha256(), None);
        assert!(s.sidecar_is_link(), "FS-C58: open says so");
        s.reload();
        assert!(s.cs_pbr_shas().is_empty(), "reload: {:?}", s.cs_pbr_shas());
        assert_eq!(s.last_json_sha256(), None);
        assert!(s.sidecar_is_link(), "FS-C58: reload says so");
    }

    /// FS-C47/C49 (the part that needs no privilege): a link is refused with `Link` and no hash, so its row cannot be
    /// approved (`disk_sha256` is `None`). Catches a link reported as unparsable JSON, which would carry the target's
    /// hash and make the row approvable.
    #[test]
    fn a_link_is_refused_with_its_reason_and_no_hash() {
        let ch = record(CS_SHA, "a.json", "1");
        let (reason, observation, pending) = refusal(cannot_merge(Seen::Link, &ch));
        assert_eq!(reason, NotWrittenReason::Link);
        assert!(matches!(observation, Observation::Unreadable(_)));
        assert_eq!(pending, ch);
    }

    /// Task 13: a write that failed is written by the retry. Catches an equal shortcut against the in-memory map,
    /// which a failed write has already updated (the retry would then be `Unchanged`).
    #[test]
    fn a_failed_write_can_be_retried() {
        let d = tempfile::tempdir().unwrap();
        let mut s = SetsDoc::open(d.path());
        // A file where the `_sdc` folder goes: the lock (Windows) or the sidecar (elsewhere, where `FileLock` takes
        // nothing) cannot be reached, so the first write fails on every host.
        let folder = s.sidecar_path().parent().unwrap().to_path_buf();
        std::fs::write(&folder, b"not a folder").unwrap();
        let ch = record(CS_SHA, "a.json", "1");
        let first = s.record_changes(&ch);
        assert!(
            !matches!(first, Ok(SideWrite::Written | SideWrite::Unchanged)),
            "guard: the first write fails: {first:?}"
        );
        std::fs::remove_file(&folder).unwrap();
        assert_eq!(s.record_changes(&ch).unwrap(), SideWrite::Written);
        assert_eq!(side_file(&s), json!({"cs_pbr_sha256": {"a.json": "1"}}));
        assert_eq!(
            s.record_changes(&ch).unwrap(),
            SideWrite::Unchanged,
            "the equal shortcut compares with the file"
        );
        // The file is gone (or was replaced): the same record must be written again, whatever memory holds.
        std::fs::remove_file(s.sidecar_path()).unwrap();
        assert_eq!(s.record_changes(&ch).unwrap(), SideWrite::Written);
        assert_eq!(side_file(&s), json!({"cs_pbr_sha256": {"a.json": "1"}}));
    }

    /// Pin: no change records nothing, so no file (and no `_sdc` folder) is made for it.
    #[test]
    fn no_change_writes_no_sidecar() {
        let d = tempfile::tempdir().unwrap();
        let mut s = SetsDoc::open(d.path());
        assert_eq!(
            s.record_changes(&SideChanges::default()).unwrap(),
            SideWrite::Unchanged
        );
        assert!(!s.sidecar_path().exists());
    }
}
