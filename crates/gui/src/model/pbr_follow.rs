//! A set's PBR members follow its diffuse (M3b polish, owner): deciding the Diffuse-slot member as `pbr_albedo` (or
//! `skin_albedo`, final review C1) switches the other members whose sub-type is only inferred to their PBR
//! counterparts, and taking the diffuse back to a vanilla sub-type reverts exactly the members that were switched.
//! Everything is one undo step.
//!
//! The switched members are recorded in `sdc-project.toml` (`[project] auto_pbr`), because `sdc.toml`'s
//! `[files]` entries reject unknown keys. While `sdc-project.toml` is read-only (DECISIONS P8) the diffuse still
//! changes but nothing propagates: there would be no way to find the members again to revert them.
use super::fields::PACKED_TYPE;
use super::items::{Decision, Recipes, TextureItem};
use super::sets::{is_pbr_diffuse, locked_items, views, SetView, SlotFill, SlotKind, PLAN_AGAIN};
use super::AppModel;
use crate::project::ProjectDoc;
use engine::config::{PackRecipe, RawMap, Subtype};
use engine::presets::Provenance;
use engine::shader::Shader;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

const TYPE_WAITS: &str = "The set's packed output is still being planned after your last change. Set the type again in a moment.";

/// Every usable `packing.recipe` the entries naming `stem` write, with an extension or without, by spelling. All of them:
/// which one the engine takes hangs on the extension of a file only the plan knows (Note SN2).
fn written_for(p: &ProjectDoc, stem: &str) -> BTreeMap<String, String> {
    let mut keys = p.spellings(stem);
    let exts = engine::discover::IMAGE_EXTS.iter();
    keys.extend(exts.flat_map(|e| p.spellings(&format!("{stem}.{e}"))));
    keys.into_iter()
        .filter_map(|k| {
            let v = usable_recipe(&p.file_value(&k, "packing.recipe")?)?;
            Some((k.to_lowercase(), v))
        })
        .collect()
}

/// Text that is no recipe is left out on both sides: the plan never read it.
fn usable_recipe(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|s| ["auto", "rmaos", "rfaos"].contains(s))
        .map(String::from)
}

/// [`written_for`] of every packed name a plan request writes a recipe for.
pub(crate) fn recipes_written(req: &engine::api::BatchRequest) -> Recipes {
    let mut out = Recipes::new();
    for (k, v) in req.project_config_inline.iter().flat_map(|c| &c.files) {
        let Some(v) = v.pointer("/packing/recipe").and_then(usable_recipe) else {
            continue;
        };
        let k = k.to_lowercase();
        let stem = match k.rsplit_once('.') {
            Some((stem, ext)) if engine::discover::IMAGE_EXTS.contains(&ext) => stem,
            _ => &k,
        };
        out.entry(stem.to_string()).or_default().insert(k, v);
    }
    out
}

/// The recipe a type change to (`new`) or from (`was`) Skin albedo takes the set's `packed` output to, when it has to move.
fn follow_to(
    m: &AppModel,
    item: &str,
    inherited: bool,
    was: bool,
    new: bool,
) -> Option<PackRecipe> {
    if was == new {
        return None;
    }
    let mark = m.recipe_mark(item)?;
    let sets = m.sets_doc.as_ref()?;
    if !sets.recipe_editable(&mark) {
        return None;
    }
    let (from, recipe) = match (was, new) {
        (false, true) => ("_rmaos", PackRecipe::Rfaos),
        // An inherited `rfaos` is read before anything written on `_rmaos`: there is nothing to switch.
        (true, false)
            if !inherited
                && sets.auto_recipe_has(&mark)
                && crate::sets_doc::recipe_still_set(m.project.as_ref()?, &mark)
                && m.explicit_recipe(item) == PackRecipe::Rfaos =>
        {
            ("_rfaos", PackRecipe::Rmaos)
        }
        _ => return None,
    };
    item.ends_with(from).then_some(recipe)
}

/// The PBR counterpart of an inferred member sub-type; `None` leaves the member alone (`height` stays `height`, and
/// `msn` stays `msn`: a model-space normal is not a tangent-space one, Note IA3); `landscape_normal` too (Note JS6,
/// N-19).
fn pbr_counterpart(st: Subtype) -> Option<Subtype> {
    match st {
        Subtype::Normal | Subtype::LandscapeNormal => Some(Subtype::PbrNormal),
        Subtype::Glow => Some(Subtype::PbrEmissive),
        _ => None,
    }
}

