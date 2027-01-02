//! GUI tweaks G1: a set's input name, picked from a known texture path (or typed). The set's members are read under
//! the new name through `[inputs]` aliases (F3b AA1: files on disk are never renamed), each keeping its own map
//! suffix and extension. The set's `sdc-project.toml` entry follows the new automatic set id, so its TruePBR
//! settings, locks and borrows stay with it. One undo step and one plan.
use super::items::ItemKind;
use super::rename::{
    lower, plan_rename, split_ext, split_path, RenameDialog, RenameMode, RenameRow,
};
use super::sets::{
    free_slots, has_match_row, member_tail, membership_edits, proposed_view, set_shaders,
    slot_matches, views, with_proposed, SetView, SlotFill, SlotMatch, PLAN_AGAIN,
};
use super::{AppModel, Dialog, Selection};
use crate::pgp::prefix::{
    active_matches, match_toggle, name_without_suffix, slot_suffixes, stored_set_match,
};
use crate::project::{without_ext, EntryMove, ProjectDoc};
use crate::sets_doc::{SetEntry, SetsDoc};
use engine::discover::is_input_ext;
use engine::group::TextureSet;
use engine::sets::{fold_id, same_id, set_id, set_key};
use engine::skeleton::{Regrouped, Skeleton};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, Weak};

/// The session can replace its skeleton before the GUI lands the plan. Record-derived
/// shaders also depend on the current views, including the sets document.
pub(super) struct Grouped {
    skeleton: Weak<Skeleton>,
    views: super::ViewKey,
    result: Rc<Regrouped>,
}

/// Why nothing of a set is edited while its new id waits for the plan (`AppModel::renaming`).
const RENAMING: &str = "Tessalith is still renaming this set. One moment.";
/// The same after the documents were read again: which ids are other sets' now is not known.
const READ_AGAIN: &str = "The project files were read again. One moment.";

/// What picking a name does: the rows that change, and the set entry's (old, new) automatic id when it moves.
#[derive(Debug, Clone, PartialEq)]
pub struct InputNamePlan {
    pub rows: Vec<RenameRow>,
    pub retarget: Option<(String, String)>,
    /// The settings of the outputs packed from the set's textures follow their new names.
    pub packed: Vec<EntryMove>,
}

/// `p` without the extension of its last component.
pub(super) fn no_ext(p: &str) -> &str {
    let (dir, name) = split_path(p);
    &p[..dir.len() + split_ext(name).0.len()]
}

/// The folder of `read` above its game path `game` (`mod_a/` in a project folder that holds several mods, BQ8). Both
/// are lower case, without extension.
pub(super) fn mod_folder<'a>(read: &'a str, game: &str) -> Option<&'a str> {
    let folder = read.strip_suffix(game)?;
    (game.starts_with("textures/") && folder.ends_with('/')).then_some(folder)
}

/// What stands in front of the first `textures/` of the project path `p`, as the engine finds a game path (BQ8).
fn mod_dir(p: &str) -> Option<&str> {
    let mut at = 0;
    for part in p.split_inclusive('/') {
        if part.eq_ignore_ascii_case("textures/") {
            return Some(&p[..at]);
        }
        at += part.len();
    }
    None
}

/// Note DO: `list` (the scan's `textures/...` paths) in the form of input name `current`. A project with no
/// `textures` folder in its path names its sets without it (`discover::game_path`), so the paths drop it too.
pub fn in_form_of(list: Vec<String>, current: &str) -> Vec<String> {
    if !bare_name(current) {
        return list;
    }
    list.into_iter()
        .map(|p| if bare_name(&p) { p } else { p[9..].to_string() })
        .collect()
}

/// Note FC12 (DO6): the `gui.toml` key of set `set_id`'s Match selector in the project at `root`: the root with `/`
/// and lower case (Windows paths ignore case), then the set id folded as set ids are (Note BF).
pub fn match_key(root: &std::path::Path, set_id: &str) -> String {
    let root = root.to_string_lossy().replace('\\', "/").to_lowercase();
    format!("{root}|{}", fold_id(set_id))
}

/// An input name without the leading `textures/`.
pub fn bare_name(p: &str) -> bool {
    !p.get(..9)
        .is_some_and(|h| h.replace('\\', "/").eq_ignore_ascii_case("textures/"))
}

/// Why a set can't take a name.
enum NameRefusal {
    /// It has the name already.
    Same,
    Refused(String),
}

impl From<&str> for NameRefusal {
    fn from(why: &str) -> Self {
        Self::Refused(why.into())
    }
}

impl From<NameRefusal> for String {
    fn from(why: NameRefusal) -> Self {
        match why {
            NameRefusal::Same => "the set already has this name".into(),
            NameRefusal::Refused(why) => why,
        }
    }
}

/// The new name of each file of `rows`, by item key.
fn names_of(rows: &[RenameRow]) -> HashMap<&str, &str> {
    let names = rows.iter().map(|r| (r.key.as_str(), r.new.as_str()));
    names.collect()
}

/// The automatic set id of each planned file, by item key.
struct AutoIds<'a> {
    now: HashMap<&'a str, &'a str>,
    then: HashMap<&'a str, &'a str>,
    /// The folded ids that keep a file: a set without its own diffuse takes nothing into one (Note SL1).
    staying: HashSet<String>,
}

impl<'a> AutoIds<'a> {
    fn of(now: &'a Regrouped, then: &'a Regrouped) -> Self {
        let ids = |g: &'a Regrouped| {
            let sets = g.auto.iter();
            sets.flat_map(|(id, s)| {
                s.members
                    .iter()
                    .map(|&i| (g.files[i].as_str(), id.as_str()))
            })
            .collect()
        };
        let (now, then): (HashMap<_, _>, HashMap<_, _>) = (ids(now), ids(then));
        let kept = now
            .iter()
            .filter(|(file, id)| then.get(*file).is_some_and(|to| same_id(id, to)));
        let staying = kept.map(|(_, id)| fold_id(id)).collect();
        Self { now, then, staying }
    }
}

/// The id in `then` of the set that holds file `own`. An error names what is in the way, unless that set has the files it
/// has in `now` and every other set is as it is there.
fn in_the_way<'a>(now: &Regrouped, then: &'a Regrouped, own: &str) -> Result<&'a str, String> {
    let gone = || "the set is no longer in the plan".to_string();
    let own = now.files.iter().position(|f| f == own).ok_or_else(gone)?;
    let set = now.sets.iter().find(|(_, s)| s.members.contains(&own));
    let (own_id, own) = set.ok_or_else(gone)?;
    let after: HashMap<&str, _> = then.sets.iter().map(|(id, s)| (id.as_str(), s)).collect();
    let kept = |id: &str, set: &TextureSet| {
        after
            .get(id)
            .is_some_and(|s| s.members == set.members && s.shares == set.shares)
    };
    let others = now.sets.iter().filter(|(id, _)| id != own_id);
    if let Some((id, _)) = others.into_iter().find(|(id, s)| !kept(id, s)) {
        return Err(format!("{id} is another set already"));
    }
    let holds = |s: &TextureSet| s.members.iter().any(|m| own.members.contains(m));
    let mut homes = then.sets.iter().filter(|(_, s)| holds(s));
    let (home, _) = homes.next().ok_or_else(gone)?;
    match homes.next() {
        Some((b, _)) => Err(format!("its textures would be in two sets, {home} and {b}")),
        None => Ok(home),
    }
}

/// The settings entries by folded id, and the user's own by the automatic id they were renamed from; the first of each
/// wins. Built once for all the sets of a batch.
#[derive(Default)]
struct EntryIndex<'a> {
    by_id: HashMap<String, &'a SetEntry>,
    by_auto: HashMap<String, &'a SetEntry>,
}

impl<'a> EntryIndex<'a> {
    fn of(entries: &'a [SetEntry]) -> Self {
        let mut index = Self::default();
        for e in entries {
            entry_read();
            index.by_id.entry(fold_id(&e.id)).or_insert(e);
            if let Some(auto) = e.renamed_from.as_ref().filter(|_| !e.created) {
                index.by_auto.entry(fold_id(auto)).or_insert(e);
            }
        }
        index
    }
}

/// The **That's intended** marks on the rows of packed files whose settings move (`moves`) go to the new name: their
/// subject, and the old names in their sentence.
fn move_marks(d: &mut SetsDoc, moves: &[EntryMove]) {
    // Only an input's extension: a set's name can hold a dot.
    let stem = |k: &str| {
        let ext_at = without_ext(k).filter(|s| is_input_ext(&k[s.len() + 1..].to_lowercase()));
        ext_at.unwrap_or(k).to_string()
    };
    let names: Vec<(String, String)> = moves.iter().map(|m| (stem(&m.from), stem(&m.to))).collect();
    let followed: Vec<_> = names
        .iter()
        .enumerate()
        .filter(|(_, (from, _))| d.auto_recipe_has(&from.to_lowercase()))
        .collect();
    for &(at, (from, _)) in &followed {
        if !moves[at].copy {
            d.set_auto_recipe(&from.to_lowercase(), false);
        }
    }
    for (_, (_, to)) in followed {
        d.set_auto_recipe(&to.to_lowercase(), true);
    }
    d.move_intended(|old| {
        let key = stem(old.subject.strip_prefix("texture:")?);
        let at = names.iter().position(|(from, _)| same_id(from, &key))?;
        let mut new = old.clone();
        new.subject = format!("texture:{}", names[at].1);
        // The whole key first, then the file name, as an output is named.
        for (from, to) in &names {
            new.sentence = new.sentence.replace(from.as_str(), to);
            new.sentence = new.sentence.replace(split_path(from).1, split_path(to).1);
        }
        Some((new, moves[at].copy))
    });
}

