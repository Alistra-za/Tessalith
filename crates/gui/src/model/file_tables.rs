//! Which `[files]` table of `sdc.toml` each setting of a texture is read from, written to and reset in (Notes PA4, PU):
//! `AppModel::row_tables` answers for every row. A table that names another texture too is read, never written or cleared.
//! A packed output, and the bake and size rows of any texture, use every other table; a loose texture's other rows prefer
//! the tables under its full name to those without its extension (`Loose`).
use super::fields::{
    packed_lock, BAKE_LIMIT, BC1_WEIGHTING, BC3_SEARCH, CHANNEL_GUARD, GUARD_A_ALIAS, GUARD_FIELDS,
    VARIANCE_BAKE, WEIGHTING,
};
use super::items::{virtual_key, ItemKind, TextureItem};
use super::shared_alpha::{input_matches, InputMatch};
use super::{AppModel, RowOwn};
use crate::project::{without_ext, ProjectDoc};
use engine::codes::Code;
use engine::policy::ResolvedJob;
use serde_json::{json, Value};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

/// Why an edit is off where a shared table would still decide the field after it.
const SHARED: &str = "A [files] table in sdc.toml that also matches another texture decides this setting. Change it there.";
/// Note PV: why an edit is off where a value stands in the place of the table it would write to.
pub(super) const BLOCKED: &str = "sdc.toml has text that can't be used where this setting belongs. Fix or remove it there, then click Reload.";
/// Why an edit is off where every name of the texture is another's too.
const NO_NAME: &str = "sdc.toml has no name for this texture alone, so a setting made here would change another texture too.";

/// Why an edit has no table to go to.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Off {
    NoName,
    /// This table would still decide the field after it.
    Shared(String),
    /// Note PV: text that can't be used stands at this place, where a table belongs.
    Blocked(String),
}

impl Off {
    /// For a row, which says it on every frame.
    pub(crate) fn short(&self) -> &'static str {
        match self {
            Off::NoName => NO_NAME,
            Off::Shared(_) => SHARED,
            Off::Blocked(_) => BLOCKED,
        }
    }
}

impl std::fmt::Display for Off {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Off::NoName => f.write_str(NO_NAME),
            Off::Shared(t) => write!(
                f,
                "The [files] table \"{t}\" in sdc.toml that also matches another texture decides this setting. Change it there."
            ),
            Off::Blocked(place) => f.write_str(&unusable(place)),
        }
    }
}

/// The two rows of the variance bake (Note PU).
pub(super) fn is_bake(field: &str) -> bool {
    matches!(field, VARIANCE_BAKE | BAKE_LIMIT)
}

/// Whether the value and the lock of the row `field` come from the tables, not from the landed plan, which can have its
/// value from a table the texture shares. Not where a packed flow decides (Note PP): its row takes no reset.
pub(crate) fn uses_applied(job: Option<&ResolvedJob>, field: &str) -> bool {
    resets_by_table(job, field) || job.is_some_and(|j| packed_lock(j, field).is_none())
}

/// Whether the reset arrow of the row `field` comes from the tables alone. A loose texture's other rows show the landed
/// plan's, but for a value it has only from a shared table (`RowTables::only_shared`).
pub(crate) fn resets_by_table(job: Option<&ResolvedJob>, field: &str) -> bool {
    is_bake(field) || job.is_some_and(|j| j.pack.is_some())
}

/// The fields the row `field` stands for: its edits write some of them and its reset clears them all.
pub(super) fn row_fields<'a>(field: &'a &'a str) -> &'a [&'a str] {
    const GUARD: [&str; 5] = [
        GUARD_FIELDS[0].0,
        GUARD_FIELDS[1].0,
        GUARD_FIELDS[2].0,
        GUARD_FIELDS[3].0,
        GUARD_A_ALIAS,
    ];
    match *field {
        "format" => &["format", "color.tag"],
        BC3_SEARCH => &["encoder.bc1_search", "encoder.bc45_search_radius"],
        WEIGHTING => &[WEIGHTING, "encoder.perceptual"],
        BC1_WEIGHTING => &[BC1_WEIGHTING, "encoder.perceptual"],
        CHANNEL_GUARD => &GUARD,
        "alpha.exact_opaque" => &["alpha.exact_opaque", GUARD_A_ALIAS],
        _ => std::slice::from_ref(field),
    }
}

/// Whether `f`, one of the row `field`'s fields, is another row's setting too, which this row's reset only takes along.
fn paired(field: &str, f: &str) -> bool {
    f != field && matches!(f, "color.tag" | "encoder.perceptual")
}