/// A sub-type that keeps a diffuse in PBR: a PBR colour type, or the Advanced skin `skin_albedo` (a PBR set too,
/// final review C1), so moving between `pbr_albedo` and `skin_albedo` reverts nothing.
fn pbr_like(st: Subtype) -> bool {
    st.is_pbr_color() || is_pbr_diffuse(st)
}

/// The set views by member, and the items that fill a locked slot (`locked_items`).
pub(super) struct ViewIndex {
    /// `SetsDoc::rev` of the document the views show.
    sets_rev: u64,
    pub(super) views: Arc<Vec<SetView>>,
    /// The first view that lists the item.
    pub(super) by_member: HashMap<String, usize>,
    locked: BTreeMap<String, String>,
}

impl ViewIndex {
    pub(super) fn of_member(&self, key: &str) -> Option<&SetView> {
        self.by_member.get(key).map(|&i| &self.views[i])
    }
}

/// What a sub-type edit on the Diffuse-slot member does to the rest of its set.
enum Follow {
    Nothing,
    /// Members to switch, with their new sub-type and whether the key is an untouched listed normal (Note JS6, N-28:
    /// it keeps its `auto_normal` listing, with the new word, and never joins `auto_pbr`).
    Switch(Vec<(String, Subtype, bool)>),
    /// The set's members (those listed in `auto_pbr` that still hold their auto value go back to inferred), and the
    /// untouched listed `pbr_normal`s with the engine type they go back to (Note JS6), and the keys untouched in
    /// `auto_normal`, which the normal rule alone decides (`members` leaves them out).
    Revert(Vec<String>, Vec<(String, Subtype)>, Vec<String>),
}

impl AppModel {
    /// Note FC10 (X10, X3): `Tag as grass` writes `subtype = "complex_grass"`, an explicit user value (one undo step).
    pub fn tag_as_grass(&mut self, key: &str) {
        if self.type_refused(Subtype::ComplexGrass) {
            return self.note_refused(key, "subtype");
        }
        self.edit_subtype("Tag as grass", key, Some(Subtype::ComplexGrass));
    }

    /// Change (`Some`) or reset (`None`) `key`'s sub-type, with the PBR follow-on for its set, as one step.
    pub(super) fn edit_subtype(&mut self, label: &str, key: &str, new: Option<Subtype>) {
        if new.is_some() && self.packed_job(key).is_some() {
            return self.refuse(key, "subtype", PACKED_TYPE);
        }
        if let Some(why) = self.type_change_off(key, new, &|| self.view_index()) {
            return self.refuse(key, "subtype", &why);
        }
        // E8: a choice that takes may make a set; the settled plan says (`note_new_sets`). The listed cards are read
        // before the write and kept only once it took (a read-only, rejected or equal write queues nothing).
        let held = new
            .filter(|_| self.project.as_ref().is_some_and(|p| !p.read_only()))
            .map(|st| {
                let was = self.own_subtype(key);
                // A write of the value already there is a no-op: no need to list the cards for it.
                let cards = (!self.new_set_group_open() && was != Some(json!(st)))
                    .then(|| self.cards_now());
                (st, was, cards)
            });
        self.edit_subtype_step(label, key, new);
        if let Some((st, was, cards)) = held {
            if was != Some(json!(st)) && self.own_subtype(key) == Some(json!(st)) {
                self.queue_new_set_note(key, cards);
            }
        }
    }

    fn edit_subtype_step(&mut self, label: &str, key: &str, new: Option<Subtype>) {
        // Owner 2026-10-27 (Note DQ): a diffuse made Advanced skin takes its set's packed `_rmaos` to `_rfaos`, and one
        // taken off it goes back only if that switch is still ours (TV3), in the same step (`set_packing_recipe` keeps the recipe when the other cannot be built).
        if let Some((packed, recipe)) = self.packed_recipe_follow(key, new, &|| self.view_index()) {
            self.batch_edit(label, |m| {
                m.edit_subtype_alone(label, key, new);
                m.write_packing_recipe(&packed, recipe, Some(key));
            });
            return;
        }
        self.edit_subtype_alone(label, key, new);
    }