/// What picking a texture for one of the matches 2 to 8 does (`AppModel::match_pick`).
#[derive(Debug, Clone, PartialEq)]
pub enum MatchPick {
    /// It sets the match and names the set `name`; `plan` is `None` when the set has that name.
    Names {
        name: String,
        plan: Option<InputNamePlan>,
    },
    /// It sets the match alone.
    MatchOnly { why: String },
    /// It changes nothing.
    Refused { why: String },
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static PICKS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static TRIALS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static ENTRY_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The settings entries this thread looked at for the sets a batch rename moves (`auto_retarget`, `id_moves`).
#[cfg(feature = "test-hooks")]
pub fn entry_reads() -> usize {
    ENTRY_READS.get()
}

fn entry_read() {
    #[cfg(feature = "test-hooks")]
    ENTRY_READS.set(ENTRY_READS.get() + 1);
}

/// The picks this thread tried on the engine's grouping (`AppModel::match_pick`).
#[cfg(feature = "test-hooks")]
pub fn match_trials() -> u32 {
    TRIALS.get()
}

/// The picks this thread worked out (`AppModel::match_name`).
#[cfg(feature = "test-hooks")]
pub fn match_picks() -> u32 {
    PICKS.get()
}

/// The suffixes of slot `n`: "_msn or _n".
pub(crate) fn suffix_words(n: u8) -> String {
    let (last, rest) = slot_suffixes(n).split_last().unwrap_or((&"", &[]));
    let or = if rest.is_empty() { "" } else { " or " };
    format!("{}{or}{last}", rest.join(", "))
}

/// The pick `path` as match `n` stores it.
fn picked_match(v: &SetView, n: u8, path: &str) -> Option<Value> {
    let derived = v.derived_match.as_deref().unwrap_or("");
    stored_set_match(n, &path.replace('/', "\\"), derived)
}

impl AppModel {
    /// Note FC12 (supersedes DO4's "Match 1" default and DO6): where set `v`'s Match selector starts: the match the user
    /// chose for it (`gui.toml`), else the set's lowest unused match (1 when all eight are used).
    pub fn match_slot_start(&self, v: &super::sets::SetView) -> u8 {
        let stored = self
            .root
            .as_ref()
            .and_then(|r| self.settings.match_slots.get(&match_key(r, &v.id)))
            .copied()
            .filter(|n| (1..=8).contains(n));
        stored.unwrap_or_else(|| {
            let derived = v.derived_match.as_deref().unwrap_or("");
            let used = active_matches(&v.settings, derived);
            (1..=8u8)
                .find(|n| used.iter().all(|(u, _)| u != n))
                .unwrap_or(1)
        })
    }

    /// Note FC12 (DO6): keep the Match selector the user chose for set `set_id` in `gui.toml`.
    pub fn set_match_slot(&mut self, set_id: &str, n: u8) {
        let Some(root) = self.root.as_ref() else {
            return;
        };
        let key = match_key(root, set_id);
        if self.settings.match_slots.insert(key, n) != Some(n) {
            self.save_settings();
        }
    }

    /// End a pending Diffuse match whose set is gone or has a stored path, and the Match menu's slot of a set that is
    /// gone. Every change of the documents that can bring this about plans again (delete, rename, undo, redo, reload, a
    /// `match1`), so `replan_with` asks, and `apply_plan` for the sets that only the plan names. An id is free for
    /// another set only after one of the two.
    pub(super) fn end_match_state(&mut self) {
        if self.pending_diffuse.is_empty() && self.match_menu.is_empty() {
            return;
        }
        let entries = self.active_entries();
        // A pending row's set has no file that names it, so only its entry holds it.
        let moves = &self.set_moves;
        self.pending_diffuse.retain(|id| {
            let now = moves.get(&fold_id(id)).unwrap_or(id);
            entries
                .iter()
                .find(|e| same_id(&e.id, now))
                .is_some_and(|e| active_matches(&e.settings, "").iter().all(|(n, _)| *n != 1))
        });
        let mut planned = self.planned_ids();
        planned.extend(entries.iter().map(|e| fold_id(&e.id)));
        self.match_menu
            .retain(|id, _| planned.contains(&fold_id(id)));
    }

    /// The id the documents have now for the set the landed plan calls `id`: another one while a rename (or its Undo or
    /// Redo) waits for its plan. For what is shown meanwhile; no edit is made then (`renaming`).
    pub(super) fn doc_id<'a>(&'a self, id: &'a str) -> &'a str {
        if self.set_moves.is_empty() {
            return id;
        }
        self.set_moves.get(&fold_id(id)).map_or(id, String::as_str)
    }

    /// Why no set is edited now: a set's new id waits for its plan, so a card's id can name another set in the
    /// documents. Part of `sets_editable`; an edit by set id that does not ask that one asks this.
    pub(crate) fn renaming(&self) -> Option<&'static str> {
        self.ids_wait.then_some(if self.plan_failed {
            PLAN_AGAIN
        } else if self.set_moves.is_empty() {
            READ_AGAIN
        } else {
            RENAMING
        })
    }

    /// The folded ids of the landed plan's sets.
    fn planned_ids(&self) -> HashSet<String> {
        let root = self.sets_root();
        let ids = self.sets.iter().map(|s| fold_id(&set_id(&root, &s.key)));
        ids.collect()
    }

    /// `edit`, whose documents give each set of `moves` its new id, as one undo step and one plan (`batch_edit`, not
    /// inside another batch): the selection and the view state follow, on Undo and Redo too. True when it changed
    /// anything.
    pub(super) fn rename_edit(
        &mut self,
        label: &str,
        moves: SetMoves,
        left: SetMoves,
        edit: impl FnOnce(&mut Self),
    ) -> bool {
        let mut released = Vec::new();
        let recorded = self.batch_edit(label, |m| {
            edit(m);
            if let Some(batch) = &mut m.batch_once {
                released = std::mem::take(&mut batch.released_normals);
            }
            // Before the plan starts, which asks where the sets went (`end_match_state`).
            m.move_sets(moves.clone());
        });
        if !recorded {
            self.move_sets(reversed(&moves));
        } else if let Some(step) = self.history.undo.last_mut() {
            step.set_moves = moves;
            step.set_left = left;
            released.retain(|key| self.history.normal_followed.remove(key));
            step.released_normals = released;
        }
        recorded
    }

    /// The documents give each set of `moves` its new id. A set the landed plan has keeps its old id on screen until the
    /// next plan lands (`land_set_moves`); a document-only move waits with it so a reused id is mapped only once.
    pub(super) fn move_sets(&mut self, moves: SetMoves) {
        if moves.is_empty() {
            return;
        }
        let planned = self.planned_ids();
        let waiting: HashMap<String, String> = self
            .set_moves
            .iter()
            .map(|(from, to)| (fold_id(to), from.clone()))
            .collect();
        let mut now = vec![];
        let mut next = vec![];
        for (from, to) in moves {
            let id = fold_id(&from);
            if let Some(first) = waiting.get(&id) {
                next.push((first.clone(), to));
            } else if (!waiting.is_empty() || planned.contains(&id))
                && !self.set_moves.contains_key(&id)
            {
                next.push((id, to));
            } else {
                now.push((from, to));
            }
        }
        self.set_moves.extend(next);
        // Undo can take a set back to the id on screen: then nothing waits.
        self.set_moves.retain(|from, to| *from != fold_id(to));
        self.ids_wait = !self.set_moves.is_empty();
        self.move_view_state(&now);
    }

    /// The documents were read again, so the waiting moves are not theirs. The sets wait for the plan of what was read,
    /// also when nothing waited: what the documents held before can have named the sets on screen.
    pub(super) fn forget_set_moves(&mut self) {
        self.set_moves.clear();
        self.ids_wait = true;
        self.waits_epoch += 1;
        self.all_slots.clear();
        self.invalidate_views();
    }

    /// A plan landed, with the sets under the ids of `set_moves`.
    pub(super) fn land_set_moves(&mut self) {
        let waited = std::mem::take(&mut self.ids_wait);
        let moves = std::mem::take(&mut self.set_moves);
        if moves.is_empty() {
            // After a reload no move is known, and an id can still be another set's now.
            if waited {
                self.drop_held_ids();
            }
            return;
        }
        let planned = self.planned_ids();
        let entries = self
            .sets_doc
            .as_ref()
            .map(|d| d.entries())
            .unwrap_or_default();
        let named: HashSet<String> = entries.iter().map(|e| fold_id(&e.id)).collect();
        // The engine can refuse a rename: a set that kept its id moves nothing.
        let landed: SetMoves = moves
            .into_iter()
            .filter_map(|(from, to)| {
                let id = fold_id(&to);
                if planned.contains(&id) {
                    return Some((from, id));
                }
                (named.contains(&id) && !planned.contains(&from)).then_some((from, to))
            })
            .collect();
        self.move_view_state(&landed);
    }

