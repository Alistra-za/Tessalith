//! Which `[files]` table of `sdc.toml` each setting of a texture is read from, written to and reset in (Notes PA4, PU):
//! `AppModel::row_tables` answers for every row. A packed output, and the bake and size rows of any texture, use the
//! tables the engine applies; a loose texture's other rows use the one table its key finds.
// shortcut: that one table can match another texture too; upgrade by sending loose textures through `Own` as well.
use super::fields::{
    BAKE_LIMIT, BC1_WEIGHTING, BC3_SEARCH, CHANNEL_GUARD, GUARD_A_ALIAS, GUARD_FIELDS,
    VARIANCE_BAKE, WEIGHTING,
};
use super::items::{virtual_key, ItemKind, TextureItem};
use super::shared_alpha::{input_matches, InputMatch};
use super::{AppModel, RowOwn};
use crate::project::ProjectDoc;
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

/// The two rows of the variance bake (Note PU).
pub(super) fn is_bake(field: &str) -> bool {
    matches!(field, VARIANCE_BAKE | BAKE_LIMIT)
}

/// Whether the row `field` of a texture whose job is `job` uses the tables the engine applies (`RowTables::Own`).
pub(crate) fn uses_applied(job: Option<&ResolvedJob>, field: &str) -> bool {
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
    format!("\"{place}\" in sdc.toml has a value that can't be used. Fix or remove it there, then click Reload.")
}

/// Note PV, the one rule for automatic writes: whether `key`'s entry, or one of a six-file cube's, holds text that can't be
/// used. Such an entry is left alone, asked before anything is listed or noted.
pub(super) fn spared(m: &AppModel) -> impl Fn(&str) -> bool + '_ {
    let faces = std::cell::LazyCell::new(|| {
        let cubes = m.cube_face_keys().into_iter();
        cubes.collect::<HashMap<String, Vec<String>>>()
    });
    move |key| {
        let Some(doc) = m.project.as_ref().filter(|d| d.has_skipped(&["files"])) else {
            return false;
        };
        let own = match m.row_tables(key, "format") {
            RowTables::Key(k) => doc.entry_has_skipped(&k),
            RowTables::Own(t) => {
                let mut all = t.own.iter().chain(&t.write);
                all.any(|t| doc.has_skipped(&["files", t]))
            }
        };
        own || (faces.get(key)).is_some_and(|f| f.iter().any(|f| doc.entry_has_skipped(f)))
    }
}

/// The name the tables of texture `item`, whose job is `job`, match. A packed output's key has no extension and matches by
/// its virtual file name, so a dot in the key is part of the name.
fn match_name<'a>(item: &'a str, job: Option<&ResolvedJob>) -> Cow<'a, str> {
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

/// `f` in the table spelled exactly `table`; a plain `file_value` would look on in another table where that one is gone.
fn exact(doc: &ProjectDoc, table: &str, f: &str) -> Option<Value> {
    doc.has_file_key(table)
        .then(|| doc.file_value(table, f))
        .flatten()
}

/// The guard's A is one setting under two names, which the engine joins in each table before the tables are merged, so a
/// later table decides it under either.
fn last_value<'t>(
    doc: &ProjectDoc,
    tables: impl DoubleEndedIterator<Item = &'t String>,
    f: &str,
) -> Option<Value> {
    const A: [&str; 2] = [GUARD_FIELDS[3].0, GUARD_A_ALIAS];
    let one = [f];
    let names: &[&str] = if A.contains(&f) { &A } else { &one };
    let held = |t: &'t String| names.iter().find_map(|f| exact(doc, t, f));
    tables.rev().find_map(held)
}