/// The place of `field` in the `[files]` table spelled `table`, as `ProjectDoc::blocked` takes it.
pub(super) fn place<'a>(table: &'a str, field: &'a str) -> Vec<&'a str> {
    let at = ["files", table].into_iter();
    at.chain(field.split('.')).collect()
}

/// `BLOCKED` where an edit of `field` in the table spelled `table` has no place to write to.
pub(super) fn blocked(doc: &ProjectDoc, table: &str, field: &str) -> Option<&'static str> {
    doc.blocked(&place(table, field)).then_some(BLOCKED)
}

/// Note PV: why an edit that would take the text at `place` along, or write over it, is off.
pub(super) fn unusable(place: &str) -> String {
    unusable_in(place, "sdc.toml")
}

pub(super) fn unusable_in(place: &str, file: &str) -> String {
    format!("\"{place}\" in {file} has a value that can't be used. Fix or remove it there, then click Reload.")
}

/// Note PV, the one rule for automatic writes: whether `key`'s entry, or one of a six-file cube's, holds text that can't be
/// used. Such an entry is left alone, asked before anything is listed or noted.
pub(super) fn spared(m: &AppModel) -> impl Fn(&str) -> bool + '_ {
    let skipped = skipped_text(m);
    move |key| m.uses_engine_types(key) || skipped(key)
}

/// Scan evidence also needs a usable table, even when the command forbids automatic edits.
pub(super) fn skipped_text(m: &AppModel) -> impl Fn(&str) -> bool + '_ {
    let faces = std::cell::LazyCell::new(|| {
        let cubes = m.cube_face_keys().into_iter();
        cubes.collect::<HashMap<String, Vec<String>>>()
    });
    move |key| {
        let Some(doc) = m.project.as_ref().filter(|d| d.has_skipped(&["files"])) else {
            return false;
        };
        let tables = m.row_tables(key);
        let bad = |t: &str| doc.has_skipped(&["files", t]).then_some(());
        // Under both names of a loose texture: a reset takes a setting from the one that has it.
        let own = match &tables {
            RowTables::Own(t) => Cow::Borrowed(&t.own[..]),
            RowTables::Key(_) => tables.own(doc),
        };
        tables.any_table(&own, bad).is_some()
            // An automatic write finds its table by the key, one that another texture shares too.
            || (m.packed_job(key).is_none() && doc.entry_has_skipped(key))
            || (faces.get(key)).is_some_and(|f| f.iter().any(|f| doc.entry_has_skipped(f)))
    }
}

/// The name the tables of texture `item`, whose job is `job`, match. A packed output's key has no extension and matches by
/// its virtual file name, so a dot in the key is part of the name.
pub(super) fn match_name<'a>(item: &'a str, job: Option<&ResolvedJob>) -> Cow<'a, str> {
    match job.filter(|j| j.pack.is_some()) {
        Some(j) => virtual_key(item, j).into(),
        None => item.into(),
    }
}

/// The tables that match `name`, in the order the engine applies them: the last one decides.
fn tables_of(doc: &ProjectDoc, name: &str) -> Vec<String> {
    let mut all = doc.matching_file_keys(name);
    all.sort();
    all
}

/// The last of a texture's `own` tables that can be written: text that can't be used in a table's place decides nothing.
fn writable<'a>(
    doc: &ProjectDoc,
    own: impl DoubleEndedIterator<Item = &'a String> + Clone,
) -> Option<&'a String> {
    let table = |t: &&String| blocked(doc, t, "").is_none();
    own.clone().rfind(table).or_else(|| own.last())
}

/// The value texture `item` gets for the field `f` from the tables the engine applies.
pub(super) fn table_value(
    doc: &ProjectDoc,
    job: Option<&ResolvedJob>,
    item: &str,
    f: &str,
) -> Option<Value> {
    doc.last_value(tables_of(doc, &match_name(item, job)).iter(), f)
}

/// The value the row `f` of texture `item`, whose job is `job`, has in `[files]`, by the rule of `row_tables`.
pub(super) fn row_value(
    doc: &ProjectDoc,
    job: Option<&ResolvedJob>,
    item: &str,
    f: &str,
) -> Option<Value> {
    if uses_applied(job, f) {
        table_value(doc, job, item, f)
    } else {
        doc.effective_value(item, f)
    }
}