    /// The plan that would have named the sets anew failed, and none runs: the sets on screen take the documents' ids,
    /// so an edit reaches the set it shows. They wait on, for a plan that lands, when two would get one id, and after a
    /// reload, when no move is known.
    pub(super) fn name_sets_as_documents(&mut self) {
        let (root, mut ids) = (self.sets_root(), self.planned_ids());
        ids.retain(|id| !self.set_moves.contains_key(id));
        let to: Vec<String> = self.set_moves.values().map(|to| fold_id(to)).collect();
        if to.is_empty() || !to.into_iter().all(|to| ids.insert(to)) {
            return;
        }
        self.ids_wait = false;
        let moves: SetMoves = std::mem::take(&mut self.set_moves)
            .into_iter()
            .map(|(from, to)| (from, fold_id(&to)))
            .collect();
        let keys: HashMap<String, String> = moves
            .iter()
            .map(|(from, to)| (set_key(&root, from), set_key(&root, to)))
            .collect();
        let sets = self.sets.iter_mut().map(|s| &mut s.key);
        let items = self.items.iter_mut().filter_map(|i| i.set_key.as_mut());
        for key in sets.chain(items) {
            if let Some(to) = keys.get(key) {
                key.clone_from(to);
            }
        }
        self.invalidate_views();
        self.move_view_state(&moves);
    }

    /// The sets on screen changed ids: a dialog that holds one ends, and the UI drops its own (`ids_epoch`).
    fn drop_held_ids(&mut self) {
        self.ids_epoch += 1;
        let by_id = match &self.dialog {
            Some(Dialog::CopySetJson { .. }) => true,
            Some(Dialog::Rename(d)) => d.mode == RenameMode::Outputs,
            _ => false,
        };
        if by_id {
            self.dialog = None;
        }
    }

    /// What is held by set id goes along with `moves`: the selection, the export's sets, the Match menu's slot and the
    /// pending Diffuse match. A dialog that holds an old id, and the **All slots** tick, end.
    fn move_view_state(&mut self, moves: &[(String, String)]) {
        if moves.is_empty() {
            return;
        }
        self.drop_held_ids();
        let root = self.sets_root();
        let to: HashMap<String, &str> = moves
            .iter()
            .map(|(from, to)| (fold_id(from), to.as_str()))
            .collect();
        let to_of = |id: &str| to.get(&fold_id(id)).copied();
        let selected = match &self.selection {
            Selection::Set(k) => to_of(&set_id(&root, k)),
            Selection::SetId(id) => to_of(id),
            _ => None,
        };
        if let Some(to) = selected {
            let key = set_key(&root, to);
            self.selection = if self.sets.iter().any(|s| s.key == key) {
                Selection::Set(key)
            } else {
                Selection::SetId(to.to_string())
            };
        }
        let move_key = |k: &String| {
            let to = to_of(&set_id(&root, k));
            to.map_or_else(|| k.clone(), |to| set_key(&root, to))
        };
        if self.multi.sets {
            for k in &mut self.multi.keys {
                *k = move_key(k);
            }
        }
        self.map_scope(move_key);
        // FC13: a set made by a drop under a filter stays shown under its new id.
        for id in self.new_sets.iter_mut().flat_map(|(_, ids)| ids) {
            if let Some(to) = to_of(id) {
                *id = to.to_string();
            }
        }
        self.pending_diffuse = std::mem::take(&mut self.pending_diffuse)
            .into_iter()
            .map(|id| to_of(&id).map_or(id, str::to_string))
            .collect();
        let ends: HashSet<String> = moves.iter().map(|(_, to)| fold_id(to)).collect();
        self.all_slots
            .retain(|id| to_of(id).is_none() && !ends.contains(&fold_id(id)));

        // A set that has the new id already keeps its own slot; one that leaves it in the same edit makes room, so two
        // sets can swap.
        let folder = self.root.clone().unwrap_or_default();
        let saved = &self.settings.match_slots;
        let menu = std::mem::take(&mut self.match_menu);
        let shown: HashSet<String> = menu.keys().map(|id| fold_id(id)).collect();
        let has_slot = |id: &str| {
            to_of(id).is_none()
                && (shown.contains(&fold_id(id)) || saved.contains_key(&match_key(&folder, id)))
        };
        self.match_menu = menu
            .into_iter()
            .map(|(id, n)| match to_of(&id).filter(|to| !has_slot(to)) {
                Some(to) => (to.to_string(), n),
                None => (id, n),
            })
            .collect();
        self.copy_match_choices(moves);
    }

    /// The rename is in the project files, which can be left before its plan lands.
    pub(super) fn saved_set_moves(&mut self) {
        let moves = self.set_moves.iter();
        let moves: SetMoves = moves.map(|(a, b)| (a.clone(), b.clone())).collect();
        self.copy_match_choices(&moves);
    }

    /// The Match choice in `gui.toml` is copied to a new id that has none: the project can still be closed without the
    /// rename.
    fn copy_match_choices(&mut self, moves: &[(String, String)]) {
        let folder = self.root.clone().unwrap_or_default();
        let saved = &mut self.settings.match_slots;
        let copies: Vec<(String, u8)> = moves
            .iter()
            .filter_map(|(from, to)| {
                let n = *saved.get(&match_key(&folder, from))?;
                let key = match_key(&folder, to);
                (!saved.contains_key(&key)).then_some((key, n))
            })
            .collect();
        if !copies.is_empty() {
            saved.extend(copies);
            self.save_settings();
        }
    }

    fn entries(&self) -> Arc<Vec<SetEntry>> {
        let doc = self.sets_doc.as_ref();
        doc.map(SetsDoc::entries).unwrap_or_default()
    }

    /// The sets whose visible id changes when the engine's automatic ids move by `retargets`, each with its id before and
    /// after. A created set and one the user named keep theirs.
    pub(super) fn id_moves(&self, retargets: &[(String, String)]) -> SetMoves {
        let entries = self.entries();
        let index = EntryIndex::of(&entries);
        let leaving: HashSet<String> = retargets.iter().map(|(f, _)| fold_id(f)).collect();
        retargets
            .iter()
            .filter_map(|(from, to)| {
                let own = index.by_id.get(&fold_id(from));
                if index.by_auto.contains_key(&fold_id(from))
                    || own.is_some_and(|e| e.created || e.renamed_from.is_some())
                {
                    return None;
                }
                // The user's name for the new automatic id, unless its set leaves that id in the same edit.
                let taken = index.by_auto.get(&fold_id(to));
                let taken = taken.filter(|_| !leaving.contains(&fold_id(to)));
                let to = taken.map_or(to, |e| &e.id);
                Some((from.clone(), to.clone()))
            })
            .collect()
    }

    /// Whether `v` shows an empty Diffuse match row that only `pending_diffuse` holds.
    fn diffuse_pends(&self, v: &SetView) -> bool {
        self.pending_diffuse.contains(&v.id)
            && !has_match_row(v, 1)
            && v.derived_match.as_deref().unwrap_or("").is_empty()
    }

    /// Whether + has a slot left to offer on `v` (asked each frame, so it allocates nothing).
    pub fn can_add_match(&self, v: &SetView) -> bool {
        (1..=8).any(|n| !has_match_row(v, n) && !(n == 1 && self.diffuse_pends(v)))
    }

    /// The rows of `v`'s Match row: `slot_matches`, after the pending Diffuse row.
    pub fn match_rows(&self, v: &SetView) -> Vec<SlotMatch> {
        let mut rows = slot_matches(v);
        if self.diffuse_pends(v) {
            rows.insert(
                0,
                SlotMatch {
                    n: 1,
                    slot: v.slot_name(1).to_string(),
                    path: String::new(),
                },
            );
        }
        rows
    }

    /// What + offers for `v`: `free_slots`, without the Diffuse while it pends.
    pub fn free_matches(&self, v: &SetView) -> Vec<SlotMatch> {
        let mut free = free_slots(v);
        if self.diffuse_pends(v) {
            free.retain(|a| a.n != 1);
        }
        free
    }

    /// A pick in the + menu: slot `a` of `v` gets a match, and the Match menu goes to it. One undo step; Diffuse
    /// without a derived path has nothing to store and only pends.
    pub fn add_match(&mut self, v: &SetView, a: &SlotMatch) {
        if !self.sets_editable() {
            return;
        }
        if a.n == 1 && a.path.is_empty() {
            self.pending_diffuse.insert(v.id.clone());
        } else {
            let (key, value) = match_toggle(a.n, true, &a.path);
            self.toggle_match(&v.id, &key, value);
        }
        self.match_menu.insert(v.id.clone(), a.n);
        self.set_match_slot(&v.id, a.n);
    }

    /// Note AO: what the input name box offers (its ▾ rows and gray completion): the known diffuse paths, without
    /// those under `textures\pbr\`, which are PGPatcher's outputs, not input names (AO8).
    pub fn input_name_candidates(&self) -> Vec<String> {
        let mut list = self.known_textures(Some(0));
        // shortcut: a set moved out of `textures\pbr\` by a `rename` path (HJ5) writes outputs this filter keeps, so a
        // scan of a folder holding them offers them; filter every path the project exports if that shows up.
        list.retain(|p| {
            !p.replace('\\', "/")
                .get(..13)
                .is_some_and(|h| h.eq_ignore_ascii_case("textures/pbr/"))
        });
        list
    }

    /// The current input name of set `set_id` and the suffix its own diffuse keeps under any name: the diffuse's game
    /// path without extension, split (Note HC3: `body_albedo` is the name `body` and `_albedo`).
    fn input_name_parts(&self, set_id: &str) -> Option<(String, String)> {
        #[cfg(feature = "test-hooks")]
        super::count_identity_work();
        let views = views(self);
        let v = views.iter().find(|v| same_id(&v.id, set_id))?;
        self.input_name_parts_of(v)
    }