/// The value texture `item` gets for the field `f` from the tables the engine applies.
pub(super) fn table_value(
    doc: &ProjectDoc,
    job: Option<&ResolvedJob>,
    item: &str,
    f: &str,
) -> Option<Value> {
    last_value(doc, tables_of(doc, &match_name(item, job)).iter(), f)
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

/// Clears `fields` from the tables spelled exactly `own`.
pub(super) fn clear_own(doc: &mut ProjectDoc, own: &[String], fields: &[&str]) {
    for t in own {
        for f in fields {
            if let Some(v) = exact(doc, t, f) {
                doc.clear_exact_file_value(t, f, &v);
            }
        }
    }
}

/// `AppModel::row_owns` by item at one items and `sdc.toml` revision, and `input_matches` and the packing sources at that
/// items revision.
#[derive(Default)]
pub(super) struct OwnCache {
    rev: (u64, u64),
    pub rows: HashMap<String, RowOwn>,
    inputs: std::cell::OnceCell<HashMap<String, InputMatch>>,
    /// The items `pack_fills` reads as sources of each set, by set key (indices into `AppModel::items`).
    pub sources: std::cell::OnceCell<HashMap<String, Vec<usize>>>,
}

impl OwnCache {
    pub fn sync(&mut self, items: u64, doc: u64) {
        if self.rev.0 != items {
            *self = Self::default();
        } else if self.rev.1 != doc {
            self.rows.clear();
        }
        self.rev = (items, doc);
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
}

impl FileTables {
    /// The table to write, or `no_name` where there is none, or `shared` where a later shared table `beats` the edit.
    pub(super) fn write(
        &self,
        beats: impl Fn(&str) -> bool,
        no_name: &'static str,
        shared: &'static str,
    ) -> Result<&String, &'static str> {
        let w = self.write.as_ref().ok_or(no_name)?;
        let mut later = (self.all.iter()).filter(|k| *k > w && !self.own.contains(k));
        if later.any(|k| beats(k)) {
            return Err(shared);
        }
        Ok(w)
    }
}

/// Where the rows of one texture read, write and reset, as the document stood when it was asked for.
pub(crate) enum RowTables<'a> {
    /// The one table `ProjectDoc::file_value` finds by the key: a loose texture, or one with no job yet.
    Key(Cow<'a, str>),
    Own(FileTables),
}

impl RowTables<'_> {
    /// Why the row `field` takes no edit: there is no table of the texture's own, or a shared one would still decide.
    pub(crate) fn off(&self, doc: &ProjectDoc, field: &str) -> Option<&'static str> {
        let fields = row_fields(&field);
        let table = match self {
            RowTables::Key(k) => doc.file_table_key(k).unwrap_or_else(|| k.to_string()),
            RowTables::Own(t) => {
                let beats = |k: &str| fields.iter().any(|f| exact(doc, k, f).is_some());
                match t.write(beats, NO_NAME, SHARED) {
                    Ok(w) => w.clone(),
                    Err(why) => return Some(why),
                }
            }
        };
        fields.iter().find_map(|f| blocked(doc, &table, f))
    }

    /// Note PV: the place of text of the field `f` that can't be used, in the texture's own tables.
    pub(super) fn skipped(&self, doc: &ProjectDoc, f: &str) -> Option<String> {
        let at = |t: &str| doc.skipped_at(&place(t, f));
        match self {
            RowTables::Key(k) => at(&doc.file_table_key(k).unwrap_or_else(|| k.to_string())),
            RowTables::Own(t) => t.own.iter().chain(&t.write).find_map(|t| at(t)),
        }
    }

    /// Whether every name of the texture is another's too, so no edit has a table to write.
    pub(super) fn unnamed(&self) -> bool {
        matches!(self, RowTables::Own(FileTables { write: None, .. }))
    }

    /// The value the engine takes for the field `f` from these tables.
    pub(super) fn value(&self, doc: &ProjectDoc, f: &str) -> Option<Value> {
        match self {
            RowTables::Key(k) => doc.effective_value(k, f),
            RowTables::Own(t) => last_value(doc, t.all.iter(), f),
        }
    }

    /// The value of the field `f` a reset takes away.
    pub(super) fn own_value(&self, doc: &ProjectDoc, f: &str) -> Option<Value> {
        match self {
            RowTables::Key(k) => doc.file_value(k, f),
            RowTables::Own(t) => last_value(doc, t.own.iter(), f),
        }
    }

    /// Whether a value of `f` that a reset takes away passes `test`, one that another table's hides included.
    pub(super) fn any_own(
        &self,
        doc: &ProjectDoc,
        f: &str,
        test: impl Fn(Option<Value>) -> bool,
    ) -> bool {
        match self {
            RowTables::Key(k) => test(doc.file_value(k, f)),
            RowTables::Own(t) => t.own.iter().any(|k| test(exact(doc, k, f))),
        }
    }

    /// Whether a table shared with another texture sets `f`, which no reset takes away.
    pub(super) fn shared_sets(&self, doc: &ProjectDoc, f: &str) -> Option<&'static str> {
        let RowTables::Own(t) = self else { return None };
        let mut shared = t.all.iter().filter(|k| !t.own.contains(k));
        shared.any(|k| exact(doc, k, f).is_some()).then_some(SHARED)
    }

    /// Whether the row `field`'s reset has something to clear.
    pub(crate) fn owns(&self, doc: &ProjectDoc, field: &str) -> bool {
        let mut fields = row_fields(&field).iter();
        fields.any(|f| self.own_value(doc, f).is_some())
    }

    /// Writes the user's own pick of the field `f`, over whatever text is there. The caller has asked `off`.
    pub(super) fn set(&self, doc: &mut ProjectDoc, f: &str, v: &Value) {
        match self {
            RowTables::Key(k) => doc.pick_file_value(k, f, v),
            RowTables::Own(t) => {
                if let Some(w) = &t.write {
                    doc.pick_exact_file_value(w, f, v);
                }
            }
        }
    }

    /// `set` along with another edit: text there that can't be used stays (Note PV).
    pub(super) fn set_beside(&self, doc: &mut ProjectDoc, f: &str, v: &Value) {
        match self {
            RowTables::Key(k) => doc.set_file_value(k, f, v),
            RowTables::Own(t) => {
                if let Some(w) = &t.write {
                    doc.set_exact_file_value(w, f, v);
                }
            }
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
            if (write.as_ref()).is_some_and(|w| exact(doc, w, f).as_ref() == Some(v)) {
                return;
            }
        }
        self.set(doc, f, v);
    }

    /// Clears `fields` along with another edit: text there that can't be used stays (Note PV).
    pub(super) fn clear(&self, doc: &mut ProjectDoc, fields: &[&str]) {
        match self {
            RowTables::Key(k) => fields.iter().for_each(|f| doc.clear_file_value(k, f)),
            RowTables::Own(t) => clear_own(doc, &t.own, fields),
        }
    }

    /// The user's own reset of the row `field`, whose text goes whatever it is, all but `keep`'s.
    pub(super) fn reset(&self, doc: &mut ProjectDoc, field: &str, keep: &[&str]) {
        for f in row_fields(&field).iter().filter(|f| !keep.contains(f)) {
            if paired(field, f) {
                self.clear(doc, &[f]);
                continue;
            }
            match self {
                RowTables::Key(k) => doc.reset_file_value(k, f),
                RowTables::Own(t) => t.own.iter().for_each(|t| doc.clear_field_in(t, f)),
            }
        }
    }

    /// Adds `code` to the acknowledged ones of the table an edit writes. The engine allows what any matching table lists,
    /// so no other table is read or can beat it.
    pub(super) fn acknowledge(&self, doc: &mut ProjectDoc, code: Code) {
        let table = match self {
            RowTables::Key(k) => k.as_ref(),
            RowTables::Own(FileTables { write: Some(w), .. }) => {
                if !doc.has_file_key(w) {
                    return doc.set_exact_file_value(w, "allow", &json!([code.as_str()]));
                }
                w
            }
            RowTables::Own(_) => return,
        };
        let mut codes = doc.allow(table);
        codes.insert(code);
        doc.set_allow(table, &codes);
    }

    /// Whether an acknowledgement has no table to go to, and why.
    pub(crate) fn acknowledge_off(&self, doc: &ProjectDoc) -> Option<&'static str> {
        let (off, table) = match self {
            RowTables::Own(FileTables { write: None, .. }) => return Some(NO_NAME),
            RowTables::Own(FileTables { write: Some(w), .. }) => {
                if !doc.has_file_key(w) {
                    return blocked(doc, w, "allow");
                }
                (blocked(doc, w, "allow"), w.as_str())
            }
            RowTables::Key(k) => (self.off(doc, "allow"), k.as_ref()),
        };
        off.or_else(|| doc.allow_is_no_list(table).then_some(BLOCKED))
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
        match self {
            RowTables::Key(k) => doc.reset_file_entry(k, keep),
            RowTables::Own(t) => {
                for k in &t.own {
                    if doc.has_file_key(k) {
                        doc.reset_file_entry(k, keep);
                    }
                }
            }
        }
    }

    /// Everything the texture's tables hold, to tell whether an edit changed any of it.
    pub(super) fn fields(&self, doc: &ProjectDoc) -> Vec<BTreeMap<String, Value>> {
        match self {
            RowTables::Key(k) => vec![doc.entry_fields(k)],
            RowTables::Own(t) => t.all.iter().map(|k| doc.entry_fields(k)).collect(),
        }
    }
}

