//! Note FI3: re-encoding a DDS input from the texture or bulk panel. Each edit writes the S6 `reencode` selector
//! of the files' own `[files]` entries in `sdc.toml` as one undo step, then plans again.
use super::file_tables::{clear_own, deciding, Off, RowTables};
use super::items::TextureItem;
use super::AppModel;
use crate::project::ProjectDoc;
use engine::overrides::REENCODE_FIELD;
use serde_json::json;
use std::collections::HashMap;

#[cfg(feature = "test-hooks")]
thread_local! {
    static SPLITS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static BLOCKER_VISITS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Where Stop has to write false for the DDS `k`: nowhere, unless an entry that isn't its own turns the re-encoding on.
fn stop_table(p: &ProjectDoc, k: &str, tables: &RowTables<'_>) -> Result<Option<String>, Off> {
    let own = tables.own(p);
    let mut others = p.matching_file_keys(k);
    others.retain(|t| !own.contains(t));
    others.sort_unstable();
    if p.last_value(others.iter(), REENCODE_FIELD) != Some(json!(true)) {
        return Ok(None);
    }
    match tables {
        RowTables::Key(_) => deciding(p, k, REENCODE_FIELD, true),
        RowTables::Own(_) => tables.decide(p, REENCODE_FIELD).ok_or(Off::NoName)?,
    }
    .map(Some)
}

/// Turns the re-encoding of the DDS `k` on or off in the entry that decides it. The caller has asked `why` or `stop_table`.
fn switch_reencode(p: &mut ProjectDoc, k: &str, tables: &RowTables<'_>, on: bool) {
    if on {
        if !is_on(p, k) {
            tables.set(p, REENCODE_FIELD, &json!(true));
        }
        return;
    }
    let Ok(table) = stop_table(p, k, tables) else {
        return;
    };
    let mut own = tables.own(p).into_owned();
    own.retain(|t| {
        Some(t) != table.as_ref() && p.exact_value(t, REENCODE_FIELD) == Some(json!(true))
    });
    clear_own(p, &own, &[REENCODE_FIELD]);
    if let Some(t) = table {
        p.pick_exact_file_value(&t, REENCODE_FIELD, &json!(false));
    }
}

fn is_on(p: &ProjectDoc, k: &str) -> bool {
    p.effective_value(k, REENCODE_FIELD) == Some(json!(true))
}

impl AppModel {
    /// Items `reencode_blocker` has looked at on this thread (tests: a settled frame reads the cached answer).
    #[cfg(feature = "test-hooks")]
    pub fn reencode_blocker_visits(&self) -> u64 {
        BLOCKER_VISITS.get()
    }

    /// `reencode_split` calls on this thread (tests: the bulk panel splits once per view, not once per frame).
    #[cfg(feature = "test-hooks")]
    pub fn reencode_splits(&self) -> u32 {
        SPLITS.get()
    }

    /// `on` writes `reencode = true`; off clears it, and writes false only over another entry that turns it on. One undo
    /// step; refused (no step, the reason on the status line) while `sdc.toml` is read-only.
    pub fn set_reencode(&mut self, keys: &[String], on: bool) {
        if let Some(why) = self.toml_read_only_reason() {
            self.status_line = why;
            return;
        }
        let Some(p) = self.project.as_ref().filter(|p| !p.read_only()) else {
            return;
        };
        let mut blocked = None;
        let mut edits = Vec::new();
        for k in keys {
            let tables = self.row_tables(k, REENCODE_FIELD);
            let why = if on {
                tables.why(p, REENCODE_FIELD)
            } else {
                stop_table(p, k, &tables).err()
            };
            if let Some(why) = why {
                blocked.get_or_insert((k, why.to_string()));
            } else {
                edits.push((k, tables));
            }
        }
        if let Some((k, why)) = blocked {
            self.refuse(k, REENCODE_FIELD, &why);
            if edits.is_empty() {
                return;
            }
        }
        let n = edits.len();
        let s = if n == 1 { "" } else { "s" };
        let label = if on {
            format!("Re-encode {n} DDS file{s}")
        } else {
            format!("Stop re-encoding {n} DDS file{s}")
        };
        // The settled plan's FC1 recording (the new jobs' sub-types) joins this step, as a Format reset's follow
        // does: one Undo takes back the re-encode and what it caused.
        let merge = format!("reencode-{}", self.history.pushes);
        let pushes = self.history.pushes;
        self.edit_docs(&label, Some(merge.clone()), true, |p, _| {
            for (k, tables) in edits {
                switch_reencode(p, k, &tables, on);
            }
        });
        self.reencode_follow = (on && self.history.pushes != pushes).then_some(merge);
    }

    /// Whether `sdc.toml` sets `reencode = true` for `key`.
    pub fn reencode_on(&self, key: &str) -> bool {
        self.project.as_ref().is_some_and(|p| is_on(p, key))
    }

    /// Why DDS `key` cannot be re-encoded: another input the plan keeps already writes its output, so both would be
    /// IN-DUPLICATE (Blocking). Kept inputs are the ones with a job: GEN-REPLACED and IN-DUPLICATE inputs have none.
    /// `job_key` is the case-folded output path, as the engine's duplicate check compares outputs.
    pub fn reencode_blocker(&self, key: &str) -> Option<String> {
        // One item per frame: a linear scan, not the writers map `reencode_split` builds for many.
        let me = self.item(key)?;
        self.items
            .iter()
            .find(|i| {
                #[cfg(feature = "test-hooks")]
                BLOCKER_VISITS.set(BLOCKER_VISITS.get() + 1);
                i.job.is_some()
                    && !i.job_key.is_empty()
                    && i.job_key == me.job_key
                    && i.key != me.key
            })
            .map(|i| format!("{} already writes this file", i.name))
    }

    /// The bulk panel's split of `keys`: the skipped DDS files it can re-encode, the names of those another file writes,
    /// and those whose entry takes no edit, each with its reason. Of two with one output the first is taken: both would
    /// be IN-DUPLICATE.
    pub fn reencode_split(&self, keys: &[String]) -> (Vec<String>, Vec<String>, Vec<String>) {
        #[cfg(feature = "test-hooks")]
        SPLITS.set(SPLITS.get() + 1);
        let mut writers = self.writers();
        let (mut ok, mut blocked, mut refused) = (vec![], vec![], vec![]);
        for i in keys.iter().filter_map(|k| self.item(k)) {
            if !i.kept_dds() {
                continue;
            }
            if let Some(why) = self.row_off(&i.key, REENCODE_FIELD) {
                refused.push(format!("{}: {why}", i.name));
                continue;
            }
            match blocker(&writers, i) {
                Some(_) => blocked.push(i.name.clone()),
                None => {
                    if !i.job_key.is_empty() {
                        writers.insert(&i.job_key, (&i.key, &i.name));
                    }
                    ok.push(i.key.clone());
                }
            }
        }
        (ok, blocked, refused)
    }

    /// Output key → (item key, name) of every input with a job.
    fn writers(&self) -> HashMap<&str, (&str, &str)> {
        self.items
            .iter()
            .filter(|i| i.job.is_some() && !i.job_key.is_empty())
            .map(|i| (i.job_key.as_str(), (i.key.as_str(), i.name.as_str())))
            .collect()
    }
}

fn blocker(writers: &HashMap<&str, (&str, &str)>, me: &TextureItem) -> Option<String> {
    writers
        .get(me.job_key.as_str())
        .filter(|(k, _)| *k != me.key)
        .map(|(_, name)| format!("{name} already writes this file"))
}