    pub(crate) fn input_name_parts_of(&self, v: &SetView) -> Option<(String, String)> {
        let Some(SlotFill::Own { item }) = v.name_fill() else {
            return None;
        };
        let j = self.item(item)?.job.as_ref()?;
        let full = no_ext(&j.game_path);
        let tail = v
            .name_slot()
            .and_then(|k| v.group_suffix(k))
            .unwrap_or_else(|| member_tail(split_path(full).1, v.tails(), &self.suffix_aliases));
        let name = &full[..full.len() - tail.len()];
        Some((name.to_string(), tail.to_string()))
    }

    /// The current input name of set `set_id`, without its diffuse's suffix.
    pub fn input_name_of(&self, set_id: &str) -> Option<String> {
        self.input_name_parts(set_id).map(|(name, _)| name)
    }

    /// The suffix set `set_id`'s own diffuse keeps under any input name; empty when it has none.
    pub fn input_name_tail(&self, set_id: &str) -> String {
        self.input_name_parts(set_id)
            .map(|(_, tail)| tail)
            .unwrap_or_default()
    }

    /// The plan for giving set `set_id` the input name `chosen` (a game path such as `textures/landscape/rock02`,
    /// with or without `.dds`), or why it cannot have it.
    pub fn input_name_plan(&self, set_id: &str, chosen: &str) -> Result<InputNamePlan, String> {
        let views = views(self);
        let v = views
            .iter()
            .find(|v| same_id(&v.id, set_id))
            .ok_or("the set is no longer in the plan")?;
        self.input_name_plan_of(v, chosen)
    }

    fn input_name_plan_of(&self, v: &SetView, chosen: &str) -> Result<InputNamePlan, String> {
        let rows = self.name_rows(v, chosen)?;
        let names = names_of(&rows);
        let (now, then) = self.regrouped_under(&names)?;
        let entries = self.entries();
        let index = EntryIndex::of(&entries);
        let retarget = self.auto_retarget(v, &names, &AutoIds::of(&now, &then), &index);
        let follow = retarget
            .as_ref()
            .map(|(from, to)| move |d: &mut SetsDoc| d.retarget_auto(from, to));
        let packed = self.packed_moves(&names, &now, then, follow)?;
        Ok(InputNamePlan {
            rows,
            retarget,
            packed,
        })
    }

    /// Why set `v` can't take the input name `chosen`.
    pub(crate) fn input_name_refusal(&self, v: &SetView, chosen: &str) -> Option<String> {
        self.name_rows(v, chosen).err().map(String::from)
    }

    /// The new name of each file of set `v` under the input name `chosen`.
    fn name_rows(&self, v: &SetView, chosen: &str) -> Result<Vec<RenameRow>, NameRefusal> {
        let Some(SlotFill::Own { item: diffuse }) = v.name_fill() else {
            return Err("the set has no diffuse of its own to name it by".into());
        };
        // The name the engine reads the file under: a refused alias names nothing (JH1).
        let current = |k: &str| self.applied_name(k).unwrap_or_else(|| k.to_string());
        let d_item = self.item(diffuse).ok_or("the diffuse is gone")?;
        let game = lower(no_ext(
            &d_item
                .job
                .as_ref()
                .ok_or("the diffuse has no job")?
                .game_path,
        ));
        let d_cur = current(diffuse);
        let d_cur_l = lower(no_ext(&d_cur));
        // The part of the game path above the project folder (`textures/` in a project at a mod's `textures` folder),
        // which a new name starts with. In a folder of several mods the file path is the longer one (SL2): the name
        // starts at `textures/`, and each file's own mod folder stays in front, in its own case (LY19).
        let (prefix, folder) = match (game.strip_suffix(&d_cur_l), mod_folder(&d_cur_l, &game)) {
            (Some(prefix), _) => (prefix, String::new()),
            (None, Some(folder)) => {
                let depth = folder.matches('/').count();
                (
                    "textures/",
                    d_cur.split_inclusive('/').take(depth).collect(),
                )
            }
            (None, None) => {
                return Err("the diffuse's game path does not end with its file path".into())
            }
        };
        let chosen = lower(chosen.trim()).replace('\\', "/");
        let chosen = super::known_paths::strip_dds(&chosen).trim_matches('/');
        // Note HC3: the diffuse keeps its suffix, so a name typed with it must not double it.
        let tail = lower(
            &self
                .input_name_parts_of(v)
                .map(|(_, tail)| tail)
                .unwrap_or_default(),
        );
        let chosen = chosen.strip_suffix(tail.as_str()).unwrap_or(chosen);
        if chosen.is_empty() {
            return Err("type or pick a path".into());
        }
        // T35: the set's own name in another case would only write a case-only alias.
        if format!("{chosen}{tail}") == game {
            return Err(NameRefusal::Same);
        }
        let Some(below) = chosen.strip_prefix(prefix) else {
            return Err(NameRefusal::Refused(format!(
                "pick a path under {prefix}: the project folder is read from there"
            )));
        };
        let mut d = RenameDialog {
            mode: RenameMode::Inputs,
            ..RenameDialog::default()
        };
        for k in &v.members {
            let Some(it) = self.item(k) else { continue };
            if it.kind == ItemKind::Packed {
                continue;
            }
            let cur = current(k);
            // A name from `textures/` on goes into each file's own mod folder, the empty one of a file at the root too.
            let dir = mod_dir(&cur).filter(|_| {
                (prefix.is_empty() || !folder.is_empty()) && chosen.starts_with("textures/")
            });
            let new_base = match dir {
                Some(dir) => format!("{dir}{chosen}"),
                None if folder.is_empty() => below.to_string(),
                None => format!("{folder}{chosen}"),
            };
            let (_, name) = split_path(&cur);
            let (stem, ext) = split_ext(name);
            let tail = it
                .extra_tail(self, stem)
                .or_else(|| v.incoming(self, it).and_then(|kind| v.group_suffix(kind)))
                .unwrap_or_else(|| member_tail(stem, v.tails(), &self.suffix_aliases));
            d.keys.push(k.clone());
            d.typed.insert(k.clone(), format!("{new_base}{tail}.{ext}"));
        }
        let plan = plan_rename(self, &d);
        if let Some(r) = plan.rows.iter().find(|r| r.skipped.is_some()) {
            return Err(NameRefusal::Refused(format!(
                "{}: {}",
                r.key,
                r.skipped.clone().unwrap_or_default()
            )));
        }
        if let Some(r) = plan.rows.iter().find(|r| r.problem.is_some()) {
            return Err(NameRefusal::Refused(format!(
                "{}: {}",
                r.key,
                r.problem.clone().unwrap_or_default()
            )));
        }
        let rows: Vec<RenameRow> = plan.rows.into_iter().filter(RenameRow::writes).collect();
        if rows.is_empty() {
            return Err(NameRefusal::Same);
        }
        Ok(rows)
    }

    /// Review M1: tell the user about each retarget `retarget_auto` will not do because the new id already has an
    /// entry (the old entry stays where it is).
    pub(crate) fn note_kept_entries(&mut self, retargets: &[(String, String)]) {
        let Some(d) = self.sets_doc.as_ref() else {
            return;
        };
        let e = d.entries();
        let kept: Vec<(String, String)> = retargets
            .iter()
            .filter(|(from, to)| {
                e.iter()
                    .any(|x| same_id(&x.id, from) && !x.created && x.renamed_from.is_none())
                    && e.iter().any(|x| same_id(&x.id, to))
            })
            .cloned()
            .collect();
        self.warn_kept(&kept);
    }

    fn warn_kept(&mut self, kept: &[(String, String)]) {
        for (from, to) in kept {
            self.messages.notify(
                super::messages::Severity::Warning,
                format!(
                    "{from}: its sdc-project.toml settings were kept under the old id, because {to} already has an entry"
                ),
            );
        }
    }

    /// Note NW2: the pairs of `retargets` that may move (`SetsDoc::split_retargets`), with a warning for each set kept.
    pub(crate) fn split_kept_entries(
        &mut self,
        retargets: Vec<(String, String)>,
        stayed: &[(String, String)],
    ) -> (SetMoves, SetMoves) {
        let Some(d) = self.sets_doc.as_ref() else {
            return (retargets, vec![]);
        };
        let (moving, kept) = d.split_retargets(retargets, &self.holding(stayed));
        self.warn_kept(&kept);
        (moving, kept)
    }

    /// The folded ids that settings name: an entry, the saved order, a group or an Also opt-out.
    fn referenced(&self) -> HashSet<String> {
        let mut out: Vec<String> = vec![];
        if let Some(d) = self.sets_doc.as_ref() {
            for e in d.entries().iter() {
                out.push(e.id.clone());
                out.extend(e.renamed_from.clone());
            }
            out.extend(d.order());
            out.extend(d.groups().into_iter().flat_map(|g| g.sets));
        }
        if let Some(p) = self.project.as_ref() {
            out.extend(p.export_config().skip);
        }
        out.iter().map(|id| fold_id(id)).collect()
    }

    /// The pairs of `stayed` whose old id settings name: it stays held. An id nothing names is free for another set.
    fn holding(&self, stayed: &[(String, String)]) -> SetMoves {
        let named = self.referenced();
        let held = stayed.iter().filter(|(f, _)| named.contains(&fold_id(f)));
        held.cloned().collect()
    }