    /// Why the texture `key` cannot take the type `new`: no table of its own would decide it, or the packed output's recipe
    /// has to follow it and has none to go to (Note PU). `index` gives the `view_index`, which a caller with many keys builds once.
    pub(super) fn type_change_off(
        &self,
        key: &str,
        new: Option<Subtype>,
        index: &dyn Fn() -> Arc<ViewIndex>,
    ) -> Option<String> {
        if new.is_some() && self.packed_job(key).is_none() {
            if let Some(why) = self.row_off(key, "subtype") {
                return Some(why);
            }
        }
        let skin = |st: Subtype| st == Subtype::SkinAlbedo;
        let was =
            (self.item(key).and_then(|i| i.job.as_ref())).is_some_and(|j| skin(j.profile.subtype));
        let new = new?;
        // Only a plan that is not the documents' own can name the packed output by a recipe they no longer write.
        let behind = self.batch || self.applied_seq < self.edit_seq || self.plan_failed;
        if was == skin(new) && !behind {
            return None;
        }
        let (packed, inherited) = self.lead_packed(key, index)?;
        if behind && self.recipe_unplanned(&packed, skin(new) || was) {
            let why = if self.plan_failed {
                PLAN_AGAIN
            } else {
                TYPE_WAITS
            };
            return Some(why.into());
        }
        let recipe = follow_to(self, &packed, inherited, was, skin(new))?;
        self.recipe_off(&packed, recipe)
    }

    /// Whether `[files]` writes a `packing.recipe` for the set of `packed` that the landed plan was not made from, on a
    /// type change that moves to or from Skin albedo (`skin`) or where either side writes `rfaos`.
    // shortcut: compares `[files]` `packing.recipe` on the two packed names only. An edit that renames the output
    // without writing one, and a name taken from a map of another folder (Note PY7), are not seen; compare the planned
    // output's name if either is hit.
    fn recipe_unplanned(&self, packed: &str, skin: bool) -> bool {
        let Some(p) = &self.project else {
            return false;
        };
        let base = self
            .item(packed)
            .and_then(TextureItem::recipe_base)
            .unwrap_or(packed)
            .to_lowercase();
        let none = BTreeMap::new();
        let sides = ["rfaos", "rmaos"].map(|s| {
            let stem = format!("{base}_{s}");
            let landed = self.recipes_landed.get(&stem).unwrap_or(&none);
            (written_for(p, &stem), landed)
        });
        let rfaos = |m: &BTreeMap<String, String>| m.values().any(|v| v == "rfaos");
        sides.iter().any(|(now, then)| now != *then)
            && (skin || sides.iter().any(|(a, b)| rfaos(a) || rfaos(b)))
    }

    /// The landed recipe values of the packed outputs a partial plan replaces, from that plan's own request.
    pub(super) fn land_recipes_of(&mut self, items: &[TextureItem], recipes: &Recipes) {
        for i in items {
            let Some(base) = i.recipe_base() else {
                continue;
            };
            for s in ["rfaos", "rmaos"] {
                let stem = format!("{}_{s}", base.to_lowercase());
                match recipes.get(&stem) {
                    Some(v) => self.recipes_landed.insert(stem, v.clone()),
                    None => self.recipes_landed.remove(&stem),
                };
            }
        }
    }