/// Note PV, the question before every edit of a setting of the loose texture `key`: the `[files]` table that decides `field`
/// for it once it is written there, or why there is none. That is the last of its own tables that has the field; else the
/// one its key finds, or another of its own, that comes after the table that decides now; else a new one. `alone`: only those
/// under its full name are its own, and the edit takes the field out of the others of them, so none of them decides.
pub(crate) fn deciding(
    doc: &ProjectDoc,
    key: &str,
    field: &str,
    alone: bool,
) -> Result<String, Off> {
    let full = key.to_lowercase();
    let own = if alone {
        doc.spellings(&full)
    } else {
        doc.own_tables(key)
    };
    decide(doc, key, field, own, &[key.to_owned(), full], alone)
}

/// `deciding` among the tables `own` and, for a new one, the names `new`.
fn decide(
    doc: &ProjectDoc,
    key: &str,
    field: &str,
    mut own: Vec<String>,
    new: &[String],
    alone: bool,
) -> Result<String, Off> {
    if own.is_empty() && new.is_empty() {
        return Err(Off::NoName);
    }
    own.sort_unstable();
    let all = tables_of(doc, key);
    let blocked = |t: &String| doc.blocked_at(&place(t, field));
    if let ([t], [_]) = (&own[..], &all[..]) {
        if blocked(t).is_none() {
            return Ok(t.clone());
        }
    }
    let last = (all.iter())
        .filter(|t| !(alone && own.contains(t)))
        .rfind(|t| doc.last_value(std::iter::once(*t), field).is_some());
    let wins = |t: &String| last.is_none_or(|l| l <= t);
    let found = doc.file_table_key(key).filter(|t| own.contains(t));
    let mut there = (last.iter().copied().filter(|t| own.contains(t)))
        .chain(&found)
        .chain(own.iter().rev());
    if let Some(t) = there.find(|t| wins(t) && blocked(t).is_none()) {
        return Ok(t.clone());
    }
    // The engine applies the name in small letters after the others.
    let mut free = new
        .iter()
        .filter(|t| !own.contains(t) && blocked(t).is_none());
    if let Some(t) = free.find(|t| wins(t)) {
        return Ok(t.clone());
    }
    let place = own.iter().rev().chain(new).find_map(blocked);
    let beaten = || Off::Shared(last.cloned().unwrap_or_default());
    Err(place.map_or_else(beaten, Off::Blocked))
}

/// Clears `fields` from the tables spelled exactly `own`.
pub(crate) fn clear_own(doc: &mut ProjectDoc, own: &[String], fields: &[&str]) {
    for t in own {
        for f in fields {
            if let Some(v) = doc.exact_value(t, f) {
                doc.clear_exact_file_value(t, f, &v);
            }
        }
    }
}

/// A loose input can block a write without another set claiming the recipe (VD1).
#[derive(Clone, Copy, PartialEq)]
enum PackClaim {
    Packed,
    Refused,
    Disputed,
}

/// `AppModel::row_owns` by item at one items and `sdc.toml` revision, and what is read of the landed files at that items
/// revision.
#[derive(Default)]
pub(super) struct OwnCache {
    rev: (u64, u64),
    pub rows: HashMap<String, RowOwn>,
    inputs: std::cell::OnceCell<HashMap<String, InputMatch>>,
    claims: std::cell::OnceCell<HashMap<String, PackClaim>>,
    /// The items `pack_fills` reads as sources of each set, by set key (indices into `AppModel::items`).
    pub sources: std::cell::OnceCell<HashMap<String, Vec<usize>>>,
    /// `AppModel::named_files`.
    pub named: std::cell::OnceCell<HashMap<String, Vec<String>>>,
    pub grouped: Option<super::input_name::Grouped>,
    /// `AppModel::read_names`, at the `sdc.toml` revision too.
    pub read_names: std::cell::OnceCell<HashMap<String, String>>,
}

impl OwnCache {
    pub fn sync(&mut self, items: u64, doc: u64) {
        if self.rev.0 != items {
            *self = Self::default();
        } else if self.rev.1 != doc {
            self.rows.clear();
            self.read_names.take();
            self.grouped = None;
        }
        self.rev = (items, doc);
    }
}

/// The two names by which the engine finds the tables of the loose texture `key`, and whether each is its alone.
struct Loose {
    key: String,
    /// `key` itself.
    full: bool,
    /// `key` without its extension.
    stem: bool,
}

impl Loose {
    /// The tables under each name that is its alone, in the order the engine applies them.
    fn named(&self, doc: &ProjectDoc) -> [Vec<String>; 2] {
        let full = self.key.to_lowercase();
        let names = [
            self.full.then_some(full.as_str()),
            without_ext(&full).filter(|_| self.stem),
        ];
        names.map(|name| {
            let mut tables = name.map_or_else(Vec::new, |n| doc.spellings(n));
            tables.sort_unstable();
            tables
        })
    }