    /// The sets the engine would make of the planned files with the aliases of `p` and the sets of `d`, where each set of
    /// `moves` has its new id. It reads no disk.
    pub(super) fn regrouped(
        &self,
        p: Option<&ProjectDoc>,
        d: Option<&SetsDoc>,
        moves: &[(String, String)],
    ) -> Result<Regrouped, String> {
        let skeleton = self.session.as_ref().and_then(|s| s.skeleton());
        let skeleton = skeleton.ok_or("the textures are not planned yet")?;
        self.regroup_on(&skeleton, p, d, moves)
    }

    pub(super) fn grouped(&self) -> Option<Rc<Regrouped>> {
        let project = self.project.as_ref()?;
        let skeleton = self.session.as_ref()?.skeleton()?;
        {
            let mut cache = self.own_cache.borrow_mut();
            cache.sync(self.items_rev(), project.rev());
            if let Some(g) = &cache.grouped {
                if g.skeleton.ptr_eq(&Arc::downgrade(&skeleton)) && self.view_key_matches(&g.views)
                {
                    return Some(g.result.clone());
                }
            }
        }
        let now = self
            .regroup_on(&skeleton, Some(project), self.sets_doc.as_ref(), &[])
            .ok()?;
        let result = Rc::new(now);
        self.own_cache.borrow_mut().grouped = Some(Grouped {
            skeleton: Arc::downgrade(&skeleton),
            views: self.view_key(),
            result: result.clone(),
        });
        Some(result)
    }

    fn regroup_on(
        &self,
        skeleton: &Skeleton,
        p: Option<&ProjectDoc>,
        d: Option<&SetsDoc>,
        moves: &[(String, String)],
    ) -> Result<Regrouped, String> {
        let new_id = |id: String| {
            let to = moves.iter().find(|(from, _)| same_id(from, &id));
            to.map_or(id, |(_, to)| to.clone())
        };
        let shaders = set_shaders(self).into_iter();
        let shaders = shaders.map(|(id, s)| (new_id(id), s)).collect();
        let inputs = p.map(|p| p.read_as_all()).unwrap_or_default();
        skeleton
            .regroup(&inputs, membership_edits(d), shaders)
            .map_err(|e| e.to_string())
    }

    /// Apply the proposed names together. A hand-picked group follows its naming member,
    /// just as it does when the rename is accepted.
    pub(super) fn renamed_endings(
        &self,
        rows: &[RenameRow],
    ) -> Result<BTreeMap<String, String>, String> {
        let names = rows
            .iter()
            .filter(|r| r.writes())
            .map(|r| (r.key.as_str(), r.new.as_str()))
            .collect();
        let (now, then) = self.regrouped_under(&names)?;
        let Some(mut doc) = self.sets_doc.as_ref().map(SetsDoc::copy) else {
            return Ok(then.group_endings);
        };
        let (moves, left, _) = self.choose_retargets(&names, &now, &then)?;
        let (moving, _) = doc.split_retargets(moves, &self.holding(&left));
        if moving.is_empty() {
            return Ok(then.group_endings);
        }
        let moves = doc.retarget_autos(&moving);
        Ok(self
            .regrouped(self.with_names(&names)?.as_ref(), Some(&doc), &moves)?
            .group_endings)
    }

    /// The aliases once the files of `names` (item key, new name) are read under those names, or why they can't be.
    fn with_names(&self, names: &HashMap<&str, &str>) -> Result<Option<ProjectDoc>, String> {
        let edits = self.alias_edits(names)?;
        let mut p = self.project.as_ref().map(ProjectDoc::inputs_copy);
        if let Some(p) = &mut p {
            p.edit_aliases(&edits);
        }
        Ok(p)
    }

    /// The sets as they are, and as they are once the files of `names` are read under those names.
    fn regrouped_under(
        &self,
        names: &HashMap<&str, &str>,
    ) -> Result<(Regrouped, Regrouped), String> {
        let d = self.sets_doc.as_ref();
        Ok((
            self.regrouped(self.project.as_ref(), d, &[])?,
            self.regrouped(self.with_names(names)?.as_ref(), d, &[])?,
        ))
    }

    /// Shared by the rename preview and Apply. A set whose destination is taken may
    /// leave its saved settings (including its shader) under its old id.
    fn choose_retargets(
        &self,
        names: &HashMap<&str, &str>,
        now: &Regrouped,
        then: &Regrouped,
    ) -> Result<(SetMoves, SetMoves, SetMoves), String> {
        let ids = AutoIds::of(now, then);
        let all = views(self);
        let entries = self.entries();
        let index = EntryIndex::of(&entries);
        let own = |v: &SetView| matches!(v.name_fill(), Some(SlotFill::Own { .. }));
        let mut found: Vec<((String, String), bool)> = all
            .iter()
            .filter_map(|v| Some((self.auto_retarget(v, names, &ids, &index)?, own(v))))
            .collect();
        // Note SL1: a set without a diffuse of its own moves only to a name that no other set takes or holds.
        let mut takers: HashMap<String, usize> = HashMap::new();
        for ((_, to), _) in &found {
            *takers.entry(fold_id(to)).or_default() += 1;
        }
        // An id without files that settings still name belongs to a set that stayed there, if a file has it by its name
        // on disk; else it is stale (a deleted set's). Nothing moves onto it, except the named set whose own name it is
        // (Note SL1).
        let named = self.referenced();
        let disk = self.regrouped(None, self.sets_doc.as_ref(), &[])?;
        let disk: HashSet<String> = disk.auto.iter().map(|(id, _)| fold_id(id)).collect();
        let filled: HashSet<String> = ids.now.values().map(|id| fold_id(id)).collect();
        let retained = |from: &str, to: &str, leaving: &HashSet<String>| {
            let own = index.by_auto.get(from).is_some_and(|e| same_id(&e.id, to));
            // Where an entry holds the id, the settlement keeps the pair and says so.
            let entry = index.by_id.contains_key(to) || index.by_auto.contains_key(to);
            let stayed = named.contains(to) && disk.contains(to) && !filled.contains(to);
            !own && !entry && stayed && !leaving.contains(to)
        };
        let mut dropped = vec![];
        loop {
            let leaving: HashSet<String> = found.iter().map(|((f, _), _)| fold_id(f)).collect();
            let held = |to: &str| {
                let holders = [index.by_id.get(to), index.by_auto.get(to)];
                holders.into_iter().flatten().any(|e| {
                    let auto = e.renamed_from.as_ref().unwrap_or(&e.id);
                    !leaving.contains(&fold_id(auto))
                })
            };
            let before = found.len();
            found.retain(|(pair, own)| {
                let to = fold_id(&pair.1);
                if retained(&fold_id(&pair.0), &to, &leaving) {
                    return false;
                }
                let stays = !own && (takers[&to] > 1 || held(&to));
                if stays {
                    dropped.push(pair.clone());
                }
                !stays
            });
            if found.len() == before {
                break;
            }
        }
        let with_entry: Vec<(String, String)> = dropped
            .iter()
            .filter(|(from, _)| {
                let from = fold_id(from);
                index.by_id.contains_key(&from) || index.by_auto.contains_key(&from)
            })
            .cloned()
            .collect();
        let moves: SetMoves = found.into_iter().map(|(pair, _)| pair).collect();
        // Every other automatic id that loses its files to another, too: it stays held, and the save check asks for it.
        let mut displaced: BTreeMap<String, String> = BTreeMap::new();
        for file in names.keys() {
            if let (Some(now), Some(then)) = (ids.now.get(file), ids.then.get(file)) {
                let (now, then) = (fold_id(now), fold_id(then));
                if now != then && !ids.staying.contains(&now) {
                    displaced.insert(now, then);
                }
            }
        }
        for (from, _) in moves.iter().chain(&dropped) {
            displaced.remove(&fold_id(from));
        }
        dropped.extend(displaced);
        Ok((moves, dropped, with_entry))
    }

    /// `auto_retarget` of every set, and where the settings of the packed outputs go.
    pub(super) fn auto_retargets(
        &mut self,
        names: &HashMap<&str, &str>,
    ) -> Result<Retargets, String> {
        let (now, then) = self.regrouped_under(names)?;
        let (moves, dropped, with_entry) = self.choose_retargets(names, &now, &then)?;
        let follow = (!moves.is_empty()).then(|| {
            let (moves, stayed) = (moves.clone(), self.holding(&dropped));
            move |d: &mut SetsDoc| {
                let (moving, _) = d.split_retargets(moves, &stayed);
                d.retarget_autos(&moving)
            }
        });
        let packed = self.packed_moves(names, &now, then, follow)?;
        for (from, to) in with_entry {
            self.messages.notify(
                super::messages::Severity::Warning,
                format!(
                    "{from}: its sdc-project.toml settings were kept under the old id, because {to} is another set's too"
                ),
            );
        }
        Ok(Retargets {
            moves,
            packed,
            left: dropped,
        })
    }