    /// The set's packed output and its new recipe when its Diffuse-slot member `key` moves onto `skin_albedo`
    /// (`_rmaos` to RFAOS) or off it to another sub-type (`_rfaos` to RMAOS). A reset (`None`) changes nothing: it
    /// falls back to the engine's suggestion, which is `skin_albedo` again while the set packs `_rfaos`.
    fn packed_recipe_follow(
        &self,
        key: &str,
        new: Option<Subtype>,
        index: &dyn Fn() -> Arc<ViewIndex>,
    ) -> Option<(String, PackRecipe)> {
        let (was, new) = (self.item(key)?.job.as_ref()?.profile.subtype, new?);
        let (was, new) = (was == Subtype::SkinAlbedo, new == Subtype::SkinAlbedo);
        if was == new {
            return None;
        }
        let (packed, inherited) = self.lead_packed(key, index)?;
        follow_to(self, &packed, inherited, was, new).map(|recipe| (packed, recipe))
    }
    /// The RMAOS-slot output of the set whose own Diffuse-slot member `key` is, unless a pre-packed image is among its
    /// sources: that keeps its own layout, and the engine reads no recipe then (CO109).
    pub(super) fn lead_packed(
        &self,
        key: &str,
        index: &dyn Fn() -> Arc<ViewIndex>,
    ) -> Option<(String, bool)> {
        let index = index();
        let leads = |v: &&SetView| {
            #[cfg(feature = "test-hooks")]
            super::hot(super::Hot::LeadVisits);
            matches!(v.slots.get(&SlotKind::Diffuse), Some(SlotFill::Own { item }) if item == key)
        };
        let of_key = index.by_member.get(key).map(|&i| &index.views[i]);
        let v = of_key.filter(leads)?;
        let Some(SlotFill::Own { item }) = v.slots.get(&SlotKind::Rmaos) else {
            return None;
        };
        let sources = (self.packed_job(item).and_then(|j| j.pack.as_ref())).map(|p| &p.sources);
        let pre_packed = sources
            .into_iter()
            .flatten()
            .any(|s| s.role == RawMap::Rmaos);
        (!pre_packed).then(|| (item.clone(), v.rfaos_inherited))
    }

    fn edit_subtype_alone(&mut self, label: &str, key: &str, new: Option<Subtype>) {
        if self.project.as_ref().is_none_or(|p| p.read_only()) {
            return;
        }
        let tables = self.row_tables(key);
        let shares = self.slot_follow(key, new);
        self.batch_edit(label, |m| {
            m.edit(label, |p| match new {
                Some(st) => tables.set(p, "subtype", &json!(st)),
                None => tables.reset(p, "subtype", &[]),
            });
            // The pick may have created the table another member would now use as its stem.
            m.follow_subtype_pick(label, key, new);
            // Note TE3: the sharing sets follow the file to its new slot, in this step.
            if let Some(f) = shares {
                m.edit_docs(label, None, true, move |_, s| {
                    for id in &f.sets {
                        s.set_borrow(id, f.from, None);
                        s.set_borrow(id, f.to, Some(&f.lender));
                    }
                });
            }
        });
    }

    /// The type's part of Reset all settings, PBR follow-on included: its text that can't be used stays (Note PV).
    pub(super) fn clear_type_along(&mut self, label: &str, key: &str) {
        let tables = self.row_tables(key);
        self.batch_edit(label, |m| {
            m.edit(label, |p| tables.clear(p, &["subtype"]));
            m.follow_subtype_pick(label, key, None);
        });
    }

    fn follow_subtype_pick(&mut self, label: &str, key: &str, new: Option<Subtype>) {
        let follow = self.follow_of(key, new);
        // Recorded members whose file is gone leave the list with a batch's first type change: what the batch adds is a
        // live set member.
        let first = self
            .batch_once
            .as_mut()
            .is_none_or(|b| !std::mem::replace(&mut b.gone_dropped, true));
        let recorded = self.sets_doc.as_ref().filter(|_| first);
        let mut gone = recorded.map(|s| s.auto_pbr()).unwrap_or_default();
        gone.retain(|a| self.item(a).is_none());
        let k = key.to_string();
        self.edit_docs(label, None, true, move |p, s| {
            if s.read_only() {
                return;
            }
            // Note DU8: a sub-type the user chose is theirs: leaving Advanced Skin no longer reverts it.
            s.edit_lists(|l| l.put_skin(&k, None));
            // Note JS5 (N-27): only the listed word itself takes the key off; another value is already the user's,
            // and the edit stays files-only.
            super::normal_follow::unlist_same(s, &k, new);
            // A sub-type the user just chose is no longer automatic.
            s.edit_lists(|l| {
                for a in gone.iter().chain([&k]) {
                    l.put_pbr(a, false);
                }
            });
            let mut relisted: Vec<(String, Option<Subtype>)> = vec![];
            match follow {
                Follow::Nothing => {}
                Follow::Switch(members) => {
                    for (mk, st, listed) in members {
                        p.set_file_value(&mk, "subtype", &json!(st));
                        // An untouched key lives in `auto_normal` only.
                        s.edit_lists(|l| l.put_pbr(&mk, !listed));
                        if listed {
                            relisted.push((mk, Some(st)));
                        }
                    }
                }
                Follow::Revert(members, back, owned) => {
                    // A key untouched in `auto_normal` is `back`'s alone (never the legacy loop's); it leaves `auto_pbr`.
                    s.edit_lists(|l| owned.iter().for_each(|a| l.put_pbr(a, false)));
                    for mk in members {
                        let held = p.file_value(&mk, "subtype");
                        let is_auto = held == Some(json!(Subtype::PbrNormal))
                            || held == Some(json!(Subtype::PbrEmissive));
                        if is_auto && s.auto_pbr_has(&mk) {
                            p.clear_file_value(&mk, "subtype");
                            s.edit_lists(|l| l.put_pbr(&mk, false));
                        }
                    }
                    for (mk, st) in back {
                        p.set_file_value(&mk, "subtype", &json!(st));
                        relisted.push((mk, Some(st)));
                    }
                }
            }
            super::normal_follow::relist(p, s, &relisted);
        });
    }