    /// The tables an edit goes to: those under its full name, else the others.
    fn own(&self, doc: &ProjectDoc) -> Vec<String> {
        let [full, stem] = self.named(doc);
        if full.is_empty() {
            stem
        } else {
            full
        }
    }

    /// The tables a reset of the field `f` clears: `own`'s choice among those that have any text of it.
    fn holding(&self, doc: &ProjectDoc, f: &str) -> Vec<String> {
        let mut named = self.named(doc).into_iter();
        let held = named.find(|n| n.iter().any(|t| doc.written(t, f)));
        held.unwrap_or_else(|| self.own(doc))
    }

    /// The names a new table can have. The engine applies the one in small letters after the others.
    fn new_names(&self) -> Vec<String> {
        let stem = || without_ext(&self.key).filter(|_| self.stem);
        let name = self.full.then_some(self.key.as_str()).or_else(stem);
        let names = name.map(|n| vec![n.to_owned(), n.to_lowercase()]);
        names.unwrap_or_default()
    }

    fn decide(&self, doc: &ProjectDoc, f: &str) -> Result<String, Off> {
        let new = self.new_names();
        decide(doc, &self.key, f, self.own(doc), &new, false)
    }
}

/// The `[files]` tables that match one texture, in the order the engine applies them.
#[derive(Default)]
pub(crate) struct FileTables {
    all: Vec<String>,
    /// Those that match this texture alone.
    pub(super) own: Vec<String>,
    /// The one an edit writes, in its exact spelling: the last that is the texture's own, else a new one. `packed_tables`
    /// takes the name without an extension even where another sorts after it, so its edits go through `set_alone`.
    write: Option<String>,
    /// Set for a loose texture, whose rows but the bake and size ones go by it.
    loose: Option<Loose>,
}

impl FileTables {
    fn loose(&self, f: &str) -> Option<&Loose> {
        self.loose.as_ref().filter(|_| !is_bake(f))
    }

    /// The table an acknowledgement goes to.
    fn allow(&self, doc: &ProjectDoc) -> Option<String> {
        let Some(l) = &self.loose else {
            return self.write.clone();
        };
        let there = writable(doc, l.own(doc).iter()).cloned();
        there.or_else(|| l.new_names().into_iter().next())
    }

    /// The table to write, or why there is none: a later shared table that `beats` the edit is one reason.
    pub(super) fn write(&self, beats: impl Fn(&str) -> bool) -> Result<&String, Off> {
        let w = self.write.as_ref().ok_or(Off::NoName)?;
        let later = (self.all.iter()).filter(|k| *k > w && !self.own.contains(k));
        match later.rev().find(|k| beats(k)) {
            Some(k) => Err(Off::Shared(k.clone())),
            None => Ok(w),
        }
    }
}

/// Where the rows of one texture read, write and reset, as the document stood when it was asked for.
pub(crate) enum RowTables<'a> {
    /// The tables `ProjectDoc::own_tables` finds by the key, where no item of the plan has it.
    Key(Cow<'a, str>),
    Own(FileTables),
}