    /// `packed_entry_moves` once the files of `names` are read under those names, which makes the sets `auto`, and `follow`
    /// has changed the sets document with them: a texture moved in by hand is found by the id of its set.
    fn packed_moves(
        &self,
        names: &HashMap<&str, &str>,
        now: &Regrouped,
        auto: Regrouped,
        follow: Option<impl FnOnce(&mut SetsDoc) -> SetMoves>,
    ) -> Result<Vec<EntryMove>, String> {
        let doc = self.sets_doc.as_ref().map(SetsDoc::copy);
        let then = match (doc, follow.filter(|_| self.has_packed_entries())) {
            (Some(mut d), Some(follow)) => {
                let moves = follow(&mut d);
                self.regrouped(self.with_names(names)?.as_ref(), Some(&d), &moves)?
            }
            _ => auto,
        };
        self.packed_entry_moves(now, &then)
    }

    /// The textures of `names` (item key, new name) are read under those names, and the settings of the outputs packed from
    /// them go along by `packed`.
    pub(super) fn read_files_as<'a>(
        &mut self,
        label: &str,
        names: impl Iterator<Item = (&'a str, &'a str)>,
        packed: &[EntryMove],
    ) {
        // `with_names` has asked the same before the first write.
        let names = names.collect();
        let Ok(edits) = self.alias_edits(&names) else {
            return;
        };
        // An automatic PBR normal is itself PBR evidence. Let the new name's set decide without it (TY3).
        let normals: Vec<_> = {
            let safe = super::shared_alpha::safe_subtype_write(self);
            names
                .into_iter()
                .filter(|&(key, new)| {
                    self.untouched_normal(key) == Some(engine::config::Subtype::PbrNormal)
                        && self.applied_name(key).as_deref().unwrap_or(key) != new
                        && safe(key)
                })
                .map(|(key, _)| key.to_owned())
                .collect()
        };
        self.edit_docs(label, None, true, |p, d| {
            // Releasing an automatic type on rename must leave any user claim unchanged (VB4).
            let claim = p.type_alpha_edit;
            for key in &normals {
                p.clear_file_value(key, "subtype");
                d.unlist_normal(key);
            }
            p.type_alpha_edit = claim;
            move_marks(d, packed);
            p.move_file_entries(packed);
            p.edit_aliases(&edits);
        });
        if let Some(batch) = &mut self.batch_once {
            batch.released_normals = normals;
        }
    }

    /// The (old, new) automatic id of set `v` once the files of `names` (item key, new name) are read under those names.
    /// The set goes where its own diffuse does; with a diffuse moved in by hand, where the files that make the set go,
    /// and nowhere while one of them stays. A set without a diffuse of its own goes where its files go, but not into a
    /// set that keeps files (Note SL1). `None` for a created set, whose id is the user's.
    fn auto_retarget(
        &self,
        v: &SetView,
        names: &HashMap<&str, &str>,
        ids: &AutoIds,
        index: &EntryIndex,
    ) -> Option<(String, String)> {
        let diffuse = match v.name_fill() {
            Some(SlotFill::Own { item }) => Some(item),
            _ => None,
        };
        if v.created || !v.members.iter().any(|k| names.contains_key(k.as_str())) {
            return None;
        }
        // A renamed set's automatic id is its `renamed_from`, not the user's name (Note FO1).
        let own = index.by_id.get(&fold_id(&v.id));
        let renamed = own.and_then(|e| e.renamed_from.as_deref());
        let old = fold_id(renamed.unwrap_or(&v.id));
        let mut to = None;
        for k in &v.members {
            let id = |ids: &HashMap<&str, &str>| ids.get(k.as_str()).map(|id| fold_id(id));
            let (Some(now), Some(then)) = (id(&ids.now), id(&ids.then)) else {
                continue;
            };
            if now != old {
                continue;
            }
            if Some(k) == diffuse {
                to = Some(then);
                break;
            }
            if then == old {
                to = Some(then);
            } else if diffuse.is_some() || !ids.staying.contains(&then) {
                to = to.or(Some(then));
            }
        }
        to.filter(|to| *to != old).map(|to| (old, to))
    }

    /// Why the set names can't change: they follow the aliases (AB1), so either file read-only refuses (#33), and the names
    /// go to the files the last plan has in the set, which an edit since can have moved to another one.
    fn name_off(&self) -> Result<(), String> {
        if self.project.as_ref().is_some_and(|p| p.read_only()) {
            return Err("sdc.toml is read-only".into());
        }
        if self.sets_doc.as_ref().is_some_and(|d| d.read_only()) {
            return Err("sdc-project.toml is read-only".into());
        }
        match self.renaming() {
            Some(why) => Err(why.into()),
            None => self.landed_wait(),
        }
    }

    /// Give set `set_id` the input name `chosen` (see `input_name_plan`): one undo step and one plan.
    pub fn set_input_name(&mut self, set_id: &str, chosen: &str) -> Result<(), String> {
        self.name_off()?;
        let plan = self.input_name_plan(set_id, chosen)?;
        self.name_set(&format!("Input name of {set_id}"), &plan, |_| {});
        Ok(())
    }

    /// Carry out `plan` in one step named `label`, with `first` made before it: it still finds the set under its old id.
    fn name_set(&mut self, label: &str, plan: &InputNamePlan, first: impl FnOnce(&mut Self)) {
        self.note_kept_entries(plan.retarget.as_slice());
        let moves = self.id_moves(plan.retarget.as_slice());
        self.rename_edit(label, moves, vec![], |m| {
            first(m);
            let names = plan.rows.iter().map(|r| (r.key.as_str(), r.new.as_str()));
            m.read_files_as(label, names, &plan.packed);
            if let Some((from, to)) = &plan.retarget {
                m.edit_docs(label, None, true, |p, d| {
                    // T34: the Also export opt-out follows the automatic id, as `rename_set` does.
                    p.rename_skips_also(&d.retarget_auto(from, to));
                });
            }
        });
    }

    /// What picking the known texture `path` for match `n` (2 to 8) of set `v` does. It writes nothing, but groups every
    /// planned file: for a click, not for a row on screen (`match_name`).
    pub fn match_pick(&self, v: &SetView, n: u8, path: &str) -> MatchPick {
        let (name, rows) = match self.named_pick(v, n, path) {
            Ok(named) => named,
            Err(pick) => return pick,
        };
        // shortcut: the trial runs in the window's own thread: 0.04 s for 1,000 files, 0.5 s for 10,000 (test build). Run
        // it on a worker (backlog) once a click is felt to hang.
        match self.try_pick(v, n, path, rows) {
            Ok(plan) => MatchPick::Names {
                name,
                plan: Some(plan),
            },
            Err(why) => MatchPick::Refused { why },
        }
    }

    /// The name `match_pick` gives the set as far as this set's own files tell, or what it does instead. Another set can
    /// still be in the way.
    pub fn match_name(&self, v: &SetView, n: u8, path: &str) -> Result<String, MatchPick> {
        self.named_pick(v, n, path).map(|(name, _)| name)
    }

    fn named_pick(
        &self,
        v: &SetView,
        n: u8,
        path: &str,
    ) -> Result<(String, Vec<RenameRow>), MatchPick> {
        #[cfg(feature = "test-hooks")]
        PICKS.set(PICKS.get() + 1);
        let Some(name) = name_without_suffix(path, n) else {
            let file = split_path(super::known_paths::strip_dds(path)).1;
            let bare = |s: &&&str| s.eq_ignore_ascii_case(file);
            let why = if n == 5 {
                "a cubemap doesn't name a set".into()
            } else if let Some(s) = slot_suffixes(n).iter().find(bare) {
                format!("nothing is left of the name without {s}")
            } else {
                format!("its name doesn't end in {}", suffix_words(n))
            };
            return Err(MatchPick::MatchOnly { why });
        };
        let (current, tail) = self.input_name_parts_of(v).unwrap_or_default();
        let name = in_form_of(vec![name.into()], &current).remove(0);
        let rows = self.name_rows(v, &name).map_err(|e| match e {
            NameRefusal::Same => MatchPick::Names {
                name: current,
                plan: None,
            },
            NameRefusal::Refused(why) => MatchPick::Refused { why },
        })?;
        // As the box reads it: `eave_d` is `eave` with the suffix of a diffuse.
        let full = format!("{name}{tail}");
        let tail = member_tail(split_path(&full).1, v.tails(), &self.suffix_aliases);
        Ok((full[..full.len() - tail.len()].into(), rows))
    }

    /// The plan of the pick `path` for match `n` of set `v`, whose files take the names of `rows`; or what is in the way.
    /// The pick is made on copies of the documents, and the engine's own grouping of every planned file must then
    /// differ in this set's id alone.
    fn try_pick(
        &self,
        v: &SetView,
        n: u8,
        path: &str,
        rows: Vec<RenameRow>,
    ) -> Result<InputNamePlan, String> {
        #[cfg(feature = "test-hooks")]
        TRIALS.set(TRIALS.get() + 1);
        let diffuse = v.name_fill().and_then(SlotFill::item);
        let diffuse = diffuse.ok_or("the set has no diffuse")?;
        let names = names_of(&rows);
        let (now, auto) = self.regrouped_under(&names)?;
        let ids = AutoIds::of(&now, &auto);
        let entries = self.entries();
        let retarget = self.auto_retarget(v, &names, &ids, &EntryIndex::of(&entries));
        let id = |ids: &HashMap<&str, &str>| ids.get(diffuse).map(|id| id.to_string());
        let made = id(&ids.then).filter(|to| id(&ids.now).as_ref() != Some(to));

        let mut doc = self.sets_doc.as_ref().map(SetsDoc::copy);
        let moves = match (&mut doc, &retarget) {
            (Some(d), Some((from, to))) => d.retarget_auto(from, to),
            _ => retarget.clone().into_iter().collect(),
        };
        let then = match retarget {
            Some(_) => self.regrouped(self.with_names(&names)?.as_ref(), doc.as_ref(), &moves)?,
            None => auto,
        };
        let id = in_the_way(&now, &then, diffuse)?;
        if let Some(to) = made.filter(|to| self.other_settings(v, to)) {
            return Err(format!("{to} already has settings of its own"));
        }
        let new_id = moves.iter().find(|(from, _)| same_id(from, &v.id));
        let new_id = new_id.map_or(&v.id, |(_, to)| to);
        if !same_id(id, new_id) {
            return Err(format!("its settings would stay under {new_id}"));
        }
        if let Some(read) = rows.iter().find(|r| r.key == diffuse) {
            let value = picked_match(v, n, path);
            let proposed = proposed_view(v, &format!("match{n}"), value, &read.new);
            let views = views(self);
            let views = with_proposed(&views, &proposed, &read.new, new_id, doc.as_ref());
            if let Some(why) = super::pbr_export::new_collision(self, &v.id, &views) {
                return Err(why);
            }
        }
        let packed = self.packed_entry_moves(&now, &then)?;
        Ok(InputNamePlan {
            rows,
            retarget,
            packed,
        })
    }

    /// Whether an entry other than set `v`'s is for the automatic id `id`.
    fn other_settings(&self, v: &SetView, id: &str) -> bool {
        let entries = self.sets_doc.as_ref().map(|d| d.entries());
        entries.unwrap_or_default().iter().any(|e| {
            let auto = e.renamed_from.as_deref();
            !same_id(&e.id, &v.id) && (same_id(&e.id, id) || auto.is_some_and(|a| same_id(a, id)))
        })
    }

    /// Pick the known texture `path` for match `n` (2 to 8) of set `set_id`, as `match_pick` says: one undo step, or the
    /// reason and no change.
    pub fn pick_match(&mut self, set_id: &str, n: u8, path: &str) -> Result<(), String> {
        self.name_off()?;
        let v = self
            .view_of(set_id)
            .ok_or("the set is no longer in the plan")?;
        let (key, value) = (format!("match{n}"), picked_match(&v, n, path));
        match self.match_pick(&v, n, path) {
            MatchPick::Refused { why } => return Err(why),
            MatchPick::Names {
                plan: Some(plan), ..
            } => {
                let label = format!("Match {n} of {}", v.id);
                self.name_set(&label, &plan, |m| m.set_json_value(&v.id, &key, value));
            }
            MatchPick::Names { plan: None, .. } | MatchPick::MatchOnly { .. } => {
                self.toggle_match(&v.id, &key, value);
            }
        }
        Ok(())
    }
}

