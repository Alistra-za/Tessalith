//! Note HF9/HF10: the export scope (Export set, Export group, Export N sets) and what a run leaves out: the request's
//! `write_only`, the untouched-file check, orphan reports, and the scope's life.
use super::sets::{set_views, SetView, SlotFill};
use super::AppModel;
use engine::sets::{same_id, set_id, set_key};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::Path;

/// Note HF9: what Export set, Export group or Export N sets runs: set keys, and the heading Review and its button
/// show (`Export group Armor`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportScope {
    pub keys: BTreeSet<String>,
    pub label: String,
    /// The user's selection, before resolving links and borrows on the settled plan.
    requested: BTreeSet<String>,
}

/// What Review calls an export of set `id` alone.
pub fn one_set_label(id: &str) -> String {
    format!("Export set {id}")
}

impl super::TextureItem {
    /// A pack carries its first input's path, and a cube has only one item for all its faces.
    pub(super) fn export_inputs(&self) -> impl Iterator<Item = &Path> {
        let own = (self.kind != super::items::ItemKind::Packed).then_some(self.input.as_path());
        let cube = self.job.as_ref().and_then(|j| j.cube.as_ref());
        own.into_iter().chain(
            cube.into_iter()
                .flat_map(|c| c.sources.iter().map(|s| s.path.as_path())),
        )
    }
}

impl AppModel {
    /// `in_run` for set id `id`.
    pub(super) fn in_run_id(&self, id: &str) -> bool {
        self.in_run(&engine::sets::set_key(&self.sets_root(), id))
    }

