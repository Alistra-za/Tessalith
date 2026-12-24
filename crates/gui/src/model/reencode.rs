//! Note FI3: re-encoding a DDS input from the texture or bulk panel. Each edit writes the S6 `reencode` selector
//! of the files' own `[files]` entries in `sdc.toml` as one undo step, then plans again.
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

/// Turns the re-encoding of the DDS `k` on or off in the entry that decides it, if one of its own can.
fn switch_reencode(p: &mut ProjectDoc, k: &str, on: bool) {
    let full = k.to_lowercase();
    let own = |t: &String| t.to_lowercase() == full;
    if !on {
        p.clear_file_value(k, REENCODE_FIELD);
        for t in p.matching_file_keys(k).iter().filter(|t| own(t)) {
            if let Some(v) = p.exact_value(t, REENCODE_FIELD) {
                p.clear_exact_file_value(t, REENCODE_FIELD, &v);
            }
        }
    }
    if (p.effective_value(k, REENCODE_FIELD) == Some(json!(true))) == on {
        return;
    }
    // Another entry that names the file, one without its extension, decides it too, and can be another file's as well. The
    // engine takes the last in key order, which the lower-case name is.
    let mut tables = p.matching_file_keys(k);
    tables.sort_unstable();
    let last = (tables.iter()).rfind(|t| p.exact_value(t, REENCODE_FIELD).is_some());
    let found = p.file_table_key(k).filter(|t| on || own(t));
    let found = found.unwrap_or_else(|| k.to_owned());
    let wins = last.is_none_or(|l| *l <= found);
    let at = if wins { found } else { full };
    if on {
        p.pick_exact_file_value(&at, REENCODE_FIELD, &json!(true));
    } else {
        p.set_exact_file_value(&at, REENCODE_FIELD, &json!(false));
    }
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
        let off = |k: &String| on.then(|| self.row_off(k, REENCODE_FIELD)).flatten();
        let blocked = keys.iter().find_map(|k| Some((k, off(k)?)));
        let keys: Vec<String> = keys.iter().filter(|k| off(k).is_none()).cloned().collect();
        if let Some((k, why)) = blocked {
            self.refuse(k, REENCODE_FIELD, why);
            if keys.is_empty() {
                return;
            }
        }
        let n = keys.len();
        let s = if n == 1 { "" } else { "s" };
        let label = if on {
            format!("Re-encode {n} DDS file{s}")
        } else {
            format!("Stop re-encoding {n} DDS file{s}")
        };
        if self.project.as_ref().is_none_or(|p| p.read_only()) {
            return;
        }
        // The settled plan's FC1 recording (the new jobs' sub-types) joins this step, as a Format reset's follow
        // does: one Undo takes back the re-encode and what it caused.
        let merge = format!("reencode-{}", self.history.pushes);
        let pushes = self.history.pushes;
        self.edit_docs(&label, Some(merge.clone()), true, |p, _| {
            keys.iter().for_each(|k| switch_reencode(p, k, on))
        });
        let not_done = keys.iter().find(|k| self.reencode_on(k) != on).cloned();
        if let Some(k) = not_done {
            self.refuse(&k, REENCODE_FIELD, super::file_tables::BLOCKED);
        }
        self.reencode_follow = (on && self.history.pushes != pushes).then_some(merge);
    }

    /// Whether `sdc.toml` sets `reencode = true` for `key`.
    pub fn reencode_on(&self, key: &str) -> bool {
        self.project
            .as_ref()
            .and_then(|p| p.effective_value(key, REENCODE_FIELD))
            .is_some_and(|v| v == json!(true))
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

    /// The bulk panel's split of `keys`: the skipped DDS files it can re-encode, and the names of the blocked ones.
    pub fn reencode_split(&self, keys: &[String]) -> (Vec<String>, Vec<String>) {
        #[cfg(feature = "test-hooks")]
        SPLITS.set(SPLITS.get() + 1);
        let writers = self.writers();
        let (mut ok, mut blocked) = (vec![], vec![]);
        for i in keys.iter().filter_map(|k| self.item(k)) {
            if !i.kept_dds() {
                continue;
            }
            match blocker(&writers, i) {
                Some(_) => blocked.push(i.name.clone()),
                None => ok.push(i.key.clone()),
            }
        }
        (ok, blocked)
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