impl RowTables<'_> {
    /// The texture's own tables, in the order the engine applies them.
    pub(super) fn own(&self, doc: &ProjectDoc) -> Cow<'_, [String]> {
        match self {
            RowTables::Key(k) => doc.own_tables(k).into(),
            RowTables::Own(FileTables { loose: Some(l), .. }) => l.own(doc).into(),
            RowTables::Own(t) => Cow::Borrowed(&t.own),
        }
    }

    /// Those of them that a reset of the field `f` clears.
    fn holding(&self, doc: &ProjectDoc, f: &str) -> Cow<'_, [String]> {
        match self {
            RowTables::Key(k) => doc.own_tables(k).into(),
            RowTables::Own(t) => match t.loose(f) {
                Some(l) => l.holding(doc, f).into(),
                None => Cow::Borrowed(&t.own),
            },
        }
    }

    /// `deciding` for the field `f`, or `None` where every row of the texture writes one table (`FileTables::write`).
    pub(super) fn decide(&self, doc: &ProjectDoc, f: &str) -> Option<Result<String, Off>> {
        match self {
            RowTables::Key(k) => Some(deciding(doc, k, f, false)),
            RowTables::Own(t) => t.loose(f).map(|l| l.decide(doc, f)),
        }
    }

    /// The table an edit of the field `f` writes, in its exact spelling. The caller has asked `why`.
    pub(super) fn table(&self, doc: &ProjectDoc, f: &str) -> Option<String> {
        match (self.decide(doc, f), self) {
            (Some(table), _) => table.ok(),
            (None, RowTables::Own(t)) => t.write.clone(),
            (None, RowTables::Key(_)) => None,
        }
    }

    /// Why the row `field` takes no edit: there is no table of the texture's own, or another one would still decide.
    pub(crate) fn why(&self, doc: &ProjectDoc, field: &str) -> Option<Off> {
        let fields = row_fields(&field);
        match self {
            RowTables::Own(t) if t.loose(field).is_none() => {
                let beats = |k: &str| fields.iter().any(|f| doc.exact_value(k, f).is_some());
                let blocked = |w| fields.iter().find_map(|f| doc.blocked_at(&place(w, f)));
                match t.write(beats) {
                    Ok(w) => blocked(w).map(Off::Blocked),
                    Err(why) => Some(why),
                }
            }
            _ => (fields.iter()).find_map(|f| self.decide(doc, f)?.err()),
        }
    }

    /// `why` for a row.
    pub(crate) fn off(&self, doc: &ProjectDoc, field: &str) -> Option<&'static str> {
        self.why(doc, field).map(|w| w.short())
    }

    /// Note PV: the place of text of the field `f` that can't be used, in the texture's own tables.
    pub(super) fn skipped(&self, doc: &ProjectDoc, f: &str) -> Option<String> {
        self.any_table(&self.holding(doc, f), |t| doc.skipped_at(&place(t, f)))
    }

    /// The first answer of `ask` for `own`, tables of the texture's own, and the one an edit writes.
    fn any_table<T>(&self, own: &[String], ask: impl Fn(&str) -> Option<T>) -> Option<T> {
        let write = match self {
            RowTables::Key(k) => own.is_empty().then_some(k.as_ref()),
            RowTables::Own(t) => {
                let first = t.loose.is_none() || own.is_empty();
                t.write.as_deref().filter(|_| first)
            }
        };
        own.iter().map(String::as_str).chain(write).find_map(ask)
    }
    /// Whether every name of the texture is another's too, so no edit has a table to write.
    pub(super) fn unnamed(&self) -> bool {
        matches!(self, RowTables::Own(FileTables { write: None, .. }))
    }

    /// The value the engine takes for the field `f` from these tables.
    pub(super) fn value(&self, doc: &ProjectDoc, f: &str) -> Option<Value> {
        match self {
            RowTables::Key(k) => doc.effective_value(k, f),
            RowTables::Own(FileTables { loose: Some(l), .. }) => doc.effective_value(&l.key, f),
            RowTables::Own(t) => doc.last_value(t.all.iter(), f),
        }
    }

    /// The value of the field `f` a reset takes away.
    pub(super) fn own_value(&self, doc: &ProjectDoc, f: &str) -> Option<Value> {
        doc.last_value(self.holding(doc, f).iter(), f)
    }

    /// Whether a value of `f` that a reset takes away passes `test`, one that another table's hides included.
    pub(super) fn any_own(
        &self,
        doc: &ProjectDoc,
        f: &str,
        test: impl Fn(Option<Value>) -> bool,
    ) -> bool {
        let own = self.holding(doc, f);
        own.iter().any(|k| test(doc.exact_value(k, f)))
    }

    /// The tables shared with another texture, in the order the engine applies them.
    fn shared(&self) -> impl Iterator<Item = &String> {
        let own = match self {
            RowTables::Own(t) => Some(t),
            RowTables::Key(_) => None,
        };
        own.into_iter()
            .flat_map(|t| t.all.iter().filter(|k| !t.own.contains(k)))
    }

    /// Whether a table shared with another texture sets `f`, which no reset takes away.
    pub(super) fn shared_sets(&self, doc: &ProjectDoc, f: &str) -> Option<Off> {
        let k = self.shared().find(|k| doc.exact_value(k, f).is_some())?;
        Some(Off::Shared(k.clone()))
    }

    /// Whether the row `field` has its value from shared tables alone, so its reset has nothing to clear.
    pub(crate) fn only_shared(&self, doc: &ProjectDoc, field: &str) -> bool {
        let shared = |f: &&str| self.shared_sets(doc, f).is_some();
        !self.owns(doc, field) && row_fields(&field).iter().any(shared)
    }

    /// The value of `f` that a reset leaves in force: the shared tables'.
    pub(super) fn shared_value(&self, doc: &ProjectDoc, f: &str) -> Option<Value> {
        let shared: Vec<_> = self.shared().collect();
        doc.last_value(shared.into_iter(), f)
    }

    /// Whether the row `field`'s reset has something to clear.
    pub(crate) fn owns(&self, doc: &ProjectDoc, field: &str) -> bool {
        let mut fields = row_fields(&field).iter();
        fields.any(|f| self.own_value(doc, f).is_some())
    }

    /// Writes the user's own pick of the field `f`, over whatever text is there. The caller has asked `why`.
    pub(super) fn set(&self, doc: &mut ProjectDoc, f: &str, v: &Value) {
        if let Some(w) = self.table(doc, f) {
            self.drop_unusable(doc, f, &w);
            doc.pick_exact_file_value(&w, f, v);
        }
    }

    /// Takes the text of `f` that can't be used out of the texture's own tables but `w`: the user's pick of `f` settles it
    /// under each of the texture's names (Note PV).
    fn drop_unusable(&self, doc: &mut ProjectDoc, f: &str, w: &str) {
        for t in self.holding(doc, f).iter().filter(|t| *t != w) {
            if doc.skipped_at(&place(t, f)).is_some() {
                doc.clear_field_in(t, f);
            }
        }
    }

    /// `set` along with another edit: text there that can't be used stays (Note PV).
    pub(super) fn set_beside(&self, doc: &mut ProjectDoc, f: &str, v: &Value) {
        if let Some(w) = self.table(doc, f) {
            doc.set_exact_file_value(&w, f, v);
        }
    }
    /// Writes the field `f` to the table an edit writes and clears it from the texture's other ones, any of which can be
    /// applied after it.
    pub(super) fn set_alone(&self, doc: &mut ProjectDoc, f: &str, v: &Value) {
        if let RowTables::Own(FileTables { own, write, .. }) = self {
            let others: Vec<String> = (own.iter().filter(|k| write.as_ref() != Some(k)))
                .cloned()
                .collect();
            clear_own(doc, &others, &[f]);
            let there = (write.as_ref()).filter(|w| doc.exact_value(w, f).as_ref() == Some(v));
            if let Some(w) = there {
                return self.drop_unusable(doc, f, w);
            }
        }
        self.set(doc, f, v);
    }

    /// Clears `fields` along with another edit: text there that can't be used stays (Note PV).
    pub(super) fn clear(&self, doc: &mut ProjectDoc, fields: &[&str]) {
        for f in fields {
            clear_own(doc, &self.holding(doc, f), &[f]);
        }
    }

    /// The user's own reset of the row `field`, whose text goes whatever it is, all but `keep`'s.
    pub(super) fn reset(&self, doc: &mut ProjectDoc, field: &str, keep: &[&str]) {
        for f in row_fields(&field).iter().filter(|f| !keep.contains(f)) {
            if paired(field, f) {
                self.clear(doc, &[f]);
                continue;
            }
            let held = self.holding(doc, f);
            held.iter().for_each(|t| doc.clear_field_in(t, f));
        }
    }

    /// Adds `code` to the acknowledged ones of the table an edit writes. The engine allows what any matching table lists,
    /// so no other table is read or can beat it.
    pub(super) fn acknowledge(&self, doc: &mut ProjectDoc, code: Code) {
        let table = match self {
            RowTables::Key(k) => k.to_string(),
            RowTables::Own(t) => {
                let Some(w) = t.allow(doc) else { return };
                if !doc.has_file_key(&w) {
                    return doc.set_exact_file_value(&w, "allow", &json!([code.as_str()]));
                }
                w
            }
        };
        let mut codes = doc.allow(&table);
        codes.insert(code);
        doc.set_allow(&table, &codes);
    }

    /// Whether an acknowledgement has no table to go to, and why.
    pub(crate) fn acknowledge_off(&self, doc: &ProjectDoc) -> Option<&'static str> {
        let table = match self {
            RowTables::Own(t) => {
                let Some(w) = t.allow(doc) else {
                    return Some(NO_NAME);
                };
                if !doc.has_file_key(&w) {
                    return blocked(doc, &w, "allow");
                }
                w
            }
            RowTables::Key(k) => doc.file_table_key(k).unwrap_or_else(|| k.to_string()),
        };
        let off = blocked(doc, &table, "allow");
        off.or_else(|| doc.allow_is_no_list(&table).then_some(BLOCKED))
    }

    /// Why `reset_all` has nothing to take from a texture that has settings: they are all in tables it shares. The names
    /// in `keep` are no settings here.
    pub(super) fn reset_off(&self, doc: &ProjectDoc, keep: &[&str]) -> Option<&'static str> {
        let RowTables::Own(t) = self else { return None };
        let holds = |k: &String| {
            let fields = doc.entry_fields(k);
            fields.keys().any(|f| !keep.contains(&f.as_str()))
        };
        (!t.own.iter().any(holds) && t.all.iter().any(holds)).then_some(SHARED)
    }

    /// Clears every field but `keep`.
    pub(super) fn reset_all(&self, doc: &mut ProjectDoc, keep: &[&str]) {
        for k in self.own(doc).iter() {
            if doc.has_file_key(k) {
                doc.reset_file_entry(k, keep);
            }
        }
    }

    /// Everything the texture's tables hold, to tell whether an edit changed any of it.
    pub(super) fn fields(&self, doc: &ProjectDoc) -> Vec<BTreeMap<String, Value>> {
        match self {
            RowTables::Key(k) => vec![doc.own_fields(k)],
            RowTables::Own(t) => t.all.iter().map(|k| doc.entry_fields(k)).collect(),
        }
    }
}