/// What a batch of new names does to the sets' automatic ids (`AppModel::auto_retargets`).
pub(super) struct Retargets {
    pub moves: SetMoves,
    pub packed: Vec<EntryMove>,
    /// The ids that changed too, whose settings stay under the old one.
    pub left: SetMoves,
}

/// Pairs of a set's id before and after a rename. The pairs of one edit happen at once (a chain, a swap).
pub(super) type SetMoves = Vec<(String, String)>;

/// `moves` taken back.
pub(super) fn reversed(moves: &[(String, String)]) -> SetMoves {
    moves
        .iter()
        .map(|(from, to)| (to.clone(), from.clone()))
        .collect()
}

/// Note AO: the paths of `paths` that start with `typed` (case-insensitive, `\` read as `/`), in list order.
fn starting_with<'a>(paths: &'a [String], typed: &str) -> impl Iterator<Item = &'a str> {
    let t = typed.replace('\\', "/");
    paths
        .iter()
        .map(String::as_str)
        .filter(move |p| p.get(..t.len()).is_some_and(|h| h.eq_ignore_ascii_case(&t)))
}

/// Note AO: the gray ghost after `typed`: the rest of the first known path that starts with it. `None` when no path
/// does, or when `typed` already is the first one.
pub fn completion(paths: &[String], typed: &str) -> Option<String> {
    let first = starting_with(paths, typed).next()?;
    let rest = &first[typed.len()..];
    (!rest.is_empty()).then(|| rest.to_string())
}

/// Note AO: what Tab accepts of the ghost: up to and including its next separator, or all of it when only one path
/// is left.
pub fn tab_part(paths: &[String], typed: &str) -> Option<String> {
    let ghost = completion(paths, typed)?;
    if starting_with(paths, typed).nth(1).is_none() {
        return Some(ghost);
    }
    Some(match ghost.find(['/', '\\']) {
        Some(i) => ghost[..=i].to_string(),
        None => ghost,
    })
}

/// Note AO4: the live list under the box: the first `limit` paths that start with `text` (the top one is the ghost);
/// with none, the paths under the folder `text[..cut]` (`segment_start`, Note FI17) that contain every word after it.
pub fn live_rows(paths: &[String], text: &str, cut: usize, limit: usize) -> Vec<String> {
    let rows: Vec<String> = starting_with(paths, text)
        .take(limit)
        .map(str::to_string)
        .collect();
    if !rows.is_empty() {
        return rows;
    }
    let q = text[cut..].trim().replace('\\', "/").to_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    starting_with(paths, &text[..cut])
        .filter(|p| {
            let l = p.to_lowercase();
            words.iter().all(|w| l.contains(w))
        })
        .take(limit)
        .map(str::to_string)
        .collect()
}

/// Note FI17: a path separator (`\` is read as `/` everywhere in the box).
pub fn is_sep(c: char) -> bool {
    c == '/' || c == '\\'
}

/// Note FI17: the path segment at char index `i` of `s` (char indices, separators excluded): the run between the
/// separator before `i` and the one at or after it, so a `/` at `i` belongs to the segment before it.
pub fn segment_at(s: &str, i: usize) -> Range<usize> {
    let chars: Vec<char> = s.chars().collect();
    let i = i.min(chars.len());
    let start = chars[..i]
        .iter()
        .rposition(|c| is_sep(*c))
        .map_or(0, |p| p + 1);
    let end = chars[i..]
        .iter()
        .position(|c| is_sep(*c))
        .map_or(chars.len(), |p| i + p);
    start..end
}

/// Note FI17: a drag from `anchor` to `head` (char indices) that crosses a separator covers whole segments: from the
/// anchor's segment start to the head's segment end, or reversed when dragging left. Returns (anchor, head); unchanged
/// inside one segment.
pub fn snap_to_segments(s: &str, anchor: usize, head: usize) -> (usize, usize) {
    let (a, h) = (segment_at(s, anchor), segment_at(s, head));
    if a == h {
        (anchor, head)
    } else if head >= anchor {
        (a.start, h.end)
    } else {
        (a.end, h.start)
    }
}

/// Note FI17: the byte index after the last separator of `s` (0 with none): `s[..segment_start(s)]` is the folder
/// before the segment being edited, which the live list, the ▾ list and Tab completion filter by.
pub fn segment_start(s: &str) -> usize {
    s.rfind(['/', '\\']).map_or(0, |i| i + 1)
}

/// Note FI17: the 0-based index of the segment at char index `i` (the separators before it).
pub fn segment_index(s: &str, i: usize) -> usize {
    s.chars()
        .take(segment_at(s, i).start)
        .filter(|c| is_sep(*c))
        .count()
}

/// Note FI17: `s` with segment `k` replaced by `value`, and the new segment's char range.
pub fn replace_segment(s: &str, k: usize, value: &str) -> (String, Range<usize>) {
    let mut parts: Vec<&str> = s.split(['/', '\\']).collect();
    if k < parts.len() {
        parts[k] = value;
    }
    let start: usize = parts[..k.min(parts.len())]
        .iter()
        .map(|p| p.chars().count() + 1)
        .sum();
    (parts.join("/"), start..start + value.chars().count())
}

/// Note FI17: one row of a segment list (Ctrl+Up/Down in the input name box).
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    /// The row's text: a folder's name, or (the last segment) the whole path, as the ▾ list shows it.
    pub label: String,
    /// What replaces the segment.
    pub value: String,
    /// A folder that also holds the rest of the path after this segment (` ✓`).
    pub keeps_tail: bool,
}

/// Note FI17: the known names for segment `seg` of `text`, given the folder before it (from the ▾ list's cached
/// `paths`). A middle segment lists the sibling folders: those that also hold the rest of the path first (`keeps_tail`),
/// then the rest, alphabetically. The last segment lists the paths of the textures in that folder, in list order.
pub fn segment_choices(paths: &[String], text: &str, seg: usize) -> Vec<Choice> {
    let norm = text.replace('\\', "/");
    let parts: Vec<&str> = norm.split('/').collect();
    if seg >= parts.len() {
        return vec![];
    }
    let folder: String = parts[..seg].iter().map(|p| format!("{p}/")).collect();
    let last = seg + 1 == parts.len();
    let fold = |s: &str| super::known_paths::strip_dds(&s.to_lowercase()).to_string();
    let tail = fold(&parts[seg + 1..].join("/"));
    let mut folders: std::collections::BTreeMap<String, Choice> = Default::default();
    let mut out = vec![];
    for p in starting_with(paths, &folder) {
        let rest = &p[folder.len()..];
        match rest.split_once(['/', '\\']) {
            None if last => out.push(Choice {
                label: p.to_string(),
                value: rest.to_string(),
                keeps_tail: false,
            }),
            Some((name, after)) if !last && !name.is_empty() => {
                let c = folders
                    .entry(name.to_lowercase())
                    .or_insert_with(|| Choice {
                        label: name.to_string(),
                        value: name.to_string(),
                        keeps_tail: false,
                    });
                c.keeps_tail |= fold(&after.replace('\\', "/")) == tail;
            }
            _ => {}
        }
    }
    if last {
        return out;
    }
    let mut out: Vec<Choice> = folders.into_values().collect();
    // Stable: the BTreeMap's alphabetical order stays within each group.
    out.sort_by_key(|c| !c.keeps_tail);
    out
}