    /// The key `v`'s group and scope know it by: one without files of its own has none, so it is made from its id.
    pub(super) fn run_key<'a>(&self, v: &'a SetView) -> Cow<'a, str> {
        if v.key.is_empty() {
            set_key(&self.sets_root(), &v.id).into()
        } else {
            (&*v.key).into()
        }
    }

    /// `in_run` for `v`.
    pub(super) fn view_in_run(&self, v: &SetView) -> bool {
        self.in_run(&self.run_key(v))
    }

    /// The Export set / group / N sets that Review or the running export is for.
    pub fn export_scope(&self) -> Option<&ExportScope> {
        if self.whole_view.get() {
            return None;
        }
        self.export_scope.as_ref()
    }

    /// E3 (ruling 3c-14): `f` read as if no scope were set, without touching the scope: `export_scope()` answers
    /// `None` and the view key moves to caches of their own meanwhile.
    pub(super) fn with_whole_view<T>(&self, f: impl FnOnce() -> T) -> T {
        struct Restore<'a>(&'a std::cell::Cell<bool>, bool);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                self.0.set(self.1);
            }
        }
        let _restore = Restore(&self.whole_view, self.whole_view.replace(true));
        f()
    }

    pub(super) fn set_scope(&mut self, scope: Option<ExportScope>) {
        if self.export_scope != scope {
            self.export_scope = scope;
            self.scope_rev += 1;
            self.invalidate_currency();
        }
    }

    /// Note HS1: a plan under a new output root moves the scope's keys to it (a key holds its root, HF9).
    pub(super) fn rekey_scope(&mut self, old_root: Option<&Path>) {
        let new = self.sets_root();
        let Some(old) = old_root else {
            return;
        };
        if old == new.as_path() {
            return;
        }
        let old = old.to_path_buf();
        self.map_export_scope(|k| set_key(&new, &set_id(&old, k)));
    }

    /// A set move changes ids even without an export scope. Moving the output root only changes keys.
    pub(super) fn map_scope(&mut self, to: impl Fn(&String) -> String) {
        let root = self.sets_root();
        self.map_share_ids(|id| set_id(&root, &to(&set_key(&root, id))));
        self.map_export_scope(to);
    }

    /// The scope's sets under the keys `to` gives them, and the name of a scope of one set with its new id.
    fn map_export_scope(&mut self, to: impl Fn(&String) -> String) {
        let Some(scope) = &self.export_scope else {
            return;
        };
        let keys: BTreeSet<String> = scope.requested.iter().map(to).collect();
        if keys != scope.requested {
            let root = self.sets_root();
            let label = |k: Option<&String>| Some(one_set_label(&set_id(&root, k?)));
            let is_one = label(scope.requested.first()).as_ref() == Some(&scope.label);
            let label = label(keys.first()).filter(|_| is_one);
            let label = label.unwrap_or_else(|| scope.label.clone());
            self.begin_scope(keys, label);
        }
    }

    /// For Selection and the Problems filter (`Set`, `SetNotes`, `SetChecks`), a key under the old root
    /// moves to the new root, so it never survives a root change to equal another set's rebuilt key. A value not
    /// under the old root (a key-less set's id) is left as it is. `names_an_id` is `set_filter_names_an_id`, asked
    /// under the old plan: a value the resolver took for an id is never rekeyed, however it reads.
    pub(super) fn rekey_selected_and_filtered_sets(
        &mut self,
        old_root: Option<&Path>,
        names_an_id: bool,
    ) {
        use super::bottom::ProblemsFilter::{Set, SetChecks, SetNotes};
        let new = self.sets_root();
        let Some(old) = old_root.filter(|o| *o != new.as_path()) else {
            return;
        };
        let rekey = |k: &mut String| {
            let id = set_id(old, k);
            if id != *k {
                *k = set_key(&new, &id);
            }
        };
        if let super::Selection::Set(k) = &mut self.selection {
            rekey(k);
        }
        if self.multi.sets {
            self.multi.keys.iter_mut().for_each(rekey);
        }
        if !names_an_id {
            if let Some(Set(k) | SetNotes(k) | SetChecks(k)) = &mut self.bottom.filter {
                rekey(k);
            }
        }
    }

    /// Note HF9: this run leaves sets out: a scope, an excluded group, or a texture in no set.
    pub(super) fn leaves_sets_out(&self) -> bool {
        self.export_scope.is_some()
            || !self.excluded_sets().is_empty()
            || self
                .sets_doc
                .as_ref()
                .is_some_and(|d| !d.no_set_keys().is_empty())
    }

    /// The request's `write_only`: the scope's keys; on a whole-project run every shown set's key that is in the run,
    /// or `None` when no set is left out, so the ordinary path stays the ordinary path.
    pub fn write_only(&self) -> Option<BTreeSet<String>> {
        if let Some(s) = &self.export_scope {
            return Some(s.keys.clone());
        }
        self.leaves_sets_out().then(|| {
            set_views(self)
                .iter()
                .map(|v| v.key.clone())
                .filter(|k| self.in_run(k))
                .collect()
        })
    }

    /// Note HF9: per-set files no set writes any more are reported only on a whole-project run without an excluded
    /// group; otherwise a set left out of the run would read as gone.
    pub(super) fn reports_orphans(&self) -> bool {
        self.export_scope.is_none() && self.excluded_sets().is_empty()
    }

    /// Note HF9: export only sets `keys` (and the sets they borrow from), with Review and its button saying `label`.
    /// It runs as the header's Export does (E3): through Review, or at once when the project opted out and
    /// nothing needs the user's eyes under this scope; the scope ends when Review closes or the export ends.
    pub fn export_sets(&mut self, keys: BTreeSet<String>, label: String) {
        // Note LY: another export drops an overwrite still waiting, whatever happens to this click.
        self.drop_intents();
        // Rulings 3c-32, 3c-37: first, before the scope changes.
        if self.dialog_drops_click() {
            return;
        }
        // Note HF10: the menus are off while an export runs; changing the scope then would recount its lists.
        if self.export.running.is_some() {
            return;
        }
        // A key names the set that has the id on screen, and the plan gives that id to another.
        if let Some(why) = self.renaming() {
            self.status_line = why.into();
            return;
        }
        self.begin_scope(keys, label);
        self.export_decided();
        self.end_idle_scope();
    }

    /// Resolve file names only on the settled plan, where joins, exclusions and borrows are known.
    pub(super) fn select_export_files(
        &mut self,
        files: &[std::path::PathBuf],
    ) -> Result<(), String> {
        let mut keys = BTreeSet::new();
        let mut wanted: std::collections::BTreeMap<_, _> = files
            .iter()
            .map(|p| (engine::publish::path_key(p), p))
            .collect();
        for item in &self.items {
            let mut matched = false;
            for path in item.export_inputs() {
                matched |= wanted.remove(&engine::publish::path_key(path)).is_some();
            }
            if !matched {
                continue;
            }
            let Some(key) = item
                .set_key
                .as_ref()
                .filter(|k| !self.is_no_set(&item.key) && self.in_run_of(k, None))
            else {
                return Err(format!(
                    "{} is in no set this project exports",
                    item.input.display()
                ));
            };
            keys.insert(key.clone());
        }
        if let Some(file) = wanted.values().next() {
            return Err(format!(
                "{} is in no set this project exports",
                file.display()
            ));
        }
        self.begin_scope(keys, "Export selected".into());
        self.expand_scope_hosts();
        if let Some(mode) = &self.export_mode {
            let root = self.sets_root();
            let (picks, _) = engine::api::match_shaders(
                &root,
                self.sets.iter().map(|s| &s.key),
                &Default::default(),
                &mode.settings.set,
            );
            if let Some(key) = picks.keys().find(|key| !self.in_run(key)) {
                return Err(format!(
                    "--set names a set outside this export: {}",
                    set_id(&root, key)
                ));
            }
        }
        Ok(())
    }

    fn begin_scope(&mut self, keys: BTreeSet<String>, label: String) {
        self.set_scope(Some(ExportScope {
            requested: keys.clone(),
            keys,
            label,
        }));
    }

    /// Resolve hosts after the plan settles, when mirrored jobs have their new output paths.
    pub(super) fn expand_scope_hosts(&mut self) {
        if let Some(scope) = &self.export_scope {
            let scope = self.hosted(scope);
            self.set_scope(Some(scope));
        }
    }

    /// `scope` with the sets it borrows from as they are now.
    pub(super) fn hosted(&self, scope: &ExportScope) -> ExportScope {
        ExportScope {
            keys: self.with_hosts(scope.requested.clone()),
            ..scope.clone()
        }
    }

    /// A scope lives while its Review is open, its export runs or waits for a plan, or a dialog is open (one may park
    /// its export); any path that drops all four (a refusal, a queued export dropped or cancelled, the dialog
    /// answered) ends it here. `poll` calls this every frame.
    pub(super) fn end_idle_scope(&mut self) {
        if self.review.is_none()
            && self.export.running.is_none()
            && !self.export_queued()
            && self.dialog.is_none()
        {
            self.set_scope(None);
        }
    }

    /// Export group `name`'s shown sets, excluded or not (asking by name is explicit); the flag stays.
    pub fn export_group(&mut self, name: &str) {
        let Some(g) = self.groups().into_iter().find(|g| same_id(&g.name, name)) else {
            return;
        };
        let keys = set_views(self)
            .iter()
            .filter(|v| g.sets.iter().any(|s| same_id(s, &v.id)))
            .map(|v| self.run_key(v).into_owned())
            .collect();
        self.export_sets(keys, format!("Export group {}", g.name));
    }

    /// `keys` plus every set a slot of theirs borrows from or links to (a `slotN` that names its output), transitively.
    /// A host in an excluded group is left alone unless it is in `keys`: its file on disk serves the borrower.
    fn with_hosts(&self, mut keys: BTreeSet<String>) -> BTreeSet<String> {
        let views = set_views(self);
        let excluded = self.excluded_sets();
        let mut todo: Vec<String> = keys.iter().cloned().collect();
        while let Some(k) = todo.pop() {
            let Some(v) = views.iter().find(|v| self.run_key(v) == k) else {
                continue;
            };
            // Review E1 (Task 15a): a `slotN` link that names a set's output brings that set in as a borrow does.
            let borrowed = v.slots.values().filter_map(|f| match f {
                SlotFill::Borrowed { from, .. } => Some(from),
                _ => None,
            });
            for from in borrowed.chain(v.linked.values().filter_map(|l| l.from.as_ref())) {
                let Some(h) = views.iter().find(|h| same_id(&h.id, from)) else {
                    continue;
                };
                let h = self.run_key(h);
                if !excluded.contains(&*h) && keys.insert(h.to_string()) {
                    todo.push(h.into_owned());
                }
            }
        }
        keys
    }
}