impl AppModel {
    pub(super) fn file_tables(&self, item: &str) -> FileTables {
        let (Some(i), Some(doc)) = (self.item(item), &self.project) else {
            return FileTables::default();
        };
        self.tables_for(doc, &i.key, i.job.as_ref())
    }

    /// Five of a cube's six faces have no row. Their table names can still be shared.
    pub(super) fn save_tables<'a>(&self, key: &'a str, doc: &ProjectDoc) -> RowTables<'a> {
        match self.row_tables(key) {
            RowTables::Key(_) => RowTables::Own(self.tables_for(doc, key, None)),
            own => own,
        }
    }

    fn tables_for(&self, doc: &ProjectDoc, item: &str, job: Option<&ResolvedJob>) -> FileTables {
        let name = match_name(item, job);
        let all = tables_of(doc, &name);
        let own: Vec<String> = all.iter().filter(|k| self.alone(k)).cloned().collect();
        let loose = self.packed_job(item).is_none().then(|| Loose {
            key: item.to_owned(),
            full: self.alone(item),
            stem: without_ext(item).is_some_and(|s| self.alone(s)),
        });
        let new = || match &loose {
            Some(l) => l.new_names().into_iter().next(),
            None => {
                let names = [item, &*name].map(String::from);
                names.into_iter().find(|k| self.alone(k))
            }
        };
        let write = writable(doc, own.iter()).cloned().or_else(new);
        FileTables {
            all,
            own,
            write,
            loose,
        }
    }

    /// A deferred switch may itself have lost the name, leaving no packed item in this set (VD1).
    pub(super) fn disputed_rfaos(&self, set: &str) -> bool {
        self.producers
            .get(set)
            .into_iter()
            .flatten()
            .filter_map(|p| without_ext(p.virtual_key.as_deref()?))
            .any(|name| name.ends_with("_rfaos") && self.disputed_pack(name))
    }

    pub(super) fn disputed_pack(&self, name: &str) -> bool {
        self.pack_claim(&name.to_lowercase()) == Some(PackClaim::Disputed)
    }

    pub(super) fn reserved_pack(&self, bare: &str) -> bool {
        matches!(
            self.pack_claim(bare),
            Some(PackClaim::Refused | PackClaim::Disputed)
        )
    }

    // Count recipe claims separately from the inputs a loose table matches.
    fn pack_claim(&self, bare: &str) -> Option<PackClaim> {
        let mut cache = self.own_cache.borrow_mut();
        cache.sync(
            self.items_rev(),
            self.project.as_ref().map_or(0, ProjectDoc::rev),
        );
        cache
            .claims
            .get_or_init(|| {
                let mut claims = HashMap::new();
                for p in self.producers.values().flatten() {
                    let Some(name) = p.virtual_key.as_deref() else {
                        continue;
                    };
                    let stem = without_ext(name).unwrap_or(name).to_lowercase();
                    claims
                        .entry(stem)
                        .and_modify(|c| *c = PackClaim::Disputed)
                        .or_insert(if p.packed() {
                            PackClaim::Packed
                        } else {
                            PackClaim::Refused
                        });
                }
                claims
            })
            .get(bare)
            .copied()
    }

    /// Whether the table name `k` names no second texture of the landed plan.
    pub(super) fn alone(&self, k: &str) -> bool {
        !matches!(self.input_match(k), Some(InputMatch::Multiple))
    }

    /// The tables of the packed output `key`, planned or not, found by its name alone: its first source, whose extension
    /// the engine puts behind the name, is known only once it is planned (Note PU11). So a table counts without an
    /// extension or with that of any image, and an edit writes the one without, which the engine applies for each.
    /// Only a read by name without a landed item may omit the owner.
    pub(super) fn packed_tables(&self, item: Option<&str>, key: &str) -> RowTables<'static> {
        let Some(doc) = &self.project else {
            return RowTables::Own(FileTables::default());
        };
        let bare = key.to_lowercase();
        let mut all = doc.spellings(&bare);
        for ext in engine::discover::IMAGE_EXTS {
            all.extend(doc.spellings(&format!("{bare}.{ext}")));
        }
        all.sort();
        if self.reserved_pack(&bare) {
            return RowTables::Own(FileTables {
                all,
                ..Default::default()
            });
        }
        // A lone producer of the proposed name can belong to another set (PY7).
        let alone = |k: &String| match self.input_match(k) {
            None => true,
            Some(InputMatch::Packed) if item.is_none() => true,
            Some(InputMatch::Packed) => item
                .and_then(|key| self.item(key))
                .and_then(|i| self.producers.get(i.set_key.as_ref()?))
                .into_iter()
                .flatten()
                .filter_map(|p| p.virtual_key.as_deref())
                .any(|name| engine::overrides::path_key_matches(k, name)),
            _ => false,
        };
        let own: Vec<String> = all.iter().filter(|k| alone(k)).cloned().collect();
        let named = own.iter().filter(|k| k.to_lowercase() == bare);
        let there = writable(doc, named).cloned();
        let write = there.or_else(|| Some(key.to_string()).filter(alone));
        RowTables::Own(FileTables {
            all,
            own,
            write,
            loose: None,
        })
    }

    /// What the landed plan has under the table name `k`.
    fn input_match(&self, k: &str) -> Option<InputMatch> {
        let mut cache = self.own_cache.borrow_mut();
        cache.sync(self.items_rev(), self.project.as_ref()?.rev());
        let inputs = cache.inputs.get_or_init(|| input_matches(self));
        inputs.get(&k.to_lowercase()).copied()
    }

    /// Whether the table an edit of the loose texture `key`'s `field` goes to is another texture's too. The caller asks `why`
    /// where there is none.
    pub(super) fn goes_to_shared(&self, key: &str, field: &str) -> bool {
        let table = (self.project.as_ref()).and_then(|p| deciding(p, key, field, false).ok());
        table.is_some_and(|t| !self.alone(&t))
    }

    /// The job of the packed output `item`.
    pub(super) fn packed_job(&self, item: &str) -> Option<&ResolvedJob> {
        let job = self.item(item)?.job.as_ref();
        job.filter(|j| j.pack.is_some())
    }

    /// The one lookup of a texture's settings (Note PU11): where the rows of `item` read, write and reset.
    pub(crate) fn row_tables<'a>(&self, item: &'a str) -> RowTables<'a> {
        match self.item(item) {
            Some(_) => RowTables::Own(self.file_tables(item)),
            None => RowTables::Key(item.into()),
        }
    }

    /// `RowTables::acknowledge_off` of `item`, cheap enough for every frame (`row_owns`).
    pub(crate) fn ack_off(&self, item: &TextureItem) -> Option<&'static str> {
        let packed = item.kind == ItemKind::Packed;
        packed.then(|| self.row_owns(&item.key).ack_off)?
    }

    /// The table of `sdc.toml` where a hand edit of the field `f` of `item` decides it: another texture's too when that one
    /// has the last word (Note PX).
    pub(super) fn hand_table(&self, item: &str, f: &str) -> String {
        let table = self.project.as_ref().and_then(|doc| {
            let tables = self.row_tables(item);
            match tables.why(doc, f) {
                Some(Off::Shared(t)) => Some(t),
                _ => tables.table(doc, f),
            }
        });
        table.unwrap_or_else(|| item.to_string())
    }

    /// Why the row `field` of `item` takes no edit (`RowTables::why`), naming the entry in the way.
    pub(super) fn row_off(&self, item: &str, field: &str) -> Option<String> {
        let doc = self.project.as_ref()?;
        let why = self.row_tables(item).why(doc, field)?;
        Some(why.to_string())
    }

    /// Why a reset of the row `field` of `item` has nothing to clear: only a table that names another texture too sets it.
    pub(super) fn clear_off(&self, item: &str, field: &str) -> Option<String> {
        let doc = self.project.as_ref()?;
        let tables = self.row_tables(item);
        if tables.owns(doc, field) || tables.skipped(doc, field).is_some() {
            return None;
        }
        Some(tables.shared_sets(doc, field)?.to_string())
    }
}