    /// Whether the diffuse `key` ends up with a non-PBR-colour sub-type after setting `new` (`Some`) or clearing
    /// its own entry (`None`). A clear falls back to another `[files]` key that matches the file (the extension-less
    /// spelling) or the engine's suggestion, so it leaves PBR only when neither names a PBR colour type.
    fn leaves_pbr(&self, key: &str, new: Option<Subtype>) -> bool {
        if let Some(st) = new {
            return !pbr_like(st);
        }
        let (Some(p), Some(job)) = (
            self.project.as_ref(),
            self.item(key).and_then(|i| i.job.as_ref()),
        ) else {
            return false;
        };
        let suggested = job.suggestions.first().map(|s| s.subtype);
        let other = p.matching_file_keys(key).into_iter().any(|k| {
            k != key
                && p.file_value(&k, "subtype")
                    .and_then(|v| serde_json::from_value::<Subtype>(v).ok())
                    .is_some_and(is_pbr_diffuse)
        });
        !other && suggested.is_none_or(|s| !pbr_like(s))
    }

    /// A batch keeps the index until it changes `sdc-project.toml`: each of its type changes asks (Note PB5). The other
    /// thing a batch writes, `[files]`, is in no view; `views` would parse all of `sdc.toml` after each write to learn
    /// that its export folder stayed.
    pub(super) fn view_index(&self) -> Arc<ViewIndex> {
        let sets_rev = self
            .sets_doc
            .as_ref()
            .map_or(0, crate::sets_doc::SetsDoc::rev);
        let kept = self.batch_once.as_ref().map(|b| &b.views);
        let held = kept.and_then(|k| k.borrow().clone());
        if let Some(index) = held.filter(|i| i.sets_rev == sets_rev) {
            return index;
        }
        #[cfg(feature = "test-hooks")]
        super::hot(super::Hot::ViewIndexes);
        let now = views(self);
        let mut by_member = HashMap::new();
        for (i, v) in now.iter().enumerate() {
            for m in &v.members {
                by_member.entry(m.clone()).or_insert(i);
            }
        }
        let index = Arc::new(ViewIndex {
            sets_rev,
            views: now,
            by_member,
            locked: locked_items(self),
        });
        if let Some(k) = kept {
            *k.borrow_mut() = Some(index.clone());
        }
        index
    }

    /// Whether `key` fills a locked slot of any set.
    pub(super) fn locked(&self, key: &str) -> bool {
        if self.batch_once.is_some() {
            self.view_index().locked.contains_key(key)
        } else {
            locked_items(self).contains_key(key)
        }
    }