/// Note FI17 (rule 13): `choices` with those closest to `old` first (the longest common prefix, case aside: `shield`
/// puts `shield_d` first), the rest in their order.
pub fn closest_first(mut choices: Vec<Choice>, old: &str) -> Vec<Choice> {
    let old = old.to_lowercase();
    let common = |v: &str| {
        v.to_lowercase()
            .chars()
            .zip(old.chars())
            .take_while(|(a, b)| a == b)
            .count()
    };
    choices.sort_by_key(|c| std::cmp::Reverse(common(&c.value)));
    choices
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(p: &[&str]) -> Vec<String> {
        p.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn segment_at_splits_only_on_slashes() {
        let s = "textures/armor/iron_d.v2-x";
        let i = s.find("iron").unwrap();
        let r = segment_at(s, i);
        assert_eq!(&s[r], "iron_d.v2-x");
        // A `/` at the index belongs to the segment before it.
        let r = segment_at(s, s.find("/iron").unwrap());
        assert_eq!(&s[r], "armor");
        assert_eq!(segment_at(s, 0), 0..8);
        assert_eq!(segment_at("a\\bc", 3), 2..4);
        assert_eq!(segment_at("", 0), 0..0);
    }

    #[test]
    fn snap_to_segments_covers_whole_segments() {
        let s = "textures/landscape/rock01";
        // Inside one segment: per character.
        assert_eq!(snap_to_segments(s, 11, 15), (11, 15));
        // Right across a `/`: the anchor's segment start to the head's segment end.
        assert_eq!(snap_to_segments(s, 12, 21), (9, 25));
        // Left: the anchor's segment end to the head's segment start.
        assert_eq!(snap_to_segments(s, 21, 12), (25, 9));
        assert_eq!(snap_to_segments(s, 3, 22), (0, 25));
    }

    #[test]
    fn segment_start_is_after_the_last_slash() {
        assert_eq!(segment_start("textures/landscape/rock01"), 19);
        assert_eq!(segment_start("textures\\rock01"), 9);
        assert_eq!(segment_start("rock01"), 0);
        assert_eq!(segment_start("textures/"), 9);
    }

    #[test]
    fn segment_index_and_replace_segment() {
        let s = "textures/landscape/rock01";
        assert_eq!(segment_index(s, 0), 0);
        assert_eq!(segment_index(s, 8), 0);
        assert_eq!(segment_index(s, 9), 1);
        assert_eq!(segment_index(s, 25), 2);
        assert_eq!(
            replace_segment(s, 1, "other"),
            ("textures/other/rock01".to_string(), 9..14)
        );
        assert_eq!(
            replace_segment(s, 2, "big"),
            ("textures/landscape/big".to_string(), 19..22)
        );
    }

    #[test]
    fn segment_choices_lists_siblings_and_marks_the_tail() {
        let list = paths(&[
            "armor/bronze/helmet",
            "armor/iron/shield",
            "armor/steel/shield",
        ]);
        let c = segment_choices(&list, "armor/iron/shield", 1);
        let rows: Vec<(&str, bool)> = c.iter().map(|c| (c.label.as_str(), c.keeps_tail)).collect();
        assert_eq!(
            rows,
            vec![("iron", true), ("steel", true), ("bronze", false)]
        );
        // Case and `.dds` aside.
        let c = segment_choices(&list, "Armor\\iron/SHIELD.dds", 1);
        assert!(c.iter().filter(|c| c.keeps_tail).count() == 2, "{c:?}");
        // The first segment lists the top folders.
        let c = segment_choices(&list, "armor/iron/shield", 0);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].value, "armor");
    }

    #[test]
    fn segment_choices_on_the_last_segment_lists_textures() {
        let list = paths(&[
            "armor/iron/shield",
            "armor/iron/sub/deep",
            "armor/iron/boots",
            "armor/steel/shield",
        ]);
        let c = segment_choices(&list, "armor/iron/x", 2);
        let rows: Vec<(&str, &str)> = c
            .iter()
            .map(|c| (c.label.as_str(), c.value.as_str()))
            .collect();
        // The ▾ list's rows (whole paths, list order), only the folder's own textures.
        assert_eq!(
            rows,
            vec![
                ("armor/iron/shield", "shield"),
                ("armor/iron/boots", "boots")
            ]
        );
    }

    /// Review fix: the folder match folds ASCII only (Note BF's game-path fold), so a Unicode case change whose byte
    /// length differs (`ẞ` 3 bytes, `ß` 2) is no match rather than a slice off a char boundary.
    #[test]
    fn segment_choices_survive_a_non_ascii_case_change() {
        let list = paths(&[
            "textures/ẞtraße/x/a",
            "textures/ßtraße/x/b",
            "TEXTURES/ßtraße/y/c",
        ]);
        let c = segment_choices(&list, "textures/ßtraße/x/a", 3);
        let labels: Vec<&str> = c.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, vec!["textures/ßtraße/x/b"]);
        // `ẞtraße` and `ßtraße` are two folders: only the first one's `x` is listed.
        let c = segment_choices(&list, "textures/ẞtraße/q/a", 2);
        let labels: Vec<&str> = c.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, vec!["x"]);
        // ASCII case still folds.
        let c = segment_choices(&list, "Textures/ßtraße/x/a", 2);
        let labels: Vec<&str> = c.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, vec!["x", "y"]);
    }

    #[test]
    fn closest_first_puts_a_suffix_change_first() {
        let list = paths(&["armor/steel/apron", "armor/steel/shield_d"]);
        let c = closest_first(segment_choices(&list, "armor/steel/shield", 2), "shield");
        assert_eq!(c[0].value, "shield_d");
        assert_eq!(c[1].value, "apron");
    }

    /// L263: a dot in a set's name is not an extension.
    #[test]
    fn a_mark_follows_a_packed_file_with_a_dot_in_its_name() {
        let d = tempfile::tempdir().unwrap();
        let mut doc = SetsDoc::open(d.path());
        let key = |file: &str| crate::sets_doc::IntendedKey {
            code: "PACK-CONFLICT".into(),
            subject: format!("texture:{file}"),
            sentence: format!("{file}.dds: kept"),
        };
        doc.set_intended(&key("a/rock.v2_rmaos"), true);
        let entry = |from: &str, to: &str| EntryMove {
            from: from.into(),
            to: to.into(),
            copy: false,
        };
        move_marks(
            &mut doc,
            &[entry("a/rock.v2_rmaos.dds", "a/stone.v2_rmaos.dds")],
        );
        assert_eq!(doc.intended(), [key("a/stone.v2_rmaos")]);
    }

    /// A copied mark keeps what its line holds, and is not made where the file has that mark already.
    #[test]
    fn a_copied_mark_keeps_its_fields_and_is_never_doubled() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("sdc-project.toml"),
            "[project]\nintended = [{ code = \"PACK-CONFLICT\", subject = \"texture:a/rock_rmaos\", sentence = \"s\", note = \"n\" }]\n",
        )
        .unwrap();
        let mut doc = SetsDoc::open(d.path());
        let copy = [EntryMove {
            from: "a/rock_rmaos.dds".into(),
            to: "a/stone_rmaos.dds".into(),
            copy: true,
        }];
        move_marks(&mut doc, &copy);
        move_marks(&mut doc, &copy);
        assert_eq!(doc.intended().len(), 2, "{}", doc.text());
        assert_eq!(
            doc.text().matches("note = \"n\"").count(),
            2,
            "{}",
            doc.text()
        );
    }

    /// Note NW2: two sets returning to one vacant id: the first moves, the second is kept and warned; a set whose
    /// target already has an entry is kept too.
    #[test]
    fn split_kept_entries_lets_one_set_claim_an_id() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("sdc-project.toml"),
            "[[sets]]\nid = \"a/x\"\n\n[[sets]]\nid = \"b/y\"\n\n[[sets]]\nid = \"c/t\"\n\n[[sets]]\nid = \"d/z\"\n",
        )
        .unwrap();
        let session =
            std::sync::Arc::new(crate::model::Session::new().expect("an encoder session"));
        let mut m = AppModel::new(crate::settings::GuiSettings::default(), None, session);
        m.sets_doc = Some(crate::sets_doc::SetsDoc::open(d.path()));
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        let (moving, _) = m.split_kept_entries(
            vec![
                pair("a/x", "q/new"),
                pair("b/y", "q/new"),
                pair("d/z", "c/t"),
            ],
            &[],
        );
        assert_eq!(moving, vec![pair("a/x", "q/new")]);
        let warned: Vec<String> = m.messages.entries().map(|e| e.text.clone()).collect();
        assert_eq!(warned.len(), 2, "{warned:?}");
        assert!(warned.iter().any(|w| w.starts_with("b/y:")));
        assert!(warned.iter().any(|w| w.starts_with("d/z:")));
    }
}
