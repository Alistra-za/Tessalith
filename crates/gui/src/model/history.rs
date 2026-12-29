//! Undo and redo over every edit (M3b spec §7.2, DECISIONS P9): a command keeps the text of `sdc.toml` and
//! `sdc-project.toml` before and after. Opening another folder clears it; Export and Save are not steps.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

#[derive(Debug, Clone, Default, Eq)]
pub struct Snapshot {
    pub sdc_toml: String,
    pub project: String,
    /// The places of `sdc_toml` that can't be used: a replayed automatic write leaves their entries alone (Note PV).
    pub skipped: crate::project::SkipPaths,
}

impl PartialEq for Snapshot {
    /// By the texts: they say what `skipped` is.
    fn eq(&self, o: &Self) -> bool {
        (&self.sdc_toml, &self.project) == (&o.sdc_toml, &o.project)
    }
}

/// A file a command created (Duplicate source, spec §3.4): its path, its source, and its SHA-256 when created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedFile {
    pub path: PathBuf,
    pub source: PathBuf,
    pub sha256: String,
    /// The texture's `[files]` key.
    pub key: String,
    /// While the step is undone: what its Redo records in the baseline again (Note RH3).
    pub auto: crate::project::Forgotten,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub label: String,
    pub before: Snapshot,
    pub after: Snapshot,
    /// Consecutive commands with the same `Some` key are one step (a slider drag, typing in one field).
    pub merge: Option<String>,
    pub created_file: Option<CreatedFile>,
    /// Undo and Redo of this command claim a type or alpha write, even across a Save.
    pub type_alpha: bool,
    /// Automatic listing removals unique to the before or after snapshot, respectively.
    pub normal_prunes: [BTreeMap<String, String>; 2],
    /// Note NF4: the follow-ups this step queued for its settled plan, Redo can queue pins and Format resets again.
    pub follow: Vec<Follow>,
    /// Note NS12: what the round of an Encoding follows type step of its own judged; its Undo holds the fix
    /// off for exactly these. Empty for every other step.
    pub auto_fixed: Vec<super::encoding_follow::Judged>,
    /// Each set this step gave another visible id, with the id before and after: the selection and the Match menu go
    /// along, on Undo and Redo too.
    pub set_moves: Vec<(String, String)>,
    /// The automatic ids this step changed besides, whose settings stayed (before, after).
    pub set_left: Vec<(String, String)>,
    /// Follow markers released by this input rename. Undo must still be able to undo the earlier follow.
    pub released_normals: Vec<String>,
    /// `History::pushes` as this step's first push left it, which `History::push` writes: no other step has it, whatever
    /// place on the stack each has (Note RJ10).
    pub id: u64,
}

/// Note NF4: what a settled plan completes inside the step that queued it, once the profile shows what the
/// step's write left inherited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Follow {
    /// Only a settled plan can tell whether an inferred fuzz map changed the output.
    Recipe(Box<super::pack_fills::PendingRecipe>),
    /// A Format reset on texture `key`: its own `encoder.bc1_weights` goes when the inherited format is not BC1 or BC3.
    FormatReset { key: String },
    /// Note NC5 (P1): a project preset switch's note of every colour texture's landed (key, format, tag) at the click.
    /// The settled plan writes the pair into the `[files]` entry of a texture whose new format, chosen by the preset,
    /// its source cannot take (FMT-BC6H-SOURCE). `step` names the switch's step (its id from `follow_id`), so an Undo,
    /// which clears the merge keys, still finds the switch a queued pin belongs to (every switch step carries one).
    PresetPin {
        step: String,
        /// The preset the switch picked, so a reload can tell whether the switch is in the reloaded document (Note NW8).
        preset: Option<String>,
        pairs: Vec<(String, engine::config::Format, engine::config::ColorTag)>,
    },
}

/// Note PB9: the merge key of an edit that sets `key` to `v`. Numbers and text merge while they change; a true or false
/// is one click, so a step of its own (with no key on it, a reset after it cannot join it either).
pub(super) fn merge_key(v: Option<&serde_json::Value>, key: String) -> Option<String> {
    (!v.is_some_and(serde_json::Value::is_boolean)).then_some(key)
}

impl Follow {
    /// The keys of the textures the follow-up can write to.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        let (one, pairs) = match self {
            Follow::Recipe(r) => (Some(&r.key), &[][..]),
            Follow::FormatReset { key } => (Some(key), &[][..]),
            Follow::PresetPin { pairs, .. } => (None, &pairs[..]),
        };
        let all = one.into_iter().chain(pairs.iter().map(|(k, ..)| k));
        all.map(String::as_str)
    }
}

impl Command {
    /// Note NC5: the step id of the preset switch this step is (`Follow::PresetPin::step`), if it is one.
    pub fn switch_step(&self) -> Option<&str> {
        self.follow.iter().find_map(|f| match f {
            Follow::PresetPin { step, .. } => Some(step.as_str()),
            _ => None,
        })
    }

    fn record_prune(&mut self, side: usize, key: String, word: String) {
        let opposite = &mut self.normal_prunes[1 - side];
        if opposite.get(&key) == Some(&word) {
            opposite.remove(&key);
        } else {
            self.normal_prunes[side].insert(key, word);
        }
    }
}

#[derive(Debug, Default)]
pub struct History {
    /// TX5: the id of the sets restore and the preferences still following it.
    pub(super) crash_step: Option<(u64, crate::sets_doc::CrashPreferences)>,
    pub undo: Vec<Command>,
    pub redo: Vec<Command>,
    /// Note FC3: every `push` counts here, merges included: a row that offers `Undo` remembers the count its step
    /// left, and offers it only while nothing was pushed since.
    pub pushes: u64,
    /// Note FC1 R5: the untouched recorded sub-types when the presets were saved; the settled plan re-types them.
    /// Part of the history so every reset (open, reload) drops it.
    pub retype_untouched: Vec<(String, serde_json::Value)>,
    /// A deliberate Undo of a shader follow survives the replan it starts.
    pub(super) normal_followed: std::collections::HashSet<String>,
    /// Note NC12: the step id of the last preset switch that left the undo stack while still in force: the `LIMIT` pushed
    /// it off, or a reload of `sdc-project.toml` alone cleared the stack (Note PB6). With no switch left on the stack it
    /// is the switch in force, so its unsettled pins still apply (`AppModel::requeue_pins`).
    pub evicted_switch: Option<String>,
    /// Note NS12: what undone auto-fix steps judged; the follow skips a texture whose key, type and pair are here.
    /// Part of the history so every reset (open, reload) drops it.
    pub follow_held: std::collections::HashSet<super::encoding_follow::Judged>,
}