    fn follow_of(&self, key: &str, new: Option<Subtype>) -> Follow {
        let (Some(p), Some(item)) = (self.project.as_ref(), self.item(key)) else {
            return Follow::Nothing;
        };
        let was_pbr = item
            .job
            .as_ref()
            .is_some_and(|j| is_pbr_diffuse(j.profile.subtype));
        let enters = !was_pbr && new.is_some_and(is_pbr_diffuse);
        let leaves = was_pbr && self.leaves_pbr(key, new);
        if !enters && !leaves {
            return Follow::Nothing;
        }
        let index = self.view_index();
        let Some(v) = index.by_member.get(key).map(|&i| &index.views[i]) else {
            return Follow::Nothing;
        };
        // Only the set's own Diffuse-slot member leads; borrowed slots do not.
        let leads =
            matches!(v.slots.get(&SlotKind::Diffuse), Some(SlotFill::Own { item }) if item == key);
        if !leads {
            return Follow::Nothing;
        }
        // F3a Task 8: a member filling a locked slot, here or in a set borrowing it, keeps its sub-type (the bulk rule).
        let locked = &index.locked;
        let safe = super::shared_alpha::safe_subtype_write(self);
        // Note PP: a packed normal's type is the flow's; its own entry waits for the untick.
        let packed = |mk: &str| {
            let job = self.item(mk).and_then(|i| i.job.as_ref());
            job.is_some_and(|j| super::helpers::packed_flow(j).is_some())
        };
        let free = |mk: &&String| !locked.contains_key(*mk) && safe(mk) && !packed(mk);
        if leaves {
            // Note JS6 (N-28): an untouched listed `pbr_normal` goes back to the engine's type (`tangent_back`), unless
            // the set's explicit pick is a PBR-set shader, which keeps it `pbr_normal` (the pick types it).
            let explicit_pbr =
                super::normal_follow::explicit_pick(v).is_some_and(Shader::is_pbr_or_advanced_skin);
            let back = v
                .members
                .iter()
                .filter(free)
                .filter(|m| !explicit_pbr && self.untouched_normal(m) == Some(Subtype::PbrNormal))
                .map(|m| (m.clone(), self.tangent_back(m)))
                .collect();
            let owned: Vec<String> = v
                .members
                .iter()
                .filter(free)
                .filter(|m| self.untouched_normal(m).is_some())
                .cloned()
                .collect();
            let members = v
                .members
                .iter()
                .filter(free)
                .filter(|m| !owned.contains(m))
                .cloned()
                .collect();
            return Follow::Revert(members, back, owned);
        }
        let shader = v.shader.as_ref().and_then(|s| s.shader.builtin());
        let switch = v
            .members
            .iter()
            .filter(free)
            .filter(|m| *m != key)
            .filter_map(|m| {
                let it = self.item(m)?;
                let job = it.job.as_ref()?;
                // Note FC1 R5: a sub-type the plan recorded on its own and nobody changed counts as inferred.
                let untouched = self.untouched_subtype(m, shader);
                // Inferred means nothing the user wrote decided it: no `[files]` entry (under either spelling of the
                // key) and no rule. `[files]` keys are paths, never globs; only the CLI's `--set` takes globs. Anything
                // the user wrote resolves with a provenance other than the engine's own suggestion.
                let inferred = p.file_value(m, "subtype").is_none()
                    && job.provenance.get("subtype") == Some(&Provenance::Suggestion);
                let suggested = it.decisions.iter().find_map(|d| match d {
                    Decision::Subtype { suggested } => *suggested,
                    _ => None,
                });
                let from = suggested.unwrap_or(job.profile.subtype);
                // Note JS6 (N-28): a member storing a tangent-space type is the user's unless it is untouched in
                // `auto_normal` (R5's "equal to the suggestion" does not make a typed `normal` Tessalith's); the stored
                // value decides, never the plan's `from`. An inferred normal switches while its alpha is not the user's
                // (N-17, N-19).
                let stored = p
                    .file_value(m, "subtype")
                    .and_then(|v| serde_json::from_value::<Subtype>(v).ok());
                if stored.is_some_and(super::normal_follow::tangent) {
                    let listed =
                        self.untouched_normal(m).is_some() && stored != Some(Subtype::PbrNormal);
                    return listed.then(|| (m.clone(), Subtype::PbrNormal, true));
                }
                if matches!(from, Subtype::Normal | Subtype::LandscapeNormal) {
                    let alpha_free = self
                        .sets_doc
                        .as_ref()
                        .is_some_and(|s| super::normal_follow::alpha_free(p, s, m));
                    return (inferred && alpha_free)
                        .then(|| (m.clone(), Subtype::PbrNormal, false));
                }
                if !inferred && !untouched {
                    return None;
                }
                let st = pbr_counterpart(from)?;
                Some((m.clone(), st, false))
            })
            .collect();
        Follow::Switch(switch)
    }
}
