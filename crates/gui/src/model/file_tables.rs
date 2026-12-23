//! Which `[files]` tables of `sdc.toml` are one texture's own (Notes PA4, PU): what the size and the variance bake rows
//! read, write and reset. The other rows still resolve one table by the item key alone (`ProjectDoc::set_file_value`).
use super::fields::{BAKE_LIMIT, VARIANCE_BAKE};
use super::items::virtual_key;
use super::shared_alpha::{input_matches, InputMatch};
use super::{AppModel, RowOwn};
use crate::project::ProjectDoc;
use engine::policy::ResolvedJob;
use serde_json::Value;
use std::collections::HashMap;

/// Why a bake edit is off where a shared table would still decide the field after it.
const BAKE_SHARED: &str = "A [files] table in sdc.toml that also matches another texture decides this setting. Change it there.";
/// Why a bake edit is off where every name of the texture is another's too.
const BAKE_NO_NAME: &str = "sdc.toml has no name for this texture alone, so a setting made here would change another texture too.";

/// The two rows of the variance bake (Note PU).
pub(super) fn is_bake(field: &str) -> bool {
    matches!(field, VARIANCE_BAKE | BAKE_LIMIT)
}

/// The tables that match texture `item`, whose job is `job`, in the order the engine applies them: the last one decides.
/// A packed output's key has no extension and matches by its virtual file name, so a dot in the key is part of the name.
fn tables_of(doc: &ProjectDoc, item: &str, job: Option<&ResolvedJob>) -> Vec<String> {
    let packed = job.filter(|j| j.pack.is_some());
    let mut all = match packed {
        Some(j) => doc.matching_file_keys(&virtual_key(item, j)),
        None => doc.matching_file_keys(item),
    };
    all.sort();
    all
}

/// The value texture `item` gets for the bake field `f` from `[files]`.
pub(super) fn bake_value(
    doc: &ProjectDoc,
    job: Option<&ResolvedJob>,
    item: &str,
    f: &str,
) -> Option<Value> {
    let all = tables_of(doc, item, job);
    all.iter().rev().find_map(|t| doc.file_value(t, f))
}

/// Clears `fields` from the tables spelled exactly `own`.
pub(super) fn clear_own(doc: &mut ProjectDoc, own: &[String], fields: &[&str]) {
    for t in own {
        for f in fields {
            // Asked by its exact name: a table the first clear emptied is gone, and a lookup would find another's.
            let held = doc.has_file_key(t).then(|| doc.file_value(t, f)).flatten();
            if let Some(v) = held {
                doc.clear_exact_file_value(t, f, &v);
            }
        }
    }
}

/// `AppModel::row_owns` by item at one items and `sdc.toml` revision, and `input_matches` at that items revision.
#[derive(Default)]
pub(super) struct OwnCache {
    rev: (u64, u64),
    pub rows: HashMap<String, RowOwn>,
    inputs: std::cell::OnceCell<HashMap<String, InputMatch>>,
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
pub(super) struct FileTables {
    all: Vec<String>,
    /// Those that match this texture alone.
    pub own: Vec<String>,
    /// The one an edit writes, in its exact spelling: the last that is the texture's own, else a new one.
    write: Option<String>,
}

impl FileTables {
    /// The table to write, or `no_name` where there is none, or `shared` where a later table `beats` the edit.
    pub fn write(
        &self,
        beats: impl Fn(&str) -> bool,
        no_name: &'static str,
        shared: &'static str,
    ) -> Result<String, &'static str> {
        let w = self.write.as_ref().ok_or(no_name)?;
        if self.all.iter().any(|k| k > w && beats(k)) {
            return Err(shared);
        }
        Ok(w.clone())
    }
}

impl AppModel {
    pub(super) fn file_tables(&self, item: &str) -> FileTables {
        let (Some(doc), Some(i)) = (&self.project, self.item(item)) else {
            return FileTables::default();
        };
        let job = i.job.as_ref();
        let mut cache = self.own_cache.borrow_mut();
        cache.sync(self.items_rev(), doc.rev());
        let inputs = cache
            .inputs
            .get_or_init(|| input_matches(self, &self.cube_face_keys()));
        let alone = |k: &String| {
            matches!(
                inputs.get(&k.to_lowercase()),
                Some(InputMatch::Full(_) | InputMatch::Stem)
            )
        };
        let all = tables_of(doc, item, job);
        let own: Vec<String> = all.iter().filter(|k| alone(k)).cloned().collect();
        let write = own.last().cloned().or_else(|| {
            let full = job
                .filter(|j| j.pack.is_some())
                .map(|j| virtual_key(item, j));
            [Some(i.key.clone()), full]
                .into_iter()
                .flatten()
                .find(alone)
        });
        FileTables { all, own, write }
    }

    /// Whether a table of texture `item`'s own sets the bake field `f`, so the row's reset has something to clear.
    pub(crate) fn owns_bake(&self, item: &str, f: &str) -> bool {
        let own = self.file_tables(item).own;
        (self.project.as_ref()).is_some_and(|p| own.iter().any(|t| p.file_value(t, f).is_some()))
    }

    /// The table a bake edit of texture `item` writes, or why there is none.
    pub(crate) fn bake_table(&self, item: &str, f: &str) -> Result<String, &'static str> {
        let beats = |t: &str| (self.project.as_ref()).is_some_and(|p| p.file_value(t, f).is_some());
        self.file_tables(item)
            .write(beats, BAKE_NO_NAME, BAKE_SHARED)
    }
}