// The states a recorded type was written into on this thread; one that takes another state's result isn't counted.
#[cfg(test)]
thread_local! {
    static REPLAYS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl History {
    pub const LIMIT: usize = 200;

    pub fn push(&mut self, mut c: Command) {
        self.redo.clear();
        self.pushes += 1;
        c.id = self.pushes;
        if let (Some(last), Some(k)) = (self.undo.last_mut(), c.merge.as_ref()) {
            if last.merge.as_ref() == Some(k)
                && last.created_file.is_none()
                && c.created_file.is_none()
            {
                last.after = c.after;
                last.type_alpha |= c.type_alpha;
                for f in c.follow {
                    if !last.follow.contains(&f) {
                        last.follow.push(f);
                    }
                }
                for (side, prunes) in c.normal_prunes.into_iter().enumerate() {
                    for (key, word) in prunes {
                        last.record_prune(side, key, word);
                    }
                }
                return;
            }
        }
        self.undo.push(c);
        if self.undo.len() > Self::LIMIT {
            let gone = self.undo.remove(0);
            if let Some(step) = gone.switch_step() {
                self.evicted_switch = Some(step.to_string());
            }
        }
    }

    pub fn apply_auto(
        &mut self,
        writes: &[crate::project::AutoWrite],
        cubes: &[(String, Vec<String>)],
    ) {
        self.apply_auto_in(writes, cubes, |state, _, _, _, apply| {
            apply(&mut state.sdc_toml);
            BTreeMap::new()
        });
    }

    /// `adapt` gets each state, `writes` as new entries where they can all be appended to it, the places of it that keep
    /// a write out (`project::with_faces`), the keys of `writes` whose texture a step made only after that state (Note
    /// RH3: it must not name them, or an Undo leaves their entries behind), and the replay itself, which leaves those out.
    pub(super) fn apply_auto_in(
        &mut self,
        writes: &[crate::project::AutoWrite],
        cubes: &[(String, Vec<String>)],
        mut adapt: impl FnMut(
            &mut Snapshot,
            Option<&crate::project::NewFileEntries>,
            &crate::project::SkipPaths,
            &BTreeSet<String>,
            &mut dyn FnMut(&mut String),
        ) -> BTreeMap<String, String>,
    ) {
        if self.undo.is_empty() && self.redo.is_empty() {
            return;
        }
        let entries = crate::project::NewFileEntries::new(writes);
        let present = |absent: &BTreeSet<String>| -> Vec<_> {
            let here = writes.iter().filter(|w| !absent.contains(&w.key));
            here.cloned().collect()
        };
        type Skipped = crate::project::SkipPaths;
        let mut patched = HashMap::<(String, Skipped, BTreeSet<String>), String>::new();
        let mut apply = |text: &mut String, skipped: &Skipped, absent: &BTreeSet<String>| {
            // `take` empties `text`, so `clone_from` below reuses no allocation here.
            let patched_text = patched
                .entry((std::mem::take(text), skipped.clone(), absent.clone()))
                .or_insert_with_key(|(original, skipped, absent)| {
                    #[cfg(test)]
                    REPLAYS.with(|c| c.set(c.get() + 1));
                    if !absent.is_empty() || !skipped.is_empty() {
                        return match present(absent) {
                            none if none.is_empty() => original.clone(),
                            writes => crate::project::apply_auto_beside(original, skipped, &writes),
                        };
                    }
                    entries
                        .as_ref()
                        .and_then(|new| new.appended(original))
                        .unwrap_or_else(|| crate::project::apply_auto(original, writes))
                });
            text.clone_from(patched_text);
        };
        let made: Vec<(usize, String)> = self
            .undo
            .iter()
            .enumerate()
            .filter_map(|(at, c)| Some((at, &c.created_file.as_ref()?.key)))
            .filter(|(_, key)| writes.iter().any(|w| w.key == **key))
            .map(|(at, key)| (at, key.clone()))
            .collect();
        let types = std::cell::LazyCell::new(|| {
            writes
                .iter()
                .filter(|w| w.field == "subtype")
                .map(|w| (w.key.to_lowercase(), w))
                .collect::<HashMap<_, _>>()
        });
        let applied = self.undo.len();
        let mut reheld = false;
        for (at, command) in self.undo.iter_mut().chain(&mut self.redo).enumerate() {
            let states = [(&mut command.before, at), (&mut command.after, at + 1)];
            let removed = states.map(|(state, step)| {
                let absent = made.iter().filter(|(made, _)| *made >= step);
                let absent: BTreeSet<String> = absent.map(|(_, key)| key.clone()).collect();
                // shortcut: with a cube among the textures this reads the document for each state that has such places;
                // keep it by the state too if that is ever slow.
                let skipped = crate::project::with_faces(&state.sdc_toml, &state.skipped, cubes);
                let new = entries.as_ref().filter(|_| skipped.is_empty());
                let mut apply = |text: &mut String| apply(text, &skipped, &absent);
                adapt(state, new, &skipped, &absent, &mut apply)
            });
            // VB1: only a write that reached this Undo state can change the type its format fix holds.
            let before = &command.before;
            let doc = std::cell::LazyCell::new(|| {
                crate::project::ProjectDoc::from_state(&before.sdc_toml, &before.skipped)
            });
            for judged in &mut command.auto_fixed {
                let Some(w) = types.get(&judged.0) else {
                    continue;
                };
                let Ok(st) = serde_json::from_value(w.value.clone()) else {
                    continue;
                };
                if judged.1 != st
                    && doc
                        .as_ref()
                        .and_then(|p| p.effective_value(&w.key, "subtype"))
                        .as_ref()
                        == Some(&w.value)
                {
                    if at >= applied {
                        reheld |= self.follow_held.remove(judged);
                    }
                    judged.1 = st;
                }
            }
            for side in 0..2 {
                for (key, word) in &removed[side] {
                    if removed[1 - side].get(key) != Some(word) {
                        command.record_prune(side, key.clone(), word.clone());
                    }
                }
            }
        }
        if reheld {
            self.follow_held
                .extend(self.redo.iter().flat_map(|c| c.auto_fixed.iter().cloned()));
        }
    }

    /// The command to undo (moved to the redo list).
    pub fn undo_step(&mut self) -> Option<Command> {
        let c = self.undo.pop()?;
        // audit 10: a merge only continues an uninterrupted run.
        if let Some(top) = self.undo.last_mut() {
            // A recipe's unique follow id also identifies the wait to cancel on its own Undo (VB2).
            if !top.follow.iter().any(|f| matches!(f, Follow::Recipe(_))) {
                top.merge = None;
            }
        }
        self.redo.push(c.clone());
        Some(c)
    }

    /// The command to redo (moved back to the undo list).
    pub fn redo_step(&mut self) -> Option<Command> {
        let c = self.redo.pop()?;
        self.undo.push(Command {
            merge: None,
            ..c.clone()
        });
        Some(c)
    }

    /// Put back a step whose undo or redo was refused.
    pub fn refuse_undo(&mut self) {
        if let Some(c) = self.redo.pop() {
            self.undo.push(c);
        }
    }
    pub fn refuse_redo(&mut self) {
        if let Some(c) = self.undo.pop() {
            self.redo.push(c);
        }
    }

    pub fn clear(&mut self) {
        self.crash_step = None;
        self.undo.clear();
        self.redo.clear();
        self.retype_untouched.clear();
        self.normal_followed.clear();
        self.evicted_switch = None;
        self.follow_held.clear();
    }
    /// `clear` for a reload of an `sdc.toml` that couldn't be used (Note PV): beside it only the sets' crash restore can
    /// be a step. That one stays, over the text just read, whose places that can't be used are `skipped`: its Undo and Redo
    /// then keep it.
    pub(super) fn clear_onto(&mut self, sdc_toml: &str, skipped: &crate::project::SkipPaths) {
        let (mut undo, mut redo) = (
            std::mem::take(&mut self.undo),
            std::mem::take(&mut self.redo),
        );
        let crash_step = self.crash_step.take();
        self.clear();
        let mut steps = undo.iter().chain(&redo);
        if steps.any(|c| c.before.sdc_toml != c.after.sdc_toml) {
            return;
        }
        for c in undo.iter_mut().chain(&mut redo) {
            for state in [&mut c.before, &mut c.after] {
                sdc_toml.clone_into(&mut state.sdc_toml);
                state.skipped.clone_from(skipped);
            }
        }
        self.crash_step = crash_step;
        (self.undo, self.redo) = (undo, redo);
    }
    /// `clear` for a reload of `sdc-project.toml` alone (Note PB6): the preset switch in force is in `sdc.toml`, which
    /// stays, so its waiting pins still apply.
    pub(super) fn clear_keeping_switch(&mut self) {
        let on_stack = self.undo.iter().rev().find_map(Command::switch_step);
        let switch = on_stack
            .map(str::to_string)
            .or_else(|| self.evicted_switch.take());
        self.clear();
        self.evicted_switch = switch;
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

pub fn sha256_of(p: &std::path::Path) -> Option<String> {
    Some(engine::publish::sha256_hex(&std::fs::read(p).ok()?))
}

/// The key a hash record for an exported file is stored under: its absolute path exactly as written, `/`-separated
/// (FS-C31). A record from before FS-C31 has the lower-cased path instead. For a path that is not valid Unicode the
/// text is lossy and names no record (FS-C39: `exact_key`); it serves lookups through the fold and notes only.
pub fn record_key(p: &std::path::Path) -> String {
    std::path::absolute(p)
        .unwrap_or_else(|_| p.to_path_buf())
        .to_string_lossy()
        .replace('\\', "/")
}

/// FS-C39: `record_key` when the path is valid Unicode, so the key names this path alone; `None` otherwise, since two
/// native paths can read the same once made lossy. FS-C40: also `None` for a path holding U+FFFD, whose key could not
/// be told from a lossy one (`lossy_key`) and so could never grant.
pub(super) fn exact_key(p: &std::path::Path) -> Option<String> {
    std::path::absolute(p)
        .unwrap_or_else(|_| p.to_path_buf())
        .to_str()
        .map(|s| s.replace('\\', "/"))
        .filter(|k| !lossy_key(k))
}

/// FS-C40: a stored key holding U+FFFD, which 3.2.0 and earlier wrote for a name that was not valid Unicode
/// (`to_string_lossy`). It names no one file, so it never grants, by exact key or by identity.
fn lossy_key(k: &str) -> bool {
    k.contains('\u{fffd}')
}

/// FS-C31: the hash in `shas` that may grant replacing the file at `path`. A record is found through the conservative
/// fold (`publish::fold_key`, FS-C28), but it grants only when it was stored for this exact path, or for another
/// spelling that is the same regular file on disk (`one_regular_file`, no link followed). A legacy record's key is a
/// lower-cased path and is checked against the file it names the same way (FS-C32). A path that is not valid Unicode
/// has no exact key and grants through that identity check alone (FS-C39). A stored key holding U+FFFD never grants
/// (FS-C40: `lossy_key`). `None` makes the file Unrecorded.
pub fn record_for<'a>(
    shas: &'a std::collections::BTreeMap<String, String>,
    path: &std::path::Path,
) -> Option<&'a str> {
    if let Some(sha) = exact_key(path).and_then(|k| shas.get(&k)) {
        return Some(sha);
    }
    // shortcut: FS-C37 R7 - only the hash leaves here, not the identity proven below; a concurrent writer that swaps an
    // independent file with the old bytes in before `publish` opens it is accepted (spec 3.7 R7; FS-T1 best effort).
    let folded = engine::publish::fold_key(&record_key(path));
    shas.iter()
        .filter(|(k, _)| !lossy_key(k) && engine::publish::fold_key(k) == folded)
        .find(|(k, _)| one_regular_file(std::path::Path::new(k.as_str()), path).unwrap_or(false))
        .map(|(_, sha)| sha.as_str())
}

/// FS-C31: record `sha` as written at `path`, under its exact key. A record of another spelling of the same file (a
/// legacy key, a case rename) gives way to it; a record of another file, or of a file now gone, stays. A path that is
/// not valid Unicode, or holds U+FFFD, gets no record (FS-C39, FS-C40), so its file counts as unrecorded at the next
/// export.
pub fn put_record(
    shas: &mut std::collections::BTreeMap<String, String>,
    path: &std::path::Path,
    sha: String,
) {
    let Some(exact) = exact_key(path) else {
        return;
    };
    let folded = engine::publish::fold_key(&exact);
    shas.retain(|k, _| {
        *k == exact
            || engine::publish::fold_key(k) != folded
            || !one_regular_file(std::path::Path::new(k.as_str()), path).unwrap_or(false)
    });
    shas.insert(exact, sha);
}

/// FS-C54: the keys `put_record` gives `files` (the files a run wrote or adopted) that `shas` holds.
pub fn recorded_keys<P: AsRef<std::path::Path>>(
    shas: &std::collections::BTreeMap<String, String>,
    files: impl IntoIterator<Item = P>,
) -> std::collections::BTreeSet<String> {
    files
        .into_iter()
        .filter_map(|p| exact_key(p.as_ref()))
        .filter(|k| shas.contains_key(k))
        .collect()
}

/// Audit 08c-1: a hash record map with every absolute key `/`-separated. FS-C38: a key from before (a path relative
/// to the export folder, written before 1.0) names no export folder, and the project keeps only the current one, so
/// the folder it was written for cannot be known. It is kept as it is, which no lookup (`record_for`) matches, so its
/// file counts as unrecorded; the export folder is no longer joined to it.
pub fn normalized_records(
    shas: &std::collections::BTreeMap<String, String>,
) -> std::collections::BTreeMap<String, String> {
    // FS-C64: when two spellings fold to one key, the entry already spelled that way wins (as `record_for` finds the
    // exact key first); a legacy spelling never overrides it.
    shas.iter()
        .filter_map(|(k, v)| {
            let keyed = normalized_key(k);
            (keyed == *k || !shas.contains_key(&keyed)).then(|| (keyed, v.clone()))
        })
        .collect()
}

/// One key as `normalized_records` keys it.
pub fn normalized_key(k: &str) -> String {
    if std::path::Path::new(k).is_absolute() {
        k.replace('\\', "/")
    } else {
        k.to_string()
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static LISTS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The file on disk whose name equals `path`'s apart from case, when the case differs (Note O6: a case-only
/// rename). A record's key may be lower-cased (before FS-C31), so the old spelling is read from the folder.
pub fn case_twin(path: &std::path::Path) -> Option<std::path::PathBuf> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    #[cfg(test)]
    LISTS.set(LISTS.get() + 1);
    std::fs::read_dir(path.parent()?)
        .ok()?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .find(|n| *n != name && n.to_lowercase() == name.to_lowercase())
        .map(|n| path.with_file_name(n))
}

/// The old spelling `fix_case` renames after a JSON write to `path` (O6, C14): `path`'s case twin when the two are one
/// regular file (`one_regular_file`, FS-C29), recorded or not, since publication adopts a file that already holds the
/// text. Review's preview counts the rename as a change.
pub fn renamed_twin(path: &std::path::Path) -> Option<std::path::PathBuf> {
    let old = case_twin(path)?;
    one_regular_file(&old, path).unwrap_or(false).then_some(old)
}

/// FS-C29: whether the directory entry at `p` is a regular file, asked of the entry itself without following it. A
/// symbolic link or any other reparse point is not.
fn regular_entry(p: &std::path::Path) -> std::io::Result<bool> {
    let m = std::fs::symlink_metadata(p)?;
    Ok(m.file_type().is_file() && !engine::publish::is_reparse_point(&m))
}

/// `fix_case`'s test: `old` and `new` are both regular files (`regular_entry`) and one file by identity.
pub(super) fn one_regular_file(
    old: &std::path::Path,
    new: &std::path::Path,
) -> std::io::Result<bool> {
    Ok(regular_entry(old)? && regular_entry(new)? && engine::publish::same_file(old, new)?)
}

/// Spec C14 and FS-C29, after Tessalith published `new` and `old` is its case twin (a name that differs only in
/// case): when both are regular files (neither a link nor another reparse point, asked of each entry without
/// following it) and one file by identity (never by the names), the file gets `new`'s spelling by one rename, and
/// nothing is unlinked. Otherwise nothing is touched: a link stays, and two distinct files both stay, so the old
/// spelling is reported as kept (an `Err` naming it). A twin gone meanwhile is left alone. Errors name the path.
pub fn fix_case(old: &std::path::Path, new: &std::path::Path) -> std::io::Result<()> {
    let named = |p: &std::path::Path, e: std::io::Error| {
        std::io::Error::new(e.kind(), format!("{}: {e}", p.display()))
    };
    for p in [old, new] {
        match regular_entry(p) {
            Ok(true) => {}
            Ok(false) => {
                return Err(std::io::Error::other(format!(
                    "{} is a link or not a regular file; it is kept",
                    p.display()
                )))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && p == old => return Ok(()),
            Err(e) => return Err(named(p, e)),
        }
    }
    match engine::publish::same_file(old, new) {
        Ok(true) => {
            // shortcut: FS-T1 R3 - on a case-sensitive folder with A/a hard-linked, publishing then renaming can restore old bytes; exotic in modding setups (controller, round 3).
            std::fs::rename(old, new).map_err(|e| named(old, e))
        }
        Ok(false) => Err(std::io::Error::other(format!(
            "{} is a separate file; it is kept",
            old.display()
        ))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(named(old, e)),
    }
}

/// The recorded files under `root` this run did not write (`this_run`, relative to `root`) that are still on disk,
/// spelled as on disk (`disk_spelling`). Keys are compared folded (a legacy key is lower-cased), but a recorded file
/// whose fold this run wrote is this run's only when its disk entry is the written file itself (by name or identity):
/// a distinct case twin in a case-sensitive folder is still reported. They are reported, never deleted, and their
/// records stay.
pub fn orphans<'a>(
    shas: &std::collections::BTreeMap<String, String>,
    root: &std::path::Path,
    this_run: impl Iterator<Item = &'a String>,
) -> Vec<std::path::PathBuf> {
    use engine::publish::fold_key;
    let under = under_root(root);
    let mine: Vec<std::path::PathBuf> = this_run.map(|r| root.join(r)).collect();
    let folds: std::collections::BTreeSet<String> =
        mine.iter().map(|p| fold_key(&record_key(p))).collect();
    let mut names = FolderNames::default();
    shas.keys()
        .filter_map(|k| {
            let disk = names.disk_spelling(&under(k)?)?;
            let written = folds.contains(&fold_key(k))
                && mine
                    .iter()
                    .any(|m| *m == disk || one_regular_file(m, &disk).unwrap_or(false));
            (!written).then_some(disk)
        })
        .collect()
}

/// The file a record key names when it is under `root`, compared folded and spelled as `root` is; `None` for another key.
pub(super) fn under_root(
    root: &std::path::Path,
) -> impl Fn(&str) -> Option<std::path::PathBuf> + '_ {
    use engine::publish::fold_key;
    let prefix = fold_key(&format!("{}/", record_key(root)));
    // The fold maps one char to one char, so the prefix has as many chars in a key as folded.
    let skip = prefix.chars().count();
    move |k| {
        fold_key(k)
            .starts_with(&prefix)
            .then(|| root.join(k.chars().skip(skip).collect::<String>()))
    }
}

/// Only for a single preview or orphan report. No listing grants ownership or survives into a write.
#[derive(Default)]
pub(super) struct FolderNames(HashMap<PathBuf, HashMap<String, Vec<std::ffi::OsString>>>);

impl FolderNames {
    fn matching(&mut self, path: &std::path::Path) -> Option<&[std::ffi::OsString]> {
        let parent = path.parent()?;
        let files = self.0.entry(parent.to_owned()).or_insert_with(|| {
            #[cfg(test)]
            LISTS.set(LISTS.get() + 1);
            let mut files = HashMap::<_, Vec<_>>::new();
            if let Ok(entries) = std::fs::read_dir(parent) {
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    files
                        .entry(name.to_string_lossy().to_lowercase())
                        .or_default()
                        .push(name);
                }
            }
            files
        });
        files
            .get(&path.file_name()?.to_string_lossy().to_lowercase())
            .map(Vec::as_slice)
    }

    pub(super) fn renames(&mut self, path: &std::path::Path) -> bool {
        let Some(names) = self.matching(path) else {
            return false;
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        names
            .iter()
            .map(|n| n.to_string_lossy())
            .find(|n| *n != name)
            .is_some_and(|old| {
                one_regular_file(&path.with_file_name(old.as_ref()), path).unwrap_or(false)
            })
    }

    /// Prefer the exact spelling even on case-sensitive disks. Legacy keys may name only a twin.
    fn disk_spelling(&mut self, path: &std::path::Path) -> Option<PathBuf> {
        let names = self.matching(path)?;
        let name = path.file_name()?;
        let entry = names
            .iter()
            .find(|n| *n == name)
            .or_else(|| names.first())?;
        let disk = path.with_file_name(entry);
        disk.is_file().then_some(disk)
    }
}

/// `ours` for `engine::dds::may_replace`: the bytes on disk are the ones whose hash is recorded (`last`).
pub fn recorded(last: Option<&str>) -> impl FnOnce(&[u8]) -> bool + '_ {
    move |b| last == Some(engine::publish::sha256_hex(b).as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::AutoWrite;
    use serde_json::json;

    fn stem_step(before: String, after: String) -> Command {
        let state = |sdc_toml| Snapshot {
            sdc_toml,
            ..Default::default()
        };
        Command {
            label: "edit".into(),
            before: state(before),
            after: state(after),
            merge: None,
            created_file: None,
            type_alpha: false,
            normal_prunes: Default::default(),
            released_normals: Vec::new(),
            follow: Vec::new(),
            auto_fixed: Vec::new(),
            set_moves: Vec::new(),
            set_left: Vec::new(),
            id: 0,
        }
    }

    #[test]
    fn replay_updates_a_hold_on_redo_only_where_the_type_changed() {
        use engine::config::{ColorTag, Format, Subtype};
        let mut history = History::default();
        let pair = (Format::Bc4, ColorTag::Unorm);
        // `c.png` has two tables and no type yet: the write goes to the one under its stem.
        for (key, before, st) in [
            (
                "a.png",
                "[files.'a.png']\nsubtype = 'normal'\n",
                Subtype::Normal,
            ),
            (
                "b.png",
                "[files.'b.png']\nsubtype = 'diffuse'\n",
                Subtype::Diffuse,
            ),
            (
                "c.png",
                "[files.c]\nresize = 'half'\n[files.'c.png']\nformat = 'bc4'\n",
                Subtype::Normal,
            ),
        ] {
            let mut step = stem_step(before.into(), String::new());
            let judged = (key.to_owned(), st, pair);
            step.auto_fixed.push(judged.clone());
            history.follow_held.insert(judged);
            history.redo.push(step);
        }
        let normal = Some(json!("normal"));
        let writes = [
            ("a.png", "a.png", normal.clone()),
            ("b.png", "b.png", normal),
            ("c.png", "c", None),
        ]
        .map(|(key, table, only_if)| AutoWrite {
            key: key.into(),
            table: table.into(),
            field: "subtype",
            value: json!("msn"),
            only_if,
        });
        history.apply_auto(&writes, &[]);
        assert_eq!(
            history.follow_held,
            [
                ("a.png".into(), Subtype::Msn, pair),
                ("b.png".into(), Subtype::Diffuse, pair),
                ("c.png".into(), Subtype::Msn, pair),
            ]
            .into()
        );
    }

    #[test]
    fn a_round_trip_name_keeps_automatic_values_in_step_with_the_baseline() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("sdc.toml"),
            "[files.\"a\"]\nresize = \"half\"\n",
        )
        .unwrap();
        let mut p = crate::project::ProjectDoc::open(d.path());
        let first = [p.auto_write("a.png", "subtype", json!("diffuse"), None)];
        p.touch_auto(&first, &first);
        let before = p.text();
        assert_eq!(p.baseline(), before);
        p.set_read_as("a.png", Some("b.png"));
        let renamed = p.text();
        p.set_read_as("a.png", None);
        let mut history = History::default();
        history.push(stem_step(before, renamed.clone()));
        history.push(stem_step(renamed, p.text()));
        let writes = [p.auto_write("a.png", "alpha.policy", json!("cutout"), None)];
        assert_eq!(writes[0].table, "a");
        p.touch_auto(&writes, &writes);
        history.apply_auto(&writes, &[]);
        history.undo_step();
        p.restore_snapshot(&history.undo_step().unwrap().before.sdc_toml);
        assert!(
            !p.user_dirty(),
            "undo {:?}, baseline {:?}",
            p.text(),
            p.baseline()
        );
        assert_eq!(p.text(), p.baseline());
    }

    #[test]
    fn a_stem_write_to_new_entries_does_not_parse_a_whole_document_per_step() {
        use crate::project::STATE_PARSES;
        let mut history = History::default();
        let many: String = (0..100)
            .map(|i| format!("[files.\"x{i}.png\"]\nresize = \"half\"\n"))
            .collect();
        let text = |i| format!("{many}[files.\"b{i}.png\"]\nresize = \"half\"\n");
        for n in 0..History::LIMIT {
            history.push(stem_step(text(n), text(n + 1)));
        }
        for _ in 0..History::LIMIT / 2 {
            history.undo_step();
        }
        let write = AutoWrite {
            key: "fresh.png".into(),
            table: "fresh".into(),
            field: "subtype",
            value: json!("diffuse"),
            only_if: None,
        };
        let start = STATE_PARSES.get();
        history.apply_auto(&[write], &[]);
        let parses = STATE_PARSES.get() - start;
        assert_eq!(parses, 1, "only the new entry needs formatting");
        for c in history.undo.iter().chain(&history.redo) {
            for s in [&c.before, &c.after] {
                assert!(s.sdc_toml.contains("subtype = \"diffuse\""));
            }
        }
    }

    #[test]
    fn sha256_of_matches_a_known_digest() {
        use crate::model::review::{disk_state, DiskState};
        const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("abc.json");
        std::fs::write(&file, b"abc").unwrap();
        assert_eq!(sha256_of(&file).as_deref(), Some(ABC));
        assert!(recorded(Some(ABC))(b"abc"));
        assert!(!recorded(Some("00"))(b"abc"));
        assert_eq!(disk_state(&file, Some(ABC)), DiskState::Ours);
        assert_eq!(disk_state(&file, Some("00")), DiskState::Edited);
        assert_eq!(
            disk_state(&dir.path().join("missing.json"), Some(ABC)),
            DiskState::New
        );
    }

    #[test]
    fn automatic_values_patch_both_sides_of_undo_and_redo_without_overriding_a_choice() {
        let absent = Snapshot {
            sdc_toml: String::new(),
            project: "untouched".into(),
            ..Default::default()
        };
        let recorded = Snapshot {
            sdc_toml: "[files.\"A.PNG\"]\nsubtype = \"normal\"\n".into(),
            ..absent.clone()
        };
        let chosen = Snapshot {
            sdc_toml: "[files.\"A.PNG\"]\nsubtype = \"msn\"\n".into(),
            ..absent.clone()
        };
        let mut history = History::default();
        for (before, after) in [
            (absent.clone(), recorded.clone()),
            (recorded, chosen.clone()),
        ] {
            history.push(Command {
                label: "edit".into(),
                before,
                after,
                merge: None,
                created_file: None,
                type_alpha: true,
                normal_prunes: Default::default(),
                follow: Vec::new(),
                auto_fixed: Vec::new(),
                set_moves: Vec::new(),
                set_left: Vec::new(),
                released_normals: Vec::new(),
                id: 0,
            });
        }
        history.undo_step();
        let mut write = AutoWrite {
            key: "a.png".into(),
            table: "a.png".into(),
            field: "subtype",
            value: json!("normal"),
            only_if: None,
        };
        history.apply_auto(std::slice::from_ref(&write), &[]);
        write.only_if = Some(json!("normal"));
        write.value = json!("diffuse");
        history.apply_auto(&[write], &[]);
        for snapshot in [
            &history.undo[0].before,
            &history.undo[0].after,
            &history.redo[0].before,
        ] {
            assert!(snapshot.sdc_toml.contains("subtype = \"diffuse\""));
            assert_eq!(snapshot.project, absent.project);
        }
        assert_eq!(history.redo[0].after, chosen);
    }

    /// Undo steps whose `sdc.toml` holds text that can't be used share the replay of a recorded type, as others do. The
    /// places that can't be used are part of what is shared: the same text without them takes the type. Catches a document
    /// read for each step, and a result shared by the text alone.
    #[test]
    fn steps_with_skipped_settings_share_one_replay() {
        let text = "[files.\"a.png\"]\nbogus = 1\n";
        let place = ["files", "a.png", "bogus"].map(String::from).to_vec();
        let state = |project: usize, skipped: bool| Snapshot {
            sdc_toml: text.into(),
            project: project.to_string(),
            skipped: skipped
                .then(|| [place.clone()].into())
                .map(std::sync::Arc::new)
                .unwrap_or_default(),
        };
        let mut history = History::default();
        for i in 0..10 {
            history.push(Command {
                label: format!("set edit {i}"),
                before: state(i, i != 0),
                after: state(i + 1, true),
                merge: None,
                created_file: None,
                type_alpha: false,
                normal_prunes: Default::default(),
                follow: Vec::new(),
                auto_fixed: Vec::new(),
                set_moves: Vec::new(),
                set_left: Vec::new(),
                released_normals: Vec::new(),
                id: 0,
            });
        }
        let write = |key: &str| AutoWrite {
            key: key.into(),
            table: key.into(),
            field: "subtype",
            value: json!("normal"),
            only_if: None,
        };
        let start = REPLAYS.get();
        history.apply_auto(&[write("a.png"), write("b.png")], &[]);
        assert_eq!(REPLAYS.get() - start, 2, "one with the places, one without");
        let types = |s: &Snapshot| s.sdc_toml.matches("subtype = \"normal\"").count();
        assert_eq!(
            types(&history.undo[0].before),
            2,
            "a usable entry takes the type"
        );
        for c in &history.undo {
            assert_eq!(types(&c.after), 1, "{}: only the new texture's", c.label);
            assert!(c.after.sdc_toml.starts_with(text), "{}", c.after.sdc_toml);
        }
    }

    #[test]
    fn history_insertion_matches_the_toml_editor_byte_for_byte() {
        let writes = [AutoWrite {
            key: "new.png".into(),
            table: "new.png".into(),
            field: "subtype",
            value: json!("normal"),
            only_if: None,
        }];
        let entries = crate::project::NewFileEntries::new(&writes).unwrap();
        for (fast, text) in [
            (true, ""),
            (true, "target = 'cs'"),
            (true, "target = 'cs'\n"),
            (true, "[project]\nname = 'example'\n"),
            (true, "[files.\"other.png\"]\nsubtype = \"diffuse\""),
            (true, "[files.\"other.png\"]\nsubtype = \"diffuse\"\n"),
            (true, "[files.\"a.png\"]\nformat = 'bc7'\n[files.\"b.png\"]\nformat = 'bc4'\n"),
            (false, "[files.\"other.png\"]\nsubtype = \"diffuse\"\n\n"),
            (false, "# Notes only\n"),
            (false, "export = { names.pbr = 'P', also = ['vanilla'], names.cm = 'C' }\n"),
            (false, "targets = [{name = 'plain'}]\n"),
            (false, "[files.\"other.png\"]\nalpha.policy = 'cutout'\nformat = 'bc7'\nalpha.threshold = 128\n"),
            (false, "target = 'cs'\n# trailing comment\n"),
            (false, "files = { 'other.png' = { subtype = 'normal' } }\n"),
            (false, "[files.'NEW']\nformat = 'bc7'\n"),
            (false, "[files.\"n\\u0065w.png\"]\nformat = 'bc7'\n"),
            (false, "[files.\"a.png\"]\nformat = 'bc7'\n[other]\ntest = true\n[files.\"a.png\".alpha]\nthreshold = 128\n"),
        ] {
            let expected = crate::project::apply_auto(text, &writes);
            let snapshot = Snapshot { sdc_toml: text.to_owned(), project: "same".into(), ..Default::default() };
            let mut history = History::default();
            history.push(Command { label: "edit".into(), before: snapshot.clone(), after: snapshot, merge: None, created_file: None, type_alpha: false, normal_prunes: Default::default(), follow: Vec::new(), auto_fixed: Vec::new(), set_moves: Vec::new(), set_left: Vec::new(), released_normals: Vec::new(), id: 0 });
            history.apply_auto(&writes, &[]);
            assert_eq!(history.undo[0].before.sdc_toml, expected, "before {text:?}");
            assert_eq!(history.undo[0].after.sdc_toml, expected, "after {text:?}");
            assert_eq!(entries.appended(text).as_ref(), fast.then_some(&expected), "{text:?}");
        }
    }

    #[test]
    fn automatic_fields_reach_alternate_key_spellings_in_history() {
        for (input_key, text, key) in [
            ("kéy", "[files.'Kéy']\nformat = 'bc7'\n", "Kéy"),
            ("kéy", "files.\"kéy\".format = 'bc7'\n", "kéy"),
            // These test-only characters do not belong in the UI font inventory.
            ("kéy", "[files.\"K\u{c9}Y\"]\nformat = 'bc7'\n", "K\u{c9}Y"),
            // Final sigma depends on whether the extension is still present during lowercasing.
            (
                "\u{39f}\u{3a3}.png",
                "[files.\"\u{3bf}\u{3c3}.png\"]\nformat = 'bc7'\n",
                "\u{3bf}\u{3c3}.png",
            ),
        ] {
            let write = AutoWrite {
                key: input_key.into(),
                table: input_key.into(),
                field: "subtype",
                value: json!("normal"),
                only_if: None,
            };
            assert!(
                crate::project::NewFileEntries::new(std::slice::from_ref(&write))
                    .unwrap()
                    .appended(text)
                    .is_none(),
                "editor owns {text}"
            );
            let snapshot = Snapshot {
                sdc_toml: text.into(),
                ..Default::default()
            };
            let mut history = History::default();
            history.push(Command {
                label: "format".into(),
                before: snapshot.clone(),
                after: snapshot,
                merge: None,
                created_file: None,
                type_alpha: false,
                normal_prunes: Default::default(),
                follow: Vec::new(),
                auto_fixed: Vec::new(),
                set_moves: Vec::new(),
                set_left: Vec::new(),
                released_normals: Vec::new(),
                id: 0,
            });
            history.apply_auto(std::slice::from_ref(&write), &[]);
            for side in [&history.undo[0].before, &history.undo[0].after] {
                let doc: toml_edit::DocumentMut = side.sdc_toml.parse().unwrap();
                assert_eq!(
                    doc["files"][key]
                        .get("subtype")
                        .and_then(toml_edit::Item::as_str),
                    Some("normal"),
                    "{text}"
                );
            }
        }
    }

    /// FS-C32: a record saved under the old lower-cased key still grants its own file where the lower-cased path names
    /// that same file (a case-insensitive folder), and `put_record` replaces it with the exact key. Catches a lookup by
    /// exact key alone, which would refuse every file a project recorded before FS-C31.
    #[test]
    fn a_legacy_lower_case_key_still_grants_its_own_file() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("PBRNIFPatcher");
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("Rock.json");
        std::fs::write(&file, b"ours").unwrap();
        let old = record_key(&file).to_lowercase();
        if !std::path::Path::new(&old).exists() {
            eprintln!("skipped: the temp folder is case-sensitive");
            return;
        }
        let mut saved: std::collections::BTreeMap<String, String> = [(old, "sha".into())].into();
        assert_eq!(record_for(&normalized_records(&saved), &file), Some("sha"));
        assert_eq!(record_for(&saved, &dir.join("Other.json")), None);
        put_record(&mut saved, &file, "new".into());
        assert_eq!(saved, [(record_key(&file), "new".into())].into());
    }

    /// T11 r1 minor: a recorded JSON whose key spells it differently from the disk, in a case-sensitive folder, is
    /// still found on disk and reported as an orphan. Catches `orphans` dropping a path that is not a file as spelled
    /// before it looks for the disk spelling.
    #[cfg(windows)]
    #[test]
    fn an_orphan_spelled_otherwise_on_disk_is_still_reported() {
        use std::io::Write;
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("cs");
        std::fs::create_dir(&root).unwrap();
        let _ = std::process::Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&root)
            .arg("enable")
            .output();
        let disk = root.join("rock.json");
        std::fs::write(&disk, b"x").unwrap();
        // fsutil can refuse with exit code zero, so an exclusive create proves the folder keeps the two names apart.
        let probe =
            std::fs::File::create_new(root.join("ROCK.JSON")).and_then(|mut f| f.write_all(b"x"));
        if let Err(e) = probe {
            eprintln!("skipped: case-sensitive folders unavailable ({e})");
            return;
        }
        std::fs::remove_file(root.join("ROCK.JSON")).unwrap();
        let key = format!("{}/ROCK.JSON", record_key(&root));
        let shas: std::collections::BTreeMap<String, String> = [(key, "sha".into())].into();
        assert_eq!(orphans(&shas, &root, std::iter::empty()), [disk]);
    }

    /// T11 r2 minor: in a case-sensitive folder this run writes `A.json` while a recorded, distinct `a.json` is still
    /// there: the warning names `a.json`. Catches `orphans` dropping every recorded path whose fold this run wrote,
    /// without asking whether its disk entry is the file written.
    #[cfg(windows)]
    #[test]
    fn a_distinct_case_twin_of_a_written_file_is_still_an_orphan() {
        use std::io::Write;
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("cs");
        std::fs::create_dir(&root).unwrap();
        let _ = std::process::Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&root)
            .arg("enable")
            .output();
        let old = root.join("a.json");
        std::fs::write(&old, b"old").unwrap();
        // fsutil can refuse with exit code zero, so an exclusive create proves the folder keeps the two names apart.
        let new =
            std::fs::File::create_new(root.join("A.json")).and_then(|mut f| f.write_all(b"new"));
        if let Err(e) = new {
            eprintln!("skipped: case-sensitive folders unavailable ({e})");
            return;
        }
        let shas: std::collections::BTreeMap<String, String> =
            [(record_key(&old), "sha".into())].into();
        let run = ["A.json".to_string()];
        assert_eq!(orphans(&shas, &root, run.iter()), [old]);
    }

    /// Spec C14 (review r2 C6) and FS-C29: on a case-sensitive folder `A.json` and `a.json` are two files. `fix_case`
    /// renames neither over the other and removes neither, even when the old spelling holds Tessalith's bytes; it
    /// reports the old spelling as kept.
    #[cfg(windows)]
    #[test]
    fn fix_case_leaves_two_distinct_case_twins_intact() {
        use std::io::Write;
        let d = tempfile::tempdir().unwrap();
        let cs = d.path().join("cs");
        std::fs::create_dir(&cs).unwrap();
        let _ = std::process::Command::new("fsutil.exe")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&cs)
            .arg("enable")
            .output();
        let (old, new) = (cs.join("A.json"), cs.join("a.json"));
        std::fs::write(&old, b"upper").unwrap();
        // fsutil can refuse with exit code zero, so an exclusive create proves the folder holds two files.
        let made = std::fs::File::create_new(&new).and_then(|mut f| f.write_all(b"lower"));
        if let Err(e) = made {
            eprintln!("skipped: case-sensitive folders unavailable ({e})");
            return;
        }
        let e = fix_case(&old, &new).expect_err("the old spelling is kept");
        assert!(e.to_string().contains("is a separate file"), "{e}");
        assert_eq!(std::fs::read(&old).unwrap(), b"upper");
        assert_eq!(std::fs::read(&new).unwrap(), b"lower");
    }

    #[test]
    #[ignore = "release timing"]
    fn apply_auto_timing() {
        use std::fmt::Write;
        let mut text = String::new();
        for i in 0..5_000 {
            writeln!(text, "[files.\"{i}.png\"]\nsubtype = \"normal\"").unwrap();
        }
        let mut history = History::default();
        for i in 0..History::LIMIT {
            let before = Snapshot {
                sdc_toml: text.clone(),
                ..Default::default()
            };
            text = text.replacen("subtype = \"normal\"", "subtype = \"diffuse\"", 1);
            history.push(Command {
                label: format!("Edit {i}"),
                before,
                after: Snapshot {
                    sdc_toml: text.clone(),
                    ..Default::default()
                },
                merge: None,
                created_file: None,
                type_alpha: true,
                normal_prunes: Default::default(),
                follow: Vec::new(),
                auto_fixed: Vec::new(),
                set_moves: Vec::new(),
                set_left: Vec::new(),
                released_normals: Vec::new(),
                id: 0,
            });
        }
        let writes = [AutoWrite {
            key: "new.png".into(),
            table: "new.png".into(),
            field: "subtype",
            value: json!("normal"),
            only_if: None,
        }];
        let start = std::time::Instant::now();
        history.apply_auto(&writes, &[]);
        let elapsed = start.elapsed();
        eprintln!("apply_auto took {elapsed:?}");
        assert!(history.undo.iter().all(|c| [&c.before, &c.after]
            .iter()
            .all(|s| s.sdc_toml.contains("[files.\"new.png\"]"))));
        assert!(
            elapsed < std::time::Duration::from_millis(250),
            "{elapsed:?}"
        );
    }
}