impl AppModel {
    pub(super) fn file_tables(&self, item: &str) -> FileTables {
        let (Some(i), Some(doc)) = (self.item(item), &self.project) else {
            return FileTables::default();
        };
        let name = match_name(&i.key, i.job.as_ref());
        let all = tables_of(doc, &name);
        let alone = |k: &String| !matches!(self.input_match(k), Some(InputMatch::Multiple));
        let own: Vec<String> = all.iter().filter(|k| alone(k)).cloned().collect();
        let new = || [&i.key, &*name].map(String::from).into_iter().find(alone);
        let write = own.last().cloned().or_else(new);
        FileTables { all, own, write }
    }

    /// The tables of the packed output `key`, planned or not, found by its name alone: its first source, whose extension
    /// the engine puts behind the name, is known only once it is planned (Note PU11). So a table counts without an
    /// extension or with that of any image, and an edit writes the one without, which the engine applies for each.
    // shortcut: a first source in another folder (a shared helper) also moves the name to that folder; upgrade if a set
    // that shares its maps loses a fill in a recipe switch.
    pub(super) fn packed_tables(&self, key: &str) -> RowTables<'static> {
        let Some(doc) = &self.project else {
            return RowTables::Own(FileTables::default());
        };
        let bare = key.to_lowercase();
        let mut all = doc.spellings(&bare);
        for ext in engine::discover::IMAGE_EXTS {
            all.extend(doc.spellings(&format!("{bare}.{ext}")));
        }
        all.sort();
        let alone = |k: &String| matches!(self.input_match(k), None | Some(InputMatch::Packed));
        let own: Vec<String> = all.iter().filter(|k| alone(k)).cloned().collect();
        let there = own.iter().rfind(|k| k.to_lowercase() == bare).cloned();
        let write = there.or_else(|| Some(key.to_string()).filter(alone));
        RowTables::Own(FileTables { all, own, write })
    }

    /// What the landed plan has under the table name `k`.
    fn input_match(&self, k: &str) -> Option<InputMatch> {
        let mut cache = self.own_cache.borrow_mut();
        cache.sync(self.items_rev(), self.project.as_ref()?.rev());
        let inputs = cache
            .inputs
            .get_or_init(|| input_matches(self, &self.cube_face_keys()));
        inputs.get(&k.to_lowercase()).copied()
    }

    /// The job of the packed output `item`.
    pub(super) fn packed_job(&self, item: &str) -> Option<&ResolvedJob> {
        let job = self.item(item)?.job.as_ref();
        job.filter(|j| j.pack.is_some())
    }

    /// The one lookup of a texture's settings (Note PU11): where the row `field` of `item` reads, writes and resets.
    pub(crate) fn row_tables<'a>(&self, item: &'a str, field: &str) -> RowTables<'a> {
        if uses_applied(self.packed_job(item), field) {
            RowTables::Own(self.file_tables(item))
        } else {
            RowTables::Key(item.into())
        }
    }

    /// `RowTables::acknowledge_off` of `item`, cheap enough for every frame (`row_owns`).
    pub(crate) fn ack_off(&self, item: &TextureItem) -> Option<&'static str> {
        let packed = item.kind == ItemKind::Packed;
        packed.then(|| self.row_owns(&item.key).ack_off)?
    }

    /// Why the row `field` of `item` takes no edit (`RowTables::off`).
    pub(super) fn row_off(&self, item: &str, field: &str) -> Option<&'static str> {
        let doc = self.project.as_ref()?;
        self.row_tables(item, field).off(doc, field)
    }
}
